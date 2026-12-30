//! Pixel Motion (pixel_motion.cpp): a picture between two pictures of footage
//! made by carrying their pixels along the way they move, rather than mixing
//! the two -- what a slowed-down layer shows with Frame Blending set to Pixel
//! Motion. The motion each way is found on small copies -- brightness and two
//! colour planes -- coarse to fine (Lucas-Kanade over a window; flat windows
//! take the motion of those round them; a median keeps edges), and both
//! pictures are carried part of the way and mixed by how near each is in time.
//! The Subject Brush carries a cut subject along the same motion.
//!
//! Each step here goes over whole rows, several pixels at a time, and does to
//! each what working it out by itself would, in the same order: so the numbers
//! are the same to the last bit (`plain`, below, works them out one by one, for
//! the tests to compare). What is the same for a whole row or a whole column --
//! where it is read, by how much -- is worked out once.
//!
//! The motion is the same however far between the two pictures a frame falls: a
//! layer slowed to a quarter asks for four frames of it, and it is found once
//! (`Between`), by whichever thread draws the first of them.

// (On a PC the processor's own instructions are `unsafe`; what a Mac has in their
// place is not, and would say so of each.)
#![allow(unused_unsafe)]

use std::sync::{Arc, Mutex, OnceLock, PoisonError, Weak};

use rayon::prelude::*;
use wavy_lanes::*;

use crate::Picture;

/// A picture of 8-bit red, green, blue, alpha (premultiplied), row after row.
#[derive(Clone, Debug, Default)]
pub struct Image {
    pub w: usize,
    pub h: usize,
    pub rgba: Vec<u8>,
}

impl Image {
    pub fn new(w: usize, h: usize, rgba: Vec<u8>) -> Image {
        Image { w, h, rgba }
    }

    pub fn is_null(&self) -> bool {
        self.w == 0 || self.h == 0 || self.rgba.len() < self.w * self.h * 4
    }
}

/// A picture looked at where it lies: rows of four bytes a pixel, `line` pixels
/// from one to the next, the red byte the `red`th and the blue one across from it,
/// the last the alpha -- and that `full` where the picture has none.
#[derive(Clone, Copy)]
struct Look<'a> {
    w: usize,
    h: usize,
    line: usize,
    data: &'a [u8],
    red: usize,
    full: u32,
}

impl<'a> Look<'a> {
    fn of(img: &'a Image) -> Look<'a> {
        Look { w: img.w, h: img.h, line: img.w, data: &img.rgba, red: 0, full: 0 }
    }

    /// Footage as it was decoded.
    fn footage(p: &'a Picture) -> Look<'a> {
        let (w, h) = (p.width as usize, p.height as usize);
        Look { w, h, line: w, data: &p.data, red: 2, full: if p.alpha { 0 } else { 0xff00_0000 } }
    }

    fn is_null(&self) -> bool {
        self.w == 0 || self.h == 0 || self.data.len() < self.w * self.h * 4
    }
}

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

    /// As one so large, to be written over: what is in it is whatever was.
    fn fit(&mut self, w: usize, h: usize) {
        (self.w, self.h) = (w, h);
        self.v.resize(w * h, 0.0);
    }

    #[inline(always)]
    fn row(&self, y: usize) -> &[f32] {
        &self.v[y * self.w..(y + 1) * self.w]
    }
}

/// What one of the pixels of a row made shorter or longer is made of.
enum Span {
    /// Read between two of the row's, so far from the first.
    Between(usize, usize, f32),
    /// The mean of those from `first` on, each by how much of it lies under this
    /// one (these of `Spans::covers`), and how much they are together.
    Mean { first: usize, covers: std::ops::Range<usize>, all: f64 },
}

struct Spans {
    spans: Vec<Span>,
    covers: Vec<f64>,
}

impl Spans {
    fn new(from: usize, to: usize) -> Spans {
        let mut covers = Vec::new();
        let spans = (0..to)
            .map(|d| {
                let (lo, hi) = (d as f64 * from as f64 / to as f64, (d + 1) as f64 * from as f64 / to as f64);
                if hi - lo <= 1.0 {
                    // Upscaling: the middle of the destination pixel read between two source pixels.
                    let at = ((d as f64 + 0.5) * from as f64 / to as f64 - 0.5).clamp(0.0, (from - 1) as f64);
                    let i = at.floor() as usize;
                    return Span::Between(i, (i + 1).min(from - 1), (at - i as f64) as f32);
                }
                let (first, begun, mut all) = (lo.floor() as usize, covers.len(), 0.0f64);
                for i in first..(hi.ceil() as usize).min(from) {
                    let cover = (hi.min((i + 1) as f64) - lo.max(i as f64)).max(0.0);
                    all += cover;
                    covers.push(cover);
                }
                Span::Mean { first, covers: begun..covers.len(), all: all.max(1e-12) }
            })
            .collect();
        Spans { spans, covers }
    }

    /// A picture's row as long as these are.
    #[inline(always)]
    fn across(&self, row: &[u8], out: &mut [[f32; 4]]) {
        for (o, span) in out.iter_mut().zip(&self.spans) {
            *o = match span {
                &Span::Between(a, b, t) => {
                    let (p, q) = (&row[a * 4..a * 4 + 4], &row[b * 4..b * 4 + 4]);
                    std::array::from_fn(|c| f32::from(p[c]) + (f32::from(q[c]) - f32::from(p[c])) * t)
                }
                Span::Mean { first, covers, all } => {
                    let mut sum = [0.0f64; 4];
                    for (p, cover) in row[first * 4..].chunks_exact(4).zip(&self.covers[covers.clone()]) {
                        for (s, &p) in sum.iter_mut().zip(p) {
                            *s += f64::from(p) * cover;
                        }
                    }
                    sum.map(|s| (s / all) as f32)
                }
            };
        }
    }
}

/// The rows of a picture last made as long as the smaller or larger one's: each
/// is read for the row it lies in and often for the one after.
struct Lines {
    rows: [(usize, Vec<[f32; 4]>); 2],
    last: usize,
}

impl Lines {
    fn new(w: usize) -> Lines {
        Lines { rows: std::array::from_fn(|_| (usize::MAX, vec![[0.0; 4]; w])), last: 0 }
    }

    /// Where row `i` of `data` is, made in the place of the older of the two.
    #[inline(always)]
    fn at(&mut self, i: usize, data: &[u8], line: usize, cols: &Spans) -> usize {
        if let Some(k) = self.rows.iter().position(|r| r.0 == i) {
            self.last = k;
            return k;
        }
        self.last = 1 - self.last;
        let (which, out) = &mut self.rows[self.last];
        *which = i;
        cols.across(&data[i * line..(i + 1) * line], out);
        self.last
    }
}

/// Whether this thread is one of a pool that draws. One that waited there for others
/// would take up other work meanwhile, which may want the very thing it is making; so
/// what is made once for all (`Between`) is made by that thread alone.
fn draws() -> bool {
    rayon::current_thread_index().is_some()
}

/// `f` of each part of `data`, `part` long, and which it is.
fn parts<T: Send>(data: &mut [T], part: usize, f: impl Fn(usize, &mut [T]) + Sync) {
    if draws() {
        data.chunks_mut(part.max(1)).enumerate().for_each(|(k, part)| f(k, part));
    } else {
        data.par_chunks_mut(part.max(1)).enumerate().for_each(|(k, part)| f(k, part));
    }
}

/// Four bytes a pixel drawn at another size (`resized`).
fn resized_bytes(data: &[u8], (sw, sh): (usize, usize), (w, h): (usize, usize)) -> Vec<u8> {
    let (cols, rows) = (Spans::new(sw, w), Spans::new(sh, h));
    let mut out = vec![0u8; w * h * 4];
    // Each part's rows across are made as they come up: a few lie in two parts.
    const PART: usize = 32;
    parts(&mut out, w * 4 * PART, |part, out| {
        at_best(
            #[inline(always)]
            || {
                let mut lines = Lines::new(w);
                let mut sum = vec![[0.0f64; 4]; w];
                for (out, span) in out.chunks_exact_mut(w * 4).zip(&rows.spans[part * PART..]) {
                    match span {
                        &Span::Between(a, b, t) => {
                            let (a, b) = (lines.at(a, data, sw * 4, &cols), lines.at(b, data, sw * 4, &cols));
                            for ((o, p), q) in out.chunks_exact_mut(4).zip(&lines.rows[a].1).zip(&lines.rows[b].1) {
                                for c in 0..4 {
                                    o[c] = (p[c] + (q[c] - p[c]) * t).round().clamp(0.0, 255.0) as u8;
                                }
                            }
                        }
                        Span::Mean { first, covers, all } => {
                            sum.fill([0.0; 4]);
                            for (i, &cover) in (*first..).zip(&rows.covers[covers.clone()]) {
                                let k = lines.at(i, data, sw * 4, &cols);
                                for (s, p) in sum.as_flattened_mut().iter_mut().zip(lines.rows[k].1.as_flattened()) {
                                    *s += f64::from(*p) * cover;
                                }
                            }
                            for (o, s) in out.iter_mut().zip(sum.as_flattened()) {
                                *o = ((s / all) as f32).round().clamp(0.0, 255.0) as u8;
                            }
                        }
                    }
                }
            },
        );
    });
    out
}

/// A picture drawn at another size as Qt's smooth transformation does: a
/// smaller one from the mean of the pixels it covers, a larger one read
/// between its pixels.
pub fn resized(img: &Image, w: usize, h: usize) -> Image {
    if img.w == w && img.h == h {
        return img.clone();
    }
    Image { w, h, rgba: resized_bytes(&img.rgba, (img.w, img.h), (w, h)) }
}

/// The size the motion is found at: about 512 x 288 at most -- motion is
/// smooth enough to be found small and carried to the whole picture -- and
/// never more than the picture itself.
fn working_size(w: usize, h: usize) -> (usize, usize) {
    let area = w as f64 * h as f64;
    let scale = if area > 512.0 * 288.0 { (512.0 * 288.0 / area).sqrt() } else { 1.0 };
    (((w as f64 * scale).round() as usize).max(1), ((h as f64 * scale).round() as usize).max(1))
}

/// A small picture's three planes.
type Planes = [Plane; 3];

/// The picture small, in three planes: its brightness, and how blue and how
/// red it is beside that -- so a thing that stands out from what is round it
/// by its colour alone still shows its edges.
fn channels_of(look: &Look, w: usize, h: usize) -> Planes {
    let small;
    let data = if (look.w, look.h) == (w, h) {
        &look.data[..w * h * 4]
    } else {
        small = resized_bytes(look.data, (look.w, look.h), (w, h));
        &small
    };
    let mut planes = [Plane::new(w, h), Plane::new(w, h), Plane::new(w, h)];
    let [bright, blue, red] = &mut planes;
    let (r, b) = (look.red, 2 - look.red);
    at_best(
        #[inline(always)]
        || {
            for (((px, l), bl), re) in data.chunks_exact(4).zip(&mut bright.v).zip(&mut blue.v).zip(&mut red.v) {
                let (r, g, b) = (f32::from(px[r]) / 255.0, f32::from(px[1]) / 255.0, f32::from(px[b]) / 255.0);
                let luma = 0.299 * r + 0.587 * g + 0.114 * b;
                *l = luma;
                *bl = 0.4 * (b - luma);
                *re = 0.5 * (r - luma);
            }
        },
    );
    planes
}

/// `f` of each pixel and the two beside it, the row's ends held.
#[inline(always)]
fn beside(row: &[f32], out: &mut [f32], f: impl Fn(f32, f32, f32) -> f32) {
    let w = row.len();
    out[0] = f(row[0], row[0], row[1.min(w - 1)]);
    out[w - 1] = f(row[w.saturating_sub(2)], row[w - 1], row[w - 1]);
    for (o, r) in out[1.min(w - 1)..].iter_mut().zip(row.windows(3)) {
        *o = f(r[0], r[1], r[2]);
    }
}

/// [1 2 1] across and down: a little softer, so slopes are read from more
/// than two pixels.
fn smoothed(p: &Plane) -> Plane {
    let mut across = Plane::new(p.w, p.h);
    let mut out = Plane::new(p.w, p.h);
    at_best(
        #[inline(always)]
        || {
            for y in 0..p.h {
                beside(p.row(y), &mut across.v[y * p.w..(y + 1) * p.w], #[inline(always)] |a, b, c| (a + 2.0 * b + c) * 0.25);
            }
            for y in 0..p.h {
                let (up, down) = (across.row(y.saturating_sub(1)), across.row((p.h - 1).min(y + 1)));
                for (((o, a), b), c) in out.v[y * p.w..(y + 1) * p.w].iter_mut().zip(up).zip(across.row(y)).zip(down) {
                    *o = (a + 2.0 * b + c) * 0.25;
                }
            }
        },
    );
    out
}

fn halved(p: &Plane) -> Plane {
    let s = smoothed(p);
    let mut out = Plane::new(((p.w + 1) / 2).max(1), ((p.h + 1) / 2).max(1));
    let w = out.w;
    at_best(
        #[inline(always)]
        || {
            for (y, out) in out.v.chunks_exact_mut(w).enumerate() {
                let (a, b) = (s.row((2 * y).min(p.h - 1)), s.row((2 * y + 1).min(p.h - 1)));
                for ((o, a), b) in out.iter_mut().zip(a.chunks_exact(2)).zip(b.chunks_exact(2)) {
                    *o = (a[0] + a[1] + b[0] + b[1]) * 0.25;
                }
                // An odd one is left over beside none.
                if let ([a], [b]) = (a.chunks_exact(2).remainder(), b.chunks_exact(2).remainder()) {
                    out[w - 1] = (a + a + b + b) * 0.25;
                }
            }
        },
    );
    out
}

/// Each pixel's sum over the square `r` round it, the edges held; `across` is
/// room for the sums along the rows.
fn box_sum(inp: &Plane, r: usize, across: &mut Plane, out: &mut Plane) {
    let (w, h) = (inp.w, inp.h);
    across.fit(w, h);
    out.fit(w, h);
    let held = |k: i64, n: usize| k.clamp(0, n as i64 - 1) as usize;
    /// `N` rows at once: along a row each sum waits for the one before it.
    #[inline(always)]
    fn along<const N: usize>(inp: &[f32], out: &mut [f32], w: usize, r: usize, held: impl Fn(i64, usize) -> usize) {
        let rows: [&[f32]; N] = std::array::from_fn(|k| &inp[k * w..(k + 1) * w]);
        let mut left = out.chunks_exact_mut(w);
        let outs: [&mut [f32]; N] = std::array::from_fn(|_| left.next().expect("a row for each"));
        let mut sum = [0.0f64; N];
        for k in -(r as i64)..=r as i64 {
            let x = held(k, w);
            for (s, row) in sum.iter_mut().zip(&rows) {
                *s += f64::from(row[x]);
            }
        }
        for x in 0..w {
            let (on, off) = ((x + r + 1).min(w - 1), x.saturating_sub(r));
            for k in 0..N {
                outs[k][x] = sum[k] as f32;
                sum[k] += f64::from(rows[k][on]) - f64::from(rows[k][off]);
            }
        }
    }
    at_best(
        #[inline(always)]
        || {
            let whole = h / 8 * 8 * w;
            for (inp, out) in inp.v[..whole].chunks_exact(8 * w).zip(across.v.chunks_exact_mut(8 * w)) {
                along::<8>(inp, out, w, r, held);
            }
            for (inp, out) in inp.v[whole..].chunks_exact(w).zip(across.v[whole..].chunks_exact_mut(w)) {
                along::<1>(inp, out, w, r, held);
            }
            let mut sum = vec![0.0f64; w];
            for k in -(r as i64)..=r as i64 {
                for (s, &v) in sum.iter_mut().zip(across.row(held(k, h))) {
                    *s += f64::from(v);
                }
            }
            for (y, out) in out.v.chunks_exact_mut(w).enumerate() {
                let (on, off) = (across.row((y + r + 1).min(h - 1)), across.row(y.saturating_sub(r)));
                for (((o, s), &on), &off) in out.iter_mut().zip(&mut sum).zip(on).zip(off) {
                    *o = *s as f32;
                    *s += f64::from(on) - f64::from(off);
                }
            }
        },
    );
}

/// A motion's stray pixels brought in line with their neighbours, its edges kept.
fn median3(inp: &Plane, out: &mut Plane) {
    let (w, h) = (inp.w, inp.h);
    out.fit(w, h);
    // Each row with its ends once more, and room for four at a time beyond.
    let room = w + 2 + 4;
    let mut rows = vec![0.0f32; room * 3];
    let lay = |rows: &mut [f32], k: usize, y: usize| {
        let (to, row) = (&mut rows[k * room..(k + 1) * room], inp.row(y));
        to[1..=w].copy_from_slice(row);
        (to[0], to[w + 1]) = (row[0], row[w - 1]);
    };
    lay(&mut rows, 0, 0);
    lay(&mut rows, 1, 0);
    at_best(
        #[inline(always)]
        || {
            for (y, out) in out.v.chunks_exact_mut(w).enumerate() {
                // (The three take turns: the one of two rows ago makes room for the next.)
                lay(&mut rows, (y + 2) % 3, (y + 1).min(h - 1));
                for x in (0..w).step_by(4) {
                    // SAFETY: a row's room is four beyond its last pixel's neighbour.
                    let mut p: [__m128; 9] = std::array::from_fn(#[inline(always)] |k| unsafe { _mm_loadu_ps(rows.as_ptr().add((y + k / 3) % 3 * room + x + k % 3)) });
                    // The least and the greatest of two of them put in order, until the fifth
                    // is in its place.
                    for (a, b) in [(1, 2), (4, 5), (7, 8), (0, 1), (3, 4), (6, 7), (1, 2), (4, 5), (7, 8), (0, 3), (5, 8), (4, 7), (3, 6), (1, 4), (2, 5), (4, 7), (4, 2), (6, 4), (4, 2)] {
                        (p[a], p[b]) = in_order(p[a], p[b]);
                    }
                    let mut four = [0.0f32; 4];
                    // SAFETY: as long as a register.
                    unsafe { _mm_storeu_ps(four.as_mut_ptr(), p[4]) };
                    let n = (w - x).min(4);
                    out[x..x + n].copy_from_slice(&four[..n]);
                }
            }
        },
    );
}

/// Where a plane is read for each pixel of a longer row or column: between two
/// of its own, the ends held.
fn reads(from: usize, to: usize) -> Vec<(u32, u32, f32)> {
    let s = from as f32 / to as f32;
    (0..to)
        .map(|k| {
            let at = ((k as f32 + 0.5) * s - 0.5).clamp(0.0, (from - 1) as f32);
            let first = at as usize;
            (first as u32, (first + 1).min(from - 1) as u32, at - first as f32)
        })
        .collect()
}

/// Rows of `N` planes made as long as another picture's, those last read kept:
/// one row of a small plane lies under several of a large picture.
struct Long<'a, const N: usize> {
    planes: [&'a Plane; N],
    cols: &'a [(u32, u32, f32)],
    /// Which row it is, and that row of each plane, `room` apart.
    kept: [(usize, Vec<f32>); 2],
    room: usize,
}

impl<'a, const N: usize> Long<'a, N> {
    fn new(planes: [&'a Plane; N], cols: &'a [(u32, u32, f32)]) -> Self {
        // (Read four at a time, up to three beyond the last.)
        let room = cols.len() + 3;
        Long { planes, cols, kept: std::array::from_fn(|_| (usize::MAX, vec![0.0; room * N])), room }
    }

    /// Rows `a` and `b`.
    #[inline(always)]
    fn two(&mut self, a: usize, b: usize) -> (&[f32], &[f32]) {
        let find = |kept: &[(usize, Vec<f32>); 2], y: usize| kept.iter().position(|k| k.0 == y);
        let first = find(&self.kept, a).unwrap_or_else(|| {
            let k = find(&self.kept, b).map_or(0, |b| 1 - b);
            self.lay(k, a);
            k
        });
        let second = find(&self.kept, b).unwrap_or_else(|| {
            self.lay(1 - first, b);
            1 - first
        });
        (&self.kept[first].1, &self.kept[second].1)
    }

    #[inline(always)]
    fn lay(&mut self, k: usize, y: usize) {
        let (which, out) = &mut self.kept[k];
        *which = y;
        for (out, plane) in out.chunks_exact_mut(self.room).zip(&self.planes) {
            let row = plane.row(y);
            for (o, &(a, b, t)) in out.iter_mut().zip(self.cols) {
                let a = row[a as usize];
                *o = a + (row[b as usize] - a) * t;
            }
        }
    }
}

/// A motion, both its parts: `u` across and `v` down.
#[derive(Default)]
struct Motion {
    u: Plane,
    v: Plane,
}

impl Motion {
    /// The same for a picture `w` by `h`, laid into `out`.
    fn upsampled(&self, w: usize, h: usize, out: &mut Motion) {
        let (cols, rows) = (reads(self.u.w, w), reads(self.u.h, h));
        let times = [w as f32 / self.u.w as f32, h as f32 / self.u.h as f32];
        out.u.fit(w, h);
        out.v.fit(w, h);
        let mut long = Long::new([&self.u, &self.v], &cols);
        let room = long.room;
        at_best(
            #[inline(always)]
            || {
                for (y, &(a, b, t)) in rows.iter().enumerate() {
                    let (top, bottom) = long.two(a as usize, b as usize);
                    for (k, out) in [&mut out.u, &mut out.v].into_iter().enumerate() {
                        for ((o, a), b) in out.v[y * w..(y + 1) * w].iter_mut().zip(&top[k * room..]).zip(&bottom[k * room..]) {
                            *o = (a + (b - a) * t) * times[k];
                        }
                    }
                }
            },
        );
    }
}

#[inline(always)]
fn ints(a: __m128i) -> [i32; 4] {
    let mut v = [0i32; 4];
    // SAFETY: as long as a register.
    unsafe { _mm_storeu_si128(v.as_mut_ptr().cast(), a) };
    v
}

#[inline(always)]
fn floats(a: __m128) -> [f32; 4] {
    let mut v = [0.0f32; 4];
    // SAFETY: as long as a register.
    unsafe { _mm_storeu_ps(v.as_mut_ptr(), a) };
    v
}

/// Four places in a picture so wide or high: held inside it, the pixel at or
/// before each and how far past that it is. (No number is taken for nought: what is
/// read is always there.)
#[inline(always)]
fn places(at: __m128, last: __m128) -> ([i32; 4], __m128) {
    // SAFETY: arithmetic on registers.
    unsafe {
        let at = _mm_min_ps(_mm_max_ps(at, _mm_setzero_ps()), last);
        let first = whole_of(at);
        (ints(first), _mm_sub_ps(at, _mm_cvtepi32_ps(first)))
    }
}

/// `t` of the way from `a` to `b`: `a + (b - a) * t`.
#[inline(always)]
fn toward(a: __m128, b: __m128, t: __m128) -> __m128 {
    // SAFETY: arithmetic on registers.
    unsafe { _mm_add_ps(a, _mm_mul_ps(_mm_sub_ps(b, a), t)) }
}

/// `from + m * f + n * g`.
#[inline(always)]
fn along(from: __m128, (m, f): (__m128, f32), (n, g): (__m128, f32)) -> __m128 {
    // SAFETY: arithmetic on registers.
    unsafe { _mm_add_ps(_mm_add_ps(from, _mm_mul_ps(_mm_set1_ps(f), m)), _mm_mul_ps(_mm_set1_ps(g), n)) }
}

/// Four numbers of a row from the `x`th on.
///
/// # Safety
/// The row has them.
#[inline(always)]
unsafe fn four(row: &[f32], x: usize) -> __m128 {
    debug_assert!(x + 4 <= row.len());
    _mm_loadu_ps(row.as_ptr().add(x))
}

/// A pixel's three beside one another, the `at`th.
///
/// # Safety
/// There is such a pixel.
#[inline(always)]
unsafe fn three(of: &[[f32; 4]], at: usize) -> __m128 {
    debug_assert!(at < of.len());
    _mm_loadu_ps(of.as_ptr().add(at).cast())
}

/// How far `b`, read where the motion so far takes each pixel of a row, still
/// differs from `a`, along `a`'s slopes: over all three planes. `b` has a pixel's
/// three beside one another.
#[inline(always)]
#[allow(clippy::too_many_arguments)]
fn still_apart(y: usize, (w, h): (usize, usize), a: [&[f32]; 3], ix: [&[f32]; 3], iy: [&[f32]; 3], b: &[[f32; 4]], u: &[f32], v: &[f32], xt: &mut [f32], yt: &mut [f32]) {
    let long = [&a[..], &ix[..], &iy[..]].into_iter().flatten().all(|p| p.len() == w) && [u.len(), v.len(), xt.len(), yt.len()] == [w; 4];
    assert!(long && b.len() == w * h);
    let (right, bottom) = ((w - 1) as f32, (h - 1) as f32);
    let mut x = 0;
    while x + 4 <= w {
        // SAFETY: the rows are `w` long, and `places` keeps inside the picture.
        unsafe {
            let xs = _mm_add_ps(_mm_set1_ps(x as f32), _mm_setr_ps(0.0, 1.0, 2.0, 3.0));
            let (x0, fx) = places(_mm_add_ps(xs, four(u, x)), _mm_set1_ps(right));
            let (y0, fy) = places(_mm_add_ps(_mm_set1_ps(y as f32), four(v, x)), _mm_set1_ps(bottom));
            let (fx, fy) = (floats(fx), floats(fy));
            let [mut p0, mut p1, mut p2, mut p3]: [__m128; 4] = std::array::from_fn(
                #[inline(always)]
                |k| {
                    let (x0, y0) = (x0[k] as usize, y0[k] as usize);
                    let (x1, y1) = ((x0 + 1).min(w - 1), (y0 + 1).min(h - 1));
                    let (fx, fy) = (_mm_set1_ps(fx[k]), _mm_set1_ps(fy[k]));
                    let top = toward(three(b, y0 * w + x0), three(b, y0 * w + x1), fx);
                    toward(top, toward(three(b, y1 * w + x0), three(b, y1 * w + x1), fx), fy)
                },
            );
            _MM_TRANSPOSE4_PS(&mut p0, &mut p1, &mut p2, &mut p3);
            let (mut sx, mut sy) = (_mm_setzero_ps(), _mm_setzero_ps());
            for (c, p) in [p0, p1, p2].into_iter().enumerate() {
                let d = _mm_sub_ps(p, four(a[c], x));
                sx = _mm_add_ps(sx, _mm_mul_ps(four(ix[c], x), d));
                sy = _mm_add_ps(sy, _mm_mul_ps(four(iy[c], x), d));
            }
            _mm_storeu_ps(xt.as_mut_ptr().add(x), sx);
            _mm_storeu_ps(yt.as_mut_ptr().add(x), sy);
        }
        x += 4;
    }
    for x in x..w {
        let bx = (x as f32 + u[x]).clamp(0.0, right);
        let by = (y as f32 + v[x]).clamp(0.0, bottom);
        let (x0, y0) = (bx as usize, by as usize);
        let (x1, y1) = ((x0 + 1).min(w - 1), (y0 + 1).min(h - 1));
        let (fx, fy) = (bx - x0 as f32, by - y0 as f32);
        let (p00, p10, p01, p11) = (b[y0 * w + x0], b[y0 * w + x1], b[y1 * w + x0], b[y1 * w + x1]);
        let (mut sx, mut sy) = (0.0f32, 0.0f32);
        for c in 0..3 {
            let top = p00[c] + (p10[c] - p00[c]) * fx;
            let bottom = p01[c] + (p11[c] - p01[c]) * fx;
            let d = top + (bottom - top) * fy - a[c][x];
            sx += ix[c][x] * d;
            sy += iy[c][x] * d;
        }
        (xt[x], yt[x]) = (sx, sy);
    }
}

/// Room for the planes a level's motion is worked out in, kept from one level to
/// the next: new memory costs about as much as what is written there.
#[derive(Default)]
struct Room {
    /// The slopes across and down.
    ix: Planes,
    iy: Planes,
    /// Their products, and the sums of those over each pixel's window.
    xx: Plane,
    xy: Plane,
    yy: Plane,
    sxx: Plane,
    sxy: Plane,
    syy: Plane,
    /// How far the pictures still differ along the slopes, and its sums.
    xt: Plane,
    yt: Plane,
    sxt: Plane,
    syt: Plane,
    across: Plane,
    /// The other picture, each pixel's three beside one another.
    other: Vec<[f32; 4]>,
    /// Where the next motion is laid.
    next: Motion,
}

impl Room {
    fn fit(&mut self, w: usize, h: usize) {
        for p in self.ix.iter_mut().chain(&mut self.iy).chain([&mut self.xx, &mut self.xy, &mut self.yy, &mut self.xt, &mut self.yt]) {
            p.fit(w, h);
        }
        self.other.resize(w * h, [0.0; 4]);
    }
}

/// The sum of the three planes' products at each pixel.
#[inline(always)]
fn products(p: &Planes, q: &Planes, out: &mut Plane) {
    let of = p[0].v.iter().zip(&q[0].v).zip(p[1].v.iter().zip(&q[1].v)).zip(p[2].v.iter().zip(&q[2].v));
    for (o, (((p0, q0), (p1, q1)), (p2, q2))) in out.v.iter_mut().zip(of) {
        *o = p0 * q0 + p1 * q1 + p2 * q2;
    }
}

/// The motion (u, v) that takes `a` to `b`, made better: each pixel's window
/// of slopes in `a`, in all its planes, against how far `b`, carried back by
/// the motion so far, still differs (Lucas-Kanade). Flat windows, which say
/// nothing of the motion, take it from the windows round them that say more.
fn refine(a: &Planes, b: &Planes, m: &mut Motion, iterations: usize, room: &mut Room) {
    let (w, h, r) = (a[0].w, a[0].h, 3usize);
    let lambda = 1e-4f32 * ((2 * r + 1) * (2 * r + 1)) as f32;
    room.fit(w, h);
    let Room { ix, iy, xx, xy, yy, sxx, sxy, syy, xt, yt, sxt, syt, across, other, next } = room;
    at_best(
        #[inline(always)]
        || {
            for (c, p) in a.iter().enumerate() {
                for y in 0..h {
                    let here = y * w..(y + 1) * w;
                    beside(p.row(y), &mut ix[c].v[here.clone()], #[inline(always)] |a, _, b| (b - a) * 0.5);
                    let (up, down) = (p.row(y.saturating_sub(1)), p.row((y + 1).min(h - 1)));
                    for ((o, a), b) in iy[c].v[here].iter_mut().zip(up).zip(down) {
                        *o = (b - a) * 0.5;
                    }
                }
            }
            products(ix, ix, xx);
            products(ix, iy, xy);
            products(iy, iy, yy);
            for (((o, p), q), r) in other.iter_mut().zip(&b[0].v).zip(&b[1].v).zip(&b[2].v) {
                *o = [*p, *q, *r, 0.0];
            }
        },
    );
    box_sum(xx, r, across, sxx);
    box_sum(xy, r, across, sxy);
    box_sum(yy, r, across, syy);
    for _ in 0..iterations {
        let (uu, vv) = (&m.u, &m.v);
        const PART: usize = 16;
        let mut both: Vec<_> = xt.v.chunks_mut(w * PART).zip(yt.v.chunks_mut(w * PART)).collect();
        parts(&mut both, 1, |part, both| {
            at_best(
                #[inline(always)]
                || {
                    for (xt, yt) in both {
                        for (y, (xt, yt)) in (part * PART..).zip(xt.chunks_exact_mut(w).zip(yt.chunks_exact_mut(w))) {
                            let [a, ix, iy] = [a, &*ix, &*iy].map(|p| [p[0].row(y), p[1].row(y), p[2].row(y)]);
                            still_apart(y, (w, h), a, ix, iy, other, uu.row(y), vv.row(y), xt, yt);
                        }
                    }
                },
            );
        });
        box_sum(xt, r, across, sxt);
        box_sum(yt, r, across, syt);
        at_best(
            #[inline(always)]
            || {
                let of = sxx.v.iter().zip(&sxy.v).zip(&syy.v).zip(sxt.v.iter().zip(&syt.v));
                for ((u, v), (((xx, bb), yy), (xt, yt))) in m.u.v.iter_mut().zip(&mut m.v.v).zip(of) {
                    let (aa, cc) = (xx + lambda, yy + lambda);
                    let det = aa * cc - bb * bb;
                    let du = -(cc * xt - bb * yt) / det;
                    let dv = -(aa * yt - bb * xt) / det;
                    let (nu, nv) = (*u + du.clamp(-2.0, 2.0), *v + dv.clamp(-2.0, 2.0));
                    let sure = det > 1e-12;
                    *u = if sure { nu } else { *u };
                    *v = if sure { nv } else { *v };
                }
            },
        );
    }
    // Where a window says little of the motion -- flat, or its slopes all one
    // way -- the motion of the windows round it that say more, each by how
    // much it says (the smaller of its two strengths).
    let reach = 4;
    // (In the room of what is done with.)
    let (says, says_u, says_v) = (xx, xy, yy);
    at_best(
        #[inline(always)]
        || {
            let of = sxx.v.iter().zip(&sxy.v).zip(&syy.v).zip(m.u.v.iter().zip(&m.v.v));
            for (((o, ou), ov), (((aa, bb), cc), (u, v))) in says.v.iter_mut().zip(&mut says_u.v).zip(&mut says_v.v).zip(of) {
                let half = (aa + cc) * 0.5;
                let root = ((aa - cc) * (aa - cc) * 0.25 + bb * bb).max(0.0).sqrt();
                let least = (half - root).max(0.0);
                (*o, *ou, *ov) = (least, least * u, least * v);
            }
        },
    );
    let (round, round_u, round_v) = (xt, sxt, syt);
    box_sum(says, reach, across, round);
    box_sum(says_u, reach, across, round_u);
    box_sum(says_v, reach, across, round_v);
    at_best(
        #[inline(always)]
        || {
            let of = says.v.iter().zip(&round.v).zip(round_u.v.iter().zip(&round_v.v));
            for ((u, v), ((says, round), (round_u, round_v))) in m.u.v.iter_mut().zip(&mut m.v.v).zip(of) {
                let keep = says / (says + 4.0 * lambda);
                let nu = keep * *u + (1.0 - keep) * round_u / round;
                let nv = keep * *v + (1.0 - keep) * round_v / round;
                let said = *round > 1e-12;
                *u = if said { nu } else { *u };
                *v = if said { nv } else { *v };
            }
        },
    );
    median3(&m.u, &mut next.u);
    median3(&m.v, &mut next.v);
    std::mem::swap(m, next);
}

/// Finest first, each half the one before, down to about 16 pixels.
fn pyramid(base: &Planes) -> Vec<Planes> {
    let each = |of: &Planes, f: fn(&Plane) -> Plane| -> Planes { [f(&of[0]), f(&of[1]), f(&of[2])] };
    let mut levels = vec![each(base, smoothed)];
    while levels.len() < 7 && levels.last().is_some_and(|l| l[0].w.min(l[0].h) >= 16) {
        let next = each(levels.last().expect("a level"), halved);
        levels.push(next);
    }
    levels
}

/// From the coarsest level, where a long move is a short one, to the finest.
fn motion_between(from: &[Planes], to: &[Planes], room: &mut Room) -> Motion {
    let mut m = Motion::default();
    for level in (0..from.len()).rev() {
        let (a, b) = (&from[level], &to[level]);
        let (w, h) = (a[0].w, a[0].h);
        if m.u.w == 0 {
            m = Motion { u: Plane::new(w, h), v: Plane::new(w, h) };
        } else {
            m.upsampled(w, h, &mut room.next);
            std::mem::swap(&mut m, &mut room.next);
        }
        refine(a, b, &mut m, if level == 0 { 3 } else { 4 }, room);
    }
    m
}

/// `a` to `b` and `b` to `a`, at the size the motion is found at.
struct Flows {
    forward: Motion,
    backward: Motion,
}

/// Both of two things: at the same time, but on a thread that draws.
fn both<A: Send, B: Send>(a: impl FnOnce() -> A + Send, b: impl FnOnce() -> B + Send) -> (A, B) {
    if draws() {
        (a(), b())
    } else {
        rayon::join(a, b)
    }
}

/// What the motion of a picture is found on.
fn small(look: &Look) -> Vec<Planes> {
    let (w, h) = working_size(look.w, look.h);
    pyramid(&channels_of(look, w, h))
}

fn flows_between(a: &[Planes], b: &[Planes]) -> Flows {
    let (forward, backward) = if draws() {
        // (One after the other, in the same room.)
        let mut room = Room::default();
        (motion_between(a, b, &mut room), motion_between(b, a, &mut room))
    } else {
        rayon::join(|| motion_between(a, b, &mut Room::default()), || motion_between(b, a, &mut Room::default()))
    };
    Flows { forward, backward }
}

fn flows_for(a: &Look, b: &Look) -> Flows {
    let (a, b) = both(|| small(a), || small(b));
    flows_between(&a, &b)
}

/// The motion found from `a` to `b`: for each pixel of a small copy of `a`,
/// how far it moves, in pixels of that copy. `scale` is the copy's size over
/// `a`'s.
#[derive(Clone, Debug, Default)]
pub struct PixelFlow {
    pub width: usize,
    pub height: usize,
    pub scale: f64,
    pub dx: Vec<f32>,
    pub dy: Vec<f32>,
}

impl PixelFlow {
    /// At a pixel of `a` itself, in pixels of `a`.
    pub fn at(&self, x: f64, y: f64) -> (f32, f32) {
        if self.width == 0 || self.height == 0 || !(self.scale > 0.0) || self.dx.len() != self.width * self.height || self.dy.len() != self.dx.len() {
            return (0.0, 0.0);
        }
        let (wx, wy) = (((x + 0.5) * self.scale - 0.5) as f32, ((y + 0.5) * self.scale - 0.5) as f32);
        let read = |values: &[f32]| -> f32 {
            let cx = wx.clamp(0.0, (self.width - 1) as f32);
            let cy = wy.clamp(0.0, (self.height - 1) as f32);
            let (x0, y0) = (cx as usize, cy as usize);
            let (x1, y1) = ((x0 + 1).min(self.width - 1), (y0 + 1).min(self.height - 1));
            let (fx, fy) = (cx - x0 as f32, cy - y0 as f32);
            let value = |px: usize, py: usize| values[py * self.width + px];
            let top = value(x0, y0) + (value(x1, y0) - value(x0, y0)) * fx;
            let bottom = value(x0, y1) + (value(x1, y1) - value(x0, y1)) * fx;
            top + (bottom - top) * fy
        };
        ((f64::from(read(&self.dx)) / self.scale) as f32, (f64::from(read(&self.dy)) / self.scale) as f32)
    }
}

/// pixelMotionFlow.
pub fn pixel_motion_flow(a: &Image, b: &Image) -> PixelFlow {
    if a.is_null() || b.is_null() || (a.w, a.h) != (b.w, b.h) {
        return PixelFlow::default();
    }
    let (width, height) = working_size(a.w, a.h);
    let (pa, pb) = both(|| small(&Look::of(a)), || small(&Look::of(b)));
    let forward = motion_between(&pa, &pb, &mut Room::default());
    PixelFlow { width, height, scale: width as f64 / a.w as f64, dx: forward.u.v, dy: forward.v.v }
}

/// The `at`th pixel and the one after it, as four numbers each.
///
/// # Safety
/// The picture has both.
#[inline(always)]
unsafe fn pair<const OPAQUE: bool>(look: &Look, at: usize) -> (__m128, __m128) {
    debug_assert!(at * 4 + 8 <= look.data.len());
    let none = _mm_setzero_si128();
    let mut bytes = _mm_loadl_epi64(look.data.as_ptr().add(at * 4).cast());
    if !OPAQUE {
        bytes = _mm_or_si128(bytes, _mm_set1_epi32(look.full as i32));
    }
    let wide = _mm_unpacklo_epi8(bytes, none);
    (_mm_cvtepi32_ps(_mm_unpacklo_epi16(wide, none)), _mm_cvtepi32_ps(_mm_unpackhi_epi16(wide, none)))
}

/// Four of a picture's places, each read from the four pixels round it by how
/// near it is to them.
///
/// The last column is read as all of the way to it from the one before, and so
/// the last row: there is always a next one then, and `0 * p + 1 * q` is `q`.
///
/// # Safety
/// The picture has two rows and two columns to read, be it only one that counts.
#[inline(always)]
unsafe fn four_of<const OPAQUE: bool>(look: &Look, x: __m128, y: __m128) -> [__m128; 4] {
    #[inline(always)]
    fn split(at: __m128, n: usize) -> ([i32; 4], __m128) {
        // SAFETY: arithmetic on registers.
        unsafe {
            let at = _mm_min_ps(_mm_max_ps(at, _mm_setzero_ps()), _mm_set1_ps((n - 1) as f32));
            let first = whole_of(at);
            // (One less where it is the last: what is so is all ones, which is -1.)
            let first = _mm_add_epi32(first, _mm_cmpgt_epi32(first, _mm_set1_epi32(n.saturating_sub(2) as i32)));
            (ints(first), _mm_sub_ps(at, _mm_cvtepi32_ps(first)))
        }
    }
    let ((x0, fx), (y0, fy)) = (split(x, look.w), split(y, look.h));
    let one = _mm_set1_ps(1.0);
    let (gx, gy) = (_mm_sub_ps(one, fx), _mm_sub_ps(one, fy));
    // How near each is to its four, those beside one another.
    let (mut n0, mut n1, mut n2, mut n3) = (_mm_mul_ps(gx, gy), _mm_mul_ps(fx, gy), _mm_mul_ps(gx, fy), _mm_mul_ps(fx, fy));
    _MM_TRANSPOSE4_PS(&mut n0, &mut n1, &mut n2, &mut n3);
    let near = [n0, n1, n2, n3];
    std::array::from_fn(
        #[inline(always)]
        |k| {
            let at = y0[k] as usize * look.line + x0[k] as usize;
            let ((p00, p10), (p01, p11), n) = (pair::<OPAQUE>(look, at), pair::<OPAQUE>(look, at + look.line), near[k]);
            let sum = _mm_add_ps(_mm_mul_ps(p00, _mm_shuffle_ps::<0x00>(n, n)), _mm_mul_ps(p10, _mm_shuffle_ps::<0x55>(n, n)));
            let sum = _mm_add_ps(sum, _mm_mul_ps(p01, _mm_shuffle_ps::<0xAA>(n, n)));
            _mm_add_ps(sum, _mm_mul_ps(p11, _mm_shuffle_ps::<0xFF>(n, n)))
        },
    )
}

/// How a moment between two pictures is carried and mixed from them: by how much
/// of each motion, there and back, along each to the first and on to the second;
/// and how much of the first and of the second.
struct Mix {
    first: (f32, f32),
    second: (f32, f32),
    keep: f32,
    ft: f32,
    /// The motion's size over the picture's, across and down.
    sx: f32,
    sy: f32,
}

/// Row `y` of the moment. `top` and `bottom` are the rows of the four planes of
/// motion that it lies between, `fy` of the way, each made as long as this and
/// `room` apart. With `OPAQUE` neither picture has any alpha.
///
/// # Safety
/// Those have room for three beyond the last, and each picture two rows and two
/// columns to read.
#[inline(always)]
#[allow(clippy::too_many_arguments)]
unsafe fn carried_row<const OPAQUE: bool>(a: &Look, b: &Look, mix: &Mix, y: usize, (top, bottom, fy): (&[f32], &[f32], f32), room: usize, out: &mut [u8]) {
    let w = a.w;
    for x in (0..w).step_by(4) {
        // The motion here: of the four planes, across and down by turns.
        let [fu, fv, gu, gv]: [__m128; 4] = std::array::from_fn(
            #[inline(always)]
            |n| {
                let v = toward(four(top, n * room + x), four(bottom, n * room + x), _mm_set1_ps(fy));
                _mm_div_ps(v, _mm_set1_ps(if n % 2 == 0 { mix.sx } else { mix.sy }))
            },
        );
        let xs = _mm_add_ps(_mm_set1_ps(x as f32), _mm_setr_ps(0.0, 1.0, 2.0, 3.0));
        let ys = _mm_set1_ps(y as f32);
        let ((fa, ga), (fb, gb)) = (mix.first, mix.second);
        let pa = four_of::<OPAQUE>(a, along(xs, (fu, fa), (gu, ga)), along(ys, (fv, fa), (gv, ga)));
        let pb = four_of::<OPAQUE>(b, along(xs, (fu, fb), (gu, gb)), along(ys, (fv, fb), (gv, gb)));
        // Mixed and rounded, and no colour above the pixel's alpha.
        let made: [__m128i; 4] = std::array::from_fn(
            #[inline(always)]
            |k| {
                let v = _mm_add_ps(_mm_mul_ps(pa[k], _mm_set1_ps(mix.keep)), _mm_mul_ps(pb[k], _mm_set1_ps(mix.ft)));
                let v = _mm_min_ps(_mm_add_ps(v, _mm_set1_ps(0.5)), _mm_set1_ps(255.0));
                whole_of(if OPAQUE { v } else { _mm_min_ps(v, _mm_shuffle_ps::<0xFF>(v, v)) })
            },
        );
        let mut bytes = _mm_packus_epi16(_mm_packs_epi32(made[0], made[1]), _mm_packs_epi32(made[2], made[3]));
        if OPAQUE {
            bytes = _mm_or_si128(bytes, _mm_set1_epi32(0xff00_0000u32 as i32));
        }
        if let Some(out) = out.get_mut(x * 4..x * 4 + 16) {
            _mm_storeu_si128(out.as_mut_ptr().cast(), bytes);
        } else {
            let mut last = [0u8; 16];
            _mm_storeu_si128(last.as_mut_ptr().cast(), bytes);
            out[x * 4..].copy_from_slice(&last[..(w - x) * 4]);
        }
    }
}

/// Both pictures carried along the motion between them and mixed, `t` of the way
/// from `a` to `b`.
fn carried(a: &Look, b: &Look, f: &Flows, t: f64) -> Vec<u8> {
    let (w, h) = (a.w, a.h);
    // One row or column alone has no next one to be read beside it: a rim of
    // nothing then, of which it is given nought.
    let rims: [Vec<u8>; 2] = if w > 1 && h > 1 {
        Default::default()
    } else {
        let after = |row: &'static [u8], n: usize| std::iter::repeat_n(row, n).flatten().copied();
        [a, b].map(|p| p.data[..w * h * 4].chunks_exact(w * 4).flat_map(|row| row.iter().copied().chain([0; 4])).chain(after(&[0; 4], w + 1)).collect())
    };
    let [a, b] = [(a, &rims[0]), (b, &rims[1])].map(|(p, rim)| if rim.is_empty() { *p } else { Look { line: w + 1, data: rim, ..*p } });
    assert!([a, b].iter().all(|p| (p.w, p.h) == (w, h) && p.line > 1 && p.data.len() >= p.line * h.max(2) * 4));
    let working = (f.forward.u.w, f.forward.u.h);
    let (sx, sy) = (working.0 as f32 / w as f32, working.1 as f32 / h as f32);
    let (ft, keep) = (t as f32, 1.0 - t as f32);
    // Where each pixel of the moment between was in either picture, from the
    // motion both ways (as in Jiang et al., "Super SloMo", 2018): along a
    // steady move, a t of the way back to `a` and the rest of the way on to `b`.
    let (fa, ga, fb, gb) = (-keep * ft, ft * ft, keep * keep, -ft * keep);
    let mix = Mix { first: (fa, ga), second: (fb, gb), keep, ft, sx, sy };
    let opaque = a.full != 0 && b.full != 0;
    let (cols, rows) = (reads(working.0, w), reads(working.1, h));
    let mut out = vec![0u8; w * h * 4];
    const PART: usize = 16;
    out.par_chunks_mut(w * 4 * PART).enumerate().for_each(|(part, out)| {
        at_best(
            #[inline(always)]
            || {
                let mut long = Long::new([&f.forward.u, &f.forward.v, &f.backward.u, &f.backward.v], &cols);
                let room = long.room;
                for (y, out) in (part * PART..).zip(out.chunks_exact_mut(w * 4)) {
                    let (first, next, fy) = rows[y];
                    let (top, bottom) = long.two(first as usize, next as usize);
                    // SAFETY: a row has that room (`Long`), and the pictures were looked at above.
                    unsafe {
                        if opaque {
                            carried_row::<true>(&a, &b, &mix, y, (top, bottom, fy), room, out);
                        } else {
                            carried_row::<false>(&a, &b, &mix, y, (top, bottom, fy), room, out);
                        }
                    }
                }
            },
        );
    });
    out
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
    let (la, lb) = (Look::of(a), Look::of(b));
    Image { w: a.w, h: a.h, rgba: carried(&la, &lb, &flows_for(&la, &lb), t) }
}

/// What a picture's motion is found on, and the motion between two: each worked out
/// by whoever wants it first.
type Small = Arc<OnceLock<Vec<Planes>>>;
type Found = Arc<OnceLock<Flows>>;

/// What is known, or being found, of pictures of footage: for as long as whoever
/// read them keeps them.
struct Known {
    pictures: Vec<(Weak<Vec<u8>>, Small)>,
    motions: Vec<([Weak<Vec<u8>>; 2], Found)>,
}

/// The frames of a slowed-down layer that fall between the same two pictures come
/// one after another, each to another thread: they are given the same motion. And
/// the second of two is the first of the next two.
fn known_of(first: &Picture, second: &Picture) -> ([Small; 2], Found) {
    static KNOWN: Mutex<Known> = Mutex::new(Known { pictures: Vec::new(), motions: Vec::new() });
    let mut known = KNOWN.lock().unwrap_or_else(PoisonError::into_inner);
    // (A picture gone has left its place, and no other can have taken it while it
    // stands here: the place is freed with the last that points to it.)
    let there = |p: &Weak<Vec<u8>>| p.strong_count() > 0;
    let same = |p: &Weak<Vec<u8>>, q: &Picture| std::ptr::eq(p.as_ptr(), Arc::as_ptr(&q.data));
    known.pictures.retain(|(p, _)| there(p));
    known.motions.retain(|(two, _)| two.iter().all(there));
    let small = [first, second].map(|of| {
        if let Some((_, small)) = known.pictures.iter().find(|(p, _)| same(p, of)) {
            return small.clone();
        }
        let small = Small::default();
        known.pictures.push((Arc::downgrade(&of.data), small.clone()));
        small
    });
    if let Some((_, found)) = known.motions.iter().find(|([a, b], _)| same(a, first) && same(b, second)) {
        return (small, found.clone());
    }
    let found = Found::default();
    known.motions.push(([first, second].map(|p| Arc::downgrade(&p.data)), found.clone()));
    (small, found)
}

/// A picture between two of footage's: which, how far from the first, and the
/// motion that carries them (Frame Blending's Pixel Motion). It is made (`made`) by
/// the thread that draws with it, not by the one that reads the footage: so one
/// clip slowed down does not hold up all the frames ahead.
#[derive(Clone)]
pub struct Between {
    first: Picture,
    second: Picture,
    amount: f64,
    small: [Small; 2],
    motion: Found,
}

impl Between {
    /// None where there is nothing to carry: at either's own place, or two that
    /// are not alike in size (the nearer of them then).
    pub fn new(first: &Picture, second: &Picture, amount: f64) -> Result<Between, Picture> {
        let t = if amount.is_finite() { amount.clamp(0.0, 1.0) } else { 0.0 };
        let (a, b) = (Look::footage(first), Look::footage(second));
        let whole = if b.is_null() {
            Some(first)
        } else if a.is_null() {
            Some(second)
        } else if (a.w, a.h) != (b.w, b.h) {
            Some(if t < 0.5 { first } else { second })
        } else if t <= 0.0 {
            Some(first)
        } else if t >= 1.0 {
            Some(second)
        } else {
            None
        };
        match whole {
            Some(p) => Err(p.clone()),
            None => {
                let (small, motion) = known_of(first, second);
                Ok(Between { first: first.clone(), second: second.clone(), amount: t, small, motion })
            }
        }
    }

    /// The pixels of the two it is between, and how far it is from the first.
    pub fn of(&self) -> [&Arc<Vec<u8>>; 2] {
        [&self.first.data, &self.second.data]
    }

    pub fn amount(&self) -> f64 {
        self.amount
    }

    /// How large it is.
    pub fn size(&self) -> (u32, u32) {
        (self.first.width, self.first.height)
    }

    /// Whether it may have pixels that are not opaque.
    pub fn alpha(&self) -> bool {
        self.first.alpha || self.second.alpha
    }

    pub fn made(&self) -> Picture {
        let (a, b) = (Look::footage(&self.first), Look::footage(&self.second));
        let flows = self.motion.get_or_init(|| {
            let [first, second] = &self.small;
            let (first, second) = both(|| first.get_or_init(|| small(&a)), || second.get_or_init(|| small(&b)));
            flows_between(first, second)
        });
        Picture::new(self.first.width, self.first.height, carried(&a, &b, flows, self.amount), self.alpha())
    }
}

/// The same worked out pixel by pixel, for the tests to compare with.
#[cfg(test)]
#[path = "pixelmotion_plain.rs"]
mod plain;

#[cfg(test)]
mod tests {
    use super::*;

    /// A picture of a bright square on a textured ground, the square's left edge at `left`.
    fn scene(w: usize, h: usize, left: f64) -> Image {
        let mut rgba = vec![0u8; w * h * 4];
        for y in 0..h {
            for x in 0..w {
                let ground = 90.0 + 30.0 * ((x as f64 * 0.37).sin() * (y as f64 * 0.29).cos());
                let inside = (x as f64 + 0.5 - left).abs() < 14.0 && (y as f64 - h as f64 / 2.0).abs() < 14.0;
                let v = if inside { 220.0 + 15.0 * ((x as f64 - left) * 0.9).sin() } else { ground };
                let o = (y * w + x) * 4;
                rgba[o] = v as u8;
                rgba[o + 1] = (v * 0.8) as u8;
                rgba[o + 2] = (v * 0.6) as u8;
                rgba[o + 3] = 255;
            }
        }
        Image { w, h, rgba }
    }

    #[test]
    fn a_smaller_picture_is_the_mean_of_what_it_covers() {
        let mut img = Image { w: 4, h: 2, rgba: vec![0; 4 * 2 * 4] };
        for i in 0..8 {
            img.rgba[i * 4] = if i % 4 < 2 { 0 } else { 200 };
            img.rgba[i * 4 + 3] = 255;
        }
        let small = resized(&img, 2, 1);
        assert_eq!((small.w, small.h), (2, 1));
        assert_eq!(small.rgba[0], 0);
        assert_eq!(small.rgba[4], 200);
        assert_eq!(small.rgba[3], 255);
        // Bigger: read between the pixels, the ends held.
        let big = resized(&small, 4, 1);
        assert_eq!(big.rgba[0], 0);
        assert!(big.rgba[4] < big.rgba[8], "{} {}", big.rgba[4], big.rgba[8]);
        assert_eq!(big.rgba[12], 200);
    }

    #[test]
    fn the_motion_of_a_square_is_found_and_the_frame_between_puts_it_halfway() {
        let (a, b) = (scene(96, 64, 30.0), scene(96, 64, 38.0));
        let flow = pixel_motion_flow(&a, &b);
        assert_eq!((flow.width, flow.height), (96, 64));
        // A pixel in the middle of the square goes 8 to the right.
        let (u, v) = flow.at(30.0, 32.0);
        assert!((u - 8.0).abs() < 1.6, "u {u}");
        assert!(v.abs() < 1.0, "v {v}");
        // Halfway, the square (28 wide, its middle at 30 and then 38) stands about 20 to 48: where the
        // one picture has it and the other has not, it is there in full, not half-mixed.
        let half = pixel_motion_frame(&a, &b, 0.5);
        let at = |img: &Image, x: usize| img.rgba[(32 * img.w + x) * 4];
        assert!(at(&half, 34) > 150, "{}", at(&half, 34));
        assert!(at(&half, 12) < 150 && at(&half, 56) < 150);
        // The ends are the pictures themselves, and one of another size gives the nearer.
        assert_eq!(pixel_motion_frame(&a, &b, 0.0).rgba, a.rgba);
        assert_eq!(pixel_motion_frame(&a, &b, 1.0).rgba, b.rgba);
        let other = scene(80, 64, 30.0);
        assert_eq!(pixel_motion_frame(&a, &other, 0.7).rgba, other.rgba);
        assert!(pixel_motion_flow(&a, &other).dx.is_empty());
    }

    /// Any numbers, the same every time.
    fn noise(seed: u32) -> impl FnMut() -> u8 {
        let mut x = seed | 1;
        move || {
            x ^= x << 13;
            x ^= x >> 17;
            x ^= x << 5;
            (x >> 11) as u8
        }
    }

    /// A picture of patches that move by `by`, noise over all of it, some of it not opaque.
    fn moving(w: usize, h: usize, by: (f64, f64), seed: u32) -> Image {
        let mut any = noise(seed);
        let mut rgba = vec![0u8; w * h * 4];
        for y in 0..h {
            for x in 0..w {
                let (u, v) = ((x as f64 - by.0) * 0.13, (y as f64 - by.1) * 0.11);
                let a = if (u + v).sin() > 0.9 { 90 + any() / 2 } else { 255 };
                let o = (y * w + x) * 4;
                for (c, s) in [(0, 1.0), (1, 1.7), (2, 0.6)] {
                    let v = 127.0 + 90.0 * ((u * s).sin() * (v * s).cos()) + f64::from(any()) / 8.0 - 16.0;
                    rgba[o + c] = (v.clamp(0.0, 255.0) as u8).min(a);
                }
                rgba[o + 3] = a;
            }
        }
        Image { w, h, rgba }
    }

    #[test]
    fn many_pixels_at_once_give_what_one_by_one_do() {
        // Larger than the motion is found at, as large, smaller; odd sizes, and tiny ones.
        for (k, (w, h)) in [(1280, 720), (853, 480), (512, 288), (511, 289), (97, 61), (40, 17), (18, 33), (7, 5), (3, 2), (1, 9), (1, 1)].into_iter().enumerate() {
            let (a, b) = (moving(w, h, (0.0, 0.0), 7 + k as u32), moving(w, h, (5.3, -2.1), 99 + k as u32));
            for t in [0.25, 0.5, 0.8] {
                assert!(pixel_motion_frame(&a, &b, t).rgba == plain::pixel_motion_frame(&a, &b, t).rgba, "{w}x{h} at {t}");
            }
            let (now, was) = (pixel_motion_flow(&a, &b), plain::pixel_motion_flow(&a, &b));
            assert!((now.width, now.height, now.scale) == (was.width, was.height, was.scale) && now.dx == was.dx && now.dy == was.dy, "{w}x{h}");
            for (to_w, to_h) in [(w * 2 / 3 + 1, h / 3 + 1), (w + 5, h * 2), (w / 7 + 1, h + 3)] {
                assert!(resized(&a, to_w, to_h).rgba == plain::resized(&a, to_w, to_h).rgba, "{w}x{h} as {to_w}x{to_h}");
            }
        }
    }

    #[test]
    fn a_frame_between_two_pictures_of_footage_is_made_of_a_motion_found_once() {
        let (a, b) = (moving(320, 180, (0.0, 0.0), 3), moving(320, 180, (4.0, 1.0), 4));
        // As footage has it: blue first, and nothing said of an alpha there is none of.
        let footage = |img: &Image, alpha: bool| {
            let mut data = img.rgba.clone();
            for px in data.chunks_exact_mut(4) {
                px.swap(0, 2);
            }
            Picture::new(img.w as u32, img.h as u32, data, alpha)
        };
        for alpha in [false, true] {
            let (first, second) = (footage(&a, alpha), footage(&b, alpha));
            let whole = |img: &Picture| Image::new(img.width as usize, img.height as usize, img.to_rgba());
            let between = |t: f64| Between::new(&first, &second, t).ok().expect("one between them");
            let (some, more) = (between(0.3), between(0.7));
            assert!(Arc::ptr_eq(&some.motion, &more.motion) && some.motion.get().is_none());
            assert!(some.alpha() == alpha && some.size() == (320, 180));
            for (one, t) in [(&some, 0.3), (&more, 0.7)] {
                let made = one.made();
                assert!(made.to_rgba() == plain::pixel_motion_frame(&whole(&first), &whole(&second), t).rgba, "alpha {alpha} at {t}");
            }
            assert!(some.motion.get().is_some());
            // The other way about is another motion; and one of its pictures gone, it is too.
            let back = Between::new(&second, &first, 0.3).ok().expect("one between them");
            assert!(!Arc::ptr_eq(&some.motion, &back.motion));
            // At their own places, and beside one of another size, they are as they are.
            assert!(Between::new(&first, &second, 0.0).is_err_and(|p| Arc::ptr_eq(&p.data, &first.data)));
            assert!(Between::new(&first, &second, 1.0).is_err_and(|p| Arc::ptr_eq(&p.data, &second.data)));
            let small = Picture::new(2, 1, vec![9; 8], alpha);
            assert!(Between::new(&first, &small, 0.7).is_err_and(|p| p.width == 2));
        }
    }

    /// How long one takes: `cargo test --release -p wavy_media how_long -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn how_long_a_frame_between_takes() {
        let (a, b) = (moving(1920, 1080, (0.0, 0.0), 3), moving(1920, 1080, (14.0, 3.0), 4));
        let one = rayon::ThreadPoolBuilder::new().num_threads(1).build().expect("a thread");
        let of = |what: &str, f: &(dyn Fn() + Sync)| {
            let least = (0..5).map(|_| one.install(|| { let at = std::time::Instant::now(); f(); at.elapsed().as_secs_f64() * 1000.0 })).fold(f64::MAX, f64::min);
            println!("{what}: {least:.2} ms");
        };
        let (la, lb) = (Look::of(&a), Look::of(&b));
        let flows = flows_for(&la, &lb);
        of("plain, all of it", &|| drop(plain::pixel_motion_frame(&a, &b, 0.4)));
        of("all of it", &|| drop(pixel_motion_frame(&a, &b, 0.4)));
        of("  made small", &|| drop(channels_of(&la, 512, 288)));
        let (pa, pb) = (pyramid(&channels_of(&la, 512, 288)), pyramid(&channels_of(&lb, 512, 288)));
        of("  its levels", &|| drop(pyramid(&pa[0])));
        let room = Mutex::new(Room::default());
        of("  the motion one way", &|| drop(motion_between(&pa, &pb, &mut room.lock().expect("a room"))));
        of("  carried and mixed", &|| drop(carried(&la, &lb, &flows, 0.4)));
        let (oa, ob) = (Look { full: 0xff00_0000, ..la }, Look { full: 0xff00_0000, ..lb });
        of("  the same, opaque", &|| drop(carried(&oa, &ob, &flows, 0.4)));
        let p = pa[0][0].clone();
        let (mut across, mut out) = (p.clone(), p.clone());
        let place = Mutex::new(Plane::default());
        of("    one median", &|| median3(&p, &mut place.lock().expect("a place")));
        let at = std::time::Instant::now();
        for _ in 0..100 { box_sum(&p, 3, &mut across, &mut out); }
        println!("    one box sum: {:.3} ms", at.elapsed().as_secs_f64() * 10.0);
    }
}
