//! Where a layer stands along its motion path (engine.cpp's
//! `layerLocalPosition`, `positionOnSegment` and the path's points,
//! `pairedPositionFrames` / `positionPathFrames`), worked out from Position
//! X's and Y's keys where they are -- in the core (keys.rs) -- term for term as
//! the C++ did, so every layer lands where it did, bit for bit
//! (`--precision-self-test` holds it to the C++ kept in
//! src/rust_reference_motion_path.inl).
//!
//! What stays with the C++: a layer whose dimensions are separated, or whose
//! Position has an expression, takes each dimension's own value, and those are
//! asked of the property as ever.

use crate::keyframes::Point;
use crate::keys::{self, msvc_sort, segment_points, Key, KIND_HOLD, KIND_LINEAR};

extern "C" {
    // The C runtime's, as std::hypot calls it in the C++.
    #[cfg_attr(not(windows), link_name = "hypot")]
    fn _hypot(x: f64, y: f64) -> f64;
}

fn hypot(x: f64, y: f64) -> f64 {
    // SAFETY: the C runtime's hypot takes any two doubles.
    unsafe { _hypot(x, y) }
}

fn lerp(a: Point, b: Point, t: f64) -> Point {
    Point { x: a.x + (b.x - a.x) * t, y: a.y + (b.y - a.y) * t }
}

fn on_curve(c: &[Point; 4], t: f64) -> Point {
    lerp(lerp(lerp(c[0], c[1], t), lerp(c[1], c[2], t), t), lerp(lerp(c[1], c[2], t), lerp(c[2], c[3], t), t), t)
}

/// Where X and Y are both keyed (to a thousandth of a frame) and neither key
/// only times the move (Key::timing), in order (`pairedPositionFrames`).
pub fn paired_frames(kx: &[Key], ky: &[Key]) -> Vec<f64> {
    let mut paired = Vec::new();
    for x in kx {
        for y in ky {
            if (x.frame - y.frame).abs() < 1e-3 {
                if !x.timing && !y.timing {
                    paired.push(x.frame);
                }
                break;
            }
        }
    }
    msvc_sort(&mut paired, &|a: &f64, b: &f64| a < b);
    paired
}

/// The frames the path has its points at (`positionPathFrames`): where both
/// are keyed, or, without two such, every key's.
pub fn path_frames(kx: &[Key], ky: &[Key]) -> Vec<f64> {
    let frames = paired_frames(kx, ky);
    if frames.len() >= 2 {
        return frames;
    }
    let mut frames: Vec<f64> = kx.iter().chain(ky.iter()).map(|k| k.frame).collect();
    msvc_sort(&mut frames, &|a: &f64, b: &f64| a < b);
    let mut unique: Vec<f64> = Vec::with_capacity(frames.len());
    for f in frames {
        if unique.last().map_or(true, |&last| (f - last).abs() > 1e-3) {
            unique.push(f);
        }
    }
    unique
}

fn eases_linear(k: &Key) -> bool {
    k.ease.kind == KIND_LINEAR
}

/// The position at `t` on the stretch of the path from the keys at `ax` to
/// `bx` (X) and `ay`/`by` (Y; `ay_val`/`by_val` their values, or Y's own
/// where it has no key there): `positionOnSegment`.
#[allow(clippy::too_many_arguments)]
fn on_segment(t: f64, ax: &Key, bx: &Key, ay: Option<&Key>, by: Option<&Key>, ay_val: f64, by_val: f64, given: Option<f64>) -> Point {
    let dt = bx.frame - ax.frame;
    let dv_x = bx.value - ax.value;
    let dv_y = by_val - ay_val;
    let has_norm_x = ax.custom && ax.absolute && (ax.has_norm_curve || ax.curve[1].abs() > 1e-5 || ax.curve[3].abs() > 1e-5);
    let has_norm_y = ay.is_some_and(|k| k.custom && k.absolute && (k.has_norm_curve || k.curve[1].abs() > 1e-5 || k.curve[3].abs() > 1e-5));
    let mut use_y = false;
    if has_norm_y && !has_norm_x {
        use_y = true;
    } else if has_norm_x && !has_norm_y {
        use_y = false;
    } else if ay.is_some_and(|k| k.custom || !eases_linear(k)) {
        if !ax.custom && eases_linear(ax) {
            use_y = true;
        } else if dv_y.abs() > dv_x.abs() && dv_y.abs() > 1e-4 {
            use_y = true;
        }
    } else if dv_x.abs() <= 1e-4 && dv_y.abs() > 1e-4 && ay.is_some() {
        use_y = true;
    }

    // use_y holds only where `ay` is there (every branch that sets it asks).
    let k_ref: &Key = if use_y { ay.unwrap_or(ax) } else { ax };
    let dummy_b: Key = if use_y { *by.unwrap_or(bx) } else { *bx };
    let ref_val_a = if use_y { ay_val } else { ax.value };
    let ref_val_b = if use_y { by_val } else { bx.value };
    let dv = ref_val_b - ref_val_a;

    let progress = if let Some(given) = given {
        given
    } else if k_ref.ease.kind == KIND_HOLD {
        0.0
    } else if k_ref.custom && k_ref.absolute {
        let c = segment_points(k_ref, &dummy_b);
        let (mut lo, mut hi) = (0.0f64, 1.0f64);
        for _ in 0..40 {
            let mid = (lo + hi) * 0.5;
            if on_curve(&c, mid).x < t {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        let mid = (lo + hi) * 0.5;
        if dv.abs() > 1e-6 && (k_ref.curve[1].abs() > 1e-6 || k_ref.curve[3].abs() > 1e-6) {
            (on_curve(&c, mid).y - ref_val_a) / dv
        } else if k_ref.has_norm_curve {
            let (u, om) = (mid, 1.0 - mid);
            3.0 * om * om * u * k_ref.norm_curve[0] + 3.0 * om * u * u * (1.0 + k_ref.norm_curve[1]) + u * u * u
        } else if dv.abs() > 1e-6 {
            (on_curve(&c, mid).y - ref_val_a) / dv
        } else {
            let chord = hypot(dv_x, dv_y);
            if chord > 1e-6 && (k_ref.curve[1].abs() > 1e-6 || k_ref.curve[3].abs() > 1e-6) {
                (on_curve(&c, mid).y - ref_val_a) / chord
            } else {
                keys::eased((t - ax.frame) / dt, k_ref)
            }
        }
    } else {
        keys::eased((t - ax.frame) / dt, k_ref)
    };

    let has_spatial = ax.has_spatial || bx.has_spatial || ay.is_some_and(|k| k.has_spatial) || by.is_some_and(|k| k.has_spatial);
    let p0 = Point { x: ax.value, y: ay_val };
    let p3 = Point { x: bx.value, y: by_val };
    let span = Point { x: p3.x - p0.x, y: p3.y - p0.y };
    if has_spatial {
        let s_out = if ax.has_spatial {
            Point { x: ax.spatial_out[0], y: ax.spatial_out[1] }
        } else if let Some(k) = ay.filter(|k| k.has_spatial) {
            Point { x: k.spatial_out[0], y: k.spatial_out[1] }
        } else {
            Point { x: span.x / 3.0, y: span.y / 3.0 }
        };
        let s_in = if bx.has_spatial {
            Point { x: bx.spatial_in[0], y: bx.spatial_in[1] }
        } else if let Some(k) = by.filter(|k| k.has_spatial) {
            Point { x: k.spatial_in[0], y: k.spatial_in[1] }
        } else {
            Point { x: -span.x / 3.0, y: -span.y / 3.0 }
        };
        let p1 = Point { x: p0.x + s_out.x, y: p0.y + s_out.y };
        let p2 = Point { x: p3.x + s_in.x, y: p3.y + s_in.y };
        if progress < 0.0 {
            let mut v0 = Point { x: 3.0 * (p1.x - p0.x), y: 3.0 * (p1.y - p0.y) };
            if hypot(v0.x, v0.y) < 1e-4 {
                v0 = span;
            }
            Point { x: p0.x + v0.x * progress, y: p0.y + v0.y * progress }
        } else if progress > 1.0 {
            let mut v1 = Point { x: 3.0 * (p3.x - p2.x), y: 3.0 * (p3.y - p2.y) };
            if hypot(v1.x, v1.y) < 1e-4 {
                v1 = span;
            }
            Point { x: p3.x + v1.x * (progress - 1.0), y: p3.y + v1.y * (progress - 1.0) }
        } else {
            on_curve(&[p0, p1, p2, p3], progress)
        }
    } else {
        Point { x: p0.x + span.x * progress, y: p0.y + span.y * progress }
    }
}

/// The first key within a thousandth of a frame of `f`.
fn key_at(keys: &[Key], f: f64) -> Option<&Key> {
    keys.iter().find(|k| (k.frame - f).abs() < 1e-3)
}

/// Where the layer stands at `t` from Position X's and Y's keys and bases:
/// `layerLocalPosition` for a layer with its dimensions together and no
/// expression on them.
pub fn position(kx: &[Key], base_x: f64, ky: &[Key], base_y: f64, t: f64) -> (f64, f64) {
    let each = || (keys::value(kx, base_x, t), keys::value(ky, base_y, t));
    if kx.is_empty() || ky.is_empty() {
        return each();
    }
    let points = paired_frames(kx, ky);
    if points.len() >= 2 {
        if t <= points[0] || t >= points[points.len() - 1] {
            return each();
        }
        let mut i = 0;
        while i + 2 < points.len() && t > points[i + 1] {
            i += 1;
        }
        let (fa, fb) = (points[i], points[i + 1]);
        if let (Some(ax), Some(bx), Some(ay), Some(by)) = (key_at(kx, fa), key_at(kx, fb), key_at(ky, fa), key_at(ky, fb)) {
            if bx.frame - ax.frame > 1e-6 {
                let inside = |k: &Key| k.frame > fa + 1e-3 && k.frame < fb - 1e-3;
                // A timing key's partner on the other dimension times nothing of its own.
                let timing_at = |f: f64| kx.iter().chain(ky.iter()).any(|k| k.timing && (k.frame - f).abs() < 1e-3);
                let (mut apart, mut timed_x, mut timed_y) = (false, false, false);
                for (axis, keys) in [(0, kx), (1, ky)] {
                    for k in keys {
                        if !inside(k) {
                            continue;
                        }
                        if k.timing {
                            if axis == 1 {
                                timed_y = true;
                            } else {
                                timed_x = true;
                            }
                        } else if !timing_at(k.frame) {
                            apart = true;
                        }
                    }
                }
                if apart {
                    return each();
                }
                let mut given = None;
                if timed_x || timed_y {
                    let (span_x, span_y) = (bx.value - ax.value, by.value - ay.value);
                    let axis = if timed_x && (!timed_y || span_x.abs() >= span_y.abs()) { 0 } else { 1 };
                    let from = if axis == 1 { ay.value } else { ax.value };
                    let span = if axis == 1 { span_y } else { span_x };
                    if span.abs() < 1e-6 {
                        return each();
                    }
                    let at = if axis == 1 { keys::value(ky, base_y, t) } else { keys::value(kx, base_x, t) };
                    given = Some((at - from) / span);
                }
                let p = on_segment(t, ax, bx, Some(ay), Some(by), ay.value, by.value, given);
                return (p.x, p.y);
            }
        }
    }
    // Not two points keyed on both, and no path drawn with handles: X and Y
    // keyed apart, each with its own timing.
    if points.len() < 2 && !kx.iter().any(|k| k.has_spatial) && !ky.iter().any(|k| k.has_spatial) {
        return each();
    }
    let (first, last) = (&kx[0], &kx[kx.len() - 1]);
    if t <= first.frame {
        let y = if !ky.is_empty() { ky[0].value } else { keys::value(ky, base_y, t) };
        return (first.value, y);
    }
    if t >= last.frame {
        let y = if !ky.is_empty() { ky[ky.len() - 1].value } else { keys::value(ky, base_y, t) };
        return (last.value, y);
    }
    for i in 0..kx.len() - 1 {
        if t <= kx[i + 1].frame {
            let (ax, bx) = (&kx[i], &kx[i + 1]);
            let dt = bx.frame - ax.frame;
            if dt <= 1e-6 {
                return (bx.value, keys::value(ky, base_y, t));
            }
            let (mut ay, mut by) = (None, None);
            for k in ky {
                if (k.frame - ax.frame).abs() < 1e-3 {
                    ay = Some(k);
                }
                if (k.frame - bx.frame).abs() < 1e-3 {
                    by = Some(k);
                }
            }
            let ay_val = ay.map_or_else(|| keys::value(ky, base_y, ax.frame), |k| k.value);
            let by_val = by.map_or_else(|| keys::value(ky, base_y, bx.frame), |k| k.value);
            let p = on_segment(t, ax, bx, ay, by, ay_val, by_val, None);
            return (p.x, p.y);
        }
    }
    each()
}

// ---- Even Speed (Layer::evenSpeed) -----------------------------------------
// The layer goes along its path at one speed: each stretch between two points
// measured along its curve, the move eased in as the first key says and out as
// the last stretch's does, over the move as a whole. A stretch between two
// keys at one place is a wait, and keeps its time.

const EVEN_SAMPLES: usize = 64;
/// A stretch shorter than this, in pixels, is a wait.
const EVEN_STILL: f64 = 1e-3;

/// The keys at the two ends of a stretch, X and Y.
#[derive(Clone, Copy)]
struct Stretch<'a> {
    ax: &'a Key,
    bx: &'a Key,
    ay: &'a Key,
    by: &'a Key,
}

impl Stretch<'_> {
    /// The point `u` of the way along the stretch's curve (not its time).
    fn point(&self, u: f64) -> Point {
        on_segment(0.0, self.ax, self.bx, Some(self.ay), Some(self.by), self.ay.value, self.by.value, Some(u))
    }
}

fn stretch<'a>(kx: &'a [Key], ky: &'a [Key], fa: f64, fb: f64) -> Option<Stretch<'a>> {
    Some(Stretch { ax: key_at(kx, fa)?, bx: key_at(kx, fb)?, ay: key_at(ky, fa)?, by: key_at(ky, fb)? })
}

/// The path measured: how far along it each point is, and each stretch's own
/// length at each of its samples.
struct EvenPath {
    reach: Vec<f64>,
    along: Vec<[f64; EVEN_SAMPLES + 1]>,
}

impl EvenPath {
    fn still(&self, i: usize) -> bool {
        self.reach[i + 1] - self.reach[i] < EVEN_STILL
    }

    fn measure(kx: &[Key], ky: &[Key], points: &[f64]) -> Option<EvenPath> {
        if points.len() < 2 {
            return None;
        }
        let mut path = EvenPath { reach: vec![0.0; points.len()], along: vec![[0.0; EVEN_SAMPLES + 1]; points.len() - 1] };
        for i in 0..points.len() - 1 {
            let s = stretch(kx, ky, points[i], points[i + 1])?;
            let mut last = s.point(0.0);
            for n in 1..=EVEN_SAMPLES {
                let here = s.point(n as f64 / EVEN_SAMPLES as f64);
                path.along[i][n] = path.along[i][n - 1] + hypot(here.x - last.x, here.y - last.y);
                last = here;
            }
            path.reach[i + 1] = path.reach[i] + path.along[i][EVEN_SAMPLES];
        }
        (path.reach[points.len() - 1] >= EVEN_STILL).then_some(path)
    }

    /// The frames spent waiting -- in all, and before point `up_to`.
    fn waits(&self, points: &[f64], up_to: usize) -> (f64, f64) {
        let (mut all, mut before) = (0.0, 0.0);
        for j in 0..points.len() - 1 {
            if self.still(j) {
                all += points[j + 1] - points[j];
                if j < up_to {
                    before += points[j + 1] - points[j];
                }
            }
        }
        (all, before)
    }
}

/// A key's easing as the two inner points of a curve from (0, 0) to (1, 1),
/// kept inside that square: how its stretch (to `b`) leaves it and arrives.
fn even_ease_of(a: &Key, b: &Key) -> [f64; 4] {
    let mut c = [0.0, 0.0, 1.0, 1.0];
    if !a.custom {
        match a.ease.kind {
            keys::KIND_EASE_IN => c = [0.42, 0.0, 1.0, 1.0],
            keys::KIND_EASE_OUT => c = [0.0, 0.0, 0.58, 1.0],
            KIND_LINEAR | KIND_HOLD => {}
            _ => c = [0.42, 0.0, 0.58, 1.0],
        }
    } else {
        c = a.curve;
        if a.absolute {
            let dv = b.value - a.value;
            let value_curve = dv.abs() > 1e-6 && (c[1].abs() > 1e-6 || c[3].abs() > 1e-6);
            if !value_curve && a.has_norm_curve {
                c[1] = a.norm_curve[0];
                c[3] = 1.0 + a.norm_curve[1];
            } else if dv.abs() > 1e-6 {
                c[1] /= dv;
                c[3] = 1.0 + c[3] / dv;
            } else {
                c[1] = 0.0;
                c[3] = 1.0;
            }
        }
    }
    c.map(|v| v.clamp(0.0, 1.0))
}

/// A stretch's easing: X's, unless X goes straight on and Y does not.
fn stretch_ease(s: &Stretch) -> [f64; 4] {
    let plain = |k: &Key| !k.custom && (k.ease.kind == KIND_LINEAR || k.ease.kind == KIND_HOLD);
    if plain(s.ax) && !plain(s.ay) {
        even_ease_of(s.ay, s.by)
    } else {
        even_ease_of(s.ax, s.bx)
    }
}

/// How the whole move sets off and comes in: the first stretch that moves
/// leaves as its key eases, the last one arrives as its own does.
fn even_shape(kx: &[Key], ky: &[Key], points: &[f64], path: &EvenPath) -> [f64; 4] {
    let (mut first, mut last) = (0, points.len() - 2);
    while first < last && path.still(first) {
        first += 1;
    }
    while last > first && path.still(last) {
        last -= 1;
    }
    let (Some(leaving), Some(arriving)) = (stretch(kx, ky, points[first], points[first + 1]), stretch(kx, ky, points[last], points[last + 1])) else {
        return [0.0, 0.0, 1.0, 1.0];
    };
    let (leaves, arrives) = (stretch_ease(&leaving), stretch_ease(&arriving));
    [leaves[0], leaves[1], arrives[2], arrives[3]]
}

/// How far the eased move has come, 0 to 1, a time `w` of the way through it.
fn even_eased(w: f64, c: [f64; 4]) -> f64 {
    if w <= 0.0 {
        return 0.0;
    }
    if w >= 1.0 {
        return 1.0;
    }
    let cubic = |a: f64, b: f64, u: f64| 3.0 * (1.0 - u) * (1.0 - u) * u * a + 3.0 * (1.0 - u) * u * u * b + u * u * u;
    let (mut lo, mut hi) = (0.0f64, 1.0f64);
    for _ in 0..48 {
        let mid = (lo + hi) * 0.5;
        if cubic(c[0], c[2], mid) < w {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    cubic(c[1], c[3], (lo + hi) * 0.5)
}

/// The time, 0 to 1, by which the eased move has come `part` of the way.
fn even_uneased(part: f64, c: [f64; 4]) -> f64 {
    if part <= 0.0 {
        return 0.0;
    }
    if part >= 1.0 {
        return 1.0;
    }
    let (mut lo, mut hi) = (0.0f64, 1.0f64);
    for _ in 0..56 {
        let mid = (lo + hi) * 0.5;
        if even_eased(mid, c) < part {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    (lo + hi) * 0.5
}

/// Where an Even Speed layer is at `t`, strictly between the first point and
/// the last; nothing outside it, or when the path cannot be measured.
pub fn even_position(kx: &[Key], ky: &[Key], t: f64) -> Option<(f64, f64)> {
    let points = paired_frames(kx, ky);
    if points.len() < 2 || t <= points[0] || t >= points[points.len() - 1] {
        return None;
    }
    let path = EvenPath::measure(kx, ky, &points)?;
    let count = points.len() - 1;
    let mut i = 0;
    while i + 1 < count && t > points[i + 1] {
        i += 1;
    }
    let s = stretch(kx, ky, points[i], points[i + 1])?;
    if path.still(i) {
        let p = s.point(0.0);
        return Some((p.x, p.y));
    }
    let (waits, before) = path.waits(&points, i);
    // Time counted only while moving.
    let moving = points[count] - points[0] - waits;
    let (from, span) = (points[i] - points[0] - before, points[i + 1] - points[i]);
    if !(moving > 1e-9) || !(span > 1e-9) {
        return None;
    }
    let shape = even_shape(kx, ky, &points, &path);
    let (path_length, length) = (path.reach[count], path.reach[i + 1] - path.reach[i]);
    let starts = even_eased(from / moving, shape) * path_length;
    let ends = even_eased((from + span) / moving, shape) * path_length;
    let now = even_eased((from + t - points[i]) / moving, shape) * path_length;
    // With the keys moved to their frames this is the distance itself; before
    // they are, it is fitted to the stretch.
    let part = if ends - starts > 1e-9 { (now - starts) / (ends - starts) } else { (t - points[i]) / span };
    let into = part.clamp(0.0, 1.0) * length;
    let along = &path.along[i];
    let n = (along.partition_point(|&v| v <= into) as isize - 1).clamp(0, EVEN_SAMPLES as isize - 1) as usize;
    let gap = along[n + 1] - along[n];
    let u = (n as f64 + if gap > 1e-12 { ((into - along[n]) / gap).clamp(0.0, 1.0) } else { 0.0 }) / EVEN_SAMPLES as f64;
    let p = s.point(u);
    Some((p.x, p.y))
}

/// roveEvenSpeedKeys: the frames the points are at, and the frames the one
/// speed brings the layer to them; nothing when no key has to move.
pub fn roved_frames(kx: &[Key], ky: &[Key]) -> Option<(Vec<f64>, Vec<f64>)> {
    let points = paired_frames(kx, ky);
    if points.len() < 3 {
        return None;
    }
    let path = EvenPath::measure(kx, ky, &points)?;
    let count = points.len() - 1;
    let (waits, _) = path.waits(&points, 0);
    let moving = points[count] - points[0] - waits;
    if !(moving > 1e-9) {
        return None;
    }
    let shape = even_shape(kx, ky, &points, &path);
    let length = path.reach[count];
    let mut roved = points.clone();
    let (mut waited, mut moves) = (0.0, false);
    for i in 1..count {
        if path.still(i - 1) {
            waited += points[i] - points[i - 1];
        }
        roved[i] = points[0] + even_uneased(path.reach[i] / length, shape) * moving + waited;
        // Two points closer than a thousandth of a frame could not be told apart.
        if !(roved[i] > roved[i - 1] + 2e-3) {
            return None;
        }
        moves = moves || (roved[i] - points[i]).abs() > 1e-4;
    }
    (moves && roved[count - 1] < points[count] - 2e-3).then_some((points, roved))
}

/// Where a key at `f` goes when the points move from `points` to `roved`: a
/// point's own keys to its frame, a key between two points as far between.
pub fn roved(f: f64, points: &[f64], roved: &[f64]) -> f64 {
    let count = points.len() - 1;
    if f <= points[0] + 1e-3 || f >= points[count] - 1e-3 {
        return f;
    }
    let mut j = 0;
    while j + 1 < count && f > points[j + 1] + 1e-3 {
        j += 1;
    }
    if (f - points[j]).abs() < 1e-3 {
        return roved[j] + (f - points[j]);
    }
    if (f - points[j + 1]).abs() < 1e-3 {
        return roved[j + 1] + (f - points[j + 1]);
    }
    roved[j] + (f - points[j]) / (points[j + 1] - points[j]) * (roved[j + 1] - roved[j])
}

pub mod ffi {
    use super::*;
    use crate::keys::{slice, Block};

    /// `layerLocalPosition` from Position X's and Y's keys and bases, into `x`, `y`.
    #[no_mangle]
    pub unsafe extern "C" fn wavy_layer_position(kx: *const Block, base_x: f64, ky: *const Block, base_y: f64, t: f64, x: *mut f64, y: *mut f64) {
        let (px, py) = position(slice(kx), base_x, slice(ky), base_y, t);
        x.write(px);
        y.write(py);
    }

    /// `positionPathFrames` into `frames` (room for as many as X and Y have
    /// keys together); how many.
    #[no_mangle]
    pub unsafe extern "C" fn wavy_position_path_frames(kx: *const Block, ky: *const Block, frames: *mut f64) -> usize {
        let made = path_frames(slice(kx), slice(ky));
        std::ptr::copy_nonoverlapping(made.as_ptr(), frames, made.len());
        made.len()
    }
}
