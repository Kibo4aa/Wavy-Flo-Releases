// ---- Satin -------------------------------------------------------------------------------
// A sheen inside the layer like light on folded cloth: the coverage moved
// Distance either way along Angle, the two told apart and blurred by Size.
// It changes the layer's colour and never its coverage.
use super::*;
use wavy_sdk::{angle, toggle};

const ST_COLOUR: usize = 0;
const ST_OPACITY: usize = 4;
const ST_ANGLE: usize = 5;
const ST_DISTANCE: usize = 6;
const ST_SIZE: usize = 7;
const ST_INVERT: usize = 8;
const ST_BLEND: usize = 9;

fn satin_is_inert(v: &[f32]) -> bool {
    clamp(divided(v, ST_OPACITY, 50.0, 100.0), 0.0, 1.0) <= 0.0 || clamp(value(v, ST_COLOUR + 3, 1.0), 0.0, 1.0) <= 0.0
}
pub(crate) unsafe extern "C" fn satin_inert(v: *const f32, n: i32) -> i32 {
    i32::from(satin_is_inert(values(v, n)))
}
pub(crate) unsafe extern "C" fn satin_process(
    pixels: *mut c_void,
    width: i32,
    height: i32,
    stride: i32,
    v: *const f32,
    n: i32,
    context: *const Context,
) -> i32 {
    let Some((v, context)) = begin(v, n, context) else { return 1 };
    if width <= 0 || height <= 0 || satin_is_inert(v) {
        return 0;
    }
    let scale = scale_of(&context);
    let colour = colour_at(v, ST_COLOUR, Colour { r: 0.0, g: 0.0, b: 0.0, a: 1.0 });
    let opacity = clamp(divided(v, ST_OPACITY, 50.0, 100.0), 0.0, 1.0) * colour.a;
    let angle = f64::from(value(v, ST_ANGLE, 30.0)) * PI / 180.0;
    let distance = clamp(f64::from(value(v, ST_DISTANCE, 10.0)), 0.0, 1000.0) * scale;
    let size = clamp(f64::from(value(v, ST_SIZE, 15.0)), 0.0, 500.0) * scale;
    let invert = value(v, ST_INVERT, 1.0) >= 0.5;
    let blend = clamp(whole(v, ST_BLEND, 0), 0, 2);
    // 0 points right and 90 up; the two copies go either way.
    let (shift_x, shift_y) = (angle.cos() * distance, -angle.sin() * distance);
    // The plane reaches as far out as the blur reaches back in.
    let radius = box_radius_for(size * 0.5);
    let margin = if radius > 0 { 3 * radius + 1 } else { 0 };
    let (across, down) = (width + 2 * margin, height + 2 * margin);
    let (long, wide) = (across as usize, width as usize);
    let mut kept = Scratch::new(long * down as usize);
    let mask = Shared32(kept.as_mut_ptr());
    let rows = Pixels::new(pixels, stride);
    for_rows(&context, down, #[inline(always)] |from, to| {
        for y in from..to {
            // SAFETY: row y of the plane, this worker's alone; the layer is only read.
            let m = unsafe { std::slice::from_raw_parts_mut(mask.at(y as usize * long), long) };
            let cy = f64::from(y - margin) + 0.5;
            for x in 0..across {
                let cx = f64::from(x - margin) + 0.5;
                m[x as usize] = (coverage_at(&rows, width, height, cx - shift_x, cy - shift_y)
                    - coverage_at(&rows, width, height, cx + shift_x, cy + shift_y))
                .abs();
            }
        }
    });
    blur_plane(mask, across, down, radius, 0.0, &context);
    let c = [colour.r, colour.g, colour.b];
    each_row(rows, width, height, &context, #[inline(always)] |y, d| {
        // SAFETY: the part of the finished plane over row y, only read.
        let m = unsafe { std::slice::from_raw_parts(mask.at((y + margin) as usize * long + margin as usize), wide) };
        for (o, &m) in d.chunks_exact_mut(4).zip(m) {
            if o[3] <= 0.0 {
                continue;
            }
            let band = clamp(m, 0.0, 1.0);
            let k = (if invert { 1.0 - band } else { band }) * opacity;
            if k <= 0.0 {
                continue;
            }
            for ch in 0..3 {
                let base = o[ch];
                let lit = if blend == 0 {
                    base * c[ch] // Multiply
                } else if blend == 1 {
                    1.0 - (1.0 - clamp(base, 0.0, 1.0)) * (1.0 - c[ch]) // Screen
                } else {
                    c[ch] // Normal
                };
                o[ch] = base + (lit - base) * k;
            }
        }
    });
    0
}

pub(crate) static SATIN_PARAMETERS: Shared<[Parameter; 7]> = Shared([
    color(c"color", c"Colour", 0.0, 0.0, 0.0, 1.0),
    number(c"opacity", c"Opacity", 0.0, 100.0, 50.0, 1.0, Some(c" %"), None),
    angle(c"angle", c"Angle", 30.0, None),
    number(c"distance", c"Distance", 0.0, 1000.0, 10.0, 0.5, Some(c" px"), None),
    number(c"size", c"Size", 0.0, 500.0, 15.0, 0.5, Some(c" px"), None),
    toggle(c"invert", c"Invert", true, None),
    choice(c"blend", c"Blend", c"Multiply\nScreen\nNormal", 3, 0),
]);
pub(crate) static SATIN_HELP: Shared<[*const c_char; 7]> = Shared([
    c"The sheen's colour: dark for a satin shadow, light for a shine".as_ptr(),
    c"How strong the sheen is".as_ptr(),
    c"Which way the layer's shape is moved to make the bands: 0 across, 90 up and down".as_ptr(),
    c"How far the shape is moved each way: further makes wider bands, reaching deeper in".as_ptr(),
    c"How soft the bands are".as_ptr(),
    c"Turned over, the colour lies deep inside the shape and the bands along its edges stay clear".as_ptr(),
    c"How the sheen mixes with the layer's colour".as_ptr(),
]);
