// ---- Shards -----------------------------------------------------------------------------
// The layer breaks into pieces that fly from the Impact Point: Glass, cells
// that are smaller round the impact, or square Blocks. From Break Time on each
// piece leaves at the speed Force gives it -- full within Impact Radius, less
// and less beyond -- tumbles at up to Spin, comes toward the viewer or falls
// away by up to Depth a second, drops with Gravity and fades out over Fade Out
// (never, at 0). Randomness spreads each piece's speed, heading and fade, and
// how even the glass is. Come Together runs it backwards: the pieces fly in
// and settle into the whole layer at Break Time.
//
// Every pixel of the layer belongs to exactly one piece, and a piece is read
// through the taps of its own pixels alone, so pieces that have not moved
// apart put the picture back exactly, without a seam where they meet. Where
// flying pieces cross they are mixed rather than stacked.
use super::*;
use std::sync::Mutex;

const SH_IMPACT: usize = 0;
const SH_PIECES: usize = 2;
const SH_SHAPE: usize = 3;
const SH_TIME: usize = 4;
const SH_FORCE: usize = 5;
const SH_RADIUS: usize = 6;
const SH_GRAVITY: usize = 7;
const SH_SPIN: usize = 8;
const SH_DEPTH: usize = 9;
const SH_RANDOM: usize = 10;
const SH_FADE: usize = 11;
const SH_REVERSE: usize = 12;
const SH_SEED: usize = 13;
const MOST_SHARDS: i32 = 600;
const SHARDS_ROOM: f64 = 1024.0;
/// Seconds since the break (Come Together: until it), negative before.
fn shards_elapsed(v: &[f32], context: Option<&Context>) -> f64 {
    let seconds = context.map_or(0.0, |c| c.seconds);
    let at = clamp(f64::from(value(v, SH_TIME, 0.0)), 0.0, 36000.0);
    if whole(v, SH_REVERSE, 0) != 0 {
        at - seconds
    } else {
        seconds - at
    }
}
fn shards_still(v: &[f32]) -> bool {
    value(v, SH_FORCE, 400.0) == 0.0
        && value(v, SH_GRAVITY, 500.0) == 0.0
        && value(v, SH_SPIN, 270.0) == 0.0
        && value(v, SH_DEPTH, 40.0) == 0.0
        && value(v, SH_FADE, 1.0) <= 0.0
}
pub(crate) unsafe extern "C" fn shards_inert(v: *const f32, n: i32) -> i32 {
    i32::from(shards_still(values(v, n)))
}
pub(crate) unsafe extern "C" fn shards_varies(_: *const f32, _: i32) -> i32 {
    1
}
/// How far past the layer's box a piece gets while it can still be seen: as
/// far as it flies and falls before it has faded, and as far again as half a
/// piece, grown, turns out. Without a fade, as far as there is room for.
fn shards_reach_of(v: &[f32], context: Option<&Context>) -> f64 {
    let fade = clamp(f64::from(value(v, SH_FADE, 1.0)), 0.0, 30.0);
    let seen = if fade > 0.0 { fade } else { 30.0 };
    let speed = clamp(f64::from(value(v, SH_FORCE, 400.0)), 0.0, 5000.0);
    let gravity = clamp(f64::from(value(v, SH_GRAVITY, 500.0)), -5000.0, 5000.0).abs();
    let mut far = speed * seen + 0.5 * gravity * seen * seen;
    let depth = clamp(f64::from(value(v, SH_DEPTH, 40.0)), 0.0, 300.0) / 100.0;
    if let Some(c) = context.filter(|c| c.box_width > 0.0 && c.box_height > 0.0) {
        let pieces = clamp(f64::from(value(v, SH_PIECES, 60.0)), 3.0, f64::from(MOST_SHARDS));
        far += 1.5 * (c.box_width * c.box_height / pieces).sqrt() * (1.0 + depth * seen);
    }
    min(SHARDS_ROOM, (far / 64.0).ceil() * 64.0)
}
pub(crate) unsafe extern "C" fn shards_reach_with_data(v: *const f32, n: i32, _scale: f64, context: *const Context) -> f64 {
    shards_reach_of(values(v, n), Context::read(context).as_ref())
}
pub(crate) unsafe extern "C" fn shards_reach(v: *const f32, n: i32, _scale: f64) -> f64 {
    shards_reach_of(values(v, n), None)
}
#[derive(Clone, Copy)]
struct Shard {
    sum_x: f64,
    sum_y: f64,
    count: f64, // its pixels, for its middle
    x0: i32,
    y0: i32,
    x1: i32,
    y1: i32, // their box in the raster
    // As drawn: p = middle + shift + size R(turn) (q - middle), and back.
    cx: f64,
    cy: f64,
    dx: f64,
    dy: f64,
    cos_t: f64,
    sin_t: f64,
    size: f64,
    alpha: f64,
    ox0: f64,
    oy0: f64,
    ox1: f64,
    oy1: f64, // where it lands, raster pixels
}
impl Default for Shard {
    fn default() -> Shard {
        Shard {
            sum_x: 0.0,
            sum_y: 0.0,
            count: 0.0,
            x0: 1 << 30,
            y0: 1 << 30,
            x1: -1,
            y1: -1,
            cx: 0.0,
            cy: 0.0,
            dx: 0.0,
            dy: 0.0,
            cos_t: 1.0,
            sin_t: 0.0,
            size: 1.0,
            alpha: 1.0,
            ox0: 0.0,
            oy0: 0.0,
            ox1: -1.0,
            oy1: -1.0,
        }
    }
}
pub(crate) unsafe extern "C" fn shards_process(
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
    let tau = shards_elapsed(v, Some(&context));
    if width <= 0 || height <= 0 || !(tau > 0.0) || shards_still(v) {
        return 0;
    }
    let scale = scale_of(&context);
    let area = box_of(&context, width, height);
    let count = clamp(whole(v, SH_PIECES, 60), 3, MOST_SHARDS);
    let blocks = whole(v, SH_SHAPE, 0) == 1;
    let seed = clamp(whole(v, SH_SEED, 1), 0, 1000000) as u32;
    let random = clamp(f64::from(value(v, SH_RANDOM, 50.0)), 0.0, 100.0) / 100.0;
    let ix = area.x + f64::from(value(v, SH_IMPACT, 50.0)) / 100.0 * area.w;
    let iy = area.y + f64::from(value(v, SH_IMPACT + 1, 50.0)) / 100.0 * area.h;
    let radius = clamp(f64::from(value(v, SH_RADIUS, 300.0)), 1.0, 10000.0) * scale;
    let (w, h) = (width as usize, height as usize);
    let rows = Pixels::new(pixels, stride);
    // What the layer is now, kept to be read from while the pieces are drawn:
    // only the rows and columns where there is anything. Each row's ends are
    // found on the workers -- the room round a frame-wide layer makes this a
    // raster of ten million pixels -- and put together after.
    let mut row_first = vec![width; h];
    let mut row_last = vec![-1i32; h];
    {
        let (first_slots, last_slots) = (Slots::new(&mut row_first), Slots::new(&mut row_last));
        for_rows(&context, height, #[inline(always)] |begin, end| {
            for y in begin..end {
                // SAFETY: row y of the picture, only read; its entries are this worker's alone.
                let line = unsafe { rows.floats(y, w * 4) };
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
    let cw = cx1 - cx0 + 1;
    let ch = cy1 - cy0 + 1;
    let (cwu, chu) = (cw as usize, ch as usize);
    let mut kept = Scratch::new(cwu * chu * 4);
    let source = Shared32(kept.as_mut_ptr());
    for_rows(&context, ch, #[inline(always)] |begin, end| {
        for y in begin..end {
            // SAFETY: row y of the copy is this worker's alone; the picture is only read.
            unsafe {
                let line = rows.floats(cy0 + y, (cx0 as usize + cwu) * 4);
                std::slice::from_raw_parts_mut(source.at(y as usize * cwu * 4), cwu * 4).copy_from_slice(&line[cx0 as usize * 4..(cx0 as usize + cwu) * 4]);
            }
        }
    });
    let src: &[f32] = std::slice::from_raw_parts(source.at(0) as *const f32, cwu * chu * 4);
    // Which piece every pixel with anything in it belongs to; -1 for none.
    // Every entry is written below, on the workers.
    let mut label = vec![0i32; cwu * chu];
    let pieces: i32;
    // The box in whole pixels, which the pieces divide among them.
    let (bx, by, bw, bh) = (area.x, area.y, max(1.0, area.w), max(1.0, area.h));
    if blocks {
        let cols = max(1, lround_f64((f64::from(count) * bw / bh).sqrt()));
        let rows_n = max(1, lround_f64(f64::from(count) / f64::from(cols)));
        pieces = cols * rows_n;
        let label_slots = Slots::new(&mut label);
        for_rows(&context, ch, #[inline(always)] |begin, end| {
            for y in begin..end {
                for x in 0..cw {
                    let at = y as usize * cwu + x as usize;
                    // SAFETY: row y of the labels is this worker's alone.
                    if !(src[at * 4 + 3] > 0.0) {
                        unsafe { *label_slots.at(at) = -1 };
                        continue;
                    }
                    let c = clamp(trunc_f64_i32(((f64::from(cx0 + x) + 0.5 - bx) / bw * f64::from(cols)).floor()), 0, cols - 1);
                    let r = clamp(trunc_f64_i32(((f64::from(cy0 + y) + 0.5 - by) / bh * f64::from(rows_n)).floor()), 0, rows_n - 1);
                    unsafe { *label_slots.at(at) = r * cols + c };
                }
            }
        });
    } else {
        // Two thirds of the seeds spread evenly over the box, a third gathered
        // round the impact, where glass breaks finest.
        let mut sx: Vec<f64> = Vec::new();
        let mut sy: Vec<f64> = Vec::new();
        let even = max(1, count - count / 3);
        let cols = max(1, lround_f64((f64::from(even) * bw / bh).sqrt()));
        let rows_n = max(1, lround_f64(f64::from(even) / f64::from(cols)));
        let jitter = 0.25 + 0.7 * random;
        for r in 0..rows_n {
            for c in 0..cols {
                let k = (r * cols + c) as u32;
                sx.push(bx + (f64::from(c) + 0.5 + (f64::from(hashed(seed, k, 11)) - 0.5) * jitter) * bw / f64::from(cols));
                sy.push(by + (f64::from(r) + 0.5 + (f64::from(hashed(seed, k, 12)) - 0.5) * jitter) * bh / f64::from(rows_n));
            }
        }
        for k in 0..count / 3 {
            let a = 2.0 * PI * f64::from(hashed(seed, k as u32, 13));
            let d = radius * f64::from(hashed(seed, k as u32, 14).sqrt());
            let px = ix + a.cos() * d;
            let py = iy + a.sin() * d;
            if px >= bx && px < bx + bw && py >= by && py < by + bh {
                sx.push(px);
                sy.push(py);
            }
        }
        pieces = sx.len() as i32;
        // The nearest seed on a coarse grid first, then for each pixel the nearest
        // of those found round it: a seed's cell is wider than the grid's step.
        let step = clamp((((bw * bh) / f64::from(pieces)).sqrt() / 3.0).floor(), 2.0, 8.0);
        let gw = (f64::from(cw) / step).ceil() as i32 + 2;
        let gh = (f64::from(ch) / step).ceil() as i32 + 2;
        let mut coarse = vec![0i32; gw as usize * gh as usize];
        {
            let coarse_slots = Slots::new(&mut coarse);
            for_rows(&context, gh, #[inline(always)] |begin, end| {
                for j in begin..end {
                    for i in 0..gw {
                        let px = f64::from(cx0) + (f64::from(i) - 0.5) * step;
                        let py = f64::from(cy0) + (f64::from(j) - 0.5) * step;
                        let mut best = 0i32;
                        let mut best_d = 1e300f64;
                        for k in 0..pieces as usize {
                            let d = (sx[k] - px) * (sx[k] - px) + (sy[k] - py) * (sy[k] - py);
                            if d < best_d {
                                best_d = d;
                                best = k as i32;
                            }
                        }
                        // SAFETY: row j of the grid is this worker's alone.
                        unsafe { *coarse_slots.at(j as usize * gw as usize + i as usize) = best };
                    }
                }
            });
        }
        // The seeds round each grid point, each once and in order: a pixel weighs
        // those few, not the sixteen grid points round it with their repeats. The
        // nearest wins, the lowest number on a tie, as before.
        const NEAR: usize = 16;
        let mut nearby = vec![0i32; gw as usize * gh as usize * NEAR];
        let mut near_count = vec![0i32; gw as usize * gh as usize];
        {
            let (nearby_slots, count_slots) = (Slots::new(&mut nearby), Slots::new(&mut near_count));
            let coarse = &coarse;
            for_rows(&context, gh, #[inline(always)] |begin, end| {
                for j in begin..end {
                    for i in 0..gw {
                        let base = (j as usize * gw as usize + i as usize) * NEAR;
                        let mut found = 0usize;
                        for b in j - 1..=j + 2 {
                            for a in i - 1..=i + 2 {
                                let k = coarse[clamp(b, 0, gh - 1) as usize * gw as usize + clamp(a, 0, gw - 1) as usize];
                                let mut at = 0usize;
                                // SAFETY: this grid point's list is this worker's alone.
                                unsafe {
                                    while at < found && *nearby_slots.at(base + at) < k {
                                        at += 1;
                                    }
                                    if at < found && *nearby_slots.at(base + at) == k {
                                        continue;
                                    }
                                    let mut m = found;
                                    while m > at {
                                        *nearby_slots.at(base + m) = *nearby_slots.at(base + m - 1);
                                        m -= 1;
                                    }
                                    *nearby_slots.at(base + at) = k;
                                }
                                found += 1;
                            }
                        }
                        unsafe { *count_slots.at(j as usize * gw as usize + i as usize) = found as i32 };
                    }
                }
            });
        }
        {
            let label_slots = Slots::new(&mut label);
            let (nearby, near_count) = (&nearby, &near_count);
            for_rows(&context, ch, #[inline(always)] |begin, end| {
                for y in begin..end {
                    for x in 0..cw {
                        let at = y as usize * cwu + x as usize;
                        if !(src[at * 4 + 3] > 0.0) {
                            // SAFETY: row y of the labels is this worker's alone.
                            unsafe { *label_slots.at(at) = -1 };
                            continue;
                        }
                        let px = f64::from(cx0 + x) + 0.5;
                        let py = f64::from(cy0 + y) + 0.5;
                        let i = clamp(trunc_f64_i32((f64::from(x) + 0.5) / step + 0.5), 0, gw - 1);
                        let j = clamp(trunc_f64_i32((f64::from(y) + 0.5) / step + 0.5), 0, gh - 1);
                        let list = &nearby[(j as usize * gw as usize + i as usize) * NEAR..][..NEAR];
                        let found = near_count[j as usize * gw as usize + i as usize];
                        let mut best = list[0];
                        let mut best_d = 1e300f64;
                        for m in 0..found as usize {
                            let k = list[m] as usize;
                            let d = (sx[k] - px) * (sx[k] - px) + (sy[k] - py) * (sy[k] - py);
                            if d < best_d {
                                best_d = d;
                                best = k as i32;
                            }
                        }
                        unsafe { *label_slots.at(at) = best };
                    }
                }
            });
        }
    }
    let label = &label;
    // Each piece's middle and box, a band of rows on each worker, the bands put
    // together after. The sums are of halves well under 2^52, which a double
    // adds exactly in any order: however the rows are shared out, the middles
    // come out the same to the bit.
    let gathering = Mutex::new(vec![Shard::default(); max(pieces, 1) as usize]);
    for_rows(&context, ch, #[inline(always)] |begin, end| {
        let mut part = vec![Shard::default(); max(pieces, 1) as usize];
        for y in begin..end {
            for x in 0..cw {
                let k = label[y as usize * cwu + x as usize];
                if k < 0 {
                    continue;
                }
                let s = &mut part[k as usize];
                s.sum_x += f64::from(cx0 + x) + 0.5;
                s.sum_y += f64::from(cy0 + y) + 0.5;
                s.count += 1.0;
                s.x0 = min(s.x0, cx0 + x);
                s.x1 = max(s.x1, cx0 + x);
                s.y0 = min(s.y0, cy0 + y);
                s.y1 = max(s.y1, cy0 + y);
            }
        }
        let mut shards = gathering.lock().unwrap();
        for k in 0..part.len() {
            let p = part[k];
            if p.count <= 0.0 {
                continue;
            }
            let s = &mut shards[k];
            s.sum_x += p.sum_x;
            s.sum_y += p.sum_y;
            s.count += p.count;
            s.x0 = min(s.x0, p.x0);
            s.x1 = max(s.x1, p.x1);
            s.y0 = min(s.y0, p.y0);
            s.y1 = max(s.y1, p.y1);
        }
    });
    let mut shards = gathering.into_inner().unwrap();
    // Where each one has got to.
    let force = clamp(f64::from(value(v, SH_FORCE, 400.0)), 0.0, 5000.0) * scale;
    let gravity = clamp(f64::from(value(v, SH_GRAVITY, 500.0)), -5000.0, 5000.0) * scale;
    let spin = clamp(f64::from(value(v, SH_SPIN, 270.0)), 0.0, 2160.0) * PI / 180.0;
    let depth = clamp(f64::from(value(v, SH_DEPTH, 40.0)), 0.0, 300.0) / 100.0;
    let fade = clamp(f64::from(value(v, SH_FADE, 1.0)), 0.0, 30.0);
    for k in 0..pieces {
        let s = &mut shards[k as usize];
        if s.count <= 0.0 {
            continue;
        }
        let ku = k as u32;
        s.cx = s.sum_x / s.count;
        s.cy = s.sum_y / s.count;
        let ax = s.cx - ix;
        let ay = s.cy - iy;
        let d = ax.hypot(ay);
        let mut heading = if d > 1e-9 { ay.atan2(ax) } else { 2.0 * PI * f64::from(hashed(seed, ku, 21)) };
        heading += (f64::from(hashed(seed, ku, 22)) - 0.5) * 1.2 * random;
        let speed = force / (1.0 + (d / radius) * (d / radius)) * (1.0 - 0.6 * random * f64::from(hashed(seed, ku, 23)));
        s.dx = heading.cos() * speed * tau;
        s.dy = heading.sin() * speed * tau + 0.5 * gravity * tau * tau;
        let turn = spin * f64::from(2.0 * hashed(seed, ku, 24) - 1.0) * tau;
        s.cos_t = turn.cos();
        s.sin_t = turn.sin();
        s.size = max(0.05, 1.0 + depth * f64::from(2.0 * hashed(seed, ku, 25) - 1.0) * tau);
        let life = if fade > 0.0 { fade * (1.0 - 0.5 * random * f64::from(hashed(seed, ku, 26))) } else { 0.0 };
        s.alpha = if life > 0.0 { clamp(1.0 - tau / life, 0.0, 1.0) } else { 1.0 };
        // Its box (one pixel more, for the taps between pixels) where it lands.
        let (mut l, mut t, mut r, mut b) = (1e300f64, 1e300f64, -1e300f64, -1e300f64);
        for qx in [f64::from(s.x0) - 1.0, f64::from(s.x1) + 2.0] {
            for qy in [f64::from(s.y0) - 1.0, f64::from(s.y1) + 2.0] {
                let ux = (qx - s.cx) * s.size;
                let uy = (qy - s.cy) * s.size;
                let px = s.cx + s.dx + ux * s.cos_t - uy * s.sin_t;
                let py = s.cy + s.dy + ux * s.sin_t + uy * s.cos_t;
                l = min(l, px);
                r = max(r, px);
                t = min(t, py);
                b = max(b, py);
            }
        }
        s.ox0 = max(0.0, l.floor());
        s.ox1 = min(f64::from(width - 1), r.ceil());
        s.oy0 = max(0.0, t.floor());
        s.oy1 = min(f64::from(height - 1), b.ceil());
    }
    let shards = &shards;
    // Drawn row by row: every piece over a row adds what it shows there.
    for_rows(&context, height, #[inline(always)] |begin, end| {
        for y in begin..end {
            // SAFETY: row y of the picture, this worker's alone.
            let out = unsafe { rows.floats(y, w * 4) };
            out.fill(0.0);
            for k in 0..pieces {
                let s = &shards[k as usize];
                if s.count <= 0.0 || s.alpha <= 0.0 || f64::from(y) < s.oy0 || f64::from(y) > s.oy1 {
                    continue;
                }
                let inverse = 1.0 / s.size;
                // Only where the way back lands within a pixel of the piece's own box:
                // beyond, every tap is another piece's. Along the row the way back is
                // a straight line, q = a x + b, so that is one run of the row.
                let down = f64::from(y) + 0.5 - s.cy - s.dy;
                let along = 0.5 - s.cx - s.dx;
                let mut from = s.ox0;
                let mut to = s.ox1;
                let mut within = |a: f64, b: f64, low: f64, high: f64| {
                    if a.abs() < 1e-12 {
                        if b < low - 1.0 || b >= high + 1.0 {
                            to = from - 1.0;
                        }
                        return;
                    }
                    let mut first = (low - b) / a;
                    let mut last = (high - b) / a;
                    if first > last {
                        std::mem::swap(&mut first, &mut last);
                    }
                    from = max(from, first.floor() - 1.0);
                    to = min(to, last.ceil() + 1.0);
                };
                within(
                    s.cos_t * inverse,
                    s.cx + (along * s.cos_t + down * s.sin_t) * inverse - 0.5 - f64::from(cx0),
                    f64::from(s.x0 - cx0) - 1.0,
                    f64::from(s.x1 - cx0) + 1.0,
                );
                within(
                    -s.sin_t * inverse,
                    s.cy + (-along * s.sin_t + down * s.cos_t) * inverse - 0.5 - f64::from(cy0),
                    f64::from(s.y0 - cy0) - 1.0,
                    f64::from(s.y1 - cy0) + 1.0,
                );
                if !(from <= to) {
                    continue; // and so both lie within the row
                }
                for x in trunc_f64_i32(from)..=trunc_f64_i32(to) {
                    // Back from where it is drawn to where it was.
                    let px = f64::from(x) + 0.5 - s.cx - s.dx;
                    let py = f64::from(y) + 0.5 - s.cy - s.dy;
                    let qx = s.cx + (px * s.cos_t + py * s.sin_t) * inverse - 0.5 - f64::from(cx0);
                    let qy = s.cy + (-px * s.sin_t + py * s.cos_t) * inverse - 0.5 - f64::from(cy0);
                    let x0 = trunc_f64_i32(qx.floor());
                    let y0 = trunc_f64_i32(qy.floor());
                    if x0 < -1 || y0 < -1 || x0 >= cw || y0 >= ch {
                        continue;
                    }
                    let fx = (qx - f64::from(x0)) as f32;
                    let fy = (qy - f64::from(y0)) as f32;
                    let mut sum = [0.0f32; 4];
                    let taps = [[x0, y0], [x0 + 1, y0], [x0, y0 + 1], [x0 + 1, y0 + 1]];
                    let weights = [(1.0 - fx) * (1.0 - fy), fx * (1.0 - fy), (1.0 - fx) * fy, fx * fy];
                    for tap in 0..4 {
                        let (tx, ty) = (taps[tap][0], taps[tap][1]);
                        if tx < 0 || ty < 0 || tx >= cw || ty >= ch || label[ty as usize * cwu + tx as usize] != k {
                            continue;
                        }
                        let texel = &src[(ty as usize * cwu + tx as usize) * 4..][..4];
                        for c in 0..4 {
                            sum[c] += weights[tap] * texel[c];
                        }
                    }
                    if sum[3] <= 0.0 {
                        continue;
                    }
                    let o = &mut out[x as usize * 4..x as usize * 4 + 4];
                    for c in 0..4 {
                        o[c] += s.alpha as f32 * sum[c];
                    }
                }
            }
            // Pieces crossing are mixed, never brighter than one alone.
            for x in 0..w {
                let o = &mut out[x * 4..x * 4 + 4];
                if o[3] > 1.0 {
                    let k = 1.0 / o[3];
                    for c in 0..4 {
                        o[c] *= k;
                    }
                }
            }
        }
    });
    0
}
pub(crate) static SHARDS_PARAMETERS: Shared<[Parameter; 13]> = Shared([
    point(c"impact", c"Impact Point", 50.0, 50.0, None),
    number(c"pieces", c"Pieces", 3.0, 600.0, 60.0, 1.0, None, None),
    choice(c"shape", c"Shape", c"Glass\nBlocks", 2, 0),
    number(c"time", c"Break Time", 0.0, 36000.0, 0.0, 0.01, Some(c" s"), None),
    number(c"force", c"Force", 0.0, 5000.0, 400.0, 1.0, Some(c" px/s"), None),
    number(c"radius", c"Impact Radius", 1.0, 10000.0, 300.0, 1.0, Some(c" px"), None),
    number(c"gravity", c"Gravity", -5000.0, 5000.0, 500.0, 1.0, Some(c" px/s²"), None),
    number(c"spin", c"Spin", 0.0, 2160.0, 270.0, 1.0, Some(c"°/s"), None),
    number(c"depth", c"Depth", 0.0, 300.0, 40.0, 1.0, Some(c" %"), None),
    number(c"random", c"Randomness", 0.0, 100.0, 50.0, 1.0, Some(c" %"), None),
    number(c"fade", c"Fade Out", 0.0, 30.0, 1.0, 0.05, Some(c" s"), None),
    toggle(c"reverse", c"Come Together", false, None),
    number(c"seed", c"Seed", 0.0, 100000.0, 1.0, 1.0, None, None),
]);

pub(crate) static SHARDS_HELP: Shared<[*const c_char; 13]> = Shared([
    c"Where the layer is struck: the pieces fly away from here, and the glass breaks finest round it (Pick it in the viewer)".as_ptr(),
    c"How many pieces the layer breaks into".as_ptr(),
    c"Glass: cells of all shapes, smaller round the impact. Blocks: a grid of squares".as_ptr(),
    c"When, in the layer's own time, it breaks (Come Together: when the pieces have all arrived)".as_ptr(),
    c"How fast the pieces leave, in layer pixels a second, at the impact".as_ptr(),
    c"Within this distance of the impact the pieces leave at full Force; further out, slower and slower".as_ptr(),
    c"How fast the pieces fall: below nought they rise".as_ptr(),
    c"How fast the pieces can turn".as_ptr(),
    c"How much a piece can grow toward the viewer, or shrink away, each second".as_ptr(),
    c"How differently the pieces fly, turn and fade, and how uneven the glass is".as_ptr(),
    c"How long the pieces take to fade away; 0 keeps them".as_ptr(),
    c"Runs it backwards: the pieces fly in and come together as the whole layer at Break Time".as_ptr(),
    c"Another number breaks it another way".as_ptr(),
]);

