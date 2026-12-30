// ---- Star Glints ---------------------------------------------------------------------
// Long, thin streaks of light out of the brightest parts of the picture, as a
// star filter draws them. A ray is a fall-off carried once along a line each
// way. Rays at an angle are carried along the rows of a grid laid along them,
// then sampled back; rays along the picture's own rows and columns need no grid.
use super::*;
use wavy_sdk::{angle, toggle};
use wavy_sdk::{trunc_f64_i32, Slots};

const SG_SOFTNESS: usize = 1;
const SG_POINTS: usize = 2;
const SG_ANGLE: usize = 3;
const SG_LENGTH: usize = 4;
const SG_INTENSITY: usize = 5;
const SG_COLOUR: usize = 6;
const SG_SPECTRUM: usize = SG_COLOUR + 4;
const SG_RAYS_ONLY: usize = SG_SPECTRUM + 1;

pub(crate) unsafe extern "C" fn star_inert(v: *const f32, n: i32) -> i32 {
    let v = values(v, n);
    if value(v, SG_RAYS_ONLY, 0.0) >= 0.5 {
        return 0;
    }
    i32::from(
        clamp(divided(v, SG_INTENSITY, 400.0, 100.0), 0.0, 20.0) * clamp(value(v, SG_COLOUR + 3, 1.0), 0.0, 1.0) <= 0.0
            || value(v, SG_LENGTH, 100.0) <= 0.0,
    )
}
/// A ray is down to e^-4 a Length away and to e^-6 at one and a half, where the
/// room round the layer ends; Spectrum stretches red's rays by up to 35 %.
pub(crate) unsafe extern "C" fn star_reach(v: *const f32, n: i32, _scale: f64) -> f64 {
    let v = values(v, n);
    let length = clamp(f64::from(value(v, SG_LENGTH, 100.0)), 0.0, 2000.0);
    if length <= 0.0 {
        return 0.0;
    }
    let spectrum = clamp(f64::from(divided(v, SG_SPECTRUM, 0.0, 100.0)), 0.0, 1.0);
    (length * (1.0 + 0.35 * spectrum) * 1.5 / 16.0).ceil() * 16.0
}
/// How far off the light that a pixel catches may have set out: as far as a row
/// of bright pixels still adds a tenth of a step of 255, all the rays together.
pub(crate) unsafe extern "C" fn star_reads(v: *const f32, n: i32, _scale: f64, _: *const Context) -> f64 {
    let v = values(v, n);
    let length = clamp(f64::from(value(v, SG_LENGTH, 100.0)), 0.0, 2000.0);
    let spectrum = clamp(f64::from(divided(v, SG_SPECTRUM, 0.0, 100.0)), 0.0, 1.0);
    let gain = f64::from(clamp(divided(v, SG_INTENSITY, 400.0, 100.0), 0.0, 20.0) * clamp(value(v, SG_COLOUR + 3, 1.0), 0.0, 1.0));
    let rays = 2.0 * f64::from(clamp(whole(v, SG_POINTS, 1), 0, 3) + 1);
    let seen = max(gain * rays * 2550.0, 1.0).ln();
    length * (1.0 + 0.35 * spectrum) / 4.0 * seen
}
/// Light below a millionth is left out.
const FAINT: f32 = 1e-6;
type Four = [f32; 4];
const ZERO: Four = [0.0; 4];
#[inline(always)]
fn load(p: &[f32], at: usize) -> Four {
    let s = &p[at..at + 4];
    [s[0], s[1], s[2], s[3]]
}
#[inline(always)]
fn store(p: &mut [f32], at: usize, a: Four) {
    p[at..at + 4].copy_from_slice(&a);
}
#[inline(always)]
fn add4(a: Four, b: Four) -> Four {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2], a[3] + b[3]]
}
#[inline(always)]
fn mul4(a: Four, b: Four) -> Four {
    [a[0] * b[0], a[1] * b[1], a[2] * b[2], a[3] * b[3]]
}
#[inline(always)]
fn faint(a: Four) -> bool {
    !(a[0] > FAINT || a[1] > FAINT || a[2] > FAINT || a[3] > FAINT)
}
/// Light carried both ways along a line of pixels, of which only first..last
/// send any out and only lo..hi are wanted. Added to `out`; or, where `add` is
/// false, put there, and then only within the span it gives back.
#[allow(clippy::too_many_arguments)]
#[inline(always)]
fn ray(input: &[f32], out: &mut [f32], lo: i32, hi: i32, first: i32, last: i32, fall: Four, add: bool) -> (i32, i32) {
    let mut carried = ZERO;
    let mut i = first;
    while i <= last {
        let at = 4 * i as usize;
        let put = if add { add4(load(out, at), carried) } else { carried };
        store(out, at, put);
        carried = add4(load(input, at), mul4(fall, carried));
        if ((i - first) & 15) == 15 && faint(carried) {
            carried = ZERO;
        }
        i += 1;
    }
    while i <= hi {
        if ((i - last) & 15) == 1 && faint(carried) {
            break;
        }
        let at = 4 * i as usize;
        let put = if add { add4(load(out, at), carried) } else { carried };
        store(out, at, put);
        carried = mul4(fall, carried);
        i += 1;
    }
    let to = i - 1;
    carried = ZERO;
    i = last;
    while i >= first {
        let at = 4 * i as usize;
        let put = add4(load(out, at), carried);
        store(out, at, put);
        carried = add4(load(input, at), mul4(fall, carried));
        if ((last - i) & 15) == 15 && faint(carried) {
            carried = ZERO;
        }
        i -= 1;
    }
    while i >= lo {
        if ((first - i) & 15) == 1 && faint(carried) {
            break;
        }
        let at = 4 * i as usize;
        let put = if add { add4(load(out, at), carried) } else { carried };
        store(out, at, put);
        carried = mul4(fall, carried);
        i -= 1;
    }
    (i + 1, to)
}
const COLUMNS: i32 = 32;
// Turned rays are sampled in blocks: 16 rows by 64 points.
const BAND: i32 = 16;
const BLOCK: i32 = 64;
/// The same down `columns` columns from `column` on, added to the picture, side
/// by side so each step down reads a run along a row.
///
/// # Safety
/// These columns of the picture are this worker's alone.
#[allow(clippy::too_many_arguments)]
unsafe fn columns_down(
    input: &[f32],
    in_pitch: usize,
    picture: &Pixels,
    rows: i32,
    column: i32,
    columns: i32,
    first: i32,
    last: i32,
    fall: Four,
) {
    let count = columns as usize;
    let mut carried = [ZERO; COLUMNS as usize];
    let step = |carried: &mut [Four; COLUMNS as usize], y: i32, lit: bool| {
        let a = &input[y as usize * in_pitch + column as usize * 4..][..count * 4];
        // SAFETY: the columns' run of row y, this worker's alone.
        let o = unsafe { std::slice::from_raw_parts_mut(picture.row_ptr(y).add(column as usize * 4), count * 4) };
        for k in 0..count {
            let put = add4(load(o, 4 * k), carried[k]);
            store(o, 4 * k, put);
            carried[k] = if lit { add4(load(a, 4 * k), mul4(fall, carried[k])) } else { mul4(fall, carried[k]) };
        }
    };
    let all_faint = |carried: &[Four; COLUMNS as usize]| carried[..count].iter().all(|&c| faint(c));
    let drop_faint = |carried: &mut [Four; COLUMNS as usize]| {
        for c in &mut carried[..count] {
            if faint(*c) {
                *c = ZERO;
            }
        }
    };
    for y in first..=last {
        step(&mut carried, y, true);
        if ((y - first) & 15) == 15 {
            drop_faint(&mut carried);
        }
    }
    for y in last + 1..rows {
        if ((y - last) & 15) == 1 && all_faint(&carried) {
            break;
        }
        step(&mut carried, y, false);
    }
    carried = [ZERO; COLUMNS as usize];
    let mut y = last;
    while y >= first {
        step(&mut carried, y, true);
        if ((last - y) & 15) == 15 {
            drop_faint(&mut carried);
        }
        y -= 1;
    }
    let mut y = first - 1;
    while y >= 0 {
        if ((first - y) & 15) == 1 && all_faint(&carried) {
            break;
        }
        step(&mut carried, y, false);
        y -= 1;
    }
}
/// A place between pixels of a packed picture: its four neighbours, mixed by
/// nearness; clear outside the picture.
#[inline(always)]
fn sample(picture: &[f32], width: i32, height: i32, x: i32, y: i32, fx: f32, fy: f32) -> Four {
    let left = [1.0 - fx; 4];
    let right = [fx; 4];
    let (upper, lower);
    if x >= 0 && y >= 0 && x + 1 < width && y + 1 < height {
        let mut at = (y as usize * width as usize + x as usize) * 4;
        upper = add4(mul4(load(picture, at), left), mul4(load(picture, at + 4), right));
        at += width as usize * 4;
        lower = add4(mul4(load(picture, at), left), mul4(load(picture, at + 4), right));
    } else {
        let at = |px: i32, py: i32| {
            if px >= 0 && py >= 0 && px < width && py < height {
                load(picture, (py as usize * width as usize + px as usize) * 4)
            } else {
                ZERO
            }
        };
        upper = add4(mul4(at(x, y), left), mul4(at(x + 1, y), right));
        lower = add4(mul4(at(x, y + 1), left), mul4(at(x + 1, y + 1), right));
    }
    add4(mul4(upper, [1.0 - fy; 4]), mul4(lower, [fy; 4]))
}
pub(crate) unsafe extern "C" fn star_process(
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
    let rays_only = value(v, SG_RAYS_ONLY, 0.0) >= 0.5;
    let tint = colour_at(v, SG_COLOUR, Colour { r: 1.0, g: 1.0, b: 1.0, a: 1.0 });
    let gain = clamp(divided(v, SG_INTENSITY, 400.0, 100.0), 0.0, 20.0) * tint.a;
    let scale = scale_of(&context);
    let length = clamp(f64::from(value(v, SG_LENGTH, 100.0)), 0.0, 2000.0) * scale;
    let threshold = clamp(divided(v, 0, 75.0, 100.0), 0.0, 1.0);
    let softness = clamp(divided(v, SG_SOFTNESS, 10.0, 100.0), 0.0, 1.0);
    // How much of a pixel shines.
    let shine = |p: &[f32]| {
        let luma = 0.2126 * p[0] + 0.7152 * p[1] + 0.0722 * p[2];
        if softness > 0.0 {
            smooth01((luma - threshold) / softness + 0.5)
        } else if luma >= threshold {
            1.0
        } else {
            0.0
        }
    };
    let rows = Pixels::new(pixels, stride);
    let wide = width as usize;
    if gain <= 0.0 || !(length > 0.0) {
        // No rays: Rays Only still shows what shines.
        if rays_only {
            each_row(rows, width, height, &context, #[inline(always)] |_, p| {
                for p in p.chunks_exact_mut(4) {
                    let w = shine(p);
                    p[0] = min(1.0, p[0] * w);
                    p[1] = min(1.0, p[1] * w);
                    p[2] = min(1.0, p[2] * w);
                    p[3] = max(max(p[0], p[1]), p[2]);
                }
            });
        }
        return 0;
    }
    let spectrum = clamp(divided(v, SG_SPECTRUM, 0.0, 100.0), 0.0, 1.0);
    let lines = clamp(whole(v, SG_POINTS, 1), 0, 3) + 1;
    let angle = f64::from(value(v, SG_ANGLE, 0.0));
    // Each colour's fall-off a pixel, and what of the light sets out.
    let tints = [tint.r, tint.g, tint.b];
    let (mut fade, mut keep) = ([0.0f32; 3], [0.0f32; 3]);
    for c in 0..3 {
        let reach = length * (1.0 + 0.35 * f64::from(spectrum) * f64::from(1 - c as i32));
        fade[c] = (-4.0 / max(1e-6, reach)).exp() as f32;
        keep[c] = gain * tints[c] * (1.0 - fade[c]);
    }
    let fall: Four = [fade[0], fade[1], fade[2], 0.0];
    // The light that sets out, and on each row the first and last pixel that
    // sends any.
    let line = wide * 4;
    let size = line * height as usize;
    let mut bright_buffer = Scratch::new(size);
    let mut lit_first = vec![0i32; height as usize];
    let mut lit_last = vec![0i32; height as usize];
    {
        let out = Shared32(bright_buffer.as_mut_ptr());
        let firsts = Slots::new(&mut lit_first);
        let lasts = Slots::new(&mut lit_last);
        each_row(rows, width, height, &context, #[inline(always)] |y, p| {
            // SAFETY: row y of the light and its two entries, this worker's alone.
            let b = unsafe { std::slice::from_raw_parts_mut(out.at(y as usize * line), line) };
            let (mut first, mut last) = (width, -1);
            for (x, (p, b)) in p.chunks_exact_mut(4).zip(b.chunks_exact_mut(4)).enumerate() {
                let x = x as i32;
                let w = shine(p);
                b[0] = p[0] * w * keep[0];
                b[1] = p[1] * w * keep[1];
                b[2] = p[2] * w * keep[2];
                b[3] = 0.0;
                if b[0] > 0.0 || b[1] > 0.0 || b[2] > 0.0 {
                    if first > x {
                        first = x;
                    }
                    last = x;
                }
                if rays_only {
                    p[0] *= w;
                    p[1] *= w;
                    p[2] *= w;
                    p[3] = 0.0;
                }
            }
            // SAFETY: as above.
            unsafe {
                *firsts.at(y as usize) = first;
                *lasts.at(y as usize) = last;
            }
        });
    }
    let bright: &[f32] = &bright_buffer.as_slice()[..size];
    let any_lit = (0..height as usize).any(|y| lit_first[y] <= lit_last[y]);
    if !any_lit && !rays_only {
        return 0;
    }
    // Squares of 16 pixels with light in or next to them.
    let (tiles_w, tiles_h) = ((width + 15) / 16, (height + 15) / 16);
    let mut near_lit: Vec<u8> = Vec::new();
    let build_near_lit = || {
        let mut lit = vec![0u8; tiles_w as usize * tiles_h as usize];
        for y in 0..height {
            let (first, last) = (lit_first[y as usize], lit_last[y as usize]);
            if first <= last {
                for t in first / 16..=last / 16 {
                    lit[(y / 16) as usize * tiles_w as usize + t as usize] = 1;
                }
            }
        }
        let mut near = vec![0u8; lit.len()];
        for ty in 0..tiles_h {
            for tx in 0..tiles_w {
                if lit[ty as usize * tiles_w as usize + tx as usize] == 0 {
                    continue;
                }
                for dy in max(0, ty - 1)..=min(tiles_h - 1, ty + 1) {
                    for dx in max(0, tx - 1)..=min(tiles_w - 1, tx + 1) {
                        near[dy as usize * tiles_w as usize + dx as usize] = 1;
                    }
                }
            }
        }
        near
    };
    // The layer's middle, to half a pixel: turned about that, a grid lies on the
    // layer as it does however much of it the raster holds.
    let boxed = context.box_width > 0.0 && context.box_height > 0.0;
    let middle = |at: f64, long: f64, size: i32| if boxed { (at * 2.0 + long + 0.5).floor() * 0.5 } else { f64::from(size) * 0.5 };
    let (mid_x, mid_y) = (middle(context.box_x, context.box_width, width), middle(context.box_y, context.box_height, height));
    // Each line the rays lie along, Points / 2 of them evenly turned from Angle.
    for k in 0..lines {
        let degrees = angle + 180.0 * f64::from(k) / f64::from(lines);
        let turns = degrees / 90.0;
        let nearest = turns.round();
        if (turns - nearest).abs() < 1e-9 {
            // Along the picture's own rows or columns: carried straight into it.
            if (nearest as i64) % 2 == 0 {
                each_row(rows, width, height, &context, #[inline(always)] |y, p| {
                    let (first, last) = (lit_first[y as usize], lit_last[y as usize]);
                    if first <= last {
                        ray(&bright[y as usize * line..][..line], p, 0, width - 1, first, last, fall, true);
                    }
                });
            } else {
                // Columns in fixed runs, each begun by the worker whose share
                // holds its first column.
                for_rows(&context, width, #[inline(always)] |begin_at, end| {
                    let mut column = (begin_at + COLUMNS - 1) / COLUMNS * COLUMNS;
                    while column < end {
                        let columns = min(COLUMNS, width - column);
                        let (mut first, mut last) = (height, -1);
                        for y in 0..height {
                            if lit_first[y as usize] < column + columns && lit_last[y as usize] >= column {
                                if first > y {
                                    first = y;
                                }
                                last = y;
                            }
                        }
                        if first <= last {
                            // SAFETY: this run of columns is this worker's alone.
                            unsafe { columns_down(bright, line, &rows, height, column, columns, first, last, fall) };
                        }
                        column += COLUMNS;
                    }
                });
            }
            continue;
        }
        // A grid turned to the ray, one point a pixel apart, over the whole
        // picture with a pixel to spare.
        if near_lit.is_empty() {
            near_lit = build_near_lit();
        }
        let radians = degrees * PI / 180.0;
        let (cs, sn) = (radians.cos(), radians.sin());
        // How far the picture's sides lie from the middle, one way along each of
        // the grid's axes and the other.
        let (right, below) = (f64::from(width) - mid_x, f64::from(height) - mid_y);
        let far = |along_x: f64, along_y: f64| -> (f64, f64) {
            let (x0, x1) = if along_x < 0.0 { (right, mid_x) } else { (mid_x, right) };
            let (y0, y1) = if along_y < 0.0 { (below, mid_y) } else { (mid_y, below) };
            (x0 * along_x.abs() + y0 * along_y.abs(), x1 * along_x.abs() + y1 * along_y.abs())
        };
        let ((back_u, on_u), (back_v, on_v)) = (far(cs, sn), far(-sn, cs));
        let u0 = trunc_f64_i32((-back_u).floor()) - 1;
        let v0 = trunc_f64_i32((-back_v).floor()) - 1;
        let gw = trunc_f64_i32(on_u.ceil()) + 2 - u0;
        let gh = trunc_f64_i32(on_v.ceil()) + 2 - v0;
        let grid_line = gw as usize * 4;
        let grid_size = grid_line * gh as usize;
        let mut rays_buffer = Scratch::new(grid_size);
        let mut from = vec![0i32; gh as usize];
        let mut to = vec![0i32; gh as usize];
        {
            let out = Shared32(rays_buffer.as_mut_ptr());
            let froms = Slots::new(&mut from);
            let tos = Slots::new(&mut to);
            let near_lit = &near_lit;
            for_rows(&context, gh, #[inline(always)] |begin_at, end| {
                let mut own = vec![0.0f32; grid_line * BAND as usize];
                let (mut first, mut last) = ([0i32; BAND as usize], [0i32; BAND as usize]);
                let (mut lo, mut hi) = ([0i32; BAND as usize], [0i32; BAND as usize]);
                let mut band = begin_at;
                while band < end {
                    let here = min(BAND, end - band) as usize;
                    for r in 0..here {
                        first[r] = gw;
                        last[r] = -1;
                        lo[r] = gw;
                        hi[r] = -1;
                    }
                    let mut block = 0;
                    while block < gw {
                        let block_end = min(gw, block + BLOCK);
                        for r in 0..here {
                            let a = &mut own[r * grid_line..][..grid_line];
                            let across = f64::from(v0 + band + r as i32);
                            let x0 = mid_x + (f64::from(u0) * cs - across * sn) - 0.5;
                            let y0 = mid_y + (f64::from(u0) * sn + across * cs) - 0.5;
                            for i in block..block_end {
                                let xf = x0 + f64::from(i) * cs;
                                let yf = y0 + f64::from(i) * sn;
                                if xf >= -2.0 && yf >= -2.0 && xf < f64::from(width) + 1.0 && yf < f64::from(height) + 1.0 {
                                    if lo[r] > i {
                                        lo[r] = i;
                                    }
                                    hi[r] = i;
                                }
                                if xf >= -1.0 && yf >= -1.0 && xf < f64::from(width) && yf < f64::from(height) {
                                    // Floors: from -1 on, one up and back down truncates the same.
                                    let x = trunc_f64_i32(xf + 1.0) - 1;
                                    let y = trunc_f64_i32(yf + 1.0) - 1;
                                    let tile = (max(0, y) / 16) as usize * tiles_w as usize + (max(0, x) / 16) as usize;
                                    if near_lit[tile] != 0 {
                                        let got = sample(
                                            bright,
                                            width,
                                            height,
                                            x,
                                            y,
                                            (xf - f64::from(x)) as f32,
                                            (yf - f64::from(y)) as f32,
                                        );
                                        store(a, 4 * i as usize, got);
                                        if first[r] > i {
                                            first[r] = i;
                                        }
                                        last[r] = i;
                                        continue;
                                    }
                                }
                                store(a, 4 * i as usize, ZERO);
                            }
                        }
                        block += BLOCK;
                    }
                    for r in 0..here {
                        let j = band as usize + r;
                        // SAFETY: row j of the grid and its two entries, this worker's alone.
                        unsafe {
                            if first[r] > last[r] {
                                *froms.at(j) = gw;
                                *tos.at(j) = -1;
                                continue;
                            }
                            let row_out = std::slice::from_raw_parts_mut(out.at(j * grid_line), grid_line);
                            let (a, b) = ray(&own[r * grid_line..][..grid_line], row_out, lo[r], hi[r], first[r], last[r], fall, false);
                            *froms.at(j) = a;
                            *tos.at(j) = b;
                        }
                    }
                    band += BAND;
                }
            });
        }
        let rays: &[f32] = &rays_buffer.as_slice()[..grid_size];
        // Back onto the picture, in the same blocks.
        for_rows(&context, height, #[inline(always)] |begin_at, end| {
            let mut band = begin_at;
            while band < end {
                let band_end = min(end, band + BAND);
                let mut block = 0;
                while block < width {
                    let block_end = min(width, block + BLOCK);
                    for y in band..band_end {
                        // SAFETY: row y of the picture, this worker's alone.
                        let p = unsafe { rows.floats(y, line) };
                        let qy = f64::from(y) + 0.5 - mid_y;
                        for x in block..block_end {
                            let qx = f64::from(x) + 0.5 - mid_x;
                            let gu = qx * cs + qy * sn - f64::from(u0);
                            let gv = qy * cs - qx * sn - f64::from(v0);
                            let i = trunc_f64_i32(gu);
                            let j = trunc_f64_i32(gv);
                            let (upper, lower) = (j as usize, j as usize + 1);
                            let (uf, ut, lf, lt) = (from[upper], to[upper], from[lower], to[lower]);
                            if (uf > i + 1 || i > ut) && (lf > i + 1 || i > lt) {
                                continue;
                            }
                            let fx = (gu - f64::from(i)) as f32;
                            let fy = (gv - f64::from(j)) as f32;
                            let left = [1.0 - fx; 4];
                            let right = [fx; 4];
                            let ru = upper as isize * grid_line as isize + i as isize * 4;
                            let rl = ru + grid_line as isize;
                            let (top, bottom);
                            if uf <= i && i < ut && lf <= i && i < lt {
                                top = add4(mul4(load(rays, ru as usize), left), mul4(load(rays, ru as usize + 4), right));
                                bottom = add4(mul4(load(rays, rl as usize), left), mul4(load(rays, rl as usize + 4), right));
                            } else {
                                let at = |r: isize, gi: i32, a: i32, b: i32| {
                                    if a <= gi && gi <= b {
                                        load(rays, r as usize)
                                    } else {
                                        ZERO
                                    }
                                };
                                top = add4(mul4(at(ru, i, uf, ut), left), mul4(at(ru + 4, i + 1, uf, ut), right));
                                bottom = add4(mul4(at(rl, i, lf, lt), left), mul4(at(rl + 4, i + 1, lf, lt), right));
                            }
                            let light = add4(mul4(top, [1.0 - fy; 4]), mul4(bottom, [fy; 4]));
                            let at = 4 * x as usize;
                            let put = add4(load(p, at), light);
                            store(p, at, put);
                        }
                    }
                    block += BLOCK;
                }
                band += BAND;
            }
        });
    }
    // Light added, so it shows over clear parts too: as opaque as it is bright.
    each_row(rows, width, height, &context, #[inline(always)] |_, p| {
        for p in p.chunks_exact_mut(4) {
            let (r, g, b) = (min(1.0, p[0]), min(1.0, p[1]), min(1.0, p[2]));
            let a = min(1.0, max(max(p[3], r), max(g, b)));
            p[0] = r;
            p[1] = g;
            p[2] = b;
            p[3] = a;
        }
    });
    0
}

pub(crate) static STAR_PARAMETERS: Shared<[Parameter; 9]> = Shared([
    number(c"threshold", c"Threshold", 0.0, 100.0, 75.0, 1.0, Some(c" %"), None),
    number(c"softness", c"Softness", 0.0, 100.0, 10.0, 1.0, Some(c" %"), None),
    choice(c"points", c"Points", c"2\n4\n6\n8", 4, 1),
    angle(c"angle", c"Angle", 0.0, None),
    number(c"length", c"Length", 0.0, 2000.0, 100.0, 1.0, Some(c" px"), None),
    number(c"intensity", c"Intensity", 0.0, 2000.0, 400.0, 1.0, Some(c" %"), None),
    color(c"color", c"Colour", 1.0, 1.0, 1.0, 1.0),
    number(c"spectrum", c"Spectrum", 0.0, 100.0, 0.0, 1.0, Some(c" %"), None),
    toggle(c"raysOnly", c"Rays Only", false, None),
]);
pub(crate) static STAR_HELP: Shared<[*const c_char; 9]> = Shared([
    c"How bright a part must be to shine: only parts brighter than this send out rays".as_ptr(),
    c"How gently parts near the Threshold start to shine; 0 % switches them on at once".as_ptr(),
    c"How many rays each bright part sends out".as_ptr(),
    c"How the rays are turned: at 0° the first lies level".as_ptr(),
    c"How far the rays reach before they fade away, in layer pixels".as_ptr(),
    c"How bright the rays are".as_ptr(),
    c"Tints the rays; white keeps each ray the colour of the light it comes from".as_ptr(),
    c"Spreads the rays' colours: red reaches farther and blue falls short, for a rainbow-edged glint".as_ptr(),
    c"Show only what shines and its rays, on clear, to lay over something else".as_ptr(),
]);
