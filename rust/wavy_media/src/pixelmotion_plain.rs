//! Pixel Motion worked out pixel by pixel, as pixel_motion.cpp has it: what the
//! wider one (pixelmotion.rs) is held to, bit by bit, in its tests.

use rayon::prelude::*;

use super::{Image, PixelFlow};

/// One plane of a small picture, or one part of a motion, row after row.
#[derive(Clone, Default)]
struct Plane {
    w: usize,
    h: usize,
    v: Vec<f32>,
}

impl Plane {
    fn new(w: usize, h: usize) -> Plane {
        Plane { w, h, v: vec![0.0; w * h] }
    }

    #[inline]
    fn at(&self, x: usize, y: usize) -> f32 {
        self.v[y * self.w + x]
    }

    /// Between pixels, held at the edges.
    fn sample(&self, x: f32, y: f32) -> f32 {
        let x = x.clamp(0.0, (self.w - 1) as f32);
        let y = y.clamp(0.0, (self.h - 1) as f32);
        let (x0, y0) = (x as usize, y as usize);
        let (x1, y1) = ((x0 + 1).min(self.w - 1), (y0 + 1).min(self.h - 1));
        let (fx, fy) = (x - x0 as f32, y - y0 as f32);
        let top = self.at(x0, y0) + (self.at(x1, y0) - self.at(x0, y0)) * fx;
        let bottom = self.at(x0, y1) + (self.at(x1, y1) - self.at(x0, y1)) * fx;
        top + (bottom - top) * fy
    }
}

/// A picture drawn at another size as Qt's smooth transformation does: a
/// smaller one from the mean of the pixels it covers, a larger one read
/// between its pixels.
pub fn resized(img: &Image, w: usize, h: usize) -> Image {
    if img.w == w && img.h == h {
        return img.clone();
    }
    let (sw, sh) = (img.w, img.h);
    // Across first (each destination column's span of source columns), then down.
    let spans = |from: usize, to: usize| -> Vec<(usize, usize, f64)> {
        (0..to)
            .map(|d| {
                let (a, b) = (d as f64 * from as f64 / to as f64, (d + 1) as f64 * from as f64 / to as f64);
                if b - a <= 1.0 {
                    // Upscaling: the middle of the destination pixel read between two source pixels.
                    let at = ((d as f64 + 0.5) * from as f64 / to as f64 - 0.5).clamp(0.0, (from - 1) as f64);
                    let i = at.floor() as usize;
                    (i, (i + 1).min(from - 1), at - i as f64)
                } else {
                    (a.floor() as usize, (b.ceil() as usize).min(from), -1.0)
                }
            })
            .collect()
    };
    let (cols, rows) = (spans(sw, w), spans(sh, h));
    let mean = |line: &dyn Fn(usize) -> [f32; 4], (a, b, t): (usize, usize, f64), from: usize, d: usize, to: usize| -> [f32; 4] {
        if t >= 0.0 {
            let (p, q) = (line(a), line(b));
            let mut o = [0.0f32; 4];
            for c in 0..4 {
                o[c] = p[c] + (q[c] - p[c]) * t as f32;
            }
            o
        } else {
            let (lo, hi) = (d as f64 * from as f64 / to as f64, (d + 1) as f64 * from as f64 / to as f64);
            let mut sum = [0.0f64; 4];
            let mut weight = 0.0f64;
            for i in a..b {
                let cover = (hi.min((i + 1) as f64) - lo.max(i as f64)).max(0.0);
                let p = line(i);
                for c in 0..4 {
                    sum[c] += f64::from(p[c]) * cover;
                }
                weight += cover;
            }
            let mut o = [0.0f32; 4];
            for c in 0..4 {
                o[c] = (sum[c] / weight.max(1e-12)) as f32;
            }
            o
        }
    };
    // Rows of the source across.
    let mut across = vec![[0.0f32; 4]; w * sh];
    across.par_chunks_mut(w).enumerate().for_each(|(y, out)| {
        for (x, o) in out.iter_mut().enumerate() {
            let line = |i: usize| {
                let p = &img.rgba[(y * sw + i) * 4..(y * sw + i) * 4 + 4];
                [f32::from(p[0]), f32::from(p[1]), f32::from(p[2]), f32::from(p[3])]
            };
            *o = mean(&line, cols[x], sw, x, w);
        }
    });
    let mut out = vec![0u8; w * h * 4];
    out.par_chunks_mut(w * 4).enumerate().for_each(|(y, row)| {
        for x in 0..w {
            let line = |i: usize| across[i * w + x];
            let p = mean(&line, rows[y], sh, y, h);
            for c in 0..4 {
                row[x * 4 + c] = p[c].round().clamp(0.0, 255.0) as u8;
            }
        }
    });
    Image { w, h, rgba: out }
}

/// The size the motion is found at: about 512 x 288 at most -- motion is
/// smooth enough to be found small and carried to the whole picture -- and
/// never more than the picture itself.
fn working_size(w: usize, h: usize) -> (usize, usize) {
    let area = w as f64 * h as f64;
    let scale = if area > 512.0 * 288.0 { (512.0 * 288.0 / area).sqrt() } else { 1.0 };
    (((w as f64 * scale).round() as usize).max(1), ((h as f64 * scale).round() as usize).max(1))
}

/// The picture small, in three planes: its brightness, and how blue and how
/// red it is beside that -- so a thing that stands out from what is round it
/// by its colour alone still shows its edges.
fn channels_of(img: &Image, w: usize, h: usize) -> Vec<Plane> {
    let small = resized(img, w, h);
    let mut p = vec![Plane::new(w, h), Plane::new(w, h), Plane::new(w, h)];
    for i in 0..w * h {
        let px = &small.rgba[i * 4..i * 4 + 4];
        let (r, g, b) = (f32::from(px[0]) / 255.0, f32::from(px[1]) / 255.0, f32::from(px[2]) / 255.0);
        let luma = 0.299 * r + 0.587 * g + 0.114 * b;
        p[0].v[i] = luma;
        p[1].v[i] = 0.4 * (b - luma);
        p[2].v[i] = 0.5 * (r - luma);
    }
    p
}

/// [1 2 1] across and down: a little softer, so slopes are read from more
/// than two pixels.
fn smoothed(p: &Plane) -> Plane {
    let mut across = Plane::new(p.w, p.h);
    let mut out = Plane::new(p.w, p.h);
    for y in 0..p.h {
        for x in 0..p.w {
            across.v[y * p.w + x] = (p.at(x.saturating_sub(1), y) + 2.0 * p.at(x, y) + p.at((p.w - 1).min(x + 1), y)) * 0.25;
        }
    }
    for y in 0..p.h {
        let (up, down) = (y.saturating_sub(1), (p.h - 1).min(y + 1));
        for x in 0..p.w {
            out.v[y * p.w + x] = (across.at(x, up) + 2.0 * across.at(x, y) + across.at(x, down)) * 0.25;
        }
    }
    out
}

fn halved(p: &Plane) -> Plane {
    let s = smoothed(p);
    let mut out = Plane::new(((p.w + 1) / 2).max(1), ((p.h + 1) / 2).max(1));
    for y in 0..out.h {
        let (y0, y1) = ((2 * y).min(p.h - 1), (2 * y + 1).min(p.h - 1));
        for x in 0..out.w {
            let (x0, x1) = ((2 * x).min(p.w - 1), (2 * x + 1).min(p.w - 1));
            out.v[y * out.w + x] = (s.at(x0, y0) + s.at(x1, y0) + s.at(x0, y1) + s.at(x1, y1)) * 0.25;
        }
    }
    out
}

/// Each pixel's sum over the square `r` round it, the edges held.
fn box_sum(inp: &Plane, r: usize) -> Plane {
    let (w, h) = (inp.w, inp.h);
    let mut across = Plane::new(w, h);
    let mut out = Plane::new(w, h);
    let clamp = |k: i64, n: usize| k.clamp(0, n as i64 - 1) as usize;
    for y in 0..h {
        let mut sum = 0.0f64;
        for k in -(r as i64)..=r as i64 {
            sum += f64::from(inp.at(clamp(k, w), y));
        }
        for x in 0..w {
            across.v[y * w + x] = sum as f32;
            sum += f64::from(inp.at(clamp((x + r + 1) as i64, w), y)) - f64::from(inp.at(clamp(x as i64 - r as i64, w), y));
        }
    }
    for x in 0..w {
        let mut sum = 0.0f64;
        for k in -(r as i64)..=r as i64 {
            sum += f64::from(across.at(x, clamp(k, h)));
        }
        for y in 0..h {
            out.v[y * w + x] = sum as f32;
            sum += f64::from(across.at(x, clamp((y + r + 1) as i64, h))) - f64::from(across.at(x, clamp(y as i64 - r as i64, h)));
        }
    }
    out
}

/// A motion's stray pixels brought in line with their neighbours, its edges kept.
fn median3(inp: &Plane) -> Plane {
    let (w, h) = (inp.w, inp.h);
    let mut out = Plane::new(w, h);
    for y in 0..h {
        for x in 0..w {
            let mut p = [0.0f32; 9];
            let mut n = 0;
            for dy in -1i64..=1 {
                for dx in -1i64..=1 {
                    p[n] = inp.at((x as i64 + dx).clamp(0, w as i64 - 1) as usize, (y as i64 + dy).clamp(0, h as i64 - 1) as usize);
                    n += 1;
                }
            }
            p.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
            out.v[y * w + x] = p[4];
        }
    }
    out
}

fn upsampled(f: &Plane, w: usize, h: usize, times: f32) -> Plane {
    let mut out = Plane::new(w, h);
    let (sx, sy) = (f.w as f32 / w as f32, f.h as f32 / h as f32);
    for y in 0..h {
        for x in 0..w {
            out.v[y * w + x] = f.sample((x as f32 + 0.5) * sx - 0.5, (y as f32 + 0.5) * sy - 0.5) * times;
        }
    }
    out
}

/// The motion (u, v) that takes `a` to `b`, made better: each pixel's window
/// of slopes in `a`, in all its planes, against how far `b`, carried back by
/// the motion so far, still differs (Lucas-Kanade). Flat windows, which say
/// nothing of the motion, take it from the windows round them that say more.
fn refine(a: &[Plane], b: &[Plane], u: &mut Plane, v: &mut Plane, iterations: usize) {
    let (w, h, r) = (a[0].w, a[0].h, 3usize);
    let planes = a.len();
    let lambda = 1e-4f32 * ((2 * r + 1) * (2 * r + 1)) as f32;
    let mut ix = vec![Plane::new(w, h); planes];
    let mut iy = vec![Plane::new(w, h); planes];
    let (mut xx, mut xy, mut yy) = (Plane::new(w, h), Plane::new(w, h), Plane::new(w, h));
    for y in 0..h {
        let (up, down) = (y.saturating_sub(1), (y + 1).min(h - 1));
        for c in 0..planes {
            let p = &a[c];
            for x in 0..w {
                let gx = (p.at((x + 1).min(w - 1), y) - p.at(x.saturating_sub(1), y)) * 0.5;
                let gy = (p.at(x, down) - p.at(x, up)) * 0.5;
                ix[c].v[y * w + x] = gx;
                iy[c].v[y * w + x] = gy;
                xx.v[y * w + x] += gx * gx;
                xy.v[y * w + x] += gx * gy;
                yy.v[y * w + x] += gy * gy;
            }
        }
    }
    let (sxx, sxy, syy) = (box_sum(&xx, r), box_sum(&xy, r), box_sum(&yy, r));
    let (mut xt, mut yt) = (Plane::new(w, h), Plane::new(w, h));
    for _ in 0..iterations {
        {
            let (uu, vv) = (&*u, &*v);
            xt.v.par_chunks_mut(w).zip(yt.v.par_chunks_mut(w)).enumerate().for_each(|(y, (xrow, yrow))| {
                for x in 0..w {
                    // Where `b` is read for this pixel, worked out once for all its planes.
                    let here = y * w + x;
                    let bx = (x as f32 + uu.v[here]).clamp(0.0, (w - 1) as f32);
                    let by = (y as f32 + vv.v[here]).clamp(0.0, (h - 1) as f32);
                    let (x0, y0) = (bx as usize, by as usize);
                    let (x1, y1) = ((x0 + 1).min(w - 1), (y0 + 1).min(h - 1));
                    let (fx, fy) = (bx - x0 as f32, by - y0 as f32);
                    let (i00, i10, i01, i11) = (y0 * w + x0, y0 * w + x1, y1 * w + x0, y1 * w + x1);
                    let (mut sx, mut sy) = (0.0f32, 0.0f32);
                    for c in 0..planes {
                        let p = &b[c].v;
                        let top = p[i00] + (p[i10] - p[i00]) * fx;
                        let bottom = p[i01] + (p[i11] - p[i01]) * fx;
                        let d = top + (bottom - top) * fy - a[c].v[here];
                        sx += ix[c].v[here] * d;
                        sy += iy[c].v[here] * d;
                    }
                    xrow[x] = sx;
                    yrow[x] = sy;
                }
            });
        }
        let (sxt, syt) = (box_sum(&xt, r), box_sum(&yt, r));
        for n in 0..w * h {
            let (aa, bb, cc) = (sxx.v[n] + lambda, sxy.v[n], syy.v[n] + lambda);
            let det = aa * cc - bb * bb;
            if !(det > 1e-12) {
                continue;
            }
            let du = -(cc * sxt.v[n] - bb * syt.v[n]) / det;
            let dv = -(aa * syt.v[n] - bb * sxt.v[n]) / det;
            u.v[n] += du.clamp(-2.0, 2.0);
            v.v[n] += dv.clamp(-2.0, 2.0);
        }
    }
    // Where a window says little of the motion -- flat, or its slopes all one
    // way -- the motion of the windows round it that say more, each by how
    // much it says (the smaller of its two strengths).
    {
        let reach = 4;
        let (mut says, mut says_u, mut says_v) = (Plane::new(w, h), Plane::new(w, h), Plane::new(w, h));
        for n in 0..w * h {
            let (aa, bb, cc) = (sxx.v[n], sxy.v[n], syy.v[n]);
            let half = (aa + cc) * 0.5;
            let root = ((aa - cc) * (aa - cc) * 0.25 + bb * bb).max(0.0).sqrt();
            let least = (half - root).max(0.0);
            says.v[n] = least;
            says_u.v[n] = least * u.v[n];
            says_v.v[n] = least * v.v[n];
        }
        let (round, round_u, round_v) = (box_sum(&says, reach), box_sum(&says_u, reach), box_sum(&says_v, reach));
        for n in 0..w * h {
            if !(round.v[n] > 1e-12) {
                continue;
            }
            let keep = says.v[n] / (says.v[n] + 4.0 * lambda);
            u.v[n] = keep * u.v[n] + (1.0 - keep) * round_u.v[n] / round.v[n];
            v.v[n] = keep * v.v[n] + (1.0 - keep) * round_v.v[n] / round.v[n];
        }
    }
    *u = median3(u);
    *v = median3(v);
}

/// Finest first, each half the one before, down to about 16 pixels.
fn pyramid(base: &[Plane]) -> Vec<Vec<Plane>> {
    let mut levels = vec![base.iter().map(smoothed).collect::<Vec<_>>()];
    while levels.len() < 7 && levels.last().is_some_and(|l| l[0].w.min(l[0].h) >= 16) {
        let next: Vec<Plane> = levels.last().expect("a level").iter().map(halved).collect();
        levels.push(next);
    }
    levels
}

struct Motion {
    u: Plane,
    v: Plane,
}

/// From the coarsest level, where a long move is a short one, to the finest.
fn motion_between(from: &[Vec<Plane>], to: &[Vec<Plane>]) -> Motion {
    let mut m = Motion { u: Plane::default(), v: Plane::default() };
    for level in (0..from.len()).rev() {
        let (a, b) = (&from[level], &to[level]);
        let (w, h) = (a[0].w, a[0].h);
        if m.u.w == 0 {
            m.u = Plane::new(w, h);
            m.v = Plane::new(w, h);
        } else {
            m.u = upsampled(&m.u, w, h, w as f32 / m.u.w as f32);
            m.v = upsampled(&m.v, w, h, h as f32 / m.v.h as f32);
        }
        refine(a, b, &mut m.u, &mut m.v, if level == 0 { 3 } else { 4 });
    }
    m
}

struct Flows {
    working: (usize, usize),
    /// `a` to `b` and `b` to `a`, at the working size.
    forward: Motion,
    backward: Motion,
}

fn flows_for(a: &Image, b: &Image) -> Flows {
    let working = working_size(a.w, a.h);
    let pa = pyramid(&channels_of(a, working.0, working.1));
    let pb = pyramid(&channels_of(b, working.0, working.1));
    Flows { working, forward: motion_between(&pa, &pb), backward: motion_between(&pb, &pa) }
}

/// pixelMotionFlow.
pub fn pixel_motion_flow(a: &Image, b: &Image) -> PixelFlow {
    if a.is_null() || b.is_null() || (a.w, a.h) != (b.w, b.h) {
        return PixelFlow::default();
    }
    let flows = flows_for(a, b);
    PixelFlow { width: flows.working.0, height: flows.working.1, scale: flows.working.0 as f64 / a.w as f64, dx: flows.forward.u.v, dy: flows.forward.v.v }
}

#[inline]
fn sample_rgba(img: &Image, x: f32, y: f32) -> [f32; 4] {
    let (w, h) = (img.w, img.h);
    let x = x.clamp(0.0, (w - 1) as f32);
    let y = y.clamp(0.0, (h - 1) as f32);
    let (x0, y0) = (x as usize, y as usize);
    let (x1, y1) = ((x0 + 1).min(w - 1), (y0 + 1).min(h - 1));
    let (fx, fy) = (x - x0 as f32, y - y0 as f32);
    let (w00, w10, w01, w11) = ((1.0 - fx) * (1.0 - fy), fx * (1.0 - fy), (1.0 - fx) * fy, fx * fy);
    let px = |px: usize, py: usize, c: usize| f32::from(img.rgba[(py * w + px) * 4 + c]);
    let mut o = [0.0f32; 4];
    for c in 0..4 {
        o[c] = w00 * px(x0, y0, c) + w10 * px(x1, y0, c) + w01 * px(x0, y1, c) + w11 * px(x1, y1, c);
    }
    o
}

/// pixelMotionFrame: the picture `amount` of the way from `a` to `b` (0 is
/// `a`, 1 is `b`).
pub fn pixel_motion_frame(a: &Image, b: &Image, amount: f64) -> Image {
    let t = if amount.is_finite() { amount.clamp(0.0, 1.0) } else { 0.0 };
    if b.is_null() {
        return a.clone();
    }
    if a.is_null() {
        return b.clone();
    }
    if (a.w, a.h) != (b.w, b.h) {
        return if t < 0.5 { a.clone() } else { b.clone() };
    }
    if t <= 0.0 {
        return a.clone();
    }
    if t >= 1.0 {
        return b.clone();
    }
    let f = flows_for(a, b);
    let (w, h) = (a.w, a.h);
    let (sx, sy) = (f.working.0 as f32 / w as f32, f.working.1 as f32 / h as f32);
    let (ft, keep) = (t as f32, 1.0 - t as f32);
    // Where each pixel of the moment between was in either picture, from the
    // motion both ways (as in Jiang et al., "Super SloMo", 2018): along a
    // steady move, a t of the way back to `a` and the rest of the way on to `b`.
    let (fa, ga, fb, gb) = (-keep * ft, ft * ft, keep * keep, -ft * keep);
    let mut out = vec![0u8; w * h * 4];
    out.par_chunks_mut(w * 4).enumerate().for_each(|(y, row)| {
        let wy = (y as f32 + 0.5) * sy - 0.5;
        for x in 0..w {
            let wx = (x as f32 + 0.5) * sx - 0.5;
            let (fu, fv) = (f.forward.u.sample(wx, wy) / sx, f.forward.v.sample(wx, wy) / sy);
            let (gu, gv) = (f.backward.u.sample(wx, wy) / sx, f.backward.v.sample(wx, wy) / sy);
            let pa = sample_rgba(a, x as f32 + fa * fu + ga * gu, y as f32 + fa * fv + ga * gv);
            let pb = sample_rgba(b, x as f32 + fb * fu + gb * gu, y as f32 + fb * fv + gb * gv);
            let alpha = ((pa[3] * keep + pb[3] * ft + 0.5) as i32).clamp(0, 255);
            for c in 0..3 {
                row[x * 4 + c] = ((pa[c] * keep + pb[c] * ft + 0.5) as i32).clamp(0, alpha) as u8;
            }
            row[x * 4 + 3] = alpha as u8;
        }
    });
    Image { w, h, rgba: out }
}
