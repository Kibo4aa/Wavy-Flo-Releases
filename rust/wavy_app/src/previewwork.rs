//! The preview's frames drawn off the window's thread (main.cpp's CPU jobs
//! and Preview::paintEvent's scheduling): workers of their own draw the frames
//! asked for while the window keeps answering the pointer, the next asked
//! when one is done; playing, a frame is drawn for where the playhead will be
//! by the time it is done, and held until it gets there; where one worker
//! cannot keep up a second draws beside it, and where the two cannot, fewer
//! motion-blur samples first and then fewer pixels (the adaptive ladder).
//!
//! Standing still or answering a drag, a change is drawn twice where it must
//! be. First at once (`Want::Quick`): whatever would take long -- a heavy
//! effect to be run again -- is laid from the picture the layer had last,
//! whole, at its own resolution, where the layer is now
//! (Renderer::set_quick). Then, where anything was, exactly (`Want::Exact`),
//! by a worker behind the rest, whose pictures the next step finds. So a drag
//! never waits for an effect, whoever wrote it, and what stands at last is the
//! frame itself.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use eframe::egui;
use tiny_skia::Pixmap;
use wavy_core::project::{Layer, Scene, Wtf8};
use wavy_render::packs::Packs;
use wavy_render::plate::Plate;
use wavy_render::priority::Crew;
use wavy_render::records::Records;
use wavy_render::{Footage, Pictures, Renderer};

/// What the ladder draws at, from the top: the share of the pixels each way
/// (Editor::kAdaptiveScale) ...
pub const SCALE: [f64; 8] = [1.0, 1.0, 0.75, 0.75, 0.56, 0.42, 0.32, 0.25];
/// ... and the motion-blur samples at most (Editor::kAdaptiveBlur).
pub const BLUR: [usize; 8] = [4, 2, 2, 1, 1, 1, 1, 1];

/// The frames drawn at once at most (Preview::kCpuJobs).
pub const JOBS: usize = 2;
/// The viewer's workers: more than play has, for the exact frame to be made
/// beside the steps of a drag drawn at once, and for several steps of a drag
/// whose every step takes long to be on their way at a time (`Steps`).
pub const WORKERS: usize = JOBS + 2;
/// The window draws a drag's steps itself while they take no longer (ms): with
/// all else it does in a pass, it is to be ready for the screen's next picture
/// (every 8 to 17 ms), or every other step is never seen. And it waits no longer
/// than that, in a pass, for a step a worker is about to be done with
/// (`Worker::collect_by`).
pub const QUICK_HERE: f64 = 6.0;
/// Standing still so long with a layer picked, the pictures a drag of it will
/// want are made.
pub const READY_AFTER: Duration = Duration::from_millis(350);

/// `full` as the ladder draws it.
pub fn scaled(full: [usize; 2], scale: f64) -> [usize; 2] {
    full.map(|v| ((v as f64 * scale - 1e-9).ceil() as usize).max(1))
}

/// Playing: a second at a time, how many different pictures were shown says
/// whether to step down the ladder or back up.
#[derive(Default)]
pub struct Adaptive {
    pub level: usize,
    shown: u32,
    last_shown: Option<f64>,
    window: Option<Instant>,
}

impl Adaptive {
    /// Whole again, as when playback stops.
    pub fn reset(&mut self) {
        *self = Adaptive::default();
    }

    /// One pass while playing: the frame the picture on screen is for, the
    /// Main's rate and what a frame takes to draw (0 when not known).
    pub fn tick(&mut self, on_screen: Option<f64>, fps: i32, frame_ms: f64, now: Instant) {
        // How many different pictures: the frame on screen changing.
        if on_screen != self.last_shown {
            self.last_shown = on_screen;
            self.shown += 1;
        }
        let Some(window) = self.window else {
            self.window = Some(now);
            self.shown = 0;
            return;
        };
        let passed = now.duration_since(window);
        if passed < Duration::from_secs(1) {
            return;
        }
        let rate = f64::from(self.shown) / passed.as_secs_f64();
        let fps = f64::from(fps.max(1));
        // Time to spare: a frame drawn in under half of what two jobs at once
        // may take, so a step back up (1.78 times the pixels, or twice the
        // motion-blur samples) still fits.
        let spare = frame_ms > 0.0 && frame_ms < 1000.0 / fps * JOBS as f64 * 0.45;
        if rate < fps * 0.9 {
            self.level = (self.level + 1).min(SCALE.len() - 1);
        } else if rate >= fps * 0.97 && spare && self.level > 0 {
            self.level -= 1;
        }
        self.window = Some(now);
        self.shown = 0;
    }

    pub fn scale(&self) -> f64 {
        SCALE[self.level]
    }

    pub fn blur(&self) -> usize {
        BLUR[self.level]
    }
}

/// When to begin the next of the steps drawn beside one another: evenly, not all
/// in one breath. Two begun in one are done in one too, and are up on the screen
/// at the same moment: the first of them was drawn for nobody.
#[derive(Default)]
pub struct Pace {
    begun: Option<Instant>,
    /// What one takes, of late.
    takes: f64,
}

impl Pace {
    /// One took `ms`.
    pub fn took(&mut self, ms: f64) {
        self.takes = if self.takes > 0.0 { self.takes * 0.7 + ms * 0.3 } else { ms };
    }

    /// What one takes; None before one has been.
    pub fn takes(&self) -> Option<Duration> {
        (self.takes > 0.0).then(|| Duration::from_secs_f64(self.takes / 1000.0))
    }

    /// Whether to begin one now, `under_way` of them being drawn by up to
    /// `most` workers.
    pub fn due(&mut self, under_way: usize, most: usize) -> bool {
        let now = Instant::now();
        let due = under_way < most && (under_way == 0 || self.begun.is_none_or(|at| now.duration_since(at).as_secs_f64() * 1000.0 >= self.takes / most as f64 * 0.8));
        if due {
            self.begun = Some(now);
        }
        due
    }
}

/// A drag of what a layer looks like -- a setting of an effect -- where that
/// takes long to make: drawn at once, its steps would only lay the picture the
/// layer had where it lies already, and nothing of the drag would show before it
/// stopped. They are drawn as they are instead, one begun on the heels of
/// another: however long one takes, a new one is up as often as one is begun.
#[derive(Default)]
pub struct Steps {
    /// The drag that is one.
    pub of: Option<egui::Id>,
    last: Option<Key>,
    pub pace: Pace,
}

impl Steps {
    /// Whatever was begun last, the next is begun.
    pub fn anew(&mut self) {
        self.last = None;
    }

    /// Whether to begin the step `key` now (`Pace::due`).
    pub fn due(&mut self, key: Key, under_way: usize, most: usize) -> bool {
        let due = self.last != Some(key) && self.pace.due(under_way, most);
        if due {
            self.last = Some(key);
        }
        due
    }
}

/// What a drag draws at while its frames are slow, as After Effects' Adaptive
/// Resolution: the share of the pixels each way, and the motion-blur samples at
/// most (0: as many as a render takes).
pub const DRAG: [(f64, usize); 3] = [(1.0, 0), (0.5, 4), (0.25, 2)];
/// A frame of a drag slower than this (ms) does not follow the pointer.
const DRAG_SLOW: f64 = 45.0;

/// The resolution a drag is drawn at: whole until two of its frames in a row
/// are slow, and never finer again while the same drag goes on.
#[derive(Default)]
pub struct DragLadder {
    pub level: usize,
    id: Option<egui::Id>,
    slow: u32,
}

impl DragLadder {
    /// The drag under way, none when there is none; `step_ms`: what the last
    /// step drawn at once took.
    pub fn follow(&mut self, drag: Option<egui::Id>, step_ms: f64) {
        if drag != self.id {
            self.id = drag;
            self.slow = 0;
            // Coarser from the start where a step is known to be very slow.
            self.level = usize::from(drag.is_some() && step_ms > DRAG_SLOW * 3.0);
        }
    }

    /// A frame drawn during the drag, at its level, took `ms`.
    pub fn took(&mut self, ms: f64) {
        if self.id.is_none() {
            return;
        }
        self.slow = if ms > DRAG_SLOW { self.slow + 1 } else { 0 };
        if self.slow >= 2 && self.level + 1 < DRAG.len() {
            self.level += 1;
            self.slow = 0;
        }
    }
}

/// What a picture on screen was drawn from: the frame, the size, what else
/// decides it (edits, a side view) and how much footage had arrived.
pub type Key = (f64, [usize; 2], u64, u64);

/// What a frame is asked of a worker for.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Want {
    /// Playing: the frame, as the playhead comes to it.
    Play,
    /// At once: what would take long laid from what is kept.
    Quick,
    /// The frame itself, beside what is shown meanwhile.
    Exact,
    /// Not to be shown: the pictures a drag of `Ask::ready` will want.
    Ready,
}

/// A frame asked of the worker.
pub struct Ask {
    pub want: Want,
    /// Drawn behind everything else the machine does.
    pub behind: bool,
    /// Set when the frame is no longer wanted.
    pub stop: Arc<AtomicBool>,
    /// The layers a drag may take next (Want::Ready).
    pub ready: Vec<Wtf8>,
    pub key: Key,
    /// The Main as it is shown: a group alone, a side view, a draft already
    /// made of it.
    pub scene: Arc<Scene>,
    pub packs: Arc<Packs>,
    pub footage: HashMap<Wtf8, Footage>,
    /// Motion-blur samples at most; 0, as many as a render takes.
    pub blur_cap: usize,
    /// Counts the times files were to be read again.
    pub files: u64,
    /// Counts what was asked, so a frame older than the one shown is known.
    pub seq: u64,
    /// A drag under way: what it does not change is drawn once and kept.
    pub over: Option<Over>,
    /// Only this part of the frame (x, y, width, height in its pixels), the
    /// viewer zoomed in showing no more (renderRegion); None: all of it.
    pub region: Option<[u32; 4]>,
}

/// What a step of a drag is drawn over (renderOverPlate).
#[derive(Clone)]
pub struct Over {
    /// The Main's layers as the drag found them.
    pub since: Arc<Vec<Arc<Layer>>>,
    pub plate: Arc<Plate>,
    /// The layers picked: those the drag changes, most likely.
    pub picked: Vec<Wtf8>,
    /// What the steps before left for this one.
    pub records: Arc<Records>,
    /// What else the kept picture depends on: footage arrived, files read again.
    pub tag: u64,
}

impl Over {
    /// `scene` at `frame` over the kept picture where it can be, else whole;
    /// the layers the drag moves, turns or scales drawn at the steps of size
    /// that keep their pictures from one step to the next
    /// (Renderer::set_dragged), and whether any was: such a picture is the
    /// drag's, not quite the frame. So is one with a layer whose effect, words
    /// or colour the drag changes: its picture keeps its size from step to
    /// step, so that what the drag leaves alone of it need not be made again
    /// (Renderer::set_changing). `ready`: layers drawn as if a drag moved them.
    /// With `region`, that part of the frame alone, the kept picture of what
    /// lies beneath left aside (the part is the cheaper of the two).
    pub fn render(over: Option<&Over>, renderer: &mut Renderer, scene: &Scene, frame: f64, size: [usize; 2], region: Option<[u32; 4]>, ready: &[Wtf8]) -> (Pixmap, bool) {
        let [width, height] = [size[0] as u32, size[1] as u32];
        let (mut dragged, mut sized, mut changing) = (ready.to_vec(), Vec::new(), Vec::new());
        for (now, was) in over.iter().flat_map(|o| scene.layers.iter().zip(o.since.iter())).filter(|(now, was)| !Arc::ptr_eq(now, was)) {
            let moves = moved(now, was);
            if moves {
                dragged.push(now.id.clone());
                if resized(now, was) {
                    sized.push(now.id.clone());
                }
            }
            if !moves || reshaped(now, was) {
                changing.push(now.id.clone());
            }
        }
        let as_drag = !dragged.is_empty() || !changing.is_empty();
        renderer.set_dragged(dragged);
        renderer.set_sized(sized);
        renderer.set_changing(changing);
        let kept = over.and_then(|o| {
            let differs = |i: usize| o.since.get(i).is_none_or(|was| !Arc::ptr_eq(&scene.layers[i], was));
            // (Those picked too where they are as they were: at the drag's first
            // step, and as it passes there again.)
            let changed: Vec<usize> = (0..scene.layers.len()).filter(|&i| differs(i) || o.picked.contains(&scene.layers[i].id)).collect();
            if !ready.is_empty() {
                // (Dragged by where it stands, its shadow goes with it.)
                renderer.render_kept(scene, &changed, None, frame, (width, height), region, o.tag, &o.records)?;
            }
            renderer.render_kept(scene, &changed, Some(&o.since), frame, (width, height), region, o.tag, &o.records)
        });
        let picture = kept.unwrap_or_else(|| match region {
            Some(part) => renderer.render_region(scene, frame, width, height, part),
            None => over.and_then(|o| renderer.render_over_plate(scene, &o.since, frame, width, height, o.tag, &o.plate)).unwrap_or_else(|| renderer.render(scene, frame, width, height)),
        });
        renderer.set_dragged(Vec::new());
        renderer.set_sized(Vec::new());
        renderer.set_changing(Vec::new());
        (picture, as_drag)
    }
}

/// What places a layer.
const PLACING: [usize; 12] = {
    use wavy_core::project::slot::*;
    [POSITION_X, POSITION_Y, POSITION_Z, SCALE_X, SCALE_Y, SCALE_Z, ROTATION, ROTATION_X, ROTATION_Y, ANCHOR_X, ANCHOR_Y, ANCHOR_Z]
};

/// Whether the property `i` is set or keyed otherwise in `now` than in `was`.
fn other(now: &Layer, was: &Layer, i: usize) -> bool {
    match (now.p.get(i), was.p.get(i)) {
        (Some(a), Some(b)) => a.base.to_bits() != b.base.to_bits() || a.keys.block() != b.keys.block(),
        _ => false,
    }
}

/// Whether `now` stands, turns or is sized otherwise than `was`: its place,
/// scale, rotation, anchor or parent, as set or as keyed.
fn moved(now: &Layer, was: &Layer) -> bool {
    now.parent_id != was.parent_id || PLACING.iter().any(|&i| other(now, was, i))
}

/// Whether its scale is among that.
fn resized(now: &Layer, was: &Layer) -> bool {
    use wavy_core::project::slot::{SCALE_X, SCALE_Y, SCALE_Z};
    now.parent_id != was.parent_id || [SCALE_X, SCALE_Y, SCALE_Z].iter().any(|&i| other(now, was, i))
}

/// Whether a property of what it shows, not of where, is otherwise: a shape
/// sized by its handles while it stands with a corner held.
fn reshaped(now: &Layer, was: &Layer) -> bool {
    (0..now.p.len()).any(|i| !PLACING.contains(&i) && i != wavy_core::project::slot::OPACITY && other(now, was, i))
}

/// Whether all that differs in `now` from what stood in `was` is how layers
/// look, not where any lies, how large it is or when it is there.
pub fn only_looks(now: &[Arc<Layer>], was: &[Arc<Layer>]) -> bool {
    now.len() == was.len() && now.iter().zip(was).filter(|(now, was)| !Arc::ptr_eq(now, was)).all(|(now, was)| !moved(now, was) && !other(now, was, wavy_core::project::slot::OPACITY))
}

/// The drag under way, as the viewer knows it.
pub struct Gesture {
    pub id: egui::Id,
    pub since: Arc<Vec<Arc<Layer>>>,
    pub plate: Arc<Plate>,
}

/// A frame the worker drew.
pub struct Drawn {
    pub want: Want,
    /// Given up: not the frame, and nothing to be shown.
    pub gave_up: bool,
    /// A layer in it is drawn by its last picture (Want::Quick).
    pub lacked: bool,
    pub key: Key,
    pub picture: Arc<Pixmap>,
    pub ms: f64,
    pub on_card: bool,
    pub seq: u64,
    pub blur_cap: usize,
    /// Which of the workers drew it.
    pub job: usize,
    /// Drawn as a step of a drag (Over::render): drawn again, whole, once let
    /// go.
    pub dragged: bool,
    /// The part of the frame drawn, as asked (Ask::region); None: all of it.
    pub region: Option<[u32; 4]>,
}

/// The workers, and the frames asked of them and not yet done, as asked.
pub struct Worker {
    asks: Vec<Sender<Ask>>,
    drawn: Receiver<Drawn>,
    under_way: Vec<UnderWay>,
    /// Each worker's threads, once it has started.
    crews: Vec<Arc<OnceLock<Crew>>>,
}

/// A frame asked and not yet done.
pub struct UnderWay {
    /// Which worker draws it.
    pub job: usize,
    pub key: Key,
    pub want: Want,
    /// Asked as a step of a drag.
    pub dragged: bool,
    begun: Instant,
    stop: Arc<AtomicBool>,
}

impl UnderWay {
    /// Told to be given up.
    pub fn stopped(&self) -> bool {
        self.stop.load(Ordering::Relaxed)
    }
}

impl Worker {
    /// Workers that ask `ctx` to repaint when a frame is done, their layer
    /// pictures kept in `pictures` with the window's: `count` of them, JOBS at
    /// least.
    pub fn start(ctx: egui::Context, pictures: &Pictures, count: usize) -> Option<Worker> {
        let (done, drawn) = channel::<Drawn>();
        let mut asks = Vec::with_capacity(count);
        let mut crews = Vec::with_capacity(count);
        for job in 0..count.max(JOBS) {
            let (ask, asked) = channel::<Ask>();
            let (done, ctx, pictures) = (done.clone(), ctx.clone(), pictures.clone());
            let crew = Arc::new(OnceLock::new());
            crews.push(crew.clone());
            std::thread::Builder::new()
                .name(format!("preview {}", job + 1))
                .stack_size(8 << 20)
                .spawn(move || draw(job, &asked, &done, &ctx, &pictures, &crew))
                .ok()?;
            asks.push(ask);
        }
        Some(Worker { asks, drawn, under_way: Vec::new(), crews })
    }

    /// Playback's frames being drawn or waiting to be.
    pub fn under_way(&self) -> impl Iterator<Item = f64> + '_ {
        self.under_way.iter().filter(|u| u.want == Want::Play).map(|u| u.key.0)
    }

    /// The frames under way and still wanted that are such.
    pub fn drawing(&self, such: impl Fn(&UnderWay) -> bool) -> usize {
        self.under_way.iter().filter(|u| !u.stopped() && such(u)).count()
    }

    /// Those under way that are such are no longer wanted: each is given up at
    /// its next effect or layer.
    pub fn stop(&self, such: impl Fn(&UnderWay) -> bool) {
        for u in self.under_way.iter().filter(|u| such(u)) {
            u.stop.store(true, Ordering::Relaxed);
        }
    }

    /// The exact frames under way behind everything else, or not: while
    /// something is dragged, its steps come first.
    pub fn put_behind(&self, behind: bool) {
        for u in self.under_way.iter().filter(|u| u.want == Want::Exact) {
            if let Some(crew) = self.crews.get(u.job).and_then(|c| c.get()) {
                crew.put_behind(behind);
            }
        }
    }

    /// An idle worker for a frame beside the others: the last that is, the
    /// first ones being playback's and the quick steps'.
    pub fn beside(&self) -> Option<usize> {
        (0..self.asks.len()).rev().find(|&job| self.under_way.iter().all(|u| u.job != job))
    }

    /// The worker to ask next, `jobs` of them wanted at once: an idle one of
    /// those, else -- playing, one being enough -- behind the first one's
    /// frame, so that it does not stand idle until the window has looked.
    /// None: they have what they can use.
    pub fn free(&self, jobs: usize, playing: bool) -> Option<usize> {
        let busy = |job: usize| self.under_way.iter().filter(|u| u.job == job).count();
        (0..jobs.clamp(1, JOBS)).find(|&job| busy(job) == 0).or_else(|| (playing && jobs == 1 && busy(0) < 2 && busy(1) == 0).then_some(0))
    }

    pub fn ask(&mut self, job: usize, ask: Ask) {
        let under_way = UnderWay { job, key: ask.key, want: ask.want, dragged: ask.over.is_some(), begun: Instant::now(), stop: ask.stop.clone() };
        if self.asks[job].send(ask).is_ok() {
            self.under_way.push(under_way);
        }
    }

    /// The frames done since last looked.
    pub fn collect(&mut self) -> Vec<Drawn> {
        let done: Vec<Drawn> = self.drawn.try_iter().collect();
        self.taken(&done);
        done
    }

    fn taken(&mut self, done: &[Drawn]) {
        for drawn in done {
            // A worker draws in the order it was asked.
            if let Some(i) = self.under_way.iter().position(|u| u.job == drawn.job) {
                self.under_way.remove(i);
            }
        }
    }

    /// The steps of a drag done, the first of them waited for where it is to be
    /// done by `until`, going by what such steps take: it is up in this very pass
    /// of the window then. Left for the next it would be up a picture of the
    /// screen later -- or never, where another is done by then: the window's
    /// passes do not come evenly, but at times two on each other's heels and then
    /// none for as long as both.
    pub fn collect_by(&mut self, until: Instant, takes: impl Fn(Want) -> Option<Duration>) -> Vec<Drawn> {
        let mut done = self.collect();
        let due = self.under_way.iter().filter(|u| u.dragged && !u.stopped()).filter_map(|u| takes(u.want).map(|takes| u.begun + takes)).min();
        if done.is_empty() && due.is_some_and(|due| due <= until) {
            done.extend(self.drawn.recv_timeout(until.saturating_duration_since(Instant::now())));
            self.taken(&done);
        }
        done
    }
}

/// One worker: a renderer of its own, drawing what it is asked in turn, its
/// layer pictures kept with the window's and the other worker's -- a drag's
/// step drawn here finds what the last, drawn there, made (the C++'s threads
/// kept theirs in one rasterCache).
fn draw(job: usize, asked: &Receiver<Ask>, done: &Sender<Drawn>, ctx: &egui::Context, pictures: &Pictures, crew: &OnceLock<Crew>) {
    let workers = wavy_render::share::join_workers(1.0);
    let crew = crew.get_or_init(|| Crew::mine(workers.as_ref()));
    let mut renderer = Renderer::new();
    renderer.share_pictures(pictures);
    let (mut packs, mut files) = (0usize, 0u64);
    while let Some(ask) = renderer.next_of(asked) {
        let now = Arc::as_ptr(&ask.packs) as usize;
        if now != packs {
            renderer.set_packs(ask.packs.clone());
            // An effect read again while the program runs -- not the first
            // set a worker is given: the pictures are the others' as well.
            if packs != 0 {
                renderer.forget_pictures();
            }
            packs = now;
        }
        if ask.files != files && packs != 0 {
            renderer.forget_files();
        }
        if ask.files != files {
            files = ask.files;
        }
        crew.put_behind(ask.behind);
        renderer.set_files_read(ask.files);
        renderer.footage = ask.footage;
        renderer.set_blur_cap(ask.blur_cap);
        renderer.set_interactive(ask.want != Want::Play);
        renderer.set_quick(ask.want == Want::Quick);
        renderer.set_stop(Some(ask.stop));
        let (frame, size) = (ask.key.0, ask.key.1);
        let runs = wavy_render::card::runs();
        let began = Instant::now();
        let (picture, dragged) = Over::render(ask.over.as_ref(), &mut renderer, &ask.scene, frame, size, ask.region, &ask.ready);
        let (gave_up, lacked) = (renderer.gave_up(), renderer.lacked());
        let ms = began.elapsed().as_secs_f64() * 1000.0;
        let on_card = wavy_render::card::runs() != runs;
        // The footage's pictures let go with the frame made.
        renderer.footage.clear();
        if done.send(Drawn { want: ask.want, gave_up, lacked, key: ask.key, picture: Arc::new(picture), ms, on_card, seq: ask.seq, blur_cap: ask.blur_cap, job, dragged, region: ask.region }).is_err() {
            break;
        }
        ctx.request_repaint();
    }
}

/// The pixels of a frame `size` the viewer shows, `seen` being its share of
/// the Main each way (left, top, right, bottom, 0 to 1): x0, y0, x1, y1.
pub fn seen_pixels(size: [usize; 2], seen: [f32; 4]) -> [u32; 4] {
    let at = |share: f32, n: usize, up: bool| {
        let v = f64::from(share.clamp(0.0, 1.0)) * n as f64;
        (if up { (v - 1e-6).ceil() } else { (v + 1e-6).floor() }).clamp(0.0, n as f64) as u32
    };
    [at(seen[0], size[0], false), at(seen[1], size[1], false), at(seen[2], size[0], true), at(seen[3], size[1], true)]
}

/// The part of a frame `size` to draw for what the viewer shows (`seen`): that
/// and a margin round it -- an eighth of it each way, 32 pixels at least -- in
/// steps of 32 pixels, so that a little panning finds it drawn already. None
/// where that comes to most of the frame: all of it is drawn.
pub fn part_to_draw(size: [usize; 2], seen: [f32; 4]) -> Option<[u32; 4]> {
    let [x0, y0, x1, y1] = seen_pixels(size, seen);
    if x1 <= x0 || y1 <= y0 {
        return None;
    }
    let margin = |a: u32, b: u32| ((b - a) / 8).max(32);
    let (mx, my) = (margin(x0, x1), margin(y0, y1));
    let (w, h) = (size[0] as u32, size[1] as u32);
    let (x0, y0) = ((x0.saturating_sub(mx) / 32) * 32, (y0.saturating_sub(my) / 32) * 32);
    let (x1, y1) = ((x1 + mx).div_ceil(32) * 32, (y1 + my).div_ceil(32) * 32);
    let (x1, y1) = (x1.min(w), y1.min(h));
    // Most of the frame: drawn whole, which also keeps its picture for later.
    if u64::from(x1 - x0) * u64::from(y1 - y0) * 5 >= u64::from(w) * u64::from(h) * 4 {
        return None;
    }
    Some([x0, y0, x1 - x0, y1 - y0])
}

/// Whether the picture up, drawn for a frame `size` and (where only a part was
/// drawn) holding the part `shown` of it, holds all the viewer shows of the
/// frame (`seen`; None: all of it).
pub fn holds_what_shows(size: [usize; 2], shown: Option<[u32; 4]>, seen: Option<[f32; 4]>) -> bool {
    let Some([x, y, w, h]) = shown else { return true };
    let Some(seen) = seen else { return false };
    let [x0, y0, x1, y1] = seen_pixels(size, seen);
    x0 >= x && y0 >= y && x1 <= x + w && y1 <= y + h
}

/// Playback's loop, `length` frames from `first`: `frame` brought into it.
pub fn wrap(frame: f64, first: f64, length: f64) -> f64 {
    let length = length.max(1.0);
    first + ((frame - first) % length + length) % length
}

/// How far ahead of the playhead `frame` lies in the order playback reaches
/// it (it loops): below nought behind it.
pub fn ahead_of(frame: f64, playhead: f64, length: f64) -> f64 {
    let length = length.max(1.0);
    (frame - playhead + length * 1.5) % length - length * 0.5
}

/// Playing, the frame drawn now is for where the playhead will be when it is
/// done: the time a frame takes, and the moment it takes to be picked up.
pub fn lead(frame_ms: f64, fps: i32) -> f64 {
    let fps = fps.max(1);
    ((frame_ms + 6.0) * f64::from(fps) / 1000.0).round().clamp(0.0, f64::from(fps))
}

/// The viewer's state for the worker: what it was asked last and shows.
#[derive(Default)]
pub struct Live {
    /// None where frames are drawn on the window's thread alone (tests, a
    /// screenshot's run).
    pub worker: Option<Worker>,
    pub adaptive: Adaptive,
    /// Stopped: the resolution a drag is drawn at, and what the last step
    /// drawn at once took.
    pub drag: DragLadder,
    pub quick_ms: f64,
    /// What came of the last step of this drag that was drawn at once, and the
    /// steps of one that shows nothing so.
    pub came: Option<Came>,
    pub steps: Steps,
    /// The steps drawn at once by the workers, one beside another.
    pub quick: Pace,
    /// Where the playhead was of late, while something is dragged; and while nothing is.
    pub hand: crate::scrub::Hand,
    pub key: crate::scrub::Key,
    /// Playing: frames drawn ahead, waiting for the playhead.
    pub held: Vec<Drawn>,
    /// What a frame takes to draw: the last whole one, and while playing a
    /// running mean of them.
    pub last_ms: f64,
    pub playing_ms: f64,
    /// Drawn by the worker: what is on screen (the status bar says "async").
    pub from_worker: bool,
    /// What the picture on screen was asked as, and drawn with, and whether
    /// as a step of a drag (drawn again once let go).
    pub shown_seq: u64,
    pub shown_blur_cap: usize,
    pub shown_dragged: bool,
    /// The part of the frame the picture up holds (Drawn::region); None: all.
    pub shown_region: Option<[u32; 4]>,
    /// The picture up has a layer drawn by its last picture (Drawn::lacked):
    /// the frame itself is being made.
    pub shown_lacked: bool,
    /// The last frame drawn at once, or asked to be, and what came of it; None
    /// where it is worth drawing so again, more being kept than there was.
    pub tried: Option<Tried>,
    /// Since when the picture up has been the frame wanted, and the layers
    /// whose pictures for a drag were asked for since.
    pub still: Option<(Key, Instant)>,
    pub readied: Option<(Key, Vec<Wtf8>)>,
    /// The layer pictures the window's renderer, the workers' and the
    /// pre-render's keep together.
    pub pictures: Pictures,
    /// The last thing asked.
    pub seq: u64,
    /// The times files were to be read again, and the times the picture on
    /// screen was let go of (`stale` until another is up).
    pub files: u64,
    pub generation: u64,
    pub stale: bool,
    /// The drag under way, if any.
    pub gesture: Option<Gesture>,
    /// What the steps of a drag leave as it is, for the next one.
    pub records: Arc<Records>,
}

/// A frame drawn at once (Want::Quick): what it was drawn as, and what came of
/// it.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Tried {
    pub key: Key,
    pub part: Option<[u32; 4]>,
    pub dragging: bool,
    pub came: Came,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Came {
    /// Asked of a worker.
    Asked,
    /// The frame.
    Whole,
    /// With a layer's last picture in it.
    Lacking,
    /// Nothing: a layer has no picture at this frame yet.
    Nothing,
}

impl Came {
    pub fn of(gave_up: bool, lacked: bool) -> Came {
        if gave_up {
            Came::Nothing
        } else if lacked {
            Came::Lacking
        } else {
            Came::Whole
        }
    }
}

impl Live {
    /// Everything but the frame, the size and the footage that decides a
    /// picture: the Main's change count, the side looked from, the group seen
    /// alone, Draft, and the pictures let go of.
    pub fn stamp(&self, changes: u64, side: u64, group: &Wtf8, draft: bool) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        (changes, side, group, draft, self.generation, self.files).hash(&mut hasher);
        hasher.finish()
    }

    /// What a frame takes: while playing the running mean, else the last.
    pub fn per_frame(&self) -> f64 {
        if self.playing_ms > 0.0 {
            self.playing_ms
        } else {
            self.last_ms
        }
    }

    /// What a frame takes, as told by one the worker or the window made.
    pub fn took(&mut self, ms: f64) {
        self.last_ms = ms;
        self.playing_ms = if self.playing_ms > 0.0 { self.playing_ms * 0.6 + ms * 0.4 } else { ms };
    }

    /// Playback stopped: the ladder whole again and what was held let go.
    pub fn stopped(&mut self) {
        self.adaptive.reset();
        self.held.clear();
        self.playing_ms = 0.0;
    }

    /// Of the frames held, the latest the playhead has reached; every one it
    /// has reached, and any outside the loop, let go.
    pub fn due(&mut self, playhead: f64, first: f64, length: f64) -> Option<Drawn> {
        let mut due: Option<usize> = None;
        for (i, held) in self.held.iter().enumerate() {
            let ahead = ahead_of(held.key.0, playhead, length);
            if ahead <= 0.25 && due.is_none_or(|d| ahead > ahead_of(self.held[d].key.0, playhead, length)) {
                due = Some(i);
            }
        }
        let shown = due.map(|i| self.held.swap_remove(i));
        self.held.retain(|h| ahead_of(h.key.0, playhead, length) > 0.25 && h.key.0 >= first && h.key.0 < first + length);
        shown
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_ladder_steps_down_when_too_few_show_and_back_with_time_to_spare() {
        let mut a = Adaptive::default();
        let start = Instant::now();
        let at = |ms: u64| start + Duration::from_millis(ms);
        a.tick(Some(0.0), 30, 100.0, at(0));
        // Ten pictures in a second of a 30 fps Main: a step down.
        for k in 1..=10 {
            a.tick(Some(f64::from(k)), 30, 100.0, at(k as u64 * 100));
        }
        a.tick(Some(11.0), 30, 100.0, at(1001));
        assert_eq!(a.level, 1);
        assert_eq!((a.scale(), a.blur()), (1.0, 2));
        // Thirty a second with a frame made in 10 ms: a step back up.
        for k in 0..31 {
            a.tick(Some(100.0 + f64::from(k)), 30, 10.0, at(1001 + k as u64 * 33));
        }
        a.tick(Some(200.0), 30, 10.0, at(2010));
        assert_eq!(a.level, 0);
        a.level = 7;
        assert_eq!((a.scale(), a.blur()), (0.25, 1));
        a.reset();
        assert_eq!(a.level, 0);
    }

    #[test]
    fn a_slow_drag_is_drawn_coarser_and_the_next_starts_whole() {
        let mut d = DragLadder::default();
        let (one, two) = (Some(egui::Id::unique("one")), Some(egui::Id::unique("two")));
        d.follow(one, 20.0);
        assert_eq!(d.level, 0);
        // One slow step (the plate being made) is not enough.
        d.took(200.0);
        d.took(10.0);
        d.took(60.0);
        assert_eq!(d.level, 0);
        d.took(60.0);
        assert_eq!(d.level, 1);
        d.follow(one, 20.0);
        assert_eq!(d.level, 1, "the same drag stays where it came to");
        d.took(60.0);
        d.took(60.0);
        d.took(60.0);
        d.took(60.0);
        assert_eq!(d.level, DRAG.len() - 1);
        d.follow(None, 20.0);
        assert_eq!(d.level, 0);
        d.follow(two, 400.0);
        assert_eq!(d.level, 1, "a step known to be very slow starts coarser");
    }

    /// Moved, turned or scaled -- set or keyed -- a layer is drawn as a drag's;
    /// one whose glow or colour changes, exactly.
    #[test]
    fn a_layer_moved_or_scaled_is_drawn_as_a_drags() {
        use wavy_core::project::slot;
        let mut was = Layer::new();
        was.glow = 10.0;
        let now = |f: &dyn Fn(&mut Layer)| {
            let mut l = was.clone();
            f(&mut l);
            l
        };
        assert!(!moved(&now(&|_| {}), &was), "the same");
        assert!(moved(&now(&|l| l.p[slot::SCALE_X].base = 1.5), &was), "scaled");
        assert!(moved(&now(&|l| l.p[slot::POSITION_Y].base = 30.0), &was), "moved");
        assert!(moved(&now(&|l| l.p[slot::ROTATION].keys.edit(|list| wavy_core::keys::set(list, 0.0, 45.0))), &was), "turned, keyed");
        assert!(moved(&now(&|l| l.parent_id = "other".into()), &was), "another parent");
        assert!(!moved(&now(&|l| l.glow = 30.0), &was), "a wider glow");
        assert!(!moved(&now(&|l| l.p[slot::OPACITY].base = 0.5), &was), "fainter");
    }

    /// Zoomed in, the part drawn is what shows and a margin, in steps of 32
    /// pixels; most of the frame showing, all of it. A picture of a part holds
    /// what shows while the view stays within it.
    #[test]
    fn a_part_is_drawn_for_what_the_viewer_shows() {
        let size = [1920, 1080];
        // The middle quarter showing (zoomed in twice over).
        let part = part_to_draw(size, [0.25, 0.25, 0.75, 0.75]).expect("a part");
        assert_eq!(part, [352, 192, 1216, 704]);
        assert!(part.iter().all(|v| v % 32 == 0));
        // All but a sliver showing: all of it.
        assert_eq!(part_to_draw(size, [0.02, 0.0, 1.0, 1.0]), None);
        // A corner showing, at the frame's edge.
        let corner = part_to_draw(size, [0.0, 0.0, 0.3, 0.2]).expect("a part");
        assert_eq!((corner[0], corner[1]), (0, 0));
        // Held: a little panning stays within the part, a long way does not.
        assert!(holds_what_shows(size, Some(part), Some([0.27, 0.26, 0.77, 0.76])));
        assert!(!holds_what_shows(size, Some(part), Some([0.5, 0.5, 1.0, 1.0])));
        // A whole picture holds anything; a part never holds all of it.
        assert!(holds_what_shows(size, None, Some([0.25, 0.25, 0.75, 0.75])));
        assert!(!holds_what_shows(size, Some(part), None));
    }

    #[test]
    fn playback_looks_ahead_round_the_loop() {
        assert_eq!(wrap(62.0, 10.0, 50.0), 12.0);
        assert_eq!(wrap(8.0, 10.0, 50.0), 58.0);
        assert!((ahead_of(12.0, 58.0, 50.0) - 4.0).abs() < 1e-9);
        assert!((ahead_of(55.0, 58.0, 50.0) - -3.0).abs() < 1e-9);
        assert_eq!(lead(100.0, 30), 3.0);
        assert_eq!(lead(0.0, 30), 0.0);
        assert_eq!(lead(5000.0, 30), 30.0);
    }

    #[test]
    fn a_second_worker_only_when_two_are_wanted() {
        let (ask, _asked) = channel::<Ask>();
        let (other, _other) = channel::<Ask>();
        let (beside, _beside) = channel::<Ask>();
        let (done, drawn) = channel::<Drawn>();
        let mut w = Worker { asks: vec![ask, other, beside], drawn, under_way: Vec::new(), crews: Vec::new() };
        let under = |job: usize, frame: f64, want: Want| UnderWay { job, key: (frame, [1, 1], 7, 0), want, dragged: false, begun: Instant::now(), stop: Arc::default() };
        assert_eq!((w.free(1, false), w.free(2, false), w.beside()), (Some(0), Some(0), Some(2)));
        w.under_way.push(under(0, 5.0, Want::Play));
        // Stopped, one at a time; playing, the next waits behind it.
        assert_eq!((w.free(1, false), w.free(1, true), w.free(2, true)), (None, Some(0), Some(1)));
        assert_eq!((w.drawing(|u| u.key.2 == 7), w.drawing(|u| u.key.2 == 8)), (1, 0));
        w.under_way.push(under(1, 6.0, Want::Play));
        assert_eq!((w.free(1, true), w.free(2, true)), (None, None));
        // The third is for a frame beside them; told to stop, it is not
        // counted as being drawn, but its worker is not idle yet.
        w.under_way.push(under(2, 9.0, Want::Exact));
        w.stop(|u| u.want == Want::Exact);
        assert_eq!((w.drawing(|u| u.want == Want::Exact), w.beside()), (0, None));
        w.under_way.pop();
        // The second's done first: its frame, not the first's, leaves.
        done.send(Drawn { want: Want::Play, gave_up: false, lacked: false, key: (6.0, [1, 1], 7, 0), picture: Arc::new(Pixmap::new(1, 1).unwrap()), ms: 1.0, on_card: false, seq: 2, blur_cap: 0, job: 1, dragged: false, region: None }).unwrap();
        assert_eq!(w.collect().len(), 1);
        assert_eq!(w.under_way().collect::<Vec<_>>(), [5.0]);
    }

    /// A step of a drag that is as good as done is waited for, and no other
    /// frame; one that takes longer than a pass may is not.
    #[test]
    fn a_step_about_to_be_done_is_up_in_the_same_pass() {
        let (ask, _asked) = channel::<Ask>();
        let (done, drawn) = channel::<Drawn>();
        let mut w = Worker { asks: vec![ask], drawn, under_way: Vec::new(), crews: Vec::new() };
        let begun = Instant::now();
        let step = |dragged: bool| UnderWay { job: 0, key: (5.0, [1, 1], 7, 0), want: Want::Exact, dragged, begun, stop: Arc::default() };
        let takes = |ms: u64| move |want: Want| (want == Want::Exact).then_some(Duration::from_millis(ms));
        let until = begun + Duration::from_secs(5);
        // (Waited for in vain, these would take the five seconds.)
        w.under_way.push(step(false));
        assert!(w.collect_by(until, takes(20)).is_empty(), "no step of a drag");
        w.under_way[0].dragged = true;
        assert!(w.collect_by(until, takes(9000)).is_empty(), "not done by then");
        assert!(w.collect_by(until, |_| None).is_empty(), "none known to be");
        w.stop(|_| true);
        assert!(w.collect_by(until, takes(20)).is_empty(), "given up");
        assert!(begun.elapsed() < Duration::from_secs(2));
        w.under_way = vec![step(true)];
        let worker = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(20));
            done.send(Drawn { want: Want::Exact, gave_up: false, lacked: false, key: (5.0, [1, 1], 7, 0), picture: Arc::new(Pixmap::new(1, 1).unwrap()), ms: 20.0, on_card: false, seq: 1, blur_cap: 0, job: 0, dragged: true, region: None }).unwrap();
        });
        assert_eq!(w.collect_by(until, takes(20)).len(), 1);
        assert_eq!(w.under_way().count(), 0);
        worker.join().unwrap();
    }

    /// Steps beside one another are begun evenly, not in one breath.
    #[test]
    fn steps_beside_one_another_are_begun_apart() {
        let mut pace = Pace::default();
        assert!(pace.due(0, 2) && pace.due(1, 2), "how long they take is not known yet");
        pace.took(4000.0);
        assert!(!pace.due(1, 2), "in one breath with the last");
        assert!(!pace.due(2, 2), "as many as there may be");
        assert!(pace.due(0, 2), "with none under way there is nothing to wait for");
        pace.begun = Instant::now().checked_sub(Duration::from_secs(3));
        assert!(pace.begun.is_none() || pace.due(1, 2), "half a step on");
        let mut steps = Steps::default();
        let key = |frame: f64| (frame, [1, 1], 7, 0);
        assert!(steps.due(key(1.0), 0, 3) && !steps.due(key(1.0), 0, 3) && steps.due(key(2.0), 0, 3), "the same step but once");
    }

    #[test]
    fn held_frames_go_up_when_the_playhead_reaches_them() {
        let frame = |f: f64| Drawn { want: Want::Play, gave_up: false, lacked: false, key: (f, [1, 1], 0, 0), picture: Arc::new(Pixmap::new(1, 1).unwrap()), ms: 1.0, on_card: false, seq: 1, blur_cap: 0, job: 0, dragged: false, region: None };
        let mut live = Live::default();
        live.held.extend([frame(5.0), frame(8.0), frame(12.0)]);
        assert!(live.due(2.0, 0.0, 30.0).is_none());
        assert_eq!(live.held.len(), 3);
        assert_eq!(live.due(9.0, 0.0, 30.0).map(|d| d.key.0), Some(8.0));
        assert_eq!(live.held.iter().map(|d| d.key.0).collect::<Vec<_>>(), [12.0]);
    }
}
