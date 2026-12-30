// ---- Ragged Edges and Bevel Edges ---------------------------------------------------------
// Both ask how deep inside the layer each pixel lies: the exact Euclidean
// distance to the nearest pixel outside, rows first and then columns.
use super::*;
use wavy_sdk::{angle};

/// The lower envelope of the parabolas (q - i)^2 + f[i] over i, at every q.
fn envelope(f: &[f64], d: &mut [f64], v: &mut [i32], z: &mut [f64]) {
    let count = f.len();
    let mut k = 0usize;
    v[0] = 0;
    z[0] = -1e300;
    z[1] = 1e300;
    for q in 1..count {
        let qf = q as f64;
        let cross = |p: i32| ((f[q] + qf * qf) - (f[p as usize] + f64::from(p) * f64::from(p))) / (2.0 * qf - 2.0 * f64::from(p));
        let mut s = cross(v[k]);
        while s <= z[k] {
            k -= 1;
            s = cross(v[k]);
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
        let gap = f64::from(q as i32 - v[k]);
        d[q] = gap * gap + f[v[k] as usize];
    }
}
/// Each pixel's squared distance to the centre of the nearest pixel outside
/// the layer -- coverage under a half, or beyond the raster.
fn outside_distances(out: Shared32, pixels: Pixels, width: i32, height: i32, context: &Context) {
    let long = width as usize;
    let tall = height as usize;
    for_rows(context, height, #[inline(always)] |from, to| {
        let (mut f, mut d, mut z) = (vec![0.0f64; long + 2], vec![0.0f64; long + 2], vec![0.0f64; long + 3]);
        let mut v = vec![0i32; long + 2];
        for y in from..to {
            // SAFETY: a row of the picture, only read.
            let p = unsafe { pixels.floats(y, long * 4) };
            f[0] = 0.0;
            f[long + 1] = 0.0;
            for x in 0..long {
                f[x + 1] = if p[x * 4 + 3] >= 0.5 { 1e12 } else { 0.0 };
            }
            envelope(&f, &mut d, &mut v, &mut z);
            // SAFETY: this row of the plane is this worker's alone.
            let o = unsafe { std::slice::from_raw_parts_mut(out.at(y as usize * long), long) };
            for x in 0..long {
                o[x] = d[x + 1] as f32;
            }
        }
    });
    for_rows(context, width, #[inline(always)] |from, to| {
        let (mut f, mut d, mut z) = (vec![0.0f64; tall + 2], vec![0.0f64; tall + 2], vec![0.0f64; tall + 3]);
        let mut v = vec![0i32; tall + 2];
        for x in from..to {
            f[0] = 0.0;
            f[tall + 1] = 0.0;
            for y in 0..tall {
                // SAFETY: these columns are this worker's alone.
                f[y + 1] = f64::from(unsafe { *out.at(y * long + x as usize) });
            }
            envelope(&f, &mut d, &mut v, &mut z);
            for y in 0..tall {
                // SAFETY: as above.
                unsafe { *out.at(y * long + x as usize) = d[y + 1] as f32 };
            }
        }
    });
}
/// How deep inside the layer a pixel lies, from that squared distance.
#[inline(always)]
fn depth_inside(squared: f32) -> f64 {
    max(0.0, f64::from(squared).sqrt() - 0.5)
}

// ---- Ragged Edges -----------------------------------------------------------------------
const RE_EDGE: usize = 0;
const RE_RUST: usize = 1;
const RE_BORDER: usize = RE_RUST + 4;
const RE_SHARPNESS: usize = 6;
const RE_ROUGHNESS: usize = 7;
const RE_DETAIL: usize = 8;
const RE_COMPLEXITY: usize = 9;
const RE_EVOLUTION: usize = 10;
const RE_BOIL: usize = 11;
const RE_SEED: usize = 12;

/// Smooth noise between -1 and 1: a random value at every whole point, eased between.
#[inline(always)]
fn lattice_noise(seed: u32, x: f32, y: f32) -> f32 {
    let (fx, fy) = (x.floor(), y.floor());
    let (ix, iy) = (trunc_i32(fx), trunc_i32(fy));
    let fade = |t: f32| t * t * t * (t * (t * 6.0 - 15.0) + 10.0);
    let (u, w) = (fade(x - fx), fade(y - fy));
    let at = |a: i32, b: i32| hashed(seed, a as u32, b as u32) * 2.0 - 1.0;
    let (a, b) = (at(ix, iy), at(ix.wrapping_add(1), iy));
    let (c, d) = (at(ix, iy.wrapping_add(1)), at(ix.wrapping_add(1), iy.wrapping_add(1)));
    let top = a + (b - a) * u;
    let bottom = c + (d - c) * u;
    top + (bottom - top) * w
}
/// Finer and finer layers of it, each half as strong: -1..1.
#[inline(always)]
fn cloud_noise(seed: u32, mut x: f32, mut y: f32, octaves: i32) -> f32 {
    let (mut sum, mut amplitude, mut total) = (0.0f32, 1.0f32, 0.0f32);
    for o in 0..octaves {
        sum += lattice_noise(seed.wrapping_add((o as u32).wrapping_mul(0x632B_E5AB)), x, y) * amplitude;
        total += amplitude;
        amplitude *= 0.5;
        x = x * 2.0 + 19.19;
        y = y * 2.0 + 7.37;
    }
    if total > 0.0 {
        sum / total
    } else {
        0.0
    }
}
fn ragged_still(v: &[f32]) -> bool {
    value(v, RE_BORDER, 8.0) <= 0.0 || (value(v, RE_ROUGHNESS, 100.0) <= 0.0 && whole(v, RE_EDGE, 0) == 0)
}
pub(crate) unsafe extern "C" fn ragged_inert(v: *const f32, n: i32) -> i32 {
    i32::from(ragged_still(values(v, n)))
}
pub(crate) unsafe extern "C" fn ragged_varies(v: *const f32, n: i32) -> i32 {
    i32::from(value(values(v, n), RE_BOIL, 0.0) > 0.0)
}
pub(crate) unsafe extern "C" fn ragged_controls(v: *const f32, n: i32, parameter: i32) -> u32 {
    if parameter == 1 && whole(values(v, n), RE_EDGE, 0) != 1 {
        WFX_CONTROL_DIMMED
    } else {
        0
    }
}
pub(crate) unsafe extern "C" fn ragged_process(
    pixels: *mut c_void,
    width: i32,
    height: i32,
    stride: i32,
    v: *const f32,
    n: i32,
    context: *const Context,
) -> i32 {
    let Some((v, context)) = begin(v, n, context) else { return 1 };
    if width <= 0 || height <= 0 || ragged_still(v) {
        return 0;
    }
    let scale = scale_of(&context);
    let area = box_of(&context, width, height);
    let border = clamp(f64::from(value(v, RE_BORDER, 8.0)), 0.0, 500.0) * scale;
    let sharpness = clamp(f64::from(value(v, RE_SHARPNESS, 1.0)), 0.0, 10.0);
    let roughness = clamp(f64::from(value(v, RE_ROUGHNESS, 100.0)), 0.0, 100.0) / 100.0;
    let detail = clamp(f64::from(value(v, RE_DETAIL, 100.0)), 5.0, 1000.0) / 100.0;
    let octaves = clamp(whole(v, RE_COMPLEXITY, 3), 1, 6);
    let evolution = f64::from(value(v, RE_EVOLUTION, 0.0)) * PI / 180.0;
    let boil = clamp(f64::from(value(v, RE_BOIL, 0.0)), 0.0, 30.0);
    let rusty = whole(v, RE_EDGE, 0) == 1;
    let rust = colour_at(v, RE_RUST, Colour { r: 0.55, g: 0.27, b: 0.1, a: 1.0 });
    let mut seed = (whole(v, RE_SEED, 1) as u32).wrapping_mul(2_654_435_761);
    if boil > 0.0 {
        seed = seed.wrapping_add((((context.seconds * boil + 1e-9).floor() as i64) as u32).wrapping_mul(40503));
    }
    // The bites, in layer pixels so they stay with the picture at any preview
    // size, measured from the middle of the layer's box: they stay put on the
    // layer however its raster is framed, and Detail Size grows them out of
    // its middle.
    let cell = max(1.0, clamp(f64::from(value(v, RE_BORDER, 8.0)), 0.0, 500.0) * detail * 2.0) as f32;
    let (mid_x, mid_y) = (area.x + area.w / 2.0, area.y + area.h / 2.0);
    let (turn_a, turn_b) = (evolution.cos() as f32, evolution.sin() as f32);
    // How wide the cut's soft edge is, and the rust's band.
    let soft = 0.35 + 1.65 / (1.0 + sharpness);
    let band = max(1.0, border * 0.4);
    let long = width as usize;
    let mut kept = Scratch::new(long * height as usize);
    let inside = Shared32(kept.as_mut_ptr());
    let rows = Pixels::new(pixels, stride);
    outside_distances(inside, rows, width, height, &context);
    let inside: &[f32] = kept.as_slice();
    each_row(rows, width, height, &context, #[inline(always)] |y, d| {
        let depth_row = &inside[y as usize * long..][..long];
        let ly = ((f64::from(y) + 0.5 - mid_y) / scale) as f32 / cell;
        for (x, o) in d.chunks_exact_mut(4).enumerate() {
            if o[3] <= 0.0 {
                continue;
            }
            let depth = depth_inside(depth_row[x]);
            if depth >= border + soft + band {
                continue; // deeper than any bite or rust reaches
            }
            let lx = ((x as f64 + 0.5 - mid_x) / scale) as f32 / cell;
            // Two noises turned between by Evolution.
            let cloud = turn_a * cloud_noise(seed, lx, ly, octaves) + turn_b * cloud_noise(seed ^ 0x5bd1_e995, lx, ly, octaves);
            let bite = border * roughness * clamp(0.5 + 1.5 * f64::from(cloud), 0.0, 1.0);
            let keep = clamp((depth - bite) / soft + 1.0, 0.0, 1.0) as f32;
            if keep < 1.0 {
                o[0] *= keep;
                o[1] *= keep;
                o[2] *= keep;
                o[3] *= keep;
            }
            if rusty && o[3] > 0.0 {
                let k = clamp(1.0 - (depth - bite) / band, 0.0, 1.0) as f32 * rust.a;
                let a = o[3];
                o[0] += (rust.r * a - o[0]) * k;
                o[1] += (rust.g * a - o[1]) * k;
                o[2] += (rust.b * a - o[2]) * k;
            }
        }
    });
    0
}

// ---- Bevel Edges ------------------------------------------------------------------------
const BE_THICKNESS: usize = 0;
const BE_ANGLE: usize = 1;
const BE_HEIGHT: usize = 2;
const BE_INTENSITY: usize = 3;
const BE_LIGHT: usize = 4;
const BE_SHADE: usize = BE_LIGHT + 4;
const BE_STYLE: usize = BE_SHADE + 4;
const BE_DIRECTION: usize = 13;
const BE_SOFTEN: usize = 14;

fn bevel_still(v: &[f32]) -> bool {
    value(v, BE_THICKNESS, 6.0) <= 0.0 || value(v, BE_INTENSITY, 50.0) <= 0.0
}
pub(crate) unsafe extern "C" fn bevel_inert(v: *const f32, n: i32) -> i32 {
    i32::from(bevel_still(values(v, n)))
}
/// Past the layer itself, which it takes all of: as far as Soften blurs the slope.
pub(crate) unsafe extern "C" fn bevel_reads(v: *const f32, n: i32, _scale: f64, _: *const Context) -> f64 {
    clamp(f64::from(value(values(v, n), BE_SOFTEN, 1.0)), 0.0, 50.0) * 1.5 + 2.0
}
pub(crate) unsafe extern "C" fn bevel_process(
    pixels: *mut c_void,
    width: i32,
    height: i32,
    stride: i32,
    v: *const f32,
    n: i32,
    context: *const Context,
) -> i32 {
    let Some((v, context)) = begin(v, n, context) else { return 1 };
    if width <= 0 || height <= 0 || bevel_still(v) {
        return 0;
    }
    let scale = scale_of(&context);
    let thickness = clamp(f64::from(value(v, BE_THICKNESS, 6.0)), 0.0, 200.0) * scale;
    if thickness < 0.05 {
        return 0;
    }
    let angle = f64::from(value(v, BE_ANGLE, 120.0)) * PI / 180.0;
    let elevation = clamp(f64::from(value(v, BE_HEIGHT, 40.0)), 0.0, 90.0) * PI / 180.0;
    let intensity = clamp(f64::from(value(v, BE_INTENSITY, 50.0)), 0.0, 100.0) / 100.0;
    let light = colour_at(v, BE_LIGHT, Colour { r: 1.0, g: 1.0, b: 1.0, a: 1.0 });
    let shade = colour_at(v, BE_SHADE, Colour { r: 0.0, g: 0.0, b: 0.0, a: 1.0 });
    let rounded = whole(v, BE_STYLE, 0) == 1;
    let pressed = whole(v, BE_DIRECTION, 0) == 1;
    let soften = clamp(f64::from(value(v, BE_SOFTEN, 1.0)), 0.0, 50.0) * scale;
    let long = width as usize;
    let mut kept = Scratch::new(long * height as usize);
    let rise = Shared32(kept.as_mut_ptr());
    let rows = Pixels::new(pixels, stride);
    outside_distances(rise, rows, width, height, &context);
    // How high each pixel stands, 0 at the edge and 1 once past the slope.
    for_rows(&context, height, #[inline(always)] |from, to| {
        // SAFETY: these rows of the plane are this worker's alone.
        let r = unsafe { std::slice::from_raw_parts_mut(rise.at(from as usize * long), (to - from) as usize * long) };
        for at in r.iter_mut() {
            let t = min(1.0, depth_inside(*at) / thickness);
            *at = (if rounded { (t * PI * 0.5).sin() } else { t }) as f32;
        }
    });
    if soften > 0.0 {
        blur_plane(rise, width, height, box_radius_for(soften * 0.5), 0.0, &context);
    }
    // The light, pointing at where it comes from: 90 is straight above.
    let lx = angle.cos() * elevation.cos();
    let ly = -angle.sin() * elevation.cos();
    let lz = elevation.sin();
    // The slope climbs the thickness over the thickness: 45 degrees as a chisel.
    let steep = (if pressed { -1.0 } else { 1.0 }) * thickness;
    let plane: &[f32] = kept.as_slice();
    each_row(rows, width, height, &context, #[inline(always)] |y, d| {
        let y_at = y as usize * long;
        let r = &plane[y_at..][..long];
        let above = if y > 0 { &plane[y_at - long..][..long] } else { r };
        let below = if y + 1 < height { &plane[y_at + long..][..long] } else { r };
        let across = if y > 0 && y + 1 < height { 0.5 } else { 1.0 };
        for (x, o) in d.chunks_exact_mut(4).enumerate() {
            if o[3] <= 0.0 {
                continue;
            }
            let left = if x > 0 { x - 1 } else { x };
            let right = if x + 1 < long { x + 1 } else { x };
            let sx = f64::from(r[right] - r[left]) / max(1, (right - left) as i32) as f64 * steep;
            let sy = f64::from(below[x] - above[x]) * across * steep;
            if sx == 0.0 && sy == 0.0 {
                continue;
            }
            let lit = (-sx * lx - sy * ly + lz) / (sx * sx + sy * sy + 1.0).sqrt() - lz;
            if lit > 0.0 {
                let k = min(1.0, lit * intensity * 1.5) as f32 * light.a;
                o[0] += (light.r - o[0]) * k;
                o[1] += (light.g - o[1]) * k;
                o[2] += (light.b - o[2]) * k;
            } else if lit < 0.0 {
                let k = min(1.0, -lit * intensity * 1.5) as f32 * shade.a;
                o[0] += (shade.r - o[0]) * k;
                o[1] += (shade.g - o[1]) * k;
                o[2] += (shade.b - o[2]) * k;
            }
        }
    });
    0
}

pub(crate) static RAGGED_PARAMETERS: Shared<[Parameter; 10]> = Shared([
    choice(c"edge", c"Edge", c"Cut\nRusty", 2, 0),
    color(c"rustColor", c"Rust Colour", 0.55, 0.27, 0.1, 1.0),
    number(c"border", c"Border", 0.0, 500.0, 8.0, 0.5, Some(c" px"), None),
    number(c"sharpness", c"Edge Sharpness", 0.0, 10.0, 1.0, 0.1, None, None),
    number(c"roughness", c"Roughness", 0.0, 100.0, 100.0, 1.0, Some(c" %"), None),
    number(c"detail", c"Detail Size", 5.0, 1000.0, 100.0, 1.0, Some(c" %"), None),
    number(c"complexity", c"Complexity", 1.0, 6.0, 3.0, 1.0, None, None),
    angle(c"evolution", c"Evolution", 0.0, None),
    number(c"boil", c"Boil", 0.0, 30.0, 0.0, 0.5, Some(c" per second"), None),
    number(c"seed", c"Seed", 0.0, 9999.0, 1.0, 1.0, None, None),
]);
pub(crate) static RAGGED_HELP: Shared<[*const c_char; 10]> = Shared([
    c"Cut: the bitten edge alone. Rusty: a band of Rust Colour along it".as_ptr(),
    c"The colour along a Rusty edge".as_ptr(),
    c"How deep the bites reach into the layer".as_ptr(),
    c"How crisp the bitten edge is".as_ptr(),
    c"How much of the Border the bites take".as_ptr(),
    c"How big the bites are, against the Border".as_ptr(),
    c"How many finer layers of noise roughen the bites' own edges".as_ptr(),
    c"Turns the noise smoothly; a whole turn comes back to where it started".as_ptr(),
    c"How many times a second the edge is drawn afresh: a hand-made, stop-motion jitter".as_ptr(),
    c"Another seed, other bites".as_ptr(),
]);
pub(crate) static BEVEL_PARAMETERS: Shared<[Parameter; 9]> = Shared([
    number(c"thickness", c"Edge Thickness", 0.0, 200.0, 6.0, 0.5, Some(c" px"), None),
    angle(c"angle", c"Light Angle", 120.0, None),
    number(c"height", c"Light Height", 0.0, 90.0, 40.0, 1.0, Some(c"°"), None),
    number(c"intensity", c"Light Intensity", 0.0, 100.0, 50.0, 1.0, Some(c" %"), None),
    color(c"light", c"Light Colour", 1.0, 1.0, 1.0, 1.0),
    color(c"shade", c"Shade Colour", 0.0, 0.0, 0.0, 1.0),
    choice(c"style", c"Style", c"Chisel\nRounded", 2, 0),
    choice(c"direction", c"Direction", c"Raised\nPressed", 2, 0),
    number(c"soften", c"Soften", 0.0, 50.0, 1.0, 0.5, Some(c" px"), None),
]);
pub(crate) static BEVEL_HELP: Shared<[*const c_char; 9]> = Shared([
    c"How far in from the edge the slope runs".as_ptr(),
    c"Where the light comes from: 90 is straight above".as_ptr(),
    c"How high the light stands: low light rakes the slopes, high light flattens them".as_ptr(),
    c"How strongly the slopes are lit and shaded".as_ptr(),
    c"The colour the lit slopes take".as_ptr(),
    c"The colour the shaded slopes take".as_ptr(),
    c"Chisel: straight slopes meeting in sharp ridges. Rounded: slopes that curve over".as_ptr(),
    c"Raised: the edges slope down to the outside. Pressed: they sink in".as_ptr(),
    c"Smooths the slopes' ridges".as_ptr(),
]);
