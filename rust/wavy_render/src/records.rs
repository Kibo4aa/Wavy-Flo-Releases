//! What a step of a drag leaves as it is, kept from the step before.
//!
//! From one step to the next only the layers under the hand change, and those
//! that hang on them (reads.rs). Yet each step gathered anew what every layer of
//! the frame lays -- where all of them stand at each moment of the shutter, what
//! their effects make of them, their lights -- and laid all of it over one
//! another again. Here a pass keeps what it gathered (staged.rs's acts), by the
//! stretches of its layers that nothing changed touches, and the next step takes
//! them as they stand: it draws the layers that did change, between them.
//!
//! What lies beneath the lowest changed layer is one picture on the card then,
//! and so is each stretch over it that is only laid over what is there. An
//! Effect Layer works on all that lies beneath it: over a changed layer it is
//! run again, over the picture that is ready there.
//!
//! The same in a group, whose layers are a Main of their own: one layer of it
//! changed, the rest of the group stands, and the rest of the Main.

use std::collections::hash_map::DefaultHasher;
use std::collections::{HashMap, HashSet, VecDeque};
use std::hash::{Hash, Hasher};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use tiny_skia::Pixmap;
use wavy_core::project::{Layer, Scene, Wtf8};

use crate::staged::{self, Act};
use crate::{blend, instances, places, reads, shutter, Renderer};

/// What is kept for the drags of late, shared by the renderers that draw their
/// steps.
#[derive(Default)]
pub struct Records {
    kept: Mutex<VecDeque<Arc<Epoch>>>,
}

/// Whether what the effects of a layer under the hand do shows while the shutter
/// is open (shutter.rs), as it was found of late. Finding it out takes several
/// pictures of the layer, and it is seldom another from one step of a drag to the
/// next: it is found anew every so often, and the steps between go by that. (The
/// frame let go of goes by what is found of it alone.)
#[derive(Default)]
pub(crate) struct Looks(Mutex<HashMap<(Wtf8, u64), (bool, Instant)>>);

/// How long a drag goes by what was found.
const LATELY: Duration = Duration::from_millis(250);

impl Looks {
    /// What was found of `layer` in the frame at `center`: none where nothing
    /// was, or too long ago -- for one who asks alone, to find it anew.
    pub(crate) fn lately(&self, layer: &Wtf8, center: f64) -> Option<bool> {
        let mut found = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let (moves, at) = found.get_mut(&(layer.clone(), center.to_bits()))?;
        if at.elapsed() < LATELY {
            return Some(*moves);
        }
        *at = Instant::now();
        None
    }

    /// Whether anything was found of it.
    pub(crate) fn knows(&self, layer: &Wtf8, center: f64) -> bool {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).contains_key(&(layer.clone(), center.to_bits()))
    }

    pub(crate) fn seen(&self, layer: &Wtf8, center: f64, moves: bool) {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).insert((layer.clone(), center.to_bits()), (moves, Instant::now()));
    }
}

/// Drags whose frame is kept: the one under way, and what the layer picked may be
/// dragged by next, its shadow changing with it or not.
const DRAGS: usize = 3;
/// Stretches kept of one before it is begun anew.
const STRETCHES: usize = 256;

impl Records {
    /// Everything let go.
    pub fn clear(&self) {
        self.kept.lock().unwrap_or_else(PoisonError::into_inner).clear();
    }
}

/// What a frame is of besides its layers.
#[derive(Clone, Copy, PartialEq)]
struct Asked {
    frame: f64,
    size: (u32, u32),
    /// The part of it alone.
    region: Option<[u32; 4]>,
    /// Whatever else its pictures hang on: footage arrived, files read again.
    tag: u64,
    blurs: bool,
    samples: usize,
}

/// The frame of one drag: all its steps are drawn with the same layers changed.
struct Epoch {
    asked: Asked,
    /// The Main's layers as they stood, the changed ones among them.
    scene: Scene,
    changed: Vec<usize>,
    /// Those of them whose shadows change as well.
    reshaped: Vec<usize>,
    /// The layers, by their ids, drawn otherwise at each step.
    touched: HashSet<Wtf8>,
    /// What the untouched stretches of its passes came to, by their names.
    acts: Mutex<HashMap<u64, Arc<Vec<Act>>>>,
    looks: Arc<Looks>,
}

/// Whether a changed layer is still the one the others knew: named, placed in
/// the groups and used by them as it was.
fn stands_for(now: &Layer, was: &Layer) -> bool {
    (&now.id, &now.name, &now.kind, &now.group_id, &now.track_matte_id, now.three_d, now.casts_shadows) == (&was.id, &was.name, &was.kind, &was.group_id, &was.track_matte_id, was.three_d, was.casts_shadows)
        && (now.visible, now.start, now.duration, &now.blend_mode, now.accepts_lights, now.light_shadows) == (was.visible, was.start, was.duration, &was.blend_mode, was.accepts_lights, was.light_shadows)
        && (now.isolated, now.shares_main_view, now.casts_only()) == (was.isolated, was.shares_main_view, was.casts_only())
}

impl Epoch {
    fn stands(&self, s: &Scene, changed: &[usize], reshaped: &[usize], asked: Asked) -> bool {
        self.asked == asked
            && self.changed == changed
            && reshaped.iter().all(|i| self.reshaped.contains(i))
            && self.scene.layers.len() == s.layers.len()
            && s.layers.iter().zip(&self.scene.layers).enumerate().all(|(i, (now, was))| Arc::ptr_eq(now, was) || (changed.binary_search(&i).is_ok() && stands_for(now, was)))
            && crate::plate::same_settings(&self.scene, s)
    }
}

/// A pass over one Main's layers -- the project's, or a group's -- and where what
/// it leaves is kept.
#[derive(Clone)]
pub(crate) struct Pass {
    epoch: Arc<Epoch>,
    /// Which of the frame's passes it is.
    name: u64,
}

impl Pass {
    /// The pass over the layers of the group `id`.
    pub(crate) fn within(&self, id: &Wtf8) -> Pass {
        let mut h = DefaultHasher::new();
        (self.name, id.as_bytes()).hash(&mut h);
        Pass { name: h.finish(), ..self.clone() }
    }
}

/// One stretch of the order that a pass draws its layers in.
struct Stretch {
    from: usize,
    to: usize,
    name: u64,
    acts: Option<Arc<Vec<Act>>>,
}

/// A stretch being drawn, to be kept.
struct Open {
    name: u64,
    to: usize,
    /// How many acts there were before it, and how often all of them had been
    /// made one picture.
    before: usize,
    realised: u64,
    lacked: bool,
}

/// A pass on its way through its layers, over what is kept.
pub(crate) struct Walk {
    pub(crate) pass: Pass,
    /// The stretches still to come, the lowest first.
    stretches: VecDeque<Stretch>,
    open: Option<Open>,
    /// By layer, whether it is drawn at all: not in a stretch that is kept.
    pub(crate) draws: Vec<bool>,
}

/// What a pass draws, as it is parted.
pub(crate) struct Order<'a> {
    pub(crate) layers: &'a [usize],
    pub(crate) windows: &'a [(f64, f64)],
    /// The first it draws, all beneath being hidden.
    pub(crate) first: usize,
    /// Those drawn together at the moments of a shutter, by where they begin.
    pub(crate) runs: &'a HashMap<usize, shutter::Run>,
    /// Whether a layer draws anything at the frame.
    pub(crate) shows: &'a dyn Fn(usize) -> bool,
    /// The canvas, and what part of the Main it shows.
    pub(crate) size: (u32, u32),
    pub(crate) view: Option<(f64, f64, f64, f64)>,
}

impl Pass {
    /// The way through the layers of `s`, drawn in this order.
    pub(crate) fn walk(self, s: &Scene, order: &Order) -> Walk {
        let touched: Vec<bool> = s.layers.iter().map(|l| self.epoch.touched.contains(&l.id)).collect();
        let kept = self.epoch.acts.lock().unwrap_or_else(PoisonError::into_inner);
        let mut stretches: VecDeque<Stretch> = VecDeque::new();
        let mut draws = vec![false; s.layers.len()];
        // Whether anything touched lies beneath; where the stretch being told
        // began, and what is in it.
        let (mut under, mut begun) = (false, None::<usize>);
        let mut h = DefaultHasher::new();
        let mut at = order.first;
        let mut close = |begun: &mut Option<usize>, h: &mut DefaultHasher, to: usize, draws: &mut [bool]| {
            let Some(from) = begun.take() else { return };
            let view = order.view.map(|(sx, sy, dx, dy)| [sx, sy, dx, dy].map(f64::to_bits));
            (self.name, from == order.first, order.size, view).hash(h);
            let name = std::mem::take(h).finish();
            let acts = kept.get(&name).cloned();
            if acts.is_none() {
                order.layers[from..to].iter().for_each(|&i| draws[i] = true);
            }
            stretches.push_back(Stretch { from, to, name, acts });
        };
        while at < order.layers.len() {
            let run = order.runs.get(&at);
            let to = run.map_or(at, |run| run.last) + 1;
            let step = &order.layers[at..to];
            // What works on all that lies beneath it, or takes it away.
            let on_all = |i: usize| s.layers[i].kind == "effect" || blend::of(s.layers[i].blend_mode.as_bytes()) == blend::Mode::Qt(tiny_skia::BlendMode::DestinationIn);
            let shown = step.iter().any(|&i| (order.shows)(i));
            if step.iter().any(|&i| touched[i] || (under && on_all(i))) {
                close(&mut begun, &mut h, at, &mut draws);
                step.iter().for_each(|&i| draws[i] = true);
                under |= shown;
            } else {
                begun.get_or_insert(at);
                (step, run.map(|run| (&run.layers, run.samples))).hash(&mut h);
                order.windows[at..to].iter().for_each(|w| (w.0.to_bits(), w.1.to_bits()).hash(&mut h));
            }
            at = to;
        }
        close(&mut begun, &mut h, at, &mut draws);
        drop(close);
        drop(kept);
        Walk { pass: self, stretches, open: None, draws }
    }
}

impl Renderer {
    /// `s` at `frame` with what a drag of the layers `changed` leaves as it is
    /// taken from the step before, or kept for the next; `region`: that part of it
    /// alone. `since`: the layers before any of them changed; none where they are
    /// yet to, and in whatever way.
    /// `tag` stands for whatever else the pictures hang on (footage arrived, files
    /// read again). None where that cannot be: draw it whole.
    ///
    /// The frame is the whole one but for the rounding: a stretch over what
    /// changed is laid as one picture (the last bit of a value).
    #[allow(clippy::too_many_arguments)]
    pub fn render_kept(&mut self, s: &Scene, changed: &[usize], since: Option<&[Arc<Layer>]>, frame: f64, (width, height): (u32, u32), region: Option<[u32; 4]>, tag: u64, records: &Records) -> Option<Pixmap> {
        if !self.stays() || changed.is_empty() || crate::isolates(s) || changed.iter().any(|&i| i >= s.layers.len()) {
            return None;
        }
        let mut changed = changed.to_vec();
        changed.sort_unstable();
        changed.dedup();
        let asked = Asked { frame, size: (width.max(1), height.max(1)), region, tag, blurs: self.motion_blur, samples: self.blur_cap };
        let reshapes = |i: usize| match since {
            Some(since) => since.get(i).is_some_and(|was| reads::reshapes(&s.layers[i], was)),
            None => reads::throws(&s.layers[i]),
        };
        let reshaped: Vec<usize> = changed.iter().copied().filter(|&i| reshapes(i)).collect();
        let epoch = {
            // (The one that leaves the most as it is.)
            let held = records.kept.lock().unwrap_or_else(PoisonError::into_inner);
            held.iter().filter(|e| e.stands(s, &changed, &reshaped, asked)).min_by_key(|e| e.reshaped.len()).cloned()
        };
        let epoch = epoch.unwrap_or_else(|| {
            let expanded = instances::expand(s);
            let touched = reads::touched(&expanded, &changed, &reshaped, self.packs());
            let touched = expanded.layers.iter().zip(touched).filter(|(_, touched)| *touched).map(|(l, _)| l.id.clone()).collect();
            let epoch = Arc::new(Epoch { asked, scene: s.clone(), changed, reshaped, touched, acts: Mutex::default(), looks: Default::default() });
            let mut held = records.kept.lock().unwrap_or_else(PoisonError::into_inner);
            held.push_front(epoch.clone());
            held.truncate(DRAGS);
            epoch
        });
        let lost = wavy_gpu::lost();
        self.kept = Some(Pass { epoch: epoch.clone(), name: 0 });
        self.found_lately = Some(epoch.looks.clone());
        let picture = match region {
            Some(part) => self.render_region(s, frame, width, height, part),
            None => self.render(s, frame, width, height),
        };
        (self.kept, self.found_lately) = (None, None);
        // (Not counted on where the card could not make a picture it was asked for.)
        if wavy_gpu::lost() != lost {
            epoch.acts.lock().unwrap_or_else(PoisonError::into_inner).clear();
        }
        Some(picture)
    }

    /// Before the layer at `at` of the order is drawn: a stretch that ends there
    /// kept, and one that begins there taken as it is kept -- to where.
    pub(crate) fn walk_to(&mut self, walk: &mut Walk, at: usize, canvas: &mut Pixmap, laid: &mut Option<[u32; 4]>, laid_known: &mut bool) -> Option<usize> {
        if walk.open.as_ref().is_some_and(|open| open.to <= at) {
            self.end_stretch(walk, canvas, laid, laid_known);
        }
        while walk.stretches.front().is_some_and(|next| next.to <= at) {
            walk.stretches.pop_front();
        }
        if walk.open.is_some() || walk.stretches.front().is_none_or(|next| next.from != at) {
            return None;
        }
        let Stretch { to, name, acts, .. } = walk.stretches.pop_front()?;
        self.flush_sheets(canvas);
        self.stage_canvas(canvas, laid, laid_known);
        let stage = self.stage.as_mut()?;
        if let Some(acts) = acts {
            stage.extend(acts.iter().cloned());
            return Some(to);
        }
        walk.open = Some(Open { name, to, before: stage.len(), realised: self.realised, lacked: std::mem::take(&mut self.lacked) });
        None
    }

    /// What the stretch being drawn came to, kept.
    pub(crate) fn end_stretch(&mut self, walk: &mut Walk, canvas: &mut Pixmap, laid: &mut Option<[u32; 4]>, laid_known: &mut bool) {
        let Some(open) = walk.open.take() else { return };
        self.flush_sheets(canvas);
        self.stage_canvas(canvas, laid, laid_known);
        let fell = std::mem::replace(&mut self.lacked, open.lacked);
        self.lacked |= fell;
        let size = (canvas.width(), canvas.height());
        // (What lay beneath it worked into it, it is not to be told apart; nor is
        // it all there in a frame given up.)
        if fell || self.stopped() || (open.before > 0 && self.realised != open.realised) {
            return;
        }
        let Some(stage) = self.stage.as_mut().filter(|stage| stage.len() >= open.before) else { return };
        let own = stage.split_off(open.before);
        let own = if open.before == 0 { vec![own] } else { laid_over(own) };
        let own: Vec<Act> = own.into_iter().flat_map(|acts| made_one(acts, size)).collect();
        stage.extend(own.iter().cloned());
        // (At once: the step begun after this one may be under way already.)
        let mut acts = walk.pass.epoch.acts.lock().unwrap_or_else(PoisonError::into_inner);
        if acts.len() >= STRETCHES {
            acts.clear();
        }
        acts.insert(open.name, Arc::new(own));
    }
}

/// Acts in their order, those next to one another that are only laid over what
/// is there together: they are one picture laid over it.
fn laid_over(acts: Vec<Act>) -> Vec<Vec<Act>> {
    let mut parts: Vec<Vec<Act>> = Vec::new();
    for act in acts {
        match parts.last_mut().filter(|part| act.mode == blend::NORMAL && part[0].mode == blend::NORMAL) {
            Some(part) => part.push(act),
            None => parts.push(vec![act]),
        }
    }
    parts
}

/// Acts as one picture that is there, put onto what lies beneath as they were,
/// where that spares anything: those only laid over it together, one that is
/// blended by itself.
fn made_one(acts: Vec<Act>, size: (u32, u32)) -> Vec<Act> {
    let things = |act: &Act| act.moments.iter().map(Vec::len).sum::<usize>() + act.cut.as_ref().map_or(0, |_| 8);
    let mode = match acts.as_slice() {
        [act] => act.mode,
        _ => blend::NORMAL,
    };
    if acts.iter().map(things).sum::<usize>() < 2 || (mode != blend::NORMAL && acts[0].samples > 1 && !staged::of_the_mean(mode)) {
        return acts;
    }
    let mut alone: Vec<Act> = if mode == blend::NORMAL { acts.clone() } else { vec![Act { mode: blend::NORMAL, ..acts[0].clone() }] };
    match staged::hold(&mut alone, size) {
        Some(picture) => vec![Act::one(places::Place::whole(picture), mode)],
        None => acts,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use wavy_core::project::{slot, Color, Expression};

    struct There;
    impl There {
        fn new() -> Option<There> {
            wavy_gpu::card()?;
            staged::THERE.with(|t| t.set(true));
            Some(There)
        }
    }
    impl Drop for There {
        fn drop(&mut self) {
            staged::THERE.with(|t| t.set(false));
        }
    }

    const SIZE: (u32, u32) = (320, 180);

    fn shape(name: &str, kind: &str, x: f64, y: f64, side: f64, colour: Color) -> Layer {
        let mut l = Layer::new();
        l.name = name.into();
        l.kind = "shape".into();
        l.shape_kind = kind.into();
        l.duration = 30.0;
        l.color = colour;
        l.p[slot::POSITION_X].base = x;
        l.p[slot::POSITION_Y].base = y;
        l.p[slot::SHAPE_WIDTH].base = side;
        l.p[slot::SHAPE_HEIGHT].base = side;
        l
    }

    /// Top first: an Effect Layer that blurs, a square in soft light, a screened
    /// circle, one that burns on its way, a square cut by a matte, a group of a square over a circle, a circle that follows the square,
    /// one that runs through the shutter, and a ground.
    fn stack() -> Scene {
        let mut s = Scene { width: 320, height: 180, fps: 30, frames: 30, motion_blur: true, ..Scene::default() };
        let mut over = Layer::new();
        (over.name, over.kind, over.duration, over.blur) = ("over".into(), "effect".into(), 30.0, 1.5);
        let mut glow = shape("glow", "circle", 100.0, 80.0, 70.0, Color::rgba8(250, 200, 40, 200));
        (glow.glow, glow.blend_mode) = (8.0, "screen".into());
        let mut matted = shape("matted", "rect", 210.0, 90.0, 110.0, Color::rgba8(40, 220, 120, 255));
        let matte = shape("matte", "circle", 215.0, 95.0, 100.0, Color::rgba8(255, 255, 255, 255));
        matted.track_matte_id = matte.id.clone();
        let mut group = Layer::new();
        (group.name, group.kind, group.duration) = ("group".into(), "group".into(), 30.0);
        group.p[slot::OPACITY].base = 0.8;
        let mut square = shape("square", "rect", 150.0, 90.0, 60.0, Color::rgba8(220, 50, 60, 230));
        let mut disc = shape("disc", "circle", 170.0, 60.0, 60.0, Color::rgba8(120, 90, 230, 255));
        square.group_id = group.id.clone();
        disc.group_id = group.id.clone();
        let mut follows = shape("follows", "circle", 60.0, 120.0, 40.0, Color::rgba8(30, 190, 230, 255));
        follows.p[slot::POSITION_X].expression = Expression::read(&"thisComp.layer(\"glow\").transform.position[0] - 40".encode_utf16().collect::<Vec<u16>>());
        let mut runs = shape("runs", "circle", 0.0, 150.0, 40.0, Color::rgba8(240, 240, 240, 255));
        runs.motion_blur = true;
        runs.p[slot::POSITION_X].keys.edit(|list| {
            wavy_core::keys::set(list, 0.0, 20.0);
            wavy_core::keys::set(list, 20.0, 620.0);
        });
        let back = shape("back", "rect", 160.0, 90.0, 300.0, Color::rgba8(40, 40, 46, 255));
        // Two that are blended with what lies beneath, one of them on the move.
        let mut soft = shape("soft", "rect", 120.0, 120.0, 90.0, Color::rgba8(250, 240, 90, 255));
        soft.blend_mode = "softLight".into();
        let mut burns = shape("burns", "circle", 40.0, 60.0, 60.0, Color::rgba8(200, 90, 60, 220));
        (burns.motion_blur, burns.blend_mode) = (true, "colorBurn".into());
        burns.p[slot::POSITION_Y].keys.edit(|list| {
            wavy_core::keys::set(list, 0.0, 20.0);
            wavy_core::keys::set(list, 20.0, 420.0);
        });
        s.layers = [over, soft, glow, burns, matted, matte, group, square, disc, follows, runs, back].into_iter().map(Arc::new).collect();
        s
    }

    fn moved(s: &Scene, name: &str, by: f64) -> Scene {
        let mut next = s.clone();
        let l = next.layers.iter_mut().find(|l| l.name == name).expect("a layer");
        let l = Arc::make_mut(l);
        for at in [slot::POSITION_X, slot::POSITION_Y] {
            l.p[at].base += by;
            l.p[at].keys.edit(|list| list.keys_mut().iter_mut().for_each(|k| k.value += by));
        }
        l.p[slot::OPACITY].base = 1.0 - by / 400.0;
        next
    }

    fn apart(a: &Pixmap, b: &Pixmap) -> u8 {
        a.data().iter().zip(b.data()).map(|(a, b)| a.abs_diff(*b)).max().unwrap_or(0)
    }

    fn differing(s: &Scene, since: &Scene) -> Vec<usize> {
        (0..s.layers.len()).filter(|&i| !Arc::ptr_eq(&s.layers[i], &since.layers[i])).collect()
    }

    #[test]
    fn each_step_over_what_is_kept_is_the_whole_frame() {
        let Some(_there) = There::new() else { return };
        let start = stack();
        for name in ["over", "soft", "glow", "burns", "matted", "matte", "group", "square", "disc", "follows", "runs", "back"] {
            let (records, mut r) = (Records::default(), Renderer::new());
            let mut shown = Vec::new();
            for by in [10.0, 40.0, 90.0] {
                let next = moved(&start, name, by);
                let step = r.render_kept(&next, &differing(&next, &start), Some(&start.layers), 4.0, SIZE, None, 1, &records).expect("a step");
                let whole = Renderer::new().render(&next, 4.0, SIZE.0, SIZE.1);
                // (A bit rounded otherwise beneath one that burns is a few of its
                // own, at its edge.)
                let far = step.data().iter().zip(whole.data()).filter(|(a, b)| a.abs_diff(**b) > 1).count();
                assert!(apart(&step, &whole) <= 3 && far <= 24, "{name} by {by}: {} apart, {far} values", apart(&step, &whole));
                shown.push(whole);
            }
            assert!(name == "over" || shown.windows(2).all(|two| apart(&two[0], &two[1]) > 3), "{name} is seen to move");
        }
    }

    /// The layer changed as a slider would: where it stands, or all its effects'
    /// settings; None where it has none of that.
    fn dragged(s: &Scene, i: usize, looks: bool, by: f64) -> Option<Scene> {
        use wavy_core::project::Json;
        let mut next = s.clone();
        let l = Arc::make_mut(&mut next.layers[i]);
        if !looks {
            l.p[slot::POSITION_X].base += by;
            l.p[slot::POSITION_X].keys.edit(|list| list.keys_mut().iter_mut().for_each(|k| k.value += by));
            return Some(next);
        }
        let mut any = false;
        let turn = |v: &Json| match v {
            Json::Double(v) => Some(Json::Double(v * (1.0 + by / 200.0) + by / 200.0)),
            Json::Integer(v) if *v > 8 => Some(Json::Integer(v + (by / 10.0) as i64)),
            _ => None,
        };
        let names: Vec<String> = l.surface_effects.members().iter().map(|m| m.key.to_str().into_owned()).collect();
        for name in names {
            let Some(Json::Object(o)) = l.surface_effects.get(&name) else { continue };
            let mut own = o.clone();
            for m in o.members() {
                if let Some(v) = turn(&m.value) {
                    own.insert(&m.key.to_str(), v);
                    any = true;
                }
            }
            l.surface_effects.insert(&name, Json::Object(own));
        }
        for c in &mut l.extra_curves {
            c.base += by / 50.0;
            c.keys.edit(|list| list.keys_mut().iter_mut().for_each(|k| k.value += by / 50.0));
            any = true;
        }
        any.then_some(next)
    }

    /// Every layer that shows at the frames $WAVY_KEPT_FRAMES of the project
    /// $WAVY_KEPT_FILM dragged a little, its place and its looks: each step over
    /// what is kept against the whole frame, and what the two take.
    #[test]
    #[ignore]
    fn dragging_a_film_gives_the_whole_frame() {
        let film = std::env::var("WAVY_KEPT_FILM").expect("a project");
        let s = wavy_core::project::read_project(&std::fs::read(film).unwrap()).expect("a project");
        let effects = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../target/release/effects");
        let packs = Arc::new(crate::packs::Packs::load(&effects));
        let _there = There::new().expect("a card");
        crate::card::set_enabled(true);
        let only = std::env::var("WAVY_KEPT_LAYERS").ok();
        let every: usize = std::env::var("WAVY_KEPT_EVERY").ok().and_then(|n| n.parse().ok()).unwrap_or(1);
        let quick = std::env::var_os("WAVY_KEPT_QUICK").is_some();
        let (mut worst, mut steps) = (0, 0);
        for frame in std::env::var("WAVY_KEPT_FRAMES").expect("frames").split(',').map(|f| f.parse::<f64>().unwrap()) {
            let size = (840, 473);
            let (mut whole, mut step) = (Renderer::new(), Renderer::new());
            for r in [&mut whole, &mut step] {
                r.set_packs(packs.clone());
            }
            whole.render(&s, frame, size.0, size.1);
            let first = whole.render(&s, frame, size.0, size.1);
            // (As the window's own renderer, what was drawn before at hand.)
            step.set_interactive(quick);
            step.render(&s, frame, size.0, size.1);
            for i in (0..s.layers.len()).step_by(every) {
                let l = &s.layers[i];
                if !l.visible || frame < l.start || frame >= l.start + l.duration || only.as_ref().is_some_and(|names| !names.split('|').any(|n| l.name == n)) {
                    continue;
                }
                for looks in [false, true] {
                    let records = Records::default();
                    let mut line = String::new();
                    for by in [6.0, 17.0, 30.0] {
                        let Some(next) = dragged(&s, i, looks, by) else { break };
                        let ids = vec![l.id.clone()];
                        // (Drawn as a drag is, its pictures at the sizes kept.)
                        for r in [&mut step, &mut whole] {
                            r.set_dragged(if looks { Vec::new() } else { ids.clone() });
                            r.set_changing(if looks { ids.clone() } else { Vec::new() });
                        }
                        step.set_quick(quick);
                        let began = std::time::Instant::now();
                        let made = step.render_kept(&next, &[i], Some(&s.layers), frame, size, None, 1, &records).expect("a step");
                        let took = began.elapsed().as_secs_f64() * 1000.0;
                        let began = std::time::Instant::now();
                        let real = whole.render(&next, frame, size.0, size.1);
                        let all = began.elapsed().as_secs_f64() * 1000.0;
                        let far = apart(&made, &real);
                        let over = made.data().iter().zip(real.data()).filter(|(a, b)| a.abs_diff(**b) > 2).count();
                        let moved = first.data().iter().zip(real.data()).filter(|(a, b)| a != b).count();
                        line += &format!("  {far:3} ({over:6} of {moved:7}) {took:6.1}/{all:6.1} ms");
                        (worst, steps) = (worst.max(far), steps + 1);
                    }
                    if !line.is_empty() {
                        println!("{frame:5} #{i:<3} {:24} {} {line}", l.name.to_str(), if looks { "looks" } else { "place" });
                    }
                }
            }
        }
        println!("{steps} steps, {worst} apart at the most");
    }
}
