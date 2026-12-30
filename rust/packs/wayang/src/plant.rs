// ---- Plant -----------------------------------------------------------------------------
// The shadow of a plant, standing on its foot: eight kinds of them, from a fern to a tuft
// of grass. It grows from nothing -- the stem climbs, each leaf unfolds as the tip passes
// it, the flower opens last -- and it sways, the wind running up the stem and each leaf
// with a flutter of its own.
use super::*;
use cover::{look_room, Look, LOOK_VALUES};
use outline::{blade, feather, radians, round, stem, Outline, Shape, Stand};

const PL_KIND: usize = 0;
const PL_FOOT: usize = 1;
const PL_SIZE: usize = 3;
const PL_TURN: usize = 4;
const PL_MIRROR: usize = 5;
const PL_GROWN: usize = 6;
const PL_LEAVES: usize = 7;
const PL_LEAF: usize = 8;
const PL_LEAN: usize = 9;
const PL_SEED: usize = 10;
const PL_SWAY: usize = 11;
const PL_SPEED: usize = 12;
const PL_PHASE: usize = 13;
const PL_LOOK: usize = 14;

/// How much of a plant's growing passes between the tip going by a leaf and that leaf
/// being whole.
const UNFOLDING: f64 = 0.24;

struct Plant<'a> {
    stand: &'a Stand,
    shape: &'a mut Shape,
    /// How far the tip has come: 1 at the top, and on past it while the last unfolds.
    grown: f64,
    leaves: f64,
    leaf: f64,
    lean: f64,
    seed: u32,
    sway: f64,
    /// Where the wind is in its coming and going, in turns.
    wind: f64,
}

/// A stem from its foot to its tip.
struct Spine {
    points: Vec<[f64; 2]>,
}
impl Spine {
    /// The place at `t` of its length, and the way it goes there.
    fn at(&self, t: f64) -> (f64, f64, f64) {
        let parts = self.points.len() - 1;
        let k = clamp(t, 0.0, 1.0) * parts as f64;
        let i = min(k as usize, parts - 1);
        let u = k - i as f64;
        let (a, b) = (self.points[i], self.points[i + 1]);
        let way = |i: usize| {
            let (a, b) = (self.points[i], self.points[i + 1]);
            (b[1] - a[1]).atan2(b[0] - a[0])
        };
        // (Between the middles of the pieces, so that a leaf turns smoothly as it passes.)
        let angle = if u < 0.5 {
            if i == 0 { way(0) } else { way(i - 1) + (way(i) - way(i - 1)) * (u + 0.5) }
        } else if i + 1 == parts {
            way(i)
        } else {
            way(i) + (way(i + 1) - way(i)) * (u - 0.5)
        };
        (a[0] + (b[0] - a[0]) * u, a[1] + (b[1] - a[1]) * u, angle)
    }
}

impl Plant<'_> {
    fn chance(&self, which: i32, kind: i32, least: f64, most: f64) -> f64 {
        least + (most - least) * hashed(which, kind, self.seed)
    }
    /// What the wind turns the stem by at `t` of its length.
    fn blown(&self, t: f64, own: f64) -> f64 {
        if self.sway == 0.0 {
            return 0.0;
        }
        let turns = |x: f64| (2.0 * PI * x).sin();
        self.sway * t.powf(1.25) * (turns(self.wind + own - 0.18 * t) + 0.42 * turns(1.73 * self.wind + 1.31 * own + 0.2 - 0.33 * t)) / 1.25
    }
    /// A stem `long`, leaning over to one side the more the higher.
    fn spine(&self, long: f64, lean: f64, bow: f64, own: f64) -> Spine {
        self.rolled(long, lean, bow, own, 1.0)
    }
    /// The same, rolled up from `from` of its length on, as a young fern is.
    fn rolled(&self, long: f64, lean: f64, bow: f64, own: f64, from: f64) -> Spine {
        let lean = lean * self.lean;
        let place = |t: f64| [lean * long * t.powf(bow), long * t * (1.0 - 0.10 * lean.abs() * t)];
        let parts = if from < 1.0 { 160 } else { 40 };
        let mut points = vec![[0.0; 2]; parts + 1];
        for k in 0..parts {
            let (t, next) = (k as f64 / parts as f64, (k + 1) as f64 / parts as f64);
            let (a, b) = (place(t), place(next));
            let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
            let middle = 0.5 * (t + next);
            // Tighter and tighter towards the tip.
            let past = max(0.0, middle - from);
            let roll = 9.0 * past + 30.0 * past * past / (2.0 * max(1.0 - from, 0.05));
            let (s, c) = (-self.blown(middle, own) - if lean < 0.0 { -roll } else { roll }).sin_cos();
            points[k + 1] = [points[k][0] + dx * c - dy * s, points[k][1] + dx * s + dy * c];
        }
        Spine { points }
    }
    fn put(&mut self, outline: &Outline) {
        self.shape.add(outline, self.stand, |u, v| [u, v]);
    }
    /// The stem as far as it has grown, `from` thick at the foot and `to` at the tip.
    fn stalk(&mut self, spine: &Spine, from: f64, to: f64) {
        let far = min(self.grown, 1.0);
        if far <= 0.0 {
            return;
        }
        let thick = 0.35 + 0.65 * min(self.grown, 1.0);
        let points: Vec<[f64; 2]> = (0..=14).map(|k| { let p = spine.at(far * f64::from(k) / 14.0); [p.0, p.1] }).collect();
        self.put(&stem(&points, from * thick, to * thick));
    }
    /// How far a leaf at `t` of the stem has unfolded.
    fn unfolded(&self, t: f64) -> f64 {
        f64::from(smooth01(((self.grown - t) / UNFOLDING) as f32))
    }
    /// A leaf at `t` of the stem, `aside` from the way that goes, once it is whole.
    #[allow(clippy::too_many_arguments)]
    fn leaf(&mut self, spine: &Spine, t: f64, aside: f64, long: f64, wide: f64, tip: f64, bend: f64, which: i32) {
        let open = self.unfolded(t);
        if open <= 0.0 {
            return;
        }
        let (x, y, way) = spine.at(t);
        let flutter = 0.55 * self.blown(0.35 + 0.65 * t, 0.23 + 0.12 * hashed(which, 91, self.seed));
        let size = self.leaf * open;
        self.put(&feather(x, y, way + aside * (0.25 + 0.75 * open) - flutter, long * size, wide * size * (0.55 + 0.45 * open), tip, bend));
    }
    fn count(&self, natural: i32) -> i32 {
        max(1, trunc_f64_i32((f64::from(natural) * self.leaves).round()))
    }

    fn fern(&mut self) {
        // A young frond comes up rolled, and unrolls.
        let open = min(self.grown, 1.0);
        let young = 0.42 + 0.58 * open;
        let spine = self.rolled(young, 0.25, 1.8, 0.0, open);
        // Straight as far as it is unrolled, then the coil, which swells as it leaves the
        // stem and is thin again where it ends: one line of them both.
        const STRAIGHT: usize = 20;
        const COILED: usize = 60;
        let coiled = if open < 0.995 { COILED } else { 0 };
        let count = STRAIGHT + coiled;
        let along = |k: f64| {
            let past = k - STRAIGHT as f64;
            if past <= 0.0 { open * k / STRAIGHT as f64 } else { open + (1.0 - open) * past / COILED as f64 }
        };
        let points: Vec<[f64; 2]> = (0..=count).map(|k| { let p = spine.at(along(k as f64)); [p.0, p.1] }).collect();
        let swells = 0.022 * (1.0 - open).sqrt();
        self.put(&blade(&points, |t| {
            let t = along(t * count as f64);
            let stem = (0.35 + 0.65 * open) * (0.020 - (0.015 - 0.013 * (1.0 - open)) * min(t / max(open, 0.05), 1.0));
            let into = f64::from(smooth01(((t - open + 0.04) / 0.16) as f32));
            let left = 1.0 - 0.62 * max(0.0, t - open) / max(1.0 - open, 0.05);
            (stem + swells * into) * left
        }));
        let n = self.count(20);
        for i in 0..n {
            let t = 0.16 + 0.83 * (f64::from(i) + 0.5) / f64::from(n);
            let e = if t > 0.18 { (PI * min(1.0, (1.0 - t) * 1.22 + 0.02).powf(0.75)).sin() } else { 0.4 };
            for side in [1, -1] {
                let s = f64::from(side);
                let aside = s * (1.12 - 0.35 * t) + self.chance(i, 3 + side, -0.03, 0.03);
                self.leaf(&spine, t, aside, 0.30 * max(0.10, e) * young, 0.036 * (0.6 + 0.5 * e) * young, 0.25, s * -0.12, 2 * i + side);
            }
        }
    }
    fn palm(&mut self) {
        let spine = self.spine(1.0, 0.30, 1.8, 0.0);
        self.stalk(&spine, 0.020, 0.006);
        let n = self.count(17);
        for i in 0..n {
            let t = 0.24 + 0.76 * (f64::from(i) + 0.3) / f64::from(n);
            let e = 0.55 + 0.45 * (PI * min(1.0, t - 0.10)).sin();
            for side in [1, -1] {
                let s = f64::from(side);
                let aside = s * (0.92 - 0.55 * t) + self.chance(i, 3 + side, -0.04, 0.04);
                self.leaf(&spine, t, aside, 0.46 * e, 0.036, 0.10, s * -0.22, 2 * i + side);
            }
        }
    }
    /// How far the flower at the stem's end has opened, and how big it is.
    fn bloom(&self) -> (f64, f64) {
        let open = f64::from(smooth01(((self.grown - 0.92) / (UNFOLDING + 0.08)) as f32));
        (open, (0.18 + 0.82 * open) * f64::from(smooth01((self.grown / 0.35) as f32)))
    }
    fn tip(&self, spine: &Spine) -> (f64, f64, f64) {
        spine.at(min(self.grown, 1.0))
    }
    fn tulip(&mut self) {
        let spine = self.spine(0.80, 0.12, 1.8, 0.0);
        self.stalk(&spine, 0.022, 0.016);
        let (x, y, way) = self.tip(&spine);
        let (open, size) = self.bloom();
        for (aside, long) in [(-0.30, 1.0), (0.30, 1.0), (0.0, 1.06)] {
            self.put(&feather(x, y - 0.01, way + aside * (0.35 + 0.65 * open), 0.27 * long * size, 0.1755 * size * (0.7 + 0.3 * open), 0.30, 0.0));
        }
        for (s, t, long) in [(1.0, 0.10, 0.60), (-1.0, 0.16, 0.50)] {
            self.leaf(&spine, t, s * -0.42, long, 0.085, 0.10, s * 0.20, t as i32);
        }
    }
    fn wild_rose(&mut self) {
        let spine = self.spine(0.82, -0.16, 1.8, 0.0);
        self.stalk(&spine, 0.018, 0.012);
        let (x, y, way) = self.tip(&spine);
        let (open, size) = self.bloom();
        let n = max(3, self.count(7));
        for i in 0..n {
            // A bud's petals all point the way the stem does.
            let round = f64::from(i) / f64::from(n);
            let aside = 2.0 * PI * (round - if round > 0.5 { 1.0 } else { 0.0 });
            self.put(&feather(x, y, way + aside * (0.12 + 0.88 * open), 0.17 * size, 0.1462 * size, 0.95, 0.0));
        }
        for (i, (s, t, long)) in [(1.0, 0.28, 0.26), (-1.0, 0.42, 0.24), (1.0, 0.56, 0.20)].into_iter().enumerate() {
            self.leaf(&spine, t, -s * 0.85, long, 0.10, 0.15, s * 0.15, i as i32);
        }
    }
    fn allium(&mut self) {
        let spine = self.spine(0.83, 0.06, 1.8, 0.0);
        self.stalk(&spine, 0.015, 0.011);
        let (x, y, way) = self.tip(&spine);
        let (open, size) = self.bloom();
        let n = max(8, self.count(34));
        for i in 0..n {
            let round_ = f64::from(i) / f64::from(n) - 0.5;
            let at = way + 2.0 * PI * round_ * (0.35 + 0.65 * open);
            let long = 0.17 * size * self.chance(i, 5, 0.80, 1.06);
            self.put(&feather(x, y, at, long, 0.020 * size, 0.3, 0.0));
            self.put(&round(x + at.cos() * long, y + at.sin() * long, 0.017 * size, 0.017 * size));
        }
        self.put(&round(x, y, 0.058 * size, 0.058 * size));
    }
    fn round_leaves(&mut self) {
        let spine = self.spine(1.0, 0.22, 1.8, 0.0);
        self.stalk(&spine, 0.016, 0.005);
        let n = max(2, self.count(7));
        for i in 0..n {
            let t = 0.20 + 0.74 * f64::from(i) / f64::from(n - 1);
            let e = 1.0 - 0.50 * t;
            for side in [1, -1] {
                let s = f64::from(side);
                self.leaf(&spine, t, s * (1.05 - 0.3 * t), 0.15 * (0.7 + 0.6 * e), 0.12 * e, 0.9, 0.0, 2 * i + side);
            }
        }
        self.leaf(&spine, 0.99, 0.0, 0.12, 0.06, 0.6, 0.0, 77);
    }
    fn grass(&mut self) {
        let n = max(1, self.count(9));
        for i in 0..n {
            let t = if n > 1 { f64::from(i) / f64::from(n - 1) * 2.0 - 1.0 } else { 0.0 };
            let long = self.chance(i, 1, 0.62, 1.0) * (1.0 - 0.25 * t.abs()) * self.leaf;
            let spine = self.spine(long, t * 0.55 + self.chance(i, 2, -0.08, 0.08), 2.0, 0.17 * t);
            let far = min(self.grown * self.chance(i, 4, 0.9, 1.25), 1.0);
            if far <= 0.0 {
                continue;
            }
            // Narrow at the foot, widest a third of the way up.
            let points: Vec<[f64; 2]> = (0..12).map(|k| { let p = spine.at(far * f64::from(k) / 11.0); [p.0 + t * 0.035, p.1] }).collect();
            let wide = 0.036 * (0.5 + 0.5 * far);
            self.put(&outline::blade(&points, |t| wide * (0.42 + 1.9 * t * (1.0 - t)) * (1.0 - t).powf(0.55)));
        }
    }
    fn monstera(&mut self) {
        let spine = self.spine(0.34, 0.10, 1.8, 0.0);
        self.stalk(&spine, 0.022, 0.016);
        let (x, y, way) = self.tip(&spine);
        let open = f64::from(smooth01(((self.grown - 0.45) / 0.75) as f32));
        if open <= 0.0 {
            return;
        }
        // One leaf, which unrolls: its rib lengthens and its fingers spread from it.
        let long = 0.62 * open;
        let along = |k: f64| [x + way.cos() * long * k, y + way.sin() * long * k];
        let rib: Vec<[f64; 2]> = (0..10).map(|k| along(f64::from(k) / 9.0)).collect();
        self.put(&stem(&rib, 0.10 * open, 0.02 * open));
        const FINGERS: [f64; 6] = [1.0, 1.12, 1.08, 0.94, 0.74, 0.50];
        for (i, e) in FINGERS.into_iter().enumerate() {
            let k = i as f64 / 5.0;
            let t = -0.02 + 0.84 * k;
            let p = along(max(0.0, t));
            for side in [1.0, -1.0] {
                let flutter = 0.35 * self.blown(0.6 + 0.4 * k, 0.1 * k + 0.05 * side);
                let aside = side * (2.05 - 1.35 * k.powf(0.8)) * (0.35 + 0.65 * open) - flutter;
                self.put(&feather(p[0], p[1], way + aside, 0.40 * e * open * self.leaf, 0.150 * (1.0 - 0.25 * t) * open * self.leaf, 0.60, side * -0.10));
            }
        }
        let p = along(0.70);
        self.put(&feather(p[0], p[1], way, 0.30 * open * self.leaf, 0.20 * open * self.leaf, 0.3, 0.0));
    }
}

fn hashed(a: i32, b: i32, seed: u32) -> f64 {
    let scramble = |mut h: u32| {
        h ^= h >> 16;
        h = h.wrapping_mul(0x7feb352d);
        h ^= h >> 15;
        h = h.wrapping_mul(0x846ca68b);
        h ^ (h >> 16)
    };
    let h = scramble((a as u32).wrapping_mul(0x9E3779B1) ^ scramble((b as u32).wrapping_mul(0x85EBCA6B) ^ scramble(seed.wrapping_add(0x165667B1))));
    f64::from(h >> 8) / 16777216.0
}

/// The plant on a picture whose box is `area`, the wind as it is at `wind`.
fn drawn(v: &[f32], area: &Rect, scale: f64, wind: f64) -> Shape {
    let mut shape = Shape::default();
    draw(v, area, scale, wind, &mut shape);
    shape
}
fn draw(v: &[f32], area: &Rect, scale: f64, wind: f64, shape: &mut Shape) {
    let at = |i: usize, fallback: f32, least: f64, most: f64| clamp(f64::from(value(v, i, fallback)), least, most);
    let stand = Stand {
        x: area.x + f64::from(value(v, PL_FOOT, 50.0)) / 100.0 * area.w,
        y: area.y + f64::from(value(v, PL_FOOT + 1, 100.0)) / 100.0 * area.h,
        size: at(PL_SIZE, 400.0, 0.0, 20000.0) * scale,
        turn: radians(f64::from(value(v, PL_TURN, 0.0))),
        mirrored: value(v, PL_MIRROR, 0.0) > 0.5,
    };
    let grown = at(PL_GROWN, 100.0, 0.0, 100.0) / 100.0 * (1.0 + UNFOLDING);
    if grown <= 0.0 {
        return;
    }
    let mut plant = Plant {
        stand: &stand,
        shape,
        grown,
        leaves: at(PL_LEAVES, 100.0, 0.0, 300.0) / 100.0,
        leaf: at(PL_LEAF, 100.0, 0.0, 300.0) / 100.0,
        lean: at(PL_LEAN, 100.0, -400.0, 400.0) / 100.0,
        seed: max(0, whole(v, PL_SEED, 1)) as u32,
        sway: radians(at(PL_SWAY, 0.0, 0.0, 90.0)),
        wind,
    };
    match clamp(whole(v, PL_KIND, 0), 0, 7) {
        0 => plant.fern(),
        1 => plant.palm(),
        2 => plant.tulip(),
        3 => plant.wild_rose(),
        4 => plant.allium(),
        5 => plant.round_leaves(),
        6 => plant.grass(),
        _ => plant.monstera(),
    }
}

pub(crate) unsafe extern "C" fn plant_inert(v: *const f32, n: i32) -> i32 {
    i32::from(Look::nothing(values(v, n), PL_LOOK))
}
pub(crate) unsafe extern "C" fn plant_varies(v: *const f32, n: i32) -> i32 {
    let v = values(v, n);
    i32::from(value(v, PL_SWAY, 0.0) > 0.0 && value(v, PL_SPEED, 0.35) > 0.0)
}
pub(crate) unsafe extern "C" fn plant_reach(v: *const f32, n: i32, _: f64, context: *const Context) -> f64 {
    let v = values(v, n);
    let Some(c) = Context::read(context).filter(|c| c.box_width > 0.0 && c.box_height > 0.0) else { return 0.0 };
    let area = Rect { x: c.box_x, y: c.box_y, w: c.box_width, h: c.box_height };
    // Wherever the wind may have it.
    let moments = if value(v, PL_SWAY, 0.0) > 0.0 { 12 } else { 1 };
    let far = (0..moments).fold(0.0, |far, k| past(&drawn(v, &area, 1.0, 1.7 * f64::from(k) / f64::from(moments)), &area, far));
    let more = if moments > 1 { 0.02 * f64::from(value(v, PL_SIZE, 400.0)) } else { 0.0 };
    reach_with(far + more, look_room(v, PL_LOOK))
}
pub(crate) unsafe extern "C" fn plant_controls(v: *const f32, n: i32, parameter: i32) -> u32 {
    let v = values(v, n);
    let kind = clamp(whole(v, PL_KIND, 0), 0, 7);
    let id = named(&PLANT_PARAMETERS.0, parameter);
    let off = match id.to_bytes() {
        b"leaves" => matches!(kind, 2 | 7),
        b"seed" => matches!(kind, 2 | 3 | 5 | 7) && value(v, PL_SWAY, 0.0) <= 0.0,
        b"swaySpeed" | b"swayPhase" => value(v, PL_SWAY, 0.0) <= 0.0,
        _ => false,
    };
    if off { WFX_CONTROL_DIMMED } else { 0 }
}
/// How far its swaying is, in whole turns.
fn wind_at(v: &[f32], seconds: f64) -> f64 {
    clamp(f64::from(value(v, PL_SPEED, 0.35)), 0.0, 30.0) * seconds + f64::from(value(v, PL_PHASE, 0.0)) / 100.0
}
pub(crate) unsafe extern "C" fn plant_process(pixels: *mut c_void, width: i32, height: i32, stride: i32, v: *const f32, n: i32, context: *const Context) -> i32 {
    let Some((v, context)) = begin(v, n, context) else { return 1 };
    if width <= 0 || height <= 0 {
        return 0;
    }
    let area = box_of(&context, width, height);
    let scale = scale_of(&context);
    let shape = drawn(v, &area, scale, wind_at(v, context.seconds));
    Look::of(v, PL_LOOK, &area, scale).paint(Pixels::new(pixels, stride), (width, height), &shape, None, &context);
    0
}

pub(crate) unsafe extern "C" fn plant_lies(v: *const f32, n: i32, context: *const Context, out: *mut f64) -> i32 {
    let Some((v, context)) = begin(v, n, context) else { return LIES_ANYWHERE };
    let (area, scale) = (box_of(&context, 0, 0), scale_of(&context));
    lies_in(Look::of(v, PL_LOOK, &area, scale).lies(&drawn(v, &area, scale, wind_at(v, context.seconds))), out)
}

pub(crate) unsafe extern "C" fn plant_draws(v: *const f32, n: i32, context: *const Context, drawing: *mut Drawing) -> i32 {
    let Some(((v, context), drawing)) = begin(v, n, context).zip(drawing.as_mut()) else { return 0 };
    let (area, scale) = (box_of(&context, 0, 0), scale_of(&context));
    let Some(mut shape) = Shape::telling(drawing, false) else { return 0 };
    if !Look::of(v, PL_LOOK, &area, scale).told(drawing) {
        return 0;
    }
    draw(v, &area, scale, wind_at(v, context.seconds), &mut shape);
    1
}

pub(crate) unsafe extern "C" fn plant_ready(v: *const f32, n: i32, context: *const Context) -> *mut c_void {
    let Some((v, context)) = begin(v, n, context) else { return std::ptr::null_mut() };
    let area = box_of(&context, 0, 0);
    let scale = scale_of(&context);
    cover::Ready::held(drawn(v, &area, scale, wind_at(v, context.seconds)), None, Look::of(v, PL_LOOK, &area, scale))
}

const _: () = assert!(PL_LOOK + LOOK_VALUES == 32);
pub(crate) static PLANT_PARAMETERS: Shared<[Parameter; 29]> = Shared([
    choice(c"kind", c"Plant", c"Fern\nPalm\nTulip\nWild Rose\nAllium\nRound Leaves\nGrass\nMonstera", 8, 0),
    point(c"foot", c"Foot", 50.0, 100.0, None),
    number(c"size", c"Size", 0.0, 20000.0, 400.0, 1.0, Some(c" px"), None),
    angle(c"turn", c"Turn", 0.0, None),
    toggle(c"mirror", c"Mirrored", false, None),
    group(c"Growth", false),
    number(c"grown", c"Grown", 0.0, 100.0, 100.0, 0.5, Some(c" %"), None),
    number(c"leaves", c"Leaves", 0.0, 300.0, 100.0, 1.0, Some(c" %"), None),
    number(c"leaf", c"Leaf Size", 0.0, 300.0, 100.0, 1.0, Some(c" %"), None),
    number(c"lean", c"Lean", -400.0, 400.0, 100.0, 1.0, Some(c" %"), None),
    number(c"seed", c"Seed", 0.0, 10000.0, 1.0, 1.0, None, None),
    group_end(),
    group(c"Wind", false),
    number(c"sway", c"Sway", 0.0, 90.0, 0.0, 0.5, Some(c"°"), None),
    number(c"swaySpeed", c"Sway Speed", 0.0, 30.0, 0.35, 0.05, Some(c" /s"), None),
    number(c"swayPhase", c"Sway Offset", -100000.0, 100000.0, 0.0, 1.0, Some(c" %"), None),
    group_end(),
    LOOK[0],
    LOOK[1],
    LOOK[2],
    LOOK[3],
    LOOK[4],
    LOOK[5],
    LOOK[6],
    LOOK[7],
    LOOK[8],
    LOOK[9],
    LOOK[10],
    LOOK[11],
]);
pub(crate) static PLANT_HELP: Shared<[*const c_char; 29]> = Shared([
    c"Which plant throws the shadow".as_ptr(),
    c"Where it stands: what it grows from and sways about".as_ptr(),
    c"How tall it is once grown, in layer pixels".as_ptr(),
    c"Turns it about its foot, as the sun going round it does".as_ptr(),
    c"Makes it lean the other way".as_ptr(),
    std::ptr::null(),
    c"How far it has grown: the stem climbs, each leaf unfolds as the tip passes it, and the flower opens last".as_ptr(),
    c"How many leaves, petals or blades it has, of what it has by nature".as_ptr(),
    c"How big the leaves are".as_ptr(),
    c"How far it leans, of what it does by nature; below 0 to the other side".as_ptr(),
    c"Another one of the same kind".as_ptr(),
    std::ptr::null(),
    std::ptr::null(),
    c"How far the wind turns its tip; the leaves flutter with it".as_ptr(),
    c"How many times a second it sways".as_ptr(),
    c"Where in its swaying it is at the start: give plants side by side different ones".as_ptr(),
    std::ptr::null(),
    LOOK_HELP[0],
    LOOK_HELP[1],
    LOOK_HELP[2],
    LOOK_HELP[3],
    LOOK_HELP[4],
    LOOK_HELP[5],
    LOOK_HELP[6],
    LOOK_HELP[7],
    LOOK_HELP[8],
    LOOK_HELP[9],
    LOOK_HELP[10],
    LOOK_HELP[11],
]);
