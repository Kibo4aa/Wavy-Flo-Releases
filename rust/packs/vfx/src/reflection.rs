// ---- Floor Reflection --------------------------------------------------------------------
// The layer mirrored on a shiny floor under it: the reflection starts right
// under what shows (or under the layer's box), fades as it goes down, blurs
// the further it lies from the floor, can be squashed as a floor seen from
// above is, rippled as on water, and tinted. The layer stays in front of it.
//
// Premultiplied, the whole layer: each row under the floor is the row the
// same way above it (Squash spaces them), pushed sideways by the ripples and
// faded as (1 - d / Fade Length)^2; then blurred twice over with boxes that
// widen row by row -- running sums, so a wide blur costs what a narrow one
// does.
use super::*;

const FR_FLOOR: usize = 0;
const FR_OFFSET: usize = 1;
const FR_STRENGTH: usize = 2;
const FR_LENGTH: usize = 3;
const FR_SQUASH: usize = 4;
const FR_BLUR: usize = 5;
const FR_RIPPLES: usize = 6;
const FR_RIPPLE_SIZE: usize = 7;
const FR_RIPPLE_SPEED: usize = 8;
const FR_TINT: usize = 9;
const FR_SHOW: usize = FR_TINT + 4;
// The controls' places, for reflection_controls().
const FRP_RIPPLE_SIZE: i32 = 7;
const FRP_RIPPLE_SPEED: i32 = 8;
const _: () = assert!(FR_SHOW == 13, "the values' places");
fn reflection_still(v: &[f32]) -> bool {
    // The reflection alone always changes the layer: it goes.
    if clamp(whole(v, FR_SHOW, 0), 0, 1) == 1 {
        return false;
    }
    !(clamp(value(v, FR_STRENGTH, 45.0), 0.0, 100.0) > 0.0)
}
pub(crate) unsafe extern "C" fn reflection_inert(v: *const f32, n: i32) -> i32 {
    i32::from(reflection_still(values(v, n)))
}
pub(crate) unsafe extern "C" fn reflection_varies(v: *const f32, n: i32) -> i32 {
    let v = values(v, n);
    i32::from(!reflection_still(v) && clamp(value(v, FR_RIPPLES, 0.0), 0.0, 100.0) > 0.0 && clamp(value(v, FR_RIPPLE_SPEED, 1.0), 0.0, 10.0) > 0.0)
}
/// Room under the layer for the reflection: the offset down, its length, the
/// blur past it and the ripples' push.
pub(crate) unsafe extern "C" fn reflection_reach(v: *const f32, n: i32, _scale: f64) -> f64 {
    let v = values(v, n);
    if reflection_still(v) {
        return 0.0;
    }
    let below = max(0.0, f64::from(clamp(value(v, FR_OFFSET, 0.0), -1000.0, 1000.0)))
        + clamp(f64::from(value(v, FR_LENGTH, 160.0)), 1.0, 2000.0)
        + clamp(f64::from(value(v, FR_BLUR, 8.0)), 0.0, 200.0)
        + clamp(f64::from(value(v, FR_RIPPLES, 0.0)), 0.0, 100.0)
        + 2.0;
    (below / 16.0).ceil() * 16.0
}
/// Past the layer itself, which it takes all of: as much of the reflection as is
/// blurred into a pixel of it, by two boxes half as wide either side.
pub(crate) unsafe extern "C" fn reflection_reads(v: *const f32, n: i32, _scale: f64, _: *const Context) -> f64 {
    clamp(f64::from(value(values(v, n), FR_BLUR, 8.0)), 0.0, 200.0)
}
/// A row's (or a column's) boxes, `half` either side of each pixel's own
/// width, over the running sums `sums` (count + 1 of them, four channels):
/// clear beyond the ends.
#[inline(always)]
fn reflection_box(sums: &[f64], count: i32, i: i32, half: f32, out: &mut [f32]) {
    let up_to = |t: f64, c: usize| -> f64 {
        let t = clamp(t, 0.0, f64::from(count));
        let k = min(trunc_f64_i32(t), count - 1) as usize;
        let f = t - k as f64;
        sums[k * 4 + c] + (sums[(k + 1) * 4 + c] - sums[k * 4 + c]) * f
    };
    let a = f64::from(i) - f64::from(half);
    let b = f64::from(i) + 1.0 + f64::from(half);
    let across = 2.0 * f64::from(half) + 1.0;
    for c in 0..4 {
        out[c] = max(0.0, (up_to(b, c) - up_to(a, c)) / across) as f32;
    }
}
pub(crate) unsafe extern "C" fn reflection_process(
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
    if width <= 0 || height <= 0 || reflection_still(v) {
        return 0;
    }
    let scale = scale_of(&context) as f32;
    let alone = clamp(whole(v, FR_SHOW, 0), 0, 1) == 1;
    let strength = clamp(value(v, FR_STRENGTH, 45.0), 0.0, 100.0) / 100.0;
    let length = max(0.5, clamp(value(v, FR_LENGTH, 160.0), 1.0, 2000.0) * scale);
    let squash = clamp(value(v, FR_SQUASH, 100.0), 10.0, 300.0) / 100.0;
    let blur = clamp(value(v, FR_BLUR, 8.0), 0.0, 200.0) * scale;
    let ripples = clamp(value(v, FR_RIPPLES, 0.0), 0.0, 100.0) * scale;
    let ripple_size = max(1.0, clamp(value(v, FR_RIPPLE_SIZE, 14.0), 2.0, 400.0) * scale);
    let phase = context.seconds as f32 * clamp(value(v, FR_RIPPLE_SPEED, 1.0), 0.0, 10.0);
    let tint = colour_at(v, FR_TINT, Colour { r: 1.0, g: 1.0, b: 1.0, a: 1.0 });
    let tinted = [1.0 + (tint.r - 1.0) * tint.a, 1.0 + (tint.g - 1.0) * tint.a, 1.0 + (tint.b - 1.0) * tint.a, 1.0f32];
    let rows_in = Pixels::new(pixels, stride);
    let (wu, hu) = (width as usize, height as usize);
    let area = box_of(&context, width, height);
    // The ripples' crests curve across from the middle of the layer's box, so
    // they stay put on the layer however its raster is framed, and Ripple Size
    // spreads them out of its middle.
    let mid_x = (area.x + area.w / 2.0) as f32;
    let clear_all = || {
        for_rows(&context, height, #[inline(always)] |begin, end| {
            for y in begin..end {
                // SAFETY: row y of the picture, this worker's alone.
                unsafe { rows_in.floats(y, wu * 4) }.fill(0.0);
            }
        });
    };
    // Where the floor lies, in raster rows: under the lowest row that shows, or
    // under the layer's box; then moved by the offset.
    let mut floor_y;
    if clamp(whole(v, FR_FLOOR, 0), 0, 1) == 0 {
        let mut shows = vec![false; hu];
        {
            let shows_slots = Slots::new(&mut shows);
            for_rows(&context, height, #[inline(always)] |begin, end| {
                for y in begin..end {
                    // SAFETY: row y of the picture, only read.
                    let p = unsafe { std::slice::from_raw_parts(rows_in.row_ptr(y) as *const f32, wu * 4) };
                    let mut any = false;
                    let mut x = 0;
                    while x < wu && !any {
                        any = p[x * 4 + 3] > 0.02;
                        x += 1;
                    }
                    unsafe { *shows_slots.at(y as usize) = any };
                }
            });
        }
        let mut lowest = height - 1;
        while lowest >= 0 && !shows[lowest as usize] {
            lowest -= 1;
        }
        if lowest < 0 {
            if alone {
                clear_all();
            }
            return 0;
        }
        floor_y = f64::from(lowest) + 1.0;
    } else {
        floor_y = area.y + area.h;
    }
    floor_y += f64::from(clamp(value(v, FR_OFFSET, 0.0), -1000.0, 1000.0)) * f64::from(scale);
    // The reflection's rows: from the floor to where it has faded away, and the blur past that.
    let top = trunc_f64_i32(clamp(floor_y.floor(), 0.0, f64::from(height)));
    let bottom = trunc_f64_i32(clamp((floor_y + f64::from(length) + f64::from(blur) + 1.0).ceil(), f64::from(top), f64::from(height)));
    if bottom <= top {
        if alone {
            clear_all();
        }
        return 0;
    }
    let rows = bottom - top;
    let cells = rows as usize * wu * 4;
    let mut kept_mirror = Scratch::new(cells);
    let mut kept_spare = Scratch::new(cells);
    let mirror = Shared32(kept_mirror.as_mut_ptr());
    let spare = Shared32(kept_spare.as_mut_ptr());
    let distance_of = {
        #[inline(always)]
        |i: i32| -> f32 { (f64::from(top + i) + 0.5 - floor_y) as f32 }
    };
    // The layer's premultiplied colour between pixels, clear beyond the raster.
    let sample = {
        #[inline(always)]
        |mut sx: f32, mut sy: f32| -> [f32; 4] {
            sx -= 0.5;
            sy -= 0.5;
            let fx = sx.floor();
            let fy = sy.floor();
            let x0 = trunc_i32(fx);
            let y0 = trunc_i32(fy);
            let tx = sx - fx;
            let ty = sy - fy;
            let mut out = [0.0f32; 4];
            for dy in 0..=1 {
                let py = y0.wrapping_add(dy);
                if py < 0 || py >= height {
                    continue;
                }
                let wy = if dy == 0 { 1.0 - ty } else { ty };
                for dx in 0..=1 {
                    let px = x0.wrapping_add(dx);
                    if px < 0 || px >= width {
                        continue;
                    }
                    let w = wy * (if dx == 0 { 1.0 - tx } else { tx });
                    for c in 0..4 {
                        // SAFETY: a pixel of the layer, only read.
                        out[c] += unsafe { *rows_in.row_ptr(py).add(px as usize * 4 + c) } * w;
                    }
                }
            }
            out
        }
    };
    for_rows(&context, rows, #[inline(always)] |begin, end| {
        for i in begin..end {
            // SAFETY: row i of the mirror is this worker's alone.
            let o = unsafe { std::slice::from_raw_parts_mut(mirror.at(i as usize * wu * 4), wu * 4) };
            let d = distance_of(i);
            let t = min(d / length, 1.0);
            let fade = (1.0 - t) * (1.0 - t) * strength;
            if !(d > 0.0) || !(fade > 0.0) {
                o.fill(0.0);
                continue;
            }
            // The row as far above the floor, Squash apart; the ripples push it
            // sideways, growing over their first wave, their crests curving gently
            // across.
            let sy = (floor_y - f64::from(d) / f64::from(squash)) as f32;
            let swell = ripples * min(d / ripple_size, 1.0);
            let along = TAU * (d / ripple_size - phase);
            for x in 0..wu {
                let wave = if swell > 0.0 { swell * (along + 1.8 * (TAU * (x as f32 + 0.5 - mid_x) / (ripple_size * 5.3)).sin()).sin() } else { 0.0 };
                let c = sample(x as f32 + 0.5 + wave, sy);
                for k in 0..4 {
                    o[x * 4 + k] = c[k] * fade * tinted[k];
                }
            }
        }
    });
    // Blurred the further from the floor: two rounds of a box each way, each
    // reaching half the blur, so together they reach Blur by Fade Length.
    if blur > 0.0 {
        let half_of = {
            #[inline(always)]
            |i: i32| -> f32 {
                let d = distance_of(i);
                if d > 0.0 {
                    blur * min(d / length, 1.0) * 0.5
                } else {
                    0.0
                }
            }
        };
        for _round in 0..2 {
            for_rows(&context, rows, #[inline(always)] |begin, end| {
                let mut sums = vec![0.0f64; (wu + 1) * 4];
                for i in begin..end {
                    // SAFETY: row i of the spare is this worker's alone; the mirror is only read.
                    let input = unsafe { std::slice::from_raw_parts(mirror.at(i as usize * wu * 4) as *const f32, wu * 4) };
                    let out = unsafe { std::slice::from_raw_parts_mut(spare.at(i as usize * wu * 4), wu * 4) };
                    let half = half_of(i);
                    if !(half > 0.0) {
                        out.copy_from_slice(input);
                        continue;
                    }
                    for x in 0..wu {
                        for c in 0..4 {
                            sums[(x + 1) * 4 + c] = sums[x * 4 + c] + f64::from(input[x * 4 + c]);
                        }
                    }
                    for x in 0..wu {
                        reflection_box(&sums, width, x as i32, half, &mut out[x * 4..x * 4 + 4]);
                    }
                }
            });
            for_rows(&context, width, #[inline(always)] |begin, end| {
                let mut sums = vec![0.0f64; (rows as usize + 1) * 4];
                for x in begin..end {
                    for i in 0..rows {
                        for c in 0..4 {
                            // SAFETY: the spare is only read here; column x is this worker's alone.
                            let s = unsafe { *spare.at((i as usize * wu + x as usize) * 4 + c) };
                            sums[(i as usize + 1) * 4 + c] = sums[i as usize * 4 + c] + f64::from(s);
                        }
                    }
                    for i in 0..rows {
                        // SAFETY: column x of the mirror is this worker's alone.
                        let out = unsafe { std::slice::from_raw_parts_mut(mirror.at((i as usize * wu + x as usize) * 4), 4) };
                        let half = half_of(i);
                        if !(half > 0.0) {
                            for c in 0..4 {
                                out[c] = unsafe { *spare.at((i as usize * wu + x as usize) * 4 + c) };
                            }
                            continue;
                        }
                        reflection_box(&sums, rows, i, half, out);
                    }
                }
            });
        }
    }
    // Under the layer, which stays in front; or alone.
    for_rows(&context, height, #[inline(always)] |begin, end| {
        for y in begin..end {
            // SAFETY: row y of the picture, this worker's alone.
            let o = unsafe { rows_in.floats(y, wu * 4) };
            if y < top || y >= bottom {
                if alone {
                    o.fill(0.0);
                }
                continue;
            }
            // SAFETY: the mirror is only read now.
            let r = unsafe { std::slice::from_raw_parts(mirror.at((y - top) as usize * wu * 4) as *const f32, wu * 4) };
            if alone {
                o.copy_from_slice(r);
                continue;
            }
            for x in 0..wu {
                let q = &mut o[x * 4..x * 4 + 4];
                let keep = 1.0 - q[3];
                if !(keep > 0.0) {
                    continue;
                }
                for c in 0..4 {
                    q[c] += r[x * 4 + c] * keep;
                }
            }
        }
    });
    0
}
pub(crate) unsafe extern "C" fn reflection_controls(v: *const f32, n: i32, parameter: i32) -> u32 {
    if (parameter == FRP_RIPPLE_SIZE || parameter == FRP_RIPPLE_SPEED) && !(clamp(value(values(v, n), FR_RIPPLES, 0.0), 0.0, 100.0) > 0.0) {
        return WFX_CONTROL_DIMMED;
    }
    0
}
pub(crate) static REFLECTION_PARAMETERS: Shared<[Parameter; 11]> = Shared([
    choice(c"floor", c"Floor", c"Under What Shows\nLayer's Bottom Edge", 2, 0),
    number(c"offset", c"Floor Offset", -1000.0, 1000.0, 0.0, 1.0, Some(c" px"), None),
    number(c"strength", c"Reflection", 0.0, 100.0, 45.0, 1.0, Some(c" %"), None),
    number(c"length", c"Fade Length", 1.0, 2000.0, 160.0, 1.0, Some(c" px"), None),
    number(c"squash", c"Squash", 10.0, 300.0, 100.0, 1.0, Some(c" %"), None),
    number(c"blur", c"Blur", 0.0, 200.0, 8.0, 0.5, Some(c" px"), None),
    number(c"ripples", c"Ripples", 0.0, 100.0, 0.0, 0.5, Some(c" px"), None),
    number(c"rippleSize", c"Ripple Size", 2.0, 400.0, 14.0, 0.5, Some(c" px"), None),
    number(c"rippleSpeed", c"Ripple Speed", 0.0, 10.0, 1.0, 0.05, None, None),
    color(c"tint", c"Tint", 1.0, 1.0, 1.0, 1.0),
    choice(c"show", c"Show", c"Layer and Reflection\nReflection Only", 2, 0),
]);

pub(crate) static REFLECTION_HELP: Shared<[*const c_char; 11]> = Shared([
    c"Where the floor lies: right under the lowest part of the layer that shows, or under the layer's box".as_ptr(),
    c"Moves the floor down (or up, below 0) from there, in layer pixels".as_ptr(),
    c"How strongly the reflection shows at the floor".as_ptr(),
    c"How far under the floor the reflection fades away, in layer pixels".as_ptr(),
    c"How tall the reflection is: below 100 % flattened, as on a floor seen from above".as_ptr(),
    c"How blurred the reflection is by the end of Fade Length: 0 for a mirror-like floor, more for satin".as_ptr(),
    c"How far ripples push the reflection sideways, as on water".as_ptr(),
    c"How far apart the ripples are".as_ptr(),
    c"How fast the ripples travel".as_ptr(),
    c"Colours the reflection: its colour is multiplied by the tint, as much as the tint's alpha".as_ptr(),
    c"The layer with its reflection, or the reflection alone".as_ptr(),
]);

