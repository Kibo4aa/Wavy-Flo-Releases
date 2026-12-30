//! Motion blur. Each layer whose switch is on is drawn at moments across the
//! shutter and the mean of what they drew is laid where the layer lies in the
//! stack: inside a group as in the Main, through a track matte, with a blend
//! mode. What stands still, or has its switch off, is drawn once. So After
//! Effects blurs; the C++ drew the whole Main again at every moment as soon as
//! a group or a matte was on, eight times over at the least.
//!
//! Layers lying next to one another in the stack that all move are drawn
//! together at each moment (a run): what two of them cover between them stays
//! covered, as where a whole picture is averaged, and a crowd of small layers
//! is summed once. Where a moment takes long the rest are drawn beside one
//! another, each on a thread of its own with a renderer of its own (a lane).

use std::cell::Cell;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;

use tiny_skia::{Mask, Pixmap};
use wavy_core::project::frame::Frames;
use wavy_core::project::{slot, Layer, Scene, Wtf8};
use wavy_gpu::Still;

use crate::ahead::{Ahead, Slot};
use crate::once::{self, Summed};
use crate::packs::Packs;
use crate::{bands, blend, dress, enough, extrude, host, keys, lay, lights, matte_source, names, packs, particles, places, posterized, priority, recipe, repeater_copies, share, sound, staged, text, textpath, time_trails, Footage, Renderer};

/// lettersMoveAbout: whether letters of `l` are on the move about its time `t`.
pub(crate) fn letters_move_about(l: &Layer, frames: &Frames, li: usize, t: f64) -> bool {
    let animated = l.character_animation.get("enabled").is_some_and(|v| v.to_bool(false)) && !l.hidden_effects.bool_or("Text-Animation", false);
    (animated && !(text::at_rest(l, frames, li, t - 0.6) && text::at_rest(l, frames, li, t) && text::at_rest(l, frames, li, t + 0.6))) || textpath::varies(l)
}

// ---- What is averaged together -----------------------------------------------------------

/// What is drawn at each moment of a shutter.
#[derive(Clone)]
pub(crate) enum What {
    /// One layer on its own.
    One(usize),
    /// Layers one over the other, the lowest first.
    Run(Arc<[usize]>),
    /// A layer cut by its track matte, both where they are at that moment.
    Matted { owner: usize, matte: usize },
    /// No moment of it: the pictures a Repeater's copies are laid from (field.rs).
    Faces(Arc<crate::field::Faces>),
    /// Nor of these: the pictures of a pass's layers, before it lays them (together.rs).
    Together(Arc<crate::together::Together>),
    /// Nor of these, but all the moments of what the pass lays (ahead.rs).
    Ahead(Arc<Ahead>),
}

impl What {
    /// The same from frame to frame.
    pub(crate) fn name(&self, s: &Scene) -> u64 {
        let mut h = std::collections::hash_map::DefaultHasher::new();
        let mut of = |i: usize| s.layers[i].id.as_bytes().hash(&mut h);
        match self {
            What::One(i) => of(*i),
            What::Run(layers) => layers.iter().for_each(|&i| of(i)),
            What::Matted { owner, matte } => [*owner, *matte].into_iter().for_each(of),
            What::Faces(faces) => {
                of(faces.i);
                "faces".hash(&mut h);
            }
            What::Together(_) => "together".hash(&mut h),
            What::Ahead(_) => "ahead".hash(&mut h),
        }
        h.finish()
    }
}

/// How many layers' and runs' times are remembered.
pub(crate) const REMEMBERED: usize = 4096;

/// A run of layers blurred together.
pub(crate) struct Run {
    pub(crate) layers: Vec<usize>,
    /// Its last layer's place in the order the pass draws in.
    pub(crate) last: usize,
    pub(crate) samples: usize,
    /// Each of them is drawn from what one of its effects tells (field.rs), at moments of
    /// its own: `samples` says nothing then.
    pub(crate) told: bool,
}

impl Run {
    pub(crate) fn what(&self) -> What {
        match self.layers.as_slice() {
            &[i] => What::One(i),
            layers => What::Run(layers.into()),
        }
    }
}

/// What summing and laying a moment takes, in layers drawn.
const PASS: usize = 4;
/// How many layers one run is looked for among.
const LONGEST: usize = 512;

/// Layers wanting these many samples each, and drawn so many times at each (once,
/// or as many times as they have copies), parted into runs [from, to) so that the
/// fewest are drawn: a run is sampled as often as the one of them that goes
/// farthest.
fn parted(wanted: &[(usize, usize)]) -> Vec<(usize, usize)> {
    let mut best = vec![(0usize, 0usize)];
    for to in 1..=wanted.len() {
        let (mut most, mut draws) = (0, 0);
        let mut found = (usize::MAX, 0);
        for from in (to.saturating_sub(LONGEST)..to).rev() {
            most = most.max(wanted[from].0);
            draws += wanted[from].1;
            let cost = best[from].0 + (draws + PASS) * most;
            if cost <= found.0 {
                found = (cost, from);
            }
        }
        best.push(found);
    }
    let mut runs = Vec::new();
    let mut to = wanted.len();
    while to > 0 {
        let from = best[to].1;
        runs.push((from, to));
        to = from;
    }
    runs.reverse();
    runs
}

// ---- The sums --------------------------------------------------------------------------------

/// The moments of a shutter as they are summed, to be laid in a mode.
pub(crate) struct Sums {
    sums: Vec<u16>,
    samples: u16,
    mode: blend::Mode,
    summed: Summed,
    /// Where each moment is blended by itself: what lies beneath, for it to be
    /// blended onto; what that changed is summed, and it is put back as it was.
    over: Option<Over>,
    /// Where any moment drew.
    reach: Option<[u32; 4]>,
}

/// The moments of a shutter taken, to be laid.
struct Taken {
    summed: Sums,
    noted: places::Noted,
    /// All of them noted, for the card to blend with the frame it has.
    there: bool,
    /// The box of what was fetched of that frame, to be blended with here.
    beneath: Option<[u32; 4]>,
}

/// A copy of the canvas, made only of what the moments reach.
struct Over {
    picture: Pixmap,
    held: Option<[u32; 4]>,
}

fn within(inner: [u32; 4], outer: Option<[u32; 4]>) -> bool {
    outer.is_some_and(|o| o[0] <= inner[0] && o[1] <= inner[1] && o[2] >= inner[2] && o[3] >= inner[3])
}

/// What a moment drew.
struct Drew {
    /// The box round what is on its canvas; None where that is clear.
    drawn: Option<[u32; 4]>,
    /// An opacity left for the sum to take, 0 to 255.
    fade: Option<u32>,
    /// What it noted instead, the lowest first (the canvas is clear then), and
    /// how many bytes of it were cut out of the canvas.
    notes: Vec<places::Place>,
    cut: usize,
}

impl Drew {
    /// What it drew on its canvas noted after all, where it is a small part of
    /// it: cut out, and the canvas left clear.
    fn note_drawn(&mut self, canvas: &mut Pixmap) {
        let Some(b) = self.drawn.filter(|_| self.notes.is_empty()) else { return };
        let bytes = (b[2] - b[0]) as usize * (b[3] - b[1]) as usize * 4;
        if bytes * 2 > canvas.data().len() {
            return;
        }
        let Some(own) = lay::cut_box(canvas, b) else { return };
        self.notes.push(places::Place { fade: self.fade.take().unwrap_or(255), ..places::Place::part(own, (b[0], b[1])) });
        self.drawn = None;
        self.cut += bytes;
    }
}

impl Sums {
    /// What one moment drew, added, or put with the rest that is noted.
    fn take_or_note(&mut self, canvas: &Pixmap, picture: &mut Pixmap, drew: Drew, noted: &mut places::Noted) {
        if drew.notes.is_empty() {
            self.take(canvas, picture, drew.drawn, drew.fade);
            return;
        }
        noted.push(drew.notes);
        if noted.full() {
            self.add_noted(canvas, noted);
        }
    }

    fn add_noted(&mut self, canvas: &Pixmap, noted: &mut places::Noted) {
        if let Some(b) = noted.add(&mut self.sums, self.summed, canvas, self.mode) {
            self.reach = Some(lay::union(self.reach, b));
        }
    }

    /// What one moment drew, added -- `fade` of 255ths of it -- and its picture
    /// left clear. `drawn`: the box round it, None where it drew nothing.
    fn take(&mut self, canvas: &Pixmap, picture: &mut Pixmap, drawn: Option<[u32; 4]>, fade: Option<u32>) {
        let Some(over) = &mut self.over else {
            if let Some(b) = drawn {
                match fade {
                    _ if self.summed == Summed::Sides => lay::add_sides_and_clear_box(&mut self.sums, picture, b, fade.unwrap_or(255)),
                    Some(o) if o < 255 => lay::add_faded_and_clear_box(&mut self.sums, picture, b, o),
                    _ => lay::add_and_clear_box(&mut self.sums, picture, b),
                }
                self.reach = Some(lay::union(self.reach, b));
            }
            return;
        };
        if let Some(b) = over.lay(canvas, picture, drawn, 1.0, self.mode, None) {
            lay::add_change_and_undo_box(&mut self.sums, &mut over.picture, canvas, b);
            self.reach = Some(lay::union(self.reach, b));
        }
    }
}

impl Over {
    /// A picture blended onto it, and left clear. The box that changed.
    fn lay(&mut self, canvas: &Pixmap, picture: &mut Pixmap, drawn: Option<[u32; 4]>, opacity: f32, mode: blend::Mode, clip: Option<&Mask>) -> Option<[u32; 4]> {
        // Revealing what lies beneath, a moment with nothing drawn keeps none.
        let all = [0, 0, canvas.width(), canvas.height()];
        let reveals = mode == blend::Mode::Qt(tiny_skia::BlendMode::DestinationIn);
        let b = if reveals { all } else { drawn? };
        if !within(b, self.held) {
            let held = lay::union(self.held, b);
            lay::copy_box(&mut self.picture, canvas, held);
            self.held = Some(held);
        }
        blend::lay_within(&mut self.picture, picture, drawn, opacity, mode, clip)
    }
}

// ---- The lanes ---------------------------------------------------------------------------------

/// What the lanes' pictures may take together, as sampleRegion holds them.
const BUDGET: u64 = 384 << 20;
/// Held by the lanes of the frames now being drawn.
static HELD: AtomicU64 = AtomicU64::new(0);
/// Lanes are taken where the moments left would take this long (ms) here.
pub(crate) const WORTH_LANES: f64 = 6.0;

thread_local! {
    /// A lane's own thread: what it draws takes no lanes of its own.
    static IN_LANE: Cell<bool> = const { Cell::new(false) };
}

/// A share of the budget for one frame's lanes, given back when dropped.
struct Reserved {
    count: usize,
    bytes: u64,
}

impl Reserved {
    fn new(width: u32, height: u32, samples: usize) -> Option<Reserved> {
        let pixels = u64::from(width) * u64::from(height);
        if samples < 2 || share::processors() < 2 || pixels < 65536 {
            return None;
        }
        let each = pixels * 16;
        let wanted = share::processors().min(samples) as u64;
        let mut used = HELD.load(Ordering::Relaxed);
        loop {
            let lanes = (BUDGET.saturating_sub(used) / each).min(wanted);
            if lanes < 2 {
                return None;
            }
            match HELD.compare_exchange_weak(used, used + lanes * each, Ordering::Relaxed, Ordering::Relaxed) {
                Ok(_) => return Some(Reserved { count: lanes as usize, bytes: lanes * each }),
                Err(now) => used = now,
            }
        }
    }
}

impl Drop for Reserved {
    fn drop(&mut self) {
        HELD.fetch_sub(self.bytes, Ordering::Relaxed);
    }
}

type Pictures = HashMap<(Wtf8, u64), Option<Arc<Still>>>;
type DataKeys = HashMap<Wtf8, (usize, usize, u64, u64)>;

/// One moment of the shutter for a lane to draw onto `canvas`.
struct Job {
    scene: Arc<Scene>,
    what: What,
    /// The Main whose sound is heard, and when, where `scene` is a group's.
    heard: Option<(Arc<Scene>, f64)>,
    packs: Arc<Packs>,
    footage: HashMap<Wtf8, Footage>,
    pictures: Pictures,
    data_keys: DataKeys,
    texts: Arc<text::Docs>,
    canvas: Pixmap,
    at: f64,
    center: f64,
    alone: bool,
    note: bool,
    trust_boxes: bool,
    cover_culling: bool,
    behind: bool,
    /// The layers' pictures kept with those of the renderer it draws for: one
    /// the same at every moment is made once, not by each lane.
    shelf: keys::Shelf,
    manner: Manner,
}

/// What all the jobs of a frame's lanes have in common.
struct Order {
    scene: Arc<Scene>,
    what: What,
    heard: Option<(Arc<Scene>, f64)>,
    texts: Arc<text::Docs>,
    center: f64,
    alone: bool,
    note: bool,
    behind: bool,
}

impl Order {
    fn job(&self, renderer: &Renderer, at: f64, canvas: Pixmap) -> Job {
        Job {
            scene: self.scene.clone(),
            what: self.what.clone(),
            heard: self.heard.clone(),
            packs: renderer.packs.clone(),
            footage: renderer.footage.clone(),
            pictures: renderer.pictures.clone(),
            data_keys: renderer.data_keys.clone(),
            texts: self.texts.clone(),
            canvas,
            at,
            center: self.center,
            alone: self.alone,
            note: self.note,
            trust_boxes: renderer.trust_boxes,
            cover_culling: renderer.cover_culling,
            behind: self.behind,
            shelf: renderer.rasters.shelf().clone(),
            manner: Manner::of(renderer),
        }
    }
}

/// How the renderer the lanes draw for was asked to draw.
#[derive(Clone)]
struct Manner {
    dragged: Vec<Wtf8>,
    sized: Vec<Wtf8>,
    changing: Vec<Wtf8>,
    interactive: bool,
    quick: bool,
    stop: Option<Arc<std::sync::atomic::AtomicBool>>,
    files: u64,
    decoded: keys::Decoded,
    made_for: f64,
    sub_view: Option<(f64, f64, f64, f64)>,
    region: Option<(u32, u32, u32, u32)>,
    volume_window: (f64, f64),
    looks: Arc<[usize]>,
    moments: Option<Arc<crate::wanted::Moments>>,
    fields: Vec<Arc<crate::repeat::Field>>,
    telling: Vec<((u64, u64, u64), bool)>,
    blur_cap: usize,
    boxed_in: bool,
    unplaced: bool,
    moved: bool,
}

impl Manner {
    fn of(r: &Renderer) -> Manner {
        Manner {
            dragged: r.dragged.clone(),
            sized: r.sized.clone(),
            changing: r.changing.clone(),
            interactive: r.interactive,
            quick: r.quick,
            stop: r.stop.clone(),
            files: r.files,
            decoded: r.decoded.clone(),
            made_for: r.made_for,
            sub_view: r.sub_view,
            region: r.region,
            volume_window: r.volume_window,
            looks: r.looks.clone(),
            moments: r.moments.clone(),
            fields: r.fields.clone(),
            telling: r.telling.clone(),
            blur_cap: r.blur_cap,
            boxed_in: r.boxed_in,
            unplaced: r.unplaced,
            moved: r.moved,
        }
    }

    fn take(self, r: &mut Renderer) {
        (r.dragged, r.sized, r.changing) = (self.dragged, self.sized, self.changing);
        (r.files, r.decoded) = (self.files, self.decoded);
        r.set_interactive(self.interactive);
        (r.made_for, r.sub_view, r.region, r.volume_window, r.looks) = (self.made_for, self.sub_view, self.region, self.volume_window, self.looks);
        (r.moments, r.fields, r.telling) = (self.moments, self.fields, self.telling);
        (r.blur_cap, r.boxed_in, r.unplaced, r.moved) = (self.blur_cap, self.boxed_in, self.unplaced, self.moved);
        r.set_quick(self.quick);
        r.set_stop(self.stop);
    }
}

/// A lane's picture back, with the files it has read.
struct Sample {
    lane: usize,
    drawn: std::thread::Result<Drawn>,
}

struct Drawn {
    canvas: Pixmap,
    drew: Drew,
    pictures: Pictures,
    data_keys: DataKeys,
    /// How long it took, in ms.
    took: f64,
    /// How it fell short of its moment: given up, or drawn with a layer's
    /// last picture (Renderer::gave_up, Renderer::lacked).
    gave_up: bool,
    lacked: bool,
}

/// The lanes of a renderer: threads that live as long as it keeps them.
#[derive(Default)]
pub(crate) struct Lanes {
    jobs: Vec<Sender<Job>>,
    drawn: Option<(Sender<Sample>, Receiver<Sample>)>,
}

impl Lanes {
    /// Up to `count` lanes standing; how many there are.
    fn grow(&mut self, count: usize) -> usize {
        let (back, _) = self.drawn.get_or_insert_with(channel);
        while self.jobs.len() < count {
            let (jobs, taken) = channel::<Job>();
            let (lane, back) = (self.jobs.len(), back.clone());
            let started = std::thread::Builder::new().name(format!("motion sample {}", lane + 1)).stack_size(8 << 20).spawn(move || run(lane, taken, back));
            if started.is_err() {
                break;
            }
            self.jobs.push(jobs);
        }
        self.jobs.len().min(count)
    }
}

/// One lane: a renderer of its own, drawing the moments it is handed.
fn run(lane: usize, jobs: Receiver<Job>, drawn: Sender<Sample>) {
    IN_LANE.with(|l| l.set(true));
    // What it draws, it draws whole: with the lanes together at work on every
    // processor there is, a part handed to the program's shared workers would
    // only stand in line there behind the other lanes' parts.
    let _alone = crate::share::join_workers(0.0);
    let mut renderer = Renderer::new();
    renderer.motion_blur = false;
    for job in jobs {
        if !renderer.rasters.is_beside(&job.shelf) {
            renderer.rasters = keys::Rasters::beside(&job.shelf);
        }
        let _behind = job.behind.then(priority::behind);
        let picture = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            if !Arc::ptr_eq(&renderer.packs, &job.packs) {
                renderer.packs = job.packs;
            }
            job.manner.take(&mut renderer);
            renderer.footage = job.footage;
            renderer.pictures = job.pictures;
            renderer.data_keys = job.data_keys;
            renderer.letters.lend(&job.texts);
            renderer.trust_boxes = job.trust_boxes;
            renderer.cover_culling = job.cover_culling;
            renderer.rasters.begin_frame(renderer.made_for);
            bands::set_on(renderer.trust_boxes);
            let _heard = job.heard.as_ref().map(|(main, at)| sound::SoundMomentScope::new(main, *at));
            let mut canvas = job.canvas;
            let began = std::time::Instant::now();
            let drew = renderer.draw_moment(&mut canvas, &job.scene, &job.what, job.at, job.center, job.alone, job.note);
            let took = began.elapsed().as_secs_f64() * 1000.0;
            renderer.footage.clear();
            Drawn { canvas, drew, took, pictures: std::mem::take(&mut renderer.pictures), data_keys: std::mem::take(&mut renderer.data_keys), gave_up: renderer.gave_up, lacked: renderer.lacked }
        }));
        let lost = picture.is_err();
        if drawn.send(Sample { lane, drawn: picture }).is_err() || lost {
            return;
        }
    }
}

// ---- The renderer's part --------------------------------------------------------------------

impl Renderer {
    /// How many samples something that goes `travel` pixels while the shutter
    /// is open is drawn at: about four pixels from one to the next (enough.rs).
    pub(crate) fn samples_over(&self, travel: f64) -> usize {
        if travel < 0.5 || (self.blur_cap > 0 && travel < 2.0) {
            return 0;
        }
        match self.blur_cap {
            0 => enough::at_steps(travel),
            cap => enough::along(travel).max(2).min(cap),
        }
    }

    /// The runs of the pass that draws `order`, by the place in it each begins
    /// at, and all the layers of it drawn at more than one moment. `shown`:
    /// whether the pass draws a layer by itself at all.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn blur_runs(&mut self, s: &Scene, frames: &Frames, order: &[usize], windows: &[(f64, f64)], shown: &dyn Fn(usize) -> bool, first: usize, center: f64, width: u32, height: u32) -> (HashMap<usize, Run>, Vec<usize>, Vec<Slot>) {
        let mut runs = HashMap::new();
        let mut moving = Vec::new();
        let mut apart = Vec::new();
        let mut stretch: Vec<(usize, usize, (usize, usize))> = Vec::new();
        let close = |stretch: &mut Vec<(usize, usize, (usize, usize))>, runs: &mut HashMap<usize, Run>| {
            let wanted: Vec<(usize, usize)> = stretch.iter().map(|m| m.2).collect();
            for (from, to) in parted(&wanted) {
                let members = &stretch[from..to];
                runs.insert(members[0].0, Run { layers: members.iter().map(|m| m.1).collect(), last: members[members.len() - 1].0, samples: wanted[from..to].iter().map(|w| w.0).max().unwrap_or(0), told: false });
            }
            stretch.clear();
        };
        // Those next to one another that are drawn from what they tell. (One by itself is
        // drawn as the pass comes to it.)
        let mut telling: Vec<(usize, usize)> = Vec::new();
        let close_telling = |telling: &mut Vec<(usize, usize)>, runs: &mut HashMap<usize, Run>| {
            if let &[(first, _), .., (last, _)] = telling.as_slice() {
                runs.insert(first, Run { layers: telling.iter().map(|m| m.1).collect(), last, samples: 0, told: true });
            }
            telling.clear();
        };
        let lit = lights::scene_has_lights(s, center);
        for (place, &i) in order.iter().enumerate().skip(first) {
            let l = &s.layers[i];
            // What draws nothing now parts no run.
            if !shown(i) || !l.visible || l.casts_only() || l.kind == "audio" || center < l.start || center >= l.start + l.duration {
                continue;
            }
            let t = posterized(&self.packs, l, s, frames, i, (center - l.start).clamp(0.0, (l.duration - 1e-6).max(0.0)));
            let whole = windows.get(place).is_none_or(|w| w.0 <= -1e300 && w.1 >= 1e300);
            let matte = matte_source(s, i);
            // (None: it goes where nothing of it shows.)
            let seen = if l.motion_blur && l.kind != "group" { self.moments_seen(l, s, frames, i, t, center, width, height) } else { Some((0, false)) };
            let own = seen.map_or(0, |(samples, within)| if within { 0 } else { samples });
            if own > 0 {
                moving.push(i);
            }
            let mut shifts = 0;
            if let Some(m) = matte.filter(|&m| s.layers[m].kind != "group") {
                shifts = self.moments_of(s, frames, m, center, width, height);
                if shifts > 0 {
                    moving.push(m);
                }
            }
            let repeated = l.motion_blur && crate::repeat::makes_a_field(l);
            let alone = l.motion_blur && !repeated && self.told_alone(s, i, center, (width, height));
            let told = repeated || alone;
            let stands = l.motion_blur
                && whole
                && l.kind != "group"
                && l.kind != "effect"
                && laid_as(l) == blend::NORMAL
                && matte.is_none()
                && time_trails(&self.packs, l, frames, i, t).is_none();
            let plain = stands && !told;
            let shows = || !l.repeater_runs_late() && !crate::cover::ended(l, s.fps, t) && frames.value(i, slot::OPACITY as i32, t) > 0.0;
            if alone && stands && !(lit && lights::can_take_light(l)) {
                if !shows() {
                    continue;
                }
                if telling.len() == LONGEST {
                    close_telling(&mut telling, &mut runs);
                }
                close(&mut stretch, &mut runs);
                telling.push((place, i));
                continue;
            }
            // Nor does what is out of sight, wherever it goes.
            if seen.is_none() && stands && !repeated {
                continue;
            }
            close_telling(&mut telling, &mut runs);
            match seen {
                Some((samples, false)) if plain && samples > 0 => stretch.push((place, i, (samples, crate::repeater_range(l).len().max(1)))),
                _ => {
                    close(&mut stretch, &mut runs);
                    // Drawn at moments of its own, as the pass does it when it comes to it.
                    if own > 0 && !told && whole && !matches!(l.kind.as_bytes(), b"group" | b"effect") && shows() {
                        match matte {
                            None => apart.push(Slot { at: place, what: What::One(i), samples: own, mode: laid_as(l) }),
                            Some(m) if shifts > 0 => apart.push(Slot { at: place, what: What::Matted { owner: i, matte: m }, samples: own.max(shifts), mode: blend::of(l.blend_mode.as_bytes()) }),
                            Some(_) => {}
                        }
                    }
                }
            }
        }
        close(&mut stretch, &mut runs);
        close_telling(&mut telling, &mut runs);
        apart.extend(runs.iter().filter(|(_, run)| !run.told).map(|(&at, run)| Slot { at, what: run.what(), samples: run.samples, mode: blend::NORMAL }));
        (runs, moving, apart)
    }

    /// How many moments layer `i`'s own movement asks for (a group's: what
    /// moves in it, as well as where it stands); 0 where it stands still.
    pub(crate) fn moments_of(&mut self, s: &Scene, frames: &Frames, i: usize, center: f64, width: u32, height: u32) -> usize {
        let l = &s.layers[i];
        let t = posterized(&self.packs, l, s, frames, i, (center - l.start).clamp(0.0, (l.duration - 1e-6).max(0.0)));
        if l.kind != "group" {
            return if l.motion_blur { self.blur_samples(l, s, frames, i, t, center, width, height) } else { 0 };
        }
        let inside = crate::group_scene(s, i);
        let own = if group_blurs(l, &inside) { self.group_moments(l, s, frames, i, center, width, height) } else { 0 };
        let within = Frames::about(&inside, center);
        // (What is in one laid by its own transform shows where that puts it.)
        let unplaced = self.unplaced;
        self.unplaced |= crate::group_is_fitted(l);
        let most = (0..inside.layers.len())
            .filter(|&k| {
                let c = &inside.layers[k];
                c.visible && !c.casts_only() && c.group_id.is_empty() && center >= c.start && center < c.start + c.duration
            })
            .map(|k| self.moments_of(&inside, &within, k, center, width, height))
            .fold(own, usize::max);
        self.unplaced = unplaced;
        most
    }

    /// How many places a group laid by its own transform is laid at.
    pub(crate) fn group_moments(&mut self, l: &Layer, s: &Scene, frames: &Frames, i: usize, center: f64, width: u32, height: u32) -> usize {
        if !crate::group_is_fitted(l) {
            return 0;
        }
        let (sx, sy) = match self.sub_view {
            Some((sx, sy, ..)) => (sx, sy),
            None => (f64::from(width) / f64::from(s.width.max(1)), f64::from(height) / f64::from(s.height.max(1))),
        };
        let last_on = l.start + l.duration - 1e-6;
        let at = |moment: f64| frames.world_transform(i, moment.max(l.start).min(last_on));
        let (first, last) = (at(center + s.shutter_opens()), at(center + s.shutter_closes()));
        let [x, y, w, h] = l.group_box;
        let mut travel: f64 = 0.0;
        for (x, y) in [(x, y), (x + w, y), (x, y + h), (x + w, y + h), (x + w / 2.0, y + h / 2.0)] {
            let ((ax, ay), (bx, by)) = (first.map(x, y), last.map(x, y));
            travel = travel.max(((bx - ax) * sx).hypot((by - ay) * sy));
        }
        self.samples_over(travel)
    }

    /// The sums of `samples` moments on a canvas like this one, to be laid there in
    /// `mode`: what is `summed` of them.
    pub(crate) fn begin_sums(&mut self, canvas: &Pixmap, samples: usize, mode: blend::Mode, summed: Summed) -> Sums {
        let values = canvas.data().len() * summed.rows();
        // Kept clear from layer to layer, not made anew (a frame's worth of
        // pages to clear for each).
        let sums = match self.blur_sums.iter().position(|s| s.len() == values) {
            Some(at) => self.blur_sums.swap_remove(at),
            None => vec![0u16; values],
        };
        let over = (summed == Summed::Each).then(|| Over { picture: self.clear_picture(canvas.width(), canvas.height()), held: None });
        Sums { sums, samples: samples.clamp(1, 257) as u16, mode, summed, over, reach: None }
    }

    /// The mean of what was summed laid on the canvas (or, blended already, put
    /// in the place of what lies there). The box it changed.
    pub(crate) fn lay_mean(&mut self, canvas: &mut Pixmap, mut summed: Sums) -> Option<[u32; 4]> {
        if let Some(b) = summed.reach.filter(|_| summed.over.is_none() && summed.mode != blend::NORMAL) {
            // Blended once, from the sums (once.rs).
            let (row, how) = (canvas.width() as usize * 4, summed.summed);
            let [x0, y0, x1, y1] = b.map(|v| v as usize);
            let (stride, own) = (row * how.rows(), x0 * 4..x1 * 4);
            let (mode, samples) = (summed.mode, usize::from(summed.samples));
            share::rows2(&mut canvas.data_mut()[y0 * row..y1 * row], row, &mut summed.sums[y0 * stride..y1 * stride], stride, x1 - x0, #[inline(always)] |_, under, sums| {
                for (under, sums) in under.chunks_exact_mut(row).zip(sums.chunks_exact_mut(stride)) {
                    let (sums, past) = sums.split_at_mut(row);
                    once::lay(mode, &mut under[own.clone()], &mut sums[own.clone()], past.get_mut(own.clone()), samples);
                }
            });
        } else if let Some(b) = summed.reach {
            let mut mean = self.clear_picture(canvas.width(), canvas.height());
            if summed.over.is_some() {
                lay::add_times_box(&mut summed.sums, canvas, summed.samples, b);
            }
            lay::average_and_clear_box(&mut summed.sums, u64::from(summed.samples), &mut mean, b);
            if summed.over.is_some() {
                lay::copy_box(canvas, &mean, b);
                lay::clear_box(&mut mean, b);
            } else {
                lay::lay_within(canvas, &mut mean, Some(b), 1.0, tiny_skia::BlendMode::SourceOver, None);
            }
            self.give_back(mean, false);
        }
        if let Some(mut over) = summed.over.take() {
            if let Some(b) = over.held {
                lay::clear_box(&mut over.picture, b);
            }
            self.give_back(over.picture, false);
        }
        self.keep_sums(summed.sums);
        summed.reach
    }

    /// Sums that are clear again, for the next layer.
    fn keep_sums(&mut self, sums: Vec<u16>) {
        if self.blur_sums.len() < 3 {
            self.blur_sums.push(sums);
        }
    }

    /// What `what` draws at `at`, a moment of the shutter about the frame
    /// `center`, onto a clear picture: the box it drew in (None: nothing) and,
    /// `alone`, an opacity left for the sum to take.
    #[allow(clippy::too_many_arguments)]
    fn draw_moment(&mut self, onto: &mut Pixmap, s: &Scene, what: &What, at: f64, center: f64, alone: bool, note: bool) -> Drew {
        let blur = std::mem::replace(&mut self.motion_blur, false);
        self.last_laid = None;
        self.deferred_fade = None;
        self.notes.clear();
        (self.noting, self.notes_cut) = (note, 0);
        let mut within = None;
        match what {
            What::One(i) => {
                self.defer_fade = alone;
                self.paint(onto, s, at, Some(*i), center);
                self.defer_fade = false;
            }
            What::Run(layers) => {
                self.only = Some(layers.clone());
                self.paint(onto, s, at, None, center);
            }
            What::Matted { owner, matte } => within = Some(self.paint_matted(onto, s, *owner, *matte, at, center)),
            What::Faces(faces) => {
                faces.make(self, s, usize::MAX);
                within = Some(Some([0; 4]));
            }
            What::Together(pictures) => {
                pictures.make(self, s, center, usize::MAX);
                within = Some(Some([0; 4]));
            }
            What::Ahead(ahead) => {
                ahead.draw(self, s, center);
                within = Some(Some([0; 4]));
            }
        }
        self.motion_blur = blur;
        self.noting = false;
        let fade = self.deferred_fade.take();
        let laid = self.last_laid.take();
        let known = within.unwrap_or(laid);
        // Where it drew: the box its pass laid, or looked for.
        let drawn = match known {
            Some(b) => Some(b).filter(|b| b[2] > b[0] && b[3] > b[1]),
            None => lay::drawn_box(onto),
        };
        #[cfg(test)]
        crate::light_tests::DRAWN.with(|n| n.set(n.get() + self.notes_cut + drawn.map_or(0, |b| (b[2] - b[0]) as usize * (b[3] - b[1]) as usize * 4)));
        Drew { drawn, fade, notes: std::mem::take(&mut self.notes), cut: self.notes_cut }
    }

    /// Layer `owner` cut by its track matte onto a clear picture, each drawn on
    /// its own at `at`. The box it may have drawn in, when that is known.
    pub(crate) fn paint_matted(&mut self, onto: &mut Pixmap, s: &Scene, owner: usize, matte: usize, at: f64, center: f64) -> Option<[u32; 4]> {
        self.last_laid = None;
        self.paint(onto, s, at, Some(owner), center);
        // What the matte cuts stays within what the layer drew.
        let within = self.last_laid.take();
        let mut shape = self.clear_picture(onto.width(), onto.height());
        self.paint(&mut shape, s, at, Some(matte), center);
        crate::cut_by_matte(onto, &shape, s.layers[owner].track_matte_inverted);
        self.give_back(shape, true);
        within
    }

    /// Layer `owner` cut by its track matte as one act for the card, each drawn
    /// on its own and noted: at every moment of the shutter where it moves
    /// (`moves` and `shifts` of them, none for what stands still), else as it is
    /// at `frame`. Where both move, each moment is cut by its own; else the mean
    /// of the one by the other. None where a moment would be drawn here and sent
    /// there each time all the same.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn matted(&mut self, s: &Scene, (owner, matte): (usize, usize), (moves, shifts): (usize, usize), frame: f64, center: f64, size: (u32, u32), mode: blend::Mode) -> Option<staged::Act> {
        let both = moves > 0 && shifts > 0;
        // (A group on its own blurs what is in it itself.)
        let samples = |i: usize, own: usize| if both { moves.max(shifts) } else if s.layers[i].kind == "group" { 0 } else { own };
        let (of_owner, of_matte) = (samples(owner, moves), samples(matte, shifts));
        let moving = [(owner, of_owner), (matte, of_matte)].into_iter().filter(|&(_, samples)| samples > 0);
        let looks = moving.map(|(i, _)| i).filter(|&i| self.look_moves(s, i, center)).collect();
        let outer = std::mem::replace(&mut self.looks, looks);
        let act = (|| {
            let moments = self.noted_moments(s, owner, of_owner, frame, center, size)?;
            let by = self.noted_moments(s, matte, of_matte, frame, center, size)?;
            let cut = staged::Cut { by, samples: if both { 0 } else { of_matte.max(1) }, inverted: s.layers[owner].track_matte_inverted };
            Some(staged::Act { cut: Some(Arc::new(cut)), ..staged::Act::new(moments, of_owner.max(1), mode) })
        })();
        self.looks = outer;
        act
    }

    /// Layer `i` on its own noted at `samples` moments of the shutter, or once at
    /// `frame` with none. None where most of a moment is drawn here.
    fn noted_moments(&mut self, s: &Scene, i: usize, samples: usize, frame: f64, center: f64, size: (u32, u32)) -> Option<Vec<Vec<places::Place>>> {
        if samples == 0 {
            return Some(vec![self.noted_alone(s, frame, i, center, size)]);
        }
        let blur = std::mem::replace(&mut self.motion_blur, false);
        let mut moments = Vec::with_capacity(samples);
        for k in 0..samples {
            self.notes_cut = 0;
            moments.push(self.noted_alone(s, s.shutter_moment(center, k, samples), i, center, size));
            let worth = moments.last().is_some_and(|m| places::worth_noting(m, self.notes_cut, size, samples));
            if !worth || self.stopped() {
                break;
            }
        }
        self.motion_blur = blur;
        (moments.len() == samples).then_some(moments)
    }

    /// Layer `i` alone onto a clear picture, blurred where it moves (`samples`
    /// moments; a group blurs what is in it itself). The box it drew in, when
    /// that is known.
    pub(crate) fn paint_blurred(&mut self, onto: &mut Pixmap, s: &Scene, i: usize, samples: usize, center: f64) -> Option<[u32; 4]> {
        if samples == 0 || s.layers[i].kind == "group" {
            self.last_laid = None;
            self.paint(onto, s, center, Some(i), center);
            return self.last_laid.take();
        }
        Some(self.average(onto, s, &What::One(i), samples, center, blend::NORMAL, false).unwrap_or([0; 4]))
    }

    /// `what` drawn at `samples` moments of the shutter about the frame
    /// `center`, and their mean laid on the canvas in `mode`. The box that may
    /// have changed. `staging`: the canvas is one the card puts together, clear
    /// now, and the moments may be an act of it (staged.rs).
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn average(&mut self, canvas: &mut Pixmap, s: &Scene, what: &What, samples: usize, center: f64, mode: blend::Mode, staging: bool) -> Option<[u32; 4]> {
        // (What the pass itself has noted is not the moments'.)
        let outer = std::mem::take(&mut self.notes);
        let changed = self.average_of(canvas, s, what, samples, center, mode, staging);
        self.notes = outer;
        changed
    }

    #[allow(clippy::too_many_arguments)]
    fn average_of(&mut self, canvas: &mut Pixmap, s: &Scene, what: &What, samples: usize, center: f64, mode: blend::Mode, staging: bool) -> Option<[u32; 4]> {
        let known = self.as_averaged(s, what, center, mode);
        self.average_known(canvas, s, what, samples, center, mode, staging, known, None)
    }

    /// Whether it is laid alone, in one piece -- not repeated, given depth or blended moment
    /// by moment: a moment's opacity is taken as it is summed then; and those of its layers
    /// whose effects are read at each of its moments.
    pub(crate) fn as_averaged(&mut self, s: &Scene, what: &What, center: f64, mode: blend::Mode) -> (bool, Arc<[usize]>) {
        let alone = Summed::of(mode, 2) != Summed::Each && matches!(what, What::One(i) if self.in_one_piece(s, *i, center));
        (alone, self.looks_that_move(s, what, center))
    }

    /// The same where that is known. `most`: left alone where its first moment tells that all
    /// of them take longer than this, in ms, and that said.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn average_known(
        &mut self,
        canvas: &mut Pixmap,
        s: &Scene,
        what: &What,
        samples: usize,
        center: f64,
        mode: blend::Mode,
        staging: bool,
        known: (bool, Arc<[usize]>),
        most: Option<(f64, &mut Option<f64>)>,
    ) -> Option<[u32; 4]> {
        if !once::leaves(mode) && !staging {
            // Kept as much as each moment covers it: on the mean as much as they all do.
            let mut flat = self.clear_picture(canvas.width(), canvas.height());
            let within = self.average_known(&mut flat, s, what, samples, center, blend::NORMAL, false, known, most);
            let changed = blend::lay_within(canvas, &mut flat, Some(within.unwrap_or([0; 4])), 1.0, mode, None);
            self.give_back(flat, false);
            return changed;
        }
        let Taken { mut summed, mut noted, there, beneath } = self.take_moments(canvas, s, what, samples, center, mode, staging, known, most);
        if summed.reach.is_none() && (there || !noted.is_empty()) {
            self.lay_mean(canvas, summed);
            let blends = mode != blend::NORMAL;
            if staging && (there || !blends) {
                self.stage_act(staged::Act::new(noted.taken(), samples, mode));
                return None;
            }
            // (Where the card puts frames together, only a layer on its own --
            // one a matte cuts -- is averaged by itself, onto a clear canvas.)
            if staged::on() && !blends {
                return staged::perform(canvas, vec![staged::Act::new(noted.taken(), samples, mode)], self.input_depth > 0);
            }
            return noted.lay_mean(canvas, samples, mode);
        }
        summed.add_noted(canvas, &mut noted);
        let laid = self.lay_mean(canvas, summed);
        laid.map(|b| lay::union(beneath, b)).or(beneath)
    }

    /// The moments of what is to be blended once (once.rs) summed on a canvas like this one,
    /// which is clear, to be laid where the pass comes to it: told as `average_known` tells it
    /// where that takes longer than it should.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn sums_ahead(&mut self, canvas: &mut Pixmap, s: &Scene, what: &What, samples: usize, center: f64, mode: blend::Mode, known: (bool, Arc<[usize]>), most: (f64, &mut Option<f64>)) -> Option<places::Kept> {
        let Taken { mut summed, mut noted, .. } = self.take_moments(canvas, s, what, samples, center, mode, false, known, Some(most));
        let kept = if summed.reach.is_none() {
            noted.sums((canvas.width(), canvas.height()), summed.summed)
        } else {
            summed.add_noted(canvas, &mut noted);
            summed.reach.map(|b| places::Kept::cut(&mut summed.sums, canvas.width(), summed.summed, b))
        };
        self.keep_sums(summed.sums);
        kept
    }

    /// `what` at each of so many moments, summed for `mode` or noted.
    #[allow(clippy::too_many_arguments)]
    fn take_moments(
        &mut self,
        canvas: &mut Pixmap,
        s: &Scene,
        what: &What,
        samples: usize,
        center: f64,
        mode: blend::Mode,
        staging: bool,
        (alone, looks): (bool, Arc<[usize]>),
        mut most: Option<(f64, &mut Option<f64>)>,
    ) -> Taken {
        let (width, height) = (canvas.width(), canvas.height());
        let blends = mode != blend::NORMAL;
        let how = Summed::of(mode, samples);
        let alone = alone && how != Summed::Each;
        let moments: Vec<f64> = (0..samples).map(|k| s.shutter_moment(center, k, samples)).collect();
        let outer_looks = std::mem::replace(&mut self.looks, looks);
        let outer_moments = self.moments.replace(Arc::new(crate::wanted::Moments::new(moments.clone())));
        let mut summed = self.begin_sums(canvas, samples, mode, how);
        let mut picture = self.clear_picture(width, height);
        let mut lanes = true;
        let mut next = 0;
        // What can be laid a few rows at a time is noted, moment by moment, and
        // all of it laid at once (places.rs).
        let here = !staged::on() && once::leaves(mode);
        let mut note = self.places && (!blends || staging || here) && !matches!(what, What::Matted { .. });
        let mut noted = places::Noted::default();
        // Blended by the card, every moment has to be noted. Where one cannot be,
        // the frame so far is fetched, and they are blended with it here.
        let mut there = staging && blends && note;
        let mut beneath = None;
        if staging && blends && !there {
            beneath = self.realise(canvas);
        }
        // What a moment takes: as the last frame had it, else as the first
        // drawn here does.
        let name = what.name(s);
        let mut took = self.moments_took.get(&name).copied();
        while next < moments.len() && !self.stopped() {
            let left = moments.len() - next;
            if lanes && !there && left >= 2 && !self.gave_up && took.is_some_and(|ms| ms * left as f64 >= self.lanes_from) {
                match self.average_beside(&mut summed, &mut noted, canvas, s, what, &moments[next..], center, alone, note) {
                    Beside::Drawn(ms) => {
                        took = Some(ms);
                        next = moments.len();
                    }
                    Beside::Not => lanes = false,
                    Beside::Lost => {
                        // A lane gone: every moment drawn here after all.
                        summed.sums.fill(0);
                        summed.reach = None;
                        noted = places::Noted::default();
                        self.lanes = Lanes::default();
                        lanes = false;
                        next = 0;
                    }
                }
                continue;
            }
            let began = std::time::Instant::now();
            let mut drew = self.draw_moment(&mut picture, s, what, moments[next], center, alone, note);
            let all = began.elapsed().as_secs_f64() * 1000.0;
            took = Some(all);
            if let Some((_, told)) = most.take().filter(|&(most, _)| all * samples as f64 >= most) {
                *told = Some(all * samples as f64);
                if let Some(b) = drew.drawn {
                    lay::clear_box(&mut picture, b);
                }
                break;
            }
            if staging && note {
                drew.note_drawn(&mut picture);
            }
            note &= places::worth_noting(&drew.notes, drew.cut, (width, height), samples);
            if there {
                if note && drew.drawn.is_none() {
                    noted.push(drew.notes);
                    next += 1;
                    continue;
                }
                // From the first moment on, here.
                if let Some(b) = drew.drawn {
                    lay::clear_box(&mut picture, b);
                }
                (there, note, next) = (false, false, 0);
                noted = places::Noted::default();
                beneath = self.realise(canvas);
                continue;
            }
            summed.take_or_note(canvas, &mut picture, drew, &mut noted);
            next += 1;
        }
        if self.moments_took.len() >= REMEMBERED {
            self.moments_took.clear();
        }
        if let Some(ms) = took {
            self.moments_took.insert(name, ms);
        }
        self.give_back(picture, false);
        (self.looks, self.moments) = (outer_looks, outer_moments);
        Taken { summed, noted, there, beneath }
    }

    /// `what` at each of so many moments, for each to be blended with what lies where it is
    /// laid: cut out of `picture`, which is left clear. Told as `average_known` tells it where
    /// that takes longer than it should.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn moments_apart(&mut self, picture: &mut Pixmap, s: &Scene, what: &What, samples: usize, center: f64, looks: Arc<[usize]>, (most, told): (f64, &mut Option<f64>)) -> Vec<Option<(Pixmap, [u32; 4])>> {
        let moments: Vec<f64> = (0..samples).map(|k| s.shutter_moment(center, k, samples)).collect();
        let outer = (std::mem::replace(&mut self.looks, looks), self.moments.replace(Arc::new(crate::wanted::Moments::new(moments.clone()))));
        let mut each = Vec::with_capacity(samples);
        for (k, &at) in moments.iter().enumerate() {
            if self.stopped() {
                break;
            }
            let began = std::time::Instant::now();
            let drew = self.draw_moment(picture, s, what, at, center, false, false);
            each.push(drew.drawn.and_then(|b| Some((lay::cut_box(picture, b)?, b))));
            let all = began.elapsed().as_secs_f64() * 1000.0 * samples as f64;
            if k == 0 && all >= most {
                *told = Some(all);
                break;
            }
        }
        (self.looks, self.moments) = outer;
        each
    }

    /// Those moments, each blended with what lies on the canvas, and their mean put there.
    pub(crate) fn sum_apart(&mut self, canvas: &mut Pixmap, each: Vec<Option<(Pixmap, [u32; 4])>>, samples: usize, mode: blend::Mode) -> Option<[u32; 4]> {
        let mut summed = self.begin_sums(canvas, samples, mode, Summed::Each);
        let mut picture = self.clear_picture(canvas.width(), canvas.height());
        for moment in each {
            let drawn = moment.map(|(own, b)| {
                lay::put_back(&mut picture, &own, b);
                b
            });
            summed.take(canvas, &mut picture, drawn, None);
        }
        self.give_back(picture, false);
        self.lay_mean(canvas, summed)
    }

    /// The layers of `what` whose effects move something that shows while the
    /// shutter is open: theirs are read at each of its moments. Any other's
    /// stand as they are at the frame, as After Effects' do, and its picture is
    /// made once for all the moments.
    fn looks_that_move(&mut self, s: &Scene, what: &What, center: f64) -> Arc<[usize]> {
        let one;
        let layers: &[usize] = match what {
            What::One(i) => {
                one = [*i];
                &one
            }
            What::Run(layers) => layers,
            What::Matted { owner, matte } => {
                let two = [*owner, *matte];
                return two.into_iter().filter(|&i| self.look_moves(s, i, center)).collect();
            }
            What::Faces(_) | What::Together(_) | What::Ahead(_) => &[],
        };
        layers.iter().copied().filter(|&i| self.look_moves(s, i, center)).collect()
    }

    /// Whether what layer `i`'s effects do shows in motion while the shutter is
    /// open: seen from small pictures of the layer standing still with its
    /// effects as they are at five moments. Not where their mean looks like the
    /// one at the frame (a sweep that is slow, a colour that turns), nor where
    /// they change once from one look to another (grain, whose pattern is a
    /// frame's own, averages away).
    pub(crate) fn look_moves(&mut self, s: &Scene, i: usize, center: f64) -> bool {
        if let Some(moves) = self.look_found(s, i, center) {
            return moves;
        }
        // (Of copies that show it at other moments each is told by itself.)
        if crate::repeat::makes_a_field(&s.layers[i]) || self.may_tell(&s.layers[i]) {
            match self.field_known(&s.layers[i], center) {
                Some(field) => return field.looks_move(),
                None if crate::repeat::makes_a_field(&s.layers[i]) => return false,
                None => {}
            }
        }
        let (moments, key) = match self.look_of(s, i, center) {
            Look::Known(seen) => {
                self.look_ahead(s, i, center, seen);
                return seen.moves;
            }
            Look::Unseen(moments, key) => (moments, key),
        };
        // (A drag of it: as it was a moment ago.)
        if let Some(moves) = self.found_lately.as_ref().and_then(|looks| looks.lately(&s.layers[i].id, center)) {
            return moves;
        }
        if self.quick {
            // Answered at once, and exactly after.
            self.lacked = true;
            return false;
        }
        let rests = self.look_rests_between(s, i, center);
        let moves = !rests && {
            let seen = self.look_tested(s, i, moments, center, key);
            self.look_ahead(s, i, center, seen);
            seen.moves
        };
        if !self.stopped() {
            if let Some(k) = key.filter(|_| rests) {
                self.rasters.shelf().memory(|m| m.set_look(k, false));
            }
            if let Some(looks) = &self.found_lately {
                looks.seen(&s.layers[i].id, center, moves);
            }
        }
        moves
    }

    /// The look of layer `i` tested at the frame `at`, or the test waited for where
    /// another renderer is at it: a chain of effects run three times over. The answer
    /// is kept under `key`.
    fn look_tested(&mut self, s: &Scene, i: usize, moments: [f64; 5], at: f64, key: Option<u64>) -> Seen {
        let shelf = self.rasters.shelf().clone();
        let known = |key: u64| shelf.memory(|m| Some(Seen { moves: m.look(key)?, plainly: m.look(keys::mixed(key, PLAINLY))? }));
        let stop = self.stop.clone();
        let given_up = || stop.as_ref().is_some_and(|s| s.load(std::sync::atomic::Ordering::Relaxed));
        let making = match key.map(|key| shelf.found_or_making(key, &given_up, || known(key))) {
            Some(Ok(seen)) => return seen,
            Some(Err(making)) => making,
            None => None,
        };
        #[cfg(test)]
        LOOKED.with(|n| n.set(n.get() + 1));
        let seen = self.looks_show(s, &[(i, moments)], at)[0];
        if let Some(key) = key.filter(|_| !self.stopped()) {
            shelf.memory(|m| {
                m.set_look(key, seen.moves);
                m.set_look(keys::mixed(key, PLAINLY), seen.plainly);
            });
        }
        drop(making);
        seen
    }

    /// Whether the look of layer `i` can only stand still while the shutter is open
    /// about `center`: as it plainly does at the two frames, `APART` from one another,
    /// that lie about it, where all that its effects are told goes smoothly from the
    /// one to the other, no quicker than at them, and nothing else of the layer
    /// changes. So one frame in eight is tested of a film that is played or written.
    /// Of an effect that moves by itself a third is, `ASIDE` from the first: one that
    /// swings to and fro may stand still at two of them, at the ends of its way, but not
    /// at all three.
    ///
    /// They are the same whichever frame is drawn first: so is the picture. (While
    /// somebody works on it each frame is tested by itself, and at once.)
    fn look_rests_between(&mut self, s: &Scene, i: usize, center: f64) -> bool {
        let before = tested_before(i, center);
        if self.interactive || self.stays() || center == before {
            return false;
        }
        let tested = [before, before + APART, before + ASIDE];
        let told = |at: f64| Told::at(s, i, at, &self.packs);
        let Some(here) = told(center).filter(|here| !(here.alone && center == tested[2])) else { return false };
        let (Some(one), Some(other)) = (told(tested[0]), told(tested[1])) else { return false };
        here.lies_between(&one, &other)
            && tested[..if here.alone { 3 } else { 2 }].iter().all(|&at| match self.look_of(s, i, at) {
                Look::Known(seen) => seen.plainly,
                Look::Unseen(moments, key) => key.is_some() && self.look_tested(s, i, moments, at, key).plainly,
            })
    }

    /// The test some rounds after `center`, where that is one that is tested itself and
    /// seen to stand still, noted for when the frame being drawn is handed over
    /// (`look_on`): made only in its time, the lanes drawing the frames about it would
    /// all wait for it.
    fn look_ahead(&mut self, s: &Scene, i: usize, center: f64, seen: Seen) {
        let into = center - tested_before(i, center);
        if self.looks_ahead.is_none() || !seen.plainly || self.interactive || self.stays() || !(into == 0.0 || into == ASIDE) {
            return;
        }
        let at = center + AHEAD;
        if !matches!(self.look_of(s, i, at), Look::Unseen(_, Some(_))) {
            return;
        }
        let told = |at: f64| Told::at(s, i, at, &self.packs).is_some_and(|told| into == 0.0 || told.alone);
        if told(center) && told(at) {
            self.looks_ahead.get_or_insert_default().push((i, at));
        }
    }

    /// What was noted while the frame before was drawn (`render_ahead`) for others after
    /// it, looked at now that nobody waits for this renderer.
    pub fn look_on(&mut self, s: &Scene) {
        let Some(noted) = self.looks_ahead.take().filter(|noted| !noted.is_empty()) else { return };
        let expanded = crate::instances::expand(s);
        let s: &Scene = &expanded;
        let alone = crate::isolates(s).then(|| crate::isolated_scene(s));
        let s = alone.as_ref().unwrap_or(s);
        let depth = std::mem::replace(&mut self.depth, 1);
        for (i, at) in noted {
            if self.stopped() {
                break;
            }
            let shown = crate::with_shown(s, at);
            let s = shown.as_ref().unwrap_or(s);
            let made_for = std::mem::replace(&mut self.made_for, at);
            if let Look::Unseen(moments, Some(key)) = self.look_of(s, i, at) {
                // (Not where another is at it.)
                if let Err(Some(making)) = self.rasters.shelf().clone().found_or_making(key, &|| true, || None::<()>) {
                    drop(making);
                    self.look_tested(s, i, moments, at, Some(key));
                }
            }
            self.made_for = made_for;
        }
        self.depth = depth;
    }

    /// The same looked at for several layers at once, before they are drawn: all
    /// their small pictures are asked of the card, and then waited for once. The
    /// answers are kept, for when each is drawn.
    pub(crate) fn foresee_looks(&mut self, s: &Scene, layers: &[usize], center: f64) {
        if self.quick || layers.len() < 2 || !self.stays() {
            return;
        }
        let mut unseen = Vec::new();
        let mut keys = Vec::new();
        for &i in layers {
            if crate::repeat::makes_a_field(&s.layers[i]) || self.tells(s, i, center, 0.0) || self.found_lately.as_ref().is_some_and(|looks| looks.knows(&s.layers[i].id, center)) {
                continue;
            }
            if let Look::Unseen(moments, Some(key)) = self.look_of(s, i, center) {
                unseen.push((i, moments));
                keys.push(key);
            }
        }
        if unseen.len() < 2 {
            return;
        }
        let shows = self.looks_show(s, &unseen, center);
        if !self.stopped() {
            if let Some(looks) = &self.found_lately {
                unseen.iter().zip(&shows).for_each(|(&(i, _), seen)| looks.seen(&s.layers[i].id, center, seen.moves));
            }
            self.rasters.shelf().memory(|m| keys.into_iter().zip(shows).for_each(|(k, seen)| m.set_look(k, seen.moves)));
        }
    }

    /// Whether layer `i`'s look moves as far as that is known without looking.
    fn look_of(&mut self, s: &Scene, i: usize, center: f64) -> Look {
        let l = &s.layers[i];
        let still = Look::Known(Seen { moves: false, plainly: true });
        if !l.motion_blur || matches!(l.kind.as_bytes(), b"group" | b"effect" | b"audio" | b"model") || self.trying.is_some() {
            return still;
        }
        let hosts = host::host_effects();
        let hosted = hosts.as_deref().is_some_and(|h| host::hosted(h, l).next().is_some());
        if !keys::chain_may_vary(l, &self.packs, hosted) {
            return still;
        }
        let frames = Frames::about(s, center);
        let (opens, closes) = (s.shutter_opens(), s.shutter_closes());
        let moments = [0.0, 0.25, 0.5, 0.75, 1.0].map(|k| center + opens + (closes - opens) * k);
        let own_time = |at: f64| posterized(&self.packs, l, s, &frames, i, (at - l.start).clamp(0.0, (l.duration - 1e-6).max(0.0)));
        let does = |at: f64| keys::chain_key(l, s, &frames, i, own_time(at), &self.packs, hosts.as_deref());
        let held = does(center);
        let each = moments.map(does);
        if held.is_some() && each.iter().all(|k| *k == held) {
            return still;
        }
        // The answer kept, by all that decides it.
        let key = held.zip(each.into_iter().collect::<Option<Vec<u64>>>()).map(|(held, each)| {
            let mut h = std::collections::hash_map::DefaultHasher::new();
            (names::of_layer(l), held, each, center.to_bits(), s.width, s.height, self.files).hash(&mut h);
            format!("{:?}", frames.world_transform(i, center)).hash(&mut h);
            h.finish()
        });
        let known = |k: u64| self.rasters.shelf().memory(|m| Some(Seen { moves: m.look(k)?, plainly: m.look(keys::mixed(k, PLAINLY)).unwrap_or(false) }));
        match key.and_then(known) {
            Some(seen) => Look::Known(seen),
            None => Look::Unseen(moments, key),
        }
    }

    /// Whether the looks of these layers, at five moments each, show in motion.
    fn looks_show(&mut self, s: &Scene, layers: &[(usize, [f64; 5])], center: f64) -> Vec<Seen> {
        let size = |v: i32| (v.max(1) as u32).div_ceil(SMALLER).max(1);
        let (width, height) = (size(s.width), size(s.height));
        // Each picture as the whole frame would have it, whatever part of it is
        // being drawn and however it was asked for.
        let _untimed = crate::timing::Untimed::new();
        let view = self.sub_view.take();
        let region = self.region.take();
        let blur = std::mem::replace(&mut self.motion_blur, false);
        let interactive = std::mem::replace(&mut self.interactive, false);
        let made = self.making;
        let fell = (self.gave_up, self.lacked);
        let costs = self.layer_costs.take();
        crate::card::begin_test();
        // Several on their way at a time: while the card draws the pictures of
        // one, the next are asked for, and none is waited for alone.
        let mut shows = Vec::with_capacity(layers.len());
        let mut asked = std::collections::VecDeque::new();
        let mut coming = layers.iter();
        loop {
            let next = coming.next().map(|(i, moments)| (*i, moments, self.effects_at(s, *i, moments, center, (width, height))));
            let more = next.is_some();
            asked.extend(next);
            if more && asked.len() <= SIDE_BY_SIDE {
                continue;
            }
            let Some((i, moments, begun)) = asked.pop_front() else { break };
            shows.push(self.look_shows(s, i, moments, center, (width, height), begun));
        }
        self.layer_costs = costs;
        (self.gave_up, self.lacked) = fell;
        self.making = made;
        (self.sub_view, self.region, self.motion_blur, self.interactive) = (view, region, blur, interactive);
        shows
    }

    /// The same of one of them, on pictures `size` large, of which `begun` are
    /// those made first.
    fn look_shows(&mut self, s: &Scene, i: usize, moments: &[f64; 5], center: f64, size: (u32, u32), begun: Begun) -> Seen {
        const RESTS: Seen = Seen { moves: false, plainly: true };
        let Begun { looking, came, rests } = begun;
        if rests {
            return RESTS;
        }
        self.looking = Some(looking);
        let only_laid = came.is_none();
        if let Some([held, first, last]) = came {
            // Seen by what the effects make of it, wherever that is laid.
            if near(&held, &first, SURE) && near(&held, &last, SURE) {
                self.looking = None;
                return RESTS;
            }
            if !self.stays() {
                // (Not by these three alone, were they halfway from one to the other: a line
                // where two cards meet may show only between them.)
                let [second, third, fourth] = [moments[1], moments[2], moments[3]].map(|at| if (at - center).abs() < 1e-9 { held.clone() } else { self.bare_at(s, i, at, center, size) });
                if rests_in_the_mean([&first, &second, &third, &fourth, &last], &held) {
                    self.looking = None;
                    // (Of this frame alone: a card that turns does not at the next, seen
                    // from its edge, nor does what only begins to move.)
                    return Seen { plainly: false, ..RESTS };
                }
            }
        }
        // As the shutter opens and closes, against how it stands at the
        // frame; and where that is not alike, at the moments between.
        let [held, first, last] = [center, moments[0], moments[4]].map(|at| self.look_laid(s, i, at, center, size));
        let plainly = only_laid && plainly_alike(&first, &held) && plainly_alike(&last, &held);
        let mut laid = vec![held.clone(), first.clone(), last.clone()];
        let moves = (!alike(&first, &held) || !alike(&last, &held)) && {
            let mut small = |at: f64| if (at - center).abs() < 1e-9 { held.clone() } else { self.look_laid(s, i, at, center, size) };
            let each = [first.clone(), small(moments[1]), small(moments[2]), small(moments[3]), last.clone()];
            laid.extend(each[1..4].iter().cloned());
            each.windows(2).filter(|two| !alike(&two[0], &two[1])).count() > 1 && !alike_in_the_mean(&each, &held)
        };
        self.looking = None;
        // The pictures kept clear for the next.
        drop((held, first, last));
        for l in laid {
            if let (Ok(still), Some(b)) = (Arc::try_unwrap(l.picture), l.within) {
                if !still.is_there() {
                    let mut picture = still.into_pixels();
                    lay::clear_box(&mut picture, b);
                    self.give_back(picture, false);
                }
            }
        }
        Seen { moves, plainly }
    }

    /// Layer `i` alone with its effects as they are at `at`, laid as the frame
    /// has it: on its way where the card draws it.
    fn look_laid(&mut self, s: &Scene, i: usize, at: f64, center: f64, size: (u32, u32)) -> Laid {
        self.trying = Some(at);
        let mut picture = self.clear_picture(size.0, size.1);
        let mut there = None;
        // The part of it anything was drawn in: all of it where that is not
        // told.
        let mut within = Some([0, 0, size.0, size.1]);
        if self.stays() {
            let mut acts = vec![staged::Act::new(vec![self.noted_alone(s, center, i, center, size)], 1, blend::NORMAL)];
            if !staged::little(&acts, size) {
                there = staged::hold(&mut acts, size);
            }
            if there.is_none() {
                within = staged::perform(&mut picture, acts, true);
            }
        } else {
            self.last_laid = None;
            self.paint(&mut picture, s, center, Some(i), center);
            within = Some(self.last_laid.take().unwrap_or_else(|| lay::drawn_box(&picture).unwrap_or([0; 4])));
        }
        self.trying = None;
        let made = there.unwrap_or_else(|| Arc::new(picture.into()));
        made.fetch();
        Laid { picture: made, within }
    }

    /// What layer `i`'s effects make of it at the frame, as the shutter opens
    /// and as it closes, on its way where the card makes it. Where the three are
    /// near to one another it can only look alike wherever it is laid -- which is
    /// asked before any of it is laid. Laying it reads between its pixels, fades
    /// it, blurs it by the lens: each a mean of what is there, and the means of
    /// two pictures are no further apart than the pictures are. (Not so where a
    /// light or a picture cast on it is laid over it, nor of more than one copy
    /// of it: none are made then.)
    fn effects_at(&mut self, s: &Scene, i: usize, moments: &[f64; 5], center: f64, size: (u32, u32)) -> Begun {
        let l = &s.layers[i];
        let frames = Frames::about(s, center);
        if s.linear_light || !l.projection().picture.is_empty() || extrude::depth(l, &frames, i, center - l.start) > 0.0 || (lights::can_take_light(l) && lights::scene_has_lights(s, center)) {
            return Begun::default();
        }
        // Three times a long chain of effects over a large layer is as much work as a
        // preview's frame itself: seen a quarter as large first, where one that hardly
        // moves shows it.
        if !self.stays() && self.looks_heavy(s, i, &frames, center) {
            let half = (size.0.div_ceil(2), size.1.div_ceil(2));
            let (_, [held, first, last]) = self.effects_made(s, i, moments, center, half, 2 * SMALLER);
            if near(&held, &first, NO_FARTHER) && near(&held, &last, NO_FARTHER) {
                return Begun { rests: true, ..Begun::default() };
            }
        }
        let (looking, came) = self.effects_made(s, i, moments, center, size, SMALLER);
        Begun { looking, came: Some(came), rests: false }
    }

    /// Whether it is much work to make the pictures that show if layer `i` moves.
    fn looks_heavy(&mut self, s: &Scene, i: usize, frames: &Frames, center: f64) -> bool {
        let l = &s.layers[i];
        let bounds = self.layer_bounds(l, s, frames, i, center - l.start);
        let w = frames.world_transform(i, center);
        // How many times larger the frame has what lies about its middle, seen in
        // perspective or not.
        let away = w.m13() * (bounds.x + bounds.w / 2.0) + w.m23() * (bounds.y + bounds.h / 2.0) + w.m33();
        let whole = w.m11() * (w.m22() * w.m33() - w.m23() * w.dy()) - w.m12() * (w.m21() * w.m33() - w.m23() * w.dx()) + w.m13() * (w.m21() * w.dy() - w.m22() * w.dx());
        let grown = whole.abs() / away.powi(3);
        away > 0.0 && bounds.w * bounds.h * grown / f64::from(SMALLER * SMALLER) * recipe::awake(l, frames, i) as f64 >= HEAVY
    }

    /// What layer `i`'s effects make of it at the frame, as the shutter opens and as it
    /// closes, on pictures `smaller` times smaller than the Main's, `size` being the
    /// frame's.
    fn effects_made(&mut self, s: &Scene, i: usize, moments: &[f64; 5], center: f64, size: (u32, u32), smaller: u32) -> (Looking, [Vec<Came>; 3]) {
        self.looking = Some(Looking { smaller, ..Looking::default() });
        let came = [center, moments[0], moments[4]].map(|at| self.bare_at(s, i, at, center, size));
        (self.looking.take().unwrap_or_default(), came)
    }

    /// The same as they are at the one moment `at`, in the test being made.
    fn bare_at(&mut self, s: &Scene, i: usize, at: f64, center: f64, size: (u32, u32)) -> Vec<Came> {
        self.trying = Some(at);
        if let Some(looking) = self.looking.as_mut() {
            (looking.bare, looking.came) = (true, Vec::new());
        }
        if self.stays() {
            self.noted_alone(s, center, i, center, size);
        } else {
            let mut picture = self.clear_picture(size.0, size.1);
            self.last_laid = None;
            self.paint(&mut picture, s, center, Some(i), center);
            // (As a rule nothing at all was drawn on it.)
            let laid = self.last_laid.take();
            if let Some(b) = laid {
                lay::clear_box(&mut picture, b);
            }
            self.give_back(picture, laid.is_none());
        }
        self.trying = None;
        let came = self.looking.as_mut().map(|looking| (std::mem::take(&mut looking.bare), std::mem::take(&mut looking.came)).1);
        came.unwrap_or_default()
    }

    /// Whether layer `i` drawn alone is one picture laid at its opacity.
    fn in_one_piece(&self, s: &Scene, i: usize, center: f64) -> bool {
        let l = &s.layers[i];
        let frames = Frames::new(s);
        let t = center - l.start;
        repeater_copies(l) == 1 && l.kind != "group" && [t + s.shutter_opens(), t, t + s.shutter_closes()].iter().all(|&at| extrude::depth(l, &frames, i, at) <= 0.0)
    }

    /// Whether lanes may work for this renderer.
    pub(crate) fn may_take_lanes(&self) -> bool {
        // (Waited for by the only worker there is, they would wait for it.)
        self.sample_lanes && self.input_depth == 0 && !IN_LANE.with(Cell::get) && rayon::current_num_threads() >= 2
    }

    /// The moments drawn by lanes at once, and summed as they come back: whole
    /// numbers add the same in any order.
    #[allow(clippy::too_many_arguments)]
    fn average_beside(&mut self, summed: &mut Sums, noted: &mut places::Noted, canvas: &Pixmap, s: &Scene, what: &What, moments: &[f64], center: f64, alone: bool, note: bool) -> Beside {
        if !self.may_take_lanes() {
            return Beside::Not;
        }
        let (width, height) = (canvas.width(), canvas.height());
        let Some(reserved) = Reserved::new(width, height, moments.len()) else { return Beside::Not };
        let lanes = self.lanes.grow(reserved.count);
        if lanes < 2 {
            return Beside::Not;
        }
        let order = self.order(s, what, center, alone, note);
        let mut next = 0;
        let mut out = 0;
        let mut took = 0.0;
        while next < lanes.min(moments.len()) {
            let picture = self.clear_picture(width, height);
            out += usize::from(self.lanes.jobs[next].send(order.job(self, moments[next], picture)).is_ok());
            next += 1;
        }
        let mut lost = out < next;
        while out > 0 && !lost {
            let Some(Ok(sample)) = self.lanes.drawn.as_ref().map(|(_, back)| back.recv()) else {
                lost = true;
                break;
            };
            out -= 1;
            let drawn = match sample.drawn {
                Ok(drawn) => drawn,
                Err(why) => {
                    // What the others still send belongs to no frame.
                    self.lanes = Lanes::default();
                    std::panic::resume_unwind(why);
                }
            };
            took += drawn.took / moments.len() as f64;
            let (mut picture, drew) = self.back_from(drawn);
            summed.take_or_note(canvas, &mut picture, drew, noted);
            if next < moments.len() && !self.gave_up {
                lost = self.lanes.jobs[sample.lane].send(order.job(self, moments[next], picture)).is_err();
                out += usize::from(!lost);
                next += 1;
            } else {
                self.give_back(picture, false);
            }
        }
        if lost {
            Beside::Lost
        } else {
            Beside::Drawn(took)
        }
    }

    /// `what`, whose parts are taken by whoever comes for the next, worked at by the
    /// lanes until none of them is left: as many as there are `parts`, each as large as
    /// `size` at most. How long that took all of them together, in ms; None where there
    /// are no lanes to be had for it, or one was lost.
    pub(crate) fn beside(&mut self, s: &Scene, what: &What, parts: usize, (width, height): (u32, u32), center: f64) -> Option<f64> {
        if !self.may_take_lanes() {
            return None;
        }
        let reserved = Reserved::new(width.max(256), height.max(256), parts)?;
        let lanes = self.lanes.grow(reserved.count);
        if lanes < 2 {
            return None;
        }
        let order = self.order(s, what, center, false, false);
        let (mut out, mut took) = (0, 0.0);
        for lane in 0..lanes {
            let Some(nowhere) = Pixmap::new(1, 1) else { break };
            out += usize::from(self.lanes.jobs[lane].send(order.job(self, center, nowhere)).is_ok());
        }
        let mut whole = out == lanes;
        while out > 0 {
            let Some(Ok(sample)) = self.lanes.drawn.as_ref().map(|(_, back)| back.recv()) else {
                whole = false;
                break;
            };
            out -= 1;
            match sample.drawn {
                Ok(drawn) => {
                    took += drawn.took;
                    self.back_from(drawn);
                }
                Err(why) => {
                    // What the others still send belongs to no frame.
                    self.lanes = Lanes::default();
                    std::panic::resume_unwind(why);
                }
            }
        }
        if !whole {
            self.lanes = Lanes::default();
        }
        whole.then_some(took)
    }

    /// What the lanes are to draw, as this renderer would.
    fn order(&mut self, s: &Scene, what: &What, center: f64, alone: bool, note: bool) -> Order {
        // A group's layers hear what the Main sounds like where it stands.
        let moment = sound::current_moment();
        // SAFETY: the Main being painted, up the stack from here.
        let main = unsafe { moment.scene() }.filter(|main| !std::ptr::eq(*main, s));
        let heard = main.map(|main| (Arc::new(main.clone()), moment.frame));
        // The texts laid out here once and lent to the lanes: a lane's own fonts
        // take a tenth of a second over their first.
        let on_screen = || s.layers.iter().map(|l| &**l).filter(|l| l.kind == "text" && l.visible && center >= l.start && center < l.start + l.duration);
        for l in on_screen() {
            let _ = self.letters.doc(l);
        }
        let texts = Arc::new(self.letters.laid_for(on_screen()));
        Order { scene: Arc::new(s.clone()), what: what.clone(), heard, texts, center, alone, note, behind: priority::lowered() }
    }

    /// What a lane hands back, the files it has read kept.
    fn back_from(&mut self, drawn: Drawn) -> (Pixmap, Drew) {
        for (key, value) in drawn.pictures {
            self.pictures.entry(key).or_insert(value);
        }
        self.data_keys.extend(drawn.data_keys);
        self.gave_up |= drawn.gave_up;
        self.lacked |= drawn.lacked;
        (drawn.canvas, drawn.drew)
    }

    /// A picture laid at each of `moments` as its own transform moves it --
    /// `copies` of it, one over the other -- and their mean laid on the canvas
    /// in `mode`. `clip(me, at)`: its masks there; `place(me, at, copy)`: that
    /// copy as it stands there, with the box it drew in when that is known.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn average_places(
        &mut self,
        canvas: &mut Pixmap,
        moments: &[f64],
        copies: usize,
        opacity: f32,
        mode: blend::Mode,
        clip: &mut dyn FnMut(&mut Renderer, f64) -> Option<Mask>,
        place: &mut dyn FnMut(&mut Renderer, f64, usize) -> (Pixmap, Option<[u32; 4]>),
    ) -> Option<[u32; 4]> {
        // (Copies are blended with one another too.)
        let how = if copies > 1 && mode != blend::NORMAL { Summed::Each } else { Summed::of(mode, moments.len()) };
        let mut summed = self.begin_sums(canvas, moments.len(), mode, how);
        let mut together = self.clear_picture(canvas.width(), canvas.height());
        for &at in moments {
            if self.stopped() {
                break;
            }
            let clip = clip(self, at);
            let mut changed: Option<[u32; 4]> = None;
            for copy in 0..copies {
                let (mut picture, drawn) = place(self, at, copy);
                let drawn = match drawn {
                    Some(b) => Some(b).filter(|b| b[2] > b[0] && b[3] > b[1]),
                    None => lay::drawn_box(&picture),
                };
                let laid = match &mut summed.over {
                    Some(over) => over.lay(canvas, &mut picture, drawn, opacity, mode, clip.as_ref()),
                    None => drawn.and_then(|b| lay::lay_within(&mut together, &mut picture, Some(b), opacity, tiny_skia::BlendMode::SourceOver, clip.as_ref())),
                };
                if let Some(b) = laid {
                    changed = Some(lay::union(changed, b));
                }
                self.give_back(picture, false);
            }
            let Some(b) = changed else { continue };
            match &mut summed.over {
                Some(over) => lay::add_change_and_undo_box(&mut summed.sums, &mut over.picture, canvas, b),
                None if how == Summed::Sides => lay::add_sides_and_clear_box(&mut summed.sums, &mut together, b, 255),
                None => lay::add_and_clear_box(&mut summed.sums, &mut together, b),
            }
            summed.reach = Some(lay::union(summed.reach, b));
        }
        self.give_back(together, false);
        self.lay_mean(canvas, summed)
    }
}

/// Whether the pass may ever average layer `l` together with those next to it.
fn may_run(l: &Layer) -> bool {
    l.motion_blur && !matches!(l.kind.as_bytes(), b"group" | b"effect") && laid_as(l) == blend::NORMAL && l.track_matte_id.is_empty()
}

/// The lowest layer that may be averaged together with layer `low` or one
/// above it, where the layers down to `low` are drawn apart from those beneath
/// (plate.rs): `low` itself where none is.
pub(crate) fn run_beneath(s: &Scene, low: usize, frame: f64) -> usize {
    // What the pass would draw by itself now; the rest parts no run.
    let drawn = |i: usize| {
        let l = &s.layers[i];
        l.visible && !l.casts_only() && l.group_id.is_empty() && !l.is_structure() && !matches!(l.kind.as_bytes(), b"camera" | b"light" | b"empty" | b"audio") && frame >= l.start && frame < l.start + l.duration
    };
    // 3D layers next to one another are drawn by depth: any of them may be the
    // one the run goes on with.
    let block = |i: usize, down: bool| -> Vec<usize> {
        let mut found = vec![i];
        let mut k = i;
        while s.layers[i].three_d {
            k = if down { k + 1 } else { k.wrapping_sub(1) };
            let Some(l) = s.layers.get(k) else { break };
            if !drawn(k) {
                continue;
            }
            if !l.three_d {
                break;
            }
            found.push(k);
        }
        found
    };
    let above = (0..=low).rev().find(|&i| drawn(i));
    if !above.is_some_and(|i| block(i, false).iter().any(|&k| may_run(&s.layers[k]))) {
        return low;
    }
    let mut end = low;
    let mut i = low + 1;
    while i < s.layers.len() {
        if drawn(i) {
            let together = block(i, true);
            if !together.iter().any(|&k| may_run(&s.layers[k])) {
                break;
            }
            end = together[together.len() - 1];
            i = end;
        }
        i += 1;
    }
    end
}

/// How many times smaller than the Main's the pictures are that show whether
/// an effect's movement is seen.
pub(crate) const SMALLER: u32 = 4;
/// How far apart, of 255, two values may be and look the same there, and how
/// many may be farther. (An edge that goes a pixel across the Main while the
/// shutter is open is eight apart from its mean, black on white.)
const LOOK_ALIKE: u8 = 3;
const FEW: usize = 8;

/// How far apart they may be before they are laid to be alike after it, however
/// it is rounded on the way.
const SURE: u8 = LOOK_ALIKE - 1;

/// Pixels times effects from which on it is much work to see if a layer moves: three
/// effects and a little more over the whole frame, `SMALLER` than a full HD Main. (One
/// alone is quickly run, and there are those -- a clock's figures, falling blocks --
/// whose changes are too fine to be seen on smaller pictures.)
const HEAVY: f64 = 400_000.0;
/// How far apart they may be on one still smaller, for it to stand still beyond doubt:
/// no farther than two numbers that are rounded to one another or the next.
const NO_FARTHER: u8 = 1;

/// How many frames lie between two that are tested where that is enough
/// (`look_rests_between`).
const APART: f64 = 8.0;
/// How far from the first of them a third lies: at no other than a swing of two
/// frames' length are all three at an end of its way.
const ASIDE: f64 = 3.0;
/// How many frames before those that go by it a test is made (`look_ahead`): three
/// rounds, or the lanes, eight frames in hand between them, were there first.
const AHEAD: f64 = 3.0 * APART;
/// What the key of a test is mixed with for how plainly it came out.
const PLAINLY: u64 = 0x9d1c_5b0f_37e2_4a86;

#[cfg(test)]
thread_local! {
    /// How many looks this thread has tested, one layer at a frame each.
    pub(crate) static LOOKED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// The last frame up to `center` that layer `i` is tested at in any case: not the same
/// for every layer, or one frame would have them all to test.
fn tested_before(i: usize, center: f64) -> f64 {
    let first = (i % APART as usize) as f64;
    ((center - first) / APART).floor() * APART + first
}

/// What a look was seen to do while the shutter is open.
#[derive(Clone, Copy)]
struct Seen {
    /// It shows in motion.
    moves: bool,
    /// It stands still, and is nowhere nearer to being seen than the rounding of its
    /// pixels.
    plainly: bool,
}

/// All that the effects of a layer are told about one frame, where they go by their
/// settings and the time alone: as the shutter opens, at the frame and as it closes.
struct Told {
    values: [Vec<f32>; 3],
    /// One of them goes by the time.
    alone: bool,
    /// What the layer draws before them, and where the frame has it.
    drawn: u64,
    lies: [f64; 9],
}

impl Told {
    /// None where an effect goes by more than that -- the sound, other layers -- or
    /// the layer draws what is only there at its own frame.
    fn at(s: &Scene, i: usize, at: f64, packs: &Packs) -> Option<Told> {
        let l = &s.layers[i];
        let moments = [at + s.shutter_opens(), at, at + s.shutter_closes()];
        let there = moments[0] >= l.start && moments[2] <= l.start + l.duration - 1.0;
        if !there || matches!(l.kind.as_bytes(), b"video" | b"particles") || particles::emits(l) || dress::uses_texture(l) || packs.asks_host(l) {
            return None;
        }
        if host::host_effects().as_deref().is_some_and(|h| host::hosted(h, l).next().is_some()) {
            return None;
        }
        let frames = Frames::new(s);
        let mut alone = false;
        let values = moments.map(|at| {
            let t = posterized(packs, l, s, &frames, i, at - l.start);
            let mut all = Vec::new();
            for e in packs.applied(l) {
                let values = packs::values(l, e, &frames, i, t);
                alone |= packs::moves_alone(e, &values);
                all.extend(values);
            }
            all
        });
        let anywhere = keys::Framing { part: 0, logical: crate::raster::Rect::NULL, bounds: crate::raster::Rect::NULL, scale: 1.0, radius: 0.0 };
        let drawn = keys::drawn_key(l, s, &frames, i, at - l.start, at - l.start, packs, 0, &anywhere);
        let w = frames.world_transform(i, at);
        let lies = [w.m11(), w.m12(), w.m13(), w.m21(), w.m22(), w.m23(), w.dx(), w.dy(), w.m33()];
        Some(Told { values, alone, drawn, lies })
    }

    /// Whether this frame lies between those two in all of it: every setting between
    /// what it is at them, and going no quicker than at one of them; the layer the
    /// same, and about where it is at them.
    fn lies_between(&self, one: &Told, other: &Told) -> bool {
        let numbers = |t: &Told| (t.values[1].len(), t.alone);
        if self.drawn != one.drawn || self.drawn != other.drawn || numbers(self) != numbers(one) || numbers(self) != numbers(other) {
            return false;
        }
        let quick = |t: &Told, k: usize| {
            let [opens, stands, closes] = t.values.each_ref().map(|v| f64::from(v[k]));
            (stands - opens).abs().max((closes - stands).abs())
        };
        let settings = (0..self.values[1].len()).all(|k| {
            let [here, a, b] = [self, one, other].map(|t| f64::from(t.values[1][k]));
            // (As far as a float tells them apart.)
            let hair = 1e-6 * a.abs().max(b.abs()).max(1e-3);
            here >= a.min(b) - hair && here <= a.max(b) + hair && quick(self, k) <= quick(one, k).max(quick(other, k)) * 1.001 + hair
        });
        // Turned or brought nearer it may go a little past both on the way.
        let size = |t: &Told| t.lies[..6].iter().fold(0f64, |most, v| most.max(v.abs()));
        let (large, far) = (size(one).max(size(other)), one.lies.iter().chain(&other.lies).fold(0f64, |most, v| most.max(v.abs())));
        settings
            && (0..9).all(|k| {
                let (here, a, b) = (self.lies[k], one.lies[k], other.lies[k]);
                let room = (a - b).abs() / 4.0 + 0.02 * if k < 6 { large } else { far };
                here >= a.min(b) - room && here <= a.max(b) + room
            })
    }
}

/// A look being tested.
pub(crate) struct Looking {
    /// How many times smaller than the Main's its pictures are.
    pub(crate) smaller: u32,
    /// Only what its effects make of the layer is asked for, not laid anywhere.
    pub(crate) bare: bool,
    /// That, as it came.
    pub(crate) came: Vec<Came>,
    /// The layer's own drawing, before its effects, and what these made of it,
    /// by what they are made of: for all the pictures of this test.
    pub(crate) own: HashMap<u64, Arc<Still>>,
    pub(crate) made: HashMap<u64, Arc<Still>>,
}

impl Default for Looking {
    fn default() -> Looking {
        Looking { smaller: SMALLER, bare: false, came: Vec::new(), own: HashMap::new(), made: HashMap::new() }
    }
}

/// How many looks are being tested at a time, their pictures on the way.
const SIDE_BY_SIDE: usize = 8;

/// A look whose first pictures were asked for: what its effects make of the
/// layer at the frame, as the shutter opens and as it closes, where that may
/// tell.
#[derive(Default)]
struct Begun {
    looking: Looking,
    came: Option<[Vec<Came>; 3]>,
    /// They were seen to stand still on smaller pictures already.
    rests: bool,
}

/// What a layer's effects made of it: the box of it that is, and its pixels to
/// one there.
#[derive(Clone)]
pub(crate) struct Came {
    pub(crate) picture: Arc<Still>,
    pub(crate) logical: crate::raster::Rect,
    pub(crate) scale: f64,
    /// What it is kept under, where it is.
    pub(crate) key: Option<u64>,
}

impl Came {
    /// What part of the layer it is of, and how large it is.
    fn place(&self) -> ([u64; 5], u32, u32) {
        ([self.logical.x, self.logical.y, self.logical.w, self.logical.h, self.scale].map(f64::to_bits), self.picture.width(), self.picture.height())
    }
}

/// Whether what came both times is one picture, the same part of the layer, and
/// alike pixel by pixel, no value further apart than so much.
fn near(a: &[Came], b: &[Came], apart: u8) -> bool {
    let ([a], [b]) = (a, b) else { return false };
    Arc::ptr_eq(&a.picture, &b.picture)
        || (a.place() == b.place()
            && a.picture.pixels().data().chunks(256).zip(b.picture.pixels().data().chunks(256)).all(|(a, b)| a.iter().zip(b).fold(0, |far, (a, b)| a.abs_diff(*b).max(far)) <= apart))
}

/// Whether what a layer's effects make of it at five moments of the shutter cannot show in
/// motion wherever it is laid: it changes once from one look to another, or its mean is
/// how it stands at the frame, no value but a few further from that than `SURE`. (Laying
/// is a mean of what is there: `effects_at`.)
fn rests_in_the_mean(each: [&Vec<Came>; 5], held: &Vec<Came>) -> bool {
    if each.windows(2).filter(|two| !near(two[0], two[1], SURE)).count() < 2 {
        return true;
    }
    let ([[a], [b], [c], [d], [e]], [held]) = (each.map(|came| came.as_slice()), held.as_slice()) else { return false };
    if [a, b, c, d, e].iter().any(|one| one.place() != held.place()) {
        return false;
    }
    let [a, b, c, d, e, held] = [a, b, c, d, e, held].map(|came| came.picture.pixels().data().chunks(256));
    let mut far = 0;
    for (((((a, b), c), d), e), held) in a.zip(b).zip(c).zip(d).zip(e).zip(held) {
        let wide = |v: &u8| u16::from(*v);
        let means = a.iter().zip(b).zip(c).zip(d).zip(e).map(|((((a, b), c), d), e)| (wide(a) + 2 * (wide(b) + wide(c) + wide(d)) + wide(e) + 4) / 8);
        far += means.zip(held).map(|(mean, held)| u16::from((mean as u8).abs_diff(*held) > SURE)).sum::<u16>() as usize;
        if far > FEW / 2 {
            return false;
        }
    }
    true
}

/// A layer with its effects as they are at one moment, laid as the frame has
/// it, and the part of that anything was drawn in.
#[derive(Clone)]
struct Laid {
    picture: Arc<Still>,
    within: Option<[u32; 4]>,
}

/// How many values of the part `b` are further apart than looks alike, `apart`
/// counting them in a row of each picture: more than `FEW` where that is many.
fn unlike<const N: usize>(pictures: [&Pixmap; N], b: Option<[u32; 4]>, apart: impl Fn([&[u8]; N]) -> usize) -> usize {
    let Some([left, top, right, bottom]) = b else { return 0 };
    let stride = pictures[0].width() as usize * 4;
    let mut far = 0;
    for y in top as usize..bottom as usize {
        far += apart(pictures.map(|p| &p.data()[y * stride + left as usize * 4..y * stride + right as usize * 4]));
        if far > FEW {
            break;
        }
    }
    far
}

/// Whether two are alike so nearly that they would be were they a little further
/// apart; and there is something to be seen of them.
fn plainly_alike(a: &Laid, b: &Laid) -> bool {
    let shows = |l: &Laid| l.within.is_some_and(|b| b[2] > b[0] && b[3] > b[1]);
    let within = a.within.map_or(b.within, |one| Some(lay::union(b.within, one)));
    shows(a) && shows(b) && (Arc::ptr_eq(&a.picture, &b.picture) || unlike([a.picture.pixels(), b.picture.pixels()], within, |[a, b]| a.iter().zip(b).map(|(a, b)| usize::from(a.abs_diff(*b) > SURE)).sum()) == 0)
}

fn alike(a: &Laid, b: &Laid) -> bool {
    // (Nothing drawn in either beyond.)
    let within = a.within.map_or(b.within, |one| Some(lay::union(b.within, one)));
    Arc::ptr_eq(&a.picture, &b.picture) || unlike([a.picture.pixels(), b.picture.pixels()], within, |[a, b]| a.iter().zip(b).map(|(a, b)| usize::from(a.abs_diff(*b) > LOOK_ALIKE)).sum()) <= FEW
}

/// Whether what a layer's effects make of it at five moments of the shutter shows in
/// motion against how it stands at the frame: as `look_shows` has it, of pictures by
/// themselves.
pub(crate) fn shows_in_motion(held: Came, each: [Came; 5]) -> bool {
    let size = |c: &Came| (c.picture.width(), c.picture.height());
    if each.iter().any(|c| size(c) != size(&held)) {
        return true;
    }
    let whole = [0, 0, held.picture.width(), held.picture.height()];
    let laid = |c: Came| Laid { picture: c.picture, within: Some(whole) };
    let (held, each) = (laid(held), each.map(laid));
    (!alike(&each[0], &held) || !alike(&each[4], &held)) && each.windows(2).filter(|two| !alike(&two[0], &two[1])).count() > 1 && !alike_in_the_mean(&each, &held)
}

/// Whether the mean of five moments of the shutter -- the first and the last
/// half as much of it as the others -- looks like `held`.
fn alike_in_the_mean(each: &[Laid; 5], held: &Laid) -> bool {
    let within = each.iter().chain([held]).filter_map(|l| l.within).fold(None, |all, one| Some(lay::union(all, one)));
    let [a, b, c, d, e] = each.each_ref().map(|l| l.picture.pixels());
    let far = unlike([a, b, c, d, e, held.picture.pixels()], within, |[a, b, c, d, e, held]| {
        let wide = |v: &u8| u32::from(*v);
        let sums = a.iter().zip(b).zip(c).zip(d).zip(e).map(|((((a, b), c), d), e)| wide(a) + 2 * (wide(b) + wide(c) + wide(d)) + wide(e));
        sums.zip(held).map(|(sum, held)| usize::from((((sum + 4) / 8) as u8).abs_diff(*held) > LOOK_ALIKE)).sum()
    });
    far <= FEW
}

/// Whether a layer's look moves: known, or to be looked at -- at which five
/// moments, and what the answer is kept by.
enum Look {
    Known(Seen),
    Unseen([f64; 5], Option<u64>),
}

/// How the lanes were asked.
enum Beside {
    /// What a moment took on average, in ms.
    Drawn(f64),
    Not,
    Lost,
}

/// The blend a layer is laid with: its own, and particles set to Add added.
pub(crate) fn laid_as(l: &Layer) -> blend::Mode {
    let own = blend::of(l.blend_mode.as_bytes());
    if own == blend::NORMAL && l.kind == "particles" && particles::setting(l, "blend") >= 0.5 {
        return blend::Mode::Qt(tiny_skia::BlendMode::Plus);
    }
    own
}

/// Whether a group smears as it moves: its own switch on, or that of anything
/// in it.
pub(crate) fn group_blurs(l: &Layer, inside: &Scene) -> bool {
    l.motion_blur || inside.layers.iter().any(|c| c.visible && c.motion_blur)
}

#[cfg(test)]
mod tests {
    use super::*;
    use wavy_core::project::{slot, Color};

    const WIDE: u32 = 400;
    const HIGH: u32 = 240;

    fn scene_of(layers: Vec<Layer>) -> Scene {
        Scene { width: WIDE as i32, height: HIGH as i32, fps: 30, frames: 60, motion_blur: true, layers: layers.into_iter().map(Arc::new).collect(), ..Scene::default() }
    }

    fn square(id: &str, x: f64, y: f64, side: f64, colour: Color) -> Layer {
        let mut l = Layer::new();
        l.id = id.into();
        l.name = id.into();
        l.kind = "shape".into();
        l.shape_kind = "rect".into();
        l.duration = 60.0;
        l.motion_blur = true;
        l.color = colour;
        l.p[slot::POSITION_X].base = x;
        l.p[slot::POSITION_Y].base = y;
        l.p[slot::SHAPE_WIDTH].base = side;
        l.p[slot::SHAPE_HEIGHT].base = side;
        l
    }

    /// What stands still on the smaller pictures that a long chain of effects is looked
    /// at on first does so on those that any other is judged by, whichever effect in it
    /// it is that moves.
    #[test]
    fn a_long_chains_look_is_told_by_smaller_pictures() {
        use crate::follow_tests::{packs, shape, wear};
        let Some(packs) = packs() else { return };
        let (mut rest, mut wrong) = (0, Vec::new());
        for e in packs.effects.iter().filter(|e| e.api.flags & wavy_sdk::WFX_MOVES_ALONE != 0) {
            let mut l = shape("chain", "rect", (960.0, 540.0), 1700.0, [240, 180, 60, 230]);
            l.motion_blur = true;
            for effect in ["Halftone", &e.id, "Twirl", "Tint"] {
                wear(&mut l, effect);
            }
            let s = Scene { width: 1920, height: 1080, fps: 30, frames: 60, motion_blur: true, layers: vec![Arc::new(l)], ..Scene::default() };
            let mut r = Renderer::new();
            r.set_packs(packs.clone());
            r.motion_blur = false;
            assert!(r.looks_heavy(&s, 0, &Frames::new(&s), 10.0));
            let mut alike = |smaller: u32, apart: u8| {
                let (_, [held, first, last]) = r.effects_made(&s, 0, &[9.75, 9.875, 10.0, 10.125, 10.25], 10.0, (1920 / smaller, 1080 / smaller), smaller);
                near(&held, &first, apart) && near(&held, &last, apart)
            };
            if alike(2 * SMALLER, NO_FARTHER) {
                rest += 1;
                if !alike(SMALLER, SURE) {
                    wrong.push(e.id.clone());
                }
            }
        }
        assert!(rest > 3, "{rest} of them stand still");
        assert!(wrong.is_empty(), "still when small, and not when larger: {wrong:?}");
    }

    fn red() -> Color {
        Color::rgba8(230, 60, 40, 255)
    }

    fn blue() -> Color {
        Color::rgba8(30, 90, 220, 255)
    }

    /// Its x from `from` to `to` over the first ten frames.
    fn goes(mut l: Layer, from: f64, to: f64) -> Layer {
        l.p[slot::POSITION_X].keys.edit(|list| {
            list.clear();
            wavy_core::keys::set(list, 0.0, from);
            wavy_core::keys::set(list, 10.0, to);
        });
        l
    }

    fn group(id: &str) -> Layer {
        let mut g = Layer::new();
        g.id = id.into();
        g.name = id.into();
        g.kind = "group".into();
        g.duration = 60.0;
        g.p[slot::POSITION_X].base = 200.0;
        g.p[slot::POSITION_Y].base = 120.0;
        g
    }

    fn within_group(mut l: Layer, id: &str) -> Layer {
        l.group_id = id.into();
        l
    }

    fn still(mut l: Layer) -> Layer {
        l.motion_blur = false;
        l
    }

    /// A Renderer that takes lanes for every shutter, or for none.
    fn renderer(lanes: bool) -> Renderer {
        let mut r = Renderer::new();
        r.lanes_from = if lanes { 0.0 } else { f64::INFINITY };
        r
    }

    /// What a shutter is to come to: whole frames at its moments, drawn without
    /// blur and averaged.
    fn averaged(s: &Scene, frame: f64, samples: usize) -> Pixmap {
        let mut sharp = Renderer::new();
        sharp.set_motion_blur(false);
        let all = [0, 0, WIDE, HIGH];
        let mut sums = vec![0u16; (WIDE * HIGH * 4) as usize];
        for k in 0..samples {
            lay::add_box(&mut sums, &sharp.render(s, s.shutter_moment(frame, k, samples), WIDE, HIGH), all);
        }
        let mut mean = Pixmap::new(WIDE, HIGH).unwrap();
        lay::average_and_clear_box(&mut sums, samples as u64, &mut mean, all);
        mean
    }

    fn most_apart(a: &Pixmap, b: &Pixmap) -> u8 {
        a.data().iter().zip(b.data()).map(|(a, b)| a.abs_diff(*b)).max().unwrap()
    }

    fn faint(p: &Pixmap) -> usize {
        p.pixels().iter().filter(|c| c.alpha() > 0 && c.alpha() < 250).count()
    }

    /// Drawn as its moments averaged whole, by lanes and without.
    fn as_averaged(s: &Scene, frame: f64, samples: usize, most: u8, what: &str) -> Pixmap {
        let blurred = renderer(false).render(s, frame, WIDE, HIGH);
        let off = most_apart(&blurred, &averaged(s, frame, samples));
        assert!(off <= most, "{what}: {off} steps apart");
        assert_eq!(renderer(true).render(s, frame, WIDE, HIGH).data(), blurred.data(), "{what}, by lanes");
        blurred
    }

    /// What a blur has made soft is drawn at fewer moments than what is sharp, and is what
    /// very many of them would come to.
    #[test]
    fn what_is_soft_is_as_good_at_fewer_moments() {
        let soft = |radius: f64, far: f64| {
            let mut l = square("soft", 0.0, 120.0, 90.0, Color::rgba8(255, 255, 255, 255));
            l.blur = radius;
            crate::follow_tests::wear(&mut l, "Gaussian Blur");
            // (The shutter is open for half a frame.)
            let s = scene_of(vec![goes(l, 200.0 - 10.0 * far, 200.0 + 10.0 * far)]);
            let moments = Renderer::new().moments_of(&s, &Frames::new(&s), 0, 5.0, WIDE, HIGH);
            let off = most_apart(&renderer(false).render(&s, 5.0, WIDE, HIGH), &averaged(&s, 5.0, 240));
            (moments, off)
        };
        for (radius, far, most) in [(40.0, 4.0, 2), (40.0, 30.0, 4), (40.0, 90.0, 8), (24.0, 90.0, 10), (90.0, 180.0, 8), (0.0, 30.0, 9), (0.0, 90.0, 24)] {
            let (moments, off) = soft(radius, far);
            assert!(moments == most && off <= if radius > 0.0 { 2 } else { 12 }, "{far} blurred by {radius}: {moments} moments, {off} apart");
        }
        // Laid with a mode that makes much of a little, as many as if it were sharp.
        let mut l = square("soft", 0.0, 120.0, 90.0, red());
        (l.blur, l.blend_mode) = (40.0, "overlay".into());
        crate::follow_tests::wear(&mut l, "Gaussian Blur");
        let s = scene_of(vec![goes(l, -400.0, 800.0)]);
        assert_eq!(Renderer::new().moments_of(&s, &Frames::new(&s), 0, 5.0, WIDE, HIGH), 16);
    }

    /// A row of rings that the camera flies through: those beside it and the holes in them
    /// ask for nothing.
    #[test]
    fn a_row_of_rings_has_the_moments_of_what_shows_of_it() {
        let mut eye = Layer::new();
        (eye.id, eye.kind, eye.three_d, eye.duration) = ("eye".into(), "camera".into(), true, 60.0);
        eye.p[slot::POSITION_X].base = f64::from(WIDE) / 2.0;
        eye.p[slot::POSITION_Y].base = f64::from(HIGH) / 2.0;
        eye.p[slot::CAMERA_ZOOM].base = 400.0;
        eye.p[slot::POSITION_Z].keys.edit(|k| {
            wavy_core::keys::set(k, 0.0, -400.0);
            wavy_core::keys::set(k, 60.0, 5000.0);
        });
        let ring = |copies: i32| {
            let mut l = square("ring", 200.0, 120.0, 300.0, red());
            (l.shape_kind, l.shape_fill, l.stroke_width, l.stroke_color) = ("circle".into(), false, 3.0, red());
            (l.kind, l.three_d) = ("circle".into(), true);
            (l.repeater_enabled, l.repeater_copies, l.repeater_position_x, l.repeater_position_z) = (copies > 1, copies, 0.0, 500.0);
            l
        };
        let s = scene_of(vec![eye.clone(), ring(9)]);
        let frames = Frames::new(&s);
        let mut most = 0;
        for frame in [3.0, 6.0, 9.0, 11.0, 21.0, 30.0, 41.0] {
            let moments = Renderer::new().moments_of(&s, &frames, 1, frame, WIDE, HIGH);
            let off = most_apart(&renderer(false).render(&s, frame, WIDE, HIGH), &averaged(&s, frame, 240));
            assert!(off <= 24, "at {frame}, {moments} moments: {off} apart");
            most = most.max(moments);
        }
        assert!((9..40).contains(&most), "{most}");
        // Gone past the last of them, and one that is round about all of the frame.
        assert_eq!(Renderer::new().moments_of(&s, &frames, 1, 58.0, WIDE, HIGH), 0);
    }

    #[test]
    fn a_group_blurs_what_moves_in_it() {
        // Forty pixels a frame, twenty while the shutter is open.
        let moving = within_group(goes(square("moving", 0.0, 80.0, 100.0, red()), -100.0, 300.0), "group");
        let s = scene_of(vec![group("group"), moving, still(square("still", 200.0, 170.0, 100.0, blue()))]);
        for frame in [4.0, 5.0, 9.0] {
            let blurred = as_averaged(&s, frame, 8, 1, "a square in a group");
            let mut sharp = Renderer::new();
            sharp.set_motion_blur(false);
            assert!(faint(&blurred) > faint(&sharp.render(&s, frame, WIDE, HIGH)) + 500, "smeared");
        }
    }

    #[test]
    fn what_moves_together_shows_no_seam() {
        // Two halves of a tile, edge to edge between two pixels, a third over
        // them: a run, so what they cover between them stays covered.
        let piece = |id: &str, dx: f64, colour: Color| goes(square(id, 0.0, 120.0, 40.0, colour), -100.0 + dx, 300.0 + dx);
        for grouped in [false, true] {
            let mut layers = vec![piece("over", 25.0, Color::rgba8(250, 220, 60, 140)), piece("left", 0.0, red()), piece("right", 40.0, blue())];
            if grouped {
                layers = layers.into_iter().map(|l| within_group(l, "group")).collect();
                layers.insert(0, group("group"));
            }
            layers.push(still(square("beneath", 200.0, 120.0, 200.0, Color::rgba8(240, 240, 240, 255))));
            let s = scene_of(layers);
            let blurred = as_averaged(&s, 6.0, 8, 1, "a tile in pieces");
            // Where the pieces meet at the frame's middle nothing white shows.
            let seam = blurred.pixel(160, 120).unwrap();
            assert!(seam.green() < 190, "{seam:?}");
        }
    }

    #[test]
    fn a_group_laid_by_its_transform_smears_as_one_picture() {
        let mut g = goes(group("group"), -100.0, 300.0);
        g.group_fitted = true;
        g.group_box = [-100.0, -60.0, 200.0, 120.0];
        let inside = |mut l: Layer| {
            l.motion_blur = false;
            within_group(l, "group")
        };
        let parts = vec![inside(square("left", -20.0, 0.0, 40.0, red())), inside(square("right", 20.0, 0.0, 40.0, blue()))];
        let beneath = still(square("beneath", 200.0, 170.0, 120.0, Color::rgba8(20, 160, 90, 255)));
        for mode in ["normal", "multiply", "screen", "linearBurn"] {
            let mut g = g.clone();
            g.motion_blur = true;
            g.blend_mode = mode.into();
            let s = scene_of([vec![g], parts.clone(), vec![beneath.clone()]].concat());
            let blurred = as_averaged(&s, 4.0, 8, 2, mode);
            assert!(faint(&blurred) > 500, "{mode} smears");
        }
        // Nothing in it nor itself set to blur: it stays sharp.
        let s = scene_of([vec![g.clone()], parts.clone(), vec![beneath.clone()]].concat());
        let mut sharp = Renderer::new();
        sharp.set_motion_blur(false);
        assert_eq!(renderer(false).render(&s, 4.0, WIDE, HIGH).data(), sharp.render(&s, 4.0, WIDE, HIGH).data());
        // Something in it is: it smears whatever its own switch.
        let mut own = parts.clone();
        own[0].motion_blur = true;
        let s = scene_of([vec![g], own, vec![beneath]].concat());
        as_averaged(&s, 4.0, 8, 2, "a group with a blurred layer in it");
    }

    #[test]
    fn a_matte_cuts_as_both_move() {
        let owner = |moves: bool| {
            let l = square("owner", 160.0, 120.0, 110.0, red());
            if moves { goes(l, 0.0, 300.0) } else { l }
        };
        let matte = |moves: bool| {
            let mut l = square("matte", 180.0, 120.0, 90.0, blue());
            l.shape_kind = "circle".into();
            if moves { goes(l, 20.0, 320.0) } else { l }
        };
        let beneath = still(square("beneath", 200.0, 170.0, 120.0, Color::rgba8(20, 160, 90, 255)));
        for (owner_moves, matte_moves) in [(true, true), (true, false), (false, true), (false, false)] {
            for inverted in [false, true] {
                for mode in ["normal", "multiply"] {
                    let mut o = owner(owner_moves);
                    o.track_matte_id = "matte".into();
                    o.track_matte_inverted = inverted;
                    o.blend_mode = mode.into();
                    let s = scene_of(vec![matte(matte_moves), o, beneath.clone()]);
                    as_averaged(&s, 5.0, 8, 2, &format!("owner {owner_moves}, matte {matte_moves}, inverted {inverted}, {mode}"));
                }
            }
        }
    }

    #[test]
    fn a_blend_in_a_group_is_blended_at_each_moment() {
        for mode in ["multiply", "difference", "hue", "cutOutBelow"] {
            let mut moving = within_group(goes(square("moving", 0.0, 120.0, 100.0, Color::rgba8(200, 120, 40, 180)), -100.0, 300.0), "group");
            moving.blend_mode = mode.into();
            let ground = within_group(still(square("ground", 200.0, 130.0, 160.0, blue())), "group");
            let s = scene_of(vec![group("group"), moving, ground]);
            as_averaged(&s, 6.0, 8, 2, mode);
        }
    }

    /// In every mode, what goes is the mean of its blends: with its moments noted or drawn
    /// one by one on the frame, by lanes and without, the same to the bit.
    #[test]
    fn every_mode_blends_what_goes_the_same_way() {
        let goes_by = |mode: &str| {
            let mut l = goes(square("goes", 0.0, 110.0, 120.0, Color::rgba8(210, 120, 40, 200)), -100.0, 300.0);
            (l.p[slot::ROTATION].base, l.p[slot::OPACITY].base) = (17.0, 0.7);
            l.blend_mode = mode.into();
            l
        };
        // (Under part of it nothing, and under part of it something half clear.)
        let grounds = || [still(square("ground", 190.0, 130.0, 170.0, Color::rgba8(40, 100, 190, 255))), still(square("faint", 330.0, 100.0, 130.0, Color::rgba8(150, 170, 90, 120)))];
        let scenes = |mode: &str| {
            let copies = Layer { repeater_enabled: true, repeater_copies: 3, repeater_position_x: 34.0, repeater_position_y: 25.0, ..goes_by(mode) };
            let matte = goes(square("matte", 0.0, 120.0, 100.0, blue()), -60.0, 340.0);
            let matted = Layer { track_matte_id: "matte".into(), ..goes_by(mode) };
            let mut all = goes(group("group"), -100.0, 300.0);
            (all.group_fitted, all.group_box, all.motion_blur, all.blend_mode) = (true, [-100.0, -60.0, 200.0, 120.0], true, mode.into());
            let inside = |x: f64, colour: Color| within_group(still(square("inside", x, 0.0, 70.0, colour)), "group");
            [
                ("alone", vec![goes_by(mode)]),
                ("copies", vec![copies]),
                ("matted", vec![matte, matted]),
                ("a group", vec![all, inside(-20.0, red()), inside(25.0, Color::rgba8(240, 230, 90, 160))]),
            ]
        };
        for (mode, _) in wavy_core::project::BLEND_MODES {
            for (what, layers) in scenes(mode) {
                let s = scene_of(layers.into_iter().chain(grounds()).collect());
                let before = places::LAID.get();
                let at_once = as_averaged(&s, 5.0, 8, 2, &format!("{what}, {mode}"));
                let as_drawn = what == "matted" || (what, mode) == ("a group", "revealBelow");
                assert!(as_drawn || places::LAID.get() > before, "{what}, {mode}: laid at once");
                for lanes in [false, true] {
                    let mut whole = renderer(lanes);
                    whole.places = false;
                    assert!(whole.render(&s, 5.0, WIDE, HIGH).data() == at_once.data(), "{what}, {mode}, lanes {lanes}: not the same drawn one by one");
                }
            }
        }
    }

    #[test]
    fn what_stands_still_or_has_its_switch_off_is_drawn_once() {
        let moving = |id: &str, y: f64| within_group(goes(square(id, 0.0, y, 60.0, red()), -100.0, 300.0), "group");
        // Past the last key nothing moves: as without blur.
        let s = scene_of(vec![group("group"), moving("one", 60.0), still(moving("two", 180.0))]);
        let mut sharp = Renderer::new();
        sharp.set_motion_blur(false);
        assert_eq!(renderer(false).render(&s, 30.0, WIDE, HIGH).data(), sharp.render(&s, 30.0, WIDE, HIGH).data());
        // On the move, the one whose switch is off is where it is at the frame.
        let (blurred, plain) = (renderer(false).render(&s, 5.0, WIDE, HIGH), sharp.render(&s, 5.0, WIDE, HIGH));
        let row = |p: &Pixmap, y: usize| p.data()[y * WIDE as usize * 4..(y + 1) * WIDE as usize * 4].to_vec();
        assert_eq!(row(&blurred, 180), row(&plain, 180));
        assert_ne!(row(&blurred, 60), row(&plain, 60));
        // The Main's switch off, nothing is blurred.
        let mut off = s.clone();
        off.motion_blur = false;
        assert_eq!(renderer(false).render(&off, 5.0, WIDE, HIGH).data(), plain.data());
    }

    #[test]
    fn more_moments_for_what_goes_farther_and_fewer_while_playing() {
        // 200 pixels a frame, 100 while the shutter is open.
        let s = scene_of(vec![group("group"), within_group(goes(square("moving", 0.0, 80.0, 100.0, red()), -100.0, 1900.0), "group")]);
        let frames = Frames::new(&s);
        let mut r = Renderer::new();
        assert_eq!(r.moments_of(&s, &frames, 0, 1.0, WIDE, HIGH), 26);
        // (Beyond the frame, and at rest there.)
        assert_eq!(r.moments_of(&s, &frames, 0, 4.0, WIDE, HIGH), 0);
        assert_eq!(r.moments_of(&s, &frames, 0, 40.0, WIDE, HIGH), 0);
        r.set_blur_cap(4);
        assert_eq!(r.moments_of(&s, &frames, 0, 1.0, WIDE, HIGH), 4);
        assert_eq!((r.samples_over(0.4), r.samples_over(1.9), r.samples_over(2.0), r.samples_over(6.0), r.samples_over(400.0)), (0, 0, 2, 3, 4));
        r.set_blur_cap(0);
        assert_eq!((r.samples_over(0.4), r.samples_over(0.5), r.samples_over(60.0), r.samples_over(4000.0)), (0, 8, 16, 48));
    }

    /// One that goes by beside the frame is drawn at no moment of the shutter, and those
    /// before and after it are still drawn together.
    #[test]
    fn what_goes_by_out_of_sight_is_not_sampled_nor_parts_a_run() {
        let one = goes(square("one", 0.0, 70.0, 60.0, red()), -100.0, 300.0);
        let away = goes(square("away", 0.0, 120.0, 60.0, red()), -3000.0, -2200.0);
        let other = goes(square("other", 0.0, 160.0, 60.0, blue()), 300.0, -100.0);
        let s = scene_of(vec![one.clone(), away, other.clone()]);
        let frames = Frames::new(&s);
        let mut r = renderer(false);
        assert_eq!(r.moments_seen(&s.layers[1], &s, &frames, 1, 5.0, 5.0, WIDE, HIGH), None);
        let (runs, moving, _) = r.blur_runs(&s, &frames, &[0, 1, 2], &[], &|_| true, 0, 5.0, WIDE, HIGH);
        assert_eq!((runs.len(), runs[&0].layers.clone(), moving), (1, vec![0, 2], vec![0, 2]));
        let without = scene_of(vec![one, other]);
        for lanes in [false, true] {
            assert_eq!(renderer(lanes).render(&s, 5.0, WIDE, HIGH).data(), renderer(lanes).render(&without, 5.0, WIDE, HIGH).data());
        }
    }

    /// The shadow of one out of sight may fall where it is seen: that one is drawn at as
    /// many moments as it goes far.
    #[test]
    fn one_out_of_sight_that_throws_a_shadow_is_sampled() {
        let mut away = goes(square("away", 0.0, 120.0, 60.0, red()), -3000.0, -2200.0);
        (away.three_d, away.casts_shadows) = (true, true);
        let mut lamp = Layer::new();
        (lamp.id, lamp.kind, lamp.duration, lamp.light_shadows) = ("lamp".into(), "light".into(), 60.0, true);
        let mut s = scene_of(vec![away, lamp]);
        let seen = |s: &Scene| Renderer::new().moments_seen(&s.layers[0], s, &Frames::new(s), 0, 5.0, 5.0, WIDE, HIGH);
        assert_eq!(seen(&s), Some((11, false)));
        Arc::make_mut(&mut s.layers[1]).light_shadows = false;
        assert_eq!(seen(&s), None);
    }

    /// What is in a group laid by its own transform is asked about before it is known
    /// where that puts it: beside the frame for itself, it may be in the middle of it.
    #[test]
    fn what_is_in_a_group_shows_where_the_group_puts_it() {
        let mut g = group("group");
        (g.group_fitted, g.group_box) = (true, [-3200.0, -200.0, 1200.0, 400.0]);
        g.p[slot::POSITION_X].base = 2800.0;
        let s = scene_of(vec![g, within_group(goes(square("moving", 0.0, 0.0, 60.0, red()), -3000.0, -2200.0), "group")]);
        let frames = Frames::new(&s);
        let mut r = renderer(false);
        assert_eq!(r.moments_of(&s, &frames, 0, 5.0, WIDE, HIGH), 11);
        assert!(!r.unplaced);
        let blurred = r.render(&s, 5.0, WIDE, HIGH);
        let mut sharp = Renderer::new();
        sharp.set_motion_blur(false);
        assert!(faint(&blurred) > faint(&sharp.render(&s, 5.0, WIDE, HIGH)) + 500, "smeared");
    }

    /// What changes as much before the frame as after it, or once and no more, is in the
    /// mean how it stands at the frame; what shows at one moment only is not.
    #[test]
    fn what_rests_in_the_mean_is_told_by_its_pictures() {
        let came = |value: f64| {
            let mut p = Pixmap::new(16, 16).unwrap();
            p.data_mut().fill(value.round() as u8);
            vec![Came { picture: Arc::new(p.into()), logical: crate::raster::Rect::new(0.0, 0.0, 16.0, 16.0), scale: 1.0, key: None }]
        };
        let rests = |each: [f64; 5], held: f64| {
            let each = each.map(came);
            rests_in_the_mean([&each[0], &each[1], &each[2], &each[3], &each[4]], &came(held))
        };
        assert!(rests([60.0, 90.0, 120.0, 150.0, 180.0], 120.0));
        assert!(rests([60.0, 60.0, 60.0, 180.0, 180.0], 60.0));
        assert!(!rests([60.0, 60.0, 180.0, 60.0, 60.0], 180.0));
        assert!(!rests([60.0, 120.0, 180.0, 120.0, 60.0], 180.0));
        assert!(rests([120.0, 122.0, 124.0, 122.0, 120.0], 124.0));
        // Not of pictures of other parts of the layer.
        let mut other = came(120.0);
        other[0].logical.x = 1.0;
        let [a, b, c, d, e] = [60.0, 90.0, 120.0, 150.0, 180.0].map(came);
        assert!(!rests_in_the_mean([&a, &b, &c, &d, &e], &other));
    }

    #[test]
    fn a_crowd_is_not_sampled_for_the_one_that_flies() {
        // Each of them drawn once at each of its samples.
        let parted = |wanted: &[usize]| parted(&wanted.iter().map(|&w| (w, 1)).collect::<Vec<_>>());
        assert_eq!(parted(&[]), vec![]);
        assert_eq!(parted(&[8; 40]), vec![(0, 40)]);
        let mut crowd = vec![8; 201];
        crowd[100] = 48;
        assert_eq!(parted(&crowd), vec![(0, 100), (100, 101), (101, 201)]);
        // A few that go about as far stay together.
        assert_eq!(parted(&[8, 12, 20, 12]), vec![(0, 4)]);
        // Never more draws than one run of all, nor than each by itself.
        let mut state = 1u32;
        for _ in 0..200 {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let wanted: Vec<usize> = (0..1 + (state >> 27) as usize).map(|k| 8 + (state.rotate_left(k as u32 * 3) % 41) as usize).collect();
            let runs = parted(&wanted);
            assert_eq!((runs[0].0, runs[runs.len() - 1].1), (0, wanted.len()));
            assert!(runs.windows(2).all(|p| p[0].1 == p[1].0));
            let cost = |runs: &[(usize, usize)]| runs.iter().map(|&(a, b)| (b - a + PASS) * wanted[a..b].iter().max().unwrap()).sum::<usize>();
            assert!(cost(&runs) <= cost(&[(0, wanted.len())]) && cost(&runs) <= cost(&(0..wanted.len()).map(|k| (k, k + 1)).collect::<Vec<_>>()));
        }
    }

    /// One of many copies is drawn as often as it has them, at each of the samples: it is
    /// not taken along at more of them than it wants for the sake of a run less.
    #[test]
    fn a_row_of_copies_counts_as_so_many() {
        assert_eq!(parted(&[(48, 1), (24, 1)]), vec![(0, 2)]);
        assert_eq!(parted(&[(48, 1), (24, 20)]), vec![(0, 1), (1, 2)]);
        assert_eq!(parted(&[(24, 20), (24, 1), (48, 1)]), vec![(0, 2), (2, 3)]);
    }

    #[test]
    fn added_particles_stay_added_when_they_blur() {
        let mut p = goes(square("dust", 0.0, 120.0, 10.0, red()), 60.0, 340.0);
        p.kind = "particles".into();
        p.particles_on = true;
        for (key, value) in [("rate", 300.0), ("size", 30.0), ("life", 2.0), ("blend", 1.0), ("speed", 60.0)] {
            p.particles.insert(key, wavy_core::project::Json::Double(value));
        }
        let mut plain = p.clone();
        plain.particles.insert("blend", wavy_core::project::Json::Double(0.0));
        let ground = still(square("ground", 200.0, 120.0, 400.0, Color::rgba8(90, 90, 90, 255)));
        let bright = |l: Layer| renderer(false).render(&scene_of(vec![l, ground.clone()]), 8.0, WIDE, HIGH).data().iter().map(|&v| u64::from(v)).sum::<u64>();
        let bare = bright(still(square("off", -900.0, 0.0, 1.0, red())));
        assert!(bright(plain) != bare, "the particles are drawn");
        assert!(bright(p) > bare, "added, they only brighten");
    }

    #[test]
    fn a_shutter_leaves_a_masks_path_at_the_frame_being_made() {
        // As the C++: the layer is sampled across the shutter, its masks are
        // read at the frame.
        let square = |x: i32| format!("[{}]", [(-1, -1), (1, -1), (1, 1), (-1, 1)].map(|(a, b)| format!(r#"{{"p":[{},{}],"in":[0,0],"out":[0,0]}}"#, x + 60 * a, 60 * b)).join(","));
        let project = |mask: String, curves: &str| {
            let text = format!(
                r#"{{"format":"wavy-flo","version":1,"motionBlur":true,"composition":{{"width":400,"height":240,"fps":30,"duration":60}},
                "layers":[{{"id":"a","name":"a","type":"rect","shapeKind":"rect","duration":60,"motionBlur":true,
                "properties":{{"positionX":{{"value":100,"keyframes":[{{"time":0,"value":100,"easing":"linear"}},{{"time":10,"value":300,"easing":"linear"}}]}},
                "positionY":{{"value":120,"keyframes":[]}},"shapeWidth":{{"value":360,"keyframes":[]}},"shapeHeight":{{"value":200,"keyframes":[]}}}},
                "masks":[{mask}]{curves}}}]}}"#
            );
            wavy_core::project::read_project(text.as_bytes()).expect("a Main")
        };
        let moving = project(
            format!(r#"{{"name":"m","enabled":true,"closed":true,"mode":"add","points":{0},"shapes":[{0},{1}]}}"#, square(-80), square(80)),
            r#","extraCurves":[{"id":"Mask/0/path","curve":{"value":0,"keyframes":[{"time":0,"value":0,"easing":"linear"},{"time":10,"value":1,"easing":"linear"}]}}]"#,
        );
        // Frame 5 is half-way between the two outlines.
        let held = project(format!(r#"{{"name":"m","enabled":true,"closed":true,"mode":"add","points":{}}}"#, square(0)), "");
        let blurred = renderer(false).render(&held, 5.0, WIDE, HIGH);
        assert!(faint(&blurred) > 200, "the layer smears");
        assert_eq!(renderer(false).render(&moving, 5.0, WIDE, HIGH).data(), blurred.data());
        assert_eq!(renderer(true).render(&moving, 5.0, WIDE, HIGH).data(), blurred.data());
    }

    #[test]
    fn lanes_draw_lent_texts_as_the_renderer_would() {
        let mut word = goes(square("word", 200.0, 60.0, 0.0, red()), 0.0, 300.0);
        word.kind = "text".into();
        word.text = "Wavy".into();
        word.font = "Arial".into();
        word.font_size = 80.0;
        let s = scene_of(vec![group("group"), within_group(word, "group"), within_group(goes(square("box", 0.0, 170.0, 60.0, blue()), 300.0, 0.0), "group")]);
        let blurred = as_averaged(&s, 4.0, 8, 1, "a word in a group");
        let mut without = s.clone();
        without.layers.remove(1);
        assert!(blurred.data() != renderer(false).render(&without, 4.0, WIDE, HIGH).data(), "the word is drawn");
    }

    #[test]
    fn a_part_of_a_blurred_frame_is_as_the_whole_has_it() {
        let s = scene_of(vec![
            group("group"),
            within_group(goes(square("one", 0.0, 80.0, 90.0, red()), -100.0, 300.0), "group"),
            within_group(goes(square("two", 0.0, 130.0, 70.0, blue()), 300.0, -100.0), "group"),
            still(square("beneath", 200.0, 170.0, 120.0, Color::rgba8(20, 160, 90, 255))),
        ]);
        let whole = renderer(false).render(&s, 5.0, WIDE, HIGH);
        for lanes in [false, true] {
            let part = renderer(lanes).render_region(&s, 5.0, WIDE, HIGH, [70, 40, 200, 130]);
            assert_eq!(part.data(), crate::cut_from(&whole, 70, 40, 200, 130).data(), "lanes {lanes}");
        }
    }
}
