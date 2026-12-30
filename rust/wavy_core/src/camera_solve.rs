//! Solve Camera, part two (camera_solve.cpp): where the camera that took a
//! shot stood and how it turned at every frame, its lens, and where in space
//! the things it saw are -- worked out from the pictures alone.
//!
//! Corners of the picture are followed from frame to frame (camera_follow.rs).
//! Then `solve_camera` looks for the one lens, camera path and set of points in
//! space that put every corner where it was seen: two frames far enough apart
//! to see depth first, the other frames hung one by one on what those found,
//! everything settled together after each, and last the frames in between laid
//! on the points. A camera that only turns where it stands -- a pan on a tripod
//! -- sees no depth: it is solved as turning alone, its points set at one
//! distance.

use std::collections::BTreeSet;

pub type Pt = (f64, f64);

/// A corner followed through the shot: where it was seen at frame first + k,
/// in pixels of the pictures (their top left corner at 0, 0).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Track {
    pub first: i32,
    pub at: Vec<Pt>,
}

impl Track {
    pub fn last(&self) -> i32 {
        self.first + self.at.len() as i32 - 1
    }

    pub fn seen(&self, frame: i32) -> bool {
        frame >= self.first && frame <= self.last()
    }

    pub fn place(&self, frame: i32) -> Pt {
        self.at[(frame - self.first) as usize]
    }
}

/// The camera at one frame: a point x of the world is x' = r (x - c) to it --
/// x' right, y' down, z' ahead -- and is seen at the picture's middle plus
/// focal * (x', y') / z'.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pose {
    pub r: [[f64; 3]; 3],
    pub c: [f64; 3],
    pub solved: bool,
}

impl Default for Pose {
    fn default() -> Pose {
        Pose { r: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]], c: [0.0; 3], solved: false }
    }
}

/// A point in space the shot saw.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Spot {
    pub x: [f64; 3],
    /// The track it was seen as.
    pub track: i32,
    /// How far from where it was seen, pixels (root mean square).
    pub error: f64,
    /// In how many solved frames.
    pub seen: i32,
}

#[derive(Clone, Debug, Default)]
pub struct Solution {
    /// Pixels of the pictures.
    pub focal: f64,
    pub size: (i32, i32),
    /// One for each frame.
    pub poses: Vec<Pose>,
    pub spots: Vec<Spot>,
    /// Over every sighting, pixels (root mean square).
    pub error: f64,
    pub solved_frames: i32,
    /// Solved as a camera turning where it stands.
    pub turn_only: bool,
}

#[derive(Clone, Copy, Debug)]
pub struct Options {
    /// Pixels; 0: worked out from the shot.
    pub focal: f64,
    /// Pixels: how far off a sighting may be before it counts less.
    pub tolerance: f64,
}

impl Default for Options {
    fn default() -> Options {
        Options { focal: 0.0, tolerance: 2.0 }
    }
}

type V3 = [f64; 3];
type M3 = [V3; 3]; // rows

const PI: f64 = std::f64::consts::PI;

fn add(a: V3, b: V3) -> V3 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}
fn sub(a: V3, b: V3) -> V3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn mul(a: V3, s: f64) -> V3 {
    [a[0] * s, a[1] * s, a[2] * s]
}
fn dot(a: V3, b: V3) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn cross(a: V3, b: V3) -> V3 {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}
fn length(a: V3) -> f64 {
    dot(a, a).sqrt()
}
fn identity() -> M3 {
    [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]]
}
fn times_v(m: &M3, v: V3) -> V3 {
    [dot(m[0], v), dot(m[1], v), dot(m[2], v)]
}
fn times_m(a: &M3, b: &M3) -> M3 {
    let mut r = [[0.0; 3]; 3];
    for i in 0..3 {
        for j in 0..3 {
            for k in 0..3 {
                r[i][j] += a[i][k] * b[k][j];
            }
        }
    }
    r
}
fn transposed(m: &M3) -> M3 {
    let mut r = [[0.0; 3]; 3];
    for i in 0..3 {
        for j in 0..3 {
            r[i][j] = m[j][i];
        }
    }
    r
}
fn determinant(m: &M3) -> f64 {
    dot(m[0], cross(m[1], m[2]))
}
fn column(m: &M3, c: usize) -> V3 {
    [m[0][c], m[1][c], m[2][c]]
}
fn set_column(m: &mut M3, c: usize, v: V3) {
    for r in 0..3 {
        m[r][c] = v[r];
    }
}

/// The turn by |w| about w.
fn turn_of(w: V3) -> M3 {
    let angle = length(w);
    let k: M3 = [[0.0, -w[2], w[1]], [w[2], 0.0, -w[0]], [-w[1], w[0], 0.0]];
    let mut r = identity();
    if angle < 1e-12 {
        for i in 0..3 {
            for j in 0..3 {
                r[i][j] += k[i][j];
            }
        }
        return r;
    }
    let (a, b) = (angle.sin() / angle, (1.0 - angle.cos()) / (angle * angle));
    let kk = times_m(&k, &k);
    for i in 0..3 {
        for j in 0..3 {
            r[i][j] += a * k[i][j] + b * kk[i][j];
        }
    }
    r
}

/// The w whose turn is r.
fn turn_vector(r: &M3) -> V3 {
    let c = ((r[0][0] + r[1][1] + r[2][2] - 1.0) / 2.0).clamp(-1.0, 1.0);
    let angle = c.acos();
    let skew = [r[2][1] - r[1][2], r[0][2] - r[2][0], r[1][0] - r[0][1]];
    if angle < 1e-9 {
        return mul(skew, 0.5);
    }
    if PI - angle > 1e-6 {
        return mul(skew, angle / (2.0 * angle.sin()));
    }
    // Half a turn: the axis is the column of r + I that is longest.
    let mut best = 0;
    for i in 1..3 {
        if r[i][i] > r[best][best] {
            best = i;
        }
    }
    let mut axis = column(r, best);
    axis[best] += 1.0;
    let n = length(axis);
    if n > 0.0 {
        mul(axis, angle / n)
    } else {
        [angle, 0.0, 0.0]
    }
}

/// The eigenvalues (rising) of a symmetric n by n matrix, its eigenvectors the
/// columns of the second: Jacobi's turns.
fn eigen(mut a: Vec<f64>, n: usize) -> (Vec<f64>, Vec<f64>) {
    let mut v = vec![0.0f64; n * n];
    for i in 0..n {
        v[i * n + i] = 1.0;
    }
    for _ in 0..64 {
        let (mut off, mut all) = (0.0f64, 0.0f64);
        for i in 0..n {
            for j in 0..n {
                all += a[i * n + j] * a[i * n + j];
                if i != j {
                    off += a[i * n + j] * a[i * n + j];
                }
            }
        }
        if !(off > 1e-30 * all) {
            break;
        }
        for p in 0..n.saturating_sub(1) {
            for q in p + 1..n {
                let apq = a[p * n + q];
                if apq.abs() < 1e-300 {
                    continue;
                }
                let theta = (a[q * n + q] - a[p * n + p]) / (2.0 * apq);
                let t = (if theta >= 0.0 { 1.0 } else { -1.0 }) / (theta.abs() + (theta * theta + 1.0).sqrt());
                let c = 1.0 / (t * t + 1.0).sqrt();
                let s = t * c;
                for k in 0..n {
                    let (akp, akq) = (a[k * n + p], a[k * n + q]);
                    a[k * n + p] = c * akp - s * akq;
                    a[k * n + q] = s * akp + c * akq;
                }
                for k in 0..n {
                    let (apk, aqk) = (a[p * n + k], a[q * n + k]);
                    a[p * n + k] = c * apk - s * aqk;
                    a[q * n + k] = s * apk + c * aqk;
                }
                for k in 0..n {
                    let (vkp, vkq) = (v[k * n + p], v[k * n + q]);
                    v[k * n + p] = c * vkp - s * vkq;
                    v[k * n + q] = s * vkp + c * vkq;
                }
            }
        }
    }
    let mut order: Vec<usize> = (0..n).collect();
    order.sort_by(|&x, &y| a[x * n + x].partial_cmp(&a[y * n + y]).unwrap_or(std::cmp::Ordering::Equal));
    let mut values = vec![0.0; n];
    let mut vectors = vec![0.0; n * n];
    for c in 0..n {
        values[c] = a[order[c] * n + order[c]];
        for r in 0..n {
            vectors[r * n + c] = v[r * n + order[c]];
        }
    }
    (values, vectors)
}

/// The unit vector x making |A x| least, from A^TA (n by n).
fn least_vector(ata: &[f64], n: usize) -> Vec<f64> {
    let (_, vectors) = eigen(ata.to_vec(), n);
    (0..n).map(|r| vectors[r * n]).collect()
}

/// m = u diag(s) v^T, s falling, u a turn.
fn svd3(m: &M3) -> (M3, V3, M3) {
    let mut mtm = vec![0.0f64; 9];
    for i in 0..3 {
        for j in 0..3 {
            for k in 0..3 {
                mtm[i * 3 + j] += m[k][i] * m[k][j];
            }
        }
    }
    let (values, vectors) = eigen(mtm, 3);
    let mut v = [[0.0; 3]; 3];
    let mut s = [0.0; 3];
    for c in 0..3 {
        let from = 2 - c;
        s[c] = values[from].max(0.0).sqrt();
        for r in 0..3 {
            v[r][c] = vectors[r * 3 + from];
        }
    }
    let mut u0 = times_v(m, column(&v, 0));
    let n0 = length(u0);
    u0 = if n0 > 1e-300 { mul(u0, 1.0 / n0) } else { [1.0, 0.0, 0.0] };
    let mut u1 = times_v(m, column(&v, 1));
    u1 = sub(u1, mul(u0, dot(u0, u1)));
    let mut n1 = length(u1);
    if n1 < 1e-12 * 1.0f64.max(n0) {
        // Anything square to the first.
        u1 = if u0[0].abs() < 0.9 { cross(u0, [1.0, 0.0, 0.0]) } else { cross(u0, [0.0, 1.0, 0.0]) };
        n1 = length(u1);
    }
    u1 = mul(u1, 1.0 / n1);
    let u2 = cross(u0, u1);
    // The third of v turned to match, where m has a third direction at all.
    let mv2 = times_v(m, column(&v, 2));
    if dot(mv2, u2) < 0.0 {
        let flipped = mul(column(&v, 2), -1.0);
        set_column(&mut v, 2, flipped);
    }
    let mut u = [[0.0; 3]; 3];
    set_column(&mut u, 0, u0);
    set_column(&mut u, 1, u1);
    set_column(&mut u, 2, u2);
    (u, s, v)
}

/// The turn nearest m.
fn nearest_turn(m: &M3) -> M3 {
    let (mut u, _, v) = svd3(m);
    let mut r = times_m(&u, &transposed(&v));
    if determinant(&r) < 0.0 {
        let flipped = mul(column(&u, 2), -1.0);
        set_column(&mut u, 2, flipped);
        r = times_m(&u, &transposed(&v));
    }
    r
}

/// Solves the n by n positive matrix a x = b in place (b becomes x); false
/// when a is not positive.
fn cholesky_solve(a: &mut [f64], n: usize, b: &mut [f64]) -> bool {
    for j in 0..n {
        let mut d = a[j * n + j];
        for k in 0..j {
            d -= a[j * n + k] * a[j * n + k];
        }
        if !(d > 0.0) || !d.is_finite() {
            return false;
        }
        d = d.sqrt();
        a[j * n + j] = d;
        for i in j + 1..n {
            let mut x = a[i * n + j];
            for k in 0..j {
                x -= a[i * n + k] * a[j * n + k];
            }
            a[i * n + j] = x / d;
        }
    }
    for i in 0..n {
        let mut x = b[i];
        for k in 0..i {
            x -= a[i * n + k] * b[k];
        }
        b[i] = x / a[i * n + i];
    }
    for i in (0..n).rev() {
        let mut x = b[i];
        for k in i + 1..n {
            x -= a[k * n + i] * b[k];
        }
        b[i] = x / a[i * n + i];
    }
    true
}

fn invert3(m: &M3) -> Option<M3> {
    let d = determinant(m);
    if !(d.abs() > 1e-300) || !d.is_finite() {
        return None;
    }
    let (c0, c1, c2) = (cross(m[1], m[2]), cross(m[2], m[0]), cross(m[0], m[1]));
    let mut out = [[0.0; 3]; 3];
    for i in 0..3 {
        out[i][0] = c0[i] / d;
        out[i][1] = c1[i] / d;
        out[i][2] = c2[i] / d;
    }
    Some(out)
}

/// A camera: x' = r (x - c).
#[derive(Clone, Copy, Debug)]
pub struct Cam {
    pub r: M3,
    pub c: V3,
}

impl Default for Cam {
    fn default() -> Cam {
        Cam { r: identity(), c: [0.0; 3] }
    }
}

/// Where x is seen, in pixels from the middle; None behind the camera.
fn seen_at(cam: &Cam, x: V3, focal: f64) -> Option<(f64, f64)> {
    let p = times_v(&cam.r, sub(x, cam.c));
    if !(p[2] > 1e-9) {
        return None;
    }
    Some((focal * p[0] / p[2], focal * p[1] / p[2]))
}

/// Between two cameras, by `t` of the way.
fn between(a: &Cam, b: &Cam, t: f64) -> Cam {
    let w = turn_vector(&times_m(&b.r, &transposed(&a.r)));
    Cam { r: times_m(&turn_of(mul(w, t)), &a.r), c: add(mul(a.c, 1.0 - t), mul(b.c, t)) }
}

#[derive(Clone, Copy, Debug, Default)]
struct Sighting {
    /// Pixels from the middle.
    u: f64,
    v: f64,
}

/// Everything a solve goes by.
struct Shot<'a> {
    tracks: &'a [Track],
    frames: i32,
    middle: Pt,
    width: f64,
    tolerance: f64,
}

impl Shot<'_> {
    fn sees(&self, track: usize, frame: i32) -> bool {
        self.tracks[track].seen(frame)
    }

    fn at(&self, track: usize, frame: i32) -> Sighting {
        let p = self.tracks[track].place(frame);
        Sighting { u: p.0 - self.middle.0, v: p.1 - self.middle.1 }
    }
}

// ---- Two views ------------------------------------------------------------------------

/// The essential matrix of eight or more matches (b'^T E a' = 0, in rays at
/// depth 1), with two equal values and the third nought.
fn essential_of(a: &[V3], b: &[V3], used: &[usize]) -> Option<M3> {
    if used.len() < 8 {
        return None;
    }
    let mut ata = vec![0.0f64; 81];
    for &i in used {
        let (p, q) = (a[i], b[i]);
        let row = [q[0] * p[0], q[0] * p[1], q[0], q[1] * p[0], q[1] * p[1], q[1], p[0], p[1], 1.0];
        for r in 0..9 {
            for c in 0..9 {
                ata[r * 9 + c] += row[r] * row[c];
            }
        }
    }
    let x = least_vector(&ata, 9);
    let mut raw = [[0.0; 3]; 3];
    for r in 0..3 {
        for c in 0..3 {
            raw[r][c] = x[r * 3 + c];
        }
    }
    let (u, _, v) = svd3(&raw);
    let mut flat = [[0.0; 3]; 3];
    flat[0][0] = 1.0;
    flat[1][1] = 1.0;
    Some(times_m(&times_m(&u, &flat), &transposed(&v)))
}

/// How far b' lies from a's line through E, in rays at depth 1 (Sampson's).
fn line_distance(e: &M3, a: V3, b: V3) -> f64 {
    let ea = times_v(e, a);
    let eb = times_v(&transposed(e), b);
    let x = dot(b, ea);
    let d = ea[0] * ea[0] + ea[1] * ea[1] + eb[0] * eb[0] + eb[1] * eb[1];
    if d > 1e-300 {
        (x * x / d).sqrt()
    } else {
        1e9
    }
}

/// The four turns and steps an essential matrix stands for.
fn poses_of(e: &M3) -> [Cam; 4] {
    let (u, _, mut v) = svd3(e);
    if determinant(&v) < 0.0 {
        for c in [2usize, 0, 1] {
            let flipped = mul(column(&v, c), -1.0);
            set_column(&mut v, c, flipped);
        }
    }
    let w: M3 = [[0.0, -1.0, 0.0], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0]];
    let r1 = times_m(&times_m(&u, &w), &transposed(&v));
    let r2 = times_m(&times_m(&u, &transposed(&w)), &transposed(&v));
    let t = column(&u, 2);
    // x_b = r x_a + t: the camera stands at -r^T t.
    let rs = [r1, r2];
    let mut cams = [Cam::default(); 4];
    for i in 0..4 {
        let r = rs[i / 2];
        let step = if i % 2 == 1 { mul(t, -1.0) } else { t };
        cams[i] = Cam { r, c: mul(times_v(&transposed(&r), step), -1.0) };
    }
    cams
}

// ---- Points ---------------------------------------------------------------------------

/// The point seen at `seen` by `cams`, least squares on rays, then settled in
/// pixels, and how far it lies from where it was seen (root mean square).
/// None when it cannot be placed in front of them all.
fn place_point(cams: &[&Cam], seen: &[Sighting], focal: f64) -> Option<(V3, f64)> {
    if cams.len() < 2 {
        return None;
    }
    let mut ata = vec![0.0f64; 16];
    for (i, cam) in cams.iter().enumerate() {
        // P = [r | -r c]
        let t = mul(times_v(&cam.r, cam.c), -1.0);
        let mut p = [[0.0f64; 4]; 3];
        for r in 0..3 {
            for c in 0..3 {
                p[r][c] = cam.r[r][c];
            }
            p[r][3] = t[r];
        }
        let (x0, y0) = (seen[i].u / focal, seen[i].v / focal);
        let mut rows = [[0.0f64; 4]; 2];
        for c in 0..4 {
            rows[0][c] = x0 * p[2][c] - p[0][c];
            rows[1][c] = y0 * p[2][c] - p[1][c];
        }
        for row in &rows {
            for r in 0..4 {
                for c in 0..4 {
                    ata[r * 4 + c] += row[r] * row[c];
                }
            }
        }
    }
    let h = least_vector(&ata, 4);
    if !(h[3].abs() > 1e-12) {
        return None;
    }
    let mut x = [h[0] / h[3], h[1] / h[3], h[2] / h[3]];
    // Settled: Gauss-Newton on the pixels.
    for _ in 0..6 {
        let mut jtj = [[0.0f64; 3]; 3];
        let mut jtr = [0.0f64; 3];
        for (i, cam) in cams.iter().enumerate() {
            let p = times_v(&cam.r, sub(x, cam.c));
            if !(p[2] > 1e-9) {
                return None;
            }
            let iz = 1.0 / p[2];
            let (ru, rv) = (focal * p[0] * iz - seen[i].u, focal * p[1] * iz - seen[i].v);
            // d(u, v)/dp, then times r.
            let du = [focal * iz, 0.0, -focal * p[0] * iz * iz];
            let dv = [0.0, focal * iz, -focal * p[1] * iz * iz];
            let (mut ju, mut jv) = ([0.0f64; 3], [0.0f64; 3]);
            for c in 0..3 {
                for k in 0..3 {
                    ju[c] += du[k] * cam.r[k][c];
                    jv[c] += dv[k] * cam.r[k][c];
                }
            }
            for r in 0..3 {
                for c in 0..3 {
                    jtj[r][c] += ju[r] * ju[c] + jv[r] * jv[c];
                }
                jtr[r] += ju[r] * ru + jv[r] * rv;
            }
        }
        let Some(inverse) = invert3(&jtj) else { break };
        let step = mul(times_v(&inverse, jtr), -1.0);
        x = add(x, step);
        if length(step) < 1e-9 * (1.0 + length(x)) {
            break;
        }
    }
    let mut sum = 0.0;
    for (i, cam) in cams.iter().enumerate() {
        let (u, v) = seen_at(cam, x, focal)?;
        sum += (u - seen[i].u) * (u - seen[i].u) + (v - seen[i].v) * (v - seen[i].v);
    }
    let rms = (sum / cams.len() as f64).sqrt();
    (x[0].is_finite() && x[1].is_finite() && x[2].is_finite()).then_some((x, rms))
}

/// The widest angle, in degrees, at x between two of the cameras.
fn widest_angle(cams: &[&Cam], x: V3) -> f64 {
    let mut most = 0.0f64;
    for i in 0..cams.len() {
        for j in i + 1..cams.len() {
            let (a, b) = (sub(cams[i].c, x), sub(cams[j].c, x));
            let (la, lb) = (length(a), length(b));
            if la < 1e-12 || lb < 1e-12 {
                continue;
            }
            most = most.max((dot(a, b) / (la * lb)).clamp(-1.0, 1.0).acos() * 180.0 / PI);
        }
    }
    most
}

// ---- One camera on known points -------------------------------------------------------

fn huber_weight(e: f64, tolerance: f64) -> f64 {
    if e <= tolerance {
        1.0
    } else {
        tolerance / e
    }
}

/// The camera settled on points it sees (Gauss-Newton, sightings farther off
/// than `tolerance` counting less), from where it stands. With `turn_only` it
/// only turns. The root mean square error of the sightings within 3 tolerances.
fn settle_camera(cam: &mut Cam, points: &[V3], seen: &[Sighting], focal: f64, tolerance: f64, turn_only: bool, rounds: usize) -> f64 {
    let n = if turn_only { 3 } else { 6 };
    for _ in 0..rounds {
        let mut jtj = [[0.0f64; 6]; 6];
        let mut jtr = [0.0f64; 6];
        let mut used = 0;
        for i in 0..points.len() {
            let p = times_v(&cam.r, sub(points[i], cam.c));
            if !(p[2] > 1e-9) {
                continue;
            }
            let iz = 1.0 / p[2];
            let (ru, rv) = (focal * p[0] * iz - seen[i].u, focal * p[1] * iz - seen[i].v);
            let w = huber_weight(ru.hypot(rv), tolerance);
            let du = [focal * iz, 0.0, -focal * p[0] * iz * iz];
            let dv = [0.0, focal * iz, -focal * p[1] * iz * iz];
            // dp/dw = -[p]x; dp/dc = -r.
            let dpw: M3 = [[0.0, p[2], -p[1]], [-p[2], 0.0, p[0]], [p[1], -p[0], 0.0]];
            let (mut ju, mut jv) = ([0.0f64; 6], [0.0f64; 6]);
            for c in 0..3 {
                ju[c] = du[0] * dpw[0][c] + du[1] * dpw[1][c] + du[2] * dpw[2][c];
                jv[c] = dv[0] * dpw[0][c] + dv[1] * dpw[1][c] + dv[2] * dpw[2][c];
                ju[c + 3] = -(du[0] * cam.r[0][c] + du[1] * cam.r[1][c] + du[2] * cam.r[2][c]);
                jv[c + 3] = -(dv[0] * cam.r[0][c] + dv[1] * cam.r[1][c] + dv[2] * cam.r[2][c]);
            }
            for r in 0..n {
                for c in 0..n {
                    jtj[r][c] += w * (ju[r] * ju[c] + jv[r] * jv[c]);
                }
                jtr[r] += w * (ju[r] * ru + jv[r] * rv);
            }
            used += 1;
        }
        if used < if turn_only { 2 } else { 4 } {
            break;
        }
        let mut a = vec![0.0f64; n * n];
        let mut b = vec![0.0f64; n];
        for r in 0..n {
            for c in 0..n {
                a[r * n + c] = jtj[r][c];
            }
            a[r * n + r] *= 1.0 + 1e-9;
            b[r] = -jtr[r];
        }
        if !cholesky_solve(&mut a, n, &mut b) {
            break;
        }
        cam.r = times_m(&turn_of([b[0], b[1], b[2]]), &cam.r);
        if !turn_only {
            cam.c = add(cam.c, [b[3], b[4], b[5]]);
        }
        let step: f64 = b.iter().map(|x| x * x).sum();
        if step < 1e-18 {
            break;
        }
    }
    let (mut sum, mut count) = (0.0f64, 0usize);
    for i in 0..points.len() {
        let Some((u, v)) = seen_at(cam, points[i], focal) else { continue };
        let e = (u - seen[i].u).hypot(v - seen[i].v);
        if e > 3.0 * tolerance {
            continue;
        }
        sum += e * e;
        count += 1;
    }
    if count > 0 {
        (sum / count as f64).sqrt()
    } else {
        1e9
    }
}

/// The camera from six or more points it sees, by least squares on its 3 by
/// 4 matrix, the points first brought round their middle.
fn camera_from_points(points: &[V3], seen: &[Sighting], used: &[usize], focal: f64) -> Option<Cam> {
    if used.len() < 6 {
        return None;
    }
    let mut middle = [0.0; 3];
    for &i in used {
        middle = add(middle, points[i]);
    }
    middle = mul(middle, 1.0 / used.len() as f64);
    let mut spread = 0.0;
    for &i in used {
        spread += length(sub(points[i], middle));
    }
    spread /= used.len() as f64;
    if !(spread > 1e-12) {
        return None;
    }
    let s = 3.0f64.sqrt() / spread;
    let mut ata = vec![0.0f64; 144];
    for &i in used {
        let x = mul(sub(points[i], middle), s);
        let (u, v) = (seen[i].u / focal, seen[i].v / focal);
        let r0 = [x[0], x[1], x[2], 1.0, 0.0, 0.0, 0.0, 0.0, -u * x[0], -u * x[1], -u * x[2], -u];
        let r1 = [0.0, 0.0, 0.0, 0.0, x[0], x[1], x[2], 1.0, -v * x[0], -v * x[1], -v * x[2], -v];
        for r in 0..12 {
            for c in 0..12 {
                ata[r * 12 + c] += r0[r] * r0[c] + r1[r] * r1[c];
            }
        }
    }
    let p = least_vector(&ata, 12);
    let mut m = [[0.0; 3]; 3];
    let mut t = [0.0; 3];
    for r in 0..3 {
        for c in 0..3 {
            m[r][c] = p[r * 4 + c];
        }
        t[r] = p[r * 4 + 3];
    }
    if determinant(&m) < 0.0 {
        for row in &mut m {
            for x in row.iter_mut() {
                *x = -*x;
            }
        }
        t = mul(t, -1.0);
    }
    let (_, sv, _) = svd3(&m);
    let scale = (sv[0] + sv[1] + sv[2]) / 3.0;
    if !(scale > 1e-300) {
        return None;
    }
    let r = nearest_turn(&m);
    t = mul(t, 1.0 / scale);
    // x' = r (x - middle) s + t = s (r (x - (middle - r^T t / s)))
    let c = sub(middle, mul(times_v(&transposed(&r), t), 1.0 / s));
    Some(Cam { r, c })
}

// ---- Settling everything together ----------------------------------------------------

#[derive(Clone, Copy, Debug)]
struct Mark {
    cam: usize,
    point: usize,
    at: Sighting,
}

fn huber_cost(e: f64, tolerance: f64) -> f64 {
    if e <= tolerance {
        e * e
    } else {
        2.0 * tolerance * e - tolerance * tolerance
    }
}

/// Cameras, points and (when `focal_free`) the focal settled together,
/// Levenberg-Marquardt over the cameras with the points taken out first
/// (Schur's complement). `held` stays where it is; with `measure` >= 0 the
/// distance from it to `measure` stays 1 (the size of a solve is its own
/// choice). `turn_only`: every camera stands at nought and only turns, the
/// points kept at distance 1. Returns the root mean square error.
#[allow(clippy::too_many_arguments)]
fn settle_all(cams: &mut Vec<Cam>, points: &mut Vec<V3>, focal: &mut f64, marks: &[Mark], held: i32, measure: i32, focal_free: bool, turn_only: bool, tolerance: f64, rounds: usize) -> f64 {
    let per = if turn_only { 3 } else { 6 };
    let mut offset = vec![-1i32; cams.len()];
    let mut n = 0usize;
    for c in 0..cams.len() {
        if c as i32 != held {
            offset[c] = n as i32;
            n += per;
        }
    }
    let focal_at: i32 = if focal_free {
        n += 1;
        (n - 1) as i32
    } else {
        -1
    };
    let mut by_point: Vec<Vec<usize>> = vec![Vec::new(); points.len()];
    for (i, m) in marks.iter().enumerate() {
        by_point[m.point].push(i);
    }
    let cost = |cs: &[Cam], ps: &[V3], f: f64| -> f64 {
        let mut sum = 0.0;
        for m in marks {
            match seen_at(&cs[m.cam], ps[m.point], f) {
                None => sum += 100.0 * tolerance * tolerance,
                Some((u, v)) => sum += huber_cost((u - m.at.u).hypot(v - m.at.v), tolerance),
            }
        }
        sum
    };
    let mut now = cost(cams, points, *focal);
    let mut lambda = 1e-3f64;
    let k = per + 1;
    let mut e = vec![0.0f64; marks.len() * k * 3];
    let mut index = vec![[0i32; 7]; marks.len()];
    let mut round = 0;
    while round < rounds {
        round += 1;
        let mut b = vec![0.0f64; n * n];
        let mut g = vec![0.0f64; n];
        let mut c = vec![[[0.0f64; 3]; 3]; points.len()];
        let mut gp = vec![[0.0f64; 3]; points.len()];
        let mut live = vec![false; marks.len()];
        for (i, m) in marks.iter().enumerate() {
            let cam = &cams[m.cam];
            let p = times_v(&cam.r, sub(points[m.point], cam.c));
            if !(p[2] > 1e-9) {
                continue;
            }
            live[i] = true;
            let iz = 1.0 / p[2];
            let (ru, rv) = (*focal * p[0] * iz - m.at.u, *focal * p[1] * iz - m.at.v);
            let w = huber_weight(ru.hypot(rv), tolerance);
            let du = [*focal * iz, 0.0, -*focal * p[0] * iz * iz];
            let dv = [0.0, *focal * iz, -*focal * p[1] * iz * iz];
            let dpw: M3 = [[0.0, p[2], -p[1]], [-p[2], 0.0, p[0]], [p[1], -p[0], 0.0]];
            let (mut ju, mut jv) = ([0.0f64; 7], [0.0f64; 7]);
            for a in 0..3 {
                ju[a] = du[0] * dpw[0][a] + du[1] * dpw[1][a] + du[2] * dpw[2][a];
                jv[a] = dv[0] * dpw[0][a] + dv[1] * dpw[1][a] + dv[2] * dpw[2][a];
                if !turn_only {
                    ju[a + 3] = -(du[0] * cam.r[0][a] + du[1] * cam.r[1][a] + du[2] * cam.r[2][a]);
                    jv[a + 3] = -(dv[0] * cam.r[0][a] + dv[1] * cam.r[1][a] + dv[2] * cam.r[2][a]);
                }
            }
            ju[per] = p[0] * iz;
            jv[per] = p[1] * iz;
            // dp/dx = r.
            let (mut pu, mut pv) = ([0.0f64; 3], [0.0f64; 3]);
            for a in 0..3 {
                pu[a] = du[0] * cam.r[0][a] + du[1] * cam.r[1][a] + du[2] * cam.r[2][a];
                pv[a] = dv[0] * cam.r[0][a] + dv[1] * cam.r[1][a] + dv[2] * cam.r[2][a];
            }
            let at = &mut index[i];
            for a in 0..per {
                at[a] = if offset[m.cam] >= 0 { offset[m.cam] + a as i32 } else { -1 };
            }
            at[per] = focal_at;
            let at = *at;
            for a in 0..k {
                if at[a] < 0 {
                    continue;
                }
                for bb in 0..k {
                    if at[bb] >= 0 {
                        b[at[a] as usize * n + at[bb] as usize] += w * (ju[a] * ju[bb] + jv[a] * jv[bb]);
                    }
                }
                g[at[a] as usize] += w * (ju[a] * ru + jv[a] * rv);
            }
            let cp = &mut c[m.point];
            for r in 0..3 {
                for cc in 0..3 {
                    cp[r][cc] += w * (pu[r] * pu[cc] + pv[r] * pv[cc]);
                }
                gp[m.point][r] += w * (pu[r] * ru + pv[r] * rv);
            }
            let ei = &mut e[i * k * 3..(i + 1) * k * 3];
            for a in 0..k {
                for r in 0..3 {
                    ei[a * 3 + r] = w * (ju[a] * pu[r] + jv[a] * pv[r]);
                }
            }
        }
        let mut better = false;
        let mut finished = false;
        let mut attempt = 0;
        while attempt < 10 && !better {
            attempt += 1;
            let mut s = b.clone();
            let mut rhs = vec![0.0f64; n];
            for i in 0..n {
                s[i * n + i] = b[i * n + i] * (1.0 + lambda) + 1e-12;
                rhs[i] = -g[i];
            }
            let mut inverse = vec![[[0.0f64; 3]; 3]; points.len()];
            let mut solid = vec![false; points.len()];
            for p in 0..points.len() {
                if by_point[p].is_empty() {
                    continue;
                }
                let mut cp = c[p];
                for r in 0..3 {
                    cp[r][r] = cp[r][r] * (1.0 + lambda) + 1e-12;
                }
                let Some(inv) = invert3(&cp) else { continue };
                inverse[p] = inv;
                solid[p] = true;
                let list = &by_point[p];
                // F = E C^-1 for each of its marks, then S -= F E^T and rhs += F gp.
                let mut f = vec![0.0f64; list.len() * k * 3];
                for (a, &ma) in list.iter().enumerate() {
                    if !live[ma] {
                        continue;
                    }
                    let ea = &e[ma * k * 3..(ma + 1) * k * 3];
                    for r in 0..k {
                        for cc in 0..3 {
                            let mut x = 0.0;
                            for m in 0..3 {
                                x += ea[r * 3 + m] * inv[m][cc];
                            }
                            f[a * k * 3 + r * 3 + cc] = x;
                        }
                    }
                }
                for (a, &ma) in list.iter().enumerate() {
                    if !live[ma] {
                        continue;
                    }
                    let ia = index[ma];
                    let fa = &f[a * k * 3..(a + 1) * k * 3];
                    for r in 0..k {
                        if ia[r] < 0 {
                            continue;
                        }
                        let mut x = 0.0;
                        for m in 0..3 {
                            x += fa[r * 3 + m] * gp[p][m];
                        }
                        rhs[ia[r] as usize] += x;
                    }
                    for &mb in list.iter() {
                        if !live[mb] {
                            continue;
                        }
                        let ib = index[mb];
                        let eb = &e[mb * k * 3..(mb + 1) * k * 3];
                        for r in 0..k {
                            if ia[r] < 0 {
                                continue;
                            }
                            for cc in 0..k {
                                if ib[cc] < 0 {
                                    continue;
                                }
                                let mut x = 0.0;
                                for m in 0..3 {
                                    x += fa[r * 3 + m] * eb[cc * 3 + m];
                                }
                                s[ia[r] as usize * n + ib[cc] as usize] -= x;
                            }
                        }
                    }
                }
            }
            if !cholesky_solve(&mut s, n, &mut rhs) {
                lambda *= 10.0;
                continue;
            }
            let mut try_cams = cams.clone();
            let mut try_points = points.clone();
            let mut try_focal = *focal;
            for cam in 0..cams.len() {
                if offset[cam] < 0 {
                    continue;
                }
                let d = &rhs[offset[cam] as usize..];
                try_cams[cam].r = times_m(&turn_of([d[0], d[1], d[2]]), &cams[cam].r);
                if !turn_only {
                    try_cams[cam].c = add(cams[cam].c, [d[3], d[4], d[5]]);
                }
            }
            if focal_at >= 0 {
                try_focal = *focal + rhs[focal_at as usize];
            }
            if !(try_focal > 1.0) {
                lambda *= 10.0;
                continue;
            }
            for p in 0..points.len() {
                if !solid[p] {
                    continue;
                }
                let mut r = gp[p];
                for &a in &by_point[p] {
                    if !live[a] {
                        continue;
                    }
                    let ia = index[a];
                    let ea = &e[a * k * 3..(a + 1) * k * 3];
                    for q in 0..k {
                        if ia[q] >= 0 {
                            for m in 0..3 {
                                r[m] += ea[q * 3 + m] * rhs[ia[q] as usize];
                            }
                        }
                    }
                }
                try_points[p] = add(points[p], mul(times_v(&inverse[p], r), -1.0));
            }
            // Kept to its size: the measure camera at distance 1, or every point at 1.
            if turn_only {
                for x in try_points.iter_mut() {
                    let l = length(*x);
                    if l > 1e-12 {
                        *x = mul(*x, 1.0 / l);
                    }
                }
            } else if measure >= 0 && held >= 0 {
                let origin = try_cams[held as usize].c;
                let l = length(sub(try_cams[measure as usize].c, origin));
                if l > 1e-12 {
                    for cam in try_cams.iter_mut() {
                        cam.c = add(origin, mul(sub(cam.c, origin), 1.0 / l));
                    }
                    for x in try_points.iter_mut() {
                        *x = add(origin, mul(sub(*x, origin), 1.0 / l));
                    }
                }
            }
            let next = cost(&try_cams, &try_points, try_focal);
            if next < now {
                let tiny = now - next < 1e-9 * now;
                *cams = try_cams;
                *points = try_points;
                *focal = try_focal;
                now = next;
                lambda = 1e-9f64.max(lambda / 3.0);
                better = true;
                if tiny {
                    finished = true;
                }
            } else {
                lambda *= 5.0;
            }
        }
        if !better || finished {
            break;
        }
    }
    let (mut sum, mut count) = (0.0f64, 0usize);
    for m in marks {
        let Some((u, v)) = seen_at(&cams[m.cam], points[m.point], *focal) else { continue };
        sum += (u - m.at.u) * (u - m.at.u) + (v - m.at.v) * (v - m.at.v);
        count += 1;
    }
    if count > 0 {
        (sum / count as f64).sqrt()
    } else {
        1e9
    }
}

// ---- The keyframes ----------------------------------------------------------------------

/// Frames far enough apart to settle together: the next one where the corners
/// have moved a twentieth of the picture, or half of them are gone.
fn key_frames(shot: &Shot) -> Vec<i32> {
    let tracks = shot.tracks;
    let mut keys: Vec<i32> = Vec::new();
    let mut last_key = -1i32;
    for f in 0..shot.frames {
        let here = tracks.iter().filter(|t| t.seen(f)).count();
        if here < 8 {
            continue;
        }
        if last_key < 0 {
            keys.push(f);
            last_key = f;
            continue;
        }
        let (mut both, mut before) = (0i32, 0i32);
        let mut moved: Vec<f64> = Vec::new();
        for t in tracks {
            if !t.seen(last_key) {
                continue;
            }
            before += 1;
            if !t.seen(f) {
                continue;
            }
            both += 1;
            let (a, b) = (t.place(last_key), t.place(f));
            moved.push((a.0 - b.0).hypot(a.1 - b.1));
        }
        let mut median = 0.0;
        if !moved.is_empty() {
            moved.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
            median = moved[moved.len() / 2];
        }
        if median > shot.width / 20.0 || both < 16.max(before / 2) || f - last_key >= 24 {
            // The frame before, when this one already went too far.
            let pick = if both < 16 && f - 1 > last_key { f - 1 } else { f };
            keys.push(pick);
            last_key = pick;
        }
    }
    if let Some(&last) = keys.last() {
        if last != shot.frames - 1 {
            let here = tracks.iter().filter(|t| t.seen(shot.frames - 1)).count();
            if here >= 8 {
                keys.push(shot.frames - 1);
            }
        }
    }
    keys
}

#[derive(Clone)]
struct KeySolve {
    focal: f64,
    keys: Vec<i32>,
    cams: Vec<Cam>,
    /// 0 not, 1 yes, 2 tried and could not be hung.
    registered: Vec<u8>,
    /// One for each track.
    points: Vec<V3>,
    placed: Vec<bool>,
    /// (track, key) sightings set aside.
    bad: BTreeSet<(i32, i32)>,
    turn_only: bool,
    held: i32,
    measure: i32,
    error: f64,
}

impl Default for KeySolve {
    fn default() -> KeySolve {
        KeySolve { focal: 0.0, keys: Vec::new(), cams: Vec::new(), registered: Vec::new(), points: Vec::new(), placed: Vec::new(), bad: BTreeSet::new(), turn_only: false, held: -1, measure: -1, error: 1e9 }
    }
}

/// The marks of the placed tracks seen by the registered keys, and the point
/// number each placed track has.
fn marks_of(shot: &Shot, s: &KeySolve) -> (Vec<Mark>, Vec<i32>) {
    let mut marks = Vec::new();
    let mut point_of = vec![-1i32; shot.tracks.len()];
    let mut next = 0;
    for t in 0..shot.tracks.len() {
        if !s.placed[t] {
            continue;
        }
        point_of[t] = next;
        next += 1;
    }
    for t in 0..shot.tracks.len() {
        if point_of[t] < 0 {
            continue;
        }
        for k in 0..s.keys.len() {
            if s.registered[k] == 0 || !shot.sees(t, s.keys[k]) || s.bad.contains(&(t as i32, k as i32)) {
                continue;
            }
            marks.push(Mark { cam: k, point: point_of[t] as usize, at: shot.at(t, s.keys[k]) });
        }
    }
    (marks, point_of)
}

/// Every camera and point settled together; sightings far off set aside.
fn settle_keys(shot: &Shot, s: &mut KeySolve, focal_free: bool, rounds: usize) {
    for _ in 0..2 {
        let (marks, point_of) = marks_of(shot, s);
        let mut points: Vec<V3> = Vec::new();
        let mut track_of: Vec<usize> = Vec::new();
        for t in 0..point_of.len() {
            if point_of[t] >= 0 {
                points.push(s.points[t]);
                track_of.push(t);
            }
        }
        // Unregistered cameras are in the list but have no marks: held by their own nothing.
        let measure = if s.turn_only { -1 } else { s.measure };
        s.error = settle_all(&mut s.cams, &mut points, &mut s.focal, &marks, s.held, measure, focal_free, s.turn_only, shot.tolerance, rounds);
        for i in 0..points.len() {
            s.points[track_of[i]] = points[i];
        }
        // Far-off sightings, and points seen by too few once they are gone.
        let mut removed = false;
        for m in &marks {
            let track = track_of[m.point];
            let off = match seen_at(&s.cams[m.cam], points[m.point], s.focal) {
                None => true,
                Some((u, v)) => (u - m.at.u).hypot(v - m.at.v) > 3.0 * shot.tolerance,
            };
            if off {
                s.bad.insert((track as i32, m.cam as i32));
                removed = true;
            }
        }
        for t in 0..s.placed.len() {
            if !s.placed[t] {
                continue;
            }
            let seen = (0..s.keys.len()).filter(|&k| s.registered[k] != 0 && shot.sees(t, s.keys[k]) && !s.bad.contains(&(t as i32, k as i32))).count();
            if seen < 2 {
                s.placed[t] = false;
                removed = true;
            }
        }
        if !removed {
            break;
        }
    }
}

/// Points for tracks seen by two or more registered keys and not placed yet.
fn place_new_points(shot: &Shot, s: &mut KeySolve) -> usize {
    let mut added = 0;
    for t in 0..shot.tracks.len() {
        if s.placed[t] {
            continue;
        }
        let mut cams: Vec<Cam> = Vec::new();
        let mut seen: Vec<Sighting> = Vec::new();
        for k in 0..s.keys.len() {
            if s.registered[k] == 0 || !shot.sees(t, s.keys[k]) || s.bad.contains(&(t as i32, k as i32)) {
                continue;
            }
            cams.push(s.cams[k]);
            seen.push(shot.at(t, s.keys[k]));
        }
        if cams.len() < 2 {
            continue;
        }
        let refs: Vec<&Cam> = cams.iter().collect();
        let (x, rms);
        if s.turn_only {
            // Its direction, the rays turned back to the world and averaged.
            let mut sum = [0.0; 3];
            for i in 0..cams.len() {
                let ray = [seen[i].u, seen[i].v, s.focal];
                let ray = mul(ray, 1.0 / length(ray));
                sum = add(sum, times_v(&transposed(&cams[i].r), ray));
            }
            if length(sum) < 1e-12 {
                continue;
            }
            x = mul(sum, 1.0 / length(sum));
            let mut total = 0.0;
            for i in 0..cams.len() {
                match seen_at(&cams[i], x, s.focal) {
                    None => {
                        total = 1e18;
                        break;
                    }
                    Some((u, v)) => total += (u - seen[i].u) * (u - seen[i].u) + (v - seen[i].v) * (v - seen[i].v),
                }
            }
            rms = (total / cams.len() as f64).sqrt();
        } else {
            let Some((px, r)) = place_point(&refs, &seen, s.focal) else { continue };
            x = px;
            rms = r;
            if widest_angle(&refs, x) < 1.0 {
                continue;
            }
        }
        if rms > 2.0 * shot.tolerance {
            continue;
        }
        s.points[t] = x;
        s.placed[t] = true;
        added += 1;
    }
    added
}

/// A small random generator (std::mt19937), for the samples a start is
/// searched with.
struct Mt {
    s: [u32; 624],
    i: usize,
}

impl Mt {
    fn new(seed: u32) -> Mt {
        let mut s = [0u32; 624];
        s[0] = seed;
        for i in 1..624 {
            s[i] = 1812433253u32.wrapping_mul(s[i - 1] ^ (s[i - 1] >> 30)).wrapping_add(i as u32);
        }
        Mt { s, i: 624 }
    }

    fn next(&mut self) -> u32 {
        if self.i >= 624 {
            for k in 0..624 {
                let y = (self.s[k] & 0x8000_0000) | (self.s[(k + 1) % 624] & 0x7fff_ffff);
                self.s[k] = self.s[(k + 397) % 624] ^ (y >> 1) ^ if y & 1 != 0 { 0x9908_b0df } else { 0 };
            }
            self.i = 0;
        }
        let mut y = self.s[self.i];
        self.i += 1;
        y ^= y >> 11;
        y ^= (y << 7) & 0x9d2c_5680;
        y ^= (y << 15) & 0xefc6_0000;
        y ^= y >> 18;
        y
    }

    /// A number from 0 up to but not including `n`.
    fn below(&mut self, n: usize) -> usize {
        ((u64::from(self.next()) * n as u64) >> 32) as usize
    }
}

/// The key `k` hung on the points it sees, from `start`.
fn register_key(shot: &Shot, s: &mut KeySolve, k: usize, start: &Cam) -> bool {
    let mut points: Vec<V3> = Vec::new();
    let mut seen: Vec<Sighting> = Vec::new();
    let mut tracks: Vec<usize> = Vec::new();
    for t in 0..shot.tracks.len() {
        if !s.placed[t] || !shot.sees(t, s.keys[k]) {
            continue;
        }
        points.push(s.points[t]);
        seen.push(shot.at(t, s.keys[k]));
        tracks.push(t);
    }
    if points.len() < if s.turn_only { 4 } else { 8 } {
        return false;
    }
    let mut cam = *start;
    let mut error = settle_camera(&mut cam, &points, &seen, s.focal, shot.tolerance, s.turn_only, 15);
    let inliers = |c: &Cam| -> usize {
        (0..points.len()).filter(|&i| seen_at(c, points[i], s.focal).is_some_and(|(u, v)| (u - seen[i].u).hypot(v - seen[i].v) < 3.0 * shot.tolerance)).count()
    };
    let mut good = inliers(&cam);
    if !s.turn_only && (good < points.len() * 6 / 10 || error > 2.0 * shot.tolerance) {
        // From nothing: six points at a time.
        let mut random = Mt::new(1234 + k as u32);
        for _ in 0..120 {
            let mut used: Vec<usize> = Vec::new();
            while used.len() < 6 {
                let i = random.below(points.len());
                if !used.contains(&i) {
                    used.push(i);
                }
            }
            let Some(trial) = camera_from_points(&points, &seen, &used, s.focal) else { continue };
            let n = inliers(&trial);
            if n > good {
                let mut settled = trial;
                let e = settle_camera(&mut settled, &points, &seen, s.focal, shot.tolerance, false, 15);
                let m = inliers(&settled);
                if m > good {
                    cam = settled;
                    good = m;
                    error = e;
                }
            }
        }
    }
    if good < if s.turn_only { 4 } else { 8 } || good < points.len() / 2 || error > 3.0 * shot.tolerance {
        return false;
    }
    s.cams[k] = cam;
    s.registered[k] = 1;
    for i in 0..points.len() {
        let off = match seen_at(&cam, points[i], s.focal) {
            None => true,
            Some((u, v)) => (u - seen[i].u).hypot(v - seen[i].v) > 3.0 * shot.tolerance,
        };
        if off {
            s.bad.insert((tracks[i] as i32, k as i32));
        }
    }
    true
}

/// The two keys that see depth best, and the points between them; false when
/// no two do (the camera only turns).
fn start_pair(shot: &Shot, s: &mut KeySolve) -> bool {
    let count = s.keys.len();
    let mut best_score = 0usize;
    let mut best = KeySolve::default();
    for a in 0..count.min(6) {
        let mut tried = 0;
        let mut b = a + 1;
        while b < count && tried < 10 {
            let this_b = b;
            b += 1;
            let common: Vec<usize> = (0..shot.tracks.len()).filter(|&t| shot.sees(t, s.keys[a]) && shot.sees(t, s.keys[this_b])).collect();
            if common.len() < 24 {
                break;
            }
            tried += 1;
            let (mut ra, mut rb): (Vec<V3>, Vec<V3>) = (Vec::new(), Vec::new());
            for &t in &common {
                let (p, q) = (shot.at(t, s.keys[a]), shot.at(t, s.keys[this_b]));
                ra.push([p.u / s.focal, p.v / s.focal, 1.0]);
                rb.push([q.u / s.focal, q.v / s.focal, 1.0]);
            }
            // Eight at a time, the essential matrix most of them agree with.
            let limit = 1.5 * shot.tolerance / s.focal;
            let mut random = Mt::new(777 + (a * 131 + this_b) as u32);
            let mut best_in: Vec<usize> = Vec::new();
            for _ in 0..200 {
                let mut used: Vec<usize> = Vec::new();
                while used.len() < 8 {
                    let i = random.below(common.len());
                    if !used.contains(&i) {
                        used.push(i);
                    }
                }
                let Some(e) = essential_of(&ra, &rb, &used) else { continue };
                let inside: Vec<usize> = (0..common.len()).filter(|&i| line_distance(&e, ra[i], rb[i]) < limit).collect();
                if inside.len() > best_in.len() {
                    best_in = inside;
                }
            }
            if best_in.len() < 16 {
                continue;
            }
            let Some(e) = essential_of(&ra, &rb, &best_in) else { continue };
            let options = poses_of(&e);
            let first = Cam::default();
            for second in options {
                let mut trial = KeySolve { focal: s.focal, keys: s.keys.clone(), cams: vec![Cam::default(); s.keys.len()], registered: vec![0; s.keys.len()], points: vec![[0.0; 3]; shot.tracks.len()], placed: vec![false; shot.tracks.len()], ..KeySolve::default() };
                trial.cams[a] = first;
                trial.cams[this_b] = second;
                trial.registered[a] = 1;
                trial.registered[this_b] = 1;
                let mut score = 0usize;
                for &i in &best_in {
                    let t = common[i];
                    let cams = [&trial.cams[a], &trial.cams[this_b]];
                    let seen = [shot.at(t, s.keys[a]), shot.at(t, s.keys[this_b])];
                    let Some((x, rms)) = place_point(&cams, &seen, s.focal) else { continue };
                    if rms > 2.0 * shot.tolerance {
                        continue;
                    }
                    let widest = widest_angle(&cams, x);
                    trial.points[t] = x;
                    trial.placed[t] = true;
                    if widest >= 1.0 {
                        score += 1;
                    }
                }
                if score > best_score {
                    best_score = score;
                    trial.held = a as i32;
                    trial.measure = this_b as i32;
                    best = trial;
                }
            }
        }
    }
    if best_score < 20 {
        return false;
    }
    *s = best;
    true
}

/// A camera that only turns: each key's turn from the one before, then the
/// points as directions.
fn start_turning(shot: &Shot, s: &mut KeySolve) -> bool {
    s.turn_only = true;
    s.cams = vec![Cam::default(); s.keys.len()];
    s.registered = vec![0; s.keys.len()];
    s.points = vec![[0.0; 3]; shot.tracks.len()];
    s.placed = vec![false; shot.tracks.len()];
    s.held = 0;
    s.registered[0] = 1;
    for k in 1..s.keys.len() {
        let (mut from, mut to): (Vec<V3>, Vec<V3>) = (Vec::new(), Vec::new());
        for t in 0..shot.tracks.len() {
            if !shot.sees(t, s.keys[k - 1]) || !shot.sees(t, s.keys[k]) {
                continue;
            }
            let (p, q) = (shot.at(t, s.keys[k - 1]), shot.at(t, s.keys[k]));
            let (a, b) = ([p.u, p.v, s.focal], [q.u, q.v, s.focal]);
            from.push(mul(a, 1.0 / length(a)));
            to.push(mul(b, 1.0 / length(b)));
        }
        if from.len() < 4 {
            break;
        }
        // The turn taking `from` to `to` (Kabsch), sightings far off counting less.
        let mut weight = vec![1.0f64; from.len()];
        let mut turn = identity();
        for _ in 0..4 {
            let mut h = [[0.0; 3]; 3];
            for i in 0..from.len() {
                for r in 0..3 {
                    for c in 0..3 {
                        h[r][c] += weight[i] * to[i][r] * from[i][c];
                    }
                }
            }
            turn = nearest_turn(&h);
            for i in 0..from.len() {
                let e = length(sub(times_v(&turn, from[i]), to[i])) * s.focal;
                weight[i] = huber_weight(e, shot.tolerance);
            }
        }
        s.cams[k].r = times_m(&turn, &s.cams[k - 1].r);
        s.registered[k] = 1;
    }
    place_new_points(shot, s);
    true
}

/// The keys solved with a focal; false when it falls apart.
fn solve_keys(shot: &Shot, keys: &[i32], focal: f64, allow_turning: bool) -> Option<KeySolve> {
    let mut s = KeySolve { focal, keys: keys.to_vec(), cams: vec![Cam::default(); keys.len()], ..KeySolve::default() };
    // The pair's search starts from the key list and the focal, and wants the rest sized.
    s.registered = vec![0; keys.len()];
    s.points = vec![[0.0; 3]; shot.tracks.len()];
    s.placed = vec![false; shot.tracks.len()];
    if !start_pair(shot, &mut s) {
        if !allow_turning {
            return None;
        }
        s = KeySolve { focal, keys: keys.to_vec(), ..KeySolve::default() };
        start_turning(shot, &mut s);
        settle_keys(shot, &mut s, false, 12);
        return (s.error < 1e8).then_some(s);
    }
    settle_keys(shot, &mut s, false, 10);
    // The others, one at a time, each next to one already hung.
    loop {
        let (mut best_key, mut best_seen) = (-1i32, 0usize);
        for k in 0..keys.len() {
            if s.registered[k] != 0 {
                continue;
            }
            let beside = (k > 0 && s.registered[k - 1] == 1) || (k + 1 < keys.len() && s.registered[k + 1] == 1);
            if !beside {
                continue;
            }
            let seen = (0..shot.tracks.len()).filter(|&t| s.placed[t] && shot.sees(t, keys[k])).count();
            if seen > best_seen {
                best_seen = seen;
                best_key = k as i32;
            }
        }
        if best_key < 0 {
            break;
        }
        let k = best_key as usize;
        let left = k > 0 && s.registered[k - 1] == 1;
        let right = k + 1 < keys.len() && s.registered[k + 1] == 1;
        let start = if left && right {
            between(&s.cams[k - 1], &s.cams[k + 1], 0.5)
        } else if left {
            s.cams[k - 1]
        } else {
            s.cams[k + 1]
        };
        if !register_key(shot, &mut s, k, &start) {
            // Cannot be hung: everything past it on that side stays unsolved.
            s.registered[k] = 2;
            continue;
        }
        place_new_points(shot, &mut s);
        settle_keys(shot, &mut s, false, 6);
    }
    for r in s.registered.iter_mut() {
        if *r == 2 {
            *r = 0;
        }
    }
    settle_keys(shot, &mut s, false, 20);
    (s.error < 1e8).then_some(s)
}

/// solveCamera: the lens, the camera's path and the points in space of a shot
/// whose corners were followed (`tracks`, over `frames` pictures of `size`).
/// An error saying why when the shot cannot be solved: too few corners
/// followed long enough. `progress` (0 to 1) may stop it by returning false.
pub fn solve_camera(tracks: &[Track], frames: i32, size: (i32, i32), options: &Options, progress: &mut dyn FnMut(f64) -> bool) -> Result<Solution, String> {
    let mut out = Solution { size, ..Solution::default() };
    if frames < 2 || size.0 <= 0 || size.1 <= 0 {
        return Err("The shot has no pictures to solve.".into());
    }
    // Only corners followed over three frames or more.
    let kept: Vec<Track> = tracks.iter().filter(|t| t.at.len() >= 3).cloned().collect();
    if kept.len() < 24 {
        return Err("Too few points could be followed through the shot: it needs detail that stays in view.".into());
    }
    let shot = Shot { tracks: &kept, frames, middle: (f64::from(size.0) / 2.0, f64::from(size.1) / 2.0), width: f64::from(size.0), tolerance: options.tolerance.max(0.25) };
    let keys = key_frames(&shot);
    if keys.len() < 2 {
        return Err("The shot is too short, or the points are lost too soon.".into());
    }
    // The lens: as given, or the angle of view that fits best.
    let focals: Vec<f64> = if options.focal > 0.0 { vec![options.focal] } else { [30.0, 40.0, 50.0, 60.0, 70.0, 85.0].iter().map(|degrees| f64::from(size.0) / 2.0 / (degrees * PI / 360.0).tan()).collect() };
    let mut best: Option<KeySolve> = None;
    for (i, &focal) in focals.iter().enumerate() {
        if !progress(0.6 * i as f64 / focals.len() as f64) {
            return Err("Stopped.".into());
        }
        let Some(s) = solve_keys(&shot, &keys, focal, true) else { continue };
        let registered = s.registered.iter().filter(|&&r| r != 0).count();
        // More frames solved first, then the smaller error.
        let better = match &best {
            None => true,
            Some(b) => {
                let best_registered = b.registered.iter().filter(|&&r| r != 0).count();
                registered > best_registered || (registered == best_registered && s.error < b.error)
            }
        };
        if better {
            best = Some(s);
        }
    }
    let Some(mut best) = best else { return Err("The shot could not be solved: the points do not agree on one camera.".into()) };
    // The lens settled with the rest, when it was not given.
    if options.focal <= 0.0 {
        settle_keys(&shot, &mut best, true, 30);
    }
    if !progress(0.7) {
        return Err("Stopped.".into());
    }
    // Every frame on the points.
    out.focal = best.focal;
    out.turn_only = best.turn_only;
    out.poses = vec![Pose::default(); frames as usize];
    let mut cams = vec![Cam::default(); frames as usize];
    let mut solved = vec![false; frames as usize];
    for k in 0..keys.len() {
        if best.registered[k] == 0 {
            continue;
        }
        cams[keys[k] as usize] = best.cams[k];
        solved[keys[k] as usize] = true;
    }
    let key_index_of = |frame: i32| keys.iter().position(|&k| k == frame);
    for f in 0..frames {
        if f % 8 == 0 && !progress(0.7 + 0.3 * f64::from(f) / f64::from(frames)) {
            return Err("Stopped.".into());
        }
        if solved[f as usize] {
            continue;
        }
        // Where it starts: between the solved keys round it, else the nearest.
        let before = (0..f).rev().find(|&g| solved[g as usize] && key_index_of(g).is_some());
        let after = (f + 1..frames).find(|&g| solved[g as usize] && key_index_of(g).is_some());
        let start = match (before, after) {
            (None, None) => continue,
            (Some(b), Some(a)) => between(&cams[b as usize], &cams[a as usize], f64::from(f - b) / f64::from(a - b)),
            (Some(b), None) => cams[b as usize],
            (None, Some(a)) => cams[a as usize],
        };
        let mut points: Vec<V3> = Vec::new();
        let mut seen: Vec<Sighting> = Vec::new();
        for t in 0..kept.len() {
            if !best.placed[t] || !kept[t].seen(f) {
                continue;
            }
            points.push(best.points[t]);
            seen.push(shot.at(t, f));
        }
        if points.len() < if best.turn_only { 3 } else { 6 } {
            continue;
        }
        let mut cam = start;
        let error = settle_camera(&mut cam, &points, &seen, best.focal, shot.tolerance, best.turn_only, 15);
        if error > 3.0 * shot.tolerance {
            continue;
        }
        cams[f as usize] = cam;
        solved[f as usize] = true;
    }
    for f in 0..frames as usize {
        let pose = &mut out.poses[f];
        pose.solved = solved[f];
        if !pose.solved {
            continue;
        }
        out.solved_frames += 1;
        pose.r = cams[f].r;
        pose.c = cams[f].c;
    }
    // The points, with how well every solved frame sees them.
    let (mut total, mut sightings) = (0.0f64, 0i32);
    for t in 0..kept.len() {
        if !best.placed[t] {
            continue;
        }
        let mut spot = Spot { x: best.points[t], ..Spot::default() };
        let mut sum = 0.0f64;
        for f in kept[t].first..=kept[t].last() {
            if f < 0 || f >= frames || !solved[f as usize] {
                continue;
            }
            let Some((u, v)) = seen_at(&cams[f as usize], best.points[t], best.focal) else { continue };
            let s = shot.at(t, f);
            let e2 = (u - s.u) * (u - s.u) + (v - s.v) * (v - s.v);
            if e2 > 9.0 * shot.tolerance * shot.tolerance {
                continue;
            }
            sum += e2;
            spot.seen += 1;
        }
        if spot.seen < 2 {
            continue;
        }
        spot.error = (sum / f64::from(spot.seen)).sqrt();
        total += sum;
        sightings += spot.seen;
        // Which of the tracks given it was.
        let index = tracks.iter().position(|o| o.first == kept[t].first && o.at.len() == kept[t].at.len() && (o.at.is_empty() || o.at[0] == kept[t].at[0])).unwrap_or(0);
        spot.track = index as i32;
        out.spots.push(spot);
    }
    out.error = if sightings > 0 { (total / f64::from(sightings)).sqrt() } else { 0.0 };
    progress(1.0);
    if out.solved_frames < 2 {
        return Err("Too few frames could be solved.".into());
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A box of points in front of a camera that slides sideways and turns a
    /// little: what every corner looks like from each frame.
    fn shot(frames: i32, focal: f64, size: (i32, i32)) -> (Vec<Track>, Vec<V3>, Vec<Cam>) {
        // Points on three planes at different depths, in a deterministic scatter.
        let mut points: Vec<V3> = Vec::new();
        let mut random = Mt::new(5);
        for i in 0..150 {
            let (x, y) = (random.below(1000) as f64 / 1000.0 * 4.0 - 2.0, random.below(1000) as f64 / 1000.0 * 3.0 - 1.5);
            let z = match i % 3 {
                0 => 5.0,
                1 => 7.0 + 0.4 * x,
                _ => 9.0 - 0.3 * y,
            };
            points.push([x * z / 5.0, y * z / 5.0, z]);
        }
        let mut cams = Vec::new();
        for f in 0..frames {
            let t = f64::from(f) / f64::from(frames - 1);
            let turn = turn_of([0.02 * (t - 0.5), 0.15 * (t - 0.5), 0.01 * t]);
            // The camera slides right as it turns a little to keep looking.
            let c = [0.9 * (t - 0.5) * 2.0, 0.1 * t, -0.2 * t];
            cams.push(Cam { r: turn, c });
        }
        let mut tracks: Vec<Track> = (0..points.len()).map(|_| Track { first: 0, at: Vec::new() }).collect();
        for (i, p) in points.iter().enumerate() {
            for cam in &cams {
                match seen_at(cam, *p, focal) {
                    Some((u, v)) if (u.abs() < f64::from(size.0) / 2.0 - 4.0) && (v.abs() < f64::from(size.1) / 2.0 - 4.0) && tracks[i].at.len() == tracks[i].at.len() => {
                        tracks[i].at.push((u + f64::from(size.0) / 2.0, v + f64::from(size.1) / 2.0));
                    }
                    _ => break,
                }
            }
        }
        tracks.retain(|t| t.at.len() >= 3);
        (tracks, points, cams)
    }

    #[test]
    fn the_small_maths_agrees_with_itself() {
        let w = [0.3, -0.2, 0.5];
        let r = turn_of(w);
        let back = turn_vector(&r);
        for i in 0..3 {
            assert!((back[i] - w[i]).abs() < 1e-9, "{back:?}");
        }
        assert!((determinant(&r) - 1.0).abs() < 1e-12);
        let m: M3 = [[2.0, -1.0, 0.5], [0.3, 1.5, 0.2], [0.1, 0.4, 3.0]];
        let (u, s, v) = svd3(&m);
        let mut back = [[0.0; 3]; 3];
        for i in 0..3 {
            for j in 0..3 {
                for k in 0..3 {
                    back[i][j] += u[i][k] * s[k] * v[j][k];
                }
            }
        }
        for i in 0..3 {
            for j in 0..3 {
                assert!((back[i][j] - m[i][j]).abs() < 1e-9, "{back:?}");
            }
        }
        assert!(s[0] >= s[1] && s[1] >= s[2]);
        let near = nearest_turn(&m);
        assert!((determinant(&near) - 1.0).abs() < 1e-9);
        let mut a = vec![4.0, 1.0, 1.0, 3.0];
        let mut b = vec![1.0, 2.0];
        assert!(cholesky_solve(&mut a, 2, &mut b));
        assert!((b[0] - 1.0 / 11.0).abs() < 1e-12 && (b[1] - 7.0 / 11.0).abs() < 1e-12, "{b:?}");
        // The random numbers are mt19937's: its 10000th output from the default seed is known.
        let mut mt = Mt::new(5489);
        for _ in 0..9999 {
            mt.next();
        }
        assert_eq!(mt.next(), 4123659995);
    }

    #[test]
    fn a_camera_that_slid_and_turned_is_found_again() {
        let size = (320, 240);
        let focal = 300.0;
        let (tracks, points, cams) = shot(40, focal, size);
        assert!(tracks.len() >= 60, "{} tracks", tracks.len());
        let mut seen_progress = 0.0f64;
        let solution = solve_camera(&tracks, 40, size, &Options { focal, tolerance: 1.0 }, &mut |p| {
            seen_progress = seen_progress.max(p);
            true
        })
        .expect("a solution");
        assert!(seen_progress >= 1.0);
        assert!(solution.solved_frames >= 38, "{} frames solved", solution.solved_frames);
        assert!(!solution.turn_only);
        assert!(solution.error < 1.0, "error {}", solution.error);
        assert!(solution.spots.len() >= 40, "{} spots", solution.spots.len());
        // The solve is its own size and place: what must agree is how the camera moved between frames in the units of the
        // solve, up to one scale -- the ratio of two steps.
        let step = |c: &[Cam], a: usize, b: usize| length(sub(c[a].c, c[b].c));
        let mine: Vec<Cam> = solution.poses.iter().map(|p| Cam { r: p.r, c: p.c }).collect();
        let (want, got) = (step(&cams, 0, 39) / step(&cams, 10, 30), step(&mine, 0, 39) / step(&mine, 10, 30));
        assert!((want - got).abs() / want < 0.05, "{want} {got}");
        let _ = points;
    }

    #[test]
    fn a_camera_that_only_turns_is_solved_as_turning() {
        let size = (320, 240);
        let focal = 300.0;
        let mut random = Mt::new(11);
        let directions: Vec<V3> = (0..120)
            .map(|_| {
                let (x, y) = (random.below(1000) as f64 / 1000.0 - 0.5, random.below(1000) as f64 / 1000.0 - 0.5);
                let d = [x * 0.9, y * 0.7, 1.0];
                mul(d, 1.0 / length(d))
            })
            .collect();
        let frames = 30;
        let cams: Vec<Cam> = (0..frames).map(|f| Cam { r: turn_of([0.0, 0.2 * f64::from(f) / 29.0 - 0.1, 0.0]), c: [0.0; 3] }).collect();
        let mut tracks: Vec<Track> = (0..directions.len()).map(|_| Track::default()).collect();
        for (i, d) in directions.iter().enumerate() {
            for cam in &cams {
                match seen_at(cam, *d, focal) {
                    Some((u, v)) if u.abs() < 156.0 && v.abs() < 116.0 => tracks[i].at.push((u + 160.0, v + 120.0)),
                    _ => break,
                }
            }
        }
        tracks.retain(|t| t.at.len() >= 3);
        let solution = solve_camera(&tracks, frames, size, &Options { focal, tolerance: 1.0 }, &mut |_| true).expect("a solution");
        assert!(solution.turn_only, "a camera turning where it stands");
        assert!(solution.solved_frames >= 28, "{}", solution.solved_frames);
        assert!(solution.error < 1.0, "error {}", solution.error);
        // The turn between the first and last frame is what was turned (0.2 about the vertical).
        let (a, b) = (&solution.poses[0], &solution.poses[29]);
        let between_turn = times_m(&b.r, &transposed(&a.r));
        let w = turn_vector(&between_turn);
        assert!((length(w) - 0.2).abs() < 0.01, "{w:?}");
    }

    #[test]
    fn a_shot_without_enough_corners_says_why() {
        let size = (320, 240);
        let few = vec![Track { first: 0, at: vec![(10.0, 10.0); 5] }; 10];
        let why = solve_camera(&few, 10, size, &Options::default(), &mut |_| true).expect_err("too few");
        assert_eq!(why, "Too few points could be followed through the shot: it needs detail that stays in view.");
        let why = solve_camera(&few, 1, size, &Options::default(), &mut |_| true).expect_err("no pictures");
        assert_eq!(why, "The shot has no pictures to solve.");
        let many = vec![Track { first: 0, at: vec![(10.0, 10.0); 5] }; 30];
        let why = solve_camera(&many, 10, size, &Options::default(), &mut |_| true).expect_err("too short");
        assert_eq!(why, "The shot is too short, or the points are lost too soon.");
    }
}
