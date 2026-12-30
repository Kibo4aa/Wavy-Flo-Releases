//! Wavy-Key.wfx: taking a background out, and working on the colour that is
//! left (plugins/pack_key.cpp, moved term for term), all 27 of its effects.
//! Keying: Chroma Key, Screen Key, Luma Key, Background to Alpha, Color Range
//! and Difference Key make a matte; Refine Matte, Matte Choker, Wire Removal,
//! Fill Holes and Remove Color Matting work on one; Spill Remover takes the
//! screen's colour back off the subject. Colour: Tritone, Photo Filter,
//! Channel Mixer, Change Color, Keep One Color. Compositing with another
//! layer's picture (WFX_SEES_LAYERS, `Context::layer_picture`): Light Wrap,
//! Matte from Layer, Blend with Layer, Displace by Layer, Blur by Layer,
//! Gradient Wipe, Texturize, Stereo 3D, Match Colors, Grain from Layer; Fill
//! Holes reads its own layer at other moments (`Context::layer_picture_at`).
//!
//! What is new, on purpose: Change Color turned a colour back from hue and
//! lightness through a table of six, by a place made from the hue, and a
//! colour that was no number made a place far outside it (int(NaN) is the
//! lowest int) -- memory read from anywhere, or the program gone. Here that
//! place is the table's first, and the colour comes out no number. Grain from
//! Layer drew its grain by the raster's pixels, so grain that held still slid
//! over the layer whenever the room round it in the raster changed; here it is
//! drawn by where each pixel lies on the layer, counted from its middle.

use std::ffi::{c_char, c_void};
use std::ptr::null;

use wavy_sdk::each_row;
use wavy_sdk::{
    angle, choice, clamp, color, export_effects, for_rows, group, group_end, layer, lround, lround_f64, max, min, number, point, reads_all, reads_like, text, toggle,
    trunc_f64_i32, trunc_i32, value, values, Context, Effect, Parameter, Pixels, Scratch, Shared, Shared32, Slots, WFX_CONTROL_DIMMED,
    WFX_CONTROL_HIDDEN, WFX_MOVES_ALONE, WFX_PER_PIXEL, WFX_PREMULTIPLIED, WFX_SEES_LAYERS, WFX_SEES_TIMES, WFX_WHOLE_LAYER,
};

/// A choice's value as the entry it stands for, rounded as the shaders round it.
fn whole(v: f32) -> i32 {
    trunc_i32((v + 0.5).floor())
}
/// A percentage slider as a fraction, held to [low, high].
fn percent(v: &[f32], index: usize, fallback: f32, low: f32, high: f32) -> f32 {
    clamp(value(v, index, fallback) / 100.0, low, high)
}

// ---- shared maths ------------------------------------------------------------------
fn luma_of(c: &[f32]) -> f32 {
    c[0] * 0.2126 + c[1] * 0.7152 + c[2] * 0.0722
}
/// 0 up to `low`, 1 from `low + width` on, a smooth S between: the edge of
/// every matte and every colour selection here.
fn ramp(x: f32, low: f32, width: f32) -> f32 {
    let t = clamp((x - low) / width, 0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}
/// The narrowest a soft edge gets, as a part of its whole scale.
const NARROWEST: f32 = 0.001;
/// Where the division of a colour by its brightest channel stops growing.
const DARK: f32 = 0.1;

#[derive(Clone, Copy)]
struct Chroma {
    u: f32,
    v: f32,
}
/// Where a colour lies by hue and saturation alone: its two colour-difference
/// components (Rec. 709 Cb and Cr) divided by its brightest channel.
fn chroma_of(c: &[f32]) -> Chroma {
    let (r, g, b) = (max(c[0], 0.0), max(c[1], 0.0), max(c[2], 0.0));
    let y = r * 0.2126 + g * 0.7152 + b * 0.0722;
    let bright = max(max(r, g), max(b, DARK));
    Chroma { u: (b - y) / 1.8556 / bright, v: (r - y) / 1.5748 / bright }
}
/// A colour to measure others against: where it lies, and how far that is
/// from grey.
#[derive(Clone, Copy)]
struct Target {
    at: Chroma,
    length: f32,
}
fn target_of(colour: &[f32; 3]) -> Target {
    let c = [clamp(colour[0], 0.0, 1.0), clamp(colour[1], 0.0, 1.0), clamp(colour[2], 0.0, 1.0)];
    let at = chroma_of(&c);
    Target { at, length: max((at.u * at.u + at.v * at.v).sqrt(), 0.02) }
}
fn distance_to(target: &Target, c: &[f32]) -> f32 {
    let at = chroma_of(c);
    let (du, dv) = (at.u - target.at.u, at.v - target.at.v);
    (du * du + dv * dv).sqrt() / target.length
}

/// Spill: the screen's colour thrown onto the subject, taken back off.
#[derive(Clone, Copy, Default)]
struct Spill {
    k: [f32; 3],
    lean: [f32; 3],
    own: f32,
}
fn spill_of(colour: &[f32; 3]) -> Spill {
    let mut s = Spill::default();
    for c in 0..3 {
        s.k[c] = clamp(colour[c], 0.0, 1.0);
    }
    let mean = (s.k[0] + s.k[1] + s.k[2]) / 3.0;
    for c in 0..3 {
        s.lean[c] = s.k[c] - mean;
    }
    s.own = s.k[0] * s.lean[0] + s.k[1] * s.lean[1] + s.k[2] * s.lean[2];
    s
}
/// Keep Luminosity puts back, as grey, the brightness taken with the spill.
fn despill(c: &mut [f32], s: &Spill, amount: f32, keep_luminosity: bool) {
    if amount <= 0.0 || s.own <= 1e-5 {
        return;
    }
    let t = (c[0] * s.lean[0] + c[1] * s.lean[1] + c[2] * s.lean[2]) / s.own;
    if t <= 0.0 {
        return;
    }
    let before = luma_of(c);
    let take = t * amount;
    for i in 0..3 {
        c[i] = max(c[i] - s.k[i] * take, 0.0);
    }
    if keep_luminosity {
        let lift = before - luma_of(c);
        for value in c.iter_mut().take(3) {
            *value += lift;
        }
    }
}

#[derive(Clone, Copy)]
struct Hsl {
    h: f32,
    s: f32,
    l: f32,
}
fn to_hsl(colour: &[f32]) -> Hsl {
    let (r, g, b) = (clamp(colour[0], 0.0, 1.0), clamp(colour[1], 0.0, 1.0), clamp(colour[2], 0.0, 1.0));
    let high = max(r, max(g, b));
    let low = min(r, min(g, b));
    let d = high - low;
    let l = (high + low) * 0.5;
    if d < 1e-7 {
        return Hsl { h: 0.0, s: 0.0, l };
    }
    let mut h = if high == r {
        (g - b) / d
    } else if high == g {
        (b - r) / d + 2.0
    } else {
        (r - g) / d + 4.0
    };
    h /= 6.0;
    if h < 0.0 {
        h += 1.0;
    }
    Hsl { h, s: d / max(1e-7f32, 1.0 - (2.0 * l - 1.0).abs()), l }
}
fn from_hsl(mut h: Hsl, out: &mut [f32; 3]) {
    h.h -= h.h.floor();
    h.s = clamp(h.s, 0.0, 1.0);
    h.l = clamp(h.l, 0.0, 1.0);
    if h.s < 1e-7 {
        *out = [h.l; 3];
        return;
    }
    let q = if h.l < 0.5 { h.l * (1.0 + h.s) } else { h.l + h.s - h.l * h.s };
    let p = 2.0 * h.l - q;
    let scaled = h.h * 6.0;
    let sector = min(5, trunc_i32(scaled));
    let f = scaled - sector as f32;
    let rising = p + (q - p) * f;
    let falling = p + (q - p) * (1.0 - f);
    let table = [[q, rising, p], [falling, q, p], [p, q, rising], [p, falling, q], [rising, p, q], [q, p, falling]];
    // On purpose: a hue that is no number is the first sixth's (see the top of the file).
    *out = table[sector.max(0) as usize];
}

macro_rules! key_glsl_base {
    () => {
        concat!(
            "float kyLuma(vec3 c){return c.r*.2126+c.g*.7152+c.b*.0722;}",
            "float kyRamp(float x,float low,float width){float t=clamp((x-low)/width,0.,1.);return t*t*(3.-2.*t);}"
        )
    };
}
macro_rules! key_glsl_distance {
    () => {
        concat!(
            "vec2 kyChroma(vec3 c){c=max(c,vec3(0.));float y=c.r*.2126+c.g*.7152+c.b*.0722;",
            "float bright=max(max(c.r,c.g),max(c.b,.1));return vec2((c.b-y)/1.8556/bright,(c.r-y)/1.5748/bright);}",
            "float kyDistance(vec3 c,vec3 target){vec2 k=kyChroma(target),q=kyChroma(c);float du=q.x-k.x,dv=q.y-k.y;",
            "return sqrt(du*du+dv*dv)/max(sqrt(k.x*k.x+k.y*k.y),.02);}"
        )
    };
}
macro_rules! key_glsl_spill {
    () => {
        concat!(
            "vec3 kyDespill(vec3 c,vec3 k,float amount,bool keep){float mean=(k.r+k.g+k.b)/3.;vec3 lean=k-mean;",
            "float own=k.r*lean.r+k.g*lean.g+k.b*lean.b;if(amount<=0.||own<=1e-5)return c;",
            "float t=(c.r*lean.r+c.g*lean.g+c.b*lean.b)/own;if(t<=0.)return c;float before=kyLuma(c);",
            "vec3 o=max(c-k*(t*amount),vec3(0.));if(keep)o+=before-kyLuma(o);return o;}"
        )
    };
}
macro_rules! key_glsl_hsl {
    () => {
        concat!(
            "vec3 kyHsl(vec3 c){c=clamp(c,0.,1.);float high=max(c.r,max(c.g,c.b)),low=min(c.r,min(c.g,c.b));",
            "float d=high-low,l=(high+low)*.5;if(d<1e-7)return vec3(0.,0.,l);",
            "float h=high==c.r?(c.g-c.b)/d:high==c.g?(c.b-c.r)/d+2.:(c.r-c.g)/d+4.;h/=6.;if(h<0.)h+=1.;",
            "return vec3(h,d/max(1e-7,1.-abs(2.*l-1.)),l);}",
            "vec3 kyRgb(vec3 h){h.x-=floor(h.x);h.yz=clamp(h.yz,0.,1.);if(h.y<1e-7)return vec3(h.z);",
            "float q=h.z<.5?h.z*(1.+h.y):h.z+h.y-h.z*h.y,p=2.*h.z-q,scaled=h.x*6.;int sector=min(5,int(scaled));",
            "float f=scaled-float(sector),rising=p+(q-p)*f,falling=p+(q-p)*(1.-f);",
            "if(sector==0)return vec3(q,rising,p);if(sector==1)return vec3(falling,q,p);",
            "if(sector==2)return vec3(p,q,rising);if(sector==3)return vec3(p,falling,q);",
            "if(sector==4)return vec3(rising,p,q);return vec3(q,p,falling);}"
        )
    };
}

/// What every process() shares: the context read, the depth checked.
unsafe fn begin<'a>(v: *const f32, n: i32, context: *const Context) -> Option<(&'a [f32], Context)> {
    let context = Context::read(context)?;
    if context.depth != 32 {
        return None;
    }
    Some((values(v, n), context))
}

/// A colour effect: read() takes the values once, apply() changes a run of
/// straight float pixels, leaving alpha alone and the clear ones untouched --
/// span(), and process() over rows on the host's workers.
trait Grade: Sized + Sync {
    fn read(v: &[f32]) -> Self;
    fn inert(v: &[f32]) -> bool;
    fn apply(&self, p: &mut [f32]);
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
unsafe extern "C" fn grade_inert<G: Grade>(v: *const f32, n: i32) -> i32 {
    i32::from(G::inert(values(v, n)))
}
unsafe extern "C" fn grade_process<G: Grade>(
    pixels: *mut c_void,
    width: i32,
    height: i32,
    stride: i32,
    v: *const f32,
    n: i32,
    context: *const Context,
) -> i32 {
    let Some((v, context)) = begin(v, n, context) else { return 1 };
    if G::inert(v) {
        return 0;
    }
    let state = G::read(v);
    each_row(Pixels::new(pixels, stride), width, height, &context, #[inline(always)] |_, row| state.apply(row));
    0
}

// ---- Chroma Key ----------------------------------------------------------------------
const CK_KEY: usize = 0;
const CK_TOLERANCE: usize = 4;
const CK_SOFTNESS: usize = 5;
const CK_SPILL: usize = 6;
const CK_VIEW: usize = 7;
struct ChromaKey {
    key: Target,
    spill: Spill,
    tolerance: f32,
    softness: f32,
    amount: f32,
    view: i32,
}
fn chroma_key_from(v: &[f32]) -> ChromaKey {
    let colour = [value(v, CK_KEY, 0.0), value(v, CK_KEY + 1, 1.0), value(v, CK_KEY + 2, 0.0)];
    ChromaKey {
        key: target_of(&colour),
        spill: spill_of(&colour),
        tolerance: percent(v, CK_TOLERANCE, 40.0, 0.0, 1.0),
        softness: max(percent(v, CK_SOFTNESS, 20.0, 0.0, 1.0), NARROWEST),
        amount: percent(v, CK_SPILL, 50.0, 0.0, 1.0),
        view: clamp(whole(value(v, CK_VIEW, 0.0)), 0, 2),
    }
}
unsafe extern "C" fn chroma_key_process(
    pixels: *mut c_void,
    width: i32,
    height: i32,
    stride: i32,
    v: *const f32,
    n: i32,
    context: *const Context,
) -> i32 {
    let Some((v, context)) = begin(v, n, context) else { return 1 };
    let s = chroma_key_from(v);
    each_row(Pixels::new(pixels, stride), width, height, &context, #[inline(always)] |_, row| {
        for p in row.chunks_exact_mut(4) {
            if p[3] <= 0.0 {
                continue;
            }
            let matte = ramp(distance_to(&s.key, p), s.tolerance, s.softness);
            if s.view != 0 {
                // Status leaves a little room at either end, so a matte that is
                // nearly whole -- noise in the subject -- shows up as grey.
                let shown = if s.view == 1 {
                    matte
                } else if matte >= 0.999 {
                    1.0
                } else if matte <= 0.001 {
                    0.0
                } else {
                    0.5
                };
                p[0] = shown;
                p[1] = shown;
                p[2] = shown;
                continue;
            }
            despill(p, &s.spill, s.amount, false);
            p[3] *= matte;
        }
    });
    0
}
/// Spill does nothing to the matte, so it is greyed out while the matte is shown.
unsafe extern "C" fn chroma_key_control_state(v: *const f32, n: i32, parameter: i32) -> u32 {
    const SPILL_LINE: i32 = 3;
    if parameter == SPILL_LINE && whole(value(values(v, n), CK_VIEW, 0.0)) != 0 {
        WFX_CONTROL_DIMMED
    } else {
        0
    }
}
static CHROMA_KEY_PARAMETERS: Shared<[Parameter; 5]> = Shared([
    color(c"keyColor", c"Key Colour", 0.0, 1.0, 0.0, 1.0),
    number(c"tolerance", c"Tolerance", 0.0, 100.0, 40.0, 1.0, Some(c" %"), None),
    number(c"softness", c"Softness", 0.0, 100.0, 20.0, 1.0, Some(c" %"), None),
    number(c"spill", c"Spill", 0.0, 100.0, 50.0, 1.0, Some(c" %"), None),
    choice(c"view", c"View", c"Final\nMatte\nStatus", 3, 0),
]);
static CHROMA_KEY_HELP: Shared<[*const c_char; 5]> = Shared([
    c"The colour to take out: pick the screen where it is evenly lit".as_ptr(),
    c"How close in hue and saturation a colour must be to the key to go wholly clear (100% reaches grey)".as_ptr(),
    c"How far past Tolerance the edge fades from clear back to whole".as_ptr(),
    c"How much of the key colour thrown onto the subject is taken back off it".as_ptr(),
    c"Final: the keyed picture. Matte: kept white, taken out black. Status: white kept, black gone, grey part clear".as_ptr(),
]);
const CHROMA_KEY_SHADER: &str = concat!(
    key_glsl_base!(),
    key_glsl_distance!(),
    key_glsl_spill!(),
    "vec4 wavyEffect(vec4 v,vec2 p,vec2 s){vec3 key=clamp(vec3(values[0],values[1],values[2]),0.,1.);",
    "float tol=clamp(values[4]/100.,0.,1.),soft=max(clamp(values[5]/100.,0.,1.),.001),spill=clamp(values[6]/100.,0.,1.);",
    "int view=clamp(int(floor(values[7]+.5)),0,2);float matte=kyRamp(kyDistance(v.rgb,key),tol,soft);",
    "if(view==1)return vec4(vec3(matte),v.a);",
    "if(view==2)return vec4(vec3(matte>=.999?1.:matte<=.001?0.:.5),v.a);",
    "return vec4(kyDespill(v.rgb,key,spill,false),v.a*matte);}\0"
);

// ---- Luma Key ------------------------------------------------------------------------
unsafe extern "C" fn luma_key_process(
    pixels: *mut c_void,
    width: i32,
    height: i32,
    stride: i32,
    v: *const f32,
    n: i32,
    context: *const Context,
) -> i32 {
    let Some((v, context)) = begin(v, n, context) else { return 1 };
    let mode = clamp(whole(value(v, 0, 0.0)), 0, 1);
    let threshold = percent(v, 1, 25.0, 0.0, 1.0);
    let softness = max(percent(v, 2, 10.0, 0.0, 1.0), NARROWEST);
    let invert = value(v, 3, 0.0) > 0.5;
    let pixels = Pixels::new(pixels, stride);
    match (mode == 0, invert) {
        (true, false) => luma_rows::<true, false>(pixels, width, height, &context, threshold, softness),
        (true, true) => luma_rows::<true, true>(pixels, width, height, &context, threshold, softness),
        (false, false) => luma_rows::<false, false>(pixels, width, height, &context, threshold - softness, softness),
        (false, true) => luma_rows::<false, true>(pixels, width, height, &context, threshold - softness, softness),
    }
    0
}
/// Luma Key's rows, one loop for each way it is set: darker or brighter out
/// (the ramp starting at `low`), and inverted or not.
fn luma_rows<const DARKER: bool, const INVERT: bool>(pixels: Pixels, width: i32, height: i32, context: &Context, low: f32, softness: f32) {
    each_row(pixels, width, height, context, #[inline(always)] |_, row| {
        for p in row.chunks_exact_mut(4) {
            if p[3] <= 0.0 {
                continue;
            }
            let ramped = ramp(luma_of(p), low, softness);
            let mut matte = if DARKER { ramped } else { 1.0 - ramped };
            if INVERT {
                matte = 1.0 - matte;
            }
            p[3] *= matte;
        }
    });
}
static LUMA_KEY_PARAMETERS: Shared<[Parameter; 4]> = Shared([
    choice(c"keyOut", c"Key Out", c"Darker\nBrighter", 2, 0),
    number(c"threshold", c"Threshold", 0.0, 100.0, 25.0, 1.0, Some(c" %"), None),
    number(c"softness", c"Softness", 0.0, 100.0, 10.0, 1.0, Some(c" %"), None),
    toggle(c"invert", c"Invert", false, None),
]);
static LUMA_KEY_HELP: Shared<[*const c_char; 4]> = Shared([
    c"Take out the parts darker than Threshold, or the parts brighter".as_ptr(),
    c"The brightness at which the picture is wholly taken out".as_ptr(),
    c"How far past Threshold the edge fades back in".as_ptr(),
    c"Keep only what would have been taken out".as_ptr(),
]);
const LUMA_KEY_SHADER: &str = concat!(
    key_glsl_base!(),
    "vec4 wavyEffect(vec4 v,vec2 p,vec2 s){int which=clamp(int(floor(values[0]+.5)),0,1);",
    "float level=clamp(values[1]/100.,0.,1.),soft=max(clamp(values[2]/100.,0.,1.),.001),l=kyLuma(v.rgb);",
    "float matte=which==0?kyRamp(l,level,soft):1.-kyRamp(l,level-soft,soft);if(values[3]>.5)matte=1.-matte;",
    "return vec4(v.rgb,v.a*matte);}\0"
);

// ---- Spill Remover -------------------------------------------------------------------
struct SpillRemover {
    spill: Spill,
    amount: f32,
    keep: bool,
}
impl Grade for SpillRemover {
    fn read(v: &[f32]) -> Self {
        let colour = [value(v, 0, 0.0), value(v, 1, 1.0), value(v, 2, 0.0)];
        SpillRemover { spill: spill_of(&colour), amount: percent(v, 4, 100.0, 0.0, 1.0), keep: value(v, 5, 0.0) > 0.5 }
    }
    // Nothing taken, or a grey spill colour, which nothing leans toward.
    fn inert(v: &[f32]) -> bool {
        let s = Self::read(v);
        s.amount <= 0.0 || s.spill.own <= 1e-5
    }
    #[inline(always)]
    fn apply(&self, p: &mut [f32]) {
        for px in p.chunks_exact_mut(4) {
            if px[3] > 0.0 {
                despill(px, &self.spill, self.amount, self.keep);
            }
        }
    }
}
static SPILL_PARAMETERS: Shared<[Parameter; 3]> = Shared([
    color(c"spillColor", c"Spill Colour", 0.0, 1.0, 0.0, 1.0),
    number(c"amount", c"Amount", 0.0, 100.0, 100.0, 1.0, Some(c" %"), None),
    toggle(c"keepLuminosity", c"Keep Luminosity", false, None),
]);
static SPILL_HELP: Shared<[*const c_char; 3]> = Shared([
    c"The colour thrown onto the subject: the screen's".as_ptr(),
    c"How much of the lean toward it is taken away (at 100% pure green is held down to the average of red and blue)".as_ptr(),
    c"Put back as grey the brightness taken with the spill, so despilled parts are not left darker".as_ptr(),
]);
const SPILL_SHADER: &str = concat!(
    key_glsl_base!(),
    key_glsl_spill!(),
    "vec4 wavyEffect(vec4 v,vec2 p,vec2 s){return vec4(kyDespill(v.rgb,clamp(vec3(values[0],values[1],values[2]),0.,1.),",
    "clamp(values[4]/100.,0.,1.),values[5]>.5),v.a);}\0"
);

// ---- Matte Choker --------------------------------------------------------------------
struct ChokePlan {
    radius: i32,
    taps: i32,
    sigma: f32,
    grow: bool,
}
/// Worked out in single precision, as the shader works it out from wavyScale.
fn choke_plan(v: &[f32], scale: f64) -> ChokePlan {
    let s = if scale > 0.0 { scale as f32 } else { 1.0 };
    let choke = clamp(value(v, 0, 2.0), -50.0, 50.0);
    let soft = clamp(value(v, 1, 1.0), 0.0, 50.0);
    let radius = trunc_i32((choke.abs() * s + 0.5).floor());
    let sigma = soft * s * 0.5;
    let taps = if sigma > 0.0 { trunc_i32((sigma * 3.0).ceil()) } else { 0 };
    ChokePlan { radius, taps, sigma, grow: choke < 0.0 }
}
unsafe extern "C" fn choke_inert(v: *const f32, n: i32) -> i32 {
    let v = values(v, n);
    i32::from(value(v, 0, 2.0) == 0.0 && value(v, 1, 1.0) == 0.0)
}
unsafe extern "C" fn choke_reach(v: *const f32, n: i32, _scale: f64) -> f64 {
    let v = values(v, n);
    let choke = clamp(f64::from(value(v, 0, 2.0)), -50.0, 50.0);
    let soft = clamp(f64::from(value(v, 1, 1.0)), 0.0, 50.0);
    let reach = soft * 1.5 - choke;
    if reach > 0.0 {
        ((reach + 2.0) / 8.0).ceil() * 8.0
    } else {
        0.0
    }
}
/// How far from a pixel its new coverage is read: the choke's way -- in or out,
/// though only out draws past the layer -- and the blur's after it.
unsafe extern "C" fn choke_reads(v: *const f32, n: i32, _scale: f64, _: *const Context) -> f64 {
    let v = values(v, n);
    clamp(f64::from(value(v, 0, 2.0)), -50.0, 50.0).abs() + clamp(f64::from(value(v, 1, 1.0)), 0.0, 50.0) * 1.5
}
/// The pixel with its new coverage: its own colour as far as it covered
/// before, `fill` for whatever it covers beyond that.
fn put(own: &[f32], fill: &[f32], alpha: f32, out: &mut [f32]) {
    let mut colour = [own[0], own[1], own[2]];
    if alpha > own[3] {
        for c in 0..3 {
            colour[c] = (own[c] * own[3] + fill[c] * (alpha - own[3])) / alpha;
        }
    }
    out[0] = colour[0];
    out[1] = colour[1];
    out[2] = colour[2];
    out[3] = alpha;
}
unsafe extern "C" fn choke_process(
    pixels: *mut c_void,
    width: i32,
    height: i32,
    stride: i32,
    v: *const f32,
    n: i32,
    context: *const Context,
) -> i32 {
    let Some((v, context)) = begin(v, n, context) else { return 1 };
    let plan = choke_plan(v, context.scale);
    if (plan.radius <= 0 && plan.taps <= 0) || width <= 0 || height <= 0 {
        return 0;
    }
    let (w, h) = (width as usize, height as usize);
    let line = w * 4;
    // The picture as it came, which every round reads and whose colour is
    // put back at the end, and one picture between rounds; the layer's own
    // pixels hold the other.
    let mut kept_original = Scratch::new(line * h);
    let mut kept_between = Scratch::new(line * h);
    let (original, between) = (Shared32(kept_original.as_mut_ptr()), Shared32(kept_between.as_mut_ptr()));
    let rows = Pixels::new(pixels, stride);
    // SAFETY (each pass): a worker writes only its own rows of a buffer, and a
    // buffer another worker's rows are read from is not written in that pass.
    let whole_of = |buffer: Shared32| unsafe { std::slice::from_raw_parts(buffer.at(0) as *const f32, line * h) };
    let row_of = |buffer: Shared32, y: usize| unsafe { std::slice::from_raw_parts_mut(buffer.at(y * line), line) };
    for_rows(&context, height, #[inline(always)] |begin, end| {
        for y in begin..end {
            row_of(original, y as usize).copy_from_slice(unsafe { rows.floats(y, line) });
        }
    });
    let soft = plan.taps > 0;
    if plan.radius > 0 {
        let radius = plan.radius;
        let grow = plan.grow;
        // Along the rows: the lowest alpha within reach, or the highest with
        // the colour of the pixel that has it. Nearer pixels are asked first
        // and a later one wins only by being higher.
        for_rows(&context, height, #[inline(always)] |begin, end| {
            let source = whole_of(original);
            for y in begin..end {
                let input = &source[y as usize * line..][..line];
                let out = row_of(between, y as usize);
                for x in 0..width {
                    let mut best = x as usize * 4;
                    let mut low = input[best + 3];
                    for d in 1..=radius {
                        let a = max(x - d, 0) as usize * 4;
                        let b = min(x.saturating_add(d), width - 1) as usize * 4;
                        if grow {
                            if input[a + 3] > input[best + 3] {
                                best = a;
                            }
                            if input[b + 3] > input[best + 3] {
                                best = b;
                            }
                        } else {
                            low = min(low, min(input[a + 3], input[b + 3]));
                        }
                    }
                    let o = &mut out[x as usize * 4..][..4];
                    o.copy_from_slice(&input[best..best + 4]);
                    if !grow {
                        o[3] = low;
                    }
                }
            }
        });
        // Down the columns, a row of pixels at a time so the reads run along
        // memory; then the colour put back. Premultiplied when a blur follows.
        for_rows(&context, height, #[inline(always)] |begin, end| {
            let middle = whole_of(between);
            let first_all = whole_of(original);
            let mut best = vec![0usize; w];
            let mut low = vec![0.0f32; w];
            for y in begin..end {
                let own_row = y as usize * line;
                for x in 0..w {
                    best[x] = own_row + x * 4;
                    low[x] = middle[own_row + x * 4 + 3];
                }
                for d in 1..=radius {
                    let above = max(y - d, 0) as usize * line;
                    let below = min(y.saturating_add(d), height - 1) as usize * line;
                    for x in 0..w {
                        let (a, b) = (above + x * 4, below + x * 4);
                        if grow {
                            if middle[a + 3] > middle[best[x] + 3] {
                                best[x] = a;
                            }
                            if middle[b + 3] > middle[best[x] + 3] {
                                best[x] = b;
                            }
                        } else {
                            low[x] = min(low[x], min(middle[a + 3], middle[b + 3]));
                        }
                    }
                }
                // SAFETY: row y of the host's picture, this worker's alone.
                let out = unsafe { rows.floats(y, line) };
                let first = &first_all[own_row..own_row + line];
                for x in 0..w {
                    let alpha = if grow { middle[best[x] + 3] } else { low[x] };
                    let o = &mut out[x * 4..x * 4 + 4];
                    put(&first[x * 4..x * 4 + 4], &middle[best[x]..best[x] + 4], alpha, o);
                    if soft {
                        for value in o.iter_mut().take(3) {
                            *value *= alpha;
                        }
                    }
                }
            }
        });
    }
    if !soft {
        return 0;
    }
    // The blur, along the rows and then down, on premultiplied colour so a
    // clear pixel lends no colour of its own; the edge pixel repeats beyond
    // the picture.
    let taps = plan.taps;
    let spread = 2.0 * plan.sigma * plan.sigma;
    let mut total = 0.0f32;
    for i in -taps..=taps {
        total += (-((i * i) as f32) / spread).exp();
    }
    let weights: Vec<f32> = (-taps..=taps).map(|i| (-((i * i) as f32) / spread).exp() / total).collect();
    let weights = &weights;
    let straight = plan.radius <= 0; // no choke: the picture as it came, premultiplied as it is read
    for_rows(&context, height, #[inline(always)] |begin, end| {
        let source = whole_of(original);
        for y in begin..end {
            // SAFETY: row y of the host's picture, this worker's alone.
            let picture_row = unsafe { rows.floats(y, line) };
            let input: &[f32] = if straight { &source[y as usize * line..][..line] } else { picture_row };
            let out = row_of(between, y as usize);
            for x in 0..width {
                let mut acc = [0.0f32; 4];
                for (i, &weight) in (-taps..=taps).zip(weights.iter()) {
                    let at = clamp(x.saturating_add(i), 0, width - 1) as usize * 4;
                    let t = &input[at..at + 4];
                    if straight {
                        let premultiplied = [t[0] * t[3], t[1] * t[3], t[2] * t[3], t[3]];
                        for k in 0..4 {
                            acc[k] += premultiplied[k] * weight;
                        }
                    } else {
                        for k in 0..4 {
                            acc[k] += t[k] * weight;
                        }
                    }
                }
                out[x as usize * 4..x as usize * 4 + 4].copy_from_slice(&acc);
            }
        }
    });
    for_rows(&context, height, #[inline(always)] |begin, end| {
        let middle = whole_of(between);
        let first_all = whole_of(original);
        let mut acc = vec![0.0f32; line];
        for y in begin..end {
            acc.fill(0.0);
            for (i, &weight) in (-taps..=taps).zip(weights.iter()) {
                let from = clamp(y.saturating_add(i), 0, height - 1) as usize * line;
                for (a, &t) in acc.iter_mut().zip(&middle[from..from + line]) {
                    *a += t * weight;
                }
            }
            // SAFETY: row y of the host's picture, this worker's alone.
            let out = unsafe { rows.floats(y, line) };
            let first = &first_all[y as usize * line..][..line];
            for x in 0..w {
                let a = &acc[x * 4..x * 4 + 4];
                let alpha = a[3];
                let d = max(alpha, 1e-30);
                let fill = [a[0] / d, a[1] / d, a[2] / d];
                put(&first[x * 4..x * 4 + 4], &fill, alpha, &mut out[x * 4..x * 4 + 4]);
            }
        }
    });
    drop(kept_between);
    drop(kept_original);
    0
}
unsafe extern "C" fn choke_shader_passes(v: *const f32, n: i32, context: *const Context) -> i32 {
    let scale = Context::read(context).map_or(1.0, |c| c.scale);
    let plan = choke_plan(values(v, n), scale);
    let passes = (if plan.radius > 0 { 2 } else { 0 }) + (if plan.taps > 0 { 2 } else { 0 });
    if passes > 0 {
        passes
    } else {
        1
    }
}
static CHOKE_PARAMETERS: Shared<[Parameter; 2]> = Shared([
    number(c"choke", c"Choke", -50.0, 50.0, 2.0, 1.0, Some(c" px"), None),
    number(c"softness", c"Softness", 0.0, 50.0, 1.0, 0.5, Some(c" px"), None),
]);
static CHOKE_HELP: Shared<[*const c_char; 2]> = Shared([
    c"Pixels to pull the matte in by (above 0), or to push it out by (below 0)".as_ptr(),
    c"How soft the matte's edge is made, in pixels".as_ptr(),
]);
const CHOKE_SHADER: &str = concat!(
    "vec4 mcAt(ivec2 q){return wavyPixel(clamp(q,ivec2(0),ivec2(sourceSize)-1));}",
    "vec4 mcPut(vec4 own,vec3 fill,float alpha){vec3 col=own.rgb;",
    "if(alpha>own.a)col=(own.rgb*own.a+fill*(alpha-own.a))/alpha;return vec4(col,alpha);}",
    "vec4 mcChoke(ivec2 at,ivec2 dir,int radius,bool grow){vec4 best=mcAt(at);",
    "for(int d=1;d<=radius;++d){vec4 a=mcAt(at-dir*d),b=mcAt(at+dir*d);",
    "if(grow){if(a.a>best.a)best=a;if(b.a>best.a)best=b;}else best.a=min(best.a,min(a.a,b.a));}return best;}",
    "vec4 mcBlur(ivec2 at,ivec2 dir,int taps,float sigma,bool straight){float spread=2.*sigma*sigma,total=0.;",
    "for(int i=-taps;i<=taps;++i)total+=exp(-float(i*i)/spread);vec4 acc=vec4(0.);",
    "for(int i=-taps;i<=taps;++i){vec4 t=mcAt(at+dir*i);if(straight)t=vec4(t.rgb*t.a,t.a);",
    "acc+=t*(exp(-float(i*i)/spread)/total);}return acc;}",
    "vec4 wavyEffect(vec4 v,vec2 p,vec2 s){float scale=wavyScale>0.?wavyScale:1.;",
    "float choke=clamp(values[0],-50.,50.),soft=clamp(values[1],0.,50.);",
    "int radius=int(floor(abs(choke)*scale+.5));float sigma=soft*scale*.5;int taps=sigma>0.?int(ceil(sigma*3.)):0;",
    "bool choked=radius>0;if(!choked&&taps<=0)return v;int role=wavyPass+(choked?0:2);ivec2 at=ivec2(p);",
    "if(role==0)return mcChoke(at,ivec2(1,0),radius,choke<0.);",
    "if(role==1){vec4 best=mcChoke(at,ivec2(0,1),radius,choke<0.);vec4 c=mcPut(wavyOriginal(at),best.rgb,best.a);",
    "return taps>0?vec4(c.rgb*c.a,c.a):c;}",
    "vec4 acc=mcBlur(at,role==2?ivec2(1,0):ivec2(0,1),taps,sigma,role==2&&!choked);",
    "if(role==2)return acc;return mcPut(wavyOriginal(at),acc.rgb/max(acc.a,1e-30),acc.a);}\0"
);

// ---- Tritone -------------------------------------------------------------------------
struct Tritone {
    shadows: [f32; 3],
    midtones: [f32; 3],
    highlights: [f32; 3],
    blend: f32,
}
impl Grade for Tritone {
    fn read(v: &[f32]) -> Self {
        let middle = [0.6f32, 0.45, 0.3];
        let mut s = Tritone { shadows: [0.0; 3], midtones: [0.0; 3], highlights: [0.0; 3], blend: 0.0 };
        for c in 0..3 {
            s.shadows[c] = clamp(value(v, c, 0.0), 0.0, 1.0);
            s.midtones[c] = clamp(value(v, 4 + c, middle[c]), 0.0, 1.0);
            s.highlights[c] = clamp(value(v, 8 + c, 1.0), 0.0, 1.0);
        }
        s.blend = percent(v, 12, 0.0, 0.0, 1.0);
        s
    }
    fn inert(v: &[f32]) -> bool {
        percent(v, 12, 0.0, 0.0, 1.0) >= 1.0
    }
    #[inline(always)]
    fn apply(&self, p: &mut [f32]) {
        for px in p.chunks_exact_mut(4) {
            if px[3] <= 0.0 {
                continue;
            }
            let l = clamp(luma_of(px), 0.0, 1.0);
            for c in 0..3 {
                let mapped = if l < 0.5 {
                    self.shadows[c] + (self.midtones[c] - self.shadows[c]) * (l * 2.0)
                } else {
                    self.midtones[c] + (self.highlights[c] - self.midtones[c]) * ((l - 0.5) * 2.0)
                };
                px[c] = mapped + (px[c] - mapped) * self.blend;
            }
        }
    }
}
static TRITONE_PARAMETERS: Shared<[Parameter; 4]> = Shared([
    color(c"shadows", c"Shadows", 0.0, 0.0, 0.0, 1.0),
    color(c"midtones", c"Midtones", 0.6, 0.45, 0.3, 1.0),
    color(c"highlights", c"Highlights", 1.0, 1.0, 1.0, 1.0),
    number(c"blend", c"Blend with Original", 0.0, 100.0, 0.0, 1.0, Some(c" %"), None),
]);
static TRITONE_HELP: Shared<[*const c_char; 4]> = Shared([
    c"The colour black becomes".as_ptr(),
    c"The colour middle grey becomes".as_ptr(),
    c"The colour white becomes".as_ptr(),
    c"How much of the picture as it was shows through".as_ptr(),
]);
const TRITONE_SHADER: &str = concat!(
    key_glsl_base!(),
    "vec4 wavyEffect(vec4 v,vec2 p,vec2 s){vec3 sh=clamp(vec3(values[0],values[1],values[2]),0.,1.),",
    "mi=clamp(vec3(values[4],values[5],values[6]),0.,1.),hi=clamp(vec3(values[8],values[9],values[10]),0.,1.);",
    "float b=clamp(values[12]/100.,0.,1.),l=clamp(kyLuma(v.rgb),0.,1.);",
    "vec3 m=l<.5?sh+(mi-sh)*(l*2.):mi+(hi-mi)*((l-.5)*2.);return vec4(m+(v.rgb-m)*b,v.a);}\0"
);

// ---- Photo Filter --------------------------------------------------------------------
const GLASS: [[f32; 3]; 3] = [[0.93, 0.54, 0.0], [0.0, 0.43, 1.0], [0.67, 0.48, 0.2]];
struct PhotoFilter {
    pass: [f32; 3],
    keep: bool,
}
impl Grade for PhotoFilter {
    fn read(v: &[f32]) -> Self {
        let which = clamp(whole(value(v, 0, 0.0)), 0, 3) as usize;
        let density = percent(v, 5, 25.0, 0.0, 1.0);
        let custom = [0.2f32, 0.7, 0.6];
        let mut pass = [0.0f32; 3];
        for c in 0..3 {
            let glass = if which < 3 { GLASS[which][c] } else { clamp(value(v, 1 + c, custom[c]), 0.0, 1.0) };
            pass[c] = 1.0 - density * (1.0 - glass);
        }
        PhotoFilter { pass, keep: value(v, 6, 1.0) > 0.5 }
    }
    fn inert(v: &[f32]) -> bool {
        percent(v, 5, 25.0, 0.0, 1.0) <= 0.0
    }
    #[inline(always)]
    fn apply(&self, p: &mut [f32]) {
        if self.keep {
            self.filter::<true>(p);
        } else {
            self.filter::<false>(p);
        }
    }
}
impl PhotoFilter {
    /// The glass over a run of pixels, one loop for Keep Luminosity on and one for off.
    fn filter<const KEEP: bool>(&self, p: &mut [f32]) {
        let pass = self.pass;
        for px in p.chunks_exact_mut(4) {
            if px[3] <= 0.0 {
                continue;
            }
            let before = luma_of(px);
            px[0] *= pass[0];
            px[1] *= pass[1];
            px[2] *= pass[2];
            if KEEP {
                let lift = before - luma_of(px);
                px[0] += lift;
                px[1] += lift;
                px[2] += lift;
            }
        }
    }
}
/// The custom colour is only used when Custom is chosen.
unsafe extern "C" fn photo_filter_control_state(v: *const f32, n: i32, parameter: i32) -> u32 {
    const CUSTOM_LINE: i32 = 1;
    if parameter == CUSTOM_LINE && whole(value(values(v, n), 0, 0.0)) != 3 {
        WFX_CONTROL_DIMMED
    } else {
        0
    }
}
static PHOTO_FILTER_PARAMETERS: Shared<[Parameter; 4]> = Shared([
    choice(c"filter", c"Filter", c"Warm\nCool\nSepia\nCustom", 4, 0),
    color(c"customColor", c"Custom Colour", 0.2, 0.7, 0.6, 1.0),
    number(c"density", c"Density", 0.0, 100.0, 25.0, 1.0, Some(c" %"), None),
    toggle(c"keepLuminosity", c"Keep Luminosity", true, None),
]);
static PHOTO_FILTER_HELP: Shared<[*const c_char; 4]> = Shared([
    c"Warm (amber), Cool (blue), Sepia, or a colour of your own".as_ptr(),
    c"The glass's colour when Filter is Custom".as_ptr(),
    c"How deep the glass's colour is".as_ptr(),
    c"Keep the picture's brightness, changing only its colour".as_ptr(),
]);
const PHOTO_FILTER_SHADER: &str = concat!(
    key_glsl_base!(),
    "vec4 wavyEffect(vec4 v,vec2 p,vec2 s){int which=clamp(int(floor(values[0]+.5)),0,3);",
    "vec3 glass=which==0?vec3(.93,.54,0.):which==1?vec3(0.,.43,1.):which==2?vec3(.67,.48,.2):",
    "clamp(vec3(values[1],values[2],values[3]),0.,1.);float density=clamp(values[5]/100.,0.,1.);",
    "vec3 o=v.rgb*(1.-density*(1.-glass));if(values[6]>.5)o+=kyLuma(v.rgb)-kyLuma(o);return vec4(o,v.a);}\0"
);

// ---- Channel Mixer -------------------------------------------------------------------
struct ChannelMixer {
    mix: [[f32; 4]; 3],
}
fn diagonal(index: usize) -> bool {
    index == 0 || index == 5 || index == 10
}
fn mixer_weight(v: &[f32], index: usize) -> f32 {
    clamp(value(v, index, if diagonal(index) { 100.0 } else { 0.0 }) / 100.0, -2.0, 2.0)
}
fn monochrome(v: &[f32]) -> bool {
    value(v, 12, 0.0) > 0.5
}
impl Grade for ChannelMixer {
    fn read(v: &[f32]) -> Self {
        let mono = monochrome(v);
        let mut mix = [[0.0f32; 4]; 3];
        for (o, out) in mix.iter_mut().enumerate() {
            for (k, weight) in out.iter_mut().enumerate() {
                *weight = mixer_weight(v, (if mono { 0 } else { o }) * 4 + k);
            }
        }
        ChannelMixer { mix }
    }
    fn inert(v: &[f32]) -> bool {
        if monochrome(v) {
            return false;
        }
        (0..12).all(|i| mixer_weight(v, i) == if diagonal(i) { 1.0 } else { 0.0 })
    }
    #[inline(always)]
    fn apply(&self, p: &mut [f32]) {
        let m = &self.mix;
        for px in p.chunks_exact_mut(4) {
            if px[3] <= 0.0 {
                continue;
            }
            let (r, g, b) = (px[0], px[1], px[2]);
            for o in 0..3 {
                px[o] = max(r * m[o][0] + g * m[o][1] + b * m[o][2] + m[o][3], 0.0);
            }
        }
    }
}
/// With Monochrome on, the Green and Blue Outputs are not used.
unsafe extern "C" fn mixer_control_state(v: *const f32, n: i32, parameter: i32) -> u32 {
    const GREEN_GROUP: i32 = 6;
    const BLUE_GROUP: i32 = 12;
    if (parameter == GREEN_GROUP || parameter == BLUE_GROUP) && monochrome(values(v, n)) {
        WFX_CONTROL_DIMMED
    } else {
        0
    }
}
static MIXER_PARAMETERS: Shared<[Parameter; 19]> = Shared([
    group(c"Red Output", false),
    number(c"redRed", c"Red", -200.0, 200.0, 100.0, 1.0, Some(c" %"), None),
    number(c"redGreen", c"Green", -200.0, 200.0, 0.0, 1.0, Some(c" %"), None),
    number(c"redBlue", c"Blue", -200.0, 200.0, 0.0, 1.0, Some(c" %"), None),
    number(c"redConstant", c"Constant", -200.0, 200.0, 0.0, 1.0, Some(c" %"), None),
    group_end(),
    group(c"Green Output", false),
    number(c"greenRed", c"Red", -200.0, 200.0, 0.0, 1.0, Some(c" %"), None),
    number(c"greenGreen", c"Green", -200.0, 200.0, 100.0, 1.0, Some(c" %"), None),
    number(c"greenBlue", c"Blue", -200.0, 200.0, 0.0, 1.0, Some(c" %"), None),
    number(c"greenConstant", c"Constant", -200.0, 200.0, 0.0, 1.0, Some(c" %"), None),
    group_end(),
    group(c"Blue Output", false),
    number(c"blueRed", c"Red", -200.0, 200.0, 0.0, 1.0, Some(c" %"), None),
    number(c"blueGreen", c"Green", -200.0, 200.0, 0.0, 1.0, Some(c" %"), None),
    number(c"blueBlue", c"Blue", -200.0, 200.0, 100.0, 1.0, Some(c" %"), None),
    number(c"blueConstant", c"Constant", -200.0, 200.0, 0.0, 1.0, Some(c" %"), None),
    group_end(),
    toggle(c"monochrome", c"Monochrome", false, None),
]);
static MIXER_HELP: Shared<[*const c_char; 19]> = Shared([
    c"What the red channel is made of".as_ptr(),
    c"How much of the red that came in".as_ptr(),
    c"How much of the green that came in".as_ptr(),
    c"How much of the blue that came in".as_ptr(),
    c"Added to all of it: 100% is white".as_ptr(),
    null(),
    c"What the green channel is made of".as_ptr(),
    c"How much of the red that came in".as_ptr(),
    c"How much of the green that came in".as_ptr(),
    c"How much of the blue that came in".as_ptr(),
    c"Added to all of it: 100% is white".as_ptr(),
    null(),
    c"What the blue channel is made of".as_ptr(),
    c"How much of the red that came in".as_ptr(),
    c"How much of the green that came in".as_ptr(),
    c"How much of the blue that came in".as_ptr(),
    c"Added to all of it: 100% is white".as_ptr(),
    null(),
    c"All three channels take the Red Output's mix: a black and white to your own recipe".as_ptr(),
]);
const MIXER_SHADER: &str = concat!(
    "float cmAt(int i){return clamp(values[i]/100.,-2.,2.);}",
    "vec4 wavyEffect(vec4 v,vec2 p,vec2 s){bool mono=values[12]>.5;vec3 o;",
    "for(int c=0;c<3;++c){int r=(mono?0:c)*4;o[c]=max(v.r*cmAt(r)+v.g*cmAt(r+1)+v.b*cmAt(r+2)+cmAt(r+3),0.);}",
    "return vec4(o,v.a);}\0"
);

// ---- Change Color --------------------------------------------------------------------
struct ChangeColor {
    target: Target,
    hue: f32,
    lightness: f32,
    saturation: f32,
    tolerance: f32,
    softness: f32,
}
impl Grade for ChangeColor {
    fn read(v: &[f32]) -> Self {
        let colour = [value(v, 0, 1.0), value(v, 1, 0.0), value(v, 2, 0.0)];
        ChangeColor {
            target: target_of(&colour),
            hue: clamp(value(v, 4, 120.0), -180.0, 180.0) / 360.0,
            lightness: percent(v, 5, 0.0, -1.0, 1.0),
            saturation: percent(v, 6, 0.0, -1.0, 1.0),
            tolerance: percent(v, 7, 25.0, 0.0, 1.0),
            softness: max(percent(v, 8, 20.0, 0.0, 1.0), NARROWEST),
        }
    }
    fn inert(v: &[f32]) -> bool {
        let s = Self::read(v);
        s.hue == 0.0 && s.lightness == 0.0 && s.saturation == 0.0
    }
    #[inline(always)]
    fn apply(&self, p: &mut [f32]) {
        for px in p.chunks_exact_mut(4) {
            if px[3] <= 0.0 {
                continue;
            }
            let weight = 1.0 - ramp(distance_to(&self.target, px), self.tolerance, self.softness);
            if weight <= 0.0 {
                continue;
            }
            let mut h = to_hsl(px);
            h.h += self.hue;
            h.s = if self.saturation < 0.0 { h.s * (1.0 + self.saturation) } else { h.s + (1.0 - h.s) * self.saturation };
            h.l = if self.lightness < 0.0 { h.l * (1.0 + self.lightness) } else { h.l + (1.0 - h.l) * self.lightness };
            let mut changed = [0.0f32; 3];
            from_hsl(h, &mut changed);
            for c in 0..3 {
                px[c] = px[c] + (changed[c] - px[c]) * weight;
            }
        }
    }
}
static CHANGE_PARAMETERS: Shared<[Parameter; 6]> = Shared([
    color(c"fromColor", c"From Colour", 1.0, 0.0, 0.0, 1.0),
    number(c"hueShift", c"Hue Shift", -180.0, 180.0, 120.0, 1.0, Some(c"\u{b0}"), None),
    number(c"lightness", c"Lightness", -100.0, 100.0, 0.0, 1.0, Some(c" %"), None),
    number(c"saturation", c"Saturation", -100.0, 100.0, 0.0, 1.0, Some(c" %"), None),
    number(c"tolerance", c"Tolerance", 0.0, 100.0, 25.0, 1.0, Some(c" %"), None),
    number(c"softness", c"Softness", 0.0, 100.0, 20.0, 1.0, Some(c" %"), None),
]);
static CHANGE_HELP: Shared<[*const c_char; 6]> = Shared([
    c"The colour to change".as_ptr(),
    c"How far round the colour wheel it is turned".as_ptr(),
    c"Lighter (above 0) or darker (below 0)".as_ptr(),
    c"More colourful (above 0) or greyer (below 0)".as_ptr(),
    c"How close in hue and saturation a colour must be to change fully (100% reaches grey)".as_ptr(),
    c"How far past Tolerance the change fades out".as_ptr(),
]);
const CHANGE_SHADER: &str = concat!(
    key_glsl_base!(),
    key_glsl_distance!(),
    key_glsl_hsl!(),
    "vec4 wavyEffect(vec4 v,vec2 p,vec2 s){vec3 pick=clamp(vec3(values[0],values[1],values[2]),0.,1.);",
    "float tol=clamp(values[7]/100.,0.,1.),soft=max(clamp(values[8]/100.,0.,1.),.001);",
    "float weight=1.-kyRamp(kyDistance(v.rgb,pick),tol,soft);if(weight<=0.)return v;",
    "float hue=clamp(values[4],-180.,180.)/360.,light=clamp(values[5]/100.,-1.,1.),sat=clamp(values[6]/100.,-1.,1.);",
    "vec3 h=kyHsl(v.rgb);h.x+=hue;h.y=sat<0.?h.y*(1.+sat):h.y+(1.-h.y)*sat;",
    "h.z=light<0.?h.z*(1.+light):h.z+(1.-h.z)*light;return vec4(v.rgb+(kyRgb(h)-v.rgb)*weight,v.a);}\0"
);

// ---- Keep One Color ------------------------------------------------------------------
struct KeepOneColor {
    target: Target,
    amount: f32,
    tolerance: f32,
    softness: f32,
}
impl Grade for KeepOneColor {
    fn read(v: &[f32]) -> Self {
        let colour = [value(v, 0, 1.0), value(v, 1, 0.0), value(v, 2, 0.0)];
        KeepOneColor {
            target: target_of(&colour),
            amount: percent(v, 4, 100.0, 0.0, 1.0),
            tolerance: percent(v, 5, 25.0, 0.0, 1.0),
            softness: max(percent(v, 6, 20.0, 0.0, 1.0), NARROWEST),
        }
    }
    fn inert(v: &[f32]) -> bool {
        percent(v, 4, 100.0, 0.0, 1.0) <= 0.0
    }
    #[inline(always)]
    fn apply(&self, p: &mut [f32]) {
        for px in p.chunks_exact_mut(4) {
            if px[3] <= 0.0 {
                continue;
            }
            let grey = luma_of(px);
            let desaturate = self.amount * ramp(distance_to(&self.target, px), self.tolerance, self.softness);
            for c in 0..3 {
                px[c] = px[c] + (grey - px[c]) * desaturate;
            }
        }
    }
}
static KEEP_PARAMETERS: Shared<[Parameter; 4]> = Shared([
    color(c"keepColor", c"Colour To Keep", 1.0, 0.0, 0.0, 1.0),
    number(c"amount", c"Amount To Desaturate", 0.0, 100.0, 100.0, 1.0, Some(c" %"), None),
    number(c"tolerance", c"Tolerance", 0.0, 100.0, 25.0, 1.0, Some(c" %"), None),
    number(c"softness", c"Softness", 0.0, 100.0, 20.0, 1.0, Some(c" %"), None),
]);
static KEEP_HELP: Shared<[*const c_char; 4]> = Shared([
    c"The colour that stays".as_ptr(),
    c"How grey everything else becomes".as_ptr(),
    c"How close in hue and saturation a colour must be to stay fully (100% reaches grey)".as_ptr(),
    c"How far past Tolerance a colour fades to grey".as_ptr(),
]);
const KEEP_SHADER: &str = concat!(
    key_glsl_base!(),
    key_glsl_distance!(),
    "vec4 wavyEffect(vec4 v,vec2 p,vec2 s){float amount=clamp(values[4]/100.,0.,1.);",
    "float tol=clamp(values[5]/100.,0.,1.),soft=max(clamp(values[6]/100.,0.,1.),.001);",
    "float desaturate=amount*kyRamp(kyDistance(v.rgb,clamp(vec3(values[0],values[1],values[2]),0.,1.)),tol,soft);",
    "float grey=kyLuma(v.rgb);return vec4(v.rgb+(vec3(grey)-v.rgb)*desaturate,v.a);}\0"
);

// ---- Screen Key ----------------------------------------------------------------------
// A green or blue screen taken out by how far the screen's own channel stands
// above the other two -- the colour-difference way -- rather than by how near
// a colour lies to the screen's: a pixel showing half the screen's excess is
// half clear, so hair, smoke and motion blur fade as they should. Screen
// Balance weighs the other two channels against each other, Screen Gain takes
// more out, Clip Black clears what is nearly gone (the screen's shadows and
// creases, which have less of its excess), Clip White fills what is nearly
// whole. Unmix Edges takes the screen's share back out of what is kept --
// what is left, seen at the subject's own share, is the colour behind it --
// and Spill holds the screen's channel down to the brighter of the other two,
// which leaves skin, yellows and whites alone. The new alpha is the layer's
// own times the key's; the colour stays straight.
const SK_SCREEN: usize = 0;
const SK_GAIN: usize = 4;
const SK_BALANCE: usize = 5;
const SK_CLIP_BLACK: usize = 6;
const SK_CLIP_WHITE: usize = 7;
const SK_UNMIX: usize = 8;
const SK_SPILL: usize = 9;
const SK_VIEW: usize = 10;
/// The least excess a screen colour needs to key on: a grey has none.
const LEAST_EXCESS: f32 = 0.02;
struct ScreenKey {
    screen: [f32; 3],
    own: usize,
    first: usize,
    second: usize, // the screen's channel, then the other two in order
    balance: f32,  // 0 the first other channel alone, 1 the second alone
    excess: f32,   // how far the screen's own channel stands above the other two
    gain: f32,
    black: f32,
    width: f32,
    unmix: f32,
    spill: f32,
    view: i32, // 0 the keyed picture, 1 the matte, 2 where it is whole, part clear or gone
}
fn screen_key_from(v: &[f32]) -> ScreenKey {
    let screen = [
        clamp(value(v, SK_SCREEN, 0.1), 0.0, 1.0),
        clamp(value(v, SK_SCREEN + 1, 0.7), 0.0, 1.0),
        clamp(value(v, SK_SCREEN + 2, 0.3), 0.0, 1.0),
    ];
    let c = &screen;
    let own = if c[1] >= c[0] && c[1] >= c[2] {
        1
    } else if c[2] >= c[0] {
        2
    } else {
        0
    };
    let first = if own == 0 { 1 } else { 0 };
    let second = if own == 2 { 1 } else { 2 };
    let balance = percent(v, SK_BALANCE, 50.0, 0.0, 1.0);
    let excess = c[own] - (c[first] * (1.0 - balance) + c[second] * balance);
    let gain = percent(v, SK_GAIN, 100.0, 0.0, 2.0);
    let black = percent(v, SK_CLIP_BLACK, 0.0, 0.0, 1.0);
    let width = max(percent(v, SK_CLIP_WHITE, 100.0, 0.0, 1.0) - black, NARROWEST);
    ScreenKey {
        screen,
        own,
        first,
        second,
        balance,
        excess,
        gain,
        black,
        width,
        unmix: percent(v, SK_UNMIX, 100.0, 0.0, 1.0),
        spill: percent(v, SK_SPILL, 50.0, 0.0, 1.0),
        view: clamp(whole(value(v, SK_VIEW, 0.0)), 0, 2),
    }
}
unsafe extern "C" fn screen_key_inert(v: *const f32, n: i32) -> i32 {
    i32::from(screen_key_from(values(v, n)).excess < LEAST_EXCESS)
}
#[inline(always)]
fn screen_key_pixel(s: &ScreenKey, p: &mut [f32]) {
    // The screen's share of the pixel: its excess over the screen's own.
    let excess = p[s.own] - (p[s.first] * (1.0 - s.balance) + p[s.second] * s.balance);
    let share = clamp(excess / s.excess, 0.0, 1.0);
    let raw = clamp(1.0 - s.gain * share, 0.0, 1.0);
    let matte = clamp((raw - s.black) / s.width, 0.0, 1.0);
    if s.view != 0 {
        let shown = if s.view == 1 {
            matte
        } else if matte >= 0.999 {
            1.0
        } else if matte <= 0.001 {
            0.0
        } else {
            0.5
        };
        p[0] = shown;
        p[1] = shown;
        p[2] = shown;
        return;
    }
    // What is left once the screen's share is taken out, seen at the subject's
    // own share; no brighter than white, or than the pixel was.
    let left = 1.0 - share;
    if s.unmix > 0.0 && share > 0.0 && left > 0.001 {
        for k in 0..3 {
            let behind = min(max(p[k] - share * s.screen[k], 0.0) / left, max(p[k], 1.0));
            p[k] += s.unmix * (behind - p[k]);
        }
    }
    if s.spill > 0.0 {
        let limit = max(p[s.first], p[s.second]);
        if p[s.own] > limit {
            p[s.own] -= s.spill * (p[s.own] - limit);
        }
    }
    p[3] *= matte;
}
unsafe extern "C" fn screen_key_process(
    pixels: *mut c_void,
    width: i32,
    height: i32,
    stride: i32,
    v: *const f32,
    n: i32,
    context: *const Context,
) -> i32 {
    let Some((v, context)) = begin(v, n, context) else { return 1 };
    let s = screen_key_from(v);
    if s.excess < LEAST_EXCESS {
        return 0;
    }
    each_row(Pixels::new(pixels, stride), width, height, &context, #[inline(always)] |_, row| {
        for p in row.chunks_exact_mut(4) {
            if p[3] > 0.0 {
                screen_key_pixel(&s, p);
            }
        }
    });
    0
}
/// Unmix Edges and Spill do nothing to the matte: greyed out while it is shown.
unsafe extern "C" fn screen_key_control_state(v: *const f32, n: i32, parameter: i32) -> u32 {
    const UNMIX_LINE: i32 = 5;
    const SPILL_LINE: i32 = 6;
    if (parameter == UNMIX_LINE || parameter == SPILL_LINE) && whole(value(values(v, n), SK_VIEW, 0.0)) != 0 {
        WFX_CONTROL_DIMMED
    } else {
        0
    }
}
static SCREEN_KEY_PARAMETERS: Shared<[Parameter; 8]> = Shared([
    color(c"screenColor", c"Screen Colour", 0.1, 0.7, 0.3, 1.0),
    number(c"gain", c"Screen Gain", 0.0, 200.0, 100.0, 1.0, Some(c" %"), None),
    number(c"balance", c"Screen Balance", 0.0, 100.0, 50.0, 1.0, Some(c" %"), None),
    number(c"clipBlack", c"Clip Black", 0.0, 100.0, 0.0, 1.0, Some(c" %"), None),
    number(c"clipWhite", c"Clip White", 0.0, 100.0, 100.0, 1.0, Some(c" %"), None),
    number(c"unmix", c"Unmix Edges", 0.0, 100.0, 100.0, 1.0, Some(c" %"), None),
    number(c"spill", c"Spill", 0.0, 100.0, 50.0, 1.0, Some(c" %"), None),
    choice(c"view", c"View", c"Final\nMatte\nStatus", 3, 0),
]);

static SCREEN_KEY_HELP: Shared<[*const c_char; 8]> = Shared([
    c"The screen's colour: pick it where the screen is evenly lit. Its strongest channel is the one keyed on".as_ptr(),
    c"How strongly the screen is taken out: past 100% more of it goes clear, below it less does".as_ptr(),
    c"How the screen's other two channels are weighed: 50% their average; for a green screen 0% red alone, 100% blue alone".as_ptr(),
    c"Where the matte is this low or lower it goes wholly clear: the screen's shadows and creases".as_ptr(),
    c"Where the matte is this high or higher it is made whole: the subject's own touches of the screen's colour".as_ptr(),
    c"How much of the screen's colour is taken back out of what is kept, so see-through hair, smoke and motion blur show the colour behind them".as_ptr(),
    c"How far the screen's channel is held down to the brighter of the other two: the screen's light on the subject".as_ptr(),
    c"Final: the keyed picture. Matte: kept white, taken out black. Status: white kept, black gone, grey part clear".as_ptr(),
]);

const SCREEN_KEY_SHADER: &str = concat!(
    "float kyPick(vec3 c,int k){return k==0?c.r:k==1?c.g:c.b;}vec3 kyPut(vec3 c,int k,float x){if(k==0)c.r=x;else if(k==1)c.g=x;else c.b=x;return c;}",
    "vec4 wavyEffect(vec4 v,vec2 p,vec2 s){vec3 scr=clamp(vec3(values[0],values[1],values[2]),0.,1.);",
    "int own=scr.g>=scr.r&&scr.g>=scr.b?1:scr.b>=scr.r?2:0;int first=own==0?1:0;int second=own==2?1:2;",
    "float bal=clamp(values[5]/100.,0.,1.);",
    "float excess=kyPick(scr,own)-(kyPick(scr,first)*(1.-bal)+kyPick(scr,second)*bal);",
    "if(excess<.02||v.a<=0.)return v;",
    "float gain=clamp(values[4]/100.,0.,2.),black=clamp(values[6]/100.,0.,1.);",
    "float width=max(clamp(values[7]/100.,0.,1.)-black,.001);",
    "float unmix=clamp(values[8]/100.,0.,1.),spill=clamp(values[9]/100.,0.,1.);",
    "int view=clamp(int(floor(values[10]+.5)),0,2);vec3 c=v.rgb;",
    "float share=clamp((kyPick(c,own)-(kyPick(c,first)*(1.-bal)+kyPick(c,second)*bal))/excess,0.,1.);",
    "float raw=clamp(1.-gain*share,0.,1.);float matte=clamp((raw-black)/width,0.,1.);",
    "if(view==1)return vec4(vec3(matte),v.a);",
    "if(view==2)return vec4(vec3(matte>=.999?1.:matte<=.001?0.:.5),v.a);",
    "float left=1.-share;",
    "if(unmix>0.&&share>0.&&left>.001)c+=unmix*(min(max(c-share*scr,vec3(0.))/left,max(c,vec3(1.)))-c);",
    "if(spill>0.){float limit=max(kyPick(c,first),kyPick(c,second));float o=kyPick(c,own);",
    "if(o>limit)c=kyPut(c,own,o-spill*(o-limit));}",
    "return vec4(c,v.a*matte);}",
    "\0"
);


// ---- Refine Matte --------------------------------------------------------------------
// A key's matte made to follow the picture. Within Smooth pixels of each pixel
// the matte is fitted as a straight function of the picture's brightness -- a
// guided filter -- so where the picture has an edge, a strand of hair against
// the screen, the matte takes that edge, and where the picture is flat the
// matte's noise is smoothed out. Edge Detail says how closely it follows: low,
// it is near a plain blur; high, every fine edge of the picture carries over.
// Feather then softens the edge, Choke pulls the matte in (or pushes it out),
// Contrast hardens what is left soft. Decontaminate Colors gives the part-clear
// pixels of the edge the colour of the subject near them -- whole pixels
// weighing most -- so no fringe of the screen, or of what a key left there,
// shows over a new background. Pixels the matte keeps whole keep their colour.
const RM_SMOOTH: usize = 0;
const RM_DETAIL: usize = 1;
const RM_FEATHER: usize = 2;
const RM_CHOKE: usize = 3;
const RM_CONTRAST: usize = 4;
const RM_CLEAN: usize = 5;
const RM_VIEW: usize = 6;
struct RefineSettings {
    radius: i32,   // the fit's reach either way, in raster pixels
    epsilon: f32,  // how little a change of brightness the fit may follow
    feather: i32,  // three box passes this far either way, in raster pixels
    choke: f32,
    contrast: f32,
    clean: f32,
    reach: i32, // where the subject's colour is looked for, in raster pixels
    view: i32,  // 0 the refined picture, 1 the matte, 2 the edge
}
fn refine_settings_of(v: &[f32], scale: f64) -> RefineSettings {
    let s = if scale > 0.0 { scale } else { 1.0 };
    let radius = lround_f64(clamp(f64::from(value(v, RM_SMOOTH, 3.0)), 0.0, 50.0) * s);
    let detail = clamp(f64::from(value(v, RM_DETAIL, 60.0)), 0.0, 100.0) / 100.0;
    let feather = lround_f64(clamp(f64::from(value(v, RM_FEATHER, 0.0)), 0.0, 50.0) * s / 2.0);
    RefineSettings {
        radius,
        // At 0 the fit may stray by the whole brightness range (1), so it is near a
        // plain blur; the default 60% about a thousandth; 100% some 30000 times finer.
        epsilon: 10.0f64.powf(-4.5 * detail.powf(0.8)) as f32,
        feather,
        choke: clamp(value(v, RM_CHOKE, 0.0), -99.0, 99.0) / 100.0,
        contrast: clamp(value(v, RM_CONTRAST, 0.0), 0.0, 100.0) / 100.0,
        clean: clamp(value(v, RM_CLEAN, 100.0), 0.0, 100.0) / 100.0,
        reach: max(2, 2 * radius + 2 * feather + 2),
        view: clamp(lround(value(v, RM_VIEW, 0.0)), 0, 2),
    }
}
unsafe extern "C" fn refine_inert(v: *const f32, n: i32) -> i32 {
    let r = refine_settings_of(values(v, n), 1.0);
    i32::from(r.radius == 0 && r.feather == 0 && r.choke == 0.0 && r.contrast == 0.0 && r.clean <= 0.0 && r.view == 0)
}
/// Past the layer itself, which it takes all of: the fit's two means and the
/// feather's three, one on another, or the one the subject's colour is looked for
/// in. (Each is over what the picture's edge leaves of a square.)
unsafe extern "C" fn refine_reads(v: *const f32, n: i32, _scale: f64, _: *const Context) -> f64 {
    let v = values(v, n);
    let (smooth, feather) = (value(v, RM_SMOOTH, 3.0), value(v, RM_FEATHER, 0.0));
    2.0 * f64::from(clamp(smooth, 0.0, 50.0)) + 1.5 * f64::from(clamp(feather, 0.0, 50.0)) + 2.0
}
/// Each number's mean, of the `N` a pixel of `plane` has, over the square `radius`
/// pixels either way of each pixel, the square cut to the picture: along the rows, then
/// down the columns, each a running sum kept in double precision. `spare` is as large
/// as the plane.
///
/// As many numbers a pixel as are wanted alike: a running sum waits for the one before
/// it, and all of them wait together.
fn refine_means<const N: usize>(plane: Shared32, width: usize, height: usize, radius: i32, spare: Shared32, context: &Context) {
    /// Columns gone down at a time, so that their sums stay at hand.
    const COLUMNS: usize = 128;
    if radius <= 0 {
        return;
    }
    let (w, h) = (width as i32, height as i32);
    let line = width * N;
    for_rows(context, h, #[inline(always)] |begin, end| {
        for y in begin as usize..end as usize {
            // SAFETY: row y of the plane and of the spare, this worker's alone.
            let (inp, out) = unsafe { (std::slice::from_raw_parts(plane.at(y * line), line), std::slice::from_raw_parts_mut(spare.at(y * line), line)) };
            let (inp, out) = (inp.as_chunks::<N>().0, out.as_chunks_mut::<N>().0);
            let mut sum = [0.0f64; N];
            for p in &inp[..=min(radius, w - 1) as usize] {
                for c in 0..N {
                    sum[c] += f64::from(p[c]);
                }
            }
            for x in 0..w {
                let many = f64::from(min(w - 1, x + radius) - max(0, x - radius) + 1);
                let o = &mut out[x as usize];
                for c in 0..N {
                    o[c] = (sum[c] / many) as f32;
                }
                if x + radius + 1 < w {
                    let p = &inp[(x + radius + 1) as usize];
                    for c in 0..N {
                        sum[c] += f64::from(p[c]);
                    }
                }
                if x - radius >= 0 {
                    let p = &inp[(x - radius) as usize];
                    for c in 0..N {
                        sum[c] -= f64::from(p[c]);
                    }
                }
            }
        }
    });
    // Down the columns, a run of them on each worker.
    for_rows(context, w, #[inline(always)] |begin, end| {
        let mut sums = [[0.0f64; N]; COLUMNS];
        let none = [[0.0f32; N]; COLUMNS];
        for first in (begin as usize..end as usize).step_by(COLUMNS) {
            let columns = min(COLUMNS, end as usize - first);
            // SAFETY: a run of columns this worker was given, in a row of either.
            let row = |of: Shared32, y: i32| unsafe { std::slice::from_raw_parts_mut(of.at((y as usize * width + first) * N).cast::<[f32; N]>(), columns) };
            let sums = &mut sums[..columns];
            sums.fill([0.0; N]);
            for y in 0..=min(radius, h - 1) {
                for (sum, p) in sums.iter_mut().zip(row(spare, y)) {
                    for c in 0..N {
                        sum[c] += f64::from(p[c]);
                    }
                }
            }
            for y in 0..h {
                let inverse = 1.0 / f64::from(min(h - 1, y + radius) - max(0, y - radius) + 1);
                let come: &[[f32; N]] = if y + radius + 1 < h { row(spare, y + radius + 1) } else { &none[..columns] };
                let gone: &[[f32; N]] = if y - radius >= 0 { row(spare, y - radius) } else { &none[..columns] };
                for (((o, sum), come), gone) in row(plane, y).iter_mut().zip(&mut *sums).zip(come).zip(gone) {
                    for c in 0..N {
                        o[c] = (sum[c] * inverse) as f32;
                        sum[c] = (sum[c] + f64::from(come[c])) - f64::from(gone[c]);
                    }
                }
            }
        }
    });
}
unsafe extern "C" fn refine_process(
    pixels: *mut c_void,
    width: i32,
    height: i32,
    stride: i32,
    v: *const f32,
    n: i32,
    context: *const Context,
) -> i32 {
    let Some((v, context)) = begin(v, n, context) else { return 1 };
    if width < 1 || height < 1 {
        return 0;
    }
    let r = refine_settings_of(v, context.scale);
    let (w, h) = (width as usize, height as usize);
    let count = w * h;
    let rows = Pixels::new(pixels, stride);
    let mut brightness = Scratch::new(count);
    let mut matte = Scratch::new(count);
    let mut spare_kept = Scratch::new(count * 4);
    let guide = Shared32(brightness.as_mut_ptr());
    let alpha = Shared32(matte.as_mut_ptr());
    let spare = Shared32(spare_kept.as_mut_ptr());
    for_rows(&context, height, #[inline(always)] |begin, end| {
        for y in begin..end {
            // SAFETY: row y of the picture and of both planes, this worker's alone.
            let p = unsafe { rows.floats(y, w * 4) };
            let at = y as usize * w;
            for (x, p) in p.chunks_exact(4).enumerate() {
                let c = [clamp(p[0], 0.0, 1.0), clamp(p[1], 0.0, 1.0), clamp(p[2], 0.0, 1.0)];
                unsafe {
                    *guide.at(at + x) = luma_of(&c);
                    *alpha.at(at + x) = clamp(p[3], 0.0, 1.0);
                }
            }
        }
    });
    // The fit: within the square, matte = a x brightness + b, a and b found
    // by least squares and then averaged over the squares each pixel is in.
    if r.radius > 0 {
        // Of each pixel its brightness, its matte, one times the other, and the
        // brightness times itself.
        let mut kept = Scratch::new(count * 4);
        let means = Shared32(kept.as_mut_ptr());
        for_rows(&context, height, #[inline(always)] |begin, end| {
            for i in begin as usize * w..end as usize * w {
                // SAFETY: the rows this worker was given.
                unsafe {
                    let (g, p) = (*guide.at(i), *alpha.at(i));
                    *means.at(i * 4).cast::<[f32; 4]>() = [g, p, g * p, g * g];
                }
            }
        });
        refine_means::<4>(means, w, h, r.radius, spare, &context);
        // a and b.
        let epsilon = r.epsilon;
        for_rows(&context, height, #[inline(always)] |begin, end| {
            for i in begin as usize * w..end as usize * w {
                // SAFETY: as above.
                unsafe {
                    let [mean, matte, both, square] = *means.at(i * 4).cast::<[f32; 4]>();
                    let spread = max(square - mean * mean, 0.0);
                    let a = (both - mean * matte) / (spread + epsilon);
                    *spare.at(i * 2).cast::<[f32; 2]>() = [a, matte - a * mean];
                }
            }
        });
        refine_means::<2>(spare, w, h, r.radius, means, &context);
        for_rows(&context, height, #[inline(always)] |begin, end| {
            for i in begin as usize * w..end as usize * w {
                // SAFETY: as above.
                unsafe {
                    let [a, b] = *spare.at(i * 2).cast::<[f32; 2]>();
                    *alpha.at(i) = clamp(a * *guide.at(i) + b, 0.0, 1.0);
                }
            }
        });
    }
    // Feather: three box passes, near enough a Gaussian.
    for _pass in 0..3 {
        if r.feather > 0 {
            refine_means::<1>(alpha, w, h, r.feather, spare, &context);
        }
    }
    // Choke and Contrast, pixel by pixel.
    if r.choke != 0.0 || r.contrast > 0.0 {
        let slope = 1.0 + 9.0 * r.contrast;
        let (choke, contrast) = (r.choke, r.contrast);
        for_rows(&context, height, #[inline(always)] |begin, end| {
            for i in begin as usize * w..end as usize * w {
                unsafe {
                    let mut a = *alpha.at(i);
                    if choke > 0.0 {
                        a = clamp((a - choke) / (1.0 - choke), 0.0, 1.0);
                    } else if choke < 0.0 {
                        a = clamp(a / (1.0 + choke), 0.0, 1.0);
                    }
                    if contrast > 0.0 {
                        a = clamp((a - 0.5) * slope + 0.5, 0.0, 1.0);
                    }
                    *alpha.at(i) = a;
                }
            }
        });
    }
    if r.view != 0 {
        let view = r.view;
        for_rows(&context, height, #[inline(always)] |begin, end| {
            for y in begin..end {
                let p = unsafe { rows.floats(y, w * 4) };
                let at = y as usize * w;
                for (x, p) in p.chunks_exact_mut(4).enumerate() {
                    let a = unsafe { *alpha.at(at + x) };
                    let shown = if view == 1 {
                        a
                    } else if a > 0.02 && a < 0.98 {
                        1.0
                    } else {
                        0.0
                    };
                    p[0] = shown;
                    p[1] = shown;
                    p[2] = shown;
                    p[3] = 1.0;
                }
            }
        });
        return 0;
    }
    // The subject's colour near each pixel: the colours round it, each
    // weighing by its old matte to the fourth, so whole pixels count most.
    // (Of each pixel its three colours times its weight, and that weight.)
    let mut weighed_kept = Scratch::new(if r.clean > 0.0 { count * 4 } else { 0 });
    let weighed = Shared32(weighed_kept.as_mut_ptr());
    if r.clean > 0.0 {
        for_rows(&context, height, #[inline(always)] |begin, end| {
            for y in begin..end {
                let p = unsafe { rows.floats(y, w * 4) };
                let at = y as usize * w;
                for (x, p) in p.chunks_exact(4).enumerate() {
                    let a = clamp(p[3], 0.0, 1.0);
                    let weight = (a * a) * (a * a);
                    // SAFETY: a pixel of a row this worker was given.
                    unsafe { *weighed.at((at + x) * 4).cast::<[f32; 4]>() = [p[0] * weight, p[1] * weight, p[2] * weight, weight] };
                }
            }
        });
        refine_means::<4>(weighed, w, h, r.reach, spare, &context);
    }
    let clean = r.clean;
    for_rows(&context, height, #[inline(always)] |begin, end| {
        for y in begin..end {
            let p = unsafe { rows.floats(y, w * 4) };
            let at = y as usize * w;
            for (x, p) in p.chunks_exact_mut(4).enumerate() {
                let i = at + x;
                let a = unsafe { *alpha.at(i) };
                if clean > 0.0 && a < 1.0 {
                    // SAFETY: a pixel of the plane, only read here.
                    let near = unsafe { *weighed.at(i * 4).cast::<[f32; 4]>() };
                    let total = near[3];
                    if total > 1e-6 {
                        let t = clean * min(1.0, 2.0 * (1.0 - a));
                        for k in 0..3 {
                            p[k] += t * (near[k] / total - p[k]);
                        }
                    }
                }
                p[3] = a;
            }
        }
    });
    0
}
static REFINE_PARAMETERS: Shared<[Parameter; 7]> = Shared([
    number(c"smooth", c"Smooth", 0.0, 50.0, 3.0, 1.0, Some(c" px"), None),
    number(c"detail", c"Edge Detail", 0.0, 100.0, 60.0, 1.0, Some(c" %"), None),
    number(c"feather", c"Feather", 0.0, 50.0, 0.0, 1.0, Some(c" px"), None),
    number(c"choke", c"Choke", -99.0, 99.0, 0.0, 1.0, Some(c" %"), None),
    number(c"contrast", c"Contrast", 0.0, 100.0, 0.0, 1.0, Some(c" %"), None),
    number(c"clean", c"Decontaminate Colors", 0.0, 100.0, 100.0, 1.0, Some(c" %"), None),
    choice(c"view", c"View", c"Final\nMatte\nEdge", 3, 0),
]);

static REFINE_HELP: Shared<[*const c_char; 7]> = Shared([
    c"How far round each pixel the matte is fitted to the picture: wider takes in coarser edges, 0 leaves the matte as it came".as_ptr(),
    c"How closely the matte follows the picture's edges: low smooths it nearly as a blur would, high carries over every fine edge, strands of hair included".as_ptr(),
    c"Softens the matte's edge over about this many pixels".as_ptr(),
    c"Pulls the matte in (above 0) or pushes it out (below 0), taking off or filling in its part-clear rim".as_ptr(),
    c"Hardens what is left soft about the middle of the edge".as_ptr(),
    c"Gives the part-clear pixels of the edge the subject's own colour from near them, so no fringe of the screen's colour shows".as_ptr(),
    c"Final: the refined picture. Matte: the matte in grey. Edge: white where the matte is part clear".as_ptr(),
]);


// ---- Background to Alpha --------------------------------------------------------------
// Light shot on black -- flames, sparks, smoke, a lens flare, a light leak --
// or a drawing on white paper, its background made clear without losing any
// of it: each pixel's alpha becomes how far it stands from the background
// (its brightest channel above black; under white, how far its darkest falls
// below), and its colour is divided out of that, so that laid over the same
// background it is the same picture again, and over anything else it lies on
// it the way light (or ink) would. Background Level counts as background what
// lies that near it -- the noise in a black, the grain of the paper -- and
// stretches the rest to fill. Amount mixes toward the layer as it was, the
// colours mixed as they are seen (premultiplied). Brighter than white stays
// brighter over black (32 bpc), whole.
const BA_BACKGROUND: usize = 0;
const BA_LEVEL: usize = 1;
const BA_AMOUNT: usize = 2;
struct BackgroundToAlpha {
    white: bool,
    level: f32,
    amount: f32,
}
fn background_to_alpha_from(v: &[f32]) -> BackgroundToAlpha {
    BackgroundToAlpha {
        white: clamp(whole(value(v, BA_BACKGROUND, 0.0)), 0, 1) == 1,
        level: percent(v, BA_LEVEL, 0.0, 0.0, 0.5),
        amount: percent(v, BA_AMOUNT, 100.0, 0.0, 1.0),
    }
}
unsafe extern "C" fn background_to_alpha_inert(v: *const f32, n: i32) -> i32 {
    i32::from(background_to_alpha_from(values(v, n)).amount <= 0.0)
}
unsafe extern "C" fn background_to_alpha_process(
    pixels: *mut c_void,
    width: i32,
    height: i32,
    stride: i32,
    v: *const f32,
    n: i32,
    context: *const Context,
) -> i32 {
    let Some((v, context)) = begin(v, n, context) else { return 1 };
    let s = background_to_alpha_from(v);
    if s.amount <= 0.0 {
        return 0;
    }
    let stretch = 1.0 / (1.0 - s.level);
    each_row(Pixels::new(pixels, stride), width, height, &context, #[inline(always)] |_, row| {
        for p in row.chunks_exact_mut(4) {
            let a = p[3];
            if a <= 0.0 {
                continue;
            }
            // How far each channel stands from the background, past its level.
            let mut apart = [0.0f32; 3];
            for c in 0..3 {
                apart[c] = max(((if s.white { 1.0 - p[c] } else { p[c] }) - s.level) * stretch, 0.0);
                if s.white {
                    apart[c] = min(apart[c], 1.0);
                }
            }
            let most = min(max(apart[0], max(apart[1], apart[2])), 1.0);
            let alpha = a + (a * most - a) * s.amount;
            let mut seen = [0.0f32; 3];
            for c in 0..3 {
                let before = p[c] * a;
                let after = (if s.white { most - apart[c] } else { apart[c] }) * a;
                seen[c] = before + (after - before) * s.amount;
            }
            if alpha > 0.0 {
                for c in 0..3 {
                    p[c] = max(seen[c] / alpha, 0.0);
                }
            }
            p[3] = max(alpha, 0.0);
        }
    });
    0
}
static BACKGROUND_PARAMETERS: Shared<[Parameter; 3]> = Shared([
    choice(c"background", c"Background", c"Black\nWhite", 2, 0),
    number(c"level", c"Background Level", 0.0, 50.0, 0.0, 1.0, Some(c" %"), None),
    number(c"amount", c"Amount", 0.0, 100.0, 100.0, 1.0, Some(c" %"), None),
]);

static BACKGROUND_HELP: Shared<[*const c_char; 3]> = Shared([
    c"Black: light shot on black (fire, sparks, a flare) keeps its light and loses the black. White: a drawing on paper keeps its ink and loses the paper".as_ptr(),
    c"What lies this near the background counts as background, the noise in a black or the grain of a paper; the rest is stretched to fill".as_ptr(),
    c"How far the layer goes from as it was to its background made clear".as_ptr(),
]);

const BACKGROUND_SHADER: &str = concat!(
    "vec4 wavyEffect(vec4 v,vec2 p,vec2 s){if(v.a<=0.)return v;bool white=clamp(int(floor(values[0]+.5)),0,1)==1;",
    "float level=clamp(values[1]/100.,0.,.5),amount=clamp(values[2]/100.,0.,1.);if(amount<=0.)return v;",
    "float stretch=1./(1.-level);vec3 apart=max(((white?vec3(1.)-v.rgb:v.rgb)-level)*stretch,vec3(0.));",
    "if(white)apart=min(apart,vec3(1.));float most=min(max(apart.r,max(apart.g,apart.b)),1.);",
    "float alpha=v.a+(v.a*most-v.a)*amount;vec3 before=v.rgb*v.a,after=(white?vec3(most)-apart:apart)*v.a;",
    "vec3 seen=before+(after-before)*amount;",
    "return vec4(alpha>0.?max(seen/alpha,vec3(0.)):v.rgb,max(alpha,0.));}",
    "\0"
);


// ---- Wire Removal --------------------------------------------------------------------
// A thin straight thing -- a wire, a rig's rod, a seam in a set -- painted out
// of the picture: the band between two points is filled again from the
// picture either side of it, blended across or mirrored in grain and all, and
// softened into what is round it. Reads its neighbours, so not pixel by
// pixel; on the card the same sums.
const WR_START: usize = 0;
const WR_END: usize = WR_START + 2;
const WR_THICKNESS: usize = WR_END + 2;
const WR_FEATHER: usize = WR_THICKNESS + 1;
const WR_FILL: usize = WR_FEATHER + 1;
const WR_SHOW: usize = WR_FILL + 1;
struct WireLook {
    ax: f32,
    ay: f32,
    ux: f32,
    uy: f32,
    nx: f32,
    ny: f32,
    length: f32,
    half: f32,
    feather: f32,
    outer: f32,
    mirror: bool,
    show: bool,
}
/// Single precision, in the order the shader takes it. None where the two ends meet.
fn wire_look(v: &[f32], bx: f32, by: f32, bw: f32, bh: f32, scale: f32) -> Option<WireLook> {
    let ax = bx + value(v, WR_START, 20.0) / 100.0 * bw;
    let ay = by + value(v, WR_START + 1, 50.0) / 100.0 * bh;
    let ex = bx + value(v, WR_END, 80.0) / 100.0 * bw;
    let ey = by + value(v, WR_END + 1, 50.0) / 100.0 * bh;
    let dx = ex - ax;
    let dy = ey - ay;
    let length = (dx * dx + dy * dy).sqrt();
    if !(length > 1e-3) {
        return None;
    }
    let ux = dx / length;
    let uy = dy / length;
    let half = clamp(value(v, WR_THICKNESS, 6.0), 0.5, 400.0) * scale * 0.5;
    let feather = max(clamp(value(v, WR_FEATHER, 2.0), 0.0, 200.0) * scale, 1e-3f32);
    Some(WireLook {
        ax,
        ay,
        ux,
        uy,
        nx: -uy,
        ny: ux,
        length,
        half,
        feather,
        outer: half + feather + 1.0,
        mirror: whole(value(v, WR_FILL, 0.0)) == 1,
        show: value(v, WR_SHOW, 0.0) >= 0.5,
    })
}
unsafe extern "C" fn wire_inert(v: *const f32, n: i32) -> i32 {
    let v = values(v, n);
    i32::from(value(v, WR_START, 20.0) == value(v, WR_END, 80.0) && value(v, WR_START + 1, 50.0) == value(v, WR_END + 1, 50.0))
}
/// Room for the band past the layer's edges, when its ends sit on them.
unsafe extern "C" fn wire_reach(v: *const f32, n: i32, _scale: f64) -> f64 {
    let v = values(v, n);
    let thickness = clamp(f64::from(value(v, WR_THICKNESS, 6.0)), 0.5, 400.0);
    let feather = clamp(f64::from(value(v, WR_FEATHER, 2.0)), 0.0, 200.0);
    ((0.5 * thickness + 2.0 * feather + 2.0) / 8.0).ceil() * 8.0
}
/// The band is filled from just past its edges: a pixel at the one edge reads
/// past the other; mirrored, as far past that again.
unsafe extern "C" fn wire_reads(v: *const f32, n: i32, _scale: f64, _: *const Context) -> f64 {
    let v = values(v, n);
    let thickness = clamp(f64::from(value(v, WR_THICKNESS, 6.0)), 0.5, 400.0);
    let feather = clamp(f64::from(value(v, WR_FEATHER, 2.0)), 0.0, 200.0);
    let across = thickness + 2.0 * feather + 2.0;
    if whole(value(v, WR_FILL, 0.0)) == 1 { 2.0 * across } else { across }
}
/// The picture's premultiplied colour between pixels, clear beyond it.
#[inline(always)]
fn wire_sample(pixels: Pixels, width: i32, height: i32, mut x: f32, mut y: f32, out: &mut [f32; 4]) {
    x -= 0.5;
    y -= 0.5;
    let fx = x.floor();
    let fy = y.floor();
    let x0 = trunc_i32(fx);
    let y0 = trunc_i32(fy);
    let tx = x - fx;
    let ty = y - fy;
    let mut c = [[0.0f32; 4]; 4];
    for k in 0..4 {
        let px = x0.wrapping_add((k as i32) & 1);
        let py = y0.wrapping_add((k as i32) >> 1);
        if px < 0 || py < 0 || px >= width || py >= height {
            continue;
        }
        // SAFETY: a pixel of the picture; nothing writes it while the band is worked out.
        let p = unsafe { std::slice::from_raw_parts(pixels.row_ptr(py).add(px as usize * 4) as *const f32, 4) };
        c[k].copy_from_slice(p);
    }
    for i in 0..4 {
        out[i] = (c[0][i] * (1.0 - tx) + c[1][i] * tx) * (1.0 - ty) + (c[2][i] * (1.0 - tx) + c[3][i] * tx) * ty;
    }
}
/// Narrows [from, to) to where a * x + b lies strictly between low and high.
fn wire_narrow(a: f64, b: f64, low: f64, high: f64, from: &mut f64, to: &mut f64) {
    if a.abs() < 1e-9 {
        if !(b > low && b < high) {
            *to = *from;
        }
        return;
    }
    let mut p = (low - b) / a;
    let mut q = (high - b) / a;
    if p > q {
        std::mem::swap(&mut p, &mut q);
    }
    *from = max(*from, p);
    *to = min(*to, q);
}
unsafe extern "C" fn wire_process(
    pixels: *mut c_void,
    width: i32,
    height: i32,
    stride: i32,
    v: *const f32,
    n: i32,
    context: *const Context,
) -> i32 {
    let Some((v, context)) = begin(v, n, context) else { return 1 };
    if width <= 0 || height <= 0 || wire_inert(v.as_ptr(), n) != 0 {
        return 0;
    }
    let (mut bx, mut by, mut bw, mut bh) = (0.0f32, 0.0f32, width as f32, height as f32);
    if context.box_width > 0.0 && context.box_height > 0.0 {
        bx = context.box_x as f32;
        by = context.box_y as f32;
        bw = context.box_width as f32;
        bh = context.box_height as f32;
    }
    let Some(k) = wire_look(v, bx, by, bw, bh, if context.scale > 0.0 { context.scale as f32 } else { 1.0 }) else { return 0 };
    // Each row's run of pixels the band and its feather can touch, a pixel or
    // two to spare. The band is worked out from the picture as it came into a
    // buffer of its own and only then written back, so no worker reads a pixel
    // another has changed, and only the band's pixels are copied.
    let h = height as usize;
    let mut from = vec![0i32; h];
    let mut to = vec![0i32; h];
    let mut at = vec![0usize; h + 1];
    let reach_across = f64::from(k.half) + f64::from(k.feather);
    let reach_along = f64::from(k.feather);
    for y in 0..h {
        let py = y as f64 + 0.5 - f64::from(k.ay);
        let (mut low, mut high) = (-1e300f64, 1e300f64);
        wire_narrow(f64::from(k.nx), py * f64::from(k.ny) - f64::from(k.ax) * f64::from(k.nx), -reach_across, reach_across, &mut low, &mut high);
        wire_narrow(
            f64::from(k.ux),
            py * f64::from(k.uy) - f64::from(k.ax) * f64::from(k.ux),
            -reach_along,
            f64::from(k.length) + reach_along,
            &mut low,
            &mut high,
        );
        let (mut a, mut b) = (0i32, 0i32);
        if low < high {
            a = trunc_f64_i32(clamp((low - 0.5).floor() - 1.0, 0.0, f64::from(width)));
            b = trunc_f64_i32(clamp((high - 0.5).ceil() + 2.0, 0.0, f64::from(width)));
        }
        from[y] = a;
        to[y] = max(a, b);
        at[y + 1] = at[y] + (to[y] - a) as usize;
    }
    if at[h] == 0 {
        return 0;
    }
    let mut kept = Scratch::new(at[h] * 4);
    let band = Shared32(kept.as_mut_ptr());
    let h2 = 2.0 * k.outer;
    let rows = Pixels::new(pixels, stride);
    let w = width as usize;
    let (from, to, at, k) = (&from, &to, &at, &k);
    for_rows(&context, height, #[inline(always)] |begin, end| {
        for y in begin..end {
            let yi = y as usize;
            if to[yi] <= from[yi] {
                continue;
            }
            // SAFETY: nothing writes the picture while the band is worked out; the
            // band's row y is this worker's alone.
            let p = unsafe { std::slice::from_raw_parts(rows.row_ptr(y) as *const f32, w * 4) };
            let o = unsafe { std::slice::from_raw_parts_mut(band.at(at[yi] * 4), (to[yi] - from[yi]) as usize * 4) };
            let py = y as f32 + 0.5;
            for (i, x) in (from[yi]..to[yi]).enumerate() {
                let o = &mut o[i * 4..i * 4 + 4];
                o.copy_from_slice(&p[x as usize * 4..x as usize * 4 + 4]);
                let px = x as f32 + 0.5;
                let rx = px - k.ax;
                let ry = py - k.ay;
                let t = rx * k.ux + ry * k.uy;
                let s = rx * k.nx + ry * k.ny;
                let m = clamp((k.half + k.feather - s.abs()) / k.feather, 0.0, 1.0)
                    * clamp((t + k.feather) / k.feather, 0.0, 1.0)
                    * clamp((k.length + k.feather - t) / k.feather, 0.0, 1.0);
                if !(m > 0.0) {
                    continue;
                }
                let mut plus = [0.0f32; 4];
                let mut minus = [0.0f32; 4];
                let mut w = clamp((s + k.outer) / h2, 0.0, 1.0);
                if k.mirror {
                    wire_sample(rows, width, height, px + k.nx * (h2 - 2.0 * s), py + k.ny * (h2 - 2.0 * s), &mut plus);
                    wire_sample(rows, width, height, px - k.nx * (h2 + 2.0 * s), py - k.ny * (h2 + 2.0 * s), &mut minus);
                    w = w * w * (3.0 - 2.0 * w);
                } else {
                    wire_sample(rows, width, height, px + k.nx * (k.outer - s), py + k.ny * (k.outer - s), &mut plus);
                    wire_sample(rows, width, height, px - k.nx * (k.outer + s), py - k.ny * (k.outer + s), &mut minus);
                }
                for c in 0..4 {
                    let fill = minus[c] + (plus[c] - minus[c]) * w;
                    o[c] += (fill - o[c]) * m;
                }
                if k.show {
                    let mark = [1.0f32, 0.0, 1.0, 1.0];
                    let shown = 0.35 * m;
                    for c in 0..4 {
                        o[c] += (mark[c] - o[c]) * shown;
                    }
                }
            }
        }
    });
    for_rows(&context, height, #[inline(always)] |begin, end| {
        for y in begin..end {
            let yi = y as usize;
            if to[yi] > from[yi] {
                // SAFETY: row y of the picture and of the band, this worker's alone.
                let row = unsafe { rows.floats(y, w * 4) };
                let band_row = unsafe { std::slice::from_raw_parts(band.at(at[yi] * 4), (to[yi] - from[yi]) as usize * 4) };
                row[from[yi] as usize * 4..to[yi] as usize * 4].copy_from_slice(band_row);
            }
        }
    });
    0
}
static WIRE_PARAMETERS: Shared<[Parameter; 6]> = Shared([
    point(c"start", c"Wire Start", 20.0, 50.0, None),
    point(c"end", c"Wire End", 80.0, 50.0, None),
    number(c"thickness", c"Thickness", 0.5, 400.0, 6.0, 0.5, Some(c" px"), None),
    number(c"feather", c"Feather", 0.0, 200.0, 2.0, 0.5, Some(c" px"), None),
    choice(c"fill", c"Fill", c"Blend the Sides\nMirror the Sides", 2, 0),
    toggle(c"show", c"Show Band", false, None),
]);

static WIRE_HELP: Shared<[*const c_char; 6]> = Shared([
    c"One end of the wire, rod or seam to paint out".as_ptr(),
    c"The other end".as_ptr(),
    c"How wide the wire is, in layer pixels".as_ptr(),
    c"How softly the painted-out band meets the picture round it, in layer pixels".as_ptr(),
    c"Blend the Sides: the band filled with the colours either side of it, blended across. Mirror the Sides: the picture either side reflected into it, grain and all".as_ptr(),
    c"Shows the band in magenta while you place it".as_ptr(),
]);

const WIRE_SHADER: &str = concat!(
    "vec4 wrTexel(ivec2 q){vec4 t=wavyPixel(q);return vec4(t.rgb*t.a,t.a);}",
    "vec4 wrSample(vec2 q){q-=.5;vec2 f=floor(q);ivec2 i=ivec2(f);vec2 t=q-f;",
    "return (wrTexel(i)*(1.-t.x)+wrTexel(i+ivec2(1,0))*t.x)*(1.-t.y)+(wrTexel(i+ivec2(0,1))*(1.-t.x)+wrTexel(i+ivec2(1,1))*t.x)*t.y;}",
    "vec4 wavyEffect(vec4 v,vec2 p,vec2 s){",
    "vec4 b=wavyBox;if(!(b.z>0.&&b.w>0.))b=vec4(0.,0.,s);",
    "if(values[0]==values[2]&&values[1]==values[3])return v;",
    "vec2 a=vec2(b.x+values[0]/100.*b.z,b.y+values[1]/100.*b.w);",
    "float ex=b.x+values[2]/100.*b.z,ey=b.y+values[3]/100.*b.w,dx=ex-a.x,dy=ey-a.y;",
    "float len=sqrt(dx*dx+dy*dy);if(!(len>1e-3))return v;",
    "float ux=dx/len,uy=dy/len,nx=-uy,ny=ux;float sc=wavyScale>0.?wavyScale:1.;",
    "float hw=clamp(values[4],.5,400.)*sc*.5,fe=max(clamp(values[5],0.,200.)*sc,1e-3),outer=hw+fe+1.,h2=2.*outer;",
    "float rx=p.x-a.x,ry=p.y-a.y,t=rx*ux+ry*uy,d=rx*nx+ry*ny;",
    "float m=clamp((hw+fe-abs(d))/fe,0.,1.)*clamp((t+fe)/fe,0.,1.)*clamp((len+fe-t)/fe,0.,1.);",
    "if(!(m>0.))return v;vec4 plus,minus;float w=clamp((d+outer)/h2,0.,1.);",
    "if(floor(values[6]+.5)==1.){plus=wrSample(vec2(p.x+nx*(h2-2.*d),p.y+ny*(h2-2.*d)));",
    "minus=wrSample(vec2(p.x-nx*(h2+2.*d),p.y-ny*(h2+2.*d)));w=w*w*(3.-2.*w);}",
    "else{plus=wrSample(vec2(p.x+nx*(outer-d),p.y+ny*(outer-d)));minus=wrSample(vec2(p.x-nx*(outer+d),p.y-ny*(outer+d)));}",
    "vec4 o=vec4(v.rgb*v.a,v.a);o+=(minus+(plus-minus)*w-o)*m;",
    "if(values[7]>=.5)o+=(vec4(1.,0.,1.,1.)-o)*(.35*m);",
    "return o.a>0.?vec4(o.rgb/o.a,o.a):vec4(0.);}",
    "\0"
);


// ---- Color Range ---------------------------------------------------------------------
// Takes out every colour within a range: a box in Lab, YUV or RGB spanned by
// Range From and Range To -- each axis from the lower of the two to the
// higher, dark green to light green, say, for a screen lit unevenly -- grown
// by Widen on every side. Past the box the matte fades back in over
// Fuzziness, by how far out of it a colour lies. Lab measures as the eye
// sees, YUV by brightness and two colour differences, RGB by the channels
// themselves. Invert keeps only the range.
const CR_SPACE: usize = 0;
const CR_FROM: usize = 1;
const CR_TO: usize = CR_FROM + 4;
const CR_WIDEN: usize = CR_TO + 4;
const CR_FUZZINESS: usize = CR_WIDEN + 1;
const CR_INVERT: usize = CR_FUZZINESS + 1;
const CR_VIEW: usize = CR_INVERT + 1;
/// sRGB's curve and Lab's cube root, tabled once: three of each are most of
/// what a pixel costs in Lab (29 ms a 1080p frame worked out, 10 tabled). Read
/// between their entries the tables keep within a few millionths of the curves
/// the card works out.
const RANGE_LINEAR: usize = 4096;
const RANGE_ROOT: usize = 8192;
const RANGE_ROOT_TOP: f32 = 1.0625;
struct RangeTables {
    linear: Vec<f32>,
    root: Vec<f32>,
}
fn range_tables() -> &'static RangeTables {
    static TABLES: std::sync::OnceLock<RangeTables> = std::sync::OnceLock::new();
    TABLES.get_or_init(|| {
        let mut linear = vec![0.0f32; RANGE_LINEAR + 2];
        let mut root = vec![0.0f32; RANGE_ROOT + 2];
        for i in 0..=RANGE_LINEAR + 1 {
            let c = min(1.0f32, i as f32 / RANGE_LINEAR as f32);
            linear[i] = if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) };
        }
        for i in 0..=RANGE_ROOT + 1 {
            root[i] = (i as f32 * (RANGE_ROOT_TOP / RANGE_ROOT as f32)).powf(1.0 / 3.0);
        }
        RangeTables { linear, root }
    })
}
/// A table of `size` steps read at x steps in, between its entries.
fn tabled(table: &[f32], size: usize, x: f32) -> f32 {
    // On purpose: a colour that is no number made int(NaN), the lowest int, and
    // a place far outside the table; here it is the table's first, and the
    // colour comes out no number all the same.
    let i = max(0, min(trunc_i32(x), size as i32));
    let i = i as usize;
    table[i] + (table[i + 1] - table[i]) * (x - i as f32)
}
/// A colour in the chosen space, each axis about one long over the colours a
/// picture holds: Lab's lightness over 100, its a and b over 200.
#[inline(always)]
fn range_space(colour: &[f32], space: i32, out: &mut [f32; 3]) {
    let r = clamp(colour[0], 0.0, 1.0);
    let g = clamp(colour[1], 0.0, 1.0);
    let b = clamp(colour[2], 0.0, 1.0);
    if space == 2 {
        *out = [r, g, b];
        return;
    }
    if space == 1 {
        let y = r * 0.2126 + g * 0.7152 + b * 0.0722;
        *out = [y, (b - y) / 1.8556, (r - y) / 1.5748];
        return;
    }
    let tables = range_tables();
    let linear = |c: f32| tabled(&tables.linear, RANGE_LINEAR, c * RANGE_LINEAR as f32);
    let bend = |t: f32| {
        if t > 0.008856451679 {
            tabled(&tables.root, RANGE_ROOT, min(t, RANGE_ROOT_TOP) * (RANGE_ROOT as f32 / RANGE_ROOT_TOP))
        } else {
            t / 0.12841854934 + 0.137931034
        }
    };
    let lr = linear(r);
    let lg = linear(g);
    let lb = linear(b);
    let x = (0.4124564 * lr + 0.3575761 * lg + 0.1804375 * lb) / 0.95047;
    let yy = 0.2126729 * lr + 0.7151522 * lg + 0.0721750 * lb;
    let z = (0.0193339 * lr + 0.1191920 * lg + 0.9503041 * lb) / 1.08883;
    let fx = bend(x);
    let fy = bend(yy);
    let fz = bend(z);
    *out = [(116.0 * fy - 16.0) / 100.0, 500.0 * (fx - fy) / 200.0, 200.0 * (fy - fz) / 200.0];
}
struct ColorRange {
    space: i32,
    view: i32,
    lo: [f32; 3],
    hi: [f32; 3],
    fuzziness: f32,
    invert: bool,
}
fn color_range_from(v: &[f32]) -> ColorRange {
    let space = clamp(whole(value(v, CR_SPACE, 0.0)), 0, 2);
    let from = [value(v, CR_FROM, 0.05), value(v, CR_FROM + 1, 0.35), value(v, CR_FROM + 2, 0.1)];
    let to = [value(v, CR_TO, 0.45), value(v, CR_TO + 1, 0.95), value(v, CR_TO + 2, 0.5)];
    let (mut a, mut b) = ([0.0f32; 3], [0.0f32; 3]);
    range_space(&from, space, &mut a);
    range_space(&to, space, &mut b);
    let widen = percent(v, CR_WIDEN, 5.0, 0.0, 1.0);
    let (mut lo, mut hi) = ([0.0f32; 3], [0.0f32; 3]);
    for c in 0..3 {
        lo[c] = min(a[c], b[c]) - widen;
        hi[c] = max(a[c], b[c]) + widen;
    }
    ColorRange {
        space,
        view: clamp(whole(value(v, CR_VIEW, 0.0)), 0, 1),
        lo,
        hi,
        fuzziness: max(percent(v, CR_FUZZINESS, 10.0, 0.0, 1.0), NARROWEST),
        invert: value(v, CR_INVERT, 0.0) > 0.5,
    }
}
/// 0 within the range, 1 from Fuzziness past it on (Invert the other way).
#[inline(always)]
fn range_matte(s: &ColorRange, p: &[f32]) -> f32 {
    let mut q = [0.0f32; 3];
    range_space(p, s.space, &mut q);
    let mut out = 0.0f32;
    for c in 0..3 {
        let o = max(max(s.lo[c] - q[c], q[c] - s.hi[c]), 0.0);
        out += o * o;
    }
    let matte = ramp(out.sqrt(), 0.0, s.fuzziness);
    if s.invert {
        1.0 - matte
    } else {
        matte
    }
}
unsafe extern "C" fn color_range_process(
    pixels: *mut c_void,
    width: i32,
    height: i32,
    stride: i32,
    v: *const f32,
    n: i32,
    context: *const Context,
) -> i32 {
    let Some((v, context)) = begin(v, n, context) else { return 1 };
    let s = color_range_from(v);
    each_row(Pixels::new(pixels, stride), width, height, &context, #[inline(always)] |_, row| {
        for p in row.chunks_exact_mut(4) {
            if p[3] <= 0.0 {
                continue;
            }
            let matte = range_matte(&s, p);
            if s.view == 1 {
                p[0] = matte;
                p[1] = matte;
                p[2] = matte;
                continue;
            }
            p[3] *= matte;
        }
    });
    0
}
static RANGE_PARAMETERS: Shared<[Parameter; 7]> = Shared([
    choice(c"space", c"Colour Space", c"Lab\nYUV\nRGB", 3, 0),
    color(c"from", c"Range From", 0.05, 0.35, 0.1, 1.0),
    color(c"to", c"Range To", 0.45, 0.95, 0.5, 1.0),
    number(c"widen", c"Widen", 0.0, 100.0, 5.0, 0.5, Some(c" %"), None),
    number(c"fuzziness", c"Fuzziness", 0.0, 100.0, 10.0, 0.5, Some(c" %"), None),
    toggle(c"invert", c"Invert", false, None),
    choice(c"view", c"View", c"Final\nMatte", 2, 0),
]);

static RANGE_HELP: Shared<[*const c_char; 7]> = Shared([
    c"Lab measures colours as the eye sees them; YUV by brightness and two colour differences; RGB by the channels themselves".as_ptr(),
    c"One corner of the range: on every axis of the space it runs from the lower of the two colours to the higher".as_ptr(),
    c"The other corner of the range".as_ptr(),
    c"How far the range reaches past the two colours on every side".as_ptr(),
    c"How far past the range the matte fades back in".as_ptr(),
    c"Keep only the colours in the range and take out the rest".as_ptr(),
    c"Final: the keyed picture. Matte: kept white, taken out black".as_ptr(),
]);

const RANGE_SHADER: &str = concat!(
    key_glsl_base!(),
    "float crLinear(float c){return c<=.04045?c/12.92:pow((c+.055)/1.055,2.4);}",
    "float crBend(float t){return t>.008856451679?pow(t,1./3.):t/.12841854934+.137931034;}",
    "vec3 crSpace(vec3 c,int space){c=clamp(c,0.,1.);if(space==2)return c;",
    "if(space==1){float y=c.r*.2126+c.g*.7152+c.b*.0722;return vec3(y,(c.b-y)/1.8556,(c.r-y)/1.5748);}",
    "float lr=crLinear(c.r),lg=crLinear(c.g),lb=crLinear(c.b);",
    "float x=(.4124564*lr+.3575761*lg+.1804375*lb)/.95047,yy=.2126729*lr+.7151522*lg+.0721750*lb,",
    "z=(.0193339*lr+.1191920*lg+.9503041*lb)/1.08883;float fx=crBend(x),fy=crBend(yy),fz=crBend(z);",
    "return vec3((116.*fy-16.)/100.,500.*(fx-fy)/200.,200.*(fy-fz)/200.);}",
    "vec4 wavyEffect(vec4 v,vec2 p,vec2 s){int space=clamp(int(floor(values[0]+.5)),0,2);",
    "vec3 a=crSpace(vec3(values[1],values[2],values[3]),space),b=crSpace(vec3(values[5],values[6],values[7]),space);",
    "float widen=clamp(values[9]/100.,0.,1.),fuzz=max(clamp(values[10]/100.,0.,1.),.001);",
    "vec3 lo=min(a,b)-widen,hi=max(a,b)+widen,q=crSpace(v.rgb,space);",
    "vec3 o=max(max(lo-q,q-hi),vec3(0.));float matte=kyRamp(sqrt(o.x*o.x+o.y*o.y+o.z*o.z),0.,fuzz);",
    "if(values[11]>.5)matte=1.-matte;",
    "if(clamp(int(floor(values[12]+.5)),0,1)==1)return vec4(vec3(matte),v.a);",
    "return vec4(v.rgb,v.a*matte);}",
    "\0"
);


// ---- Remove Color Matting ------------------------------------------------------------
// Footage whose edges were blended over a colour -- black, most often, by a
// renderer that premultiplied -- and then handed over as if they had not been
// carries that colour in every part-clear pixel: a dark or light fringe. Each
// such pixel has the background's share, 1 - alpha of it, taken back out, and
// what is left divided by alpha: the colour it had before. Whole and clear
// pixels are left as they are.
const RMT_BACKGROUND: usize = 0;
struct RemoveMatting {
    back: [f32; 3],
}
impl Grade for RemoveMatting {
    fn read(v: &[f32]) -> Self {
        RemoveMatting {
            back: [
                clamp(value(v, RMT_BACKGROUND, 0.0), 0.0, 1.0),
                clamp(value(v, RMT_BACKGROUND + 1, 0.0), 0.0, 1.0),
                clamp(value(v, RMT_BACKGROUND + 2, 0.0), 0.0, 1.0),
            ],
        }
    }
    fn inert(_v: &[f32]) -> bool {
        false
    }
    #[inline(always)]
    fn apply(&self, p: &mut [f32]) {
        for px in p.chunks_exact_mut(4) {
            let a = px[3];
            if a <= 0.0 || a >= 1.0 {
                continue;
            }
            for c in 0..3 {
                px[c] = clamp((px[c] - self.back[c] * (1.0 - a)) / a, 0.0, 1.0);
            }
        }
    }
}
static MATTING_PARAMETERS: Shared<[Parameter; 1]> = Shared([
    color(c"background", c"Background Colour", 0.0, 0.0, 0.0, 1.0),
]);

static MATTING_HELP: Shared<[*const c_char; 1]> = Shared([
    c"The colour the edges were blended over: black for most renders, white for some".as_ptr(),
]);

const MATTING_SHADER: &str = concat!(
    "vec4 wavyEffect(vec4 v,vec2 p,vec2 s){if(v.a<=0.||v.a>=1.)return v;",
    "vec3 back=clamp(vec3(values[0],values[1],values[2]),0.,1.);",
    "return vec4(clamp((v.rgb-back*(1.-v.a))/v.a,0.,1.),v.a);}",
    "\0"
);


// ---- other layers as inputs ----------------------------------------------------------
// Light Wrap, Difference Key, Matte from Layer, Blend with Layer, Displace by
// Layer, Blur by Layer, Gradient Wipe, Texturize, Stereo 3D, Match Colors and
// Grain from Layer each take another layer's picture as an input
// (WFX_SEES_LAYERS): the host draws it into a buffer the size of this layer's
// raster, at the same depth and in the same alpha (Context::layer_picture)
// -- where it lies under this layer in the Main, or stretched over this
// layer's box. None of them runs on the card, which has no other layers.
const SEES_LAYERS: u32 = WFX_SEES_LAYERS;

/// What process() starts with where it asks for other layers: the values, and
/// the host's context read (nought where there is none), the host's own
/// pointer kept by the caller for the calls the context makes.
unsafe fn open<'a>(v: *const f32, n: i32, context: *const Context) -> (&'a [f32], Context) {
    (values(v, n), Context::read(context).unwrap_or_else(|| std::mem::zeroed()))
}
/// The picture of the layer a WFX_LAYER value names, RGBA float, `width` by
/// `height`, into `out`: cleared, and false, for None, a layer that is gone,
/// and a host with no pictures to give.
unsafe fn picture(raw: *const Context, context: &Context, chosen: f32, placed: i32, out: &mut [f32], width: i32, height: i32) -> bool {
    let index = whole(chosen);
    if index >= 0 {
        if let Some(layer_picture) = context.layer_picture {
            if layer_picture(raw, index, placed, out.as_mut_ptr().cast(), (width as usize * 16) as i32) != 0 {
                return true;
            }
        }
    }
    out[..width as usize * height as usize * 4].fill(0.0);
    false
}
/// A row through a box `radius` pixels each way, `N` floats a pixel, the sums
/// in double.
#[inline(always)]
fn box_row<const N: usize>(line: &[f32], out: &mut [f32], radius: usize, inverse: f64) {
    let width = out.len() / N;
    let mut sum = [0.0f64; N];
    for p in line.chunks_exact(N).take(radius) {
        for c in 0..N {
            sum[c] += f64::from(p[c]);
        }
    }
    for (x, o) in out.chunks_exact_mut(N).enumerate() {
        if x + radius < width {
            let p = &line[(x + radius) * N..][..N];
            for c in 0..N {
                sum[c] += f64::from(p[c]);
            }
        }
        if x > radius {
            let p = &line[(x - radius - 1) * N..][..N];
            for c in 0..N {
                sum[c] -= f64::from(p[c]);
            }
        }
        for c in 0..N {
            o[c] = (sum[c] * inverse) as f32;
        }
    }
}
/// A blur reaching `radius` pixels each way three times over -- a box run
/// along the rows and then down the columns, three times, close to a
/// Gaussian -- of `channels` floats a pixel (1 or 4), with nothing (zero)
/// beyond the edges. The sums run in double, so a long row gathers no drift.
fn box_blur(data: Shared32, width: i32, height: i32, channels: usize, radius: i32, context: &Context) {
    if radius < 1 || width < 1 || height < 1 || !matches!(channels, 1 | 4) {
        return;
    }
    let across = width as usize * channels;
    let (reach, rows) = (radius as usize, height as usize);
    let inverse = 1.0 / f64::from(2 * radius + 1);
    for _pass in 0..3 {
        for_rows(context, height, #[inline(always)] |begin, end| {
            let mut line = vec![0.0f32; across];
            for y in begin..end {
                // SAFETY: row y of the data, this worker's alone.
                let r = unsafe { std::slice::from_raw_parts_mut(data.at(y as usize * across), across) };
                line.copy_from_slice(r);
                if channels == 4 {
                    box_row::<4>(&line, r, reach, inverse);
                } else {
                    box_row::<1>(&line, r, reach, inverse);
                }
            }
        });
        // Down the columns, WIDE floats of a row at a time, those columns as
        // they were set down one row under the other, close together.
        const WIDE: usize = 64;
        for_rows(context, across.div_ceil(WIDE) as i32, #[inline(always)] |begin, end| {
            let mut strip = vec![[0.0f32; WIDE]; rows];
            for b in begin..end {
                let first = b as usize * WIDE;
                let count = min(WIDE, across - first);
                // SAFETY: these columns of the data, this worker's alone.
                let part = |y: usize| unsafe { std::slice::from_raw_parts_mut(data.at(y * across + first), count) };
                for (y, kept) in strip.iter_mut().enumerate() {
                    kept[..count].copy_from_slice(part(y));
                }
                let mut sum = [0.0f64; WIDE];
                for kept in strip.iter().take(reach) {
                    for i in 0..WIDE {
                        sum[i] += f64::from(kept[i]);
                    }
                }
                for y in 0..rows {
                    if let Some(kept) = strip.get(y + reach) {
                        for i in 0..WIDE {
                            sum[i] += f64::from(kept[i]);
                        }
                    }
                    if y > reach {
                        let kept = &strip[y - reach - 1];
                        for i in 0..WIDE {
                            sum[i] -= f64::from(kept[i]);
                        }
                    }
                    for (o, s) in part(y).iter_mut().zip(&sum) {
                        *o = (*s * inverse) as f32;
                    }
                }
            }
        });
    }
}
/// A slider's pixels as a reach, rounded up to a step of 8 so dragging it does
/// not resize the raster each time.
fn coarse_reach(pixels: f32, scale: f64) -> f64 {
    (f64::from(pixels).abs() / 8.0).ceil() * 8.0 * scale
}
fn context_scale(context: &Context) -> f64 {
    if context.scale > 0.0 {
        context.scale
    } else {
        1.0
    }
}

// ---- Light Wrap ----------------------------------------------------------------------
// A subject keyed onto a new background still looks cut out: the light of
// what is behind it never reaches round its edges, as it would with the
// subject really standing there. This lays that light -- the layer behind,
// softened over Wrap Width -- just inside the subject's edges, fading
// inward: by Screen, by Add, or over them; Wrap Only gives the light alone,
// to lay on by a blend mode of one's own. Premultiplied, as anything mixing
// pixels is.
const LW_LAYER: usize = 0;
const LW_WIDTH: usize = 1;
const LW_INTENSITY: usize = 2;
const LW_BLEND: usize = 3;
const LW_ONLY: usize = 4;
fn light_wrap_is_inert(v: &[f32]) -> bool {
    whole(value(v, LW_LAYER, -1.0)) < 0 || !(value(v, LW_WIDTH, 20.0) > 0.0) || !(value(v, LW_INTENSITY, 100.0) > 0.0)
}
unsafe extern "C" fn light_wrap_inert(v: *const f32, n: i32) -> i32 {
    i32::from(light_wrap_is_inert(values(v, n)))
}
unsafe extern "C" fn light_wrap_reach(v: *const f32, n: i32, scale: f64) -> f64 {
    let v = values(v, n);
    if light_wrap_is_inert(v) {
        0.0
    } else {
        coarse_reach(clamp(value(v, LW_WIDTH, 20.0), 0.0, 400.0), scale)
    }
}
unsafe extern "C" fn light_wrap_process(
    pixels: *mut c_void,
    width: i32,
    height: i32,
    stride: i32,
    v: *const f32,
    n: i32,
    context: *const Context,
) -> i32 {
    let raw = context;
    let (v, context) = open(v, n, context);
    if light_wrap_is_inert(v) || width < 1 || height < 1 {
        return 0;
    }
    let (w, h) = (width as usize, height as usize);
    let count = w * h;
    let mut back = Scratch::new(count * 4);
    let mut cover = Scratch::new(count);
    let back_data = Shared32(back.as_mut_ptr());
    let cover_data = Shared32(cover.as_mut_ptr());
    if !picture(raw, &context, value(v, LW_LAYER, -1.0), 0, std::slice::from_raw_parts_mut(back_data.0, count * 4), width, height) {
        return 0;
    }
    let rows = Pixels::new(pixels, stride);
    for y in 0..height {
        let p = rows.floats(y, w * 4);
        let a = std::slice::from_raw_parts_mut(cover_data.at(y as usize * w), w);
        for x in 0..w {
            a[x] = clamp(p[x * 4 + 3], 0.0, 1.0);
        }
    }
    let reach = clamp(f64::from(value(v, LW_WIDTH, 20.0)), 0.0, 400.0) * context_scale(&context);
    let radius = max(1, lround_f64(reach / 3.0));
    box_blur(cover_data, width, height, 1, radius, &context);
    box_blur(back_data, width, height, 4, radius, &context);
    let k = clamp(value(v, LW_INTENSITY, 100.0), 0.0, 400.0) / 100.0;
    let blend = clamp(whole(value(v, LW_BLEND, 0.0)), 0, 2);
    let only = value(v, LW_ONLY, 0.0) >= 0.5;
    for_rows(&context, height, #[inline(always)] |begin, end| {
        for y in begin..end {
            // SAFETY: row y of the picture, this worker's alone; the planes are only read.
            let p = unsafe { rows.floats(y, w * 4) };
            let b = unsafe { std::slice::from_raw_parts(back_data.at(y as usize * w * 4), w * 4) };
            let a = unsafe { std::slice::from_raw_parts(cover_data.at(y as usize * w), w) };
            for x in 0..w {
                let (p, b) = (&mut p[x * 4..x * 4 + 4], &b[x * 4..x * 4 + 4]);
                let alpha = clamp(p[3], 0.0, 1.0);
                // Strongest right at the edge (half covered, once softened), gone a
                // width inside it.
                let m = k * clamp(2.0 * (1.0 - a[x]), 0.0, 1.0);
                let over = min(m, 1.0);
                if only {
                    for c in 0..3 {
                        p[c] = alpha * over * b[c];
                    }
                    p[3] = alpha * over * clamp(b[3], 0.0, 1.0);
                    continue;
                }
                if alpha <= 0.0 || m <= 0.0 {
                    continue;
                }
                for c in 0..3 {
                    if blend == 0 {
                        p[c] += min(m * b[c], 1.0) * (alpha - p[c]);
                    } else if blend == 1 {
                        p[c] += alpha * m * b[c];
                    } else {
                        p[c] = p[c] * (1.0 - over * b[3]) + alpha * over * b[c];
                    }
                }
            }
        }
    });
    0
}
static LIGHT_WRAP_PARAMETERS: Shared<[Parameter; 5]> = Shared([
    layer(c"background", c"Background Layer", None),
    number(c"width", c"Wrap Width", 0.0, 400.0, 20.0, 1.0, Some(c" px"), None),
    number(c"intensity", c"Intensity", 0.0, 400.0, 100.0, 1.0, Some(c" %"), None),
    choice(c"blend", c"Blend", c"Screen\nAdd\nNormal", 3, 0),
    toggle(c"wrapOnly", c"Wrap Only", false, None),
]);

static LIGHT_WRAP_HELP: Shared<[*const c_char; 5]> = Shared([
    c"The layer whose light reaches round this one's edges: what stands behind it".as_ptr(),
    c"How far in from the edges the light reaches".as_ptr(),
    c"How strong the light is; above 100 % brighter still".as_ptr(),
    c"How the light goes on: Screen brightens gently, Add brighter still, Normal lays the background's colour over the edges".as_ptr(),
    c"The light alone, without this layer's own picture: to lay over it by a blend mode of your own".as_ptr(),
]);


// ---- Difference Key ------------------------------------------------------------------
// A shot of the set with nobody in it -- a clean plate -- beside the same shot
// with the subject: wherever the two agree it is set and nothing else, and is
// taken out. Tolerance is how far apart two colours may be and still count as
// the same, Softness how gradually the picture comes back above that. Where
// the plate has no picture everything is kept. Straight colour, so the
// colours compared are the colours seen.
const DK_LAYER: usize = 0;
const DK_PLACED: usize = 1;
const DK_TOLERANCE: usize = 2;
const DK_SOFTNESS: usize = 3;
const DK_VIEW: usize = 4;
unsafe extern "C" fn difference_key_inert(v: *const f32, n: i32) -> i32 {
    i32::from(whole(value(values(v, n), DK_LAYER, -1.0)) < 0)
}
unsafe extern "C" fn difference_key_process(
    pixels: *mut c_void,
    width: i32,
    height: i32,
    stride: i32,
    v: *const f32,
    n: i32,
    context: *const Context,
) -> i32 {
    let raw = context;
    let (v, context) = open(v, n, context);
    if difference_key_inert(v.as_ptr(), n) != 0 || width < 1 || height < 1 {
        return 0;
    }
    let (w, h) = (width as usize, height as usize);
    let mut plate = Scratch::new(w * h * 4);
    let plate_data = Shared32(plate.as_mut_ptr());
    let placed = clamp(whole(value(v, DK_PLACED, 0.0)), 0, 1);
    if !picture(raw, &context, value(v, DK_LAYER, -1.0), placed, std::slice::from_raw_parts_mut(plate_data.0, w * h * 4), width, height) {
        return 0;
    }
    let tolerance = percent(v, DK_TOLERANCE, 10.0, 0.0, 1.0);
    let softness = max(percent(v, DK_SOFTNESS, 10.0, 0.0, 1.0), NARROWEST);
    let matte = whole(value(v, DK_VIEW, 0.0)) == 1;
    let rows = Pixels::new(pixels, stride);
    for_rows(&context, height, #[inline(always)] |begin, end| {
        for y in begin..end {
            // SAFETY: row y of the picture, this worker's alone; the plate is only read.
            let p = unsafe { rows.floats(y, w * 4) };
            let q = unsafe { std::slice::from_raw_parts(plate_data.at(y as usize * w * 4), w * 4) };
            for x in 0..w {
                let (p, q) = (&mut p[x * 4..x * 4 + 4], &q[x * 4..x * 4 + 4]);
                let mut apart = 0.0f32;
                for c in 0..3 {
                    apart = max(apart, (p[c] - q[c]).abs());
                }
                let there = clamp(q[3], 0.0, 1.0);
                apart = there * apart + (1.0 - there);
                let alpha = clamp(p[3], 0.0, 1.0) * ramp(apart, tolerance, softness);
                if matte {
                    p[0] = alpha;
                    p[1] = alpha;
                    p[2] = alpha;
                    p[3] = 1.0;
                } else {
                    p[3] = alpha;
                }
            }
        }
    });
    0
}
static DIFFERENCE_PARAMETERS: Shared<[Parameter; 5]> = Shared([
    layer(c"plate", c"Clean Plate", None),
    choice(c"placed", c"Plate Placement", c"As in the Main\nStretched to Fit", 2, 0),
    number(c"tolerance", c"Tolerance", 0.0, 100.0, 10.0, 0.1, Some(c" %"), None),
    number(c"softness", c"Softness", 0.0, 100.0, 10.0, 0.1, Some(c" %"), None),
    choice(c"view", c"View", c"Final Result\nMatte", 2, 0),
]);

static DIFFERENCE_HELP: Shared<[*const c_char; 5]> = Shared([
    c"A layer of the same shot with nobody in it: whatever matches it is taken out".as_ptr(),
    c"Where the plate is laid: as it is in the Main, or stretched over this layer".as_ptr(),
    c"How far apart two colours may be and still count as the same".as_ptr(),
    c"How gradually the picture comes back in above Tolerance".as_ptr(),
    c"The keyed picture, or the matte it makes: white kept, black taken out".as_ptr(),
]);


// ---- Matte from Layer ----------------------------------------------------------------
// Another layer's picture as this one's matte: its alpha, its brightness or
// one of its colours, turned over or not, laid over this layer's own alpha
// or put in its place. Where that layer has no picture it gives no matte
// (all of one, turned over). Straight colour, so a colour read is the
// colour seen.
const ML_LAYER: usize = 0;
const ML_PLACED: usize = 1;
const ML_USE: usize = 2;
const ML_INVERT: usize = 3;
const ML_KEEP_OWN: usize = 4;
unsafe extern "C" fn matte_from_layer_inert(v: *const f32, n: i32) -> i32 {
    i32::from(whole(value(values(v, n), ML_LAYER, -1.0)) < 0)
}
unsafe extern "C" fn matte_from_layer_process(
    pixels: *mut c_void,
    width: i32,
    height: i32,
    stride: i32,
    v: *const f32,
    n: i32,
    context: *const Context,
) -> i32 {
    let raw = context;
    let (v, context) = open(v, n, context);
    if matte_from_layer_inert(v.as_ptr(), n) != 0 || width < 1 || height < 1 {
        return 0;
    }
    let (w, h) = (width as usize, height as usize);
    let mut source = Scratch::new(w * h * 4);
    let source_data = Shared32(source.as_mut_ptr());
    let placed = clamp(whole(value(v, ML_PLACED, 0.0)), 0, 1);
    if !picture(raw, &context, value(v, ML_LAYER, -1.0), placed, std::slice::from_raw_parts_mut(source_data.0, w * h * 4), width, height) {
        return 0;
    }
    let using = clamp(whole(value(v, ML_USE, 0.0)), 0, 4);
    let invert = value(v, ML_INVERT, 0.0) >= 0.5;
    let keep_own = value(v, ML_KEEP_OWN, 1.0) >= 0.5;
    let rows = Pixels::new(pixels, stride);
    for_rows(&context, height, #[inline(always)] |begin, end| {
        for y in begin..end {
            // SAFETY: row y of the picture, this worker's alone; the source is only read.
            let p = unsafe { rows.floats(y, w * 4) };
            let q = unsafe { std::slice::from_raw_parts(source_data.at(y as usize * w * 4), w * 4) };
            for x in 0..w {
                let (p, q) = (&mut p[x * 4..x * 4 + 4], &q[x * 4..x * 4 + 4]);
                let a = clamp(q[3], 0.0, 1.0);
                let mut m = if using == 0 {
                    a
                } else if using == 1 {
                    luma_of(q) * a
                } else {
                    q[(using - 2) as usize] * a
                };
                m = clamp(m, 0.0, 1.0);
                if invert {
                    m = 1.0 - m;
                }
                p[3] = if keep_own { clamp(p[3], 0.0, 1.0) * m } else { m };
            }
        }
    });
    0
}
static MATTE_PARAMETERS: Shared<[Parameter; 5]> = Shared([
    layer(c"source", c"Matte Layer", None),
    choice(c"placed", c"Placement", c"As in the Main\nStretched to Fit", 2, 0),
    choice(c"use", c"Use", c"Alpha\nLuminance\nRed\nGreen\nBlue", 5, 0),
    toggle(c"invert", c"Invert", false, None),
    toggle(c"keepOwn", c"Keep Own Alpha", true, None),
]);

static MATTE_HELP: Shared<[*const c_char; 5]> = Shared([
    c"The layer whose picture becomes this one's matte".as_ptr(),
    c"Where that layer is laid: as it is in the Main, or stretched over this layer".as_ptr(),
    c"What of it makes the matte: how solid it is, how bright, or one of its colours".as_ptr(),
    c"Keep where the matte is clear instead of where it is solid".as_ptr(),
    c"Lay the matte over this layer's own alpha; off, the matte takes its place".as_ptr(),
]);


// ---- Blend with Layer ----------------------------------------------------------------
// Another layer mixed into this one: a crossfade between the two, the lighter
// or the darker of each colour, this layer's brightness in the other's
// colour, or the two multiplied -- by Blend, from none of it to all of it.
// Where the other layer has no picture only the crossfade changes anything:
// it fades this layer out there. Straight colour.
const BL_LAYER: usize = 0;
const BL_PLACED: usize = 1;
const BL_MODE: usize = 2;
const BL_AMOUNT: usize = 3;
/// `c` given the brightness `light`, its hue and saturation kept as far as they
/// fit in 0..1: what a Colour blend mode does.
fn with_light(c: &mut [f32; 3], light: f32) {
    let d = light - luma_of(c);
    for k in 0..3 {
        c[k] += d;
    }
    let l = luma_of(c);
    let lo = min(c[0], min(c[1], c[2]));
    let hi = max(c[0], max(c[1], c[2]));
    if lo < 0.0 && l - lo > 1e-6 {
        for k in 0..3 {
            c[k] = l + (c[k] - l) * l / (l - lo);
        }
    }
    if hi > 1.0 && hi - l > 1e-6 {
        for k in 0..3 {
            c[k] = l + (c[k] - l) * (1.0 - l) / (hi - l);
        }
    }
}
unsafe extern "C" fn blend_with_layer_inert(v: *const f32, n: i32) -> i32 {
    let v = values(v, n);
    i32::from(whole(value(v, BL_LAYER, -1.0)) < 0 || !(value(v, BL_AMOUNT, 50.0) > 0.0))
}
unsafe extern "C" fn blend_with_layer_process(
    pixels: *mut c_void,
    width: i32,
    height: i32,
    stride: i32,
    v: *const f32,
    n: i32,
    context: *const Context,
) -> i32 {
    let raw = context;
    let (v, context) = open(v, n, context);
    if blend_with_layer_inert(v.as_ptr(), n) != 0 || width < 1 || height < 1 {
        return 0;
    }
    let (w, h) = (width as usize, height as usize);
    let mut other = Scratch::new(w * h * 4);
    let other_data = Shared32(other.as_mut_ptr());
    let placed = clamp(whole(value(v, BL_PLACED, 0.0)), 0, 1);
    if !picture(raw, &context, value(v, BL_LAYER, -1.0), placed, std::slice::from_raw_parts_mut(other_data.0, w * h * 4), width, height) {
        return 0;
    }
    let mode = clamp(whole(value(v, BL_MODE, 0.0)), 0, 4);
    let t = percent(v, BL_AMOUNT, 50.0, 0.0, 1.0);
    let rows = Pixels::new(pixels, stride);
    for_rows(&context, height, #[inline(always)] |begin, end| {
        for y in begin..end {
            // SAFETY: row y of the picture, this worker's alone; the other layer is only read.
            let p = unsafe { rows.floats(y, w * 4) };
            let q = unsafe { std::slice::from_raw_parts(other_data.at(y as usize * w * 4), w * 4) };
            for x in 0..w {
                let (p, q) = (&mut p[x * 4..x * 4 + 4], &q[x * 4..x * 4 + 4]);
                let a = clamp(p[3], 0.0, 1.0);
                let b = clamp(q[3], 0.0, 1.0);
                if mode == 0 {
                    let out = a * (1.0 - t) + b * t;
                    for c in 0..3 {
                        p[c] = if out > 0.0 { (p[c] * a * (1.0 - t) + q[c] * b * t) / out } else { 0.0 };
                    }
                    p[3] = out;
                    continue;
                }
                let k = t * b;
                if k <= 0.0 || a <= 0.0 {
                    continue;
                }
                let mut mixed = [p[0], p[1], p[2]];
                if mode == 1 {
                    for c in 0..3 {
                        mixed[c] = max(p[c], q[c]);
                    }
                } else if mode == 2 {
                    for c in 0..3 {
                        mixed[c] = min(p[c], q[c]);
                    }
                } else if mode == 3 {
                    for c in 0..3 {
                        mixed[c] = q[c];
                    }
                    with_light(&mut mixed, luma_of(p));
                } else {
                    for c in 0..3 {
                        mixed[c] = p[c] * q[c];
                    }
                }
                for c in 0..3 {
                    p[c] += (mixed[c] - p[c]) * k;
                }
            }
        }
    });
    0
}
static BLEND_PARAMETERS: Shared<[Parameter; 4]> = Shared([
    layer(c"other", c"Other Layer", None),
    choice(c"placed", c"Placement", c"As in the Main\nStretched to Fit", 2, 0),
    choice(c"mode", c"Mode", c"Crossfade\nLighten Only\nDarken Only\nColour Only\nMultiply", 5, 0),
    number(c"amount", c"Blend", 0.0, 100.0, 50.0, 1.0, Some(c" %"), None),
]);

static BLEND_HELP: Shared<[*const c_char; 4]> = Shared([
    c"The layer mixed into this one".as_ptr(),
    c"Where that layer is laid: as it is in the Main, or stretched over this layer".as_ptr(),
    c"Crossfade between the two, keep the lighter or the darker of each colour, this layer's brightness in the other's colour, or the two multiplied".as_ptr(),
    c"How much of the mix: 0 % this layer as it is, 100 % all of it".as_ptr(),
]);


// ---- Displace by Layer ---------------------------------------------------------------
// This layer's pixels pushed about by another layer's picture: where the map
// is brighter than middle grey in the channel chosen for a direction they
// move right (or down) by up to Amount pixels, where darker left (or up); the
// other way for an Amount below 0. Where the map has no picture nothing
// moves. A pixel pulled from beyond the layer's box comes in transparent, as
// the box's edge, or from its far side. Premultiplied, as anything moving
// pixels is.
const DL_LAYER: usize = 0;
const DL_PLACED: usize = 1;
const DL_HORIZONTAL: usize = 2;
const DL_HORIZONTAL_AMOUNT: usize = 3;
const DL_VERTICAL: usize = 4;
const DL_VERTICAL_AMOUNT: usize = 5;
const DL_EDGES: usize = 6;
fn displace_by_layer_is_inert(v: &[f32]) -> bool {
    let across = whole(value(v, DL_HORIZONTAL, 0.0)) < 5 && value(v, DL_HORIZONTAL_AMOUNT, 20.0) != 0.0;
    let down = whole(value(v, DL_VERTICAL, 1.0)) < 5 && value(v, DL_VERTICAL_AMOUNT, 20.0) != 0.0;
    whole(value(v, DL_LAYER, -1.0)) < 0 || !(across || down)
}
unsafe extern "C" fn displace_by_layer_inert(v: *const f32, n: i32) -> i32 {
    i32::from(displace_by_layer_is_inert(values(v, n)))
}
unsafe extern "C" fn displace_by_layer_reach(v: *const f32, n: i32, scale: f64) -> f64 {
    let v = values(v, n);
    if displace_by_layer_is_inert(v) {
        return 0.0;
    }
    let h = clamp(value(v, DL_HORIZONTAL_AMOUNT, 20.0), -1000.0, 1000.0);
    let w = clamp(value(v, DL_VERTICAL_AMOUNT, 20.0), -1000.0, 1000.0);
    coarse_reach(max(h.abs(), w.abs()), scale)
}
/// What a map pixel (premultiplied) says for a direction: 0..1, middle grey
/// (and no picture) 0.5 for the colours.
fn map_reading(q: &[f32], channel: i32) -> f32 {
    let a = clamp(q[3], 0.0, 1.0);
    if channel == 3 {
        return a;
    }
    let c = if channel == 4 { luma_of(q) } else { q[channel as usize] };
    c + 0.5 * (1.0 - a)
}
unsafe extern "C" fn displace_by_layer_process(
    pixels: *mut c_void,
    width: i32,
    height: i32,
    stride: i32,
    v: *const f32,
    n: i32,
    context: *const Context,
) -> i32 {
    let raw = context;
    let (v, context) = open(v, n, context);
    if displace_by_layer_is_inert(v) || width < 1 || height < 1 {
        return 0;
    }
    let (w, h) = (width as usize, height as usize);
    let count = w * h;
    let mut map = Scratch::new(count * 4);
    let mut copy = Scratch::new(count * 4);
    let map_data = Shared32(map.as_mut_ptr());
    let copy_data = Shared32(copy.as_mut_ptr());
    let placed = clamp(whole(value(v, DL_PLACED, 1.0)), 0, 1);
    if !picture(raw, &context, value(v, DL_LAYER, -1.0), placed, std::slice::from_raw_parts_mut(map_data.0, count * 4), width, height) {
        return 0;
    }
    let rows = Pixels::new(pixels, stride);
    for y in 0..height {
        let p = rows.floats(y, w * 4);
        std::slice::from_raw_parts_mut(copy_data.at(y as usize * w * 4), w * 4).copy_from_slice(p);
    }
    let scale = context_scale(&context);
    let across = clamp(whole(value(v, DL_HORIZONTAL, 0.0)), 0, 5);
    let down = clamp(whole(value(v, DL_VERTICAL, 1.0)), 0, 5);
    let shift_x = (clamp(f64::from(value(v, DL_HORIZONTAL_AMOUNT, 20.0)), -1000.0, 1000.0) * scale * 2.0) as f32;
    let shift_y = (clamp(f64::from(value(v, DL_VERTICAL_AMOUNT, 20.0)), -1000.0, 1000.0) * scale * 2.0) as f32;
    let edges = clamp(whole(value(v, DL_EDGES, 0.0)), 0, 2);
    // The layer's box in raster pixels: what Repeat and Wrap Around keep to.
    let (mut left, mut top, mut right, mut bottom) = (0, 0, width, height);
    if context.box_width > 0.0 && context.box_height > 0.0 {
        left = clamp(trunc_f64_i32((context.box_x + 0.5).floor()), 0, width);
        top = clamp(trunc_f64_i32((context.box_y + 0.5).floor()), 0, height);
        right = clamp(trunc_f64_i32((context.box_x + context.box_width + 0.5).floor()), left, width);
        bottom = clamp(trunc_f64_i32((context.box_y + context.box_height + 0.5).floor()), top, height);
        if right <= left || bottom <= top {
            left = 0;
            top = 0;
            right = width;
            bottom = height;
        }
    }
    let source = std::slice::from_raw_parts(copy_data.0 as *const f32, count * 4);
    let at = |mut x: i32, mut y: i32, inside: bool, out: &mut [f32; 4]| {
        if inside && edges == 1 {
            x = clamp(x, left, right - 1);
            y = clamp(y, top, bottom - 1);
        } else if inside && edges == 2 {
            let bw = right - left;
            let bh = bottom - top;
            x = left + ((x - left) % bw + bw) % bw;
            y = top + ((y - top) % bh + bh) % bh;
        }
        if x < 0 || y < 0 || x >= width || y >= height {
            *out = [0.0; 4];
            return;
        }
        let s = &source[(y as usize * w + x as usize) * 4..][..4];
        out.copy_from_slice(s);
    };
    for_rows(&context, height, #[inline(always)] |begin, end| {
        for y in begin..end {
            // SAFETY: row y of the picture, this worker's alone; the map is only read.
            let p = unsafe { rows.floats(y, w * 4) };
            let q = unsafe { std::slice::from_raw_parts(map_data.at(y as usize * w * 4), w * 4) };
            for x in 0..width {
                let (p, q) = (&mut p[x as usize * 4..x as usize * 4 + 4], &q[x as usize * 4..x as usize * 4 + 4]);
                let dx = if across < 5 { (map_reading(q, across) - 0.5) * shift_x } else { 0.0 };
                let dy = if down < 5 { (map_reading(q, down) - 0.5) * shift_y } else { 0.0 };
                if dx == 0.0 && dy == 0.0 {
                    continue;
                }
                let inside = x >= left && x < right && y >= top && y < bottom;
                let fx = x as f32 - dx;
                let fy = y as f32 - dy;
                let x0f = fx.floor();
                let y0f = fy.floor();
                let tx = fx - x0f;
                let ty = fy - y0f;
                let x0 = trunc_i32(x0f);
                let y0 = trunc_i32(y0f);
                let (mut c00, mut c10, mut c01, mut c11) = ([0.0f32; 4], [0.0f32; 4], [0.0f32; 4], [0.0f32; 4]);
                at(x0, y0, inside, &mut c00);
                at(x0 + 1, y0, inside, &mut c10);
                at(x0, y0 + 1, inside, &mut c01);
                at(x0 + 1, y0 + 1, inside, &mut c11);
                for c in 0..4 {
                    let upper = c00[c] + (c10[c] - c00[c]) * tx;
                    let lower = c01[c] + (c11[c] - c01[c]) * tx;
                    p[c] = upper + (lower - upper) * ty;
                }
            }
        }
    });
    0
}
static DISPLACE_PARAMETERS: Shared<[Parameter; 7]> = Shared([
    layer(c"map", c"Map Layer", None),
    choice(c"placed", c"Map Placement", c"As in the Main\nStretched to Fit", 2, 1),
    choice(c"horizontal", c"Horizontal From", c"Red\nGreen\nBlue\nAlpha\nLuminance\nOff", 6, 0),
    number(c"horizontalAmount", c"Horizontal Amount", -1000.0, 1000.0, 20.0, 1.0, Some(c" px"), None),
    choice(c"vertical", c"Vertical From", c"Red\nGreen\nBlue\nAlpha\nLuminance\nOff", 6, 1),
    number(c"verticalAmount", c"Vertical Amount", -1000.0, 1000.0, 20.0, 1.0, Some(c" px"), None),
    choice(c"edges", c"Edges", c"Transparent\nRepeat Edge Pixels\nWrap Around", 3, 0),
]);

static DISPLACE_HELP: Shared<[*const c_char; 7]> = Shared([
    c"The layer whose picture pushes this one's pixels about".as_ptr(),
    c"Where the map is laid: as it is in the Main, or stretched over this layer".as_ptr(),
    c"What of the map moves pixels sideways: brighter than middle grey right, darker left".as_ptr(),
    c"The furthest a pixel moves sideways; below 0 the other way".as_ptr(),
    c"What of the map moves pixels up and down: brighter than middle grey down, darker up".as_ptr(),
    c"The furthest a pixel moves up or down; below 0 the other way".as_ptr(),
    c"What comes in where a pixel is pulled from beyond the layer: nothing, its edge, or its far side".as_ptr(),
]);


// ---- Blur by Layer -------------------------------------------------------------------
// This layer blurred more where another layer's picture is brighter (or more
// solid): its white gives Maximum Blur, its black none -- the other way round
// with Invert Map. Where the map has no picture nothing is blurred. Five
// blurs from none to the most, made one at a time; each pixel takes the two
// either side of how much it is to have. Premultiplied, as anything mixing
// pixels is.
const BB_LAYER: usize = 0;
const BB_PLACED: usize = 1;
const BB_MAXIMUM: usize = 2;
const BB_USE: usize = 3;
const BB_INVERT: usize = 4;
fn blur_by_layer_is_inert(v: &[f32]) -> bool {
    whole(value(v, BB_LAYER, -1.0)) < 0 || !(value(v, BB_MAXIMUM, 20.0) > 0.0)
}
unsafe extern "C" fn blur_by_layer_inert(v: *const f32, n: i32) -> i32 {
    i32::from(blur_by_layer_is_inert(values(v, n)))
}
unsafe extern "C" fn blur_by_layer_reach(v: *const f32, n: i32, scale: f64) -> f64 {
    let v = values(v, n);
    if blur_by_layer_is_inert(v) {
        0.0
    } else {
        coarse_reach(clamp(value(v, BB_MAXIMUM, 20.0), 0.0, 400.0), scale)
    }
}
unsafe extern "C" fn blur_by_layer_process(
    pixels: *mut c_void,
    width: i32,
    height: i32,
    stride: i32,
    v: *const f32,
    n: i32,
    context: *const Context,
) -> i32 {
    let raw = context;
    let (v, context) = open(v, n, context);
    if blur_by_layer_is_inert(v) || width < 1 || height < 1 {
        return 0;
    }
    let (w, h) = (width as usize, height as usize);
    let count = w * h;
    let mut amount = Scratch::new(count);
    let mut original = Scratch::new(count * 4);
    let mut level = Scratch::new(count * 4);
    let amount_data = Shared32(amount.as_mut_ptr());
    let original_data = Shared32(original.as_mut_ptr());
    let level_data = Shared32(level.as_mut_ptr());
    // Which of the five some pixel has a part of, a bit each.
    let wanted = std::sync::atomic::AtomicU32::new(0);
    {
        let mut map = Scratch::new(count * 4);
        let map_data = Shared32(map.as_mut_ptr());
        let placed = clamp(whole(value(v, BB_PLACED, 1.0)), 0, 1);
        if !picture(raw, &context, value(v, BB_LAYER, -1.0), placed, std::slice::from_raw_parts_mut(map_data.0, count * 4), width, height) {
            return 0;
        }
        let alpha = whole(value(v, BB_USE, 0.0)) == 1;
        let invert = value(v, BB_INVERT, 0.0) >= 0.5;
        for_rows(&context, height, #[inline(always)] |begin, end| {
            let mut has = 0;
            for i in begin as usize * w..end as usize * w {
                // SAFETY: this worker's rows of the amounts; the map is only read.
                let q = unsafe { std::slice::from_raw_parts(map_data.at(i * 4), 4) };
                let u = clamp(if alpha { q[3] } else { luma_of(q) }, 0.0, 1.0);
                let amount = (if invert { 1.0 - u } else { u }) * 4.0;
                unsafe { *amount_data.at(i) = amount };
                let below = amount as u32;
                has |= 1 << below | u32::from(amount > below as f32) << (below + 1);
            }
            wanted.fetch_or(has, std::sync::atomic::Ordering::Relaxed);
        });
    }
    // Level 0, the layer as it is, weighed in where it is wanted.
    let rows = Pixels::new(pixels, stride);
    for_rows(&context, height, #[inline(always)] |begin, end| {
        for y in begin..end {
            // SAFETY: row y of the picture and of its copy, this worker's
            // alone; the amounts are only read.
            let p = unsafe { rows.floats(y, w * 4) };
            let o = unsafe { std::slice::from_raw_parts_mut(original_data.at(y as usize * w * 4), w * 4) };
            let u = unsafe { std::slice::from_raw_parts(amount_data.at(y as usize * w), w) };
            o.copy_from_slice(p);
            for x in 0..w {
                let k = max(0.0, 1.0 - u[x]);
                for c in 0..4 {
                    p[x * 4 + c] = o[x * 4 + c] * k;
                }
            }
        }
    });
    let wanted = wanted.into_inner();
    let most = clamp(f64::from(value(v, BB_MAXIMUM, 20.0)), 0.0, 400.0) * context_scale(&context);
    for k in 1..=4i32 {
        // (One no pixel has any of is not made.)
        if wanted & 1 << k == 0 {
            continue;
        }
        for_rows(&context, height, #[inline(always)] |begin, end| {
            let (first, floats) = (begin as usize * w * 4, (end - begin) as usize * w * 4);
            // SAFETY: this worker's rows of the level; the layer's copy is only read.
            unsafe { std::ptr::copy_nonoverlapping(original_data.at(first), level_data.at(first), floats) };
        });
        box_blur(level_data, width, height, 4, lround_f64(most * f64::from(k) / 4.0 / 3.0), &context);
        for_rows(&context, height, #[inline(always)] |begin, end| {
            for y in begin..end {
                // SAFETY: row y of the picture, this worker's alone; the planes are only read.
                let p = unsafe { rows.floats(y, w * 4) };
                let b = unsafe { std::slice::from_raw_parts(level_data.at(y as usize * w * 4), w * 4) };
                let u = unsafe { std::slice::from_raw_parts(amount_data.at(y as usize * w), w) };
                for x in 0..w {
                    let weight = max(0.0, 1.0 - (u[x] - k as f32).abs());
                    if weight <= 0.0 {
                        continue;
                    }
                    for c in 0..4 {
                        p[x * 4 + c] += b[x * 4 + c] * weight;
                    }
                }
            }
        });
    }
    0
}
static BLURBY_PARAMETERS: Shared<[Parameter; 5]> = Shared([
    layer(c"map", c"Blur Layer", None),
    choice(c"placed", c"Placement", c"As in the Main\nStretched to Fit", 2, 1),
    number(c"maximum", c"Maximum Blur", 0.0, 400.0, 20.0, 0.5, Some(c" px"), None),
    choice(c"use", c"Use", c"Luminance\nAlpha", 2, 0),
    toggle(c"invert", c"Invert Map", false, None),
]);

static BLURBY_HELP: Shared<[*const c_char; 5]> = Shared([
    c"The layer whose picture says how much each part of this one is blurred".as_ptr(),
    c"Where that layer is laid: as it is in the Main, or stretched over this layer".as_ptr(),
    c"How far the map's white blurs; its black blurs nothing".as_ptr(),
    c"Read the map's brightness, or how solid it is".as_ptr(),
    c"Blur where the map is dark instead of where it is light".as_ptr(),
]);


// ---- Gradient Wipe -------------------------------------------------------------------
// A transition led by another layer's picture: as Completion rises, this
// layer goes first where that picture is darkest and last where it is
// brightest (the other way with Invert Gradient), Softness wide. Any picture
// makes a wipe of its own -- a gradient, a texture, a shape, a video.
// Straight colour: only alpha changes.
const GW_LAYER: usize = 0;
const GW_PLACED: usize = 1;
const GW_COMPLETION: usize = 2;
const GW_SOFTNESS: usize = 3;
const GW_INVERT: usize = 4;
unsafe extern "C" fn gradient_wipe_inert(v: *const f32, n: i32) -> i32 {
    let v = values(v, n);
    i32::from(whole(value(v, GW_LAYER, -1.0)) < 0 || !(value(v, GW_COMPLETION, 0.0) > 0.0))
}
unsafe extern "C" fn gradient_wipe_process(
    pixels: *mut c_void,
    width: i32,
    height: i32,
    stride: i32,
    v: *const f32,
    n: i32,
    context: *const Context,
) -> i32 {
    let raw = context;
    let (v, context) = open(v, n, context);
    if gradient_wipe_inert(v.as_ptr(), n) != 0 || width < 1 || height < 1 {
        return 0;
    }
    let (w, h) = (width as usize, height as usize);
    let mut map = Scratch::new(w * h * 4);
    let map_data = Shared32(map.as_mut_ptr());
    let placed = clamp(whole(value(v, GW_PLACED, 1.0)), 0, 1);
    if !picture(raw, &context, value(v, GW_LAYER, -1.0), placed, std::slice::from_raw_parts_mut(map_data.0, w * h * 4), width, height) {
        return 0;
    }
    let completion = percent(v, GW_COMPLETION, 0.0, 0.0, 1.0);
    let soft = max(percent(v, GW_SOFTNESS, 10.0, 0.0, 1.0), NARROWEST);
    let invert = value(v, GW_INVERT, 0.0) >= 0.5;
    // The edge runs from below the darkest (nothing gone) to past the brightest
    // (all of it gone).
    let edge = completion * (1.0 + soft);
    let rows = Pixels::new(pixels, stride);
    for_rows(&context, height, #[inline(always)] |begin, end| {
        for y in begin..end {
            // SAFETY: row y of the picture, this worker's alone; the map is only read.
            let p = unsafe { rows.floats(y, w * 4) };
            let q = unsafe { std::slice::from_raw_parts(map_data.at(y as usize * w * 4), w * 4) };
            for x in 0..w {
                let (p, q) = (&mut p[x * 4..x * 4 + 4], &q[x * 4..x * 4 + 4]);
                let mut g = clamp(luma_of(q) * clamp(q[3], 0.0, 1.0), 0.0, 1.0);
                if invert {
                    g = 1.0 - g;
                }
                p[3] *= clamp((g - edge + soft) / soft, 0.0, 1.0);
            }
        }
    });
    0
}
static GRADIENT_PARAMETERS: Shared<[Parameter; 5]> = Shared([
    layer(c"gradient", c"Gradient Layer", None),
    choice(c"placed", c"Gradient Placement", c"As in the Main\nStretched to Fit", 2, 1),
    number(c"completion", c"Completion", 0.0, 100.0, 0.0, 0.1, Some(c" %"), None),
    number(c"softness", c"Softness", 0.0, 100.0, 10.0, 0.1, Some(c" %"), None),
    toggle(c"invert", c"Invert Gradient", false, None),
]);

static GRADIENT_HELP: Shared<[*const c_char; 5]> = Shared([
    c"The layer whose picture leads the wipe: its darkest parts go first".as_ptr(),
    c"Where that layer is laid: as it is in the Main, or stretched over this layer".as_ptr(),
    c"How far the wipe has gone: 0 % all of this layer, 100 % none of it".as_ptr(),
    c"How wide the soft edge of the wipe is".as_ptr(),
    c"Go first where the picture is brightest instead".as_ptr(),
]);


// ---- Texturize -----------------------------------------------------------------------
// Another layer's picture pressed into this one like a texture in paper or
// cloth: its brightness read as bumps, lit from Light Direction, lightening
// and darkening this layer's colours by Contrast. Premultiplied: the
// shading stays inside this layer.
const TX_LAYER: usize = 0;
const TX_PLACED: usize = 1;
const TX_LIGHT: usize = 2;
const TX_CONTRAST: usize = 3;
unsafe extern "C" fn texturize_inert(v: *const f32, n: i32) -> i32 {
    let v = values(v, n);
    i32::from(whole(value(v, TX_LAYER, -1.0)) < 0 || !(value(v, TX_CONTRAST, 100.0) > 0.0))
}
unsafe extern "C" fn texturize_process(
    pixels: *mut c_void,
    width: i32,
    height: i32,
    stride: i32,
    v: *const f32,
    n: i32,
    context: *const Context,
) -> i32 {
    let raw = context;
    let (v, context) = open(v, n, context);
    if texturize_inert(v.as_ptr(), n) != 0 || width < 1 || height < 1 {
        return 0;
    }
    let (w, h) = (width as usize, height as usize);
    let count = w * h;
    let mut texture = Scratch::new(count * 4);
    let mut bumps = Scratch::new(count);
    let texture_data = Shared32(texture.as_mut_ptr());
    let bumps_data = Shared32(bumps.as_mut_ptr());
    let placed = clamp(whole(value(v, TX_PLACED, 1.0)), 0, 1);
    if !picture(raw, &context, value(v, TX_LAYER, -1.0), placed, std::slice::from_raw_parts_mut(texture_data.0, count * 4), width, height) {
        return 0;
    }
    for i in 0..count {
        *bumps_data.at(i) = clamp(luma_of(std::slice::from_raw_parts(texture_data.at(i * 4), 4)), 0.0, 1.0);
    }
    let turn = f64::from(value(v, TX_LIGHT, 315.0)) * std::f64::consts::PI / 180.0;
    let lx = turn.sin() as f32;
    let ly = (-turn.cos()) as f32;
    let contrast = clamp(value(v, TX_CONTRAST, 100.0), 0.0, 400.0) / 100.0;
    let b = std::slice::from_raw_parts(bumps_data.0 as *const f32, count);
    let rows = Pixels::new(pixels, stride);
    for_rows(&context, height, #[inline(always)] |begin, end| {
        for y in begin..end {
            // SAFETY: row y of the picture, this worker's alone; the bumps are only read.
            let p = unsafe { rows.floats(y, w * 4) };
            let up = max(0, y - 1) as usize * w;
            let down = min(height - 1, y + 1) as usize * w;
            let here = y as usize * w;
            for x in 0..width {
                let p = &mut p[x as usize * 4..x as usize * 4 + 4];
                let a = clamp(p[3], 0.0, 1.0);
                if a <= 0.0 {
                    continue;
                }
                let left = max(0, x - 1) as usize;
                let right = min(width - 1, x + 1) as usize;
                // Lit where a bump faces the light, shaded where it faces away.
                let dx = b[here + right] - b[here + left];
                let dy = b[down + x as usize] - b[up + x as usize];
                let shade = -(dx * lx + dy * ly) * contrast;
                for c in 0..3 {
                    p[c] = clamp(p[c] + shade * a, 0.0, a);
                }
            }
        }
    });
    0
}
static TEXTURIZE_PARAMETERS: Shared<[Parameter; 4]> = Shared([
    layer(c"texture", c"Texture Layer", None),
    choice(c"placed", c"Texture Placement", c"As in the Main\nStretched to Fit", 2, 1),
    angle(c"light", c"Light Direction", 315.0, None),
    number(c"contrast", c"Texture Contrast", 0.0, 400.0, 100.0, 1.0, Some(c" %"), None),
]);

static TEXTURIZE_HELP: Shared<[*const c_char; 4]> = Shared([
    c"The layer whose picture is pressed in: its bright parts stand up, its dark parts sink".as_ptr(),
    c"Where that layer is laid: as it is in the Main, or stretched over this layer".as_ptr(),
    c"Where the light comes from, which lights one side of each bump and shades the other".as_ptr(),
    c"How deep the texture looks".as_ptr(),
]);


// ---- Stereo 3D -----------------------------------------------------------------------
// Two views of a scene put together for 3D glasses or a 3D screen. This
// layer is one eye's view and the Other Eye layer the other's -- or, with
// None, this layer again, which Depth then sets floating in front of the
// screen or behind it. The two are mixed by colour for glasses with
// red/cyan, green/magenta or amber/blue lenses (red/cyan also in grey, or
// with the left eye in grey so strong reds do not flicker), set side by side
// or one over the other in the layer's box, or woven row by row for a screen
// that shows alternate rows to each eye; Difference shows how far apart the
// two views lie, to line them up. Depth moves the left view left and the
// right view right by half its pixels each (behind the screen; in front of
// it below 0), Vertical Alignment moves the right view down. Premultiplied:
// the two views' colours mix without fringes.
const SD_LAYER: usize = 0;
const SD_PLACED: usize = 1;
const SD_EYE: usize = 2;
const SD_DEPTH: usize = 3;
const SD_VERTICAL: usize = 4;
const SD_VIEW: usize = 5;
const SD_SWAP: usize = 6;
const SD_RED_CYAN: i32 = 0;
const SD_RED_CYAN_GREY: i32 = 1;
const SD_RED_CYAN_HALF: i32 = 2;
const SD_GREEN_MAGENTA: i32 = 3;
const SD_AMBER_BLUE: i32 = 4;
const SD_SIDE_BY_SIDE: i32 = 5;
const SD_OVER_UNDER: i32 = 6;
const SD_ROWS: i32 = 7;
const SD_DIFFERENCE: i32 = 8;
fn stereo_is_inert(v: &[f32]) -> bool {
    // This layer for both eyes, not moved apart, mixed by colour: itself again.
    let view = clamp(whole(value(v, SD_VIEW, 0.0)), 0, 8);
    whole(value(v, SD_LAYER, -1.0)) < 0
        && value(v, SD_DEPTH, 0.0) == 0.0
        && value(v, SD_VERTICAL, 0.0) == 0.0
        && (view == SD_RED_CYAN || view == SD_GREEN_MAGENTA || view == SD_AMBER_BLUE)
}
unsafe extern "C" fn stereo_inert(v: *const f32, n: i32) -> i32 {
    i32::from(stereo_is_inert(values(v, n)))
}
unsafe extern "C" fn stereo_reach(v: *const f32, n: i32, scale: f64) -> f64 {
    let v = values(v, n);
    if stereo_is_inert(v) {
        return 0.0;
    }
    let depth = clamp(value(v, SD_DEPTH, 0.0), -1000.0, 1000.0);
    let vertical = clamp(value(v, SD_VERTICAL, 0.0), -1000.0, 1000.0);
    coarse_reach(depth.abs() * 0.5 + vertical.abs(), scale)
}
/// A view's premultiplied colour at a point between pixels, read between the
/// four round it; clear beyond the raster.
#[inline(always)]
fn view_at(view: &[f32], width: i32, height: i32, mut x: f64, mut y: f64, out: &mut [f32; 4]) {
    *out = [0.0; 4];
    x -= 0.5;
    y -= 0.5;
    if !(x > -1.0 && y > -1.0 && x < f64::from(width) && y < f64::from(height)) {
        return;
    }
    let x0 = trunc_f64_i32(x.floor());
    let y0 = trunc_f64_i32(y.floor());
    let fx = (x - f64::from(x0)) as f32;
    let fy = (y - f64::from(y0)) as f32;
    let weights = [(1.0 - fx) * (1.0 - fy), fx * (1.0 - fy), (1.0 - fx) * fy, fx * fy];
    for k in 0..4i32 {
        let px = x0 + (k & 1);
        let py = y0 + (k >> 1);
        if weights[k as usize] <= 0.0 || px < 0 || py < 0 || px >= width || py >= height {
            continue;
        }
        let c = &view[(py as usize * width as usize + px as usize) * 4..][..4];
        for ch in 0..4 {
            out[ch] += c[ch] * weights[k as usize];
        }
    }
}
unsafe extern "C" fn stereo_process(
    pixels: *mut c_void,
    width: i32,
    height: i32,
    stride: i32,
    v: *const f32,
    n: i32,
    context: *const Context,
) -> i32 {
    let raw = context;
    let (v, context) = open(v, n, context);
    if stereo_is_inert(v) || width < 1 || height < 1 {
        return 0;
    }
    let (w, h) = (width as usize, height as usize);
    let count = w * h;
    let mut own = Scratch::new(count * 4);
    let mut other = Scratch::new(count * 4);
    let own_data = Shared32(own.as_mut_ptr());
    let other_data = Shared32(other.as_mut_ptr());
    let rows = Pixels::new(pixels, stride);
    for y in 0..height {
        let p = rows.floats(y, w * 4);
        std::slice::from_raw_parts_mut(own_data.at(y as usize * w * 4), w * 4).copy_from_slice(p);
    }
    let placed = clamp(whole(value(v, SD_PLACED, 0.0)), 0, 1);
    if !picture(raw, &context, value(v, SD_LAYER, -1.0), placed, std::slice::from_raw_parts_mut(other_data.0, count * 4), width, height) {
        std::ptr::copy_nonoverlapping(own_data.0, other_data.0, count * 4);
    }
    // This layer is the left eye's view unless This Layer Is says the right's;
    // Swap Eyes turns both over.
    let own_is_right = (whole(value(v, SD_EYE, 0.0)) == 1) != (value(v, SD_SWAP, 0.0) >= 0.5);
    let own_view = std::slice::from_raw_parts(own_data.0 as *const f32, count * 4);
    let other_view = std::slice::from_raw_parts(other_data.0 as *const f32, count * 4);
    let left = if own_is_right { other_view } else { own_view };
    let right = if own_is_right { own_view } else { other_view };
    let scale = context_scale(&context);
    let half = clamp(f64::from(value(v, SD_DEPTH, 0.0)), -1000.0, 1000.0) * scale * 0.5;
    let drop = clamp(f64::from(value(v, SD_VERTICAL, 0.0)), -1000.0, 1000.0) * scale;
    let view = clamp(whole(value(v, SD_VIEW, 0.0)), 0, 8);
    // The layer's box in raster pixels: what Side by Side and Over and Under
    // share between the two views, and where Rows Interlaced counts from.
    let (mut bx, mut by, mut bw, mut bh) = (0.0f64, 0.0f64, f64::from(width), f64::from(height));
    if context.box_width > 0.0 && context.box_height > 0.0 {
        bx = context.box_x;
        by = context.box_y;
        bw = context.box_width;
        bh = context.box_height;
    }
    for_rows(&context, height, #[inline(always)] |begin, end| {
        let mut l = [0.0f32; 4];
        let mut r = [0.0f32; 4];
        for y in begin..end {
            // SAFETY: row y of the picture, this worker's alone; the views are only read.
            let p = unsafe { rows.floats(y, w * 4) };
            for x in 0..width {
                let p = &mut p[x as usize * 4..x as usize * 4 + 4];
                let mut sx = f64::from(x) + 0.5;
                let mut sy = f64::from(y) + 0.5;
                let mut eye = 2; // 0 the left view alone, 1 the right view alone, 2 both
                if view == SD_SIDE_BY_SIDE || view == SD_OVER_UNDER {
                    let across = view == SD_SIDE_BY_SIDE;
                    let at = if across { (sx - bx) / bw } else { (sy - by) / bh }; // 0..1 over the box
                    if !(at >= 0.0 && at < 1.0) {
                        p[0] = 0.0;
                        p[1] = 0.0;
                        p[2] = 0.0;
                        p[3] = 0.0;
                        continue;
                    }
                    eye = if at < 0.5 { 0 } else { 1 };
                    let squeezed = (if eye == 0 { at } else { at - 0.5 }) * 2.0;
                    if across {
                        sx = bx + squeezed * bw;
                    } else {
                        sy = by + squeezed * bh;
                    }
                } else if view == SD_ROWS {
                    eye = ((sy - by).floor() as i64 & 1) as i32;
                }
                if eye != 1 {
                    view_at(left, width, height, sx + half, sy, &mut l);
                }
                if eye != 0 {
                    view_at(right, width, height, sx - half, sy - drop, &mut r);
                }
                match view {
                    SD_RED_CYAN => {
                        p[0] = l[0];
                        p[1] = r[1];
                        p[2] = r[2];
                        p[3] = max(l[3], r[3]);
                    }
                    SD_RED_CYAN_GREY => {
                        p[0] = luma_of(&l);
                        p[1] = luma_of(&r);
                        p[2] = p[1];
                        p[3] = max(l[3], r[3]);
                    }
                    SD_RED_CYAN_HALF => {
                        p[0] = luma_of(&l);
                        p[1] = r[1];
                        p[2] = r[2];
                        p[3] = max(l[3], r[3]);
                    }
                    SD_GREEN_MAGENTA => {
                        p[0] = r[0];
                        p[1] = l[1];
                        p[2] = r[2];
                        p[3] = max(l[3], r[3]);
                    }
                    SD_AMBER_BLUE => {
                        p[0] = l[0];
                        p[1] = l[1];
                        p[2] = r[2];
                        p[3] = max(l[3], r[3]);
                    }
                    SD_DIFFERENCE => {
                        for c in 0..3 {
                            p[c] = (l[c] - r[c]).abs();
                        }
                        p[3] = max(l[3], r[3]);
                    }
                    _ => {
                        let s = if eye == 1 { &r } else { &l };
                        p[0] = s[0];
                        p[1] = s[1];
                        p[2] = s[2];
                        p[3] = s[3];
                    }
                }
            }
        }
    });
    0
}
static STEREO_PARAMETERS: Shared<[Parameter; 7]> = Shared([
    layer(c"other", c"Other Eye", None),
    choice(c"placed", c"Other Eye Placement", c"As in the Main\nStretched to Fit", 2, 0),
    choice(c"eye", c"This Layer Is", c"Left Eye\nRight Eye", 2, 0),
    number(c"depth", c"Depth", -500.0, 500.0, 0.0, 0.5, Some(c" px"), None),
    number(c"vertical", c"Vertical Alignment", -200.0, 200.0, 0.0, 0.5, Some(c" px"), None),
    choice(c"view", c"View", c"Red/Cyan\nRed/Cyan Grey\nRed/Cyan Half Colour\nGreen/Magenta\nAmber/Blue\nSide by Side\nOver and Under\nRows Interlaced\nDifference", 9, 0),
    toggle(c"swap", c"Swap Eyes", false, None),
]);

static STEREO_HELP: Shared<[*const c_char; 7]> = Shared([
    c"The other eye's view: another layer, or None for this layer again, set apart by Depth".as_ptr(),
    c"Where that layer is laid: as it is in the Main, or stretched over this layer".as_ptr(),
    c"Which eye this layer's own picture is for".as_ptr(),
    c"How far apart the two views are moved, in layer pixels: the picture lies behind the screen, in front of it below 0".as_ptr(),
    c"Moves the right eye's view down (up below 0), to line up two cameras that were not level".as_ptr(),
    c"How the two views are put together: by colour for glasses with coloured lenses, side by side or one over the other in the layer's box, in alternate rows, or their difference, to line them up".as_ptr(),
    c"Shows each eye the view meant for the other".as_ptr(),
]);


// ---- Match Colors ---------------------------------------------------------------------
// A layer laid into another shot seldom sits in it at once: its blacks too
// deep, its light the wrong warmth. Match Colors moves this layer's colours
// toward those of another layer -- the plate it goes over -- by their
// averages and by how far they spread, in lightness and in tint (video's Y,
// Cb and Cr), as far as Strength says: Lightness and Color, Lightness alone
// or Color alone; with Match Contrast off only the averages move. Measured
// over the reference's whole picture (Stretched to Fit) or over the part of
// it under this layer (As in the Main), each pixel counted by its alpha.
// Straight colour; the layer's alpha stays as it was.
const MC_LAYER: usize = 0;
const MC_PLACED: usize = 1;
const MC_WHAT: usize = 2;
const MC_CONTRAST: usize = 3;
const MC_STRENGTH: usize = 4;
fn match_colors_is_inert(v: &[f32]) -> bool {
    whole(value(v, MC_LAYER, -1.0)) < 0 || !(value(v, MC_STRENGTH, 100.0) > 0.0)
}
unsafe extern "C" fn match_colors_inert(v: *const f32, n: i32) -> i32 {
    i32::from(match_colors_is_inert(values(v, n)))
}
/// Y, Cb and Cr of a straight colour (BT.709), and back.
fn to_ycc(c: &[f32]) -> [f64; 3] {
    let y = 0.2126 * f64::from(c[0]) + 0.7152 * f64::from(c[1]) + 0.0722 * f64::from(c[2]);
    [y, (f64::from(c[2]) - y) / 1.8556, (f64::from(c[0]) - y) / 1.5748]
}
fn from_ycc(o: &[f64; 3], c: &mut [f32; 3]) {
    let r = o[0] + 1.5748 * o[2];
    let b = o[0] + 1.8556 * o[1];
    c[0] = r as f32;
    c[1] = ((o[0] - 0.2126 * r - 0.0722 * b) / 0.7152) as f32;
    c[2] = b as f32;
}
/// The averages of a picture's Y, Cb and Cr and how far each spreads, every
/// pixel counted by its alpha.
#[derive(Clone, Copy, Default)]
struct ColourMeasure {
    mean: [f64; 3],
    spread: [f64; 3],
}
/// `across` floats a row. False when too little of the picture is seen to say.
unsafe fn measure_colours(px: *const f32, width: i32, height: i32, across: usize, context: &Context, out: &mut ColourMeasure) -> bool {
    // Row by row, then added up in order: the same sums on any number of cores.
    let mut rows = vec![[0.0f64; 7]; height as usize];
    let slots = Slots::new(&mut rows);
    let source = Shared32(px as *mut f32);
    for_rows(context, height, #[inline(always)] |begin, end| {
        for y in begin..end {
            let mut s = [0.0f64; 7];
            // SAFETY: row y of the picture, only read.
            let p = unsafe { std::slice::from_raw_parts(source.at(y as usize * across), width as usize * 4) };
            for x in 0..width as usize {
                let q = &p[x * 4..x * 4 + 4];
                let w = clamp(f64::from(q[3]), 0.0, 1.0);
                if w < 0.02 {
                    continue;
                }
                let c = to_ycc(q);
                s[0] += w;
                for k in 0..3 {
                    s[1 + k] += w * c[k];
                    s[4 + k] += w * c[k] * c[k];
                }
            }
            // SAFETY: this worker's row alone.
            unsafe { *slots.at(y as usize) = s };
        }
    });
    let mut all = [0.0f64; 7];
    for s in &rows {
        for k in 0..7 {
            all[k] += s[k];
        }
    }
    if all[0] < 16.0 {
        return false;
    }
    for k in 0..3 {
        out.mean[k] = all[1 + k] / all[0];
        out.spread[k] = max(0.0, all[4 + k] / all[0] - out.mean[k] * out.mean[k]).sqrt();
    }
    true
}
unsafe extern "C" fn match_colors_process(
    pixels: *mut c_void,
    width: i32,
    height: i32,
    stride: i32,
    v: *const f32,
    n: i32,
    context: *const Context,
) -> i32 {
    let raw = context;
    let Some((v, context)) = begin(v, n, context) else {
        return 1;
    };
    if match_colors_is_inert(v) || width < 1 || height < 1 {
        return 0;
    }
    let (w, h) = (width as usize, height as usize);
    let mut reference = Scratch::new(w * h * 4);
    let reference_data = Shared32(reference.as_mut_ptr());
    let placed = clamp(whole(value(v, MC_PLACED, 1.0)), 0, 1);
    if !picture(raw, &context, value(v, MC_LAYER, -1.0), placed, std::slice::from_raw_parts_mut(reference_data.0, w * h * 4), width, height) {
        return 0;
    }
    let mut own = ColourMeasure::default();
    let mut wanted = ColourMeasure::default();
    if !measure_colours(pixels as *const f32, width, height, stride as usize / 4, &context, &mut own)
        || !measure_colours(reference_data.0 as *const f32, width, height, w * 4, &context, &mut wanted)
    {
        return 0;
    }
    let what = clamp(whole(value(v, MC_WHAT, 0.0)), 0, 2);
    let contrast = value(v, MC_CONTRAST, 1.0) >= 0.5;
    let k = clamp(f64::from(value(v, MC_STRENGTH, 100.0)), 0.0, 100.0) / 100.0;
    // Each channel becomes (value - own mean) * ratio + wanted mean, laid over
    // as far as Strength says: value * times + shift.
    let mut times = [0.0f64; 3];
    let mut shift = [0.0f64; 3];
    for c in 0..3 {
        let moved = if c == 0 { what != 2 } else { what != 1 };
        // A channel with next to no spread of its own takes the other's average alone.
        let ratio = if !moved || !contrast || own.spread[c] < 1e-4 {
            1.0
        } else {
            clamp(wanted.spread[c] / own.spread[c], 0.25, 4.0)
        };
        times[c] = if moved { 1.0 + (ratio - 1.0) * k } else { 1.0 };
        shift[c] = if moved { (wanted.mean[c] - own.mean[c] * ratio) * k } else { 0.0 };
    }
    let rows = Pixels::new(pixels, stride);
    for_rows(&context, height, #[inline(always)] |begin, end| {
        for y in begin..end {
            // SAFETY: row y of the picture, this worker's alone.
            let p = unsafe { rows.floats(y, w * 4) };
            for x in 0..w {
                let p = &mut p[x * 4..x * 4 + 4];
                if !(p[3] > 0.0) {
                    continue;
                }
                let mut c = to_ycc(p);
                for i in 0..3 {
                    c[i] = c[i] * times[i] + shift[i];
                }
                let mut out = [0.0f32; 3];
                from_ycc(&c, &mut out);
                for i in 0..3 {
                    p[i] = max(0.0, out[i]);
                }
            }
        }
    });
    0
}
static MATCH_PARAMETERS: Shared<[Parameter; 5]> = Shared([
    layer(c"reference", c"Reference Layer", None),
    choice(c"placed", c"Reference Placement", c"As in the Main\nStretched to Fit", 2, 1),
    choice(c"match", c"Match", c"Lightness and Color\nLightness\nColor", 3, 0),
    toggle(c"contrast", c"Match Contrast", true, None),
    number(c"strength", c"Strength", 0.0, 100.0, 100.0, 1.0, Some(c" %"), None),
]);

static MATCH_HELP: Shared<[*const c_char; 5]> = Shared([
    c"The layer whose colours this one takes on: the plate it is laid over, or a shot to match".as_ptr(),
    c"Measured over that layer's whole picture, or only over the part of it under this layer".as_ptr(),
    c"What is brought over: how light and how coloured, how light alone, or the tint alone".as_ptr(),
    c"Moves how far the colours spread as well as their averages: the contrast, and how strong the colours are".as_ptr(),
    c"How far this layer's colours move toward the reference's".as_ptr(),
]);


// ---- Grain from Layer -----------------------------------------------------------------
// A layer drawn clean -- a model, a title, a keyed element -- laid over filmed
// footage looks pasted on until it carries the footage's grain. Grain from
// Layer measures the grain of another layer, the plate, where it lies under
// this one in the Main, and lays grain like it over this layer: as deep in
// each channel and at each brightness, as large, and as much alike in the
// three channels. It is measured in the plate's flattest blocks, sixteen
// pixels square, where what a 3x3 average leaves is grain; blocks with an
// edge or a pattern in them, and the plate's clipped blacks and whites, which
// hold no grain, are passed over. How large the grain is comes from how alike
// neighbouring grains are, read against grain made here at each size --
// worked out from the blur, not drawn. Only What's Missing measures this
// layer's own grain the same way and adds only what it lacks. Animated, the
// grain is new every frame, as footage's is. Straight colour; the layer's
// alpha stays as it was.
const GF_SOURCE: usize = 0;
const GF_AMOUNT: usize = 1;
const GF_SIZE: usize = 2;
const GF_COLOR: usize = 3;
const GF_MISSING: usize = 4;
const GF_ANIMATED: usize = 5;
const GF_SEED: usize = 6;
const GF_VIEW: usize = 7;
fn grain_from_is_inert(v: &[f32]) -> bool {
    if whole(value(v, GF_SOURCE, -1.0)) < 0 {
        return true;
    }
    whole(value(v, GF_VIEW, 0.0)) == 0 && !(value(v, GF_AMOUNT, 100.0) > 0.0)
}
unsafe extern "C" fn grain_from_inert(v: *const f32, n: i32) -> i32 {
    i32::from(grain_from_is_inert(values(v, n)))
}
unsafe extern "C" fn grain_from_varies(v: *const f32, n: i32) -> i32 {
    i32::from(value(values(v, n), GF_ANIMATED, 1.0) >= 0.5)
}
unsafe extern "C" fn grain_from_control_state(v: *const f32, n: i32, parameter: i32) -> u32 {
    // Where Measured shows the plate alone: what the grain is made like does not show.
    if parameter >= GF_AMOUNT as i32 && parameter <= GF_SEED as i32 && whole(value(values(v, n), GF_VIEW, 0.0)) == 2 {
        WFX_CONTROL_DIMMED
    } else {
        0
    }
}
/// The grain made here: noise of deviation 1 at each pixel, blurred by a
/// Gaussian `sigma` pixels wide -- sampled out to four sigma, its weights
/// adding to 1 -- and scaled back up to deviation 1. At .2 pixel or less, no
/// blur at all.
struct GrainKernel {
    weights: Vec<f64>,
    radius: i32,
    gain: f64, // what brings the blurred noise back to deviation 1
}
fn grain_kernel(sigma: f64) -> GrainKernel {
    let mut k = GrainKernel { weights: vec![1.0], radius: 0, gain: 1.0 };
    if !(sigma > 0.2) {
        return k;
    }
    k.radius = max(1, trunc_f64_i32((4.0 * sigma).ceil()));
    k.weights = vec![0.0; (2 * k.radius + 1) as usize];
    let mut sum = 0.0f64;
    for i in -k.radius..=k.radius {
        let e = (-f64::from(i) * f64::from(i) / (2.0 * sigma * sigma)).exp();
        k.weights[(i + k.radius) as usize] = e;
        sum += e;
    }
    let mut squares = 0.0f64;
    for w in k.weights.iter_mut() {
        *w /= sum;
        squares += *w * *w;
    }
    // Blurred both ways, the noise's deviation is the weights' squares added.
    k.gain = 1.0 / squares;
    k
}
/// What a 3x3 average leaves of grain made at `sigma` (deviation 1): its mean
/// square, and how far neighbours stand apart -- the mean square of their
/// difference over twice the mean square, which is 1 less their correlation.
/// Worked out from the blur's own correlation, so exact for grain made here.
#[derive(Clone, Copy, Default)]
struct GrainYard {
    square: f64,
    apart: f64,
}
fn grain_yard(sigma: f64) -> GrainYard {
    let k = grain_kernel(sigma);
    let mut squares = 0.0f64;
    for w in &k.weights {
        squares += w * w;
    }
    // The blurred noise's correlation `d` pixels along one way; the residuals
    // and their neighbours reach three at most.
    let mut along = [0.0f64; 4];
    for d in 0..4usize {
        let mut s = 0.0f64;
        let mut i = 0usize;
        while i + d < k.weights.len() {
            s += k.weights[i] * k.weights[i + d];
            i += 1;
        }
        along[d] = s / squares;
    }
    // A residual is its pixel less the 3x3 average: 8/9 of the pixel, -1/9 of each of the eight round it.
    let between = |ex: i32, ey: i32| -> f64 {
        let mut s = 0.0f64;
        for ty in -1..=1i32 {
            for tx in -1..=1i32 {
                for uy in -1..=1i32 {
                    for ux in -1..=1i32 {
                        let ct = (if tx == 0 && ty == 0 { 8.0 } else { -1.0 }) / 9.0;
                        let cu = (if ux == 0 && uy == 0 { 8.0 } else { -1.0 }) / 9.0;
                        s += ct * cu * along[(ex + ux - tx).unsigned_abs() as usize] * along[(ey + uy - ty).unsigned_abs() as usize];
                    }
                }
            }
        }
        s
    };
    let mut yard = GrainYard::default();
    yard.square = between(0, 0);
    yard.apart = if yard.square > 0.0 { 1.0 - between(1, 0) / yard.square } else { 1.0 };
    yard
}
/// The size grain made here has when its neighbours stand `apart` as far: the
/// yardstick falls steadily from 7/6 (no blur) toward 0 as the grain grows,
/// so halving the span finds it. Up to 6 pixels.
fn grain_size_for(apart: f64) -> f64 {
    let mut low = 0.2f64;
    let mut high = 6.0f64;
    if !(apart < grain_yard(low).apart) {
        return 0.0;
    }
    if apart <= grain_yard(high).apart {
        return high;
    }
    for _ in 0..40 {
        let middle = 0.5 * (low + high);
        if grain_yard(middle).apart > apart {
            low = middle;
        } else {
            high = middle;
        }
    }
    0.5 * (low + high)
}
/// What one block of a picture says of its grain: each channel's mean square
/// residual (the pixel less its 3x3 average), the residuals' products two by
/// two, how far neighbouring residuals stand apart, the block's brightness, and
/// how much picture -- not grain -- it holds: its 4x4 cells' brightness less
/// the plane that fits them best. Grain's residuals are spread evenly; an edge
/// or a speck puts large ones in a few pixels. So each channel's spread is
/// first told by the median of its squared residuals (a Gaussian's median
/// square is .4549 of its mean square), which a few such pixels cannot move,
/// and the sums leave out every pixel lying past four such spreads in any
/// channel (and every neighbour pair with one in it): an edge along the
/// block's side counts for nothing. A block with anything less than whole in
/// it (or a colour past reason), or with a quarter of its pixels left out, is
/// passed over.
const GRAIN_BLOCK: usize = 16;
#[derive(Clone, Copy, Default)]
struct GrainBlock {
    square: [f64; 3],
    product: [f64; 3], // red with green, green with blue, blue with red
    apart: f64,        // mean square difference of neighbours, the channels added
    luma: f64,
    structure: f64,
    whole: bool,
}
#[inline(always)]
unsafe fn grain_block(px: *const f32, across: usize, x0: i32, y0: i32, b: &mut GrainBlock) {
    for y in y0 - 1..=y0 + GRAIN_BLOCK as i32 {
        let p = px.add(y as usize * across + (x0 - 1) as usize * 4);
        for x in 0..GRAIN_BLOCK + 2 {
            let q = p.add(x * 4);
            if !(*q.add(3) >= 0.99) || !((*q).abs() < 1e6) || !((*q.add(1)).abs() < 1e6) || !((*q.add(2)).abs() < 1e6) {
                return;
            }
        }
    }
    const PIXELS: usize = GRAIN_BLOCK * GRAIN_BLOCK;
    let mut residual = [[[0.0f32; 3]; GRAIN_BLOCK]; GRAIN_BLOCK];
    let mut luma_sum = 0.0f64;
    let mut cells = [[0.0f64; 4]; 4];
    for y in 0..GRAIN_BLOCK {
        for x in 0..GRAIN_BLOCK {
            let centre = px.add((y0 as usize + y) * across + (x0 as usize + x) * 4);
            for c in 0..3 {
                let mut around = 0.0f64;
                for dy in -1isize..=1 {
                    let line = centre.offset(dy * across as isize);
                    around += f64::from(*line.offset(c as isize - 4)) + f64::from(*line.add(c)) + f64::from(*line.add(c + 4));
                }
                residual[y][x][c] = (f64::from(*centre.add(c)) - around / 9.0) as f32;
            }
            let l = 0.2126 * f64::from(*centre) + 0.7152 * f64::from(*centre.add(1)) + 0.0722 * f64::from(*centre.add(2));
            luma_sum += l;
            cells[y / 4][x / 4] += l;
        }
    }
    let mut limit = [0.0f32; 3];
    for c in 0..3 {
        let mut squares = [0.0f32; PIXELS];
        for i in 0..PIXELS {
            let r = residual[i / GRAIN_BLOCK][i % GRAIN_BLOCK][c];
            squares[i] = r * r;
        }
        squares.select_nth_unstable_by(PIXELS / 2, |a, b| a.total_cmp(b));
        limit[c] = 16.0 * squares[PIXELS / 2] / 0.4549;
    }
    let mut kept = [[false; GRAIN_BLOCK]; GRAIN_BLOCK];
    let mut kept_count = 0usize;
    let mut pair_count = 0usize;
    for y in 0..GRAIN_BLOCK {
        for x in 0..GRAIN_BLOCK {
            let r = residual[y][x];
            kept[y][x] = r[0] * r[0] <= limit[0] && r[1] * r[1] <= limit[1] && r[2] * r[2] <= limit[2];
            if !kept[y][x] {
                continue;
            }
            kept_count += 1;
            for c in 0..3 {
                b.square[c] += f64::from(r[c]) * f64::from(r[c]);
            }
            b.product[0] += f64::from(r[0]) * f64::from(r[1]);
            b.product[1] += f64::from(r[1]) * f64::from(r[2]);
            b.product[2] += f64::from(r[2]) * f64::from(r[0]);
        }
    }
    if kept_count < PIXELS * 3 / 4 {
        return;
    }
    for y in 0..GRAIN_BLOCK {
        for x in 0..GRAIN_BLOCK {
            if !kept[y][x] {
                continue;
            }
            let r = residual[y][x];
            if x + 1 < GRAIN_BLOCK && kept[y][x + 1] {
                for c in 0..3 {
                    let d = f64::from(residual[y][x + 1][c]) - f64::from(r[c]);
                    b.apart += d * d;
                }
                pair_count += 1;
            }
            if y + 1 < GRAIN_BLOCK && kept[y + 1][x] {
                for c in 0..3 {
                    let d = f64::from(residual[y + 1][x][c]) - f64::from(r[c]);
                    b.apart += d * d;
                }
                pair_count += 1;
            }
        }
    }
    b.whole = true;
    for c in 0..3 {
        b.square[c] /= kept_count as f64;
        b.product[c] /= kept_count as f64;
    }
    if pair_count != 0 {
        b.apart /= pair_count as f64;
    }
    let count = PIXELS as f64;
    b.luma = luma_sum / count;
    let mut mean = 0.0f64;
    let mut along_x = 0.0f64;
    let mut along_y = 0.0f64;
    for j in 0..4 {
        for i in 0..4 {
            let m = cells[j][i] / 16.0;
            mean += m;
            along_x += m * (i as f64 - 1.5);
            along_y += m * (j as f64 - 1.5);
        }
    }
    mean /= 16.0;
    let mut spread = 0.0f64;
    for j in 0..4 {
        for i in 0..4 {
            let d = cells[j][i] / 16.0 - mean;
            spread += d * d;
        }
    }
    // Over the 4x4 cells the steps from the middle squared add to 20 each way.
    b.structure = max(0.0, spread - along_x * along_x / 20.0 - along_y * along_y / 20.0) / 16.0;
}
/// A picture's grain as its chosen blocks say: each brightness band's mean
/// square residual per channel (bands 0-.25, .25-.5, .5-.75, .75-1), how far
/// neighbours stand apart, and how alike the channels are. `grainy`: the
/// blocks chosen are those whose picture is least against their own grain --
/// blocks with no grain at all, clipped black or white, never; otherwise those
/// with the least picture, grain or none. A quarter of the blocks are chosen,
/// four at least; their order is settled before anything is added, so the
/// sums are the same on any number of cores. A large picture has every
/// second (third...) block of every second row looked at, some 1200 to 2400
/// blocks spread over it all: plenty to tell its grain by.
#[derive(Clone, Copy)]
struct GrainMeasure {
    found: bool,
    square: [[f64; 3]; 4],
    blocks: [i32; 4],
    apart: f64,
    shared: f64,
}
impl Default for GrainMeasure {
    fn default() -> GrainMeasure {
        GrainMeasure { found: false, square: [[0.0; 3]; 4], blocks: [0; 4], apart: 1.0, shared: 0.0 }
    }
}
unsafe fn measure_grain(
    px: *const f32,
    width: i32,
    height: i32,
    across: usize,
    grainy: bool,
    context: &Context,
    chosen: Option<&mut Vec<u8>>,
) -> GrainMeasure {
    let mut m = GrainMeasure::default();
    let block = GRAIN_BLOCK as i32;
    let blocks_across = (width - 2) / block;
    let blocks_down = (height - 2) / block;
    if blocks_across < 1 || blocks_down < 1 {
        return m;
    }
    let count = blocks_across * blocks_down;
    let step = max(1, trunc_f64_i32((f64::from(count) / 1200.0).sqrt())) as usize;
    let mut looked: Vec<i32> = Vec::new();
    for by in (0..blocks_down).step_by(step) {
        for bx in (0..blocks_across).step_by(step) {
            looked.push(by * blocks_across + bx);
        }
    }
    let mut blocks = vec![GrainBlock::default(); count as usize];
    let slots = Slots::new(&mut blocks);
    let source = Shared32(px as *mut f32);
    for_rows(context, looked.len() as i32, #[inline(always)] |begin, end| {
        for k in begin..end {
            let i = looked[k as usize];
            // SAFETY: the picture is only read; block i is this worker's alone.
            unsafe {
                grain_block(
                    source.at(0) as *const f32,
                    across,
                    1 + (i % blocks_across) * block,
                    1 + (i / blocks_across) * block,
                    slots.at(i as usize),
                )
            };
        }
    });
    let mut order: Vec<(f64, i32)> = Vec::new();
    for i in 0..count {
        let b = &blocks[i as usize];
        if !b.whole {
            continue;
        }
        let energy = b.square[0] + b.square[1] + b.square[2];
        if !grainy {
            order.push((b.structure, i));
        } else if energy > 1e-10 {
            order.push((b.structure / energy, i));
        }
    }
    if order.len() < 4 {
        return m;
    }
    order.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal).then(a.1.cmp(&b.1)));
    let take = min(order.len(), max(4usize, order.len() / 4));
    let mut apart = 0.0f64;
    let mut energy = 0.0f64;
    let mut products = [0.0f64; 3];
    let mut squares = [0.0f64; 3];
    let mut chosen = chosen;
    if let Some(c) = chosen.as_deref_mut() {
        c.clear();
        c.resize(count as usize, 0);
    }
    for k in 0..take {
        let i = order[k].1;
        let b = &blocks[i as usize];
        let band = clamp(trunc_f64_i32(b.luma * 4.0), 0, 3) as usize;
        for c in 0..3 {
            m.square[band][c] += b.square[c];
            squares[c] += b.square[c];
            products[c] += b.product[c];
        }
        m.blocks[band] += 1;
        apart += b.apart;
        energy += b.square[0] + b.square[1] + b.square[2];
        if let Some(c) = chosen.as_deref_mut() {
            c[i as usize] = 1;
        }
    }
    for band in 0..4 {
        if m.blocks[band] != 0 {
            for c in 0..3 {
                m.square[band][c] /= f64::from(m.blocks[band]);
            }
        }
    }
    m.apart = if energy > 0.0 { apart / (2.0 * energy) } else { 1.0 };
    let mut alike = 0.0f64;
    let mut pairs = 0i32;
    for c in 0..3 {
        let both = squares[c] * squares[(c + 1) % 3];
        if both > 0.0 {
            alike += products[c] / both.sqrt();
            pairs += 1;
        }
    }
    m.shared = if pairs != 0 { clamp(alike / f64::from(pairs), 0.0, 1.0) } else { 0.0 };
    m.found = true;
    m
}
/// Each band's grain deviation per channel, read against the yardstick's mean
/// square; a band with no block of its own takes its neighbours' -- between
/// two, by how near each lies.
fn grain_bands(m: &GrainMeasure, yard_square: f64, out: &mut [[f64; 3]; 4]) {
    for band in 0..4i32 {
        let mut below = band;
        let mut above = band;
        while below >= 0 && m.blocks[below as usize] == 0 {
            below -= 1;
        }
        while above < 4 && m.blocks[above as usize] == 0 {
            above += 1;
        }
        for c in 0..3 {
            let mut square = 0.0f64;
            if m.blocks[band as usize] != 0 {
                square = m.square[band as usize][c];
            } else if below >= 0 && above < 4 {
                let t = f64::from(band - below) / f64::from(above - below);
                square = m.square[below as usize][c] * (1.0 - t) + m.square[above as usize][c] * t;
            } else if below >= 0 {
                square = m.square[below as usize][c];
            } else if above < 4 {
                square = m.square[above as usize][c];
            }
            out[band as usize][c] = if yard_square > 0.0 { (max(0.0, square) / yard_square).sqrt() } else { 0.0 };
        }
    }
}
/// Noise of deviation 1 for a pixel: four 16-bit draws from a hash of the
/// column and the row's own key, added -- close to a Gaussian.
fn grain_hash(mut h: u32) -> u32 {
    h ^= h >> 16;
    h = h.wrapping_mul(0x7feb352d);
    h ^= h >> 15;
    h = h.wrapping_mul(0x846ca68b);
    h ^= h >> 16;
    h
}
fn grain_noise(x: i32, row_key: u32) -> f32 {
    let a = grain_hash((x as u32).wrapping_mul(0x9e3779b1) ^ row_key);
    let b = grain_hash(a ^ 0x85ebca6b);
    let sum = (a & 0xffff) as f32 + (a >> 16) as f32 + (b & 0xffff) as f32 + (b >> 16) as f32;
    (sum * (1.0 / 65536.0) - 2.0) * 1.7320508
}
/// The pixel the layer's middle lies in (the raster's middle where there is
/// no box).
fn middle_pixel(context: &Context, width: i32, height: i32) -> (i32, i32) {
    let (mut bx, mut by, mut bw, mut bh) = (0.0f64, 0.0f64, f64::from(width), f64::from(height));
    if context.box_width > 0.0 && context.box_height > 0.0 {
        bx = context.box_x;
        by = context.box_y;
        bw = context.box_width;
        bh = context.box_height;
    }
    (trunc_f64_i32((bx + bw / 2.0).floor()), trunc_f64_i32((by + bh / 2.0).floor()))
}
/// A field of grain made here, the raster's size: the noise of each pixel
/// (and of `radius` pixels past the raster all round, made the same way, so
/// the blur meets no edge) blurred along the rows, then down the columns.
/// Each pixel's noise is drawn by where it lies on the layer, counted from
/// `middle` (the pixel the layer's middle lies in), so grain that holds still
/// stays on the layer however much room the raster has round it.
fn grain_field(out: Shared32, width: i32, height: i32, k: &GrainKernel, key: u32, middle: (i32, i32), context: &Context) {
    let r = k.radius;
    let w = width as usize;
    let (mx, my) = middle;
    if r == 0 {
        for_rows(context, height, #[inline(always)] |begin, end| {
            for y in begin..end {
                let row_key = grain_hash(y.wrapping_sub(my) as u32 ^ key);
                // SAFETY: row y of the field, this worker's alone.
                let o = unsafe { std::slice::from_raw_parts_mut(out.at(y as usize * w), w) };
                for x in 0..width {
                    o[x as usize] = grain_noise(x.wrapping_sub(mx), row_key);
                }
            }
        });
        return;
    }
    let rows = height + 2 * r;
    let mut along = Scratch::new(w * rows as usize);
    let along_data = Shared32(along.as_mut_ptr());
    let weights: Vec<f32> = k.weights.iter().map(|&x| x as f32).collect();
    for_rows(context, rows, #[inline(always)] |begin, end| {
        let mut line = vec![0.0f32; w + 2 * r as usize];
        for j in begin..end {
            let row_key = grain_hash((j - r).wrapping_sub(my) as u32 ^ key);
            for x in -r..width + r {
                line[(x + r) as usize] = grain_noise(x.wrapping_sub(mx), row_key);
            }
            // SAFETY: row j of the intermediate, this worker's alone.
            let o = unsafe { std::slice::from_raw_parts_mut(along_data.at(j as usize * w), w) };
            for x in 0..w {
                let l = &line[x..];
                let mut s = 0.0f32;
                for t in 0..=2 * r as usize {
                    s += weights[t] * l[t];
                }
                o[x] = s;
            }
        }
    });
    let gain = k.gain as f32;
    for_rows(context, height, #[inline(always)] |begin, end| {
        for y in begin..end {
            // SAFETY: row y of the field, this worker's alone; the intermediate is only read.
            let o = unsafe { std::slice::from_raw_parts_mut(out.at(y as usize * w), w) };
            o.fill(0.0);
            for t in 0..=2 * r as usize {
                let weight = weights[t] * gain;
                let inn = unsafe { std::slice::from_raw_parts(along_data.at((y as usize + t) * w), w) };
                for x in 0..w {
                    o[x] += weight * inn[x];
                }
            }
        }
    });
}
unsafe extern "C" fn grain_from_process(
    pixels: *mut c_void,
    width: i32,
    height: i32,
    stride: i32,
    v: *const f32,
    n: i32,
    context: *const Context,
) -> i32 {
    let raw = context;
    let Some((v, context)) = begin(v, n, context) else {
        return 1;
    };
    if grain_from_is_inert(v) || width < 3 || height < 3 {
        return 0;
    }
    let (w, h) = (width as usize, height as usize);
    let count = w * h;
    let mut plate = Scratch::new(count * 4);
    let plate_data = Shared32(plate.as_mut_ptr());
    if !picture(raw, &context, value(v, GF_SOURCE, -1.0), 0, std::slice::from_raw_parts_mut(plate_data.0, count * 4), width, height) {
        return 0;
    }
    let view = clamp(whole(value(v, GF_VIEW, 0.0)), 0, 2);
    let mut chosen: Vec<u8> = Vec::new();
    let source = measure_grain(
        plate_data.0 as *const f32,
        width,
        height,
        w * 4,
        true,
        &context,
        if view == 2 { Some(&mut chosen) } else { None },
    );
    let rows = Pixels::new(pixels, stride);
    if view == 2 {
        // Where Measured: the plate, whole, its chosen blocks bright and the rest dimmed.
        let block = GRAIN_BLOCK as i32;
        let blocks_across = (width - 2) / block;
        let blocks_down = (height - 2) / block;
        for_rows(&context, height, #[inline(always)] |begin, end| {
            for y in begin..end {
                // SAFETY: row y of the picture, this worker's alone; the plate is only read.
                let p = unsafe { rows.floats(y, w * 4) };
                let s = unsafe { std::slice::from_raw_parts(plate_data.at(y as usize * w * 4), w * 4) };
                for x in 0..width {
                    let mut used = false;
                    if x >= 1 && y >= 1 && !chosen.is_empty() {
                        let bx = (x - 1) / block;
                        let by = (y - 1) / block;
                        used = bx < blocks_across && by < blocks_down && chosen[(by * blocks_across + bx) as usize] != 0;
                    }
                    let k = if used { 1.0f32 } else { 0.25f32 };
                    let (p, s) = (&mut p[x as usize * 4..x as usize * 4 + 4], &s[x as usize * 4..x as usize * 4 + 4]);
                    for c in 0..3 {
                        p[c] = s[c] * k;
                    }
                    p[3] = 1.0;
                }
            }
        });
        return 0;
    }
    if !source.found {
        return 0;
    }
    let sigma = grain_size_for(source.apart);
    let yard = grain_yard(sigma);
    let mut deviation = [[0.0f64; 3]; 4];
    grain_bands(&source, yard.square, &mut deviation);
    if value(v, GF_MISSING, 1.0) >= 0.5 {
        let own = measure_grain(pixels as *const f32, width, height, stride as usize / 4, false, &context, None);
        if own.found {
            let mut own_deviation = [[0.0f64; 3]; 4];
            grain_bands(&own, yard.square, &mut own_deviation);
            for b in 0..4 {
                for c in 0..3 {
                    deviation[b][c] = max(0.0, deviation[b][c] * deviation[b][c] - own_deviation[b][c] * own_deviation[b][c]).sqrt();
                }
            }
        }
    }
    let amount = clamp(f64::from(value(v, GF_AMOUNT, 100.0)), 0.0, 400.0) / 100.0;
    let size = clamp(f64::from(value(v, GF_SIZE, 100.0)), 25.0, 400.0) / 100.0;
    let colour = clamp(f64::from(value(v, GF_COLOR, 100.0)), 0.0, 200.0) / 100.0;
    let shared = clamp(1.0 - colour * (1.0 - source.shared), 0.0, 1.0);
    let mut deep = [[0.0f32; 3]; 4];
    let mut any = false;
    for b in 0..4 {
        for c in 0..3 {
            deep[b][c] = (deviation[b][c] * amount) as f32;
            any = any || deep[b][c] > 0.0;
        }
    }
    if !any && view == 0 {
        return 0;
    }
    // The grain: one field when the three channels share it all, otherwise
    // three, mixed so that each two channels are as alike as the plate's (or as
    // Color says) -- red the first field, green the first two, blue all three,
    // in the shares whose products come to that likeness.
    let single = shared >= 0.9999;
    let fields = if single { 1usize } else { 3usize };
    let mut grain = Scratch::new(count * fields);
    let grain_data = Shared32(grain.as_mut_ptr());
    let kernel = grain_kernel(min(sigma * size, 12.0));
    let mut key = grain_hash((whole(value(v, GF_SEED, 0.0)) as u32).wrapping_mul(0x9e3779b1).wrapping_add(0x632be5ab));
    if grain_from_varies(v.as_ptr(), n) != 0 {
        key = grain_hash(key ^ (((context.frame.round() as i64) as i32 as u32).wrapping_mul(0x85ebca77)));
    }
    let middle = middle_pixel(&context, width, height);
    for f in 0..fields {
        grain_field(
            Shared32(grain_data.at(f * count)),
            width,
            height,
            &kernel,
            grain_hash(key.wrapping_add((f as u32).wrapping_mul(0x27d4eb2f))),
            middle,
            &context,
        );
    }
    let mut mix = [[1.0f32, 0.0, 0.0], [1.0, 0.0, 0.0], [1.0, 0.0, 0.0]];
    if !single {
        let r = shared;
        let second = (1.0 - r * r).sqrt();
        let third = r * (1.0 - r) / second;
        mix[1][0] = r as f32;
        mix[1][1] = second as f32;
        mix[2][0] = r as f32;
        mix[2][1] = third as f32;
        mix[2][2] = max(0.0, 1.0 - r * r - third * third).sqrt() as f32;
    }
    let first = grain_data.0 as *const f32;
    let second_field = if single { std::ptr::null() } else { grain_data.at(count) as *const f32 };
    let third_field = if single { std::ptr::null() } else { grain_data.at(2 * count) as *const f32 };
    let (first, second_field, third_field) = (Shared32(first as *mut f32), Shared32(second_field as *mut f32), Shared32(third_field as *mut f32));
    for_rows(&context, height, #[inline(always)] |begin, end| {
        for y in begin..end {
            // SAFETY: row y of the picture, this worker's alone; the fields are only read.
            let p = unsafe { rows.floats(y, w * 4) };
            let at = y as usize * w;
            for x in 0..w {
                let p = &mut p[x * 4..x * 4 + 4];
                if !(p[3] > 0.0) {
                    continue;
                }
                // The depth at this pixel's brightness: between the bands' middles.
                let mut t = (0.2126 * p[0] + 0.7152 * p[1] + 0.0722 * p[2]) * 4.0 - 0.5;
                t = if t > 0.0 {
                    if t < 3.0 {
                        t
                    } else {
                        3.0
                    }
                } else {
                    0.0
                };
                let low = min(2, trunc_i32(t)) as usize;
                let part = t - low as f32;
                let i = at + x;
                let a = unsafe { *first.at(i) };
                let b = if second_field.0.is_null() { 0.0 } else { unsafe { *second_field.at(i) } };
                let c3 = if third_field.0.is_null() { 0.0 } else { unsafe { *third_field.at(i) } };
                for c in 0..3 {
                    let g = (mix[c][0] * a + mix[c][1] * b + mix[c][2] * c3) * (deep[low][c] + part * (deep[low + 1][c] - deep[low][c]));
                    p[c] = if view == 1 { 0.5 + g } else { max(0.0, p[c] + g) };
                }
            }
        }
    });
    0
}
static GRAINFROM_PARAMETERS: Shared<[Parameter; 8]> = Shared([
    layer(c"source", c"Grain Source", None),
    number(c"amount", c"Amount", 0.0, 400.0, 100.0, 1.0, Some(c" %"), None),
    number(c"size", c"Size", 25.0, 400.0, 100.0, 1.0, Some(c" %"), None),
    number(c"color", c"Color", 0.0, 200.0, 100.0, 1.0, Some(c" %"), None),
    toggle(c"missing", c"Only What's Missing", true, None),
    toggle(c"animated", c"Animated", true, None),
    number(c"seed", c"Seed", 0.0, 1000.0, 0.0, 1.0, None, None),
    choice(c"view", c"View", c"Final\nGrain\nWhere Measured", 3, 0),
]);

static GRAINFROM_HELP: Shared<[*const c_char; 8]> = Shared([
    c"The layer whose grain this one takes on: the filmed plate it is laid over, measured where it lies under this layer".as_ptr(),
    c"How deep the grain is against the plate's: 100% as deep".as_ptr(),
    c"How large each grain is against the plate's".as_ptr(),
    c"How much the grain differs from channel to channel against the plate's: 0% the same in all three, grey grain".as_ptr(),
    c"Measures this layer's own grain too and adds only what it lacks, so footage with grain of its own is not made grainier than the plate".as_ptr(),
    c"New grain every frame, as footage has; off, the same grain holds still".as_ptr(),
    c"Another pattern of grain, as deep and as large".as_ptr(),
    c"The layer with its grain; the grain alone over grey; or the plate, the blocks its grain was measured in left bright".as_ptr(),
]);


// ---- Fill Holes --------------------------------------------------------------------------
// What has been cut out of a shot -- a rig keyed away, a passer-by masked out
// with a Subtract mask, a logo cleared off a wall -- filled in again. A hole is
// wherever the layer is clearer than Hole Below inside its box; the room the
// raster has beyond the box is left as it is. The Edges Round It runs the
// colour round each hole into it from every side: a pyramid averages what is
// known down to coarser and coarser grids and draws it back up into what each
// finer grid lacked, smoothed at each level where nothing was known, so the
// colours meet evenly in the middle. Other Frames first lays the layer itself
// a frame on, a frame back, two on, two back and so on out to Frames Around
// under what is there (each moment as it reaches this effect,
// Context::layer_picture_at): where the thing cut out has moved away, what
// was behind it shows through, grain and all, and the edges fill whatever no
// moment shows. Grain lays noise matched to the picture's own, measured round
// the holes, over what the edges filled. Premultiplied: a hole's soft edge is
// made whole with the fill behind it.
const FH_FROM: usize = 0;
const FH_FRAMES: usize = 1;
const FH_BELOW: usize = 2;
const FH_GRAIN: usize = 3;
const FH_SHOW: usize = 4;
/// A place clearer than this is not whole yet: the fill makes it whole.
const FILL_WHOLE: f32 = 0.999;
unsafe extern "C" fn fill_holes_controls(v: *const f32, n: i32, parameter: i32) -> u32 {
    if parameter == FH_FRAMES as i32 && whole(value(values(v, n), FH_FROM, 0.0)) != 1 {
        return WFX_CONTROL_HIDDEN;
    }
    0
}
unsafe extern "C" fn fill_holes_varies(v: *const f32, n: i32) -> i32 {
    let v = values(v, n);
    i32::from(whole(value(v, FH_FROM, 0.0)) == 1 || value(v, FH_GRAIN, 0.0) > 0.0)
}
/// The layer's box is enough, but for the grain, which is counted from the
/// picture's own corner.
unsafe extern "C" fn fill_holes_reads(v: *const f32, n: i32, _scale: f64, _: *const Context) -> f64 {
    if value(values(v, n), FH_GRAIN, 0.0) > 0.0 { f64::INFINITY } else { 0.0 }
}
/// Columns [x0, x1) of rows [y0, y1).
#[derive(Clone, Copy)]
struct FillArea {
    x0: i32,
    y0: i32,
    x1: i32,
    y1: i32,
}
/// The places of `inside` not whole yet, bounded in `found`: false where there
/// are none.
fn fill_clear_area(rows: &Pixels, inside: &FillArea, context: &Context, found: &mut FillArea) -> bool {
    let count = inside.y1 - inside.y0;
    if count <= 0 || inside.x1 <= inside.x0 {
        return false;
    }
    let mut first = vec![inside.x1; count as usize];
    let mut last = vec![inside.x0 - 1; count as usize];
    let (first_slots, last_slots) = (Slots::new(&mut first), Slots::new(&mut last));
    for_rows(context, count, #[inline(always)] |begin, end| {
        for r in begin..end {
            // SAFETY: row of the picture, only read.
            let p = unsafe { std::slice::from_raw_parts(rows.row_ptr(inside.y0 + r) as *const f32, inside.x1 as usize * 4) };
            let mut a = inside.x1;
            let mut b = inside.x0 - 1;
            for x in inside.x0..inside.x1 {
                if p[x as usize * 4 + 3] < FILL_WHOLE {
                    a = min(a, x);
                    b = x;
                }
            }
            // SAFETY: this worker's row alone.
            unsafe {
                *first_slots.at(r as usize) = a;
                *last_slots.at(r as usize) = b;
            }
        }
    });
    let mut bound = FillArea { x0: inside.x1, y0: inside.y1, x1: inside.x0, y1: inside.y0 };
    let mut any = false;
    for r in 0..count {
        if last[r as usize] < first[r as usize] {
            continue;
        }
        any = true;
        bound.x0 = min(bound.x0, first[r as usize]);
        bound.x1 = max(bound.x1, last[r as usize] + 1);
        bound.y0 = min(bound.y0, inside.y0 + r);
        bound.y1 = max(bound.y1, inside.y0 + r + 1);
    }
    if any {
        *found = bound;
    }
    any
}
/// One level of the fill's pyramid: straight colour, three to a place, and how
/// much of each place is known, 0..1.
#[derive(Default)]
struct FillLevel {
    w: i32,
    h: i32,
    c: Vec<f32>,
    k: Vec<f32>,
}
/// A level's colour at a point between its places, in its own pixels.
#[inline(always)]
fn fill_coarse_at(g: &FillLevel, mut u: f64, mut t: f64, out: &mut [f32; 3]) {
    u = clamp(u, 0.0, f64::from(g.w - 1));
    t = clamp(t, 0.0, f64::from(g.h - 1));
    let x0 = min(trunc_f64_i32(u), g.w - 1);
    let y0 = min(trunc_f64_i32(t), g.h - 1);
    let x1 = min(x0 + 1, g.w - 1);
    let y1 = min(y0 + 1, g.h - 1);
    let tx = (u - f64::from(x0)) as f32;
    let ty = (t - f64::from(y0)) as f32;
    let w = g.w as usize;
    let a = &g.c[(y0 as usize * w + x0 as usize) * 3..];
    let b = &g.c[(y0 as usize * w + x1 as usize) * 3..];
    let c = &g.c[(y1 as usize * w + x0 as usize) * 3..];
    let d = &g.c[(y1 as usize * w + x1 as usize) * 3..];
    for i in 0..3 {
        out[i] = (a[i] * (1.0 - tx) + b[i] * tx) * (1.0 - ty) + (c[i] * (1.0 - tx) + d[i] * tx) * ty;
    }
}
/// Every place of `base` not wholly known filled from the known places round
/// it: the known colour averaged down a level at a time until a level is
/// wholly known (or a single place), then drawn back up into what each finer
/// level lacked. Where a level knew nothing at all its places are smoothed a
/// few times over, each the mean of the four round it, in order, so each reads
/// the ones before it already smoothed.
fn fill_from_edges(base: &mut FillLevel, context: &Context) {
    const RELAX: i32 = 6;
    let mut levels: Vec<FillLevel> = vec![std::mem::take(base)];
    while levels.last().map_or(false, |l| l.w > 1 || l.h > 1) {
        let f = levels.last().unwrap();
        let mut g = FillLevel { w: (f.w + 1) / 2, h: (f.h + 1) / 2, c: Vec::new(), k: Vec::new() };
        g.c = vec![0.0f32; g.w as usize * g.h as usize * 3];
        g.k = vec![0.0f32; g.w as usize * g.h as usize];
        let mut row_whole = vec![1u8; g.h as usize];
        {
            let (gc, gk) = (Shared32(g.c.as_mut_ptr()), Shared32(g.k.as_mut_ptr()));
            let row_slots = Slots::new(&mut row_whole);
            let gw = g.w;
            for_rows(context, g.h, #[inline(always)] |begin, end| {
                for y in begin..end {
                    let mut all = true;
                    for x in 0..gw {
                        let mut sum = [0.0f32; 3];
                        let mut known = 0.0f32;
                        for dy in 0..2 {
                            for dx in 0..2 {
                                let fx = 2 * x + dx;
                                let fy = 2 * y + dy;
                                if fx >= f.w || fy >= f.h {
                                    continue;
                                }
                                let i = fy as usize * f.w as usize + fx as usize;
                                let kk = f.k[i];
                                known += kk;
                                for ch in 0..3 {
                                    sum[ch] += kk * f.c[i * 3 + ch];
                                }
                            }
                        }
                        let o = y as usize * gw as usize + x as usize;
                        // SAFETY: place o of row y, this worker's alone.
                        unsafe {
                            if known > 0.0 {
                                for ch in 0..3 {
                                    *gc.at(o * 3 + ch) = sum[ch] / known;
                                }
                            }
                            *gk.at(o) = min(1.0, known);
                            all = all && *gk.at(o) >= 1.0;
                        }
                    }
                    // SAFETY: this worker's row alone.
                    unsafe { *row_slots.at(y as usize) = u8::from(all) };
                }
            });
        }
        let whole_level = row_whole.iter().all(|&b| b != 0);
        levels.push(g);
        if whole_level {
            break;
        }
    }
    for l in (0..levels.len() - 1).rev() {
        let (head, tail) = levels.split_at_mut(l + 1);
        let f = &mut head[l];
        let g = &tail[0];
        {
            let fc = Shared32(f.c.as_mut_ptr());
            let fk: &[f32] = &f.k;
            let fw = f.w;
            for_rows(context, f.h, #[inline(always)] |begin, end| {
                for y in begin..end {
                    for x in 0..fw {
                        let i = y as usize * fw as usize + x as usize;
                        let kk = fk[i];
                        if kk >= 1.0 {
                            continue;
                        }
                        let mut up = [0.0f32; 3];
                        fill_coarse_at(g, (f64::from(x) + 0.5) / 2.0 - 0.5, (f64::from(y) + 0.5) / 2.0 - 0.5, &mut up);
                        for ch in 0..3 {
                            // SAFETY: place i of row y, this worker's alone.
                            unsafe { *fc.at(i * 3 + ch) = kk * *fc.at(i * 3 + ch) + (1.0 - kk) * up[ch] };
                        }
                    }
                }
            });
        }
        let mut unknown: Vec<u32> = Vec::new();
        for i in 0..f.k.len() {
            if !(f.k[i] > 0.0) {
                unknown.push(i as u32);
            }
        }
        for _pass in 0..RELAX {
            for &i in &unknown {
                let x = (i % f.w as u32) as i32;
                let y = (i / f.w as u32) as i32;
                let mut sum = [0.0f32; 3];
                let mut count = 0i32;
                let nx = [x - 1, x + 1, x, x];
                let ny = [y, y, y - 1, y + 1];
                for q in 0..4 {
                    if nx[q] < 0 || ny[q] < 0 || nx[q] >= f.w || ny[q] >= f.h {
                        continue;
                    }
                    let j = ny[q] as usize * f.w as usize + nx[q] as usize;
                    for ch in 0..3 {
                        sum[ch] += f.c[j * 3 + ch];
                    }
                    count += 1;
                }
                if count > 0 {
                    for ch in 0..3 {
                        f.c[i as usize * 3 + ch] = sum[ch] / count as f32;
                    }
                }
            }
        }
    }
    *base = levels.into_iter().next().unwrap();
}
/// This layer `frames` from the moment drawn into `out`: false where the host
/// cannot give it.
unsafe fn fill_moment(raw: *const Context, context: &Context, frames: f64, out: *mut f32, width: i32) -> bool {
    match context.layer_picture_at {
        Some(at) => at(raw, frames, out.cast(), (width as usize * 16) as i32) != 0,
        None => false,
    }
}
/// Noise about 0 spread by about 1, near enough to a bell: four even draws
/// from one hash of the place, the frame and the channel, summed.
fn fill_noise(x: u32, y: u32, frame: u32, channel: u32) -> f32 {
    let mut h = x.wrapping_mul(0x8da6b343) ^ y.wrapping_mul(0xd8163841) ^ frame.wrapping_mul(0xcb1ab31f) ^ channel.wrapping_mul(0x165667b1);
    h ^= h >> 15;
    h = h.wrapping_mul(0x2c1b3c6d);
    h ^= h >> 12;
    h = h.wrapping_mul(0x297a2d39);
    h ^= h >> 15;
    let mut sum = 0.0f32;
    for _ in 0..4 {
        sum += (h & 0xff) as f32 / 255.0;
        h >>= 8;
    }
    (sum - 2.0) * 1.7320508
}
/// How much noise the whole places of `area` carry, each channel: how far each
/// differs from the mean of the four round it, the middle of those differences
/// (which edges and texture hardly move) read back as the noise's spread.
unsafe fn fill_grain_of(rows: &Pixels, area: &FillArea, spread: &mut [f32; 3]) {
    *spread = [0.0; 3];
    let w = area.x1 - area.x0;
    let h = area.y1 - area.y0;
    if w < 3 || h < 3 {
        return;
    }
    let count = (w - 2) as usize * (h - 2) as usize;
    let step = max(1usize, count / 65536);
    let mut d: [Vec<f32>; 3] = [Vec::new(), Vec::new(), Vec::new()];
    let mut at = 0usize;
    while at < count {
        let x = area.x0 + 1 + (at % (w - 2) as usize) as i32;
        let y = area.y0 + 1 + (at / (w - 2) as usize) as i32;
        let here = rows.row_ptr(y).add(x as usize * 4) as *const f32;
        let west = here.sub(4);
        let east = here.add(4);
        let north = rows.row_ptr(y - 1).add(x as usize * 4) as *const f32;
        let south = rows.row_ptr(y + 1).add(x as usize * 4) as *const f32;
        at += step;
        if *here.add(3) < FILL_WHOLE || *west.add(3) < FILL_WHOLE || *east.add(3) < FILL_WHOLE || *north.add(3) < FILL_WHOLE || *south.add(3) < FILL_WHOLE {
            continue;
        }
        for ch in 0..3 {
            d[ch].push((*here.add(ch) - 0.25 * (*west.add(ch) + *east.add(ch) + *north.add(ch) + *south.add(ch))).abs());
        }
    }
    if d[0].len() < 16 {
        return;
    }
    for ch in 0..3 {
        let middle = d[ch].len() / 2;
        d[ch].select_nth_unstable_by(middle, |a, b| a.total_cmp(b));
        // Noise spread by s spreads the difference by s * sqrt(1.25), the middle
        // of whose size lies at .6745 of that.
        spread[ch] = d[ch][middle] / (0.6745f32 * 1.118034f32);
    }
}
unsafe extern "C" fn fill_holes_process(
    pixels: *mut c_void,
    width: i32,
    height: i32,
    stride: i32,
    v: *const f32,
    n: i32,
    context: *const Context,
) -> i32 {
    let raw = context;
    let Some((v, context)) = begin(v, n, context) else {
        return 1;
    };
    if width < 1 || height < 1 {
        return 0;
    }
    let rows = Pixels::new(pixels, stride);
    let mut box_area = FillArea { x0: 0, y0: 0, x1: width, y1: height };
    if context.box_width > 0.0 && context.box_height > 0.0 {
        box_area.x0 = clamp(lround_f64(context.box_x), 0, width);
        box_area.y0 = clamp(lround_f64(context.box_y), 0, height);
        box_area.x1 = clamp(lround_f64(context.box_x + context.box_width), box_area.x0, width);
        box_area.y1 = clamp(lround_f64(context.box_y + context.box_height), box_area.y0, height);
    }
    let mut clear = FillArea { x0: 0, y0: 0, x1: 0, y1: 0 };
    if !fill_clear_area(&rows, &box_area, &context, &mut clear) {
        return 0;
    }
    // How clear each place was to begin with, for Show Filled.
    let show = value(v, FH_SHOW, 0.0) >= 0.5;
    let started = clear;
    let started_width = started.x1 - started.x0;
    let mut before: Vec<f32> = Vec::new();
    if show {
        before.resize(started_width as usize * (started.y1 - started.y0) as usize, 0.0);
        for y in started.y0..started.y1 {
            let p = rows.floats(y, started.x1 as usize * 4);
            for x in started.x0..started.x1 {
                before[(y - started.y0) as usize * started_width as usize + (x - started.x0) as usize] = p[x as usize * 4 + 3];
            }
        }
    }
    // Other Frames: the nearest moments first, each laid under what is there,
    // until nothing is left clear or the moments run out.
    let mut remaining = true;
    if whole(value(v, FH_FROM, 0.0)) == 1 {
        let around = clamp(lround(value(v, FH_FRAMES, 6.0)), 1, 30);
        let mut kept = Scratch::new(width as usize * height as usize * 4);
        let moment = Shared32(kept.as_mut_ptr());
        for step in 1..=2 * around {
            if !remaining {
                break;
            }
            let frames = if step % 2 != 0 { f64::from((step + 1) / 2) } else { -f64::from(step / 2) };
            if !fill_moment(raw, &context, frames, moment.0, width) {
                continue;
            }
            let at = clear;
            for_rows(&context, at.y1 - at.y0, #[inline(always)] |begin, end| {
                for r in begin..end {
                    // SAFETY: row at.y0 + r of the picture, this worker's alone; the moment is only read.
                    let p = unsafe { rows.floats(at.y0 + r, at.x1 as usize * 4) };
                    let m = unsafe { std::slice::from_raw_parts(moment.at((at.y0 + r) as usize * width as usize * 4), width as usize * 4) };
                    for x in at.x0..at.x1 {
                        let o = &mut p[x as usize * 4..x as usize * 4 + 4];
                        let rest = 1.0 - o[3];
                        if !(rest > 0.0) {
                            continue;
                        }
                        let s = &m[x as usize * 4..x as usize * 4 + 4];
                        for c in 0..4 {
                            o[c] += rest * s[c];
                        }
                    }
                }
            });
            let mut still = FillArea { x0: 0, y0: 0, x1: 0, y1: 0 };
            remaining = fill_clear_area(&rows, &at, &context, &mut still);
            if remaining {
                clear = still;
            }
        }
    }
    // The edges: the pyramid over the holes and room round them, known where at
    // least Hole Below; every place not whole yet made whole with its fill.
    if remaining {
        let below = clamp(value(v, FH_BELOW, 50.0), 1.0, 100.0) / 100.0;
        let margin = max(16, ((clear.x1 - clear.x0) + (clear.y1 - clear.y0)) / 2);
        let work = FillArea {
            x0: max(box_area.x0, clear.x0 - margin),
            y0: max(box_area.y0, clear.y0 - margin),
            x1: min(box_area.x1, clear.x1 + margin),
            y1: min(box_area.y1, clear.y1 + margin),
        };
        let mut base = FillLevel { w: work.x1 - work.x0, h: work.y1 - work.y0, c: Vec::new(), k: Vec::new() };
        base.c = vec![0.0f32; base.w as usize * base.h as usize * 3];
        base.k = vec![0.0f32; base.w as usize * base.h as usize];
        let mut row_knows = vec![0u8; base.h as usize];
        {
            let (bc, bk) = (Shared32(base.c.as_mut_ptr()), Shared32(base.k.as_mut_ptr()));
            let knows = Slots::new(&mut row_knows);
            let base_w = base.w;
            for_rows(&context, base.h, #[inline(always)] |begin, end| {
                for r in begin..end {
                    // SAFETY: row work.y0 + r of the picture, only read.
                    let p = unsafe { std::slice::from_raw_parts(rows.row_ptr(work.y0 + r) as *const f32, work.x1 as usize * 4) };
                    for x in work.x0..work.x1 {
                        let s = &p[x as usize * 4..x as usize * 4 + 4];
                        if !(s[3] >= below) {
                            continue;
                        }
                        let i = r as usize * base_w as usize + (x - work.x0) as usize;
                        // SAFETY: place i of row r, this worker's alone.
                        unsafe {
                            *bk.at(i) = 1.0;
                            for c in 0..3 {
                                *bc.at(i * 3 + c) = s[c] / s[3];
                            }
                            *knows.at(r as usize) = 1;
                        }
                    }
                }
            });
        }
        if row_knows.iter().any(|&b| b != 0) {
            fill_from_edges(&mut base, &context);
            let grain = clamp(value(v, FH_GRAIN, 0.0), 0.0, 200.0) / 100.0;
            let mut spread = [0.0f32; 3];
            if grain > 0.0 {
                fill_grain_of(&rows, &work, &mut spread);
            }
            let grainy = grain > 0.0 && (spread[0] > 0.0 || spread[1] > 0.0 || spread[2] > 0.0);
            let frame = ((context.frame + 0.5).floor() as i64) as u32;
            let base_w = base.w;
            let base_c = &base.c;
            for_rows(&context, base.h, #[inline(always)] |begin, end| {
                for r in begin..end {
                    // SAFETY: row work.y0 + r of the picture, this worker's alone.
                    let p = unsafe { rows.floats(work.y0 + r, work.x1 as usize * 4) };
                    for x in work.x0..work.x1 {
                        let o = &mut p[x as usize * 4..x as usize * 4 + 4];
                        if !(o[3] < FILL_WHOLE) {
                            continue;
                        }
                        let rest = 1.0 - o[3];
                        let i = r as usize * base_w as usize + (x - work.x0) as usize;
                        for c in 0..3 {
                            let mut add = base_c[i * 3 + c];
                            if grainy {
                                add += grain * spread[c] * fill_noise(x as u32, (work.y0 + r) as u32, frame, c as u32);
                            }
                            o[c] = max(0.0, o[c] + rest * add);
                        }
                        o[3] = 1.0;
                    }
                }
            });
        }
    }
    if show {
        let before = &before;
        for_rows(&context, started.y1 - started.y0, #[inline(always)] |begin, end| {
            for r in begin..end {
                // SAFETY: row started.y0 + r of the picture, this worker's alone.
                let p = unsafe { rows.floats(started.y0 + r, started.x1 as usize * 4) };
                for x in started.x0..started.x1 {
                    let shown = 0.35 * (1.0 - before[r as usize * started_width as usize + (x - started.x0) as usize]);
                    if !(shown > 0.0) {
                        continue;
                    }
                    let o = &mut p[x as usize * 4..x as usize * 4 + 4];
                    let mark = [1.0f32, 0.0, 1.0, 1.0];
                    for c in 0..4 {
                        o[c] += (mark[c] - o[c]) * shown;
                    }
                }
            }
        });
    }
    0
}
static FILLHOLES_PARAMETERS: Shared<[Parameter; 5]> = Shared([
    choice(c"from", c"Fill From", c"The Edges Round It\nOther Frames", 2, 0),
    number(c"frames", c"Frames Around", 1.0, 30.0, 6.0, 1.0, Some(c" frames"), None),
    number(c"below", c"Hole Below", 1.0, 100.0, 50.0, 1.0, Some(c" %"), None),
    number(c"grain", c"Grain", 0.0, 200.0, 0.0, 1.0, Some(c" %"), None),
    toggle(c"show", c"Show Filled", false, None),
]);

static FILLHOLES_HELP: Shared<[*const c_char; 5]> = Shared([
    c"The Edges Round It: each hole filled with the colours round it, running in from every side. Other Frames: the layer a frame on, a frame back, two on and so on laid under the holes first, so what was behind the thing cut out shows where it has moved away; the edges fill whatever none of them shows".as_ptr(),
    c"How many frames each way Other Frames looks, the nearest first".as_ptr(),
    c"How clear a place must be to count as part of a hole rather than picture to fill from".as_ptr(),
    c"Noise over what the edges filled, matched to the picture's own measured round the holes: 100% as strong".as_ptr(),
    c"Shows what was filled in magenta".as_ptr(),
]);


// ---- the pack ------------------------------------------------------------------------
const fn described(
    id: &'static std::ffi::CStr,
    name: &'static std::ffi::CStr,
    category: &'static std::ffi::CStr,
    flags: u32,
    parameters: &'static [Parameter],
    shader: &'static str,
    help: *const *const c_char,
) -> Effect {
    let mut e = Effect::new(id, name, category, 4, flags, parameters);
    e.shader = text(shader);
    e.flags |= wavy_sdk::WFX_CARD;
    e.help = help;
    e
}
/// A colour effect's process(), inert() and its span() for the 8-bit run of grades.
const fn grade<G: Grade>(mut e: Effect) -> Effect {
    e.process = Some(grade_process::<G>);
    e.inert = Some(grade_inert::<G>);
    e.prepare = Some(grade_prepare::<G>);
    e.span = Some(grade_span::<G>);
    e.release = Some(grade_release::<G>);
    e
}
const fn chroma_key() -> Effect {
    let mut e = described(
        c"chromaKey",
        c"Chroma Key",
        c"Keying",
        WFX_PER_PIXEL,
        &CHROMA_KEY_PARAMETERS.0,
        CHROMA_KEY_SHADER,
        CHROMA_KEY_HELP.0.as_ptr(),
    ).at_any_size();
    e.process = Some(chroma_key_process);
    e.control_state = Some(chroma_key_control_state);
    e
}
const fn luma_key() -> Effect {
    let mut e = described(c"lumaKey", c"Luma Key", c"Keying", WFX_PER_PIXEL, &LUMA_KEY_PARAMETERS.0, LUMA_KEY_SHADER, LUMA_KEY_HELP.0.as_ptr()).at_any_size();
    e.process = Some(luma_key_process);
    e
}
const fn matte_choker() -> Effect {
    let mut e = described(c"matteChoker", c"Matte Choker", c"Keying", 0, &CHOKE_PARAMETERS.0, CHOKE_SHADER, CHOKE_HELP.0.as_ptr()).halves().rounds_in_parts();
    e.process = Some(choke_process);
    e.inert = Some(choke_inert);
    e.reach = Some(choke_reach);
    e.reads = Some(choke_reads);
    e.shader_passes = Some(choke_shader_passes);
    e
}
const fn photo_filter() -> Effect {
    let mut e = grade::<PhotoFilter>(described(
        c"photoFilter",
        c"Photo Filter",
        c"Color Correction",
        WFX_PER_PIXEL,
        &PHOTO_FILTER_PARAMETERS.0,
        PHOTO_FILTER_SHADER,
        PHOTO_FILTER_HELP.0.as_ptr(),
    ).at_any_size().halves());
    e.control_state = Some(photo_filter_control_state);
    e
}
const fn channel_mixer() -> Effect {
    let mut e = grade::<ChannelMixer>(described(
        c"channelMixer",
        c"Channel Mixer",
        c"Color Correction",
        WFX_PER_PIXEL,
        &MIXER_PARAMETERS.0,
        MIXER_SHADER,
        MIXER_HELP.0.as_ptr(),
    ).at_any_size().halves());
    e.control_state = Some(mixer_control_state);
    e
}

const fn screen_key() -> Effect {
    let mut e = described(
        c"screenKey",
        c"Screen Key",
        c"Keying",
        WFX_PER_PIXEL,
        &SCREEN_KEY_PARAMETERS.0,
        SCREEN_KEY_SHADER,
        SCREEN_KEY_HELP.0.as_ptr(),
    ).at_any_size();
    e.process = Some(screen_key_process);
    e.inert = Some(screen_key_inert);
    e.control_state = Some(screen_key_control_state);
    e
}
const fn refine_matte() -> Effect {
    let mut e = Effect::new(c"refineMatte", c"Refine Matte", c"Keying", 4, WFX_WHOLE_LAYER, &REFINE_PARAMETERS.0);
    e.process = Some(refine_process);
    e.inert = Some(refine_inert);
    e.reads = Some(refine_reads);
    e.help = REFINE_HELP.0.as_ptr();
    e
}
const fn background_to_alpha() -> Effect {
    let mut e = described(
        c"backgroundToAlpha",
        c"Background to Alpha",
        c"Keying",
        WFX_PER_PIXEL,
        &BACKGROUND_PARAMETERS.0,
        BACKGROUND_SHADER,
        BACKGROUND_HELP.0.as_ptr(),
    ).at_any_size().halves();
    e.process = Some(background_to_alpha_process);
    e.inert = Some(background_to_alpha_inert);
    e
}

const fn wire_removal() -> Effect {
    let mut e = described(
        c"wireRemoval",
        c"Wire Removal",
        c"Keying",
        WFX_PREMULTIPLIED,
        &WIRE_PARAMETERS.0,
        WIRE_SHADER,
        WIRE_HELP.0.as_ptr(),
    ).halves().clear_beyond();
    e.process = Some(wire_process);
    e.inert = Some(wire_inert);
    e.reach = Some(wire_reach);
    e.reads = Some(wire_reads);
    e
}
const fn color_range() -> Effect {
    let mut e = described(
        c"colorRange",
        c"Color Range",
        c"Keying",
        WFX_PER_PIXEL,
        &RANGE_PARAMETERS.0,
        RANGE_SHADER,
        RANGE_HELP.0.as_ptr(),
    ).at_any_size();
    e.process = Some(color_range_process);
    e
}

const fn light_wrap() -> Effect {
    let mut e = Effect::new(c"lightWrap", c"Light Wrap", c"Compositing", 4, SEES_LAYERS | WFX_PREMULTIPLIED, &LIGHT_WRAP_PARAMETERS.0);
    e.process = Some(light_wrap_process);
    e.inert = Some(light_wrap_inert);
    e.reach = Some(light_wrap_reach);
    e.reads = Some(reads_like!(light_wrap_reach));
    e.help = LIGHT_WRAP_HELP.0.as_ptr();
    e
}
const fn difference_key() -> Effect {
    let mut e = Effect::new(c"differenceKey", c"Difference Key", c"Keying", 4, SEES_LAYERS, &DIFFERENCE_PARAMETERS.0);
    e.process = Some(difference_key_process);
    e.inert = Some(difference_key_inert);
    e.help = DIFFERENCE_HELP.0.as_ptr();
    e
}
const fn matte_from_layer() -> Effect {
    let mut e = Effect::new(c"matteFromLayer", c"Matte from Layer", c"Compositing", 4, SEES_LAYERS, &MATTE_PARAMETERS.0);
    e.process = Some(matte_from_layer_process);
    e.inert = Some(matte_from_layer_inert);
    e.help = MATTE_HELP.0.as_ptr();
    e
}
const fn blend_with_layer() -> Effect {
    let mut e = Effect::new(c"blendWithLayer", c"Blend with Layer", c"Compositing", 4, SEES_LAYERS, &BLEND_PARAMETERS.0);
    e.process = Some(blend_with_layer_process);
    e.inert = Some(blend_with_layer_inert);
    e.help = BLEND_HELP.0.as_ptr();
    e
}

const fn displace_by_layer() -> Effect {
    let mut e = Effect::new(c"displaceByLayer", c"Displace by Layer", c"Noise & Distort", 4, SEES_LAYERS | WFX_PREMULTIPLIED, &DISPLACE_PARAMETERS.0);
    e.process = Some(displace_by_layer_process);
    e.inert = Some(displace_by_layer_inert);
    e.reach = Some(displace_by_layer_reach);
    e.help = DISPLACE_HELP.0.as_ptr();
    e
}
const fn blur_by_layer() -> Effect {
    let mut e = Effect::new(c"blurByLayer", c"Blur by Layer", c"Blur & Sharpen", 4, SEES_LAYERS | WFX_PREMULTIPLIED, &BLURBY_PARAMETERS.0);
    e.process = Some(blur_by_layer_process);
    e.inert = Some(blur_by_layer_inert);
    e.reach = Some(blur_by_layer_reach);
    e.reads = Some(reads_like!(blur_by_layer_reach));
    e.help = BLURBY_HELP.0.as_ptr();
    e
}
const fn gradient_wipe() -> Effect {
    let mut e = Effect::new(c"gradientWipe", c"Gradient Wipe", c"Transition", 4, SEES_LAYERS, &GRADIENT_PARAMETERS.0);
    e.process = Some(gradient_wipe_process);
    e.inert = Some(gradient_wipe_inert);
    e.help = GRADIENT_HELP.0.as_ptr();
    e
}
const fn texturize() -> Effect {
    let mut e = Effect::new(c"texturize", c"Texturize", c"Stylize", 4, SEES_LAYERS | WFX_PREMULTIPLIED, &TEXTURIZE_PARAMETERS.0);
    e.process = Some(texturize_process);
    e.inert = Some(texturize_inert);
    e.help = TEXTURIZE_HELP.0.as_ptr();
    e
}
const fn stereo_3d() -> Effect {
    let mut e = Effect::new(c"stereo3d", c"Stereo 3D", c"Compositing", 4, SEES_LAYERS | WFX_PREMULTIPLIED, &STEREO_PARAMETERS.0);
    e.process = Some(stereo_process);
    e.inert = Some(stereo_inert);
    e.reach = Some(stereo_reach);
    e.help = STEREO_HELP.0.as_ptr();
    e
}

const fn fill_holes() -> Effect {
    let mut e = Effect::new(
        c"fillHoles",
        c"Fill Holes",
        c"Keying",
        4,
        WFX_PREMULTIPLIED | WFX_WHOLE_LAYER | WFX_SEES_TIMES | WFX_MOVES_ALONE,
        &FILLHOLES_PARAMETERS.0,
    );
    e.process = Some(fill_holes_process);
    e.varies = Some(fill_holes_varies);
    e.reads = Some(fill_holes_reads);
    e.help = FILLHOLES_HELP.0.as_ptr();
    e.control_state = Some(fill_holes_controls);
    e
}
const fn match_colors() -> Effect {
    let mut e = Effect::new(c"matchColors", c"Match Colors", c"Compositing", 4, SEES_LAYERS, &MATCH_PARAMETERS.0);
    e.process = Some(match_colors_process);
    e.inert = Some(match_colors_inert);
    // (The other layer is measured over all of the picture, past this one too.)
    e.reads = Some(reads_all);
    e.help = MATCH_HELP.0.as_ptr();
    e
}
const fn grain_from_layer() -> Effect {
    let mut e = Effect::new(c"grainFromLayer", c"Grain from Layer", c"Compositing", 4, SEES_LAYERS | WFX_MOVES_ALONE, &GRAINFROM_PARAMETERS.0);
    e.process = Some(grain_from_process);
    e.inert = Some(grain_from_inert);
    // (Measured in blocks counted from the picture's corner.)
    e.reads = Some(reads_all);
    e.varies = Some(grain_from_varies);
    e.help = GRAINFROM_HELP.0.as_ptr();
    e.control_state = Some(grain_from_control_state);
    e
}

static EFFECTS: Shared<[Effect; 27]> = Shared(wavy_sdk::going_by_the_box([
    chroma_key(),
    screen_key(),
    refine_matte(),
    luma_key(),
    background_to_alpha(),
    grade::<SpillRemover>(described(
        c"spillRemover",
        c"Spill Remover",
        c"Keying",
        WFX_PER_PIXEL,
        &SPILL_PARAMETERS.0,
        SPILL_SHADER,
        SPILL_HELP.0.as_ptr(),
    ).at_any_size().halves()),
    matte_choker(),
    grade::<Tritone>(described(
        c"tritone",
        c"Tritone",
        c"Color Correction",
        WFX_PER_PIXEL,
        &TRITONE_PARAMETERS.0,
        TRITONE_SHADER,
        TRITONE_HELP.0.as_ptr(),
    ).at_any_size().halves()),
    photo_filter(),
    channel_mixer(),
    grade::<ChangeColor>(described(
        c"changeColor",
        c"Change Color",
        c"Color Correction",
        WFX_PER_PIXEL,
        &CHANGE_PARAMETERS.0,
        CHANGE_SHADER,
        CHANGE_HELP.0.as_ptr(),
    ).at_any_size()),
    grade::<KeepOneColor>(described(
        c"keepOneColor",
        c"Keep One Color",
        c"Color Correction",
        WFX_PER_PIXEL,
        &KEEP_PARAMETERS.0,
        KEEP_SHADER,
        KEEP_HELP.0.as_ptr(),
    ).at_any_size()),
    wire_removal(),
    fill_holes(),
    color_range(),
    grade::<RemoveMatting>(described(
        c"removeColorMatting",
        c"Remove Color Matting",
        c"Keying",
        WFX_PER_PIXEL,
        &MATTING_PARAMETERS.0,
        MATTING_SHADER,
        MATTING_HELP.0.as_ptr(),
    ).at_any_size().halves()),
    light_wrap(),
    difference_key(),
    matte_from_layer(),
    blend_with_layer(),
    displace_by_layer(),
    blur_by_layer(),
    gradient_wipe(),
    texturize(),
    stereo_3d(),
    match_colors(),
    grain_from_layer(),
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
        c
    }

    /// The blur as it is meant, a pixel at a time.
    fn plain_blur(data: &mut [f32], width: usize, height: usize, channels: usize, radius: usize) {
        let inverse = 1.0 / (2 * radius + 1) as f64;
        let mut pass = |at: &dyn Fn(usize, usize) -> usize, lines: usize, length: usize| {
            for line in 0..lines {
                let given: Vec<f32> = (0..length).map(|i| data[at(line, i)]).collect();
                let mut sum: f64 = given.iter().take(radius).fold(0.0, |sum, v| sum + f64::from(*v));
                for i in 0..length {
                    sum += given.get(i + radius).map_or(0.0, |v| f64::from(*v));
                    sum -= if i > radius { f64::from(given[i - radius - 1]) } else { 0.0 };
                    data[at(line, i)] = (sum * inverse) as f32;
                }
            }
        };
        for _ in 0..3 {
            pass(&|line, i| (line / channels * width + i) * channels + line % channels, height * channels, width);
            pass(&|line, i| i * width * channels + line, width * channels, height);
        }
    }

    #[test]
    fn the_box_blur_is_the_plain_one() {
        for (width, height, channels, radius) in [(61usize, 47usize, 4usize, 5usize), (61, 47, 1, 60), (7, 90, 4, 11), (130, 3, 1, 2), (1, 1, 4, 1), (40, 40, 4, 200)] {
            let mut quick: Vec<f32> = (0..width * height * channels).map(|i| ((i * 7919 + 13) % 1000) as f32 / 999.0).collect();
            let mut plain = quick.clone();
            box_blur(Shared32(quick.as_mut_ptr()), width as i32, height as i32, channels, radius as i32, &context());
            plain_blur(&mut plain, width, height, channels, radius);
            assert!(quick.iter().zip(&plain).all(|(a, b)| a.to_bits() == b.to_bits()), "{width}x{height}, {channels} floats, {radius}");
        }
    }

    #[test]
    fn a_green_screen_goes_and_a_red_stays() {
        let mut picture = [0.0f32, 1.0, 0.0, 1.0, 1.0, 0.1, 0.1, 1.0];
        let said = unsafe { chroma_key_process(picture.as_mut_ptr().cast(), 2, 1, 32, null(), 0, &context()) };
        assert_eq!(said, 0);
        assert_eq!(picture[3], 0.0);
        assert!(picture[7] > 0.99);
    }

    #[test]
    fn the_choker_pulls_a_square_in() {
        let (w, h) = (12usize, 12usize);
        let mut picture = vec![0.0f32; w * h * 4];
        for y in 2..10 {
            for x in 2..10 {
                picture[(y * w + x) * 4..(y * w + x) * 4 + 4].copy_from_slice(&[1.0, 1.0, 1.0, 1.0]);
            }
        }
        let values = [2.0f32, 0.0];
        unsafe { choke_process(picture.as_mut_ptr().cast(), w as i32, h as i32, (w * 16) as i32, values.as_ptr(), 2, &context()) };
        assert_eq!(picture[(2 * w + 2) * 4 + 3], 0.0);
        assert_eq!(picture[(5 * w + 5) * 4 + 3], 1.0);
        assert_eq!(wfxEffectCount(), 27);
    }

    /// The plate a test's Grain Source names, drawn as the host draws one into
    /// this layer's raster: grain of its own, a little larger than a pixel, as
    /// it lies on the layer, over the layer's box and clear round it.
    unsafe extern "C" fn grainy_plate(raw: *const Context, _layer: i32, _placed: i32, out: *mut c_void, stride: i32) -> i32 {
        let c = &*raw;
        let (room_x, room_y) = (c.box_x as i32, c.box_y as i32);
        let draw = |x: i32, y: i32, k: u32| grain_noise(x, grain_hash(y as u32 ^ k.wrapping_mul(0x2545f491)));
        for y in 0..c.raster_height {
            let row = std::slice::from_raw_parts_mut(out.cast::<u8>().add(y as usize * stride as usize).cast::<f32>(), c.raster_width as usize * 4);
            for (x, p) in (0..c.raster_width).zip(row.chunks_exact_mut(4)) {
                let (lx, ly) = (x - room_x, y - room_y);
                if lx >= 0 && ly >= 0 && f64::from(lx) < c.box_width && f64::from(ly) < c.box_height {
                    for k in 0..3 {
                        let four = draw(lx, ly, k) + draw(lx + 1, ly, k) + draw(lx, ly + 1, k) + draw(lx + 1, ly + 1, k);
                        p[k as usize] = 0.5 + 0.02 * four;
                    }
                    p[3] = 1.0;
                } else {
                    p.fill(0.0);
                }
            }
        }
        1
    }

    /// Grain from Layer's grain lies on the layer: the same layer over the same
    /// plate, in a raster with more room round it, wears the same grain. (The
    /// room is a whole number of the blocks the plate's grain is measured in,
    /// so that the plate is measured alike too.)
    #[test]
    fn grain_from_layer_lies_on_the_layer_whatever_its_raster() {
        let (w, h) = (66, 50);
        // Size 100 % and 300 %, the second measuring this layer's own grain too;
        // Animated off, so the grain holds still.
        for (size, missing) in [(100.0f32, 0.0f32), (300.0, 1.0)] {
            let values = [0.0f32, 100.0, size, 100.0, missing, 0.0, 5.0, 0.0];
            let grained = |room: i32| {
                let (rw, rh) = (w + 2 * room, h + 2 * room);
                let mut c = context();
                (c.box_x, c.box_y, c.box_width, c.box_height) = (f64::from(room), f64::from(room), f64::from(w), f64::from(h));
                (c.raster_width, c.raster_height) = (rw, rh);
                c.layer_picture = Some(grainy_plate);
                let mut picture = [0.4f32, 0.5, 0.6, 1.0].repeat((rw * rh) as usize);
                let said = unsafe { grain_from_process(picture.as_mut_ptr().cast(), rw, rh, rw * 16, values.as_ptr(), 8, &c) };
                assert_eq!(said, 0);
                picture
            };
            let (room, more) = (0, GRAIN_BLOCK as i32);
            let (a, b) = (grained(room), grained(more));
            assert!(a.chunks_exact(4).any(|p| p[0] != 0.4), "no grain was laid at size {size}");
            let (wa, wb) = (w + 2 * room, w + 2 * more);
            for y in 0..h {
                for x in 0..w {
                    let pa = &a[(((y + room) * wa + x + room) * 4) as usize..][..4];
                    let pb = &b[(((y + more) * wb + x + more) * 4) as usize..][..4];
                    for k in 0..4 {
                        assert_eq!(pa[k].to_bits(), pb[k].to_bits(), "size {size}: ({x}, {y}) channel {k}");
                    }
                }
            }
        }
    }

    /// Grain made here is drawn by where each pixel lies on the layer, blurred
    /// or not: in a raster with seven pixels more room each way, the same.
    #[test]
    fn grain_made_here_is_drawn_on_the_layer() {
        let (w, h) = (31, 23);
        for sigma in [0.0, 1.3] {
            let kernel = grain_kernel(sigma);
            assert_eq!(kernel.radius > 0, sigma > 0.0);
            let field = |room: i32| {
                let (rw, rh) = (w + 2 * room, h + 2 * room);
                let mut c = context();
                (c.box_x, c.box_y, c.box_width, c.box_height) = (f64::from(room), f64::from(room), f64::from(w), f64::from(h));
                let mut out = vec![0.0f32; (rw * rh) as usize];
                grain_field(Shared32(out.as_mut_ptr()), rw, rh, &kernel, 0x1234_5678, middle_pixel(&c, rw, rh), &c);
                out
            };
            let (a, b) = (field(0), field(7));
            for y in 0..h {
                for x in 0..w {
                    let (pa, pb) = (a[(y * w + x) as usize], b[((y + 7) * (w + 14) + x + 7) as usize]);
                    assert_eq!(pa.to_bits(), pb.to_bits(), "sigma {sigma}: ({x}, {y})");
                }
            }
        }
    }

    #[test]
    fn a_hue_that_is_no_number_is_no_crash() {
        let mut out = [0.0f32; 3];
        from_hsl(Hsl { h: f32::NAN, s: 0.5, l: 0.5 }, &mut out);
        assert!(out.iter().any(|v| v.is_nan()));
    }
}
