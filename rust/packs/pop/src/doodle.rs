// ---- Doodle Fill ----------------------------------------------------------------------
// The layer's shape coloured in with a marker, back and forth: strokes at
// Angle, Spacing apart, each running from edge to edge of the shape and turning
// back, the turns rounded and wiggled afresh Boil Rate times a second.
use super::*;
use wavy_sdk::{angle, toggle};
use std::sync::Mutex;
use wavy_sdk::trunc_f64_i32;

extern "C" {
    fn hypot(x: f64, y: f64) -> f64;
}
fn hypot_c(x: f64, y: f64) -> f64 {
    // SAFETY: a pure function of two numbers.
    unsafe { hypot(x, y) }
}
const DF_ANGLE: usize = 4;
const DF_WIDTH: usize = 5;
const DF_SPACING: usize = 6;
const DF_ROUNDNESS: usize = 7;
const DF_WIGGLE: usize = 8;
const DF_BOIL: usize = 9;
const DF_OVERSHOOT: usize = 10;
const DF_START: usize = 11;
const DF_END: usize = 12;
const DF_CLIP: usize = 13;
const DF_COMPOSITE: usize = 14;
const DF_SEED: usize = 15;
const DF_OVER: i32 = 1;
const DF_REVEAL: i32 = 2;
fn doodle_composite(v: &[f32]) -> i32 {
    clamp(whole(v, DF_COMPOSITE, 0), 0, 2)
}
pub(crate) unsafe extern "C" fn doodle_inert(v: *const f32, n: i32) -> i32 {
    let v = values(v, n);
    if doodle_composite(v) != DF_OVER {
        return 0;
    }
    i32::from(
        clamp(value(v, 3, 1.0), 0.0, 1.0) <= 0.0
            || value(v, DF_WIDTH, 4.0) <= 0.0
            || value(v, DF_END, 100.0) <= value(v, DF_START, 0.0),
    )
}
pub(crate) unsafe extern "C" fn doodle_varies(v: *const f32, n: i32) -> i32 {
    let v = values(v, n);
    i32::from(value(v, DF_WIGGLE, 3.0) > 0.0 && value(v, DF_BOIL, 8.0) > 0.0)
}
/// Strokes kept inside the layer, or revealing it, never leave it; otherwise
/// they reach past its edge.
pub(crate) unsafe extern "C" fn doodle_reach(v: *const f32, n: i32, _scale: f64) -> f64 {
    let v = values(v, n);
    if value(v, DF_CLIP, 1.0) >= 0.5 || doodle_composite(v) == DF_REVEAL {
        return 0.0;
    }
    let out = clamp(f64::from(value(v, DF_OVERSHOOT, 0.0)), 0.0, 200.0)
        + clamp(f64::from(value(v, DF_WIGGLE, 3.0)), 0.0, 200.0)
        + clamp(f64::from(value(v, DF_WIDTH, 4.0)), 0.0, 200.0) / 2.0
        + f64::from(clamp(divided(v, DF_ROUNDNESS, 50.0, 100.0), 0.0, 1.0)) * clamp(f64::from(value(v, DF_SPACING, 8.0)), 2.0, 500.0)
        + 2.0;
    (out / 8.0).ceil() * 8.0
}
#[derive(Clone, Copy)]
struct Point {
    x: f64,
    y: f64,
}
#[derive(Clone, Copy)]
struct Piece {
    a: Point,
    b: Point,
}
pub(crate) unsafe extern "C" fn doodle_process(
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
    let place = raster_place(&context, width, height);
    let area = box_of(&context, width, height);
    let scale = scale_of(&context);
    let ink = colour_at(v, 0, Colour { r: 0.95, g: 0.25, b: 0.45, a: 1.0 });
    let turn = f64::from(value(v, DF_ANGLE, 45.0)) * PI / 180.0;
    let (cu, su) = (turn.cos(), turn.sin());
    let radius = clamp(f64::from(value(v, DF_WIDTH, 4.0)), 0.0, 200.0) * scale / 2.0;
    let spacing = clamp(f64::from(value(v, DF_SPACING, 8.0)), 2.0, 500.0) * scale;
    let roundness = f64::from(clamp(divided(v, DF_ROUNDNESS, 50.0, 100.0), 0.0, 1.0));
    let wiggle = clamp(f64::from(value(v, DF_WIGGLE, 3.0)), 0.0, 200.0) * scale;
    let boil = clamp(f64::from(value(v, DF_BOIL, 8.0)), 0.0, 60.0);
    let overshoot = clamp(f64::from(value(v, DF_OVERSHOOT, 0.0)), -100.0, 200.0) * scale;
    let draw_start = f64::from(clamp(divided(v, DF_START, 0.0, 100.0), 0.0, 1.0));
    let draw_end = f64::from(clamp(divided(v, DF_END, 100.0, 100.0), 0.0, 1.0));
    let clip = value(v, DF_CLIP, 1.0) >= 0.5;
    let composite = doodle_composite(v);
    let seed = max(0, whole(v, DF_SEED, 1)) as u32;
    // The strokes' own axes about the layer's middle: along them (u) and
    // across them (w), in raster pixels.
    let cx = f64::from(area.x) + f64::from(area.w) / 2.0;
    let cy = f64::from(area.y) + f64::from(area.h) / 2.0;
    // The bands across, one Spacing wide each, that the raster reaches.
    let (mut lowest, mut highest) = (1e300f64, -1e300f64);
    for x in [f64::from(place.x), f64::from(place.x) + f64::from(width)] {
        for y in [f64::from(place.y), f64::from(place.y) + f64::from(height)] {
            let w = -(x - cx) * su + (y - cy) * cu;
            lowest = min(lowest, w);
            highest = max(highest, w);
        }
    }
    let first = (lowest / spacing).floor() as i64;
    let last = (highest / spacing).floor() as i64;
    let bands = last.wrapping_sub(first).wrapping_add(1);
    if bands <= 0 || bands > (1i64 << 20) {
        return 0;
    }
    // How far along each band the shape reaches: where the layer is at least
    // half there.
    const NONE_YET: f32 = 3.0e38;
    let count = bands as usize;
    let merged = Mutex::new((vec![NONE_YET; count], vec![-NONE_YET; count]));
    let rows = Pixels::new(pixels, stride);
    let line = width as usize;
    for_rows(&context, height, #[inline(always)] |begin, stop| {
        let mut own_lo = vec![NONE_YET; count];
        let mut own_hi = vec![-NONE_YET; count];
        let mut any = false;
        for y in begin..stop {
            // SAFETY: row y of the layer, this worker's alone.
            let o = unsafe { rows.floats(y, line * 4) };
            let py = f64::from(place.y + y) + 0.5 - cy;
            for (x, o) in o.chunks_exact(4).enumerate() {
                if o[3] >= 0.5 {
                    let px = f64::from(place.x + x as i32) + 0.5 - cx;
                    let (u, w) = (px * cu + py * su, -px * su + py * cu);
                    let band = clamp(((w / spacing).floor() as i64).wrapping_sub(first), 0, bands - 1) as usize;
                    own_lo[band] = min(own_lo[band], u as f32);
                    own_hi[band] = max(own_hi[band], u as f32);
                    any = true;
                }
            }
        }
        if !any {
            return;
        }
        let mut both = merged.lock().unwrap_or_else(|e| e.into_inner());
        for b in 0..count {
            both.0[b] = min(both.0[b], own_lo[b]);
            both.1[b] = max(both.1[b], own_hi[b]);
        }
    });
    let (lo, hi) = merged.into_inner().unwrap_or_else(|e| e.into_inner());
    // The turns: on alternate sides of the shape band after band, past its edge
    // by Overshoot, each moved by Wiggle -- afresh at every boil.
    let rounding = 2.0 * roundness * spacing;
    let lift = rounding / 2.0;
    let boiled: i64 = if boil > 0.0 && wiggle > 0.0 { (context.seconds * boil).floor() as i64 } else { 0 };
    let key = (boiled & 0x7fffffff) as i32;
    let place_at = |u: f64, w: f64| Point { x: cx + u * cu - w * su, y: cy + u * su + w * cu };
    let mut runs: Vec<Vec<Point>> = Vec::new();
    let mut run: Vec<Point> = Vec::new();
    let finish = |run: &mut Vec<Point>, runs: &mut Vec<Vec<Point>>, last_band: i64| {
        if run.len() == 1 {
            // A run one band long: one stroke from side to side of it.
            let b = last_band as usize;
            let w = ((first + last_band) as f64 + 0.5) * spacing;
            *run = vec![place_at(f64::from(lo[b]) - overshoot, w), place_at(f64::from(hi[b]) + overshoot, w)];
        }
        if !run.is_empty() {
            runs.push(std::mem::take(run));
        }
        run.clear();
    };
    for b in 0..bands {
        let at = b as usize;
        if !(lo[at] <= hi[at]) {
            if !run.is_empty() {
                finish(&mut run, &mut runs, b - 1);
            }
            continue;
        }
        let j = first + b;
        let mut u = if j & 1 != 0 { f64::from(hi[at]) + overshoot + lift } else { f64::from(lo[at]) - overshoot - lift };
        let mut w = (j as f64 + 0.5) * spacing;
        if wiggle > 0.0 {
            u += (f64::from(hashed(j as i32, key, seed, 11)) - 0.5) * 2.0 * wiggle;
            w += (f64::from(hashed(j as i32, key, seed, 12)) - 0.5) * wiggle;
        }
        run.push(place_at(u, w));
    }
    if !run.is_empty() {
        finish(&mut run, &mut runs, bands - 1);
    }
    // Each turn rounded: from Roundness times two Spacings back along the
    // stroke coming in to as far along the one going out, curved about the turn.
    let mut lines: Vec<Vec<Point>> = Vec::with_capacity(runs.len());
    for points in &runs {
        let mut path: Vec<Point> = vec![points[0]];
        let mut i = 1;
        while i + 1 < points.len() {
            let (p, c, q) = (points[i - 1], points[i], points[i + 1]);
            let in_length = hypot_c(p.x - c.x, p.y - c.y);
            let out_length = hypot_c(q.x - c.x, q.y - c.y);
            i += 1;
            if rounding <= 0.0 || in_length <= 0.0 || out_length <= 0.0 {
                path.push(c);
                continue;
            }
            let k_in = min(rounding, 0.45 * in_length) / in_length;
            let k_out = min(rounding, 0.45 * out_length) / out_length;
            let a = Point { x: c.x + (p.x - c.x) * k_in, y: c.y + (p.y - c.y) * k_in };
            let b = Point { x: c.x + (q.x - c.x) * k_out, y: c.y + (q.y - c.y) * k_out };
            let size = hypot_c(a.x - c.x, a.y - c.y) + hypot_c(b.x - c.x, b.y - c.y);
            let steps = clamp(trunc_f64_i32(size / 3.0), 2, 24);
            path.push(a);
            for s in 1..=steps {
                let t = f64::from(s) / f64::from(steps);
                let r = 1.0 - t;
                path.push(Point {
                    x: r * r * a.x + 2.0 * r * t * c.x + t * t * b.x,
                    y: r * r * a.y + 2.0 * r * t * c.y + t * t * b.y,
                });
            }
        }
        if points.len() > 1 {
            path.push(points[points.len() - 1]);
        }
        lines.push(path);
    }
    // What of them is drawn: from Start to End of their whole length.
    let mut total = 0.0f64;
    for path in &lines {
        for i in 1..path.len() {
            total += hypot_c(path[i].x - path[i - 1].x, path[i].y - path[i - 1].y);
        }
    }
    let mut pieces: Vec<Piece> = Vec::new();
    let (from, to) = (draw_start * total, draw_end * total);
    let mut along = 0.0f64;
    let (ox, oy) = (f64::from(place.x), f64::from(place.y));
    for path in &lines {
        for i in 1..path.len() {
            let (p, q) = (path[i - 1], path[i]);
            let length = hypot_c(q.x - p.x, q.y - p.y);
            let (s0, s1) = (along, along + length);
            along = s1;
            let (a0, a1) = (max(s0, from), min(s1, to));
            if !(a1 > a0) || length <= 0.0 {
                continue;
            }
            let (t0, t1) = ((a0 - s0) / length, (a1 - s0) / length);
            pieces.push(Piece {
                a: Point { x: p.x + (q.x - p.x) * t0 - ox, y: p.y + (q.y - p.y) * t0 - oy },
                b: Point { x: p.x + (q.x - p.x) * t1 - ox, y: p.y + (q.y - p.y) * t1 - oy },
            });
        }
    }
    // The strokes drawn row by row, each row by the worker that owns it, then
    // laid down as asked. A stroke thinner than a pixel fades rather than
    // thinning further.
    let core = max(radius, 0.5);
    let fade = if radius > 0.0 { min(1.0, 2.0 * radius) } else { 0.0 };
    let outer = core + 1.0;
    let mut kept = Scratch::new(line * height as usize);
    let inked = Shared32(kept.as_mut_ptr());
    for_rows(&context, height, #[inline(always)] |begin, stop| {
        if stop <= begin {
            return;
        }
        // SAFETY: rows begin..stop of the cover, this worker's alone.
        let own = unsafe { std::slice::from_raw_parts_mut(inked.at(begin as usize * line), (stop - begin) as usize * line) };
        own.fill(0.0);
        if fade > 0.0 {
            for piece in &pieces {
                let (ax, ay) = (piece.a.x, piece.a.y);
                let (dx, dy) = (piece.b.x - ax, piece.b.y - ay);
                let span = dx * dx + dy * dy;
                let y0 = max(begin, trunc_f64_i32((min(ay, piece.b.y) - outer).floor()));
                let y1 = min(stop - 1, trunc_f64_i32((max(ay, piece.b.y) + outer).ceil()));
                for y in y0..=y1 {
                    let py = f64::from(y) + 0.5;
                    // The part of the stroke within reach of this row.
                    let (mut t0, mut t1) = (0.0f64, 1.0f64);
                    if dy.abs() > 1e-12 {
                        t0 = (py - outer - ay) / dy;
                        t1 = (py + outer - ay) / dy;
                        if t0 > t1 {
                            std::mem::swap(&mut t0, &mut t1);
                        }
                        t0 = max(t0, 0.0);
                        t1 = min(t1, 1.0);
                        if t0 > t1 {
                            continue;
                        }
                    } else if (py - ay).abs() > outer {
                        continue;
                    }
                    let (xa, xb) = (ax + dx * t0, ax + dx * t1);
                    let x0 = max(0, trunc_f64_i32((min(xa, xb) - outer).floor()));
                    let x1 = min(width - 1, trunc_f64_i32((max(xa, xb) + outer).ceil()));
                    let cover = &mut own[(y - begin) as usize * line..(y - begin + 1) as usize * line];
                    for x in x0..=x1 {
                        let px = f64::from(x) + 0.5;
                        let t = if span > 0.0 { clamp(((px - ax) * dx + (py - ay) * dy) / span, 0.0, 1.0) } else { 0.0 };
                        let (ex, ey) = (px - (ax + dx * t), py - (ay + dy * t));
                        let c = (clamp(core - (ex * ex + ey * ey).sqrt() + 0.5, 0.0, 1.0) * fade) as f32;
                        if c > cover[x as usize] {
                            cover[x as usize] = c;
                        }
                    }
                }
            }
        }
        for y in begin..stop {
            // SAFETY: row y of the layer, this worker's alone.
            let o = unsafe { rows.floats(y, line * 4) };
            let cover = &own[(y - begin) as usize * line..(y - begin + 1) as usize * line];
            for (o, &c) in o.chunks_exact_mut(4).zip(cover) {
                if composite == DF_REVEAL {
                    o[0] *= c;
                    o[1] *= c;
                    o[2] *= c;
                    o[3] *= c;
                    continue;
                }
                let a = c * (if clip { clamp(o[3], 0.0, 1.0) } else { 1.0 }) * ink.a;
                if composite == DF_OVER {
                    if a <= 0.0 {
                        continue;
                    }
                    o[0] = ink.r * a + o[0] * (1.0 - a);
                    o[1] = ink.g * a + o[1] * (1.0 - a);
                    o[2] = ink.b * a + o[2] * (1.0 - a);
                    o[3] = a + o[3] * (1.0 - a);
                } else {
                    o[0] = ink.r * a;
                    o[1] = ink.g * a;
                    o[2] = ink.b * a;
                    o[3] = a;
                }
            }
        }
    });
    0
}

pub(crate) static DOODLE_PARAMETERS: Shared<[Parameter; 13]> = Shared([
    color(c"color", c"Colour", 0.95, 0.25, 0.45, 1.0),
    angle(c"angle", c"Angle", 45.0, None),
    number(c"width", c"Stroke Width", 0.0, 200.0, 4.0, 0.1, Some(c" px"), None),
    number(c"spacing", c"Spacing", 2.0, 500.0, 8.0, 0.5, Some(c" px"), None),
    number(c"roundness", c"Roundness", 0.0, 100.0, 50.0, 1.0, Some(c" %"), None),
    number(c"wiggle", c"Wiggle", 0.0, 200.0, 3.0, 0.1, Some(c" px"), None),
    number(c"boil", c"Boil Rate", 0.0, 60.0, 8.0, 0.5, Some(c" /s"), None),
    number(c"overshoot", c"Overshoot", -100.0, 200.0, 0.0, 0.5, Some(c" px"), None),
    number(c"start", c"Start", 0.0, 100.0, 0.0, 0.5, Some(c" %"), None),
    number(c"end", c"End", 0.0, 100.0, 100.0, 0.5, Some(c" %"), None),
    toggle(c"clip", c"Inside the Layer", true, None),
    choice(c"composite", c"Composite", c"Doodle Only\nOver the Layer\nReveal the Layer", 3, 0),
    number(c"seed", c"Seed", 0.0, 10000.0, 1.0, 1.0, None, None),
]);
pub(crate) static DOODLE_HELP: Shared<[*const c_char; 13]> = Shared([
    c"The marker's colour; its opacity is the strokes' opacity".as_ptr(),
    c"Which way the strokes run: 0 is across, 90 up and down".as_ptr(),
    c"How thick each stroke is".as_ptr(),
    c"How far apart the strokes are".as_ptr(),
    c"How round the turns at the ends of the strokes are: 0 is a sharp zig-zag".as_ptr(),
    c"How far each turn strays from its place, as a hand does".as_ptr(),
    c"How many times a second the wiggle is drawn afresh, the way hand-drawn animation boils; 0 holds it still".as_ptr(),
    c"How far the turns reach past the shape's edge; below 0 they stop short of it".as_ptr(),
    c"Where along the strokes' whole length the drawing begins".as_ptr(),
    c"Where it ends: key it from 0 to 100 to draw the doodle on".as_ptr(),
    c"Keep the strokes inside the layer's shape; off, they reach past its edge as a hand's would".as_ptr(),
    c"Doodle Only: the strokes alone. Over the Layer: the strokes on the layer. Reveal the Layer: the layer shown only where the strokes have been".as_ptr(),
    c"Another number, another doodle".as_ptr(),
]);
