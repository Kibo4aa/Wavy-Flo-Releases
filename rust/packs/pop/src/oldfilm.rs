// ---- Old Film ------------------------------------------------------------------------
// The picture as an old print through a projector: toned, faded, flickering,
// with dust, scratches, now and then a hair, and the gate's dark rounded edge.
// What a pixel needs is laid out once a frame, so it works pixel by pixel.
use super::*;
use wavy_sdk::{group, group_end};
use wavy_sdk::{trunc_f64_i32, WFX_CONTROL_DIMMED};

const OF_TONE_AMOUNT: usize = 1;
const OF_FADE: usize = 2;
const OF_FLICKER: usize = 3;
const OF_GRAIN: usize = 4;
const OF_DUST: usize = 5;
const OF_DUST_SIZE: usize = 6;
const OF_SCRATCHES: usize = 7;
const OF_SCRATCH_SHADE: usize = 8;
const OF_HAIRS: usize = 9;
const OF_RATE: usize = 10;
const OF_SEED: usize = 11;
const OF_GATE: usize = 12;
const OF_AMOUNT: usize = 13;

pub(crate) unsafe extern "C" fn film_inert(v: *const f32, n: i32) -> i32 {
    i32::from(clamp(divided(values(v, n), OF_AMOUNT, 100.0, 100.0), 0.0, 1.0) <= 0.0)
}
pub(crate) unsafe extern "C" fn film_varies(v: *const f32, n: i32) -> i32 {
    let v = values(v, n);
    i32::from(
        value(v, OF_FLICKER, 30.0) > 0.0
            || value(v, OF_GRAIN, 25.0) > 0.0
            || value(v, OF_DUST, 30.0) > 0.0
            || value(v, OF_SCRATCHES, 3.0) > 0.0
            || value(v, OF_HAIRS, 20.0) > 0.0,
    )
}
pub(crate) unsafe extern "C" fn film_controls(v: *const f32, n: i32, parameter: i32) -> u32 {
    let v = values(v, n);
    // The controls by their place in the panel, where a group is one.
    let dimmed = match parameter {
        2 => whole(v, 0, 0) == 3,
        9 => value(v, OF_DUST, 30.0) <= 0.0,
        11 => value(v, OF_SCRATCHES, 3.0) <= 0.0,
        _ => false,
    };
    if dimmed {
        WFX_CONTROL_DIMMED
    } else {
        0
    }
}
/// Smooth noise along one line: a number in [0, 1) at each whole step.
fn film_noise(t: f32, key: i32, seed: u32) -> f32 {
    let f = t.floor();
    let i = trunc_i32(f);
    let (a, b) = (hashed(i, key, seed, 28), hashed(i.wrapping_add(1), key, seed, 28));
    a + (b - a) * smooth01(t - f)
}
#[derive(Clone, Copy, Default)]
struct Speck {
    x: f32,
    y: f32,
    radius: f32,
    reach: f32,
    opacity: f32,
    /// The outline's three waves: sin and cos of each phase.
    bend: [f32; 6],
    light: bool,
}
#[derive(Clone, Copy, Default)]
struct Scratching {
    x: f32,
    slant: f32,
    half: f32,
    strength: f32,
    period: f32,
    phase: f32,
    key: i32,
    light: bool,
}
#[derive(Clone, Copy, Default)]
struct Hair {
    point: [[f32; 2]; 17],
    half: f32,
    opacity: f32,
    left: f32,
    top: f32,
    right: f32,
    bottom: f32,
}
const TILE: i32 = 48;
pub(crate) unsafe extern "C" fn film_process(
    pixels: *mut c_void,
    width: i32,
    height: i32,
    stride: i32,
    v: *const f32,
    n: i32,
    context: *const Context,
) -> i32 {
    let Some((v, context)) = begin(v, n, context) else { return 1 };
    let amount = clamp(divided(v, OF_AMOUNT, 100.0, 100.0), 0.0, 1.0);
    if amount <= 0.0 || width <= 0 || height <= 0 {
        return 0;
    }
    let area = box_of(&context, width, height);
    if area.w < 1.0 || area.h < 1.0 {
        return 0;
    }
    let scale = scale_of(&context) as f32;
    let tone = clamp(whole(v, 0, 0), 0, 3);
    let tone_amount = clamp(divided(v, OF_TONE_AMOUNT, 100.0, 100.0), 0.0, 1.0);
    let fade = clamp(divided(v, OF_FADE, 30.0, 100.0), 0.0, 1.0);
    let flicker = clamp(divided(v, OF_FLICKER, 30.0, 100.0), 0.0, 1.0);
    // Grain in raster pixels, fainter where a pixel stands for several of the layer's.
    let grain = clamp(divided(v, OF_GRAIN, 25.0, 100.0), 0.0, 1.0) * 0.15 * min(1.0, scale);
    let dust = clamp(value(v, OF_DUST, 30.0), 0.0, 100.0);
    let dust_size = clamp(value(v, OF_DUST_SIZE, 3.0), 0.5, 50.0) * scale;
    let scratch_count = clamp(whole(v, OF_SCRATCHES, 3), 0, 20);
    let shade = clamp(whole(v, OF_SCRATCH_SHADE, 0), 0, 2);
    let hairs = clamp(divided(v, OF_HAIRS, 20.0, 100.0), 0.0, 1.0);
    let rate = clamp(f64::from(value(v, OF_RATE, 18.0)), 1.0, 60.0);
    let seed = max(0, whole(v, OF_SEED, 1)) as u32;
    let gate = clamp(divided(v, OF_GATE, 40.0, 100.0), 0.0, 1.0);
    // Which of the projector's frames this moment shows.
    let step = trunc_f64_i32((context.seconds * rate + 1e-9).floor());
    let gain = 1.0 + flicker * 0.2 * (2.0 * hashed(step, 0, seed, 30) - 1.0);
    // Dust: about 120 specks a frame at 100 on a 1920x1080 layer, sorted into tiles.
    let layer_area = f64::from(area.w) * f64::from(area.h) / (f64::from(scale) * f64::from(scale));
    let speck_count = clamp(lround_f64(f64::from(dust) * 1.2 * layer_area / 2073600.0) as i32, 0, 600);
    let grain_seed = scramble((step as u32).wrapping_mul(0x9E3779B1) ^ scramble(seed.wrapping_add(0x2545F491)));
    let soft = max(0.7, 0.8 * scale);
    // Pixels are found by whole steps from the box's corner.
    let place = raster_place(&context, width, height);
    let base_x = place.x.wrapping_add(trunc_i32((0.5 - area.x).floor()));
    let base_y = place.y.wrapping_add(trunc_i32((0.5 - area.y).floor()));
    let columns = max(1, trunc_i32((area.w / TILE as f32).ceil()));
    let rows_of_tiles = max(1, trunc_i32((area.h / TILE as f32).ceil()));
    let first_row = max(0, if base_y >= 0 { base_y / TILE } else { -1 });
    let end_y = base_y.wrapping_add(height - 1);
    let last_row = min(rows_of_tiles - 1, if end_y >= 0 { end_y / TILE } else { -1 });
    let here_rows = max(0, last_row.wrapping_sub(first_row).wrapping_add(1));
    let span = |s: &Speck| {
        let cell = |at: f32, count: i32| clamp(trunc_i32((at / TILE as f32).floor()), 0, count - 1);
        (
            cell(s.x - s.reach - area.x, columns),
            cell(s.x + s.reach - area.x, columns),
            max(first_row, cell(s.y - s.reach - area.y, rows_of_tiles)),
            min(last_row, cell(s.y + s.reach - area.y, rows_of_tiles)),
        )
    };
    let mut specks: Vec<Speck> = Vec::new();
    let mut i = 0;
    while i < speck_count && here_rows > 0 {
        let at = i;
        i += 1;
        let mut s = Speck {
            x: area.x + hashed(step, at, seed, 31) * area.w,
            y: area.y + hashed(step, at, seed, 32) * area.h,
            ..Speck::default()
        };
        let big = hashed(step, at, seed, 33);
        s.radius = dust_size * (0.35 + 1.3 * big * big * big);
        s.reach = s.radius * 1.5 + soft;
        let (_, _, r0, r1) = span(&s);
        if r0 > r1 {
            continue;
        }
        s.opacity = 0.55 + 0.4 * hashed(step, at, seed, 34);
        for k in 0..3 {
            let phase = TAU * hashed(step, at, seed, 35 + k as u32);
            s.bend[k * 2] = phase.sin();
            s.bend[k * 2 + 1] = phase.cos();
        }
        s.light = hashed(step, at, seed, 38) < 0.15;
        specks.push(s);
    }
    let mut start = vec![0i32; columns as usize * here_rows as usize + 1];
    let mut list: Vec<i32> = Vec::new();
    if !specks.is_empty() {
        let tile_at = |r: i32, c: i32| (r - first_row) as usize * columns as usize + c as usize;
        for s in &specks {
            let (c0, c1, r0, r1) = span(s);
            for r in r0..=r1 {
                for c in c0..=c1 {
                    start[tile_at(r, c) + 1] += 1;
                }
            }
        }
        for t in 1..start.len() {
            start[t] += start[t - 1];
        }
        list = vec![0; start[start.len() - 1] as usize];
        let mut fill: Vec<i32> = start[..start.len() - 1].to_vec();
        for (i, s) in specks.iter().enumerate() {
            let (c0, c1, r0, r1) = span(s);
            for r in r0..=r1 {
                for c in c0..=c1 {
                    let next = &mut fill[tile_at(r, c)];
                    list[*next as usize] = i as i32;
                    *next += 1;
                }
            }
        }
    }
    // Scratches: each stays where it is for a run of frames, trembling a little.
    let mut scratches = vec![Scratching::default(); scratch_count as usize];
    for (k, s) in scratches.iter_mut().enumerate() {
        let k = k as i32;
        let life = 1 + trunc_i32(hashed(k, 0, seed, 20) * 30.0);
        let window = trunc_f64_i32(
            (f64::from(step.wrapping_add(trunc_i32(hashed(k, 1, seed, 21) * life as f32))) / f64::from(life)).floor(),
        );
        s.key = k.wrapping_mul(7919).wrapping_add(window);
        s.x = area.x + hashed(k, window, seed, 22) * area.w + (hashed(k, step, seed, 23) - 0.5) * 2.0 * scale;
        s.slant = (hashed(k, window, seed, 24) - 0.5) * 0.03;
        s.half = (0.35 + 0.9 * hashed(k, window, seed, 25)) * scale;
        s.strength = 0.25 + 0.55 * hashed(k, window, seed, 26);
        s.period = (0.15 + 0.5 * hashed(k, window, seed, 29)) * area.h;
        s.phase = 50.0 * hashed(k, window, seed, 39);
        s.light = if shade == 0 {
            true
        } else if shade == 1 {
            false
        } else {
            hashed(k, window, seed, 27) < 0.7
        };
    }
    // Hairs caught in the gate: up to two, each for a run of frames, wriggling.
    let mut hair_list: Vec<Hair> = Vec::new();
    let mut i = 0;
    while i < 2 && hairs > 0.0 {
        let at = i;
        i += 1;
        let life = 3 + trunc_i32(hashed(at, 2, seed, 41) * 15.0);
        let window = trunc_f64_i32(
            (f64::from(step.wrapping_add(trunc_i32(hashed(at, 3, seed, 42) * life as f32))) / f64::from(life)).floor(),
        );
        if !(hashed(at, window, seed, 40) < hairs * (if at == 0 { 1.0 } else { 0.35 })) {
            continue;
        }
        let mut h = Hair::default();
        let length = (0.05 + 0.12 * hashed(at, window, seed, 43)) * min(area.w, area.h);
        let mut x = area.x + hashed(at, window, seed, 44) * area.w + (hashed(at, step, seed, 48) - 0.5) * 2.0 * scale;
        let mut y = area.y + hashed(at, window, seed, 45) * area.h + (hashed(at, step, seed, 49) - 0.5) * 2.0 * scale;
        let begin_at = TAU * hashed(at, window, seed, 46);
        let curl = (hashed(at, window, seed, 50) - 0.5) * 4.0;
        let wiggle = 0.6 * hashed(at, window, seed, 51);
        let turns = 1.0 + 2.0 * hashed(at, window, seed, 52);
        let phase = TAU * hashed(at, window, seed, 53) + (hashed(at, step, seed, 47) - 0.5) * 0.4;
        h.half = (0.4 + 0.5 * hashed(at, window, seed, 54)) * scale;
        h.opacity = 0.55 + 0.35 * hashed(at, window, seed, 55);
        h.left = x;
        h.right = x;
        h.point[0][0] = x;
        h.top = y;
        h.bottom = y;
        h.point[0][1] = y;
        for j in 1..=16usize {
            let t = j as f32 / 16.0;
            let angle = begin_at + curl * (t - 0.5) + wiggle * (TAU * turns * t + phase).sin();
            x += length / 16.0 * angle.cos();
            y += length / 16.0 * angle.sin();
            h.point[j][0] = x;
            h.point[j][1] = y;
            h.left = min(h.left, x);
            h.right = max(h.right, x);
            h.top = min(h.top, y);
            h.bottom = max(h.bottom, y);
        }
        let reach = h.half + 1.0;
        h.left -= reach;
        h.right += reach;
        h.top -= reach;
        h.bottom += reach;
        hair_list.push(h);
    }
    // The gate: the box's rounded edge, darkened inward.
    let side = min(area.w, area.h);
    let (corner, gate_width) = (0.07 * side, 0.09 * side);
    let (centre_x, centre_y) = (area.x + area.w * 0.5, area.y + area.h * 0.5);
    let (inner_w, inner_h) = (area.w * 0.5 - corner, area.h * 0.5 - corner);
    // Where both distances in from the straight edges pass this, the gate is too
    // far away to darken.
    let gate_inside = corner - gate_width;
    // The tone, its amount, the fade and the flicker in one: each channel
    // becomes p + q x the lightness + r x itself.
    let (mut pp, mut qq, mut rr) = ([0.0f32; 3], [0.0f32; 3], [0.0f32; 3]);
    {
        let sepia_from = [0.08f32, 0.05, 0.03];
        let sepia_by = [0.92f32, 0.88, 0.75];
        let faded_by = [1.04f32, 1.0, 0.88];
        let (ff, gg) = (1.0 - 0.28 * fade, 0.06 * fade);
        for k in 0..3 {
            let (mut a, mut b, mut c) = (0.0f32, 0.0f32, 1.0f32);
            if tone == 0 {
                a = sepia_from[k];
                b = sepia_by[k];
                c = 0.0;
            } else if tone == 1 {
                b = 1.0;
                c = 0.0;
            } else if tone == 2 {
                b = 0.4 * faded_by[k];
                c = 0.6 * faded_by[k];
            }
            pp[k] = (ff * tone_amount * a + gg) * gain;
            qq[k] = ff * tone_amount * b * gain;
            rr[k] = ff * (1.0 - tone_amount + tone_amount * c) * gain;
        }
    }
    let rows = Pixels::new(pixels, stride);
    let wide = width as usize;
    for_rows(&context, height, #[inline(always)] |from_row, to_row| {
        // A row's colours as they are worked on, mixed in at the end.
        let mut out = vec![0.0f32; wide * 3];
        // The first and one past the last pixel of a row whose centre lies
        // between two raster positions, with a pixel to spare each side.
        let between = {
            #[inline(always)]
            |from: f32, to: f32| {
                let x0 = trunc_i32(clamp((from - place.x as f32 - 0.5).floor(), 0.0, width as f32));
                let x1 = trunc_i32(clamp((to - place.x as f32 - 0.5).ceil() + 1.0, 0.0, width as f32));
                (x0.max(0) as usize, (x1.max(0) as usize).min(wide))
            }
        };
        for y in from_row..to_row {
            // SAFETY: row y of the layer, this worker's alone.
            let p = unsafe { rows.floats(y, wide * 4) };
            let py = (place.y + y) as f32 + 0.5;
            let gy = base_y.wrapping_add(y);
            let grain_row = (gy as u32).wrapping_mul(0x85EBCA6B) ^ grain_seed;
            // The tone, fade and flicker everywhere, and the grain, strongest in
            // the mid-tones.
            for (x, (q, c)) in p.chunks_exact(4).zip(out.chunks_exact_mut(3)).enumerate() {
                if q[3] <= 0.0 {
                    continue;
                }
                let (r, g, b) = (clamp(q[0], 0.0, 1.0), clamp(q[1], 0.0, 1.0), clamp(q[2], 0.0, 1.0));
                let l = 0.2126 * r + 0.7152 * g + 0.0722 * b;
                c[0] = pp[0] + qq[0] * l + rr[0] * r;
                c[1] = pp[1] + qq[1] * l + rr[1] * g;
                c[2] = pp[2] + qq[2] * l + rr[2] * b;
                if grain > 0.0 {
                    let h = scramble((base_x.wrapping_add(x as i32) as u32).wrapping_mul(0x9E3779B1) ^ grain_row);
                    let noise = ((h & 0xFFFF) as f32 + (h >> 16) as f32) * (1.0 / 65536.0) - 1.0;
                    let lit = clamp(0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2], 0.0, 1.0);
                    let shift = noise * grain * (0.4 + 2.4 * lit * (1.0 - lit));
                    c[0] += shift;
                    c[1] += shift;
                    c[2] += shift;
                }
            }
            // Dust, tile by tile where there is any.
            let tile_row = if gy >= 0 { gy / TILE } else { -1 };
            if !list.is_empty() && tile_row >= first_row && tile_row <= last_row {
                let row_at = (tile_row - first_row) as usize * columns as usize;
                for column in 0..columns {
                    let at = row_at + column as usize;
                    if start[at] == start[at + 1] {
                        continue;
                    }
                    let x0 = max(0, column.wrapping_mul(TILE).wrapping_sub(base_x));
                    let x1 = min(width, (column + 1).wrapping_mul(TILE).wrapping_sub(base_x));
                    for x in x0..x1 {
                        let x = x as usize;
                        if p[x * 4 + 3] <= 0.0 {
                            continue;
                        }
                        let px = (place.x + x as i32) as f32 + 0.5;
                        let c = &mut out[x * 3..x * 3 + 3];
                        for &which in &list[start[at] as usize..start[at + 1] as usize] {
                            let s = &specks[which as usize];
                            let (dx, dy) = (px - s.x, py - s.y);
                            if dx.abs() > s.reach || dy.abs() > s.reach {
                                continue;
                            }
                            let d = (dx * dx + dy * dy).sqrt();
                            if d > s.reach {
                                continue;
                            }
                            // A ragged outline: three waves round the speck.
                            let mut edge = s.radius;
                            if d > 1e-4 {
                                let (co, si) = (dx / d, dy / d);
                                let (s2, c2) = (2.0 * si * co, co * co - si * si);
                                let (s3, c3) = (si * (3.0 - 4.0 * si * si), co * (4.0 * co * co - 3.0));
                                let (s5, c5) = (s2 * c3 + c2 * s3, c2 * c3 - s2 * s3);
                                edge *= 1.0
                                    + 0.22 * (s2 * s.bend[1] + c2 * s.bend[0])
                                    + 0.14 * (s3 * s.bend[3] + c3 * s.bend[2])
                                    + 0.08 * (s5 * s.bend[5] + c5 * s.bend[4]);
                            }
                            let cover = clamp((edge - d) / soft + 0.5, 0.0, 1.0) * s.opacity;
                            if cover <= 0.0 {
                                continue;
                            }
                            for k in 0..3 {
                                c[k] = if s.light { c[k] + (1.0 - c[k]) * cover } else { c[k] * (1.0 - cover) };
                            }
                        }
                    }
                }
            }
            // The scratches showing in this row, each broken along its length.
            for s in &scratches {
                let on = s.strength * smooth01((film_noise((py - area.y) / s.period + s.phase, s.key, seed) - 0.3) / 0.3);
                if on <= 0.0 {
                    continue;
                }
                let (across, reach) = (s.x + s.slant * (py - area.y), s.half + 0.5);
                let (x0, x1) = between(across - reach, across + reach);
                for x in x0..x1 {
                    if p[x * 4 + 3] <= 0.0 {
                        continue;
                    }
                    let cover = clamp(reach - ((place.x + x as i32) as f32 + 0.5 - across).abs(), 0.0, 1.0) * on;
                    if cover <= 0.0 {
                        continue;
                    }
                    for c in &mut out[x * 3..x * 3 + 3] {
                        *c = if s.light { *c + (1.0 - *c) * cover } else { *c * (1.0 - cover) };
                    }
                }
            }
            for h in &hair_list {
                if py < h.top || py > h.bottom {
                    continue;
                }
                let (x0, x1) = between(h.left, h.right);
                for x in x0..x1 {
                    let px = (place.x + x as i32) as f32 + 0.5;
                    if p[x * 4 + 3] <= 0.0 || px < h.left || px > h.right {
                        continue;
                    }
                    let mut nearest = 1e9f32;
                    for j in 0..16 {
                        let (ax, ay) = (h.point[j][0], h.point[j][1]);
                        let (bx, by) = (h.point[j + 1][0] - ax, h.point[j + 1][1] - ay);
                        let along = clamp(((px - ax) * bx + (py - ay) * by) / max(1e-6, bx * bx + by * by), 0.0, 1.0);
                        let (ex, ey) = (px - ax - bx * along, py - ay - by * along);
                        nearest = min(nearest, ex * ex + ey * ey);
                    }
                    let cover = clamp(h.half + 0.5 - nearest.sqrt(), 0.0, 1.0) * h.opacity;
                    for c in &mut out[x * 3..x * 3 + 3] {
                        *c *= 1.0 - cover;
                    }
                }
            }
            // The gate's dark edge over all of it.
            if gate > 0.0 {
                let qy = (py - centre_y).abs() - inner_h;
                let mut darken = {
                    #[inline(always)]
                    |x0: usize, x1: usize| {
                        for x in x0..x1 {
                            if p[x * 4 + 3] <= 0.0 {
                                continue;
                            }
                            let qx = ((place.x + x as i32) as f32 + 0.5 - centre_x).abs() - inner_w;
                            if max(qx, qy) <= gate_inside {
                                continue;
                            }
                            let (ox, oy) = (max(qx, 0.0), max(qy, 0.0));
                            let edge = (ox * ox + oy * oy).sqrt() + min(max(qx, qy), 0.0) - corner;
                            if -edge >= gate_width {
                                continue;
                            }
                            let f = 1.0 - gate * 0.85 * (1.0 - smooth01(-edge / gate_width));
                            for c in &mut out[x * 3..x * 3 + 3] {
                                *c *= f;
                            }
                        }
                    }
                };
                if qy > gate_inside {
                    darken(0, wide);
                } else {
                    let clear = inner_w + gate_inside;
                    let (_, left_to) = between(-1e9, centre_x - clear);
                    let (right_from, _) = between(centre_x + clear, 1e9);
                    darken(0, left_to);
                    darken(right_from.max(left_to), wide);
                }
            }
            for (q, c) in p.chunks_exact_mut(4).zip(out.chunks_exact(3)) {
                if q[3] <= 0.0 {
                    continue;
                }
                for k in 0..3 {
                    q[k] = q[k] * (1.0 - amount) + clamp(c[k], 0.0, 1.0) * amount;
                }
            }
        }
    });
    0
}

pub(crate) static FILM_PARAMETERS: Shared<[Parameter; 18]> = Shared([
    group(c"Look", false),
    choice(c"tone", c"Tone", c"Sepia\nBlack & White\nFaded Colour\nOriginal", 4, 0),
    number(c"toneAmount", c"Tone Amount", 0.0, 100.0, 100.0, 1.0, Some(c" %"), None),
    number(c"fade", c"Fade", 0.0, 100.0, 30.0, 1.0, Some(c" %"), None),
    number(c"flicker", c"Flicker", 0.0, 100.0, 30.0, 1.0, Some(c" %"), None),
    number(c"grain", c"Grain", 0.0, 100.0, 25.0, 1.0, Some(c" %"), None),
    group_end(),
    group(c"Damage", false),
    number(c"dust", c"Dust", 0.0, 100.0, 30.0, 1.0, None, None),
    number(c"dustSize", c"Dust Size", 0.5, 50.0, 3.0, 0.5, Some(c" px"), None),
    number(c"scratches", c"Scratches", 0.0, 20.0, 3.0, 1.0, None, None),
    choice(c"scratchShade", c"Scratches Are", c"Light\nDark\nBoth", 3, 0),
    number(c"hairs", c"Hairs", 0.0, 100.0, 20.0, 1.0, Some(c" %"), None),
    number(c"rate", c"Frame Rate", 1.0, 60.0, 18.0, 1.0, Some(c" fps"), None),
    number(c"seed", c"Seed", 0.0, 100000.0, 1.0, 1.0, None, None),
    group_end(),
    number(c"gate", c"Gate Edge", 0.0, 100.0, 40.0, 1.0, Some(c" %"), None),
    number(c"amount", c"Amount", 0.0, 100.0, 100.0, 1.0, Some(c" %"), None),
]);
pub(crate) static FILM_HELP: Shared<[*const c_char; 18]> = Shared([
    std::ptr::null(),
    c"The print's colour: sepia, black and white, colour faded with age, or the picture's own".as_ptr(),
    c"How much of the tone replaces the picture's colour".as_ptr(),
    c"Lifts the blacks and dims the whites, as an old print's are".as_ptr(),
    c"How much the brightness jumps from one frame to the next".as_ptr(),
    c"The film's grain, new on every frame of the projector's".as_ptr(),
    std::ptr::null(),
    std::ptr::null(),
    c"How many specks of dust there are each frame".as_ptr(),
    c"How big the specks are, in layer pixels; a few are bigger".as_ptr(),
    c"How many scratches run down the picture; each stays a while, trembling".as_ptr(),
    c"Light scratches are cut into the print, dark ones are dirt in them".as_ptr(),
    c"How often a hair is caught in the gate".as_ptr(),
    c"How many times a second the dust, scratches and flicker change, as the old projectors ran".as_ptr(),
    c"Another set of dust, scratches and hairs".as_ptr(),
    std::ptr::null(),
    c"How dark the gate's rounded edge is".as_ptr(),
    c"How much of the old print replaces the picture".as_ptr(),
]);
