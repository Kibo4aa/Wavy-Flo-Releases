// ---- Inner Shadow and Inner Glow ------------------------------------------------------
// What lies outside the layer, blurred and laid inside its edges. The layer's
// own coverage stays as it is: only its colour changes.
use super::*;
use wavy_sdk::{angle};

const IS_COLOUR: usize = 0;
const IS_OPACITY: usize = 4;
const IS_ANGLE: usize = 5;
const IS_DISTANCE: usize = 6;
const IS_CHOKE: usize = 7;
const IS_SIZE: usize = 8;
const IG_COLOUR: usize = 0;
const IG_OPACITY: usize = 4;
const IG_SOURCE: usize = 5;
const IG_CHOKE: usize = 6;
const IG_SIZE: usize = 7;
const IG_BLEND: usize = 8;

/// A Gaussian of `sigma` pixels as three box blurs: the radius of each.
pub(crate) fn box_radius_for(sigma: f64) -> i32 {
    if sigma <= 0.3 {
        return 0;
    }
    let ideal = (12.0 * sigma * sigma / 3.0 + 1.0).sqrt();
    max(1, trunc_f64_i32(((ideal - 1.0) * 0.5 + 0.5).floor()))
}
/// Three box blurs along the rows, then three down the columns, of a
/// single-channel plane in place; `pad` is what lies beyond it.
pub(crate) fn blur_plane(plane: Shared32, width: i32, height: i32, radius: i32, pad: f32, context: &Context) {
    if radius <= 0 || width <= 0 || height <= 0 {
        return;
    }
    let across = 1.0 / (2 * radius + 1) as f64;
    let wide = width as usize;
    for_rows(context, height, #[inline(always)] |from, to| {
        let mut prefix = vec![0.0f64; wide + 1];
        let mut line = vec![0.0f32; wide];
        for y in from..to {
            // SAFETY: row y of the plane, this worker's alone.
            let r = unsafe { std::slice::from_raw_parts_mut(plane.at(y as usize * wide), wide) };
            for _pass in 0..3 {
                prefix[0] = 0.0;
                for x in 0..wide {
                    prefix[x + 1] = prefix[x] + f64::from(r[x]);
                }
                for x in 0..width {
                    let (lo, hi) = (x - radius, x + radius);
                    let (a, b) = (max(lo, 0), min(hi, width - 1));
                    let sum = prefix[b as usize + 1] - prefix[a as usize] + f64::from(pad) * f64::from((a - lo) + (hi - b));
                    line[x as usize] = (sum * across) as f32;
                }
                r.copy_from_slice(&line);
            }
        }
    });
    // Down the columns a band of them at a time, rows read in order.
    for_rows(context, width, #[inline(always)] |begin_at, end| {
        let columns = (end - begin_at).max(0) as usize;
        let high = height as usize;
        let mut sums = vec![0.0f64; columns];
        let mut column = vec![0.0f32; high * columns];
        for _pass in 0..3 {
            for y in 0..high {
                // SAFETY: this band of columns is this worker's alone.
                let src = unsafe { std::slice::from_raw_parts(plane.at(y * wide + begin_at as usize), columns) };
                column[y * columns..][..columns].copy_from_slice(src);
            }
            let at = |y: i32, c: usize| -> f64 {
                if y < 0 || y >= height {
                    f64::from(pad)
                } else {
                    f64::from(column[y as usize * columns + c])
                }
            };
            for c in 0..columns {
                let mut s = 0.0f64;
                for y in -radius..=radius {
                    s += at(y, c);
                }
                sums[c] = s;
            }
            for y in 0..height {
                // SAFETY: as above.
                let out = unsafe { std::slice::from_raw_parts_mut(plane.at(y as usize * wide + begin_at as usize), columns) };
                for c in 0..columns {
                    out[c] = (sums[c] * across) as f32;
                    sums[c] += at(y + radius + 1, c) - at(y - radius, c);
                }
            }
        }
    });
}
/// The layer's coverage at a point between pixels (clear beyond the raster).
#[inline(always)]
pub(crate) fn coverage_at(source: &Pixels, width: i32, height: i32, x: f64, y: f64) -> f32 {
    let (x, y) = (x - 0.5, y - 0.5);
    let (x0, y0) = (trunc_f64_i32(x.floor()), trunc_f64_i32(y.floor()));
    let fx = (x - f64::from(x0)) as f32;
    let fy = (y - f64::from(y0)) as f32;
    let a = |px: i32, py: i32| -> f32 {
        if px < 0 || py < 0 || px >= width || py >= height {
            return 0.0;
        }
        // SAFETY: a pixel of the layer, only read.
        unsafe { *source.row_ptr(py).add(px as usize * 4 + 3) }
    };
    let (x1, y1) = (x0.wrapping_add(1), y0.wrapping_add(1));
    a(x0, y0) * (1.0 - fx) * (1.0 - fy) + a(x1, y0) * fx * (1.0 - fy) + a(x0, y1) * (1.0 - fx) * fy + a(x1, y1) * fx * fy
}
/// The part of the layer the shading covers: what lies outside it, shifted,
/// blurred and pulled in by `choke`.
#[allow(clippy::too_many_arguments)]
fn inner_mask(
    mask: Shared32,
    source: &Pixels,
    width: i32,
    height: i32,
    shift_x: f64,
    shift_y: f64,
    size: f64,
    choke: f64,
    from_centre: bool,
    context: &Context,
) {
    let shifted = shift_x.abs() > 1e-6 || shift_y.abs() > 1e-6;
    let wide = width as usize;
    for_rows(context, height, #[inline(always)] |from, to| {
        for y in from..to {
            // SAFETY: row y of the plane, this worker's alone; the layer is only read.
            let m = unsafe { std::slice::from_raw_parts_mut(mask.at(y as usize * wide), wide) };
            let p = unsafe { source.row_ptr(y) };
            for x in 0..width {
                m[x as usize] = 1.0
                    - if shifted {
                        coverage_at(source, width, height, f64::from(x) + 0.5 - shift_x, f64::from(y) + 0.5 - shift_y)
                    } else {
                        unsafe { *p.add(x as usize * 4 + 3) }
                    };
            }
        }
    });
    blur_plane(mask, width, height, box_radius_for(size * 0.5), 1.0, context);
    let keep = max(1e-3, 1.0 - choke) as f32;
    for_rows(context, height, #[inline(always)] |from, to| {
        for y in from..to {
            // SAFETY: row y of the plane, this worker's alone.
            let m = unsafe { std::slice::from_raw_parts_mut(mask.at(y as usize * wide), wide) };
            for v in m {
                let outside = clamp(*v / keep, 0.0, 1.0);
                *v = if from_centre { 1.0 - outside } else { outside };
            }
        }
    });
}
/// How far the blur of `Size` reaches past the picture's edge, where it finds
/// all there is outside the layer.
fn inner_blur_reach(size: f32) -> f64 {
    clamp(f64::from(size), 0.0, 500.0) * 1.5 + 2.0
}
/// Past the layer itself, which they take all of: as far as they blur what lies
/// outside it, and the shadow as far as it is thrown.
pub(crate) unsafe extern "C" fn inner_shadow_reads(v: *const f32, n: i32, _scale: f64, _: *const Context) -> f64 {
    let v = values(v, n);
    clamp(f64::from(value(v, IS_DISTANCE, 5.0)), 0.0, 1000.0) + inner_blur_reach(value(v, IS_SIZE, 8.0))
}
pub(crate) unsafe extern "C" fn inner_glow_reads(v: *const f32, n: i32, _scale: f64, _: *const Context) -> f64 {
    inner_blur_reach(value(values(v, n), IG_SIZE, 10.0))
}
fn shadow_is_inert(v: &[f32]) -> bool {
    clamp(divided(v, IS_OPACITY, 75.0, 100.0), 0.0, 1.0) <= 0.0 || clamp(value(v, IS_COLOUR + 3, 1.0), 0.0, 1.0) <= 0.0
}
pub(crate) unsafe extern "C" fn inner_shadow_inert(v: *const f32, n: i32) -> i32 {
    i32::from(shadow_is_inert(values(v, n)))
}
pub(crate) unsafe extern "C" fn inner_shadow_process(
    pixels: *mut c_void,
    width: i32,
    height: i32,
    stride: i32,
    v: *const f32,
    n: i32,
    context: *const Context,
) -> i32 {
    let Some((v, context)) = begin(v, n, context) else { return 1 };
    if width <= 0 || height <= 0 || shadow_is_inert(v) {
        return 0;
    }
    let scale = scale_of(&context);
    let colour = colour_at(v, IS_COLOUR, Colour { r: 0.0, g: 0.0, b: 0.0, a: 1.0 });
    let opacity = clamp(divided(v, IS_OPACITY, 75.0, 100.0), 0.0, 1.0) * colour.a;
    let angle = f64::from(value(v, IS_ANGLE, 120.0)) * PI / 180.0;
    let distance = clamp(f64::from(value(v, IS_DISTANCE, 5.0)), 0.0, 1000.0) * scale;
    let choke = f64::from(clamp(divided(v, IS_CHOKE, 0.0, 100.0), 0.0, 1.0));
    let size = clamp(f64::from(value(v, IS_SIZE, 8.0)), 0.0, 500.0) * scale;
    // The light comes from Angle; the shadow falls away from it.
    let (shift_x, shift_y) = (-angle.cos() * distance, angle.sin() * distance);
    let wide = width as usize;
    let mut kept = Scratch::new(wide * height as usize);
    let mask = Shared32(kept.as_mut_ptr());
    let rows = Pixels::new(pixels, stride);
    inner_mask(mask, &rows, width, height, shift_x, shift_y, size, choke, false, &context);
    each_row(rows, width, height, &context, #[inline(always)] |y, d| {
        // SAFETY: row y of the finished mask, only read.
        let m = unsafe { std::slice::from_raw_parts(mask.at(y as usize * wide), wide) };
        for (o, &m) in d.chunks_exact_mut(4).zip(m) {
            if o[3] <= 0.0 {
                continue;
            }
            let k = m * opacity;
            o[0] += (colour.r - o[0]) * k;
            o[1] += (colour.g - o[1]) * k;
            o[2] += (colour.b - o[2]) * k;
        }
    });
    0
}
fn glow_is_inert(v: &[f32]) -> bool {
    clamp(divided(v, IG_OPACITY, 75.0, 100.0), 0.0, 1.0) <= 0.0 || clamp(value(v, IG_COLOUR + 3, 1.0), 0.0, 1.0) <= 0.0
}
pub(crate) unsafe extern "C" fn inner_glow_inert(v: *const f32, n: i32) -> i32 {
    i32::from(glow_is_inert(values(v, n)))
}
pub(crate) unsafe extern "C" fn inner_glow_process(
    pixels: *mut c_void,
    width: i32,
    height: i32,
    stride: i32,
    v: *const f32,
    n: i32,
    context: *const Context,
) -> i32 {
    let Some((v, context)) = begin(v, n, context) else { return 1 };
    if width <= 0 || height <= 0 || glow_is_inert(v) {
        return 0;
    }
    let scale = scale_of(&context);
    let colour = colour_at(v, IG_COLOUR, Colour { r: 1.0, g: 0.95, b: 0.7, a: 1.0 });
    let opacity = clamp(divided(v, IG_OPACITY, 75.0, 100.0), 0.0, 1.0) * colour.a;
    let from_centre = whole(v, IG_SOURCE, 0) == 1;
    let choke = f64::from(clamp(divided(v, IG_CHOKE, 0.0, 100.0), 0.0, 1.0));
    let size = clamp(f64::from(value(v, IG_SIZE, 10.0)), 0.0, 500.0) * scale;
    let blend = clamp(whole(v, IG_BLEND, 0), 0, 2);
    let wide = width as usize;
    let mut kept = Scratch::new(wide * height as usize);
    let mask = Shared32(kept.as_mut_ptr());
    let rows = Pixels::new(pixels, stride);
    inner_mask(mask, &rows, width, height, 0.0, 0.0, size, choke, from_centre, &context);
    let c = [colour.r, colour.g, colour.b];
    each_row(rows, width, height, &context, #[inline(always)] |y, d| {
        // SAFETY: row y of the finished mask, only read.
        let m = unsafe { std::slice::from_raw_parts(mask.at(y as usize * wide), wide) };
        for (o, &m) in d.chunks_exact_mut(4).zip(m) {
            if o[3] <= 0.0 {
                continue;
            }
            let k = m * opacity;
            if k <= 0.0 {
                continue;
            }
            for ch in 0..3 {
                let base = o[ch];
                let lit = if blend == 0 {
                    1.0 - (1.0 - clamp(base, 0.0, 1.0)) * (1.0 - c[ch]) // Screen
                } else if blend == 1 {
                    min(1.0, base + c[ch]) // Add
                } else {
                    c[ch] // Normal
                };
                o[ch] = base + (lit - base) * k;
            }
        }
    });
    0
}

pub(crate) static INNER_SHADOW_PARAMETERS: Shared<[Parameter; 6]> = Shared([
    color(c"color", c"Colour", 0.0, 0.0, 0.0, 1.0),
    number(c"opacity", c"Opacity", 0.0, 100.0, 75.0, 1.0, Some(c" %"), None),
    angle(c"angle", c"Angle", 120.0, None),
    number(c"distance", c"Distance", 0.0, 1000.0, 5.0, 0.5, Some(c" px"), None),
    number(c"choke", c"Choke", 0.0, 100.0, 0.0, 1.0, Some(c" %"), None),
    number(c"size", c"Size", 0.0, 500.0, 8.0, 0.5, Some(c" px"), None),
]);
pub(crate) static INNER_SHADOW_HELP: Shared<[*const c_char; 6]> = Shared([
    c"The shadow's colour".as_ptr(),
    c"How dark the shadow is".as_ptr(),
    c"Where the light comes from: 90 is straight above, so the shadow lies along the top edges".as_ptr(),
    c"How far in from the edge the shadow is thrown".as_ptr(),
    c"How much of the shadow's soft edge is filled in solid".as_ptr(),
    c"How soft the shadow is".as_ptr(),
]);
pub(crate) static INNER_GLOW_PARAMETERS: Shared<[Parameter; 6]> = Shared([
    color(c"color", c"Colour", 1.0, 0.95, 0.7, 1.0),
    number(c"opacity", c"Opacity", 0.0, 100.0, 75.0, 1.0, Some(c" %"), None),
    choice(c"source", c"Source", c"Edges\nCentre", 2, 0),
    number(c"choke", c"Choke", 0.0, 100.0, 0.0, 1.0, Some(c" %"), None),
    number(c"size", c"Size", 0.0, 500.0, 10.0, 0.5, Some(c" px"), None),
    choice(c"blend", c"Blend", c"Screen\nAdd\nNormal", 3, 0),
]);
pub(crate) static INNER_GLOW_HELP: Shared<[*const c_char; 6]> = Shared([
    c"The glow's colour".as_ptr(),
    c"How strong the glow is".as_ptr(),
    c"Edges: the glow runs in from every edge. Centre: it shines out from the middle".as_ptr(),
    c"How much of the glow's soft edge is filled in solid".as_ptr(),
    c"How far the glow reaches".as_ptr(),
    c"How the glow mixes with the layer's colour".as_ptr(),
]);
