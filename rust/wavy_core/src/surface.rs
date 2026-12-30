//! Surface Track (surface_track.cpp): a flat surface in footage -- a screen, a
//! sign, a page, a wall -- followed from picture to picture as a whole, its
//! turn, its size and its perspective with it, so that what is laid on it
//! stays on it.
//!
//! The surface is what lies inside an outline in the first picture. Each next
//! picture is matched against the one before, coarse to fine over smaller
//! copies: Gauss-Newton on the eight numbers of a perspective transform, with
//! a gain and an offset for the light, and the pixels that do not fit --
//! something passing in front -- counting for less. Then against the first
//! picture itself, so that the small errors of each step do not add up; when
//! the surface moves fast, the first picture smeared as the shutter smeared
//! this one, so a sharp start still matches a blurred frame.

use crate::project::transform::Transform;

const MOST_POINTS: f64 = 15000.0; // the surface's pixels one copy keeps, at most
const FEWEST_POINTS: usize = 48; // fewer and a copy is too small to go by
const SMALLEST_SIDE: usize = 40; // no copy is made smaller than this, about
const MOST_LEVELS: usize = 5;
const SOFTENINGS: usize = 2; // [1 2 1] passes over the full-size copy
const LOST: f64 = 0.4; // below this the surface is taken for lost
const SURE: f64 = 0.6; // below this a step is tried again some other way
const SMEAR_FROM: f64 = 3.0; // pixels gone in a frame before smear is looked for
const OPEN_POINTS: usize = 4000; // points the shutter is worked out from, at most

/// A picture in grey (0 to 255), row by row.
#[derive(Clone, Debug, Default)]
pub struct Grey {
    pub w: usize,
    pub h: usize,
    pub v: Vec<f32>,
}

impl Grey {
    /// greyOf for footage as it comes: blue, green, red, alpha.
    pub fn from_bgra(w: usize, h: usize, data: &[u8]) -> Grey {
        let mut v = vec![0.0f32; w * h];
        for (o, px) in v.iter_mut().zip(data.chunks_exact(4)) {
            *o = 0.299f32 * f32::from(px[2]) + 0.587f32 * f32::from(px[1]) + 0.114f32 * f32::from(px[0]);
        }
        Grey { w, h, v }
    }

    /// The same for a picture as red, green, blue, alpha.
    pub fn from_rgba(w: usize, h: usize, data: &[u8]) -> Grey {
        let mut v = vec![0.0f32; w * h];
        for (o, px) in v.iter_mut().zip(data.chunks_exact(4)) {
            *o = 0.299f32 * f32::from(px[0]) + 0.587f32 * f32::from(px[1]) + 0.114f32 * f32::from(px[2]);
        }
        Grey { w, h, v }
    }
}

/// A picture in grey and its slopes: one copy of a pyramid.
#[derive(Clone, Default)]
struct Level {
    w: usize,
    h: usize,
    v: Vec<f32>,
    gx: Vec<f32>,
    gy: Vec<f32>,
}
type Pyramid = Vec<Level>;

/// Half the size: [1 3 3 1] / 8 each way, so a pixel of the copy stands
/// between the two it comes from.
fn halved(inp: &Level) -> Level {
    const K: [f32; 4] = [0.125, 0.375, 0.375, 0.125];
    let (w, h) = ((inp.w / 2).max(1), (inp.h / 2).max(1));
    let mut across = vec![0.0f32; w * inp.h];
    for y in 0..inp.h {
        let row = &inp.v[y * inp.w..(y + 1) * inp.w];
        for x in 0..w {
            let mut sum = 0.0f32;
            for (i, k) in K.iter().enumerate() {
                let at = (2 * x as i64 - 1 + i as i64).clamp(0, inp.w as i64 - 1) as usize;
                sum += k * row[at];
            }
            across[y * w + x] = sum;
        }
    }
    let mut out = Level { w, h, v: vec![0.0f32; w * h], ..Default::default() };
    for y in 0..h {
        for (i, k) in K.iter().enumerate() {
            let at = (2 * y as i64 - 1 + i as i64).clamp(0, inp.h as i64 - 1) as usize;
            for x in 0..w {
                out.v[y * w + x] += k * across[at * w + x];
            }
        }
    }
    out
}

fn slopes_of(l: &mut Level) {
    l.gx = vec![0.0; l.v.len()];
    l.gy = vec![0.0; l.v.len()];
    for y in 0..l.h {
        let (up, down) = (y.saturating_sub(1), (l.h - 1).min(y + 1));
        let across = if down > up { 1.0 / (down - up) as f32 } else { 0.0 };
        for x in 0..l.w {
            let (left, right) = (x.saturating_sub(1), (l.w - 1).min(x + 1));
            l.gx[y * l.w + x] = if right > left { (l.v[y * l.w + right] - l.v[y * l.w + left]) / (right - left) as f32 } else { 0.0 };
            l.gy[y * l.w + x] = (l.v[down * l.w + x] - l.v[up * l.w + x]) * across;
        }
    }
}

/// [1 2 1] / 4 each way.
fn soften(l: &mut Level) {
    let mut across = vec![0.0f32; l.v.len()];
    for y in 0..l.h {
        for x in 0..l.w {
            let row = &l.v[y * l.w..(y + 1) * l.w];
            across[y * l.w + x] = 0.25 * row[x.saturating_sub(1)] + 0.5 * row[x] + 0.25 * row[(l.w - 1).min(x + 1)];
        }
    }
    for y in 0..l.h {
        let (above, below) = (y.saturating_sub(1), (l.h - 1).min(y + 1));
        for x in 0..l.w {
            l.v[y * l.w + x] = 0.25 * across[above * l.w + x] + 0.5 * across[y * l.w + x] + 0.25 * across[below * l.w + x];
        }
    }
}

fn pyramid_of(picture: &Grey) -> Pyramid {
    let mut p = vec![Level { w: picture.w, h: picture.h, v: picture.v.clone(), ..Default::default() }];
    // Softened first, a pixel and so across: a sharp first picture matched
    // against the pictures after it -- each read between its pixels, and so a
    // little softer, by an amount that changes as it turns -- was off by half
    // a pixel at the corners; softened alike, by a twentieth.
    for _ in 0..SOFTENINGS {
        soften(&mut p[0]);
    }
    while p.len() < MOST_LEVELS && p.last().is_some_and(|l| l.w.min(l.h) >= 2 * SMALLEST_SIDE) {
        let next = halved(p.last().expect("a first copy"));
        p.push(next);
    }
    for l in &mut p {
        slopes_of(l);
    }
    p
}

/// Bilinear at (x, y), the copy's pixels (a pixel's middle on whole numbers):
/// the grey and its slopes. None outside.
#[inline]
fn sample_at(l: &Level, x: f64, y: f64) -> Option<(f32, f32, f32)> {
    if !(x >= 0.0 && y >= 0.0 && x <= (l.w as f64 - 1.0) && y <= (l.h as f64 - 1.0)) || l.w < 2 || l.h < 2 {
        return None;
    }
    let x0 = (x as usize).min(l.w - 2);
    let y0 = (y as usize).min(l.h - 2);
    let (fx, fy) = ((x - x0 as f64) as f32, (y - y0 as f64) as f32);
    let i = y0 * l.w + x0;
    let j = i + l.w;
    let mix = |p: &[f32]| {
        let top = p[i] + (p[i + 1] - p[i]) * fx;
        let bottom = p[j] + (p[j + 1] - p[j]) * fx;
        top + (bottom - top) * fy
    };
    Some((mix(&l.v), mix(&l.gx), mix(&l.gy)))
}

/// The surface's pixels in one copy: where each is, in the full-size
/// picture's pixels, and its grey made zero-mean and of unit spread.
#[derive(Clone, Default)]
struct Points {
    x: Vec<f32>,
    y: Vec<f32>,
    t: Vec<f32>,
    mean: f64,
    spread: f64,
}

#[derive(Clone, Default)]
struct Template {
    /// One per copy, the full size first.
    levels: Vec<Points>,
    /// In the full-size picture's pixels.
    outline: Vec<(f64, f64)>,
    /// What the eight numbers are worked out about...
    centre: (f64, f64),
    /// ...and over.
    size: f64,
    /// The smallest copy with enough of the surface; -1: none.
    coarsest: i32,
}

/// The bounding box of some points: x, y, width, height.
fn bounds_of(points: &[(f64, f64)]) -> (f64, f64, f64, f64) {
    let mut b = (f64::MAX, f64::MAX, f64::MIN, f64::MIN);
    for &(x, y) in points {
        b = (b.0.min(x), b.1.min(y), b.2.max(x), b.3.max(y));
    }
    if points.is_empty() {
        return (0.0, 0.0, 0.0, 0.0);
    }
    (b.0, b.1, b.2 - b.0, b.3 - b.1)
}

/// The pixels of a w by h picture whose middle lies inside a polygon (even-odd).
fn fill_even_odd(poly: &[(f64, f64)], w: usize, h: usize) -> Vec<bool> {
    let mut out = vec![false; w * h];
    let n = poly.len();
    let mut crossings: Vec<f64> = Vec::new();
    for y in 0..h {
        let yc = y as f64 + 0.5;
        crossings.clear();
        for i in 0..n {
            let (a, b) = (poly[i], poly[(i + 1) % n]);
            if (a.1 <= yc && b.1 > yc) || (b.1 <= yc && a.1 > yc) {
                crossings.push(a.0 + (yc - a.1) * (b.0 - a.0) / (b.1 - a.1));
            }
        }
        crossings.sort_by(|p, q| p.partial_cmp(q).unwrap_or(std::cmp::Ordering::Equal));
        for pair in crossings.chunks_exact(2) {
            let from = ((pair[0] - 0.5).ceil().max(0.0)) as usize;
            let to = ((pair[1] - 0.5).ceil().max(0.0) as usize).min(w);
            for x in from..to {
                out[y * w + x] = true;
            }
        }
    }
    out
}

fn template_of(p: &Pyramid, outline: &[(f64, f64)]) -> Template {
    let mut t = Template { outline: outline.to_vec(), coarsest: -1, size: 1.0, ..Default::default() };
    let b = bounds_of(outline);
    t.centre = (b.0 + b.2 / 2.0, b.1 + b.3 / 2.0);
    t.size = (b.2.hypot(b.3) / 2.0).max(1.0);
    for (li, l) in p.iter().enumerate() {
        // This copy's pixels in one of the full size.
        let k = 0.5f64.powi(li as i32);
        // Which of its pixels are inside: those whose middle is.
        let here: Vec<(f64, f64)> = outline.iter().map(|&(x, y)| ((x + 0.5) * k, (y + 0.5) * k)).collect();
        let hb = bounds_of(&here);
        let (left, top) = (hb.0.floor().max(0.0), hb.1.floor().max(0.0));
        let (right, bottom) = ((hb.0 + hb.2).ceil().min(l.w as f64), (hb.1 + hb.3).ceil().min(l.h as f64));
        let mut pts = Points::default();
        if right > left && bottom > top {
            let (left, top) = (left as usize, top as usize);
            let (sw, sh) = (right as usize - left, bottom as usize - top);
            let shifted: Vec<(f64, f64)> = here.iter().map(|&(x, y)| (x - left as f64, y - top as f64)).collect();
            let inside = fill_even_odd(&shifted, sw, sh);
            let count = inside.iter().filter(|&&i| i).count();
            let stride = ((count as f64 / MOST_POINTS).sqrt().ceil() as usize).max(1);
            let (mut sum, mut squares) = (0.0f64, 0.0f64);
            let mut grey: Vec<f32> = Vec::new();
            let mut y = stride / 2;
            while y < sh {
                let mut x = stride / 2;
                while x < sw {
                    if inside[y * sw + x] {
                        let (px, py) = (left + x, top + y);
                        let value = l.v[py * l.w + px];
                        pts.x.push(((px as f64 + 0.5) / k - 0.5) as f32);
                        pts.y.push(((py as f64 + 0.5) / k - 0.5) as f32);
                        grey.push(value);
                        sum += f64::from(value);
                        squares += f64::from(value) * f64::from(value);
                    }
                    x += stride;
                }
                y += stride;
            }
            let n = grey.len() as f64;
            if n > 0.0 {
                pts.mean = sum / n;
                pts.spread = (squares / n - pts.mean * pts.mean).max(0.0).sqrt();
            }
            let unit = if pts.spread > 1e-6 { 1.0 / pts.spread } else { 0.0 };
            pts.t = grey.iter().map(|&g| ((f64::from(g) - pts.mean) * unit) as f32).collect();
        }
        // A flat stretch has nothing to go by.
        if pts.x.len() >= FEWEST_POINTS && pts.spread >= 2.0 {
            t.coarsest = li as i32;
        }
        t.levels.push(pts);
    }
    t
}

/// The eight numbers of a perspective transform about a middle and over a
/// size: x' = (e0 x + e1 y + e2) / (e6 x + e7 y + 1), y' = (e3 x + e4 y + e5) / (...).
type Eight = [f64; 8];

fn transform_of(e: &Eight) -> Transform {
    Transform::projective(e[0], e[3], e[6], e[1], e[4], e[7], e[2], e[5], 1.0)
}

fn eight_of(q: &Transform) -> Option<Eight> {
    let s = q.m33();
    if !(s.abs() > 1e-12) {
        return None;
    }
    Some([q.m11() / s, q.m21() / s, q.dx() / s, q.m12() / s, q.m22() / s, q.dy() / s, q.m13() / s, q.m23() / s])
}

/// Solves a x = b (n at most 10) by elimination with the largest pivot;
/// false when it has no single answer.
fn solve(n: usize, a: &mut [[f64; 10]; 10], b: &mut [f64; 10], x: &mut [f64; 10]) -> bool {
    for c in 0..n {
        let mut best = c;
        for r in c + 1..n {
            if a[r][c].abs() > a[best][c].abs() {
                best = r;
            }
        }
        if !(a[best][c].abs() > 1e-300) {
            return false;
        }
        if best != c {
            for k in 0..n {
                let held = a[c][k];
                a[c][k] = a[best][k];
                a[best][k] = held;
            }
            b.swap(c, best);
        }
        for r in c + 1..n {
            let f = a[r][c] / a[c][c];
            if f == 0.0 {
                continue;
            }
            for k in c..n {
                a[r][k] -= f * a[c][k];
            }
            b[r] -= f * b[c];
        }
    }
    for r in (0..n).rev() {
        let mut sum = b[r];
        for k in r + 1..n {
            sum -= a[r][k] * x[k];
        }
        x[r] = sum / a[r][r];
        if !x[r].is_finite() {
            return false;
        }
    }
    true
}

#[derive(Clone)]
struct Fit {
    /// The template's picture's pixels to the target's.
    h: Transform,
    gain: f64,
    offset: f64,
    /// Weighted correlation of what was matched, 0 to 1.
    score: f64,
    /// The part of the surface found inside the target.
    seen: f64,
    ok: bool,
}

impl Default for Fit {
    fn default() -> Fit {
        Fit { h: Transform::identity(), gain: 1.0, offset: 0.0, score: 0.0, seen: 0.0, ok: false }
    }
}

type Box4 = (f64, f64, f64, f64);

/// How far the corners of a box go from one transform to the other, at most.
fn corners_apart(b: Box4, a: &Transform, c: &Transform) -> f64 {
    let mut most = 0.0f64;
    for p in [(b.0, b.1), (b.0 + b.2, b.1), (b.0, b.1 + b.3), (b.0 + b.2, b.1 + b.3)] {
        let (u, v) = (a.map(p.0, p.1), c.map(p.0, p.1));
        most = most.max((u.0 - v.0).hypot(u.1 - v.1));
    }
    if most.is_finite() {
        most
    } else {
        1e30
    }
}

#[derive(Clone, Copy, Default)]
struct Seen {
    r: f64,
    gu: f64,
    gv: f64,
    x: f64,
    y: f64,
    u: f64,
    v: f64,
    d: f64,
    t: f64,
    value: f64,
    inside: bool,
}

struct Work {
    seen: Vec<Seen>,
    magnitudes: Vec<f64>,
    normal: [[f64; 10]; 10],
    rhs: [f64; 10],
}

struct Evaluation {
    cost: f64,
    spread: f64,
    inside: i64,
}

/// One evaluation: the residuals at these numbers, their robust cost with
/// `scale`, and the normal equations.
#[allow(clippy::too_many_arguments)]
fn evaluate(w: &mut Work, t: &Template, pts: &Points, l: &Level, k: f64, cut_far: bool, at: &Eight, ga: f64, of: f64, scale: f64, equations: bool) -> Evaluation {
    let s = t.size;
    let n = pts.x.len();
    let mut cost = 0.0f64;
    let mut inside = 0i64;
    w.magnitudes.clear();
    for i in 0..n {
        let p = &mut w.seen[i];
        p.x = (f64::from(pts.x[i]) - t.centre.0) / s;
        p.y = (f64::from(pts.y[i]) - t.centre.1) / s;
        p.t = f64::from(pts.t[i]);
        p.d = at[6] * p.x + at[7] * p.y + 1.0;
        p.inside = false;
        if !(p.d > 1e-6) {
            continue;
        }
        p.u = (at[0] * p.x + at[1] * p.y + at[2]) / p.d;
        p.v = (at[3] * p.x + at[4] * p.y + at[5]) / p.d;
        let ux = (s * p.u + t.centre.0 + 0.5) * k - 0.5;
        let vy = (s * p.v + t.centre.1 + 0.5) * k - 0.5;
        let Some((value, sx, sy)) = sample_at(l, ux, vy) else { continue };
        p.inside = true;
        p.value = f64::from(value);
        p.gu = f64::from(sx) * k * s;
        p.gv = f64::from(sy) * k * s;
        p.r = f64::from(value) - ga * p.t - of;
        w.magnitudes.push(p.r.abs());
        inside += 1;
    }
    let mut spread = 0.0;
    if !w.magnitudes.is_empty() {
        let middle = w.magnitudes.len() / 2;
        let (_, mid, _) = w.magnitudes.select_nth_unstable_by(middle, |a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        spread = (1.4826 * *mid).max(1.5);
    }
    let c = 1.5 * scale;
    let cut = 5.0 * scale;
    if equations {
        w.rhs = [0.0; 10];
        w.normal = [[0.0; 10]; 10];
    }
    for i in 0..n {
        let p = w.seen[i];
        if !p.inside {
            continue;
        }
        let m = p.r.abs();
        // Far off: left out, at a fixed cost, past the first copy.
        if cut_far && m > cut {
            cost += c * (cut - c / 2.0);
            continue;
        }
        let weight = if m <= c { 1.0 } else { c / m };
        cost += if m <= c { 0.5 * m * m } else { c * (m - c / 2.0) };
        if !equations {
            continue;
        }
        let id = 1.0 / p.d;
        let along = p.gu * p.u + p.gv * p.v;
        let j = [p.gu * p.x * id, p.gu * p.y * id, p.gu * id, p.gv * p.x * id, p.gv * p.y * id, p.gv * id, -along * p.x * id, -along * p.y * id, -p.t, -1.0];
        for r in 0..10 {
            let wj = weight * j[r];
            w.rhs[r] += wj * p.r;
            for q in r..10 {
                w.normal[r][q] += wj * j[q];
            }
        }
    }
    if equations {
        for r in 0..10 {
            for q in 0..r {
                w.normal[r][q] = w.normal[q][r];
            }
        }
    }
    // What is not seen costs as much as what is far off, so that sliding
    // the surface out of the picture is no way to a lower cost.
    cost += (n as i64 - inside) as f64 * c * (cut - c / 2.0);
    Evaluation { cost, spread, inside }
}

/// The surface of `t` matched in `target` from `start` (the template's
/// pixels to the target's), coarse to fine from copy `coarsest` to `finest`:
/// Levenberg-Marquardt on the eight numbers and a gain and an offset for the
/// light, each pixel weighed by how well it fits (Huber), and those far off
/// -- something in front -- left out.
fn align(t: &Template, target: &Pyramid, start: &Transform, coarsest: i32, finest: i32, gain: f64, offset: f64) -> Fit {
    let mut fit = Fit { h: start.clone(), gain, offset, ..Default::default() };
    let coarsest = coarsest.min(t.levels.len().min(target.len()) as i32 - 1);
    if coarsest < 0 || finest > coarsest {
        return fit;
    }
    let s = t.size;
    let normal = Transform::projective(1.0 / s, 0.0, 0.0, 0.0, 1.0 / s, 0.0, -t.centre.0 / s, -t.centre.1 / s, 1.0);
    let back = Transform::projective(s, 0.0, 0.0, 0.0, s, 0.0, t.centre.0, t.centre.1, 1.0);
    let Some(mut e) = eight_of(&back.then(start).then(&normal)) else { return fit };
    let (mut a, mut b) = (gain, offset);
    let bx = bounds_of(&t.outline);
    let mut work = Work { seen: Vec::new(), magnitudes: Vec::new(), normal: [[0.0; 10]; 10], rhs: [0.0; 10] };
    let mut sigma = 0.0f64;
    for li in (finest..=coarsest).rev() {
        let pts = &t.levels[li as usize];
        let l = &target[li as usize];
        let n = pts.x.len();
        if n < FEWEST_POINTS {
            continue;
        }
        let k = 0.5f64.powi(li);
        let far = li < coarsest;
        work.seen.resize(n, Seen::default());
        if sigma <= 0.0 {
            sigma = evaluate(&mut work, t, pts, l, k, far, &e, a, b, 1e9, false).spread;
        }
        let first = evaluate(&mut work, t, pts, l, k, far, &e, a, b, sigma, true);
        let mut cost = first.cost;
        if first.inside < FEWEST_POINTS as i64 {
            return fit;
        }
        let mut lambda = 1e-3f64;
        let rounds = if li == finest { 12 } else { 8 };
        for _ in 0..rounds {
            let mut moved = false;
            for _ in 0..6 {
                let mut m = [[0.0f64; 10]; 10];
                let mut g = [0.0f64; 10];
                let mut step = [0.0f64; 10];
                for r in 0..10 {
                    g[r] = -work.rhs[r];
                    for q in 0..10 {
                        m[r][q] = work.normal[r][q];
                    }
                    m[r][r] += lambda * work.normal[r][r].max(1e-9);
                }
                if !solve(10, &mut m, &mut g, &mut step) {
                    lambda *= 10.0;
                    continue;
                }
                let mut next = e;
                for q in 0..8 {
                    next[q] += step[q];
                }
                let (next_a, next_b) = (a + step[8], b + step[9]);
                // Saved: a refused step leaves the equations as they were.
                let kept_normal = work.normal;
                let kept_rhs = work.rhs;
                let tried = evaluate(&mut work, t, pts, l, k, far, &next, next_a, next_b, sigma, true);
                if tried.cost <= cost && tried.inside >= FEWEST_POINTS as i64 {
                    let shift = corners_apart(bx, &normal.then(&transform_of(&e)).then(&back), &normal.then(&transform_of(&next)).then(&back));
                    e = next;
                    a = next_a;
                    b = next_b;
                    if tried.spread > 0.0 {
                        sigma = tried.spread.max(1.5);
                    }
                    lambda = (lambda / 3.0).max(1e-7);
                    moved = shift > 0.01 / k;
                    // Equations again with the new scale.
                    let again = evaluate(&mut work, t, pts, l, k, far, &e, a, b, sigma, true);
                    cost = again.cost;
                    break;
                }
                work.normal = kept_normal;
                work.rhs = kept_rhs;
                lambda *= 8.0;
            }
            if !moved {
                break;
            }
        }
    }
    let found = normal.then(&transform_of(&e)).then(&back);
    // How alike, weighted as the last copy matched them.
    {
        let pts = &t.levels[finest as usize];
        let l = &target[finest as usize];
        let k = 0.5f64.powi(finest);
        let c = 1.5 * sigma.max(1.5);
        let cut = 5.0 * sigma.max(1.5);
        let (mut sw, mut si, mut st, mut sii, mut stt, mut sit) = (0.0f64, 0.0f64, 0.0f64, 0.0f64, 0.0f64, 0.0f64);
        let mut seen_count = 0i64;
        for i in 0..pts.x.len() {
            let at = found.map(f64::from(pts.x[i]), f64::from(pts.y[i]));
            let Some((value, _, _)) = sample_at(l, (at.0 + 0.5) * k - 0.5, (at.1 + 0.5) * k - 0.5) else { continue };
            seen_count += 1;
            let (value, tv) = (f64::from(value), f64::from(pts.t[i]));
            let m = (value - a * tv - b).abs();
            if m > cut {
                continue;
            }
            let w = if m <= c { 1.0 } else { c / m };
            sw += w;
            si += w * value;
            st += w * tv;
            sii += w * value * value;
            stt += w * tv * tv;
            sit += w * value * tv;
        }
        if sw > 0.0 {
            let vi = sii / sw - (si / sw) * (si / sw);
            let vt = stt / sw - (st / sw) * (st / sw);
            let cov = sit / sw - (si / sw) * (st / sw);
            let zncc = if vi > 1e-9 && vt > 1e-9 { cov / (vi * vt).sqrt() } else { 0.0 };
            fit.seen = if pts.x.is_empty() { 0.0 } else { seen_count as f64 / pts.x.len() as f64 };
            // Weighed by how much of what was seen fits: a surface hidden in
            // part still scores, one mostly lost does not.
            fit.score = zncc.clamp(0.0, 1.0) * (sw / (seen_count as f64).max(1.0) / 0.7).clamp(0.0, 1.0);
        }
    }
    fit.ok = found.m11().is_finite() && found.m33().is_finite();
    fit.h = found;
    fit.gain = a;
    fit.offset = b;
    fit
}

/// The best whole shift of the surface's smallest copy in `target`, within
/// `reach` of its pixels there, by correlation: for moves too large for the
/// matching to find from where it was.
fn shift_search(t: &Template, target: &Pyramid, start: &Transform, reach: i32) -> Transform {
    let li = t.coarsest.min(target.len() as i32 - 1);
    if li < 0 {
        return start.clone();
    }
    let pts = &t.levels[li as usize];
    let l = &target[li as usize];
    let k = 0.5f64.powi(li);
    let at: Vec<(f64, f64)> = (0..pts.x.len())
        .map(|i| {
            let full = start.map(f64::from(pts.x[i]), f64::from(pts.y[i]));
            ((full.0 + 0.5) * k - 0.5, (full.1 + 0.5) * k - 0.5)
        })
        .collect();
    let mut best = -2.0f64;
    let mut best_shift = (0i32, 0i32);
    for dy in -reach..=reach {
        for dx in -reach..=reach {
            let (mut sw, mut si, mut st, mut sii, mut stt, mut sit) = (0.0f64, 0.0f64, 0.0f64, 0.0f64, 0.0f64, 0.0f64);
            for (i, p) in at.iter().enumerate() {
                let Some((value, _, _)) = sample_at(l, p.0 + f64::from(dx), p.1 + f64::from(dy)) else { continue };
                let (value, tv) = (f64::from(value), f64::from(pts.t[i]));
                sw += 1.0;
                si += value;
                st += tv;
                sii += value * value;
                stt += tv * tv;
                sit += value * tv;
            }
            if sw < 0.5 * at.len() as f64 {
                continue;
            }
            let vi = sii / sw - (si / sw) * (si / sw);
            let vt = stt / sw - (st / sw) * (st / sw);
            let cov = sit / sw - (si / sw) * (st / sw);
            let zncc = if vi > 1e-9 && vt > 1e-9 { cov / (vi * vt).sqrt() } else { -1.0 };
            if zncc > best {
                best = zncc;
                best_shift = (dx, dy);
            }
        }
    }
    start.then(&Transform::from_translate(f64::from(best_shift.0) / k, f64::from(best_shift.1) / k))
}

/// Bilinear grey at (x, y), the copy's pixels, the edge held beyond it.
#[inline]
fn grey_at(l: &Level, x: f64, y: f64) -> f32 {
    let x = x.clamp(0.0, (l.w.max(1) - 1) as f64);
    let y = y.clamp(0.0, (l.h.max(1) - 1) as f64);
    let x0 = (x as usize).min(l.w.saturating_sub(2));
    let y0 = (y as usize).min(l.h.saturating_sub(2));
    let x1 = (x0 + 1).min(l.w - 1);
    let y1 = (y0 + 1).min(l.h - 1);
    let (fx, fy) = ((x - x0 as f64) as f32, (y - y0 as f64) as f32);
    let v = &l.v;
    let top = v[y0 * l.w + x0] + (v[y0 * l.w + x1] - v[y0 * l.w + x0]) * fx;
    let bottom = v[y1 * l.w + x0] + (v[y1 * l.w + x1] - v[y1 * l.w + x0]) * fx;
    top + (bottom - top) * fy
}

/// A copy's points as the first picture shows them smeared by motion: the
/// mean of its grey along the way the surface went under each point while
/// the shutter was open -- `way` takes a point to the one that was under it
/// a frame before, `shutter` is the part of the frame it was open, about its
/// middle.
fn smeared_greys(pts: &Points, l: &Level, k: f64, way: &Transform, shutter: f64) -> Vec<f32> {
    (0..pts.x.len())
        .map(|i| {
            let at = (f64::from(pts.x[i]), f64::from(pts.y[i]));
            let to = way.map(at.0, at.1);
            let went = (to.0 - at.0, to.1 - at.1);
            let length = shutter * went.0.hypot(went.1) * k;
            let steps = if length < 0.25 || !length.is_finite() { 1 } else { 48.min(length.ceil() as i64 + 1) };
            let mut sum = 0.0f64;
            for m in 0..steps {
                let u = if steps == 1 { 0.0 } else { ((m as f64 + 0.5) / steps as f64 - 0.5) * shutter };
                sum += f64::from(grey_at(l, (at.0 + u * went.0 + 0.5) * k - 0.5, (at.1 + u * went.1 + 0.5) * k - 0.5));
            }
            (sum / steps as f64) as f32
        })
        .collect()
}

/// The template smeared so, copies `finest` to `coarsest`; its greys made
/// zero-mean and of unit spread again.
fn smeared_of(t: &Template, picture: &Pyramid, way: &Transform, shutter: f64, coarsest: i32, finest: i32) -> Template {
    let mut smeared = t.clone();
    let mut li = finest.max(0);
    while li <= coarsest && (li as usize) < smeared.levels.len() && (li as usize) < picture.len() {
        let pts = &mut smeared.levels[li as usize];
        if !pts.x.is_empty() {
            let greys = smeared_greys(pts, &picture[li as usize], 0.5f64.powi(li), way, shutter);
            let (mut sum, mut squares) = (0.0f64, 0.0f64);
            for &g in &greys {
                sum += f64::from(g);
                squares += f64::from(g) * f64::from(g);
            }
            let n = greys.len() as f64;
            pts.mean = sum / n;
            pts.spread = (squares / n - pts.mean * pts.mean).max(0.0).sqrt();
            let unit = if pts.spread > 1e-6 { 1.0 / pts.spread } else { 0.0 };
            for (i, g) in greys.iter().enumerate() {
                pts.t[i] = ((f64::from(*g) - pts.mean) * unit) as f32;
            }
        }
        li += 1;
    }
    smeared
}

/// How long the shutter was open, as a part of the frame: the smear of the
/// first picture that looks most like `target` at `h`, tried at copy `li` in
/// eighths and then between the best and its neighbours.
fn open_of(t: &Template, picture: &Pyramid, target: &Pyramid, h: &Transform, way: &Transform, li: i32) -> f64 {
    if li < 0 || li as usize >= t.levels.len() || li as usize >= picture.len() || li as usize >= target.len() {
        return 0.0;
    }
    // A spread of the copy's points is enough for one number.
    let all = &t.levels[li as usize];
    let stride = ((all.x.len() + OPEN_POINTS - 1) / OPEN_POINTS).max(1);
    let mut pts = Points::default();
    let mut i = 0;
    while i < all.x.len() {
        pts.x.push(all.x[i]);
        pts.y.push(all.y[i]);
        i += stride;
    }
    let k = 0.5f64.powi(li);
    let mut values = vec![0.0f32; pts.x.len()];
    let mut inside = vec![false; pts.x.len()];
    for i in 0..values.len() {
        let at = h.map(f64::from(pts.x[i]), f64::from(pts.y[i]));
        if let Some((v, _, _)) = sample_at(&target[li as usize], (at.0 + 0.5) * k - 0.5, (at.1 + 0.5) * k - 0.5) {
            values[i] = v;
            inside[i] = true;
        }
    }
    const TRIES: usize = 9;
    let mut likeness = [0.0f64; TRIES];
    for (c, like) in likeness.iter_mut().enumerate() {
        let greys = smeared_greys(&pts, &picture[li as usize], k, way, c as f64 / 8.0);
        let (mut n, mut si, mut st, mut sii, mut stt, mut sit) = (0.0f64, 0.0f64, 0.0f64, 0.0f64, 0.0f64, 0.0f64);
        for i in 0..values.len() {
            if !inside[i] {
                continue;
            }
            let (v, g) = (f64::from(values[i]), f64::from(greys[i]));
            n += 1.0;
            si += v;
            st += g;
            sii += v * v;
            stt += g * g;
            sit += v * g;
        }
        let vi = if n > 0.0 { sii / n - (si / n) * (si / n) } else { 0.0 };
        let vt = if n > 0.0 { stt / n - (st / n) * (st / n) } else { 0.0 };
        *like = if vi > 1e-9 && vt > 1e-9 { (sit / n - (si / n) * (st / n)) / (vi * vt).sqrt() } else { -1.0 };
    }
    let mut best = 0;
    for (i, v) in likeness.iter().enumerate() {
        if *v > likeness[best] {
            best = i;
        }
    }
    let mut shutter = best as f64 / 8.0;
    if best > 0 && best < TRIES - 1 {
        let bend = likeness[best - 1] - 2.0 * likeness[best] + likeness[best + 1];
        if bend < 0.0 {
            shutter += (0.5 * (likeness[best - 1] - likeness[best + 1]) / bend).clamp(-0.5, 0.5) / 8.0;
        }
    }
    shutter
}

/// What `Tracker::follow` found.
#[derive(Clone, Debug)]
pub struct Followed {
    /// False when the surface is lost; the transform is then the last one found.
    pub ok: bool,
    /// From the first picture's pixels to the next picture's.
    pub transform: Transform,
    /// How alike the surface looks there to how it looked before, 0 to 1.
    pub score: f64,
}

/// Back to the picture's corner at 0, 0.
fn corner_based(middles: &Transform) -> Transform {
    Transform::from_translate(-0.5, -0.5).then(middles).then(&Transform::from_translate(0.5, 0.5))
}

/// The surface inside an outline of a first picture, followed through the
/// pictures after it (or before it, tracking back), one at a time.
pub struct Tracker {
    first: Template,
    /// The first picture's greys, to smear it as the pictures after it are.
    picture: Pyramid,
    last: Pyramid,
    /// The first picture to the last one; the last step.
    current: Transform,
    step: Transform,
    valid: bool,
    stepped: bool,
}

impl Tracker {
    /// The surface inside `outline` (in the picture's pixels) of `first`.
    pub fn new(first: &Grey, outline: &[(f64, f64)]) -> Tracker {
        let mut d = Tracker { first: Template { coarsest: -1, ..Default::default() }, picture: Vec::new(), last: Vec::new(), current: Transform::identity(), step: Transform::identity(), valid: false, stepped: false };
        if first.w < 16 || first.h < 16 || outline.len() < 3 || first.v.len() < first.w * first.h {
            return d;
        }
        d.last = pyramid_of(first);
        d.picture = d.last.clone();
        for l in &mut d.picture {
            l.gx = Vec::new();
            l.gy = Vec::new();
        }
        // Inside, a pixel's middle is on whole numbers: the outline comes
        // with the picture's corner at 0, 0.
        let moved: Vec<(f64, f64)> = outline.iter().map(|&(x, y)| (x - 0.5, y - 0.5)).collect();
        d.first = template_of(&d.last, &moved);
        d.valid = d.first.coarsest >= 0 && !d.first.levels.is_empty() && d.first.levels[0].x.len() >= FEWEST_POINTS;
        d
    }

    /// Whether the outline holds enough of the picture to follow.
    pub fn valid(&self) -> bool {
        self.valid
    }

    /// The transform found last (the identity before any).
    pub fn current(&self) -> Transform {
        corner_based(&self.current)
    }

    /// Where the surface is in `next`, the picture after the last one given.
    pub fn follow(&mut self, next: &Grey) -> Followed {
        let give = |d: &Tracker, ok: bool, how: f64| Followed { ok, transform: corner_based(&d.current), score: how };
        if !self.valid || next.v.len() < next.w * next.h || next.w == 0 {
            return give(self, false, 0.0);
        }
        let p = pyramid_of(next);
        if p.len() != self.last.len() || p[0].w != self.last[0].w || p[0].h != self.last[0].h {
            return give(self, false, 0.0);
        }
        // From the picture before: where the surface was in it.
        let outline: Vec<(f64, f64)> = self.first.outline.iter().map(|&(x, y)| self.current.map(x, y)).collect();
        let before = template_of(&self.last, &outline);
        let mut step = Fit::default();
        if before.coarsest >= 0 {
            let (spread, mean) = (before.levels[0].spread, before.levels[0].mean);
            // As it went the step before, then from where it was, then searched for.
            if self.stepped {
                step = align(&before, &p, &self.step, before.coarsest, 0, spread, mean);
            }
            if !step.ok || step.score < SURE {
                let still = align(&before, &p, &Transform::identity(), before.coarsest, 0, spread, mean);
                if still.ok && (!step.ok || still.score > step.score) {
                    step = still;
                }
            }
            if !step.ok || step.score < SURE {
                let start = if self.stepped { self.step.clone() } else { Transform::identity() };
                let shifted = shift_search(&before, &p, &start, 8);
                let searched = align(&before, &p, &shifted, before.coarsest, 0, spread, mean);
                if searched.ok && (!step.ok || searched.score > step.score) {
                    step = searched;
                }
            }
        }
        let mut h = if step.ok { self.current.then(&step.h) } else { self.current.clone() };
        let mut how = if step.ok { step.score } else { 0.0 };
        // Then against the first picture, the small errors of each step not
        // let add up: kept when it matches as well and is near.
        let from = 1.min(self.first.coarsest);
        let bx = bounds_of(&self.first.outline);
        // Smeared by motion: when the surface went far in the frame, the
        // first picture -- sharp, most often, where the outline was drawn --
        // is smeared the same way, as long as the shutter looks to have been
        // open, and matched as that; a sharp copy matched to a smeared one
        // was off by two pixels when it went twenty in a frame.
        let undo = self.current.inverted();
        let mut smeared: Option<Template> = None;
        if let (Some(undo), true) = (&undo, step.ok) {
            let way = h.then(undo);
            let went = corners_apart(bx, &Transform::identity(), &way);
            if went >= SMEAR_FROM {
                let shutter = open_of(&self.first, &self.picture, &p, &h, &way, from);
                if shutter * went >= 0.5 {
                    smeared = Some(smeared_of(&self.first, &self.picture, &way, shutter, from, 0));
                }
            }
        }
        let reference = smeared.as_ref().unwrap_or(&self.first);
        let settled = align(reference, &p, &h, from, 0, reference.levels[0].spread, reference.levels[0].mean);
        let within = 3.0f64.max(0.05 * self.first.size);
        if settled.ok && settled.score >= how - 0.05 && corners_apart(bx, &h, &settled.h) < within {
            h = settled.h.clone();
            how = how.max(settled.score);
        } else if !step.ok && settled.ok {
            h = settled.h.clone();
            how = settled.score;
        }
        if how < LOST {
            return give(self, false, how);
        }
        if let Some(undo) = undo {
            self.step = undo.then(&h);
            self.stepped = true;
        }
        self.current = h;
        self.last = p;
        give(self, true, how)
    }
}

/// The perspective transform taking `from` onto `to` (four or more points,
/// matched in order), fitted by least squares. The identity when they do not
/// settle one.
pub fn fit_perspective(from: &[(f64, f64)], to: &[(f64, f64)]) -> Transform {
    let n = from.len().min(to.len());
    if n < 4 {
        return Transform::identity();
    }
    // About their middles and over their sizes, for numbers of one size.
    let normal_of = |points: &[(f64, f64)]| {
        let mut middle = (0.0, 0.0);
        for p in &points[..n] {
            middle = (middle.0 + p.0, middle.1 + p.1);
        }
        middle = (middle.0 / n as f64, middle.1 / n as f64);
        let mut spread: f64 = points[..n].iter().map(|p| (p.0 - middle.0).hypot(p.1 - middle.1)).sum();
        spread = if spread > 1e-12 { 2f64.sqrt() * n as f64 / spread } else { 1.0 };
        Transform::projective(spread, 0.0, 0.0, 0.0, spread, 0.0, -middle.0 * spread, -middle.1 * spread, 1.0)
    };
    let (a, b) = (normal_of(from), normal_of(to));
    let mut m = [[0.0f64; 10]; 10];
    let mut r = [0.0f64; 10];
    let mut x = [0.0f64; 10];
    for i in 0..n {
        let p = a.map(from[i].0, from[i].1);
        let q = b.map(to[i].0, to[i].1);
        let rows = [[p.0, p.1, 1.0, 0.0, 0.0, 0.0, -p.0 * q.0, -p.1 * q.0, q.0], [0.0, 0.0, 0.0, p.0, p.1, 1.0, -p.0 * q.1, -p.1 * q.1, q.1]];
        for row in &rows {
            for u in 0..8 {
                r[u] += row[u] * row[8];
                for v in 0..8 {
                    m[u][v] += row[u] * row[v];
                }
            }
        }
    }
    if !solve(8, &mut m, &mut r, &mut x) {
        return Transform::identity();
    }
    let e: Eight = [x[0], x[1], x[2], x[3], x[4], x[5], x[6], x[7]];
    let Some(unb) = b.inverted() else { return Transform::identity() };
    a.then(&transform_of(&e)).then(&unb)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A texture with detail at several sizes, as a function of a point.
    fn texture(x: f64, y: f64) -> f64 {
        let v = 128.0
            + 40.0 * (x * 0.21).sin() * (y * 0.17).cos()
            + 30.0 * (x * 0.07 + y * 0.11).sin()
            + 25.0 * ((x - y) * 0.31).cos()
            + 20.0 * (x * 0.53).sin() * (y * 0.47).sin();
        v.clamp(0.0, 255.0)
    }

    /// A picture of the texture as seen through `seen`: the picture's pixel
    /// (x, y) shows the texture where `seen` (picture to texture) puts it.
    fn picture(w: usize, h: usize, seen: &dyn Fn(f64, f64) -> (f64, f64)) -> Grey {
        let mut v = vec![0.0f32; w * h];
        for y in 0..h {
            for x in 0..w {
                let (u, t) = seen(x as f64, y as f64);
                v[y * w + x] = texture(u, t) as f32;
            }
        }
        Grey { w, h, v }
    }

    const BOX: [(f64, f64); 4] = [(40.0, 30.0), (120.0, 30.0), (120.0, 90.0), (40.0, 90.0)];

    #[test]
    fn a_surface_that_slides_is_followed_to_a_fraction_of_a_pixel() {
        let first = picture(160, 120, &|x, y| (x, y));
        let mut tracker = Tracker::new(&first, &BOX);
        assert!(tracker.valid());
        // Moved by (3.4, -2.2): what was at (x, y) is at (x + 3.4, y - 2.2).
        let next = picture(160, 120, &|x, y| (x - 3.4, y + 2.2));
        let found = tracker.follow(&next);
        assert!(found.ok, "lost, score {}", found.score);
        let (x, y) = found.transform.map(80.0, 60.0);
        assert!((x - 83.4).abs() < 0.3 && (y - 57.8).abs() < 0.3, "went to ({x}, {y})");
        assert!(found.score > 0.8, "{}", found.score);
        // And on, a second frame after the first: the move is of the first picture's pixels.
        let third = picture(160, 120, &|x, y| (x - 6.8, y + 4.4));
        let found = tracker.follow(&third);
        assert!(found.ok, "lost, score {}", found.score);
        let (x, y) = found.transform.map(80.0, 60.0);
        assert!((x - 86.8).abs() < 0.4 && (y - 55.6).abs() < 0.4, "went to ({x}, {y})");
        assert_eq!(tracker.current().map(80.0, 60.0), found.transform.map(80.0, 60.0));
    }

    #[test]
    fn a_surface_that_grows_and_turns_is_followed_as_a_whole() {
        let first = picture(160, 120, &|x, y| (x, y));
        let mut tracker = Tracker::new(&first, &BOX);
        // Turned 4 degrees and made 6 % bigger about (80, 60): the texture is seen through the inverse.
        let (c, s) = ((4.0f64).to_radians().cos(), (4.0f64).to_radians().sin());
        let k = 1.06;
        let next = picture(160, 120, &|x, y| {
            let (dx, dy) = ((x - 80.0) / k, (y - 60.0) / k);
            (80.0 + c * dx + s * dy, 60.0 - s * dx + c * dy)
        });
        let found = tracker.follow(&next);
        assert!(found.ok, "lost, score {}", found.score);
        for corner in BOX {
            let (dx, dy) = (corner.0 - 80.0, corner.1 - 60.0);
            let want = (80.0 + k * (c * dx - s * dy), 60.0 + k * (s * dx + c * dy));
            let got = found.transform.map(corner.0, corner.1);
            assert!((got.0 - want.0).abs() < 0.6 && (got.1 - want.1).abs() < 0.6, "corner {corner:?} went to {got:?}, not {want:?}");
        }
    }

    #[test]
    fn a_surface_that_is_not_there_any_more_is_lost() {
        let first = picture(160, 120, &|x, y| (x, y));
        let mut tracker = Tracker::new(&first, &BOX);
        // Another texture altogether.
        let mut other = first.clone();
        for y in 0..120usize {
            for x in 0..160usize {
                other.v[y * 160 + x] = (128.0 + 90.0 * ((x * 37 + y * 91) % 17) as f64 / 17.0 * if (x / 3 + y / 5) % 2 == 0 { 1.0 } else { -1.0 }) as f32;
            }
        }
        let found = tracker.follow(&other);
        assert!(!found.ok, "followed, score {}", found.score);
        // Where it was last is where it still is said to be.
        let (x, y) = found.transform.map(80.0, 60.0);
        assert!((x - 80.0).abs() < 1e-9 && (y - 60.0).abs() < 1e-9);
    }

    #[test]
    fn a_flat_outline_has_nothing_to_follow() {
        let flat = Grey { w: 160, h: 120, v: vec![100.0; 160 * 120] };
        assert!(!Tracker::new(&flat, &BOX).valid());
        assert!(!Tracker::new(&flat, &BOX[..2]).valid());
    }

    #[test]
    fn a_perspective_is_fitted_to_the_points_it_took() {
        let want = Transform::projective(1.1, 0.05, 0.0004, -0.04, 0.95, 0.0002, 12.0, -7.0, 1.0);
        let from: Vec<(f64, f64)> = vec![(0.0, 0.0), (100.0, 0.0), (100.0, 80.0), (0.0, 80.0), (50.0, 40.0), (20.0, 70.0)];
        let to: Vec<(f64, f64)> = from.iter().map(|&(x, y)| want.map(x, y)).collect();
        let got = fit_perspective(&from, &to);
        for &(x, y) in &from {
            let (a, b) = (want.map(x, y), got.map(x, y));
            assert!((a.0 - b.0).abs() < 1e-6 && (a.1 - b.1).abs() < 1e-6, "{a:?} {b:?}");
        }
        // Too few points settle nothing.
        assert_eq!(fit_perspective(&from[..3], &to[..3]), Transform::identity());
    }
}
