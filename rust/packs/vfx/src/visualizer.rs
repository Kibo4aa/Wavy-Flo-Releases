// ---- Audio Visualizer -------------------------------------------------------------------
// The Main's sound drawn as bars, a line or stacks of dots, along a line or
// round a circle. The marks are worked out from the values and the sound
// alone; the glow is blurred at a fraction of the size where it is wide.
use super::*;
use wavy_sdk::{angle, toggle, point, group, group_end, layer};

const AV_SOURCE: usize = 0;
const AV_LAYER: usize = 1;
const AV_SHOW: usize = 2;
const AV_LOW: usize = 3;
const AV_HIGH: usize = 4;
const AV_RANGE: usize = 5;
const AV_TILT: usize = 6;
const AV_FALL: usize = 7;
const AV_SPAN: usize = 8;
const AV_LAYOUT: usize = 9;
const AV_START: usize = 10;
const AV_END: usize = 12;
const AV_CENTRE: usize = 14;
const AV_RADIUS: usize = 16;
const AV_TURN: usize = 17;
const AV_STYLE: usize = 18;
const AV_BANDS: usize = 19;
const AV_HEIGHT: usize = 20;
const AV_THICKNESS: usize = 21;
const AV_MINIMUM: usize = 22;
const AV_SIDE: usize = 23;
const AV_MIRROR: usize = 24;
const AV_ROUND: usize = 25;
const AV_LOW_COLOUR: usize = 26;
const AV_HIGH_COLOUR: usize = 30;
const AV_GLOW_RADIUS: usize = 34;
const AV_GLOW: usize = 35;
const AV_ALONE: usize = 36;

/// One mark: a bar (square ends, along `u`) or a capsule from a to b, its box.
#[derive(Clone, Copy)]
struct Mark {
    a: Point,
    b: Point,
    ux: f64,
    uy: f64,
    half: f64,
    square: bool,
    tone: f32,
    x0: f64,
    y0: f64,
    x1: f64,
    y1: f64,
}
fn make_mark(a: Point, b: Point, ux: f64, uy: f64, half: f64, square: bool, tone: f32) -> Mark {
    let pad = half + 1.5;
    Mark {
        a,
        b,
        ux,
        uy,
        half,
        square,
        tone,
        x0: min(a.x, b.x) - pad,
        y0: min(a.y, b.y) - pad,
        x1: max(a.x, b.x) + pad,
        y1: max(a.y, b.y) + pad,
    }
}
/// How much of the pixel centred on (x, y) the mark covers, with a soft edge.
#[inline(always)]
fn mark_cover(m: &Mark, x: f64, y: f64) -> f32 {
    if m.square {
        let (cx, cy) = ((m.a.x + m.b.x) * 0.5, (m.a.y + m.b.y) * 0.5);
        let length = (m.b.x - m.a.x).hypot(m.b.y - m.a.y) * 0.5;
        let (rx, ry) = (x - cx, y - cy);
        let along = (rx * m.ux + ry * m.uy).abs() - length;
        let across = (ry * m.ux - rx * m.uy).abs() - m.half;
        let d = if along > 0.0 && across > 0.0 { along.hypot(across) } else { max(along, across) };
        return clamp(0.5 - d, 0.0, 1.0) as f32;
    }
    let (dx, dy) = (m.b.x - m.a.x, m.b.y - m.a.y);
    let l2 = dx * dx + dy * dy;
    let t = if l2 > 1e-12 { clamp(((x - m.a.x) * dx + (y - m.a.y) * dy) / l2, 0.0, 1.0) } else { 0.0 };
    let (ex, ey) = (x - (m.a.x + dx * t), y - (m.a.y + dy * t));
    clamp(m.half + 0.5 - (ex * ex + ey * ey).sqrt(), 0.0, 1.0) as f32
}
/// A line through `points` bent smoothly through every one of them, and the
/// tone at each point of it.
fn smooth_line(points: &[Point], tones: &[f32], closed: bool) -> (Vec<Point>, Vec<f32>) {
    let count = points.len() as i32;
    let mut out: Vec<Point> = Vec::new();
    let mut out_tones: Vec<f32> = Vec::new();
    if count < 3 {
        out = points.to_vec();
        out_tones = tones.to_vec();
        if closed && count > 1 {
            out.push(points[0]);
            out_tones.push(tones[0]);
        }
        return (out, out_tones);
    }
    const STEPS: i32 = 4;
    let pick = |i: i32| -> usize {
        if closed {
            ((i % count + count) % count) as usize
        } else {
            clamp(i, 0, count - 1) as usize
        }
    };
    let pieces = if closed { count } else { count - 1 };
    for i in 0..pieces {
        let (p0, p1, p2, p3) = (points[pick(i - 1)], points[pick(i)], points[pick(i + 1)], points[pick(i + 2)]);
        for s in 0..STEPS {
            let t = f64::from(s) / f64::from(STEPS);
            let t2 = t * t;
            let t3 = t2 * t;
            let curve = |a: f64, b: f64, c: f64, d: f64| {
                0.5 * (2.0 * b + (c - a) * t + (2.0 * a - 5.0 * b + 4.0 * c - d) * t2 + (3.0 * b - a - 3.0 * c + d) * t3)
            };
            out.push(Point { x: curve(p0.x, p1.x, p2.x, p3.x), y: curve(p0.y, p1.y, p2.y, p3.y) });
            out_tones.push(tones[pick(i)] + (tones[pick(i + 1)] - tones[pick(i)]) * t as f32);
        }
    }
    if closed {
        let (first, tone) = (out[0], out_tones[0]);
        out.push(first);
        out_tones.push(tone);
    } else {
        out.push(points[points.len() - 1]);
        out_tones.push(tones[tones.len() - 1]);
    }
    (out, out_tones)
}
/// What the host hears: each band's loudness or the sound's shape.
unsafe fn visualizer_levels(v: &[f32], context: &Context, raw: *const Context, count: i32, wave: bool) -> Vec<f32> {
    let mut levels = vec![0.0f32; count as usize];
    let Some(sound) = context.sound else { return levels };
    let one = whole(v, AV_SOURCE, 0) == 1;
    let layer = if one { whole(v, AV_LAYER, -1) } else { -1 };
    if one && layer < 0 {
        return levels; // none picked: nothing to hear
    }
    let request = SoundRequest {
        struct_size: std::mem::size_of::<SoundRequest>() as u32,
        kind: if wave { WFX_SOUND_WAVE } else { WFX_SOUND_SPECTRUM },
        layer,
        reserved: 0,
        offset: 0.0,
        span: clamp(f64::from(value(v, AV_SPAN, 40.0)), 2.0, 1000.0) / 1000.0,
        low_hz: clamp(value(v, AV_LOW, 40.0), 20.0, 20000.0),
        high_hz: clamp(value(v, AV_HIGH, 12000.0), 20.0, 20000.0),
        range: clamp(value(v, AV_RANGE, 54.0), 12.0, 96.0),
        tilt: clamp(value(v, AV_TILT, 3.0), 0.0, 9.0),
        fall: clamp(divided(v, AV_FALL, 250.0, 1000.0), 0.0, 3.0),
    };
    sound(raw, &request, levels.as_mut_ptr(), count);
    levels
}
/// How far past its marks the drawing goes, in layer pixels.
fn visualizer_spread(v: &[f32]) -> f64 {
    let thickness = clamp(f64::from(value(v, AV_THICKNESS, 8.0)), 0.5, 200.0);
    let glow = if value(v, AV_GLOW, 60.0) > 0.0 { clamp(f64::from(value(v, AV_GLOW_RADIUS, 14.0)), 0.0, 400.0) } else { 0.0 };
    thickness * 0.5 + glow * 1.6 + 2.0
}
fn reach_of(v: &[f32]) -> f64 {
    (visualizer_spread(v) / 8.0).ceil() * 8.0
}
pub(crate) unsafe extern "C" fn visualizer_reach(v: *const f32, n: i32, _scale: f64) -> f64 {
    reach_of(values(v, n))
}
/// Where the marks can reach at their tallest, past the layer's box.
pub(crate) unsafe extern "C" fn visualizer_reach_with_data(v: *const f32, n: i32, _scale: f64, context: *const Context) -> f64 {
    let v = values(v, n);
    let Some(context) = Context::read(context).filter(|c| c.box_width > 0.0 && c.box_height > 0.0) else { return reach_of(v) };
    let area = Rect { x: context.box_x, y: context.box_y, w: context.box_width, h: context.box_height };
    let at = |index: usize, dx: f32, dy: f32| Point {
        x: area.x + f64::from(value(v, index, dx)) / 100.0 * area.w,
        y: area.y + f64::from(value(v, index + 1, dy)) / 100.0 * area.h,
    };
    let tallest = clamp(f64::from(value(v, AV_HEIGHT, 240.0)), 0.0, 4000.0)
        + clamp(f64::from(value(v, AV_MINIMUM, 3.0)), 0.0, 400.0)
        + visualizer_spread(v);
    let (x0, y0, x1, y1);
    if whole(v, AV_LAYOUT, 0) == 1 {
        let c = at(AV_CENTRE, 50.0, 50.0);
        let r = clamp(f64::from(value(v, AV_RADIUS, 180.0)), 0.0, 4000.0) + tallest;
        (x0, y0, x1, y1) = (c.x - r, c.y - r, c.x + r, c.y + r);
    } else {
        let (a, b) = (at(AV_START, 10.0, 80.0), at(AV_END, 90.0, 80.0));
        (x0, y0, x1, y1) = (min(a.x, b.x) - tallest, min(a.y, b.y) - tallest, max(a.x, b.x) + tallest, max(a.y, b.y) + tallest);
    }
    let past = max(max(max(max(0.0, area.x - x0), area.y - y0), x1 - (area.x + area.w)), y1 - (area.y + area.h));
    max(reach_of(v), (min(past, 4096.0) / 32.0).ceil() * 32.0)
}
pub(crate) unsafe extern "C" fn visualizer_inert(v: *const f32, n: i32) -> i32 {
    let v = values(v, n);
    let low = colour_at(v, AV_LOW_COLOUR, Colour { r: 0.2, g: 0.85, b: 1.0, a: 1.0 });
    let high = colour_at(v, AV_HIGH_COLOUR, Colour { r: 1.0, g: 0.35, b: 0.8, a: 1.0 });
    i32::from(low.a <= 0.0 && high.a <= 0.0 && value(v, AV_ALONE, 1.0) < 0.5)
}
pub(crate) unsafe extern "C" fn visualizer_varies(_v: *const f32, _n: i32) -> i32 {
    1
}
pub(crate) unsafe extern "C" fn visualizer_controls(v: *const f32, n: i32, parameter: i32) -> u32 {
    let v = values(v, n);
    let one = whole(v, AV_SOURCE, 0) == 1;
    let wave = whole(v, AV_SHOW, 0) == 1;
    let circle = whole(v, AV_LAYOUT, 0) == 1;
    let style = whole(v, AV_STYLE, 0);
    let hidden = |yes: bool| if yes { WFX_CONTROL_HIDDEN } else { 0 };
    match parameter {
        2 => hidden(!one),           // Audio Layer
        4..=8 => hidden(wave),       // pitches, range, lift, fall
        9 => hidden(!wave),          // Wave Length
        13 | 14 => hidden(circle),   // Start, End
        15..=17 => hidden(!circle),  // Centre, Radius, Turn
        25 => hidden(style != 0),    // Round Ends: bars
        31 => {
            // Glow Strength
            if value(v, AV_GLOW_RADIUS, 14.0) > 0.0 {
                0
            } else {
                WFX_CONTROL_DIMMED
            }
        }
        _ => 0,
    }
}
pub(crate) unsafe extern "C" fn visualizer_process(
    pixels: *mut c_void,
    width: i32,
    height: i32,
    stride: i32,
    v: *const f32,
    n: i32,
    context: *const Context,
) -> i32 {
    let raw = context;
    let Some((v, context)) = begin(v, n, context) else { return 1 };
    if width <= 0 || height <= 0 {
        return 0;
    }
    let place = raster_place(&context, width, height);
    let area = box_of(&context, place.width, place.height);
    let scale = scale_of(&context);
    let wave = whole(v, AV_SHOW, 0) == 1;
    let circle = whole(v, AV_LAYOUT, 0) == 1;
    let mirror = value(v, AV_MIRROR, 0.0) >= 0.5;
    let round_ends = value(v, AV_ROUND, 1.0) >= 0.5;
    let alone = value(v, AV_ALONE, 1.0) >= 0.5;
    let style = clamp(whole(v, AV_STYLE, 0), 0, 2);
    let side = clamp(whole(v, AV_SIDE, 0), 0, 2);
    let bands = clamp(whole(v, AV_BANDS, 64), 2, 256);
    let tall = clamp(f64::from(value(v, AV_HEIGHT, 240.0)), 0.0, 4000.0) * scale;
    let half = clamp(f64::from(value(v, AV_THICKNESS, 8.0)), 0.5, 200.0) * scale * 0.5;
    let minimum = clamp(f64::from(value(v, AV_MINIMUM, 3.0)), 0.0, 400.0) * scale;
    let low = colour_at(v, AV_LOW_COLOUR, Colour { r: 0.2, g: 0.85, b: 1.0, a: 1.0 });
    let high = colour_at(v, AV_HIGH_COLOUR, Colour { r: 1.0, g: 0.35, b: 0.8, a: 1.0 });
    let glow_sigma = clamp(f64::from(value(v, AV_GLOW_RADIUS, 14.0)), 0.0, 400.0) * scale * 0.5;
    let glow_strength = clamp(divided(v, AV_GLOW, 60.0, 100.0), 0.0, 3.0);
    let glowing = glow_strength > 0.0 && glow_sigma > 0.3;

    let levels = visualizer_levels(v, &context, raw, bands, wave);
    // The slots in drawing order: (level, tone).
    let mut slots: Vec<(f64, f32)> = Vec::new();
    let tone = |b: i32| if bands > 1 { b as f32 / (bands - 1) as f32 } else { 0.0 };
    let slot = |b: i32| (f64::from(levels[b as usize]), tone(b));
    if mirror && !circle {
        slots.extend((0..bands).rev().map(slot));
    }
    slots.extend((0..bands).map(slot));
    if mirror && circle {
        slots.extend((0..bands).rev().map(slot));
    }
    let count = slots.len();

    // Where each slot stands, and which way its mark grows.
    let at = |index: usize, dx: f32, dy: f32| Point {
        x: area.x + f64::from(value(v, index, dx)) / 100.0 * area.w,
        y: area.y + f64::from(value(v, index + 1, dy)) / 100.0 * area.h,
    };
    let mut bases = vec![Point { x: 0.0, y: 0.0 }; count];
    let mut normals = vec![Point { x: 0.0, y: -1.0 }; count];
    if circle {
        let c = at(AV_CENTRE, 50.0, 50.0);
        let radius = clamp(f64::from(value(v, AV_RADIUS, 180.0)), 0.0, 4000.0) * scale;
        let turn = f64::from(value(v, AV_TURN, 0.0)) * PI / 180.0 - PI * 0.5;
        for j in 0..count {
            let angle = turn + (j as f64 + 0.5) / count as f64 * 2.0 * PI;
            normals[j] = Point { x: angle.cos(), y: angle.sin() };
            bases[j] = Point { x: c.x + radius * normals[j].x, y: c.y + radius * normals[j].y };
        }
    } else {
        let (a, b) = (at(AV_START, 10.0, 80.0), at(AV_END, 90.0, 80.0));
        let length = (b.x - a.x).hypot(b.y - a.y);
        // Up from a line drawn left to right.
        let normal = if length > 1e-9 {
            Point { x: (b.y - a.y) / length, y: -(b.x - a.x) / length }
        } else {
            Point { x: 0.0, y: -1.0 }
        };
        for j in 0..count {
            let t = (j as f64 + 0.5) / count as f64;
            bases[j] = Point { x: a.x + (b.x - a.x) * t, y: a.y + (b.y - a.y) * t };
            normals[j] = normal;
        }
    }
    // How far along its normal a slot's mark runs.
    let extent = |level: f64| -> (f64, f64) {
        if !wave {
            let length = minimum + clamp(level, 0.0, 1.0) * tall;
            let from = if side == 1 || side == 2 { -length } else { 0.0 };
            let to = if side == 1 { 0.0 } else { length };
            return (from, to);
        }
        // The sound's own shape: either side of the line as it swings.
        let swing = clamp(level, -1.0, 1.0) * tall * (if side == 1 { -1.0 } else { 1.0 });
        if side == 2 {
            let reach = max(swing.abs(), minimum * 0.5);
            (-reach, reach)
        } else if swing.abs() < minimum * 0.5 {
            (-minimum * 0.5, minimum * 0.5)
        } else {
            (min(0.0, swing), max(0.0, swing))
        }
    };
    let along = |j: usize, d: f64| Point { x: bases[j].x + normals[j].x * d, y: bases[j].y + normals[j].y * d };

    let mut marks: Vec<Mark> = Vec::new();
    const MOST_MARKS: usize = 400000;
    if style == 0 {
        // Bars. Round ends are caps on the bar's own length.
        for j in 0..count {
            let (from, to) = extent(slots[j].0);
            let u = normals[j];
            if round_ends {
                let (mut a, mut b) = (from + half, to - half);
                if a > b {
                    a = (from + to) * 0.5;
                    b = a;
                }
                marks.push(make_mark(along(j, a), along(j, b), u.x, u.y, half, false, slots[j].1));
            } else {
                marks.push(make_mark(along(j, from), along(j, to), u.x, u.y, half, true, slots[j].1));
            }
        }
    } else if style == 2 {
        // Dots stacked up each bar, a dot's width apart, from the line out.
        let gap = half * 3.0;
        let mut j = 0;
        while j < count && marks.len() < MOST_MARKS {
            let (from, to) = extent(slots[j].0);
            let u = normals[j];
            let tone = slots[j].1;
            let mut dot = |d: f64| marks.push(make_mark(along(j, d), along(j, d), u.x, u.y, half, false, tone));
            let mut made = 0;
            if from < 0.0 && to > 0.0 {
                // Both ways from the line: one on it, then outward on either side.
                dot(0.0);
                let mut d = gap;
                while made < 512 && (d <= to - half + 1e-6 || -d >= from + half - 1e-6) {
                    if d <= to - half + 1e-6 {
                        dot(d);
                    }
                    if -d >= from + half - 1e-6 {
                        dot(-d);
                    }
                    d += gap;
                    made += 1;
                }
            } else if to > 0.0 || (to == 0.0 && from == 0.0 && side != 1) {
                dot(half);
                let mut d = half + gap;
                while made < 512 && d <= to - half + 1e-6 {
                    dot(d);
                    d += gap;
                    made += 1;
                }
            } else {
                dot(-half);
                let mut d = half + gap;
                while made < 512 && -d >= from + half - 1e-6 {
                    dot(-d);
                    d += gap;
                    made += 1;
                }
            }
            j += 1;
        }
    } else {
        // A line through the marks' tips -- or two, growing both ways.
        for pass in 0..if side == 2 { 2 } else { 1 } {
            let mut tips = vec![Point { x: 0.0, y: 0.0 }; count];
            let mut tones = vec![0.0f32; count];
            for j in 0..count {
                let (from, to) = extent(slots[j].0);
                let d = if wave && side != 2 {
                    clamp(slots[j].0, -1.0, 1.0) * tall * (if side == 1 { -1.0 } else { 1.0 })
                } else if pass == 1 || side == 1 {
                    from
                } else {
                    to
                };
                tips[j] = along(j, d);
                tones[j] = slots[j].1;
            }
            let (line, line_tones) = smooth_line(&tips, &tones, circle);
            for k in 0..line.len().saturating_sub(1) {
                marks.push(make_mark(line[k], line[k + 1], 0.0, 0.0, half, false, (line_tones[k] + line_tones[k + 1]) * 0.5));
            }
        }
    }

    // The part of the raster the marks and their glow can touch.
    let spread = if glowing { glow_sigma * 3.0 + 2.0 } else { 1.0 };
    let (mut rx0, mut ry0, mut rx1, mut ry1) = (1e30f64, 1e30f64, -1e30f64, -1e30f64);
    for m in &marks {
        rx0 = min(rx0, m.x0);
        ry0 = min(ry0, m.y0);
        rx1 = max(rx1, m.x1);
        ry1 = max(ry1, m.y1);
    }
    // The glow is blurred at a fraction of the size when wide. Where the marks begin
    // before the raster does, so does the part, by less than one of the glow's
    // cells: they lie on the layer alike, however much of it the raster holds.
    let shrink = if glowing { clamp(trunc_f64_i32(glow_sigma / 3.0), 1, 4) } else { 1 };
    let begun = |first: i32| if first < 0 { first % shrink } else { first };
    let x0 = begun(trunc_f64_i32((rx0 - spread - f64::from(place.x)).floor()));
    let y0 = begun(trunc_f64_i32((ry0 - spread - f64::from(place.y)).floor()));
    let x1 = min(width, trunc_f64_i32((rx1 + spread - f64::from(place.x)).ceil()).wrapping_add(1));
    let y1 = min(height, trunc_f64_i32((ry1 + spread - f64::from(place.y)).ceil()).wrapping_add(1));
    let anything = !marks.is_empty() && x0 < x1 && y0 < y1;
    let (rw, rh) = if anything { (x1 - x0, y1 - y0) } else { (0, 0) };
    let long = rw as usize;

    // Each pixel's cover by the mark that covers it most, and which that is.
    let mut kept_cover = Scratch::new(long * rh as usize * 2);
    let cover_at = Shared32(kept_cover.as_mut_ptr());
    if anything {
        for_rows(&context, rh, #[inline(always)] |from, to| {
            let top = f64::from(place.y + y0 + from);
            let bottom = f64::from(place.y + y0 + to);
            let rows = (to - from) as usize;
            // SAFETY: these rows of both planes are this worker's alone.
            let c = unsafe { std::slice::from_raw_parts_mut(cover_at.at(from as usize * long), rows * long) };
            let w = unsafe { std::slice::from_raw_parts_mut(cover_at.at(long * rh as usize + from as usize * long), rows * long) };
            c.fill(0.0);
            for (i, m) in marks.iter().enumerate() {
                if m.y1 < top || m.y0 >= bottom {
                    continue;
                }
                let mx0 = max(x0, trunc_f64_i32((m.x0 - f64::from(place.x)).floor()));
                let mx1 = min(x1 - 1, trunc_f64_i32((m.x1 - f64::from(place.x)).ceil()));
                let my0 = max(y0 + from, trunc_f64_i32((m.y0 - f64::from(place.y)).floor()));
                let my1 = min(y0 + to - 1, trunc_f64_i32((m.y1 - f64::from(place.y)).ceil()));
                for y in my0..=my1 {
                    let start = (y - y0 - from) as usize * long;
                    let py = f64::from(place.y + y) + 0.5;
                    for x in mx0..=mx1 {
                        let k = mark_cover(m, f64::from(place.x + x) + 0.5, py);
                        let at = start + (x - x0) as usize;
                        if k > c[at] {
                            c[at] = k;
                            w[at] = i as f32;
                        }
                    }
                }
            }
        });
    }
    let colours: Vec<Colour> = marks
        .iter()
        .map(|m| {
            let t = m.tone;
            let a = low.a + (high.a - low.a) * t;
            Colour {
                r: (low.r + (high.r - low.r) * t) * a,
                g: (low.g + (high.g - low.g) * t) * a,
                b: (low.b + (high.b - low.b) * t) * a,
                a,
            }
        })
        .collect();
    let all: &[f32] = kept_cover.as_slice();
    let (cover, which) = all.split_at(long * rh as usize);
    let core_at = {
        #[inline(always)]
        |index: usize| -> Colour {
            let k = cover[index];
            if k <= 0.0 {
                return Colour { r: 0.0, g: 0.0, b: 0.0, a: 0.0 };
            }
            let c = colours[which[index] as usize];
            Colour { r: c.r * k, g: c.g * k, b: c.b * k, a: c.a * k }
        }
    };

    // The glow: the marks' colour blurred.
    let sw = if glowing && anything { (rw + shrink - 1) / shrink } else { 0 };
    let sh = if glowing && anything { (rh + shrink - 1) / shrink } else { 0 };
    let plane = sw as usize * sh as usize;
    let mut kept_glow = Scratch::new(plane * 4);
    let glow_at_ptr = Shared32(kept_glow.as_mut_ptr());
    if sw > 0 && sh > 0 {
        for_rows(&context, sh, #[inline(always)] |from, to| {
            let inverse = 1.0 / (shrink * shrink) as f32;
            for sy in from..to {
                for sx in 0..sw {
                    let mut sum = [0.0f32; 4];
                    for y in sy * shrink..min(rh, (sy + 1) * shrink) {
                        for x in sx * shrink..min(rw, (sx + 1) * shrink) {
                            let c = core_at(y as usize * long + x as usize);
                            sum[0] += c.r;
                            sum[1] += c.g;
                            sum[2] += c.b;
                            sum[3] += c.a;
                        }
                    }
                    for ch in 0..4 {
                        // SAFETY: this small row of each plane is this worker's alone.
                        unsafe { *glow_at_ptr.at(plane * ch + sy as usize * sw as usize + sx as usize) = sum[ch] * inverse };
                    }
                }
            }
        });
        let radius = box_radius_for(glow_sigma / f64::from(shrink));
        for ch in 0..4 {
            // SAFETY: plane `ch` of the four.
            blur_plane(Shared32(unsafe { glow_at_ptr.at(plane * ch) }), sw, sh, radius, 0.0, &context);
        }
    }
    let glow: &[f32] = kept_glow.as_slice();
    let glow_at = {
        #[inline(always)]
        |x: i32, y: i32| -> Colour {
            // Between the small pixels, in the region's own pixels.
            let gx = (f64::from(x) + 0.5) / f64::from(shrink) - 0.5;
            let gy = (f64::from(y) + 0.5) / f64::from(shrink) - 0.5;
            let (ix, iy) = (trunc_f64_i32(gx.floor()), trunc_f64_i32(gy.floor()));
            let fx = (gx - f64::from(ix)) as f32;
            let fy = (gy - f64::from(iy)) as f32;
            let mut out = [0.0f32; 4];
            for ch in 0..4 {
                let p = &glow[plane * ch..][..plane];
                let get = {
                    #[inline(always)]
                    |px: i32, py: i32| p[clamp(py, 0, sh - 1) as usize * sw as usize + clamp(px, 0, sw - 1) as usize]
                };
                let top = get(ix, iy) + (get(ix + 1, iy) - get(ix, iy)) * fx;
                let bottom = get(ix, iy + 1) + (get(ix + 1, iy + 1) - get(ix, iy + 1)) * fx;
                out[ch] = (top + (bottom - top) * fy) * glow_strength;
            }
            let a = min(out[3], 1.0);
            Colour { r: min(out[0], a), g: min(out[1], a), b: min(out[2], a), a }
        }
    };

    let rows = Pixels::new(pixels, stride);
    each_row(rows, width, height, &context, #[inline(always)] |y, d| {
        let inside = anything && y >= y0 && y < y1;
        for (x, o) in d.chunks_exact_mut(4).enumerate() {
            let x = x as i32;
            if !inside || x < x0 || x >= x1 {
                if alone {
                    o.fill(0.0);
                }
                continue;
            }
            let core = core_at((y - y0) as usize * long + (x - x0) as usize);
            let mut light = core;
            if sw > 0 {
                // The marks over their own glow.
                let g = glow_at(x - x0, y - y0);
                light = Colour {
                    r: core.r + g.r * (1.0 - core.a),
                    g: core.g + g.g * (1.0 - core.a),
                    b: core.b + g.b * (1.0 - core.a),
                    a: core.a + g.a * (1.0 - core.a),
                };
            }
            if alone {
                o[0] = light.r;
                o[1] = light.g;
                o[2] = light.b;
                o[3] = light.a;
                continue;
            }
            if light.a <= 0.0 {
                continue;
            }
            let keep = 1.0 - light.a;
            o[0] = light.r + o[0] * keep;
            o[1] = light.g + o[1] * keep;
            o[2] = light.b + o[2] * keep;
            o[3] = light.a + o[3] * keep;
        }
    });
    0
}

pub(crate) static VISUALIZER_PARAMETERS: Shared<[Parameter; 34]> = Shared([
    group(c"Sound", false),
    choice(c"source", c"Listen To", c"Every Audio Layer\nOne Layer", 2, 0),
    layer(c"audioLayer", c"Audio Layer", None),
    choice(c"show", c"Show", c"Frequencies\nWaveform", 2, 0),
    number(c"low", c"Lowest Pitch", 20.0, 20000.0, 40.0, 1.0, Some(c" Hz"), None),
    number(c"high", c"Highest Pitch", 20.0, 20000.0, 12000.0, 1.0, Some(c" Hz"), None),
    number(c"range", c"Range", 12.0, 96.0, 54.0, 1.0, Some(c" dB"), None),
    number(c"tilt", c"Treble Lift", 0.0, 9.0, 3.0, 0.5, Some(c" dB/oct"), None),
    number(c"fall", c"Fall Time", 0.0, 3000.0, 250.0, 10.0, Some(c" ms"), None),
    number(c"span", c"Wave Length", 2.0, 1000.0, 40.0, 1.0, Some(c" ms"), None),
    group_end(),
    group(c"Shape", false),
    choice(c"layout", c"Layout", c"Line\nCircle", 2, 0),
    point(c"start", c"Start", 10.0, 80.0, None),
    point(c"end", c"End", 90.0, 80.0, None),
    point(c"centre", c"Centre", 50.0, 50.0, None),
    number(c"radius", c"Radius", 0.0, 4000.0, 180.0, 1.0, Some(c" px"), None),
    angle(c"turn", c"Turn", 0.0, None),
    choice(c"style", c"Style", c"Bars\nLine\nDots", 3, 0),
    number(c"bands", c"Bands", 2.0, 256.0, 64.0, 1.0, None, None),
    number(c"height", c"Height", 0.0, 4000.0, 240.0, 1.0, Some(c" px"), None),
    number(c"thickness", c"Thickness", 0.5, 200.0, 8.0, 0.5, Some(c" px"), None),
    number(c"minimum", c"Minimum", 0.0, 400.0, 3.0, 0.5, Some(c" px"), None),
    choice(c"side", c"Grow", c"Out\nIn\nBoth Ways", 3, 0),
    toggle(c"mirror", c"Mirror", false, None),
    toggle(c"round", c"Round Ends", true, None),
    group_end(),
    group(c"Colour", false),
    color(c"lowColor", c"Low Colour", 0.2, 0.85, 1.0, 1.0),
    color(c"highColor", c"High Colour", 1.0, 0.35, 0.8, 1.0),
    number(c"glowRadius", c"Glow Radius", 0.0, 400.0, 14.0, 1.0, Some(c" px"), None),
    number(c"glow", c"Glow Strength", 0.0, 300.0, 60.0, 1.0, Some(c" %"), None),
    toggle(c"alone", c"Visualizer Only", true, None),
    group_end(),
]);
pub(crate) static VISUALIZER_HELP: Shared<[*const c_char; 34]> = Shared([
    std::ptr::null(),
    c"Every Audio Layer: what the Main sounds like. One Layer: a layer picked below, heard or not".as_ptr(),
    c"The layer whose sound is drawn: a song, or a drum part kept silent to drive the picture".as_ptr(),
    c"Frequencies: how loud each pitch is, the lowest first. Waveform: the shape of the sound itself".as_ptr(),
    c"The lowest pitch drawn".as_ptr(),
    c"The highest pitch drawn".as_ptr(),
    c"How quiet a sound still shows: the decibels below full scale that read as nothing".as_ptr(),
    c"Lifts the higher pitches, which are quieter in most music, so the whole width moves".as_ptr(),
    c"How long a peak takes to fall away after a hit; 0 shows each moment as it is".as_ptr(),
    c"How much of the sound the waveform shows round each moment".as_ptr(),
    std::ptr::null(),
    std::ptr::null(),
    c"Line: from Start to End. Circle: round the Centre".as_ptr(),
    c"Where the line starts (Pick it in the viewer)".as_ptr(),
    c"Where the line ends".as_ptr(),
    c"The middle of the circle".as_ptr(),
    c"How far from the Centre the marks stand".as_ptr(),
    c"Where round the circle the first mark stands".as_ptr(),
    c"Bars, a line through their tips, or dots stacked like a level meter".as_ptr(),
    c"How many pitches (or points of the waveform) are drawn".as_ptr(),
    c"How tall a mark grows at full loudness".as_ptr(),
    c"How wide each mark, or the line, is".as_ptr(),
    c"How tall a mark stands in silence".as_ptr(),
    c"Which way the marks grow: out from the line or circle, in, or both ways at once".as_ptr(),
    c"Draw the marks twice, mirrored: on a line the lows meet in its middle, round a circle they meet at its top".as_ptr(),
    c"Round the bars' ends".as_ptr(),
    std::ptr::null(),
    std::ptr::null(),
    c"The colour of the lowest pitches (or of the line's start)".as_ptr(),
    c"The colour of the highest pitches (or of the line's end)".as_ptr(),
    c"How far the glow round the marks reaches".as_ptr(),
    c"How bright the glow is".as_ptr(),
    c"Leave out the layer's own picture: the visualizer alone".as_ptr(),
    std::ptr::null(),
]);
