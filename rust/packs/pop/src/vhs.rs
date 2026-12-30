// ---- VHS --------------------------------------------------------------------------------
// The picture as a worn videotape plays it back: smeared, lagging colour,
// jittering lines, a rolling tracking band, torn last lines, snow and
// dropouts. A line is worked on its own.
use super::*;
use wavy_lanes::*;
use wavy_sdk::trunc_f64_i32;

const VH_SMEAR: usize = 1;
const VH_SOFTNESS: usize = 2;
const VH_JITTER: usize = 3;
const VH_TRACKING: usize = 4;
const VH_ROLL: usize = 5;
const VH_HEADS: usize = 6;
const VH_SNOW: usize = 7;
const VH_DROPOUTS: usize = 8;
const VH_SATURATION: usize = 9;
const VH_RATE: usize = 10;
const VH_SEED: usize = 11;
const VH_AMOUNT: usize = 12;

pub(crate) unsafe extern "C" fn vhs_inert(v: *const f32, n: i32) -> i32 {
    i32::from(!(value(values(v, n), VH_AMOUNT, 100.0) > 0.0))
}
pub(crate) unsafe extern "C" fn vhs_varies(v: *const f32, n: i32) -> i32 {
    let v = values(v, n);
    i32::from(
        value(v, VH_JITTER, 1.0) > 0.0
            || value(v, VH_TRACKING, 30.0) > 0.0
            || value(v, VH_HEADS, 50.0) > 0.0
            || value(v, VH_SNOW, 15.0) > 0.0
            || value(v, VH_DROPOUTS, 15.0) > 0.0,
    )
}
/// How far along its line a pixel comes from: as far as the jitter, the tracking
/// band and the torn lines move it, the colour lags and the smear spreads it.
pub(crate) unsafe extern "C" fn vhs_reads(v: *const f32, n: i32, _scale: f64, context: *const Context) -> f64 {
    let Some(context) = Context::read(context) else { return f64::INFINITY };
    let v = values(v, n);
    let at = |index: usize, fallback: f32, low: f64, high: f64| clamp(f64::from(value(v, index, fallback)), low, high);
    let moved = at(VH_JITTER, 1.0, 0.0, 20.0)
        + context.box_width * (0.03 * at(VH_TRACKING, 30.0, 0.0, 100.0) + 0.025 * at(VH_HEADS, 50.0, 0.0, 100.0)) / 100.0;
    moved + max(at(0, 4.0, -40.0, 40.0).abs() + at(VH_SMEAR, 5.0, 0.0, 60.0), at(VH_SOFTNESS, 1.0, 0.0, 10.0))
}
/// Two lines side by side, blurred along themselves: each value the mean of those
/// within `radius` of it, a share of the next one past a whole radius; nothing beyond
/// the line.
#[inline(always)]
fn vhs_blur(line: &mut [[f32; 2]], radius: f32, sums: &mut [[f64; 2]], spare: &mut [[f32; 2]]) {
    if !(radius > 0.0) {
        return;
    }
    let count = line.len() as i32;
    let reach = min(trunc_i32(radius), count);
    let part = f64::from(radius - trunc_i32(radius) as f32);
    let mut so_far = [0.0f64; 2];
    sums[0] = so_far;
    for (sum, at) in sums[1..].iter_mut().zip(line.iter()) {
        so_far[0] += f64::from(at[0]);
        so_far[1] += f64::from(at[1]);
        *sum = so_far;
    }
    let norm = 1.0 / (2.0 * f64::from(trunc_i32(radius)) + 1.0 + 2.0 * part);
    let near_an_end = |i: i32| {
        let (a, b) = (max(0, i - reach) as usize, min(count - 1, i + reach) as usize);
        let mut mean = [0.0f32; 2];
        for (c, mean) in mean.iter_mut().enumerate() {
            let mut sum = sums[b + 1][c] - sums[a][c];
            if part > 0.0 {
                if i - reach - 1 >= 0 {
                    sum += part * f64::from(line[(i - reach - 1) as usize][c]);
                }
                if i + reach + 1 < count {
                    sum += part * f64::from(line[(i + reach + 1) as usize][c]);
                }
            }
            *mean = (sum * norm) as f32;
        }
        mean
    };
    // All that lie as far from both ends, straight off.
    let from = min(reach + 1, count);
    let to = max(from, count - reach - 1);
    for i in (0..from).chain(to..count) {
        spare[i as usize] = near_an_end(i);
    }
    let (inside, far) = ((to - from) as usize, 2 * reach as usize + 2);
    if inside > 0 {
        let (low, high) = (&sums[1..][..inside], &sums[far..][..inside]);
        let (before, after) = (&line[..inside], &line[far..][..inside]);
        let spare = &mut spare[from as usize..][..inside];
        for i in 0..inside {
            for c in 0..2 {
                let mut sum = high[i][c] - low[i][c];
                if part > 0.0 {
                    sum += part * f64::from(before[i][c]);
                    sum += part * f64::from(after[i][c]);
                }
                spare[i][c] = (sum * norm) as f32;
            }
        }
    }
    line.copy_from_slice(&spare[..count as usize]);
}
/// Lines side by side, `N` of them, moved right by `by` pixels, read between them;
/// nothing beyond them.
#[inline(always)]
fn vhs_move<const N: usize>(from: &[[f32; N]], to: &mut [[f32; N]], by: f32) {
    let whole = by.floor();
    let t = by - whole;
    let count = from.len();
    // (Moved further than all of a line, nothing of it is left.)
    let k = clamp(i64::from(trunc_i32(whole)), -(count as i64) - 1, count as i64 + 1);
    let first = clamp(k + 1, 0, count as i64) as usize;
    let last = max(first as i64, min(count as i64, count as i64 + k)) as usize;
    let at = |i: i64| if i >= 0 && i < count as i64 { from[i as usize] } else { [0.0; N] };
    for x in (0..first).chain(last..count) {
        let (fa, fb) = (at(x as i64 - k - 1), at(x as i64 - k));
        for c in 0..N {
            to[x][c] = fb[c] + (fa[c] - fb[c]) * t;
        }
    }
    if last > first {
        let left = (first as i64 - k - 1) as usize;
        let (a, b) = (&from[left..][..last - first], &from[left + 1..][..last - first]);
        for ((to, fa), fb) in to[first..last].iter_mut().zip(a).zip(b) {
            for c in 0..N {
                to[c] = fb[c] + (fa[c] - fb[c]) * t;
            }
        }
    }
}
pub(crate) unsafe extern "C" fn vhs_process(
    pixels: *mut c_void,
    width: i32,
    height: i32,
    stride: i32,
    v: *const f32,
    n: i32,
    context: *const Context,
) -> i32 {
    let Some((v, context)) = begin(v, n, context) else { return 1 };
    let amount = clamp(value(v, VH_AMOUNT, 100.0), 0.0, 100.0) / 100.0;
    if !(amount > 0.0) || width <= 0 || height <= 0 {
        return 0;
    }
    let area = box_of(&context, width, height);
    if area.w < 1.0 || area.h < 1.0 {
        return 0;
    }
    let scale = scale_of(&context) as f32;
    let shift = clamp(value(v, 0, 4.0), -40.0, 40.0) * scale;
    let smear = clamp(value(v, VH_SMEAR, 5.0), 0.0, 60.0) * scale;
    let softness = clamp(value(v, VH_SOFTNESS, 1.0), 0.0, 10.0) * scale;
    let jitter = clamp(value(v, VH_JITTER, 1.0), 0.0, 20.0) * scale;
    let tracking = clamp(value(v, VH_TRACKING, 30.0), 0.0, 100.0) / 100.0;
    let roll = clamp(f64::from(value(v, VH_ROLL, 0.15)), -2.0, 2.0);
    let heads = clamp(value(v, VH_HEADS, 50.0), 0.0, 100.0) / 100.0;
    let snow = clamp(value(v, VH_SNOW, 15.0), 0.0, 100.0) / 100.0;
    let dropouts = clamp(value(v, VH_DROPOUTS, 15.0), 0.0, 100.0) / 100.0;
    let saturation = clamp(value(v, VH_SATURATION, 80.0), 0.0, 200.0) / 100.0;
    let rate = clamp(f64::from(value(v, VH_RATE, 30.0)), 1.0, 60.0);
    let seed = clamp(whole(v, VH_SEED, 1), 0, 1000000) as u32;
    // Which of the tape's frames this moment shows: the noise is that frame's.
    let step = trunc_f64_i32((context.seconds * rate + 1e-9).floor());
    let frame = seed.wrapping_mul(7919).wrapping_add((step as u32).wrapping_mul(104729));
    // Heights below are measured down from the box's top.
    // The tracking band: its middle rolls down the box, a tenth of it tall.
    let mut turn = roll * context.seconds + f64::from(hashed(seed as i32, 0, 0x5eed, 41));
    turn -= turn.floor();
    let band_middle = turn as f32 * area.h;
    let band_half = max(2.0, area.h * 0.05);
    // The head-switching tear: the box's last lines.
    let tear_top = area.h - max(3.0, area.h * 0.035);
    let tear_height = area.h - tear_top;
    // The tape's noise is keyed to the layer's own lines and pixels, counted
    // from its box's corner: while a tape frame lasts it stays put on the
    // layer, however the raster round it is framed.
    let first_line = trunc_i32((0.5 - area.y).floor());
    let first_pixel = trunc_i32((0.5 - area.x).floor());
    let rows = Pixels::new(pixels, stride);
    let count = width as usize;
    for_rows(&context, height, #[inline(always)] |from_row, to_row| {
        // Of each pixel its brightness and its cover, and how far its blue and its red
        // are from that brightness.
        let mut moved = vec![[0.0f32; 4]; count];
        let (mut tone, mut tint) = (vec![[0.0f32; 2]; count], vec![[0.0f32; 2]; count]);
        let mut spare = vec![[0.0f32; 2]; count];
        let mut sums = vec![[0.0f64; 2]; count + 1];
        // What is laid over the brightness, with numbers to spare.
        let (mut noise, mut streak) = (vec![0.0f32; count + 4], vec![0.0f32; count + 4]);
        for y in from_row..to_row {
            // SAFETY: row y of the layer, this worker's alone.
            let p = unsafe { rows.floats(y, count * 4) };
            let middle = y as f32 + 0.5 - area.y;
            let line = y.wrapping_add(first_line);
            // How far into the rolling band this line is (it wraps round the box).
            let mut off = (middle - band_middle) % area.h;
            if off < -area.h * 0.5 {
                off += area.h;
            }
            if off >= area.h * 0.5 {
                off -= area.h;
            }
            let in_band = if tracking > 0.0 { max(0.0, 1.0 - (off / band_half) * (off / band_half)) } else { 0.0 };
            let tear = if heads > 0.0 && middle > tear_top && middle < area.h {
                (middle - tear_top) / tear_height
            } else {
                0.0
            };
            let mut by = jitter * (2.0 * hashed(line, 5, frame, 13) - 1.0);
            by += tracking * in_band * area.w * 0.03 * (2.0 * hashed(line, 3, frame, 9) - 1.0) * (0.5 + 0.5 * in_band);
            by += heads * tear * tear * area.w * 0.025 * (0.7 + 0.3 * hashed(line, 4, frame, 11));
            vhs_move(p.as_chunks::<4>().0, &mut moved, by);
            for ((tone, tint), &[r, g, b, a]) in tone.iter_mut().zip(&mut tint).zip(&moved) {
                let luma = 0.299 * r + 0.587 * g + 0.114 * b;
                *tone = [luma, a];
                *tint = [b - luma, r - luma];
            }
            // The colour lags behind and smears; the brightness only softens.
            if shift != 0.0 {
                vhs_move(&tint, &mut spare, shift);
                tint.copy_from_slice(&spare);
            }
            vhs_blur(&mut tone, softness, &mut sums, &mut spare);
            for _ in 0..2 {
                vhs_blur(&mut tint, smear * 0.5, &mut sums, &mut spare);
            }
            // A dropout on this line, now and then: a white streak with soft ends.
            let (mut drop_from, mut drop_length) = (0.0f32, 0.0f32);
            if dropouts > 0.0 && hashed(line, 0, frame, 7) < dropouts * 0.006 {
                drop_from = hashed(line, 1, frame, 7) * area.w;
                drop_length = (0.03 + 0.15 * hashed(line, 2, frame, 7)) * area.w;
            }
            let lift = tracking * in_band * 0.1;
            let grain = snow * 0.35 + tracking * in_band * 0.5 + heads * tear * 0.4;
            if grain > 0.0 {
                for (x, noise) in noise.iter_mut().enumerate() {
                    *noise = 2.0 * hashed((x as i32).wrapping_add(first_pixel), line, frame, 17) - 1.0;
                }
            } else {
                noise.fill(0.0);
            }
            if drop_length > 0.0 {
                for (x, streak) in streak.iter_mut().enumerate() {
                    let t = (x as f32 + 0.5 - area.x - drop_from) / drop_length;
                    *streak = if t > 0.0 && t < 1.0 { (3.14159265f32 * t).sin().sqrt() } else { 0.0 };
                }
            }
            // Four pixels at a time; past the line's end there are clear ones.
            for (((o, tone), tint), (noise, streak)) in p.chunks_mut(16).zip(tone.chunks(4)).zip(tint.chunks(4)).zip(noise.chunks(4).zip(streak.chunks(4))) {
                let (mut own, mut tones, mut tints) = ([[0.0f32; 4]; 4], [[0.0f32; 2]; 4], [[0.0f32; 2]; 4]);
                own.as_flattened_mut()[..o.len()].copy_from_slice(o);
                tones[..tone.len()].copy_from_slice(tone);
                tints[..tint.len()].copy_from_slice(tint);
                // SAFETY: SSE is part of x86-64; four floats of each read and written.
                unsafe {
                    let one = _mm_set1_ps(1.0);
                    let zero = _mm_setzero_ps();
                    let pairs = |of: &[[f32; 2]; 4]| {
                        let (a, b) = (_mm_loadu_ps(of[0].as_ptr()), _mm_loadu_ps(of[2].as_ptr()));
                        (_mm_shuffle_ps::<0x88>(a, b), _mm_shuffle_ps::<0xDD>(a, b))
                    };
                    let (luma, cover) = pairs(&tones);
                    let (u, w) = pairs(&tints);
                    let alpha = _mm_min_ps(_mm_max_ps(cover, zero), one);
                    let (u, w) = (_mm_mul_ps(u, _mm_set1_ps(saturation)), _mm_mul_ps(w, _mm_set1_ps(saturation)));
                    let mut luma = _mm_add_ps(luma, _mm_mul_ps(_mm_set1_ps(lift), alpha));
                    luma = _mm_add_ps(luma, _mm_mul_ps(_mm_mul_ps(_mm_set1_ps(grain), alpha), _mm_loadu_ps(noise.as_ptr())));
                    if drop_length > 0.0 {
                        luma = _mm_add_ps(luma, _mm_mul_ps(_mm_mul_ps(_mm_set1_ps(0.9), alpha), _mm_loadu_ps(streak.as_ptr())));
                    }
                    let (r, b) = (_mm_add_ps(luma, w), _mm_add_ps(luma, u));
                    let g = _mm_sub_ps(_mm_sub_ps(luma, _mm_mul_ps(_mm_set1_ps(0.299), r)), _mm_mul_ps(_mm_set1_ps(0.114), b));
                    let g = _mm_div_ps(g, _mm_set1_ps(0.587));
                    let within = |c: __m128| _mm_min_ps(_mm_max_ps(c, zero), alpha);
                    let (r, g, b) = (within(r), within(g), within(b));
                    // Back to four numbers a pixel.
                    let (rg, rg_after) = (_mm_shuffle_ps::<0x44>(r, g), _mm_shuffle_ps::<0xEE>(r, g));
                    let (ba, ba_after) = (_mm_shuffle_ps::<0x44>(b, alpha), _mm_shuffle_ps::<0xEE>(b, alpha));
                    let made = [
                        _mm_shuffle_ps::<0x88>(rg, ba),
                        _mm_shuffle_ps::<0xDD>(rg, ba),
                        _mm_shuffle_ps::<0x88>(rg_after, ba_after),
                        _mm_shuffle_ps::<0xDD>(rg_after, ba_after),
                    ];
                    for k in 0..4 {
                        let was = _mm_loadu_ps(own[k].as_ptr());
                        _mm_storeu_ps(own[k].as_mut_ptr(), _mm_add_ps(was, _mm_mul_ps(_mm_sub_ps(made[k], was), _mm_set1_ps(amount))));
                    }
                }
                o.copy_from_slice(&own.as_flattened()[..o.len()]);
            }
        }
    });
    0
}

pub(crate) static VHS_PARAMETERS: Shared<[Parameter; 13]> = Shared([
    number(c"shift", c"Colour Shift", -40.0, 40.0, 4.0, 0.1, Some(c" px"), None),
    number(c"smear", c"Colour Smear", 0.0, 60.0, 5.0, 0.1, Some(c" px"), None),
    number(c"softness", c"Softness", 0.0, 10.0, 1.0, 0.1, Some(c" px"), None),
    number(c"jitter", c"Line Jitter", 0.0, 20.0, 1.0, 0.1, Some(c" px"), None),
    number(c"tracking", c"Tracking", 0.0, 100.0, 30.0, 1.0, Some(c" %"), None),
    number(c"roll", c"Band Speed", -2.0, 2.0, 0.15, 0.01, None, None),
    number(c"heads", c"Head Switching", 0.0, 100.0, 50.0, 1.0, Some(c" %"), None),
    number(c"snow", c"Snow", 0.0, 100.0, 15.0, 1.0, Some(c" %"), None),
    number(c"dropouts", c"Dropouts", 0.0, 100.0, 15.0, 1.0, Some(c" %"), None),
    number(c"saturation", c"Saturation", 0.0, 200.0, 80.0, 1.0, Some(c" %"), None),
    number(c"rate", c"Tape Rate", 1.0, 60.0, 30.0, 1.0, Some(c" fps"), None),
    number(c"seed", c"Seed", 0.0, 10000.0, 1.0, 1.0, None, None),
    number(c"amount", c"Amount", 0.0, 100.0, 100.0, 1.0, Some(c" %"), None),
]);
pub(crate) static VHS_HELP: Shared<[*const c_char; 13]> = Shared([
    c"How far the colour lags behind the picture, in layer pixels: a tape's colour runs late, to the right".as_ptr(),
    c"How far the colour smears along each line, in layer pixels".as_ptr(),
    c"How soft the picture itself is along the lines, in layer pixels".as_ptr(),
    c"How far each line jitters sideways, in layer pixels".as_ptr(),
    c"How badly the tracking slips: a band of torn, snowy lines that rolls down the frame".as_ptr(),
    c"How fast the tracking band rolls: frames' heights a second, below nought upwards".as_ptr(),
    c"How far the last lines tear sideways where the tape's heads switch".as_ptr(),
    c"How much snow sparkles over the picture".as_ptr(),
    c"How often a white dropout streaks along a line".as_ptr(),
    c"How much colour the tape keeps: below 100% it fades, above it runs hot".as_ptr(),
    c"How many times a second the tape's noise changes: 30 for a video tape, lower for a stutter".as_ptr(),
    c"Another tape: the same wear in other places".as_ptr(),
    c"How much of the tape's look is laid over the picture".as_ptr(),
]);
