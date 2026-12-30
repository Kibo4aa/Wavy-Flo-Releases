// ---- Lamp Shadow ----------------------------------------------------------------------
// The shadow a lamp in front of the layer throws on a wall behind it. A point
// of the wall is in shadow where the line from the lamp to it passes through
// the layer, so the shadow is the layer grown from the Light by 1 + Distance
// / 100 -- Distance being how far behind the layer the wall is, in percent of
// how far in front of it the lamp is: the further the wall, the bigger the
// shadow and the further it falls. Softness blurs it. It is Colour, or the
// layer's own colours, the way a lamp shines through coloured glass; Opacity
// sets how dark. Shadow Only leaves the shadow without the layer.
use super::*;

const LP_LIGHT: usize = 0;
const LP_DISTANCE: usize = 2;
const LP_SOFTNESS: usize = 3;
const LP_COLOUR: usize = 4;
const LP_OPACITY: usize = LP_COLOUR + 4;
const LP_SHADOW: usize = LP_OPACITY + 1;
const LP_ALONE: usize = LP_SHADOW + 1;
const _: () = assert!(LP_ALONE == 10, "Lamp Shadow's values: Light, Distance, Softness, Colour, Opacity, Shadow, Shadow Only");
fn lamp_growth(v: &[f32]) -> f64 {
    1.0 + clamp(f64::from(value(v, LP_DISTANCE, 15.0)), 0.0, 1000.0) / 100.0
}
fn lamp_radius(v: &[f32], scale: f64) -> i32 {
    box_radius_for(clamp(f64::from(value(v, LP_SOFTNESS, 10.0)), 0.0, 500.0) * scale * 0.5)
}
fn lamp_still(v: &[f32]) -> bool {
    if value(v, LP_ALONE, 0.0) > 0.5 {
        return false; // the layer goes: its shadow alone, or nothing
    }
    clamp(divided(v, LP_OPACITY, 60.0, 100.0), 0.0, 1.0) <= 0.0 || (whole(v, LP_SHADOW, 0) == 0 && clamp(value(v, LP_COLOUR + 3, 1.0), 0.0, 1.0) <= 0.0)
}
pub(crate) unsafe extern "C" fn lamp_inert(v: *const f32, n: i32) -> i32 {
    i32::from(lamp_still(values(v, n)))
}
/// Colour is the shadow's only while it is of one colour.
pub(crate) unsafe extern "C" fn lamp_controls(v: *const f32, n: i32, parameter: i32) -> u32 {
    if parameter == 3 {
        return if whole(values(v, n), LP_SHADOW, 0) == 0 { 0 } else { WFX_CONTROL_DIMMED };
    }
    0
}
/// Room for the shadow past the layer's box: the box's corners grown from the
/// Light, and the blur round them.
pub(crate) unsafe extern "C" fn lamp_reach_with_data(v: *const f32, n: i32, _scale: f64, context: *const Context) -> f64 {
    let v = values(v, n);
    let radius = lamp_radius(v, 1.0);
    let mut past = if radius > 0 { 3.0 * f64::from(radius) + 1.0 } else { 0.0 };
    if let Some(c) = Context::read(context).filter(|c| c.box_width > 0.0 && c.box_height > 0.0) {
        let area = Rect { x: c.box_x, y: c.box_y, w: c.box_width, h: c.box_height };
        let lx = area.x + f64::from(value(v, LP_LIGHT, 50.0)) / 100.0 * area.w;
        let ly = area.y + f64::from(value(v, LP_LIGHT + 1, 15.0)) / 100.0 * area.h;
        let k = lamp_growth(v);
        let x0 = lx + (area.x - lx) * k;
        let x1 = lx + (area.x + area.w - lx) * k;
        let y0 = ly + (area.y - ly) * k;
        let y1 = ly + (area.y + area.h - ly) * k;
        past += max(max(max(max(0.0, area.x - x0), x1 - (area.x + area.w)), area.y - y0), y1 - (area.y + area.h));
    }
    if past > 1e-9 {
        (min(past + 1.0, 4096.0) / 8.0).ceil() * 8.0
    } else {
        0.0
    }
}
/// Past the layer itself, which it takes all of: as much of the shadow as is
/// blurred into a pixel.
pub(crate) unsafe extern "C" fn lamp_reads(v: *const f32, n: i32, _scale: f64, _: *const Context) -> f64 {
    let radius = lamp_radius(values(v, n), 1.0);
    if radius > 0 { 3.0 * f64::from(radius) + 1.0 } else { 0.0 }
}
/// The layer's premultiplied colour at a point between pixels, clear beyond the raster.
#[inline(always)]
fn lamp_sample(source: &Pixels, width: i32, height: i32, mut x: f64, mut y: f64, out: &mut [f32; 4]) {
    x -= 0.5;
    y -= 0.5;
    let x0 = trunc_f64_i32(x.floor());
    let y0 = trunc_f64_i32(y.floor());
    let fx = (x - f64::from(x0)) as f32;
    let fy = (y - f64::from(y0)) as f32;
    *out = [0.0; 4];
    for dy in 0..=1 {
        let py = y0.wrapping_add(dy);
        if py < 0 || py >= height {
            continue;
        }
        let wy = if dy == 0 { 1.0 - fy } else { fy };
        for dx in 0..=1 {
            let px = x0.wrapping_add(dx);
            if px < 0 || px >= width {
                continue;
            }
            let w = (if dx == 0 { 1.0 - fx } else { fx }) * wy;
            for k in 0..4 {
                // SAFETY: a pixel of the layer, only read.
                out[k] += unsafe { *source.row_ptr(py).add(px as usize * 4 + k) } * w;
            }
        }
    }
}
pub(crate) unsafe extern "C" fn lamp_process(
    pixels: *mut c_void,
    width: i32,
    height: i32,
    stride: i32,
    v: *const f32,
    n: i32,
    context: *const Context,
) -> i32 {
    let Some((v, context)) = begin(v, n, context) else {
        return 1;
    };
    if width <= 0 || height <= 0 || lamp_still(v) {
        return 0;
    }
    let area = box_of(&context, width, height);
    let lx = area.x + f64::from(value(v, LP_LIGHT, 50.0)) / 100.0 * area.w;
    let ly = area.y + f64::from(value(v, LP_LIGHT + 1, 15.0)) / 100.0 * area.h;
    let shrink = 1.0 / lamp_growth(v);
    let tinted = whole(v, LP_SHADOW, 0) == 1;
    let alone = value(v, LP_ALONE, 0.0) > 0.5;
    let colour = colour_at(v, LP_COLOUR, Colour { r: 0.0, g: 0.0, b: 0.0, a: 1.0 });
    let opacity = clamp(divided(v, LP_OPACITY, 60.0, 100.0), 0.0, 1.0);
    let radius = lamp_radius(v, scale_of(&context));
    let wu = width as usize;
    let plane = wu * height as usize;
    let planes = if tinted { 4 } else { 1 };
    let mut kept = Scratch::new(plane * planes);
    let wall = Shared32(kept.as_mut_ptr());
    let rows = Pixels::new(pixels, stride);
    // The wall: each point of it reads the layer where the line to the lamp crosses it.
    for_rows(&context, height, #[inline(always)] |begin, end| {
        for y in begin..end {
            let sy = ly + (f64::from(y) + 0.5 - ly) * shrink;
            for x in 0..width {
                let sx = lx + (f64::from(x) + 0.5 - lx) * shrink;
                // SAFETY: row y of every plane of the wall is this worker's alone.
                if !tinted {
                    unsafe { *wall.at(y as usize * wu + x as usize) = coverage_at(&rows, width, height, sx, sy) };
                    continue;
                }
                let mut c = [0.0f32; 4];
                lamp_sample(&rows, width, height, sx, sy, &mut c);
                for k in 0..4 {
                    unsafe { *wall.at(plane * k + y as usize * wu + x as usize) = c[k] };
                }
            }
        }
    });
    for k in 0..planes {
        blur_plane(Shared32(wall.at(plane * k)), width, height, radius, 0.0, &context);
    }
    let wall: &[f32] = std::slice::from_raw_parts(wall.at(0) as *const f32, plane * planes);
    // The layer over its shadow, or the shadow alone.
    for_rows(&context, height, #[inline(always)] |begin, end| {
        for y in begin..end {
            // SAFETY: row y of the picture, this worker's alone.
            let d = unsafe { rows.floats(y, wu * 4) };
            let at = y as usize * wu;
            for x in 0..wu {
                let mut s = [0.0f32; 4];
                if !tinted {
                    let a = clamp(wall[at + x], 0.0, 1.0) * colour.a * opacity;
                    s[0] = colour.r * a;
                    s[1] = colour.g * a;
                    s[2] = colour.b * a;
                    s[3] = a;
                } else {
                    s[3] = clamp(wall[plane * 3 + at + x], 0.0, 1.0) * opacity;
                    for k in 0..3 {
                        s[k] = clamp(wall[plane * k + at + x] * opacity, 0.0, s[3]);
                    }
                }
                let o = &mut d[x * 4..x * 4 + 4];
                let under = if alone { 1.0 } else { 1.0 - o[3] };
                for k in 0..4 {
                    o[k] = (if alone { 0.0 } else { o[k] }) + s[k] * under;
                }
            }
        }
    });
    0
}
pub(crate) static LAMP_PARAMETERS: Shared<[Parameter; 7]> = Shared([
    point(c"light", c"Light", 50.0, 15.0, None),
    number(c"distance", c"Distance", 0.0, 1000.0, 15.0, 1.0, Some(c" %"), None),
    number(c"softness", c"Softness", 0.0, 500.0, 10.0, 0.5, Some(c" px"), None),
    color(c"color", c"Colour", 0.0, 0.0, 0.0, 1.0),
    number(c"opacity", c"Opacity", 0.0, 100.0, 60.0, 1.0, Some(c" %"), None),
    choice(c"shadow", c"Shadow", c"Solid Colour\nThe Layer's Colours", 2, 0),
    toggle(c"shadowOnly", c"Shadow Only", false, None),
]);

pub(crate) static LAMP_HELP: Shared<[*const c_char; 7]> = Shared([
    c"Where the lamp is, in percent of the layer: the shadow falls away from it".as_ptr(),
    c"How far behind the layer the wall is, in percent of how far in front of it the lamp is: the further, the bigger the shadow and the further it falls".as_ptr(),
    c"How soft the shadow's edge is".as_ptr(),
    c"The shadow's colour".as_ptr(),
    c"How dark the shadow is".as_ptr(),
    c"A shadow of one colour, or the layer's own colours, the way a lamp shines through coloured glass".as_ptr(),
    c"Leaves the shadow alone, without the layer".as_ptr(),
]);

