//! Wavy-Motion.wfx: effects for music videos, motion graphics and footage --
//! plugins/pack_motion.cpp, moved term for term, every effect held to the C++
//! one bit for bit (parity.sh Motion). Time Trails, Posterize Time and Text
//! Along Path change no pixels: the host does them. The blurs' inner loops
//! worked a pixel at a time in SSE in the C++; here too, with the same
//! instructions in the same order.
//!
//! What is new, on purpose: the C++ cut Pixel Sort's streaks and laid
//! Datamosh's blocks from the raster's corner, so both slid over the layer
//! whenever the room round it in the raster changed (another effect's glow
//! keyed wider, say). Here both are laid from the layer's middle and stay on
//! it, so those two no longer match the C++ bit for bit.

#![allow(clippy::too_many_arguments)]

use wavy_lanes::*;
use std::ffi::{c_char, c_void, CStr};

use wavy_sdk::each_row;
use wavy_sdk::noise::{whole as whole_of, RUN};
use wavy_sdk::{
    reads_all, reads_like,
    angle, group, group_end, point, choice, clamp, color, divided, export_effects, for_rows, lround, max, max_list, min, number, text, toggle, trunc_f64_i32,
    trunc_i32, value, values, Context, Effect, Parameter, Pixels, Scratch, Shared, Shared32, WFX_CONTROL_DIMMED,
    WFX_CONTROL_HIDDEN, WFX_MOVES_ALONE, WFX_PREMULTIPLIED, WFX_WHOLE_LAYER, Slots, layer, WFX_SEES_LAYERS, WFX_SEES_TIMES, warp_mesh,
    Data, Press, WFX_BUTTON, WFX_DATA, WFX_PARAM_STILL, mask, quick,
};

const PI: f64 = std::f64::consts::PI;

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
/// (long long)v as MSVC converts it (cvttsd2si): the lowest long for what is
/// past the range or no number.
#[inline(always)]
fn trunc_f64_i64(v: f64) -> i64 {
    // SAFETY: SSE2 is part of x86-64.
    unsafe { _mm_cvttsd_si64(_mm_set_sd(v)) }
}

/// What every process() shares: the context read, the depth and size checked.
unsafe fn begin<'a>(v: *const f32, n: i32, context: *const Context, width: i32, height: i32) -> Option<(&'a [f32], Context)> {
    let context = Context::read(context)?;
    if context.depth != 32 || width <= 0 || height <= 0 {
        return None;
    }
    Some((values(v, n), context))
}
fn scale_of(context: &Context) -> f64 {
    if context.scale > 0.0 {
        context.scale
    } else {
        1.0
    }
}
/// The picture as it came in, for effects whose pixels come from elsewhere in it.
fn copy_of(pixels: Pixels, width: i32, height: i32, context: &Context) -> Scratch {
    let line = width.max(0) as usize * 4;
    let mut kept = Scratch::new(line * height.max(0) as usize);
    let copy = Shared32(kept.as_mut_ptr());
    for_rows(context, height, #[inline(always)] |begin, end| {
        for y in begin..end {
            // SAFETY: row y of the host's picture and of the copy, this worker's alone.
            unsafe { std::ptr::copy_nonoverlapping(pixels.row_ptr(y), copy.at(y as usize * line), line) };
        }
    });
    kept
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
    /// Bilinear at a point in pixel coordinates (a pixel's centre is at x +
    /// .5); nothing outside the picture.
    #[inline(always)]
    fn sample(&self, x: f64, y: f64) -> [f32; 4] {
        let (x, y) = (x - 0.5, y - 0.5);
        let (fx, fy) = (x.floor(), y.floor());
        let (x0, y0) = (trunc_f64_i32(fx), trunc_f64_i32(fy));
        let (tx, ty) = ((x - fx) as f32, (y - fy) as f32);
        // In 64 bits: the C++'s x0 + 1 could run round past the largest int.
        let (x0, y0) = (i64::from(x0), i64::from(y0));
        if x0 >= 0 && y0 >= 0 && x0 + 1 < i64::from(self.w) && y0 + 1 < i64::from(self.h) {
            let a = (y0 as usize * self.w as usize + x0 as usize) * 4;
            let c = a + self.w as usize * 4;
            let (wa, wb, wc, wd) = ((1.0 - tx) * (1.0 - ty), tx * (1.0 - ty), (1.0 - tx) * ty, tx * ty);
            let mut out = [0.0f32; 4];
            // SAFETY: the pixel, the one beside it and the two below are inside
            // the picture (Picture::new holds its size to the floats).
            unsafe {
                let p = self.px.as_ptr();
                for (k, o) in out.iter_mut().enumerate() {
                    *o = *p.add(a + k) * wa + *p.add(a + 4 + k) * wb + *p.add(c + k) * wc + *p.add(c + 4 + k) * wd;
                }
            }
            return out;
        }
        self.edge(x0, y0, tx, ty)
    }
    #[cold]
    #[inline(never)]
    fn edge(&self, x0: i64, y0: i64, tx: f32, ty: f32) -> [f32; 4] {
        let mut out = [0.0f32; 4];
        let (w, h) = (i64::from(self.w), i64::from(self.h));
        if x0 + 1 < 0 || y0 + 1 < 0 || x0 >= w || y0 >= h {
            return out;
        }
        let mut add = |x: i64, y: i64, weight: f32| {
            if x < 0 || y < 0 || x >= w || y >= h || weight <= 0.0 {
                return;
            }
            let p = ((y * w + x) * 4) as usize;
            for (k, o) in out.iter_mut().enumerate() {
                *o += self.px[p + k] * weight;
            }
        };
        add(x0, y0, (1.0 - tx) * (1.0 - ty));
        add(x0 + 1, y0, tx * (1.0 - ty));
        add(x0, y0 + 1, (1.0 - tx) * ty);
        add(x0 + 1, y0 + 1, tx * ty);
        out
    }
    /// A row of pixels, each `sample`d at a place of its own. `places` says
    /// where for `AT_ONCE` columns from one on, which the processor works out
    /// several at a time; then they are read.
    #[inline(always)]
    fn sample_row(&self, row: &mut [f32], places: impl Fn(i32, &mut [f64; AT_ONCE], &mut [f64; AT_ONCE])) {
        let (mut xs, mut ys) = ([0.0f64; AT_ONCE], [0.0f64; AT_ONCE]);
        for (block, out) in row.chunks_mut(AT_ONCE * 4).enumerate() {
            places((block * AT_ONCE) as i32, &mut xs, &mut ys);
            self.sample_all(&xs, &ys, out);
        }
    }
    /// `sample` at each place, into as many pixels as `out` has room for.
    #[inline(always)]
    fn sample_all(&self, xs: &[f64; AT_ONCE], ys: &[f64; AT_ONCE], out: &mut [f32]) {
        // Below these the pixel beside a place and those under it are inside.
        let (right, bottom) = (f64::from(self.w - 1), f64::from(self.h - 1));
        let mut inside = true;
        for (x, y) in xs.iter().zip(ys) {
            let (x, y) = (*x - 0.5, *y - 0.5);
            inside &= (x >= 0.0) & (x < right) & (y >= 0.0) & (y < bottom);
        }
        if !inside {
            for ((d, &x), &y) in out.chunks_exact_mut(4).zip(xs).zip(ys) {
                d.copy_from_slice(&self.sample(x, y));
            }
            return;
        }
        let mut at = [0i32; AT_ONCE];
        let mut weights = [[0.0f32; AT_ONCE]; 4];
        for k in 0..AT_ONCE {
            let (x, y) = (xs[k] - 0.5, ys[k] - 0.5);
            let (fx, fy) = (x.floor(), y.floor());
            let (tx, ty) = ((x - fx) as f32, (y - fy) as f32);
            // SAFETY: both are inside the picture, whose sides are i32s.
            let (x0, y0) = unsafe { (fx.to_int_unchecked::<i32>(), fy.to_int_unchecked::<i32>()) };
            at[k] = y0.wrapping_mul(self.w).wrapping_add(x0);
            weights[0][k] = (1.0 - tx) * (1.0 - ty);
            weights[1][k] = tx * (1.0 - ty);
            weights[2][k] = (1.0 - tx) * ty;
            weights[3][k] = tx * ty;
        }
        for (k, d) in out.chunks_exact_mut(4).enumerate() {
            // SAFETY: as in `sample`: the four pixels are inside the picture.
            unsafe {
                let a = self.px.as_ptr().add(at[k] as u32 as usize * 4);
                let c = a.add(self.w as usize * 4);
                let of = |p: *const f32, side: usize| _mm_mul_ps(_mm_loadu_ps(p), _mm_set1_ps(weights[side][k]));
                let four = _mm_add_ps(_mm_add_ps(_mm_add_ps(of(a, 0), of(a.add(4), 1)), of(c, 2)), of(c.add(4), 3));
                _mm_storeu_ps(d.as_mut_ptr(), four);
            }
        }
    }
}
/// How many places `sample_row` asks for at a time.
const AT_ONCE: usize = 16;

/// The layer's own box in the raster, or the whole raster when there is none.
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
    Area { x: 0.0, y: 0.0, w: f64::from(width), h: f64::from(height) }
}
/// The pixel the layer's middle lies in (the raster's middle where there is
/// no box). A pattern counted in whole pixels from it stays where it is on the
/// layer however much room the raster has round the layer.
fn middle_pixel(context: &Context, width: i32, height: i32) -> (i32, i32) {
    let area = box_of(context, width, height);
    (trunc_f64_i32((area.x + area.w / 2.0).floor()), trunc_f64_i32((area.y + area.h / 2.0).floor()))
}
/// A coordinate folded back into lo..hi, as if the picture were mirrored
/// beyond its edges: no empty corners, no seams.
fn reflect(v: f64, lo: f64, hi: f64) -> f64 {
    let span = hi - lo;
    if span <= 0.0 {
        return lo;
    }
    let period = span * 2.0;
    let mut m = wavy_sdk::remainder(v - lo, period);
    if m < 0.0 {
        m += period;
    }
    if m > span {
        m = period - m;
    }
    lo + clamp(m, 0.5, max(0.5, span - 0.5))
}
/// Several of them: where none is past the edges, there is nothing to fold.
#[inline(always)]
fn reflect_all(all: &mut [f64; AT_ONCE], lo: f64, hi: f64) {
    let most = hi - lo - 0.5;
    let within = all.iter().fold(true, |so, v| so & (*v - lo >= 0.5) & (*v - lo <= most));
    for v in all {
        *v = if within { lo + (*v - lo) } else { reflect(*v, lo, hi) };
    }
}

/// The whole number at or below `x` (up to 2^51), without the library's call where
/// the processor has no instruction for it.
#[inline(always)]
fn whole_below(x: f64) -> f64 {
    const ALIGN: f64 = 6755399441055744.0;
    let near = (x + ALIGN) - ALIGN;
    if near > x {
        near - 1.0
    } else {
        near
    }
}

#[inline(always)]
fn hash(a: u32, b: u32, c: u32, d: u32) -> u32 {
    let h = a.wrapping_mul(2654435761) ^ b.wrapping_mul(374761393) ^ c.wrapping_mul(668265263) ^ d.wrapping_mul(2246822519);
    let h = (h ^ (h >> 13)).wrapping_mul(1274126177);
    h ^ (h >> 16)
}
/// 0..1
#[inline(always)]
fn unit(h: u32) -> f32 {
    (h & 0xffffff) as f32 / 16777216.0
}
/// Smooth noise in -1..1 along time, different for every seed and channel.
fn drift(t: f64, seed: u32, channel: u32) -> f64 {
    let one = |at: f64, octave: u32| {
        let i = at.floor();
        let f = at - i;
        let s = f * f * (3.0 - 2.0 * f);
        let whole = trunc_f64_i64(i);
        let a = f64::from(unit(hash(seed, whole as u32, channel, octave))) * 2.0 - 1.0;
        let b = f64::from(unit(hash(seed, whole.wrapping_add(1) as u32, channel, octave))) * 2.0 - 1.0;
        a + (b - a) * s
    };
    clamp(0.72 * one(t, 1) + 0.28 * one(t * 2.3 + 17.1, 2), -1.0, 1.0)
}

// The same for the card. The shaders take straight colour and give it back;
// these effects work on premultiplied colour, so they multiply it in as they
// read and divide it out as they finish.
macro_rules! motion_glsl {
    () => {
        concat!(
            "uint moHash(uint a,uint b,uint c,uint d){uint h=a*2654435761u^b*374761393u^c*668265263u^d*2246822519u;",
            "h=(h^(h>>13u))*1274126177u;return h^(h>>16u);}",
            "float moUnit(uint h){return float(h&0xffffffu)/16777216.;}",
            "int moWhole(float v){return int(v<0.?-floor(-v+.5):floor(v+.5));}",
            "vec4 moBox(vec2 s){vec4 b=wavyBox;if(!(b.z>0.&&b.w>0.))b=vec4(0.,0.,s);return b;}",
            "vec4 moTexel(int x,int y){vec4 t=wavyPixel(ivec2(x,y));return vec4(t.rgb*t.a,t.a);}",
            "vec4 moSample(vec2 q){q-=.5;vec2 f=floor(q);ivec2 i=ivec2(f);vec2 t=q-f;",
            "return moTexel(i.x,i.y)*((1.-t.x)*(1.-t.y))+moTexel(i.x+1,i.y)*(t.x*(1.-t.y))+",
            "moTexel(i.x,i.y+1)*((1.-t.x)*t.y)+moTexel(i.x+1,i.y+1)*(t.x*t.y);}",
            // The same for one that takes many of them: its four pixels read in one go.
            "vec4 moUp(vec4 t){return vec4(t.rgb*t.a,t.a);}",
            "vec4 moMany(vec2 q){q-=.5;vec2 f=floor(q);vec2 t=q-f;vec4 a,b,c,d;wavyFour(ivec2(f),a,b,c,d);",
            "return moUp(a)*((1.-t.x)*(1.-t.y))+moUp(b)*(t.x*(1.-t.y))+moUp(c)*((1.-t.x)*t.y)+moUp(d)*(t.x*t.y);}",
            "vec4 moStraight(vec4 d){return d.a>0.?vec4(d.rgb/d.a,d.a):vec4(0.);}",
            "vec4 moKept(vec4 v){return v.a>0.?v:vec4(0.);}"
        )
    };
}

// ---- Glitch ------------------------------------------------------------------
fn glitch_amount(v: &[f32]) -> f32 {
    clamp(value(v, 0, 40.0), 0.0, 400.0)
}
fn glitch_split(v: &[f32]) -> f32 {
    clamp(value(v, 3, 8.0), 0.0, 100.0)
}
fn glitch_inert_of(v: &[f32]) -> bool {
    (glitch_amount(v) < 0.01 && glitch_split(v) < 0.01) || clamp(value(v, 2, 35.0), 0.0, 100.0) <= 0.0
}
unsafe extern "C" fn glitch_inert(v: *const f32, n: i32) -> i32 {
    i32::from(glitch_inert_of(values(v, n)))
}
unsafe extern "C" fn glitch_varies(v: *const f32, n: i32) -> i32 {
    i32::from(value(values(v, n), 4, 12.0) > 0.0)
}
unsafe extern "C" fn glitch_reach(v: *const f32, n: i32, _scale: f64) -> f64 {
    let v = values(v, n);
    let r = f64::from(glitch_amount(v)) + f64::from(glitch_split(v));
    if r > 0.0 {
        (r / 16.0).ceil() * 16.0
    } else {
        0.0
    }
}
unsafe extern "C" fn glitch_process(
    pixels: *mut c_void,
    width: i32,
    height: i32,
    stride: i32,
    v: *const f32,
    n: i32,
    context: *const Context,
) -> i32 {
    let Some((v, context)) = begin(v, n, context, width, height) else { return 1 };
    if glitch_inert_of(v) {
        return 0;
    }
    let scale = scale_of(&context);
    let (amount, split) = (f64::from(glitch_amount(v)) * scale, f64::from(glitch_split(v)) * scale);
    let slices = clamp(lround(value(v, 1, 24.0)), 1, 200);
    let density = clamp(value(v, 2, 35.0), 0.0, 100.0) / 100.0;
    let speed = clamp(f64::from(value(v, 4, 12.0)), 0.0, 60.0);
    let seed = trunc_i32(value(v, 5, 1.0)) as u32;
    let step = if speed > 0.0 { trunc_f64_i64((context.seconds * speed + 1e-6).floor()) as u32 } else { 0 };
    let area = box_of(&context, width, height);
    let slice_h = max(1.0, area.h / f64::from(slices));
    let offset = f64::from(unit(hash(seed, step, 7, 0)));
    let (w, rows) = (width as usize, Pixels::new(pixels, stride));
    for_rows(&context, height, #[inline(always)] |begin, end| {
        let mut own = vec![0.0f32; w * 4];
        for y in begin..end {
            let slice = trunc_f64_i32(((f64::from(y) + 0.5 - area.y) / slice_h + offset).floor()) as u32;
            if unit(hash(seed, step, slice, 1)) >= density {
                continue;
            }
            let shift = (f64::from(unit(hash(seed, step, slice, 2))) * 2.0 - 1.0) * amount;
            // Some strips tear the colour apart, some only move.
            let fringe = if unit(hash(seed, step, slice, 3)) < 0.6 { split } else { 0.0 };
            // SAFETY: row y of the host's picture, this worker's alone.
            let p = unsafe { rows.floats(y, w * 4) };
            own.copy_from_slice(p);
            let sample = |x: f64, channel: usize| -> f32 {
                let x = x - 0.5;
                let x0 = trunc_f64_i32(x.floor());
                let t = (x - f64::from(x0)) as f32;
                let a = if x0 >= 0 && x0 < width { own[x0 as usize * 4 + channel] } else { 0.0 };
                let x1 = x0.wrapping_add(1);
                let b = if x1 >= 0 && x1 < width { own[x1 as usize * 4 + channel] } else { 0.0 };
                a * (1.0 - t) + b * t
            };
            for (x, d) in (0..width).zip(p.chunks_exact_mut(4)) {
                let from = f64::from(x) + 0.5 - shift;
                let (ra, ga, ba) = (sample(from - fringe, 3), sample(from, 3), sample(from + fringe, 3));
                d[0] = sample(from - fringe, 0);
                d[1] = sample(from, 1);
                d[2] = sample(from + fringe, 2);
                d[3] = max_list(&[ra, ga, ba]);
            }
        }
    });
    0
}
const GLITCH_SHADER: &str = concat!(
    motion_glsl!(),
    "vec4 moRow(float x,int y){x-=.5;int x0=int(floor(x));float t=x-float(x0);",
    "return moTexel(x0,y)*(1.-t)+moTexel(x0+1,y)*t;}",
    "vec4 wavyEffect(vec4 v,vec2 p,vec2 s){",
    "float amountV=clamp(values[0],0.,400.),splitV=clamp(values[3],0.,100.),densityV=clamp(values[2],0.,100.);",
    "if((amountV<.01&&splitV<.01)||densityV<=0.)return v;",
    "float scale=wavyScale>0.?wavyScale:1.;float amount=amountV*scale,split=splitV*scale;",
    "int slices=clamp(moWhole(values[1]),1,200);float density=densityV/100.;",
    "float speed=clamp(values[4],0.,60.);uint seed=uint(int(values[5]));uint step=0u;",
    "if(speed>0.){float x=wavySeconds*speed;step=uint(int(floor(x+max(1e-6,abs(x)*4e-7))));}",
    "vec4 box=moBox(s);float sliceH=max(1.,box.w/float(slices));",
    "float offset=moUnit(moHash(seed,step,7u,0u));int slice=int(floor((p.y-box.y)/sliceH+offset));",
    "if(moUnit(moHash(seed,step,uint(slice),1u))>=density)return moKept(v);",
    "float shift=(moUnit(moHash(seed,step,uint(slice),2u))*2.-1.)*amount;",
    "float fringe=moUnit(moHash(seed,step,uint(slice),3u))<.6?split:0.;",
    "int y=int(p.y);float from=p.x-shift;",
    "vec4 r=moRow(from-fringe,y),g=moRow(from,y),b=moRow(from+fringe,y);",
    "return moStraight(vec4(r.r,g.g,b.b,max(r.a,max(g.a,b.a))));}\0"
);
static GLITCH_PARAMETERS: Shared<[Parameter; 6]> = Shared([
    number(c"amount", c"Amount", 0.0, 400.0, 40.0, 1.0, Some(c" px"), None),
    number(c"slices", c"Strips", 1.0, 200.0, 24.0, 1.0, None, None),
    number(c"density", c"Density", 0.0, 100.0, 35.0, 1.0, Some(c" %"), None),
    number(c"split", c"Colour Split", 0.0, 100.0, 8.0, 0.5, Some(c" px"), None),
    number(c"speed", c"Speed", 0.0, 60.0, 12.0, 0.5, Some(c" /s"), None),
    number(c"seed", c"Seed", 0.0, 9999.0, 1.0, 1.0, None, None),
]);
static GLITCH_HELP: Shared<[*const c_char; 6]> = Shared([
    c"How far a torn strip can jump sideways, in pixels.".as_ptr(),
    c"How many strips the layer is cut into, top to bottom.".as_ptr(),
    c"How many of the strips tear at once.".as_ptr(),
    c"How far the red and blue are pulled apart on a torn strip.".as_ptr(),
    c"How many times a second the tearing is dealt again. Zero keeps one tear still.".as_ptr(),
    c"Another number, another pattern of tears.".as_ptr(),
]);

// ---- Shake -------------------------------------------------------------------
struct ShakeValues {
    amount: f64,
    rotation: f64,
    speed: f64,
    zoom: f64,
    seed: u32,
    mirror: bool,
}
fn shake_values(v: &[f32]) -> ShakeValues {
    ShakeValues {
        amount: clamp(f64::from(value(v, 0, 20.0)), 0.0, 1000.0),
        rotation: clamp(f64::from(value(v, 1, 2.0)), 0.0, 180.0),
        speed: clamp(f64::from(value(v, 2, 8.0)), 0.0, 60.0),
        zoom: clamp(f64::from(value(v, 3, 100.0)), 10.0, 400.0) / 100.0,
        seed: trunc_i32(value(v, 4, 1.0)) as u32,
        mirror: value(v, 5, 0.0) >= 0.5,
    }
}
fn shake_inert_of(v: &[f32]) -> bool {
    let s = shake_values(v);
    s.amount < 0.01 && s.rotation < 0.001 && (s.zoom - 1.0).abs() < 1e-6
}
unsafe extern "C" fn shake_inert(v: *const f32, n: i32) -> i32 {
    i32::from(shake_inert_of(values(v, n)))
}
unsafe extern "C" fn shake_varies(v: *const f32, n: i32) -> i32 {
    let s = shake_values(values(v, n));
    i32::from(s.speed > 0.0 && (s.amount >= 0.01 || s.rotation >= 0.001))
}
unsafe extern "C" fn shake_reach(v: *const f32, n: i32, _scale: f64) -> f64 {
    let s = shake_values(values(v, n));
    if s.mirror || s.amount <= 0.0 {
        0.0
    } else {
        (s.amount / 16.0).ceil() * 16.0
    }
}
/// It is taken from as far off as it wanders and tips, less where it is enlarged;
/// folded back into its box where its edges are mirrored.
unsafe extern "C" fn shake_reads_beneath(v: *const f32, n: i32, _scale: f64, context: *const Context) -> f64 {
    let s = shake_values(values(v, n));
    let Some(context) = Context::read(context) else { return f64::INFINITY };
    if s.mirror {
        return 0.0;
    }
    let middle = (context.box_x + context.box_width / 2.0, context.box_y + context.box_height / 2.0);
    let angle = s.rotation * PI / 180.0;
    // (Across and down by so much at the most, turned with the picture.)
    let turned = angle.min(PI / 4.0);
    wavy_sdk::past_the_picture_turned(&context, middle, angle, s.amount * (turned.cos() + turned.sin()), s.zoom)
}
unsafe extern "C" fn shake_process(
    pixels: *mut c_void,
    width: i32,
    height: i32,
    stride: i32,
    v: *const f32,
    n: i32,
    context: *const Context,
) -> i32 {
    let Some((v, context)) = begin(v, n, context, width, height) else { return 1 };
    if shake_inert_of(v) {
        return 0;
    }
    let s = shake_values(v);
    let scale = scale_of(&context);
    let t = context.seconds * s.speed;
    let (ox, oy) = (drift(t, s.seed, 0) * s.amount * scale, drift(t, s.seed, 1) * s.amount * scale);
    let angle = drift(t, s.seed, 2) * s.rotation * PI / 180.0;
    let area = box_of(&context, width, height);
    let (cx, cy) = (area.x + area.w / 2.0, area.y + area.h / 2.0);
    let (cs, sn) = ((-angle).cos() / s.zoom, (-angle).sin() / s.zoom);
    let rows = Pixels::new(pixels, stride);
    let kept = copy_of(rows, width, height, &context);
    let source = Picture::new(kept.as_slice(), width, height);
    each_row(rows, width, height, &context, #[inline(always)] |y, p| {
        let dy = f64::from(y) + 0.5 - cy - oy;
        source.sample_row(p, #[inline(always)] |from, xs, ys| {
            for (k, (sx, sy)) in xs.iter_mut().zip(ys.iter_mut()).enumerate() {
                let dx = f64::from(from + k as i32) + 0.5 - cx - ox;
                (*sx, *sy) = (cx + dx * cs - dy * sn, cy + dx * sn + dy * cs);
            }
            if s.mirror {
                reflect_all(xs, area.x, area.x + area.w);
                reflect_all(ys, area.y, area.y + area.h);
            }
        });
    });
    0
}
static SHAKE_PARAMETERS: Shared<[Parameter; 6]> = Shared([
    number(c"amount", c"Amount", 0.0, 1000.0, 20.0, 1.0, Some(c" px"), None),
    number(c"rotation", c"Rotation", 0.0, 180.0, 2.0, 0.1, Some(c"\u{b0}"), None),
    number(c"speed", c"Speed", 0.0, 60.0, 8.0, 0.1, Some(c" /s"), None),
    number(c"zoom", c"Zoom", 10.0, 400.0, 100.0, 1.0, Some(c" %"), None),
    number(c"seed", c"Seed", 0.0, 9999.0, 1.0, 1.0, None, None),
    toggle(c"mirror", c"Mirror Edges", false, None),
]);
static SHAKE_HELP: Shared<[*const c_char; 6]> = Shared([
    c"How far the picture wanders from its place, in pixels.".as_ptr(),
    c"How far it tips either way, in degrees.".as_ptr(),
    c"How many times a second it heads somewhere new. Key it up on the drops for harder hits.".as_ptr(),
    c"Enlarges the picture so its edges stay out of the frame while it shakes.".as_ptr(),
    c"Another number, another shake.".as_ptr(),
    c"Fills what the shake uncovers with the picture mirrored, instead of leaving it empty.".as_ptr(),
]);
const SHAKE_SHADER: &str = concat!(
    motion_glsl!(),
    "float shOne(float at,uint seed,uint channel,uint octave){float i=floor(at),f=at-i;float s=f*f*(3.-2.*f);",
    "float a=moUnit(moHash(seed,uint(int(i)),channel,octave))*2.-1.,b=moUnit(moHash(seed,uint(int(i)+1),channel,octave))*2.-1.;",
    "return a+(b-a)*s;}",
    "float shDrift(float t,uint seed,uint channel){",
    "return clamp(.72*shOne(t,seed,channel,1u)+.28*shOne(t*2.3+17.1,seed,channel,2u),-1.,1.);}",
    "float shReflect(float v,float lo,float hi){float span=hi-lo;if(span<=0.)return lo;float period=span*2.;",
    "float m=mod(v-lo,period);if(m>span)m=period-m;return lo+clamp(m,.5,max(.5,span-.5));}",
    "vec4 wavyEffect(vec4 v,vec2 p,vec2 s){",
    "float amount=clamp(values[0],0.,1000.),rotation=clamp(values[1],0.,180.),speed=clamp(values[2],0.,60.);",
    "float zoom=clamp(values[3],10.,400.)/100.;uint seed=uint(int(values[4]));",
    "if(amount<.01&&rotation<.001&&abs(zoom-1.)<1e-6)return moKept(v);",
    "float scale=wavyScale>0.?wavyScale:1.;float t=wavySeconds*speed;",
    "float ox=shDrift(t,seed,0u)*amount*scale,oy=shDrift(t,seed,1u)*amount*scale;",
    "float angle=shDrift(t,seed,2u)*rotation*3.14159265358979/180.;",
    "vec4 box=moBox(s);float cx=box.x+box.z/2.,cy=box.y+box.w/2.;",
    "float cs=cos(-angle)/zoom,sn=sin(-angle)/zoom;float dx=p.x-cx-ox,dy=p.y-cy-oy;",
    "float sx=cx+dx*cs-dy*sn,sy=cy+dx*sn+dy*cs;",
    "if(values[5]>=.5){sx=shReflect(sx,box.x,box.x+box.z);sy=shReflect(sy,box.y,box.y+box.w);}",
    "return moStraight(moSample(vec2(sx,sy)));}\0"
);

// ---- Mirror ------------------------------------------------------------------
/// The larger side of a fold off the middle is taken from past the smaller one.
unsafe extern "C" fn mirror_reads_beneath(v: *const f32, n: i32, _scale: f64, context: *const Context) -> f64 {
    let v = values(v, n);
    let Some(context) = Context::read(context) else { return f64::INFINITY };
    let mode = clamp(lround(value(v, 0, 0.0)), 0, 4);
    let line = |at: usize, begins: f64, size: f64| begins + size * clamp(f64::from(value(v, at, 50.0)), 0.0, 100.0) / 100.0;
    let (fx, fy) = (line(1, context.box_x, context.box_width), line(2, context.box_y, context.box_height));
    let folded = |at: f64, line: f64, far_side: bool, near_side: bool| if (far_side && at > line) || (near_side && at < line) { 2.0 * line - at } else { at };
    wavy_sdk::past_the_picture(&context, |x, y| (folded(x, fx, mode == 0 || mode == 4, mode == 1), folded(y, fy, mode == 2 || mode == 4, mode == 3)))
}
unsafe extern "C" fn mirror_process(
    pixels: *mut c_void,
    width: i32,
    height: i32,
    stride: i32,
    v: *const f32,
    n: i32,
    context: *const Context,
) -> i32 {
    let Some((v, context)) = begin(v, n, context, width, height) else { return 1 };
    let mode = clamp(lround(value(v, 0, 0.0)), 0, 4);
    let area = box_of(&context, width, height);
    let fx = area.x + area.w * clamp(f64::from(value(v, 1, 50.0)), 0.0, 100.0) / 100.0;
    let fy = area.y + area.h * clamp(f64::from(value(v, 2, 50.0)), 0.0, 100.0) / 100.0;
    let (left_to_right, right_to_left) = (mode == 0 || mode == 4, mode == 1);
    let (top_to_bottom, bottom_to_top) = (mode == 2 || mode == 4, mode == 3);
    let rows = Pixels::new(pixels, stride);
    let kept = copy_of(rows, width, height, &context);
    let source = Picture::new(kept.as_slice(), width, height);
    each_row(rows, width, height, &context, #[inline(always)] |y, p| {
        let mut sy = f64::from(y) + 0.5;
        if (top_to_bottom && sy > fy) || (bottom_to_top && sy < fy) {
            sy = 2.0 * fy - sy;
        }
        for (x, d) in (0..width).zip(p.chunks_exact_mut(4)) {
            let mut sx = f64::from(x) + 0.5;
            if (left_to_right && sx > fx) || (right_to_left && sx < fx) {
                sx = 2.0 * fx - sx;
            }
            if sx == f64::from(x) + 0.5 && sy == f64::from(y) + 0.5 {
                continue;
            }
            d.copy_from_slice(&source.sample(sx, sy));
        }
    });
    0
}
static MIRROR_PARAMETERS: Shared<[Parameter; 3]> = Shared([
    choice(c"mode", c"Fold", c"Left onto Right\nRight onto Left\nTop onto Bottom\nBottom onto Top\nFour Ways", 5, 0),
    number(c"x", c"Line X", 0.0, 100.0, 50.0, 0.1, Some(c" %"), None),
    number(c"y", c"Line Y", 0.0, 100.0, 50.0, 0.1, Some(c" %"), None),
]);
static MIRROR_HELP: Shared<[*const c_char; 3]> = Shared([
    c"Which half is folded onto which. Four Ways folds the top left quarter onto the other three.".as_ptr(),
    c"Where the up-and-down fold line sits, across the layer.".as_ptr(),
    c"Where the side-to-side fold line sits, down the layer.".as_ptr(),
]);
unsafe extern "C" fn mirror_control_state(v: *const f32, n: i32, parameter: i32) -> u32 {
    let mode = clamp(lround(value(values(v, n), 0, 0.0)), 0, 4);
    if parameter == 1 && (mode == 2 || mode == 3) {
        return WFX_CONTROL_DIMMED;
    }
    if parameter == 2 && (mode == 0 || mode == 1) {
        return WFX_CONTROL_DIMMED;
    }
    0
}
const MIRROR_SHADER: &str = concat!(
    motion_glsl!(),
    "vec4 wavyEffect(vec4 v,vec2 p,vec2 s){",
    "int mode=clamp(moWhole(values[0]),0,4);vec4 box=moBox(s);",
    "float fx=box.x+box.z*clamp(values[1],0.,100.)/100.,fy=box.y+box.w*clamp(values[2],0.,100.)/100.;",
    "float sx=p.x,sy=p.y;",
    "if(((mode==2||mode==4)&&sy>fy)||(mode==3&&sy<fy))sy=2.*fy-sy;",
    "if(((mode==0||mode==4)&&sx>fx)||(mode==1&&sx<fx))sx=2.*fx-sx;",
    "if(sx==p.x&&sy==p.y)return moKept(v);",
    "return moStraight(moSample(vec2(sx,sy)));}\0"
);

// ---- Kaleidoscope --------------------------------------------------------------
unsafe extern "C" fn kaleido_process(
    pixels: *mut c_void,
    width: i32,
    height: i32,
    stride: i32,
    v: *const f32,
    n: i32,
    context: *const Context,
) -> i32 {
    let Some((v, context)) = begin(v, n, context, width, height) else { return 1 };
    let segments = clamp(lround(value(v, 0, 6.0)), 2, 64);
    let turn = f64::from(value(v, 1, 0.0)) * PI / 180.0;
    let area = box_of(&context, width, height);
    let cx = area.x + area.w * clamp(f64::from(value(v, 2, 50.0)), -100.0, 200.0) / 100.0;
    let cy = area.y + area.h * clamp(f64::from(value(v, 3, 50.0)), -100.0, 200.0) / 100.0;
    let zoom = clamp(f64::from(value(v, 4, 100.0)), 10.0, 1000.0) / 100.0;
    let wedge = 2.0 * PI / f64::from(segments);
    let rows = Pixels::new(pixels, stride);
    let kept = copy_of(rows, width, height, &context);
    let source = Picture::new(kept.as_slice(), width, height);
    each_row(rows, width, height, &context, #[inline(always)] |y, p| {
        let dy = f64::from(y) + 0.5 - cy;
        source.sample_row(p, #[inline(always)] |first, xs, ys| {
            for (k, (sx, sy)) in xs.iter_mut().zip(ys.iter_mut()).enumerate() {
                let dx = f64::from(first + k as i32) + 0.5 - cx;
                let r = (dx * dx + dy * dy).sqrt() / zoom;
                let a = quick::atan2(dy, dx) - turn;
                // How far into its wedge that is, folded over in the wedge's middle.
                let m = a - wedge * whole_below(a / wedge);
                let m = if m > wedge / 2.0 { wedge - m } else { m };
                let (sine, cosine) = quick::sin_cos(m + turn);
                (*sx, *sy) = (cx + r * cosine, cy + r * sine);
            }
            reflect_all(xs, area.x, area.x + area.w);
            reflect_all(ys, area.y, area.y + area.h);
        });
    });
    0
}
const KALEIDO_SHADER: &str = concat!(
    motion_glsl!(),
    "float kaReflect(float v,float lo,float hi){float span=hi-lo;if(span<=0.)return lo;float period=span*2.;",
    "float m=mod(v-lo,period);if(m>span)m=period-m;return lo+clamp(m,.5,max(.5,span-.5));}",
    "vec4 wavyEffect(vec4 v,vec2 p,vec2 s){",
    "const float pi=3.14159265358979;int segments=clamp(moWhole(values[0]),2,64);",
    "float turn=mod(values[1],360.)*pi/180.;vec4 box=moBox(s);",
    "float cx=box.x+box.z*clamp(values[2],-100.,200.)/100.,cy=box.y+box.w*clamp(values[3],-100.,200.)/100.;",
    "float zoom=clamp(values[4],10.,1000.)/100.;float wedge=2.*pi/float(segments);",
    "vec2 d=p-vec2(cx,cy);float r=sqrt(d.x*d.x+d.y*d.y)/zoom;",
    "float a=(r>0.?atan(d.y,d.x):0.)-turn;float m=mod(a,wedge);if(m>wedge/2.)m=wedge-m;a=m+turn;",
    "float sx=kaReflect(cx+r*cos(a),box.x,box.x+box.z),sy=kaReflect(cy+r*sin(a),box.y,box.y+box.w);",
    "return moStraight(moSample(vec2(sx,sy)));}\0"
);
static KALEIDO_PARAMETERS: Shared<[Parameter; 5]> = Shared([
    number(c"segments", c"Segments", 2.0, 64.0, 6.0, 1.0, None, None),
    number(c"angle", c"Angle", -36000.0, 36000.0, 0.0, 0.5, Some(c"\u{b0}"), None),
    number(c"x", c"Centre X", -100.0, 200.0, 50.0, 0.1, Some(c" %"), None),
    number(c"y", c"Centre Y", -100.0, 200.0, 50.0, 0.1, Some(c" %"), None),
    number(c"zoom", c"Zoom", 10.0, 1000.0, 100.0, 1.0, Some(c" %"), None),
]);
static KALEIDO_HELP: Shared<[*const c_char; 5]> = Shared([
    c"How many mirrored wedges go round the centre.".as_ptr(),
    c"Turns the wedges over the picture. Key it to make the pattern bloom.".as_ptr(),
    c"Where the centre is, across the layer.".as_ptr(),
    c"Where the centre is, down the layer.".as_ptr(),
    c"Enlarges the pattern around its centre.".as_ptr(),
]);

// ---- Pixelate ------------------------------------------------------------------
fn pixelate_inert_of(v: &[f32]) -> bool {
    value(v, 0, 16.0) <= 1.0
}
unsafe extern "C" fn pixelate_inert(v: *const f32, n: i32) -> i32 {
    i32::from(pixelate_inert_of(values(v, n)))
}
/// Past the layer itself, which it takes all of: across a block. (One that the
/// picture's edge cuts is the average of what is left of it.)
unsafe extern "C" fn pixelate_reads(v: *const f32, n: i32, _scale: f64, _: *const Context) -> f64 {
    clamp(f64::from(value(values(v, n), 0, 16.0)), 1.0, 1000.0)
}
unsafe extern "C" fn pixelate_process(
    pixels: *mut c_void,
    width: i32,
    height: i32,
    stride: i32,
    v: *const f32,
    n: i32,
    context: *const Context,
) -> i32 {
    let Some((v, context)) = begin(v, n, context, width, height) else { return 1 };
    if pixelate_inert_of(v) {
        return 0;
    }
    let size = max(1.0, clamp(f64::from(value(v, 0, 16.0)), 1.0, 1000.0) * scale_of(&context));
    let area = box_of(&context, width, height);
    let (cx, cy) = (area.x + area.w / 2.0, area.y + area.h / 2.0);
    let cell_of = |at: f64, centre: f64| trunc_f64_i32(((at - centre) / size + 0.5).floor());
    let (first_x, last_x) = (cell_of(0.5, cx), cell_of(f64::from(width) - 0.5, cx));
    let (first_y, last_y) = (cell_of(0.5, cy), cell_of(f64::from(height) - 0.5, cy));
    let (columns, rows_of_blocks) = (last_x.wrapping_sub(first_x).wrapping_add(1), last_y.wrapping_sub(first_y).wrapping_add(1));
    let cell_x: Vec<i32> = (0..width).map(|x| cell_of(f64::from(x) + 0.5, cx).wrapping_sub(first_x)).collect();
    let cell_y: Vec<i32> = (0..height).map(|y| cell_of(f64::from(y) + 0.5, cy).wrapping_sub(first_y)).collect();
    // A box so far out that its blocks' numbers run past an int's range makes
    // places outside the tables; the C++ wrote there. Left as it was.
    if columns < 1
        || columns > width + 1
        || rows_of_blocks < 1
        || rows_of_blocks > height + 1
        || cell_x.iter().any(|&c| c < 0 || c >= columns)
        || cell_y.iter().any(|&c| c < 0 || c >= rows_of_blocks)
    {
        return 0;
    }
    // The image rows each row of blocks covers.
    let mut row_start = vec![height; rows_of_blocks as usize + 1];
    for y in (0..height).rev() {
        row_start[cell_y[y as usize] as usize] = y;
    }
    for r in (0..rows_of_blocks as usize).rev() {
        row_start[r] = min(row_start[r], row_start[r + 1]);
    }
    // Every image row's sums under each block, on all the cores; then every
    // row adds up the rows of its own row of blocks and writes the averages.
    let line = columns as usize * 5;
    let mut partial = vec![0.0f32; height as usize * line];
    let sums = Shared32(partial.as_mut_ptr());
    let rows = Pixels::new(pixels, stride);
    let (w, cell_x, cell_y, row_start) = (width as usize, &cell_x, &cell_y, &row_start);
    for_rows(&context, height, #[inline(always)] |begin, end| {
        for y in begin..end {
            // SAFETY: row y of the sums and of the picture, this worker's alone.
            let (s, p) = unsafe { (std::slice::from_raw_parts_mut(sums.at(y as usize * line), line), rows.floats(y, w * 4)) };
            // A run of pixels under one block at a time, its sums held in a
            // register meanwhile: each channel added up pixel after pixel, as
            // the C++ added it into the row of sums.
            let mut x = 0;
            while x < w {
                let cell = cell_x[x];
                // SAFETY: every block number was checked to be below `columns`,
                // a row of sums holds five floats for each, and the pixels
                // read are on the row; SSE is part of x86-64.
                unsafe {
                    let c = s.as_mut_ptr().add(cell as usize * 5);
                    let (mut total, mut count) = (_mm_loadu_ps(c), *c.add(4));
                    while x < w && cell_x[x] == cell {
                        total = _mm_add_ps(total, _mm_loadu_ps(p.as_ptr().add(x * 4)));
                        count += 1.0;
                        x += 1;
                    }
                    _mm_storeu_ps(c, total);
                    *c.add(4) = count;
                }
            }
        }
    });
    let partial = &partial;
    for_rows(&context, height, #[inline(always)] |begin, end| {
        let mut sum = vec![0.0f64; line];
        // Each block's average as the floats every pixel under it gets: the
        // same conversion of the same double, made once instead of per pixel.
        let mut average = vec![[0.0f32; 4]; columns as usize];
        let mut made = -1;
        for y in begin..end {
            let r = cell_y[y as usize];
            if r != made {
                sum.fill(0.0);
                for yy in row_start[r as usize]..row_start[r as usize + 1] {
                    let s = &partial[yy as usize * line..][..line];
                    for (total, &part) in sum.iter_mut().zip(s.iter()) {
                        *total += f64::from(part);
                    }
                }
                for (s, a) in sum.chunks_exact_mut(5).zip(average.iter_mut()) {
                    if s[4] > 0.0 {
                        for k in 0..4 {
                            s[k] /= s[4];
                        }
                    }
                    for k in 0..4 {
                        a[k] = s[k] as f32;
                    }
                }
                made = r;
            }
            // SAFETY: row y of the host's picture, this worker's alone.
            let p = unsafe { rows.floats(y, w * 4) };
            for (pixel, &cell) in p.chunks_exact_mut(4).zip(cell_x.iter()) {
                // SAFETY: every block number was checked to be below `columns`.
                pixel.copy_from_slice(unsafe { average.get_unchecked(cell as usize) });
            }
        }
    });
    0
}
static PIXELATE_PARAMETERS: Shared<[Parameter; 1]> = Shared([number(c"size", c"Block Size", 1.0, 1000.0, 16.0, 1.0, Some(c" px"), None)]);
static PIXELATE_HELP: Shared<[*const c_char; 1]> = Shared([c"How big each block is, in pixels. 1 leaves the picture as it is.".as_ptr()]);
unsafe extern "C" fn pixelate_shader_passes(v: *const f32, n: i32, context: *const Context) -> i32 {
    let v = values(v, n);
    let Some(context) = Context::read(context) else { return 1 };
    if pixelate_inert_of(v) {
        return 1;
    }
    if max(1.0, clamp(f64::from(value(v, 0, 16.0)), 1.0, 1000.0) * scale_of(&context)) > 256.0 {
        0
    } else {
        2
    }
}
const PIXELATE_SHADER: &str = concat!(
    motion_glsl!(),
    "float pxCell(float at,float c,float size){float k=floor((at-c)/size+.5);",
    "if(at<c+(k-.5)*size)k-=1.;else if(at>=c+(k+.5)*size)k+=1.;return k;}",
    "vec4 wavyEffect(vec4 v,vec2 p,vec2 s){",
    "if(values[0]<=1.)return moKept(v);float scale=wavyScale>0.?wavyScale:1.;",
    "float size=max(1.,clamp(values[0],1.,1000.)*scale);vec4 box=moBox(s);bool across=wavyPass==0;",
    "float c=across?box.x+box.z/2.:box.y+box.w/2.,at=across?p.x:p.y;int limit=across?int(s.x):int(s.y);",
    "float k=pxCell(at,c,size);",
    "int first=max(0,int(ceil(c+(k-.5)*size-.5))-1),last=min(limit-1,int(ceil(c+(k+.5)*size-.5)));",
    "vec4 sum=vec4(0.);float count=0.;",
    "for(int i=first;i<=last;++i){if(pxCell(float(i)+.5,c,size)!=k)continue;",
    "sum+=across?moTexel(i,int(p.y)):moTexel(int(p.x),i);count+=1.;}",
    "return moStraight(sum/max(count,1.));}\0"
);

// ---- Directional Blur ------------------------------------------------------------
// Both blurs here are a few passes of four samples, each pass four times finer
// than the one before: three passes average 64 evenly spaced samples for the
// price of twelve.
const COMB_TAPS: i32 = 4;
/// How many passes keep the samples no more than a pixel and a half apart
/// over `span` pixels.
fn comb_passes(span: f64) -> i32 {
    let mut passes = 1;
    let mut samples = f64::from(COMB_TAPS);
    while samples * 1.5 < span && passes < 6 {
        passes += 1;
        samples *= f64::from(COMB_TAPS);
    }
    passes
}
/// Runs the passes, each reading the whole picture the one before left and
/// writing a row at a time: blur_row(pass, picture, y, out). They go back and
/// forth between two buffers, and the last writes straight into the layer.
fn run_passes<F: Fn(i32, &[f32], i32, &mut [f32]) + Sync>(
    rows: Pixels,
    width: i32,
    height: i32,
    context: &Context,
    passes: i32,
    blur_row: F,
) {
    let line = width as usize * 4;
    let count = line * height as usize;
    let mut first = Scratch::new(count);
    let mut second = Scratch::new(if passes > 1 { count } else { 0 });
    let buffers = [Shared32(first.as_mut_ptr()), Shared32(second.as_mut_ptr())];
    let to = buffers[0];
    for_rows(context, height, #[inline(always)] |begin, end| {
        for y in begin..end {
            // SAFETY: row y of the layer and of the copy, this worker's alone.
            unsafe { std::ptr::copy_nonoverlapping(rows.row_ptr(y), to.at(y as usize * line), line) };
        }
    });
    let (mut from, mut spare) = (0, 1);
    for pass in 0..passes {
        let last = pass + 1 == passes;
        // SAFETY: what the pass before left, only read while this one writes
        // the other buffer, or the layer.
        let read = unsafe { std::slice::from_raw_parts(buffers[from].0 as *const f32, count) };
        let write = buffers[spare];
        for_rows(context, height, #[inline(always)] |begin, end| {
            for y in begin..end {
                // SAFETY: row y, this worker's alone.
                let out = unsafe {
                    if last {
                        rows.floats(y, line)
                    } else {
                        std::slice::from_raw_parts_mut(write.at(y as usize * line), line)
                    }
                };
                blur_row(pass, read, y, out);
            }
        });
        if !last {
            std::mem::swap(&mut from, &mut spare);
        }
    }
}
/// Pixels of four floats, `count` of them at `input`, with at least `pad`
/// pixels of nothing before and after (pad >= half + 2). Each becomes the
/// average over a box `half` wide either side of its centre, written to `out`,
/// `out_step` floats apart -- a running sum, one add and one take-away a pixel
/// however long the box.
///
/// # Safety
/// The pixels and their pads are there to read, and `out` to write.
#[inline(always)]
unsafe fn slide_box(input: *const f32, count: i32, half: f64, out: *mut f32, out_step: usize) {
    // Pixel k covers [k, k+1); the box of pixel x covers [x + .5 - half,
    // x + .5 + half). Its whole pixels are a running sum, and its two
    // part-covered ends take the same shares every time.
    let (low0, high0) = (0.5 - half, 0.5 + half);
    let (first_whole, last_part) = (trunc_f64_i32(low0.floor()), trunc_f64_i32(high0.floor()));
    let low_share = (1.0 - (low0 - f64::from(first_whole))) as f32;
    let high_share = (high0 - f64::from(last_part)) as f32;
    let across = (1.0 / (2.0 * half)) as f32;
    let mut inner = _mm_setzero_ps();
    for k in first_whole + 1..last_part {
        inner = _mm_add_ps(inner, _mm_loadu_ps(input.offset(k as isize * 4)));
    }
    let (low_w, high_w, scale) = (_mm_set1_ps(low_share), _mm_set1_ps(high_share), _mm_set1_ps(across));
    let one = last_part == first_whole;
    let twice = _mm_set1_ps((2.0 * half) as f32);
    let running = last_part > first_whole + 1;
    for x in 0..count {
        let lo = input.offset((first_whole + x) as isize * 4);
        let h = _mm_loadu_ps(input.offset((last_part + x) as isize * 4));
        let total = if one {
            _mm_mul_ps(h, twice)
        } else {
            _mm_add_ps(_mm_add_ps(_mm_mul_ps(_mm_loadu_ps(lo), low_w), inner), _mm_mul_ps(h, high_w))
        };
        _mm_storeu_ps(out.add(x as usize * out_step), _mm_mul_ps(total, scale));
        if running {
            inner = _mm_add_ps(inner, _mm_sub_ps(h, _mm_loadu_ps(lo.add(4))));
        }
    }
}
/// a + (b - a) * f, a pixel at a time.
#[inline(always)]
unsafe fn blend_pixel(a: *const f32, b: *const f32, f: f32, out: *mut f32) {
    let va = _mm_loadu_ps(a);
    _mm_storeu_ps(out, _mm_add_ps(va, _mm_mul_ps(_mm_sub_ps(_mm_loadu_ps(b), va), _mm_set1_ps(f))));
}
static NOTHING: [f32; 8] = [0.0; 8];
/// A long smear, done in time that does not grow with its length. The
/// picture is sheared so the smear's direction runs along its rows (or
/// columns), each line is averaged over the smear's length with a running sum,
/// and the result is sheared back.
fn shear_smear(rows: Pixels, width: i32, height: i32, context: &Context, ux: f64, uy: f64, length: f64) {
    let nothing = &NOTHING;
    let (w, h) = (width as usize, height as usize);
    // A pixel of the layer, or nothing past its edges.
    let pixel = |x: i32, y: i32| -> *const f32 {
        if x >= 0 && y >= 0 && x < width && y < height {
            // SAFETY: row y of the layer, read only here.
            unsafe { rows.row_ptr(y).add(x as usize * 4) as *const f32 }
        } else {
            nothing.as_ptr()
        }
    };
    // Where along a sheared line it is over the picture (from -1 to size, so
    // the blends at the edge are in), with two to spare: first and last index.
    let span = |j: f64, offset: f64, slope: f64, size: i32, along: i32| -> (i32, i32) {
        let (mut first, mut last) = (0.0, f64::from(along - 1));
        if slope.abs() > 1e-12 {
            let a = (-1.0 - j + offset) / slope;
            let b = (f64::from(size) - j + offset) / slope;
            first = min(a, b);
            last = max(a, b);
        } else if j - offset < -1.5 || j - offset > f64::from(size) + 0.5 {
            // (Half a line to spare: at 180 or 360 degrees the slope is a rounding away
            // from none, and the lines -1 and `size` are read there.)
            return (0, -1);
        }
        (max(0, trunc_f64_i32(first.floor()).wrapping_sub(2)), min(along - 1, trunc_f64_i32(last.ceil()).wrapping_add(2)))
    };
    // Sheared from the pixel the layer's middle lies in, so that it is read
    // between the same pixels however much of it the raster holds.
    let (mid_x, mid_y) = middle_pixel(context, width, height);
    // The room to leave before the first line, for the farthest a line `size`
    // long drops, and how many more lines that and the farthest it rises make.
    let room = |slope: f64, mid: i32, size: i32| -> (f64, i32) {
        let ends = (f64::from(-mid) * slope, f64::from(size - 1 - mid) * slope);
        let (most, least) = (max(ends.0, ends.1).ceil(), max(-ends.0, -ends.1).ceil());
        (most + 1.0, trunc_f64_i32(most + least) + 2)
    };
    if ux.abs() >= uy.abs() {
        // Closer to side to side: lines of the sheared picture run along the
        // smear. Line j, column x is the picture at (x, j - offset + (x - mid_x) * rise).
        let rise = uy / ux;
        let half = length / 2.0 * ux.abs();
        let (offset, more) = room(rise, mid_x, width);
        let lines = height + more;
        let line = w * 4;
        let pad = trunc_f64_i32(half.ceil()) + 2;
        // A line's drop at column x is the same for every line: whole rows and
        // the part of one, worked out once. Going back, the drop is the other way.
        let (mut drop, mut back) = (vec![0i32; w], vec![0i32; w]);
        let (mut drop_part, mut back_part) = (vec![0.0f32; w], vec![0.0f32; w]);
        for x in 0..width {
            let (d, b) = (f64::from(x - mid_x) * rise, f64::from(mid_x - x) * rise);
            let (fd, fb) = (d.floor(), b.floor());
            let i = x as usize;
            drop[i] = trunc_f64_i32(fd);
            drop_part[i] = (d - fd) as f32;
            back[i] = trunc_f64_i32(fb);
            back_part[i] = (b - fb) as f32;
        }
        let shift = trunc_f64_i32(offset);
        let mut sheared = Scratch::new(lines as usize * line);
        let s = Shared32(sheared.as_mut_ptr());
        let (drop, drop_part) = (&drop, &drop_part);
        for_rows(context, lines, #[inline(always)] |begin, end| {
            let mut run = vec![0.0f32; (w + 2 * pad as usize) * 4];
            let values = pad as usize * 4;
            for j in begin..end {
                let (first, last) = span(f64::from(j), offset + f64::from(mid_x) * rise, rise, height, width);
                if last < first {
                    continue;
                }
                let count = last - first + 1;
                run[..values].fill(0.0);
                run[values + count as usize * 4..values + (count + pad) as usize * 4].fill(0.0);
                for x in first..=last {
                    let y0 = j - shift + drop[x as usize];
                    let to = &mut run[values + (x - first) as usize * 4..][..4];
                    // SAFETY: two pixels of the layer (or nothing) read, four floats written.
                    unsafe { blend_pixel(pixel(x, y0), pixel(x, y0 + 1), drop_part[x as usize], to.as_mut_ptr()) };
                }
                // SAFETY: the run has its pads either side; line j of the
                // sheared picture is this worker's, and first + count <= width.
                unsafe { slide_box(run.as_ptr().add(values), count, half, s.at(j as usize * line + first as usize * 4), 4) };
            }
        });
        let sheared = sheared.as_slice();
        let (back, back_part) = (&back, &back_part);
        each_row(rows, width, height, context, #[inline(always)] |y, out| {
            for (x, o) in out.chunks_exact_mut(4).enumerate() {
                let j0 = (y + shift + back[x]) as usize;
                let (a, b) = (&sheared[j0 * line + x * 4..][..4], &sheared[(j0 + 1) * line + x * 4..][..4]);
                // SAFETY: four floats each, read and written.
                unsafe { blend_pixel(a.as_ptr(), b.as_ptr(), back_part[x], o.as_mut_ptr()) };
            }
        });
        return;
    }
    // Closer to up and down: columns of the sheared picture run along the
    // smear. Row y, column i is the picture at (i - offset + (y - mid_y) * lean, y).
    let lean = ux / uy;
    let half = length / 2.0 * uy.abs();
    let (offset, more) = room(lean, mid_y, height);
    let columns = width + more;
    let wide = columns as usize * 4;
    let pad = trunc_f64_i32(half.ceil()) + 2;
    let mut sheared = Scratch::new(h * wide);
    let mut smeared = Scratch::new(h * wide);
    let (s, m) = (Shared32(sheared.as_mut_ptr()), Shared32(smeared.as_mut_ptr()));
    for_rows(context, height, #[inline(always)] |begin, end| {
        for y in begin..end {
            // SAFETY: row y of the sheared picture, this worker's alone.
            let out = unsafe { std::slice::from_raw_parts_mut(s.at(y as usize * wide), wide) };
            // Nothing where the row is off the picture: the columns read it.
            // Picture column i - offset + (y - mid_y) * lean runs from -1 to width here.
            let across = f64::from(y - mid_y) * lean;
            let first = max(0, trunc_f64_i32((-1.0 + offset - across).floor()).wrapping_sub(2));
            let last = min(columns - 1, trunc_f64_i32((f64::from(width) + offset - across).ceil()).wrapping_add(2));
            out[..first as usize * 4].fill(0.0);
            if last >= first {
                out[(last + 1) as usize * 4..].fill(0.0);
            } else {
                out.fill(0.0);
                continue;
            }
            // SAFETY: row y of the layer, read only here.
            let source = unsafe { rows.row_ptr(y) as *const f32 };
            // The whole row moves by the same amount: a whole number of pixels
            // and the part of one.
            let moved = across - offset;
            let whole = moved.floor();
            let (by, part) = (trunc_f64_i32(whole), (moved - whole) as f32);
            for i in first..=last {
                let x0 = i.wrapping_add(by);
                let x1 = x0.wrapping_add(1);
                // SAFETY: a pixel of the row, or nothing.
                unsafe {
                    let a = if x0 >= 0 && x0 < width { source.add(x0 as usize * 4) } else { nothing.as_ptr() };
                    let b = if x1 >= 0 && x1 < width { source.add(x1 as usize * 4) } else { nothing.as_ptr() };
                    blend_pixel(a, b, part, out[i as usize * 4..][..4].as_mut_ptr());
                }
            }
        }
    });
    let read = sheared.as_slice();
    // Four neighbouring columns at a time: each row's part of them is one
    // cache line, read and written whole instead of a quarter of it four
    // times over. Every column is still its own run, summed in its own order.
    for_rows(context, columns, #[inline(always)] |begin, end| {
        let run_floats = (h + 2 * pad as usize) * 4;
        let mut runs = vec![0.0f32; 4 * run_floats];
        let mut done = vec![0.0f32; 4 * h * 4];
        let values = pad as usize * 4;
        let mut i = begin as usize;
        while i < end as usize {
            let group = min(4, end as usize - i);
            for y in 0..h {
                let from = &read[y * wide + i * 4..][..group * 4];
                for (k, pixel) in from.chunks_exact(4).enumerate() {
                    runs[k * run_floats + values + y * 4..][..4].copy_from_slice(pixel);
                }
            }
            for k in 0..group {
                // SAFETY: each run has its pads either side, and its done
                // column room for the whole height.
                unsafe { slide_box(runs.as_ptr().add(k * run_floats + values), height, half, done.as_mut_ptr().add(k * h * 4), 4) };
            }
            for y in 0..h {
                for k in 0..group {
                    // SAFETY: columns i to i + group of the smeared picture, this worker's alone.
                    unsafe { std::ptr::copy_nonoverlapping(done.as_ptr().add(k * h * 4 + y * 4), m.at(y * wide + (i + k) * 4), 4) };
                }
            }
            i += group;
        }
    });
    let smeared = smeared.as_slice();
    each_row(rows, width, height, context, #[inline(always)] |y, out| {
        let from = &smeared[y as usize * wide..][..wide];
        let moved = offset - f64::from(y - mid_y) * lean;
        let whole = moved.floor();
        let (by, part) = (trunc_f64_i32(whole), (moved - whole) as f32);
        for (x, o) in out.chunks_exact_mut(4).enumerate() {
            let at = (x as i32 + by) as usize * 4;
            let ab = &from[at..at + 8];
            // SAFETY: eight floats read, four written.
            unsafe { blend_pixel(ab.as_ptr(), ab.as_ptr().add(4), part, o.as_mut_ptr()) };
        }
    });
}
const SHEAR_FROM: f64 = 24.0;
fn directional_length(v: &[f32]) -> f64 {
    clamp(f64::from(value(v, 1, 20.0)), 0.0, 1000.0)
}
unsafe extern "C" fn directional_inert(v: *const f32, n: i32) -> i32 {
    i32::from(directional_length(values(v, n)) < 0.5)
}
unsafe extern "C" fn directional_reach(v: *const f32, n: i32, _scale: f64) -> f64 {
    let length = directional_length(values(v, n));
    if length > 0.0 {
        (length / 2.0 / 16.0).ceil() * 16.0
    } else {
        0.0
    }
}
/// Half the smear either way.
unsafe extern "C" fn directional_reads(v: *const f32, n: i32, _scale: f64, _: *const Context) -> f64 {
    directional_length(values(v, n)) / 2.0
}
#[derive(Clone, Copy, Default)]
struct Tap {
    ox: i32,
    oy: i32,
    w00: f32,
    w10: f32,
    w01: f32,
    w11: f32,
    dx: f64,
    dy: f64,
}
unsafe extern "C" fn directional_process(
    pixels: *mut c_void,
    width: i32,
    height: i32,
    stride: i32,
    v: *const f32,
    n: i32,
    context: *const Context,
) -> i32 {
    let Some((v, context)) = begin(v, n, context, width, height) else { return 1 };
    if directional_length(v) < 0.5 {
        return 0;
    }
    let length = directional_length(v) * scale_of(&context);
    if length < 0.5 {
        return 0;
    }
    let angle = f64::from(value(v, 0, 0.0)) * PI / 180.0;
    let (ux, uy) = (angle.cos(), angle.sin());
    let rows = Pixels::new(pixels, stride);
    // Past a few passes of samples the running sum is quicker.
    if length > SHEAR_FROM {
        shear_smear(rows, width, height, &context, ux, uy, length);
        return 0;
    }
    // N samples a length/N apart, centred on the pixel. Every pixel takes the
    // same four shifts in a pass, so their whole pixels and bilinear weights
    // are worked out once.
    let passes = comb_passes(length);
    let mut taps = vec![[Tap::default(); 4]; passes as usize];
    let mut step = length / pow_c(f64::from(COMB_TAPS), f64::from(passes));
    for four in taps.iter_mut() {
        for (i, tap) in four.iter_mut().enumerate() {
            let along = (i as f64 - f64::from(COMB_TAPS - 1) / 2.0) * step;
            let (dx, dy) = (ux * along, uy * along);
            let (fx, fy) = (dx.floor(), dy.floor());
            let (tx, ty) = ((dx - fx) as f32, (dy - fy) as f32);
            *tap = Tap {
                ox: trunc_f64_i32(fx),
                oy: trunc_f64_i32(fy),
                w00: (1.0 - tx) * (1.0 - ty),
                w10: tx * (1.0 - ty),
                w01: (1.0 - tx) * ty,
                w11: tx * ty,
                dx,
                dy,
            };
        }
        step *= f64::from(COMB_TAPS);
    }
    let line = width as usize * 4;
    let taps = &taps;
    run_passes(rows, width, height, &context, passes, #[inline(always)] |pass, from, y, out| {
        let four = &taps[pass as usize];
        let picture = Picture::new(from, width, height);
        // Where on this row all four taps land inside the picture.
        let (mut left, mut right) = (0, width);
        let mut row_inside = true;
        for t in four.iter() {
            row_inside = row_inside && y + t.oy >= 0 && y + t.oy + 1 < height;
            left = max(left, t.ox.wrapping_neg());
            right = min(right, width - 1 - t.ox);
        }
        if !row_inside {
            left = 0;
            right = 0;
        }
        let quarter = 1.0f32 / COMB_TAPS as f32;
        for (x, o) in (0..width).zip(out.chunks_exact_mut(4)) {
            if x >= left && x < right {
                // SAFETY: inside, every tap and the pixels beside and below it
                // are in the picture; SSE is part of x86-64.
                unsafe {
                    let mut total = _mm_setzero_ps();
                    for t in four.iter() {
                        let a = from.as_ptr().add((y + t.oy) as usize * line + (x + t.ox) as usize * 4);
                        let c = a.add(line);
                        total = _mm_add_ps(
                            total,
                            _mm_add_ps(
                                _mm_add_ps(_mm_mul_ps(_mm_loadu_ps(a), _mm_set1_ps(t.w00)), _mm_mul_ps(_mm_loadu_ps(a.add(4)), _mm_set1_ps(t.w10))),
                                _mm_add_ps(_mm_mul_ps(_mm_loadu_ps(c), _mm_set1_ps(t.w01)), _mm_mul_ps(_mm_loadu_ps(c.add(4)), _mm_set1_ps(t.w11))),
                            ),
                        );
                    }
                    _mm_storeu_ps(o.as_mut_ptr(), _mm_mul_ps(total, _mm_set1_ps(quarter)));
                }
                continue;
            }
            let mut sum = [0.0f32; 4];
            for t in four.iter() {
                let tap = picture.sample(f64::from(x) + 0.5 + t.dx, f64::from(y) + 0.5 + t.dy);
                for k in 0..4 {
                    sum[k] += tap[k];
                }
            }
            for k in 0..4 {
                o[k] = sum[k] * quarter;
            }
        }
    });
    0
}
static DIRECTIONAL_PARAMETERS: Shared<[Parameter; 2]> = Shared([
    number(c"angle", c"Direction", -360.0, 360.0, 0.0, 1.0, Some(c"\u{b0}"), None),
    number(c"length", c"Length", 0.0, 1000.0, 20.0, 1.0, Some(c" px"), None),
]);
static DIRECTIONAL_HELP: Shared<[*const c_char; 2]> = Shared([
    c"Which way the picture is smeared. 0 is side to side, 90 up and down.".as_ptr(),
    c"How long the smear is, in pixels.".as_ptr(),
]);
unsafe extern "C" fn directional_shader_passes(v: *const f32, n: i32, context: *const Context) -> i32 {
    let v = values(v, n);
    let Some(context) = Context::read(context) else { return 1 };
    if directional_length(v) < 0.5 {
        return 1;
    }
    let length = directional_length(v) * scale_of(&context);
    if length < 0.5 {
        return 1;
    }
    if length > SHEAR_FROM {
        0
    } else {
        comb_passes(length)
    }
}
const DIRECTIONAL_SHADER: &str = concat!(
    motion_glsl!(),
    "vec4 wavyEffect(vec4 v,vec2 p,vec2 s){",
    "float scale=wavyScale>0.?wavyScale:1.;float len=clamp(values[1],0.,1000.)*scale;",
    "if(clamp(values[1],0.,1000.)<.5||len<.5)return moKept(v);",
    "float angle=mod(values[0],360.)*3.14159265358979/180.;vec2 u=vec2(cos(angle),sin(angle));",
    "float step=len/pow(4.,float(wavyPasses))*pow(4.,float(wavyPass));",
    "vec4 sum=vec4(0.);for(int i=0;i<4;++i)sum+=moMany(p+u*((float(i)-1.5)*step));",
    "return moStraight(sum*.25);}\0"
);

// ---- Zoom Blur -------------------------------------------------------------------
fn zoom_amount(v: &[f32]) -> f64 {
    clamp(f64::from(value(v, 0, 20.0)), 0.0, 95.0) / 100.0
}
unsafe extern "C" fn zoom_inert(v: *const f32, n: i32) -> i32 {
    i32::from(zoom_amount(values(v, n)) <= 0.0)
}
/// The same however large the picture is; smeared further than so many hundredths of the
/// layer it runs past that, and is cut off there.
unsafe extern "C" fn zoom_any_size(v: *const f32, n: i32) -> i32 {
    let v = values(v, n);
    let furthest = 50.0 + (value(v, 1, 50.0) - 50.0).abs().max((value(v, 2, 50.0) - 50.0).abs());
    if zoom_amount(v) * f64::from(furthest) <= 40.0 { wavy_sdk::WFX_ALIKE } else { wavy_sdk::WFX_ALIKE_INSIDE }
}
unsafe extern "C" fn zoom_reach_with_data(v: *const f32, n: i32, _scale: f64, context: *const Context) -> f64 {
    let Some(context) = Context::read(context) else { return 0.0 };
    if !(context.box_width > 0.0 && context.box_height > 0.0) {
        return 0.0;
    }
    let a = max(zoom_amount(values(v, n)), 0.35);
    let reach = hypot_c(context.box_width, context.box_height) / 2.0 * a / (1.0 - a);
    (reach / 32.0).ceil() * 32.0
}
/// The farthest corner of the raster from (cx, cy).
fn farthest_corner(width: f64, height: f64, cx: f64, cy: f64) -> f64 {
    let mut farthest = 0.0f64;
    for x in [0.0, width] {
        for y in [0.0, height] {
            farthest = max(farthest, hypot_c(x - cx, y - cy));
        }
    }
    farthest
}
/// A stretch of a row read from a picture shrunk by `f`, added to `sum`: its
/// pixel k from column `base + f * (first + k)` between the two rows, which lies
/// inside the picture for every one of them.
#[inline(always)]
fn smear_inside(sum: &mut [[f32; 4]], (r0, r1): (&[f32], &[f32]), (uy, ty): (f32, f32), base: f32, f: f32, first: i32, width: i32) {
    let mut at = [0i32; RUN];
    let (mut ux, mut tx) = ([0.0f32; RUN], [0.0f32; RUN]);
    for i in 0..RUN {
        // (Past the stretch's end, which is not written, the last place there is.)
        let sx = base + f * (first + i as i32) as f32;
        let x0 = whole_of(if sx > 0.0 { sx } else { 0.0 });
        at[i] = if x0 < width - 2 { x0 } else { width - 2 };
        let t = sx - at[i] as f32;
        tx[i] = if t < 1.0 { t } else { 1.0 };
        ux[i] = 1.0 - tx[i];
    }
    // The two rows mixed once for the pixels the stretch reads -- no more of
    // them than it writes, and two -- and then read between columns.
    let from = max(at[0], 0) as usize;
    let mut mixed = [[0.0f32; 4]; RUN + 2];
    let there = from * 4..min(width as usize, from + sum.len() + 2) * 4;
    for (m, (a, b)) in mixed.as_flattened_mut().iter_mut().zip(r0[there.clone()].iter().zip(&r1[there])) {
        *m = a * uy + b * ty;
    }
    for (i, o) in sum.iter_mut().enumerate() {
        // The places grow by no more than one a pixel, so it is one of the first
        // RUN + 1 mixed, and the one after it is there too.
        let k = min((at[i] as u32 as usize).wrapping_sub(from), RUN);
        // (Four at a time by name: left to it, the compiler takes the channels of
        // eight pixels apart one number at a time, and is slower than with four.)
        // SAFETY: a pixel read twice and written once; SSE is part of x86-64.
        unsafe {
            let (a, b) = (_mm_loadu_ps(mixed[k].as_ptr()), _mm_loadu_ps(mixed[k + 1].as_ptr()));
            let read = _mm_add_ps(_mm_mul_ps(a, _mm_set1_ps(ux[i])), _mm_mul_ps(b, _mm_set1_ps(tx[i])));
            _mm_storeu_ps(o.as_mut_ptr(), _mm_add_ps(_mm_loadu_ps(o.as_ptr()), read));
        }
    }
}
/// The smear itself, toward (cx, cy), by `amount` of the way: Zoom Blur's, and
/// Light Rays' on the bright parts of a layer. A shrunk picture is the picture
/// scaled about the centre, so for one row of the result each sample comes
/// from one row of the source (two, for the bilinear), stepped across it at a
/// fixed pace.
fn zoom_smear(rows: Pixels, width: i32, height: i32, context: &Context, cx: f64, cy: f64, amount: f64) {
    let farthest = farthest_corner(f64::from(width), f64::from(height), cx, cy);
    let passes = comb_passes(farthest * amount);
    let total = -(1.0 - amount).ln();
    let samples = pow_c(f64::from(COMB_TAPS), f64::from(passes));
    let mut shrink = vec![[0.0f64; 4]; passes as usize];
    let mut step = total / (samples - 1.0);
    for four in shrink.iter_mut() {
        for (i, f) in four.iter_mut().enumerate() {
            *f = (f64::from(-(i as i32)) * step).exp();
        }
        step *= f64::from(COMB_TAPS);
    }
    let line = width as usize * 4;
    // Rows above and below the picture read as nothing.
    let nothing = vec![0.0f32; line];
    let (shrink, nothing) = (&shrink, &nothing);
    /// Where one of a pass's four samples of a row comes from.
    #[derive(Clone, Copy)]
    struct Tap<'a> {
        r0: &'a [f32],
        r1: &'a [f32],
        uy: f32,
        ty: f32,
        /// Source column of result column x: start + f * x.
        start: f64,
        f: f64,
        /// The columns whose two source pixels are both inside the picture.
        left: i32,
        right: i32,
        /// Source column of the first of them.
        base: f32,
    }
    run_passes(rows, width, height, context, passes, #[inline(always)] |pass, from, y, out| {
        let taps = shrink[pass as usize].map(#[inline(always)] |f| {
            // Source row: where this row lands shrunk toward the centre.
            let sy = cy + (f64::from(y) + 0.5 - cy) * f - 0.5;
            let fy = sy.floor();
            let y0 = trunc_f64_i32(fy);
            let ty = (sy - fy) as f32;
            let y1 = y0.wrapping_add(1);
            let row = |y: i32| if y >= 0 && y < height { &from[y as usize * line..][..line] } else { &nothing[..] };
            let start = cx + (0.5 - cx) * f - 0.5;
            let mut left = clamp(trunc_f64_i32((-start / f).ceil()), 0, width);
            let mut right = clamp(trunc_f64_i32(((f64::from(width - 1) - start) / f).ceil()), left, width);
            while left < right && start + f * f64::from(left) < 0.0 {
                left += 1;
            }
            while right > left && start + f * f64::from(right - 1) >= f64::from(width - 1) {
                right -= 1;
            }
            // The run's places only grow, so its two ends say whether every one
            // reads inside the row: they do for any finite place (the loops
            // above), and the edges' way takes over were it ever otherwise.
            let base = (start + f * f64::from(left)) as f32;
            if !(base > -1.0 && base + f as f32 * (right - 1 - left) as f32 <= (width - 1) as f32) {
                right = left;
            }
            Tap { r0: row(y0), r1: row(y1), uy: 1.0 - ty, ty, start, f, left, right, base }
        });
        for (block, out) in out.chunks_mut(RUN * 4).enumerate() {
            let begin = (block * RUN) as i32;
            let end = min(begin + RUN as i32, width);
            let mut sum = [[0.0f32; 4]; RUN];
            for tap in &taps {
                // Of this run, the columns read from inside the picture.
                let (a, b) = (clamp(tap.left, begin, end), clamp(tap.right, begin, end));
                if a < b {
                    smear_inside(&mut sum[(a - begin) as usize..(b - begin) as usize], (tap.r0, tap.r1), (tap.uy, tap.ty), tap.base, tap.f as f32, a - tap.left, width);
                }
                for x in if a < b { (begin..a).chain(b..end) } else { (begin..end).chain(0..0) } {
                    let sx = tap.start + tap.f * f64::from(x);
                    let fx = sx.floor();
                    let x0 = trunc_f64_i32(fx);
                    let tx = (sx - fx) as f32;
                    for side in 0..2 {
                        let at = x0.wrapping_add(side);
                        if at < 0 || at >= width {
                            continue;
                        }
                        let wx = if side == 1 { tx } else { 1.0 - tx };
                        let (a, b) = (&tap.r0[at as usize * 4..][..4], &tap.r1[at as usize * 4..][..4]);
                        for c in 0..4 {
                            sum[(x - begin) as usize][c] += wx * (a[c] * tap.uy + b[c] * tap.ty);
                        }
                    }
                }
            }
            for (value, sum) in out.iter_mut().zip(sum.as_flattened()) {
                *value = sum * (1.0 / COMB_TAPS as f32);
            }
        }
    });
}
fn centre_of(v: &[f32], area: Area, x_at: usize, x_default: f32, y_at: usize, y_default: f32) -> (f64, f64) {
    (
        area.x + area.w * clamp(f64::from(value(v, x_at, x_default)), -100.0, 200.0) / 100.0,
        area.y + area.h * clamp(f64::from(value(v, y_at, y_default)), -100.0, 200.0) / 100.0,
    )
}
unsafe extern "C" fn zoom_process(
    pixels: *mut c_void,
    width: i32,
    height: i32,
    stride: i32,
    v: *const f32,
    n: i32,
    context: *const Context,
) -> i32 {
    let Some((v, context)) = begin(v, n, context, width, height) else { return 1 };
    let amount = zoom_amount(v);
    if amount <= 0.0 {
        return 0;
    }
    let (cx, cy) = centre_of(v, box_of(&context, width, height), 1, 50.0, 2, 50.0);
    zoom_smear(Pixels::new(pixels, stride), width, height, &context, cx, cy, amount);
    0
}
unsafe extern "C" fn zoom_shader_passes(v: *const f32, n: i32, context: *const Context) -> i32 {
    let v = values(v, n);
    let amount = zoom_amount(v);
    let Some(context) = Context::read(context) else { return 1 };
    if amount <= 0.0 {
        return 1;
    }
    let (width, height) = (f64::from(context.raster_width), f64::from(context.raster_height));
    let (cx, cy) = centre_of(v, box_of(&context, context.raster_width, context.raster_height), 1, 50.0, 2, 50.0);
    comb_passes(farthest_corner(width, height, cx, cy) * amount)
}
const ZOOM_SHADER: &str = concat!(
    motion_glsl!(),
    "vec4 wavyEffect(vec4 v,vec2 p,vec2 s){",
    "float amount=clamp(values[0],0.,95.)/100.;if(amount<=0.)return v;vec4 box=moBox(s);",
    "float cx=box.x+box.z*clamp(values[1],-100.,200.)/100.,cy=box.y+box.w*clamp(values[2],-100.,200.)/100.;",
    "float total=-log(1.-amount);float step=total/(pow(4.,float(wavyPasses))-1.)*pow(4.,float(wavyPass));",
    "vec4 sum=vec4(0.);for(int i=0;i<4;++i){float f=exp(-float(i)*step);",
    "sum+=moMany(vec2(cx,cy)+(p-vec2(cx,cy))*f);}",
    "return moStraight(sum*.25);}\0"
);
static ZOOM_PARAMETERS: Shared<[Parameter; 3]> = Shared([
    number(c"amount", c"Amount", 0.0, 95.0, 20.0, 0.5, Some(c" %"), None),
    number(c"x", c"Centre X", -100.0, 200.0, 50.0, 0.1, Some(c" %"), None),
    number(c"y", c"Centre Y", -100.0, 200.0, 50.0, 0.1, Some(c" %"), None),
]);
static ZOOM_HELP: Shared<[*const c_char; 3]> = Shared([
    c"How far every pixel is smeared toward the centre.".as_ptr(),
    c"Where the centre is, across the layer.".as_ptr(),
    c"Where the centre is, down the layer.".as_ptr(),
]);

// ---- Light Rays ---------------------------------------------------------------------
const RAY_INTENSITY: usize = 0;
const RAY_LENGTH: usize = 1;
const RAY_CENTRE_X: usize = 2;
const RAY_CENTRE_Y: usize = 3;
const RAY_THRESHOLD: usize = 4;
const RAY_COLOUR: usize = 5;
const RAY_ONLY: usize = RAY_COLOUR + 4;
fn rays_length(v: &[f32]) -> f64 {
    clamp(f64::from(value(v, RAY_LENGTH, 40.0)), 0.0, 95.0) / 100.0
}
fn rays_inert_of(v: &[f32]) -> bool {
    clamp(divided(v, RAY_INTENSITY, 100.0, 100.0), 0.0, 4.0) <= 0.0 && value(v, RAY_ONLY, 0.0) <= 0.5
}
unsafe extern "C" fn rays_inert(v: *const f32, n: i32) -> i32 {
    i32::from(rays_inert_of(values(v, n)))
}
unsafe extern "C" fn rays_reach_with_data(v: *const f32, n: i32, _scale: f64, context: *const Context) -> f64 {
    let Some(context) = Context::read(context) else { return 0.0 };
    if !(context.box_width > 0.0 && context.box_height > 0.0) {
        return 0.0;
    }
    let a = max(rays_length(values(v, n)), 0.35);
    (hypot_c(context.box_width, context.box_height) / 2.0 * a / (1.0 - a) / 32.0).ceil() * 32.0
}
/// A pixel gathers the light on its way to the centre, Length of that way: the
/// furthest one of the picture, the rays' room round the box counted, the most.
unsafe extern "C" fn rays_reads(v: *const f32, n: i32, scale: f64, context: *const Context) -> f64 {
    let room = rays_reach_with_data(v, n, scale, context);
    let Some(context) = Context::read(context).filter(|c| c.box_width > 0.0 && c.box_height > 0.0) else { return f64::INFINITY };
    let v = values(v, n);
    let area = box_of(&context, 0, 0);
    let (cx, cy) = centre_of(v, box_of(&context, 0, 0), RAY_CENTRE_X, 50.0, RAY_CENTRE_Y, 30.0);
    let (width, height) = (area.w + 2.0 * room, area.h + 2.0 * room);
    rays_length(v) * farthest_corner(width, height, cx - area.x + room, cy - area.y + room)
}
unsafe extern "C" fn rays_process(
    pixels: *mut c_void,
    width: i32,
    height: i32,
    stride: i32,
    v: *const f32,
    n: i32,
    context: *const Context,
) -> i32 {
    let Some((v, context)) = begin(v, n, context, width, height) else { return 1 };
    if rays_inert_of(v) {
        return 0;
    }
    let intensity = clamp(divided(v, RAY_INTENSITY, 100.0, 100.0), 0.0, 4.0);
    let length = rays_length(v);
    let threshold = clamp(divided(v, RAY_THRESHOLD, 50.0, 100.0), 0.0, 0.99);
    let tint = [
        clamp(value(v, RAY_COLOUR, 1.0), 0.0, 1.0),
        clamp(value(v, RAY_COLOUR + 1, 0.9), 0.0, 1.0),
        clamp(value(v, RAY_COLOUR + 2, 0.7), 0.0, 1.0),
    ];
    let rays_only = value(v, RAY_ONLY, 0.0) > 0.5;
    let (cx, cy) = centre_of(v, box_of(&context, width, height), RAY_CENTRE_X, 50.0, RAY_CENTRE_Y, 30.0);
    let line = width as usize * 4;
    let mut kept = Scratch::new(line * height as usize);
    let layer = Shared32(kept.as_mut_ptr());
    let rows = Pixels::new(pixels, stride);
    // The layer kept, and in its place the light: what is brighter than
    // Threshold, tinted.
    each_row(rows, width, height, &context, #[inline(always)] |y, p| {
        // SAFETY: row y of the kept layer, this worker's alone.
        unsafe { std::ptr::copy_nonoverlapping(p.as_ptr(), layer.at(y as usize * line), line) };
        for d in p.chunks_exact_mut(4) {
            let luma = 0.2126 * d[0] + 0.7152 * d[1] + 0.0722 * d[2];
            let k = max(0.0f32, luma - threshold * d[3]) / (1.0 - threshold);
            d[0] = k * tint[0];
            d[1] = k * tint[1];
            d[2] = k * tint[2];
            d[3] = k;
        }
    });
    if length > 0.0 {
        zoom_smear(rows, width, height, &context, cx, cy, length);
    }
    // Added over the layer: light, so it only brightens, and it shows where
    // the layer is clear as well (its own coverage grows to hold it).
    let layer = kept.as_slice();
    each_row(rows, width, height, &context, #[inline(always)] |y, d| {
        let own = &layer[y as usize * line..][..line];
        for (p, o) in d.chunks_exact_mut(4).zip(own.chunks_exact(4)) {
            let mut rgb = [0.0f32; 3];
            for c in 0..3 {
                rgb[c] = min(1.0f32, (if rays_only { 0.0 } else { o[c] }) + p[c] * intensity);
            }
            let alpha = min(1.0f32, max_list(&[if rays_only { 0.0 } else { o[3] }, rgb[0], rgb[1], rgb[2]]));
            p[0] = rgb[0];
            p[1] = rgb[1];
            p[2] = rgb[2];
            p[3] = alpha;
        }
    });
    0
}
static RAYS_PARAMETERS: Shared<[Parameter; 7]> = Shared([
    number(c"intensity", c"Intensity", 0.0, 400.0, 100.0, 1.0, Some(c" %"), None),
    number(c"length", c"Length", 0.0, 95.0, 40.0, 0.5, Some(c" %"), None),
    number(c"centerX", c"Center X", -100.0, 200.0, 50.0, 0.5, Some(c" %"), None),
    number(c"centerY", c"Center Y", -100.0, 200.0, 30.0, 0.5, Some(c" %"), None),
    number(c"threshold", c"Threshold", 0.0, 99.0, 50.0, 1.0, Some(c" %"), None),
    color(c"color", c"Colour", 1.0, 0.9, 0.7, 1.0),
    toggle(c"raysOnly", c"Rays Only", false, None),
]);
static RAYS_HELP: Shared<[*const c_char; 7]> = Shared([
    c"How bright the rays are".as_ptr(),
    c"How far the rays stream out from the light".as_ptr(),
    c"Where the light is, across the layer".as_ptr(),
    c"Where the light is, down the layer".as_ptr(),
    c"How bright a part must be to give off rays".as_ptr(),
    c"The colour of the light".as_ptr(),
    c"Show only the rays, not the layer they come from".as_ptr(),
]);
unsafe extern "C" fn rays_shader_passes(v: *const f32, n: i32, context: *const Context) -> i32 {
    let v = values(v, n);
    let Some(context) = Context::read(context) else { return 1 };
    if rays_inert_of(v) {
        return 1;
    }
    let length = rays_length(v);
    if length <= 0.0 {
        return 2;
    }
    let (width, height) = (f64::from(context.raster_width), f64::from(context.raster_height));
    let (cx, cy) =
        centre_of(v, box_of(&context, context.raster_width, context.raster_height), RAY_CENTRE_X, 50.0, RAY_CENTRE_Y, 30.0);
    comb_passes(farthest_corner(width, height, cx, cy) * length) + 2
}
const RAYS_SHADER: &str = concat!(
    motion_glsl!(),
    "vec4 rySample(vec2 q){q-=.5;vec2 f=floor(q);vec2 t=q-f;vec4 a,b,c,d;wavyFour(ivec2(f),a,b,c,d);",
    "return a*((1.-t.x)*(1.-t.y))+b*(t.x*(1.-t.y))+c*((1.-t.x)*t.y)+d*(t.x*t.y);}",
    "vec4 wavyEffect(vec4 v,vec2 p,vec2 s){",
    "float intensity=clamp(values[0]/100.,0.,4.);bool only=values[9]>.5;if(intensity<=0.&&!only)return moKept(v);",
    "if(wavyPass==0){float threshold=clamp(values[4]/100.,0.,.99);vec3 tint=clamp(vec3(values[5],values[6],values[7]),0.,1.);",
    "vec4 d=vec4(v.rgb*v.a,v.a);float k=max(0.,.2126*d.r+.7152*d.g+.0722*d.b-threshold*d.a)/(1.-threshold);",
    "return vec4(k*tint,k);}",
    "if(wavyPass<wavyPasses-1){float amount=clamp(values[1],0.,95.)/100.;vec4 box=moBox(s);",
    "vec2 c=vec2(box.x+box.z*clamp(values[2],-100.,200.)/100.,box.y+box.w*clamp(values[3],-100.,200.)/100.);",
    "float total=-log(1.-amount);float step=total/(pow(4.,float(wavyPasses-2))-1.)*pow(4.,float(wavyPass-1));",
    "vec4 sum=vec4(0.);for(int i=0;i<4;++i)sum+=rySample(c+(p-c)*exp(-float(i)*step));return sum*.25;}",
    "vec4 light=v,o=wavyOriginal(ivec2(p));o=only?vec4(0.):vec4(o.rgb*o.a,o.a);",
    "vec3 rgb=min(vec3(1.),o.rgb+light.rgb*intensity);float alpha=min(1.,max(max(o.a,rgb.r),max(rgb.g,rgb.b)));",
    "return moStraight(vec4(rgb,alpha));}\0"
);

// ---- Speed Lines -------------------------------------------------------------------
struct SpeedValues {
    mode: i32,
    count: i32,
    thickness: f64,
    length: f64,
    variation: f64,
    opacity: f64,
    speed: f64,
    travel: f64,
    angle: f64,
    cx: f64,
    cy: f64,
    colour: [f32; 4],
    lines_only: bool,
    seed: u32,
}
fn speed_values(v: &[f32]) -> SpeedValues {
    let mut colour = [0.0f32; 4];
    for (c, k) in colour.iter_mut().enumerate() {
        *k = clamp(value(v, 5 + c, 1.0), 0.0, 1.0);
    }
    SpeedValues {
        mode: clamp(lround(value(v, 0, 0.0)), 0, 1),
        count: clamp(lround(value(v, 1, 60.0)), 0, 2000),
        thickness: clamp(f64::from(value(v, 2, 4.0)), 0.1, 400.0),
        length: clamp(f64::from(value(v, 3, 60.0)), 1.0, 100.0) / 100.0,
        variation: clamp(f64::from(value(v, 4, 60.0)), 0.0, 100.0) / 100.0,
        opacity: clamp(f64::from(value(v, 9, 100.0)), 0.0, 100.0) / 100.0,
        speed: clamp(f64::from(value(v, 10, 12.0)), 0.0, 60.0),
        travel: clamp(f64::from(value(v, 11, 0.0)), -20000.0, 20000.0),
        angle: f64::from(value(v, 12, 0.0)),
        cx: clamp(f64::from(value(v, 13, 50.0)), -100.0, 200.0) / 100.0,
        cy: clamp(f64::from(value(v, 14, 50.0)), -100.0, 200.0) / 100.0,
        colour,
        lines_only: value(v, 15, 0.0) >= 0.5,
        seed: trunc_i32(value(v, 16, 1.0)) as u32,
    }
}
fn speed_inert_of(v: &[f32]) -> bool {
    let s = speed_values(v);
    !s.lines_only && (s.count < 1 || s.opacity <= 0.0 || s.colour[3] <= 0.0)
}
unsafe extern "C" fn speed_inert(v: *const f32, n: i32) -> i32 {
    i32::from(speed_inert_of(values(v, n)))
}
unsafe extern "C" fn speed_varies(v: *const f32, n: i32) -> i32 {
    let s = speed_values(values(v, n));
    i32::from(s.count > 0 && (s.speed > 0.0 || (s.mode == 0 && s.travel.abs() > 0.0)))
}
unsafe extern "C" fn speed_control_state(v: *const f32, n: i32, parameter: i32) -> u32 {
    let mode = speed_values(values(v, n)).mode;
    if mode == 1 && (parameter == 8 || parameter == 9) {
        return WFX_CONTROL_HIDDEN; // travel, angle
    }
    if mode == 0 && (parameter == 10 || parameter == 11) {
        return WFX_CONTROL_HIDDEN; // centre
    }
    0
}
#[derive(Clone, Copy)]
struct Line {
    across: f64,
    from: f64,
    to: f64,
    half: f64,
    cosine: f64,
    sine: f64,
}
/// The streaks in the order of `across`, as std::sort put them by `<`: those
/// that are equal by it may come in any order, which nothing after can tell.
/// What is no number goes last, all as one (std::sort was asked to order a
/// streak against one that is no number only where every streak was, and
/// those are all alike to it).
fn sort_lines(lines: &mut [Line]) {
    let key = |v: f64| if v.is_nan() { f64::NAN } else if v == 0.0 { 0.0 } else { v };
    lines.sort_unstable_by(|p, q| key(p.across).total_cmp(&key(q.across)));
}
unsafe extern "C" fn speed_process(
    pixels: *mut c_void,
    width: i32,
    height: i32,
    stride: i32,
    v: *const f32,
    n: i32,
    context: *const Context,
) -> i32 {
    let Some((v, context)) = begin(v, n, context, width, height) else { return 1 };
    let s = speed_values(v);
    if speed_inert_of(v) {
        return 0;
    }
    let scale = scale_of(&context);
    let area = box_of(&context, width, height);
    let step = if s.speed > 0.0 { trunc_f64_i64((context.seconds * s.speed + 1e-6).floor()) as u32 } else { 0 };
    let random = |line: i32, what: u32| f64::from(unit(hash(s.seed, step, line as u32, what)));
    let alpha = s.opacity as f32 * s.colour[3];
    // The colour laid over with this much cover, premultiplied as the pixels are.
    let lay = |d: &mut [f32], cover: f32| {
        let a = cover * alpha;
        if a <= 0.0 {
            return;
        }
        for c in 0..3 {
            d[c] = s.colour[c] * a + d[c] * (1.0 - a);
        }
        d[3] = a + d[3] * (1.0 - a);
    };
    let blank = Line { across: 0.0, from: 0.0, to: 0.0, half: 0.0, cosine: 1.0, sine: 0.0 };
    let mut lines = vec![blank; max(0, s.count) as usize];
    let rows = Pixels::new(pixels, stride);
    if s.mode == 0 {
        // Side by side along `angle`, spread across the whole box.
        let a = s.angle * PI / 180.0;
        let (ux, uy) = (a.cos(), a.sin());
        let along_half = ((area.w * ux).abs() + (area.h * uy).abs()) / 2.0;
        let across_half = ((area.w * uy).abs() + (area.h * ux).abs()) / 2.0;
        let mut widest = 0.0f64;
        for (i, l) in lines.iter_mut().enumerate() {
            let i = i as i32;
            l.across = (random(i, 0) * 2.0 - 1.0) * (across_half + s.thickness * scale);
            let length = s.length * 2.0 * along_half * (1.0 - s.variation * random(i, 1) * 0.8);
            // Travel slides every streak along, wrapping round past the far side.
            let span = 2.0 * along_half + length;
            let mut middle = (random(i, 2) * 2.0 - 1.0) * along_half + s.travel * scale * context.seconds;
            middle = (middle + along_half + length / 2.0) % span;
            if middle < 0.0 {
                middle += span;
            }
            middle -= along_half + length / 2.0;
            l.from = middle - length / 2.0;
            l.to = middle + length / 2.0;
            l.half = s.thickness * scale / 2.0 * (1.0 - s.variation * random(i, 3) * 0.7);
            widest = max(widest, l.half);
        }
        sort_lines(&mut lines);
        let (cx, cy) = (area.x + area.w / 2.0, area.y + area.h / 2.0);
        let lines = &lines;
        each_row(rows, width, height, &context, #[inline(always)] |y, p| {
            // The streaks that can reach this row at all: across runs straight
            // along it, so between its two ends.
            let py = f64::from(y) + 0.5 - cy;
            let across_a = -(0.5 - cx) * uy + py * ux;
            let across_b = -(f64::from(width) - 0.5 - cx) * uy + py * ux;
            let low = min(across_a, across_b) - widest - 1.0;
            let high = max(across_a, across_b) + widest + 1.0;
            let row_first = lines.partition_point(|l| l.across < low);
            let row_last = lines.partition_point(|l| !(high < l.across));
            if row_first == row_last && !s.lines_only {
                return;
            }
            let near = lines.get(row_first..row_last).unwrap_or(&[]);
            for (x, d) in (0..width).zip(p.chunks_exact_mut(4)) {
                if s.lines_only {
                    d.fill(0.0);
                }
                if row_first == row_last {
                    continue;
                }
                let px = f64::from(x) + 0.5 - cx;
                let (along, across) = (px * ux + py * uy, -px * uy + py * ux);
                // Only the streaks near enough across can cover it.
                let mut cover = 0.0f32;
                for l in near {
                    if (l.across - across).abs() > widest + 1.0 {
                        continue;
                    }
                    if along <= l.from || along >= l.to {
                        continue;
                    }
                    // Thickest in the middle, drawn to a point at both ends.
                    let t = (along - l.from) / (l.to - l.from);
                    let half = l.half * (PI * t).sin().sqrt();
                    cover = max(cover, clamp(half - (across - l.across).abs() + 0.5, 0.0, 1.0) as f32);
                }
                lay(d, cover);
            }
        });
        return 0;
    }
    // Radial: every streak points at the centre, thick at the edge and drawn to
    // a point on its way in; Length is how far in from the edge it reaches.
    let (cx, cy) = (area.x + area.w * s.cx, area.y + area.h * s.cy);
    let mut outer = 0.0f64;
    for x in [area.x, area.x + area.w] {
        for y in [area.y, area.y + area.h] {
            outer = max(outer, hypot_c(x - cx, y - cy));
        }
    }
    let (mut innermost, mut widest_angle) = (outer, 0.0f64);
    for (i, l) in lines.iter_mut().enumerate() {
        let i = i as i32;
        l.across = random(i, 0) * 2.0 * PI - PI; // which way from the centre
        l.from = outer * (1.0 - s.length * (1.0 - s.variation * random(i, 1) * 0.8)); // where its point is
        l.to = outer;
        l.half = s.thickness * scale / 2.0 * (1.0 - s.variation * random(i, 3) * 0.7);
        l.cosine = l.across.cos();
        l.sine = l.across.sin();
        innermost = min(innermost, l.from);
        widest_angle = max(widest_angle, (l.half + 1.0) / max(1.0, l.from));
    }
    sort_lines(&mut lines);
    let lines = &lines;
    each_row(rows, width, height, &context, #[inline(always)] |y, p| {
        for (x, d) in (0..width).zip(p.chunks_exact_mut(4)) {
            if s.lines_only {
                d.fill(0.0);
            }
            let (dx, dy) = (f64::from(x) + 0.5 - cx, f64::from(y) + 0.5 - cy);
            let r = hypot_c(dx, dy);
            if r <= innermost || lines.is_empty() {
                continue;
            }
            let at = dy.atan2(dx);
            // The streaks within reach of this angle, round the circle both ways.
            let window = min(PI, widest_angle * max(1.0, outer / r));
            let mut cover = 0.0f32;
            let mut look = |from: f64, to: f64| {
                let first = lines.partition_point(|l| l.across < from);
                for l in &lines[first..] {
                    if !(l.across <= to) {
                        break;
                    }
                    if r <= l.from {
                        continue;
                    }
                    // How far off the streak's line, across it.
                    if dx * l.cosine + dy * l.sine <= 0.0 {
                        continue;
                    }
                    let off = (dx * l.sine - dy * l.cosine).abs();
                    if off > l.half + 1.0 {
                        continue;
                    }
                    let half = l.half * pow_c((r - l.from) / max(1e-6, l.to - l.from), 0.8);
                    cover = max(cover, clamp(half - off + 0.5, 0.0, 1.0) as f32);
                }
            };
            look(at - window, at + window);
            if at - window < -PI {
                look(at - window + 2.0 * PI, PI);
            }
            if at + window > PI {
                look(-PI, at + window - 2.0 * PI);
            }
            lay(d, cover);
        }
    });
    0
}
static SPEED_PARAMETERS: Shared<[Parameter; 14]> = Shared([
    choice(c"mode", c"Mode", c"Horizontal\nRadial", 2, 0),
    number(c"count", c"Lines", 0.0, 2000.0, 60.0, 1.0, None, None),
    number(c"thickness", c"Thickness", 0.1, 400.0, 4.0, 0.1, Some(c" px"), None),
    number(c"length", c"Length", 1.0, 100.0, 60.0, 1.0, Some(c" %"), None),
    number(c"variation", c"Variation", 0.0, 100.0, 60.0, 1.0, Some(c" %"), None),
    color(c"colour", c"Color", 1.0, 1.0, 1.0, 1.0),
    number(c"opacity", c"Opacity", 0.0, 100.0, 100.0, 1.0, Some(c" %"), None),
    number(c"speed", c"Speed", 0.0, 60.0, 12.0, 0.5, Some(c" /s"), None),
    number(c"travel", c"Travel", -20000.0, 20000.0, 0.0, 10.0, Some(c" px/s"), None),
    number(c"angle", c"Direction", -360.0, 360.0, 0.0, 1.0, Some(c"\u{b0}"), None),
    number(c"x", c"Centre X", -100.0, 200.0, 50.0, 0.1, Some(c" %"), None),
    number(c"y", c"Centre Y", -100.0, 200.0, 50.0, 0.1, Some(c" %"), None),
    toggle(c"linesOnly", c"Lines Only", false, None),
    number(c"seed", c"Seed", 0.0, 9999.0, 1.0, 1.0, None, None),
]);
static SPEED_HELP: Shared<[*const c_char; 14]> = Shared([
    c"Horizontal: streaks side by side across the layer. Radial: streaks pointing in at a centre.".as_ptr(),
    c"How many streaks.".as_ptr(),
    c"How thick a streak is at its thickest, in pixels.".as_ptr(),
    c"Horizontal: how long a streak is, against the layer. Radial: how far in from the edge it reaches.".as_ptr(),
    c"How much the streaks differ from each other in length and thickness.".as_ptr(),
    c"The streaks' colour.".as_ptr(),
    c"How solid the streaks are.".as_ptr(),
    c"How many times a second the streaks are dealt again. Zero keeps one set still.".as_ptr(),
    c"Horizontal: how fast every streak slides along, in pixels a second.".as_ptr(),
    c"Horizontal: which way the streaks run. 0 is side to side, 90 up and down.".as_ptr(),
    c"Radial: where the streaks point, across the layer.".as_ptr(),
    c"Radial: where the streaks point, down the layer.".as_ptr(),
    c"Only the streaks, without the layer under them: for a layer of its own over others.".as_ptr(),
    c"Another number, another set of streaks.".as_ptr(),
]);
unsafe extern "C" fn speed_shader_passes(v: *const f32, n: i32, _context: *const Context) -> i32 {
    if speed_values(values(v, n)).count > 500 {
        0
    } else {
        1
    }
}
const SPEED_SHADER: &str = concat!(
    motion_glsl!(),
    "vec4 wavyEffect(vec4 v,vec2 p,vec2 s){",
    "const float pi=3.14159265358979;",
    "int mode=clamp(moWhole(values[0]),0,1),count=clamp(moWhole(values[1]),0,2000);",
    "float thickness=clamp(values[2],.1,400.),len=clamp(values[3],1.,100.)/100.,variation=clamp(values[4],0.,100.)/100.;",
    "vec4 colour=clamp(vec4(values[5],values[6],values[7],values[8]),0.,1.);float opacity=clamp(values[9],0.,100.)/100.;",
    "float speed=clamp(values[10],0.,60.),travel=clamp(values[11],-20000.,20000.);",
    "bool only=values[15]>=.5;uint seed=uint(int(values[16]));",
    "if(!only&&(count<1||opacity<=0.||colour.a<=0.))return moKept(v);",
    "float scale=wavyScale>0.?wavyScale:1.;vec4 box=moBox(s);uint step=0u;",
    "if(speed>0.){float x=wavySeconds*speed;step=uint(int(floor(x+max(1e-6,abs(x)*4e-7))));}",
    "vec4 d=only?vec4(0.):vec4(v.rgb*v.a,v.a);float cover=0.;",
    "if(mode==0){float a=mod(values[12],360.)*pi/180.;float ux=cos(a),uy=sin(a);",
    "float alongHalf=(abs(box.z*ux)+abs(box.w*uy))/2.,acrossHalf=(abs(box.z*uy)+abs(box.w*ux))/2.;",
    "vec2 q=p-(box.xy+box.zw/2.);float along=q.x*ux+q.y*uy,across=-q.x*uy+q.y*ux;",
    "for(int i=0;i<count;++i){",
    "float lineAcross=(moUnit(moHash(seed,step,uint(i),0u))*2.-1.)*(acrossHalf+thickness*scale);",
    "float hw=thickness*scale/2.*(1.-variation*moUnit(moHash(seed,step,uint(i),3u))*.7);",
    "float off=abs(lineAcross-across);if(off>hw+1.)continue;",
    "float lineLength=len*2.*alongHalf*(1.-variation*moUnit(moHash(seed,step,uint(i),1u))*.8);",
    "float span=2.*alongHalf+lineLength;",
    "float middle=(moUnit(moHash(seed,step,uint(i),2u))*2.-1.)*alongHalf+travel*scale*wavySeconds+alongHalf+lineLength/2.;",
    "middle-=span*trunc(middle/span);if(middle<0.)middle+=span;middle-=alongHalf+lineLength/2.;",
    "float from=middle-lineLength/2.,to=middle+lineLength/2.;if(along<=from||along>=to)continue;",
    "float w=hw*sqrt(sin(pi*((along-from)/(to-from))));cover=max(cover,clamp(w-off+.5,0.,1.));}",
    "}else{",
    "vec2 c=vec2(box.x+box.z*clamp(values[13],-100.,200.)/100.,box.y+box.w*clamp(values[14],-100.,200.)/100.);",
    "float outer=max(max(length(box.xy-c),length(vec2(box.x+box.z,box.y)-c)),",
    "max(length(vec2(box.x,box.y+box.w)-c),length(box.xy+box.zw-c)));",
    "float innermost=outer,widestAngle=0.;",
    "for(int i=0;i<count;++i){float from=outer*(1.-len*(1.-variation*moUnit(moHash(seed,step,uint(i),1u))*.8));",
    "float hw=thickness*scale/2.*(1.-variation*moUnit(moHash(seed,step,uint(i),3u))*.7);",
    "innermost=min(innermost,from);widestAngle=max(widestAngle,(hw+1.)/max(1.,from));}",
    "float dx=p.x-c.x,dy=p.y-c.y,r=sqrt(dx*dx+dy*dy);",
    "if(r>innermost&&count>0){float at=atan(dy,dx);float window=min(pi,widestAngle*max(1.,outer/r));",
    "for(int i=0;i<count;++i){float dir=moUnit(moHash(seed,step,uint(i),0u))*2.*pi-pi;",
    "if(!((dir>=at-window&&dir<=at+window)||(at-window<-pi&&dir>=at-window+2.*pi)||(at+window>pi&&dir<=at+window-2.*pi)))continue;",
    "float from=outer*(1.-len*(1.-variation*moUnit(moHash(seed,step,uint(i),1u))*.8));if(r<=from)continue;",
    "float cs=cos(dir),sn=sin(dir);if(dx*cs+dy*sn<=0.)continue;float off=abs(dx*sn-dy*cs);",
    "float hw=thickness*scale/2.*(1.-variation*moUnit(moHash(seed,step,uint(i),3u))*.7);if(off>hw+1.)continue;",
    "float w=hw*pow((r-from)/max(1e-6,outer-from),.8);cover=max(cover,clamp(w-off+.5,0.,1.));}}}",
    "float a=cover*(opacity*colour.a);if(a>0.)d=vec4(colour.rgb*a+d.rgb*(1.-a),a+d.a*(1.-a));",
    "return moStraight(d);}\0"
);

// ---- Posterize Time ------------------------------------------------------------------
// The host steps the layer's own clock; the pixels are left as they are.
unsafe extern "C" fn posterize_time_inert(_v: *const f32, _n: i32) -> i32 {
    1
}
unsafe extern "C" fn posterize_time_process(
    _pixels: *mut c_void,
    _width: i32,
    _height: i32,
    _stride: i32,
    _v: *const f32,
    _n: i32,
    _context: *const Context,
) -> i32 {
    0
}
static POSTERIZE_TIME_PARAMETERS: Shared<[Parameter; 1]> =
    Shared([number(c"rate", c"Frame Rate", 1.0, 120.0, 12.0, 1.0, Some(c" fps"), None)]);
static POSTERIZE_TIME_HELP: Shared<[*const c_char; 1]> = Shared([concat!(
    "How many times a second the layer moves on. 12 is the stepped look of animation drawn on twos; ",
    "at the composition's own rate or more, nothing changes.\0"
)
.as_ptr() as *const c_char]);

// ---- Sharpen ---------------------------------------------------------------------
fn sharpen_inert_of(v: &[f32]) -> bool {
    clamp(divided(v, 0, 100.0, 100.0), 0.0, 5.0) <= 0.0
}
unsafe extern "C" fn sharpen_inert(v: *const f32, n: i32) -> i32 {
    i32::from(sharpen_inert_of(values(v, n)))
}
/// As far as the blur goes that the picture is pushed away from.
unsafe extern "C" fn sharpen_reads(v: *const f32, n: i32, _scale: f64, _: *const Context) -> f64 {
    3.0 * clamp(f64::from(value(values(v, n), 1, 1.5)), 0.3, 30.0)
}
unsafe extern "C" fn sharpen_process(
    pixels: *mut c_void,
    width: i32,
    height: i32,
    stride: i32,
    v: *const f32,
    n: i32,
    context: *const Context,
) -> i32 {
    let Some((v, context)) = begin(v, n, context, width, height) else { return 1 };
    let amount = clamp(divided(v, 0, 100.0, 100.0), 0.0, 5.0);
    if amount <= 0.0 {
        return 0;
    }
    let sigma = clamp(f64::from(value(v, 1, 1.5)), 0.3, 30.0) * scale_of(&context);
    let threshold = clamp(divided(v, 2, 0.0, 255.0), 0.0, 1.0);
    let half = max(1, trunc_f64_i32((sigma * 3.0).ceil()));
    let mut kernel = vec![0.0f32; half as usize * 2 + 1];
    let mut sum = 0.0f64;
    for i in -half..=half {
        let k = (-f64::from(i) * f64::from(i) / (2.0 * sigma * sigma)).exp() as f32;
        kernel[(i + half) as usize] = k;
        sum += f64::from(k);
    }
    for k in kernel.iter_mut() {
        *k = (f64::from(*k) / sum) as f32;
    }
    let (w, h) = (width as usize, height as usize);
    let line = w * 4;
    let mut kept_original = Scratch::new(line * h);
    let mut kept_across = Scratch::new(line * h);
    let (original, across) = (Shared32(kept_original.as_mut_ptr()), Shared32(kept_across.as_mut_ptr()));
    let rows = Pixels::new(pixels, stride);
    let kernel = &kernel;
    // The picture as it was, and blurred across: the four channels of a pixel
    // in one register, each summed in the C++'s order (the fourth, coverage,
    // goes along unused).
    each_row(rows, width, height, &context, #[inline(always)] |y, p| {
        // SAFETY: row y of the two pictures kept, this worker's alone.
        let (o, a) = unsafe {
            (
                std::slice::from_raw_parts_mut(original.at(y as usize * line), line),
                std::slice::from_raw_parts_mut(across.at(y as usize * line), line),
            )
        };
        o.copy_from_slice(p);
        for x in 0..width {
            // SAFETY: every tap's place is held inside the row; SSE is part of x86-64.
            unsafe {
                let mut acc = _mm_setzero_ps();
                for i in -half..=half {
                    let t = o.as_ptr().add(clamp(x + i, 0, width - 1) as usize * 4);
                    acc = _mm_add_ps(acc, _mm_mul_ps(_mm_loadu_ps(t), _mm_set1_ps(*kernel.get_unchecked((i + half) as usize))));
                }
                _mm_storeu_ps(a.as_mut_ptr().add(x as usize * 4), acc);
            }
        }
    });
    // Blurred down as well -- a row of sums at a time, every tap's row read
    // in order -- and each pixel pushed away from it.
    let (original, across) = (kept_original.as_slice(), kept_across.as_slice());
    for_rows(&context, height, #[inline(always)] |begin, end| {
        let mut blurred = vec![0.0f32; line];
        for y in begin..end {
            blurred.fill(0.0);
            for i in -half..=half {
                let t = &across[clamp(y + i, 0, height - 1) as usize * line..][..line];
                // SAFETY: SSE is part of x86-64; both rows hold `line` floats.
                unsafe {
                    let k = _mm_set1_ps(kernel[(i + half) as usize]);
                    for x in (0..line).step_by(4) {
                        let b = blurred.as_mut_ptr().add(x);
                        _mm_storeu_ps(b, _mm_add_ps(_mm_loadu_ps(b), _mm_mul_ps(_mm_loadu_ps(t.as_ptr().add(x)), k)));
                    }
                }
            }
            let o = &original[y as usize * line..][..line];
            // SAFETY: row y of the host's picture, this worker's alone.
            let d = unsafe { rows.floats(y, line) };
            for ((d, own), blur) in d.chunks_exact_mut(4).zip(o.chunks_exact(4)).zip(blurred.chunks_exact(4)) {
                let alpha = own[3];
                if alpha <= 0.0 {
                    continue;
                }
                for c in 0..3 {
                    let difference = own[c] - blur[c];
                    if difference.abs() < threshold * alpha {
                        continue;
                    }
                    d[c] = clamp(own[c] + difference * amount, 0.0, alpha);
                }
            }
        }
    });
    0
}
static SHARPEN_PARAMETERS: Shared<[Parameter; 3]> = Shared([
    number(c"amount", c"Amount", 0.0, 500.0, 100.0, 1.0, Some(c" %"), None),
    number(c"radius", c"Radius", 0.3, 30.0, 1.5, 0.1, Some(c" px"), None),
    number(c"threshold", c"Threshold", 0.0, 255.0, 0.0, 1.0, None, None),
]);
static SHARPEN_HELP: Shared<[*const c_char; 3]> = Shared([
    c"How much crisper the edges are made".as_ptr(),
    c"How wide an edge is taken to be, in layer pixels".as_ptr(),
    c"How different neighbours must be before they are sharpened (out of 255): keeps skin and sky smooth".as_ptr(),
]);
unsafe extern "C" fn sharpen_shader_passes(v: *const f32, n: i32, _context: *const Context) -> i32 {
    if sharpen_inert_of(values(v, n)) {
        1
    } else {
        2
    }
}
const SHARPEN_SHADER: &str = concat!(
    motion_glsl!(),
    "vec4 wavyEffect(vec4 v,vec2 p,vec2 s){",
    "float amount=clamp(values[0]/100.,0.,5.);ivec2 at=ivec2(p);vec4 own=wavyOriginal(at);",
    "if(amount<=0.)return moKept(own);",
    "float sigma=clamp(values[1],.3,30.)*(wavyScale>0.?wavyScale:1.);float threshold=clamp(values[2]/255.,0.,1.);",
    "int reach=max(1,int(ceil(sigma*3.)));float spread=2.*sigma*sigma,total=0.;",
    "for(int i=-reach;i<=reach;++i)total+=exp(-float(i*i)/spread);vec3 acc=vec3(0.);",
    "if(wavyPass==0){for(int i=-reach;i<=reach;++i){vec4 t=wavyPixel(ivec2(clamp(at.x+i,0,int(s.x)-1),at.y));",
    "acc+=t.rgb*t.a*(exp(-float(i*i)/spread)/total);}return vec4(acc,1.);}",
    "if(own.a<=0.)return vec4(0.);",
    "for(int i=-reach;i<=reach;++i)acc+=wavyPixel(ivec2(at.x,clamp(at.y+i,0,int(s.y)-1))).rgb*(exp(-float(i*i)/spread)/total);",
    "vec3 self=own.rgb*own.a,d=self;",
    "for(int c=0;c<3;++c){float diff=self[c]-acc[c];if(abs(diff)>=threshold*own.a)d[c]=clamp(self[c]+diff*amount,0.,own.a);}",
    "return vec4(d/own.a,own.a);}\0"
);

// ---- the pack ------------------------------------------------------------------------
// ---- Time Trails ---------------------------------------------------------------------
// Copies of the layer as it stood a moment ago, laid under it and fading the
// older they are: a dancer's afterimage, a title's light trail. The copies are
// of the layer where it was, moves and all. The host draws them (each copy is
// the layer drawn alone at an earlier time), so there is nothing to do here.
unsafe extern "C" fn time_trails_inert(_v: *const f32, _n: i32) -> i32 {
    1
}
unsafe extern "C" fn time_trails_process(_p: *mut c_void, _w: i32, _h: i32, _s: i32, _v: *const f32, _n: i32, _c: *const Context) -> i32 {
    0
}

// ---- Time Displace ---------------------------------------------------------------------
// Each part of the layer shown at a moment of its own: a ramp over the layer
// -- or another layer's brightness -- says how many frames back (or on) each
// pixel looks, so whatever moves smears into slit-scan streaks and bends: a
// head that turns drags across the frame, a dancer leaves a ribbon, a title
// sliding in arrives one edge at a time. Time Spread is how many frames lie
// between the map's black and its white, Now Lies At which of them is the
// present moment. The layer is read as it reaches this effect at each moment
// (Context::layer_picture_at), whole frames apart: blended between the two
// nearest for a smooth sweep, or the nearest alone. Premultiplied, so two
// moments blend without fringes.
const TD_MAP: usize = 0;
const TD_LAYER: usize = 1;
const TD_PLACED: usize = 2;
const TD_SPREAD: usize = 3;
const TD_NOW: usize = 4;
const TD_BLEND: usize = 5;
fn time_displace_is_inert(v: &[f32]) -> bool {
    value(v, TD_SPREAD, 15.0) == 0.0
}
unsafe extern "C" fn time_displace_inert(v: *const f32, n: i32) -> i32 {
    i32::from(time_displace_is_inert(values(v, n)))
}
unsafe extern "C" fn time_displace_varies(v: *const f32, n: i32) -> i32 {
    i32::from(!time_displace_is_inert(values(v, n)))
}
unsafe extern "C" fn time_displace_controls(v: *const f32, n: i32, parameter: i32) -> u32 {
    let by_layer = lround(value(values(v, n), TD_MAP, 0.0)) == 5;
    if parameter == TD_LAYER as i32 || parameter == TD_PLACED as i32 {
        return if by_layer { 0 } else { WFX_CONTROL_HIDDEN };
    }
    0
}
/// The map layer's picture into `out`; cleared where there is none.
unsafe fn time_map_picture(raw: *const Context, context: &Context, chosen: f32, placed: i32, out: &mut [f32], width: i32) {
    let index = lround(chosen);
    if index >= 0 {
        if let Some(layer_picture) = context.layer_picture {
            if layer_picture(raw, index, placed, out.as_mut_ptr().cast(), (width as usize * 16) as i32) != 0 {
                return;
            }
        }
    }
    out.fill(0.0);
}
/// This layer `frames` from the moment drawn into `out`: false where the host
/// cannot give it.
unsafe fn moment_picture(raw: *const Context, context: &Context, frames: f64, out: &mut [f32], width: i32) -> bool {
    match context.layer_picture_at {
        Some(at) => at(raw, frames, out.as_mut_ptr().cast(), (width as usize * 16) as i32) != 0,
        None => false,
    }
}
/// A picture-sized kept buffer as a slice of `count` floats.
fn floats_of(scratch: &mut Scratch, count: usize) -> &mut [f32] {
    // SAFETY: made to hold at least `count` floats.
    unsafe { std::slice::from_raw_parts_mut(scratch.as_mut_ptr(), count) }
}
/// The picture handed over, rows side by side, into `out`.
fn copy_in(rows: Pixels, width: i32, height: i32, out: &mut [f32]) {
    let across = width as usize * 4;
    for y in 0..height {
        // SAFETY: row y of the picture the host handed over.
        let p = unsafe { rows.floats(y, across) };
        out[y as usize * across..(y as usize + 1) * across].copy_from_slice(p);
    }
}
unsafe extern "C" fn time_displace_process(
    pixels: *mut c_void,
    width: i32,
    height: i32,
    stride: i32,
    v: *const f32,
    n: i32,
    raw: *const Context,
) -> i32 {
    let Some(context) = Context::read(raw) else { return 1 };
    if context.depth != 32 {
        return 1;
    }
    let v = values(v, n);
    if time_displace_is_inert(v) || width < 1 || height < 1 {
        return 0;
    }
    let w = width as usize;
    let count = w * height as usize;
    let map = clamp(lround(value(v, TD_MAP, 0.0)), 0, 5);
    let spread = clamp(f64::from(value(v, TD_SPREAD, 15.0)), -600.0, 600.0);
    let now = f64::from(clamp(lround(value(v, TD_NOW, 0.0)), 0, 2)) * 0.5;
    let blend = value(v, TD_BLEND, 1.0) >= 0.5;
    // The map, 0..1 a pixel: a ramp over the layer's box, or the map layer's
    // brightness (premultiplied, so where it has no picture it reads black).
    let mut level = Scratch::new(count);
    let level_at = Shared32(level.as_mut_ptr());
    if map == 5 {
        let mut picture = Scratch::new(count * 4);
        let picture = floats_of(&mut picture, count * 4);
        let placed = clamp(lround(value(v, TD_PLACED, 1.0)), 0, 1);
        time_map_picture(raw, &context, value(v, TD_LAYER, -1.0), placed, picture, width);
        let g = floats_of(&mut level, count);
        for (g, q) in g.iter_mut().zip(picture.chunks_exact(4)) {
            *g = clamp(q[0] * 0.2126 + q[1] * 0.7152 + q[2] * 0.0722, 0.0, 1.0);
        }
    } else {
        let (mut bx, mut by, mut bw, mut bh) = (0.0, 0.0, f64::from(width), f64::from(height));
        if context.box_width > 0.0 && context.box_height > 0.0 {
            bx = context.box_x;
            by = context.box_y;
            bw = context.box_width;
            bh = context.box_height;
        }
        for_rows(&context, height, #[inline(always)] |begin, end| {
            for y in begin..end {
                let down = (f64::from(y) + 0.5 - by) / bh;
                // SAFETY: row y of the map, this worker's alone.
                let line = unsafe { std::slice::from_raw_parts_mut(level_at.at(y as usize * w), w) };
                for x in 0..width {
                    let across = (f64::from(x) + 0.5 - bx) / bw;
                    let mut m = across;
                    if map == 1 {
                        m = 1.0 - across;
                    } else if map == 2 {
                        m = down;
                    } else if map == 3 {
                        m = 1.0 - down;
                    } else if map == 4 {
                        m = hypot_c(across * 2.0 - 1.0, down * 2.0 - 1.0) / 2.0f64.sqrt();
                    }
                    line[x as usize] = clamp(m, 0.0, 1.0) as f32;
                }
            }
        });
    }
    let g: &[f32] = floats_of(&mut level, count);
    // Each pixel's moment, whole frames from now: `base`, and blended, how much
    // of the frame after it. White lies Time Spread frames back from black.
    let at_black = now * spread;
    let at_white = -(1.0 - now) * spread;
    let first = trunc_f64_i32(min(at_black, at_white).floor());
    let last = trunc_f64_i32(max(at_black, at_white).ceil());
    let mut base = vec![0i32; count];
    let mut parts = Scratch::new(count);
    let part_at = Shared32(parts.as_mut_ptr());
    {
        let base_at = Slots::new(&mut base);
        for_rows(&context, height, #[inline(always)] |begin, end| {
            for i in begin as usize * w..end as usize * w {
                let moment = -(f64::from(g[i]) - now) * spread;
                let step = if blend { moment.floor() } else { (moment + 0.5).floor() };
                // SAFETY: pixel i is in this worker's rows alone.
                unsafe {
                    *base_at.at(i) = trunc_f64_i32(clamp(step, f64::from(first), f64::from(last)));
                    *part_at.at(i) = if blend { clamp(moment - step, 0.0, 1.0) as f32 } else { 0.0 };
                }
            }
        });
    }
    let part: &[f32] = floats_of(&mut parts, count);
    let mut wanted = vec![0u8; (last - first) as usize + 2];
    for i in 0..count {
        wanted[(base[i] - first) as usize] = 1;
        if part[i] > 0.0 {
            wanted[(base[i] - first) as usize + 1] = 1;
        }
    }
    // Gathered one moment at a time, so only one other picture is held at once.
    // Now is the picture handed over; a moment the host cannot give is taken as
    // now too.
    let rows = Pixels::new(pixels, stride);
    let (mut gathered, mut held, mut own) = (Scratch::new(count * 4), Scratch::new(count * 4), Scratch::new(count * 4));
    let own = floats_of(&mut own, count * 4);
    copy_in(rows, width, height, own);
    let sum_at = Shared32(gathered.as_mut_ptr());
    floats_of(&mut gathered, count * 4).fill(0.0);
    for k in first..=last + 1 {
        if wanted[(k - first) as usize] == 0 {
            continue;
        }
        let held = floats_of(&mut held, count * 4);
        let mut picture: &[f32] = own;
        if k != 0 && moment_picture(raw, &context, f64::from(k), held, width) {
            picture = held;
        }
        for_rows(&context, height, #[inline(always)] |begin, end| {
            for i in begin as usize * w..end as usize * w {
                let weight = if base[i] == k {
                    1.0 - part[i]
                } else if base[i] + 1 == k {
                    part[i]
                } else {
                    0.0
                };
                if weight <= 0.0 {
                    continue;
                }
                let s = &picture[i * 4..i * 4 + 4];
                // SAFETY: pixel i is in this worker's rows alone.
                let d = unsafe { std::slice::from_raw_parts_mut(sum_at.at(i * 4), 4) };
                for c in 0..4 {
                    d[c] += s[c] * weight;
                }
            }
        });
    }
    let gathered = floats_of(&mut gathered, count * 4);
    for y in 0..height {
        // SAFETY: row y of the picture.
        let p = unsafe { rows.floats(y, w * 4) };
        p.copy_from_slice(&gathered[y as usize * w * 4..(y as usize + 1) * w * 4]);
    }
    0
}

// ---- Long Exposure -------------------------------------------------------------------
// The layer as a camera would see it with the shutter held open: the moments
// before this one laid together, so what moves leaves a trail. Frames is how
// many moments, Spacing how many frames apart (ahead below 0), Decay how much
// fainter each older one is. Average blurs them into one picture; Lighten
// keeps the brightest of each, Add and Screen pile up light; Behind lays the
// older ones under the present, In Front over it. Unlike Time Trails (which
// draws copies where the layer was in the Main), this works in the layer's own
// picture, as it reaches this effect at each moment. Premultiplied, so moments
// mix without fringes.
const LE_FRAMES: usize = 0;
const LE_SPACING: usize = 1;
const LE_DECAY: usize = 2;
const LE_MODE: usize = 3;
const LE_MIX: usize = 4;
const LE_AVERAGE: i32 = 0;
const LE_LIGHTEN: i32 = 1;
const LE_ADD: i32 = 2;
const LE_SCREEN: i32 = 3;
const LE_BEHIND: i32 = 4;
fn exposure_is_inert(v: &[f32]) -> bool {
    lround(value(v, LE_FRAMES, 8.0)) < 2 || value(v, LE_SPACING, 1.0) == 0.0 || value(v, LE_MIX, 100.0) <= 0.0
}
unsafe extern "C" fn exposure_inert(v: *const f32, n: i32) -> i32 {
    i32::from(exposure_is_inert(values(v, n)))
}
unsafe extern "C" fn exposure_varies(v: *const f32, n: i32) -> i32 {
    i32::from(!exposure_is_inert(values(v, n)))
}
unsafe extern "C" fn exposure_process(
    pixels: *mut c_void,
    width: i32,
    height: i32,
    stride: i32,
    v: *const f32,
    n: i32,
    raw: *const Context,
) -> i32 {
    let Some(context) = Context::read(raw) else { return 1 };
    if context.depth != 32 {
        return 1;
    }
    let v = values(v, n);
    if exposure_is_inert(v) || width < 1 || height < 1 {
        return 0;
    }
    let w = width as usize;
    let count = w * height as usize;
    let frames = clamp(lround(value(v, LE_FRAMES, 8.0)), 2, 120);
    let spacing = clamp(f64::from(value(v, LE_SPACING, 1.0)), -60.0, 60.0);
    let keep = 1.0f32 - clamp(value(v, LE_DECAY, 20.0), 0.0, 100.0) / 100.0;
    let mode = clamp(lround(value(v, LE_MODE, 0.0)), 0, 5);
    let mix = clamp(value(v, LE_MIX, 100.0), 0.0, 100.0) / 100.0;
    let rows = Pixels::new(pixels, stride);
    let (mut own, mut held, mut sum) = (Scratch::new(count * 4), Scratch::new(count * 4), Scratch::new(count * 4));
    let own = floats_of(&mut own, count * 4);
    copy_in(rows, width, height, own);
    // From now back: Behind lays each older moment under what is there, In
    // Front over it.
    let acc_at = Shared32(sum.as_mut_ptr());
    floats_of(&mut sum, count * 4).fill(0.0);
    let mut weights = 0.0f64;
    for i in 0..frames {
        let weight = keep.powf(i as f32);
        if weight <= 0.0 && i > 0 {
            continue;
        }
        let held = floats_of(&mut held, count * 4);
        let mut picture: &[f32] = own;
        if i > 0 {
            if !moment_picture(raw, &context, -spacing * f64::from(i), held, width) {
                continue;
            }
            picture = held;
        }
        weights += f64::from(weight);
        for_rows(&context, height, #[inline(always)] |begin, end| {
            let (from, to) = (begin as usize * w * 4, end as usize * w * 4);
            // SAFETY: these rows of the sum are this worker's alone.
            let acc = unsafe { std::slice::from_raw_parts_mut(acc_at.at(from), to - from) };
            for (d, s) in acc.chunks_exact_mut(4).zip(picture[from..to].chunks_exact(4)) {
                match mode {
                    LE_AVERAGE | LE_ADD => {
                        for c in 0..4 {
                            d[c] += s[c] * weight;
                        }
                    }
                    LE_LIGHTEN => {
                        for c in 0..4 {
                            d[c] = max(d[c], s[c] * weight);
                        }
                    }
                    LE_SCREEN => {
                        for c in 0..4 {
                            d[c] = d[c] + s[c] * weight - d[c] * s[c] * weight;
                        }
                    }
                    LE_BEHIND => {
                        let under = 1.0f32 - clamp(d[3], 0.0, 1.0);
                        for c in 0..4 {
                            d[c] += s[c] * weight * under;
                        }
                    }
                    _ => {
                        let a = clamp(s[3] * weight, 0.0, 1.0);
                        for c in 0..4 {
                            d[c] = s[c] * weight + d[c] * (1.0 - a);
                        }
                    }
                }
            }
        });
    }
    let scale_by = if mode == LE_AVERAGE && weights > 0.0 { (1.0 / weights) as f32 } else { 1.0 };
    let acc: &[f32] = floats_of(&mut sum, count * 4);
    let own: &[f32] = own;
    for_rows(&context, height, #[inline(always)] |begin, end| {
        for y in begin..end {
            // SAFETY: row y of the picture, this worker's alone.
            let line = unsafe { rows.floats(y, w * 4) };
            let row = y as usize * w * 4..(y as usize + 1) * w * 4;
            for ((p, o), a) in line.chunks_exact_mut(4).zip(own[row.clone()].chunks_exact(4)).zip(acc[row].chunks_exact(4)) {
                let mut out = [0.0f32; 4];
                for c in 0..4 {
                    out[c] = a[c] * scale_by;
                }
                out[3] = clamp(out[3], 0.0, 1.0);
                for c in 0..3 {
                    out[c] = clamp(out[c], 0.0, out[3]);
                }
                for c in 0..4 {
                    p[c] = o[c] + (out[c] - o[c]) * mix;
                }
            }
        }
    });
    0
}

// ---- Frame Difference ------------------------------------------------------------------
// The layer told apart from itself a few frames earlier: what moved shows and
// what stood still goes. Difference shows how much each colour changed;
// Moving Parts keeps the layer's own picture where it changed and clears the
// rest, Still Parts the other way round; Motion Extract lays the change over
// middle grey. Threshold and Softness say how big a change counts, Gain how
// bright the change is shown.
const FD_APART: usize = 0;
const FD_SHOW: usize = 1;
const FD_THRESHOLD: usize = 2;
const FD_SOFTNESS: usize = 3;
const FD_GAIN: usize = 4;
const FD_DIFFERENCE: i32 = 0;
const FD_MOVING: i32 = 1;
const FD_STILL: i32 = 2;
const FD_EXTRACT: i32 = 3;
fn difference_is_inert(v: &[f32]) -> bool {
    value(v, FD_APART, 1.0) == 0.0
}
unsafe extern "C" fn difference_inert(v: *const f32, n: i32) -> i32 {
    i32::from(difference_is_inert(values(v, n)))
}
unsafe extern "C" fn difference_varies(v: *const f32, n: i32) -> i32 {
    i32::from(!difference_is_inert(values(v, n)))
}
unsafe extern "C" fn difference_controls(v: *const f32, n: i32, parameter: i32) -> u32 {
    let show = clamp(lround(value(values(v, n), FD_SHOW, 0.0)), 0, 3);
    let keyed = show == FD_MOVING || show == FD_STILL;
    if parameter == FD_THRESHOLD as i32 || parameter == FD_SOFTNESS as i32 {
        return if keyed { 0 } else { WFX_CONTROL_HIDDEN };
    }
    if parameter == FD_GAIN as i32 {
        return if keyed { WFX_CONTROL_HIDDEN } else { 0 };
    }
    0
}
unsafe extern "C" fn difference_process(
    pixels: *mut c_void,
    width: i32,
    height: i32,
    stride: i32,
    v: *const f32,
    n: i32,
    raw: *const Context,
) -> i32 {
    let Some(context) = Context::read(raw) else { return 1 };
    if context.depth != 32 {
        return 1;
    }
    let v = values(v, n);
    if difference_is_inert(v) || width < 1 || height < 1 {
        return 0;
    }
    let w = width as usize;
    let count = w * height as usize;
    let apart = clamp(f64::from(value(v, FD_APART, 1.0)), -120.0, 120.0);
    let show = clamp(lround(value(v, FD_SHOW, 0.0)), 0, 3);
    let threshold = clamp(value(v, FD_THRESHOLD, 10.0), 0.0, 100.0) / 100.0;
    let softness = max(clamp(value(v, FD_SOFTNESS, 10.0), 0.0, 100.0) / 100.0, 0.001);
    let gain = clamp(value(v, FD_GAIN, 100.0), 0.0, 2000.0) / 100.0;
    let rows = Pixels::new(pixels, stride);
    let mut then = Scratch::new(count * 4);
    let then = floats_of(&mut then, count * 4);
    // Where the host cannot give the earlier moment, nothing has moved.
    if !moment_picture(raw, &context, -apart, then, width) {
        copy_in(rows, width, height, then);
    }
    let then: &[f32] = then;
    for_rows(&context, height, #[inline(always)] |begin, end| {
        for y in begin..end {
            // SAFETY: row y of the picture, this worker's alone.
            let line = unsafe { rows.floats(y, w * 4) };
            let before = &then[y as usize * w * 4..(y as usize + 1) * w * 4];
            for (p, q) in line.chunks_exact_mut(4).zip(before.chunks_exact(4)) {
                let (dr, dg, db, da) = (p[0] - q[0], p[1] - q[1], p[2] - q[2], p[3] - q[3]);
                if show == FD_DIFFERENCE {
                    let a = max(p[3], q[3]);
                    p[0] = min(a, dr.abs() * gain);
                    p[1] = min(a, dg.abs() * gain);
                    p[2] = min(a, db.abs() * gain);
                    p[3] = a;
                } else if show == FD_EXTRACT {
                    // Middle grey, moved by the change; opaque wherever either moment shows.
                    let a = max(p[3], q[3]);
                    p[0] = clamp(0.5 + dr * gain * 0.5, 0.0, 1.0) * a;
                    p[1] = clamp(0.5 + dg * gain * 0.5, 0.0, 1.0) * a;
                    p[2] = clamp(0.5 + db * gain * 0.5, 0.0, 1.0) * a;
                    p[3] = a;
                } else {
                    // How much changed: the largest channel's change, alpha's included.
                    let change = max(max(max(dr.abs(), dg.abs()), db.abs()), da.abs());
                    let mut moving = clamp((change - threshold) / softness + 0.5, 0.0, 1.0);
                    moving = moving * moving * (3.0 - 2.0 * moving);
                    let keep = if show == FD_MOVING { moving } else { 1.0 - moving };
                    for c in 0..4 {
                        p[c] *= keep;
                    }
                }
            }
        }
    });
    0
}
static TIME_TRAILS_PARAMETERS: Shared<[Parameter; 5]> = Shared([
    number(c"spacing", c"Spacing", -120.0, 120.0, 2.0, 0.5, Some(c" frames"), None),
    number(c"copies", c"Copies", 1.0, 60.0, 6.0, 1.0, None, None),
    number(c"opacity", c"Start Opacity", 0.0, 100.0, 60.0, 1.0, Some(c" %"), None),
    number(c"fade", c"Fade", 0.0, 100.0, 25.0, 1.0, Some(c" %"), None),
    choice(c"mode", c"Mode", c"Behind\nAdd\nScreen", 3, 0),
]);
static TIME_TRAILS_HELP: Shared<[*const c_char; 5]> = Shared([
    c"How far apart in time the copies are; below 0 they run ahead of the layer instead of behind it".as_ptr(),
    c"How many copies trail the layer".as_ptr(),
    c"How strong the newest copy is".as_ptr(),
    c"How much fainter each older copy is than the one before".as_ptr(),
    c"Behind: under the layer, in its own blend mode. Add and Screen: laid on as light".as_ptr(),
]);
static TIME_DISPLACE_PARAMETERS: Shared<[Parameter; 6]> = Shared([
    choice(c"map", c"Time Map", c"Left to Right\nRight to Left\nTop to Bottom\nBottom to Top\nCentre Outward\nMap Layer", 6, 0),
    layer(c"layer", c"Map Layer", None),
    choice(c"placed", c"Map Placement", c"As in the Main\nStretched to Fit", 2, 1),
    number(c"spread", c"Time Spread", -300.0, 300.0, 15.0, 0.5, Some(c" frames"), None),
    choice(c"now", c"Now Lies At", c"Black\nMiddle Grey\nWhite", 3, 0),
    toggle(c"blend", c"Blend Frames", true, None),
]);
static TIME_DISPLACE_HELP: Shared<[*const c_char; 6]> = Shared([
    c"Which parts of the layer look furthest from now: a ramp across or down the layer, out from its middle, or another layer's brightness".as_ptr(),
    c"The layer whose brightness sets each pixel's moment: black is one end of Time Spread, white the other".as_ptr(),
    c"Where that layer is laid: as it is in the Main, or stretched over this layer".as_ptr(),
    c"How many frames lie between the map's black and its white: white looks that far back, or ahead below 0".as_ptr(),
    c"Which part of the map shows the present moment".as_ptr(),
    c"Blend the two frames nearest each pixel's moment, for a smooth sweep; off, each pixel takes the nearest frame".as_ptr(),
]);
static EXPOSURE_PARAMETERS: Shared<[Parameter; 5]> = Shared([
    number(c"frames", c"Frames", 1.0, 120.0, 8.0, 1.0, None, None),
    number(c"spacing", c"Spacing", -60.0, 60.0, 1.0, 0.5, Some(c" frames"), None),
    number(c"decay", c"Decay", 0.0, 100.0, 20.0, 1.0, Some(c" %"), None),
    choice(c"mode", c"Mode", c"Average\nLighten\nAdd\nScreen\nBehind\nIn Front", 6, 0),
    number(c"mix", c"Mix", 0.0, 100.0, 100.0, 1.0, Some(c" %"), None),
]);
static EXPOSURE_HELP: Shared<[*const c_char; 5]> = Shared([
    c"How many moments are laid together, now included; at 1 the layer is left as it is".as_ptr(),
    c"How many frames apart the moments are; below 0 they run ahead of now instead".as_ptr(),
    c"How much fainter each older moment is than the one after it".as_ptr(),
    c"How the moments are laid together: averaged into one picture, the brightest of each kept, their light added or screened, or the older ones laid behind the present or in front of it".as_ptr(),
    c"How much of the exposure shows over the layer as it is now".as_ptr(),
]);
static DIFFERENCE_PARAMETERS: Shared<[Parameter; 5]> = Shared([
    number(c"apart", c"Frames Apart", -120.0, 120.0, 1.0, 0.5, Some(c" frames"), None),
    choice(c"show", c"Show", c"Difference\nMoving Parts\nStill Parts\nMotion Extract", 4, 0),
    number(c"threshold", c"Threshold", 0.0, 100.0, 10.0, 0.5, Some(c" %"), None),
    number(c"softness", c"Softness", 0.0, 100.0, 10.0, 0.5, Some(c" %"), None),
    number(c"gain", c"Gain", 0.0, 2000.0, 100.0, 1.0, Some(c" %"), None),
]);
static DIFFERENCE_HELP: Shared<[*const c_char; 5]> = Shared([
    c"How many frames back the layer is compared with itself; below 0, ahead".as_ptr(),
    c"What is shown: how much each colour changed, only the parts that moved, only the parts that stood still, or the change laid over middle grey".as_ptr(),
    c"How big a change counts as moving, as a part of the whole range".as_ptr(),
    c"How gradually a part goes from still to moving".as_ptr(),
    c"How bright the change is shown".as_ptr(),
]);

// ---- Remove Flicker --------------------------------------------------------------------
// Flicker taken out of footage: a timelapse whose exposure jumps, a lamp or a
// screen beating against the shutter. Each frame is held to the frames round
// it, Frames Around either side, as the layer reaches this effect then.
// Against each of them the picture says, a place at a time, how many stops
// brighter it is now, and of what the places say the median counts: whatever
// moves or changes in part of the picture is outvoted. A moment whose places
// disagree too much for it to be the same picture -- another shot, after a
// cut -- is passed over. What the moments say, with now's own 0, is averaged,
// less the one saying most and the one saying least where there are five or
// more; and the frame is brought back by that much. Colour does red, green and
// blue each on its own. Regions Across splits the layer into a grid of regions
// that many across, each with its own median, blended smoothly between their
// middles. Places too dark or too near white to say, or too clear, are not
// asked; a region with too few that are takes what the whole picture says. At
// most about 160 000 places are asked, however large the layer. Premultiplied;
// alpha stays as it was.
const RF_AROUND: usize = 0;
const RF_EVEN_OUT: usize = 1;
const RF_REGIONS: usize = 2;
const RF_AMOUNT: usize = 3;
fn flicker_is_inert(v: &[f32]) -> bool {
    lround(value(v, RF_AROUND, 3.0)) < 1 || !(value(v, RF_AMOUNT, 100.0) > 0.0)
}
unsafe extern "C" fn flicker_inert(v: *const f32, n: i32) -> i32 {
    i32::from(flicker_is_inert(values(v, n)))
}
unsafe extern "C" fn flicker_varies(v: *const f32, n: i32) -> i32 {
    i32::from(!flicker_is_inert(values(v, n)))
}
/// What a place says when it cannot say: too dark, too near white, too clear.
const FLICKER_MUTE: f32 = 1e30;
/// How far apart, in stops, half the places of two moments may be from what
/// most of them say before the two are not the same picture.
const FLICKER_APART: f32 = 0.4;
/// The median of the numbers (at least one), reordering them.
fn flicker_median(numbers: &mut [f32]) -> f32 {
    let count = numbers.len();
    let half = count / 2;
    let order = |a: &f32, b: &f32| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal);
    let (lower, upper, _) = numbers.select_nth_unstable_by(half, order);
    let upper = *upper;
    if count % 2 == 1 {
        return upper;
    }
    let below = lower.iter().copied().fold(lower[0], max);
    (below + upper) * 0.5
}
unsafe extern "C" fn flicker_process(
    pixels: *mut c_void,
    width: i32,
    height: i32,
    stride: i32,
    v: *const f32,
    n: i32,
    raw: *const Context,
) -> i32 {
    let Some(context) = Context::read(raw) else { return 1 };
    if context.depth != 32 {
        return 1;
    }
    let v = values(v, n);
    if flicker_is_inert(v) || width < 1 || height < 1 {
        return 0;
    }
    let w = width as usize;
    let around = clamp(lround(value(v, RF_AROUND, 3.0)), 1, 10);
    let channels: usize = if lround(value(v, RF_EVEN_OUT, 0.0)) == 1 { 3 } else { 1 };
    let across = clamp(lround(value(v, RF_REGIONS, 1.0)), 1, 16);
    let amount = clamp(value(v, RF_AMOUNT, 100.0), 0.0, 100.0) / 100.0;
    // The regions, over the layer's box (the raster where there is none).
    let (mut bx, mut by, mut bw, mut bh) = (0.0, 0.0, f64::from(width), f64::from(height));
    if context.box_width > 0.0 && context.box_height > 0.0 {
        bx = context.box_x;
        by = context.box_y;
        bw = context.box_width;
        bh = context.box_height;
    }
    let columns = across;
    let lines = clamp(wavy_sdk::lround_f64(f64::from(across) * bh / bw), 1, 16);
    let regions = columns as usize * lines as usize;
    let cell_of = |at: f64, cells: i32| trunc_f64_i32(clamp((at * f64::from(cells)).floor(), 0.0, f64::from(cells - 1)));
    // The places asked, every `step` pixels each way, each one's region, and
    // the places of each region together.
    let step = max(1, wavy_sdk::lround_f64((f64::from(width) * f64::from(height) / 160000.0).sqrt()));
    let (places_across, places_down) = ((width + step - 1) / step, (height + step - 1) / step);
    let places = places_across as usize * places_down as usize;
    let place_x = |i: i32| min(width - 1, i * step + step / 2);
    let place_y = |j: i32| min(height - 1, j * step + step / 2);
    let mut region_of = vec![0usize; places];
    let mut first = vec![0usize; regions + 1];
    let mut by_region = vec![0usize; places];
    for j in 0..places_down {
        let line = cell_of((f64::from(place_y(j)) + 0.5 - by) / bh, lines);
        for i in 0..places_across {
            region_of[j as usize * places_across as usize + i as usize] =
                (line * columns + cell_of((f64::from(place_x(i)) + 0.5 - bx) / bw, columns)) as usize;
        }
    }
    for s in 0..places {
        first[region_of[s] + 1] += 1;
    }
    for r in 0..regions {
        first[r + 1] += first[r];
    }
    {
        let mut next = first[..regions].to_vec();
        for s in 0..places {
            by_region[next[region_of[s]]] = s;
            next[region_of[s]] += 1;
        }
    }
    // Each place's brightness as log2 of its straight colour -- its lightness,
    // or each of red, green and blue -- or FLICKER_MUTE; and whether it is solid.
    let heard = places * channels;
    let mut now = vec![0f32; heard];
    let mut then = vec![0f32; heard];
    let mut solid_now = vec![0u8; places];
    let mut solid_then = vec![0u8; places];
    let read_places = |picture: *const u8, picture_stride: i32, out: &mut [f32], solid: &mut [u8]| {
        let (out, solid) = (Slots::new(out), Slots::new(solid));
        let picture = picture as usize;
        for_rows(&context, places_down, #[inline(always)] |begin, end| {
            for j in begin..end {
                // SAFETY: row place_y(j) of a picture `width` floats of RGBA wide.
                let line = unsafe {
                    std::slice::from_raw_parts((picture + place_y(j) as usize * picture_stride as usize) as *const f32, w * 4)
                };
                for i in 0..places_across {
                    let p = &line[place_x(i) as usize * 4..place_x(i) as usize * 4 + 4];
                    let s = j as usize * places_across as usize + i as usize;
                    let a = p[3];
                    // SAFETY: place s is in this worker's rows alone.
                    unsafe { *solid.at(s) = u8::from(a > 0.5) };
                    for c in 0..channels {
                        let straight = if a > 0.5 {
                            (if channels == 3 { p[c] } else { 0.2126 * p[0] + 0.7152 * p[1] + 0.0722 * p[2] }) / a
                        } else {
                            0.0
                        };
                        // SAFETY: as above.
                        unsafe {
                            *out.at(s * channels + c) = if straight > 0.02 && straight < 0.96 { straight.log2() } else { FLICKER_MUTE };
                        }
                    }
                }
            }
        });
    };
    read_places(pixels as *const u8, stride, &mut now, &mut solid_now);
    let solid_count = solid_now.iter().filter(|&&s| s == 1).count();
    if solid_count == 0 {
        return 0;
    }
    // What the moments say, region by region and channel by channel, now's own
    // 0 first in each.
    let lists = regions * channels;
    let most = 2 * around as usize + 1;
    let mut told = vec![0f32; lists * most];
    let mut told_count = vec![1usize; lists];
    let count = w * height as usize * 4;
    let mut held = Scratch::new(count);
    let mut gather = vec![0f32; places];
    let mut apart = vec![0f32; places];
    let held_stride = (w * 16) as i32;
    for k in -around..=around {
        if k == 0 {
            continue;
        }
        let held = floats_of(&mut held, count);
        if !moment_picture(raw, &context, f64::from(k), held, width) {
            continue;
        }
        read_places(held.as_ptr().cast(), held_stride, &mut then, &mut solid_then);
        // The layer is not there then: before it starts, or hidden.
        if solid_then.iter().filter(|&&s| s == 1).count() * 2 < solid_count {
            continue;
        }
        // The whole picture's say first, and whether its places agree enough
        // for it to be the same picture at all.
        let mut overall = [0.0f32; 3];
        let mut same = true;
        for c in 0..channels {
            if !same {
                break;
            }
            let mut m = 0;
            for s in 0..places {
                let (a, b) = (now[s * channels + c], then[s * channels + c]);
                if a < FLICKER_MUTE && b < FLICKER_MUTE {
                    gather[m] = a - b;
                    m += 1;
                }
            }
            if m < 16 {
                same = false;
                continue;
            }
            overall[c] = flicker_median(&mut gather[..m]);
            for s in 0..m {
                apart[s] = (gather[s] - overall[c]).abs();
            }
            same = flicker_median(&mut apart[..m]) <= FLICKER_APART;
        }
        if !same {
            continue;
        }
        for c in 0..channels {
            for r in 0..regions {
                let mut m = 0;
                for o in first[r]..first[r + 1] {
                    let s = by_region[o];
                    let (a, b) = (now[s * channels + c], then[s * channels + c]);
                    if a < FLICKER_MUTE && b < FLICKER_MUTE {
                        gather[m] = a - b;
                        m += 1;
                    }
                }
                let enough = max(16, (first[r + 1] - first[r]) / 50);
                let l = r * channels + c;
                told[l * most + told_count[l]] = if m >= enough { flicker_median(&mut gather[..m]) } else { overall[c] };
                told_count[l] += 1;
            }
        }
    }
    // Each region's gain: back by the mean of what the moments say, the most
    // and the least left out where there are five or more.
    let mut gain = vec![1.0f32; regions * 3];
    let mut changes = false;
    for r in 0..regions {
        for c in 0..channels {
            let l = r * channels + c;
            let said = told_count[l];
            let list = &mut told[l * most..l * most + said];
            list.sort_unstable_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
            let from = usize::from(said >= 5);
            let to = if said >= 5 { said - 1 } else { said };
            let mut sum = 0.0f64;
            for i in from..to {
                sum += f64::from(list[i]);
            }
            let stops = clamp(sum / (to - from) as f64, -4.0, 4.0) * f64::from(amount);
            if stops.abs() < 1e-6 {
                continue;
            }
            let g = (-stops).exp2() as f32;
            changes = true;
            if channels == 3 {
                gain[r * 3 + c] = g;
            } else {
                gain[r * 3] = g;
                gain[r * 3 + 1] = g;
                gain[r * 3 + 2] = g;
            }
        }
    }
    if !changes {
        return 0;
    }
    // Laid over the layer, each pixel's gain blended between the regions' middles.
    let mut left = vec![0i32; w];
    let mut right = vec![0i32; w];
    let mut right_part = vec![0f32; w];
    for x in 0..width {
        let u = clamp((f64::from(x) + 0.5 - bx) / bw * f64::from(columns) - 0.5, 0.0, f64::from(columns - 1));
        left[x as usize] = trunc_f64_i32(u);
        right[x as usize] = min(left[x as usize] + 1, columns - 1);
        right_part[x as usize] = (u - f64::from(left[x as usize])) as f32;
    }
    let rows = Pixels::new(pixels, stride);
    for_rows(&context, height, #[inline(always)] |begin, end| {
        for y in begin..end {
            let down_at = clamp((f64::from(y) + 0.5 - by) / bh * f64::from(lines) - 0.5, 0.0, f64::from(lines - 1));
            let top = trunc_f64_i32(down_at);
            let bottom = min(top + 1, lines - 1);
            let down = (down_at - f64::from(top)) as f32;
            // SAFETY: row y of the picture, this worker's alone.
            let line = unsafe { rows.floats(y, w * 4) };
            for (x, p) in line.chunks_exact_mut(4).enumerate() {
                let at = |row: i32, column: i32| (row as usize * columns as usize + column as usize) * 3;
                let (g00, g01) = (at(top, left[x]), at(top, right[x]));
                let (g10, g11) = (at(bottom, left[x]), at(bottom, right[x]));
                let t = right_part[x];
                for c in 0..3 {
                    let upper = gain[g00 + c] + (gain[g01 + c] - gain[g00 + c]) * t;
                    let lower = gain[g10 + c] + (gain[g11 + c] - gain[g10 + c]) * t;
                    p[c] *= upper + (lower - upper) * down;
                }
            }
        }
    });
    0
}
static FLICKER_PARAMETERS: Shared<[Parameter; 4]> = Shared([
    number(c"around", c"Frames Around", 1.0, 10.0, 3.0, 1.0, Some(c" frames"), None),
    choice(c"evenOut", c"Even Out", c"Brightness\nColour", 2, 0),
    number(c"regions", c"Regions Across", 1.0, 16.0, 1.0, 1.0, None, None),
    number(c"amount", c"Amount", 0.0, 100.0, 100.0, 1.0, Some(c" %"), None),
]);
static FLICKER_HELP: Shared<[*const c_char; 4]> = Shared([
    c"How many frames either side each frame is held to: more for slow flicker, fewer where the light really changes".as_ptr(),
    c"Brightness evens out how light each frame is; Colour evens out red, green and blue each on its own, for flicker that shifts the colour too".as_ptr(),
    c"How many regions across the picture is split into, each evened out on its own and blended smoothly: 1 for flicker over the whole frame, more for a lamp or a screen flickering in one part of it".as_ptr(),
    c"How much of the flicker is taken out".as_ptr(),
]);

// ---- Pixel Motion Blur -----------------------------------------------------------------
// Motion blur for what moves inside the layer -- footage of a dancer, a camera
// panning -- which the layer's own motion blur cannot see. How each part moves
// is found by comparing the layer with itself a frame before and a frame
// after: blocks of its lightness are matched first on a small copy of the
// picture, then on larger ones, each starting from the last one's answer. Each
// pixel is then smeared along its own motion over the time the shutter is
// open, and what moves faster than its surroundings is laid over them as far
// as its smear reaches. A picture that holds still is left exactly as it was.
// Premultiplied.
const PM_SHUTTER: usize = 0;
const PM_SAMPLES: usize = 1;
const PM_REACH: usize = 2;
fn pixel_blur_is_inert(v: &[f32]) -> bool {
    !(value(v, PM_SHUTTER, 180.0) > 0.0)
}
unsafe extern "C" fn pixel_blur_inert(v: *const f32, n: i32) -> i32 {
    i32::from(pixel_blur_is_inert(values(v, n)))
}
unsafe extern "C" fn pixel_blur_varies(v: *const f32, n: i32) -> i32 {
    i32::from(!pixel_blur_is_inert(values(v, n)))
}
/// Lightness -- alpha counted in too, for what moves over clear parts -- at
/// one level of a pyramid.
struct LightPlane {
    w: i32,
    h: i32,
    v: Vec<f32>,
}
impl LightPlane {
    fn at(&self, x: i32, y: i32) -> f32 {
        self.v[clamp(y, 0, self.h - 1) as usize * self.w as usize + clamp(x, 0, self.w - 1) as usize]
    }
}
/// A premultiplied picture's lightness, and its halvings down to `levels` more.
fn light_pyramid(px: &[f32], width: i32, height: i32, levels: i32, context: &Context) -> Vec<LightPlane> {
    let w = width as usize;
    let mut top = vec![0f32; w * height as usize];
    {
        let at = Slots::new(&mut top);
        for_rows(context, height, #[inline(always)] |begin, end| {
            for y in begin..end {
                let line = &px[y as usize * w * 4..(y as usize + 1) * w * 4];
                for (x, p) in line.chunks_exact(4).enumerate() {
                    // SAFETY: row y is this worker's alone.
                    unsafe { *at.at(y as usize * w + x) = 0.2126 * p[0] + 0.7152 * p[1] + 0.0722 * p[2] + 0.25 * p[3] };
                }
            }
        });
    }
    let mut out = vec![LightPlane { w: width, h: height, v: top }];
    for _ in 1..=levels {
        let a = &out[out.len() - 1];
        let (bw, bh) = (max(1, (a.w + 1) / 2), max(1, (a.h + 1) / 2));
        let mut v = vec![0f32; bw as usize * bh as usize];
        for y in 0..bh {
            for x in 0..bw {
                v[y as usize * bw as usize + x as usize] =
                    0.25 * (a.at(2 * x, 2 * y) + a.at(2 * x + 1, 2 * y) + a.at(2 * x, 2 * y + 1) + a.at(2 * x + 1, 2 * y + 1));
            }
        }
        out.push(LightPlane { w: bw, h: bh, v });
    }
    out
}
/// How far apart the points are at which motion is measured.
const MOTION_GRID: i32 = 8;
/// Where the block round each point in one picture lies in the other, in
/// pixels of the level it was measured at.
#[derive(Default, Clone)]
struct MotionField {
    cols: i32,
    rows: i32,
    dx: Vec<f32>,
    dy: Vec<f32>,
}
impl MotionField {
    /// Between the points, bilinear; beyond the outer ones, theirs.
    #[inline(always)]
    fn at(&self, x: f64, y: f64) -> (f64, f64) {
        let gx = clamp(x / f64::from(MOTION_GRID) - 0.5, 0.0, f64::from(self.cols - 1));
        let gy = clamp(y / f64::from(MOTION_GRID) - 0.5, 0.0, f64::from(self.rows - 1));
        let (c0, r0) = (trunc_f64_i32(gx), trunc_f64_i32(gy));
        let (c1, r1) = (min(c0 + 1, self.cols - 1), min(r0 + 1, self.rows - 1));
        let (tx, ty) = (gx - f64::from(c0), gy - f64::from(r0));
        let f = |field: &[f32], c: i32, r: i32| f64::from(field[r as usize * self.cols as usize + c as usize]);
        let of = |field: &[f32]| {
            (f(field, c0, r0) * (1.0 - tx) + f(field, c1, r0) * tx) * (1.0 - ty) + (f(field, c0, r1) * (1.0 - tx) + f(field, c1, r1) * tx) * ty
        };
        (of(&self.dx), of(&self.dy))
    }
}
/// The match refined between whole pixels: a parabola through it and its
/// neighbours either side.
fn refine(minus: f32, here: f32, plus: f32) -> f32 {
    let curve = minus - 2.0 * here + plus;
    if curve > 1e-6 {
        clamp(0.5 * (minus - plus) / curve, -0.5, 0.5)
    } else {
        0.0
    }
}
/// One level's field: each block searched for `search` pixels round the motion
/// the field twice as coarse guesses for it, a small cost for each pixel
/// strayed from the guess settling blocks with nothing in them to match.
fn match_blocks(from: &LightPlane, to: &LightPlane, coarse: Option<&MotionField>, search: i32, finest: bool, context: &Context) -> MotionField {
    let cols = max(1, (from.w + MOTION_GRID - 1) / MOTION_GRID);
    let rows = max(1, (from.h + MOTION_GRID - 1) / MOTION_GRID);
    let blocks = cols as usize * rows as usize;
    let mut dx = vec![0f32; blocks];
    let mut dy = vec![0f32; blocks];
    let side = (2 * search + 1) as usize;
    {
        let (dx_at, dy_at) = (Slots::new(&mut dx), Slots::new(&mut dy));
        for_rows(context, rows * cols, #[inline(always)] |begin, end| {
            let mut costs = vec![0f32; side * side];
            for block in begin..end {
                let (r, c) = (block / cols, block % cols);
                let (x0, y0) = (c * MOTION_GRID, r * MOTION_GRID);
                let (mut guess_x, mut guess_y) = (0.0f64, 0.0f64);
                if let Some(coarse) = coarse {
                    let grid = f64::from(MOTION_GRID);
                    let (a, b) = coarse.at((f64::from(x0) + grid * 0.5) * 0.5, (f64::from(y0) + grid * 0.5) * 0.5);
                    guess_x = a * 2.0;
                    guess_y = b * 2.0;
                }
                let (gx, gy) = (wavy_sdk::lround_f64(guess_x), wavy_sdk::lround_f64(guess_y));
                // Read straight from the rows where neither block can leave its picture.
                let inside = x0 + MOTION_GRID <= from.w
                    && y0 + MOTION_GRID <= from.h
                    && x0 + gx - search >= 0
                    && y0 + gy - search >= 0
                    && x0 + MOTION_GRID + gx + search <= to.w
                    && y0 + MOTION_GRID + gy + search <= to.h;
                let mut best = 1e30f32;
                let (mut best_x, mut best_y) = (0, 0);
                for sy in -search..=search {
                    for sx in -search..=search {
                        let (mx, my) = (gx + sx, gy + sy);
                        let mut sad = 0.0f32;
                        if inside {
                            for y in 0..MOTION_GRID {
                                let a = (y0 + y) as usize * from.w as usize + x0 as usize;
                                let b = (y0 + y + my) as usize * to.w as usize + (x0 + mx) as usize;
                                for (a, b) in from.v[a..a + MOTION_GRID as usize].iter().zip(&to.v[b..b + MOTION_GRID as usize]) {
                                    sad += (a - b).abs();
                                }
                            }
                        } else {
                            for y in 0..MOTION_GRID {
                                for x in 0..MOTION_GRID {
                                    sad += (from.at(x0 + x, y0 + y) - to.at(x0 + x + mx, y0 + y + my)).abs();
                                }
                            }
                        }
                        costs[(sy + search) as usize * side + (sx + search) as usize] = sad;
                        let cost = sad + 0.05 * (sx.abs() + sy.abs()) as f32 + 0.01 * (mx.abs() + my.abs()) as f32;
                        if cost < best {
                            best = cost;
                            best_x = sx;
                            best_y = sy;
                        }
                    }
                }
                let (mut part_x, mut part_y) = (0.0f32, 0.0f32);
                let i = (best_y + search) as usize * side + (best_x + search) as usize;
                if finest && costs[i] > 1e-5 {
                    if best_x > -search && best_x < search {
                        part_x = refine(costs[i - 1], costs[i], costs[i + 1]);
                    }
                    if best_y > -search && best_y < search {
                        part_y = refine(costs[i - side], costs[i], costs[i + side]);
                    }
                }
                let k = r as usize * cols as usize + c as usize;
                // SAFETY: block k is this worker's alone.
                unsafe {
                    *dx_at.at(k) = (gx + best_x) as f32 + part_x;
                    *dy_at.at(k) = (gy + best_y) as f32 + part_y;
                }
            }
        });
    }
    // A block matched wrongly stands out from every one round it: it takes the
    // middle of their motions. Two or more blocks moving together stay.
    let (was_x, was_y) = (dx.clone(), dy.clone());
    for r in 0..rows {
        for c in 0..cols {
            let k = r as usize * cols as usize + c as usize;
            let mut around_x = [0f32; 8];
            let mut around_y = [0f32; 8];
            let mut count = 0usize;
            let mut alone = true;
            for dr in -1..=1 {
                for dc in -1..=1 {
                    if (dr == 0 && dc == 0) || r + dr < 0 || c + dc < 0 || r + dr >= rows || c + dc >= cols {
                        continue;
                    }
                    let j = (r + dr) as usize * cols as usize + (c + dc) as usize;
                    around_x[count] = was_x[j];
                    around_y[count] = was_y[j];
                    count += 1;
                    if (was_x[j] - was_x[k]).abs() + (was_y[j] - was_y[k]).abs() <= 2.0 {
                        alone = false;
                    }
                }
            }
            if !alone || count < 3 {
                continue;
            }
            let order = |a: &f32, b: &f32| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal);
            around_x[..count].sort_unstable_by(order);
            around_y[..count].sort_unstable_by(order);
            dx[k] = around_x[count / 2];
            dy[k] = around_y[count / 2];
        }
    }
    MotionField { cols, rows, dx, dy }
}
unsafe extern "C" fn pixel_blur_process(
    pixels: *mut c_void,
    width: i32,
    height: i32,
    stride: i32,
    v: *const f32,
    n: i32,
    raw: *const Context,
) -> i32 {
    let Some(context) = Context::read(raw) else { return 1 };
    if context.depth != 32 {
        return 1;
    }
    let v = values(v, n);
    if pixel_blur_is_inert(v) || width < 2 || height < 2 {
        return 0;
    }
    let w = width as usize;
    let count = w * height as usize;
    // How long the shutter is open, in frames, centred on this one.
    let open = clamp(f64::from(value(v, PM_SHUTTER, 180.0)), 0.0, 720.0) / 360.0;
    let samples = clamp(lround(value(v, PM_SAMPLES, 16.0)), 2, 64);
    let scale = scale_of(&context);
    let reach = clamp(f64::from(value(v, PM_REACH, 64.0)), 4.0, 512.0) * scale;
    let rows = Pixels::new(pixels, stride);
    let (mut own, mut before, mut after) = (Scratch::new(count * 4), Scratch::new(count * 4), Scratch::new(count * 4));
    let own = floats_of(&mut own, count * 4);
    copy_in(rows, width, height, own);
    let before = floats_of(&mut before, count * 4);
    let after = floats_of(&mut after, count * 4);
    let has_before = moment_picture(raw, &context, -1.0, before, width);
    let has_after = moment_picture(raw, &context, 1.0, after, width);
    if !has_before && !has_after {
        return 0;
    }
    // Halvings enough that the coarsest search, 8 pixels there, reaches as far
    // as asked; never so many that the picture is smaller than two blocks.
    let mut levels = 0;
    while levels < 6 && f64::from(8 << levels) < reach && (min(width, height) >> (levels + 1)) >= 2 * MOTION_GRID {
        levels += 1;
    }
    let coarsest = if levels > 0 { 8 } else { clamp(trunc_f64_i32(reach.ceil()), 1, 8) };
    let own: &[f32] = own;
    let now = light_pyramid(own, width, height, levels, &context);
    let motion_to = |other: &[f32]| {
        let then = light_pyramid(other, width, height, levels, &context);
        let mut field: Option<MotionField> = None;
        for l in (0..=levels).rev() {
            let finer = match_blocks(
                &now[l as usize],
                &then[l as usize],
                if l == levels { None } else { field.as_ref() },
                if l == levels { coarsest } else { 2 },
                l == 0,
                &context,
            );
            field = Some(finer);
        }
        field.unwrap_or_default()
    };
    let to_after = if has_after { motion_to(after) } else { MotionField::default() };
    let to_before = if has_before { motion_to(before) } else { MotionField::default() };
    // Each pixel's smear over the open shutter: its motion a frame -- halfway
    // between where it goes next and where it came from, or whichever of the
    // two the host could give -- times how long the shutter is open.
    let mut smears = Scratch::new(count * 2);
    let smear_at = Shared32(smears.as_mut_ptr());
    for_rows(&context, height, #[inline(always)] |begin, end| {
        for y in begin..end {
            for x in 0..width {
                let (mut a, mut b) = ((0.0, 0.0), (0.0, 0.0));
                if has_after {
                    a = to_after.at(f64::from(x) + 0.5, f64::from(y) + 0.5);
                }
                if has_before {
                    b = to_before.at(f64::from(x) + 0.5, f64::from(y) + 0.5);
                }
                let mx = if has_after && has_before { (a.0 - b.0) * 0.5 } else if has_after { a.0 } else { -b.0 };
                let my = if has_after && has_before { (a.1 - b.1) * 0.5 } else if has_after { a.1 } else { -b.1 };
                let i = y as usize * w + x as usize;
                // SAFETY: pixel i is in this worker's rows alone.
                unsafe {
                    *smear_at.at(i * 2) = (mx * open) as f32;
                    *smear_at.at(i * 2 + 1) = (my * open) as f32;
                }
            }
        }
    });
    let smear: &[f32] = floats_of(&mut smears, count * 2);
    // The longest smear in each tile and the eight round it: how far along, and
    // which way, to look for faster parts that reach a pixel.
    const TILE: i32 = 16;
    let (tiles_x, tiles_y) = ((width + TILE - 1) / TILE, (height + TILE - 1) / TILE);
    let tiles = tiles_x as usize * tiles_y as usize;
    let mut longest_x = vec![0f32; tiles];
    let mut longest_y = vec![0f32; tiles];
    for ty in 0..tiles_y {
        for tx in 0..tiles_x {
            let (mut best_x, mut best_y, mut best) = (0.0f32, 0.0f32, 0.0f32);
            for y in ty * TILE..min(height, (ty + 1) * TILE) {
                for x in tx * TILE..min(width, (tx + 1) * TILE) {
                    let i = y as usize * w + x as usize;
                    let length = smear[i * 2] * smear[i * 2] + smear[i * 2 + 1] * smear[i * 2 + 1];
                    if length > best {
                        best = length;
                        best_x = smear[i * 2];
                        best_y = smear[i * 2 + 1];
                    }
                }
            }
            longest_x[ty as usize * tiles_x as usize + tx as usize] = best_x;
            longest_y[ty as usize * tiles_x as usize + tx as usize] = best_y;
        }
    }
    let mut reach_x = vec![0f32; tiles];
    let mut reach_y = vec![0f32; tiles];
    for ty in 0..tiles_y {
        for tx in 0..tiles_x {
            let mut best = -1.0f32;
            for dy in -1..=1 {
                for dx in -1..=1 {
                    let (x, y) = (tx + dx, ty + dy);
                    if x < 0 || y < 0 || x >= tiles_x || y >= tiles_y {
                        continue;
                    }
                    let j = y as usize * tiles_x as usize + x as usize;
                    let length = longest_x[j] * longest_x[j] + longest_y[j] * longest_y[j];
                    if length > best {
                        best = length;
                        reach_x[ty as usize * tiles_x as usize + tx as usize] = longest_x[j];
                        reach_y[ty as usize * tiles_x as usize + tx as usize] = longest_y[j];
                    }
                }
            }
        }
    }
    let source = own;
    let sampler = Picture::new(source, width, height);
    for_rows(&context, height, #[inline(always)] |begin, end| {
        for y in begin..end {
            // SAFETY: row y of the picture, this worker's alone.
            let line = unsafe { rows.floats(y, w * 4) };
            for (x, out) in line.chunks_exact_mut(4).enumerate() {
                let x = x as i32;
                let i = y as usize * w + x as usize;
                let (sx, sy) = (f64::from(smear[i * 2]), f64::from(smear[i * 2 + 1]));
                let length = hypot_c(sx, sy);
                let tile = (y / TILE) as usize * tiles_x as usize + (x / TILE) as usize;
                let (vx, vy) = (f64::from(reach_x[tile]), f64::from(reach_y[tile]));
                let span = hypot_c(vx, vy);
                // Nothing here or near it moves: as it was, to the bit.
                if length < 0.05 && span < 0.05 {
                    continue;
                }
                let (cx, cy) = (f64::from(x) + 0.5, f64::from(y) + 0.5);
                // The pixel's own smear: the picture read back along its motion.
                let mut mine = [f64::from(source[i * 4]), f64::from(source[i * 4 + 1]), f64::from(source[i * 4 + 2]), f64::from(source[i * 4 + 3])];
                if length >= 0.05 {
                    let points = clamp(trunc_f64_i32((length * 2.0).ceil()) + 1, 2, samples);
                    mine = [0.0; 4];
                    for s in 0..points {
                        let t = (f64::from(s) + 0.5) / f64::from(points) - 0.5;
                        let c = sampler.sample(cx - t * sx, cy - t * sy);
                        for k in 0..4 {
                            mine[k] += f64::from(c[k]);
                        }
                    }
                    for m in &mut mine {
                        *m /= f64::from(points);
                    }
                }
                // Parts moving faster than this one whose smear reaches it.
                let mut cover = 0.0f64;
                let mut over = [0.0f64; 4];
                if span > length + 1.0 {
                    let points = clamp(trunc_f64_i32((span * 2.0).ceil()) + 1, 2, samples);
                    let step = span / f64::from(points);
                    for s in 0..points {
                        let t = (f64::from(s) + 0.5) / f64::from(points) - 0.5;
                        let (qx, qy) = (cx + t * vx, cy + t * vy);
                        let ix = clamp(trunc_f64_i32(qx.floor()), 0, width - 1);
                        let iy = clamp(trunc_f64_i32(qy.floor()), 0, height - 1);
                        let j = iy as usize * w + ix as usize;
                        let (ex, ey) = (f64::from(smear[j * 2]), f64::from(smear[j * 2 + 1]));
                        let theirs = hypot_c(ex, ey);
                        if theirs <= length + 1.0 {
                            continue;
                        }
                        let (ux, uy) = (ex / theirs, ey / theirs);
                        let (dx, dy) = (cx - qx, cy - qy);
                        if (dx * ux + dy * uy).abs() > theirs * 0.5 || (dx * uy - dy * ux).abs() > 0.75 {
                            continue;
                        }
                        let weight = step / max(theirs, 1.0);
                        let c = sampler.sample(qx, qy);
                        for k in 0..4 {
                            over[k] += weight * f64::from(c[k]);
                        }
                        cover += weight;
                    }
                }
                if cover > 0.0 {
                    let a = min(1.0, cover);
                    for k in 0..4 {
                        out[k] = (over[k] / cover * a + mine[k] * (1.0 - a)) as f32;
                    }
                } else {
                    for k in 0..4 {
                        out[k] = mine[k] as f32;
                    }
                }
            }
        }
    });
    0
}
static PIXEL_BLUR_PARAMETERS: Shared<[Parameter; 3]> = Shared([
    number(c"shutter", c"Shutter Angle", 0.0, 720.0, 180.0, 1.0, Some(c"°"), None),
    number(c"samples", c"Samples", 2.0, 64.0, 16.0, 1.0, None, None),
    number(c"reach", c"Largest Move", 4.0, 512.0, 64.0, 1.0, Some(c" px"), None),
]);
static PIXEL_BLUR_HELP: Shared<[*const c_char; 3]> = Shared([
    c"How long the shutter stays open as each frame is taken: 180 is half a frame, 360 a whole one, so the smear is half or all of how far a part moves in a frame".as_ptr(),
    c"How many points along each smear are laid together: more for long smears, fewer for speed".as_ptr(),
    c"The furthest anything is looked for between one frame and the next, in layer pixels: raise it for fast moves, lower it for speed".as_ptr(),
]);

// ---- Pixel Sort ------------------------------------------------------------------
// The glitch of a music video's frozen frame: along each row (or column) the
// runs of pixels whose brightness lies between Lower and Upper Limit are put in
// order -- by brightness, hue or saturation. Streak Length cuts the runs into
// pieces, of random lengths with Randomness, cut anew each frame with Flicker.
// Everything else stays where it is. Straight colour: a pixel moves with its
// alpha.
const PS_DIRECTION: usize = 0;
const PS_SORT_BY: usize = 1;
const PS_LOWER: usize = 2;
const PS_UPPER: usize = 3;
const PS_OUTSIDE: usize = 4;
const PS_LENGTH: usize = 5;
const PS_RANDOM: usize = 6;
const PS_REVERSE: usize = 7;
const PS_MIX: usize = 8;
const PS_FLICKER: usize = 9;
const PS_SEED: usize = 10;
unsafe extern "C" fn sort_inert(v: *const f32, n: i32) -> i32 {
    i32::from(!(clamp(f64::from(value(values(v, n), PS_MIX, 100.0)), 0.0, 100.0) > 0.0))
}
fn sort_does_vary(v: &[f32]) -> bool {
    value(v, PS_FLICKER, 0.0) >= 0.5 && value(v, PS_LENGTH, 0.0) > 0.0 && value(v, PS_RANDOM, 30.0) > 0.0
}
unsafe extern "C" fn sort_varies(v: *const f32, n: i32) -> i32 {
    i32::from(sort_does_vary(values(v, n)))
}
fn sort_brightness(p: &[f32]) -> f32 {
    clamp(0.2126 * p[0] + 0.7152 * p[1] + 0.0722 * p[2], 0.0, 1.0)
}
/// What a pixel is put in order by: its brightness, its hue round the wheel
/// from red, or how vivid it is.
fn sort_key(p: &[f32], by: i32) -> f32 {
    if by == 0 {
        return sort_brightness(p);
    }
    let (r, g, b) = (clamp(p[0], 0.0, 1.0), clamp(p[1], 0.0, 1.0), clamp(p[2], 0.0, 1.0));
    let (most, least) = (max_list(&[r, g, b]), wavy_sdk::min_list(&[r, g, b]));
    let range = most - least;
    if by == 2 {
        return if most > 0.0 { range / most } else { 0.0 };
    }
    if !(range > 0.0) {
        return 0.0;
    }
    let mut hue = if most == r {
        (g - b) / range
    } else if most == g {
        2.0 + (b - r) / range
    } else {
        4.0 + (r - g) / range
    };
    hue /= 6.0;
    if hue < 0.0 {
        hue + 1.0
    } else {
        hue
    }
}
unsafe extern "C" fn sort_process(
    pixels: *mut c_void,
    width: i32,
    height: i32,
    stride: i32,
    v: *const f32,
    n: i32,
    raw: *const Context,
) -> i32 {
    let Some(context) = Context::read(raw) else { return 1 };
    if context.depth != 32 {
        return 1;
    }
    let v = values(v, n);
    let mix = (clamp(f64::from(value(v, PS_MIX, 100.0)), 0.0, 100.0) / 100.0) as f32;
    if !(mix > 0.0) || width <= 0 || height <= 0 {
        return 0;
    }
    let down = lround(value(v, PS_DIRECTION, 0.0)) == 1;
    let by = clamp(lround(value(v, PS_SORT_BY, 0.0)), 0, 2);
    let lower = clamp(value(v, PS_LOWER, 25.0), 0.0, 100.0) / 100.0;
    let upper = clamp(value(v, PS_UPPER, 80.0), 0.0, 100.0) / 100.0;
    let outside = value(v, PS_OUTSIDE, 0.0) >= 0.5;
    let reverse = value(v, PS_REVERSE, 0.0) >= 0.5;
    let scale = scale_of(&context);
    let length = clamp(f64::from(value(v, PS_LENGTH, 0.0)), 0.0, 10000.0) * scale;
    let random = clamp(f64::from(value(v, PS_RANDOM, 30.0)), 0.0, 100.0) / 100.0;
    let mut seed = clamp(lround(value(v, PS_SEED, 1.0)), 0, 1_000_000) as u32;
    // Flicker: the pieces cut anew on every frame.
    if sort_does_vary(v) {
        seed = trunc_f64_i64((context.frame + 1e-6).floor()).wrapping_mul(7919).wrapping_add(i64::from(seed)) as u32;
    }
    let lines = if down { width } else { height };
    let along = (if down { height } else { width }) as usize;
    // The pieces are cut by where they lie on the layer, counted from the
    // pixel its middle lies in: the same streaks however much room the raster
    // has round the layer.
    let (middle_x, middle_y) = middle_pixel(&context, width, height);
    let (line_from, along_from) = if down { (middle_x, middle_y) } else { (middle_y, middle_x) };
    let rows = Pixels::new(pixels, stride);
    for_rows(&context, lines, #[inline(always)] |begin, end| {
        let mut kept = vec![0f32; along * 4];
        let mut keys = vec![0f32; along];
        let mut order: Vec<usize> = Vec::new();
        for line in begin..end {
            // SAFETY: pixel i of this worker's line (a row, or a column).
            let at = |i: usize| unsafe {
                if down {
                    rows.row_ptr(i as i32).add(line as usize * 4)
                } else {
                    rows.row_ptr(line).add(i * 4)
                }
            };
            for i in 0..along {
                // SAFETY: four floats of the picture into four of the copy.
                unsafe { std::ptr::copy_nonoverlapping(at(i), kept[i * 4..].as_mut_ptr(), 4) };
            }
            let joins = |kept: &[f32], i: usize| {
                let p = &kept[i * 4..i * 4 + 4];
                if !(p[3] > 0.0) {
                    return false;
                }
                let b = sort_brightness(p);
                (b >= lower && b <= upper) != outside
            };
            let mut i = 0;
            while i < along {
                if !joins(&kept, i) {
                    i += 1;
                    continue;
                }
                let mut run_end = i + 1;
                while run_end < along && joins(&kept, run_end) {
                    run_end += 1;
                }
                // The run in pieces no longer than Streak Length, each put in order.
                let mut start = i;
                while start < run_end {
                    let mut stop = run_end;
                    if length > 0.0 {
                        let (which_line, where_along) = (line.wrapping_sub(line_from), (start as i32).wrapping_sub(along_from));
                        let cut = length * (1.0 - random * f64::from(unit(hash(seed, which_line as u32, where_along as u32, 0x5053))));
                        stop = min(run_end, start + max(1, wavy_sdk::lround_f64(cut)) as usize);
                    }
                    if stop - start > 1 {
                        order.clear();
                        for m in start..stop {
                            keys[m] = sort_key(&kept[m * 4..m * 4 + 4], by);
                            order.push(m);
                        }
                        order.sort_by(|&a, &b| {
                            let order = keys[a].partial_cmp(&keys[b]).unwrap_or(std::cmp::Ordering::Equal);
                            if reverse {
                                order.reverse()
                            } else {
                                order
                            }
                        });
                        for m in start..stop {
                            let (from, was, to) = (order[m - start] * 4, m * 4, at(m));
                            for c in 0..4 {
                                let value = if mix >= 1.0 { kept[from + c] } else { kept[was + c] + (kept[from + c] - kept[was + c]) * mix };
                                // SAFETY: channel c of that pixel.
                                unsafe { *to.add(c) = value };
                            }
                        }
                    }
                    start = stop;
                }
                i = run_end;
            }
        }
    });
    0
}
unsafe extern "C" fn sort_controls(v: *const f32, n: i32, parameter: i32) -> u32 {
    if parameter == 6 || parameter == 9 {
        return if value(values(v, n), PS_LENGTH, 0.0) > 0.0 { 0 } else { WFX_CONTROL_DIMMED };
    }
    0
}

// ---- Liquify ---------------------------------------------------------------------------
// The picture pushed, twirled, pinched and swelled by hand. The Warp Brush in
// the viewer (Ctrl+B) paints a grid of offsets over the layer's box, kept as
// "mesh" (wavy_sdk::warp_mesh); each place of the picture reads from where its
// offset says, between the pixels. Strength scales the whole warp, so it can be
// keyed in and out. What the warp leaves alone stays exactly as it was, and
// nothing is carried beyond the layer's box.
const LIQUIFY_MESH: &CStr = c"mesh";
fn liquify_mesh(context: &Context) -> Option<warp_mesh::Mesh> {
    if (context.struct_size as usize) < std::mem::offset_of!(Context, data) + std::mem::size_of::<*const Data>() || context.data.is_null() {
        return None;
    }
    for i in 0..context.data_count.max(0) as usize {
        // SAFETY: the host's `data_count` entries, valid for the call.
        let entry = unsafe { &*context.data.add(i) };
        if !entry.id.is_null() && !entry.bytes.is_null() && entry.size > 0 && unsafe { CStr::from_ptr(entry.id) } == LIQUIFY_MESH {
            // SAFETY: the host's bytes, `size` of them, valid for the call.
            return warp_mesh::decode(unsafe { std::slice::from_raw_parts(entry.bytes, entry.size as usize) });
        }
    }
    None
}
unsafe extern "C" fn liquify_inert(v: *const f32, n: i32) -> i32 {
    i32::from(!(value(values(v, n), 0, 100.0).abs() > 0.0))
}
unsafe extern "C" fn liquify_process(
    pixels: *mut c_void,
    width: i32,
    height: i32,
    stride: i32,
    v: *const f32,
    n: i32,
    raw: *const Context,
) -> i32 {
    let Some(context) = Context::read(raw) else { return 1 };
    // The warp and the button hold no value: the strength is the first.
    let strength = f64::from(value(values(v, n), 0, 100.0)) / 100.0;
    // The depth is not asked, as in C++: the host hands only floats.
    if width <= 0 || height <= 0 || !(strength.abs() > 0.0) {
        return 0;
    }
    let Some(mesh) = liquify_mesh(&context) else { return 0 };
    let Some((left, top, right, bottom)) = warp_mesh::warped_area(&mesh) else { return 0 };
    let area = box_of(&context, width, height);
    let scale = scale_of(&context);
    // The rows and columns of the raster the warp reaches.
    let x0 = clamp(trunc_f64_i32((area.x + left * scale).floor()), 0, width);
    let x1 = clamp(trunc_f64_i32((area.x + right * scale).ceil()), 0, width);
    let y0 = clamp(trunc_f64_i32((area.y + top * scale).floor()), 0, height);
    let y1 = clamp(trunc_f64_i32((area.y + bottom * scale).ceil()), 0, height);
    if x0 >= x1 || y0 >= y1 {
        return 0;
    }
    let rows = Pixels::new(pixels, stride);
    let w = width as usize;
    let mut kept = copy_of(rows, width, height, &context);
    // SAFETY: copy_of's floats, `width` by `height` pixels of four.
    let px = unsafe { std::slice::from_raw_parts(kept.as_mut_ptr(), w * height as usize * 4) };
    let source = Picture::new(px, width, height);
    let carried = strength * scale;
    for_rows(&context, height, #[inline(always)] |begin, end| {
        for y in max(begin, y0)..min(end, y1) {
            // SAFETY: row y of the picture, this worker's alone.
            let out = unsafe { rows.floats(y, w * 4) };
            let down = (f64::from(y) + 0.5 - area.y) / scale;
            for x in x0..x1 {
                let (dx, dy) = warp_mesh::offset_at(&mesh, (f64::from(x) + 0.5 - area.x) / scale, down);
                if dx == 0.0 && dy == 0.0 {
                    continue;
                }
                let c = source.sample(f64::from(x) + 0.5 + f64::from(dx) * carried, f64::from(y) + 0.5 + f64::from(dy) * carried);
                out[x as usize * 4..x as usize * 4 + 4].copy_from_slice(&c);
            }
        }
    });
    0
}
unsafe extern "C" fn liquify_pressed(button: *const c_char, press: *const Press) -> i32 {
    if button.is_null() || press.is_null() {
        return 1;
    }
    let press = &*press;
    let Some(set_data) = press.set_data else { return 1 };
    if CStr::from_ptr(button) != c"clearWarp" {
        return 1;
    }
    set_data(press.host, LIQUIFY_MESH.as_ptr(), std::ptr::null(), 0);
    if let Some(message) = press.message {
        message(press.host, c"The warp is taken away: the picture is as it was.".as_ptr());
    }
    0
}
unsafe extern "C" fn liquify_describe(raw: *const Context, text: *mut c_char, capacity: i32) -> i32 {
    if text.is_null() || capacity <= 0 {
        return 0;
    }
    let most = Context::read(raw).and_then(|c| liquify_mesh(&c)).map_or(0.0, |m| warp_mesh::longest(&m));
    let line = if most > 0.0 {
        format!("Warped by up to {most:.0} px. The Warp Brush (Ctrl+B) paints more of it.")
    } else {
        "Nothing painted yet: take the Warp Brush (Ctrl+B) and paint over the layer.".to_string()
    };
    let length = line.len().min(capacity as usize - 1);
    std::ptr::copy_nonoverlapping(line.as_ptr(), text.cast::<u8>(), length);
    *text.add(length) = 0;
    length as i32
}
const fn kept(id: &CStr, label: &CStr, kind: u32) -> Parameter {
    let mut p = number(id, label, 0.0, 0.0, 0.0, 0.0, None, None);
    p.kind = kind;
    p.flags = WFX_PARAM_STILL;
    p
}
static LIQUIFY_PARAMETERS: Shared<[Parameter; 3]> = Shared([
    kept(c"mesh", c"Warp", WFX_DATA),
    number(c"strength", c"Strength", 0.0, 200.0, 100.0, 1.0, Some(c" %"), None),
    kept(c"clearWarp", c"Clear Warp", WFX_BUTTON),
]);
static LIQUIFY_HELP: Shared<[*const c_char; 3]> = Shared([
    std::ptr::null(),
    c"How much of the painted warp is laid over the picture: 0 none of it, 100 % as painted, more beyond; key it to warp the picture in and out".as_ptr(),
    c"Takes the whole warp away".as_ptr(),
]);
static SORT_PARAMETERS: Shared<[Parameter; 11]> = Shared([
    choice(c"direction", c"Direction", c"Across\nDown", 2, 0),
    choice(c"sortBy", c"Sort By", c"Brightness\nHue\nSaturation", 3, 0),
    number(c"lower", c"Lower Limit", 0.0, 100.0, 25.0, 1.0, Some(c" %"), None),
    number(c"upper", c"Upper Limit", 0.0, 100.0, 80.0, 1.0, Some(c" %"), None),
    toggle(c"outside", c"Sort Outside the Limits", false, None),
    number(c"length", c"Streak Length", 0.0, 10000.0, 0.0, 1.0, Some(c" px"), None),
    number(c"random", c"Randomness", 0.0, 100.0, 30.0, 1.0, Some(c" %"), None),
    toggle(c"reverse", c"Reverse Order", false, None),
    number(c"mix", c"Mix", 0.0, 100.0, 100.0, 1.0, Some(c" %"), None),
    toggle(c"flicker", c"Flicker", false, None),
    number(c"seed", c"Seed", 0.0, 100000.0, 1.0, 1.0, None, None),
]);
static SORT_HELP: Shared<[*const c_char; 11]> = Shared([
    c"Across sorts along each row, Down along each column".as_ptr(),
    c"What each run is put in order by: brightness, hue round the colour wheel, or how vivid it is".as_ptr(),
    c"Pixels darker than this stay where they are and break the runs".as_ptr(),
    c"Pixels brighter than this stay where they are and break the runs".as_ptr(),
    c"Sorts the pixels beyond the limits instead, and leaves those within them".as_ptr(),
    c"Cuts the runs into streaks no longer than this, in layer pixels; 0 lets a run go as far as it reaches".as_ptr(),
    c"How much shorter than Streak Length each streak may be cut".as_ptr(),
    c"Puts each run in order from its brightest (or the end of the hue wheel) down instead".as_ptr(),
    c"How much of the sorted picture is laid over the picture as it was".as_ptr(),
    c"Cuts the streaks anew on every frame".as_ptr(),
    c"Another number cuts the streaks another way".as_ptr(),
]);

// ---- Tunnel ------------------------------------------------------------------------
// The layer lining the walls of an endless tunnel, flown down: copies of it
// laid round the walls and on into the distance -- every other one mirrored,
// so their edges meet -- the far end lost in fog. Round, four- or six-sided,
// or a floor and a ceiling running to the horizon. Speed flies on by itself
// and Travel by hand; Twist winds the copies into a spiral and Spin turns the
// whole tunnel. Each pixel is the mean of four samples.
const TU_SPEED: usize = 1;
const TU_FOG: usize = 10;
const TU_FOG_COLOR: usize = 11;
const TU_MIRROR: usize = TU_FOG_COLOR + 4;
struct TunnelLook {
    shape: i32,
    along: f64,
    around: f64,
    twist: f64,
    cos_spin: f64,
    sin_spin: f64,
    cx: f64,
    cy: f64,
    radius: f64,
    copy_length: f64,
    fog: f64,
    fog_color: [f32; 4],
    mirror: bool,
}
fn tunnel_look(v: &[f32], context: &Context, area: Area) -> TunnelLook {
    let seconds = context.seconds;
    let shape = clamp(lround(value(v, 0, 0.0)), 0, 3);
    let along = f64::from(value(v, 2, 0.0)) + clamp(f64::from(value(v, TU_SPEED, 1.0)), -50.0, 50.0) * seconds;
    let around = f64::from(clamp(lround(value(v, 3, 4.0)), 1, 32));
    let twist = clamp(f64::from(value(v, 5, 0.0)), -3600.0, 3600.0) / 360.0;
    let spin = (clamp(f64::from(value(v, 6, 0.0)), -3600.0, 3600.0) * seconds % 360.0) * PI / 180.0;
    let cx = area.x + area.w * clamp(f64::from(value(v, 7, 50.0)), -100.0, 200.0) / 100.0;
    let cy = area.y + area.h * clamp(f64::from(value(v, 8, 50.0)), -100.0, 200.0) / 100.0;
    let radius = max(clamp(f64::from(value(v, 9, 100.0)), 5.0, 400.0) / 100.0 * min(area.w, area.h) * 0.5, 1e-3);
    // The way round the walls, in the tunnel's radii, shared out among the
    // copies, each as long down the tunnel as its picture's shape asks.
    let perimeter = if shape == 0 {
        2.0 * PI
    } else if shape == 2 {
        12.0 * (PI / 6.0).tan()
    } else {
        8.0
    };
    let copy_length = perimeter / around * (area.h / max(area.w, 1e-9)) * clamp(f64::from(value(v, 4, 100.0)), 10.0, 1000.0) / 100.0;
    let fog = clamp(f64::from(value(v, TU_FOG, 50.0)), 0.0, 100.0) / 400.0;
    let mut fog_color = [0.0f32; 4];
    for (c, out) in fog_color.iter_mut().enumerate() {
        *out = clamp(value(v, TU_FOG_COLOR + c, if c == 3 { 1.0 } else { 0.0 }), 0.0, 1.0);
    }
    TunnelLook {
        shape,
        along,
        around,
        twist,
        cos_spin: spin.cos(),
        sin_spin: spin.sin(),
        cx,
        cy,
        radius,
        copy_length,
        fog,
        fog_color,
        mirror: value(v, TU_MIRROR, 1.0) > 0.5,
    }
}
unsafe extern "C" fn tunnel_varies(v: *const f32, n: i32) -> i32 {
    let v = values(v, n);
    i32::from(value(v, TU_SPEED, 1.0) != 0.0 || value(v, 6, 0.0) != 0.0)
}
unsafe extern "C" fn tunnel_controls(v: *const f32, n: i32, parameter: i32) -> u32 {
    if parameter == TU_FOG_COLOR as i32 && !(value(values(v, n), TU_FOG, 50.0) > 0.0) {
        return WFX_CONTROL_DIMMED;
    }
    0
}
/// Where in the picture the walls seen at some places of a row are, and how
/// much of them the fog leaves. (Without a branch and without a call, so that
/// the processor works out several at a time.)
#[inline(always)]
fn tunnel_places<const SHAPE: i32>(k: &TunnelLook, area: Area, xs: &[f64; AT_ONCE], y: f64, us: &mut [f64; AT_ONCE], vs: &mut [f64; AT_ONCE], keep: &mut [f32; AT_ONCE]) {
    // A flat side: seen along the middle of the side nearest, and placed
    // along it as a flat wall is, by the tangent.
    let sides = if SHAPE == 1 { 4.0 } else { 6.0 };
    let (step, half_side) = (2.0 * PI / sides, (PI / sides).tan());
    let oy = y - k.cy;
    let (right, bottom) = (max(0.5, area.w - 0.5), max(0.5, area.h - 0.5));
    for i in 0..AT_ONCE {
        let ox = xs[i] - k.cx;
        let (dx, dy) = (ox * k.cos_spin + oy * k.sin_spin, -ox * k.sin_spin + oy * k.cos_spin);
        let (across, wall);
        if SHAPE == 3 {
            wall = dy.abs();
            across = dx / max(wall, 1e-3) / 8.0;
        } else {
            let r = (dx * dx + dy * dy).sqrt();
            let theta = quick::atan2(dy, dx);
            if SHAPE == 0 {
                wall = r;
                across = -theta / (2.0 * PI);
            } else {
                let nearest = (theta / step + 0.5).floor();
                let (sine, cosine) = quick::sin_cos(theta - nearest * step);
                wall = r * cosine;
                across = -(nearest + 0.5 * (sine / cosine) / half_side) / sides;
            }
        }
        let depth = k.radius / max(wall, 1e-3);
        let along = depth / k.copy_length + k.along;
        let around = (across + k.twist * along) * k.around;
        let (whole_u, whole_v) = (around.floor(), along.floor());
        let (fu, fv) = (around - whole_u, along - whole_v);
        let (odd_u, odd_v) = (whole_u - 2.0 * (whole_u * 0.5).floor() > 0.5, whole_v - 2.0 * (whole_v * 0.5).floor() > 0.5);
        let fu = if k.mirror & odd_u { 1.0 - fu } else { fu };
        let fv = if k.mirror & odd_v { 1.0 - fv } else { fv };
        us[i] = area.x + clamp(fu * area.w, 0.5, right);
        vs[i] = area.y + clamp((1.0 - fv) * area.h, 0.5, bottom);
        keep[i] = quick::exp(-k.fog * max(depth - 1.0, 0.0)) as f32;
    }
}
/// The tunnel at those places, premultiplied.
#[inline(always)]
fn tunnel_samples(k: &TunnelLook, area: Area, source: &Picture, xs: &[f64; AT_ONCE], y: f64, out: &mut [f32; AT_ONCE * 4]) {
    let (mut us, mut vs, mut keep) = ([0.0f64; AT_ONCE], [0.0f64; AT_ONCE], [0.0f32; AT_ONCE]);
    match k.shape {
        0 => tunnel_places::<0>(k, area, xs, y, &mut us, &mut vs, &mut keep),
        1 => tunnel_places::<1>(k, area, xs, y, &mut us, &mut vs, &mut keep),
        2 => tunnel_places::<2>(k, area, xs, y, &mut us, &mut vs, &mut keep),
        _ => tunnel_places::<3>(k, area, xs, y, &mut us, &mut vs, &mut keep),
    }
    source.sample_all(&us, &vs, out);
    let f = k.fog_color;
    let fog = [f[0] * f[3], f[1] * f[3], f[2] * f[3], f[3]];
    for (s, &keep) in out.as_chunks_mut::<4>().0.iter_mut().zip(&keep) {
        for c in 0..4 {
            s[c] = s[c] * keep + fog[c] * (1.0 - keep);
        }
    }
}
/// Four samples a pixel, on a turned grid, for the copies crowding into the
/// distance and the edges between them.
const FOUR_SAMPLES: [[f64; 2]; 4] = [[-0.125, -0.375], [0.375, -0.125], [0.125, 0.375], [-0.375, 0.125]];
/// Every pixel the mean of four samples of the picture as it came in.
/// `samples` makes those at `AT_ONCE` places of a row, one after another.
fn four_sampled<F: Fn(&Picture, &[f64; AT_ONCE], f64, &mut [f32; AT_ONCE * 4]) + Sync>(pixels: Pixels, width: i32, height: i32, context: &Context, samples: F) {
    let mut kept = copy_of(pixels, width, height, context);
    // SAFETY: copy_of's floats, `width` by `height` pixels of four.
    let px = unsafe { std::slice::from_raw_parts(kept.as_mut_ptr(), width as usize * height as usize * 4) };
    let source = Picture::new(px, width, height);
    each_row(pixels, width, height, context, #[inline(always)] |y, line| {
        let mut one = [0.0f32; AT_ONCE * 4];
        for (block, out) in line.chunks_mut(AT_ONCE * 4).enumerate() {
            let mut sum = [0.0f32; AT_ONCE * 4];
            for o in &FOUR_SAMPLES {
                let xs: [f64; AT_ONCE] = std::array::from_fn(|i| f64::from((block * AT_ONCE + i) as i32) + 0.5 + o[0]);
                samples(&source, &xs, f64::from(y) + 0.5 + o[1], &mut one);
                for (s, &v) in sum.iter_mut().zip(&one) {
                    *s += v;
                }
            }
            for (p, &s) in out.iter_mut().zip(&sum) {
                *p = s * 0.25;
            }
        }
    });
}
unsafe extern "C" fn tunnel_process(
    pixels: *mut c_void,
    width: i32,
    height: i32,
    stride: i32,
    v: *const f32,
    n: i32,
    raw: *const Context,
) -> i32 {
    let Some((v, context)) = begin(v, n, raw, width, height) else { return 1 };
    let area = box_of(&context, width, height);
    let k = tunnel_look(v, &context, area);
    four_sampled(Pixels::new(pixels, stride), width, height, &context, #[inline(always)] |source, xs, y, out| tunnel_samples(&k, area, source, xs, y, out));
    0
}

// ---- Infinite Zoom -----------------------------------------------------------------
// The layer holding a smaller copy of itself, which holds a smaller one again
// without end, and the view sinking into them for ever. Inner Size and the
// centre say where the copy sits, and Turn turns each copy against the one
// round it, winding the zoom into a spiral. On Top lays each copy over the
// picture; Through Clear Parts lays it behind. Four samples a pixel find the
// copies' edges; copies smaller than a pixel fade away rather than flicker.
const IZ_SPEED: usize = 3;
struct NestLook {
    log_k: f64,
    cx: f64,
    cy: f64,
    left: f64,
    right: f64,
    up: f64,
    down: f64,
    farthest: f64,
    scale: f64,
    cos_view: f64,
    sin_view: f64,
    /// The deepest copy still a pixel across.
    smallest: i32,
    /// On Top, the outermost copy round the layer drawn under it.
    largest: i32,
    behind: bool,
    /// Each copy from the largest to the smallest.
    copies: Vec<NestCopy>,
}
/// What is the same for every pixel a copy is seen in.
#[derive(Clone, Copy)]
struct NestCopy {
    /// How it is turned.
    cos: f64,
    sin: f64,
    /// How much larger the layer is than it, and its own size as it is seen.
    grow: f64,
    on_screen: f64,
    /// It fades as it comes down to a pixel.
    there: f64,
}
fn nest_look(v: &[f32], context: &Context, area: Area) -> NestLook {
    let log_k = (clamp(f64::from(value(v, 0, 50.0)), 5.0, 90.0) / 100.0).ln();
    let cx = area.x + area.w * clamp(f64::from(value(v, 1, 50.0)), 0.0, 100.0) / 100.0;
    let cy = area.y + area.h * clamp(f64::from(value(v, 2, 50.0)), 0.0, 100.0) / 100.0;
    let z = f64::from(value(v, 4, 0.0)) + clamp(f64::from(value(v, IZ_SPEED, 0.5)), -10.0, 10.0) * context.seconds;
    let f = z - z.floor();
    let turn = clamp(f64::from(value(v, 5, 0.0)), -180.0, 180.0) * PI / 180.0;
    let behind = lround(value(v, 6, 0.0)) == 1;
    let (left, right) = (cx - area.x, area.x + area.w - cx);
    let (up, down) = (cy - area.y, area.y + area.h - cy);
    let (ex, ey) = (max(left, right), max(up, down));
    let farthest = max(1e-6, (ex * ex + ey * ey).sqrt());
    let smallest = trunc_f64_i32(clamp((f + (0.5 / farthest).ln() / log_k).floor(), -1.0, 400.0));
    // The layer is itself a copy inside larger ones: On Top they lie under it,
    // filling what a turned view leaves bare at its corners.
    let largest = if behind { 0 } else { trunc_f64_i32(clamp((f + 1e6f64.ln() / log_k).ceil(), -32.0, 0.0)) };
    let copies = (largest..=smallest)
        .map(|m| {
            let t = (f64::from(m) * turn) % (2.0 * PI);
            let on_screen = ((f64::from(m) - f) * log_k).exp();
            NestCopy { cos: t.cos(), sin: t.sin(), grow: (-f64::from(m) * log_k).exp(), on_screen, there: clamp(farthest * on_screen - 0.5, 0.0, 1.0) }
        })
        .collect();
    NestLook {
        log_k,
        cx,
        cy,
        left,
        right,
        up,
        down,
        farthest,
        scale: (f * log_k).exp(),
        cos_view: (f * turn).cos(),
        sin_view: (f * turn).sin(),
        smallest,
        largest,
        behind,
        copies,
    }
}
unsafe extern "C" fn nest_varies(v: *const f32, n: i32) -> i32 {
    i32::from(value(values(v, n), IZ_SPEED, 0.5) != 0.0)
}
/// The nest at some places of a row, premultiplied: each place sunk f of the
/// way into the next copy, then each copy that can reach it, laid one under
/// the other.
#[inline(always)]
fn nest_samples(k: &NestLook, source: &Picture, xs: &[f64; AT_ONCE], y: f64, all: &mut [f32; AT_ONCE * 4]) {
    let (mut wx, mut wy, mut deepest) = ([0.0f64; AT_ONCE], [0.0f64; AT_ONCE], [0i32; AT_ONCE]);
    let margin = 0.75 * k.scale;
    let oy = y - k.cy;
    for i in 0..AT_ONCE {
        let ox = xs[i] - k.cx;
        wx[i] = (ox * k.cos_view - oy * k.sin_view) * k.scale;
        wy[i] = (ox * k.sin_view + oy * k.cos_view) * k.scale;
        // No copy whose farthest corner falls short of the point can hold it.
        let rho = (wx[i] * wx[i] + wy[i] * wy[i]).sqrt();
        let near = rho > margin;
        let reach = quick::ln(if near { (rho - margin) / k.farthest } else { 1.0 }) / k.log_k;
        let reach = clamp(reach.floor(), -400.0, 400.0);
        let reach = if near { reach } else { 400.0 };
        // SAFETY: held to -400 to 400, and no place is no number.
        deepest[i] = unsafe { reach.to_int_unchecked::<i32>() };
    }
    let (left, up) = (0.5 - k.left, 0.5 - k.up);
    let (right, down) = (max(left, k.right - 0.5), max(up, k.down - 0.5));
    for (i, out) in all.as_chunks_mut::<4>().0.iter_mut().enumerate() {
        *out = [0.0; 4];
        let count = min(k.smallest, deepest[i]) - k.largest + 1;
        for j in 0..count {
            let copy = &k.copies[if k.behind { j } else { count - 1 - j } as usize];
            let mx = (wx[i] * copy.cos + wy[i] * copy.sin) * copy.grow;
            let my = (-wx[i] * copy.sin + wy[i] * copy.cos) * copy.grow;
            let inside = min((if mx >= 0.0 { k.right } else { k.left }) - mx.abs(), (if my >= 0.0 { k.down } else { k.up }) - my.abs());
            let cover = clamp(0.5 + inside * copy.on_screen * 8.0, 0.0, 1.0) * copy.there;
            if !(cover > 0.0) {
                continue;
            }
            let s = source.sample(k.cx + clamp(mx, left, right), k.cy + clamp(my, up, down));
            let under = ((1.0 - f64::from(out[3])) * cover) as f32;
            for c in 0..4 {
                out[c] += s[c] * under;
            }
            if out[3] >= 0.9999 {
                break;
            }
        }
    }
}
unsafe extern "C" fn nest_process(
    pixels: *mut c_void,
    width: i32,
    height: i32,
    stride: i32,
    v: *const f32,
    n: i32,
    raw: *const Context,
) -> i32 {
    let Some((v, context)) = begin(v, n, raw, width, height) else { return 1 };
    let area = box_of(&context, width, height);
    let k = nest_look(v, &context, area);
    four_sampled(Pixels::new(pixels, stride), width, height, &context, #[inline(always)] |source, xs, y, out| nest_samples(&k, source, xs, y, out));
    0
}

// ---- Channel Blur ----------------------------------------------------------------
// Red, green, blue and the coverage each blurred by an amount of its own. A
// colour blurred further than the coverage takes the clear around the layer in
// as black: the colour fringes of a soft lens. A coverage blurred further than
// a colour feathers the layer, and what it spreads over takes the colour of the
// edge it came from. All four alike are a plain blur.
const CB_EDGES: usize = 4;
const CB_DIRECTION: usize = 5;
fn cb_size(v: &[f32], channel: usize) -> f32 {
    clamp(value(v, channel, if channel == 2 { 10.0 } else { 0.0 }), 0.0, 500.0)
}
/// A soft blur of `size` raster pixels as three boxes, each this far either way.
fn cb_radius(size: f64) -> i32 {
    let sigma = size * 0.5;
    if sigma <= 0.3 {
        return 0;
    }
    let ideal = (12.0 * sigma * sigma / 3.0 + 1.0).sqrt();
    max(1, trunc_f64_i32(((ideal - 1.0) * 0.5 + 0.5).floor()))
}
unsafe extern "C" fn channel_blur_inert(v: *const f32, n: i32) -> i32 {
    let v = values(v, n);
    i32::from(!(0..4).any(|c| cb_size(v, c) > 0.0))
}
/// Room for the widest of the four.
unsafe extern "C" fn channel_blur_reach(v: *const f32, n: i32, _scale: f64) -> f64 {
    let v = values(v, n);
    let widest = (0..4).fold(0.0f32, |most, c| max(most, cb_size(v, c)));
    if widest > 0.0 {
        ((1.5 * f64::from(widest) + 8.0) / 8.0).ceil() * 8.0
    } else {
        0.0
    }
}
/// Three boxes of `radius` along the rows and down the columns (or one of them)
/// of a w x h plane, in place. Beyond it lies nothing, or its own edge repeated.
fn cb_blur(plane: &mut [f32], w: i32, h: i32, radius: i32, repeat: bool, across: bool, down: bool, context: &Context) {
    if radius <= 0 || w <= 0 || h <= 0 {
        return;
    }
    let share = 1.0 / f64::from(2 * radius + 1);
    let width = w as usize;
    let at = Slots::new(plane);
    if across {
        for_rows(context, h, #[inline(always)] |begin, end| {
            let mut prefix = vec![0f64; width + 1];
            let mut line = vec![0f32; width];
            for y in begin..end {
                // SAFETY: row y of the plane, this worker's alone.
                let r = unsafe { std::slice::from_raw_parts_mut(at.at(y as usize * width), width) };
                for _ in 0..3 {
                    prefix[0] = 0.0;
                    for x in 0..width {
                        prefix[x + 1] = prefix[x] + f64::from(r[x]);
                    }
                    let first = if repeat { f64::from(r[0]) } else { 0.0 };
                    let last = if repeat { f64::from(r[width - 1]) } else { 0.0 };
                    for x in 0..w {
                        let (lo, hi) = (x - radius, x + radius);
                        let (a, b) = (max(lo, 0), min(hi, w - 1));
                        line[x as usize] = ((prefix[b as usize + 1] - prefix[a as usize] + first * f64::from(a - lo) + last * f64::from(hi - b)) * share) as f32;
                    }
                    r.copy_from_slice(&line);
                }
            }
        });
    }
    if down {
        // A band of columns at a time, its rows read in order.
        for_rows(context, w, #[inline(always)] |begin, end| {
            let span = (end - begin) as usize;
            let mut sums = vec![0f64; span];
            let mut column = vec![0f32; h as usize * span];
            let none = vec![0f32; span];
            for _ in 0..3 {
                for y in 0..h as usize {
                    // SAFETY: these columns of row y are this worker's alone.
                    unsafe { std::ptr::copy_nonoverlapping(at.at(y * width + begin as usize), column[y * span..].as_mut_ptr(), span) };
                }
                // A row of the copy, or what lies above or below it.
                let line = |y: i32| -> &[f32] {
                    if y < 0 {
                        return if repeat { &column[..span] } else { &none };
                    }
                    if y >= h {
                        return if repeat { &column[(h - 1) as usize * span..(h - 1) as usize * span + span] } else { &none };
                    }
                    &column[y as usize * span..y as usize * span + span]
                };
                sums.iter_mut().for_each(|s| *s = 0.0);
                for y in -radius..=radius {
                    for (s, &l) in sums.iter_mut().zip(line(y)) {
                        *s += f64::from(l);
                    }
                }
                for y in 0..h {
                    // SAFETY: as above.
                    let out = unsafe { std::slice::from_raw_parts_mut(at.at(y as usize * width + begin as usize), span) };
                    let (coming, gone) = (line(y + radius + 1), line(y - radius));
                    for c in 0..span {
                        out[c] = (sums[c] * share) as f32;
                        sums[c] += f64::from(coming[c]) - f64::from(gone[c]);
                    }
                }
            }
        });
    }
}
unsafe extern "C" fn channel_blur_process(
    pixels: *mut c_void,
    width: i32,
    height: i32,
    stride: i32,
    v: *const f32,
    n: i32,
    raw: *const Context,
) -> i32 {
    let Some((v, context)) = begin(v, n, raw, width, height) else { return 1 };
    if !(0..4).any(|c| cb_size(v, c) > 0.0) {
        return 0;
    }
    let scale = scale_of(&context);
    let mut radius = [0i32; 4];
    for (c, r) in radius.iter_mut().enumerate() {
        *r = cb_radius(f64::from(cb_size(v, c)) * scale);
    }
    if radius == [0; 4] {
        return 0;
    }
    let repeat = clamp(lround(value(v, CB_EDGES, 0.0)), 0, 1) == 1;
    let direction = clamp(lround(value(v, CB_DIRECTION, 0.0)), 0, 2);
    let (across, down) = (direction != 2, direction != 1);
    // What is blurred: the whole raster with nothing beyond it, or with Clamp the
    // layer's own box, its edge pixels carried on past it.
    let (mut x0, mut y0, mut x1, mut y1) = (0, 0, width, height);
    if repeat && context.box_width > 0.0 && context.box_height > 0.0 {
        x0 = trunc_f64_i32(clamp(context.box_x.floor(), 0.0, f64::from(width)));
        y0 = trunc_f64_i32(clamp(context.box_y.floor(), 0.0, f64::from(height)));
        x1 = trunc_f64_i32(clamp((context.box_x + context.box_width).ceil(), 0.0, f64::from(width)));
        y1 = trunc_f64_i32(clamp((context.box_y + context.box_height).ceil(), 0.0, f64::from(height)));
    }
    let (w, h) = (x1 - x0, y1 - y0);
    if w <= 0 || h <= 0 {
        return 0;
    }
    let count = w as usize * h as usize;
    let wide_w = w as usize;
    let spread = radius[3];
    // The planes, in one buffer: each colour that changes, the coverage as it
    // came and as it comes out, and -- for a colour blurred less than the
    // coverage -- that colour blurred as far as the coverage and the coverage
    // blurred as far as the colour.
    let used = [radius[0] > 0 || spread > 0, radius[1] > 0 || spread > 0, radius[2] > 0 || spread > 0];
    let fill = (0..3).any(|c| used[c] && radius[c] < spread);
    let planes = 1 + usize::from(spread > 0) + used.iter().filter(|&&u| u).count() + if fill { 2 } else { 0 };
    let mut kept = Scratch::new(count * planes);
    let mut rest: &mut [f32] = floats_of(&mut kept, count * planes);
    let mut take = |wanted: bool| -> &mut [f32] {
        let (first, others) = std::mem::take(&mut rest).split_at_mut(if wanted { count } else { 0 });
        rest = others;
        first
    };
    let mut colour = [take(used[0]), take(used[1]), take(used[2])];
    let alpha = take(true);
    let cover_own = take(spread > 0);
    let wide = take(fill);
    let own_cover_plane = take(fill);
    let rows = Pixels::new(pixels, stride);
    // In: the picture read once, a row at a time.
    {
        let colour_at: Vec<Option<Slots<f32>>> = colour.iter_mut().map(|p| if p.is_empty() { None } else { Some(Slots::new(p)) }).collect();
        let alpha_at = Slots::new(alpha);
        let cover_at = if spread > 0 { Some(Slots::new(cover_own)) } else { None };
        for_rows(&context, h, #[inline(always)] |begin, end| {
            for y in begin..end {
                // SAFETY: row y0 + y of the picture, from pixel x0, this worker's alone.
                let line = unsafe { std::slice::from_raw_parts(rows.row_ptr(y0 + y).add(x0 as usize * 4), wide_w * 4) };
                let at = y as usize * wide_w;
                for x in 0..wide_w {
                    // SAFETY: place at + x of each plane, in this worker's rows.
                    unsafe {
                        for (c, plane) in colour_at.iter().enumerate() {
                            if let Some(plane) = plane {
                                *plane.at(at + x) = line[x * 4 + c];
                            }
                        }
                        *alpha_at.at(at + x) = line[x * 4 + 3];
                        if let Some(cover) = &cover_at {
                            *cover.at(at + x) = line[x * 4 + 3];
                        }
                    }
                }
            }
        });
    }
    if spread > 0 {
        cb_blur(cover_own, w, h, spread, repeat, across, down, &context);
    }
    let alpha: &[f32] = alpha;
    let cover: &[f32] = if spread > 0 { cover_own } else { alpha };
    let mut own_cover_radius = -1;
    for c in 0..3 {
        if !used[c] {
            continue;
        }
        let own = &mut *colour[c];
        let r = radius[c];
        if r >= spread {
            // Spread at least as far as the coverage: what lies clear counts as black.
            cb_blur(own, w, h, r, repeat, across, down, &context);
            let own_at = Slots::new(own);
            for_rows(&context, h, #[inline(always)] |begin, end| {
                for i in begin as usize * wide_w..end as usize * wide_w {
                    // SAFETY: place i is in this worker's rows.
                    unsafe { *own_at.at(i) = clamp(*own_at.at(i), 0.0, clamp(cover[i], 0.0, 1.0)) };
                }
            });
            continue;
        }
        // Less spread than the coverage: the colour's own blur laid over the same
        // colour blurred as far as the coverage, which fills what the coverage
        // spreads over with the colour of the nearest edge.
        wide.copy_from_slice(own);
        cb_blur(wide, w, h, spread, repeat, across, down, &context);
        cb_blur(own, w, h, r, repeat, across, down, &context);
        if r > 0 && own_cover_radius != r {
            own_cover_plane.copy_from_slice(alpha);
            cb_blur(own_cover_plane, w, h, r, repeat, across, down, &context);
            own_cover_radius = r;
        }
        let own_cover: &[f32] = if r > 0 { own_cover_plane } else { alpha };
        let wide_plane: &[f32] = wide;
        let own_at = Slots::new(own);
        for_rows(&context, h, #[inline(always)] |begin, end| {
            for i in begin as usize * wide_w..end as usize * wide_w {
                // SAFETY: place i is in this worker's rows.
                let own = unsafe { &mut *own_at.at(i) };
                let a = clamp(cover[i], 0.0, 1.0);
                if !(a > 0.0) {
                    *own = 0.0;
                    continue;
                }
                let edge = clamp(wide_plane[i] / a, 0.0, 1.0);
                let straight = clamp(*own + (1.0 - clamp(own_cover[i], 0.0, 1.0)) * edge, 0.0, 1.0);
                *own = min(straight * a, a);
            }
        });
    }
    // Out: the colours that changed and the coverage, written once.
    let [red, green, blue] = colour;
    let colour: [&[f32]; 3] = [red, green, blue];
    for_rows(&context, h, #[inline(always)] |begin, end| {
        for y in begin..end {
            // SAFETY: row y0 + y of the picture, from pixel x0, this worker's alone.
            let line = unsafe { std::slice::from_raw_parts_mut(rows.row_ptr(y0 + y).add(x0 as usize * 4), wide_w * 4) };
            let at = y as usize * wide_w;
            for x in 0..wide_w {
                for c in 0..3 {
                    if used[c] {
                        line[x * 4 + c] = colour[c][at + x];
                    }
                }
                if spread > 0 {
                    line[x * 4 + 3] = clamp(cover[at + x], 0.0, 1.0);
                }
            }
        }
    });
    0
}
static TUNNEL_PARAMETERS: Shared<[Parameter; 13]> = Shared([
    choice(c"shape", c"Shape", c"Round\nSquare\nHexagon\nFloor & Ceiling", 4, 0),
    number(c"speed", c"Speed", -50.0, 50.0, 1.0, 0.05, Some(c" copies/s"), None),
    number(c"travel", c"Travel", -100000.0, 100000.0, 0.0, 0.01, Some(c" copies"), None),
    number(c"around", c"Copies Around", 1.0, 32.0, 4.0, 1.0, None, None),
    number(c"length", c"Copy Length", 10.0, 1000.0, 100.0, 1.0, Some(c" %"), None),
    number(c"twist", c"Twist", -3600.0, 3600.0, 0.0, 0.5, Some(c"°"), None),
    number(c"spin", c"Spin", -3600.0, 3600.0, 0.0, 1.0, Some(c"°/s"), None),
    number(c"x", c"Centre X", -100.0, 200.0, 50.0, 0.1, Some(c" %"), None),
    number(c"y", c"Centre Y", -100.0, 200.0, 50.0, 0.1, Some(c" %"), None),
    number(c"opening", c"Opening", 5.0, 400.0, 100.0, 1.0, Some(c" %"), None),
    number(c"fog", c"Fog", 0.0, 100.0, 50.0, 1.0, Some(c" %"), None),
    color(c"fogColor", c"Fog Colour", 0.0, 0.0, 0.0, 1.0),
    toggle(c"mirror", c"Mirror Copies", true, None),
]);
static TUNNEL_HELP: Shared<[*const c_char; 13]> = Shared([
    c"The tunnel's shape: a round pipe, a square or six-sided corridor, or a floor and a ceiling running to the horizon".as_ptr(),
    c"How many copies a second you fly past by yourself; below 0 you fly backwards, out of the tunnel".as_ptr(),
    c"Where you are along the tunnel, in copies. Key it to fly by hand".as_ptr(),
    c"How many times the layer goes round the walls (or across the floor and the ceiling)".as_ptr(),
    c"How long each copy runs down the tunnel against its width: 100% keeps the picture's own proportions".as_ptr(),
    c"How far each copy is turned round the tunnel against the one before it, winding the walls into a spiral".as_ptr(),
    c"Turns the whole tunnel round its far end, in degrees a second".as_ptr(),
    c"Where the far end of the tunnel is, across the layer".as_ptr(),
    c"Where the far end of the tunnel is, down the layer".as_ptr(),
    c"How wide the tunnel is against the layer: smaller looks down a narrower, longer tunnel".as_ptr(),
    c"How quickly the tunnel fades into the distance: 0 keeps it clear all the way to its crowded far end".as_ptr(),
    c"What the far end fades into; a clear colour fades the walls away to show what is behind the layer".as_ptr(),
    c"Mirrors every other copy, so each meets the next edge to edge with no seam".as_ptr(),
]);
const TUNNEL_SHADER: &str = concat!(
    motion_glsl!(),
    "vec4 tuSample(vec2 q,vec4 box,int shape,float along0,float aroundN,float twist,vec2 c,vec2 spin,float radius,",
    "float copyLength,float fog,vec4 fogColor,bool mirror){",
    "const float pi=3.14159265358979;vec2 o=q-c;",
    "float dx=o.x*spin.x+o.y*spin.y,dy=-o.x*spin.y+o.y*spin.x;float across=0.,wall=0.;",
    "if(shape==3){wall=abs(dy);across=dx/max(wall,1e-3)/8.;}",
    "else{float r=sqrt(dx*dx+dy*dy);float theta=r>0.?atan(dy,dx):0.;",
    "if(shape==0){wall=r;across=-theta/(2.*pi);}",
    "else{float sides=shape==1?4.:6.;float stp=2.*pi/sides;float nearest=floor(theta/stp+.5);",
    "float beta=theta-nearest*stp;wall=r*cos(beta);across=-(nearest+.5*tan(beta)/tan(pi/sides))/sides;}}",
    "float depth=radius/max(wall,1e-3);float along=depth/copyLength+along0;",
    "float around=(across+twist*along)*aroundN;float fu=around-floor(around),fv=along-floor(along);",
    "if(mirror){float i=floor(around),j=floor(along);if(i-2.*floor(i*.5)>.5)fu=1.-fu;if(j-2.*floor(j*.5)>.5)fv=1.-fv;}",
    "vec4 t=moSample(vec2(box.x+clamp(fu*box.z,.5,max(.5,box.z-.5)),box.y+clamp((1.-fv)*box.w,.5,max(.5,box.w-.5))));",
    "float keep=exp(-fog*max(depth-1.,0.));",
    "return t*keep+vec4(fogColor.rgb*fogColor.a,fogColor.a)*(1.-keep);}",
    "vec4 wavyEffect(vec4 v,vec2 p,vec2 s){",
    "const float pi=3.14159265358979;vec4 box=moBox(s);int shape=clamp(moWhole(values[0]),0,3);",
    "float along0=values[2]+clamp(values[1],-50.,50.)*wavySeconds;",
    "float aroundN=float(clamp(moWhole(values[3]),1,32));float twist=clamp(values[5],-3600.,3600.)/360.;",
    "float spinA=mod(clamp(values[6],-3600.,3600.)*wavySeconds,360.)*pi/180.;vec2 spin=vec2(cos(spinA),sin(spinA));",
    "vec2 c=vec2(box.x+box.z*clamp(values[7],-100.,200.)/100.,box.y+box.w*clamp(values[8],-100.,200.)/100.);",
    "float radius=max(clamp(values[9],5.,400.)/100.*min(box.z,box.w)*.5,1e-3);",
    "float perimeter=shape==0?2.*pi:shape==2?12.*tan(pi/6.):8.;",
    "float copyLength=perimeter/aroundN*(box.w/max(box.z,1e-9))*clamp(values[4],10.,1000.)/100.;",
    "float fog=clamp(values[10],0.,100.)/400.;vec4 fogColor=clamp(vec4(values[11],values[12],values[13],values[14]),0.,1.);",
    "bool mirror=values[15]>.5;",
    "vec4 sum=tuSample(p+vec2(-.125,-.375),box,shape,along0,aroundN,twist,c,spin,radius,copyLength,fog,fogColor,mirror)",
    "+tuSample(p+vec2(.375,-.125),box,shape,along0,aroundN,twist,c,spin,radius,copyLength,fog,fogColor,mirror)",
    "+tuSample(p+vec2(.125,.375),box,shape,along0,aroundN,twist,c,spin,radius,copyLength,fog,fogColor,mirror)",
    "+tuSample(p+vec2(-.375,.125),box,shape,along0,aroundN,twist,c,spin,radius,copyLength,fog,fogColor,mirror);",
    "return moStraight(sum*.25);}",
    "\0"
);
static NEST_PARAMETERS: Shared<[Parameter; 7]> = Shared([
    number(c"size", c"Inner Size", 5.0, 90.0, 50.0, 0.1, Some(c" %"), None),
    number(c"x", c"Inner Centre X", 0.0, 100.0, 50.0, 0.1, Some(c" %"), None),
    number(c"y", c"Inner Centre Y", 0.0, 100.0, 50.0, 0.1, Some(c" %"), None),
    number(c"speed", c"Speed", -10.0, 10.0, 0.5, 0.01, Some(c" copies/s"), None),
    number(c"zoom", c"Zoom", -10000.0, 10000.0, 0.0, 0.01, Some(c" copies"), None),
    number(c"turn", c"Turn", -180.0, 180.0, 0.0, 0.1, Some(c"°"), None),
    choice(c"mode", c"Inner Copy", c"On Top\nThrough Clear Parts", 2, 0),
]);
static NEST_HELP: Shared<[*const c_char; 7]> = Shared([
    c"How big the copy inside the layer is against the layer itself".as_ptr(),
    c"Where the copy sits across the layer, the point the zoom sinks towards. Line it up with a screen or a window in the picture".as_ptr(),
    c"Where the copy sits down the layer".as_ptr(),
    c"How many copies a second the view sinks through by itself; below 0 it pulls back out".as_ptr(),
    c"How far the view has sunk, in copies. Key it to zoom by hand: every whole copy looks the same".as_ptr(),
    c"How far each copy is turned against the one round it, winding the zoom into a spiral".as_ptr(),
    c"On Top lays each copy over the picture. Through Clear Parts lays it behind, seen through the picture's clear parts -- a window, a screen cut out".as_ptr(),
]);
const NEST_SHADER: &str = concat!(
    motion_glsl!(),
    "vec4 izSample(vec2 q,vec4 box,vec2 c,float logK,float f,float turn,float farthest,float scale,vec2 view,",
    "int smallest,int largest,bool behind){",
    "float left=c.x-box.x,right=box.x+box.z-c.x,up=c.y-box.y,down=box.y+box.w-c.y;vec2 o=q-c;",
    "vec2 w=vec2(o.x*view.x-o.y*view.y,o.x*view.y+o.y*view.x)*scale;",
    "float rho=sqrt(w.x*w.x+w.y*w.y),margin=.75*scale;int deepest=smallest;",
    "if(rho>margin)deepest=min(deepest,int(clamp(floor(log((rho-margin)/farthest)/logK),-400.,400.)));",
    "vec4 acc=vec4(0.);",
    "for(int j=0;j<=440;j++){if(j>deepest-largest)break;int m=behind?j:deepest-j;",
    "float t=mod(float(m)*turn,6.283185307179586);float ct=cos(t),st=sin(t);",
    "float grow=exp(-float(m)*logK),onScreen=exp((float(m)-f)*logK);",
    "float mx=(w.x*ct+w.y*st)*grow,my=(-w.x*st+w.y*ct)*grow;",
    "float inside=min((mx>=0.?right:left)-abs(mx),(my>=0.?down:up)-abs(my));",
    "float cover=clamp(.5+inside*onScreen*8.,0.,1.)*clamp(farthest*onScreen-.5,0.,1.);",
    "if(cover>0.){vec4 t4=moSample(vec2(c.x+clamp(mx,.5-left,max(.5-left,right-.5)),c.y+clamp(my,.5-up,max(.5-up,down-.5))));",
    "acc+=t4*((1.-acc.a)*cover);if(acc.a>=.9999)break;}}",
    "return acc;}",
    "vec4 wavyEffect(vec4 v,vec2 p,vec2 s){vec4 box=moBox(s);",
    "float logK=log(clamp(values[0],5.,90.)/100.);",
    "vec2 c=vec2(box.x+box.z*clamp(values[1],0.,100.)/100.,box.y+box.w*clamp(values[2],0.,100.)/100.);",
    "float z=values[4]+clamp(values[3],-10.,10.)*wavySeconds;float f=z-floor(z);",
    "float turn=clamp(values[5],-180.,180.)*3.14159265358979/180.;bool behind=moWhole(values[6])==1;",
    "float left=c.x-box.x,right=box.x+box.z-c.x,up=c.y-box.y,down=box.y+box.w-c.y;",
    "float ex=max(left,right),ey=max(up,down);float farthest=max(1e-6,sqrt(ex*ex+ey*ey));",
    "float scale=exp(f*logK);vec2 view=vec2(cos(f*turn),sin(f*turn));",
    "int smallest=int(clamp(floor(f+log(.5/farthest)/logK),-1.,400.));",
    "int largest=behind?0:int(clamp(ceil(f+log(1e6)/logK),-32.,0.));",
    "vec4 sum=izSample(p+vec2(-.125,-.375),box,c,logK,f,turn,farthest,scale,view,smallest,largest,behind)",
    "+izSample(p+vec2(.375,-.125),box,c,logK,f,turn,farthest,scale,view,smallest,largest,behind)",
    "+izSample(p+vec2(.125,.375),box,c,logK,f,turn,farthest,scale,view,smallest,largest,behind)",
    "+izSample(p+vec2(-.375,.125),box,c,logK,f,turn,farthest,scale,view,smallest,largest,behind);",
    "return moStraight(sum*.25);}",
    "\0"
);
static CHANNEL_BLUR_PARAMETERS: Shared<[Parameter; 6]> = Shared([
    number(c"red", c"Red Blur", 0.0, 500.0, 0.0, 0.5, Some(c" px"), None),
    number(c"green", c"Green Blur", 0.0, 500.0, 0.0, 0.5, Some(c" px"), None),
    number(c"blue", c"Blue Blur", 0.0, 500.0, 10.0, 0.5, Some(c" px"), None),
    number(c"alpha", c"Alpha Blur", 0.0, 500.0, 0.0, 0.5, Some(c" px"), None),
    choice(c"edges", c"Edges", c"Transparent\nClamp", 2, 0),
    choice(c"direction", c"Direction", c"Both Ways\nAcross\nDown", 3, 0),
]);
static CHANNEL_BLUR_HELP: Shared<[*const c_char; 6]> = Shared([
    c"How far the red is blurred, in layer pixels: further than the alpha, it fringes the edges".as_ptr(),
    c"How far the green is blurred, in layer pixels: further than the alpha, it fringes the edges".as_ptr(),
    c"How far the blue is blurred, in layer pixels: further than the alpha, it fringes the edges".as_ptr(),
    c"How far the coverage is blurred, in layer pixels: feathers the layer's edges, filled with the colours at them".as_ptr(),
    c"Transparent: the clear around the layer is blurred in, so a full-frame picture softens at its sides. Clamp: the layer's edge pixels carry on past it and its sides stay crisp".as_ptr(),
    c"Blur both ways, or only across or only down".as_ptr(),
]);

// ---- Honeycomb -------------------------------------------------------------------
// The picture laid in tiles -- hexagons, triangles, diamonds or bricks -- each
// one colour: the average of what it covers, or the colour at its middle; with
// gaps between them, a bevel lit from one side, each tile's brightness varied,
// and the tiles shrinking away one after another as a transition. Each tile's
// colour is worked out once, into a table; each pixel then reads its own tile
// and the tiles around it, every one covering the pixel as far as the pixel
// lies inside it. On the card the same in two rounds.
const HC_SIZE: usize = 1;
const HC_ANGLE: usize = 2;
const HC_CENTRE: usize = 3;
const HC_FROM: usize = HC_CENTRE + 2;
const HC_VARY: usize = 6;
const HC_SEED: usize = 7;
const HC_GAP: usize = 8;
const HC_GAP_COLOUR: usize = 9;
const HC_GAP_OPACITY: usize = HC_GAP_COLOUR + 4;
const HC_BEVEL: usize = 14;
const HC_LIGHT: usize = 15;
const HC_COMPLETION: usize = 16;
const HC_SPREAD: usize = 17;
/// A tile's edges: hexagons point up and down; triangles alternate (sub 0 and
/// 1); bricks are twice as wide as they are tall.
const fn honey_count(shape: usize) -> usize {
    match shape {
        0 => 6,
        1 => 3,
        _ => 4,
    }
}
/// The unit normal pointing out of edge `k` and how far it lies from the middle.
fn honey_edge(shape: usize, sub: usize, s: f32, k: usize) -> (f32, f32, f32) {
    const HEX_X: [f32; 6] = [1.0, -1.0, 0.5, -0.5, 0.5, -0.5];
    const HEX_Y: [f32; 6] = [0.0, 0.0, 0.866_025_4, -0.866_025_4, -0.866_025_4, 0.866_025_4];
    const TRI_X: [f32; 3] = [0.0, 0.866_025_4, -0.866_025_4];
    const TRI_Y: [f32; 3] = [-1.0, 0.5, 0.5];
    const DIAMOND_X: [f32; 4] = [0.707_106_78, -0.707_106_78, -0.707_106_78, 0.707_106_78];
    const DIAMOND_Y: [f32; 4] = [0.707_106_78, -0.707_106_78, 0.707_106_78, -0.707_106_78];
    const BRICK_X: [f32; 4] = [1.0, -1.0, 0.0, 0.0];
    const BRICK_Y: [f32; 4] = [0.0, 0.0, 1.0, -1.0];
    match shape {
        0 => (HEX_X[k], HEX_Y[k], s * 0.5),
        1 => {
            let g = if sub == 1 { -1.0 } else { 1.0 };
            (TRI_X[k] * g, TRI_Y[k] * g, s * 0.288_675_13)
        }
        2 => (DIAMOND_X[k], DIAMOND_Y[k], s * 0.353_553_39),
        _ => (BRICK_X[k], BRICK_Y[k], if k < 2 { s * 0.5 } else { s * 0.25 }),
    }
}
fn honey_least(shape: usize, s: f32) -> f32 {
    match shape {
        1 => s * 0.288_675_13,
        2 => s * 0.353_553_39,
        3 => s * 0.25,
        _ => s * 0.5,
    }
}
fn honey_corner(shape: usize, s: f32) -> f32 {
    match shape {
        2 => s * 0.5,
        3 => s * 0.559_016_99,
        _ => s * 0.577_350_27,
    }
}
/// Rounding down, for the lattice's numbers, which stay far inside an int.
#[inline(always)]
fn honey_floor(x: f32) -> f32 {
    let t = trunc_i32(x) as f32;
    if t > x {
        t - 1.0
    } else {
        t
    }
}
/// Where a point lies on the pattern's lattice, before rounding to a tile.
#[inline(always)]
fn honey_lattice<const S: usize>(inv: f32, ux: f32, uy: f32) -> (f32, f32) {
    if S == 0 {
        ((ux - uy * 0.577_350_27) * inv, uy * 1.154_700_5 * inv)
    } else if S == 1 {
        let gy = uy * 1.154_700_5 * inv;
        (ux * inv - gy * 0.5, gy)
    } else if S == 2 {
        ((ux + uy) * inv, (uy - ux) * inv)
    } else {
        (ux * inv, uy * 2.0 * inv)
    }
}
#[derive(Clone, Copy)]
struct HoneyTile {
    i: i32,
    j: i32,
    sub: i32,
}
#[inline(always)]
fn honey_cell<const S: usize>(inv: f32, ux: f32, uy: f32) -> HoneyTile {
    let (gx, gy) = honey_lattice::<S>(inv, ux, uy);
    let mut t = HoneyTile { i: 0, j: 0, sub: 0 };
    if S == 0 {
        let (q, z) = (gx, gy);
        let y = -q - z;
        let (mut rx, mut ry, mut rz) = (honey_floor(q + 0.5), honey_floor(y + 0.5), honey_floor(z + 0.5));
        let (dx, dy, dz) = ((rx - q).abs(), (ry - y).abs(), (rz - z).abs());
        if dx > dy && dx > dz {
            rx = -ry - rz;
        } else if dy > dz {
            ry = -rx - rz;
        } else {
            rz = -rx - ry;
        }
        let _ = ry;
        t.i = trunc_i32(rx);
        t.j = trunc_i32(rz);
    } else if S == 1 {
        let (fi, fj) = (honey_floor(gx), honey_floor(gy));
        t.i = trunc_i32(fi);
        t.j = trunc_i32(fj);
        t.sub = i32::from((gx - fi) + (gy - fj) >= 1.0);
    } else if S == 2 {
        t.i = trunc_i32(honey_floor(gx + 0.5));
        t.j = trunc_i32(honey_floor(gy + 0.5));
    } else {
        t.j = trunc_i32(honey_floor(gy + 0.5));
        t.i = trunc_i32(honey_floor(gx + if t.j & 1 != 0 { 0.0 } else { 0.5 }));
    }
    t
}
#[inline(always)]
fn honey_middle<const S: usize>(s: f32, t: &HoneyTile) -> (f32, f32) {
    let (i, j) = (t.i as f32, t.j as f32);
    if S == 0 {
        (s * (i + j * 0.5), s * 0.866_025_4 * j)
    } else if S == 1 {
        let hg = s * 0.866_025_4;
        let (vx, vy) = (i * s + j * s * 0.5, j * hg);
        if t.sub == 1 {
            (vx + s, vy + hg * 2.0 / 3.0)
        } else {
            (vx + s * 0.5, vy + hg / 3.0)
        }
    } else if S == 2 {
        let l = s * 0.707_106_78;
        let (a, b) = (i * l, j * l);
        ((a - b) * 0.707_106_78, (a + b) * 0.707_106_78)
    } else {
        (i * s + if t.j & 1 != 0 { s * 0.5 } else { 0.0 }, j * s * 0.5)
    }
}
struct Honey {
    shape: usize,
    subs: i32,
    rings: i32,
    s: f32,
    co: f32,
    si: f32,
    cx: f32,
    cy: f32,
    lx: f32,
    ly: f32,
    vary: f32,
    gap: f32,
    bevel: f32,
    completion: f32,
    spread: f32,
    /// Premultiplied.
    gap_colour: [f32; 4],
    seed: u32,
    /// Each tile's edges, sub by sub: the unit normals out and how far each
    /// lies from the middle.
    nx: [[f32; 6]; 2],
    ny: [[f32; 6]; 2],
    na: [[f32; 6]; 2],
    /// The table: the tiles from (i_min, j_min), `columns` by `rows`.
    i_min: i32,
    j_min: i32,
    columns: i32,
    rows: i32,
}
fn honey_from(v: &[f32], context: &Context, width: i32, height: i32) -> Honey {
    let shape = clamp(trunc_i32(value(v, 0, 0.0) + 0.5), 0, 3) as usize;
    let scale = if context.scale > 0.0 { context.scale as f32 } else { 1.0 };
    let s = max(2.0, clamp(value(v, HC_SIZE, 40.0), 2.0, 1000.0) * scale);
    let turn = ((f64::from(value(v, HC_ANGLE, 0.0)) % 360.0) * PI / 180.0) as f32;
    let area = box_of(context, width, height);
    let rings = if value(v, HC_FROM, 0.0) > 0.5 { 0 } else { clamp(trunc_i32((s * 0.33 + 0.5).floor()), 1, 12) };
    let opacity = clamp(value(v, HC_GAP_OPACITY, 100.0) / 100.0, 0.0, 1.0);
    let ga = clamp(value(v, HC_GAP_COLOUR + 3, 1.0), 0.0, 1.0);
    let mut gap_colour = [0.0f32; 4];
    for (k, out) in gap_colour.iter_mut().take(3).enumerate() {
        *out = clamp(value(v, HC_GAP_COLOUR + k, 0.0), 0.0, 1.0) * ga * opacity;
    }
    gap_colour[3] = ga * opacity;
    let light = ((f64::from(value(v, HC_LIGHT, -45.0)) % 360.0) * PI / 180.0) as f32;
    let (sx, sy) = (light.sin(), -light.cos());
    let (co, si) = (turn.cos(), turn.sin());
    let mut h = Honey {
        shape,
        subs: if shape == 1 { 2 } else { 1 },
        rings,
        s,
        co,
        si,
        cx: (area.x + area.w * f64::from(value(v, HC_CENTRE, 50.0)) / 100.0) as f32,
        cy: (area.y + area.h * f64::from(value(v, HC_CENTRE + 1, 50.0)) / 100.0) as f32,
        lx: co * sx + si * sy,
        ly: -si * sx + co * sy,
        vary: clamp(value(v, HC_VARY, 0.0) / 100.0, 0.0, 1.0),
        gap: clamp(value(v, HC_GAP, 0.0), 0.0, 500.0) * scale,
        bevel: max(0.0, value(v, HC_BEVEL, 0.0)) * scale,
        completion: clamp(value(v, HC_COMPLETION, 0.0) / 100.0, 0.0, 1.0),
        spread: clamp(value(v, HC_SPREAD, 60.0) / 100.0, 0.0, 1.0),
        gap_colour,
        seed: max(0.0, (value(v, HC_SEED, 0.0) + 0.5).floor()) as u32,
        nx: [[0.0; 6]; 2],
        ny: [[0.0; 6]; 2],
        na: [[0.0; 6]; 2],
        i_min: 0,
        j_min: 0,
        columns: 0,
        rows: 0,
    };
    for sub in 0..h.subs as usize {
        for k in 0..honey_count(shape) {
            let (nx, ny, na) = honey_edge(shape, sub, s, k);
            h.nx[sub][k] = nx;
            h.ny[sub][k] = ny;
            h.na[sub][k] = na;
        }
    }
    // Every tile the raster's corners reach, and three more each way.
    let (mut lo, mut hi) = ([1e30f32; 2], [-1e30f32; 2]);
    for k in 0..4 {
        let qx = if k == 1 || k == 3 { width as f32 } else { 0.0 } - h.cx;
        let qy = if k >= 2 { height as f32 } else { 0.0 } - h.cy;
        let (ux, uy) = (h.co * qx + h.si * qy, -h.si * qx + h.co * qy);
        let inv = 1.0 / h.s;
        let (gx, gy) = match shape {
            0 => honey_lattice::<0>(inv, ux, uy),
            1 => honey_lattice::<1>(inv, ux, uy),
            2 => honey_lattice::<2>(inv, ux, uy),
            _ => honey_lattice::<3>(inv, ux, uy),
        };
        lo = [min(lo[0], gx), min(lo[1], gy)];
        hi = [max(hi[0], gx), max(hi[1], gy)];
    }
    h.i_min = trunc_i32(lo[0].floor()).wrapping_sub(3);
    h.j_min = trunc_i32(lo[1].floor()).wrapping_sub(3);
    h.columns = trunc_i32(hi[0].floor()).wrapping_add(3).wrapping_sub(h.i_min).wrapping_add(1).wrapping_mul(h.subs);
    h.rows = trunc_i32(hi[1].floor()).wrapping_add(3).wrapping_sub(h.j_min).wrapping_add(1);
    h
}
/// How far (ox, oy) from a tile's middle lies inside it, the tile scaled by f:
/// negative outside.
#[inline(always)]
fn honey_depth<const S: usize>(h: &Honey, sub: i32, f: f32, ox: f32, oy: f32) -> f32 {
    let sub = sub as usize;
    let mut d = 1e30f32;
    for k in 0..honey_count(S) {
        d = min(d, f * h.na[sub][k] - (ox * h.nx[sub][k] + oy * h.ny[sub][k]));
    }
    d
}
/// How far a tile has shrunk away (1 whole, 0 gone).
fn honey_scale(h: &Honey, t: &HoneyTile) -> f32 {
    if h.completion <= 0.0 {
        return 1.0;
    }
    let delay = unit(hash(t.i as u32, t.j as u32, (t.sub as u32).wrapping_add(2), h.seed));
    let mut k = clamp((h.completion - delay * h.spread) / max(1.0 - h.spread, 0.001), 0.0, 1.0);
    k = k * k * (3.0 - 2.0 * k);
    1.0 - k
}
/// How much of a pixel (ox, oy) from a tile's middle the tile covers.
#[inline(always)]
fn honey_cover<const S: usize>(h: &Honey, sub: i32, f: f32, ox: f32, oy: f32) -> f32 {
    let d = honey_depth::<S>(h, sub, f, ox, oy) - h.gap * 0.5;
    let size = clamp((f * honey_least(S, h.s) - h.gap * 0.5) * 2.0, 0.0, 1.0);
    clamp(d + 0.5, 0.0, 1.0) * size
}
/// The bevel: each edge within its width lights or shades the tile as it faces
/// the light.
#[inline(always)]
fn honey_lit<const S: usize>(h: &Honey, sub: i32, f: f32, ox: f32, oy: f32, c: &mut [f32; 4]) {
    if h.bevel <= 0.0 || c[3] <= 0.0 {
        return;
    }
    let sub = sub as usize;
    let mut shade = 0.0f32;
    for k in 0..honey_count(S) {
        let (nx, ny) = (h.nx[sub][k], h.ny[sub][k]);
        let dk = f * h.na[sub][k] - h.gap * 0.5 - (ox * nx + oy * ny);
        shade += clamp(1.0 - dk / h.bevel, 0.0, 1.0) * (nx * h.lx + ny * h.ly);
    }
    shade = clamp(shade, -1.0, 1.0) * 0.6 * c[3];
    let alpha = c[3];
    for k in 0..3 {
        c[k] = clamp(c[k] + shade, 0.0, alpha);
    }
}
/// Bilinear, for a point the caller has found inside a picture two pixels or
/// more each way.
#[inline(always)]
fn honey_sample(px: &[f32], w: i32, h: i32, x: f32, y: f32) -> [f32; 4] {
    let (x, y) = (x - 0.5, y - 0.5);
    let (x0, y0) = (min(trunc_i32(x), w - 2), min(trunc_i32(y), h - 2));
    let (tx, ty) = (x - x0 as f32, y - y0 as f32);
    let a = (y0 as usize * w as usize + x0 as usize) * 4;
    let c = a + w as usize * 4;
    let (wa, wb, wc, wd) = ((1.0 - tx) * (1.0 - ty), tx * (1.0 - ty), (1.0 - tx) * ty, tx * ty);
    let (top, low) = (&px[a..a + 8], &px[c..c + 8]);
    let mut out = [0.0f32; 4];
    for k in 0..4 {
        out[k] = top[k] * wa + top[4 + k] * wb + low[k] * wc + low[4 + k] * wd;
    }
    out
}
/// A tile's colour (premultiplied): the average of the samples on a grid across
/// it that fall inside the tile and inside the picture.
#[inline(always)]
fn honey_colour<const S: usize>(h: &Honey, picture: &Picture, t: &HoneyTile) -> [f32; 4] {
    let (mx, my) = honey_middle::<S>(h.s, t);
    let (w, ht) = (picture.w, picture.h);
    let rings = h.rings;
    let corner = honey_corner(S, h.s);
    let step = 2.0 * corner / (2 * rings + 1) as f32;
    let mut sum = [0.0f32; 4];
    let mut count = 0.0f32;
    let (fw, fh) = (w as f32, ht as f32);
    let (x0, y0) = (h.cx + (h.co * mx - h.si * my), h.cy + (h.si * mx + h.co * my));
    let around = corner * 1.414_213_6;
    let fast = w >= 2 && ht >= 2;
    if x0 >= 0.5 - around && y0 >= 0.5 - around && x0 <= fw - 0.5 + around && y0 <= fh - 0.5 + around {
        for gj in -rings..=rings {
            for gi in -rings..=rings {
                let (ox, oy) = (gi as f32 * step, gj as f32 * step);
                if honey_depth::<S>(h, t.sub, 1.0, ox, oy) <= 0.0 {
                    continue;
                }
                let (ux, uy) = (mx + ox, my + oy);
                let (x, y) = (h.cx + (h.co * ux - h.si * uy), h.cy + (h.si * ux + h.co * uy));
                // Only where all four pixels it is read from are in the picture.
                if x < 0.5 || y < 0.5 || x > fw - 0.5 || y > fh - 0.5 {
                    continue;
                }
                let c = if fast { honey_sample(picture.px, w, ht, x, y) } else { picture.sample(f64::from(x), f64::from(y)) };
                for k in 0..4 {
                    sum[k] += c[k];
                }
                count += 1.0;
            }
        }
    }
    if count < 1.0 {
        // A tile whose samples all fall outside the picture takes the nearest colour in it.
        sum = picture.sample(f64::from(clamp(x0, 0.5, fw - 0.5)), f64::from(clamp(y0, 0.5, fh - 0.5)));
        count = 1.0;
    }
    let mut out = [0.0f32; 4];
    for k in 0..4 {
        out[k] = sum[k] / count;
    }
    if h.vary > 0.0 {
        let f = 1.0 + h.vary * (2.0 * unit(hash(t.i as u32, t.j as u32, t.sub as u32, h.seed)) - 1.0);
        let alpha = out[3];
        for k in 0..3 {
            out[k] = clamp(out[k] * f, 0.0, alpha);
        }
    }
    out
}
/// The pixels of row `y`: each its own tile's colour as far as the tile covers
/// it, and where it lies near an edge the tiles around it too.
#[inline(always)]
fn honey_row<const S: usize>(h: &Honey, table: &[f32], scales: &[f32], y: i32, p: &mut [f32]) {
    let subs = if S == 1 { 2 } else { 1 };
    let inv = 1.0 / h.s;
    let half_gap = h.gap * 0.5;
    let whole = clamp((honey_least(S, h.s) - half_gap) * 2.0, 0.0, 1.0);
    // A tile's place in the table, none off it.
    let slot = {
        #[inline(always)]
        |t: &HoneyTile| -> Option<usize> {
            let (x, y) = (t.i.wrapping_sub(h.i_min).wrapping_mul(subs).wrapping_add(t.sub), t.j.wrapping_sub(h.j_min));
            if x < 0 || y < 0 || x >= h.columns || y >= h.rows {
                None
            } else {
                Some(y as usize * h.columns as usize + x as usize)
            }
        }
    };
    let shrunk = {
        #[inline(always)]
        |t: &HoneyTile, at: Option<usize>| match at {
            _ if scales.is_empty() => 1.0,
            Some(at) => scales[at],
            None => honey_scale(h, t),
        }
    };
    let entry = {
        #[inline(always)]
        |at: usize| -> [f32; 4] { [table[at * 4], table[at * 4 + 1], table[at * 4 + 2], table[at * 4 + 3]] }
    };
    let dy = y as f32 + 0.5 - h.cy;
    for (x, o) in p.chunks_exact_mut(4).enumerate() {
        let dx = x as i32 as f32 + 0.5 - h.cx;
        let (ux, uy) = (h.co * dx + h.si * dy, -h.si * dx + h.co * dy);
        let own = honey_cell::<S>(inv, ux, uy);
        let (mx, my) = honey_middle::<S>(h.s, &own);
        let (ox, oy) = (ux - mx, uy - my);
        // How far inside its whole tile the pixel lies: the tiles around it
        // reach no deeper into it than half a pixel.
        let inside = honey_depth::<S>(h, own.sub, 1.0, ox, oy);
        let at = slot(&own);
        let f = shrunk(&own, at);
        let mine = if f == 1.0 { clamp(inside - half_gap + 0.5, 0.0, 1.0) * whole } else { honey_cover::<S>(h, own.sub, f, ox, oy) };
        if mine >= 1.0 && h.bevel <= 0.0 {
            if let Some(at) = at {
                o.copy_from_slice(&table[at * 4..at * 4 + 4]);
                continue;
            }
        }
        let mut acc = [0.0f32; 4];
        let mut total = 0.0f32;
        let mut add = {
            #[inline(always)]
            |t: &HoneyTile, place: Option<usize>, tf: f32, cover: f32, tx: f32, ty: f32| {
                if cover <= 0.0 {
                    return;
                }
                let mut c = place.map_or([0.0; 4], entry);
                honey_lit::<S>(h, t.sub, tf, tx, ty, &mut c);
                for k in 0..4 {
                    acc[k] += c[k] * cover;
                }
                total += cover;
            }
        };
        add(&own, at, f, mine, ox, oy);
        if mine < 1.0 && inside < 0.5 {
            let mut beside = {
                #[inline(always)]
                |di: i32, dj: i32, sb: i32| {
                    let t = HoneyTile { i: own.i.wrapping_add(di), j: own.j.wrapping_add(dj), sub: sb };
                    let (tmx, tmy) = honey_middle::<S>(h.s, &t);
                    let (tx, ty) = (ux - tmx, uy - tmy);
                    let place = slot(&t);
                    let tf = shrunk(&t, place);
                    add(&t, place, tf, honey_cover::<S>(h, sb, tf, tx, ty), tx, ty);
                }
            };
            if S == 0 {
                // A hexagon's six neighbours, in the order of the three by three
                // the card walks.
                beside(0, -1, 0);
                beside(1, -1, 0);
                beside(-1, 0, 0);
                beside(1, 0, 0);
                beside(-1, 1, 0);
                beside(0, 1, 0);
            } else {
                for dj in -1..=1 {
                    for di in -1..=1 {
                        for sb in 0..subs {
                            if di != 0 || dj != 0 || sb != own.sub {
                                beside(di, dj, sb);
                            }
                        }
                    }
                }
            }
        }
        if total > 1.0 {
            for a in &mut acc {
                *a /= total;
            }
            total = 1.0;
        }
        for k in 0..4 {
            o[k] = acc[k] + h.gap_colour[k] * (1.0 - total);
        }
    }
}
/// The table, then the pixels.
unsafe fn honey_run<const S: usize>(h: &Honey, pixels: *mut c_void, width: i32, height: i32, stride: i32, context: &Context) {
    let subs = if S == 1 { 2 } else { 1 };
    let tiles = h.columns as usize * h.rows as usize;
    let mut table = vec![0f32; tiles * 4];
    let mut scales = vec![0f32; if h.completion > 0.0 { tiles } else { 0 }];
    let rows = Pixels::new(pixels, stride);
    let line = width as usize * 4;
    {
        // The picture is only read while the table is made, so it is read
        // where it is unless its rows have room between them.
        let mut copy;
        let px: &[f32] = if stride as usize != width as usize * 16 {
            copy = copy_of(rows, width, height, context);
            std::slice::from_raw_parts(copy.as_mut_ptr(), line * height as usize)
        } else {
            std::slice::from_raw_parts(pixels as *const f32, line * height as usize)
        };
        let picture = Picture::new(px, width, height);
        let (table_at, scales_at) = (Slots::new(&mut table), Slots::new(&mut scales));
        let scaled = h.completion > 0.0;
        for_rows(context, tiles as i32, #[inline(always)] |begin, end| {
            for index in begin..end {
                let (r, c) = (index / h.columns, index % h.columns);
                let t = HoneyTile { i: h.i_min.wrapping_add(c / subs), j: h.j_min.wrapping_add(r), sub: c % subs };
                let colour = honey_colour::<S>(h, &picture, &t);
                // SAFETY: tile `index` is this worker's alone.
                unsafe {
                    for k in 0..4 {
                        *table_at.at(index as usize * 4 + k) = colour[k];
                    }
                    if scaled {
                        *scales_at.at(index as usize) = honey_scale(h, &t);
                    }
                }
            }
        });
    }
    each_row(rows, width, height, context, #[inline(always)] |y, p| honey_row::<S>(h, &table, &scales, y, p));
}
unsafe extern "C" fn honey_process(
    pixels: *mut c_void,
    width: i32,
    height: i32,
    stride: i32,
    v: *const f32,
    n: i32,
    raw: *const Context,
) -> i32 {
    let Some((v, context)) = begin(v, n, raw, width, height) else { return 1 };
    let h = honey_from(v, &context, width, height);
    if h.columns <= 0 || h.rows <= 0 || f64::from(h.columns) * f64::from(h.rows) > 16e6 {
        return 1;
    }
    match h.shape {
        0 => honey_run::<0>(&h, pixels, width, height, stride, &context),
        1 => honey_run::<1>(&h, pixels, width, height, stride, &context),
        2 => honey_run::<2>(&h, pixels, width, height, stride, &context),
        _ => honey_run::<3>(&h, pixels, width, height, stride, &context),
    }
    0
}
/// Past the layer itself, which it takes all of: across a tile. (One that the
/// picture's edge cuts takes its colour from what is left of it.)
unsafe extern "C" fn honey_reads(v: *const f32, n: i32, _scale: f64, _: *const Context) -> f64 {
    let v = values(v, n);
    2.0 * f64::from(honey_corner(clamp(trunc_i32(value(v, 0, 0.0) + 0.5), 0, 3) as usize, clamp(value(v, HC_SIZE, 40.0), 2.0, 1000.0)))
}
/// The card takes it when the table fits in the picture's top left.
unsafe extern "C" fn honey_shader_passes(v: *const f32, n: i32, raw: *const Context) -> i32 {
    let Some(context) = Context::read(raw) else { return 0 };
    if context.raster_width <= 0 || context.raster_height <= 0 {
        return 0;
    }
    let h = honey_from(values(v, n), &context, context.raster_width, context.raster_height);
    if h.columns > 0 && h.rows > 0 && h.columns <= context.raster_width && h.rows <= context.raster_height {
        2
    } else {
        0
    }
}
static HONEY_PARAMETERS: Shared<[Parameter; 20]> = Shared([
    choice(c"shape", c"Shape", c"Hexagons\nTriangles\nDiamonds\nBricks", 4, 0),
    number(c"size", c"Tile Size", 2.0, 1000.0, 40.0, 1.0, Some(c" px"), None),
    angle(c"angle", c"Angle", 0.0, None),
    point(c"center", c"Center", 50.0, 50.0, None),
    choice(c"from", c"Color From", c"Whole Tile\nTile Middle", 2, 0),
    number(c"vary", c"Vary Brightness", 0.0, 100.0, 0.0, 1.0, Some(c" %"), None),
    number(c"seed", c"Seed", 0.0, 100000.0, 0.0, 1.0, None, None),
    group(c"Gaps", false),
    number(c"gap", c"Gap Width", 0.0, 100.0, 0.0, 0.5, Some(c" px"), None),
    color(c"gapColor", c"Gap Color", 0.0, 0.0, 0.0, 1.0),
    number(c"gapOpacity", c"Gap Opacity", 0.0, 100.0, 100.0, 1.0, Some(c" %"), None),
    group_end(),
    group(c"Bevel", false),
    number(c"bevel", c"Bevel Width", 0.0, 100.0, 0.0, 0.5, Some(c" px"), None),
    angle(c"light", c"Light Direction", -45.0, None),
    group_end(),
    group(c"Transition", false),
    number(c"completion", c"Completion", 0.0, 100.0, 0.0, 0.5, Some(c" %"), None),
    number(c"spread", c"Spread", 0.0, 100.0, 60.0, 1.0, Some(c" %"), None),
    group_end(),
]);
static HONEY_HELP: Shared<[*const c_char; 20]> = Shared([
    c"The tiles' shape: hexagons, triangles, diamonds or bricks".as_ptr(),
    c"How big each tile is, in pixels across".as_ptr(),
    c"Turns the whole pattern".as_ptr(),
    c"Where the pattern is laid from: a tile sits here, and keying Tile Size grows the pattern out from it".as_ptr(),
    c"Each tile's colour: the average of what it covers, or the colour at its middle".as_ptr(),
    c"Makes each tile a little lighter or darker than the one beside it".as_ptr(),
    c"Another Seed, other tiles lighter and darker and another order in the Transition".as_ptr(),
    c"Lines between the tiles".as_ptr(),
    c"How wide the lines between the tiles are".as_ptr(),
    c"The colour of the lines between the tiles, and of where tiles have shrunk away".as_ptr(),
    c"How much of the gap colour shows; at 0 the gaps are clear".as_ptr(),
    std::ptr::null(),
    c"Tiles raised, lit from one side".as_ptr(),
    c"How far in from each tile's edge the bevel runs".as_ptr(),
    c"Where the light on the bevels comes from".as_ptr(),
    std::ptr::null(),
    c"Tiles shrinking away one after another".as_ptr(),
    c"How far the tiles have shrunk away: at 100% all are gone".as_ptr(),
    c"How far apart the tiles take their turns: at 0 all shrink together".as_ptr(),
    std::ptr::null(),
]);
const HONEY_SHADER: &str = concat!(
    motion_glsl!(),
    "int hcCount(int sh){return sh==0?6:sh==1?3:4;}",
    "void hcEdge(int sh,int sb,float ts,int k,out vec2 n,out float a){",
    "if(sh==0){float h=.86602540;n=k==0?vec2(1.,0.):k==1?vec2(-1.,0.):k==2?vec2(.5,h):k==3?vec2(-.5,-h):k==4?vec2(.5,-h):vec2(-.5,h);a=ts*.5;}",
    "else if(sh==1){float g=sb==1?-1.:1.;n=(k==0?vec2(0.,-1.):k==1?vec2(.86602540,.5):vec2(-.86602540,.5))*g;a=ts*.28867513;}",
    "else if(sh==2){float r=.70710678;n=k==0?vec2(r,r):k==1?vec2(-r,-r):k==2?vec2(-r,r):vec2(r,-r);a=ts*.35355339;}",
    "else{n=k==0?vec2(1.,0.):k==1?vec2(-1.,0.):k==2?vec2(0.,1.):vec2(0.,-1.);a=k<2?ts*.5:ts*.25;}}",
    "float hcDepth(int sh,int sb,float ts,float f,vec2 o){float d=1e30;int m=hcCount(sh);",
    "for(int k=0;k<m;++k){vec2 n;float a;hcEdge(sh,sb,ts,k,n,a);d=min(d,f*a-(o.x*n.x+o.y*n.y));}return d;}",
    "float hcLeast(int sh,float ts){return sh==1?ts*.28867513:sh==2?ts*.35355339:sh==3?ts*.25:ts*.5;}",
    "float hcCorner(int sh,float ts){return sh==2?ts*.5:sh==3?ts*.55901699:ts*.57735027;}",
    "vec2 hcLattice(int sh,float ts,vec2 u){float inv=1./ts;",
    "if(sh==0)return vec2((u.x-u.y*.57735027)*inv,u.y*1.1547005*inv);",
    "if(sh==1){float gy=u.y*1.1547005*inv;return vec2(u.x*inv-gy*.5,gy);}",
    "if(sh==2)return vec2((u.x+u.y)*inv,(u.y-u.x)*inv);",
    "return vec2(u.x*inv,u.y*2.*inv);}",
    "ivec3 hcCell(int sh,float ts,vec2 u){vec2 g=hcLattice(sh,ts,u);",
    "if(sh==0){float q=g.x,z=g.y,y=-q-z;float rx=floor(q+.5),ry=floor(y+.5),rz=floor(z+.5);",
    "float dx=abs(rx-q),dy=abs(ry-y),dz=abs(rz-z);if(dx>dy&&dx>dz)rx=-ry-rz;else if(dy>dz)ry=-rx-rz;else rz=-rx-ry;",
    "return ivec3(int(rx),int(rz),0);}",
    "if(sh==1){float fi=floor(g.x),fj=floor(g.y);return ivec3(int(fi),int(fj),(g.x-fi)+(g.y-fj)>=1.?1:0);}",
    "if(sh==2)return ivec3(int(floor(g.x+.5)),int(floor(g.y+.5)),0);",
    "int j=int(floor(g.y+.5));return ivec3(int(floor(g.x+((j&1)!=0?0.:.5))),j,0);}",
    "vec2 hcMiddle(int sh,float ts,ivec3 c){float i=float(c.x),j=float(c.y);",
    "if(sh==0)return vec2(ts*(i+j*.5),ts*.86602540*j);",
    "if(sh==1){float hg=ts*.86602540;vec2 w=vec2(i*ts+j*ts*.5,j*hg);",
    "return c.z==1?vec2(w.x+ts,w.y+hg*2./3.):vec2(w.x+ts*.5,w.y+hg/3.);}",
    "if(sh==2){float l=ts*.70710678;float a=i*l,b=j*l;return vec2((a-b)*.70710678,(a+b)*.70710678);}",
    "return vec2(i*ts+((c.y&1)!=0?ts*.5:0.),j*ts*.5);}",
    "ivec4 hcRange(int sh,float ts,vec2 cen,float co,float si,vec2 size){vec2 lo=vec2(1e30),hi=vec2(-1e30);",
    "for(int k=0;k<4;++k){vec2 q=vec2(k==1||k==3?size.x:0.,k>=2?size.y:0.)-cen;",
    "vec2 g=hcLattice(sh,ts,vec2(co*q.x+si*q.y,-si*q.x+co*q.y));lo=min(lo,g);hi=max(hi,g);}",
    "int i0=int(floor(lo.x))-3,j0=int(floor(lo.y))-3;",
    "return ivec4(i0,j0,(int(floor(hi.x))+3-i0+1)*(sh==1?2:1),int(floor(hi.y))+3-j0+1);}",
    "float hcScale(ivec3 c,uint seed,float comp,float spr){if(comp<=0.)return 1.;",
    "float dl=moUnit(moHash(uint(c.x),uint(c.y),uint(c.z)+2u,seed));",
    "float t=clamp((comp-dl*spr)/max(1.-spr,.001),0.,1.);t=t*t*(3.-2.*t);return 1.-t;}",
    "float hcCover(int sh,int sb,float ts,float f,float gap,vec2 o){float d=hcDepth(sh,sb,ts,f,o)-gap*.5;",
    "float w=clamp((f*hcLeast(sh,ts)-gap*.5)*2.,0.,1.);return clamp(d+.5,0.,1.)*w;}",
    "vec4 hcLit(vec4 c,int sh,int sb,float ts,float f,float gap,float bev,vec2 L,vec2 o){",
    "if(bev<=0.||c.a<=0.)return c;float sd=0.;int m=hcCount(sh);",
    "for(int k=0;k<m;++k){vec2 n;float a;hcEdge(sh,sb,ts,k,n,a);float dk=f*a-gap*.5-(o.x*n.x+o.y*n.y);",
    "sd+=clamp(1.-dk/bev,0.,1.)*(n.x*L.x+n.y*L.y);}",
    "sd=clamp(sd,-1.,1.)*.6*c.a;return vec4(clamp(c.rgb+vec3(sd),vec3(0.),vec3(c.a)),c.a);}",
    "vec4 hcAverage(int sh,float ts,ivec3 c,vec2 cen,float co,float si,vec2 size,int rings){",
    "vec2 m=hcMiddle(sh,ts,c);float cr=hcCorner(sh,ts);float st=2.*cr/float(2*rings+1);vec4 sum=vec4(0.);float count=0.;",
    "vec2 q0=vec2(cen.x+(co*m.x-si*m.y),cen.y+(si*m.x+co*m.y));float rr=cr*1.4142136;",
    "if(q0.x>=.5-rr&&q0.y>=.5-rr&&q0.x<=size.x-.5+rr&&q0.y<=size.y-.5+rr){",
    "for(int gj=-rings;gj<=rings;++gj)for(int gi=-rings;gi<=rings;++gi){",
    "vec2 o=vec2(float(gi)*st,float(gj)*st);if(hcDepth(sh,c.z,ts,1.,o)<=0.)continue;",
    "vec2 u=m+o;vec2 q=vec2(cen.x+(co*u.x-si*u.y),cen.y+(si*u.x+co*u.y));",
    "if(q.x<.5||q.y<.5||q.x>size.x-.5||q.y>size.y-.5)continue;sum+=moMany(q);count+=1.;}}",
    "if(count<1.){vec2 q=vec2(clamp(q0.x,.5,size.x-.5),clamp(q0.y,.5,size.y-.5));",
    "sum=moSample(q);count=1.;}",
    "return sum/count;}",
    "vec4 hcTile(ivec4 r,int subs,ivec3 c){int x=(c.x-r.x)*subs+c.z,y=c.y-r.y;",
    "if(x<0||y<0||x>=r.z||y>=r.w)return vec4(0.);return moTexel(x,y);}",
    "vec4 wavyEffect(vec4 v,vec2 p,vec2 s){",
    "int sh=clamp(int(values[0]+.5),0,3);float sc=wavyScale>0.?wavyScale:1.;",
    "float ts=max(2.,clamp(values[1],2.,1000.)*sc);",
    "float turn=mod(values[2],360.)*.017453293;float co=cos(turn),si=sin(turn);",
    "vec4 b=moBox(s);vec2 cen=vec2(b.x+b.z*values[3]/100.,b.y+b.w*values[4]/100.);",
    "ivec4 r=hcRange(sh,ts,cen,co,si,s);int subs=sh==1?2:1;uint seed=uint(max(0.,floor(values[7]+.5)));",
    "if(wavyPass==0){ivec2 at=ivec2(p);if(at.x>=r.z||at.y>=r.w)return vec4(0.);",
    "ivec3 c=ivec3(r.x+at.x/subs,r.y+at.y,at.x-(at.x/subs)*subs);",
    "int rings=values[5]>.5?0:clamp(int(floor(ts*.33+.5)),1,12);",
    "vec4 a=hcAverage(sh,ts,c,cen,co,si,s,rings);float vary=clamp(values[6]/100.,0.,1.);",
    "if(vary>0.){float f=1.+vary*(2.*moUnit(moHash(uint(c.x),uint(c.y),uint(c.z),seed))-1.);",
    "a.rgb=clamp(a.rgb*f,vec3(0.),vec3(a.a));}",
    "return moStraight(a);}",
    "float gap=clamp(values[8],0.,500.)*sc,bev=max(0.,values[14])*sc;",
    "float ga=clamp(values[12],0.,1.)*clamp(values[13]/100.,0.,1.);",
    "vec4 gc=vec4(clamp(values[9],0.,1.)*ga,clamp(values[10],0.,1.)*ga,clamp(values[11],0.,1.)*ga,ga);",
    "float la=mod(values[15],360.)*.017453293;float sx=sin(la),sy=-cos(la);vec2 L=vec2(co*sx+si*sy,-si*sx+co*sy);",
    "float comp=clamp(values[16]/100.,0.,1.),spr=clamp(values[17]/100.,0.,1.);",
    "vec2 d=p-cen;vec2 u=vec2(co*d.x+si*d.y,-si*d.x+co*d.y);",
    "ivec3 c=hcCell(sh,ts,u);vec2 o=u-hcMiddle(sh,ts,c);",
    "float f=hcScale(c,seed,comp,spr),cov=hcCover(sh,c.z,ts,f,gap,o);vec4 acc=vec4(0.);float total=0.;",
    "if(cov>0.){acc+=hcLit(hcTile(r,subs,c),sh,c.z,ts,f,gap,bev,L,o)*cov;total+=cov;}",
    "if(cov<1.&&hcDepth(sh,c.z,ts,1.,o)<.5){",
    "for(int dj=-1;dj<=1;++dj)for(int di=-1;di<=1;++di)for(int sb=0;sb<subs;++sb){",
    "if(di==0&&dj==0&&sb==c.z)continue;ivec3 nb=ivec3(c.x+di,c.y+dj,sb);vec2 on=u-hcMiddle(sh,ts,nb);",
    "float fn=hcScale(nb,seed,comp,spr),cn=hcCover(sh,sb,ts,fn,gap,on);if(cn<=0.)continue;",
    "acc+=hcLit(hcTile(r,subs,nb),sh,sb,ts,fn,gap,bev,L,on)*cn;total+=cn;}}",
    "if(total>1.){acc/=total;total=1.;}",
    "return moStraight(acc+gc*(1.-total));}",
    "\0"
);

// ---- Motion measured on a pyramid -----------------------------------------------------
// Shared by Datamosh, Steady Footage and Rolling Shutter Fix.
/// Where motion is measured: from pyramid level `first` up to `levels`, as
/// coarse as the largest move needs; `coarsest` the search there.
#[derive(Clone, Copy)]
struct MoshLevels {
    first: i32,
    levels: i32,
    coarsest: i32,
}
/// The levels from the first no wider than 1024 points, so that a frame takes
/// a few milliseconds whatever its size.
fn steady_levels(width: i32, height: i32, reach: f64) -> MoshLevels {
    let mut m = MoshLevels { first: 0, levels: 0, coarsest: 1 };
    while m.levels < 6 && f64::from(8 << m.levels) < reach && (min(width, height) >> (m.levels + 1)) >= 2 * MOTION_GRID {
        m.levels += 1;
    }
    while m.first < m.levels && (width >> m.first) > 1024 {
        m.first += 1;
    }
    m.coarsest = if m.levels > m.first { 8 } else { clamp(trunc_f64_i32((reach / f64::from(1 << m.first)).ceil()), 1, 8) };
    m
}
/// A premultiplied picture's lightness from level `first` on: each point of
/// that level the mean of the square of pixels under it, then halvings up to
/// `levels`. The levels below `first` are left empty.
fn mosh_lights(px: &[f32], width: i32, height: i32, m: &MoshLevels, context: &Context) -> Vec<LightPlane> {
    let mut out: Vec<LightPlane> = (0..=m.levels).map(|_| LightPlane { w: 0, h: 0, v: Vec::new() }).collect();
    let step = 1 << m.first;
    let tw = max(1, (width + step - 1) / step);
    let th = max(1, (height + step - 1) / step);
    let mut top = vec![0f32; tw as usize * th as usize];
    let share = 1.0 / (step * step) as f32;
    {
        let at = Slots::new(&mut top);
        let w = width as usize;
        for_rows(context, th, #[inline(always)] |begin, end| {
            for y in begin..end {
                for x in 0..tw {
                    let mut sum = 0.0f32;
                    for j in 0..step {
                        let line = &px[min(y * step + j, height - 1) as usize * w * 4..];
                        for i in 0..step {
                            let from = min(x * step + i, width - 1) as usize * 4;
                            let q = &line[from..from + 4];
                            sum += 0.2126 * q[0] + 0.7152 * q[1] + 0.0722 * q[2] + 0.25 * q[3];
                        }
                    }
                    // SAFETY: row y is this worker's alone.
                    unsafe { *at.at(y as usize * tw as usize + x as usize) = sum * share };
                }
            }
        });
    }
    out[m.first as usize] = LightPlane { w: tw, h: th, v: top };
    for level in m.first + 1..=m.levels {
        let finer = &out[level as usize - 1];
        let (hw, hh) = (max(1, (finer.w + 1) / 2), max(1, (finer.h + 1) / 2));
        let mut half = vec![0f32; hw as usize * hh as usize];
        {
            let at = Slots::new(&mut half);
            for_rows(context, hh, #[inline(always)] |begin, end| {
                for y in begin..end {
                    for x in 0..hw {
                        let v = 0.25 * (finer.at(2 * x, 2 * y) + finer.at(2 * x + 1, 2 * y) + finer.at(2 * x, 2 * y + 1) + finer.at(2 * x + 1, 2 * y + 1));
                        // SAFETY: row y is this worker's alone.
                        unsafe { *at.at(y as usize * hw as usize + x as usize) = v };
                    }
                }
            });
        }
        out[level as usize] = LightPlane { w: hw, h: hh, v: half };
    }
    out
}
/// How the picture moves from `before` to `now` (their lights): for each block
/// of `now`, where it lies in `before`, in pixels of level `first`.
fn mosh_motion(now: &[LightPlane], before: &[LightPlane], m: &MoshLevels, context: &Context) -> MotionField {
    let mut field: Option<MotionField> = None;
    for level in (m.first..=m.levels).rev() {
        let finer = match_blocks(
            &now[level as usize],
            &before[level as usize],
            if level == m.levels { None } else { field.as_ref() },
            if level == m.levels { m.coarsest } else { 2 },
            level == m.first,
            context,
        );
        field = Some(finer);
    }
    field.unwrap_or_default()
}

// ---- Rolling Shutter Fix ---------------------------------------------------------------
// Footage from a camera that reads its picture a row at a time leans when the
// camera pans and wobbles like jelly when it shakes. Rolling Shutter Fix finds
// how the picture moves, from the frame before to the frame after, and takes
// each row back to where it was when the middle row was read. Strip by Strip
// takes one motion for each strip the camera reads at once; Block by Block each
// block's own. Rows are read from between the pixels with Catmull-Rom weights,
// held within the four pixels round the point so an edge does not ring.
const RS_SCAN: usize = 0;
fn shutter_fix_is_inert(v: &[f32]) -> bool {
    !(clamp(value(v, RS_SCAN, 50.0), 0.0, 100.0) > 0.0)
}
unsafe extern "C" fn shutter_fix_inert(v: *const f32, n: i32) -> i32 {
    i32::from(shutter_fix_is_inert(values(v, n)))
}
unsafe extern "C" fn shutter_fix_varies(v: *const f32, n: i32) -> i32 {
    i32::from(!shutter_fix_is_inert(values(v, n)))
}
/// Catmull-Rom weights for a point `t` (0..1) of the way from the second tap to
/// the third.
fn shutter_fix_weights(t: f64) -> [f32; 4] {
    let (t2, t3) = (t * t, t * t * t);
    [
        (-0.5 * t3 + t2 - 0.5 * t) as f32,
        (1.5 * t3 - 2.5 * t2 + 1.0) as f32,
        (-1.5 * t3 + 2.0 * t2 + 0.5 * t) as f32,
        (0.5 * t3 - 0.5 * t2) as f32,
    ]
}
unsafe extern "C" fn shutter_fix_process(
    pixels: *mut c_void,
    width: i32,
    height: i32,
    stride: i32,
    v: *const f32,
    n: i32,
    raw: *const Context,
) -> i32 {
    let Some(context) = Context::read(raw) else { return 1 };
    if context.depth != 32 {
        return 1;
    }
    let v = values(v, n);
    if shutter_fix_is_inert(v) || width < 16 || height < 16 {
        return 0;
    }
    let scan = clamp(f64::from(value(v, RS_SCAN, 50.0)), 0.0, 100.0) / 100.0;
    let direction = clamp(lround(value(v, 1, 0.0)), 0, 3);
    let per_block = lround(value(v, 2, 0.0)) == 1;
    let clear_edges = value(v, 3, 0.0) > 0.5;
    let count = width as usize * height as usize;
    let rows = Pixels::new(pixels, stride);
    let (mut own, mut before, mut after) = (Scratch::new(count * 4), Scratch::new(count * 4), Scratch::new(count * 4));
    let own = floats_of(&mut own, count * 4);
    copy_in(rows, width, height, own);
    let before = floats_of(&mut before, count * 4);
    let after = floats_of(&mut after, count * 4);
    let has_before = moment_picture(raw, &context, -1.0, before, width);
    let has_after = moment_picture(raw, &context, 1.0, after, width);
    if !has_before && !has_after {
        return 0;
    }
    // Measured as Steady Footage measures, far enough for a fast pan.
    let scale = scale_of(&context);
    let levels = steady_levels(width, height, 96.0 * scale);
    let own: &[f32] = own;
    let now = mosh_lights(own, width, height, &levels, &context);
    let to_after = if has_after {
        mosh_motion(&now, &mosh_lights(after, width, height, &levels, &context), &levels, &context)
    } else {
        MotionField::default()
    };
    let to_before = if has_before {
        mosh_motion(&now, &mosh_lights(before, width, height, &levels, &context), &levels, &context)
    } else {
        MotionField::default()
    };
    let grid = if has_after { &to_after } else { &to_before };
    if grid.cols < 1 || grid.rows < 1 {
        return 0;
    }
    // Each point's motion a frame, in raster pixels: halfway between where it
    // goes next and where it came from, or whichever the host could give.
    let unit = f64::from(1 << levels.first);
    let mut motion = MotionField { cols: grid.cols, rows: grid.rows, dx: vec![0.0; grid.dx.len()], dy: vec![0.0; grid.dy.len()] };
    for i in 0..motion.dx.len() {
        let ax = if has_after { f64::from(to_after.dx[i]) } else { 0.0 };
        let ay = if has_after { f64::from(to_after.dy[i]) } else { 0.0 };
        let bx = if has_before { f64::from(to_before.dx[i]) } else { 0.0 };
        let by = if has_before { f64::from(to_before.dy[i]) } else { 0.0 };
        motion.dx[i] = (unit * if has_after && has_before { (ax - bx) * 0.5 } else if has_after { ax } else { -bx }) as f32;
        motion.dy[i] = (unit * if has_after && has_before { (ay - by) * 0.5 } else if has_after { ay } else { -by }) as f32;
    }
    // Strip by Strip: the middle of each strip's motions, then eased between
    // neighbouring strips twice over ([1 2 1]), the ends held.
    let by_rows = direction == 0 || direction == 1;
    let strips = if by_rows { motion.rows } else { motion.cols } as usize;
    let along = if by_rows { motion.cols } else { motion.rows } as usize;
    let mut strip_x = vec![0f64; strips];
    let mut strip_y = vec![0f64; strips];
    if !per_block {
        let mut xs = vec![0f32; along];
        let mut ys = vec![0f32; along];
        let order = |a: &f32, b: &f32| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal);
        for s in 0..strips {
            for k in 0..along {
                let i = if by_rows { s * motion.cols as usize + k } else { k * motion.cols as usize + s };
                xs[k] = motion.dx[i];
                ys[k] = motion.dy[i];
            }
            let middle = xs.len() / 2;
            xs.sort_unstable_by(order);
            ys.sort_unstable_by(order);
            strip_x[s] = f64::from(xs[middle]);
            strip_y[s] = f64::from(ys[middle]);
        }
        let mut pass = 0;
        while pass < 2 && strips > 2 {
            let (ox, oy) = (strip_x.clone(), strip_y.clone());
            for s in 1..strips - 1 {
                strip_x[s] = 0.25 * ox[s - 1] + 0.5 * ox[s] + 0.25 * ox[s + 1];
                strip_y[s] = 0.25 * oy[s - 1] + 0.5 * oy[s] + 0.25 * oy[s + 1];
            }
            pass += 1;
        }
    }
    let pitch = unit * f64::from(MOTION_GRID);
    let source = own;
    // The camera read the footage's own frame -- the layer's box. Only the box
    // is mended, and its edges are what is held (or cleared) past them.
    let area = box_of(&context, width, height);
    let left = clamp(wavy_sdk::lround_f64(area.x), 0, width - 1);
    let top = clamp(wavy_sdk::lround_f64(area.y), 0, height - 1);
    let right = clamp(wavy_sdk::lround_f64(area.x + area.w), left + 1, width);
    let bottom = clamp(wavy_sdk::lround_f64(area.y + area.h), top + 1, height);
    let w = width as usize;
    for_rows(&context, height, #[inline(always)] |begin, end| {
        for y in max(begin, top)..min(end, bottom) {
            // SAFETY: row y of the picture, this worker's alone.
            let out = unsafe { rows.floats(y, w * 4) };
            for x in left..right {
                // How much earlier (below 0) or later than the middle this pixel
                // was read, in frames, and how fast the picture moved under it.
                let down = clamp((f64::from(y) + 0.5 - area.y) / area.h, 0.0, 1.0);
                let across = clamp((f64::from(x) + 0.5 - area.x) / area.w, 0.0, 1.0);
                let read = match direction {
                    0 => down,
                    1 => 1.0 - down,
                    2 => across,
                    _ => 1.0 - across,
                };
                let late = scan * (read - 0.5);
                let (mx, my);
                if per_block {
                    (mx, my) = motion.at((f64::from(x) + 0.5) / unit, (f64::from(y) + 0.5) / unit);
                } else {
                    let g = clamp((f64::from(if by_rows { y } else { x }) + 0.5) / pitch - 0.5, 0.0, (strips - 1) as f64);
                    let s0 = trunc_f64_i32(g) as usize;
                    let s1 = min(s0 + 1, strips - 1);
                    let t = g - s0 as f64;
                    mx = strip_x[s0] * (1.0 - t) + strip_x[s1] * t;
                    my = strip_y[s0] * (1.0 - t) + strip_y[s1] * t;
                }
                let at = x as usize * 4;
                let (fx, fy) = (f64::from(x) + mx * late, f64::from(y) + my * late);
                if fx == f64::from(x) && fy == f64::from(y) {
                    let from = (y as usize * w + x as usize) * 4;
                    out[at..at + 4].copy_from_slice(&source[from..from + 4]);
                    continue;
                }
                let (x0, y0) = (trunc_f64_i32(fx.floor()), trunc_f64_i32(fy.floor()));
                let wx = shutter_fix_weights(fx - f64::from(x0));
                let wy = shutter_fix_weights(fy - f64::from(y0));
                let mut sum = [0.0f32; 4];
                let mut low = [1e30f32; 4];
                let mut high = [-1e30f32; 4];
                for j in 0..4 {
                    let ty = y0.wrapping_sub(1).wrapping_add(j);
                    let out_y = ty < top || ty >= bottom;
                    let ty = clamp(ty, top, bottom - 1);
                    for i in 0..4 {
                        let tx = x0.wrapping_sub(1).wrapping_add(i);
                        let outside = out_y || tx < left || tx >= right;
                        let tx = clamp(tx, left, right - 1);
                        let p = (ty as usize * w + tx as usize) * 4;
                        let q: [f32; 4] = if clear_edges && outside { [0.0; 4] } else { [source[p], source[p + 1], source[p + 2], source[p + 3]] };
                        let weight = wx[i as usize] * wy[j as usize];
                        for k in 0..4 {
                            sum[k] += weight * q[k];
                        }
                        // The four round the point bound what it may come to.
                        if (i == 1 || i == 2) && (j == 1 || j == 2) {
                            for k in 0..4 {
                                low[k] = min(low[k], q[k]);
                                high[k] = max(high[k], q[k]);
                            }
                        }
                    }
                }
                for k in 0..4 {
                    out[at + k] = clamp(sum[k], low[k], high[k]);
                }
            }
        }
    });
    0
}
static SHUTTER_FIX_PARAMETERS: Shared<[Parameter; 4]> = Shared([
    number(c"scanTime", c"Scan Time", 0.0, 100.0, 50.0, 1.0, Some(c" %"), None),
    choice(c"direction", c"Scan Direction", c"Top to Bottom\nBottom to Top\nLeft to Right\nRight to Left", 4, 0),
    choice(c"measure", c"Measure", c"Strip by Strip\nBlock by Block", 2, 0),
    toggle(c"clearEdges", c"Clear Past the Edges", false, None),
]);
static SHUTTER_FIX_HELP: Shared<[*const c_char; 4]> = Shared([
    c"How long the camera takes to read one picture, as a share of a frame: many phones 30 to 70, a camera that reads the whole picture at once 0".as_ptr(),
    c"Which way the camera reads its picture: most read top to bottom; one held on its side reads across".as_ptr(),
    c"Strip by Strip takes one motion for each strip the camera reads at once -- the camera's own, steady when someone walks through the shot; Block by Block lets each part of the picture move its own way".as_ptr(),
    c"What fills in where a row is taken back from past the picture's edge: the edge pixels drawn out, or nothing".as_ptr(),
]);

// ---- Datamosh ---------------------------------------------------------------------------
// The look of video with its full pictures taken out: from a moment on, the
// frame before it stays on screen and is carried along, block by block, by how
// the layer moves from then on. What changes beyond the motion (New Detail) is
// added on, as much as asked. Drift carries it by each frame's own motion;
// Bloom by the mosh's first motion over and over. Length frames on, the layer
// is itself again. A mosh starts at each frame marked with Mosh Here, at each
// cut in the layer, or every few frames. Outside a mosh the layer is left
// exactly as it was.
//
// Each frame of a mosh is built from the one before, so the last frame built is
// kept with what it was built from (MoshState). Asked for a later frame of the
// same mosh the effect steps on from it; asked for any other, it builds the
// mosh again from its start. Its controls are not keyed.
const DM_AT_CUTS: i32 = 1;
const DM_EVERY_FEW: i32 = 2;
const MOSHES_ID: &CStr = c"moshes";
struct MoshSettings {
    starts: i32,
    /// How unlike two frames in a row are at a cut.
    least: f64,
    every: i64,
    first: i64,
    length: i64,
    bloom: bool,
    block: f64,
    motion: f64,
    detail: f64,
    heal: f64,
    reach: f64,
}
fn mosh_settings(v: &[f32]) -> MoshSettings {
    let whole = |x: f32| f64::from(x).round() as i64;
    MoshSettings {
        starts: clamp(lround(value(v, 0, 0.0)), 0, 2),
        // As Find Cuts in Footage takes its sensitivity.
        least: 0.40 - 0.30 * (clamp(f64::from(value(v, 1, 50.0)), 1.0, 100.0) / 100.0),
        every: clamp(whole(value(v, 2, 30.0)), 2, 600),
        first: clamp(whole(value(v, 3, 0.0)), 0, 1_000_000),
        length: clamp(whole(value(v, 4, 45.0)), 1, 600),
        bloom: lround(value(v, 5, 0.0)) == 1,
        block: clamp(f64::from(value(v, 6, 16.0)), 4.0, 64.0),
        motion: clamp(f64::from(value(v, 7, 100.0)), 0.0, 400.0) / 100.0,
        detail: clamp(f64::from(value(v, 8, 100.0)), 0.0, 100.0) / 100.0,
        heal: clamp(f64::from(value(v, 9, 0.0)), 0.0, 100.0) / 100.0,
        reach: clamp(f64::from(value(v, 10, 48.0)), 4.0, 256.0),
    }
}
/// The frames marked with Mosh Here, the layer's own: "DMSH", how many, then
/// each frame in four bytes, rising.
fn decode_moshes(bytes: &[u8]) -> Vec<i32> {
    if bytes.len() < 8 || &bytes[..4] != b"DMSH" {
        return Vec::new();
    }
    let count = u32::from_le_bytes([bytes[4], bytes[5], bytes[6], bytes[7]]);
    if count > 100_000 || bytes.len() < 8 + count as usize * 4 {
        return Vec::new();
    }
    let mut frames: Vec<i32> =
        bytes[8..8 + count as usize * 4].chunks_exact(4).map(|b| i32::from_le_bytes([b[0], b[1], b[2], b[3]])).collect();
    frames.sort_unstable();
    frames.dedup();
    frames
}
fn encode_moshes(frames: &[i32]) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(8 + frames.len() * 4);
    bytes.extend_from_slice(b"DMSH");
    bytes.extend_from_slice(&(frames.len() as u32).to_le_bytes());
    for f in frames {
        bytes.extend_from_slice(&f.to_le_bytes());
    }
    bytes
}
/// What the host keeps under `id` for this layer's effect.
fn kept_bytes<'a>(context: &'a Context, id: &CStr) -> Option<&'a [u8]> {
    if (context.struct_size as usize) < std::mem::offset_of!(Context, data) + std::mem::size_of::<*const Data>() || context.data.is_null() {
        return None;
    }
    for i in 0..context.data_count.max(0) as usize {
        // SAFETY: the host's `data_count` entries, valid for the call.
        let entry = unsafe { &*context.data.add(i) };
        if !entry.id.is_null() && unsafe { CStr::from_ptr(entry.id) } == id {
            if entry.bytes.is_null() || entry.size < 0 {
                return Some(&[]);
            }
            // SAFETY: the host's bytes, `size` of them, valid for the call.
            return Some(unsafe { std::slice::from_raw_parts(entry.bytes, entry.size as usize) });
        }
    }
    None
}
fn marked_moshes(context: &Context) -> Vec<i32> {
    kept_bytes(context, MOSHES_ID).map_or_else(Vec::new, decode_moshes)
}
/// A frame small -- 64 by 36 averages of its premultiplied colour -- to tell a
/// cut by, and whether a frame is still the one a mosh was built from.
const MOSH_THUMB_ACROSS: i32 = 64;
const MOSH_THUMB_DOWN: i32 = 36;
fn mosh_thumb(px: &[f32], width: i32, height: i32, context: &Context) -> Vec<f32> {
    let mut thumb = vec![0f32; (MOSH_THUMB_ACROSS * MOSH_THUMB_DOWN * 4) as usize];
    {
        let at = Slots::new(&mut thumb);
        for_rows(context, MOSH_THUMB_DOWN, #[inline(always)] |begin, end| {
            for cy in begin..end {
                let y0 = (i64::from(cy) * i64::from(height) / i64::from(MOSH_THUMB_DOWN)) as i32;
                let y1 = min(height, max(y0 + 1, (i64::from(cy + 1) * i64::from(height) / i64::from(MOSH_THUMB_DOWN)) as i32));
                for cx in 0..MOSH_THUMB_ACROSS {
                    let x0 = (i64::from(cx) * i64::from(width) / i64::from(MOSH_THUMB_ACROSS)) as i32;
                    let x1 = min(width, max(x0 + 1, (i64::from(cx + 1) * i64::from(width) / i64::from(MOSH_THUMB_ACROSS)) as i32));
                    // Every other pixel each way is plenty for an average this coarse.
                    let mut sum = [0.0f64; 4];
                    let mut taken = 0;
                    let mut y = y0;
                    while y < y1 {
                        let mut x = x0;
                        while x < x1 {
                            let p = (y as usize * width as usize + x as usize) * 4;
                            for k in 0..4 {
                                sum[k] += f64::from(px[p + k]);
                            }
                            x += 2;
                            taken += 1;
                        }
                        y += 2;
                    }
                    let cell = (cy * MOSH_THUMB_ACROSS + cx) as usize * 4;
                    for k in 0..4 {
                        // SAFETY: row cy of the thumb is this worker's alone.
                        unsafe { *at.at(cell + k) = if taken > 0 { (sum[k] / f64::from(taken)) as f32 } else { 0.0 } };
                    }
                }
            }
        });
    }
    thumb
}
/// How unlike two frames are, 0 (alike) to 1, as Find Cuts in Footage measures
/// it: their pixels, and how their colours spread, half each.
fn mosh_unlike(a: &[f32], b: &[f32]) -> f64 {
    if a.len() != b.len() || a.is_empty() {
        return 0.0;
    }
    let cells = a.len() / 4;
    let mut pixels = 0.0f64;
    let (mut spread_a, mut spread_b) = ([0.0f64; 48], [0.0f64; 48]);
    for i in 0..cells {
        for k in 0..3 {
            let ca = clamp(trunc_i32(clamp(a[i * 4 + k], 0.0, 1.0) * 255.0 + 0.5), 0, 255);
            let cb = clamp(trunc_i32(clamp(b[i * 4 + k], 0.0, 1.0) * 255.0 + 0.5), 0, 255);
            pixels += f64::from((ca - cb).abs());
            spread_a[16 * k + (ca >> 4) as usize] += 1.0;
            spread_b[16 * k + (cb >> 4) as usize] += 1.0;
        }
    }
    pixels /= 255.0 * (cells * 3) as f64;
    let mut spread = 0.0f64;
    for i in 0..spread_a.len() {
        spread += (spread_a[i] - spread_b[i]).abs() / cells as f64;
    }
    spread /= 6.0; // each colour's differences add up to 2 at most
    (pixels + spread) / 2.0
}
/// Whether two frames are the same, give or take what drawing one twice leaves apart.
fn mosh_same(a: &[f32], b: &[f32]) -> bool {
    a.len() == b.len() && !a.is_empty() && !a.iter().zip(b).any(|(x, y)| (x - y).abs() > 1.5 / 255.0)
}
/// The last frame built: what the next one steps on from.
#[derive(Default)]
struct MoshState {
    key: u64,
    /// The frame this is.
    frame: i64,
    /// Whether that frame is in a mosh.
    moshing: bool,
    /// The mosh's first frame, while moshing.
    start: i64,
    /// The frame as the mosh made it, while moshing.
    built: Vec<f32>,
    /// Where the next one is made, then swapped in.
    spare: Vec<f32>,
    /// Bloom: the mosh's first motion, once found.
    bloom: Option<MotionField>,
    /// The layer at the frame, and at the one before (At Each Cut).
    now: Vec<f32>,
    before: Vec<f32>,
    /// The layer's lights at the frame, once measured.
    lights: Vec<LightPlane>,
    has_lights: bool,
}
impl MoshState {
    fn bytes(&self) -> usize {
        (self.built.len() + self.spare.len() + self.lights.iter().map(|p| p.v.len()).sum::<usize>()) * std::mem::size_of::<f32>()
    }
}
/// Newest last.
static MOSH_KEPT: std::sync::Mutex<Vec<Box<MoshState>>> = std::sync::Mutex::new(Vec::new());
/// The state kept for `key` that `frame` is best built from -- that frame
/// itself, else the latest before it -- taken out while it is worked on.
fn take_mosh(key: u64, frame: i64) -> Option<Box<MoshState>> {
    let mut kept = MOSH_KEPT.lock().unwrap_or_else(|e| e.into_inner());
    let mut best: Option<usize> = None;
    for (i, state) in kept.iter().enumerate() {
        if state.key == key && state.frame <= frame && best.map_or(true, |b| state.frame > kept[b].frame) {
            best = Some(i);
        }
    }
    best.map(|i| kept.remove(i))
}
fn keep_mosh(state: Box<MoshState>) {
    let mut kept = MOSH_KEPT.lock().unwrap_or_else(|e| e.into_inner());
    kept.push(state);
    let mut total: usize = kept.iter().map(|s| s.bytes()).sum();
    while kept.len() > 1 && (kept.len() > 4 || total > (400 << 20)) {
        total -= kept[0].bytes();
        kept.remove(0);
    }
}
/// What a mosh's frames are built with besides the frames themselves.
fn mosh_key(v: &[f32], width: i32, height: i32, context: &Context) -> u64 {
    let mut h: u64 = 1469598103934665603;
    let mut mix = |x: f64| {
        for byte in x.to_bits().to_le_bytes() {
            h = (h ^ u64::from(byte)).wrapping_mul(1099511628211);
        }
    };
    for &x in v {
        mix(f64::from(x));
    }
    mix(v.len() as f64);
    mix(f64::from(width));
    mix(f64::from(height));
    mix(context.scale);
    mix(context.box_x);
    mix(context.box_y);
    mix(context.box_width);
    mix(context.box_height);
    h
}
/// Where Datamosh measures motion: from the level whose points are about a
/// block apart, up to as coarse as the largest move needs.
fn mosh_levels(width: i32, height: i32, reach: f64, side: i32) -> MoshLevels {
    let mut m = MoshLevels { first: 0, levels: 0, coarsest: 1 };
    while m.levels < 6 && f64::from(8 << m.levels) < reach && (min(width, height) >> (m.levels + 1)) >= 2 * MOTION_GRID {
        m.levels += 1;
    }
    while m.first < m.levels && (MOTION_GRID << (m.first + 1)) <= side {
        m.first += 1;
    }
    m.coarsest = if m.levels > m.first { 8 } else { clamp(trunc_f64_i32((reach / f64::from(1 << m.first)).ceil()), 1, 8) };
    m
}
/// A block's points moved by (dx, dy): whole pixels, and Catmull-Rom weights for
/// the part of a pixel left. Moved by whole pixels it is copied.
#[derive(Clone, Copy)]
struct MoshTaps {
    x: i32,
    y: i32,
    wx: [f32; 4],
    wy: [f32; 4],
    whole: bool,
}
fn mosh_taps(dx: f64, dy: f64) -> MoshTaps {
    let (fx, fy) = (dx.floor(), dy.floor());
    let weights = |u: f64| {
        let (u2, u3) = (u * u, u * u * u);
        [
            (0.5 * (-u3 + 2.0 * u2 - u)) as f32,
            (0.5 * (3.0 * u3 - 5.0 * u2 + 2.0)) as f32,
            (0.5 * (-3.0 * u3 + 4.0 * u2 + u)) as f32,
            (0.5 * (u3 - u2)) as f32,
        ]
    };
    MoshTaps { x: trunc_f64_i32(fx), y: trunc_f64_i32(fy), wx: weights(dx - fx), wy: weights(dy - fy), whole: dx == fx && dy == fy }
}
/// A block of a picture moved: each row the block's taps reach summed across,
/// then each point summed down those rows.
#[derive(Default)]
struct MoshRows {
    across: Vec<f32>,
    columns: Vec<usize>,
}
#[inline(always)]
fn mosh_across(px: &[f32], width: i32, height: i32, x0: i32, x1: i32, y0: i32, y1: i32, t: &MoshTaps, m: &mut MoshRows) {
    let wide = (x1 - x0) as usize;
    let rows = (y1 - y0 + 3) as usize;
    m.columns.resize(wide * 4, 0);
    for x in 0..wide {
        for i in 0..4 {
            m.columns[x * 4 + i] = clamp((x0 + x as i32).saturating_add(t.x).saturating_add(i as i32 - 1), 0, width - 1) as usize;
        }
    }
    m.across.resize(rows * wide * 4, 0.0);
    for r in 0..rows {
        let from = clamp(y0.saturating_add(t.y).saturating_add(r as i32 - 1), 0, height - 1) as usize * width as usize * 4;
        let line = &px[from..from + width as usize * 4];
        let out = &mut m.across[r * wide * 4..(r + 1) * wide * 4];
        for (xs, o) in m.columns.chunks_exact(4).zip(out.chunks_exact_mut(4)) {
            for k in 0..4 {
                let mut sum = line[xs[0] * 4 + k] * t.wx[0];
                sum += line[xs[1] * 4 + k] * t.wx[1];
                sum += line[xs[2] * 4 + k] * t.wx[2];
                sum += line[xs[3] * 4 + k] * t.wx[3];
                o[k] = sum;
            }
        }
    }
}
/// The block's point (x, y), counted from its top-left corner.
#[inline(always)]
fn mosh_down(m: &MoshRows, wide: usize, x: usize, y: usize, t: &MoshTaps) -> [f32; 4] {
    let at = (y * wide + x) * 4;
    let next = wide * 4;
    let mut out = [0.0f32; 4];
    for j in 0..4 {
        let a = &m.across[at + j * next..at + j * next + 4];
        for k in 0..4 {
            out[k] += a[k] * t.wy[j];
        }
    }
    out
}
fn mosh_side(s: &MoshSettings, scale: f64) -> i32 {
    max(2, wavy_sdk::lround_f64(s.block * scale))
}
/// Where a grid of blocks `side` pixels square starts along one way, so that a
/// block sits centred on `centre` (the layer's middle, in raster pixels) as
/// Pixelate's do: the first block's first pixel, 0 or up to a block before
/// the raster's first.
fn block_edge(centre: f64, side: i32) -> i32 {
    // The first pixel whose middle lies within half a block of the centre.
    let first = trunc_f64_i32((centre - 0.5 - f64::from(side) * 0.5).ceil());
    -(first.wrapping_neg().rem_euclid(side))
}
/// One frame of a mosh into `next`: `built` (the frame before, as the mosh made
/// it) carried along by `field`, what that motion leaves out of `now` added on
/// as much as New Detail, and as much of `now` as Heal.
#[allow(clippy::too_many_arguments)]
fn mosh_step(built: &[f32], next: &mut [f32], now: &[f32], before: &[f32], field: &MotionField, first: i32, s: &MoshSettings,
             scale: f64, width: i32, height: i32, context: &Context) {
    let side = mosh_side(s, scale);
    // The blocks are laid from the layer's middle, one centred on it, so they
    // lie on the layer however much room the raster has round it; the first
    // column and row of them may start before the raster does.
    let area = box_of(context, width, height);
    let (edge_x, edge_y) = (block_edge(area.x + area.w / 2.0, side), block_edge(area.y + area.h / 2.0, side));
    let across = (width - edge_x + side - 1) / side;
    let down = (height - edge_y + side - 1) / side;
    let detail = s.detail as f32;
    let heal = s.heal as f32;
    let apart = f64::from(1 << first); // raster pixels to one of the field's
    let w = width as usize;
    let out = Slots::new(next);
    for_rows(context, down * across, #[inline(always)] |begin, end| {
        let mut from_built = MoshRows::default();
        let mut from_before = MoshRows::default();
        for block in begin..end {
            let (by, bx) = (block / across, block % across);
            let y0 = max(0, edge_y + by * side);
            let y1 = min(height, edge_y + (by + 1) * side);
            let x0 = max(0, edge_x + bx * side);
            let x1 = min(width, edge_x + (bx + 1) * side);
            let wide = (x1 - x0) as usize;
            let (mut dx, mut dy) = field.at(f64::from(x0 + x1) * 0.5 / apart, f64::from(y0 + y1) * 0.5 / apart);
            dx *= apart;
            dy *= apart;
            let carried = mosh_taps(dx * s.motion, dy * s.motion);
            let matched = mosh_taps(dx, dy);
            // Moved by whole pixels, each point is one pixel of the picture.
            if !carried.whole {
                mosh_across(built, width, height, x0, x1, y0, y1, &carried, &mut from_built);
            }
            if detail > 0.0 && !matched.whole {
                mosh_across(before, width, height, x0, x1, y0, y1, &matched, &mut from_before);
            }
            for y in y0..y1 {
                let built_row = clamp(y.saturating_add(carried.y), 0, height - 1) as usize * w * 4;
                let before_row = clamp(y.saturating_add(matched.y), 0, height - 1) as usize * w * 4;
                for x in x0..x1 {
                    let i = (y as usize * w + x as usize) * 4;
                    let c: [f32; 4] = if carried.whole {
                        let p = built_row + clamp(x.saturating_add(carried.x), 0, width - 1) as usize * 4;
                        [built[p], built[p + 1], built[p + 2], built[p + 3]]
                    } else {
                        mosh_down(&from_built, wide, (x - x0) as usize, (y - y0) as usize, &carried)
                    };
                    let mut b = [0.0f32; 4];
                    if detail > 0.0 {
                        if matched.whole {
                            let p = before_row + clamp(x.saturating_add(matched.x), 0, width - 1) as usize * 4;
                            b = [before[p], before[p + 1], before[p + 2], before[p + 3]];
                        } else {
                            b = mosh_down(&from_before, wide, (x - x0) as usize, (y - y0) as usize, &matched);
                        }
                    }
                    let mut o = [0.0f32; 4];
                    for k in 0..4 {
                        let moshed = if detail > 0.0 { c[k] + detail * (now[i + k] - b[k]) } else { c[k] };
                        o[k] = if heal > 0.0 { moshed + heal * (now[i + k] - moshed) } else { moshed };
                    }
                    let a = clamp(o[3], 0.0, 1.0);
                    // SAFETY: pixel i lies in this worker's block alone.
                    unsafe {
                        *out.at(i) = clamp(o[0], 0.0, a);
                        *out.at(i + 1) = clamp(o[1], 0.0, a);
                        *out.at(i + 2) = clamp(o[2], 0.0, a);
                        *out.at(i + 3) = a;
                    }
                }
            }
        }
    });
}
unsafe extern "C" fn datamosh_inert(_: *const f32, _: i32) -> i32 {
    0
}
unsafe extern "C" fn datamosh_varies(_: *const f32, _: i32) -> i32 {
    1
}
/// Where a frame's picture lies: the one handed over, or one of two buffers.
#[derive(Clone, Copy, PartialEq)]
enum Held {
    Handed,
    A,
    B,
}
struct Moments {
    handed: Vec<f32>,
    a: Vec<f32>,
    b: Vec<f32>,
}
impl Moments {
    fn get(&self, which: Held) -> &[f32] {
        match which {
            Held::Handed => &self.handed,
            Held::A => &self.a,
            Held::B => &self.b,
        }
    }
}
unsafe extern "C" fn datamosh_process(
    pixels: *mut c_void,
    width: i32,
    height: i32,
    stride: i32,
    v: *const f32,
    n: i32,
    raw: *const Context,
) -> i32 {
    let Some(context) = Context::read(raw) else { return 1 };
    if context.depth != 32 {
        return 1;
    }
    if width < 2 || height < 2 || !context.frame.is_finite() {
        return 0;
    }
    // Nothing to build from where the host gives no other moments.
    if (context.struct_size as usize) < std::mem::offset_of!(Context, times_host) + std::mem::size_of::<*const c_void>()
        || context.layer_picture_at.is_none()
    {
        return 0;
    }
    let v = values(v, n);
    let s = mosh_settings(v);
    let at = context.frame;
    let f = at.round() as i64;
    // Marked frames and every few frames: this frame's mosh starts at the latest
    // start at or before it, while that is less than Length ago.
    let mut start = 0i64;
    if s.starts == DM_AT_CUTS {
        if f < 1 {
            return 0;
        }
    } else {
        let mut found = false;
        if s.starts != DM_EVERY_FEW {
            for m in marked_moshes(&context) {
                if i64::from(m) <= f {
                    start = i64::from(m);
                    found = true;
                }
            }
        } else if f >= s.first {
            start = s.first + (f - s.first) / s.every * s.every;
            found = true;
        }
        if !found || f - start >= s.length {
            return 0;
        }
    }
    let count = width as usize * height as usize;
    let rows = Pixels::new(pixels, stride);
    let mut pictures = Moments { handed: vec![0.0; count * 4], a: vec![0.0; count * 4], b: vec![0.0; count * 4] };
    copy_in(rows, width, height, &mut pictures.handed);
    let exact = (at - f as f64).abs() < 1e-3;
    // The layer at frame g: as it was handed over when g is the frame drawn,
    // otherwise drawn by the host into `into`. None where it cannot be had.
    let picture_at = |pictures: &mut Moments, g: i64, into: Held| -> Option<Held> {
        if g == f && exact {
            return Some(Held::Handed);
        }
        let out = if into == Held::A { &mut pictures.a } else { &mut pictures.b };
        // SAFETY: the context as the host gave it, still valid.
        unsafe { moment_picture(raw, &context, g as f64 - at, out, width) }.then_some(into)
    };
    let thumb_of = |px: &[f32]| mosh_thumb(px, width, height, &context);
    let scale = scale_of(&context);
    let key = mosh_key(v, width, height, &context);
    let show = |built: &[f32]| {
        let w = width as usize;
        for_rows(&context, height, #[inline(always)] |begin, end| {
            for y in begin..end {
                // SAFETY: row y of the picture, this worker's alone.
                let line = unsafe { rows.floats(y, w * 4) };
                line.copy_from_slice(&built[y as usize * w * 4..(y as usize + 1) * w * 4]);
            }
        });
    };
    let levels = mosh_levels(width, height, s.reach * scale, mosh_side(&s, scale));
    let mut state = take_mosh(key, f);
    let (mut spare, mut held) = (Held::A, Held::B);
    // This very frame again: as it was built, while the layer comes in the same.
    if state.as_ref().is_some_and(|k| k.frame == f) {
        let here = picture_at(&mut pictures, f, spare);
        if let Some(here) = here {
            if state.as_ref().is_some_and(|k| mosh_same(&thumb_of(pictures.get(here)), &k.now)) {
                if let Some(kept) = state.take() {
                    if kept.moshing {
                        show(&kept.built);
                    }
                    keep_mosh(kept);
                }
                return 0;
            }
        }
        state = None;
    }
    // Built on from a frame kept, of this mosh (or, for cuts, no more than a
    // whole mosh back), while the layer at that frame comes in as it did.
    let mut before: Option<Held> = None; // the layer at the frame before the one being built
    let mut warm = false;
    if let Some(kept) = &state {
        warm = if s.starts == DM_AT_CUTS {
            kept.frame >= f - s.length
        } else {
            kept.moshing && kept.start == start && kept.frame >= start
        };
        if warm && kept.moshing {
            before = picture_at(&mut pictures, kept.frame, held);
            warm = before.is_some_and(|b| mosh_same(&thumb_of(pictures.get(b)), &kept.now));
        }
    }
    let from;
    let mut state = match state {
        Some(kept) if warm => {
            from = kept.frame + 1;
            kept
        }
        _ => {
            let mut fresh = Box::new(MoshState { key, ..MoshState::default() });
            before = None;
            if s.starts == DM_AT_CUTS {
                // From the first frame a cut could start this frame's mosh at,
                // the two frames before it seen first.
                from = max(1, f - s.length + 1);
                let Some(two) = picture_at(&mut pictures, from - 2, held) else { return 0 };
                fresh.before = thumb_of(pictures.get(two));
                before = picture_at(&mut pictures, from - 1, held);
                let Some(one) = before else { return 0 };
                fresh.now = thumb_of(pictures.get(one));
            } else {
                from = start;
            }
            fresh.frame = from - 1;
            fresh
        }
    };
    for g in from..=f {
        let Some(now) = picture_at(&mut pictures, g, spare) else { return 0 };
        let mut thumb = Vec::new();
        let begins = if s.starts == DM_AT_CUTS {
            thumb = thumb_of(pictures.get(now));
            // The picture back after a single frame unlike those either side of
            // it (a flash) is no cut.
            let back = mosh_unlike(&state.now, &state.before) >= s.least && mosh_unlike(&thumb, &state.before) < s.least / 2.0;
            mosh_unlike(&thumb, &state.now) >= s.least && !back
        } else {
            g == start
        };
        let mut lit = false; // whether this frame's lights were measured
        if begins {
            if before.is_none() {
                before = picture_at(&mut pictures, g - 1, held);
            }
            let Some(b) = before else { return 0 };
            state.built = pictures.get(b).to_vec();
            state.moshing = true;
            state.start = g;
            state.bloom = None;
        } else if state.moshing && g - state.start >= s.length {
            state.moshing = false;
            state.built = Vec::new();
            state.spare = Vec::new();
        } else if state.moshing {
            if before.is_none() {
                before = picture_at(&mut pictures, g - 1, held);
            }
            let Some(b) = before else { return 0 };
            let mut measured = MotionField::default();
            if !(s.bloom && state.bloom.is_some()) {
                // The frame before's lights, as this one's were measured last time.
                let lights = mosh_lights(pictures.get(now), width, height, &levels, &context);
                if !state.has_lights {
                    state.lights = mosh_lights(pictures.get(b), width, height, &levels, &context);
                }
                measured = mosh_motion(&lights, &state.lights, &levels, &context);
                state.lights = lights;
                lit = true;
            }
            if s.bloom && state.bloom.is_none() {
                state.bloom = Some(measured.clone());
            }
            state.spare.resize(count * 4, 0.0);
            let MoshState { built, spare: next, bloom, .. } = &mut *state;
            let field = match bloom {
                Some(bloom) if s.bloom => bloom,
                _ => &measured,
            };
            mosh_step(built, next, pictures.get(now), pictures.get(b), field, levels.first, &s, scale, width, height, &context);
            std::mem::swap(&mut state.built, &mut state.spare);
        }
        state.has_lights = lit;
        if !lit {
            state.lights = Vec::new();
        }
        // On to the next frame, this one the frame before it.
        if s.starts == DM_AT_CUTS {
            state.before = std::mem::replace(&mut state.now, thumb);
        } else if g == f {
            state.now = thumb_of(pictures.get(now));
        }
        state.frame = g;
        before = Some(now);
        if now == spare {
            std::mem::swap(&mut spare, &mut held);
        }
    }
    if state.moshing {
        show(&state.built);
    }
    keep_mosh(state);
    0
}
const fn still(mut p: Parameter) -> Parameter {
    p.flags |= WFX_PARAM_STILL;
    p
}
static DATAMOSH_PARAMETERS: Shared<[Parameter; 14]> = Shared([
    still(choice(c"starts", c"Starts", c"Where Marked\nAt Each Cut\nEvery Few Frames", 3, 0)),
    kept(c"moshes", c"Moshes", WFX_DATA),
    kept(c"moshHere", c"Mosh Here", WFX_BUTTON),
    kept(c"clearMoshes", c"Clear Moshes", WFX_BUTTON),
    still(number(c"sensitivity", c"Cut Sensitivity", 1.0, 100.0, 50.0, 1.0, None, None)),
    still(number(c"every", c"Every", 2.0, 600.0, 30.0, 1.0, Some(c" frames"), None)),
    still(number(c"first", c"First At Frame", 0.0, 100000.0, 0.0, 1.0, None, None)),
    still(number(c"length", c"Length", 1.0, 600.0, 45.0, 1.0, Some(c" frames"), None)),
    still(choice(c"mode", c"Mosh", c"Drift\nBloom", 2, 0)),
    still(number(c"block", c"Block Size", 4.0, 64.0, 16.0, 1.0, Some(c" px"), None)),
    still(number(c"motion", c"Motion", 0.0, 400.0, 100.0, 1.0, Some(c" %"), None)),
    still(number(c"detail", c"New Detail", 0.0, 100.0, 100.0, 1.0, Some(c" %"), None)),
    still(number(c"heal", c"Heal", 0.0, 100.0, 0.0, 1.0, Some(c" %"), None)),
    still(number(c"reach", c"Largest Move", 4.0, 256.0, 48.0, 1.0, Some(c" px"), None)),
]);
unsafe extern "C" fn datamosh_controls(v: *const f32, n: i32, parameter: i32) -> u32 {
    if parameter < 0 || parameter as usize >= DATAMOSH_PARAMETERS.0.len() {
        return 0;
    }
    let starts = clamp(lround(value(values(v, n), 0, 0.0)), 0, 2);
    let id = CStr::from_ptr(DATAMOSH_PARAMETERS.0[parameter as usize].id).to_bytes();
    let shown_for = match id {
        b"moshHere" | b"clearMoshes" => 0,
        b"sensitivity" => DM_AT_CUTS,
        b"every" | b"first" => DM_EVERY_FEW,
        _ => return 0,
    };
    if starts == shown_for {
        0
    } else {
        WFX_CONTROL_HIDDEN
    }
}
/// Mosh Here: a mosh marked at the playhead's frame, or the one there taken
/// away. Clear Moshes: none marked.
unsafe extern "C" fn datamosh_pressed(button: *const c_char, press: *const Press) -> i32 {
    if button.is_null() || press.is_null() {
        return 1;
    }
    let press = &*press;
    let Some(set_data) = press.set_data else { return 1 };
    let say = |text: &str| {
        if let (Some(message), Ok(line)) = (press.message, std::ffi::CString::new(text)) {
            message(press.host, line.as_ptr());
        }
    };
    let button = CStr::from_ptr(button);
    if button == c"clearMoshes" {
        set_data(press.host, MOSHES_ID.as_ptr(), std::ptr::null(), 0);
        say("Every mosh marked is taken away.");
        return 0;
    }
    if button != c"moshHere" {
        return 1;
    }
    let context = Context::read(press.context);
    let at = context.as_ref().map_or(0.0, |c| if c.frame.is_finite() { c.frame } else { 0.0 });
    let frame = at.round() as i64;
    if !(0..=100_000_000).contains(&frame) {
        say("The playhead is before the layer starts: put it where the layer is showing, then press Mosh Here again.");
        return 1;
    }
    let mut marks = context.as_ref().map_or_else(Vec::new, marked_moshes);
    let text = if let Some(there) = marks.iter().position(|&m| i64::from(m) == frame) {
        marks.remove(there);
        format!("The mosh at frame {frame} of the layer is taken away.")
    } else {
        let after = marks.partition_point(|&m| i64::from(m) <= frame);
        marks.insert(after, frame as i32);
        format!("A mosh starts at frame {frame} of the layer: the frame before it is carried along by the layer's motion.")
    };
    if marks.is_empty() {
        set_data(press.host, MOSHES_ID.as_ptr(), std::ptr::null(), 0);
    } else {
        let bytes = encode_moshes(&marks);
        set_data(press.host, MOSHES_ID.as_ptr(), bytes.as_ptr(), bytes.len() as i32);
    }
    say(&text);
    0
}
/// A line about the moshes marked, under the effect's name.
unsafe extern "C" fn datamosh_describe(raw: *const Context, text: *mut c_char, capacity: i32) -> i32 {
    if text.is_null() || capacity <= 0 {
        return 0;
    }
    let marks = Context::read(raw).map_or_else(Vec::new, |c| marked_moshes(&c));
    let line = if marks.is_empty() {
        "No mosh marked yet: put the playhead where one should start and press Mosh Here, or have Starts find each cut in the layer.".to_string()
    } else {
        let shown = marks.len().min(12);
        let list: Vec<String> = marks[..shown].iter().map(|m| m.to_string()).collect();
        let mut line = if marks.len() == 1 { "A mosh marked at frame " } else { "Moshes marked at frames " }.to_string();
        line += &list.join(", ");
        if marks.len() > shown {
            line += &format!(" and {} more", marks.len() - shown);
        }
        line + " of the layer (its own first frame is 0). Mosh Here on one takes it away."
    };
    let length = line.len().min(capacity as usize - 1);
    std::ptr::copy_nonoverlapping(line.as_ptr(), text.cast::<u8>(), length);
    *text.add(length) = 0;
    length as i32
}
static DATAMOSH_HELP: Shared<[*const c_char; 14]> = Shared([
    c"Where each mosh starts: at the frames marked with Mosh Here, at each cut in the layer (one shot changing to the next), or every few frames".as_ptr(),
    std::ptr::null(),
    c"Marks a mosh to start at the playhead -- or, where one is marked already, takes it away".as_ptr(),
    c"Takes away every mosh marked".as_ptr(),
    c"How small a change from one frame to the next still counts as a cut: higher finds softer cuts".as_ptr(),
    c"How many frames apart the moshes start".as_ptr(),
    c"The frame of the layer the first mosh starts at (the layer's own first frame is 0)".as_ptr(),
    c"How many frames a mosh lasts before the layer is itself again".as_ptr(),
    c"Drift carries the frame by each frame's own motion; Bloom by the mosh's first motion over and over, so it keeps pouring one way".as_ptr(),
    c"The size of the blocks the frame is carried in, in layer pixels: larger is blockier".as_ptr(),
    c"How far the frame is carried against how far the layer itself moves: above 100 % it runs ahead".as_ptr(),
    c"How much of what changes in the layer beyond its motion -- new things, light, a face turning -- shows through".as_ptr(),
    c"How much of the layer comes back each frame: 0 holds the mosh to its end, more lets the layer seep back in".as_ptr(),
    c"The furthest a block is looked for from one frame to the next, in layer pixels: raise it for fast moves, lower it for speed".as_ptr(),
]);

// ---- Steady Footage ----------------------------------------------------------
// Shaky footage steadied. How the picture moves from each frame to the next is
// measured over the frames round this one -- block by block, as Datamosh finds
// it, then fitted as one move, turn and size for the whole frame -- the
// camera's path through them smoothed (or held still), and this frame moved by
// the difference.
const SF_HOLD_STILL: i32 = 1;
const SF_POSITION: i32 = 0;
const SF_EVERYTHING: i32 = 2;
const SF_ZOOM_TO_HIDE: i32 = 0;
const SF_HOLD_EDGES: i32 = 1;
const SF_MIRROR_EDGES: i32 = 2;
const SF_CLEAR_EDGES: i32 = 3;
/// The furthest Hold Still reaches from the frame it holds.
const STEADY_FURTHEST: i64 = 900;
struct SteadySettings {
    result: i32,
    steadies: i32,
    edges: i32,
    /// Frames either side the path is smoothed over.
    half: i64,
    /// The zoom asked for besides.
    zoom: f64,
    /// Hold Still's frame.
    hold: i64,
    /// The furthest a block is looked for, in layer pixels.
    reach: f64,
}
fn steady_settings(v: &[f32]) -> SteadySettings {
    SteadySettings {
        result: clamp(lround(value(v, 0, 0.0)), 0, 1),
        half: max(1, (clamp(f64::from(value(v, 1, 30.0)), 2.0, 240.0) / 2.0).round() as i64),
        steadies: clamp(lround(value(v, 2, 2.0)), 0, 2),
        edges: clamp(lround(value(v, 3, 0.0)), 0, 3),
        zoom: clamp(f64::from(value(v, 4, 100.0)), 100.0, 400.0) / 100.0,
        hold: clamp(f64::from(value(v, 5, 0.0)), 0.0, 1e6).round() as i64,
        reach: clamp(f64::from(value(v, 6, 64.0)), 4.0, 256.0),
    }
}
/// How a frame's content moves, about the middle of the layer's box: by (x, y)
/// raster pixels, turned by `turn` radians and grown by e^grow.
#[derive(Clone, Copy, Default)]
struct SteadyMove {
    x: f64,
    y: f64,
    turn: f64,
    grow: f64,
}
impl SteadyMove {
    fn plus(self, b: SteadyMove) -> SteadyMove {
        SteadyMove { x: self.x + b.x, y: self.y + b.y, turn: self.turn + b.turn, grow: self.grow + b.grow }
    }
    fn minus(self, b: SteadyMove) -> SteadyMove {
        SteadyMove { x: self.x - b.x, y: self.y - b.y, turn: self.turn - b.turn, grow: self.grow - b.grow }
    }
    fn times(self, k: f64) -> SteadyMove {
        SteadyMove { x: self.x * k, y: self.y * k, turn: self.turn * k, grow: self.grow * k }
    }
}
/// A frame in brief, to tell a layer's frame again: its means over 16 x 9 cells.
const STEADY_CELLS_ACROSS: i32 = 16;
const STEADY_CELLS_DOWN: i32 = 9;
type SteadyThumb = [f32; (STEADY_CELLS_ACROSS * STEADY_CELLS_DOWN * 4) as usize];
fn steady_thumb(px: &[f32], width: i32, height: i32) -> SteadyThumb {
    let mut thumb = [0.0f32; (STEADY_CELLS_ACROSS * STEADY_CELLS_DOWN * 4) as usize];
    for cy in 0..STEADY_CELLS_DOWN {
        for cx in 0..STEADY_CELLS_ACROSS {
            let x0 = cx * width / STEADY_CELLS_ACROSS;
            let x1 = max(x0 + 1, (cx + 1) * width / STEADY_CELLS_ACROSS);
            let y0 = cy * height / STEADY_CELLS_DOWN;
            let y1 = max(y0 + 1, (cy + 1) * height / STEADY_CELLS_DOWN);
            let (step_x, step_y) = (max(1, (x1 - x0) / 8), max(1, (y1 - y0) / 8));
            let mut sum = [0.0f64; 4];
            let mut taken = 0;
            let mut y = y0;
            while y < min(y1, height) {
                let mut x = x0;
                while x < min(x1, width) {
                    let p = (y as usize * width as usize + x as usize) * 4;
                    for k in 0..4 {
                        sum[k] += f64::from(px[p + k]);
                    }
                    taken += 1;
                    x += step_x;
                }
                y += step_y;
            }
            for k in 0..4 {
                thumb[(cy * STEADY_CELLS_ACROSS + cx) as usize * 4 + k] = (sum[k] / f64::from(max(1, taken))) as f32;
            }
        }
    }
    thumb
}
fn steady_same(a: &SteadyThumb, b: &SteadyThumb) -> bool {
    !a.iter().zip(b).any(|(x, y)| (x - y).abs() > 1.5 / 255.0)
}
/// What a layer's frames were measured as.
#[derive(Clone, Copy)]
struct SteadySeen {
    thumb: SteadyThumb,
    has_thumb: bool,
    has_move: bool,
    moved: SteadyMove,
}
impl Default for SteadySeen {
    fn default() -> SteadySeen {
        SteadySeen {
            thumb: [0.0; (STEADY_CELLS_ACROSS * STEADY_CELLS_DOWN * 4) as usize],
            has_thumb: false,
            has_move: false,
            moved: SteadyMove::default(),
        }
    }
}
struct SteadyTrack {
    key: u64,
    /// Which kept track it is, 0 for none yet.
    serial: u64,
    frames: std::collections::BTreeMap<i64, SteadySeen>,
    /// The lights of frame lights_frame, the last one measured, to step on from.
    lights: Vec<LightPlane>,
    lights_frame: i64,
}
impl SteadyTrack {
    fn new(key: u64) -> SteadyTrack {
        SteadyTrack { key, serial: 0, frames: std::collections::BTreeMap::new(), lights: Vec::new(), lights_frame: -1 }
    }
    /// What the track knew goes: the layer is not as it was.
    fn forget(&mut self) {
        self.frames.clear();
        self.lights.clear();
        self.lights_frame = -1;
        self.serial = 0;
    }
}
/// The kept tracks (newest last) and the last serial handed out.
static STEADY_KEPT: std::sync::Mutex<(Vec<SteadyTrack>, u64)> = std::sync::Mutex::new((Vec::new(), 0));
/// What is known of frames first .. last for `key`, copied out to be worked on.
/// From the track that saw frame `frame` come in as `thumb` (with no picture to
/// go by, one that saw the frame at all); failing that, from one that saw
/// another of these frames come in as the layer draws it now; else from nothing.
fn take_steady<F: FnMut(i64) -> Option<SteadyThumb>>(
    key: u64,
    frame: i64,
    thumb: Option<&SteadyThumb>,
    first: i64,
    last: i64,
    mut thumb_at: F,
) -> SteadyTrack {
    let mut probes: Vec<(u64, i64, SteadyThumb)> = Vec::new();
    let mut chosen = 0u64;
    {
        let kept = STEADY_KEPT.lock().unwrap_or_else(|e| e.into_inner());
        for t in kept.0.iter().rev() {
            if t.key != key {
                continue;
            }
            if let Some(there) = t.frames.get(&frame).filter(|s| s.has_thumb) {
                if thumb.map_or(true, |thumb| steady_same(&there.thumb, thumb)) {
                    chosen = t.serial;
                    break;
                }
                continue; // this frame seen otherwise
            }
            if thumb.is_none() || probes.len() >= 2 {
                continue;
            }
            // The frame it saw nearest this one, among those wanted.
            let mut nearest: Option<(i64, SteadyThumb)> =
                t.frames.range(frame..).take_while(|(&k, _)| k <= last).find(|(_, s)| s.has_thumb).map(|(&k, s)| (k, s.thumb));
            if let Some((&k, s)) = t.frames.range(..frame).rev().take_while(|(&k, _)| k >= first).find(|(_, s)| s.has_thumb) {
                if nearest.map_or(true, |(at, _)| frame - k <= at - frame) {
                    nearest = Some((k, s.thumb));
                }
            }
            if let Some((at, seen)) = nearest {
                probes.push((t.serial, at, seen));
            }
        }
    }
    if chosen == 0 {
        for (serial, at, seen) in &probes {
            if thumb_at(*at).is_some_and(|now| steady_same(&now, seen)) {
                chosen = *serial;
                break;
            }
        }
    }
    let mut window = SteadyTrack::new(key);
    if chosen == 0 {
        return window;
    }
    let mut kept = STEADY_KEPT.lock().unwrap_or_else(|e| e.into_inner());
    for track in kept.0.iter_mut() {
        if track.serial != chosen {
            continue;
        }
        window.serial = chosen;
        if first <= last {
            for (&k, &seen) in track.frames.range(first..=last) {
                window.frames.entry(k).or_insert(seen);
            }
        }
        if track.lights_frame >= first && track.lights_frame <= last && !track.lights.is_empty() {
            window.lights = std::mem::take(&mut track.lights);
            window.lights_frame = track.lights_frame;
            track.lights_frame = -1;
        }
        break;
    }
    window
}
fn merge_seen(mine: &mut SteadySeen, seen: &SteadySeen) {
    if seen.has_thumb {
        mine.thumb = seen.thumb;
        mine.has_thumb = true;
    }
    if seen.has_move {
        mine.moved = seen.moved;
        mine.has_move = true;
    }
}
/// The frames worked on, kept again: into the track they came from, and any
/// other of their key that agrees with them wherever both saw a frame.
fn keep_steady(mut window: SteadyTrack) {
    let mut guard = STEADY_KEPT.lock().unwrap_or_else(|e| e.into_inner());
    let (kept, serial) = &mut *guard;
    let mut into: Option<SteadyTrack> = None;
    let mut i = 0;
    while i < kept.len() {
        let other = &kept[i];
        let mut overlap = window.serial != 0 && other.serial == window.serial;
        let mut agree = other.key == window.key;
        if agree {
            for (frame, seen) in &window.frames {
                if !seen.has_thumb {
                    continue;
                }
                let Some(theirs) = other.frames.get(frame).filter(|s| s.has_thumb) else { continue };
                overlap = true;
                if !steady_same(&theirs.thumb, &seen.thumb) {
                    agree = false;
                    break;
                }
            }
        }
        if !overlap || !agree {
            i += 1;
            continue;
        }
        let mut taken = kept.remove(i);
        match &mut into {
            None => into = Some(taken),
            Some(into) => {
                for (&frame, seen) in &taken.frames {
                    let mine = into.frames.entry(frame).or_default();
                    if !mine.has_thumb && seen.has_thumb {
                        mine.thumb = seen.thumb;
                        mine.has_thumb = true;
                    }
                    if !mine.has_move && seen.has_move {
                        mine.moved = seen.moved;
                        mine.has_move = true;
                    }
                }
                if into.lights.is_empty() && !taken.lights.is_empty() {
                    into.lights = std::mem::take(&mut taken.lights);
                    into.lights_frame = taken.lights_frame;
                }
            }
        }
    }
    let mut into = into.unwrap_or_else(|| {
        *serial += 1;
        let mut fresh = SteadyTrack::new(window.key);
        fresh.serial = *serial;
        fresh
    });
    for (&frame, seen) in &window.frames {
        merge_seen(into.frames.entry(frame).or_default(), seen);
    }
    if window.lights_frame >= 0 && !window.lights.is_empty() {
        into.lights = std::mem::take(&mut window.lights);
        into.lights_frame = window.lights_frame;
    }
    kept.push(into);
    let mut total: usize = kept.iter().map(|t| t.frames.len()).sum();
    while kept.len() > 1 && (kept.len() > 6 || total > 40000) {
        total -= kept[0].frames.len();
        kept.remove(0);
    }
}
/// What the moves are measured with besides the frames.
fn steady_key(width: i32, height: i32, reach: f64, context: &Context) -> u64 {
    let mut h: u64 = 1469598103934665603;
    let mut mix = |x: f64| {
        for byte in x.to_bits().to_le_bytes() {
            h = (h ^ u64::from(byte)).wrapping_mul(1099511628211);
        }
    };
    mix(5.25); // Steady Footage's own, apart from any other effect's keys
    mix(f64::from(width));
    mix(f64::from(height));
    mix(reach);
    mix(context.scale);
    mix(context.box_x);
    mix(context.box_y);
    mix(context.box_width);
    mix(context.box_height);
    h
}
/// Four equations in four unknowns; None where they do not settle one answer.
fn steady_solve(mut m: [[f64; 5]; 4]) -> Option<[f64; 4]> {
    for c in 0..4 {
        let mut pivot = c;
        for r in c + 1..4 {
            if m[r][c].abs() > m[pivot][c].abs() {
                pivot = r;
            }
        }
        if m[pivot][c].abs() < 1e-12 {
            return None;
        }
        if pivot != c {
            m.swap(c, pivot);
        }
        for r in 0..4 {
            if r == c {
                continue;
            }
            let f = m[r][c] / m[c][c];
            for k in c..5 {
                m[r][k] -= f * m[c][k];
            }
        }
    }
    let mut out = [0.0; 4];
    for c in 0..4 {
        out[c] = m[c][4] / m[c][c];
    }
    Some(out)
}
/// The one move, turn and size taking the blocks of `now` to where `field`
/// found them in `before`, turned round. Each block counts by how much there
/// is in it to match, and by how near it lies to the fit.
fn steady_fit(field: &MotionField, plane: &LightPlane, apart: f64, cx: f64, cy: f64) -> SteadyMove {
    struct Point {
        ux: f64,
        uy: f64,
        vx: f64,
        vy: f64,
        texture: f64,
    }
    let mut points: Vec<Point> = Vec::new();
    let ring = field.cols >= 5 && field.rows >= 5;
    for r in 0..field.rows {
        for c in 0..field.cols {
            if ring && (r == 0 || c == 0 || r == field.rows - 1 || c == field.cols - 1) {
                continue;
            }
            let (x0, y0) = (c * MOTION_GRID, r * MOTION_GRID);
            let (mut sum, mut squares) = (0.0f64, 0.0f64);
            let mut taken = 0;
            for y in y0..min(y0 + MOTION_GRID, plane.h) {
                for x in x0..min(x0 + MOTION_GRID, plane.w) {
                    let l = f64::from(plane.v[y as usize * plane.w as usize + x as usize]);
                    sum += l;
                    squares += l * l;
                    taken += 1;
                }
            }
            if taken < 4 {
                continue;
            }
            let mean = sum / f64::from(taken);
            let spread = max(0.0, squares / f64::from(taken) - mean * mean);
            let texture = spread / (spread + 1e-4);
            if texture < 1e-3 {
                continue;
            }
            let k = r as usize * field.cols as usize + c as usize;
            let px = (f64::from(c) + 0.5) * f64::from(MOTION_GRID) * apart;
            let py = (f64::from(r) + 0.5) * f64::from(MOTION_GRID) * apart;
            points.push(Point {
                ux: px - cx,
                uy: py - cy,
                vx: px + f64::from(field.dx[k]) * apart - cx,
                vy: py + f64::from(field.dy[k]) * apart - cy,
                texture,
            });
        }
    }
    if points.len() < 6 {
        return SteadyMove::default();
    }
    let mut weight = vec![1.0f64; points.len()];
    let mut residual = vec![0.0f64; points.len()];
    let (mut a, mut b, mut tx, mut ty) = (1.0f64, 0.0f64, 0.0f64, 0.0f64);
    for _ in 0..8 {
        let mut m = [[0.0f64; 5]; 4];
        for (q, &trust) in points.iter().zip(&weight) {
            let w = q.texture * trust;
            if w <= 0.0 {
                continue;
            }
            for one in [[q.ux, -q.uy, 1.0, 0.0, q.vx], [q.uy, q.ux, 0.0, 1.0, q.vy]] {
                for j in 0..4 {
                    for k in 0..5 {
                        m[j][k] += w * one[j] * one[k];
                    }
                }
            }
        }
        let Some(fit) = steady_solve(m) else { break };
        [a, b, tx, ty] = fit;
        for (q, out) in points.iter().zip(residual.iter_mut()) {
            *out = hypot_c(a * q.ux - b * q.uy + tx - q.vx, b * q.ux + a * q.uy + ty - q.vy);
        }
        let mut sorted = residual.clone();
        sorted.sort_unstable_by(|x, y| x.partial_cmp(y).unwrap_or(std::cmp::Ordering::Equal));
        let cut = 4.685 * max(0.25 * apart, 1.4826 * sorted[sorted.len() / 2]);
        for (w, &r) in weight.iter_mut().zip(&residual) {
            let u = r / cut;
            *w = if u < 1.0 { (1.0 - u * u) * (1.0 - u * u) } else { 0.0 };
        }
    }
    let size = hypot_c(a, b);
    if !(size > 0.5 && size < 2.0) || !tx.is_finite() || !ty.is_finite() {
        return SteadyMove::default();
    }
    // `now` to `before` was a, b, tx, ty; `before` to `now` is the way back.
    let square = a * a + b * b;
    SteadyMove { x: -(a * tx + b * ty) / square, y: -(a * ty - b * tx) / square, turn: -b.atan2(a), grow: -size.ln() }
}
/// How far a frame must be zoomed in, about the box's middle, for the box to
/// stay covered by its picture once moved by `c`: 1 when it is already.
fn steady_zoom_needed(c: SteadyMove, width: f64, height: f64) -> f64 {
    let cs = (-c.turn).cos() * (-c.grow).exp();
    let sn = (-c.turn).sin() * (-c.grow).exp();
    let covered = |z: f64| {
        for corner in 0..4 {
            let ux = (if corner & 1 != 0 { 0.5 } else { -0.5 }) * width / z - c.x;
            let uy = (if corner & 2 != 0 { 0.5 } else { -0.5 }) * height / z - c.y;
            let (vx, vy) = (cs * ux - sn * uy, sn * ux + cs * uy);
            if vx.abs() > width / 2.0 + 1e-6 || vy.abs() > height / 2.0 + 1e-6 {
                return false;
            }
        }
        true
    };
    if covered(1.0) {
        return 1.0;
    }
    if !covered(4.0) {
        return 4.0;
    }
    let (mut lo, mut hi) = (1.0f64, 4.0f64);
    for _ in 0..40 {
        let mid = (lo + hi) / 2.0;
        if covered(mid) {
            hi = mid;
        } else {
            lo = mid;
        }
    }
    hi
}
/// The part of the raster the picture is in.
#[derive(Clone, Copy)]
struct SteadySpan {
    x0: i32,
    y0: i32,
    x1: i32,
    y1: i32,
}
/// The box's whole pixels, and past them whatever the effects before this one
/// drew there.
fn steady_span(px: &[f32], width: i32, height: i32, area: Area) -> SteadySpan {
    let mut s = SteadySpan {
        x0: clamp(trunc_f64_i32((area.x + 1e-6).floor()), 0, width),
        y0: clamp(trunc_f64_i32((area.y + 1e-6).floor()), 0, height),
        x1: clamp(trunc_f64_i32((area.x + area.w - 1e-6).ceil()), 0, width),
        y1: clamp(trunc_f64_i32((area.y + area.h - 1e-6).ceil()), 0, height),
    };
    let opaque = |x: i32, y: i32| px[(y as usize * width as usize + x as usize) * 4 + 3] > 0.0;
    let shows = |y: i32| (0..width).any(|x| opaque(x, y));
    if let Some(y) = (0..s.y0).find(|&y| shows(y)) {
        s.y0 = y;
    }
    if let Some(y) = (s.y1..height).rev().find(|&y| shows(y)) {
        s.y1 = y + 1;
    }
    for y in s.y0..s.y1 {
        if let Some(x) = (0..s.x0).find(|&x| opaque(x, y)) {
            s.x0 = x;
        }
        if let Some(x) = (s.x1..width).rev().find(|&x| opaque(x, y)) {
            s.x1 = x + 1;
        }
    }
    if s.x1 <= s.x0 || s.y1 <= s.y0 {
        s = SteadySpan { x0: 0, y0: 0, x1: width, y1: height };
    }
    s
}
/// The picture at (x, y) by Catmull-Rom weights; beyond its span held,
/// mirrored, or clear.
#[inline(always)]
fn steady_sample(px: &[f32], width: i32, span: SteadySpan, x: f64, y: f64, edges: i32) -> [f32; 4] {
    let mut sum = [0.0f32; 4];
    // Nowhere sensible (a fit gone wrong): nothing.
    if !(x.abs() < 1e7) || !(y.abs() < 1e7) {
        return sum;
    }
    let (x, y) = (x - 0.5, y - 0.5);
    let (fx, fy) = (x.floor(), y.floor());
    let (ix, iy) = (trunc_f64_i32(fx), trunc_f64_i32(fy));
    let weights = |u: f64| {
        let (u2, u3) = (u * u, u * u * u);
        [
            (0.5 * (-u3 + 2.0 * u2 - u)) as f32,
            (0.5 * (3.0 * u3 - 5.0 * u2 + 2.0)) as f32,
            (0.5 * (-3.0 * u3 + 4.0 * u2 + u)) as f32,
            (0.5 * (u3 - u2)) as f32,
        ]
    };
    let (wx, wy) = (weights(x - fx), weights(y - fy));
    // All sixteen taps inside the picture, as nearly all are: read straight.
    if ix - 1 >= span.x0 && iy - 1 >= span.y0 && ix + 2 < span.x1 && iy + 2 < span.y1 {
        let down = width as usize * 4;
        let mut at = ((iy - 1) as usize * width as usize + (ix - 1) as usize) * 4;
        for j in 0..4 {
            let line = &px[at..at + 16];
            for k in 0..4 {
                let mut across = 0.0f32;
                for i in 0..4 {
                    across += line[i * 4 + k] * wx[i];
                }
                sum[k] += across * wy[j];
            }
            at += down;
        }
        return sum;
    }
    // A tap's pixel, or none (clear beyond the picture).
    let place = |at: i32, low: i32, high: i32| -> Option<i32> {
        if at >= low && at < high {
            return Some(at);
        }
        if edges == SF_CLEAR_EDGES {
            return None;
        }
        if edges == SF_MIRROR_EDGES {
            let size = high - low;
            let period = 2 * size;
            let mut m = (at - low) % period;
            if m < 0 {
                m += period;
            }
            return Some(low + if m < size { m } else { period - 1 - m });
        }
        Some(clamp(at, low, high - 1))
    };
    let mut xs = [None; 4];
    let mut ys = [None; 4];
    for i in 0..4 {
        xs[i] = place(ix - 1 + i as i32, span.x0, span.x1);
        ys[i] = place(iy - 1 + i as i32, span.y0, span.y1);
    }
    for j in 0..4 {
        let Some(row) = ys[j] else { continue };
        let line = row as usize * width as usize * 4;
        let mut across = [0.0f32; 4];
        for i in 0..4 {
            if let Some(column) = xs[i] {
                let at = line + column as usize * 4;
                for k in 0..4 {
                    across[k] += px[at + k] * wx[i];
                }
            }
        }
        for k in 0..4 {
            sum[k] += across[k] * wy[j];
        }
    }
    sum
}
unsafe extern "C" fn steady_inert(_: *const f32, _: i32) -> i32 {
    0
}
unsafe extern "C" fn steady_varies(_: *const f32, _: i32) -> i32 {
    1
}
unsafe extern "C" fn steady_process(
    pixels: *mut c_void,
    width: i32,
    height: i32,
    stride: i32,
    v: *const f32,
    n: i32,
    raw: *const Context,
) -> i32 {
    let Some(context) = Context::read(raw) else { return 1 };
    if context.depth != 32 {
        return 1;
    }
    if width < 16 || height < 16 || !context.frame.is_finite() {
        return 0;
    }
    // Nothing to measure where the host gives no other moments.
    if (context.struct_size as usize) < std::mem::offset_of!(Context, times_host) + std::mem::size_of::<*const c_void>()
        || context.layer_picture_at.is_none()
    {
        return 0;
    }
    let s = steady_settings(values(v, n));
    let at = context.frame;
    // Between two frames the correction goes from the one's to the other's.
    let mut f0 = at.floor() as i64;
    let mut part = at - f0 as f64;
    if part > 1.0 - 1e-3 {
        f0 += 1;
        part = 0.0;
    }
    if part < 1e-3 {
        part = 0.0;
    }
    if f0 < 0 {
        f0 = 0;
        part = 0.0;
    }
    let f1 = if part > 0.0 { f0 + 1 } else { f0 };
    let half = s.half;
    let hide = s.edges == SF_ZOOM_TO_HIDE;
    // The frames whose corrections are needed (Zoom to Hide looks at those
    // either side), and the moves those take: from frame lo - 1 on to hi.
    let ga = max(0, f0 - if hide { half } else { 0 });
    let gb = f1 + if hide { half } else { 0 };
    let held = clamp(s.hold, gb - STEADY_FURTHEST, ga + STEADY_FURTHEST);
    let lo = if s.result == SF_HOLD_STILL { min(held, ga) + 1 } else { max(0, ga - half) + 1 };
    let hi = if s.result == SF_HOLD_STILL { max(held, gb) } else { gb + half };
    let count = width as usize * height as usize;
    let rows = Pixels::new(pixels, stride);
    let mut handed = vec![0f32; count * 4];
    copy_in(rows, width, height, &mut handed);
    let handed: &[f32] = &handed;
    let mut drawn = vec![0f32; count * 4];
    // The layer at frame g: as it was handed over when g is the frame drawn,
    // otherwise drawn by the host. None where it cannot be had.
    let picture_at = |g: i64, drawn: &mut [f32]| -> Option<bool> {
        if g == f0 && part == 0.0 {
            return Some(true);
        }
        // SAFETY: the context as the host gave it, still valid.
        unsafe { moment_picture(raw, &context, g as f64 - at, drawn, width) }.then_some(false)
    };
    let scale = scale_of(&context);
    let levels = steady_levels(width, height, s.reach * scale);
    let here = steady_thumb(handed, width, height);
    let mut track = take_steady(
        steady_key(width, height, s.reach, &context),
        f0,
        if part == 0.0 { Some(&here) } else { None },
        lo - 1,
        hi,
        #[inline(always)] |g| picture_at(g, &mut drawn).map(|own| steady_thumb(if own { handed } else { &drawn }, width, height)),
    );
    if part == 0.0 {
        let seen = track.frames.entry(f0).or_default();
        if seen.has_thumb && !steady_same(&seen.thumb, &here) {
            track.forget();
        }
        let seen = track.frames.entry(f0).or_default();
        seen.thumb = here;
        seen.has_thumb = true;
    }
    let area = box_of(&context, width, height);
    let (cx, cy) = (area.x + area.w / 2.0, area.y + area.h / 2.0);
    // The moves not known yet, measured from the frames drawn in turn. A frame
    // coming in unlike the track saw it means the layer has changed: what the
    // track knows goes, once, and is measured again.
    let mut cleared = false;
    // 0: cannot be had; 1: its lights; 2: start again.
    let mut look = |g: i64, track: &mut SteadyTrack, lights: &mut Vec<LightPlane>| -> i32 {
        let Some(own) = picture_at(g, &mut drawn) else { return 0 };
        let picture: &[f32] = if own { handed } else { &drawn };
        let thumb = steady_thumb(picture, width, height);
        if track.frames.get(&g).is_some_and(|s| s.has_thumb && !steady_same(&s.thumb, &thumb)) && !cleared {
            cleared = true;
            track.forget();
            if part == 0.0 {
                let seen = track.frames.entry(f0).or_default();
                seen.thumb = here;
                seen.has_thumb = true;
            }
            return 2;
        }
        let seen = track.frames.entry(g).or_default();
        seen.thumb = thumb;
        seen.has_thumb = true;
        *lights = mosh_lights(picture, width, height, &levels, &context);
        1
    };
    let mut last_lights: Vec<LightPlane> = Vec::new();
    let mut last_frame = -1i64;
    let mut k = lo;
    while k <= hi {
        if track.frames.get(&k).is_some_and(|s| s.has_move) {
            k += 1;
            continue;
        }
        if last_frame != k - 1 {
            if track.lights_frame == k - 1 && !track.lights.is_empty() {
                // The frame before, measured last time: its lights were kept.
                last_lights = std::mem::take(&mut track.lights);
                track.lights_frame = -1;
            } else {
                match look(k - 1, &mut track, &mut last_lights) {
                    0 => return 0,
                    2 => {
                        last_frame = -1;
                        k = lo;
                        continue;
                    }
                    _ => {}
                }
            }
        }
        let mut lights = Vec::new();
        match look(k, &mut track, &mut lights) {
            0 => return 0,
            2 => {
                last_frame = -1;
                k = lo;
                continue;
            }
            _ => {}
        }
        let moved = steady_fit(
            &mosh_motion(&lights, &last_lights, &levels, &context),
            &lights[levels.first as usize],
            f64::from(1 << levels.first),
            cx,
            cy,
        );
        let seen = track.frames.entry(k).or_default();
        seen.moved = moved;
        seen.has_move = true;
        last_lights = lights;
        last_frame = k;
        k += 1;
    }
    if last_frame >= 0 && !last_lights.is_empty() {
        track.lights = last_lights;
        track.lights_frame = last_frame;
    }
    // The content's path from frame lo - 1 on.
    let mut path = vec![SteadyMove::default(); (hi - lo + 2) as usize];
    for k in lo..=hi {
        let moved = track.frames.entry(k).or_default().moved;
        path[(k - lo + 1) as usize] = path[(k - lo) as usize].plus(moved);
    }
    keep_steady(track);
    let path_at = |g: i64| path[(g - (lo - 1)) as usize];
    // How far frame g's content is moved to where a steadier camera -- the path
    // smoothed, or held at its frame -- would have it.
    let sigma = max(0.5, half as f64 / 2.0);
    let correction_at = |g: i64| {
        let mut c = if s.result == SF_HOLD_STILL {
            path_at(held).minus(path_at(g))
        } else {
            let mut sum = SteadyMove::default();
            let mut total = 0.0f64;
            for j in max(0, g - half)..=g + half {
                let u = (j - g) as f64 / sigma;
                let w = (-0.5 * u * u).exp();
                sum = sum.plus(path_at(j).minus(path_at(g)).times(w));
                total += w;
            }
            sum.times(1.0 / total)
        };
        if s.steadies == SF_POSITION {
            c.turn = 0.0;
        }
        if s.steadies != SF_EVERYTHING {
            c.grow = 0.0;
        }
        c
    };
    // Zoom to Hide: zoomed in at each frame as far as any frame near it needs,
    // that need fading with how far off it is.
    let mut needs = Vec::new();
    if hide {
        for g in ga..=gb {
            needs.push(steady_zoom_needed(correction_at(g), area.w, area.h));
        }
    }
    let zoom_at = |f: i64| {
        let mut z = 1.0f64;
        for g in max(0, f - half)..=f + half {
            let off = (g - f).abs() as f64 / (half + 1) as f64;
            z = max(z, 1.0 + (needs[(g - ga) as usize] - 1.0) * (0.5 + 0.5 * (PI * off).cos()));
        }
        z
    };
    let c0 = correction_at(f0);
    let c1 = if part > 0.0 { correction_at(f1) } else { c0 };
    let c = c0.times(1.0 - part).plus(c1.times(part));
    let zoom = s.zoom * if hide { zoom_at(f0) * (1.0 - part) + (if part > 0.0 { zoom_at(f1) } else { zoom_at(f0) }) * part } else { 1.0 };
    if c.x.abs() < 1e-4 && c.y.abs() < 1e-4 && c.turn.abs() < 1e-7 && c.grow.abs() < 1e-7 && (zoom - 1.0).abs() < 1e-9 {
        return 0;
    }
    // Each pixel from where the corrected, zoomed frame has it.
    let shrink = (-c.grow).exp();
    let cs = (-c.turn).cos();
    let sn = (-c.turn).sin();
    let (mxx, mxy) = (shrink * cs / zoom, -shrink * sn / zoom);
    let (myx, myy) = (shrink * sn / zoom, shrink * cs / zoom);
    let ox = cx - shrink * (cs * c.x - sn * c.y);
    let oy = cy - shrink * (sn * c.x + cs * c.y);
    let edges = if s.edges == SF_ZOOM_TO_HIDE { SF_HOLD_EDGES } else { s.edges };
    let span = steady_span(handed, width, height, area);
    let w = width as usize;
    for_rows(&context, height, #[inline(always)] |begin, end| {
        for y in begin..end {
            // SAFETY: row y of the picture, this worker's alone.
            let out = unsafe { rows.floats(y, w * 4) };
            if y < span.y0 || y >= span.y1 {
                out.fill(0.0);
                continue;
            }
            out[..span.x0 as usize * 4].fill(0.0);
            out[span.x1 as usize * 4..].fill(0.0);
            let qy = f64::from(y) + 0.5 - cy;
            for x in span.x0..span.x1 {
                let qx = f64::from(x) + 0.5 - cx;
                let o = steady_sample(handed, width, span, mxx * qx + mxy * qy + ox, myx * qx + myy * qy + oy, edges);
                let a = clamp(o[3], 0.0, 1.0);
                let at = x as usize * 4;
                out[at] = clamp(o[0], 0.0, a);
                out[at + 1] = clamp(o[1], 0.0, a);
                out[at + 2] = clamp(o[2], 0.0, a);
                out[at + 3] = a;
            }
        }
    });
    0
}
static STEADY_PARAMETERS: Shared<[Parameter; 7]> = Shared([
    still(choice(c"result", c"Steady", c"Smooth Motion\nHold Still", 2, 0)),
    still(number(c"smooth", c"Smooth Over", 2.0, 240.0, 30.0, 1.0, Some(c" frames"), None)),
    still(choice(c"steadies", c"Steadies", c"Position\nPosition and Turn\nPosition, Turn and Size", 3, 2)),
    still(choice(c"edges", c"Edges", c"Zoom to Hide\nHold Edges\nMirror Edges\nClear", 4, 0)),
    still(number(c"zoom", c"Zoom", 100.0, 400.0, 100.0, 1.0, Some(c" %"), None)),
    still(number(c"hold", c"Hold Frame", 0.0, 100000.0, 0.0, 1.0, None, None)),
    still(number(c"reach", c"Largest Move", 4.0, 256.0, 64.0, 1.0, Some(c" px"), None)),
]);
unsafe extern "C" fn steady_controls(v: *const f32, n: i32, parameter: i32) -> u32 {
    let hold_still = lround(value(values(v, n), 0, 0.0)) == SF_HOLD_STILL;
    match parameter {
        5 if !hold_still => WFX_CONTROL_HIDDEN,
        1 if hold_still => WFX_CONTROL_HIDDEN,
        _ => 0,
    }
}
static STEADY_HELP: Shared<[*const c_char; 7]> = Shared([
    c"Smooth Motion keeps the camera's own move, only steadier; Hold Still keeps the framing of Hold Frame, as if the camera stood on a tripod".as_ptr(),
    c"How many frames the camera's path is smoothed over: more is steadier, and floats more".as_ptr(),
    c"Which of the camera's wobbles are taken out: where it points, how it tips, and how near it comes".as_ptr(),
    c"What fills the edges the picture moves away from: a zoom just large enough, eased over the frames near each, that none shows; the picture's edge held out; the picture mirrored; or nothing".as_ptr(),
    c"Enlarges the steadied picture further, about its middle".as_ptr(),
    c"Hold Still: the frame of the layer whose framing is kept (the layer's own first frame is 0). Frames far from it take a while the first time, as the way there is measured".as_ptr(),
    c"The furthest the picture is looked for from one frame to the next, in layer pixels: raise it for hard shakes, lower it for speed".as_ptr(),
]);

// ---- Text Along Path ---------------------------------------------------------
// A text's lines bent onto a path -- a circle about the layer's middle, or one
// of its masks -- each letter standing on it and turned the way it runs. The
// host places the letters (it knows where each one is; an effect sees only
// pixels), so there is nothing to do here.
unsafe extern "C" fn text_path_inert(_: *const f32, _: i32) -> i32 {
    1
}
unsafe extern "C" fn text_path_process(_: *mut c_void, _: i32, _: i32, _: i32, _: *const f32, _: i32, _: *const Context) -> i32 {
    0
}
unsafe extern "C" fn text_path_controls(v: *const f32, n: i32, parameter: i32) -> u32 {
    let circle = lround(value(values(v, n), 0, 0.0)) == 0;
    match parameter {
        1 if circle => WFX_CONTROL_HIDDEN,
        2 if !circle => WFX_CONTROL_HIDDEN,
        _ => 0,
    }
}
static TEXT_PATH_PARAMETERS: Shared<[Parameter; 8]> = Shared([
    choice(c"shape", c"Path", c"Circle\nMask", 2, 0),
    mask(c"mask", c"Mask", false, None),
    number(c"radius", c"Radius", 1.0, 20000.0, 200.0, 1.0, Some(c" px"), None),
    number(c"shift", c"Shift", -10000.0, 10000.0, 0.0, 0.1, Some(c" %"), None),
    number(c"lift", c"Lift", -2000.0, 2000.0, 0.0, 0.5, Some(c" px"), None),
    toggle(c"reverse", c"Reverse", false, None),
    toggle(c"upright", c"Keep Upright", false, None),
    toggle(c"spread", c"Spread Evenly", false, None),
]);
static TEXT_PATH_HELP: Shared<[*const c_char; 8]> = Shared([
    c"What the letters stand on. Circle: a ring about the layer's middle, the text centred on its top. Mask: one of the text layer's own masks, which then guides the letters rather than cutting the layer".as_ptr(),
    c"Which of the layer's masks the letters follow, from its first point to its last; a mask drawn open with the Pen is followed open, its ends running on straight".as_ptr(),
    c"How big the ring is, from its middle to where the letters stand".as_ptr(),
    c"Moves the text along the path: 100% is once round the ring, or the whole length of the mask. Key it and the letters run along the path".as_ptr(),
    c"Raises the letters off the path, towards their tops (below 0, the other way)".as_ptr(),
    c"Runs the path the other way: on a circle the text goes along the bottom of the ring, upright, inside it".as_ptr(),
    c"Every letter stays upright rather than turning the way the path runs".as_ptr(),
    c"Each line stretched or squeezed to fill the path once: round a ring the end of the text meets its start".as_ptr(),
]);

const MOVED: u32 = WFX_PREMULTIPLIED;
const WHOLE: u32 = WFX_PREMULTIPLIED | WFX_WHOLE_LAYER;
const fn effect(
    id: &'static CStr,
    category: &'static CStr,
    flags: u32,
    parameters: &'static [Parameter],
    process: wavy_sdk::Process,
    shader: *const c_char,
    help: *const *const c_char,
) -> Effect {
    let mut e = Effect::new(id, id, category, 4, flags, parameters);
    e.process = Some(process);
    e.shader = shader;
    e.flags |= wavy_sdk::WFX_CARD;
    e.help = help;
    e
}

static EFFECTS: Shared<[Effect; 27]> = Shared(wavy_sdk::going_by_the_box([
    Effect {
        inert: Some(glitch_inert),
        varies: Some(glitch_varies),
        reach: Some(glitch_reach),
        reads: Some(reads_like!(glitch_reach)),
        ..effect(
            c"Glitch",
            c"Music Video",
            MOVED | WFX_MOVES_ALONE,
            &GLITCH_PARAMETERS.0,
            glitch_process,
            text(GLITCH_SHADER),
            GLITCH_HELP.0.as_ptr(),
        ).halves()
    },
    Effect {
        inert: Some(shake_inert),
        varies: Some(shake_varies),
        reach: Some(shake_reach),
        reads_beneath: Some(shake_reads_beneath),
        ..effect(
            c"Shake",
            c"Music Video",
            WHOLE | WFX_MOVES_ALONE,
            &SHAKE_PARAMETERS.0,
            shake_process,
            text(SHAKE_SHADER),
            SHAKE_HELP.0.as_ptr(),
        ).at_any_size_inside().halves()
    },
    Effect {
        control_state: Some(mirror_control_state),
        reads_beneath: Some(mirror_reads_beneath),
        ..effect(c"Mirror", c"Music Video", WHOLE, &MIRROR_PARAMETERS.0, mirror_process, text(MIRROR_SHADER), MIRROR_HELP.0.as_ptr()).at_any_size_inside().halves()
    },
    effect(c"Kaleidoscope", c"Music Video", WHOLE, &KALEIDO_PARAMETERS.0, kaleido_process, text(KALEIDO_SHADER), KALEIDO_HELP.0.as_ptr()).halves(),
    Effect {
        varies: Some(tunnel_varies),
        control_state: Some(tunnel_controls),
        help: TUNNEL_HELP.0.as_ptr(),
        process: Some(tunnel_process),
        shader: text(TUNNEL_SHADER),
        ..Effect::new(c"Tunnel", c"Tunnel", c"Music Video", 4, WHOLE | WFX_MOVES_ALONE, &TUNNEL_PARAMETERS.0)
    },
    Effect {
        varies: Some(nest_varies),
        help: NEST_HELP.0.as_ptr(),
        process: Some(nest_process),
        shader: text(NEST_SHADER),
        ..Effect::new(c"Infinite Zoom", c"Infinite Zoom", c"Music Video", 4, WHOLE | WFX_MOVES_ALONE | wavy_sdk::WFX_CARD, &NEST_PARAMETERS.0).at_any_size_inside().halves()
    },
    Effect {
        inert: Some(pixelate_inert),
        reads: Some(pixelate_reads),
        shader_passes: Some(pixelate_shader_passes),
        ..effect(c"Pixelate", c"Music Video", WHOLE, &PIXELATE_PARAMETERS.0, pixelate_process, text(PIXELATE_SHADER), PIXELATE_HELP.0.as_ptr()).halves()
    },
    Effect {
        help: HONEY_HELP.0.as_ptr(),
        process: Some(honey_process),
        shader: text(HONEY_SHADER),
        shader_passes: Some(honey_shader_passes),
        reads: Some(honey_reads),
        ..Effect::new(c"Honeycomb", c"Honeycomb", c"Stylize", 4, WHOLE | wavy_sdk::WFX_CARD, &HONEY_PARAMETERS.0).halves()
    },
    Effect {
        inert: Some(directional_inert),
        reach: Some(directional_reach),
        reads: Some(directional_reads),
        shader_passes: Some(directional_shader_passes),
        ..effect(
            c"Directional Blur",
            c"Blur & Sharpen",
            MOVED,
            &DIRECTIONAL_PARAMETERS.0,
            directional_process,
            text(DIRECTIONAL_SHADER),
            DIRECTIONAL_HELP.0.as_ptr(),
        ).at_any_size().halves().rounds_in_parts()
    },
    Effect {
        inert: Some(zoom_inert),
        reach_with_data: Some(zoom_reach_with_data),
        shader_passes: Some(zoom_shader_passes),
        ..effect(c"Zoom Blur", c"Blur & Sharpen", WHOLE, &ZOOM_PARAMETERS.0, zoom_process, text(ZOOM_SHADER), ZOOM_HELP.0.as_ptr()).at_any_size_where(zoom_any_size).halves()
    },
    Effect {
        inert: Some(sharpen_inert),
        reads: Some(sharpen_reads),
        shader_passes: Some(sharpen_shader_passes),
        ..effect(
            c"Sharpen",
            c"Blur & Sharpen",
            WFX_PREMULTIPLIED,
            &SHARPEN_PARAMETERS.0,
            sharpen_process,
            text(SHARPEN_SHADER),
            SHARPEN_HELP.0.as_ptr(),
        ).at_any_size().rounds_in_parts()
    },
    Effect {
        inert: Some(channel_blur_inert),
        reach: Some(channel_blur_reach),
        reads: Some(reads_like!(channel_blur_reach)),
        help: CHANNEL_BLUR_HELP.0.as_ptr(),
        process: Some(channel_blur_process),
        ..Effect::new(c"Channel Blur", c"Channel Blur", c"Blur & Sharpen", 4, MOVED, &CHANNEL_BLUR_PARAMETERS.0)
    },
    Effect {
        inert: Some(rays_inert),
        reach_with_data: Some(rays_reach_with_data),
        reads: Some(rays_reads),
        shader_passes: Some(rays_shader_passes),
        ..effect(c"Light Rays", c"Stylize", WFX_PREMULTIPLIED, &RAYS_PARAMETERS.0, rays_process, text(RAYS_SHADER), RAYS_HELP.0.as_ptr()).at_any_size().clear_beyond().rounds_in_parts()
    },
    Effect {
        inert: Some(speed_inert),
        varies: Some(speed_varies),
        control_state: Some(speed_control_state),
        shader_passes: Some(speed_shader_passes),
        ..effect(
            c"Speed Lines",
            c"Music Video",
            WHOLE | WFX_MOVES_ALONE,
            &SPEED_PARAMETERS.0,
            speed_process,
            text(SPEED_SHADER),
            SPEED_HELP.0.as_ptr(),
        ).halves()
    },
    Effect {
        inert: Some(sort_inert),
        varies: Some(sort_varies),
        help: SORT_HELP.0.as_ptr(),
        control_state: Some(sort_controls),
        process: Some(sort_process),
        ..Effect::new(c"Pixel Sort", c"Pixel Sort", c"Music Video", 4, WFX_WHOLE_LAYER | WFX_MOVES_ALONE, &SORT_PARAMETERS.0)
    },
    Effect {
        inert: Some(posterize_time_inert),
        ..effect(
            c"Posterize Time",
            c"Time",
            0,
            &POSTERIZE_TIME_PARAMETERS.0,
            posterize_time_process,
            std::ptr::null(),
            POSTERIZE_TIME_HELP.0.as_ptr(),
        ).at_any_size()
    },
    Effect {
        inert: Some(time_trails_inert),
        ..effect(c"Time Trails", c"Time", 0, &TIME_TRAILS_PARAMETERS.0, time_trails_process, std::ptr::null(), TIME_TRAILS_HELP.0.as_ptr())
    },
    Effect {
        inert: Some(time_displace_inert),
        varies: Some(time_displace_varies),
        control_state: Some(time_displace_controls),
        help: TIME_DISPLACE_HELP.0.as_ptr(),
        process: Some(time_displace_process),
        ..Effect::new(
            c"timeDisplace",
            c"Time Displace",
            c"Time",
            4,
            WFX_SEES_TIMES | WFX_SEES_LAYERS | WFX_MOVES_ALONE | WFX_PREMULTIPLIED,
            &TIME_DISPLACE_PARAMETERS.0,
        )
    },
    Effect {
        inert: Some(exposure_inert),
        varies: Some(exposure_varies),
        help: EXPOSURE_HELP.0.as_ptr(),
        process: Some(exposure_process),
        ..Effect::new(c"longExposure", c"Long Exposure", c"Time", 4, WFX_SEES_TIMES | WFX_MOVES_ALONE | WFX_PREMULTIPLIED, &EXPOSURE_PARAMETERS.0)
    },
    Effect {
        inert: Some(difference_inert),
        varies: Some(difference_varies),
        control_state: Some(difference_controls),
        help: DIFFERENCE_HELP.0.as_ptr(),
        process: Some(difference_process),
        ..Effect::new(
            c"frameDifference",
            c"Frame Difference",
            c"Time",
            4,
            WFX_SEES_TIMES | WFX_MOVES_ALONE | WFX_PREMULTIPLIED,
            &DIFFERENCE_PARAMETERS.0,
        )
    },
    Effect {
        inert: Some(flicker_inert),
        varies: Some(flicker_varies),
        help: FLICKER_HELP.0.as_ptr(),
        process: Some(flicker_process),
        ..Effect::new(
            c"removeFlicker",
            c"Remove Flicker",
            c"Time",
            4,
            WFX_SEES_TIMES | WFX_MOVES_ALONE | WFX_PREMULTIPLIED | WFX_WHOLE_LAYER,
            &FLICKER_PARAMETERS.0,
        )
    },
    // (These find what moves where on copies counted from the picture's corner.)
    Effect {
        inert: Some(pixel_blur_inert),
        varies: Some(pixel_blur_varies),
        reads: Some(reads_all),
        help: PIXEL_BLUR_HELP.0.as_ptr(),
        process: Some(pixel_blur_process),
        ..Effect::new(
            c"pixelMotionBlur",
            c"Pixel Motion Blur",
            c"Time",
            4,
            WFX_SEES_TIMES | WFX_MOVES_ALONE | WFX_PREMULTIPLIED | WFX_WHOLE_LAYER,
            &PIXEL_BLUR_PARAMETERS.0,
        )
    },
    Effect {
        inert: Some(datamosh_inert),
        varies: Some(datamosh_varies),
        reads: Some(reads_all),
        pressed: Some(datamosh_pressed),
        describe: Some(datamosh_describe),
        help: DATAMOSH_HELP.0.as_ptr(),
        control_state: Some(datamosh_controls),
        process: Some(datamosh_process),
        ..Effect::new(
            c"datamosh",
            c"Datamosh",
            c"Music Video",
            4,
            WFX_SEES_TIMES | WFX_MOVES_ALONE | WFX_PREMULTIPLIED | WFX_WHOLE_LAYER,
            &DATAMOSH_PARAMETERS.0,
        )
    },
    Effect {
        inert: Some(steady_inert),
        varies: Some(steady_varies),
        reads: Some(reads_all),
        help: STEADY_HELP.0.as_ptr(),
        control_state: Some(steady_controls),
        process: Some(steady_process),
        ..Effect::new(
            c"steadyFootage",
            c"Steady Footage",
            c"Noise & Distort",
            4,
            WFX_SEES_TIMES | WFX_MOVES_ALONE | WFX_PREMULTIPLIED | WFX_WHOLE_LAYER,
            &STEADY_PARAMETERS.0,
        )
    },
    Effect {
        inert: Some(shutter_fix_inert),
        varies: Some(shutter_fix_varies),
        reads: Some(reads_all),
        help: SHUTTER_FIX_HELP.0.as_ptr(),
        process: Some(shutter_fix_process),
        ..Effect::new(
            c"rollingShutterFix",
            c"Rolling Shutter Fix",
            c"Noise & Distort",
            4,
            WFX_SEES_TIMES | WFX_MOVES_ALONE | WFX_PREMULTIPLIED | WFX_WHOLE_LAYER,
            &SHUTTER_FIX_PARAMETERS.0,
        )
    },
    Effect {
        inert: Some(liquify_inert),
        pressed: Some(liquify_pressed),
        describe: Some(liquify_describe),
        help: LIQUIFY_HELP.0.as_ptr(),
        process: Some(liquify_process),
        ..Effect::new(c"liquify", c"Liquify", c"Noise & Distort", 4, WFX_PREMULTIPLIED | WFX_WHOLE_LAYER, &LIQUIFY_PARAMETERS.0).at_any_size()
    },
    Effect {
        inert: Some(text_path_inert),
        help: TEXT_PATH_HELP.0.as_ptr(),
        control_state: Some(text_path_controls),
        process: Some(text_path_process),
        ..Effect::new(c"Text Along Path", c"Text Along Path", c"Text", 4, 0, &TEXT_PATH_PARAMETERS.0).at_any_size()
    },
]));

export_effects!(EFFECTS);

#[cfg(test)]
mod tests {
    use super::*;

    fn context() -> Context {
        let mut c: Context = unsafe { std::mem::zeroed() };
        c.struct_size = std::mem::size_of::<Context>() as u32;
        c.depth = 32;
        c.scale = 1.0;
        c.seconds = 1.25;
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

    /// Half a turn and a whole one are level but for a rounding, and the lines just off
    /// the picture are read there too, for next to nothing of their worth: they are
    /// written, not left as that memory was.
    #[test]
    fn a_smear_level_but_for_a_rounding_reads_only_what_it_wrote() {
        wavy_sdk::memory::spoil(Some(0xff));
        for angle in [0.0f32, 90.0, -90.0, 180.0, -180.0, 270.0, 360.0, -360.0] {
            for (w, h) in [(211, 97), (97, 211)] {
                let (c, rw, rh, mut picture) = framed(w, h, 0, true, 0.3);
                let said = unsafe { directional_process(picture.as_mut_ptr().cast(), rw, rh, rw * 16, [angle, 60.0].as_ptr(), 2, &c) };
                assert_eq!(said, 0);
                assert!(picture.iter().all(|v| v.is_finite()), "{angle} degrees over {w}x{h}");
            }
        }
    }

    /// The layer's own picture at (x, y) of the layer, opaque: varied, so that
    /// a pattern sliding against it would show.
    fn on_layer(x: i32, y: i32, phase: f64) -> [f32; 4] {
        let k = |a: f64| (0.5 + 0.45 * a.sin()) as f32;
        let (x, y) = (f64::from(x), f64::from(y));
        [k(x * 0.71 + y * 0.23 + phase), k(x * 0.17 - y * 0.59 + 1.0 + phase), k(x * 0.43 + y * 0.31 + 2.0 - phase), 1.0]
    }
    /// A layer `w` by `h` in a raster with `room` pixels round it each way:
    /// the context, the raster's size, and the picture -- the layer's own
    /// inside its box, and round it the same carried on (`fill`) or clear.
    fn framed(w: i32, h: i32, room: i32, fill: bool, phase: f64) -> (Context, i32, i32, Vec<f32>) {
        let (rw, rh) = (w + 2 * room, h + 2 * room);
        let mut c = context();
        (c.box_x, c.box_y, c.box_width, c.box_height) = (f64::from(room), f64::from(room), f64::from(w), f64::from(h));
        let mut picture = vec![0.0f32; (rw * rh * 4) as usize];
        for y in 0..rh {
            for x in 0..rw {
                let inside = x >= room && y >= room && x < room + w && y < room + h;
                if inside || fill {
                    picture[((y * rw + x) * 4) as usize..][..4].copy_from_slice(&on_layer(x - room, y - room, phase));
                }
            }
        }
        (c, rw, rh, picture)
    }
    /// Two rasters of the same `w` by `h` layer, `room` and `more` pixels round
    /// it: bit for bit the same inside the box.
    fn same_on_the_layer(a: &[f32], room: i32, b: &[f32], more: i32, w: i32, h: i32, what: &str) {
        let (wa, wb) = (w + 2 * room, w + 2 * more);
        for y in 0..h {
            for x in 0..w {
                let pa = &a[(((y + room) * wa + x + room) * 4) as usize..][..4];
                let pb = &b[(((y + more) * wb + x + more) * 4) as usize..][..4];
                for k in 0..4 {
                    assert_eq!(pa[k].to_bits(), pb[k].to_bits(), "{what}: ({x}, {y}) channel {k}");
                }
            }
        }
    }

    /// Pixel Sort's streaks are cut where they lie on the layer: the same layer
    /// in a raster with more room round it (a glow beside it, say) is sorted
    /// into the same streaks.
    #[test]
    fn pixel_sort_cuts_its_streaks_on_the_layer_whatever_its_raster() {
        for direction in [0.0f32, 1.0] {
            // Across or Down, by brightness, every opaque pixel, in streaks of
            // up to 6 px cut at random, seed 3.
            let values = [direction, 0.0, 0.0, 100.0, 0.0, 6.0, 100.0, 0.0, 100.0, 0.0, 3.0];
            let sorted = |room: i32| {
                let (c, rw, rh, mut picture) = framed(40, 30, room, false, 0.0);
                let said = unsafe { sort_process(picture.as_mut_ptr().cast(), rw, rh, rw * 16, values.as_ptr(), 11, &c) };
                assert_eq!(said, 0);
                picture
            };
            let (a, b) = (sorted(0), sorted(7));
            assert!(a != framed(40, 30, 0, false, 0.0).3, "nothing was sorted");
            same_on_the_layer(&a, 0, &b, 7, 40, 30, &format!("direction {direction}"));
        }
    }

    /// Datamosh's blocks lie on the layer: the same layer, the same frames and
    /// the same motion in a raster with more room round it are moshed alike.
    #[test]
    fn datamosh_blocks_lie_on_the_layer_whatever_its_raster() {
        // Block Size 6, Motion 150 %, New Detail 50 %.
        let s = mosh_settings(&[0.0, 50.0, 30.0, 0.0, 45.0, 0.0, 6.0, 150.0, 50.0, 0.0, 48.0]);
        let (w, h) = (40, 32);
        let moshed = |room: i32| {
            let (c, rw, rh, built) = framed(w, h, room, true, 0.0);
            let (now, before) = (framed(w, h, room, true, 1.0).3, framed(w, h, room, true, 2.0).3);
            // The motion as it lies on the layer, a point every eight pixels.
            let (cols, rows) = ((rw + MOTION_GRID - 1) / MOTION_GRID, (rh + MOTION_GRID - 1) / MOTION_GRID);
            let mut field = MotionField { cols, rows, dx: Vec::new(), dy: Vec::new() };
            for r in 0..rows {
                for k in 0..cols {
                    let (x, y) = (f64::from(k * MOTION_GRID + MOTION_GRID / 2 - room), f64::from(r * MOTION_GRID + MOTION_GRID / 2 - room));
                    field.dx.push(((x * 0.37 + y * 0.11).sin() * 1.5) as f32);
                    field.dy.push(((x * 0.13 - y * 0.29).cos() * 1.2) as f32);
                }
            }
            let mut next = vec![0.0f32; built.len()];
            mosh_step(&built, &mut next, &now, &before, &field, 0, &s, 1.0, rw, rh, &c);
            next
        };
        // Eight pixels more room: the motion's points fall on the layer alike.
        same_on_the_layer(&moshed(8), 8, &moshed(16), 16, w, h, "datamosh");
    }

    /// One of Datamosh's blocks sits centred on the layer's middle, as
    /// Pixelate's do: a larger Block Size grows the blocks out from there.
    #[test]
    fn a_datamosh_block_sits_on_the_layers_middle() {
        for side in 2..=13 {
            for centre in [20.0, 20.5, 21.25, 3.0, 0.5, -2.5, 1000.75] {
                let edge = block_edge(centre, side);
                assert!(edge <= 0 && edge > -side, "{side} {centre}: {edge}");
                // The block holding the pixel the middle lies in.
                let k = (trunc_f64_i32(f64::floor(centre)) - edge).div_euclid(side);
                let (from, to) = (edge + k * side, edge + (k + 1) * side);
                assert!(((f64::from(from) + f64::from(to)) / 2.0 - centre).abs() <= 0.5, "{side} {centre}: {from}..{to}");
            }
        }
    }

    #[test]
    fn long_smears_both_ways_round() {
        // Directional Blur past the shear, along rows and along columns.
        let e = unsafe { &*wfxEffectAt(5) };
        for angle in [0.0f32, 30.0, 60.0, 90.0, 135.0, -100.0] {
            let mut picture: Vec<f32> = (0..37 * 23 * 4).map(|k| ((k * 31) % 97) as f32 / 97.0).collect();
            let values = [angle, 300.0];
            let said = unsafe { (e.process.unwrap())(picture.as_mut_ptr().cast(), 37, 23, 37 * 16, values.as_ptr(), 2, &context()) };
            assert_eq!(said, 0);
            assert!(picture.iter().all(|v| v.is_finite()), "{angle}");
        }
    }
}
