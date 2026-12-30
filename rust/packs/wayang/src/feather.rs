// ---- Feather ---------------------------------------------------------------------------
// One feather, near enough to see what it is made of: the quill, the barbs that slant off
// it, the splits where they have come apart, and the light along its edge. It bends about
// its quill, and everything on it bends with it.
use super::*;

const FE_ROOT: usize = 0;
const FE_LONG: usize = 2;
const FE_WIDE: usize = 3;
const FE_TURN: usize = 4;
const FE_BEND: usize = 5;
const FE_TIP: usize = 6;
const FE_LEAN: usize = 7;
const FE_BARE: usize = 8;
// Barbs
const FE_BARBS: usize = 9;
const FE_FINE: usize = 10;
const FE_SLANT: usize = 11;
const FE_SPLITS: usize = 12;
const FE_SPLIT: usize = 13;
const FE_DOWN: usize = 14;
const FE_QUILL: usize = 15;
// Colours
const FE_FROM: usize = 16;
const FE_MIDDLE: usize = 20;
const FE_TO: usize = 24;
const FE_HALFWAY: usize = 28;
const FE_LINE: usize = 29;
const FE_EDGE: usize = 33;
const FE_EDGE_WIDE: usize = 37;
const FE_EDGE_SIDE: usize = 38;
const FE_SEED: usize = 39;
const FE_OPACITY: usize = 40;
const FE_SHOW: usize = 41;

#[inline(always)]
fn chance(i: i32, seed: u32) -> f32 {
    let mut h = (i as u32).wrapping_mul(0x9E37_79B1) ^ seed.wrapping_mul(0x85EB_CA6B).wrapping_add(0x1656_67B1);
    h ^= h >> 16;
    h = h.wrapping_mul(0x7feb_352d);
    h ^= h >> 15;
    h = h.wrapping_mul(0x846c_a68b);
    h ^= h >> 16;
    (h >> 8) as f32 / 16_777_216.0
}
/// A smooth wandering number along a line, within -1 and 1.
#[inline(always)]
fn wander(x: f32, seed: u32) -> f32 {
    let i = x.floor();
    let f = x - i;
    let s = f * f * (3.0 - 2.0 * f);
    let (a, b) = (chance(i as i32, seed), chance(i as i32 + 1, seed));
    2.0 * (a + (b - a) * s) - 1.0
}

#[inline(always)]
fn mix(a: [f32; 4], b: [f32; 4], t: f32) -> [f32; 4] {
    [0, 1, 2, 3].map(|k| a[k] + (b[k] - a[k]) * t)
}

struct Vane {
    /// Where its root is, the way it points, and its length and half width, in pixels.
    x: f64,
    y: f64,
    c: f32,
    s: f32,
    long: f32,
    half: f32,
    bend: f32,
    tip: f32,
    lean: f32,
    bare: f32,
}
impl Vane {
    fn of(v: &[f32], area: &Rect, scale: f64) -> Vane {
        let at = |i: usize, or: f32, least: f64, most: f64| clamp(f64::from(value(v, i, or)), least, most);
        let turn = outline::radians(f64::from(value(v, FE_TURN, 0.0)));
        Vane {
            x: area.x + f64::from(value(v, FE_ROOT, 50.0)) / 100.0 * area.w,
            y: area.y + f64::from(value(v, FE_ROOT + 1, 95.0)) / 100.0 * area.h,
            c: turn.sin() as f32,
            s: -turn.cos() as f32,
            long: (at(FE_LONG, 400.0, 1.0, 20000.0) * scale) as f32,
            half: (at(FE_WIDE, 90.0, 0.0, 20000.0) * scale * 0.5) as f32,
            bend: (at(FE_BEND, 8.0, -200.0, 200.0) / 100.0) as f32,
            tip: (at(FE_TIP, 55.0, 0.0, 100.0) / 100.0) as f32,
            lean: (at(FE_LEAN, 12.0, -90.0, 90.0) / 100.0) as f32,
            bare: (at(FE_BARE, 14.0, 0.0, 90.0) / 100.0) as f32,
        }
    }
    /// The quill's place at `u` of its length.
    #[inline(always)]
    fn quill(&self, u: f32) -> f32 {
        self.bend * self.long * u * u
    }
    /// Half the width of the vane at `u` (0 the root, 1 the tip) on one side of the quill.
    #[inline(always)]
    fn wide(&self, u: f32, side: f32) -> f32 {
        if u <= 0.0 || u >= 1.0 {
            return 0.0;
        }
        // It swells from the root, is widest past the middle and rounds off at the tip.
        let from = clamp((u - self.bare) / (0.62 - 0.3 * self.bare).max(0.05), 0.0, 1.0);
        let swell = from * (2.0 - from);
        let left = (1.0 - u) / (0.10 + 0.42 * (1.0 - self.tip));
        let end = if left >= 1.0 { 1.0 } else { (left * (2.0 - left)).max(0.0).powf(0.95 - 0.45 * self.tip) };
        self.half * swell * end * (1.0 + side * self.lean)
    }
}

pub(crate) unsafe extern "C" fn feather_inert(v: *const f32, n: i32) -> i32 {
    let v = values(v, n);
    i32::from(whole(v, FE_SHOW, 0) == 1 && value(v, FE_OPACITY, 100.0) <= 0.0)
}
pub(crate) unsafe extern "C" fn feather_reach(v: *const f32, n: i32, _: f64, context: *const Context) -> f64 {
    let v = values(v, n);
    let Some(c) = Context::read(context).filter(|c| c.box_width > 0.0 && c.box_height > 0.0) else { return 0.0 };
    let area = Rect { x: c.box_x, y: c.box_y, w: c.box_width, h: c.box_height };
    let f = Vane::of(v, &area, 1.0);
    let far = (0..=16).fold(0.0f64, |far, k| {
        let u = k as f32 / 16.0;
        [-1.0f32, 1.0].into_iter().fold(far, |far, side| {
            let (a, b) = (u * f.long, f.quill(u) + side * f.half * (1.0 + f.lean.abs()));
            let (x, y) = (f.x + f64::from(a * f.c - b * f.s), f.y + f64::from(a * f.s + b * f.c));
            [area.x - x, area.y - y, x - area.x - area.w, y - area.y - area.h].into_iter().fold(far, f64::max)
        })
    });
    reach_with(far, 2.0)
}
pub(crate) unsafe extern "C" fn feather_lies(v: *const f32, n: i32, context: *const Context, out: *mut f64) -> i32 {
    let Some((v, context)) = begin(v, n, context) else { return LIES_ANYWHERE };
    if clamp(whole(v, FE_SHOW, 0), 0, 1) == 1 {
        return LIES_ANYWHERE;
    }
    let scale = scale_of(&context);
    let f = Vane::of(v, &box_of(&context, 0, 0), scale);
    let quill = clamp(value(v, FE_QUILL, 3.0), 0.0, 400.0) * scale as f32 * 0.5;
    // From a little before its root to a little past its tip, on either side as far as
    // process() looks at it, and what it bends by between two of the places asked.
    const PARTS: i32 = 32;
    let end = 2.0 / f.long;
    let bow = (f.bend * f.long).abs() * (1.0 + 2.0 * end).powi(2) / (4 * PARTS * PARTS) as f32 + 1.0;
    let mut b = [f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY];
    for k in 0..=PARTS {
        let u = -end + (1.0 + 2.0 * end) * k as f32 / PARTS as f32;
        let aside = (f.half * (1.0 + f.lean.abs()) + quill + 2.0) * (2.0 * f.bend * u).hypot(1.0);
        for side in [-1.0f32, 1.0] {
            let (a, d) = (u * f.long, f.quill(u) + side * (aside + bow));
            let (x, y) = (f.x + f64::from(a * f.c - d * f.s), f.y + f64::from(a * f.s + d * f.c));
            b = [b[0].min(x), b[1].min(y), b[2].max(x), b[3].max(y)];
        }
    }
    lies_in(Some((b, LIES_BY_ITSELF)), out)
}
pub(crate) unsafe extern "C" fn feather_process(pixels: *mut c_void, width: i32, height: i32, stride: i32, v: *const f32, n: i32, context: *const Context) -> i32 {
    let Some((v, context)) = begin(v, n, context) else { return 1 };
    if width <= 0 || height <= 0 {
        return 0;
    }
    let area = box_of(&context, width, height);
    let scale = scale_of(&context);
    let f = Vane::of(v, &area, scale);
    let part = |at: usize, or: f32, most: f32| clamp(value(v, at, or), 0.0, most) / 100.0;
    let pixels_of = |at: usize, or: f32, most: f32| clamp(value(v, at, or), 0.0, most) * scale as f32;
    let colour = |at: usize, or: [f32; 4]| [0, 1, 2, 3].map(|k| clamp(value(v, at + k, or[k]), 0.0, 1.0));
    let (barbs, fine) = (part(FE_BARBS, 45.0, 200.0), pixels_of(FE_FINE, 5.0, 200.0).max(0.5));
    let slant = 1.0 / outline::radians(clamp(f64::from(value(v, FE_SLANT, 32.0)), 8.0, 80.0)).tan() as f32;
    let (splits, split) = (clamp(whole(v, FE_SPLITS, 3), 0, 40), part(FE_SPLIT, 50.0, 200.0));
    let down = part(FE_DOWN, 25.0, 200.0);
    let quill = pixels_of(FE_QUILL, 3.0, 400.0) * 0.5;
    let [from_colour, middle, to_colour] =
        [colour(FE_FROM, [0.01, 0.055, 0.04, 1.0]), colour(FE_MIDDLE, [0.035, 0.29, 0.215, 1.0]), colour(FE_TO, [0.25, 0.63, 0.40, 1.0])];
    let halfway = clamp(value(v, FE_HALFWAY, 62.0), 1.0, 99.0) / 100.0;
    let (line, edge) = (colour(FE_LINE, [0.80, 0.93, 0.62, 1.0]), colour(FE_EDGE, [1.0, 0.94, 0.56, 1.0]));
    let edge_wide = pixels_of(FE_EDGE_WIDE, 0.0, 400.0);
    let edge_side = clamp(whole(v, FE_EDGE_SIDE, 0), 0, 2);
    let seed = max(0, whole(v, FE_SEED, 1)) as u32;
    let opacity = part(FE_OPACITY, 100.0, 100.0);
    let over = clamp(whole(v, FE_SHOW, 0), 0, 1) == 1;
    // Where the barbs have come apart: how far along, on which side, how wide.
    let gaps: Vec<(f32, f32, f32)> = (0..splits)
        .map(|i| {
            let along = f.bare + (0.97 - f.bare) * ((i as f32 + 0.15 + 0.7 * chance(3 * i, seed ^ 0x51)) / splits.max(1) as f32).powf(0.75);
            (along * f.long, if chance(3 * i + 1, seed ^ 0x51) < 0.5 { 1.0 } else { -1.0 }, (0.25 + 0.75 * chance(3 * i + 2, seed ^ 0x51)) * split * 0.22 * f.half)
        })
        .collect();
    let rows = Pixels::new(pixels, stride);
    let wide = width as usize;
    let most = f.half * (1.0 + f.lean.abs()) + quill + 2.0;
    for_rows(&context, height, #[inline(always)] |begin, end| {
        for y in begin..end {
            // SAFETY: row y, this worker's.
            let row = unsafe { rows.floats(y, wide * 4) };
            let ry = (f64::from(y) + 0.5 - f.y) as f32;
            for (x, p) in row.chunks_exact_mut(4).enumerate() {
                if !over {
                    p.fill(0.0);
                }
                let rx = (x as f64 + 0.5 - f.x) as f32;
                // Along the feather and aside of its quill, in pixels.
                let a = rx * f.c + ry * f.s;
                if a < -2.0 || a > f.long + 2.0 {
                    continue;
                }
                let u = a / f.long;
                let steep = 2.0 * f.bend * u;
                let b = (-rx * f.s + ry * f.c - f.quill(u)) / (1.0 + steep * steep).sqrt();
                if b.abs() > most {
                    continue;
                }
                let side = if b >= 0.0 { 1.0 } else { -1.0 };
                let out = b.abs();
                let half = f.wide(u, side);
                // Which barb this is: they leave the quill slanting towards the tip.
                let barb = a - out * slant;
                let ragged = 1.0 - down * 0.10 * (1.0 + wander(barb / (fine * 1.7), seed ^ (side.to_bits() >> 31))) * (0.4 + 0.6 * (1.0 - u));
                let reach = half * ragged;
                let mut cover = clamp(reach - out + 0.5, 0.0, 1.0);
                if half < 0.5 {
                    cover *= half * 2.0;
                }
                for &(at, on, open) in &gaps {
                    if on == side && cover > 0.0 {
                        // It opens towards the edge.
                        let share = clamp((out / half.max(1.0) - 0.22) / 0.78, 0.0, 1.0);
                        let gap = open * share;
                        cover *= clamp((barb - at + 0.6 * out).abs() - gap + 0.5, 0.0, 1.0).max(1.0 - share * 4.0).min(1.0);
                    }
                }
                let t = clamp(u, 0.0, 1.0);
                let mut c = if t < halfway { mix(from_colour, middle, smooth01(t / halfway)) } else { mix(middle, to_colour, smooth01((t - halfway) / (1.0 - halfway))) };
                if cover > 0.0 && barbs > 0.0 {
                    // Fine lines, and broad bands that give them body.
                    let lines = wander(barb / fine * 2.0, seed ^ 0x77 ^ (side.to_bits() >> 31));
                    let bands = wander(barb / (fine * 9.0), seed ^ 0x99);
                    let light = 1.0 + barbs * (0.42 * lines + 0.28 * bands) * (0.35 + 0.65 * t);
                    let lift = barbs * 0.05 * (lines + 0.4).max(0.0) * t;
                    for (k, v) in c.iter_mut().take(3).enumerate() {
                        *v = clamp(*v * light + line[k] * lift, 0.0, 1.0);
                    }
                }
                if edge_wide > 0.0 && cover > 0.0 && (edge_side == 0 || (edge_side == 1) == (side < 0.0)) {
                    let glow = clamp(1.0 - (reach - out) / edge_wide, 0.0, 1.0);
                    c = mix(c, [edge[0], edge[1], edge[2], c[3]], glow * glow * edge[3] * smooth01((u - f.bare) / 0.5));
                }
                let mut alpha = cover * c[3];
                // The quill, thinner towards the tip, and bare below the vane.
                let thick = quill * (1.0 - 0.86 * t);
                let on_quill = clamp(thick - out + 0.5, 0.0, 1.0) * min(1.0, 2.0 * thick + 0.15) * f32::from(u8::from((0.0..=0.985).contains(&u))) * line[3];
                if on_quill > 0.0 {
                    let shine = 0.35 + 0.65 * t;
                    let q = [0, 1, 2].map(|k| c[k] + (line[k] - c[k]) * shine);
                    for k in 0..3 {
                        c[k] = (q[k] * on_quill + c[k] * alpha * (1.0 - on_quill)) / (on_quill + alpha * (1.0 - on_quill)).max(1e-6);
                    }
                    alpha = on_quill + alpha * (1.0 - on_quill);
                }
                let a = alpha * opacity;
                if a <= 0.0 {
                    continue;
                }
                let under = 1.0 - a;
                for k in 0..3 {
                    p[k] = c[k] * a + p[k] * under;
                }
                p[3] = a + p[3] * under;
            }
        }
    });
    0
}
pub(crate) unsafe extern "C" fn feather_controls(v: *const f32, n: i32, parameter: i32) -> u32 {
    let v = values(v, n);
    let off = match named(&FEATHER_PARAMETERS.0, parameter).to_bytes() {
        b"split" => whole(v, FE_SPLITS, 3) <= 0,
        b"fine" => value(v, FE_BARBS, 45.0) <= 0.0,
        b"edge" | b"edgeSide" => value(v, FE_EDGE_WIDE, 0.0) <= 0.0,
        _ => false,
    };
    if off { WFX_CONTROL_DIMMED } else { 0 }
}

pub(crate) static FEATHER_PARAMETERS: Shared<[Parameter; 30]> = Shared([
    point(c"root", c"Root", 50.0, 95.0, None),
    number(c"length", c"Length", 1.0, 20000.0, 400.0, 1.0, Some(c" px"), None),
    number(c"width", c"Width", 0.0, 20000.0, 90.0, 1.0, Some(c" px"), None),
    angle(c"turn", c"Turn", 0.0, None),
    number(c"bend", c"Bend", -200.0, 200.0, 8.0, 0.5, Some(c" %"), None),
    number(c"tip", c"Round Tip", 0.0, 100.0, 55.0, 1.0, Some(c" %"), None),
    number(c"lean", c"Wider on One Side", -90.0, 90.0, 12.0, 1.0, Some(c" %"), None),
    number(c"bare", c"Bare Quill", 0.0, 90.0, 14.0, 1.0, Some(c" %"), None),
    group(c"Barbs", false),
    number(c"barbs", c"Barbs", 0.0, 200.0, 45.0, 1.0, Some(c" %"), None),
    number(c"fine", c"Barb Width", 0.5, 200.0, 5.0, 0.1, Some(c" px"), None),
    number(c"slant", c"Slant", 8.0, 80.0, 32.0, 1.0, Some(c"°"), None),
    number(c"splits", c"Splits", 0.0, 40.0, 3.0, 1.0, None, None),
    number(c"split", c"Split Width", 0.0, 200.0, 50.0, 1.0, Some(c" %"), None),
    number(c"down", c"Ragged Edge", 0.0, 200.0, 25.0, 1.0, Some(c" %"), None),
    number(c"quill", c"Quill", 0.0, 400.0, 3.0, 0.1, Some(c" px"), None),
    group_end(),
    group(c"Colours", false),
    color(c"from", c"Root Colour", 0.01, 0.055, 0.04, 1.0),
    color(c"middle", c"Middle Colour", 0.035, 0.29, 0.215, 1.0),
    color(c"to", c"Tip Colour", 0.25, 0.63, 0.40, 1.0),
    number(c"halfway", c"Middle At", 1.0, 99.0, 62.0, 1.0, Some(c" %"), None),
    color(c"line", c"Quill Colour", 0.80, 0.93, 0.62, 1.0),
    color(c"edge", c"Edge Colour", 1.0, 0.94, 0.56, 1.0),
    number(c"edgeWidth", c"Lit Edge", 0.0, 400.0, 0.0, 0.5, Some(c" px"), None),
    choice(c"edgeSide", c"Edge Lit", c"Both Sides\nLeft Side\nRight Side", 3, 0),
    group_end(),
    number(c"seed", c"Seed", 0.0, 10000.0, 1.0, 1.0, None, None),
    number(c"opacity", c"Opacity", 0.0, 100.0, 100.0, 1.0, Some(c" %"), None),
    choice(c"show", c"Show", c"Alone\nOver the Layer", 2, 0),
]);
pub(crate) static FEATHER_HELP: Shared<[*const c_char; 30]> = Shared([
    c"Where the feather grows from".as_ptr(),
    c"How long it is, in layer pixels".as_ptr(),
    c"How wide it is, in layer pixels".as_ptr(),
    c"The way it points: 0 is up, 90 to the right".as_ptr(),
    c"How far its tip is carried aside, of its length".as_ptr(),
    c"How round its tip is: 0 runs to a point".as_ptr(),
    c"How much wider it is on one side of the quill than on the other".as_ptr(),
    c"How much of the quill is bare before the vane begins".as_ptr(),
    std::ptr::null(),
    c"How clearly the barbs are seen".as_ptr(),
    c"How wide a barb is, in layer pixels".as_ptr(),
    c"How far the barbs stand off the quill".as_ptr(),
    c"In how many places the barbs have come apart".as_ptr(),
    c"How wide those places gape".as_ptr(),
    c"How ragged the edge is".as_ptr(),
    c"How thick the quill is at the root, in layer pixels".as_ptr(),
    std::ptr::null(),
    std::ptr::null(),
    c"Its colour at the root".as_ptr(),
    c"Its colour on the way".as_ptr(),
    c"Its colour at the tip".as_ptr(),
    c"How far along the middle colour is".as_ptr(),
    c"The quill's colour; its alpha says how strongly it shows".as_ptr(),
    c"The colour of the light along its edge".as_ptr(),
    c"How far in from the edge that light reaches, in layer pixels; 0 for none".as_ptr(),
    c"Which edge the light is on, seen from the root".as_ptr(),
    std::ptr::null(),
    c"Another feather: other barbs, other splits".as_ptr(),
    c"How strongly it shows".as_ptr(),
    c"It alone, or it over the layer".as_ptr(),
]);
