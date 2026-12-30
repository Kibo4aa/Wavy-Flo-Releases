//! One picture of a layer for all the moments of a shutter that can share it.
//!
//! What moves is laid at up to forty-eight moments of the shutter, the same picture each
//! time, where the layer is then. How fine that picture is went by how large
//! the layer lies at the moment, by quarters of an octave, and what of it is made by what
//! the frame shows of it then. So one that comes near fast was made three times over within
//! one frame, ten million pixels each time, that differ in nothing: a little finer, or a
//! little more of an edge that lies out of sight. And each of the three went through the
//! layer's effects and under the lens's blur by itself.
//!
//! How it lies at all the moments is therefore looked at first. Moments that come one after
//! another share a picture as long as it is less than twice as large at one of them as at
//! another: as fine as the one asks that it lies largest at, and of all that shows at any of
//! them -- where that is less than one for each would come to.

use std::collections::hash_map::DefaultHasher;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::sync::{Arc, Mutex, PoisonError};

use wavy_core::project::transform::Transform;

use crate::raster::Rect;

/// How many quarters of an octave finer than a moment asks for its picture may be. With the
/// one it is rounded up by, no picture is read further apart than every other pixel.
const FINER: i32 = 3;
/// A picture of a part is cut at so many pixels: what two moments ask for by themselves is
/// one picture where that comes to the same.
const CUT: f64 = 128.0;

/// The picture a moment asks for by itself.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Own {
    /// Its pixels to a unit of the layer; by quarters of an octave (`steps`), or just what
    /// the layer lies at.
    pub scale: f64,
    pub steps: bool,
    /// What of the layer the frame shows.
    pub part: Rect,
}

/// The picture some moments share.
#[derive(Debug)]
pub(crate) struct Shared {
    pub scale: f64,
    steps: bool,
    pub part: Rect,
    /// How the layer lies at them.
    lies: Vec<Transform>,
    /// What of the picture shows at any of them, by what it is asked of (`shows`).
    shown: Mutex<Vec<(u64, Option<[f64; 4]>)>>,
}

/// How a layer lies at each moment of a shutter, one after another: its own space to the
/// frame's pixels.
#[derive(Debug, Default)]
pub(crate) struct Over {
    lies: Vec<Transform>,
    /// The pictures they share, by what they are of: found by the first moment that is
    /// drawn, for the lanes that draw them to have the same.
    shared: Mutex<HashMap<u64, Arc<[Arc<Shared>]>>>,
}

/// Told apart by these.
pub(crate) fn key(numbers: &[f64]) -> u64 {
    let mut h = DefaultHasher::new();
    numbers.iter().for_each(|v| v.to_bits().hash(&mut h));
    h.finish()
}

/// How many times larger `FINER` quarters of an octave are, with room for what rounding does.
fn finer() -> f64 {
    2f64.powf(f64::from(FINER) / 4.0) * (1.0 + 1e-9)
}

impl Over {
    pub fn new(lies: Vec<Transform>) -> Over {
        Over { lies, shared: Mutex::default() }
    }

    /// The picture that a moment asking for `own` shares with others, of what is told apart
    /// by `of`. `at` tells what a moment asks for by how the layer lies then (None: nothing of
    /// it shows), `pixels` how many a picture as fine as this of that part has, `most` how
    /// many it may have. None where it is for that moment alone.
    pub fn shared(&self, of: u64, own: &Own, most: f64, pixels: impl Fn(f64, &Rect) -> f64, at: impl Fn(&Transform) -> Option<Own>) -> Option<Arc<Shared>> {
        #[cfg(test)]
        if tests::APART.get() {
            return None;
        }
        let all = self.shared.lock().unwrap_or_else(PoisonError::into_inner).entry(of).or_insert_with(|| gathered(&self.lies, most, pixels, at)).clone();
        all.iter().find(|one| one.serves(own)).cloned()
    }
}

/// Those that share a picture, in turn; no one that is alone.
fn gathered(lies: &[Transform], most: f64, pixels: impl Fn(f64, &Rect) -> f64, at: impl Fn(&Transform) -> Option<Own>) -> Arc<[Arc<Shared>]> {
    struct Few {
        /// As fine as the finest of them asks, and the least fine.
        fine: Own,
        least: f64,
        /// What pictures for each by itself would have in all, and what the last is of.
        apart: f64,
        last: [f64; 5],
        lies: Vec<Transform>,
    }
    let cut = |own: &Own| {
        let Rect { x, y, .. } = own.part;
        [own.scale, (x * own.scale / CUT).floor(), (y * own.scale / CUT).floor(), (own.part.right() * own.scale / CUT).ceil(), (own.part.bottom() * own.scale / CUT).ceil()]
    };
    let mut all: Vec<Few> = Vec::new();
    for t in lies {
        let Some(own) = at(t) else { continue };
        let (is, has) = (cut(&own), pixels(own.scale, &own.part));
        if let Some(some) = all.last_mut().filter(|some| some.fine.steps == own.steps) {
            let (scale, least) = (some.fine.scale.max(own.scale), some.least.min(own.scale));
            let part = some.fine.part.united(&own.part);
            let (together, apart) = (pixels(scale, &part), some.apart + if some.last == is { 0.0 } else { has });
            let near = if own.steps { scale <= least * finer() } else { scale == least };
            if near && together <= apart && (together <= most || some.last == is) {
                (some.fine.scale, some.fine.part, some.least, some.apart, some.last) = (scale, part, least, apart, is);
                some.lies.push(t.clone());
                continue;
            }
        }
        all.push(Few { fine: own, least: own.scale, apart: has, last: is, lies: vec![t.clone()] });
    }
    all.into_iter().filter(|some| some.lies.len() > 1).map(|some| Arc::new(Shared { scale: some.fine.scale, steps: some.fine.steps, part: some.fine.part, lies: some.lies, shown: Mutex::default() })).collect()
}

impl Shared {
    /// Whether it is a picture for a moment that asks for `own`: no less fine, and of all
    /// that shows then.
    fn serves(&self, own: &Own) -> bool {
        let fine = if self.steps { own.scale <= self.scale * (1.0 + 1e-9) && self.scale <= own.scale * finer() } else { own.scale == self.scale };
        let (all, part, room) = (&self.part, &own.part, 1e-3 / self.scale);
        let holds = all.x <= part.x + room && all.y <= part.y + room && all.right() >= part.right() - room && all.bottom() >= part.bottom() - room;
        self.steps == own.steps && fine && holds
    }

    /// What of the picture told apart by `of` shows at any of the moments, `at` telling what
    /// does at one: left, top, right and bottom.
    pub fn shows(&self, of: u64, at: impl Fn(&Transform) -> Option<[f64; 4]>) -> Option<[f64; 4]> {
        let mut shown = self.shown.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some((_, all)) = shown.iter().find(|(was, _)| *was == of) {
            return *all;
        }
        let all = self.lies.iter().filter_map(at).reduce(|a, b| [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])]);
        shown.push((of, all));
        all
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use tiny_skia::Pixmap;
    use wavy_core::project::frame::Frames;
    use wavy_core::project::{slot, Layer, Scene};

    use super::*;
    use crate::follow_tests::{packs, set, shape, wear};
    use crate::packs::Packs;
    use crate::Renderer;

    thread_local! {
        /// A picture for each moment by itself: to hold the two against one another.
        pub(super) static APART: Cell<bool> = const { Cell::new(false) };
    }

    fn quarters(k: i32) -> f64 {
        2f64.powf(f64::from(k) / 4.0)
    }

    /// What moments that ask for these share: how fine, how many of them, and of what.
    fn shared(asks: &[Option<Own>], most: f64) -> Vec<(f64, usize, Rect)> {
        let lies: Vec<Transform> = (0..asks.len()).map(|k| Transform::from_translate(k as f64, 0.0)).collect();
        let all = gathered(&lies, most, |scale, part| part.w * part.h * scale * scale, |t| asks[t.dx() as usize]);
        all.iter().map(|one| (one.scale, one.lies.len(), one.part)).collect()
    }

    fn asks(scale: f64, x: f64) -> Option<Own> {
        Some(Own { scale, steps: true, part: Rect::new(x, 0.0, 1000.0, 1000.0) })
    }

    #[test]
    fn moments_share_what_costs_no_more_than_one_for_each() {
        const ALL: f64 = f64::INFINITY;
        let whole = Rect::new(0.0, 0.0, 1000.0, 1000.0);
        // As fine as the finest of them asks, up to three quarters of an octave apart.
        assert_eq!(shared(&[asks(quarters(0), 0.0), asks(quarters(1), 0.0), None, asks(quarters(3), 0.0)], ALL), [(quarters(3), 3, whole)]);
        assert_eq!(shared(&[asks(quarters(0), 0.0), asks(quarters(4), 0.0)], ALL), []);
        assert_eq!(shared(&[asks(quarters(5), 0.0), asks(quarters(3), 0.0), asks(quarters(1), 0.0), asks(quarters(0), 0.0)], ALL), [(quarters(5), 2, whole), (quarters(1), 2, whole)]);
        // Of all that any of them shows, where that is less than each for itself.
        assert_eq!(shared(&[asks(1.0, 0.0), asks(1.0, 700.0), asks(1.0, 1400.0)], ALL), [(1.0, 3, Rect::new(0.0, 0.0, 2400.0, 1000.0))]);
        assert_eq!(shared(&[asks(1.0, 0.0), asks(1.0, 1500.0)], ALL), []);
        // No larger than a picture may be, but for one that they had in common anyway.
        assert_eq!(shared(&[asks(1.0, 0.0), asks(1.0, 700.0)], 1.5e6), []);
        assert_eq!(shared(&[asks(1.0, 0.0), asks(1.0, 0.0)], 0.5e6), [(1.0, 2, whole)]);
        // As the layer lies, and not by steps: the very same or none.
        let just = |scale: f64| Some(Own { scale, steps: false, part: whole });
        assert_eq!(shared(&[just(1.0), just(1.0), just(1.1)], ALL), [(1.0, 2, whole)]);
        assert_eq!(shared(&[just(1.0), asks(1.0, 0.0)], ALL), []);
    }

    #[test]
    fn a_shared_picture_serves_what_it_holds() {
        let one = Shared { scale: quarters(3), steps: true, part: Rect::new(0.0, 0.0, 1000.0, 1000.0), lies: Vec::new(), shown: Mutex::default() };
        let own = |quarter: i32, x: f64, steps: bool| Own { scale: quarters(quarter), steps, part: Rect::new(x, 0.0, 500.0, 500.0) };
        assert!((0..4).all(|k| one.serves(&own(k, 300.0, true))));
        for not in [own(4, 300.0, true), own(-1, 300.0, true), own(2, 600.0, true), own(2, -1.0, true), own(3, 300.0, false)] {
            assert!(!one.serves(&not), "{not:?}");
        }
    }

    #[test]
    fn what_shows_is_looked_for_once() {
        let lies = (0..3).map(|k| Transform::from_translate(f64::from(k) * 10.0, 0.0)).collect();
        let one = Shared { scale: 1.0, steps: true, part: Rect::NULL, lies, shown: Mutex::default() };
        let asked = Cell::new(0);
        for _ in 0..2 {
            let shows = one.shows(1, |t| {
                asked.set(asked.get() + 1);
                (t.dx() > 5.0).then(|| [t.dx(), 2.0, t.dx() + 5.0, 4.0])
            });
            assert_eq!((shows, asked.get()), (Some([10.0, 2.0, 25.0, 4.0]), 3));
        }
        assert_eq!(one.shows(2, |_| None), None);
    }

    const WIDE: u32 = 480;
    const HIGH: u32 = 270;

    fn moves(l: &mut Layer, at: usize, from: f64, to: f64) {
        l.p[at].keys.edit(|keys| {
            wavy_core::keys::set(keys, 0.0, from);
            wavy_core::keys::set(keys, 10.0, to);
        });
    }

    /// Large ones that grow, come near under a lens, pass by and turn about, fast.
    fn scenes() -> Vec<(&'static str, Scene)> {
        let large = |kind: &str| {
            let mut l = shape("large", kind, (240.0, 135.0), 900.0, [240, 180, 90, 220]);
            (l.motion_blur, l.glow) = (true, 24.0);
            wear(&mut l, "Halftone");
            set(&mut l, "Halftone", "size", 40.0);
            l
        };
        let camera = |blur: f64| {
            let mut l = shape("camera", "rect", (240.0, 135.0), 1.0, [0; 4]);
            (l.kind, l.three_d, l.dof_enabled) = ("camera".into(), true, blur > 0.0);
            (l.p[slot::POSITION_Z].base, l.p[slot::CAMERA_ZOOM].base) = (-600.0, 600.0);
            (l.dof_focus_distance, l.dof_f_stop, l.dof_blur_level) = (3000.0, 1.4, blur);
            l
        };
        let mut grows = large("circle");
        moves(&mut grows, slot::SCALE_X, 0.3, 3.0);
        moves(&mut grows, slot::SCALE_Y, 0.3, 3.0);
        let mut comes = large("circle");
        comes.three_d = true;
        moves(&mut comes, slot::POSITION_Z, 1500.0, -480.0);
        let mut passes = large("rect");
        passes.p[slot::SHAPE_WIDTH].base = 4000.0;
        moves(&mut passes, slot::POSITION_X, -1800.0, 1800.0);
        let mut turns = large("rect");
        turns.three_d = true;
        moves(&mut turns, slot::ROTATION_Y, 0.0, 170.0);
        let ground = || shape("ground", "rect", (240.0, 135.0), 600.0, [30, 50, 90, 255]);
        let scene = |layers: Vec<Layer>| Scene { width: WIDE as i32, height: HIGH as i32, fps: 30, frames: 90, motion_blur: true, layers: layers.into_iter().chain([ground()]).map(Arc::new).collect(), ..Scene::default() };
        vec![
            ("grows", scene(vec![grows])),
            ("comes near", scene(vec![camera(0.0), comes.clone()])),
            ("comes near under a lens", scene(vec![camera(60.0), comes])),
            ("passes", scene(vec![passes])),
            ("turns", scene(vec![camera(0.0), turns])),
        ]
    }

    /// The frame drawn by a renderer of its own, and how many pictures of layers it made.
    fn drawn(packs: &Arc<Packs>, s: &Scene, frame: f64, lanes: bool, apart: bool) -> (Pixmap, u64) {
        let mut r = Renderer::new();
        r.set_packs(packs.clone());
        r.set_sample_lanes(lanes);
        if lanes {
            r.lanes_from = 0.0;
        }
        APART.set(apart);
        let picture = r.render(s, frame, WIDE, HIGH);
        APART.set(false);
        (picture, r.picture_counts().1)
    }

    /// What the frame should be: each moment drawn three times as large, and the mean of that.
    fn sure(packs: &Arc<Packs>, s: &Scene, frame: f64) -> Vec<f64> {
        let mut r = Renderer::new();
        r.set_packs(packs.clone());
        let li = s.layers.iter().position(|l| l.id == "large").unwrap();
        let moments = r.moments_of(s, &Frames::new(s), li, frame, WIDE, HIGH);
        r.set_motion_blur(false);
        let mut sums = vec![0.0; (WIDE * HIGH * 4) as usize];
        for k in 0..moments {
            let large = r.render(s, s.shutter_moment(frame, k, moments), WIDE * 3, HIGH * 3);
            for (at, px) in large.data().chunks_exact(4).enumerate() {
                let (x, y) = (at % (WIDE as usize * 3) / 3, at / (WIDE as usize * 3) / 3);
                sums[(y * WIDE as usize + x) * 4..][..4].iter_mut().zip(px).for_each(|(sum, v)| *sum += f64::from(*v));
            }
        }
        sums.iter().map(|sum| sum / (9 * moments) as f64).collect()
    }

    /// Fewer pictures are made, and the frame is what it is with one for each moment, or a
    /// little nearer to what it should be; by lanes it is the same to the bit.
    #[test]
    fn the_frame_is_as_with_one_for_each() {
        let Some(packs) = packs() else { return };
        let mut fewer = 0;
        for (what, s) in scenes() {
            for frame in [3.0, 8.0] {
                let ((one, made), (own, each)) = (drawn(&packs, &s, frame, false, false), drawn(&packs, &s, frame, false, true));
                assert!(drawn(&packs, &s, frame, true, false).0.data() == one.data(), "{what} at {frame}: another by lanes");
                if made == each {
                    assert!(one.data() == own.data(), "{what} at {frame}: another, and as many pictures made");
                    continue;
                }
                assert!(made < each, "{what} at {frame}: {made} pictures made, {each} with one for each");
                fewer += each - made;
                let far = one.data().iter().zip(own.data()).map(|(a, b)| a.abs_diff(*b)).max();
                let sure = sure(&packs, &s, frame);
                let off = |p: &Pixmap| p.data().iter().zip(&sure).map(|(&v, sure)| (f64::from(v) - sure).abs()).sum::<f64>() / sure.len() as f64;
                assert!(far < Some(7) && off(&one) < off(&own) * 1.01, "{what} at {frame}: {far:?} apart, {:.3} from what it should be, {:.3} with one for each", off(&one), off(&own));
            }
        }
        assert!(fewer >= 5, "{fewer} fewer were made");
    }
}
