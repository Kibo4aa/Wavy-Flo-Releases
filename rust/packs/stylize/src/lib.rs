//! Wavy-Stylize.wfx: all 31 effects of plugins/pack_stylize.cpp, moved term for
//! term and held bit for bit to the C++ pack by `wavy_parity` (descriptions,
//! GLSL text, help, flags and pixels): Tint, RGB Split, Film Grain, Vignette,
//! Gradient Map, Posterize, Halftone, Scanlines, Light Sweep, Threshold, Color
//! Cycle, Find Edges, Emboss, Tile Repeat, Retro Dither, Glyph Mosaic, Code
//! Rain, Magic Circle, Flood Fill, Pixel Scatter, Erode & Dilate, Glass,
//! Gooey, Drips, Chrome, Weave, Tile Jumble, Kernel Filter, Paint Strokes,
//! Pencil Sketch and Watercolor. RGB Split, Film Grain and Vignette worked four
//! pixels at a time in SSE in the C++, to the bit what one at a time makes;
//! here too, with the same instructions in the same order.
//!
//! Film Grain, Halftone, Scanlines, Code Rain (its columns), Pixel Scatter,
//! Drips, Tile Jumble, Paint Strokes, Pencil Sketch and Watercolor measure
//! the pattern they lay on the layer from the middle of the layer's box, so it
//! grows and turns about the layer's middle, as a pattern does in After
//! Effects, and stays on the layer however its raster is framed. The C++
//! measured them from the raster's corner or the box's: there they part from it.

#![allow(clippy::too_many_arguments)]

mod paint;

use wavy_lanes::*;
use std::ffi::{c_char, c_void};

use wavy_sdk::noise::{any, hashed, run, whole as whole_of, Run, RUN};
use wavy_sdk::quick;
use wavy_sdk::each_row;
use wavy_sdk::{
    angle, choice, clamp, color, divided, export_effects, for_rows, group, group_end, lround, lround_f64, max, max_list, min, number, point,
    raster_place, reads_like, text, toggle, trunc_f64_i32, trunc_i32, value, values, Context, Effect, Parameter, Pixels, Scratch, Shared,
    Shared32, Slots, WFX_CONTROL_DIMMED, WFX_CONTROL_HIDDEN, WFX_MOVES_ALONE, WFX_PER_PIXEL, WFX_PREMULTIPLIED, WFX_WHOLE_LAYER,
};

const PI: f64 = std::f64::consts::PI;

/// What every process() shares: the context read, the depth checked.
unsafe fn begin<'a>(v: *const f32, n: i32, context: *const Context) -> Option<(&'a [f32], Context)> {
    let context = Context::read(context)?;
    if context.depth != 32 {
        return None;
    }
    Some((values(v, n), context))
}
/// The picture as it came, in a buffer kept from the last frame.
fn copy_of(pixels: Pixels, width: i32, height: i32, context: &Context) -> Scratch {
    let line = width.max(0) as usize * 4;
    let mut kept = Scratch::new(line * height.max(0) as usize);
    let copy = Shared32(kept.as_mut_ptr());
    for_rows(context, height, #[inline(always)] |begin, end| {
        for y in begin..end {
            // SAFETY: row y of the host's picture and of the copy, this worker's alone.
            unsafe { std::ptr::copy_nonoverlapping(pixels.floats(y, line).as_ptr(), copy.at(y as usize * line), line) };
        }
    });
    kept
}
/// The middle of the layer's box in the raster's pixels, worked out in single
/// precision as the card works it out from its box (`b.xy + b.zw * .5`); the
/// raster's middle where the host gives no box. What a pattern laid on the
/// layer is measured from, so that it grows and turns about the layer's
/// middle and keeps its place however the raster round the layer is framed.
fn box_middle(context: &Context, width: i32, height: i32) -> (f32, f32) {
    if context.box_width > 0.0 && context.box_height > 0.0 {
        (context.box_x as f32 + context.box_width as f32 * 0.5, context.box_y as f32 + context.box_height as f32 * 0.5)
    } else {
        let place = raster_place(context, width, height);
        (place.width as f32 * 0.5, place.height as f32 * 0.5)
    }
}
/// The whole pixel the middle of the layer's box falls in: where a pattern of
/// whole pixels is counted from.
fn box_middle_pixel(context: &Context, width: i32, height: i32) -> (i32, i32) {
    let (mx, my) = box_middle(context, width, height);
    (trunc_i32(mx.floor()), trunc_i32(my.floor()))
}

// ---- four pixels at a time -----------------------------------------------------------
/// std::clamp(v, 0, 1) as the library does it: 1 < v gives 1, v < 0 gives
/// +0, and everything else passes as it is -- NaN and -0 too.
#[inline(always)]
unsafe fn clamp_unit(v: __m128) -> __m128 {
    let one = _mm_set1_ps(1.0);
    let above = _mm_cmplt_ps(one, v);
    let v = _mm_andnot_ps(_mm_cmplt_ps(v, _mm_setzero_ps()), v);
    _mm_or_ps(_mm_andnot_ps(above, v), _mm_and_ps(above, one))
}
/// Where `mask` is set the first value, elsewhere the second, bit for bit.
#[inline(always)]
unsafe fn pick(mask: __m128, a: __m128, b: __m128) -> __m128 {
    _mm_or_ps(_mm_and_ps(mask, a), _mm_andnot_ps(mask, b))
}
/// `sum` (first + something) with `first` in front when both are NaN.
#[inline(always)]
unsafe fn first_nan(first: __m128, sum: __m128) -> __m128 {
    pick(_mm_cmpunord_ps(first, first), first, sum)
}
/// a * k in four uint32 lanes, the low 32 bits.
#[inline(always)]
unsafe fn multiply_low(a: __m128i, k: __m128i) -> __m128i {
    let even = _mm_mul_epu32(a, k);
    let odd = _mm_mul_epu32(_mm_srli_epi64::<32>(a), _mm_srli_epi64::<32>(k));
    _mm_unpacklo_epi32(_mm_shuffle_epi32::<8>(even), _mm_shuffle_epi32::<8>(odd))
}
/// A row four pixels at a time, one register per channel, for `work` to
/// change the colour of; stored back when it says something changed. The last
/// one to three pixels are made up to four with clear ones.
#[inline(always)]
unsafe fn quads<W: Fn(i32, &mut __m128, &mut __m128, &mut __m128, &__m128) -> bool>(p: &mut [f32], width: i32, work: &W) {
    let width = width.max(0);
    assert!(p.len() >= width as usize * 4);
    let base = p.as_mut_ptr();
    // Whole quads where they are; the last one to three pixels in a spare one.
    let whole = width & !3;
    let mut x = 0;
    while x < whole {
        quad(base.add(x as usize * 4), x, work);
        x += 4;
    }
    if x < width {
        let floats = (width - x) as usize * 4;
        let mut spare = [0.0f32; 16];
        std::ptr::copy_nonoverlapping(base.add(x as usize * 4), spare.as_mut_ptr(), floats);
        if quad(spare.as_mut_ptr(), x, work) {
            std::ptr::copy_nonoverlapping(spare.as_ptr(), base.add(x as usize * 4), floats);
        }
    }
}
/// Four pixels at `q` through `work`; whether they were stored back.
#[inline(always)]
unsafe fn quad<W: Fn(i32, &mut __m128, &mut __m128, &mut __m128, &__m128) -> bool>(q: *mut f32, x: i32, work: &W) -> bool {
    let (mut r, mut g, mut b, mut a) = (_mm_loadu_ps(q), _mm_loadu_ps(q.add(4)), _mm_loadu_ps(q.add(8)), _mm_loadu_ps(q.add(12)));
    _MM_TRANSPOSE4_PS(&mut r, &mut g, &mut b, &mut a);
    if !work(x, &mut r, &mut g, &mut b, &a) {
        return false;
    }
    _MM_TRANSPOSE4_PS(&mut r, &mut g, &mut b, &mut a);
    _mm_storeu_ps(q, r);
    _mm_storeu_ps(q.add(4), g);
    _mm_storeu_ps(q.add(8), b);
    _mm_storeu_ps(q.add(12), a);
    true
}

// ---- Tint ------------------------------------------------------------------
struct Tint {
    keep: f32,
    add: [f32; 3],
}
fn tint_from(v: &[f32]) -> Tint {
    let amount = clamp(divided(v, 4, 100.0, 100.0), 0.0, 1.0);
    let mut add = [0.0f32; 3];
    for (c, a) in add.iter_mut().enumerate() {
        *a = (f64::from(value(v, c, 1.0)) * f64::from(amount)) as f32;
    }
    Tint { keep: 1.0 - amount, add }
}
impl Tint {
    #[inline(always)]
    fn apply(&self, p: &mut [f32]) {
        for px in p.chunks_exact_mut(4) {
            for c in 0..3 {
                px[c] = px[c] * self.keep + self.add[c];
            }
        }
    }
}

/// A colour effect whose state is made once and applied to runs of pixels.
trait Grade: Sized + Sync {
    fn read(v: &[f32]) -> Self;
    fn apply(&self, p: &mut [f32]);
}
impl Grade for Tint {
    fn read(v: &[f32]) -> Self {
        tint_from(v)
    }
    #[inline(always)]
    fn apply(&self, p: &mut [f32]) {
        Tint::apply(self, p)
    }
}
unsafe extern "C" fn grade_prepare<G: Grade>(v: *const f32, n: i32, _context: *const Context) -> *mut c_void {
    Box::into_raw(Box::new(G::read(values(v, n)))) as *mut c_void
}
unsafe extern "C" fn grade_span<G: Grade>(p: *mut f32, count: i32, state: *const c_void) {
    if p.is_null() || count <= 0 || state.is_null() {
        return;
    }
    (*(state as *const G)).apply(std::slice::from_raw_parts_mut(p, count as usize * 4));
}
unsafe extern "C" fn grade_release<G: Grade>(state: *mut c_void) {
    if !state.is_null() {
        drop(Box::from_raw(state as *mut G));
    }
}
/// process() for a grade: nothing when `inert`, else the state over every row.
unsafe fn grade_rows<G: Grade>(
    pixels: *mut c_void,
    width: i32,
    height: i32,
    stride: i32,
    v: *const f32,
    n: i32,
    context: *const Context,
    inert: unsafe extern "C" fn(*const f32, i32) -> i32,
) -> i32 {
    let Some((v_slice, context)) = begin(v, n, context) else { return 1 };
    if inert(v, n) != 0 {
        return 0;
    }
    let state = G::read(v_slice);
    each_row(Pixels::new(pixels, stride), width, height, &context, #[inline(always)] |_, row| state.apply(row));
    0
}
unsafe extern "C" fn tint_inert(v: *const f32, n: i32) -> i32 {
    i32::from(clamp(divided(values(v, n), 4, 100.0, 100.0), 0.0, 1.0) <= 0.0)
}
unsafe extern "C" fn tint_process(px: *mut c_void, w: i32, h: i32, s: i32, v: *const f32, n: i32, c: *const Context) -> i32 {
    grade_rows::<Tint>(px, w, h, s, v, n, c, tint_inert)
}
static TINT_PARAMETERS: Shared<[Parameter; 2]> =
    Shared([color(c"color", c"Color", 1.0, 1.0, 1.0, 1.0), number(c"amount", c"Amount", 0.0, 100.0, 100.0, 1.0, Some(c" %"), None)]);
const TINT_SHADER: &str = concat!(
    "vec4 wavyEffect(vec4 v,vec2 p,vec2 s){float a=clamp(values[4]/100.,0.,1.);",
    "return vec4(v.rgb*(1.-a)+vec3(values[0],values[1],values[2])*a,v.a);}\0"
);

// ---- RGB Split -------------------------------------------------------------
fn split_amount(v: &[f32], scale: f64) -> f64 {
    clamp(f64::from(value(v, 0, 4.0)), 0.0, 100.0) * scale
}
unsafe extern "C" fn split_inert(v: *const f32, n: i32) -> i32 {
    i32::from(clamp(f64::from(value(values(v, n), 0, 4.0)), 0.0, 100.0) < 0.01)
}
unsafe extern "C" fn split_reach(v: *const f32, n: i32, _scale: f64) -> f64 {
    let amount = clamp(f64::from(value(values(v, n), 0, 4.0)), 0.0, 100.0);
    if amount > 0.0 {
        (amount / 8.0).ceil() * 8.0
    } else {
        0.0
    }
}
#[derive(Clone, Copy)]
struct Tap {
    ox: i32,
    oy: i32,
    w00: f32,
    w10: f32,
    w01: f32,
    w11: f32,
}
fn make_tap(shift_x: f32, shift_y: f32) -> Tap {
    let (ox, oy) = (trunc_i32(shift_x.floor()), trunc_i32(shift_y.floor()));
    let (tx, ty) = (shift_x - ox as f32, shift_y - oy as f32);
    Tap { ox, oy, w00: (1.0 - tx) * (1.0 - ty), w10: tx * (1.0 - ty), w01: (1.0 - tx) * ty, w11: tx * ty }
}
unsafe extern "C" fn split_process(
    pixels: *mut c_void,
    width: i32,
    height: i32,
    stride: i32,
    v: *const f32,
    n: i32,
    context: *const Context,
) -> i32 {
    let Some((v, context)) = begin(v, n, context) else { return 1 };
    let amount = split_amount(v, context.scale);
    if amount < 0.01 || width <= 0 || height <= 0 {
        return 0;
    }
    let angle = f64::from(value(v, 1, 0.0)) * PI / 180.0;
    let (dx, dy) = ((angle.cos() * amount) as f32, (angle.sin() * amount) as f32);
    let rows = Pixels::new(pixels, stride);
    let kept = copy_of(rows, width, height, &context);
    let source = kept.as_slice();
    let w = width as usize;
    let at = {
        #[inline(always)]
        |x: i32, y: i32, channel: usize| -> f32 {
            if x < 0 || y < 0 || x >= width || y >= height {
                return 0.0;
            }
            source[(y as usize * w + x as usize) * 4 + channel]
        }
    };
    let sample = {
        #[inline(always)]
        |fx: f32, fy: f32, channel: usize| {
            let (x0, y0) = (trunc_i32(fx.floor()), trunc_i32(fy.floor()));
            let (tx, ty) = (fx - x0 as f32, fy - y0 as f32);
            (at(x0, y0, channel) * (1.0 - tx) + at(x0.wrapping_add(1), y0, channel) * tx) * (1.0 - ty)
                + (at(x0, y0.wrapping_add(1), channel) * (1.0 - tx) + at(x0.wrapping_add(1), y0.wrapping_add(1), channel) * tx) * ty
        }
    };
    let (red_tap, blue_tap) = (make_tap(-dx, -dy), make_tap(dx, dy));
    let inside = |t: &Tap, x: i32, y: i32| x + t.ox >= 0 && y + t.oy >= 0 && x + t.ox + 1 < width && y + t.oy + 1 < height;
    let fast = {
        #[inline(always)]
        |t: &Tap, x: i32, y: i32, channel: usize| {
            let a = (((y + t.oy) as usize) * w + (x + t.ox) as usize) * 4 + channel;
            let c = a + w * 4;
            source[a] * t.w00 + source[a + 4] * t.w10 + source[c] * t.w01 + source[c + 4] * t.w11
        }
    };
    // Both shifted pixels whole, in the same order of operations as fast():
    // the weights in registers once, the two rows a shift reads from `a`
    // and `a` + one row.
    let line = w * 4;
    // SAFETY: SSE is part of x86-64.
    let (red_weights, blue_weights) = unsafe {
        (
            [_mm_set1_ps(red_tap.w00), _mm_set1_ps(red_tap.w10), _mm_set1_ps(red_tap.w01), _mm_set1_ps(red_tap.w11)],
            [_mm_set1_ps(blue_tap.w00), _mm_set1_ps(blue_tap.w10), _mm_set1_ps(blue_tap.w01), _mm_set1_ps(blue_tap.w11)],
        )
    };
    #[inline(always)]
    unsafe fn tap4(a: *const f32, line: usize, k: &[__m128; 4]) -> [f32; 4] {
        let c = a.add(line);
        let sum = _mm_add_ps(
            _mm_add_ps(
                _mm_add_ps(_mm_mul_ps(_mm_loadu_ps(a), k[0]), _mm_mul_ps(_mm_loadu_ps(a.add(4)), k[1])),
                _mm_mul_ps(_mm_loadu_ps(c), k[2]),
            ),
            _mm_mul_ps(_mm_loadu_ps(c.add(4)), k[3]),
        );
        std::mem::transmute::<__m128, [f32; 4]>(sum)
    }

    each_row(rows, width, height, &context, #[inline(always)] |y, dest| {
        let own = &source[y as usize * line..][..line];
        // Where on this row both shifts land wholly inside the picture.
        let (mut left, mut right) = (0, 0);
        if y + min(red_tap.oy, blue_tap.oy) >= 0 && y + max(red_tap.oy, blue_tap.oy) + 1 < height {
            left = min(width, max(0, max(-red_tap.ox, -blue_tap.ox)));
            right = max(left, min(width, min(width - 1 - red_tap.ox, width - 1 - blue_tap.ox)));
        }
        if right > left {
            // SAFETY: from left to right both shifted pixels and the ones beside
            // and below them are inside the copy (that is what left and right
            // are), and the row written is this worker's.
            unsafe {
                let red_row = source.as_ptr().add((y + red_tap.oy) as usize * line);
                let blue_row = source.as_ptr().add((y + blue_tap.oy) as usize * line);
                let (own_row, out) = (own.as_ptr(), dest.as_mut_ptr());
                for x in left..right {
                    let red = tap4(red_row.offset(((x + red_tap.ox) * 4) as isize), line, &red_weights);
                    let blue = tap4(blue_row.offset(((x + blue_tap.ox) * 4) as isize), line, &blue_weights);
                    let own_alpha = *own_row.add(x as usize * 4 + 3);
                    let d = out.add(x as usize * 4);
                    if red[3] <= 0.0 && blue[3] <= 0.0 && own_alpha <= 0.0 {
                        std::ptr::write_bytes(d, 0, 4);
                        continue;
                    }
                    *d = red[0];
                    *d.add(1) = *own_row.add(x as usize * 4 + 1);
                    *d.add(2) = blue[2];
                    *d.add(3) = max_list(&[red[3], blue[3], own_alpha]);
                }
            }
        }
        let mut x = 0;
        while x < width {
            if x == left && right > left {
                x = right; // the inside is done
            }
            if x >= width {
                break;
            }
            let own_alpha = own[x as usize * 4 + 3];
            let quick = inside(&red_tap, x, y) && inside(&blue_tap, x, y);
            let (fx, fy) = (x as f32, y as f32);
            let red_alpha = if quick { fast(&red_tap, x, y, 3) } else { sample(fx - dx, fy - dy, 3) };
            let blue_alpha = if quick { fast(&blue_tap, x, y, 3) } else { sample(fx + dx, fy + dy, 3) };
            let d = &mut dest[x as usize * 4..x as usize * 4 + 4];
            if red_alpha <= 0.0 && blue_alpha <= 0.0 && own_alpha <= 0.0 {
                d.copy_from_slice(&[0.0; 4]);
                x += 1;
                continue;
            }
            d[0] = if quick { fast(&red_tap, x, y, 0) } else { sample(fx - dx, fy - dy, 0) };
            d[1] = own[x as usize * 4 + 1];
            d[2] = if quick { fast(&blue_tap, x, y, 2) } else { sample(fx + dx, fy + dy, 2) };
            d[3] = max_list(&[red_alpha, blue_alpha, own_alpha]);
            x += 1;
        }
    });
    0
}
static SPLIT_PARAMETERS: Shared<[Parameter; 2]> = Shared([
    number(c"amount", c"Amount", 0.0, 100.0, 4.0, 0.5, Some(c" px"), None),
    number(c"angle", c"Angle", -360.0, 360.0, 0.0, 1.0, Some(c"\u{b0}"), None),
]);
const SPLIT_SHADER: &str = concat!(
    "vec4 spTexel(int x,int y){vec4 t=wavyPixel(ivec2(x,y));return vec4(t.rgb*t.a,t.a);}",
    "vec4 spSample(float fx,float fy){int x0=int(floor(fx)),y0=int(floor(fy));float tx=fx-float(x0),ty=fy-float(y0);",
    "return (spTexel(x0,y0)*(1.-tx)+spTexel(x0+1,y0)*tx)*(1.-ty)+(spTexel(x0,y0+1)*(1.-tx)+spTexel(x0+1,y0+1)*tx)*ty;}",
    "vec4 wavyEffect(vec4 v,vec2 p,vec2 s){",
    "float amount=clamp(values[0],0.,100.)*wavyScale;if(amount<.01)return v;",
    "float angle=mod(values[1],360.)*3.14159265358979/180.;float dx=cos(angle)*amount,dy=sin(angle)*amount;",
    "float x=floor(p.x),y=floor(p.y);vec4 own=vec4(v.rgb*v.a,v.a);",
    "vec4 red=spSample(x-dx,y-dy),blue=spSample(x+dx,y+dy);",
    "if(red.a<=0.&&blue.a<=0.&&own.a<=0.)return vec4(0.);",
    "vec4 d=vec4(red.r,own.g,blue.b,max(max(red.a,blue.a),own.a));",
    "return d.a>0.?vec4(d.rgb/d.a,d.a):vec4(0.);}\0"
);

// ---- Film Grain ------------------------------------------------------------
const GRAIN_SEED: usize = 3;
const GRAIN_ANIMATED: usize = 4;
const GRAIN_RATE: usize = 5;
struct GrainQuads<'a> {
    columns: &'a [u32],
    line: __m128i,
    colour: __m128,
    grey: __m128,
    amount: __m128,
}
impl GrainQuads<'_> {
    #[inline(always)]
    unsafe fn noise(&self, h: __m128i) -> __m128 {
        let h = multiply_low(_mm_xor_si128(h, _mm_srli_epi32::<13>(h)), _mm_set1_epi32(1274126177u32 as i32));
        let h = _mm_xor_si128(h, _mm_srli_epi32::<16>(h));
        _mm_sub_ps(_mm_div_ps(_mm_cvtepi32_ps(_mm_and_si128(h, _mm_set1_epi32(0xffff))), _mm_set1_ps(32767.5)), _mm_set1_ps(1.0))
    }
    /// One channel: the grain of `channel` (1 to 3) laid on `v`; `NAN`, with
    /// the grain in front where two values that are no number meet.
    #[inline(always)]
    unsafe fn lay<const NAN: bool>(&self, hashed: __m128i, channel: u32, grey_part: __m128, weight: __m128, v: __m128) -> __m128 {
        let nn = _mm_add_ps(
            _mm_mul_ps(self.noise(_mm_xor_si128(hashed, _mm_set1_epi32(channel.wrapping_mul(2246822519) as i32))), self.colour),
            grey_part,
        );
        let lift = _mm_mul_ps(_mm_mul_ps(_mm_mul_ps(nn, self.amount), _mm_set1_ps(0.5)), weight);
        let sum = _mm_add_ps(lift, v);
        clamp_unit(if NAN { first_nan(lift, sum) } else { sum })
    }
    #[inline(always)]
    unsafe fn work(&self, x: i32, r: &mut __m128, g: &mut __m128, b: &mut __m128, a: &__m128) -> bool {
        let clear = _mm_cmple_ps(*a, _mm_setzero_ps());
        let skipped = _mm_movemask_ps(clear);
        if skipped == 15 {
            return false;
        }
        let green = _mm_mul_ps(*g, _mm_set1_ps(0.7152));
        let red = _mm_mul_ps(*r, _mm_set1_ps(0.2126));
        let blue = _mm_mul_ps(*b, _mm_set1_ps(0.0722));
        let luma = _mm_add_ps(_mm_add_ps(green, red), blue);
        if _mm_movemask_ps(_mm_cmpunord_ps(luma, luma)) != 0 {
            return self.work_nan(x, r, g, b, clear, skipped, green, red, blue);
        }
        self.finish::<false>(x, r, g, b, clear, skipped, luma)
    }
    /// Only a NaN in the colour lets two NaNs meet: the compiled loop's order
    /// spelled out, green before red, the grain before the pixel. Out of the
    /// way of the quads that have none (the compiler otherwise worked the
    /// order out for every one of them).
    #[cold]
    #[inline(never)]
    unsafe fn work_nan(
        &self,
        x: i32,
        r: &mut __m128,
        g: &mut __m128,
        b: &mut __m128,
        clear: __m128,
        skipped: i32,
        green: __m128,
        red: __m128,
        blue: __m128,
    ) -> bool {
        let sum = first_nan(green, _mm_add_ps(green, red));
        let luma = first_nan(sum, _mm_add_ps(sum, blue));
        self.finish::<true>(x, r, g, b, clear, skipped, luma)
    }
    #[inline(always)]
    unsafe fn finish<const NAN: bool>(
        &self,
        x: i32,
        r: &mut __m128,
        g: &mut __m128,
        b: &mut __m128,
        clear: __m128,
        skipped: i32,
        luma: __m128,
    ) -> bool {
        let level = clamp_unit(luma);
        let weight = _mm_add_ps(
            _mm_mul_ps(_mm_sub_ps(_mm_set1_ps(1.0), level), _mm_mul_ps(level, _mm_set1_ps(0.65f32 * 4.0))),
            _mm_set1_ps(0.35),
        );
        let hashed = _mm_xor_si128(self.line, _mm_loadu_si128(self.columns.as_ptr().add(x as usize) as *const __m128i));
        let grey_part = _mm_mul_ps(self.grey, self.noise(hashed));
        let mut nr = self.lay::<NAN>(hashed, 1, grey_part, weight, *r);
        let mut ng = self.lay::<NAN>(hashed, 2, grey_part, weight, *g);
        let mut nb = self.lay::<NAN>(hashed, 3, grey_part, weight, *b);
        if skipped != 0 {
            nr = pick(clear, *r, nr);
            ng = pick(clear, *g, ng);
            nb = pick(clear, *b, nb);
        }
        *r = nr;
        *g = ng;
        *b = nb;
        true
    }
}
fn grain_varies_of(v: &[f32]) -> bool {
    value(v, GRAIN_ANIMATED, 0.0) > 0.5
}
unsafe extern "C" fn grain_varies(v: *const f32, n: i32) -> i32 {
    i32::from(grain_varies_of(values(v, n)))
}
unsafe extern "C" fn grain_inert(v: *const f32, n: i32) -> i32 {
    i32::from(clamp(divided(values(v, n), 0, 20.0, 100.0), 0.0, 1.0) <= 0.0)
}
unsafe extern "C" fn grain_process(
    pixels: *mut c_void,
    width: i32,
    height: i32,
    stride: i32,
    v: *const f32,
    n: i32,
    context: *const Context,
) -> i32 {
    let Some((v, context)) = begin(v, n, context) else { return 1 };
    let amount = clamp(divided(v, 0, 20.0, 100.0), 0.0, 1.0);
    if amount <= 0.0 {
        return 0;
    }
    let cell = max(1, lround_f64(clamp(f64::from(value(v, 1, 1.5)), 0.5, 20.0) * context.scale));
    let colourful = clamp(divided(v, 2, 30.0, 100.0), 0.0, 1.0);
    let mut seed_value = trunc_i32(value(v, GRAIN_SEED, 1.0));
    if grain_varies_of(v) {
        let rate = clamp(f64::from(value(v, GRAIN_RATE, 24.0)), 1.0, 120.0);
        seed_value = seed_value.wrapping_add(trunc_f64_i32((context.seconds * rate + 1e-9).floor()).wrapping_mul(7919));
    }
    let seed = (seed_value as u32).wrapping_mul(2654435761);
    let place = raster_place(&context, width, height);
    if width <= 0 || height <= 0 {
        return 0;
    }
    // The grain lies on the layer: its cells are counted, either way, from the
    // whole pixel the middle of the layer's box falls in, wherever the strip
    // handed over lies in the raster. A larger Size grows the grain out of the
    // layer's middle, and still grain keeps its place as the layer moves.
    let (mx, my) = box_middle_pixel(&context, width, height);
    let mut columns = vec![0u32; width as usize + 3];
    for (x, column) in columns.iter_mut().take(width as usize).enumerate() {
        *column = ((place.x + x as i32 - mx).div_euclid(cell) as u32).wrapping_mul(374761393);
    }
    let columns = &columns;
    each_row(Pixels::new(pixels, stride), width, height, &context, #[inline(always)] |y, row| {
        let gy = (place.y + y - my).div_euclid(cell);
        // SAFETY: SSE2 is part of x86-64.
        unsafe {
            let work = GrainQuads {
                columns,
                line: _mm_set1_epi32((seed ^ (gy as u32).wrapping_mul(668265263)) as i32),
                colour: _mm_set1_ps(colourful),
                grey: _mm_set1_ps(1.0 - colourful),
                amount: _mm_set1_ps(amount),
            };
            quads(row, width, &|x, r: &mut __m128, g: &mut __m128, b: &mut __m128, a: &__m128| work.work(x, r, g, b, a));
        }
    });
    0
}
static GRAIN_PARAMETERS: Shared<[Parameter; 6]> = Shared([
    number(c"amount", c"Amount", 0.0, 100.0, 20.0, 1.0, Some(c" %"), None),
    number(c"size", c"Size", 0.5, 20.0, 1.5, 0.1, Some(c" px"), None),
    number(c"colour", c"Colour", 0.0, 100.0, 30.0, 1.0, Some(c" %"), None),
    number(c"seed", c"Seed", 0.0, 9999.0, 1.0, 1.0, None, None),
    toggle(c"animated", c"Animated", false, None),
    number(c"rate", c"Grain Rate", 1.0, 120.0, 24.0, 1.0, Some(c" /s"), None),
]);
static GRAIN_HELP: Shared<[*const c_char; 6]> = Shared([
    c"How strong the grain is".as_ptr(),
    c"How large one grain is, in layer pixels".as_ptr(),
    c"How much of the grain is coloured rather than grey".as_ptr(),
    c"Another seed, another grain".as_ptr(),
    c"The grain changes as time passes, like film's".as_ptr(),
    c"How many times a second Animated grain changes".as_ptr(),
]);
const GRAIN_SHADER: &str = concat!(
    "float grainNoise(uint seed,int gx,int gy,uint c){",
    "uint h=seed^(uint(gx)*374761393u)^(uint(gy)*668265263u)^(c*2246822519u);",
    "h=(h^(h>>13u))*1274126177u;h^=h>>16u;return float(h&0xffffu)/32767.5-1.;}",
    "int grainDiv(int a,int g){return a>=0?a/g:-((-a+g-1)/g);}",
    "vec4 wavyEffect(vec4 v,vec2 p,vec2 s){",
    "float amount=clamp(values[0]/100.,0.,1.);if(amount<=0.||v.a<=0.)return v;",
    "int cell=max(1,int(floor(clamp(values[1],.5,20.)*wavyScale+.5)));",
    "float colourful=clamp(values[2]/100.,0.,1.);int seedValue=int(values[3]);",
    "if(values[4]>.5){float steps=wavySeconds*clamp(values[5],1.,120.);",
    "seedValue+=int(floor(steps+max(1e-4,abs(steps)*4e-7)))*7919;}",
    "uint seed=uint(seedValue)*2654435761u;",
    "vec4 b=wavyBox;if(!(b.z>0.&&b.w>0.))b=vec4(0.,0.,s);ivec2 at=ivec2(floor(p))-ivec2(floor(b.xy+b.zw*.5));",
    "int gx=grainDiv(at.x,cell),gy=grainDiv(at.y,cell);",
    "float l=clamp(.2126*v.r+.7152*v.g+.0722*v.b,0.,1.);float weight=.35+.65*4.*l*(1.-l);",
    "float grey=grainNoise(seed,gx,gy,0u);vec3 o;",
    "for(int c=0;c<3;++c){float nn=grey*(1.-colourful)+grainNoise(seed,gx,gy,uint(c)+1u)*colourful;",
    "o[c]=clamp(v[c]+nn*amount*.5*weight,0.,1.);}",
    "return vec4(o,v.a);}\0"
);
unsafe extern "C" fn grain_control_state(v: *const f32, n: i32, parameter: i32) -> u32 {
    if parameter == GRAIN_RATE as i32 && !grain_varies_of(values(v, n)) {
        WFX_CONTROL_DIMMED
    } else {
        0
    }
}

// ---- Vignette --------------------------------------------------------------
const VIG_COLOUR: usize = 3;
const VIG_ROUNDNESS: usize = 7;
#[derive(Clone, Copy)]
struct VignetteQuads<'a> {
    across: &'a [f32],
    down: __m128,
    start: __m128,
    span: __m128,
    amount: __m128,
    tint: [__m128; 3],
    tinted: bool,
    inside: __m128,
    outside: __m128,
    edge: __m128,
}
impl VignetteQuads<'_> {
    #[inline(always)]
    unsafe fn reach(&self, s: __m128) -> __m128 {
        _mm_div_ps(_mm_sub_ps(_mm_div_ps(_mm_sqrt_ps(s), _mm_set1_ps(1.41421356)), self.start), self.span)
    }
    #[inline(always)]
    unsafe fn factor_at(&self, reached: __m128) -> __m128 {
        let t = clamp_unit(reached);
        let smooth = _mm_mul_ps(_mm_sub_ps(_mm_set1_ps(3.0), _mm_add_ps(t, t)), _mm_mul_ps(t, t));
        _mm_sub_ps(_mm_set1_ps(1.0), _mm_mul_ps(smooth, self.amount))
    }
    #[inline(always)]
    unsafe fn work(&self, x: i32, r: &mut __m128, g: &mut __m128, b: &mut __m128, a: &__m128) -> bool {
        let clear = _mm_cmple_ps(*a, _mm_setzero_ps());
        let skipped = _mm_movemask_ps(clear);
        if skipped == 15 {
            return false;
        }
        let s = _mm_add_ps(_mm_loadu_ps(self.across.as_ptr().add(x as usize)), self.down);
        let factor = if _mm_movemask_ps(_mm_cmple_ps(s, self.inside)) == 15 {
            _mm_set1_ps(1.0)
        } else if _mm_movemask_ps(_mm_cmpge_ps(s, self.outside)) == 15 {
            self.edge
        } else {
            self.factor_at(self.reach(s))
        };
        let (mut nr, mut ng, mut nb) = (_mm_mul_ps(factor, *r), _mm_mul_ps(factor, *g), _mm_mul_ps(factor, *b));
        if self.tinted {
            let rest = _mm_sub_ps(_mm_set1_ps(1.0), factor);
            nr = _mm_add_ps(_mm_mul_ps(rest, self.tint[0]), nr);
            ng = _mm_add_ps(_mm_mul_ps(rest, self.tint[1]), ng);
            nb = _mm_add_ps(_mm_mul_ps(rest, self.tint[2]), nb);
        }
        if skipped != 0 {
            nr = pick(clear, *r, nr);
            ng = pick(clear, *g, ng);
            nb = pick(clear, *b, nb);
        }
        *r = nr;
        *g = ng;
        *b = nb;
        true
    }
}
unsafe extern "C" fn vignette_inert(v: *const f32, n: i32) -> i32 {
    i32::from(clamp(divided(values(v, n), 0, 40.0, 100.0), 0.0, 1.0) <= 0.0)
}
unsafe extern "C" fn vignette_process(
    pixels: *mut c_void,
    width: i32,
    height: i32,
    stride: i32,
    v: *const f32,
    n: i32,
    context: *const Context,
) -> i32 {
    let Some((v, context)) = begin(v, n, context) else { return 1 };
    let amount = clamp(divided(v, 0, 40.0, 100.0), 0.0, 1.0);
    if amount <= 0.0 {
        return 0;
    }
    let start = clamp(divided(v, 1, 60.0, 100.0), 0.0, 1.0) * 0.9;
    let soft = clamp(divided(v, 2, 60.0, 100.0), 0.0, 1.0);
    let place = raster_place(&context, width, height);
    let (mut bx, mut by, mut bw, mut bh) = (context.box_x, context.box_y, context.box_width, context.box_height);
    if !(bw > 0.0 && bh > 0.0) {
        bx = 0.0;
        by = 0.0;
        bw = f64::from(place.width);
        bh = f64::from(place.height);
    }
    let (cx, cy) = ((bx + bw / 2.0) as f32, (by + bh / 2.0) as f32);
    let (mut half_w, mut half_h) = (max(1.0f32, bw as f32 / 2.0), max(1.0f32, bh as f32 / 2.0));
    let round = clamp(divided(v, VIG_ROUNDNESS, 0.0, 100.0), 0.0, 1.0);
    if round > 0.0 {
        let circle = (half_w * half_h).sqrt();
        half_w += (circle - half_w) * round;
        half_h += (circle - half_h) * round;
    }
    let tint = [
        clamp(value(v, VIG_COLOUR, 0.0), 0.0, 1.0),
        clamp(value(v, VIG_COLOUR + 1, 0.0), 0.0, 1.0),
        clamp(value(v, VIG_COLOUR + 2, 0.0), 0.0, 1.0),
    ];
    let tinted = tint[0] > 0.0 || tint[1] > 0.0 || tint[2] > 0.0;
    let span = max(0.05f32, soft * (1.0 - start) + 0.05);
    let finite = cx.is_finite() && cy.is_finite() && half_w.is_finite() && half_h.is_finite();
    let rows = Pixels::new(pixels, stride);
    if finite && width > 0 && height > 0 {
        // Four pixels at a time, the loop below to the bit.
        let mut across = vec![0.0f32; width as usize + 3];
        for (x, a) in across.iter_mut().take(width as usize).enumerate() {
            let nx = ((place.x + x as i32) as f32 + 0.5 - cx) / half_w;
            *a = nx * nx;
        }
        // SAFETY: SSE is part of x86-64.
        unsafe {
            let mut work = VignetteQuads {
                across: &across,
                down: _mm_setzero_ps(),
                start: _mm_set1_ps(start),
                span: _mm_set1_ps(span),
                amount: _mm_set1_ps(amount),
                tint: [_mm_set1_ps(tint[0]), _mm_set1_ps(tint[1]), _mm_set1_ps(tint[2])],
                tinted,
                inside: _mm_setzero_ps(),
                outside: _mm_setzero_ps(),
                edge: _mm_setzero_ps(),
            };
            // Where the factor is 1 and where it is 1 - amount, as values of
            // nx * nx + ny * ny, found by halving among the floats' bit patterns.
            let reach_of = |pattern: u32| _mm_cvtss_f32(work.reach(_mm_set1_ps(f32::from_bits(pattern))));
            let (mut inner, mut beyond) = (0u32, 0x7f800000u32);
            while beyond - inner > 1 {
                let middle = inner + (beyond - inner) / 2;
                if reach_of(middle) <= 0.0 {
                    inner = middle;
                } else {
                    beyond = middle;
                }
            }
            let (mut before, mut outer) = (0u32, 0x7f800000u32);
            while outer - before > 1 {
                let middle = before + (outer - before) / 2;
                if reach_of(middle) >= 1.0 {
                    outer = middle;
                } else {
                    before = middle;
                }
            }
            work.inside = _mm_set1_ps(f32::from_bits(inner));
            work.outside = _mm_set1_ps(f32::from_bits(outer));
            work.edge = work.factor_at(_mm_set1_ps(1.0));
            let work = work;
            each_row(rows, width, height, &context, #[inline(always)] |y, row| {
                let ny = ((place.y + y) as f32 + 0.5 - cy) / half_h;
                let mut line = work;
                line.down = _mm_set1_ps(ny * ny);
                quads(row, width, &|x, r: &mut __m128, g: &mut __m128, b: &mut __m128, a: &__m128| line.work(x, r, g, b, a));
            });
        }
        return 0;
    }
    each_row(rows, width, height, &context, #[inline(always)] |y, row| {
        let ny = ((place.y + y) as f32 + 0.5 - cy) / half_h;
        for (x, p) in (0..width).zip(row.chunks_exact_mut(4)) {
            if p[3] <= 0.0 {
                continue;
            }
            let nx = ((place.x + x) as f32 + 0.5 - cx) / half_w;
            let d = (nx * nx + ny * ny).sqrt() / 1.41421356;
            let mut t = clamp((d - start) / span, 0.0, 1.0);
            t = t * t * (3.0 - 2.0 * t);
            let factor = 1.0 - amount * t;
            p[0] *= factor;
            p[1] *= factor;
            p[2] *= factor;
            if tinted {
                for c in 0..3 {
                    p[c] += tint[c] * (1.0 - factor);
                }
            }
        }
    });
    0
}
const VIGNETTE_SHADER: &str = concat!(
    "vec4 wavyEffect(vec4 v,vec2 p,vec2 s){",
    "float amount=clamp(values[0]/100.,0.,1.);if(amount<=0.||v.a<=0.)return v;",
    "float start=clamp(values[1]/100.,0.,1.)*.9;float soft=clamp(values[2]/100.,0.,1.);",
    "vec4 b=wavyBox;if(!(b.z>0.&&b.w>0.))b=vec4(0.,0.,s);",
    "vec2 c=b.xy+b.zw/2.;float hw=max(1.,b.z/2.),hh=max(1.,b.w/2.);",
    "float roundness=clamp(values[7]/100.,0.,1.);",
    "if(roundness>0.){float circle=sqrt(hw*hh);hw+=(circle-hw)*roundness;hh+=(circle-hh)*roundness;}",
    "vec3 tint=clamp(vec3(values[3],values[4],values[5]),0.,1.);",
    "float span=max(.05,soft*(1.-start)+.05);",
    "vec2 n=(p-c)/vec2(hw,hh);float d=sqrt(n.x*n.x+n.y*n.y)/1.41421356;",
    "float t=clamp((d-start)/span,0.,1.);t=t*t*(3.-2.*t);float f=1.-amount*t;",
    "vec3 o=v.rgb*f;if(tint.r>0.||tint.g>0.||tint.b>0.)o+=tint*(1.-f);",
    "return vec4(o,v.a);}\0"
);
static VIGNETTE_PARAMETERS: Shared<[Parameter; 5]> = Shared([
    number(c"amount", c"Amount", 0.0, 100.0, 40.0, 1.0, Some(c" %"), None),
    number(c"size", c"Size", 0.0, 100.0, 60.0, 1.0, Some(c" %"), None),
    number(c"softness", c"Softness", 0.0, 100.0, 60.0, 1.0, Some(c" %"), None),
    color(c"color", c"Colour", 0.0, 0.0, 0.0, 1.0),
    number(c"roundness", c"Roundness", 0.0, 100.0, 0.0, 1.0, Some(c" %"), None),
]);
static VIGNETTE_HELP: Shared<[*const c_char; 5]> = Shared([
    c"How far the edges go toward the colour".as_ptr(),
    c"How much of the middle is left untouched".as_ptr(),
    c"How gradually the edge fades in".as_ptr(),
    c"What the edges turn toward: black darkens, white fades out, a colour tints".as_ptr(),
    c"0 follows the layer's proportions, 100 is a circle".as_ptr(),
]);

// ---- Tile Repeat -------------------------------------------------------------
static TILE_PARAMETERS: Shared<[Parameter; 22]> = Shared([
    number(c"tileWidth", c"Tile Width", 1.0, 1000.0, 100.0, 1.0, Some(c" %"), None),
    number(c"tileHeight", c"Tile Height", 1.0, 1000.0, 100.0, 1.0, Some(c" %"), None),
    group(c"Gap", false),
    number(c"gapX", c"Gap X", 0.0, 1000.0, 0.0, 1.0, Some(c" %"), None),
    number(c"gapY", c"Gap Y", 0.0, 1000.0, 0.0, 1.0, Some(c" %"), None),
    group_end(),
    group(c"Shift", false),
    number(c"shiftX", c"Shift X", -100000.0, 100000.0, 0.0, 1.0, Some(c" %"), None),
    number(c"shiftY", c"Shift Y", -100000.0, 100000.0, 0.0, 1.0, Some(c" %"), None),
    group_end(),
    group(c"Edges", false),
    number(c"extend", c"Extend", 0.0, 4000.0, 0.0, 1.0, Some(c" px"), None),
    toggle(c"mirror", c"Mirror Edges", false, None),
    group_end(),
    group(c"Stagger", false),
    number(c"stagger", c"Stagger", 0.0, 100.0, 0.0, 1.0, Some(c" %"), None),
    choice(c"staggerAlong", c"Stagger Along", c"Rows\nColumns", 2, 0),
    group_end(),
    group(c"Alternate", false),
    number(c"alternate", c"Alternate", -100000.0, 100000.0, 0.0, 1.0, Some(c" %"), None),
    toggle(c"alternateUpDown", c"Columns Up / Down", false, None),
    group_end(),
]);
static TILE_HELP: Shared<[*const c_char; 22]> = Shared([
    c"How wide each tile is, as a part of the layer's width (100% = the layer itself).".as_ptr(),
    c"How tall each tile is, as a part of the layer's height.".as_ptr(),
    c"Empty space between the tiles.".as_ptr(),
    c"Space between tiles side by side, as a part of a tile's width.".as_ptr(),
    c"Space between rows of tiles, as a part of a tile's height.".as_ptr(),
    std::ptr::null(),
    c"Slides the whole pattern. 100% is one tile and its gap, so keying 0 to 100% loops without a jump.".as_ptr(),
    c"Slides the pattern sideways, in tiles (100% = one tile and its gap).".as_ptr(),
    c"Slides the pattern up or down, in tiles (100% = one tile and its gap).".as_ptr(),
    std::ptr::null(),
    c"How far the tiles carry on past the layer, and how neighbouring tiles meet.".as_ptr(),
    c"How far past the layer's own edges the tiles continue, in pixels. At 0 only the layer's own box is filled.".as_ptr(),
    c"Every other tile is flipped, so neighbours meet without a seam.".as_ptr(),
    std::ptr::null(),
    c"Offsets every other row (or column) once, like bricks.".as_ptr(),
    c"How far every other row is offset, as a part of a tile (50% = bricks).".as_ptr(),
    c"Offset every other row, or every other column.".as_ptr(),
    std::ptr::null(),
    c"Moves neighbouring rows the opposite way: row A left, row B right, row A left...".as_ptr(),
    c"How far row A moves left and row B moves right, in tiles. Key it 0 to 100% for a seamless loop.".as_ptr(),
    c"Columns instead of rows: column A moves up, column B moves down.".as_ptr(),
    std::ptr::null(),
]);
unsafe extern "C" fn tile_control_state(v: *const f32, n: i32, parameter: i32) -> u32 {
    const STAGGER_ALONG: i32 = 16;
    if parameter == STAGGER_ALONG && value(values(v, n), 8, 0.0) == 0.0 {
        WFX_CONTROL_DIMMED
    } else {
        0
    }
}
struct TileValues {
    width: f64,
    height: f64,
    gap_x: f64,
    gap_y: f64,
    shift_x: f64,
    shift_y: f64,
    extend: f64,
    stagger: f64,
    alternate: f64,
    mirror: bool,
    columns: bool,
    up_down: bool,
}
fn tile_values(v: &[f32]) -> TileValues {
    TileValues {
        width: clamp(f64::from(value(v, 0, 100.0)), 1.0, 1000.0) / 100.0,
        height: clamp(f64::from(value(v, 1, 100.0)), 1.0, 1000.0) / 100.0,
        gap_x: clamp(f64::from(value(v, 2, 0.0)), 0.0, 1000.0) / 100.0,
        gap_y: clamp(f64::from(value(v, 3, 0.0)), 0.0, 1000.0) / 100.0,
        shift_x: clamp(f64::from(value(v, 4, 0.0)), -100000.0, 100000.0) / 100.0,
        shift_y: clamp(f64::from(value(v, 5, 0.0)), -100000.0, 100000.0) / 100.0,
        extend: clamp(f64::from(value(v, 6, 0.0)), 0.0, 4000.0),
        stagger: clamp(f64::from(value(v, 8, 0.0)), 0.0, 100.0) / 100.0,
        alternate: clamp(f64::from(value(v, 10, 0.0)), -100000.0, 100000.0) / 100.0,
        mirror: value(v, 7, 0.0) >= 0.5,
        columns: value(v, 9, 0.0) >= 0.5,
        up_down: value(v, 11, 0.0) >= 0.5,
    }
}
unsafe extern "C" fn tile_inert(v: *const f32, n: i32) -> i32 {
    let t = tile_values(values(v, n));
    i32::from(
        t.width == 1.0
            && t.height == 1.0
            && t.gap_x == 0.0
            && t.gap_y == 0.0
            && t.shift_x == 0.0
            && t.shift_y == 0.0
            && t.extend == 0.0
            && t.stagger == 0.0
            && t.alternate == 0.0,
    )
}
unsafe extern "C" fn tile_reach(v: *const f32, n: i32, _scale: f64) -> f64 {
    let extend = tile_values(values(v, n)).extend;
    if extend > 0.0 {
        (extend / 16.0).ceil() * 16.0
    } else {
        0.0
    }
}
/// std::floor of a double to the bit, without a call into the library: what
/// has no fraction (whole numbers, -0, the infinities, all from 2^52 on) and
/// what is no number come back as they are; the rest is cut toward nought by
/// the processor and taken one lower below nought.
#[inline(always)]
fn floor_f64(v: f64) -> f64 {
    if !(v.abs() < 4503599627370496.0) {
        return v;
    }
    // SAFETY: SSE2 is part of x86-64.
    let cut = unsafe { _mm_cvttsd_si64(_mm_set_sd(v)) } as f64;
    if cut == v {
        v
    } else if cut > v {
        cut - 1.0
    } else {
        cut
    }
}
/// (long long)std::floor(index) is odd, converted as MSVC does (cvttsd2si):
/// the lowest long for what is past its range or no number.
#[inline(always)]
fn odd(index: f64) -> bool {
    // SAFETY: SSE2 is part of x86-64.
    let i = unsafe { _mm_cvttsd_si64(_mm_set_sd(floor_f64(index))) };
    ((i % 2) + 2) % 2 == 1
}
/// How much of a pixel a tile covers across a gap, and where in the tile it falls.
fn across_gap(f: &mut f64, gap: f64, size: f64) -> f64 {
    if gap <= 0.0 {
        return 1.0;
    }
    *f = (*f - 0.5) * (1.0 + gap) + 0.5;
    let at = *f * size;
    *f = clamp(*f, 0.0, 1.0);
    clamp(min(at + 0.5, size) - max(at - 0.5, 0.0), 0.0, 1.0)
}
unsafe extern "C" fn tile_process(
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
        return 1;
    }
    let t = tile_values(v);
    let scale = if context.scale > 0.0 { context.scale } else { 1.0 };
    let bx0 = clamp(trunc_f64_i32((context.box_x + 1e-6).floor()), 0, width);
    let by0 = clamp(trunc_f64_i32((context.box_y + 1e-6).floor()), 0, height);
    let bx1 = clamp(trunc_f64_i32((context.box_x + context.box_width - 1e-6).ceil()), 0, width);
    let by1 = clamp(trunc_f64_i32((context.box_y + context.box_height - 1e-6).ceil()), 0, height);
    let (bw, bh) = (bx1 - bx0, by1 - by0);
    if bw <= 0 || bh <= 0 {
        return 0;
    }
    let rows = Pixels::new(pixels, stride);
    let (bwu, bhu) = (bw as usize, bh as usize);
    let mut layer = vec![0.0f32; bwu * bhu * 4];
    for y in 0..bh {
        // SAFETY: row by0 + y of the host's picture, read before any worker writes.
        let row = rows.floats(by0 + y, width as usize * 4);
        layer[y as usize * bwu * 4..][..bwu * 4].copy_from_slice(&row[bx0 as usize * 4..bx0 as usize * 4 + bwu * 4]);
    }
    let (box_x, box_y, box_w, box_h) = (context.box_x, context.box_y, context.box_width, context.box_height);
    let (tile_w, tile_h) = (box_w * t.width, box_h * t.height);
    let (step_w, step_h) = (tile_w * (1.0 + t.gap_x), tile_h * (1.0 + t.gap_y));
    let centre_x = box_x + box_w / 2.0 + t.shift_x * step_w;
    let centre_y = box_y + box_h / 2.0 + t.shift_y * step_h;
    let gaps = t.gap_x > 0.0 || t.gap_y > 0.0;
    let grow = t.extend * scale;
    let fx0 = clamp(trunc_f64_i32((f64::from(bx0) - grow).floor()), 0, width);
    let fx1 = clamp(trunc_f64_i32((f64::from(bx1) + grow).ceil()), 0, width);
    let fy0 = clamp(trunc_f64_i32((f64::from(by0) - grow).floor()), 0, height);
    let fy1 = clamp(trunc_f64_i32((f64::from(by1) + grow).ceil()), 0, height);
    let place = |at: f64, centre: f64, step: f64| (at + 0.5 - centre) / step + 0.5;
    if !place(f64::from(fx0), centre_x, step_w).is_finite()
        || !place(f64::from(fx1 - 1), centre_x, step_w).is_finite()
        || !place(f64::from(fy0), centre_y, step_h).is_finite()
        || !place(f64::from(fy1 - 1), centre_y, step_h).is_finite()
    {
        return 0;
    }
    let layer = &layer;
    // Bilinear, held inside the layer, the four channels of a pixel at once:
    // (a(1 - tx) + b tx)(1 - ty) + (c(1 - tx) + d tx)ty, each sum with the
    // operand in front that MSVC's addss had there (its listing) -- where two
    // values that are no number meet, the one it kept.
    let sample = |sx: f64, sy: f64| -> __m128 {
        let sx = clamp(sx - 0.5, 0.0, f64::from(bw) - 1.0);
        let sy = clamp(sy - 0.5, 0.0, f64::from(bh) - 1.0);
        // A place is a number here (tile_process makes sure); were one not, the
        // C++ read outside the layer, and these clamps keep inside it.
        let (x0, y0) = (clamp(trunc_f64_i32(sx), 0, bw - 1), clamp(trunc_f64_i32(sy), 0, bh - 1));
        let (x1, y1) = (min(x0 + 1, bw - 1), min(y0 + 1, bh - 1));
        let (tx, ty) = ((sx - f64::from(x0)) as f32, (sy - f64::from(y0)) as f32);
        let at = |x: i32, y: i32| (y as usize * bwu + x as usize) * 4;
        // SAFETY: the four pixels are inside the layer; SSE is part of x86-64.
        unsafe {
            let base = layer.as_ptr();
            let (a, b) = (_mm_loadu_ps(base.add(at(x0, y0))), _mm_loadu_ps(base.add(at(x1, y0))));
            let (c, d) = (_mm_loadu_ps(base.add(at(x0, y1))), _mm_loadu_ps(base.add(at(x1, y1))));
            let (across, rest) = (_mm_set1_ps(tx), _mm_set1_ps(1.0 - tx));
            let top = _mm_mul_ps(b, across);
            let top = first_nan(top, _mm_add_ps(top, _mm_mul_ps(a, rest)));
            let bottom = _mm_mul_ps(d, across);
            let bottom = first_nan(bottom, _mm_add_ps(bottom, _mm_mul_ps(c, rest)));
            let upper = _mm_mul_ps(top, _mm_set1_ps(1.0 - ty));
            first_nan(upper, _mm_add_ps(upper, _mm_mul_ps(bottom, _mm_set1_ps(ty))))
        }
    };
    each_row(rows, width, height, &context, #[inline(always)] |y, line| {
        if y < fy0 || y >= fy1 {
            line.fill(0.0);
            return;
        }
        line[..fx0 as usize * 4].fill(0.0);
        line[fx1 as usize * 4..].fill(0.0);
        let v0 = (f64::from(y) + 0.5 - centre_y) / step_h + 0.5;
        let out = line.as_mut_ptr();
        for x in fx0..fx1 {
            let mut u = (f64::from(x) + 0.5 - centre_x) / step_w + 0.5;
            let mut vv = v0;
            if t.stagger > 0.0 {
                if !t.columns {
                    if odd(vv) {
                        u += t.stagger;
                    }
                } else if odd(u) {
                    vv += t.stagger;
                }
            }
            if t.alternate != 0.0 {
                if !t.up_down {
                    u += if odd(vv) { -t.alternate } else { t.alternate };
                } else {
                    vv += if odd(u) { -t.alternate } else { t.alternate };
                }
            }
            let (mut fu, mut fv) = (u - floor_f64(u), vv - floor_f64(vv));
            // SAFETY: x is on this row, which is this worker's; SSE is part of x86-64.
            unsafe {
                let to = out.add(x as usize * 4);
                let mut cover = 1.0;
                if gaps {
                    cover = across_gap(&mut fu, t.gap_x, tile_w) * across_gap(&mut fv, t.gap_y, tile_h);
                    if cover <= 0.0 {
                        _mm_storeu_ps(to, _mm_setzero_ps());
                        continue;
                    }
                }
                if t.mirror {
                    if odd(u) {
                        fu = 1.0 - fu;
                    }
                    if odd(vv) {
                        fv = 1.0 - fv;
                    }
                }
                let mut pixel = sample(box_x - f64::from(bx0) + fu * box_w, box_y - f64::from(by0) + fv * box_h);
                // Premultiplied, so the part of the pixel the tile covers is all four.
                if cover < 1.0 {
                    pixel = _mm_mul_ps(pixel, _mm_set1_ps(cover as f32));
                }
                _mm_storeu_ps(to, pixel);
            }
        }
    });
    0
}
const TILE_SHADER: &str = concat!(
    "vec4 tlTexel(int x,int y){vec4 t=wavyPixel(ivec2(x,y));return vec4(t.rgb*t.a,t.a);}",
    "bool tlOdd(float index){float i=floor(index);return i-2.*floor(i*.5)==1.;}",
    "float tlAcross(inout float f,float gap,float size){if(gap<=0.)return 1.;f=(f-.5)*(1.+gap)+.5;float at=f*size;",
    "f=clamp(f,0.,1.);return clamp(min(at+.5,size)-max(at-.5,0.),0.,1.);}",
    "vec4 wavyEffect(vec4 v,vec2 p,vec2 s){",
    "float tw=clamp(values[0],1.,1000.)/100.,th=clamp(values[1],1.,1000.)/100.;",
    "float gapX=clamp(values[2],0.,1000.)/100.,gapY=clamp(values[3],0.,1000.)/100.;",
    "float shiftX=mod(clamp(values[4],-100000.,100000.),200.)/100.,shiftY=mod(clamp(values[5],-100000.,100000.),200.)/100.;",
    "float grow=clamp(values[6],0.,4000.)*(wavyScale>0.?wavyScale:1.),stagger=clamp(values[8],0.,100.)/100.;",
    "float alternate=mod(clamp(values[10],-100000.,100000.),200.)/100.;",
    "bool mirror=values[7]>=.5,columns=values[9]>=.5,upDown=values[11]>=.5;",
    "vec4 b=wavyBox;int W=int(s.x),H=int(s.y);",
    "int bx0=clamp(int(floor(b.x+1e-6)),0,W),by0=clamp(int(floor(b.y+1e-6)),0,H);",
    "int bx1=clamp(int(ceil(b.x+b.z-1e-6)),0,W),by1=clamp(int(ceil(b.y+b.w-1e-6)),0,H);",
    "int bw=bx1-bx0,bh=by1-by0;if(bw<=0||bh<=0)return v.a>0.?v:vec4(0.);",
    "float tileW=b.z*tw,tileH=b.w*th,stepW=tileW*(1.+gapX),stepH=tileH*(1.+gapY);",
    "float centreX=b.x+b.z/2.+shiftX*stepW,centreY=b.y+b.w/2.+shiftY*stepH;",
    "int fx0=clamp(int(floor(float(bx0)-grow)),0,W),fx1=clamp(int(ceil(float(bx1)+grow)),0,W);",
    "int fy0=clamp(int(floor(float(by0)-grow)),0,H),fy1=clamp(int(ceil(float(by1)+grow)),0,H);",
    "ivec2 at=ivec2(p);if(at.x<fx0||at.x>=fx1||at.y<fy0||at.y>=fy1)return vec4(0.);",
    "float u=(p.x-centreX)/stepW+.5,vv=(p.y-centreY)/stepH+.5;",
    "if(stagger>0.){if(!columns){if(tlOdd(vv))u+=stagger;}else if(tlOdd(u))vv+=stagger;}",
    "if(alternate!=0.){if(!upDown)u+=tlOdd(vv)?-alternate:alternate;else vv+=tlOdd(u)?-alternate:alternate;}",
    "float fu=u-floor(u),fv=vv-floor(vv),cover=1.;",
    "if(gapX>0.||gapY>0.){cover=tlAcross(fu,gapX,tileW)*tlAcross(fv,gapY,tileH);if(cover<=0.)return vec4(0.);}",
    "if(mirror){if(tlOdd(u))fu=1.-fu;if(tlOdd(vv))fv=1.-fv;}",
    "float sx=clamp(b.x-float(bx0)+fu*b.z-.5,0.,float(bw-1)),sy=clamp(b.y-float(by0)+fv*b.w-.5,0.,float(bh-1));",
    "int x0=int(sx),y0=int(sy),x1=min(x0+1,bw-1),y1=min(y0+1,bh-1);float tx=sx-float(x0),ty=sy-float(y0);",
    "vec4 o=(tlTexel(bx0+x0,by0+y0)*(1.-tx)+tlTexel(bx0+x1,by0+y0)*tx)*(1.-ty)+",
    "(tlTexel(bx0+x0,by0+y1)*(1.-tx)+tlTexel(bx0+x1,by0+y1)*tx)*ty;",
    "o*=cover;return o.a>0.?vec4(o.rgb/o.a,o.a):vec4(0.);}\0"
);

// ---- Gradient Map --------------------------------------------------------------
struct GradientMap {
    shadows: [f32; 3],
    midtones: [f32; 3],
    highlights: [f32; 3],
    midpoint: f32,
    amount: f32,
}
impl Grade for GradientMap {
    fn read(v: &[f32]) -> Self {
        let mut s = GradientMap { shadows: [0.0; 3], midtones: [0.0; 3], highlights: [0.0; 3], midpoint: 0.0, amount: 0.0 };
        for c in 0..3 {
            s.shadows[c] = value(v, c, if c == 2 { 0.22 } else { 0.06 });
            s.midtones[c] = value(v, 4 + c, if c == 0 { 0.93 } else if c == 1 { 0.27 } else { 0.45 });
            s.highlights[c] = value(v, 8 + c, if c == 2 { 0.78 } else { 0.98 });
        }
        s.midpoint = clamp(divided(v, 12, 50.0, 100.0), 0.01, 0.99);
        s.amount = clamp(divided(v, 13, 100.0, 100.0), 0.0, 1.0);
        s
    }
    #[inline(always)]
    fn apply(&self, p: &mut [f32]) {
        for px in p.chunks_exact_mut(4) {
            if px[3] <= 0.0 {
                continue;
            }
            let luma = clamp(0.2126 * px[0] + 0.7152 * px[1] + 0.0722 * px[2], 0.0, 1.0);
            for c in 0..3 {
                let mapped = if luma < self.midpoint {
                    self.shadows[c] + (self.midtones[c] - self.shadows[c]) * (luma / self.midpoint)
                } else {
                    self.midtones[c] + (self.highlights[c] - self.midtones[c]) * ((luma - self.midpoint) / (1.0 - self.midpoint))
                };
                px[c] = px[c] * (1.0 - self.amount) + mapped * self.amount;
            }
        }
    }
}
unsafe extern "C" fn map_inert(v: *const f32, n: i32) -> i32 {
    i32::from(clamp(divided(values(v, n), 13, 100.0, 100.0), 0.0, 1.0) <= 0.0)
}
unsafe extern "C" fn map_process(px: *mut c_void, w: i32, h: i32, s: i32, v: *const f32, n: i32, c: *const Context) -> i32 {
    grade_rows::<GradientMap>(px, w, h, s, v, n, c, map_inert)
}
static MAP_PARAMETERS: Shared<[Parameter; 5]> = Shared([
    color(c"shadows", c"Shadows", 0.06, 0.06, 0.22, 1.0),
    color(c"midtones", c"Midtones", 0.93, 0.27, 0.45, 1.0),
    color(c"highlights", c"Highlights", 0.98, 0.98, 0.78, 1.0),
    number(c"midpoint", c"Midpoint", 1.0, 99.0, 50.0, 1.0, Some(c" %"), None),
    number(c"amount", c"Amount", 0.0, 100.0, 100.0, 1.0, Some(c" %"), None),
]);
const MAP_SHADER: &str = concat!(
    "vec4 wavyEffect(vec4 v,vec2 p,vec2 s){float a=clamp(values[13]/100.,0.,1.);float m=clamp(values[12]/100.,.01,.99);",
    "float L=clamp(dot(v.rgb,vec3(.2126,.7152,.0722)),0.,1.);",
    "vec3 S=vec3(values[0],values[1],values[2]),M=vec3(values[4],values[5],values[6]),H=vec3(values[8],values[9],values[10]);",
    "vec3 c=L<m?S+(M-S)*(L/m):M+(H-M)*((L-m)/(1.-m));return vec4(v.rgb*(1.-a)+c*a,v.a);}\0"
);
static MAP_HELP: Shared<[*const c_char; 5]> = Shared([
    c"The colour the darkest parts become".as_ptr(),
    c"The colour the middle tones become".as_ptr(),
    c"The colour the brightest parts become".as_ptr(),
    c"Which brightness gets the Midtones colour".as_ptr(),
    c"How much of the mapped colour replaces the picture".as_ptr(),
]);

// ---- Posterize -------------------------------------------------------------------
struct Posterize {
    levels: f32,
}
fn posterize_levels(v: &[f32]) -> f32 {
    clamp(value(v, 0, 6.0), 2.0, 256.0).round()
}
impl Grade for Posterize {
    fn read(v: &[f32]) -> Self {
        Posterize { levels: posterize_levels(v) }
    }
    #[inline(always)]
    fn apply(&self, p: &mut [f32]) {
        let steps = self.levels - 1.0;
        for px in p.chunks_exact_mut(4) {
            if px[3] <= 0.0 {
                continue;
            }
            for value in px.iter_mut().take(3) {
                *value = (clamp(*value, 0.0, 1.0) * steps + 0.5).floor() / steps;
            }
        }
    }
}
unsafe extern "C" fn posterize_inert(v: *const f32, n: i32) -> i32 {
    i32::from(posterize_levels(values(v, n)) >= 256.0)
}
unsafe extern "C" fn posterize_process(px: *mut c_void, w: i32, h: i32, s: i32, v: *const f32, n: i32, c: *const Context) -> i32 {
    grade_rows::<Posterize>(px, w, h, s, v, n, c, posterize_inert)
}
static POSTERIZE_PARAMETERS: Shared<[Parameter; 1]> = Shared([number(c"levels", c"Levels", 2.0, 256.0, 6.0, 1.0, None, None)]);
const POSTERIZE_SHADER: &str = concat!(
    "vec4 wavyEffect(vec4 v,vec2 p,vec2 s){float l=floor(clamp(values[0],2.,256.)+.5)-1.;",
    "return vec4(floor(clamp(v.rgb,0.,1.)*l+.5)/l,v.a);}\0"
);
static POSTERIZE_HELP: Shared<[*const c_char; 1]> = Shared([c"How many steps each colour channel keeps (256 leaves the picture alone)".as_ptr()]);

// ---- Halftone ----------------------------------------------------------------------
unsafe extern "C" fn halftone_inert(v: *const f32, n: i32) -> i32 {
    i32::from(clamp(divided(values(v, n), 4, 100.0, 100.0), 0.0, 1.0) <= 0.0)
}
unsafe extern "C" fn halftone_process(
    pixels: *mut c_void,
    width: i32,
    height: i32,
    stride: i32,
    v: *const f32,
    n: i32,
    context: *const Context,
) -> i32 {
    let Some((v, context)) = begin(v, n, context) else { return 1 };
    let amount = clamp(divided(v, 4, 100.0, 100.0), 0.0, 1.0);
    if amount <= 0.0 {
        return 0;
    }
    let size = max(1.0, clamp(f64::from(value(v, 0, 10.0)), 2.0, 400.0) * context.scale) as f32;
    let angle = f64::from(value(v, 1, 45.0)) * PI / 180.0;
    let (cos_a, sin_a) = (angle.cos() as f32, angle.sin() as f32);
    let mode = clamp(lround(value(v, 2, 0.0)), 0, 2);
    let soft = max(2.0 / size, clamp(divided(v, 3, 20.0, 100.0), 0.0, 1.0) * 0.5);
    let place = raster_place(&context, width, height);
    // The screen lies on the layer, measured from the middle of its box: a dot
    // sits on the middle, Dot Size grows the screen out of it and Screen Angle
    // turns it about it.
    let (mx, my) = box_middle(&context, width, height);
    let ink = |darkness: f32, spot: f32| clamp((spot - (1.0 - clamp(darkness, 0.0, 1.0))) / soft + 0.5, 0.0, 1.0);
    each_row(Pixels::new(pixels, stride), width, height, &context, #[inline(always)] |y, row| {
        let py = (place.y + y) as f32 + 0.5 - my;
        let (py_sin, py_cos) = (py * sin_a, py * cos_a);
        for (x, p) in (0..width).zip(row.chunks_exact_mut(4)) {
            if p[3] <= 0.0 {
                continue;
            }
            let px = (place.x + x) as f32 + 0.5 - mx;
            let u = (px * cos_a + py_sin) / size;
            let w = (-px * sin_a + py_cos) / size;
            let tau = 6.28318531f32;
            let spot = 0.5 + 0.25 * ((tau * u).cos() + (tau * w).cos());
            let mut out = [0.0f32; 3];
            if mode == 0 {
                for c in 0..3 {
                    out[c] = 1.0 - ink(1.0 - clamp(p[c], 0.0, 1.0), spot);
                }
            } else {
                let luma = clamp(0.2126 * p[0] + 0.7152 * p[1] + 0.0722 * p[2], 0.0, 1.0);
                let dot = if mode == 1 { 1.0 - ink(1.0 - luma, spot) } else { ink(luma, spot) };
                out = [dot; 3];
            }
            for c in 0..3 {
                p[c] = p[c] * (1.0 - amount) + out[c] * amount;
            }
        }
    });
    0
}
static HALFTONE_PARAMETERS: Shared<[Parameter; 5]> = Shared([
    number(c"size", c"Dot Size", 2.0, 400.0, 10.0, 0.5, Some(c" px"), None),
    number(c"angle", c"Screen Angle", -360.0, 360.0, 45.0, 1.0, Some(c"\u{b0}"), None),
    choice(c"mode", c"Dots", c"Colour\nBlack on white\nWhite on black", 3, 0),
    number(c"softness", c"Softness", 0.0, 100.0, 20.0, 1.0, Some(c" %"), None),
    number(c"amount", c"Amount", 0.0, 100.0, 100.0, 1.0, Some(c" %"), None),
]);
static HALFTONE_HELP: Shared<[*const c_char; 5]> = Shared([
    c"The distance from one dot to the next, in layer pixels".as_ptr(),
    c"How the rows of dots are turned".as_ptr(),
    c"Colour: a dot per channel, like inks; or one set of dots in black or white".as_ptr(),
    c"How soft the edge of each dot is".as_ptr(),
    c"How much of the dotted picture replaces the picture".as_ptr(),
]);
const HALFTONE_SHADER: &str = concat!(
    "float htInk(float darkness,float spot,float soft){return clamp((spot-(1.-clamp(darkness,0.,1.)))/soft+.5,0.,1.);}",
    "vec4 wavyEffect(vec4 v,vec2 p,vec2 s){",
    "float amount=clamp(values[4]/100.,0.,1.);if(amount<=0.||v.a<=0.)return v;",
    "float size=max(1.,clamp(values[0],2.,400.)*wavyScale);",
    "float angle=mod(values[1],360.)*3.14159265358979/180.;float cA=cos(angle),sA=sin(angle);",
    "int mode=clamp(int(floor(values[2]+.5)),0,2);float soft=max(2./size,clamp(values[3]/100.,0.,1.)*.5);",
    "vec4 b=wavyBox;if(!(b.z>0.&&b.w>0.))b=vec4(0.,0.,s);vec2 q=p-(b.xy+b.zw*.5);",
    "float u=(q.x*cA+q.y*sA)/size,w=(-q.x*sA+q.y*cA)/size;",
    "float spot=.5+.25*(cos(6.28318531*(u-floor(u)))+cos(6.28318531*(w-floor(w))));vec3 o;",
    "if(mode==0){for(int c=0;c<3;++c)o[c]=1.-htInk(1.-clamp(v[c],0.,1.),spot,soft);}",
    "else{float l=clamp(.2126*v.r+.7152*v.g+.0722*v.b,0.,1.);o=vec3(mode==1?1.-htInk(1.-l,spot,soft):htInk(l,spot,soft));}",
    "return vec4(v.rgb*(1.-amount)+o*amount,v.a);}\0"
);

// ---- Scanlines -------------------------------------------------------------------
unsafe extern "C" fn scan_inert(v: *const f32, n: i32) -> i32 {
    i32::from(clamp(divided(values(v, n), 2, 40.0, 100.0), 0.0, 1.0) <= 0.0)
}
unsafe extern "C" fn scan_varies(v: *const f32, n: i32) -> i32 {
    i32::from(value(values(v, n), 4, 0.0).abs() > 1e-6)
}
unsafe extern "C" fn scan_process(
    pixels: *mut c_void,
    width: i32,
    height: i32,
    stride: i32,
    v: *const f32,
    n: i32,
    context: *const Context,
) -> i32 {
    let Some((v, context)) = begin(v, n, context) else { return 1 };
    let intensity = clamp(divided(v, 2, 40.0, 100.0), 0.0, 1.0);
    if intensity <= 0.0 {
        return 0;
    }
    let spacing = max(1.0, clamp(f64::from(value(v, 0, 4.0)), 1.0, 400.0) * context.scale) as f32;
    let thickness = clamp(divided(v, 1, 50.0, 100.0), 0.0, 1.0);
    let angle = f64::from(value(v, 3, 0.0)) * PI / 180.0;
    let (cos_a, sin_a) = (angle.cos() as f32, angle.sin() as f32);
    let drift = ((f64::from(value(v, 4, 0.0)) * context.scale * context.seconds) % f64::from(spacing)) as f32;
    let mask = value(v, 5, 0.0) > 0.5;
    let soft = max(1.0 / spacing, clamp(divided(v, 6, 50.0, 100.0), 0.0, 1.0) * 0.5);
    let stripe = max(1.0f32, spacing / 3.0);
    let place = raster_place(&context, width, height);
    // The lines lie on the layer, measured from the middle of its box, so
    // Spacing spreads them out of the middle and Angle turns them about it.
    let (mx, my) = box_middle(&context, width, height);
    each_row(Pixels::new(pixels, stride), width, height, &context, #[inline(always)] |y, row| {
        let py = (place.y + y) as f32 + 0.5 - my;
        let (py_cos, py_sin) = (py * cos_a, py * sin_a);
        for (x, p) in (0..width).zip(row.chunks_exact_mut(4)) {
            if p[3] <= 0.0 {
                continue;
            }
            let px = (place.x + x) as f32 + 0.5 - mx;
            // Across the lines, in lines: the fraction of a line this pixel is at.
            let mut across = (-px * sin_a + py_cos - drift) / spacing;
            across -= across.floor();
            let from_middle = (across - 0.5).abs() * 2.0;
            let dark = clamp((thickness - from_middle) / soft + 0.5, 0.0, 1.0) * intensity;
            let mut keep = [1.0 - dark; 3];
            if mask {
                let along = px * cos_a + py_sin;
                let lit = trunc_i32((along / stripe).floor()) % 3;
                for (c, k) in keep.iter_mut().enumerate() {
                    if c as i32 != (lit + 3) % 3 {
                        *k *= 1.0 - 0.6 * intensity;
                    }
                }
            }
            for c in 0..3 {
                p[c] *= keep[c];
            }
        }
    });
    0
}
static SCAN_PARAMETERS: Shared<[Parameter; 7]> = Shared([
    number(c"spacing", c"Spacing", 1.0, 400.0, 4.0, 0.5, Some(c" px"), None),
    number(c"thickness", c"Thickness", 0.0, 100.0, 50.0, 1.0, Some(c" %"), None),
    number(c"intensity", c"Intensity", 0.0, 100.0, 40.0, 1.0, Some(c" %"), None),
    number(c"angle", c"Angle", -360.0, 360.0, 0.0, 1.0, Some(c"\u{b0}"), None),
    number(c"speed", c"Scroll", -4000.0, 4000.0, 0.0, 1.0, Some(c" px/s"), None),
    toggle(c"mask", c"RGB Mask", false, None),
    number(c"softness", c"Softness", 0.0, 100.0, 50.0, 1.0, Some(c" %"), None),
]);
static SCAN_HELP: Shared<[*const c_char; 7]> = Shared([
    c"The distance from one line to the next, in layer pixels".as_ptr(),
    c"How much of each line is dark".as_ptr(),
    c"How dark the lines are".as_ptr(),
    c"0 runs the lines across, 90 up and down".as_ptr(),
    c"How fast the lines drift, in layer pixels a second".as_ptr(),
    c"The red, green and blue stripes of a screen".as_ptr(),
    c"How soft the edges of the lines are".as_ptr(),
]);
const SCAN_SHADER: &str = concat!(
    "vec4 wavyEffect(vec4 v,vec2 p,vec2 s){",
    "float intensity=clamp(values[2]/100.,0.,1.);if(intensity<=0.||v.a<=0.)return v;",
    "float spacing=max(1.,clamp(values[0],1.,400.)*wavyScale);float thickness=clamp(values[1]/100.,0.,1.);",
    "float angle=mod(values[3],360.)*3.14159265358979/180.;float cA=cos(angle),sA=sin(angle);",
    "float travel=values[4]*wavyScale*wavySeconds;float drift=travel-spacing*trunc(travel/spacing);",
    "float soft=max(1./spacing,clamp(values[6]/100.,0.,1.)*.5);float stripe=max(1.,spacing/3.);",
    "vec4 b=wavyBox;if(!(b.z>0.&&b.w>0.))b=vec4(0.,0.,s);vec2 q=p-(b.xy+b.zw*.5);",
    "float across=(-q.x*sA+q.y*cA-drift)/spacing;across-=floor(across);",
    "float dark=clamp((thickness-abs(across-.5)*2.)/soft+.5,0.,1.)*intensity;vec3 keep=vec3(1.-dark);",
    "if(values[5]>.5){float f=floor((q.x*cA+q.y*sA)/stripe);int lit=int(f-3.*floor((f+.5)/3.));",
    "for(int c=0;c<3;++c)if(c!=lit)keep[c]*=1.-.6*intensity;}",
    "return vec4(v.rgb*keep,v.a);}\0"
);

// ---- Light Sweep -------------------------------------------------------------------
const SWEEP_COLOUR: usize = 5;
const SWEEP_SPEED: usize = 9;
unsafe extern "C" fn sweep_inert(v: *const f32, n: i32) -> i32 {
    i32::from(clamp(divided(values(v, n), 4, 80.0, 100.0), 0.0, 2.0) <= 0.0)
}
unsafe extern "C" fn sweep_varies(v: *const f32, n: i32) -> i32 {
    i32::from(value(values(v, n), SWEEP_SPEED, 0.0).abs() > 1e-6)
}
unsafe extern "C" fn sweep_process(
    pixels: *mut c_void,
    width: i32,
    height: i32,
    stride: i32,
    v: *const f32,
    n: i32,
    context: *const Context,
) -> i32 {
    let Some((v, context)) = begin(v, n, context) else { return 1 };
    let intensity = clamp(divided(v, 4, 80.0, 100.0), 0.0, 2.0);
    if intensity <= 0.0 {
        return 0;
    }
    let place = raster_place(&context, width, height);
    let (mut bx, mut by, mut bw, mut bh) = (context.box_x, context.box_y, context.box_width, context.box_height);
    if !(bw > 0.0 && bh > 0.0) {
        bx = 0.0;
        by = 0.0;
        bw = f64::from(place.width);
        bh = f64::from(place.height);
    }
    let angle = f64::from(value(v, 1, 15.0)) * PI / 180.0;
    let (dx, dy) = (angle.cos() as f32, angle.sin() as f32); // the way the light travels
    let half = max(1.0, clamp(f64::from(value(v, 2, 80.0)), 1.0, 20000.0) * context.scale) as f32 / 2.0;
    let soft = clamp(divided(v, 3, 70.0, 100.0), 0.0, 1.0);
    let core = half * (1.0 - soft);
    let mut position = f64::from(value(v, 0, 50.0)) / 100.0;
    let speed = f64::from(value(v, SWEEP_SPEED, 0.0));
    if speed.abs() > 1e-6 {
        let turns = position + speed * context.seconds;
        position = turns - turns.floor();
    }
    let (mut low, mut high) = (1e30f32, -1e30f32);
    for corner in [[bx, by], [bx + bw, by], [bx, by + bh], [bx + bw, by + bh]] {
        let along = corner[0] as f32 * dx + corner[1] as f32 * dy;
        low = min(low, along);
        high = max(high, along);
    }
    let middle = (f64::from(low - half) + f64::from(high - low + 2.0 * half) * position) as f32;
    let tint = [
        clamp(value(v, SWEEP_COLOUR, 1.0), 0.0, 1.0),
        clamp(value(v, SWEEP_COLOUR + 1, 1.0), 0.0, 1.0),
        clamp(value(v, SWEEP_COLOUR + 2, 1.0), 0.0, 1.0),
    ];
    each_row(Pixels::new(pixels, stride), width, height, &context, #[inline(always)] |y, row| {
        let py = (place.y + y) as f32 + 0.5;
        let down = py * dy;
        for (x, p) in (0..width).zip(row.chunks_exact_mut(4)) {
            if p[3] <= 0.0 {
                continue;
            }
            let px = (place.x + x) as f32 + 0.5;
            let distance = (px * dx + down - middle).abs();
            if distance >= half {
                continue;
            }
            let mut k = if distance <= core { 1.0 } else { (half - distance) / max(1e-3f32, half - core) };
            k = k * k * (3.0 - 2.0 * k) * intensity;
            for c in 0..3 {
                p[c] = min(1.0f32, p[c] + tint[c] * k);
            }
        }
    });
    0
}
static SWEEP_PARAMETERS: Shared<[Parameter; 7]> = Shared([
    number(c"position", c"Position", -100.0, 200.0, 50.0, 0.5, Some(c" %"), None),
    number(c"angle", c"Direction", -3600.0, 3600.0, 15.0, 1.0, Some(c"\u{b0}"), None),
    number(c"width", c"Width", 1.0, 20000.0, 80.0, 1.0, Some(c" px"), None),
    number(c"softness", c"Softness", 0.0, 100.0, 70.0, 1.0, Some(c" %"), None),
    number(c"intensity", c"Intensity", 0.0, 200.0, 80.0, 1.0, Some(c" %"), None),
    color(c"color", c"Colour", 1.0, 1.0, 1.0, 1.0),
    number(c"speed", c"Speed (0 = by Position)", -20.0, 20.0, 0.0, 0.05, Some(c" /s"), None),
]);
static SWEEP_HELP: Shared<[*const c_char; 7]> = Shared([
    c"Where the band is across the layer: key it from 0 to 100 for one pass".as_ptr(),
    c"Which way the light travels (0 is to the right)".as_ptr(),
    c"How wide the band of light is, in layer pixels".as_ptr(),
    c"How gradually the band fades at its edges".as_ptr(),
    c"How bright the light is".as_ptr(),
    c"The colour of the light".as_ptr(),
    c"Passes a second by itself (0 leaves it to Position)".as_ptr(),
]);
const SWEEP_SHADER: &str = concat!(
    "vec4 wavyEffect(vec4 v,vec2 p,vec2 s){",
    "float intensity=clamp(values[4]/100.,0.,2.);if(intensity<=0.||v.a<=0.)return v;",
    "vec4 b=wavyBox;if(!(b.z>0.&&b.w>0.))b=vec4(0.,0.,s);",
    "float angle=mod(values[1],360.)*3.14159265358979/180.;float dx=cos(angle),dy=sin(angle);",
    "float hw=max(1.,clamp(values[2],1.,20000.)*wavyScale)/2.;float soft=clamp(values[3]/100.,0.,1.);float core=hw*(1.-soft);",
    "float position=values[0]/100.;",
    "if(abs(values[9])>1e-6){float turns=position+values[9]*wavySeconds;position=turns-floor(turns);}",
    "float a0=b.x*dx+b.y*dy,a1=(b.x+b.z)*dx+b.y*dy,a2=b.x*dx+(b.y+b.w)*dy,a3=(b.x+b.z)*dx+(b.y+b.w)*dy;",
    "float low=min(min(a0,a1),min(a2,a3)),high=max(max(a0,a1),max(a2,a3));",
    "float middle=low-hw+(high-low+2.*hw)*position;",
    "float gap=abs(p.x*dx+p.y*dy-middle);if(gap>=hw)return v;",
    "float k=gap<=core?1.:(hw-gap)/max(1e-3,hw-core);k=k*k*(3.-2.*k)*intensity;",
    "return vec4(min(vec3(1.),v.rgb+clamp(vec3(values[5],values[6],values[7]),0.,1.)*k),v.a);}\0"
);

// ---- Threshold ---------------------------------------------------------------------
// Every pixel black or white by its brightness; with Each Channel, red, green and
// blue each held against Level on their own, so a pixel takes one of eight colours.
struct Threshold {
    level: f32,
    soft: f32,
    each: bool,
}
impl Threshold {
    fn step(&self, value: f32) -> f32 {
        if self.soft <= 0.0 {
            return if value >= self.level { 1.0 } else { 0.0 };
        }
        let t = clamp((value - self.level) / self.soft + 0.5, 0.0, 1.0);
        t * t * (3.0 - 2.0 * t)
    }
}
impl Grade for Threshold {
    fn read(v: &[f32]) -> Self {
        Threshold {
            level: clamp(divided(v, 0, 128.0, 255.0), 0.0, 1.0),
            soft: clamp(divided(v, 1, 0.0, 100.0), 0.0, 1.0),
            each: lround(value(v, 2, 0.0)) == 1,
        }
    }
    #[inline(always)]
    fn apply(&self, p: &mut [f32]) {
        for px in p.chunks_exact_mut(4) {
            if px[3] <= 0.0 {
                continue;
            }
            if self.each {
                for c in px.iter_mut().take(3) {
                    *c = self.step(*c);
                }
                continue;
            }
            let out = self.step(0.2126 * px[0] + 0.7152 * px[1] + 0.0722 * px[2]);
            px[0] = out;
            px[1] = out;
            px[2] = out;
        }
    }
}
unsafe extern "C" fn never_inert(_v: *const f32, _n: i32) -> i32 {
    0
}
unsafe extern "C" fn threshold_process(px: *mut c_void, w: i32, h: i32, s: i32, v: *const f32, n: i32, c: *const Context) -> i32 {
    grade_rows::<Threshold>(px, w, h, s, v, n, c, never_inert)
}
static THRESHOLD_PARAMETERS: Shared<[Parameter; 3]> = Shared([
    number(c"level", c"Level", 0.0, 255.0, 128.0, 1.0, None, None),
    number(c"softness", c"Softness", 0.0, 100.0, 0.0, 0.5, Some(c" %"), None),
    choice(c"channels", c"Channels", c"Brightness\nEach Channel", 2, 0),
]);
const THRESHOLD_SHADER: &str = concat!(
    "vec4 wavyEffect(vec4 v,vec2 p,vec2 s){if(v.a<=0.)return v;float level=clamp(values[0]/255.,0.,1.);",
    "float soft=clamp(values[1]/100.,0.,1.);",
    "vec3 l=int(floor(values[2]+.5))==1?v.rgb:vec3(dot(v.rgb,vec3(.2126,.7152,.0722)));vec3 o;",
    "if(soft<=0.)o=vec3(l.r>=level?1.:0.,l.g>=level?1.:0.,l.b>=level?1.:0.);",
    "else{vec3 t=clamp((l-level)/soft+.5,0.,1.);o=t*t*(3.-2.*t);}",
    "return vec4(o,v.a);}\0"
);
static THRESHOLD_HELP: Shared<[*const c_char; 3]> = Shared([
    c"How bright a pixel (or, with Each Channel, each of its colours) must be to turn full on (out of 255)".as_ptr(),
    c"How gradually black turns to white around Level (0 is a hard step)".as_ptr(),
    c"Brightness: every pixel black or white. Each Channel: red, green and blue each on or off by itself, for eight bold colours".as_ptr(),
]);

// ---- Find Edges and Emboss ---------------------------------------------------------
/// The picture as it was, read with its edge pixel repeating beyond it.
struct Neighbours<'a> {
    source: &'a [f32],
    width: i32,
    height: i32,
}
impl Neighbours<'_> {
    #[inline(always)]
    fn at(&self, x: i32, y: i32) -> &[f32] {
        let (x, y) = (clamp(x, 0, self.width - 1) as usize, clamp(y, 0, self.height - 1) as usize);
        &self.source[(y * self.width as usize + x) * 4..][..4]
    }
}
fn with_neighbours<F: Fn(&Neighbours, i32, i32, &mut [f32]) + Sync>(
    pixels: Pixels,
    width: i32,
    height: i32,
    context: &Context,
    each: F,
) {
    let kept = copy_of(pixels, width, height, context);
    let around = Neighbours { source: kept.as_slice(), width, height };
    each_row(pixels, width, height, context, #[inline(always)] |y, row| {
        for (x, d) in (0..width).zip(row.chunks_exact_mut(4)) {
            each(&around, x, y, d);
        }
    });
}
unsafe extern "C" fn edges_process(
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
    let inverted = value(v, 0, 0.0) > 0.5;
    let blend = clamp(divided(v, 1, 0.0, 100.0), 0.0, 1.0);
    let strength = clamp(divided(v, 2, 100.0, 100.0), 0.0, 10.0);
    with_neighbours(Pixels::new(pixels, stride), width, height, &context, #[inline(always)] |a, x, y, d| {
        let (tl, t, tr) = (a.at(x - 1, y - 1), a.at(x, y - 1), a.at(x + 1, y - 1));
        let (l, r) = (a.at(x - 1, y), a.at(x + 1, y));
        let (bl, b, br) = (a.at(x - 1, y + 1), a.at(x, y + 1), a.at(x + 1, y + 1));
        let own = a.at(x, y);
        if own[3] <= 0.0 {
            return;
        }
        for c in 0..3 {
            let gx = (tr[c] + 2.0 * r[c] + br[c]) - (tl[c] + 2.0 * l[c] + bl[c]);
            let gy = (bl[c] + 2.0 * b[c] + br[c]) - (tl[c] + 2.0 * t[c] + tr[c]);
            let edge = min(1.0f32, (gx * gx + gy * gy).sqrt() * 0.25 * strength);
            let shown = if inverted { edge } else { 1.0 - edge };
            d[c] = shown + (own[c] - shown) * blend;
        }
    });
    0
}
const EDGES_SHADER: &str = concat!(
    "vec4 feAt(ivec2 q){return wavyPixel(clamp(q,ivec2(0),ivec2(sourceSize)-1));}",
    "vec4 wavyEffect(vec4 v,vec2 p,vec2 s){",
    "if(v.a<=0.)return v;bool inverted=values[0]>.5;",
    "float blend=clamp(values[1]/100.,0.,1.),strength=clamp(values[2]/100.,0.,10.);ivec2 q=ivec2(p);",
    "vec3 tl=feAt(q+ivec2(-1,-1)).rgb,t=feAt(q+ivec2(0,-1)).rgb,tr=feAt(q+ivec2(1,-1)).rgb,l=feAt(q+ivec2(-1,0)).rgb,",
    "r=feAt(q+ivec2(1,0)).rgb,bl=feAt(q+ivec2(-1,1)).rgb,b=feAt(q+ivec2(0,1)).rgb,br=feAt(q+ivec2(1,1)).rgb;",
    "vec3 gx=(tr+2.*r+br)-(tl+2.*l+bl),gy=(bl+2.*b+br)-(tl+2.*t+tr);",
    "vec3 edge=min(vec3(1.),sqrt(gx*gx+gy*gy)*.25*strength);vec3 shown=inverted?edge:1.-edge;",
    "return vec4(shown+(v.rgb-shown)*blend,v.a);}\0"
);
static EDGES_PARAMETERS: Shared<[Parameter; 3]> = Shared([
    toggle(c"invert", c"Invert", false, None),
    number(c"blend", c"Blend with Original", 0.0, 100.0, 0.0, 1.0, Some(c" %"), None),
    number(c"strength", c"Strength", 0.0, 1000.0, 100.0, 1.0, Some(c" %"), None),
]);
static EDGES_HELP: Shared<[*const c_char; 3]> = Shared([
    c"Glowing lines on black instead of dark lines on white".as_ptr(),
    c"How much of the picture shows through the lines".as_ptr(),
    c"How strongly a change of colour is drawn".as_ptr(),
]);
/// The slope between the pixels a Relief either way.
unsafe extern "C" fn emboss_reads(v: *const f32, n: i32, _scale: f64, _: *const Context) -> f64 {
    clamp(f64::from(value(values(v, n), 1, 2.0)), 0.5, 20.0)
}
unsafe extern "C" fn emboss_process(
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
    let angle = f64::from(value(v, 0, 135.0)) * PI / 180.0;
    let relief = (clamp(f64::from(value(v, 1, 2.0)), 0.5, 20.0) * if context.scale > 0.0 { context.scale } else { 1.0 }) as f32;
    let contrast = clamp(divided(v, 2, 100.0, 100.0), 0.0, 20.0);
    let blend = clamp(divided(v, 3, 0.0, 100.0), 0.0, 1.0);
    let ux = angle.cos() as f32 * relief;
    let uy = -(angle.sin() as f32) * relief;
    with_neighbours(Pixels::new(pixels, stride), width, height, &context, #[inline(always)] |a, x, y, d| {
        let own = a.at(x, y);
        if own[3] <= 0.0 {
            return;
        }
        // Read between pixels: the light can come from any angle. The place
        // is worked out once for the three channels; each is the sum the C++
        // made channel by channel.
        let read = {
            #[inline(always)]
            |fx: f32, fy: f32| {
                let (x0, y0) = (trunc_i32(fx.floor()), trunc_i32(fy.floor()));
                let (tx, ty) = (fx - x0 as f32, fy - y0 as f32);
                let (p00, p10) = (a.at(x0, y0), a.at(x0.wrapping_add(1), y0));
                let (p01, p11) = (a.at(x0, y0.wrapping_add(1)), a.at(x0.wrapping_add(1), y0.wrapping_add(1)));
                let mut out = [0.0f32; 3];
                for c in 0..3 {
                    out[c] = (p00[c] * (1.0 - tx) + p10[c] * tx) * (1.0 - ty) + (p01[c] * (1.0 - tx) + p11[c] * tx) * ty;
                }
                out
            }
        };
        let toward = read(x as f32 + ux, y as f32 + uy);
        let away = read(x as f32 - ux, y as f32 - uy);
        let mut lit = 0.0f32;
        for c in 0..3 {
            let weight = if c == 0 {
                0.2126
            } else if c == 1 {
                0.7152
            } else {
                0.0722
            };
            lit += weight * (toward[c] - away[c]);
        }
        let grey = clamp(0.5 + lit * contrast, 0.0, 1.0);
        for c in 0..3 {
            d[c] = grey + (own[c] - grey) * blend;
        }
    });
    0
}
const EMBOSS_SHADER: &str = concat!(
    "vec4 emAt(int x,int y){return wavyPixel(clamp(ivec2(x,y),ivec2(0),ivec2(sourceSize)-1));}",
    "vec3 emRead(float fx,float fy){int x0=int(floor(fx)),y0=int(floor(fy));float tx=fx-float(x0),ty=fy-float(y0);",
    "return ((emAt(x0,y0)*(1.-tx)+emAt(x0+1,y0)*tx)*(1.-ty)+(emAt(x0,y0+1)*(1.-tx)+emAt(x0+1,y0+1)*tx)*ty).rgb;}",
    "vec4 wavyEffect(vec4 v,vec2 p,vec2 s){",
    "if(v.a<=0.)return v;float angle=mod(values[0],360.)*3.14159265358979/180.;",
    "float relief=clamp(values[1],.5,20.)*(wavyScale>0.?wavyScale:1.);",
    "float contrast=clamp(values[2]/100.,0.,20.),blend=clamp(values[3]/100.,0.,1.);",
    "float ux=cos(angle)*relief,uy=-sin(angle)*relief;float x=floor(p.x),y=floor(p.y);",
    "vec3 d=emRead(x+ux,y+uy)-emRead(x-ux,y-uy);float lit=.2126*d.r+.7152*d.g+.0722*d.b;",
    "float grey=clamp(.5+lit*contrast,0.,1.);return vec4(vec3(grey)+(v.rgb-vec3(grey))*blend,v.a);}\0"
);
static EMBOSS_PARAMETERS: Shared<[Parameter; 4]> = Shared([
    number(c"direction", c"Direction", -3600.0, 3600.0, 135.0, 1.0, Some(c"\u{b0}"), None),
    number(c"relief", c"Relief", 0.5, 20.0, 2.0, 0.1, Some(c" px"), None),
    number(c"contrast", c"Contrast", 0.0, 2000.0, 100.0, 1.0, Some(c" %"), None),
    number(c"blend", c"Blend with Original", 0.0, 100.0, 0.0, 1.0, Some(c" %"), None),
]);
static EMBOSS_HELP: Shared<[*const c_char; 4]> = Shared([
    c"Where the light comes from (0 is from the right, 90 from above)".as_ptr(),
    c"How deep the pressing is, in layer pixels".as_ptr(),
    c"How strongly the raised parts stand out".as_ptr(),
    c"How much of the colour shows through".as_ptr(),
]);

// ---- Color Cycle -----------------------------------------------------------------
// Each pixel's lightness -- or its hue, its saturation, one of its channels --
// picks a place round a loop of colours, a palette that comes back to where it
// began, so the picture's tones run through the colours and round again.
// Cycles lays the loop that many times over the range, Phase turns it, Cycle
// Speed keeps it turning by itself: the colours flow through the picture.
// Steps cuts the loop into flat bands; Keep Lightness lays the picture's own
// light and shade back under the new colours. Pixel by pixel, so it joins a
// run of grades over 8-bit pixels.
const CC_BY: usize = 0;
const CC_PALETTE: usize = 1;
const CC_COLOUR1: usize = 2;
const CC_CYCLES: usize = CC_COLOUR1 + 16;
const CC_PHASE: usize = CC_CYCLES + 1;
const CC_SPEED: usize = CC_PHASE + 1;
const CC_STEPS: usize = CC_SPEED + 1;
const CC_KEEP: usize = CC_STEPS + 1;
const CC_AMOUNT: usize = CC_KEEP + 1;
type CycleStop = [f32; 3];
// The palettes, their colours evenly round the loop.
const CYCLE_PALETTES: [[CycleStop; 7]; 7] = [
    // Rainbow
    [[1.0, 0.0, 0.0], [1.0, 1.0, 0.0], [0.0, 1.0, 0.0], [0.0, 1.0, 1.0], [0.0, 0.0, 1.0], [1.0, 0.0, 1.0], [0.0; 3]],
    // Fire
    [[0.0, 0.0, 0.0], [0.55, 0.0, 0.0], [1.0, 0.35, 0.0], [1.0, 0.75, 0.1], [1.0, 0.97, 0.75], [1.0, 0.7, 0.15], [0.8, 0.15, 0.0]],
    // Ocean
    [[0.0, 0.04, 0.18], [0.0, 0.28, 0.62], [0.0, 0.7, 0.88], [0.75, 1.0, 1.0], [0.0, 0.5, 0.55], [0.0; 3], [0.0; 3]],
    // Neon
    [[1.0, 0.1, 0.6], [0.55, 0.1, 1.0], [0.1, 0.5, 1.0], [0.0, 1.0, 0.9], [0.6, 1.0, 0.1], [0.0; 3], [0.0; 3]],
    // Sunset
    [[0.12, 0.05, 0.3], [0.6, 0.1, 0.45], [1.0, 0.35, 0.3], [1.0, 0.7, 0.3], [1.0, 0.9, 0.6], [0.0; 3], [0.0; 3]],
    // Candy
    [[1.0, 0.6, 0.8], [0.75, 0.65, 1.0], [0.6, 1.0, 0.85], [1.0, 0.98, 0.6], [1.0, 0.75, 0.6], [0.0; 3], [0.0; 3]],
    // Black & White
    [[0.0, 0.0, 0.0], [1.0, 1.0, 1.0], [0.0; 3], [0.0; 3], [0.0; 3], [0.0; 3], [0.0; 3]],
];
const CYCLE_COUNTS: [usize; 8] = [6, 7, 5, 5, 5, 5, 2, 4];
struct CycleState {
    stops: [CycleStop; 7],
    count: usize,
    by: i32,
    steps: i32,
    cycles: f32,
    turn: f32,
    amount: f32,
    keep: bool,
}
impl CycleState {
    #[inline(always)]
    fn apply(&self, p: &mut [f32]) {
        for q in p.chunks_exact_mut(4) {
            if q[3] <= 0.0 {
                continue;
            }
            let r = clamp(q[0], 0.0, 1.0);
            let g = clamp(q[1], 0.0, 1.0);
            let b = clamp(q[2], 0.0, 1.0);
            let light = r * 0.2126 + g * 0.7152 + b * 0.0722;
            let mut at = light;
            if self.by == 1 || self.by == 2 {
                let most = max(r, max(g, b));
                let least = min(r, min(g, b));
                let spread = most - least;
                if self.by == 2 {
                    at = if most > 0.0 { spread / most } else { 0.0 };
                } else {
                    at = 0.0;
                    if spread > 1e-6 {
                        if most == r {
                            at = (g - b) / spread;
                        } else if most == g {
                            at = 2.0 + (b - r) / spread;
                        } else {
                            at = 4.0 + (r - g) / spread;
                        }
                        at /= 6.0;
                        if at < 0.0 {
                            at += 1.0;
                        }
                    }
                }
            } else if self.by >= 3 {
                at = if self.by == 3 {
                    r
                } else if self.by == 4 {
                    g
                } else {
                    b
                };
            }
            let mut f = at * self.cycles + self.turn;
            f -= f.floor();
            if self.steps >= 2 {
                f = (f * self.steps as f32).floor() / self.steps as f32;
            }
            let place = f * self.count as f32;
            let whole = place.floor();
            let t = place - whole;
            let mut i = trunc_i32(whole);
            if i >= self.count as i32 {
                i -= self.count as i32;
            }
            // On purpose: a NaN or wild place would index outside the loop in the C++.
            let i = clamp(i, 0, self.count as i32 - 1) as usize;
            let j = if i + 1 >= self.count { 0 } else { i + 1 };
            let (a, e) = (&self.stops[i], &self.stops[j]);
            let mut c = [a[0] + (e[0] - a[0]) * t, a[1] + (e[1] - a[1]) * t, a[2] + (e[2] - a[2]) * t];
            if self.keep {
                let shift = light - (c[0] * 0.2126 + c[1] * 0.7152 + c[2] * 0.0722);
                for v in c.iter_mut() {
                    *v = clamp(*v + shift, 0.0, 1.0);
                }
            }
            for k in 0..3 {
                q[k] = q[k] + (c[k] - q[k]) * self.amount;
            }
        }
    }
}
fn cycle_whole(v: &[f32], index: usize, fallback: i32) -> i32 {
    lround(value(v, index, fallback as f32))
}
fn cycle_is_inert(v: &[f32]) -> bool {
    clamp(divided(v, CC_AMOUNT, 100.0, 100.0), 0.0, 1.0) <= 0.0
}
unsafe extern "C" fn cycle_inert(v: *const f32, n: i32) -> i32 {
    i32::from(cycle_is_inert(values(v, n)))
}
unsafe extern "C" fn cycle_varies(v: *const f32, n: i32) -> i32 {
    let v = values(v, n);
    i32::from(!cycle_is_inert(v) && value(v, CC_SPEED, 0.0).abs() > 1e-6)
}
fn cycle_from(v: &[f32], seconds: f64) -> CycleState {
    let by = clamp(cycle_whole(v, CC_BY, 0), 0, 5);
    let palette = clamp(cycle_whole(v, CC_PALETTE, 0), 0, 7) as usize;
    let count = CYCLE_COUNTS[palette];
    const MINE: [[f32; 3]; 4] = [[1.0, 0.2, 0.45], [1.0, 0.8, 0.2], [0.2, 0.8, 1.0], [0.5, 0.25, 1.0]];
    let mut stops = [[0.0f32; 3]; 7];
    for i in 0..count {
        if palette < 7 {
            stops[i] = CYCLE_PALETTES[palette][i];
        } else {
            let k = CC_COLOUR1 + i * 4;
            stops[i] = [
                clamp(value(v, k, MINE[i][0]), 0.0, 1.0),
                clamp(value(v, k + 1, MINE[i][1]), 0.0, 1.0),
                clamp(value(v, k + 2, MINE[i][2]), 0.0, 1.0),
            ];
        }
    }
    let turn = (f64::from(value(v, CC_PHASE, 0.0)) + f64::from(value(v, CC_SPEED, 0.0)) * seconds) / 360.0;
    CycleState {
        stops,
        count,
        by,
        steps: clamp(cycle_whole(v, CC_STEPS, 0), 0, 64),
        cycles: clamp(value(v, CC_CYCLES, 1.0), 0.0, 50.0),
        turn: (turn - turn.floor()) as f32,
        amount: clamp(divided(v, CC_AMOUNT, 100.0, 100.0), 0.0, 1.0),
        keep: value(v, CC_KEEP, 0.0) > 0.5,
    }
}
unsafe extern "C" fn cycle_prepare(v: *const f32, n: i32, context: *const Context) -> *mut c_void {
    let seconds = Context::read(context).map_or(0.0, |c| c.seconds);
    Box::into_raw(Box::new(cycle_from(values(v, n), seconds))) as *mut c_void
}
unsafe extern "C" fn cycle_span(p: *mut f32, count: i32, state: *const c_void) {
    if p.is_null() || count <= 0 || state.is_null() {
        return;
    }
    (*(state as *const CycleState)).apply(std::slice::from_raw_parts_mut(p, count as usize * 4));
}
unsafe extern "C" fn cycle_release(state: *mut c_void) {
    if !state.is_null() {
        drop(Box::from_raw(state as *mut CycleState));
    }
}
unsafe extern "C" fn cycle_process(px: *mut c_void, width: i32, height: i32, stride: i32, v: *const f32, n: i32, context: *const Context) -> i32 {
    let Some((values, context)) = begin(v, n, context) else { return 1 };
    if cycle_inert(v, n) != 0 {
        return 0;
    }
    let state = cycle_from(values, context.seconds);
    each_row(Pixels::new(px, stride), width, height, &context, #[inline(always)] |_, row| state.apply(row));
    0
}
static CYCLE_PARAMETERS: Shared<[Parameter; 14]> = Shared([
    choice(c"by", c"Cycle By", c"Lightness\nHue\nSaturation\nRed\nGreen\nBlue", 6, 0),
    choice(c"palette", c"Palette", c"Rainbow\nFire\nOcean\nNeon\nSunset\nCandy\nBlack & White\nYour Colours", 8, 0),
    group(c"Your Colours", true),
    color(c"color1", c"Colour 1", 1.0, 0.2, 0.45, 1.0),
    color(c"color2", c"Colour 2", 1.0, 0.8, 0.2, 1.0),
    color(c"color3", c"Colour 3", 0.2, 0.8, 1.0, 1.0),
    color(c"color4", c"Colour 4", 0.5, 0.25, 1.0, 1.0),
    group_end(),
    number(c"cycles", c"Cycles", 0.0, 50.0, 1.0, 0.1, None, None),
    angle(c"phase", c"Phase", 0.0, None),
    number(c"speed", c"Cycle Speed", -3600.0, 3600.0, 0.0, 1.0, Some(c"°/s"), None),
    number(c"steps", c"Steps (0 = smooth)", 0.0, 64.0, 0.0, 1.0, None, None),
    toggle(c"keep", c"Keep Lightness", false, None),
    number(c"amount", c"Amount", 0.0, 100.0, 100.0, 1.0, Some(c" %"), None),
]);

const CYCLE_SHADER: &str = concat!(
    "int ccWhole(float v){return int(v<0.?-floor(-v+.5):floor(v+.5));}",
    "vec3 ccStop(int pal,int i){",
    "if(pal==0){if(i==0)return vec3(1.,0.,0.);if(i==1)return vec3(1.,1.,0.);if(i==2)return vec3(0.,1.,0.);",
    "if(i==3)return vec3(0.,1.,1.);if(i==4)return vec3(0.,0.,1.);return vec3(1.,0.,1.);}",
    "if(pal==1){if(i==0)return vec3(0.,0.,0.);if(i==1)return vec3(.55,0.,0.);if(i==2)return vec3(1.,.35,0.);",
    "if(i==3)return vec3(1.,.75,.1);if(i==4)return vec3(1.,.97,.75);if(i==5)return vec3(1.,.7,.15);return vec3(.8,.15,0.);}",
    "if(pal==2){if(i==0)return vec3(0.,.04,.18);if(i==1)return vec3(0.,.28,.62);if(i==2)return vec3(0.,.7,.88);",
    "if(i==3)return vec3(.75,1.,1.);return vec3(0.,.5,.55);}",
    "if(pal==3){if(i==0)return vec3(1.,.1,.6);if(i==1)return vec3(.55,.1,1.);if(i==2)return vec3(.1,.5,1.);",
    "if(i==3)return vec3(0.,1.,.9);return vec3(.6,1.,.1);}",
    "if(pal==4){if(i==0)return vec3(.12,.05,.3);if(i==1)return vec3(.6,.1,.45);if(i==2)return vec3(1.,.35,.3);",
    "if(i==3)return vec3(1.,.7,.3);return vec3(1.,.9,.6);}",
    "if(pal==5){if(i==0)return vec3(1.,.6,.8);if(i==1)return vec3(.75,.65,1.);if(i==2)return vec3(.6,1.,.85);",
    "if(i==3)return vec3(1.,.98,.6);return vec3(1.,.75,.6);}",
    "if(pal==6)return i==0?vec3(0.):vec3(1.);",
    "int k=2+i*4;return clamp(vec3(values[k],values[k+1],values[k+2]),0.,1.);}",
    "vec4 wavyEffect(vec4 v,vec2 p,vec2 s){float amount=clamp(values[23]/100.,0.,1.);if(amount<=0.||v.a<=0.)return v;",
    "int by=clamp(ccWhole(values[0]),0,5),pal=clamp(ccWhole(values[1]),0,7);",
    "int count=pal==0?6:pal==1?7:pal==6?2:pal==7?4:5;",
    "float r=clamp(v.r,0.,1.),g=clamp(v.g,0.,1.),b=clamp(v.b,0.,1.);float light=r*.2126+g*.7152+b*.0722;float at=light;",
    "if(by==1||by==2){float most=max(r,max(g,b)),least=min(r,min(g,b)),spread=most-least;",
    "if(by==2)at=most>0.?spread/most:0.;",
    "else{at=0.;if(spread>1e-6){if(most==r)at=(g-b)/spread;else if(most==g)at=2.+(b-r)/spread;else at=4.+(r-g)/spread;",
    "at/=6.;if(at<0.)at+=1.;}}}",
    "else if(by>=3)at=by==3?r:by==4?g:b;",
    "float turn=(values[19]+values[20]*wavySeconds)/360.;turn-=floor(turn);",
    "float f=at*clamp(values[18],0.,50.)+turn;f-=floor(f);int steps=clamp(ccWhole(values[21]),0,64);",
    "if(steps>=2)f=floor(f*float(steps))/float(steps);",
    "float place=f*float(count),whole=floor(place),t=place-whole;int i=int(whole);if(i>=count)i-=count;",
    "int j=i+1>=count?0:i+1;vec3 a=ccStop(pal,i),e=ccStop(pal,j);vec3 c=a+(e-a)*t;",
    "if(values[22]>.5){float shift=light-(c.r*.2126+c.g*.7152+c.b*.0722);c=clamp(c+shift,0.,1.);}",
    "return vec4(v.rgb+(c-v.rgb)*amount,v.a);}",
    "\0"
);

static CYCLE_HELP: Shared<[*const c_char; 14]> = Shared([
    c"What picks each pixel's place round the loop: its lightness, its hue, its saturation, or one channel".as_ptr(),
    c"The loop of colours the picture's tones run through".as_ptr(),
    c"Your own four colours, for the Your Colours palette".as_ptr(),
    c"The first of your colours".as_ptr(),
    c"The second of your colours".as_ptr(),
    c"The third of your colours".as_ptr(),
    c"The fourth of your colours".as_ptr(),
    std::ptr::null(),
    c"How many times the loop goes round from the darkest tone to the brightest".as_ptr(),
    c"Turns the loop: the colours shift along the tones, and a whole turn comes back".as_ptr(),
    c"Keeps the loop turning by itself, in degrees a second, so the colours flow through the picture".as_ptr(),
    c"Cuts the loop into this many flat bands; 0 keeps it smooth".as_ptr(),
    c"Keeps the picture's own light and shade under the new colours".as_ptr(),
    c"How much of the new colours replaces the picture".as_ptr(),
]);


// ---- Retro Dither ------------------------------------------------------------------
// The picture in the few colours of an old screen or printer, the tones between
// them made of dots in a fixed pattern: each pixel is held against the
// pattern's threshold where it lies, so the dots stay put on the layer and it
// works pixel by pixel, on the card too. The pattern's cells are laid out from
// the layer's centre the way Pixelate lays its blocks, so with Pixelate before
// it at the same size every block takes one dot.
const RD_PALETTE: usize = 0;
const RD_LEVELS: usize = 1;
const RD_DARK: usize = 2;
const RD_LIGHT: usize = RD_DARK + 4;
const RD_BRIGHTNESS: usize = RD_LIGHT + 4;
const RD_CONTRAST: usize = RD_BRIGHTNESS + 1;
const RD_PATTERN: usize = RD_CONTRAST + 1;
const RD_SIZE: usize = RD_PATTERN + 1;
const RD_SPREAD: usize = RD_SIZE + 1;
const RD_BOIL: usize = RD_SPREAD + 1;
const RD_EDGES: usize = RD_BOIL + 1;
const RD_AMOUNT: usize = RD_EDGES + 1;
// The controls, counted as Effect Setting lists them (a group and its end count).
const RDP_LEVELS: i32 = 2;
const RDP_DARK: i32 = 3;
const RDP_LIGHT: i32 = 4;
const RDP_PATTERN: i32 = 9;
const RDP_SIZE: i32 = 10;
const RDP_BOIL: i32 = 12;
// A 32x32 tile of blue noise, made once by Ulichney's void-and-cluster method
// (a Gaussian of 1.5 cells, on the torus): its 1024 ranks kept to 256 steps,
// four to a word, the first cell in the low byte. Written once, here for the
// processor and spelt out in the shader for the card.
const RETRO_NOISE: [u32; 256] = [
    0x4ec06df1, 0x21ba39eb, 0xf1823590, 0x36c5185c, 0xc09e5902, 0x096f2865, 0x41b1f29f, 0x178eeb9b,
    0x24da009d, 0xd55c078f, 0x25cc63f7, 0x85a0dfba, 0x7c2de4ce, 0x3ccba8e0, 0xdf0e5f8d, 0x59d30866,
    0xb060872f, 0x75a0f47a, 0x719d4f14, 0x52760c46, 0x4292ad20, 0xe77f531a, 0x337ccd20, 0xb63d83ae,
    0xe343c6e9, 0x2d40c116, 0xfb01afc5, 0x3ee7b490, 0xd10e67f6, 0xb50299f8, 0x50f8a44b, 0x77fe22c2,
    0x33a51b50, 0x94db526b, 0xd23784e9, 0xc71b5b28, 0x724db98e, 0xf06436bc, 0x95172e70, 0x0da35ed5,
    0xf77acf94, 0x640cb191, 0x67bc4c1f, 0x6ea682ea, 0xa7de3406, 0x13d88825, 0x72db8bc7, 0x69e14303,
    0x105925f2, 0xff802ac4, 0x18a277cb, 0xf132c247, 0x10855dd4, 0x42a055e6, 0xee3b5aab, 0xbe308fb1,
    0xd58cae46, 0x995be647, 0x91f10731, 0x975509dd, 0x45fca31e, 0x761ac26d, 0x65c00afd, 0x1380d01e,
    0x6b38ea73, 0x41b9039d, 0x3a58d8ad, 0xcc86ad74, 0x2bbd793d, 0xd430ee97, 0xa1832793, 0xa65bf74c,
    0x1db709d9, 0x17db7bf9, 0x1ab76c88, 0x6a29fdd1, 0xd15704eb, 0xb460810d, 0x35ecc952, 0x2cc10776,
    0xca856299, 0xc9673054, 0x9a2bf54a, 0xb614455e, 0xf589a94b, 0x00df48b0, 0xd9116c3c, 0x498de5b2,
    0x3ef023c6, 0x23eb92ac, 0x84e40ba1, 0x90e6a2c6, 0x3b6726d6, 0x85a26f1d, 0x488caaf9, 0xfe176429,
    0x06a55978, 0x5cb315e3, 0x3b51be7f, 0x7b316c04, 0x9bc1ec0f, 0xbf28e8ce, 0x9e5dd416, 0x39a97ec7,
    0x4c82e10f, 0xfb408670, 0xaf75d62e, 0xbb53cef9, 0x137e3762, 0x57418b5c, 0xe8203779, 0xba55dc04,
    0xb5cf3395, 0x00c3d829, 0x8b12649e, 0xf31d9827, 0xff4fd1a4, 0xcbf205b7, 0x72b8ef9c, 0xee22923e,
    0xf81c63c8, 0x8f6a5498, 0xc4ef46e2, 0x437fd64e, 0x95248a01, 0x22a87034, 0x51890866, 0x446cb3fa,
    0x4778ac05, 0x391fe90a, 0x31a61cba, 0xdcb30b6a, 0x63b2e871, 0x924dddc5, 0xa7d746e2, 0x8ad8112a,
    0x88e438f5, 0xd27daac0, 0xdd815572, 0x3458f790, 0xed47169c, 0xb4108219, 0xc9197a2f, 0x58bf7d61,
    0x23cc6b97, 0x9ffd325f, 0x14bef408, 0xbf22a540, 0x2f7ecc66, 0x5ef33fa1, 0x3c9ffdc3, 0x1f35ef94,
    0x9b1351bc, 0x62154adb, 0x5d2a933f, 0x86e470c8, 0xbb5af608, 0x8ecf75d9, 0xe76d540c, 0xe0ab4d01,
    0xb6f62e83, 0xe3c28d6e, 0xe976d0aa, 0xd3490f9e, 0x8f20a93a, 0xab264e03, 0xb527873a, 0x0a6e8cd3,
    0x3c78a6d7, 0x7e2bef02, 0x87054f1c, 0x77b0fe34, 0x6add5198, 0xed629ffa, 0x16a4dfc8, 0x3ffb2a63,
    0x5be00f53, 0xb9579dce, 0xd4b2f969, 0x2c1b6954, 0x42b30df0, 0x7b19bc2c, 0xf3744f05, 0xc89ab844,
    0x21b29368, 0xde0c4584, 0x21449a36, 0xbbda96c3, 0x73cb8a61, 0x3fd686e7, 0x9432bf9b, 0x237712cd,
    0x6dff33e5, 0x8aaaf4bd, 0xe58115ca, 0x80440073, 0x9c1f3ae5, 0x68ac500a, 0xe35f1cfc, 0xa5ee5783,
    0xd2154d81, 0x28601937, 0xa05af271, 0x56a8f62e, 0x5dfcae12, 0x25ec36d0, 0x0db17aca, 0x033dab2c,
    0x5a91acc6, 0xbbe679a3, 0xbe0ba84a, 0x278ecd41, 0xbd4978c7, 0x56119580, 0x50da3e8b, 0xd965c1f8,
    0x07ed6f29, 0x029a42dc, 0x89de39d7, 0x5fed1869, 0x042f96e1, 0xdea36ef3, 0x6fa101b6, 0x48991b8c,
    0x8735b810, 0x8dfa24c4, 0xfe1d7b5e, 0x3b7cb052, 0xdaa7680e, 0x31c54524, 0xd026f565, 0xf479e138,
    0x4961d293, 0x305673af, 0x2d97b8cd, 0xd39c06c3, 0x7d53eab9, 0x1aea61b5, 0xb74b967c, 0x58b40660,
    0x0efc7d1e, 0xeca218e0, 0xd54c6b12, 0x4b26e875, 0xcf381e89, 0x40881496, 0x8411e2bd, 0xdc32a4fb,
    0x982da943, 0x487fca68, 0xa709e2ad, 0xfa66913d, 0x0bf074af, 0xd7aeff4a, 0xc9712b56, 0xc4744e21,
];
// The fixed palettes: an old handheld screen's four greens, darkest first; an
// early computer's black, cyan, magenta and white; and its sixteen colours.
const RETRO_GREENS: [[f32; 3]; 4] = [[0.07, 0.20, 0.10], [0.20, 0.38, 0.18], [0.55, 0.67, 0.12], [0.80, 0.86, 0.45]];
const RETRO_FOUR: [[f32; 3]; 4] = [[0.0, 0.0, 0.0], [0.33333334, 1.0, 1.0], [1.0, 0.33333334, 1.0], [1.0, 1.0, 1.0]];
const RETRO_SIXTEEN: [[f32; 3]; 16] = [
    [0.0, 0.0, 0.0],
    [0.0, 0.0, 0.6666667],
    [0.0, 0.6666667, 0.0],
    [0.0, 0.6666667, 0.6666667],
    [0.6666667, 0.0, 0.0],
    [0.6666667, 0.0, 0.6666667],
    [0.6666667, 0.33333334, 0.0],
    [0.6666667, 0.6666667, 0.6666667],
    [0.33333334, 0.33333334, 0.33333334],
    [0.33333334, 0.33333334, 1.0],
    [0.33333334, 1.0, 0.33333334],
    [0.33333334, 1.0, 1.0],
    [1.0, 0.33333334, 0.33333334],
    [1.0, 0.33333334, 1.0],
    [1.0, 1.0, 0.33333334],
    [1.0, 1.0, 1.0],
];
// Diagonal Lines' thresholds across their eight steps: each line grows out
// from its middle as the tone darkens, like an engraving's.
const RETRO_LINES: [u32; 8] = [0, 2, 4, 6, 7, 5, 3, 1];
/// The threshold, in (0, 1), of the pattern's cell (x, y). Whole-number
/// arithmetic throughout, so the card finds the very same one.
#[inline(always)]
fn retro_threshold(pattern: i32, x: u32, y: u32, seed: u32) -> f32 {
    if pattern <= 2 {
        // Bayer's square of 2, 4 or 8: each bit of the cell's place adds a
        // quarter's worth, the lowest bits the most.
        let bits = pattern + 1;
        let mut r = 0u32;
        for b in 0..bits {
            let xb = (x >> b) & 1;
            let yb = (y >> b) & 1;
            r = r.wrapping_mul(4).wrapping_add((xb ^ yb) * 2 + yb);
        }
        return (r as f32 + 0.5) / (1u32 << (2 * bits)) as f32;
    }
    if pattern == 3 {
        let at = (y & 31) * 32 + (x & 31);
        return (((RETRO_NOISE[(at >> 2) as usize] >> ((at & 3) * 8)) & 255) as f32 + 0.5) / 256.0;
    }
    if pattern == 4 {
        return (RETRO_LINES[((x.wrapping_add(y)) & 7) as usize] as f32 + 0.5) / 8.0;
    }
    let mut h = x.wrapping_mul(374761393) ^ y.wrapping_mul(668265263) ^ seed;
    h = (h ^ (h >> 13)).wrapping_mul(1274126177);
    h = (h ^ (h >> 16)).wrapping_mul(2246822519);
    h ^= h >> 13;
    ((h >> 9) as f32 + 0.5) / 8388608.0
}
struct RetroSetup {
    palette: i32,
    levels: i32,
    pattern: i32,
    dark: [f32; 3],
    light: [f32; 3],
    gain: f32,
    lift: f32,
    spread: f32,
    amount: f32,
    edges: bool,
    shift_x: i32,
    shift_y: i32,
    seed: u32,
}
fn retro_setup(v: &[f32], context: &Context) -> RetroSetup {
    let palette = clamp(trunc_i32((value(v, RD_PALETTE, 0.0) + 0.5).floor()), 0, 7);
    let levels = clamp(trunc_i32((value(v, RD_LEVELS, 4.0) + 0.5).floor()), 2, 64);
    let pattern = clamp(trunc_i32((value(v, RD_PATTERN, 1.0) + 0.5).floor()), 0, 5);
    let dark_default = [0.12f32, 0.07, 0.25];
    let light_default = [0.98f32, 0.86, 0.70];
    let (mut dark, mut light) = ([0.0f32; 3], [0.0f32; 3]);
    for k in 0..3 {
        dark[k] = clamp(value(v, RD_DARK + k, dark_default[k]), 0.0, 1.0);
        light[k] = clamp(value(v, RD_LIGHT + k, light_default[k]), 0.0, 1.0);
    }
    // Contrast quarters the tones' spread at -100 % and quadruples it at +100 %.
    let contrast = clamp(divided(v, RD_CONTRAST, 0.0, 100.0), -1.0, 1.0);
    let gain = if contrast < 0.0 { 1.0 + contrast } else { 1.0 + 3.0 * contrast };
    // Boil: each step of time moves the whole pattern to another place, and
    // gives the random dots another seed.
    let mut h = 0u32;
    let rate = clamp(f64::from(value(v, RD_BOIL, 0.0)), 0.0, 60.0);
    if rate > 0.0 {
        h = (trunc_f64_i32((context.seconds * rate + 1e-9).floor()) as u32).wrapping_mul(2654435761);
        h = (h ^ (h >> 15)).wrapping_mul(2246822519);
        h ^= h >> 13;
    }
    RetroSetup {
        palette,
        levels,
        pattern,
        dark,
        light,
        gain,
        lift: clamp(divided(v, RD_BRIGHTNESS, 0.0, 100.0), -1.0, 1.0) * 0.5,
        spread: clamp(divided(v, RD_SPREAD, 100.0, 100.0), 0.0, 1.0),
        amount: clamp(divided(v, RD_AMOUNT, 100.0, 100.0), 0.0, 1.0),
        edges: value(v, RD_EDGES, 0.0) > 0.5,
        shift_x: (h & 255) as i32,
        shift_y: ((h >> 8) & 255) as i32,
        seed: h ^ 0x9E3779B9,
    }
}
/// The palette colour nearest w: the first, unless a later one is nearer by
/// more than a hair. The card may sum the squares fused, a rounding apart, so
/// where two colours lie as near as each other it still picks the same one.
#[inline(always)]
fn retro_nearest(table: &[[f32; 3]], w: &[f32; 3]) -> usize {
    let mut distance = [0.0f32; 16];
    for (k, t) in table.iter().enumerate().take(16) {
        let d0 = w[0] - t[0];
        let d1 = w[1] - t[1];
        let d2 = w[2] - t[2];
        distance[k] = d0 * d0 + d1 * d1 + d2 * d2;
    }
    let mut best = 0usize;
    let mut best_d = 1e9f32;
    for k in 0..table.len().min(16) {
        if distance[k] < best_d - 1e-5 {
            best_d = distance[k];
            best = k;
        }
    }
    best
}
/// floor() of what cannot be negative, by the processor's own truncation.
fn floor_of(x: f32) -> f32 {
    trunc_i32(x) as f32
}
/// One pixel, straight colour, held against threshold t: the order of every
/// sum the shader's.
#[inline(always)]
fn retro_pixel(s: &RetroSetup, q: &mut [f32], t: f32) {
    let mut c = [0.0f32; 3];
    for k in 0..3 {
        c[k] = clamp((q[k] - 0.5) * s.gain + 0.5 + s.lift, 0.0, 1.0);
    }
    let jitter = (t - 0.5) * s.spread;
    let bias = 0.5 + jitter;
    let mut o = [0.0f32; 3];
    if s.palette == 2 || s.palette == 6 {
        // Each channel on its own: Levels steps, or two for the eight colours.
        let top = if s.palette == 6 { 1.0 } else { (s.levels - 1) as f32 };
        for k in 0..3 {
            o[k] = clamp(floor_of(c[k] * top + bias), 0.0, top) / top;
        }
    } else if s.palette <= 4 {
        // A ramp from dark to light, stepped along by the pixel's lightness.
        let l = clamp(0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2], 0.0, 1.0);
        let count = if s.palette == 0 {
            2
        } else if s.palette == 4 {
            4
        } else {
            s.levels
        };
        let top = (count - 1) as f32;
        let i = clamp(floor_of(l * top + bias), 0.0, top);
        if s.palette == 4 {
            // On purpose: a NaN step would index outside the four greens in the C++.
            let at = (trunc_i32(i).max(0) as usize).min(3);
            o = RETRO_GREENS[at];
        } else if s.palette == 3 {
            let f = i / top;
            for k in 0..3 {
                o[k] = s.dark[k] + (s.light[k] - s.dark[k]) * f;
            }
        } else {
            o = [i / top; 3];
        }
    } else {
        // A computer's colours: the nearest one, and the one nearest the pixel's
        // colour pushed on past it, away from the first; the dots mix the two in
        // the share that best makes up the pixel's colour on the line between
        // them, so a hue the palette lacks is still hinted at.
        let four = s.palette == 5;
        let table: &[[f32; 3]] = if four { &RETRO_FOUR } else { &RETRO_SIXTEEN };
        let a = table[retro_nearest(table, &c)];
        let mut e = [0.0f32; 3];
        let mut pushed = [0.0f32; 3];
        for k in 0..3 {
            e[k] = c[k] - a[k];
            pushed[k] = a[k] + 2.0 * e[k];
        }
        let b = table[retro_nearest(table, &pushed)];
        let d0 = b[0] - a[0];
        let d1 = b[1] - a[1];
        let d2 = b[2] - a[2];
        let dd = d0 * d0 + d1 * d1 + d2 * d2;
        let r = if dd > 0.0 { clamp((e[0] * d0 + e[1] * d1 + e[2] * d2) / dd, 0.0, 1.0) } else { 0.0 };
        // With the same hair of give: where the share sits right on the dot's
        // threshold, the card's nearly exact division falls the same way.
        o = if floor_of(r + bias + 1e-5) >= 1.0 { b } else { a };
    }
    if s.edges {
        q[3] = q[3] * (1.0 - s.amount) + clamp(floor_of(q[3] + bias), 0.0, 1.0) * s.amount;
    }
    for k in 0..3 {
        q[k] = q[k] * (1.0 - s.amount) + o[k] * s.amount;
    }
}
unsafe extern "C" fn retro_inert(v: *const f32, n: i32) -> i32 {
    i32::from(clamp(divided(values(v, n), RD_AMOUNT, 100.0, 100.0), 0.0, 1.0) <= 0.0)
}
unsafe extern "C" fn retro_varies(v: *const f32, n: i32) -> i32 {
    i32::from(value(values(v, n), RD_BOIL, 0.0) > 0.0)
}
unsafe extern "C" fn retro_process(px: *mut c_void, width: i32, height: i32, stride: i32, v: *const f32, n: i32, context: *const Context) -> i32 {
    let Some((v, context)) = begin(v, n, context) else { return 1 };
    let s = retro_setup(v, &context);
    if s.amount <= 0.0 || width <= 0 || height <= 0 {
        return 0;
    }
    let place = raster_place(&context, width, height);
    let (mut bx, mut by, mut bw, mut bh) = (context.box_x, context.box_y, context.box_width, context.box_height);
    if !(bw > 0.0 && bh > 0.0) {
        bx = 0.0;
        by = 0.0;
        bw = f64::from(place.width);
        bh = f64::from(place.height);
    }
    let centre_x = bx + bw / 2.0;
    let centre_y = by + bh / 2.0;
    let size = max(1.0f64, clamp(f64::from(value(v, RD_SIZE, 2.0)), 1.0, 1000.0) * context.scale);
    // The cell each column and row falls in, with a hair of give, so that a
    // cell's edge through a pixel's middle falls the same way on the card,
    // whose division is only nearly exact.
    let cell_of = |at: f64, centre: f64| trunc_f64_i32(((at - centre) / size + 0.5 + 1e-4).floor());
    let columns: Vec<u32> = (0..width).map(|x| cell_of(f64::from(place.x + x) + 0.5, centre_x).wrapping_add(s.shift_x) as u32).collect();
    // The patterns but Random repeat: a row's thresholds across one repeat, looked up.
    let period: u32 = if s.pattern <= 2 {
        2 << s.pattern
    } else if s.pattern == 3 {
        32
    } else if s.pattern == 4 {
        8
    } else {
        0
    };
    let (columns, s) = (&columns, &s);
    each_row(Pixels::new(px, stride), width, height, &context, #[inline(always)] |y, p| {
        let mut across = [0.0f32; 32];
        let cy = cell_of(f64::from(place.y + y) + 0.5, centre_y).wrapping_add(s.shift_y) as u32;
        for k in 0..period {
            across[k as usize] = retro_threshold(s.pattern, k, cy, s.seed);
        }
        for (x, q) in p.chunks_exact_mut(4).enumerate() {
            if q[3] <= 0.0 {
                continue;
            }
            let cx = columns[x];
            let t = if period != 0 { across[(cx & (period - 1)) as usize] } else { retro_threshold(s.pattern, cx, cy, s.seed) };
            retro_pixel(s, q, t);
        }
    });
    0
}
unsafe extern "C" fn retro_controls(v: *const f32, n: i32, parameter: i32) -> u32 {
    let v = values(v, n);
    let palette = clamp(trunc_i32((value(v, RD_PALETTE, 0.0) + 0.5).floor()), 0, 7);
    match parameter {
        RDP_LEVELS => {
            if (1..=3).contains(&palette) {
                0
            } else {
                WFX_CONTROL_HIDDEN
            }
        }
        RDP_DARK | RDP_LIGHT => {
            if palette == 3 {
                0
            } else {
                WFX_CONTROL_HIDDEN
            }
        }
        RDP_PATTERN | RDP_SIZE | RDP_BOIL => {
            if value(v, RD_SPREAD, 100.0) <= 0.0 {
                WFX_CONTROL_DIMMED
            } else {
                0
            }
        }
        _ => 0,
    }
}
static RETRO_PARAMETERS: Shared<[Parameter; 16]> = Shared([
    group(c"Colours", false),
    choice(c"palette", c"Palette", c"Black & White\nGrey Levels\nLevels per Channel\nRamp of Two Colours\nFour Greens\nBlack, Cyan, Magenta, White\nEight Colours\nSixteen Colours", 8, 0),
    number(c"levels", c"Levels", 2.0, 64.0, 4.0, 1.0, None, None),
    color(c"dark", c"Dark", 0.12, 0.07, 0.25, 1.0),
    color(c"light", c"Light", 0.98, 0.86, 0.70, 1.0),
    number(c"brightness", c"Brightness", -100.0, 100.0, 0.0, 1.0, Some(c" %"), None),
    number(c"contrast", c"Contrast", -100.0, 100.0, 0.0, 1.0, Some(c" %"), None),
    group_end(),
    group(c"Dots", false),
    choice(c"pattern", c"Pattern", c"Bayer 2×2\nBayer 4×4\nBayer 8×8\nBlue Noise\nDiagonal Lines\nRandom", 6, 1),
    number(c"size", c"Pixel Size", 1.0, 1000.0, 2.0, 1.0, Some(c" px"), None),
    number(c"spread", c"Spread", 0.0, 100.0, 100.0, 1.0, Some(c" %"), None),
    number(c"boil", c"Boil", 0.0, 60.0, 0.0, 1.0, Some(c" /s"), None),
    group_end(),
    toggle(c"edges", c"Pixel Edges", false, None),
    number(c"amount", c"Amount", 0.0, 100.0, 100.0, 1.0, Some(c" %"), None),
]);

static RETRO_HELP: Shared<[*const c_char; 16]> = Shared([
    std::ptr::null(),
    c"The colours the picture is held to: black and white, steps of grey, steps of each channel, a ramp between two colours of your own, an old handheld screen's four greens, an early computer's four colours, eight, or sixteen".as_ptr(),
    c"How many steps: of grey, of each channel, or along the ramp".as_ptr(),
    c"The ramp's darkest colour".as_ptr(),
    c"The ramp's lightest colour".as_ptr(),
    c"Lightens or darkens the picture before it is held to the palette".as_ptr(),
    c"Pulls the tones apart or together before the palette: more contrast, fewer dots in the middle tones".as_ptr(),
    std::ptr::null(),
    std::ptr::null(),
    c"How the dots are laid: Bayer's squares of 2, 4 or 8, blue noise with no pattern to see, diagonal lines, or dots at random".as_ptr(),
    c"How big one dot is, in layer pixels, counted from the layer's centre: with Pixelate before this at the same size, each block takes one dot".as_ptr(),
    c"How far the dots reach between colours: none gives flat bands, all gives smooth steps".as_ptr(),
    c"How many times a second the dots jump to new places, the way hand-drawn shading boils; 0 keeps them still".as_ptr(),
    std::ptr::null(),
    c"Cuts the layer's soft edges into dots too, for hard pixel edges".as_ptr(),
    c"How much of the dithered picture replaces the picture".as_ptr(),
]);

// The same on the card, line for line: the noise tile and palettes as
// constants, the hashes in whole numbers, the cells with the same hair of give.
const RETRO_SHADER: &str = concat!(
    "const uint rdNoise[256]=uint[256](",
    "0x4ec06df1u, 0x21ba39ebu, 0xf1823590u, 0x36c5185cu, 0xc09e5902u, 0x096f2865u, 0x41b1f29fu, 0x178eeb9bu, 0x24da009du, 0xd55c078fu, 0x25cc63f7u, 0x85a0dfbau, 0x7c2de4ceu, 0x3ccba8e0u, 0xdf0e5f8du, 0x59d30866u, 0xb060872fu, 0x75a0f47au, 0x719d4f14u, 0x52760c46u, 0x4292ad20u, 0xe77f531au, 0x337ccd20u, 0xb63d83aeu, 0xe343c6e9u, 0x2d40c116u, 0xfb01afc5u, 0x3ee7b490u, 0xd10e67f6u, 0xb50299f8u, 0x50f8a44bu, 0x77fe22c2u, 0x33a51b50u, 0x94db526bu, 0xd23784e9u, 0xc71b5b28u, 0x724db98eu, 0xf06436bcu, 0x95172e70u, 0x0da35ed5u, 0xf77acf94u, 0x640cb191u, 0x67bc4c1fu, 0x6ea682eau, 0xa7de3406u, 0x13d88825u, 0x72db8bc7u, 0x69e14303u, 0x105925f2u, 0xff802ac4u, 0x18a277cbu, 0xf132c247u, 0x10855dd4u, 0x42a055e6u, 0xee3b5aabu, 0xbe308fb1u, 0xd58cae46u, 0x995be647u, 0x91f10731u, 0x975509ddu, 0x45fca31eu, 0x761ac26du, 0x65c00afdu, 0x1380d01eu, 0x6b38ea73u, 0x41b9039du, 0x3a58d8adu, 0xcc86ad74u, 0x2bbd793du, 0xd430ee97u, 0xa1832793u, 0xa65bf74cu, 0x1db709d9u, 0x17db7bf9u, 0x1ab76c88u, 0x6a29fdd1u, 0xd15704ebu, 0xb460810du, 0x35ecc952u, 0x2cc10776u, 0xca856299u, 0xc9673054u, 0x9a2bf54au, 0xb614455eu, 0xf589a94bu, 0x00df48b0u, 0xd9116c3cu, 0x498de5b2u, 0x3ef023c6u, 0x23eb92acu, 0x84e40ba1u, 0x90e6a2c6u, 0x3b6726d6u, 0x85a26f1du, 0x488caaf9u, 0xfe176429u, 0x06a55978u, 0x5cb315e3u, 0x3b51be7fu, 0x7b316c04u, 0x9bc1ec0fu, 0xbf28e8ceu, 0x9e5dd416u, 0x39a97ec7u, 0x4c82e10fu, 0xfb408670u, 0xaf75d62eu, 0xbb53cef9u, 0x137e3762u, 0x57418b5cu, 0xe8203779u, 0xba55dc04u, 0xb5cf3395u, 0x00c3d829u, 0x8b12649eu, 0xf31d9827u, 0xff4fd1a4u, 0xcbf205b7u, 0x72b8ef9cu, 0xee22923eu, 0xf81c63c8u, 0x8f6a5498u, 0xc4ef46e2u, 0x437fd64eu, 0x95248a01u, 0x22a87034u, 0x51890866u, 0x446cb3fau, 0x4778ac05u, 0x391fe90au, 0x31a61cbau, 0xdcb30b6au, 0x63b2e871u, 0x924dddc5u, 0xa7d746e2u, 0x8ad8112au, 0x88e438f5u, 0xd27daac0u, 0xdd815572u, 0x3458f790u, 0xed47169cu, 0xb4108219u, 0xc9197a2fu, 0x58bf7d61u, 0x23cc6b97u, 0x9ffd325fu, 0x14bef408u, 0xbf22a540u, 0x2f7ecc66u, 0x5ef33fa1u, 0x3c9ffdc3u, 0x1f35ef94u, 0x9b1351bcu, 0x62154adbu, 0x5d2a933fu, 0x86e470c8u, 0xbb5af608u, 0x8ecf75d9u, 0xe76d540cu, 0xe0ab4d01u, 0xb6f62e83u, 0xe3c28d6eu, 0xe976d0aau, 0xd3490f9eu, 0x8f20a93au, 0xab264e03u, 0xb527873au, 0x0a6e8cd3u, 0x3c78a6d7u, 0x7e2bef02u, 0x87054f1cu, 0x77b0fe34u, 0x6add5198u, 0xed629ffau, 0x16a4dfc8u, 0x3ffb2a63u, 0x5be00f53u, 0xb9579dceu, 0xd4b2f969u, 0x2c1b6954u, 0x42b30df0u, 0x7b19bc2cu, 0xf3744f05u, 0xc89ab844u, 0x21b29368u, 0xde0c4584u, 0x21449a36u, 0xbbda96c3u, 0x73cb8a61u, 0x3fd686e7u, 0x9432bf9bu, 0x237712cdu, 0x6dff33e5u, 0x8aaaf4bdu, 0xe58115cau, 0x80440073u, 0x9c1f3ae5u, 0x68ac500au, 0xe35f1cfcu, 0xa5ee5783u, 0xd2154d81u, 0x28601937u, 0xa05af271u, 0x56a8f62eu, 0x5dfcae12u, 0x25ec36d0u, 0x0db17acau, 0x033dab2cu, 0x5a91acc6u, 0xbbe679a3u, 0xbe0ba84au, 0x278ecd41u, 0xbd4978c7u, 0x56119580u, 0x50da3e8bu, 0xd965c1f8u, 0x07ed6f29u, 0x029a42dcu, 0x89de39d7u, 0x5fed1869u, 0x042f96e1u, 0xdea36ef3u, 0x6fa101b6u, 0x48991b8cu, 0x8735b810u, 0x8dfa24c4u, 0xfe1d7b5eu, 0x3b7cb052u, 0xdaa7680eu, 0x31c54524u, 0xd026f565u, 0xf479e138u, 0x4961d293u, 0x305673afu, 0x2d97b8cdu, 0xd39c06c3u, 0x7d53eab9u, 0x1aea61b5u, 0xb74b967cu, 0x58b40660u, 0x0efc7d1eu, 0xeca218e0u, 0xd54c6b12u, 0x4b26e875u, 0xcf381e89u, 0x40881496u, 0x8411e2bdu, 0xdc32a4fbu, 0x982da943u, 0x487fca68u, 0xa709e2adu, 0xfa66913du, 0x0bf074afu, 0xd7aeff4au, 0xc9712b56u, 0xc4744e21u",
    ");",
    "const vec3 rdGreens[4]=vec3[4](vec3(.07,.20,.10),vec3(.20,.38,.18),vec3(.55,.67,.12),vec3(.80,.86,.45));",
    "const vec3 rdFour[4]=vec3[4](vec3(0.,0.,0.),vec3(.33333334,1.,1.),vec3(1.,.33333334,1.),vec3(1.,1.,1.));",
    "const vec3 rdSixteen[16]=vec3[16](vec3(0.,0.,0.),vec3(0.,0.,.6666667),vec3(0.,.6666667,0.),vec3(0.,.6666667,.6666667),",
    "vec3(.6666667,0.,0.),vec3(.6666667,0.,.6666667),vec3(.6666667,.33333334,0.),vec3(.6666667,.6666667,.6666667),",
    "vec3(.33333334,.33333334,.33333334),vec3(.33333334,.33333334,1.),vec3(.33333334,1.,.33333334),vec3(.33333334,1.,1.),",
    "vec3(1.,.33333334,.33333334),vec3(1.,.33333334,1.),vec3(1.,1.,.33333334),vec3(1.,1.,1.));",
    "const uint rdLines[8]=uint[8](0u,2u,4u,6u,7u,5u,3u,1u);",
    "float rdThreshold(int pattern,uint x,uint y,uint seed){",
    "if(pattern<=2){int bits=pattern+1;uint r=0u;",
    "for(int b=0;b<bits;++b){uint xb=(x>>uint(b))&1u,yb=(y>>uint(b))&1u;r=r*4u+((xb^yb)*2u+yb);}",
    "return (float(r)+.5)/float(1u<<uint(2*bits));}",
    "if(pattern==3){uint at=(y&31u)*32u+(x&31u);return (float((rdNoise[at>>2u]>>((at&3u)*8u))&255u)+.5)/256.;}",
    "if(pattern==4)return (float(rdLines[(x+y)&7u])+.5)/8.;",
    "uint h=(x*374761393u)^(y*668265263u)^seed;h=(h^(h>>13u))*1274126177u;h=(h^(h>>16u))*2246822519u;h^=h>>13u;",
    "return (float(h>>9u)+.5)/8388608.;}",
    "vec3 rdNearest(vec3 w,bool four){int best=0;float bestD=1e9;",
    "if(four){for(int k=0;k<4;++k){vec3 d=w-rdFour[k];float dd=d.x*d.x+d.y*d.y+d.z*d.z;if(dd<bestD-1e-5){bestD=dd;best=k;}}",
    "return rdFour[best];}",
    "for(int k=0;k<16;++k){vec3 d=w-rdSixteen[k];float dd=d.x*d.x+d.y*d.y+d.z*d.z;if(dd<bestD-1e-5){bestD=dd;best=k;}}",
    "return rdSixteen[best];}",
    "vec4 wavyEffect(vec4 v,vec2 p,vec2 s){",
    "float amount=clamp(values[17]/100.,0.,1.);if(amount<=0.||v.a<=0.)return v;",
    "int palette=clamp(int(floor(values[0]+.5)),0,7),levels=clamp(int(floor(values[1]+.5)),2,64),",
    "pattern=clamp(int(floor(values[12]+.5)),0,5);",
    "vec3 dark=clamp(vec3(values[2],values[3],values[4]),0.,1.),light=clamp(vec3(values[6],values[7],values[8]),0.,1.);",
    "float contrast=clamp(values[11]/100.,-1.,1.),gain=contrast<0.?1.+contrast:1.+3.*contrast;",
    "float lift=clamp(values[10]/100.,-1.,1.)*.5,spread=clamp(values[14]/100.,0.,1.);",
    "uint h=0u;float rate=clamp(values[15],0.,60.);",
    "if(rate>0.){float steps=wavySeconds*rate;h=uint(int(floor(steps+max(1e-4,abs(steps)*4e-7))))*2654435761u;",
    "h=(h^(h>>15u))*2246822519u;h^=h>>13u;}",
    "float size=max(1.,clamp(values[13],1.,1000.)*wavyScale);",
    "vec2 centre=wavyBox.z>0.&&wavyBox.w>0.?wavyBox.xy+wavyBox.zw*.5:s*.5;",
    "uint x=uint(int(floor((p.x-centre.x)/size+.5+1e-4))+int(h&255u)),",
    "y=uint(int(floor((p.y-centre.y)/size+.5+1e-4))+int((h>>8u)&255u));",
    "float t=rdThreshold(pattern,x,y,h^0x9E3779B9u);",
    "vec3 c=clamp((v.rgb-.5)*gain+.5+lift,0.,1.);float jitter=(t-.5)*spread,bias=.5+jitter;vec3 o;",
    "if(palette==2||palette==6){float top=palette==6?1.:float(levels-1);o=clamp(floor(c*top+bias),0.,top)/top;}",
    "else if(palette<=4){float l=clamp(.2126*c.r+.7152*c.g+.0722*c.b,0.,1.);",
    "int count=palette==0?2:palette==4?4:levels;float top=float(count-1),i=clamp(floor(l*top+bias),0.,top);",
    "if(palette==4)o=rdGreens[int(i)];else if(palette==3)o=dark+(light-dark)*(i/top);else o=vec3(i/top);}",
    "else{bool four=palette==5;vec3 a=rdNearest(c,four),e=c-a,b=rdNearest(a+2.*e,four),d=b-a;",
    "float dd=d.x*d.x+d.y*d.y+d.z*d.z,r=dd>0.?clamp((e.x*d.x+e.y*d.y+e.z*d.z)/dd,0.,1.):0.;o=floor(r+bias+1e-5)>=1.?b:a;}",
    "float a=v.a;if(values[16]>.5)a=v.a*(1.-amount)+clamp(floor(v.a+bias),0.,1.)*amount;",
    "return vec4(v.rgb*(1.-amount)+o*amount,a);}",
    "\0"
);


// ---- Glyphs drawn with strokes ---------------------------------------------------------
// Characters as a few strokes, dots and rings in a cell 1 wide and 1 high (x to
// the right, y down), drawn at any size with smooth edges: what Glyph Mosaic
// and Code Rain write with. Every shape is our own. A part is five numbers:
// 0 and a stroke's two ends; 1, a dot's centre and its radius (of the cell's
// height); 2, a ring's centre and its radii across and down (of the cell's
// width and height).
const GLYPH_PARTS: [f32; 340] = [
    1.0, 0.5, 0.8, 0.085, 0.0,
    1.0, 0.5, 0.4, 0.085, 0.0,
    1.0, 0.5, 0.8, 0.085, 0.0,
    0.0, 0.18, 0.55, 0.82, 0.55,
    0.0, 0.22, 0.42, 0.78, 0.42,
    0.0, 0.22, 0.68, 0.78, 0.68,
    0.0, 0.15, 0.55, 0.85, 0.55,
    0.0, 0.5, 0.2, 0.5, 0.9,
    0.0, 0.5, 0.22, 0.5, 0.86,
    0.0, 0.22, 0.38, 0.78, 0.7,
    0.0, 0.22, 0.7, 0.78, 0.38,
    2.0, 0.3, 0.3, 0.12, 0.09,
    2.0, 0.7, 0.78, 0.12, 0.09,
    0.0, 0.8, 0.15, 0.2, 0.92,
    0.0, 0.38, 0.1, 0.32, 0.92,
    0.0, 0.68, 0.1, 0.62, 0.92,
    0.0, 0.12, 0.4, 0.88, 0.4,
    0.0, 0.12, 0.66, 0.88, 0.66,
    2.0, 0.5, 0.52, 0.36, 0.38,
    2.0, 0.52, 0.54, 0.14, 0.15,
    0.0, 0.66, 0.4, 0.66, 0.68,
    0.0, 0.5, 0.15, 0.5, 0.85,
    0.0, 0.5, 0.15, 0.3, 0.3,
    0.0, 0.3, 0.85, 0.7, 0.85,
    2.0, 0.5, 0.5, 0.27, 0.35,
    0.0, 0.2, 0.15, 0.8, 0.15,
    0.0, 0.5, 0.15, 0.5, 0.85,
    0.0, 0.2, 0.18, 0.8, 0.18,
    0.0, 0.8, 0.18, 0.35, 0.85,
    0.0, 0.25, 0.2, 0.25, 0.85,
    0.0, 0.25, 0.2, 0.75, 0.2,
    0.0, 0.25, 0.52, 0.7, 0.52,
    0.0, 0.5, 0.45, 0.5, 0.85,
    0.0, 0.5, 0.45, 0.22, 0.15,
    0.0, 0.5, 0.45, 0.78, 0.15,
    0.0, 0.75, 0.18, 0.25, 0.18,
    0.0, 0.25, 0.18, 0.25, 0.82,
    0.0, 0.25, 0.82, 0.75, 0.82,
    0.0, 0.22, 0.2, 0.78, 0.2,
    0.0, 0.78, 0.2, 0.22, 0.8,
    0.0, 0.22, 0.8, 0.78, 0.8,
    0.0, 0.25, 0.15, 0.25, 0.85,
    0.0, 0.75, 0.15, 0.75, 0.85,
    0.0, 0.25, 0.5, 0.75, 0.5,
    0.0, 0.2, 0.3, 0.8, 0.3,
    0.0, 0.5, 0.12, 0.5, 0.88,
    0.0, 0.3, 0.7, 0.7, 0.7,
    0.0, 0.2, 0.2, 0.8, 0.2,
    0.0, 0.2, 0.5, 0.8, 0.5,
    0.0, 0.2, 0.8, 0.8, 0.8,
    0.0, 0.2, 0.85, 0.8, 0.85,
    0.0, 0.2, 0.85, 0.75, 0.15,
    0.0, 0.5, 0.15, 0.5, 0.6,
    0.0, 0.5, 0.6, 0.22, 0.86,
    0.0, 0.5, 0.6, 0.78, 0.86,
    0.0, 0.22, 0.2, 0.78, 0.2,
    0.0, 0.78, 0.2, 0.78, 0.8,
    0.0, 0.78, 0.8, 0.22, 0.8,
    0.0, 0.42, 0.2, 0.2, 0.82,
    0.0, 0.58, 0.2, 0.8, 0.82,
    0.0, 0.35, 0.15, 0.35, 0.85,
    1.0, 0.72, 0.5, 0.08, 0.0,
    0.0, 0.7, 0.15, 0.7, 0.82,
    0.0, 0.7, 0.82, 0.25, 0.82,
    1.0, 0.3, 0.35, 0.08, 0.0,
    0.0, 0.25, 0.85, 0.25, 0.2,
    0.0, 0.25, 0.2, 0.75, 0.2,
    0.0, 0.75, 0.2, 0.75, 0.85,
];
// Where each glyph's parts start, and one past the last: glyph 0 is the space.
const GLYPH_STARTS: [i32; 29] = [0, 0, 1, 3, 4, 6, 8, 11, 14, 18, 21, 24, 25, 27, 29, 32, 35, 38, 41, 44, 47, 50, 52, 55, 58, 60, 62, 65, 68];
const GLYPH_COUNT: usize = GLYPH_STARTS.len() - 1;
// The sets: where each starts in the glyphs and how many it has.
const TEXT_FIRST: i32 = 0;
const TEXT_COUNT: i32 = 10;
const BINARY_FIRST: i32 = 10;
const CODE_FIRST: i32 = 12;
const CODE_COUNT: i32 = 16;
/// A glyph's parts in pixels for one size of cell, ready for the distances.
#[derive(Clone, Copy)]
struct GlyphPart {
    kind: i32,
    x: f32,
    y: f32,
    dx: f32,
    dy: f32,
    inverse: f32,
}
struct GlyphPixels {
    parts: Vec<GlyphPart>,
    starts: Vec<i32>,
    half: f32,
}
impl GlyphPixels {
    fn new() -> GlyphPixels {
        GlyphPixels { parts: Vec::new(), starts: Vec::new(), half: 0.5 }
    }
    fn make(&mut self, w: f32, h: f32, weight: f32) {
        self.half = max(0.25f32, weight * h * 0.5);
        self.parts.clear();
        self.starts = GLYPH_STARTS.to_vec();
        for i in 0..GLYPH_STARTS[GLYPH_COUNT] as usize {
            let g = &GLYPH_PARTS[i * 5..i * 5 + 5];
            let mut p = GlyphPart { kind: trunc_i32(g[0]), x: g[1] * w, y: g[2] * h, dx: 0.0, dy: 0.0, inverse: 0.0 };
            if p.kind == 0 {
                p.dx = g[3] * w - p.x;
                p.dy = g[4] * h - p.y;
                p.inverse = 1.0 / max(1e-6f32, p.dx * p.dx + p.dy * p.dy);
            } else if p.kind == 1 {
                p.dx = g[3] * h;
            } else {
                p.dx = max(0.5f32, g[3] * w);
                p.dy = max(0.5f32, g[4] * h);
            }
            self.parts.push(p);
        }
    }
    /// How much of the pixel whose centre is (X, Y) from the cell's corner the
    /// glyph covers.
    #[inline(always)]
    fn cover(&self, glyph: i32, x: f32, y: f32) -> f32 {
        clamp(0.5 - self.distance(glyph, x, y), 0.0, 1.0)
    }
    /// How far that pixel's centre is from the glyph's ink, in pixels: less
    /// than 0 inside it. What Magic Circle's runes glow by.
    #[inline(always)]
    fn distance(&self, glyph: i32, x: f32, y: f32) -> f32 {
        let mut nearest = 1e9f32;
        for i in self.starts[glyph as usize]..self.starts[glyph as usize + 1] {
            let p = &self.parts[i as usize];
            let ox = x - p.x;
            let oy = y - p.y;
            let d;
            if p.kind == 0 {
                let t = clamp((ox * p.dx + oy * p.dy) * p.inverse, 0.0, 1.0);
                let ex = ox - p.dx * t;
                let ey = oy - p.dy * t;
                d = (ex * ex + ey * ey).sqrt() - self.half;
            } else if p.kind == 1 {
                d = (ox * ox + oy * oy).sqrt() - p.dx;
            } else {
                // An ellipse's distance, near enough close to its line.
                let qx = ox / p.dx;
                let qy = oy / p.dy;
                let k = (qx * qx + qy * qy).sqrt();
                let gx = qx / p.dx;
                let gy = qy / p.dy;
                let slope = (gx * gx + gy * gy).sqrt();
                d = (if k > 1e-6 && slope > 1e-9 { (k - 1.0) * k / slope } else { -min(p.dx, p.dy) }).abs() - self.half;
            }
            nearest = min(nearest, d);
        }
        nearest
    }
}

// ---- Glyph Mosaic ----------------------------------------------------------------------
// The picture written in characters: each cell of the grid takes the average
// of what it covers and a glyph with as much ink as it is bright -- text from
// a dot to an @, bars rising like a meter, ones and zeros, or runes -- in the
// picture's colours or one of your own, on a background. The cells are laid
// from the layer's centre, like Pixelate's blocks.
const GM_GLYPHS: usize = 0;
const GM_SIZE: usize = 1;
const GM_WIDTH: usize = 2;
const GM_WEIGHT: usize = 3;
const GM_COLOURS: usize = 4;
const GM_INK: usize = 5;
const GM_BACKGROUND: usize = GM_INK + 4;
const GM_BRIGHTNESS: usize = GM_BACKGROUND + 4;
const GM_CONTRAST: usize = GM_BRIGHTNESS + 1;
const GM_INVERT: usize = GM_CONTRAST + 1;
const GM_AMOUNT: usize = GM_INVERT + 1;
// The controls, counted as Effect Setting lists them (a group and its end count).
const GMP_WEIGHT: i32 = 4;
const GMP_INK: i32 = 8;
unsafe extern "C" fn mosaic_inert(v: *const f32, n: i32) -> i32 {
    i32::from(clamp(value(values(v, n), GM_AMOUNT, 100.0), 0.0, 100.0) <= 0.0)
}
unsafe extern "C" fn mosaic_controls(v: *const f32, n: i32, parameter: i32) -> u32 {
    let v = values(v, n);
    let glyphs = clamp(trunc_i32((value(v, GM_GLYPHS, 0.0) + 0.5).floor()), 0, 3);
    match parameter {
        GMP_WEIGHT => {
            if glyphs == 1 {
                WFX_CONTROL_HIDDEN
            } else {
                0
            }
        }
        GMP_INK => {
            if trunc_i32((value(v, GM_COLOURS, 1.0) + 0.5).floor()) == 2 {
                0
            } else {
                WFX_CONTROL_HIDDEN
            }
        }
        _ => 0,
    }
}
#[derive(Clone, Copy, Default)]
struct MosaicLook {
    glyph: i32,
    ink_alpha: f32,
    ink: [f32; 4],
    back: [f32; 4],
}
/// Past the layer itself, which it takes all of: across a cell. (One that the
/// picture's edge cuts is the average of what is left of it.)
unsafe extern "C" fn mosaic_reads(v: *const f32, n: i32, _scale: f64, _: *const Context) -> f64 {
    let v = values(v, n);
    let size = clamp(f64::from(value(v, GM_SIZE, 12.0)), 2.0, 400.0);
    size * max(1.0, clamp(f64::from(value(v, GM_WIDTH, 60.0)), 20.0, 300.0) / 100.0)
}
unsafe extern "C" fn mosaic_process(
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
        return 1;
    }
    let amount = clamp((f64::from(value(v, GM_AMOUNT, 100.0)) / 100.0) as f32, 0.0, 1.0);
    if amount <= 0.0 {
        return 0;
    }
    let scale = if context.scale > 0.0 { context.scale } else { 1.0 };
    let glyphs = clamp(trunc_i32((value(v, GM_GLYPHS, 0.0) + 0.5).floor()), 0, 3);
    let cell_h = max(2.0f64, clamp(f64::from(value(v, GM_SIZE, 12.0)), 2.0, 400.0) * scale);
    let cell_w = max(1.0f64, cell_h * clamp(f64::from(value(v, GM_WIDTH, 60.0)), 20.0, 300.0) / 100.0);
    let weight = clamp((f64::from(value(v, GM_WEIGHT, 11.0)) / 100.0) as f32, 0.02, 0.4);
    let colours = clamp(trunc_i32((value(v, GM_COLOURS, 1.0) + 0.5).floor()), 0, 2);
    let (mut ink, mut back) = ([0.0f32; 4], [0.0f32; 4]);
    for k in 0..4 {
        let ink_default = if k == 0 {
            0.35
        } else if k == 1 {
            1.0
        } else if k == 2 {
            0.45
        } else {
            1.0
        };
        ink[k] = clamp(value(v, GM_INK + k, ink_default), 0.0, 1.0);
        back[k] = clamp(value(v, GM_BACKGROUND + k, if k == 3 { 1.0 } else { 0.0 }), 0.0, 1.0);
    }
    let contrast = clamp((f64::from(value(v, GM_CONTRAST, 0.0)) / 100.0) as f32, -1.0, 1.0);
    let gain = if contrast < 0.0 { 1.0 + contrast } else { 1.0 + 3.0 * contrast };
    let lift = clamp((f64::from(value(v, GM_BRIGHTNESS, 0.0)) / 100.0) as f32, -1.0, 1.0) * 0.5;
    let invert = value(v, GM_INVERT, 0.0) >= 0.5;
    // The cells, one centred on the layer's centre.
    let (mut bx, mut by, mut bw, mut bh) = (context.box_x, context.box_y, context.box_width, context.box_height);
    if !(bw > 0.0 && bh > 0.0) {
        bx = 0.0;
        by = 0.0;
        bw = f64::from(width);
        bh = f64::from(height);
    }
    let cx = bx + bw / 2.0;
    let cy = by + bh / 2.0;
    let cell_of = |at: f64, centre: f64, size: f64| trunc_f64_i32(((at - centre) / size + 0.5).floor());
    let first_x = cell_of(0.5, cx, cell_w);
    let last_x = cell_of(f64::from(width) - 0.5, cx, cell_w);
    let first_y = cell_of(0.5, cy, cell_h);
    let last_y = cell_of(f64::from(height) - 0.5, cy, cell_h);
    let columns = (last_x - first_x + 1).max(0) as usize;
    let rows = (last_y - first_y + 1).max(0) as usize;
    let mut cell_x = vec![0i32; width as usize];
    let mut cell_y = vec![0i32; height as usize];
    let mut in_x = vec![0.0f32; width as usize];
    let mut in_y = vec![0.0f32; height as usize];
    for x in 0..width {
        let c = cell_of(f64::from(x) + 0.5, cx, cell_w);
        cell_x[x as usize] = c - first_x;
        in_x[x as usize] = (f64::from(x) + 0.5 - (cx + (f64::from(c) - 0.5) * cell_w)) as f32;
    }
    for y in 0..height {
        let c = cell_of(f64::from(y) + 0.5, cy, cell_h);
        cell_y[y as usize] = c - first_y;
        in_y[y as usize] = (f64::from(y) + 0.5 - (cy + (f64::from(c) - 0.5) * cell_h)) as f32;
    }
    let mut row_start = vec![height; rows + 1];
    for y in (0..height).rev() {
        row_start[cell_y[y as usize] as usize] = y;
    }
    for r in (0..rows).rev() {
        row_start[r] = min(row_start[r], row_start[r + 1]);
    }
    // The ramp of glyphs from no ink to the most: the text glyphs and the runes
    // in the order of how much ink each has at this size and weight, measured,
    // so a lighter cell never gets less; the bars by eighths; a one, then a zero.
    let mut shapes = GlyphPixels::new();
    shapes.make(cell_w as f32, cell_h as f32, weight);
    let mut ramp: Vec<i32> = vec![0];
    if glyphs == 1 {
        for k in 1..=8 {
            ramp.push(k);
        }
    } else if glyphs == 2 {
        ramp.push(BINARY_FIRST);
        ramp.push(BINARY_FIRST + 1);
    } else {
        let first = if glyphs == 0 { TEXT_FIRST + 1 } else { CODE_FIRST };
        let count = if glyphs == 0 { TEXT_COUNT - 1 } else { CODE_COUNT };
        let mut inked: Vec<(f64, i32)> = Vec::new();
        for g in first..first + count {
            let mut ink = 0.0f64;
            for j in 0..24 {
                for i in 0..24 {
                    ink += f64::from(shapes.cover(g, (i as f32 + 0.5) * cell_w as f32 / 24.0, (j as f32 + 0.5) * cell_h as f32 / 24.0));
                }
            }
            inked.push((ink, g));
        }
        inked.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
        for g in &inked {
            ramp.push(g.1);
        }
    }
    let steps = ramp.len() as i32;
    // Each cell's average, its glyph and its colours, a row of cells at a time.
    let rows_in = Pixels::new(pixels, stride);
    let mut looks = vec![MosaicLook::default(); columns * rows];
    {
        let slots = Slots::new(&mut looks);
        let (cell_x, row_start, ramp) = (&cell_x, &row_start, &ramp);
        for_rows(&context, rows as i32, #[inline(always)] |begin, end| {
            let mut sum = vec![0.0f64; columns * 5];
            for r in begin..end {
                sum.fill(0.0);
                for y in row_start[r as usize]..row_start[r as usize + 1] {
                    // SAFETY: row y of the picture, read here by the one worker whose cells it is in.
                    let p = unsafe { rows_in.floats(y, width as usize * 4) };
                    for x in 0..width as usize {
                        let s = &mut sum[cell_x[x] as usize * 5..cell_x[x] as usize * 5 + 5];
                        s[0] += f64::from(p[x * 4]);
                        s[1] += f64::from(p[x * 4 + 1]);
                        s[2] += f64::from(p[x * 4 + 2]);
                        s[3] += f64::from(p[x * 4 + 3]);
                        s[4] += 1.0;
                    }
                }
                for c in 0..columns {
                    let s = &sum[c * 5..c * 5 + 5];
                    // SAFETY: entry (r, c), this worker's row alone.
                    let look = unsafe { slots.at(r as usize * columns + c) };
                    let a = if s[4] > 0.0 { clamp(s[3] / s[4], 0.0, 1.0) as f32 } else { 0.0 };
                    let mut straight = [0.0f32; 3];
                    if s[3] > 0.0 {
                        for k in 0..3 {
                            straight[k] = clamp(s[k] / s[3], 0.0, 1.0) as f32;
                        }
                    }
                    let lightness = 0.2126 * straight[0] + 0.7152 * straight[1] + 0.0722 * straight[2];
                    let mut level = clamp((lightness - 0.5) * gain + 0.5 + lift, 0.0, 1.0);
                    if invert {
                        level = 1.0 - level;
                    }
                    // On purpose: a NaN level would pick outside the ramp in the C++.
                    look.glyph = ramp[clamp(min(steps - 1, trunc_i32(level * steps as f32)), 0, steps - 1) as usize];
                    let mut colour = [0.0f32; 3];
                    if colours == 2 {
                        colour.copy_from_slice(&ink[..3]);
                    } else if colours == 1 {
                        let top = max(straight[0], max(straight[1], straight[2]));
                        for k in 0..3 {
                            colour[k] = if top > 1e-4 { straight[k] / top } else { 1.0 };
                        }
                    } else {
                        colour = straight;
                    }
                    let ink_alpha = if colours == 2 { ink[3] } else { 1.0 };
                    for k in 0..3 {
                        look.ink[k] = colour[k] * ink_alpha * a;
                        look.back[k] = back[k] * back[3] * a;
                    }
                    look.ink[3] = ink_alpha * a;
                    look.ink_alpha = ink_alpha;
                    look.back[3] = back[3] * a;
                }
            }
        });
    }
    // The bars stand a little apart, so each reads as one.
    let bar_left = cell_w as f32 * 0.12;
    let bar_right = cell_w as f32 * 0.88;
    let (looks, cell_x, cell_y, in_x, in_y, shapes) = (&looks, &cell_x, &cell_y, &in_x, &in_y, &shapes);
    each_row(rows_in, width, height, &context, #[inline(always)] |y, p| {
        let look_row = cell_y[y as usize] as usize * columns;
        let yy = in_y[y as usize];
        for (x, q) in p.chunks_exact_mut(4).enumerate() {
            let look = &looks[look_row + cell_x[x] as usize];
            let cover = if glyphs == 1 {
                // A bar rising from the cell's foot by eighths, its edges smooth.
                let top = cell_h as f32 * (1.0 - look.glyph as f32 / 8.0);
                let xx = in_x[x];
                if look.glyph == 0 {
                    0.0
                } else {
                    clamp(yy + 0.5 - top, 0.0, 1.0) * clamp(min(xx + 0.5, bar_right) - max(xx - 0.5, bar_left), 0.0, 1.0)
                }
            } else if look.glyph == 0 {
                0.0
            } else {
                shapes.cover(look.glyph, in_x[x], yy)
            };
            // The ink over the background, both already in the cell's coverage.
            let under = 1.0 - look.ink_alpha * cover;
            for k in 0..4 {
                q[k] = q[k] * (1.0 - amount) + (look.ink[k] * cover + look.back[k] * under) * amount;
            }
        }
    });
    0
}
static MOSAIC_PARAMETERS: Shared<[Parameter; 15]> = Shared([
    group(c"Cells", false),
    choice(c"glyphs", c"Glyphs", c"Text\nBars\nOnes and Zeros\nRunes", 4, 0),
    number(c"size", c"Cell Size", 2.0, 400.0, 12.0, 1.0, Some(c" px"), None),
    number(c"width", c"Cell Width", 20.0, 300.0, 60.0, 1.0, Some(c" %"), None),
    number(c"weight", c"Line Weight", 2.0, 40.0, 11.0, 0.5, Some(c" %"), None),
    group_end(),
    group(c"Colour", false),
    choice(c"colours", c"Colours", c"The Picture's\nThe Picture's, Bright\nOne Colour", 3, 1),
    color(c"ink", c"Ink", 0.35, 1.0, 0.45, 1.0),
    color(c"background", c"Background", 0.0, 0.0, 0.0, 1.0),
    number(c"brightness", c"Brightness", -100.0, 100.0, 0.0, 1.0, Some(c" %"), None),
    number(c"contrast", c"Contrast", -100.0, 100.0, 0.0, 1.0, Some(c" %"), None),
    toggle(c"invert", c"Invert", false, None),
    group_end(),
    number(c"amount", c"Amount", 0.0, 100.0, 100.0, 1.0, Some(c" %"), None),
]);

static MOSAIC_HELP: Shared<[*const c_char; 15]> = Shared([
    std::ptr::null(),
    c"What the cells are written with: text from a dot to an @, bars rising by eighths, ones and zeros, or sixteen runes".as_ptr(),
    c"How tall a cell is, in layer pixels, counted from the layer's centre".as_ptr(),
    c"How wide a cell is, as a share of its height: text is narrower than it is tall".as_ptr(),
    c"How thick the strokes are, as a share of the cell's height".as_ptr(),
    std::ptr::null(),
    std::ptr::null(),
    c"The ink's colour: each cell's own, each cell's at full brightness (how light it is then shows in how much ink there is), or one colour".as_ptr(),
    c"The one colour the glyphs are written in".as_ptr(),
    c"What shows between the glyphs; clear lets the layers below show through".as_ptr(),
    c"Lightens or darkens the picture before the glyphs are chosen".as_ptr(),
    c"Pulls the tones apart or together before the glyphs are chosen".as_ptr(),
    c"Gives dark cells the most ink, for dark writing on a light background".as_ptr(),
    std::ptr::null(),
    c"How much of the written picture replaces the picture".as_ptr(),
]);


// ---- Code Rain -------------------------------------------------------------------------
// Streams of glyphs falling down columns, each led by a bright head and fading
// behind it, the glyphs changing as they fall: over the layer, on black, on
// their own, or only inside the layer (a title made of falling code). Each
// column has two streams that fall at their own speeds, come round again
// after a gap that Density sets, and are a little longer or shorter each
// time. The rows are counted down from the top of the layer's box, where the
// streams start falling; the columns either way from its middle, one centred
// on it, so a larger Cell Size spreads them out of the layer's middle. Pixel
// by pixel, the same on the card.
const CR_GLYPHS: usize = 0;
const CR_SIZE: usize = 1;
const CR_WIDTH: usize = 2;
const CR_WEIGHT: usize = 3;
const CR_CHANGE: usize = 4;
const CR_SPEED: usize = 5;
const CR_VARY: usize = 6;
const CR_LENGTH: usize = 7;
const CR_DENSITY: usize = 8;
const CR_SEED: usize = 9;
const CR_COLOUR: usize = 10;
const CR_HEAD: usize = CR_COLOUR + 4;
const CR_BACKGROUND: usize = CR_HEAD + 4;
const CR_AMOUNT: usize = CR_BACKGROUND + 1;
// The controls, counted as Effect Setting lists them (a group and its end count).
const CRP_VARY: i32 = 9;
#[inline(always)]
fn rain_scramble(mut h: u32) -> u32 {
    h ^= h >> 16;
    h = h.wrapping_mul(0x7feb352d);
    h ^= h >> 15;
    h = h.wrapping_mul(0x846ca68b);
    h ^= h >> 16;
    h
}
/// A number in [0, 1) for a column, a row or a stream, the same everywhere.
#[inline(always)]
fn rain_hash(a: i32, b: i32, seed: u32, which: u32) -> f32 {
    let h = rain_scramble(
        (a as u32).wrapping_mul(0x9E3779B1)
            ^ rain_scramble((b as u32).wrapping_mul(0x85EBCA6B).wrapping_add(which.wrapping_mul(0x27D4EB2F)))
            ^ rain_scramble(seed.wrapping_add(0x165667B1)),
    );
    (h >> 8) as f32 / 16777216.0
}
fn rain_whole(v: f32) -> i32 {
    trunc_i32(if v < 0.0 { -(-v + 0.5).floor() } else { (v + 0.5).floor() })
}
unsafe extern "C" fn rain_inert(v: *const f32, n: i32) -> i32 {
    i32::from(clamp(value(values(v, n), CR_AMOUNT, 100.0), 0.0, 100.0) <= 0.0)
}
unsafe extern "C" fn rain_varies(v: *const f32, n: i32) -> i32 {
    let v = values(v, n);
    i32::from(value(v, CR_SPEED, 12.0) > 0.0 || value(v, CR_CHANGE, 6.0) > 0.0)
}
unsafe extern "C" fn rain_controls(v: *const f32, n: i32, parameter: i32) -> u32 {
    if parameter == CRP_VARY && value(values(v, n), CR_SPEED, 12.0) <= 0.0 {
        WFX_CONTROL_DIMMED
    } else {
        0
    }
}
/// Everything a frame of rain needs, worked out in floats exactly as the
/// shader works it out.
struct RainSetup {
    box_x: f32,
    box_y: f32,
    box_w: f32,
    box_h: f32,
    /// The middle of the box across, as the card works it out: where the
    /// columns are counted from.
    middle_x: f32,
    cell_w: f32,
    cell_h: f32,
    half: f32,
    change: f32,
    speed: f32,
    vary: f32,
    t: f32,
    colour: [f32; 4],
    head: [f32; 4],
    first: i32,
    count: i32,
    length: i32,
    cycle: i32,
    background: i32,
    seed: u32,
}
impl RainSetup {
    fn new(v: &[f32], context: &Context, width: i32, height: i32) -> RainSetup {
        let place = raster_place(context, width, height);
        let (mut bx, mut by, mut bw, mut bh) = (context.box_x, context.box_y, context.box_width, context.box_height);
        if !(bw > 0.0 && bh > 0.0) {
            bx = 0.0;
            by = 0.0;
            bw = f64::from(place.width);
            bh = f64::from(place.height);
        }
        let box_h = bh as f32;
        let scale = if context.scale > 0.0 { context.scale as f32 } else { 1.0 };
        let glyphs = clamp(rain_whole(value(v, CR_GLYPHS, 0.0)), 0, 2);
        let cell_h = max(2.0f32, clamp(value(v, CR_SIZE, 22.0), 4.0, 400.0) * scale);
        let cell_w = max(1.0f32, cell_h * clamp(value(v, CR_WIDTH, 70.0), 20.0, 300.0) / 100.0);
        let weight = clamp(value(v, CR_WEIGHT, 9.0) / 100.0, 0.02, 0.4);
        let half = max(0.25f32, weight * cell_h * 0.5);
        let length = clamp(rain_whole(value(v, CR_LENGTH, 14.0)), 1, 400);
        let density = clamp(value(v, CR_DENSITY, 70.0) / 100.0, 0.01, 1.0);
        let green = [0.2f32, 1.0, 0.4, 1.0];
        let white = [0.85f32, 1.0, 0.9, 1.0];
        let (mut colour, mut head) = ([0.0f32; 4], [0.0f32; 4]);
        for k in 0..4 {
            colour[k] = clamp(value(v, CR_COLOUR + k, green[k]), 0.0, 1.0);
            head[k] = clamp(value(v, CR_HEAD + k, white[k]), 0.0, 1.0);
        }
        // A stream comes round after the column's height, its longest trail and
        // a gap: two streams a column fill about Density of it.
        let rows = trunc_i32(box_h / cell_h + 1e-3) + 1;
        let most = trunc_i32(length as f32 * 1.4 + 0.5) + 1;
        RainSetup {
            box_x: bx as f32,
            box_y: by as f32,
            box_w: bw as f32,
            box_h,
            middle_x: bx as f32 + bw as f32 * 0.5,
            cell_w,
            cell_h,
            half,
            change: clamp(value(v, CR_CHANGE, 6.0), 0.0, 60.0),
            speed: clamp(value(v, CR_SPEED, 12.0), 0.0, 200.0),
            vary: clamp(value(v, CR_VARY, 60.0) / 100.0, 0.0, 1.0),
            t: context.seconds as f32,
            colour,
            head,
            first: if glyphs == 0 {
                CODE_FIRST
            } else if glyphs == 1 {
                BINARY_FIRST
            } else {
                TEXT_FIRST + 1
            },
            count: if glyphs == 0 {
                CODE_COUNT
            } else if glyphs == 1 {
                2
            } else {
                TEXT_COUNT - 1
            },
            length,
            cycle: max(rows + most + 1, trunc_i32(2.0 * (rows + most) as f32 / density + 1e-3)),
            background: clamp(rain_whole(value(v, CR_BACKGROUND, 0.0)), 0, 3),
            seed: max(0, rain_whole(value(v, CR_SEED, 1.0))) as u32,
        }
    }
    /// How bright a cell is (0 when no stream is on it), whether a stream's head
    /// is there, and its glyph. Every step that picks a whole number from a
    /// moving one has a hair of give, so the card picks the same.
    #[inline(always)]
    fn cell(&self, column: i32, line: i32) -> (f32, bool, i32) {
        let mut bright = 0.0f32;
        let mut leading = false;
        for slot in 0..2 {
            let sp = self.speed * (1.0 - self.vary * rain_hash(column, slot, self.seed, 1));
            let pos = self.t * sp + rain_hash(column, slot, self.seed, 2) * self.cycle as f32;
            let tick = trunc_i32((pos + 0.001).floor());
            // On purpose: wrapping, where the C++ overflowed an int on a wild tick.
            let lap = if tick >= 0 {
                tick / self.cycle
            } else {
                tick.wrapping_neg().wrapping_add(self.cycle - 1).wrapping_div(self.cycle).wrapping_neg()
            };
            let at = tick.wrapping_sub(lap.wrapping_mul(self.cycle));
            let trail = max(
                1,
                trunc_i32(self.length as f32 * (0.6 + 0.8 * rain_hash(column, lap.wrapping_mul(2).wrapping_add(slot), self.seed, 3)) + 0.5),
            );
            let behind = at.wrapping_sub(line);
            if behind >= 0 && behind < trail {
                bright = max(bright, 1.0 - behind as f32 / trail as f32);
                if behind == 0 {
                    leading = true;
                }
            }
        }
        let mut glyph = 0;
        if bright > 0.0 {
            let turn = trunc_i32((self.t * self.change + rain_hash(column, line, self.seed, 4) + 0.001).floor());
            glyph = self.first
                + min(self.count - 1, trunc_i32(rain_hash(column.wrapping_mul(1031).wrapping_add(line), turn, self.seed, 5) * self.count as f32));
        }
        (bright, leading, glyph)
    }
}
#[derive(Clone, Copy)]
struct RainCell {
    bright: f32,
    leading: bool,
    glyph: i32,
}
unsafe extern "C" fn rain_process(
    pixels: *mut c_void,
    width: i32,
    height: i32,
    stride: i32,
    v: *const f32,
    n: i32,
    context: *const Context,
) -> i32 {
    let Some((v, context)) = begin(v, n, context) else { return 1 };
    let amount = clamp(value(v, CR_AMOUNT, 100.0) / 100.0, 0.0, 1.0);
    if amount <= 0.0 || width <= 0 || height <= 0 {
        return 0;
    }
    let rain = RainSetup::new(v, &context, width, height);
    let place = raster_place(&context, width, height);
    let mut shapes = GlyphPixels::new();
    shapes.make(rain.cell_w, rain.cell_h, 0.1);
    shapes.half = rain.half;
    // Each pixel's column and where in it the pixel lies, for the pixels in
    // the box: the columns counted either way from the middle of the box.
    let mut column_of: Vec<Option<i32>> = vec![None; width as usize];
    let mut across = vec![0.0f32; width as usize];
    let (mut lowest, mut highest) = (i32::MAX, i32::MIN);
    for x in 0..width {
        let at = (place.x + x) as f32 + 0.5;
        let dx = at - rain.box_x;
        if !(dx >= 0.0 && dx < rain.box_w) {
            continue;
        }
        let from_middle = at - rain.middle_x;
        let column = trunc_i32((from_middle / rain.cell_w + 0.5 + 1e-4).floor());
        column_of[x as usize] = Some(column);
        across[x as usize] = from_middle - (column as f32 - 0.5) * rain.cell_w;
        lowest = min(lowest, column);
        highest = max(highest, column);
    }
    let columns = if highest >= lowest { (highest - lowest + 1) as usize } else { 0 };
    let rows = Pixels::new(pixels, stride);
    let w = width as usize;
    let (rain, shapes, column_of, across) = (&rain, &shapes, &column_of, &across);
    for_rows(&context, height, #[inline(always)] |begin, end| {
        let mut cells = vec![RainCell { bright: 0.0, leading: false, glyph: 0 }; columns];
        let mut made = -(1i32 << 30);
        for y in begin..end {
            // SAFETY: row y of the picture the host handed over, this worker's alone.
            let p = unsafe { rows.floats(y, w * 4) };
            let dy = (place.y + y) as f32 + 0.5 - rain.box_y;
            let inside = dy >= 0.0 && dy < rain.box_h && highest >= lowest;
            let mut down = 0.0f32;
            if inside {
                let line = trunc_i32((dy / rain.cell_h + 1e-4).floor());
                down = dy - line as f32 * rain.cell_h;
                if line != made {
                    for column in lowest..=highest {
                        let (bright, leading, glyph) = rain.cell(column, line);
                        cells[(column - lowest) as usize] = RainCell { bright, leading, glyph };
                    }
                    made = line;
                }
            }
            for (x, q) in p.chunks_exact_mut(4).enumerate() {
                let mut ink = [0.0f32; 4];
                let column = if inside { column_of[x] } else { None };
                if let Some(column) = column {
                    let c = &cells[(column - lowest) as usize];
                    if c.bright > 0.0 {
                        let cover = shapes.cover(c.glyph, across[x], down);
                        let colour = if c.leading { &rain.head } else { &rain.colour };
                        let a = colour[3] * c.bright * cover;
                        ink = [colour[0] * a, colour[1] * a, colour[2] * a, a];
                    }
                }
                if rain.background == 0 && ink[3] <= 0.0 {
                    continue;
                }
                // The glyphs over the layer, on black, on their own, or on their own
                // only where the layer is.
                let mut base = [0.0f32; 4];
                if rain.background == 0 {
                    base.copy_from_slice(q);
                } else if rain.background == 1 {
                    base[3] = 1.0;
                } else if rain.background == 3 {
                    for k in 0..4 {
                        ink[k] *= q[3];
                    }
                }
                for k in 0..4 {
                    q[k] = q[k] * (1.0 - amount) + (ink[k] + base[k] * (1.0 - ink[3])) * amount;
                }
            }
        }
    });
    0
}
static RAIN_PARAMETERS: Shared<[Parameter; 20]> = Shared([
    group(c"Glyphs", false),
    choice(c"glyphs", c"Glyphs", c"Runes\nOnes and Zeros\nText", 3, 0),
    number(c"size", c"Cell Size", 4.0, 400.0, 22.0, 1.0, Some(c" px"), None),
    number(c"width", c"Cell Width", 20.0, 300.0, 70.0, 1.0, Some(c" %"), None),
    number(c"weight", c"Line Weight", 2.0, 40.0, 9.0, 0.5, Some(c" %"), None),
    number(c"change", c"Change Rate", 0.0, 60.0, 6.0, 0.5, Some(c" /s"), None),
    group_end(),
    group(c"Streams", false),
    number(c"speed", c"Speed", 0.0, 200.0, 12.0, 0.5, Some(c" cells/s"), None),
    number(c"vary", c"Speed Variation", 0.0, 100.0, 60.0, 1.0, Some(c" %"), None),
    number(c"length", c"Trail Length", 1.0, 400.0, 14.0, 1.0, Some(c" cells"), None),
    number(c"density", c"Density", 1.0, 100.0, 70.0, 1.0, Some(c" %"), None),
    number(c"seed", c"Seed", 0.0, 100000.0, 1.0, 1.0, None, None),
    group_end(),
    group(c"Colour", false),
    color(c"colour", c"Colour", 0.2, 1.0, 0.4, 1.0),
    color(c"head", c"Head Colour", 0.85, 1.0, 0.9, 1.0),
    choice(c"background", c"Background", c"Over the Layer\nOn Black\nGlyphs Only\nInside the Layer", 4, 0),
    group_end(),
    number(c"amount", c"Amount", 0.0, 100.0, 100.0, 1.0, Some(c" %"), None),
]);

static RAIN_HELP: Shared<[*const c_char; 20]> = Shared([
    std::ptr::null(),
    c"What falls: sixteen runes, ones and zeros, or text".as_ptr(),
    c"How tall a glyph's cell is, in layer pixels".as_ptr(),
    c"How wide a cell is, as a share of its height".as_ptr(),
    c"How thick the glyphs' strokes are, as a share of the cell's height".as_ptr(),
    c"How many times a second a glyph turns into another".as_ptr(),
    std::ptr::null(),
    std::ptr::null(),
    c"How many cells a second the streams fall".as_ptr(),
    c"How much slower some streams fall than others".as_ptr(),
    c"How many cells long a stream's fading trail is; each time round it is a little longer or shorter".as_ptr(),
    c"How much of each column has a stream falling down it at any time".as_ptr(),
    c"Another set of streams".as_ptr(),
    std::ptr::null(),
    std::ptr::null(),
    c"The trails' colour".as_ptr(),
    c"The colour of the glyph leading each stream".as_ptr(),
    c"What the glyphs fall over: the layer, black, nothing, or nothing but only inside the layer, for a title made of falling code".as_ptr(),
    std::ptr::null(),
    c"How much of the rain replaces the picture".as_ptr(),
]);

// The same on the card, line for line: the glyph table as constants, the
// hashes in whole numbers, the same hair of give at every whole step.
const RAIN_SHADER: &str = concat!(
    "const float crParts[340]=float[340](",
    "1.,.5,.8,.085,0., 1.,.5,.4,.085,0., 1.,.5,.8,.085,0., 0.,.18,.55,.82,.55, 0.,.22,.42,.78,.42, 0.,.22,.68,.78,.68, 0.,.15,.55,.85,.55, 0.,.5,.2,.5,.9, 0.,.5,.22,.5,.86, 0.,.22,.38,.78,.7, 0.,.22,.7,.78,.38, 2.,.3,.3,.12,.09, 2.,.7,.78,.12,.09, 0.,.8,.15,.2,.92, 0.,.38,.1,.32,.92, 0.,.68,.1,.62,.92, 0.,.12,.4,.88,.4, 0.,.12,.66,.88,.66, 2.,.5,.52,.36,.38, 2.,.52,.54,.14,.15, 0.,.66,.4,.66,.68, 0.,.5,.15,.5,.85, 0.,.5,.15,.3,.3, 0.,.3,.85,.7,.85, 2.,.5,.5,.27,.35, 0.,.2,.15,.8,.15, 0.,.5,.15,.5,.85, 0.,.2,.18,.8,.18, 0.,.8,.18,.35,.85, 0.,.25,.2,.25,.85, 0.,.25,.2,.75,.2, 0.,.25,.52,.7,.52, 0.,.5,.45,.5,.85, 0.,.5,.45,.22,.15, 0.,.5,.45,.78,.15, 0.,.75,.18,.25,.18, 0.,.25,.18,.25,.82, 0.,.25,.82,.75,.82, 0.,.22,.2,.78,.2, 0.,.78,.2,.22,.8, 0.,.22,.8,.78,.8, 0.,.25,.15,.25,.85, 0.,.75,.15,.75,.85, 0.,.25,.5,.75,.5, 0.,.2,.3,.8,.3, 0.,.5,.12,.5,.88, 0.,.3,.7,.7,.7, 0.,.2,.2,.8,.2, 0.,.2,.5,.8,.5, 0.,.2,.8,.8,.8, 0.,.2,.85,.8,.85, 0.,.2,.85,.75,.15, 0.,.5,.15,.5,.6, 0.,.5,.6,.22,.86, 0.,.5,.6,.78,.86, 0.,.22,.2,.78,.2, 0.,.78,.2,.78,.8, 0.,.78,.8,.22,.8, 0.,.42,.2,.2,.82, 0.,.58,.2,.8,.82, 0.,.35,.15,.35,.85, 1.,.72,.5,.08,0., 0.,.7,.15,.7,.82, 0.,.7,.82,.25,.82, 1.,.3,.35,.08,0., 0.,.25,.85,.25,.2, 0.,.25,.2,.75,.2, 0.,.75,.2,.75,.85",
    ");",
    "const int crStarts[29]=int[29](",
    "0, 0, 1, 3, 4, 6, 8, 11, 14, 18, 21, 24, 25, 27, 29, 32, 35, 38, 41, 44, 47, 50, 52, 55, 58, 60, 62, 65, 68",
    ");",
    "uint crScramble(uint h){h^=h>>16u;h*=0x7feb352du;h^=h>>15u;h*=0x846ca68bu;h^=h>>16u;return h;}",
    "float crHash(int a,int b,uint seed,uint which){uint h=crScramble(uint(a)*0x9E3779B1u^",
    "crScramble(uint(b)*0x85EBCA6Bu+which*0x27D4EB2Fu)^crScramble(seed+0x165667B1u));return float(h>>8u)/16777216.;}",
    "int crWhole(float v){return int(v<0.?-floor(-v+.5):floor(v+.5));}",
    "float crCover(int g,float X,float Y,float w,float h,float thick){float nearest=1e9;",
    "for(int i=crStarts[g];i<crStarts[g+1];++i){int at=i*5;float kind=crParts[at];",
    "float px=crParts[at+1]*w,py=crParts[at+2]*h;float ox=X-px,oy=Y-py;float d;",
    "if(kind<.5){float dx=crParts[at+3]*w-px,dy=crParts[at+4]*h-py;float inv=1./max(1e-6,dx*dx+dy*dy);",
    "float t=clamp((ox*dx+oy*dy)*inv,0.,1.);float ex=ox-dx*t,ey=oy-dy*t;d=sqrt(ex*ex+ey*ey)-thick;}",
    "else if(kind<1.5){d=sqrt(ox*ox+oy*oy)-crParts[at+3]*h;}",
    "else{float rx=max(.5,crParts[at+3]*w),ry=max(.5,crParts[at+4]*h);float qx=ox/rx,qy=oy/ry;",
    "float k=sqrt(qx*qx+qy*qy);float gx=qx/rx,gy=qy/ry;float slope=sqrt(gx*gx+gy*gy);",
    "d=abs(k>1e-6&&slope>1e-9?(k-1.)*k/slope:-min(rx,ry))-thick;}",
    "nearest=min(nearest,d);}",
    "return clamp(.5-nearest,0.,1.);}",
    "vec4 wavyEffect(vec4 v,vec2 p,vec2 s){",
    "float amount=clamp(values[19]/100.,0.,1.);if(amount<=0.)return v;",
    "vec4 box=wavyBox;if(!(box.z>0.&&box.w>0.))box=vec4(0.,0.,s);",
    "float scale=wavyScale>0.?wavyScale:1.;int glyphs=clamp(crWhole(values[0]),0,2);",
    "float cellH=max(2.,clamp(values[1],4.,400.)*scale);float cellW=max(1.,cellH*clamp(values[2],20.,300.)/100.);",
    "float weight=clamp(values[3]/100.,.02,.4);float thick=max(.25,weight*cellH*.5);",
    "float change=clamp(values[4],0.,60.);float speed=clamp(values[5],0.,200.);float vary=clamp(values[6]/100.,0.,1.);",
    "int len=clamp(crWhole(values[7]),1,400);float density=clamp(values[8]/100.,.01,1.);",
    "uint seed=uint(max(0,crWhole(values[9])));",
    "vec4 colour=clamp(vec4(values[10],values[11],values[12],values[13]),0.,1.);",
    "vec4 head=clamp(vec4(values[14],values[15],values[16],values[17]),0.,1.);",
    "int background=clamp(crWhole(values[18]),0,3);float t=wavySeconds;",
    "int rows=int(box.w/cellH+1e-3)+1;int most=int(float(len)*1.4+.5)+1;",
    "int cycle=max(rows+most+1,int(2.*float(rows+most)/density+1e-3));",
    "int first=glyphs==0?12:glyphs==1?10:1;int count=glyphs==0?16:glyphs==1?2:9;",
    "vec4 pre=vec4(v.rgb*v.a,v.a);vec4 ink=vec4(0.);",
    "float dx=p.x-box.x,dy=p.y-box.y,ax=p.x-(box.x+box.z*.5);",
    "if(dx>=0.&&dx<box.z&&dy>=0.&&dy<box.w){",
    "int column=int(floor(ax/cellW+.5+1e-4)),line=int(floor(dy/cellH+1e-4));",
    "float bright=0.;bool leading=false;",
    "for(int slot=0;slot<2;++slot){float sp=speed*(1.-vary*crHash(column,slot,seed,1u));",
    "float pos=t*sp+crHash(column,slot,seed,2u)*float(cycle);int tick=int(floor(pos+.001));",
    "int lap=tick>=0?tick/cycle:-((-tick+cycle-1)/cycle);int at=tick-lap*cycle;",
    "int trail=max(1,int(float(len)*(.6+.8*crHash(column,lap*2+slot,seed,3u))+.5));int behind=at-line;",
    "if(behind>=0&&behind<trail){bright=max(bright,1.-float(behind)/float(trail));if(behind==0)leading=true;}}",
    "if(bright>0.){int turn=int(floor(t*change+crHash(column,line,seed,4u)+.001));",
    "int g=first+min(count-1,int(crHash(column*1031+line,turn,seed,5u)*float(count)));",
    "float cover=crCover(g,ax-(float(column)-.5)*cellW,dy-float(line)*cellH,cellW,cellH,thick);",
    "vec4 c=leading?head:colour;float a=c.a*bright*cover;ink=vec4(c.rgb*a,a);}}",
    "if(background==0&&ink.a<=0.)return v;",
    "vec4 base=vec4(0.);if(background==0)base=pre;else if(background==1)base=vec4(0.,0.,0.,1.);",
    "else if(background==3)ink*=pre.a;",
    "vec4 d=pre*(1.-amount)+(ink+base*(1.-ink.a))*amount;",
    "return d.a>0.?vec4(d.rgb/d.a,d.a):vec4(0.);}",
    "\0"
);


// ---- Magic Circle ----------------------------------------------------------------------
// A spell circle drawn round a point, the kind that opens under a singer's
// feet or behind a hero as the chorus hits: a rim of two lines with a band of
// runes between them, ticks inside it like a dial's, and a star of straight
// lines in a ring of its own, with a ring through the star's inner corners.
// The runes and ticks turn one way and the star its own; Draw On traces the
// circle in, the rim first and the star last, each part round from the top;
// the runes can change into others as they go. Lines of one colour with a
// soft glow, over the layer, on black, on their own, or only inside the
// layer. Pixel by pixel, the same on the card.
const MC_CENTRE: usize = 0;
const MC_RADIUS: usize = 2;
const MC_ROTATION: usize = 3;
const MC_SPIN: usize = 4;
const MC_WIDTH: usize = 5;
const MC_BAND: usize = 6;
const MC_RUNES: usize = 7;
const MC_RUNE_SIZE: usize = 8;
const MC_CHANGE: usize = 9;
const MC_SEED: usize = 10;
const MC_TICKS: usize = 11;
const MC_POINTS: usize = 12;
const MC_STEP: usize = 13;
const MC_STAR_SIZE: usize = 14;
const MC_STAR_SPIN: usize = 15;
const MC_COLOUR: usize = 16;
const MC_GLOW: usize = MC_COLOUR + 4;
const MC_GLOW_SIZE: usize = MC_GLOW + 1;
const MC_DRAW_ON: usize = MC_GLOW_SIZE + 1;
const MC_BACKGROUND: usize = MC_DRAW_ON + 1;
const MC_AMOUNT: usize = MC_BACKGROUND + 1;
// The controls, counted as Effect Setting lists them (a group and its end count).
const MCP_RUNE_SIZE: i32 = 8;
const MCP_CHANGE: i32 = 9;
const MCP_SEED: i32 = 10;
const MCP_GLOW_SIZE: i32 = 22;
const CIRCLE_TAU: f32 = 6.28318531;
const CIRCLE_PI: f32 = 3.14159265;
unsafe extern "C" fn circle_inert(v: *const f32, n: i32) -> i32 {
    i32::from(clamp(value(values(v, n), MC_AMOUNT, 100.0), 0.0, 100.0) <= 0.0)
}
unsafe extern "C" fn circle_varies(v: *const f32, n: i32) -> i32 {
    let v = values(v, n);
    i32::from(
        value(v, MC_SPIN, 20.0) != 0.0
            || value(v, MC_STAR_SPIN, -10.0) != 0.0
            || (value(v, MC_CHANGE, 0.0) > 0.0 && rain_whole(value(v, MC_RUNES, 24.0)) > 0),
    )
}
unsafe extern "C" fn circle_controls(v: *const f32, n: i32, parameter: i32) -> u32 {
    let v = values(v, n);
    let runes = rain_whole(value(v, MC_RUNES, 24.0)) > 0;
    if !runes && (parameter == MCP_RUNE_SIZE || parameter == MCP_CHANGE || parameter == MCP_SEED) {
        return WFX_CONTROL_DIMMED;
    }
    if parameter == MCP_GLOW_SIZE && value(v, MC_GLOW, 80.0) <= 0.0 {
        return WFX_CONTROL_DIMMED;
    }
    0
}
/// Where a part turning at `spin` degrees a second from `rotation` stands at
/// `t`, in turns. Rotation is taken round to one turn first, so a big one
/// costs no precision.
fn circle_turn(rotation: f32, spin: f32, t: f32) -> f32 {
    let turn = (rotation - 360.0 * (rotation / 360.0).floor()) / 360.0 + spin * t / 360.0;
    turn - turn.floor()
}
/// Everything a frame of the circle needs, worked out in floats exactly as the
/// shader works it out, and the distance from a pixel to its nearest line.
struct CircleSetup {
    cx: f32,
    cy: f32,
    radius: f32,
    line_half: f32,
    rim_b: f32,
    rune_w: f32,
    rune_h: f32,
    rune_top: f32,
    thick: f32,
    tick_short: f32,
    tick_long: f32,
    star_r: f32,
    inner_r: f32,
    outer_turn: f32,
    t: f32,
    change: f32,
    glow: f32,
    glow_size: f32,
    outer: f32,
    draw_on: f32,
    colour: [f32; 4],
    star_x: [f32; 16],
    star_y: [f32; 16],
    runes: i32,
    ticks: i32,
    points: i32,
    skip_by: i32,
    background: i32,
    seed: u32,
}
impl CircleSetup {
    fn new(v: &[f32], context: &Context, width: i32, height: i32) -> CircleSetup {
        let place = raster_place(context, width, height);
        let (mut bx, mut by, mut bw, mut bh) = (context.box_x, context.box_y, context.box_width, context.box_height);
        if !(bw > 0.0 && bh > 0.0) {
            bx = 0.0;
            by = 0.0;
            bw = f64::from(place.width);
            bh = f64::from(place.height);
        }
        let scale = if context.scale > 0.0 { context.scale as f32 } else { 1.0 };
        let cx = bx as f32 + bw as f32 * (value(v, MC_CENTRE, 50.0) / 100.0);
        let cy = by as f32 + bh as f32 * (value(v, MC_CENTRE + 1, 50.0) / 100.0);
        let radius = clamp(value(v, MC_RADIUS, 240.0), 4.0, 4000.0) * scale;
        let line_half = max(0.25f32, clamp(value(v, MC_WIDTH, 2.5), 0.5, 40.0) * scale * 0.5);
        let band = clamp(value(v, MC_BAND, 16.0), 4.0, 40.0) / 100.0;
        let rim_b = radius * (1.0 - band);
        let band_h = radius - rim_b;
        let runes = clamp(rain_whole(value(v, MC_RUNES, 24.0)), 0, 120);
        let rune_h = band_h * (clamp(value(v, MC_RUNE_SIZE, 70.0), 10.0, 100.0) / 100.0);
        let mut rune_w = rune_h * 0.7;
        if runes > 0 {
            rune_w = min(rune_w, CIRCLE_TAU * ((radius + rim_b) * 0.5) / runes as f32 * 0.8);
        }
        let rune_top = (band_h - rune_h) * 0.5;
        let thick = max(0.25f32, min(line_half, rune_h * 0.1));
        let points = clamp(rain_whole(value(v, MC_POINTS, 6.0)), 3, 16);
        let skip_by = min(clamp(rain_whole(value(v, MC_STEP, 2.0)), 1, 8), points / 2);
        let star_r = radius * (clamp(value(v, MC_STAR_SIZE, 66.0), 10.0, 95.0) / 100.0);
        // The ring through the star's inner corners: none when every line runs
        // through the middle.
        let inner_r = if 2 * skip_by < points {
            star_r * (CIRCLE_PI * skip_by as f32 / points as f32).cos() / (CIRCLE_PI * (skip_by - 1) as f32 / points as f32).cos()
        } else {
            0.0
        };
        let t = context.seconds as f32;
        let rotation = value(v, MC_ROTATION, 0.0);
        let outer_turn = circle_turn(rotation, clamp(value(v, MC_SPIN, 20.0), -1440.0, 1440.0), t);
        let star_turn = circle_turn(rotation, clamp(value(v, MC_STAR_SPIN, -10.0), -1440.0, 1440.0), t);
        let glow = clamp(value(v, MC_GLOW, 80.0), 0.0, 400.0) / 100.0;
        let glow_size = clamp(value(v, MC_GLOW_SIZE, 10.0), 0.0, 200.0) * scale;
        // Past seven glow sizes the glow is less than a level of eight bits.
        let reach = if glow > 0.0 && glow_size > 0.0 { glow_size * 7.0 } else { 0.0 };
        let cyan = [0.45f32, 0.85, 1.0, 1.0];
        let mut colour = [0.0f32; 4];
        for k in 0..4 {
            colour[k] = clamp(value(v, MC_COLOUR + k, cyan[k]), 0.0, 1.0);
        }
        let (mut star_x, mut star_y) = ([0.0f32; 16], [0.0f32; 16]);
        for j in 0..points as usize {
            let th = CIRCLE_TAU * (star_turn + j as f32 / points as f32);
            star_x[j] = th.sin() * star_r;
            star_y[j] = -th.cos() * star_r;
        }
        CircleSetup {
            cx,
            cy,
            radius,
            line_half,
            rim_b,
            rune_w,
            rune_h,
            rune_top,
            thick,
            tick_short: band_h * 0.3,
            tick_long: band_h * 0.6,
            star_r,
            inner_r,
            outer_turn,
            t,
            change: clamp(value(v, MC_CHANGE, 0.0), 0.0, 30.0),
            glow,
            glow_size,
            outer: radius + line_half + reach + 1.0,
            draw_on: clamp(value(v, MC_DRAW_ON, 100.0), 0.0, 100.0) / 100.0,
            colour,
            star_x,
            star_y,
            runes,
            ticks: clamp(rain_whole(value(v, MC_TICKS, 60.0)), 0, 360),
            points,
            skip_by,
            background: clamp(rain_whole(value(v, MC_BACKGROUND, 0.0)), 0, 3),
            seed: max(0, rain_whole(value(v, MC_SEED, 1.0))) as u32,
        }
    }
    /// A part's distance `d` where Draw On has traced from `lo` to `hi` of the
    /// way: round from the top as far as the part has got, none of it before,
    /// all of it after. Cut square where the tracing has got to and where it
    /// started, measured whichever way round is nearer; as the gap between the
    /// two closes under a pixel the cuts close with it, so a part all but traced
    /// shows no seam at the top to wink out at the end -- nor one where a card
    /// works its fraction out a hair short of whole.
    fn shown(&self, d: f32, lo: f32, hi: f32, around: f32, r: f32) -> f32 {
        let p = clamp((self.draw_on - lo) / (hi - lo), 0.0, 1.0);
        if p >= 1.0 {
            return d;
        }
        if p <= 0.0 {
            return 1e9;
        }
        let arc = CIRCLE_TAU * max(r, 0.5);
        let cap = if around <= p { -min(around, p - around) } else { min(around - p, 1.0 - around) };
        max(d, cap * arc - 0.5 * (1.0 - min((1.0 - p) * arc, 1.0)))
    }
    /// How far the pixel (dx, dy) from the middle is from the nearest line, in
    /// pixels, less than 0 inside one; 1e9 with nothing near.
    #[inline(always)]
    fn nearest(&self, dx: f32, dy: f32, shapes: &GlyphPixels) -> f32 {
        let r = (dx * dx + dy * dy).sqrt();
        if r > self.outer {
            return 1e9;
        }
        // Round from the top, clockwise, in turns.
        let mut around = if r > 0.0 { dx.atan2(-dy) / CIRCLE_TAU } else { 0.0 };
        if around < 0.0 {
            around += 1.0;
        }
        let mut best = 1e9f32;
        best = min(best, self.shown((r - self.radius).abs() - self.line_half, 0.0, 0.35, around, r));
        best = min(best, self.shown((r - self.rim_b).abs() - self.line_half * 0.6, 0.1, 0.45, around, r));
        if self.runes > 0 && r >= self.rim_b && r <= self.radius {
            // The runes of the pixel's cell and of the cells either side, standing
            // with their tops to the rim: the nearest ink can be a neighbour's, and
            // a rune's glow must not stop at the line between two cells. (Past the
            // band a rim line is always nearer than any rune.)
            let mut s = (around - self.outer_turn) * self.runes as f32;
            if s < 0.0 {
                s += self.runes as f32;
            }
            // On purpose: kept inside the runes, where a NaN would index outside them in the C++.
            let cell = clamp(min(self.runes - 1, trunc_i32(s.floor())), 0, self.runes - 1);
            let f = s - cell as f32;
            let arc = CIRCLE_TAU * r / self.runes as f32;
            let y = self.radius - r - self.rune_top;
            let mut rune = 1e9f32;
            for side in -1..=1 {
                let mut which = cell + side;
                if which < 0 {
                    which += self.runes;
                }
                if which >= self.runes {
                    which -= self.runes;
                }
                let x = (f - side as f32 - 0.5) * arc + self.rune_w * 0.5;
                let mut turn = 0;
                if self.change > 0.0 {
                    turn = trunc_i32((self.t * self.change + rain_hash(which, 0, self.seed, 4) + 0.001).floor());
                }
                let glyph = CODE_FIRST + min(CODE_COUNT - 1, trunc_i32(rain_hash(which, turn, self.seed, 5) * CODE_COUNT as f32));
                rune = min(rune, shapes.distance(glyph, x, y));
            }
            best = min(best, self.shown(rune, 0.2, 0.6, around, r));
        }
        if self.ticks > 0 {
            // The ticks either side, every fifth one longer: a long tick can be
            // nearer than the short one beside it, so both are asked.
            let s = (around - self.outer_turn) * self.ticks as f32;
            let first = s.floor();
            let mut tick = 1e9f32;
            for side in 0..2 {
                let j = first + side as f32;
                let off = (s - j) / self.ticks as f32 * CIRCLE_TAU;
                let mut index = trunc_i32(j);
                if index >= self.ticks {
                    index -= self.ticks;
                }
                if index < 0 {
                    index += self.ticks;
                }
                let len = if self.ticks >= 10 && index - index / 5 * 5 == 0 { self.tick_long } else { self.tick_short };
                let along = r * off.cos();
                let across = (r * off.sin()).abs();
                let lo = self.rim_b - len;
                let hi = self.rim_b;
                let beyond = max(max(lo - along, along - hi), 0.0);
                tick = min(tick, (beyond * beyond + across * across).sqrt());
            }
            best = min(best, self.shown(tick - self.line_half * 0.6, 0.25, 0.65, around, r));
        }
        best = min(best, self.shown((r - self.star_r).abs() - self.line_half, 0.35, 0.75, around, r));
        // Every line of the star lies inside its ring: a pixel past the ring by
        // more than what is nearest already cannot be nearer the star.
        if !(r - self.star_r - self.line_half * 0.8 >= best) {
            let mut line = 1e9f32;
            for j in 0..self.points as usize {
                let mut k = j + self.skip_by as usize;
                if k >= self.points as usize {
                    k -= self.points as usize;
                }
                let ax = self.star_x[j];
                let ay = self.star_y[j];
                let ex = self.star_x[k] - ax;
                let ey = self.star_y[k] - ay;
                let ox = dx - ax;
                let oy = dy - ay;
                let u = clamp((ox * ex + oy * ey) / max(1e-6f32, ex * ex + ey * ey), 0.0, 1.0);
                let qx = ox - ex * u;
                let qy = oy - ey * u;
                line = min(line, (qx * qx + qy * qy).sqrt());
            }
            best = min(best, self.shown(line - self.line_half * 0.8, 0.5, 0.9, around, r));
        }
        if self.inner_r > self.line_half * 2.0 {
            best = min(best, self.shown((r - self.inner_r).abs() - self.line_half * 0.6, 0.6, 1.0, around, r));
        }
        best
    }
    /// How much ink a pixel that far from the nearest line gets: the line itself
    /// and its glow.
    fn ink(&self, d: f32) -> f32 {
        if d >= 1e8 {
            return 0.0;
        }
        let line = clamp(0.5 - d, 0.0, 1.0);
        if self.glow <= 0.0 || self.glow_size <= 0.0 {
            return line;
        }
        let g = self.glow * (-max(d, 0.0) / self.glow_size).exp();
        min(1.0, line + g * (1.0 - line))
    }
}
unsafe extern "C" fn circle_process(
    pixels: *mut c_void,
    width: i32,
    height: i32,
    stride: i32,
    v: *const f32,
    n: i32,
    context: *const Context,
) -> i32 {
    let Some((v, context)) = begin(v, n, context) else { return 1 };
    let amount = clamp(value(v, MC_AMOUNT, 100.0) / 100.0, 0.0, 1.0);
    if amount <= 0.0 || width <= 0 || height <= 0 {
        return 0;
    }
    let circle = CircleSetup::new(v, &context, width, height);
    let place = raster_place(&context, width, height);
    let mut shapes = GlyphPixels::new();
    shapes.make(circle.rune_w, circle.rune_h, 0.1);
    shapes.half = circle.thick;
    let (circle, shapes) = (&circle, &shapes);
    each_row(Pixels::new(pixels, stride), width, height, &context, #[inline(always)] |y, p| {
        let dy = (place.y + y) as f32 + 0.5 - circle.cy;
        // A row the circle and its glow do not reach.
        let untouched = dy.abs() > circle.outer;
        if untouched && circle.background == 0 {
            return;
        }
        for (x, q) in p.chunks_exact_mut(4).enumerate() {
            let dx = (place.x + x as i32) as f32 + 0.5 - circle.cx;
            let a = if untouched { 0.0 } else { circle.colour[3] * circle.ink(circle.nearest(dx, dy, shapes)) };
            let mut ink = [circle.colour[0] * a, circle.colour[1] * a, circle.colour[2] * a, a];
            if circle.background == 0 && ink[3] <= 0.0 {
                continue;
            }
            // The circle over the layer, on black, on its own, or on its own only
            // where the layer is.
            let mut base = [0.0f32; 4];
            if circle.background == 0 {
                base.copy_from_slice(q);
            } else if circle.background == 1 {
                base[3] = 1.0;
            } else if circle.background == 3 {
                for k in 0..4 {
                    ink[k] *= q[3];
                }
            }
            for k in 0..4 {
                q[k] = q[k] * (1.0 - amount) + (ink[k] + base[k] * (1.0 - ink[3])) * amount;
            }
        }
    });
    0
}
static CIRCLE_PARAMETERS: Shared<[Parameter; 27]> = Shared([
    point(c"center", c"Centre", 50.0, 50.0, None),
    number(c"radius", c"Radius", 4.0, 4000.0, 240.0, 1.0, Some(c" px"), None),
    angle(c"rotation", c"Rotation", 0.0, None),
    number(c"spin", c"Spin", -1440.0, 1440.0, 20.0, 1.0, Some(c"°/s"), None),
    number(c"width", c"Line Width", 0.5, 40.0, 2.5, 0.1, Some(c" px"), None),
    group(c"Rim", false),
    number(c"band", c"Band", 4.0, 40.0, 16.0, 0.5, Some(c" %"), None),
    number(c"runes", c"Runes", 0.0, 120.0, 24.0, 1.0, None, None),
    number(c"runeSize", c"Rune Size", 10.0, 100.0, 70.0, 1.0, Some(c" %"), None),
    number(c"change", c"Change Rate", 0.0, 30.0, 0.0, 0.5, Some(c" /s"), None),
    number(c"seed", c"Seed", 0.0, 100000.0, 1.0, 1.0, None, None),
    number(c"ticks", c"Ticks", 0.0, 360.0, 60.0, 1.0, None, None),
    group_end(),
    group(c"Star", false),
    number(c"points", c"Points", 3.0, 16.0, 6.0, 1.0, None, None),
    number(c"step", c"Step", 1.0, 8.0, 2.0, 1.0, None, None),
    number(c"starSize", c"Star Size", 10.0, 95.0, 66.0, 1.0, Some(c" %"), None),
    number(c"starSpin", c"Star Spin", -1440.0, 1440.0, -10.0, 1.0, Some(c"°/s"), None),
    group_end(),
    group(c"Look", false),
    color(c"color", c"Colour", 0.45, 0.85, 1.0, 1.0),
    number(c"glow", c"Glow", 0.0, 400.0, 80.0, 1.0, Some(c" %"), None),
    number(c"glowSize", c"Glow Size", 0.0, 200.0, 10.0, 0.5, Some(c" px"), None),
    number(c"drawOn", c"Draw On", 0.0, 100.0, 100.0, 0.1, Some(c" %"), None),
    choice(c"background", c"Background", c"Over the Layer\nOn Black\nCircle Only\nInside the Layer", 4, 0),
    group_end(),
    number(c"amount", c"Amount", 0.0, 100.0, 100.0, 1.0, Some(c" %"), None),
]);

static CIRCLE_HELP: Shared<[*const c_char; 27]> = Shared([
    c"The circle's middle (Pick it in the viewer)".as_ptr(),
    c"How far the outer rim is from the middle, in layer pixels".as_ptr(),
    c"How the runes, ticks and star are turned".as_ptr(),
    c"How fast the runes and ticks turn by themselves, degrees a second".as_ptr(),
    c"How thick the circle's lines are, in layer pixels".as_ptr(),
    std::ptr::null(),
    c"How wide the band of runes between the rim's two lines is, as a share of the radius".as_ptr(),
    c"How many runes go round the band; 0 leaves it empty".as_ptr(),
    c"How tall a rune is, as a share of the band".as_ptr(),
    c"How many times a second each rune turns into another".as_ptr(),
    c"Other runes".as_ptr(),
    c"How many ticks go round inside the band, every fifth one longer; 0 for none".as_ptr(),
    std::ptr::null(),
    std::ptr::null(),
    c"How many corners the star has".as_ptr(),
    c"Which corner each line runs to: 1 draws a polygon, 2 a star, more a sharper one".as_ptr(),
    c"How far out the star's corners are, as a share of the radius".as_ptr(),
    c"How fast the star turns by itself, degrees a second: against the runes for a circle at work".as_ptr(),
    std::ptr::null(),
    std::ptr::null(),
    c"The lines' colour".as_ptr(),
    c"How bright the soft glow round the lines is".as_ptr(),
    c"How far the glow reaches, in layer pixels".as_ptr(),
    c"How much of the circle is drawn: key it from none to all to trace it in, the rim first and the star last".as_ptr(),
    c"What the circle is drawn over: the layer, black, nothing, or nothing but only inside the layer".as_ptr(),
    std::ptr::null(),
    c"How much of the circle replaces the picture".as_ptr(),
]);

// The same on the card, line for line: the glyph table as constants, the
// hashes in whole numbers, the star's corners worked out where they are used.
const CIRCLE_SHADER: &str = concat!(
    "const float mcParts[340]=float[340](",
    "1.,.5,.8,.085,0., 1.,.5,.4,.085,0., 1.,.5,.8,.085,0., 0.,.18,.55,.82,.55, 0.,.22,.42,.78,.42, 0.,.22,.68,.78,.68, 0.,.15,.55,.85,.55, 0.,.5,.2,.5,.9, 0.,.5,.22,.5,.86, 0.,.22,.38,.78,.7, 0.,.22,.7,.78,.38, 2.,.3,.3,.12,.09, 2.,.7,.78,.12,.09, 0.,.8,.15,.2,.92, 0.,.38,.1,.32,.92, 0.,.68,.1,.62,.92, 0.,.12,.4,.88,.4, 0.,.12,.66,.88,.66, 2.,.5,.52,.36,.38, 2.,.52,.54,.14,.15, 0.,.66,.4,.66,.68, 0.,.5,.15,.5,.85, 0.,.5,.15,.3,.3, 0.,.3,.85,.7,.85, 2.,.5,.5,.27,.35, 0.,.2,.15,.8,.15, 0.,.5,.15,.5,.85, 0.,.2,.18,.8,.18, 0.,.8,.18,.35,.85, 0.,.25,.2,.25,.85, 0.,.25,.2,.75,.2, 0.,.25,.52,.7,.52, 0.,.5,.45,.5,.85, 0.,.5,.45,.22,.15, 0.,.5,.45,.78,.15, 0.,.75,.18,.25,.18, 0.,.25,.18,.25,.82, 0.,.25,.82,.75,.82, 0.,.22,.2,.78,.2, 0.,.78,.2,.22,.8, 0.,.22,.8,.78,.8, 0.,.25,.15,.25,.85, 0.,.75,.15,.75,.85, 0.,.25,.5,.75,.5, 0.,.2,.3,.8,.3, 0.,.5,.12,.5,.88, 0.,.3,.7,.7,.7, 0.,.2,.2,.8,.2, 0.,.2,.5,.8,.5, 0.,.2,.8,.8,.8, 0.,.2,.85,.8,.85, 0.,.2,.85,.75,.15, 0.,.5,.15,.5,.6, 0.,.5,.6,.22,.86, 0.,.5,.6,.78,.86, 0.,.22,.2,.78,.2, 0.,.78,.2,.78,.8, 0.,.78,.8,.22,.8, 0.,.42,.2,.2,.82, 0.,.58,.2,.8,.82, 0.,.35,.15,.35,.85, 1.,.72,.5,.08,0., 0.,.7,.15,.7,.82, 0.,.7,.82,.25,.82, 1.,.3,.35,.08,0., 0.,.25,.85,.25,.2, 0.,.25,.2,.75,.2, 0.,.75,.2,.75,.85",
    ");",
    "const int mcStarts[29]=int[29](",
    "0, 0, 1, 3, 4, 6, 8, 11, 14, 18, 21, 24, 25, 27, 29, 32, 35, 38, 41, 44, 47, 50, 52, 55, 58, 60, 62, 65, 68",
    ");",
    "uint mcScramble(uint h){h^=h>>16u;h*=0x7feb352du;h^=h>>15u;h*=0x846ca68bu;h^=h>>16u;return h;}",
    "float mcHash(int a,int b,uint seed,uint which){uint h=mcScramble(uint(a)*0x9E3779B1u^",
    "mcScramble(uint(b)*0x85EBCA6Bu+which*0x27D4EB2Fu)^mcScramble(seed+0x165667B1u));return float(h>>8u)/16777216.;}",
    "int mcWhole(float v){return int(v<0.?-floor(-v+.5):floor(v+.5));}",
    "float mcTurn(float rotation,float spin,float t){float turn=mod(rotation,360.)/360.+spin*t/360.;",
    "return turn-floor(turn);}",
    "float mcGlyph(int g,float X,float Y,float w,float h,float thick){float nearest=1e9;",
    "for(int i=mcStarts[g];i<mcStarts[g+1];++i){int k=i*5;float kind=mcParts[k];",
    "float px=mcParts[k+1]*w,py=mcParts[k+2]*h;float ox=X-px,oy=Y-py;float d;",
    "if(kind<.5){float dx=mcParts[k+3]*w-px,dy=mcParts[k+4]*h-py;float inv=1./max(1e-6,dx*dx+dy*dy);",
    "float t=clamp((ox*dx+oy*dy)*inv,0.,1.);float ex=ox-dx*t,ey=oy-dy*t;d=sqrt(ex*ex+ey*ey)-thick;}",
    "else if(kind<1.5){d=sqrt(ox*ox+oy*oy)-mcParts[k+3]*h;}",
    "else{float rx=max(.5,mcParts[k+3]*w),ry=max(.5,mcParts[k+4]*h);float qx=ox/rx,qy=oy/ry;",
    "float q=sqrt(qx*qx+qy*qy);float gx=qx/rx,gy=qy/ry;float slope=sqrt(gx*gx+gy*gy);",
    "d=abs(q>1e-6&&slope>1e-9?(q-1.)*q/slope:-min(rx,ry))-thick;}",
    "nearest=min(nearest,d);}",
    "return nearest;}",
    "float mcShown(float d,float lo,float hi,float drawOn,float around,float r){",
    "float p=clamp((drawOn-lo)/(hi-lo),0.,1.);if(p>=1.)return d;if(p<=0.)return 1e9;",
    "float arc=6.28318531*max(r,.5);float cap=around<=p?-min(around,p-around):min(around-p,1.-around);",
    "return max(d,cap*arc-.5*(1.-min((1.-p)*arc,1.)));}",
    "vec4 wavyEffect(vec4 v,vec2 p,vec2 s){",
    "float amount=clamp(values[24]/100.,0.,1.);if(amount<=0.)return v;",
    "vec4 box=wavyBox;if(!(box.z>0.&&box.w>0.))box=vec4(0.,0.,s);float scale=wavyScale>0.?wavyScale:1.;",
    "float cx=box.x+box.z*(values[0]/100.),cy=box.y+box.w*(values[1]/100.);",
    "float radius=clamp(values[2],4.,4000.)*scale;float lineHalf=max(.25,clamp(values[5],.5,40.)*scale*.5);",
    "float band=clamp(values[6],4.,40.)/100.;float rimB=radius*(1.-band);float bandH=radius-rimB;",
    "int runes=clamp(mcWhole(values[7]),0,120);float runeH=bandH*(clamp(values[8],10.,100.)/100.);",
    "float runeW=runeH*.7;if(runes>0)runeW=min(runeW,6.28318531*((radius+rimB)*.5)/float(runes)*.8);",
    "float runeTop=(bandH-runeH)*.5;float thick=max(.25,min(lineHalf,runeH*.1));",
    "float change=clamp(values[9],0.,30.);uint seed=uint(max(0,mcWhole(values[10])));",
    "int ticks=clamp(mcWhole(values[11]),0,360);float tickShort=bandH*.3,tickLong=bandH*.6;",
    "int points=clamp(mcWhole(values[12]),3,16);int skipBy=min(clamp(mcWhole(values[13]),1,8),points/2);",
    "float starR=radius*(clamp(values[14],10.,95.)/100.);",
    "float innerR=2*skipBy<points?starR*cos(3.14159265*float(skipBy)/float(points))/",
    "cos(3.14159265*float(skipBy-1)/float(points)):0.;",
    "float t=wavySeconds;float rotation=values[3];",
    "float outerTurn=mcTurn(rotation,clamp(values[4],-1440.,1440.),t);",
    "float starTurn=mcTurn(rotation,clamp(values[15],-1440.,1440.),t);",
    "vec4 colour=clamp(vec4(values[16],values[17],values[18],values[19]),0.,1.);",
    "float glow=clamp(values[20],0.,400.)/100.;float glowSize=clamp(values[21],0.,200.)*scale;",
    "float reach=glow>0.&&glowSize>0.?glowSize*7.:0.;float outer=radius+lineHalf+reach+1.;",
    "float drawOn=clamp(values[22],0.,100.)/100.;int background=clamp(mcWhole(values[23]),0,3);",
    "vec4 pre=vec4(v.rgb*v.a,v.a);vec4 ink=vec4(0.);float dx=p.x-cx,dy=p.y-cy;",
    "if(abs(dy)<=outer){float r=sqrt(dx*dx+dy*dy);",
    "if(r<=outer){float around=r>0.?atan(dx,-dy)/6.28318531:0.;if(around<0.)around+=1.;float best=1e9;",
    "best=min(best,mcShown(abs(r-radius)-lineHalf,0.,.35,drawOn,around,r));",
    "best=min(best,mcShown(abs(r-rimB)-lineHalf*.6,.1,.45,drawOn,around,r));",
    "if(runes>0&&r>=rimB&&r<=radius){float sr=(around-outerTurn)*float(runes);if(sr<0.)sr+=float(runes);",
    "int cell=min(runes-1,int(floor(sr)));float f=sr-float(cell),arc=6.28318531*r/float(runes);",
    "float Y=radius-r-runeTop;float rune=1e9;",
    "for(int side=-1;side<=1;++side){int which=cell+side;if(which<0)which+=runes;if(which>=runes)which-=runes;",
    "float X=(f-float(side)-.5)*arc+runeW*.5;int turn=0;",
    "if(change>0.)turn=int(floor(t*change+mcHash(which,0,seed,4u)+.001));",
    "int g=12+min(15,int(mcHash(which,turn,seed,5u)*16.));rune=min(rune,mcGlyph(g,X,Y,runeW,runeH,thick));}",
    "best=min(best,mcShown(rune,.2,.6,drawOn,around,r));}",
    "if(ticks>0){float st=(around-outerTurn)*float(ticks),first=floor(st);float tick=1e9;",
    "for(int side=0;side<2;++side){float j=first+float(side);",
    "float off=(st-j)/float(ticks)*6.28318531;int index=int(j);if(index>=ticks)index-=ticks;",
    "if(index<0)index+=ticks;float len=ticks>=10&&index-index/5*5==0?tickLong:tickShort;",
    "float along=r*cos(off),across=abs(r*sin(off));float lo=rimB-len,hi=rimB;",
    "float beyond=max(max(lo-along,along-hi),0.);tick=min(tick,sqrt(beyond*beyond+across*across));}",
    "best=min(best,mcShown(tick-lineHalf*.6,.25,.65,drawOn,around,r));}",
    "best=min(best,mcShown(abs(r-starR)-lineHalf,.35,.75,drawOn,around,r));",
    "float line=1e9;for(int j=0;j<points;++j){int k=j+skipBy;if(k>=points)k-=points;",
    "float a0=6.28318531*(starTurn+float(j)/float(points)),a1=6.28318531*(starTurn+float(k)/float(points));",
    "float ax=sin(a0)*starR,ay=-cos(a0)*starR,ex=sin(a1)*starR-ax,ey=-cos(a1)*starR-ay;",
    "float ox=dx-ax,oy=dy-ay;float u=clamp((ox*ex+oy*ey)/max(1e-6,ex*ex+ey*ey),0.,1.);",
    "float qx=ox-ex*u,qy=oy-ey*u;line=min(line,sqrt(qx*qx+qy*qy));}",
    "best=min(best,mcShown(line-lineHalf*.8,.5,.9,drawOn,around,r));",
    "if(innerR>lineHalf*2.)best=min(best,mcShown(abs(r-innerR)-lineHalf*.6,.6,1.,drawOn,around,r));",
    "if(best<1e8){float cover=clamp(.5-best,0.,1.);",
    "if(glow>0.&&glowSize>0.){float gl=glow*exp(-max(best,0.)/glowSize);cover=min(1.,cover+gl*(1.-cover));}",
    "float a=colour.a*cover;ink=vec4(colour.rgb*a,a);}}}",
    "if(background==0&&ink.a<=0.)return v;",
    "vec4 base=vec4(0.);if(background==0)base=pre;else if(background==1)base=vec4(0.,0.,0.,1.);",
    "else if(background==3)ink*=pre.a;",
    "vec4 d=pre*(1.-amount)+(ink+base*(1.-ink.a))*amount;",
    "return d.a>0.?vec4(d.rgb/d.a,d.a):vec4(0.);}",
    "\0"
);


// ---- Flood Fill -------------------------------------------------------------------------
// The region of like pixels joined to the Fill Point filled with a colour, the
// way a paint bucket fills a shape in line art. Like means within Tolerance of
// the pixel under the Fill Point: in colour and transparency together, or in
// transparency alone -- premultiplied, so every clear pixel is alike. Pixels
// join edge to edge, never corner to corner, so a line one pixel wide holds
// the fill in. Spread grows the region outward, under the soft edge of the
// lines round it, and Soften blurs its edge. Blend lays the fill over the
// layer, behind it where it is clear, tints the layer (the layer times the
// colour, so its shading stays), or leaves the fill alone.
const FF_POINT: usize = 0;
const FF_MATCH: usize = 2;
const FF_TOLERANCE: usize = FF_MATCH + 1;
const FF_SPREAD: usize = FF_TOLERANCE + 1;
const FF_SOFTEN: usize = FF_SPREAD + 1;
const FF_COLOUR: usize = FF_SOFTEN + 1;
const FF_OPACITY: usize = FF_COLOUR + 4;
const FF_BLEND: usize = FF_OPACITY + 1;
unsafe extern "C" fn flood_inert(v: *const f32, n: i32) -> i32 {
    let v = values(v, n);
    if lround(value(v, FF_BLEND, 0.0)) == 3 {
        return 0; // the fill alone: the layer goes
    }
    i32::from(clamp(divided(v, FF_OPACITY, 100.0, 100.0), 0.0, 1.0) <= 0.0 || clamp(value(v, FF_COLOUR + 3, 1.0), 0.0, 1.0) <= 0.0)
}
/// Doubles many workers write at once, each its own part.
#[derive(Clone, Copy)]
struct Shared64(*mut f64);
// SAFETY: each worker writes only the part it was given.
unsafe impl Sync for Shared64 {}
unsafe impl Send for Shared64 {}
impl Shared64 {
    unsafe fn at(&self, offset: usize) -> *mut f64 {
        self.0.add(offset)
    }
}
/// The pixels alike and joined to (sx, sy) set to 1 in `mask`, the rest 0, a
/// run along a row at a time.
unsafe fn flood_region(pixels: Pixels, width: i32, height: i32, sx: i32, sy: i32, alpha_only: bool, tolerance: f32, mask: &mut [f32]) {
    mask.fill(0.0);
    if sx < 0 || sy < 0 || sx >= width || sy >= height {
        return;
    }
    let w = width as usize;
    let mut seed = [0.0f32; 4];
    seed.copy_from_slice(&pixels.floats(sy, w * 4)[sx as usize * 4..sx as usize * 4 + 4]);
    let alike = |p: &[f32]| -> bool {
        if alpha_only {
            return (p[3] - seed[3]).abs() <= tolerance;
        }
        (p[0] - seed[0]).abs() <= tolerance && (p[1] - seed[1]).abs() <= tolerance && (p[2] - seed[2]).abs() <= tolerance && (p[3] - seed[3]).abs() <= tolerance
    };
    let mut waiting: Vec<(i32, i32)> = vec![(sx, sy)];
    while let Some((x, y)) = waiting.pop() {
        if mask[y as usize * w + x as usize] != 0.0 {
            continue;
        }
        let line = &*pixels.floats(y, w * 4);
        let m = y as usize * w;
        let (mut left, mut right) = (x, x);
        while left > 0 && mask[m + left as usize - 1] == 0.0 && alike(&line[(left as usize - 1) * 4..]) {
            left -= 1;
        }
        while right < width - 1 && mask[m + right as usize + 1] == 0.0 && alike(&line[(right as usize + 1) * 4..]) {
            right += 1;
        }
        for i in left..=right {
            mask[m + i as usize] = 1.0;
        }
        // One seed for each run of like pixels above and below the run just filled.
        for ny in [y - 1, y + 1] {
            if ny < 0 || ny >= height {
                continue;
            }
            let other = &*pixels.floats(ny, w * 4);
            let om = ny as usize * w;
            let mut in_run = false;
            for i in left..=right {
                let open = mask[om + i as usize] == 0.0 && alike(&other[i as usize * 4..]);
                if open && !in_run {
                    waiting.push((i, ny));
                }
                in_run = open;
            }
        }
    }
}
/// The squared distance from each of `count` samples to the nearest one at 0
/// along a line (`far` where there is none), the lower envelope of parabolas.
#[inline(always)]
fn squared_distances(f: &[f64], count: usize, d: &mut [f64], v: &mut [i32], z: &mut [f64]) {
    let mut k = 0usize;
    v[0] = 0;
    z[0] = -1e300;
    z[1] = 1e300;
    for q in 1..count {
        let qq = q as f64;
        let mut s = ((f[q] + qq * qq) - (f[v[k] as usize] + f64::from(v[k]) * f64::from(v[k]))) / (2.0 * qq - 2.0 * f64::from(v[k]));
        while s <= z[k] {
            k -= 1;
            s = ((f[q] + qq * qq) - (f[v[k] as usize] + f64::from(v[k]) * f64::from(v[k]))) / (2.0 * qq - 2.0 * f64::from(v[k]));
        }
        k += 1;
        v[k] = q as i32;
        z[k] = s;
        z[k + 1] = 1e300;
    }
    k = 0;
    for q in 0..count {
        while z[k + 1] < q as f64 {
            k += 1;
        }
        let dq = (q as i32 - v[k]) as f64;
        d[q] = dq * dq + f[v[k] as usize];
    }
}
/// The region grown by `spread` pixels: full within it, fading over the pixel past it.
unsafe fn flood_spread(mask: &mut [f32], width: i32, height: i32, spread: f64, context: &Context) {
    const NONE: f64 = 1e20;
    let (w, h) = (width as usize, height as usize);
    let mut squared = vec![0.0f64; w * h];
    let out = Shared64(squared.as_mut_ptr());
    let read: &[f32] = mask;
    for_rows(context, height, #[inline(always)] |begin, end| {
        let mut f = vec![0.0f64; w];
        let mut z = vec![0.0f64; w + 2];
        let mut v = vec![0i32; w + 1];
        for y in begin..end {
            let m = &read[y as usize * w..y as usize * w + w];
            for x in 0..w {
                f[x] = if m[x] > 0.0 { 0.0 } else { NONE };
            }
            // SAFETY: row y of `squared`, this worker's alone.
            let d = unsafe { std::slice::from_raw_parts_mut(out.at(y as usize * w), w) };
            squared_distances(&f, w, d, &mut v, &mut z);
        }
    });
    let squared = &squared;
    let into = Shared32(mask.as_mut_ptr());
    for_rows(context, width, #[inline(always)] |begin, end| {
        let mut f = vec![0.0f64; h];
        let mut d = vec![0.0f64; h];
        let mut z = vec![0.0f64; h + 2];
        let mut v = vec![0i32; h + 1];
        for x in begin..end {
            for y in 0..h {
                f[y] = squared[y * w + x as usize];
            }
            squared_distances(&f, h, &mut d, &mut v, &mut z);
            for y in 0..h {
                // SAFETY: column x of the mask, this worker's alone.
                unsafe { *into.at(y * w + x as usize) = clamp(spread + 1.0 - d[y].sqrt(), 0.0, 1.0) as f32 };
            }
        }
    });
}
/// Three box blurs of `radius` along the rows, then down the columns, clear beyond the raster.
unsafe fn flood_soften(mask: &mut [f32], width: i32, height: i32, radius: i32, context: &Context) {
    if radius <= 0 {
        return;
    }
    let (w, h) = (width as usize, height as usize);
    let across = 1.0 / f64::from(2 * radius + 1);
    let into = Shared32(mask.as_mut_ptr());
    for_rows(context, height, #[inline(always)] |begin, end| {
        let mut prefix = vec![0.0f64; w + 1];
        let mut line = vec![0.0f32; w];
        for y in begin..end {
            // SAFETY: row y of the mask, this worker's alone.
            let r = unsafe { std::slice::from_raw_parts_mut(into.at(y as usize * w), w) };
            for _pass in 0..3 {
                prefix[0] = 0.0;
                for x in 0..w {
                    prefix[x + 1] = prefix[x] + f64::from(r[x]);
                }
                for x in 0..w as i32 {
                    let a = max(x - radius, 0);
                    let b = min(x + radius, width - 1);
                    line[x as usize] = ((prefix[b as usize + 1] - prefix[a as usize]) * across) as f32;
                }
                r.copy_from_slice(&line);
            }
        }
    });
    for_rows(context, width, #[inline(always)] |begin, end| {
        let mut prefix = vec![0.0f64; h + 1];
        let mut line = vec![0.0f32; h];
        for x in begin..end {
            for _pass in 0..3 {
                prefix[0] = 0.0;
                for y in 0..h {
                    // SAFETY: column x of the mask, this worker's alone.
                    prefix[y + 1] = prefix[y] + f64::from(unsafe { *into.at(y * w + x as usize) });
                }
                for y in 0..h as i32 {
                    let a = max(y - radius, 0);
                    let b = min(y + radius, height - 1);
                    line[y as usize] = ((prefix[b as usize + 1] - prefix[a as usize]) * across) as f32;
                }
                for y in 0..h {
                    // SAFETY: column x of the mask, this worker's alone.
                    unsafe { *into.at(y * w + x as usize) = line[y] };
                }
            }
        }
    });
}
/// Past the layer itself, which it takes all of: as far as the region is spread
/// and its edge softened.
unsafe extern "C" fn flood_reads(v: *const f32, n: i32, _scale: f64, _: *const Context) -> f64 {
    let v = values(v, n);
    let (spread, soften) = (clamp(value(v, FF_SPREAD, 0.0), 0.0, 100.0), clamp(value(v, FF_SOFTEN, 0.0), 0.0, 200.0));
    f64::from(spread) + 1.5 * f64::from(soften) + 2.0
}
unsafe extern "C" fn flood_process(
    pixels: *mut c_void,
    width: i32,
    height: i32,
    stride: i32,
    v: *const f32,
    n: i32,
    context: *const Context,
) -> i32 {
    let Some((v, context)) = begin(v, n, context) else { return 1 };
    if width <= 0 || height <= 0 || flood_inert(v.as_ptr(), n) != 0 {
        return 0;
    }
    let scale = if context.scale > 0.0 { context.scale } else { 1.0 };
    let place = raster_place(&context, width, height);
    let (mut bx, mut by, mut bw, mut bh) = (context.box_x, context.box_y, context.box_width, context.box_height);
    if !(bw > 0.0 && bh > 0.0) {
        bx = 0.0;
        by = 0.0;
        bw = f64::from(place.width);
        bh = f64::from(place.height);
    }
    let px = bx + f64::from(value(v, FF_POINT, 50.0)) / 100.0 * bw - f64::from(place.x);
    let py = by + f64::from(value(v, FF_POINT + 1, 50.0)) / 100.0 * bh - f64::from(place.y);
    let alpha_only = lround(value(v, FF_MATCH, 0.0)) == 1;
    let tolerance = clamp(divided(v, FF_TOLERANCE, 10.0, 100.0), 0.0, 1.0);
    let spread = clamp(f64::from(value(v, FF_SPREAD, 0.0)), 0.0, 100.0) * scale;
    let soften = clamp(f64::from(value(v, FF_SOFTEN, 0.0)), 0.0, 200.0) * scale;
    let colour = [
        clamp(value(v, FF_COLOUR, 0.35), 0.0, 1.0),
        clamp(value(v, FF_COLOUR + 1, 0.6), 0.0, 1.0),
        clamp(value(v, FF_COLOUR + 2, 1.0), 0.0, 1.0),
        clamp(value(v, FF_COLOUR + 3, 1.0), 0.0, 1.0),
    ];
    let strength = clamp(divided(v, FF_OPACITY, 100.0, 100.0), 0.0, 1.0) * colour[3];
    let blend = clamp(lround(value(v, FF_BLEND, 0.0)), 0, 3);
    let (w, h) = (width as usize, height as usize);
    let mut kept = Scratch::new(w * h);
    let mask = std::slice::from_raw_parts_mut(kept.as_mut_ptr(), w * h);
    let (fx, fy) = (px.floor(), py.floor());
    let inside = fx >= 0.0 && fy >= 0.0 && fx < f64::from(width) && fy < f64::from(height);
    let rows = Pixels::new(pixels, stride);
    flood_region(rows, width, height, if inside { trunc_f64_i32(fx) } else { -1 }, if inside { trunc_f64_i32(fy) } else { -1 }, alpha_only, tolerance, mask);
    if inside && spread > 0.0 {
        flood_spread(mask, width, height, spread, &context);
    }
    if inside && soften > 0.0 {
        // A Gaussian of soften / 2 as three box blurs.
        let sigma = soften * 0.5;
        let ideal = (4.0 * sigma * sigma + 1.0).sqrt();
        flood_soften(mask, width, height, if sigma <= 0.3 { 0 } else { max(1, trunc_f64_i32(((ideal - 1.0) * 0.5 + 0.5).floor())) }, &context);
    }
    let mask: &[f32] = mask;
    each_row(rows, width, height, &context, #[inline(always)] |y, d| {
        let m = &mask[y as usize * w..y as usize * w + w];
        for (x, o) in d.chunks_exact_mut(4).enumerate() {
            let a = clamp(m[x], 0.0, 1.0) * strength;
            match blend {
                0 => {
                    // over the layer
                    for k in 0..3 {
                        o[k] = colour[k] * a + o[k] * (1.0 - a);
                    }
                    o[3] = a + o[3] * (1.0 - a);
                }
                1 => {
                    // behind it, where it is clear
                    let under = a * (1.0 - o[3]);
                    for k in 0..3 {
                        o[k] += colour[k] * under;
                    }
                    o[3] += under;
                }
                2 => {
                    // the layer times the colour
                    for k in 0..3 {
                        o[k] *= 1.0 - a + colour[k] * a;
                    }
                }
                _ => {
                    // the fill alone
                    for k in 0..3 {
                        o[k] = colour[k] * a;
                    }
                    o[3] = a;
                }
            }
        }
    });
    0
}
static FLOOD_PARAMETERS: Shared<[Parameter; 8]> = Shared([
    point(c"point", c"Fill Point", 50.0, 50.0, None),
    choice(c"match", c"Match", c"Colour\nAlpha", 2, 0),
    number(c"tolerance", c"Tolerance", 0.0, 100.0, 10.0, 0.5, Some(c" %"), None),
    number(c"spread", c"Spread", 0.0, 100.0, 0.0, 0.25, Some(c" px"), None),
    number(c"soften", c"Soften", 0.0, 200.0, 0.0, 0.25, Some(c" px"), None),
    color(c"color", c"Colour", 0.35, 0.6, 1.0, 1.0),
    number(c"opacity", c"Opacity", 0.0, 100.0, 100.0, 1.0, Some(c" %"), None),
    choice(c"blend", c"Blend", c"Over\nBehind\nTint\nFill Alone", 4, 0),
]);

static FLOOD_HELP: Shared<[*const c_char; 8]> = Shared([
    c"Where the fill starts: the region of like pixels joined to it is filled".as_ptr(),
    c"What counts as alike: colour and transparency together, or transparency alone".as_ptr(),
    c"How different a pixel may be from the one at the Fill Point and still be filled".as_ptr(),
    c"Grows the filled region outward, under the soft edge of the lines round it".as_ptr(),
    c"Softens the fill's edge".as_ptr(),
    c"The fill's colour".as_ptr(),
    c"How strongly the region is filled".as_ptr(),
    c"Over the layer, behind it where it is clear, tinting it so its shading stays, or the fill alone".as_ptr(),
]);


// ---- Pixel Scatter ------------------------------------------------------------------------
// The picture thrown apart into grains: each grain -- a pixel, or a block of
// Grain Size -- shows the picture from up to Amount away, in a direction its
// own number picks. Text frays into dust, footage into noise; animated, it
// gathers back. The grains are counted from the middle of the layer's box, so
// they keep their places however much of the layer is drawn and a larger
// Grain Size grows them out of the layer's middle, and every step is whole
// numbers -- the throw in sixteenths of a pixel -- so the card draws the very
// same pixels as the processor.
const PX_AMOUNT: usize = 0;
const PX_DIRECTION: usize = 1;
const PX_GRAIN: usize = 2;
const PX_RATE: usize = 3;
const PX_SEED: usize = 4;
const PX_EDGES: usize = 5;
fn scatter_hash(a: u32, b: u32, c: u32, d: u32) -> u32 {
    let mut h = a.wrapping_mul(2654435761) ^ b.wrapping_mul(374761393) ^ c.wrapping_mul(668265263) ^ d.wrapping_mul(2246822519);
    h = (h ^ (h >> 13)).wrapping_mul(1274126177);
    h ^ (h >> 16)
}
/// a / g rounded down, for any whole a and g above nought.
fn scatter_div(a: i32, g: i32) -> i32 {
    if a >= 0 {
        a / g
    } else {
        // On purpose: wrapping, where the C++ overflowed an int on the least number.
        a.wrapping_neg().wrapping_add(g - 1).wrapping_div(g).wrapping_neg()
    }
}
struct ScatterLook {
    throw16: i32, // the farthest throw, in sixteenths of a raster pixel
    direction: i32,
    grain: i32,
    tick: i32,
    seed: u32,
    clamp_edges: bool,
}
fn scatter_look(v: &[f32], scale: f32, seconds: f32) -> ScatterLook {
    let rate = clamp(value(v, PX_RATE, 0.0), 0.0, 120.0);
    ScatterLook {
        throw16: min(trunc_i32((clamp(value(v, PX_AMOUNT, 12.0), 0.0, 1000.0) * scale * 16.0 + 0.5).floor()), 32000),
        direction: trunc_i32(clamp((value(v, PX_DIRECTION, 0.0) + 0.5).floor(), 0.0, 2.0)),
        grain: max(1, trunc_i32((clamp(value(v, PX_GRAIN, 1.0), 1.0, 500.0) * scale + 0.5).floor())),
        tick: if rate > 0.0 { trunc_i32((seconds * rate + 0.001).floor()) } else { 0 },
        seed: clamp((value(v, PX_SEED, 1.0) + 0.5).floor(), 0.0, 9999.0) as u32,
        clamp_edges: value(v, PX_EDGES, 0.0) > 0.5,
    }
}
unsafe extern "C" fn scatter_inert(v: *const f32, n: i32) -> i32 {
    i32::from(!(clamp(value(values(v, n), PX_AMOUNT, 12.0), 0.0, 1000.0) > 0.0))
}
unsafe extern "C" fn scatter_varies(v: *const f32, n: i32) -> i32 {
    i32::from(scatter_inert(v, n) == 0 && clamp(value(values(v, n), PX_RATE, 0.0), 0.0, 120.0) > 0.0)
}
unsafe extern "C" fn scatter_reach(v: *const f32, n: i32, _scale: f64) -> f64 {
    let amount = clamp(f64::from(value(values(v, n), PX_AMOUNT, 12.0)), 0.0, 1000.0);
    if amount > 0.0 {
        ((amount + 1.0) / 8.0).ceil() * 8.0
    } else {
        0.0
    }
}
unsafe extern "C" fn scatter_process(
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
        return 1;
    }
    let k = scatter_look(v, if context.scale > 0.0 { context.scale as f32 } else { 1.0 }, context.seconds as f32);
    if k.throw16 <= 0 {
        return 0;
    }
    // The box in raster pixels as the card has it, in single precision.
    let (mut x0, mut y0, mut x1, mut y1) = (0, 0, width, height);
    if context.box_width > 0.0 && context.box_height > 0.0 {
        let left = context.box_x as f32;
        let top = context.box_y as f32;
        let box_width = context.box_width as f32;
        let box_height = context.box_height as f32;
        x0 = clamp(trunc_i32(left.floor()), 0, width);
        y0 = clamp(trunc_i32(top.floor()), 0, height);
        x1 = clamp(trunc_i32((left + box_width).ceil()), 0, width);
        y1 = clamp(trunc_i32((top + box_height).ceil()), 0, height);
    }
    // The grains are counted, either way, from the whole pixel the middle of
    // the box falls in, so a larger Grain Size grows them out of the layer's
    // middle.
    let (mx, my) = box_middle_pixel(&context, width, height);
    // Clamp keeps the grains inside the box, and what lies round it as it is.
    let clamp_edges = k.clamp_edges && x1 > x0 && y1 > y0;
    let rows = Pixels::new(pixels, stride);
    let kept = copy_of(rows, width, height, &context);
    let source = kept.as_slice();
    let w = width as usize;
    let k = &k;
    each_row(rows, width, height, &context, #[inline(always)] |y, d| {
        if clamp_edges && (y < y0 || y >= y1) {
            return;
        }
        let cy = scatter_div(y - my, k.grain) as u32;
        let (mut cell, mut dx, mut dy) = (0i32, 0i32, 0i32);
        let mut known = false;
        let first = if clamp_edges { x0 } else { 0 };
        let last = if clamp_edges { x1 } else { width };
        for x in first..last {
            let at = scatter_div(x - mx, k.grain);
            if !known || at != cell {
                cell = at;
                known = true;
                let cx = at as u32;
                let rx = (scatter_hash(cx, cy, k.tick as u32, k.seed.wrapping_mul(2)) & 0xffff) as i32 - 32768;
                let ry = (scatter_hash(cx, cy, k.tick as u32, k.seed.wrapping_mul(2).wrapping_add(1)) & 0xffff) as i32 - 32768;
                dx = if k.direction == 2 { 0 } else { scatter_div(rx * k.throw16 + 262144, 524288) };
                dy = if k.direction == 1 { 0 } else { scatter_div(ry * k.throw16 + 262144, 524288) };
            }
            let (mut sx, mut sy) = (x + dx, y + dy);
            if clamp_edges {
                sx = clamp(sx, x0, x1 - 1);
                sy = clamp(sy, y0, y1 - 1);
            }
            let o = &mut d[x as usize * 4..x as usize * 4 + 4];
            if sx < 0 || sy < 0 || sx >= width || sy >= height {
                o.fill(0.0);
                continue;
            }
            let from = (sy as usize * w + sx as usize) * 4;
            o.copy_from_slice(&source[from..from + 4]);
        }
    });
    0
}
// On the card the same whole-number steps; a pixel is read as it is, its
// straight colour handed back untouched.
const SCATTER_SHADER: &str = concat!(
    "uint pxHash(uint a,uint b,uint c,uint d){uint h=a*2654435761u^b*374761393u^c*668265263u^d*2246822519u;",
    "h=(h^(h>>13u))*1274126177u;return h^(h>>16u);}",
    "int pxDiv(int a,int g){return a>=0?a/g:-((-a+g-1)/g);}",
    "vec4 wavyEffect(vec4 v,vec2 p,vec2 s){",
    "int reachQ=min(int(floor(clamp(values[0],0.,1000.)*wavyScale*16.+.5)),32000);if(reachQ<=0)return v;",
    "int direction=int(clamp(floor(values[1]+.5),0.,2.));",
    "int g=max(1,int(floor(clamp(values[2],1.,500.)*wavyScale+.5)));",
    "float rate=clamp(values[3],0.,120.);int tick=rate>0.?int(floor(wavySeconds*rate+.001)):0;",
    "uint seed=uint(clamp(floor(values[4]+.5),0.,9999.));",
    "int x0=0,y0=0,x1=int(s.x),y1=int(s.y);vec4 b=wavyBox;",
    "if(b.z>0.&&b.w>0.){x0=clamp(int(floor(b.x)),0,int(s.x));y0=clamp(int(floor(b.y)),0,int(s.y));",
    "x1=clamp(int(ceil(b.x+b.z)),0,int(s.x));y1=clamp(int(ceil(b.y+b.w)),0,int(s.y));}else b=vec4(0.,0.,s);",
    "ivec2 m=ivec2(floor(b.xy+b.zw*.5));",
    "bool held=values[5]>.5&&x1>x0&&y1>y0;int x=int(floor(p.x)),y=int(floor(p.y));",
    "if(held&&(x<x0||x>=x1||y<y0||y>=y1))return v;",
    "uint cx=uint(pxDiv(x-m.x,g)),cy=uint(pxDiv(y-m.y,g));",
    "int rx=int(pxHash(cx,cy,uint(tick),seed*2u)&0xffffu)-32768,ry=int(pxHash(cx,cy,uint(tick),seed*2u+1u)&0xffffu)-32768;",
    "int sx=x+(direction==2?0:pxDiv(rx*reachQ+262144,524288)),sy=y+(direction==1?0:pxDiv(ry*reachQ+262144,524288));",
    "if(held){sx=clamp(sx,x0,x1-1);sy=clamp(sy,y0,y1-1);}",
    "return wavyPixel(ivec2(sx,sy));}",
    "\0"
);

static SCATTER_PARAMETERS: Shared<[Parameter; 6]> = Shared([
    number(c"amount", c"Amount", 0.0, 1000.0, 12.0, 0.5, Some(c" px"), None),
    choice(c"direction", c"Direction", c"Both Ways\nAcross\nDown", 3, 0),
    number(c"grain", c"Grain Size", 1.0, 500.0, 1.0, 1.0, Some(c" px"), None),
    number(c"rate", c"Shuffle Rate", 0.0, 120.0, 0.0, 1.0, Some(c" fps"), None),
    number(c"seed", c"Seed", 0.0, 9999.0, 1.0, 1.0, None, None),
    choice(c"edges", c"Edges", c"Transparent\nClamp", 2, 0),
]);

static SCATTER_HELP: Shared<[*const c_char; 6]> = Shared([
    c"How far a grain may be thrown, in layer pixels: 0 leaves the picture whole, more frays it into dust".as_ptr(),
    c"Throw the grains any way, or only across or only down".as_ptr(),
    c"How big a grain is, in layer pixels: 1 scatters single pixels, more scatters blocks".as_ptr(),
    c"How many times a second the grains are thrown again: 0 keeps them where they fell".as_ptr(),
    c"Another number throws every grain another way".as_ptr(),
    c"Transparent: grains near the sides may show the clear beyond the layer, so its edges fray. Clamp: they show the layer's own edge instead, and nothing is thrown past it".as_ptr(),
]);


// ---- Erode & Dilate ------------------------------------------------------------
// Each pixel takes the lightest or the darkest of a square round it: Dilate
// grows what is light (and the layer's edge, its alpha the most opaque round
// it), Erode shrinks it; Open erodes then dilates, taking away specks smaller
// than the square, and Close dilates then erodes, filling holes and gaps.
// Rows, then columns, each a running lightest or darkest in blocks as wide as
// the square (van Herk and Gil-Werman), so a square of any size costs the
// same. On the card the same rounds, a pass each, reading the square's run
// directly; the lightest and darkest of a set are exact however they are
// taken, so the card and the processor come to the same numbers.
const EM_OPERATION: usize = 0;
const EM_RADIUS: usize = 1;
const EM_DIRECTION: usize = 2;
const EM_CHANNELS: usize = 3;
const EM_EDGES: usize = 4;
struct MorphLook {
    operation: i32,
    radius: i32,
    direction: i32,
    channels: i32,
    clamp_edges: bool,
}
fn morph_look(v: &[f32], scale: f32) -> MorphLook {
    MorphLook {
        operation: clamp(lround(value(v, EM_OPERATION, 0.0)), 0, 3),
        radius: trunc_i32((clamp(value(v, EM_RADIUS, 3.0), 0.0, 200.0) * scale + 0.5).floor()),
        direction: clamp(lround(value(v, EM_DIRECTION, 0.0)), 0, 2),
        channels: clamp(lround(value(v, EM_CHANNELS, 0.0)), 0, 2),
        clamp_edges: lround(value(v, EM_EDGES, 0.0)) == 1,
    }
}
/// The rounds in order: each operation's lightest or darkest, across then down.
fn morph_rounds(k: &MorphLook, lightest: &mut [bool; 4], down: &mut [bool; 4]) -> i32 {
    let operations = if k.operation < 2 { 1 } else { 2 };
    let ways = if k.direction == 0 { 2 } else { 1 };
    let mut count = 0usize;
    for o in 0..operations {
        for d in 0..ways {
            lightest[count] = k.operation == 0 || (k.operation == 2 && o == 1) || (k.operation == 3 && o == 0);
            down[count] = k.direction == 2 || (k.direction == 0 && d == 1);
            count += 1;
        }
    }
    count as i32
}
unsafe extern "C" fn morph_inert(v: *const f32, n: i32) -> i32 {
    i32::from(value(values(v, n), EM_RADIUS, 3.0) <= 0.0)
}
unsafe extern "C" fn morph_reach(v: *const f32, n: i32, _scale: f64) -> f64 {
    ((clamp(f64::from(value(values(v, n), EM_RADIUS, 3.0)), 0.0, 200.0) + 1.0) / 8.0).ceil() * 8.0
}
/// The square's half, twice over for the two that go out and come back.
unsafe extern "C" fn morph_reads(v: *const f32, n: i32, _scale: f64, _: *const Context) -> f64 {
    let v = values(v, n);
    let twice = if clamp(lround(value(v, EM_OPERATION, 0.0)), 0, 3) < 2 { 1.0 } else { 2.0 };
    twice * clamp(f64::from(value(v, EM_RADIUS, 3.0)), 0.0, 200.0)
}
/// Past this the card's direct reading of every run costs more than the
/// processor's blocks, whose cost does not grow with the square.
const MORPH_CARD_RADIUS: i32 = 32;
unsafe extern "C" fn morph_passes(v: *const f32, n: i32, context: *const Context) -> i32 {
    let scale = match Context::read(context) {
        Some(c) if c.scale > 0.0 => c.scale as f32,
        _ => 1.0,
    };
    let k = morph_look(values(v, n), scale);
    if k.radius <= 0 {
        return 1;
    }
    if k.radius > MORPH_CARD_RADIUS {
        return 0;
    }
    let (mut lightest, mut down) = ([false; 4], [false; 4]);
    morph_rounds(&k, &mut lightest, &mut down)
}
/// The lighter (or darker) of two runs of floats, a multiple of four long,
/// four at a time as the C++ does it: `_mm_max_ps` and `_mm_min_ps` hand back
/// their second number where the two are equal or one is not a number.
#[inline]
unsafe fn morph_pick<const LIGHTEST: bool>(o: *mut f32, a: *const f32, b: *const f32, count: usize) {
    let mut c = 0;
    while c < count {
        let x = _mm_loadu_ps(a.add(c));
        let y = _mm_loadu_ps(b.add(c));
        _mm_storeu_ps(o.add(c), if LIGHTEST { _mm_max_ps(x, y) } else { _mm_min_ps(x, y) });
        c += 4;
    }
}
/// The lightest (or darkest) of each run of 2r + 1 along a line of `count`
/// elements of `size` floats, in place: beyond the line's ends lies clear
/// (nought), or with clampEdges its end elements again. In blocks of 2r + 1, a
/// running value from each block's start and one from its end; every run
/// reaches over one block's end into the next one's start.
unsafe fn morph_line<const LIGHTEST: bool>(
    line: *mut f32,
    count: i32,
    size: i32,
    r: i32,
    clamp_edges: bool,
    padded: *mut f32,
    from_start: *mut f32,
    from_end: *mut f32,
) {
    let length = count + 2 * r;
    let block = 2 * r + 1;
    let sz = size as usize;
    for i in 0..r as usize {
        let before = padded.add(i * sz);
        let after = padded.add((r as usize + count as usize + i) * sz);
        if clamp_edges {
            std::ptr::copy_nonoverlapping(line, before, sz);
            std::ptr::copy_nonoverlapping(line.add((count as usize - 1) * sz), after, sz);
        } else {
            std::ptr::write_bytes(before, 0, sz);
            std::ptr::write_bytes(after, 0, sz);
        }
    }
    std::ptr::copy_nonoverlapping(line, padded.add(r as usize * sz), count as usize * sz);
    let mut b = 0;
    while b < length {
        let e = min(b + block, length);
        std::ptr::copy_nonoverlapping(padded.add(b as usize * sz), from_start.add(b as usize * sz), sz);
        for i in b + 1..e {
            morph_pick::<LIGHTEST>(from_start.add(i as usize * sz), from_start.add((i - 1) as usize * sz), padded.add(i as usize * sz), sz);
        }
        std::ptr::copy_nonoverlapping(padded.add((e - 1) as usize * sz), from_end.add((e - 1) as usize * sz), sz);
        let mut i = e - 2;
        while i >= b {
            morph_pick::<LIGHTEST>(from_end.add(i as usize * sz), from_end.add((i + 1) as usize * sz), padded.add(i as usize * sz), sz);
            i -= 1;
        }
        b += block;
    }
    for i in 0..count as usize {
        morph_pick::<LIGHTEST>(line.add(i * sz), from_end.add(i * sz), from_start.add((i + 2 * r as usize) * sz), sz);
    }
}
unsafe extern "C" fn morph_process(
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
        return 1;
    }
    let k = morph_look(v, if context.scale > 0.0 { context.scale as f32 } else { 1.0 });
    if k.radius <= 0 {
        return 0;
    }
    // Worked on: the whole raster, or with Clamp the box as the card has it.
    let (mut x0, mut y0, mut x1, mut y1) = (0, 0, width, height);
    if k.clamp_edges && context.box_width > 0.0 && context.box_height > 0.0 {
        let left = context.box_x as f32;
        let top = context.box_y as f32;
        x0 = clamp(trunc_i32(left.floor()), 0, width);
        y0 = clamp(trunc_i32(top.floor()), 0, height);
        x1 = clamp(trunc_i32((left + context.box_width as f32).ceil()), 0, width);
        y1 = clamp(trunc_i32((top + context.box_height as f32).ceil()), 0, height);
    }
    let (w, h, r) = (x1 - x0, y1 - y0, k.radius);
    if w <= 0 || h <= 0 {
        return 0;
    }
    let rows = Pixels::new(pixels, stride);
    // In working form: premultiplied, or for Color Only straight as it is.
    let mut kept = Scratch::new(w as usize * h as usize * 4);
    let work = Shared32(kept.as_mut_ptr());
    let straight = k.channels == 1;
    for_rows(&context, h, #[inline(always)] |begin, end| {
        for y in begin..end {
            // SAFETY: row y0 + y of the host's picture and row y of the working copy, this worker's alone.
            let s = unsafe { &rows.floats(y0 + y, width as usize * 4)[x0 as usize * 4..(x0 + w) as usize * 4] };
            let d = unsafe { std::slice::from_raw_parts_mut(work.at(y as usize * w as usize * 4), w as usize * 4) };
            if straight {
                d.copy_from_slice(s);
                continue;
            }
            for (s, d) in s.chunks_exact(4).zip(d.chunks_exact_mut(4)) {
                let a = s[3];
                d[0] = s[0] * a;
                d[1] = s[1] * a;
                d[2] = s[2] * a;
                d[3] = a;
            }
        }
    });
    let (mut lightest, mut down) = ([false; 4], [false; 4]);
    let rounds = morph_rounds(&k, &mut lightest, &mut down);
    const STRIP: i32 = 16;
    let clamp_edges = k.clamp_edges;
    for round in 0..rounds as usize {
        let line: unsafe fn(*mut f32, i32, i32, i32, bool, *mut f32, *mut f32, *mut f32) =
            if lightest[round] { morph_line::<true> } else { morph_line::<false> };
        if !down[round] {
            for_rows(&context, h, #[inline(always)] |begin, end| {
                let length = (w + 2 * r) as usize * 4;
                let (mut padded, mut from_start, mut from_end) = (vec![0.0f32; length], vec![0.0f32; length], vec![0.0f32; length]);
                for y in begin..end {
                    // SAFETY: row y of the working copy, this worker's alone.
                    unsafe { line(work.at(y as usize * w as usize * 4), w, 4, r, clamp_edges, padded.as_mut_ptr(), from_start.as_mut_ptr(), from_end.as_mut_ptr()) };
                }
            });
        } else {
            // Down the columns sixteen at a time, each strip gathered into a line
            // whose elements are its rows.
            for_rows(&context, (w + STRIP - 1) / STRIP, #[inline(always)] |begin, end| {
                let length = (h + 2 * r) as usize * STRIP as usize * 4;
                let mut strip = vec![0.0f32; h as usize * STRIP as usize * 4];
                let (mut padded, mut from_start, mut from_end) = (vec![0.0f32; length], vec![0.0f32; length], vec![0.0f32; length]);
                for at in begin..end {
                    let sx = at * STRIP;
                    let size = min(STRIP, w - sx) * 4;
                    for y in 0..h as usize {
                        // SAFETY: this strip's columns of the working copy, this worker's alone.
                        unsafe { std::ptr::copy_nonoverlapping(work.at((y * w as usize + sx as usize) * 4), strip.as_mut_ptr().add(y * size as usize), size as usize) };
                    }
                    unsafe { line(strip.as_mut_ptr(), h, size, r, clamp_edges, padded.as_mut_ptr(), from_start.as_mut_ptr(), from_end.as_mut_ptr()) };
                    for y in 0..h as usize {
                        unsafe { std::ptr::copy_nonoverlapping(strip.as_ptr().add(y * size as usize), work.at((y * w as usize + sx as usize) * 4), size as usize) };
                    }
                }
            });
        }
    }
    // Back to straight colour, into the region.
    let channels = k.channels;
    for_rows(&context, h, #[inline(always)] |begin, end| {
        for y in begin..end {
            // SAFETY: row y0 + y of the host's picture and row y of the working copy, this worker's alone.
            let dest = unsafe { &mut rows.floats(y0 + y, width as usize * 4)[x0 as usize * 4..(x0 + w) as usize * 4] };
            let from = unsafe { std::slice::from_raw_parts(work.at(y as usize * w as usize * 4), w as usize * 4) };
            for (s, d) in from.chunks_exact(4).zip(dest.chunks_exact_mut(4)) {
                if straight {
                    // the colour changed, its alpha kept
                    d[0] = s[0];
                    d[1] = s[1];
                    d[2] = s[2];
                    continue;
                }
                let a = s[3];
                if channels == 2 && d[3] > 0.0 {
                    // the picture inside kept, its edge moved
                    d[3] = a;
                    continue;
                }
                if a > 0.0 {
                    d[0] = s[0] / a;
                    d[1] = s[1] / a;
                    d[2] = s[2] / a;
                    d[3] = a;
                } else {
                    d.fill(0.0);
                }
            }
        }
    });
    0
}
// A pass for each round: the first takes the picture into working form, the
// last brings it back to straight colour.
const MORPH_SHADER: &str = concat!(
    "int emWhole(float v){return int(v<0.?-floor(-v+.5):floor(v+.5));}",
    "vec4 wavyEffect(vec4 v,vec2 p,vec2 s){",
    "float sc=wavyScale>0.?wavyScale:1.;int r=int(floor(clamp(values[1],0.,200.)*sc+.5));if(r<=0)return v;",
    "int operation=clamp(emWhole(values[0]),0,3),direction=clamp(emWhole(values[2]),0,2),channels=clamp(emWhole(values[3]),0,2);",
    "bool held=emWhole(values[4])==1;ivec2 at=ivec2(p),lo=ivec2(0),hi=ivec2(s);",
    "if(held&&wavyBox.z>0.&&wavyBox.w>0.){lo=clamp(ivec2(floor(wavyBox.xy)),ivec2(0),ivec2(s));",
    "hi=clamp(ivec2(ceil(wavyBox.xy+wavyBox.zw)),ivec2(0),ivec2(s));}",
    "bool last=wavyPass==wavyPasses-1;",
    "if(at.x<lo.x||at.y<lo.y||at.x>=hi.x||at.y>=hi.y)return last?wavyOriginal(at):v;",
    "int ways=direction==0?2:1,stage=wavyPass/ways;",
    "bool lightest=operation==0||(operation==2&&stage==1)||(operation==3&&stage==0);",
    "ivec2 dir=(direction==2||(direction==0&&wavyPass-stage*ways==1))?ivec2(0,1):ivec2(1,0);",
    "bool convert=wavyPass==0&&channels!=1;vec4 best=v;if(convert)best=vec4(best.rgb*best.a,best.a);",
    "for(int d=-r;d<=r;++d){if(d==0)continue;ivec2 q=at+dir*d;if(held)q=clamp(q,lo,hi-1);vec4 t=wavyPixel(q);",
    "if(convert)t=vec4(t.rgb*t.a,t.a);best=lightest?max(best,t):min(best,t);}",
    "if(!last)return best;",
    "if(channels==1)return vec4(best.rgb,wavyOriginal(at).a);",
    "if(channels==2){vec4 o=wavyOriginal(at);if(o.a>0.)return vec4(o.rgb,best.a);}",
    "return best.a>0.?vec4(best.rgb/best.a,best.a):vec4(0.);}",
    "\0"
);

static MORPH_PARAMETERS: Shared<[Parameter; 5]> = Shared([
    choice(c"operation", c"Operation", c"Dilate\nErode\nOpen\nClose", 4, 0),
    number(c"radius", c"Radius", 0.0, 200.0, 3.0, 0.5, Some(c" px"), None),
    choice(c"direction", c"Direction", c"Both Ways\nAcross\nDown", 3, 0),
    choice(c"channels", c"Channels", c"Color and Alpha\nColor Only\nAlpha Only", 3, 0),
    choice(c"edges", c"Edges", c"Transparent\nClamp", 2, 0),
]);

static MORPH_HELP: Shared<[*const c_char; 5]> = Shared([
    c"Dilate: each pixel takes the lightest and most opaque round it, so light parts and the layer grow. Erode: the darkest and clearest, so they shrink. Open: erode, then dilate, taking away specks smaller than the square. Close: dilate, then erode, filling small holes and gaps".as_ptr(),
    c"How far round each pixel it looks, in layer pixels: a square twice as wide".as_ptr(),
    c"Both Ways, or across only, or down only".as_ptr(),
    c"Color and Alpha: the colour and the layer's edge together. Color Only: the colour, the alpha kept. Alpha Only: the layer's edge grows or shrinks, the picture inside kept".as_ptr(),
    c"Transparent: past the layer's edges is clear, so Erode eats in from them. Clamp: the layer's edge pixels carry on past them, and nothing is drawn outside the layer".as_ptr(),
]);


// ---- Glass ---------------------------------------------------------------------
// The layer as glass poured over its own picture. Its alpha -- or its
// brightness -- softened by Softness is how high the glass stands; where it
// slopes it bends the picture under it by Refraction, darkens on the side
// turned from the light and glints on the side turned to it. Where the glass
// lies flat nothing changes, and the layer keeps its shape: only colour moves.
// The softening is three boxes across and three down, each a third of
// Softness each way, the pixel just past each end weighted by what is left
// over, so it changes smoothly: a bell, whose slopes curve. Height scales the
// slopes so that at 100 % the steepest part of a softened hard edge leans at
// 45 degrees, whatever the Softness. On the card a pass for each box, reading
// its run directly, and a last one for the light.
const GL_SURFACE: usize = 0;
const GL_SOFTNESS: usize = 1;
const GL_HEIGHT: usize = 2;
const GL_REFRACTION: usize = 3;
const GL_LIGHT: usize = 4;
const GL_ELEVATION: usize = 5;
const GL_SHADING: usize = 6;
const GL_HIGHLIGHT: usize = 7;
const GL_SHININESS: usize = 8;
const GL_EDGES: usize = 9;
struct GlassLook {
    surface: i32,
    clamp_edges: bool,
    rho: f32,
    gain: f32,
    refraction: f32,
    shading: f32,
    highlight: f32,
    shininess: f32,
    level: f32,
    lx: f32,
    ly: f32,
    lz: f32,
    hx: f32,
    hy: f32,
    hz: f32,
}
/// In floats, worked out in the order the card's shader works them.
fn glass_look(v: &[f32], scale: f32) -> GlassLook {
    let rho = clamp(value(v, GL_SOFTNESS, 12.0), 0.0, 300.0) * scale / 3.0;
    let gain = clamp(value(v, GL_HEIGHT, 100.0), -500.0, 500.0) / 100.0 * (4.0f32 / 3.0) * (2.0 * rho + 1.0);
    let shininess = clamp(value(v, GL_SHININESS, 40.0), 1.0, 500.0);
    // Toward the light, 90 straight above, and halfway between it and the eye.
    let turn = value(v, GL_LIGHT, 120.0);
    let a = (turn - 360.0 * (turn / 360.0).floor()) * 0.0174532925199433f32;
    let e = clamp(value(v, GL_ELEVATION, 45.0), 0.0, 90.0) * 0.0174532925199433f32;
    let lx = a.cos() * e.cos();
    let ly = -a.sin() * e.cos();
    let lz = e.sin();
    let half = (lx * lx + ly * ly + (lz + 1.0) * (lz + 1.0)).sqrt();
    let hz = (lz + 1.0) / half;
    GlassLook {
        surface: clamp(lround(value(v, GL_SURFACE, 0.0)), 0, 1),
        clamp_edges: lround(value(v, GL_EDGES, 0.0)) == 1,
        rho,
        gain,
        refraction: clamp(value(v, GL_REFRACTION, 12.0), 0.0, 500.0) * scale,
        shading: clamp(value(v, GL_SHADING, 50.0), 0.0, 200.0) / 100.0,
        highlight: clamp(value(v, GL_HIGHLIGHT, 80.0), 0.0, 300.0) / 100.0,
        shininess,
        // The glint flat glass would have: only what the slopes add to it shows.
        level: hz.powf(shininess),
        lx,
        ly,
        lz,
        hx: lx / half,
        hy: ly / half,
        hz,
    }
}
unsafe extern "C" fn glass_inert(v: *const f32, n: i32) -> i32 {
    let v = values(v, n);
    i32::from(value(v, GL_HEIGHT, 100.0) == 0.0 || (value(v, GL_REFRACTION, 12.0) <= 0.0 && value(v, GL_SHADING, 50.0) <= 0.0 && value(v, GL_HIGHLIGHT, 80.0) <= 0.0))
}
/// Past this each box's direct reading on the card costs more than the
/// processor's running sums, whose cost does not grow with the softness.
const GLASS_CARD_REACH: f32 = 24.0;
unsafe extern "C" fn glass_passes(v: *const f32, n: i32, context: *const Context) -> i32 {
    let scale = match Context::read(context) {
        Some(c) if c.scale > 0.0 => c.scale as f32,
        _ => 1.0,
    };
    let k = glass_look(values(v, n), scale);
    if k.rho <= 0.0 {
        return 1;
    }
    if k.rho > GLASS_CARD_REACH {
        0
    } else {
        7
    }
}
/// A box `rho` each way along `L` lines beside one another, in place: the whole
/// pixels within it, and the one just past it on each side by what rho has
/// left over, over 2 rho + 1. Beyond a line nothing, or with clampEdges its
/// end heights again. A running sum each, in doubles; as no line waits for
/// another, the processor goes along several in the time one takes.
#[inline(always)]
fn glass_box<const L: usize>(lines: &mut [[f32; L]], rho: f32, clamp_edges: bool, padded: &mut Vec<[f64; L]>) {
    let count = lines.len();
    let whole = trunc_i32(rho.floor()) as usize;
    let reach = whole + 1;
    let part = f64::from(rho - whole as f32);
    let across = 2.0 * rho + 1.0;
    let over = 1.0 / f64::from(across);
    let ends = if clamp_edges { [lines[0], lines[count - 1]].map(|l| l.map(f64::from)) } else { [[0.0; L]; 2] };
    padded.clear();
    padded.resize(reach, ends[0]);
    padded.extend(lines.iter().map(|l| l.map(f64::from)));
    padded.resize(count + 2 * reach, ends[1]);
    let mut sum = [0.0f64; L];
    for p in &padded[reach - whole..=reach + whole] {
        for j in 0..L {
            sum[j] += p[j];
        }
    }
    let (before, leaving, after) = (&padded[..count], &padded[reach - whole..][..count], &padded[2 * reach..][..count]);
    for i in 0..count {
        let (before, leaving, after) = (&before[i], &leaving[i], &after[i]);
        let mut out = [0.0f32; L];
        for j in 0..L {
            out[j] = ((sum[j] + part * (before[j] + after[j])) * over) as f32;
        }
        lines[i] = out;
        for j in 0..L {
            sum[j] += after[j] - leaving[j];
        }
    }
}
/// How many lines are softened at a time.
const GLASS_LINES: usize = 8;
/// `all`, `high` rows of `wide` numbers, softened by three boxes across -- every
/// `STEP`th number of a row being one line -- and then by three down.
///
/// # Safety
/// `all` is that many numbers, and nothing else looks at them meanwhile.
unsafe fn glass_soften<const STEP: usize>(all: Shared32, wide: usize, high: usize, rho: f32, clamp_edges: bool, context: &Context) {
    if !(rho > 0.0) || wide == 0 || high == 0 {
        return;
    }
    if STEP == 4 {
        // A picture: a pixel's four numbers are four lines side by side as they are.
        for_rows(context, high as i32, #[inline(always)] |begin, end| {
            let mut padded: Vec<[f64; 4]> = Vec::new();
            for y in begin as usize..end as usize {
                // SAFETY: row y, this worker's alone.
                let row = unsafe { std::slice::from_raw_parts_mut(all.at(y * wide), wide) };
                for _round in 0..3 {
                    glass_box(row.as_chunks_mut::<4>().0, rho, clamp_edges, &mut padded);
                }
            }
        });
    } else {
        for_rows(context, high.div_ceil(GLASS_LINES) as i32, #[inline(always)] |begin, end| {
            let mut padded: Vec<[f64; GLASS_LINES]> = Vec::new();
            let mut lines = vec![[0.0f32; GLASS_LINES]; wide];
            for at in begin as usize..end as usize {
                let top = at * GLASS_LINES;
                let rows = min(GLASS_LINES, high - top);
                for j in 0..rows {
                    // SAFETY: these rows, this worker's alone.
                    let row = unsafe { std::slice::from_raw_parts(all.at((top + j) * wide) as *const f32, wide) };
                    for (l, &v) in lines.iter_mut().zip(row) {
                        l[j] = v;
                    }
                }
                for _round in 0..3 {
                    glass_box(&mut lines, rho, clamp_edges, &mut padded);
                }
                for j in 0..rows {
                    // SAFETY: as above.
                    let row = unsafe { std::slice::from_raw_parts_mut(all.at((top + j) * wide), wide) };
                    for (v, l) in row.iter_mut().zip(&lines) {
                        *v = l[j];
                    }
                }
            }
        });
    }
    // Then down, that many columns at a time gathered beside one another.
    for_rows(context, wide.div_ceil(GLASS_LINES) as i32, #[inline(always)] |begin, end| {
        let mut padded: Vec<[f64; GLASS_LINES]> = Vec::new();
        let mut lines = vec![[0.0f32; GLASS_LINES]; high];
        for at in begin as usize..end as usize {
            let left = at * GLASS_LINES;
            let columns = min(GLASS_LINES, wide - left);
            for (y, l) in lines.iter_mut().enumerate() {
                // SAFETY: these columns, this worker's alone.
                l[..columns].copy_from_slice(unsafe { std::slice::from_raw_parts(all.at(y * wide + left) as *const f32, columns) });
            }
            for _round in 0..3 {
                glass_box(&mut lines, rho, clamp_edges, &mut padded);
            }
            for (y, l) in lines.iter().enumerate() {
                // SAFETY: as above.
                unsafe { std::slice::from_raw_parts_mut(all.at(y * wide + left), columns) }.copy_from_slice(&l[..columns]);
            }
        }
    });
}
static GLASS_CLEAR: [f32; 4] = [0.0; 4];
/// Past the layer itself, which it takes all of: as far as its heights are
/// softened, or the view through it is bent.
unsafe extern "C" fn glass_reads(v: *const f32, n: i32, _scale: f64, _: *const Context) -> f64 {
    let k = glass_look(values(v, n), 1.0);
    max(3.0 * f64::from(k.rho), f64::from(k.refraction)) + 2.0
}
unsafe extern "C" fn glass_process(
    pixels: *mut c_void,
    width: i32,
    height: i32,
    stride: i32,
    v: *const f32,
    n: i32,
    context: *const Context,
) -> i32 {
    let Some((v, context)) = begin(v, n, context) else { return 1 };
    if width <= 0 || height <= 0 || glass_inert(v.as_ptr(), n) != 0 {
        return 0;
    }
    let k = glass_look(v, if context.scale > 0.0 { context.scale as f32 } else { 1.0 });
    // Worked on: the whole raster, or with Clamp the box as the card has it.
    let (mut x0, mut y0, mut x1, mut y1) = (0, 0, width, height);
    if k.clamp_edges && context.box_width > 0.0 && context.box_height > 0.0 {
        let left = context.box_x as f32;
        let top = context.box_y as f32;
        x0 = clamp(trunc_i32(left.floor()), 0, width);
        y0 = clamp(trunc_i32(top.floor()), 0, height);
        x1 = clamp(trunc_i32((left + context.box_width as f32).ceil()), 0, width);
        y1 = clamp(trunc_i32((top + context.box_height as f32).ceil()), 0, height);
    }
    let (w, h) = (x1 - x0, y1 - y0);
    if w <= 0 || h <= 0 {
        return 0;
    }
    let rows = Pixels::new(pixels, stride);
    // How high the glass stands over each pixel, and, when it bends the view,
    // the picture as it came, premultiplied, for it to bend.
    let bends = k.refraction > 0.0;
    let (wu, hu) = (w as usize, h as usize);
    let mut kept_picture = Scratch::new(if bends { wu * hu * 4 } else { 0 });
    let mut kept_heights = Scratch::new(wu * hu);
    let picture_out = Shared32(kept_picture.as_mut_ptr());
    let heights_out = Shared32(kept_heights.as_mut_ptr());
    for_rows(&context, h, #[inline(always)] |begin, end| {
        for y in begin..end {
            // SAFETY: row y0 + y of the host's picture, the heights' and the copy's row y, this worker's alone.
            let s = unsafe { &rows.floats(y0 + y, width as usize * 4)[x0 as usize * 4..(x0 + w) as usize * 4] };
            let up = unsafe { std::slice::from_raw_parts_mut(heights_out.at(y as usize * wu), wu) };
            for (x, s) in s.chunks_exact(4).enumerate() {
                let a = s[3];
                up[x] = if k.surface == 1 { (0.2126 * s[0] + 0.7152 * s[1] + 0.0722 * s[2]) * a } else { a };
            }
            if !bends {
                continue;
            }
            let d = unsafe { std::slice::from_raw_parts_mut(picture_out.at(y as usize * wu * 4), wu * 4) };
            for (s, d) in s.chunks_exact(4).zip(d.chunks_exact_mut(4)) {
                let a = s[3];
                d[0] = s[0] * a;
                d[1] = s[1] * a;
                d[2] = s[2] * a;
                d[3] = a;
            }
        }
    });
    // The heights, softened by three boxes across and three down.
    glass_soften::<1>(heights_out, wu, hu, k.rho, k.clamp_edges, &context);
    let heights = kept_heights.as_slice();
    let picture = kept_picture.as_slice();
    let height_at = |mut x: i32, mut y: i32| -> f32 {
        if x < 0 || y < 0 || x >= w || y >= h {
            if !k.clamp_edges {
                return 0.0;
            }
            x = clamp(x, 0, w - 1);
            y = clamp(y, 0, h - 1);
        }
        heights[y as usize * wu + x as usize]
    };
    // A pixel of the picture as it came, premultiplied, by its place in the
    // raster: clear beyond it, or with Clamp the box's edge pixels carried on.
    let tap_at = |mut x: i32, mut y: i32| -> &[f32] {
        if k.clamp_edges {
            x = clamp(x, x0, x1 - 1);
            y = clamp(y, y0, y1 - 1);
        } else if x < 0 || y < 0 || x >= width || y >= height {
            return &GLASS_CLEAR;
        }
        let at = ((y - y0) as usize * wu + (x - x0) as usize) * 4;
        &picture[at..at + 4]
    };
    let (height_at, tap_at, k) = (&height_at, &tap_at, &k);
    for_rows(&context, h, #[inline(always)] |begin, end| {
        for y in begin..end {
            // SAFETY: row y0 + y of the host's picture, this worker's alone.
            let line = unsafe { &mut rows.floats(y0 + y, width as usize * 4)[x0 as usize * 4..(x0 + w) as usize * 4] };
            for (x, o) in line.chunks_exact_mut(4).enumerate() {
                let x = x as i32;
                if o[3] <= 0.0 {
                    continue;
                }
                let sx = k.gain * (height_at(x + 1, y) - height_at(x - 1, y)) * 0.5;
                let sy = k.gain * (height_at(x, y + 1) - height_at(x, y - 1)) * 0.5;
                if sx == 0.0 && sy == 0.0 {
                    continue;
                }
                let mut c = [o[0], o[1], o[2]];
                if bends {
                    // What lies under the slope: the picture where the glass bends the
                    // view to, read between pixels, premultiplied.
                    let fx = (x0 + x) as f32 + 0.5 + k.refraction * sx - 0.5;
                    let fy = (y0 + y) as f32 + 0.5 + k.refraction * sy - 0.5;
                    let bx = fx.floor();
                    let by = fy.floor();
                    let tx = fx - bx;
                    let ty = fy - by;
                    let ix = trunc_i32(bx);
                    let iy = trunc_i32(by);
                    let p00 = tap_at(ix, iy);
                    let p10 = tap_at(ix + 1, iy);
                    let p01 = tap_at(ix, iy + 1);
                    let p11 = tap_at(ix + 1, iy + 1);
                    let mut got = [0.0f32; 4];
                    for ch in 0..4 {
                        let upper = p00[ch] * (1.0 - tx) + p10[ch] * tx;
                        let lower = p01[ch] * (1.0 - tx) + p11[ch] * tx;
                        got[ch] = upper * (1.0 - ty) + lower * ty;
                    }
                    if got[3] > 0.0 {
                        for ch in 0..3 {
                            c[ch] = got[ch] / got[3];
                        }
                    }
                }
                let len = (sx * sx + sy * sy + 1.0).sqrt();
                let lit = (-sx * k.lx - sy * k.ly + k.lz) / len - k.lz;
                // A glint only where the slope turns closer to the light than flat
                // glass does: elsewhere it would come to nought.
                let mut glint = 0.0f32;
                if k.highlight > 0.0 {
                    let facing = (-sx * k.hx - sy * k.hy + k.hz) / len;
                    if facing > k.hz {
                        glint = max(0.0, facing.powf(k.shininess) - k.level);
                    }
                }
                let shade = max(0.0, 1.0 + k.shading * lit);
                for ch in 0..3 {
                    o[ch] = max(0.0, c[ch] * shade + k.highlight * glint);
                }
            }
        }
    });
    0
}
// Passes 0 to 2 soften across, 3 to 5 down (the first reading the heights
// from the picture), and the last lights the glass; with no softening that
// last pass alone, reading the heights from the picture itself.
const GLASS_SHADER: &str = concat!(
    "int glWhole(float v){return int(v<0.?-floor(-v+.5):floor(v+.5));}",
    "float glOf(vec4 c,int surface){return surface==1?(.2126*c.r+.7152*c.g+.0722*c.b)*c.a:c.a;}",
    "float glHeight(ivec2 q,bool held,ivec2 lo,ivec2 hi,int surface){if(held)q=clamp(q,lo,hi-1);",
    "return wavyPasses==1?glOf(wavyOriginal(q),surface):wavyPixel(q).r;}",
    "vec4 glTap(ivec2 q,bool held,ivec2 lo,ivec2 hi){if(held)q=clamp(q,lo,hi-1);vec4 c=wavyOriginal(q);return vec4(c.rgb*c.a,c.a);}",
    "vec4 wavyEffect(vec4 v,vec2 p,vec2 s){",
    "float sc=wavyScale>0.?wavyScale:1.;int surface=clamp(glWhole(values[0]),0,1);bool held=glWhole(values[9])==1;",
    "float rho=clamp(values[1],0.,300.)*sc/3.;ivec2 at=ivec2(p),lo=ivec2(0),hi=ivec2(s);",
    "if(held&&wavyBox.z>0.&&wavyBox.w>0.){lo=clamp(ivec2(floor(wavyBox.xy)),ivec2(0),ivec2(s));",
    "hi=clamp(ivec2(ceil(wavyBox.xy+wavyBox.zw)),ivec2(0),ivec2(s));}",
    "bool last=wavyPass==wavyPasses-1;",
    "if(at.x<lo.x||at.y<lo.y||at.x>=hi.x||at.y>=hi.y)return last?wavyOriginal(at):v;",
    "if(!last){int whole=int(floor(rho));float part=rho-float(whole),across=2.*rho+1.;",
    "ivec2 dir=wavyPass<3?ivec2(1,0):ivec2(0,1);float sum=0.;",
    "for(int d=-whole;d<=whole;++d){ivec2 q=at+dir*d;if(held)q=clamp(q,lo,hi-1);vec4 t=wavyPixel(q);",
    "sum+=wavyPass==0?glOf(t,surface):t.r;}",
    "ivec2 qa=at-dir*(whole+1),qb=at+dir*(whole+1);if(held){qa=clamp(qa,lo,hi-1);qb=clamp(qb,lo,hi-1);}",
    "vec4 ta=wavyPixel(qa),tb=wavyPixel(qb);float ends=wavyPass==0?glOf(ta,surface)+glOf(tb,surface):ta.r+tb.r;",
    "return vec4((sum+part*ends)/across,0.,0.,0.);}",
    "vec4 own=wavyOriginal(at);if(own.a<=0.)return own;",
    "float gain=clamp(values[2],-500.,500.)/100.*(4./3.)*(2.*rho+1.);",
    "float sx=gain*(glHeight(at+ivec2(1,0),held,lo,hi,surface)-glHeight(at-ivec2(1,0),held,lo,hi,surface))*.5;",
    "float sy=gain*(glHeight(at+ivec2(0,1),held,lo,hi,surface)-glHeight(at-ivec2(0,1),held,lo,hi,surface))*.5;",
    "if(sx==0.&&sy==0.)return own;",
    "vec3 c=own.rgb;float refraction=clamp(values[3],0.,500.)*sc;",
    "if(refraction>0.){vec2 f=p+refraction*vec2(sx,sy)-.5;vec2 b=floor(f),t=f-b;ivec2 i=ivec2(b);",
    "vec4 got=mix(mix(glTap(i,held,lo,hi),glTap(i+ivec2(1,0),held,lo,hi),t.x),",
    "mix(glTap(i+ivec2(0,1),held,lo,hi),glTap(i+ivec2(1,1),held,lo,hi),t.x),t.y);",
    "if(got.a>0.)c=got.rgb/got.a;}",
    "float a=mod(values[4],360.)*.0174532925199433,e=clamp(values[5],0.,90.)*.0174532925199433;",
    "vec3 l=vec3(cos(a)*cos(e),-sin(a)*cos(e),sin(e));float mid=sqrt(l.x*l.x+l.y*l.y+(l.z+1.)*(l.z+1.));",
    "vec3 h=vec3(l.x/mid,l.y/mid,(l.z+1.)/mid);float shininess=clamp(values[8],1.,500.),level=pow(h.z,shininess);",
    "float len=sqrt(sx*sx+sy*sy+1.),lit=(-sx*l.x-sy*l.y+l.z)/len-l.z,facing=(-sx*h.x-sy*h.y+h.z)/len;",
    "float glint=max(0.,(facing>0.?pow(facing,shininess):0.)-level),shade=max(0.,1.+clamp(values[6],0.,200.)/100.*lit);",
    "return vec4(max(c*shade+clamp(values[7],0.,300.)/100.*glint,0.),own.a);}",
    "\0"
);

static GLASS_PARAMETERS: Shared<[Parameter; 10]> = Shared([
    choice(c"surface", c"Surface", c"Alpha\nLuminance", 2, 0),
    number(c"softness", c"Softness", 0.0, 300.0, 12.0, 0.5, Some(c" px"), None),
    number(c"height", c"Height", -500.0, 500.0, 100.0, 1.0, Some(c" %"), None),
    number(c"refraction", c"Refraction", 0.0, 500.0, 12.0, 0.5, Some(c" px"), None),
    angle(c"light", c"Light Angle", 120.0, None),
    number(c"elevation", c"Light Height", 0.0, 90.0, 45.0, 1.0, Some(c"°"), None),
    number(c"shading", c"Shading", 0.0, 200.0, 50.0, 1.0, Some(c" %"), None),
    number(c"highlight", c"Highlight", 0.0, 300.0, 80.0, 1.0, Some(c" %"), None),
    number(c"shininess", c"Shininess", 1.0, 500.0, 40.0, 1.0, None, None),
    choice(c"edges", c"Edges", c"Transparent\nClamp", 2, 0),
]);

static GLASS_HELP: Shared<[*const c_char; 10]> = Shared([
    c"What raises the glass: Alpha, the layer's shape, so its edges round over; or Luminance, its light parts standing higher than its dark ones".as_ptr(),
    c"How far the glass's slopes spread, in layer pixels: small for a crisp rim, large for a soft swell".as_ptr(),
    c"How steep the slopes are: at 100 % the steepest part of a hard edge leans at 45 degrees. Below 0 the glass sinks in".as_ptr(),
    c"How far the slopes bend the picture under them, in layer pixels where they lean at 45 degrees".as_ptr(),
    c"Where the light comes from: 90 is straight above".as_ptr(),
    c"How high the light stands: low light rakes the slopes, high light flattens them".as_ptr(),
    c"How much darker the slopes turned from the light become, and the ones turned to it brighter".as_ptr(),
    c"How brightly the slopes turned to the light glint".as_ptr(),
    c"How small and sharp the glints are".as_ptr(),
    c"Transparent: past the layer's edges the glass falls away, so they round over. Clamp: the layer's edge pixels carry on past them, for footage that fills the frame".as_ptr(),
]);


// ---- Gooey ---------------------------------------------------------------------
// Shapes as drops of a thick liquid: near each other they reach out and run
// together, and their corners round off. The layer, premultiplied, is softened
// by three boxes across and three down, each a third of Spread each way (the
// bell Glass stands on), and its softened alpha is cut at Threshold: the edge
// goes where the alpha crosses it, found from how fast the alpha climbs there,
// so it lies smooth between pixels and is a pixel wide, or Edge Softness. The
// colour is the softened colour, which runs together where drops meet; or the
// layer's own colour within its shapes and the softened colour only in the
// bridges between them; or one colour. Keep Shapes lays the goo under the
// layer's own shapes, so none is lost however small or thin. On the card a
// pass for each box and a last one for the cut.
const GO_SPREAD: usize = 0;
const GO_THRESHOLD: usize = 1;
const GO_SOFTNESS: usize = 2;
const GO_MODE: usize = 3;
const GO_COLOR: usize = 4;
const GO_KEEP: usize = GO_COLOR + 4;
struct GooeyLook {
    rho: f32,
    threshold: f32,
    width: f32,
    mode: i32,
    keep: bool,
    color: [f32; 4],
}
fn gooey_look(v: &[f32], scale: f32) -> GooeyLook {
    let mut color = [1.0f32; 4];
    for c in 0..4 {
        color[c] = clamp(value(v, GO_COLOR + c, 1.0), 0.0, 1.0);
    }
    GooeyLook {
        rho: clamp(value(v, GO_SPREAD, 30.0), 0.0, 300.0) * scale / 3.0,
        threshold: clamp(value(v, GO_THRESHOLD, 45.0), 1.0, 99.0) / 100.0,
        width: max(clamp(value(v, GO_SOFTNESS, 1.0), 0.0, 50.0) * scale, 0.001f32),
        mode: clamp(lround(value(v, GO_MODE, 0.0)), 0, 2),
        keep: value(v, GO_KEEP, 0.0) > 0.5,
        color,
    }
}
/// Room for the drops to reach out by Spread, and for the edge past the last of
/// the softening, in layer pixels, rounded up so dragging Spread does not
/// resize the raster at every step.
unsafe extern "C" fn gooey_reach(v: *const f32, n: i32, _scale: f64) -> f64 {
    ((clamp(f64::from(value(values(v, n), GO_SPREAD, 30.0)), 0.0, 300.0) + 16.0) / 8.0).ceil() * 8.0
}
unsafe extern "C" fn gooey_passes(v: *const f32, n: i32, context: *const Context) -> i32 {
    let scale = match Context::read(context) {
        Some(c) if c.scale > 0.0 => c.scale as f32,
        _ => 1.0,
    };
    let k = gooey_look(values(v, n), scale);
    if k.rho <= 0.0 {
        return 1;
    }
    if k.rho > GLASS_CARD_REACH {
        0
    } else {
        7
    }
}
/// Where the alpha barely climbs it is taken to climb this much a pixel: a flat
/// stretch lying right at the threshold then comes out half covered whatever
/// the last bit of its alpha, on the card as here, rather than all or nothing.
const GOOEY_FLAT: f32 = 0.001;
unsafe extern "C" fn gooey_process(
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
    let k = gooey_look(v, if context.scale > 0.0 { context.scale as f32 } else { 1.0 });
    let (w, h) = (width as usize, height as usize);
    let count = w * h;
    let rows = Pixels::new(pixels, stride);
    // The softened layer, a plane a channel: alpha first, then red, green and
    // blue, premultiplied; one colour needs the alpha alone.
    let planes = if k.mode == 2 { 1usize } else { 4 };
    let mut kept = Scratch::new(count * planes);
    let soft = Shared32(kept.as_mut_ptr());
    for_rows(&context, height, #[inline(always)] |begin, end| {
        for y in begin..end {
            // SAFETY: row y of the picture and of each plane, this worker's alone.
            let s = unsafe { &*rows.floats(y, w * 4) };
            for c in 0..planes {
                let line = unsafe { std::slice::from_raw_parts_mut(soft.at(c * count + y as usize * w), w) };
                let channel = if c == 0 { 3 } else { c - 1 };
                for x in 0..w {
                    line[x] = s[x * 4 + channel];
                }
            }
        }
    });
    for plane in 0..planes {
        glass_soften::<1>(Shared32(soft.at(plane * count)), w, h, k.rho, false, &context);
    }
    let soft_all: &[f32] = std::slice::from_raw_parts(soft.0, count * planes);
    let alpha_at = |x: i32, y: i32| -> f32 {
        if x < 0 || y < 0 || x >= width || y >= height {
            0.0
        } else {
            soft_all[y as usize * w + x as usize]
        }
    };
    let (k, alpha_at) = (&k, &alpha_at);
    each_row(rows, width, height, &context, #[inline(always)] |y, line| {
        for (x, o) in line.chunks_exact_mut(4).enumerate() {
            let at = y as usize * w + x;
            let x = x as i32;
            let a = soft_all[at];
            // How far inside the edge this pixel lies: how far the alpha is past
            // the threshold over how fast it climbs.
            let gx = (alpha_at(x + 1, y) - alpha_at(x - 1, y)) * 0.5;
            let gy = (alpha_at(x, y + 1) - alpha_at(x, y - 1)) * 0.5;
            let slope = (gx * gx + gy * gy).sqrt();
            let mut cover = clamp(0.5 + (a - k.threshold) / max(slope, GOOEY_FLAT) / k.width, 0.0, 1.0);
            if k.keep {
                cover = max(cover, o[3]);
            }
            if !(cover > 0.0) {
                o.fill(0.0);
                continue;
            }
            let mut c = [0.0f32; 3];
            let mut alpha = cover;
            if k.mode == 2 {
                c.copy_from_slice(&k.color[..3]);
                alpha = cover * k.color[3];
            } else {
                for ch in 0..3 {
                    c[ch] = if a > 0.0 { soft_all[(ch + 1) * count + at] / a } else { 0.0 };
                }
                // The layer's own colour where it is, the softened one between:
                // straight colour mixed by the layer's alpha, from premultiplied.
                if k.mode == 1 {
                    for ch in 0..3 {
                        c[ch] = c[ch] * (1.0 - o[3]) + o[ch];
                    }
                }
            }
            o[0] = c[0] * alpha;
            o[1] = c[1] * alpha;
            o[2] = c[2] * alpha;
            o[3] = alpha;
        }
    });
    0
}
// Passes 0 to 2 soften across, 3 to 5 down (the first premultiplying the
// picture), all four channels; the last cuts the edge. With no softening that
// last pass alone, reading the picture itself.
const GOOEY_SHADER: &str = concat!(
    "int goWhole(float v){return int(v<0.?-floor(-v+.5):floor(v+.5));}",
    "vec4 goPre(vec4 c){return vec4(c.rgb*c.a,c.a);}",
    "vec4 goSoft(ivec2 q){return wavyPasses==1?goPre(wavyOriginal(q)):wavyPixel(q);}",
    "vec4 wavyEffect(vec4 v,vec2 p,vec2 s){",
    "float sc=wavyScale>0.?wavyScale:1.;float rho=clamp(values[0],0.,300.)*sc/3.;ivec2 at=ivec2(p);",
    "if(wavyPass<wavyPasses-1){int whole=int(floor(rho));float part=rho-float(whole),across=2.*rho+1.;",
    "ivec2 dir=wavyPass<3?ivec2(1,0):ivec2(0,1);vec4 sum=vec4(0.);",
    "for(int d=-whole;d<=whole;++d){vec4 t=wavyPixel(at+dir*d);sum+=wavyPass==0?goPre(t):t;}",
    "vec4 ta=wavyPixel(at-dir*(whole+1)),tb=wavyPixel(at+dir*(whole+1));",
    "vec4 ends=wavyPass==0?goPre(ta)+goPre(tb):ta+tb;return (sum+part*ends)/across;}",
    "vec4 m=goSoft(at);",
    "float gx=(goSoft(at+ivec2(1,0)).a-goSoft(at-ivec2(1,0)).a)*.5,gy=(goSoft(at+ivec2(0,1)).a-goSoft(at-ivec2(0,1)).a)*.5;",
    "float slope=sqrt(gx*gx+gy*gy),t=clamp(values[1],1.,99.)/100.,w=max(clamp(values[2],0.,50.)*sc,.001);",
    "float cover=clamp(.5+(m.a-t)/max(slope,.001)/w,0.,1.);if(values[8]>.5)cover=max(cover,wavyOriginal(at).a);",
    "if(!(cover>0.))return vec4(0.);",
    "int mode=clamp(goWhole(values[3]),0,2);",
    "if(mode==2)return vec4(clamp(vec3(values[4],values[5],values[6]),0.,1.),cover*clamp(values[7],0.,1.));",
    "vec3 c=m.a>0.?m.rgb/m.a:vec3(0.);",
    "if(mode==1){vec4 o=wavyOriginal(at);c=c*(1.-o.a)+o.rgb*o.a;}",
    "return vec4(c,cover);}",
    "\0"
);

static GOOEY_PARAMETERS: Shared<[Parameter; 6]> = Shared([
    number(c"spread", c"Spread", 0.0, 300.0, 30.0, 0.5, Some(c" px"), None),
    number(c"threshold", c"Threshold", 1.0, 99.0, 45.0, 1.0, Some(c" %"), None),
    number(c"softness", c"Edge Softness", 0.0, 50.0, 1.0, 0.1, Some(c" px"), None),
    choice(c"mode", c"Colour", c"Blended\nLayer's Own\nSolid", 3, 0),
    color(c"color", c"Solid Colour", 1.0, 1.0, 1.0, 1.0),
    toggle(c"keep", c"Keep Shapes", false, None),
]);

static GOOEY_HELP: Shared<[*const c_char; 6]> = Shared([
    c"How far the drops reach for each other, in layer pixels: shapes closer than about this run together, and corners round off by as much".as_ptr(),
    c"Where the edge is cut: lower makes the drops fatter and quicker to join, higher makes them thinner and pulls them apart".as_ptr(),
    c"How soft the edge is, in layer pixels: 1 is a clean edge, more feathers it".as_ptr(),
    c"Blended: the colours run together where drops meet. Layer's Own: each shape keeps its own colour, and only the bridges between them blend. Solid: one colour throughout".as_ptr(),
    c"The colour the drops take with Solid".as_ptr(),
    c"Lay the goo under the layer's own shapes, so none of them is lost: without it, shapes much smaller or thinner than Spread melt away".as_ptr(),
]);


// ---- Drips ---------------------------------------------------------------------
// Paint running down from the layer's lower edges, the melting look: under
// every solid part a drip hangs from each of a row of places, Count to a
// hundred pixels, counted either way from the middle of the layer's box (so
// a higher Count spreads them out of the middle), thick where it leaves the
// edge, thinning as it runs and ending in a drop. Grow lets them run out,
// each starting at its own time. A drip finds its edge by looking straight
// up its column for the nearest solid pixel (alpha a half or more) and takes
// that pixel's colour; the layer stays in front, so the drips come out from
// behind its edges. On the card a few doubling passes tell every pixel how
// far up the nearest solid pixel lies, within 1, 3, 7, ... rows, and a last
// pass draws.
const DR_LENGTH: usize = 0;
const DR_LENGTH_VARIATION: usize = 1;
const DR_COUNT: usize = 2;
const DR_WIDTH: usize = 3;
const DR_WIDTH_VARIATION: usize = 4;
const DR_GROW: usize = 5;
const DR_WOBBLE: usize = 6;
const DR_BULB: usize = 7;
const DR_SHINE: usize = 8;
const DR_MODE: usize = 9;
const DR_COLOUR: usize = 10;
const DR_SEED: usize = DR_COLOUR + 4;
const DR_ONLY: usize = DR_SEED + 1;
// The controls by their place in the panel, where a colour is one.
const DRP_COLOUR: i32 = 10;
const DRIP_TAU: f32 = 6.28318531;
struct DripLook {
    length: f32,
    length_variation: f32,
    spacing: f32,
    width: f32,
    width_variation: f32,
    grow: f32,
    wobble: f32,
    bulb: f32,
    shine: f32,
    mode: i32,
    only: bool,
    colour: [f32; 4],
    seed: u32,
}
fn drip_look(v: &[f32], scale: f32) -> DripLook {
    let mut colour = [0.85f32, 0.08, 0.12, 1.0];
    for c in 0..4 {
        colour[c] = clamp(value(v, DR_COLOUR + c, colour[c]), 0.0, 1.0);
    }
    DripLook {
        length: clamp(value(v, DR_LENGTH, 90.0), 0.0, 2000.0) * scale,
        length_variation: clamp(value(v, DR_LENGTH_VARIATION, 70.0), 0.0, 100.0) / 100.0,
        spacing: 100.0 * scale / clamp(value(v, DR_COUNT, 4.0), 0.1, 50.0),
        width: max(0.5f32, clamp(value(v, DR_WIDTH, 9.0), 0.5, 200.0) * scale),
        width_variation: clamp(value(v, DR_WIDTH_VARIATION, 40.0), 0.0, 90.0) / 100.0,
        grow: clamp(value(v, DR_GROW, 100.0), 0.0, 100.0) / 100.0,
        wobble: clamp(value(v, DR_WOBBLE, 25.0), 0.0, 100.0) / 100.0,
        bulb: clamp(value(v, DR_BULB, 140.0), 0.0, 300.0) / 100.0,
        shine: clamp(value(v, DR_SHINE, 35.0), 0.0, 100.0) / 100.0,
        mode: clamp(rain_whole(value(v, DR_MODE, 0.0)), 0, 1),
        only: value(v, DR_ONLY, 0.0) > 0.5,
        colour,
        seed: max(0, rain_whole(value(v, DR_SEED, 1.0))) as u32,
    }
}
fn drips_drawn(k: &DripLook) -> bool {
    k.length >= 0.5 && k.grow > 0.0
}
/// The doubling steps that see `reach` rows up: 2^steps - 1 >= reach.
fn drip_steps(reach: f32) -> i32 {
    let mut k = 1;
    while k < 12 && (((1 << k) - 1) as f32) < reach {
        k += 1;
    }
    k
}
unsafe extern "C" fn drip_inert(v: *const f32, n: i32) -> i32 {
    let k = drip_look(values(v, n), 1.0);
    i32::from(!k.only && !(k.length > 0.0 && k.grow > 0.0))
}
unsafe extern "C" fn drip_controls(v: *const f32, n: i32, parameter: i32) -> u32 {
    if parameter == DRP_COLOUR && clamp(rain_whole(value(values(v, n), DR_MODE, 0.0)), 0, 1) == 0 {
        WFX_CONTROL_DIMMED
    } else {
        0
    }
}
/// Room below for the longest drip and its drop, and beside it for the drop's
/// width and the wobble, in layer pixels, in coarse steps.
unsafe extern "C" fn drip_reach(v: *const f32, n: i32, _scale: f64) -> f64 {
    let k = drip_look(values(v, n), 1.0);
    if !drips_drawn(&k) {
        return 0.0;
    }
    ((f64::from(k.length) + f64::from(k.width) * (1.0 + 0.6 * f64::from(k.wobble) + 0.5 * f64::from(k.bulb)) + 8.0) / 8.0).ceil() * 8.0
}
unsafe extern "C" fn drip_passes(v: *const f32, n: i32, context: *const Context) -> i32 {
    let scale = match Context::read(context) {
        Some(c) if c.scale > 0.0 => c.scale as f32,
        _ => 1.0,
    };
    let k = drip_look(values(v, n), scale);
    if drips_drawn(&k) {
        drip_steps(k.length + 2.0) + 1
    } else {
        1
    }
}
fn drip_smooth(t: f32) -> f32 {
    let t = clamp(t, 0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}
fn drip_turn(x: f32) -> f32 {
    DRIP_TAU * (x - x.floor())
}
/// One drip of the row: where it hangs (raster pixels), how wide and, at this
/// Grow, how long, its drop, the flare where it leaves the edge and its wobble.
#[derive(Clone, Copy, Default)]
struct Drip {
    x: f32,
    w: f32,
    length: f32,
    bulb: f32,
    end: f32,
    flare: f32,
    wave: f32,
    phase: f32,
    grown: f32,
    column: i32,
}
/// The drip at place `s`: `s` places from `middle`, the middle of the box in
/// raster pixels (below nought, to its left).
#[inline(always)]
fn drip_of(k: &DripLook, middle: f32, s: i32) -> Drip {
    let x = middle + (s as f32 + 0.15 + 0.7 * rain_hash(s, 0, k.seed, 1)) * k.spacing;
    let w = k.width * (1.0 - k.width_variation * rain_hash(s, 0, k.seed, 4));
    let start = 0.6 * rain_hash(s, 0, k.seed, 5);
    let progress = drip_smooth((k.grow - start) / (1.0 - start));
    let length = k.length * (1.0 - k.length_variation * rain_hash(s, 0, k.seed, 3)) * progress;
    let bulb = min(max(0.325 * w, 0.5 * w * k.bulb), 0.5 * length);
    Drip {
        x,
        column: trunc_i32(x.floor()),
        w,
        length,
        bulb,
        end: length - bulb,
        flare: 0.4 * w * min(1.0, length / w),
        wave: (3.0 + 4.0 * rain_hash(s, 0, k.seed, 7)) * w + 8.0,
        phase: rain_hash(s, 0, k.seed, 6),
        // A drip only starting out is a thin bead along the edge.
        grown: min(1.0, length / (0.5 * w)),
    }
}
unsafe extern "C" fn drip_process(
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
    let k = drip_look(v, if context.scale > 0.0 { context.scale as f32 } else { 1.0 });
    let rows = Pixels::new(pixels, stride);
    if !drips_drawn(&k) {
        if k.only {
            for y in 0..height {
                rows.floats(y, width as usize * 4).fill(0.0);
            }
        }
        return 0;
    }
    let (mut box_x, mut box_w) = (context.box_x as f32, context.box_width as f32);
    if !(context.box_width > 0.0 && context.box_height > 0.0) {
        box_x = 0.0;
        box_w = width as f32;
    }
    let cap = (1 << drip_steps(k.length + 2.0)) - 1;
    // The places, `side` of them each way from the middle of the box: slot
    // `s` holds place `s - side`.
    let middle = box_x + box_w * 0.5;
    let side = max(1, trunc_i32((box_w * 0.5 / k.spacing).ceil()));
    let slots = 2 * side;
    let reach_x = k.width * (0.6 * k.wobble + 0.9 + 0.5 * k.bulb) + 1.0;
    let h = height as usize;
    // Every drip of the row, and for each one hanging over the raster how far
    // up its column the nearest solid pixel lies, row by row (-1: none near),
    // and the column's own colours, straight: what a drip from there takes,
    // kept apart so the layer can be drawn on in place.
    let mut drips = vec![Drip::default(); slots as usize];
    let mut above = vec![-1i32; slots as usize * h];
    let mut colours = vec![0.0f32; slots as usize * h * 3];
    {
        let drips_out = Slots::new(&mut drips);
        let above_out = Slots::new(&mut above);
        let colours_out = Shared32(colours.as_mut_ptr());
        let k = &k;
        for_rows(&context, slots, #[inline(always)] |begin, end| {
            for s in begin..end {
                // SAFETY: slot s, its rows of `above` and of `colours`, this worker's alone.
                let d = unsafe { drips_out.at(s as usize) };
                *d = drip_of(k, middle, s - side);
                if !(d.length > 0.0) || d.x < box_x || d.x >= box_x + box_w || d.column < 0 || d.column >= width {
                    d.length = 0.0;
                    continue;
                }
                let mut last = -1i32;
                for y in 0..height {
                    let p = unsafe { &rows.floats(y, width as usize * 4)[d.column as usize * 4..d.column as usize * 4 + 4] };
                    last = if p[3] >= 0.5 {
                        0
                    } else if last >= 0 && last + 1 <= cap {
                        last + 1
                    } else {
                        -1
                    };
                    unsafe { *above_out.at(s as usize * h + y as usize) = last };
                    if last == 0 {
                        for ch in 0..3 {
                            unsafe { *colours_out.at((s as usize * h + y as usize) * 3 + ch) = p[ch] / p[3] };
                        }
                    }
                }
            }
        });
    }
    // Each pixel's drips, laid behind it (or in its place with Drips Only).
    let (drips, above, colours, k) = (&drips, &above, &colours, &k);
    each_row(rows, width, height, &context, #[inline(always)] |y, line| {
        let py = y as f32 + 0.5;
        for (x, o) in line.chunks_exact_mut(4).enumerate() {
            let px = x as f32 + 0.5;
            let mut acc = [0.0f32; 4];
            let s0 = max(-side, trunc_i32(((px - middle - reach_x) / k.spacing).floor())) + side;
            let s1 = min(side - 1, trunc_i32(((px - middle + reach_x) / k.spacing).floor())) + side;
            for s in s0..=s1 {
                let d = &drips[s as usize];
                if !(d.length > 0.0) || (px - d.x).abs() > reach_x {
                    continue;
                }
                let up = &above[s as usize * h..s as usize * h + h];
                let y0;
                if up[y as usize] == 0 {
                    // The bottom row of a solid run: the drip starts here, behind it.
                    if !(y + 1 < height && up[y as usize + 1] == 1) {
                        continue;
                    }
                    y0 = y as f32;
                } else if up[y as usize] > 0 {
                    y0 = (y - up[y as usize]) as f32;
                } else {
                    continue;
                }
                let dc = py - (y0 + 1.0);
                if dc > d.length + 1.0 {
                    continue;
                }
                let (mut ds, mut xc, mut hw) = (1e30f32, 0.0f32, 1.0f32);
                if dc <= d.end {
                    let t = max(dc, 0.0);
                    hw = (0.5 * d.w * (1.0 - 0.35 * min(t / max(d.length, 0.001), 1.0)) + d.flare * (-t / (0.5 * d.w + 1.0)).exp()) * d.grown;
                    xc = d.x + k.wobble * 0.6 * d.w * drip_turn(t / d.wave + d.phase).sin() * drip_smooth(t / (d.w + 1.0));
                    ds = (px - xc).abs() - hw;
                }
                let xb = d.x + k.wobble * 0.6 * d.w * drip_turn(d.end / d.wave + d.phase).sin() * drip_smooth(d.end / (d.w + 1.0));
                let yb = y0 + 1.0 + d.end;
                let db = ((px - xb) * (px - xb) + (py - yb) * (py - yb)).sqrt() - d.bulb;
                let (dist, sheen);
                // Light caught down the stream a little left of its middle, and
                // high on the drop's left.
                if ds <= db {
                    dist = ds;
                    let u = (px - xc) / max(hw, 0.5);
                    sheen = k.shine * 0.7 * (-(u + 0.4) * (u + 0.4) / 0.05).exp();
                } else {
                    dist = db;
                    let u = (px - xb) / max(d.bulb, 0.5);
                    let w = (py - yb) / max(d.bulb, 0.5);
                    sheen = k.shine * 0.85 * (-((u + 0.35) * (u + 0.35) + (w + 0.4) * (w + 0.4)) / 0.04).exp();
                }
                let cover = clamp(0.5 - dist, 0.0, 1.0);
                if !(cover > 0.0) {
                    continue;
                }
                let mut c = [0.0f32; 3];
                let alpha;
                if k.mode == 0 {
                    let from = (s as usize * h + y0 as usize) * 3;
                    c.copy_from_slice(&colours[from..from + 3]);
                    alpha = cover;
                } else {
                    c.copy_from_slice(&k.colour[..3]);
                    alpha = cover * k.colour[3];
                }
                let keep = 1.0 - acc[3];
                for ch in 0..3 {
                    acc[ch] += (c[ch] + (1.0 - c[ch]) * sheen) * alpha * keep;
                }
                acc[3] += alpha * keep;
            }
            if k.only {
                o.copy_from_slice(&acc);
            } else if acc[3] > 0.0 {
                let under = 1.0 - o[3];
                for ch in 0..4 {
                    o[ch] += acc[ch] * under;
                }
            }
        }
    });
    0
}
// Passes before the last carry "how far up is the nearest solid pixel" a
// doubling further each time, kept as (4096 - rows) / 4096 so that 0, which
// is also what lies beyond the raster, means none; the last pass draws.
const DRIP_SHADER: &str = concat!(
    "uint drScramble(uint h){h^=h>>16u;h*=0x7feb352du;h^=h>>15u;h*=0x846ca68bu;h^=h>>16u;return h;}",
    "float drHash(int a,int b,uint seed,uint which){uint h=drScramble(uint(a)*0x9E3779B1u^",
    "drScramble(uint(b)*0x85EBCA6Bu+which*0x27D4EB2Fu)^drScramble(seed+0x165667B1u));return float(h>>8u)/16777216.;}",
    "int drWhole(float v){return int(v<0.?-floor(-v+.5):floor(v+.5));}",
    "float drSmooth(float t){t=clamp(t,0.,1.);return t*t*(3.-2.*t);}",
    "float drTurn(float x){return 6.28318531*(x-floor(x));}",
    "int drUp(ivec2 q){float c=wavyPixel(q).r;return c>0.?int(floor(4096.-c*4096.+.5)):-1;}",
    "vec4 wavyEffect(vec4 v,vec2 p,vec2 s){ivec2 at=ivec2(p);",
    "if(wavyPass<wavyPasses-1){",
    "if(wavyPass==0){if(wavyOriginal(at).a>=.5)return vec4(1.);",
    "return wavyOriginal(at-ivec2(0,1)).a>=.5?vec4(4095./4096.):vec4(0.);}",
    "float here=wavyPixel(at).r;if(here>0.)return vec4(here);int off=1<<wavyPass;",
    "float up=wavyPixel(at-ivec2(0,off)).r;return up>0.?vec4(up-float(off)/4096.):vec4(0.);}",
    "vec4 o=wavyOriginal(at);bool only=values[15]>.5;if(wavyPasses==1)return only?vec4(0.):o;",
    "float sc=wavyScale>0.?wavyScale:1.;",
    "float len0=clamp(values[0],0.,2000.)*sc,lvar=clamp(values[1],0.,100.)/100.;",
    "float spacing=100.*sc/clamp(values[2],.1,50.);float wid=max(.5,clamp(values[3],.5,200.)*sc);",
    "float wvar=clamp(values[4],0.,90.)/100.,grow=clamp(values[5],0.,100.)/100.,wob=clamp(values[6],0.,100.)/100.;",
    "float bulbK=clamp(values[7],0.,300.)/100.,shine=clamp(values[8],0.,100.)/100.;int mode=clamp(drWhole(values[9]),0,1);",
    "vec4 solid=clamp(vec4(values[10],values[11],values[12],values[13]),0.,1.);uint seed=uint(max(0,drWhole(values[14])));",
    "vec4 box=wavyBox;if(!(box.z>0.&&box.w>0.))box=vec4(0.,0.,s);float mid=box.x+box.z*.5;",
    "int side=max(1,int(ceil(box.z*.5/spacing)));float reachX=wid*(.6*wob+.9+.5*bulbK)+1.;",
    "int s0=max(-side,int(floor((p.x-mid-reachX)/spacing))),s1=min(side-1,int(floor((p.x-mid+reachX)/spacing)));",
    "vec4 acc=vec4(0.);",
    "for(int si=s0;si<=s1;++si){",
    "float dx=mid+(float(si)+.15+.7*drHash(si,0,seed,1u))*spacing;int col=int(floor(dx));",
    "float w=wid*(1.-wvar*drHash(si,0,seed,4u));float start=.6*drHash(si,0,seed,5u);",
    "float prog=drSmooth((grow-start)/(1.-start));float dl=len0*(1.-lvar*drHash(si,0,seed,3u))*prog;",
    "if(!(dl>0.)||dx<box.x||dx>=box.x+box.z||col<0||col>=int(s.x)||abs(p.x-dx)>reachX)continue;",
    "int here=drUp(ivec2(col,at.y));float y0;",
    "if(here==0){if(drUp(ivec2(col,at.y+1))!=1)continue;y0=float(at.y);}",
    "else if(here>0)y0=float(at.y-here);else continue;",
    "float dc=p.y-(y0+1.);if(dc>dl+1.)continue;",
    "float bulb=min(max(.325*w,.5*w*bulbK),.5*dl);float de=dl-bulb;float flare=.4*w*min(1.,dl/w);",
    "float wave=(3.+4.*drHash(si,0,seed,7u))*w+8.;float ph=drHash(si,0,seed,6u);float grown=min(1.,dl/(.5*w));",
    "float ds=1e30,xc=0.,hw=1.;",
    "if(dc<=de){float t=max(dc,0.);hw=(.5*w*(1.-.35*min(t/max(dl,.001),1.))+flare*exp(-t/(.5*w+1.)))*grown;",
    "xc=dx+wob*.6*w*sin(drTurn(t/wave+ph))*drSmooth(t/(w+1.));ds=abs(p.x-xc)-hw;}",
    "float xb=dx+wob*.6*w*sin(drTurn(de/wave+ph))*drSmooth(de/(w+1.));float yb=y0+1.+de;",
    "float db=sqrt((p.x-xb)*(p.x-xb)+(p.y-yb)*(p.y-yb))-bulb;float dist,sheen;",
    "if(ds<=db){dist=ds;float u=(p.x-xc)/max(hw,.5);sheen=shine*.7*exp(-(u+.4)*(u+.4)/.05);}",
    "else{dist=db;float u=(p.x-xb)/max(bulb,.5),ww=(p.y-yb)/max(bulb,.5);",
    "sheen=shine*.85*exp(-((u+.35)*(u+.35)+(ww+.4)*(ww+.4))/.04);}",
    "float cover=clamp(.5-dist,0.,1.);if(!(cover>0.))continue;",
    "vec3 c;float alpha;if(mode==0){c=wavyOriginal(ivec2(col,int(y0))).rgb;alpha=cover;}else{c=solid.rgb;alpha=cover*solid.a;}",
    "float keep=1.-acc.a;acc.rgb+=(c+(1.-c)*sheen)*alpha*keep;acc.a+=alpha*keep;}",
    "vec4 res=only?acc:(acc.a>0.?vec4(o.rgb*o.a,o.a)+acc*(1.-o.a):vec4(o.rgb*o.a,o.a));",
    "return res.a>0.?vec4(res.rgb/res.a,res.a):vec4(0.);}",
    "\0"
);

static DRIP_PARAMETERS: Shared<[Parameter; 13]> = Shared([
    number(c"length", c"Length", 0.0, 2000.0, 90.0, 1.0, Some(c" px"), None),
    number(c"lengthVariation", c"Length Variation", 0.0, 100.0, 70.0, 1.0, Some(c" %"), None),
    number(c"count", c"Count", 0.1, 50.0, 4.0, 0.1, Some(c" /100 px"), None),
    number(c"width", c"Width", 0.5, 200.0, 9.0, 0.5, Some(c" px"), None),
    number(c"widthVariation", c"Width Variation", 0.0, 90.0, 40.0, 1.0, Some(c" %"), None),
    number(c"grow", c"Grow", 0.0, 100.0, 100.0, 0.5, Some(c" %"), None),
    number(c"wobble", c"Wobble", 0.0, 100.0, 25.0, 1.0, Some(c" %"), None),
    number(c"bulb", c"Drop Size", 0.0, 300.0, 140.0, 1.0, Some(c" %"), None),
    number(c"shine", c"Shine", 0.0, 100.0, 35.0, 1.0, Some(c" %"), None),
    choice(c"mode", c"Colour", c"From the Layer\nSolid", 2, 0),
    color(c"color", c"Solid Colour", 0.85, 0.08, 0.12, 1.0),
    number(c"seed", c"Seed", 0.0, 100000.0, 1.0, 1.0, None, None),
    toggle(c"only", c"Drips Only", false, None),
]);

static DRIP_HELP: Shared<[*const c_char; 13]> = Shared([
    c"How far the longest drips run, in layer pixels".as_ptr(),
    c"How much shorter some drips are than others".as_ptr(),
    c"How many places a drip may hang from, for each hundred pixels across".as_ptr(),
    c"How wide a drip is, in layer pixels".as_ptr(),
    c"How much thinner some drips are than others".as_ptr(),
    c"How far the drips have run: 0 is none yet, 100 all the way. Each starts at its own time; key it to make the layer melt".as_ptr(),
    c"How much the drips wander from side to side as they run".as_ptr(),
    c"How big the drop at the end of each drip is, against the drip's width".as_ptr(),
    c"The glossy light down each drip and on its drop".as_ptr(),
    c"From the Layer: each drip is the colour of the edge it runs from. Solid: one colour for all".as_ptr(),
    c"The drips' colour with Solid".as_ptr(),
    c"Another row of drips".as_ptr(),
    c"Show the drips without the layer, to put them on a layer of their own".as_ptr(),
]);


// ---- Chrome --------------------------------------------------------------------
// The layer as polished metal. Its alpha -- or its brightness -- softened by
// Bevel is how high the metal stands, as Glass has it, and each pixel shows
// what its slope reflects of a world around it: a sky over a sharp horizon and
// a ground under it. The flat faces show the sky over their upper part and the
// ground over the lower; a bevel turned up catches more sky, one turned down
// more ground. Gold is the same in warm metal, Holographic a rainbow foil that
// shifts with the slopes, Custom a sky and a ground of one's own; and the
// slopes turned to the light glint. The layer keeps its shape. On the card a
// pass for each box of the softening, as Glass's, and a last one for the metal.
const CH_SURFACE: usize = 0;
const CH_BEVEL: usize = 1;
const CH_DEPTH: usize = 2;
const CH_STYLE: usize = 3;
const CH_HORIZON: usize = 4;
const CH_BEND: usize = 5;
const CH_TURN: usize = 6;
const CH_SKY: usize = 7;
const CH_GROUND: usize = CH_SKY + 4;
const CH_LIGHT: usize = CH_GROUND + 4;
const CH_HIGHLIGHT: usize = CH_LIGHT + 1;
const CH_SHININESS: usize = CH_HIGHLIGHT + 1;
const CH_AMOUNT: usize = CH_SHININESS + 1;
const CHROME_SKY: [f32; 3] = [0.1, 0.35, 0.85];
const CHROME_GROUND: [f32; 3] = [0.55, 0.35, 0.2];
struct ChromeLook {
    surface: i32,
    style: i32,
    rho: f32,
    gain: f32,
    horizon: f32,
    bend: f32,
    gx: f32,
    gy: f32,
    highlight: f32,
    shininess: f32,
    level: f32,
    amount: f32,
    hx: f32,
    hy: f32,
    hz: f32,
    sky: [f32; 3],
    ground: [f32; 3],
}
/// In floats, worked out in the order the card's shader works them.
fn chrome_look(v: &[f32], scale: f32) -> ChromeLook {
    let rho = clamp(value(v, CH_BEVEL, 6.0), 0.0, 100.0) * scale / 3.0;
    // The way down the world: 0 has its sky above.
    let turn = value(v, CH_TURN, 0.0);
    let t = (turn - 360.0 * (turn / 360.0).floor()) * 0.0174532925199433f32;
    let (mut sky, mut ground) = ([0.0f32; 3], [0.0f32; 3]);
    for c in 0..3 {
        sky[c] = clamp(value(v, CH_SKY + c, CHROME_SKY[c]), 0.0, 1.0);
        ground[c] = clamp(value(v, CH_GROUND + c, CHROME_GROUND[c]), 0.0, 1.0);
    }
    // Halfway between the light, fifty degrees up, and the eye.
    let light = value(v, CH_LIGHT, 120.0);
    let a = (light - 360.0 * (light / 360.0).floor()) * 0.0174532925199433f32;
    let e = 0.872664626f32;
    let lx = a.cos() * e.cos();
    let ly = -a.sin() * e.cos();
    let lz = e.sin();
    let half = (lx * lx + ly * ly + (lz + 1.0) * (lz + 1.0)).sqrt();
    let hz = (lz + 1.0) / half;
    let shininess = clamp(value(v, CH_SHININESS, 30.0), 1.0, 500.0);
    ChromeLook {
        surface: clamp(lround(value(v, CH_SURFACE, 0.0)), 0, 1),
        style: clamp(lround(value(v, CH_STYLE, 0.0)), 0, 3),
        rho,
        gain: clamp(value(v, CH_DEPTH, 100.0), -500.0, 500.0) / 100.0 * (4.0f32 / 3.0) * (2.0 * rho + 1.0),
        horizon: clamp(value(v, CH_HORIZON, 50.0), 0.0, 100.0) / 100.0,
        bend: clamp(value(v, CH_BEND, 100.0), 0.0, 300.0) / 100.0,
        gx: -t.sin(),
        gy: t.cos(),
        highlight: clamp(value(v, CH_HIGHLIGHT, 80.0), 0.0, 300.0) / 100.0,
        shininess,
        // The glint flat metal would have: only what the slopes add to it shows.
        level: hz.powf(shininess),
        amount: clamp(value(v, CH_AMOUNT, 100.0), 0.0, 100.0) / 100.0,
        hx: lx / half,
        hy: ly / half,
        hz,
        sky,
        ground,
    }
}
unsafe extern "C" fn chrome_inert(v: *const f32, n: i32) -> i32 {
    i32::from(!(value(values(v, n), CH_AMOUNT, 100.0) > 0.0))
}
/// Past the layer itself, which it takes all of: as far as Bevel softens its
/// height, that falls away outside it.
unsafe extern "C" fn chrome_reads(v: *const f32, n: i32, _scale: f64, _: *const Context) -> f64 {
    clamp(f64::from(value(values(v, n), CH_BEVEL, 6.0)), 0.0, 100.0) + 2.0
}
unsafe extern "C" fn chrome_passes(v: *const f32, n: i32, context: *const Context) -> i32 {
    let scale = match Context::read(context) {
        Some(c) if c.scale > 0.0 => c.scale as f32,
        _ => 1.0,
    };
    let k = chrome_look(values(v, n), scale);
    if k.rho <= 0.0 {
        return 1;
    }
    if k.rho > GLASS_CARD_REACH {
        0
    } else {
        7
    }
}
/// What the metal reflects at each `e` down the world (0 its top, 1 its bottom, the
/// horizon between) and `side` across it; the horizon softened over `blend`.
#[inline(always)]
fn chrome_world(e: &Run, side: &Run, blend: &Run, k: &ChromeLook) -> [Run; 3] {
    let mut out = [[0.0f32; RUN]; 3];
    if k.style == 2 {
        for (out, shift) in out.iter_mut().zip([0.0f32, 0.3333333, 0.6666667]) {
            *out = run(#[inline(always)] |i| 0.62 + 0.38 * quick::sin_cos_f32(6.2831853f32 * (e[i] * 1.5 + side[i] * 0.35 + shift)).1);
        }
        return out;
    }
    // Each: the sky's top, the sky at the horizon, the ground at it and its foot.
    const KINDS: [[[f32; 3]; 4]; 2] = [
        [[0.08, 0.17, 0.45], [0.92, 0.95, 1.0], [0.10, 0.07, 0.06], [0.80, 0.62, 0.48]],
        [[0.35, 0.18, 0.02], [1.0, 0.93, 0.6], [0.22, 0.10, 0.01], [0.95, 0.68, 0.25]],
    ];
    let (over, under) = (max(k.horizon, 1e-4f32), max(1.0 - k.horizon, 1e-4f32));
    #[inline(always)]
    fn within(v: f32) -> f32 {
        let v = if v < 0.0 { 0.0 } else { v };
        if 1.0 < v { 1.0 } else { v }
    }
    let s = run(#[inline(always)] |i| within(e[i] / over));
    let g = run(#[inline(always)] |i| within((e[i] - k.horizon) / under));
    let (s, g) = if k.horizon < 1e-4 {
        (run(#[inline(always)] |i| quick::pow_f32(s[i], 1.6)), run(#[inline(always)] |i| quick::pow_f32(g[i], 0.6)))
    } else {
        // Above the horizon the ground is nought, and below it the sky is one,
        // to any power: one of the two is worked out.
        let p = run(#[inline(always)] |i| {
            let ground = g[i] > 0.0;
            quick::pow_f32(if ground { g[i] } else { s[i] }, if ground { 0.6 } else { 1.6 })
        });
        (run(#[inline(always)] |i| if g[i] > 0.0 { 1.0 } else { p[i] }), run(#[inline(always)] |i| if g[i] > 0.0 { p[i] } else { 0.0 }))
    };
    let t = run(#[inline(always)] |i| within((e[i] - k.horizon) / blend[i] + 0.5));
    for c in 0..3 {
        let [top, low, brink, foot] = if k.style == 3 {
            [k.sky[c], k.sky[c] + (1.0 - k.sky[c]) * 0.85, k.ground[c] * 0.15, k.ground[c]]
        } else {
            let kind = &KINDS[k.style as usize];
            [kind[0][c], kind[1][c], kind[2][c], kind[3][c]]
        };
        out[c] = run(#[inline(always)] |i| {
            let up = top + (low - top) * s[i];
            let down = brink + (foot - brink) * g[i];
            up + (down - up) * t[i]
        });
    }
    out
}
unsafe extern "C" fn chrome_process(
    pixels: *mut c_void,
    width: i32,
    height: i32,
    stride: i32,
    v: *const f32,
    n: i32,
    context: *const Context,
) -> i32 {
    let Some((v, context)) = begin(v, n, context) else { return 1 };
    if width <= 0 || height <= 0 || chrome_inert(v.as_ptr(), n) != 0 {
        return 0;
    }
    let k = chrome_look(v, if context.scale > 0.0 { context.scale as f32 } else { 1.0 });
    let (w, h) = (width as usize, height as usize);
    let rows = Pixels::new(pixels, stride);
    // How high the metal stands over each pixel, softened by three boxes across
    // and three down.
    let mut kept = Scratch::new(w * h);
    let heights_out = Shared32(kept.as_mut_ptr());
    for_rows(&context, height, #[inline(always)] |begin, end| {
        for y in begin..end {
            // SAFETY: row y of the picture and of the heights, this worker's alone.
            let s = unsafe { &*rows.floats(y, w * 4) };
            let up = unsafe { std::slice::from_raw_parts_mut(heights_out.at(y as usize * w), w) };
            for (x, s) in s.chunks_exact(4).enumerate() {
                let a = s[3];
                up[x] = if k.surface == 1 { (0.2126 * s[0] + 0.7152 * s[1] + 0.0722 * s[2]) * a } else { a };
            }
        }
    });
    glass_soften::<1>(heights_out, w, h, k.rho, false, &context);
    let heights = kept.as_slice();
    // The world is laid over the layer's box: its middle, and how long the box
    // is down the world.
    let (mut bx, mut by, mut bw, mut bh) = (0.0f32, 0.0f32, width as f32, height as f32);
    if context.box_width > 0.0 && context.box_height > 0.0 {
        bx = context.box_x as f32;
        by = context.box_y as f32;
        bw = context.box_width as f32;
        bh = context.box_height as f32;
    }
    let cx = bx + bw * 0.5;
    let cy = by + bh * 0.5;
    let extent = max(1.0f32, (bw * k.gx).abs() + (bh * k.gy).abs());
    let k = &k;
    // Nothing stands beyond the picture.
    let nothing = vec![0.0f32; w];
    each_row(rows, width, height, &context, #[inline(always)] |y, line| {
        let dy = y as f32 + 0.5 - cy;
        let row = |y: i32| if y < 0 || y >= height { &nothing[..] } else { &heights[y as usize * w..][..w] };
        let (above, own, below) = (row(y - 1), row(y), row(y + 1));
        for (block, line) in line.chunks_mut(RUN * 4).enumerate() {
            let (first, here) = (block * RUN, line.len() / 4);
            if line.chunks_exact(4).all(|o| o[3] <= 0.0) {
                continue;
            }
            // The heights round each pixel of the run: those left and right of it,
            // above it and below.
            let (mut left, mut right, mut up, mut down) = ([0.0f32; RUN], [0.0f32; RUN], [0.0f32; RUN], [0.0f32; RUN]);
            let skipped = usize::from(first == 0);
            left[skipped..here].copy_from_slice(&own[first + skipped - 1..first + here - 1]);
            let last = min(here, w - 1 - first);
            right[..last].copy_from_slice(&own[first + 1..first + 1 + last]);
            up[..here].copy_from_slice(&above[first..first + here]);
            down[..here].copy_from_slice(&below[first..first + here]);
            let sx = run(#[inline(always)] |i| k.gain * (right[i] - left[i]) * 0.5);
            let sy = run(#[inline(always)] |i| k.gain * (down[i] - up[i]) * 0.5);
            // The eye's line, straight down onto the metal, reflected off it: how
            // far it leans across and down.
            let len = run(#[inline(always)] |i| (sx[i] * sx[i] + sy[i] * sy[i] + 1.0).sqrt());
            let rx = run(#[inline(always)] |i| -2.0 * sx[i] / (len[i] * len[i]));
            let ry = run(#[inline(always)] |i| -2.0 * sy[i] / (len[i] * len[i]));
            let dx = run(#[inline(always)] |i| (first as i32 + i as i32) as f32 + 0.5 - cx);
            let e = run(#[inline(always)] |i| 0.5 + (dx[i] * k.gx + dy * k.gy) / extent + 0.5 * k.bend * (rx[i] * k.gx + ry[i] * k.gy));
            let side = run(#[inline(always)] |i| (dx[i] * k.gy - dy * k.gx) / extent + 0.5 * k.bend * (rx[i] * k.gy - ry[i] * k.gx));
            let blend = run(#[inline(always)] |i| {
                let leans = (rx[i] * rx[i] + ry[i] * ry[i]).sqrt();
                1.5 / extent + 0.04 * k.bend * if leans < 1.0 { leans } else { 1.0 }
            });
            let mut c = chrome_world(&e, &side, &blend, k);
            if k.highlight > 0.0 {
                // A glint only where the slope turns closer to the light than flat
                // metal does.
                let facing = run(#[inline(always)] |i| (-sx[i] * k.hx - sy[i] * k.hy + k.hz) / len[i]);
                if any(#[inline(always)] |i| facing[i] > k.hz) {
                    let glint = run(#[inline(always)] |i| {
                        let above = quick::pow_f32(facing[i], k.shininess) - k.level;
                        if facing[i] > k.hz && above > 0.0 { k.highlight * above } else { 0.0 }
                    });
                    for c in c.iter_mut() {
                        for i in 0..RUN {
                            c[i] += glint[i];
                        }
                    }
                }
            }
            for (i, o) in line.chunks_exact_mut(4).enumerate() {
                if o[3] <= 0.0 {
                    continue;
                }
                // SAFETY: a pixel read and written; SSE is part of x86-64. (Its alpha
                // stays as it is: nothing of the difference is laid.)
                unsafe {
                    let own = _mm_loadu_ps(o.as_ptr());
                    let made = _mm_setr_ps(c[0][i], c[1][i], c[2][i], 0.0);
                    let amount = _mm_setr_ps(k.amount, k.amount, k.amount, 0.0);
                    _mm_storeu_ps(o.as_mut_ptr(), _mm_add_ps(own, _mm_mul_ps(_mm_sub_ps(made, own), amount)));
                }
            }
        }
    });
    0
}
// Passes 0 to 2 soften across, 3 to 5 down (the first reading the heights
// from the picture), and the last lays the metal; with no softening that last
// pass alone, reading the heights from the picture itself.
const CHROME_SHADER: &str = concat!(
    "int chWhole(float v){return int(v<0.?-floor(-v+.5):floor(v+.5));}",
    "float chOf(vec4 c,int surface){return surface==1?(.2126*c.r+.7152*c.g+.0722*c.b)*c.a:c.a;}",
    "float chHeight(ivec2 q,int surface){return wavyPasses==1?chOf(wavyOriginal(q),surface):wavyPixel(q).r;}",
    "vec3 chWorld(float e,float side,float blend,int style,float H){",
    "if(style==2)return .62+.38*cos(6.2831853*(e*1.5+side*.35+vec3(0.,.3333333,.6666667)));",
    "vec3 top=vec3(.08,.17,.45),low=vec3(.92,.95,1.),brink=vec3(.10,.07,.06),foot=vec3(.80,.62,.48);",
    "if(style==1){top=vec3(.35,.18,.02);low=vec3(1.,.93,.6);brink=vec3(.22,.10,.01);foot=vec3(.95,.68,.25);}",
    "else if(style==3){vec3 sky=clamp(vec3(values[7],values[8],values[9]),0.,1.),",
    "ground=clamp(vec3(values[11],values[12],values[13]),0.,1.);top=sky;low=sky+(1.-sky)*.85;brink=ground*.15;foot=ground;}",
    "float s=pow(clamp(e/max(H,1e-4),0.,1.),1.6),g=pow(clamp((e-H)/max(1.-H,1e-4),0.,1.),.6),t=clamp((e-H)/blend+.5,0.,1.);",
    "vec3 up=top+(low-top)*s,down=brink+(foot-brink)*g;return up+(down-up)*t;}",
    "vec4 wavyEffect(vec4 v,vec2 p,vec2 s){",
    "float sc=wavyScale>0.?wavyScale:1.;int surface=clamp(chWhole(values[0]),0,1);",
    "float rho=clamp(values[1],0.,100.)*sc/3.;ivec2 at=ivec2(p);",
    "if(wavyPass<wavyPasses-1){int whole=int(floor(rho));float part=rho-float(whole),across=2.*rho+1.;",
    "ivec2 dir=wavyPass<3?ivec2(1,0):ivec2(0,1);float sum=0.;",
    "for(int d=-whole;d<=whole;++d){vec4 t=wavyPixel(at+dir*d);sum+=wavyPass==0?chOf(t,surface):t.r;}",
    "vec4 ta=wavyPixel(at-dir*(whole+1)),tb=wavyPixel(at+dir*(whole+1));",
    "float ends=wavyPass==0?chOf(ta,surface)+chOf(tb,surface):ta.r+tb.r;",
    "return vec4((sum+part*ends)/across,0.,0.,0.);}",
    "vec4 own=wavyOriginal(at);float amount=clamp(values[18],0.,100.)/100.;if(own.a<=0.||!(amount>0.))return own;",
    "float gain=clamp(values[2],-500.,500.)/100.*(4./3.)*(2.*rho+1.);",
    "float sx=gain*(chHeight(at+ivec2(1,0),surface)-chHeight(at-ivec2(1,0),surface))*.5;",
    "float sy=gain*(chHeight(at+ivec2(0,1),surface)-chHeight(at-ivec2(0,1),surface))*.5;",
    "float len=sqrt(sx*sx+sy*sy+1.),rx=-2.*sx/(len*len),ry=-2.*sy/(len*len);",
    "float turn=mod(values[6],360.)*.0174532925199433;vec2 g=vec2(-sin(turn),cos(turn));",
    "vec4 b=wavyBox;if(!(b.z>0.&&b.w>0.))b=vec4(0.,0.,s);",
    "float extent=max(1.,abs(b.z*g.x)+abs(b.w*g.y));vec2 d=p-(b.xy+b.zw*.5);float bend=clamp(values[5],0.,300.)/100.;",
    "float e=.5+(d.x*g.x+d.y*g.y)/extent+.5*bend*(rx*g.x+ry*g.y);",
    "float side=(d.x*g.y-d.y*g.x)/extent+.5*bend*(rx*g.y-ry*g.x);",
    "float blend=1.5/extent+.04*bend*min(1.,sqrt(rx*rx+ry*ry));",
    "vec3 c=chWorld(e,side,blend,clamp(chWhole(values[3]),0,3),clamp(values[4],0.,100.)/100.);",
    "float highlight=clamp(values[16],0.,300.)/100.;",
    "if(highlight>0.){float la=mod(values[15],360.)*.0174532925199433,le=.872664626;",
    "vec3 l=vec3(cos(la)*cos(le),-sin(la)*cos(le),sin(le));float mid=sqrt(l.x*l.x+l.y*l.y+(l.z+1.)*(l.z+1.));",
    "vec3 h=vec3(l.x/mid,l.y/mid,(l.z+1.)/mid);float shininess=clamp(values[17],1.,500.),level=pow(h.z,shininess);",
    "float facing=(-sx*h.x-sy*h.y+h.z)/len;if(facing>h.z)c+=highlight*max(0.,pow(facing,shininess)-level);}",
    "return vec4(own.rgb+(c-own.rgb)*amount,own.a);}",
    "\0"
);

static CHROME_PARAMETERS: Shared<[Parameter; 13]> = Shared([
    choice(c"surface", c"Surface", c"Alpha\nLuminance", 2, 0),
    number(c"bevel", c"Bevel", 0.0, 100.0, 6.0, 0.5, Some(c" px"), None),
    number(c"depth", c"Depth", -500.0, 500.0, 100.0, 1.0, Some(c" %"), None),
    choice(c"style", c"Style", c"Chrome\nGold\nHolographic\nCustom", 4, 0),
    number(c"horizon", c"Horizon", 0.0, 100.0, 50.0, 1.0, Some(c" %"), None),
    number(c"bend", c"Bend", 0.0, 300.0, 100.0, 1.0, Some(c" %"), None),
    angle(c"turn", c"Turn", 0.0, None),
    color(c"sky", c"Sky", 0.1, 0.35, 0.85, 1.0),
    color(c"ground", c"Ground", 0.55, 0.35, 0.2, 1.0),
    angle(c"light", c"Light Angle", 120.0, None),
    number(c"highlight", c"Highlight", 0.0, 300.0, 80.0, 1.0, Some(c" %"), None),
    number(c"shininess", c"Shininess", 1.0, 500.0, 30.0, 1.0, None, None),
    number(c"amount", c"Amount", 0.0, 100.0, 100.0, 1.0, Some(c" %"), None),
]);

static CHROME_HELP: Shared<[*const c_char; 13]> = Shared([
    c"What raises the metal: Alpha, the layer's shape, so its edges round over into bevels; or Luminance, its light parts standing higher than its dark ones".as_ptr(),
    c"How wide the rounded bevels are, in layer pixels".as_ptr(),
    c"How steeply the bevels lean, and so how far their reflections bend. Below 0 the metal sinks in".as_ptr(),
    c"What the metal reflects: Chrome, a blue sky over a dark ground turning tan; Gold, the same in warm metal; Holographic, a rainbow foil that shifts with the bevels; Custom, the Sky and Ground below".as_ptr(),
    c"Where the sharp line between sky and ground crosses the flat faces, from the top of the layer's box".as_ptr(),
    c"How far the bevels bend the reflection: more and those turned up catch more sky, those turned down more ground".as_ptr(),
    c"Which way the world stands: 0 has the sky above, 90 to the right".as_ptr(),
    c"The sky's colour with Custom: darkest at the top, nearly white at the horizon".as_ptr(),
    c"The ground's colour with Custom: nearly black at the horizon, this colour at its foot".as_ptr(),
    c"Where the light the glints come from stands: 90 is straight above".as_ptr(),
    c"How brightly the bevels turned to the light glint".as_ptr(),
    c"How small and sharp the glints are".as_ptr(),
    c"How much of the metal is laid over the layer's own colour".as_ptr(),
]);


// ---- shared by Weave and Tile Jumble -------------------------------------------------------
// a / d rounded down, exactly, as the card works it out: its division is a
// reciprocal and a multiply, which on a boundary can land a hair either side,
// so the whole number found is checked against the boundaries themselves.
fn exact_floor_div(q: f32, d: f32) -> i32 {
    let mut k = trunc_i32((q / d).floor());
    // On purpose: wrapping, where the C++ overflowed an int on a wild number.
    if (k.wrapping_add(1)) as f32 * d <= q {
        k = k.wrapping_add(1);
    } else if (k as f32) * d > q {
        k = k.wrapping_sub(1);
    }
    k
}
/// cos and sin of a turn in degrees, exact at the quarter turns, where the card
/// and the processor would round them differently.
fn exact_turn(degrees: f32) -> (f32, f32) {
    let d = degrees - 360.0 * (degrees / 360.0).floor();
    let q = (d / 90.0 + 0.5).floor();
    if (d - q * 90.0).abs() < 1e-4 {
        let k = if trunc_i32(q) == 4 { 0 } else { trunc_i32(q) };
        let c = if k == 0 {
            1.0
        } else if k == 2 {
            -1.0
        } else {
            0.0
        };
        let s = if k == 1 {
            1.0
        } else if k == 3 {
            -1.0
        } else {
            0.0
        };
        return (c, s);
    }
    let a = d * 0.0174532925199433f32;
    (a.cos(), a.sin())
}


// ---- Weave ---------------------------------------------------------------------------------
// The picture woven into cloth. Threads Thread Spacing apart run both ways --
// the warp along Direction, the weft across it -- each showing the picture
// where it lies, and at every crossing one rides over the other: in turn
// (Plain), in steps that climb on the slant (Twill) or two by two (Basket).
// Shading rounds each thread and lets it sink where it dives under; Fibres
// streaks it along its length and gives every thread a tone of its own;
// between the threads the picture shows only by Gap Fill. The cloth is laid
// from the middle of the layer's box, so it keeps its place however much of
// the layer is drawn, and which thread a pixel lies on is worked out exactly,
// so the card weaves the very same cloth. Pixel by pixel.
const WV_SPACING: usize = 0;
const WV_SIZE: usize = 1;
const WV_PATTERN: usize = 2;
const WV_DIRECTION: usize = 3;
const WV_SHADING: usize = 4;
const WV_FIBRES: usize = 5;
const WV_GAP_FILL: usize = 6;
struct WeaveLook {
    pitch: f32,
    half: f32,
    shading: f32,
    fibres: f32,
    gap_fill: f32,
    c: f32,
    s: f32,
    cx: f32,
    cy: f32,
    pattern: i32,
}
fn weave_look(v: &[f32], scale: f32) -> WeaveLook {
    let (c, s) = exact_turn(value(v, WV_DIRECTION, 0.0));
    WeaveLook {
        pitch: max(1.0f32, clamp(value(v, WV_SPACING, 16.0), 2.0, 400.0) * scale),
        half: clamp(value(v, WV_SIZE, 80.0), 10.0, 100.0) / 200.0,
        pattern: clamp(trunc_i32((value(v, WV_PATTERN, 0.0) + 0.5).floor()), 0, 2),
        c,
        s,
        shading: clamp(value(v, WV_SHADING, 60.0), 0.0, 100.0) / 100.0,
        fibres: clamp(value(v, WV_FIBRES, 30.0), 0.0, 100.0) / 100.0,
        gap_fill: clamp(value(v, WV_GAP_FILL, 0.0), 0.0, 100.0) / 100.0,
        cx: 0.0,
        cy: 0.0,
    }
}
/// Threads that close up with nothing to shade or streak leave the picture as it was.
unsafe extern "C" fn weave_inert(v: *const f32, n: i32) -> i32 {
    let v = values(v, n);
    i32::from(value(v, WV_SIZE, 80.0) >= 100.0 && value(v, WV_SHADING, 60.0) <= 0.0 && value(v, WV_FIBRES, 30.0) <= 0.0)
}
/// Whether the warp rides over the weft where warp i crosses weft j.
fn weave_warp_over(i: f32, j: f32, pattern: i32) -> bool {
    let k;
    if pattern == 1 {
        k = i + j;
        return k - 4.0 * (k * 0.25).floor() < 2.0;
    }
    if pattern == 2 {
        k = (i * 0.5).floor() + (j * 0.5).floor();
    } else {
        k = i + j;
    }
    k - 2.0 * (k * 0.5).floor() < 1.0
}
fn weave_smooth(t: f32) -> f32 {
    t * t * (3.0 - 2.0 * t)
}
/// A thread's own number, 0 to 1: `kind` 0 for the warp, 1 the weft; `which`
/// 0 for its tone, 1 for where its streaks fall.
fn weave_hash(index: f32, kind: u32, which: u32) -> f32 {
    (scatter_hash(trunc_i32(index) as u32, kind, which, 24301) >> 8) as f32 * (1.0 / 16777216.0)
}
fn weave_streak(t: f32) -> f32 {
    let t = t - t.floor();
    0.5 + 0.5 * (6.2831853f32 * t).cos()
}
/// How light a thread is at a pixel: `across` its distance from the thread's
/// middle over half its width, `height` how high it rides there (-1 under, 1
/// over), `tone` and `streak` its fibres.
fn weave_light(k: &WeaveLook, across: f32, height: f32, tone: f32, streak: f32) -> f32 {
    let a = min(across, 1.0);
    let bulge = 0.25 + 0.75 * (1.0 - a * a).sqrt();
    let shade = 1.0 - k.shading * (1.0 - bulge * (0.8 + 0.2 * height));
    shade * (1.0 - k.fibres * (0.35 * (1.0 - streak) + 0.35 * tone))
}
/// The tone and streaks of the last warp and weft thread met: the same wherever
/// a thread is crossed, so worked out once a run along a row.
#[derive(Default)]
struct WeaveThreads {
    warp_known: bool,
    weft_known: bool,
    warp: f32,
    weft: f32,
    tone_w: f32,
    phase_w: f32,
    tone_f: f32,
    phase_f: f32,
}
/// The cloth at a pixel: the light its colour is multiplied by, and how much of
/// it the threads (and the gap fill) cover.
#[inline(always)]
fn weave_at(k: &WeaveLook, px: f32, py: f32, threads: &mut WeaveThreads) -> (f32, f32) {
    let dx = px - k.cx;
    let dy = py - k.cy;
    let x = dx * k.c + dy * k.s;
    let y = dy * k.c - dx * k.s;
    let p = k.pitch;
    let half_width = k.half * p;
    let i = exact_floor_div(x, p) as f32;
    let j = exact_floor_div(y, p) as f32;
    // Across each thread: the pixel's distance from the middle of its own, and
    // how much of the pixel that thread and the next one over cover.
    let off_w = x - (i + 0.5) * p;
    let off_f = y - (j + 0.5) * p;
    let d_w = off_w.abs();
    let d_f = off_f.abs();
    let cover_w = min(1.0, clamp(half_width - d_w + 0.5, 0.0, 1.0) + clamp(half_width - (p - d_w) + 0.5, 0.0, 1.0));
    let cover_f = min(1.0, clamp(half_width - d_f + 0.5, 0.0, 1.0) + clamp(half_width - (p - d_f) + 0.5, 0.0, 1.0));
    // How high each thread rides: over at one crossing, under at the next, eased between.
    let along = y / p - 0.5;
    let across = x / p - 0.5;
    let j0 = along.floor();
    let i0 = across.floor();
    let over_a = if weave_warp_over(i, j0, k.pattern) { 1.0 } else { -1.0 };
    let over_b = if weave_warp_over(i, j0 + 1.0, k.pattern) { 1.0 } else { -1.0 };
    let height_w = over_a + (over_b - over_a) * weave_smooth(along - j0);
    let under_a = if weave_warp_over(i0, j, k.pattern) { -1.0 } else { 1.0 };
    let under_b = if weave_warp_over(i0 + 1.0, j, k.pattern) { -1.0 } else { 1.0 };
    let height_f = under_a + (under_b - under_a) * weave_smooth(across - i0);
    let frequency = 1.5 / k.half;
    let (mut tone_w, mut tone_f, mut streak_w, mut streak_f) = (0.0f32, 0.0f32, 1.0f32, 1.0f32);
    if k.fibres > 0.0 {
        if !threads.warp_known || threads.warp != i {
            threads.warp_known = true;
            threads.warp = i;
            threads.tone_w = weave_hash(i, 0, 0);
            threads.phase_w = weave_hash(i, 0, 1);
        }
        if !threads.weft_known || threads.weft != j {
            threads.weft_known = true;
            threads.weft = j;
            threads.tone_f = weave_hash(j, 1, 0);
            threads.phase_f = weave_hash(j, 1, 1);
        }
        tone_w = threads.tone_w;
        tone_f = threads.tone_f;
        streak_w = weave_streak(off_w / p * frequency + threads.phase_w);
        streak_f = weave_streak(off_f / p * frequency + threads.phase_f);
    }
    let light_w = weave_light(k, d_w / half_width, height_w, tone_w, streak_w);
    let light_f = weave_light(k, d_f / half_width, height_f, tone_f, streak_f);
    // The thread on top over the one under it, over the gap.
    let warp_over = weave_warp_over(i, j, k.pattern);
    let top = if warp_over { cover_w } else { cover_f };
    let bottom = (if warp_over { cover_f } else { cover_w }) * (1.0 - top);
    let gap = k.gap_fill * (1.0 - top - bottom);
    let cover = top + bottom + gap;
    let lit = top * (if warp_over { light_w } else { light_f }) + bottom * (if warp_over { light_f } else { light_w }) + gap * (1.0 - 0.5 * k.shading);
    (if cover > 0.0 { lit / cover } else { 1.0 }, cover)
}
unsafe extern "C" fn weave_process(
    pixels: *mut c_void,
    width: i32,
    height: i32,
    stride: i32,
    v: *const f32,
    n: i32,
    context: *const Context,
) -> i32 {
    let Some((v, context)) = begin(v, n, context) else { return 1 };
    if width <= 0 || height <= 0 || weave_inert(v.as_ptr(), n) != 0 {
        return 0;
    }
    let mut k = weave_look(v, if context.scale > 0.0 { context.scale as f32 } else { 1.0 });
    let place = raster_place(&context, width, height);
    // The middle of the layer's box, in raster pixels as the card has it.
    if context.box_width > 0.0 && context.box_height > 0.0 {
        k.cx = context.box_x as f32 + context.box_width as f32 * 0.5;
        k.cy = context.box_y as f32 + context.box_height as f32 * 0.5;
    } else {
        k.cx = place.width as f32 * 0.5;
        k.cy = place.height as f32 * 0.5;
    }
    let k = &k;
    each_row(Pixels::new(pixels, stride), width, height, &context, #[inline(always)] |y, line| {
        let py = (place.y + y) as f32 + 0.5;
        let mut threads = WeaveThreads::default();
        for (x, p) in line.chunks_exact_mut(4).enumerate() {
            if p[3] <= 0.0 {
                continue;
            }
            let (light, cover) = weave_at(k, (place.x + x as i32) as f32 + 0.5, py, &mut threads);
            if cover <= 0.0 {
                p.fill(0.0);
                continue;
            }
            p[0] *= light;
            p[1] *= light;
            p[2] *= light;
            p[3] *= cover;
        }
    });
    0
}
static WEAVE_PARAMETERS: Shared<[Parameter; 7]> = Shared([
    number(c"spacing", c"Thread Spacing", 2.0, 400.0, 16.0, 0.5, Some(c" px"), None),
    number(c"size", c"Thread Size", 10.0, 100.0, 80.0, 1.0, Some(c" %"), None),
    choice(c"pattern", c"Pattern", c"Plain\nTwill\nBasket", 3, 0),
    angle(c"direction", c"Direction", 0.0, None),
    number(c"shading", c"Shading", 0.0, 100.0, 60.0, 1.0, Some(c" %"), None),
    number(c"fibres", c"Fibres", 0.0, 100.0, 30.0, 1.0, Some(c" %"), None),
    number(c"gapFill", c"Gap Fill", 0.0, 100.0, 0.0, 1.0, Some(c" %"), None),
]);

static WEAVE_HELP: Shared<[*const c_char; 7]> = Shared([
    c"How far apart the threads are, in layer pixels".as_ptr(),
    c"How wide a thread is, as a part of the spacing: at 100 % the threads close up with no gaps".as_ptr(),
    c"How the threads cross: Plain goes over one and under the next, Twill climbs in slanting steps, Basket goes two by two".as_ptr(),
    c"Which way the warp threads run; the weft runs across them".as_ptr(),
    c"How round the threads look, and how deep they sink where they dive under".as_ptr(),
    c"Streaks along each thread, and a tone of its own for every thread".as_ptr(),
    c"How much of the picture shows between the threads: 0 leaves the gaps clear".as_ptr(),
]);

const WEAVE_SHADER: &str = concat!(
    "int syDiv(float q,float d){int k=int(floor(q/d));if(float(k+1)*d<=q)++k;else if(float(k)*d>q)--k;return k;}void syTurn(float deg,out float co,out float si){float d=deg-360.*floor(deg/360.),q=floor(d/90.+.5);if(abs(d-q*90.)<1e-4){int k=int(q)==4?0:int(q);co=k==0?1.:k==2?-1.:0.;si=k==1?1.:k==3?-1.:0.;return;}float a=d*.0174532925199433;co=cos(a);si=sin(a);}uint syHash(uint a,uint b,uint c,uint d){uint h=a*2654435761u^b*374761393u^c*668265263u^d*2246822519u;h=(h^(h>>13u))*1274126177u;return h^(h>>16u);}",
    "bool wvOver(float i,float j,int pattern){float k;if(pattern==1){k=i+j;return k-4.*floor(k*.25)<2.;}",
    "if(pattern==2)k=floor(i*.5)+floor(j*.5);else k=i+j;return k-2.*floor(k*.5)<1.;}",
    "float wvSmooth(float t){return t*t*(3.-2.*t);}",
    "float wvHash(float index,uint kind,uint which){return float(syHash(uint(int(index)),kind,which,24301u)>>8u)*(1./16777216.);}",
    "float wvStreak(float t){t-=floor(t);return .5+.5*cos(6.2831853*t);}",
    "float wvLight(float across,float height,float tone,float streak,float shading,float fibres){float a=min(across,1.);",
    "float bulge=.25+.75*sqrt(1.-a*a);float shade=1.-shading*(1.-bulge*(.8+.2*height));",
    "return shade*(1.-fibres*(.35*(1.-streak)+.35*tone));}",
    "vec4 wavyEffect(vec4 v,vec2 p,vec2 s){if(v.a<=0.)return v;",
    "float sc=wavyScale>0.?wavyScale:1.;float P=max(1.,clamp(values[0],2.,400.)*sc),hw=clamp(values[1],10.,100.)/200.;",
    "int pattern=clamp(int(floor(values[2]+.5)),0,2);float co,si;syTurn(values[3],co,si);",
    "float shading=clamp(values[4],0.,100.)/100.,fibres=clamp(values[5],0.,100.)/100.,gapFill=clamp(values[6],0.,100.)/100.;",
    "vec4 b=wavyBox;if(!(b.z>0.&&b.w>0.))b=vec4(0.,0.,s);float dx=p.x-(b.x+b.z*.5),dy=p.y-(b.y+b.w*.5);",
    "float X=dx*co+dy*si,Y=dy*co-dx*si,halfWidth=hw*P;float i=float(syDiv(X,P)),j=float(syDiv(Y,P));",
    "float offW=X-(i+.5)*P,offF=Y-(j+.5)*P,dW=abs(offW),dF=abs(offF);",
    "float coverW=min(1.,clamp(halfWidth-dW+.5,0.,1.)+clamp(halfWidth-(P-dW)+.5,0.,1.));",
    "float coverF=min(1.,clamp(halfWidth-dF+.5,0.,1.)+clamp(halfWidth-(P-dF)+.5,0.,1.));",
    "float along=Y/P-.5,across=X/P-.5,j0=floor(along),i0=floor(across);",
    "float oA=wvOver(i,j0,pattern)?1.:-1.,oB=wvOver(i,j0+1.,pattern)?1.:-1.;float heightW=oA+(oB-oA)*wvSmooth(along-j0);",
    "float uA=wvOver(i0,j,pattern)?-1.:1.,uB=wvOver(i0+1.,j,pattern)?-1.:1.;float heightF=uA+(uB-uA)*wvSmooth(across-i0);",
    "float frequency=1.5/hw,toneW=0.,toneF=0.,streakW=1.,streakF=1.;",
    "if(fibres>0.){toneW=wvHash(i,0u,0u);toneF=wvHash(j,1u,0u);",
    "streakW=wvStreak(offW/P*frequency+wvHash(i,0u,1u));streakF=wvStreak(offF/P*frequency+wvHash(j,1u,1u));}",
    "float lightW=wvLight(dW/halfWidth,heightW,toneW,streakW,shading,fibres);",
    "float lightF=wvLight(dF/halfWidth,heightF,toneF,streakF,shading,fibres);",
    "bool warpOver=wvOver(i,j,pattern);float top=warpOver?coverW:coverF,bottom=(warpOver?coverF:coverW)*(1.-top);",
    "float gap=gapFill*(1.-top-bottom),cover=top+bottom+gap;if(cover<=0.)return vec4(0.);",
    "float lit=top*(warpOver?lightW:lightF)+bottom*(warpOver?lightF:lightW)+gap*(1.-.5*shading);",
    "return vec4(v.rgb*(lit/cover),v.a*cover);}",
    "\0"
);


// ---- Tile Jumble -----------------------------------------------------------------------------
// The picture cut into square tiles, each knocked a little out of place: turned
// by up to Turn, made bigger or smaller by up to Scale and slid by up to Shift,
// each its own way -- a shuffled mosaic, a cracked screen, a photo cut up and
// laid back roughly. A tile stays in its own square of the grid, cut off at it
// (and at Gap round it), so where it turns or shrinks the clear shows round it.
// The grid is laid from the middle of the layer's box, four tiles meeting
// there, so a larger Tile Size grows the tiles out of the layer's middle; which
// square a pixel falls in is worked out exactly, so the card lays the very
// same tiles. With a Wobble Speed each tile sways through its knock and back,
// each in its own time, all of them where they started again every 1 / speed
// seconds.
const TJ_SIZE: usize = 0;
const TJ_TURN: usize = 1;
const TJ_SCALE: usize = 2;
const TJ_SHIFT: usize = 3;
const TJ_GAP: usize = 4;
const TJ_SEED: usize = 5;
const TJ_SPEED: usize = 6;
struct JumbleLook {
    tile: f32,
    turn: f32,
    scale: f32,
    shift: f32,
    gap: f32,
    phase: f32,
    /// Where the grid is laid from: the middle of the layer's box.
    mx: f32,
    my: f32,
    seed: u32,
}
fn jumble_look(v: &[f32], scale: f32, seconds: f32) -> JumbleLook {
    let tile = max(2.0f32, clamp(value(v, TJ_SIZE, 60.0), 4.0, 1000.0) * scale);
    let turns = clamp(value(v, TJ_SPEED, 0.0), 0.0, 10.0) * seconds;
    JumbleLook {
        tile,
        turn: clamp(value(v, TJ_TURN, 15.0), 0.0, 180.0) * 0.0174532925199433f32,
        scale: clamp(value(v, TJ_SCALE, 10.0), 0.0, 100.0) / 100.0,
        shift: clamp(value(v, TJ_SHIFT, 10.0), 0.0, 100.0) / 100.0 * tile,
        gap: clamp(value(v, TJ_GAP, 2.0), 0.0, 200.0) * scale,
        phase: turns - turns.floor(),
        mx: 0.0,
        my: 0.0,
        seed: clamp((value(v, TJ_SEED, 1.0) + 0.5).floor(), 0.0, 9999.0) as u32,
    }
}
fn jumble_is_inert(v: &[f32]) -> bool {
    value(v, TJ_TURN, 15.0) <= 0.0 && value(v, TJ_SCALE, 10.0) <= 0.0 && value(v, TJ_SHIFT, 10.0) <= 0.0 && value(v, TJ_GAP, 2.0) <= 0.0
}
unsafe extern "C" fn jumble_inert(v: *const f32, n: i32) -> i32 {
    i32::from(jumble_is_inert(values(v, n)))
}
unsafe extern "C" fn jumble_varies(v: *const f32, n: i32) -> i32 {
    let v = values(v, n);
    i32::from(!jumble_is_inert(v) && value(v, TJ_SPEED, 0.0) > 0.0)
}
/// One tile's knock: its turn, its size and its slide.
#[derive(Clone, Copy)]
struct JumbleTile {
    cos_turn: f32,
    sin_turn: f32,
    size: f32,
    slide_x: f32,
    slide_y: f32,
}
fn jumble_tile(k: &JumbleLook, i: i32, j: i32) -> JumbleTile {
    // Each part of the knock swings -1 to 1 from a point of its own.
    let sway = |which: u32| -> f32 {
        let mut t = k.phase + (scatter_hash(i as u32, j as u32, k.seed, which) >> 8) as f32 * (1.0 / 16777216.0);
        t -= t.floor();
        (6.2831853f32 * t).sin()
    };
    let turn = k.turn * sway(0);
    JumbleTile {
        cos_turn: turn.cos(),
        sin_turn: turn.sin(),
        size: max(0.02f32, 1.0 + k.scale * sway(1)),
        slide_x: k.shift * sway(2),
        slide_y: k.shift * sway(3),
    }
}
unsafe extern "C" fn jumble_process(
    pixels: *mut c_void,
    width: i32,
    height: i32,
    stride: i32,
    v: *const f32,
    n: i32,
    context: *const Context,
) -> i32 {
    let Some((v, context)) = begin(v, n, context) else { return 1 };
    if width <= 0 || height <= 0 || jumble_is_inert(v) {
        return 0;
    }
    let mut k = jumble_look(v, if context.scale > 0.0 { context.scale as f32 } else { 1.0 }, context.seconds as f32);
    (k.mx, k.my) = box_middle(&context, width, height);
    // The picture as it came, premultiplied, for the tiles to show.
    let rows = Pixels::new(pixels, stride);
    let kept = copy_of(rows, width, height, &context);
    let source = kept.as_slice();
    let w = width as usize;
    let at = |x: i32, y: i32, c: usize| -> f32 {
        if x < 0 || y < 0 || x >= width || y >= height {
            0.0
        } else {
            source[(y as usize * w + x as usize) * 4 + c]
        }
    };
    // A tile's own square, less half the gap on each side: what it may cover.
    let window = k.tile * 0.5 - k.gap * 0.5;
    let (k, at) = (&k, &at);
    each_row(rows, width, height, &context, #[inline(always)] |y, d| {
        let py = y as f32 + 0.5;
        let j = exact_floor_div(py - k.my, k.tile);
        let centre_y = k.my + (j as f32 + 0.5) * k.tile;
        // A row crosses a tile in runs; its knock is worked out once a run.
        let mut known = false;
        let mut known_tile = 0;
        let mut t = JumbleTile { cos_turn: 1.0, sin_turn: 0.0, size: 1.0, slide_x: 0.0, slide_y: 0.0 };
        let mut centre_x = 0.0f32;
        for (x, o) in d.chunks_exact_mut(4).enumerate() {
            let px = x as f32 + 0.5;
            let i = exact_floor_div(px - k.mx, k.tile);
            if !known || i != known_tile {
                known = true;
                known_tile = i;
                t = jumble_tile(k, i, j);
                centre_x = k.mx + (i as f32 + 0.5) * k.tile;
            }
            let mut cover = 1.0f32;
            if k.gap > 0.0 {
                cover = clamp(window - (px - centre_x).abs() + 0.5, 0.0, 1.0) * clamp(window - (py - centre_y).abs() + 0.5, 0.0, 1.0);
            }
            // Back from where the knocked tile shows to the picture it carries.
            // The tile's edge is softened half a pixel outside it, so tiles left
            // in place meet edge to edge with no seam.
            let dx = px - centre_x - t.slide_x;
            let dy = py - centre_y - t.slide_y;
            let ex = dx * t.cos_turn + dy * t.sin_turn;
            let ey = dy * t.cos_turn - dx * t.sin_turn;
            let reach = window * t.size + 1.0;
            cover *= clamp(reach - ex.abs(), 0.0, 1.0) * clamp(reach - ey.abs(), 0.0, 1.0);
            let fx = centre_x + ex / t.size - 0.5;
            let fy = centre_y + ey / t.size - 0.5;
            if !(cover > 0.0) || !(fx > -2.0 && fx < width as f32 + 1.0 && fy > -2.0 && fy < height as f32 + 1.0) {
                o.fill(0.0);
                continue;
            }
            let x0 = fx.floor();
            let y0 = fy.floor();
            let tx = fx - x0;
            let ty = fy - y0;
            let (xi, yi) = (trunc_i32(x0), trunc_i32(y0));
            for c in 0..4 {
                o[c] = ((at(xi, yi, c) * (1.0 - tx) + at(xi + 1, yi, c) * tx) * (1.0 - ty)
                    + (at(xi, yi + 1, c) * (1.0 - tx) + at(xi + 1, yi + 1, c) * tx) * ty)
                    * cover;
            }
        }
    });
    0
}
static JUMBLE_PARAMETERS: Shared<[Parameter; 7]> = Shared([
    number(c"size", c"Tile Size", 4.0, 1000.0, 60.0, 1.0, Some(c" px"), None),
    number(c"turn", c"Turn", 0.0, 180.0, 15.0, 1.0, Some(c"°"), None),
    number(c"scale", c"Scale", 0.0, 100.0, 10.0, 1.0, Some(c" %"), None),
    number(c"shift", c"Shift", 0.0, 100.0, 10.0, 1.0, Some(c" %"), None),
    number(c"gap", c"Gap", 0.0, 200.0, 2.0, 0.5, Some(c" px"), None),
    number(c"seed", c"Seed", 0.0, 9999.0, 1.0, 1.0, None, None),
    number(c"speed", c"Wobble Speed", 0.0, 10.0, 0.0, 0.05, Some(c" /s"), None),
]);

static JUMBLE_HELP: Shared<[*const c_char; 7]> = Shared([
    c"How big each square tile is, in layer pixels".as_ptr(),
    c"How far a tile may be turned, either way".as_ptr(),
    c"How much bigger or smaller a tile may be".as_ptr(),
    c"How far a tile may slide out of place, as a part of its size".as_ptr(),
    c"Clear space between the tiles, in layer pixels".as_ptr(),
    c"Another number knocks every tile another way".as_ptr(),
    c"How many times a second each tile sways through its knock and back: 0 keeps the tiles still".as_ptr(),
]);

const JUMBLE_SHADER: &str = concat!(
    "int syDiv(float q,float d){int k=int(floor(q/d));if(float(k+1)*d<=q)++k;else if(float(k)*d>q)--k;return k;}void syTurn(float deg,out float co,out float si){float d=deg-360.*floor(deg/360.),q=floor(d/90.+.5);if(abs(d-q*90.)<1e-4){int k=int(q)==4?0:int(q);co=k==0?1.:k==2?-1.:0.;si=k==1?1.:k==3?-1.:0.;return;}float a=d*.0174532925199433;co=cos(a);si=sin(a);}uint syHash(uint a,uint b,uint c,uint d){uint h=a*2654435761u^b*374761393u^c*668265263u^d*2246822519u;h=(h^(h>>13u))*1274126177u;return h^(h>>16u);}",
    "vec4 tjTexel(int x,int y){vec4 t=wavyPixel(ivec2(x,y));return vec4(t.rgb*t.a,t.a);}",
    "float tjSway(uint i,uint j,uint seed,uint which,float phase){",
    "float t=phase+float(syHash(i,j,seed,which)>>8u)*(1./16777216.);t-=floor(t);return sin(6.2831853*t);}",
    "vec4 wavyEffect(vec4 v,vec2 p,vec2 s){",
    "float sc=wavyScale>0.?wavyScale:1.;float T=max(2.,clamp(values[0],4.,1000.)*sc);",
    "float turnMost=clamp(values[1],0.,180.)*.0174532925199433,sizeMost=clamp(values[2],0.,100.)/100.;",
    "float shift=clamp(values[3],0.,100.)/100.*T,gap=clamp(values[4],0.,200.)*sc;",
    "uint seed=uint(clamp(floor(values[5]+.5),0.,9999.));float turns=clamp(values[6],0.,10.)*wavySeconds,phase=turns-floor(turns);",
    "vec4 b=wavyBox;if(!(b.z>0.&&b.w>0.))b=vec4(0.,0.,s);float mx=b.x+b.z*.5,my=b.y+b.w*.5;",
    "int i=syDiv(p.x-mx,T),j=syDiv(p.y-my,T);float cx=mx+(float(i)+.5)*T,cy=my+(float(j)+.5)*T;",
    "uint ui=uint(i),uj=uint(j);float turn=turnMost*tjSway(ui,uj,seed,0u,phase),co=cos(turn),si=sin(turn);",
    "float size=max(.02,1.+sizeMost*tjSway(ui,uj,seed,1u,phase));",
    "float slideX=shift*tjSway(ui,uj,seed,2u,phase),slideY=shift*tjSway(ui,uj,seed,3u,phase);",
    "float window=T*.5-gap*.5,cover=1.;",
    "if(gap>0.)cover=clamp(window-abs(p.x-cx)+.5,0.,1.)*clamp(window-abs(p.y-cy)+.5,0.,1.);",
    "float dx=p.x-cx-slideX,dy=p.y-cy-slideY,ex=dx*co+dy*si,ey=dy*co-dx*si,reach=window*size+1.;",
    "cover*=clamp(reach-abs(ex),0.,1.)*clamp(reach-abs(ey),0.,1.);",
    "float fx=cx+ex/size-.5,fy=cy+ey/size-.5;",
    "if(!(cover>0.)||!(fx>-2.&&fx<s.x+1.&&fy>-2.&&fy<s.y+1.))return vec4(0.);",
    "float x0=floor(fx),y0=floor(fy),tx=fx-x0,ty=fy-y0;int X=int(x0),Y=int(y0);",
    "vec4 o=((tjTexel(X,Y)*(1.-tx)+tjTexel(X+1,Y)*tx)*(1.-ty)+(tjTexel(X,Y+1)*(1.-tx)+tjTexel(X+1,Y+1)*tx)*ty)*cover;",
    "return o.a>0.?vec4(o.rgb/o.a,o.a):vec4(0.);}",
    "\0"
);


// ---- Kernel Filter ---------------------------------------------------------------------------
// Each pixel made again from itself and its eight neighbours, each weighted:
// the filter behind sharpening, softening, edge finding and embossing. Those
// come as ready kernels; Custom sets the nine weights one by one. The weighted
// sum is divided -- by the weights' own sum unless Divide By says otherwise --
// made positive by Absolute Values, then lifted by Offset. The neighbours are
// a layer pixel apart, so a preview at any size filters as the full frame
// does. A clear neighbour lends the pixel its own colour, so the layer's edge
// does not darken; alpha is filtered too only with Filter Alpha, which can
// grow the layer by a pixel (Edges with it draws the layer's outline).
const KF_KERNEL: usize = 0;
const KF_WEIGHTS: usize = 1;
const KF_DIVIDE: usize = KF_WEIGHTS + 9;
const KF_OFFSET: usize = KF_DIVIDE + 1;
const KF_ABSOLUTE: usize = KF_OFFSET + 1;
const KF_ALPHA: usize = KF_ABSOLUTE + 1;
const KF_BLEND: usize = KF_ALPHA + 1;
const KERNEL_PRESETS: [[f32; 9]; 5] = [
    [0.0, -1.0, 0.0, -1.0, 5.0, -1.0, 0.0, -1.0, 0.0],
    [-1.0, -1.0, -1.0, -1.0, 9.0, -1.0, -1.0, -1.0, -1.0],
    [1.0, 2.0, 1.0, 2.0, 4.0, 2.0, 1.0, 2.0, 1.0],
    [-1.0, -1.0, -1.0, -1.0, 8.0, -1.0, -1.0, -1.0, -1.0],
    [-2.0, -1.0, 0.0, -1.0, 1.0, 1.0, 0.0, 1.0, 2.0],
];
struct KernelLook {
    w: [f32; 9],
    divide: f32,
    offset: f32,
    blend: f32,
    step: f32,
    absolute: bool,
    alpha: bool,
}
fn kernel_look(v: &[f32], scale: f32) -> KernelLook {
    let kernel = clamp(trunc_i32((value(v, KF_KERNEL, 1.0) + 0.5).floor()), 0, 5);
    let mut w = [0.0f32; 9];
    let mut sum = 0.0f32;
    for t in 0..9 {
        w[t] = if kernel == 0 {
            clamp(value(v, KF_WEIGHTS + t, if t == 4 { 1.0 } else { 0.0 }), -100.0, 100.0)
        } else {
            KERNEL_PRESETS[kernel as usize - 1][t]
        };
        sum += w[t];
    }
    let divide = if kernel == 0 { clamp(value(v, KF_DIVIDE, 0.0), -1000.0, 1000.0) } else { 0.0 };
    KernelLook {
        w,
        divide: if divide != 0.0 {
            divide
        } else if sum.abs() > 1e-6 {
            sum
        } else {
            1.0
        },
        offset: clamp(value(v, KF_OFFSET, 0.0), -100.0, 100.0) / 100.0,
        blend: clamp(value(v, KF_BLEND, 0.0), 0.0, 100.0) / 100.0,
        step: scale,
        absolute: value(v, KF_ABSOLUTE, 0.0) > 0.5,
        alpha: value(v, KF_ALPHA, 0.0) > 0.5,
    }
}
/// The pixel itself and nothing else, at its own weight: the picture as it was.
unsafe extern "C" fn kernel_inert(v: *const f32, n: i32) -> i32 {
    let k = kernel_look(values(v, n), 1.0);
    if k.blend >= 1.0 {
        return 1;
    }
    for t in 0..9 {
        if t != 4 && k.w[t] != 0.0 {
            return 0;
        }
    }
    i32::from(k.w[4] == k.divide && k.offset == 0.0 && !k.absolute)
}
/// Filtered alpha reaches a layer pixel past the layer.
unsafe extern "C" fn kernel_reach(v: *const f32, n: i32, _scale: f64) -> f64 {
    if value(values(v, n), KF_ALPHA, 0.0) > 0.5 && kernel_inert(v, n) == 0 {
        2.0
    } else {
        0.0
    }
}
/// The weights and Divide By are Custom's; a ready kernel brings its own.
unsafe extern "C" fn kernel_control_state(v: *const f32, n: i32, parameter: i32) -> u32 {
    const WEIGHTS_GROUP: i32 = 1;
    const LAST_WEIGHT: i32 = 10;
    const DIVIDE_BY: i32 = 12;
    let custom = (value(values(v, n), KF_KERNEL, 1.0) + 0.5).floor() == 0.0;
    if !custom && ((parameter >= WEIGHTS_GROUP && parameter <= LAST_WEIGHT) || parameter == DIVIDE_BY) {
        WFX_CONTROL_DIMMED
    } else {
        0
    }
}
unsafe extern "C" fn kernel_process(
    pixels: *mut c_void,
    width: i32,
    height: i32,
    stride: i32,
    v: *const f32,
    n: i32,
    context: *const Context,
) -> i32 {
    let Some((v, context)) = begin(v, n, context) else { return 1 };
    if width <= 0 || height <= 0 || kernel_inert(v.as_ptr(), n) != 0 {
        return 0;
    }
    let k = kernel_look(v, if context.scale > 0.0 { context.scale as f32 } else { 1.0 });
    let whole = k.step == 1.0;
    with_neighbours(Pixels::new(pixels, stride), width, height, &context, #[inline(always)] |a, x, y, d| {
        let own = a.at(x, y);
        if own[3] <= 0.0 && !k.alpha {
            return;
        }
        // The nine neighbours, top left to bottom right, straight colour. Between
        // pixels they are read premultiplied, so a clear pixel's colour counts for
        // nothing, and made straight again.
        let mut tap = [[0.0f32; 4]; 9];
        for t in 0..9 {
            let ox = t as i32 % 3 - 1;
            let oy = t as i32 / 3 - 1;
            if whole {
                tap[t].copy_from_slice(a.at(x + ox, y + oy));
                continue;
            }
            let fx = x as f32 + ox as f32 * k.step;
            let fy = y as f32 + oy as f32 * k.step;
            let x0 = fx.floor();
            let y0 = fy.floor();
            let tx = fx - x0;
            let ty = fy - y0;
            let (ix, iy) = (trunc_i32(x0), trunc_i32(y0));
            let corner = [a.at(ix, iy), a.at(ix + 1, iy), a.at(ix, iy + 1), a.at(ix + 1, iy + 1)];
            let mut m = [0.0f32; 4];
            for c in 0..4 {
                let mut pre = [0.0f32; 4];
                for q in 0..4 {
                    pre[q] = if c == 3 { corner[q][3] } else { corner[q][c] * corner[q][3] };
                }
                m[c] = (pre[0] * (1.0 - tx) + pre[1] * tx) * (1.0 - ty) + (pre[2] * (1.0 - tx) + pre[3] * tx) * ty;
            }
            if m[3] > 0.0 {
                tap[t] = [m[0] / m[3], m[1] / m[3], m[2] / m[3], m[3]];
            }
        }
        // What a clear neighbour lends: the pixel's own colour, or for a clear
        // pixel the colour of its neighbours, each by how much of it there is.
        let mut lend = [own[0], own[1], own[2]];
        if own[3] <= 0.0 {
            let mut sum = [0.0f32; 3];
            let mut total = 0.0f32;
            for t in 0..9 {
                for c in 0..3 {
                    sum[c] += tap[t][c] * tap[t][3];
                }
                total += tap[t][3];
            }
            if !(total > 0.0) {
                return;
            }
            for c in 0..3 {
                lend[c] = sum[c] / total;
            }
        }
        let mut colour = [0.0f32; 3];
        let mut alpha = 0.0f32;
        for t in 0..9 {
            let shows = tap[t][3] > 0.0;
            for c in 0..3 {
                colour[c] += k.w[t] * if shows { tap[t][c] } else { lend[c] };
            }
            alpha += k.w[t] * tap[t][3];
        }
        for c in 0..3 {
            let mut out = colour[c] / k.divide;
            if k.absolute {
                out = out.abs();
            }
            out = max(0.0, out + k.offset);
            d[c] = out + (own[c] - out) * k.blend;
        }
        if k.alpha {
            let mut out = alpha / k.divide;
            if k.absolute {
                out = out.abs();
            }
            out = clamp(out, 0.0, 1.0);
            d[3] = out + (own[3] - out) * k.blend;
        }
    });
    0
}
static KERNEL_PARAMETERS: Shared<[Parameter; 17]> = Shared([
    choice(c"kernel", c"Kernel", c"Custom\nSharpen\nSharpen More\nSoften\nEdges\nEmboss", 6, 1),
    group(c"Weights", true),
    number(c"topLeft", c"Top Left", -100.0, 100.0, 0.0, 1.0, None, None),
    number(c"top", c"Top", -100.0, 100.0, 0.0, 1.0, None, None),
    number(c"topRight", c"Top Right", -100.0, 100.0, 0.0, 1.0, None, None),
    number(c"left", c"Left", -100.0, 100.0, 0.0, 1.0, None, None),
    number(c"middle", c"Middle", -100.0, 100.0, 1.0, 1.0, None, None),
    number(c"right", c"Right", -100.0, 100.0, 0.0, 1.0, None, None),
    number(c"bottomLeft", c"Bottom Left", -100.0, 100.0, 0.0, 1.0, None, None),
    number(c"bottom", c"Bottom", -100.0, 100.0, 0.0, 1.0, None, None),
    number(c"bottomRight", c"Bottom Right", -100.0, 100.0, 0.0, 1.0, None, None),
    group_end(),
    number(c"divide", c"Divide By", -1000.0, 1000.0, 0.0, 1.0, None, None),
    number(c"offset", c"Offset", -100.0, 100.0, 0.0, 1.0, Some(c" %"), None),
    toggle(c"absolute", c"Absolute Values", false, None),
    toggle(c"alpha", c"Filter Alpha", false, None),
    number(c"blend", c"Blend with Original", 0.0, 100.0, 0.0, 1.0, Some(c" %"), None),
]);

static KERNEL_HELP: Shared<[*const c_char; 17]> = Shared([
    c"A ready kernel, or Custom to set the nine weights yourself".as_ptr(),
    c"How much each neighbour counts, laid out as they lie round the pixel (Custom only)".as_ptr(),
    c"The neighbour up and to the left".as_ptr(),
    c"The neighbour above".as_ptr(),
    c"The neighbour up and to the right".as_ptr(),
    c"The neighbour to the left".as_ptr(),
    c"The pixel itself".as_ptr(),
    c"The neighbour to the right".as_ptr(),
    c"The neighbour down and to the left".as_ptr(),
    c"The neighbour below".as_ptr(),
    c"The neighbour down and to the right".as_ptr(),
    std::ptr::null(),
    c"What the weighted sum is divided by: 0 divides by the weights' own sum (or by 1 when they add up to 0)".as_ptr(),
    c"Added to every colour after the division: lifts kernels such as Edges off black".as_ptr(),
    c"Turns negative results positive, so edges show on both sides".as_ptr(),
    c"Filters the layer's alpha too, so its shape changes with the picture: it can grow by a pixel".as_ptr(),
    c"How much of the picture as it was comes back".as_ptr(),
]);

const KERNEL_SHADER: &str = concat!(
    "vec4 kfAt(ivec2 q){return wavyPixel(clamp(q,ivec2(0),ivec2(sourceSize)-1));}",
    "vec4 kfPre(ivec2 q){vec4 t=kfAt(q);return vec4(t.rgb*t.a,t.a);}",
    "vec4 kfTap(vec2 at,int ox,int oy,float st){if(st==1.)return kfAt(ivec2(at)+ivec2(ox,oy));",
    "float fx=at.x+float(ox)*st,fy=at.y+float(oy)*st,x0=floor(fx),y0=floor(fy),tx=fx-x0,ty=fy-y0;",
    "ivec2 i=ivec2(int(x0),int(y0));",
    "vec4 m=(kfPre(i)*(1.-tx)+kfPre(i+ivec2(1,0))*tx)*(1.-ty)+(kfPre(i+ivec2(0,1))*(1.-tx)+kfPre(i+ivec2(1,1))*tx)*ty;",
    "return m.a>0.?vec4(m.rgb/m.a,m.a):vec4(0.);}",
    "vec4 wavyEffect(vec4 v,vec2 p,vec2 s){",
    "int kernel=clamp(int(floor(values[0]+.5)),0,5);",
    "float ready[45]=float[45](0.,-1.,0.,-1.,5.,-1.,0.,-1.,0.,-1.,-1.,-1.,-1.,9.,-1.,-1.,-1.,-1.,1.,2.,1.,2.,4.,2.,1.,2.,1.,",
    "-1.,-1.,-1.,-1.,8.,-1.,-1.,-1.,-1.,-2.,-1.,0.,-1.,1.,1.,0.,1.,2.);",
    "float w[9];float sum=0.;for(int t=0;t<9;++t){w[t]=kernel==0?clamp(values[1+t],-100.,100.):ready[(kernel-1)*9+t];sum+=w[t];}",
    "float divide=kernel==0?clamp(values[10],-1000.,1000.):0.;if(divide==0.)divide=abs(sum)>1e-6?sum:1.;",
    "float lift=clamp(values[11],-100.,100.)/100.,blend=clamp(values[14],0.,100.)/100.;",
    "bool absolute=values[12]>.5,filterAlpha=values[13]>.5;if(v.a<=0.&&!filterAlpha)return v;",
    "float st=wavyScale>0.?wavyScale:1.;vec2 at=p-.5;vec4 tap[9];",
    "for(int t=0;t<9;++t)tap[t]=kfTap(at,t-3*(t/3)-1,t/3-1,st);",
    "vec3 lend=v.rgb;if(v.a<=0.){vec3 sumC=vec3(0.);float total=0.;",
    "for(int t=0;t<9;++t){sumC+=tap[t].rgb*tap[t].a;total+=tap[t].a;}if(!(total>0.))return v;lend=sumC/total;}",
    "vec3 colour=vec3(0.);float alpha=0.;",
    "for(int t=0;t<9;++t){colour+=w[t]*(tap[t].a>0.?tap[t].rgb:lend);alpha+=w[t]*tap[t].a;}",
    "vec3 o=colour/divide;if(absolute)o=abs(o);o=max(vec3(0.),o+lift);o=o+(v.rgb-o)*blend;float a=v.a;",
    "if(filterAlpha){float f=alpha/divide;if(absolute)f=abs(f);f=clamp(f,0.,1.);a=f+(v.a-f)*blend;}",
    "return vec4(o,a);}",
    "\0"
);


// ---- Paint Strokes ---------------------------------------------------------------------------
// The picture painted over in short brush strokes, each the colour of the
// picture where it lies: an impressionist canvas, a painted backdrop. One
// stroke starts in each square of a grid laid from the middle of the layer's
// box, so a denser or broader paint spreads out of the middle; each is
// turned by Angle (or along the picture's lines), streaked by its bristles
// and laid in a random order over the others. The strokes are drawn one by
// one into bands of rows, in the same order in every band, so the picture is
// the same however the work is shared out.
const PS_LENGTH: usize = 0;
const PS_WIDTH: usize = 1;
const PS_DENSITY: usize = 2;
const PS_ANGLE: usize = 3;
const PS_VARIATION: usize = 4;
const PS_FOLLOW: usize = 5;
const PS_SCATTER: usize = 6;
const PS_BRISTLES: usize = 7;
const PS_SURFACE: usize = 8;
const PS_BLEND: usize = 9;
const PS_SEED: usize = 10;
const PS_OVER_PICTURE: i32 = 0;
const PS_ON_CLEAR: i32 = 1;
const PS_ON_WHITE: i32 = 2;
struct PaintLook {
    length: f64,
    width: f64,
    cell: f64, // raster pixels
    angle: f64,
    variation: f64, // radians
    follow: bool,
    scatter: f32,
    bristles: f32,
    blend: f32,
    surface: i32,
    seed: u32,
}
fn paint_look(v: &[f32], scale: f64) -> PaintLook {
    let length = clamp(f64::from(value(v, PS_LENGTH, 18.0)), 1.0, 300.0) * scale;
    let width = clamp(f64::from(value(v, PS_WIDTH, 6.0)), 1.0, 100.0) * scale;
    PaintLook {
        length,
        width,
        cell: max(2.0f64, width * 100.0 / clamp(f64::from(value(v, PS_DENSITY, 100.0)), 10.0, 400.0)),
        angle: f64::from(value(v, PS_ANGLE, 45.0)) * 3.14159265358979323846 / 180.0,
        variation: clamp(f64::from(value(v, PS_VARIATION, 15.0)), 0.0, 180.0) * 3.14159265358979323846 / 180.0,
        follow: value(v, PS_FOLLOW, 0.0) >= 0.5,
        scatter: clamp(divided(v, PS_SCATTER, 100.0, 100.0), 0.0, 1.0),
        bristles: clamp(divided(v, PS_BRISTLES, 30.0, 100.0), 0.0, 1.0),
        surface: clamp(lround(value(v, PS_SURFACE, 0.0)), 0, 3),
        blend: clamp(divided(v, PS_BLEND, 0.0, 100.0), 0.0, 1.0),
        seed: clamp(lround(value(v, PS_SEED, 1.0)), 0, 100000) as u32,
    }
}
unsafe extern "C" fn paint_inert(v: *const f32, n: i32) -> i32 {
    i32::from(clamp(divided(values(v, n), PS_BLEND, 0.0, 100.0), 0.0, 1.0) >= 1.0)
}
/// A stroke reaches past its middle by up to 0.6 of the Length and half the
/// Width, and its middle strays half a square from the square's.
unsafe extern "C" fn paint_reach(v: *const f32, n: i32, _scale: f64) -> f64 {
    let k = paint_look(values(v, n), 1.0);
    ((k.length * 0.6 + k.width * 0.5 + k.cell * 0.5 * f64::from(k.scatter) + 2.0) / 8.0).ceil() * 8.0
}
/// The colour from the middle of any stroke that covers it, and with Follow
/// Edges the picture half a stroke round that middle, for the way it runs.
unsafe extern "C" fn paint_reads(v: *const f32, n: i32, scale: f64, _: *const Context) -> f64 {
    let k = paint_look(values(v, n), 1.0);
    paint_reach(v, n, scale) + if k.follow { k.length * 0.5 + 3.0 } else { 0.0 }
}
unsafe extern "C" fn paint_process(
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
    let k = paint_look(v, if context.scale > 0.0 { context.scale } else { 1.0 });
    if k.blend >= 1.0 {
        return 0;
    }
    let (mut bx, mut by, mut bw, mut bh) = (context.box_x, context.box_y, context.box_width, context.box_height);
    if !(bw > 0.0 && bh > 0.0) {
        bx = 0.0;
        by = 0.0;
        bw = f64::from(width);
        bh = f64::from(height);
    }
    // The picture as it was: what the strokes take their colours from.
    let rows = Pixels::new(pixels, stride);
    let line = width as usize * 4;
    let kept = copy_of(rows, width, height, &context);
    let source = kept.as_slice();
    let luma = {
        #[inline(always)]
        |x: i32, y: i32| -> f32 {
            let at = clamp(y, 0, height - 1) as usize * line + clamp(x, 0, width - 1) as usize * 4;
            let p = &source[at..at + 4];
            0.2126 * p[0] + 0.7152 * p[1] + 0.0722 * p[2]
        }
    };
    // A stroke for every square over the raster, the squares counted either
    // way from the middle of the layer's box.
    let (mx, my) = (bx + bw / 2.0, by + bh / 2.0);
    let i0 = trunc_f64_i32((-mx / k.cell).floor()).wrapping_sub(1);
    let j0 = trunc_f64_i32((-my / k.cell).floor()).wrapping_sub(1);
    let across = trunc_f64_i32(((f64::from(width) - mx) / k.cell).ceil()).wrapping_add(2).wrapping_sub(i0);
    let down = trunc_f64_i32(((f64::from(height) - my) / k.cell).ceil()).wrapping_add(2).wrapping_sub(j0);
    let total = max(0, across) as usize * max(0, down) as usize;
    let mut made = vec![paint::Stroke::default(); total];
    let mut depths = vec![!0u32; total];
    let base_x = k.angle.cos();
    let base_y = k.angle.sin();
    let reach_out = clamp(lround_f64(k.length * 0.5), 3, 32);
    {
        let made_out = Slots::new(&mut made);
        let depths_out = Slots::new(&mut depths);
        let (k, luma) = (&k, &luma);
        for_rows(&context, total as i32, #[inline(always)] |begin, end| {
            for q in begin..end {
                let r = q / across;
                let c = q % across;
                let i = i0 + c;
                let j = j0 + r;
                let cx = mx + (f64::from(i) + 0.5 + f64::from(k.scatter) * (f64::from(rain_hash(i, j, k.seed, 1)) - 0.5)) * k.cell;
                let cy = my + (f64::from(j) + 0.5 + f64::from(k.scatter) * (f64::from(rain_hash(i, j, k.seed, 2)) - 0.5)) * k.cell;
                if !(cx >= 0.0 && cy >= 0.0 && cx < f64::from(width) && cy < f64::from(height)) {
                    continue;
                }
                let px = trunc_f64_i32(cx);
                let py = trunc_f64_i32(cy);
                let at = py as usize * line + px as usize * 4;
                let p = &source[at..at + 4];
                if !(p[3] > 1e-4) {
                    continue;
                }
                // Its way: Angle, or along the lines of the picture where they are
                // strong, each stroke then turned its own way. The lines are measured
                // two pixels out, for fine ones, and half a stroke out, for any edge
                // the stroke would reach across; the stronger counts.
                let mut angle_here = k.angle;
                if k.follow {
                    let sobel = {
                        #[inline(always)]
                        |d: i32| -> (f64, f64, f64) {
                            let gx = f64::from(
                                luma(px + d, py - d) + 2.0 * luma(px + d, py) + luma(px + d, py + d)
                                    - luma(px - d, py - d)
                                    - 2.0 * luma(px - d, py)
                                    - luma(px - d, py + d),
                            ) / 8.0;
                            let gy = f64::from(
                                luma(px - d, py + d) + 2.0 * luma(px, py + d) + luma(px + d, py + d)
                                    - luma(px - d, py - d)
                                    - 2.0 * luma(px, py - d)
                                    - luma(px + d, py - d),
                            ) / 8.0;
                            (gx, gy, gx * gx + gy * gy)
                        }
                    };
                    let (wide_x, wide_y, wide) = sobel(reach_out);
                    let (mut gx, mut gy, near) = sobel(2);
                    if wide > near {
                        gx = wide_x;
                        gy = wide_y;
                    }
                    let strength = (gx * gx + gy * gy).sqrt();
                    if strength > 1e-6 {
                        let mut ex = -gy / strength;
                        let mut ey = gx / strength;
                        if ex * base_x + ey * base_y < 0.0 {
                            ex = -ex;
                            ey = -ey;
                        }
                        let t = clamp(strength / 0.1, 0.0, 1.0);
                        let w = t * t * (3.0 - 2.0 * t);
                        let mx = base_x * (1.0 - w) + ex * w;
                        let my = base_y * (1.0 - w) + ey * w;
                        if mx * mx + my * my > 1e-12 {
                            angle_here = my.atan2(mx);
                        }
                    }
                }
                let theta = angle_here + k.variation * (2.0 * f64::from(rain_hash(i, j, k.seed, 3)) - 1.0);
                // SAFETY: entry q of both tables, this worker's alone.
                let s = unsafe { made_out.at(q as usize) };
                s.x = cx as f32;
                s.y = cy as f32;
                s.dx = theta.cos() as f32;
                s.dy = theta.sin() as f32;
                s.half = (k.length * (0.8 + 0.4 * f64::from(rain_hash(i, j, k.seed, 4))) * 0.5) as f32;
                s.radius = (k.width * 0.5) as f32;
                // (Finite, so that none of it is nothing.)
                s.colour = std::array::from_fn(|c| clamp(p[c], -1e30, 1e30));
                for h in 0..6 {
                    s.hairs[h] = rain_hash(i, j, k.seed, 16 + h as u32);
                }
                let reach_y = f64::from(s.dy).abs() * f64::from(s.half) + f64::from(s.radius) + 1.0;
                s.top = max(0, trunc_f64_i32((cy - reach_y).floor()));
                s.bottom = min(height - 1, trunc_f64_i32((cy + reach_y).ceil()));
                s.measure();
                // Laid in a random order: by a number of 24 bits, then by square.
                unsafe { *depths_out.at(q as usize) = (rain_hash(i, j, k.seed, 5) * 16777216.0) as u32 };
            }
        });
    }
    // That order, sorted twelve bits at a time; each pass keeps the order it
    // was given among equals, so the squares' own order settles ties.
    let mut order: Vec<u32> = Vec::with_capacity(total);
    for q in 0..total {
        if depths[q] != !0u32 {
            order.push(q as u32);
        }
    }
    let mut sorted = vec![0u32; order.len()];
    for shift in [0u32, 12] {
        let mut start = vec![0usize; 4097];
        for &q in &order {
            start[((depths[q as usize] >> shift) & 4095) as usize + 1] += 1;
        }
        for b in 1..start.len() {
            start[b] += start[b - 1];
        }
        for &q in &order {
            let key = ((depths[q as usize] >> shift) & 4095) as usize;
            sorted[start[key]] = q;
            start[key] += 1;
        }
        std::mem::swap(&mut order, &mut sorted);
    }
    let bands = paint::Bands::new(&made, &order, height);
    let (made, bands, k) = (&made, &bands, &k);
    for_rows(&context, height, #[inline(always)] |begin, end| {
        // The surface the strokes are laid on.
        if k.surface != PS_OVER_PICTURE {
            for y in begin..end {
                // SAFETY: row y of the host's picture, this worker's alone.
                let o = unsafe { rows.floats(y, line) };
                let cover_y = clamp(min(f64::from(y) + 1.0, by + bh) - max(f64::from(y), by), 0.0, 1.0);
                for (x, o) in o.chunks_exact_mut(4).enumerate() {
                    let cover_x = clamp(min(x as f64 + 1.0, bx + bw) - max(x as f64, bx), 0.0, 1.0);
                    let a = if k.surface == PS_ON_CLEAR { 0.0 } else { (cover_x * cover_y) as f32 };
                    let c = if k.surface == PS_ON_WHITE { a } else { 0.0 };
                    o[0] = c;
                    o[1] = c;
                    o[2] = c;
                    o[3] = a;
                }
            }
        }
        // SAFETY: rows begin..end of the host's picture, this worker's alone.
        unsafe { paint::lay(rows, width, begin, end, k.bristles, made, bands) };
        if k.blend > 0.0 {
            for y in begin..end {
                // SAFETY: row y of the host's picture, this worker's alone.
                let o = unsafe { rows.floats(y, line) };
                let was = &source[y as usize * line..y as usize * line + line];
                for c in 0..line {
                    o[c] += (was[c] - o[c]) * k.blend;
                }
            }
        }
    });
    0
}
static PAINT_PARAMETERS: Shared<[Parameter; 11]> = Shared([
    number(c"length", c"Stroke Length", 1.0, 300.0, 18.0, 0.5, Some(c" px"), None),
    number(c"width", c"Stroke Width", 1.0, 100.0, 6.0, 0.5, Some(c" px"), None),
    number(c"density", c"Density", 10.0, 400.0, 100.0, 1.0, Some(c" %"), None),
    angle(c"angle", c"Angle", 45.0, None),
    number(c"variation", c"Angle Variation", 0.0, 180.0, 15.0, 1.0, Some(c"°"), None),
    toggle(c"follow", c"Follow Edges", false, None),
    number(c"scatter", c"Scatter", 0.0, 100.0, 100.0, 1.0, Some(c" %"), None),
    number(c"bristles", c"Bristles", 0.0, 100.0, 30.0, 1.0, Some(c" %"), None),
    choice(c"surface", c"Paint Surface", c"Over the Picture\nOn Clear\nOn White\nOn Black", 4, 0),
    number(c"blend", c"Blend with Original", 0.0, 100.0, 0.0, 1.0, Some(c" %"), None),
    number(c"seed", c"Seed", 0.0, 100000.0, 1.0, 1.0, None, None),
]);

static PAINT_HELP: Shared<[*const c_char; 11]> = Shared([
    c"How long each stroke is, in layer pixels".as_ptr(),
    c"How broad each stroke is, in layer pixels".as_ptr(),
    c"How many strokes there are: at 100 % one starts in every square as wide as a stroke".as_ptr(),
    c"Which way the strokes run".as_ptr(),
    c"How far each stroke may turn from the Angle, either way".as_ptr(),
    c"Lay the strokes along the picture's lines and edges, as a painter follows a shape".as_ptr(),
    c"How far each stroke strays from its place in the grid".as_ptr(),
    c"Streaks along each stroke, as a brush's hairs leave them".as_ptr(),
    c"What the strokes are laid on: the picture itself, clear, white or black (over the layer's box)".as_ptr(),
    c"How much of the picture as it was comes back".as_ptr(),
    c"Another number lays the strokes another way".as_ptr(),
]);


// ---- Pencil Sketch ---------------------------------------------------------------------------
// The picture drawn in pencil on paper: its outlines traced where the tone
// changes, its shadows hatched -- one way, or crossed as they deepen -- with
// lines that wander a little as a hand's do and press harder here and lighter
// there, the paper's tooth showing through. The tone is the picture over
// white paper, so a layer's own edge is outlined too, the line reaching out
// past it, and so is the layer's own shape whatever its colour (a white
// shape on white paper too) -- but not the edge of its box where the picture
// is cut off there (a video filling the frame, an Effect Layer, a figure cut
// at the waist): past the box a solid edge pixel carries on as if the picture
// did. The outline is a Sobel gradient of the tone and of the alpha, the
// steeper of the two, read at whole-pixel steps half a
// Line Width apart; the hatching is worked out pixel by pixel from where the
// pixel lies from the middle of the layer's box (so Spacing spreads the lines
// out of the middle and Angle turns them about it), so the processor and the
// card draw the same. With Boil the hand's wander and the paper are dealt
// again a few times a second, as in a drawn cartoon.
const SK_WIDTH: usize = 0;
const SK_LINES: usize = 1;
const SK_DETAIL: usize = 2;
const SK_HATCHING: usize = 3;
const SK_SPACING: usize = 4;
const SK_ANGLE: usize = 5;
const SK_WAYS: usize = 6;
const SK_WOBBLE: usize = 7;
const SK_PENCIL: usize = 8;
const SK_PAPER: usize = SK_PENCIL + 4;
const SK_GRAIN: usize = SK_PAPER + 4;
const SK_COLOUR: usize = SK_GRAIN + 1;
const SK_FILL: usize = SK_COLOUR + 1;
const SK_BOIL: usize = SK_FILL + 1;
const SK_SEED: usize = SK_BOIL + 1;
const SK_AMOUNT: usize = SK_SEED + 1;
/// The picture over white paper, from straight colour: 1 white, 0 black.
fn sketch_tone(o: &[f32]) -> f32 {
    1.0 - o[3] * (1.0 - (0.299 * o[0] + 0.587 * o[1] + 0.114 * o[2]))
}
#[inline(always)]
fn sketch_smooth(t: f32) -> f32 {
    t * t * (3.0 - 2.0 * t)
}
unsafe extern "C" fn sketch_inert(v: *const f32, n: i32) -> i32 {
    i32::from(!(value(values(v, n), SK_AMOUNT, 100.0) > 0.0))
}
unsafe extern "C" fn sketch_varies(v: *const f32, n: i32) -> i32 {
    i32::from(value(values(v, n), SK_BOIL, 0.0) > 0.0 && sketch_inert(v, n) == 0)
}
/// Room for the outline drawn past the layer's edge, in layer pixels, rounded
/// up so dragging Line Width does not resize the raster at every step.
unsafe extern "C" fn sketch_reach(v: *const f32, n: i32, _scale: f64) -> f64 {
    ((clamp(f64::from(value(values(v, n), SK_WIDTH, 2.0)), 0.5, 20.0) * 0.5 + 4.0) / 4.0).ceil() * 4.0
}
/// The pixels whose middles lie in the layer's box, cut to the raster; past
/// them a solid edge pixel stands for the picture beyond. No box: none past.
struct SketchBounds {
    x0: i32,
    y0: i32,
    x1: i32,
    y1: i32,
}
fn sketch_bounds(bx: f32, by: f32, bw: f32, bh: f32, width: i32, height: i32) -> SketchBounds {
    let b = SketchBounds {
        x0: max(0, trunc_i32((bx - 0.5).ceil())),
        y0: max(0, trunc_i32((by - 0.5).ceil())),
        x1: min(width - 1, trunc_i32((bx + bw - 0.5).ceil()).wrapping_sub(1)),
        y1: min(height - 1, trunc_i32((by + bh - 0.5).ceil()).wrapping_sub(1)),
    };
    if b.x0 > b.x1 || b.y0 > b.y1 {
        return SketchBounds { x0: -1000000, y0: -1000000, x1: 1000000, y1: 1000000 };
    }
    b
}
struct SketchLook {
    scale: f32,
    lines: f32,
    threshold: f32,
    hatch: f32,
    spacing: f32,
    wobble: f32,
    grain: f32,
    colour: f32,
    amount: f32,
    pencil: [f32; 4],
    paper: [f32; 4],
    co: [f32; 3],
    si: [f32; 3],
    from: [f32; 3],
    step: i32,
    ways: i32,
    fill: bool,
    seed: u32,
}
/// How fast what is read round each pixel of a run changes there: a Sobel
/// gradient of the eight pixels round it, from the one up and to the left on.
#[inline(always)]
fn sketch_slope(p: &[&Run; 8]) -> Run {
    run(|i| {
        let gx = (p[2][i] + 2.0 * p[4][i] + p[7][i]) - (p[0][i] + 2.0 * p[3][i] + p[5][i]);
        let gy = (p[5][i] + 2.0 * p[6][i] + p[7][i]) - (p[0][i] + 2.0 * p[1][i] + p[2][i]);
        (gx * gx + gy * gy).sqrt() / 4.0
    })
}
/// One set of the hatching's lines over a run of a row, as strong as `weight`
/// says: how much of the paper each pixel of it leaves is taken from `kept`.
#[inline(always)]
fn sketch_hatch(k: &SketchLook, j: usize, xx: &Run, yy: f32, weight: &Run, kept: &mut Run) {
    let (co, si, across) = (k.co[j], k.si[j], k.spacing * 5.0);
    let (seed, which, spacing, wobble, scale) = (k.seed, 40 + j as u32, k.spacing, k.wobble, k.scale);
    let noise = hashed(&run(|i| xx[i] / across), &[yy / across; RUN], #[inline(always)] |x, y| rain_hash(x, y, seed, which));
    let u = run(|i| (xx[i] * co + yy * si) / spacing + wobble * 0.35 * (noise[i] * 2.0 - 1.0));
    // Pressed harder and lighter along each line, line by line.
    let pressed = run(|i| {
        let along = (yy * co - xx[i] * si) / (spacing * 4.0);
        let ai = along.floor();
        let af = sketch_smooth(along - ai);
        let ai = whole_of(ai);
        let key = whole_of((u[i] + 0.5).floor()).wrapping_mul(3).wrapping_add(j as i32);
        let h0 = rain_hash(ai, key, seed, 50);
        let h1 = rain_hash(ai.wrapping_add(1), key, seed, 50);
        0.55 + 0.45 * (h0 + (h1 - h0) * af)
    });
    for i in 0..RUN {
        let d = (u[i] - (u[i] + 0.5).floor()).abs();
        let half = max(0.5f32, scale * (0.4 + 0.8 * weight[i]));
        let cover = clamp(half - d * spacing + 0.5, 0.0, 1.0);
        kept[i] *= if weight[i] > 0.0 { 1.0 - cover * weight[i] * pressed[i] } else { 1.0 };
    }
}
fn sketch_look(v: &[f32], context: &Context) -> SketchLook {
    let scale = if context.scale > 0.0 { context.scale as f32 } else { 1.0 };
    let ways = clamp(rain_whole(value(v, SK_WAYS, 1.0)), 0, 2);
    let angle = value(v, SK_ANGLE, 45.0);
    let (mut co, mut si) = ([1.0f32, 0.0, 0.0], [0.0f32; 3]);
    for j in 0..3 {
        (co[j], si[j]) = exact_turn(angle + if j == 1 { 90.0 } else if j == 2 { 45.0 } else { 0.0 });
    }
    let (mut pencil, mut paper) = ([0.0f32; 4], [0.0f32; 4]);
    for c in 0..4 {
        pencil[c] = clamp(value(v, SK_PENCIL + c, if c == 3 { 1.0 } else if c == 2 { 0.18 } else { 0.16 }), 0.0, 1.0);
        paper[c] = clamp(value(v, SK_PAPER + c, if c == 3 { 1.0 } else if c == 2 { 0.9 } else if c == 1 { 0.95 } else { 0.97 }), 0.0, 1.0);
    }
    let boil = clamp(value(v, SK_BOIL, 0.0), 0.0, 24.0);
    let mut tick = 0;
    if boil > 0.0 {
        let x = context.seconds as f32 * boil;
        tick = trunc_i32((x + max(1e-6f32, x.abs() * 4e-7)).floor());
    }
    SketchLook {
        scale,
        step: max(1, rain_whole(clamp(value(v, SK_WIDTH, 2.0), 0.5, 20.0) * scale * 0.5)),
        lines: clamp(value(v, SK_LINES, 100.0), 0.0, 300.0) / 100.0,
        threshold: 0.02 + 0.3 * (1.0 - clamp(value(v, SK_DETAIL, 50.0), 0.0, 100.0) / 100.0),
        hatch: clamp(value(v, SK_HATCHING, 80.0), 0.0, 100.0) / 100.0,
        spacing: max(clamp(value(v, SK_SPACING, 6.0), 2.0, 50.0) * scale, 1.0f32),
        ways,
        co,
        si,
        from: [0.3, if ways == 1 { 0.55 } else { 0.5 }, 0.7],
        wobble: clamp(value(v, SK_WOBBLE, 30.0), 0.0, 100.0) / 100.0,
        pencil,
        paper,
        grain: clamp(value(v, SK_GRAIN, 35.0), 0.0, 100.0) / 100.0,
        colour: clamp(value(v, SK_COLOUR, 0.0), 0.0, 100.0) / 100.0,
        fill: value(v, SK_FILL, 0.0) > 0.5,
        // On purpose: wrapping, as the C++ unsigned arithmetic does.
        seed: (clamp(rain_whole(value(v, SK_SEED, 1.0)), 0, 1000000) as u32).wrapping_mul(7919).wrapping_add((tick as u32).wrapping_mul(104729)),
        amount: clamp(value(v, SK_AMOUNT, 100.0), 0.0, 100.0) / 100.0,
    }
}
unsafe extern "C" fn sketch_process(
    pixels: *mut c_void,
    width: i32,
    height: i32,
    stride: i32,
    v: *const f32,
    n: i32,
    context: *const Context,
) -> i32 {
    let Some((v, context)) = begin(v, n, context) else { return 1 };
    if width <= 0 || height <= 0 || sketch_inert(v.as_ptr(), n) != 0 {
        return 0;
    }
    let k = sketch_look(v, &context);
    let place = raster_place(&context, width, height);
    let (mut bx, mut by, mut bw, mut bh) = (context.box_x, context.box_y, context.box_width, context.box_height);
    if !(bw > 0.0 && bh > 0.0) {
        bx = 0.0;
        by = 0.0;
        bw = f64::from(place.width);
        bh = f64::from(place.height);
    }
    let (box_x, box_y, box_w, box_h) = (bx as f32, by as f32, bw as f32, bh as f32);
    // Where the hatching and the paper's tooth are measured from: the middle
    // of the box, as the card works it out.
    let (middle_x, middle_y) = (box_x + box_w * 0.5, box_y + box_h * 0.5);
    let (w, h) = (width as usize, height as usize);
    let count = w * h;
    let rows = Pixels::new(pixels, stride);
    // The tone and the alpha of every pixel, read round each one for the outline.
    let mut kept_tone = Scratch::new(count * 2);
    let planes = Shared32(kept_tone.as_mut_ptr());
    for_rows(&context, height, #[inline(always)] |begin, end| {
        for y in begin..end {
            // SAFETY: row y of the picture and of both planes, this worker's alone.
            let s = unsafe { &*rows.floats(y, w * 4) };
            let t = unsafe { std::slice::from_raw_parts_mut(planes.at(y as usize * w), w) };
            let a = unsafe { std::slice::from_raw_parts_mut(planes.at(count + y as usize * w), w) };
            for x in 0..w {
                t[x] = sketch_tone(&s[x * 4..x * 4 + 4]);
                a[x] = s[x * 4 + 3];
            }
        }
    });
    let all = kept_tone.as_slice();
    let (tone, alpha) = (&all[..count], &all[count..]);
    // The pixels whose middles lie in the box, within the raster.
    let b = sketch_bounds(box_x, box_y, box_w, box_h, width, height);
    // A pixel's tone and alpha, as the outline reads them.
    let tone_at = |x: i32, y: i32| -> (f32, f32) {
        if x < b.x0 || y < b.y0 || x > b.x1 || y > b.y1 {
            let e = clamp(y, b.y0, b.y1) as usize * w + clamp(x, b.x0, b.x1) as usize;
            if alpha[e] >= 0.5 {
                return (tone[e], alpha[e]);
            }
        }
        if x < 0 || y < 0 || x >= width || y >= height {
            return (1.0, 0.0);
        }
        let i = y as usize * w + x as usize;
        (tone[i], alpha[i])
    };
    let s = k.step;
    let (k, tone_at) = (&k, &tone_at);
    each_row(rows, width, height, &context, #[inline(always)] |y, row0| {
        let py = (place.y + y) as f32 + 0.5;
        let yy = py - middle_y;
        let in_y = clamp(min(py - box_y, box_y + box_h - py) + 0.5, 0.0, 1.0);
        let row = y as usize * w;
        for (block, line) in row0.chunks_mut(RUN * 4).enumerate() {
            let first = (block * RUN) as i32;
            let px = run(|i| (place.x + first + i as i32) as f32 + 0.5);
            let xx = run(|i| px[i] - middle_x);
            // The outline: how fast the tone or the alpha changes, read half a
            // Line Width round -- straight off the planes where all of it lies in
            // the box and the raster.
            let round = [(-s, -s), (0, -s), (s, -s), (-s, 0), (s, 0), (-s, s), (0, s), (s, s)];
            let within = first - s >= max(b.x0, 0) && first + RUN as i32 - 1 + s <= min(b.x1, width - 1) && y - s >= max(b.y0, 0) && y + s <= min(b.y1, height - 1);
            let (slope_of_tone, slope_of_alpha) = if within {
                let read = |plane: &[f32]| {
                    sketch_slope(&round.map(#[inline(always)] |(dx, dy)| {
                        let at = (y + dy) as usize * w + (first + dx) as usize;
                        plane[at..at + RUN].first_chunk::<RUN>().expect("a run")
                    }))
                };
                (read(tone), read(alpha))
            } else {
                let (mut tones, mut alphas) = ([[0.0f32; RUN]; 8], [[0.0f32; RUN]; 8]);
                for (n, (dx, dy)) in round.into_iter().enumerate() {
                    for i in 0..RUN {
                        (tones[n][i], alphas[n][i]) = tone_at(first + i as i32 + dx, y + dy);
                    }
                }
                (sketch_slope(&tones.each_ref()), sketch_slope(&alphas.each_ref()))
            };
            let edge = run(|i| min(1.0, clamp((max(slope_of_tone[i], slope_of_alpha[i]) - k.threshold) * 6.0, 0.0, 1.0) * k.lines));
            // The hatching: one set of lines a way, each coming in as the tone darkens.
            let mut dark = [0.0f32; RUN];
            for (dark, tone) in dark.iter_mut().zip(&tone[row + first as usize..row + min(w, first as usize + RUN)]) {
                *dark = 1.0 - tone;
            }
            let mut kept = [1.0f32; RUN];
            for j in 0..=k.ways as usize {
                let weight = run(|i| clamp((dark[i] - k.from[j]) / 0.2, 0.0, 1.0) * k.hatch);
                if any(|i| weight[i] > 0.0) {
                    sketch_hatch(k, j, &xx, yy, &weight, &mut kept);
                }
            }
            // The paper's tooth: the paper a shade darker here and there, and the
            // graphite catching on it unevenly.
            let gy_i = whole_of(yy.floor());
            let g1 = run(|i| rain_hash(whole_of(xx[i].floor()), gy_i, k.seed, 61));
            let g2 = run(|i| rain_hash(whole_of(xx[i].floor()), gy_i, k.seed, 62));
            let inked = run(|i| (1.0 - (1.0 - edge[i]) * kept[i]) * (1.0 - k.grain * 0.5 * g2[i]) * k.pencil[3]);
            // The picture's own colours, a channel after another.
            let mut whole_run = [0.0f32; RUN * 4];
            whole_run[..line.len()].copy_from_slice(line);
            let mut own = [[0.0f32; RUN]; 4];
            for (i, o) in whole_run.as_chunks::<4>().0.iter().enumerate() {
                for c in 0..4 {
                    own[c][i] = o[c];
                }
            }
            let fill = if k.fill { 1.0f32 } else { 0.0 };
            let under = run(|i| {
                let in_x = clamp(min(px[i] - box_x, box_x + box_w - px[i]) + 0.5, 0.0, 1.0);
                k.paper[3] * max(own[3][i], fill * (in_x * in_y))
            });
            let made = run(|i| {
                let sa = inked[i] + under[i] * (1.0 - inked[i]);
                own[3][i] + (sa - own[3][i]) * k.amount
            });
            for c in 0..3 {
                let (pencil, paper) = (k.pencil[c], k.paper[c]);
                own[c] = run(|i| {
                    let pen = pencil + (own[c][i] * 0.75 - pencil) * k.colour;
                    let sketched = pen * inked[i] + paper * (1.0 - k.grain * 0.1 * g1[i]) * (under[i] * (1.0 - inked[i]));
                    let was = own[c][i] * own[3][i];
                    let there = made[i] > 0.0;
                    let shown = clamp((was + (sketched - was) * k.amount) / (if there { made[i] } else { 1.0 }), 0.0, 1.0);
                    if there { shown } else { 0.0 }
                });
            }
            own[3] = run(|i| if made[i] > 0.0 { made[i] } else { 0.0 });
            for (i, o) in whole_run.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                for c in 0..4 {
                    o[c] = own[c][i];
                }
            }
            line.copy_from_slice(&whole_run[..line.len()]);
        }
    });
    0
}
const SKETCH_SHADER: &str = concat!(
    "int syDiv(float q,float d){int k=int(floor(q/d));if(float(k+1)*d<=q)++k;else if(float(k)*d>q)--k;return k;}void syTurn(float deg,out float co,out float si){float d=deg-360.*floor(deg/360.),q=floor(d/90.+.5);if(abs(d-q*90.)<1e-4){int k=int(q)==4?0:int(q);co=k==0?1.:k==2?-1.:0.;si=k==1?1.:k==3?-1.:0.;return;}float a=d*.0174532925199433;co=cos(a);si=sin(a);}uint syHash(uint a,uint b,uint c,uint d){uint h=a*2654435761u^b*374761393u^c*668265263u^d*2246822519u;h=(h^(h>>13u))*1274126177u;return h^(h>>16u);}",
    "uint skScramble(uint h){h^=h>>16u;h*=0x7feb352du;h^=h>>15u;h*=0x846ca68bu;h^=h>>16u;return h;}",
    "float skHash(int a,int b,uint seed,uint which){uint h=skScramble(uint(a)*0x9E3779B1u^",
    "skScramble(uint(b)*0x85EBCA6Bu+which*0x27D4EB2Fu)^skScramble(seed+0x165667B1u));return float(h>>8u)/16777216.;}",
    "int skWhole(float v){return int(v<0.?-floor(-v+.5):floor(v+.5));}",
    "float skToneOf(vec4 c){return 1.-c.a*(1.-(.299*c.r+.587*c.g+.114*c.b));}",
    "vec2 skAt(ivec2 q,ivec4 b){if(q.x<b.x||q.y<b.y||q.x>b.z||q.y>b.w){",
    "vec4 e=wavyPixel(ivec2(clamp(q.x,b.x,b.z),clamp(q.y,b.y,b.w)));if(e.a>=.5)return vec2(skToneOf(e),e.a);}",
    "vec4 c=wavyPixel(q);return vec2(skToneOf(c),c.a);}",
    "float skSmooth(float t){return t*t*(3.-2.*t);}",
    "float skNoise(float px,float py,uint seed,uint which){float ix=floor(px),iy=floor(py);",
    "float fx=skSmooth(px-ix),fy=skSmooth(py-iy);int x=int(ix),y=int(iy);",
    "float a=skHash(x,y,seed,which),b=skHash(x+1,y,seed,which),c=skHash(x,y+1,seed,which),d=skHash(x+1,y+1,seed,which);",
    "float top=a+(b-a)*fx,low=c+(d-c)*fx;return (top+(low-top)*fy)*2.-1.;}",
    "vec4 wavyEffect(vec4 v,vec2 p,vec2 s){",
    "float amount=clamp(values[21],0.,100.)/100.;if(!(amount>0.))return v;",
    "float sc=wavyScale>0.?wavyScale:1.;vec4 box=wavyBox;if(!(box.z>0.&&box.w>0.))box=vec4(0.,0.,s);ivec2 at=ivec2(p);",
    "ivec4 b=ivec4(max(0,int(ceil(box.x-.5))),max(0,int(ceil(box.y-.5))),",
    "min(int(s.x)-1,int(ceil(box.x+box.z-.5))-1),min(int(s.y)-1,int(ceil(box.y+box.w-.5))-1));",
    "if(b.x>b.z||b.y>b.w)b=ivec4(-1000000,-1000000,1000000,1000000);",
    "int k=max(1,skWhole(clamp(values[0],.5,20.)*sc*.5));",
    "vec2 tl=skAt(at+ivec2(-k,-k),b),tt=skAt(at+ivec2(0,-k),b),tr=skAt(at+ivec2(k,-k),b);",
    "vec2 l=skAt(at+ivec2(-k,0),b),r=skAt(at+ivec2(k,0),b);",
    "vec2 bl=skAt(at+ivec2(-k,k),b),bb=skAt(at+ivec2(0,k),b),br=skAt(at+ivec2(k,k),b);",
    "vec2 gx=(tr+2.*r+br)-(tl+2.*l+bl),gy=(bl+2.*bb+br)-(tl+2.*tt+tr);",
    "float mag=max(sqrt(gx.x*gx.x+gy.x*gy.x)/4.,sqrt(gx.y*gx.y+gy.y*gy.y)/4.);",
    "float lines=clamp(values[1],0.,300.)/100.,thr=.02+.3*(1.-clamp(values[2],0.,100.)/100.);",
    "float edge=min(1.,clamp((mag-thr)*6.,0.,1.)*lines);",
    "vec4 o=wavyPixel(at);float dark=1.-skToneOf(o);",
    "float hatch=clamp(values[3],0.,100.)/100.,spacing=max(clamp(values[4],2.,50.)*sc,1.);",
    "int ways=clamp(skWhole(values[6]),0,2);float wob=clamp(values[7],0.,100.)/100.;",
    "float boil=clamp(values[19],0.,24.);int tick=0;",
    "if(boil>0.){float x=wavySeconds*boil;tick=int(floor(x+max(1e-6,abs(x)*4e-7)));}",
    "uint seed=uint(clamp(skWhole(values[20]),0,1000000))*7919u+uint(tick)*104729u;",
    "float X=p.x-(box.x+box.z*.5),Y=p.y-(box.y+box.w*.5);float kept=1.;",
    "for(int j=0;j<3;++j){if(j>ways)break;",
    "float from=j==0?.3:j==1?(ways==1?.55:.5):.7;",
    "float weight=clamp((dark-from)/.2,0.,1.)*hatch;if(!(weight>0.))continue;",
    "float co,si;syTurn(values[5]+(j==1?90.:j==2?45.:0.),co,si);",
    "float across=spacing*5.;float u=(X*co+Y*si)/spacing+wob*.35*skNoise(X/across,Y/across,seed,uint(40+j));",
    "float line=floor(u+.5),d=abs(u-line);",
    "float along=(Y*co-X*si)/(spacing*4.),ai=floor(along),af=skSmooth(along-ai);int li=int(line);",
    "float h0=skHash(int(ai),li*3+j,seed,50u),h1=skHash(int(ai)+1,li*3+j,seed,50u);",
    "float pressed=.55+.45*(h0+(h1-h0)*af);",
    "float hw=max(.5,sc*(.4+.8*weight));float cover=clamp(hw-d*spacing+.5,0.,1.);",
    "kept*=1.-cover*weight*pressed;}",
    "float ink=1.-(1.-edge)*kept;",
    "int gxI=int(floor(X)),gyI=int(floor(Y));float g1=skHash(gxI,gyI,seed,61u),g2=skHash(gxI,gyI,seed,62u);",
    "float grain=clamp(values[16],0.,100.)/100.;",
    "vec4 pencil=clamp(vec4(values[8],values[9],values[10],values[11]),0.,1.);",
    "vec4 paper=clamp(vec4(values[12],values[13],values[14],values[15]),0.,1.);",
    "float inked=ink*(1.-grain*.5*g2)*pencil.a;",
    "float pc=clamp(values[17],0.,100.)/100.;vec3 pen=pencil.rgb+(o.rgb*.75-pencil.rgb)*pc;",
    "vec3 paperC=paper.rgb*(1.-grain*.1*g1);",
    "float inX=clamp(min(p.x-box.x,box.x+box.z-p.x)+.5,0.,1.),inY=clamp(min(p.y-box.y,box.y+box.w-p.y)+.5,0.,1.);",
    "float under=paper.a*max(o.a,(values[18]>.5?1.:0.)*(inX*inY));",
    "float sa=inked+under*(1.-inked);float oa=o.a;float fa=oa+(sa-oa)*amount;if(!(fa>0.))return vec4(0.);",
    "vec3 sketched=pen*inked+paperC*(under*(1.-inked));vec3 own=o.rgb*oa;",
    "return vec4(clamp((own+(sketched-own)*amount)/fa,0.,1.),fa);}",
    "\0"
);

static SKETCH_PARAMETERS: Shared<[Parameter; 16]> = Shared([
    number(c"width", c"Line Width", 0.5, 20.0, 2.0, 0.1, Some(c" px"), None),
    number(c"lines", c"Outlines", 0.0, 300.0, 100.0, 1.0, Some(c" %"), None),
    number(c"detail", c"Detail", 0.0, 100.0, 50.0, 1.0, Some(c" %"), None),
    number(c"hatching", c"Hatching", 0.0, 100.0, 80.0, 1.0, Some(c" %"), None),
    number(c"spacing", c"Hatch Spacing", 2.0, 50.0, 6.0, 0.5, Some(c" px"), None),
    angle(c"angle", c"Hatch Angle", 45.0, None),
    choice(c"ways", c"Hatch Directions", c"One\nCrossed\nThree", 3, 1),
    number(c"wobble", c"Wobble", 0.0, 100.0, 30.0, 1.0, Some(c" %"), None),
    color(c"pencil", c"Pencil", 0.16, 0.16, 0.18, 1.0),
    color(c"paper", c"Paper", 0.97, 0.95, 0.9, 1.0),
    number(c"grain", c"Paper Grain", 0.0, 100.0, 35.0, 1.0, Some(c" %"), None),
    number(c"colour", c"Picture Colour", 0.0, 100.0, 0.0, 1.0, Some(c" %"), None),
    toggle(c"fill", c"Fill With Paper", false, None),
    number(c"boil", c"Boil", 0.0, 24.0, 0.0, 1.0, Some(c" fps"), None),
    number(c"seed", c"Seed", 0.0, 10000.0, 1.0, 1.0, None, None),
    number(c"amount", c"Amount", 0.0, 100.0, 100.0, 1.0, Some(c" %"), None),
]);

static SKETCH_HELP: Shared<[*const c_char; 16]> = Shared([
    c"How thick the outlines are, in layer pixels".as_ptr(),
    c"How dark the outlines are drawn: 0 leaves them out".as_ptr(),
    c"How faint a change in tone still gets an outline: more draws more of the picture's detail".as_ptr(),
    c"How dark the hatched shadows get: 0 leaves the shading out".as_ptr(),
    c"How far apart the hatched lines are, in layer pixels".as_ptr(),
    c"Which way the first lines of hatching run".as_ptr(),
    c"How many ways the hatching runs: one way, crossed as the shadows deepen, or three ways in the darkest parts".as_ptr(),
    c"How much the hatched lines wander, as a hand's do".as_ptr(),
    c"The pencil's colour; a clearer one draws fainter".as_ptr(),
    c"The paper's colour; a clear paper leaves only the pencil".as_ptr(),
    c"How much the paper's tooth shows: in the paper, and in the graphite catching on it".as_ptr(),
    c"How much of the picture's own colour the pencil takes, as coloured pencils would".as_ptr(),
    c"Paper over the layer's whole box, its clear parts too, not just where the layer is".as_ptr(),
    c"How many times a second the hand's wander and the paper are dealt again, as in a drawn cartoon: 0 keeps the drawing still".as_ptr(),
    c"Another drawing: the same picture hatched with other wanders".as_ptr(),
    c"How much of the sketch is laid over the picture".as_ptr(),
]);


// ---- Watercolor ------------------------------------------------------------------------------
// The picture painted in watercolour on paper. It is softened into washes by
// the bell Glass and Gooey stand on -- three boxes across and three down, each
// a third of Wash Size each way -- and laid down again a few washes deep: a
// wash wherever the softened picture is so dark, cut with a clean edge that
// lies smooth between pixels as Gooey's does, its pigment pooled along that
// edge as it dried, darker in a band Edge Width wide. Between the edges the
// tone is flattened to the washes' steps; with Wetness it flows on as wet
// paint does, the edges going soft and pooling less. The paint's own outline
// is the softened alpha cut the same way, further out with Bleed, and pools
// too. Noise wanders the edges (Wobble, Flow Size), lays the pigment thicker
// here and thinner there (Blooms) and settles it in the paper's tooth
// (Granulation), the paper showing its texture (Paper Texture). More pigment
// takes away more of what the colour already takes away, so white paper stays
// white and a red stays red. Past the layer's box a solid edge pixel carries
// on as if the picture did, as Pencil Sketch has it, so a picture cut off by
// its box (a video filling the frame) is painted to that edge with nothing
// pooled along it, and the paint is cut there. The noise is laid from the
// middle of the box, so it keeps its place on the layer and Flow Size grows it
// out of the layer's middle; Boil deals it again a few times a second. On the
// card a pass for each box and a last one for the painting.
const WC_SIZE: usize = 0;
const WC_WASHES: usize = 1;
const WC_WET: usize = 2;
const WC_EDGES: usize = 3;
const WC_EDGE_WIDTH: usize = 4;
const WC_WOBBLE: usize = 5;
const WC_FLOW: usize = 6;
const WC_BLEED: usize = 7;
const WC_BLOOMS: usize = 8;
const WC_GRAIN: usize = 9;
const WC_PAPER: usize = 10;
const WC_TEXTURE: usize = WC_PAPER + 4;
const WC_FILL: usize = WC_TEXTURE + 1;
const WC_BOIL: usize = WC_FILL + 1;
const WC_SEED: usize = WC_BOIL + 1;
const WC_AMOUNT: usize = WC_SEED + 1;
struct WatercolorLook {
    rho: f32,
    sigma: f32,
    reach: f32,
    hard: f32,
    shock: f32,
    rim: f32,
    tone_wander: f32,
    edge_wander: f32,
    threshold: f32,
    blooms: f32,
    grain: f32,
    texture: f32,
    amount: f32,
    paper: [f32; 4],
    // Worked out once: the noises' steps a layer pixel, and what the edges divide by.
    per_flow: f32,
    per_third: f32,
    per_wander: f32,
    per_bloom: f32,
    per_swirl: f32,
    per_tooth: f32,
    per_grain: f32,
    per_cut: f32,
    per_rim: f32,
    washes: i32,
    fill: bool,
    seed: u32,
}
fn watercolor_look(v: &[f32], context: &Context) -> WatercolorLook {
    let scale = if context.scale > 0.0 { context.scale as f32 } else { 1.0 };
    let rho = clamp(value(v, WC_SIZE, 10.0), 0.0, 200.0) * scale / 3.0;
    // The softening's spread (three boxes' worth), and how far it ramps an
    // edge out each way, near enough.
    let sigma = (rho * (rho + 1.0)).sqrt();
    let reach = 2.0 * sigma + 1.0;
    let washes = clamp(rain_whole(value(v, WC_WASHES, 3.0)), 0, 8);
    let wet = clamp(value(v, WC_WET, 35.0), 0.0, 100.0) / 100.0;
    let hard = 1.0 - wet;
    let shock = min(1.0f32, 2.0 * hard);
    let cut = scale * (1.0 + 8.0 * wet * wet);
    let rim = clamp(value(v, WC_EDGES, 100.0), 0.0, 200.0) / 100.0 * (1.0 - 0.75 * wet);
    let rim_width = max(clamp(value(v, WC_EDGE_WIDTH, 2.5), 0.5, 20.0) * scale, 0.25f32);
    let wobble = clamp(value(v, WC_WOBBLE, 40.0), 0.0, 100.0) / 100.0;
    let flow = max(clamp(value(v, WC_FLOW, 60.0), 4.0, 500.0) * scale, 1.0f32);
    let default_paper = [0.98f32, 0.97, 0.94, 1.0];
    let mut paper = [0.0f32; 4];
    for c in 0..4 {
        paper[c] = clamp(value(v, WC_PAPER + c, default_paper[c]), 0.0, 1.0);
    }
    let boil = clamp(value(v, WC_BOIL, 0.0), 0.0, 24.0);
    let mut tick = 0;
    if boil > 0.0 {
        let x = context.seconds as f32 * boil;
        tick = trunc_i32((x + max(1e-6f32, x.abs() * 4e-7)).floor());
    }
    WatercolorLook {
        rho,
        sigma,
        reach,
        hard,
        shock,
        rim,
        tone_wander: wobble * 0.1,
        edge_wander: wobble * 0.35,
        threshold: 0.5 - 0.4 * (clamp(value(v, WC_BLEED, 30.0), 0.0, 100.0) / 100.0),
        blooms: clamp(value(v, WC_BLOOMS, 35.0), 0.0, 100.0) / 100.0,
        grain: clamp(value(v, WC_GRAIN, 40.0), 0.0, 100.0) / 100.0,
        texture: clamp(value(v, WC_TEXTURE, 30.0), 0.0, 100.0) / 100.0,
        amount: clamp(value(v, WC_AMOUNT, 100.0), 0.0, 100.0) / 100.0,
        paper,
        per_flow: 1.0 / flow,
        per_third: 3.0 / flow,
        per_wander: 1.0 / (1.5 * flow),
        per_bloom: 1.0 / (2.0 * flow),
        per_swirl: 1.0 / (0.7 * flow),
        per_tooth: 1.0 / (5.0 * scale),
        per_grain: 1.0 / (2.0 * scale),
        per_cut: 1.0 / cut,
        per_rim: 1.0 / rim_width,
        washes,
        fill: value(v, WC_FILL, 0.0) > 0.5,
        // On purpose: wrapping, as the C++ unsigned arithmetic does.
        seed: (clamp(rain_whole(value(v, WC_SEED, 1.0)), 0, 1000000) as u32).wrapping_mul(7919).wrapping_add((tick as u32).wrapping_mul(104729)),
    }
}
unsafe extern "C" fn watercolor_inert(v: *const f32, n: i32) -> i32 {
    i32::from(!(value(values(v, n), WC_AMOUNT, 100.0) > 0.0))
}
unsafe extern "C" fn watercolor_varies(v: *const f32, n: i32) -> i32 {
    i32::from(value(values(v, n), WC_BOIL, 0.0) > 0.0 && watercolor_inert(v, n) == 0)
}
/// Room for the softened picture spreading past the layer's edge -- as far as
/// the paint can run -- in layer pixels, rounded up so dragging Wash Size does
/// not resize the raster at every step.
unsafe extern "C" fn watercolor_reach(v: *const f32, n: i32, _scale: f64) -> f64 {
    ((clamp(f64::from(value(values(v, n), WC_SIZE, 10.0)), 0.0, 200.0) + 16.0) / 8.0).ceil() * 8.0
}
/// The softened picture, Wash Size round each of its pixels, read from past the
/// ramps the softening left: twice their width away.
unsafe extern "C" fn watercolor_reads(v: *const f32, n: i32, _scale: f64, _: *const Context) -> f64 {
    let size = clamp(f64::from(value(values(v, n), WC_SIZE, 10.0)), 0.0, 200.0);
    let rho = size / 3.0;
    size + 4.0 * (rho * (rho + 1.0)).sqrt() + 8.0
}
unsafe extern "C" fn watercolor_passes(v: *const f32, n: i32, context: *const Context) -> i32 {
    let scale = match Context::read(context) {
        Some(c) if c.scale > 0.0 => c.scale as f32,
        _ => 1.0,
    };
    let rho = clamp(value(values(v, n), WC_SIZE, 10.0), 0.0, 200.0) * scale / 3.0;
    if !(rho > 0.0) {
        return 1;
    }
    if rho > GLASS_CARD_REACH {
        0
    } else {
        7
    }
}
/// Edge Width with nothing pooled; Flow Size with nothing to wander or bloom.
unsafe extern "C" fn watercolor_controls(v: *const f32, n: i32, parameter: i32) -> u32 {
    let v = values(v, n);
    if parameter == WC_EDGE_WIDTH as i32 && !(value(v, WC_EDGES, 100.0) > 0.0) {
        return WFX_CONTROL_DIMMED;
    }
    if parameter == WC_FLOW as i32 && !(value(v, WC_WOBBLE, 40.0) > 0.0) && !(value(v, WC_BLOOMS, 35.0) > 0.0) {
        return WFX_CONTROL_DIMMED;
    }
    0
}
/// Pencil Sketch's smooth noise in -1..1 at a run of places, and with `CLIMB` how fast
/// it climbs across and down, a step of its lattice being one: (noise, across, down).
#[inline(always)]
fn watercolor_noise<const CLIMB: bool>(px: &Run, py: f32, seed: u32, which: u32) -> (Run, Run, Run) {
    let iy = py.floor();
    let y = whole_of(iy);
    let ty = py - iy;
    let fy = sketch_smooth(ty);
    let (mut n, mut across, mut down) = ([0.0f32; RUN], [0.0f32; RUN], [0.0f32; RUN]);
    for i in 0..RUN {
        let ix = px[i].floor();
        let x = whole_of(ix);
        let tx = px[i] - ix;
        let fx = sketch_smooth(tx);
        let a = rain_hash(x, y, seed, which);
        let b = rain_hash(x.wrapping_add(1), y, seed, which);
        let c = rain_hash(x, y.wrapping_add(1), seed, which);
        let d = rain_hash(x.wrapping_add(1), y.wrapping_add(1), seed, which);
        let top = a + (b - a) * fx;
        let low = c + (d - c) * fx;
        n[i] = (top + (low - top) * fy) * 2.0 - 1.0;
        if CLIMB {
            across[i] = 12.0 * tx * (1.0 - tx) * ((b - a) + ((d - c) - (b - a)) * fy);
            down[i] = 12.0 * ty * (1.0 - ty) * (low - top);
        }
    }
    (n, across, down)
}
/// Where a field barely climbs it is taken to climb this much a pixel, as
/// Gooey's alpha is.
const WATERCOLOR_FLAT: f32 = 0.002;
/// How dark the softened picture's own colour is, straight, whatever its alpha:
/// 0 white, 1 black; 0 where it is clear.
fn watercolor_tone(s: &[f32]) -> f32 {
    if s[3] > 0.0 {
        clamp(1.0 - (0.299 * s[0] + 0.587 * s[1] + 0.114 * s[2]) / s[3], 0.0, 1.0)
    } else {
        0.0
    }
}
/// The softened picture as the painting reads it: whole pixels, premultiplied,
/// each with its tone; clear past the raster.
struct WatercolorSource<'a> {
    pixels: &'a [f32],
    tones: &'a [f32],
    w: i32,
    h: i32,
}
impl WatercolorSource<'_> {
    fn at(&self, x: i32, y: i32) -> &[f32] {
        static CLEAR: [f32; 4] = [0.0; 4];
        if x < 0 || y < 0 || x >= self.w || y >= self.h {
            &CLEAR
        } else {
            let i = (y as usize * self.w as usize + x as usize) * 4;
            &self.pixels[i..i + 4]
        }
    }
    fn tone(&self, x: i32, y: i32) -> f32 {
        if x < 0 || y < 0 || x >= self.w || y >= self.h {
            0.0
        } else {
            self.tones[y as usize * self.w as usize + x as usize]
        }
    }
    /// Between pixels, mixed from the four round.
    #[inline(always)]
    fn between(&self, qx: f32, qy: f32, q: &mut [f32; 4]) {
        let ix = qx.floor();
        let iy = qy.floor();
        let fx = qx - ix;
        let fy = qy - iy;
        let i0 = trunc_i32(ix);
        let j0 = trunc_i32(iy);
        let s00 = self.at(i0, j0);
        let s10 = self.at(i0.wrapping_add(1), j0);
        let s01 = self.at(i0, j0.wrapping_add(1));
        let s11 = self.at(i0.wrapping_add(1), j0.wrapping_add(1));
        for ch in 0..4 {
            let top = s00[ch] + (s10[ch] - s00[ch]) * fx;
            let low = s01[ch] + (s11[ch] - s01[ch]) * fx;
            q[ch] = top + (low - top) * fy;
        }
    }
}
/// What a pixel is painted with, before the paint gathers in the paper.
#[derive(Clone, Copy, Default)]
struct WatercolorPaint {
    /// How much of the pixel the paint covers, and paint or paper; and how much
    /// of the paint has not pooled.
    cover: f32,
    extent: f32,
    unpooled: f32,
    /// What it lets through of each colour, laid once, and how many times over it
    /// is laid.
    lets: [f32; 3],
    more: f32,
}
/// Whether a pixel is clear all round: no paint, whatever the noise (the edge,
/// worked out with nothing to cut), so the paper alone if anything.
#[inline(always)]
fn watercolor_clear(k: &WatercolorLook, src: &WatercolorSource, x: i32, y: i32, in_box: f32) -> bool {
    !(src.at(x, y)[3] > 0.0)
        && !(src.at(x - 1, y)[3] > 0.0)
        && !(src.at(x + 1, y)[3] > 0.0)
        && !(src.at(x, y - 1)[3] > 0.0)
        && !(src.at(x, y + 1)[3] > 0.0)
        && !(clamp(0.5 + -k.threshold / WATERCOLOR_FLAT * k.per_cut, 0.0, 1.0) > 0.0)
        && !(k.fill && in_box > 0.0)
}
/// The paint at a pixel: in_box how much of it the box covers, and carried whether
/// it lies past the box where a solid edge pixel carries the picture on; wander the
/// noise its edges wander by, and wx and wy how fast that climbs.
#[inline(always)]
fn watercolor_paint(k: &WatercolorLook, src: &WatercolorSource, x: i32, y: i32, in_box: f32, carried: bool, [wander, wx, wy]: [f32; 3]) -> WatercolorPaint {
    if watercolor_clear(k, src, x, y, in_box) {
        return WatercolorPaint::default();
    }
    let c = src.at(x, y);
    let l = src.at(x - 1, y);
    let r = src.at(x + 1, y);
    let u = src.at(x, y - 1);
    let d = src.at(x, y + 1);
    // The paint's own edge. Where the softened alpha ramps, the alpha the paint
    // stands for is the one a ramp's width further in, past the softening: a
    // solid shape's, or a shadow's. The edge is cut where the softened alpha
    // comes to Bleed's share of that, wandered where it is part way, a
    // Wetness-soft edge wide, and pooled inside it.
    let a = c[3];
    let ax0 = (r[3] - l[3]) * 0.5;
    let ay0 = (d[3] - u[3]) * 0.5;
    let rise_a = max((ax0 * ax0 + ay0 * ay0).sqrt(), WATERCOLOR_FLAT);
    let ramp_a = clamp((rise_a * k.sigma - 0.03) / 0.07, 0.0, 1.0);
    let inwards = ramp_a * ramp_a * (3.0 - 2.0 * ramp_a);
    // (Between pixels at no distance is the pixel itself, to the bit: taken as it is.)
    let mut held = [c[0], c[1], c[2], c[3]];
    if inwards > 0.0 {
        src.between(
            x as f32 + ax0 / rise_a * k.reach * inwards,
            y as f32 + ay0 / rise_a * k.reach * inwards,
            &mut held,
        );
    }
    let stands = max(held[3], 0.1f32);
    let part = min(a / stands, 1.0f32);
    let partway = 4.0 * part * (1.0 - part);
    let stretch = 1.0 + k.edge_wander * wander * 4.0 * (1.0 - 2.0 * part);
    let ax = ax0 / stands * stretch + k.edge_wander * partway * wx;
    let ay = ay0 / stands * stretch + k.edge_wander * partway * wy;
    let slope_a = max((ax * ax + ay * ay).sqrt(), WATERCOLOR_FLAT);
    let inside_a = (part + k.edge_wander * partway * wander - k.threshold) / slope_a;
    let mut cover = clamp(0.5 + inside_a * k.per_cut, 0.0, 1.0);
    let band_a = 1.0 - clamp(inside_a * k.per_rim, 0.0, 1.0);
    let mut unpooled = 1.0 - cover * band_a;
    if carried {
        cover *= in_box;
    }
    let extent = max(cover, if k.fill { in_box } else { 0.0 });
    if !(extent > 0.0) {
        return WatercolorPaint::default();
    }
    // The washes: each where the wandered tone passes its step, cut and pooled
    // the same way.
    let tone = src.tone(x, y);
    let wandered = tone + k.tone_wander * wander;
    let tl = src.tone(x - 1, y);
    let tr = src.tone(x + 1, y);
    let tu = src.tone(x, y - 1);
    let td = src.tone(x, y + 1);
    let gx = (tr - tl) * 0.5 + k.tone_wander * wx;
    let gy = (td - tu) * 0.5 + k.tone_wander * wy;
    let per_slope = 1.0 / max((gx * gx + gy * gy).sqrt(), WATERCOLOR_FLAT);
    let mut laid = 0.0f32;
    for i in 1..=k.washes {
        let inside = (wandered - (i as f32 - 0.5) / k.washes as f32) * per_slope;
        let wash = clamp(0.5 + inside * k.per_cut, 0.0, 1.0);
        let band = 1.0 - clamp(inside * k.per_rim, 0.0, 1.0);
        laid += wash;
        unpooled *= 1.0 - wash * band;
    }
    // The colour with the softening's ramps taken back out. Across an edge in
    // the tone -- found where its rise turns over, wandered as the washes are --
    // the colour from past the ramp on either side, mixed as the edge covers the
    // pixel; where the alpha ramps, the colour from further in. So a wash keeps
    // its own colour right up to its edge, and its strength: what the picture
    // is there, straight, and how much of it covers the paper.
    let hx = (tr - tl) * 0.5;
    let hy = (td - tu) * 0.5;
    let rise = max((hx * hx + hy * hy).sqrt(), WATERCOLOR_FLAT);
    let per_rise = 1.0 / rise;
    let fxx = tr + tl - 2.0 * tone;
    let fyy = td + tu - 2.0 * tone;
    let fxy = (src.tone(x + 1, y + 1) - src.tone(x + 1, y - 1) - src.tone(x - 1, y + 1) + src.tone(x - 1, y - 1)) * 0.25;
    let bend = (fxx * hx * hx + 2.0 * fxy * hx * hy + fyy * hy * hy) * (per_rise * per_rise);
    let across = (-bend * k.sigma * k.sigma + k.tone_wander * wander) * per_rise;
    let strong = clamp((rise * k.sigma - 0.015) / 0.035, 0.0, 1.0);
    let push = strong * strong * (3.0 - 2.0 * strong) * k.shock;
    let nx = hx * per_rise;
    let ny = hy * per_rise;
    let light = -clamp(k.reach + across, 0.0, 2.0 * k.reach) * push;
    let deep = clamp(k.reach - across, 0.0, 2.0 * k.reach) * push;
    let mix = clamp(0.5 + across * k.per_cut, 0.0, 1.0);
    let mut s = [0.0f32; 4];
    let mut q1 = [c[0], c[1], c[2], c[3]];
    let mut q2 = [c[0], c[1], c[2], c[3]];
    if push > 0.0 {
        src.between(x as f32 + nx * light, y as f32 + ny * light, &mut q1);
        src.between(x as f32 + nx * deep, y as f32 + ny * deep, &mut q2);
    }
    for ch in 0..4 {
        s[ch] = q1[ch] + (q2[ch] - q1[ch]) * mix;
        s[ch] += (held[ch] - s[ch]) * inwards;
    }
    let beyond = s[3] > 0.02;
    let from = if beyond { s } else { [c[0], c[1], c[2], c[3]] };
    let body = max(a, if beyond { s[3] } else { 0.0 });
    let mut hue = [0.0f32; 3];
    for ch in 0..3 {
        hue[ch] = if from[3] > 0.0 { clamp(from[ch] / from[3], 0.0, 1.0) } else { 0.0 };
    }
    let dark = 1.0 - (0.299 * hue[0] + 0.587 * hue[1] + 0.114 * hue[2]);
    // As much pigment as the washes lay: the colour's own darkness stepped.
    let steps = if k.washes > 0 { laid / k.washes as f32 } else { dark };
    let painted = dark + (steps - dark) * k.hard;
    WatercolorPaint { cover, extent, unpooled, lets: hue.map(|h| h * body + (1.0 - body)), more: if dark > 1e-4 { painted / dark } else { 1.0 } }
}
/// A run of pixels of a row painted, premultiplied: xx and yy are their places from
/// the middle of the box. The noise and the paint's gathering are worked out several
/// pixels at once, what it is painted with a pixel at a time between them.
#[inline(always)]
fn watercolor_run(k: &WatercolorLook, src: &WatercolorSource, x: i32, y: i32, xx: &Run, yy: f32, in_box: &Run, carried: &[u8], out: &mut [Run; 4]) {
    *out = [[0.0; RUN]; 4];
    if (0..carried.len()).all(|i| watercolor_clear(k, src, x + i as i32, y, in_box[i])) {
        return;
    }
    // The wander: two layers of noise, and how fast they climb a layer pixel.
    let noise = {
        #[inline(always)]
        |per: f32, which: u32| watercolor_noise::<false>(&run(|i| xx[i] * per), yy * per, k.seed, which).0
    };
    let (n1, n1x, n1y) = watercolor_noise::<true>(&run(|i| xx[i] * k.per_flow), yy * k.per_flow, k.seed, 70);
    let (n2, n2x, n2y) = watercolor_noise::<true>(&run(|i| xx[i] * k.per_third), yy * k.per_third, k.seed, 71);
    let wander = run(|i| (n1[i] + 0.5 * n2[i]) / 1.5);
    let wx = run(|i| (n1x[i] + 1.5 * n2x[i]) * k.per_wander);
    let wy = run(|i| (n1y[i] + 1.5 * n2y[i]) * k.per_wander);
    let (mut cover, mut extent, mut unpooled, mut more) = ([0.0f32; RUN], [0.0f32; RUN], [0.0f32; RUN], [1.0f32; RUN]);
    let mut lets = [[1.0f32; RUN]; 3];
    for (i, &carried) in carried.iter().enumerate() {
        let p = watercolor_paint(k, src, x + i as i32, y, in_box[i], carried != 0, [wander[i], wx[i], wy[i]]);
        (cover[i], extent[i], unpooled[i], more[i]) = (p.cover, p.extent, p.unpooled, p.more);
        for c in 0..3 {
            lets[c][i] = p.lets[c];
        }
    }
    if !any(|i| extent[i] > 0.0) {
        return;
    }
    // Denser where it pooled and in the blooms, settled in the paper's tooth.
    let (b1, b2, t1, t2) = (noise(k.per_bloom, 72), noise(k.per_swirl, 73), noise(k.per_tooth, 74), noise(k.per_grain, 75));
    let bloom = run(|i| (b1[i] + 0.5 * b2[i]) / 1.5);
    let tooth = run(|i| 0.5 + 0.5 * (0.6 * t1[i] + 0.4 * t2[i]));
    let density = run(|i| 1.0 + k.rim * (1.0 - unpooled[i]) + k.blooms * 0.6 * bloom[i] + k.grain * (0.5 - tooth[i]));
    for t in &mut lets {
        for i in 0..RUN {
            let laid = quick::exp(quick::ln(f64::from(max(t[i], 1e-6f32))) * f64::from(more[i])) as f32;
            let laid = if more[i] == 1.0 { t[i] } else { laid };
            t[i] = clamp(laid * (1.0 - (1.0 - laid) * (density[i] - 1.0)), 0.0, 1.0);
        }
    }
    let lowest = run(|i| min(min(min(1.0f32, lets[0][i]), lets[1][i]), lets[2][i]));
    // On the paper, and the paper alone past the paint with Paper Under; on a
    // clear paper the pigment alone, as much of it as darkens.
    let shade = run(|i| 1.0 - k.texture * 0.15 * (1.0 - tooth[i]));
    let pa = k.paper[3];
    for ch in 0..3 {
        let (t, paper) = (&lets[ch], k.paper[ch]);
        out[ch] = run(|i| {
            let on = cover[i] * (pa * paper * shade[i] * t[i] + (1.0 - pa) * (t[i] - lowest[i])) + (extent[i] - cover[i]) * pa * paper * shade[i];
            if extent[i] > 0.0 { on } else { 0.0 }
        });
    }
    out[3] = run(|i| cover[i] * (pa + (1.0 - pa) * (1.0 - lowest[i])) + (extent[i] - cover[i]) * pa);
}
unsafe extern "C" fn watercolor_process(
    pixels: *mut c_void,
    width: i32,
    height: i32,
    stride: i32,
    v: *const f32,
    n: i32,
    context: *const Context,
) -> i32 {
    let Some((v, context)) = begin(v, n, context) else { return 1 };
    if width <= 0 || height <= 0 || watercolor_inert(v.as_ptr(), n) != 0 {
        return 0;
    }
    let k = watercolor_look(v, &context);
    let place = raster_place(&context, width, height);
    let (mut bx, mut by, mut bw, mut bh) = (context.box_x, context.box_y, context.box_width, context.box_height);
    if !(bw > 0.0 && bh > 0.0) {
        bx = 0.0;
        by = 0.0;
        bw = f64::from(place.width);
        bh = f64::from(place.height);
    }
    let (box_x, box_y, box_w, box_h) = (bx as f32, by as f32, bw as f32, bh as f32);
    // Where the noise is laid from: the middle of the box, as the card works it out.
    let (middle_x, middle_y) = (box_x + box_w * 0.5, box_y + box_h * 0.5);
    let b = sketch_bounds(box_x, box_y, box_w, box_h, width, height);
    let (w, h) = (width as usize, height as usize);
    let count = w * h;
    let rows = Pixels::new(pixels, stride);
    // The picture, premultiplied, a solid edge pixel carried on past the box;
    // softened across a channel at a time.
    let mut kept_soft = Scratch::new(count * 4);
    let soft = Shared32(kept_soft.as_mut_ptr());
    let mut carried = vec![0u8; count];
    {
        let carried_out = Slots::new(&mut carried);
        let b = &b;
        for_rows(&context, height, #[inline(always)] |begin, end| {
            for y in begin..end {
                // SAFETY: nothing writes the picture in this stage; row y of the
                // soft copy is this worker's alone.
                let s = unsafe { std::slice::from_raw_parts(rows.row_ptr(y) as *const f32, w * 4) };
                let out_y = y < b.y0 || y > b.y1;
                let edge_row = unsafe { std::slice::from_raw_parts(rows.row_ptr(clamp(y, b.y0, b.y1)) as *const f32, w * 4) };
                let to = unsafe { std::slice::from_raw_parts_mut(soft.at(y as usize * w * 4), w * 4) };
                for x in 0..w {
                    let at = y as usize * w + x;
                    let mut from = &s[x * 4..x * 4 + 4];
                    unsafe { *carried_out.at(at) = 0 };
                    if out_y || (x as i32) < b.x0 || (x as i32) > b.x1 {
                        let ex = clamp(x as i32, b.x0, b.x1) as usize;
                        let e = &edge_row[ex * 4..ex * 4 + 4];
                        if e[3] >= 0.5 {
                            from = e;
                            unsafe { *carried_out.at(at) = 1 };
                        }
                    }
                    for c in 0..4 {
                        to[x * 4 + c] = from[c];
                    }
                }
            }
        });
    }
    glass_soften::<4>(soft, w * 4, h, k.rho, false, &context);
    let soft_all: &[f32] = std::slice::from_raw_parts(soft.0, count * 4);
    // Each pixel's tone, read round every pixel the painting works out.
    let mut tones = vec![0.0f32; count];
    {
        let tones_out = Slots::new(&mut tones);
        for_rows(&context, height, #[inline(always)] |begin, end| {
            for y in begin as usize..end as usize {
                for x in 0..w {
                    let at = y * w + x;
                    // SAFETY: entry `at` of the tones, this worker's alone.
                    unsafe { *tones_out.at(at) = watercolor_tone(&soft_all[at * 4..at * 4 + 4]) };
                }
            }
        });
    }
    let src = WatercolorSource { pixels: soft_all, tones: &tones, w: width, h: height };
    let (k, src, carried) = (&k, &src, &carried);
    each_row(rows, width, height, &context, #[inline(always)] |y, line| {
        let py = (place.y + y) as f32 + 0.5;
        let yy = py - middle_y;
        let in_y = clamp(min(py - box_y, box_y + box_h - py) + 0.5, 0.0, 1.0);
        let mut paint = [[0.0f32; RUN]; 4];
        for (block, line) in line.chunks_mut(RUN * 4).enumerate() {
            let left = (block * RUN) as i32;
            let px = run(|i| (place.x + left + i as i32) as f32 + 0.5);
            let in_box = run(|i| clamp(min(px[i] - box_x, box_x + box_w - px[i]) + 0.5, 0.0, 1.0) * in_y);
            let carried = &carried[y as usize * w + left as usize..][..line.len() / 4];
            watercolor_run(k, src, left, y, &run(|i| px[i] - middle_x), yy, &in_box, carried, &mut paint);
            for (i, o) in line.chunks_exact_mut(4).enumerate() {
                for ch in 0..4 {
                    o[ch] += (paint[ch][i] - o[ch]) * k.amount;
                }
            }
        }
    });
    0
}
const WATERCOLOR_SHADER: &str = concat!(
    "uint wcScramble(uint h){h^=h>>16u;h*=0x7feb352du;h^=h>>15u;h*=0x846ca68bu;h^=h>>16u;return h;}",
    "float wcHash(int a,int b,uint seed,uint which){uint h=wcScramble(uint(a)*0x9E3779B1u^",
    "wcScramble(uint(b)*0x85EBCA6Bu+which*0x27D4EB2Fu)^wcScramble(seed+0x165667B1u));return float(h>>8u)/16777216.;}",
    "int wcWhole(float v){return int(v<0.?-floor(-v+.5):floor(v+.5));}",
    "float wcSmooth(float t){return t*t*(3.-2.*t);}",
    "float wcNoise(vec2 q,uint seed,uint which,out vec2 g){vec2 i=floor(q),t=q-i;float fx=wcSmooth(t.x),fy=wcSmooth(t.y);",
    "int x=int(i.x),y=int(i.y);float a=wcHash(x,y,seed,which),b=wcHash(x+1,y,seed,which),",
    "c=wcHash(x,y+1,seed,which),d=wcHash(x+1,y+1,seed,which);float top=a+(b-a)*fx,low=c+(d-c)*fx;",
    "g=vec2(12.*t.x*(1.-t.x)*((b-a)+((d-c)-(b-a))*fy),12.*t.y*(1.-t.y)*(low-top));return (top+(low-top)*fy)*2.-1.;}",
    "float wcTone(vec4 s){return s.a>0.?clamp(1.-(.299*s.r+.587*s.g+.114*s.b)/s.a,0.,1.):0.;}",
    "vec4 wcPre(vec4 c){return vec4(c.rgb*c.a,c.a);}",
    "vec4 wcOrig(ivec2 q,ivec4 b){ivec2 s=ivec2(sourceSize);if(q.x<0||q.y<0||q.x>=s.x||q.y>=s.y)return vec4(0.);",
    "if(q.x<b.x||q.y<b.y||q.x>b.z||q.y>b.w){vec4 e=wavyOriginal(ivec2(clamp(q.x,b.x,b.z),clamp(q.y,b.y,b.w)));",
    "if(e.a>=.5)return wcPre(e);}return wcPre(wavyOriginal(q));}",
    "vec4 wcSoft(ivec2 q,ivec4 b){return wavyPasses==1?wcOrig(q,b):wavyPixel(q);}",
    "vec4 wcAt(vec2 q,ivec4 b){vec2 i=floor(q),f=q-i;ivec2 j=ivec2(i);",
    "vec4 s00=wcSoft(j,b),s10=wcSoft(j+ivec2(1,0),b),s01=wcSoft(j+ivec2(0,1),b),s11=wcSoft(j+ivec2(1,1),b);",
    "vec4 top=s00+(s10-s00)*f.x,low=s01+(s11-s01)*f.x;return top+(low-top)*f.y;}",
    "vec4 wavyEffect(vec4 v,vec2 p,vec2 s){",
    "float sc=wavyScale>0.?wavyScale:1.;vec4 box=wavyBox;if(!(box.z>0.&&box.w>0.))box=vec4(0.,0.,s);ivec2 at=ivec2(p);",
    "ivec4 b=ivec4(max(0,int(ceil(box.x-.5))),max(0,int(ceil(box.y-.5))),",
    "min(int(s.x)-1,int(ceil(box.x+box.z-.5))-1),min(int(s.y)-1,int(ceil(box.y+box.w-.5))-1));",
    "if(b.x>b.z||b.y>b.w)b=ivec4(-1000000,-1000000,1000000,1000000);",
    "float rho=clamp(values[0],0.,200.)*sc/3.;",
    "if(wavyPass<wavyPasses-1){int whole=int(floor(rho));float part=rho-float(whole),across=2.*rho+1.;",
    "ivec2 dir=wavyPass<3?ivec2(1,0):ivec2(0,1);vec4 sum=vec4(0.);",
    "for(int d=-whole;d<=whole;++d)sum+=wavyPass==0?wcOrig(at+dir*d,b):wavyPixel(at+dir*d);",
    "vec4 ends=wavyPass==0?wcOrig(at-dir*(whole+1),b)+wcOrig(at+dir*(whole+1),b)",
    ":wavyPixel(at-dir*(whole+1))+wavyPixel(at+dir*(whole+1));return (sum+part*ends)/across;}",
    "float amount=clamp(values[18],0.,100.)/100.;vec4 o=wavyOriginal(at);float sigma=sqrt(rho*(rho+1.)),reach=2.*sigma+1.;",
    "int washes=clamp(wcWhole(values[1]),0,8);float wet=clamp(values[2],0.,100.)/100.,hard=1.-wet,cut=sc*(1.+8.*wet*wet);",
    "float shock=min(1.,2.*hard);",
    "float rimK=clamp(values[3],0.,200.)/100.*(1.-.75*wet),rimW=max(clamp(values[4],.5,20.)*sc,.25);",
    "float wob=clamp(values[5],0.,100.)/100.,tw=wob*.1,ew=wob*.35,flow=max(clamp(values[6],4.,500.)*sc,1.);",
    "float thr=.5-.4*(clamp(values[7],0.,100.)/100.);",
    "float blooms=clamp(values[8],0.,100.)/100.,grain=clamp(values[9],0.,100.)/100.;",
    "vec4 paper=clamp(vec4(values[10],values[11],values[12],values[13]),0.,1.);float tex=clamp(values[14],0.,100.)/100.;",
    "float boil=clamp(values[16],0.,24.);int tick=0;",
    "if(boil>0.){float x=wavySeconds*boil;tick=int(floor(x+max(1e-6,abs(x)*4e-7)));}",
    "uint seed=uint(clamp(wcWhole(values[17]),0,1000000))*7919u+uint(tick)*104729u;",
    "float perCut=1./cut,perRim=1./rimW;",
    "float X=p.x-(box.x+box.z*.5),Y=p.y-(box.y+box.w*.5);vec2 g1,g2;",
    "float n1=wcNoise(vec2(X,Y)*(1./flow),seed,70u,g1),n2=wcNoise(vec2(X,Y)*(3./flow),seed,71u,g2);",
    "float wn=(n1+.5*n2)/1.5;vec2 wg=(g1+1.5*g2)*(1./(1.5*flow));",
    "vec4 c=wcSoft(at,b),l=wcSoft(at-ivec2(1,0),b),r=wcSoft(at+ivec2(1,0),b),",
    "u=wcSoft(at-ivec2(0,1),b),dn=wcSoft(at+ivec2(0,1),b);",
    "float a=c.a,ax0=(r.a-l.a)*.5,ay0=(dn.a-u.a)*.5,riseA=max(sqrt(ax0*ax0+ay0*ay0),.002);",
    "float rampA=clamp((riseA*sigma-.03)/.07,0.,1.),inwards=rampA*rampA*(3.-2.*rampA);",
    "vec4 held=wcAt(vec2(at)+vec2(ax0,ay0)/riseA*reach*inwards,b);",
    "float stands=max(held.a,.1),part=min(a/stands,1.),partway=4.*part*(1.-part),stretch=1.+ew*wn*4.*(1.-2.*part);",
    "float ax=ax0/stands*stretch+ew*partway*wg.x,ay=ay0/stands*stretch+ew*partway*wg.y;",
    "float slopeA=max(sqrt(ax*ax+ay*ay),.002),insideA=(part+ew*partway*wn-thr)/slopeA;",
    "float cover=clamp(.5+insideA*perCut,0.,1.),bandA=1.-clamp(insideA*perRim,0.,1.),unpooled=1.-cover*bandA;",
    "float inX=clamp(min(p.x-box.x,box.x+box.z-p.x)+.5,0.,1.),inY=clamp(min(p.y-box.y,box.y+box.w-p.y)+.5,0.,1.);",
    "float inBox=inX*inY;",
    "if((at.x<b.x||at.y<b.y||at.x>b.z||at.y>b.w)&&wavyOriginal(ivec2(clamp(at.x,b.x,b.z),clamp(at.y,b.y,b.w))).a>=.5)",
    "cover*=inBox;",
    "float extent=max(cover,values[15]>.5?inBox:0.);vec4 res=vec4(0.);",
    "if(extent>0.){",
    "float tone=wcTone(c),wd=tone+tw*wn,tl=wcTone(l),tr=wcTone(r),tu=wcTone(u),td=wcTone(dn);",
    "float gx=(tr-tl)*.5+tw*wg.x,gy=(td-tu)*.5+tw*wg.y;",
    "float perSlope=1./max(sqrt(gx*gx+gy*gy),.002);float laid=0.;",
    "for(int i=1;i<=8;++i){if(i>washes)break;float inside=(wd-(float(i)-.5)/float(washes))*perSlope;",
    "float wash=clamp(.5+inside*perCut,0.,1.),band=1.-clamp(inside*perRim,0.,1.);laid+=wash;unpooled*=1.-wash*band;}",
    "vec4 ul=wcSoft(at+ivec2(-1,-1),b),ur=wcSoft(at+ivec2(1,-1),b),dl=wcSoft(at+ivec2(-1,1),b),dr=wcSoft(at+ivec2(1,1),b);",
    "float hx=(tr-tl)*.5,hy=(td-tu)*.5,rise=max(sqrt(hx*hx+hy*hy),.002),perRise=1./rise,fxx=tr+tl-2.*tone,fyy=td+tu-2.*tone;",
    "float fxy=(wcTone(dr)-wcTone(ur)-wcTone(dl)+wcTone(ul))*.25;",
    "float bend=(fxx*hx*hx+2.*fxy*hx*hy+fyy*hy*hy)*(perRise*perRise);",
    "float acr=(-bend*sigma*sigma+tw*wn)*perRise;",
    "float strong=clamp((rise*sigma-.015)/.035,0.,1.),push=strong*strong*(3.-2.*strong)*shock;",
    "vec2 nn=vec2(hx,hy)*perRise;float light=-clamp(reach+acr,0.,2.*reach)*push;",
    "float deep=clamp(reach-acr,0.,2.*reach)*push,mixW=clamp(.5+acr*perCut,0.,1.);",
    "vec4 q1=wcAt(vec2(at)+nn*light,b),q2=wcAt(vec2(at)+nn*deep,b),sq=q1+(q2-q1)*mixW;sq+=(held-sq)*inwards;",
    "bool beyond=sq.a>.02;vec4 fr=beyond?sq:c;float body=max(a,beyond?sq.a:0.);",
    "vec3 hue=fr.a>0.?clamp(fr.rgb/fr.a,0.,1.):vec3(0.);float dark=1.-(.299*hue.r+.587*hue.g+.114*hue.b);",
    "float steps=washes>0?laid/float(washes):dark,painted=dark+(steps-dark)*hard;",
    "vec3 t=hue*body+(1.-body);if(dark>1e-4)t=exp2(log2(max(t,vec3(1e-6)))*(painted/dark));",
    "float bloom=(wcNoise(vec2(X,Y)*(1./(2.*flow)),seed,72u,g1)+.5*wcNoise(vec2(X,Y)*(1./(.7*flow)),seed,73u,g1))/1.5;",
    "float tooth=.5+.5*(.6*wcNoise(vec2(X,Y)*(1./(5.*sc)),seed,74u,g1)+.4*wcNoise(vec2(X,Y)*(1./(2.*sc)),seed,75u,g1));",
    "float dens=1.+rimK*(1.-unpooled)+blooms*.6*bloom+grain*(.5-tooth);",
    "t=clamp(t*(1.-(1.-t)*(dens-1.)),0.,1.);float lowest=min(t.r,min(t.g,t.b));",
    "float shade=1.-tex*.15*(1.-tooth),pa=paper.a;",
    "res=vec4(cover*(pa*paper.rgb*shade*t+(1.-pa)*(t-lowest))+(extent-cover)*pa*paper.rgb*shade,",
    "cover*(pa+(1.-pa)*(1.-lowest))+(extent-cover)*pa);}",
    "vec4 op=wcPre(o);vec4 f=op+(res-op)*amount;if(!(f.a>0.))return vec4(0.);",
    "return vec4(clamp(f.rgb/f.a,0.,1.),f.a);}",
    "\0"
);

static WATERCOLOR_PARAMETERS: Shared<[Parameter; 16]> = Shared([
    number(c"size", c"Wash Size", 0.0, 200.0, 10.0, 0.5, Some(c" px"), None),
    number(c"washes", c"Washes", 0.0, 8.0, 3.0, 1.0, None, None),
    number(c"wetness", c"Wetness", 0.0, 100.0, 35.0, 1.0, Some(c" %"), None),
    number(c"edges", c"Pooled Edges", 0.0, 200.0, 100.0, 1.0, Some(c" %"), None),
    number(c"edgeWidth", c"Edge Width", 0.5, 20.0, 2.5, 0.1, Some(c" px"), None),
    number(c"wobble", c"Wobble", 0.0, 100.0, 40.0, 1.0, Some(c" %"), None),
    number(c"flow", c"Flow Size", 4.0, 500.0, 60.0, 1.0, Some(c" px"), None),
    number(c"bleed", c"Bleed", 0.0, 100.0, 30.0, 1.0, Some(c" %"), None),
    number(c"blooms", c"Blooms", 0.0, 100.0, 35.0, 1.0, Some(c" %"), None),
    number(c"grain", c"Granulation", 0.0, 100.0, 40.0, 1.0, Some(c" %"), None),
    color(c"paper", c"Paper", 0.98, 0.97, 0.94, 1.0),
    number(c"texture", c"Paper Texture", 0.0, 100.0, 30.0, 1.0, Some(c" %"), None),
    toggle(c"fill", c"Paper Under", false, None),
    number(c"boil", c"Boil", 0.0, 24.0, 0.0, 1.0, Some(c" fps"), None),
    number(c"seed", c"Seed", 0.0, 10000.0, 1.0, 1.0, None, None),
    number(c"amount", c"Amount", 0.0, 100.0, 100.0, 1.0, Some(c" %"), None),
]);

static WATERCOLOR_HELP: Shared<[*const c_char; 16]> = Shared([
    c"How much the picture is softened into washes, in layer pixels: more paints it in broader, simpler washes".as_ptr(),
    c"How many washes deep the painting is built, each a step of tone with an edge of its own: 0 lets the tone flow on unstepped, edged only round the paint".as_ptr(),
    c"How wet the paint was: dry paint lies in flat washes with crisp, pooled edges; wet paint flows from tone to tone and its edges go soft".as_ptr(),
    c"How dark the pigment pools along the edges of the washes as they dry: 0 leaves the edges clean".as_ptr(),
    c"How far in from an edge the pooled pigment reaches, in layer pixels".as_ptr(),
    c"How much the edges wander, as a loaded brush on damp paper makes them".as_ptr(),
    c"How large the wanders and the blooms are, in layer pixels".as_ptr(),
    c"How far the paint runs past the layer's own shapes".as_ptr(),
    c"How unevenly the pigment lies: thicker here and thinner there, in soft blooms".as_ptr(),
    c"How much the pigment settles in the paper's tooth, speckling the washes".as_ptr(),
    c"The paper's colour; a clear paper leaves only the pigment".as_ptr(),
    c"How much of the paper's texture shows, in the paint and on the bare paper".as_ptr(),
    c"Paper over the layer's whole box, its clear parts too, not just where the paint is".as_ptr(),
    c"How many times a second the wanders, the blooms and the paper are dealt again: 0 keeps the painting still".as_ptr(),
    c"Another painting: the same picture with other wanders and blooms".as_ptr(),
    c"How much of the painting is laid over the picture".as_ptr(),
]);


/// The pixels next to it.
unsafe extern "C" fn reads_beside(_v: *const f32, _n: i32, _scale: f64, _: *const Context) -> f64 {
    1.0
}
// ---- the pack ------------------------------------------------------------------------
const fn effect(
    id: &'static std::ffi::CStr,
    category: &'static std::ffi::CStr,
    flags: u32,
    parameters: &'static [Parameter],
    process: wavy_sdk::Process,
    inert: wavy_sdk::Inert,
    shader: &'static str,
    help: *const *const c_char,
) -> Effect {
    let mut e = Effect::new(id, id, category, 4, flags, parameters);
    e.process = Some(process);
    e.inert = Some(inert);
    e.shader = text(shader);
    e.flags |= wavy_sdk::WFX_CARD;
    e.help = help;
    e
}
const fn graded<G: Grade>(mut e: Effect) -> Effect {
    e.prepare = Some(grade_prepare::<G>);
    e.span = Some(grade_span::<G>);
    e.release = Some(grade_release::<G>);
    e
}
const NO_HELP: *const *const c_char = std::ptr::null();
const fn split() -> Effect {
    let mut e = effect(c"RGB Split", c"Stylize", WFX_PREMULTIPLIED, &SPLIT_PARAMETERS.0, split_process, split_inert, SPLIT_SHADER, NO_HELP).at_any_size().halves();
    e.reach = Some(split_reach);
    e.reads = Some(reads_like!(split_reach));
    e
}
const fn grain() -> Effect {
    let mut e = effect(
        c"Film Grain",
        c"Stylize",
        WFX_PER_PIXEL | WFX_MOVES_ALONE,
        &GRAIN_PARAMETERS.0,
        grain_process,
        grain_inert,
        GRAIN_SHADER,
        GRAIN_HELP.0.as_ptr(),
    ).halves();
    e.varies = Some(grain_varies);
    e.control_state = Some(grain_control_state);
    e
}
const fn moving(mut e: Effect, varies: wavy_sdk::Inert) -> Effect {
    e.varies = Some(varies);
    e
}
const fn tile() -> Effect {
    let mut e = effect(
        c"Tile Repeat",
        c"Stylize",
        WFX_PREMULTIPLIED | WFX_WHOLE_LAYER,
        &TILE_PARAMETERS.0,
        tile_process,
        tile_inert,
        TILE_SHADER,
        TILE_HELP.0.as_ptr(),
    ).halves();
    e.reach = Some(tile_reach);
    e.control_state = Some(tile_control_state);
    e
}

const fn cycle() -> Effect {
    let mut e = effect(
        c"Color Cycle",
        c"Color Correction",
        WFX_PER_PIXEL | WFX_MOVES_ALONE,
        &CYCLE_PARAMETERS.0,
        cycle_process,
        cycle_inert,
        CYCLE_SHADER,
        CYCLE_HELP.0.as_ptr(),
    ).by_process();
    e.varies = Some(cycle_varies);
    e.prepare = Some(cycle_prepare);
    e.span = Some(cycle_span);
    e.release = Some(cycle_release);
    e
}
const fn retro() -> Effect {
    let mut e = effect(
        c"Retro Dither",
        c"Stylize",
        WFX_PER_PIXEL | WFX_MOVES_ALONE,
        &RETRO_PARAMETERS.0,
        retro_process,
        retro_inert,
        RETRO_SHADER,
        RETRO_HELP.0.as_ptr(),
    );
    e.varies = Some(retro_varies);
    e.control_state = Some(retro_controls);
    e
}

const fn mosaic() -> Effect {
    let mut e = Effect::new(c"Glyph Mosaic", c"Glyph Mosaic", c"Stylize", 4, WFX_PREMULTIPLIED | WFX_WHOLE_LAYER, &MOSAIC_PARAMETERS.0);
    e.process = Some(mosaic_process);
    e.inert = Some(mosaic_inert);
    e.reads = Some(mosaic_reads);
    e.help = MOSAIC_HELP.0.as_ptr();
    e.control_state = Some(mosaic_controls);
    e
}
const fn rain() -> Effect {
    let mut e = effect(
        c"Code Rain",
        c"Generate",
        WFX_PER_PIXEL | WFX_MOVES_ALONE | WFX_PREMULTIPLIED,
        &RAIN_PARAMETERS.0,
        rain_process,
        rain_inert,
        RAIN_SHADER,
        RAIN_HELP.0.as_ptr(),
    ).at_any_size_inside().halves();
    e.varies = Some(rain_varies);
    e.control_state = Some(rain_controls);
    e
}

const fn circle() -> Effect {
    let mut e = Effect::new(
        c"magicCircle",
        c"Magic Circle",
        c"Generate",
        4,
        WFX_PER_PIXEL | WFX_MOVES_ALONE | WFX_PREMULTIPLIED,
        &CIRCLE_PARAMETERS.0,
    ).at_any_size_inside().halves();
    e.process = Some(circle_process);
    e.inert = Some(circle_inert);
    e.varies = Some(circle_varies);
    e.shader = text(CIRCLE_SHADER);
    e.flags |= wavy_sdk::WFX_CARD;
    e.help = CIRCLE_HELP.0.as_ptr();
    e.control_state = Some(circle_controls);
    e
}

const fn flood() -> Effect {
    let mut e = Effect::new(c"Flood Fill", c"Flood Fill", c"Generate", 4, WFX_PREMULTIPLIED | WFX_WHOLE_LAYER, &FLOOD_PARAMETERS.0);
    e.process = Some(flood_process);
    e.inert = Some(flood_inert);
    e.reads = Some(flood_reads);
    e.help = FLOOD_HELP.0.as_ptr();
    e
}
const fn scatter() -> Effect {
    let mut e = effect(
        c"Pixel Scatter",
        c"Stylize",
        WFX_MOVES_ALONE,
        &SCATTER_PARAMETERS.0,
        scatter_process,
        scatter_inert,
        SCATTER_SHADER,
        SCATTER_HELP.0.as_ptr(),
    ).halves();
    e.varies = Some(scatter_varies);
    e.reach = Some(scatter_reach);
    e.reads = Some(reads_like!(scatter_reach));
    e
}

const fn morph() -> Effect {
    let mut e = effect(
        c"Erode & Dilate",
        c"Stylize",
        0,
        &MORPH_PARAMETERS.0,
        morph_process,
        morph_inert,
        MORPH_SHADER,
        MORPH_HELP.0.as_ptr(),
    ).halves().rounds_in_parts();
    e.reach = Some(morph_reach);
    e.reads = Some(morph_reads);
    e.shader_passes = Some(morph_passes);
    e
}
const fn glass() -> Effect {
    let mut e = effect(
        c"Glass",
        c"Stylize",
        WFX_WHOLE_LAYER,
        &GLASS_PARAMETERS.0,
        glass_process,
        glass_inert,
        GLASS_SHADER,
        GLASS_HELP.0.as_ptr(),
    )
    .along_edges();
    e.shader_passes = Some(glass_passes);
    e.reads = Some(glass_reads);
    e
}

const fn gooey() -> Effect {
    let mut e = Effect::new(c"gooey", c"Gooey", c"Stylize", 4, WFX_PREMULTIPLIED, &GOOEY_PARAMETERS.0).rounds_in_parts();
    e.process = Some(gooey_process);
    e.reach = Some(gooey_reach);
    e.reads = Some(reads_like!(gooey_reach));
    e.shader = text(GOOEY_SHADER);
    e.flags |= wavy_sdk::WFX_CARD;
    e.help = GOOEY_HELP.0.as_ptr();
    e.shader_passes = Some(gooey_passes);
    e
}
const fn drips() -> Effect {
    let mut e = Effect::new(c"drips", c"Drips", c"Stylize", 4, WFX_PREMULTIPLIED, &DRIP_PARAMETERS.0).rounds_in_parts();
    e.process = Some(drip_process);
    e.inert = Some(drip_inert);
    e.reach = Some(drip_reach);
    e.reads = Some(reads_like!(drip_reach));
    e.shader = text(DRIP_SHADER);
    e.flags |= wavy_sdk::WFX_CARD;
    e.help = DRIP_HELP.0.as_ptr();
    e.control_state = Some(drip_controls);
    e.shader_passes = Some(drip_passes);
    e
}

const fn chrome() -> Effect {
    let mut e = Effect::new(c"chrome", c"Chrome", c"Stylize", 4, WFX_WHOLE_LAYER, &CHROME_PARAMETERS.0).along_edges();
    e.process = Some(chrome_process);
    e.inert = Some(chrome_inert);
    e.reads = Some(chrome_reads);
    e.shader = text(CHROME_SHADER);
    e.flags |= wavy_sdk::WFX_CARD;
    e.help = CHROME_HELP.0.as_ptr();
    e.shader_passes = Some(chrome_passes);
    e
}
const fn weave() -> Effect {
    effect(
        c"Weave",
        c"Stylize",
        WFX_PER_PIXEL,
        &WEAVE_PARAMETERS.0,
        weave_process,
        weave_inert,
        WEAVE_SHADER,
        WEAVE_HELP.0.as_ptr(),
    ).halves()
}

const fn jumble() -> Effect {
    let mut e = effect(
        c"Tile Jumble",
        c"Stylize",
        WFX_PREMULTIPLIED | WFX_WHOLE_LAYER | WFX_MOVES_ALONE,
        &JUMBLE_PARAMETERS.0,
        jumble_process,
        jumble_inert,
        JUMBLE_SHADER,
        JUMBLE_HELP.0.as_ptr(),
    ).halves();
    e.varies = Some(jumble_varies);
    e
}
const fn kernel() -> Effect {
    let mut e = effect(
        c"Kernel Filter",
        c"Stylize",
        0,
        &KERNEL_PARAMETERS.0,
        kernel_process,
        kernel_inert,
        KERNEL_SHADER,
        KERNEL_HELP.0.as_ptr(),
    );
    e.reach = Some(kernel_reach);
    e.reads = Some(reads_beside);
    e.control_state = Some(kernel_control_state);
    e
}

const fn paint() -> Effect {
    let mut e = Effect::new(c"Paint Strokes", c"Paint Strokes", c"Stylize", 4, WFX_PREMULTIPLIED, &PAINT_PARAMETERS.0);
    e.process = Some(paint_process);
    e.inert = Some(paint_inert);
    e.reach = Some(paint_reach);
    e.reads = Some(paint_reads);
    e.help = PAINT_HELP.0.as_ptr();
    e
}
const fn sketch() -> Effect {
    let mut e = Effect::new(c"pencilSketch", c"Pencil Sketch", c"Stylize", 4, WFX_MOVES_ALONE, &SKETCH_PARAMETERS.0);
    e.process = Some(sketch_process);
    e.inert = Some(sketch_inert);
    e.varies = Some(sketch_varies);
    e.reach = Some(sketch_reach);
    e.reads = Some(reads_like!(sketch_reach));
    e.shader = text(SKETCH_SHADER);
    e.flags |= wavy_sdk::WFX_CARD;
    e.help = SKETCH_HELP.0.as_ptr();
    e
}

const fn watercolor() -> Effect {
    let mut e = Effect::new(
        c"watercolor",
        c"Watercolor",
        c"Stylize",
        4,
        WFX_PREMULTIPLIED | WFX_MOVES_ALONE,
        &WATERCOLOR_PARAMETERS.0,
    )
    .rounds_in_parts();
    e.process = Some(watercolor_process);
    e.inert = Some(watercolor_inert);
    e.varies = Some(watercolor_varies);
    e.reach = Some(watercolor_reach);
    e.reads = Some(watercolor_reads);
    e.shader = text(WATERCOLOR_SHADER);
    e.flags |= wavy_sdk::WFX_CARD;
    e.help = WATERCOLOR_HELP.0.as_ptr();
    e.control_state = Some(watercolor_controls);
    e.shader_passes = Some(watercolor_passes);
    e
}

static EFFECTS: Shared<[Effect; 31]> = Shared(wavy_sdk::going_by_the_box([
    graded::<Tint>(effect(c"Tint", c"Stylize", 0, &TINT_PARAMETERS.0, tint_process, tint_inert, TINT_SHADER, NO_HELP).at_any_size().halves()),
    split(),
    grain(),
    effect(c"Vignette", c"Stylize", WFX_PER_PIXEL, &VIGNETTE_PARAMETERS.0, vignette_process, vignette_inert, VIGNETTE_SHADER, VIGNETTE_HELP.0.as_ptr()).at_any_size().halves(),
    graded::<GradientMap>(effect(
        c"Gradient Map",
        c"Color Correction",
        WFX_PER_PIXEL,
        &MAP_PARAMETERS.0,
        map_process,
        map_inert,
        MAP_SHADER,
        MAP_HELP.0.as_ptr(),
    ).at_any_size()),
    graded::<Posterize>(effect(
        c"Posterize",
        c"Stylize",
        WFX_PER_PIXEL,
        &POSTERIZE_PARAMETERS.0,
        posterize_process,
        posterize_inert,
        POSTERIZE_SHADER,
        POSTERIZE_HELP.0.as_ptr(),
    ).at_any_size()),
    effect(c"Halftone", c"Stylize", WFX_PER_PIXEL, &HALFTONE_PARAMETERS.0, halftone_process, halftone_inert, HALFTONE_SHADER, HALFTONE_HELP.0.as_ptr()),
    moving(
        effect(c"Scanlines", c"Stylize", WFX_PER_PIXEL | WFX_MOVES_ALONE, &SCAN_PARAMETERS.0, scan_process, scan_inert, SCAN_SHADER, SCAN_HELP.0.as_ptr()).at_any_size().by_process(),
        scan_varies,
    ),
    moving(
        effect(c"Light Sweep", c"Stylize", WFX_PER_PIXEL | WFX_MOVES_ALONE, &SWEEP_PARAMETERS.0, sweep_process, sweep_inert, SWEEP_SHADER, SWEEP_HELP.0.as_ptr()).at_any_size().halves(),
        sweep_varies,
    ),
    graded::<Threshold>(effect(
        c"Threshold",
        c"Color Correction",
        WFX_PER_PIXEL,
        &THRESHOLD_PARAMETERS.0,
        threshold_process,
        never_inert,
        THRESHOLD_SHADER,
        THRESHOLD_HELP.0.as_ptr(),
    )),
    cycle(),
    effect(c"Find Edges", c"Stylize", 0, &EDGES_PARAMETERS.0, edges_process, never_inert, EDGES_SHADER, EDGES_HELP.0.as_ptr()).halves().reading(reads_beside),
    effect(c"Emboss", c"Stylize", 0, &EMBOSS_PARAMETERS.0, emboss_process, never_inert, EMBOSS_SHADER, EMBOSS_HELP.0.as_ptr()).at_any_size_inside().halves().reading(emboss_reads),
    tile(),
    retro(),
    mosaic(),
    rain(),
    circle(),
    flood(),
    scatter(),
    morph(),
    glass(),
    gooey(),
    drips(),
    chrome(),
    weave(),
    jumble(),
    kernel(),
    paint(),
    sketch(),
    watercolor(),
]));

export_effects!(EFFECTS);

#[cfg(test)]
mod tests {
    use super::*;
    use wavy_sdk::Process;

    fn context() -> Context {
        let mut c: Context = unsafe { std::mem::zeroed() };
        c.struct_size = std::mem::size_of::<Context>() as u32;
        c.depth = 32;
        c.scale = 1.0;
        c.box_width = 21.0;
        c.box_height = 13.0;
        c
    }

    #[test]
    fn every_effect_runs_on_a_small_picture() {
        for i in 0..wfxEffectCount() {
            let e = unsafe { &*wfxEffectAt(i) };
            let mut picture = vec![0.5f32; 21 * 13 * 4];
            let said = unsafe { (e.process.unwrap())(picture.as_mut_ptr().cast(), 21, 13, 21 * 16, std::ptr::null(), 0, &context()) };
            assert_eq!(said, 0, "{i}");
            assert!(picture.iter().all(|v| v.is_finite()), "{i}");
        }
    }

    #[test]
    fn floor_is_the_librarys_to_the_bit() {
        let mut values = vec![
            0.0,
            -0.0,
            0.5,
            -0.5,
            1.0,
            -1.0,
            4503599627370495.5,
            -4503599627370495.5,
            4503599627370496.0,
            -4503599627370497.0,
            f64::INFINITY,
            f64::NEG_INFINITY,
            f64::MIN_POSITIVE,
            -f64::MIN_POSITIVE,
            5e-324,
            -5e-324,
            1e300,
            -1e300,
        ];
        let mut s = 0x2545f4914f6cdd1du64;
        for k in 0..200_000 {
            s ^= s << 13;
            s ^= s >> 7;
            s ^= s << 17;
            // Bit patterns of every kind, and places like the tiles' own.
            values.push(if k % 2 == 0 { f64::from_bits(s) } else { (s as f64 / u64::MAX as f64 - 0.5) * 2e6 });
        }
        for v in values {
            let (ours, library) = (floor_f64(v), v.floor());
            assert!(ours.to_bits() == library.to_bits() || (ours.is_nan() && library.is_nan()), "{v:e}");
            assert_eq!(odd(v), unsafe { _mm_cvttsd_si64(_mm_set_sd(library)) } & 1 == 1, "{v:e}");
        }
    }

    /// `count` values, each the effect's own default (a value that is no
    /// number stands for it) but for those `set`.
    fn values_with(count: usize, set: &[(usize, f32)]) -> Vec<f32> {
        let mut v = vec![f32::NAN; count];
        for &(i, x) in set {
            v[i] = x;
        }
        v
    }

    /// A layer's raster: `room` clear pixels before the layer's `width` x
    /// `height` box across and down, and `past` clear ones after it; the box
    /// filled with one colour at full alpha (straight and premultiplied
    /// alike). Its context and its pixels.
    fn layer_raster(room: i32, width: i32, height: i32, past: i32) -> (Context, i32, i32, Vec<f32>) {
        let (w, h) = (room + width + past, room + height + past);
        let mut c = context();
        (c.box_x, c.box_y, c.box_width, c.box_height) = (f64::from(room), f64::from(room), f64::from(width), f64::from(height));
        (c.raster_width, c.raster_height) = (w, h);
        let mut picture = vec![0.0f32; (w * h * 4) as usize];
        for y in room..room + height {
            for x in room..room + width {
                picture[((y * w + x) * 4) as usize..][..4].copy_from_slice(&[0.5, 0.4, 0.3, 1.0]);
            }
        }
        (c, w, h, picture)
    }

    fn run(process: Process, picture: &mut [f32], w: i32, h: i32, values: &[f32], c: &Context) {
        let said = unsafe { process(picture.as_mut_ptr().cast(), w, h, w * 16, values.as_ptr(), values.len() as i32, c) };
        assert_eq!(said, 0);
    }

    /// The effects that lay a pattern on the layer, each at values that show
    /// it, and how far apart the same layer may come out in two rasters: 0
    /// for the very same bits. Drips and Tile Jumble draw their drips and
    /// read their tiles' pictures at places in the raster, in single
    /// precision, whose last bits depend on how far into the raster the
    /// layer lies.
    fn pattern_effects() -> Vec<(&'static str, Process, Vec<f32>, f32)> {
        vec![
            // Amount 100 %, Size 2 px, Colour 60 %, still.
            ("Film Grain", grain_process as Process, values_with(6, &[(0, 100.0), (1, 2.0), (2, 60.0)]), 0.0),
            // Dot Size 7 px, Screen Angle 30.
            ("Halftone", halftone_process, values_with(5, &[(0, 7.0), (1, 30.0)]), 0.0),
            // Spacing 5 px, Angle 20, RGB Mask.
            ("Scanlines", scan_process, values_with(7, &[(0, 5.0), (3, 20.0), (5, 1.0)]), 0.0),
            // Cell Size 8 px.
            ("Code Rain", rain_process, values_with(20, &[(1, 8.0)]), 0.0),
            // Grain Size 3 px.
            ("Pixel Scatter", scatter_process, values_with(6, &[(2, 3.0)]), 0.0),
            // Length 10 px, Count 20, Width 3 px.
            ("Drips", drip_process, values_with(16, &[(0, 10.0), (2, 20.0), (3, 3.0)]), 1e-5),
            // Tile Size 12 px.
            ("Tile Jumble", jumble_process, values_with(7, &[(0, 12.0)]), 1e-5),
            // Scatter 0, so that every stroke's place is a whole number of halves.
            ("Paint Strokes", paint_process, values_with(11, &[(6, 0.0)]), 0.0),
            // Spacing 4 px, Angle 30.
            ("Pencil Sketch", sketch_process, values_with(22, &[(4, 4.0), (5, 30.0)]), 0.0),
            // Wash Size 0 (nothing read between pixels), Flow Size 8 px.
            ("Watercolor", watercolor_process, values_with(19, &[(0, 0.0), (6, 8.0)]), 0.0),
        ]
    }

    /// A pattern laid on the layer stays on the layer, whatever its raster:
    /// the same layer in a raster with more room before it (a wider glow
    /// beside it, the frame clipping it elsewhere) wears the same pattern, in
    /// its box and round it. Both rasters have some room before the box, as
    /// the host gives every layer (its effects' reach): Watercolor takes what
    /// lies past the raster's own edge as clear.
    #[test]
    fn patterns_stay_on_the_layer_whatever_its_raster() {
        let (bw, bh, past, room) = (40, 30, 24, 4);
        for (name, process, values, near) in pattern_effects() {
            let wear = |room: i32| {
                let (mut c, w, h, picture) = layer_raster(room, bw, bh, past);
                c.seconds = 0.6;
                let mut worn = picture.clone();
                run(process, &mut worn, w, h, &values, &c);
                (w, picture, worn)
            };
            let ((wa, before, a), (wb, _, b)) = (wear(room), wear(room + 7));
            for y in -room..bh + past {
                for x in -room..bw + past {
                    for k in 0..4 {
                        let pa = a[(((y + room) * wa + x + room) * 4 + k) as usize];
                        let pb = b[(((y + room + 7) * wb + x + room + 7) * 4 + k) as usize];
                        let same = if near == 0.0 { pa.to_bits() == pb.to_bits() } else { (pa - pb).abs() <= near };
                        assert!(same, "{name} at ({x}, {y}), channel {k}: {pa} and {pb}");
                    }
                }
            }
            // Something was drawn: not two pictures left as they came.
            assert!(a != before, "{name}");
        }
    }

    /// The effects that run a strip at a time lay the same pattern over a
    /// raster handed over in strips as over the raster whole, with a box and
    /// without one.
    #[test]
    fn patterns_are_the_same_in_strips() {
        for (name, process, values, _) in pattern_effects() {
            let e = EFFECTS.0.iter().find(|e| unsafe { std::ffi::CStr::from_ptr(e.name) }.to_str() == Ok(name)).expect(name);
            if e.flags & WFX_PER_PIXEL == 0 {
                continue;
            }
            for boxed in [true, false] {
                let (w, h) = (37, 29);
                let mut c = context();
                (c.box_x, c.box_y, c.box_width, c.box_height) = if boxed { (3.25, 2.5, 30.5, 23.75) } else { (0.0, 0.0, 0.0, 0.0) };
                (c.raster_width, c.raster_height) = (w, h);
                c.seconds = 0.6;
                let picture: Vec<f32> = (0..w * h * 4).map(|i| if i % 4 == 3 { 1.0 } else { ((i * 37) % 101) as f32 / 100.0 }).collect();
                let mut whole = picture.clone();
                run(process, &mut whole, w, h, &values, &c);
                let mut strips = picture.clone();
                for top in (0..h).step_by(5) {
                    let rows = 5.min(h - top);
                    let mut s = c;
                    s.origin_y = top;
                    run(process, &mut strips[(top * w * 4) as usize..], w, rows, &values, &s);
                }
                for (i, (a, b)) in whole.iter().zip(&strips).enumerate() {
                    assert_eq!(a.to_bits(), b.to_bits(), "{name}, boxed {boxed}, float {i}");
                }
            }
        }
    }

    /// Run over a layer whose box is `width` x `height` from the raster's
    /// corner, odd sizes putting its middle on a pixel's middle: the pixel
    /// `d` from that one across and `e` down, at one setting and at another.
    fn pivot(process: Process, values: [&[f32]; 2], width: i32, height: i32, at: [(i32, i32); 2]) -> [[f32; 4]; 2] {
        let (mx, my) = (width / 2, height / 2);
        let mut out = [[0.0f32; 4]; 2];
        for k in 0..2 {
            let (c, w, h, mut picture) = layer_raster(0, width, height, 0);
            run(process, &mut picture, w, h, values[k], &c);
            let (d, e) = at[k];
            out[k].copy_from_slice(&picture[(((my + e) * w + mx + d) * 4) as usize..][..4]);
        }
        out
    }

    /// A larger size grows the pattern out of the layer's middle (as After
    /// Effects grows one about its layer's middle), not out of a corner: what
    /// lies d from the middle at one size lies 2d from it at twice the size,
    /// to the bit.
    #[test]
    fn patterns_grow_from_the_layers_middle() {
        let (bw, bh) = (41, 31);
        let offsets = (-9..=9).flat_map(|d| (-7..=7).map(move |e| (d, e)));
        // Film Grain: Size 2 px and 4 px.
        let (small, large) = (values_with(6, &[(0, 100.0), (1, 2.0), (2, 60.0)]), values_with(6, &[(0, 100.0), (1, 4.0), (2, 60.0)]));
        for (d, e) in offsets.clone() {
            let [a, b] = pivot(grain_process, [&small, &large], bw, bh, [(d, e), (2 * d, 2 * e)]);
            assert_eq!(a.map(f32::to_bits), b.map(f32::to_bits), "Film Grain ({d}, {e})");
        }
        // Halftone: Dot Size 6 px and 12 px, Screen Angle 30, Softness 100 %
        // (so that the dots' edges are as soft at either size).
        let (small, large) = (values_with(5, &[(0, 6.0), (1, 30.0), (3, 100.0)]), values_with(5, &[(0, 12.0), (1, 30.0), (3, 100.0)]));
        for (d, e) in offsets.clone() {
            let [a, b] = pivot(halftone_process, [&small, &large], bw, bh, [(d, e), (2 * d, 2 * e)]);
            assert_eq!(a.map(f32::to_bits), b.map(f32::to_bits), "Halftone ({d}, {e})");
        }
        // Scanlines: Spacing 4 px and 8 px, Angle 20, RGB Mask.
        let (small, large) = (values_with(7, &[(0, 4.0), (3, 20.0), (5, 1.0)]), values_with(7, &[(0, 8.0), (3, 20.0), (5, 1.0)]));
        for (d, e) in offsets.clone() {
            let [a, b] = pivot(scan_process, [&small, &large], bw, bh, [(d, e), (2 * d, 2 * e)]);
            assert_eq!(a.map(f32::to_bits), b.map(f32::to_bits), "Scanlines ({d}, {e})");
        }
        // Watercolor: Flow Size 8 px and 16 px, with only the blooms to show
        // it (no softening, no washes, no granulation, no paper texture).
        let flow = |size: f32| values_with(19, &[(0, 0.0), (1, 0.0), (6, size), (8, 100.0), (9, 0.0), (14, 0.0)]);
        let (small, large) = (flow(8.0), flow(16.0));
        for (d, e) in offsets.clone() {
            let [a, b] = pivot(watercolor_process, [&small, &large], bw, bh, [(d, e), (2 * d, 2 * e)]);
            assert_eq!(a.map(f32::to_bits), b.map(f32::to_bits), "Watercolor ({d}, {e})");
        }
    }

    /// Pixel Scatter's grains grow out of the layer's middle: the grain d from
    /// it at one Grain Size is thrown as the grain 2d from it is at twice the
    /// size. The picture holds each pixel's own place, so what a pixel shows
    /// says how far its grain was thrown.
    #[test]
    fn scatter_grains_grow_from_the_layers_middle() {
        let (w, h) = (60, 50);
        let mut c = context();
        (c.box_x, c.box_y, c.box_width, c.box_height) = (10.0, 10.0, 41.0, 31.0);
        (c.raster_width, c.raster_height) = (w, h);
        let (mx, my) = (30, 25);
        let throws = |grain: f32| {
            // Amount 4 px: no throw leaves the raster.
            let values = values_with(6, &[(0, 4.0), (2, grain)]);
            let mut picture: Vec<f32> = (0..w * h).flat_map(|i| [(i % w) as f32, (i / w) as f32, 0.0, 1.0]).collect();
            run(scatter_process, &mut picture, w, h, &values, &c);
            move |x: i32, y: i32| {
                let p = &picture[((y * w + x) * 4) as usize..][..4];
                (p[0] as i32 - x, p[1] as i32 - y)
            }
        };
        let (small, large) = (throws(2.0), throws(4.0));
        let mut thrown = 0;
        for d in -9..=9 {
            for e in -7..=7 {
                let a = small(mx + d, my + e);
                assert_eq!(a, large(mx + 2 * d, my + 2 * e), "({d}, {e})");
                thrown += usize::from(a != (0, 0));
            }
        }
        assert!(thrown > 0);
    }

    /// Tile Jumble's grid grows out of the layer's middle: with the tiles
    /// left in place, a pixel d from the middle that a tile covers, or that
    /// lies in a gap, at one Tile Size (and Gap) lies so 2d from it at twice
    /// the size.
    #[test]
    fn tiles_grow_from_the_layers_middle() {
        let (bw, bh) = (81, 61);
        // Turn, Scale and Shift 0: Tile Size 8 px and Gap 2 px, then 16 and 4.
        let tiles = |size: f32, gap: f32| values_with(7, &[(0, size), (1, 0.0), (2, 0.0), (3, 0.0), (4, gap)]);
        let (small, large) = (tiles(8.0, 2.0), tiles(16.0, 4.0));
        let (mut covered, mut gaps) = (0, 0);
        for d in -19..=19 {
            for e in -14..=14 {
                let [a, b] = pivot(jumble_process, [&small, &large], bw, bh, [(d, e), (2 * d, 2 * e)]);
                // Only where the pixel is wholly in a tile or wholly in a gap:
                // a tile's soft edge is a pixel wide at any size.
                if a[3] == 1.0 || a[3] == 0.0 {
                    assert_eq!(a[3].to_bits(), b[3].to_bits(), "({d}, {e})");
                    covered += usize::from(a[3] == 1.0);
                    gaps += usize::from(a[3] == 0.0);
                }
            }
        }
        assert!(covered > 0 && gaps > 0);
    }

    /// Pencil Sketch's hatching is laid from the layer's middle: a line runs
    /// through the middle whatever the Spacing, and the lines at one Spacing
    /// lie twice as far out at twice the Spacing; the Angle turns them about
    /// the middle (across at 0, down at 90).
    #[test]
    fn hatching_grows_from_the_layers_middle() {
        let (bw, bh) = (41, 31);
        // No outline, no wobble, no paper tooth, one way: Spacing 4 px and 8 px.
        let hatch = |spacing: f32, angle: f32| values_with(22, &[(1, 0.0), (4, spacing), (5, angle), (6, 0.0), (7, 0.0), (16, 0.0)]);
        for angle in [0.0f32, 90.0] {
            let (small, large) = (hatch(4.0, angle), hatch(8.0, angle));
            let mut lines = 0;
            for d in -9..=9 {
                for e in -7..=7 {
                    // Across the lines, an even number of pixels from the middle:
                    // on a line or two pixels from one at either Spacing.
                    let across = if angle == 0.0 { d } else { e };
                    if across % 2 != 0 {
                        continue;
                    }
                    let [a, b] = pivot(sketch_process, [&small, &large], bw, bh, [(d, e), (2 * d, 2 * e)]);
                    assert_eq!(a.map(f32::to_bits), b.map(f32::to_bits), "angle {angle} ({d}, {e})");
                    lines += usize::from(across % 4 == 0);
                }
            }
            assert!(lines > 0);
        }
        // The line through the middle is there, darker than between the lines.
        let [on, off] = pivot(sketch_process, [&hatch(4.0, 0.0), &hatch(4.0, 0.0)], bw, bh, [(0, 0), (2, 0)]);
        assert!(on[0] < off[0], "{on:?} {off:?}");
    }
}
