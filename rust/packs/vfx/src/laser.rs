// ---- Laser Beam --------------------------------------------------------------------
// A straight beam from Start to End: a bright tapering core inside a coloured
// glow, its ends rounded. Length is how much of the way it fills, Time where
// it is on its way; Flicker wavers its brightness.
use super::*;
use wavy_sdk::{toggle, point};

const LS_START: usize = 0;
const LS_END: usize = 2;
const LS_LENGTH: usize = 4;
const LS_TIME: usize = 5;
const LS_START_THICKNESS: usize = 6;
const LS_END_THICKNESS: usize = 7;
const LS_SOFTNESS: usize = 8;
const LS_CORE: usize = 9;
const LS_GLOW_COLOUR: usize = LS_CORE + 4;
const LS_GLOW_SIZE: usize = LS_GLOW_COLOUR + 4;
const LS_GLOW: usize = 18;
const LS_FLICKER: usize = 19;
const LS_FLICKER_SPEED: usize = 20;
const LS_SEED: usize = 21;
const LS_ALONE: usize = 22;

pub(crate) unsafe extern "C" fn laser_inert(v: *const f32, n: i32) -> i32 {
    let v = values(v, n);
    let glow_strength = clamp(divided(v, LS_GLOW, 100.0, 100.0), 0.0, 3.0);
    let core = clamp(value(v, LS_CORE + 3, 1.0), 0.0, 1.0);
    let halo = clamp(value(v, LS_GLOW_COLOUR + 3, 1.0), 0.0, 1.0);
    i32::from(core <= 0.0 && (halo <= 0.0 || glow_strength <= 0.0) && value(v, LS_ALONE, 0.0) < 0.5)
}
pub(crate) unsafe extern "C" fn laser_varies(v: *const f32, n: i32) -> i32 {
    let v = values(v, n);
    i32::from(value(v, LS_FLICKER, 0.0) > 0.0 && value(v, LS_FLICKER_SPEED, 24.0) > 0.0)
}
pub(crate) unsafe extern "C" fn laser_reach(v: *const f32, n: i32, _scale: f64) -> f64 {
    let v = values(v, n);
    let glow = clamp(f64::from(value(v, LS_GLOW_SIZE, 30.0)), 0.0, 1000.0);
    let thickness = max(
        clamp(f64::from(value(v, LS_START_THICKNESS, 6.0)), 0.0, 1000.0),
        clamp(f64::from(value(v, LS_END_THICKNESS, 6.0)), 0.0, 1000.0),
    );
    ((glow * 1.6 + thickness + 2.0) / 8.0).ceil() * 8.0
}
pub(crate) unsafe extern "C" fn laser_process(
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
    let place = raster_place(&context, width, height);
    let area = box_of(&context, width, height);
    let scale = scale_of(&context);
    let at = |index: usize, dx: f32, dy: f32| Point {
        x: area.x + f64::from(value(v, index, dx)) / 100.0 * area.w,
        y: area.y + f64::from(value(v, index + 1, dy)) / 100.0 * area.h,
    };
    let (a, b) = (at(LS_START, 20.0, 50.0), at(LS_END, 80.0, 50.0));
    let length = f64::from(clamp(divided(v, LS_LENGTH, 100.0, 100.0), 0.0, 1.0));
    let time = f64::from(clamp(divided(v, LS_TIME, 50.0, 100.0), 0.0, 1.0));
    let head = min(1.0, time * (1.0 + length));
    let tail = max(0.0, time * (1.0 + length) - length);
    let t0 = clamp(f64::from(value(v, LS_START_THICKNESS, 6.0)), 0.0, 1000.0) * scale;
    let t1 = clamp(f64::from(value(v, LS_END_THICKNESS, 6.0)), 0.0, 1000.0) * scale;
    let softness = f64::from(clamp(divided(v, LS_SOFTNESS, 30.0, 100.0), 0.0, 1.0));
    let core_colour = colour_at(v, LS_CORE, Colour { r: 1.0, g: 1.0, b: 1.0, a: 1.0 });
    let glow_colour = colour_at(v, LS_GLOW_COLOUR, Colour { r: 1.0, g: 0.2, b: 0.3, a: 1.0 });
    let glow_size = clamp(f64::from(value(v, LS_GLOW_SIZE, 30.0)), 0.0, 1000.0) * scale;
    let glow_strength = clamp(divided(v, LS_GLOW, 100.0, 100.0), 0.0, 3.0);
    let alone = value(v, LS_ALONE, 0.0) >= 0.5;
    // Its brightness now: a smooth waver between random levels.
    let mut intensity = 1.0f32;
    let flicker = f64::from(clamp(divided(v, LS_FLICKER, 0.0, 100.0), 0.0, 1.0));
    let speed = clamp(f64::from(value(v, LS_FLICKER_SPEED, 24.0)), 0.0, 240.0);
    if flicker > 0.0 && speed > 0.0 {
        let seed = scramble((max(0, whole(v, LS_SEED, 1)) as u32).wrapping_mul(7919).wrapping_add(3));
        let beat = context.seconds * speed;
        let step = beat.floor();
        let part = beat - step;
        let k = ((step as i64) & 0x7fffffff) as u32;
        let s = part * part * (3.0 - 2.0 * part);
        let level = f64::from(hashed(seed, k, 1)) * (1.0 - s) + f64::from(hashed(seed, k.wrapping_add(1), 1)) * s;
        intensity = (1.0 - flicker * level) as f32;
    }
    let (dx, dy) = (b.x - a.x, b.y - a.y);
    let span = dx * dx + dy * dy;
    let shown = head > tail;
    // What it lights at all: the beam's part with its glow round it.
    let margin = glow_size * 1.6 + max(t0, t1) * 0.5 + 2.0;
    let from = Point { x: a.x + dx * tail, y: a.y + dy * tail };
    let to = Point { x: a.x + dx * head, y: a.y + dy * head };
    let x0 = max(0, trunc_f64_i32((min(from.x, to.x) - margin - f64::from(place.x)).floor()));
    let x1 = min(width - 1, trunc_f64_i32((max(from.x, to.x) + margin - f64::from(place.x)).ceil()));
    let y0 = max(0, trunc_f64_i32((min(from.y, to.y) - margin - f64::from(place.y)).floor()));
    let y1 = min(height - 1, trunc_f64_i32((max(from.y, to.y) + margin - f64::from(place.y)).ceil()));
    let glow_inverse = if glow_size > 0.0 { (2.0 / (glow_size * glow_size)) as f32 } else { 0.0 };
    let rows = Pixels::new(pixels, stride);
    each_row(rows, width, height, &context, #[inline(always)] |y, d| {
        let in_rows = shown && y >= y0 && y <= y1;
        for (x, o) in d.chunks_exact_mut(4).enumerate() {
            let x = x as i32;
            let (mut core_a, mut glow_a) = (0.0f32, 0.0f32);
            if in_rows && x >= x0 && x <= x1 {
                // The nearest point of the beam's part, and how far.
                let px = f64::from(place.x + x) + 0.5;
                let py = f64::from(place.y + y) + 0.5;
                let along = if span > 0.0 { clamp(((px - a.x) * dx + (py - a.y) * dy) / span, tail, head) } else { tail };
                let ex = px - (a.x + dx * along);
                let ey = py - (a.y + dy * along);
                let distance = (ex * ex + ey * ey).sqrt();
                // The core: as wide as the beam is there; thinner than a
                // pixel, it dims instead of thinning further.
                let w = t0 + (t1 - t0) * along;
                let half = max(w, 1.0) * 0.5;
                let edge = max(1.0, 2.0 * half * softness);
                let mut c = clamp((half - distance) / edge + 0.5, 0.0, 1.0);
                c = c * c * (3.0 - 2.0 * c) * min(1.0, w);
                core_a = clamp(c as f32 * intensity, 0.0, 1.0) * core_colour.a;
                if glow_inverse > 0.0 {
                    let g = (-((distance * distance) as f32) * glow_inverse).exp();
                    glow_a = clamp(g * glow_strength * intensity, 0.0, 1.0) * glow_colour.a;
                }
            }
            lay_light(o, core_colour, core_a, glow_colour, glow_a, alone);
        }
    });
    0
}

pub(crate) static LASER_PARAMETERS: Shared<[Parameter; 15]> = Shared([
    point(c"start", c"Start", 20.0, 50.0, None),
    point(c"end", c"End", 80.0, 50.0, None),
    number(c"length", c"Length", 0.0, 100.0, 100.0, 1.0, Some(c" %"), None),
    number(c"time", c"Time", 0.0, 100.0, 50.0, 0.5, Some(c" %"), None),
    number(c"startThickness", c"Start Thickness", 0.0, 1000.0, 6.0, 0.1, Some(c" px"), None),
    number(c"endThickness", c"End Thickness", 0.0, 1000.0, 6.0, 0.1, Some(c" px"), None),
    number(c"softness", c"Softness", 0.0, 100.0, 30.0, 1.0, Some(c" %"), None),
    color(c"core", c"Core Colour", 1.0, 1.0, 1.0, 1.0),
    color(c"glowColor", c"Glow Colour", 1.0, 0.2, 0.3, 1.0),
    number(c"glowSize", c"Glow Size", 0.0, 1000.0, 30.0, 1.0, Some(c" px"), None),
    number(c"glow", c"Glow Strength", 0.0, 300.0, 100.0, 1.0, Some(c" %"), None),
    number(c"flicker", c"Flicker", 0.0, 100.0, 0.0, 1.0, Some(c" %"), None),
    number(c"flickerSpeed", c"Flicker Speed", 0.0, 240.0, 24.0, 1.0, Some(c" /s"), None),
    number(c"seed", c"Seed", 0.0, 10000.0, 1.0, 1.0, None, None),
    toggle(c"alone", c"Beam Only", false, None),
]);
pub(crate) static LASER_HELP: Shared<[*const c_char; 15]> = Shared([
    c"Where the beam comes from (Pick it in the viewer)".as_ptr(),
    c"Where the beam goes to".as_ptr(),
    c"How much of the way from Start to End the beam fills".as_ptr(),
    c"Where the beam is on its way: 0 not yet out of Start, 100 gone past End. Key it from 0 to 100 to shoot the beam across; with Length 100, Time 50 holds it from Start to End".as_ptr(),
    c"How wide the beam's core is at Start".as_ptr(),
    c"How wide it is at End".as_ptr(),
    c"How gradually the core's edge fades: 0 is a crisp line".as_ptr(),
    c"The colour of the beam's core".as_ptr(),
    c"The colour of the glow round it".as_ptr(),
    c"How far the glow reaches round the beam".as_ptr(),
    c"How bright the glow is; above 100 % it fills out toward its rim".as_ptr(),
    c"How much the beam's brightness wavers".as_ptr(),
    c"How many times a second it wavers to a new brightness".as_ptr(),
    c"Another number, another waver".as_ptr(),
    c"Leave out the layer's own picture: the beam alone".as_ptr(),
]);
