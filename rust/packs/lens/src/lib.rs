//! Wavy-Lens.wfx: what lenses and cameras do to a picture, and a few plain
//! generators -- Spin Blur, Lens Blur and Median; Lens Distortion, Spherize,
//! Offset and Corner Pin; Four-Color Gradient, Checkerboard, Grid and Lens
//! Flare; Long Shadow and Strobe (plugins/pack_lens.cpp, moved term for term).
//! The samplers, the blurs' inner loops, the median and the flare worked in SSE
//! in the C++, and Four-Color Gradient weighed its four points at once; here
//! too, with the same instructions in the same order.
//!
//! A place on the layer is a point control in percent of the layer's box,
//! from its top left corner; sizes are layer pixels, times the raster's scale.

#![allow(clippy::too_many_arguments)]

mod median;

use wavy_lanes::*;
use std::ffi::{c_char, c_void, CStr, CString};
use std::sync::OnceLock;

use wavy_sdk::{each_row, quick};
use wavy_sdk::noise::{any, run, whole as whole_of, Run, RUN};
use wavy_sdk::{
    angle, choice, clamp, color, divided, export_effects, for_rows, group, group_end, lround, lround_f64, max, min, number, raster_place,
    reads_all, reads_like, runs, text, toggle, trunc_f64_i32, trunc_i32, value, values, Context, Effect, Parameter, Pixels, Scratch, Shared, Shared32,
    SQUARE, WFX_CONTROL_DIMMED, WFX_MOVES_ALONE, WFX_PER_PIXEL, WFX_POINT, WFX_PREMULTIPLIED, WFX_WHOLE_LAYER, WFX_SEES_TIMES,
};

const PI: f64 = std::f64::consts::PI;
/// How far from the box's corner a point may be put, in percent of the box.
const SPOT_LIMIT: f64 = 1000.0;

extern "C" {
    // The C library's own, as the C++ called them.
    fn pow(x: f64, y: f64) -> f64;
    fn hypot(x: f64, y: f64) -> f64;
}
fn pow_c(x: f64, y: f64) -> f64 {
    // SAFETY: a pure function of two numbers.
    unsafe { pow(x, y) }
}
fn hypot_c(x: f64, y: f64) -> f64 {
    // SAFETY: a pure function of two numbers.
    unsafe { hypot(x, y) }
}

/// The context read and the depth checked; a picture of no size is the
/// caller's to answer (these effects say 0 for it).
unsafe fn begin<'a>(v: *const f32, n: i32, context: *const Context) -> Option<(&'a [f32], Context)> {
    let context = Context::read(context)?;
    if context.depth != 32 {
        return None;
    }
    Some((values(v, n), context))
}
fn whole(v: &[f32], index: usize, fallback: i32) -> i32 {
    lround(value(v, index, fallback as f32))
}
fn scale_of(context: &Context) -> f64 {
    if context.scale > 0.0 {
        context.scale
    } else {
        1.0
    }
}
/// GLSL's mix(), in the same order, so process() and the shader round alike.
#[inline(always)]
fn mixf(a: f32, b: f32, t: f32) -> f32 {
    a * (1.0 - t) + b * t
}
/// The shaders' wavyHash and wavyRandom (SDK 10), to the bit.
#[inline(always)]
fn wavy_hash(x: u32) -> u32 {
    let x = x ^ (x >> 16);
    let x = x.wrapping_mul(0x7feb352d);
    let x = x ^ (x >> 15);
    let x = x.wrapping_mul(0x846ca68b);
    x ^ (x >> 16)
}
fn wavy_random(x: i32, y: i32, seed: f32) -> f32 {
    let h = wavy_hash(x as u32 ^ wavy_hash(y as u32 ^ wavy_hash(seed.to_bits())));
    (h >> 8) as f32 * (1.0 / 16777216.0)
}
/// The picture as it came in.
fn copy_of(pixels: Pixels, width: i32, height: i32, context: &Context) -> Scratch {
    let mut kept = Scratch::new(width.max(0) as usize * 4 * height.max(0) as usize);
    copy_into(Shared32(kept.as_mut_ptr()), pixels, width, height, context);
    kept
}
/// The same into a picture there is already: so much of it as holds anything
/// (`Context::given`).
fn copy_into(copy: Shared32, pixels: Pixels, width: i32, height: i32, context: &Context) {
    let across = width.max(0) as usize;
    let given = context.given();
    for_rows(context, height, #[inline(always)] |begin, end| {
        for y in begin..end {
            for (from, to) in runs(given, y as usize, across) {
                // SAFETY: row y of the host's picture and of the copy, this worker's alone.
                unsafe { std::ptr::copy_nonoverlapping(pixels.row_ptr(y).add(from * 4), copy.at((y as usize * across + from) * 4), (to - from) * 4) };
            }
        }
    });
}

// ---- four at a time ------------------------------------------------------------------
// Exponentials, logarithms and arc tangents for the per-pixel loops, four at a
// time in SSE registers, as the C++ had them (within 1e-7, 4e-6 and 3e-7
// radians of the library's).
#[inline(always)]
unsafe fn log2x4(x: __m128) -> __m128 {
    let bits = _mm_castps_si128(x);
    let mut e = _mm_sub_epi32(_mm_srli_epi32::<23>(bits), _mm_set1_epi32(127));
    let mut m = _mm_castsi128_ps(_mm_or_si128(_mm_and_si128(bits, _mm_set1_epi32(0x007fffff)), _mm_set1_epi32(0x3f800000)));
    let big = _mm_cmpgt_ps(m, _mm_set1_ps(1.41421356));
    m = _mm_or_ps(_mm_andnot_ps(big, m), _mm_and_ps(big, _mm_mul_ps(m, _mm_set1_ps(0.5))));
    e = _mm_sub_epi32(e, _mm_castps_si128(big)); // all ones where it was halved: one more
    let one = _mm_set1_ps(1.0);
    let t = _mm_div_ps(_mm_sub_ps(m, one), _mm_add_ps(m, one));
    let t2 = _mm_mul_ps(t, t);
    let mut p = _mm_add_ps(_mm_set1_ps(1.0 / 7.0), _mm_mul_ps(t2, _mm_set1_ps(1.0 / 9.0)));
    p = _mm_add_ps(_mm_set1_ps(1.0 / 5.0), _mm_mul_ps(t2, p));
    p = _mm_add_ps(_mm_set1_ps(1.0 / 3.0), _mm_mul_ps(t2, p));
    p = _mm_add_ps(one, _mm_mul_ps(t2, p));
    _mm_add_ps(_mm_cvtepi32_ps(e), _mm_mul_ps(_mm_mul_ps(_mm_mul_ps(_mm_set1_ps(2.0), t), p), _mm_set1_ps(1.44269504)))
}
#[inline(always)]
unsafe fn exp2x4(y: __m128) -> __m128 {
    let y = _mm_min_ps(_mm_max_ps(y, _mm_set1_ps(-126.0)), _mm_set1_ps(126.0));
    let i = _mm_cvtps_epi32(y);
    let f = _mm_sub_ps(y, _mm_cvtepi32_ps(i));
    let mut p = _mm_set1_ps(1.535336188319500e-4);
    p = _mm_add_ps(_mm_mul_ps(p, f), _mm_set1_ps(1.339887440266574e-3));
    p = _mm_add_ps(_mm_mul_ps(p, f), _mm_set1_ps(9.618437357674640e-3));
    p = _mm_add_ps(_mm_mul_ps(p, f), _mm_set1_ps(5.550332471162809e-2));
    p = _mm_add_ps(_mm_mul_ps(p, f), _mm_set1_ps(2.402264791363012e-1));
    p = _mm_add_ps(_mm_mul_ps(p, f), _mm_set1_ps(6.931472028550421e-1));
    p = _mm_add_ps(_mm_mul_ps(p, f), _mm_set1_ps(1.0));
    _mm_mul_ps(p, _mm_castsi128_ps(_mm_slli_epi32::<23>(_mm_add_epi32(i, _mm_set1_epi32(127)))))
}
/// `log2x4` and `exp2x4` a number at a time, to the same bit: in a loop over many the
/// processor works them out as many at once as it can.
#[inline(always)]
fn log2_of(x: f32) -> f32 {
    let bits = x.to_bits();
    let m = f32::from_bits(bits & 0x007fffff | 0x3f800000);
    let big = m > 1.41421356;
    let m = if big { m * 0.5 } else { m };
    let e = (bits >> 23) as i32 - 127 + i32::from(big);
    let t = (m - 1.0) / (m + 1.0);
    let t2 = t * t;
    let p = 1.0 / 7.0 + t2 * (1.0 / 9.0);
    let p = 1.0 / 5.0 + t2 * p;
    let p = 1.0 / 3.0 + t2 * p;
    let p = 1.0 + t2 * p;
    e as f32 + 2.0 * t * p * 1.44269504
}
#[inline(always)]
fn exp2_of(y: f32) -> f32 {
    let y = if y > -126.0 { y } else { -126.0 };
    let y = if y < 126.0 { y } else { 126.0 };
    // The nearest whole number, an even one of two as near: past 2^23 a float holds no other.
    const PAST: f32 = 12582912.0;
    let near = y + PAST;
    let f = y - (near - PAST);
    let p = 1.535336188319500e-4 * f + 1.339887440266574e-3;
    let p = p * f + 9.618437357674640e-3;
    let p = p * f + 5.550332471162809e-2;
    let p = p * f + 2.402264791363012e-1;
    let p = p * f + 6.931472028550421e-1;
    let p = p * f + 1.0;
    p * f32::from_bits((near.to_bits().wrapping_sub(PAST.to_bits()).wrapping_add(127)) << 23)
}
#[inline(always)]
unsafe fn exp4(x: __m128) -> __m128 {
    exp2x4(_mm_mul_ps(x, _mm_set1_ps(1.44269504)))
}
/// floor() of numbers well inside an int's range.
#[inline(always)]
unsafe fn floor4(x: __m128) -> __m128 {
    let t = _mm_cvtepi32_ps(_mm_cvttps_epi32(x));
    _mm_sub_ps(t, _mm_and_ps(_mm_cmpgt_ps(t, x), _mm_set1_ps(1.0)))
}
/// GLSL's mix(), as mixf() has it.
#[inline(always)]
unsafe fn mix4(a: __m128, b: __m128, t: __m128) -> __m128 {
    _mm_add_ps(_mm_mul_ps(a, _mm_sub_ps(_mm_set1_ps(1.0), t)), _mm_mul_ps(b, t))
}
#[inline(always)]
unsafe fn pick4(mask: __m128, a: __m128, b: __m128) -> __m128 {
    _mm_or_ps(_mm_and_ps(mask, a), _mm_andnot_ps(mask, b))
}
#[inline(always)]
unsafe fn atan2x4(y: __m128, x: __m128) -> __m128 {
    let (sign, zero) = (_mm_set1_ps(-0.0), _mm_setzero_ps());
    let (ax, ay) = (_mm_andnot_ps(sign, x), _mm_andnot_ps(sign, y));
    let (most, least) = (_mm_max_ps(ax, ay), _mm_min_ps(ax, ay));
    // 0 / 0 at the very middle reads as 0 / 1.
    let a = _mm_div_ps(least, _mm_or_ps(most, _mm_and_ps(_mm_cmpeq_ps(most, zero), _mm_set1_ps(1.0))));
    let s = _mm_mul_ps(a, a);
    let mut r = _mm_set1_ps(-0.0040540580);
    r = _mm_add_ps(_mm_mul_ps(r, s), _mm_set1_ps(0.0218612288));
    r = _mm_add_ps(_mm_mul_ps(r, s), _mm_set1_ps(-0.0559098861));
    r = _mm_add_ps(_mm_mul_ps(r, s), _mm_set1_ps(0.0964200441));
    r = _mm_add_ps(_mm_mul_ps(r, s), _mm_set1_ps(-0.1390853351));
    r = _mm_add_ps(_mm_mul_ps(r, s), _mm_set1_ps(0.1994653599));
    r = _mm_add_ps(_mm_mul_ps(r, s), _mm_set1_ps(-0.3332985605));
    r = _mm_mul_ps(_mm_add_ps(_mm_mul_ps(r, s), _mm_set1_ps(0.9999993329)), a);
    r = pick4(_mm_cmpgt_ps(ay, ax), _mm_sub_ps(_mm_set1_ps(1.57079637), r), r);
    r = pick4(_mm_cmplt_ps(x, zero), _mm_sub_ps(_mm_set1_ps(3.14159274), r), r);
    pick4(_mm_cmplt_ps(y, zero), _mm_sub_ps(zero, r), r)
}

// ---- places on the layer ---------------------------------------------------------------
/// A point control in percent of the layer's box, as the host keeps points.
const fn spot(id: &CStr, label: &CStr, x: f32, y: f32) -> Parameter {
    let mut p = wavy_sdk::point(id, label, x, y, None);
    p.minimum = -SPOT_LIMIT as f32;
    p.maximum = SPOT_LIMIT as f32;
    p
}
const _: () = assert!(spot(c"a", c"b", 0.0, 0.0).kind == WFX_POINT);
/// The layer's box in raster pixels; the whole raster where the host gives none.
#[derive(Clone, Copy)]
struct Area {
    x: f64,
    y: f64,
    w: f64,
    h: f64,
}
fn box_of(context: &Context, width: i32, height: i32) -> Area {
    if context.box_width > 0.0 && context.box_height > 0.0 {
        return Area { x: context.box_x, y: context.box_y, w: context.box_width, h: context.box_height };
    }
    let place = raster_place(context, width, height);
    Area { x: 0.0, y: 0.0, w: f64::from(place.width), h: f64::from(place.height) }
}
/// The middle of the box in raster pixels: where a texture laid over the
/// layer is measured from, so that it grows about the layer's middle and stays
/// on the layer whatever the raster's framing. Single precision, as the card
/// works it out from lnBox: b.xy + b.zw * .5.
fn middle_of(area: Area) -> (f32, f32) {
    (area.x as f32 + area.w as f32 * 0.5, area.y as f32 + area.h as f32 * 0.5)
}
/// Where a point control puts its point, in raster pixels.
fn spot_at(area: Area, v: &[f32], index: usize, x: f32, y: f32) -> (f64, f64) {
    (
        area.x + area.w * clamp(f64::from(value(v, index, x)), -SPOT_LIMIT, SPOT_LIMIT) / 100.0,
        area.y + area.h * clamp(f64::from(value(v, index + 1, y)), -SPOT_LIMIT, SPOT_LIMIT) / 100.0,
    )
}
/// How far the farthest corner of a w x h picture is from (x, y).
fn farthest(x: f64, y: f64, w: f64, h: f64) -> f64 {
    let mut most = 0.0f64;
    for cx in [0.0, w] {
        for cy in [0.0, h] {
            most = max(most, hypot_c(cx - x, cy - y));
        }
    }
    most
}

/// A picture `w` pixels wide with rows one after another.
#[derive(Clone, Copy)]
struct Picture<'a> {
    px: &'a [f32],
    w: i32,
    h: i32,
}
impl<'a> Picture<'a> {
    fn new(px: &'a [f32], w: i32, h: i32) -> Picture<'a> {
        assert!(w >= 0 && h >= 0 && px.len() >= w as usize * h as usize * 4);
        Picture { px, w, h }
    }
    fn at(&self, x: i32, y: i32) -> &'a [f32] {
        &self.px[(y as usize * self.w as usize + x as usize) * 4..]
    }
    /// The picture between pixels at (x, y) -- a pixel's centre is at x + .5.
    /// Beyond it: clear, or with `edge` its edge held. Far outside, every tap
    /// is beyond it either way: kept near it (a place that is not a number
    /// too), so the whole numbers cannot overflow -- and, never below -4.5,
    /// are found by truncating.
    fn sample(&self, x: f64, y: f64, edge: bool) -> __m128 {
        let (w, h) = (self.w, self.h);
        let x = (if x > -4.0 { if x < f64::from(w) + 4.0 { x } else { f64::from(w) + 4.0 } } else { -4.0 }) - 0.5;
        let y = (if y > -4.0 { if y < f64::from(h) + 4.0 { y } else { f64::from(h) + 4.0 } } else { -4.0 }) - 0.5;
        let (x0, y0) = (trunc_f64_i32(x + 8.0) - 8, trunc_f64_i32(y + 8.0) - 8);
        let (tx, ty) = ((x - f64::from(x0)) as f32, (y - f64::from(y0)) as f32);
        if x0 >= 0 && y0 >= 0 && x0 + 1 < w && y0 + 1 < h {
            // SAFETY: the pixel, the one beside it and the two below are inside
            // the picture (Picture::new holds its size to the floats); SSE is part of x86-64.
            unsafe {
                let a = self.px.as_ptr().add((y0 as usize * w as usize + x0 as usize) * 4);
                let c = a.add(w as usize * 4);
                let (pa, pb, pc, pd, along) = (_mm_loadu_ps(a), _mm_loadu_ps(a.add(4)), _mm_loadu_ps(c), _mm_loadu_ps(c.add(4)), _mm_set1_ps(tx));
                let top = _mm_add_ps(pa, _mm_mul_ps(_mm_sub_ps(pb, pa), along));
                let bottom = _mm_add_ps(pc, _mm_mul_ps(_mm_sub_ps(pd, pc), along));
                return _mm_add_ps(top, _mm_mul_ps(_mm_sub_ps(bottom, top), _mm_set1_ps(ty)));
            }
        }
        self.edge(x0, y0, tx, ty, edge)
    }
    #[cold]
    #[inline(never)]
    fn edge(&self, x0: i32, y0: i32, tx: f32, ty: f32, edge: bool) -> __m128 {
        let (w00, w10, w01, w11) = ((1.0 - tx) * (1.0 - ty), tx * (1.0 - ty), (1.0 - tx) * ty, tx * ty);
        let xs = [x0, x0 + 1, x0, x0 + 1];
        let ys = [y0, y0, y0 + 1, y0 + 1];
        let ws = [w00, w10, w01, w11];
        let mut out = [0.0f32; 4];
        for t in 0..4 {
            let (mut sx, mut sy) = (xs[t], ys[t]);
            if edge {
                sx = clamp(sx, 0, self.w - 1);
                sy = clamp(sy, 0, self.h - 1);
            } else if sx < 0 || sy < 0 || sx >= self.w || sy >= self.h {
                continue;
            }
            let p = self.at(sx, sy);
            for k in 0..4 {
                out[k] += p[k] * ws[t];
            }
        }
        // SAFETY: SSE is part of x86-64.
        unsafe { _mm_loadu_ps(out.as_ptr()) }
    }
    /// sample() with clear beyond the picture, the inside taken straight off.
    #[inline(always)]
    fn sample_clear(&self, x: f64, y: f64) -> __m128 {
        let (sx, sy) = (x - 0.5, y - 0.5);
        if sx >= 0.0 && sy >= 0.0 && sx < f64::from(self.w - 1) && sy < f64::from(self.h - 1) {
            let (x0, y0) = (trunc_f64_i32(sx), trunc_f64_i32(sy));
            // SAFETY: as in sample(); SSE is part of x86-64.
            unsafe {
                let a = self.px.as_ptr().add((y0 as usize * self.w as usize + x0 as usize) * 4);
                let c = a.add(self.w as usize * 4);
                let (pa, pb, pc, pd) = (_mm_loadu_ps(a), _mm_loadu_ps(a.add(4)), _mm_loadu_ps(c), _mm_loadu_ps(c.add(4)));
                let along = _mm_set1_ps((sx - f64::from(x0)) as f32);
                let top = _mm_add_ps(pa, _mm_mul_ps(_mm_sub_ps(pb, pa), along));
                let bottom = _mm_add_ps(pc, _mm_mul_ps(_mm_sub_ps(pd, pc), along));
                return _mm_add_ps(top, _mm_mul_ps(_mm_sub_ps(bottom, top), _mm_set1_ps((sy - f64::from(y0)) as f32)));
            }
        }
        self.sample(x, y, false)
    }
}
/// A way through a picture taken by even steps: where it is, a pixel's centre being
/// at x + .5, and how far a step goes.
#[derive(Clone, Copy)]
struct Way {
    at: (f64, f64),
    step: (f64, f64),
}
/// Pixels of a way read together: as many as the squares have that say what is asked for.
const STRETCH: usize = SQUARE;
/// How far on from its first each place of a stretch of a way lies, in 2^32nds of a
/// pixel: the same all along the way, so they are worked out once a round.
#[derive(Clone, Copy)]
struct Ahead {
    x: [i64; STRETCH],
    y: [i64; STRETCH],
}
/// Pixels in 2^32nds.
#[inline(always)]
fn fine(pixels: f64) -> i64 {
    // SAFETY: kept to a million pixels either way, and no number to the lowest.
    unsafe { ((if pixels > -1e6 { if pixels < 1e6 { pixels } else { 1e6 } } else { -1e6 }) * 4294967296.0).to_int_unchecked::<i64>() }
}
impl Ahead {
    fn of(step: (f64, f64)) -> Ahead {
        let along = |step: f64| std::array::from_fn(|k| fine(k as f64 * step));
        Ahead { x: along(step.0), y: along(step.1) }
    }
}
/// The mean of the pictures read along four ways at once, a pixel of `out` for each
/// step: sample_clear() four times over. As a way goes straight on, one look at both
/// ends of a stretch tells that all of it lies inside, and there its places are
/// worked out several at once -- whole numbers added, their upper halves the pixels
/// and their lower ones how far on from them -- and the pixels read without asking.
///
/// `asked`: a byte for each stretch, where not all are: those of nought are gone past,
/// the ways taken on by the very steps they would have gone.
#[inline(always)]
fn mean_of_four(picture: &Picture, ways: &mut [Way; 4], ahead: &[Ahead; 4], asked: Option<&[u8]>, out: &mut [f32]) {
    /// Kept clear of the picture's edges: far more than the rounding of a stretch's steps.
    const CLEAR_OF: f64 = 1e-3;
    let (last_x, last_y) = (f64::from(picture.w) - 0.5 - CLEAR_OF, f64::from(picture.h) - 0.5 - CLEAR_OF);
    let inside = |(x, y): (f64, f64)| x >= 0.5 + CLEAR_OF && y >= 0.5 + CLEAR_OF && x < last_x && y < last_y;
    let line = picture.w as usize * 4;
    let from = picture.px.as_ptr();
    for (stretch, part) in out.chunks_mut(STRETCH * 4).enumerate() {
        let begun = *ways;
        for w in ways.iter_mut() {
            w.at = (w.at.0 + w.step.0 * STRETCH as f64, w.at.1 + w.step.1 * STRETCH as f64);
        }
        if asked.is_some_and(|on| on.get(stretch) == Some(&0)) {
            continue;
        }
        if !(begun.iter().all(|w| inside(w.at)) && ways.iter().all(|w| inside(w.at))) {
            for (k, o) in part.chunks_exact_mut(4).enumerate() {
                // SAFETY: SSE is part of x86-64; four floats written.
                unsafe {
                    let mut sum = _mm_setzero_ps();
                    for w in &begun {
                        sum = _mm_add_ps(sum, picture.sample_clear(w.at.0 + w.step.0 * k as f64, w.at.1 + w.step.1 * k as f64));
                    }
                    _mm_storeu_ps(o.as_mut_ptr(), _mm_mul_ps(sum, _mm_set1_ps(0.25)));
                }
            }
            continue;
        }
        let mut at = [[0u32; STRETCH]; 4];
        let mut on = [[[0.0f32; STRETCH]; 2]; 4];
        for i in 0..4 {
            let (x, y) = (fine(begun[i].at.0 - 0.5), fine(begun[i].at.1 - 0.5));
            let (ahead, wide) = (&ahead[i], picture.w as u32);
            let (at, [across, below]) = (&mut at[i], &mut on[i]);
            for k in 0..STRETCH {
                let (x, y) = (x + ahead.x[k], y + ahead.y[k]);
                at[k] = ((y >> 32) as u32).wrapping_mul(wide).wrapping_add((x >> 32) as u32);
                across[k] = ((x as u32) >> 8) as i32 as f32 * (1.0 / 16777216.0);
                below[k] = ((y as u32) >> 8) as i32 as f32 * (1.0 / 16777216.0);
            }
        }
        for (k, o) in part.chunks_exact_mut(4).enumerate() {
            // SAFETY: SSE is part of x86-64; four floats written. The whole stretch
            // lies inside, so do the pixel at each place, the one beside it and the
            // two below.
            unsafe {
                let mut sum = _mm_setzero_ps();
                for i in 0..4 {
                    let a = from.add(at[i][k] as usize * 4);
                    let c = a.add(line);
                    let (pa, pb, pc, pd) = (_mm_loadu_ps(a), _mm_loadu_ps(a.add(4)), _mm_loadu_ps(c), _mm_loadu_ps(c.add(4)));
                    let (across, below) = (_mm_set1_ps(on[i][0][k]), _mm_set1_ps(on[i][1][k]));
                    let top = _mm_add_ps(pa, _mm_mul_ps(_mm_sub_ps(pb, pa), across));
                    let bottom = _mm_add_ps(pc, _mm_mul_ps(_mm_sub_ps(pd, pc), across));
                    sum = _mm_add_ps(sum, _mm_add_ps(top, _mm_mul_ps(_mm_sub_ps(bottom, top), below)));
                }
                _mm_storeu_ps(o.as_mut_ptr(), _mm_mul_ps(sum, _mm_set1_ps(0.25)));
            }
        }
    }
}

/// Every pixel read from somewhere else in the picture: `from(px, py)` says
/// where, for a pixel's centre, in raster pixels.
fn remap<F: Fn(f64, f64) -> (f64, f64) + Sync>(rows: Pixels, width: i32, height: i32, edge: bool, context: &Context, from: F) {
    let kept = copy_of(rows, width, height, context);
    let source = Picture::new(kept.as_slice(), width, height);
    each_row(rows, width, height, context, #[inline(always)] |y, d| {
        for (x, o) in (0..width).zip(d.chunks_exact_mut(4)) {
            let (sx, sy) = from(f64::from(x) + 0.5, f64::from(y) + 0.5);
            // SAFETY: four floats written; SSE is part of x86-64.
            unsafe { _mm_storeu_ps(o.as_mut_ptr(), source.sample(sx, sy, edge)) };
        }
    });
}

// The same for the card. The shaders take straight colour and give it back;
// the effects that move pixels mix them premultiplied.
macro_rules! lens_glsl {
    () => {
        concat!(
            "vec4 lnBox(vec2 s){vec4 b=wavyBox;if(!(b.z>0.&&b.w>0.))b=vec4(0.,0.,s);return b;}\n",
            "vec2 lnSpot(vec2 v,vec4 b){return b.xy+b.zw*clamp(v,-1000.,1000.)/100.;}\n",
            "float lnScale(){return wavyScale>0.?wavyScale:1.;}\n",
            "vec4 lnTexel(ivec2 i,bool edge){if(edge)i=clamp(i,ivec2(0),ivec2(sourceSize)-1);vec4 t=wavyPixel(i);",
            "return vec4(t.rgb*t.a,t.a);}\n",
            "vec4 lnSample(vec2 q,bool edge){q=clamp(q,vec2(-4.),sourceSize+4.)-.5;vec2 f=floor(q);ivec2 i=ivec2(f);vec2 t=q-f;",
            "return lnTexel(i,edge)*((1.-t.x)*(1.-t.y))+lnTexel(i+ivec2(1,0),edge)*(t.x*(1.-t.y))+",
            "lnTexel(i+ivec2(0,1),edge)*((1.-t.x)*t.y)+lnTexel(i+ivec2(1,1),edge)*(t.x*t.y);}\n",
            "vec4 lnStraight(vec4 d){return d.a>0.?vec4(d.rgb/d.a,d.a):vec4(0.);}\n"
        )
    };
}

/// Rounds of a blur, each the mean of four ways through the whole picture that the
/// round before left: ways(round, y) says where they are at the start of row y, and
/// how far a pixel goes, which is the same on every row of a round. They go back and forth between two buffers, and the last
/// writes straight into the layer.
///
/// Drawn a patch at a time. A way that lies askew leaves the row it reads after a few
/// pixels: along a whole row it would go through hundreds of them, more than the
/// processor keeps at hand, and each would be fetched again for the row below.
fn run_rounds<F: Fn(i32, i32) -> [Way; 4] + Sync>(rows: Pixels, width: i32, height: i32, context: &Context, rounds: i32, ways: F) {
    /// A patch's rows and columns.
    const PATCH: usize = 32;
    let line = width as usize * 4;
    let count = line * height as usize;
    let mut first = Scratch::new(count);
    let mut second = Scratch::new(if rounds > 1 { count } else { 0 });
    let buffers = [Shared32(first.as_mut_ptr()), Shared32(second.as_mut_ptr())];
    copy_into(buffers[0], rows, width, height, context);
    let (mut from, mut spare) = (0, 1);
    for round in 0..rounds {
        let last = round + 1 == rounds;
        // What the rounds still to come read lies within what all of them together do.
        let asked = if last { context.wanted() } else { context.given() };
        // SAFETY: what the round before left, only read while this one writes
        // the other buffer, or the layer.
        let read = unsafe { std::slice::from_raw_parts(buffers[from].0 as *const f32, count) };
        let write = buffers[spare];
        for_rows(context, height, #[inline(always)] |begin, end| {
            let picture = Picture::new(read, width, height);
            // (How far a way goes a pixel is the same on every row.)
            let ahead = ways(round, begin).map(|w| Ahead::of(w.step));
            let mut top = begin;
            while top < end {
                let high = min(end - top, PATCH as i32) as usize;
                // Where each row's ways have come to.
                let mut at: [[Way; 4]; PATCH] = std::array::from_fn(|k| ways(round, top + k as i32));
                for left in (0..line).step_by(PATCH * 4) {
                    let right = (left + PATCH * 4).min(line);
                    for (y, ways) in (top..).zip(&mut at[..high]) {
                        // SAFETY: row y, this worker's alone.
                        let out = unsafe {
                            if last {
                                rows.floats(y, line)
                            } else {
                                std::slice::from_raw_parts_mut(write.at(y as usize * line), line)
                            }
                        };
                        let on = asked.map(|squares| &squares.row(y as usize)[left / (STRETCH * 4)..]);
                        mean_of_four(&picture, ways, &ahead, on, &mut out[left..right]);
                    }
                }
                top += high as i32;
            }
        });
        if !last {
            std::mem::swap(&mut from, &mut spare);
        }
    }
}

// ---- Spin Blur ------------------------------------------------------------------------
const SPIN_CENTRE: usize = 0;
const SPIN_AMOUNT: usize = SPIN_CENTRE + 2;
const SPIN_QUALITY: usize = SPIN_AMOUNT + 1;
fn spin_angle(v: &[f32]) -> f64 {
    clamp(f64::from(value(v, SPIN_AMOUNT, 12.0)), 0.0, 360.0) * PI / 180.0
}
unsafe extern "C" fn spin_inert(v: *const f32, n: i32) -> i32 {
    i32::from(spin_angle(values(v, n)) < 1e-4)
}
fn spin_rounds(v: &[f32], span: f64) -> i32 {
    let quality = clamp(whole(v, SPIN_QUALITY, 1), 0, 2);
    let apart = if quality == 0 {
        3.0
    } else if quality == 1 {
        1.5
    } else {
        0.75
    };
    let mut rounds = 1;
    let mut samples = 4.0;
    while samples * apart < span && rounds < 6 {
        rounds += 1;
        samples *= 4.0;
    }
    rounds
}
unsafe extern "C" fn spin_process(
    pixels: *mut c_void,
    width: i32,
    height: i32,
    stride: i32,
    v: *const f32,
    n: i32,
    context: *const Context,
) -> i32 {
    let Some((v, context)) = begin(v, n, context) else { return 1 };
    let angle = spin_angle(v);
    if width <= 0 || height <= 0 || angle < 1e-4 {
        return 0;
    }
    let (cx, cy) = spot_at(box_of(&context, width, height), v, SPIN_CENTRE, 50.0, 50.0);
    let rounds = spin_rounds(v, farthest(cx, cy, f64::from(width), f64::from(height)) * angle);
    // Each round's four turns, centred on none: -1.5, -.5, .5 and 1.5 steps.
    let mut turns = vec![[(0.0f64, 0.0f64); 4]; rounds as usize];
    let mut step = angle / pow_c(4.0, f64::from(rounds));
    for four in turns.iter_mut() {
        for (i, turn) in four.iter_mut().enumerate() {
            let a = (i as f64 - 1.5) * step;
            *turn = (a.cos(), a.sin());
        }
        step *= 4.0;
    }
    let turns = &turns;
    run_rounds(Pixels::new(pixels, stride), width, height, &context, rounds, #[inline(always)] |round, y| {
        // Along a row each turned sample moves by the same step: no sines a pixel.
        let (dy, dx) = (f64::from(y) + 0.5 - cy, 0.5 - cx);
        turns[round as usize].map(|(c, s)| Way { at: (cx + dx * c - dy * s, cy + dx * s + dy * c), step: (c, s) })
    });
    0
}
/// Up to half of its way round to either side (all its rounds' turns together come
/// to a little less).
unsafe extern "C" fn spin_reads_beneath(v: *const f32, n: i32, _scale: f64, context: *const Context) -> f64 {
    let v = values(v, n);
    let Some(context) = Context::read(context) else { return f64::INFINITY };
    let centre = spot_at(box_of(&context, 0, 0), v, SPIN_CENTRE, 50.0, 50.0);
    wavy_sdk::past_the_picture_turned(&context, centre, spin_angle(v) / 2.0, 0.0, 1.0)
}
/// The same of a part of it, each round reading between the pixels of the one before.
unsafe extern "C" fn spin_reads_where(v: *const f32, n: i32, context: *const Context, made: *const f64, from: *mut f64) -> i32 {
    let v = values(v, n);
    let Some(context) = Context::read(context) else { return 0 };
    let (width, height) = (context.raster_width, context.raster_height);
    let centre = spot_at(box_of(&context, width, height), v, SPIN_CENTRE, 50.0, 50.0);
    let angle = spin_angle(v);
    let between = f64::from(spin_rounds(v, farthest(centre.0, centre.1, f64::from(width), f64::from(height)) * angle));
    let b = wavy_sdk::turned(wavy_sdk::part_made(made), centre, (-angle / 2.0, angle / 2.0));
    std::ptr::write_unaligned(from as *mut [f64; 4], [b[0] - between, b[1] - between, b[2] + between, b[3] + between]);
    1
}
unsafe extern "C" fn spin_shader_passes(v: *const f32, n: i32, context: *const Context) -> i32 {
    let v = values(v, n);
    let Some(context) = Context::read(context) else { return 1 };
    if spin_angle(v) < 1e-4 {
        return 1;
    }
    let (w, h) = (context.raster_width, context.raster_height);
    let (cx, cy) = spot_at(box_of(&context, w, h), v, SPIN_CENTRE, 50.0, 50.0);
    spin_rounds(v, farthest(cx, cy, f64::from(w), f64::from(h)) * spin_angle(v))
}
const SPIN_SHADER: &str = concat!(
    lens_glsl!(),
    r#"
vec4 sbUp(vec4 t) { return vec4(t.rgb * t.a, t.a); }
// lnSample past the edges too, its four pixels read in one go.
vec4 sbSample(vec2 q) {
  q = clamp(q, vec2(-4.), sourceSize + 4.) - .5;
  vec2 f = floor(q);
  vec2 t = q - f;
  vec4 a, b, c, d;
  wavyFour(ivec2(f), a, b, c, d);
  return sbUp(a) * ((1. - t.x) * (1. - t.y)) + sbUp(b) * (t.x * (1. - t.y)) + sbUp(c) * ((1. - t.x) * t.y) + sbUp(d) * (t.x * t.y);
}
vec4 wavyEffect(vec4 v, vec2 p, vec2 s) {
  float angle = clamp(param_amount, 0., 360.) * 3.14159265358979 / 180.;
  if (angle < 1e-4) return v;
  vec2 c = lnSpot(param_center, lnBox(s));
  float turn = angle / pow(4., float(wavyPasses)) * pow(4., float(wavyPass));
  vec2 d = p - c;
  vec4 sum = vec4(0.);
  for (int i = 0; i < 4; ++i) {
    float a = (float(i) - 1.5) * turn, cs = cos(a), sn = sin(a);
    sum += sbSample(c + vec2(d.x * cs - d.y * sn, d.x * sn + d.y * cs));
  }
  return lnStraight(sum * .25);
}"#,
    "\0"
);
static SPIN_PARAMETERS: Shared<[Parameter; 3]> = Shared([
    spot(c"center", c"Center", 50.0, 50.0),
    number(c"amount", c"Amount", 0.0, 360.0, 12.0, 0.5, Some(c"\u{b0}"), None),
    choice(c"quality", c"Quality", c"Draft\nGood\nBest", 3, 1),
]);
static SPIN_HELP: Shared<[*const c_char; 3]> = Shared([
    c"The point the picture spins round, in percent of the layer (50, 50 is the middle)".as_ptr(),
    c"How far round the smear reaches, in degrees".as_ptr(),
    c"How closely the turned copies lie at the far corners: Draft is quickest, Best smoothest".as_ptr(),
]);

// ---- Lens Blur -------------------------------------------------------------------------
const LENS_RADIUS: usize = 0;
const LENS_IRIS: usize = 1;
const LENS_THRESHOLD: usize = 2;
const LENS_BOOST: usize = 3;
fn lens_radius(v: &[f32]) -> f64 {
    clamp(f64::from(value(v, LENS_RADIUS, 10.0)), 0.0, 200.0)
}
unsafe extern "C" fn lens_inert(v: *const f32, n: i32) -> i32 {
    i32::from(lens_radius(values(v, n)) < 0.25)
}
unsafe extern "C" fn lens_reach(v: *const f32, n: i32, _scale: f64) -> f64 {
    let r = lens_radius(values(v, n));
    if r > 0.0 {
        (r / 8.0).ceil() * 8.0
    } else {
        0.0
    }
}
/// The area of an iris of radius R between its middle row and t, along one
/// side: a row's half-width over a pixel's height is the difference of two.
fn iris_area(iris: i32, r: f64, t: f64) -> f64 {
    if iris == 0 {
        let u = clamp(t, -r, r);
        return 0.5 * (u * max(0.0, r * r - u * u).sqrt() + r * r * clamp(u / r, -1.0, 1.0).asin());
    }
    // A hexagon flat at top and bottom narrows by 1/sqrt(3) a pixel up or down.
    let u = min(t.abs(), r * 0.8660254037844386);
    let area = r * u - u * u * 0.28867513459481287;
    if t < 0.0 {
        -area
    } else {
        area
    }
}
/// The iris's rows (dy, half-width) and their total area.
fn iris_rows(iris: i32, r: f64) -> (Vec<(i32, f64)>, f64) {
    let extent = if iris == 0 { r } else { r * 0.8660254037844386 };
    let reach = trunc_f64_i32((extent - 0.5).ceil());
    let mut rows = Vec::new();
    let mut total = 0.0;
    let mut dy = reach.wrapping_neg();
    while dy <= reach {
        let half = iris_area(iris, r, f64::from(dy) + 0.5) - iris_area(iris, r, f64::from(dy) - 0.5);
        if !(half <= 0.0) {
            rows.push((dy, half));
            total += 2.0 * half;
        }
        if dy == i32::MAX {
            break;
        }
        dy += 1;
    }
    (rows, total)
}
unsafe extern "C" fn lens_process(
    pixels: *mut c_void,
    width: i32,
    height: i32,
    stride: i32,
    v: *const f32,
    n: i32,
    context: *const Context,
) -> i32 {
    let Some((v, context)) = begin(v, n, context) else { return 1 };
    if width <= 0 || height <= 0 || lens_radius(v) < 0.25 {
        return 0;
    }
    let r = lens_radius(v) * scale_of(&context);
    if r < 0.25 {
        return 0;
    }
    let iris = clamp(whole(v, LENS_IRIS, 0), 0, 1);
    let threshold = clamp(divided(v, LENS_THRESHOLD, 75.0, 100.0), 0.0, 1.0);
    let gain = clamp(divided(v, LENS_BOOST, 300.0, 100.0), 0.0, 50.0);
    let (rows_of_iris, total) = iris_rows(iris, r);
    if rows_of_iris.is_empty() || !(total > 0.0) {
        return 0;
    }
    let mut widest = 0.0f64;
    for &(_, half) in &rows_of_iris {
        widest = max(widest, half);
    }
    // Each row's running sums, with room either side for the widest run: entry
    // pad + j is everything left of pixel j, boosted.
    let pad = trunc_f64_i32(widest.ceil()) + 2;
    let w = width as usize;
    let entries = w + 2 * pad as usize + 1;
    let line = entries * 4;
    let mut kept = Scratch::new(line * height as usize);
    let sums = Shared32(kept.as_mut_ptr());
    let rows = Pixels::new(pixels, stride);
    each_row(rows, width, height, &context, #[inline(always)] |y, p| {
        // SAFETY: row y of the sums, this worker's alone.
        let s = unsafe { std::slice::from_raw_parts_mut(sums.at(y as usize * line), line) };
        s[..(pad as usize + 1) * 4].fill(0.0);
        let mut run = [0.0f32; 4];
        for (x, q) in p.chunks_exact(4).enumerate() {
            let mut k = 1.0f32;
            if gain > 0.0 && q[3] > 0.0 {
                let luma = (0.2126 * q[0] + 0.7152 * q[1] + 0.0722 * q[2]) / q[3];
                let t = clamp((luma - threshold) / max(1e-3f32, 1.0 - threshold), 0.0, 1.0);
                k = 1.0 + gain * t * t;
            }
            run[0] += q[0] * k;
            run[1] += q[1] * k;
            run[2] += q[2] * k;
            run[3] += q[3];
            s[(pad as usize + 1 + x) * 4..][..4].copy_from_slice(&run);
        }
        for j in pad as usize + 1 + w..entries {
            s[j * 4..j * 4 + 4].copy_from_slice(&run);
        }
    });
    // For each row of the iris, where its run starts and ends about a pixel's
    // centre: a whole entry and the part of the next.
    let runs: Vec<(i32, usize, usize, f32, f32)> = rows_of_iris
        .iter()
        .map(|&(dy, half)| {
            let (lo, hi) = (0.5 - half, 0.5 + half);
            let (la, lb) = (lo.floor(), hi.floor());
            (dy, (pad + trunc_f64_i32(la)) as usize, (pad + trunc_f64_i32(lb)) as usize, (lo - la) as f32, (hi - lb) as f32)
        })
        .collect();
    let inverse = (1.0 / total) as f32;
    let sums = kept.as_slice();
    let runs = &runs;
    for_rows(&context, height, #[inline(always)] |begin, end| {
        let mut acc = vec![0.0f32; w * 4];
        for y in begin..end {
            acc.fill(0.0);
            for &(dy, a, b, fa, fb) in runs {
                let yy = y + dy;
                if yy < 0 || yy >= height {
                    continue;
                }
                let row = &sums[yy as usize * line..][..line];
                // Both runs stay inside the row's entries: a + width + 1 and
                // b + width + 1 are at most the entries there are.
                let (ra, rb) = (&row[a * 4..a * 4 + (w + 1) * 4], &row[b * 4..b * 4 + (w + 1) * 4]);
                // SAFETY: SSE is part of x86-64; every read is inside ra, rb and acc.
                unsafe {
                    let (fa, fb) = (_mm_set1_ps(fa), _mm_set1_ps(fb));
                    let (mut a0, mut b0) = (_mm_loadu_ps(ra.as_ptr()), _mm_loadu_ps(rb.as_ptr()));
                    for x in 0..w {
                        let (a1, b1) = (_mm_loadu_ps(ra.as_ptr().add(x * 4 + 4)), _mm_loadu_ps(rb.as_ptr().add(x * 4 + 4)));
                        let high = _mm_add_ps(b0, _mm_mul_ps(_mm_sub_ps(b1, b0), fb));
                        let low = _mm_add_ps(a0, _mm_mul_ps(_mm_sub_ps(a1, a0), fa));
                        let o = acc.as_mut_ptr().add(x * 4);
                        _mm_storeu_ps(o, _mm_add_ps(_mm_loadu_ps(o), _mm_sub_ps(high, low)));
                        a0 = a1;
                        b0 = b1;
                    }
                }
            }
            // SAFETY: row y of the host's picture, this worker's alone.
            let out = unsafe { rows.floats(y, w * 4) };
            for (d, s) in out.chunks_exact_mut(4).zip(acc.chunks_exact(4)) {
                for k in 0..4 {
                    d[k] = max(0.0f32, s[k] * inverse);
                }
                if gain > 0.0 {
                    for k in 0..3 {
                        d[k] = min(d[k], d[3]);
                    }
                }
            }
        }
    });
    0
}
unsafe extern "C" fn lens_shader_passes(v: *const f32, n: i32, context: *const Context) -> i32 {
    let v = values(v, n);
    let Some(context) = Context::read(context) else { return 1 };
    if lens_radius(v) < 0.25 || lens_radius(v) * scale_of(&context) < 0.25 {
        return 1;
    }
    let mut steps = 1;
    while steps < 30 && (1i64 << steps) < i64::from(context.raster_width) {
        steps += 1;
    }
    steps + 1
}
const LENS_SHADER: &str = concat!(
    lens_glsl!(),
    r#"
float lbArea(int iris, float R, float t) {
  if (iris == 0) {
    float u = clamp(t, -R, R);
    return .5 * (u * sqrt(max(0., R * R - u * u)) + R * R * asin(clamp(u / R, -1., 1.)));
  }
  float u = min(abs(t), R * .8660254);
  float area = R * u - u * u * .28867513;
  return t < 0. ? -area : area;
}
vec4 lbBoost(vec4 c, float threshold, float gain) {
  vec4 d = vec4(c.rgb * c.a, c.a);
  if (gain <= 0. || c.a <= 0.) return d;
  float t = clamp((wavyLuma(c.rgb) - threshold) / max(1e-3, 1. - threshold), 0., 1.);
  return vec4(d.rgb * (1. + gain * t * t), d.a);
}
// Row y's running sum left of pixel j.
vec4 lbSum(int j, int y, int w) { return j <= 0 ? vec4(0.) : wavyPixel(ivec2(min(j, w) - 1, y)); }
vec4 lbAt(float t, int y, int w) {
  float f = floor(t);
  int i = int(f);
  vec4 a = lbSum(i, y, w);
  return a + (lbSum(i + 1, y, w) - a) * (t - f);
}
vec4 wavyEffect(vec4 v, vec2 p, vec2 s) {
  float radius = clamp(param_radius, 0., 200.), R = radius * lnScale();
  if (radius < .25 || R < .25) return v;
  float threshold = clamp(param_threshold / 100., 0., 1.), gain = clamp(param_boost / 100., 0., 50.);
  ivec2 at = ivec2(p);
  if (wavyPass == 0) return lbBoost(v, threshold, gain) + lbBoost(wavyPixel(at - ivec2(1, 0)), threshold, gain);
  if (wavyPass < wavyPasses - 1) return v + wavyPixel(at - ivec2(1 << wavyPass, 0));
  int iris = clamp(param_iris, 0, 1), w = int(s.x), h = int(s.y);
  int reach = int(ceil((iris == 0 ? R : R * .8660254) - .5));
  vec4 sum = vec4(0.);
  float total = 0.;
  for (int dy = -reach; dy <= reach; ++dy) {
    float run = lbArea(iris, R, float(dy) + .5) - lbArea(iris, R, float(dy) - .5);
    if (run <= 0.) continue;
    total += 2. * run;
    int y = at.y + dy;
    if (y < 0 || y >= h) continue;
    float x = float(at.x) + .5;
    sum += lbAt(x + run, y, w) - lbAt(x - run, y, w);
  }
  vec4 o = max(sum / max(total, 1e-6), vec4(0.));
  if (gain > 0.) o.rgb = min(o.rgb, vec3(o.a));
  return lnStraight(o);
}"#,
    "\0"
);
static LENS_PARAMETERS: Shared<[Parameter; 6]> = Shared([
    number(c"radius", c"Radius", 0.0, 200.0, 10.0, 0.5, Some(c" px"), None),
    choice(c"iris", c"Iris Blades", c"Round\nHexagon", 2, 0),
    group(c"Highlights", false),
    number(c"threshold", c"Highlight Threshold", 0.0, 100.0, 75.0, 1.0, Some(c" %"), None),
    number(c"boost", c"Highlight Boost", 0.0, 5000.0, 300.0, 10.0, Some(c" %"), None),
    group_end(),
]);
static LENS_HELP: Shared<[*const c_char; 6]> = Shared([
    c"How far each point spreads, in layer pixels: the size of the out-of-focus shapes".as_ptr(),
    c"The shape every point spreads into: a round iris, or a six-bladed one's hexagon".as_ptr(),
    c"Bright parts made brighter before they spread, so lights bloom into clear shapes".as_ptr(),
    c"How bright a part must be to be brightened".as_ptr(),
    c"How much brighter the brightest parts are made before spreading (0 leaves them as they are)".as_ptr(),
    std::ptr::null(),
]);
unsafe extern "C" fn lens_control_state(v: *const f32, n: i32, parameter: i32) -> u32 {
    if parameter == 3 && value(values(v, n), LENS_BOOST, 300.0) <= 0.0 {
        WFX_CONTROL_DIMMED
    } else {
        0
    }
}

// ---- Median ----------------------------------------------------------------------------
fn median_radius(v: &[f32]) -> f64 {
    clamp(f64::from(value(v, 0, 2.0)), 1.0, 10.0)
}
unsafe extern "C" fn median_reach(v: *const f32, n: i32, _scale: f64) -> f64 {
    (median_radius(values(v, n)) / 4.0).ceil() * 4.0
}
#[inline(always)]
unsafe fn order(a: &mut __m128, b: &mut __m128) {
    let low = _mm_min_ps(*a, *b);
    *b = _mm_max_ps(*a, *b);
    *a = low;
}
#[inline(always)]
unsafe fn middle3(a: __m128, b: __m128, c: __m128) -> __m128 {
    _mm_max_ps(_mm_min_ps(a, b), _mm_min_ps(_mm_max_ps(a, b), c))
}
#[derive(Clone)]
struct Channel {
    count: [i32; 256],
    sum: [f64; 256],
    middle: i32,
    below: i32,
}
unsafe extern "C" fn median_process(
    pixels: *mut c_void,
    width: i32,
    height: i32,
    stride: i32,
    v: *const f32,
    n: i32,
    context: *const Context,
) -> i32 {
    let Some((v, context)) = begin(v, n, context) else { return 1 };
    if width <= 0 || height <= 0 {
        return 0;
    }
    let r = clamp(lround_f64(median_radius(v) * scale_of(&context)), 1, 10);
    let rows = Pixels::new(pixels, stride);
    let kept = copy_of(rows, width, height, &context);
    median_from(kept.as_slice(), rows, width, height, r, &context, Hold { left: 0, top: 0, right: width, bottom: height });
    0
}
/// Where a median's patch reads: beyond it, its nearest pixel.
#[derive(Clone, Copy)]
struct Hold {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
}
/// The middle values round each pixel of `source`, over a round patch of
/// radius r (1 to 10), written into the layer.
fn median_from(source: &[f32], rows: Pixels, width: i32, height: i32, r: i32, context: &Context, hold: Hold) {
    let held_x = |x: i32| clamp(x, hold.left, hold.right - 1);
    let held_y = |y: i32| clamp(y, hold.top, hold.bottom - 1);
    // How far each row of the patch reaches either side: a round patch, the
    // usual digital disc (x^2 + y^2 <= r^2 + r, a full 3x3 at radius 1).
    let mut across = [0i32; 21];
    let mut count = 0;
    for dy in -r..=r {
        across[(dy + r) as usize] = trunc_f64_i32(f64::from(r * r + r - dy * dy).sqrt().floor());
        count += 2 * across[(dy + r) as usize] + 1;
    }
    let rank = (count - 1) / 2; // the patch always holds an odd number
    let (w, line) = (width as usize, width as usize * 4);
    if r == 1 {
        // The middle of nine found exactly, all four channels at once: each
        // column of three put in order once and shared by the three patches it
        // is in.
        each_row(rows, width, height, context, #[inline(always)] |y, out| {
            let up = &source[held_y(y - 1) as usize * line..][..line];
            let here = &source[held_y(y) as usize * line..][..line];
            let down = &source[held_y(y + 1) as usize * line..][..line];
            // Column x's three in order: smallest, middle, largest.
            let column = |x: usize| -> (__m128, __m128, __m128) {
                // SAFETY: x is a column of the rows; SSE is part of x86-64.
                unsafe {
                    let (mut a, mut b, mut c) =
                        (_mm_loadu_ps(up.as_ptr().add(x * 4)), _mm_loadu_ps(here.as_ptr().add(x * 4)), _mm_loadu_ps(down.as_ptr().add(x * 4)));
                    order(&mut a, &mut b);
                    order(&mut b, &mut c);
                    order(&mut a, &mut b);
                    (a, b, c)
                }
            };
            // The edge held: left of the first column is the first column.
            let (mut l0, mut m0, mut h0) = column(held_x(-1) as usize);
            let (mut l1, mut m1, mut h1) = column(held_x(0) as usize);
            for (x, o) in out.chunks_exact_mut(4).enumerate() {
                let (l2, m2, h2) = column(held_x(x as i32 + 1) as usize);
                // SAFETY: SSE is part of x86-64; four floats written.
                unsafe {
                    let lows = _mm_max_ps(_mm_max_ps(l0, l1), l2);
                    let highs = _mm_min_ps(_mm_min_ps(h0, h1), h2);
                    _mm_storeu_ps(o.as_mut_ptr(), middle3(lows, middle3(m0, m1, m2), highs));
                }
                (l0, m0, h0) = (l1, m1, h1);
                (l1, m1, h1) = (l2, m2, h2);
            }
        });
        return;
    }
    if r == 2 {
        median::of_21(source, rows, width, height, context, hold);
        return;
    }
    // Past that, the values round a pixel counted in 256 bins a channel, with
    // the sum of what fell in each; what is written is the mean of the values
    // in the middle bin.
    let mut bins = vec![0u8; w * height as usize * 4];
    for (b, &c) in bins.iter_mut().zip(source.iter()) {
        *b = if c > 0.0 { trunc_i32(min(c, 1.0f32) * 255.99) as u8 } else { 0 };
    }
    let (bins, across) = (&bins, &across);
    let blank = Channel { count: [0; 256], sum: [0.0; 256], middle: 0, below: 0 };
    for_rows(context, height, #[inline(always)] |begin, end| {
        let mut ch = vec![blank.clone(); 4];
        for y in begin..end {
            let mut lines: [&[f32]; 21] = [&[]; 21];
            let mut bin_lines: [&[u8]; 21] = [&[]; 21];
            for k in 0..=2 * r {
                let yy = held_y(y + k - r) as usize;
                lines[k as usize] = &source[yy * line..][..line];
                bin_lines[k as usize] = &bins[yy * line..][..line];
            }
            for h in ch.iter_mut() {
                h.count.fill(0);
                h.sum.fill(0.0);
                h.middle = 0;
                h.below = 0;
            }
            // The patch at the row's first pixel.
            for k in 0..=2 * r as usize {
                for dx in -across[k]..=across[k] {
                    let at = held_x(dx) as usize * 4;
                    for (c, h) in ch.iter_mut().enumerate() {
                        let bin = bin_lines[k][at + c] as usize;
                        h.count[bin] += 1;
                        h.sum[bin] += f64::from(lines[k][at + c]);
                    }
                }
            }
            // SAFETY: row y of the host's picture, this worker's alone.
            let out = unsafe { rows.floats(y, line) };
            for x in 0..width {
                if x > 0 {
                    for k in 0..=2 * r as usize {
                        let gone = held_x(x - 1 - across[k]) as usize;
                        let come = held_x(x + across[k]) as usize;
                        if gone == come {
                            continue; // the edge held: the same pixel out and in
                        }
                        let (pg, pc) = (&lines[k][gone * 4..gone * 4 + 4], &lines[k][come * 4..come * 4 + 4]);
                        let (bg, bc) = (&bin_lines[k][gone * 4..gone * 4 + 4], &bin_lines[k][come * 4..come * 4 + 4]);
                        for (c, h) in ch.iter_mut().enumerate() {
                            let (leaving, coming) = (bg[c] as usize, bc[c] as usize);
                            // Out and in the same bin: only its sum changes.
                            if leaving == coming {
                                h.sum[coming] += f64::from(pc[c]) - f64::from(pg[c]);
                                continue;
                            }
                            h.count[leaving] -= 1;
                            if h.count[leaving] == 0 {
                                h.sum[leaving] = 0.0;
                            } else {
                                h.sum[leaving] -= f64::from(pg[c]);
                            }
                            h.count[coming] += 1;
                            h.sum[coming] += f64::from(pc[c]);
                            h.below += i32::from((coming as i32) < h.middle) - i32::from((leaving as i32) < h.middle);
                        }
                    }
                }
                for (c, h) in ch.iter_mut().enumerate() {
                    while h.below > rank {
                        h.middle -= 1;
                        h.below -= h.count[h.middle as usize];
                    }
                    while h.below + h.count[h.middle as usize] <= rank {
                        h.below += h.count[h.middle as usize];
                        h.middle += 1;
                    }
                    out[x as usize * 4 + c] = (h.sum[h.middle as usize] / f64::from(h.count[h.middle as usize])) as f32;
                }
            }
        }
    });
}
static MEDIAN_PARAMETERS: Shared<[Parameter; 1]> = Shared([number(c"radius", c"Radius", 1.0, 10.0, 2.0, 1.0, Some(c" px"), None)]);
static MEDIAN_HELP: Shared<[*const c_char; 1]> = Shared([concat!(
    "How far round each pixel the middle value is taken from, in layer pixels: 1 or 2 clears specks and grain, ",
    "more turns the picture to paint\0"
)
.as_ptr() as *const c_char]);

// ---- Dust Removal -----------------------------------------------------------------------
// Specks of dust and dirt and thin scratches taken out of a shot and nothing
// else: the middle value round each pixel, as Median finds it, put in only
// where the pixel stands out from it by more than Threshold.
const DR_THRESHOLD: usize = 1;
const DR_SPECKS: usize = 2;
const DR_SHOW: usize = 3;
fn dust_radius(v: &[f32]) -> f64 {
    clamp(f64::from(value(v, 0, 2.0)), 1.0, 10.0)
}
unsafe extern "C" fn dust_reach(v: *const f32, n: i32, _scale: f64) -> f64 {
    (dust_radius(values(v, n)) / 4.0).ceil() * 4.0
}
unsafe extern "C" fn dust_process(
    pixels: *mut c_void,
    width: i32,
    height: i32,
    stride: i32,
    v: *const f32,
    n: i32,
    context: *const Context,
) -> i32 {
    let Some((v, context)) = begin(v, n, context) else { return 1 };
    if width <= 0 || height <= 0 {
        return 0;
    }
    let r = clamp(lround_f64(dust_radius(v) * scale_of(&context)), 1, 10);
    let threshold = clamp(value(v, DR_THRESHOLD, 24.0), 0.0, 255.0) / 255.0;
    let specks = clamp(whole(v, DR_SPECKS, 0), 0, 2);
    let show = value(v, DR_SHOW, 0.0) >= 0.5;
    const RAMP: f32 = 4.0 / 255.0;
    // Light or dark specks are told by colour alone; either kind by alpha too.
    let measured = if specks == 0 { 4 } else { 3 };
    // The layer's own box held as its edge, so its corners are not taken for
    // specks against the clear room round it; what lies beyond it is left be.
    let area = box_of(&context, width, height);
    let mut hold = Hold {
        left: clamp(trunc_f64_i32((area.x + 0.5).floor()), 0, width),
        top: clamp(trunc_f64_i32((area.y + 0.5).floor()), 0, height),
        right: 0,
        bottom: 0,
    };
    hold.right = clamp(trunc_f64_i32((area.x + area.w + 0.5).floor()), hold.left, width);
    hold.bottom = clamp(trunc_f64_i32((area.y + area.h + 0.5).floor()), hold.top, height);
    if hold.right <= hold.left || hold.bottom <= hold.top {
        hold = Hold { left: 0, top: 0, right: width, bottom: height };
    }
    let rows = Pixels::new(pixels, stride);
    let kept = copy_of(rows, width, height, &context);
    let source = kept.as_slice();
    median_from(source, rows, width, height, r, &context, hold);
    let line = width as usize * 4;
    each_row(rows, width, height, &context, #[inline(always)] |y, out| {
        let was = &source[y as usize * line..][..line];
        let inside = y >= hold.top && y < hold.bottom;
        for (x, (o, p)) in (0..width).zip(out.chunks_exact_mut(4).zip(was.chunks_exact(4))) {
            if !inside || x < hold.left || x >= hold.right {
                o.copy_from_slice(p);
                continue;
            }
            let mut most = 0.0f32;
            for c in 0..measured {
                let d = p[c] - o[c];
                most = max(most, if specks == 1 { d } else if specks == 2 { -d } else { d.abs() });
            }
            let k = clamp((most - threshold) / RAMP, 0.0, 1.0);
            for c in 0..4 {
                o[c] = p[c] + (o[c] - p[c]) * k;
            }
            if show && k > 0.0 {
                let tint = 0.6 * k;
                o[0] += (o[3] - o[0]) * tint;
                o[1] -= o[1] * tint;
                o[2] += (o[3] - o[2]) * tint;
            }
        }
    });
    0
}
// ---- Lens Distortion -------------------------------------------------------------------
const LD_AMOUNT: usize = 0;
const LD_CENTRE: usize = 1;
const LD_FILL: usize = LD_CENTRE + 2;
const LD_EDGE: usize = LD_FILL + 1;
fn ld_amount(v: &[f32]) -> f64 {
    clamp(f64::from(value(v, LD_AMOUNT, 30.0)), -100.0, 100.0) / 100.0
}
unsafe extern "C" fn ld_inert(v: *const f32, n: i32) -> i32 {
    i32::from(ld_amount(values(v, n)).abs() < 1e-6)
}
/// Where the lens over `area` takes what it shows at a place.
fn ld_look(v: &[f32], area: Area) -> impl Fn(f64, f64) -> (f64, f64) {
    let k = ld_amount(v);
    let (cx, cy) = spot_at(area, v, LD_CENTRE, 50.0, 50.0);
    let reach = max(1.0, farthest(cx - area.x, cy - area.y, area.w, area.h));
    let zoom = 1.0 + max(0.0, k) * clamp(f64::from(value(v, LD_FILL, 100.0)), 0.0, 100.0) / 100.0;
    let inverse = 1.0 / (reach * reach);
    move |px, py| {
        let (dx, dy) = (px - cx, py - cy);
        let r2 = (dx * dx + dy * dy) * inverse;
        let f = (if k >= 0.0 { 1.0 + k * r2 } else { 1.0 / (1.0 - k * r2) }) / zoom;
        (cx + dx * f, cy + dy * f)
    }
}
unsafe extern "C" fn ld_reads_beneath(v: *const f32, n: i32, _scale: f64, context: *const Context) -> f64 {
    let Some(context) = Context::read(context) else { return f64::INFINITY };
    wavy_sdk::past_the_picture(&context, ld_look(values(v, n), box_of(&context, 0, 0)))
}
unsafe extern "C" fn ld_process(
    pixels: *mut c_void,
    width: i32,
    height: i32,
    stride: i32,
    v: *const f32,
    n: i32,
    context: *const Context,
) -> i32 {
    let Some((v, context)) = begin(v, n, context) else { return 1 };
    if width <= 0 || height <= 0 || ld_amount(v).abs() < 1e-6 {
        return 0;
    }
    let edge = clamp(whole(v, LD_EDGE, 0), 0, 1) == 1;
    remap(Pixels::new(pixels, stride), width, height, edge, &context, ld_look(v, box_of(&context, width, height)));
    0
}
const LD_SHADER: &str = concat!(
    lens_glsl!(),
    r#"
vec4 wavyEffect(vec4 v, vec2 p, vec2 s) {
  float k = clamp(param_amount, -100., 100.) / 100.;
  if (abs(k) < 1e-6) return v;
  vec4 b = lnBox(s);
  vec2 c = lnSpot(param_center, b);
  float R = max(1., max(max(length(b.xy - c), length(vec2(b.x + b.z, b.y) - c)),
                        max(length(vec2(b.x, b.y + b.w) - c), length(b.xy + b.zw - c))));
  float zoom = 1. + max(0., k) * clamp(param_fill, 0., 100.) / 100.;
  vec2 d = p - c;
  float r2 = dot(d, d) / (R * R);
  float f = (k >= 0. ? 1. + k * r2 : 1. / (1. - k * r2)) / zoom;
  return lnStraight(lnSample(c + d * f, clamp(param_edges, 0, 1) == 1));
}"#,
    "\0"
);
static LD_PARAMETERS: Shared<[Parameter; 4]> = Shared([
    number(c"amount", c"Amount", -100.0, 100.0, 30.0, 1.0, None, None),
    spot(c"center", c"Center", 50.0, 50.0),
    number(c"fill", c"Scale to Fill", 0.0, 100.0, 100.0, 1.0, Some(c" %"), None),
    choice(c"edges", c"Edges", c"Transparent\nClamp", 2, 0),
]);
static LD_HELP: Shared<[*const c_char; 4]> = Shared([
    c"Above 0 bows straight lines outward like a fisheye (barrel); below 0 pulls them in (pincushion)".as_ptr(),
    c"The middle of the lens, in percent of the layer (50, 50 is the middle)".as_ptr(),
    c"Enlarges the picture so a barrel leaves no empty corners: 100% fills them exactly, 0% leaves them".as_ptr(),
    c"What shows where the lens looks past the layer's edge: nothing, or the edge stretched".as_ptr(),
]);
unsafe extern "C" fn ld_control_state(v: *const f32, n: i32, parameter: i32) -> u32 {
    if parameter == 2 && ld_amount(values(v, n)) <= 0.0 {
        WFX_CONTROL_DIMMED
    } else {
        0
    }
}

// ---- Spherize --------------------------------------------------------------------------
const SPH_RADIUS: usize = 0;
const SPH_CENTRE: usize = 1;
const SPH_AMOUNT: usize = SPH_CENTRE + 2;
fn sphere_amount(v: &[f32]) -> f64 {
    clamp(f64::from(value(v, SPH_AMOUNT, 100.0)), -100.0, 100.0) / 100.0
}
unsafe extern "C" fn sphere_inert(v: *const f32, n: i32) -> i32 {
    i32::from(sphere_amount(values(v, n)).abs() < 1e-6)
}
/// Where the ball in `area` takes what it shows at a place.
fn sphere_look(v: &[f32], area: Area, scale: f64) -> impl Fn(f64, f64) -> (f64, f64) {
    let a = sphere_amount(v);
    let (cx, cy) = spot_at(area, v, SPH_CENTRE, 50.0, 50.0);
    let mut reach = max(0.0, f64::from(value(v, SPH_RADIUS, 0.0))) * scale;
    if reach <= 0.0 {
        reach = min(area.w, area.h) / 2.0;
    }
    move |px, py| {
        let (dx, dy) = (px - cx, py - cy);
        let d = (dx * dx + dy * dy).sqrt();
        if d >= reach || d <= 1e-4 {
            return (px, py);
        }
        let r = d / reach;
        let f = if a > 0.0 { r.asin() / (PI / 2.0) } else { (r * (PI / 2.0)).sin() };
        let k = (r + (f - r) * a.abs()) / r;
        (cx + dx * k, cy + dy * k)
    }
}
unsafe extern "C" fn sphere_reads_beneath(v: *const f32, n: i32, _scale: f64, context: *const Context) -> f64 {
    let Some(context) = Context::read(context) else { return f64::INFINITY };
    wavy_sdk::past_the_picture(&context, sphere_look(values(v, n), box_of(&context, 0, 0), scale_of(&context)))
}
unsafe extern "C" fn sphere_process(
    pixels: *mut c_void,
    width: i32,
    height: i32,
    stride: i32,
    v: *const f32,
    n: i32,
    context: *const Context,
) -> i32 {
    let Some((v, context)) = begin(v, n, context) else { return 1 };
    if width <= 0 || height <= 0 || sphere_amount(v).abs() < 1e-6 {
        return 0;
    }
    remap(Pixels::new(pixels, stride), width, height, true, &context, sphere_look(v, box_of(&context, width, height), scale_of(&context)));
    0
}
const SPHERE_SHADER: &str = concat!(
    lens_glsl!(),
    r#"
vec4 wavyEffect(vec4 v, vec2 p, vec2 s) {
  float a = clamp(param_amount, -100., 100.) / 100.;
  if (abs(a) < 1e-6) return v;
  vec4 b = lnBox(s);
  vec2 c = lnSpot(param_center, b);
  float R = max(0., param_radius) * lnScale();
  if (R <= 0.) R = min(b.z, b.w) / 2.;
  vec2 d = p - c;
  float dist = length(d);
  vec2 at = p;
  if (dist < R && dist > 1e-4) {
    float r = dist / R;
    float f = a > 0. ? asin(r) / 1.5707963267949 : sin(r * 1.5707963267949);
    at = c + d * ((r + (f - r) * abs(a)) / r);
  }
  return lnStraight(lnSample(at, true));
}"#,
    "\0"
);
static SPHERE_PARAMETERS: Shared<[Parameter; 3]> = Shared([
    number(c"radius", c"Radius (0 = to the edge)", 0.0, 20000.0, 0.0, 1.0, Some(c" px"), None),
    spot(c"center", c"Center", 50.0, 50.0),
    number(c"amount", c"Amount", -100.0, 100.0, 100.0, 1.0, Some(c" %"), None),
]);
static SPHERE_HELP: Shared<[*const c_char; 3]> = Shared([
    c"How big the ball is, in layer pixels (0: to the layer's nearer edge)".as_ptr(),
    c"Where the ball is, in percent of the layer (50, 50 is the middle)".as_ptr(),
    c"100% wraps the picture round a ball; below 0 sinks it into a dish".as_ptr(),
]);

// ---- Offset ----------------------------------------------------------------------------
const OFF_X: usize = 0;
const OFF_Y: usize = 1;
const OFF_BLEND: usize = 2;
fn offset_inert_of(v: &[f32]) -> bool {
    clamp(divided(v, OFF_BLEND, 0.0, 100.0), 0.0, 1.0) >= 1.0 || (value(v, OFF_X, 200.0) == 0.0 && value(v, OFF_Y, 100.0) == 0.0)
}
unsafe extern "C" fn offset_inert(v: *const f32, n: i32) -> i32 {
    i32::from(offset_inert_of(values(v, n)))
}
unsafe extern "C" fn offset_process(
    pixels: *mut c_void,
    width: i32,
    height: i32,
    stride: i32,
    v: *const f32,
    n: i32,
    context: *const Context,
) -> i32 {
    let Some((v, context)) = begin(v, n, context) else { return 1 };
    if width <= 0 || height <= 0 || offset_inert_of(v) {
        return 0;
    }
    let blend = clamp(divided(v, OFF_BLEND, 0.0, 100.0), 0.0, 1.0);
    let scale = scale_of(&context);
    // The box's whole pixels: what wraps round.
    let area = box_of(&context, width, height);
    let x0 = clamp(trunc_f64_i32((area.x + 1e-6).floor()), 0, width);
    let y0 = clamp(trunc_f64_i32((area.y + 1e-6).floor()), 0, height);
    let x1 = clamp(trunc_f64_i32((area.x + area.w - 1e-6).ceil()), 0, width);
    let y1 = clamp(trunc_f64_i32((area.y + area.h - 1e-6).ceil()), 0, height);
    let (pw, ph) = (x1 - x0, y1 - y0);
    if pw <= 0 || ph <= 0 {
        return 0;
    }
    let around = |shift: f64, period: i32| shift - f64::from(period) * (shift / f64::from(period)).floor();
    let sx = around(clamp(f64::from(value(v, OFF_X, 200.0)), -100000.0, 100000.0) * scale, pw);
    let sy = around(clamp(f64::from(value(v, OFF_Y, 100.0)), -100000.0, 100000.0) * scale, ph);
    // A host's scale that is infinite makes a shift that is no number (0 times
    // it), which put every source column at the lowest int: the C++ read far
    // outside the picture. Left as it was.
    if !(sx.is_finite() && sy.is_finite()) {
        return 0;
    }
    // Each column's two source columns and the share between them, the same on every row.
    let (mut c0, mut c1, mut tx) = (vec![0usize; pw as usize], vec![0usize; pw as usize], vec![0.0f32; pw as usize]);
    for i in 0..pw {
        let mut u = f64::from(i) - sx;
        if u < 0.0 {
            u += f64::from(pw);
        }
        let fu = u.floor();
        let mut a = trunc_f64_i32(fu);
        if a >= pw {
            a -= pw;
        }
        let a = clamp(a, 0, pw - 1);
        c0[i as usize] = a as usize;
        c1[i as usize] = if a + 1 >= pw { 0 } else { (a + 1) as usize };
        tx[i as usize] = (u - fu) as f32;
    }
    let rows = Pixels::new(pixels, stride);
    let kept = copy_of(rows, width, height, &context);
    let source = kept.as_slice();
    let (line, (c0, c1, tx)) = (width as usize * 4, (&c0, &c1, &tx));
    for_rows(&context, ph, #[inline(always)] |begin, end| {
        for j in begin..end {
            let mut w = f64::from(j) - sy;
            if w < 0.0 {
                w += f64::from(ph);
            }
            let fw = w.floor();
            let mut r0 = trunc_f64_i32(fw);
            if r0 >= ph {
                r0 -= ph;
            }
            let r0 = clamp(r0, 0, ph - 1);
            let r1 = if r0 + 1 >= ph { 0 } else { r0 + 1 };
            let ty = (w - fw) as f32;
            let top = &source[(y0 + r0) as usize * line + x0 as usize * 4..][..pw as usize * 4];
            let bottom = &source[(y0 + r1) as usize * line + x0 as usize * 4..][..pw as usize * 4];
            // SAFETY: row y0 + j of the host's picture, this worker's alone.
            let out = unsafe { &mut rows.floats(y0 + j, line)[x0 as usize * 4..][..pw as usize * 4] };
            // The four channels of a pixel at once, each as the C++ worked it out
            // channel by channel: (a(1 - t) + b t)(1 - ty) + (c(1 - t) + d t)ty,
            // then the blend.
            // SAFETY: every source column (c0, c1) is below pw, so all four
            // pixels are in their rows; SSE is part of x86-64.
            unsafe {
                let (top, bottom) = (top.as_ptr(), bottom.as_ptr());
                let (rest_y, down, keep) = (_mm_set1_ps(1.0 - ty), _mm_set1_ps(ty), _mm_set1_ps(blend));
                for (i, o) in out.chunks_exact_mut(4).enumerate() {
                    let (i0, i1) = (*c0.get_unchecked(i) * 4, *c1.get_unchecked(i) * 4);
                    let t = *tx.get_unchecked(i);
                    let (rest, along) = (_mm_set1_ps(1.0 - t), _mm_set1_ps(t));
                    let upper = _mm_add_ps(_mm_mul_ps(_mm_loadu_ps(top.add(i0)), rest), _mm_mul_ps(_mm_loadu_ps(top.add(i1)), along));
                    let lower = _mm_add_ps(_mm_mul_ps(_mm_loadu_ps(bottom.add(i0)), rest), _mm_mul_ps(_mm_loadu_ps(bottom.add(i1)), along));
                    let moved = _mm_add_ps(_mm_mul_ps(upper, rest_y), _mm_mul_ps(lower, down));
                    let own = _mm_loadu_ps(o.as_ptr());
                    _mm_storeu_ps(o.as_mut_ptr(), _mm_add_ps(moved, _mm_mul_ps(_mm_sub_ps(own, moved), keep)));
                }
            }
        }
    });
    0
}
const OFFSET_SHADER: &str = concat!(
    lens_glsl!(),
    r#"
vec4 wavyEffect(vec4 v, vec2 p, vec2 s) {
  float blend = clamp(param_blend / 100., 0., 1.);
  if (blend >= 1. || (param_shiftX == 0. && param_shiftY == 0.)) return v;
  vec4 b = lnBox(s);
  int W = int(s.x), H = int(s.y);
  int x0 = clamp(int(floor(b.x + 1e-6)), 0, W), y0 = clamp(int(floor(b.y + 1e-6)), 0, H);
  int x1 = clamp(int(ceil(b.x + b.z - 1e-6)), 0, W), y1 = clamp(int(ceil(b.y + b.w - 1e-6)), 0, H);
  int pw = x1 - x0, ph = y1 - y0;
  ivec2 at = ivec2(p);
  if (pw <= 0 || ph <= 0 || at.x < x0 || at.x >= x1 || at.y < y0 || at.y >= y1) return v;
  float sx = mod(clamp(param_shiftX, -100000., 100000.) * lnScale(), float(pw));
  float sy = mod(clamp(param_shiftY, -100000., 100000.) * lnScale(), float(ph));
  float u = float(at.x - x0) - sx, w = float(at.y - y0) - sy;
  if (u < 0.) u += float(pw);
  if (w < 0.) w += float(ph);
  float fu = floor(u), fw = floor(w);
  int c0 = int(fu), r0 = int(fw);
  if (c0 >= pw) c0 -= pw;
  if (r0 >= ph) r0 -= ph;
  int c1 = c0 + 1 >= pw ? 0 : c0 + 1, r1 = r0 + 1 >= ph ? 0 : r0 + 1;
  float tx = u - fu, ty = w - fw;
  vec4 o = (lnTexel(ivec2(x0 + c0, y0 + r0), false) * (1. - tx) + lnTexel(ivec2(x0 + c1, y0 + r0), false) * tx) * (1. - ty) +
           (lnTexel(ivec2(x0 + c0, y0 + r1), false) * (1. - tx) + lnTexel(ivec2(x0 + c1, y0 + r1), false) * tx) * ty;
  vec4 own = vec4(v.rgb * v.a, v.a);
  return lnStraight(o + (own - o) * blend);
}"#,
    "\0"
);
static OFFSET_PARAMETERS: Shared<[Parameter; 3]> = Shared([
    number(c"shiftX", c"Shift X", -100000.0, 100000.0, 200.0, 1.0, Some(c" px"), None),
    number(c"shiftY", c"Shift Y", -100000.0, 100000.0, 100.0, 1.0, Some(c" px"), None),
    number(c"blend", c"Blend With Original", 0.0, 100.0, 0.0, 1.0, Some(c" %"), None),
]);
static OFFSET_HELP: Shared<[*const c_char; 3]> = Shared([
    c"How far the picture scrolls to the right, in layer pixels; the layer's width is a whole loop".as_ptr(),
    c"How far the picture scrolls down, in layer pixels; the layer's height is a whole loop".as_ptr(),
    c"How much of the picture as it was shows through".as_ptr(),
]);

// ---- Corner Pin -------------------------------------------------------------------------
const CP_UPPER_LEFT: usize = 0;
const CP_UPPER_RIGHT: usize = CP_UPPER_LEFT + 2;
const CP_LOWER_LEFT: usize = CP_UPPER_RIGHT + 2;
const CP_LOWER_RIGHT: usize = CP_LOWER_LEFT + 2;
const PIN_HOME: [f32; 8] = [0.0, 0.0, 100.0, 0.0, 0.0, 100.0, 100.0, 100.0];
#[derive(Default)]
struct Pin {
    g: f64,
    h: f64,
    a: f64,
    b: f64,
    c: f64,
    d: f64,
    e: f64,
    f: f64,
    gg: f64,
    hh: f64,
    ii: f64,
    ok: bool,
}
/// Heckbert's square-to-quadrilateral map, and its inverse (the adjugate).
fn pin_from(v: &[f32]) -> Pin {
    let at = |index: usize, x: f32, y: f32| {
        (
            clamp(f64::from(value(v, index, x)), -SPOT_LIMIT, SPOT_LIMIT) / 100.0,
            clamp(f64::from(value(v, index + 1, y)), -SPOT_LIMIT, SPOT_LIMIT) / 100.0,
        )
    };
    let (x0, y0) = at(CP_UPPER_LEFT, 0.0, 0.0);
    let (x1, y1) = at(CP_UPPER_RIGHT, 100.0, 0.0);
    let (x2, y2) = at(CP_LOWER_RIGHT, 100.0, 100.0);
    let (x3, y3) = at(CP_LOWER_LEFT, 0.0, 100.0);
    let mut p = Pin::default();
    let (sx, sy) = (x0 - x1 + x2 - x3, y0 - y1 + y2 - y3);
    let (dx1, dx2, dy1, dy2) = (x1 - x2, x3 - x2, y1 - y2, y3 - y2);
    let det = dx1 * dy2 - dx2 * dy1;
    if det.abs() > 1e-12 {
        p.g = (sx * dy2 - dx2 * sy) / det;
        p.h = (dx1 * sy - sx * dy1) / det;
    }
    let (a, b, c) = (x1 - x0 + p.g * x1, x3 - x0 + p.h * x3, x0);
    let (d, e, f) = (y1 - y0 + p.g * y1, y3 - y0 + p.h * y3, y0);
    p.a = e - f * p.h;
    p.b = c * p.h - b;
    p.c = b * f - c * e;
    p.d = f * p.g - d;
    p.e = a - c * p.g;
    p.f = c * d - a * f;
    p.gg = d * p.h - e * p.g;
    p.hh = b * p.g - a * p.h;
    p.ii = a * e - b * d;
    let m = a * p.a + b * p.d + c * p.gg;
    p.ok = m.is_finite() && m.abs() > 1e-12;
    p
}
impl Pin {
    /// Where on the layer, from 0 to 1 across and down it, lies what shows at a
    /// place in its box, told alike; none where nothing does: behind the eye, or on
    /// the horizon, the card does not reach.
    fn on_the_layer(&self, xx: f64, yy: f64) -> Option<(f64, f64)> {
        let den = self.gg * xx + self.hh * yy + self.ii;
        let u = if den != 0.0 { (self.a * xx + self.b * yy + self.c) / den } else { 0.0 };
        let w = if den != 0.0 { (self.d * xx + self.e * yy + self.f) / den } else { 0.0 };
        (den != 0.0 && self.g * u + self.h * w + 1.0 > 0.0).then_some((u, w))
    }
}
/// Up to the horizon it is taken from ever further off; short of that no further
/// than at a corner.
unsafe extern "C" fn pin_reads_beneath(v: *const f32, n: i32, _scale: f64, context: *const Context) -> f64 {
    let Some(context) = Context::read(context) else { return f64::INFINITY };
    let (pin, area) = (pin_from(values(v, n)), box_of(&context, 0, 0));
    if !pin.ok || !(area.w > 0.0 && area.h > 0.0) {
        return 0.0;
    }
    let (left, top) = (-area.x / area.w, -area.y / area.h);
    let seen = [(left, top), (1.0 - left, top), (left, 1.0 - top), (1.0 - left, 1.0 - top)].map(|(xx, yy)| pin.on_the_layer(xx, yy).is_some());
    if seen == [false; 4] {
        return 0.0;
    }
    if seen != [true; 4] {
        return f64::INFINITY;
    }
    wavy_sdk::past_the_picture(&context, |x, y| {
        let on = pin.on_the_layer((x - area.x) / area.w, (y - area.y) / area.h);
        on.map_or((f64::NAN, f64::NAN), |(u, w)| (area.x + u * area.w, area.y + w * area.h))
    })
}
fn pin_inert_of(v: &[f32]) -> bool {
    (0..8).all(|i| value(v, i, PIN_HOME[i]) == PIN_HOME[i])
}
unsafe extern "C" fn pin_inert(v: *const f32, n: i32) -> i32 {
    i32::from(pin_inert_of(values(v, n)))
}
/// Corners pinned outside the layer need room there.
unsafe extern "C" fn pin_reach_with_data(v: *const f32, n: i32, _scale: f64, context: *const Context) -> f64 {
    let Some(context) = Context::read(context) else { return 0.0 };
    if !(context.box_width > 0.0 && context.box_height > 0.0) {
        return 0.0;
    }
    let v = values(v, n);
    let mut most = 0.0f64;
    for i in (0..8).step_by(2) {
        let x = clamp(f64::from(value(v, i, PIN_HOME[i])), -SPOT_LIMIT, SPOT_LIMIT);
        let y = clamp(f64::from(value(v, i + 1, PIN_HOME[i + 1])), -SPOT_LIMIT, SPOT_LIMIT);
        most = max_of3(
            most,
            max_of3(0.0, -x, x - 100.0) / 100.0 * context.box_width,
            max_of3(0.0, -y, y - 100.0) / 100.0 * context.box_height,
        );
    }
    if most > 0.0 {
        (most / 32.0).ceil() * 32.0
    } else {
        0.0
    }
}
/// std::max({a, b, c}) of doubles as MSVC's library comes to it where the
/// first is a number, as every one asked here is: one by one from the lowest,
/// a later one kept only when strictly higher.
fn max_of3(a: f64, b: f64, c: f64) -> f64 {
    let (mut result, mut best) = (a, f64::NEG_INFINITY);
    for v in [a, b, c] {
        if best < v {
            result = v;
            best = v;
        }
    }
    result
}
unsafe extern "C" fn pin_process(
    pixels: *mut c_void,
    width: i32,
    height: i32,
    stride: i32,
    v: *const f32,
    n: i32,
    context: *const Context,
) -> i32 {
    let Some((v, context)) = begin(v, n, context) else { return 1 };
    if width <= 0 || height <= 0 || pin_inert_of(v) {
        return 0;
    }
    let pin = pin_from(v);
    let area = box_of(&context, width, height);
    let rows = Pixels::new(pixels, stride);
    if !pin.ok || !(area.w > 0.0 && area.h > 0.0) {
        // Corners all in a line: the card has no area, and nothing shows.
        each_row(rows, width, height, &context, #[inline(always)] |_, p| p.fill(0.0));
        return 0;
    }
    let kept = copy_of(rows, width, height, &context);
    let source = Picture::new(kept.as_slice(), width, height);
    each_row(rows, width, height, &context, #[inline(always)] |y, d| {
        let yy = (f64::from(y) + 0.5 - area.y) / area.h;
        for (x, o) in (0..width).zip(d.chunks_exact_mut(4)) {
            let xx = (f64::from(x) + 0.5 - area.x) / area.w;
            let Some((u, w)) = pin.on_the_layer(xx, yy) else {
                o.fill(0.0);
                continue;
            };
            // SAFETY: four floats written; SSE is part of x86-64.
            unsafe { _mm_storeu_ps(o.as_mut_ptr(), source.sample(area.x + u * area.w, area.y + w * area.h, false)) };
        }
    });
    0
}
const PIN_SHADER: &str = concat!(
    lens_glsl!(),
    r#"
vec4 wavyEffect(vec4 v, vec2 p, vec2 s) {
  vec2 q0 = clamp(param_upperLeft, -1000., 1000.) / 100., q1 = clamp(param_upperRight, -1000., 1000.) / 100.;
  vec2 q2 = clamp(param_lowerRight, -1000., 1000.) / 100., q3 = clamp(param_lowerLeft, -1000., 1000.) / 100.;
  float sx = q0.x - q1.x + q2.x - q3.x, sy = q0.y - q1.y + q2.y - q3.y;
  float dx1 = q1.x - q2.x, dx2 = q3.x - q2.x, dy1 = q1.y - q2.y, dy2 = q3.y - q2.y;
  float det = dx1 * dy2 - dx2 * dy1, g = 0., h = 0.;
  if (abs(det) > 1e-12) {
    g = (sx * dy2 - dx2 * sy) / det;
    h = (dx1 * sy - sx * dy1) / det;
  }
  float a = q1.x - q0.x + g * q1.x, b = q3.x - q0.x + h * q3.x, c = q0.x;
  float d = q1.y - q0.y + g * q1.y, e = q3.y - q0.y + h * q3.y, f = q0.y;
  float A = e - f * h, B = c * h - b, C = b * f - c * e;
  float D = f * g - d, E = a - c * g, F = c * d - a * f;
  float G = d * h - e * g, H = b * g - a * h, I = a * e - b * d;
  float m = a * A + b * D + c * G;
  if (!(abs(m) > 1e-12)) return vec4(0.);
  vec4 bx = lnBox(s);
  vec2 xy = (p - bx.xy) / bx.zw;
  float den = G * xy.x + H * xy.y + I;
  if (den == 0.) return vec4(0.);
  float u = (A * xy.x + B * xy.y + C) / den, w = (D * xy.x + E * xy.y + F) / den;
  if (!(g * u + h * w + 1. > 0.)) return vec4(0.);
  return lnStraight(lnSample(bx.xy + vec2(u, w) * bx.zw, false));
}"#,
    "\0"
);
static PIN_PARAMETERS: Shared<[Parameter; 4]> = Shared([
    spot(c"upperLeft", c"Upper Left", 0.0, 0.0),
    spot(c"upperRight", c"Upper Right", 100.0, 0.0),
    spot(c"lowerLeft", c"Lower Left", 0.0, 100.0),
    spot(c"lowerRight", c"Lower Right", 100.0, 100.0),
]);
static PIN_HELP: Shared<[*const c_char; 4]> = Shared([
    c"Where the layer's top left corner goes, in percent of the layer (0, 0 is where it is)".as_ptr(),
    c"Where the layer's top right corner goes (100, 0 is where it is)".as_ptr(),
    c"Where the layer's bottom left corner goes (0, 100 is where it is)".as_ptr(),
    c"Where the layer's bottom right corner goes (100, 100 is where it is)".as_ptr(),
]);

// ---- Four-Color Gradient -----------------------------------------------------------------
const FC_POINT1: usize = 0;
const FC_COLOUR1: usize = FC_POINT1 + 2;
const FC_BLEND: usize = FC_POINT1 + 24;
const FC_JITTER: usize = FC_BLEND + 1;
const FC_OPACITY: usize = FC_JITTER + 1;
const FC_MODE: usize = FC_OPACITY + 1;
const FOUR_DEFAULTS: [[f32; 6]; 4] = [
    [10.0, 10.0, 1.0, 0.82, 0.2, 1.0],
    [90.0, 10.0, 0.1, 0.85, 0.75, 1.0],
    [10.0, 90.0, 0.95, 0.25, 0.55, 1.0],
    [90.0, 90.0, 0.35, 0.25, 0.95, 1.0],
];
fn four_inert_of(v: &[f32]) -> bool {
    clamp(divided(v, FC_OPACITY, 100.0, 100.0), 0.0, 1.0) <= 0.0
}
unsafe extern "C" fn four_inert(v: *const f32, n: i32) -> i32 {
    i32::from(four_inert_of(values(v, n)))
}
/// How a generated colour meets the layer's own, as GLSL writes it below.
#[inline(always)]
fn blend_mode(mode: i32, o: f32, g: f32) -> f32 {
    match mode {
        1 => o * g,
        2 => 1.0 - (1.0 - o) * (1.0 - g),
        3 => {
            if o < 0.5 {
                2.0 * o * g
            } else {
                1.0 - 2.0 * (1.0 - o) * (1.0 - g)
            }
        }
        _ => g,
    }
}
unsafe extern "C" fn four_process(
    pixels: *mut c_void,
    width: i32,
    height: i32,
    stride: i32,
    v: *const f32,
    n: i32,
    context: *const Context,
) -> i32 {
    let Some((v, context)) = begin(v, n, context) else { return 1 };
    if width <= 0 || height <= 0 || four_inert_of(v) {
        return 0;
    }
    let opacity = clamp(divided(v, FC_OPACITY, 100.0, 100.0), 0.0, 1.0);
    let area = box_of(&context, width, height);
    let place = raster_place(&context, width, height);
    let (mut px, mut py, mut col) = ([0.0f32; 4], [0.0f32; 4], [[0.0f32; 3]; 4]);
    for i in 0..4 {
        let (sx, sy) = spot_at(area, v, FC_POINT1 + 6 * i, FOUR_DEFAULTS[i][0], FOUR_DEFAULTS[i][1]);
        px[i] = sx as f32;
        py[i] = sy as f32;
        for c in 0..3 {
            col[i][c] = clamp(value(v, FC_COLOUR1 + 6 * i + c, FOUR_DEFAULTS[i][2 + c]), 0.0, 1.0);
        }
    }
    let diagonal = max(1e-6f32, area.w as f32 * area.w as f32 + area.h as f32 * area.h as f32);
    let blend = clamp(divided(v, FC_BLEND, 70.0, 100.0), 0.0, 1.0);
    let exponent = (1.5 + 14.5 * (1.0 - blend) * (1.0 - blend)) * 0.5;
    let jitter = clamp(divided(v, FC_JITTER, 10.0, 100.0), 0.0, 1.0) * 0.05;
    let mode = clamp(whole(v, FC_MODE, 0), 0, 3);
    // The jitter's dither lies on the layer: a number for each pixel counted
    // from the layer's middle, the same however the raster is framed.
    let (mid_x, mid_y) = middle_of(area);
    each_row(Pixels::new(pixels, stride), width, height, &context, #[inline(always)] |y, p| {
        let qy = (place.y + y) as f32 + 0.5;
        let dy2 = py.map(|py| (qy - py) * (qy - py));
        let dither = wavy_hash(trunc_i32((qy - mid_y).floor()) as u32 ^ wavy_hash(0.0f32.to_bits()));
        for (block, p) in p.chunks_mut(RUN * 4).enumerate() {
            // The run's pixels, a channel at a time.
            let mut pixels = [[0.0f32; 4]; RUN];
            pixels.as_flattened_mut()[..p.len()].copy_from_slice(p);
            let mut own = [[0.0f32; RUN]; 4];
            for (i, o) in pixels.iter().enumerate() {
                (own[0][i], own[1][i], own[2][i], own[3][i]) = (o[0], o[1], o[2], o[3]);
            }
            if !any(|i| !(own[3][i] <= 0.0)) {
                continue;
            }
            let left = place.x + (block * RUN) as i32;
            let qx = run(|i| (left + i as i32) as f32 + 0.5);
            let d: [Run; 4] = std::array::from_fn(|q| run(|i| ((qx[i] - px[q]) * (qx[i] - px[q]) + dy2[q]) / diagonal));
            let least = run(|i| min(min(d[0][i], d[2][i]), min(d[1][i], d[3][i])) + 1e-6);
            let w: [Run; 4] = std::array::from_fn(|q| run(|i| exp2_of(exponent * log2_of(least[i] / (d[q][i] + 1e-6)))));
            let total = run(|i| (w[0][i] + w[2][i]) + (w[1][i] + w[3][i]));
            let noise = if jitter > 0.0 {
                run(|i| {
                    let h = wavy_hash(whole_of((qx[i] - mid_x).floor()) as u32 ^ dither);
                    ((h >> 8) as i32 as f32 * (1.0 / 16777216.0) - 0.5) * 2.0 * jitter
                })
            } else {
                [0.0; RUN]
            };
            for c in 0..3 {
                let tone = run(|i| {
                    let sum = (w[0][i] * col[0][c] + w[2][i] * col[2][c]) + (w[1][i] * col[1][c] + w[3][i] * col[3][c]);
                    clamp(sum / total[i] + noise[i], 0.0, 1.0)
                });
                let was = own[c];
                let made = match mode {
                    1 => run(|i| blend_mode(1, was[i], tone[i])),
                    2 => run(|i| blend_mode(2, was[i], tone[i])),
                    3 => run(|i| blend_mode(3, was[i], tone[i])),
                    _ => tone,
                };
                let laid = run(|i| was[i] + (made[i] - was[i]) * opacity);
                own[c] = run(|i| if own[3][i] <= 0.0 { was[i] } else { laid[i] });
            }
            for (i, o) in pixels.iter_mut().enumerate() {
                *o = [own[0][i], own[1][i], own[2][i], own[3][i]];
            }
            p.copy_from_slice(&pixels.as_flattened()[..p.len()]);
        }
    });
    0
}
const FOUR_SHADER: &str = concat!(
    lens_glsl!(),
    r#"
float fcDistance(vec2 p, vec2 q, float diagonal) { vec2 o = p - q; return (o.x * o.x + o.y * o.y) / diagonal; }
float fcMode(int mode, float o, float g) {
  if (mode == 1) return o * g;
  if (mode == 2) return 1. - (1. - o) * (1. - g);
  if (mode == 3) return o < .5 ? 2. * o * g : 1. - 2. * (1. - o) * (1. - g);
  return g;
}
vec4 wavyEffect(vec4 v, vec2 p, vec2 s) {
  float opacity = clamp(param_opacity / 100., 0., 1.);
  if (opacity <= 0. || v.a <= 0.) return v;
  vec4 b = lnBox(s);
  float diagonal = max(1e-6, b.z * b.z + b.w * b.w);
  float d1 = fcDistance(p, lnSpot(param_point1, b), diagonal), d2 = fcDistance(p, lnSpot(param_point2, b), diagonal);
  float d3 = fcDistance(p, lnSpot(param_point3, b), diagonal), d4 = fcDistance(p, lnSpot(param_point4, b), diagonal);
  float least = min(min(d1, d2), min(d3, d4));
  float blend = clamp(param_blend / 100., 0., 1.);
  float e = (1.5 + 14.5 * (1. - blend) * (1. - blend)) * .5;
  float w1 = pow((least + 1e-6) / (d1 + 1e-6), e), w2 = pow((least + 1e-6) / (d2 + 1e-6), e);
  float w3 = pow((least + 1e-6) / (d3 + 1e-6), e), w4 = pow((least + 1e-6) / (d4 + 1e-6), e);
  float total = w1 + w2 + w3 + w4;
  vec3 g = (clamp(param_color1.rgb, 0., 1.) * w1 + clamp(param_color2.rgb, 0., 1.) * w2 +
            clamp(param_color3.rgb, 0., 1.) * w3 + clamp(param_color4.rgb, 0., 1.) * w4) / total;
  float jitter = clamp(param_jitter / 100., 0., 1.) * .05;
  if (jitter > 0.) g += (wavyRandom(p - (b.xy + b.zw * .5), 0.) - .5) * 2. * jitter;
  g = clamp(g, 0., 1.);
  int mode = clamp(param_mode, 0, 3);
  vec3 o = v.rgb;
  return vec4(o.r + (fcMode(mode, o.r, g.r) - o.r) * opacity, o.g + (fcMode(mode, o.g, g.g) - o.g) * opacity,
              o.b + (fcMode(mode, o.b, g.b) - o.b) * opacity, v.a);
}"#,
    "\0"
);
static FOUR_PARAMETERS: Shared<[Parameter; 14]> = Shared([
    group(c"Positions & Colours", false),
    spot(c"point1", c"Point 1", 10.0, 10.0),
    color(c"color1", c"Colour 1", 1.0, 0.82, 0.2, 1.0),
    spot(c"point2", c"Point 2", 90.0, 10.0),
    color(c"color2", c"Colour 2", 0.1, 0.85, 0.75, 1.0),
    spot(c"point3", c"Point 3", 10.0, 90.0),
    color(c"color3", c"Colour 3", 0.95, 0.25, 0.55, 1.0),
    spot(c"point4", c"Point 4", 90.0, 90.0),
    color(c"color4", c"Colour 4", 0.35, 0.25, 0.95, 1.0),
    group_end(),
    number(c"blend", c"Blend", 0.0, 100.0, 70.0, 1.0, Some(c" %"), None),
    number(c"jitter", c"Jitter", 0.0, 100.0, 10.0, 1.0, Some(c" %"), None),
    number(c"opacity", c"Opacity", 0.0, 100.0, 100.0, 1.0, Some(c" %"), None),
    choice(c"mode", c"Blending Mode", c"Normal\nMultiply\nScreen\nOverlay", 4, 0),
]);
static FOUR_HELP: Shared<[*const c_char; 14]> = Shared([
    c"The four points and the colour at each".as_ptr(),
    c"Where the first colour sits, in percent of the layer".as_ptr(),
    c"The first colour".as_ptr(),
    c"Where the second colour sits".as_ptr(),
    c"The second colour".as_ptr(),
    c"Where the third colour sits".as_ptr(),
    c"The third colour".as_ptr(),
    c"Where the fourth colour sits".as_ptr(),
    c"The fourth colour".as_ptr(),
    std::ptr::null(),
    c"How softly the colours run into one another: low keeps a patch of each round its point".as_ptr(),
    c"A little noise so a smooth ramp does not band (10% is about a level of 255)".as_ptr(),
    c"How much of the layer's own colour the gradient replaces".as_ptr(),
    c"How the gradient meets the layer's colours".as_ptr(),
]);

// ---- Checkerboard ------------------------------------------------------------------------
const CK_ANCHOR: usize = 0;
const CK_SIZE: usize = CK_ANCHOR + 2;
const CK_A: usize = CK_SIZE + 1;
const CK_B: usize = CK_A + 4;
const CK_OPACITY: usize = CK_B + 4;
const CK_MODE: usize = CK_OPACITY + 1;
fn check_inert_of(v: &[f32]) -> bool {
    clamp(divided(v, CK_OPACITY, 100.0, 100.0), 0.0, 1.0) <= 0.0
}
unsafe extern "C" fn check_inert(v: *const f32, n: i32) -> i32 {
    i32::from(check_inert_of(values(v, n)))
}
/// +1 over the first square of each two along u (in squares), -1 over the
/// second, crossing over a pixel's width at each edge.
#[inline(always)]
fn check_wave(u: f32, size: f32) -> f32 {
    let t = (u + 0.5) * 0.5;
    clamp(2.0 * (0.25 - (t - t.floor() - 0.5).abs()) * size / 0.5, -1.0, 1.0)
}
unsafe extern "C" fn check_process(
    pixels: *mut c_void,
    width: i32,
    height: i32,
    stride: i32,
    v: *const f32,
    n: i32,
    context: *const Context,
) -> i32 {
    let Some((v, context)) = begin(v, n, context) else { return 1 };
    if width <= 0 || height <= 0 || check_inert_of(v) {
        return 0;
    }
    let opacity = clamp(divided(v, CK_OPACITY, 100.0, 100.0), 0.0, 1.0);
    let area = box_of(&context, width, height);
    let place = raster_place(&context, width, height);
    let (ax, ay) = spot_at(area, v, CK_ANCHOR, 50.0, 50.0);
    let (ax, ay) = (ax as f32, ay as f32);
    let size = max(1.0f32, (clamp(f64::from(value(v, CK_SIZE, 60.0)), 1.0, 4000.0) * scale_of(&context)) as f32);
    let mode = clamp(whole(v, CK_MODE, 0), 0, 3);
    let (default_a, default_b) = ([1.0f32, 1.0, 1.0, 1.0], [0.0f32, 0.0, 0.0, 1.0]);
    let (mut ca, mut cb) = ([0.0f32; 4], [0.0f32; 4]);
    for k in 0..4 {
        ca[k] = clamp(value(v, CK_A + k, default_a[k]), 0.0, 1.0);
        cb[k] = clamp(value(v, CK_B + k, default_b[k]), 0.0, 1.0);
    }
    each_row(Pixels::new(pixels, stride), width, height, &context, #[inline(always)] |y, p| {
        let wy = check_wave(((place.y + y) as f32 + 0.5 - ay) / size, size);
        for (x, o) in (0..width).zip(p.chunks_exact_mut(4)) {
            if o[3] <= 0.0 {
                continue;
            }
            let cover = 0.5 + 0.5 * check_wave(((place.x + x) as f32 + 0.5 - ax) / size, size) * wy;
            if mode == 3 {
                o[3] *= 1.0 - opacity + opacity * cover;
                continue;
            }
            let pa = ca[3] * cover + cb[3] * (1.0 - cover);
            let mut pre = [0.0f32; 3];
            for c in 0..3 {
                pre[c] = ca[c] * ca[3] * cover + cb[c] * cb[3] * (1.0 - cover);
            }
            if mode == 0 {
                for c in 0..3 {
                    o[c] = o[c] * (1.0 - opacity * pa) + opacity * pre[c];
                }
                continue;
            }
            for c in 0..3 {
                let k = if pa > 0.0 { pre[c] / pa } else { 0.0 };
                o[c] = o[c] + (blend_mode(mode, o[c], k) - o[c]) * (opacity * pa);
            }
        }
    });
    0
}
const CHECK_SHADER: &str = concat!(
    lens_glsl!(),
    r#"
float ckWave(float u, float size) { float t = (u + .5) * .5; return clamp(2. * (.25 - abs(t - floor(t) - .5)) * size / .5, -1., 1.); }
float ckMode(int mode, float o, float g) { return mode == 1 ? o * g : 1. - (1. - o) * (1. - g); }
vec4 wavyEffect(vec4 v, vec2 p, vec2 s) {
  float opacity = clamp(param_opacity / 100., 0., 1.);
  if (opacity <= 0. || v.a <= 0.) return v;
  vec2 anchor = lnSpot(param_anchor, lnBox(s));
  float size = max(1., clamp(param_size, 1., 4000.) * lnScale());
  float cover = .5 + .5 * ckWave((p.x - anchor.x) / size, size) * ckWave((p.y - anchor.y) / size, size);
  int mode = clamp(param_mode, 0, 3);
  if (mode == 3) return vec4(v.rgb, v.a * (1. - opacity + opacity * cover));
  vec4 A = clamp(param_colorA, 0., 1.), B = clamp(param_colorB, 0., 1.);
  float pa = A.a * cover + B.a * (1. - cover);
  vec3 pre = A.rgb * A.a * cover + B.rgb * B.a * (1. - cover);
  if (mode == 0) return vec4(v.rgb * (1. - opacity * pa) + opacity * pre, v.a);
  vec3 k = pa > 0. ? pre / pa : vec3(0.);
  float amount = opacity * pa;
  return vec4(v.r + (ckMode(mode, v.r, k.r) - v.r) * amount, v.g + (ckMode(mode, v.g, k.g) - v.g) * amount,
              v.b + (ckMode(mode, v.b, k.b) - v.b) * amount, v.a);
}"#,
    "\0"
);
static CHECK_PARAMETERS: Shared<[Parameter; 6]> = Shared([
    spot(c"anchor", c"Anchor", 50.0, 50.0),
    number(c"size", c"Size", 1.0, 4000.0, 60.0, 1.0, Some(c" px"), None),
    color(c"colorA", c"Colour A", 1.0, 1.0, 1.0, 1.0),
    color(c"colorB", c"Colour B", 0.0, 0.0, 0.0, 1.0),
    number(c"opacity", c"Opacity", 0.0, 100.0, 100.0, 1.0, Some(c" %"), None),
    choice(c"mode", c"Blending Mode", c"Normal\nMultiply\nScreen\nStencil Alpha", 4, 0),
]);
static CHECK_HELP: Shared<[*const c_char; 6]> = Shared([
    c"Where a corner of the squares sits, in percent of the layer (50, 50 is the middle)".as_ptr(),
    c"How wide each square is, in layer pixels".as_ptr(),
    c"The first squares' colour (clear lets the layer show)".as_ptr(),
    c"The other squares' colour (clear lets the layer show)".as_ptr(),
    c"How strongly the squares are laid over the layer".as_ptr(),
    c"How the squares meet the layer: Stencil Alpha keeps the layer only in the squares of Colour A".as_ptr(),
]);
unsafe extern "C" fn check_control_state(v: *const f32, n: i32, parameter: i32) -> u32 {
    if (parameter == 2 || parameter == 3) && whole(values(v, n), CK_MODE, 0) == 3 {
        WFX_CONTROL_DIMMED
    } else {
        0
    }
}

// ---- Grid --------------------------------------------------------------------------------
const GR_ANCHOR: usize = 0;
const GR_SIZE: usize = GR_ANCHOR + 2;
const GR_WIDTH: usize = GR_SIZE + 1;
const GR_COLOUR: usize = GR_WIDTH + 1;
const GR_OPACITY: usize = GR_COLOUR + 4;
const GR_INVERT: usize = GR_OPACITY + 1;
fn grid_inert_of(v: &[f32]) -> bool {
    clamp(divided(v, GR_OPACITY, 100.0, 100.0), 0.0, 1.0) <= 0.0
}
unsafe extern "C" fn grid_inert(v: *const f32, n: i32) -> i32 {
    i32::from(grid_inert_of(values(v, n)))
}
/// How much of a pixel whose middle is `d` from a line `w` wide the line covers.
#[inline(always)]
fn line_cover(d: f32, w: f32) -> f32 {
    clamp(min(d + 0.5, w * 0.5) - max(d - 0.5, -w * 0.5), 0.0, 1.0)
}
unsafe extern "C" fn grid_process(
    pixels: *mut c_void,
    width: i32,
    height: i32,
    stride: i32,
    v: *const f32,
    n: i32,
    context: *const Context,
) -> i32 {
    let Some((v, context)) = begin(v, n, context) else { return 1 };
    if width <= 0 || height <= 0 || grid_inert_of(v) {
        return 0;
    }
    let opacity = clamp(divided(v, GR_OPACITY, 100.0, 100.0), 0.0, 1.0);
    let area = box_of(&context, width, height);
    let place = raster_place(&context, width, height);
    let (ax, ay) = spot_at(area, v, GR_ANCHOR, 50.0, 50.0);
    let (ax, ay) = (ax as f32, ay as f32);
    let scale = scale_of(&context);
    let size = max(1.0f32, (clamp(f64::from(value(v, GR_SIZE, 100.0)), 2.0, 4000.0) * scale) as f32);
    let line_width = (clamp(f64::from(value(v, GR_WIDTH, 3.0)), 0.0, 1000.0) * scale) as f32;
    let invert = value(v, GR_INVERT, 0.0) > 0.5;
    let mut colour = [0.0f32; 4];
    for (k, c) in colour.iter_mut().enumerate() {
        *c = clamp(value(v, GR_COLOUR + k, 1.0), 0.0, 1.0);
    }
    each_row(Pixels::new(pixels, stride), width, height, &context, #[inline(always)] |y, p| {
        let uy = ((place.y + y) as f32 + 0.5 - ay) / size;
        let cover_y = line_cover((uy - (uy + 0.5).floor()).abs() * size, line_width);
        for (x, o) in (0..width).zip(p.chunks_exact_mut(4)) {
            if o[3] <= 0.0 {
                continue;
            }
            let ux = ((place.x + x) as f32 + 0.5 - ax) / size;
            let mut cover = max(line_cover((ux - (ux + 0.5).floor()).abs() * size, line_width), cover_y);
            if invert {
                cover = 1.0 - cover;
            }
            let k = cover * colour[3] * opacity;
            for c in 0..3 {
                o[c] = o[c] * (1.0 - k) + colour[c] * k;
            }
        }
    });
    0
}
const GRID_SHADER: &str = concat!(
    lens_glsl!(),
    r#"
float grCover(float d, float w) { return clamp(min(d + .5, w * .5) - max(d - .5, -w * .5), 0., 1.); }
vec4 wavyEffect(vec4 v, vec2 p, vec2 s) {
  float opacity = clamp(param_opacity / 100., 0., 1.);
  if (opacity <= 0. || v.a <= 0.) return v;
  vec2 anchor = lnSpot(param_anchor, lnBox(s));
  float size = max(1., clamp(param_size, 2., 4000.) * lnScale()), w = clamp(param_lineWidth, 0., 1000.) * lnScale();
  vec2 u = (p - anchor) / size;
  float cover = max(grCover(abs(u.x - floor(u.x + .5)) * size, w), grCover(abs(u.y - floor(u.y + .5)) * size, w));
  if (param_invert) cover = 1. - cover;
  vec4 c = clamp(param_color, 0., 1.);
  float k = cover * c.a * opacity;
  return vec4(v.rgb * (1. - k) + c.rgb * k, v.a);
}"#,
    "\0"
);
static GRID_PARAMETERS: Shared<[Parameter; 6]> = Shared([
    spot(c"anchor", c"Anchor", 50.0, 50.0),
    number(c"size", c"Size", 2.0, 4000.0, 100.0, 1.0, Some(c" px"), None),
    number(c"lineWidth", c"Line Width", 0.0, 1000.0, 3.0, 0.5, Some(c" px"), None),
    color(c"color", c"Colour", 1.0, 1.0, 1.0, 1.0),
    number(c"opacity", c"Opacity", 0.0, 100.0, 100.0, 1.0, Some(c" %"), None),
    toggle(c"invert", c"Invert Grid", false, None),
]);
static GRID_HELP: Shared<[*const c_char; 6]> = Shared([
    c"Where two lines cross, in percent of the layer (50, 50 is the middle)".as_ptr(),
    c"How far apart the lines are, in layer pixels".as_ptr(),
    c"How thick the lines are, in layer pixels".as_ptr(),
    c"The lines' colour".as_ptr(),
    c"How strongly the lines are laid over the layer".as_ptr(),
    c"Fill the cells and leave the lines instead".as_ptr(),
]);

// ---- Lens Flare ------------------------------------------------------------------------
const FL_CENTRE: usize = 0;
const FL_BRIGHTNESS: usize = FL_CENTRE + 2;
const FL_TYPE: usize = FL_BRIGHTNESS + 1;
const FL_COLOUR: usize = FL_TYPE + 1;
const FL_BLEND: usize = FL_COLOUR + 4;
// The fields of a look, in the table's order.
const F_CORE_I: usize = 0;
const F_CORE_W: usize = 1;
const F_GLOW_I: usize = 2;
const F_GLOW_W: usize = 3;
const F_CORE_R: usize = 4;
const F_CORE_G: usize = 5;
const F_CORE_B: usize = 6;
const F_RAY_N: usize = 7;
const F_RAY_EXP: usize = 8;
const F_RAY_I: usize = 9;
const F_RAY_W: usize = 10;
const F_RAY_R: usize = 11;
const F_SPOKE_N: usize = 14;
const F_SPOKE_I: usize = 15;
const F_SPOKE_LEN: usize = 16;
const F_SPOKE_THICK: usize = 17;
const F_SPOKE_TURN: usize = 18;
const F_RING_R: usize = 19;
const F_RING_W: usize = 20;
const F_RING_I: usize = 21;
const F_STREAK_I: usize = 22;
const F_STREAK_H: usize = 23;
const F_STREAK_L: usize = 24;
const F_STREAK_R: usize = 25;
const F_GHOST_N: usize = 28;
const F_GHOST_START: usize = 29;
const F_GHOST_STEP: usize = 30;
const F_GHOST_MIN: usize = 31;
const F_GHOST_MAX: usize = 32;
const F_GHOST_I: usize = 33;
const F_GHOST_SOFT: usize = 34;
const F_GHOST_HEX: usize = 35;
const F_FIELDS: usize = 36;
const FLARE_FIELD_NAMES: [&str; F_FIELDS] = [
    "coreI", "coreW", "glowI", "glowW", "coreR", "coreG", "coreB", "rayN", "rayExp", "rayI", "rayW", "rayR", "rayG", "rayB", "spokeN",
    "spokeI", "spokeLen", "spokeThick", "spokeTurn", "ringR", "ringW", "ringI", "streakI", "streakH", "streakL", "streakR", "streakG",
    "streakB", "ghostN", "ghostStart", "ghostStep", "ghostMin", "ghostMax", "ghostI", "ghostSoft", "ghostHex",
];
/// Distances are shares of the layer's diagonal: the flare keeps its look
/// whatever size the layer is.
const FLARE_LOOKS: [[f32; F_FIELDS]; 3] = [
    // 50-300mm Zoom
    [
        1.2, 0.012, 0.5, 0.055, 1.0, 0.93, 0.82, 90.0, 6.0, 0.55, 0.09, 1.0, 0.86, 0.7, 0.0, 0.0, 0.1, 0.002, 0.0, 0.15, 0.012, 0.18, 0.0,
        0.002, 0.3, 1.0, 1.0, 1.0, 7.0, 0.55, 0.3, 0.012, 0.055, 0.24, 0.3, 0.35,
    ],
    // 35mm Prime
    [
        1.6, 0.016, 0.65, 0.08, 1.0, 0.87, 0.68, 48.0, 10.0, 0.3, 0.06, 1.0, 0.82, 0.6, 6.0, 0.8, 0.22, 0.0016, 0.0833333, 0.3, 0.025, 0.06,
        0.0, 0.002, 0.3, 1.0, 1.0, 1.0, 4.0, 0.4, 0.45, 0.04, 0.09, 0.17, 0.6, 0.0,
    ],
    // 105mm Prime
    [
        1.1, 0.009, 0.3, 0.04, 0.88, 0.94, 1.0, 36.0, 8.0, 0.3, 0.06, 0.8, 0.9, 1.0, 4.0, 0.3, 0.1, 0.0014, 0.125, 0.07, 0.005, 0.3, 0.9,
        0.0025, 0.4, 0.55, 0.72, 1.0, 6.0, 0.5, 0.28, 0.01, 0.035, 0.28, 0.12, 1.0,
    ],
];
fn flare_hash(a: u32, b: u32, c: u32) -> u32 {
    let h = a.wrapping_mul(0x9E3779B1) ^ b.wrapping_mul(0x85EBCA6B) ^ c.wrapping_mul(0xC2B2AE35);
    wavy_hash(h)
}
fn flare_unit(h: u32) -> f32 {
    (h >> 8) as f32 / 16777216.0
}
fn flare_inert_of(v: &[f32]) -> bool {
    clamp(divided(v, FL_BRIGHTNESS, 100.0, 100.0), 0.0, 3.0) <= 0.0 || clamp(divided(v, FL_BLEND, 0.0, 100.0), 0.0, 1.0) >= 1.0
}
unsafe extern "C" fn flare_inert(v: *const f32, n: i32) -> i32 {
    i32::from(flare_inert_of(values(v, n)))
}
struct Ghost {
    x: f32,
    y: f32,
    radius: f32,
    reach: f32,
    colour: [f32; 3],
    strength: f32,
    hex: bool,
}
unsafe extern "C" fn flare_process(
    pixels: *mut c_void,
    width: i32,
    height: i32,
    stride: i32,
    v: *const f32,
    n: i32,
    context: *const Context,
) -> i32 {
    let Some((v, context)) = begin(v, n, context) else { return 1 };
    if width <= 0 || height <= 0 || flare_inert_of(v) {
        return 0;
    }
    let brightness = clamp(divided(v, FL_BRIGHTNESS, 100.0, 100.0), 0.0, 3.0);
    let blend = clamp(divided(v, FL_BLEND, 0.0, 100.0), 0.0, 1.0);
    let kind = clamp(whole(v, FL_TYPE, 0), 0, 2);
    let look = &FLARE_LOOKS[kind as usize];
    let area = box_of(&context, width, height);
    let place = raster_place(&context, width, height);
    let (cx, cy) = spot_at(area, v, FL_CENTRE, 30.0, 30.0);
    let (cx, cy) = (cx as f32, cy as f32);
    let (ax, ay) = (area.x as f32 + area.w as f32 * 0.5, area.y as f32 + area.h as f32 * 0.5);
    let diagonal = max(1.0f32, (area.w as f32 * area.w as f32 + area.h as f32 * area.h as f32).sqrt());
    // The ghosts are the same for every pixel: worked out once.
    let mut ghosts = Vec::new();
    for j in 0..trunc_i32(look[F_GHOST_N]) {
        let mut h = [0.0f32; 6];
        for k in 1..=5u32 {
            h[k as usize] = flare_unit(flare_hash(j as u32, kind as u32, k));
        }
        let at = look[F_GHOST_START] - look[F_GHOST_STEP] * j as f32 + (h[1] - 0.5) * look[F_GHOST_STEP] * 0.5;
        let radius = (look[F_GHOST_MIN] + (look[F_GHOST_MAX] - look[F_GHOST_MIN]) * h[2]) * diagonal;
        let phase = [0.0f32, 0.33, 0.67];
        let mut colour = [0.0f32; 3];
        for k in 0..3 {
            colour[k] = mixf(1.0, 0.5 + 0.5 * (6.28318531f32 * (h[3] + phase[k])).cos(), 0.65);
        }
        ghosts.push(Ghost {
            x: ax + (cx - ax) * at,
            y: ay + (cy - ay) * at,
            radius,
            reach: 1.4 * radius * radius, // a little past where e2 reaches 1.34
            colour,
            strength: look[F_GHOST_I] * (0.4 + 0.6 * h[4]),
            hex: h[5] < look[F_GHOST_HEX],
        });
    }
    let tint_alpha = clamp(value(v, FL_COLOUR + 3, 1.0), 0.0, 1.0);
    let mut tint = [0.0f32; 3];
    for (k, t) in tint.iter_mut().enumerate() {
        *t = clamp(value(v, FL_COLOUR + k, 1.0), 0.0, 1.0) * (tint_alpha * brightness);
    }
    // Light, premultiplied: added up to white, never taking from what is
    // already brighter, and the coverage grows to hold it.
    let lay = |d: &mut [f32], light: [f32; 3]| {
        let o = [d[0], d[1], d[2], d[3]];
        for k in 0..3 {
            d[k] = o[k] + max(0.0f32, min(light[k] * tint[k], 1.0 - o[k]));
        }
        d[3] = min(1.0f32, max(o[3], max(d[0], max(d[1], d[2]))));
        for k in 0..4 {
            d[k] = mixf(d[k], o[k], blend);
        }
    };
    // Four pixels of a row at a time, every sum as the shader makes it. What
    // depends on the row alone -- which ghosts it crosses, how far down the
    // streak it is -- and each slice of rays is worked out once.
    let slices = max(1, trunc_i32(look[F_RAY_N]));
    let slice_amp: Vec<f32> = (0..slices).map(|k| flare_unit(flare_hash(k as u32, kind as u32, 7))).collect();
    let slice_len: Vec<f32> = (0..slices).map(|k| flare_unit(flare_hash(k as u32, kind as u32, 8))).collect();
    let (ghosts, slice_amp, slice_len) = (&ghosts, &slice_amp, &slice_len);
    let w = width as usize;
    let rows = Pixels::new(pixels, stride);
    for_rows(&context, height, #[inline(always)] |begin, end| {
        let mut crossing: Vec<&Ghost> = Vec::new();
        for y in begin..end {
            // SAFETY: row y of the host's picture, this worker's alone.
            let p = unsafe { rows.floats(y, w * 4) };
            let py = (place.y + y) as f32 + 0.5;
            let qy = py - cy;
            crossing.clear();
            crossing.extend(ghosts.iter().filter(|g| (py - g.y) * (py - g.y) <= g.reach));
            let down = qy.abs() / diagonal;
            let streak_row = look[F_STREAK_I] > 0.0 && down < 12.0 * look[F_STREAK_H];
            let streak_down = if streak_row { look[F_STREAK_I] * (-down / look[F_STREAK_H]).exp() } else { 0.0 };
            // SAFETY: SSE is part of x86-64.
            unsafe {
                let (zero, one) = (_mm_setzero_ps(), _mm_set1_ps(1.0));
                let positive = _mm_castsi128_ps(_mm_set1_epi32(0x7fffffff));
                let (dd, steps) = (_mm_set1_ps(diagonal), _mm_setr_ps(0.0, 1.0, 2.0, 3.0));
                let (lane_qy, lane_qy2) = (_mm_set1_ps(qy), _mm_set1_ps(qy * qy));
                let set = |x: f32| _mm_set1_ps(x);
                let mut x = 0;
                while x < width {
                    let lane_px = _mm_add_ps(set((place.x + x) as f32 + 0.5), steps);
                    let lane_qx = _mm_sub_ps(lane_px, set(cx));
                    let r = _mm_div_ps(_mm_sqrt_ps(_mm_add_ps(_mm_mul_ps(lane_qx, lane_qx), lane_qy2)), dd);
                    let mut core = _mm_mul_ps(set(look[F_GLOW_I]), exp4(_mm_sub_ps(zero, _mm_div_ps(r, set(look[F_GLOW_W])))));
                    let hot = _mm_cmplt_ps(r, set(5.0 * look[F_CORE_W]));
                    if _mm_movemask_ps(hot) != 0 {
                        let k = _mm_div_ps(r, set(look[F_CORE_W]));
                        core = _mm_add_ps(core, _mm_and_ps(hot, _mm_mul_ps(set(look[F_CORE_I]), exp4(_mm_sub_ps(zero, _mm_mul_ps(k, k))))));
                    }
                    let mut light = [
                        _mm_mul_ps(set(look[F_CORE_R]), core),
                        _mm_mul_ps(set(look[F_CORE_G]), core),
                        _mm_mul_ps(set(look[F_CORE_B]), core),
                    ];
                    let away = _mm_cmpgt_ps(r, set(1e-6));
                    let fine = if look[F_RAY_I] > 0.0 { _mm_and_ps(away, _mm_cmplt_ps(r, set(8.0 * look[F_RAY_W]))) } else { zero };
                    let star = if look[F_SPOKE_I] > 0.0 { _mm_and_ps(away, _mm_cmplt_ps(r, set(8.0 * look[F_SPOKE_LEN]))) } else { zero };
                    if _mm_movemask_ps(_mm_or_ps(fine, star)) != 0 {
                        let turn = _mm_div_ps(atan2x4(lane_qy, lane_qx), set(6.28318531));
                        let mut rays = zero;
                        if _mm_movemask_ps(fine) != 0 {
                            let t = _mm_mul_ps(_mm_add_ps(turn, one), set(look[F_RAY_N]));
                            let i = floor4(t);
                            let f = _mm_sub_ps(t, i);
                            let slice: [i32; 4] = std::mem::transmute(_mm_cvttps_epi32(i));
                            let (mut a0, mut a1, mut l0, mut l1) = ([0.0f32; 4], [0.0f32; 4], [0.0f32; 4], [0.0f32; 4]);
                            for k in 0..4 {
                                let mut k0 = slice[k] % slices;
                                if k0 < 0 {
                                    k0 += slices;
                                }
                                let k1 = if k0 + 1 >= slices { 0 } else { k0 + 1 };
                                a0[k] = slice_amp[k0 as usize];
                                a1[k] = slice_amp[k1 as usize];
                                l0[k] = slice_len[k0 as usize];
                                l1[k] = slice_len[k1 as usize];
                            }
                            let sm = _mm_mul_ps(_mm_mul_ps(f, f), _mm_sub_ps(set(3.0), _mm_add_ps(f, f)));
                            let amp = exp2x4(_mm_mul_ps(set(look[F_RAY_EXP]), log2x4(mix4(_mm_loadu_ps(a0.as_ptr()), _mm_loadu_ps(a1.as_ptr()), sm))));
                            let len = _mm_mul_ps(set(look[F_RAY_W]), _mm_add_ps(set(0.5), mix4(_mm_loadu_ps(l0.as_ptr()), _mm_loadu_ps(l1.as_ptr()), sm)));
                            rays = _mm_and_ps(fine, _mm_mul_ps(_mm_mul_ps(set(look[F_RAY_I]), amp), exp4(_mm_sub_ps(zero, _mm_div_ps(r, len)))));
                        }
                        if _mm_movemask_ps(star) != 0 {
                            let m = set(look[F_SPOKE_N]);
                            let lane_x = _mm_add_ps(_mm_mul_ps(_mm_sub_ps(turn, set(look[F_SPOKE_TURN])), m), set(0.5));
                            let off = _mm_mul_ps(
                                _mm_div_ps(_mm_and_ps(positive, _mm_sub_ps(_mm_sub_ps(lane_x, floor4(lane_x)), set(0.5))), m),
                                set(6.28318531),
                            );
                            let across = _mm_mul_ps(r, off);
                            let on = _mm_and_ps(star, _mm_cmplt_ps(across, set(4.0 * look[F_SPOKE_THICK])));
                            if _mm_movemask_ps(on) != 0 {
                                let k = _mm_div_ps(across, set(look[F_SPOKE_THICK]));
                                let spoke = _mm_mul_ps(
                                    _mm_mul_ps(set(look[F_SPOKE_I]), exp4(_mm_sub_ps(zero, _mm_mul_ps(k, k)))),
                                    exp4(_mm_sub_ps(zero, _mm_div_ps(r, set(look[F_SPOKE_LEN])))),
                                );
                                rays = _mm_add_ps(rays, _mm_and_ps(on, spoke));
                            }
                        }
                        for k in 0..3 {
                            light[k] = _mm_add_ps(light[k], _mm_mul_ps(set(look[F_RAY_R + k]), rays));
                        }
                    }
                    if look[F_RING_I] > 0.0 {
                        let band = _mm_cmplt_ps(_mm_and_ps(positive, _mm_sub_ps(r, set(look[F_RING_R]))), set(6.0 * look[F_RING_W]));
                        if _mm_movemask_ps(band) != 0 {
                            let spread = [1.04f32, 1.0, 0.96];
                            for k in 0..3 {
                                let e = _mm_div_ps(_mm_sub_ps(r, set(look[F_RING_R] * spread[k])), set(look[F_RING_W]));
                                light[k] =
                                    _mm_add_ps(light[k], _mm_and_ps(band, _mm_mul_ps(set(look[F_RING_I]), exp4(_mm_sub_ps(zero, _mm_mul_ps(e, e))))));
                            }
                        }
                    }
                    if streak_row {
                        let streak = _mm_mul_ps(
                            set(streak_down),
                            exp4(_mm_div_ps(_mm_div_ps(_mm_sub_ps(zero, _mm_and_ps(positive, lane_qx)), dd), set(look[F_STREAK_L]))),
                        );
                        for k in 0..3 {
                            light[k] = _mm_add_ps(light[k], _mm_mul_ps(set(look[F_STREAK_R + k]), streak));
                        }
                    }
                    for g in crossing.iter() {
                        let gx = _mm_sub_ps(lane_px, set(g.x));
                        let gy = py - g.y;
                        let mut on = _mm_cmple_ps(_mm_add_ps(_mm_mul_ps(gx, gx), set(gy * gy)), set(g.reach));
                        if _mm_movemask_ps(on) == 0 {
                            continue;
                        }
                        let ex = _mm_div_ps(gx, set(g.radius));
                        let ey = gy / g.radius;
                        let e2 = _mm_add_ps(_mm_mul_ps(ex, ex), set(ey * ey));
                        on = _mm_and_ps(on, _mm_cmple_ps(e2, set(1.34)));
                        if _mm_movemask_ps(on) == 0 {
                            continue;
                        }
                        let dist = if g.hex {
                            _mm_max_ps(set(ey.abs()), _mm_add_ps(_mm_mul_ps(_mm_and_ps(positive, ex), set(0.8660254)), set(ey.abs() * 0.5)))
                        } else {
                            _mm_sqrt_ps(e2)
                        };
                        let soft = look[F_GHOST_SOFT];
                        let t = _mm_min_ps(_mm_max_ps(_mm_div_ps(_mm_sub_ps(dist, set(1.0 - soft)), set(soft)), zero), one);
                        let disc = _mm_sub_ps(one, _mm_mul_ps(_mm_mul_ps(t, t), _mm_sub_ps(set(3.0), _mm_add_ps(t, t))));
                        on = _mm_and_ps(on, _mm_cmpgt_ps(disc, zero));
                        let k = _mm_mul_ps(_mm_mul_ps(set(g.strength), disc), _mm_add_ps(set(0.6), _mm_mul_ps(set(0.4), _mm_mul_ps(dist, dist))));
                        for c in 0..3 {
                            light[c] = _mm_add_ps(light[c], _mm_and_ps(on, _mm_mul_ps(set(g.colour[c]), k)));
                        }
                    }
                    let lr: [f32; 4] = std::mem::transmute(light[0]);
                    let lg: [f32; 4] = std::mem::transmute(light[1]);
                    let lb: [f32; 4] = std::mem::transmute(light[2]);
                    let mut k = 0;
                    while k < 4 && x + k < width {
                        let at = (x + k) as usize * 4;
                        lay(&mut p[at..at + 4], [lr[k as usize], lg[k as usize], lb[k as usize]]);
                        k += 1;
                    }
                    x += 4;
                }
            }
        }
    });
    0
}
const FLARE_HELPERS: &str = r#"
uint lfHash(uint a, uint b, uint c) {
  uint h = a * 0x9E3779B1u ^ b * 0x85EBCA6Bu ^ c * 0xC2B2AE35u;
  h ^= h >> 16u; h *= 0x7feb352du; h ^= h >> 15u; h *= 0x846ca68bu; h ^= h >> 16u;
  return h;
}
float lfUnit(uint h) { return float(h >> 8u) / 16777216.; }
float lfPick(int type, float a, float b, float c) { return type == 0 ? a : type == 1 ? b : c; }
float lfSmooth(float e0, float e1, float x) { float t = clamp((x - e0) / (e1 - e0), 0., 1.); return t * t * (3. - 2. * t); }
vec4 wavyEffect(vec4 v, vec2 p, vec2 s) {
  int type = clamp(param_type, 0, 2);
"#;
const FLARE_BODY: &str = r#"
  float brightness = clamp(param_brightness / 100., 0., 3.), blend = clamp(param_blend / 100., 0., 1.);
  if (brightness <= 0. || blend >= 1.) return v;
  vec4 b = lnBox(s);
  vec2 c = lnSpot(param_center, b), axis = b.xy + b.zw * .5;
  float D = max(1., sqrt(b.z * b.z + b.w * b.w));
  vec2 q = p - c;
  float r = sqrt(q.x * q.x + q.y * q.y) / D;
  float core = lf_glowI * exp(-r / lf_glowW);
  if (r < 5. * lf_coreW) { float k = r / lf_coreW; core += lf_coreI * exp(-k * k); }
  vec3 light = vec3(lf_coreR, lf_coreG, lf_coreB) * core;
  bool fine = lf_rayI > 0. && r < 8. * lf_rayW && r > 1e-6;
  bool star = lf_spokeI > 0. && r < 8. * lf_spokeLen && r > 1e-6;
  if (fine || star) {
    float turn = atan(q.y, q.x) / 6.28318531;
    float rays = 0.;
    if (fine) {
      float t = (turn + 1.) * lf_rayN, i = floor(t), f = t - i;
      int count = int(lf_rayN), k0 = int(i);
      k0 -= (k0 / count) * count;
      int k1 = k0 + 1 >= count ? 0 : k0 + 1;
      float sm = f * f * (3. - 2. * f);
      float h0 = lfUnit(lfHash(uint(k0), uint(type), 7u)), h1 = lfUnit(lfHash(uint(k1), uint(type), 7u));
      float l0 = lfUnit(lfHash(uint(k0), uint(type), 8u)), l1 = lfUnit(lfHash(uint(k1), uint(type), 8u));
      float amp = pow(mix(h0, h1, sm), lf_rayExp), len = lf_rayW * (.5 + mix(l0, l1, sm));
      rays += lf_rayI * amp * exp(-r / len);
    }
    if (star) {
      float x = (turn - lf_spokeTurn) * lf_spokeN;
      float off = abs(x + .5 - floor(x + .5) - .5) / lf_spokeN * 6.28318531;
      float across = r * off;
      if (across < 4. * lf_spokeThick) { float k = across / lf_spokeThick; rays += lf_spokeI * exp(-k * k) * exp(-r / lf_spokeLen); }
    }
    light += vec3(lf_rayR, lf_rayG, lf_rayB) * rays;
  }
  if (lf_ringI > 0. && abs(r - lf_ringR) < 6. * lf_ringW) {
    vec3 e = (r - lf_ringR * vec3(1.04, 1., .96)) / lf_ringW;
    light += lf_ringI * exp(-e * e);
  }
  if (lf_streakI > 0.) {
    float down = abs(q.y) / D;
    if (down < 12. * lf_streakH)
      light += vec3(lf_streakR, lf_streakG, lf_streakB) * (lf_streakI * exp(-down / lf_streakH) * exp(-abs(q.x) / D / lf_streakL));
  }
  int ghosts = int(lf_ghostN);
  for (int j = 0; j < ghosts; ++j) {
    float h1 = lfUnit(lfHash(uint(j), uint(type), 1u)), h2 = lfUnit(lfHash(uint(j), uint(type), 2u));
    float h3 = lfUnit(lfHash(uint(j), uint(type), 3u)), h4 = lfUnit(lfHash(uint(j), uint(type), 4u));
    float h5 = lfUnit(lfHash(uint(j), uint(type), 5u));
    float at = lf_ghostStart - lf_ghostStep * float(j) + (h1 - .5) * lf_ghostStep * .5;
    vec2 g = axis + (c - axis) * at;
    float radius = (lf_ghostMin + (lf_ghostMax - lf_ghostMin) * h2) * D;
    vec2 e = (p - g) / radius;
    float e2 = e.x * e.x + e.y * e.y;
    if (e2 > 1.34) continue;
    float dist = h5 < lf_ghostHex ? max(abs(e.y), abs(e.x) * .8660254 + abs(e.y) * .5) : sqrt(e2);
    float disc = 1. - lfSmooth(1. - lf_ghostSoft, 1., dist);
    if (disc <= 0.) continue;
    vec3 hue = .5 + .5 * cos(6.28318531 * (h3 + vec3(0., .33, .67)));
    light += mix(vec3(1.), hue, .65) * (lf_ghostI * (.4 + .6 * h4) * disc * (.6 + .4 * dist * dist));
  }
  vec4 tint = clamp(param_color, 0., 1.);
  vec3 l = light * (tint.rgb * (tint.a * brightness));
  vec4 o = vec4(v.rgb * v.a, v.a);
  vec4 d = vec4(o.rgb + max(vec3(0.), min(l, vec3(1.) - o.rgb)), 0.);
  d.a = min(1., max(o.a, max(d.r, max(d.g, d.b))));
  return lnStraight(mix(d, o, blend));
}"#;
/// printf's "%.9g" of a float, as the C library writes it: nine significant
/// digits, trailing zeros dropped, fixed between 1e-4 and 1e9, else with an
/// exponent of at least two digits.
fn nine_digits(x: f32) -> String {
    let x = f64::from(x);
    if x == 0.0 {
        return if x.is_sign_negative() { "-0".into() } else { "0".into() };
    }
    let trim = |s: String| -> String {
        if s.contains('.') {
            s.trim_end_matches('0').trim_end_matches('.').to_string()
        } else {
            s
        }
    };
    let scientific = format!("{x:.8e}");
    let (mantissa, exponent) = scientific.split_once('e').unwrap_or((&scientific, "0"));
    let exponent: i32 = exponent.parse().unwrap_or(0);
    if (-4..9).contains(&exponent) {
        trim(format!("{:.*}", (8 - exponent) as usize, x))
    } else {
        format!("{}e{}{:02}", trim(mantissa.to_string()), if exponent < 0 { '-' } else { '+' }, exponent.abs())
    }
}
/// The shader: its helpers, each look's numbers picked by Flare Type, then
/// the flare itself -- made as the C++ made it, once.
fn flare_shader() -> *const c_char {
    static SHADER: OnceLock<CString> = OnceLock::new();
    SHADER
        .get_or_init(|| {
            let literal = |x: f32| {
                let mut t = nine_digits(x);
                if !t.contains(['.', 'e', 'E']) {
                    t.push('.');
                }
                t
            };
            let mut text = String::from(lens_glsl!()) + FLARE_HELPERS;
            for (f, name) in FLARE_FIELD_NAMES.iter().enumerate() {
                text += &format!(
                    "  float lf_{} = lfPick(type, {}, {}, {});\n",
                    name,
                    literal(FLARE_LOOKS[0][f]),
                    literal(FLARE_LOOKS[1][f]),
                    literal(FLARE_LOOKS[2][f])
                );
            }
            text += FLARE_BODY;
            CString::new(text).unwrap_or_default()
        })
        .as_ptr()
}
static FLARE_PARAMETERS: Shared<[Parameter; 5]> = Shared([
    spot(c"center", c"Flare Center", 30.0, 30.0),
    number(c"brightness", c"Brightness", 0.0, 300.0, 100.0, 1.0, Some(c" %"), None),
    choice(c"type", c"Flare Type", c"50-300mm Zoom\n35mm Prime\n105mm Prime", 3, 0),
    color(c"color", c"Colour", 1.0, 1.0, 1.0, 1.0),
    number(c"blend", c"Blend With Original", 0.0, 100.0, 0.0, 1.0, Some(c" %"), None),
]);
static FLARE_HELP: Shared<[*const c_char; 5]> = Shared([
    c"Where the light is, in percent of the layer; the ghosts fall on the far side of the middle".as_ptr(),
    c"How bright the flare is".as_ptr(),
    c"Which lens the light passes through: each gives the flare its own look".as_ptr(),
    c"A tint over the whole flare".as_ptr(),
    c"How much of the layer as it was shows through the flare".as_ptr(),
]);

// ---- Long Shadow -----------------------------------------------------------------------
const LS_ANGLE: usize = 0;
const LS_LENGTH: usize = 1;
const LS_COLOUR: usize = 2;
const LS_OPACITY: usize = LS_COLOUR + 4;
const LS_FADE: usize = LS_OPACITY + 1;
const LS_ONLY: usize = LS_FADE + 1;
fn shadow_inert_of(v: &[f32]) -> bool {
    clamp(divided(v, LS_OPACITY, 60.0, 100.0), 0.0, 1.0) <= 0.0 && value(v, LS_ONLY, 0.0) < 0.5
}
unsafe extern "C" fn shadow_inert(v: *const f32, n: i32) -> i32 {
    i32::from(shadow_inert_of(values(v, n)))
}
unsafe extern "C" fn shadow_reach(v: *const f32, n: i32, _scale: f64) -> f64 {
    let length = clamp(f64::from(value(values(v, n), LS_LENGTH, 300.0)), 0.0, 4000.0);
    if length > 0.0 {
        (length / 16.0).ceil() * 16.0
    } else {
        0.0
    }
}
unsafe extern "C" fn shadow_process(
    pixels: *mut c_void,
    width: i32,
    height: i32,
    stride: i32,
    v: *const f32,
    n: i32,
    context: *const Context,
) -> i32 {
    let Some((v, context)) = begin(v, n, context) else { return 1 };
    if width <= 0 || height <= 0 || shadow_inert_of(v) {
        return 0;
    }
    let length = clamp(f64::from(value(v, LS_LENGTH, 300.0)), 0.0, 4000.0) * scale_of(&context);
    // 0 up, 90 to the right, as a compass (and After Effects' shadows) reads it.
    let angle = f64::from(value(v, LS_ANGLE, 135.0)) * PI / 180.0;
    let (ux, uy) = (angle.sin(), -angle.cos());
    let fade = clamp(divided(v, LS_FADE, 0.0, 100.0), 0.0, 1.0);
    let opacity = clamp(divided(v, LS_OPACITY, 60.0, 100.0), 0.0, 1.0);
    let only = value(v, LS_ONLY, 0.0) > 0.5;
    let fallback = [0.05f32, 0.05, 0.08, 1.0];
    let mut colour = [0.0f32; 4];
    for k in 0..4 {
        colour[k] = clamp(value(v, LS_COLOUR + k, fallback[k]), 0.0, 1.0);
    }
    let shade = [
        colour[0] * colour[3] * opacity,
        colour[1] * colour[3] * opacity,
        colour[2] * colour[3] * opacity,
        colour[3] * opacity,
    ];
    // The coverage, turned when the shadow runs closer to up and down, so
    // that its lines always run along rows: column i, row j here.
    let across = ux.abs() >= uy.abs();
    let (lw, lh) = if across { (width, height) } else { (height, width) };
    let (major, minor) = if across { (ux, uy) } else { (uy, ux) };
    let (uw, uh) = (lw as usize, lh as usize);
    let mut kept_alpha = Scratch::new(uw * uh);
    let alpha_to = Shared32(kept_alpha.as_mut_ptr());
    let rows = Pixels::new(pixels, stride);
    each_row(rows, width, height, &context, #[inline(always)] |y, p| {
        for (x, q) in p.chunks_exact(4).enumerate() {
            let at = if across { y as usize * uw + x } else { x * uw + y as usize };
            // SAFETY: each (x, y) is written once, by the worker that has row y.
            unsafe { *alpha_to.at(at) = q[3] };
        }
    });
    let alpha = kept_alpha.as_slice();
    // Line k, column i, is the coverage at row k - shift + (i - mid) * rise,
    // between two rows: sheared from the pixel the layer's middle lies in, so
    // that it is read between the same ones however much of it the raster holds.
    let mut rise = minor / major;
    if rise.abs() < 1e-9 {
        rise = 0.0;
    }
    let area = box_of(&context, width, height);
    let mid = trunc_f64_i32((if across { area.x + area.w / 2.0 } else { area.y + area.h / 2.0 }).floor());
    // How far it drops and how far it rises, at the ends of a line.
    let ends = (f64::from(-mid) * rise, f64::from(lw - 1 - mid) * rise);
    let (most, least) = (trunc_f64_i32(max(ends.0, ends.1).ceil()), trunc_f64_i32(max(-ends.0, -ends.1).ceil()));
    let shift = most + 1;
    let lines = lh + most + least + 2;
    let (mut drop, mut back) = (vec![0i32; uw], vec![0i32; uw]);
    let (mut drop_part, mut back_part) = (vec![0.0f32; uw], vec![0.0f32; uw]);
    for i in 0..lw {
        let (d, b) = (f64::from(i - mid) * rise, f64::from(mid - i) * rise);
        let (fd, fb) = (d.floor(), b.floor());
        drop[i as usize] = trunc_f64_i32(fd);
        drop_part[i as usize] = (d - fd) as f32;
        back[i as usize] = trunc_f64_i32(fb);
        back_part[i as usize] = (b - fb) as f32;
    }
    // A column along a line is 1 / |major| of distance along the shadow.
    let per_step = 1.0 / major.abs();
    let window = trunc_f64_i32((length / per_step + 0.5).floor());
    let decay = if length > 0.0 { (f64::from(fade) / length * per_step) as f32 } else { 0.0 };
    let forward = major > 0.0; // the shadow falls toward higher columns
    // Where line k lies over the picture -- its row k - shift + drop[i] from -1
    // to h - 1 -- with two columns to spare.
    let span = |k: i32| -> (i32, i32) {
        let (low, high) = (f64::from(shift - k - 1), f64::from(lh - 1 + shift - k));
        let (mut from, mut to) = (0.0, f64::from(lw - 1));
        if rise > 0.0 {
            from = f64::from(mid) + low / rise;
            to = f64::from(mid) + (high + 1.0) / rise;
        } else if rise < 0.0 {
            from = f64::from(mid) + (high + 1.0) / rise;
            to = f64::from(mid) + low / rise;
        } else if low > 0.0 || high < 0.0 {
            return (1, 0);
        }
        (
            max(0, trunc_f64_i32(clamp(from, -4.0, f64::from(lw) + 4.0).floor()) - 2),
            min(lw - 1, trunc_f64_i32(clamp(to, -4.0, f64::from(lw) + 4.0).ceil()) + 2),
        )
    };
    let mut kept_cast = Scratch::new(lines as usize * uw);
    let cast_to = Shared32(kept_cast.as_mut_ptr());
    let (drop, drop_part) = (&drop, &drop_part);
    for_rows(&context, lines, #[inline(always)] |begin, end| {
        let (mut line, mut keep, mut at) = (vec![0.0f32; uw], vec![0.0f32; uw], vec![0i32; uw]);
        for k in begin..end {
            // SAFETY: line k of the cast, this worker's alone.
            let out = unsafe { std::slice::from_raw_parts_mut(cast_to.at(k as usize * uw), uw) };
            let (first, last) = span(k);
            if first > last {
                out.fill(0.0);
                continue;
            }
            out[..first as usize].fill(0.0);
            out[last as usize + 1..].fill(0.0);
            // SAFETY: first to last lie inside the line (span holds them to it),
            // a row read is checked to be one, and the queue holds at most one
            // entry a step, its newest never passed by (the window is never
            // below nought), so head stays below tail.
            unsafe {
                let (line, keep, at) = (line.as_mut_ptr(), keep.as_mut_ptr(), at.as_mut_ptr());
                for i in first as usize..=last as usize {
                    let y0 = k - shift + *drop.get_unchecked(i);
                    let a0 = if y0 >= 0 && y0 < lh { *alpha.get_unchecked(y0 as usize * uw + i) } else { 0.0 };
                    let a1 = if y0 + 1 >= 0 && y0 + 1 < lh { *alpha.get_unchecked((y0 + 1) as usize * uw + i) } else { 0.0 };
                    *line.add(i) = a0 + (a1 - a0) * *drop_part.get_unchecked(i);
                }
                let (mut head, mut tail) = (0usize, 0usize);
                let (s0, s1) = if forward { (first, last) } else { (lw - 1 - last, lw - 1 - first) };
                for s in s0..=s1 {
                    let i = (if forward { s } else { lw - 1 - s }) as usize;
                    let rising = *line.add(i) + decay * s as f32;
                    while tail > head && *keep.add(tail - 1) <= rising {
                        tail -= 1;
                    }
                    *keep.add(tail) = rising;
                    *at.add(tail) = s;
                    tail += 1;
                    while *at.add(head) < s.wrapping_sub(window) {
                        head += 1;
                    }
                    *out.get_unchecked_mut(i) = *keep.add(head) - decay * s as f32;
                }
            }
        }
    });
    // Back from the lines to the picture, and the shadow laid under the layer.
    let cast = kept_cast.as_slice();
    let (back, back_part) = (&back, &back_part);
    each_row(rows, width, height, &context, #[inline(always)] |y, p| {
        // SAFETY: the shear back lands on lines k0 and k0 + 1 that the shear
        // made (k0 from 1 to lines - 2: shift holds back's lowest, lines its
        // highest), i a column of them; SSE is part of x86-64. The four
        // channels at once, each worked out as the C++ did it.
        unsafe {
            let shades = _mm_loadu_ps(shade.as_ptr());
            for (x, d) in (0..width).zip(p.chunks_exact_mut(4)) {
                let (i, j) = if across { (x, y) } else { (y, x) };
                let i = i as usize;
                let k0 = (j + shift + *back.get_unchecked(i)) as usize;
                let (m0, m1) = (*cast.get_unchecked(k0 * uw + i), *cast.get_unchecked((k0 + 1) * uw + i));
                let m = clamp(m0 + (m1 - m0) * *back_part.get_unchecked(i), 0.0, 1.0);
                if only {
                    _mm_storeu_ps(d.as_mut_ptr(), _mm_mul_ps(shades, _mm_set1_ps(m)));
                } else {
                    let under = (1.0 - d[3]) * m;
                    _mm_storeu_ps(d.as_mut_ptr(), _mm_add_ps(_mm_loadu_ps(d.as_ptr()), _mm_mul_ps(shades, _mm_set1_ps(under))));
                }
            }
        }
    });
    0
}
static SHADOW_PARAMETERS: Shared<[Parameter; 6]> = Shared([
    number(c"angle", c"Angle", -3600.0, 3600.0, 135.0, 1.0, Some(c"\u{b0}"), None),
    number(c"length", c"Length", 0.0, 4000.0, 300.0, 1.0, Some(c" px"), None),
    color(c"color", c"Colour", 0.05, 0.05, 0.08, 1.0),
    number(c"opacity", c"Opacity", 0.0, 100.0, 60.0, 1.0, Some(c" %"), None),
    number(c"fade", c"Fade", 0.0, 100.0, 0.0, 1.0, Some(c" %"), None),
    toggle(c"shadowOnly", c"Shadow Only", false, None),
]);
static SHADOW_HELP: Shared<[*const c_char; 6]> = Shared([
    c"Which way the shadow falls: 0 up, 90 to the right, 135 down and to the right".as_ptr(),
    c"How far the shadow reaches, in layer pixels".as_ptr(),
    c"The shadow's colour".as_ptr(),
    c"How dark the shadow is".as_ptr(),
    c"How much the shadow thins toward its far end (100% fades it out completely)".as_ptr(),
    c"Show the shadow without the layer that casts it".as_ptr(),
]);

// ---- Strobe ------------------------------------------------------------------------------
const ST_COLOUR: usize = 0;
const ST_BLEND: usize = ST_COLOUR + 4;
const ST_DURATION: usize = ST_BLEND + 1;
const ST_PERIOD: usize = ST_DURATION + 1;
const ST_CHANCE: usize = ST_PERIOD + 1;
const ST_TYPE: usize = ST_CHANCE + 1;
fn strobe_inert_of(v: &[f32]) -> bool {
    clamp(divided(v, ST_BLEND, 0.0, 100.0), 0.0, 1.0) >= 1.0 || clamp(value(v, ST_DURATION, 0.1), 0.0, 10.0) <= 0.0
}
unsafe extern "C" fn strobe_inert(v: *const f32, n: i32) -> i32 {
    i32::from(strobe_inert_of(values(v, n)))
}
unsafe extern "C" fn strobe_varies(v: *const f32, n: i32) -> i32 {
    i32::from(!strobe_inert_of(values(v, n)))
}
/// Whether the layer is lit at time t. Whole numbers of periods are counted a
/// hair past where they fall, so the card's single precision and the
/// processor's agree on which side of a beat a frame is.
fn strobe_on(v: &[f32], t: f32) -> bool {
    let duration = clamp(value(v, ST_DURATION, 0.1), 0.0, 10.0);
    if duration <= 0.0 {
        return false;
    }
    let period = clamp(value(v, ST_PERIOD, 0.5), 0.01, 20.0);
    let x = t / period;
    if t - (x + max(1e-4f32, x.abs() * 4e-7)).floor() * period < duration {
        return true;
    }
    let chance = clamp(value(v, ST_CHANCE, 0.0) / 100.0, 0.0, 1.0);
    if chance <= 0.0 {
        return false;
    }
    let y = t / duration;
    let slot = trunc_i32((y + max(1e-4f32, y.abs() * 4e-7)).floor());
    (wavy_hash(slot as u32 ^ 0x2545F491) >> 8) as f32 / 16777216.0 < chance
}
unsafe extern "C" fn strobe_process(
    pixels: *mut c_void,
    width: i32,
    height: i32,
    stride: i32,
    v: *const f32,
    n: i32,
    context: *const Context,
) -> i32 {
    let Some((v, context)) = begin(v, n, context) else { return 1 };
    if width <= 0 || height <= 0 || strobe_inert_of(v) || !strobe_on(v, context.seconds as f32) {
        return 0;
    }
    let strength = 1.0 - clamp(value(v, ST_BLEND, 0.0) / 100.0, 0.0, 1.0);
    let vanish = clamp(whole(v, ST_TYPE, 0), 0, 1) == 1;
    let mut colour = [0.0f32; 4];
    for (k, c) in colour.iter_mut().enumerate() {
        *c = clamp(value(v, ST_COLOUR + k, 1.0), 0.0, 1.0);
    }
    let k = strength * colour[3];
    each_row(Pixels::new(pixels, stride), width, height, &context, #[inline(always)] |_, p| {
        for d in p.chunks_exact_mut(4) {
            if vanish {
                d[3] *= 1.0 - strength;
            } else {
                for c in 0..3 {
                    d[c] = mixf(d[c], colour[c], k);
                }
            }
        }
    });
    0
}
const STROBE_SHADER: &str = concat!(
    r#"
vec4 wavyEffect(vec4 v, vec2 p, vec2 s) {
  float blend = clamp(param_blend / 100., 0., 1.), duration = clamp(param_duration, 0., 10.);
  if (blend >= 1. || duration <= 0.) return v;
  float period = clamp(param_period, .01, 20.), t = wavySeconds;
  float x = t / period;
  bool on = t - floor(x + max(1e-4, abs(x) * 4e-7)) * period < duration;
  float chance = clamp(param_chance / 100., 0., 1.);
  if (!on && chance > 0.) {
    float y = t / duration;
    int slot = int(floor(y + max(1e-4, abs(y) * 4e-7)));
    on = float(wavyHash(uint(slot) ^ 0x2545F491u) >> 8u) / 16777216. < chance;
  }
  if (!on) return v;
  float strength = 1. - blend;
  if (clamp(param_type, 0, 1) == 1) return vec4(v.rgb, v.a * (1. - strength));
  vec4 c = clamp(param_color, 0., 1.);
  return vec4(mix(v.rgb, c.rgb, strength * c.a), v.a);
}"#,
    "\0"
);
static STROBE_PARAMETERS: Shared<[Parameter; 6]> = Shared([
    color(c"color", c"Colour", 1.0, 1.0, 1.0, 1.0),
    number(c"blend", c"Blend With Original", 0.0, 100.0, 0.0, 1.0, Some(c" %"), None),
    number(c"duration", c"Duration", 0.0, 10.0, 0.1, 0.01, Some(c" s"), None),
    number(c"period", c"Period", 0.01, 20.0, 0.5, 0.01, Some(c" s"), None),
    number(c"chance", c"Random Chance", 0.0, 100.0, 0.0, 1.0, Some(c" %"), None),
    choice(c"type", c"Strobe Type", c"Colour Only\nMake Transparent", 2, 0),
]);
static STROBE_HELP: Shared<[*const c_char; 6]> = Shared([
    c"The colour of a flash".as_ptr(),
    c"How much of the layer shows through a flash".as_ptr(),
    c"How long each flash lasts, in seconds".as_ptr(),
    c"Seconds from one flash to the next: 60 / BPM lands on the beat".as_ptr(),
    c"The chance of an extra flash in every flash-long moment between the beats".as_ptr(),
    c"Flash the colour, or make the layer vanish for the flash".as_ptr(),
]);
unsafe extern "C" fn strobe_control_state(v: *const f32, n: i32, parameter: i32) -> u32 {
    if parameter == 0 && whole(values(v, n), ST_TYPE, 0) == 1 {
        WFX_CONTROL_DIMMED
    } else {
        0
    }
}

static DUST_PARAMETERS: Shared<[Parameter; 4]> = Shared([
    number(c"radius", c"Radius", 1.0, 10.0, 2.0, 1.0, Some(c" px"), None),
    number(c"threshold", c"Threshold", 0.0, 255.0, 24.0, 1.0, None, None),
    choice(c"specks", c"Specks", c"Light and Dark\nLight Only\nDark Only", 3, 0),
    toggle(c"show", c"Show Specks", false, None),
]);
static DUST_HELP: Shared<[*const c_char; 4]> = Shared([
    c"How wide a speck can be and still be taken out, in layer pixels".as_ptr(),
    c"How far a pixel must stand out from those round it to count as a speck, in levels of 255: lower takes more out".as_ptr(),
    c"Which specks go: light ones (dust on film), dark ones (dirt), or both".as_ptr(),
    c"Tints magenta what is taken out, to set Radius and Threshold by".as_ptr(),
]);

// ---- Silk Blur --------------------------------------------------------------------------
// Smooths the picture and keeps its edges: each channel is its own guide (a
// guided filter). Past four pixels of Radius the patches are measured on a
// smaller copy of the picture and the evening-out found there is laid back over
// every pixel of the picture itself. A whole pixel at a time, and every sum in
// the same order whichever band a row falls in.
const SILK_THRESHOLD: usize = 1;
const SILK_AMOUNT: usize = 2;
const SILK_WORK_RADIUS: i32 = 4;
unsafe extern "C" fn silk_inert(v: *const f32, n: i32) -> i32 {
    i32::from(divided(values(v, n), SILK_AMOUNT, 100.0, 100.0) <= 0.0)
}
/// A pixel evened out: a * value + b in each channel, mixed by `amount` with
/// what it was, and kept a whole premultiplied colour.
#[inline(always)]
unsafe fn silk_apply(p: *mut f32, a: __m128, b: __m128, amount: __m128) {
    let was = _mm_loadu_ps(p);
    let q = _mm_add_ps(was, _mm_mul_ps(_mm_sub_ps(_mm_add_ps(_mm_mul_ps(a, was), b), was), amount));
    let alpha = _mm_min_ps(_mm_max_ps(_mm_shuffle_ps::<0xFF>(q, q), _mm_set1_ps(0.0)), _mm_set1_ps(1.0));
    _mm_storeu_ps(p, _mm_min_ps(_mm_max_ps(q, _mm_set1_ps(0.0)), alpha));
}
/// Along a row: column(x) sums column x down the rows into `first` and
/// `second`; f(x, s1, s2, inverse) gets each patch's sums.
#[inline(always)]
unsafe fn silk_sweep<C, F>(width: i32, r: i32, first: *const f32, second: *const f32, inverse: &[f32], column: C, mut f: F)
where
    C: Fn(i32) -> (__m128, __m128),
    F: FnMut(i32, __m128, __m128, __m128),
{
    let (mut s1, mut s2) = (_mm_set1_ps(0.0), _mm_set1_ps(0.0));
    for x in 0..min(r, width) {
        let (c1, c2) = column(x);
        s1 = _mm_add_ps(s1, c1);
        s2 = _mm_add_ps(s2, c2);
    }
    for x in 0..width {
        if x + r < width {
            let (c1, c2) = column(x + r);
            s1 = _mm_add_ps(s1, c1);
            s2 = _mm_add_ps(s2, c2);
        }
        if x > r {
            s1 = _mm_sub_ps(s1, _mm_loadu_ps(first.add((x - r - 1) as usize * 4)));
            s2 = _mm_sub_ps(s2, _mm_loadu_ps(second.add((x - r - 1) as usize * 4)));
        }
        f(x, s1, s2, _mm_set1_ps(inverse[(min(width - 1, x + r) - max(0, x - r) + 1) as usize]));
    }
}
/// The guided filter over a picture `width` x `height`, a patch `r` round each
/// pixel, for its rows [begin, end). value(j) is row j's pixels; square(j) the
/// means of their squares, or null for the squares of value(j)'s. emit(y, x,
/// a, b) is handed, for each pixel of those rows, the means round it of the a
/// and b that make it a * value + b.
#[inline(always)]
unsafe fn silk_rows<V, S, E>(width: i32, height: i32, r: i32, eps: f32, begin: i32, end: i32, value: V, square: S, mut emit: E)
where
    V: Fn(i32) -> *const f32,
    S: Fn(i32) -> *const f32,
    E: FnMut(i32, i32, __m128, __m128),
{
    let keep = 2 * r + 1;
    let across = width as usize * 4;
    // The a's and b's of the last `keep` rows, and the columns' sums of the row
    // being crossed.
    let mut spare = vec![0f32; keep as usize * across * 2 + across * 2];
    let kept = spare.as_mut_ptr();
    let first = kept.add(keep as usize * across * 2);
    let second = first.add(across);
    // 1 / the pixels in a patch, by how many columns it has.
    let inverses = |rows: i32| {
        let mut inverse = [0.0f32; (2 * SILK_WORK_RADIUS + 2) as usize];
        for n in 1..=keep {
            inverse[n as usize] = (1.0 / (f64::from(n) * f64::from(rows))) as f32;
        }
        inverse
    };
    let epsilon = _mm_set1_ps(eps);
    let zero = _mm_set1_ps(0.0);
    const ROWS: usize = (2 * SILK_WORK_RADIUS + 1) as usize;
    let mut done = max(0, begin - r) - 1;
    for y in begin..end {
        let lo = max(0, y - r);
        let hi = min(height - 1, y + r);
        while done < hi {
            done += 1;
            // Row j's a and b, from the values round it.
            let j = done;
            let (lo, hi) = (max(0, j - r), min(height - 1, j + r));
            let rows = (hi - lo + 1) as usize;
            let mut top = [std::ptr::null::<f32>(); ROWS];
            let mut top_squares = [std::ptr::null::<f32>(); ROWS];
            for k in 0..rows {
                top[k] = value(lo + k as i32);
                top_squares[k] = square(lo + k as i32);
            }
            let inverse = inverses(rows as i32);
            let a = kept.add((j % keep) as usize * across * 2);
            let b = a.add(across);
            let ab = |x: i32, sum: __m128, squares: __m128, inv: __m128| {
                let mean = _mm_mul_ps(sum, inv);
                let spread = _mm_max_ps(_mm_sub_ps(_mm_mul_ps(squares, inv), _mm_mul_ps(mean, mean)), zero);
                let gain = _mm_div_ps(spread, _mm_add_ps(spread, epsilon));
                _mm_storeu_ps(a.add(x as usize * 4), gain);
                _mm_storeu_ps(b.add(x as usize * 4), _mm_sub_ps(mean, _mm_mul_ps(gain, mean)));
            };
            if !top_squares[0].is_null() {
                let given = |x: i32| {
                    let at = x as usize * 4;
                    let mut c1 = _mm_loadu_ps(top[0].add(at));
                    let mut c2 = _mm_loadu_ps(top_squares[0].add(at));
                    for k in 1..rows {
                        c1 = _mm_add_ps(c1, _mm_loadu_ps(top[k].add(at)));
                        c2 = _mm_add_ps(c2, _mm_loadu_ps(top_squares[k].add(at)));
                    }
                    _mm_storeu_ps(first.add(at), c1);
                    _mm_storeu_ps(second.add(at), c2);
                    (c1, c2)
                };
                silk_sweep(width, r, first, second, &inverse, given, ab);
            } else {
                let squaring = |x: i32| {
                    let at = x as usize * 4;
                    let mut p = _mm_loadu_ps(top[0].add(at));
                    let mut c1 = p;
                    let mut c2 = _mm_mul_ps(p, p);
                    for k in 1..rows {
                        p = _mm_loadu_ps(top[k].add(at));
                        c1 = _mm_add_ps(c1, p);
                        c2 = _mm_add_ps(c2, _mm_mul_ps(p, p));
                    }
                    _mm_storeu_ps(first.add(at), c1);
                    _mm_storeu_ps(second.add(at), c2);
                    (c1, c2)
                };
                silk_sweep(width, r, first, second, &inverse, squaring, ab);
            }
        }
        let rows = (hi - lo + 1) as usize;
        let mut top = [std::ptr::null::<f32>(); ROWS];
        for k in 0..rows {
            top[k] = kept.add(((lo + k as i32) % keep) as usize * across * 2);
        }
        let inverse = inverses(rows as i32);
        let given = |x: i32| {
            let at = x as usize * 4;
            let mut c1 = _mm_loadu_ps(top[0].add(at));
            let mut c2 = _mm_loadu_ps(top[0].add(across + at));
            for k in 1..rows {
                c1 = _mm_add_ps(c1, _mm_loadu_ps(top[k].add(at)));
                c2 = _mm_add_ps(c2, _mm_loadu_ps(top[k].add(across + at)));
            }
            _mm_storeu_ps(first.add(at), c1);
            _mm_storeu_ps(second.add(at), c2);
            (c1, c2)
        };
        silk_sweep(width, r, first, second, &inverse, given, #[inline(always)] |x, a, b, inv| emit(y, x, _mm_mul_ps(a, inv), _mm_mul_ps(b, inv)));
    }
}
/// The guided filter over the whole picture, Radius in raster pixels:
/// apply(own, y, x, a, b) is handed every pixel's a and b once, a row of them from
/// left to right, with what its worker made itself to work with (`own`). Up to four
/// pixels of Radius the patches are read from `given` (the picture as it came in);
/// past that they are measured on a smaller copy.
#[allow(clippy::too_many_arguments)]
fn silk_even_out<S, A>(rows: Pixels, width: i32, height: i32, context: &Context, radius: f64, eps: f32, given: Option<&[f32]>, own: impl Fn() -> S + Sync, apply: A)
where
    A: Fn(&mut S, i32, i32, __m128, __m128) + Sync,
{
    // Measured on a copy `step` times smaller where Radius is large.
    let step = max(1, trunc_f64_i32((radius / f64::from(SILK_WORK_RADIUS)).ceil()));
    let r = clamp(lround_f64(radius / f64::from(step)), 1, SILK_WORK_RADIUS);
    if step == 1 {
        let kept;
        let source = match given {
            Some(given) => given,
            None => {
                kept = copy_of(rows, width, height, context);
                kept.as_slice()
            }
        };
        let w = width as usize;
        for_rows(context, height, #[inline(always)] |begin, end| {
            let mut own = own();
            // SAFETY: rows of the copy, only read; apply writes this band's own.
            unsafe {
                silk_rows(
                    width,
                    height,
                    r,
                    eps,
                    begin,
                    end,
                    #[inline(always)] |j| source.as_ptr().add(j as usize * w * 4),
                    |_| std::ptr::null(),
                    #[inline(always)] |y, x, a, b| apply(&mut own, y, x, a, b),
                );
            }
        });
        return;
    }
    // The smaller copy: each of its pixels the means of a square `step`
    // across, and of their squares. Then the a's and b's found over it, each
    // row of them the a's then the b's.
    let (sw, sh) = ((width + step - 1) / step, (height + step - 1) / step);
    let small_across = sw as usize * 4;
    let small_size = small_across * sh as usize;
    let mut buffer = Scratch::new(small_size * 4);
    let small = Shared32(buffer.as_mut_ptr());
    let line = width as usize * 4;
    for_rows(context, sh, #[inline(always)] |begin, end| {
        for j in begin..end {
            let y0 = j * step;
            let y1 = min(height, y0 + step);
            for i in 0..sw {
                let x0 = i * step;
                let x1 = min(width, x0 + step);
                // SAFETY: SSE is part of x86-64; the rows are the layer's, the
                // copy's row j this worker's alone.
                unsafe {
                    let (mut sum, mut squares) = (_mm_set1_ps(0.0), _mm_set1_ps(0.0));
                    for y in y0..y1 {
                        let s = rows.row_ptr(y);
                        let (mut along, mut along_squares) = (_mm_set1_ps(0.0), _mm_set1_ps(0.0));
                        for x in x0..x1 {
                            let p = _mm_loadu_ps(s.add(x as usize * 4));
                            along = _mm_add_ps(along, p);
                            along_squares = _mm_add_ps(along_squares, _mm_mul_ps(p, p));
                        }
                        sum = _mm_add_ps(sum, along);
                        squares = _mm_add_ps(squares, along_squares);
                    }
                    let inv = _mm_set1_ps((1.0 / (f64::from(x1 - x0) * f64::from(y1 - y0))) as f32);
                    let at = j as usize * small_across + i as usize * 4;
                    _mm_storeu_ps(small.at(at), _mm_mul_ps(sum, inv));
                    _mm_storeu_ps(small.at(small_size + at), _mm_mul_ps(squares, inv));
                }
            }
        }
    });
    let _ = line;
    for_rows(context, sh, #[inline(always)] |begin, end| {
        // SAFETY: the copy is only read; this band's rows of the means are its own.
        unsafe {
            silk_rows(
                sw,
                sh,
                r,
                eps,
                begin,
                end,
                #[inline(always)] |j| small.at(j as usize * small_across) as *const f32,
                |j| small.at(small_size + j as usize * small_across) as *const f32,
                |y, x, a, b| {
                    let m = small.at(small_size * 2 + y as usize * small_across * 2 + x as usize * 4);
                    _mm_storeu_ps(m, a);
                    _mm_storeu_ps(m.add(small_across), b);
                },
            );
        }
    });
    // Laid over every pixel of the picture: a and b from the copy's pixels
    // round it, weighed by how near their middles are -- the two rows above and
    // below first, then the two columns either side.
    let mut left_of = vec![0i32; width as usize];
    let mut toward_right = vec![0f32; width as usize];
    for x in 0..width {
        let fx = clamp((f64::from(x) + 0.5) / f64::from(step) - 0.5, 0.0, f64::from(sw - 1));
        left_of[x as usize] = min(sw - 1, trunc_f64_i32(fx));
        toward_right[x as usize] = (fx - f64::from(left_of[x as usize])) as f32;
    }
    let (left_of, toward_right) = (&left_of, &toward_right);
    for_rows(context, height, #[inline(always)] |begin, end| {
        let mut mixed = vec![0f32; small_across * 2];
        let mut own = own();
        for y in begin..end {
            let fy = clamp((f64::from(y) + 0.5) / f64::from(step) - 0.5, 0.0, f64::from(sh - 1));
            let j0 = min(sh - 1, trunc_f64_i32(fy));
            let j1 = min(sh - 1, j0 + 1);
            // SAFETY: SSE is part of x86-64; rows j0 and j1 of the means, all
            // written before.
            unsafe {
                let ty = _mm_set1_ps((fy - f64::from(j0)) as f32);
                let above = small.at(small_size * 2 + j0 as usize * small_across * 2) as *const f32;
                let below = small.at(small_size * 2 + j1 as usize * small_across * 2) as *const f32;
                for i in (0..small_across * 2).step_by(4) {
                    let high = _mm_loadu_ps(above.add(i));
                    let low = _mm_loadu_ps(below.add(i));
                    _mm_storeu_ps(mixed.as_mut_ptr().add(i), _mm_add_ps(high, _mm_mul_ps(_mm_sub_ps(low, high), ty)));
                }
                for x in 0..width {
                    let i0 = left_of[x as usize] as usize * 4;
                    let i1 = min(sw - 1, left_of[x as usize] + 1) as usize * 4;
                    let tx = _mm_set1_ps(toward_right[x as usize]);
                    let m = mixed.as_ptr();
                    let a0 = _mm_loadu_ps(m.add(i0));
                    let b0 = _mm_loadu_ps(m.add(small_across + i0));
                    let a = _mm_add_ps(a0, _mm_mul_ps(_mm_sub_ps(_mm_loadu_ps(m.add(i1)), a0), tx));
                    let b = _mm_add_ps(b0, _mm_mul_ps(_mm_sub_ps(_mm_loadu_ps(m.add(small_across + i1)), b0), tx));
                    apply(&mut own, y, x, a, b);
                }
            }
        }
    });
}
unsafe extern "C" fn silk_process(
    pixels: *mut c_void,
    width: i32,
    height: i32,
    stride: i32,
    v: *const f32,
    n: i32,
    context: *const Context,
) -> i32 {
    let Some((v, context)) = begin(v, n, context) else { return 1 };
    if width <= 0 || height <= 0 {
        return 0;
    }
    let mix = clamp(divided(v, SILK_AMOUNT, 100.0, 100.0), 0.0, 1.0);
    if mix <= 0.0 {
        return 0;
    }
    let radius = clamp(f64::from(value(v, 0, 6.0)), 0.5, 500.0) * scale_of(&context);
    let threshold = clamp(divided(v, SILK_THRESHOLD, 10.0, 100.0), 0.001, 1.0);
    let rows = Pixels::new(pixels, stride);
    silk_even_out(rows, width, height, &context, radius, threshold * threshold, None, || (), #[inline(always)] |_, y, x, a, b| {
        // SAFETY: pixel (x, y) of the layer, handed to one worker once.
        unsafe { silk_apply(rows.row_ptr(y).add(x as usize * 4), a, b, _mm_set1_ps(mix)) };
    });
    0
}

// ---- Skin Smooth ------------------------------------------------------------------------
// Retouching for faces: Silk Blur's evening-out does the smoothing, only where
// the colour is near the Skin Colour, the finest grain laid back over it and
// the smoothed skin lifted a little. The layer's alpha stays as it was.
const SK_DETAIL: usize = 1;
const SK_AMOUNT: usize = 2;
const SK_TEXTURE: usize = 3;
const SK_BRIGHTEN: usize = 4;
const SK_ONLY: usize = 5;
const SK_COLOUR: usize = 6;
const SK_RANGE: usize = SK_COLOUR + 4;
const SK_MASK: usize = SK_RANGE + 1;
unsafe extern "C" fn skin_inert(v: *const f32, n: i32) -> i32 {
    let v = values(v, n);
    if value(v, SK_MASK, 0.0) > 0.5 {
        return 0;
    }
    i32::from(divided(v, SK_AMOUNT, 80.0, 100.0) <= 0.0 && divided(v, SK_BRIGHTEN, 0.0, 100.0) <= 0.0)
}
unsafe extern "C" fn skin_controls(v: *const f32, n: i32, parameter: i32) -> u32 {
    let only = value(values(v, n), SK_ONLY, 1.0) > 0.5;
    match parameter {
        7..=9 if !only => WFX_CONTROL_DIMMED,
        _ => 0,
    }
}
/// A colour's tint (straight RGB): its blue and red differences over its
/// lightness.
#[inline(always)]
fn skin_tint(r: f32, g: f32, b: f32) -> (f32, f32) {
    let k = 1.0 / (0.299 * r + 0.587 * g + 0.114 * b + 0.05);
    ((-0.168736 * r - 0.331264 * g + 0.5 * b) * k, (0.5 * r - 0.418688 * g - 0.081312 * b) * k)
}
#[derive(Clone, Copy)]
struct SkinKey {
    cb: f32,
    cr: f32,
    reach: f32,
}
/// How far each of four premultiplied colours is skin: 1 within half the reach of the
/// Skin Colour's tint, easing to nothing at the reach.
#[inline(always)]
unsafe fn skin_mask(key: SkinKey, c: &[__m128; 4]) -> [f32; 4] {
    let is = |v: f32| _mm_set1_ps(v);
    let (one, zero) = (is(1.0), _mm_setzero_ps());
    let (rg, rg_after) = (_mm_shuffle_ps::<0x44>(c[0], c[1]), _mm_shuffle_ps::<0x44>(c[2], c[3]));
    let (ba, ba_after) = (_mm_shuffle_ps::<0xEE>(c[0], c[1]), _mm_shuffle_ps::<0xEE>(c[2], c[3]));
    let (r, g) = (_mm_shuffle_ps::<0x88>(rg, rg_after), _mm_shuffle_ps::<0xDD>(rg, rg_after));
    let (b, a) = (_mm_shuffle_ps::<0x88>(ba, ba_after), _mm_shuffle_ps::<0xDD>(ba, ba_after));
    let inv = _mm_div_ps(one, a);
    let straight = |c: __m128| _mm_min_ps(_mm_max_ps(_mm_mul_ps(c, inv), zero), one);
    let (r, g, b) = (straight(r), straight(g), straight(b));
    // skin_tint(), four at once.
    let mixed = |of_r: f32, of_g: f32, of_b: f32| _mm_add_ps(_mm_add_ps(_mm_mul_ps(is(of_r), r), _mm_mul_ps(is(of_g), g)), _mm_mul_ps(is(of_b), b));
    let k = _mm_div_ps(one, _mm_add_ps(mixed(0.299, 0.587, 0.114), is(0.05)));
    let (cb, cr) = (_mm_mul_ps(mixed(-0.168736, -0.331264, 0.5), k), _mm_mul_ps(mixed(0.5, -0.418688, -0.081312), k));
    let (cb, cr) = (_mm_sub_ps(cb, is(key.cb)), _mm_sub_ps(cr, is(key.cr)));
    let d = _mm_div_ps(_mm_sqrt_ps(_mm_add_ps(_mm_mul_ps(cb, cb), _mm_mul_ps(cr, cr))), is(key.reach));
    let t = _mm_min_ps(_mm_max_ps(_mm_mul_ps(_mm_sub_ps(d, is(0.5)), is(2.0)), zero), one);
    let mask = _mm_sub_ps(one, _mm_mul_ps(_mm_mul_ps(t, t), _mm_sub_ps(is(3.0), _mm_mul_ps(is(2.0), t))));
    let mut out = [0.0f32; 4];
    _mm_storeu_ps(out.as_mut_ptr(), _mm_and_ps(mask, _mm_cmpgt_ps(a, is(1e-4))));
    out
}
unsafe extern "C" fn skin_process(
    pixels: *mut c_void,
    width: i32,
    height: i32,
    stride: i32,
    v: *const f32,
    n: i32,
    context: *const Context,
) -> i32 {
    let Some((v, context)) = begin(v, n, context) else { return 1 };
    if width <= 0 || height <= 0 {
        return 0;
    }
    let amount = clamp(divided(v, SK_AMOUNT, 80.0, 100.0), 0.0, 1.0);
    let texture = clamp(divided(v, SK_TEXTURE, 35.0, 100.0), 0.0, 1.0);
    let brighten = clamp(divided(v, SK_BRIGHTEN, 0.0, 100.0), 0.0, 1.0) * 0.4;
    let only = value(v, SK_ONLY, 1.0) > 0.5;
    let show_mask = only && value(v, SK_MASK, 0.0) > 0.5;
    if amount <= 0.0 && brighten <= 0.0 && !show_mask {
        return 0;
    }
    let radius = clamp(f64::from(value(v, 0, 8.0)), 0.5, 200.0) * scale_of(&context);
    let threshold = clamp(divided(v, SK_DETAIL, 6.0, 100.0), 0.001, 1.0);
    let (cb, cr) = skin_tint(
        clamp(value(v, SK_COLOUR, 0.88), 0.0, 1.0),
        clamp(value(v, SK_COLOUR + 1, 0.68), 0.0, 1.0),
        clamp(value(v, SK_COLOUR + 2, 0.56), 0.0, 1.0),
    );
    let key = SkinKey { cb, cr, reach: 0.04 + 0.5 * clamp(divided(v, SK_RANGE, 30.0, 100.0), 0.0, 1.0) };
    // The picture as it came in: the patches are read from it, and so is each
    // pixel's grain.
    let rows = Pixels::new(pixels, stride);
    let kept = copy_of(rows, width, height, &context);
    let source = kept.as_slice();
    let line = width as usize * 4;
    // A row of a's and b's at a time, and of that four pixels: the last ones of a row
    // with clear ones after them.
    let own = || (vec![0.0f32; line + 16], vec![0.0f32; line + 16]);
    silk_even_out(rows, width, height, &context, radius, threshold * threshold, Some(source), own, #[inline(always)] |(gains, shifts), y, x, a, b| {
        // SAFETY: SSE is part of x86-64; pixel x of both lines, which hold a row.
        unsafe {
            _mm_storeu_ps(gains.as_mut_ptr().add(x as usize * 4), a);
            _mm_storeu_ps(shifts.as_mut_ptr().add(x as usize * 4), b);
        }
        if x + 1 < width {
            return;
        }
        // SAFETY: row y of the layer, handed to one worker once.
        let out = unsafe { rows.floats(y, line) };
        let here = &source[y as usize * line..][..line];
        let (y0, y1) = (max(0, y - 1), min(height - 1, y + 1));
        let beside: [&[f32]; 3] = std::array::from_fn(|k| &source[clamp(y - 1 + k as i32, y0, y1) as usize * line..][..line]);
        let beside = &beside[(y0 - (y - 1)) as usize..=(y1 - (y - 1)) as usize];
        for (at, out) in (0..line).step_by(16).zip(out.chunks_mut(16)) {
            // SAFETY: SSE is part of x86-64; four floats of each read and written.
            unsafe {
                let is = |v: f32| _mm_set1_ps(v);
                let zero = _mm_setzero_ps();
                let many = out.len() / 4;
                let (mut was, mut smooth) = ([zero; 4], [zero; 4]);
                for k in 0..many {
                    let i = at + k * 4;
                    was[k] = _mm_loadu_ps(here[i..i + 4].as_ptr());
                    let (gain, shift) = (_mm_loadu_ps(gains.as_ptr().add(i)), _mm_loadu_ps(shifts.as_ptr().add(i)));
                    smooth[k] = _mm_add_ps(_mm_mul_ps(gain, was[k]), shift);
                }
                // Where the colour is skin, read from the smoothed colour.
                let masks = if only { skin_mask(key, &smooth) } else { [1.0; 4] };
                for (k, o) in out.chunks_exact_mut(4).enumerate() {
                    let (x, was, mask) = ((at / 4 + k) as i32, was[k], masks[k]);
                    let alpha = clamp(here[at + k * 4 + 3], 0.0, 1.0);
                    let whole = is(alpha);
                    let mut made = was;
                    if show_mask {
                        made = is(mask * alpha);
                    } else if mask != 0.0 {
                        // The pixel's own grain: against the mean of the nine round it.
                        let (x0, x1) = (max(0, x - 1) as usize, min(width - 1, x + 1) as usize);
                        let mut mean = zero;
                        for row in beside {
                            for q in row[x0 * 4..(x1 + 1) * 4].chunks_exact(4) {
                                mean = _mm_add_ps(mean, _mm_loadu_ps(q.as_ptr()));
                            }
                        }
                        let count = 1.0 / ((x1 - x0 + 1) * beside.len()) as f32;
                        // Kept as far as the filter smoothed here: none where it kept an edge.
                        let kept = _mm_sub_ps(is(1.0), _mm_loadu_ps(gains.as_ptr().add(at + k * 4)));
                        let kept = _mm_min_ps(_mm_max_ps(kept, zero), is(1.0));
                        let grain = _mm_mul_ps(_mm_mul_ps(_mm_sub_ps(was, _mm_mul_ps(mean, is(count))), is(texture)), kept);
                        let toward = _mm_sub_ps(_mm_add_ps(smooth[k], grain), was);
                        made = _mm_add_ps(was, _mm_mul_ps(toward, is(amount * mask)));
                        made = _mm_add_ps(made, _mm_mul_ps(_mm_mul_ps(_mm_sub_ps(whole, made), is(brighten)), is(mask)));
                    }
                    if !show_mask {
                        made = _mm_min_ps(_mm_max_ps(made, zero), whole);
                    }
                    _mm_storeu_ps(o.as_mut_ptr(), made);
                    o[3] = alpha;
                }
            }
        }
    });
    0
}
static SILK_PARAMETERS: Shared<[Parameter; 3]> = Shared([
    number(c"radius", c"Radius", 0.5, 500.0, 6.0, 0.5, Some(c" px"), None),
    number(c"threshold", c"Threshold", 0.1, 100.0, 10.0, 0.1, Some(c" %"), None),
    number(c"amount", c"Amount", 0.0, 100.0, 100.0, 1.0, Some(c" %"), None),
]);
static SILK_HELP: Shared<[*const c_char; 3]> = Shared([
    c"How far round each pixel the picture is evened out, in layer pixels: a few for grain and skin, more for a painted look".as_ptr(),
    c"How big a change of colour counts as an edge and is kept sharp: low keeps fine detail, high smooths across more of it".as_ptr(),
    c"How much of the smoothing is laid over the picture as it was".as_ptr(),
]);

static SKIN_PARAMETERS: Shared<[Parameter; 11]> = Shared([
    number(c"smooth", c"Smoothness", 0.5, 200.0, 8.0, 0.5, Some(c" px"), None),
    number(c"detail", c"Detail", 0.1, 100.0, 6.0, 0.1, Some(c" %"), None),
    number(c"amount", c"Amount", 0.0, 100.0, 80.0, 1.0, Some(c" %"), None),
    number(c"texture", c"Keep Texture", 0.0, 100.0, 35.0, 1.0, Some(c" %"), None),
    number(c"brighten", c"Brighten", 0.0, 100.0, 0.0, 1.0, Some(c" %"), None),
    group(c"Skin", false),
    toggle(c"onlySkin", c"Only Skin", true, None),
    color(c"skinColor", c"Skin Colour", 0.88, 0.68, 0.56, 1.0),
    number(c"skinRange", c"Skin Range", 0.0, 100.0, 30.0, 1.0, Some(c" %"), None),
    toggle(c"showMask", c"Show Skin Mask", false, None),
    group_end(),
]);
static SKIN_HELP: Shared<[*const c_char; 11]> = Shared([
    c"How far round each pixel the skin is evened out, in layer pixels: a few for grain, more for blotches".as_ptr(),
    c"How big a change of colour counts as a feature -- eyes, lips, brows, hair -- and is kept sharp".as_ptr(),
    c"How much of the smoothing is laid over the skin".as_ptr(),
    c"How much of the skin's finest grain, its pores, is kept over the smoothing, so it does not look like plastic".as_ptr(),
    c"Lifts the smoothed skin a little toward white".as_ptr(),
    std::ptr::null(),
    c"Smooths only colours near the Skin Colour; off, the whole layer".as_ptr(),
    c"The skin to smooth: pick it from the face. Its shadows and lights count as the same skin".as_ptr(),
    c"How far from the Skin Colour a colour may be and still be smoothed".as_ptr(),
    c"Shows where the skin is found: white is smoothed, black left as it was".as_ptr(),
    std::ptr::null(),
]);

// ---- Remove Noise -----------------------------------------------------------------------
// Grain and a camera's noise taken out of footage, its edges and detail kept:
// lightness and tint each evened out by Silk Blur's edge-keeping filter, the
// tint over twice the Radius. Over Time first lays the frames either side over
// this one wherever they match it.
const RN_COLOUR: usize = 1;
const RN_DETAIL: usize = 2;
const RN_RADIUS: usize = 3;
const RN_TIME: usize = 4;
fn noise_inert_of(v: &[f32]) -> bool {
    divided(v, 0, 60.0, 100.0) <= 0.0 && divided(v, RN_COLOUR, 80.0, 100.0) <= 0.0 && whole(v, RN_TIME, 0) <= 0
}
unsafe extern "C" fn noise_inert(v: *const f32, n: i32) -> i32 {
    i32::from(noise_inert_of(values(v, n)))
}
unsafe extern "C" fn noise_varies(v: *const f32, n: i32) -> i32 {
    let v = values(v, n);
    i32::from(whole(v, RN_TIME, 0) > 0 && !noise_inert_of(v))
}
/// This layer `frames` from the moment drawn into `out`: false where the host
/// cannot give it.
unsafe fn noise_moment(raw: *const Context, context: &Context, frames: f64, out: &mut [f32], width: i32) -> bool {
    let reaches = std::mem::offset_of!(Context, times_host) + std::mem::size_of::<*const c_void>();
    if (context.struct_size as usize) < reaches {
        return false;
    }
    match context.layer_picture_at {
        Some(at) => at(raw, frames, out.as_mut_ptr().cast(), (width as usize * 16) as i32) != 0,
        None => false,
    }
}
/// Premultiplied RGBA to Y, Cb, Cr and alpha, in place.
fn noise_to_ycc(p: &mut [f32]) {
    for p in p.chunks_exact_mut(4) {
        let y = 0.2126 * p[0] + 0.7152 * p[1] + 0.0722 * p[2];
        let cb = (p[2] - y) / 1.8556;
        let cr = (p[0] - y) / 1.5748;
        p[0] = y;
        p[1] = cb;
        p[2] = cr;
    }
}
unsafe extern "C" fn noise_process(
    pixels: *mut c_void,
    width: i32,
    height: i32,
    stride: i32,
    v: *const f32,
    n: i32,
    raw: *const Context,
) -> i32 {
    let Some((v, context)) = begin(v, n, raw) else { return 1 };
    if width <= 0 || height <= 0 || noise_inert_of(v) {
        return 0;
    }
    let amount = clamp(divided(v, 0, 60.0, 100.0), 0.0, 1.0);
    let tint = clamp(divided(v, RN_COLOUR, 80.0, 100.0), 0.0, 1.0);
    let detail = clamp(divided(v, RN_DETAIL, 8.0, 100.0), 0.002, 1.0);
    let radius = clamp(f64::from(value(v, RN_RADIUS, 3.0)), 0.5, 50.0) * scale_of(&context);
    let around = clamp(whole(v, RN_TIME, 0), 0, 2);
    let count = width as usize * height as usize;
    let across = width as usize * 4;
    let rows = Pixels::new(pixels, stride);
    let mut ycc = Scratch::new(count * 4);
    let q = Shared32(ycc.as_mut_ptr());
    for_rows(&context, height, #[inline(always)] |begin, end| {
        for y in begin..end {
            // SAFETY: row y of the layer and of the copy, this worker's alone.
            unsafe {
                std::ptr::copy_nonoverlapping(rows.row_ptr(y), q.at(y as usize * across), across);
                noise_to_ycc(std::slice::from_raw_parts_mut(q.at(y as usize * across), across));
            }
        }
    });
    if around > 0 {
        let mut other = Scratch::new(count * 4);
        let mut weight = Scratch::new(count);
        let mut now = Scratch::new(count * 4);
        let mut then = Scratch::new(count * 4);
        // Y, Cb, Cr and alpha over the nine pixels round each.
        let local = |from: &[f32], to: Shared32| {
            for_rows(&context, height, #[inline(always)] |begin, end| {
                for y in begin..end {
                    let (y0, y1) = (max(0, y - 1), min(height - 1, y + 1));
                    for x in 0..width {
                        let (x0, x1) = (max(0, x - 1), min(width - 1, x + 1));
                        let mut total = [0.0f32; 4];
                        for yy in y0..=y1 {
                            for xx in x0..=x1 {
                                let f = &from[yy as usize * across + xx as usize * 4..][..4];
                                for c in 0..4 {
                                    total[c] += f[c];
                                }
                            }
                        }
                        let inverse = 1.0 / ((x1 - x0 + 1) * (y1 - y0 + 1)) as f32;
                        // SAFETY: pixel (x, y), written by this worker alone.
                        unsafe {
                            let t = to.at(y as usize * across + x as usize * 4);
                            for c in 0..4 {
                                *t.add(c) = total[c] * inverse;
                            }
                        }
                    }
                }
            });
        };
        // SAFETY: the copy is only read while its nine-pixel means are made.
        local(unsafe { std::slice::from_raw_parts(q.0, count * 4) }, Shared32(now.as_mut_ptr()));
        for w in unsafe { std::slice::from_raw_parts_mut(weight.as_mut_ptr(), count) } {
            *w = 1.0;
        }
        let weights = Shared32(weight.as_mut_ptr());
        // How far apart two frames may be and still count as the same.
        let sigma = 0.01 + 0.5 * detail;
        let inverse_square = 1.0 / (sigma * sigma);
        for k in -around..=around {
            // Asked for here, not inside the rows: the host draws the layer again.
            if k == 0 || !noise_moment(raw, &context, f64::from(k), unsafe { std::slice::from_raw_parts_mut(other.as_mut_ptr(), count * 4) }, width) {
                continue;
            }
            let o = Shared32(other.as_mut_ptr());
            for_rows(&context, height, #[inline(always)] |begin, end| {
                // SAFETY: rows begin..end, this worker's alone.
                noise_to_ycc(unsafe { std::slice::from_raw_parts_mut(o.at(begin as usize * across), (end - begin) as usize * across) });
            });
            local(other.as_slice(), Shared32(then.as_mut_ptr()));
            let (now, then, other) = (now.as_slice(), then.as_slice(), other.as_slice());
            for_rows(&context, height, #[inline(always)] |begin, end| {
                for i in begin as usize * width as usize..end as usize * width as usize {
                    let mut apart = 0.0f32;
                    for c in 0..4 {
                        let d = then[i * 4 + c] - now[i * 4 + c];
                        apart += d * d;
                    }
                    let w = (-apart * inverse_square).exp();
                    if w < 1e-3 {
                        continue;
                    }
                    // SAFETY: pixel i, this worker's alone.
                    unsafe {
                        let into = q.at(i * 4);
                        for c in 0..4 {
                            *into.add(c) += w * other[i * 4 + c];
                        }
                        *weights.at(i) += w;
                    }
                }
            });
        }
        for_rows(&context, height, #[inline(always)] |begin, end| {
            for i in begin as usize * width as usize..end as usize * width as usize {
                // SAFETY: pixel i, this worker's alone.
                unsafe {
                    let inverse = 1.0 / *weights.at(i);
                    let into = q.at(i * 4);
                    for c in 0..4 {
                        *into.add(c) *= inverse;
                    }
                }
            }
        });
    }
    // The lightness evened out over Radius, the tint over twice it; each pixel
    // read back from the picture as it stands, which neither pass writes to.
    let mut smooth = Scratch::new(count * 4);
    let s = Shared32(smooth.as_mut_ptr());
    let ycc_stride = (across * 4) as i32;
    let q_rows = Pixels::new(q.0.cast(), ycc_stride);
    let kept = copy_of(q_rows, width, height, &context);
    let source = kept.as_slice();
    let eps = detail * detail;
    if amount > 0.0 {
        silk_even_out(q_rows, width, height, &context, radius, eps, Some(source), || (), #[inline(always)] |_, y, x, a, b| {
            let (mut ga, mut gb) = ([0.0f32; 4], [0.0f32; 4]);
            let i = y as usize * across + x as usize * 4;
            // SAFETY: SSE is part of x86-64; pixel (x, y), handed out once.
            unsafe {
                _mm_storeu_ps(ga.as_mut_ptr(), a);
                _mm_storeu_ps(gb.as_mut_ptr(), b);
                *s.at(i) = ga[0] * *q.at(i) + gb[0];
            }
        });
    }
    if tint > 0.0 {
        silk_even_out(q_rows, width, height, &context, radius * 2.0, eps, Some(source), || (), #[inline(always)] |_, y, x, a, b| {
            let (mut ga, mut gb) = ([0.0f32; 4], [0.0f32; 4]);
            let i = y as usize * across + x as usize * 4;
            // SAFETY: SSE is part of x86-64; pixel (x, y), handed out once.
            unsafe {
                _mm_storeu_ps(ga.as_mut_ptr(), a);
                _mm_storeu_ps(gb.as_mut_ptr(), b);
                *s.at(i + 1) = ga[1] * *q.at(i + 1) + gb[1];
                *s.at(i + 2) = ga[2] * *q.at(i + 2) + gb[2];
            }
        });
    }
    let (ycc, smooth) = (ycc.as_slice(), smooth.as_slice());
    each_row(rows, width, height, &context, #[inline(always)] |y, out| {
        let start = y as usize * across;
        let w = &ycc[start..start + across];
        let e = &smooth[start..start + across];
        for ((p, w), e) in out.chunks_exact_mut(4).zip(w.chunks_exact(4)).zip(e.chunks_exact(4)) {
            let alpha = p[3];
            if !(alpha > 0.0) {
                continue;
            }
            let lum = if amount > 0.0 { w[0] + (e[0] - w[0]) * amount } else { w[0] };
            let cb = if tint > 0.0 { w[1] + (e[1] - w[1]) * tint } else { w[1] };
            let cr = if tint > 0.0 { w[2] + (e[2] - w[2]) * tint } else { w[2] };
            let r = lum + 1.5748 * cr;
            let b = lum + 1.8556 * cb;
            let g = (lum - 0.2126 * r - 0.0722 * b) / 0.7152;
            // Frames laid in over time may have had another alpha.
            let k = if w[3] > 1e-6 { alpha / w[3] } else { 0.0 };
            p[0] = max(0.0, r * k);
            p[1] = max(0.0, g * k);
            p[2] = max(0.0, b * k);
        }
    });
    0
}
static NOISE_PARAMETERS: Shared<[Parameter; 5]> = Shared([
    number(c"amount", c"Amount", 0.0, 100.0, 60.0, 1.0, Some(c" %"), None),
    number(c"color", c"Color Noise", 0.0, 100.0, 80.0, 1.0, Some(c" %"), None),
    number(c"detail", c"Detail", 0.2, 100.0, 8.0, 0.1, Some(c" %"), None),
    number(c"radius", c"Radius", 0.5, 50.0, 3.0, 0.5, Some(c" px"), None),
    choice(c"time", c"Over Time", c"Off\nOne Frame Each Side\nTwo Frames Each Side", 3, 0),
]);
static NOISE_HELP: Shared<[*const c_char; 5]> = Shared([
    c"How much of the grain in the picture's lightness is taken out".as_ptr(),
    c"How much of the blotches of colour noise is taken out: they are evened out over twice the Radius, as they are coarser".as_ptr(),
    c"How big a change counts as detail and is kept sharp: low keeps fine texture, high smooths across more of it".as_ptr(),
    c"How far round each pixel the noise is evened out, in layer pixels".as_ptr(),
    c"Lays the frames either side over this one where they match it: what holds still loses much more of its noise, what moves is left as it is. Slower, as each of those frames is drawn too".as_ptr(),
]);

// ---- Cel Shade --------------------------------------------------------------------------
// A drawn look: the colours evened out into flat areas (Silk Blur's filter),
// their light set in a few tones, and ink lines along the edges, found where
// two blurs of the light differ.
extern "C" {
    fn erf(x: f64) -> f64;
}
const CEL_SMOOTH: usize = 1;
const CEL_DETAIL: usize = 2;
const CEL_STEPS: usize = 3;
const CEL_SOFTNESS: usize = 4;
const CEL_THRESHOLD: usize = 5;
const CEL_WIDTH: usize = 6;
const CEL_LINE_SOFTNESS: usize = 7;
const CEL_INK: usize = 8;
const CEL_INK_OPACITY: usize = CEL_INK + 4;
const CEL_OUTLINE: usize = CEL_INK_OPACITY + 1;
const CEL_AMOUNT: usize = CEL_OUTLINE + 1;
fn cel_render(v: &[f32]) -> i32 {
    clamp(whole(v, 0, 0), 0, 2)
}
unsafe extern "C" fn cel_inert(v: *const f32, n: i32) -> i32 {
    i32::from(divided(values(v, n), CEL_AMOUNT, 100.0, 100.0) <= 0.0)
}
fn cel_line_width(v: &[f32]) -> f64 {
    clamp(f64::from(value(v, CEL_WIDTH, 2.0)), 1.0, 12.0)
}
unsafe extern "C" fn cel_reach(v: *const f32, n: i32, _scale: f64) -> f64 {
    let v = values(v, n);
    if cel_render(v) == 1 || value(v, CEL_OUTLINE, 0.0) <= 0.5 {
        return 0.0;
    }
    // The wider blur reaches three of its sizes: 1.6 times a third of the width.
    ((1.6 * cel_line_width(v) + 2.0) / 4.0).ceil() * 4.0
}
unsafe extern "C" fn cel_controls(v: *const f32, n: i32, parameter: i32) -> u32 {
    let v = values(v, n);
    let render = cel_render(v);
    match parameter {
        4 if render == 2 => WFX_CONTROL_DIMMED,
        5 if render == 2 || whole(v, CEL_STEPS, 5) <= 1 => WFX_CONTROL_DIMMED,
        8..=13 if render == 1 => WFX_CONTROL_DIMMED,
        _ => 0,
    }
}
#[inline(always)]
fn smooth_edge(e0: f32, e1: f32, x: f32) -> f32 {
    let t = clamp((x - e0) / (e1 - e0), 0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}
/// A light (0 to 1) moved onto the middle of its band.
#[inline(always)]
fn cel_tone(light: f32, steps: i32, soft: f32) -> f32 {
    if steps <= 1 {
        return light;
    }
    let x = clamp(light, 0.0, 1.0) * steps as f32;
    if x <= 0.5 || x >= steps as f32 - 0.5 {
        return light;
    }
    let k = min(steps - 1, trunc_i32(x));
    let f = x - k as f32;
    let w = soft * 0.5;
    let mut level = k as f32 + 0.5;
    if w > 0.0 {
        // Eased over w of a band either side of the boundary between two bands.
        if k > 0 && f < w {
            level = k as f32 - 0.5 + smooth_edge(-w, w, f);
        } else if k < steps - 1 && f > 1.0 - w {
            level = k as f32 + 0.5 + smooth_edge(-w, w, f - 1.0);
        }
    }
    level / steps as f32
}
/// A blur's weights, `reach` either side: each pixel the part of a Gaussian of
/// `size` that falls on it.
fn cel_kernel(size: f64, reach: i32) -> Vec<f32> {
    let mut weights = vec![0.0f32; (2 * reach + 1) as usize];
    let across = 1.0 / (size * 2.0f64.sqrt());
    let mut total = 0.0f64;
    for i in -reach..=reach {
        // SAFETY: a pure function of a number.
        let w = 0.5 * unsafe { erf((f64::from(i) + 0.5) * across) - erf((f64::from(i) - 0.5) * across) };
        weights[(i + reach) as usize] = w as f32;
        total += w;
    }
    for w in &mut weights {
        *w = (f64::from(*w) / total) as f32;
    }
    weights
}
unsafe extern "C" fn cel_process(
    pixels: *mut c_void,
    width: i32,
    height: i32,
    stride: i32,
    v: *const f32,
    n: i32,
    context: *const Context,
) -> i32 {
    let Some((v, context)) = begin(v, n, context) else { return 1 };
    if width <= 0 || height <= 0 {
        return 0;
    }
    let amount = clamp(divided(v, CEL_AMOUNT, 100.0, 100.0), 0.0, 1.0);
    if amount <= 0.0 {
        return 0;
    }
    let render = cel_render(v);
    let (fill, lines) = (render != 2, render != 1);
    let scale = scale_of(&context);
    let radius = clamp(f64::from(value(v, CEL_SMOOTH, 6.0)), 0.5, 100.0) * scale;
    let detail = clamp(divided(v, CEL_DETAIL, 10.0, 100.0), 0.001, 1.0);
    let steps = clamp(whole(v, CEL_STEPS, 5), 1, 16);
    let soft = clamp(divided(v, CEL_SOFTNESS, 25.0, 100.0), 0.0, 1.0);
    let threshold = clamp(divided(v, CEL_THRESHOLD, 12.0, 100.0), 0.0, 1.0);
    let line_soft = clamp(divided(v, CEL_LINE_SOFTNESS, 50.0, 100.0), 0.0, 1.0);
    let outline = value(v, CEL_OUTLINE, 0.0) > 0.5;
    let ink_default = [0.06f32, 0.05, 0.08, 1.0];
    let mut ink = [0.0f32; 4];
    for k in 0..4 {
        ink[k] = clamp(value(v, CEL_INK + k, ink_default[k]), 0.0, 1.0);
    }
    let ink_opacity = clamp(divided(v, CEL_INK_OPACITY, 100.0, 100.0), 0.0, 1.0) * ink[3];
    let rows = Pixels::new(pixels, stride);
    let line = width as usize * 4;
    // The picture as it came in, kept only when Amount mixes it back.
    let original = if amount < 1.0 { Some(copy_of(rows, width, height, &context)) } else { None };
    let original = original.as_ref().map(|k| k.as_slice());
    silk_even_out(rows, width, height, &context, radius, detail * detail, original, || (), #[inline(always)] |_, y, x, a, b| {
        // SAFETY: pixel (x, y) of the layer, handed to one worker once; SSE is
        // part of x86-64.
        unsafe {
            let p = rows.row_ptr(y).add(x as usize * 4);
            let mut even = [0.0f32; 4];
            _mm_storeu_ps(even.as_mut_ptr(), _mm_add_ps(_mm_mul_ps(a, _mm_loadu_ps(p)), b));
            let alpha = clamp(*p.add(3), 0.0, 1.0);
            for k in 0..3 {
                *p.add(k) = clamp(even[k], 0.0, alpha);
            }
            *p.add(3) = alpha;
        }
    });
    // The lines: the evened-out light and the alpha, each blurred at two sizes
    // -- along the rows, then down the columns -- and the wider taken from the
    // narrower, kept as (light, alpha, light, alpha).
    let mut along_buffer = Scratch::new(if lines { width as usize * height as usize * 4 } else { 0 });
    let mut norm = 1.0f32;
    let mut reach = 0i32;
    let mut weights: Vec<f32> = Vec::new();
    if lines {
        let size = max(0.35, cel_line_width(v) * scale / 3.0);
        reach = max(1, trunc_f64_i32((3.0 * 1.6 * size).ceil()));
        let (narrow, wide) = (cel_kernel(size, reach), cel_kernel(1.6 * size, reach));
        // A unit step's deepest difference, so an edge from black to white reads 1.
        let (mut below, mut wider, mut deepest) = (0.0f64, 0.0f64, 0.0f64);
        for i in 0..narrow.len() {
            below += f64::from(narrow[i]);
            wider += f64::from(wide[i]);
            deepest = max(deepest, wider - below);
        }
        norm = max(deepest, 1e-6) as f32;
        weights = vec![0.0; narrow.len() * 4];
        for i in 0..narrow.len() {
            weights[i * 4] = narrow[i];
            weights[i * 4 + 1] = narrow[i];
            weights[i * 4 + 2] = wide[i];
            weights[i * 4 + 3] = wide[i];
        }
        let along = Shared32(along_buffer.as_mut_ptr());
        let weights = &weights;
        // Beyond the raster is clear: nothing to add.
        for_rows(&context, height, #[inline(always)] |begin, end| {
            let mut lit = vec![0.0f32; line];
            for y in begin..end {
                // SAFETY: row y of the layer, this worker's alone.
                let p = unsafe { std::slice::from_raw_parts(rows.row_ptr(y), line) };
                for (l, p) in lit.chunks_exact_mut(4).zip(p.chunks_exact(4)) {
                    let light = 0.299 * p[0] + 0.587 * p[1] + 0.114 * p[2];
                    l[0] = light;
                    l[2] = light;
                    l[1] = p[3];
                    l[3] = p[3];
                }
                for x in 0..width {
                    let (i0, i1) = (max(-reach, -x), min(reach, width - 1 - x));
                    // SAFETY: inside the row's light and the weights; row y of
                    // the blurred rows is this worker's alone.
                    unsafe {
                        let mut sum = _mm_set1_ps(0.0);
                        for i in i0..=i1 {
                            sum = _mm_add_ps(
                                sum,
                                _mm_mul_ps(
                                    _mm_loadu_ps(lit.as_ptr().add((x + i) as usize * 4)),
                                    _mm_loadu_ps(weights.as_ptr().add((i + reach) as usize * 4)),
                                ),
                            );
                        }
                        _mm_storeu_ps(along.at(y as usize * line + x as usize * 4), sum);
                    }
                }
            }
        });
    }
    // An edge inked from Line Threshold, eased in from a part of it below to as
    // far above as Line Softness says.
    let ink_from = threshold * (1.0 - 0.9 * line_soft);
    let ink_to = threshold * (1.0 + line_soft) + 0.02;
    let along = along_buffer.as_slice();
    let weights = &weights;
    for_rows(&context, height, #[inline(always)] |begin, end| {
        let mut differences = vec![0.0f32; if lines { width as usize * 2 } else { 0 }];
        for y in begin..end {
            if lines {
                // The row's differences down the columns, the narrower blur
                // less the wider, of the light and of the alpha.
                let (i0, i1) = (max(-reach, -y), min(reach, height - 1 - y));
                for x in 0..width {
                    let mut s = [0.0f32; 4];
                    // SAFETY: rows y + i0 .. y + i1 of the blurred rows and the
                    // weights; SSE is part of x86-64.
                    unsafe {
                        let mut sum = _mm_set1_ps(0.0);
                        for i in i0..=i1 {
                            sum = _mm_add_ps(
                                sum,
                                _mm_mul_ps(
                                    _mm_loadu_ps(along.as_ptr().add(((y + i) as usize * width as usize + x as usize) * 4)),
                                    _mm_loadu_ps(weights.as_ptr().add((i + reach) as usize * 4)),
                                ),
                            );
                        }
                        _mm_storeu_ps(s.as_mut_ptr(), sum);
                    }
                    differences[x as usize * 2] = s[0] - s[2];
                    differences[x as usize * 2 + 1] = s[1] - s[3];
                }
            }
            // SAFETY: row y of the layer, this worker's alone.
            let p = unsafe { rows.floats(y, line) };
            for (x, p) in p.chunks_exact_mut(4).enumerate() {
                let alpha = p[3];
                let mut out = [0.0f32; 4];
                if fill && alpha > 0.0 {
                    let inv = 1.0 / alpha;
                    let c = [p[0] * inv, p[1] * inv, p[2] * inv];
                    let light = 0.299 * c[0] + 0.587 * c[1] + 0.114 * c[2];
                    let ratio = if light > 1e-6 { cel_tone(light, steps, soft) / light } else { 1.0 };
                    for k in 0..3 {
                        out[k] = clamp(c[k] * ratio, 0.0, 1.0) * alpha;
                    }
                    out[3] = alpha;
                }
                if lines {
                    let dd = &differences[x * 2..x * 2 + 2];
                    let mut ink_line = smooth_edge(ink_from, ink_to, -dd[0] / norm) * min(1.0, alpha);
                    if outline {
                        ink_line = max(ink_line, smooth_edge(ink_from, ink_to, -dd[1] / norm));
                    }
                    ink_line *= ink_opacity;
                    for k in 0..3 {
                        out[k] = out[k] * (1.0 - ink_line) + ink[k] * ink_line;
                    }
                    out[3] = out[3] * (1.0 - ink_line) + ink_line;
                }
                match original {
                    Some(original) => {
                        let was = &original[y as usize * line + x * 4..][..4];
                        for k in 0..4 {
                            p[k] = was[k] + (out[k] - was[k]) * amount;
                        }
                    }
                    None => p.copy_from_slice(&out),
                }
            }
        }
    });
    0
}

// ---- Oil Paint --------------------------------------------------------------------------
// The picture painted in thick strokes: a Kuwahara filter, its four squares
// mixed by how even each is. Shine lights the paint's relief from Light Angle;
// Canvas lays a woven cloth's grain under it, woven from the layer's middle so
// it stays put on the layer as it moves.
const OIL_SHARPNESS: usize = 1;
const OIL_SHINE: usize = 2;
const OIL_ANGLE: usize = 3;
const OIL_CANVAS: usize = 4;
const OIL_AMOUNT: usize = 5;
unsafe extern "C" fn oil_inert(v: *const f32, n: i32) -> i32 {
    i32::from(divided(values(v, n), OIL_AMOUNT, 100.0, 100.0) <= 0.0)
}
/// Past the layer itself, which it takes all of: the squares round a pixel, that
/// stop at the picture's edge, and the slope of what they make a pixel off.
unsafe extern "C" fn oil_reads(v: *const f32, n: i32, _scale: f64, _: *const Context) -> f64 {
    clamp(f64::from(value(values(v, n), 0, 6.0)), 1.0, 40.0) + 2.0
}
unsafe extern "C" fn oil_controls(v: *const f32, n: i32, parameter: i32) -> u32 {
    if parameter == OIL_ANGLE as i32 && divided(values(v, n), OIL_SHINE, 30.0, 100.0) <= 0.0 {
        WFX_CONTROL_DIMMED
    } else {
        0
    }
}
#[inline(always)]
fn oil_light(c: &[f32]) -> f32 {
    0.299 * c[0] + 0.587 * c[1] + 0.114 * c[2]
}
/// t to a whole power, by squaring.
#[inline(always)]
fn oil_power(mut t: f32, mut power: i32) -> f32 {
    let mut result = 1.0f32;
    while power > 0 {
        if power & 1 != 0 {
            result *= t;
        }
        power >>= 1;
        t *= t;
    }
    result
}
unsafe extern "C" fn oil_process(
    pixels: *mut c_void,
    width: i32,
    height: i32,
    stride: i32,
    v: *const f32,
    n: i32,
    context: *const Context,
) -> i32 {
    let Some((v, context)) = begin(v, n, context) else { return 1 };
    if width <= 0 || height <= 0 {
        return 0;
    }
    let amount = clamp(divided(v, OIL_AMOUNT, 100.0, 100.0), 0.0, 1.0);
    if amount <= 0.0 {
        return 0;
    }
    let scale = scale_of(&context);
    let r = clamp(lround_f64(clamp(f64::from(value(v, 0, 6.0)), 1.0, 40.0) * scale), 1, 400);
    let sharpness = clamp(whole(v, OIL_SHARPNESS, 8), 1, 16);
    let shine = clamp(divided(v, OIL_SHINE, 30.0, 100.0), 0.0, 1.0);
    let turn = f64::from(value(v, OIL_ANGLE, 315.0)) * PI / 180.0;
    let canvas = clamp(divided(v, OIL_CANVAS, 0.0, 100.0), 0.0, 1.0);
    let rows = Pixels::new(pixels, stride);
    let line = width as usize * 4;
    let original = if amount < 1.0 { Some(copy_of(rows, width, height, &context)) } else { None };
    let original = original.as_ref().map(|k| k.as_slice());
    // Each square's mean colour and how even it is, a square named by its top
    // left pixel. First the sums down the columns, r + 1 rows from each row on:
    // a band of rows of a strip of columns at a time, in doubles.
    let count = width as usize * height as usize;
    let mut colour_buffer = Scratch::new(count * 4);
    let mut square_buffer = Scratch::new(count);
    let means = Shared32(colour_buffer.as_mut_ptr());
    let squares = Shared32(square_buffer.as_mut_ptr());
    const BAND: i32 = 32;
    const STRIP: i32 = 64;
    let bands = (height + BAND - 1) / BAND;
    let strips = (width + STRIP - 1) / STRIP;
    for_rows(&context, bands * strips, #[inline(always)] |begin, end| {
        let mut run = [0.0f64; STRIP as usize * 5];
        for item in begin..end {
            let y0 = item / strips * BAND;
            let y1 = min(height, y0 + BAND);
            let x0 = item % strips * STRIP;
            let span = (min(width, x0 + STRIP) - x0) as usize;
            for d in &mut run[..span * 5] {
                *d = 0.0;
            }
            // SAFETY: row y of the layer, which nothing writes yet, from column x0.
            let source = |y: i32| unsafe { std::slice::from_raw_parts(rows.row_ptr(y).add(x0 as usize * 4), span * 4) };
            for j in 0..=r {
                let s = source(min(height - 1, y0 + j));
                for (d, s) in run.chunks_exact_mut(5).zip(s.chunks_exact(4)) {
                    let light = oil_light(s);
                    for k in 0..4 {
                        d[k] += f64::from(s[k]);
                    }
                    d[4] += f64::from(light * light);
                }
            }
            for y in y0..y1 {
                if y > y0 {
                    let come = source(min(height - 1, y + r));
                    let gone = source(y - 1);
                    for ((d, come), gone) in run.chunks_exact_mut(5).zip(come.chunks_exact(4)).zip(gone.chunks_exact(4)) {
                        let (light_in, light_out) = (oil_light(come), oil_light(gone));
                        for k in 0..4 {
                            d[k] += f64::from(come[k]) - f64::from(gone[k]);
                        }
                        d[4] += f64::from(light_in * light_in) - f64::from(light_out * light_out);
                    }
                }
                let at = y as usize * width as usize + x0 as usize;
                for i in 0..span {
                    // SAFETY: this band's rows of this strip, this worker's alone.
                    unsafe {
                        for k in 0..4 {
                            *means.at((at + i) * 4 + k) = run[i * 5 + k] as f32;
                        }
                        *squares.at(at + i) = run[i * 5 + 4] as f32;
                    }
                }
            }
        }
    });
    // ... then along each row, r + 1 columns from each on. Kept for each
    // square: its mean colour, and 1 / (spread + 1).
    let per_square = 1.0 / (f64::from(r + 1) * f64::from(r + 1));
    for_rows(&context, height, #[inline(always)] |begin, end| {
        let mut kept_means = vec![0.0f32; line];
        let mut kept_squares = vec![0.0f32; width as usize];
        for y in begin..end {
            // SAFETY: row y of the sums, this worker's alone.
            let (m, q) = unsafe {
                (
                    std::slice::from_raw_parts_mut(means.at(y as usize * line), line),
                    std::slice::from_raw_parts_mut(squares.at(y as usize * width as usize), width as usize),
                )
            };
            kept_means.copy_from_slice(m);
            kept_squares.copy_from_slice(q);
            let mut sum = [0.0f64; 5];
            for i in 0..=r {
                let at = min(width - 1, i) as usize;
                for k in 0..4 {
                    sum[k] += f64::from(kept_means[at * 4 + k]);
                }
                sum[4] += f64::from(kept_squares[at]);
            }
            for x in 0..width {
                if x > 0 {
                    let (come, gone) = (min(width - 1, x + r) as usize, (x - 1) as usize);
                    for k in 0..4 {
                        sum[k] += f64::from(kept_means[come * 4 + k]) - f64::from(kept_means[gone * 4 + k]);
                    }
                    sum[4] += f64::from(kept_squares[come]) - f64::from(kept_squares[gone]);
                }
                for k in 0..4 {
                    m[x as usize * 4 + k] = (sum[k] * per_square) as f32;
                }
                let light = (0.299 * sum[0] + 0.587 * sum[1] + 0.114 * sum[2]) * per_square;
                let spread = max(0.0, sum[4] * per_square - light * light) * 65025.0;
                q[x as usize] = (1.0 / (spread + 1.0)) as f32;
            }
        }
    });
    // Each pixel the four squares' colours, each weighed by how much more even
    // the evenest is, to the power Sharpness / 2.
    let relief = shine > 0.0;
    let mut light_buffer = Scratch::new(if relief { count } else { 0 });
    let painted = Shared32(light_buffer.as_mut_ptr());
    let odd = sharpness & 1 != 0;
    let power = sharpness / 2;
    let means = colour_buffer.as_slice();
    let squares = square_buffer.as_slice();
    for_rows(&context, height, #[inline(always)] |begin, end| {
        for y in begin..end {
            // SAFETY: row y of the layer, this worker's alone.
            let p = unsafe { rows.floats(y, line) };
            let row_starts = [max(0, y - r) as usize * width as usize, y as usize * width as usize];
            for (x, p) in p.chunks_exact_mut(4).enumerate() {
                let columns = [max(0, x as i32 - r) as usize, x];
                let mut at = [0usize; 4];
                let mut even = [0.0f32; 4];
                let mut most = 0.0f32;
                for k in 0..4 {
                    at[k] = row_starts[k >> 1] + columns[k & 1];
                    even[k] = squares[at[k]];
                    most = max(most, even[k]);
                }
                // Nothing even at all (no finite colours): the four alike.
                if !(most > 0.0) {
                    most = 1.0;
                    even = [1.0; 4];
                }
                let over = 1.0 / most;
                // SAFETY: SSE is part of x86-64; four floats of the means each,
                // and the pixel's four.
                unsafe {
                    let mut sum = _mm_set1_ps(0.0);
                    let mut total = 0.0f32;
                    for k in 0..4 {
                        let t = even[k] * over;
                        let w = (if odd { t.sqrt() } else { 1.0 }) * oil_power(t, power);
                        sum = _mm_add_ps(sum, _mm_mul_ps(_mm_loadu_ps(means.as_ptr().add(at[k] * 4)), _mm_set1_ps(w)));
                        total += w;
                    }
                    _mm_storeu_ps(p.as_mut_ptr(), _mm_mul_ps(sum, _mm_set1_ps(1.0 / total)));
                }
                if relief {
                    // SAFETY: pixel (x, y), this worker's alone.
                    unsafe { *painted.at(y as usize * width as usize + x) = oil_light(p) };
                }
            }
        }
    });
    if !relief && canvas <= 0.0 && original.is_none() {
        return 0;
    }
    // The relief: the painted light as a height, its slope measured a pixel
    // either side. The light 45 degrees up, from Light Angle.
    let reach = max(1, lround_f64(scale));
    let toward_x = (turn.sin() as f32) * 0.70710678;
    let toward_y = (-turn.cos() as f32) * 0.70710678;
    let rise = r as f32 / (2 * reach) as f32;
    let weave = 4.0 * scale;
    // A plain weave: across threads in one square, down threads in the next.
    // The cloth is woven from the layer's middle, a pixel's place measured
    // from it, and each pixel's fibre is counted from it too: the canvas stays
    // put on the layer whatever the raster's framing, and grows about the
    // middle with the scale.
    let area = box_of(&context, width, height);
    let place = raster_place(&context, width, height);
    let (mid_x, mid_y) = (area.x + area.w * 0.5, area.y + area.h * 0.5);
    let columns = if canvas > 0.0 { width as usize } else { 0 };
    let mut column_thread = vec![0.0f32; columns];
    let mut odd_column = vec![0u8; columns];
    let mut fibre_column = vec![0i32; columns];
    for x in 0..columns {
        let right_of_middle = f64::from(place.x + x as i32) + 0.5 - mid_x;
        let u = right_of_middle / weave;
        column_thread[x] = (0.5 + 0.5 * (2.0 * PI * u).cos()) as f32;
        odd_column[x] = (trunc_f64_i32(u.floor()) & 1) as u8;
        fibre_column[x] = trunc_f64_i32(right_of_middle.floor());
    }
    let painted = light_buffer.as_slice();
    let w = width as usize;
    for_rows(&context, height, #[inline(always)] |begin, end| {
        for y in begin..end {
            // SAFETY: row y of the layer, this worker's alone.
            let p = unsafe { rows.floats(y, line) };
            let below_middle = f64::from(place.y + y) + 0.5 - mid_y;
            let v_at = below_middle / weave;
            let row_thread = (0.5 + 0.5 * (2.0 * PI * v_at).cos()) as f32;
            let odd_row = (trunc_f64_i32(v_at.floor()) & 1) as u8;
            let fibre_row = trunc_f64_i32(below_middle.floor());
            let row_of = |at: i32| if relief { &painted[at as usize * w..][..w] } else { &painted[0..0] };
            let lit = row_of(y);
            let up = row_of(max(0, y - reach));
            let down = row_of(min(height - 1, y + reach));
            for (x, p) in p.chunks_exact_mut(4).enumerate() {
                let alpha = p[3];
                let mut add = 0.0f32;
                let mut times = 1.0f32;
                if relief && alpha > 0.0 {
                    let hx = (lit[min(width - 1, x as i32 + reach) as usize] - lit[max(0, x as i32 - reach) as usize]) * rise;
                    let hy = (down[x] - up[x]) * rise;
                    let shade = (-hx * toward_x - hy * toward_y + 0.70710678) / (1.0 + hx * hx + hy * hy).sqrt();
                    add = (shade - 0.70710678) * shine * 1.2 * alpha;
                }
                if canvas > 0.0 {
                    let thread = if odd_column[x] != odd_row { row_thread } else { column_thread[x] };
                    let fibre = wavy_random(fibre_column[x], fibre_row, 7.0) - 0.5;
                    times = 1.0 + canvas * (0.16 * (thread - 0.5) + 0.06 * fibre);
                }
                let mut out = [0.0f32; 4];
                for k in 0..3 {
                    out[k] = clamp(p[k] * times + add, 0.0, alpha);
                }
                out[3] = alpha;
                match original {
                    Some(original) => {
                        let was = &original[y as usize * line + x * 4..][..4];
                        for k in 0..4 {
                            p[k] = was[k] + (out[k] - was[k]) * amount;
                        }
                    }
                    None => p[..3].copy_from_slice(&out[..3]),
                }
            }
        }
    });
    0
}
static CEL_PARAMETERS: Shared<[Parameter; 16]> = Shared([
    choice(c"render", c"Render", c"Fill & Lines\nFill\nLines", 3, 0),
    group(c"Fill", false),
    number(c"smooth", c"Smoothness", 0.5, 100.0, 6.0, 0.5, Some(c" px"), None),
    number(c"detail", c"Detail", 0.1, 100.0, 10.0, 0.1, Some(c" %"), None),
    number(c"steps", c"Tone Steps", 1.0, 16.0, 5.0, 1.0, None, None),
    number(c"softness", c"Step Softness", 0.0, 100.0, 25.0, 1.0, Some(c" %"), None),
    group_end(),
    group(c"Lines", false),
    number(c"threshold", c"Line Threshold", 0.0, 100.0, 12.0, 1.0, Some(c" %"), None),
    number(c"width", c"Line Width", 1.0, 12.0, 2.0, 0.1, Some(c" px"), None),
    number(c"lineSoftness", c"Line Softness", 0.0, 100.0, 50.0, 1.0, Some(c" %"), None),
    color(c"ink", c"Ink Colour", 0.06, 0.05, 0.08, 1.0),
    number(c"inkOpacity", c"Ink Opacity", 0.0, 100.0, 100.0, 1.0, Some(c" %"), None),
    toggle(c"outline", c"Outline", false, None),
    group_end(),
    number(c"amount", c"Amount", 0.0, 100.0, 100.0, 1.0, Some(c" %"), None),
]);
static CEL_HELP: Shared<[*const c_char; 16]> = Shared([
    c"What is drawn: the flat colours with their ink lines, the colours alone, or the lines alone on a clear layer".as_ptr(),
    std::ptr::null(),
    c"How far round each pixel the colours are evened out into flat areas, in layer pixels".as_ptr(),
    c"How big a change of colour is kept as an edge between two areas rather than smoothed away".as_ptr(),
    c"How many tones the light is set in between black and white; 1 leaves the light as it is".as_ptr(),
    c"Eases the jumps from one tone to the next".as_ptr(),
    std::ptr::null(),
    std::ptr::null(),
    c"How strong an edge must be to be inked: lower draws fainter edges too".as_ptr(),
    c"How wide the lines are, in layer pixels; stronger edges draw a little wider".as_ptr(),
    c"How softly a line fades in as its edge grows stronger".as_ptr(),
    c"The ink's colour".as_ptr(),
    c"How strongly the lines are inked".as_ptr(),
    c"Also inks round the outside of the layer's shape: for a cut-out character or a logo".as_ptr(),
    std::ptr::null(),
    c"How much of the drawn look is laid over the layer".as_ptr(),
]);

static OIL_PARAMETERS: Shared<[Parameter; 6]> = Shared([
    number(c"size", c"Brush Size", 1.0, 40.0, 6.0, 0.5, Some(c" px"), None),
    number(c"sharpness", c"Sharpness", 1.0, 16.0, 8.0, 1.0, None, None),
    number(c"shine", c"Shine", 0.0, 100.0, 30.0, 1.0, Some(c" %"), None),
    angle(c"lightAngle", c"Light Angle", 315.0, None),
    number(c"canvas", c"Canvas", 0.0, 100.0, 0.0, 1.0, Some(c" %"), None),
    number(c"amount", c"Amount", 0.0, 100.0, 100.0, 1.0, Some(c" %"), None),
]);
static OIL_HELP: Shared<[*const c_char; 6]> = Shared([
    c"How big the strokes are, in layer pixels".as_ptr(),
    c"How strongly each stroke keeps to one side of an edge: higher is crisper and more blocky".as_ptr(),
    c"How much the paint's relief catches the light".as_ptr(),
    c"Where the light comes from: 0 above, 90 the right".as_ptr(),
    c"A woven canvas's grain under the paint".as_ptr(),
    c"How much of the painting is laid over the layer".as_ptr(),
]);

// ---- shared by Tilt-Shift and Flow Blur ---------------------------------------------------
/// One round of boxes along the rows (`down` false) or the columns of a w x h
/// picture, four floats a pixel, in place: each pixel the mean of the ones
/// within radius(x, y) of it, the one just past each end by what the radius has
/// left over, from running sums in double. Nothing beyond the picture.
fn varying_box<R: Fn(i32, i32) -> f32 + Sync>(px: Shared32, w: i32, h: i32, down: bool, context: &Context, radius: R) {
    let (wide, tall) = (w as usize, h as usize);
    if !down {
        for_rows(context, h, #[inline(always)] |begin, end| {
            let (mut line, mut sums) = (vec![[[0f32; 4]; 1]; wide + 2], vec![[[0f64; 4]; 1]; wide + 1]);
            for y in begin..end {
                // SAFETY: row y of the picture, this worker's alone.
                unsafe { varying_lines(px.at(y as usize * wide * 4), 4, &mut line, &mut sums, #[inline(always)] |_, i| radius(i, y)) };
            }
        });
        return;
    }
    // Four columns at a time, which lie in memory next to one another: read one by
    // one, each would fetch all that lies about it again.
    const SIDE: usize = 4;
    for_rows(context, (w + SIDE as i32 - 1) / SIDE as i32, #[inline(always)] |begin, end| {
        let (mut lines, mut sums) = (vec![[[0f32; 4]; SIDE]; tall + 2], vec![[[0f64; 4]; SIDE]; tall + 1]);
        let (mut line, mut sum) = (Vec::new(), Vec::new());
        for block in begin..end {
            let first = block * SIDE as i32;
            if first + SIDE as i32 <= w {
                // SAFETY: these columns of the picture are this worker's alone.
                unsafe { varying_lines(px.at(first as usize * 4), wide * 4, &mut lines, &mut sums, #[inline(always)] |n, i| radius(first + n, i)) };
                continue;
            }
            line.resize(tall + 2, [[0f32; 4]; 1]);
            sum.resize(tall + 1, [[0f64; 4]; 1]);
            for x in first..w {
                // SAFETY: as above.
                unsafe { varying_lines(px.at(x as usize * 4), wide * 4, &mut line, &mut sum, #[inline(always)] |_, i| radius(x, i)) };
            }
        }
    });
}
/// `N` lines of pixels that lie side by side from `px` on, one pixel `step` floats
/// from the next, blurred along: pixel `i` of line `n` over radius(n, i). `line` has
/// room for them and a clear pixel at either end, `sums` for their sums up to each.
/// # Safety
/// `px` begins that many lines of `sums.len() - 1` pixels, nobody else's meanwhile.
#[inline(always)]
unsafe fn varying_lines<const N: usize>(px: *mut f32, step: usize, line: &mut [[[f32; 4]; N]], sums: &mut [[[f64; 4]; N]], radius: impl Fn(i32, i32) -> f32) {
    let length = sums.len() - 1;
    let line = &mut line[..length + 2];
    let mut so_far = [[0f64; 4]; N];
    for (i, sum) in sums[1..].iter_mut().enumerate() {
        let here = px.add(i * step).cast::<[[f32; 4]; N]>().read_unaligned();
        for n in 0..N {
            for c in 0..4 {
                so_far[n][c] += f64::from(here[n][c]);
            }
        }
        line[i + 1] = here;
        *sum = so_far;
    }
    for i in 0..length as i32 {
        for n in 0..N {
            let r = radius(n as i32, i);
            if !(r > 0.0) {
                continue; // as it is
            }
            let reach = trunc_i32(if 1e6 < r { 1e6 } else { r });
            let part = f64::from(r - reach as f32);
            let over = 1.0 / (2.0 * f64::from(r) + 1.0);
            // (The pixels past the ends of the line are clear ones.)
            let (first, last) = (max(-1, i - reach - 1), min(length as i32, i + reach + 1));
            let (before, after) = (line[(first + 1) as usize][n], line[(last + 1) as usize][n]);
            let (low, high) = (sums[(first + 1) as usize][n], sums[last as usize][n]);
            let mut made = [0f32; 4];
            for c in 0..4 {
                made[c] = ((high[c] - low[c] + part * f64::from(before[c]) + part * f64::from(after[c])) * over) as f32;
            }
            px.add(i as usize * step + n * 4).cast::<[f32; 4]>().write_unaligned(made);
        }
    }
}

// ---- Tilt-Shift ---------------------------------------------------------------------------
// A band (or round patch) in focus and the picture going out of focus away from
// it, with the bright colour of a model.
const TS_ANGLE: usize = 2;
const TS_SHAPE: usize = 3;
const TS_FOCUS: usize = 4;
const TS_FALLOFF: usize = 5;
const TS_BLUR: usize = 6;
const TS_SATURATION: usize = 7;
const TS_CONTRAST: usize = 8;
#[derive(Clone, Copy)]
struct TiltLook {
    cx: f32,
    cy: f32,
    nx: f32,
    ny: f32,
    focus: f32,
    falloff: f32,
    blur: f32,
    saturation: f32,
    contrast: f32,
    circle: bool,
}
impl TiltLook {
    /// The radius of each round's boxes at a pixel's centre, in raster pixels.
    #[inline(always)]
    fn radius(&self, x: f32, y: f32) -> f32 {
        let (dx, dy) = (x - self.cx, y - self.cy);
        let d = if self.circle { (dx * dx + dy * dy).sqrt() } else { (dx * self.nx + dy * self.ny).abs() };
        let mut t = clamp((d - self.focus) / self.falloff, 0.0, 1.0);
        t = t * t * (3.0 - 2.0 * t);
        self.blur * t * 0.5
    }
}
fn tilt_look(v: &[f32], area: Area, scale: f32) -> TiltLook {
    let (bx, by, bw, bh) = (area.x as f32, area.y as f32, area.w as f32, area.h as f32);
    let a = value(v, TS_ANGLE, 0.0) * 0.0174532925199433;
    TiltLook {
        cx: bx + bw * clamp(value(v, 0, 50.0), -1000.0, 1000.0) / 100.0,
        cy: by + bh * clamp(value(v, 1, 55.0), -1000.0, 1000.0) / 100.0,
        nx: -a.sin(),
        ny: a.cos(),
        circle: whole(v, TS_SHAPE, 0) == 1,
        focus: clamp(value(v, TS_FOCUS, 12.0), 0.0, 200.0) / 100.0 * bh,
        falloff: max(1.0, clamp(value(v, TS_FALLOFF, 25.0), 1.0, 200.0) / 100.0 * bh),
        blur: clamp(value(v, TS_BLUR, 12.0), 0.0, 200.0) * scale,
        saturation: clamp(value(v, TS_SATURATION, 25.0), -100.0, 100.0) / 100.0,
        contrast: clamp(value(v, TS_CONTRAST, 10.0), -100.0, 100.0) / 100.0,
    }
}
fn tilt_inert_of(v: &[f32]) -> bool {
    !(clamp(value(v, TS_BLUR, 12.0), 0.0, 200.0) > 0.0)
        && value(v, TS_SATURATION, 25.0) == 0.0
        && value(v, TS_CONTRAST, 10.0) == 0.0
}
unsafe extern "C" fn tilt_inert(v: *const f32, n: i32) -> i32 {
    i32::from(tilt_inert_of(values(v, n)))
}
unsafe extern "C" fn tilt_reach(v: *const f32, n: i32, _scale: f64) -> f64 {
    let blur = clamp(f64::from(value(values(v, n), TS_BLUR, 12.0)), 0.0, 200.0);
    if blur > 0.0 {
        ((blur + 1.0) / 8.0).ceil() * 8.0
    } else {
        0.0
    }
}
unsafe extern "C" fn tilt_shader_passes(v: *const f32, n: i32, context: *const Context) -> i32 {
    let v = values(v, n);
    let Some(context) = Context::read(context) else { return 1 };
    if clamp(value(v, TS_BLUR, 12.0), 0.0, 200.0) * scale_of(&context) as f32 > 0.0 {
        4
    } else {
        1
    }
}
unsafe extern "C" fn tilt_process(
    pixels: *mut c_void,
    width: i32,
    height: i32,
    stride: i32,
    v: *const f32,
    n: i32,
    context: *const Context,
) -> i32 {
    let Some((v, context)) = begin(v, n, context) else { return 1 };
    if width <= 0 || height <= 0 || tilt_inert_of(v) {
        return 0;
    }
    let k = tilt_look(v, box_of(&context, width, height), scale_of(&context) as f32);
    let count = width as usize * height as usize;
    let line = width as usize * 4;
    let rows = Pixels::new(pixels, stride);
    let mut kept = Scratch::new(if k.blur > 0.0 { count * 4 } else { 0 });
    let mut radii = Scratch::new(if k.blur > 0.0 { count } else { 0 });
    let picture = Shared32(kept.as_mut_ptr());
    if k.blur > 0.0 {
        let radius = Shared32(radii.as_mut_ptr());
        for_rows(&context, height, #[inline(always)] |begin, end| {
            for y in begin..end {
                // SAFETY: row y of the layer, of the copy and of the radii, this worker's alone.
                unsafe {
                    std::ptr::copy_nonoverlapping(rows.row_ptr(y), picture.at(y as usize * line), line);
                    for x in 0..width {
                        *radius.at(y as usize * width as usize + x as usize) = k.radius(x as f32 + 0.5, y as f32 + 0.5);
                    }
                }
            }
        });
        let radii = radii.as_slice();
        for round in 0..4 {
            varying_box(picture, width, height, round % 2 == 1, &context, #[inline(always)] |x, y| radii[y as usize * width as usize + x as usize]);
        }
    }
    let blurred = kept.as_slice();
    each_row(rows, width, height, &context, #[inline(always)] |y, d| {
        if k.blur > 0.0 {
            d.copy_from_slice(&blurred[y as usize * line..][..line]);
        }
        for o in d.chunks_exact_mut(4) {
            if !(o[3] > 0.0) {
                o.copy_from_slice(&[0.0; 4]);
                continue;
            }
            // SAFETY: a pixel read and written; SSE is part of x86-64.
            unsafe {
                let alpha = o[3];
                let c = _mm_div_ps(_mm_loadu_ps(o.as_ptr()), _mm_set1_ps(alpha));
                let mut tone = [0.0f32; 4];
                _mm_storeu_ps(tone.as_mut_ptr(), c);
                let l = _mm_set1_ps(0.2126 * tone[0] + 0.7152 * tone[1] + 0.0722 * tone[2]);
                let s = _mm_add_ps(l, _mm_mul_ps(_mm_sub_ps(c, l), _mm_set1_ps(1.0 + k.saturation)));
                let made = _mm_add_ps(_mm_mul_ps(_mm_sub_ps(s, _mm_set1_ps(0.5)), _mm_set1_ps(1.0 + k.contrast)), _mm_set1_ps(0.5));
                let made = _mm_min_ps(_mm_max_ps(made, _mm_setzero_ps()), _mm_set1_ps(1.0));
                _mm_storeu_ps(o.as_mut_ptr(), _mm_mul_ps(made, _mm_set1_ps(alpha)));
                o[3] = alpha;
            }
        }
    });
    0
}

// ---- Flow Blur -----------------------------------------------------------------------------
// The picture smeared along its own lines (or out from them), the lines read
// from its brightness at Detail's size: a structure tensor.
const FW_DETAIL: usize = 1;
const FW_FLOW: usize = 2;
const FW_OFFSET: usize = 3;
const FW_FOLLOW: usize = 4;
const FW_BLEND: usize = 5;
#[derive(Clone, Copy)]
struct FlowLook {
    length: f32,
    detail: f32,
    offset_cos: f32,
    offset_sin: f32,
    blend: f32,
    across: bool,
    follow: bool,
}
fn flow_look(v: &[f32], scale: f32) -> FlowLook {
    let a = value(v, FW_OFFSET, 0.0) * 0.0174532925199433;
    FlowLook {
        length: clamp(value(v, 0, 20.0), 0.0, 400.0) * scale,
        detail: max(0.5, clamp(value(v, FW_DETAIL, 3.0), 0.5, 50.0) * scale),
        across: whole(v, FW_FLOW, 0) == 1,
        offset_cos: a.cos(),
        offset_sin: a.sin(),
        follow: value(v, FW_FOLLOW, 1.0) > 0.5,
        blend: clamp(value(v, FW_BLEND, 0.0), 0.0, 100.0) / 100.0,
    }
}
fn flow_inert_of(v: &[f32]) -> bool {
    !(clamp(value(v, 0, 20.0), 0.0, 400.0) > 0.0) || clamp(value(v, FW_BLEND, 0.0), 0.0, 100.0) >= 100.0
}
unsafe extern "C" fn flow_inert(v: *const f32, n: i32) -> i32 {
    i32::from(flow_inert_of(values(v, n)))
}
unsafe extern "C" fn flow_reach(v: *const f32, n: i32, _scale: f64) -> f64 {
    let length = clamp(f64::from(value(values(v, n), 0, 20.0)), 0.0, 400.0);
    if length > 0.0 {
        ((length * 0.5 + 1.0) / 8.0).ceil() * 8.0
    } else {
        0.0
    }
}
/// How far from a pixel it reads: along its line, or for the way that runs --
/// the slopes, read a Detail apart, gathered a Detail round it.
unsafe extern "C" fn flow_reads(v: *const f32, n: i32, _scale: f64, _: *const Context) -> f64 {
    let v = values(v, n);
    max(clamp(f64::from(value(v, 0, 20.0)), 0.0, 400.0) * 0.5, 2.0 * clamp(f64::from(value(v, FW_DETAIL, 3.0)), 0.5, 50.0))
}
unsafe extern "C" fn flow_shader_passes(_v: *const f32, _n: i32, _context: *const Context) -> i32 {
    4
}
/// From the gathered slopes at a pixel, the way to smear and how far: None
/// where there is nothing to follow.
#[inline(always)]
fn flow_stroke(k: &FlowLook, xx: f32, xy: f32, yy: f32) -> Option<(f32, f32, f32)> {
    let mean = (xx + yy) * 0.5;
    let half = (xx - yy) * 0.5;
    let spread = (half * half + xy * xy).sqrt();
    let (big, small) = (mean + spread, mean - spread);
    let total = big + small;
    if !(total > 1e-12) {
        return None;
    }
    // How plainly the lines run one way, and how strong they are.
    let mut strength = clamp((big - small) / total / 0.3, 0.0, 1.0);
    if k.follow {
        strength *= clamp(max(big, 0.0).sqrt() * 0.25 * 4.0, 0.0, 1.0);
    }
    let length = k.length * strength;
    if !(length > 1e-3) {
        return None;
    }
    // The way the brightness slopes most, from half its angle's cosine and sine.
    let twice = clamp(half / spread, -1.0, 1.0);
    let mut gx = ((1.0 + twice) * 0.5).sqrt();
    let mut gy = ((1.0 - twice) * 0.5).sqrt();
    if xy < 0.0 {
        gy = -gy;
    }
    if !k.across {
        let t = gx;
        gx = -gy;
        gy = t;
    }
    Some((gx * k.offset_cos - gy * k.offset_sin, gx * k.offset_sin + gy * k.offset_cos, length))
}
unsafe extern "C" fn flow_process(
    pixels: *mut c_void,
    width: i32,
    height: i32,
    stride: i32,
    v: *const f32,
    n: i32,
    context: *const Context,
) -> i32 {
    let Some((v, context)) = begin(v, n, context) else { return 1 };
    if width <= 0 || height <= 0 || flow_inert_of(v) {
        return 0;
    }
    let k = flow_look(v, scale_of(&context) as f32);
    let rows = Pixels::new(pixels, stride);
    let kept = copy_of(rows, width, height, &context);
    let source = Picture::new(kept.as_slice(), width, height);
    let count = width as usize * height as usize;
    // The slopes are read r apart, between pixels: r = reach + part.
    let r = k.detail;
    let reach = trunc_i32(r.floor());
    let part = r - reach as f32;
    let rest = 1.0 - part;
    // Along each row, the brightness r to the right less r to the left, and
    // those two with the middle twice.
    let mut kept_across = Scratch::new(count * 2);
    let mut kept_gathered = Scratch::new(count * 3);
    let across = Shared32(kept_across.as_mut_ptr());
    let gathered = Shared32(kept_gathered.as_mut_ptr());
    let w = width as usize;
    for_rows(&context, height, #[inline(always)] |begin, end| {
        let pad = (reach + 2) as usize;
        let mut luma = vec![0.0f32; w + 2 * pad];
        for y in begin..end {
            for x in 0..width {
                let p = source.at(x, y);
                luma[x as usize + pad] = 0.2126 * p[0] + 0.7152 * p[1] + 0.0722 * p[2];
            }
            for x in 0..width {
                let at = |i: i32| luma[(i + pad as i32) as usize];
                let left = at(x - reach - 1) * part + at(x - reach) * rest;
                let right = at(x + reach) * rest + at(x + reach + 1) * part;
                // SAFETY: pixel (x, y) of the pass, this worker's alone.
                unsafe {
                    let o = across.at((y as usize * w + x as usize) * 2);
                    *o = right - left;
                    *o.add(1) = left + 2.0 * at(x) + right;
                }
            }
        }
    });
    // Down: the Sobel's two slopes, as products, then gathered along the row r
    // each way, from running sums in double.
    let over = 1.0 / (2.0 * f64::from(r) + 1.0);
    let across = kept_across.as_slice();
    for_rows(&context, height, #[inline(always)] |begin, end| {
        let clear = vec![0.0f32; w * 2];
        let mut line = vec![0.0f32; w * 3];
        let mut sums = vec![0.0f64; (w + 1) * 3];
        let row_of = |y: i32| if y < 0 || y >= height { &clear[..] } else { &across[y as usize * w * 2..][..w * 2] };
        for y in begin..end {
            let (t0, t1, mid, b0, b1) =
                (row_of(y - reach - 1), row_of(y - reach), row_of(y), row_of(y + reach), row_of(y + reach + 1));
            for x in 0..w {
                let i = x * 2;
                let up_d = t0[i] * part + t1[i] * rest;
                let down_d = b0[i] * rest + b1[i] * part;
                let up_t = t0[i + 1] * part + t1[i + 1] * rest;
                let down_t = b0[i + 1] * rest + b1[i + 1] * part;
                let gx = up_d + 2.0 * mid[i] + down_d;
                let gy = down_t - up_t;
                line[x * 3] = gx * gx;
                line[x * 3 + 1] = gx * gy;
                line[x * 3 + 2] = gy * gy;
            }
            for c in 0..3 {
                sums[c] = 0.0;
            }
            for x in 0..w {
                for c in 0..3 {
                    sums[(x + 1) * 3 + c] = sums[x * 3 + c] + f64::from(line[x * 3 + c]);
                }
            }
            // SAFETY: row y of the gathered slopes, this worker's alone.
            let g = unsafe { std::slice::from_raw_parts_mut(gathered.at(y as usize * w * 3), w * 3) };
            for x in 0..width {
                let (lo, hi) = (max(0, x - reach), min(width, x + reach + 1));
                for c in 0..3 {
                    let mut s = sums[hi as usize * 3 + c] - sums[lo as usize * 3 + c];
                    if x - reach - 1 >= 0 {
                        s += f64::from(part) * f64::from(line[(x - reach - 1) as usize * 3 + c]);
                    }
                    if x + reach + 1 < width {
                        s += f64::from(part) * f64::from(line[(x + reach + 1) as usize * 3 + c]);
                    }
                    g[x as usize * 3 + c] = (s * over) as f32;
                }
            }
        }
    });
    // Gathered down too, and each pixel smeared along the way its lines run.
    let wide = 2.0 * r + 1.0;
    let gathered = kept_gathered.as_slice();
    for_rows(&context, height, #[inline(always)] |begin, end| {
        let span = w * 3;
        let mut sum = vec![0.0f32; span];
        for y in begin..end {
            for s in sum.iter_mut() {
                *s = 0.0;
            }
            for k2 in -reach..=reach {
                if y + k2 < 0 || y + k2 >= height {
                    continue;
                }
                let g = &gathered[(y + k2) as usize * span..][..span];
                for i in 0..span {
                    sum[i] += g[i];
                }
            }
            let up = if y - reach - 1 >= 0 { Some(&gathered[(y - reach - 1) as usize * span..][..span]) } else { None };
            let down = if y + reach + 1 < height { Some(&gathered[(y + reach + 1) as usize * span..][..span]) } else { None };
            // SAFETY: row y of the layer, this worker's alone.
            let d = unsafe { rows.floats(y, w * 4) };
            for (x, o) in d.chunks_exact_mut(4).enumerate() {
                let mut t = [0.0f32; 3];
                for c in 0..3 {
                    let i = x * 3 + c;
                    t[c] = (sum[i] + part * (up.map_or(0.0, |u| u[i]) + down.map_or(0.0, |d| d[i]))) / wide;
                }
                let Some((dx, dy, length)) = flow_stroke(&k, t[0], t[1], t[2]) else { continue };
                let samples = min(64, trunc_i32(length.ceil()) + 1);
                let px = x as f32 + 0.5;
                let py = y as f32 + 0.5;
                let step = length / (samples - 1) as f32;
                let start = -0.5 * length;
                let mut smeared = [0.0f32; 4];
                // SAFETY: SSE is part of x86-64; four floats written.
                unsafe {
                    let mut total = _mm_setzero_ps();
                    for s in 0..samples {
                        let along = start + s as f32 * step;
                        total = _mm_add_ps(total, source.sample_clear(f64::from(px + dx * along), f64::from(py + dy * along)));
                    }
                    _mm_storeu_ps(smeared.as_mut_ptr(), _mm_mul_ps(total, _mm_set1_ps(1.0 / samples as f32)));
                }
                let own = source.at(x as i32, y);
                for c in 0..4 {
                    o[c] = smeared[c] + (own[c] - smeared[c]) * k.blend;
                }
            }
        }
    });
    0
}
const TILT_SHADER: &str = concat!(
    lens_glsl!(),
    "vec4 tsFirst(ivec2 q){vec4 t=wavyPixel(q);return vec4(t.rgb*t.a,t.a);}\n",
    "vec4 tsLater(ivec2 q){return wavyPixel(q);}\n",
    "vec4 tsBoxFirst(ivec2 q,ivec2 dir,float r){if(!(r>0.))return tsFirst(q);int reach=int(floor(r));float part=r-float(reach);vec4 sum=vec4(0.);for(int k=-reach;k<=reach;++k)sum+=tsFirst(q+dir*k);sum+=part*(tsFirst(q-dir*(reach+1))+tsFirst(q+dir*(reach+1)));return sum/(2.*r+1.);}\n",
    "vec4 tsBoxLater(ivec2 q,ivec2 dir,float r){if(!(r>0.))return tsLater(q);int reach=int(floor(r));float part=r-float(reach);vec4 sum=vec4(0.);for(int k=-reach;k<=reach;++k)sum+=tsLater(q+dir*k);sum+=part*(tsLater(q-dir*(reach+1))+tsLater(q+dir*(reach+1)));return sum/(2.*r+1.);}\n",
    r#"
float tsRadius(vec2 p, vec4 b) {
  vec2 c = lnSpot(param_center, b);
  float a = param_angle * .0174532925199433;
  vec2 d = p - c;
  float dist = param_shape == 1 ? sqrt(d.x * d.x + d.y * d.y) : abs(d.x * -sin(a) + d.y * cos(a));
  float focus = clamp(param_focus, 0., 200.) / 100. * b.w;
  float falloff = max(1., clamp(param_falloff, 1., 200.) / 100. * b.w);
  float t = clamp((dist - focus) / falloff, 0., 1.);
  t = t * t * (3. - 2. * t);
  return clamp(param_blur, 0., 200.) * lnScale() * t * .5;
}
vec3 tsGrade(vec3 c) {
  float saturation = clamp(param_saturation, -100., 100.) / 100., contrast = clamp(param_contrast, -100., 100.) / 100.;
  float l = .2126 * c.r + .7152 * c.g + .0722 * c.b;
  vec3 s = l + (c - l) * (1. + saturation);
  return clamp((s - .5) * (1. + contrast) + .5, 0., 1.);
}
vec4 wavyEffect(vec4 v, vec2 p, vec2 s) {
  if (wavyPasses == 1) return v.a > 0. ? vec4(tsGrade(v.rgb), v.a) : vec4(0.);
  float r = tsRadius(p, lnBox(s));
  ivec2 q = ivec2(p), dir = wavyPass == 0 || wavyPass == 2 ? ivec2(1, 0) : ivec2(0, 1);
  vec4 sum = wavyPass == 0 ? tsBoxFirst(q, dir, r) : tsBoxLater(q, dir, r);
  if (wavyPass < wavyPasses - 1) return sum;
  return sum.a > 0. ? vec4(tsGrade(sum.rgb / sum.a), sum.a) : vec4(0.);
}"#,
    "\0"
);
const FLOW_SHADER: &str = concat!(
    lens_glsl!(),
    "vec4 flLater(ivec2 q){return wavyPixel(q);}\n",
    "vec4 flBox(ivec2 q,ivec2 dir,float r){if(!(r>0.))return flLater(q);int reach=int(floor(r));float part=r-float(reach);vec4 sum=vec4(0.);for(int k=-reach;k<=reach;++k)sum+=flLater(q+dir*k);sum+=part*(flLater(q-dir*(reach+1))+flLater(q+dir*(reach+1)));return sum/(2.*r+1.);}\n",
    r#"
float flLuma(vec2 q) { vec4 t = lnSample(q, false); return .2126 * t.r + .7152 * t.g + .0722 * t.b; }
vec4 flOriginal(ivec2 i) { if (i.x < 0 || i.y < 0 || i.x >= int(sourceSize.x) || i.y >= int(sourceSize.y)) return vec4(0.);
  vec4 t = wavyOriginal(i); return vec4(t.rgb * t.a, t.a); }
vec4 flSample(vec2 q) {
  q = clamp(q, vec2(-4.), sourceSize + 4.) - .5; vec2 f = floor(q); ivec2 i = ivec2(f); vec2 t = q - f;
  return flOriginal(i) * ((1. - t.x) * (1. - t.y)) + flOriginal(i + ivec2(1, 0)) * (t.x * (1. - t.y)) +
         flOriginal(i + ivec2(0, 1)) * ((1. - t.x) * t.y) + flOriginal(i + ivec2(1, 1)) * (t.x * t.y);
}
vec4 wavyEffect(vec4 v, vec2 p, vec2 s) {
  float sc = lnScale(), r = max(.5, clamp(param_detail, .5, 50.) * sc);
  ivec2 q = ivec2(p);
  if (wavyPass == 0) {
    float a = flLuma(p + vec2(-r, -r)), b = flLuma(p + vec2(0., -r)), c = flLuma(p + vec2(r, -r));
    float d = flLuma(p + vec2(-r, 0.)), e = flLuma(p + vec2(r, 0.));
    float f = flLuma(p + vec2(-r, r)), g = flLuma(p + vec2(0., r)), h = flLuma(p + vec2(r, r));
    float gx = (c + 2. * e + h) - (a + 2. * d + f), gy = (f + 2. * g + h) - (a + 2. * b + c);
    return vec4(gx * gx, gx * gy, gy * gy, 0.);
  }
  if (wavyPass == 1) return flBox(q, ivec2(1, 0), r);
  if (wavyPass == 2) return flBox(q, ivec2(0, 1), r);
  vec4 own = flOriginal(q), t = wavyPixel(q);
  float xx = t.r, xy = t.g, yy = t.b;
  float mean = (xx + yy) * .5, half_ = (xx - yy) * .5;
  float spread = sqrt(half_ * half_ + xy * xy), big = mean + spread, small = mean - spread, total = big + small;
  if (!(total > 1e-12)) return lnStraight(own);
  float strength = clamp((big - small) / total / .3, 0., 1.);
  if (param_follow) strength *= clamp(sqrt(max(big, 0.)) * .25 * 4., 0., 1.);
  float span = clamp(param_length, 0., 400.) * sc * strength;
  if (!(span > 1e-3)) return lnStraight(own);
  float twice = clamp(half_ / spread, -1., 1.), gx = sqrt((1. + twice) * .5), gy = sqrt((1. - twice) * .5);
  if (xy < 0.) gy = -gy;
  if (param_flow != 1) { float u = gx; gx = -gy; gy = u; }
  float o = param_offset * .0174532925199433, oc = cos(o), os = sin(o);
  vec2 dir = vec2(gx * oc - gy * os, gx * os + gy * oc);
  int samples = min(64, int(ceil(span)) + 1);
  float pace = span / float(samples - 1), start = -.5 * span;
  vec4 sum = vec4(0.);
  for (int i = 0; i < samples; ++i) sum += flSample(p + dir * (start + float(i) * pace));
  vec4 smeared = sum / float(samples);
  float blend = clamp(param_blend, 0., 100.) / 100.;
  return lnStraight(smeared + (own - smeared) * blend);
}"#,
    "\0"
);
static TILT_PARAMETERS: Shared<[Parameter; 8]> = Shared([
    spot(c"center", c"Focus Center", 50.0, 55.0),
    angle(c"angle", c"Angle", 0.0, None),
    choice(c"shape", c"Focus Shape", c"Band\nCircle", 2, 0),
    number(c"focus", c"Focus Size", 0.0, 200.0, 12.0, 0.5, Some(c" %"), None),
    number(c"falloff", c"Falloff", 1.0, 200.0, 25.0, 0.5, Some(c" %"), None),
    number(c"blur", c"Blur", 0.0, 200.0, 12.0, 0.5, Some(c" px"), None),
    number(c"saturation", c"Saturation", -100.0, 100.0, 25.0, 1.0, Some(c" %"), None),
    number(c"contrast", c"Contrast", -100.0, 100.0, 10.0, 1.0, Some(c" %"), None),
]);
static TILT_HELP: Shared<[*const c_char; 8]> = Shared([
    c"Where the sharp part is, in percent of the layer (50, 50 is the middle)".as_ptr(),
    c"Which way the sharp band runs: 0 is level".as_ptr(),
    c"Band: a sharp strip across the picture, as a tilted lens makes. Circle: a sharp round patch".as_ptr(),
    c"How wide the sharp part is, as a part of the layer's height: half the band, or the circle's radius".as_ptr(),
    c"How far, past the sharp part, the blur takes to reach its full size, as a part of the layer's height".as_ptr(),
    c"How blurred the picture gets farthest from the sharp part, in layer pixels".as_ptr(),
    c"Brighter colours, as models have (below 0 duller)".as_ptr(),
    c"More contrast, as a model in strong light has (below 0 less)".as_ptr(),
]);

static FLOW_PARAMETERS: Shared<[Parameter; 6]> = Shared([
    number(c"length", c"Length", 0.0, 400.0, 20.0, 0.5, Some(c" px"), None),
    number(c"detail", c"Detail", 0.5, 50.0, 3.0, 0.5, Some(c" px"), None),
    choice(c"flow", c"Flow", c"Along Lines\nAcross Lines", 2, 0),
    angle(c"offset", c"Angle Offset", 0.0, None),
    toggle(c"follow", c"Follow Strength", true, None),
    number(c"blend", c"Blend with Original", 0.0, 100.0, 0.0, 1.0, Some(c" %"), None),
]);
static FLOW_HELP: Shared<[*const c_char; 6]> = Shared([
    c"How far each pixel is smeared, in layer pixels, half each way".as_ptr(),
    c"The size of the lines it follows, in layer pixels: small follows fine strands, large the broad shapes".as_ptr(),
    c"Along Lines: smeared along the picture's lines, like brushed paint. Across Lines: out from them".as_ptr(),
    c"Turns every smear away from its line".as_ptr(),
    c"Smear strong lines the full Length and faint ones less; off, every line the same".as_ptr(),
    c"How much of the picture as it was comes back".as_ptr(),
]);

// ---- places worked out a run at a time ----------------------------------------------------
/// A double for each place of a run.
type Doubles = [f64; RUN];
#[inline(always)]
fn doubles(f: impl Fn(usize) -> f64) -> Doubles {
    let mut out = [0.0f64; RUN];
    for (k, o) in out.iter_mut().enumerate() {
        *o = f(k);
    }
    out
}
/// The whole number at or below each, and how far beyond it that is. (Those far from
/// any picture are held near nought or at the farthest a picture reaches.)
#[inline(always)]
fn whole_and_rest(v: &Doubles) -> ([i32; RUN], Run) {
    let (mut wholes, mut rests) = ([0i32; RUN], [0.0f32; RUN]);
    for k in 0..RUN {
        let v = if v[k] > -1e6 { v[k] } else { -1e6 };
        let v = if v < 1e6 { v } else { 1e6 };
        // SAFETY: within a million either way, and no number became the lowest above.
        let near = unsafe { v.to_int_unchecked::<i32>() };
        let below = near - i32::from(f64::from(near) > v);
        (wholes[k], rests[k]) = (below, (v - f64::from(below)) as f32);
    }
    (wholes, rests)
}
/// The pixel `p` begins with.
/// # Safety
/// None but that of SSE, which is part of x86-64.
#[inline(always)]
unsafe fn pixel(p: &[f32]) -> __m128 {
    let p: &[f32; 4] = p.first_chunk().expect("a pixel");
    _mm_loadu_ps(p.as_ptr())
}

// ---- 360 View ---------------------------------------------------------------------------
// A 360-degree picture seen through a lens turned anywhere in it: Flat Lens,
// Fisheye, Little Planet, or Turned 360 (the layout kept, the sphere turned).
const VW_PAN: usize = 1;
const VW_TILT: usize = 2;
const VW_ROLL: usize = 3;
const VW_FIELD: usize = 4;
const VW_FLAT: i32 = 0;
const VW_FISHEYE: i32 = 1;
const VW_PLANET: i32 = 2;
const VW_TURNED: i32 = 3;
fn view_inert_of(v: &[f32]) -> bool {
    clamp(whole(v, 0, 0), 0, 3) == VW_TURNED
        && value(v, VW_PAN, 0.0) == 0.0
        && value(v, VW_TILT, 0.0) == 0.0
        && value(v, VW_ROLL, 0.0) == 0.0
}
unsafe extern "C" fn view_inert(v: *const f32, n: i32) -> i32 {
    i32::from(view_inert_of(values(v, n)))
}
unsafe extern "C" fn view_process(
    pixels: *mut c_void,
    width: i32,
    height: i32,
    stride: i32,
    v: *const f32,
    n: i32,
    context: *const Context,
) -> i32 {
    let Some((v, context)) = begin(v, n, context) else { return 1 };
    if width <= 0 || height <= 0 || view_inert_of(v) {
        return 0;
    }
    // The box's whole pixels: the 360 picture, and where the view is drawn.
    let area = box_of(&context, width, height);
    let x0 = clamp(trunc_f64_i32((area.x + 1e-6).floor()), 0, width);
    let y0 = clamp(trunc_f64_i32((area.y + 1e-6).floor()), 0, height);
    let x1 = clamp(trunc_f64_i32((area.x + area.w - 1e-6).ceil()), 0, width);
    let y1 = clamp(trunc_f64_i32((area.y + area.h - 1e-6).ceil()), 0, height);
    let (pw, ph) = (x1 - x0, y1 - y0);
    if pw <= 0 || ph <= 0 {
        return 0;
    }
    let kind = clamp(whole(v, 0, 0), 0, 3);
    let to_radians = PI / 180.0;
    let widest = if kind == VW_FLAT { 170.0 } else if kind == VW_PLANET { 350.0 } else { 360.0 };
    let field = clamp(f64::from(value(v, VW_FIELD, 100.0)), 1.0, widest) * to_radians;
    // Whole turns are the same view.
    let pan = (f64::from(value(v, VW_PAN, 0.0)) % 360.0) * to_radians;
    let mut tilt = (f64::from(value(v, VW_TILT, 0.0)) % 360.0) * to_radians;
    let roll = (f64::from(value(v, VW_ROLL, 0.0)) % 360.0) * to_radians;
    if kind == VW_PLANET {
        tilt -= PI / 2.0;
    }
    let (cr, sr, ct, st) = (roll.cos(), roll.sin(), tilt.cos(), tilt.sin());
    let (cp, sp) = (pan.cos(), pan.sin());
    let half_width = f64::from(pw) * 0.5;
    let cx = f64::from(x0) + half_width;
    let cy = f64::from(y0) + f64::from(ph) * 0.5;
    // Flat: the distance to the picture plane; Fisheye: radians a unit of
    // radius; Little Planet: tan of a quarter of the field.
    let lens = if kind == VW_FLAT {
        1.0 / (field / 2.0).tan()
    } else if kind == VW_PLANET {
        (field / 4.0).tan()
    } else {
        field / 2.0
    };
    let rows = Pixels::new(pixels, stride);
    let kept = copy_of(rows, width, height, &context);
    let source = Picture::new(kept.as_slice(), width, height);
    for_rows(&context, ph, #[inline(always)] |begin, end| {
        for j in begin..end {
            // SAFETY: row y0 + j of the layer, this worker's alone.
            let line = unsafe { rows.floats(y0 + j, width as usize * 4) };
            let py = f64::from(y0 + j) + 0.5;
            for (block, line) in line[x0 as usize * 4..x1 as usize * 4].chunks_mut(RUN * 4).enumerate() {
                let first = x0 + (block * RUN) as i32;
                let px: Doubles = doubles(#[inline(always)] |i| f64::from(first + i as i32) + 0.5);
                // The way each pixel looks, the lens's own: x right, y up, z ahead.
                let (mut dx, mut dy, mut dz) = ([0.0f64; RUN], [0.0f64; RUN], [0.0f64; RUN]);
                let mut cover = [1.0f32; RUN];
                if kind == VW_TURNED {
                    let lat = (0.5 - (py - f64::from(y0)) / f64::from(ph)) * PI;
                    let (up, along) = quick::sin_cos(lat);
                    for i in 0..RUN {
                        let lon = ((px[i] - f64::from(x0)) / f64::from(pw) - 0.5) * 2.0 * PI;
                        let (s, c) = quick::sin_cos(lon);
                        (dx[i], dy[i], dz[i]) = (along * s, up, along * c);
                    }
                } else if kind == VW_FLAT {
                    let ny = (py - cy) / half_width;
                    for i in 0..RUN {
                        (dx[i], dy[i], dz[i]) = ((px[i] - cx) / half_width, -ny, lens);
                    }
                } else {
                    let ny = (py - cy) / half_width;
                    let nx = doubles(#[inline(always)] |i| (px[i] - cx) / half_width);
                    let r = doubles(#[inline(always)] |i| (nx[i] * nx[i] + ny * ny).sqrt());
                    let mut theta = doubles(#[inline(always)] |i| r[i] * lens);
                    if kind == VW_FISHEYE {
                        // The rim of a fisheye that shows less than everything, smooth over a pixel.
                        cover = run(#[inline(always)] |i| {
                            let v = (PI - theta[i]) / (lens / half_width) + 0.5;
                            let v = if v < 0.0 { 0.0 } else { v };
                            (if 1.0 < v { 1.0 } else { v }) as f32
                        });
                        theta = doubles(#[inline(always)] |i| if PI < theta[i] { PI } else { theta[i] });
                    } else {
                        theta = doubles(#[inline(always)] |i| 2.0 * quick::atan2(theta[i], 1.0));
                    }
                    for i in 0..RUN {
                        let (s, c) = quick::sin_cos(theta[i]);
                        let there = r[i] > 1e-12;
                        let k = if there { s / if there { r[i] } else { 1.0 } } else { 0.0 };
                        (dx[i], dy[i], dz[i]) = (k * nx[i], -k * ny, c);
                    }
                }
                // Turned about the middle (Roll), tipped up (Tilt), turned round (Pan):
                // where on the sphere that is, read between pixels, round the seam and
                // held at the poles.
                let (mut across, mut down) = ([0.0f64; RUN], [0.0f64; RUN]);
                for i in 0..RUN {
                    let (dx, dy, dz) = (dx[i], dy[i], dz[i]);
                    let (ax, ay, az) = (cr * dx - sr * dy, sr * dx + cr * dy, dz);
                    let (by, bz) = (ct * ay + st * az, -st * ay + ct * az);
                    let (wx, wy, wz) = (cp * ax + sp * bz, by, -sp * ax + cp * bz);
                    let ahead = if wx.abs() + wz.abs() > 1e-12 { wz } else { 1.0 };
                    let aside = if wx.abs() + wz.abs() > 1e-12 { wx } else { 0.0 };
                    let lon = quick::atan2(aside, ahead);
                    let lat = quick::atan2(wy, (wx * wx + wz * wz).sqrt());
                    across[i] = (lon / (2.0 * PI) + 0.5) * f64::from(pw) - 0.5;
                    down[i] = (0.5 - lat / PI) * f64::from(ph) - 0.5;
                }
                let (left, tx) = whole_and_rest(&across);
                let (top, ty) = whole_and_rest(&down);
                for (i, out) in line.chunks_exact_mut(4).enumerate() {
                    // (Both lie within one of the picture: a turn is -PI to PI.)
                    let c0 = if left[i] < 0 { pw - 1 } else { min(left[i], pw - 1) };
                    let c1 = if c0 + 1 >= pw { 0 } else { c0 + 1 };
                    let r0 = clamp(top[i], 0, ph - 1);
                    let r1 = clamp(top[i] + 1, 0, ph - 1);
                    let (a, b) = (source.at(x0 + c0, y0 + r0), source.at(x0 + c1, y0 + r0));
                    let (c, d) = (source.at(x0 + c0, y0 + r1), source.at(x0 + c1, y0 + r1));
                    // SAFETY: a pixel begins at each (`at` holds them to the picture); SSE is part of x86-64.
                    unsafe {
                        let (a, b, c, d) = (pixel(a), pixel(b), pixel(c), pixel(d));
                        let (tx, sx) = (_mm_set1_ps(tx[i]), _mm_set1_ps(1.0 - tx[i]));
                        let upper = _mm_add_ps(_mm_mul_ps(a, sx), _mm_mul_ps(b, tx));
                        let lower = _mm_add_ps(_mm_mul_ps(c, sx), _mm_mul_ps(d, tx));
                        let made = _mm_add_ps(_mm_mul_ps(upper, _mm_set1_ps(1.0 - ty[i])), _mm_mul_ps(lower, _mm_set1_ps(ty[i])));
                        _mm_storeu_ps(out.as_mut_ptr(), _mm_mul_ps(made, _mm_set1_ps(cover[i])));
                    }
                }
            }
        }
    });
    0
}

// ---- Bend -------------------------------------------------------------------------------
// The layer bent like a stalk: the line from Start to End curls into an arc as
// long as it that turns by Bend. Worked backwards from each pixel.
const BD_END: usize = 2;
const BD_BEND: usize = 4;
const BD_BEFORE: usize = 5;
const BD_AFTER: usize = 6;
#[derive(Clone, Copy)]
struct BendLook {
    sx: f64,
    sy: f64,
    ux: f64,
    uy: f64,
    nx: f64,
    ny: f64,
    length: f64,
    turn: f64,
    radius: f64,
    sign: f64,
    // Where the arc ends, and which way it then runs.
    end_x: f64,
    end_y: f64,
    end_cos: f64,
    end_sin: f64,
    before: bool,
    after: bool,
}
/// None where the bend changes nothing: no turn, or the two ends together.
fn bend_look(v: &[f32], area: Area) -> Option<BendLook> {
    let (sx, sy) = spot_at(area, v, 0, 50.0, 100.0);
    let (ex, ey) = spot_at(area, v, BD_END, 50.0, 0.0);
    let (dx, dy) = (ex - sx, ey - sy);
    let bend = clamp(f64::from(value(v, BD_BEND, 30.0)), -360.0, 360.0) * PI / 180.0;
    let length = hypot_c(dx, dy);
    if !(length > 1e-6) || !(bend.abs() > 1e-6) {
        return None;
    }
    let (ux, uy) = (dx / length, dy / length);
    let sign = if bend < 0.0 { -1.0 } else { 1.0 };
    let turn = bend.abs();
    let radius = length / turn;
    let half = (turn * 0.5).sin();
    let (end_cos, end_sin) = (turn.cos(), turn.sin());
    Some(BendLook {
        sx,
        sy,
        ux,
        uy,
        // To the right of the line as it runs from Start to End, on screen.
        nx: -uy,
        ny: ux,
        length,
        turn,
        radius,
        sign,
        end_x: radius * end_sin,
        end_y: 2.0 * radius * half * half,
        end_cos,
        end_sin,
        before: whole(v, BD_BEFORE, 0) == 0,
        after: whole(v, BD_AFTER, 0) == 0,
    })
}
unsafe extern "C" fn bend_inert(v: *const f32, n: i32) -> i32 {
    let v = values(v, n);
    i32::from(
        value(v, BD_BEND, 30.0) == 0.0
            || (value(v, 0, 50.0) == value(v, BD_END, 50.0) && value(v, 1, 100.0) == value(v, BD_END + 1, 0.0)),
    )
}
/// Where the layer's (px, py) goes; None where it is hidden.
fn bend_forward(k: &BendLook, px: f64, py: f64) -> Option<(f64, f64)> {
    let (rx, ry) = (px - k.sx, py - k.sy);
    let a = rx * k.ux + ry * k.uy;
    let b = k.sign * (rx * k.nx + ry * k.ny);
    let r = k.radius;
    let (mut x, mut y) = (a, b);
    if a <= 0.0 {
        if !k.before {
            return None;
        }
    } else if a <= k.length {
        let phi = a / r;
        let half = (phi * 0.5).sin();
        x = (r - b) * phi.sin();
        y = 2.0 * r * half * half + b * phi.cos();
    } else {
        if !k.after {
            return None;
        }
        let along = a - k.length;
        x = k.end_x + along * k.end_cos - b * k.end_sin;
        y = k.end_y + along * k.end_sin + b * k.end_cos;
    }
    Some((k.sx + x * k.ux + k.sign * y * k.nx, k.sy + x * k.uy + k.sign * y * k.ny))
}
/// Where in the layer the result's (px, py) shows, each way it can, front
/// first: found(sx, sy).
#[inline(always)]
fn bend_sources<F: FnMut(f64, f64)>(k: &BendLook, px: f64, py: f64, mut found: F) {
    let (rx, ry) = (px - k.sx, py - k.sy);
    let x = rx * k.ux + ry * k.uy;
    let y = k.sign * (rx * k.nx + ry * k.ny);
    let (r, t) = (k.radius, k.turn);
    let at = |found: &mut F, a: f64, b: f64| {
        found(k.sx + a * k.ux + k.sign * b * k.nx, k.sy + a * k.uy + k.sign * b * k.ny);
    };
    if k.after {
        // Past the end: in the end's frame, turned by the whole bend.
        let (qx, qy) = (x - k.end_x, y - k.end_y);
        let along = qx * k.end_cos + qy * k.end_sin;
        let across = qy * k.end_cos - qx * k.end_sin;
        if along > 0.0 {
            at(&mut found, k.length + along, across);
        }
    }
    // Round the arc's centre, (0, R): the near side R - rho from the line, the far side R + rho.
    let from_centre = r - y;
    let rho = (x * x + from_centre * from_centre).sqrt();
    let mut psi = x.atan2(from_centre);
    if psi < 0.0 {
        psi += 2.0 * PI;
    }
    if psi <= t {
        at(&mut found, psi * r, (y * (2.0 * r - y) - x * x) / (r + rho));
    }
    let mut far = psi + PI;
    if far >= 2.0 * PI {
        far -= 2.0 * PI;
    }
    if far <= t {
        at(&mut found, far * r, r + rho);
    }
    if k.before && x <= 0.0 {
        found(px, py);
    }
}
/// Room for the bent layer: where a grid over the box goes, and a margin for
/// the arcs between its points.
unsafe extern "C" fn bend_reach_with_data(v: *const f32, n: i32, _scale: f64, context: *const Context) -> f64 {
    let Some(context) = Context::read(context) else { return 0.0 };
    if !(context.box_width > 0.0 && context.box_height > 0.0) {
        return 0.0;
    }
    let area = Area { x: context.box_x, y: context.box_y, w: context.box_width, h: context.box_height };
    let Some(k) = bend_look(values(v, n), area) else { return 0.0 };
    let (mut low_x, mut high_x, mut low_y, mut high_y) = (area.x, area.x + area.w, area.y, area.y + area.h);
    const STEPS: i32 = 4;
    for j in 0..=STEPS {
        for i in 0..=STEPS {
            let at_x = area.x + area.w * f64::from(i) / f64::from(STEPS);
            let at_y = area.y + area.h * f64::from(j) / f64::from(STEPS);
            let Some((qx, qy)) = bend_forward(&k, at_x, at_y) else { continue };
            low_x = min(low_x, qx);
            high_x = max(high_x, qx);
            low_y = min(low_y, qy);
            high_y = max(high_y, qy);
        }
    }
    let most = max(max(max(area.x - low_x, high_x - area.x - area.w), area.y - low_y), high_y - area.y - area.h);
    if !(most > 0.0) {
        return 0.0;
    }
    let margin = 8.0 + 0.02 * max(high_x - low_x, high_y - low_y);
    (min(most + margin, 16384.0) / 32.0).ceil() * 32.0
}
unsafe extern "C" fn bend_process(
    pixels: *mut c_void,
    width: i32,
    height: i32,
    stride: i32,
    v: *const f32,
    n: i32,
    context: *const Context,
) -> i32 {
    let Some((v, context)) = begin(v, n, context) else { return 1 };
    if width <= 0 || height <= 0 {
        return 0;
    }
    let Some(k) = bend_look(v, box_of(&context, width, height)) else { return 0 };
    let rows = Pixels::new(pixels, stride);
    let kept = copy_of(rows, width, height, &context);
    let source = Picture::new(kept.as_slice(), width, height);
    each_row(rows, width, height, &context, #[inline(always)] |y, d| {
        for (x, o) in (0..width).zip(d.chunks_exact_mut(4)) {
            let mut made = [0.0f32; 4];
            let mut through = 1.0f32;
            bend_sources(&k, f64::from(x) + 0.5, f64::from(y) + 0.5, #[inline(always)] |sx, sy| {
                if !(through > 0.0) {
                    return;
                }
                let mut c = [0.0f32; 4];
                // SAFETY: SSE is part of x86-64; four floats written.
                unsafe { _mm_storeu_ps(c.as_mut_ptr(), source.sample(sx, sy, false)) };
                for i in 0..4 {
                    made[i] += through * c[i];
                }
                through *= 1.0 - c[3];
            });
            o.copy_from_slice(&made);
        }
    });
    0
}
static VIEW_PARAMETERS: Shared<[Parameter; 5]> = Shared([
    choice(c"view", c"View", c"Flat Lens\nFisheye\nLittle Planet\nTurned 360", 4, 0),
    angle(c"pan", c"Pan", 0.0, None),
    angle(c"tilt", c"Tilt", 0.0, None),
    angle(c"roll", c"Roll", 0.0, None),
    number(c"field", c"Field of View", 1.0, 360.0, 100.0, 1.0, Some(c"°"), None),
]);
static VIEW_HELP: Shared<[*const c_char; 5]> = Shared([
    c"Flat Lens: an ordinary camera's view into the 360 picture; Fisheye: the view bent round, up to all of it; Little Planet: the ground curled into a small world; Turned 360: the 360 picture kept and the sphere turned, to level a horizon".as_ptr(),
    c"Which way the view looks round the horizon; keyed through whole turns, a little planet spins".as_ptr(),
    c"How far the view looks up, or down below 0; for Little Planet, away from straight down (180 looks straight up)".as_ptr(),
    c"How far the view turns about its own middle".as_ptr(),
    c"How much of the sphere the layer's width shows, in degrees: about 100 for a wide shot, 50 for a close one, 240 to 320 for a little planet".as_ptr(),
]);
const VIEW_SHADER: &str = concat!(
    lens_glsl!(),
    r#"
vec4 vwTexel(int x, int y, int x0, int y0, int pw, int ph) {
  x -= pw * int(floor(float(x) / float(pw)));
  y = clamp(y, 0, ph - 1);
  vec4 t = wavyPixel(ivec2(x0 + x, y0 + y));
  return vec4(t.rgb * t.a, t.a);
}
vec4 wavyEffect(vec4 v, vec2 p, vec2 s) {
  int kind = clamp(param_view, 0, 3);
  if (kind == 3 && param_pan == 0. && param_tilt == 0. && param_roll == 0.) return v;
  vec4 b = lnBox(s);
  int W = int(s.x), H = int(s.y);
  int x0 = clamp(int(floor(b.x + 1e-6)), 0, W), y0 = clamp(int(floor(b.y + 1e-6)), 0, H);
  int x1 = clamp(int(ceil(b.x + b.z - 1e-6)), 0, W), y1 = clamp(int(ceil(b.y + b.w - 1e-6)), 0, H);
  int pw = x1 - x0, ph = y1 - y0;
  ivec2 at = ivec2(p);
  if (pw <= 0 || ph <= 0 || at.x < x0 || at.x >= x1 || at.y < y0 || at.y >= y1) return v;
  float pi = 3.14159265358979, toRadians = pi / 180.;
  float field = clamp(param_field, 1., kind == 0 ? 170. : kind == 2 ? 350. : 360.) * toRadians;
  float pan = mod(param_pan, 360.) * toRadians, tilt = mod(param_tilt, 360.) * toRadians;
  float roll = mod(param_roll, 360.) * toRadians;
  if (kind == 2) tilt -= pi / 2.;
  float halfWidth = float(pw) * .5;
  vec2 c = vec2(float(x0) + halfWidth, float(y0) + float(ph) * .5);
  float lens = kind == 0 ? 1. / tan(field / 2.) : kind == 2 ? tan(field / 4.) : field / 2.;
  vec3 d;
  float cover = 1.;
  if (kind == 3) {
    float lon = ((p.x - float(x0)) / float(pw) - .5) * 2. * pi, lat = (.5 - (p.y - float(y0)) / float(ph)) * pi;
    d = vec3(cos(lat) * sin(lon), sin(lat), cos(lat) * cos(lon));
  } else {
    vec2 q = (p - c) / halfWidth;
    if (kind == 0) {
      d = vec3(q.x, -q.y, lens);
    } else {
      float r = length(q);
      float theta = kind == 1 ? r * lens : 2. * atan(r * lens);
      if (kind == 1) {
        cover = clamp((pi - theta) / (lens / halfWidth) + .5, 0., 1.);
        theta = min(theta, pi);
      }
      float k = r > 1e-12 ? sin(theta) / r : 0.;
      d = vec3(k * q.x, -k * q.y, cos(theta));
    }
  }
  float cr = cos(roll), sr = sin(roll), ct = cos(tilt), st = sin(tilt), cp = cos(pan), sp = sin(pan);
  vec3 a1 = vec3(cr * d.x - sr * d.y, sr * d.x + cr * d.y, d.z);
  vec3 b1 = vec3(a1.x, ct * a1.y + st * a1.z, -st * a1.y + ct * a1.z);
  vec3 w = vec3(cp * b1.x + sp * b1.z, b1.y, -sp * b1.x + cp * b1.z);
  float lon = abs(w.x) + abs(w.z) > 1e-12 ? atan(w.x, w.z) : 0.;
  float lat = asin(clamp(w.y / length(w), -1., 1.));
  vec2 q2 = vec2((lon / (2. * pi) + .5) * float(pw) - .5, (.5 - lat / pi) * float(ph) - .5);
  vec2 f = floor(q2);
  int c0 = int(f.x), r0 = int(f.y);
  vec2 t = q2 - f;
  vec4 o = (vwTexel(c0, r0, x0, y0, pw, ph) * (1. - t.x) + vwTexel(c0 + 1, r0, x0, y0, pw, ph) * t.x) * (1. - t.y) +
           (vwTexel(c0, r0 + 1, x0, y0, pw, ph) * (1. - t.x) + vwTexel(c0 + 1, r0 + 1, x0, y0, pw, ph) * t.x) * t.y;
  return lnStraight(o * cover);
}"#,
    "\0"
);

static BEND_PARAMETERS: Shared<[Parameter; 5]> = Shared([
    spot(c"start", c"Start", 50.0, 100.0),
    spot(c"end", c"End", 50.0, 0.0),
    angle(c"bend", c"Bend", 30.0, None),
    choice(c"before", c"Before Start", c"Keep\nHide", 2, 0),
    choice(c"after", c"Past End", c"Carry On\nHide", 2, 0),
]);
static BEND_HELP: Shared<[*const c_char; 5]> = Shared([
    c"Where the bend begins, in percent of the layer (50, 100 is the middle of its bottom edge)".as_ptr(),
    c"Where the bend ends: the line from Start to here curls into an arc as long as it".as_ptr(),
    c"How far the arc turns between Start and End: above nought towards the right of the line as it runs from Start, below nought towards its left".as_ptr(),
    c"Keep: the layer before Start stays where it is. Hide: only the bent part and what follows it show".as_ptr(),
    c"Carry On: the layer past End carries straight on the way the bend leaves it. Hide: it is cut off at End".as_ptr(),
]);
const BEND_SHADER: &str = concat!(
    lens_glsl!(),
    r#"
vec4 bdOver(vec4 made, inout float through, vec2 q) {
  vec4 t = lnSample(q, false);
  made += through * t;
  through *= 1. - t.a;
  return made;
}
vec4 wavyEffect(vec4 v, vec2 p, vec2 s) {
  vec4 bx = lnBox(s);
  vec2 st = lnSpot(param_start, bx), en = lnSpot(param_end, bx), d = en - st;
  float len = sqrt(d.x * d.x + d.y * d.y), bend = clamp(param_bend, -360., 360.) * 0.017453292519943295;
  if (!(len > 1e-6) || !(abs(bend) > 1e-6)) return v;
  vec2 u = d / len, nn = vec2(-u.y, u.x);
  float sg = bend < 0. ? -1. : 1., T = abs(bend), R = len / T;
  vec2 r = p - st;
  float x = dot(r, u), y = sg * dot(r, nn);
  vec4 made = vec4(0.);
  float through = 1.;
  if (param_after == 0) {
    float hs = sin(T * .5), c = cos(T), sn = sin(T);
    float qx = x - R * sn, qy = y - 2. * R * hs * hs;
    float along = qx * c + qy * sn, across = qy * c - qx * sn;
    if (along > 0.) made = bdOver(made, through, st + (len + along) * u + sg * across * nn);
  }
  float fromCentre = R - y, rho = sqrt(x * x + fromCentre * fromCentre);
  float psi = atan(x, fromCentre);
  if (psi < 0.) psi += 6.283185307179586;
  if (psi <= T) made = bdOver(made, through, st + psi * R * u + sg * ((y * (2. * R - y) - x * x) / (R + rho)) * nn);
  float far = psi + 3.141592653589793;
  if (far >= 6.283185307179586) far -= 6.283185307179586;
  if (far <= T) made = bdOver(made, through, st + far * R * u + sg * (R + rho) * nn);
  if (param_before == 0 && x <= 0.) made = bdOver(made, through, p);
  return lnStraight(made);
}"#,
    "\0"
);

// ---- Transform --------------------------------------------------------------------------
// The layer moved, scaled, leant and turned as one piece, after the effects
// above it have had their say. Worked backwards from each pixel of the result;
// shrunk below about three quarters, a pixel averages a small grid of reads.
const TF_POSITION: usize = 2;
const TF_SCALE: usize = 4;
const TF_WIDTH: usize = 5;
const TF_HEIGHT: usize = 6;
const TF_SKEW: usize = 7;
const TF_SKEW_AXIS: usize = 8;
const TF_ROTATION: usize = 9;
const TF_OPACITY: usize = 10;
const TF_MIRROR: usize = 11;
#[derive(Clone, Copy)]
struct TransformLook {
    // Anchor Point and Position, in raster pixels.
    ax: f64,
    ay: f64,
    px: f64,
    py: f64,
    /// The result about Position back to the layer about its anchor.
    back: [f64; 4],
    /// And the other way.
    m: [f64; 4],
    /// Reads a pixel of the result takes, across and down.
    across: i32,
    down: i32,
    opacity: f32,
    /// False: scaled to nothing, so nothing shows.
    ok: bool,
}
/// GLSL's mod(), so a turn reads the same here as on the card.
fn turn_of(degrees: f64) -> f64 {
    (degrees - 360.0 * (degrees / 360.0).floor()) * PI / 180.0
}
fn transform_look(v: &[f32], area: Area) -> TransformLook {
    let (ax, ay) = spot_at(area, v, 0, 50.0, 50.0);
    let (px, py) = spot_at(area, v, TF_POSITION, 50.0, 50.0);
    let mut t = TransformLook {
        ax,
        ay,
        px,
        py,
        back: [1.0, 0.0, 0.0, 1.0],
        m: [1.0, 0.0, 0.0, 1.0],
        across: 1,
        down: 1,
        opacity: 1.0,
        ok: false,
    };
    let percent = |index: usize| clamp(f64::from(value(v, index, 100.0)), -1000.0, 1000.0) / 100.0;
    let scale = percent(TF_SCALE);
    let sx = scale * percent(TF_WIDTH);
    let sy = scale * percent(TF_HEIGHT);
    let lean = (clamp(f64::from(value(v, TF_SKEW, 0.0)), -85.0, 85.0) * PI / 180.0).tan();
    let axis = turn_of(f64::from(value(v, TF_SKEW_AXIS, 0.0)));
    let turn = turn_of(f64::from(value(v, TF_ROTATION, 0.0)));
    t.opacity = clamp(value(v, TF_OPACITY, 100.0), 0.0, 100.0) / 100.0;
    // Leaning slides each point along the axis by the lean times how far it is
    // across it: K = 1 - lean u n', u along the axis, n across it.
    let (ux, uy) = (axis.cos(), axis.sin());
    let (nx, ny) = (-uy, ux);
    let (k0, k1, k2, k3) = (1.0 - lean * ux * nx, -lean * ux * ny, -lean * uy * nx, 1.0 - lean * uy * ny);
    let (a0, a1, a2, a3) = (k0 * sx, k1 * sy, k2 * sx, k3 * sy);
    // Then the turn, clockwise on screen where y runs down.
    let (c, s) = (turn.cos(), turn.sin());
    t.m = [c * a0 - s * a2, c * a1 - s * a3, s * a0 + c * a2, s * a1 + c * a3];
    let det = t.m[0] * t.m[3] - t.m[1] * t.m[2];
    if !det.is_finite() || !(det.abs() > 1e-9) {
        return t;
    }
    t.back = [t.m[3] / det, -t.m[1] / det, -t.m[2] / det, t.m[0] / det];
    // A step across the result is (back0, back2) in the layer, a step down (back1, back3).
    t.across = clamp(trunc_f64_i32((hypot_c(t.back[0], t.back[2]) - 0.3).ceil()), 1, 4);
    t.down = clamp(trunc_f64_i32((hypot_c(t.back[1], t.back[3]) - 0.3).ceil()), 1, 4);
    t.ok = true;
    t
}
fn transform_inert_of(v: &[f32]) -> bool {
    value(v, 0, 50.0) == value(v, TF_POSITION, 50.0)
        && value(v, 1, 50.0) == value(v, TF_POSITION + 1, 50.0)
        && value(v, TF_SCALE, 100.0) == 100.0
        && value(v, TF_WIDTH, 100.0) == 100.0
        && value(v, TF_HEIGHT, 100.0) == 100.0
        && value(v, TF_SKEW, 0.0) == 0.0
        && value(v, TF_ROTATION, 0.0) == 0.0
        && value(v, TF_OPACITY, 100.0) == 100.0
}
unsafe extern "C" fn transform_inert(v: *const f32, n: i32) -> i32 {
    i32::from(transform_inert_of(values(v, n)))
}
/// Room where the moved layer's corners go.
unsafe extern "C" fn transform_reach_with_data(v: *const f32, n: i32, _scale: f64, context: *const Context) -> f64 {
    let Some(context) = Context::read(context) else { return 0.0 };
    let v = values(v, n);
    if !(context.box_width > 0.0 && context.box_height > 0.0) || transform_inert_of(v) {
        return 0.0;
    }
    // Mirrored, the layer fills its own box and needs no room beyond it.
    if value(v, TF_MIRROR, 0.0) > 0.5 {
        return 0.0;
    }
    let area = Area { x: context.box_x, y: context.box_y, w: context.box_width, h: context.box_height };
    let t = transform_look(v, area);
    if !t.ok {
        return 0.0;
    }
    let mut most = 0.0f64;
    for cx in [area.x, area.x + area.w] {
        for cy in [area.y, area.y + area.h] {
            let (dx, dy) = (cx - t.ax, cy - t.ay);
            let x = t.px + t.m[0] * dx + t.m[1] * dy;
            let y = t.py + t.m[2] * dx + t.m[3] * dy;
            for far in [area.x - x, x - area.x - area.w, area.y - y, y - area.y - area.h] {
                most = max(most, far);
            }
        }
    }
    if !(most > 0.0) {
        return 0.0;
    }
    (min(most + 2.0, 16384.0) / 32.0).ceil() * 32.0
}
/// The part of the layer that lands on the picture; its box alone where the layer is
/// mirrored about its edges.
unsafe extern "C" fn transform_reads_beneath(v: *const f32, n: i32, _scale: f64, context: *const Context) -> f64 {
    let v = values(v, n);
    let Some(context) = Context::read(context) else { return f64::INFINITY };
    let t = transform_look(v, box_of(&context, 0, 0));
    if value(v, TF_MIRROR, 0.0) > 0.5 || !t.ok || !(t.opacity > 0.0) {
        return 0.0;
    }
    wavy_sdk::past_the_picture(&context, |x, y| {
        let (dx, dy) = (x - t.px, y - t.py);
        (t.ax + t.back[0] * dx + t.back[1] * dy, t.ay + t.back[2] * dx + t.back[3] * dy)
    })
}
unsafe extern "C" fn transform_process(
    pixels: *mut c_void,
    width: i32,
    height: i32,
    stride: i32,
    v: *const f32,
    n: i32,
    context: *const Context,
) -> i32 {
    let Some((v, context)) = begin(v, n, context) else { return 1 };
    if width <= 0 || height <= 0 || transform_inert_of(v) {
        return 0;
    }
    let area = box_of(&context, width, height);
    let t = transform_look(v, area);
    let rows = Pixels::new(pixels, stride);
    if !t.ok || !(t.opacity > 0.0) {
        each_row(rows, width, height, &context, #[inline(always)] |_, d| {
            for o in d.iter_mut() {
                *o = 0.0;
            }
        });
        return 0;
    }
    let kept = copy_of(rows, width, height, &context);
    let source = Picture::new(kept.as_slice(), width, height);
    let share = t.opacity / (t.across * t.down) as f32;
    // Mirror Edges: a read beyond the layer's box finds the layer mirrored about
    // its edges, kept half a pixel inside.
    let mirror = value(v, TF_MIRROR, 0.0) > 0.5;
    let fold = |q: f64, start: f64, size: f64| {
        if !(size > 0.0) {
            return start;
        }
        let period = 2.0 * size;
        let mut m = (q - start) - period * ((q - start) / period).floor();
        if m >= size {
            m = period - m;
        }
        start + clamp(m, 0.5, max(0.5, size - 0.5))
    };
    // A pixel's reads lie within this much of where its centre reads.
    let spread_x = (t.back[0].abs() + t.back[1].abs()) * 0.5 + 1.0;
    let spread_y = (t.back[2].abs() + t.back[3].abs()) * 0.5 + 1.0;
    each_row(rows, width, height, &context, #[inline(always)] |y, d| {
        // Along a row a centre's read moves in a straight line: only where it
        // comes near the raster can anything show, and the rest is clear.
        let (mut low, mut high) = (0.0f64, f64::from(width));
        let centre_y = f64::from(y) + 0.5 - t.py;
        let mut within = |base: f64, slope: f64, least: f64, most: f64| {
            if slope == 0.0 {
                if !(base >= least && base <= most) {
                    low = 1.0;
                    high = 0.0;
                }
                return;
            }
            let (mut a, mut b) = ((least - base) / slope, (most - base) / slope);
            if a > b {
                std::mem::swap(&mut a, &mut b);
            }
            low = max(low, a - 0.5 + t.px);
            high = min(high, b - 0.5 + t.px);
        };
        within(t.ax + t.back[1] * centre_y, t.back[0], -spread_x, f64::from(width) + spread_x);
        within(t.ay + t.back[3] * centre_y, t.back[2], -spread_y, f64::from(height) + spread_y);
        let (mut from, mut to) = (width, width);
        if mirror {
            from = 0;
        } else if low <= high {
            let (first, last) = (low.floor() - 1.0, high.ceil() + 2.0);
            from = if first <= 0.0 {
                0
            } else if first >= f64::from(width) {
                width
            } else {
                first as i32
            };
            to = if last <= f64::from(from) {
                from
            } else if last >= f64::from(width) {
                width
            } else {
                last as i32
            };
        }
        for o in d[..from as usize * 4].iter_mut() {
            *o = 0.0;
        }
        for o in d[to as usize * 4..].iter_mut() {
            *o = 0.0;
        }
        for x in from..to {
            // SAFETY: SSE is part of x86-64; four floats written.
            unsafe {
                let mut sum = _mm_setzero_ps();
                for j in 0..t.down {
                    let oy = f64::from(y) + (f64::from(j) + 0.5) / f64::from(t.down) - t.py;
                    for i in 0..t.across {
                        let ox = f64::from(x) + (f64::from(i) + 0.5) / f64::from(t.across) - t.px;
                        let mut read_x = t.ax + t.back[0] * ox + t.back[1] * oy;
                        let mut read_y = t.ay + t.back[2] * ox + t.back[3] * oy;
                        if mirror {
                            read_x = fold(read_x, area.x, area.w);
                            read_y = fold(read_y, area.y, area.h);
                        }
                        sum = _mm_add_ps(sum, source.sample(read_x, read_y, mirror));
                    }
                }
                _mm_storeu_ps(d.as_mut_ptr().add(x as usize * 4), _mm_mul_ps(sum, _mm_set1_ps(share)));
            }
        }
    });
    0
}
static TRANSFORM_PARAMETERS: Shared<[Parameter; 10]> = Shared([
    spot(c"anchor", c"Anchor Point", 50.0, 50.0),
    spot(c"position", c"Position", 50.0, 50.0),
    number(c"scale", c"Scale", -1000.0, 1000.0, 100.0, 1.0, Some(c" %"), None),
    number(c"width", c"Width", -1000.0, 1000.0, 100.0, 1.0, Some(c" %"), None),
    number(c"height", c"Height", -1000.0, 1000.0, 100.0, 1.0, Some(c" %"), None),
    number(c"skew", c"Skew", -85.0, 85.0, 0.0, 0.1, Some(c"°"), None),
    angle(c"skewAxis", c"Skew Axis", 0.0, None),
    angle(c"rotation", c"Rotation", 0.0, None),
    number(c"opacity", c"Opacity", 0.0, 100.0, 100.0, 1.0, Some(c" %"), None),
    toggle(c"mirror", c"Mirror Edges", false, None),
]);
static TRANSFORM_HELP: Shared<[*const c_char; 10]> = Shared([
    c"The point on the layer that is moved to Position and that the layer scales, leans and turns about, in percent of the layer (50, 50 is its middle)".as_ptr(),
    c"Where the Anchor Point goes, in percent of the layer: away from the Anchor Point, the layer moves".as_ptr(),
    c"How large the layer is drawn; below nought it is flipped over as well".as_ptr(),
    c"How wide the layer is drawn, times Scale: with Height, a squash or a stretch".as_ptr(),
    c"How tall the layer is drawn, times Scale".as_ptr(),
    c"How far the layer leans, along the Skew Axis".as_ptr(),
    c"Which way the layer leans: at 0 its top and bottom slide sideways, at 90 its sides slide up and down".as_ptr(),
    c"How far the layer turns round the Anchor Point, clockwise".as_ptr(),
    c"How much of the layer shows".as_ptr(),
    c"What shows beyond the layer's edges once it is moved, shrunk or turned: the layer mirrored about them, so its box stays full -- a whip, a zoom or a spin carried across a cut".as_ptr(),
]);
const TRANSFORM_SHADER: &str = concat!(
    lens_glsl!(),
    r#"
float tfTurn(float d) { return mod(d, 360.) * 0.017453292519943295; }
float tfFold(float q, float start, float size) {
  if (!(size > 0.)) return start;
  float m = mod(q - start, 2. * size);
  if (m >= size) m = 2. * size - m;
  return start + clamp(m, .5, max(.5, size - .5));
}
vec4 wavyEffect(vec4 v, vec2 p, vec2 s) {
  vec4 bx = lnBox(s);
  bool mirror = param_mirror;
  vec2 an = lnSpot(param_anchor, bx), po = lnSpot(param_position, bx);
  float sc = clamp(param_scale, -1000., 1000.) / 100.;
  float sx = sc * (clamp(param_width, -1000., 1000.) / 100.), sy = sc * (clamp(param_height, -1000., 1000.) / 100.);
  float lean = tan(clamp(param_skew, -85., 85.) * 0.017453292519943295);
  float axis = tfTurn(param_skewAxis), turn = tfTurn(param_rotation);
  float op = clamp(param_opacity, 0., 100.) / 100.;
  float ux = cos(axis), uy = sin(axis), nx = -uy, ny = ux;
  float k0 = 1. - lean * ux * nx, k1 = -lean * ux * ny, k2 = -lean * uy * nx, k3 = 1. - lean * uy * ny;
  float a0 = k0 * sx, a1 = k1 * sy, a2 = k2 * sx, a3 = k3 * sy;
  float c = cos(turn), sn = sin(turn);
  float m0 = c * a0 - sn * a2, m1 = c * a1 - sn * a3, m2 = sn * a0 + c * a2, m3 = sn * a1 + c * a3;
  float det = m0 * m3 - m1 * m2;
  if (!(abs(det) > 1e-9) || !(op > 0.)) return vec4(0.);
  float b0 = m3 / det, b1 = -m1 / det, b2 = -m2 / det, b3 = m0 / det;
  int across = clamp(int(ceil(sqrt(b0 * b0 + b2 * b2) - .3)), 1, 4);
  int down = clamp(int(ceil(sqrt(b1 * b1 + b3 * b3) - .3)), 1, 4);
  vec2 o = p - po, q = an + vec2(b0 * o.x + b1 * o.y, b2 * o.x + b3 * o.y);
  vec2 spread = vec2(abs(b0) + abs(b1), abs(b2) + abs(b3)) * .5 + 1.;
  if (!mirror && (q.x < -spread.x || q.y < -spread.y || q.x > sourceSize.x + spread.x || q.y > sourceSize.y + spread.y))
    return vec4(0.);
  vec2 cell = floor(p);
  vec4 sum = vec4(0.);
  for (int j = 0; j < down; ++j) {
    float oy = cell.y + (float(j) + .5) / float(down) - po.y;
    for (int i = 0; i < across; ++i) {
      float ox = cell.x + (float(i) + .5) / float(across) - po.x;
      vec2 r = an + vec2(b0 * ox + b1 * oy, b2 * ox + b3 * oy);
      if (mirror) r = vec2(tfFold(r.x, bx.x, bx.z), tfFold(r.y, bx.y, bx.w));
      sum += lnSample(r, mirror);
    }
  }
  return lnStraight(sum * (op / float(across * down)));
}"#,
    "\0"
);

// ---- Grid Warp ---------------------------------------------------------------------------
// The layer as a rubber sheet pinned at sixteen points, four rows of four:
// how far each point moved is carried across the sheet by Catmull-Rom curves.
// Worked backwards from each pixel by Newton's method; a sheet folded over
// itself is drawn forwards instead, on the CPU.
const GW_STRENGTH: usize = 32;
const GW_SHOW_GRID: usize = 33;
/// Where the points start, in percent of the box.
const GW_HOME: [f32; 4] = [0.0, 33.333, 66.667, 100.0];
struct GridWarp {
    /// How far each point moved, in raster pixels, with a row and a column
    /// more all round that carry the grid's edges straight on.
    ex: [[f64; 6]; 6],
    ey: [[f64; 6]; 6],
    /// The same as each of the nine cells' polynomial in its own (across,
    /// down), c[4 * power down + power across].
    cx: [[f64; 16]; 9],
    cy: [[f64; 16]; 9],
    // The box's corner, and grid steps per raster pixel.
    ox: f64,
    oy: f64,
    kx: f64,
    ky: f64,
    /// No displacement is larger than this, along either axis.
    bound: f64,
}
fn gw_still(v: &[f32]) -> bool {
    if value(v, GW_STRENGTH, 100.0) == 0.0 {
        return true;
    }
    for i in 0..16 {
        if value(v, 2 * i, GW_HOME[i % 4]) != GW_HOME[i % 4] || value(v, 2 * i + 1, GW_HOME[i / 4]) != GW_HOME[i / 4] {
            return false;
        }
    }
    true
}
fn gw_inert_of(v: &[f32]) -> bool {
    whole(v, GW_SHOW_GRID, 0) == 0 && gw_still(v)
}
unsafe extern "C" fn gw_inert(v: *const f32, n: i32) -> i32 {
    i32::from(gw_inert_of(values(v, n)))
}
fn gw_from(v: &[f32], area: Area) -> GridWarp {
    let mut g = GridWarp {
        ex: [[0.0; 6]; 6],
        ey: [[0.0; 6]; 6],
        cx: [[0.0; 16]; 9],
        cy: [[0.0; 16]; 9],
        ox: 0.0,
        oy: 0.0,
        kx: 0.0,
        ky: 0.0,
        bound: 0.0,
    };
    let k = clamp(f64::from(value(v, GW_STRENGTH, 100.0)), -200.0, 200.0) / 100.0;
    for r in 0..4 {
        for c in 0..4 {
            let at = 2 * (r * 4 + c);
            let px = clamp(f64::from(value(v, at, GW_HOME[c])), -SPOT_LIMIT, SPOT_LIMIT);
            let py = clamp(f64::from(value(v, at + 1, GW_HOME[r])), -SPOT_LIMIT, SPOT_LIMIT);
            g.ex[r + 1][c + 1] = (px - f64::from(GW_HOME[c])) / 100.0 * area.w * k;
            g.ey[r + 1][c + 1] = (py - f64::from(GW_HOME[r])) / 100.0 * area.h * k;
        }
    }
    for e in [&mut g.ex, &mut g.ey] {
        for r in 1..5 {
            e[r][0] = 2.0 * e[r][1] - e[r][2];
            e[r][5] = 2.0 * e[r][4] - e[r][3];
        }
        for c in 0..6 {
            e[0][c] = 2.0 * e[1][c] - e[2][c];
            e[5][c] = 2.0 * e[4][c] - e[3][c];
        }
    }
    // The curve's weights by powers of t: row p holds t^p's share of each point.
    const M: [[f64; 4]; 4] = [[0.0, 1.0, 0.0, 0.0], [-0.5, 0.0, 0.5, 0.0], [1.0, -2.5, 2.0, -0.5], [-0.5, 1.5, -1.5, 0.5]];
    for ri in 0..3 {
        for ci in 0..3 {
            for axis in 0..2 {
                let e = if axis != 0 { &g.ey } else { &g.ex };
                let mut t = [[0.0f64; 4]; 4];
                for p in 0..4 {
                    for i in 0..4 {
                        let mut sum = 0.0;
                        for j in 0..4 {
                            sum += M[p][j] * e[ri + j][ci + i];
                        }
                        t[p][i] = sum;
                    }
                }
                let c = if axis != 0 { &mut g.cy[ri * 3 + ci] } else { &mut g.cx[ri * 3 + ci] };
                for p in 0..4 {
                    for q in 0..4 {
                        let mut sum = 0.0;
                        for i in 0..4 {
                            sum += t[p][i] * M[q][i];
                        }
                        c[4 * p + q] = sum;
                    }
                }
            }
        }
    }
    g.ox = area.x;
    g.oy = area.y;
    g.kx = 3.0 / area.w;
    g.ky = 3.0 / area.h;
    let mut most = 0.0f64;
    for r in 0..6 {
        for c in 0..6 {
            most = max(most, max(g.ex[r][c].abs(), g.ey[r][c].abs()));
        }
    }
    g.bound = 1.5625 * most;
    g
}
/// The displacement at a place on the layer, and its slopes: (xx, xy) how it
/// changes along x, (yx, yy) along y.
#[derive(Clone, Copy, Default)]
struct GwAt {
    dx: f64,
    dy: f64,
    xx: f64,
    xy: f64,
    yx: f64,
    yy: f64,
}
#[inline(always)]
fn gw_at(g: &GridWarp, sx: f64, sy: f64) -> GwAt {
    let mut a = (sx - g.ox) * g.kx;
    let mut b = (sy - g.oy) * g.ky;
    let in_a = a >= 0.0 && a <= 3.0;
    let in_b = b >= 0.0 && b <= 3.0;
    a = clamp(a, 0.0, 3.0);
    b = clamp(b, 0.0, 3.0);
    let ci = max(min(trunc_f64_i32(a), 2), 0);
    let ri = max(min(trunc_f64_i32(b), 2), 0);
    let (u, w) = (a - f64::from(ci), b - f64::from(ri));
    let cx = &g.cx[(ri * 3 + ci) as usize];
    let cy = &g.cy[(ri * 3 + ci) as usize];
    // Each power down's polynomial across, and its slope across.
    let (mut rx, mut ry, mut lx, mut ly) = ([0.0f64; 4], [0.0f64; 4], [0.0f64; 4], [0.0f64; 4]);
    for p in 0..4 {
        let x = &cx[4 * p..4 * p + 4];
        let y = &cy[4 * p..4 * p + 4];
        rx[p] = x[0] + u * (x[1] + u * (x[2] + u * x[3]));
        ry[p] = y[0] + u * (y[1] + u * (y[2] + u * y[3]));
        lx[p] = x[1] + u * (2.0 * x[2] + u * 3.0 * x[3]);
        ly[p] = y[1] + u * (2.0 * y[2] + u * 3.0 * y[3]);
    }
    let mut o = GwAt {
        dx: rx[0] + w * (rx[1] + w * (rx[2] + w * rx[3])),
        dy: ry[0] + w * (ry[1] + w * (ry[2] + w * ry[3])),
        xx: lx[0] + w * (lx[1] + w * (lx[2] + w * lx[3])),
        xy: ly[0] + w * (ly[1] + w * (ly[2] + w * ly[3])),
        yx: rx[1] + w * (2.0 * rx[2] + w * 3.0 * rx[3]),
        yy: ry[1] + w * (2.0 * ry[2] + w * 3.0 * ry[3]),
    };
    // Beyond the grid the sheet moves as its edge does.
    let fx = if in_a { g.kx } else { 0.0 };
    let fy = if in_b { g.ky } else { 0.0 };
    o.xx *= fx;
    o.xy *= fx;
    o.yx *= fy;
    o.yy *= fy;
    o
}
/// Whether the sheet lies over itself anywhere (or all but).
fn gw_folded(g: &GridWarp) -> bool {
    for j in 0..=72 {
        for i in 0..=72 {
            let at = gw_at(g, g.ox + f64::from(i) / 24.0 / g.kx, g.oy + f64::from(j) / 24.0 / g.ky);
            if (1.0 + at.xx) * (1.0 + at.yy) - at.yx * at.xy < 0.05 {
                return true;
            }
        }
    }
    false
}
/// The place on the layer that lands on (px, py), Newton's steps from the
/// guess in (qx, qy); `at` is the sheet there. False where they find none
/// within half a pixel.
#[inline(always)]
fn gw_find(g: &GridWarp, px: f64, py: f64, qx: &mut f64, qy: &mut f64, at: &mut GwAt) -> bool {
    let reach = g.bound + 1.0;
    for _ in 0..12 {
        *at = gw_at(g, *qx, *qy);
        let (rx, ry) = (*qx + at.dx - px, *qy + at.dy - py);
        if rx * rx + ry * ry < 1e-6 {
            return true;
        }
        let (j00, j01, j10, j11) = (1.0 + at.xx, at.yx, at.xy, 1.0 + at.yy);
        let det = j00 * j11 - j01 * j10;
        let (mut sx, mut sy) = (rx, ry);
        if det.abs() > 1e-6 {
            sx = (j11 * rx - j01 * ry) / det;
            sy = (j00 * ry - j10 * rx) / det;
        }
        *qx = clamp(*qx - sx, px - reach, px + reach);
        *qy = clamp(*qy - sy, py - reach, py + reach);
    }
    *at = gw_at(g, *qx, *qy);
    let (rx, ry) = (*qx + at.dx - px, *qy + at.dy - py);
    rx * rx + ry * ry < 0.25
}
/// Show Grid: the grid's lines and points over the result.
#[inline(always)]
fn gw_overlay(g: &GridWarp, px: f64, py: f64, found: bool, qx: f64, qy: f64, at: &GwAt, o: &mut [f32]) {
    let over = |o: &mut [f32], cover: f64, level: f32, opacity: f32| {
        let a = cover as f32 * opacity;
        for k in 0..3 {
            o[k] = o[k] * (1.0 - a) + level * a;
        }
        o[3] = o[3] * (1.0 - a) + a;
    };
    if found {
        let (j00, j01, j10, j11) = (1.0 + at.xx, at.yx, at.xy, 1.0 + at.yy);
        let det = max((j00 * j11 - j01 * j10).abs(), 1e-6);
        let a = (qx - g.ox) * g.kx;
        let b = (qy - g.oy) * g.ky;
        let off_a = (a - clamp((a + 0.5).floor(), 0.0, 3.0)).abs() * det;
        let off_b = (b - clamp((b + 0.5).floor(), 0.0, 3.0)).abs() * det;
        let len_a = g.kx * g.kx * (j11 * j11 + j01 * j01);
        let len_b = g.ky * g.ky * (j10 * j10 + j00 * j00);
        // Within two pixels of a line.
        if off_a * off_a < 4.0 * len_a || off_b * off_b < 4.0 * len_b {
            let (ga, gb) = (len_a.sqrt() / det, len_b.sqrt() / det);
            let mut dist = 1e9f64;
            if b >= -2.0 * gb && b <= 3.0 + 2.0 * gb {
                dist = min(dist, off_a / det / ga);
            }
            if a >= -2.0 * ga && a <= 3.0 + 2.0 * ga {
                dist = min(dist, off_b / det / gb);
            }
            over(o, clamp(2.0 - dist, 0.0, 1.0), 0.0, 0.5);
            over(o, clamp(1.0 - dist, 0.0, 1.0), 1.0, 1.0);
        }
    }
    for r in 0..4 {
        for c in 0..4 {
            let kx = g.ox + c as f64 / g.kx + g.ex[r + 1][c + 1];
            let ky = g.oy + r as f64 / g.ky + g.ey[r + 1][c + 1];
            if !((px - kx).abs() < 5.0 && (py - ky).abs() < 5.0) {
                continue;
            }
            let dd = ((px - kx) * (px - kx) + (py - ky) * (py - ky)).sqrt();
            if dd < 5.0 {
                over(o, clamp(5.0 - dd, 0.0, 1.0), 0.0, 0.6);
                over(o, clamp(3.5 - dd, 0.0, 1.0), 1.0, 1.0);
            }
        }
    }
}
/// A sheet folded over itself, drawn forwards: the grid and the layer beyond
/// it cut into small quads, each laid where the sheet puts it, in reading
/// order, so a later row lies over an earlier one.
fn gw_draw_folded(g: &GridWarp, source: Picture, rows: Pixels, width: i32, height: i32, show: bool, context: &Context) {
    // About twelve raster pixels a quad: between 4 and 64 to a grid step.
    let m = clamp(trunc_f64_i32((max(1.0 / g.kx, 1.0 / g.ky) / 12.0).ceil()), 4, 64);
    let mut across: Vec<f64> = Vec::new();
    let mut down: Vec<f64> = Vec::new();
    let a_lo = (-1.0 - g.ox) * g.kx;
    let a_hi = (f64::from(width) + 1.0 - g.ox) * g.kx;
    let b_lo = (-1.0 - g.oy) * g.ky;
    let b_hi = (f64::from(height) + 1.0 - g.oy) * g.ky;
    if a_lo < 0.0 {
        across.push(a_lo);
    }
    for i in 0..=3 * m {
        across.push(f64::from(i) / f64::from(m));
    }
    if a_hi > 3.0 {
        across.push(a_hi);
    }
    if b_lo < 0.0 {
        down.push(b_lo);
    }
    for j in 0..=3 * m {
        down.push(f64::from(j) / f64::from(m));
    }
    if b_hi > 3.0 {
        down.push(b_hi);
    }
    let (na, nb) = (across.len(), down.len());
    // Each corner of the quads: where it is on the layer, and where the sheet puts it.
    let count = na * nb;
    let (mut sx, mut sy, mut tx, mut ty) = (vec![0.0f64; count], vec![0.0f64; count], vec![0.0f64; count], vec![0.0f64; count]);
    for j in 0..nb {
        for i in 0..na {
            let k = j * na + i;
            sx[k] = g.ox + across[i] / g.kx;
            sy[k] = g.oy + down[j] / g.ky;
            let at = gw_at(g, sx[k], sy[k]);
            tx[k] = sx[k] + at.dx;
            ty[k] = sy[k] + at.dy;
        }
    }
    let line = width as usize * 4;
    for_rows(context, height, #[inline(always)] |begin, end| {
        let w = width as usize;
        let size = (end - begin).max(0) as usize * w;
        // The place on the layer each pixel's quad gives, and how far from it
        // Newton's steps may go (below nought: no quad lies over the pixel).
        let mut ex = vec![0.0f64; size];
        let mut ey = vec![0.0f64; size];
        let mut near = vec![-1.0f32; size];
        let mut triangle = {
            #[inline(always)]
            |k0: usize, k1: usize, k2: usize, reach: f32| {
                let (x0, y0, x1, y1, x2, y2) = (tx[k0], ty[k0], tx[k1], ty[k1], tx[k2], ty[k2]);
                let area = (x1 - x0) * (y2 - y0) - (y1 - y0) * (x2 - x0);
                if !(area.abs() > 1e-12) {
                    return;
                }
                let top = min(y0, min(y1, y2));
                let bottom = max(y0, max(y1, y2));
                let left = min(x0, min(x1, x2));
                let right = max(x0, max(x1, x2));
                // Pixels whose middles may be inside.
                let ya = max(begin, trunc_f64_i32(max(-1.0, (top - 0.5).floor())));
                let yb = min(end - 1, trunc_f64_i32(min(f64::from(height), (bottom - 0.5).ceil())));
                let xa = max(0, trunc_f64_i32(max(-1.0, (left - 0.5).floor())));
                let xb = min(width - 1, trunc_f64_i32(min(f64::from(width), (right - 0.5).ceil())));
                if ya > yb || xa > xb {
                    return;
                }
                // A hair's tolerance on the edges, so two quads that share one leave no crack.
                let sign = if area > 0.0 { 1.0 } else { -1.0 };
                let slack = -1e-9 * area.abs();
                for y in ya..=yb {
                    let py = f64::from(y) + 0.5;
                    for x in xa..=xb {
                        let px = f64::from(x) + 0.5;
                        let w0 = ((x2 - x1) * (py - y1) - (y2 - y1) * (px - x1)) * sign;
                        let w1 = ((x0 - x2) * (py - y2) - (y0 - y2) * (px - x2)) * sign;
                        let w2 = ((x1 - x0) * (py - y0) - (y1 - y0) * (px - x0)) * sign;
                        if w0 < slack || w1 < slack || w2 < slack {
                            continue;
                        }
                        let total = w0 + w1 + w2;
                        let at = (y - begin) as usize * w + x as usize;
                        ex[at] = (w0 * sx[k0] + w1 * sx[k1] + w2 * sx[k2]) / total;
                        ey[at] = (w0 * sy[k0] + w1 * sy[k1] + w2 * sy[k2]) / total;
                        near[at] = reach;
                    }
                }
            }
        };
        for j in 0..nb.saturating_sub(1) {
            for i in 0..na.saturating_sub(1) {
                let k00 = j * na + i;
                let (k10, k01) = (k00 + 1, k00 + na);
                let k11 = k01 + 1;
                let reach = (2.0 * max(sx[k10] - sx[k00], sy[k01] - sy[k00])) as f32;
                triangle(k00, k10, k11, reach);
                triangle(k00, k11, k01, reach);
            }
        }
        for y in begin..end {
            // SAFETY: row y of the layer, this worker's alone.
            let d = unsafe { rows.floats(y, line) };
            let py = f64::from(y) + 0.5;
            for (x, o) in d.chunks_exact_mut(4).enumerate() {
                let at0 = (y - begin) as usize * w + x;
                let px = x as f64 + 0.5;
                let found = near[at0] >= 0.0;
                let (mut qx, mut qy) = (0.0f64, 0.0f64);
                let mut at = GwAt::default();
                if found {
                    qx = ex[at0];
                    qy = ey[at0];
                    // Newton's steps from the quad's place, kept if they settle close by.
                    let (mut nx, mut ny) = (qx, qy);
                    let mut settled = false;
                    for _ in 0..4 {
                        let here = gw_at(g, nx, ny);
                        let (rx, ry) = (nx + here.dx - px, ny + here.dy - py);
                        if rx * rx + ry * ry < 1e-6 {
                            settled = true;
                            break;
                        }
                        let (j00, j01, j10, j11) = (1.0 + here.xx, here.yx, here.xy, 1.0 + here.yy);
                        let det = j00 * j11 - j01 * j10;
                        if !(det.abs() > 1e-6) {
                            break;
                        }
                        nx -= (j11 * rx - j01 * ry) / det;
                        ny -= (j00 * ry - j10 * rx) / det;
                    }
                    let far = f64::from(near[at0]);
                    if settled && (nx - qx) * (nx - qx) + (ny - qy) * (ny - qy) <= far * far {
                        qx = nx;
                        qy = ny;
                    }
                    at = gw_at(g, qx, qy);
                    // SAFETY: SSE is part of x86-64; four floats written.
                    unsafe { _mm_storeu_ps(o.as_mut_ptr(), source.sample(qx, qy, false)) };
                } else {
                    o.copy_from_slice(&[0.0; 4]);
                }
                if show {
                    gw_overlay(g, px, py, found, qx, qy, &at, o);
                }
            }
        }
    });
}
/// The card draws an unfolded sheet; a folded one is left to the CPU.
unsafe extern "C" fn gw_shader_passes(v: *const f32, n: i32, context: *const Context) -> i32 {
    let v = values(v, n);
    let Some(context) = Context::read(context) else { return 1 };
    let mut area = Area { x: context.box_x, y: context.box_y, w: context.box_width, h: context.box_height };
    if !(area.w > 0.0 && area.h > 0.0) {
        area = Area { x: 0.0, y: 0.0, w: f64::from(context.raster_width), h: f64::from(context.raster_height) };
    }
    if !(area.w > 0.0 && area.h > 0.0) {
        return 1;
    }
    if gw_folded(&gw_from(v, area)) {
        0
    } else {
        1
    }
}
/// The sheet moves no further than its farthest point, give or take the
/// curves' swing between them: found on a fine net over the box.
unsafe extern "C" fn gw_reach_with_data(v: *const f32, n: i32, _scale: f64, context: *const Context) -> f64 {
    let v = values(v, n);
    if gw_inert_of(v) {
        return 0.0;
    }
    let Some(context) = Context::read(context) else { return 0.0 };
    if !(context.box_width > 0.0 && context.box_height > 0.0) {
        return 0.0;
    }
    let g = gw_from(v, Area { x: 0.0, y: 0.0, w: context.box_width, h: context.box_height });
    let out = gw_moves(&g) + if whole(v, GW_SHOW_GRID, 0) != 0 { 6.0 } else { 0.0 } + 2.0;
    (out / 16.0).ceil() * 16.0
}
/// How far the sheet moves at the most, across or down.
fn gw_moves(g: &GridWarp) -> f64 {
    let mut most = 0.0f64;
    for j in 0..=36 {
        for i in 0..=36 {
            let at = gw_at(g, g.ox + f64::from(i) / 12.0 / g.kx, g.oy + f64::from(j) / 12.0 / g.ky);
            most = max(most, max(at.dx.abs(), at.dy.abs()));
        }
    }
    most * 1.05
}
/// No place is taken from further off than the sheet moves -- but one that lies over
/// itself is cut up as far as the picture goes (`gw_reads`).
unsafe extern "C" fn gw_reads_beneath(v: *const f32, n: i32, _scale: f64, context: *const Context) -> f64 {
    let v = values(v, n);
    let Some(context) = Context::read(context) else { return f64::INFINITY };
    if gw_still(v) || !(context.box_width > 0.0 && context.box_height > 0.0) {
        return 0.0;
    }
    let g = gw_from(v, Area { x: 0.0, y: 0.0, w: context.box_width, h: context.box_height });
    if gw_folded(&g) { f64::INFINITY } else { gw_moves(&g) }
}
/// A sheet that lies over itself is cut into quads as far as the picture goes,
/// and one of the outermost may lie over the rest: how far that is matters.
unsafe extern "C" fn gw_reads(v: *const f32, n: i32, _scale: f64, context: *const Context) -> f64 {
    let v = values(v, n);
    let Some(context) = Context::read(context) else { return f64::INFINITY };
    if gw_inert_of(v) || !gw_folded(&gw_from(v, Area { x: 0.0, y: 0.0, w: context.box_width, h: context.box_height })) {
        0.0
    } else {
        f64::INFINITY
    }
}
unsafe extern "C" fn gw_process(
    pixels: *mut c_void,
    width: i32,
    height: i32,
    stride: i32,
    v: *const f32,
    n: i32,
    context: *const Context,
) -> i32 {
    let Some((v, context)) = begin(v, n, context) else { return 1 };
    if width <= 0 || height <= 0 || gw_inert_of(v) {
        return 0;
    }
    let area = box_of(&context, width, height);
    if !(area.w > 0.0 && area.h > 0.0) {
        return 0;
    }
    let g = gw_from(v, area);
    let show = whole(v, GW_SHOW_GRID, 0) != 0;
    let rows = Pixels::new(pixels, stride);
    let kept = copy_of(rows, width, height, &context);
    let source = Picture::new(kept.as_slice(), width, height);
    if gw_folded(&g) {
        gw_draw_folded(&g, source, rows, width, height, show, &context);
        return 0;
    }
    each_row(rows, width, height, &context, #[inline(always)] |y, d| {
        let py = f64::from(y) + 0.5;
        let mut had = false;
        let (mut last_x, mut last_y, mut next_x, mut next_y) = (0.0f64, 0.0f64, 0.0f64, 0.0f64);
        for (x, o) in d.chunks_exact_mut(4).enumerate() {
            let px = x as f64 + 0.5;
            let (mut qx, mut qy) = (0.0f64, 0.0f64);
            let mut at = GwAt::default();
            let mut found = false;
            if had {
                qx = last_x + next_x;
                qy = last_y + next_y;
                found = gw_find(&g, px, py, &mut qx, &mut qy, &mut at);
            }
            if !found {
                let start = gw_at(&g, px, py);
                qx = px - start.dx;
                qy = py - start.dy;
                found = gw_find(&g, px, py, &mut qx, &mut qy, &mut at);
            }
            had = found;
            if found {
                // SAFETY: SSE is part of x86-64; four floats written.
                unsafe { _mm_storeu_ps(o.as_mut_ptr(), source.sample(qx, qy, false)) };
                // One pixel to the right moves the place by the inverse slope's first column.
                let (j00, j01, j10, j11) = (1.0 + at.xx, at.yx, at.xy, 1.0 + at.yy);
                let det = j00 * j11 - j01 * j10;
                last_x = qx;
                last_y = qy;
                if det.abs() > 1e-6 {
                    next_x = j11 / det;
                    next_y = -j10 / det;
                } else {
                    next_x = 1.0;
                    next_y = 0.0;
                }
            } else {
                o.copy_from_slice(&[0.0; 4]);
            }
            if show {
                gw_overlay(&g, px, py, found, qx, qy, &at, o);
            }
        }
    });
    0
}
static GW_PARAMETERS: Shared<[Parameter; 20]> = Shared([
    group(c"Grid Points", false),
    spot(c"a1", c"Point A1", 0.0, 0.0),
    spot(c"a2", c"Point A2", 33.333, 0.0),
    spot(c"a3", c"Point A3", 66.667, 0.0),
    spot(c"a4", c"Point A4", 100.0, 0.0),
    spot(c"b1", c"Point B1", 0.0, 33.333),
    spot(c"b2", c"Point B2", 33.333, 33.333),
    spot(c"b3", c"Point B3", 66.667, 33.333),
    spot(c"b4", c"Point B4", 100.0, 33.333),
    spot(c"c1", c"Point C1", 0.0, 66.667),
    spot(c"c2", c"Point C2", 33.333, 66.667),
    spot(c"c3", c"Point C3", 66.667, 66.667),
    spot(c"c4", c"Point C4", 100.0, 66.667),
    spot(c"d1", c"Point D1", 0.0, 100.0),
    spot(c"d2", c"Point D2", 33.333, 100.0),
    spot(c"d3", c"Point D3", 66.667, 100.0),
    spot(c"d4", c"Point D4", 100.0, 100.0),
    group_end(),
    number(c"strength", c"Strength", -200.0, 200.0, 100.0, 1.0, Some(c" %"), None),
    toggle(c"showGrid", c"Show Grid", false, None),
]);
static GW_HELP: Shared<[*const c_char; 20]> = Shared([
    c"Sixteen points the layer is pinned at, four rows of four: put any of them anywhere and the picture between follows smoothly. Rows A to D run from the top, points 1 to 4 from the left".as_ptr(),
    c"Where the top left point goes, in percent of the layer (0, 0 is where it starts)".as_ptr(),
    c"Where the top row's second point goes (33.3, 0 is where it starts)".as_ptr(),
    c"Where the top row's third point goes (66.7, 0 is where it starts)".as_ptr(),
    c"Where the top right point goes (100, 0 is where it starts)".as_ptr(),
    c"Where the second row's first point goes (0, 33.3 is where it starts)".as_ptr(),
    c"Where the second row's second point goes (33.3, 33.3 is where it starts)".as_ptr(),
    c"Where the second row's third point goes (66.7, 33.3 is where it starts)".as_ptr(),
    c"Where the second row's last point goes (100, 33.3 is where it starts)".as_ptr(),
    c"Where the third row's first point goes (0, 66.7 is where it starts)".as_ptr(),
    c"Where the third row's second point goes (33.3, 66.7 is where it starts)".as_ptr(),
    c"Where the third row's third point goes (66.7, 66.7 is where it starts)".as_ptr(),
    c"Where the third row's last point goes (100, 66.7 is where it starts)".as_ptr(),
    c"Where the bottom left point goes (0, 100 is where it starts)".as_ptr(),
    c"Where the bottom row's second point goes (33.3, 100 is where it starts)".as_ptr(),
    c"Where the bottom row's third point goes (66.7, 100 is where it starts)".as_ptr(),
    c"Where the bottom right point goes (100, 100 is where it starts)".as_ptr(),
    std::ptr::null(),
    c"How far the points pull the picture: 100% as they are placed, 0% not at all, below nought the other way".as_ptr(),
    c"Draws the grid and its points over the result, to see what each point holds while placing them; turn it off before rendering".as_ptr(),
]);
const GW_SHADER: &str = concat!(
    lens_glsl!(),
    r#"
vec2 gwE[36];
vec2 gwO, gwK;
void gwWeights(float t, out vec4 w, out vec4 d) {
  float t2 = t * t, t3 = t2 * t;
  w = .5 * vec4(-t + 2. * t2 - t3, 2. - 5. * t2 + 3. * t3, t + 4. * t2 - 3. * t3, t3 - t2);
  d = .5 * vec4(-1. + 4. * t - 3. * t2, 9. * t2 - 10. * t, 1. + 8. * t - 9. * t2, 3. * t2 - 2. * t);
}
// The displacement at q, and how it changes along x and along y.
vec2 gwAt(vec2 q, out vec2 alongX, out vec2 alongY) {
  vec2 g = (q - gwO) * gwK;
  bool inA = g.x >= 0. && g.x <= 3., inB = g.y >= 0. && g.y <= 3.;
  g = clamp(g, 0., 3.);
  int ci = min(int(g.x), 2), ri = min(int(g.y), 2);
  vec4 wa, da, wb, db;
  gwWeights(g.x - float(ci), wa, da);
  gwWeights(g.y - float(ri), wb, db);
  vec2 o = vec2(0.);
  alongX = vec2(0.);
  alongY = vec2(0.);
  for (int j = 0; j < 4; ++j) {
    int at = (ri + j) * 6 + ci;
    vec2 e0 = gwE[at], e1 = gwE[at + 1], e2 = gwE[at + 2], e3 = gwE[at + 3];
    vec2 r = e0 * wa.x + e1 * wa.y + e2 * wa.z + e3 * wa.w;
    vec2 rd = e0 * da.x + e1 * da.y + e2 * da.z + e3 * da.w;
    o += r * wb[j];
    alongX += rd * wb[j];
    alongY += r * db[j];
  }
  alongX *= inA ? gwK.x : 0.;
  alongY *= inB ? gwK.y : 0.;
  return o;
}
vec4 gwOver(vec4 o, float cover, float level, float opacity) {
  float a = cover * opacity;
  return vec4(o.rgb * (1. - a) + level * a, o.a * (1. - a) + a);
}
vec4 wavyEffect(vec4 v, vec2 p, vec2 s) {
  vec4 bx = lnBox(s);
  float k = clamp(param_strength, -200., 200.) / 100.;
  vec2 pts[16] = vec2[16](param_a1, param_a2, param_a3, param_a4, param_b1, param_b2, param_b3, param_b4,
                          param_c1, param_c2, param_c3, param_c4, param_d1, param_d2, param_d3, param_d4);
  vec4 home = vec4(0., 33.333, 66.667, 100.);
  for (int r = 0; r < 4; ++r)
    for (int c = 0; c < 4; ++c)
      gwE[(r + 1) * 6 + c + 1] = (clamp(pts[r * 4 + c], -1000., 1000.) - vec2(home[c], home[r])) / 100. * bx.zw * k;
  for (int r = 1; r < 5; ++r) {
    gwE[r * 6] = 2. * gwE[r * 6 + 1] - gwE[r * 6 + 2];
    gwE[r * 6 + 5] = 2. * gwE[r * 6 + 4] - gwE[r * 6 + 3];
  }
  for (int c = 0; c < 6; ++c) {
    gwE[c] = 2. * gwE[6 + c] - gwE[12 + c];
    gwE[30 + c] = 2. * gwE[24 + c] - gwE[18 + c];
  }
  float most = 0.;
  for (int i = 0; i < 36; ++i) most = max(most, max(abs(gwE[i].x), abs(gwE[i].y)));
  float reach = 1.5625 * most + 1.;
  gwO = bx.xy;
  gwK = 3. / bx.zw;
  vec2 ax, ay;
  vec2 q = p - gwAt(p, ax, ay);
  bool found = false;
  for (int i = 0; i < 12; ++i) {
    vec2 r = q + gwAt(q, ax, ay) - p;
    if (dot(r, r) < 1e-6) { found = true; break; }
    float j00 = 1. + ax.x, j01 = ay.x, j10 = ax.y, j11 = 1. + ay.y, det = j00 * j11 - j01 * j10;
    vec2 st = abs(det) > 1e-6 ? vec2(j11 * r.x - j01 * r.y, j00 * r.y - j10 * r.x) / det : r;
    q = clamp(q - st, p - reach, p + reach);
  }
  if (!found) {
    vec2 r = q + gwAt(q, ax, ay) - p;
    found = dot(r, r) < .25;
  }
  vec4 o = found ? lnSample(q, false) : vec4(0.);
  if (param_showGrid) {
    if (found) {
      float j00 = 1. + ax.x, j01 = ay.x, j10 = ax.y, j11 = 1. + ay.y;
      float det = max(abs(j00 * j11 - j01 * j10), 1e-6);
      float ga = gwK.x * length(vec2(j11, j01)) / det, gb = gwK.y * length(vec2(j10, j00)) / det;
      vec2 g = (q - gwO) * gwK;
      float dist = 1e9;
      if (g.y >= -2. * gb && g.y <= 3. + 2. * gb) dist = min(dist, abs(g.x - clamp(floor(g.x + .5), 0., 3.)) / ga);
      if (g.x >= -2. * ga && g.x <= 3. + 2. * ga) dist = min(dist, abs(g.y - clamp(floor(g.y + .5), 0., 3.)) / gb);
      o = gwOver(o, clamp(2. - dist, 0., 1.), 0., .5);
      o = gwOver(o, clamp(1. - dist, 0., 1.), 1., 1.);
    }
    for (int r = 0; r < 4; ++r)
      for (int c = 0; c < 4; ++c) {
        vec2 at = gwO + vec2(float(c), float(r)) / gwK + gwE[(r + 1) * 6 + c + 1];
        float dd = length(p - at);
        if (dd < 5.) {
          o = gwOver(o, clamp(5. - dd, 0., 1.), 0., .6);
          o = gwOver(o, clamp(3.5 - dd, 0., 1.), 1., 1.);
        }
      }
  }
  return lnStraight(o);
}"#,
    "\0"
);

// ---- Globe -----------------------------------------------------------------------------
// The layer wrapped round a ball and lit. Cylinder's values sit where Globe's
// do, so the turns, the light and the look are read by globe_look() for both.
const GL_CENTRE: usize = 1;
const GL_TURN: usize = 3;
const GL_TILT: usize = 4;
const GL_ROLL: usize = 5;
const GL_SPIN: usize = 6;
const GL_WRAP: usize = 7;
const GL_SHOW: usize = 8;
const GL_LIGHT_DIRECTION: usize = 9;
const GL_LIGHT_HEIGHT: usize = 10;
const GL_LIGHT_COLOUR: usize = 11;
const GL_LIGHT: usize = GL_LIGHT_COLOUR + 4;
const GL_AMBIENT: usize = GL_LIGHT + 1;
const GL_HIGHLIGHT: usize = GL_LIGHT + 2;
const GL_SHININESS: usize = GL_LIGHT + 3;
unsafe extern "C" fn globe_varies(v: *const f32, n: i32) -> i32 {
    i32::from(value(values(v, n), GL_SPIN, 0.0).abs() > 1e-6)
}
/// The ball's radius in raster pixels: Radius, or to the layer's nearer edge.
fn globe_radius(v: &[f32], area: Area, scale: f64) -> f64 {
    let r = max(0.0, f64::from(value(v, 0, 0.0))) * scale;
    if r > 0.0 {
        r
    } else {
        min(area.w, area.h) / 2.0
    }
}
/// How far past a w x h box from (0, 0) a shape reaching (ex, ey) round
/// `centre` goes, as the room to ask for.
fn room_past(area: Area, centre: (f64, f64), ex: f64, ey: f64) -> f64 {
    let (cx, cy) = centre;
    let mut out = 0.0f64;
    for far in [ex - cx, cx + ex - area.w, ey - cy, cy + ey - area.h] {
        out = max(out, far);
    }
    if out > 1e-9 {
        ((out + 1.0) / 8.0).ceil() * 8.0
    } else {
        0.0
    }
}
/// Room for the part of the ball out past the layer's box.
unsafe extern "C" fn globe_reach_with_data(v: *const f32, n: i32, scale: f64, context: *const Context) -> f64 {
    let Some(context) = Context::read(context) else { return 0.0 };
    if !(context.box_width > 0.0 && context.box_height > 0.0) {
        return 0.0;
    }
    let v = values(v, n);
    let area = Area { x: 0.0, y: 0.0, w: context.box_width * scale, h: context.box_height * scale };
    // A pixel shows the ball while its middle is less than half a pixel past
    // the rim.
    let r = globe_radius(v, area, scale);
    room_past(area, spot_at(area, v, GL_CENTRE, 50.0, 50.0), r, r)
}
#[derive(Clone, Copy)]
struct GlobeLook {
    cr: f32,
    sr: f32,
    ct: f32,
    st: f32,
    cu: f32,
    su: f32,
    lx: f32,
    ly: f32,
    lz: f32,
    hx: f32,
    hy: f32,
    hz: f32,
    light: f32,
    ambient: f32,
    highlight: f32,
    shininess: f32,
    colour: [f32; 3],
    wrap: i32,
    show: i32,
    /// The layer's pixels the map reads: columns 0..1, rows 2..3.
    cols: [i32; 4],
    bx: f32,
    by: f32,
    bw: f32,
    bh: f32,
}
fn globe_look(v: &[f32], area: Area, seconds: f64, width: i32, height: i32) -> GlobeLook {
    let turn_degrees = f64::from(value(v, GL_TURN, 0.0)) + f64::from(value(v, GL_SPIN, 0.0)) * seconds;
    let turn = ((turn_degrees - 360.0 * (turn_degrees / 360.0).floor()) * PI / 180.0) as f32;
    let tilt = (f64::from(value(v, GL_TILT, 0.0)) * PI / 180.0) as f32;
    let roll = (f64::from(value(v, GL_ROLL, 0.0)) * PI / 180.0) as f32;
    let from = (f64::from(value(v, GL_LIGHT_DIRECTION, -45.0)) * PI / 180.0) as f32;
    let up = (clamp(f64::from(value(v, GL_LIGHT_HEIGHT, 40.0)), 0.0, 90.0) * PI / 180.0) as f32;
    let lx = from.sin() * up.cos();
    let ly = -from.cos() * up.cos();
    let lz = up.sin();
    let (hx, hy, hz) = (lx, ly, lz + 1.0);
    let length = (hx * hx + hy * hy + hz * hz).sqrt();
    let percent = |index: usize, fallback: f32, most: f64| (clamp(f64::from(value(v, index, fallback)), 0.0, most) / 100.0) as f32;
    let (bx, by, bw, bh) = (area.x as f32, area.y as f32, area.w as f32, area.h as f32);
    let mut cols = [0i32; 4];
    cols[0] = clamp(trunc_i32((bx + 0.5).floor()), 0, width - 1);
    cols[1] = clamp(trunc_i32((bx + bw - 0.5).floor()), cols[0], width - 1);
    cols[2] = clamp(trunc_i32((by + 0.5).floor()), 0, height - 1);
    cols[3] = clamp(trunc_i32((by + bh - 0.5).floor()), cols[2], height - 1);
    let mut colour = [0.0f32; 3];
    for c in 0..3 {
        colour[c] = clamp(value(v, GL_LIGHT_COLOUR + c, 1.0), 0.0, 1.0);
    }
    GlobeLook {
        cr: roll.cos(),
        sr: roll.sin(),
        ct: tilt.cos(),
        st: tilt.sin(),
        cu: turn.cos(),
        su: turn.sin(),
        lx,
        ly,
        lz,
        hx: hx / length,
        hy: hy / length,
        hz: hz / length,
        light: percent(GL_LIGHT, 100.0, 400.0),
        ambient: percent(GL_AMBIENT, 30.0, 200.0),
        highlight: percent(GL_HIGHLIGHT, 40.0, 400.0),
        shininess: clamp(f64::from(value(v, GL_SHININESS, 30.0)), 1.0, 500.0) as f32,
        colour,
        wrap: clamp(whole(v, GL_WRAP, 0), 0, 1),
        show: clamp(whole(v, GL_SHOW, 0), 0, 2),
        cols,
        bx,
        by,
        bw,
        bh,
    }
}
/// The layer between pixels at raster place (x, y), premultiplied: all the way
/// round its columns wrap, half way round clear lies past them; its rows hold
/// at the poles.
#[inline(always)]
fn globe_sample(source: &Picture, g: &GlobeLook, x: f32, y: f32, out: &mut [f32; 4]) {
    let (qx, qy) = (x - 0.5, y - 0.5);
    let (fx, fy) = (qx.floor(), qy.floor());
    let (ix, iy) = (trunc_i32(fx), trunc_i32(fy));
    let across = g.cols[1] - g.cols[0] + 1;
    let (tx, ty) = (qx - fx, qy - fy);
    *out = [0.0; 4];
    for dy in 0..=1 {
        let yy = clamp(iy.wrapping_add(dy), g.cols[2], g.cols[3]);
        let wy = if dy == 0 { 1.0 - ty } else { ty };
        for dx in 0..=1 {
            let mut xx = ix.wrapping_add(dx);
            let wx = if dx == 0 { 1.0 - tx } else { tx };
            if g.wrap == 0 {
                let mut m = xx.wrapping_sub(g.cols[0]) % across;
                if m < 0 {
                    m += across;
                }
                xx = g.cols[0] + m;
            } else if xx < g.cols[0] || xx > g.cols[1] {
                continue;
            }
            let t = source.at(xx, yy);
            let w = wx * wy;
            for k in 0..4 {
                out[k] += t[k] * w;
            }
        }
    }
}
/// One face of the ball where a pixel's line of sight meets it: (nx, ny, nz)
/// the outward normal there; `side` 1 for the outside, -1 for the inside.
#[inline(always)]
fn globe_face(g: &GlobeLook, source: &Picture, nx: f32, ny: f32, nz: f32, side: f32, out: &mut [f32; 4]) {
    // Roll, Tilt and Turn undone, in the reverse of the order they were done.
    let x1 = nx * g.cr + ny * g.sr;
    let y1 = ny * g.cr - nx * g.sr;
    let y2 = y1 * g.ct - nz * g.st;
    let z2 = y1 * g.st + nz * g.ct;
    let x3 = x1 * g.cu - z2 * g.su;
    let z3 = x1 * g.su + z2 * g.cu;
    let lon = x3.atan2(z3);
    let lat = clamp(y2, -1.0, 1.0).asin();
    let tu = if g.wrap == 1 { 0.5 + lon / 3.14159265 } else { 0.5 + lon / 6.28318531 };
    let tv = 0.5 + lat / 3.14159265;
    globe_sample(source, g, g.bx + g.bw * tu, g.by + g.bh * tv, out);
    if out[3] <= 0.0 {
        return;
    }
    let diffuse = max(0.0, side * (nx * g.lx + ny * g.ly + nz * g.lz));
    let mut shine = 0.0f32;
    if g.highlight > 0.0 {
        shine = max(0.0, side * (nx * g.hx + ny * g.hy + nz * g.hz)).powf(g.shininess) * g.highlight;
    }
    let k = g.ambient + g.light * diffuse;
    for c in 0..3 {
        out[c] = clamp((out[c] * k + out[3] * shine) * g.colour[c], 0.0, out[3]);
    }
}
unsafe extern "C" fn globe_process(
    pixels: *mut c_void,
    width: i32,
    height: i32,
    stride: i32,
    v: *const f32,
    n: i32,
    context: *const Context,
) -> i32 {
    let Some((v, context)) = begin(v, n, context) else { return 1 };
    if width <= 0 || height <= 0 {
        return 0;
    }
    let area = box_of(&context, width, height);
    if !(area.w > 0.0 && area.h > 0.0) {
        return 0;
    }
    let radius = globe_radius(v, area, scale_of(&context)) as f32;
    let centre = spot_at(area, v, GL_CENTRE, 50.0, 50.0);
    let (cx, cy) = (centre.0 as f32, centre.1 as f32);
    let g = globe_look(v, area, context.seconds, width, height);
    let rows = Pixels::new(pixels, stride);
    let kept = copy_of(rows, width, height, &context);
    let source = Picture::new(kept.as_slice(), width, height);
    each_row(rows, width, height, &context, #[inline(always)] |y, d| {
        for o in d.iter_mut() {
            *o = 0.0;
        }
        let dy = y as f32 + 0.5 - cy;
        if !(dy.abs() < radius + 0.5) {
            return;
        }
        // Only the columns the ball covers on this row.
        let half = max(0.0, (radius + 0.5) * (radius + 0.5) - dy * dy).sqrt();
        let first = trunc_i32(clamp((cx - half).floor() - 1.0, 0.0, (width - 1) as f32));
        let last = trunc_i32(clamp((cx + half).ceil() + 1.0, 0.0, (width - 1) as f32));
        for x in first..=last {
            let dx = x as f32 + 0.5 - cx;
            let dist = (dx * dx + dy * dy).sqrt();
            let cover = clamp(radius - dist + 0.5, 0.0, 1.0);
            if cover <= 0.0 {
                continue;
            }
            let (mut u, mut w) = (dx / radius, dy / radius);
            let r = dist / radius;
            if r > 1.0 {
                u /= r;
                w /= r;
            }
            let z = max(0.0, 1.0 - (u * u + w * w)).sqrt();
            let (mut front, mut back) = ([0.0f32; 4], [0.0f32; 4]);
            if g.show != 1 {
                globe_face(&g, &source, u, w, z, 1.0, &mut front);
            }
            if g.show != 0 && front[3] < 1.0 {
                globe_face(&g, &source, u, w, -z, -1.0, &mut back);
            }
            let keep = 1.0 - front[3];
            let o = &mut d[x as usize * 4..x as usize * 4 + 4];
            for k in 0..4 {
                o[k] = (front[k] + back[k] * keep) * cover;
            }
        }
    });
    0
}

// ---- Cylinder ---------------------------------------------------------------------------
// The layer rolled up into a tube and lit.
fn cylinder_radius(v: &[f32], area: Area, scale: f64) -> f64 {
    let r = max(0.0, f64::from(value(v, 0, 0.0))) * scale;
    if r > 0.0 {
        return r;
    }
    area.w / if clamp(whole(v, GL_WRAP, 0), 0, 1) == 1 { PI } else { 2.0 * PI }
}
/// How far the tube reaches across and down from its middle.
fn cylinder_extent(r: f64, half_length: f64, ct: f64, cr: f64, sr: f64) -> (f64, f64) {
    let ax = -ct * sr;
    let ay = ct * cr;
    (
        ax.abs() * half_length + r * max(0.0, 1.0 - ax * ax).sqrt(),
        ay.abs() * half_length + r * max(0.0, 1.0 - ay * ay).sqrt(),
    )
}
/// Room for the part of the tube out past the layer's box.
unsafe extern "C" fn cylinder_reach_with_data(v: *const f32, n: i32, scale: f64, context: *const Context) -> f64 {
    let Some(context) = Context::read(context) else { return 0.0 };
    if !(context.box_width > 0.0 && context.box_height > 0.0) {
        return 0.0;
    }
    let v = values(v, n);
    let area = Area { x: 0.0, y: 0.0, w: context.box_width * scale, h: context.box_height * scale };
    let r = cylinder_radius(v, area, scale);
    let centre = spot_at(area, v, GL_CENTRE, 50.0, 50.0);
    let tilt = f64::from(value(v, GL_TILT, 0.0)) * PI / 180.0;
    let roll = f64::from(value(v, GL_ROLL, 0.0)) * PI / 180.0;
    let (ex, ey) = cylinder_extent(r, area.h / 2.0, tilt.cos(), roll.cos(), roll.sin());
    room_past(area, centre, ex, ey)
}
/// One face of the tube where a pixel's line of sight meets it: the pixel at
/// (xc, y1) with Roll undone, `depth` across the tube toward the viewer before
/// Tilt. Faded out over half a pixel past the tube's ends.
#[inline(always)]
#[allow(clippy::too_many_arguments)]
fn cylinder_face(g: &GlobeLook, source: &Picture, xc: f32, depth: f32, y1: f32, r: f32, ct: f32, side: f32, out: &mut [f32; 4]) {
    *out = [0.0; 4];
    let q = y1 - depth * g.st;
    let end_cover = clamp(g.bh * 0.5 * ct.abs() - q.abs() + 0.5, 0.0, 1.0);
    if end_cover <= 0.0 {
        return;
    }
    let along = q / ct;
    // Turn undone, round the tube's length.
    let x3 = xc * g.cu - depth * g.su;
    let z3 = xc * g.su + depth * g.cu;
    let lon = x3.atan2(z3);
    let tu = if g.wrap == 1 { 0.5 + lon / 3.14159265 } else { 0.5 + lon / 6.28318531 };
    let tv = 0.5 + along / g.bh;
    globe_sample(source, g, g.bx + g.bw * tu, g.by + g.bh * tv, out);
    if out[3] <= 0.0 {
        return;
    }
    // The outward normal in view space: Tilt, then Roll, done again.
    let (ux, uz) = (xc / r, depth / r);
    let nx = ux * g.cr - uz * g.st * g.sr;
    let ny = ux * g.sr + uz * g.st * g.cr;
    let nz = uz * g.ct;
    let diffuse = max(0.0, side * (nx * g.lx + ny * g.ly + nz * g.lz));
    let mut shine = 0.0f32;
    if g.highlight > 0.0 {
        shine = max(0.0, side * (nx * g.hx + ny * g.hy + nz * g.hz)).powf(g.shininess) * g.highlight;
    }
    let k = g.ambient + g.light * diffuse;
    for c in 0..3 {
        out[c] = clamp((out[c] * k + out[3] * shine) * g.colour[c], 0.0, out[3]) * end_cover;
    }
    out[3] *= end_cover;
}
unsafe extern "C" fn cylinder_process(
    pixels: *mut c_void,
    width: i32,
    height: i32,
    stride: i32,
    v: *const f32,
    n: i32,
    context: *const Context,
) -> i32 {
    let Some((v, context)) = begin(v, n, context) else { return 1 };
    if width <= 0 || height <= 0 {
        return 0;
    }
    let area = box_of(&context, width, height);
    if !(area.w > 0.0 && area.h > 0.0) {
        return 0;
    }
    let r = cylinder_radius(v, area, scale_of(&context)) as f32;
    let centre = spot_at(area, v, GL_CENTRE, 50.0, 50.0);
    let (cx, cy) = (centre.0 as f32, centre.1 as f32);
    let g = globe_look(v, area, context.seconds, width, height);
    // Seen straight down its length the tube is a ring with no width.
    let ct = if g.ct.abs() < 1e-6 { if g.ct < 0.0 { -1e-6 } else { 1e-6 } } else { g.ct };
    // Only the pixels round the tube, with room for the soft edges.
    let (ex, ey) = cylinder_extent(f64::from(r), f64::from(g.bh) * 0.5, f64::from(g.ct), f64::from(g.cr), f64::from(g.sr));
    let first_row = trunc_f64_i32(clamp((f64::from(cy) - ey - 2.0).floor(), 0.0, f64::from(height)));
    let last_row = trunc_f64_i32(clamp((f64::from(cy) + ey + 2.0).ceil(), 0.0, f64::from(height)));
    let first = trunc_f64_i32(clamp((f64::from(cx) - ex - 2.0).floor(), 0.0, f64::from(width)));
    let last = trunc_f64_i32(clamp((f64::from(cx) + ex + 2.0).ceil(), 0.0, f64::from(width)));
    let rows = Pixels::new(pixels, stride);
    let kept = copy_of(rows, width, height, &context);
    let source = Picture::new(kept.as_slice(), width, height);
    each_row(rows, width, height, &context, #[inline(always)] |y, d| {
        for o in d.iter_mut() {
            *o = 0.0;
        }
        if y < first_row || y >= last_row {
            return;
        }
        let dy = y as f32 + 0.5 - cy;
        for x in first..last {
            let dx = x as f32 + 0.5 - cx;
            let x1 = dx * g.cr + dy * g.sr;
            let y1 = dy * g.cr - dx * g.sr;
            let side_cover = clamp(r - x1.abs() + 0.5, 0.0, 1.0);
            if side_cover <= 0.0 {
                continue;
            }
            let xc = clamp(x1, -r, r);
            let across = max(0.0, r * r - xc * xc).sqrt();
            // The near face: the one further along the line of sight to the viewer.
            let near = if ct < 0.0 { -across } else { across };
            let (mut front, mut back) = ([0.0f32; 4], [0.0f32; 4]);
            if g.show != 1 {
                cylinder_face(&g, &source, xc, near, y1, r, ct, 1.0, &mut front);
            }
            if g.show != 0 && front[3] < 1.0 {
                cylinder_face(&g, &source, xc, -near, y1, r, ct, -1.0, &mut back);
            }
            let keep = 1.0 - front[3];
            let o = &mut d[x as usize * 4..x as usize * 4 + 4];
            for k in 0..4 {
                o[k] = (front[k] + back[k] * keep) * side_cover;
            }
        }
    });
    0
}
static GLOBE_PARAMETERS: Shared<[Parameter; 17]> = Shared([
    number(c"radius", c"Radius (0 = to the edge)", 0.0, 20000.0, 0.0, 1.0, Some(c" px"), None),
    spot(c"center", c"Center", 50.0, 50.0),
    angle(c"turn", c"Turn", 0.0, None),
    angle(c"tilt", c"Tilt", 0.0, None),
    angle(c"roll", c"Roll", 0.0, None),
    number(c"spin", c"Spin Speed", -3600.0, 3600.0, 0.0, 1.0, Some(c"°/s"), None),
    choice(c"wrap", c"Wrap", c"All the Way Round\nHalf Way Round", 2, 0),
    choice(c"show", c"Show", c"Outside\nInside\nBoth Sides", 3, 0),
    group(c"Light", false),
    angle(c"lightDirection", c"Light Direction", -45.0, None),
    number(c"lightHeight", c"Light Height", 0.0, 90.0, 40.0, 1.0, Some(c"°"), None),
    color(c"lightColor", c"Light Colour", 1.0, 1.0, 1.0, 1.0),
    number(c"light", c"Light", 0.0, 400.0, 100.0, 1.0, Some(c" %"), None),
    number(c"ambient", c"Ambient", 0.0, 200.0, 30.0, 1.0, Some(c" %"), None),
    number(c"highlight", c"Highlight", 0.0, 400.0, 40.0, 1.0, Some(c" %"), None),
    number(c"shininess", c"Shininess", 1.0, 500.0, 30.0, 1.0, None, None),
    group_end(),
]);
static GLOBE_HELP: Shared<[*const c_char; 17]> = Shared([
    c"How big the ball is, in layer pixels (0: to the layer's nearer edge)".as_ptr(),
    c"Where the ball is, in percent of the layer (50, 50 is the middle)".as_ptr(),
    c"Spins the ball round its upright axis".as_ptr(),
    c"Tips the ball's top toward you (or, below 0, away)".as_ptr(),
    c"Turns the ball in the picture".as_ptr(),
    c"Keeps the ball spinning by itself, in degrees a second".as_ptr(),
    c"The layer's width once all the way round the ball, or half way, over its front alone".as_ptr(),
    c"The ball's outside, the inside of its far half, or both, the near side over the far".as_ptr(),
    c"Where the light comes from and how it lights the ball".as_ptr(),
    c"Where the light comes from: 0 is from above, 90 from the right".as_ptr(),
    c"How high the light stands off the picture: 90 is straight from the viewer".as_ptr(),
    c"The light's colour".as_ptr(),
    c"How brightly the light lights the side it falls on".as_ptr(),
    c"How much light reaches the side turned away".as_ptr(),
    c"How bright the shine is where the light glances off toward you".as_ptr(),
    c"How small and sharp the shine is".as_ptr(),
    std::ptr::null(),
]);
const GLOBE_SHADER: &str = concat!(
    lens_glsl!(),
    r#"
vec4 glTexel(ivec2 i) { vec4 t = wavyPixel(i); return vec4(t.rgb * t.a, t.a); }
vec4 glSample(vec2 q, ivec4 cols, int wrap) {
  q -= .5;
  vec2 f = floor(q);
  ivec2 i = ivec2(f);
  vec2 t = q - f;
  int across = cols.y - cols.x + 1;
  vec4 sum = vec4(0.);
  for (int dy = 0; dy <= 1; ++dy) {
    int yy = clamp(i.y + dy, cols.z, cols.w);
    float wy = dy == 0 ? 1. - t.y : t.y;
    for (int dx = 0; dx <= 1; ++dx) {
      int xx = i.x + dx;
      float wx = dx == 0 ? 1. - t.x : t.x;
      if (wrap == 0) {
        int m = xx - cols.x;
        m -= across * int(floor(float(m) / float(across)));
        xx = cols.x + m;
      } else if (xx < cols.x || xx > cols.y) {
        continue;
      }
      sum += glTexel(ivec2(xx, yy)) * (wx * wy);
    }
  }
  return sum;
}
vec4 glFace(vec3 n, float side, vec4 turns, vec2 spin, vec4 b, ivec4 cols, int wrap, vec3 L, vec3 H, vec4 look, vec3 colour) {
  float x1 = n.x * turns.x + n.y * turns.y, y1 = n.y * turns.x - n.x * turns.y;
  float y2 = y1 * turns.z - n.z * turns.w, z2 = y1 * turns.w + n.z * turns.z;
  float x3 = x1 * spin.x - z2 * spin.y, z3 = x1 * spin.y + z2 * spin.x;
  float lon = atan(x3, z3), lat = asin(clamp(y2, -1., 1.));
  float tu = wrap == 1 ? .5 + lon / 3.14159265 : .5 + lon / 6.28318531, tv = .5 + lat / 3.14159265;
  vec4 t = glSample(vec2(b.x + b.z * tu, b.y + b.w * tv), cols, wrap);
  if (t.a <= 0.) return t;
  float diffuse = max(0., side * (n.x * L.x + n.y * L.y + n.z * L.z));
  float shine = 0.;
  if (look.z > 0.) shine = pow(max(0., side * (n.x * H.x + n.y * H.y + n.z * H.z)), look.w) * look.z;
  float k = look.y + look.x * diffuse;
  return vec4(clamp((t.rgb * k + t.a * shine) * colour, vec3(0.), vec3(t.a)), t.a);
}
vec4 wavyEffect(vec4 v, vec2 p, vec2 s) {
  vec4 b = lnBox(s);
  float R = max(0., param_radius) * lnScale();
  if (R <= 0.) R = min(b.z, b.w) / 2.;
  vec2 c = lnSpot(param_center, b);
  vec2 d = p - c;
  float dist = sqrt(d.x * d.x + d.y * d.y);
  float cover = clamp(R - dist + .5, 0., 1.);
  if (cover <= 0.) return vec4(0.);
  float turnDegrees = param_turn + param_spin * wavySeconds;
  float turn = (turnDegrees - 360. * floor(turnDegrees / 360.)) * 3.14159265358979 / 180.;
  float tilt = param_tilt * 3.14159265358979 / 180., roll = param_roll * 3.14159265358979 / 180.;
  vec4 turns = vec4(cos(roll), sin(roll), cos(tilt), sin(tilt));
  vec2 spin = vec2(cos(turn), sin(turn));
  float from = param_lightDirection * 3.14159265358979 / 180., up = clamp(param_lightHeight, 0., 90.) * 3.14159265358979 / 180.;
  vec3 L = vec3(sin(from) * cos(up), -cos(from) * cos(up), sin(up));
  vec3 h = vec3(L.x, L.y, L.z + 1.);
  vec3 H = h / sqrt(h.x * h.x + h.y * h.y + h.z * h.z);
  vec4 look = vec4(clamp(param_light, 0., 400.) / 100., clamp(param_ambient, 0., 200.) / 100.,
                   clamp(param_highlight, 0., 400.) / 100., clamp(param_shininess, 1., 500.));
  vec3 colour = clamp(param_lightColor.rgb, 0., 1.);
  int wrap = clamp(param_wrap, 0, 1), show = clamp(param_show, 0, 2);
  int X0 = clamp(int(floor(b.x + .5)), 0, int(s.x) - 1), Y0 = clamp(int(floor(b.y + .5)), 0, int(s.y) - 1);
  ivec4 cols = ivec4(X0, clamp(int(floor(b.x + b.z - .5)), X0, int(s.x) - 1), Y0, clamp(int(floor(b.y + b.w - .5)), Y0, int(s.y) - 1));
  vec2 uv = d / R;
  float r = dist / R;
  if (r > 1.) uv /= r;
  float z = sqrt(max(0., 1. - (uv.x * uv.x + uv.y * uv.y)));
  vec4 front = vec4(0.), back = vec4(0.);
  if (show != 1) front = glFace(vec3(uv, z), 1., turns, spin, b, cols, wrap, L, H, look, colour);
  if (show != 0 && front.a < 1.) back = glFace(vec3(uv, -z), -1., turns, spin, b, cols, wrap, L, H, look, colour);
  return lnStraight((front + back * (1. - front.a)) * cover);
}"#,
    "\0"
);

static CYLINDER_PARAMETERS: Shared<[Parameter; 17]> = Shared([
    number(c"radius", c"Radius (0 = rolled to fit)", 0.0, 20000.0, 0.0, 1.0, Some(c" px"), None),
    spot(c"center", c"Center", 50.0, 50.0),
    angle(c"turn", c"Turn", 0.0, None),
    angle(c"tilt", c"Tilt", 0.0, None),
    angle(c"roll", c"Roll", 0.0, None),
    number(c"spin", c"Spin Speed", -3600.0, 3600.0, 0.0, 1.0, Some(c"°/s"), None),
    choice(c"wrap", c"Wrap", c"All the Way Round\nHalf Way Round", 2, 0),
    choice(c"show", c"Show", c"Outside\nInside\nBoth Sides", 3, 0),
    group(c"Light", false),
    angle(c"lightDirection", c"Light Direction", -45.0, None),
    number(c"lightHeight", c"Light Height", 0.0, 90.0, 40.0, 1.0, Some(c"°"), None),
    color(c"lightColor", c"Light Colour", 1.0, 1.0, 1.0, 1.0),
    number(c"light", c"Light", 0.0, 400.0, 100.0, 1.0, Some(c" %"), None),
    number(c"ambient", c"Ambient", 0.0, 200.0, 30.0, 1.0, Some(c" %"), None),
    number(c"highlight", c"Highlight", 0.0, 400.0, 40.0, 1.0, Some(c" %"), None),
    number(c"shininess", c"Shininess", 1.0, 500.0, 30.0, 1.0, None, None),
    group_end(),
]);
static CYLINDER_HELP: Shared<[*const c_char; 17]> = Shared([
    c"How thick the tube is, in layer pixels (0: just thick enough for the layer to go round without stretching)".as_ptr(),
    c"Where the tube's middle is, in percent of the layer (50, 50 is the middle)".as_ptr(),
    c"Spins the tube round its length".as_ptr(),
    c"Tips the tube's top toward you (or, below 0, away), so you look into its open end".as_ptr(),
    c"Turns the tube in the picture".as_ptr(),
    c"Keeps the tube spinning by itself, in degrees a second".as_ptr(),
    c"The layer's width once all the way round the tube, or half way, over its front alone".as_ptr(),
    c"The tube's outside, the inside of its far half, or both, the near side over the far".as_ptr(),
    c"Where the light comes from and how it lights the tube".as_ptr(),
    c"Where the light comes from: 0 is from above, 90 from the right".as_ptr(),
    c"How high the light stands off the picture: 90 is straight from the viewer".as_ptr(),
    c"The light's colour".as_ptr(),
    c"How brightly the light lights the side it falls on".as_ptr(),
    c"How much light reaches the side turned away".as_ptr(),
    c"How bright the shine is where the light glances off toward you".as_ptr(),
    c"How small and sharp the shine is".as_ptr(),
    std::ptr::null(),
]);
const CYLINDER_SHADER: &str = concat!(
    lens_glsl!(),
    r#"
vec4 cyTexel(ivec2 i) { vec4 t = wavyPixel(i); return vec4(t.rgb * t.a, t.a); }
vec4 cySample(vec2 q, ivec4 cols, int wrap) {
  q -= .5;
  vec2 f = floor(q);
  ivec2 i = ivec2(f);
  vec2 t = q - f;
  int across = cols.y - cols.x + 1;
  vec4 sum = vec4(0.);
  for (int dy = 0; dy <= 1; ++dy) {
    int yy = clamp(i.y + dy, cols.z, cols.w);
    float wy = dy == 0 ? 1. - t.y : t.y;
    for (int dx = 0; dx <= 1; ++dx) {
      int xx = i.x + dx;
      float wx = dx == 0 ? 1. - t.x : t.x;
      if (wrap == 0) {
        int m = xx - cols.x;
        m -= across * int(floor(float(m) / float(across)));
        xx = cols.x + m;
      } else if (xx < cols.x || xx > cols.y) {
        continue;
      }
      sum += cyTexel(ivec2(xx, yy)) * (wx * wy);
    }
  }
  return sum;
}
vec4 cyFace(float xc, float Z, float y1, float R, float ct, float side, vec4 turns, vec2 spin, vec4 b, ivec4 cols, int wrap,
            vec3 L, vec3 H, vec4 look, vec3 colour) {
  float q = y1 - Z * turns.w;
  float endCover = clamp(b.w * .5 * abs(ct) - abs(q) + .5, 0., 1.);
  if (endCover <= 0.) return vec4(0.);
  float along = q / ct;
  float x3 = xc * spin.x - Z * spin.y, z3 = xc * spin.y + Z * spin.x;
  float lon = atan(x3, z3);
  float tu = wrap == 1 ? .5 + lon / 3.14159265 : .5 + lon / 6.28318531, tv = .5 + along / b.w;
  vec4 t = cySample(vec2(b.x + b.z * tu, b.y + b.w * tv), cols, wrap);
  if (t.a <= 0.) return vec4(0.);
  float ux = xc / R, uz = Z / R;
  float nx = ux * turns.x - uz * turns.w * turns.y, ny = ux * turns.y + uz * turns.w * turns.x, nz = uz * turns.z;
  float diffuse = max(0., side * (nx * L.x + ny * L.y + nz * L.z));
  float shine = 0.;
  if (look.z > 0.) shine = pow(max(0., side * (nx * H.x + ny * H.y + nz * H.z)), look.w) * look.z;
  float k = look.y + look.x * diffuse;
  return vec4(clamp((t.rgb * k + t.a * shine) * colour, vec3(0.), vec3(t.a)) * endCover, t.a * endCover);
}
vec4 wavyEffect(vec4 v, vec2 p, vec2 s) {
  vec4 b = lnBox(s);
  int wrap = clamp(param_wrap, 0, 1), show = clamp(param_show, 0, 2);
  float R = max(0., param_radius) * lnScale();
  if (R <= 0.) R = b.z / (wrap == 1 ? 3.14159265358979 : 6.28318530717959);
  vec2 c = lnSpot(param_center, b);
  vec2 d = p - c;
  float turnDegrees = param_turn + param_spin * wavySeconds;
  float turn = (turnDegrees - 360. * floor(turnDegrees / 360.)) * 3.14159265358979 / 180.;
  float tilt = param_tilt * 3.14159265358979 / 180., roll = param_roll * 3.14159265358979 / 180.;
  vec4 turns = vec4(cos(roll), sin(roll), cos(tilt), sin(tilt));
  float x1 = d.x * turns.x + d.y * turns.y, y1 = d.y * turns.x - d.x * turns.y;
  float sideCover = clamp(R - abs(x1) + .5, 0., 1.);
  if (sideCover <= 0.) return vec4(0.);
  vec2 spin = vec2(cos(turn), sin(turn));
  float from = param_lightDirection * 3.14159265358979 / 180., up = clamp(param_lightHeight, 0., 90.) * 3.14159265358979 / 180.;
  vec3 L = vec3(sin(from) * cos(up), -cos(from) * cos(up), sin(up));
  vec3 h = vec3(L.x, L.y, L.z + 1.);
  vec3 H = h / sqrt(h.x * h.x + h.y * h.y + h.z * h.z);
  vec4 look = vec4(clamp(param_light, 0., 400.) / 100., clamp(param_ambient, 0., 200.) / 100.,
                   clamp(param_highlight, 0., 400.) / 100., clamp(param_shininess, 1., 500.));
  vec3 colour = clamp(param_lightColor.rgb, 0., 1.);
  int X0 = clamp(int(floor(b.x + .5)), 0, int(s.x) - 1), Y0 = clamp(int(floor(b.y + .5)), 0, int(s.y) - 1);
  ivec4 cols = ivec4(X0, clamp(int(floor(b.x + b.z - .5)), X0, int(s.x) - 1), Y0, clamp(int(floor(b.y + b.w - .5)), Y0, int(s.y) - 1));
  float ct = abs(turns.z) < 1e-6 ? (turns.z < 0. ? -1e-6 : 1e-6) : turns.z;
  float xc = clamp(x1, -R, R), across = sqrt(max(0., R * R - xc * xc));
  float Z = ct < 0. ? -across : across;
  vec4 front = vec4(0.), back = vec4(0.);
  if (show != 1) front = cyFace(xc, Z, y1, R, ct, 1., turns, spin, b, cols, wrap, L, H, look, colour);
  if (show != 0 && front.a < 1.) back = cyFace(xc, -Z, y1, R, ct, -1., turns, spin, b, cols, wrap, L, H, look, colour);
  return lnStraight((front + back * (1. - front.a)) * sideCover);
}"#,
    "\0"
);

// ---- Cube ------------------------------------------------------------------------------
// The layer on the faces of a box, lit, seen through a lens from in front of
// its middle. Each face covers exactly the part of a pixel it lies over.
const CB_DEPTH: usize = 1;
const CB_CENTRE: usize = 2;
const CB_TURN: usize = 4;
const CB_TILT: usize = 5;
const CB_ROLL: usize = 6;
const CB_SPIN: usize = 7;
const CB_FOV: usize = 8;
const CB_SHOW: usize = 9;
const CB_SIDES: usize = 10;
const CB_EDGE_COLOUR: usize = 11;
const CB_LIGHT_DIRECTION: usize = CB_EDGE_COLOUR + 4;
const CB_LIGHT_HEIGHT: usize = CB_LIGHT_DIRECTION + 1;
const CB_LIGHT_COLOUR: usize = CB_LIGHT_DIRECTION + 2;
const CB_LIGHT: usize = CB_LIGHT_COLOUR + 4;
const CB_AMBIENT: usize = CB_LIGHT + 1;
const CB_HIGHLIGHT: usize = CB_LIGHT + 2;
const CB_SHININESS: usize = CB_LIGHT + 3;
// The edge colour's place among the controls.
const CBP_EDGE_COLOUR: i32 = 10;
/// The C++'s scalar fast powers: log and exp from polynomials.
#[inline(always)]
fn exp2_fast(y: f32) -> f32 {
    let y = if y > -126.0 { if y < 126.0 { y } else { 126.0 } } else { -126.0 };
    let i = trunc_i32(y + if y < 0.0 { -0.5 } else { 0.5 });
    let f = y - i as f32;
    let p = (((((1.535336188319500e-4 * f + 1.339887440266574e-3) * f + 9.618437357674640e-3) * f + 5.550332471162809e-2) * f
        + 2.402264791363012e-1)
        * f
        + 6.931472028550421e-1)
        * f
        + 1.0;
    p * f32::from_bits(((i + 127) as u32) << 23)
}
#[inline(always)]
fn log2_fast(x: f32) -> f32 {
    let bits = x.to_bits();
    let mut e = (bits >> 23) as i32 - 127;
    let mut m = f32::from_bits((bits & 0x007fffff) | 0x3f800000);
    if m > 1.41421356 {
        m *= 0.5;
        e += 1;
    }
    let t = (m - 1.0) / (m + 1.0);
    let t2 = t * t;
    let ln = 2.0 * t * (1.0 + t2 * (1.0 / 3.0 + t2 * (1.0 / 5.0 + t2 * (1.0 / 7.0 + t2 * (1.0 / 9.0)))));
    e as f32 + ln * 1.44269504
}
#[inline(always)]
fn pow_fast(a: f32, b: f32) -> f32 {
    if a > 0.0 {
        exp2_fast(b * log2_fast(a))
    } else {
        0.0
    }
}
unsafe extern "C" fn cube_varies(v: *const f32, n: i32) -> i32 {
    i32::from(value(values(v, n), CB_SPIN, 0.0).abs() > 1e-6)
}
unsafe extern "C" fn cube_controls(v: *const f32, n: i32, parameter: i32) -> u32 {
    if parameter == CBP_EDGE_COLOUR && clamp(whole(values(v, n), CB_SIDES, 0), 0, 1) != 1 {
        WFX_CONTROL_DIMMED
    } else {
        0
    }
}
/// The box's half sizes in raster pixels, and g, one over how far the viewer is
/// in front of the picture (0: no perspective).
#[derive(Clone, Copy)]
struct CubeShape {
    hx: f32,
    hy: f32,
    hz: f32,
    g: f32,
}
fn cube_shape(v: &[f32], bw: f32, bh: f32, scale: f32) -> CubeShape {
    let size = clamp(value(v, 0, 100.0), 1.0, 1000.0) / 100.0;
    let depth = max(0.0, value(v, CB_DEPTH, 0.0)) * scale;
    let mut s = CubeShape { hx: bw * 0.5 * size, hy: bh * 0.5 * size, hz: (if depth > 0.0 { depth } else { bw }) * 0.5 * size, g: 0.0 };
    let fov = clamp(value(v, CB_FOV, 40.0), 0.0, 120.0);
    if fov > 0.0 {
        let mut f = 0.5 * max(bw, bh) / (fov * 3.14159265 / 360.0).tan();
        let r = (s.hx * s.hx + s.hy * s.hy + s.hz * s.hz).sqrt();
        f = max(f, 1.25 * (r - s.hz) + 1.0);
        s.g = 1.0 / f;
    }
    s
}
/// Room for the box past the layer's box: the ball round the box, as seen from
/// in front of its middle.
unsafe extern "C" fn cube_reach_with_data(v: *const f32, n: i32, scale: f64, context: *const Context) -> f64 {
    let Some(context) = Context::read(context) else { return 0.0 };
    if !(context.box_width > 0.0 && context.box_height > 0.0) {
        return 0.0;
    }
    let v = values(v, n);
    let area = Area { x: 0.0, y: 0.0, w: context.box_width * scale, h: context.box_height * scale };
    let s = cube_shape(v, area.w as f32, area.h as f32, scale as f32);
    let (cx, cy) = spot_at(area, v, CB_CENTRE, 50.0, 50.0);
    let r = (f64::from(s.hx) * f64::from(s.hx) + f64::from(s.hy) * f64::from(s.hy) + f64::from(s.hz) * f64::from(s.hz)).sqrt();
    let mut far = r;
    if s.g > 0.0 {
        let f = 1.0 / f64::from(s.g);
        let l = f + f64::from(s.hz);
        far = f * r / max(1e-9, l * l - r * r).sqrt();
    }
    let mut out = 0.0f64;
    for past in [far - cx, cx + far - area.w, far - cy, cy + far - area.h] {
        out = max(out, past);
    }
    if out > 1e-6 {
        ((out + 1.0) / 8.0).ceil() * 8.0
    } else {
        0.0
    }
}
/// A face: its corner where the layer's top left lands, the edges along the
/// layer's width and height, and its outward normal.
fn cube_face_at(i: usize, s: &CubeShape) -> ([f32; 3], [f32; 3], [f32; 3], [f32; 3]) {
    let (x, y, z) = (s.hx, s.hy, s.hz);
    match i {
        0 => ([-x, -y, z], [2.0 * x, 0.0, 0.0], [0.0, 2.0 * y, 0.0], [0.0, 0.0, 1.0]),
        1 => ([x, -y, -z], [-2.0 * x, 0.0, 0.0], [0.0, 2.0 * y, 0.0], [0.0, 0.0, -1.0]),
        2 => ([x, -y, z], [0.0, 0.0, -2.0 * z], [0.0, 2.0 * y, 0.0], [1.0, 0.0, 0.0]),
        3 => ([-x, -y, -z], [0.0, 0.0, 2.0 * z], [0.0, 2.0 * y, 0.0], [-1.0, 0.0, 0.0]),
        4 => ([-x, -y, -z], [2.0 * x, 0.0, 0.0], [0.0, 0.0, 2.0 * z], [0.0, -1.0, 0.0]),
        _ => ([-x, y, z], [2.0 * x, 0.0, 0.0], [0.0, 0.0, -2.0 * z], [0.0, 1.0, 0.0]),
    }
}
/// What a face needs at every pixel, worked out once a frame.
#[derive(Clone, Copy, Default)]
struct CubeFace {
    o: [f32; 3],
    u: [f32; 3],
    v: [f32; 3],
    n: [f32; 3],
    // Its outline on the picture: the edges' inward normals and offsets, how
    // far a pixel's square reaches across each edge, and the outline's bounds.
    nx: [f32; 4],
    ny: [f32; 4],
    off: [f32; 4],
    lim: [f32; 4],
    lo: [f32; 2],
    hi: [f32; 2],
    /// From the picture back to the face: the adjugate of its projection.
    adj: [f32; 9],
    /// 1 seen from outside, -1 from inside.
    side: f32,
    /// Its share of the light.
    k: f32,
    /// The shine, the same all over a face seen flat (-1: at each pixel).
    shine: f32,
    /// Drawn in the edge colour.
    edge: bool,
}
struct CubeLook {
    faces: [CubeFace; 6],
    count: usize,
    g: f32,
    l: [f32; 3],
    light: f32,
    ambient: f32,
    highlight: f32,
    shininess: f32,
    colour: [f32; 3],
    edge: [f32; 4],
    show: i32,
    cols: [i32; 4],
    bx: f32,
    by: f32,
    bw: f32,
    bh: f32,
}
fn cube_look(v: &[f32], area: Area, scale: f64, seconds: f64, width: i32, height: i32) -> CubeLook {
    let (bx, by, bw, bh) = (area.x as f32, area.y as f32, area.w as f32, area.h as f32);
    let s = cube_shape(v, bw, bh, scale as f32);
    let radians = |degrees: f64| ((degrees - 360.0 * (degrees / 360.0).floor()) * PI / 180.0) as f32;
    let turn = radians(f64::from(value(v, CB_TURN, 0.0)) + f64::from(value(v, CB_SPIN, 0.0)) * seconds);
    let tilt = radians(f64::from(value(v, CB_TILT, 0.0)));
    let roll = radians(f64::from(value(v, CB_ROLL, 0.0)));
    let (cu, su, ct, st, cr, sr) = (turn.cos(), turn.sin(), tilt.cos(), tilt.sin(), roll.cos(), roll.sin());
    // Turn, then Tilt, then Roll, as rows.
    let m = [
        cr * cu + sr * st * su,
        -sr * ct,
        cr * su - sr * st * cu,
        sr * cu - cr * st * su,
        cr * ct,
        sr * su + cr * st * cu,
        -ct * su,
        -st,
        ct * cu,
    ];
    let turned = |a: [f32; 3]| {
        [
            m[0] * a[0] + m[1] * a[1] + m[2] * a[2],
            m[3] * a[0] + m[4] * a[1] + m[5] * a[2],
            m[6] * a[0] + m[7] * a[1] + m[8] * a[2],
        ]
    };
    let from = (f64::from(value(v, CB_LIGHT_DIRECTION, -45.0)) * PI / 180.0) as f32;
    let up = (clamp(f64::from(value(v, CB_LIGHT_HEIGHT, 45.0)), 0.0, 90.0) * PI / 180.0) as f32;
    let percent = |index: usize, fallback: f32, most: f64| (clamp(f64::from(value(v, index, fallback)), 0.0, most) / 100.0) as f32;
    let mut colour = [0.0f32; 3];
    for c in 0..3 {
        colour[c] = clamp(value(v, CB_LIGHT_COLOUR + c, 1.0), 0.0, 1.0);
    }
    let mut ec = [0.0f32; 4];
    for c in 0..4 {
        let fallback = if c == 3 { 1.0 } else if c == 2 { 0.33 } else { 0.3 };
        ec[c] = clamp(value(v, CB_EDGE_COLOUR + c, fallback), 0.0, 1.0);
    }
    let mut cols = [0i32; 4];
    cols[0] = clamp(trunc_i32((bx + 0.5).floor()), 0, width - 1);
    cols[1] = clamp(trunc_i32((bx + bw - 0.5).floor()), cols[0], width - 1);
    cols[2] = clamp(trunc_i32((by + 0.5).floor()), 0, height - 1);
    cols[3] = clamp(trunc_i32((by + bh - 0.5).floor()), cols[2], height - 1);
    let mut k = CubeLook {
        faces: [CubeFace::default(); 6],
        count: 0,
        g: s.g,
        l: [from.sin() * up.cos(), -from.cos() * up.cos(), up.sin()],
        light: percent(CB_LIGHT, 85.0, 400.0),
        ambient: percent(CB_AMBIENT, 40.0, 200.0),
        highlight: percent(CB_HIGHLIGHT, 20.0, 400.0),
        shininess: clamp(f64::from(value(v, CB_SHININESS, 60.0)), 1.0, 500.0) as f32,
        colour,
        edge: [ec[0] * ec[3], ec[1] * ec[3], ec[2] * ec[3], ec[3]],
        show: clamp(whole(v, CB_SHOW, 0), 0, 2),
        cols,
        bx,
        by,
        bw,
        bh,
    };
    let sides = clamp(whole(v, CB_SIDES, 0), 0, 1);
    let g = s.g;
    for i in 0..6 {
        let (o, u, w, nn) = cube_face_at(i, &s);
        let mut f = CubeFace { o: turned(o), ..CubeFace::default() };
        f.o[2] -= s.hz;
        f.u = turned(u);
        f.v = turned(w);
        f.n = turned(nn);
        // Which way it faces the viewer: from outside, from inside, or edge on.
        let vis = -g * f.o[0] * f.n[0] - g * f.o[1] * f.n[1] + (1.0 - g * f.o[2]) * f.n[2];
        f.side = if vis > 1e-6 { 1.0 } else if vis < -1e-6 { -1.0 } else { 0.0 };
        if f.side == 0.0 || (f.side > 0.0 && k.show == 1) || (f.side < 0.0 && k.show == 0) {
            continue;
        }
        // Its corners on the picture.
        let mut p = [[0.0f32; 3]; 4];
        for c in 0..3 {
            p[0][c] = f.o[c];
            p[1][c] = f.o[c] + f.u[c];
            p[2][c] = f.o[c] + f.u[c] + f.v[c];
            p[3][c] = f.o[c] + f.v[c];
        }
        let (mut cx, mut cy) = ([0.0f32; 4], [0.0f32; 4]);
        for c in 0..4 {
            let depth = 1.0 - g * p[c][2];
            cx[c] = p[c][0] / depth;
            cy[c] = p[c][1] / depth;
        }
        let area2 = (cx[0] * cy[1] - cx[1] * cy[0])
            + (cx[1] * cy[2] - cx[2] * cy[1])
            + (cx[2] * cy[3] - cx[3] * cy[2])
            + (cx[3] * cy[0] - cx[0] * cy[3]);
        let wind = if area2 > 0.0 { 1.0 } else { -1.0 };
        let mut flat = false;
        for e in 0..4 {
            let next = (e + 1) & 3;
            let (ex, ey) = (cx[next] - cx[e], cy[next] - cy[e]);
            let length = (ex * ex + ey * ey).sqrt();
            if !(length >= 1e-6) {
                flat = true;
            }
            f.nx[e] = -ey * wind / length;
            f.ny[e] = ex * wind / length;
        }
        if flat {
            continue;
        }
        for e in 0..4 {
            f.off[e] = f.nx[e] * cx[e] + f.ny[e] * cy[e];
            f.lim[e] = 0.5 * (f.nx[e].abs() + f.ny[e].abs());
        }
        // The projection's adjugate takes a place on the picture back.
        let (m20, m21, m22) = (-g * f.u[2], -g * f.v[2], 1.0 - g * f.o[2]);
        f.adj = [
            f.v[1] * m22 - f.o[1] * m21,
            f.o[0] * m21 - f.v[0] * m22,
            f.v[0] * f.o[1] - f.o[0] * f.v[1],
            f.o[1] * m20 - f.u[1] * m22,
            f.u[0] * m22 - f.o[0] * m20,
            f.o[0] * f.u[1] - f.u[0] * f.o[1],
            f.u[1] * m21 - f.v[1] * m20,
            f.v[0] * m20 - f.u[0] * m21,
            f.u[0] * f.v[1] - f.v[0] * f.u[1],
        ];
        f.lo = [min(min(min(cx[0], cx[1]), cx[2]), cx[3]), min(min(min(cy[0], cy[1]), cy[2]), cy[3])];
        f.hi = [max(max(max(cx[0], cx[1]), cx[2]), cx[3]), max(max(max(cy[0], cy[1]), cy[2]), cy[3])];
        let diffuse = max(0.0, f.side * (f.n[0] * k.l[0] + f.n[1] * k.l[1] + f.n[2] * k.l[2]));
        f.k = k.ambient + k.light * diffuse;
        f.shine = -1.0;
        if !(k.highlight > 0.0) {
            f.shine = 0.0;
        } else if g == 0.0 {
            // Seen flat the viewer is straight in front of every pixel.
            let mut hv = [k.l[0], k.l[1], k.l[2] + 1.0];
            let hl = (hv[0] * hv[0] + hv[1] * hv[1] + hv[2] * hv[2]).sqrt();
            for c in 0..3 {
                hv[c] /= hl;
            }
            f.shine = pow_fast(max(0.0, f.side * (f.n[0] * hv[0] + f.n[1] * hv[1] + f.n[2] * hv[2])), k.shininess) * k.highlight;
        }
        f.edge = sides == 1 && i >= 2;
        k.faces[k.count] = f;
        k.count += 1;
    }
    k
}
/// The part of the pixel at q a face's outline covers: the pixel's square cut
/// by each edge in turn, then measured.
#[inline(always)]
fn cube_cover(f: &CubeFace, qx: f32, qy: f32) -> f32 {
    let mut dq = [0.0f32; 4];
    let mut inside = true;
    for e in 0..4 {
        dq[e] = f.nx[e] * qx + f.ny[e] * qy - f.off[e];
        if dq[e] <= -f.lim[e] {
            return 0.0;
        }
        if dq[e] < f.lim[e] {
            inside = false;
        }
    }
    if inside {
        return 1.0;
    }
    let mut px = [-0.5f32, 0.5, 0.5, -0.5, 0.0, 0.0, 0.0, 0.0];
    let mut py = [-0.5f32, -0.5, 0.5, 0.5, 0.0, 0.0, 0.0, 0.0];
    let (mut tx, mut ty) = ([0.0f32; 8], [0.0f32; 8]);
    let mut count = 4;
    for e in 0..4 {
        let mut next = 0;
        for i in 0..count {
            let j = if i + 1 == count { 0 } else { i + 1 };
            let di = dq[e] + f.nx[e] * px[i] + f.ny[e] * py[i];
            let dj = dq[e] + f.nx[e] * px[j] + f.ny[e] * py[j];
            if di >= 0.0 && next < 8 {
                tx[next] = px[i];
                ty[next] = py[i];
                next += 1;
            }
            if (di >= 0.0) != (dj >= 0.0) && next < 8 {
                let t = di / (di - dj);
                tx[next] = px[i] + (px[j] - px[i]) * t;
                ty[next] = py[i] + (py[j] - py[i]) * t;
                next += 1;
            }
        }
        count = next;
        if count == 0 {
            return 0.0;
        }
        px = tx;
        py = ty;
    }
    let mut area = 0.0f32;
    for i in 0..count {
        let j = if i + 1 == count { 0 } else { i + 1 };
        area += px[i] * py[j] - px[j] * py[i];
    }
    clamp(area.abs() * 0.5, 0.0, 1.0)
}
/// The layer between pixels at raster place (x, y), held to its box's edge
/// pixels, summed the way the shader sums it.
#[inline(always)]
fn cube_sample(source: &Picture, cols: &[i32; 4], x: f32, y: f32, out: &mut [f32; 4]) {
    let (qx, qy) = (x - 0.5, y - 0.5);
    let (mut ix, mut iy) = (trunc_i32(qx), trunc_i32(qy));
    if ix as f32 > qx {
        ix = ix.wrapping_sub(1);
    }
    if iy as f32 > qy {
        iy = iy.wrapping_sub(1);
    }
    let (tx, ty) = (qx - ix as f32, qy - iy as f32);
    *out = [0.0; 4];
    for dy in 0..=1 {
        let yy = clamp(iy.wrapping_add(dy), cols[2], cols[3]);
        let wy = if dy == 0 { 1.0 - ty } else { ty };
        for dx in 0..=1 {
            let xx = clamp(ix.wrapping_add(dx), cols[0], cols[1]);
            let wx = if dx == 0 { 1.0 - tx } else { tx };
            let t = source.at(xx, yy);
            let w = wx * wy;
            for c in 0..4 {
                out[c] += t[c] * w;
            }
        }
    }
}
/// A face's colour at q, lit, premultiplied; clear where the layer is.
#[inline(always)]
fn cube_shade(k: &CubeLook, f: &CubeFace, source: &Picture, qx: f32, qy: f32, out: &mut [f32; 4]) {
    let g = k.g;
    let uh = f.adj[0] * qx + f.adj[1] * qy + f.adj[2];
    let vh = f.adj[3] * qx + f.adj[4] * qy + f.adj[5];
    let wh = f.adj[6] * qx + f.adj[7] * qy + f.adj[8];
    let across = 1.0 / wh;
    let (u, w) = (uh * across, vh * across);
    if f.edge {
        *out = k.edge;
    } else {
        cube_sample(source, &k.cols, k.bx + k.bw * clamp(u, 0.0, 1.0), k.by + k.bh * clamp(w, 0.0, 1.0), out);
    }
    if out[3] <= 0.0 {
        *out = [0.0; 4];
        return;
    }
    let mut shine = f.shine;
    if shine < 0.0 {
        // Toward the viewer from the place on the face, and half way to the light.
        let mut p = [0.0f32; 3];
        let mut hv = [0.0f32; 3];
        for c in 0..3 {
            p[c] = f.o[c] + f.u[c] * u + f.v[c] * w;
        }
        let e = [-g * p[0], -g * p[1], 1.0 - g * p[2]];
        let el = 1.0 / (e[0] * e[0] + e[1] * e[1] + e[2] * e[2]).sqrt();
        for c in 0..3 {
            hv[c] = k.l[c] + e[c] * el;
        }
        let hl = 1.0 / (hv[0] * hv[0] + hv[1] * hv[1] + hv[2] * hv[2]).sqrt();
        shine = pow_fast(max(0.0, f.side * (f.n[0] * hv[0] + f.n[1] * hv[1] + f.n[2] * hv[2]) * hl), k.shininess) * k.highlight;
    }
    for c in 0..3 {
        out[c] = clamp((out[c] * f.k + out[3] * shine) * k.colour[c], 0.0, out[3]);
    }
}
/// Whether a face's outline holds every pixel of a run whole (1), none of any (-1),
/// or cuts through them (0).
#[inline(always)]
fn cube_holds(f: &CubeFace, qx: &Run, qy: f32) -> i32 {
    if qx[RUN - 1] < f.lo[0] - 1.0 || qx[0] > f.hi[0] + 1.0 || qy < f.lo[1] - 1.0 || qy > f.hi[1] + 1.0 {
        return -1;
    }
    let mut all = 1;
    for e in 0..4 {
        // An edge is straight: how far a pixel is inside it only grows or only
        // shrinks along a run, but for how the last digit falls.
        let (nx, ny, off, lim) = (f.nx[e], f.ny[e], f.off[e], f.lim[e]);
        let past = |i: usize| nx * qx[i] + ny * qy - off;
        if !any(|i| past(i) > -lim) {
            return -1;
        }
        if any(|i| past(i) < lim) {
            all = 0;
        }
    }
    all
}
/// cube_shade() for each pixel of a run that lies on the face whole.
#[inline(always)]
fn cube_shade_run(k: &CubeLook, f: &CubeFace, source: &Picture, qx: &Run, qy: f32, out: &mut [[f32; 4]; RUN]) {
    let (mut u, mut w) = ([0.0f32; RUN], [0.0f32; RUN]);
    for i in 0..RUN {
        let across = 1.0 / (f.adj[6] * qx[i] + f.adj[7] * qy + f.adj[8]);
        u[i] = (f.adj[0] * qx[i] + f.adj[1] * qy + f.adj[2]) * across;
        w[i] = (f.adj[3] * qx[i] + f.adj[4] * qy + f.adj[5]) * across;
    }
    if f.edge {
        *out = [k.edge; RUN];
    } else {
        // cube_sample() for each.
        let (mut at, mut weights) = ([[0u32; RUN]; 4], [[0.0f32; RUN]; 4]);
        let (cols, line) = (k.cols, source.w);
        for i in 0..RUN {
            let (x, y) = (k.bx + k.bw * clamp(u[i], 0.0, 1.0) - 0.5, k.by + k.bh * clamp(w[i], 0.0, 1.0) - 0.5);
            let (left, top) = (x.floor(), y.floor());
            let (tx, ty) = (x - left, y - top);
            let (ix, iy) = (whole_of(left), whole_of(top));
            let (x0, x1) = (clamp(ix, cols[0], cols[1]), clamp(ix.wrapping_add(1), cols[0], cols[1]));
            let (y0, y1) = (clamp(iy, cols[2], cols[3]).wrapping_mul(line), clamp(iy.wrapping_add(1), cols[2], cols[3]).wrapping_mul(line));
            at[0][i] = y0.wrapping_add(x0) as u32;
            at[1][i] = y0.wrapping_add(x1) as u32;
            at[2][i] = y1.wrapping_add(x0) as u32;
            at[3][i] = y1.wrapping_add(x1) as u32;
            weights[0][i] = (1.0 - tx) * (1.0 - ty);
            weights[1][i] = tx * (1.0 - ty);
            weights[2][i] = (1.0 - tx) * ty;
            weights[3][i] = tx * ty;
        }
        for (i, o) in out.iter_mut().enumerate() {
            for n in 0..4 {
                let t = &source.px[at[n][i] as usize * 4..][..4];
                for c in 0..4 {
                    o[c] += t[c] * weights[n][i];
                }
            }
        }
    }
    let mut shine = [f.shine; RUN];
    if f.shine < 0.0 {
        // Toward the viewer from the place on the face, and half way to the light.
        let g = k.g;
        let near = run(|i| {
            let p = |c: usize| f.o[c] + f.u[c] * u[i] + f.v[c] * w[i];
            let (ex, ey, ez) = (-g * p(0), -g * p(1), 1.0 - g * p(2));
            let el = 1.0 / (ex * ex + ey * ey + ez * ez).sqrt();
            let (hx, hy, hz) = (k.l[0] + ex * el, k.l[1] + ey * el, k.l[2] + ez * el);
            let hl = 1.0 / (hx * hx + hy * hy + hz * hz).sqrt();
            max(0.0, f.side * (f.n[0] * hx + f.n[1] * hy + f.n[2] * hz) * hl)
        });
        shine = run(|i| pow_fast(near[i], k.shininess) * k.highlight);
    }
    for (o, shine) in out.iter_mut().zip(shine) {
        let a = o[3];
        for c in 0..3 {
            let lit = clamp((o[c] * f.k + a * shine) * k.colour[c], 0.0, a);
            o[c] = if a > 0.0 { lit } else { 0.0 };
        }
        o[3] = if a > 0.0 { a } else { 0.0 };
    }
}
unsafe extern "C" fn cube_process(
    pixels: *mut c_void,
    width: i32,
    height: i32,
    stride: i32,
    v: *const f32,
    n: i32,
    context: *const Context,
) -> i32 {
    let Some((v, context)) = begin(v, n, context) else { return 1 };
    if width <= 0 || height <= 0 {
        return 0;
    }
    let area = box_of(&context, width, height);
    if !(area.w > 0.0 && area.h > 0.0) {
        return 0;
    }
    let k = cube_look(v, area, scale_of(&context), context.seconds, width, height);
    let centre = spot_at(area, v, CB_CENTRE, 50.0, 50.0);
    let (cx, cy) = (centre.0 as f32, centre.1 as f32);
    // Only the pixels round the faces drawn, with room for the soft edges.
    let (mut lox, mut hix, mut loy, mut hiy) = (1e30f32, -1e30f32, 1e30f32, -1e30f32);
    for f in &k.faces[..k.count] {
        lox = min(lox, f.lo[0]);
        hix = max(hix, f.hi[0]);
        loy = min(loy, f.lo[1]);
        hiy = max(hiy, f.hi[1]);
    }
    let (mut first, mut last, mut first_row, mut last_row) = (0, 0, 0, 0);
    if k.count > 0 {
        first = trunc_f64_i32(clamp((f64::from(cx) + f64::from(lox)).floor() - 2.0, 0.0, f64::from(width)));
        last = trunc_f64_i32(clamp((f64::from(cx) + f64::from(hix)).ceil() + 2.0, 0.0, f64::from(width)));
        first_row = trunc_f64_i32(clamp((f64::from(cy) + f64::from(loy)).floor() - 2.0, 0.0, f64::from(height)));
        last_row = trunc_f64_i32(clamp((f64::from(cy) + f64::from(hiy)).ceil() + 2.0, 0.0, f64::from(height)));
    }
    let rows = Pixels::new(pixels, stride);
    let kept = copy_of(rows, width, height, &context);
    let source = Picture::new(kept.as_slice(), width, height);
    each_row(rows, width, height, &context, #[inline(always)] |y, d| {
        if y < first_row || y >= last_row {
            for o in d.iter_mut() {
                *o = 0.0;
            }
            return;
        }
        // Clear round the box; every pixel between is written below.
        for o in d[..first as usize * 4].iter_mut() {
            *o = 0.0;
        }
        for o in d[last as usize * 4..].iter_mut() {
            *o = 0.0;
        }
        let qy = y as f32 + 0.5 - cy;
        let mut left = first;
        while left < last {
            let (from, to) = (left, min(left + RUN as i32, last));
            left = to;
            // Where one face holds every pixel of the run, and those before it none,
            // it alone is drawn, and all of them at once.
            if k.show != 2 {
                let qx = run(|i| (from + i as i32) as f32 + 0.5 - cx);
                let mut held = None;
                for f in &k.faces[..k.count] {
                    let holds = cube_holds(f, &qx, qy);
                    if holds >= 0 {
                        held = Some((f, holds));
                        break;
                    }
                }
                let d = d[from as usize * 4..to as usize * 4].as_chunks_mut::<4>().0;
                match held {
                    None => {
                        d.fill([0.0; 4]);
                        continue;
                    }
                    Some((f, 1)) => {
                        let mut drawn = [[0.0f32; 4]; RUN];
                        if (f.side > 0.0) != (k.show == 1) {
                            cube_shade_run(&k, f, &source, &qx, qy, &mut drawn);
                        }
                        d.copy_from_slice(&drawn[..d.len()]);
                        continue;
                    }
                    _ => {}
                }
            }
            for x in from..to {
                let qx = x as f32 + 0.5 - cx;
                let (mut front, mut back) = ([0.0f32; 4], [0.0f32; 4]);
                let mut cover_front = 0.0f32;
                for f in &k.faces[..k.count] {
                    if qx < f.lo[0] - 1.0 || qx > f.hi[0] + 1.0 || qy < f.lo[1] - 1.0 || qy > f.hi[1] + 1.0 {
                        continue;
                    }
                    let cover = cube_cover(f, qx, qy);
                    if cover <= 0.0 {
                        continue;
                    }
                    if f.side > 0.0 {
                        cover_front += cover;
                    }
                    let mut c = [0.0f32; 4];
                    cube_shade(&k, f, &source, qx, qy, &mut c);
                    let to = if f.side > 0.0 { &mut front } else { &mut back };
                    for j in 0..4 {
                        to[j] += c[j] * cover;
                    }
                    // The faces seen from one side never overlap.
                    if cover >= 1.0 && k.show != 2 {
                        break;
                    }
                }
                let o = &mut d[x as usize * 4..x as usize * 4 + 4];
                if k.show == 1 {
                    o.copy_from_slice(&back);
                } else if k.show == 2 {
                    let keep = max(0.0, 1.0 - if cover_front > 0.0 { front[3] / cover_front } else { 0.0 });
                    for j in 0..4 {
                        o[j] = front[j] + back[j] * keep;
                    }
                } else {
                    o.copy_from_slice(&front);
                }
            }
        }
    });
    0
}
static CUBE_PARAMETERS: Shared<[Parameter; 20]> = Shared([
    number(c"size", c"Size", 1.0, 1000.0, 100.0, 1.0, Some(c" %"), None),
    number(c"depth", c"Depth (0 = as deep as wide)", 0.0, 20000.0, 0.0, 1.0, Some(c" px"), None),
    spot(c"center", c"Center", 50.0, 50.0),
    angle(c"turn", c"Turn", 0.0, None),
    angle(c"tilt", c"Tilt", 0.0, None),
    angle(c"roll", c"Roll", 0.0, None),
    number(c"spin", c"Spin Speed", -3600.0, 3600.0, 0.0, 1.0, Some(c"°/s"), None),
    number(c"fov", c"Field of View", 0.0, 120.0, 40.0, 1.0, Some(c"°"), None),
    choice(c"show", c"Show", c"Outside\nInside\nBoth Sides", 3, 0),
    choice(c"sides", c"Sides", c"The Layer\nEdge Colour", 2, 0),
    color(c"edgeColor", c"Edge Colour", 0.3, 0.3, 0.33, 1.0),
    group(c"Light", false),
    angle(c"lightDirection", c"Light Direction", -45.0, None),
    number(c"lightHeight", c"Light Height", 0.0, 90.0, 45.0, 1.0, Some(c"°"), None),
    color(c"lightColor", c"Light Colour", 1.0, 1.0, 1.0, 1.0),
    number(c"light", c"Light", 0.0, 400.0, 85.0, 1.0, Some(c" %"), None),
    number(c"ambient", c"Ambient", 0.0, 200.0, 40.0, 1.0, Some(c" %"), None),
    number(c"highlight", c"Highlight", 0.0, 400.0, 20.0, 1.0, Some(c" %"), None),
    number(c"shininess", c"Shininess", 1.0, 500.0, 60.0, 1.0, None, None),
    group_end(),
]);
static CUBE_HELP: Shared<[*const c_char; 20]> = Shared([
    c"How big the box is, in percent of the layer".as_ptr(),
    c"How deep the box is from front to back, in layer pixels (0: as deep as the layer is wide, so the four sides round it all show the layer unstretched)".as_ptr(),
    c"Where the box's middle is, in percent of the layer (50, 50 is the middle)".as_ptr(),
    c"Spins the box round its upright axis: at 90 the next side faces you".as_ptr(),
    c"Tips the box's top toward you (or, below 0, away)".as_ptr(),
    c"Turns the box in the picture".as_ptr(),
    c"Keeps the box spinning by itself, in degrees a second".as_ptr(),
    c"The lens the box is seen through, from in front of its middle: wider makes near parts grow and far parts shrink more (0: flat, no perspective)".as_ptr(),
    c"The box's outside, its inside (a room seen through an open front), or both, the near faces over the far".as_ptr(),
    c"What covers the four faces round the front and back: the layer, or a plain colour, as on the edges of a thick card".as_ptr(),
    c"The colour of the four faces round the front and back, with Sides at Edge Colour".as_ptr(),
    c"Where the light comes from and how it lights the box".as_ptr(),
    c"Where the light comes from: 0 is from above, 90 from the right".as_ptr(),
    c"How high the light stands off the picture: 90 is straight from the viewer".as_ptr(),
    c"The light's colour".as_ptr(),
    c"How brightly the light lights the faces it falls on".as_ptr(),
    c"How much light reaches the faces turned away".as_ptr(),
    c"How bright the shine is where the light glances off toward you".as_ptr(),
    c"How small and sharp the shine is".as_ptr(),
    std::ptr::null(),
]);
const CUBE_SHADER: &str = concat!(
    lens_glsl!(),
    r#"
vec4 cbTexel(ivec2 i) { vec4 t = wavyPixel(i); return vec4(t.rgb * t.a, t.a); }
vec4 cbSample(vec2 q, ivec4 cols) {
  q -= .5;
  vec2 f = floor(q);
  ivec2 i = ivec2(f);
  vec2 t = q - f;
  vec4 sum = vec4(0.);
  for (int dy = 0; dy <= 1; ++dy) {
    int yy = clamp(i.y + dy, cols.z, cols.w);
    float wy = dy == 0 ? 1. - t.y : t.y;
    for (int dx = 0; dx <= 1; ++dx) {
      int xx = clamp(i.x + dx, cols.x, cols.y);
      float wx = dx == 0 ? 1. - t.x : t.x;
      sum += cbTexel(ivec2(xx, yy)) * (wx * wy);
    }
  }
  return sum;
}
vec3 cbTurned(vec3 a, vec3 r0, vec3 r1, vec3 r2) {
  return vec3(r0.x * a.x + r0.y * a.y + r0.z * a.z, r1.x * a.x + r1.y * a.y + r1.z * a.z, r2.x * a.x + r2.y * a.y + r2.z * a.z);
}
void cbFace(int i, vec3 h, out vec3 O, out vec3 U, out vec3 V, out vec3 N) {
  if (i == 0) { O = vec3(-h.x, -h.y, h.z); U = vec3(2. * h.x, 0., 0.); V = vec3(0., 2. * h.y, 0.); N = vec3(0., 0., 1.); }
  else if (i == 1) { O = vec3(h.x, -h.y, -h.z); U = vec3(-2. * h.x, 0., 0.); V = vec3(0., 2. * h.y, 0.); N = vec3(0., 0., -1.); }
  else if (i == 2) { O = vec3(h.x, -h.y, h.z); U = vec3(0., 0., -2. * h.z); V = vec3(0., 2. * h.y, 0.); N = vec3(1., 0., 0.); }
  else if (i == 3) { O = vec3(-h.x, -h.y, -h.z); U = vec3(0., 0., 2. * h.z); V = vec3(0., 2. * h.y, 0.); N = vec3(-1., 0., 0.); }
  else if (i == 4) { O = vec3(-h.x, -h.y, -h.z); U = vec3(2. * h.x, 0., 0.); V = vec3(0., 0., 2. * h.z); N = vec3(0., -1., 0.); }
  else { O = vec3(-h.x, h.y, h.z); U = vec3(2. * h.x, 0., 0.); V = vec3(0., 0., -2. * h.z); N = vec3(0., 1., 0.); }
}
float cbCover(vec2 q, vec4 nx, vec4 ny, vec4 off) {
  vec4 dq = nx * q.x + ny * q.y - off;
  vec4 lim = .5 * (abs(nx) + abs(ny));
  if (any(lessThanEqual(dq, -lim))) return 0.;
  if (all(greaterThanEqual(dq, lim))) return 1.;
  vec2 poly[8];
  vec2 cut[8];
  for (int i = 0; i < 8; ++i) { poly[i] = vec2(0.); cut[i] = vec2(0.); }
  poly[0] = vec2(-.5, -.5); poly[1] = vec2(.5, -.5); poly[2] = vec2(.5, .5); poly[3] = vec2(-.5, .5);
  int count = 4;
  for (int e = 0; e < 4; ++e) {
    int next = 0;
    for (int i = 0; i < 8; ++i) {
      if (i >= count) break;
      int j = i + 1 == count ? 0 : i + 1;
      float di = dq[e] + nx[e] * poly[i].x + ny[e] * poly[i].y, dj = dq[e] + nx[e] * poly[j].x + ny[e] * poly[j].y;
      if (di >= 0. && next < 8) { cut[next] = poly[i]; ++next; }
      if ((di >= 0.) != (dj >= 0.) && next < 8) {
        float t = di / (di - dj);
        cut[next] = vec2(poly[i].x + (poly[j].x - poly[i].x) * t, poly[i].y + (poly[j].y - poly[i].y) * t);
        ++next;
      }
    }
    count = next;
    if (count == 0) return 0.;
    for (int i = 0; i < 8; ++i) poly[i] = cut[i];
  }
  float area = 0.;
  for (int i = 0; i < 8; ++i) {
    if (i >= count) break;
    int j = i + 1 == count ? 0 : i + 1;
    area += poly[i].x * poly[j].y - poly[j].x * poly[i].y;
  }
  return clamp(abs(area) * .5, 0., 1.);
}
vec4 wavyEffect(vec4 v, vec2 p, vec2 s) {
  vec4 b = lnBox(s);
  float size = clamp(param_size, 1., 1000.) / 100.;
  float depth = max(0., param_depth) * lnScale();
  vec3 h = vec3(b.z * .5 * size, b.w * .5 * size, (depth > 0. ? depth : b.z) * .5 * size);
  float fov = clamp(param_fov, 0., 120.);
  float g = 0.;
  float r = sqrt(h.x * h.x + h.y * h.y + h.z * h.z);
  if (fov > 0.) {
    float f = .5 * max(b.z, b.w) / tan(fov * 3.14159265358979 / 360.);
    f = max(f, 1.25 * (r - h.z) + 1.);
    g = 1. / f;
  }
  vec2 q = p - lnSpot(param_center, b);
  // Nothing past the ball round the box.
  float reach = r;
  if (g > 0.) {
    float L = 1. / g + h.z;
    reach = r / g / sqrt(max(1e-9, L * L - r * r));
  }
  if (q.x * q.x + q.y * q.y > (reach + 2.) * (reach + 2.)) return vec4(0.);
  float turnDegrees = param_turn + param_spin * wavySeconds;
  float turn = (turnDegrees - 360. * floor(turnDegrees / 360.)) * 3.14159265358979 / 180.;
  float tilt = (param_tilt - 360. * floor(param_tilt / 360.)) * 3.14159265358979 / 180.;
  float roll = (param_roll - 360. * floor(param_roll / 360.)) * 3.14159265358979 / 180.;
  float cu = cos(turn), su = sin(turn), ct = cos(tilt), st = sin(tilt), cr = cos(roll), sr = sin(roll);
  vec3 r0 = vec3(cr * cu + sr * st * su, -sr * ct, cr * su - sr * st * cu);
  vec3 r1 = vec3(sr * cu - cr * st * su, cr * ct, sr * su + cr * st * cu);
  vec3 r2 = vec3(-ct * su, -st, ct * cu);
  float from = param_lightDirection * 3.14159265358979 / 180., up = clamp(param_lightHeight, 0., 90.) * 3.14159265358979 / 180.;
  vec3 L = vec3(sin(from) * cos(up), -cos(from) * cos(up), sin(up));
  vec4 look = vec4(clamp(param_light, 0., 400.) / 100., clamp(param_ambient, 0., 200.) / 100.,
                   clamp(param_highlight, 0., 400.) / 100., clamp(param_shininess, 1., 500.));
  vec3 colour = clamp(param_lightColor.rgb, 0., 1.);
  vec4 ec = clamp(param_edgeColor, 0., 1.);
  vec4 edge = vec4(ec.rgb * ec.a, ec.a);
  int show = clamp(param_show, 0, 2), sides = clamp(param_sides, 0, 1);
  int X0 = clamp(int(floor(b.x + .5)), 0, int(s.x) - 1), Y0 = clamp(int(floor(b.y + .5)), 0, int(s.y) - 1);
  ivec4 cols = ivec4(X0, clamp(int(floor(b.x + b.z - .5)), X0, int(s.x) - 1), Y0, clamp(int(floor(b.y + b.w - .5)), Y0, int(s.y) - 1));
  vec4 F = vec4(0.), B = vec4(0.);
  float coverF = 0.;
  for (int i = 0; i < 6; ++i) {
    vec3 O, U, V, N;
    cbFace(i, h, O, U, V, N);
    O = cbTurned(O, r0, r1, r2);
    O.z = O.z - h.z;
    U = cbTurned(U, r0, r1, r2);
    V = cbTurned(V, r0, r1, r2);
    N = cbTurned(N, r0, r1, r2);
    float vis = -g * O.x * N.x - g * O.y * N.y + (1. - g * O.z) * N.z;
    float side = vis > 1e-6 ? 1. : (vis < -1e-6 ? -1. : 0.);
    if (side == 0. || (side > 0. && show == 1) || (side < 0. && show == 0)) continue;
    vec3 P1 = O + U, P2 = O + U + V, P3 = O + V;
    vec2 c0 = vec2(O.x / (1. - g * O.z), O.y / (1. - g * O.z));
    vec2 c1 = vec2(P1.x / (1. - g * P1.z), P1.y / (1. - g * P1.z));
    vec2 c2 = vec2(P2.x / (1. - g * P2.z), P2.y / (1. - g * P2.z));
    vec2 c3 = vec2(P3.x / (1. - g * P3.z), P3.y / (1. - g * P3.z));
    float area2 = (c0.x * c1.y - c1.x * c0.y) + (c1.x * c2.y - c2.x * c1.y) + (c2.x * c3.y - c3.x * c2.y) + (c3.x * c0.y - c0.x * c3.y);
    float wind = area2 > 0. ? 1. : -1.;
    vec2 e0 = c1 - c0, e1 = c2 - c1, e2 = c3 - c2, e3 = c0 - c3;
    vec4 len = vec4(sqrt(e0.x * e0.x + e0.y * e0.y), sqrt(e1.x * e1.x + e1.y * e1.y), sqrt(e2.x * e2.x + e2.y * e2.y),
                    sqrt(e3.x * e3.x + e3.y * e3.y));
    if (!all(greaterThanEqual(len, vec4(1e-6)))) continue;
    vec4 nx = vec4(-e0.y * wind / len.x, -e1.y * wind / len.y, -e2.y * wind / len.z, -e3.y * wind / len.w);
    vec4 ny = vec4(e0.x * wind / len.x, e1.x * wind / len.y, e2.x * wind / len.z, e3.x * wind / len.w);
    vec4 off = vec4(nx.x * c0.x + ny.x * c0.y, nx.y * c1.x + ny.y * c1.y, nx.z * c2.x + ny.z * c2.y, nx.w * c3.x + ny.w * c3.y);
    float cover = cbCover(q, nx, ny, off);
    if (cover <= 0.) continue;
    if (side > 0.) coverF += cover;
    float m20 = -g * U.z, m21 = -g * V.z, m22 = 1. - g * O.z;
    float Uh = (V.y * m22 - O.y * m21) * q.x + (O.x * m21 - V.x * m22) * q.y + (V.x * O.y - O.x * V.y);
    float Vh = (O.y * m20 - U.y * m22) * q.x + (U.x * m22 - O.x * m20) * q.y + (O.x * U.y - U.x * O.y);
    float Wh = (U.y * m21 - V.y * m20) * q.x + (V.x * m20 - U.x * m21) * q.y + (U.x * V.y - V.x * U.y);
    float u = Uh / Wh, w = Vh / Wh;
    vec4 t = sides == 1 && i >= 2 ? edge : cbSample(vec2(b.x + b.z * clamp(u, 0., 1.), b.y + b.w * clamp(w, 0., 1.)), cols);
    if (t.a <= 0.) continue;
    float diffuse = max(0., side * (N.x * L.x + N.y * L.y + N.z * L.z));
    float shine = 0.;
    if (look.z > 0.) {
      vec3 P = O + U * u + V * w;
      vec3 e = vec3(-g * P.x, -g * P.y, 1. - g * P.z);
      float el = sqrt(e.x * e.x + e.y * e.y + e.z * e.z);
      e = vec3(e.x / el, e.y / el, e.z / el);
      vec3 hv = L + e;
      float hl = sqrt(hv.x * hv.x + hv.y * hv.y + hv.z * hv.z);
      hv = vec3(hv.x / hl, hv.y / hl, hv.z / hl);
      shine = pow(max(0., side * (N.x * hv.x + N.y * hv.y + N.z * hv.z)), look.w) * look.z;
    }
    float k = look.y + look.x * diffuse;
    vec4 c = vec4(clamp((t.rgb * k + t.a * shine) * colour, vec3(0.), vec3(t.a)), t.a);
    if (side > 0.) F += c * cover; else B += c * cover;
  }
  vec4 result = show == 1 ? B : F;
  if (show == 2) result = F + B * max(0., 1. - (coverF > 0. ? F.a / coverF : 0.));
  return lnStraight(result);
}"#,
    "\0"
);

// ---- Loupe ------------------------------------------------------------------------------
// A magnifying glass held over the layer. Only the pixels under the glass and
// the mark are touched, and only the rows the glass reads are copied.
const LP_CENTRE: usize = 1;
const LP_MAGNIFICATION: usize = 3;
const LP_SIZE: usize = 4;
const LP_SAMPLING: usize = 5;
const LP_BULGE: usize = 6;
const LP_FEATHER: usize = 7;
const LP_RIM: usize = 8;
const LP_RIM_COLOUR: usize = 9;
const LP_ELSEWHERE: usize = LP_RIM_COLOUR + 4;
const LP_SHOWN_AT: usize = LP_ELSEWHERE + 1;
const LP_MARK: usize = LP_SHOWN_AT + 2;
const LP_OPACITY: usize = LP_MARK + 1;
const LP_EDGE: usize = LP_MARK + 2;
#[derive(Clone, Copy)]
struct LoupeLook {
    shape: i32,
    magnification: f32,
    size: f32,
    bulge: f32,
    feather: f32,
    rim: f32,
    mark_width: f32,
    opacity: f32,
    rim_colour: [f32; 4],
    pixels: bool,
    away: bool,
    mark: bool,
    edge: bool,
}
/// What the controls ask for, sizes in raster pixels at `scale`.
fn loupe_look(v: &[f32], scale: f64) -> LoupeLook {
    let rim = clamp(f64::from(value(v, LP_RIM, 0.0)), 0.0, 200.0);
    let mut rim_colour = [0.0f32; 4];
    for c in 0..4 {
        rim_colour[c] = clamp(value(v, LP_RIM_COLOUR + c, 1.0), 0.0, 1.0);
    }
    LoupeLook {
        shape: clamp(whole(v, 0, 0), 0, 2),
        magnification: (clamp(f64::from(value(v, LP_MAGNIFICATION, 200.0)), 100.0, 2000.0) / 100.0) as f32,
        size: max(0.5, clamp(f64::from(value(v, LP_SIZE, 120.0)), 1.0, 5000.0) * scale) as f32,
        pixels: clamp(whole(v, LP_SAMPLING, 0), 0, 1) == 1,
        bulge: (clamp(f64::from(value(v, LP_BULGE, 0.0)), 0.0, 100.0) / 100.0 * 0.85) as f32,
        feather: (clamp(f64::from(value(v, LP_FEATHER, 0.0)), 0.0, 1000.0) * scale) as f32,
        rim: (rim * scale) as f32,
        mark_width: (max(1.0, rim * 0.5) * scale) as f32,
        rim_colour,
        away: value(v, LP_ELSEWHERE, 0.0) > 0.5,
        mark: value(v, LP_MARK, 1.0) > 0.5,
        opacity: (clamp(f64::from(value(v, LP_OPACITY, 100.0)), 0.0, 100.0) / 100.0) as f32,
        edge: clamp(whole(v, LP_EDGE, 0), 0, 1) == 1,
    }
}
fn loupe_inert_of(v: &[f32]) -> bool {
    let k = loupe_look(v, 1.0);
    !(k.opacity > 0.0) || (k.magnification == 1.0 && k.bulge == 0.0 && !(k.rim > 0.0) && !k.away)
}
unsafe extern "C" fn loupe_inert(v: *const f32, n: i32) -> i32 {
    i32::from(loupe_inert_of(values(v, n)))
}
unsafe extern "C" fn loupe_controls(v: *const f32, n: i32, parameter: i32) -> u32 {
    let v = values(v, n);
    let away = value(v, LP_ELSEWHERE, 0.0) > 0.5;
    match parameter {
        9 => {
            let ringed = clamp(f64::from(value(v, LP_RIM, 0.0)), 0.0, 200.0) > 0.0 || (away && value(v, LP_MARK, 1.0) > 0.5);
            if ringed {
                0
            } else {
                WFX_CONTROL_DIMMED
            }
        }
        13 | 14 if !away => WFX_CONTROL_DIMMED,
        _ => 0,
    }
}
/// How far a point q from the glass's middle lies outside a glass reaching r
/// from it, in raster pixels, below 0 inside.
#[inline(always)]
fn loupe_distance(shape: i32, qx: f32, qy: f32, r: f32) -> f32 {
    let (ax, ay) = (qx.abs(), qy.abs());
    if shape == 0 {
        return (qx * qx + qy * qy).sqrt() - r;
    }
    if shape == 2 {
        return max(ax, ay) - r;
    }
    let corner = r * 0.35;
    let (dx, dy) = (ax - (r - corner), ay - (r - corner));
    let (ox, oy) = (max(dx, 0.0), max(dy, 0.0));
    (ox * ox + oy * oy).sqrt() + min(max(dx, dy), 0.0) - corner
}
/// Room for the glass, and the mark, out past the layer's box.
unsafe extern "C" fn loupe_reach_with_data(v: *const f32, n: i32, scale: f64, context: *const Context) -> f64 {
    let Some(context) = Context::read(context) else { return 0.0 };
    let v = values(v, n);
    if !(context.box_width > 0.0 && context.box_height > 0.0) || loupe_inert_of(v) {
        return 0.0;
    }
    let area = Area { x: 0.0, y: 0.0, w: context.box_width * scale, h: context.box_height * scale };
    let k = loupe_look(v, scale);
    let looked = spot_at(area, v, LP_CENTRE, 50.0, 50.0);
    let mut out = 0.0f64;
    let mut room = |centre: (f64, f64), reach: f64| {
        let (cx, cy) = centre;
        for far in [reach - cx, cx + reach - area.w, reach - cy, cy + reach - area.h] {
            out = max(out, far);
        }
    };
    if k.away {
        room(spot_at(area, v, LP_SHOWN_AT, 75.0, 30.0), f64::from(k.size));
        if k.mark {
            room(looked, f64::from(k.size) / f64::from(k.magnification) + f64::from(k.mark_width) + 0.5);
        }
    } else {
        room(looked, f64::from(k.size));
    }
    if out > 1e-9 {
        ((out + 1.0) / 8.0).ceil() * 8.0
    } else {
        0.0
    }
}
/// A rectangle of the raster the glass or the mark touches.
#[derive(Clone, Copy)]
struct LoupePatch {
    x0: i32,
    x1: i32,
    y0: i32,
    y1: i32,
    used: bool,
}
unsafe extern "C" fn loupe_process(
    pixels: *mut c_void,
    width: i32,
    height: i32,
    stride: i32,
    v: *const f32,
    n: i32,
    context: *const Context,
) -> i32 {
    let Some((v, context)) = begin(v, n, context) else { return 1 };
    if width <= 0 || height <= 0 || loupe_inert_of(v) {
        return 0;
    }
    let k = loupe_look(v, scale_of(&context));
    let area = box_of(&context, width, height);
    let looked = spot_at(area, v, LP_CENTRE, 50.0, 50.0);
    let shown = if k.away { spot_at(area, v, LP_SHOWN_AT, 75.0, 30.0) } else { looked };
    let (lx, ly, dx, dy) = (looked.0 as f32, looked.1 as f32, shown.0 as f32, shown.1 as f32);
    let (radius, m) = (k.size, k.magnification);
    let mark_radius = radius / m;
    let marked = k.away && k.mark;
    // The rows the glass reads, copied as they came.
    let read_reach = f64::from(radius) * 1.41422 / f64::from(m) + 3.0;
    let top = trunc_f64_i32(clamp((looked.1 - read_reach).floor(), 0.0, f64::from(height - 1)));
    let bottom = max(top + 1, trunc_f64_i32(clamp((looked.1 + read_reach).ceil() + 1.0, 0.0, f64::from(height))));
    let rows_read = bottom - top;
    let line = width as usize * 4;
    let rows = Pixels::new(pixels, stride);
    let mut kept = Scratch::new(rows_read as usize * line);
    let copy = Shared32(kept.as_mut_ptr());
    for_rows(&context, rows_read, #[inline(always)] |begin, end| {
        for i in begin..end {
            // SAFETY: row top + i of the layer and row i of the copy, this worker's alone.
            unsafe { std::ptr::copy_nonoverlapping(rows.row_ptr(top + i), copy.at(i as usize * line), line) };
        }
    });
    let kept = kept.as_slice();
    let source = Picture::new(kept, width, rows_read);
    // The picture at (sx, sy), as the shader reads it: between pixels, or the
    // pixel it falls in.
    let read = {
        #[inline(always)]
        |sx: f32, sy: f32| -> [f32; 4] {
            let mut out = [0.0f32; 4];
            if !k.pixels {
                // SAFETY: SSE is part of x86-64; four floats written.
                unsafe { _mm_storeu_ps(out.as_mut_ptr(), source.sample(f64::from(sx), f64::from(sy) - f64::from(top), k.edge)) };
                return out;
            }
            let mut ix = trunc_i32(clamp(sx, -4.0, width as f32 + 4.0).floor());
            let mut iy = trunc_i32(clamp(sy, -4.0, height as f32 + 4.0).floor());
            if k.edge {
                ix = clamp(ix, 0, width - 1);
                iy = clamp(iy, 0, height - 1);
            } else if ix < 0 || iy < 0 || ix >= width || iy >= height {
                return out;
            }
            let at = clamp(iy - top, 0, rows_read - 1) as usize * line + ix as usize * 4;
            out.copy_from_slice(&kept[at..at + 4]);
            out
        }
    };
    let rc = k.rim_colour;
    // A colour over what is there, premultiplied, `a` of the way.
    let over = {
        #[inline(always)]
        |base: &mut [f32; 4], a: f32| {
            for c in 0..3 {
                base[c] = rc[c] * a + base[c] * (1.0 - a);
            }
            base[3] = a + base[3] * (1.0 - a);
        }
    };
    // One pixel under the glass or the mark: the shader's sums in its order.
    let shade = {
        #[inline(always)]
        |o: &mut [f32], x: i32, y: i32| {
            let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
            let mut base = [o[0], o[1], o[2], o[3]];
            if marked {
                let e = -loupe_distance(k.shape, px - lx, py - ly, mark_radius);
                let ring = clamp(-e + 0.5, 0.0, 1.0) * clamp(k.mark_width + e + 0.5, 0.0, 1.0);
                if ring > 0.0 {
                    over(&mut base, ring * k.opacity * rc[3]);
                }
            }
            let (qx, qy) = (px - dx, py - dy);
            let e = -loupe_distance(k.shape, qx, qy, radius);
            if e > -0.5 {
                let r = clamp((radius - e) / radius, 0.0, 1.0);
                let g = 1.0 - k.bulge + k.bulge * r * r;
                let seen = read(lx + qx / m * g, ly + qy / m * g);
                let cover = if k.feather > 0.0 { smooth_edge(0.0, k.feather, e) } else { clamp(e + 0.5, 0.0, 1.0) };
                let c = cover * k.opacity;
                for ch in 0..4 {
                    base[ch] = base[ch] * (1.0 - c) + seen[ch] * c;
                }
                if k.rim > 0.0 {
                    let ring = clamp(e + 0.5, 0.0, 1.0) * clamp(k.rim - e + 0.5, 0.0, 1.0);
                    over(&mut base, ring * k.opacity * rc[3]);
                }
            }
            o[..4].copy_from_slice(&base);
        }
    };
    // The rectangles touched: about where the glass is shown, and about the mark.
    let about = |cx: f32, cy: f32, reach: f64| {
        let x0 = trunc_f64_i32(clamp((f64::from(cx) - reach).floor(), 0.0, f64::from(width)));
        let x1 = trunc_f64_i32(clamp((f64::from(cx) + reach).ceil(), 0.0, f64::from(width)));
        let y0 = trunc_f64_i32(clamp((f64::from(cy) - reach).floor(), 0.0, f64::from(height)));
        let y1 = trunc_f64_i32(clamp((f64::from(cy) + reach).ceil(), 0.0, f64::from(height)));
        LoupePatch { x0, x1, y0, y1, used: x0 < x1 && y0 < y1 }
    };
    let glass = about(dx, dy, f64::from(radius) + 1.0);
    let mut mark = about(lx, ly, f64::from(mark_radius) + f64::from(k.mark_width) + 1.5);
    mark.used = mark.used && marked;
    if !glass.used && !mark.used {
        return 0;
    }
    let first = min(if glass.used { glass.y0 } else { height }, if mark.used { mark.y0 } else { height });
    let last = max(if glass.used { glass.y1 } else { 0 }, if mark.used { mark.y1 } else { 0 });
    for_rows(&context, last - first, #[inline(always)] |begin, end| {
        for i in begin..end {
            let y = first + i;
            // SAFETY: row y of the layer, this worker's alone.
            let d = unsafe { rows.floats(y, line) };
            let (mut a0, mut a1, mut b0, mut b1) = (0, 0, 0, 0);
            if glass.used && y >= glass.y0 && y < glass.y1 {
                a0 = glass.x0;
                a1 = glass.x1;
            }
            if mark.used && y >= mark.y0 && y < mark.y1 {
                b0 = mark.x0;
                b1 = mark.x1;
            }
            // Each pixel once: the two spans joined where they meet.
            if a0 >= a1 {
                a0 = b0;
                a1 = b1;
                b0 = 0;
                b1 = 0;
            } else if b0 < b1 && b0 <= a1 && a0 <= b1 {
                a0 = min(a0, b0);
                a1 = max(a1, b1);
                b0 = 0;
                b1 = 0;
            }
            for x in a0..a1 {
                shade(&mut d[x as usize * 4..x as usize * 4 + 4], x, y);
            }
            for x in b0..b1 {
                shade(&mut d[x as usize * 4..x as usize * 4 + 4], x, y);
            }
        }
    });
    0
}

// ---- Spotlight -------------------------------------------------------------------------
// A stage light hung over the layer: lit inside its cone, only Ambient of the
// layer outside it.
const SL_TO: usize = 2;
const SL_HEIGHT: usize = 4;
const SL_CONE: usize = 5;
const SL_SOFTNESS: usize = 6;
const SL_COLOUR: usize = 7;
const SL_INTENSITY: usize = SL_COLOUR + 4;
const SL_AMBIENT: usize = SL_INTENSITY + 1;
const SL_FALLOFF: usize = SL_INTENSITY + 2;
const SL_RENDER: usize = SL_INTENSITY + 3;
#[derive(Clone, Copy)]
struct SpotBeam {
    fx: f32,
    fy: f32,
    ax: f32,
    ay: f32,
    h: f32,
    inner: f32,
    outer: f32,
    tan_inner: f32,
    tan_outer: f32,
    falloff: f32,
    lit: f32,
    ambient: f32,
    r: f32,
    g: f32,
    b: f32,
    render: i32,
}
fn spot_beam_of(v: &[f32], context: &Context, width: i32, height: i32) -> SpotBeam {
    let area = box_of(context, width, height);
    let from = spot_at(area, v, 0, 30.0, 0.0);
    let to = spot_at(area, v, SL_TO, 50.0, 60.0);
    let (fx, fy) = (from.0 as f32, from.1 as f32);
    let outer = clamp(value(v, SL_CONE, 40.0), 1.0, 170.0) * 0.5 * 0.0174532925;
    let soft = max(clamp(value(v, SL_SOFTNESS, 30.0), 0.0, 100.0) / 100.0, 0.01);
    let inner = outer * (1.0 - soft);
    let a = clamp(value(v, SL_COLOUR + 3, 1.0), 0.0, 1.0);
    SpotBeam {
        fx,
        fy,
        ax: to.0 as f32 - fx,
        ay: to.1 as f32 - fy,
        h: clamp(value(v, SL_HEIGHT, 400.0), 1.0, 20000.0) * scale_of(context) as f32,
        inner,
        outer,
        tan_inner: inner.tan(),
        tan_outer: outer.tan(),
        falloff: clamp(value(v, SL_FALLOFF, 0.0), 0.0, 100.0) / 100.0,
        r: clamp(value(v, SL_COLOUR, 1.0), 0.0, 1.0),
        g: clamp(value(v, SL_COLOUR + 1, 0.95), 0.0, 1.0),
        b: clamp(value(v, SL_COLOUR + 2, 0.85), 0.0, 1.0),
        lit: clamp(value(v, SL_INTENSITY, 100.0), 0.0, 400.0) / 100.0 * a,
        ambient: clamp(value(v, SL_AMBIENT, 15.0), 0.0, 100.0) / 100.0,
        render: clamp(whole(v, SL_RENDER, 0), 0, 2),
    }
}
fn spot_inert_of(v: &[f32]) -> bool {
    let render = clamp(whole(v, SL_RENDER, 0), 0, 2);
    let dark = !(clamp(value(v, SL_INTENSITY, 100.0), 0.0, 400.0) > 0.0) || !(clamp(value(v, SL_COLOUR + 3, 1.0), 0.0, 1.0) > 0.0);
    dark && (render == 2 || (render == 0 && clamp(value(v, SL_AMBIENT, 15.0), 0.0, 100.0) >= 100.0))
}
unsafe extern "C" fn spotlight_inert(v: *const f32, n: i32) -> i32 {
    i32::from(spot_inert_of(values(v, n)))
}
/// Ambient only matters when the light shows the layer.
unsafe extern "C" fn spotlight_controls(v: *const f32, n: i32, parameter: i32) -> u32 {
    if parameter == 7 && clamp(whole(values(v, n), SL_RENDER, 0), 0, 2) != 0 {
        WFX_CONTROL_DIMMED
    } else {
        0
    }
}
/// How much of the beam reaches the point (px, py) on the layer, before Intensity.
#[inline(always)]
fn spot_light_at(k: &SpotBeam, px: f32, py: f32) -> f32 {
    let (rx, ry, rz) = (px - k.fx, py - k.fy, k.h);
    let cx = ry * k.h - rz * k.ay;
    let cy = rz * k.ax - rx * k.h;
    let cz = rx * k.ay - ry * k.ax;
    let side = (cx * cx + cy * cy + cz * cz).sqrt();
    let ahead = rx * k.ax + ry * k.ay + rz * k.h;
    if !(ahead > 0.0) {
        return 0.0;
    }
    let slope = side / ahead;
    if slope >= k.tan_outer {
        return 0.0;
    }
    let mut light = if slope <= k.tan_inner { 1.0 } else { 1.0 - smooth_edge(k.inner, k.outer, side.atan2(ahead)) };
    if k.falloff > 0.0 {
        let q = k.h / (rx * rx + ry * ry + k.h * k.h).sqrt();
        light *= 1.0 + (q * q * q - 1.0) * k.falloff;
    }
    light
}
unsafe extern "C" fn spotlight_process(
    pixels: *mut c_void,
    width: i32,
    height: i32,
    stride: i32,
    v: *const f32,
    n: i32,
    context: *const Context,
) -> i32 {
    let Some((v, context)) = begin(v, n, context) else { return 1 };
    if width <= 0 || height <= 0 || spot_inert_of(v) {
        return 0;
    }
    let k = spot_beam_of(v, &context, width, height);
    let place = raster_place(&context, width, height);
    let rows = Pixels::new(pixels, stride);
    each_row(rows, width, height, &context, #[inline(always)] |y, d| {
        let py = (place.y + y) as f32 + 0.5;
        for (x, o) in d.chunks_exact_mut(4).enumerate() {
            let lit = spot_light_at(&k, (place.x + x as i32) as f32 + 0.5, py) * k.lit;
            if k.render == 1 {
                o[0] = k.r;
                o[1] = k.g;
                o[2] = k.b;
                o[3] = clamp(lit, 0.0, 1.0);
            } else if k.render == 2 {
                o[0] = clamp(o[0] + lit * k.r, 0.0, 1.0);
                o[1] = clamp(o[1] + lit * k.g, 0.0, 1.0);
                o[2] = clamp(o[2] + lit * k.b, 0.0, 1.0);
            } else {
                o[0] = clamp(o[0] * (k.ambient + lit * k.r), 0.0, 1.0);
                o[1] = clamp(o[1] * (k.ambient + lit * k.g), 0.0, 1.0);
                o[2] = clamp(o[2] * (k.ambient + lit * k.b), 0.0, 1.0);
            }
        }
    });
    0
}
static LOUPE_PARAMETERS: Shared<[Parameter; 18]> = Shared([
    choice(c"shape", c"Shape", c"Circle\nRounded Square\nSquare", 3, 0),
    spot(c"center", c"Center", 50.0, 50.0),
    number(c"magnification", c"Magnification", 100.0, 2000.0, 200.0, 1.0, Some(c" %"), None),
    number(c"size", c"Size", 1.0, 5000.0, 120.0, 1.0, Some(c" px"), None),
    choice(c"sampling", c"Sampling", c"Smooth\nPixels", 2, 0),
    group(c"Glass", false),
    number(c"bulge", c"Lens Bulge", 0.0, 100.0, 0.0, 1.0, Some(c" %"), None),
    number(c"feather", c"Feather", 0.0, 1000.0, 0.0, 0.5, Some(c" px"), None),
    number(c"rim", c"Rim", 0.0, 200.0, 0.0, 0.5, Some(c" px"), None),
    color(c"rimColor", c"Rim Colour", 1.0, 1.0, 1.0, 1.0),
    group_end(),
    group(c"Call-Out", false),
    toggle(c"elsewhere", c"Show Elsewhere", false, None),
    spot(c"shownAt", c"Shown At", 75.0, 30.0),
    toggle(c"mark", c"Mark the Spot", true, None),
    group_end(),
    number(c"opacity", c"Opacity", 0.0, 100.0, 100.0, 1.0, Some(c" %"), None),
    choice(c"edges", c"Edges", c"Transparent\nClamp", 2, 0),
]);
static LOUPE_HELP: Shared<[*const c_char; 18]> = Shared([
    c"The glass's outline: round, a rounded square or a square".as_ptr(),
    c"The spot the glass magnifies, in percent of the layer (50, 50 is the middle)".as_ptr(),
    c"How many times larger the glass shows the picture: 200% is twice as large".as_ptr(),
    c"How far the glass reaches from its middle, in layer pixels".as_ptr(),
    c"Smooth blends between pixels; Pixels shows each magnified pixel as a square, for pixel art".as_ptr(),
    c"How the glass is made".as_ptr(),
    c"Swells the middle and crowds the rim, like a glass ball (0 is a flat reading glass)".as_ptr(),
    c"Fades the glass in from its edge over this many layer pixels".as_ptr(),
    c"A ring round the glass's edge, this many layer pixels wide (0 none)".as_ptr(),
    c"The ring's colour, and the mark's".as_ptr(),
    std::ptr::null(),
    c"The glass shown away from the spot it magnifies".as_ptr(),
    c"Puts the glass at Shown At, still magnifying Center: a zoomed call-out".as_ptr(),
    c"Where the glass is shown, in percent of the layer".as_ptr(),
    c"Rings the spot the glass magnifies, in Rim Colour".as_ptr(),
    std::ptr::null(),
    c"How strongly the glass and its ring show over the picture".as_ptr(),
    c"What the glass shows where it looks past the layer's edge: nothing, or the edge stretched".as_ptr(),
]);
const LOUPE_SHADER: &str = concat!(
    lens_glsl!(),
    r#"
float lpDistance(int shape, vec2 q, float R) {
  vec2 a = abs(q);
  if (shape == 0) return length(q) - R;
  if (shape == 2) return max(a.x, a.y) - R;
  float corner = R * .35;
  vec2 d = a - vec2(R - corner);
  return length(max(d, vec2(0.))) + min(max(d.x, d.y), 0.) - corner;
}
vec4 lpRead(vec2 at, bool pixels, bool edge) {
  if (!pixels) return lnSample(at, edge);
  ivec2 i = ivec2(floor(clamp(at, vec2(-4.), sourceSize + 4.)));
  if (edge) i = clamp(i, ivec2(0), ivec2(sourceSize) - 1);
  else if (i.x < 0 || i.y < 0 || i.x >= int(sourceSize.x) || i.y >= int(sourceSize.y)) return vec4(0.);
  vec4 t = wavyPixel(i);
  return vec4(t.rgb * t.a, t.a);
}
vec4 lpOver(vec4 base, vec4 rc, float a) { return vec4(rc.rgb * a, a) + base * (1. - a); }
vec4 wavyEffect(vec4 v, vec2 p, vec2 s) {
  float opacity = clamp(param_opacity, 0., 100.) / 100.;
  float m = clamp(param_magnification, 100., 2000.) / 100.;
  float bulge = clamp(param_bulge, 0., 100.) / 100. * .85;
  float rim = clamp(param_rim, 0., 200.);
  bool away = param_elsewhere;
  if (!(opacity > 0.) || (m == 1. && bulge == 0. && !(rim > 0.) && !away)) return v;
  float scale = lnScale();
  vec4 b = lnBox(s);
  vec2 looked = lnSpot(param_center, b);
  vec2 shown = away ? lnSpot(param_shownAt, b) : looked;
  float R = max(.5, clamp(param_size, 1., 5000.) * scale);
  int shape = clamp(param_shape, 0, 2);
  bool pixels = clamp(param_sampling, 0, 1) == 1;
  bool edge = clamp(param_edges, 0, 1) == 1;
  vec4 rc = clamp(param_rimColor, 0., 1.);
  vec4 base = vec4(v.rgb * v.a, v.a);
  bool touched = false;
  if (away && param_mark) {
    float w = max(1., rim * .5) * scale;
    float em = -lpDistance(shape, p - looked, R / m);
    float ring = clamp(-em + .5, 0., 1.) * clamp(w + em + .5, 0., 1.);
    if (ring > 0.) {
      base = lpOver(base, rc, ring * opacity * rc.a);
      touched = true;
    }
  }
  vec2 q = p - shown;
  float e = -lpDistance(shape, q, R);
  if (e > -.5) {
    float r = clamp((R - e) / R, 0., 1.);
    float g = 1. - bulge + bulge * r * r;
    vec4 seen = lpRead(looked + q / m * g, pixels, edge);
    float feather = clamp(param_feather, 0., 1000.) * scale;
    float cover = feather > 0. ? smoothstep(0., feather, e) : clamp(e + .5, 0., 1.);
    float c = cover * opacity;
    base = base * (1. - c) + seen * c;
    float rimWide = rim * scale;
    if (rimWide > 0.) base = lpOver(base, rc, clamp(e + .5, 0., 1.) * clamp(rimWide - e + .5, 0., 1.) * opacity * rc.a);
    touched = true;
  }
  return touched ? lnStraight(base) : v;
}"#,
    "\0"
);

static SPOT_PARAMETERS: Shared<[Parameter; 10]> = Shared([
    spot(c"from", c"From", 30.0, 0.0),
    spot(c"to", c"To", 50.0, 60.0),
    number(c"height", c"Height", 1.0, 20000.0, 400.0, 1.0, Some(c" px"), None),
    number(c"cone", c"Cone Angle", 1.0, 170.0, 40.0, 0.5, Some(c"°"), None),
    number(c"softness", c"Edge Softness", 0.0, 100.0, 30.0, 1.0, Some(c" %"), None),
    color(c"color", c"Colour", 1.0, 0.95, 0.85, 1.0),
    number(c"intensity", c"Intensity", 0.0, 400.0, 100.0, 1.0, Some(c" %"), None),
    number(c"ambient", c"Ambient", 0.0, 100.0, 15.0, 1.0, Some(c" %"), None),
    number(c"falloff", c"Falloff", 0.0, 100.0, 0.0, 1.0, Some(c" %"), None),
    choice(c"render", c"Render", c"Light the Layer\nLight Alone\nAdd the Light", 3, 0),
]);
static SPOT_HELP: Shared<[*const c_char; 10]> = Shared([
    c"The spot on the layer the light hangs above".as_ptr(),
    c"Where on the layer the light points".as_ptr(),
    c"How high above the layer the light hangs, in layer pixels: higher throws a rounder pool".as_ptr(),
    c"How wide the beam opens".as_ptr(),
    c"How softly the beam's rim fades out".as_ptr(),
    c"The light's colour".as_ptr(),
    c"How bright the light is".as_ptr(),
    c"How much of the layer shows outside the light".as_ptr(),
    c"How much the light dims the farther it travels and the more it glances off the layer".as_ptr(),
    c"Light the layer, draw just the pool of light, or lay the light over the layer".as_ptr(),
]);
const SPOT_SHADER: &str = concat!(
    lens_glsl!(),
    r#"
vec4 wavyEffect(vec4 v, vec2 p, vec2 s) {
  vec4 b = lnBox(s);
  vec2 hung = lnSpot(param_from, b), aim = lnSpot(param_to, b) - hung;
  float h = clamp(param_height, 1., 20000.) * lnScale();
  float outer = clamp(param_cone, 1., 170.) * .5 * .0174532925;
  float soft = max(clamp(param_softness, 0., 100.) / 100., .01);
  float inner = outer * (1. - soft);
  vec3 ray = vec3(p - hung, h);
  vec3 cr = vec3(ray.y * h - ray.z * aim.y, ray.z * aim.x - ray.x * h, ray.x * aim.y - ray.y * aim.x);
  float side = sqrt(cr.x * cr.x + cr.y * cr.y + cr.z * cr.z), ahead = ray.x * aim.x + ray.y * aim.y + ray.z * h;
  float light = ahead > 0. ? 1. - smoothstep(inner, outer, atan(side, ahead)) : 0.;
  float falloff = clamp(param_falloff, 0., 100.) / 100.;
  if (falloff > 0.) {
    float q = h / sqrt(ray.x * ray.x + ray.y * ray.y + h * h);
    light *= 1. + (q * q * q - 1.) * falloff;
  }
  vec4 tint = clamp(param_color, vec4(0.), vec4(1.));
  float lit = light * clamp(param_intensity, 0., 400.) / 100. * tint.a;
  int render = clamp(param_render, 0, 2);
  if (render == 1) return vec4(tint.rgb, clamp(lit, 0., 1.));
  if (render == 2) return vec4(clamp(v.rgb + lit * tint.rgb, 0., 1.), v.a);
  float ambient = clamp(param_ambient, 0., 100.) / 100.;
  return vec4(clamp(v.rgb * (ambient + lit * tint.rgb), 0., 1.), v.a);
}"#,
    "\0"
);

// ---- Halation and Lens Dirt ------------------------------------------------------------
// Both spread a light made of each pixel's brightness past a threshold: along
// the rows, then down the columns, a weight at a time.
const HA_SOFTNESS: usize = 1;
const HA_SPREAD: usize = 2;
const HA_COLOR: usize = 3;
const HA_AMOUNT: usize = HA_COLOR + 4;
const HA_AROUND: usize = HA_AMOUNT + 1;
const HA_HALO_ONLY: usize = HA_AMOUNT + 2;
/// The Gaussian's taps, at most 48 either side, spaced wider past that.
struct LightSpread {
    gap: i32,
    taps: i32,
    total: f32,
    weights: Vec<f32>,
}
fn light_spread(sigma: f32) -> LightSpread {
    let reach = trunc_i32((sigma * 3.0 - 0.001).ceil());
    let gap = max(1, reach.wrapping_add(47) / 48);
    let taps = reach / gap;
    let mut weights = vec![0.0f32; (2 * taps + 1).max(0) as usize];
    let mut total = 0.0f32;
    for j in -taps..=taps {
        let d = j.wrapping_mul(gap) as f32;
        let w = (-d * d / (2.0 * sigma * sigma)).exp();
        weights[(j + taps) as usize] = w;
        total += w;
    }
    LightSpread { gap, taps, total, weights }
}
/// Into `out` the sum of `count` rows of light, each times its weight, one after the
/// other: eight of them a time over the whole row, so that the sums are fetched and put
/// back once for the eight.
#[inline(always)]
fn gathered<'a>(out: &mut [f32], count: usize, tap: impl Fn(usize) -> (f32, &'a [f32])) {
    const AT_ONCE: usize = 8;
    out.fill(0.0);
    let width = out.len();
    let mut first = 0;
    while first + AT_ONCE <= count {
        let (mut weights, mut lines) = ([0.0f32; AT_ONCE], [std::ptr::null::<f32>(); AT_ONCE]);
        for k in 0..AT_ONCE {
            let (weight, line) = tap(first + k);
            assert!(line.len() >= width);
            (weights[k], lines[k]) = (weight, line.as_ptr());
        }
        for (x, o) in out.iter_mut().enumerate() {
            let mut sum = *o;
            for k in 0..AT_ONCE {
                // SAFETY: every line is as long as `out` at least, as made sure above.
                sum += weights[k] * unsafe { *lines[k].add(x) };
            }
            *o = sum;
        }
        first += AT_ONCE;
    }
    for k in first..count {
        let (weight, line) = tap(k);
        for (o, l) in out.iter_mut().zip(line) {
            *o += weight * *l;
        }
    }
}
/// One row of light spread along itself into `out`; beyond it is dark: `dark` is a
/// row with as much of that either side as the taps reach.
#[inline(always)]
fn spread_row(s: &LightSpread, light: &[f32], dark: &mut Vec<f32>, out: &mut [f32]) {
    let (width, reach) = (light.len(), (s.taps * s.gap) as usize);
    dark.resize(width + 2 * reach, 0.0);
    dark[reach..reach + width].copy_from_slice(light);
    let dark = &dark[..];
    gathered(out, s.weights.len(), #[inline(always)] |k| (s.weights[k], &dark[k * s.gap as usize..][..width]));
    for o in out.iter_mut() {
        *o /= s.total;
    }
}
/// The rows spread already, gathered down the columns about row `y`.
#[inline(always)]
fn spread_column(s: &LightSpread, across: &[f32], y: i32, width: i32, height: i32, column: &mut [f32]) {
    // The taps that lie on the picture: from the first at row 0 or under it to the last
    // above its end.
    let first = max(0, s.taps - y / s.gap);
    let last = min(2 * s.taps, s.taps + (height - 1 - y) / s.gap);
    let width = width as usize;
    gathered(column, (last - first + 1) as usize, #[inline(always)] |k| {
        let tap = first + k as i32;
        let from = (y + (tap - s.taps) * s.gap) as usize;
        (s.weights[tap as usize], &across[from * width..][..width])
    });
}
/// A pixel's light, premultiplied: its brightness, eased in past the threshold.
#[inline(always)]
fn light_past(edge: f32, soft: f32, p: &[f32]) -> f32 {
    if !(p[3] > 0.0) {
        return 0.0;
    }
    let l = (0.2126 * p[0] + 0.7152 * p[1] + 0.0722 * p[2]) / p[3];
    let w = if soft > 0.0 {
        smooth_edge(edge, edge + soft, l)
    } else if l < edge {
        0.0
    } else {
        1.0
    };
    l * w * p[3]
}
/// A glow of `tint` times `lens`, each at most 1, laid over the pixel as light is; its
/// cover is the most of the three. `lens` is nothing or more.
#[inline(always)]
fn lay_glow(p: &mut [f32], tint: &[f32; 3], lens: f32, alone: bool) {
    let most = max(max(tint[0], tint[1]), tint[2]);
    let p = &mut p[..4];
    // SAFETY: four numbers read and written, of the four there are.
    unsafe {
        let one = _mm_set1_ps(1.0);
        let glow = _mm_min_ps(_mm_mul_ps(_mm_setr_ps(tint[0], tint[1], tint[2], most), _mm_set1_ps(lens)), one);
        if alone {
            _mm_storeu_ps(p.as_mut_ptr(), glow);
            return;
        }
        let was = _mm_loadu_ps(p.as_ptr());
        // (Its cover is not kept to 1 first.)
        let held = _mm_min_ps(was, _mm_setr_ps(1.0, 1.0, 1.0, f32::INFINITY));
        _mm_storeu_ps(p.as_mut_ptr(), _mm_add_ps(was, _mm_mul_ps(glow, _mm_sub_ps(one, held))));
    }
}
fn halation_amount(v: &[f32]) -> f32 {
    clamp(value(v, HA_AMOUNT, 100.0), 0.0, 400.0) / 100.0
}
unsafe extern "C" fn halation_inert(v: *const f32, n: i32) -> i32 {
    i32::from(!(halation_amount(values(v, n)) > 0.0))
}
unsafe extern "C" fn halation_reach(v: *const f32, n: i32, _scale: f64) -> f64 {
    let v = values(v, n);
    if !(halation_amount(v) > 0.0) {
        return 0.0;
    }
    let spread = clamp(f64::from(value(v, HA_SPREAD, 25.0)), 0.0, 200.0);
    ((spread + 1.0) / 8.0).ceil() * 8.0
}
unsafe extern "C" fn halation_shader_passes(_v: *const f32, _n: i32, _context: *const Context) -> i32 {
    2
}
unsafe extern "C" fn halation_process(
    pixels: *mut c_void,
    width: i32,
    height: i32,
    stride: i32,
    v: *const f32,
    n: i32,
    context: *const Context,
) -> i32 {
    let Some((v, context)) = begin(v, n, context) else { return 1 };
    if width <= 0 || height <= 0 || !(halation_amount(v) > 0.0) {
        return 0;
    }
    let scale = scale_of(&context) as f32;
    let edge = clamp(value(v, 0, 70.0), 0.0, 100.0) / 100.0;
    let soft = clamp(value(v, HA_SOFTNESS, 15.0), 0.0, 50.0) / 100.0;
    let sigma = max(clamp(value(v, HA_SPREAD, 25.0), 0.0, 200.0) * scale / 3.0, 0.3);
    let amount = halation_amount(v);
    let tint = [
        max(value(v, HA_COLOR, 1.0), 0.0),
        max(value(v, HA_COLOR + 1, 0.23), 0.0),
        max(value(v, HA_COLOR + 2, 0.08), 0.0),
    ];
    let around = value(v, HA_AROUND, 1.0) > 0.5;
    let halo_only = value(v, HA_HALO_ONLY, 0.0) > 0.5;
    let s = light_spread(sigma);
    let w = width as usize;
    let count = w * height as usize;
    let mut lit_buffer = Scratch::new(count);
    let mut across_buffer = Scratch::new(count);
    let lit = Shared32(lit_buffer.as_mut_ptr());
    let across = Shared32(across_buffer.as_mut_ptr());
    let rows = Pixels::new(pixels, stride);
    for_rows(&context, height, #[inline(always)] |begin, end| {
        let mut dark = Vec::new();
        for y in begin..end {
            // SAFETY: row y of the layer and of both buffers, this worker's alone.
            let (source, l, o) = unsafe {
                (
                    rows.floats(y, w * 4),
                    std::slice::from_raw_parts_mut(lit.at(y as usize * w), w),
                    std::slice::from_raw_parts_mut(across.at(y as usize * w), w),
                )
            };
            for x in 0..w {
                l[x] = light_past(edge, soft, &source[x * 4..x * 4 + 4]);
            }
            spread_row(&s, l, &mut dark, o);
        }
    });
    let (lit, across) = (lit_buffer.as_slice(), across_buffer.as_slice());
    for_rows(&context, height, #[inline(always)] |begin, end| {
        let mut column = vec![0.0f32; w];
        for y in begin..end {
            spread_column(&s, across, y, width, height, &mut column);
            // SAFETY: row y of the layer, this worker's alone.
            let d = unsafe { rows.floats(y, w * 4) };
            let l = &lit[y as usize * w..(y as usize + 1) * w];
            for (x, p) in d.chunks_exact_mut(4).enumerate() {
                let mut halo = column[x] / s.total * amount;
                if around {
                    halo = max(halo - l[x] * amount, 0.0);
                }
                lay_glow(p, &tint, halo, halo_only);
            }
        }
    });
    0
}
const DT_SOFTNESS: usize = 1;
const DT_SPREAD: usize = 2;
const DT_SMUDGES: usize = 3;
const DT_SPECKS: usize = 4;
const DT_SIZE: usize = 5;
const DT_SEED: usize = 6;
const DT_COLOR: usize = 7;
const DT_AMOUNT: usize = DT_COLOR + 4;
const DT_DIRT_ONLY: usize = DT_AMOUNT + 1;
#[derive(Clone, Copy)]
struct DirtLook {
    smudges: f32,
    specks: f32,
    size: f32,
    seed: f32,
}
/// One octave of the shaders' wavyNoise (SDK 10), smooth value noise between whole points,
/// along a row of the layer: what is the same all along it.
#[derive(Clone, Copy)]
struct SmudgeRow {
    strength: f32,
    size: f32,
    from: f32,
    /// The upper and the lower corners' row and the seed, hashed.
    rows: [u32; 2],
    down: f32,
}
impl SmudgeRow {
    #[inline(always)]
    fn new(strength: f32, size: f32, from: f32, y: f32, seed: f32) -> SmudgeRow {
        let y = y / size + from;
        let top = y.floor();
        let (f, row) = (y - top, trunc_i32(top));
        let hashed = |row: i32| wavy_hash(row as u32 ^ wavy_hash(seed.to_bits()));
        SmudgeRow { strength, size, from, rows: [hashed(row), hashed(row.wrapping_add(1))], down: f * f * (3.0 - 2.0 * f) }
    }
    /// The noise at a run of places on that row.
    #[inline(always)]
    fn noise(&self, x: &Run) -> Run {
        let (mut across, mut left) = ([0.0f32; RUN], [0i32; RUN]);
        for k in 0..RUN {
            let x = x[k] / self.size + self.from;
            let whole = x.floor();
            let f = x - whole;
            across[k] = f * f * (3.0 - 2.0 * f);
            left[k] = whole_of(whole);
        }
        let mut sides = [[0.0f32; RUN]; 2];
        for (side, &row) in sides.iter_mut().zip(&self.rows) {
            for k in 0..RUN {
                side[k] = mixf(hashed_on(row, left[k]), hashed_on(row, left[k].wrapping_add(1)), across[k]);
            }
        }
        run(#[inline(always)] |k| mixf(sides[0][k], sides[1][k], self.down))
    }
}
/// `wavy_random` at column `x` of a row whose number is hashed with the seed already.
#[inline(always)]
fn hashed_on(row: u32, x: i32) -> f32 {
    ((wavy_hash(x as u32 ^ row) >> 8) as i32) as f32 * (1.0 / 16777216.0)
}
/// The lens's dirt along a row of the layer, in layer pixels.
struct DirtRow {
    look: DirtLook,
    y: f32,
    smudges: [SmudgeRow; 3],
    cell: f32,
    /// The cells' upper edge, and their row hashed with each of the five seeds.
    top: f32,
    rows: [u32; 5],
}
impl DirtRow {
    #[inline(always)]
    fn new(k: &DirtLook, y: f32) -> DirtRow {
        let (a, b, c) = (140.0 * k.size, 55.0 * k.size, 21.0 * k.size);
        let cell = 26.0 * k.size;
        let top = (y / cell).floor();
        let mut rows = [0u32; 5];
        for (row, more) in rows.iter_mut().zip([1.5, 2.5, 3.5, 4.5, 5.5f32]) {
            *row = wavy_hash(trunc_i32(top) as u32 ^ wavy_hash((k.seed + more).to_bits()));
        }
        let smudges = [
            SmudgeRow::new(0.55, a, 0.0, y, k.seed),
            SmudgeRow::new(0.3, b, 17.3, y, k.seed),
            SmudgeRow::new(0.15, c, 41.7, y, k.seed),
        ];
        DirtRow { look: *k, y, smudges, cell, top, rows }
    }
    /// The dirt at a run of places on it: 0 clean, 1 thick.
    #[inline(always)]
    fn at(&self, x: &Run) -> Run {
        let k = &self.look;
        let mut dirt = [0.0f32; RUN];
        if k.smudges > 0.0 {
            let [a, b, c] = &self.smudges;
            let (na, nb, nc) = (a.noise(x), b.noise(x), c.noise(x));
            for i in 0..RUN {
                let s = a.strength * na[i] + b.strength * nb[i] + c.strength * nc[i];
                dirt[i] += k.smudges * smooth_edge(0.4, 0.75, s);
            }
        }
        if k.specks > 0.0 {
            let (cell, rows) = (self.cell, &self.rows);
            let (mut left, mut column) = ([0.0f32; RUN], [0i32; RUN]);
            for i in 0..RUN {
                left[i] = (x[i] / cell).floor();
                column[i] = whole_of(left[i]);
            }
            let chosen = run(#[inline(always)] |i| hashed_on(rows[0], column[i]));
            if any(#[inline(always)] |i| chosen[i] < k.specks) {
                for i in 0..RUN {
                    let r = (1.0 + 3.0 * hashed_on(rows[1], column[i])) * k.size;
                    let ox = left[i] * cell + r + hashed_on(rows[2], column[i]) * (cell - 2.0 * r);
                    let oy = self.top * cell + r + hashed_on(rows[3], column[i]) * (cell - 2.0 * r);
                    let d = ((x[i] - ox) * (x[i] - ox) + (self.y - oy) * (self.y - oy)).sqrt();
                    let speck = (1.0 - smooth_edge(0.4 * r, r, d)) * (0.5 + 0.5 * hashed_on(rows[4], column[i]));
                    dirt[i] += if chosen[i] < k.specks { speck } else { 0.0 };
                }
            }
        }
        run(#[inline(always)] |i| min(dirt[i], 1.0))
    }
}
fn dirt_amount(v: &[f32]) -> f32 {
    clamp(value(v, DT_AMOUNT, 100.0), 0.0, 400.0) / 100.0
}
unsafe extern "C" fn dirt_inert(v: *const f32, n: i32) -> i32 {
    i32::from(!(dirt_amount(values(v, n)) > 0.0))
}
/// The light on the dirt comes from as far off as it spreads.
unsafe extern "C" fn dirt_reads_beneath(v: *const f32, n: i32, _scale: f64, _: *const Context) -> f64 {
    clamp(f64::from(value(values(v, n), DT_SPREAD, 200.0)), 0.0, 1000.0) + 1.0
}
unsafe extern "C" fn dirt_shader_passes(_v: *const f32, _n: i32, _context: *const Context) -> i32 {
    2
}
unsafe extern "C" fn dirt_process(
    pixels: *mut c_void,
    width: i32,
    height: i32,
    stride: i32,
    v: *const f32,
    n: i32,
    context: *const Context,
) -> i32 {
    let Some((v, context)) = begin(v, n, context) else { return 1 };
    if width <= 0 || height <= 0 || !(dirt_amount(v) > 0.0) {
        return 0;
    }
    let scale = scale_of(&context) as f32;
    let edge = clamp(value(v, 0, 50.0), 0.0, 100.0) / 100.0;
    let soft = clamp(value(v, DT_SOFTNESS, 20.0), 0.0, 50.0) / 100.0;
    let sigma = max(clamp(value(v, DT_SPREAD, 200.0), 0.0, 1000.0) * scale / 3.0, 0.3);
    let k = DirtLook {
        smudges: clamp(value(v, DT_SMUDGES, 60.0), 0.0, 100.0) / 100.0,
        specks: clamp(value(v, DT_SPECKS, 40.0), 0.0, 100.0) / 100.0,
        size: clamp(value(v, DT_SIZE, 100.0), 10.0, 400.0) / 100.0,
        seed: clamp(value(v, DT_SEED, 1.0), 0.0, 9999.0).floor(),
    };
    let amount = dirt_amount(v);
    let tint = [
        max(value(v, DT_COLOR, 1.0), 0.0),
        max(value(v, DT_COLOR + 1, 0.96), 0.0),
        max(value(v, DT_COLOR + 2, 0.88), 0.0),
    ];
    let dirt_only = value(v, DT_DIRT_ONLY, 0.0) > 0.5;
    let s = light_spread(sigma);
    // The dirt lies on the layer, measured from its middle in layer pixels:
    // Dirt Size grows it about the middle, and it stays put on the layer.
    let (mid_x, mid_y) = middle_of(box_of(&context, width, height));
    let place = raster_place(&context, width, height);
    let w = width as usize;
    let mut across_buffer = Scratch::new(w * height as usize);
    let across = Shared32(across_buffer.as_mut_ptr());
    let rows = Pixels::new(pixels, stride);
    for_rows(&context, height, #[inline(always)] |begin, end| {
        let (mut lit, mut dark) = (vec![0.0f32; w], Vec::new());
        for y in begin..end {
            // SAFETY: row y of the layer and of the buffer, this worker's alone.
            let (source, o) =
                unsafe { (rows.floats(y, w * 4), std::slice::from_raw_parts_mut(across.at(y as usize * w), w)) };
            for x in 0..w {
                lit[x] = light_past(edge, soft, &source[x * 4..x * 4 + 4]);
            }
            spread_row(&s, &lit, &mut dark, o);
        }
    });
    let across = across_buffer.as_slice();
    for_rows(&context, height, #[inline(always)] |begin, end| {
        let mut column = vec![0.0f32; w];
        for y in begin..end {
            spread_column(&s, across, y, width, height, &mut column);
            // SAFETY: row y of the layer, this worker's alone.
            let d = unsafe { rows.floats(y, w * 4) };
            let dirt = DirtRow::new(&k, ((place.y + y) as f32 + 0.5 - mid_y) / scale);
            for (first, p) in d.chunks_mut(RUN * 4).enumerate() {
                let first = first * RUN;
                let (mut reaching, light) = ([0.0f32; RUN], &column[first..min(first + RUN, w)]);
                for (r, l) in reaching.iter_mut().zip(light) {
                    *r = *l / s.total * 4.0 * amount;
                }
                let mut lens = [0.0f32; RUN];
                if any(#[inline(always)] |k| reaching[k] > 0.0) {
                    let dirt = dirt.at(&run(#[inline(always)] |k| ((place.x + (first + k) as i32) as f32 + 0.5 - mid_x) / scale));
                    for k in 0..RUN {
                        lens[k] = if reaching[k] > 0.0 { min(reaching[k] * dirt[k], 1.0) } else { 0.0 };
                    }
                }
                for (p, lens) in p.chunks_exact_mut(4).zip(lens) {
                    lay_glow(p, &tint, lens, dirt_only);
                }
            }
        }
    });
    0
}
static HALATION_PARAMETERS: Shared<[Parameter; 7]> = Shared([
    number(c"threshold", c"Threshold", 0.0, 100.0, 70.0, 1.0, Some(c" %"), None),
    number(c"softness", c"Softness", 0.0, 50.0, 15.0, 1.0, Some(c" %"), None),
    number(c"spread", c"Spread", 0.0, 200.0, 25.0, 0.5, Some(c" px"), None),
    color(c"color", c"Colour", 1.0, 0.23, 0.08, 1.0),
    number(c"amount", c"Amount", 0.0, 400.0, 100.0, 1.0, Some(c" %"), None),
    toggle(c"around", c"Around Highlights Only", true, None),
    toggle(c"haloOnly", c"Halo Only", false, None),
]);
static HALATION_HELP: Shared<[*const c_char; 7]> = Shared([
    c"How bright a part of the picture must be to leave a fringe: a lamp, the sun, a window, a white shirt in sun".as_ptr(),
    c"How gradually the fringe comes in below Threshold (0 is all or nothing)".as_ptr(),
    c"How far the fringe spreads round a light, in layer pixels".as_ptr(),
    c"The fringe's colour: on film a warm red, the colour of its red-sensitive layer".as_ptr(),
    c"How strong the fringe is".as_ptr(),
    c"Leave each light as it is and lay the fringe only round it; off, the lights warm up under it too".as_ptr(),
    c"Show the fringe alone, without the layer".as_ptr(),
]);
const HALATION_SHADER: &str = concat!(
    lens_glsl!(),
    r#"
float haLight(vec4 c) {
  float edge = clamp(param_threshold, 0., 100.) / 100., soft = clamp(param_softness, 0., 50.) / 100.;
  float l = wavyLuma(c.rgb);
  float w = soft > 0. ? smoothstep(edge, edge + soft, l) : (l < edge ? 0. : 1.);
  return l * w * c.a;
}
vec4 wavyEffect(vec4 v, vec2 p, vec2 s) {
  float sigma = max(clamp(param_spread, 0., 200.) * lnScale() / 3., .3);
  int reach = int(ceil(sigma * 3. - .001)), gap = max(1, (reach + 47) / 48), taps = reach / gap;
  ivec2 q = ivec2(p), along = wavyPass == 0 ? ivec2(1, 0) : ivec2(0, 1);
  float sum = 0., total = 0.;
  for (int j = -taps; j <= taps; ++j) {
    float d = float(j * gap), w = exp(-d * d / (2. * sigma * sigma));
    vec4 t = wavyPixel(q + along * (j * gap));
    sum += w * (wavyPass == 0 ? haLight(t) : t.r);
    total += w;
  }
  float spread = sum / total;
  if (wavyPass == 0) return vec4(spread, 0., 0., 1.);
  float amount = clamp(param_amount, 0., 400.) / 100.;
  vec4 o = wavyOriginal(q);
  float halo = spread * amount;
  if (param_around) halo = max(halo - haLight(o) * amount, 0.);
  vec3 glow = min(max(param_color.rgb, vec3(0.)) * halo, vec3(1.));
  float most = max(glow.r, max(glow.g, glow.b));
  vec4 base = param_haloOnly ? vec4(0.) : wavyPremultiply(o);
  return wavyUnpremultiply(vec4(base.rgb + glow * (1. - min(base.rgb, vec3(1.))), base.a + most * (1. - base.a)));
}"#,
    "\0"
);

static DIRT_PARAMETERS: Shared<[Parameter; 10]> = Shared([
    number(c"threshold", c"Threshold", 0.0, 100.0, 50.0, 1.0, Some(c" %"), None),
    number(c"softness", c"Softness", 0.0, 50.0, 20.0, 1.0, Some(c" %"), None),
    number(c"spread", c"Light Spread", 0.0, 1000.0, 200.0, 1.0, Some(c" px"), None),
    number(c"smudges", c"Smudges", 0.0, 100.0, 60.0, 1.0, Some(c" %"), None),
    number(c"specks", c"Specks", 0.0, 100.0, 40.0, 1.0, Some(c" %"), None),
    number(c"size", c"Dirt Size", 10.0, 400.0, 100.0, 1.0, Some(c" %"), None),
    number(c"seed", c"Seed", 0.0, 9999.0, 1.0, 1.0, None, None),
    color(c"color", c"Colour", 1.0, 0.96, 0.88, 1.0),
    number(c"amount", c"Amount", 0.0, 400.0, 100.0, 1.0, Some(c" %"), None),
    toggle(c"dirtOnly", c"Dirt Only", false, None),
]);
static DIRT_HELP: Shared<[*const c_char; 10]> = Shared([
    c"How bright a part of the picture must be to light up the dirt: a lamp, the sun, a bright sky".as_ptr(),
    c"How gradually the light comes in below Threshold (0 is all or nothing)".as_ptr(),
    c"How far across the lens a light reaches, in layer pixels: a light lights dirt this far from it".as_ptr(),
    c"Soft blotches of grease and fingerprints on the lens".as_ptr(),
    c"Small soft dots of dust on the lens".as_ptr(),
    c"How large the blotches and dots are".as_ptr(),
    c"Another lens: the same amount of dirt, in other places".as_ptr(),
    c"The colour the lit dirt takes".as_ptr(),
    c"How strongly the dirt shows where light falls across it".as_ptr(),
    c"Show the lit dirt alone, without the layer".as_ptr(),
]);
const DIRT_SHADER: &str = concat!(
    lens_glsl!(),
    r#"
float ldLight(vec4 c) {
  float edge = clamp(param_threshold, 0., 100.) / 100., soft = clamp(param_softness, 0., 50.) / 100.;
  float l = wavyLuma(c.rgb);
  float w = soft > 0. ? smoothstep(edge, edge + soft, l) : (l < edge ? 0. : 1.);
  return l * w * c.a;
}
float ldDirt(vec2 q) {
  float z = clamp(param_size, 10., 400.) / 100., seed = floor(clamp(param_seed, 0., 9999.));
  float smudges = clamp(param_smudges, 0., 100.) / 100., specks = clamp(param_specks, 0., 100.) / 100.;
  float dirt = 0.;
  if (smudges > 0.) {
    float a = 140. * z, b = 55. * z, c = 21. * z;
    float s = .55 * wavyNoise(q / a, seed) + .3 * wavyNoise(q / b + 17.3, seed) + .15 * wavyNoise(q / c + 41.7, seed);
    dirt += smudges * smoothstep(.4, .75, s);
  }
  if (specks > 0.) {
    float cell = 26. * z;
    vec2 f = floor(q / cell);
    if (wavyRandom(f, seed + 1.5) < specks) {
      float r = (1. + 3. * wavyRandom(f, seed + 2.5)) * z;
      vec2 o = f * cell + r + vec2(wavyRandom(f, seed + 3.5), wavyRandom(f, seed + 4.5)) * (cell - 2. * r);
      float d = length(q - o);
      dirt += (1. - smoothstep(.4 * r, r, d)) * (.5 + .5 * wavyRandom(f, seed + 5.5));
    }
  }
  return min(dirt, 1.);
}
vec4 wavyEffect(vec4 v, vec2 p, vec2 s) {
  float sigma = max(clamp(param_spread, 0., 1000.) * lnScale() / 3., .3);
  int reach = int(ceil(sigma * 3. - .001)), gap = max(1, (reach + 47) / 48), taps = reach / gap;
  ivec2 q = ivec2(p), along = wavyPass == 0 ? ivec2(1, 0) : ivec2(0, 1);
  float sum = 0., total = 0.;
  for (int j = -taps; j <= taps; ++j) {
    float d = float(j * gap), w = exp(-d * d / (2. * sigma * sigma));
    vec4 t = wavyPixel(q + along * (j * gap));
    sum += w * (wavyPass == 0 ? ldLight(t) : t.r);
    total += w;
  }
  float spread = sum / total;
  if (wavyPass == 0) return vec4(spread, 0., 0., 1.);
  float amount = clamp(param_amount, 0., 400.) / 100.;
  float reaching = spread * 4. * amount;
  vec3 glow = vec3(0.);
  if (reaching > 0.) {
    vec4 b = lnBox(s);
    float lens = min(reaching * ldDirt((p - (b.xy + b.zw * .5)) / lnScale()), 1.);
    glow = min(max(param_color.rgb, vec3(0.)) * lens, vec3(1.));
  }
  float most = max(glow.r, max(glow.g, glow.b));
  vec4 base = param_dirtOnly ? vec4(0.) : wavyPremultiply(wavyOriginal(q));
  return wavyUnpremultiply(vec4(base.rgb + glow * (1. - min(base.rgb, vec3(1.))), base.a + most * (1. - base.a)));
}"#,
    "\0"
);

// ---- Fractal Set ---------------------------------------------------------------------------
// The Mandelbrot set, or a Julia set, laid over the layer, coloured by how
// soon each point of the plane runs off. Doubles on the processor.
const FS_CENTRE_X: usize = 1;
const FS_CENTRE_Y: usize = 2;
const FS_ZOOM: usize = 3;
const FS_ROTATION: usize = 4;
const FS_JULIA_X: usize = 5;
const FS_JULIA_Y: usize = 6;
const FS_ITERATIONS: usize = 7;
const FS_PALETTE: usize = 8;
const FS_COLOUR_A: usize = 9;
const FS_COLOUR_B: usize = FS_COLOUR_A + 4;
const FS_INSIDE: usize = FS_COLOUR_B + 4;
const FS_BANDS: usize = FS_INSIDE + 4;
const FS_SHIFT: usize = FS_BANDS + 1;
const FS_CYCLE: usize = FS_BANDS + 2;
const FS_SMOOTH: usize = FS_BANDS + 3;
const FS_EDGES: usize = FS_BANDS + 4;
const FS_OPACITY: usize = FS_BANDS + 5;
const FS_MODE: usize = FS_BANDS + 6;
/// Past this Zoom the card's single precision shows its steps.
const FRACTAL_CARD_ZOOM: f32 = 12.0;
/// Five stops a palette, run there and back so the bands meet without a seam
/// (Rainbow goes round the hues instead; Two Colours runs between A and B).
const FRACTAL_STOPS: [[[f32; 3]; 5]; 5] = [
    [[0.0, 0.0, 0.0], [0.5, 0.0, 0.02], [1.0, 0.42, 0.0], [1.0, 0.88, 0.3], [1.0, 1.0, 1.0]],
    [[0.0, 0.01, 0.06], [0.0, 0.18, 0.45], [0.1, 0.55, 0.9], [0.65, 0.92, 1.0], [1.0, 1.0, 1.0]],
    [[0.0, 0.0, 0.0]; 5],
    [[0.04, 0.0, 0.12], [0.45, 0.0, 0.65], [1.0, 0.15, 0.55], [1.0, 0.65, 0.25], [1.0, 1.0, 0.75]],
    [[0.0, 0.0, 0.0], [0.25, 0.25, 0.25], [0.5, 0.5, 0.5], [0.75, 0.75, 0.75], [1.0, 1.0, 1.0]],
];
struct FractalLook {
    julia: bool,
    smooth: bool,
    edges: bool,
    mid_x: f64,
    mid_y: f64,
    cx: f64,
    cy: f64,
    cos_a: f64,
    sin_a: f64,
    unit: f64,
    jx: f64,
    jy: f64,
    bands: f64,
    iterations: i32,
    palette: i32,
    mode: i32,
    a: [f32; 3],
    b: [f32; 3],
    inside: [f32; 4],
    shift: f32,
    opacity: f32,
}
fn fractal_opacity(v: &[f32]) -> f32 {
    clamp(divided(v, FS_OPACITY, 100.0, 100.0), 0.0, 1.0)
}
fn fractal_look(v: &[f32], area: Area, seconds: f64) -> FractalLook {
    let julia = whole(v, 0, 0) == 1;
    // Three of the plane's units across the layer's shorter side at Zoom 0.
    let zoom = clamp(value(v, FS_ZOOM, 0.0), -2.0, 20.0);
    let a = f64::from(value(v, FS_ROTATION, 0.0)) * 0.0174532925199433;
    let (default_a, default_b) = ([0.1f32, 0.0, 0.3], [1.0f32, 0.8, 0.3]);
    let mut colour_a = [0.0f32; 3];
    let mut colour_b = [0.0f32; 3];
    for c in 0..3 {
        colour_a[c] = clamp(value(v, FS_COLOUR_A + c, default_a[c]), 0.0, 1.0);
        colour_b[c] = clamp(value(v, FS_COLOUR_B + c, default_b[c]), 0.0, 1.0);
    }
    let mut inside = [0.0f32; 4];
    for c in 0..4 {
        inside[c] = clamp(value(v, FS_INSIDE + c, if c == 3 { 1.0 } else { 0.0 }), 0.0, 1.0);
    }
    // Colour Shift and Cycle Speed in rounds of the palette, the time's share kept to one round.
    let cycled = f64::from(value(v, FS_CYCLE, 0.0)) / 100.0 * seconds;
    FractalLook {
        julia,
        mid_x: area.x + area.w * 0.5,
        mid_y: area.y + area.h * 0.5,
        cx: (if julia { 0.0 } else { -0.5 }) + f64::from(clamp(value(v, FS_CENTRE_X, 0.0), -4.0, 4.0)),
        cy: f64::from(clamp(value(v, FS_CENTRE_Y, 0.0), -4.0, 4.0)),
        unit: 3.0 / max(1e-6, min(area.w, area.h)) / f64::from(zoom).exp2(),
        cos_a: a.cos(),
        sin_a: a.sin(),
        jx: f64::from(clamp(value(v, FS_JULIA_X, -0.8), -2.0, 2.0)),
        jy: f64::from(clamp(value(v, FS_JULIA_Y, 0.156), -2.0, 2.0)),
        iterations: clamp(whole(v, FS_ITERATIONS, 150), 10, 2000),
        palette: clamp(whole(v, FS_PALETTE, 0), 0, 5),
        a: colour_a,
        b: colour_b,
        inside,
        bands: f64::from(clamp(value(v, FS_BANDS, 24.0), 1.0, 1000.0)),
        shift: (f64::from(value(v, FS_SHIFT, 0.0)) / 100.0 + (cycled - cycled.floor())) as f32,
        smooth: value(v, FS_SMOOTH, 1.0) > 0.5,
        edges: value(v, FS_EDGES, 0.0) > 0.5,
        opacity: fractal_opacity(v),
        mode: clamp(whole(v, FS_MODE, 0), 0, 3),
    }
}
unsafe extern "C" fn fractal_inert(v: *const f32, n: i32) -> i32 {
    i32::from(fractal_opacity(values(v, n)) <= 0.0)
}
unsafe extern "C" fn fractal_varies(v: *const f32, n: i32) -> i32 {
    let v = values(v, n);
    i32::from(value(v, FS_CYCLE, 0.0) != 0.0 && !(fractal_opacity(v) <= 0.0))
}
unsafe extern "C" fn fractal_shader_passes(v: *const f32, n: i32, _context: *const Context) -> i32 {
    i32::from(clamp(value(values(v, n), FS_ZOOM, 0.0), -2.0, 20.0) <= FRACTAL_CARD_ZOOM)
}
unsafe extern "C" fn fractal_controls(v: *const f32, n: i32, parameter: i32) -> u32 {
    let v = values(v, n);
    let dimmed = match parameter {
        6 | 7 => whole(v, 0, 0) != 1,
        12 | 13 => whole(v, FS_PALETTE, 0) != 5,
        _ => false,
    };
    if dimmed {
        WFX_CONTROL_DIMMED
    } else {
        0
    }
}
/// How many points are followed at a time.
const FRACTAL_POINTS: usize = 8;
/// How long each point takes to run off -- past 256 from the middle, far enough for the
/// smoothing to hold -- or -1 for one that never does; those not `wanted` are not followed.
///
/// A point's every step waits for the one before it, so they are followed side by side,
/// each until it runs off, and all until the last of them has.
#[inline(always)]
fn fractal_escapes(
    k: &FractalLook,
    px: &[f64; FRACTAL_POINTS],
    py: &[f64; FRACTAL_POINTS],
    wanted: &[bool; FRACTAL_POINTS],
) -> [f64; FRACTAL_POINTS] {
    const POINTS: usize = FRACTAL_POINTS;
    /// Steps taken before it is asked whether any is still on its way.
    const STEPS: i32 = 4;
    const OFF: f64 = 65536.0;
    // Of each how far from the middle it was, squared, at the first step it was off and
    // until then at the last one; and how many steps it was not.
    let (mut far, mut steps) = ([0.0f64; POINTS], [0.0f64; POINTS]);
    let (mut zr, mut zi, mut cr, mut ci) = ([0.0f64; POINTS], [0.0f64; POINTS], *px, *py);
    let mut never = [false; POINTS];
    if k.julia {
        (zr, zi) = (*px, *py);
        (cr, ci) = ([k.jx; POINTS], [k.jy; POINTS]);
    } else {
        // The two biggest parts of the Mandelbrot set never run off: not followed.
        for i in 0..POINTS {
            let (px, py) = (px[i], py[i]);
            let xq = px - 0.25;
            let q = xq * xq + py * py;
            never[i] = (q * (q + xq) <= 0.25 * py * py) | ((px + 1.0) * (px + 1.0) + py * py <= 0.0625);
        }
    }
    for i in 0..POINTS {
        never[i] |= !wanted[i];
        far[i] = if never[i] { f64::INFINITY } else { 0.0 };
    }
    let mut left = k.iterations;
    while left > 0 {
        for _ in 0..min(left, STEPS) {
            for i in 0..POINTS {
                let (x2, y2) = (zr[i] * zr[i], zi[i] * zi[i]);
                far[i] = if far[i] <= OFF { x2 + y2 } else { far[i] };
                steps[i] += if far[i] <= OFF { 1.0 } else { 0.0 };
                zi[i] = 2.0 * zr[i] * zi[i] + ci[i];
                zr[i] = x2 - y2 + cr[i];
            }
        }
        left -= STEPS;
        let mut going = false;
        for i in 0..POINTS {
            going |= far[i] <= OFF;
        }
        if !going {
            break;
        }
    }
    let mut out = [-1.0f64; POINTS];
    for i in 0..POINTS {
        if !never[i] && far[i] > OFF {
            out[i] = if k.smooth { steps[i] + 1.0 - log2(0.5 * log2(far[i])) } else { steps[i] };
        }
    }
    out
}
/// The logarithm to the base 2, without a call.
#[inline(always)]
fn log2(x: f64) -> f64 {
    quick::ln(x) * std::f64::consts::LOG2_E
}
/// The palette's colour at t, in rounds.
#[inline(always)]
fn fractal_colour(k: &FractalLook, t: f32) -> [f32; 3] {
    let mut out = [0.0f32; 3];
    if k.palette == 2 {
        for c in 0..3 {
            out[c] = 0.5 + 0.5 * quick::cos(f64::from(6.28318530718f32 * (t + c as f32 / 3.0))) as f32;
        }
        return out;
    }
    let u = 1.0 - (2.0 * (t - t.floor()) - 1.0).abs();
    if k.palette == 5 {
        for c in 0..3 {
            out[c] = k.a[c] + (k.b[c] - k.a[c]) * u;
        }
        return out;
    }
    let f = u * 4.0;
    let i = clamp(trunc_i32(f), 0, 3) as usize;
    let w = f - i as f32;
    let stops = &FRACTAL_STOPS[k.palette as usize];
    for c in 0..3 {
        out[c] = stops[i][c] + (stops[i + 1][c] - stops[i][c]) * w;
    }
    out
}
unsafe extern "C" fn fractal_process(
    pixels: *mut c_void,
    width: i32,
    height: i32,
    stride: i32,
    v: *const f32,
    n: i32,
    context: *const Context,
) -> i32 {
    let Some((v, context)) = begin(v, n, context) else { return 1 };
    if width <= 0 || height <= 0 || fractal_opacity(v) <= 0.0 {
        return 0;
    }
    let k = fractal_look(v, box_of(&context, width, height), context.seconds);
    let place = raster_place(&context, width, height);
    // A pixel's middle, or four looks round it on a turned grid.
    const ONE: [[f32; 2]; 1] = [[0.0, 0.0]];
    const FOUR: [[f32; 2]; 4] = [[-0.125, -0.375], [0.375, -0.125], [0.125, 0.375], [-0.375, 0.125]];
    let offsets: &[[f32; 2]] = if k.edges { &FOUR } else { &ONE };
    let samples = offsets.len();
    // The rows are taken in a scattered order, so the slow ones through the set
    // are shared out among the workers.
    let jump: i64 = if height % 7919 != 0 { 7919 } else { 1 };
    let rows = Pixels::new(pixels, stride);
    let w = width as usize;
    for_rows(&context, height, #[inline(always)] |begin, end| {
        for i in begin..end {
            let y = ((i64::from(i) * jump) % i64::from(height)) as i32;
            // SAFETY: each i is one row of its own (7919 and the height share no factor).
            let p = unsafe { rows.floats(y, w * 4) };
            for (first, o) in p.chunks_mut(FRACTAL_POINTS * 4).enumerate() {
                let first = first * FRACTAL_POINTS;
                let mut wanted = [false; FRACTAL_POINTS];
                for (wanted, o) in wanted.iter_mut().zip(o.chunks_exact(4)) {
                    *wanted = !(o[3] <= 0.0);
                }
                if !wanted.contains(&true) {
                    continue;
                }
                let (mut rgb, mut alpha) = ([[0.0f32; 3]; FRACTAL_POINTS], [0.0f32; FRACTAL_POINTS]);
                for s in offsets {
                    let dy = f64::from(place.y + y) + 0.5 + f64::from(s[1]) - k.mid_y;
                    let (mut px, mut py) = ([0.0f64; FRACTAL_POINTS], [0.0f64; FRACTAL_POINTS]);
                    for i in 0..FRACTAL_POINTS {
                        let dx = f64::from(place.x + (first + i) as i32) + 0.5 + f64::from(s[0]) - k.mid_x;
                        let u = (dx * k.cos_a + dy * k.sin_a) * k.unit;
                        let t = (dy * k.cos_a - dx * k.sin_a) * k.unit;
                        px[i] = k.cx + u;
                        py[i] = k.cy - t;
                    }
                    let escape = fractal_escapes(&k, &px, &py, &wanted);
                    for i in 0..FRACTAL_POINTS {
                        if !wanted[i] {
                            continue;
                        }
                        let mut ga = 1.0f32;
                        let g = if escape[i] < 0.0 {
                            ga = k.inside[3];
                            [k.inside[0], k.inside[1], k.inside[2]]
                        } else {
                            fractal_colour(&k, (escape[i] / k.bands) as f32 + k.shift)
                        };
                        for c in 0..3 {
                            rgb[i][c] += g[c] * ga;
                        }
                        alpha[i] += ga;
                    }
                }
                for ((o, rgb), &alpha) in o.chunks_exact_mut(4).zip(&rgb).zip(&alpha) {
                    if !(alpha > 0.0) {
                        continue;
                    }
                    let amount = k.opacity * alpha / samples as f32;
                    for c in 0..3 {
                        let g = rgb[c] / alpha;
                        o[c] = o[c] + (blend_mode(k.mode, o[c], g) - o[c]) * amount;
                    }
                }
            }
        }
    });
    0
}
static FRACTAL_PARAMETERS: Shared<[Parameter; 23]> = Shared([
    group(c"View", false),
    choice(c"set", c"Set", c"Mandelbrot\nJulia", 2, 0),
    number(c"centerX", c"Center X", -4.0, 4.0, 0.0, 0.001, None, None),
    number(c"centerY", c"Center Y", -4.0, 4.0, 0.0, 0.001, None, None),
    number(c"zoom", c"Zoom", -2.0, 20.0, 0.0, 0.01, None, None),
    angle(c"rotation", c"Rotation", 0.0, None),
    number(c"juliaReal", c"Julia Real", -2.0, 2.0, -0.8, 0.001, None, None),
    number(c"juliaImaginary", c"Julia Imaginary", -2.0, 2.0, 0.156, 0.001, None, None),
    number(c"iterations", c"Iterations", 10.0, 2000.0, 150.0, 1.0, None, None),
    group_end(),
    group(c"Colour", false),
    choice(c"palette", c"Palette", c"Fire\nIce\nRainbow\nNeon\nGrey\nTwo Colours", 6, 0),
    color(c"colorA", c"Colour A", 0.1, 0.0, 0.3, 1.0),
    color(c"colorB", c"Colour B", 1.0, 0.8, 0.3, 1.0),
    color(c"inside", c"Inside Colour", 0.0, 0.0, 0.0, 1.0),
    number(c"bands", c"Band Width", 1.0, 1000.0, 24.0, 0.5, None, None),
    number(c"shift", c"Colour Shift", -100000.0, 100000.0, 0.0, 1.0, Some(c" %"), None),
    number(c"cycle", c"Cycle Speed", -10000.0, 10000.0, 0.0, 1.0, Some(c" %/s"), None),
    toggle(c"smooth", c"Smooth Colours", true, None),
    group_end(),
    toggle(c"edges", c"Smooth Edges", false, None),
    number(c"opacity", c"Opacity", 0.0, 100.0, 100.0, 1.0, Some(c" %"), None),
    choice(c"mode", c"Blending Mode", c"Normal\nMultiply\nScreen\nOverlay", 4, 0),
]);
static FRACTAL_HELP: Shared<[*const c_char; 23]> = Shared([
    c"Which set, where it is looked at and how closely".as_ptr(),
    c"Mandelbrot: the famous one, a map of every Julia set. Julia: the set Julia Real and Imaginary pick".as_ptr(),
    c"Which point of the set sits at the layer's middle: across, from the set's own middle".as_ptr(),
    c"The same up and down: more is higher".as_ptr(),
    c"How closely it is looked at: each whole step doubles the size. Past 12 it is drawn by the processor, in full precision".as_ptr(),
    c"Turns the view".as_ptr(),
    c"With Julia, the number that shapes the set: its real part".as_ptr(),
    c"Its imaginary part. Animate the two and one Julia set melts into the next".as_ptr(),
    c"How long each point is followed before it counts as inside: more shows finer detail at the edges, and costs more".as_ptr(),
    std::ptr::null(),
    c"How the points that run off are coloured, and the ones that never do".as_ptr(),
    c"The colours the bands run through".as_ptr(),
    c"With Two Colours, the first".as_ptr(),
    c"With Two Colours, the second".as_ptr(),
    c"The colour of the points that never run off (clear lets the layer show)".as_ptr(),
    c"How many steps of running off one round of the palette spans: small makes many thin bands".as_ptr(),
    c"Moves the colours along the bands: 100% is a whole round".as_ptr(),
    c"Moves them on by itself, in percent of a round a second".as_ptr(),
    c"Blends each band into the next; off, they meet in hard steps".as_ptr(),
    std::ptr::null(),
    c"Four looks a pixel instead of one: smoother edges, four times the work".as_ptr(),
    c"How strongly the set is laid over the layer".as_ptr(),
    c"How the set meets the layer's colours".as_ptr(),
]);
const FRACTAL_SHADER: &str = concat!(
    lens_glsl!(),
    r#"
float fsEscape(vec2 q) {
  float zr = 0., zi = 0., cr = q.x, ci = q.y;
  if (param_set == 1) {
    zr = q.x; zi = q.y; cr = clamp(param_juliaReal, -2., 2.); ci = clamp(param_juliaImaginary, -2., 2.);
  } else {
    float xq = q.x - .25, qq = xq * xq + q.y * q.y;
    if (qq * (qq + xq) <= .25 * q.y * q.y) return -1.;
    if ((q.x + 1.) * (q.x + 1.) + q.y * q.y <= .0625) return -1.;
  }
  int iterations = clamp(int(floor(param_iterations + .5)), 10, 2000);
  for (int i = 0; i < iterations; ++i) {
    float x2 = zr * zr, y2 = zi * zi;
    if (x2 + y2 > 65536.) return param_smooth ? float(i) + 1. - log2(.5 * log2(x2 + y2)) : float(i);
    zi = 2. * zr * zi + ci;
    zr = x2 - y2 + cr;
  }
  return -1.;
}
vec3 fsStop(int palette, int i) {
  if (palette == 0) return i == 0 ? vec3(0.) : i == 1 ? vec3(.5, 0., .02) : i == 2 ? vec3(1., .42, 0.) : i == 3 ? vec3(1., .88, .3) : vec3(1.);
  if (palette == 1) return i == 0 ? vec3(0., .01, .06) : i == 1 ? vec3(0., .18, .45) : i == 2 ? vec3(.1, .55, .9) : i == 3 ? vec3(.65, .92, 1.) : vec3(1.);
  if (palette == 3) return i == 0 ? vec3(.04, 0., .12) : i == 1 ? vec3(.45, 0., .65) : i == 2 ? vec3(1., .15, .55) : i == 3 ? vec3(1., .65, .25) : vec3(1., 1., .75);
  return vec3(float(i) * .25);
}
vec3 fsColour(int palette, float t) {
  if (palette == 2) return .5 + .5 * cos(6.28318530718 * (t + vec3(0., 1. / 3., 2. / 3.)));
  float u = 1. - abs(2. * (t - floor(t)) - 1.);
  if (palette == 5) return clamp(param_colorA.rgb, 0., 1.) + (clamp(param_colorB.rgb, 0., 1.) - clamp(param_colorA.rgb, 0., 1.)) * u;
  float f = u * 4.;
  int i = clamp(int(f), 0, 3);
  float w = f - float(i);
  vec3 lo = fsStop(palette, i), hi = fsStop(palette, i + 1);
  return lo + (hi - lo) * w;
}
float fsMode(int mode, float o, float g) {
  if (mode == 1) return o * g;
  if (mode == 2) return 1. - (1. - o) * (1. - g);
  if (mode == 3) return o < .5 ? 2. * o * g : 1. - 2. * (1. - o) * (1. - g);
  return g;
}
vec2 fsOffset(int i) { return i == 0 ? vec2(-.125, -.375) : i == 1 ? vec2(.375, -.125) : i == 2 ? vec2(.125, .375) : vec2(-.375, .125); }
vec4 wavyEffect(vec4 v, vec2 p, vec2 s) {
  float opacity = clamp(param_opacity / 100., 0., 1.);
  if (opacity <= 0. || v.a <= 0.) return v;
  vec4 b = lnBox(s);
  vec2 mid = b.xy + b.zw * .5;
  float unit = 3. / max(1e-6, min(b.z, b.w)) / exp2(clamp(param_zoom, -2., 20.));
  float a = param_rotation * .0174532925199433, ca = cos(a), sa = sin(a);
  vec2 center = vec2((param_set == 1 ? 0. : -.5) + clamp(param_centerX, -4., 4.), clamp(param_centerY, -4., 4.));
  int palette = clamp(param_palette, 0, 5);
  float cycled = param_cycle / 100. * wavySeconds;
  float shift = param_shift / 100. + (cycled - floor(cycled));
  float bands = clamp(param_bands, 1., 1000.);
  vec4 inside = clamp(param_inside, 0., 1.);
  int samples = param_edges ? 4 : 1;
  vec3 rgb = vec3(0.);
  float alpha = 0.;
  for (int k = 0; k < samples; ++k) {
    vec2 d = p + (param_edges ? fsOffset(k) : vec2(0.)) - mid;
    float u = (d.x * ca + d.y * sa) * unit, w = (d.y * ca - d.x * sa) * unit;
    float escape = fsEscape(vec2(center.x + u, center.y - w));
    vec3 g = inside.rgb;
    float ga = inside.a;
    if (escape >= 0.) { g = fsColour(palette, escape / bands + shift); ga = 1.; }
    rgb += g * ga;
    alpha += ga;
  }
  if (!(alpha > 0.)) return v;
  float amount = opacity * alpha / float(samples);
  vec3 g = rgb / alpha;
  int mode = clamp(param_mode, 0, 3);
  return vec4(v.r + (fsMode(mode, v.r, g.r) - v.r) * amount, v.g + (fsMode(mode, v.g, g.g) - v.g) * amount,
              v.b + (fsMode(mode, v.b, g.b) - v.b) * amount, v.a);
}"#,
    "\0"
);

// ---- Timecode: the layer's time written over it -------------------------------------------
// The time in digits of seven bars each, slanted a little, on a box with
// rounded corners: hours, minutes, seconds and frames; the frames counted; or
// the seconds to a hundredth.
const TC_RATE: usize = 1;
const TC_START: usize = 2;
const TC_PLACE: usize = 3;
const TC_SIZE: usize = 5;
const TC_TEXT: usize = 6;
const TC_BOX: usize = TC_TEXT + 4;
const TC_OPACITY: usize = TC_BOX + 4;
/// A digit's bars, bit 0 the top one, then down the right, the bottom, up the
/// left and the middle. A minus is the middle bar alone.
const TC_DIGITS: [u32; 10] = [0x3F, 0x06, 0x5B, 0x4F, 0x66, 0x6D, 0x7D, 0x07, 0x7F, 0x6F];
const TC_MINUS: u32 = 0x40;
/// Each bar's middle in a digit's cell (1 high and .5 wide) and whether it
/// runs across.
const TC_BARS: [(f64, f64, bool); 7] = [
    (0.25, 0.07, true),
    (0.43, 0.285, false),
    (0.43, 0.715, false),
    (0.25, 0.93, true),
    (0.07, 0.715, false),
    (0.07, 0.285, false),
    (0.25, 0.5, true),
];
const TC_ACROSS: f64 = 0.10;
const TC_DOWN: f64 = 0.135;
const TC_HALF: f64 = 0.06;
const TC_DOT: f64 = 0.065;
const TC_SLANT: f64 = 0.105;
const TC_DIGIT: f64 = 0.5;
const TC_MARK: f64 = 0.16;
const TC_SPACING: f64 = 0.12;
const TC_PAD_X: f64 = 0.3;
const TC_PAD_Y: f64 = 0.22;
const TC_ROUND: f64 = 0.14;
const TC_RATES: [f64; 7] = [0.0, 24.0, 25.0, 30.0, 48.0, 50.0, 60.0];
fn timecode_inert_of(v: &[f32]) -> bool {
    let no_text = value(v, TC_TEXT + 3, 1.0) <= 0.0;
    let no_box = value(v, TC_OPACITY, 60.0) <= 0.0 || value(v, TC_BOX + 3, 1.0) <= 0.0;
    no_text && no_box
}
unsafe extern "C" fn timecode_inert(v: *const f32, n: i32) -> i32 {
    i32::from(timecode_inert_of(values(v, n)))
}
unsafe extern "C" fn timecode_varies(v: *const f32, n: i32) -> i32 {
    i32::from(!timecode_inert_of(values(v, n)))
}
unsafe extern "C" fn timecode_controls(v: *const f32, n: i32, parameter: i32) -> u32 {
    if parameter == 6 && value(values(v, n), TC_OPACITY, 60.0) <= 0.0 {
        WFX_CONTROL_DIMMED
    } else {
        0
    }
}
/// What the time reads: digits, ':' and '.', and '-' before the count's 0.
fn timecode_text(v: &[f32], context: &Context) -> String {
    let show = clamp(whole(v, 0, 0), 0, 2);
    let pick = clamp(whole(v, TC_RATE, 0), 0, 6);
    // The Main's rate as the host says it, or as the time's own frames over its
    // seconds where it does not.
    let mut main_rate = context.frames_per_second;
    if !(main_rate > 0.0) && context.seconds > 1e-9 {
        main_rate = context.frame / context.seconds;
    }
    if !(main_rate > 0.0) || !main_rate.is_finite() {
        main_rate = 30.0;
    }
    main_rate = (main_rate * 1000.0).round() / 1000.0;
    let rate = if pick > 0 { TC_RATES[pick as usize] } else { main_rate };
    let counted = if pick > 0 { (context.seconds * rate + 1e-6).floor() } else { (context.frame + 1e-6).floor() };
    let total = (counted as i64).wrapping_add(f64::from(value(v, TC_START, 0.0)).round() as i64);
    let count = total.unsigned_abs();
    let sign = if total < 0 { "-" } else { "" };
    if show == 1 {
        format!("{sign}{count:05}")
    } else if show == 2 {
        let hundredths = (count as f64 / rate * 100.0 + 1e-6).floor() as u64;
        format!("{sign}{:02}.{:02}", hundredths / 100, hundredths % 100)
    } else {
        let base = max(1i64, rate.round() as i64) as u64;
        let secs = count / base;
        format!("{sign}{:02}:{:02}:{:02}:{:02}", secs / 3600, secs / 60 % 60, secs % 60, count % base)
    }
}
/// How far, in heights, the point (gx, gy) of a character's own upright cell
/// lies outside the character: below 0 inside.
#[inline(always)]
fn timecode_distance(c: u8, gx: f64, gy: f64) -> f64 {
    if c == b':' {
        return min(hypot_c(gx - 0.08, gy - 0.32), hypot_c(gx - 0.08, gy - 0.68)) - TC_DOT;
    }
    if c == b'.' {
        return hypot_c(gx - 0.08, gy - 0.93) - TC_DOT;
    }
    let bars = if c == b'-' {
        TC_MINUS
    } else if c.is_ascii_digit() {
        TC_DIGITS[(c - b'0') as usize]
    } else {
        0
    };
    let mut best = 1e9f64;
    for (b, &(x, y, across)) in TC_BARS.iter().enumerate() {
        if bars & (1 << b) == 0 {
            continue;
        }
        let along = (if across { gx - x } else { gy - y }).abs();
        let aside = (if across { gy - y } else { gx - x }).abs();
        let straight = if across { TC_ACROSS } else { TC_DOWN };
        // Straight sides, and ends coming to a point at 45 degrees.
        best = min(best, max(aside - TC_HALF, (along + aside - straight - TC_HALF) * 0.7071067811865476));
    }
    best
}
unsafe extern "C" fn timecode_process(
    pixels: *mut c_void,
    width: i32,
    height: i32,
    stride: i32,
    v: *const f32,
    n: i32,
    context: *const Context,
) -> i32 {
    let Some((v, context)) = begin(v, n, context) else { return 1 };
    if width <= 0 || height <= 0 || timecode_inert_of(v) {
        return 0;
    }
    let text = timecode_text(v, &context).into_bytes();
    let tall = max(1.0, clamp(f64::from(value(v, TC_SIZE, 48.0)), 4.0, 1000.0) * scale_of(&context));
    // Each character's left edge from the text's, and the text's width: in heights.
    let mut lefts = Vec::with_capacity(text.len());
    let mut wide = 0.0f64;
    for (i, &c) in text.iter().enumerate() {
        if i > 0 {
            wide += TC_SPACING;
        }
        lefts.push(wide);
        wide += if c == b':' || c == b'.' { TC_MARK } else { TC_DIGIT };
    }
    let area = box_of(&context, width, height);
    let place = raster_place(&context, width, height);
    let middle = spot_at(area, v, TC_PLACE, 50.0, 90.0);
    // The text's top left and the box round it, in raster pixels.
    let (left, top) = (middle.0 - 0.5 * wide * tall, middle.1 - 0.5 * tall);
    let (box_left, box_right) = (left - TC_PAD_X * tall, left + (wide + TC_PAD_X) * tall);
    let (box_top, box_bottom) = (top - TC_PAD_Y * tall, top + (1.0 + TC_PAD_Y) * tall);
    let corner = TC_ROUND * tall;
    let (mid_x, mid_y) = (0.5 * (box_left + box_right), 0.5 * (box_top + box_bottom));
    let half_w = 0.5 * (box_right - box_left) - corner;
    let half_h = 0.5 * (box_bottom - box_top) - corner;
    let opacity = clamp(divided(v, TC_OPACITY, 60.0, 100.0), 0.0, 1.0);
    let mut ink = [0.0f32; 4];
    let mut back = [0.0f32; 4];
    for k in 0..4 {
        ink[k] = clamp(value(v, TC_TEXT + k, 1.0), 0.0, 1.0);
        back[k] = clamp(value(v, TC_BOX + k, if k == 3 { 1.0 } else { 0.0 }), 0.0, 1.0);
    }
    // Only the rows and columns the box covers, a pixel more for its soft edge.
    let (py, px) = (f64::from(place.y), f64::from(place.x));
    let rows_from = box_top.floor() - 1.0 - py;
    let rows_to = box_bottom.ceil() + 1.0 - py;
    let columns_from = box_left.floor() - 1.0 - px;
    let columns_to = box_right.ceil() + 1.0 - px;
    let first_row = trunc_f64_i32(clamp(rows_from, 0.0, f64::from(height)));
    let end_row = trunc_f64_i32(clamp(rows_to, 0.0, f64::from(height)));
    let first_column = trunc_f64_i32(clamp(columns_from, 0.0, f64::from(width)));
    let end_column = trunc_f64_i32(clamp(columns_to, 0.0, f64::from(width)));
    if first_row >= end_row || first_column >= end_column {
        return 0;
    }
    let rows = Pixels::new(pixels, stride);
    let line = width as usize * 4;
    for_rows(&context, end_row - first_row, #[inline(always)] |begin, end| {
        for r in begin..end {
            let y = first_row + r;
            // SAFETY: row y of the layer, this worker's alone.
            let d = unsafe { rows.floats(y, line) };
            let big_y = f64::from(place.y + y) + 0.5;
            let down = (big_y - top) / tall;
            let lean = (0.5 - down) * TC_SLANT;
            for x in first_column..end_column {
                let big_x = f64::from(place.x + x) + 0.5;
                let qx = (big_x - mid_x).abs() - half_w;
                let qy = (big_y - mid_y).abs() - half_h;
                let outside = hypot_c(max(qx, 0.0), max(qy, 0.0)) + min(max(qx, qy), 0.0) - corner;
                let box_cover = clamp(0.5 - outside, 0.0, 1.0) as f32;
                let mut text_cover = 0.0f32;
                if down > -0.1 && down < 1.1 {
                    let across = (big_x - left) / tall - lean;
                    for (&c, &from) in text.iter().zip(&lefts) {
                        let gx = across - from;
                        if gx < -0.15 || gx > TC_DIGIT + 0.15 {
                            continue;
                        }
                        text_cover = max(text_cover, clamp(0.5 - timecode_distance(c, gx, down) * tall, 0.0, 1.0) as f32);
                    }
                }
                let o = &mut d[x as usize * 4..x as usize * 4 + 4];
                let box_alpha = box_cover * opacity * back[3];
                if box_alpha > 0.0 {
                    for k in 0..3 {
                        o[k] = back[k] * box_alpha + o[k] * (1.0 - box_alpha);
                    }
                    o[3] = box_alpha + o[3] * (1.0 - box_alpha);
                }
                let ink_alpha = text_cover * ink[3];
                if ink_alpha > 0.0 {
                    for k in 0..3 {
                        o[k] = ink[k] * ink_alpha + o[k] * (1.0 - ink_alpha);
                    }
                    o[3] = ink_alpha + o[3] * (1.0 - ink_alpha);
                }
            }
        }
    });
    0
}
static TIMECODE_PARAMETERS: Shared<[Parameter; 8]> = Shared([
    choice(c"show", c"Show", c"Timecode\nFrames\nSeconds", 3, 0),
    choice(c"rate", c"Count At", c"The Main's Rate\n24 fps\n25 fps\n30 fps\n48 fps\n50 fps\n60 fps", 7, 0),
    number(c"start", c"Start At", -10000000.0, 10000000.0, 0.0, 1.0, Some(c" frames"), None),
    spot(c"place", c"Position", 50.0, 90.0),
    number(c"size", c"Size", 4.0, 1000.0, 48.0, 1.0, Some(c" px"), None),
    color(c"textColor", c"Text Colour", 1.0, 1.0, 1.0, 1.0),
    color(c"boxColor", c"Box Colour", 0.0, 0.0, 0.0, 1.0),
    number(c"boxOpacity", c"Box Opacity", 0.0, 100.0, 60.0, 1.0, Some(c" %"), None),
]);
static TIMECODE_HELP: Shared<[*const c_char; 8]> = Shared([
    c"What is written: hours, minutes, seconds and frames; the frames counted; or the seconds to a hundredth. It is the layer's own time, from its first frame: on an Effect Layer over the whole Main, the Main's".as_ptr(),
    c"How many frames make a second as it counts: the Main's own, or the rate a copy is made for".as_ptr(),
    c"Added to the time shown, in frames at that rate: 108000 at 30 fps starts the count at one hour".as_ptr(),
    c"Where the middle of the box sits, in percent of the layer (50, 90 is the middle of the bottom)".as_ptr(),
    c"How tall the digits are, in layer pixels".as_ptr(),
    c"The digits' colour".as_ptr(),
    c"The box's colour".as_ptr(),
    c"How much of what is under the box it hides: 0 leaves the digits alone on the picture".as_ptr(),
]);

// ---- the pack ------------------------------------------------------------------------
const MOVED: u32 = WFX_PREMULTIPLIED;
const WHOLE: u32 = WFX_PREMULTIPLIED | WFX_WHOLE_LAYER;
const DRAWN: u32 = WFX_PER_PIXEL;
const fn effect(
    id: &'static CStr,
    name: &'static CStr,
    category: &'static CStr,
    flags: u32,
    parameters: &'static [Parameter],
    process: wavy_sdk::Process,
    shader: *const c_char,
    help: *const *const c_char,
) -> Effect {
    let mut e = Effect::new(id, name, category, 4, flags, parameters);
    e.process = Some(process);
    e.shader = shader;
    e.flags |= wavy_sdk::WFX_CARD;
    e.help = help;
    e
}
const NONE: *const c_char = std::ptr::null();
/// The pack's effects, made at first asking: Lens Flare's shader is written
/// out from its table, as the C++ wrote it when the pack was loaded.
struct Table([Effect; 34]);
// SAFETY: the table is made once and only read after; what it points at is
// 'static (Lens Flare's shader text lives as long as the pack).
unsafe impl Send for Table {}
unsafe impl Sync for Table {}
fn table() -> &'static [Effect; 34] {
    static TABLE: OnceLock<Table> = OnceLock::new();
    &TABLE
        .get_or_init(|| {
            Table(wavy_sdk::going_by_the_box([
                Effect {
                    inert: Some(spin_inert),
                    shader_passes: Some(spin_shader_passes),
                    reads: Some(reads_all),
                    reads_beneath: Some(spin_reads_beneath),
                    reads_where: Some(spin_reads_where),
                    ..effect(
                        c"spinBlur",
                        c"Spin Blur",
                        c"Blur & Sharpen",
                        WHOLE,
                        &SPIN_PARAMETERS.0,
                        spin_process,
                        text(SPIN_SHADER),
                        SPIN_HELP.0.as_ptr(),
                    ).at_any_size_inside().halves().in_parts().rounds_in_parts()
                },
                Effect {
                    inert: Some(lens_inert),
                    reach: Some(lens_reach),
                    reads: Some(reads_like!(lens_reach)),
                    control_state: Some(lens_control_state),
                    shader_passes: Some(lens_shader_passes),
                    ..effect(
                        c"lensBlur",
                        c"Lens Blur",
                        c"Blur & Sharpen",
                        MOVED,
                        &LENS_PARAMETERS.0,
                        lens_process,
                        text(LENS_SHADER),
                        LENS_HELP.0.as_ptr(),
                    ).at_any_size()
                },
                Effect {
                    reach: Some(median_reach),
                    reads: Some(reads_like!(median_reach)),
                    ..effect(c"median", c"Median", c"Blur & Sharpen", MOVED, &MEDIAN_PARAMETERS.0, median_process, NONE, MEDIAN_HELP.0.as_ptr()).at_any_size()
                },
                Effect {
                    reach: Some(dust_reach),
                    reads: Some(reads_like!(dust_reach)),
                    ..effect(c"dustRemoval", c"Dust Removal", c"Blur & Sharpen", MOVED, &DUST_PARAMETERS.0, dust_process, NONE, DUST_HELP.0.as_ptr()).at_any_size()
                },
                Effect {
                    inert: Some(silk_inert),
                    reads: Some(reads_all),
                    ..effect(c"silkBlur", c"Silk Blur", c"Blur & Sharpen", WHOLE, &SILK_PARAMETERS.0, silk_process, NONE, SILK_HELP.0.as_ptr())
                },
                Effect {
                    inert: Some(tilt_inert),
                    reach: Some(tilt_reach),
                    reads: Some(reads_like!(tilt_reach)),
                    shader_passes: Some(tilt_shader_passes),
                    ..effect(c"tiltShift", c"Tilt-Shift", c"Blur & Sharpen", MOVED, &TILT_PARAMETERS.0, tilt_process, text(TILT_SHADER), TILT_HELP.0.as_ptr()).at_any_size().halves().rounds_in_parts()
                },
                Effect {
                    inert: Some(flow_inert),
                    reach: Some(flow_reach),
                    reads: Some(flow_reads),
                    shader_passes: Some(flow_shader_passes),
                    ..effect(c"flowBlur", c"Flow Blur", c"Blur & Sharpen", MOVED, &FLOW_PARAMETERS.0, flow_process, text(FLOW_SHADER), FLOW_HELP.0.as_ptr()).rounds_in_parts()
                },
                Effect {
                    inert: Some(skin_inert),
                    control_state: Some(skin_controls),
                    reads: Some(reads_all),
                    ..effect(c"skinSmooth", c"Skin Smooth", c"Blur & Sharpen", WHOLE, &SKIN_PARAMETERS.0, skin_process, NONE, SKIN_HELP.0.as_ptr())
                },
                Effect {
                    inert: Some(ld_inert),
                    control_state: Some(ld_control_state),
                    reads_beneath: Some(ld_reads_beneath),
                    ..effect(
                        c"lensDistortion",
                        c"Lens Distortion",
                        c"Noise & Distort",
                        WHOLE,
                        &LD_PARAMETERS.0,
                        ld_process,
                        text(LD_SHADER),
                        LD_HELP.0.as_ptr(),
                    ).at_any_size_inside().halves()
                },
                Effect {
                    inert: Some(sphere_inert),
                    reads_beneath: Some(sphere_reads_beneath),
                    ..effect(
                        c"spherize",
                        c"Spherize",
                        c"Noise & Distort",
                        WHOLE,
                        &SPHERE_PARAMETERS.0,
                        sphere_process,
                        text(SPHERE_SHADER),
                        SPHERE_HELP.0.as_ptr(),
                    ).at_any_size().halves()
                },
                Effect {
                    inert: Some(view_inert),
                    ..effect(c"view360", c"360 View", c"Noise & Distort", WHOLE, &VIEW_PARAMETERS.0, view_process, text(VIEW_SHADER), VIEW_HELP.0.as_ptr()).halves()
                },
                Effect {
                    inert: Some(offset_inert),
                    ..effect(
                        c"offset",
                        c"Offset",
                        c"Noise & Distort",
                        WHOLE,
                        &OFFSET_PARAMETERS.0,
                        offset_process,
                        text(OFFSET_SHADER),
                        OFFSET_HELP.0.as_ptr(),
                    ).halves()
                },
                Effect {
                    inert: Some(pin_inert),
                    reach_with_data: Some(pin_reach_with_data),
                    reads_beneath: Some(pin_reads_beneath),
                    ..effect(
                        c"cornerPin",
                        c"Corner Pin",
                        c"Noise & Distort",
                        WHOLE,
                        &PIN_PARAMETERS.0,
                        pin_process,
                        text(PIN_SHADER),
                        PIN_HELP.0.as_ptr(),
                    ).at_any_size().halves()
                },
                Effect {
                    inert: Some(bend_inert),
                    reach_with_data: Some(bend_reach_with_data),
                    ..effect(c"bend", c"Bend", c"Noise & Distort", WHOLE, &BEND_PARAMETERS.0, bend_process, text(BEND_SHADER), BEND_HELP.0.as_ptr()).halves()
                },
                Effect {
                    inert: Some(transform_inert),
                    reach_with_data: Some(transform_reach_with_data),
                    reads_beneath: Some(transform_reads_beneath),
                    ..effect(
                        c"transform",
                        c"Transform",
                        c"Noise & Distort",
                        WHOLE,
                        &TRANSFORM_PARAMETERS.0,
                        transform_process,
                        text(TRANSFORM_SHADER),
                        TRANSFORM_HELP.0.as_ptr(),
                    ).at_any_size_inside().halves()
                },
                Effect {
                    inert: Some(gw_inert),
                    reach_with_data: Some(gw_reach_with_data),
                    shader_passes: Some(gw_shader_passes),
                    reads: Some(gw_reads),
                    reads_beneath: Some(gw_reads_beneath),
                    ..effect(c"gridWarp", c"Grid Warp", c"Noise & Distort", WHOLE, &GW_PARAMETERS.0, gw_process, text(GW_SHADER), GW_HELP.0.as_ptr()).by_process()
                },
                Effect {
                    varies: Some(globe_varies),
                    reach_with_data: Some(globe_reach_with_data),
                    ..effect(
                        c"globe",
                        c"Globe",
                        c"Noise & Distort",
                        WHOLE | WFX_MOVES_ALONE,
                        &GLOBE_PARAMETERS.0,
                        globe_process,
                        text(GLOBE_SHADER),
                        GLOBE_HELP.0.as_ptr(),
                    ).by_process()
                },
                Effect {
                    varies: Some(globe_varies),
                    reach_with_data: Some(cylinder_reach_with_data),
                    ..effect(
                        c"cylinder",
                        c"Cylinder",
                        c"Noise & Distort",
                        WHOLE | WFX_MOVES_ALONE,
                        &CYLINDER_PARAMETERS.0,
                        cylinder_process,
                        text(CYLINDER_SHADER),
                        CYLINDER_HELP.0.as_ptr(),
                    ).halves()
                },
                Effect {
                    varies: Some(cube_varies),
                    reach_with_data: Some(cube_reach_with_data),
                    control_state: Some(cube_controls),
                    ..effect(
                        c"cube",
                        c"Cube",
                        c"Noise & Distort",
                        WHOLE | WFX_MOVES_ALONE,
                        &CUBE_PARAMETERS.0,
                        cube_process,
                        text(CUBE_SHADER),
                        CUBE_HELP.0.as_ptr(),
                    ).halves()
                },
                Effect {
                    inert: Some(loupe_inert),
                    reach_with_data: Some(loupe_reach_with_data),
                    control_state: Some(loupe_controls),
                    ..effect(c"loupe", c"Loupe", c"Noise & Distort", WHOLE, &LOUPE_PARAMETERS.0, loupe_process, text(LOUPE_SHADER), LOUPE_HELP.0.as_ptr()).at_any_size_inside().halves()
                },
                Effect {
                    inert: Some(spotlight_inert),
                    control_state: Some(spotlight_controls),
                    ..effect(
                        c"spotlight",
                        c"Spotlight",
                        c"Stylize",
                        DRAWN,
                        &SPOT_PARAMETERS.0,
                        spotlight_process,
                        text(SPOT_SHADER),
                        SPOT_HELP.0.as_ptr(),
                    ).at_any_size_inside().halves()
                },
                Effect {
                    inert: Some(four_inert),
                    ..effect(
                        c"fourColorGradient",
                        c"Four-Color Gradient",
                        c"Generate",
                        DRAWN,
                        &FOUR_PARAMETERS.0,
                        four_process,
                        text(FOUR_SHADER),
                        FOUR_HELP.0.as_ptr(),
                    ).at_any_size().halves()
                },
                Effect {
                    inert: Some(check_inert),
                    control_state: Some(check_control_state),
                    ..effect(
                        c"checkerboard",
                        c"Checkerboard",
                        c"Generate",
                        DRAWN,
                        &CHECK_PARAMETERS.0,
                        check_process,
                        text(CHECK_SHADER),
                        CHECK_HELP.0.as_ptr(),
                    ).at_any_size().halves()
                },
                Effect {
                    inert: Some(grid_inert),
                    ..effect(c"grid", c"Grid", c"Generate", DRAWN, &GRID_PARAMETERS.0, grid_process, text(GRID_SHADER), GRID_HELP.0.as_ptr()).at_any_size().halves()
                },
                Effect {
                    inert: Some(flare_inert),
                    ..effect(
                        c"lensFlare",
                        c"Lens Flare",
                        c"Generate",
                        DRAWN | WFX_PREMULTIPLIED,
                        &FLARE_PARAMETERS.0,
                        flare_process,
                        flare_shader(),
                        FLARE_HELP.0.as_ptr(),
                    ).at_any_size().halves()
                },
                Effect {
                    inert: Some(fractal_inert),
                    varies: Some(fractal_varies),
                    control_state: Some(fractal_controls),
                    shader_passes: Some(fractal_shader_passes),
                    ..effect(
                        c"fractalSet",
                        c"Fractal Set",
                        c"Generate",
                        DRAWN | WFX_MOVES_ALONE,
                        &FRACTAL_PARAMETERS.0,
                        fractal_process,
                        text(FRACTAL_SHADER),
                        FRACTAL_HELP.0.as_ptr(),
                    ).by_process()
                },
                Effect {
                    inert: Some(shadow_inert),
                    reach: Some(shadow_reach),
                    reads: Some(reads_like!(shadow_reach)),
                    ..effect(c"longShadow", c"Long Shadow", c"Stylize", MOVED, &SHADOW_PARAMETERS.0, shadow_process, NONE, SHADOW_HELP.0.as_ptr())
                },
                Effect {
                    inert: Some(halation_inert),
                    reach: Some(halation_reach),
                    reads: Some(reads_like!(halation_reach)),
                    shader_passes: Some(halation_shader_passes),
                    ..effect(c"halation", c"Halation", c"Stylize", MOVED, &HALATION_PARAMETERS.0, halation_process, text(HALATION_SHADER), HALATION_HELP.0.as_ptr()).at_any_size().rounds_in_parts()
                },
                Effect {
                    inert: Some(dirt_inert),
                    reads_beneath: Some(dirt_reads_beneath),
                    shader_passes: Some(dirt_shader_passes),
                    ..effect(c"lensDirt", c"Lens Dirt", c"Stylize", WHOLE, &DIRT_PARAMETERS.0, dirt_process, text(DIRT_SHADER), DIRT_HELP.0.as_ptr()).at_any_size_inside()
                },
                Effect {
                    inert: Some(strobe_inert),
                    varies: Some(strobe_varies),
                    control_state: Some(strobe_control_state),
                    ..effect(
                        c"strobe",
                        c"Strobe",
                        c"Stylize",
                        DRAWN | WFX_MOVES_ALONE,
                        &STROBE_PARAMETERS.0,
                        strobe_process,
                        text(STROBE_SHADER),
                        STROBE_HELP.0.as_ptr(),
                    ).at_any_size().halves()
                },
                Effect {
                    inert: Some(cel_inert),
                    reach: Some(cel_reach),
                    control_state: Some(cel_controls),
                    reads: Some(reads_all),
                    ..effect(c"celShade", c"Cel Shade", c"Stylize", WHOLE, &CEL_PARAMETERS.0, cel_process, NONE, CEL_HELP.0.as_ptr())
                },
                Effect {
                    inert: Some(oil_inert),
                    control_state: Some(oil_controls),
                    reads: Some(oil_reads),
                    reads_beneath: Some(oil_reads),
                    ..effect(c"oilPaint", c"Oil Paint", c"Stylize", WHOLE, &OIL_PARAMETERS.0, oil_process, NONE, OIL_HELP.0.as_ptr()).at_any_size()
                },
                Effect {
                    inert: Some(noise_inert),
                    varies: Some(noise_varies),
                    reads: Some(reads_all),
                    ..effect(
                        c"removeNoise",
                        c"Remove Noise",
                        c"Blur & Sharpen",
                        WHOLE | WFX_SEES_TIMES | WFX_MOVES_ALONE,
                        &NOISE_PARAMETERS.0,
                        noise_process,
                        NONE,
                        NOISE_HELP.0.as_ptr(),
                    )
                },
                Effect {
                    inert: Some(timecode_inert),
                    varies: Some(timecode_varies),
                    control_state: Some(timecode_controls),
                    ..effect(
                        c"timecode",
                        c"Timecode",
                        c"Text",
                        DRAWN | MOVED | WFX_MOVES_ALONE,
                        &TIMECODE_PARAMETERS.0,
                        timecode_process,
                        NONE,
                        TIMECODE_HELP.0.as_ptr(),
                    ).at_any_size_inside()
                },
            ]))
        })
        .0
}

export_effects!(from table());

#[cfg(test)]
mod tests {
    use super::*;

    /// The logarithm and the power worked out a number at a time come out as four at a time do.
    #[test]
    fn one_number_and_four_are_the_same() {
        let mut seed = 5u32;
        for n in 0..200_000 {
            let of = [0, 1, 2, 3].map(|_| {
                seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                // Any number above nought, then those the powers are asked of.
                if n % 2 == 0 { f32::from_bits((seed >> 1) % 0x7f800000) } else { (seed >> 8) as f32 / 32768.0 - 256.0 }
            });
            // SAFETY: SSE is part of x86-64.
            let four: [f32; 4] = unsafe {
                let of = _mm_loadu_ps(of.as_ptr());
                std::mem::transmute(if n % 2 == 0 { log2x4(of) } else { exp2x4(of) })
            };
            let one = of.map(|v| if n % 2 == 0 { log2_of(v) } else { exp2_of(v) });
            assert_eq!(one.map(f32::to_bits), four.map(f32::to_bits), "{of:?}");
        }
        for v in [-126.0f32, 126.0, 0.0, 0.5, 1.5, 2.5, -0.5, -1.5, 1e9, -1e9] {
            // SAFETY: as above.
            let four: [f32; 4] = unsafe { std::mem::transmute(exp2x4(_mm_set1_ps(v))) };
            assert_eq!(exp2_of(v).to_bits(), four[0].to_bits(), "{v}");
        }
    }

    fn context() -> Context {
        let mut c: Context = unsafe { std::mem::zeroed() };
        c.struct_size = std::mem::size_of::<Context>() as u32;
        c.depth = 32;
        c.scale = 1.0;
        c.seconds = 0.02;
        c.box_width = 37.0;
        c.box_height = 23.0;
        c
    }

    #[test]
    fn every_effect_runs_on_a_small_picture() {
        for i in 0..wfxEffectCount() {
            let e = unsafe { &*wfxEffectAt(i) };
            let mut picture: Vec<f32> = (0..37 * 23 * 4).map(|k| ((k * 7919) % 1000) as f32 / 1000.0).collect();
            let said = unsafe { (e.process.unwrap())(picture.as_mut_ptr().cast(), 37, 23, 37 * 16, std::ptr::null(), 0, &context()) };
            assert_eq!(said, 0, "{i}");
            assert!(picture.iter().all(|v| v.is_finite()), "{i}");
        }
    }

    #[test]
    fn values_that_are_no_number_take_nothing_down() {
        for i in 0..wfxEffectCount() {
            let e = unsafe { &*wfxEffectAt(i) };
            let count: i32 = (0..e.parameter_count).map(|p| unsafe { wavy_sdk_floats(&*e.parameters.add(p as usize)) }).sum();
            for wild in [f32::NAN, f32::INFINITY, -f32::INFINITY, 1e10, -1e10] {
                let values = vec![wild; count as usize];
                let mut picture: Vec<f32> = (0..37 * 23 * 4).map(|k| ((k * 31) % 97) as f32 / 97.0).collect();
                let said =
                    unsafe { (e.process.unwrap())(picture.as_mut_ptr().cast(), 37, 23, 37 * 16, values.as_ptr(), count, &context()) };
                assert!(said == 0 || said == 1, "{i}");
            }
        }
    }
    /// How many floats a parameter takes (wfxParameterFloats).
    fn wavy_sdk_floats(p: &Parameter) -> i32 {
        match p.kind {
            wavy_sdk::WFX_COLOR | wavy_sdk::WFX_CURVE => 4,
            wavy_sdk::WFX_POINT => 2,
            wavy_sdk::WFX_POINT_3D => 3,
            wavy_sdk::WFX_GROUP | wavy_sdk::WFX_GROUP_END | wavy_sdk::WFX_BUTTON | wavy_sdk::WFX_DATA => 0,
            _ => 1,
        }
    }

    /// Four ways through a picture at once make what each place read by itself does,
    /// but for how a place's last digit falls: inside the picture, across its edges
    /// and far outside.
    #[test]
    fn the_mean_of_four_ways_is_as_read_one_by_one() {
        let mut seed = 5u32;
        let mut next = || {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            f64::from(seed >> 8) / f64::from(1 << 24)
        };
        let mut inside = 0;
        for (w, h) in [(1, 1), (2, 9), (37, 23), (160, 91), (91, 160)] {
            let px: Vec<f32> = (0..w * h * 4).map(|_| next() as f32).collect();
            let picture = Picture::new(&px, w, h);
            for turn in 0..80 {
                let far = if turn % 5 == 0 { 3.0 } else { 0.6 };
                let ways = [(); 4].map(|()| {
                    let (a, x, y) = ((next() - 0.5) * PI * if turn % 2 == 0 { 2.0 } else { 0.1 }, next() - 0.5, next() - 0.5);
                    Way { at: (f64::from(w) * (0.5 + x * far), f64::from(h) * (0.5 + y * far)), step: (a.cos(), a.sin()) }
                });
                let mut quick = vec![0.0f32; (w * 4) as usize];
                let ahead = ways.map(|w| Ahead::of(w.step));
                mean_of_four(&picture, &mut ways.clone(), &ahead, None, &mut quick);
                // Some stretches of it alone: the same there, and the others as they were.
                let asked: Vec<u8> = (0..quick.len().div_ceil(STRETCH * 4)).map(|_| u8::from(next() < 0.5)).collect();
                let mut some = vec![-7.0f32; quick.len()];
                mean_of_four(&picture, &mut ways.clone(), &ahead, Some(&asked), &mut some);
                for ((some, all), on) in some.chunks(STRETCH * 4).zip(quick.chunks(STRETCH * 4)).zip(&asked) {
                    assert!(if *on != 0 { some == all } else { some.iter().all(|v| *v == -7.0) }, "{w} x {h}, turn {turn}");
                }
                let mut at = ways.map(|w| w.at);
                for (x, got) in quick.chunks_exact(4).enumerate() {
                    let mut sum = [0.0f32; 4];
                    for (at, way) in at.iter_mut().zip(&ways) {
                        let mut one = [0.0f32; 4];
                        unsafe { _mm_storeu_ps(one.as_mut_ptr(), picture.sample(at.0, at.1, false)) };
                        sum.iter_mut().zip(one).for_each(|(s, one)| *s += one);
                        inside += usize::from(at.0 > 1.0 && at.1 > 1.0 && at.0 < f64::from(w) - 1.0 && at.1 < f64::from(h) - 1.0);
                        *at = (at.0 + way.step.0, at.1 + way.step.1);
                    }
                    // (A step of eight bits is four thousandths.)
                    assert!(got.iter().zip(sum).all(|(got, s)| (got - s * 0.25).abs() < 1e-6), "{w} x {h}, turn {turn}, pixel {x}: {got:?}, {sum:?}");
                }
            }
        }
        assert!(inside > 20_000, "{inside} read inside");
    }

    #[test]
    fn nine_digits_as_printf_writes_them() {
        assert_eq!(nine_digits(1.2), "1.20000005");
        assert_eq!(nine_digits(0.012), "0.0120000001");
        assert_eq!(nine_digits(90.0), "90");
        assert_eq!(nine_digits(0.0), "0");
        assert_eq!(nine_digits(0.0833333), "0.0833332986");
        assert_eq!(nine_digits(0.0016), "0.00159999996");
        assert_eq!(nine_digits(1e-5), "9.99999975e-06");
        assert_eq!(nine_digits(123456789.0), "123456792");
        assert_eq!(nine_digits(1e10), "1e+10");
    }

    /// What `run` leaves of a `w` x `h` picture of one light opaque colour,
    /// the layer's box at `layer` (x, y, width, height) in it.
    fn drawn(run: wavy_sdk::Process, values: &[f32], w: i32, h: i32, layer: [f64; 4]) -> Vec<f32> {
        let mut c = context();
        (c.box_x, c.box_y, c.box_width, c.box_height) = (layer[0], layer[1], layer[2], layer[3]);
        let mut picture: Vec<f32> = [0.9f32, 0.85, 0.8, 1.0].iter().copied().cycle().take((w * h * 4) as usize).collect();
        let said = unsafe { run(picture.as_mut_ptr().cast(), w, h, w * 16, values.as_ptr(), values.len() as i32, &c) };
        assert_eq!(said, 0);
        picture
    }
    /// Lens Dirt's values: Threshold 50, Softness 20, Light Spread 0 (each
    /// pixel lit by its own light), Smudges 60, Specks 40, the Dirt Size
    /// given, Seed 1, its Colour, Amount 25.
    fn dirt_values(size: f32) -> [f32; 13] {
        [50.0, 20.0, 0.0, 60.0, 40.0, size, 1.0, 1.0, 0.96, 0.88, 1.0, 25.0, 0.0]
    }

    /// The textures lie on the layer, not on its raster: the same layer in a
    /// raster with more room before it (a wider glow beside it, the frame
    /// clipping it elsewhere) is drawn the same, bit for bit.
    #[test]
    fn textures_stay_on_the_layer_whatever_its_raster() {
        let dirt = dirt_values(30.0);
        let cases: [(&str, wavy_sdk::Process, &[f32]); 3] = [
            // At its defaults: Jitter 10 %.
            ("Four-Color Gradient", four_process, &[]),
            // Brush Size 3 px, Sharpness 8, Shine 30, Light Angle 315, Canvas 60 %.
            ("Oil Paint", oil_process, &[3.0, 8.0, 30.0, 315.0, 60.0, 100.0]),
            ("Lens Dirt", dirt_process, &dirt),
        ];
        for (name, run, values) in cases {
            // The box 40 x 30, 8 pixels in from the raster's edges -- or 15
            // from its top left, the raster 7 pixels larger each way.
            let on = |room: i32| {
                let (w, h) = (56 + room, 46 + room);
                let at = f64::from(8 + room);
                (w, drawn(run, values, w, h, [at, at, 40.0, 30.0]))
            };
            let ((wa, a), (wb, b)) = (on(0), on(7));
            let mut reds = Vec::new();
            for y in 0..30 {
                for x in 0..40 {
                    let pa = &a[(((y + 8) * wa + x + 8) * 4) as usize..][..4];
                    let pb = &b[(((y + 15) * wb + x + 15) * 4) as usize..][..4];
                    for k in 0..4 {
                        assert_eq!(pa[k].to_bits(), pb[k].to_bits(), "{name} at ({x}, {y})");
                    }
                    reds.push(pa[0]);
                }
            }
            // And the texture is there: the red is not the same everywhere.
            assert!(reds.iter().any(|&r| r != reds[0]), "{name} draws a texture");
        }
    }

    /// Dirt Size grows the dirt out of the layer's middle: what lies (dx, dy)
    /// from the middle at one size lies twice as far at twice the size. The
    /// box is 41 x 31, its middle a pixel's middle.
    #[test]
    fn lens_dirt_grows_from_the_layers_middle() {
        let (w, h) = (73, 63);
        let layer = [16.0, 16.0, 41.0, 31.0];
        let (a, b) = (drawn(dirt_process, &dirt_values(50.0), w, h, layer), drawn(dirt_process, &dirt_values(100.0), w, h, layer));
        let mut reds = Vec::new();
        for dy in -7..=7 {
            for dx in -10..=10 {
                let pa = &a[(((31 + dy) * w + 36 + dx) * 4) as usize..][..4];
                let pb = &b[(((31 + 2 * dy) * w + 36 + 2 * dx) * 4) as usize..][..4];
                for k in 0..4 {
                    assert_eq!(pa[k].to_bits(), pb[k].to_bits(), "({dx}, {dy}) from the middle, and twice that at twice the size");
                }
                reds.push(pa[0]);
            }
        }
        assert!(reds.iter().any(|&r| r != reds[0]), "the dirt is there");
    }
}
