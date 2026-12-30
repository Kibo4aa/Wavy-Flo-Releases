//! Wavy-Transition.wfx: Linear Wipe, Radial Wipe, Iris Wipe, Venetian Blinds,
//! Block Dissolve, Luma Wipe, Page Peel, Card Flip, Card Wave, Shape Wipe,
//! Burn Away, Twister, Light Wipe, Split Open, Grid Wipe, Block Build, Burst
//! Open and Slat Sweep (plugins/pack_transition.cpp, moved term for term).
//! Completion 0 leaves the layer whole and 100 wipes it away; every slider can
//! be keyframed. The wipes work pixel by pixel from where the pixel lies in the
//! layer's raster (WFX_PER_PIXEL), so the host may run them a strip at a time;
//! Page Peel folds the whole layer over itself, Card Flip turns it over in
//! cards, Twister twists it like a ribbon, Split Open pulls it apart in two,
//! Block Build averages it block by block and Burst Open pushes it out of a
//! hole's way (WFX_WHOLE_LAYER).

use std::ffi::{c_char, c_void};
use std::ptr::null;

use wavy_sdk::{
    angle, choice, clamp, color, export_effects, for_rows, lround, lround_f64, max, min, number, point, raster_place, text,
    toggle, trunc_f64_i32, trunc_i32, value, values, Context, Effect, Parameter, Pixels, Scratch, Shared, Shared32,
    WFX_CONTROL_DIMMED, WFX_CONTROL_HIDDEN, WFX_MOVES_ALONE, WFX_PER_PIXEL, WFX_PREMULTIPLIED, WFX_WHOLE_LAYER, layer, Slots,
    SoundRequest, WFX_HEARS_SOUND, WFX_SEES_LAYERS,
};

/// Per-row (or per-band) results many workers write at once, each its own.
struct Bands<T>(*mut T);
// SAFETY: each worker writes only the entries it was given.
unsafe impl<T> Sync for Bands<T> {}
impl<T> Bands<T> {
    /// # Safety
    /// `index` lies within what the pointer holds and no other worker has it.
    #[allow(clippy::mut_from_ref)]
    unsafe fn at(&self, index: usize) -> &mut T {
        &mut *self.0.add(index)
    }
}

const PI: f64 = std::f64::consts::PI;

extern "C" {
    // The C library's own, which the processor's shader machine calls for a
    // shader's sin() and cos() of a value the whole picture shares.
    fn sinf(x: f32) -> f32;
    fn cosf(x: f32) -> f32;
}
fn sin_f32(x: f32) -> f32 {
    // SAFETY: a pure function of a number.
    unsafe { sinf(x) }
}
fn cos_f32(x: f32) -> f32 {
    // SAFETY: a pure function of a number.
    unsafe { cosf(x) }
}

struct Box {
    x: f64,
    y: f64,
    w: f64,
    h: f64,
}
fn box_of(context: &Context, width: i32, height: i32) -> Box {
    if context.box_width > 0.0 && context.box_height > 0.0 {
        return Box { x: context.box_x, y: context.box_y, w: context.box_width, h: context.box_height };
    }
    let place = raster_place(context, width, height);
    Box { x: 0.0, y: 0.0, w: f64::from(place.width), h: f64::from(place.height) }
}
fn smooth(t: f32) -> f32 {
    t * t * (3.0 - 2.0 * t)
}
fn completion_of(v: &[f32], index: usize) -> f64 {
    clamp(f64::from(value(v, index, 0.0)), 0.0, 100.0) / 100.0
}
fn corners(b: &Box) -> [[f64; 2]; 4] {
    [[b.x, b.y], [b.x + b.w, b.y], [b.x, b.y + b.h], [b.x + b.w, b.y + b.h]]
}
/// The middle of the box in raster pixels: where a pattern laid over the
/// layer (slats, blocks, a grid, noise) is measured from, so that its size and
/// angle grow and turn it about the layer's middle and it stays on the layer
/// whatever the raster's framing. Single precision, as the card's trMiddle
/// works it out.
fn middle_of(b: &Box) -> (f32, f32) {
    (b.x as f32 + b.w as f32 * 0.5, b.y as f32 + b.h as f32 * 0.5)
}
/// A distance along a turned pattern, to the nearest 1024th of a pixel, as the
/// card's trSnap has it: what decides which slat or square a pixel is in (how
/// far into it is the distance itself). Measured from the layer's middle, a
/// slat's or a square's hard edge often runs right through pixels' middles;
/// there the last place of a sine (the card's are its own) or a fused
/// multiply-add on the card would decide alone which side a pixel falls --
/// rounded, both agree.
fn snapped(q: f32) -> f32 {
    (q * 1024.0 + 0.5).floor() / 1024.0
}

/// What every process() shares: the context read, the depth checked, the
/// pixels' rows. None when the C++ returned 1.
unsafe fn begin<'a>(values_in: *const f32, count: i32, context: *const Context) -> Option<(&'a [f32], Context)> {
    let context = Context::read(context)?;
    if context.depth != 32 {
        return None;
    }
    Some((values(values_in, count), context))
}

/// Each pixel's alpha, row by row on the host's workers, from where it lies
/// in the raster: `row(y)` works out what a row shares (as the C++ did, once
/// a row) and gives `keep(x)`, the share of each pixel that stays.
fn each_alpha<R, K>(pixels: Pixels, width: i32, height: i32, context: &Context, row: R)
where
    R: Fn(i32) -> K + Sync,
    K: Fn(i32) -> f32,
{
    let w = width.max(0) as usize;
    for_rows(context, height, #[inline(always)] |begin, end| {
        for y in begin..end {
            let keep = row(y);
            // SAFETY: row y of the picture the host handed over, this worker's alone.
            let pixels = unsafe { pixels.floats(y, w * 4) };
            for (x, p) in (0..width).zip(pixels.chunks_exact_mut(4)) {
                if p[3] <= 0.0 {
                    continue;
                }
                p[3] *= keep(x);
            }
        }
    });
}

// The same on the card. Only coverage changes, so the colour passes through.
// atan2(+0, -0) is a half turn on the CPU; the card's atan is not defined there.
// trFloorDiv: floor(q / d) as the CPU's exactly rounded division gives it: the
// card's division is a reciprocal and a multiply, and on a block's edge it
// lands a hair short and puts the pixel in the block before. trMiddle: the
// box's middle, as middle_of() has it; trSnap: snapped().
macro_rules! transition_glsl {
    () => {
        concat!(
            "vec4 trBox(vec2 s){vec4 b=wavyBox;if(!(b.z>0.&&b.w>0.))b=vec4(0.,0.,s);return b;}",
            "vec2 trMiddle(vec2 s){vec4 b=trBox(s);return b.xy+b.zw*.5;}",
            "float trSnap(float q){return floor(q*1024.+.5)/1024.;}",
            "int trWhole(float v){return int(v<0.?-floor(-v+.5):floor(v+.5));}",
            "float trSmooth(float t){return t*t*(3.-2.*t);}",
            "float trAtan(float y,float x){return (y==0.&&x==0.)?3.14159265:atan(y,x);}",
            "const float trPi=3.14159265358979;",
            "int trFloorDiv(float q,float d){int k=int(floor(q/d));if(float(k+1)*d<=q)++k;else if(float(k)*d>q)--k;return k;}"
        )
    };
}

// ---- Linear Wipe ---------------------------------------------------------------
const L_COMPLETION: usize = 0;
const L_ANGLE: usize = 1;
const L_FEATHER: usize = 2;
unsafe extern "C" fn linear_inert(v: *const f32, n: i32) -> i32 {
    i32::from(completion_of(values(v, n), L_COMPLETION) <= 0.0)
}
unsafe extern "C" fn linear_process(
    pixels: *mut c_void,
    width: i32,
    height: i32,
    stride: i32,
    v: *const f32,
    n: i32,
    context: *const Context,
) -> i32 {
    let Some((v, context)) = begin(v, n, context) else { return 1 };
    let completion = completion_of(v, L_COMPLETION) as f32;
    if completion <= 0.0 {
        return 0;
    }
    let angle = f64::from(value(v, L_ANGLE, 90.0)) * PI / 180.0;
    let feather = max(1.0f32, max(0.0, f64::from(value(v, L_FEATHER, 0.0))) as f32);
    let b = box_of(&context, width, height);
    let (dx, dy) = (angle.cos() as f32, angle.sin() as f32);
    // How far along the direction the layer's box reaches, corner to corner.
    let (mut low, mut high) = (1e30f32, -1e30f32);
    for corner in corners(&b) {
        let along = corner[0] as f32 * dx + corner[1] as f32 * dy;
        low = min(low, along);
        high = max(high, along);
    }
    let edge = low - feather + (high - low + feather) * completion;
    let place = raster_place(&context, width, height);
    each_alpha(Pixels::new(pixels, stride), width, height, &context, |y| {
        let down = ((place.y + y) as f32 + 0.5) * dy;
        move |x| {
            let along = ((place.x + x) as f32 + 0.5) * dx + down;
            let keep = clamp((along - edge) / feather, 0.0, 1.0);
            keep * keep * (3.0 - 2.0 * keep)
        }
    });
    0
}
const LINEAR_SHADER: &str = concat!(
    transition_glsl!(),
    "vec4 wavyEffect(vec4 v,vec2 p,vec2 s){",
    "float completion=clamp(values[0],0.,100.)/100.;if(completion<=0.||v.a<=0.)return v;",
    "float angle=mod(values[1],360.)*trPi/180.;float feather=max(1.,max(0.,values[2]));vec4 b=trBox(s);",
    "float dx=cos(angle),dy=sin(angle);",
    "float a1=b.x*dx+b.y*dy,a2=(b.x+b.z)*dx+b.y*dy,a3=b.x*dx+(b.y+b.w)*dy,a4=(b.x+b.z)*dx+(b.y+b.w)*dy;",
    "float low=min(min(a1,a2),min(a3,a4)),high=max(max(a1,a2),max(a3,a4));",
    "float edge=low-feather+(high-low+feather)*completion;",
    "float keep=clamp((p.x*dx+p.y*dy-edge)/feather,0.,1.);return vec4(v.rgb,v.a*trSmooth(keep));}\0"
);
static LINEAR_PARAMETERS: Shared<[Parameter; 3]> = Shared([
    number(c"completion", c"Completion", 0.0, 100.0, 0.0, 0.5, Some(c" %"), None),
    number(c"angle", c"Wipe Angle", -3600.0, 3600.0, 90.0, 1.0, Some(c"\u{b0}"), None),
    number(c"feather", c"Feather", 0.0, 10000.0, 0.0, 1.0, Some(c" px"), None),
]);

// ---- Radial Wipe ---------------------------------------------------------------
// Sweeps round a point, like the hand of a clock: from the start angle (0 =
// straight up) clockwise, counter-clockwise, or both ways at once.
const R_COMPLETION: usize = 0;
const R_START: usize = 1;
const R_FEATHER: usize = 2;
const R_DIRECTION: usize = 3;
const R_CENTER_X: usize = 4;
const R_CENTER_Y: usize = 5;
unsafe extern "C" fn radial_inert(v: *const f32, n: i32) -> i32 {
    i32::from(completion_of(values(v, n), R_COMPLETION) <= 0.0)
}
unsafe extern "C" fn radial_process(
    pixels: *mut c_void,
    width: i32,
    height: i32,
    stride: i32,
    v: *const f32,
    n: i32,
    context: *const Context,
) -> i32 {
    let Some((v, context)) = begin(v, n, context) else { return 1 };
    let completion = completion_of(v, R_COMPLETION) as f32;
    if completion <= 0.0 {
        return 0;
    }
    let direction = clamp(lround(value(v, R_DIRECTION, 0.0)), 0, 2);
    let start = value(v, R_START, 0.0);
    let feather = max(1.0f32 / 360.0, (max(0.0, f64::from(value(v, R_FEATHER, 0.0))) / 360.0) as f32);
    let b = box_of(&context, width, height);
    let cx = (b.x + b.w * clamp(f64::from(value(v, R_CENTER_X, 50.0)), -100.0, 200.0) / 100.0) as f32;
    let cy = (b.y + b.h * clamp(f64::from(value(v, R_CENTER_Y, 50.0)), -100.0, 200.0) / 100.0) as f32;
    let edge = -feather + (1.0 + feather) * completion;
    let place = raster_place(&context, width, height);
    each_alpha(Pixels::new(pixels, stride), width, height, &context, |y| {
        let up = -(((place.y + y) as f32 + 0.5) - cy);
        move |x| {
            let rx = ((place.x + x) as f32 + 0.5) - cx;
            let mut turns = (rx.atan2(up) * 57.29577951 - start) / 360.0; // clockwise from the start
            turns -= turns.floor();
            let progress = match direction {
                0 => turns,
                1 => 1.0 - turns,
                _ => 2.0 * min(turns, 1.0 - turns),
            };
            let keep = clamp((progress - edge) / feather, 0.0, 1.0);
            keep * keep * (3.0 - 2.0 * keep)
        }
    });
    0
}
const RADIAL_SHADER: &str = concat!(
    transition_glsl!(),
    "vec4 wavyEffect(vec4 v,vec2 p,vec2 s){",
    "float completion=clamp(values[0],0.,100.)/100.;if(completion<=0.||v.a<=0.)return v;",
    "int direction=clamp(trWhole(values[3]),0,2);float start=values[1];",
    "float feather=max(1./360.,max(0.,values[2])/360.);vec4 b=trBox(s);",
    "float cx=b.x+b.z*clamp(values[4],-100.,200.)/100.,cy=b.y+b.w*clamp(values[5],-100.,200.)/100.;",
    "float edge=-feather+(1.+feather)*completion;float rx=p.x-cx,ry=p.y-cy;",
    "float turns=(trAtan(rx,-ry)*57.29577951-start)/360.;turns-=floor(turns);",
    "float progress=direction==0?turns:direction==1?1.-turns:2.*min(turns,1.-turns);",
    "float keep=clamp((progress-edge)/feather,0.,1.);return vec4(v.rgb,v.a*trSmooth(keep));}\0"
);
static RADIAL_PARAMETERS: Shared<[Parameter; 6]> = Shared([
    number(c"completion", c"Completion", 0.0, 100.0, 0.0, 0.5, Some(c" %"), None),
    number(c"start", c"Start Angle", -3600.0, 3600.0, 0.0, 1.0, Some(c"\u{b0}"), None),
    number(c"feather", c"Feather", 0.0, 360.0, 0.0, 1.0, Some(c"\u{b0}"), None),
    choice(c"direction", c"Wipe", c"Clockwise\nCounter-clockwise\nBoth", 3, 0),
    number(c"centerX", c"Center X", -100.0, 200.0, 50.0, 1.0, Some(c" %"), None),
    number(c"centerY", c"Center Y", -100.0, 200.0, 50.0, 1.0, Some(c" %"), None),
]);

// ---- Iris Wipe -------------------------------------------------------------------
// A shape opens from a point and takes the layer away inside it -- or, Closing,
// the layer is kept only inside a shape that shrinks to nothing: the iris of an
// old film camera, a diamond, a square or a star.
const I_COMPLETION: usize = 0;
const I_SHAPE: usize = 1;
const I_CENTER_X: usize = 2;
const I_CENTER_Y: usize = 3;
const I_FEATHER: usize = 4;
const I_CLOSING: usize = 5;
const I_ROTATION: usize = 6;
unsafe extern "C" fn iris_inert(v: *const f32, n: i32) -> i32 {
    i32::from(completion_of(values(v, n), I_COMPLETION) <= 0.0)
}
/// How far a point lies from the middle in the shape's own measure: the shape
/// of every radius is the same shape.
fn iris_measure(shape: i32, dx: f32, dy: f32) -> f32 {
    match shape {
        1 => dx.abs() + dy.abs(),     // diamond
        2 => max(dx.abs(), dy.abs()), // square
        3 => {
            // a five-pointed star
            let r = (dx * dx + dy * dy).sqrt();
            if r <= 0.0 {
                return 0.0;
            }
            let a = dx.atan2(-dy);
            let sector = 6.28318531f32 / 5.0;
            let mut t = (a + 6.28318531) % sector / sector; // 0..1 across one point
            t = (t - 0.5).abs() * 2.0; // 1 at a point, 0 between
            r / (0.55 + 0.45 * t)
        }
        _ => (dx * dx + dy * dy).sqrt(), // circle
    }
}
unsafe extern "C" fn iris_process(
    pixels: *mut c_void,
    width: i32,
    height: i32,
    stride: i32,
    v: *const f32,
    n: i32,
    context: *const Context,
) -> i32 {
    let Some((v, context)) = begin(v, n, context) else { return 1 };
    let completion = completion_of(v, I_COMPLETION) as f32;
    if completion <= 0.0 {
        return 0;
    }
    let shape = clamp(lround(value(v, I_SHAPE, 0.0)), 0, 3);
    let b = box_of(&context, width, height);
    let cx = (b.x + b.w * clamp(f64::from(value(v, I_CENTER_X, 50.0)), -100.0, 200.0) / 100.0) as f32;
    let cy = (b.y + b.h * clamp(f64::from(value(v, I_CENTER_Y, 50.0)), -100.0, 200.0) / 100.0) as f32;
    let feather = max(1.0f32, max(0.0, f64::from(value(v, I_FEATHER, 0.0)) * context.scale) as f32);
    let closing = value(v, I_CLOSING, 0.0) > 0.5;
    let turn = f64::from(value(v, I_ROTATION, 0.0)) * PI / 180.0;
    let (cos_t, sin_t) = (turn.cos() as f32, turn.sin() as f32);
    // Large enough at 100% to have passed every corner of the layer's box.
    let mut reach = 0.0f32;
    for corner in corners(&b) {
        let (dx, dy) = (corner[0] as f32 - cx, corner[1] as f32 - cy);
        // A star's measure varies round it; the plain distance over its
        // narrowest makes sure the hollows have passed the corners too.
        let measure = if shape == 3 {
            (dx * dx + dy * dy).sqrt() / 0.55
        } else {
            iris_measure(shape, dx * cos_t + dy * sin_t, -dx * sin_t + dy * cos_t)
        };
        reach = max(reach, measure);
    }
    let radius = if closing { (1.0 - completion) * (reach + feather) } else { completion * (reach + feather) };
    let place = raster_place(&context, width, height);
    each_alpha(Pixels::new(pixels, stride), width, height, &context, |y| {
        let dy0 = (place.y + y) as f32 + 0.5 - cy;
        let (dy_sin, dy_cos) = (dy0 * sin_t, dy0 * cos_t);
        move |x| {
            let dx0 = (place.x + x) as f32 + 0.5 - cx;
            let d = iris_measure(shape, dx0 * cos_t + dy_sin, -dx0 * sin_t + dy_cos);
            // Opening: kept outside the shape; closing: kept inside it.
            let keep = if closing {
                clamp((radius - d) / feather, 0.0, 1.0)
            } else {
                clamp((d - (radius - feather)) / feather, 0.0, 1.0)
            };
            smooth(keep)
        }
    });
    0
}
const IRIS_SHADER: &str = concat!(
    transition_glsl!(),
    "float irMeasure(int shape,float dx,float dy){",
    "if(shape==1)return abs(dx)+abs(dy);if(shape==2)return max(abs(dx),abs(dy));",
    "if(shape==3){float r=sqrt(dx*dx+dy*dy);if(r<=0.)return 0.;float a=trAtan(dx,-dy);float sector=6.28318531/5.;",
    "float q=a+6.28318531;float t=(q-sector*floor(q/sector))/sector;t=abs(t-.5)*2.;return r/(.55+.45*t);}",
    "return sqrt(dx*dx+dy*dy);}",
    "vec4 wavyEffect(vec4 v,vec2 p,vec2 s){",
    "float completion=clamp(values[0],0.,100.)/100.;if(completion<=0.||v.a<=0.)return v;",
    "int shape=clamp(trWhole(values[1]),0,3);vec4 b=trBox(s);",
    "float cx=b.x+b.z*clamp(values[2],-100.,200.)/100.,cy=b.y+b.w*clamp(values[3],-100.,200.)/100.;",
    "float feather=max(1.,max(0.,values[4]*wavyScale));bool closing=values[5]>.5;",
    "float turn=mod(values[6],360.)*trPi/180.;float cosT=cos(turn),sinT=sin(turn);float reach=0.;",
    "vec2 corners[4]=vec2[4](b.xy,vec2(b.x+b.z,b.y),vec2(b.x,b.y+b.w),b.xy+b.zw);",
    "for(int i=0;i<4;++i){float dx=corners[i].x-cx,dy=corners[i].y-cy;",
    "reach=max(reach,shape==3?sqrt(dx*dx+dy*dy)/.55:irMeasure(shape,dx*cosT+dy*sinT,-dx*sinT+dy*cosT));}",
    "float radius=closing?(1.-completion)*(reach+feather):completion*(reach+feather);",
    "float dx0=p.x-cx,dy0=p.y-cy;float d=irMeasure(shape,dx0*cosT+dy0*sinT,-dx0*sinT+dy0*cosT);",
    "float keep=closing?clamp((radius-d)/feather,0.,1.):clamp((d-(radius-feather))/feather,0.,1.);",
    "return vec4(v.rgb,v.a*trSmooth(keep));}\0"
);
static IRIS_PARAMETERS: Shared<[Parameter; 7]> = Shared([
    number(c"completion", c"Completion", 0.0, 100.0, 0.0, 0.5, Some(c" %"), None),
    choice(c"shape", c"Shape", c"Circle\nDiamond\nSquare\nStar", 4, 0),
    number(c"centerX", c"Center X", -100.0, 200.0, 50.0, 1.0, Some(c" %"), None),
    number(c"centerY", c"Center Y", -100.0, 200.0, 50.0, 1.0, Some(c" %"), None),
    number(c"feather", c"Feather", 0.0, 2000.0, 0.0, 1.0, Some(c" px"), None),
    toggle(c"closing", c"Closing", false, None),
    number(c"rotation", c"Rotation", -3600.0, 3600.0, 0.0, 1.0, Some(c"\u{b0}"), None),
]);
static IRIS_HELP: Shared<[*const c_char; 7]> = Shared([
    c"0 leaves the layer whole, 100 takes it all away".as_ptr(),
    c"The shape that opens (or closes)".as_ptr(),
    c"Where the shape opens from, across the layer".as_ptr(),
    c"Where the shape opens from, down the layer".as_ptr(),
    c"How soft the shape's edge is".as_ptr(),
    c"Keep the layer inside a shape that shrinks, instead of opening a hole".as_ptr(),
    c"How the shape is turned".as_ptr(),
]);

// ---- Venetian Blinds --------------------------------------------------------------
// The layer cut into strips that each close up together, like a blind's slats.
// The slats are laid from the layer's middle: Width grows them and Direction
// turns them about it.
const B_COMPLETION: usize = 0;
const B_ANGLE: usize = 1;
const B_WIDTH: usize = 2;
const B_FEATHER: usize = 3;
unsafe extern "C" fn blinds_inert(v: *const f32, n: i32) -> i32 {
    i32::from(completion_of(values(v, n), B_COMPLETION) <= 0.0)
}
unsafe extern "C" fn blinds_process(
    pixels: *mut c_void,
    width: i32,
    height: i32,
    stride: i32,
    v: *const f32,
    n: i32,
    context: *const Context,
) -> i32 {
    let Some((v, context)) = begin(v, n, context) else { return 1 };
    let completion = completion_of(v, B_COMPLETION) as f32;
    if completion <= 0.0 {
        return 0;
    }
    // Across the slats, worked out as the card's shader works it out -- the
    // angle taken round into 0..360 first, all in single precision -- so the
    // two put a pixel lying right on a slat's edge on the same side of it.
    let turned = value(v, B_ANGLE, 0.0);
    let angle = (turned - 360.0 * (turned / 360.0).floor()) * 3.14159265358979f32 / 180.0;
    let (nx, ny) = (-sin_f32(angle), cos_f32(angle));
    let slat = max(2.0, clamp(f64::from(value(v, B_WIDTH, 40.0)), 1.0, 4000.0) * context.scale) as f32;
    let feather = clamp(max(0.0, f64::from(value(v, B_FEATHER, 0.0)) * context.scale) as f32, 1.0, slat);
    let (mx, my) = middle_of(&box_of(&context, width, height));
    let edge = completion * (slat + feather) - feather;
    let place = raster_place(&context, width, height);
    each_alpha(Pixels::new(pixels, stride), width, height, &context, |y| {
        let down = ((place.y + y) as f32 + 0.5 - my) * ny;
        move |x| {
            let px = (place.x + x) as f32 + 0.5 - mx;
            let q = px * nx + down;
            // How far across its slat the pixel lies.
            let across = q - (snapped(q) / slat).floor() * slat;
            smooth(clamp((across - edge) / feather, 0.0, 1.0))
        }
    });
    0
}
const BLINDS_SHADER: &str = concat!(
    transition_glsl!(),
    "vec4 wavyEffect(vec4 v,vec2 p,vec2 s){",
    "float completion=clamp(values[0],0.,100.)/100.;if(completion<=0.||v.a<=0.)return v;",
    "float angle=mod(values[1],360.)*trPi/180.;float nx=-sin(angle),ny=cos(angle);",
    "float slat=max(2.,clamp(values[2],1.,4000.)*wavyScale);float feather=clamp(max(0.,values[3]*wavyScale),1.,slat);",
    "vec2 c=trMiddle(s);float edge=completion*(slat+feather)-feather;",
    "float q=(p.x-c.x)*nx+(p.y-c.y)*ny;float across=q-slat*float(trFloorDiv(trSnap(q),slat));",
    "return vec4(v.rgb,v.a*trSmooth(clamp((across-edge)/feather,0.,1.)));}\0"
);
static BLINDS_PARAMETERS: Shared<[Parameter; 4]> = Shared([
    number(c"completion", c"Completion", 0.0, 100.0, 0.0, 0.5, Some(c" %"), None),
    number(c"angle", c"Direction", -3600.0, 3600.0, 0.0, 1.0, Some(c"\u{b0}"), None),
    number(c"width", c"Width", 1.0, 4000.0, 40.0, 1.0, Some(c" px"), None),
    number(c"feather", c"Feather", 0.0, 4000.0, 0.0, 1.0, Some(c" px"), None),
]);
static BLINDS_HELP: Shared<[*const c_char; 4]> = Shared([
    c"0 leaves the layer whole, 100 takes it all away".as_ptr(),
    c"0 gives slats across, 90 up and down".as_ptr(),
    c"How wide one slat is, in layer pixels".as_ptr(),
    c"How soft each slat's edge is".as_ptr(),
]);

// ---- Block Dissolve ----------------------------------------------------------------
// The layer goes away in blocks, each at its own moment: a digital break-up.
// The blocks are laid from the layer's middle, so Block Width and Block Height
// grow them about it.
const D_COMPLETION: usize = 0;
const D_WIDTH: usize = 1;
const D_HEIGHT: usize = 2;
const D_SOFTNESS: usize = 3;
const D_SEED: usize = 4;
unsafe extern "C" fn dissolve_inert(v: *const f32, n: i32) -> i32 {
    i32::from(completion_of(values(v, n), D_COMPLETION) <= 0.0)
}
unsafe extern "C" fn dissolve_process(
    pixels: *mut c_void,
    width: i32,
    height: i32,
    stride: i32,
    v: *const f32,
    n: i32,
    context: *const Context,
) -> i32 {
    let Some((v, context)) = begin(v, n, context) else { return 1 };
    let completion = completion_of(v, D_COMPLETION) as f32;
    if completion <= 0.0 {
        return 0;
    }
    let bw = max(1.0, clamp(f64::from(value(v, D_WIDTH, 16.0)), 1.0, 4000.0) * context.scale) as f32;
    let bh = max(1.0, clamp(f64::from(value(v, D_HEIGHT, 16.0)), 1.0, 4000.0) * context.scale) as f32;
    let soft = clamp((f64::from(value(v, D_SOFTNESS, 10.0)) / 100.0) as f32, 0.001, 1.0);
    let seed = (trunc_i32(value(v, D_SEED, 1.0)) as u32).wrapping_mul(2654435761);
    let (mx, my) = middle_of(&box_of(&context, width, height));
    let threshold = completion * (1.0 + soft) - soft;
    let place = raster_place(&context, width, height);
    each_alpha(Pixels::new(pixels, stride), width, height, &context, |y| {
        let by = trunc_i32((((place.y + y) as f32 + 0.5 - my) / bh).floor());
        let row_seed = seed ^ (by as u32).wrapping_mul(668265263);
        move |x| {
            let bx = trunc_i32((((place.x + x) as f32 + 0.5 - mx) / bw).floor());
            let mut h = row_seed ^ (bx as u32).wrapping_mul(374761393);
            h = (h ^ (h >> 13)).wrapping_mul(1274126177);
            h ^= h >> 16;
            let moment = (h & 0xffffff) as f32 / 16777216.0; // when this block goes, 0..1
            clamp((moment - threshold) / soft, 0.0, 1.0)
        }
    });
    0
}
const DISSOLVE_SHADER: &str = concat!(
    transition_glsl!(),
    "vec4 wavyEffect(vec4 v,vec2 p,vec2 s){",
    "float completion=clamp(values[0],0.,100.)/100.;if(completion<=0.||v.a<=0.)return v;",
    "float bw=max(1.,clamp(values[1],1.,4000.)*wavyScale),bh=max(1.,clamp(values[2],1.,4000.)*wavyScale);",
    "float soft=clamp(values[3]/100.,.001,1.);uint seed=uint(int(values[4]))*2654435761u;vec2 c=trMiddle(s);",
    "float threshold=completion*(1.+soft)-soft;",
    "int by=trFloorDiv(p.y-c.y,bh),bx=trFloorDiv(p.x-c.x,bw);",
    "uint h=seed^(uint(bx)*374761393u)^(uint(by)*668265263u);h=(h^(h>>13u))*1274126177u;h^=h>>16u;",
    "float moment=float(h&0xffffffu)/16777216.;return vec4(v.rgb,v.a*clamp((moment-threshold)/soft,0.,1.));}\0"
);
static DISSOLVE_PARAMETERS: Shared<[Parameter; 5]> = Shared([
    number(c"completion", c"Completion", 0.0, 100.0, 0.0, 0.5, Some(c" %"), None),
    number(c"blockWidth", c"Block Width", 1.0, 4000.0, 16.0, 1.0, Some(c" px"), None),
    number(c"blockHeight", c"Block Height", 1.0, 4000.0, 16.0, 1.0, Some(c" px"), None),
    number(c"softness", c"Softness", 0.0, 100.0, 10.0, 1.0, Some(c" %"), None),
    number(c"seed", c"Seed", 0.0, 9999.0, 1.0, 1.0, None, None),
]);
static DISSOLVE_HELP: Shared<[*const c_char; 5]> = Shared([
    c"0 leaves the layer whole, 100 takes it all away".as_ptr(),
    c"How wide one block is, in layer pixels".as_ptr(),
    c"How tall one block is, in layer pixels".as_ptr(),
    c"How gradually each block fades rather than blinks out".as_ptr(),
    c"Another seed, another order the blocks go in".as_ptr(),
]);

// ---- Luma Wipe -------------------------------------------------------------------------
// The layer goes by its own brightness -- the darkest parts first, or with
// Invert the brightest -- or by a cloudy noise, a smoky dissolve. Edge Colour
// glows in a band just ahead of where it is going, like the rim of burning
// paper. The noise is measured from the layer's middle, so Noise Size grows
// its clouds out of it.
const LW_COMPLETION: usize = 0;
const LW_SOFTNESS: usize = 1;
const LW_MAP: usize = 2;
const LW_INVERT: usize = 3;
const LW_SIZE: usize = 4;
const LW_DETAIL: usize = 5;
const LW_SEED: usize = 6;
const LW_EDGE_WIDTH: usize = 7;
const LW_EDGE_COLOUR: usize = 8;
// The noise, the same here as on the card (LUMA_SHADER): a random value at
// each whole point, eased between them, finer layers over coarser ones; -1..1.
fn luma_hash(seed: u32, x: i32, y: i32) -> u32 {
    let mut h = seed ^ (x as u32).wrapping_mul(374761393) ^ (y as u32).wrapping_mul(668265263);
    h = (h ^ (h >> 13)).wrapping_mul(1274126177);
    h ^ (h >> 16)
}
fn luma_lattice(seed: u32, x: i32, y: i32) -> f32 {
    (luma_hash(seed, x, y) & 0xffffff) as f32 / 16777216.0 * 2.0 - 1.0
}
#[inline(always)]
fn luma_noise(seed: u32, mut x: f32, mut y: f32, octaves: i32) -> f32 {
    let (mut sum, mut amplitude, mut total) = (0.0f32, 1.0f32, 0.0f32);
    for o in 0..octaves {
        let (fx, fy) = (x.floor(), y.floor());
        let (ix, iy) = (trunc_i32(fx), trunc_i32(fy));
        let mut u = x - fx;
        let mut w = y - fy;
        u = u * u * u * (u * (u * 6.0 - 15.0) + 10.0);
        w = w * w * w * (w * (w * 6.0 - 15.0) + 10.0);
        let s = seed.wrapping_add((o as u32).wrapping_mul(1013904223));
        let a = luma_lattice(s, ix, iy);
        let b = luma_lattice(s, ix.wrapping_add(1), iy);
        let c = luma_lattice(s, ix, iy.wrapping_add(1));
        let d = luma_lattice(s, ix.wrapping_add(1), iy.wrapping_add(1));
        let top = a + (b - a) * u;
        let bottom = c + (d - c) * u;
        sum += (top + (bottom - top) * w) * amplitude;
        total += amplitude;
        amplitude *= 0.5;
        x = x * 2.0 + 19.19;
        y = y * 2.0 + 7.37;
    }
    sum / total
}
unsafe extern "C" fn luma_inert(v: *const f32, n: i32) -> i32 {
    i32::from(completion_of(values(v, n), LW_COMPLETION) <= 0.0)
}
unsafe extern "C" fn luma_process(
    pixels: *mut c_void,
    width: i32,
    height: i32,
    stride: i32,
    v: *const f32,
    n: i32,
    context: *const Context,
) -> i32 {
    let Some((v, context)) = begin(v, n, context) else { return 1 };
    let completion = completion_of(v, LW_COMPLETION) as f32;
    if completion <= 0.0 {
        return 0;
    }
    let soft = clamp((f64::from(value(v, LW_SOFTNESS, 10.0)) / 100.0) as f32, 0.001, 1.0);
    let noise = lround(value(v, LW_MAP, 0.0)) == 1;
    let invert = value(v, LW_INVERT, 0.0) >= 0.5;
    let size = max(0.5f64, clamp(f64::from(value(v, LW_SIZE, 120.0)), 2.0, 4000.0) * context.scale) as f32;
    let octaves = clamp(lround(value(v, LW_DETAIL, 4.0)), 1, 6);
    let seed = (lround(value(v, LW_SEED, 1.0)) as u32).wrapping_mul(2654435761);
    let edge = clamp(value(v, LW_EDGE_WIDTH, 0.0), 0.0, 50.0) / 100.0;
    let er = clamp(value(v, LW_EDGE_COLOUR, 1.0), 0.0, 1.0);
    let eg = clamp(value(v, LW_EDGE_COLOUR + 1, 0.55), 0.0, 1.0);
    let eb = clamp(value(v, LW_EDGE_COLOUR + 2, 0.15), 0.0, 1.0);
    let ea = clamp(value(v, LW_EDGE_COLOUR + 3, 1.0), 0.0, 1.0);
    let threshold = completion * (1.0 + soft) - soft;
    // The glowing edge comes in over the first tenth of the way, not all at once.
    let lead = min(1.0f32, completion * 10.0) * ea;
    let (mx, my) = middle_of(&box_of(&context, width, height));
    let place = raster_place(&context, width, height);
    let rows = Pixels::new(pixels, stride);
    let w = width.max(0) as usize;
    for_rows(&context, height, #[inline(always)] |begin, end| {
        for y in begin..end {
            // SAFETY: row y of the picture the host handed over, this worker's alone.
            let p = unsafe { rows.floats(y, w * 4) };
            let qy = ((place.y + y) as f32 + 0.5 - my) / size;
            for (x, o) in (0..width).zip(p.chunks_exact_mut(4)) {
                if o[3] <= 0.0 {
                    continue;
                }
                let mut m = if noise {
                    clamp(0.5 + 1.5 * luma_noise(seed, ((place.x + x) as f32 + 0.5 - mx) / size, qy, octaves), 0.0, 1.0)
                } else {
                    clamp(0.2126 * o[0] + 0.7152 * o[1] + 0.0722 * o[2], 0.0, 1.0)
                };
                if invert {
                    m = 1.0 - m;
                }
                let keep = smooth(clamp((m - threshold) / soft, 0.0, 1.0));
                if edge > 0.0 && keep > 0.0 {
                    let e = (1.0 - smooth(clamp((m - threshold) / (soft + edge), 0.0, 1.0))) * lead;
                    o[0] += (er - o[0]) * e;
                    o[1] += (eg - o[1]) * e;
                    o[2] += (eb - o[2]) * e;
                }
                o[3] *= keep;
            }
        }
    });
    0
}
const LUMA_SHADER: &str = concat!(
    transition_glsl!(),
    "uint lwHash(uint s,int x,int y){uint h=s^(uint(x)*374761393u)^(uint(y)*668265263u);h=(h^(h>>13u))*1274126177u;return h^(h>>16u);}",
    "float lwLattice(uint s,int x,int y){return float(lwHash(s,x,y)&0xffffffu)/16777216.*2.-1.;}",
    "float lwNoise(uint seed,vec2 p,int octaves){float sum=0.,amplitude=1.,total=0.;",
    "for(int o=0;o<6;++o){if(o>=octaves)break;vec2 f=floor(p);int ix=int(f.x),iy=int(f.y);vec2 t=p-f;",
    "t=t*t*t*(t*(t*6.-15.)+10.);uint s=seed+uint(o)*1013904223u;",
    "float a=lwLattice(s,ix,iy),b=lwLattice(s,ix+1,iy),c=lwLattice(s,ix,iy+1),d=lwLattice(s,ix+1,iy+1);",
    "float top=a+(b-a)*t.x,bottom=c+(d-c)*t.x;sum+=(top+(bottom-top)*t.y)*amplitude;total+=amplitude;amplitude*=.5;",
    "p=p*2.+vec2(19.19,7.37);}return sum/total;}",
    "vec4 wavyEffect(vec4 v,vec2 p,vec2 s){",
    "float completion=clamp(values[0],0.,100.)/100.;if(completion<=0.||v.a<=0.)return v;",
    "float soft=clamp(values[1]/100.,.001,1.);float m;",
    "if(trWhole(values[2])==1){vec2 c=trMiddle(s);float size=max(.5,clamp(values[4],2.,4000.)*wavyScale);",
    "m=clamp(.5+1.5*lwNoise(uint(trWhole(values[6]))*2654435761u,(p-c)/size,clamp(trWhole(values[5]),1,6)),0.,1.);}",
    "else m=clamp(.2126*v.r+.7152*v.g+.0722*v.b,0.,1.);",
    "if(values[3]>=.5)m=1.-m;",
    "float threshold=completion*(1.+soft)-soft;float keep=trSmooth(clamp((m-threshold)/soft,0.,1.));",
    "float edge=clamp(values[7],0.,50.)/100.;vec3 rgb=v.rgb;",
    "if(edge>0.&&keep>0.){float e=(1.-trSmooth(clamp((m-threshold)/(soft+edge),0.,1.)))*min(1.,completion*10.)*clamp(values[11],0.,1.);",
    "rgb+=(clamp(vec3(values[8],values[9],values[10]),0.,1.)-rgb)*e;}",
    "return vec4(rgb,v.a*keep);}\0"
);
unsafe extern "C" fn luma_controls(v: *const f32, n: i32, parameter: i32) -> u32 {
    let v = values(v, n);
    if (4..=6).contains(&parameter) {
        return if lround(value(v, LW_MAP, 0.0)) == 1 { 0 } else { WFX_CONTROL_HIDDEN };
    }
    if parameter == 8 {
        return if value(v, LW_EDGE_WIDTH, 0.0) > 0.0 { 0 } else { WFX_CONTROL_DIMMED };
    }
    0
}
static LUMA_PARAMETERS: Shared<[Parameter; 9]> = Shared([
    number(c"completion", c"Completion", 0.0, 100.0, 0.0, 0.5, Some(c" %"), None),
    number(c"softness", c"Softness", 0.0, 100.0, 10.0, 1.0, Some(c" %"), None),
    choice(c"map", c"Goes By", c"Brightness\nNoise", 2, 0),
    toggle(c"invert", c"Invert", false, None),
    number(c"size", c"Noise Size", 2.0, 4000.0, 120.0, 1.0, Some(c" px"), None),
    number(c"detail", c"Noise Detail", 1.0, 6.0, 4.0, 1.0, None, None),
    number(c"seed", c"Seed", 0.0, 9999.0, 1.0, 1.0, None, None),
    number(c"edgeWidth", c"Edge Width", 0.0, 50.0, 0.0, 0.5, Some(c" %"), None),
    color(c"edgeColor", c"Edge Colour", 1.0, 0.55, 0.15, 1.0),
]);
static LUMA_HELP: Shared<[*const c_char; 9]> = Shared([
    c"0 leaves the layer whole, 100 takes it all away".as_ptr(),
    c"How gradually each part fades rather than blinks out".as_ptr(),
    c"Brightness: the darkest parts go first. Noise: a cloudy pattern decides, like smoke or burning paper".as_ptr(),
    c"The other way round: the brightest parts (or the noise's light patches) go first".as_ptr(),
    c"How big the noise's clouds are, in layer pixels".as_ptr(),
    c"How many finer layers of noise roughen the clouds' edges".as_ptr(),
    c"Another seed, another pattern".as_ptr(),
    c"How wide a band glows in Edge Colour just ahead of where it is going".as_ptr(),
    c"The colour of the glowing edge".as_ptr(),
]);

// ---- Page Peel -----------------------------------------------------------------
// The layer peeled back like a sheet of paper. A fold crosses it in Direction;
// behind the fold the sheet rolls up round a cylinder of Curl Radius and lies
// back over the rest, face down: the picture mirrored, seen through paper of
// Paper Colour. In section, along the direction, with the fold at f and the
// sheet flat beyond it, the part that came from f - a lies
//   on the curl's near half, a = R t:      at f - R sin t, height R (1 - cos t), face up
//   on its far half,  a = R (pi - t):      at f - R sin t, height R (1 + cos t), face down
//   on the flap,      a = pi R + u:        at f + u,       height 2R,            face down
// so a pixel at s takes from those, highest last. The curl throws a shadow on
// what it has uncovered, the flap's edge one on the sheet. At 100 the whole
// sheet has turned over past the layer's place, its shadow with it.
const PP_COMPLETION: usize = 0;
const PP_ANGLE: usize = 1;
const PP_RADIUS: usize = 2;
const PP_COVER: usize = 3;
const PP_PAPER: usize = 4;
const PP_LIGHT: usize = PP_PAPER + 4;
const PP_SHADOW: usize = PP_LIGHT + 1;
unsafe extern "C" fn peel_inert(v: *const f32, n: i32) -> i32 {
    i32::from(!(clamp(f64::from(value(values(v, n), PP_COMPLETION, 0.0)), 0.0, 100.0) > 0.0))
}
fn peel_shadow_width(radius: f64) -> f64 {
    radius * 0.75 + 4.0
}
fn peel_radius(v: &[f32], scale: f64) -> f64 {
    max(0.5f64, clamp(f64::from(value(v, PP_RADIUS, 80.0)), 2.0, 2000.0) * scale)
}
/// As far as the sheet goes past its place: its curl and shadow beyond the far
/// side at the end, and the flap, which is as long as the sheet less the curl.
/// Measured on the box's diagonal, the longest the sheet is in any direction.
fn peel_reach_of(v: &[f32], scale: f64, context: Option<&Context>) -> f64 {
    let radius = peel_radius(v, scale);
    let shadow = peel_shadow_width(radius);
    let extent = match context {
        Some(c) if c.box_width > 0.0 && c.box_height > 0.0 => c.box_width.hypot(c.box_height) * scale,
        _ => 0.0,
    };
    (max(radius + shadow, extent - (PI - 2.0) * radius + 2.0 * shadow) + shadow + 2.0).ceil()
}
unsafe extern "C" fn peel_reach_with_data(v: *const f32, n: i32, scale: f64, context: *const Context) -> f64 {
    let context = Context::read(context);
    peel_reach_of(values(v, n), scale, context.as_ref())
}
unsafe extern "C" fn peel_reach(v: *const f32, n: i32, scale: f64) -> f64 {
    peel_reach_of(values(v, n), scale, None)
}
/// A picture (all of the layer, or the part of it that has anything) read
/// from between its pixels.
struct Sheet<'a> {
    source: &'a [f32],
    cw: i32,
    ch: i32,
    cx0: i32,
    cy0: i32,
}
impl Sheet<'_> {
    /// The sheet at a point of the raster, straight from between its pixels.
    #[inline(always)]
    fn sample(&self, qx: f64, qy: f64, out: &mut [f32; 4]) {
        let fx = qx - 0.5 - f64::from(self.cx0);
        let fy = qy - 0.5 - f64::from(self.cy0);
        *out = [0.0; 4];
        if !(fx > -1.0 && fy > -1.0 && fx < f64::from(self.cw) && fy < f64::from(self.ch)) {
            return;
        }
        let x0 = trunc_f64_i32(fx.floor());
        let y0 = trunc_f64_i32(fy.floor());
        let tx = (fx - f64::from(x0)) as f32;
        let ty = (fy - f64::from(y0)) as f32;
        let weights = [(1.0 - tx) * (1.0 - ty), tx * (1.0 - ty), (1.0 - tx) * ty, tx * ty];
        let taps = [[x0, y0], [x0 + 1, y0], [x0, y0 + 1], [x0 + 1, y0 + 1]];
        for t in 0..4 {
            let (px, py) = (taps[t][0], taps[t][1]);
            if px < 0 || py < 0 || px >= self.cw || py >= self.ch || weights[t] <= 0.0 {
                continue;
            }
            let at = (py as usize * self.cw as usize + px as usize) * 4;
            for c in 0..4 {
                out[c] += weights[t] * self.source[at + c];
            }
        }
    }
}
/// What a pixel of the sheet's flap, curl or flat part is made from.
struct Peel<'a> {
    sheet: Sheet<'a>,
    fold: f64,
    dx: f64,
    dy: f64,
}
impl Peel<'_> {
    /// The part of the sheet that came from arc a behind the fold: moved back
    /// along the direction to where it was.
    #[inline(always)]
    fn from(&self, a: f64, s: f64, px: f64, py: f64, out: &mut [f32; 4]) {
        let shift = self.fold - a - s;
        self.sheet.sample(px + shift * self.dx, py + shift * self.dy, out);
    }
}
unsafe extern "C" fn peel_process(
    pixels: *mut c_void,
    width: i32,
    height: i32,
    stride: i32,
    v: *const f32,
    n: i32,
    context: *const Context,
) -> i32 {
    let Some((v, context)) = begin(v, n, context) else { return 1 };
    let completion = clamp(f64::from(value(v, PP_COMPLETION, 0.0)), 0.0, 100.0) / 100.0;
    if !(completion > 0.0) || width <= 0 || height <= 0 {
        return 0;
    }
    let scale = if context.scale > 0.0 { context.scale } else { 1.0 };
    let angle = f64::from(value(v, PP_ANGLE, 225.0)) * PI / 180.0;
    let (dx, dy) = (angle.cos(), angle.sin());
    let radius = peel_radius(v, scale);
    let shadow_width = peel_shadow_width(radius);
    let cover = (clamp(f64::from(value(v, PP_COVER, 60.0)), 0.0, 100.0) / 100.0) as f32 * clamp(value(v, PP_PAPER + 3, 1.0), 0.0, 1.0);
    let paper = [
        clamp(value(v, PP_PAPER, 0.95), 0.0, 1.0),
        clamp(value(v, PP_PAPER + 1, 0.94), 0.0, 1.0),
        clamp(value(v, PP_PAPER + 2, 0.92), 0.0, 1.0),
    ];
    let light = (clamp(f64::from(value(v, PP_LIGHT, 60.0)), 0.0, 100.0) / 100.0) as f32;
    let shade = (clamp(f64::from(value(v, PP_SHADOW, 50.0)), 0.0, 100.0) / 100.0) as f32;
    // The box in this raster's own pixels, and how far along the direction it
    // reaches, corner to corner.
    let b = box_of(&context, width, height);
    let place = raster_place(&context, width, height);
    let bx = b.x - f64::from(place.x);
    let by = b.y - f64::from(place.y);
    let (mut low, mut high) = (1e300f64, -1e300f64);
    for cx in [bx, bx + b.w] {
        for cy in [by, by + b.h] {
            low = min(low, cx * dx + cy * dy);
            high = max(high, cx * dx + cy * dy);
        }
    }
    // Where the fold is: from the near side at 0 to past the far side, the
    // curl and its shadow too, at 100.
    let fold = low + (high - low + radius + shadow_width) * completion;
    // The layer as it is, kept to be read from: only the rows and columns where
    // there is anything, each row's ends found on the workers.
    let rows = Pixels::new(pixels, stride);
    let mut row_first = vec![width; height as usize];
    let mut row_last = vec![-1i32; height as usize];
    {
        let (first_at, last_at) = (Bands(row_first.as_mut_ptr()), Bands(row_last.as_mut_ptr()));
        for_rows(&context, height, #[inline(always)] |begin, end| {
            for y in begin..end {
                // SAFETY: row y of the picture, and this worker's own entries.
                let line = unsafe { rows.floats(y, width as usize * 4) };
                let mut first = 0usize;
                while first < width as usize && !(line[first * 4 + 3] > 0.0) {
                    first += 1;
                }
                if first == width as usize {
                    continue;
                }
                let mut last = width as usize - 1;
                while !(line[last * 4 + 3] > 0.0) {
                    last -= 1;
                }
                unsafe {
                    *first_at.at(y as usize) = first as i32;
                    *last_at.at(y as usize) = last as i32;
                }
            }
        });
    }
    let (mut cx0, mut cy0, mut cx1, mut cy1) = (width, height, -1i32, -1i32);
    for y in 0..height {
        if row_last[y as usize] >= 0 {
            cx0 = min(cx0, row_first[y as usize]);
            cx1 = max(cx1, row_last[y as usize]);
            cy0 = min(cy0, y);
            cy1 = y;
        }
    }
    if cx1 < cx0 {
        return 0;
    }
    let (cw, ch) = (cx1 - cx0 + 1, cy1 - cy0 + 1);
    let mut kept = Scratch::new(cw as usize * ch as usize * 4);
    let copy = Shared32(kept.as_mut_ptr());
    for_rows(&context, ch, #[inline(always)] |begin, end| {
        for y in begin..end {
            // SAFETY: row cy0 + y of the picture and row y of the copy, this worker's alone.
            unsafe {
                std::ptr::copy_nonoverlapping(rows.row_ptr(cy0 + y).add(cx0 as usize * 4), copy.at(y as usize * cw as usize * 4), cw as usize * 4);
            }
        }
    });
    let source = kept.as_slice();
    // The sheet's near end along the direction: the flap, as long as what has
    // been peeled less the half turn of the curl, ends at most this far on.
    let mut content_low = 1e300f64;
    for cx in [f64::from(cx0), f64::from(cx1 + 1)] {
        for cy in [f64::from(cy0), f64::from(cy1 + 1)] {
            content_low = min(content_low, cx * dx + cy * dy);
        }
    }
    let flap_end = fold + max(0.0f64, fold - content_low - PI * radius);
    // A pixel's length along the direction, for the curl's soft outline.
    let pixel_along = max(1e-6f64, dx.abs() + dy.abs());
    let peel = Peel { sheet: Sheet { source, cw, ch, cx0, cy0 }, fold, dx, dy };
    // The back of the sheet: the picture through the paper.
    let back = {
        #[inline(always)]
        |c: &mut [f32; 4]| {
            for k in 0..3 {
                c[k] = c[k] * (1.0 - cover) + paper[k] * c[3] * cover;
            }
        }
    };
    // Light on the curl: darker where it turns away, a glint near the top.
    let lit = {
        #[inline(always)]
        |c: &mut [f32; 4], cosine: f64, glint: bool| {
            let f = 1.0f32 - light * 0.55 * (1.0 - cosine) as f32;
            for k in 0..3 {
                c[k] *= f;
            }
            if glint && light > 0.0 {
                let off = (cosine - 0.8) / 0.12;
                let g = light * 0.3 * (-off * off).exp() as f32;
                for k in 0..3 {
                    c[k] += (c[3] - c[k]) * g;
                }
            }
        }
    };
    let over = {
        #[inline(always)]
        |o: &mut [f32; 4], top: &[f32; 4]| {
            let keep = 1.0f32 - top[3];
            for k in 0..4 {
                o[k] = top[k] + o[k] * keep;
            }
        }
    };
    let darken = {
        #[inline(always)]
        |o: &mut [f32; 4], amount: f32| {
            if !(amount > 0.0) {
                return;
            }
            for k in 0..3 {
                o[k] *= 1.0 - amount;
            }
            o[3] = amount + o[3] * (1.0 - amount);
        }
    };
    let (back, lit, over, darken, peel) = (&back, &lit, &over, &darken, &peel);
    for_rows(&context, height, #[inline(always)] |begin, end| {
        for y in begin..end {
            // SAFETY: row y of the picture, this worker's alone.
            let line = unsafe { rows.floats(y, width as usize * 4) };
            let py = f64::from(y) + 0.5;
            for x in 0..width {
                let px = f64::from(x) + 0.5;
                let s = px * dx + py * dy;
                let mut o = [0.0f32; 4];
                let mut c = [0.0f32; 4];
                if s >= fold {
                    // The sheet where it still lies flat, as it was.
                    if x >= cx0 && x <= cx1 && y >= cy0 && y <= cy1 {
                        let at = ((y - cy0) as usize * cw as usize + (x - cx0) as usize) * 4;
                        o.copy_from_slice(&source[at..at + 4]);
                    }
                    // The flap itself, face down, over it.
                    let mut flap = [0.0f32; 4];
                    if s <= flap_end + 1.0 {
                        peel.from(PI * radius + (s - fold), s, px, py, &mut flap);
                    }
                    // Where the flap does not hide it, the flap's edge throws a shadow
                    // on it: the nearer the edge, the darker. The edge is found along
                    // the direction, a quarter of the shadow's width at a time, then
                    // halved down to a sixty-fourth, so the shadow fades smoothly.
                    if shade > 0.0 && flap[3] < 1.0 && s <= flap_end + shadow_width {
                        let mut flap_at = {
                            #[inline(always)]
                            |t: f64| {
                                if s - t < fold - 1e-9 {
                                    return 0.0f32;
                                }
                                peel.from(PI * radius + (s - t - fold), s, px, py, &mut c);
                                c[3]
                            }
                        };
                        // The edge is where the flap's cover crosses a half, read between
                        // the last two distances; how dark, from the flap a little inside it.
                        let (mut shy, mut past) = (0.0f64, -1.0f64);
                        let (mut shy_cover, mut past_cover) = (flap[3], 0.0f32);
                        // No further than the fold, where the flap begins: a step that
                        // passed it would miss a flap narrower than a step there.
                        let reachable = min(shadow_width, s - fold);
                        let mut k = 1;
                        while k <= 4 && past < 0.0 {
                            let t = min(shadow_width * f64::from(k) / 4.0, reachable);
                            let a = flap_at(t);
                            if a >= 0.5 {
                                past = t;
                                past_cover = a;
                            } else {
                                shy = t;
                                shy_cover = a;
                            }
                            if t >= reachable {
                                break;
                            }
                            k += 1;
                        }
                        if past > 0.0 {
                            for _ in 0..4 {
                                let middle = (shy + past) / 2.0;
                                let a = flap_at(middle);
                                if a >= 0.5 {
                                    past = middle;
                                    past_cover = a;
                                } else {
                                    shy = middle;
                                    shy_cover = a;
                                }
                            }
                            let edge = shy + (past - shy) * clamp(f64::from(0.5f32 - shy_cover) / max(1e-6f64, f64::from(past_cover - shy_cover)), 0.0, 1.0);
                            let body = max(past_cover, flap_at(past + 2.0));
                            let fall = (1.0 - edge / shadow_width) as f32;
                            darken(&mut o, shade * 0.5 * body * fall * fall);
                        }
                    }
                    if flap[3] > 0.0 {
                        back(&mut flap);
                        over(&mut o, &flap);
                    }
                } else if s > fold - radius - shadow_width {
                    // The curl, its outline softened over a pixel.
                    let inside = clamp((s - (fold - radius)) / pixel_along + 0.5, 0.0, 1.0) as f32;
                    // The curl's shadow on what it has uncovered, outside its outline
                    // only, as wide as the sheet is where the curl turns. (Within the
                    // outline the curl lies over it, or, where the sheet is too short
                    // to reach round there, nothing does.)
                    if shade > 0.0 && inside < 1.0 {
                        peel.from(radius * PI / 2.0, s, px, py, &mut c);
                        let rise = clamp((s - (fold - radius - shadow_width)) / shadow_width, 0.0, 1.0) as f32;
                        darken(&mut o, shade * 0.6 * rise * rise * c[3]);
                    }
                    if inside > 0.0 {
                        let turned = clamp((fold - s) / radius, 0.0, 1.0).asin();
                        let cosine = turned.cos();
                        peel.from(radius * turned, s, px, py, &mut c);
                        if c[3] > 0.0 {
                            lit(&mut c, cosine, false);
                            for k in 0..4 {
                                c[k] *= inside;
                            }
                            over(&mut o, &c);
                        }
                        peel.from(radius * (PI - turned), s, px, py, &mut c);
                        if c[3] > 0.0 {
                            back(&mut c);
                            lit(&mut c, cosine, true);
                            for k in 0..4 {
                                c[k] *= inside;
                            }
                            over(&mut o, &c);
                        }
                    }
                }
                line[x as usize * 4..x as usize * 4 + 4].copy_from_slice(&o);
            }
        }
    });
    0
}
unsafe extern "C" fn peel_controls(v: *const f32, n: i32, parameter: i32) -> u32 {
    if parameter == 4 {
        return if value(values(v, n), PP_COVER, 60.0) > 0.0 { 0 } else { WFX_CONTROL_DIMMED };
    }
    0
}
static PEEL_PARAMETERS: Shared<[Parameter; 7]> = Shared([
    number(c"completion", c"Completion", 0.0, 100.0, 0.0, 0.5, Some(c" %"), None),
    angle(c"angle", c"Direction", 225.0, None),
    number(c"radius", c"Curl Radius", 2.0, 2000.0, 80.0, 1.0, Some(c" px"), None),
    number(c"cover", c"Paper", 0.0, 100.0, 60.0, 1.0, Some(c" %"), None),
    color(c"paperColor", c"Paper Colour", 0.95, 0.94, 0.92, 1.0),
    number(c"light", c"Light", 0.0, 100.0, 60.0, 1.0, Some(c" %"), None),
    number(c"shadow", c"Shadow", 0.0, 100.0, 50.0, 1.0, Some(c" %"), None),
]);
static PEEL_HELP: Shared<[*const c_char; 7]> = Shared([
    c"0 leaves the layer flat, 100 has turned it over and away".as_ptr(),
    c"Which way the fold travels across the layer: 225 starts at the bottom right corner".as_ptr(),
    c"How tightly the sheet rolls, in layer pixels".as_ptr(),
    c"How much the back of the sheet is paper: 0 shows the picture through it, mirrored".as_ptr(),
    c"The colour of the paper on the back".as_ptr(),
    c"How much the curl is lit and shaded as it turns".as_ptr(),
    c"How dark the shadows of the curl and of the turned-back flap are".as_ptr(),
]);

// ---- Card Flip ------------------------------------------------------------------
// The layer cut into a grid of cards that turn over one after another, a wave
// of turns crossing it in Direction (Randomness shuffles when each card goes).
// A card turns about its own middle -- Sideways like a door, Up and Over like
// a flip clock, or Mixed, each its own way -- seen by a camera Perspective
// away, darkening as it turns edge on. The layer is the cards' front, turning
// away to show the Other Side (clear, so what lies beneath shows, or a
// colour), or their back, turning into view, upright once a card has turned
// right over: two layers, one over the other, with the same settings and one
// on each side, make one card wipe from one picture to the other. A card at
// rest is its cell of the layer to the pixel; a turning one is found for each
// pixel by running the camera backwards, its edges smoothed over a pixel, and
// where cards cover the same pixel the nearer is drawn over the farther.
const CF_COMPLETION: usize = 0;
const CF_COLUMNS: usize = 1;
const CF_ROWS: usize = 2;
const CF_TURN: usize = 3;
const CF_DIRECTION: usize = 4;
const CF_FLIP_TIME: usize = 5;
const CF_RANDOMNESS: usize = 6;
const CF_SIDE: usize = 7;
const CF_OTHER: usize = 8;
const CF_OTHER_COLOUR: usize = 9;
const CF_PERSPECTIVE: usize = CF_OTHER_COLOUR + 4;
const CF_SHADING: usize = CF_PERSPECTIVE + 1;
const CF_SEED: usize = CF_SHADING + 1;
/// How near in depth, in raster pixels, two cards' pieces of a pixel are taken
/// to be one surface.
const CARD_SAME_DEPTH: f64 = 0.01;
/// Nothing to do at 0 for a layer on the cards' front; one on their back is
/// not shown until the cards turn.
fn card_is_inert(v: &[f32]) -> bool {
    !(clamp(f64::from(value(v, CF_COMPLETION, 0.0)), 0.0, 100.0) > 0.0) && !(value(v, CF_SIDE, 0.0) > 0.5)
}
unsafe extern "C" fn card_inert(v: *const f32, n: i32) -> i32 {
    i32::from(card_is_inert(values(v, n)))
}
fn card_count(v: &[f32], index: usize, fallback: f32) -> i32 {
    lround_f64(clamp(f64::from(value(v, index, fallback)), 1.0, 200.0))
}
/// How far the camera stands from the layer, which is `extent` across at its
/// widest and cut into cards `card` across at their widest: Perspective 100
/// brings it to 0.7 of the layer, 0 sends it far off for a flat look, and it
/// never stands so close that a card turning edge on comes near it.
fn card_distance(v: &[f32], extent: f64, card: f64) -> f64 {
    let p = clamp(f64::from(value(v, CF_PERSPECTIVE, 40.0)), 0.0, 100.0) / 100.0;
    let distant = 1e6 * max(max(extent, card), 1.0);
    max(if p > 1e-6 { min(0.7 * extent / p, distant) } else { distant }, 1.5 * card)
}
/// The farthest a turning card comes out past its cell: edge on, its near edge
/// is half a card nearer the camera and magnified D / (D - card / 2) about the
/// middle of the layer. Asked with the values at the start, the host's way for
/// a reach that follows the layer's size, so it holds whatever Completion does.
unsafe extern "C" fn card_reach_with_data(v: *const f32, n: i32, scale: f64, context: *const Context) -> f64 {
    let Some(context) = Context::read(context) else { return 0.0 };
    if !(context.box_width > 0.0 && context.box_height > 0.0) {
        return 0.0;
    }
    let v = values(v, n);
    let w = context.box_width * scale;
    let h = context.box_height * scale;
    let card = max(w / f64::from(card_count(v, CF_COLUMNS, 12.0)), h / f64::from(card_count(v, CF_ROWS, 7.0)));
    let extent = max(w, h);
    let distance = card_distance(v, extent, card);
    (extent / 2.0 * (card / 2.0) / (distance - card / 2.0) * 1.25 + 4.0).ceil()
}
#[derive(Clone, Copy, Default)]
struct FlipCard {
    column: i32,
    row: i32,
    /// its middle in the raster
    cx: f64,
    cy: f64,
    /// where it comes in the wave, 0..1
    order: f64,
    /// its own place, 0..1, for Randomness
    shuffle: f64,
    /// turns about its upright middle, or its level one
    sideways: bool,
    /// which edge comes towards the camera
    turn_sign: f64,
    // This frame.
    /// 0 at rest face up, 1 turning, 2 at rest turned over
    state: i32,
    sine: f64,
    cosine: f64,
    /// the camera run backwards: a raster point to the card's own
    g: [f64; 9],
    /// its front towards the camera
    facing: bool,
    /// raster pixels a turning card may touch
    x0: i32,
    y0: i32,
    x1: i32,
    y1: i32,
}
/// Each row's first and last pixel with anything in it (width and -1 for a
/// row with nothing), found on the host's workers.
fn row_ends(rows: Pixels, context: &Context, width: i32, height: i32) -> (Vec<i32>, Vec<i32>) {
    let mut row_first = vec![width; height as usize];
    let mut row_last = vec![-1i32; height as usize];
    {
        let (first_at, last_at) = (Bands(row_first.as_mut_ptr()), Bands(row_last.as_mut_ptr()));
        for_rows(context, height, #[inline(always)] |begin, end| {
            for y in begin..end {
                // SAFETY: row y of the picture, and this worker's own entries.
                let line = unsafe { rows.floats(y, width as usize * 4) };
                let mut first = 0usize;
                while first < width as usize && !(line[first * 4 + 3] > 0.0) {
                    first += 1;
                }
                if first == width as usize {
                    continue;
                }
                let mut last = width as usize - 1;
                while !(line[last * 4 + 3] > 0.0) {
                    last -= 1;
                }
                unsafe {
                    *first_at.at(y as usize) = first as i32;
                    *last_at.at(y as usize) = last as i32;
                }
            }
        });
    }
    (row_first, row_last)
}
#[derive(Clone, Copy)]
struct Hit {
    z: f64,
    c: [f32; 4],
}
unsafe extern "C" fn card_process(
    pixels: *mut c_void,
    width: i32,
    height: i32,
    stride: i32,
    v: *const f32,
    n: i32,
    context: *const Context,
) -> i32 {
    let Some((v, context)) = begin(v, n, context) else { return 1 };
    if card_is_inert(v) || width <= 0 || height <= 0 {
        return 0;
    }
    let completion = clamp(f64::from(value(v, CF_COMPLETION, 0.0)), 0.0, 100.0) / 100.0;
    let columns = card_count(v, CF_COLUMNS, 12.0);
    let rows_n = card_count(v, CF_ROWS, 7.0);
    let turn = lround_f64(clamp(f64::from(value(v, CF_TURN, 0.0)), 0.0, 2.0));
    let direction = f64::from(value(v, CF_DIRECTION, 0.0)) * PI / 180.0;
    let (dx, dy) = (direction.cos(), direction.sin());
    let flip_time = clamp(f64::from(value(v, CF_FLIP_TIME, 30.0)), 1.0, 100.0) / 100.0;
    let randomness = clamp(f64::from(value(v, CF_RANDOMNESS, 0.0)), 0.0, 100.0) / 100.0;
    let layer_on_back = value(v, CF_SIDE, 0.0) > 0.5;
    let coloured = value(v, CF_OTHER, 0.0) > 0.5;
    let other_alpha = clamp(value(v, CF_OTHER_COLOUR + 3, 1.0), 0.0, 1.0);
    let other = [
        clamp(value(v, CF_OTHER_COLOUR, 0.1), 0.0, 1.0) * other_alpha,
        clamp(value(v, CF_OTHER_COLOUR + 1, 0.1), 0.0, 1.0) * other_alpha,
        clamp(value(v, CF_OTHER_COLOUR + 2, 0.12), 0.0, 1.0) * other_alpha,
    ];
    let shading = clamp(f64::from(value(v, CF_SHADING, 40.0)), 0.0, 100.0) / 100.0;
    let seed = (trunc_i32(value(v, CF_SEED, 1.0)) as u32).wrapping_mul(2654435761);
    // The cards cover the layer's box and anything drawn beyond it.
    let b = box_of(&context, width, height);
    let place = raster_place(&context, width, height);
    let mut gx0 = b.x - f64::from(place.x);
    let mut gy0 = b.y - f64::from(place.y);
    let mut gx1 = gx0 + b.w;
    let mut gy1 = gy0 + b.h;
    let rows = Pixels::new(pixels, stride);
    let (row_first, row_last) = row_ends(rows, &context, width, height);
    let mut anything = false;
    for y in 0..height {
        if row_last[y as usize] >= 0 {
            anything = true;
            gx0 = min(gx0, f64::from(row_first[y as usize]));
            gx1 = max(gx1, f64::from(row_last[y as usize] + 1));
            gy0 = min(gy0, f64::from(y));
            gy1 = max(gy1, f64::from(y + 1));
        }
    }
    // Nothing to turn: cards cut from nothing show nothing on either side.
    if !anything || !(gx1 - gx0 > 0.0 && gy1 - gy0 > 0.0) {
        return 0;
    }
    let cw = (gx1 - gx0) / f64::from(columns);
    let ch = (gy1 - gy0) / f64::from(rows_n);
    let (half_w, half_h) = (cw / 2.0, ch / 2.0);
    let mx0 = (gx0 + gx1) / 2.0;
    let my0 = (gy0 + gy1) / 2.0;
    let distance = card_distance(v, max(gx1 - gx0, gy1 - gy0), max(cw, ch));
    // The cards, and when each turns: its place along the wave, shuffled by
    // Randomness, then a start that lets the last of them finish at 100.
    let mut cards = vec![FlipCard { cosine: 1.0, ..FlipCard::default() }; columns as usize * rows_n as usize];
    let (mut low, mut high) = (1e300f64, -1e300f64);
    for j in 0..rows_n {
        for i in 0..columns {
            let c = &mut cards[j as usize * columns as usize + i as usize];
            c.column = i;
            c.row = j;
            c.cx = gx0 + (f64::from(i) + 0.5) * cw;
            c.cy = gy0 + (f64::from(j) + 0.5) * ch;
            let along = (c.cx - mx0) * dx + (c.cy - my0) * dy;
            low = min(low, along);
            high = max(high, along);
            let mut h = seed ^ (i as u32).wrapping_mul(374761393) ^ (j as u32).wrapping_mul(668265263);
            h = (h ^ (h >> 13)).wrapping_mul(1274126177);
            h ^= h >> 16;
            c.sideways = turn == 0 || (turn == 2 && (h & 0x1000000) == 0);
            c.turn_sign = if c.sideways {
                if dx >= 0.0 {
                    1.0
                } else {
                    -1.0
                }
            } else if dy >= 0.0 {
                1.0
            } else {
                -1.0
            };
            c.shuffle = f64::from(h & 0xffffff) / 16777216.0;
        }
    }
    for c in cards.iter_mut() {
        let along = if high - low > 1e-9 { ((c.cx - mx0) * dx + (c.cy - my0) * dy - low) / (high - low) } else { 0.0 };
        c.order = along * (1.0 - randomness) + c.shuffle * randomness;
        let t = clamp((completion - c.order * (1.0 - flip_time)) / flip_time, 0.0, 1.0);
        c.state = if t <= 0.0 {
            0
        } else if t >= 1.0 {
            2
        } else {
            1
        };
        if c.state != 1 {
            continue;
        }
        let angle = PI * t * t * (3.0 - 2.0 * t);
        c.sine = angle.sin();
        c.cosine = angle.cos();
        // Where the camera puts the card's point (x, y) from its middle, as
        // (X, Y, W) with the point at (X / W, Y / W): linear in x and y.
        let s = c.turn_sign * c.sine;
        let d = distance;
        let mut m = [0.0f64; 9];
        if c.sideways {
            let col0 = [d * c.cosine + mx0 * s, my0 * s, s];
            m[0] = col0[0];
            m[3] = col0[1];
            m[6] = col0[2];
            m[1] = 0.0;
            m[4] = d;
            m[7] = 0.0;
        } else {
            m[0] = d;
            m[3] = 0.0;
            m[6] = 0.0;
            m[1] = mx0 * s;
            m[4] = d * c.cosine + my0 * s;
            m[7] = s;
        }
        m[2] = d * c.cx;
        m[5] = d * c.cy;
        m[8] = d;
        // Its adjugate runs it backwards (the scale it leaves cancels in X / W).
        c.g[0] = m[4] * m[8] - m[5] * m[7];
        c.g[1] = m[2] * m[7] - m[1] * m[8];
        c.g[2] = m[1] * m[5] - m[2] * m[4];
        c.g[3] = m[5] * m[6] - m[3] * m[8];
        c.g[4] = m[0] * m[8] - m[2] * m[6];
        c.g[5] = m[2] * m[3] - m[0] * m[5];
        c.g[6] = m[3] * m[7] - m[4] * m[6];
        c.g[7] = m[1] * m[6] - m[0] * m[7];
        c.g[8] = m[0] * m[4] - m[1] * m[3];
        c.facing = m[0] * c.g[0] + m[1] * c.g[3] + m[2] * c.g[6] > 0.0;
        let (mut left, mut top, mut right, mut bottom) = (1e300f64, 1e300f64, -1e300f64, -1e300f64);
        for x in [-half_w, half_w] {
            for y in [-half_h, half_h] {
                let xx = m[0] * x + m[1] * y + m[2];
                let yy = m[3] * x + m[4] * y + m[5];
                let ww = m[6] * x + m[7] * y + m[8];
                left = min(left, xx / ww);
                right = max(right, xx / ww);
                top = min(top, yy / ww);
                bottom = max(bottom, yy / ww);
            }
        }
        c.x0 = trunc_f64_i32(max(-1.0f64, left - 1.0).floor());
        c.y0 = trunc_f64_i32(max(-1.0f64, top - 1.0).floor());
        c.x1 = trunc_f64_i32(min(f64::from(width), right + 1.0).ceil());
        c.y1 = trunc_f64_i32(min(f64::from(height), bottom + 1.0).ceil());
    }
    // Which cards may cover a pixel: in cells the size of a card, across the
    // whole raster. A card at rest lies in its own cell only; a turning one in
    // every cell its outline reaches.
    let i_low = trunc_f64_i32(((0.0 - gx0) / cw).floor());
    let i_high = trunc_f64_i32(((f64::from(width) - gx0) / cw).floor());
    let j_low = trunc_f64_i32(((0.0 - gy0) / ch).floor());
    let j_high = trunc_f64_i32(((f64::from(height) - gy0) / ch).floor());
    let bins_across = i_high - i_low + 1;
    let bins_down = j_high - j_low + 1;
    let bin_of = |i: i32, j: i32| (clamp(j, j_low, j_high) - j_low) as usize * bins_across as usize + (clamp(i, i_low, i_high) - i_low) as usize;
    let mut bin_start = vec![0u32; bins_across as usize * bins_down as usize + 1];
    let mut in_bins: Vec<u32> = Vec::new();
    for pass in 0..2 {
        let mut filled: Vec<u32> = Vec::new();
        if pass == 1 {
            for b in 1..bin_start.len() {
                bin_start[b] += bin_start[b - 1];
            }
            in_bins = vec![0u32; *bin_start.last().unwrap_or(&0) as usize];
            filled = bin_start[..bin_start.len() - 1].to_vec();
        }
        for (k, c) in cards.iter().enumerate() {
            let (mut i0, mut i1, mut j0, mut j1) = (c.column, c.column, c.row, c.row);
            if c.state == 1 {
                if c.x1 < c.x0 || c.y1 < c.y0 {
                    continue;
                }
                i0 = max(i_low, trunc_f64_i32(((f64::from(c.x0) - gx0) / cw).floor()));
                i1 = min(i_high, trunc_f64_i32(((f64::from(c.x1 + 1) - gx0) / cw).floor()));
                j0 = max(j_low, trunc_f64_i32(((f64::from(c.y0) - gy0) / ch).floor()));
                j1 = min(j_high, trunc_f64_i32(((f64::from(c.y1 + 1) - gy0) / ch).floor()));
            } else if c.column < i_low || c.column > i_high || c.row < j_low || c.row > j_high {
                continue;
            }
            for j in j0..=j1 {
                for i in i0..=i1 {
                    let b = bin_of(i, j);
                    if pass == 0 {
                        bin_start[b + 1] += 1;
                    } else {
                        in_bins[filled[b] as usize] = k as u32;
                        filled[b] += 1;
                    }
                }
            }
        }
    }
    // The layer as it was, read from while it is drawn over.
    let across = width as usize * 4;
    let mut kept = Scratch::new(across * height as usize);
    let copy = Shared32(kept.as_mut_ptr());
    for_rows(&context, height, #[inline(always)] |begin, end| {
        for y in begin..end {
            // SAFETY: row y of the picture and of the copy, this worker's alone.
            unsafe { std::ptr::copy_nonoverlapping(rows.row_ptr(y), copy.at(y as usize * across), across) };
        }
    });
    let source = kept.as_slice();
    // The layer at a point of the raster, straight from between its pixels.
    let sheet = Sheet { source, cw: width, ch: height, cx0: 0, cy0: 0 };
    // A card's face at its own point (x, y): the layer the right way round on
    // the side it is on, the Other Side on the other, cut to the card's shape
    // -- the layer's own, as it lies on the layer's side.
    let face = {
        #[inline(always)]
        |c: &FlipCard, x: f64, y: f64, front: bool, out: &mut [f32; 4]| {
            // Where the layer's side shows that point: on the front as it was; on
            // the back so that it reads the right way round once turned over.
            let qx = if layer_on_back && c.sideways { c.cx - x } else { c.cx + x };
            let qy = if layer_on_back && !c.sideways { c.cy - y } else { c.cy + y };
            sheet.sample(qx, qy, out);
            if front != layer_on_back {
                return;
            }
            let a = if coloured { out[3] * other_alpha } else { 0.0 };
            for k in 0..3 {
                out[k] = if coloured { other[k] * out[3] } else { 0.0 };
            }
            out[3] = a;
        }
    };
    let (cards, bin_start, in_bins, face) = (&cards, &bin_start, &in_bins, &face);
    for_rows(&context, height, #[inline(always)] |begin, end| {
        const HITS: usize = 8;
        for y in begin..end {
            // SAFETY: row y of the picture, this worker's alone.
            let line = unsafe { rows.floats(y, width as usize * 4) };
            let py = f64::from(y) + 0.5;
            let j = trunc_f64_i32(((py - gy0) / ch).floor());
            for x in 0..width {
                let px = f64::from(x) + 0.5;
                let bin = bin_of(trunc_f64_i32(((px - gx0) / cw).floor()), j);
                let mut hits = [Hit { z: 0.0, c: [0.0; 4] }; HITS];
                let mut count = 0usize;
                for at in bin_start[bin]..bin_start[bin + 1] {
                    let c = &cards[in_bins[at as usize] as usize];
                    let mut hit = Hit { z: 0.0, c: [0.0; 4] };
                    if c.state != 1 {
                        // At rest: its cell to the pixel, face up or turned right over --
                        // the layer's own pixel where its side is the one showing.
                        if (c.state == 0) != layer_on_back {
                            let at = y as usize * across + x as usize * 4;
                            hit.c.copy_from_slice(&source[at..at + 4]);
                        } else if c.state == 0 {
                            face(c, px - c.cx, py - c.cy, true, &mut hit.c);
                        } else {
                            face(
                                c,
                                if c.sideways { c.cx - px } else { px - c.cx },
                                if c.sideways { py - c.cy } else { c.cy - py },
                                false,
                                &mut hit.c,
                            );
                        }
                    } else {
                        if x < c.x0 || x > c.x1 || y < c.y0 || y > c.y1 {
                            continue;
                        }
                        let g = &c.g;
                        let u = g[0] * px + g[1] * py + g[2];
                        let w = g[3] * px + g[4] * py + g[5];
                        let q = g[6] * px + g[7] * py + g[8];
                        if q == 0.0 {
                            continue;
                        }
                        let (at_x, at_y) = (u / q, w / q);
                        // How far inside its edges, in raster pixels: across them the
                        // card's own point moves by its gradient per pixel.
                        let q2 = q * q;
                        let grad_x = ((g[0] * q - u * g[6]) / q2).hypot((g[1] * q - u * g[7]) / q2);
                        let grad_y = ((g[3] * q - w * g[6]) / q2).hypot((g[4] * q - w * g[7]) / q2);
                        let cover = (clamp(0.5 + (half_w - at_x.abs()) / max(grad_x, 1e-12), 0.0, 1.0)
                            * clamp(0.5 + (half_h - at_y.abs()) / max(grad_y, 1e-12), 0.0, 1.0)) as f32;
                        if !(cover > 0.0) {
                            continue;
                        }
                        face(c, at_x, at_y, c.facing, &mut hit.c);
                        let lit = (1.0 - shading * 0.7 * (1.0 - c.cosine.abs())) as f32;
                        for k in 0..3 {
                            hit.c[k] *= lit;
                        }
                        for k in 0..4 {
                            hit.c[k] *= cover;
                        }
                        hit.z = c.turn_sign * c.sine * if c.sideways { at_x } else { at_y };
                    }
                    if !(hit.c[3] > 0.0) || count == HITS {
                        continue;
                    }
                    // Farthest first.
                    let mut k = count;
                    count += 1;
                    while k > 0 && hits[k - 1].z < hit.z {
                        hits[k] = hits[k - 1];
                        k -= 1;
                    }
                    hits[k] = hit;
                }
                // Pieces at one depth are cards meeting along an edge, each covering
                // its part of the pixel: they add up (laid one over the other, the
                // edge between two cards turning together would show as a seam).
                // What is nearer lies over them.
                let mut o = [0.0f32; 4];
                let mut k = 0;
                while k < count {
                    let mut piece = hits[k].c;
                    let mut next = k + 1;
                    while next < count && hits[k].z - hits[next].z <= CARD_SAME_DEPTH {
                        for m in 0..4 {
                            piece[m] += hits[next].c[m];
                        }
                        next += 1;
                    }
                    if piece[3] > 1.0 {
                        let whole = 1.0f32 / piece[3];
                        for m in 0..4 {
                            piece[m] *= whole;
                        }
                    }
                    let keep = 1.0f32 - piece[3];
                    for m in 0..4 {
                        o[m] = piece[m] + o[m] * keep;
                    }
                    k = next;
                }
                line[x as usize * 4..x as usize * 4 + 4].copy_from_slice(&o);
            }
        }
    });
    0
}
unsafe extern "C" fn card_controls(v: *const f32, n: i32, parameter: i32) -> u32 {
    let v = values(v, n);
    if parameter == 9 {
        return if value(v, CF_OTHER, 0.0) > 0.5 { 0 } else { WFX_CONTROL_DIMMED };
    }
    if parameter == 12 {
        return if value(v, CF_RANDOMNESS, 0.0) > 0.0 || value(v, CF_TURN, 0.0) > 1.5 { 0 } else { WFX_CONTROL_DIMMED };
    }
    0
}
static CARD_PARAMETERS: Shared<[Parameter; 13]> = Shared([
    number(c"completion", c"Completion", 0.0, 100.0, 0.0, 0.5, Some(c" %"), None),
    number(c"columns", c"Columns", 1.0, 200.0, 12.0, 1.0, None, None),
    number(c"rows", c"Rows", 1.0, 200.0, 7.0, 1.0, None, None),
    choice(c"turn", c"Turn", c"Sideways\nUp and Over\nMixed", 3, 0),
    angle(c"direction", c"Direction", 0.0, None),
    number(c"flipTime", c"Flip Time", 1.0, 100.0, 30.0, 1.0, Some(c" %"), None),
    number(c"randomness", c"Randomness", 0.0, 100.0, 0.0, 1.0, Some(c" %"), None),
    choice(c"side", c"This Layer Is", c"The Front\nThe Back", 2, 0),
    choice(c"other", c"Other Side", c"Clear\nColour", 2, 0),
    color(c"otherColor", c"Other Side Colour", 0.1, 0.1, 0.12, 1.0),
    number(c"perspective", c"Perspective", 0.0, 100.0, 40.0, 1.0, Some(c" %"), None),
    number(c"shading", c"Shading", 0.0, 100.0, 40.0, 1.0, Some(c" %"), None),
    number(c"seed", c"Seed", 0.0, 9999.0, 1.0, 1.0, None, None),
]);
static CARD_HELP: Shared<[*const c_char; 13]> = Shared([
    c"0 leaves every card at rest, 100 has turned them all over".as_ptr(),
    c"How many cards across the layer".as_ptr(),
    c"How many cards down the layer".as_ptr(),
    c"Sideways turns each card like a door, Up and Over like a flip clock; Mixed gives each card its own way".as_ptr(),
    c"Which way the wave of turning cards crosses the layer: 0 from left to right, 90 from top to bottom".as_ptr(),
    c"How long one card takes to turn, as a share of the whole: low turns them one after another, 100 all at once".as_ptr(),
    c"How far each card's moment is shuffled away from the wave".as_ptr(),
    text(concat!(
        "The Front: the cards turn away from this layer. The Back: they turn round to show it, the right way round once ",
        "a card has turned right over. A layer on the back under one on the front, with the same settings, makes one ",
        "card wipe from the top picture to the one beneath\0"
    )),
    c"What is on the cards' other side: Clear lets what lies beneath show, or a Colour".as_ptr(),
    c"The colour of the cards' other side".as_ptr(),
    c"How near the camera stands: 0 is flat, more makes a turning card's near edge loom".as_ptr(),
    c"How much a card darkens as it turns edge on".as_ptr(),
    c"Another seed, another shuffle, and other ways round when Mixed".as_ptr(),
]);

// ---- Card Wave ---------------------------------------------------------------------
// The layer cut into a grid of cards, each lifted toward the camera, tipped,
// turned, spun, grown and shifted as far as its driver moves it: a wave
// crossing the layer, a ripple spreading from a point, each card's own
// flutter, a scatter fixed by Seed (each control its own share for each
// card), every card alike, another layer's brightness under the card, or the
// Main's sound -- low notes in the left column, high in the right. Amount
// scales it all, so keyed from 100 to 0 the cards come home into the
// picture. The camera stands Perspective away as Card Flip's does, and the
// cards are drawn the same way: a card at rest is its cell to the pixel, a
// moved one is found for each pixel by running the camera backwards, its
// edges smoothed over a pixel, the nearer card over the farther. From behind
// a card shows its picture through, a colour in its shape, or nothing.
const CW_DRIVER: usize = 0;
const CW_LAYER: usize = 1;
const CW_COLUMNS: usize = 2;
const CW_ROWS: usize = 3;
const CW_AMOUNT: usize = 4;
const CW_LENGTH: usize = 5;
const CW_SPEED: usize = 6;
const CW_DIRECTION: usize = 7;
const CW_CENTRE: usize = 8;
const CW_RISE: usize = CW_CENTRE + 2;
const CW_TIP: usize = CW_RISE + 1;
const CW_TURN: usize = CW_TIP + 1;
const CW_SPIN: usize = CW_TURN + 1;
const CW_GROW: usize = CW_SPIN + 1;
const CW_SHIFT_X: usize = CW_GROW + 1;
const CW_SHIFT_Y: usize = CW_SHIFT_X + 1;
const CW_GAP: usize = CW_SHIFT_Y + 1;
const CW_BACK: usize = CW_GAP + 1;
const CW_BACK_COLOUR: usize = CW_BACK + 1;
const CW_PERSPECTIVE: usize = CW_BACK_COLOUR + 4;
const CW_SHADING: usize = CW_PERSPECTIVE + 1;
const CW_SEED: usize = CW_SHADING + 1;
const _: () = assert!(CW_RISE == 10 && CW_BACK_COLOUR == 19 && CW_PERSPECTIVE == 23 && CW_SEED == 25);
const CW_WAVE: i32 = 0;
const CW_RIPPLE: i32 = 1;
const CW_FLUTTER: i32 = 2;
const CW_SCATTER: i32 = 3;
const CW_BY_LAYER: i32 = 5;
const CW_BY_SOUND: i32 = 6;
const CW_SHOW_PICTURE: i32 = 0;
const CW_SHOW_COLOUR: i32 = 1;
/// The seven ways a card moves, in the order Scatter deals its shares.
const CW_MOVES: [usize; 7] = [CW_RISE, CW_TIP, CW_TURN, CW_SPIN, CW_GROW, CW_SHIFT_X, CW_SHIFT_Y];
const CW_MOVE_DEFAULTS: [f32; 7] = [150.0, 0.0, 45.0, 0.0, 0.0, 0.0, 0.0];
fn wave_driver(v: &[f32]) -> i32 {
    clamp(lround(value(v, CW_DRIVER, 0.0)), 0, 6)
}
fn wave_count(v: &[f32], index: usize, fallback: f32) -> i32 {
    lround_f64(clamp(f64::from(value(v, index, fallback)), 1.0, 200.0))
}
fn wave_is_inert(v: &[f32]) -> bool {
    if clamp(value(v, CW_GAP, 0.0), 0.0, 90.0) > 0.0 {
        return false;
    }
    if !(clamp(value(v, CW_AMOUNT, 100.0), 0.0, 200.0) > 0.0) {
        return true;
    }
    (0..7).all(|k| !(value(v, CW_MOVES[k], CW_MOVE_DEFAULTS[k]) != 0.0))
}
unsafe extern "C" fn wave_inert(v: *const f32, n: i32) -> i32 {
    i32::from(wave_is_inert(values(v, n)))
}
unsafe extern "C" fn wave_varies(v: *const f32, n: i32) -> i32 {
    let v = values(v, n);
    let driver = wave_driver(v);
    if driver == CW_BY_SOUND {
        return 1;
    }
    i32::from(driver <= CW_FLUTTER && value(v, CW_SPEED, 0.5) != 0.0)
}
/// As Card Flip's camera: Perspective 100 brings it to 0.7 of the layer, 0
/// sends it far off, and it never stands nearer than one and a half cards.
fn wave_distance(v: &[f32], extent: f64, card: f64) -> f64 {
    let p = clamp(f64::from(value(v, CW_PERSPECTIVE, 40.0)), 0.0, 100.0) / 100.0;
    let distant = 1e6 * max(max(extent, card), 1.0);
    max(if p > 1e-6 { min(0.7 * extent / p, distant) } else { distant }, 1.5 * card)
}
/// Room past the box for the cards at their farthest: the outermost card's
/// edge -- its corner, if it may turn or spin -- grown and shifted, then
/// brought nearer the camera (by its rise, and by half its diagonal if it may
/// tip or turn) and so magnified about the middle. Rounded up to 16 pixels so
/// a slider does not resize the raster at every step.
unsafe extern "C" fn wave_reach_with_data(v: *const f32, n: i32, scale: f64, context: *const Context) -> f64 {
    let Some(context) = Context::read(context) else { return 0.0 };
    if !(context.box_width > 0.0 && context.box_height > 0.0) {
        return 0.0;
    }
    let v = values(v, n);
    let (w, h) = (context.box_width * scale, context.box_height * scale);
    let (columns, rows_n) = (wave_count(v, CW_COLUMNS, 16.0), wave_count(v, CW_ROWS, 9.0));
    let card = max(w / f64::from(columns), h / f64::from(rows_n));
    let extent = max(w, h);
    let distance = wave_distance(v, extent, card);
    let amount = clamp(f64::from(value(v, CW_AMOUNT, 100.0)), 0.0, 200.0) / 100.0;
    let grow = max(1.0, 1.0 + clamp(f64::from(value(v, CW_GROW, 0.0)), -100.0, 400.0) / 100.0 * amount);
    let half_w = 0.5 * w / f64::from(columns);
    let half_h = 0.5 * h / f64::from(rows_n);
    let corner = half_w.hypot(half_h) * grow;
    let tilts = amount > 0.0 && (value(v, CW_TIP, 0.0) != 0.0 || value(v, CW_TURN, 45.0) != 0.0);
    let turns = tilts || (amount > 0.0 && value(v, CW_SPIN, 0.0) != 0.0);
    let out_x = if turns { corner } else { half_w * grow };
    let out_y = if turns { corner } else { half_h * grow };
    let shift_x = f64::from(value(v, CW_SHIFT_X, 0.0)).abs() * scale * amount;
    let shift_y = f64::from(value(v, CW_SHIFT_Y, 0.0)).abs() * scale * amount;
    let nearest = -max(0.0, f64::from(value(v, CW_RISE, 150.0)) * scale * amount) - if tilts { corner } else { 0.0 };
    let magnify = distance / max(distance + nearest, 0.05 * distance);
    let across = (w / 2.0 - half_w + shift_x + out_x) * magnify - w / 2.0;
    let down = (h / 2.0 - half_h + shift_y + out_y) * magnify - h / 2.0;
    (max(max(across, down), 0.0) / 16.0 + 1.0).ceil() * 16.0
}
/// A number 0..1 of a card's own, from Seed.
fn wave_share(i: i32, j: i32, seed: u32, salt: u32) -> f64 {
    let mut h = seed ^ (i as u32).wrapping_mul(374761393) ^ (j as u32).wrapping_mul(668265263) ^ salt.wrapping_mul(2246822519);
    h = (h ^ (h >> 13)).wrapping_mul(1274126177);
    h ^= h >> 16;
    f64::from(h & 0xffffff) / 16777216.0
}
/// The picture of the layer a WFX_LAYER value names, as it lies under this
/// one in the Main, into `out`: false, and cleared, for None, a layer gone,
/// and a host with no pictures to give.
unsafe fn wave_picture(raw: *const Context, context: &Context, chosen: f32, out: &mut [f32], width: i32, height: i32) -> bool {
    let index = lround(chosen);
    if index >= 0 {
        if let Some(layer_picture) = context.layer_picture {
            if layer_picture(raw, index, 0, out.as_mut_ptr().cast(), (width as usize * 16) as i32) != 0 {
                return true;
            }
        }
    }
    out[..width as usize * height as usize * 4].fill(0.0);
    false
}
#[derive(Clone, Copy)]
struct WaveCard {
    column: i32,
    row: i32,
    /// its middle in the raster
    cx: f64,
    cy: f64,
    /// how far it takes each of the seven moves
    share: [f64; 7],
    /// at rest and whole: its cell's pixels as they are
    still: bool,
    shown: bool,
    /// the camera run backwards: a raster point to the card's own
    g: [f64; 9],
    /// its depth at its own point (x, y): z0 + zx x + zy y
    z0: f64,
    zx: f64,
    zy: f64,
    /// its front towards the camera
    facing: bool,
    lit: f32,
    /// raster pixels it may touch
    x0: i32,
    y0: i32,
    x1: i32,
    y1: i32,
}
unsafe extern "C" fn wave_process(
    pixels: *mut c_void,
    width: i32,
    height: i32,
    stride: i32,
    v: *const f32,
    n: i32,
    raw: *const Context,
) -> i32 {
    let Some((v, context)) = begin(v, n, raw) else { return 1 };
    if wave_is_inert(v) || width <= 0 || height <= 0 {
        return 0;
    }
    let scale = if context.scale > 0.0 { context.scale } else { 1.0 };
    let driver = wave_driver(v);
    let (columns, rows_n) = (wave_count(v, CW_COLUMNS, 16.0), wave_count(v, CW_ROWS, 9.0));
    let amount = clamp(f64::from(value(v, CW_AMOUNT, 100.0)), 0.0, 200.0) / 100.0;
    let length = clamp(f64::from(value(v, CW_LENGTH, 600.0)), 10.0, 10000.0) * scale;
    let speed = clamp(f64::from(value(v, CW_SPEED, 0.5)), -20.0, 20.0);
    let direction = f64::from(value(v, CW_DIRECTION, 0.0)) * PI / 180.0;
    let (dx, dy) = (direction.cos(), direction.sin());
    let mut moves = [0.0f64; 7];
    for k in 0..7 {
        moves[k] = f64::from(value(v, CW_MOVES[k], CW_MOVE_DEFAULTS[k]));
    }
    let rise = clamp(moves[0], -2000.0, 2000.0) * scale;
    let tip = clamp(moves[1], -720.0, 720.0) * PI / 180.0;
    let turn = clamp(moves[2], -720.0, 720.0) * PI / 180.0;
    let spin = clamp(moves[3], -720.0, 720.0) * PI / 180.0;
    let grow = clamp(moves[4], -100.0, 400.0) / 100.0;
    let shift_x = clamp(moves[5], -4000.0, 4000.0) * scale;
    let shift_y = clamp(moves[6], -4000.0, 4000.0) * scale;
    let gap = clamp(f64::from(value(v, CW_GAP, 0.0)), 0.0, 90.0) / 100.0;
    let back = clamp(lround(value(v, CW_BACK, 0.0)), 0, 2);
    let back_alpha = clamp(value(v, CW_BACK_COLOUR + 3, 1.0), 0.0, 1.0);
    let back_colour = [
        clamp(value(v, CW_BACK_COLOUR, 0.1), 0.0, 1.0) * back_alpha,
        clamp(value(v, CW_BACK_COLOUR + 1, 0.1), 0.0, 1.0) * back_alpha,
        clamp(value(v, CW_BACK_COLOUR + 2, 0.12), 0.0, 1.0) * back_alpha,
    ];
    let shading = clamp(f64::from(value(v, CW_SHADING, 40.0)), 0.0, 100.0) / 100.0;
    let seed = (trunc_i32(value(v, CW_SEED, 1.0)) as u32).wrapping_mul(2654435761);
    let seconds = context.seconds;
    // The cards cover the layer's box and anything drawn beyond it.
    let b = box_of(&context, width, height);
    let place = raster_place(&context, width, height);
    let mut gx0 = b.x - f64::from(place.x);
    let mut gy0 = b.y - f64::from(place.y);
    let mut gx1 = gx0 + b.w;
    let mut gy1 = gy0 + b.h;
    let ripple_x = gx0 + b.w * clamp(f64::from(value(v, CW_CENTRE, 50.0)), -1000.0, 1000.0) / 100.0;
    let ripple_y = gy0 + b.h * clamp(f64::from(value(v, CW_CENTRE + 1, 50.0)), -1000.0, 1000.0) / 100.0;
    let rows = Pixels::new(pixels, stride);
    let (row_first, row_last) = row_ends(rows, &context, width, height);
    let mut anything = false;
    for y in 0..height {
        if row_last[y as usize] >= 0 {
            anything = true;
            gx0 = min(gx0, f64::from(row_first[y as usize]));
            gx1 = max(gx1, f64::from(row_last[y as usize] + 1));
            gy0 = min(gy0, f64::from(y));
            gy1 = max(gy1, f64::from(y + 1));
        }
    }
    if !anything || !(gx1 - gx0 > 0.0 && gy1 - gy0 > 0.0) {
        return 0;
    }
    let cw = (gx1 - gx0) / f64::from(columns);
    let ch = (gy1 - gy0) / f64::from(rows_n);
    let (half_w, half_h) = (cw / 2.0, ch / 2.0);
    let (shown_w, shown_h) = (half_w * (1.0 - gap), half_h * (1.0 - gap));
    let mx0 = (gx0 + gx1) / 2.0;
    let my0 = (gy0 + gy1) / 2.0;
    let distance = wave_distance(v, max(gx1 - gx0, gy1 - gy0), max(cw, ch));
    let empty = WaveCard {
        column: 0,
        row: 0,
        cx: 0.0,
        cy: 0.0,
        share: [0.0; 7],
        still: true,
        shown: true,
        g: [0.0; 9],
        z0: 0.0,
        zx: 0.0,
        zy: 0.0,
        facing: true,
        lit: 1.0,
        x0: 0,
        y0: 0,
        x1: -1,
        y1: -1,
    };
    let mut cards = vec![empty; columns as usize * rows_n as usize];
    for j in 0..rows_n {
        for i in 0..columns {
            let c = &mut cards[j as usize * columns as usize + i as usize];
            c.column = i;
            c.row = j;
            c.cx = gx0 + (f64::from(i) + 0.5) * cw;
            c.cy = gy0 + (f64::from(j) + 0.5) * ch;
        }
    }
    // How far each card's driver moves it, 0..1.
    let mut drive = vec![0.0f64; cards.len()];
    if driver == CW_BY_LAYER {
        // The driver's brightness, its own alpha in it, over each card's cell.
        let count = width as usize * height as usize * 4;
        let mut held = Scratch::new(count);
        // SAFETY: the buffer just made, `count` floats long.
        let driving = unsafe { std::slice::from_raw_parts_mut(held.as_mut_ptr(), count) };
        if wave_picture(raw, &context, value(v, CW_LAYER, -1.0), driving, width, height) {
            let driving: &[f32] = driving;
            let slots = Slots::new(&mut drive);
            for_rows(&context, rows_n, #[inline(always)] |begin, end| {
                for j in begin..end {
                    let top = max(0, trunc_f64_i32((gy0 + f64::from(j) * ch - 0.5).ceil()));
                    let bottom = min(height - 1, trunc_f64_i32((gy0 + f64::from(j + 1) * ch - 0.5).ceil()).wrapping_sub(1));
                    for i in 0..columns {
                        let left = max(0, trunc_f64_i32((gx0 + f64::from(i) * cw - 0.5).ceil()));
                        let right = min(width - 1, trunc_f64_i32((gx0 + f64::from(i + 1) * cw - 0.5).ceil()).wrapping_sub(1));
                        let mut sum = 0.0f64;
                        for y in top..=bottom {
                            for x in left..=right {
                                let at = (y as usize * width as usize + x as usize) * 4;
                                let p = &driving[at..at + 3];
                                sum += 0.2126 * f64::from(p[0]) + 0.7152 * f64::from(p[1]) + 0.0722 * f64::from(p[2]);
                            }
                        }
                        // Over the whole cell, what lies past the raster counted as black.
                        // SAFETY: card row j is this worker's alone.
                        unsafe { *slots.at(j as usize * columns as usize + i as usize) = clamp(sum / max(cw * ch, 1e-9), 0.0, 1.0) };
                    }
                }
            });
        }
    } else if driver == CW_BY_SOUND {
        let mut bands = vec![0.0f32; columns as usize];
        if let Some(sound) = context.sound {
            let request = SoundRequest {
                struct_size: std::mem::size_of::<SoundRequest>() as u32,
                kind: 0, // the spectrum
                layer: -1,
                reserved: 0,
                offset: 0.0,
                span: 0.04,
                low_hz: 40.0,
                high_hz: 12000.0,
                range: 54.0,
                tilt: 3.0,
                fall: 0.25,
            };
            if sound(raw, &request, bands.as_mut_ptr(), columns) <= 0 {
                bands.fill(0.0);
            }
        }
        for (k, c) in cards.iter().enumerate() {
            let band = bands[c.column as usize];
            drive[k] = if band.is_finite() { clamp(f64::from(band), 0.0, 1.0) } else { 0.0 };
        }
    } else {
        for (k, c) in cards.iter().enumerate() {
            let mut d = 1.0f64;
            if driver == CW_WAVE {
                d = 0.5 + 0.5 * (2.0 * PI * (((c.cx - mx0) * dx + (c.cy - my0) * dy) / length - speed * seconds)).sin();
            } else if driver == CW_RIPPLE {
                d = 0.5 + 0.5 * (2.0 * PI * ((c.cx - ripple_x).hypot(c.cy - ripple_y) / length - speed * seconds)).sin();
            } else if driver == CW_FLUTTER {
                d = 0.5
                    + 0.5
                        * (2.0 * PI * (speed * (0.5 + wave_share(c.column, c.row, seed, 1)) * seconds + wave_share(c.column, c.row, seed, 2)))
                            .sin();
            }
            drive[k] = d;
        }
    }
    // Each card's moves: its drive times Amount for every one, or under Scatter
    // a share of its own for each -- either way for Rise and Grow, which only
    // go the way they are set.
    for (k, c) in cards.iter_mut().enumerate() {
        for m in 0..7 {
            let mut share = drive[k];
            if driver == CW_SCATTER {
                let r = wave_share(c.column, c.row, seed, 10 + m as u32);
                share = if m == 0 || m == 4 { r } else { 2.0 * r - 1.0 };
            }
            c.share[m] = share * amount;
        }
    }
    for c in cards.iter_mut() {
        let tz = -rise * c.share[0];
        let ax = tip * c.share[1];
        let ay = turn * c.share[2];
        let az = spin * c.share[3];
        let s = 1.0 + grow * c.share[4];
        let tx = shift_x * c.share[5];
        let ty = shift_y * c.share[6];
        c.still = gap <= 0.0 && tz == 0.0 && ax == 0.0 && ay == 0.0 && az == 0.0 && s == 1.0 && tx == 0.0 && ty == 0.0;
        if c.still {
            continue;
        }
        if !(s > 1e-4) {
            c.shown = false;
            continue;
        }
        // Spun in its own plane, tipped about its level middle, turned about its
        // upright one: where its own x and y axes point then, and its face.
        let (cz, sz) = (az.cos(), az.sin());
        let (cxa, sxa) = (ax.cos(), ax.sin());
        let (cya, sya) = (ay.cos(), ay.sin());
        let a0 = [s * (cz * cya + sz * sxa * sya), s * sz * cxa, s * (-cz * sya + sz * sxa * cya)];
        let a1 = [s * (-sz * cya + cz * sxa * sya), s * cz * cxa, s * (sz * sya + cz * sxa * cya)];
        c.lit = (1.0 - shading * 0.7 * (1.0 - (cxa * cya).abs())) as f32;
        // Where the camera puts the card's point (x, y) from its middle, as
        // (X, Y, W) with the point at (X / W, Y / W).
        let d = distance;
        let m = [
            d * a0[0] + mx0 * a0[2],
            d * a1[0] + mx0 * a1[2],
            d * (c.cx + tx) + mx0 * tz,
            d * a0[1] + my0 * a0[2],
            d * a1[1] + my0 * a1[2],
            d * (c.cy + ty) + my0 * tz,
            a0[2],
            a1[2],
            d + tz,
        ];
        c.z0 = tz;
        c.zx = a0[2];
        c.zy = a1[2];
        // A card reaching past the camera is not seen.
        let (mut left, mut top, mut right, mut bottom) = (1e300f64, 1e300f64, -1e300f64, -1e300f64);
        for x in [-shown_w, shown_w] {
            for y in [-shown_h, shown_h] {
                let xx = m[0] * x + m[1] * y + m[2];
                let yy = m[3] * x + m[4] * y + m[5];
                let ww = m[6] * x + m[7] * y + m[8];
                if !(ww > 0.05 * d) {
                    c.shown = false;
                }
                left = min(left, xx / ww);
                right = max(right, xx / ww);
                top = min(top, yy / ww);
                bottom = max(bottom, yy / ww);
            }
        }
        if !c.shown {
            continue;
        }
        c.g[0] = m[4] * m[8] - m[5] * m[7];
        c.g[1] = m[2] * m[7] - m[1] * m[8];
        c.g[2] = m[1] * m[5] - m[2] * m[4];
        c.g[3] = m[5] * m[6] - m[3] * m[8];
        c.g[4] = m[0] * m[8] - m[2] * m[6];
        c.g[5] = m[2] * m[3] - m[0] * m[5];
        c.g[6] = m[3] * m[7] - m[4] * m[6];
        c.g[7] = m[1] * m[6] - m[0] * m[7];
        c.g[8] = m[0] * m[4] - m[1] * m[3];
        c.facing = m[0] * c.g[0] + m[1] * c.g[3] + m[2] * c.g[6] > 0.0;
        c.x0 = trunc_f64_i32(max(-1.0f64, left - 1.0).floor());
        c.y0 = trunc_f64_i32(max(-1.0f64, top - 1.0).floor());
        c.x1 = trunc_f64_i32(min(f64::from(width), right + 1.0).ceil());
        c.y1 = trunc_f64_i32(min(f64::from(height), bottom + 1.0).ceil());
    }
    // Which cards may cover a pixel, in cells the size of a card across the
    // whole raster: a card at rest in its own cell only, a moved one in every
    // cell its outline reaches.
    let i_low = trunc_f64_i32(((0.0 - gx0) / cw).floor());
    let i_high = trunc_f64_i32(((f64::from(width) - gx0) / cw).floor());
    let j_low = trunc_f64_i32(((0.0 - gy0) / ch).floor());
    let j_high = trunc_f64_i32(((f64::from(height) - gy0) / ch).floor());
    let bins_across = i_high - i_low + 1;
    let bins_down = j_high - j_low + 1;
    let bin_of = |i: i32, j: i32| (clamp(j, j_low, j_high) - j_low) as usize * bins_across as usize + (clamp(i, i_low, i_high) - i_low) as usize;
    let mut bin_start = vec![0u32; bins_across as usize * bins_down as usize + 1];
    let mut in_bins: Vec<u32> = Vec::new();
    for pass in 0..2 {
        let mut filled: Vec<u32> = Vec::new();
        if pass == 1 {
            for b in 1..bin_start.len() {
                bin_start[b] += bin_start[b - 1];
            }
            in_bins = vec![0u32; *bin_start.last().unwrap_or(&0) as usize];
            filled = bin_start[..bin_start.len() - 1].to_vec();
        }
        for (k, c) in cards.iter().enumerate() {
            if !c.shown {
                continue;
            }
            let (mut i0, mut i1, mut j0, mut j1) = (c.column, c.column, c.row, c.row);
            if !c.still {
                if c.x1 < c.x0 || c.y1 < c.y0 {
                    continue;
                }
                i0 = max(i_low, trunc_f64_i32(((f64::from(c.x0) - gx0) / cw).floor()));
                i1 = min(i_high, trunc_f64_i32(((f64::from(c.x1 + 1) - gx0) / cw).floor()));
                j0 = max(j_low, trunc_f64_i32(((f64::from(c.y0) - gy0) / ch).floor()));
                j1 = min(j_high, trunc_f64_i32(((f64::from(c.y1 + 1) - gy0) / ch).floor()));
            } else if c.column < i_low || c.column > i_high || c.row < j_low || c.row > j_high {
                continue;
            }
            for j in j0..=j1 {
                for i in i0..=i1 {
                    let b = bin_of(i, j);
                    if pass == 0 {
                        bin_start[b + 1] += 1;
                    } else {
                        in_bins[filled[b] as usize] = k as u32;
                        filled[b] += 1;
                    }
                }
            }
        }
    }
    // The layer as it was, read from while it is drawn over.
    let across = width as usize * 4;
    let mut kept = Scratch::new(across * height as usize);
    let copy = Shared32(kept.as_mut_ptr());
    for_rows(&context, height, #[inline(always)] |begin, end| {
        for y in begin..end {
            // SAFETY: row y of the picture and of the copy, this worker's alone.
            unsafe { std::ptr::copy_nonoverlapping(rows.row_ptr(y), copy.at(y as usize * across), across) };
        }
    });
    let source = kept.as_slice();
    let sample = {
        #[inline(always)]
        |qx: f64, qy: f64, out: &mut [f32; 4]| {
            let (fx, fy) = (qx - 0.5, qy - 0.5);
            *out = [0.0; 4];
            if !(fx > -1.0 && fy > -1.0 && fx < f64::from(width) && fy < f64::from(height)) {
                return;
            }
            let (x0, y0) = (trunc_f64_i32(fx.floor()), trunc_f64_i32(fy.floor()));
            let (tx, ty) = ((fx - f64::from(x0)) as f32, (fy - f64::from(y0)) as f32);
            let weights = [(1.0 - tx) * (1.0 - ty), tx * (1.0 - ty), (1.0 - tx) * ty, tx * ty];
            if x0 >= 0 && y0 >= 0 && x0 + 1 < width && y0 + 1 < height {
                let above = &source[y0 as usize * across + x0 as usize * 4..][..8];
                let below = &source[(y0 as usize + 1) * across + x0 as usize * 4..][..8];
                for k in 0..4 {
                    out[k] = 0.0 + weights[0] * above[k] + weights[1] * above[k + 4] + weights[2] * below[k] + weights[3] * below[k + 4];
                }
                return;
            }
            let taps = [[x0, y0], [x0 + 1, y0], [x0, y0 + 1], [x0 + 1, y0 + 1]];
            for t in 0..4 {
                let [px, py] = taps[t];
                if px < 0 || py < 0 || px >= width || py >= height || weights[t] <= 0.0 {
                    continue;
                }
                let at = py as usize * across + px as usize * 4;
                for k in 0..4 {
                    out[k] += weights[t] * source[at + k];
                }
            }
        }
    };
    // How much of a pixel lies within a card's side, `inside` it that far and `across`
    // over `q2` each way being how fast that changes: all of it, but at the very edge.
    let within = {
        #[inline(always)]
        |inside: f64, across: [f64; 2], q2: f64| -> f64 {
            if inside * q2 > 0.501 * (across[0].abs() + across[1].abs()) && inside > 1e-6 {
                return 1.0;
            }
            clamp(0.5 + inside / max((across[0] / q2).hypot(across[1] / q2), 1e-12), 0.0, 1.0)
        }
    };
    let columns_of: Vec<i32> = (0..width).map(|x| clamp(trunc_f64_i32(((f64::from(x) + 0.5 - gx0) / cw).floor()), i_low, i_high)).collect();
    let (cards, bin_start, in_bins, sample) = (&cards, &bin_start, &in_bins, &sample);
    for_rows(&context, height, #[inline(always)] |begin, end| {
        const HITS: usize = 8;
        let mut hits = [Hit { z: 0.0, c: [0.0; 4] }; HITS];
        for y in begin..end {
            // SAFETY: row y of the picture, this worker's alone.
            let line = unsafe { rows.floats(y, width as usize * 4) };
            let py = f64::from(y) + 0.5;
            let j = trunc_f64_i32(((py - gy0) / ch).floor());
            for x in 0..width {
                let px = f64::from(x) + 0.5;
                let bin = bin_of(columns_of[x as usize], j);
                let mut count = 0usize;
                for at in bin_start[bin]..bin_start[bin + 1] {
                    let c = &cards[in_bins[at as usize] as usize];
                    let mut hit = Hit { z: 0.0, c: [0.0; 4] };
                    if c.still {
                        let at = y as usize * across + x as usize * 4;
                        hit.c.copy_from_slice(&source[at..at + 4]);
                    } else {
                        if x < c.x0 || x > c.x1 || y < c.y0 || y > c.y1 {
                            continue;
                        }
                        let g = &c.g;
                        let u = g[0] * px + g[1] * py + g[2];
                        let w = g[3] * px + g[4] * py + g[5];
                        let q = g[6] * px + g[7] * py + g[8];
                        if q == 0.0 {
                            continue;
                        }
                        let (at_x, at_y) = (u / q, w / q);
                        let q2 = q * q;
                        let cover = (within(shown_w - at_x.abs(), [g[0] * q - u * g[6], g[1] * q - u * g[7]], q2)
                            * within(shown_h - at_y.abs(), [g[3] * q - w * g[6], g[4] * q - w * g[7]], q2)) as f32;
                        if !(cover > 0.0) {
                            continue;
                        }
                        sample(c.cx + at_x, c.cy + at_y, &mut hit.c);
                        if !c.facing && back != CW_SHOW_PICTURE {
                            let a = if back == CW_SHOW_COLOUR { hit.c[3] * back_alpha } else { 0.0 };
                            for k in 0..3 {
                                hit.c[k] = if back == CW_SHOW_COLOUR { back_colour[k] * hit.c[3] } else { 0.0 };
                            }
                            hit.c[3] = a;
                        }
                        for k in 0..3 {
                            hit.c[k] *= c.lit;
                        }
                        for k in 0..4 {
                            hit.c[k] *= cover;
                        }
                        hit.z = c.z0 + c.zx * at_x + c.zy * at_y;
                    }
                    if !(hit.c[3] > 0.0) || count == HITS {
                        continue;
                    }
                    let mut k = count;
                    count += 1;
                    while k > 0 && hits[k - 1].z < hit.z {
                        hits[k] = hits[k - 1];
                        k -= 1;
                    }
                    hits[k] = hit;
                }
                // As Card Flip's: pieces at one depth add up, what is nearer lies over.
                let mut o = [0.0f32; 4];
                let mut k = 0;
                while k < count {
                    let mut piece = hits[k].c;
                    let mut next = k + 1;
                    while next < count && hits[k].z - hits[next].z <= CARD_SAME_DEPTH {
                        for m in 0..4 {
                            piece[m] += hits[next].c[m];
                        }
                        next += 1;
                    }
                    if piece[3] > 1.0 {
                        let whole = 1.0f32 / piece[3];
                        for m in 0..4 {
                            piece[m] *= whole;
                        }
                    }
                    let keep = 1.0f32 - piece[3];
                    for m in 0..4 {
                        o[m] = piece[m] + o[m] * keep;
                    }
                    k = next;
                }
                line[x as usize * 4..x as usize * 4 + 4].copy_from_slice(&o);
            }
        }
    });
    0
}
unsafe extern "C" fn wave_controls(v: *const f32, n: i32, parameter: i32) -> u32 {
    let v = values(v, n);
    let driver = wave_driver(v);
    let dimmed_unless = |on: bool| if on { 0 } else { WFX_CONTROL_DIMMED };
    match parameter {
        1 => dimmed_unless(driver == CW_BY_LAYER),
        5 => dimmed_unless(driver == CW_WAVE || driver == CW_RIPPLE),
        6 => dimmed_unless(driver <= CW_FLUTTER),
        7 => dimmed_unless(driver == CW_WAVE),
        8 => dimmed_unless(driver == CW_RIPPLE),
        18 => dimmed_unless(lround(value(v, CW_BACK, 0.0)) == CW_SHOW_COLOUR),
        21 => dimmed_unless(driver == CW_FLUTTER || driver == CW_SCATTER),
        _ => 0,
    }
}
static WAVE_PARAMETERS: Shared<[Parameter; 22]> = Shared([
    choice(c"driver", c"Driven By", c"Wave\nRipple\nFlutter\nScatter\nEvenly\nLayer\nSound", 7, 0),
    layer(c"driverLayer", c"Driver Layer", None),
    number(c"columns", c"Columns", 1.0, 200.0, 16.0, 1.0, None, None),
    number(c"rows", c"Rows", 1.0, 200.0, 9.0, 1.0, None, None),
    number(c"amount", c"Amount", 0.0, 200.0, 100.0, 1.0, Some(c" %"), None),
    number(c"waveLength", c"Wave Length", 10.0, 10000.0, 600.0, 1.0, Some(c" px"), None),
    number(c"speed", c"Speed", -20.0, 20.0, 0.5, 0.05, Some(c" /s"), None),
    angle(c"direction", c"Direction", 0.0, None),
    point(c"centre", c"Ripple Centre", 50.0, 50.0, None),
    number(c"rise", c"Rise", -2000.0, 2000.0, 150.0, 1.0, Some(c" px"), None),
    number(c"tip", c"Tip", -720.0, 720.0, 0.0, 1.0, Some(c"°"), None),
    number(c"turn", c"Turn", -720.0, 720.0, 45.0, 1.0, Some(c"°"), None),
    number(c"spin", c"Spin", -720.0, 720.0, 0.0, 1.0, Some(c"°"), None),
    number(c"grow", c"Grow", -100.0, 400.0, 0.0, 1.0, Some(c" %"), None),
    number(c"shiftX", c"Shift X", -4000.0, 4000.0, 0.0, 1.0, Some(c" px"), None),
    number(c"shiftY", c"Shift Y", -4000.0, 4000.0, 0.0, 1.0, Some(c" px"), None),
    number(c"gap", c"Gap", 0.0, 90.0, 0.0, 1.0, Some(c" %"), None),
    choice(c"back", c"Back of the Cards", c"The Picture\nColour\nClear", 3, 0),
    color(c"backColor", c"Back Colour", 0.1, 0.1, 0.12, 1.0),
    number(c"perspective", c"Perspective", 0.0, 100.0, 40.0, 1.0, Some(c" %"), None),
    number(c"shading", c"Shading", 0.0, 100.0, 40.0, 1.0, Some(c" %"), None),
    number(c"seed", c"Seed", 0.0, 9999.0, 1.0, 1.0, None, None),
]);
static WAVE_HELP: Shared<[*const c_char; 22]> = Shared([
    c"What moves the cards: a wave crossing the layer, a ripple spreading from a point, each card's own flutter, a scatter fixed by Seed, every card alike, another layer's brightness under each card, or the Main's sound (low notes in the left column, high in the right)".as_ptr(),
    c"The layer whose brightness under each card moves it, where it lies in the Main: white all the way, black not at all".as_ptr(),
    c"How many cards across the layer".as_ptr(),
    c"How many cards down the layer".as_ptr(),
    c"How far the cards move, every move at once: key it from 100 to 0 and the cards come home into the picture".as_ptr(),
    c"From one crest of the wave or the ripple to the next, in layer pixels".as_ptr(),
    c"How many crests pass a card each second, and how fast each card flutters; below 0 the wave runs back".as_ptr(),
    c"Which way the wave runs: 0 from left to right, 90 from top to bottom".as_ptr(),
    c"Where the ripple spreads from".as_ptr(),
    c"How far a card moved all the way comes toward the camera, in layer pixels; below 0 it sinks away".as_ptr(),
    c"How far a card turns about its level middle, its top toward the camera".as_ptr(),
    c"How far a card turns about its upright middle, like a door".as_ptr(),
    c"How far a card spins flat, about its own middle".as_ptr(),
    c"How much larger a card grows; -100 shrinks it to nothing".as_ptr(),
    c"How far a card moves across, in layer pixels".as_ptr(),
    c"How far a card moves down, in layer pixels".as_ptr(),
    c"How much of each card is cut away round its edges, so the cards stand apart".as_ptr(),
    c"What a card shows from behind: its picture seen through, a colour in its shape, or nothing".as_ptr(),
    c"The colour of the cards' backs".as_ptr(),
    c"How near the camera stands: 0 is flat, more makes a near card loom and a turned one narrow at its far edge".as_ptr(),
    c"How much a card darkens as it turns edge on".as_ptr(),
    c"Another flutter or scatter: each card moving its own other way".as_ptr(),
]);

// ---- Shape Wipe ----------------------------------------------------------------------
// The layer taken away through a grid of shapes -- circles, diamonds, squares
// or hearts -- that open one after another and grow into each other: the
// polka-dot and heart wipes of a music video. Size is one cell of the grid;
// Order says which open first -- a wave Across the layer at Direction, From
// the Middle out, or at Random -- and Stagger how far apart in time they open
// (0 all at once); Feather softens their edges. Closing keeps the layer
// inside the shapes instead, and they shrink away to nothing. A shape reaches
// into the cells round its own, so a pixel looks at its own cell's shape and
// its eight neighbours'.
const SW_COMPLETION: usize = 0;
const SW_SHAPE: usize = 1;
const SW_SIZE: usize = 2;
const SW_ORDER: usize = 3;
const SW_DIRECTION: usize = 4;
const SW_STAGGER: usize = 5;
const SW_FEATHER: usize = 6;
const SW_CLOSING: usize = 7;
const SW_SEED: usize = 8;
unsafe extern "C" fn shape_wipe_inert(v: *const f32, n: i32) -> i32 {
    i32::from(!(completion_of(values(v, n), SW_COMPLETION) > 0.0))
}
/// The heart's signed distance (after Inigo Quilez): a heart 1.1 units tall
/// standing on its point at (0, 0), y up; below 0 inside.
fn heart_distance(x: f32, y: f32) -> f32 {
    let x = x.abs();
    if y + x > 1.0 {
        return ((x - 0.25) * (x - 0.25) + (y - 0.75) * (y - 0.75)).sqrt() - 0.35355339;
    }
    let a = x * x + (y - 1.0) * (y - 1.0);
    let m = 0.5 * max(x + y, 0.0);
    let b = (x - m) * (x - m) + (y - m) * (y - m);
    min(a, b).sqrt() * (if x - y > 0.0 { 1.0 } else { -1.0 })
}
/// How far a point lies outside a cell's shape grown to `grown`, in cells: the
/// cell one unit across, its middle at 0, y down. Grown to 1 the shapes of a
/// grid cover it all -- each circle, diamond and square its own cell, and the
/// hearts, 1.5 cells tall with their middles on the cells', one another's gaps.
#[inline(always)]
fn shape_wipe_distance(shape: i32, lx: f32, ly: f32, grown: f32) -> f32 {
    match shape {
        1 => (lx.abs() + ly.abs() - grown) * 0.70710678, // diamond
        2 => max(lx.abs(), ly.abs()) - grown * 0.5,       // square
        3 => {
            // heart
            let tall = grown * 1.5;
            if !(tall > 1e-6) {
                return 1e6;
            }
            heart_distance(lx / tall, 0.55 - ly / tall) * tall
        }
        _ => (lx * lx + ly * ly).sqrt() - grown * 0.70710678, // circle
    }
}
/// How far out from its cell's middle a shape grown to 1 reaches, across or
/// down: nothing of it lies further.
fn shape_wipe_extent(shape: i32) -> f32 {
    if shape == 1 {
        1.0
    } else if shape == 2 {
        0.5
    } else if shape == 3 {
        0.91
    } else {
        0.7072
    }
}
unsafe extern "C" fn shape_wipe_process(
    pixels: *mut c_void,
    width: i32,
    height: i32,
    stride: i32,
    v: *const f32,
    n: i32,
    context: *const Context,
) -> i32 {
    let Some((v, context)) = begin(v, n, context) else { return 1 };
    let completion = (clamp(f64::from(value(v, SW_COMPLETION, 0.0)), 0.0, 100.0) / 100.0) as f32;
    if !(completion > 0.0) {
        return 0;
    }
    let shape = clamp(lround(value(v, SW_SHAPE, 0.0)), 0, 3);
    let cell = max(2.0f64, clamp(f64::from(value(v, SW_SIZE, 80.0)), 1.0, 4000.0) * context.scale) as f32;
    let order = clamp(lround(value(v, SW_ORDER, 0.0)), 0, 2);
    let direction = (f64::from(value(v, SW_DIRECTION, 0.0)) % 360.0) * 3.14159265358979323846 / 180.0;
    let (ux, uy) = (direction.cos() as f32, direction.sin() as f32);
    let stagger = (clamp(f64::from(value(v, SW_STAGGER, 60.0)), 0.0, 95.0) / 100.0) as f32;
    let feather = max(1.0f32, (max(0.0f64, f64::from(value(v, SW_FEATHER, 0.0))) * context.scale) as f32);
    // Grown on past a cell's corners by the feather, so the soft edges close
    // up too when the shapes are full.
    let full = 1.0 + 2.0 * feather / cell;
    let extent = shape_wipe_extent(shape) * full;
    let closing = value(v, SW_CLOSING, 0.0) > 0.5;
    let seed = (trunc_i32(value(v, SW_SEED, 1.0)) as u32).wrapping_mul(2654435761);
    let b = box_of(&context, width, height);
    let cx = (b.x + b.w / 2.0) as f32;
    let cy = (b.y + b.h / 2.0) as f32;
    let across = max(1.0f32, (b.w as f32 * ux).abs() + (b.h as f32 * uy).abs());
    let corner = max(1.0f32, 0.5 * (b.w as f32 * b.w as f32 + b.h as f32 * b.h as f32).sqrt());
    // How grown a cell's shape is: 0 not yet opened, 1 full.
    let size_of = |ci: i32, cj: i32| {
        let mx = ci as f32 * cell;
        let my = cj as f32 * cell;
        let mut turn = 0.0f32; // 0 the first to open, 1 the last
        if order == 1 {
            turn = min(1.0f32, (mx * mx + my * my).sqrt() / corner);
        }
        if order == 2 {
            let mut h = seed ^ (ci as u32).wrapping_mul(374761393) ^ (cj as u32).wrapping_mul(668265263);
            h = (h ^ (h >> 13)).wrapping_mul(1274126177);
            h ^= h >> 16;
            turn = (h & 0xffffff) as f32 / 16777216.0;
        }
        if order == 0 {
            turn = clamp((mx * ux + my * uy) / across + 0.5, 0.0, 1.0);
        }
        let grown = clamp((completion - stagger * turn) / (1.0 - stagger), 0.0, 1.0);
        if closing {
            1.0 - grown
        } else {
            grown
        }
    };
    let place = raster_place(&context, width, height);
    let rows = Pixels::new(pixels, stride);
    let w = width.max(0) as usize;
    for_rows(&context, height, #[inline(always)] |begin, end| {
        for y in begin..end {
            // SAFETY: row y of the picture the host handed over, this worker's alone.
            let p = unsafe { rows.floats(y, w * 4) };
            let py = (place.y + y) as f32 + 0.5 - cy;
            let cj = trunc_i32(((py + 0.5 * cell) / cell).floor());
            let ly = py / cell - cj as f32;
            let mut known = 0i32;
            let mut any = false;
            let mut sizes = [0.0f32; 9];
            for x in 0..width {
                let at = x as usize * 4;
                if p[at + 3] <= 0.0 {
                    continue;
                }
                let px = (place.x + x) as f32 + 0.5 - cx;
                let ci = trunc_i32(((px + 0.5 * cell) / cell).floor());
                if !any || ci != known {
                    for (k, size) in sizes.iter_mut().enumerate() {
                        *size = size_of(ci + (k % 3) as i32 - 1, cj + (k / 3) as i32 - 1);
                    }
                    known = ci;
                    any = true;
                }
                let lx = px / cell - ci as f32;
                // The most that any of the nine shapes covers of this pixel.
                let mut most = 0.0f32;
                for k in 0..9 {
                    let size = sizes[k];
                    if !(size > 0.0) {
                        continue;
                    }
                    if k == 4 && size >= 1.0 && shape != 3 {
                        most = 1.0;
                        break;
                    }
                    let ox = lx - ((k % 3) as i32 - 1) as f32;
                    let oy = ly - ((k / 3) as i32 - 1) as f32;
                    let reach = size * extent;
                    if ox.abs() > reach || oy.abs() > reach {
                        continue;
                    }
                    most = max(most, smooth(clamp(-shape_wipe_distance(shape, ox, oy, size * full) * cell / feather, 0.0, 1.0)));
                    if most >= 1.0 {
                        break;
                    }
                }
                p[at + 3] *= if closing { most } else { 1.0 - most };
            }
        }
    });
    0
}
const SHAPE_WIPE_SHADER: &str = concat!(
    transition_glsl!(),
    "float swHeart(float x,float y){x=abs(x);if(y+x>1.)return sqrt((x-.25)*(x-.25)+(y-.75)*(y-.75))-.35355339;",
    "float a=x*x+(y-1.)*(y-1.);float m=.5*max(x+y,0.);float b=(x-m)*(x-m)+(y-m)*(y-m);",
    "return sqrt(min(a,b))*(x-y>0.?1.:-1.);}",
    "float swDistance(int shape,float lx,float ly,float grown){",
    "if(shape==1)return (abs(lx)+abs(ly)-grown)*.70710678;",
    "if(shape==2)return max(abs(lx),abs(ly))-grown*.5;",
    "if(shape==3){float tall=grown*1.5;if(!(tall>1e-6))return 1e6;return swHeart(lx/tall,.55-ly/tall)*tall;}",
    "return sqrt(lx*lx+ly*ly)-grown*.70710678;}",
    "vec4 wavyEffect(vec4 v,vec2 p,vec2 s){",
    "float completion=clamp(values[0],0.,100.)/100.;if(!(completion>0.)||v.a<=0.)return v;",
    "int shape=clamp(trWhole(values[1]),0,3);float cell=max(2.,clamp(values[2],1.,4000.)*wavyScale);",
    "int order=clamp(trWhole(values[3]),0,2);float turnAngle=mod(values[4],360.)*trPi/180.;",
    "float ux=cos(turnAngle),uy=sin(turnAngle);float stagger=clamp(values[5],0.,95.)/100.;",
    "float feather=max(1.,max(0.,values[6])*wavyScale);float full=1.+2.*feather/cell;",
    "float extent=(shape==1?1.:shape==2?.5:shape==3?.91:.7072)*full;bool closing=values[7]>.5;",
    "uint seed=uint(int(values[8]))*2654435761u;vec4 b=trBox(s);float cx=b.x+b.z/2.,cy=b.y+b.w/2.;",
    "float across=max(1.,abs(b.z*ux)+abs(b.w*uy)),corner=max(1.,.5*sqrt(b.z*b.z+b.w*b.w));",
    "float px=p.x-cx,py=p.y-cy;int ci=trFloorDiv(px+.5*cell,cell),cj=trFloorDiv(py+.5*cell,cell);",
    "float lx=px/cell-float(ci),ly=py/cell-float(cj);float most=0.;",
    "for(int k=0;k<9;++k){int di=k-3*(k/3)-1,dj=k/3-1;float mx=float(ci+di)*cell,my=float(cj+dj)*cell;float turn=0.;",
    "if(order==1)turn=min(1.,sqrt(mx*mx+my*my)/corner);",
    "if(order==2){uint h=seed^(uint(ci+di)*374761393u)^(uint(cj+dj)*668265263u);h=(h^(h>>13u))*1274126177u;h^=h>>16u;",
    "turn=float(h&0xffffffu)/16777216.;}",
    "if(order==0)turn=clamp((mx*ux+my*uy)/across+.5,0.,1.);",
    "float grown=clamp((completion-stagger*turn)/(1.-stagger),0.,1.);float size=closing?1.-grown:grown;",
    "if(!(size>0.))continue;if(k==4&&size>=1.&&shape!=3){most=1.;break;}",
    "float ox=lx-float(di),oy=ly-float(dj),reach=size*extent;if(abs(ox)>reach||abs(oy)>reach)continue;",
    "most=max(most,trSmooth(clamp(-swDistance(shape,ox,oy,size*full)*cell/feather,0.,1.)));if(most>=1.)break;}",
    "return vec4(v.rgb,v.a*(closing?most:1.-most));}\0"
);
unsafe extern "C" fn shape_wipe_controls(v: *const f32, n: i32, parameter: i32) -> u32 {
    let order = lround(value(values(v, n), SW_ORDER, 0.0));
    if parameter == SW_DIRECTION as i32 {
        return if order == 0 { 0 } else { WFX_CONTROL_DIMMED };
    }
    if parameter == SW_SEED as i32 {
        return if order == 2 { 0 } else { WFX_CONTROL_DIMMED };
    }
    0
}
static SHAPE_WIPE_PARAMETERS: Shared<[Parameter; 9]> = Shared([
    number(c"completion", c"Completion", 0.0, 100.0, 0.0, 0.5, Some(c" %"), None),
    choice(c"shape", c"Shape", c"Circle\nDiamond\nSquare\nHeart", 4, 0),
    number(c"size", c"Size", 1.0, 4000.0, 80.0, 1.0, Some(c" px"), None),
    choice(c"order", c"Order", c"Across\nFrom the Middle\nRandom", 3, 0),
    angle(c"direction", c"Direction", 0.0, None),
    number(c"stagger", c"Stagger", 0.0, 95.0, 60.0, 1.0, Some(c" %"), None),
    number(c"feather", c"Feather", 0.0, 1000.0, 0.0, 0.5, Some(c" px"), None),
    toggle(c"closing", c"Closing", false, None),
    number(c"seed", c"Seed", 0.0, 9999.0, 1.0, 1.0, None, None),
]);
static SHAPE_WIPE_HELP: Shared<[*const c_char; 9]> = Shared([
    c"0 leaves the layer whole, 100 takes it all away".as_ptr(),
    c"The shape the layer goes away through".as_ptr(),
    c"How big one cell of the grid of shapes is, in layer pixels".as_ptr(),
    c"Which shapes open first: a wave across the layer, from the middle out, or at random".as_ptr(),
    c"Which way the wave travels: 0 from left to right, 90 from top to bottom".as_ptr(),
    c"How far apart in time the shapes open: 0 all at once, more for a wave".as_ptr(),
    c"How soft the shapes' edges are".as_ptr(),
    c"Keep the layer inside the shapes instead, and shrink them away to nothing".as_ptr(),
    c"Another seed, another order at random".as_ptr(),
]);

// ---- Burn Away ---------------------------------------------------------------------
// The layer burning away: holes eaten into it whose edges glow with embers --
// Hot Color at the very edge, cooling to Ember Color further in -- and the
// layer charred dark a little way past them. The burning spreads From a Point,
// from One Side at Direction, or opens as Holes Everywhere; Roughness and
// Noise Size say how ragged its front is. Flicker wavers the embers by itself.
// Completion 0 leaves the layer whole, 100 has burnt it all. The noise, and
// the flicker's, lie on the layer, measured from its middle: Noise Size grows
// them out of it, and they stay put on the layer as it moves.
const BA_COMPLETION: usize = 0;
const BA_ORIGIN: usize = 1;
const BA_CENTER: usize = 2;
const BA_DIRECTION: usize = 4;
const BA_ROUGHNESS: usize = 5;
const BA_NOISE_SIZE: usize = 6;
const BA_EMBER_WIDTH: usize = 7;
const BA_CHAR_WIDTH: usize = 8;
const BA_CHAR: usize = 9;
const BA_HOT: usize = 10;
const BA_EMBER: usize = 14;
const BA_GLOW: usize = 18;
const BA_FLICKER: usize = 19;
const BA_SEED: usize = 20;
// The controls, counted as Effect Setting lists them (a point is one).
const BA_CENTER_CONTROL: i32 = 2;
const BA_DIRECTION_CONTROL: i32 = 3;
const BA_ROUGHNESS_CONTROL: i32 = 4;
unsafe extern "C" fn burn_inert(v: *const f32, n: i32) -> i32 {
    i32::from(!(completion_of(values(v, n), BA_COMPLETION) > 0.0))
}
unsafe extern "C" fn burn_varies(v: *const f32, n: i32) -> i32 {
    let values = values(v, n);
    i32::from(
        burn_inert(v, n) == 0
            && value(values, BA_FLICKER, 30.0) > 0.0
            && value(values, BA_EMBER_WIDTH, 14.0) > 0.0
            && value(values, BA_GLOW, 100.0) > 0.0,
    )
}
// Value noise: a random level at every point of a lattice, eased between
// them; 0..1. The card's is the same, step for step.
fn burn_hash(x: i32, y: i32, seed: u32) -> u32 {
    let mut h = (x as u32).wrapping_mul(374761393).wrapping_add((y as u32).wrapping_mul(668265263)).wrapping_add(seed.wrapping_mul(2246822519));
    h = (h ^ (h >> 13)).wrapping_mul(1274126177);
    h ^ (h >> 16)
}
fn burn_lattice(x: i32, y: i32, seed: u32) -> f32 {
    (burn_hash(x, y, seed) & 0xffffff) as f32 / 16777216.0
}
fn burn_value(px: f32, py: f32, seed: u32) -> f32 {
    let (fx, fy) = (px.floor(), py.floor());
    let (x, y) = (trunc_i32(fx), trunc_i32(fy));
    let (tx, ty) = (px - fx, py - fy);
    let ux = tx * tx * tx * (tx * (tx * 6.0 - 15.0) + 10.0);
    let uy = ty * ty * ty * (ty * (ty * 6.0 - 15.0) + 10.0);
    let a = burn_lattice(x, y, seed);
    let b = burn_lattice(x.wrapping_add(1), y, seed);
    let c = burn_lattice(x, y.wrapping_add(1), seed);
    let d = burn_lattice(x.wrapping_add(1), y.wrapping_add(1), seed);
    let top = a + (b - a) * ux;
    let bottom = c + (d - c) * ux;
    top + (bottom - top) * uy
}
// Four octaves of it, spread out to fill 0..1.
#[inline(always)]
fn burn_fractal(mut px: f32, mut py: f32, seed: u32) -> f32 {
    let (mut sum, mut amplitude) = (0.0f32, 0.5f32);
    for o in 0..4u32 {
        sum += amplitude * burn_value(px, py, seed.wrapping_add(o.wrapping_mul(1013)));
        px = px * 2.03 + 17.1;
        py = py * 2.03 + 9.7;
        amplitude *= 0.5;
    }
    clamp((sum / 0.9375 - 0.15) / 0.7, 0.0, 1.0)
}
unsafe extern "C" fn burn_process(
    pixels: *mut c_void,
    width: i32,
    height: i32,
    stride: i32,
    v: *const f32,
    n: i32,
    context: *const Context,
) -> i32 {
    let Some((v, context)) = begin(v, n, context) else { return 1 };
    let completion = (clamp(f64::from(value(v, BA_COMPLETION, 0.0)), 0.0, 100.0) / 100.0) as f32;
    if !(completion > 0.0) {
        return 0;
    }
    let origin = clamp(lround(value(v, BA_ORIGIN, 0.0)), 0, 2);
    let scale = context.scale as f32;
    let noise_size = max(2.0f32, clamp(f64::from(value(v, BA_NOISE_SIZE, 120.0)), 1.0, 4000.0) as f32 * scale);
    let rough = if origin == 2 { 1.0f32 } else { (clamp(f64::from(value(v, BA_ROUGHNESS, 50.0)), 0.0, 100.0) / 100.0) as f32 };
    let ember_width = clamp(f64::from(value(v, BA_EMBER_WIDTH, 14.0)), 0.0, 2000.0) as f32 * scale;
    let char_width = clamp(f64::from(value(v, BA_CHAR_WIDTH, 30.0)), 0.0, 2000.0) as f32 * scale;
    let charred = (clamp(f64::from(value(v, BA_CHAR, 85.0)), 0.0, 100.0) / 100.0) as f32;
    let hot = [value(v, BA_HOT, 1.0), value(v, BA_HOT + 1, 0.95), value(v, BA_HOT + 2, 0.6)];
    let ember = [value(v, BA_EMBER, 1.0), value(v, BA_EMBER + 1, 0.35), value(v, BA_EMBER + 2, 0.05)];
    let glow = (clamp(f64::from(value(v, BA_GLOW, 100.0)), 0.0, 400.0) / 100.0) as f32;
    let flicker = (clamp(f64::from(value(v, BA_FLICKER, 30.0)), 0.0, 100.0) / 100.0) as f32;
    let seed = (trunc_i32(value(v, BA_SEED, 1.0)) as u32).wrapping_mul(2654435761);
    let b = box_of(&context, width, height);
    let cx = (b.x + b.w * clamp(f64::from(value(v, BA_CENTER, 50.0)), -100.0, 200.0) / 100.0) as f32;
    let cy = (b.y + b.h * clamp(f64::from(value(v, BA_CENTER + 1, 50.0)), -100.0, 200.0) / 100.0) as f32;
    let turn = (f64::from(value(v, BA_DIRECTION, 0.0)) % 360.0) * 3.14159265358979323846 / 180.0;
    let (ux, uy) = (turn.cos() as f32, turn.sin() as f32);
    let (mut farthest, mut low, mut high) = (1.0f32, 1e30f32, -1e30f32);
    for k in 0..4 {
        let kx = (if k == 1 || k == 3 { b.x + b.w } else { b.x }) as f32;
        let ky = (if k >= 2 { b.y + b.h } else { b.y }) as f32;
        farthest = max(farthest, ((kx - cx) * (kx - cx) + (ky - cy) * (ky - cy)).sqrt());
        let along = kx * ux + ky * uy;
        low = min(low, along);
        high = max(high, along);
    }
    // The field the front climbs, 0 burning first and 1 last: how far from the
    // point or the side, bent by the noise as far as Roughness says.
    let span = if origin == 0 {
        farthest
    } else if origin == 1 {
        max(1.0f32, high - low)
    } else {
        noise_size
    };
    // Pixels to a step of the field where it climbs evenly, so the embers and
    // the char are about as wide as asked.
    let slope = (if origin == 2 { 0.0 } else { (1.0 - rough) / span }) + rough / noise_size;
    let per_unit = 1.0 / max(slope, 1e-6f32);
    // The front, in steps of the field: half a pixel short of the lowest at 0,
    // half a pixel past the highest at 100.
    let front = (completion * (per_unit + 1.0) - 0.5) / per_unit;
    // The embers and the scorch come up over the first twentieth of the way.
    let rise = smooth(min(1.0f32, completion * 20.0));
    let flicker_size = max(4.0 * scale, ember_width);
    let time = context.seconds as f32;
    // Where the noise is measured from: the layer's middle.
    let (mx, my) = middle_of(&b);
    let place = raster_place(&context, width, height);
    let rows = Pixels::new(pixels, stride);
    let w = width.max(0) as usize;
    for_rows(&context, height, #[inline(always)] |begin, end| {
        for y in begin..end {
            // SAFETY: row y of the picture the host handed over, this worker's alone.
            let line = unsafe { rows.floats(y, w * 4) };
            let py = (place.y + y) as f32 + 0.5;
            let ny = py - my;
            for (x, o) in (0..width).zip(line.chunks_exact_mut(4)) {
                if !(o[3] > 0.0) {
                    continue;
                }
                let px = (place.x + x) as f32 + 0.5;
                let nx = px - mx;
                let mut base = 0.5f32;
                if origin == 0 {
                    base = ((px - cx) * (px - cx) + (py - cy) * (py - cy)).sqrt() / span;
                } else if origin == 1 {
                    base = (px * ux + py * uy - low) / span;
                }
                let noise = if rough > 0.0 { burn_fractal(nx / noise_size, ny / noise_size, seed) } else { 0.0 };
                let field = base + (noise - base) * rough;
                // Pixels on from the front: burnt below 0.
                let d = (field - front) * per_unit;
                if d >= ember_width + char_width {
                    continue;
                }
                let keep = clamp(d + 0.5, 0.0, 1.0);
                let mut char_amount = if d < ember_width {
                    1.0
                } else if char_width > 0.0 {
                    1.0 - (d - ember_width) / char_width
                } else {
                    0.0
                };
                char_amount = smooth(clamp(char_amount, 0.0, 1.0)) * rise;
                let dark = 1.0 - charred * char_amount;
                let mut rgb = [o[0] * dark, o[1] * dark, o[2] * dark];
                if ember_width > 0.0 && d < ember_width && glow > 0.0 {
                    let e = 1.0 - max(d, 0.0f32) / ember_width;
                    let mut amount = e * e * glow * rise;
                    if flicker > 0.0 {
                        amount *= 1.0 - flicker * burn_value(nx / flicker_size + time * 6.0, ny / flicker_size - time * 4.0, seed ^ 0x9e3779b9);
                    }
                    let cover = min(1.0f32, amount);
                    for k in 0..3 {
                        rgb[k] = rgb[k] * (1.0 - cover) + (ember[k] + (hot[k] - ember[k]) * e) * amount;
                    }
                }
                o[0] = rgb[0];
                o[1] = rgb[1];
                o[2] = rgb[2];
                o[3] *= keep;
            }
        }
    });
    0
}
const BURN_SHADER: &str = concat!(
    transition_glsl!(),
    "uint brHash(int x,int y,uint seed){uint h=uint(x)*374761393u+uint(y)*668265263u+seed*2246822519u;",
    "h=(h^(h>>13u))*1274126177u;return h^(h>>16u);}",
    "float brLattice(int x,int y,uint seed){return float(brHash(x,y,seed)&0xffffffu)/16777216.;}",
    "float brValue(float px,float py,uint seed){float fx=floor(px),fy=floor(py);int x=int(fx),y=int(fy);",
    "float tx=px-fx,ty=py-fy;float ux=tx*tx*tx*(tx*(tx*6.-15.)+10.),uy=ty*ty*ty*(ty*(ty*6.-15.)+10.);",
    "float a=brLattice(x,y,seed),b=brLattice(x+1,y,seed),c=brLattice(x,y+1,seed),d=brLattice(x+1,y+1,seed);",
    "float top=a+(b-a)*ux,bottom=c+(d-c)*ux;return top+(bottom-top)*uy;}",
    "float brFractal(float px,float py,uint seed){float sum=0.,amplitude=.5;",
    "for(int o=0;o<4;++o){sum+=amplitude*brValue(px,py,seed+uint(o)*1013u);px=px*2.03+17.1;py=py*2.03+9.7;amplitude*=.5;}",
    "return clamp((sum/.9375-.15)/.7,0.,1.);}",
    "vec4 wavyEffect(vec4 v,vec2 p,vec2 s){",
    "float completion=clamp(values[0],0.,100.)/100.;if(!(completion>0.)||v.a<=0.)return v;",
    "int origin=clamp(trWhole(values[1]),0,2);float noiseSize=max(2.,clamp(values[6],1.,4000.)*wavyScale);",
    "float rough=origin==2?1.:clamp(values[5],0.,100.)/100.;",
    "float emberWidth=clamp(values[7],0.,2000.)*wavyScale,charWidth=clamp(values[8],0.,2000.)*wavyScale;",
    "float charred=clamp(values[9],0.,100.)/100.;vec3 hot=vec3(values[10],values[11],values[12]);",
    "vec3 ember=vec3(values[14],values[15],values[16]);float glow=clamp(values[18],0.,400.)/100.;",
    "float flicker=clamp(values[19],0.,100.)/100.;uint seed=uint(int(values[20]))*2654435761u;",
    "vec4 b=trBox(s);float cx=b.x+b.z*clamp(values[2],-100.,200.)/100.,cy=b.y+b.w*clamp(values[3],-100.,200.)/100.;",
    "float turn=mod(values[4],360.)*trPi/180.;float ux=cos(turn),uy=sin(turn);",
    "float farthest=1.,low=1e30,high=-1e30;",
    "for(int k=0;k<4;++k){float kx=(k==1||k==3)?b.x+b.z:b.x,ky=k>=2?b.y+b.w:b.y;",
    "farthest=max(farthest,sqrt((kx-cx)*(kx-cx)+(ky-cy)*(ky-cy)));float along=kx*ux+ky*uy;",
    "low=min(low,along);high=max(high,along);}",
    "float span=origin==0?farthest:origin==1?max(1.,high-low):noiseSize;",
    "float slope=(origin==2?0.:(1.-rough)/span)+rough/noiseSize;float perUnit=1./max(slope,1e-6);",
    "float front=(completion*(perUnit+1.)-.5)/perUnit;float rise=trSmooth(min(1.,completion*20.));",
    "float flickerSize=max(4.*wavyScale,emberWidth);vec2 n=p-(b.xy+b.zw*.5);",
    "float base=.5;if(origin==0)base=sqrt((p.x-cx)*(p.x-cx)+(p.y-cy)*(p.y-cy))/span;",
    "else if(origin==1)base=(p.x*ux+p.y*uy-low)/span;",
    "float noise=rough>0.?brFractal(n.x/noiseSize,n.y/noiseSize,seed):0.;",
    "float field=base+(noise-base)*rough;float d=(field-front)*perUnit;",
    "if(d>=emberWidth+charWidth)return v;float keep=clamp(d+.5,0.,1.);",
    "float charAmount=d<emberWidth?1.:charWidth>0.?1.-(d-emberWidth)/charWidth:0.;",
    "charAmount=trSmooth(clamp(charAmount,0.,1.))*rise;vec3 rgb=v.rgb*(1.-charred*charAmount);",
    "if(emberWidth>0.&&d<emberWidth&&glow>0.){float e=1.-max(d,0.)/emberWidth;float amount=e*e*glow*rise;",
    "if(flicker>0.)amount*=1.-flicker*brValue(n.x/flickerSize+wavySeconds*6.,n.y/flickerSize-wavySeconds*4.,seed^0x9e3779b9u);",
    "float cover=min(1.,amount);rgb=rgb*(1.-cover)+(ember+(hot-ember)*e)*amount;}",
    "return vec4(rgb,v.a*keep);}\0"
);
unsafe extern "C" fn burn_controls(v: *const f32, n: i32, parameter: i32) -> u32 {
    let origin = lround(value(values(v, n), BA_ORIGIN, 0.0));
    if parameter == BA_CENTER_CONTROL {
        return if origin == 0 { 0 } else { WFX_CONTROL_DIMMED };
    }
    if parameter == BA_DIRECTION_CONTROL {
        return if origin == 1 { 0 } else { WFX_CONTROL_DIMMED };
    }
    if parameter == BA_ROUGHNESS_CONTROL {
        return if origin == 2 { WFX_CONTROL_DIMMED } else { 0 };
    }
    0
}
static BURN_PARAMETERS: Shared<[Parameter; 14]> = Shared([
    number(c"completion", c"Completion", 0.0, 100.0, 0.0, 0.5, Some(c" %"), None),
    choice(c"origin", c"Burn From", c"A Point\nOne Side\nHoles Everywhere", 3, 0),
    point(c"center", c"Center", 50.0, 50.0, None),
    angle(c"direction", c"Direction", 0.0, None),
    number(c"roughness", c"Roughness", 0.0, 100.0, 50.0, 1.0, Some(c" %"), None),
    number(c"noiseSize", c"Noise Size", 1.0, 4000.0, 120.0, 1.0, Some(c" px"), None),
    number(c"emberWidth", c"Ember Width", 0.0, 2000.0, 14.0, 0.5, Some(c" px"), None),
    number(c"charWidth", c"Char Width", 0.0, 2000.0, 30.0, 0.5, Some(c" px"), None),
    number(c"char", c"Char", 0.0, 100.0, 85.0, 1.0, Some(c" %"), None),
    color(c"hot", c"Hot Color", 1.0, 0.95, 0.6, 1.0),
    color(c"ember", c"Ember Color", 1.0, 0.35, 0.05, 1.0),
    number(c"glow", c"Glow", 0.0, 400.0, 100.0, 1.0, Some(c" %"), None),
    number(c"flicker", c"Flicker", 0.0, 100.0, 30.0, 1.0, Some(c" %"), None),
    number(c"seed", c"Seed", 0.0, 9999.0, 1.0, 1.0, None, None),
]);
static BURN_HELP: Shared<[*const c_char; 14]> = Shared([
    c"0 leaves the layer whole, 100 has burnt it all away".as_ptr(),
    c"Where the burning starts: at a point, along one side, or in holes all over".as_ptr(),
    c"The point the burning spreads from".as_ptr(),
    c"Which side the burning starts from: 0 the left, 90 the top".as_ptr(),
    c"How ragged the burning front is: 0 a clean circle or line".as_ptr(),
    c"How big the front's bends and the holes are".as_ptr(),
    c"How wide the glowing edge is".as_ptr(),
    c"How far past the embers the layer is scorched".as_ptr(),
    c"How dark the scorch is".as_ptr(),
    c"The embers' colour at the very edge".as_ptr(),
    c"The embers' colour further in".as_ptr(),
    c"How bright the embers glow: past 100 they burn white-hot".as_ptr(),
    c"How much the embers waver by themselves".as_ptr(),
    c"Another seed, another way to burn".as_ptr(),
]);

/// The picture between pixels, clear beyond it, as on the card (Twister and
/// Split Open read it so).
#[inline(always)]
fn sample_clear(source: &[f32], width: i32, height: i32, sx: f32, sy: f32, out: &mut [f32; 4]) {
    let qx = clamp(sx, -4.0, width as f32 + 4.0) - 0.5;
    let qy = clamp(sy, -4.0, height as f32 + 4.0) - 0.5;
    let (fx, fy) = (qx.floor(), qy.floor());
    let (x0, y0) = (trunc_i32(fx), trunc_i32(fy));
    let (tx, ty) = (qx - fx, qy - fy);
    let w = [(1.0 - tx) * (1.0 - ty), tx * (1.0 - ty), (1.0 - tx) * ty, tx * ty];
    let xs = [x0, x0 + 1, x0, x0 + 1];
    let ys = [y0, y0, y0 + 1, y0 + 1];
    *out = [0.0; 4];
    for c in 0..4 {
        if xs[c] < 0 || ys[c] < 0 || xs[c] >= width || ys[c] >= height {
            continue;
        }
        let at = (ys[c] as usize * width as usize + xs[c] as usize) * 4;
        for ch in 0..4 {
            out[ch] += source[at + ch] * w[c];
        }
    }
}

// ---- Twister -------------------------------------------------------------------------
// The layer twisted over like a ribbon: a twist runs along it in Direction,
// turning each strip across it half way round about the line through Center
// -- Twist Length is how much of the layer is turning at once -- until at
// Completion 100 the whole of it shows its back. The back shows Nothing (so
// what lies beneath does), a Colour in the layer's shape, or The Picture seen
// from behind. Layer On Back puts the layer on the ribbon's back instead,
// upright once it has turned right over: two layers with the same settings,
// one on each side, twist one picture into the other. Shading darkens a strip
// as it turns edge on.
//
// Seen straight on, a strip turned by an angle is the strip squeezed across
// by its cosine, so each pixel finds its point on the layer by stretching
// back out: one read of the picture, a pixel at a time.
const TW_COMPLETION: usize = 0;
const TW_CENTRE: usize = 1;
const TW_DIRECTION: usize = TW_CENTRE + 2;
const TW_LENGTH: usize = TW_DIRECTION + 1;
const TW_BACK: usize = TW_LENGTH + 1;
const TW_BACK_COLOUR: usize = TW_BACK + 1;
const TW_SIDE: usize = TW_BACK_COLOUR + 4;
const TW_SHADING: usize = TW_SIDE + 1;
unsafe extern "C" fn twist_inert(v: *const f32, n: i32) -> i32 {
    let v = values(v, n);
    i32::from(!(clamp(value(v, TW_COMPLETION, 0.0), 0.0, 100.0) > 0.0) && !(value(v, TW_SIDE, 0.0) > 0.5))
}
// Back only matters for a layer on the front, Back Colour only for a coloured back.
unsafe extern "C" fn twist_controls(v: *const f32, n: i32, parameter: i32) -> u32 {
    let v = values(v, n);
    let front = !(value(v, TW_SIDE, 0.0) > 0.5);
    if parameter == 5 {
        return if front && clamp(lround(value(v, TW_BACK, 0.0)), 0, 2) == 1 { 0 } else { WFX_CONTROL_DIMMED };
    }
    if parameter == 4 {
        return if front { 0 } else { WFX_CONTROL_DIMMED };
    }
    0
}
struct TwistLook {
    cx: f32,
    cy: f32,
    ax: f32,
    ay: f32,
    low: f32,
    span: f32,
    completion: f32,
    length: f32,
    shading: f32,
    br: f32,
    bg: f32,
    bb: f32,
    ba: f32,
    back: i32,
    on_back: bool,
}
fn twist_look(v: &[f32], context: &Context, width: i32, height: i32) -> TwistLook {
    let b = box_of(context, width, height);
    let (bx, by, bw, bh) = (b.x as f32, b.y as f32, b.w as f32, b.h as f32);
    let cx = bx + bw * clamp(value(v, TW_CENTRE, 50.0), -1000.0, 1000.0) / 100.0;
    let cy = by + bh * clamp(value(v, TW_CENTRE + 1, 50.0), -1000.0, 1000.0) / 100.0;
    let turns = f64::from(value(v, TW_DIRECTION, 90.0)) / 360.0;
    let angle = (turns - turns.floor()) * 6.283185307179586;
    let ax = angle.sin() as f32;
    let ay = (-angle.cos()) as f32;
    // How far along Direction the box reaches, from Center, corner to corner.
    let (mut low, mut high) = (3.0e38f32, -3.0e38f32);
    let xs = [bx, bx + bw];
    let ys = [by, by + bh];
    for x in xs {
        for y in ys {
            let along = (x - cx) * ax + (y - cy) * ay;
            low = min(low, along);
            high = max(high, along);
        }
    }
    let alpha = clamp(value(v, TW_BACK_COLOUR + 3, 1.0), 0.0, 1.0);
    TwistLook {
        cx,
        cy,
        ax,
        ay,
        low,
        span: max(high - low, 1e-3f32),
        completion: clamp(value(v, TW_COMPLETION, 0.0), 0.0, 100.0) / 100.0,
        length: clamp(value(v, TW_LENGTH, 40.0), 1.0, 100.0) / 100.0,
        shading: clamp(value(v, TW_SHADING, 50.0), 0.0, 100.0) / 100.0,
        br: clamp(value(v, TW_BACK_COLOUR, 0.2), 0.0, 1.0) * alpha,
        bg: clamp(value(v, TW_BACK_COLOUR + 1, 0.2), 0.0, 1.0) * alpha,
        bb: clamp(value(v, TW_BACK_COLOUR + 2, 0.25), 0.0, 1.0) * alpha,
        ba: alpha,
        back: clamp(lround(value(v, TW_BACK, 0.0)), 0, 2),
        on_back: value(v, TW_SIDE, 0.0) > 0.5,
    }
}
/// A strip is taken from its line stretched back out, from ever further off the
/// nearer it is to edge on; one turned right over from the other side of Center.
unsafe extern "C" fn twist_reads_beneath(v: *const f32, n: i32, _scale: f64, context: *const Context) -> f64 {
    let v = values(v, n);
    let Some(context) = Context::read(context) else { return f64::INFINITY };
    let k = twist_look(v, &context, 0, 0);
    let (cx, cy, ax, ay) = (f64::from(k.cx), f64::from(k.cy), f64::from(k.ax), f64::from(k.ay));
    // How far round its strips have turned, from the least to the most.
    let (w, h) = (context.box_width + 2.0 * context.box_x, context.box_height + 2.0 * context.box_y);
    let turned = [(0.0, 0.0), (w, 0.0), (0.0, h), (w, h)].map(|(x, y): (f64, f64)| {
        let at = ((x - cx) * ax + (y - cy) * ay - f64::from(k.low)) / f64::from(k.span);
        clamp((f64::from(k.completion) * (1.0 + f64::from(k.length)) - at) / f64::from(k.length), 0.0, 1.0)
    });
    let (least, most) = (turned.into_iter().fold(1.0, f64::min), turned.into_iter().fold(0.0, f64::max));
    let (front, behind) = (!k.on_back && least < 0.5, (k.on_back || k.back != 0) && most > 0.5);
    if (front && most >= 0.5) || (behind && least <= 0.5) {
        return f64::INFINITY;
    }
    // All of it showing one side: each strip stretched by as much as the one that has
    // turned the furthest towards edge on, or less.
    let stretched = |by: f64| {
        wavy_sdk::past_the_picture(&context, |x, y| {
            let (along, across) = ((x - cx) * ax + (y - cy) * ay, ((y - cy) * ax - (x - cx) * ay) * by);
            (cx + along * ax - across * ay, cy + along * ay + across * ax)
        })
    };
    let turn = |turned: f64| (turned * std::f64::consts::PI).cos().abs();
    match (front, behind) {
        (true, _) => stretched(1.0 / turn(most)),
        (_, true) if k.on_back => stretched(1.0 / turn(least)),
        (_, true) => stretched(-1.0).max(stretched(-1.0 / turn(least))),
        _ => 0.0,
    }
}
unsafe extern "C" fn twist_process(
    pixels: *mut c_void,
    width: i32,
    height: i32,
    stride: i32,
    v: *const f32,
    n: i32,
    context: *const Context,
) -> i32 {
    let Some((v, context)) = begin(v, n, context) else { return 1 };
    if width <= 0 || height <= 0 || twist_inert(v.as_ptr(), v.len() as i32) != 0 {
        return 0;
    }
    let k = twist_look(v, &context, width, height);
    let rows = Pixels::new(pixels, stride);
    let across_row = width as usize * 4;
    let mut kept = Scratch::new(across_row * height as usize);
    let copy = Shared32(kept.as_mut_ptr());
    for_rows(&context, height, #[inline(always)] |begin, end| {
        for y in begin..end {
            // SAFETY: row y of the picture and of the copy, this worker's alone.
            unsafe { std::ptr::copy_nonoverlapping(rows.row_ptr(y), copy.at(y as usize * across_row), across_row) };
        }
    });
    let source = kept.as_slice();
    for_rows(&context, height, #[inline(always)] |begin, end| {
        for y in begin..end {
            // SAFETY: row y of the picture, this worker's alone.
            let line = unsafe { rows.floats(y, across_row) };
            let py = y as f32 + 0.5;
            for (x, o) in (0..width).zip(line.chunks_exact_mut(4)) {
                let px = x as f32 + 0.5;
                let (dx, dy) = (px - k.cx, py - k.cy);
                let along = dx * k.ax + dy * k.ay;
                let across = dx * -k.ay + dy * k.ax;
                // How far round this strip has turned, 0 to a half turn.
                let at = (along - k.low) / k.span;
                let turned = clamp((k.completion * (1.0 + k.length) - at) / k.length, 0.0, 1.0);
                // A strip not yet turning is the layer as it was.
                if !k.on_back && !(turned > 0.0) {
                    continue;
                }
                let cosine = (3.14159265f32 * turned).cos();
                let front = cosine > 0.0;
                // Nothing here: edge on, or the side the layer is not on with nothing to show.
                if !(cosine.abs() > 1e-4) || (k.on_back && front) || (!k.on_back && !front && k.back == 0) {
                    o.fill(0.0);
                    continue;
                }
                // The strip stretched back out; a layer on the back reads it upright.
                let wide = across / (if k.on_back { -cosine } else { cosine });
                let mut c = [0.0f32; 4];
                sample_clear(source, width, height, k.cx + along * k.ax - wide * k.ay, k.cy + along * k.ay + wide * k.ax, &mut c);
                let shade = 1.0 - k.shading * (1.0 - cosine.abs());
                if !k.on_back && !front && k.back == 1 {
                    o[0] = k.br * c[3] * shade;
                    o[1] = k.bg * c[3] * shade;
                    o[2] = k.bb * c[3] * shade;
                    o[3] = k.ba * c[3];
                } else {
                    o[0] = c[0] * shade;
                    o[1] = c[1] * shade;
                    o[2] = c[2] * shade;
                    o[3] = c[3];
                }
            }
        }
    });
    0
}
static TWIST_PARAMETERS: Shared<[Parameter; 8]> = Shared([
    number(c"completion", c"Completion", 0.0, 100.0, 0.0, 0.1, Some(c" %"), None),
    point(c"center", c"Center", 50.0, 50.0, None),
    angle(c"direction", c"Direction", 90.0, None),
    number(c"length", c"Twist Length", 1.0, 100.0, 40.0, 1.0, Some(c" %"), None),
    choice(c"back", c"Back", c"Nothing\nColour\nThe Picture", 3, 0),
    color(c"backColor", c"Back Colour", 0.2, 0.2, 0.25, 1.0),
    choice(c"side", c"Layer On", c"Front\nBack", 2, 0),
    number(c"shading", c"Shading", 0.0, 100.0, 50.0, 1.0, Some(c" %"), None),
]);
static TWIST_HELP: Shared<[*const c_char; 8]> = Shared([
    c"How far the twist has gone: key it from 0 to 100 to twist the layer away".as_ptr(),
    c"The line the strips turn about runs through here".as_ptr(),
    c"Which way the twist runs along the layer: 0 up, 90 to the right".as_ptr(),
    c"How much of the layer is turning at once".as_ptr(),
    c"What the ribbon's back shows: nothing, a colour in the layer's shape, or the picture from behind".as_ptr(),
    c"The colour on the ribbon's back".as_ptr(),
    c"Put the layer on the ribbon's front, or on its back to twist into view".as_ptr(),
    c"How much a strip darkens as it turns edge on".as_ptr(),
]);
// The same on the card, a pixel at a time.
const TWIST_SHADER: &str = concat!(
    transition_glsl!(),
    r#"
vec4 twTexel(int x, int y) {
  if (x < 0 || y < 0 || x >= int(sourceSize.x) || y >= int(sourceSize.y)) return vec4(0.);
  vec4 t = wavyPixel(ivec2(x, y));
  return vec4(t.rgb * t.a, t.a);
}
vec4 twSample(vec2 at) {
  vec2 q = clamp(at, vec2(-4.), sourceSize + 4.) - .5;
  vec2 f = floor(q);
  ivec2 i = ivec2(f);
  vec2 t = q - f;
  return (twTexel(i.x, i.y) * (1. - t.x) + twTexel(i.x + 1, i.y) * t.x) * (1. - t.y) +
         (twTexel(i.x, i.y + 1) * (1. - t.x) + twTexel(i.x + 1, i.y + 1) * t.x) * t.y;
}
vec4 wavyEffect(vec4 v, vec2 p, vec2 s) {
  float completion = clamp(param_completion, 0., 100.) / 100.;
  bool onBack = clamp(param_side, 0, 1) == 1;
  if (!(completion > 0.) && !onBack) return v;
  vec4 b = trBox(s);
  vec2 c = vec2(b.x + b.z * clamp(param_center.x, -1000., 1000.) / 100., b.y + b.w * clamp(param_center.y, -1000., 1000.) / 100.);
  float turns = param_direction / 360.;
  turns -= floor(turns);
  vec2 a = vec2(sin(turns * 6.28318531), -cos(turns * 6.28318531));
  float low = 3.0e38, high = -3.0e38;
  for (int j = 0; j < 4; ++j) {
    vec2 corner = vec2(j == 1 || j == 3 ? b.x + b.z : b.x, j >= 2 ? b.y + b.w : b.y);
    float along = (corner.x - c.x) * a.x + (corner.y - c.y) * a.y;
    low = min(low, along);
    high = max(high, along);
  }
  float span = max(high - low, 1e-3);
  float twistLength = clamp(param_length, 1., 100.) / 100.;
  vec2 d = p - c;
  float along = d.x * a.x + d.y * a.y, across = d.x * -a.y + d.y * a.x;
  float at = (along - low) / span;
  float turned = clamp((completion * (1. + twistLength) - at) / twistLength, 0., 1.);
  if (!onBack && !(turned > 0.)) return v;
  float cosine = cos(3.14159265 * turned);
  bool front = cosine > 0.;
  int back = clamp(param_back, 0, 2);
  if (!(abs(cosine) > 1e-4) || (onBack && front) || (!onBack && !front && back == 0)) return vec4(0.);
  float wide = across / (onBack ? -cosine : cosine);
  vec4 col = twSample(vec2(c.x + along * a.x - wide * a.y, c.y + along * a.y + wide * a.x));
  float shade = 1. - clamp(param_shading, 0., 100.) / 100. * (1. - abs(cosine));
  vec4 o;
  if (!onBack && !front && back == 1) {
    vec4 tint = clamp(param_backColor, vec4(0.), vec4(1.));
    o = vec4(tint.rgb * tint.a * col.a * shade, tint.a * col.a);
  } else {
    o = vec4(col.rgb * shade, col.a);
  }
  return o.a > 0. ? vec4(o.rgb / o.a, o.a) : vec4(0.);
}"#,
    "\0"
);

// ---- Light Wipe ------------------------------------------------------------------------
// A band of light sweeps across the layer in Direction: ahead of it the layer
// is as it was; as the band reaches a pixel it burns toward the Light Colour,
// brighter by Light, and behind it the layer is gone. Band Width is how much
// of the layer the band covers at once. Every pixel on its own, from where it
// lies (WFX_PER_PIXEL).
const LG_COMPLETION: usize = 0;
const LG_DIRECTION: usize = 1;
const LG_BAND: usize = 2;
const LG_COLOUR: usize = 3;
const LG_LIGHT: usize = LG_COLOUR + 4;
unsafe extern "C" fn light_wipe_inert(v: *const f32, n: i32) -> i32 {
    i32::from(!(clamp(value(values(v, n), LG_COMPLETION, 0.0), 0.0, 100.0) > 0.0))
}
struct LightWipeLook {
    ax: f32,
    ay: f32,
    low: f32,
    span: f32,
    front: f32,
    band: f32,
    r: f32,
    g: f32,
    b: f32,
    glow: f32,
}
fn light_wipe_look(v: &[f32], b: &Box) -> LightWipeLook {
    let turns = f64::from(value(v, LG_DIRECTION, 90.0)) / 360.0;
    let angle = (turns - turns.floor()) * 6.283185307179586;
    let ax = angle.sin() as f32;
    let ay = (-angle.cos()) as f32;
    let (mut low, mut high) = (3.0e38f32, -3.0e38f32);
    let xs = [b.x as f32, (b.x + b.w) as f32];
    let ys = [b.y as f32, (b.y + b.h) as f32];
    for x in xs {
        for y in ys {
            let along = x * ax + y * ay;
            low = min(low, along);
            high = max(high, along);
        }
    }
    let band = clamp(value(v, LG_BAND, 25.0), 1.0, 100.0) / 100.0;
    LightWipeLook {
        ax,
        ay,
        low,
        span: max(high - low, 1e-3f32),
        band,
        front: clamp(value(v, LG_COMPLETION, 0.0), 0.0, 100.0) / 100.0 * (1.0 + band),
        r: clamp(value(v, LG_COLOUR, 1.0), 0.0, 1.0),
        g: clamp(value(v, LG_COLOUR + 1, 0.95), 0.0, 1.0),
        b: clamp(value(v, LG_COLOUR + 2, 0.8), 0.0, 1.0),
        glow: clamp(value(v, LG_COLOUR + 3, 1.0), 0.0, 1.0),
    }
}
unsafe extern "C" fn light_wipe_process(
    pixels: *mut c_void,
    width: i32,
    height: i32,
    stride: i32,
    v: *const f32,
    n: i32,
    context: *const Context,
) -> i32 {
    let Some((v, context)) = begin(v, n, context) else { return 1 };
    if width <= 0 || height <= 0 || light_wipe_inert(v.as_ptr(), v.len() as i32) != 0 {
        return 0;
    }
    let k = light_wipe_look(v, &box_of(&context, width, height));
    let light = clamp(value(v, LG_LIGHT, 150.0), 0.0, 400.0) / 100.0;
    let place = raster_place(&context, width, height);
    let rows = Pixels::new(pixels, stride);
    let w = width as usize;
    for_rows(&context, height, #[inline(always)] |begin, end| {
        for y in begin..end {
            // SAFETY: row y of the picture the host handed over, this worker's alone.
            let p = unsafe { rows.floats(y, w * 4) };
            let py = (place.y + y) as f32 + 0.5;
            for (x, o) in (0..width).zip(p.chunks_exact_mut(4)) {
                if !(o[3] > 0.0) {
                    continue;
                }
                let px = (place.x + x) as f32 + 0.5;
                let at = (px * k.ax + py * k.ay - k.low) / k.span;
                let t = (k.front - at) / k.band;
                if !(t > 0.0) {
                    continue;
                }
                if !(t < 1.0) {
                    o.fill(0.0);
                    continue;
                }
                // Burning toward the light over the band's first six tenths, fading out over the rest.
                let rise = smooth(min(t / 0.6, 1.0f32)) * k.glow;
                let fade = smooth(max(t - 0.6, 0.0f32) / 0.4);
                let lift = 1.0 + (light - 1.0) * rise;
                o[0] = clamp((o[0] + (k.r - o[0]) * rise) * lift, 0.0, 1.0);
                o[1] = clamp((o[1] + (k.g - o[1]) * rise) * lift, 0.0, 1.0);
                o[2] = clamp((o[2] + (k.b - o[2]) * rise) * lift, 0.0, 1.0);
                o[3] *= 1.0 - fade;
            }
        }
    });
    0
}
const LIGHT_WIPE_SHADER: &str = concat!(
    transition_glsl!(),
    r#"
vec4 wavyEffect(vec4 v, vec2 p, vec2 s) {
  float completion = clamp(param_completion, 0., 100.) / 100.;
  if (!(completion > 0.) || !(v.a > 0.)) return v;
  vec4 b = trBox(s);
  float turns = param_direction / 360.;
  turns -= floor(turns);
  vec2 a = vec2(sin(turns * 6.28318531), -cos(turns * 6.28318531));
  float low = 3.0e38, high = -3.0e38;
  for (int j = 0; j < 4; ++j) {
    vec2 corner = vec2(j == 1 || j == 3 ? b.x + b.z : b.x, j >= 2 ? b.y + b.w : b.y);
    float along = corner.x * a.x + corner.y * a.y;
    low = min(low, along);
    high = max(high, along);
  }
  float span = max(high - low, 1e-3);
  float band = clamp(param_band, 1., 100.) / 100.;
  float front = completion * (1. + band);
  float at = (p.x * a.x + p.y * a.y - low) / span;
  float t = (front - at) / band;
  if (!(t > 0.)) return v;
  if (!(t < 1.)) return vec4(0.);
  vec4 tint = clamp(param_color, vec4(0.), vec4(1.));
  float rise = trSmooth(min(t / .6, 1.)) * tint.a, fade = trSmooth(max(t - .6, 0.) / .4);
  float lift = 1. + (clamp(param_light, 0., 400.) / 100. - 1.) * rise;
  return vec4(clamp((v.rgb + (tint.rgb - v.rgb) * rise) * lift, vec3(0.), vec3(1.)), v.a * (1. - fade));
}"#,
    "\0"
);
static LIGHT_WIPE_PARAMETERS: Shared<[Parameter; 5]> = Shared([
    number(c"completion", c"Completion", 0.0, 100.0, 0.0, 0.1, Some(c" %"), None),
    angle(c"direction", c"Direction", 90.0, None),
    number(c"band", c"Band Width", 1.0, 100.0, 25.0, 1.0, Some(c" %"), None),
    color(c"color", c"Light Colour", 1.0, 0.95, 0.8, 1.0),
    number(c"light", c"Light", 0.0, 400.0, 150.0, 1.0, Some(c" %"), None),
]);
static LIGHT_WIPE_HELP: Shared<[*const c_char; 5]> = Shared([
    c"How far the light has swept: key it from 0 to 100 to burn the layer away".as_ptr(),
    c"Which way the light sweeps: 0 up, 90 to the right".as_ptr(),
    c"How much of the layer the band of light covers at once".as_ptr(),
    c"The light's colour, which the layer burns toward".as_ptr(),
    c"How bright the layer burns as the light reaches it".as_ptr(),
]);

// ---- Split Open -------------------------------------------------------------------------
// The layer split in two along a line through Center at Split Angle, and the
// halves pulled apart -- or slid past each other along the line -- until at
// Completion 100 each has left the layer's box. The split runs Straight,
// Jagged in pointed teeth, Wavy, in square Blocks that lock like a zip, or in
// Saw teeth, each with one upright side -- Edge Size deep with Edge Count teeth
// or waves along the layer. The halves are cut by the layer's box as they
// leave it.
const SO_COMPLETION: usize = 0;
const SO_CENTRE: usize = 1;
const SO_ANGLE: usize = SO_CENTRE + 2;
const SO_MOVE: usize = SO_ANGLE + 1;
const SO_EDGE: usize = SO_MOVE + 1;
const SO_SIZE: usize = SO_EDGE + 1;
const SO_COUNT: usize = SO_SIZE + 1;
unsafe extern "C" fn split_open_inert(v: *const f32, n: i32) -> i32 {
    i32::from(!(clamp(value(values(v, n), SO_COMPLETION, 0.0), 0.0, 100.0) > 0.0))
}
// Edge Size and Edge Count only shape an edge that is not straight.
unsafe extern "C" fn split_open_controls(v: *const f32, n: i32, parameter: i32) -> u32 {
    if parameter == 5 || parameter == 6 {
        return if clamp(lround(value(values(v, n), SO_EDGE, 0.0)), 0, 4) == 0 { WFX_CONTROL_DIMMED } else { 0 };
    }
    0
}
struct SplitLook {
    cx: f32,
    cy: f32,
    dx: f32,
    dy: f32,
    nx: f32,
    ny: f32,
    mx: f32,
    my: f32,
    shift: f32,
    amp: f32,
    period: f32,
    edge: i32,
}
fn split_look(v: &[f32], b: &Box, scale: f64) -> SplitLook {
    let (bx, by, bw, bh) = (b.x as f32, b.y as f32, b.w as f32, b.h as f32);
    let cx = bx + bw * clamp(value(v, SO_CENTRE, 50.0), -1000.0, 1000.0) / 100.0;
    let cy = by + bh * clamp(value(v, SO_CENTRE + 1, 50.0), -1000.0, 1000.0) / 100.0;
    let turns = f64::from(value(v, SO_ANGLE, 0.0)) / 360.0;
    let angle = (turns - turns.floor()) * 6.283185307179586;
    // Along the split, and across it toward the half that moves the positive way.
    let dx = angle.sin() as f32;
    let dy = (-angle.cos()) as f32;
    let (nx, ny) = (-dy, dx);
    let edge = clamp(lround(value(v, SO_EDGE, 0.0)), 0, 4);
    let amp = if edge == 0 { 0.0 } else { clamp(value(v, SO_SIZE, 20.0), 0.0, 2000.0) * scale as f32 };
    let (mut nearest, mut low_along, mut high_along) = (0.0f32, 3.0e38f32, -3.0e38f32);
    let xs = [bx, bx + bw];
    let ys = [by, by + bh];
    for x in xs {
        for y in ys {
            let across = (x - cx) * nx + (y - cy) * ny;
            let along = (x - cx) * dx + (y - cy) * dy;
            nearest = max(nearest, across.abs());
            low_along = min(low_along, along);
            high_along = max(high_along, along);
        }
    }
    let span_along = max(high_along - low_along, 1.0f32);
    let period = span_along / clamp(value(v, SO_COUNT, 8.0), 1.0, 200.0);
    let along = clamp(lround(value(v, SO_MOVE, 0.0)), 0, 1) == 1;
    let (mx, my) = if along { (dx, dy) } else { (nx, ny) };
    let completion = clamp(value(v, SO_COMPLETION, 0.0), 0.0, 100.0) / 100.0;
    let shift = completion * (if along { span_along + 2.0 } else { nearest + amp + 2.0 });
    SplitLook { cx, cy, dx, dy, nx, ny, mx, my, shift, amp, period, edge }
}
/// How far a point lies on the positive half's side of the split, in pixels
/// across the edge (negative on the other half's side).
#[inline(always)]
fn split_side(k: &SplitLook, px: f32, py: f32) -> f32 {
    let rx = px - k.cx;
    let ry = py - k.cy;
    let across = rx * k.nx + ry * k.ny;
    if k.edge == 0 {
        return across;
    }
    let u = (rx * k.dx + ry * k.dy) / k.period;
    if k.edge >= 3 {
        // Blocks and Saw: straight runs joined by upright steps, every half tooth
        // for Blocks and every tooth for Saw, each step reaching Edge Size either
        // side of the line. The distance is to the nearer of the run and the step.
        let f = u - u.floor();
        let (e, run);
        if k.edge == 3 {
            e = if f < 0.5 { k.amp } else { -k.amp };
            run = (across - e).abs();
        } else {
            e = k.amp * (2.0 * f - 1.0);
            let slope = 2.0 * k.amp / k.period;
            run = (across - e).abs() / (1.0 + slope * slope).sqrt();
        }
        let steps = if k.edge == 3 { 2.0 * u } else { u };
        let to_step = (steps - (steps + 0.5).floor()).abs() * (if k.edge == 3 { 0.5 } else { 1.0 }) * k.period;
        let beyond = max(0.0f32, across.abs() - k.amp);
        let d = min(run, (to_step * to_step + beyond * beyond).sqrt());
        return if across > e { d } else { -d };
    }
    let (e, slope);
    if k.edge == 1 {
        let f = u - (u + 0.5).floor(); // -.5 .. .5
        e = k.amp * (4.0 * f.abs() - 1.0);
        slope = k.amp * 4.0 / k.period;
    } else {
        e = k.amp * (6.28318531f32 * u).sin();
        slope = k.amp * 6.28318531f32 / k.period * (6.28318531f32 * u).cos();
    }
    (across - e) / (1.0 + slope * slope).sqrt()
}
unsafe extern "C" fn split_open_process(
    pixels: *mut c_void,
    width: i32,
    height: i32,
    stride: i32,
    v: *const f32,
    n: i32,
    context: *const Context,
) -> i32 {
    let Some((v, context)) = begin(v, n, context) else { return 1 };
    if width <= 0 || height <= 0 || split_open_inert(v.as_ptr(), v.len() as i32) != 0 {
        return 0;
    }
    let k = split_look(v, &box_of(&context, width, height), if context.scale > 0.0 { context.scale } else { 1.0 });
    let rows = Pixels::new(pixels, stride);
    let across_row = width as usize * 4;
    let mut kept = Scratch::new(across_row * height as usize);
    let copy = Shared32(kept.as_mut_ptr());
    for_rows(&context, height, #[inline(always)] |begin, end| {
        for y in begin..end {
            // SAFETY: row y of the picture and of the copy, this worker's alone.
            unsafe { std::ptr::copy_nonoverlapping(rows.row_ptr(y), copy.at(y as usize * across_row), across_row) };
        }
    });
    let source = kept.as_slice();
    for_rows(&context, height, #[inline(always)] |begin, end| {
        for y in begin..end {
            // SAFETY: row y of the picture, this worker's alone.
            let line = unsafe { rows.floats(y, across_row) };
            let py = y as f32 + 0.5;
            for (x, o) in (0..width).zip(line.chunks_exact_mut(4)) {
                let px = x as f32 + 0.5;
                // The positive half came from back along the move, the other from ahead.
                let ax = px - k.shift * k.mx;
                let ay = py - k.shift * k.my;
                let bx = px + k.shift * k.mx;
                let by = py + k.shift * k.my;
                let plus = clamp(0.5 + split_side(&k, ax, ay), 0.0, 1.0);
                let minus = clamp(0.5 - split_side(&k, bx, by), 0.0, 1.0);
                let mut a = [0.0f32; 4];
                let mut b = [0.0f32; 4];
                if plus > 0.0 {
                    sample_clear(source, width, height, ax, ay, &mut a);
                }
                if minus > 0.0 {
                    sample_clear(source, width, height, bx, by, &mut b);
                }
                let keep = 1.0 - a[3] * plus;
                for c in 0..4 {
                    o[c] = a[c] * plus + b[c] * minus * keep;
                }
            }
        }
    });
    0
}
const SPLIT_OPEN_SHADER: &str = concat!(
    transition_glsl!(),
    r#"
vec4 soTexel(int x, int y) {
  if (x < 0 || y < 0 || x >= int(sourceSize.x) || y >= int(sourceSize.y)) return vec4(0.);
  vec4 t = wavyPixel(ivec2(x, y));
  return vec4(t.rgb * t.a, t.a);
}
vec4 soSample(vec2 at) {
  vec2 q = clamp(at, vec2(-4.), sourceSize + 4.) - .5;
  vec2 f = floor(q);
  ivec2 i = ivec2(f);
  vec2 t = q - f;
  return (soTexel(i.x, i.y) * (1. - t.x) + soTexel(i.x + 1, i.y) * t.x) * (1. - t.y) +
         (soTexel(i.x, i.y + 1) * (1. - t.x) + soTexel(i.x + 1, i.y + 1) * t.x) * t.y;
}
float soSide(vec2 q, vec2 c, vec2 d, vec2 nrm, int edge, float amp, float period) {
  vec2 r = q - c;
  float across = r.x * nrm.x + r.y * nrm.y;
  if (edge == 0) return across;
  float u = (r.x * d.x + r.y * d.y) / period;
  if (edge >= 3) {
    float f = u - floor(u);
    float e, run;
    if (edge == 3) {
      e = f < .5 ? amp : -amp;
      run = abs(across - e);
    } else {
      e = amp * (2. * f - 1.);
      float slope = 2. * amp / period;
      run = abs(across - e) / sqrt(1. + slope * slope);
    }
    float steps = edge == 3 ? 2. * u : u;
    float toStep = abs(steps - floor(steps + .5)) * (edge == 3 ? .5 : 1.) * period;
    float beyond = max(0., abs(across) - amp);
    float dist = min(run, sqrt(toStep * toStep + beyond * beyond));
    return across > e ? dist : -dist;
  }
  float e, slope;
  if (edge == 1) {
    float f = u - floor(u + .5);
    e = amp * (4. * abs(f) - 1.);
    slope = amp * 4. / period;
  } else {
    e = amp * sin(6.28318531 * u);
    slope = amp * 6.28318531 / period * cos(6.28318531 * u);
  }
  return (across - e) / sqrt(1. + slope * slope);
}
vec4 wavyEffect(vec4 v, vec2 p, vec2 s) {
  float completion = clamp(param_completion, 0., 100.) / 100.;
  if (!(completion > 0.)) return v;
  vec4 b = trBox(s);
  vec2 c = vec2(b.x + b.z * clamp(param_center.x, -1000., 1000.) / 100., b.y + b.w * clamp(param_center.y, -1000., 1000.) / 100.);
  float turns = param_angle / 360.;
  turns -= floor(turns);
  vec2 d = vec2(sin(turns * 6.28318531), -cos(turns * 6.28318531));
  vec2 nrm = vec2(-d.y, d.x);
  int edge = clamp(param_edge, 0, 4);
  float amp = edge == 0 ? 0. : clamp(param_edgeSize, 0., 2000.) * wavyScale;
  float nearest = 0., lowAlong = 3.0e38, highAlong = -3.0e38;
  for (int j = 0; j < 4; ++j) {
    vec2 corner = vec2(j == 1 || j == 3 ? b.x + b.z : b.x, j >= 2 ? b.y + b.w : b.y);
    vec2 r = corner - c;
    nearest = max(nearest, abs(r.x * nrm.x + r.y * nrm.y));
    float along = r.x * d.x + r.y * d.y;
    lowAlong = min(lowAlong, along);
    highAlong = max(highAlong, along);
  }
  float spanAlong = max(highAlong - lowAlong, 1.);
  float period = spanAlong / clamp(param_edgeCount, 1., 200.);
  bool slide = clamp(param_move, 0, 1) == 1;
  vec2 m = slide ? d : nrm;
  float shift = completion * (slide ? spanAlong + 2. : nearest + amp + 2.);
  vec2 pa = p - shift * m, pb = p + shift * m;
  float plus = clamp(.5 + soSide(pa, c, d, nrm, edge, amp, period), 0., 1.);
  float minus = clamp(.5 - soSide(pb, c, d, nrm, edge, amp, period), 0., 1.);
  vec4 a = plus > 0. ? soSample(pa) : vec4(0.), q = minus > 0. ? soSample(pb) : vec4(0.);
  vec4 o = a * plus + q * minus * (1. - a.a * plus);
  return o.a > 0. ? vec4(o.rgb / o.a, o.a) : vec4(0.);
}"#,
    "\0"
);
static SPLIT_OPEN_PARAMETERS: Shared<[Parameter; 7]> = Shared([
    number(c"completion", c"Completion", 0.0, 100.0, 0.0, 0.1, Some(c" %"), None),
    point(c"center", c"Center", 50.0, 50.0, None),
    angle(c"angle", c"Split Angle", 0.0, None),
    choice(c"move", c"Move", c"Apart\nAlong the Split", 2, 0),
    choice(c"edge", c"Edge", c"Straight\nJagged\nWavy\nBlocks\nSaw", 5, 0),
    number(c"edgeSize", c"Edge Size", 0.0, 2000.0, 20.0, 0.5, Some(c" px"), None),
    number(c"edgeCount", c"Edge Count", 1.0, 200.0, 8.0, 1.0, None, None),
]);
static SPLIT_OPEN_HELP: Shared<[*const c_char; 7]> = Shared([
    c"How far the halves have moved: key it from 0 to 100 to split the layer away".as_ptr(),
    c"The split runs through here".as_ptr(),
    c"Which way the split runs: 0 straight down the layer, 90 straight across".as_ptr(),
    c"Pull the halves apart, or slide them past each other along the split".as_ptr(),
    text(concat!(
        "A straight split, one cut in pointed teeth, a wavy one, square blocks that lock like a zip, or saw teeth with ",
        "one upright side\0"
    )),
    c"How deep the teeth or waves are".as_ptr(),
    c"How many teeth or waves along the layer".as_ptr(),
]);

// ---- Grid Wipe ---------------------------------------------------------------------------
// The layer goes square by square: in every square of a grid a hole -- a
// square, a diamond or a circle -- opens until the square is gone, or the
// square's tile shrinks away to nothing. The squares take their turns left to
// right, top to bottom, corner to corner, out from the middle or at random,
// as close together as Stagger leaves them, and the grid can be turned. The
// grid is laid from the middle of the layer's box: Grid Size grows it and
// Grid Angle turns it about the middle, and the turns go by where each square's
// middle lies in the box. Every pixel on its own (WFX_PER_PIXEL).
const GW_COMPLETION: usize = 0;
const GW_GRID: usize = 1;
const GW_SHAPE: usize = 2;
const GW_ORDER: usize = 3;
const GW_STAGGER: usize = 4;
const GW_STYLE: usize = 5;
const GW_ANGLE: usize = 6;
const GW_SOFTNESS: usize = 7;
const GW_REVERSE: usize = 8;
const GW_SEED: usize = 9;
unsafe extern "C" fn grid_wipe_inert(v: *const f32, n: i32) -> i32 {
    i32::from(!(clamp(value(values(v, n), GW_COMPLETION, 0.0), 0.0, 100.0) > 0.0))
}
unsafe extern "C" fn grid_wipe_controls(v: *const f32, n: i32, parameter: i32) -> u32 {
    if parameter == GW_SEED as i32 {
        return if clamp(lround(value(values(v, n), GW_ORDER, 0.0)), 0, 4) == 4 { 0 } else { WFX_CONTROL_DIMMED };
    }
    0
}
unsafe extern "C" fn grid_wipe_process(
    pixels: *mut c_void,
    width: i32,
    height: i32,
    stride: i32,
    v: *const f32,
    n: i32,
    context: *const Context,
) -> i32 {
    let Some((v, context)) = begin(v, n, context) else { return 1 };
    if width <= 0 || height <= 0 || grid_wipe_inert(v.as_ptr(), v.len() as i32) != 0 {
        return 0;
    }
    // Single precision throughout, in the order the card's shader takes it.
    let scale = context.scale as f32;
    let completion = clamp(value(v, GW_COMPLETION, 0.0), 0.0, 100.0) / 100.0;
    let g = max(1.0f32, clamp(value(v, GW_GRID, 50.0), 2.0, 2000.0) * scale);
    let shape = clamp(lround(value(v, GW_SHAPE, 0.0)), 0, 2);
    let order = clamp(lround(value(v, GW_ORDER, 0.0)), 0, 4);
    let style = clamp(lround(value(v, GW_STYLE, 0.0)), 0, 1);
    let stagger = min(clamp(value(v, GW_STAGGER, 70.0), 0.0, 100.0) / 100.0, 0.999f32);
    let soft = max(clamp(value(v, GW_SOFTNESS, 1.0), 0.0, 100.0) * scale, 1e-3f32);
    let reverse = value(v, GW_REVERSE, 0.0) >= 0.5;
    let seed = trunc_i32(value(v, GW_SEED, 1.0)) as u32;
    let mut turns = value(v, GW_ANGLE, 0.0) / 360.0;
    turns -= turns.floor();
    let angle = turns * 6.28318531f32;
    let (ca, sa) = (angle.cos(), angle.sin());
    let b = box_of(&context, width, height);
    let (bx, by, bw, bh) = (b.x as f32, b.y as f32, b.w as f32, b.h as f32);
    let cx = bx + bw * 0.5;
    let cy = by + bh * 0.5;
    let reach = max(0.5 * (bw * bw + bh * bh).sqrt(), 1e-3f32);
    let full = if shape == 1 {
        g
    } else if shape == 2 {
        g * 0.70710678
    } else {
        g * 0.5
    };
    let place = raster_place(&context, width, height);
    let rows = Pixels::new(pixels, stride);
    let w = width as usize;
    for_rows(&context, height, #[inline(always)] |begin, end| {
        for y in begin..end {
            // SAFETY: row y of the picture the host handed over, this worker's alone.
            let p = unsafe { rows.floats(y, w * 4) };
            let dy = (place.y + y) as f32 + 0.5 - cy;
            for (x, o) in (0..width).zip(p.chunks_exact_mut(4)) {
                if !(o[3] > 0.0) {
                    continue;
                }
                // Turned back by the grid's angle round the box's middle, which
                // the grid is laid from.
                let dx = (place.x + x) as f32 + 0.5 - cx;
                let qx = dx * ca + dy * sa;
                let qy = dy * ca - dx * sa;
                // The square the pixel is in.
                let i = trunc_i32((snapped(qx) / g).floor());
                let j = trunc_i32((snapped(qy) / g).floor());
                // The square's middle, from the box's.
                let mx = (i as f32 + 0.5) * g;
                let my = (j as f32 + 0.5) * g;
                let lx = qx - mx;
                let ly = qy - my;
                // When this square's turn comes, 0..1: how far across and down
                // the box its middle lies.
                let u = mx / bw + 0.5;
                let w = my / bh + 0.5;
                let mut at;
                if order == 0 {
                    at = u;
                } else if order == 1 {
                    at = w;
                } else if order == 2 {
                    at = (u + w) * 0.5;
                } else if order == 3 {
                    at = (mx * mx + my * my).sqrt() / reach;
                } else {
                    let mut h = seed.wrapping_mul(2654435761) ^ (i as u32).wrapping_mul(374761393) ^ (j as u32).wrapping_mul(668265263);
                    h = (h ^ (h >> 13)).wrapping_mul(1274126177);
                    h ^= h >> 16;
                    at = (h & 0xffffff) as f32 / 16777216.0;
                }
                at = clamp(at, 0.0, 1.0);
                if reverse {
                    at = 1.0 - at;
                }
                let t = clamp((completion - at * stagger) / (1.0 - stagger), 0.0, 1.0);
                let dist = if shape == 1 {
                    lx.abs() + ly.abs()
                } else if shape == 2 {
                    (lx * lx + ly * ly).sqrt()
                } else {
                    max(lx.abs(), ly.abs())
                };
                let keep = if style == 1 {
                    clamp(((1.0 - t) * (full + soft) - dist) / soft, 0.0, 1.0)
                } else {
                    1.0 - clamp((t * (full + soft) - dist) / soft, 0.0, 1.0)
                };
                o[3] *= keep;
            }
        }
    });
    0
}
const GRID_WIPE_SHADER: &str = concat!(
    transition_glsl!(),
    r#"
vec4 wavyEffect(vec4 v, vec2 p, vec2 s) {
  float completion = clamp(param_completion, 0., 100.) / 100.;
  if (!(completion > 0.) || !(v.a > 0.)) return v;
  vec4 b = trBox(s);
  float g = max(1., clamp(param_grid, 2., 2000.) * wavyScale);
  float stagger = min(clamp(param_stagger, 0., 100.) / 100., .999);
  float soft = max(clamp(param_softness, 0., 100.) * wavyScale, 1e-3);
  float turns = param_angle / 360.;
  turns -= floor(turns);
  float angle = turns * 6.28318531, ca = cos(angle), sa = sin(angle);
  vec2 c = vec2(b.x + b.z * .5, b.y + b.w * .5);
  float dx = p.x - c.x, dy = p.y - c.y;
  float qx = dx * ca + dy * sa, qy = dy * ca - dx * sa;
  int i = trFloorDiv(trSnap(qx), g), j = trFloorDiv(trSnap(qy), g);
  float mx = (float(i) + .5) * g, my = (float(j) + .5) * g;
  float lx = qx - mx, ly = qy - my;
  float u = mx / b.z + .5, w = my / b.w + .5, at;
  if (param_order == 0) at = u;
  else if (param_order == 1) at = w;
  else if (param_order == 2) at = (u + w) * .5;
  else if (param_order == 3) {
    at = sqrt(mx * mx + my * my) / max(.5 * sqrt(b.z * b.z + b.w * b.w), 1e-3);
  } else {
    uint h = uint(int(param_seed)) * 2654435761u ^ uint(i) * 374761393u ^ uint(j) * 668265263u;
    h = (h ^ (h >> 13u)) * 1274126177u;
    h ^= h >> 16u;
    at = float(h & 0xffffffu) / 16777216.;
  }
  at = clamp(at, 0., 1.);
  if (param_reverse) at = 1. - at;
  float t = clamp((completion - at * stagger) / (1. - stagger), 0., 1.);
  float dist, full;
  if (param_shape == 1) { dist = abs(lx) + abs(ly); full = g; }
  else if (param_shape == 2) { dist = sqrt(lx * lx + ly * ly); full = g * .70710678; }
  else { dist = max(abs(lx), abs(ly)); full = g * .5; }
  float keep = param_style == 1 ? clamp(((1. - t) * (full + soft) - dist) / soft, 0., 1.)
                                : 1. - clamp((t * (full + soft) - dist) / soft, 0., 1.);
  return vec4(v.rgb, v.a * keep);
}
"#,
    "\0"
);
static GRID_WIPE_PARAMETERS: Shared<[Parameter; 10]> = Shared([
    number(c"completion", c"Completion", 0.0, 100.0, 0.0, 0.5, Some(c" %"), None),
    number(c"grid", c"Grid Size", 2.0, 2000.0, 50.0, 1.0, Some(c" px"), None),
    choice(c"shape", c"Shape", c"Square\nDiamond\nCircle", 3, 0),
    choice(c"order", c"Order", c"Left to Right\nTop to Bottom\nCorner to Corner\nFrom the Middle\nRandom", 5, 0),
    number(c"stagger", c"Stagger", 0.0, 100.0, 70.0, 1.0, Some(c" %"), None),
    choice(c"style", c"Style", c"Holes Open\nTiles Shrink", 2, 0),
    angle(c"angle", c"Grid Angle", 0.0, None),
    number(c"softness", c"Softness", 0.0, 100.0, 1.0, 0.5, Some(c" px"), None),
    toggle(c"reverse", c"Reverse Order", false, None),
    number(c"seed", c"Seed", 0.0, 9999.0, 1.0, 1.0, None, None),
]);
static GRID_WIPE_HELP: Shared<[*const c_char; 10]> = Shared([
    c"0 leaves the layer whole, 100 takes it all away".as_ptr(),
    c"How big a square of the grid is, in layer pixels".as_ptr(),
    c"The shape that opens in each square, or that each tile shrinks to".as_ptr(),
    c"The order the squares take their turns in".as_ptr(),
    c"How far apart the squares' turns are: 0 all at once, 100 one after another".as_ptr(),
    c"Holes Open: a hole grows in every square. Tiles Shrink: every square shrinks away to nothing".as_ptr(),
    c"Turns the grid".as_ptr(),
    c"How soft the shapes' edges are, in layer pixels".as_ptr(),
    c"The squares take their turns the other way round".as_ptr(),
    c"Another number, another random order".as_ptr(),
]);

// ---- Block Build -------------------------------------------------------------------------
// A picture coming in over a slow line, the other way round: from 0 the
// layer breaks into ever larger blocks, each the mean colour of the part it
// covers, step by step -- the blocks doubling each time -- until only the
// largest are left, and then those go too. Keyed from 100 down to 0 it
// builds up the way a picture loads. Within a step the smaller blocks take
// over one by one: row by row, column by column, at random or all at once.
// The blocks are laid from the middle of the layer's box, so Largest Block
// grows them about it, and each block's mean is taken over a grid of up to
// 8 x 8 of the pixels it covers within the raster, in premultiplied colour:
// once a block here, once a pixel on the card, in the same order.
const BB_COMPLETION: usize = 0;
const BB_LARGEST: usize = 1;
const BB_ORDER: usize = 2;
const BB_CLEAR: usize = 3;
const BB_SEED: usize = 4;
unsafe extern "C" fn block_build_inert(v: *const f32, n: i32) -> i32 {
    i32::from(!(clamp(value(values(v, n), BB_COMPLETION, 0.0), 0.0, 100.0) > 0.0))
}
unsafe extern "C" fn block_build_controls(v: *const f32, n: i32, parameter: i32) -> u32 {
    if parameter == BB_SEED as i32 {
        return if clamp(lround(value(values(v, n), BB_ORDER, 0.0)), 0, 3) == 2 { 0 } else { WFX_CONTROL_DIMMED };
    }
    0
}
/// Where the loading stands: the step under way and how far into it, and the
/// sizes in raster pixels of its larger blocks (0 while the largest are still
/// appearing onto nothing) and of the smaller ones taking over. A size of a
/// pixel or less is the layer as it is. Single precision, as the card has it.
#[derive(Default)]
struct BuildStep {
    coarse: f32,
    fine: f32,
    into: f32,
    stage: i32,
    whole: bool,
}
fn build_step(v: &[f32], scale: f32) -> BuildStep {
    let mut s = BuildStep::default();
    let completion = clamp(value(v, BB_COMPLETION, 0.0), 0.0, 100.0) / 100.0;
    let largest = clamp(value(v, BB_LARGEST, 64.0), 2.0, 1024.0);
    let clear = value(v, BB_CLEAR, 1.0) >= 0.5;
    let mut levels = 0;
    let mut size = largest;
    while size > 1.0 {
        levels += 1;
        size *= 0.5;
    }
    let stages = levels + i32::from(clear);
    let progress = (1.0 - completion) * stages as f32;
    s.stage = trunc_i32(progress.floor());
    if s.stage >= stages {
        s.whole = true;
        return s;
    }
    s.into = progress - s.stage as f32;
    let halving = if clear { s.stage - 1 } else { s.stage }; // -1 while the largest appear
    s.fine = largest * scale;
    for _ in 0..=halving {
        s.fine *= 0.5;
    }
    s.coarse = if halving >= 0 { s.fine * 2.0 } else { 0.0 };
    s
}
/// Past the layer itself, which it takes all of: across one of its larger blocks.
/// (One that the picture's edge cuts is the average of what is left of it.)
unsafe extern "C" fn block_build_reads(v: *const f32, n: i32, _scale: f64, _: *const Context) -> f64 {
    let s = build_step(values(v, n), 1.0);
    f64::from(max(s.coarse, s.fine))
}
/// When, 0..1 into the step, the smaller block (i, j) of size B takes over:
/// blocks counted from the middle of the box, `bw` by `bh`, taking their turns
/// by where they lie in it -- row by row from its top, or column by column
/// from its left.
fn build_arrival(order: i32, i: i32, j: i32, b: f32, bw: f32, bh: f32, seed: u32, stage: i32) -> f32 {
    if order == 3 {
        return 0.5;
    }
    if order == 2 {
        let mut h = seed.wrapping_mul(2654435761)
            ^ (i as u32).wrapping_mul(374761393)
            ^ (j as u32).wrapping_mul(668265263)
            ^ (stage as u32).wrapping_mul(2246822519);
        h = (h ^ (h >> 13)).wrapping_mul(1274126177);
        h ^= h >> 16;
        return (h & 0xffffff) as f32 / 16777216.0;
    }
    // A row's top lies j B + bh / 2 below the box's, a block's middle
    // (i + 1/2) B + bw / 2 right of its left side; the same for columns.
    let at = if order == 0 {
        (j as f32 + clamp((i as f32 + 0.5) * b / bw + 0.5, 0.0, 1.0)) * b / bh + 0.5
    } else {
        (i as f32 + clamp((j as f32 + 0.5) * b / bh + 0.5, 0.0, 1.0)) * b / bw + 0.5
    };
    clamp(at, 0.0, 0.999f32)
}
/// The mean of the block starting at (x0, y0), B pixels on a side, over a
/// grid of up to 8 x 8 of its pixels -- of the part of it within the raster,
/// so a block reaching past the layer's edge does not fade there.
#[inline(always)]
fn build_mean(rows: Pixels, width: i32, height: i32, x0: f32, y0: f32, b: f32) -> [f32; 4] {
    let left = max(x0, 0.0f32);
    let right = min(x0 + b, width as f32);
    let top = max(y0, 0.0f32);
    let bottom = min(y0 + b, height as f32);
    if !(right > left) || !(bottom > top) {
        return [0.0; 4];
    }
    let across = clamp(trunc_i32((right - left).ceil()), 1, 8);
    let down = clamp(trunc_i32((bottom - top).ceil()), 1, 8);
    let step_x = (right - left) / across as f32;
    let step_y = (bottom - top) / down as f32;
    let mut sum = [0.0f32; 4];
    for b in 0..down {
        let py = clamp(trunc_i32((top + (b as f32 + 0.5) * step_y + 0.25).floor()), 0, height - 1);
        // SAFETY: row py of the picture the host handed over; only read here.
        let line = unsafe { rows.floats(py, width as usize * 4) };
        for a in 0..across {
            let px = clamp(trunc_i32((left + (a as f32 + 0.5) * step_x + 0.25).floor()), 0, width - 1) as usize;
            for k in 0..4 {
                sum[k] += line[px * 4 + k];
            }
        }
    }
    let share = 1.0 / (across * down) as f32;
    [sum[0] * share, sum[1] * share, sum[2] * share, sum[3] * share]
}
#[derive(Clone, Copy, Default)]
struct BuildLevel {
    size: f32,
    i0: i32,
    j0: i32,
    cols: i32,
    rows: i32,
}
impl BuildLevel {
    /// The blocks of `size` over the raster's pixels, laid from (ox, oy).
    fn of(size: f32, ox: f32, oy: f32, width: i32, height: i32) -> BuildLevel {
        let mut l = BuildLevel { size, ..BuildLevel::default() };
        if !(size > 1.0) {
            return l;
        }
        l.i0 = trunc_i32(((0.5 - ox) / size).floor());
        l.j0 = trunc_i32(((0.5 - oy) / size).floor());
        l.cols = trunc_i32((((width - 1) as f32 + 0.5 - ox) / size).floor()) - l.i0 + 1;
        l.rows = trunc_i32((((height - 1) as f32 + 0.5 - oy) / size).floor()) - l.j0 + 1;
        l
    }
    fn count(&self) -> usize {
        if self.cols > 0 && self.rows > 0 {
            self.cols as usize * self.rows as usize * 4
        } else {
            0
        }
    }
    /// The block (i, j)'s mean in a table of this level's.
    /// On purpose: the C++ read whatever lay there when a block fell outside the
    /// table; it never does for pixels of the raster, and here it reads clear.
    fn mean(&self, table: &[f32], i: i32, j: i32) -> [f32; 4] {
        let (c, r) = (i.wrapping_sub(self.i0), j.wrapping_sub(self.j0));
        if c < 0 || r < 0 || c >= self.cols || r >= self.rows {
            return [0.0; 4];
        }
        let at = (r as usize * self.cols as usize + c as usize) * 4;
        [table[at], table[at + 1], table[at + 2], table[at + 3]]
    }
}
unsafe extern "C" fn block_build_process(
    pixels: *mut c_void,
    width: i32,
    height: i32,
    stride: i32,
    v: *const f32,
    n: i32,
    context: *const Context,
) -> i32 {
    let Some((v, context)) = begin(v, n, context) else { return 1 };
    if width <= 0 || height <= 0 || block_build_inert(v.as_ptr(), v.len() as i32) != 0 {
        return 0;
    }
    let s = build_step(v, if context.scale > 0.0 { context.scale as f32 } else { 1.0 });
    if s.whole {
        return 0;
    }
    let b = box_of(&context, width, height);
    let (bw, bh) = (b.w as f32, b.h as f32);
    // The blocks are laid from the box's middle, so Largest Block grows them
    // about it.
    let (ox, oy) = middle_of(&b);
    let order = clamp(lround(value(v, BB_ORDER, 0.0)), 0, 3);
    let seed = trunc_i32(value(v, BB_SEED, 1.0)) as u32;
    let rows = Pixels::new(pixels, stride);
    // Every block's mean at both sizes in play, from the picture as it came,
    // before a pixel is written.
    let fine = BuildLevel::of(s.fine, ox, oy, width, height);
    let coarse = BuildLevel::of(s.coarse, ox, oy, width, height);
    let mut fine_means = Scratch::new(fine.count());
    let mut coarse_means = Scratch::new(coarse.count());
    let measure = |l: &BuildLevel, table: &mut Scratch| {
        if l.count() == 0 {
            return;
        }
        let out = Shared32(table.as_mut_ptr());
        for_rows(&context, l.rows, #[inline(always)] |begin, end| {
            for r in begin..end {
                for c in 0..l.cols {
                    let mean = build_mean(rows, width, height, ox + (l.i0 + c) as f32 * l.size, oy + (l.j0 + r) as f32 * l.size, l.size);
                    // SAFETY: entry (r, c) of the table, this worker's row alone.
                    unsafe { std::ptr::copy_nonoverlapping(mean.as_ptr(), out.at((r as usize * l.cols as usize + c as usize) * 4), 4) };
                }
            }
        });
    };
    measure(&fine, &mut fine_means);
    measure(&coarse, &mut coarse_means);
    let (fine_table, coarse_table) = (fine_means.as_slice(), coarse_means.as_slice());
    let w = width as usize;
    for_rows(&context, height, #[inline(always)] |begin, end| {
        for y in begin..end {
            // SAFETY: row y of the picture, this worker's alone.
            let p = unsafe { rows.floats(y, w * 4) };
            let fy = y as f32 + 0.5 - oy;
            let j = trunc_i32((fy / s.fine).floor());
            for (x, o) in (0..width).zip(p.chunks_exact_mut(4)) {
                let fx = x as f32 + 0.5 - ox;
                let i = trunc_i32((fx / s.fine).floor());
                let mean;
                if build_arrival(order, i, j, s.fine, bw, bh, seed, s.stage) < s.into {
                    if !(s.fine > 1.0) {
                        continue; // the layer as it is
                    }
                    mean = fine.mean(fine_table, i, j);
                } else if !(s.coarse > 0.0) {
                    o.fill(0.0);
                    continue;
                } else {
                    if !(s.coarse > 1.0) {
                        continue;
                    }
                    let ci = trunc_i32((fx / s.coarse).floor());
                    let cj = trunc_i32((fy / s.coarse).floor());
                    mean = coarse.mean(coarse_table, ci, cj);
                }
                o.copy_from_slice(&mean);
            }
        }
    });
    0
}
const BLOCK_BUILD_SHADER: &str = concat!(
    transition_glsl!(),
    r#"
vec4 bbMean(vec2 start, float B, vec2 s) {
  vec2 lo = max(start, vec2(0.)), hi = min(start + B, s);
  if (!(hi.x > lo.x) || !(hi.y > lo.y)) return vec4(0.);
  int across = clamp(int(ceil(hi.x - lo.x)), 1, 8), down = clamp(int(ceil(hi.y - lo.y)), 1, 8);
  float stepX = (hi.x - lo.x) / float(across), stepY = (hi.y - lo.y) / float(down);
  vec4 sum = vec4(0.);
  for (int b = 0; b < down; ++b) {
    int py = clamp(int(floor(lo.y + (float(b) + .5) * stepY + .25)), 0, int(s.y) - 1);
    for (int a = 0; a < across; ++a) {
      int px = clamp(int(floor(lo.x + (float(a) + .5) * stepX + .25)), 0, int(s.x) - 1);
      vec4 t = wavyPixel(ivec2(px, py));
      sum += vec4(t.rgb * t.a, t.a);
    }
  }
  return sum * (1. / float(across * down));
}
float bbArrival(int i, int j, float B, vec4 b, int stage) {
  if (param_order == 3) return .5;
  if (param_order == 2) {
    uint h = uint(int(param_seed)) * 2654435761u ^ uint(i) * 374761393u ^ uint(j) * 668265263u ^ uint(stage) * 2246822519u;
    h = (h ^ (h >> 13u)) * 1274126177u;
    h ^= h >> 16u;
    return float(h & 0xffffffu) / 16777216.;
  }
  float at = param_order == 0 ? (float(j) + clamp((float(i) + .5) * B / b.z + .5, 0., 1.)) * B / b.w + .5
                              : (float(i) + clamp((float(j) + .5) * B / b.w + .5, 0., 1.)) * B / b.z + .5;
  return clamp(at, 0., .999);
}
vec4 wavyEffect(vec4 v, vec2 p, vec2 s) {
  float completion = clamp(param_completion, 0., 100.) / 100.;
  if (!(completion > 0.)) return v;
  float largest = clamp(param_largest, 2., 1024.);
  int levels = 0;
  for (float size = largest; size > 1.; size *= .5) ++levels;
  int stages = levels + (param_clear ? 1 : 0);
  float progress = (1. - completion) * float(stages);
  int stage = int(floor(progress));
  if (stage >= stages) return v;
  float into = progress - float(stage);
  int halving = param_clear ? stage - 1 : stage;
  float fine = largest * (wavyScale > 0. ? wavyScale : 1.);
  for (int k = 0; k <= halving; ++k) fine *= .5;
  float coarse = halving >= 0 ? fine * 2. : 0.;
  vec4 b = trBox(s);
  vec2 o = b.xy + b.zw * .5;
  int i = trFloorDiv(p.x - o.x, fine), j = trFloorDiv(p.y - o.y, fine);
  vec4 m;
  if (bbArrival(i, j, fine, b, stage) < into) {
    if (!(fine > 1.)) return v;
    m = bbMean(vec2(o.x + float(i) * fine, o.y + float(j) * fine), fine, s);
  } else {
    if (!(coarse > 0.)) return vec4(0.);
    if (!(coarse > 1.)) return v;
    int ci = trFloorDiv(p.x - o.x, coarse), cj = trFloorDiv(p.y - o.y, coarse);
    m = bbMean(vec2(o.x + float(ci) * coarse, o.y + float(cj) * coarse), coarse, s);
  }
  return m.a > 0. ? vec4(m.rgb / m.a, m.a) : vec4(0.);
}
"#,
    "\0"
);
static BLOCK_BUILD_PARAMETERS: Shared<[Parameter; 5]> = Shared([
    number(c"completion", c"Completion", 0.0, 100.0, 0.0, 0.5, Some(c" %"), None),
    number(c"largest", c"Largest Block", 2.0, 1024.0, 64.0, 1.0, Some(c" px"), None),
    choice(c"order", c"Order", c"Top to Bottom\nLeft to Right\nRandom\nAll at Once", 4, 0),
    toggle(c"clear", c"Start Clear", true, None),
    number(c"seed", c"Seed", 0.0, 9999.0, 1.0, 1.0, None, None),
]);
static BLOCK_BUILD_HELP: Shared<[*const c_char; 5]> = Shared([
    text(concat!(
        "0 leaves the layer whole; going up, it breaks into ever larger blocks and goes. Keyed from 100 down to 0, it builds up ",
        "the way a picture loads\0"
    )),
    c"How large the blocks are at their largest, in layer pixels: each step halves them, down to single pixels".as_ptr(),
    c"The order a step's smaller blocks take over in: row by row, column by column, at random, or all at once".as_ptr(),
    c"On: the largest blocks appear one by one onto nothing before the picture sharpens. Off: it starts as the largest blocks".as_ptr(),
    c"Another number, another random order".as_ptr(),
]);

// ---- Burst Open --------------------------------------------------------------------------
// A round hole opens at Center and the picture is pushed out of its way: what
// stood at the middle is stretched round the hole's rim, the rest crowds
// outward, and far off nothing moves. A pixel u beyond the rim shows what
// stood u * (1 + R / (Spread + u)) from Center -- the middle at the rim, more
// and more of itself further out -- so Spread is how far the push reaches:
// small crowds the picture into a thin ring at the rim, large swells it all.
// What is pushed past the layer's box is cut by it. At Completion 100 the
// hole covers the box.
const BO_COMPLETION: usize = 0;
const BO_CENTRE: usize = 1;
const BO_SPREAD: usize = BO_CENTRE + 2;
const BO_FEATHER: usize = BO_SPREAD + 1;
unsafe extern "C" fn burst_open_inert(v: *const f32, n: i32) -> i32 {
    i32::from(!(clamp(value(values(v, n), BO_COMPLETION, 0.0), 0.0, 100.0) > 0.0))
}
struct BurstLook {
    cx: f32,
    cy: f32,
    radius: f32,
    spread: f32,
    feather: f32,
}
fn burst_look(v: &[f32], b: &Box, scale: f64) -> BurstLook {
    let (bx, by, bw, bh) = (b.x as f32, b.y as f32, b.w as f32, b.h as f32);
    let cx = bx + bw * clamp(value(v, BO_CENTRE, 50.0), -1000.0, 1000.0) / 100.0;
    let cy = by + bh * clamp(value(v, BO_CENTRE + 1, 50.0), -1000.0, 1000.0) / 100.0;
    let spread = max(1.0f32, clamp(value(v, BO_SPREAD, 150.0), 0.0, 10000.0) * scale as f32);
    let feather = max(1.0f32, clamp(value(v, BO_FEATHER, 0.0), 0.0, 1000.0) * scale as f32);
    let mut farthest = 0.0f32;
    let xs = [bx, bx + bw];
    let ys = [by, by + bh];
    for x in xs {
        for y in ys {
            farthest = max(farthest, ((x - cx) * (x - cx) + (y - cy) * (y - cy)).sqrt());
        }
    }
    let radius = clamp(value(v, BO_COMPLETION, 0.0), 0.0, 100.0) / 100.0 * (farthest + feather + 1.0);
    BurstLook { cx, cy, radius, spread, feather }
}
unsafe extern "C" fn burst_open_process(
    pixels: *mut c_void,
    width: i32,
    height: i32,
    stride: i32,
    v: *const f32,
    n: i32,
    context: *const Context,
) -> i32 {
    let Some((v, context)) = begin(v, n, context) else { return 1 };
    if width <= 0 || height <= 0 || burst_open_inert(v.as_ptr(), v.len() as i32) != 0 {
        return 0;
    }
    let k = burst_look(v, &box_of(&context, width, height), if context.scale > 0.0 { context.scale } else { 1.0 });
    let rows = Pixels::new(pixels, stride);
    let across_row = width as usize * 4;
    let mut kept = Scratch::new(across_row * height as usize);
    let copy = Shared32(kept.as_mut_ptr());
    for_rows(&context, height, #[inline(always)] |begin, end| {
        for y in begin..end {
            // SAFETY: row y of the picture and of the copy, this worker's alone.
            unsafe { std::ptr::copy_nonoverlapping(rows.row_ptr(y), copy.at(y as usize * across_row), across_row) };
        }
    });
    let source = kept.as_slice();
    for_rows(&context, height, #[inline(always)] |begin, end| {
        for y in begin..end {
            // SAFETY: row y of the picture, this worker's alone.
            let line = unsafe { rows.floats(y, across_row) };
            let dy = y as f32 + 0.5 - k.cy;
            for (x, o) in (0..width).zip(line.chunks_exact_mut(4)) {
                let dx = x as f32 + 0.5 - k.cx;
                let r = (dx * dx + dy * dy).sqrt();
                let cover = clamp((r - k.radius) / k.feather + 0.5, 0.0, 1.0);
                if !(cover > 0.0) {
                    o.fill(0.0);
                    continue;
                }
                let u = max(0.0f32, r - k.radius);
                let back = u * (1.0 + k.radius / (k.spread + u));
                let f = if r > 0.0 { back / r } else { 0.0 };
                let mut got = [0.0f32; 4];
                sample_clear(source, width, height, k.cx + dx * f, k.cy + dy * f, &mut got);
                for c in 0..4 {
                    o[c] = got[c] * cover;
                }
            }
        }
    });
    0
}
const BURST_OPEN_SHADER: &str = concat!(
    transition_glsl!(),
    r#"
vec4 boTexel(int x, int y) {
  if (x < 0 || y < 0 || x >= int(sourceSize.x) || y >= int(sourceSize.y)) return vec4(0.);
  vec4 t = wavyPixel(ivec2(x, y));
  return vec4(t.rgb * t.a, t.a);
}
vec4 boSample(vec2 at) {
  vec2 q = clamp(at, vec2(-4.), sourceSize + 4.) - .5;
  vec2 f = floor(q);
  ivec2 i = ivec2(f);
  vec2 t = q - f;
  return (boTexel(i.x, i.y) * (1. - t.x) + boTexel(i.x + 1, i.y) * t.x) * (1. - t.y) +
         (boTexel(i.x, i.y + 1) * (1. - t.x) + boTexel(i.x + 1, i.y + 1) * t.x) * t.y;
}
vec4 wavyEffect(vec4 v, vec2 p, vec2 s) {
  float completion = clamp(param_completion, 0., 100.) / 100.;
  if (!(completion > 0.)) return v;
  vec4 b = trBox(s);
  vec2 c = vec2(b.x + b.z * clamp(param_center.x, -1000., 1000.) / 100., b.y + b.w * clamp(param_center.y, -1000., 1000.) / 100.);
  float spread = max(1., clamp(param_spread, 0., 10000.) * wavyScale);
  float feather = max(1., clamp(param_feather, 0., 1000.) * wavyScale);
  float farthest = 0.;
  for (int j = 0; j < 4; ++j) {
    vec2 r = vec2(j == 1 || j == 3 ? b.x + b.z : b.x, j >= 2 ? b.y + b.w : b.y) - c;
    farthest = max(farthest, sqrt(r.x * r.x + r.y * r.y));
  }
  float radius = completion * (farthest + feather + 1.);
  vec2 d = p - c;
  float r = sqrt(d.x * d.x + d.y * d.y);
  float cover = clamp((r - radius) / feather + .5, 0., 1.);
  if (!(cover > 0.)) return vec4(0.);
  float u = max(0., r - radius);
  float back = u * (1. + radius / (spread + u));
  vec4 o = boSample(c + d * (r > 0. ? back / r : 0.)) * cover;
  return o.a > 0. ? vec4(o.rgb / o.a, o.a) : vec4(0.);
}"#,
    "\0"
);
static BURST_OPEN_PARAMETERS: Shared<[Parameter; 4]> = Shared([
    number(c"completion", c"Completion", 0.0, 100.0, 0.0, 0.1, Some(c" %"), None),
    point(c"center", c"Center", 50.0, 50.0, None),
    number(c"spread", c"Spread", 0.0, 10000.0, 150.0, 1.0, Some(c" px"), None),
    number(c"feather", c"Feather", 0.0, 1000.0, 0.0, 0.5, Some(c" px"), None),
]);
static BURST_OPEN_HELP: Shared<[*const c_char; 4]> = Shared([
    c"How far the hole has opened: key it from 0 to 100 to burst the layer away".as_ptr(),
    c"Where the hole opens".as_ptr(),
    c"How far out the push reaches: small crowds the picture into a thin ring round the hole, large swells it all outward".as_ptr(),
    c"How soft the hole's rim is".as_ptr(),
]);

// ---- Slat Sweep --------------------------------------------------------------------------
// The layer cut into slats running along Direction, each swept away from its
// near end, one after another: Stagger holds each slat back behind the one
// before by that share of a slat's thickness, so the fronts make a staircase
// -- 0 sweeps them all as one. Slant tilts each slat's front, and Alternate
// sweeps every other slat from its far end. Only coverage changes.
const SS_COMPLETION: usize = 0;
const SS_DIRECTION: usize = 1;
const SS_THICKNESS: usize = 2;
const SS_STAGGER: usize = 3;
const SS_SLANT: usize = 4;
const SS_ALTERNATE: usize = 5;
const SS_FEATHER: usize = 6;
unsafe extern "C" fn slat_sweep_inert(v: *const f32, n: i32) -> i32 {
    i32::from(!(clamp(value(values(v, n), SS_COMPLETION, 0.0), 0.0, 100.0) > 0.0))
}
struct SlatLook {
    dx: f32,
    dy: f32,
    along_min: f32,
    length: f32,
    across_min: f32,
    thickness: f32,
    delay: f32,
    tilt: f32,
    edge: f32,
    feather: f32,
    total: f32,
    slats: i32,
    alternate: bool,
}
fn slat_look(v: &[f32], b: &Box, scale: f64) -> SlatLook {
    let turns = f64::from(value(v, SS_DIRECTION, 0.0)) / 360.0;
    let angle = (turns - turns.floor()) * 6.283185307179586;
    let dx = angle.cos() as f32;
    let dy = angle.sin() as f32;
    let (mut lo, mut hi, mut across_lo, mut across_hi) = (3.0e38f32, -3.0e38f32, 3.0e38f32, -3.0e38f32);
    let xs = [b.x as f32, (b.x + b.w) as f32];
    let ys = [b.y as f32, (b.y + b.h) as f32];
    for x in xs {
        for y in ys {
            let along = x * dx + y * dy;
            let across = y * dx - x * dy;
            lo = min(lo, along);
            hi = max(hi, along);
            across_lo = min(across_lo, across);
            across_hi = max(across_hi, across);
        }
    }
    let length = hi - lo;
    let thickness = max(2.0f32, clamp(value(v, SS_THICKNESS, 40.0), 1.0, 4000.0) * scale as f32);
    // (A last slat thinner than a thousandth of the others is the last place
    // of a division, no slat: over a layer ten slats across to the pixel the
    // card and the processor would count ten and eleven, and one's sweep stand
    // a slat's delay away from the other's.)
    let slats = max(1, trunc_i32(((across_hi - across_lo) / thickness - 1.0 / 1024.0).ceil()));
    let delay = clamp(value(v, SS_STAGGER, 100.0), 0.0, 1000.0) / 100.0 * thickness;
    let tilt = (f64::from(clamp(value(v, SS_SLANT, 0.0), -80.0, 80.0)) * 0.017453292519943295).tan() as f32;
    let edge = thickness * tilt.abs() * 0.5;
    let feather = max(1.0f32, clamp(value(v, SS_FEATHER, 0.0), 0.0, 4000.0) * scale as f32);
    let alternate = value(v, SS_ALTERNATE, 0.0) > 0.5;
    let total = clamp(value(v, SS_COMPLETION, 0.0), 0.0, 100.0) / 100.0 * (length + 2.0 * edge + 2.0 * feather + (slats - 1) as f32 * delay);
    SlatLook { dx, dy, along_min: lo, length, across_min: across_lo, thickness, delay, tilt, edge, feather, total, slats, alternate }
}
unsafe extern "C" fn slat_sweep_process(
    pixels: *mut c_void,
    width: i32,
    height: i32,
    stride: i32,
    v: *const f32,
    n: i32,
    context: *const Context,
) -> i32 {
    let Some((v, context)) = begin(v, n, context) else { return 1 };
    if width <= 0 || height <= 0 || slat_sweep_inert(v.as_ptr(), v.len() as i32) != 0 {
        return 0;
    }
    let k = slat_look(v, &box_of(&context, width, height), if context.scale > 0.0 { context.scale } else { 1.0 });
    let place = raster_place(&context, width, height);
    let rows = Pixels::new(pixels, stride);
    let w = width as usize;
    for_rows(&context, height, #[inline(always)] |begin, end| {
        for y in begin..end {
            // SAFETY: row y of the picture the host handed over, this worker's alone.
            let line = unsafe { rows.floats(y, w * 4) };
            let py = (place.y + y) as f32 + 0.5;
            for (x, o) in (0..width).zip(line.chunks_exact_mut(4)) {
                if !(o[3] > 0.0) {
                    continue;
                }
                let px = (place.x + x) as f32 + 0.5;
                let mut along = px * k.dx + py * k.dy - k.along_min;
                let across = py * k.dx - px * k.dy - k.across_min;
                let slat = clamp(trunc_i32((snapped(across) / k.thickness).floor()), 0, k.slats - 1);
                let inside = across - slat as f32 * k.thickness;
                if k.alternate && (slat & 1) != 0 {
                    along = k.length - along;
                }
                let front = k.total - k.edge - k.feather - slat as f32 * k.delay;
                let q = along + (inside - k.thickness * 0.5) * k.tilt;
                o[3] *= smooth(clamp((q - front) / k.feather + 0.5, 0.0, 1.0));
            }
        }
    });
    0
}
const SLAT_SWEEP_SHADER: &str = concat!(
    transition_glsl!(),
    r#"
vec4 wavyEffect(vec4 v, vec2 p, vec2 s) {
  float completion = clamp(param_completion, 0., 100.) / 100.;
  if (!(completion > 0.) || !(v.a > 0.)) return v;
  vec4 b = trBox(s);
  float turns = param_direction / 360.;
  turns -= floor(turns);
  vec2 d = vec2(cos(turns * 6.28318531), sin(turns * 6.28318531));
  float lo = 3.0e38, hi = -3.0e38, acrossLo = 3.0e38, acrossHi = -3.0e38;
  for (int j = 0; j < 4; ++j) {
    vec2 corner = vec2(j == 1 || j == 3 ? b.x + b.z : b.x, j >= 2 ? b.y + b.w : b.y);
    float along = corner.x * d.x + corner.y * d.y, across = corner.y * d.x - corner.x * d.y;
    lo = min(lo, along);
    hi = max(hi, along);
    acrossLo = min(acrossLo, across);
    acrossHi = max(acrossHi, across);
  }
  float len = hi - lo;
  float thickness = max(2., clamp(param_thickness, 1., 4000.) * wavyScale);
  int slats = max(1, int(ceil((acrossHi - acrossLo) / thickness - 1. / 1024.)));
  float delay = clamp(param_stagger, 0., 1000.) / 100. * thickness;
  float tilt = tan(clamp(param_slant, -80., 80.) * .017453292519943295);
  float edge = thickness * abs(tilt) * .5;
  float feather = max(1., clamp(param_feather, 0., 4000.) * wavyScale);
  float total = completion * (len + 2. * edge + 2. * feather + float(slats - 1) * delay);
  float along = p.x * d.x + p.y * d.y - lo;
  float across = p.y * d.x - p.x * d.y - acrossLo;
  int slat = clamp(trFloorDiv(trSnap(across), thickness), 0, slats - 1);
  float inside = across - float(slat) * thickness;
  if (param_alternate && (slat & 1) == 1) along = len - along;
  float front = total - edge - feather - float(slat) * delay;
  float q = along + (inside - thickness * .5) * tilt;
  return vec4(v.rgb, v.a * trSmooth(clamp((q - front) / feather + .5, 0., 1.)));
}"#,
    "\0"
);
static SLAT_SWEEP_PARAMETERS: Shared<[Parameter; 7]> = Shared([
    number(c"completion", c"Completion", 0.0, 100.0, 0.0, 0.1, Some(c" %"), None),
    angle(c"direction", c"Direction", 0.0, None),
    number(c"thickness", c"Slat Thickness", 1.0, 4000.0, 40.0, 1.0, Some(c" px"), None),
    number(c"stagger", c"Stagger", 0.0, 1000.0, 100.0, 1.0, Some(c" %"), None),
    number(c"slant", c"Slant", -80.0, 80.0, 0.0, 1.0, Some(c"\xc2\xb0"), None),
    toggle(c"alternate", c"Alternate", false, None),
    number(c"feather", c"Feather", 0.0, 4000.0, 0.0, 0.5, Some(c" px"), None),
]);
static SLAT_SWEEP_HELP: Shared<[*const c_char; 7]> = Shared([
    c"0 leaves the layer whole, 100 sweeps it all away".as_ptr(),
    c"Which way the slats are swept: 0 to the right, 90 down".as_ptr(),
    c"How thick one slat is, in layer pixels".as_ptr(),
    text(concat!(
        "How far each slat starts behind the one before, as a share of a slat's thickness: 0 sweeps them all as one, ",
        "100 makes a staircase\0"
    )),
    c"Tilts each slat's front".as_ptr(),
    c"Sweeps every other slat from its far end".as_ptr(),
    c"How soft each front is".as_ptr(),
]);

const fn effect(
    id: &'static std::ffi::CStr,
    parameters: &'static [Parameter],
    process: wavy_sdk::Process,
    inert: wavy_sdk::Inert,
    shader: &'static str,
    help: *const *const c_char,
) -> Effect {
    let mut e = Effect::new(id, id, c"Transition", 4, WFX_PER_PIXEL, parameters);
    e.process = Some(process);
    e.inert = Some(inert);
    e.shader = text(shader);
    e.flags |= wavy_sdk::WFX_CARD;
    e.help = help;
    e
}

static EFFECTS: Shared<[Effect; 18]> = Shared(wavy_sdk::going_by_the_box([
    effect(c"Linear Wipe", &LINEAR_PARAMETERS.0, linear_process, linear_inert, LINEAR_SHADER, null()).at_any_size().halves(),
    effect(c"Radial Wipe", &RADIAL_PARAMETERS.0, radial_process, radial_inert, RADIAL_SHADER, null()).at_any_size().halves(),
    effect(c"Iris Wipe", &IRIS_PARAMETERS.0, iris_process, iris_inert, IRIS_SHADER, IRIS_HELP.0.as_ptr()).at_any_size().halves(),
    effect(c"Venetian Blinds", &BLINDS_PARAMETERS.0, blinds_process, blinds_inert, BLINDS_SHADER, BLINDS_HELP.0.as_ptr()).at_any_size().halves(),
    effect(c"Block Dissolve", &DISSOLVE_PARAMETERS.0, dissolve_process, dissolve_inert, DISSOLVE_SHADER, DISSOLVE_HELP.0.as_ptr()).halves(),
    Effect {
        control_state: Some(luma_controls),
        ..effect(c"Luma Wipe", &LUMA_PARAMETERS.0, luma_process, luma_inert, LUMA_SHADER, LUMA_HELP.0.as_ptr()).at_any_size()
    },
    Effect {
        process: Some(peel_process),
        inert: Some(peel_inert),
        reach: Some(peel_reach),
        reach_with_data: Some(peel_reach_with_data),
        help: PEEL_HELP.0.as_ptr(),
        control_state: Some(peel_controls),
        ..Effect::new(c"Page Peel", c"Page Peel", c"Transition", 4, WFX_WHOLE_LAYER | WFX_PREMULTIPLIED, &PEEL_PARAMETERS.0)
    },
    Effect {
        process: Some(card_process),
        inert: Some(card_inert),
        reach_with_data: Some(card_reach_with_data),
        help: CARD_HELP.0.as_ptr(),
        control_state: Some(card_controls),
        ..Effect::new(c"Card Flip", c"Card Flip", c"Transition", 4, WFX_WHOLE_LAYER | WFX_PREMULTIPLIED, &CARD_PARAMETERS.0)
    },
    Effect {
        process: Some(wave_process),
        inert: Some(wave_inert),
        varies: Some(wave_varies),
        reach_with_data: Some(wave_reach_with_data),
        help: WAVE_HELP.0.as_ptr(),
        control_state: Some(wave_controls),
        ..Effect::new(
            c"cardWave",
            c"Card Wave",
            c"Simulation",
            4,
            WFX_WHOLE_LAYER | WFX_PREMULTIPLIED | WFX_MOVES_ALONE | WFX_SEES_LAYERS | WFX_HEARS_SOUND,
            &WAVE_PARAMETERS.0,
        )
    },
    Effect {
        control_state: Some(shape_wipe_controls),
        ..effect(c"Shape Wipe", &SHAPE_WIPE_PARAMETERS.0, shape_wipe_process, shape_wipe_inert, SHAPE_WIPE_SHADER, SHAPE_WIPE_HELP.0.as_ptr()).at_any_size().halves()
    },
    Effect {
        flags: WFX_PER_PIXEL | WFX_MOVES_ALONE | wavy_sdk::WFX_CARD | wavy_sdk::WFX_HALVES,
        varies: Some(burn_varies),
        control_state: Some(burn_controls),
        ..effect(c"Burn Away", &BURN_PARAMETERS.0, burn_process, burn_inert, BURN_SHADER, BURN_HELP.0.as_ptr())
    },
    Effect {
        process: Some(twist_process),
        inert: Some(twist_inert),
        shader: text(TWIST_SHADER),
        help: TWIST_HELP.0.as_ptr(),
        control_state: Some(twist_controls),
        reads_beneath: Some(twist_reads_beneath),
        ..Effect::new(c"Twister", c"Twister", c"Transition", 4, WFX_WHOLE_LAYER | WFX_PREMULTIPLIED | wavy_sdk::WFX_CARD, &TWIST_PARAMETERS.0).halves()
    },
    effect(c"Light Wipe", &LIGHT_WIPE_PARAMETERS.0, light_wipe_process, light_wipe_inert, LIGHT_WIPE_SHADER, LIGHT_WIPE_HELP.0.as_ptr()).at_any_size().halves(),
    Effect {
        process: Some(split_open_process),
        inert: Some(split_open_inert),
        shader: text(SPLIT_OPEN_SHADER),
        help: SPLIT_OPEN_HELP.0.as_ptr(),
        control_state: Some(split_open_controls),
        ..Effect::new(c"Split Open", c"Split Open", c"Transition", 4, WFX_WHOLE_LAYER | WFX_PREMULTIPLIED | wavy_sdk::WFX_CARD, &SPLIT_OPEN_PARAMETERS.0).halves()
    },
    Effect {
        control_state: Some(grid_wipe_controls),
        ..effect(c"Grid Wipe", &GRID_WIPE_PARAMETERS.0, grid_wipe_process, grid_wipe_inert, GRID_WIPE_SHADER, GRID_WIPE_HELP.0.as_ptr()).at_any_size().halves()
    },
    Effect {
        process: Some(block_build_process),
        inert: Some(block_build_inert),
        shader: text(BLOCK_BUILD_SHADER),
        help: BLOCK_BUILD_HELP.0.as_ptr(),
        control_state: Some(block_build_controls),
        reads: Some(block_build_reads),
        ..Effect::new(c"Block Build", c"Block Build", c"Transition", 4, WFX_WHOLE_LAYER | WFX_PREMULTIPLIED, &BLOCK_BUILD_PARAMETERS.0)
    },
    Effect {
        process: Some(burst_open_process),
        inert: Some(burst_open_inert),
        shader: text(BURST_OPEN_SHADER),
        help: BURST_OPEN_HELP.0.as_ptr(),
        ..Effect::new(c"Burst Open", c"Burst Open", c"Transition", 4, WFX_WHOLE_LAYER | WFX_PREMULTIPLIED | wavy_sdk::WFX_CARD, &BURST_OPEN_PARAMETERS.0).halves()
    },
    effect(c"Slat Sweep", &SLAT_SWEEP_PARAMETERS.0, slat_sweep_process, slat_sweep_inert, SLAT_SWEEP_SHADER, SLAT_SWEEP_HELP.0.as_ptr()).at_any_size().halves(),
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
    fn half_a_linear_wipe_takes_half_the_layer() {
        let (w, h) = (40, 10);
        let mut picture = vec![1.0f32; w * h * 4];
        let values = [50.0f32, 0.0, 0.0]; // 0 degrees: across, left to right
        let ok = unsafe {
            linear_process(picture.as_mut_ptr().cast(), w as i32, h as i32, (w * 16) as i32, values.as_ptr(), 3, &context())
        };
        assert_eq!(ok, 0);
        let alpha = |x: usize| picture[(5 * w + x) * 4 + 3];
        assert_eq!(alpha(2), 0.0);
        assert_eq!(alpha(37), 1.0);
        assert_eq!(wfxEffectCount(), 18);
        assert!(wfxEffectAt(18).is_null());
        let iris = unsafe { &*wfxEffectAt(2) };
        assert_eq!(unsafe { std::ffi::CStr::from_ptr(iris.id) }, c"Iris Wipe");
        assert_eq!(iris.parameter_count, 7);
    }

    #[test]
    fn eight_bits_is_not_its_depth() {
        let mut c = context();
        c.depth = 8;
        let mut picture = [0u8; 16];
        assert_eq!(unsafe { dissolve_process(picture.as_mut_ptr().cast(), 1, 1, 16, null(), 0, &c) }, 1);
        assert_eq!(unsafe { dissolve_process(picture.as_mut_ptr().cast(), 1, 1, 16, null(), 0, null()) }, 1);
    }

    /// What `run` leaves of a `w` x `h` picture of one opaque colour, the
    /// layer's box at `layer` (x, y, width, height) in it.
    fn drawn(run: wavy_sdk::Process, values: &[f32], w: i32, h: i32, layer: [f64; 4]) -> Vec<f32> {
        let mut c = context();
        (c.box_x, c.box_y, c.box_width, c.box_height) = (layer[0], layer[1], layer[2], layer[3]);
        let mut picture: Vec<f32> = [0.6f32, 0.5, 0.4, 1.0].iter().copied().cycle().take((w * h * 4) as usize).collect();
        let said = unsafe { run(picture.as_mut_ptr().cast(), w, h, w * 16, values.as_ptr(), values.len() as i32, &c) };
        assert_eq!(said, 0);
        picture
    }

    /// The patterns lie on the layer, not on its raster: the same layer in a
    /// raster with more room before it (a wider glow beside it, the frame
    /// clipping it elsewhere) is drawn the same, bit for bit.
    #[test]
    fn patterns_stay_on_the_layer_whatever_its_raster() {
        let cases: [(&str, wavy_sdk::Process, &[f32]); 6] = [
            // Completion 50, Direction 30, Width 10 px, Feather 2 px.
            ("Venetian Blinds", blinds_process, &[50.0, 30.0, 10.0, 2.0]),
            // Completion 50, blocks 6 x 4 px, Softness 10, Seed 3.
            ("Block Dissolve", dissolve_process, &[50.0, 6.0, 4.0, 10.0, 3.0]),
            // Completion 50, Softness 10, by Noise, Noise Size 12 px, Detail 3,
            // Seed 2, a glowing edge.
            ("Luma Wipe", luma_process, &[50.0, 10.0, 1.0, 0.0, 12.0, 3.0, 2.0, 10.0, 1.0, 0.55, 0.15, 1.0]),
            // Completion 50, from a point at the middle, Roughness 50, Noise
            // Size 12 px, embers 3 px, char 5 px, Flicker 30.
            (
                "Burn Away",
                burn_process,
                &[50.0, 0.0, 50.0, 50.0, 0.0, 50.0, 12.0, 3.0, 5.0, 85.0, 1.0, 0.95, 0.6, 1.0, 1.0, 0.35, 0.05, 1.0, 100.0, 30.0, 1.0],
            ),
            // Completion 50, Grid 8 px, circles at random, Stagger 70, holes,
            // Grid Angle 20, Softness 1 px, Seed 5.
            ("Grid Wipe", grid_wipe_process, &[50.0, 8.0, 2.0, 4.0, 70.0, 0.0, 20.0, 1.0, 0.0, 5.0]),
            // Completion 95: blocks of 8 px coming in at random onto nothing.
            ("Block Build", block_build_process, &[95.0, 8.0, 2.0, 1.0, 3.0]),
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
            let mut kept = Vec::new();
            for y in 0..30 {
                for x in 0..40 {
                    let pa = &a[(((y + 8) * wa + x + 8) * 4) as usize..][..4];
                    let pb = &b[(((y + 15) * wb + x + 15) * 4) as usize..][..4];
                    for k in 0..4 {
                        assert_eq!(pa[k].to_bits(), pb[k].to_bits(), "{name} at ({x}, {y})");
                    }
                    kept.push(pa[3]);
                }
            }
            // And a pattern is drawn: some of the layer kept, some taken away.
            assert!(kept.iter().any(|&a| a > 0.5) && kept.iter().any(|&a| a < 0.5), "{name} draws a pattern");
        }
    }

    /// A size grows the pattern out of the layer's middle, as After Effects'
    /// does: what lies (dx, dy) from the middle at one size lies twice as far
    /// at twice the size. The box is 41 x 31, its middle a pixel's middle.
    #[test]
    fn patterns_grow_from_the_layers_middle() {
        let hot_and_embers = [1.0, 0.95, 0.6, 1.0, 1.0, 0.35, 0.05, 1.0];
        let burn = |noise: f32, embers: f32, char: f32| {
            // Completion 50, Holes Everywhere (all noise), Flicker 30.
            let mut v = vec![50.0, 2.0, 50.0, 50.0, 0.0, 50.0, noise, embers, char, 85.0];
            v.extend_from_slice(&hot_and_embers);
            v.extend_from_slice(&[100.0, 30.0, 1.0]);
            v
        };
        let (burn_small, burn_large) = (burn(16.0, 7.0, 15.0), burn(32.0, 14.0, 30.0));
        // Each: the values at one size and at twice it, and how many of each
        // pixel's floats are held to the other's -- Burn Away smooths its
        // burnt edge over a pixel whatever its size: its colour alone.
        let cases: [(&str, wavy_sdk::Process, &[f32], &[f32], usize); 6] = [
            // Direction 0, Width 10 and 20 px, Feather 3 and 6 px.
            ("Venetian Blinds", blinds_process, &[50.0, 0.0, 10.0, 3.0], &[50.0, 0.0, 20.0, 6.0], 4),
            // Blocks 4 and 8 px.
            ("Block Dissolve", dissolve_process, &[50.0, 4.0, 4.0, 10.0, 3.0], &[50.0, 8.0, 8.0, 10.0, 3.0], 4),
            // Noise Size 6 and 12 px.
            (
                "Luma Wipe",
                luma_process,
                &[50.0, 10.0, 1.0, 0.0, 6.0, 3.0, 2.0, 10.0, 1.0, 0.55, 0.15, 1.0],
                &[50.0, 10.0, 1.0, 0.0, 12.0, 3.0, 2.0, 10.0, 1.0, 0.55, 0.15, 1.0],
                4,
            ),
            // Noise Size 16 and 32 px, the embers and char twice as wide.
            ("Burn Away", burn_process, &burn_small, &burn_large, 3),
            // Grid 8 and 16 px, squares all at once (Stagger 0), Softness 2
            // and 4 px.
            ("Grid Wipe", grid_wipe_process, &[50.0, 8.0, 0.0, 4.0, 0.0, 0.0, 0.0, 2.0, 0.0, 5.0], &[50.0, 16.0, 0.0, 4.0, 0.0, 0.0, 0.0, 4.0, 0.0, 5.0], 4),
            // Largest Block 8 and 16 px at random onto nothing, each at the
            // same share, 0.625, of its first step.
            ("Block Build", block_build_process, &[84.375, 8.0, 2.0, 1.0, 3.0], &[87.5, 16.0, 2.0, 1.0, 3.0], 4),
        ];
        // The box 16 pixels in from the raster's edges, room for the largest
        // blocks round it; its middle at (36.5, 31.5).
        let (w, h) = (73, 63);
        let layer = [16.0, 16.0, 41.0, 31.0];
        for (name, run, small, large, floats) in cases {
            let (a, b) = (drawn(run, small, w, h, layer), drawn(run, large, w, h, layer));
            let mut seen = Vec::new();
            for dy in -7..=7 {
                for dx in -10..=10 {
                    let pa = &a[(((31 + dy) * w + 36 + dx) * 4) as usize..][..floats];
                    let pb = &b[(((31 + 2 * dy) * w + 36 + 2 * dx) * 4) as usize..][..floats];
                    for k in 0..floats {
                        assert_eq!(pa[k].to_bits(), pb[k].to_bits(), "{name}: ({dx}, {dy}) from the middle, and twice that at twice the size");
                    }
                    seen.push(pa[floats - 1]);
                }
            }
            assert!(seen.iter().any(|&v| v != seen[0]), "{name} draws a pattern");
        }
    }
}
