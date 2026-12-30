// ---- Lightning Bolt ------------------------------------------------------------------
// A bolt of light from Start to End: the line broken again and again at its
// middle, branches leaving it, a white-hot core inside a coloured glow,
// re-forming Re-form Speed times a second.
use super::*;
use wavy_sdk::{toggle, point};

const LB_START: usize = 0;
const LB_END: usize = 2;
const LB_JAGGED: usize = 4;
const LB_BRANCHES: usize = 5;
const LB_BRANCH_LENGTH: usize = 6;
const LB_THICKNESS: usize = 7;
const LB_GLOW_RADIUS: usize = 8;
const LB_GLOW: usize = 9;
const LB_CORE: usize = 10;
const LB_GLOW_COLOUR: usize = 14;
const LB_SPEED: usize = 18;
const LB_FLICKER: usize = 19;
const LB_SEED: usize = 20;
const LB_ALONE: usize = 21;

#[derive(Clone, Copy)]
pub(crate) struct Point {
    pub x: f64,
    pub y: f64,
}
/// One straight piece of a bolt: its ends, its width at each, how bright.
struct Piece {
    a: Point,
    b: Point,
    wa: f32,
    wb: f32,
    light: f32,
}
/// A path of one bolt or branch, its width tapering from `w0` to `w1`.
struct Strand {
    points: Vec<Point>,
    w0: f32,
    w1: f32,
    light: f32,
    glow: f32,
}
/// The line from `a` to `b` broken `levels` times at the middle of every piece.
fn jagged_line(a: Point, b: Point, jag: f64, levels: i32, seed: u32, which: u32) -> Vec<Point> {
    let mut points = vec![a, b];
    let mut next: Vec<Point> = Vec::new();
    for level in 0..levels {
        next.clear();
        next.reserve(points.len() * 2);
        for i in 0..points.len().saturating_sub(1) {
            let (p, q) = (points[i], points[i + 1]);
            let (dx, dy) = (q.x - p.x, q.y - p.y);
            let length = (dx * dx + dy * dy).sqrt();
            next.push(p);
            if length <= 1e-9 {
                continue;
            }
            let aside = hashed(seed, which.wrapping_mul(64).wrapping_add(level as u32), i as u32);
            let push = (f64::from(aside) * 2.0 - 1.0) * jag * length * 0.5;
            next.push(Point { x: (p.x + q.x) * 0.5 - dy / length * push, y: (p.y + q.y) * 0.5 + dx / length * push });
        }
        if let Some(&last) = points.last() {
            next.push(last);
        }
        std::mem::swap(&mut points, &mut next);
    }
    points
}
fn levels_for(length: f64) -> i32 {
    // Pieces about four raster pixels long at the finest.
    clamp(trunc_f64_i32(max(1.0, length / 4.0).log2().ceil()), 1, 10)
}
struct Bolt {
    strands: Vec<Strand>,
    intensity: f32,
}
fn make_bolt(v: &[f32], context: &Context, width: i32, height: i32) -> Bolt {
    let mut bolt = Bolt { strands: Vec::new(), intensity: 1.0 };
    let area = box_of(context, width, height);
    let scale = scale_of(context);
    let place = |index: usize, dx: f32, dy: f32| Point {
        x: area.x + f64::from(value(v, index, dx)) / 100.0 * area.w,
        y: area.y + f64::from(value(v, index + 1, dy)) / 100.0 * area.h,
    };
    let (a, b) = (place(LB_START, 20.0, 50.0), place(LB_END, 80.0, 50.0));
    let jag = f64::from(clamp(divided(v, LB_JAGGED, 45.0, 100.0), 0.0, 1.5));
    let branches = f64::from(clamp(divided(v, LB_BRANCHES, 35.0, 100.0), 0.0, 1.0));
    let branch_length = f64::from(clamp(divided(v, LB_BRANCH_LENGTH, 40.0, 100.0), 0.0, 1.0));
    let thickness = (clamp(f64::from(value(v, LB_THICKNESS, 3.0)), 0.2, 200.0) * scale) as f32;
    let glow = (clamp(f64::from(value(v, LB_GLOW_RADIUS, 24.0)), 0.0, 400.0) * scale) as f32;
    let speed = clamp(f64::from(value(v, LB_SPEED, 12.0)), 0.0, 240.0);
    let flicker = f64::from(clamp(divided(v, LB_FLICKER, 35.0, 100.0), 0.0, 1.0));
    let seed_value = max(0, whole(v, LB_SEED, 1)) as u32;
    // Which shape the bolt has now.
    let seconds = context.seconds;
    let epoch = if speed > 0.0 { (((seconds * speed + 1e-6).floor() as i64) & 0x7fffffff) as u32 } else { 0 };
    let seed = scramble(seed_value.wrapping_mul(7919).wrapping_add(1)) ^ scramble(epoch.wrapping_mul(104729).wrapping_add(7));
    // A bolt that keeps one shape keeps one brightness too.
    bolt.intensity = if speed > 0.0 { (1.0 - flicker * f64::from(hashed(seed, 911, 3))) as f32 } else { 1.0 };
    let length = (b.x - a.x).hypot(b.y - a.y);
    if length < 1e-6 {
        return bolt;
    }
    bolt.strands.push(Strand {
        points: jagged_line(a, b, jag, levels_for(length), seed, 0),
        w0: thickness,
        w1: thickness * 0.7,
        light: 1.0,
        glow,
    });
    // Branches: up to eight, each leaving at a random place along the bolt.
    let count = lround_f64(branches * 8.0);
    let path = bolt.strands[0].points.clone();
    let last = path.len() - 1;
    let mut k = 0i32;
    while k < count && last >= 2 {
        let at_k = k as u32;
        k += 1;
        let pick = |what: u32| hashed(seed, 2000 + at_k, what);
        let at = 1 + (f64::from(pick(1)) * (last - 1) as f64) as usize;
        let from = path[at.min(last - 1)];
        let (before, after) = (path[at - 1], path[(at + 1).min(last)]);
        let (mut dx, mut dy) = (after.x - before.x, after.y - before.y);
        let along = dx.hypot(dy);
        if along < 1e-9 {
            continue;
        }
        dx /= along;
        dy /= along;
        let side: f64 = if pick(2) < 0.5 { -1.0 } else { 1.0 };
        let turn = side * (20.0 + 30.0 * f64::from(pick(3))) * PI / 180.0;
        let cx = dx * turn.cos() - dy * turn.sin();
        let cy = dx * turn.sin() + dy * turn.cos();
        let remaining = (b.x - from.x).hypot(b.y - from.y);
        let reach = branch_length * remaining * (0.5 + 0.5 * f64::from(pick(4)));
        if reach < 2.0 {
            continue;
        }
        let t = (at as f64 / last as f64) as f32;
        let w = thickness + (thickness * 0.7 - thickness) * t;
        let tip = Point { x: from.x + cx * reach, y: from.y + cy * reach };
        let branch = Strand {
            points: jagged_line(from, tip, jag, levels_for(reach), seed, 100 + at_k),
            w0: w * 0.55,
            w1: w * 0.12,
            light: 0.75,
            glow: glow * 0.7,
        };
        // Now and then a branch forks once more from its middle.
        if f64::from(pick(5)) < branches * 0.6 {
            let bp = &branch.points;
            let mid = bp.len() / 2;
            if mid >= 1 && mid + 1 < bp.len() {
                let (mut ex, mut ey) = (bp[mid + 1].x - bp[mid - 1].x, bp[mid + 1].y - bp[mid - 1].y);
                let e = ex.hypot(ey);
                if e > 1e-9 {
                    ex /= e;
                    ey /= e;
                    let turn2 = -side * (25.0 + 25.0 * f64::from(hashed(seed, 3000 + at_k, 1))) * PI / 180.0;
                    let fx = ex * turn2.cos() - ey * turn2.sin();
                    let fy = ex * turn2.sin() + ey * turn2.cos();
                    let reach2 = reach * 0.45;
                    let tip2 = Point { x: bp[mid].x + fx * reach2, y: bp[mid].y + fy * reach2 };
                    bolt.strands.push(Strand {
                        points: jagged_line(bp[mid], tip2, jag, levels_for(reach2), seed, 400 + at_k),
                        w0: w * 0.35,
                        w1: w * 0.08,
                        light: 0.6,
                        glow: glow * 0.5,
                    });
                }
            }
        }
        bolt.strands.push(branch);
    }
    bolt
}
/// The pieces a strand's core is drawn from, and the fewer, longer ones its
/// glow is measured to.
fn strand_pieces(s: &Strand, core: &mut Vec<Piece>, glow: &mut Vec<Piece>) {
    let count = s.points.len();
    if count < 2 {
        return;
    }
    for i in 0..count - 1 {
        let t0 = i as f32 / (count - 1) as f32;
        let t1 = (i + 1) as f32 / (count - 1) as f32;
        core.push(Piece {
            a: s.points[i],
            b: s.points[i + 1],
            wa: s.w0 + (s.w1 - s.w0) * t0,
            wb: s.w0 + (s.w1 - s.w0) * t1,
            light: s.light,
        });
    }
    if s.glow <= 0.0 {
        return;
    }
    let step = max(4.0, f64::from(s.glow) / 3.0);
    let mut from = s.points[0];
    let mut travelled = 0.0f64;
    for i in 1..count {
        travelled += (s.points[i].x - s.points[i - 1].x).hypot(s.points[i].y - s.points[i - 1].y);
        if travelled >= step || i + 1 == count {
            glow.push(Piece { a: from, b: s.points[i], wa: s.glow, wb: s.glow, light: s.light });
            from = s.points[i];
            travelled = 0.0;
        }
    }
}
/// How far (x, y) lies from the piece, and where along it the nearest point is.
#[inline(always)]
fn distance_to(p: &Piece, x: f64, y: f64) -> (f32, f32) {
    let (dx, dy) = (p.b.x - p.a.x, p.b.y - p.a.y);
    let l2 = dx * dx + dy * dy;
    let mut t = if l2 > 0.0 { ((x - p.a.x) * dx + (y - p.a.y) * dy) / l2 } else { 0.0 };
    t = clamp(t, 0.0, 1.0);
    let (ex, ey) = (x - (p.a.x + dx * t), y - (p.a.y + dy * t));
    ((ex * ex + ey * ey).sqrt() as f32, t as f32)
}
pub(crate) unsafe extern "C" fn bolt_inert(v: *const f32, n: i32) -> i32 {
    let v = values(v, n);
    let glow_strength = clamp(divided(v, LB_GLOW, 100.0, 100.0), 0.0, 3.0);
    let core = clamp(value(v, LB_CORE + 3, 1.0), 0.0, 1.0);
    let halo = clamp(value(v, LB_GLOW_COLOUR + 3, 1.0), 0.0, 1.0);
    // Nothing drawn and the layer left as it is.
    i32::from(core <= 0.0 && (halo <= 0.0 || glow_strength <= 0.0) && value(v, LB_ALONE, 0.0) < 0.5)
}
pub(crate) unsafe extern "C" fn bolt_varies(v: *const f32, n: i32) -> i32 {
    i32::from(value(values(v, n), LB_SPEED, 12.0) > 0.0)
}
pub(crate) unsafe extern "C" fn bolt_reach(v: *const f32, n: i32, _scale: f64) -> f64 {
    let v = values(v, n);
    let glow = clamp(f64::from(value(v, LB_GLOW_RADIUS, 24.0)), 0.0, 400.0);
    let thickness = clamp(f64::from(value(v, LB_THICKNESS, 3.0)), 0.2, 200.0);
    ((glow * 1.6 + thickness) / 8.0).ceil() * 8.0
}
pub(crate) unsafe extern "C" fn bolt_process(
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
    let bolt = make_bolt(v, &context, place.width, place.height);
    let mut core = Vec::new();
    let mut glow = Vec::new();
    for s in &bolt.strands {
        strand_pieces(s, &mut core, &mut glow);
    }
    let core_colour = colour_at(v, LB_CORE, Colour { r: 1.0, g: 1.0, b: 1.0, a: 1.0 });
    let glow_colour = colour_at(v, LB_GLOW_COLOUR, Colour { r: 0.35, g: 0.6, b: 1.0, a: 1.0 });
    let glow_strength = clamp(divided(v, LB_GLOW, 100.0, 100.0), 0.0, 3.0);
    let alone = value(v, LB_ALONE, 0.0) >= 0.5;
    let intensity = bolt.intensity;
    let wide = width as usize;
    let mut kept = Scratch::new(wide * height as usize * 2);
    let light = Shared32(kept.as_mut_ptr());
    let rows = Pixels::new(pixels, stride);
    for_rows(&context, height, #[inline(always)] |from, to| {
        // SAFETY: rows from..to of the scratch plane, this worker's alone.
        let strip = unsafe { std::slice::from_raw_parts_mut(light.at(from as usize * wide * 2), (to - from).max(0) as usize * wide * 2) };
        strip.fill(0.0);
        // The rows' place in the raster, which is where the bolt is measured.
        let top = f64::from(place.y + from);
        let bottom = f64::from(place.y + to);
        let mut paint = {
            #[inline(always)]
            |p: &Piece, is_glow: bool| {
                let margin = if is_glow { f64::from(p.wa) * 1.6 + 1.0 } else { f64::from(max(p.wa, p.wb)) * 0.5 + 1.5 };
                let min_y = min(p.a.y, p.b.y) - margin;
                let max_y = max(p.a.y, p.b.y) + margin;
                // (Down to the row that `max_y` rounds up to, whichever strip has it.)
                if max_y <= top - 1.0 || min_y >= bottom {
                    return;
                }
                let min_x = min(p.a.x, p.b.x) - margin;
                let max_x = max(p.a.x, p.b.x) + margin;
                let x0 = max(0, trunc_f64_i32((min_x - f64::from(place.x)).floor()));
                let x1 = min(width - 1, trunc_f64_i32((max_x - f64::from(place.x)).ceil()));
                let y0 = max(from, trunc_f64_i32((min_y - f64::from(place.y)).floor()));
                let y1 = min(to - 1, trunc_f64_i32((max_y - f64::from(place.y)).ceil()));
                if x0 > x1 || y0 > y1 {
                    return;
                }
                // A glow falls off as a bell; the core is the strand's width with
                // a pixel's soft edge.
                let spread = if is_glow { max(0.5, p.wa * 0.5) } else { 0.0 };
                let inverse = if is_glow { 1.0 / (2.0 * spread * spread) } else { 0.0 };
                for y in y0..=y1 {
                    let out = &mut strip[(y - from) as usize * wide * 2..][..wide * 2];
                    let py = f64::from(place.y + y) + 0.5;
                    for x in x0..=x1 {
                        let px = f64::from(place.x + x) + 0.5;
                        let (d, along) = distance_to(p, px, py);
                        let x = x as usize;
                        if is_glow {
                            let g = p.light * (-d * d * inverse).exp();
                            if g > out[x * 2 + 1] {
                                out[x * 2 + 1] = g;
                            }
                        } else {
                            let w = p.wa + (p.wb - p.wa) * along;
                            // Thinner than a pixel, it dims instead of thinning further.
                            let half = max(w, 1.0) * 0.5;
                            let cover = clamp(half + 0.5 - d, 0.0, 1.0) * p.light * min(1.0, w);
                            if cover > out[x * 2] {
                                out[x * 2] = cover;
                            }
                        }
                    }
                }
            }
        };
        for p in &glow {
            paint(p, true);
        }
        for p in &core {
            paint(p, false);
        }
        for y in from..to {
            // SAFETY: row y of the host's picture, this worker's alone.
            let d = unsafe { rows.floats(y, wide * 4) };
            let l = &strip[(y - from) as usize * wide * 2..][..wide * 2];
            for (o, l) in d.chunks_exact_mut(4).zip(l.chunks_exact(2)) {
                let core_a = clamp(l[0] * intensity, 0.0, 1.0) * core_colour.a;
                let glow_a = clamp(l[1] * glow_strength * intensity, 0.0, 1.0) * glow_colour.a;
                lay_light(o, core_colour, core_a, glow_colour, glow_a, alone);
            }
        }
    });
    0
}
/// The core over its glow, as light, laid into one pixel: what a bolt and a
/// beam share. Light adds to what it falls on, and covers what is clear.
#[inline(always)]
pub(crate) fn lay_light(o: &mut [f32], core: Colour, core_a: f32, glow: Colour, glow_a: f32, alone: bool) {
    let lr = core.r * core_a + glow.r * glow_a * (1.0 - core_a);
    let lg = core.g * core_a + glow.g * glow_a * (1.0 - core_a);
    let lb = core.b * core_a + glow.b * glow_a * (1.0 - core_a);
    let la = core_a + glow_a * (1.0 - core_a);
    if alone {
        o[0] = lr;
        o[1] = lg;
        o[2] = lb;
        o[3] = la;
        return;
    }
    if la <= 0.0 {
        return;
    }
    let alpha = la + o[3] * (1.0 - la);
    o[0] = min(alpha, o[0] + lr);
    o[1] = min(alpha, o[1] + lg);
    o[2] = min(alpha, o[2] + lb);
    o[3] = alpha;
}

pub(crate) static BOLT_PARAMETERS: Shared<[Parameter; 14]> = Shared([
    point(c"start", c"Start", 20.0, 50.0, None),
    point(c"end", c"End", 80.0, 50.0, None),
    number(c"jagged", c"Jaggedness", 0.0, 150.0, 45.0, 1.0, Some(c" %"), None),
    number(c"branches", c"Branches", 0.0, 100.0, 35.0, 1.0, Some(c" %"), None),
    number(c"branchLength", c"Branch Length", 0.0, 100.0, 40.0, 1.0, Some(c" %"), None),
    number(c"thickness", c"Thickness", 0.2, 200.0, 3.0, 0.1, Some(c" px"), None),
    number(c"glowRadius", c"Glow Radius", 0.0, 400.0, 24.0, 1.0, Some(c" px"), None),
    number(c"glow", c"Glow Strength", 0.0, 300.0, 100.0, 1.0, Some(c" %"), None),
    color(c"core", c"Core Colour", 1.0, 1.0, 1.0, 1.0),
    color(c"glowColor", c"Glow Colour", 0.35, 0.6, 1.0, 1.0),
    number(c"speed", c"Re-form Speed", 0.0, 240.0, 12.0, 1.0, Some(c" /s"), None),
    number(c"flicker", c"Flicker", 0.0, 100.0, 35.0, 1.0, Some(c" %"), None),
    number(c"seed", c"Seed", 0.0, 10000.0, 1.0, 1.0, None, None),
    toggle(c"alone", c"Bolt Only", false, None),
]);
pub(crate) static BOLT_HELP: Shared<[*const c_char; 14]> = Shared([
    c"Where the bolt starts (Pick it in the viewer)".as_ptr(),
    c"Where the bolt ends".as_ptr(),
    c"How far each piece of the bolt kinks aside, as a part of its length".as_ptr(),
    c"How many branches leave the bolt".as_ptr(),
    c"How far a branch reaches, as a part of what is left of the bolt".as_ptr(),
    c"How wide the bolt's bright core is".as_ptr(),
    c"How far the glow reaches round the bolt".as_ptr(),
    c"How bright the glow is; above 100 % it fills out toward its rim".as_ptr(),
    c"The colour of the bolt's core".as_ptr(),
    c"The colour of the glow round it".as_ptr(),
    c"How many times a second the bolt takes a new shape; 0 keeps one shape".as_ptr(),
    c"How much the brightness changes with each new shape".as_ptr(),
    c"Another number gives another bolt".as_ptr(),
    c"Leave out the layer's own picture: the bolt alone".as_ptr(),
]);
