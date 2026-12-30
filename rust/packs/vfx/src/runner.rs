// ---- Edge Runner -----------------------------------------------------------------------
// Light running round the layer's outlines -- every letter's, every hole's
// -- as a few streaks that chase each other along them, fading toward their
// tails. Runners is how many go round each outline, Length how much of it
// each covers; Position says where they are (key it), Speed sends them round
// by themselves, a share of the outline a second. Stagger Outlines starts
// each outline's runners somewhere else. Width and Glow shape the light, Core
// Heat whitens its middle. The outlines are where the layer's cover crosses
// Edge At; the very small ones are skipped.
use super::*;

const ER_RUNNERS: usize = 0;
const ER_LENGTH: usize = 1;
const ER_POSITION: usize = 2;
const ER_SPEED: usize = 3;
const ER_STAGGER: usize = 4;
const ER_WIDTH: usize = 5;
const ER_TAPER: usize = 6;
const ER_COLOUR: usize = 7;
const ER_GLOW_RADIUS: usize = 11;
const ER_GLOW: usize = 12;
const ER_HEAT: usize = 13;
const ER_THRESHOLD: usize = 14;
const ER_SMALLEST: usize = 15;
const ER_COMPOSITE: usize = 16;
fn runner_still(v: &[f32]) -> bool {
    whole(v, ER_RUNNERS, 3) <= 0
        || !(value(v, ER_LENGTH, 15.0) > 0.0)
        || (!(value(v, ER_WIDTH, 3.0) > 0.0) && !(value(v, ER_GLOW_RADIUS, 10.0) > 0.0 && value(v, ER_GLOW, 60.0) > 0.0))
}
pub(crate) unsafe extern "C" fn runner_inert(v: *const f32, n: i32) -> i32 {
    i32::from(runner_still(values(v, n)))
}
pub(crate) unsafe extern "C" fn runner_varies(v: *const f32, n: i32) -> i32 {
    i32::from(value(values(v, n), ER_SPEED, 25.0).abs() > 1e-6)
}
pub(crate) unsafe extern "C" fn runner_reach(v: *const f32, n: i32, _scale: f64) -> f64 {
    let v = values(v, n);
    let width = clamp(f64::from(value(v, ER_WIDTH, 3.0)), 0.0, 200.0);
    let glow = if value(v, ER_GLOW, 60.0) > 0.0 { clamp(f64::from(value(v, ER_GLOW_RADIUS, 10.0)), 0.0, 500.0) } else { 0.0 };
    ((width / 2.0 + glow + 2.0) / 8.0).ceil() * 8.0
}
/// The outlines where a picture's cover crosses `edge`: closed loops through
/// the crossings between pixels' middles, with what is inside on their right
/// (y down), found in the same order every time.
fn runner_outlines(rows: &Pixels, width: i32, height: i32, edge: f32, context: &Context) -> Vec<Vec<Point>> {
    // A sample at every pixel's middle and a ring of nothing round them all,
    // so that every outline closes.
    let gw = width + 2;
    let gh = height + 2;
    let cover = |i: i32, j: i32| -> f32 {
        let x = i - 1;
        let y = j - 1;
        if x < 0 || y < 0 || x >= width || y >= height {
            return 0.0;
        }
        // SAFETY: pixel (x, y) of the picture, only read.
        let a = unsafe { *rows.row_ptr(y).add(x as usize * 4 + 3) };
        if a > 0.0 {
            a
        } else {
            0.0
        }
    };
    // The edges between samples: across from (i, j) to (i + 1, j) and down
    // from (i, j) to (i, j + 1). Each piece of outline runs from one crossed
    // edge to another.
    let across = |i: i32, j: i32| 2 * (j * gw + i);
    let down = |i: i32, j: i32| 2 * (j * gw + i) + 1;
    let mut pieces: Vec<Vec<(i32, i32)>> = vec![Vec::new(); (gh - 1) as usize];
    {
        let slots = Slots::new(&mut pieces);
        for_rows(context, gh - 1, #[inline(always)] |begin, end| {
            for j in begin..end {
                // SAFETY: row j's list is this worker's alone.
                let out = unsafe { slots.at(j as usize) };
                for i in 0..gw - 1 {
                    let tl = cover(i, j);
                    let tr = cover(i + 1, j);
                    let br = cover(i + 1, j + 1);
                    let bl = cover(i, j + 1);
                    let kind = (if tl >= edge { 8 } else { 0 })
                        | (if tr >= edge { 4 } else { 0 })
                        | (if br >= edge { 2 } else { 0 })
                        | (if bl >= edge { 1 } else { 0 });
                    if kind == 0 || kind == 15 {
                        continue;
                    }
                    let t = across(i, j);
                    let b = across(i, j + 1);
                    let l = down(i, j);
                    let r = down(i + 1, j);
                    let middle = tl + tr + br + bl >= 4.0 * edge;
                    match kind {
                        1 => out.push((l, b)),
                        2 => out.push((b, r)),
                        3 => out.push((l, r)),
                        4 => out.push((r, t)),
                        5 => {
                            if middle {
                                out.push((l, t));
                                out.push((r, b));
                            } else {
                                out.push((r, t));
                                out.push((l, b));
                            }
                        }
                        6 => out.push((b, t)),
                        7 => out.push((l, t)),
                        8 => out.push((t, l)),
                        9 => out.push((t, b)),
                        10 => {
                            if middle {
                                out.push((t, r));
                                out.push((b, l));
                            } else {
                                out.push((t, l));
                                out.push((b, r));
                            }
                        }
                        11 => out.push((t, r)),
                        12 => out.push((r, l)),
                        13 => out.push((r, b)),
                        14 => out.push((b, l)),
                        _ => {}
                    }
                }
            }
        });
    }
    let mut links: Vec<(i32, i32)> = Vec::new();
    for row_pieces in &pieces {
        links.extend_from_slice(row_pieces);
    }
    links.sort();
    // Where an edge is crossed: between its two samples, as far along as the
    // edge's cover lies between theirs; in the buffer's pixels.
    let crossing = |id: i32| -> Point {
        let cell = id / 2;
        let i = cell % gw;
        let j = cell / gw;
        let is_across = (id & 1) == 0;
        let a = cover(i, j);
        let b = if is_across { cover(i + 1, j) } else { cover(i, j + 1) };
        let t = if a == b { 0.5 } else { clamp(f64::from(edge - a) / f64::from(b - a), 0.0, 1.0) };
        if is_across {
            Point { x: f64::from(i) + t - 0.5, y: f64::from(j) - 0.5 }
        } else {
            Point { x: f64::from(i) - 0.5, y: f64::from(j) + t - 0.5 }
        }
    };
    let mut loops: Vec<Vec<Point>> = Vec::new();
    let mut used = vec![false; links.len()];
    for first in 0..links.len() {
        if used[first] {
            continue;
        }
        let mut one: Vec<Point> = Vec::new();
        let mut at = first;
        for _guard in 0..=links.len() {
            used[at] = true;
            one.push(crossing(links[at].0));
            let to = links[at].1;
            let found = links.partition_point(|link| link.0 < to);
            if found == links.len() || links[found].0 != to {
                break;
            }
            at = found;
            if used[at] {
                break;
            }
        }
        if one.len() >= 3 {
            loops.push(one);
        }
    }
    loops
}
/// The same outline in fewer, longer pieces: points lying within `tolerance`
/// of the line between the points kept either side of them are dropped
/// (Douglas-Peucker), so a straight edge becomes one piece and a curve a few
/// pixels a piece. Taken a few hundred points at a time, so that no outline
/// costs more than a few hundred looks a point however it winds.
fn runner_simplified(one: &[Point], tolerance: f64) -> Vec<Point> {
    let m = one.len();
    let chunk = 256usize;
    if m < 4 {
        return one.to_vec();
    }
    let mut keep = vec![false; m];
    let limit = tolerance * tolerance;
    let mut stack: Vec<(usize, usize)> = Vec::new();
    let mut from = 0usize;
    while from < m {
        keep[from] = true;
        // Index m is the first point again: the last run closes the outline.
        stack.push((from, min(m, from + chunk)));
        while let Some(run) = stack.pop() {
            let (a, b) = run;
            if b <= a + 1 {
                continue;
            }
            let pa = one[a];
            let pb = one[b % m];
            let dx = pb.x - pa.x;
            let dy = pb.y - pa.y;
            let length_squared = dx * dx + dy * dy;
            let mut worst = a;
            let mut furthest = limit;
            for k in a + 1..b {
                let t = if length_squared > 1e-12 {
                    clamp(((one[k].x - pa.x) * dx + (one[k].y - pa.y) * dy) / length_squared, 0.0, 1.0)
                } else {
                    0.0
                };
                let ex = one[k].x - (pa.x + dx * t);
                let ey = one[k].y - (pa.y + dy * t);
                let off = ex * ex + ey * ey;
                if off > furthest {
                    furthest = off;
                    worst = k;
                }
            }
            if worst != a {
                keep[worst] = true;
                stack.push((a, worst));
                stack.push((worst, b));
            }
        }
        from += chunk;
    }
    let mut kept: Vec<Point> = Vec::new();
    for k in 0..m {
        if keep[k] {
            kept.push(one[k]);
        }
    }
    kept
}
/// One straight piece of a runner, its ends' places along it (0 at the tail,
/// 1 at the head) and the rows and columns it can light.
#[derive(Clone, Copy)]
struct RunnerPiece {
    ax: f64,
    ay: f64,
    bx: f64,
    by: f64,
    ua: f64,
    ub: f64,
    x0: i32,
    y0: i32,
    x1: i32,
    y1: i32,
}
pub(crate) unsafe extern "C" fn runner_process(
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
    if width <= 0 || height <= 0 || runner_still(v) {
        return 0;
    }
    let scale = scale_of(&context);
    let runners = clamp(whole(v, ER_RUNNERS, 3), 0, 64);
    let length = clamp(f64::from(value(v, ER_LENGTH, 15.0)), 0.0, 100.0) / 100.0;
    let offset = f64::from(value(v, ER_POSITION, 0.0)) / 100.0 + f64::from(value(v, ER_SPEED, 25.0)) / 100.0 * context.seconds;
    let stagger = clamp(f64::from(value(v, ER_STAGGER, 0.0)), 0.0, 100.0) / 100.0;
    let line_width = clamp(f64::from(value(v, ER_WIDTH, 3.0)), 0.0, 200.0) * scale;
    let half = line_width / 2.0;
    let taper = clamp(f64::from(value(v, ER_TAPER, 100.0)), 0.0, 100.0) / 100.0;
    let colour = colour_at(v, ER_COLOUR, Colour { r: 0.35, g: 0.85, b: 1.0, a: 1.0 });
    let glow_radius = clamp(f64::from(value(v, ER_GLOW_RADIUS, 10.0)), 0.0, 500.0) * scale;
    let glow = clamp(f64::from(value(v, ER_GLOW, 60.0)), 0.0, 200.0) / 100.0;
    let heat = (clamp(f64::from(value(v, ER_HEAT, 50.0)), 0.0, 100.0) / 100.0) as f32;
    let edge = (clamp(f64::from(value(v, ER_THRESHOLD, 50.0)), 1.0, 99.0) / 100.0) as f32;
    let smallest = max(0.0, f64::from(value(v, ER_SMALLEST, 12.0))) * scale;
    let composite = clamp(whole(v, ER_COMPOSITE, 0), 0, 2);
    let area = box_of(&context, width, height);
    let rows = Pixels::new(pixels, stride);
    // The runners along each outline, as straight pieces.
    let loops = runner_outlines(&rows, width, height, edge, &context);
    let reach = half + 1.0 + (if glow > 0.0 { glow_radius } else { 0.0 });
    let reach_squared = reach * reach;
    let mut pieces: Vec<RunnerPiece> = Vec::new();
    for traced in &loops {
        // A quarter of a pixel, the most curves are allowed to stray when drawn as
        // straight pieces; the traced outline wavers about a tenth by itself.
        let one = runner_simplified(traced, 0.25);
        let m = one.len();
        let mut along = vec![0.0f64; m + 1];
        for k in 0..m {
            let a = one[k];
            let b = one[(k + 1) % m];
            along[k + 1] = along[k] + (b.x - a.x).hypot(b.y - a.y);
        }
        let total = along[m];
        if !(total > 0.0) || total < smallest {
            continue;
        }
        // Where on the outline its runners set out from: its first point, or
        // with Stagger somewhere else, the same for the same outline.
        let key = scramble(
            (trunc_f64_i32(((one[0].x - area.x) / scale).floor()) as u32).wrapping_mul(73856093)
                ^ (trunc_f64_i32(((one[0].y - area.y) / scale).floor()) as u32).wrapping_mul(19349663),
        );
        let shift = stagger * f64::from(hashed(key, 3, 5));
        let span = min(1.0, length) * total;
        // The pieces of the outline between s0 and s1 along it, each end's place
        // along its runner reckoned from `tail`.
        let mut lay = |s0: f64, s1: f64, tail: f64| {
            if !(s1 > s0) {
                return;
            }
            let mut k = along.partition_point(|&a| a <= s0);
            k = if k == 0 { 0 } else { k - 1 };
            while k < m && along[k] < s1 {
                let from = max(s0, along[k]);
                let to = min(s1, along[k + 1]);
                if to > from {
                    let a = one[k];
                    let b = one[(k + 1) % m];
                    let piece = along[k + 1] - along[k];
                    let ta = (from - along[k]) / piece;
                    let tb = (to - along[k]) / piece;
                    let mut r = RunnerPiece {
                        ax: a.x + (b.x - a.x) * ta,
                        ay: a.y + (b.y - a.y) * ta,
                        bx: a.x + (b.x - a.x) * tb,
                        by: a.y + (b.y - a.y) * tb,
                        ua: (from - tail) / span,
                        ub: (to - tail) / span,
                        x0: 0,
                        y0: 0,
                        x1: 0,
                        y1: 0,
                    };
                    r.x0 = trunc_f64_i32((min(r.ax, r.bx) - reach).floor());
                    r.x1 = trunc_f64_i32((max(r.ax, r.bx) + reach).ceil());
                    r.y0 = trunc_f64_i32((min(r.ay, r.by) - reach).floor());
                    r.y1 = trunc_f64_i32((max(r.ay, r.by) + reach).ceil());
                    if r.x1 >= 0 && r.y1 >= 0 && r.x0 < width && r.y0 < height {
                        pieces.push(r);
                    }
                }
                k += 1;
            }
        };
        for r in 0..runners {
            let mut start = offset + shift + f64::from(r) / f64::from(runners);
            start = (start - start.floor()) * total;
            // Once round at most: in two runs where it passes where the outline closes.
            if start + span <= total {
                lay(start, start + span, start);
            } else {
                lay(start, total, start);
                lay(0.0, start + span - total, start - total);
            }
        }
    }
    // Each worker lights its own rows: the brightest any piece gives a pixel,
    // its core and its glow apart; then the light laid with the layer.
    let hot = [colour.r + (1.0 - colour.r) * heat, colour.g + (1.0 - colour.g) * heat, colour.b + (1.0 - colour.b) * heat];
    let (wu, hu) = (width as usize, height as usize);
    let mut planes = Scratch::new(wu * hu * 2);
    let cores = Shared32(planes.as_mut_ptr());
    let glows = Shared32(cores.at(wu * hu));
    let pieces = &pieces;
    for_rows(&context, height, #[inline(always)] |begin, end| {
        // SAFETY: the planes' rows from begin to end are this worker's alone.
        unsafe {
            std::slice::from_raw_parts_mut(cores.at(begin as usize * wu), (end - begin) as usize * wu).fill(0.0);
            std::slice::from_raw_parts_mut(glows.at(begin as usize * wu), (end - begin) as usize * wu).fill(0.0);
        }
        for p in pieces {
            if p.y1 < begin || p.y0 >= end {
                continue;
            }
            let dx = p.bx - p.ax;
            let dy = p.by - p.ay;
            let length_squared = dx * dx + dy * dy;
            let piece_length = length_squared.sqrt();
            for y in max(p.y0, begin)..=min(p.y1, end - 1) {
                // SAFETY: row y of the planes is this worker's alone.
                let core_row = unsafe { std::slice::from_raw_parts_mut(cores.at(y as usize * wu), wu) };
                let glow_row = unsafe { std::slice::from_raw_parts_mut(glows.at(y as usize * wu), wu) };
                let py = f64::from(y) + 0.5;
                // Where the row crosses the round-ended band within reach of the
                // piece: its ends' discs and the strip between them.
                let mut left = 1e300f64;
                let mut right = -1e300f64;
                let mut disc = |cx: f64, cy: f64| {
                    let room = reach_squared - (py - cy) * (py - cy);
                    if room >= 0.0 {
                        let w = room.sqrt();
                        left = min(left, cx - w);
                        right = max(right, cx + w);
                    }
                };
                disc(p.ax, p.ay);
                disc(p.bx, p.by);
                if piece_length > 1e-6 {
                    let ux = dx / piece_length;
                    let uy = dy / piece_length;
                    let oy = py - p.ay;
                    let mut lo = -1e300f64;
                    let mut hi = 1e300f64;
                    // from <= c0 + c1 * (x - ax) <= to, as a run of x - ax.
                    let mut within = |c0: f64, c1: f64, from: f64, to: f64| {
                        if c1.abs() < 1e-12 {
                            if c0 < from || c0 > to {
                                lo = 1e300;
                                hi = -1e300;
                            }
                            return;
                        }
                        let a = (from - c0) / c1;
                        let b = (to - c0) / c1;
                        lo = max(lo, min(a, b));
                        hi = min(hi, max(a, b));
                    };
                    within(-oy * ux, uy, -reach, reach);
                    within(oy * uy, ux, 0.0, piece_length);
                    if lo <= hi {
                        left = min(left, p.ax + lo);
                        right = max(right, p.ax + hi);
                    }
                }
                if !(left <= right) {
                    continue;
                }
                let first = max(max(p.x0, 0), trunc_f64_i32(clamp(left - 0.5, -1.0, f64::from(width)).ceil()));
                let last = min(min(p.x1, width - 1), trunc_f64_i32(clamp(right - 0.5, -1.0, f64::from(width)).floor()));
                for x in first..=last {
                    let px = f64::from(x) + 0.5;
                    let t = if length_squared > 1e-12 { clamp(((px - p.ax) * dx + (py - p.ay) * dy) / length_squared, 0.0, 1.0) } else { 0.0 };
                    let ex = px - (p.ax + dx * t);
                    let ey = py - (p.ay + dy * t);
                    let squared = ex * ex + ey * ey;
                    if squared > reach_squared {
                        continue;
                    }
                    let d = squared.sqrt();
                    let strength = 1.0 - taper * (1.0 - (p.ua + (p.ub - p.ua) * t));
                    if line_width > 0.0 {
                        let core = clamp(half + 0.5 - d, 0.0, 1.0) * min(1.0, line_width) * strength;
                        core_row[x as usize] = max(core_row[x as usize], core as f32);
                    }
                    if glow > 0.0 && glow_radius > 0.0 && d < glow_radius {
                        let fall = 1.0 - d / glow_radius;
                        glow_row[x as usize] = max(glow_row[x as usize], (min(1.0, glow * fall * fall) * strength) as f32);
                    }
                }
            }
        }
        for y in begin..end {
            // SAFETY: row y of the picture and of the planes, this worker's alone.
            let line = unsafe { rows.floats(y, wu * 4) };
            let core_row = unsafe { std::slice::from_raw_parts(cores.at(y as usize * wu) as *const f32, wu) };
            let glow_row = unsafe { std::slice::from_raw_parts(glows.at(y as usize * wu) as *const f32, wu) };
            for x in 0..wu {
                let o = &mut line[x * 4..x * 4 + 4];
                let c = core_row[x] * colour.a;
                let g = glow_row[x] * colour.a * (1.0 - core_row[x]);
                let light = [hot[0] * c + colour.r * g, hot[1] * c + colour.g * g, hot[2] * c + colour.b * g, c + g];
                if composite == 2 {
                    for k in 0..4 {
                        o[k] = light[k];
                    }
                } else if composite == 1 {
                    let under = 1.0 - o[3];
                    for k in 0..4 {
                        o[k] += light[k] * under;
                    }
                } else {
                    let keep = 1.0 - light[3];
                    for k in 0..4 {
                        o[k] = light[k] + o[k] * keep;
                    }
                }
            }
        }
    });
    0
}
pub(crate) static RUNNER_PARAMETERS: Shared<[Parameter; 14]> = Shared([
    number(c"runners", c"Runners", 0.0, 64.0, 3.0, 1.0, None, None),
    number(c"length", c"Length", 0.0, 100.0, 15.0, 0.5, Some(c" %"), None),
    number(c"position", c"Position", -100000.0, 100000.0, 0.0, 0.5, Some(c" %"), None),
    number(c"speed", c"Speed", -1000.0, 1000.0, 25.0, 0.5, Some(c" %/s"), None),
    number(c"stagger", c"Stagger Outlines", 0.0, 100.0, 0.0, 1.0, Some(c" %"), None),
    number(c"width", c"Width", 0.0, 200.0, 3.0, 0.5, Some(c" px"), None),
    number(c"taper", c"Fade Tail", 0.0, 100.0, 100.0, 1.0, Some(c" %"), None),
    color(c"color", c"Color", 0.35, 0.85, 1.0, 1.0),
    number(c"glowRadius", c"Glow Radius", 0.0, 500.0, 10.0, 0.5, Some(c" px"), None),
    number(c"glow", c"Glow", 0.0, 200.0, 60.0, 1.0, Some(c" %"), None),
    number(c"heat", c"Core Heat", 0.0, 100.0, 50.0, 1.0, Some(c" %"), None),
    number(c"threshold", c"Edge At", 1.0, 99.0, 50.0, 1.0, Some(c" %"), None),
    number(c"smallest", c"Skip Outlines Under", 0.0, 100000.0, 12.0, 1.0, Some(c" px"), None),
    choice(c"composite", c"Composite", c"Over the Layer\nBehind the Layer\nRunners Only", 3, 0),
]);

pub(crate) static RUNNER_HELP: Shared<[*const c_char; 14]> = Shared([
    c"How many runners go round each outline".as_ptr(),
    c"How much of its outline each runner covers".as_ptr(),
    c"Where the runners are along the outlines: 100 is once round".as_ptr(),
    c"How fast the runners go round by themselves, a share of the outline a second (0 holds them at Position)".as_ptr(),
    c"Start each outline's runners somewhere else".as_ptr(),
    c"How thick the runners are".as_ptr(),
    c"How much the runners fade toward their tails".as_ptr(),
    c"The runners' colour".as_ptr(),
    c"How far the runners' glow reaches".as_ptr(),
    c"How bright the glow is".as_ptr(),
    c"How white the middle of the runners burns".as_ptr(),
    c"Where the outlines lie: the layer's cover they follow".as_ptr(),
    c"Leave out outlines shorter than this, such as specks".as_ptr(),
    c"The runners over the layer, behind it, or alone".as_ptr(),
]);

