//! Wavy-Color.wfx: the colour-correction effects (plugins/pack_color.cpp,
//! moved term for term). All but Shadows & Lights, Auto Balance, Equalize and
//! Channel Shuffle treat each pixel on its own, keeping its alpha, so each
//! offers a span() the host can run several of in one pass, and -- all but
//! LUT Look, whose table lives in the project rather than in values -- a
//! shader body for the graphics card. Shadows & Lights changes each pixel by
//! its surroundings, and Auto Balance and Equalize by what they measure over
//! the layer, so they take the whole layer; Channel Shuffle can change alpha,
//! so it works pixel by pixel through process() and its shader.
//!
//! What is new, on purpose: Curves and Black & White looked a pixel's colour
//! up in a table by a position made from it, and a colour that was not a
//! number made a position far outside the table (int(NaN) is the lowest int)
//! -- memory read from anywhere, or the program gone. Here such a position
//! is the table's first, and the colour comes out not a number, as every
//! other effect here gives it. Shadows & Lights laid the blocks of its small
//! copy from the raster's corner, so the surroundings it reads slid over the
//! layer whenever the room round it in the raster changed; here they are laid
//! from the layer's middle.

// What wavy_lanes makes for ARM is safe to call; the processor's own on x86-64 is not.
#![cfg_attr(not(target_arch = "x86_64"), allow(unused_unsafe))]

use std::ffi::{c_char, c_void, CStr};

use wavy_lanes::*;
use wavy_sdk::noise::{any, run, whole as whole_of, Run, RUN};
use wavy_sdk::{
    choice, clamp, color, curve, divided, export_effects, for_rows, group, group_end, lround, lround_f64, max, min, number, text, toggle,
    trunc_f64_i32, trunc_i32, value, values, wheel, Context, Effect, Parameter, Pixels, Scratch, Shared, Shared32, WFX_CONTROL_DIMMED,
    WFX_PER_PIXEL, WFX_WHOLE_LAYER,
};
use wavy_sdk::{each_row, quick, stretch};

mod lut;
mod lutfile;

// ---- shared colour maths ---------------------------------------------------
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Rgb {
    r: f32,
    g: f32,
    b: f32,
}
#[derive(Clone, Copy, Debug, Default)]
struct Hsl {
    h: f32,
    s: f32,
    l: f32,
}

/// std::max({a, b, c}) and std::min({a, b, c}) as MSVC's library gives them
/// for floats (asked of it with a small program built with the same
/// compiler): the first of the highest (lowest), as max_element finds it --
/// but a value that is no number never stays, even the first.
#[inline(always)]
fn max3(a: f32, b: f32, c: f32) -> f32 {
    let mut m = a;
    if m < b || m.is_nan() {
        m = b;
    }
    if m < c || m.is_nan() {
        m = c;
    }
    m
}
#[inline(always)]
fn min3(a: f32, b: f32, c: f32) -> f32 {
    let mut m = a;
    if b < m || m.is_nan() {
        m = b;
    }
    if c < m || m.is_nan() {
        m = c;
    }
    m
}

// (Both ways are written without turning aside: every case worked out and one
// taken, so that a run of pixels is worked out several at once.)
#[inline(always)]
fn rgb_to_hsl(mut c: Rgb) -> Hsl {
    c.r = clamp(c.r, 0.0, 1.0);
    c.g = clamp(c.g, 0.0, 1.0);
    c.b = clamp(c.b, 0.0, 1.0);
    let (high, low) = (max3(c.r, c.g, c.b), min3(c.r, c.g, c.b));
    let l = (high + low) * 0.5;
    let grey = high - low < 1e-7;
    let d = if grey { 1.0 } else { high - low };
    // (g-b)/d lies within -1..1 when red is highest, so the textbook
    // fmod(.., 6) is that value itself.
    let (red, green, blue) = ((c.g - c.b) / d, (c.b - c.r) / d + 2.0, (c.r - c.g) / d + 4.0);
    let h = (if high == c.r {
        red
    } else if high == c.g {
        green
    } else {
        blue
    }) / 6.0;
    let h = if h < 0.0 { h + 1.0 } else { h };
    let s = d / (1.0 - (2.0 * l - 1.0).abs());
    Hsl { h: if grey { 0.0 } else { h }, s: if grey { 0.0 } else { s }, l }
}

/// Where on the hue circle a colour is, in sixths, and what its channels can be:
/// at the top, at the bottom, on the way up and on the way down. (Its saturation
/// and lightness lie within 0 and 1.)
#[inline(always)]
fn ends_of(h: f32, s: f32, l: f32) -> (f32, [f32; 4]) {
    let turn = h - h.floor();
    let q = if l < 0.5 { l * (1.0 + s) } else { l + s - l * s };
    let p = 2.0 * l - q;
    let scaled = turn * 6.0;
    let f = scaled - sixth_of(scaled);
    (scaled, [q, p, p + (q - p) * f, p + (q - p) * (1.0 - f)])
}
/// Which sixth of the hue circle a place on it is in, told in sixths.
#[inline(always)]
fn sixth_of(at: f32) -> f32 {
    let whole = at.floor();
    if whole < 5.0 {
        whole
    } else {
        5.0
    }
}
/// The number that sixth has; the last where a place is no number. (Asked for by
/// what it lies below, and each number a variable of its own: the compiler makes a
/// jump, or a look into a list, of anything else, and neither for several at once.)
#[inline(always)]
fn pick(at: f32, [a, b, c, d, e, f]: [f32; 6]) -> f32 {
    let own = if at < 5.0 { e } else { f };
    let own = if at < 4.0 { d } else { own };
    let own = if at < 3.0 { c } else { own };
    let own = if at < 2.0 { b } else { own };
    if at < 1.0 {
        a
    } else {
        own
    }
}

#[inline(always)]
fn luma(c: Rgb) -> f32 {
    c.r * 0.2126 + c.g * 0.7152 + c.b * 0.0722
}

/// The colours of a run of pixels, a channel after another.
type Colours = [Run; 3];
/// Runs a colour function over straight float RGBA, skipping pixels nobody can
/// see: a run of them at a time, their channels taken apart.
#[inline(always)]
fn grade_runs(p: &mut [f32], f: impl Fn(&mut Colours)) {
    let mut rest = [0.0f32; RUN * 4];
    for px in p.chunks_mut(RUN * 4) {
        // The last run may be short: made up with pixels nobody can see.
        let short = px.len() < RUN * 4;
        if short {
            rest[..px.len()].copy_from_slice(px);
            rest[px.len()..].fill(0.0);
        }
        // SAFETY: as many floats as a run has, in `px` where it is no shorter.
        let four = unsafe { &mut *(if short { rest.as_mut_ptr() } else { px.as_mut_ptr() }).cast::<[f32; RUN * 4]>() };
        let (mut c, mut alpha) = ([[0.0f32; RUN]; 3], [0.0f32; RUN]);
        for i in 0..RUN {
            c[0][i] = four[i * 4];
            c[1][i] = four[i * 4 + 1];
            c[2][i] = four[i * 4 + 2];
            alpha[i] = four[i * 4 + 3];
        }
        if !any(|i| !(alpha[i] <= 0.0)) {
            continue;
        }
        let was = c;
        f(&mut c);
        for i in 0..RUN {
            let seen = !(alpha[i] <= 0.0);
            four[i * 4] = if seen { c[0][i] } else { was[0][i] };
            four[i * 4 + 1] = if seen { c[1][i] } else { was[1][i] };
            four[i * 4 + 2] = if seen { c[2][i] } else { was[2][i] };
            four[i * 4 + 3] = alpha[i];
        }
        if short {
            px.copy_from_slice(&rest[..px.len()]);
        }
    }
}
/// The same with a function of one pixel's colour: written without turning aside,
/// it is worked out for several pixels at once.
#[inline(always)]
fn grade_span(p: &mut [f32], f: impl Fn(Rgb) -> Rgb) {
    grade_runs(
        p,
        #[inline(always)]
        |c| {
            for i in 0..RUN {
                let graded = f(Rgb { r: c[0][i], g: c[1][i], b: c[2][i] });
                c[0][i] = graded.r;
                c[1][i] = graded.g;
                c[2][i] = graded.b;
            }
        },
    );
}
/// And with one a channel at a time, of a run of them.
#[inline(always)]
fn grade_channels(p: &mut [f32], f: impl Fn(&Run) -> Run) {
    grade_runs(
        p,
        #[inline(always)]
        |c| {
            for channel in c.iter_mut() {
                *channel = f(channel);
            }
        },
    );
}

/// And with one that does next to nothing, over the pixels as they lie: taking the
/// channels apart would cost more than it. `f` is given a pixel, its colour first;
/// what it makes of the fourth is not used.
#[inline(always)]
fn grade_plainly(p: &mut [f32], f: impl Fn(__m128) -> __m128) {
    for px in p.as_chunks_mut::<4>().0 {
        // SAFETY: four floats read and written; SSE is part of x86-64.
        unsafe {
            let was = _mm_loadu_ps(px.as_ptr());
            let own = f(was);
            let unseen = _mm_cmple_ps(_mm_shuffle_ps::<0xff>(was, was), _mm_setzero_ps());
            let kept = _mm_or_ps(unseen, _mm_castsi128_ps(_mm_setr_epi32(0, 0, 0, -1)));
            _mm_storeu_ps(px.as_mut_ptr(), _mm_or_ps(_mm_and_ps(kept, was), _mm_andnot_ps(kept, own)));
        }
    }
}
/// clamp(v, 0, 1) of each: what is no number stays none.
#[inline(always)]
fn within_one(v: __m128) -> __m128 {
    // SAFETY: SSE is part of x86-64.
    unsafe { _mm_min_ps(_mm_set1_ps(1.0), _mm_max_ps(_mm_setzero_ps(), v)) }
}

/// rgb_to_hsl() for a run: its hues, saturations and lightnesses.
#[inline(always)]
fn to_hues(c: &Colours) -> Colours {
    let mut hues = [[0.0f32; RUN]; 3];
    for i in 0..RUN {
        let own = rgb_to_hsl(Rgb { r: c[0][i], g: c[1][i], b: c[2][i] });
        hues[0][i] = own.h;
        hues[1][i] = own.s;
        hues[2][i] = own.l;
    }
    hues
}
/// And back again, for a run. (Each step is a loop of its own: in one with the rest
/// the compiler finds short cuts, and then goes pixel by pixel.)
#[inline(always)]
fn from_hues([h, s, l]: Colours) -> Colours {
    let (s, l) = (run(|i| clamp(s[i], 0.0, 1.0)), run(|i| clamp(l[i], 0.0, 1.0)));
    let (mut at, mut ends) = ([0.0f32; RUN], [[0.0f32; RUN]; 4]);
    for i in 0..RUN {
        let own = ends_of(h[i], s[i], l[i]);
        at[i] = own.0;
        for k in 0..4 {
            ends[k][i] = own.1[k];
        }
    }
    // In each sixth, one channel is at the top, one at the bottom and one on its
    // way between.
    let [q, p, rising, falling] = &ends;
    let channel = {
        #[inline(always)]
        |sixths: [&Run; 6]| {
            let own = run(|i| pick(at[i], [sixths[0][i], sixths[1][i], sixths[2][i], sixths[3][i], sixths[4][i], sixths[5][i]]));
            run(|i| if s[i] < 1e-7 { l[i] } else { own[i] })
        }
    };
    [channel([q, falling, p, p, rising, q]), channel([rising, q, q, falling, p, p]), channel([p, p, rising, q, q, falling])]
}

/// One channel's curve, looked up rather than worked out: 4096 steps across
/// 0..1, read between with a straight line; worked out exactly outside 0..1
/// and below 1/64, where a steep power curve would not survive the line.
struct PowerTable {
    exponent: f32,
    values: [f32; 4097],
}
impl PowerTable {
    fn new(exponent: f32) -> PowerTable {
        let mut values = [0.0f32; 4097];
        for (i, v) in values.iter_mut().enumerate() {
            *v = max(0.0f32, i as f32 / 4096.0).powf(exponent);
        }
        PowerTable { exponent, values }
    }
    #[inline(always)]
    fn run(&self, x: &Run) -> Run {
        let (mut from, mut t) = ([0u32; RUN], [0.0f32; RUN]);
        for i in 0..RUN {
            let at = clamp(if x[i] > 0.0 { x[i] } else { 0.0 }, 0.0, 1.0) * 4096.0;
            let k = min(4095, whole_of(at));
            from[i] = k as u32;
            t[i] = at - k as f32;
        }
        let mut ends = [[0.0f32; 2]; RUN];
        for (ends, &from) in ends.iter_mut().zip(&from) {
            // SAFETY: from is 0 to 4095, and there are 4097 values.
            *ends = unsafe { self.values.as_ptr().add(from as usize).cast::<[f32; 2]>().read() };
        }
        let within = run(|i| ends[i][0] + (ends[i][1] - ends[i][0]) * t[i]);
        let known = |x: f32| (x >= 1.0 / 64.0) & (x <= 1.0);
        if !any(|i| !known(x[i])) {
            return within;
        }
        let exponent = self.exponent;
        if cfg!(target_arch = "x86_64") {
            // Four powers at once there are quicker than the library's one by one ...
            let exact = run(|i| quick::pow_f32(x[i], exponent));
            return run(|i| if known(x[i]) { within[i] } else { exact[i] });
        }
        // ... and where two are, as on a Mac, only those that need it.
        let mut out = within;
        for (o, &x) in out.iter_mut().zip(x) {
            if !known(x) {
                *o = if x > 0.0 { x.powf(exponent) } else { 0.0 };
            }
        }
        out
    }
}

// The shader helpers every body here may use.
macro_rules! glsl_helpers {
    () => {
        concat!(
            "vec3 rgb2hsl(vec3 c){float hi=max(c.r,max(c.g,c.b)),lo=min(c.r,min(c.g,c.b));float d=hi-lo,l=(hi+lo)*.5;",
            "if(d<1e-7)return vec3(0,0,l);float h=hi==c.r?mod((c.g-c.b)/d,6.):hi==c.g?(c.b-c.r)/d+2.:(c.r-c.g)/d+4.;",
            "return vec3(h/6.,d/max(1e-7,1.-abs(2.*l-1.)),l);}",
            "float huepart(float p,float q,float t){if(t<0.)t+=1.;if(t>1.)t-=1.;if(t<1./6.)return p+(q-p)*6.*t;",
            "if(t<.5)return q;if(t<2./3.)return p+(q-p)*(2./3.-t)*6.;return p;}",
            "vec3 hsl2rgb(vec3 h){h.x=fract(h.x);h.yz=clamp(h.yz,0.,1.);if(h.y<1e-7)return vec3(h.z);",
            "float q=h.z<.5?h.z*(1.+h.y):h.z+h.y-h.z*h.y,p=2.*h.z-q;",
            "return vec3(huepart(p,q,h.x+1./3.),huepart(p,q,h.x),huepart(p,q,h.x-1./3.));}",
            "float luma(vec3 c){return dot(c,vec3(.2126,.7152,.0722));}"
        )
    };
}

/// An effect here: what prepare() makes from the values, and what it does to
/// a colour. prepare() makes the state, span() applies it, process() runs
/// span() over rows on the host's workers.
trait Grade: Sized + Sync {
    fn from_values(v: &[f32]) -> Self;
    fn inert(v: &[f32]) -> bool;
    fn apply(&self, p: &mut [f32]);
}

unsafe extern "C" fn prepare<G: Grade>(v: *const f32, n: i32, _context: *const Context) -> *mut c_void {
    Box::into_raw(Box::new(G::from_values(values(v, n)))) as *mut c_void
}
unsafe extern "C" fn span<G: Grade>(p: *mut f32, count: i32, state: *const c_void) {
    if p.is_null() || count <= 0 || state.is_null() {
        return;
    }
    let grade = &*(state as *const G);
    stretch(
        std::slice::from_raw_parts_mut(p, count as usize * 4),
        #[inline(always)]
        |pixels| grade.apply(pixels),
    );
}
unsafe extern "C" fn release<G: Grade>(state: *mut c_void) {
    if !state.is_null() {
        drop(Box::from_raw(state as *mut G));
    }
}
unsafe extern "C" fn inert<G: Grade>(v: *const f32, n: i32) -> i32 {
    i32::from(G::inert(values(v, n)))
}
unsafe extern "C" fn process<G: Grade>(
    pixels: *mut c_void,
    width: i32,
    height: i32,
    stride: i32,
    v: *const f32,
    n: i32,
    context: *const Context,
) -> i32 {
    let Some(context) = Context::read(context) else { return 1 };
    if context.depth != 32 {
        return 1;
    }
    let state = Box::new(G::from_values(values(v, n)));
    let rows = Pixels::new(pixels, stride);
    let state = &*state;
    each_row(
        rows,
        width,
        height,
        &context,
        #[inline(always)]
        |_, row| state.apply(row),
    );
    0
}

// ---- Curves ------------------------------------------------------------------
type Curve = [f32; 5];
#[inline(always)]
fn sample_curve(curve: &Curve, value: f32) -> f32 {
    let value = clamp(value, 0.0, 1.0);
    let at = value * 4.0;
    // min(3, int(at)) for `at` in 0..4, as the C++ had it, each segment asked
    // for in turn. On purpose: a colour that is no number is the first
    // segment's, not a segment far outside the curve (see the top of the file).
    let [a, b, c, d, e] = *curve;
    let (second, third, fourth) = (at >= 1.0, at >= 2.0, at >= 3.0);
    let segment = if fourth {
        3.0
    } else if third {
        2.0
    } else if second {
        1.0
    } else {
        0.0
    };
    let from = if fourth {
        d
    } else if third {
        c
    } else if second {
        b
    } else {
        a
    };
    let to = if fourth {
        e
    } else if third {
        d
    } else if second {
        c
    } else {
        b
    };
    let t = at - segment;
    from * (1.0 - t) + to * t
}
fn identity(curve: &Curve) -> bool {
    (0..5).all(|i| !((curve[i] - i as f32 * 0.25).abs() > 1e-6))
}
fn curve_at(v: &[f32], at: usize) -> Curve {
    let mut c: Curve = [0.0, 0.25, 0.5, 0.75, 1.0];
    for (i, point) in c.iter_mut().enumerate() {
        *point = clamp(value(v, at + i, *point), 0.0, 1.0);
    }
    c
}
struct Curves {
    master: Curve,
    red: Curve,
    green: Curve,
    blue: Curve,
}
impl Grade for Curves {
    fn from_values(v: &[f32]) -> Self {
        Curves { master: curve_at(v, 0), red: curve_at(v, 5), green: curve_at(v, 10), blue: curve_at(v, 15) }
    }
    fn inert(v: &[f32]) -> bool {
        identity(&curve_at(v, 0)) && identity(&curve_at(v, 5)) && identity(&curve_at(v, 10)) && identity(&curve_at(v, 15))
    }
    #[inline(always)]
    fn apply(&self, p: &mut [f32]) {
        let through = |curve: &Curve, v: &Run| {
            let curve = *curve;
            run(|i| sample_curve(&curve, v[i]))
        };
        grade_runs(
            p,
            #[inline(always)]
            |c| {
                for (c, own) in c.iter_mut().zip([&self.red, &self.green, &self.blue]) {
                    *c = through(own, &through(&self.master, c));
                }
            },
        );
    }
}
static CURVES_PARAMETERS: Shared<[Parameter; 4]> =
    Shared([curve(c"master", c"Master"), curve(c"red", c"Red"), curve(c"green", c"Green"), curve(c"blue", c"Blue")]);
const CURVES_SHADER: &str = concat!(
    "float c5(float x,int o){x=clamp(x,0.,1.);float at=x*4.;int i=min(3,int(at));float t=at-float(i);",
    "return mix(values[o+i],values[o+i+1],t);}",
    "vec4 wavyEffect(vec4 v,vec2 p,vec2 s){vec3 c=vec3(c5(v.r,0),c5(v.g,0),c5(v.b,0));",
    "return vec4(c5(c.r,5),c5(c.g,10),c5(c.b,15),v.a);}\0"
);

// ---- HSL -------------------------------------------------------------------
struct HslGrade {
    hue: f32,
    saturation: f32,
    lightness: f32,
}
impl Grade for HslGrade {
    fn from_values(v: &[f32]) -> Self {
        HslGrade {
            hue: divided(v, 0, 0.0, 360.0),
            saturation: clamp(divided(v, 1, 0.0, 100.0), -1.0, 1.0),
            lightness: clamp(divided(v, 2, 0.0, 100.0), -1.0, 1.0),
        }
    }
    fn inert(v: &[f32]) -> bool {
        let s = Self::from_values(v);
        s.hue == 0.0 && s.saturation == 0.0 && s.lightness == 0.0
    }
    #[inline(always)]
    fn apply(&self, p: &mut [f32]) {
        let (hue, saturation, lightness) = (self.hue, self.saturation, self.lightness);
        grade_runs(
            p,
            #[inline(always)]
            |c| {
                let [h, s, l] = to_hues(c);
                *c = from_hues([run(|i| h[i] + hue), run(|i| moved(s[i], saturation)), run(|i| moved(l[i], lightness))]);
            },
        );
    }
}
static HSL_PARAMETERS: Shared<[Parameter; 3]> = Shared([
    number(c"hue", c"Hue", -180.0, 180.0, 0.0, 1.0, Some(c"\u{b0}"), None),
    number(c"saturation", c"Saturation", -100.0, 100.0, 0.0, 1.0, Some(c" %"), None),
    number(c"lightness", c"Lightness", -100.0, 100.0, 0.0, 1.0, Some(c" %"), None),
]);
const HSL_SHADER: &str = concat!(
    glsl_helpers!(),
    "vec4 wavyEffect(vec4 v,vec2 p,vec2 s){float hue=values[0]/360.,sat=clamp(values[1]/100.,-1.,1.),",
    "light=clamp(values[2]/100.,-1.,1.);vec3 h=rgb2hsl(clamp(v.rgb,0.,1.));h.x+=hue;",
    "h.y=sat<0.?h.y*(1.+sat):h.y+(1.-h.y)*sat;h.z=light<0.?h.z*(1.+light):h.z+(1.-h.z)*light;",
    "return vec4(hsl2rgb(h),v.a);}\0"
);

// ---- Hue Ranges --------------------------------------------------------------
// The colours graded a range of hues at a time: the reds, oranges, yellows,
// greens, aquas, blues, purples and magentas each turned round the hue
// circle, made richer or greyer, lighter or darker on their own -- the greens
// to teal and the sky deeper with the skin left alone. A pixel's hue lies
// between two ranges' middles (0, 30, 60, 120, 180, 240, 270 and 300 degrees)
// and takes from each as near as it lies, by a smooth step, so neighbouring
// ranges meet without a seam. Greys, whose hue means nothing, are left as
// they are, and faint colours moved part of the way: all of it from a tenth's
// difference between the highest channel and the lowest.
/// A saturation or a lightness moved toward nought or toward one.
#[inline(always)]
fn moved(v: f32, by: f32) -> f32 {
    if by < 0.0 {
        v * (1.0 + by)
    } else {
        v + (1.0 - v) * by
    }
}
const HUE_RANGES: usize = 8;
const RANGE_MIDDLES: [f32; HUE_RANGES + 1] = [0.0, 30.0, 60.0, 120.0, 180.0, 240.0, 270.0, 300.0, 360.0];
struct HueRanges {
    hue: [f32; HUE_RANGES],
    saturation: [f32; HUE_RANGES],
    lightness: [f32; HUE_RANGES],
}
impl Grade for HueRanges {
    fn from_values(v: &[f32]) -> Self {
        let mut s = HueRanges { hue: [0.0; HUE_RANGES], saturation: [0.0; HUE_RANGES], lightness: [0.0; HUE_RANGES] };
        for i in 0..HUE_RANGES {
            s.hue[i] = (clamp(f64::from(value(v, i * 3, 0.0)), -180.0, 180.0) / 360.0) as f32;
            s.saturation[i] = clamp(divided(v, i * 3 + 1, 0.0, 100.0), -1.0, 1.0);
            s.lightness[i] = clamp(divided(v, i * 3 + 2, 0.0, 100.0), -1.0, 1.0);
        }
        s
    }
    fn inert(v: &[f32]) -> bool {
        let s = Self::from_values(v);
        for i in 0..HUE_RANGES {
            if s.hue[i] != 0.0 || s.saturation[i] != 0.0 || s.lightness[i] != 0.0 {
                return false;
            }
        }
        true
    }
    #[inline(always)]
    fn apply(&self, p: &mut [f32]) {
        // What lies from each range's middle on: that middle and the next range's, and
        // the turn, the saturation and the lightness of both.
        let ranges: [[f32; 8]; HUE_RANGES] = std::array::from_fn(|i| {
            let next = (i + 1) % HUE_RANGES;
            let (h, s, l) = (&self.hue, &self.saturation, &self.lightness);
            [RANGE_MIDDLES[i], RANGE_MIDDLES[i + 1], h[i], h[next], s[i], s[next], l[i], l[next]]
        });
        grade_runs(
            p,
            #[inline(always)]
            |c| {
                let share = run(|i| {
                    let (r, g, b) = (clamp(c[0][i], 0.0, 1.0), clamp(c[1][i], 0.0, 1.0), clamp(c[2][i], 0.0, 1.0));
                    let t = min((max3(r, g, b) - min3(r, g, b)) * 10.0, 1.0);
                    t * t * (3.0 - 2.0 * t)
                });
                if !any(|i| !(share[i] <= 0.0)) {
                    return;
                }
                let mut hues = to_hues(c);
                // The two ranges each hue lies between: the last whose middle it has
                // passed, and the one after. How near it is to that one:
                let at = run(|i| hues[0][i] * 360.0);
                let mut range = [0i32; RUN];
                for middle in &RANGE_MIDDLES[1..HUE_RANGES] {
                    for i in 0..RUN {
                        range[i] += i32::from(at[i] >= *middle);
                    }
                }
                let mut two = [[0.0f32; RUN]; 8];
                for (i, &range) in range.iter().enumerate() {
                    let own = &ranges[range as usize % HUE_RANGES];
                    for k in 0..8 {
                        two[k][i] = own[k];
                    }
                }
                let [from, to, moves @ ..] = &two;
                let w = run(|i| {
                    let u = clamp((at[i] - from[i]) / (to[i] - from[i]), 0.0, 1.0);
                    u * u * (3.0 - 2.0 * u)
                });
                for n in 0..3 {
                    let (near, next, was) = (&moves[n * 2], &moves[n * 2 + 1], hues[n]);
                    let by = run(|i| (near[i] + (next[i] - near[i]) * w[i]) * share[i]);
                    hues[n] = if n == 0 { run(|i| was[i] + by[i]) } else { run(|i| moved(was[i], by[i])) };
                }
                let made = from_hues(hues);
                for (c, made) in c.iter_mut().zip(&made) {
                    let was = *c;
                    *c = run(|i| if share[i] <= 0.0 { was[i] } else { made[i] });
                }
            },
        );
    }
}
const fn hue_range_parameters() -> [Parameter; HUE_RANGES * 5] {
    let labels = [c"Reds", c"Oranges", c"Yellows", c"Greens", c"Aquas", c"Blues", c"Purples", c"Magentas"];
    let hues = [c"redHue", c"orangeHue", c"yellowHue", c"greenHue", c"aquaHue", c"blueHue", c"purpleHue", c"magentaHue"];
    let saturations = [
        c"redSaturation",
        c"orangeSaturation",
        c"yellowSaturation",
        c"greenSaturation",
        c"aquaSaturation",
        c"blueSaturation",
        c"purpleSaturation",
        c"magentaSaturation",
    ];
    let lightnesses = [
        c"redLightness",
        c"orangeLightness",
        c"yellowLightness",
        c"greenLightness",
        c"aquaLightness",
        c"blueLightness",
        c"purpleLightness",
        c"magentaLightness",
    ];
    let mut out = [group_end(); HUE_RANGES * 5];
    let mut i = 0;
    while i < HUE_RANGES {
        out[i * 5] = group(labels[i], true);
        out[i * 5 + 1] = number(hues[i], c"Hue", -180.0, 180.0, 0.0, 1.0, Some(c"\u{b0}"), None);
        out[i * 5 + 2] = number(saturations[i], c"Saturation", -100.0, 100.0, 0.0, 1.0, Some(c" %"), None);
        out[i * 5 + 3] = number(lightnesses[i], c"Lightness", -100.0, 100.0, 0.0, 1.0, Some(c" %"), None);
        out[i * 5 + 4] = group_end();
        i += 1;
    }
    out
}
static HUE_RANGES_PARAMETERS: Shared<[Parameter; HUE_RANGES * 5]> = Shared(hue_range_parameters());
macro_rules! hue_range_help {
    ($plural:literal, $middle:literal) => {
        [
            text(concat!("The ", $plural, ": hues about ", $middle, "\u{b0}\0")),
            text(concat!("Turns the ", $plural, " round the hue circle, toward their neighbours\0")),
            text(concat!("Makes the ", $plural, " richer, or greyer below 0\0")),
            text(concat!("Makes the ", $plural, " lighter, or darker below 0\0")),
            std::ptr::null(),
        ]
    };
}
const fn hue_ranges_help() -> [*const c_char; HUE_RANGES * 5] {
    let each = [
        hue_range_help!("reds", "0"),
        hue_range_help!("oranges", "30"),
        hue_range_help!("yellows", "60"),
        hue_range_help!("greens", "120"),
        hue_range_help!("aquas", "180"),
        hue_range_help!("blues", "240"),
        hue_range_help!("purples", "270"),
        hue_range_help!("magentas", "300"),
    ];
    let mut out = [std::ptr::null(); HUE_RANGES * 5];
    let mut i = 0;
    while i < HUE_RANGES * 5 {
        out[i] = each[i / 5][i % 5];
        i += 1;
    }
    out
}
static HUE_RANGES_HELP: Shared<[*const c_char; HUE_RANGES * 5]> = Shared(hue_ranges_help());
// The same on the card, sum for sum.
const HUE_RANGES_SHADER: &str = concat!(
    glsl_helpers!(),
    r#"
vec4 wavyEffect(vec4 v, vec2 p, vec2 s) {
  vec3 c = clamp(v.rgb, 0., 1.);
  float t = min((max(c.r, max(c.g, c.b)) - min(c.r, min(c.g, c.b))) * 10., 1.);
  float share = t * t * (3. - 2. * t);
  if (share <= 0.) return v;
  vec3 h = rgb2hsl(c);
  float at = h.x * 360.;
  float middles[9] = float[9](0., 30., 60., 120., 180., 240., 270., 300., 360.);
  int i = 0;
  for (int k = 1; k < 8; ++k)
    if (at >= middles[k]) i = k;
  float u = clamp((at - middles[i]) / (middles[i + 1] - middles[i]), 0., 1.);
  float w = u * u * (3. - 2. * u);
  int j = i == 7 ? 0 : i + 1;
  float hueI = clamp(values[i * 3], -180., 180.) / 360., hueJ = clamp(values[j * 3], -180., 180.) / 360.;
  float satI = clamp(values[i * 3 + 1] / 100., -1., 1.), satJ = clamp(values[j * 3 + 1] / 100., -1., 1.);
  float lightI = clamp(values[i * 3 + 2] / 100., -1., 1.), lightJ = clamp(values[j * 3 + 2] / 100., -1., 1.);
  float turn = (hueI + (hueJ - hueI) * w) * share;
  float sat = (satI + (satJ - satI) * w) * share;
  float light = (lightI + (lightJ - lightI) * w) * share;
  h.x += turn;
  h.y = sat < 0. ? h.y * (1. + sat) : h.y + (1. - h.y) * sat;
  h.z = light < 0. ? h.z * (1. + light) : h.z + (1. - h.z) * light;
  return vec4(hsl2rgb(h), v.a);
}"#,
    "\0"
);

// ---- Levels ----------------------------------------------------------------
fn levels_numbers(v: &[f32]) -> [f32; 5] {
    [
        clamp(divided(v, 0, 0.0, 255.0), 0.0, 1.0),
        clamp(divided(v, 1, 255.0, 255.0), 0.0, 1.0),
        clamp(value(v, 2, 1.0), 0.01, 10.0),
        clamp(divided(v, 3, 0.0, 255.0), 0.0, 1.0),
        clamp(divided(v, 4, 255.0, 255.0), 0.0, 1.0),
    ]
}
struct Levels {
    in_black: f32,
    gamma: f32,
    out_black: f32,
    out_white: f32,
    span: f32,
    power: PowerTable,
}
impl Grade for Levels {
    fn from_values(v: &[f32]) -> Self {
        let k = levels_numbers(v);
        Levels {
            in_black: k[0],
            gamma: k[2],
            out_black: k[3],
            out_white: k[4],
            span: max(1e-6f32, k[1] - k[0]),
            power: PowerTable::new(1.0 / k[2]),
        }
    }
    fn inert(v: &[f32]) -> bool {
        let k = levels_numbers(v);
        k[0] == 0.0 && k[1] == 1.0 && k[2] == 1.0 && k[3] == 0.0 && k[4] == 1.0
    }
    #[inline(always)]
    fn apply(&self, p: &mut [f32]) {
        let (black, span, out_black, range) = (self.in_black, self.span, self.out_black, self.out_white - self.out_black);
        grade_channels(
            p,
            #[inline(always)]
            |v| {
                let normalized = run(|i| clamp((v[i] - black) / span, 0.0, 1.0));
                let level = if self.gamma == 1.0 { normalized } else { self.power.run(&normalized) };
                run(|i| out_black + range * level[i])
            },
        );
    }
}
static LEVELS_PARAMETERS: Shared<[Parameter; 5]> = Shared([
    number(c"inputBlack", c"Input Black", 0.0, 254.0, 0.0, 1.0, None, None),
    number(c"inputWhite", c"Input White", 1.0, 255.0, 255.0, 1.0, None, None),
    number(c"gamma", c"Gamma", 0.01, 10.0, 1.0, 0.01, None, None),
    number(c"outputBlack", c"Output Black", 0.0, 255.0, 0.0, 1.0, None, None),
    number(c"outputWhite", c"Output White", 0.0, 255.0, 255.0, 1.0, None, None),
]);
const LEVELS_SHADER: &str = concat!(
    "vec4 wavyEffect(vec4 v,vec2 p,vec2 s){float ib=clamp(values[0]/255.,0.,1.),iw=clamp(values[1]/255.,0.,1.),",
    "g=clamp(values[2],.01,10.),ob=clamp(values[3]/255.,0.,1.),ow=clamp(values[4]/255.,0.,1.);",
    "float span=max(1e-6,iw-ib);vec3 n=clamp((v.rgb-ib)/span,0.,1.);",
    "return vec4(mix(vec3(ob),vec3(ow),pow(n,vec3(1./max(.01,g)))),v.a);}\0"
);

// ---- Exposure --------------------------------------------------------------
fn exposure_numbers(v: &[f32]) -> (f32, f32, f32) {
    (clamp(value(v, 0, 0.0), -10.0, 10.0), clamp(value(v, 1, 0.0), -1.0, 1.0), clamp(value(v, 2, 1.0), 0.01, 10.0))
}
struct Exposure {
    gain: f32,
    offset: f32,
    gamma: f32,
    power: PowerTable,
}
impl Grade for Exposure {
    fn from_values(v: &[f32]) -> Self {
        let (exposure, offset, gamma) = exposure_numbers(v);
        Exposure { gain: exposure.exp2(), offset, gamma, power: PowerTable::new(1.0 / gamma) }
    }
    fn inert(v: &[f32]) -> bool {
        let (exposure, offset, gamma) = exposure_numbers(v);
        exposure == 0.0 && offset == 0.0 && gamma == 1.0
    }
    #[inline(always)]
    fn apply(&self, p: &mut [f32]) {
        let (gain, offset) = (self.gain, self.offset);
        if self.gamma == 1.0 {
            // SAFETY: SSE is part of x86-64.
            return grade_plainly(
                p,
                #[inline(always)]
                |v| unsafe { _mm_max_ps(_mm_add_ps(_mm_mul_ps(v, _mm_set1_ps(gain)), _mm_set1_ps(offset)), _mm_setzero_ps()) },
            );
        }
        grade_channels(
            p,
            #[inline(always)]
            |v| self.power.run(&run(|i| max(0.0f32, v[i] * gain + offset))),
        );
    }
}
static EXPOSURE_PARAMETERS: Shared<[Parameter; 3]> = Shared([
    number(c"exposure", c"Exposure", -10.0, 10.0, 0.0, 0.01, Some(c" stops"), None),
    number(c"offset", c"Offset", -1.0, 1.0, 0.0, 0.001, None, None),
    number(c"gamma", c"Gamma", 0.01, 10.0, 1.0, 0.01, None, None),
]);
const EXPOSURE_SHADER: &str = concat!(
    "vec4 wavyEffect(vec4 v,vec2 p,vec2 s){float e=clamp(values[0],-10.,10.),o=clamp(values[1],-1.,1.),",
    "g=clamp(values[2],.01,10.);return vec4(pow(max(vec3(0),v.rgb*exp2(e)+o),vec3(1./max(.01,g))),v.a);}\0"
);

// ---- Brightness & Contrast -------------------------------------------------
struct Brightness {
    brightness: f32,
    slope: f32,
}
impl Grade for Brightness {
    fn from_values(v: &[f32]) -> Self {
        let brightness = clamp(divided(v, 0, 0.0, 100.0), -1.0, 1.0);
        let contrast = clamp(divided(v, 1, 0.0, 100.0), -1.0, 1.0);
        let slope = if contrast >= 0.0 { 1.0 / (1.0 - min(0.99f32, contrast)) } else { 1.0 + contrast };
        Brightness { brightness, slope }
    }
    fn inert(v: &[f32]) -> bool {
        clamp(divided(v, 0, 0.0, 100.0), -1.0, 1.0) == 0.0 && clamp(divided(v, 1, 0.0, 100.0), -1.0, 1.0) == 0.0
    }
    #[inline(always)]
    fn apply(&self, p: &mut [f32]) {
        // SAFETY: SSE is part of x86-64.
        let (slope, brightness, half) = unsafe { (_mm_set1_ps(self.slope), _mm_set1_ps(self.brightness), _mm_set1_ps(0.5)) };
        grade_plainly(
            p,
            #[inline(always)]
            |v| within_one(unsafe { _mm_add_ps(_mm_add_ps(_mm_mul_ps(_mm_sub_ps(v, half), slope), half), brightness) }),
        );
    }
}
static BRIGHTNESS_PARAMETERS: Shared<[Parameter; 2]> = Shared([
    number(c"brightness", c"Brightness", -100.0, 100.0, 0.0, 1.0, None, None),
    number(c"contrast", c"Contrast", -100.0, 100.0, 0.0, 1.0, None, None),
]);
const BRIGHTNESS_SHADER: &str = concat!(
    "vec4 wavyEffect(vec4 v,vec2 p,vec2 s){float b=clamp(values[0]/100.,-1.,1.),k=clamp(values[1]/100.,-1.,1.);",
    "float slope=k>=0.?1./(1.-min(.99,k)):1.+k;return vec4(clamp((v.rgb-.5)*slope+.5+b,0.,1.),v.a);}\0"
);

// ---- Vibrance --------------------------------------------------------------
struct Vibrance {
    vibrance: f32,
    saturation: f32,
}
impl Grade for Vibrance {
    fn from_values(v: &[f32]) -> Self {
        Vibrance { vibrance: clamp(divided(v, 0, 0.0, 100.0), -1.0, 1.0), saturation: clamp(divided(v, 1, 0.0, 100.0), -1.0, 1.0) }
    }
    fn inert(v: &[f32]) -> bool {
        let s = Self::from_values(v);
        s.vibrance == 0.0 && s.saturation == 0.0
    }
    #[inline(always)]
    fn apply(&self, p: &mut [f32]) {
        let (vibrance, saturation) = (self.vibrance, self.saturation);
        grade_span(
            p,
            #[inline(always)]
            |c| {
                let (high, low) = (max3(c.r, c.g, c.b), min3(c.r, c.g, c.b));
                let chroma = clamp(high - low, 0.0, 1.0);
                let gray = luma(c);
                let selective = if vibrance >= 0.0 { vibrance * (1.0 - chroma) } else { vibrance };
                let factor = max(0.0f32, (1.0 + selective) * (1.0 + saturation));
                Rgb {
                    r: clamp(gray + (c.r - gray) * factor, 0.0, 1.0),
                    g: clamp(gray + (c.g - gray) * factor, 0.0, 1.0),
                    b: clamp(gray + (c.b - gray) * factor, 0.0, 1.0),
                }
            },
        );
    }
}
static VIBRANCE_PARAMETERS: Shared<[Parameter; 2]> = Shared([
    number(c"vibrance", c"Vibrance", -100.0, 100.0, 0.0, 1.0, None, None),
    number(c"saturation", c"Saturation", -100.0, 100.0, 0.0, 1.0, None, None),
]);
const VIBRANCE_SHADER: &str = concat!(
    glsl_helpers!(),
    "vec4 wavyEffect(vec4 v,vec2 p,vec2 s){float vib=clamp(values[0]/100.,-1.,1.),sat=clamp(values[1]/100.,-1.,1.);",
    "float hi=max(v.r,max(v.g,v.b)),lo=min(v.r,min(v.g,v.b)),chroma=clamp(hi-lo,0.,1.),gray=luma(v.rgb);",
    "float selective=vib>=0.?vib*(1.-chroma):vib;float factor=max(0.,(1.+selective)*(1.+sat));",
    "return vec4(clamp(vec3(gray)+(v.rgb-gray)*factor,0.,1.),v.a);}\0"
);

// ---- Color Balance ---------------------------------------------------------
struct Balance {
    shadows: Rgb,
    mids: Rgb,
    highs: Rgb,
    preserve: bool,
}
impl Grade for Balance {
    fn from_values(v: &[f32]) -> Self {
        let at = |i: usize| divided(v, i, 0.0, 100.0);
        Balance {
            shadows: Rgb { r: at(0), g: at(1), b: at(2) },
            mids: Rgb { r: at(3), g: at(4), b: at(5) },
            highs: Rgb { r: at(6), g: at(7), b: at(8) },
            preserve: value(v, 9, 1.0) >= 0.5,
        }
    }
    fn inert(v: &[f32]) -> bool {
        (0..9).all(|i| value(v, i, 0.0) == 0.0)
    }
    #[inline(always)]
    fn apply(&self, p: &mut [f32]) {
        let (s, m, h, preserve) = (self.shadows, self.mids, self.highs, self.preserve);
        grade_span(
            p,
            #[inline(always)]
            |c| {
                let before = luma(c);
                let sw = (1.0 - before) * (1.0 - before);
                let hw = before * before;
                let mw = max(0.0f32, 1.0 - sw - hw);
                let out = Rgb {
                    r: clamp(c.r + (s.r * sw + m.r * mw + h.r * hw) * 0.5, 0.0, 1.0),
                    g: clamp(c.g + (s.g * sw + m.g * mw + h.g * hw) * 0.5, 0.0, 1.0),
                    b: clamp(c.b + (s.b * sw + m.b * mw + h.b * hw) * 0.5, 0.0, 1.0),
                };
                let correction = before - luma(out);
                let kept = |v: f32| if preserve { clamp(v + correction, 0.0, 1.0) } else { v };
                Rgb { r: kept(out.r), g: kept(out.g), b: kept(out.b) }
            },
        );
    }
}
// Folded by range in Effect Setting (SDK 7); Preserve Luminosity is for all three.
static BALANCE_PARAMETERS: Shared<[Parameter; 16]> = Shared([
    group(c"Shadows", false),
    number(c"shadowsRed", c"Red / Cyan", -100.0, 100.0, 0.0, 1.0, None, None),
    number(c"shadowsGreen", c"Green / Magenta", -100.0, 100.0, 0.0, 1.0, None, None),
    number(c"shadowsBlue", c"Blue / Yellow", -100.0, 100.0, 0.0, 1.0, None, None),
    group_end(),
    group(c"Midtones", false),
    number(c"midtonesRed", c"Red / Cyan", -100.0, 100.0, 0.0, 1.0, None, None),
    number(c"midtonesGreen", c"Green / Magenta", -100.0, 100.0, 0.0, 1.0, None, None),
    number(c"midtonesBlue", c"Blue / Yellow", -100.0, 100.0, 0.0, 1.0, None, None),
    group_end(),
    group(c"Highlights", false),
    number(c"highlightsRed", c"Red / Cyan", -100.0, 100.0, 0.0, 1.0, None, None),
    number(c"highlightsGreen", c"Green / Magenta", -100.0, 100.0, 0.0, 1.0, None, None),
    number(c"highlightsBlue", c"Blue / Yellow", -100.0, 100.0, 0.0, 1.0, None, None),
    group_end(),
    toggle(c"preserveLuminosity", c"Preserve Luminosity", true, None),
]);
const BALANCE_SHADER: &str = concat!(
    glsl_helpers!(),
    "vec4 wavyEffect(vec4 v,vec2 p,vec2 s){vec3 sh=vec3(values[0],values[1],values[2])/100.,",
    "mi=vec3(values[3],values[4],values[5])/100.,hl=vec3(values[6],values[7],values[8])/100.;",
    "float before=luma(v.rgb),sw=(1.-before)*(1.-before),hw=before*before,mw=max(0.,1.-sw-hw);",
    "vec3 o=clamp(v.rgb+(sh*sw+mi*mw+hl*hw)*.5,0.,1.);if(values[9]>=.5)o=clamp(o+(before-luma(o)),0.,1.);",
    "return vec4(o,v.a);}\0"
);

// ---- Three-Way Color Corrector ----------------------------------------------
fn direction(v: &[f32], at: usize) -> Rgb {
    let grey = 128.0f32 / 255.0;
    let c = Rgb { r: value(v, at, grey), g: value(v, at + 1, grey), b: value(v, at + 2, grey) };
    let neutral = luma(c);
    Rgb { r: c.r - neutral, g: c.g - neutral, b: c.b - neutral }
}
struct ThreeWay {
    shadows: Rgb,
    mids: Rgb,
    highs: Rgb,
    lift: f32,
    gamma: f32,
    gain: f32,
    saturation: f32,
    balance: f32,
    power: PowerTable,
}
impl Grade for ThreeWay {
    fn from_values(v: &[f32]) -> Self {
        let gamma = clamp(value(v, 13, 1.0), 0.01, 10.0);
        ThreeWay {
            shadows: direction(v, 0),
            mids: direction(v, 4),
            highs: direction(v, 8),
            lift: clamp(value(v, 12, 0.0), -1.0, 1.0),
            gamma,
            gain: clamp(value(v, 14, 1.0), 0.0, 4.0),
            saturation: clamp(divided(v, 15, 0.0, 100.0), -1.0, 2.0),
            balance: clamp(divided(v, 16, 0.0, 100.0), -1.0, 1.0),
            power: PowerTable::new(1.0 / gamma),
        }
    }
    fn inert(v: &[f32]) -> bool {
        let zero = |c: Rgb| c.r == 0.0 && c.g == 0.0 && c.b == 0.0;
        zero(direction(v, 0))
            && zero(direction(v, 4))
            && zero(direction(v, 8))
            && clamp(value(v, 12, 0.0), -1.0, 1.0) == 0.0
            && clamp(value(v, 13, 1.0), 0.01, 10.0) == 1.0
            && clamp(value(v, 14, 1.0), 0.0, 4.0) == 1.0
            && clamp(divided(v, 15, 0.0, 100.0), -1.0, 2.0) == 0.0
    }
    #[inline(always)]
    fn apply(&self, p: &mut [f32]) {
        let (s, m, h) = (self.shadows, self.mids, self.highs);
        let (lift, gain, balance) = (self.lift, self.gain, self.balance * 0.25);
        let factor = max(0.0f32, 1.0 + self.saturation);
        grade_runs(
            p,
            #[inline(always)]
            |colours| {
                for x in colours.iter_mut() {
                    let u = run(|i| max(0.0f32, (x[i] + lift) * gain));
                    *x = if self.gamma == 1.0 { u } else { self.power.run(&u) };
                }
                for i in 0..RUN {
                    let c = Rgb { r: colours[0][i], g: colours[1][i], b: colours[2][i] };
                    let tone = clamp(luma(c) + balance, 0.0, 1.0);
                    let sw = (1.0 - tone) * (1.0 - tone);
                    let hw = tone * tone;
                    let mw = max(0.0f32, 1.0 - sw - hw);
                    let c = Rgb {
                        r: clamp(c.r + (s.r * sw + m.r * mw + h.r * hw) * 0.65, 0.0, 1.0),
                        g: clamp(c.g + (s.g * sw + m.g * mw + h.g * hw) * 0.65, 0.0, 1.0),
                        b: clamp(c.b + (s.b * sw + m.b * mw + h.b * hw) * 0.65, 0.0, 1.0),
                    };
                    let gray = luma(c);
                    colours[0][i] = clamp(gray + (c.r - gray) * factor, 0.0, 1.0);
                    colours[1][i] = clamp(gray + (c.g - gray) * factor, 0.0, 1.0);
                    colours[2][i] = clamp(gray + (c.b - gray) * factor, 0.0, 1.0);
                }
            },
        );
    }
}
static THREE_WAY_PARAMETERS: Shared<[Parameter; 8]> = Shared([
    wheel(c"shadows", c"Shadows"),
    wheel(c"midtones", c"Midtones"),
    wheel(c"highlights", c"Highlights"),
    number(c"lift", c"Lift", -1.0, 1.0, 0.0, 0.01, None, None),
    number(c"gamma", c"Gamma", 0.01, 10.0, 1.0, 0.01, None, None),
    number(c"gain", c"Gain", 0.0, 4.0, 1.0, 0.01, None, None),
    number(c"saturation", c"Saturation", -100.0, 200.0, 0.0, 1.0, None, None),
    number(c"balance", c"Tonal Balance", -100.0, 100.0, 0.0, 1.0, None, None),
]);
const THREE_WAY_SHADER: &str = concat!(
    glsl_helpers!(),
    "vec3 dir(int o){vec3 c=vec3(values[o],values[o+1],values[o+2]);return c-luma(c);}",
    "vec4 wavyEffect(vec4 v,vec2 p,vec2 s){float lift=clamp(values[12],-1.,1.),g=clamp(values[13],.01,10.),",
    "gain=clamp(values[14],0.,4.),sat=clamp(values[15]/100.,-1.,2.),bal=clamp(values[16]/100.,-1.,1.);",
    "vec3 c=pow(max(vec3(0),(v.rgb+lift)*gain),vec3(1./max(.01,g)));",
    "float tone=clamp(luma(c)+bal*.25,0.,1.),sw=(1.-tone)*(1.-tone),hw=tone*tone,mw=max(0.,1.-sw-hw);",
    "c=clamp(c+(dir(0)*sw+dir(4)*mw+dir(8)*hw)*.65,0.,1.);float gray=luma(c),f=max(0.,1.+sat);",
    "return vec4(clamp(vec3(gray)+(c-gray)*f,0.,1.),v.a);}\0"
);

// ---- Temperature & Tint ----------------------------------------------------
struct Temperature {
    temperature: f32,
    tint: f32,
}
impl Grade for Temperature {
    fn from_values(v: &[f32]) -> Self {
        Temperature { temperature: clamp(divided(v, 0, 0.0, 100.0), -1.0, 1.0), tint: clamp(divided(v, 1, 0.0, 100.0), -1.0, 1.0) }
    }
    fn inert(v: &[f32]) -> bool {
        let s = Self::from_values(v);
        s.temperature == 0.0 && s.tint == 0.0
    }
    #[inline(always)]
    fn apply(&self, p: &mut [f32]) {
        let (t, k) = (self.temperature, self.tint);
        // (Green has nothing added the second time: minus nought leaves a number as
        // it is.) SAFETY: SSE is part of x86-64.
        let (first, second) = unsafe { (_mm_setr_ps(t * 0.18, -(k * 0.16), -(t * 0.18), 0.0), _mm_setr_ps(k * 0.08, -0.0, k * 0.08, 0.0)) };
        grade_plainly(
            p,
            #[inline(always)]
            |v| within_one(unsafe { _mm_add_ps(_mm_add_ps(v, first), second) }),
        );
    }
}
static TEMPERATURE_PARAMETERS: Shared<[Parameter; 2]> = Shared([
    number(c"temperature", c"Temperature", -100.0, 100.0, 0.0, 1.0, None, None),
    number(c"tint", c"Tint", -100.0, 100.0, 0.0, 1.0, None, None),
]);
const TEMPERATURE_SHADER: &str = concat!(
    "vec4 wavyEffect(vec4 v,vec2 p,vec2 s){float t=clamp(values[0]/100.,-1.,1.),k=clamp(values[1]/100.,-1.,1.);",
    "return vec4(clamp(v.rgb+vec3(t*.18+k*.08,-k*.16,-t*.18+k*.08),0.,1.),v.a);}\0"
);

// ---- Black & White ---------------------------------------------------------
struct BlackWhite {
    weights: [f32; 6],
    tint_amount: f32,
    tint_red: f32,
    tint_green: f32,
    tint_blue: f32,
}
impl Grade for BlackWhite {
    fn from_values(v: &[f32]) -> Self {
        let mut weights = [0.0f32; 6];
        for (i, w) in weights.iter_mut().enumerate() {
            *w = divided(v, i, 100.0, 100.0);
        }
        BlackWhite {
            weights,
            tint_amount: clamp(divided(v, 10, 0.0, 100.0), 0.0, 1.0),
            tint_red: value(v, 6, 1.0),
            tint_green: value(v, 7, 1.0),
            tint_blue: value(v, 8, 1.0),
        }
    }
    fn inert(_v: &[f32]) -> bool {
        false
    }
    #[inline(always)]
    fn apply(&self, p: &mut [f32]) {
        let (w, amount) = (self.weights, self.tint_amount);
        let next = [w[1], w[2], w[3], w[4], w[5], w[0]];
        let (red, green, blue) = (self.tint_red, self.tint_green, self.tint_blue);
        grade_span(
            p,
            #[inline(always)]
            |c| {
                let hsl = rgb_to_hsl(c);
                let at = hsl.h * 6.0;
                let f = at - sixth_of(at);
                let weight = pick(at, w) * (1.0 - f) + pick(at, next) * f;
                let gray = clamp(luma(c) * weight, 0.0, 1.0);
                Rgb {
                    r: gray * (1.0 - amount) + gray * red * amount,
                    g: gray * (1.0 - amount) + gray * green * amount,
                    b: gray * (1.0 - amount) + gray * blue * amount,
                }
            },
        );
    }
}
static BLACK_WHITE_PARAMETERS: Shared<[Parameter; 8]> = Shared([
    number(c"reds", c"Reds", -200.0, 300.0, 100.0, 1.0, Some(c" %"), None),
    number(c"yellows", c"Yellows", -200.0, 300.0, 100.0, 1.0, Some(c" %"), None),
    number(c"greens", c"Greens", -200.0, 300.0, 100.0, 1.0, Some(c" %"), None),
    number(c"cyans", c"Cyans", -200.0, 300.0, 100.0, 1.0, Some(c" %"), None),
    number(c"blues", c"Blues", -200.0, 300.0, 100.0, 1.0, Some(c" %"), None),
    number(c"magentas", c"Magentas", -200.0, 300.0, 100.0, 1.0, Some(c" %"), None),
    color(c"tintColor", c"Tint Color", 1.0, 1.0, 1.0, 1.0),
    number(c"tintAmount", c"Tint Amount", 0.0, 100.0, 0.0, 1.0, Some(c" %"), None),
]);
const BLACK_WHITE_SHADER: &str = concat!(
    glsl_helpers!(),
    "vec4 wavyEffect(vec4 v,vec2 p,vec2 s){vec3 h=rgb2hsl(clamp(v.rgb,0.,1.));float at=h.x*6.,f=fract(at);int sct=int(at);",
    "int nx=(sct+1)%6;float w=mix(values[sct]/100.,values[nx]/100.,f);",
    "float gray=clamp(luma(v.rgb)*w,0.,1.);vec3 mono=vec3(gray);",
    "return vec4(mix(mono,mono*vec3(values[6],values[7],values[8]),clamp(values[10]/100.,0.,1.)),v.a);}\0"
);

// ---- Shadows & Lights --------------------------------------------------------
// Brings back what is lost in the dark and in the bright. Each pixel is
// brightened or darkened by how dark or bright its surroundings are, not by
// its own value, so a shadow is opened up as a whole, its detail and colour
// with it, and a bright sky is taken down without flattening its clouds.
//
// The surroundings' tone is the layer's lightness smoothed over Radius but
// kept from crossing edges (Edge Keeping): a guided filter worked out on a
// copy of the layer a few times smaller (each of its pixels the lightness of
// a block of the layer's, by how much of the block shows, the blocks laid
// from the layer's middle so they stay on it), then laid back over
// the layer's own lightness -- so a dark figure against a bright sky is lifted
// right up to its outline, with no glow round it. Shadows lifts the dark
// tones, the darker the more, within Shadow Range of black; Lights brings the
// bright ones down within Light Range of white. A pixel's colour is scaled as
// its surroundings' tone is, so hues stay (a colour pushed past white rolls
// off toward it, keeping its hue); Colour makes what was changed more or less
// colourful, Midtone Contrast steepens or softens the middle tones, and Amount
// mixes the result with the layer. Every sum is taken in the same order
// however the layer is shared among cores.
const SL_SHADOWS: usize = 0;
const SL_LIGHTS: usize = 1;
const SL_SHADOW_RANGE: usize = 2;
const SL_LIGHT_RANGE: usize = 3;
const SL_RADIUS: usize = 4;
const SL_EDGES: usize = 5;
const SL_COLOUR: usize = 6;
const SL_MIDTONES: usize = 7;
const SL_AMOUNT: usize = 8;
unsafe extern "C" fn shadows_inert(v: *const f32, n: i32) -> i32 {
    i32::from(shadows_is_inert(values(v, n)))
}
fn shadows_is_inert(v: &[f32]) -> bool {
    if divided(v, SL_AMOUNT, 100.0, 100.0) <= 0.0 {
        return true;
    }
    divided(v, SL_SHADOWS, 35.0, 100.0) <= 0.0 && divided(v, SL_LIGHTS, 0.0, 100.0) <= 0.0 && value(v, SL_MIDTONES, 0.0) == 0.0
}
unsafe extern "C" fn shadows_controls(v: *const f32, n: i32, parameter: i32) -> u32 {
    let v = values(v, n);
    let shadows = divided(v, SL_SHADOWS, 35.0, 100.0) > 0.0;
    let lights = divided(v, SL_LIGHTS, 0.0, 100.0) > 0.0;
    // A place below nought is none of the controls.
    let parameter = if parameter < 0 { usize::MAX } else { parameter as usize };
    match parameter {
        SL_SHADOW_RANGE => {
            if shadows {
                0
            } else {
                WFX_CONTROL_DIMMED
            }
        }
        SL_LIGHT_RANGE => {
            if lights {
                0
            } else {
                WFX_CONTROL_DIMMED
            }
        }
        SL_RADIUS | SL_EDGES | SL_COLOUR => {
            if shadows || lights {
                0
            } else {
                WFX_CONTROL_DIMMED
            }
        }
        _ => 0,
    }
}
#[inline]
fn shadows_luma(c: &[f32; 3]) -> f32 {
    0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2]
}
/// The mean of f over a (2r + 1) square round each pixel of a w x h picture,
/// as much of the square as lies in it: along the rows, then down. Each sum
/// in one order, whichever core takes the row.
///
/// # Safety
/// `f`, `out` and `across` each hold w * h floats; `out` and `across` are no
/// other worker's meanwhile.
unsafe fn shadows_box(context: &Context, f: Shared32, out: Shared32, across: Shared32, w: i32, h: i32, r: i32) {
    for_rows(
        context,
        h,
        #[inline(always)]
        |begin, end| {
            for y in begin..end {
                let s = f.at(y as usize * w as usize);
                let d = across.at(y as usize * w as usize);
                for x in 0..w {
                    let x0 = max(0, x - r);
                    let x1 = min(w - 1, x + r);
                    let mut sum = 0.0f32;
                    for i in x0..=x1 {
                        sum += *s.add(i as usize);
                    }
                    *d.add(x as usize) = sum / (x1 - x0 + 1) as f32;
                }
            }
        },
    );
    for_rows(
        context,
        h,
        #[inline(always)]
        |begin, end| {
            for y in begin..end {
                let y0 = max(0, y - r);
                let y1 = min(h - 1, y + r);
                let d = out.at(y as usize * w as usize);
                for x in 0..w as usize {
                    *d.add(x) = 0.0;
                }
                for j in y0..=y1 {
                    let s = across.at(j as usize * w as usize);
                    for x in 0..w as usize {
                        *d.add(x) += *s.add(x);
                    }
                }
                let inverse = 1.0f32 / (y1 - y0 + 1) as f32;
                for x in 0..w as usize {
                    *d.add(x) *= inverse;
                }
            }
        },
    );
}
/// Where a grid of blocks `side` pixels square starts along one way, so that a
/// block sits centred on `centre` (the layer's middle, in raster pixels): the
/// first block's first pixel, 0 or up to a block before the raster's first.
fn block_edge(centre: f64, side: i32) -> i32 {
    // The first pixel whose middle lies within half a block of the centre.
    let first = trunc_f64_i32((centre - 0.5 - f64::from(side) * 0.5).ceil());
    -(first.wrapping_neg().rem_euclid(side))
}
/// Past the layer itself, which it takes all of: a patch of the surroundings,
/// the half of one its parts are averaged over, and the blocks of the small copy
/// (a quarter of the Radius each) that lie between, two of them read between.
unsafe extern "C" fn shadows_reads(v: *const f32, n: i32, _scale: f64, _: *const Context) -> f64 {
    2.4 * clamp(f64::from(value(values(v, n), SL_RADIUS, 40.0)), 1.0, 1000.0) + 2.0
}
unsafe extern "C" fn shadows_process(
    pixels: *mut c_void,
    width: i32,
    height: i32,
    stride: i32,
    v: *const f32,
    n: i32,
    context: *const Context,
) -> i32 {
    let Some(context) = Context::read(context) else { return 1 };
    if context.depth != 32 {
        return 1;
    }
    let v = values(v, n);
    if width <= 0 || height <= 0 || shadows_is_inert(v) {
        return 0;
    }
    let amount = clamp(divided(v, SL_AMOUNT, 100.0, 100.0), 0.0, 1.0);
    let shadows = clamp(divided(v, SL_SHADOWS, 35.0, 100.0), 0.0, 1.0);
    let lights = clamp(divided(v, SL_LIGHTS, 0.0, 100.0), 0.0, 1.0);
    let shadow_range = clamp(divided(v, SL_SHADOW_RANGE, 50.0, 100.0), 0.01, 1.0);
    let light_range = clamp(divided(v, SL_LIGHT_RANGE, 50.0, 100.0), 0.01, 1.0);
    let scale = if context.scale > 0.0 { context.scale } else { 1.0 };
    let radius = clamp(f64::from(value(v, SL_RADIUS, 40.0)), 1.0, 1000.0) * scale;
    let keep = clamp(divided(v, SL_EDGES, 60.0, 100.0), 0.0, 1.0);
    let colour = clamp(divided(v, SL_COLOUR, 20.0, 100.0), -1.0, 1.0);
    let midtones = clamp(divided(v, SL_MIDTONES, 0.0, 100.0), -1.0, 1.0);
    let tones = shadows > 0.0 || lights > 0.0;
    // The tone curve, as the gain it puts on a tone, at 4096 steps from black
    // to white, and how far that gain changed the tone (for Colour).
    const STEPS: i32 = 4096;
    let mut gains = vec![1.0f32; STEPS as usize + 2];
    let mut changed = vec![0.0f32; STEPS as usize + 2];
    // At most this much brighter: past it a near black would only show its noise.
    let most = 1.0f32 + 6.0 * shadows;
    if tones {
        for i in 0..=STEPS + 1 {
            let base = f64::from(min(i, STEPS)) / f64::from(STEPS);
            let mut b = base;
            if shadows > 0.0 {
                let mut m = clamp(1.0 - b / f64::from(shadow_range), 0.0, 1.0);
                m *= m;
                b = b.powf(1.0 / (1.0 + 2.0 * f64::from(shadows) * m));
            }
            if lights > 0.0 {
                let mut m = clamp((b - (1.0 - f64::from(light_range))) / f64::from(light_range), 0.0, 1.0);
                m *= m;
                b = 1.0 - (1.0 - b).powf(1.0 / (1.0 + 2.0 * f64::from(lights) * m));
            }
            let gain = if base > 1e-6 { min(most, (b / base) as f32) } else { most };
            gains[i as usize] = gain;
            changed[i as usize] = min(1.0f32, gain.log2().abs() * 1.5);
        }
    }
    // The surroundings' tone: the layer's lightness on a copy `step` times
    // smaller, a guided filter of radius r there ...
    let step = clamp(lround_f64(radius / 4.0), 1, 256);
    // ... the copy's blocks laid from the layer's middle, one centred on it, so
    // that they lie on the layer however much room the raster has round it;
    // the first column and row of them may start before the raster does ...
    let (mut bx, mut by, mut bw, mut bh) = (0.0f64, 0.0f64, f64::from(width), f64::from(height));
    if context.box_width > 0.0 && context.box_height > 0.0 {
        bx = context.box_x;
        by = context.box_y;
        bw = context.box_width;
        bh = context.box_height;
    }
    let (edge_x, edge_y) = (block_edge(bx + bw / 2.0, step), block_edge(by + bh / 2.0, step));
    let sw = (width - edge_x + step - 1) / step;
    let sh = (height - edge_y + step - 1) / step;
    let r = max(1, lround_f64(radius / f64::from(step)));
    let small_count = sw as usize * sh as usize;
    // Six planes the small copy's size, kept between frames (Scratch): fresh,
    // at a Radius of a few pixels, they cost more than the filter itself.
    let mut guide = Scratch::new(if tones { small_count * 6 } else { 0 });
    let base_pointer = guide.as_mut_ptr();
    let (light, squared, mean_light, mean_squared, across, spare) = if tones {
        (
            Shared32(base_pointer),
            Shared32(base_pointer.add(small_count)),
            Shared32(base_pointer.add(small_count * 2)),
            Shared32(base_pointer.add(small_count * 3)),
            Shared32(base_pointer.add(small_count * 4)),
            Shared32(base_pointer.add(small_count * 5)),
        )
    } else {
        let none = Shared32(std::ptr::null_mut());
        (none, none, none, none, none, none)
    };
    let rows = Pixels::new(pixels, stride);
    if tones {
        for_rows(
            &context,
            small_count as i32,
            #[inline(always)]
            |begin, end| {
                for i in begin..end {
                    let x0 = max(0, edge_x + (i % sw) * step);
                    let x1 = min(width, edge_x + (i % sw + 1) * step);
                    let y0 = max(0, edge_y + (i / sw) * step);
                    let y1 = min(height, edge_y + (i / sw + 1) * step);
                    let mut sum = 0.0f64;
                    let mut weight = 0.0f64;
                    for y in y0..y1 {
                        let p = rows.row_ptr(y).add(x0 as usize * 4);
                        for x in 0..(x1 - x0) as usize {
                            let q = p.add(x * 4);
                            let a = clamp(*q.add(3), 0.0, 1.0);
                            sum += f64::from(clamp(shadows_luma(&[*q, *q.add(1), *q.add(2)]), 0.0, 1.0) * a);
                            weight += f64::from(a);
                        }
                    }
                    let l = if weight > 1e-6 { (sum / weight) as f32 } else { 0.5 };
                    *light.at(i as usize) = l;
                    *squared.at(i as usize) = l * l;
                }
            },
        );
        shadows_box(&context, light, mean_light, across, sw, sh, r);
        shadows_box(&context, squared, mean_squared, across, sw, sh, r);
        // ... each patch's lightness taken as a * itself + b, a near 1 where it
        // changes by more than Edge Keeping lets through (an edge, kept) and near
        // 0 where it is even (smoothed) ...
        let eps = 10.0f64.powf(1.0 - 5.0 * f64::from(keep)) as f32;
        for_rows(
            &context,
            sh,
            #[inline(always)]
            |begin, end| {
                for y in begin..end {
                    for x in 0..sw {
                        let i = y as usize * sw as usize + x as usize;
                        let mean = *mean_light.at(i);
                        let spread = max(0.0f32, *mean_squared.at(i) - mean * mean);
                        let a = spread / (spread + eps);
                        *light.at(i) = a;
                        *squared.at(i) = mean * (1.0 - a);
                    }
                }
            },
        );
        // ... and the a's and b's averaged over half a patch: over a whole one, as
        // the filter is usually taken, an edge's far side would seep into its near
        // one through the patches that only just reach it.
        let half = max(1, (r + 1) / 2);
        shadows_box(&context, light, mean_light, across, sw, sh, half);
        shadows_box(&context, squared, mean_squared, spare, sw, sh, half);
    }
    let gain_at = &gains[..];
    let changed_at = &changed[..];
    for_rows(
        &context,
        height,
        #[inline(always)]
        |begin, end| {
            for y in begin..end {
                let p = rows.floats(y, width as usize * 4);
                // Where this row lies between the small copy's rows.
                let fy = clamp(((y - edge_y) as f32 + 0.5) / step as f32 - 0.5, 0.0, (sh - 1) as f32);
                let r0 = min(sh - 1, trunc_i32(fy));
                let r1 = min(sh - 1, r0 + 1);
                let ty = fy - r0 as f32;
                for x in 0..width {
                    let p = &mut p[x as usize * 4..x as usize * 4 + 4];
                    if !(p[3] > 0.0) {
                        continue;
                    }
                    let mut c = [p[0], p[1], p[2]];
                    if tones {
                        let fx = clamp(((x - edge_x) as f32 + 0.5) / step as f32 - 0.5, 0.0, (sw - 1) as f32);
                        let c0 = min(sw - 1, trunc_i32(fx));
                        let c1 = min(sw - 1, c0 + 1);
                        let tx = fx - c0 as f32;
                        let between = |f: Shared32| {
                            let top = f.at(r0 as usize * sw as usize);
                            let bottom = f.at(r1 as usize * sw as usize);
                            let (t0, t1) = (*top.add(c0 as usize), *top.add(c1 as usize));
                            let (b0, b1) = (*bottom.add(c0 as usize), *bottom.add(c1 as usize));
                            let upper = t0 + (t1 - t0) * tx;
                            let lower = b0 + (b1 - b0) * tx;
                            upper + (lower - upper) * ty
                        };
                        let base = clamp(between(mean_light) * clamp(shadows_luma(&c), 0.0, 1.0) + between(mean_squared), 0.0, 1.0);
                        let t = base * STEPS as f32;
                        // On purpose: a colour that is no number takes the first step,
                        // not a place far outside the table (see the top of the file).
                        let k = (if t >= 0.0 { min(STEPS, trunc_i32(t)) } else { 0 }) as usize;
                        let f = t - k as f32;
                        let gain = gain_at[k] + (gain_at[k + 1] - gain_at[k]) * f;
                        let moved = changed_at[k] + (changed_at[k + 1] - changed_at[k]) * f;
                        for channel in c.iter_mut() {
                            *channel *= gain;
                        }
                        // Pushed past white, a colour rolls off toward it with its hue kept.
                        let high = max3(c[0], c[1], c[2]);
                        if gain > 1.0 && high > 0.8 {
                            let soft = 0.8f32 + 0.2 * (1.0 - (-(high - 0.8) / 0.2f32).exp());
                            let pull = 1.0 + (soft / high - 1.0) * min(1.0f32, (gain - 1.0) * 4.0);
                            for channel in c.iter_mut() {
                                *channel *= pull;
                            }
                        }
                        if colour != 0.0 && moved > 0.0 {
                            let l = shadows_luma(&c);
                            let more = 1.0 + colour * moved;
                            for channel in c.iter_mut() {
                                *channel = max(0.0f32, l + (*channel - l) * more);
                            }
                        }
                    }
                    if midtones != 0.0 {
                        let l = shadows_luma(&c);
                        if l > 1e-4 && l < 1.0 {
                            let target = 0.5f32 + (l - 0.5) * (1.0 + midtones * 4.0 * l * (1.0 - l));
                            let ratio = max(0.0f32, target) / l;
                            for channel in c.iter_mut() {
                                *channel *= ratio;
                            }
                        }
                    }
                    for i in 0..3 {
                        p[i] += (c[i] - p[i]) * amount;
                    }
                }
            }
        },
    );
    0
}
static SHADOWS_PARAMETERS: Shared<[Parameter; 9]> = Shared([
    number(c"shadows", c"Shadows", 0.0, 100.0, 35.0, 1.0, Some(c" %"), None),
    number(c"lights", c"Lights", 0.0, 100.0, 0.0, 1.0, Some(c" %"), None),
    number(c"shadowRange", c"Shadow Range", 1.0, 100.0, 50.0, 1.0, Some(c" %"), None),
    number(c"lightRange", c"Light Range", 1.0, 100.0, 50.0, 1.0, Some(c" %"), None),
    number(c"radius", c"Radius", 1.0, 1000.0, 40.0, 0.5, Some(c" px"), None),
    number(c"edges", c"Edge Keeping", 0.0, 100.0, 60.0, 1.0, Some(c" %"), None),
    number(c"colour", c"Colour", -100.0, 100.0, 20.0, 1.0, Some(c" %"), None),
    number(c"midtones", c"Midtone Contrast", -100.0, 100.0, 0.0, 1.0, Some(c" %"), None),
    number(c"amount", c"Amount", 0.0, 100.0, 100.0, 1.0, Some(c" %"), None),
]);
static SHADOWS_HELP: Shared<[*const c_char; 9]> = Shared([
    c"How much the dark parts are lifted, by how dark their surroundings are".as_ptr(),
    c"How much the bright parts are brought down, by how bright their surroundings are".as_ptr(),
    c"How far up from black the tones count as shadows".as_ptr(),
    c"How far down from white the tones count as lights".as_ptr(),
    c"How far round each pixel its surroundings reach, in layer pixels".as_ptr(),
    c"How firmly the surroundings stop at edges, so nothing glows round an outline".as_ptr(),
    c"How much more colourful (or, below nought, greyer) the lifted and lowered parts become".as_ptr(),
    c"Steepens the middle tones, or below nought softens them".as_ptr(),
    c"How much of the change is laid over the layer".as_ptr(),
]);

// ---- Channel Shuffle ---------------------------------------------------------
// Each channel taken afresh from another, or from what the picture's colour
// measures -- its luminance, hue, saturation or lightness -- or set to white
// or black, and turned over if asked: red and blue traded, a layer made
// transparent where it is dark (Alpha From Luminance) or opaque all over
// (Alpha From White), or the colours inverted. It can change alpha, which the
// grades' span chain keeps as it came, so it works through process() and its
// shader alone, pixel by pixel in straight colour.
const CS_FROM_HUE: i32 = 5;
const CS_FROM_SATURATION: i32 = 6;
const CS_FROM_LIGHTNESS: i32 = 7;
const CS_FROM_COUNT: i32 = 10;
const CS_AMOUNT: usize = 8;
struct ShuffleSettings {
    from: [i32; 4],
    invert: [bool; 4],
    amount: f32,
}
impl ShuffleSettings {
    fn measures_hsl(&self) -> bool {
        self.from.iter().any(|&f| f == CS_FROM_HUE || f == CS_FROM_SATURATION || f == CS_FROM_LIGHTNESS)
    }
}
fn shuffle_settings(v: &[f32]) -> ShuffleSettings {
    let mut s = ShuffleSettings { from: [0; 4], invert: [false; 4], amount: 0.0 };
    for c in 0..4 {
        s.from[c] = clamp(lround(value(v, c * 2, c as f32)), 0, CS_FROM_COUNT - 1);
        s.invert[c] = value(v, c * 2 + 1, 0.0) > 0.5;
    }
    s.amount = clamp(value(v, CS_AMOUNT, 100.0) / 100.0f32, 0.0, 1.0);
    s
}
fn shuffle_is_inert(v: &[f32]) -> bool {
    let s = shuffle_settings(v);
    if s.amount <= 0.0 {
        return true;
    }
    for c in 0..4 {
        if s.from[c] != c as i32 || s.invert[c] {
            return false;
        }
    }
    true
}
unsafe extern "C" fn shuffle_inert(v: *const f32, n: i32) -> i32 {
    i32::from(shuffle_is_inert(values(v, n)))
}
unsafe extern "C" fn shuffle_process(
    pixels: *mut c_void,
    width: i32,
    height: i32,
    stride: i32,
    v: *const f32,
    n: i32,
    context: *const Context,
) -> i32 {
    let Some(context) = Context::read(context) else { return 1 };
    if context.depth != 32 {
        return 1;
    }
    let v = values(v, n);
    let s = shuffle_settings(v);
    if shuffle_is_inert(v) || width <= 0 || height <= 0 {
        return 0;
    }
    let hsl = s.measures_hsl();
    let rows = Pixels::new(pixels, stride);
    let s = &s;
    for_rows(
        &context,
        height,
        #[inline(always)]
        |begin, end| {
            for y in begin..end {
                let row = rows.floats(y, width as usize * 4);
                for p in row.chunks_exact_mut(4) {
                    let input = Rgb { r: p[0], g: p[1], b: p[2] };
                    let measured = if hsl { rgb_to_hsl(input) } else { Hsl::default() };
                    let source = [input.r, input.g, input.b, p[3], luma(input), measured.h, measured.s, measured.l, 1.0, 0.0];
                    let mut made = [0.0f32; 4];
                    for c in 0..4 {
                        let taken = source[s.from[c] as usize];
                        made[c] = if s.invert[c] { 1.0 - taken } else { taken };
                    }
                    for c in 0..3 {
                        made[c] = max(made[c], 0.0);
                    }
                    made[3] = clamp(made[3], 0.0, 1.0);
                    if s.amount >= 1.0 {
                        p.copy_from_slice(&made);
                        continue;
                    }
                    // Part of the way: mixed as the light each gives, colour times alpha.
                    let keep = 1.0 - s.amount;
                    let alpha = p[3] * keep + made[3] * s.amount;
                    for c in 0..3 {
                        let mixed = p[c] * p[3] * keep + made[c] * made[3] * s.amount;
                        p[c] = if alpha > 0.0 { mixed / alpha } else { 0.0 };
                    }
                    p[3] = alpha;
                }
            }
        },
    );
    0
}
const SHUFFLE_SOURCES: &CStr = c"Red\nGreen\nBlue\nAlpha\nLuminance\nHue\nSaturation\nLightness\nWhite\nBlack";
static SHUFFLE_PARAMETERS: Shared<[Parameter; 9]> = Shared([
    choice(c"red", c"Red From", SHUFFLE_SOURCES, CS_FROM_COUNT, 0),
    toggle(c"invertRed", c"Invert Red", false, None),
    choice(c"green", c"Green From", SHUFFLE_SOURCES, CS_FROM_COUNT, 1),
    toggle(c"invertGreen", c"Invert Green", false, None),
    choice(c"blue", c"Blue From", SHUFFLE_SOURCES, CS_FROM_COUNT, 2),
    toggle(c"invertBlue", c"Invert Blue", false, None),
    choice(c"alpha", c"Alpha From", SHUFFLE_SOURCES, CS_FROM_COUNT, 3),
    toggle(c"invertAlpha", c"Invert Alpha", false, None),
    number(c"amount", c"Amount", 0.0, 100.0, 100.0, 1.0, Some(c" %"), None),
]);
static SHUFFLE_HELP: Shared<[*const c_char; 9]> = Shared([
    c"Where the red channel comes from: a channel, what the colour measures, or white or black".as_ptr(),
    c"Turns the red channel over: dark for light".as_ptr(),
    c"Where the green channel comes from".as_ptr(),
    c"Turns the green channel over".as_ptr(),
    c"Where the blue channel comes from".as_ptr(),
    c"Turns the blue channel over".as_ptr(),
    c"Where the alpha comes from: Luminance makes the layer clear where it is dark, White makes it opaque all over".as_ptr(),
    c"Turns the alpha over: clear where it was opaque".as_ptr(),
    c"How much of the shuffled picture replaces the picture".as_ptr(),
]);
// The same on the card, sum for sum, the measures as rgbToHsl() takes them.
const SHUFFLE_SHADER: &str = concat!(
    "int csWhole(float v){return int(v<0.?-floor(-v+.5):floor(v+.5));}",
    "vec3 csHsl(vec3 c){c=clamp(c,0.,1.);float hi=max(c.r,max(c.g,c.b)),lo=min(c.r,min(c.g,c.b));float d=hi-lo,l=(hi+lo)*.5;",
    "if(d<1e-7)return vec3(0.,0.,l);float h=hi==c.r?(c.g-c.b)/d:hi==c.g?(c.b-c.r)/d+2.:(c.r-c.g)/d+4.;",
    "h/=6.;if(h<0.)h+=1.;return vec3(h,d/(1.-abs(2.*l-1.)),l);}",
    "vec4 wavyEffect(vec4 v,vec2 p,vec2 s){",
    "float amount=clamp(values[8]/100.,0.,1.);if(amount<=0.)return v;",
    "int from[4];bool turn[4];bool same=true;bool measure=false;",
    "for(int c=0;c<4;++c){from[c]=clamp(csWhole(values[c*2]),0,9);turn[c]=values[c*2+1]>.5;",
    "same=same&&from[c]==c&&!turn[c];measure=measure||(from[c]>=5&&from[c]<=7);}",
    "if(same)return v;",
    "vec3 m=measure?csHsl(v.rgb):vec3(0.);float lum=v.r*.2126+v.g*.7152+v.b*.0722;",
    "float source[10]=float[10](v.r,v.g,v.b,v.a,lum,m.x,m.y,m.z,1.,0.);",
    "vec4 made;for(int c=0;c<4;++c){float taken=source[from[c]];made[c]=turn[c]?1.-taken:taken;}",
    "made.rgb=max(made.rgb,vec3(0.));made.a=clamp(made.a,0.,1.);",
    "if(amount>=1.)return made;",
    "float keep=1.-amount,alpha=v.a*keep+made.a*amount;",
    "vec3 mixed=v.rgb*v.a*keep+made.rgb*made.a*amount;",
    "return vec4(alpha>0.?mixed/alpha:vec3(0.),alpha);}\0"
);

// ---- Auto Balance ------------------------------------------------------------
// The layer measured and its range stretched: what is darkest made black and
// what is lightest white, each channel on its own (which takes a colour cast
// away with the dullness) or all three together (which keeps the colours and
// only adds contrast). Shadow Clip and Light Clip let that much of the layer,
// by how much of it shows, go past black and white, so a few stray pixels do
// not hold the range open. Neutral Midtones then bends each channel so what
// is nearly grey in the middle tones comes out grey. Measured afresh on every
// frame over the whole layer, each pixel counted by its alpha; every sum is
// taken band by band in one order however the rows are shared among cores.
const AB_STRETCH: usize = 0;
const AB_SHADOW_CLIP: usize = 1;
const AB_LIGHT_CLIP: usize = 2;
const AB_NEUTRAL: usize = 3;
const AB_AMOUNT: usize = 4;
const AB_BINS: usize = 1024;
const AB_BANDS: i32 = 64;
const AB_GREY_BANDS: i32 = 256;
fn auto_balance_is_inert(v: &[f32]) -> bool {
    divided(v, AB_AMOUNT, 100.0, 100.0) <= 0.0
}
unsafe extern "C" fn auto_balance_inert(v: *const f32, n: i32) -> i32 {
    i32::from(auto_balance_is_inert(values(v, n)))
}
/// Where the running sum of `bins` passes `target`, from the dark end or (from_top)
/// the light end, placed within the bin it lands in by how far into it.
fn ab_clip_point(bins: &[f64], target: f64, from_top: bool) -> f64 {
    let mut run = 0.0f64;
    for i in 0..AB_BINS {
        let at = if from_top { AB_BINS - 1 - i } else { i };
        let here = bins[at];
        if here > 0.0 && run + here >= target {
            let into = (target - run) / here;
            return if from_top { (at as f64 + 1.0 - into) / AB_BINS as f64 } else { (at as f64 + into) / AB_BINS as f64 };
        }
        run += here;
    }
    if from_top {
        0.0
    } else {
        1.0
    }
}
/// A channel's value as the histogram and the range take it: nought for
/// nothing (or no number), past one only in a picture brighter than white.
#[inline]
fn ab_measured(f: f32) -> f32 {
    if f > 0.0 {
        f
    } else {
        0.0
    }
}
/// The rows of a layer from `begin` to `end` that band `band` of `count` has.
#[inline]
fn band_rows(height: i32, band: i32, count: i32) -> (i32, i32) {
    ((i64::from(height) * i64::from(band) / i64::from(count)) as i32, (i64::from(height) * i64::from(band + 1) / i64::from(count)) as i32)
}
/// Per-band results many workers write at once, each its own band.
struct Bands<T>(*mut T);
// SAFETY: each worker writes only the band it was given.
unsafe impl<T> Sync for Bands<T> {}
impl<T> Bands<T> {
    /// # Safety
    /// `index` lies within what the pointer holds and no other worker has it.
    #[allow(clippy::mut_from_ref)]
    unsafe fn at(&self, index: usize) -> &mut T {
        &mut *self.0.add(index)
    }
}
struct AbTally {
    bins: Vec<f64>,
    low: [f32; 3],
    high: [f32; 3],
    shown: f64,
}
#[derive(Clone, Copy)]
struct AbGrey {
    sum: [f64; 3],
    weight: f64,
}
unsafe extern "C" fn auto_balance_process(
    pixels: *mut c_void,
    width: i32,
    height: i32,
    stride: i32,
    v: *const f32,
    n: i32,
    context: *const Context,
) -> i32 {
    let Some(context) = Context::read(context) else { return 1 };
    if context.depth != 32 {
        return 1;
    }
    let v = values(v, n);
    if width <= 0 || height <= 0 || auto_balance_is_inert(v) {
        return 0;
    }
    let together = lround(value(v, AB_STRETCH, 0.0)) == 1;
    let shadow_clip = clamp(f64::from(divided(v, AB_SHADOW_CLIP, 0.1, 100.0)), 0.0, 0.2);
    let light_clip = clamp(f64::from(divided(v, AB_LIGHT_CLIP, 0.1, 100.0)), 0.0, 0.2);
    let neutral = value(v, AB_NEUTRAL, 0.0) >= 0.5;
    let amount = clamp(divided(v, AB_AMOUNT, 100.0, 100.0), 0.0, 1.0);
    let rows = Pixels::new(pixels, stride);
    let w = width as usize;
    // 1. Each band of rows counts its own histograms, darkest and lightest.
    let bands = min(height, AB_BANDS);
    let mut tallies: Vec<AbTally> =
        (0..bands).map(|_| AbTally { bins: vec![0.0; 3 * AB_BINS], low: [3.0e38; 3], high: [-3.0e38; 3], shown: 0.0 }).collect();
    {
        let tally = Bands(tallies.as_mut_ptr());
        for_rows(
            &context,
            bands,
            #[inline(always)]
            |begin, end| {
                for band in begin..end {
                    let t = tally.at(band as usize);
                    let (y0, y1) = band_rows(height, band, bands);
                    for y in y0..y1 {
                        for p in rows.floats(y, w * 4).chunks_exact(4) {
                            let a = p[3];
                            if !(a > 0.0) {
                                continue;
                            }
                            t.shown += f64::from(a);
                            for c in 0..3 {
                                let f = ab_measured(p[c]);
                                let bin = min(trunc_i32(min(f, 1.0f32) * AB_BINS as f32), AB_BINS as i32 - 1) as usize;
                                t.bins[c * AB_BINS + bin] += f64::from(a);
                                t.low[c] = min(t.low[c], f);
                                t.high[c] = max(t.high[c], f);
                            }
                        }
                    }
                }
            },
        );
    }
    let mut bins = vec![0.0f64; 3 * AB_BINS];
    let mut low = [3.0e38f32; 3];
    let mut high = [-3.0e38f32; 3];
    let mut shown = 0.0f64;
    for t in &tallies {
        shown += t.shown;
        for c in 0..3 {
            for i in 0..AB_BINS {
                bins[c * AB_BINS + i] += t.bins[c * AB_BINS + i];
            }
            low[c] = min(low[c], t.low[c]);
            high[c] = max(high[c], t.high[c]);
        }
    }
    if !(shown > 0.0) {
        return 0;
    }
    // 2. Each channel's range: from where Shadow Clip of the layer lies below
    //    to where Light Clip lies above, never past what is there.
    let mut from = [0.0f64; 3];
    let mut to = [0.0f64; 3];
    if together {
        let mut all = vec![0.0f64; AB_BINS];
        for i in 0..AB_BINS {
            all[i] = bins[i] + bins[AB_BINS + i] + bins[2 * AB_BINS + i];
        }
        let least = f64::from(min3(low[0], low[1], low[2]));
        let most = f64::from(max3(high[0], high[1], high[2]));
        let a = max(least, ab_clip_point(&all, 3.0 * shown * shadow_clip, false));
        let b = min(most, ab_clip_point(&all, 3.0 * shown * light_clip, true));
        for c in 0..3 {
            from[c] = a;
            to[c] = b;
        }
    } else {
        for c in 0..3 {
            let own = &bins[c * AB_BINS..(c + 1) * AB_BINS];
            from[c] = max(f64::from(low[c]), ab_clip_point(own, shown * shadow_clip, false));
            to[c] = min(f64::from(high[c]), ab_clip_point(own, shown * light_clip, true));
        }
    }
    // A channel all one value (a flat colour) is left as it is.
    let mut offset = [0.0f32; 3];
    let mut gain = [0.0f32; 3];
    for c in 0..3 {
        let flat = !(to[c] - from[c] >= 1e-3);
        offset[c] = if flat { 0.0 } else { from[c] as f32 };
        gain[c] = if flat { 1.0 } else { (1.0 / (to[c] - from[c])) as f32 };
    }
    // Clipped to white too, unless the layer is brighter than white already.
    let top = if max3(high[0], high[1], high[2]) > 1.0 { 3.0e38f32 } else { 1.0f32 };
    let stretched = |p: &[f32]| -> [f32; 3] {
        let mut out = [0.0f32; 3];
        for c in 0..3 {
            out[c] = min(max((ab_measured(p[c]) - offset[c]) * gain[c], 0.0f32), top);
        }
        out
    };
    // 3. Neutral Midtones: the mean of what is nearly grey in the middle tones,
    //    once stretched, and each channel bent by the power that takes its mean
    //    to the grey of the three.
    let mut power = [1.0f32; 3];
    if neutral {
        let grey_bands = min(height, AB_GREY_BANDS);
        let mut greys = vec![AbGrey { sum: [0.0; 3], weight: 0.0 }; grey_bands as usize];
        {
            let grey = Bands(greys.as_mut_ptr());
            let stretched = &stretched;
            for_rows(
                &context,
                grey_bands,
                #[inline(always)]
                |begin, end| {
                    for band in begin..end {
                        let g = grey.at(band as usize);
                        *g = AbGrey { sum: [0.0; 3], weight: 0.0 };
                        let (y0, y1) = band_rows(height, band, grey_bands);
                        for y in y0..y1 {
                            // A row's sums in single precision, then into the band's: every
                            // pixel adds, a weight of nought where it is not a grey midtone,
                            // which costs less than asking.
                            let mut sum = [0.0f32; 3];
                            let mut weight = 0.0f32;
                            for p in rows.floats(y, w * 4).chunks_exact(4) {
                                let s = stretched(p);
                                let most = max(s[0], max(s[1], s[2]));
                                let least = min(s[0], min(s[1], s[2]));
                                let lightness = (most + least) * 0.5;
                                let a = if p[3] > 0.0 && lightness >= 0.2 && lightness <= 0.8 && most - least < 0.2 { p[3] } else { 0.0 };
                                sum[0] += s[0] * a;
                                sum[1] += s[1] * a;
                                sum[2] += s[2] * a;
                                weight += a;
                            }
                            for c in 0..3 {
                                g.sum[c] += f64::from(sum[c]);
                            }
                            g.weight += f64::from(weight);
                        }
                    }
                },
            );
        }
        let mut sum = [0.0f64; 3];
        let mut weight = 0.0f64;
        for g in &greys {
            for c in 0..3 {
                sum[c] += g.sum[c];
            }
            weight += g.weight;
        }
        if weight > shown * 1e-3 {
            let mean = [sum[0] / weight, sum[1] / weight, sum[2] / weight];
            let grey = (mean[0] + mean[1] + mean[2]) / 3.0;
            for c in 0..3 {
                if mean[c] > 0.02 && mean[c] < 0.98 && grey > 0.02 && grey < 0.98 {
                    power[c] = clamp(grey.ln() / mean[c].ln(), 0.5, 2.0) as f32;
                }
            }
        }
    }
    // The bend read from tables: 4096 steps from 1/64 to white, and as many
    // again below 1/64, where it is steep, each step 64 times finer -- close
    // enough to follow it to well under a millionth from 1/4096 up. Worked out
    // in full only past white. (The C++ shared the 6 x 16 pieces among cores;
    // the same numbers one after another take no longer than waking them.)
    const STEPS: usize = 4096;
    let mut bend: [Vec<f32>; 3] = [Vec::new(), Vec::new(), Vec::new()];
    let mut bend_low: [Vec<f32>; 3] = [Vec::new(), Vec::new(), Vec::new()];
    for c in 0..3 {
        if power[c] != 1.0 {
            bend[c] = vec![0.0; STEPS + 1];
            bend_low[c] = vec![0.0; STEPS + 1];
            for i in 0..=STEPS {
                bend[c][i] = (i as f64 * (1.0 / STEPS as f64)).powf(f64::from(power[c])) as f32;
                bend_low[c][i] = (i as f64 * (1.0 / (64.0 * STEPS as f64))).powf(f64::from(power[c])) as f32;
            }
        }
    }
    // 4. Laid over the layer by Amount.
    let (bend, bend_low, stretched) = (&bend, &bend_low, &stretched);
    for_rows(
        &context,
        height,
        #[inline(always)]
        |begin, end| {
            for y in begin..end {
                for p in rows.floats(y, w * 4).chunks_exact_mut(4) {
                    if !(p[3] > 0.0) {
                        continue;
                    }
                    let s = stretched(p);
                    for c in 0..3 {
                        let mut made = s[c];
                        if power[c] != 1.0 {
                            if made > 1.0 {
                                made = made.powf(power[c]);
                            } else {
                                let low = made < 1.0f32 / 64.0;
                                let table = if low { &bend_low[c] } else { &bend[c] };
                                let at = made * if low { (64 * STEPS) as f32 } else { STEPS as f32 };
                                let i = min(trunc_i32(at), STEPS as i32 - 1) as usize;
                                made = table[i] + (table[i + 1] - table[i]) * (at - i as f32);
                            }
                        }
                        p[c] += (made - p[c]) * amount;
                    }
                }
            }
        },
    );
    0
}
static AUTO_BALANCE_PARAMETERS: Shared<[Parameter; 5]> = Shared([
    choice(c"stretch", c"Stretch", c"Each Channel\nAll Together", 2, 0),
    number(c"shadowClip", c"Shadow Clip", 0.0, 20.0, 0.1, 0.01, Some(c" %"), None),
    number(c"lightClip", c"Light Clip", 0.0, 20.0, 0.1, 0.01, Some(c" %"), None),
    toggle(c"neutral", c"Neutral Midtones", false, None),
    number(c"amount", c"Amount", 0.0, 100.0, 100.0, 1.0, Some(c" %"), None),
]);
static AUTO_BALANCE_HELP: Shared<[*const c_char; 5]> = Shared([
    c"Each Channel: red, green and blue stretched on their own, which takes a colour cast away too. All Together: one stretch for all three, which keeps the colours and only adds contrast".as_ptr(),
    c"How much of the layer may go to pure black, so a few stray dark pixels do not hold the range open".as_ptr(),
    c"How much of the layer may go to pure white".as_ptr(),
    c"Bends each channel so what is nearly grey in the middle tones comes out grey".as_ptr(),
    c"How much of the change is laid over the layer".as_ptr(),
]);

// ---- Equalize ------------------------------------------------------------------
// The layer's tones spread out evenly: each tone taken to where it stands
// among all of the layer's, so a picture bunched into a few tones opens out
// across the whole range. Brightness spreads the brightness and keeps each
// pixel's colour (its channels scaled together, and scaled back down rather
// than clipped where one would pass white); Each Channel spreads red, green
// and blue on their own, which takes casts away too; Together spreads the
// three as one. Contrast Limit caps how much of the layer one tone may claim
// before the spreading -- what is over the cap is shared out among all the
// tones -- so a large flat area cannot tear the rest apart: at 0 all of it
// is shared out and nothing changes, at 100 nothing is capped. Measured
// afresh on every frame over the whole layer, each pixel counted by its
// alpha, band by band and summed in one order.
const EQ_STYLE: usize = 0;
const EQ_LIMIT: usize = 1;
const EQ_AMOUNT: usize = 2;
const EQ_BINS: usize = 1024;
const EQ_BANDS: i32 = 64;
fn equalize_is_inert(v: &[f32]) -> bool {
    divided(v, EQ_AMOUNT, 100.0, 100.0) <= 0.0 || divided(v, EQ_LIMIT, 50.0, 100.0) <= 0.0
}
unsafe extern "C" fn equalize_inert(v: *const f32, n: i32) -> i32 {
    i32::from(equalize_is_inert(values(v, n)))
}
#[inline]
fn eq_luma(p: &[f32]) -> f32 {
    0.2126 * p[0] + 0.7152 * p[1] + 0.0722 * p[2]
}
#[inline]
fn eq_bin(f: f32) -> usize {
    if f > 0.0 {
        min(trunc_i32(min(f, 1.0f32) * EQ_BINS as f32), EQ_BINS as i32 - 1) as usize
    } else {
        0
    }
}
/// A tone through a curve of EQ_BINS + 1 steps; below nought and past one, as it is.
#[inline]
fn eq_through(curve: &[f32], f: f32) -> f32 {
    if !(f > 0.0) {
        return f;
    }
    if f >= 1.0 {
        return f;
    }
    let at = f * EQ_BINS as f32;
    let i = min(trunc_i32(at), EQ_BINS as i32 - 1) as usize;
    curve[i] + (curve[i + 1] - curve[i]) * (at - i as f32)
}
unsafe extern "C" fn equalize_process(
    pixels: *mut c_void,
    width: i32,
    height: i32,
    stride: i32,
    v: *const f32,
    n: i32,
    context: *const Context,
) -> i32 {
    let Some(context) = Context::read(context) else { return 1 };
    if context.depth != 32 {
        return 1;
    }
    let v = values(v, n);
    if width <= 0 || height <= 0 || equalize_is_inert(v) {
        return 0;
    }
    let style = clamp(lround(value(v, EQ_STYLE, 0.0)), 0, 2);
    // The cap, in shares of an even spread: nought at 0, where everything is
    // shared out evenly and every tone stays where it was; about 1 at 30, 5 at
    // 50, 50 at 75 and 1023 at 100, where no tone is held back.
    let limit = clamp(f64::from(divided(v, EQ_LIMIT, 50.0, 100.0)), 0.0, 1.0);
    let cap = (limit * limit * 10.0).exp2() - 1.0;
    let amount = clamp(divided(v, EQ_AMOUNT, 100.0, 100.0), 0.0, 1.0);
    let curves = if style == 1 { 3 } else { 1 };
    let rows = Pixels::new(pixels, stride);
    let w = width as usize;
    // 1. Each band of rows counts its own histograms.
    let bands = min(height, EQ_BANDS);
    let mut tallies: Vec<Vec<f64>> = (0..bands).map(|_| vec![0.0f64; 3 * EQ_BINS]).collect();
    {
        let tally = Bands(tallies.as_mut_ptr());
        for_rows(
            &context,
            bands,
            #[inline(always)]
            |begin, end| {
                for band in begin..end {
                    let t = tally.at(band as usize);
                    let (y0, y1) = band_rows(height, band, bands);
                    for y in y0..y1 {
                        for p in rows.floats(y, w * 4).chunks_exact(4) {
                            let a = p[3];
                            if !(a > 0.0) {
                                continue;
                            }
                            if style == 0 {
                                t[eq_bin(eq_luma(p))] += f64::from(a);
                            } else {
                                for c in 0..3 {
                                    let which = if style == 1 { c } else { 0 };
                                    t[which * EQ_BINS + eq_bin(p[c])] += f64::from(a);
                                }
                            }
                        }
                    }
                }
            },
        );
    }
    // 2. Each histogram capped, what was over shared out evenly, and summed up
    //    into the curve that takes a tone to its standing.
    let mut curve = vec![0.0f32; curves * (EQ_BINS + 1)];
    for c in 0..curves {
        let mut bins = vec![0.0f64; EQ_BINS];
        for t in &tallies {
            for i in 0..EQ_BINS {
                bins[i] += t[c * EQ_BINS + i];
            }
        }
        let mut total = 0.0f64;
        for &b in &bins {
            total += b;
        }
        if !(total > 0.0) {
            return 0;
        }
        let most = total / EQ_BINS as f64 * cap;
        let mut over = 0.0f64;
        for b in bins.iter_mut() {
            if *b > most {
                over += *b - most;
                *b = most;
            }
        }
        let share = over / EQ_BINS as f64;
        let to = &mut curve[c * (EQ_BINS + 1)..(c + 1) * (EQ_BINS + 1)];
        let mut run = 0.0f64;
        to[0] = 0.0;
        for i in 0..EQ_BINS {
            run += bins[i] + share;
            to[i + 1] = min(run / total, 1.0f64) as f32;
        }
        to[EQ_BINS] = 1.0;
    }
    // 3. Laid over the layer by Amount.
    let curve = &curve;
    for_rows(
        &context,
        height,
        #[inline(always)]
        |begin, end| {
            for y in begin..end {
                for p in rows.floats(y, w * 4).chunks_exact_mut(4) {
                    if !(p[3] > 0.0) {
                        continue;
                    }
                    let mut made = [0.0f32; 3];
                    if style == 0 {
                        let lightness = eq_luma(p);
                        if !(lightness > 0.0) {
                            continue;
                        }
                        let ratio = eq_through(curve, lightness) / lightness;
                        for c in 0..3 {
                            made[c] = p[c] * ratio;
                        }
                        let most = max(made[0], max(made[1], made[2]));
                        let top = max(1.0f32, max(p[0], max(p[1], p[2])));
                        if most > top {
                            for m in made.iter_mut() {
                                *m *= top / most;
                            }
                        }
                    } else {
                        for c in 0..3 {
                            let own = if style == 1 { c * (EQ_BINS + 1) } else { 0 };
                            made[c] = eq_through(&curve[own..], p[c]);
                        }
                    }
                    for c in 0..3 {
                        p[c] += (made[c] - p[c]) * amount;
                    }
                }
            }
        },
    );
    0
}
static EQUALIZE_PARAMETERS: Shared<[Parameter; 3]> = Shared([
    choice(c"style", c"Spread", c"Brightness\nEach Channel\nTogether", 3, 0),
    number(c"limit", c"Contrast Limit", 0.0, 100.0, 50.0, 1.0, Some(c" %"), None),
    number(c"amount", c"Amount", 0.0, 100.0, 100.0, 1.0, Some(c" %"), None),
]);
static EQUALIZE_HELP: Shared<[*const c_char; 3]> = Shared([
    c"Brightness: the brightness spread out, each pixel keeping its colour. Each Channel: red, green and blue spread on their own, which takes casts away too. Together: the three spread as one".as_ptr(),
    c"How steeply any stretch of tones may be spread out: lower is gentler and keeps grain down, 0 changes nothing, 100 spreads them all the way".as_ptr(),
    c"How much of the change is laid over the layer".as_ptr(),
]);

// ---- Selective Color -----------------------------------------------------------
// Ink added or taken away one family of colours at a time: the reds, yellows,
// greens, cyans, blues and magentas, and the whites, neutrals and blacks. A
// pixel is split among the families with nothing left over. Its highest
// channel's lead over the middle one is its share of that channel's family
// (red, green or blue); the middle one's lead over the lowest is its share of
// the mix of the two highest (yellow, cyan or magenta); the rest is grey,
// which goes to the whites above half way, the blacks below it and the
// neutrals between. So every pixel's shares add up to one, and black added to
// every family darkens every pixel alike. The inks are red, green and blue
// taken away from white: cyan for red, magenta for green, yellow for blue, and
// black for all three. Relative adds to the ink a pixel already has, in
// proportion -- pure white has none and stays white, and the black goes by the
// pixel's own black, one less its highest channel; Absolute adds the ink as it
// is. Ink stops at none and at full, and a channel beyond 1 keeps its lead.
const SC_METHOD: usize = 0;
const SC_INKS: usize = 1;
const SELECTIVE_FAMILIES: usize = 9;
struct Selective {
    relative: bool,
    ink: [[f32; 4]; SELECTIVE_FAMILIES],
}
impl Grade for Selective {
    fn from_values(v: &[f32]) -> Self {
        let mut s = Selective { relative: lround(value(v, SC_METHOD, 0.0)) != 1, ink: [[0.0; 4]; SELECTIVE_FAMILIES] };
        for f in 0..SELECTIVE_FAMILIES {
            for k in 0..4 {
                s.ink[f][k] = clamp(divided(v, SC_INKS + f * 4 + k, 0.0, 100.0), -1.0, 1.0);
            }
        }
        s
    }
    fn inert(v: &[f32]) -> bool {
        let s = Self::from_values(v);
        for family in &s.ink {
            for &k in family {
                if k != 0.0 {
                    return false;
                }
            }
        }
        true
    }
    #[inline(always)]
    fn apply(&self, p: &mut [f32]) {
        let (ink, relative) = (self.ink, self.relative);
        grade_span(
            p,
            #[inline(always)]
            |c| {
                let r = clamp(c.r, 0.0, 1.0);
                let g = clamp(c.g, 0.0, 1.0);
                let b = clamp(c.b, 0.0, 1.0);
                let hi = max3(r, g, b);
                let lo = min3(r, g, b);
                let mid = max(min(r, g), min(max(r, g), b));
                // Red, green, blue and black ink: each family's by the pixel's share of it.
                let mut sum = [0.0f32; 4];
                let mut add = |ink: [f32; 4], share: f32| {
                    let share = if share > 0.0 { share } else { 0.0 };
                    for k in 0..4 {
                        sum[k] += share * ink[k];
                    }
                };
                let of_three = |first: bool, second: bool, families: [usize; 3]| {
                    let mut own = [0.0f32; 4];
                    for (k, own) in own.iter_mut().enumerate() {
                        let (a, b, c) = (ink[families[0]][k], ink[families[1]][k], ink[families[2]][k]);
                        *own = if first {
                            a
                        } else if second {
                            b
                        } else {
                            c
                        };
                    }
                    own
                };
                add(of_three((r >= g) & (r >= b), g >= b, [0, 2, 4]), hi - mid);
                add(of_three((b <= r) & (b <= g), r <= g, [1, 3, 5]), mid - lo);
                add(ink[6], 2.0 * lo - 1.0);
                add(ink[7], 1.0 - max(hi - lo, (hi + lo - 1.0).abs()));
                add(ink[8], 1.0 - 2.0 * hi);
                let own = [1.0 - r, 1.0 - g, 1.0 - b];
                let (darkness, black) = (1.0 - hi, sum[3]);
                let mut out = [c.r, c.g, c.b];
                for i in 0..3 {
                    let change = if relative { sum[i] * own[i] + black * darkness } else { sum[i] + black };
                    out[i] -= clamp(own[i] + change, 0.0, 1.0) - own[i];
                }
                Rgb { r: out[0], g: out[1], b: out[2] }
            },
        );
    }
}
const SELECTIVE_COUNT: usize = 1 + SELECTIVE_FAMILIES * 6;
const fn selective_parameters() -> [Parameter; SELECTIVE_COUNT] {
    let labels = [c"Reds", c"Yellows", c"Greens", c"Cyans", c"Blues", c"Magentas", c"Whites", c"Neutrals", c"Blacks"];
    let cyans = [
        c"redsCyan",
        c"yellowsCyan",
        c"greensCyan",
        c"cyansCyan",
        c"bluesCyan",
        c"magentasCyan",
        c"whitesCyan",
        c"neutralsCyan",
        c"blacksCyan",
    ];
    let magentas = [
        c"redsMagenta",
        c"yellowsMagenta",
        c"greensMagenta",
        c"cyansMagenta",
        c"bluesMagenta",
        c"magentasMagenta",
        c"whitesMagenta",
        c"neutralsMagenta",
        c"blacksMagenta",
    ];
    let yellows = [
        c"redsYellow",
        c"yellowsYellow",
        c"greensYellow",
        c"cyansYellow",
        c"bluesYellow",
        c"magentasYellow",
        c"whitesYellow",
        c"neutralsYellow",
        c"blacksYellow",
    ];
    let blacks = [
        c"redsBlack",
        c"yellowsBlack",
        c"greensBlack",
        c"cyansBlack",
        c"bluesBlack",
        c"magentasBlack",
        c"whitesBlack",
        c"neutralsBlack",
        c"blacksBlack",
    ];
    let mut out = [group_end(); SELECTIVE_COUNT];
    out[0] = choice(c"method", c"Method", c"Relative\nAbsolute", 2, 0);
    let mut i = 0;
    while i < SELECTIVE_FAMILIES {
        let at = 1 + i * 6;
        out[at] = group(labels[i], true);
        out[at + 1] = number(cyans[i], c"Cyan", -100.0, 100.0, 0.0, 1.0, Some(c" %"), None);
        out[at + 2] = number(magentas[i], c"Magenta", -100.0, 100.0, 0.0, 1.0, Some(c" %"), None);
        out[at + 3] = number(yellows[i], c"Yellow", -100.0, 100.0, 0.0, 1.0, Some(c" %"), None);
        out[at + 4] = number(blacks[i], c"Black", -100.0, 100.0, 0.0, 1.0, Some(c" %"), None);
        out[at + 5] = group_end();
        i += 1;
    }
    out
}
static SELECTIVE_PARAMETERS: Shared<[Parameter; SELECTIVE_COUNT]> = Shared(selective_parameters());
macro_rules! selective_help {
    ($about:literal, $plural:literal) => {
        [
            text(concat!($about, "\0")),
            text(concat!("Cyan in the ", $plural, ": more takes red away, below 0 gives it back\0")),
            text(concat!("Magenta in the ", $plural, ": more takes green away, below 0 gives it back\0")),
            text(concat!("Yellow in the ", $plural, ": more takes blue away, below 0 gives it back\0")),
            text(concat!("Black in the ", $plural, ": more darkens them, below 0 lightens them\0")),
            std::ptr::null(),
        ]
    };
}
const fn selective_help() -> [*const c_char; SELECTIVE_COUNT] {
    let each = [
        selective_help!("The reds: where red stands over the other two", "reds"),
        selective_help!("The yellows: where red and green stand over blue", "yellows"),
        selective_help!("The greens: where green stands over the other two", "greens"),
        selective_help!("The cyans: where green and blue stand over red", "cyans"),
        selective_help!("The blues: where blue stands over the other two", "blues"),
        selective_help!("The magentas: where red and blue stand over green", "magentas"),
        selective_help!("The whites: the grey in a colour above half way, all of it in white", "whites"),
        selective_help!("The neutrals: the grey in a colour between, all of it in mid grey", "neutrals"),
        selective_help!("The blacks: the grey in a colour below half way, all of it in black", "blacks"),
    ];
    let mut out = [std::ptr::null(); SELECTIVE_COUNT];
    out[0] = text(concat!(
        "Relative: ink added in proportion to the ink already there, so pure white stays white and black goes by how dark ",
        "a pixel is. Absolute: the ink added as it is\0"
    ));
    let mut i = 0;
    while i < SELECTIVE_FAMILIES * 6 {
        out[1 + i] = each[i / 6][i % 6];
        i += 1;
    }
    out
}
static SELECTIVE_HELP: Shared<[*const c_char; SELECTIVE_COUNT]> = Shared(selective_help());
// The same on the card, sum for sum.
const SELECTIVE_SHADER: &str = concat!(
    r#"
float scInk(int family, int k) { return clamp(values[1 + family * 4 + k] / 100., -1., 1.); }
vec4 scAdd(vec4 sum, int family, float share) {
  if (share > 0.) sum += share * vec4(scInk(family, 0), scInk(family, 1), scInk(family, 2), scInk(family, 3));
  return sum;
}
vec4 wavyEffect(vec4 v, vec2 p, vec2 s) {
  vec3 c = clamp(v.rgb, 0., 1.);
  float hi = max(c.r, max(c.g, c.b)), lo = min(c.r, min(c.g, c.b));
  float mid = max(min(c.r, c.g), min(max(c.r, c.g), c.b));
  vec4 sum = vec4(0.);
  sum = scAdd(sum, c.r >= c.g && c.r >= c.b ? 0 : c.g >= c.b ? 2 : 4, hi - mid);
  sum = scAdd(sum, c.b <= c.r && c.b <= c.g ? 1 : c.r <= c.g ? 3 : 5, mid - lo);
  sum = scAdd(sum, 6, 2. * lo - 1.);
  sum = scAdd(sum, 7, 1. - max(hi - lo, abs(hi + lo - 1.)));
  sum = scAdd(sum, 8, 1. - 2. * hi);
  vec3 own = 1. - c;
  vec3 change = int(floor(values[0] + .5)) != 1 ? sum.rgb * own + sum.a * (1. - hi) : sum.rgb + sum.a;
  return vec4(v.rgb - (clamp(own + change, 0., 1.) - own), v.a);
}"#,
    "\0"
);

// ---- the pack ---------------------------------------------------------------
const fn grade<G: Grade>(id: &'static std::ffi::CStr, parameters: &'static [Parameter], shader: &'static str) -> Effect {
    let mut e = Effect::new(id, id, c"Color Correction", 4, 0, parameters);
    e.process = Some(process::<G>);
    e.inert = Some(inert::<G>);
    e.prepare = Some(prepare::<G>);
    e.span = Some(span::<G>);
    e.release = Some(release::<G>);
    e.shader = text(shader);
    e.flags |= wavy_sdk::WFX_CARD;
    e
}

/// A grade like the rest, with its controls explained.
const fn explained<G: Grade>(
    id: &'static CStr,
    parameters: &'static [Parameter],
    shader: &'static str,
    help: *const *const c_char,
) -> Effect {
    let mut e = grade::<G>(id, parameters, shader);
    e.help = help;
    e
}

static EFFECTS: Shared<[Effect; 17]> = Shared(wavy_sdk::going_by_the_box([
    grade::<Curves>(c"Curves", &CURVES_PARAMETERS.0, CURVES_SHADER).at_any_size().halves(),
    grade::<HslGrade>(c"HSL", &HSL_PARAMETERS.0, HSL_SHADER).at_any_size(),
    // A grade like the rest, with its ranges' controls explained.
    explained::<HueRanges>(c"Hue Ranges", &HUE_RANGES_PARAMETERS.0, HUE_RANGES_SHADER, HUE_RANGES_HELP.0.as_ptr()).at_any_size(),
    grade::<Levels>(c"Levels", &LEVELS_PARAMETERS.0, LEVELS_SHADER).at_any_size(),
    grade::<Exposure>(c"Exposure", &EXPOSURE_PARAMETERS.0, EXPOSURE_SHADER).at_any_size(),
    grade::<Brightness>(c"Brightness & Contrast", &BRIGHTNESS_PARAMETERS.0, BRIGHTNESS_SHADER).at_any_size(),
    grade::<Vibrance>(c"Vibrance", &VIBRANCE_PARAMETERS.0, VIBRANCE_SHADER).at_any_size().halves(),
    grade::<Balance>(c"Color Balance", &BALANCE_PARAMETERS.0, BALANCE_SHADER).at_any_size().halves(),
    grade::<ThreeWay>(c"Three-Way Color Corrector", &THREE_WAY_PARAMETERS.0, THREE_WAY_SHADER).at_any_size(),
    grade::<Temperature>(c"Temperature & Tint", &TEMPERATURE_PARAMETERS.0, TEMPERATURE_SHADER).at_any_size().halves(),
    grade::<BlackWhite>(c"Black & White", &BLACK_WHITE_PARAMETERS.0, BLACK_WHITE_SHADER).at_any_size(),
    // Per pixel, but no shader: its table lives in the project, not in values.
    lut::effect(),
    // Each pixel by its surroundings: the whole layer, straight colour.
    Effect {
        process: Some(shadows_process),
        inert: Some(shadows_inert),
        reads: Some(shadows_reads),
        reads_beneath: Some(shadows_reads),
        help: SHADOWS_HELP.0.as_ptr(),
        control_state: Some(shadows_controls),
        ..Effect::new(c"Shadows & Lights", c"Shadows & Lights", c"Color Correction", 4, WFX_WHOLE_LAYER, &SHADOWS_PARAMETERS.0).at_any_size()
    },
    // Pixel by pixel, but it can change alpha, which the span chain keeps.
    Effect {
        process: Some(shuffle_process),
        inert: Some(shuffle_inert),
        shader: text(SHUFFLE_SHADER),
        help: SHUFFLE_HELP.0.as_ptr(),
        ..Effect::new(
            c"Channel Shuffle",
            c"Channel Shuffle",
            c"Color Correction",
            4,
            WFX_PER_PIXEL | wavy_sdk::WFX_CARD,
            &SHUFFLE_PARAMETERS.0,
        ).at_any_size_inside()
    },
    // Measured over the whole layer: the whole layer, straight colour.
    Effect {
        process: Some(auto_balance_process),
        inert: Some(auto_balance_inert),
        help: AUTO_BALANCE_HELP.0.as_ptr(),
        ..Effect::new(c"Auto Balance", c"Auto Balance", c"Color Correction", 4, WFX_WHOLE_LAYER, &AUTO_BALANCE_PARAMETERS.0)
    },
    Effect {
        process: Some(equalize_process),
        inert: Some(equalize_inert),
        help: EQUALIZE_HELP.0.as_ptr(),
        ..Effect::new(c"Equalize", c"Equalize", c"Color Correction", 4, WFX_WHOLE_LAYER, &EQUALIZE_PARAMETERS.0)
    },
    // A grade like the rest, with its families' controls explained.
    explained::<Selective>(c"Selective Color", &SELECTIVE_PARAMETERS.0, SELECTIVE_SHADER, SELECTIVE_HELP.0.as_ptr()).at_any_size().halves(),
]));

export_effects!(EFFECTS);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hsl_there_and_back() {
        for &(r, g, b) in &[(0.2f32, 0.5, 0.9), (1.0, 0.0, 0.0), (0.3, 0.3, 0.3), (0.0, 1.0, 0.5)] {
            let back = from_hues(to_hues(&[[r; RUN], [g; RUN], [b; RUN]])).map(|c| c[RUN - 1]);
            assert!((back[0] - r).abs() < 1e-5 && (back[1] - g).abs() < 1e-5 && (back[2] - b).abs() < 1e-5, "{back:?}");
        }
    }

    /// Pixels are worked out a run at a time: each comes out as it does alone,
    /// wherever in a stretch it lies, and one nobody can see is left as it is.
    #[test]
    fn a_stretch_of_pixels_is_what_each_is_by_itself() {
        fn check<G: Grade>(name: &str, values: &[f32]) {
            let grade = G::from_values(values);
            let mut pixels = Vec::new();
            for i in 0..103 {
                // Every kind of colour, some of them grey, dark, brighter than white or
                // below black, and every fifth pixel clear.
                let k = |a: i32| ((i * a) % 31) as f32 / 24.0 - 0.1;
                let c = if i % 7 == 0 { [k(5); 3] } else { [k(5), k(11), k(17)] };
                pixels.extend_from_slice(&[c[0], c[1], c[2], if i % 5 == 0 { 0.0 } else { k(3).abs().min(1.0) }]);
            }
            let state = &grade as *const G as *const c_void;
            let mut together = pixels.clone();
            // SAFETY: as many pixels as it says, and a state of the kind it is made for.
            unsafe { span::<G>(together.as_mut_ptr(), 103, state) };
            for (i, (px, together)) in pixels.chunks_exact(4).zip(together.chunks_exact(4)).enumerate() {
                let mut alone = [px[0], px[1], px[2], px[3]];
                // SAFETY: as above.
                unsafe { span::<G>(alone.as_mut_ptr(), 1, state) };
                assert_eq!(alone.map(f32::to_bits)[..], together.iter().map(|v| v.to_bits()).collect::<Vec<_>>()[..], "{name}, pixel {i}: {px:?}");
                if px[3] <= 0.0 {
                    assert_eq!(alone[..], *px, "{name}, clear pixel {i}");
                }
            }
        }
        check::<Curves>("Curves", &[]);
        check::<HslGrade>("HSL", &[40.0, -30.0, 12.0]);
        check::<HueRanges>("Hue Ranges", &[30.0, 40.0, -20.0, -60.0, 0.0, 10.0, 90.0, 50.0]);
        check::<Levels>("Levels", &[20.0, 220.0, 1.6, 5.0, 250.0]);
        check::<Exposure>("Exposure", &[1.2, -0.05, 1.4]);
        check::<Exposure>("Exposure, no gamma", &[-1.0, 0.1, 1.0]);
        check::<Brightness>("Brightness & Contrast", &[12.0, 30.0]);
        check::<Vibrance>("Vibrance", &[60.0, -20.0]);
        check::<Balance>("Color Balance", &[40.0, -30.0, 70.0, 10.0]);
        check::<ThreeWay>("Three-Way", &[]);
        check::<Temperature>("Temperature & Tint", &[40.0, -30.0]);
        check::<BlackWhite>("Black & White", &[40.0, 160.0, 20.0, 60.0, -20.0, 80.0]);
        check::<Selective>("Selective Color", &[-60.0, 40.0, 30.0, 20.0]);
    }

    #[test]
    fn a_colour_that_is_no_number_is_no_crash() {
        let mut p = [f32::NAN, 0.5, 0.5, 1.0, 0.2, f32::NAN, f32::INFINITY, 1.0];
        Curves::from_values(&[]).apply(&mut p);
        BlackWhite::from_values(&[]).apply(&mut p);
        assert!(p[0].is_nan());
    }

    /// Shadows & Lights reads each pixel's surroundings on a small copy whose
    /// blocks lie on the layer: the same layer in a raster with more room round
    /// it is lifted alike, away from the raster's edges (near them what lies
    /// round the layer counts in, as it should).
    #[test]
    fn shadows_and_lights_reads_its_surroundings_on_the_layer() {
        let (w, h) = (64, 64);
        // The layer's own picture at (x, y) of the layer: dark and light parts.
        let on_layer = |x: i32, y: i32| -> [f32; 4] {
            let (x, y) = (f64::from(x), f64::from(y));
            let k = |a: f64| (0.42 + 0.4 * a.sin()) as f32;
            [k(x * 0.21 + y * 0.13), k(x * 0.17 - y * 0.19 + 0.5), k(x * 0.11 + y * 0.23 + 1.0), 1.0]
        };
        // Shadows 80 %, Lights 30 %, both ranges 50 %, Radius 8 px, Edge Keeping
        // 60 %, Colour 20 %, Midtone Contrast 10 %, Amount 100 %.
        let values = [80.0f32, 30.0, 50.0, 50.0, 8.0, 60.0, 20.0, 10.0, 100.0];
        let lifted = |room: i32| {
            let (rw, rh) = (w + 2 * room, h + 2 * room);
            let mut c: Context = unsafe { std::mem::zeroed() };
            c.struct_size = std::mem::size_of::<Context>() as u32;
            c.depth = 32;
            c.scale = 1.0;
            (c.box_x, c.box_y, c.box_width, c.box_height) = (f64::from(room), f64::from(room), f64::from(w), f64::from(h));
            let mut picture = Vec::with_capacity((rw * rh * 4) as usize);
            for y in 0..rh {
                for x in 0..rw {
                    picture.extend_from_slice(&on_layer(x - room, y - room));
                }
            }
            let said = unsafe { shadows_process(picture.as_mut_ptr().cast(), rw, rh, rw * 16, values.as_ptr(), 9, &c) };
            assert_eq!(said, 0);
            picture
        };
        let (room, more) = (0, 7);
        let (a, b) = (lifted(room), lifted(more));
        assert!(a.chunks_exact(4).enumerate().any(|(i, p)| p[0] != on_layer(i as i32 % w, i as i32 / w)[0]), "nothing was lifted");
        let (wa, wb) = (w + 2 * room, w + 2 * more);
        for y in 18..h - 18 {
            for x in 18..w - 18 {
                let pa = &a[(((y + room) * wa + x + room) * 4) as usize..][..4];
                let pb = &b[(((y + more) * wb + x + more) * 4) as usize..][..4];
                for k in 0..4 {
                    assert_eq!(pa[k].to_bits(), pb[k].to_bits(), "({x}, {y}) channel {k}");
                }
            }
        }
    }

    #[test]
    fn the_pack_lists_its_seventeen() {
        assert_eq!(wfxEffectCount(), 17);
        let balance = unsafe { &*wfxEffectAt(7) };
        assert_eq!(balance.parameter_count, 16);
        let levels = Levels::from_values(&[0.0, 255.0, 2.2, 0.0, 255.0]);
        let mut p = [0.5f32, 0.25, 1.0, 1.0];
        levels.apply(&mut p);
        assert!((p[0] - 0.5f32.powf(1.0 / 2.2)).abs() < 1e-3);
    }
}

#[cfg(test)]
mod msvc {
    use super::*;

    #[test]
    fn a_list_s_highest_as_msvc_finds_it() {
        let n = f32::NAN;
        assert_eq!(max3(n, 0.5, 0.3), 0.5);
        assert_eq!(max3(n, n, 0.3), 0.3);
        assert_eq!(min3(0.5, n, 0.3), 0.3);
        assert_eq!(max3(0.0, -0.0, -0.5).to_bits(), 0);
        assert_eq!(max3(-0.5, -0.0, 0.0).to_bits(), 0x80000000);
        assert_eq!(min3(0.5, 0.0, -0.0).to_bits(), 0);
    }
}
