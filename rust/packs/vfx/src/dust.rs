// ---- Dust Away ---------------------------------------------------------------------------
// The layer crumbling into dust that the wind carries off. A front sweeps
// across it at Direction, made ragged by Roughness; every grain it passes
// lifts away -- carried Drift pixels along Wind by the time it has faded,
// each a little off that way by Scatter and swirled about by Swirl -- and
// fades over Life, a share of the whole sweep. Progress is how far it has
// all gone: key it from 0 (the layer whole) to 100 (blown away). A grain is a
// few of the layer's own pixels carried together, so the dust keeps the
// layer's colours. The grains are laid out on the layer's box, so a picture
// that changes under the effect crumbles the same way; and everything
// follows from Progress, so a frame is the same however it is reached.
use super::*;

const DA_PROGRESS: usize = 0;
const DA_DIRECTION: usize = 1;
const DA_ROUGHNESS: usize = 2;
const DA_GRAIN: usize = 3;
const DA_DRIFT: usize = 4;
const DA_WIND: usize = 5;
const DA_SCATTER: usize = 6;
const DA_SWIRL: usize = 7;
const DA_LIFE: usize = 8;
const DA_SEED: usize = 9;
pub(crate) unsafe extern "C" fn dust_inert(v: *const f32, n: i32) -> i32 {
    i32::from(!(value(values(v, n), DA_PROGRESS, 0.0) > 0.0))
}
pub(crate) unsafe extern "C" fn dust_reach(v: *const f32, n: i32, _scale: f64) -> f64 {
    let v = values(v, n);
    let drift = clamp(f64::from(value(v, DA_DRIFT, 240.0)), 0.0, 4000.0);
    let scatter = f64::from(clamp(divided(v, DA_SCATTER, 40.0, 100.0), 0.0, 1.0));
    let swirl = clamp(f64::from(value(v, DA_SWIRL, 20.0)), 0.0, 1000.0);
    let grain = clamp(f64::from(value(v, DA_GRAIN, 2.0)), 1.0, 16.0);
    min(4096.0, ((drift * (1.0 + scatter) + swirl + grain + 2.0) / 64.0).ceil() * 64.0)
}
/// Smooth value noise in [0, 1) on a lattice one unit apart.
#[inline(always)]
fn dust_noise(seed: u32, x: f64, y: f64) -> f64 {
    let fx = x.floor();
    let fy = y.floor();
    let ix = trunc_f64_i32(fx);
    let iy = trunc_f64_i32(fy);
    let mut tx = x - fx;
    let mut ty = y - fy;
    tx = tx * tx * (3.0 - 2.0 * tx);
    ty = ty * ty * (3.0 - 2.0 * ty);
    let at = |a: i32, b: i32| f64::from(hashed(seed, (a as u32).wrapping_mul(2654435761), (b as u32).wrapping_mul(40503).wrapping_add(17)));
    let top = at(ix, iy) * (1.0 - tx) + at(ix.wrapping_add(1), iy) * tx;
    let bottom = at(ix, iy.wrapping_add(1)) * (1.0 - tx) + at(ix.wrapping_add(1), iy.wrapping_add(1)) * tx;
    top * (1.0 - ty) + bottom * ty
}
/// a / b rounded down, for a of either sign.
fn dust_floor_divide(a: i32, b: i32) -> i32 {
    if a >= 0 {
        a / b
    } else {
        -((-a + b - 1) / b)
    }
}
#[derive(Clone, Copy, Default)]
struct DustGrain {
    x0: i32, // its first pixel where it lay, in the buffer (may lie outside it)
    y0: i32,
    dx: f32, // how far it has been carried, raster pixels
    dy: f32,
    alpha: f32, // how much of it is left
}
/// One pixel of a grain laid over the picture, weighted `k`.
unsafe fn dust_lay(line: *mut f32, x: i32, k: f32, s: &[f32], width: i32) {
    if line.is_null() || k <= 0.0 || x < 0 || x >= width {
        return;
    }
    let o = std::slice::from_raw_parts_mut(line.add(x as usize * 4), 4);
    let keep = 1.0 - s[3] * k;
    o[0] = s[0] * k + o[0] * keep;
    o[1] = s[1] * k + o[1] * keep;
    o[2] = s[2] * k + o[2] * keep;
    o[3] = s[3] * k + o[3] * keep;
}
pub(crate) unsafe extern "C" fn dust_process(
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
    if width <= 0 || height <= 0 {
        return 0;
    }
    let progress = f64::from(clamp(divided(v, DA_PROGRESS, 0.0, 100.0), 0.0, 1.0));
    if !(progress > 0.0) {
        return 0;
    }
    let place = raster_place(&context, width, height);
    let area = box_of(&context, width, height);
    let scale = scale_of(&context);
    let turn = f64::from(value(v, DA_DIRECTION, 0.0)) * PI / 180.0;
    let roughness = f64::from(clamp(divided(v, DA_ROUGHNESS, 35.0, 100.0), 0.0, 1.0));
    let mut grain = clamp(lround_f64(clamp(f64::from(value(v, DA_GRAIN, 2.0)), 1.0, 16.0) * scale), 1, 64);
    let drift = clamp(f64::from(value(v, DA_DRIFT, 240.0)), 0.0, 4000.0) * scale;
    let wind = f64::from(value(v, DA_WIND, -30.0)) * PI / 180.0;
    let scatter = f64::from(clamp(divided(v, DA_SCATTER, 40.0, 100.0), 0.0, 1.0));
    let swirl = clamp(f64::from(value(v, DA_SWIRL, 20.0)), 0.0, 1000.0) * scale;
    let life = f64::from(clamp(divided(v, DA_LIFE, 40.0, 100.0), 0.05, 1.0));
    let seed = scramble((max(0, whole(v, DA_SEED, 1)) as u32).wrapping_mul(7919).wrapping_add(11));
    let rows = Pixels::new(pixels, stride);
    let w = width as usize;
    // Where there is anything: each row's first and last pixel with some cover.
    let mut row_first = vec![width; height as usize];
    let mut row_last = vec![-1i32; height as usize];
    {
        let (first_slots, last_slots) = (Slots::new(&mut row_first), Slots::new(&mut row_last));
        for_rows(&context, height, #[inline(always)] |begin, end| {
            for y in begin..end {
                // SAFETY: row y of the picture, only read; its entries are this worker's alone.
                let line = unsafe { std::slice::from_raw_parts(rows.row_ptr(y) as *const f32, w * 4) };
                let mut first = 0usize;
                while first < w && !(line[first * 4 + 3] > 0.0) {
                    first += 1;
                }
                if first == w {
                    continue;
                }
                let mut last = w - 1;
                while !(line[last * 4 + 3] > 0.0) {
                    last -= 1;
                }
                unsafe {
                    *first_slots.at(y as usize) = first as i32;
                    *last_slots.at(y as usize) = last as i32;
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
    // The grains: squares Grain Size across laid from the pixel at the box's
    // middle (ax, ay here in the buffer), k across and l down -- so they stay
    // put on the layer however its raster is framed, and Grain Size grows
    // them out of its middle; those over the picture are k0.. and l0.., gw by
    // gh of them -- grown if there would be too many.
    let bx0 = trunc_f64_i32((area.x + area.w / 2.0).floor());
    let by0 = trunc_f64_i32((area.y + area.h / 2.0).floor());
    let ax = bx0 - place.x;
    let ay = by0 - place.y;
    let (mut k0, mut l0, mut gw, mut gh);
    loop {
        k0 = dust_floor_divide(cx0 - ax, grain);
        l0 = dust_floor_divide(cy0 - ay, grain);
        gw = dust_floor_divide(cx1 - ax, grain) - k0 + 1;
        gh = dust_floor_divide(cy1 - ay, grain) - l0 + 1;
        if f64::from(gw) * f64::from(gh) <= f64::from(1 << 20) || grain >= 256 {
            break;
        }
        grain += 1;
    }
    // Each grain's age: where the front reaches it, 0 on the side it starts
    // from to 1 on the far side of the box with the ragged noise mixed in, and
    // so how long ago it lifted, in lifetimes.
    let ux = turn.cos();
    let uy = turn.sin();
    let across = max(1.0, (area.w * ux).abs() + (area.h * uy).abs());
    let mx = area.x + area.w / 2.0;
    let my = area.y + area.h / 2.0;
    const LUMP: f64 = 48.0; // the ragged front's lumps, layer pixels
    let (gwu, ghu) = (gw as usize, gh as usize);
    let mut age = vec![0.0f32; gwu * ghu];
    let mut row_start = vec![0i32; ghu + 1]; // the grains in the air, counted by rows of them
    {
        let (age_slots, start_slots) = (Slots::new(&mut age), Slots::new(&mut row_start));
        for_rows(&context, gh, #[inline(always)] |begin, end| {
            for j in begin..end {
                let mut flying = 0i32;
                for i in 0..gw {
                    let k = k0 + i;
                    let l = l0 + j;
                    let px = f64::from(bx0) + (f64::from(k) + 0.5) * f64::from(grain); // its middle, in the raster
                    let py = f64::from(by0) + (f64::from(l) + 0.5) * f64::from(grain);
                    let s = ((px - mx) * ux + (py - my) * uy) / across + 0.5;
                    let ragged = dust_noise(seed, (px - mx) / scale / LUMP, (py - my) / scale / LUMP) * 0.75
                        + f64::from(hashed(seed, k as u32, (l as u32).wrapping_add(7))) * 0.25;
                    let reach = clamp(s * (1.0 - roughness) + ragged * roughness, 0.0, 1.0);
                    let a = ((progress * (1.0 + life) - reach) / life) as f32;
                    // SAFETY: row j of the ages is this worker's alone.
                    unsafe { *age_slots.at(j as usize * gwu + i as usize) = a };
                    flying += i32::from(a > 0.0 && a < 1.0);
                }
                unsafe { *start_slots.at(j as usize + 1) = flying };
            }
        });
    }
    for j in 0..ghu {
        row_start[j + 1] += row_start[j];
    }
    let count = row_start[ghu] as usize;
    // The grains in the air: carried along Wind, slowly at first as the wind
    // takes them, each its own way and speed by Scatter, swirled from side to
    // side by Swirl, fading as they go. Each takes its pixels with it, kept
    // here before the layer is cleared from under them.
    let cell_floats = grain as usize * grain as usize * 4;
    let mut flying = vec![DustGrain::default(); count];
    let mut kept = Scratch::new(count * cell_floats);
    let store = Shared32(kept.as_mut_ptr());
    if count > 0 {
        let flying_slots = Slots::new(&mut flying);
        let (age, row_start) = (&age, &row_start);
        for_rows(&context, gh, #[inline(always)] |begin, end| {
            for j in begin..end {
                let mut at = row_start[j as usize] as usize;
                for i in 0..gw {
                    let a = f64::from(age[j as usize * gwu + i as usize]);
                    if !(a > 0.0 && a < 1.0) {
                        continue;
                    }
                    let k = k0 + i;
                    let l = l0 + j;
                    let h1 = f64::from(hashed(seed, k as u32, (l as u32).wrapping_mul(3).wrapping_add(1)));
                    let h2 = f64::from(hashed(seed, k as u32, (l as u32).wrapping_mul(3).wrapping_add(2)));
                    let h3 = f64::from(hashed(seed, k as u32, (l as u32).wrapping_mul(3).wrapping_add(3)));
                    let heading = wind + (h2 - 0.5) * scatter * PI / 2.0;
                    let far = drift * a * a * (1.0 + (h1 - 0.5) * scatter * 2.0);
                    let side = swirl * (a * PI * 3.0 + h3 * 2.0 * PI).sin() * a;
                    let d = DustGrain {
                        x0: ax + k * grain,
                        y0: ay + l * grain,
                        dx: (heading.cos() * far - heading.sin() * side) as f32,
                        dy: (heading.sin() * far + heading.cos() * side) as f32,
                        alpha: (1.0 - a) as f32,
                    };
                    // SAFETY: the grains of row j are this worker's alone.
                    unsafe { *flying_slots.at(at) = d };
                    let to = unsafe { std::slice::from_raw_parts_mut(store.at(at * cell_floats), cell_floats) };
                    for sy in 0..grain {
                        let y = d.y0 + sy;
                        let cell = &mut to[sy as usize * grain as usize * 4..(sy as usize + 1) * grain as usize * 4];
                        if y < 0 || y >= height {
                            cell.fill(0.0);
                            continue;
                        }
                        // SAFETY: row y of the picture, only read.
                        let line = unsafe { std::slice::from_raw_parts(rows.row_ptr(y) as *const f32, w * 4) };
                        for sx in 0..grain {
                            let x = d.x0 + sx;
                            let target = &mut cell[sx as usize * 4..sx as usize * 4 + 4];
                            if x < 0 || x >= width {
                                target.fill(0.0);
                            } else {
                                target.copy_from_slice(&line[x as usize * 4..x as usize * 4 + 4]);
                            }
                        }
                    }
                    at += 1;
                }
            }
        });
    }
    // The layer is left only where the front has not yet been: each row's
    // pixels cleared a grain's width at a time.
    {
        let (age, row_first, row_last) = (&age, &row_first, &row_last);
        for_rows(&context, cy1 - cy0 + 1, #[inline(always)] |begin, end| {
            for yy in begin..end {
                let y = cy0 + yy;
                if row_last[y as usize] < 0 {
                    continue;
                }
                // SAFETY: row y of the picture, this worker's alone.
                let line = unsafe { rows.floats(y, w * 4) };
                let ages = &age[(dust_floor_divide(y - ay, grain) - l0) as usize * gwu..];
                let mut x = row_first[y as usize];
                let mut k = dust_floor_divide(x - ax, grain);
                while x <= row_last[y as usize] {
                    let next = min(ax + (k + 1) * grain, row_last[y as usize] + 1);
                    if ages[(k - k0) as usize] > 0.0 {
                        line[x as usize * 4..next as usize * 4].fill(0.0);
                    }
                    x = next;
                    k += 1;
                }
            }
        });
    }
    if count == 0 {
        return 0;
    }
    // Every worker lays the grains that land in its own rows, in the order the
    // grains were made: the same picture on one core or many. Only the rows of
    // grains that can reach its rows are looked through: a grain lands at most
    // its furthest carry from where it lay.
    let carry = trunc_f64_i32((drift * (1.0 + scatter) + swirl).ceil()) + 2;
    let (flying, row_start) = (&flying, &row_start);
    let cells: &[f32] = std::slice::from_raw_parts(store.at(0) as *const f32, count * cell_floats);
    for_rows(&context, height, #[inline(always)] |begin, end| {
        let j0 = max(0, dust_floor_divide(begin - carry - grain - ay, grain) - l0);
        let j1 = min(gh - 1, dust_floor_divide(end + carry - ay, grain) - l0);
        if j1 < j0 {
            return;
        }
        for g in row_start[j0 as usize] as usize..row_start[j1 as usize + 1] as usize {
            let d = &flying[g];
            let fx = d.dx.floor();
            let fy = d.dy.floor();
            let top = d.y0 + trunc_i32(fy);
            if top + grain < begin || top >= end {
                continue;
            }
            let tx = d.dx - fx;
            let ty = d.dy - fy;
            let w00 = (1.0 - tx) * (1.0 - ty) * d.alpha;
            let w10 = tx * (1.0 - ty) * d.alpha;
            let w01 = (1.0 - tx) * ty * d.alpha;
            let w11 = tx * ty * d.alpha;
            let cell_pixels = &cells[g * cell_floats..(g + 1) * cell_floats];
            for sy in 0..grain {
                let ty0 = top + sy;
                if ty0 + 1 < begin || ty0 >= end {
                    continue;
                }
                // SAFETY: only the rows from begin to end, which are this worker's alone, are written.
                let upper = if ty0 >= begin { unsafe { rows.row_ptr(ty0) } } else { std::ptr::null_mut() };
                let lower = if ty0 + 1 < end { unsafe { rows.row_ptr(ty0 + 1) } } else { std::ptr::null_mut() };
                for sx in 0..grain {
                    let s = &cell_pixels[(sy as usize * grain as usize + sx as usize) * 4..][..4];
                    if !(s[3] > 0.0) {
                        continue;
                    }
                    let tx0 = d.x0 + sx + trunc_i32(fx);
                    unsafe {
                        dust_lay(upper, tx0, w00, s, width);
                        dust_lay(upper, tx0 + 1, w10, s, width);
                        dust_lay(lower, tx0, w01, s, width);
                        dust_lay(lower, tx0 + 1, w11, s, width);
                    }
                }
            }
        }
    });
    0
}
pub(crate) static DUST_PARAMETERS: Shared<[Parameter; 10]> = Shared([
    number(c"progress", c"Progress", 0.0, 100.0, 0.0, 0.1, Some(c" %"), None),
    angle(c"direction", c"Direction", 0.0, None),
    number(c"roughness", c"Roughness", 0.0, 100.0, 35.0, 1.0, Some(c" %"), None),
    number(c"grain", c"Grain Size", 1.0, 16.0, 2.0, 1.0, Some(c" px"), None),
    number(c"drift", c"Drift", 0.0, 4000.0, 240.0, 1.0, Some(c" px"), None),
    angle(c"wind", c"Wind", -30.0, None),
    number(c"scatter", c"Scatter", 0.0, 100.0, 40.0, 1.0, Some(c" %"), None),
    number(c"swirl", c"Swirl", 0.0, 1000.0, 20.0, 1.0, Some(c" px"), None),
    number(c"life", c"Life", 5.0, 100.0, 40.0, 1.0, Some(c" %"), None),
    number(c"seed", c"Seed", 0.0, 10000.0, 1.0, 1.0, None, None),
]);

pub(crate) static DUST_HELP: Shared<[*const c_char; 10]> = Shared([
    c"How far the layer has crumbled away: key it from 0 (whole) to 100 (all blown away)".as_ptr(),
    c"Which way the crumbling sweeps across the layer: 0 from left to right, 90 from top to bottom".as_ptr(),
    c"How ragged the crumbling edge is: 0 a straight front, 100 patches all over".as_ptr(),
    c"How big each grain of dust is".as_ptr(),
    c"How far a grain is carried before it has faded away".as_ptr(),
    c"Which way the wind carries the dust: 0 to the right, -90 straight up".as_ptr(),
    c"How much each grain strays from the wind's way and speed".as_ptr(),
    c"How far the grains swirl from side to side as they go".as_ptr(),
    c"How long a grain lasts in the air, as a share of the whole sweep".as_ptr(),
    c"Another number, another crumbling".as_ptr(),
]);

