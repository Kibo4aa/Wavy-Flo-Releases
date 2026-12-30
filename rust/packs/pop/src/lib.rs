//! Wavy-Pop.wfx: the look of an anime or Vocaloid music video -- Pattern,
//! Sunburst, Sparkles, Light Leak and TV Screen (plugins/pack_pop.cpp, moved
//! term for term). Pattern and Sunburst fill the layer they are on (a Fill
//! layer for the whole frame, or a title, filled with dots); Sparkles and
//! Light Leak lay light over it, clear parts included; TV Screen puts the
//! whole picture inside a rounded, slightly bulging screen.

use std::ffi::{c_char, c_void};

use wavy_sdk::each_row;
use wavy_sdk::{
    choice, clamp, color, divided, export_effects, for_rows, lround, lround_f64, max, max_list, min, number, raster_place, text,
    trunc_i32, value, values, Context, Effect, Parameter, Pixels, Scratch, Shared, Shared32, WFX_HEARS_SOUND, WFX_MOVES_ALONE, WFX_PER_PIXEL,
    WFX_PREMULTIPLIED, WFX_WHOLE_LAYER,
};

const TAU: f32 = 6.28318531;
const PI: f64 = std::f64::consts::PI;

#[derive(Clone, Copy)]
struct Rect {
    x: f32,
    y: f32,
    w: f32,
    h: f32,
}
/// The layer's box in raster pixels; the whole raster where the host gives none.
fn box_of(context: &Context, width: i32, height: i32) -> Rect {
    let (mut bx, mut by, mut bw, mut bh) = (context.box_x, context.box_y, context.box_width, context.box_height);
    if !(bw > 0.0 && bh > 0.0) {
        let place = raster_place(context, width, height);
        bx = 0.0;
        by = 0.0;
        bw = f64::from(place.width);
        bh = f64::from(place.height);
    }
    Rect { x: bx as f32, y: by as f32, w: bw as f32, h: bh as f32 }
}
#[inline(always)]
fn smooth01(t: f32) -> f32 {
    let t = clamp(t, 0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}
#[inline(always)]
fn scramble(mut h: u32) -> u32 {
    h ^= h >> 16;
    h = h.wrapping_mul(0x7feb352d);
    h ^= h >> 15;
    h = h.wrapping_mul(0x846ca68b);
    h ^= h >> 16;
    h
}
/// A number in [0, 1) that depends only on a cell, a seed and which number of
/// the cell's it is: the same on every frame and in every strip.
#[inline(always)]
fn hashed(a: i32, b: i32, seed: u32, which: u32) -> f32 {
    let h = scramble(
        (a as u32).wrapping_mul(0x9E3779B1)
            ^ scramble((b as u32).wrapping_mul(0x85EBCA6B).wrapping_add(which.wrapping_mul(0x27D4EB2F)))
            ^ scramble(seed.wrapping_add(0x165667B1)),
    );
    (h >> 8) as f32 / 16777216.0
}
#[derive(Clone, Copy)]
struct Colour {
    r: f32,
    g: f32,
    b: f32,
    a: f32,
}
fn colour_at(v: &[f32], index: usize, fallback: Colour) -> Colour {
    Colour {
        r: clamp(value(v, index, fallback.r), 0.0, 1.0),
        g: clamp(value(v, index + 1, fallback.g), 0.0, 1.0),
        b: clamp(value(v, index + 2, fallback.b), 0.0, 1.0),
        a: clamp(value(v, index + 3, fallback.a), 0.0, 1.0),
    }
}
fn whole(v: &[f32], index: usize, fallback: i32) -> i32 {
    lround(value(v, index, fallback as f32))
}
fn fract(x: f32) -> f32 {
    x - x.floor()
}
/// The scale the effects size by: the host's, or 1 where it gives none.
fn scale_of(context: &Context) -> f64 {
    if context.scale > 0.0 {
        context.scale
    } else {
        1.0
    }
}

// The helpers above, for the card: the same hash to the bit, the same box.
// The shaders take straight colour and give it back; the effects that work on
// premultiplied colour multiply it in and divide it out again themselves. An
// angle that turns with time is taken round to one turn first: the card's
// sine is only good near nought.
macro_rules! pop_glsl {
    () => {
        concat!(
            "uint popScramble(uint h){h^=h>>16u;h*=0x7feb352du;h^=h>>15u;h*=0x846ca68bu;h^=h>>16u;return h;}",
            "float popHashed(int a,int b,uint seed,uint which){uint h=popScramble(uint(a)*0x9E3779B1u^",
            "popScramble(uint(b)*0x85EBCA6Bu+which*0x27D4EB2Fu)^popScramble(seed+0x165667B1u));return float(h>>8u)/16777216.;}",
            "vec4 popBox(vec2 s){vec4 b=wavyBox;if(!(b.z>0.&&b.w>0.))b=vec4(0.,0.,s);return b;}",
            "int popWhole(float v){return int(v<0.?-floor(-v+.5):floor(v+.5));}",
            "float popSmooth(float t){t=clamp(t,0.,1.);return t*t*(3.-2.*t);}",
            "vec4 popStraight(vec4 d){return d.a>0.?vec4(d.rgb/d.a,d.a):vec4(0.);}",
            "float popTurn(float x){return 6.28318531*(x-floor(x));}"
        )
    };
}
// fill_with() below, for the card.
macro_rules! pop_fill_glsl {
    () => {
        concat!(
            "vec4 popFill(vec4 p,float cover,vec4 a,vec4 b,float opacity){if(p.a<=0.)return p;",
            "float pa=a.a*cover+b.a*(1.-cover);vec3 pre=a.rgb*a.a*cover+b.rgb*b.a*(1.-cover);",
            "float kept=1.-opacity;float alpha=opacity*pa+kept;if(alpha<=0.)return vec4(p.rgb,0.);",
            "return vec4((opacity*pre+kept*p.rgb)/alpha,p.a*alpha);}",
            "vec4 popColour(int i){return clamp(vec4(values[i],values[i+1],values[i+2],values[i+3]),0.,1.);}"
        )
    };
}

// Smooth noise for clouds of gas or vapour, for the card: the numbers at the
// corners the processor's table holds, eased and layered the same way.
macro_rules! pop_noise_glsl {
    () => {
        concat!(
            "float popNoise(vec2 q,uint seed){vec2 c=floor(q),f=q-c;int i=(int(c.x)+1048576)&127,j=(int(c.y)+1048576)&127;",
            "int i1=(i+1)&127,j1=(j+1)&127;float a=popHashed(i,j,seed,70u),b=popHashed(i1,j,seed,70u);",
            "float d=popHashed(i,j1,seed,70u),e=popHashed(i1,j1,seed,70u);vec2 s=f*f*(3.-2.*f);",
            "float top=a+(b-a)*s.x,bottom=d+(e-d)*s.x;return top+(bottom-top)*s.y;}",
            "float popLayered(vec2 q,int octaves,uint seed){float sum=0.,strength=1.,total=0.;",
            "for(int o=0;o<octaves;++o){sum+=strength*popNoise(q,seed);total+=strength;",
            "q=vec2(1.6*q.x-1.2*q.y+17.31,1.2*q.x+1.6*q.y+9.73);strength*=.5;}return sum/total;}"
        )
    };
}

mod bokeh;
use bokeh::*;

mod impact;
use impact::*;
mod doodle;
use doodle::*;
mod oldfilm;
use oldfilm::*;
mod vhs;
use vhs::*;
mod neonfloor;
use neonfloor::*;
mod ballgrid;
use ballgrid::*;
mod star;
use star::*;
mod deepglow;
use deepglow::*;
mod holo;
use holo::*;
mod constellation;
use constellation::*;
mod neonsign;
use neonsign::*;
mod stage;
use stage::*;
mod fireworks;
use fireworks::*;
mod aurora;
use aurora::*;
mod nebula;
use nebula::*;
mod sky;
use sky::*;
mod fur;
use fur::*;
/// A drawn picture laid into the layer: where the layer is, its colours
/// become the picture's (by Opacity), and where the picture is clear the layer
/// is too. Straight colour in and out; `cover` is how much of colour A shows.
#[inline(always)]
fn fill_with(p: &mut [f32], cover: f32, a: &Colour, b: &Colour, opacity: f32) {
    let own = p[3];
    if own <= 0.0 {
        return;
    }
    let pa = a.a * cover + b.a * (1.0 - cover);
    let pre = [
        a.r * a.a * cover + b.r * b.a * (1.0 - cover),
        a.g * a.a * cover + b.g * b.a * (1.0 - cover),
        a.b * a.a * cover + b.b * b.a * (1.0 - cover),
    ];
    let kept = 1.0 - opacity;
    let alpha = opacity * pa + kept;
    if alpha <= 0.0 {
        p[3] = 0.0;
        return;
    }
    for c in 0..3 {
        p[c] = (opacity * pre[c] + kept * p[c]) / alpha;
    }
    p[3] = own * alpha;
}

/// What every process() shares: the context read, the depth checked.
unsafe fn begin<'a>(v: *const f32, n: i32, context: *const Context) -> Option<(&'a [f32], Context)> {
    let context = Context::read(context)?;
    if context.depth != 32 {
        return None;
    }
    Some((values(v, n), context))
}

// ---- Pattern -------------------------------------------------------------------------
// Polka dots, stripes, a checkerboard, graph paper, diamonds or hearts, in two
// colours, any size and angle, able to scroll by itself. Colour B clear leaves
// only the pattern: a title made of dots.
const PAT_TYPE: usize = 0;
const PAT_A: usize = 1;
const PAT_B: usize = PAT_A + 4;
const PAT_SIZE: usize = PAT_B + 4;
const PAT_ANGLE: usize = PAT_SIZE + 1;
const PAT_THICKNESS: usize = PAT_SIZE + 2;
const PAT_SCROLL_X: usize = PAT_SIZE + 3;
const PAT_SCROLL_Y: usize = PAT_SIZE + 4;
const PAT_SOFTNESS: usize = PAT_SIZE + 5;
const PAT_OPACITY: usize = PAT_SIZE + 6;
unsafe extern "C" fn pattern_inert(v: *const f32, n: i32) -> i32 {
    i32::from(clamp(divided(values(v, n), PAT_OPACITY, 100.0, 100.0), 0.0, 1.0) <= 0.0)
}
unsafe extern "C" fn pattern_varies(v: *const f32, n: i32) -> i32 {
    let v = values(v, n);
    i32::from(value(v, PAT_SCROLL_X, 0.0).abs() > 1e-6 || value(v, PAT_SCROLL_Y, 0.0).abs() > 1e-6)
}
/// How much of colour A shows at (u, v), in cells; `aa` is half a pixel, in cells.
#[inline(always)]
fn pattern_cover(kind: i32, u: f32, v: f32, thick: f32, aa: f32) -> f32 {
    let (fu, fv) = (fract(u), fract(v));
    let edge = |distance: f32| 1.0 - smooth01(distance / (2.0 * aa) + 0.5); // inside where distance < 0
    match kind {
        1 => edge((fu - 0.5).abs() - thick * 0.5), // stripes, across u
        2 => {
            // checkerboard: a square wave each way, softened over a pixel
            let square = |x: f32| clamp((0.25 - (fract(x * 0.5) - 0.5).abs()) * 2.0 / (2.0 * aa), -1.0, 1.0);
            0.5 + 0.5 * square(u) * square(v)
        }
        3 => {
            // graph paper: lines along every cell edge
            let half = thick * 0.125;
            let (du, dv) = (min(fu, 1.0 - fu), min(fv, 1.0 - fv));
            max(edge(du - half), edge(dv - half))
        }
        4 => edge(((fu - 0.5).abs() + (fv - 0.5).abs() - thick * 0.5) * 0.7071), // diamonds
        5 => {
            // hearts
            let s = max(0.05f32, thick * 0.55);
            let heart = |x: f32, y: f32| {
                let x = (x - 0.5) / s * 1.15;
                let y = -(y - 0.5) / s * 1.15 + 0.15;
                let q = x * x + y * y - 1.0;
                q * q * q - x * x * y * y * y
            };
            let (h, e) = (heart(fu, fv), 0.002f32);
            let gx = (heart(fu + e, fv) - heart(fu - e, fv)) / (2.0 * e);
            let gy = (heart(fu, fv + e) - heart(fu, fv - e)) / (2.0 * e);
            edge(h / max(1e-4f32, (gx * gx + gy * gy).sqrt()))
        }
        _ => {
            // dots
            let (du, dv) = (fu - 0.5, fv - 0.5);
            edge((du * du + dv * dv).sqrt() - thick * 0.5)
        }
    }
}
unsafe extern "C" fn pattern_process(
    pixels: *mut c_void,
    width: i32,
    height: i32,
    stride: i32,
    v: *const f32,
    n: i32,
    context: *const Context,
) -> i32 {
    let Some((v, context)) = begin(v, n, context) else { return 1 };
    let opacity = clamp(divided(v, PAT_OPACITY, 100.0, 100.0), 0.0, 1.0);
    if opacity <= 0.0 {
        return 0;
    }
    let kind = clamp(whole(v, PAT_TYPE, 0), 0, 5);
    let a = colour_at(v, PAT_A, Colour { r: 1.0, g: 1.0, b: 1.0, a: 1.0 });
    let b = colour_at(v, PAT_B, Colour { r: 1.0, g: 0.45, b: 0.62, a: 1.0 });
    let scale = scale_of(&context);
    let size = max(1.0, clamp(f64::from(value(v, PAT_SIZE, 40.0)), 2.0, 2000.0) * scale) as f32;
    let angle = f64::from(value(v, PAT_ANGLE, 0.0)) * PI / 180.0;
    let (cs, sn) = (angle.cos() as f32, angle.sin() as f32);
    let thick = clamp(divided(v, PAT_THICKNESS, 50.0, 100.0), 0.0, 1.0);
    let aa = max(0.5f32, clamp(value(v, PAT_SOFTNESS, 1.0), 0.0, 200.0) * scale as f32 * 0.5) / size;
    let shift_x = (f64::from(value(v, PAT_SCROLL_X, 0.0)) * scale * context.seconds / f64::from(size)) as f32;
    let shift_y = (f64::from(value(v, PAT_SCROLL_Y, 0.0)) * scale * context.seconds / f64::from(size)) as f32;
    let bx = box_of(&context, width, height);
    let place = raster_place(&context, width, height);
    // Measured from the box's middle -- a dot, a square, a diamond sits right
    // in the middle of the layer -- so the pattern stays put on the layer
    // however much room the raster has round it.
    let (cx, cy) = (bx.x + bx.w / 2.0, bx.y + bx.h / 2.0);
    each_row(Pixels::new(pixels, stride), width, height, &context, #[inline(always)] |y, row| {
        let py = (place.y + y) as f32 + 0.5 - cy;
        let (py_sn, py_cs) = (py * sn, py * cs);
        for (x, p) in (0..width).zip(row.chunks_exact_mut(4)) {
            if p[3] <= 0.0 {
                continue;
            }
            let px = (place.x + x) as f32 + 0.5 - cx;
            let u = (px * cs + py_sn) / size - shift_x + 0.5;
            let w = (-px * sn + py_cs) / size - shift_y + 0.5;
            fill_with(p, pattern_cover(kind, u, w, thick, aa), &a, &b, opacity);
        }
    });
    0
}
static PATTERN_PARAMETERS: Shared<[Parameter; 10]> = Shared([
    choice(c"type", c"Pattern", c"Dots\nStripes\nCheckerboard\nGraph Paper\nDiamonds\nHearts", 6, 0),
    color(c"colorA", c"Colour A", 1.0, 1.0, 1.0, 1.0),
    color(c"colorB", c"Colour B", 1.0, 0.45, 0.62, 1.0),
    number(c"size", c"Size", 2.0, 2000.0, 40.0, 1.0, Some(c" px"), None),
    number(c"angle", c"Angle", -3600.0, 3600.0, 0.0, 1.0, Some(c"\u{b0}"), None),
    number(c"thickness", c"Thickness", 0.0, 100.0, 50.0, 1.0, Some(c" %"), None),
    number(c"scrollX", c"Scroll Across", -5000.0, 5000.0, 0.0, 1.0, Some(c" px/s"), None),
    number(c"scrollY", c"Scroll Down", -5000.0, 5000.0, 0.0, 1.0, Some(c" px/s"), None),
    number(c"softness", c"Softness", 0.0, 200.0, 1.0, 0.1, Some(c" px"), None),
    number(c"opacity", c"Opacity", 0.0, 100.0, 100.0, 1.0, Some(c" %"), None),
]);
static PATTERN_HELP: Shared<[*const c_char; 10]> = Shared([
    c"What is drawn".as_ptr(),
    c"The pattern's colour (dots, stripes, lines...)".as_ptr(),
    c"The colour between (clear for the pattern alone)".as_ptr(),
    c"How big one repeat is, in layer pixels".as_ptr(),
    c"How the pattern is turned".as_ptr(),
    c"How much of each repeat Colour A takes".as_ptr(),
    c"How fast the pattern slides across, by itself".as_ptr(),
    c"How fast the pattern slides down, by itself".as_ptr(),
    c"How soft the pattern's edges are".as_ptr(),
    c"How much of the layer's own colour the pattern replaces".as_ptr(),
]);
const PATTERN_SHADER: &str = concat!(
    pop_glsl!(),
    pop_fill_glsl!(),
    "float patEdge(float d,float aa){return 1.-popSmooth(d/(2.*aa)+.5);}",
    "float patSquare(float x,float aa){float f=x*.5;return clamp((.25-abs(f-floor(f)-.5))*2./(2.*aa),-1.,1.);}",
    "float patHeart(float x,float y,float s){x=(x-.5)/s*1.15;y=-(y-.5)/s*1.15+.15;float q=x*x+y*y-1.;return q*q*q-x*x*y*y*y;}",
    "float patCover(int type,float u,float v,float thick,float aa){float fu=u-floor(u),fv=v-floor(v);",
    "if(type==1)return patEdge(abs(fu-.5)-thick*.5,aa);",
    "if(type==2)return .5+.5*patSquare(u,aa)*patSquare(v,aa);",
    "if(type==3){float h=thick*.125;return max(patEdge(min(fu,1.-fu)-h,aa),patEdge(min(fv,1.-fv)-h,aa));}",
    "if(type==4)return patEdge((abs(fu-.5)+abs(fv-.5)-thick*.5)*.7071,aa);",
    "if(type==5){float s=max(.05,thick*.55);float h=patHeart(fu,fv,s),e=.002;",
    "float gx=(patHeart(fu+e,fv,s)-patHeart(fu-e,fv,s))/(2.*e),gy=(patHeart(fu,fv+e,s)-patHeart(fu,fv-e,s))/(2.*e);",
    "return patEdge(h/max(1e-4,sqrt(gx*gx+gy*gy)),aa);}",
    "float du=fu-.5,dv=fv-.5;return patEdge(sqrt(du*du+dv*dv)-thick*.5,aa);}",
    "vec4 wavyEffect(vec4 v,vec2 p,vec2 s){",
    "float opacity=clamp(values[15]/100.,0.,1.);if(opacity<=0.||v.a<=0.)return v;",
    "int type=clamp(popWhole(values[0]),0,5);float scale=wavyScale>0.?wavyScale:1.;",
    "float size=max(1.,clamp(values[9],2.,2000.)*scale);",
    "float angle=mod(values[10],360.)*3.14159265358979/180.;float cs=cos(angle),sn=sin(angle);",
    "float thick=clamp(values[11]/100.,0.,1.);float aa=max(.5,clamp(values[14],0.,200.)*scale*.5)/size;",
    "float shiftX=values[12]*scale*wavySeconds/size,shiftY=values[13]*scale*wavySeconds/size;",
    "vec4 box=popBox(s);vec2 d=p-(box.xy+box.zw/2.);",
    "float u=(d.x*cs+d.y*sn)/size-shiftX+.5,w=(-d.x*sn+d.y*cs)/size-shiftY+.5;",
    "return popFill(v,patCover(type,u,w,thick,aa),popColour(1),popColour(5),opacity);}\0"
);

// ---- Sunburst ------------------------------------------------------------------------
// Rays of two colours round a point, the burst behind a hero in a chorus,
// turning by itself; Twist curls them into a spiral, Fade melts them away from
// the middle out.
const SUN_RAYS: usize = 0;
const SUN_A: usize = 1;
const SUN_B: usize = SUN_A + 4;
const SUN_CENTRE_X: usize = SUN_B + 4;
const SUN_CENTRE_Y: usize = SUN_CENTRE_X + 1;
const SUN_ANGLE: usize = SUN_CENTRE_X + 2;
const SUN_SPIN: usize = SUN_CENTRE_X + 3;
const SUN_TWIST: usize = SUN_CENTRE_X + 4;
const SUN_FADE: usize = SUN_CENTRE_X + 5;
const SUN_OPACITY: usize = SUN_CENTRE_X + 6;
unsafe extern "C" fn sun_inert(v: *const f32, n: i32) -> i32 {
    i32::from(clamp(divided(values(v, n), SUN_OPACITY, 100.0, 100.0), 0.0, 1.0) <= 0.0)
}
unsafe extern "C" fn sun_varies(v: *const f32, n: i32) -> i32 {
    i32::from(value(values(v, n), SUN_SPIN, 20.0).abs() > 1e-6)
}
unsafe extern "C" fn sun_process(
    pixels: *mut c_void,
    width: i32,
    height: i32,
    stride: i32,
    v: *const f32,
    n: i32,
    context: *const Context,
) -> i32 {
    let Some((v, context)) = begin(v, n, context) else { return 1 };
    let opacity = clamp(divided(v, SUN_OPACITY, 100.0, 100.0), 0.0, 1.0);
    if opacity <= 0.0 {
        return 0;
    }
    let rays = clamp(whole(v, SUN_RAYS, 16), 2, 200) as f32;
    let a = colour_at(v, SUN_A, Colour { r: 1.0, g: 0.82, b: 0.3, a: 1.0 });
    let b = colour_at(v, SUN_B, Colour { r: 1.0, g: 0.93, b: 0.55, a: 1.0 });
    let bx = box_of(&context, width, height);
    let cx = bx.x + bx.w * clamp(divided(v, SUN_CENTRE_X, 50.0, 100.0), -1.0, 2.0);
    let cy = bx.y + bx.h * clamp(divided(v, SUN_CENTRE_Y, 50.0, 100.0), -1.0, 2.0);
    let turn = (f64::from(value(v, SUN_ANGLE, 0.0)) + f64::from(value(v, SUN_SPIN, 20.0)) * context.seconds) / 360.0;
    let start = (turn - turn.floor()) as f32;
    let scale = scale_of(&context);
    // Degrees of curl per 100 layer pixels out.
    let twist = (f64::from(value(v, SUN_TWIST, 0.0)) / 360.0 / (100.0 * scale)) as f32;
    let fade = clamp(divided(v, SUN_FADE, 0.0, 100.0), 0.0, 1.0);
    let reach = max(1.0f32, bx.w.hypot(bx.h) / 2.0);
    let place = raster_place(&context, width, height);
    each_row(Pixels::new(pixels, stride), width, height, &context, #[inline(always)] |y, row| {
        let dy = (place.y + y) as f32 + 0.5 - cy;
        for (x, p) in (0..width).zip(row.chunks_exact_mut(4)) {
            if p[3] <= 0.0 {
                continue;
            }
            let dx = (place.x + x) as f32 + 0.5 - cx;
            let r = (dx * dx + dy * dy).sqrt();
            // Around the middle in turns, then in rays: A on the first half of
            // each, the first one starting at Angle (0 is to the right).
            let around = dy.atan2(dx) / TAU + start + twist * r;
            let s = fract(around * rays);
            // Half a pixel, measured round the circle at this distance, in rays.
            let aa = max(1e-4f32, rays / (TAU * max(r, 0.5)) * 0.5);
            let d = (s - 0.25).abs() - 0.25; // inside A where negative
            let mut cover = 1.0 - smooth01(d / (2.0 * aa) + 0.5);
            if r < 2.0 {
                cover = 0.5; // the very middle is both
            }
            if fade > 0.0 {
                cover *= 1.0 - smooth01(r / (reach * max(0.02f32, 1.0 - fade + 0.02)));
            }
            fill_with(p, cover, &a, &b, opacity);
        }
    });
    0
}
static SUN_PARAMETERS: Shared<[Parameter; 10]> = Shared([
    number(c"rays", c"Rays", 2.0, 200.0, 16.0, 1.0, None, None),
    color(c"colorA", c"Colour A", 1.0, 0.82, 0.3, 1.0),
    color(c"colorB", c"Colour B", 1.0, 0.93, 0.55, 1.0),
    number(c"centerX", c"Center X", -100.0, 200.0, 50.0, 0.5, Some(c" %"), None),
    number(c"centerY", c"Center Y", -100.0, 200.0, 50.0, 0.5, Some(c" %"), None),
    number(c"angle", c"Angle", -3600.0, 3600.0, 0.0, 1.0, Some(c"\u{b0}"), None),
    number(c"spin", c"Spin", -720.0, 720.0, 20.0, 1.0, Some(c"\u{b0}/s"), None),
    number(c"twist", c"Twist", -720.0, 720.0, 0.0, 1.0, Some(c"\u{b0}"), None),
    number(c"fade", c"Fade", 0.0, 100.0, 0.0, 1.0, Some(c" %"), None),
    number(c"opacity", c"Opacity", 0.0, 100.0, 100.0, 1.0, Some(c" %"), None),
]);
static SUN_HELP: Shared<[*const c_char; 10]> = Shared([
    c"How many rays of each colour".as_ptr(),
    c"The rays' colour".as_ptr(),
    c"The colour between the rays".as_ptr(),
    c"Where the middle is, across the layer".as_ptr(),
    c"Where the middle is, down the layer".as_ptr(),
    c"How the rays are turned".as_ptr(),
    c"How fast they turn by themselves, degrees a second".as_ptr(),
    c"How much they curl, degrees per 100 pixels out".as_ptr(),
    c"How soon the rays melt into Colour B going out".as_ptr(),
    c"How much of the layer's own colour the burst replaces".as_ptr(),
]);
// On the card. Angle is taken round to one turn before Spin's time is added,
// so a big Angle costs no precision; a whole turn more or less from the arc
// tangent moves every ray by a whole ray, which changes nothing.
const SUN_SHADER: &str = concat!(
    pop_glsl!(),
    pop_fill_glsl!(),
    "vec4 wavyEffect(vec4 v,vec2 p,vec2 s){",
    "float opacity=clamp(values[15]/100.,0.,1.);if(opacity<=0.||v.a<=0.)return v;",
    "float rays=float(clamp(popWhole(values[0]),2,200));vec4 box=popBox(s);",
    "float cx=box.x+box.z*clamp(values[9]/100.,-1.,2.),cy=box.y+box.w*clamp(values[10]/100.,-1.,2.);",
    "float turn=mod(values[11],360.)/360.+values[12]*wavySeconds/360.;float start=turn-floor(turn);",
    "float scale=wavyScale>0.?wavyScale:1.;float twist=values[13]/360./(100.*scale);",
    "float fade=clamp(values[14]/100.,0.,1.);float reach=max(1.,length(box.zw)/2.);",
    "float dx=p.x-cx,dy=p.y-cy;float r=sqrt(dx*dx+dy*dy);float cover=.5;",
    "if(r>=2.){float t=(atan(dy,dx)/6.28318531+start+twist*r)*rays;float ray=t-floor(t);",
    "float aa=max(1e-4,rays/(6.28318531*max(r,.5))*.5);cover=1.-popSmooth((abs(ray-.25)-.25)/(2.*aa)+.5);}",
    "if(fade>0.)cover*=1.-popSmooth(r/(reach*max(.02,1.-fade+.02)));",
    "return popFill(v,cover,popColour(1),popColour(5),opacity);}\0"
);

// ---- Sparkles ------------------------------------------------------------------------
// Four-pointed glints scattered over the layer and twinkling, each in its own
// time: the sparkle round an idol, the shine on a title. One may sit in each
// cell of a grid laid over the box, so a pixel only asks the cells near it.
const SPARK_COUNT: usize = 0;
const SPARK_SIZE: usize = 1;
const SPARK_VARIATION: usize = 2;
const SPARK_COLOUR: usize = 3;
const SPARK_TWINKLE: usize = SPARK_COLOUR + 4;
const SPARK_GLOW: usize = SPARK_TWINKLE + 1;
const SPARK_SEED: usize = SPARK_TWINKLE + 2;
const SPARK_ANGLE: usize = SPARK_TWINKLE + 3;
const SPARK_INTENSITY: usize = SPARK_TWINKLE + 4;
unsafe extern "C" fn spark_inert(v: *const f32, n: i32) -> i32 {
    i32::from(clamp(divided(values(v, n), SPARK_INTENSITY, 100.0, 100.0), 0.0, 4.0) <= 0.0)
}
unsafe extern "C" fn spark_varies(v: *const f32, n: i32) -> i32 {
    i32::from(value(values(v, n), SPARK_TWINKLE, 1.5).abs() > 1e-6)
}
#[derive(Clone, Copy, Default)]
struct Spark {
    x: f32,
    y: f32,
    size: f32,
    light: f32,
}
unsafe extern "C" fn spark_process(
    pixels: *mut c_void,
    width: i32,
    height: i32,
    stride: i32,
    v: *const f32,
    n: i32,
    context: *const Context,
) -> i32 {
    let Some((v, context)) = begin(v, n, context) else { return 1 };
    let intensity = clamp(divided(v, SPARK_INTENSITY, 100.0, 100.0), 0.0, 4.0);
    if intensity <= 0.0 {
        return 0;
    }
    let bx = box_of(&context, width, height);
    if bx.w < 1.0 || bx.h < 1.0 {
        return 0;
    }
    let count = clamp(whole(v, SPARK_COUNT, 40), 1, 2000);
    let scale = scale_of(&context);
    let size = max(1.0, clamp(f64::from(value(v, SPARK_SIZE, 28.0)), 1.0, 1000.0) * scale) as f32;
    let variation = clamp(divided(v, SPARK_VARIATION, 60.0, 100.0), 0.0, 1.0);
    let colour = colour_at(v, SPARK_COLOUR, Colour { r: 1.0, g: 1.0, b: 1.0, a: 1.0 });
    let twinkle = value(v, SPARK_TWINKLE, 1.5);
    let glow = clamp(divided(v, SPARK_GLOW, 50.0, 100.0), 0.0, 2.0);
    let seed = max(0, whole(v, SPARK_SEED, 1)) as u32;
    let angle = f64::from(value(v, SPARK_ANGLE, 0.0)) * PI / 180.0;
    let (cs, sn) = (angle.cos() as f32, angle.sin() as f32);
    let across = max(1, lround_f64((f64::from(count) * f64::from(bx.w) / f64::from(bx.h)).sqrt()));
    let down = max(1, lround_f64(f64::from(count) / f64::from(across)));
    let (cell_w, cell_h) = (bx.w / across as f32, bx.h / down as f32);
    let seconds = context.seconds as f32;
    let place = raster_place(&context, width, height);
    // Every cell's sparkle worked out once, before the rows.
    let make = |i: i32, j: i32| {
        let mut s = Spark {
            x: bx.x + (i as f32 + 0.15 + 0.7 * hashed(i, j, seed, 1)) * cell_w,
            y: bx.y + (j as f32 + 0.15 + 0.7 * hashed(i, j, seed, 2)) * cell_h,
            size: size * (1.0 - variation * hashed(i, j, seed, 3)),
            light: 0.0,
        };
        let phase = hashed(i, j, seed, 4);
        let rate = 0.6 + 0.8 * hashed(i, j, seed, 5);
        if twinkle.abs() > 1e-6 {
            let wave = max(0.0f32, (TAU * (seconds * twinkle * rate + phase)).sin());
            s.light = wave * wave;
        } else {
            s.light = 0.4 + 0.6 * phase;
        }
        s
    };
    let mut sparks = vec![Spark::default(); across as usize * down as usize];
    for j in 0..down {
        for i in 0..across {
            sparks[j as usize * across as usize + i as usize] = make(i, j);
        }
    }
    let sparks = &sparks;
    each_row(Pixels::new(pixels, stride), width, height, &context, #[inline(always)] |y, row| {
        let py = (place.y + y) as f32 + 0.5;
        let j0 = max(0, trunc_i32(((py - size - bx.y) / cell_h).floor()));
        let j1 = min(down - 1, trunc_i32(((py + size - bx.y) / cell_h).floor()));
        if j0 > j1 {
            return;
        }
        for (x, d) in (0..width).zip(row.chunks_exact_mut(4)) {
            let px = (place.x + x) as f32 + 0.5;
            let i0 = max(0, trunc_i32(((px - size - bx.x) / cell_w).floor()));
            let i1 = min(across - 1, trunc_i32(((px + size - bx.x) / cell_w).floor()));
            let mut light = 0.0f32;
            // The cells near this pixel, a row of the grid at a time (none
            // when i0 is past i1).
            let cells = if i0 <= i1 { i0 as usize..i1 as usize + 1 } else { 0..0 };
            for j in j0..=j1 {
                let grid_row = j as usize * across as usize;
                for s in &sparks[grid_row + cells.start..grid_row + cells.end] {
                    if s.light <= 0.0 {
                        continue;
                    }
                    let (ox, oy) = (px - s.x, py - s.y);
                    if ox.abs() > s.size || oy.abs() > s.size {
                        continue;
                    }
                    // Turned by Angle, then the four rays along the axes.
                    let ax = (ox * cs + oy * sn).abs();
                    let ay = (-ox * sn + oy * cs).abs();
                    let thin = max(0.7f32, s.size * 0.035);
                    let thin2 = thin * thin;
                    let ray = |along: f32, across: f32| {
                        let t = max(0.0f32, 1.0 - along / s.size);
                        t * t * t * (-(across * across) / thin2).exp()
                    };
                    let d2 = (ox * ox + oy * oy) / (s.size * s.size);
                    let core = (-d2 / 0.006f32).exp();
                    let halo = glow * 0.45 * (-d2 / 0.05f32).exp();
                    light += s.light * (ray(ax, ay) + ray(ay, ax) + core + halo);
                }
            }
            if light <= 0.0 {
                continue;
            }
            let light = min(1.0f32, light * intensity * colour.a);
            // Light added: premultiplied, so it shows over clear parts too.
            d[0] = min(1.0f32, d[0] + colour.r * light);
            d[1] = min(1.0f32, d[1] + colour.g * light);
            d[2] = min(1.0f32, d[2] + colour.b * light);
            d[3] = min(1.0f32, max_list(&[d[3], d[0], d[1], d[2]]));
        }
    });
    0
}
const SPARK_SHADER: &str = concat!(
    pop_glsl!(),
    "vec4 wavyEffect(vec4 v,vec2 p,vec2 s){",
    "float intensity=clamp(values[11]/100.,0.,4.);if(intensity<=0.)return v;",
    "vec4 box=popBox(s);if(box.z<1.||box.w<1.)return v;",
    "int count=clamp(popWhole(values[0]),1,2000);float scale=wavyScale>0.?wavyScale:1.;",
    "float size=max(1.,clamp(values[1],1.,1000.)*scale);float variation=clamp(values[2]/100.,0.,1.);",
    "vec4 colour=clamp(vec4(values[3],values[4],values[5],values[6]),0.,1.);float twinkle=values[7];",
    "float glow=clamp(values[8]/100.,0.,2.);uint seed=uint(max(0,popWhole(values[9])));",
    "float angle=values[10]*3.14159265358979/180.;float cs=cos(angle),sn=sin(angle);",
    "int across=max(1,popWhole(sqrt(float(count)*box.z/box.w)));int down=max(1,popWhole(float(count)/float(across)));",
    "float cellW=box.z/float(across),cellH=box.w/float(down);",
    "int j0=max(0,int(floor((p.y-size-box.y)/cellH))),j1=min(down-1,int(floor((p.y+size-box.y)/cellH)));",
    "int i0=max(0,int(floor((p.x-size-box.x)/cellW))),i1=min(across-1,int(floor((p.x+size-box.x)/cellW)));",
    "float light=0.;",
    "for(int j=j0;j<=j1;++j)for(int i=i0;i<=i1;++i){",
    "float sx=box.x+(float(i)+.15+.7*popHashed(i,j,seed,1u))*cellW,sy=box.y+(float(j)+.15+.7*popHashed(i,j,seed,2u))*cellH;",
    "float ssize=size*(1.-variation*popHashed(i,j,seed,3u));",
    "float phase=popHashed(i,j,seed,4u),rate=.6+.8*popHashed(i,j,seed,5u);float slight;",
    "if(abs(twinkle)>1e-6){float wave=max(0.,sin(popTurn(wavySeconds*twinkle*rate+phase)));slight=wave*wave;}",
    "else slight=.4+.6*phase;",
    "if(slight<=0.)continue;float ox=p.x-sx,oy=p.y-sy;if(abs(ox)>ssize||abs(oy)>ssize)continue;",
    "float ax=abs(ox*cs+oy*sn),ay=abs(-ox*sn+oy*cs);float thin=max(.7,ssize*.035);",
    "float t1=max(0.,1.-ax/ssize),t2=max(0.,1.-ay/ssize);",
    "float rays=t1*t1*t1*exp(-(ay*ay)/(thin*thin))+t2*t2*t2*exp(-(ax*ax)/(thin*thin));",
    "float d2=(ox*ox+oy*oy)/(ssize*ssize);",
    "light+=slight*(rays+exp(-d2/.006)+glow*.45*exp(-d2/.05));}",
    "if(light<=0.)return v.a>0.?v:vec4(0.);",
    "vec4 d=vec4(v.rgb*v.a,v.a);light=min(1.,light*intensity*colour.a);",
    "d.rgb=min(vec3(1.),d.rgb+colour.rgb*light);d.a=min(1.,max(max(d.a,d.r),max(d.g,d.b)));",
    "return popStraight(d);}\0"
);
static SPARK_PARAMETERS: Shared<[Parameter; 9]> = Shared([
    number(c"count", c"Count", 1.0, 2000.0, 40.0, 1.0, None, None),
    number(c"size", c"Size", 1.0, 1000.0, 28.0, 0.5, Some(c" px"), None),
    number(c"variation", c"Size Variation", 0.0, 100.0, 60.0, 1.0, Some(c" %"), None),
    color(c"color", c"Colour", 1.0, 1.0, 1.0, 1.0),
    number(c"twinkle", c"Twinkle", -20.0, 20.0, 1.5, 0.05, Some(c" /s"), None),
    number(c"glow", c"Glow", 0.0, 200.0, 50.0, 1.0, Some(c" %"), None),
    number(c"seed", c"Seed", 0.0, 100000.0, 1.0, 1.0, None, None),
    number(c"angle", c"Angle", -3600.0, 3600.0, 0.0, 1.0, Some(c"\u{b0}"), None),
    number(c"intensity", c"Intensity", 0.0, 400.0, 100.0, 1.0, Some(c" %"), None),
]);
static SPARK_HELP: Shared<[*const c_char; 9]> = Shared([
    c"About how many sparkles there are".as_ptr(),
    c"How long a sparkle's rays reach, in layer pixels".as_ptr(),
    c"How much smaller some are than others".as_ptr(),
    c"The sparkles' colour".as_ptr(),
    c"How many times a second each twinkles (0 holds them lit)".as_ptr(),
    c"The soft light round each one".as_ptr(),
    c"Another scatter of sparkles".as_ptr(),
    c"How the sparkles' rays are turned".as_ptr(),
    c"How bright they are".as_ptr(),
]);

// ---- Light Leak ----------------------------------------------------------------------
// Warm light bleeding in, as through the side of an old camera: a few soft
// patches of colour drifting slowly across, screened over the layer.
const LEAK_INTENSITY: usize = 0;
const LEAK_A: usize = 1;
const LEAK_B: usize = LEAK_A + 4;
const LEAK_SIZE: usize = LEAK_B + 4;
const LEAK_SPEED: usize = LEAK_SIZE + 1;
const LEAK_SEED: usize = LEAK_SIZE + 2;
unsafe extern "C" fn leak_inert(v: *const f32, n: i32) -> i32 {
    i32::from(clamp(divided(values(v, n), LEAK_INTENSITY, 70.0, 100.0), 0.0, 2.0) <= 0.0)
}
unsafe extern "C" fn leak_varies(v: *const f32, n: i32) -> i32 {
    i32::from(value(values(v, n), LEAK_SPEED, 0.15).abs() > 1e-6)
}
#[derive(Clone, Copy)]
struct Patch {
    x: f32,
    y: f32,
    radius: f32,
    weight: f32,
    colour: Colour,
}
unsafe extern "C" fn leak_process(
    pixels: *mut c_void,
    width: i32,
    height: i32,
    stride: i32,
    v: *const f32,
    n: i32,
    context: *const Context,
) -> i32 {
    let Some((v, context)) = begin(v, n, context) else { return 1 };
    let intensity = clamp(divided(v, LEAK_INTENSITY, 70.0, 100.0), 0.0, 2.0);
    if intensity <= 0.0 {
        return 0;
    }
    let a = colour_at(v, LEAK_A, Colour { r: 1.0, g: 0.55, b: 0.2, a: 1.0 });
    let b = colour_at(v, LEAK_B, Colour { r: 1.0, g: 0.25, b: 0.55, a: 1.0 });
    let bx = box_of(&context, width, height);
    let size = clamp(divided(v, LEAK_SIZE, 45.0, 100.0), 0.02, 3.0) * bx.w.hypot(bx.h) / 2.0;
    let speed = f64::from(value(v, LEAK_SPEED, 0.15));
    let seed = max(0, whole(v, LEAK_SEED, 1)) as u32;
    let tau = f64::from(TAU);
    let patches: [Patch; 3] = std::array::from_fn(|k| {
        let k = k as i32;
        let t = context.seconds * speed;
        let along = t * (0.7 + 0.25 * f64::from(k)) + f64::from(hashed(k, 7, seed, 1));
        let down = t * (0.5 + 0.2 * f64::from(k)) + f64::from(hashed(k, 7, seed, 2));
        Patch {
            x: bx.x + bx.w * (0.5 + 0.55 * (tau * along).sin()) as f32,
            y: bx.y + bx.h * (0.5 + 0.45 * (tau * down).cos()) as f32,
            radius: size * (0.6 + 0.5 * hashed(k, 7, seed, 3)),
            weight: 0.55 + 0.45 * ((tau * (t * 0.9 + f64::from(hashed(k, 7, seed, 4)))).sin() * 0.5 + 0.5) as f32,
            colour: if k == 1 { b } else { a },
        }
    });
    let place = raster_place(&context, width, height);
    // A round patch's falloff is its falloff across times its falloff down, so
    // each column's share is worked out once for all rows, and a pixel is
    // three multiplies a patch instead of an exp.
    let w = width.max(0) as usize;
    let mut across = vec![0.0f32; w * 3];
    for (k, patch) in patches.iter().enumerate() {
        for (x, share) in across[k * w..(k + 1) * w].iter_mut().enumerate() {
            let dx = ((place.x + x as i32) as f32 + 0.5 - patch.x) / patch.radius;
            *share = (-dx * dx * 1.6).exp();
        }
    }
    let across = &across;
    each_row(Pixels::new(pixels, stride), width, height, &context, #[inline(always)] |y, row| {
        let py = (place.y + y) as f32 + 0.5;
        let mut down = [[0.0f32; 3]; 3];
        for (k, patch) in patches.iter().enumerate() {
            let dy = (py - patch.y) / patch.radius;
            let weight = patch.weight * (-dy * dy * 1.6).exp() * patch.colour.a;
            down[k] = [patch.colour.r * weight, patch.colour.g * weight, patch.colour.b * weight];
        }
        let (first, rest) = across.split_at(w);
        let (second, third) = rest.split_at(w);
        for (((d, &a0), &a1), &a2) in row.chunks_exact_mut(4).zip(first).zip(second).zip(third) {
            let mut light = [0.0f32; 3];
            for (share, a) in down.iter().zip([a0, a1, a2]) {
                light[0] += share[0] * a;
                light[1] += share[1] * a;
                light[2] += share[2] * a;
            }
            for c in 0..3 {
                let l = min(1.0f32, light[c] * intensity);
                d[c] = d[c] + l * (1.0 - d[c]); // screened over what is there
            }
            d[3] = min(1.0f32, max_list(&[d[3], d[0], d[1], d[2]]));
        }
    });
    0
}
const LEAK_SHADER: &str = concat!(
    pop_glsl!(),
    "vec4 wavyEffect(vec4 v,vec2 p,vec2 s){",
    "float intensity=clamp(values[0]/100.,0.,2.);if(intensity<=0.)return v;",
    "vec4 ca=clamp(vec4(values[1],values[2],values[3],values[4]),0.,1.),cb=clamp(vec4(values[5],values[6],values[7],values[8]),0.,1.);",
    "vec4 box=popBox(s);float size=clamp(values[9]/100.,.02,3.)*length(box.zw)/2.;",
    "float speed=values[10];uint seed=uint(max(0,popWhole(values[11])));float t=wavySeconds*speed;",
    "vec3 light=vec3(0.);",
    "for(int k=0;k<3;++k){",
    "float along=t*(.7+.25*float(k))+popHashed(k,7,seed,1u),down=t*(.5+.2*float(k))+popHashed(k,7,seed,2u);",
    "float x=box.x+box.z*(.5+.55*sin(popTurn(along))),y=box.y+box.w*(.5+.45*cos(popTurn(down)));",
    "float radius=size*(.6+.5*popHashed(k,7,seed,3u));",
    "float weight=.55+.45*(sin(popTurn(t*.9+popHashed(k,7,seed,4u)))*.5+.5);",
    "vec4 c=k==1?cb:ca;float dx=(p.x-x)/radius,dy=(p.y-y)/radius;",
    "light+=c.rgb*(weight*exp(-dy*dy*1.6)*c.a)*exp(-dx*dx*1.6);}",
    "vec4 d=vec4(v.rgb*v.a,v.a);vec3 l=min(vec3(1.),light*intensity);d.rgb=d.rgb+l*(1.-d.rgb);",
    "d.a=min(1.,max(max(d.a,d.r),max(d.g,d.b)));return popStraight(d);}\0"
);
static LEAK_PARAMETERS: Shared<[Parameter; 6]> = Shared([
    number(c"intensity", c"Intensity", 0.0, 200.0, 70.0, 1.0, Some(c" %"), None),
    color(c"colorA", c"Colour A", 1.0, 0.55, 0.2, 1.0),
    color(c"colorB", c"Colour B", 1.0, 0.25, 0.55, 1.0),
    number(c"size", c"Size", 2.0, 300.0, 45.0, 1.0, Some(c" %"), None),
    number(c"speed", c"Drift", -5.0, 5.0, 0.15, 0.01, Some(c" /s"), None),
    number(c"seed", c"Seed", 0.0, 100000.0, 1.0, 1.0, None, None),
]);
static LEAK_HELP: Shared<[*const c_char; 6]> = Shared([
    c"How strong the light is".as_ptr(),
    c"The warm light's colour".as_ptr(),
    c"The second patch's colour".as_ptr(),
    c"How big the patches are, against the layer".as_ptr(),
    c"How fast they drift (0 holds them still)".as_ptr(),
    c"Another arrangement of the patches".as_ptr(),
]);

// ---- TV Screen ------------------------------------------------------------------------
// The whole picture shown on an old television: inside a rounded screen set in
// a coloured frame, bulging a little toward the viewer, darker toward its rim.
const TV_BORDER: usize = 0;
const TV_ROUNDNESS: usize = 1;
const TV_CURVE: usize = 2;
const TV_SHADE: usize = 3;
const TV_SHADE_WIDTH: usize = 4;
const TV_FRAME: usize = 5;
unsafe extern "C" fn tv_inert(_v: *const f32, _n: i32) -> i32 {
    0
}
unsafe extern "C" fn tv_process(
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
    let bx = box_of(&context, width, height);
    if bx.w < 2.0 || bx.h < 2.0 {
        return 0;
    }
    let shorter = min(bx.w, bx.h);
    let border = clamp(divided(v, TV_BORDER, 7.0, 100.0), 0.0, 0.45) * shorter;
    let hx = max(1.0f32, bx.w / 2.0 - border);
    let hy = max(1.0f32, bx.h / 2.0 - border);
    let corner = clamp(divided(v, TV_ROUNDNESS, 35.0, 100.0), 0.0, 1.0) * min(hx, hy);
    let curve = clamp(divided(v, TV_CURVE, 25.0, 100.0), 0.0, 1.0) * 0.3;
    let shade = clamp(divided(v, TV_SHADE, 40.0, 100.0), 0.0, 1.0);
    let shade_width = max(1.0f32, clamp(divided(v, TV_SHADE_WIDTH, 10.0, 100.0), 0.0, 1.0) * min(hx, hy));
    let frame = colour_at(v, TV_FRAME, Colour { r: 0.91, g: 0.36, b: 0.2, a: 1.0 });
    let (cx, cy) = (bx.x + bx.w / 2.0, bx.y + bx.h / 2.0);
    let (w, h) = (width as usize, height as usize);
    let line = w * 4;
    let mut kept = Scratch::new(line * h);
    let rows = Pixels::new(pixels, stride);
    let copy = Shared32(kept.as_mut_ptr());
    for_rows(&context, height, #[inline(always)] |begin, end| {
        for y in begin..end {
            // SAFETY: row y of the host's picture and of the copy, this worker's alone.
            unsafe {
                std::ptr::copy_nonoverlapping(rows.floats(y, line).as_ptr(), copy.at(y as usize * line), line);
            }
        }
    });
    let source = kept.as_slice();
    let sample = {
        #[inline(always)]
        |sx: f32, sy: f32, out: &mut [f32; 4]| {
            let (sx, sy) = (sx - 0.5, sy - 0.5);
            let (x0, y0) = (trunc_i32(sx.floor()), trunc_i32(sy.floor()));
            let (fx, fy) = (sx - x0 as f32, sy - y0 as f32);
            let weights = [(1.0 - fx) * (1.0 - fy), fx * (1.0 - fy), (1.0 - fx) * fy, fx * fy];
            if x0 >= 0 && y0 >= 0 && x0.wrapping_add(1) < width && y0.wrapping_add(1) < height {
                let at = y0 as usize * line + x0 as usize * 4;
                // Two pixels of this row and two of the next: always there, as just checked.
                if let (Some(a), Some(b)) = (source[at..].first_chunk::<8>(), source[at + line..].first_chunk::<8>()) {
                    for c in 0..4 {
                        out[c] = a[c] * weights[0] + a[4 + c] * weights[1] + b[c] * weights[2] + b[4 + c] * weights[3];
                    }
                }
                return;
            }
            let xs = [x0, x0.wrapping_add(1), x0, x0.wrapping_add(1)];
            let ys = [y0, y0, y0.wrapping_add(1), y0.wrapping_add(1)];
            *out = [0.0; 4];
            for k in 0..4 {
                if xs[k] < 0 || ys[k] < 0 || xs[k] >= width || ys[k] >= height {
                    continue;
                }
                let t = &source[ys[k] as usize * line + xs[k] as usize * 4..];
                for c in 0..4 {
                    out[c] += t[c] * weights[k];
                }
            }
        }
    };
    let frame_rgb = [frame.r, frame.g, frame.b];
    each_row(rows, width, height, &context, #[inline(always)] |y, row| {
        let py = y as f32 + 0.5;
        for (x, o) in (0..width).zip(row.chunks_exact_mut(4)) {
            let px = x as f32 + 0.5;
            // Outside the layer's box there is no set.
            if px < bx.x || py < bx.y || px > bx.x + bx.w || py > bx.y + bx.h {
                o.copy_from_slice(&[0.0; 4]);
                continue;
            }
            let (qx, qy) = (px - cx, py - cy);
            // How far outside the rounded screen (negative inside). Away from
            // the corners that is just the nearer side.
            let ex = qx.abs() - (hx - corner);
            let ey = qy.abs() - (hy - corner);
            let outside = if ex <= 0.0 || ey <= 0.0 { max(ex, ey) - corner } else { (ex * ex + ey * ey).sqrt() - corner };
            let cover = clamp(0.5 - outside, 0.0, 1.0);
            let mut screen = [0.0f32; 4];
            if cover > 0.0 {
                // The whole picture fills the screen, magnified a little in the
                // middle as the glass bulges.
                let (u, w) = (qx / hx, qy / hy);
                let bulge = 1.0 - curve * (1.0 - min(1.0f32, (u * u + w * w) * 0.5));
                sample(cx + u * bulge * bx.w / 2.0, cy + w * bulge * bx.h / 2.0, &mut screen);
                let dark = shade * (1.0 - smooth01(-outside / shade_width));
                for value in screen.iter_mut().take(3) {
                    *value *= 1.0 - dark;
                }
            }
            for c in 0..3 {
                o[c] = screen[c] * cover + frame_rgb[c] * frame.a * (1.0 - cover);
            }
            o[3] = screen[3] * cover + frame.a * (1.0 - cover);
        }
    });
    0
}
const TV_SHADER: &str = concat!(
    pop_glsl!(),
    "vec4 tvTexel(int x,int y){vec4 t=wavyPixel(ivec2(x,y));return vec4(t.rgb*t.a,t.a);}",
    "vec4 tvSample(float sx,float sy){sx-=.5;sy-=.5;int x0=int(floor(sx)),y0=int(floor(sy));",
    "float fx=sx-float(x0),fy=sy-float(y0);",
    "return tvTexel(x0,y0)*((1.-fx)*(1.-fy))+tvTexel(x0+1,y0)*(fx*(1.-fy))+tvTexel(x0,y0+1)*((1.-fx)*fy)+tvTexel(x0+1,y0+1)*(fx*fy);}",
    "vec4 wavyEffect(vec4 v,vec2 p,vec2 s){",
    "vec4 box=popBox(s);if(box.z<2.||box.w<2.)return v;",
    "if(p.x<box.x||p.y<box.y||p.x>box.x+box.z||p.y>box.y+box.w)return vec4(0.);",
    "float shorter=min(box.z,box.w);float border=clamp(values[0]/100.,0.,.45)*shorter;",
    "float hx=max(1.,box.z/2.-border),hy=max(1.,box.w/2.-border);",
    "float corner=clamp(values[1]/100.,0.,1.)*min(hx,hy);float curve=clamp(values[2]/100.,0.,1.)*.3;",
    "float shade=clamp(values[3]/100.,0.,1.);float shadeWidth=max(1.,clamp(values[4]/100.,0.,1.)*min(hx,hy));",
    "vec4 frame=clamp(vec4(values[5],values[6],values[7],values[8]),0.,1.);",
    "float cx=box.x+box.z/2.,cy=box.y+box.w/2.;float qx=p.x-cx,qy=p.y-cy;",
    "float ex=abs(qx)-(hx-corner),ey=abs(qy)-(hy-corner);",
    "float outside=(ex<=0.||ey<=0.)?max(ex,ey)-corner:sqrt(ex*ex+ey*ey)-corner;",
    "float cover=clamp(.5-outside,0.,1.);vec4 screen=vec4(0.);",
    "if(cover>0.){float u=qx/hx,w=qy/hy;float bulge=1.-curve*(1.-min(1.,(u*u+w*w)*.5));",
    "screen=tvSample(cx+u*bulge*box.z/2.,cy+w*bulge*box.w/2.);",
    "float dark=shade*(1.-popSmooth(-outside/shadeWidth));screen.rgb*=1.-dark;}",
    "vec4 o=vec4(screen.rgb*cover+frame.rgb*frame.a*(1.-cover),screen.a*cover+frame.a*(1.-cover));",
    "return popStraight(o);}\0"
);
static TV_PARAMETERS: Shared<[Parameter; 6]> = Shared([
    number(c"border", c"Border", 0.0, 45.0, 7.0, 0.5, Some(c" %"), None),
    number(c"roundness", c"Roundness", 0.0, 100.0, 35.0, 1.0, Some(c" %"), None),
    number(c"curve", c"Curve", 0.0, 100.0, 25.0, 1.0, Some(c" %"), None),
    number(c"shade", c"Edge Shade", 0.0, 100.0, 40.0, 1.0, Some(c" %"), None),
    number(c"shadeWidth", c"Shade Width", 0.0, 100.0, 10.0, 1.0, Some(c" %"), None),
    color(c"frame", c"Frame Colour", 0.91, 0.36, 0.2, 1.0),
]);
static TV_HELP: Shared<[*const c_char; 6]> = Shared([
    c"How wide the frame round the screen is".as_ptr(),
    c"How round the screen's corners are".as_ptr(),
    c"How much the glass bulges toward the viewer".as_ptr(),
    c"How much darker the screen is toward its rim".as_ptr(),
    c"How far in from the rim the darkening reaches".as_ptr(),
    c"The frame's colour (clear for none)".as_ptr(),
]);

// ---- the pack ---------------------------------------------------------------
#[allow(clippy::too_many_arguments)]
const fn effect(
    id: &'static std::ffi::CStr,
    category: &'static std::ffi::CStr,
    flags: u32,
    parameters: &'static [Parameter],
    process: wavy_sdk::Process,
    inert: wavy_sdk::Inert,
    varies: Option<wavy_sdk::Inert>,
    shader: &'static str,
    help: *const *const c_char,
) -> Effect {
    let mut e = Effect::new(id, id, category, 4, flags, parameters);
    e.process = Some(process);
    e.inert = Some(inert);
    e.varies = varies;
    e.shader = text(shader);
    e.flags |= wavy_sdk::WFX_CARD;
    e.help = help;
    e
}

static EFFECTS: Shared<[Effect; 23]> = Shared(wavy_sdk::going_by_the_box([
    effect(
        c"Pattern",
        c"Generate",
        WFX_PER_PIXEL | WFX_MOVES_ALONE,
        &PATTERN_PARAMETERS.0,
        pattern_process,
        pattern_inert,
        Some(pattern_varies),
        PATTERN_SHADER,
        PATTERN_HELP.0.as_ptr(),
    ).at_any_size().halves(),
    effect(
        c"Sunburst",
        c"Generate",
        WFX_PER_PIXEL | WFX_MOVES_ALONE,
        &SUN_PARAMETERS.0,
        sun_process,
        sun_inert,
        Some(sun_varies),
        SUN_SHADER,
        SUN_HELP.0.as_ptr(),
    ).at_any_size().halves(),
    effect(
        c"Sparkles",
        c"Music Video",
        WFX_PER_PIXEL | WFX_MOVES_ALONE | WFX_PREMULTIPLIED,
        &SPARK_PARAMETERS.0,
        spark_process,
        spark_inert,
        Some(spark_varies),
        SPARK_SHADER,
        SPARK_HELP.0.as_ptr(),
    ).halves(),
    Effect {
        name: c"Bokeh Lights".as_ptr(),
        control_state: Some(bokeh_controls),
        ..effect(
            c"bokehLights",
            c"Music Video",
            WFX_PER_PIXEL | WFX_MOVES_ALONE | WFX_PREMULTIPLIED,
            &BOKEH_PARAMETERS.0,
            bokeh_process,
            bokeh_inert,
            Some(bokeh_varies),
            BOKEH_SHADER,
            BOKEH_HELP.0.as_ptr(),
        ).at_any_size_inside().halves()
    },
    effect(
        c"Light Leak",
        c"Music Video",
        WFX_PER_PIXEL | WFX_MOVES_ALONE | WFX_PREMULTIPLIED,
        &LEAK_PARAMETERS.0,
        leak_process,
        leak_inert,
        Some(leak_varies),
        LEAK_SHADER,
        LEAK_HELP.0.as_ptr(),
    ).at_any_size_inside().halves(),
    effect(
        c"TV Screen",
        c"Music Video",
        WFX_PREMULTIPLIED | WFX_WHOLE_LAYER,
        &TV_PARAMETERS.0,
        tv_process,
        tv_inert,
        None,
        TV_SHADER,
        TV_HELP.0.as_ptr(),
    ).at_any_size_inside().halves(),
    Effect {
        name: c"Doodle Fill".as_ptr(),
        reach: Some(doodle_reach),
        shader: std::ptr::null(),
        ..effect(
            c"Doodle Fill",
            c"Generate",
            WFX_WHOLE_LAYER | WFX_PREMULTIPLIED | WFX_MOVES_ALONE,
            &DOODLE_PARAMETERS.0,
            doodle_process,
            doodle_inert,
            Some(doodle_varies),
            "\0",
            DOODLE_HELP.0.as_ptr(),
        )
    },
    Effect {
        name: c"Old Film".as_ptr(),
        control_state: Some(film_controls),
        shader: std::ptr::null(),
        ..effect(
            c"Old Film",
            c"Music Video",
            WFX_PER_PIXEL | WFX_MOVES_ALONE,
            &FILM_PARAMETERS.0,
            film_process,
            film_inert,
            Some(film_varies),
            "\0",
            FILM_HELP.0.as_ptr(),
        ).at_any_size()
    },
    Effect {
        shader: std::ptr::null(),
        ..effect(
            c"VHS",
            c"Music Video",
            WFX_PREMULTIPLIED | WFX_MOVES_ALONE,
            &VHS_PARAMETERS.0,
            vhs_process,
            vhs_inert,
            Some(vhs_varies),
            "\0",
            VHS_HELP.0.as_ptr(),
        ).reading(vhs_reads)
    },
    Effect {
        name: c"Neon Floor".as_ptr(),
        ..effect(
            c"neonFloor",
            c"Generate",
            WFX_PER_PIXEL | WFX_MOVES_ALONE,
            &FLOOR_PARAMETERS.0,
            floor_process,
            floor_inert,
            Some(floor_varies),
            FLOOR_SHADER,
            FLOOR_HELP.0.as_ptr(),
        ).halves()
    },
    {
        let mut e = Effect::new(c"Ball Grid", c"Ball Grid", c"Music Video", 4, WFX_WHOLE_LAYER | WFX_PREMULTIPLIED, &BALL_PARAMETERS.0);
        e.process = Some(ball_process);
        e.reach_with_data = Some(ball_reach);
        e.help = BALL_HELP.0.as_ptr();
        e
    },
    {
        let mut e = Effect::new(c"Star Glints", c"Star Glints", c"Music Video", 4, WFX_PREMULTIPLIED, &STAR_PARAMETERS.0).clear_beyond();
        e.process = Some(star_process);
        e.inert = Some(star_inert);
        e.reach = Some(star_reach);
        e.reads = Some(star_reads);
        e.help = STAR_HELP.0.as_ptr();
        e
    },
    {
        let mut e = Effect::new(c"Deep Glow", c"Deep Glow", c"Stylize", 4, WFX_PREMULTIPLIED, &DEEP_GLOW_PARAMETERS.0);
        e.process = Some(deep_glow_process);
        e.inert = Some(deep_glow_inert);
        e.reach = Some(deep_glow_reach);
        e.reads = Some(deep_glow_reads);
        e.help = DEEP_GLOW_HELP.0.as_ptr();
        e
    },
    Effect {
        name: c"Hologram".as_ptr(),
        reach: Some(holo_reach),
        ..effect(
            c"hologram",
            c"Music Video",
            WFX_MOVES_ALONE,
            &HOLO_PARAMETERS.0,
            holo_process,
            holo_inert,
            Some(holo_varies),
            HOLO_SHADER,
            HOLO_HELP.0.as_ptr(),
        ).at_any_size_inside().halves().reading(holo_reads)
    },
    Effect {
        name: c"Impact Frame".as_ptr(),
        control_state: Some(impact_controls),
        ..effect(
            c"impactFrame",
            c"Music Video",
            WFX_PER_PIXEL | WFX_MOVES_ALONE | WFX_PREMULTIPLIED,
            &IMPACT_PARAMETERS.0,
            impact_process,
            impact_inert,
            Some(impact_varies),
            IMPACT_SHADER,
            IMPACT_HELP.0.as_ptr(),
        )
    },
    {
        let mut e = Effect::new(
            c"constellation",
            c"Constellation",
            c"Music Video",
            4,
            WFX_MOVES_ALONE | WFX_PREMULTIPLIED | WFX_HEARS_SOUND | WFX_WHOLE_LAYER,
            &CONSTELLATION_PARAMETERS.0,
        );
        e.process = Some(constellation_process);
        e.inert = Some(constellation_inert);
        e.varies = Some(constellation_varies);
        e.reach = Some(constellation_reach);
        e.help = CONSTELLATION_HELP.0.as_ptr();
        e
    },
    {
        let mut e = Effect::new(
            c"neonSign",
            c"Neon Sign",
            c"Music Video",
            4,
            WFX_WHOLE_LAYER | WFX_PREMULTIPLIED | WFX_MOVES_ALONE,
            &SIGN_PARAMETERS.0,
        );
        e.process = Some(sign_process);
        e.inert = Some(sign_inert);
        e.varies = Some(sign_varies);
        e.reach = Some(sign_reach);
        e.reads = Some(wavy_sdk::reads_like!(sign_reach));
        e.help = SIGN_HELP.0.as_ptr();
        e
    },
    Effect {
        name: c"Stage Lights".as_ptr(),
        control_state: Some(stage_controls),
        ..effect(
            c"stageLights",
            c"Music Video",
            WFX_PER_PIXEL | WFX_MOVES_ALONE | WFX_PREMULTIPLIED,
            &STAGE_PARAMETERS.0,
            stage_process,
            stage_inert,
            Some(stage_varies),
            STAGE_SHADER,
            STAGE_HELP.0.as_ptr(),
        ).at_any_size_inside().halves()
    },
    Effect {
        name: c"Fireworks".as_ptr(),
        control_state: Some(fireworks_controls),
        ..effect(
            c"fireworks",
            c"Music Video",
            WFX_PER_PIXEL | WFX_MOVES_ALONE | WFX_PREMULTIPLIED,
            &FIREWORKS_PARAMETERS.0,
            fireworks_process,
            fireworks_inert,
            Some(fireworks_varies),
            FIREWORKS_SHADER,
            FIREWORKS_HELP.0.as_ptr(),
        ).at_any_size_inside().halves()
    },
    Effect {
        name: c"Aurora".as_ptr(),
        control_state: Some(aurora_controls),
        ..effect(
            c"aurora",
            c"Music Video",
            WFX_PER_PIXEL | WFX_MOVES_ALONE | WFX_PREMULTIPLIED,
            &AURORA_PARAMETERS.0,
            aurora_process,
            aurora_inert,
            Some(aurora_varies),
            AURORA_SHADER,
            AURORA_HELP.0.as_ptr(),
        ).at_any_size_inside().halves()
    },
    Effect {
        name: c"Nebula".as_ptr(),
        control_state: Some(nebula_controls),
        ..effect(
            c"nebula",
            c"Music Video",
            WFX_PER_PIXEL | WFX_MOVES_ALONE | WFX_PREMULTIPLIED,
            &NEBULA_PARAMETERS.0,
            nebula_process,
            nebula_inert,
            Some(nebula_varies),
            NEBULA_SHADER,
            NEBULA_HELP.0.as_ptr(),
        ).at_any_size_inside().halves()
    },
    Effect {
        name: c"Sky".as_ptr(),
        control_state: Some(sky_controls),
        ..effect(
            c"sky",
            c"Generate",
            WFX_PER_PIXEL | WFX_MOVES_ALONE | WFX_PREMULTIPLIED,
            &SKY_PARAMETERS.0,
            sky_process,
            sky_inert,
            Some(sky_varies),
            SKY_SHADER,
            SKY_HELP.0.as_ptr(),
        ).at_any_size_inside().halves()
    },
    {
        let mut e = Effect::new(c"fur", c"Fur", c"Stylize", 4, WFX_WHOLE_LAYER | WFX_PREMULTIPLIED | WFX_MOVES_ALONE, &FUR_PARAMETERS.0);
        e.process = Some(fur_process);
        e.inert = Some(fur_inert);
        e.varies = Some(fur_varies);
        e.reach = Some(fur_reach);
        // (How many hairs there may be goes by the picture's size.)
        e.reads = Some(wavy_sdk::reads_all);
        e.help = FUR_HELP.0.as_ptr();
        e.control_state = Some(fur_controls);
        e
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
        c
    }

    #[test]
    fn every_effect_runs_on_a_small_picture() {
        for i in 0..wfxEffectCount() {
            let e = unsafe { &*wfxEffectAt(i) };
            let mut picture = vec![0.5f32; 16 * 12 * 4];
            let said = unsafe { (e.process.unwrap())(picture.as_mut_ptr().cast(), 16, 12, 16 * 16, std::ptr::null(), 0, &context()) };
            assert_eq!(said, 0);
            assert!(picture.iter().all(|v| v.is_finite()));
        }
    }

    #[test]
    fn a_tv_screen_keeps_its_frame_colour_at_the_edge() {
        let mut picture = vec![1.0f32; 40 * 30 * 4];
        unsafe { tv_process(picture.as_mut_ptr().cast(), 40, 30, 40 * 16, std::ptr::null(), 0, &context()) };
        assert!((picture[0] - 0.91).abs() < 1e-6 && (picture[3] - 1.0).abs() < 1e-6);
    }

    const GREY: [f32; 4] = [0.5, 0.5, 0.5, 1.0];

    /// A layer `bw` by `bh` of one colour, clear round it, drawn by `process`
    /// in a raster with `room` pixels round the layer's box on every side, at
    /// `seconds` and the context's scale `scale`: the raster's pixels.
    #[allow(clippy::too_many_arguments)]
    fn drawn_on(process: wavy_sdk::Process, values: &[f32], room: i32, bw: i32, bh: i32, seconds: f64, scale: f64, colour: [f32; 4]) -> Vec<f32> {
        let (w, h) = (bw + 2 * room, bh + 2 * room);
        let mut c = context();
        c.seconds = seconds;
        c.frame = seconds * 30.0;
        c.scale = scale;
        (c.box_x, c.box_y, c.box_width, c.box_height) = (f64::from(room), f64::from(room), f64::from(bw), f64::from(bh));
        let mut picture = vec![0.0f32; (w * h * 4) as usize];
        for y in room..room + bh {
            for x in room..room + bw {
                picture[((y * w + x) * 4) as usize..][..4].copy_from_slice(&colour);
            }
        }
        let said = unsafe { process(picture.as_mut_ptr().cast(), w, h, w * 16, values.as_ptr(), values.len() as i32, &c) };
        assert_eq!(said, 0);
        picture
    }
    /// The pixel of the box at (x, y) in a raster drawn with `room` round it.
    fn pixel(picture: &[f32], room: i32, bw: i32, x: i32, y: i32) -> [f32; 4] {
        let at = (((y + room) * (bw + 2 * room) + x + room) * 4) as usize;
        [picture[at], picture[at + 1], picture[at + 2], picture[at + 3]]
    }
    /// The largest difference between the box's pixels in two rasters, NaN
    /// counting as any; and whether they are the same to the bit.
    fn box_difference(a: &[f32], room_a: i32, b: &[f32], room_b: i32, bw: i32, bh: i32) -> (f32, bool) {
        let (mut most, mut same) = (0.0f32, true);
        for y in 0..bh {
            for x in 0..bw {
                let (p, q) = (pixel(a, room_a, bw, x, y), pixel(b, room_b, bw, x, y));
                for k in 0..4 {
                    same &= p[k].to_bits() == q[k].to_bits();
                    let d = (p[k] - q[k]).abs();
                    most = if d.is_nan() { f32::INFINITY } else { most.max(d) };
                }
            }
        }
        (most, same)
    }
    /// Whether the box's pixels are not all alike: something was drawn.
    fn varies(a: &[f32], room: i32, bw: i32, bh: i32) -> bool {
        let first = pixel(a, room, bw, 0, 0);
        (0..bh).any(|y| (0..bw).any(|x| pixel(a, room, bw, x, y) != first))
    }

    /// Each effect is laid out on the layer, not on its raster: the same
    /// layer with 7 more pixels round its box (a wider effect beside it, the
    /// frame clipping it elsewhere) wears the same picture inside the box --
    /// to the bit, or for Fur and Ball Grid, whose strands and balls are
    /// placed in the raster's own pixels, to within rounding. VHS, Neon Sign
    /// and Fur are given room round the box in both: for what VHS's lines'
    /// jitter carries past the box's edge to come back, for the outer half of
    /// the neon tube and its glow, for the blurred edge Fur's strands grow
    /// out of.
    #[test]
    fn patterns_stay_on_the_layer_whatever_its_raster() {
        // Impact Frame: Rough Edges 100 %, the speed lines and Boil left on.
        let impact: Vec<f32> = vec![
            100.0, 50.0, 4.0, 100.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0, 1.0, 0.9, 0.1, 0.15, 1.0, 0.0, 100.0, 120.0, 50.0,
            50.0, 30.0, 50.0, 12.0, 1.0,
        ];
        // Stage Lights: lamps top and bottom, thick haze 12 px across, on black.
        let stage: Vec<f32> = vec![
            6.0, 2.0, 2.0, 80.0, 0.0, 18.0, 25.0, 0.3, 2.0, 9.0, 60.0, 130.0, 0.55, 0.8, 1.0, 1.0, 1.0, 0.35, 0.85, 1.0, 1.0, 100.0, 80.0,
            12.0, 25.0, 22.0, 1.0, 1.0, 100.0,
        ];
        // Aurora: its defaults, on black.
        let aurora: Vec<f32> = vec![
            1.0, 3.0, 62.0, 9.0, 30.0, 8.0, 45.0, 0.05, 40.0, 60.0, 55.0, 0.6, 4.0, 0.2, 1.0, 0.55, 1.0, 0.65, 0.3, 1.0, 1.0, 70.0, 100.0,
            25.0, 1.0, 100.0,
        ];
        // Hologram: its defaults, tears, sweep and grain included.
        let hologram: Vec<f32> =
            vec![0.25, 0.85, 1.0, 1.0, 85.0, 50.0, 4.0, 45.0, 20.0, 100.0, 6.0, 20.0, 25.0, 24.0, 60.0, 0.5, 15.0, 15.0, 1.0, 85.0];
        // Nebula: clouds 60 % of the box across, 60 stars a 100 px square, on black.
        let nebula: Vec<f32> = vec![
            1.0, 60.0, 5.0, 65.0, 60.0, 0.1, 50.0, 0.0, 240.0, 0.0, 50.0, 50.0, 45.0, 0.0, 60.0, 3.0, 40.0, 0.95, 0.3, 0.75, 1.0, 0.25, 0.45,
            1.0, 1.0, 1.0, 0.92, 0.8, 1.0, 0.0, 12.0, 100.0, 1.0, 100.0,
        ];
        // Sky: its defaults.
        let sky: Vec<f32> = vec![
            1.0, 0.22, 0.5, 0.95, 1.0, 0.72, 0.87, 1.0, 1.0, 100.0, 35.0, 78.0, 20.0, 3.0, 70.0, 1.0, 0.97, 0.88, 1.0, 45.0, 30.0, 5.0, 20.0,
            15.0, 0.03, 60.0, 1.0, 1.0, 1.0, 1.0, 0.6, 0.68, 0.85, 1.0, 55.0, 60.0, 0.0, 100.0,
        ];
        // VHS: its defaults, with a dropout on most lines.
        let vhs: Vec<f32> = vec![4.0, 5.0, 1.0, 1.0, 30.0, 0.15, 50.0, 15.0, 100.0, 80.0, 30.0, 1.0, 100.0];
        // Ball Grid: 6 px squares, varied, thrown, spread and swirled.
        let balls: Vec<f32> = vec![6.0, 90.0, 30.0, 2.0, 20.0, 50.0, 50.0, 30.0, 70.0, 315.0, 60.0, 1.0];
        // Neon Sign: a tube on the edge, its glow 12 px.
        let neon: Vec<f32> =
            vec![1.0, 0.2, 0.6, 1.0, 0.0, 6.0, 1.0, 60.0, 12.0, 100.0, 100.0, 1.0, 0.0, 0.0, 6.0, 0.0, 0.0, 30.0, 0.0, 1.0];
        // Fur: strands 8 px long, in Colour.
        let fur: Vec<f32> = vec![
            1.0, 8.0, 60.0, 1.4, 85.0, 40.0, 0.0, 0.0, 180.0, 20.0, 25.0, 10.0, 0.0, 1.0, 1.0, 0.95, 0.9, 0.85, 1.0, 45.0, 25.0, 20.0, 100.0,
            0.0,
        ];
        // Name, process, values, seconds, room round the box, rounding allowed.
        type Case<'a> = (&'a str, wavy_sdk::Process, &'a [f32], f64, i32, f32);
        let cases: [Case; 10] = [
            ("Impact Frame", impact_process, &impact, 0.5, 0, 0.0),
            ("Stage Lights", stage_process, &stage, 0.5, 0, 0.0),
            ("Aurora", aurora_process, &aurora, 0.7, 0, 0.0),
            ("Hologram", holo_process, &hologram, 0.4, 0, 0.0),
            ("Nebula", nebula_process, &nebula, 0.4, 0, 0.0),
            ("Sky", sky_process, &sky, 0.3, 0, 0.0),
            ("VHS", vhs_process, &vhs, 0.5, 10, 0.0),
            ("Ball Grid", ball_process, &balls, 0.0, 0, 1e-4),
            ("Neon Sign", sign_process, &neon, 0.0, 20, 0.0),
            ("Fur", fur_process, &fur, 0.0, 10, 1e-4),
        ];
        let (bw, bh) = (40, 30);
        for (name, process, values, seconds, room, rounding) in cases {
            let a = drawn_on(process, values, room, bw, bh, seconds, 1.0, GREY);
            let b = drawn_on(process, values, room + 7, bw, bh, seconds, 1.0, GREY);
            assert!(varies(&a, room, bw, bh), "{name} draws something");
            let (most, same) = box_difference(&a, room, &b, room + 7, bw, bh);
            if rounding > 0.0 {
                assert!(most <= rounding, "{name}: the box differs by up to {most}");
            } else {
                assert!(same, "{name}: the box differs by up to {most}");
            }
        }
    }

    /// Every pixel of the box at (mid + d) drawn by `small` equals the one at
    /// (mid + 2d) drawn by `large`, `mid` the box's middle pixel: the pattern
    /// grows out of the layer's middle. `across` and `down` say which ways d
    /// may point.
    fn grows_from_the_middle(name: &str, small: &[f32], large: &[f32], bw: i32, bh: i32, across: bool, down: bool) {
        let (mx, my) = (bw / 2, bh / 2);
        let reach_x = if across { mx / 2 } else { 0 };
        let reach_y = if down { my / 2 } else { 0 };
        let mut alike = std::collections::HashSet::new();
        for dy in -reach_y..=reach_y {
            for dx in -reach_x..=reach_x {
                let p = pixel(small, 0, bw, mx + dx, my + dy);
                let q = pixel(large, 0, bw, mx + 2 * dx, my + 2 * dy);
                assert_eq!(p.map(f32::to_bits), q.map(f32::to_bits), "{name}: ({dx}, {dy}) from the middle");
                alike.insert(p.map(f32::to_bits));
            }
        }
        assert!(alike.len() > 1, "{name}: a pattern to compare");
    }

    /// Impact Frame's rough edge grows out of the layer's middle as the layer
    /// is scaled up (its wobble is 8 layer pixels across).
    #[test]
    fn impact_rough_edges_grow_from_the_layers_middle() {
        let values: Vec<f32> = vec![
            100.0, 50.0, 4.0, 100.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0, 1.0, 0.9, 0.1, 0.15, 1.0, 0.0, 0.0, 120.0, 50.0,
            50.0, 30.0, 50.0, 0.0, 1.0,
        ];
        let (bw, bh) = (41, 31);
        let small = drawn_on(impact_process, &values, 0, bw, bh, 0.0, 1.0, GREY);
        let large = drawn_on(impact_process, &values, 0, bw, bh, 0.0, 2.0, GREY);
        grows_from_the_middle("Impact Frame", &small, &large, bw, bh, true, true);
    }

    /// Aurora's folds and rays stretch out of the layer's middle as Fold Size
    /// and the rays' width grow (Folds at nought: an edge that does not swing).
    #[test]
    fn aurora_stretches_from_the_layers_middle() {
        let values = |fold_size: f32, rays: f32| -> Vec<f32> {
            vec![
                1.0, 3.0, 62.0, 9.0, 30.0, 0.0, fold_size, 0.05, 40.0, rays, 55.0, 0.6, 4.0, 0.2, 1.0, 0.55, 1.0, 0.65, 0.3, 1.0, 1.0, 70.0,
                100.0, 25.0, 1.0, 100.0,
            ]
        };
        let (bw, bh) = (41, 31);
        let small = drawn_on(aurora_process, &values(45.0, 60.0), 0, bw, bh, 0.0, 1.0, GREY);
        let large = drawn_on(aurora_process, &values(90.0, 30.0), 0, bw, bh, 0.0, 1.0, GREY);
        grows_from_the_middle("Aurora", &small, &large, bw, bh, true, false);
    }

    /// Hologram's scan lines spread out of the layer's middle as Line Spacing grows.
    #[test]
    fn hologram_lines_spread_from_the_layers_middle() {
        let values = |spacing: f32| -> Vec<f32> {
            vec![0.25, 0.85, 1.0, 1.0, 85.0, 50.0, spacing, 100.0, 0.0, 0.0, 6.0, 0.0, 0.0, 24.0, 0.0, 0.5, 0.0, 15.0, 1.0, 100.0]
        };
        let (bw, bh) = (41, 31);
        let small = drawn_on(holo_process, &values(3.0), 0, bw, bh, 0.0, 1.0, GREY);
        let large = drawn_on(holo_process, &values(6.0), 0, bw, bh, 0.0, 1.0, GREY);
        grows_from_the_middle("Hologram", &small, &large, bw, bh, false, true);
    }

    /// Nebula's stars spread out of the layer's middle as they thin out (a
    /// quarter of Stars, twice Star Size).
    #[test]
    fn nebula_stars_spread_from_the_layers_middle() {
        let values = |stars: f32, size: f32| -> Vec<f32> {
            vec![
                1.0, 60.0, 5.0, 0.0, 60.0, 0.1, 0.0, 0.0, 240.0, 0.0, 50.0, 50.0, 45.0, 0.0, stars, size, 40.0, 0.95, 0.3, 0.75, 1.0, 0.25,
                0.45, 1.0, 1.0, 1.0, 0.92, 0.8, 1.0, 0.0, 12.0, 100.0, 1.0, 100.0,
            ]
        };
        let (bw, bh) = (61, 41);
        let small = drawn_on(nebula_process, &values(100.0, 2.0), 0, bw, bh, 0.0, 1.0, GREY);
        let large = drawn_on(nebula_process, &values(25.0, 4.0), 0, bw, bh, 0.0, 1.0, GREY);
        grows_from_the_middle("Nebula", &small, &large, bw, bh, true, true);
    }

    /// Sky's clouds grow out of the layer's middle as Cloud Size grows (flat,
    /// unshaded, the clouds alone).
    #[test]
    fn sky_clouds_grow_from_the_layers_middle() {
        let values = |size: f32| -> Vec<f32> {
            vec![
                1.0, 0.22, 0.5, 0.95, 1.0, 0.72, 0.87, 1.0, 1.0, 100.0, 35.0, 78.0, 20.0, 3.0, 70.0, 1.0, 0.97, 0.88, 1.0, 60.0, size, 5.0, 20.0,
                15.0, 0.03, 0.0, 1.0, 1.0, 1.0, 1.0, 0.6, 0.68, 0.85, 1.0, 0.0, 0.0, 1.0, 100.0,
            ]
        };
        let (bw, bh) = (41, 31);
        let small = drawn_on(sky_process, &values(30.0), 0, bw, bh, 0.0, 1.0, GREY);
        let large = drawn_on(sky_process, &values(60.0), 0, bw, bh, 0.0, 1.0, GREY);
        grows_from_the_middle("Sky", &small, &large, bw, bh, true, true);
    }

    /// Ball Grid's squares are laid with one centred on the layer's middle: on
    /// a box no whole number of squares across, flat balls lie the same way
    /// either side of its middle.
    #[test]
    fn ball_grid_is_laid_from_the_layers_middle() {
        // Grid 8 px, Ball Size 90 %, no variation, scatter, spread or twist,
        // flat and without highlights.
        let values: Vec<f32> = vec![8.0, 90.0, 0.0, 0.0, 0.0, 50.0, 50.0, 0.0, 0.0, 315.0, 0.0, 1.0];
        let (bw, bh) = (45, 33);
        let a = drawn_on(ball_process, &values, 0, bw, bh, 0.0, 1.0, GREY);
        assert!(varies(&a, 0, bw, bh));
        for y in 0..bh {
            for x in 0..bw {
                let p = pixel(&a, 0, bw, x, y);
                assert_eq!(p, pixel(&a, 0, bw, bw - 1 - x, y), "({x}, {y}) mirrored across");
                assert_eq!(p, pixel(&a, 0, bw, x, bh - 1 - y), "({x}, {y}) mirrored down");
            }
        }
    }
}
