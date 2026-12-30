// ---- Pulse Rings ------------------------------------------------------------------------
// Rings sent out from a point, one every 1 / Rate seconds, each growing and
// gone after its Life: circles, polygons or stars, glowing softly. Their
// strength can follow how loud the sound was when each went out.
use super::*;
use wavy_sdk::{angle, point, group, group_end, layer};

const PR_CENTRE: usize = 0;
const PR_RATE: usize = 2;
const PR_SPEED: usize = 3;
const PR_LIFE: usize = 4;
const PR_START: usize = 5;
const PR_SHAPE: usize = 6;
const PR_SIDES: usize = 7;
const PR_DEPTH: usize = 8;
const PR_ROTATION: usize = 9;
const PR_SPIN: usize = 10;
const PR_WIDTH: usize = 11;
const PR_THIN: usize = 12;
const PR_FADE_IN: usize = 13;
const PR_FADE_OUT: usize = 14;
const PR_COLOUR: usize = 15;
const PR_END_COLOUR: usize = PR_COLOUR + 4;
const PR_GLOW: usize = PR_END_COLOUR + 4;
const PR_GLOW_SIZE: usize = 24;
const PR_FOLLOW: usize = 25;
const PR_LAYER: usize = 26;
const PR_GATE: usize = 27;
const PR_DRAW: usize = 28;
const MOST_RINGS: i64 = 400;

/// How far from the Centre the largest ring's outline goes, in layer pixels.
fn rings_largest(v: &[f32]) -> f64 {
    clamp(f64::from(value(v, PR_START, 0.0)), 0.0, 4000.0)
        + clamp(f64::from(value(v, PR_SPEED, 250.0)), 0.0, 5000.0) * clamp(f64::from(value(v, PR_LIFE, 2.5)), 0.1, 20.0)
}
/// How far past its outline a ring's drawing goes: half its line and its glow.
fn rings_spread(v: &[f32]) -> f64 {
    let width = clamp(f64::from(value(v, PR_WIDTH, 6.0)), 0.0, 200.0);
    let glow = if value(v, PR_GLOW, 40.0) > 0.0 { clamp(f64::from(value(v, PR_GLOW_SIZE, 14.0)), 0.0, 400.0) } else { 0.0 };
    width * 0.5 + glow * 1.8 + 2.0
}
fn reach_of(v: &[f32]) -> f64 {
    (min(rings_spread(v), 4096.0) / 8.0).ceil() * 8.0
}
pub(crate) unsafe extern "C" fn rings_reach(v: *const f32, n: i32, _scale: f64) -> f64 {
    reach_of(values(v, n))
}
pub(crate) unsafe extern "C" fn rings_reach_with_data(v: *const f32, n: i32, _scale: f64, context: *const Context) -> f64 {
    let v = values(v, n);
    let Some(context) = Context::read(context).filter(|c| c.box_width > 0.0 && c.box_height > 0.0) else { return reach_of(v) };
    let area = Rect { x: context.box_x, y: context.box_y, w: context.box_width, h: context.box_height };
    let cx = area.x + f64::from(value(v, PR_CENTRE, 50.0)) / 100.0 * area.w;
    let cy = area.y + f64::from(value(v, PR_CENTRE + 1, 50.0)) / 100.0 * area.h;
    let r = rings_largest(v) + rings_spread(v);
    let past = max(max(max(max(0.0, area.x - (cx - r)), area.y - (cy - r)), cx + r - (area.x + area.w)), cy + r - (area.y + area.h));
    max(reach_of(v), (min(past, 4096.0) / 32.0).ceil() * 32.0)
}
fn first_colour(v: &[f32]) -> Colour {
    colour_at(v, PR_COLOUR, Colour { r: 1.0, g: 1.0, b: 1.0, a: 1.0 })
}
fn last_colour(v: &[f32]) -> Colour {
    colour_at(v, PR_END_COLOUR, Colour { r: 0.45, g: 0.8, b: 1.0, a: 1.0 })
}
pub(crate) unsafe extern "C" fn rings_inert(v: *const f32, n: i32) -> i32 {
    let v = values(v, n);
    if whole(v, PR_DRAW, 0) == 0 {
        return 0; // drawn alone, the layer's own picture goes: rings or none
    }
    let (a, b) = (first_colour(v), last_colour(v));
    i32::from(value(v, PR_RATE, 2.0) <= 0.0 || (a.a <= 0.0 && b.a <= 0.0))
}
pub(crate) unsafe extern "C" fn rings_varies(v: *const f32, n: i32) -> i32 {
    i32::from(value(values(v, n), PR_RATE, 2.0) > 0.0)
}
pub(crate) unsafe extern "C" fn rings_controls(v: *const f32, n: i32, parameter: i32) -> u32 {
    let v = values(v, n);
    let shape = whole(v, PR_SHAPE, 0);
    let follow = whole(v, PR_FOLLOW, 0);
    let hidden = |yes: bool| if yes { WFX_CONTROL_HIDDEN } else { 0 };
    let dimmed = |yes: bool| if yes { WFX_CONTROL_DIMMED } else { 0 };
    // By each control's place in the panel's list, its groups counted.
    match parameter {
        7 => hidden(shape == 0),
        8 => hidden(shape != 2),
        9 | 10 => dimmed(shape == 0),
        20 => dimmed(value(v, PR_GLOW, 40.0) <= 0.0),
        24 => hidden(follow != 2),
        25 => dimmed(follow == 0),
        _ => 0,
    }
}
/// How far (px, py) lies from the segment from (ax, ay) to (bx, by).
#[inline(always)]
fn segment_gap(px: f64, py: f64, ax: f64, ay: f64, bx: f64, by: f64) -> f64 {
    let (dx, dy) = (bx - ax, by - ay);
    let l2 = dx * dx + dy * dy;
    let t = if l2 > 0.0 { clamp(((px - ax) * dx + (py - ay) * dy) / l2, 0.0, 1.0) } else { 0.0 };
    (px - ax - t * dx).hypot(py - ay - t * dy)
}
struct Ring {
    radius: f64,
    half: f64,
    sigma: f64,
    turn: f64, // raster pixels; turn in radians
    r: f32,
    g: f32,
    b: f32,
    line: f32,
    glow: f32,
    lo2: f64,
    hi2: f64,
}
pub(crate) unsafe extern "C" fn rings_process(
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
    let draw = clamp(whole(v, PR_DRAW, 0), 0, 2);
    let rate = clamp(f64::from(value(v, PR_RATE, 2.0)), 0.0, 30.0);
    let speed = clamp(f64::from(value(v, PR_SPEED, 250.0)), 0.0, 5000.0);
    let life = clamp(f64::from(value(v, PR_LIFE, 2.5)), 0.1, 20.0);
    let start = clamp(f64::from(value(v, PR_START, 0.0)), 0.0, 4000.0);
    let shape = clamp(whole(v, PR_SHAPE, 0), 0, 2);
    let sides = clamp(whole(v, PR_SIDES, 6), 3, 32);
    let inner = 1.0 - clamp(f64::from(value(v, PR_DEPTH, 50.0)), 5.0, 95.0) / 100.0; // a star's inner corners
    let rotation = f64::from(value(v, PR_ROTATION, 0.0));
    let spin = clamp(f64::from(value(v, PR_SPIN, 0.0)), -1440.0, 1440.0);
    let line_width = clamp(f64::from(value(v, PR_WIDTH, 6.0)), 0.0, 200.0);
    let thin = clamp(f64::from(value(v, PR_THIN, 50.0)), 0.0, 100.0) / 100.0;
    let fade_in = clamp(f64::from(value(v, PR_FADE_IN, 10.0)), 0.0, 100.0) / 100.0;
    let fade_out = clamp(f64::from(value(v, PR_FADE_OUT, 70.0)), 0.0, 100.0) / 100.0;
    let (first, last) = (first_colour(v), last_colour(v));
    let glow = clamp(f64::from(value(v, PR_GLOW, 40.0)), 0.0, 200.0) / 100.0;
    let glow_size = clamp(f64::from(value(v, PR_GLOW_SIZE, 14.0)), 0.0, 400.0);
    let follow = clamp(whole(v, PR_FOLLOW, 0), 0, 2);
    let sound_layer = if follow == 2 { whole(v, PR_LAYER, -1) } else { -1 };
    let gate = clamp(f64::from(value(v, PR_GATE, 20.0)), 0.0, 100.0) / 100.0;
    let hears = if follow > 0 && !(follow == 2 && sound_layer < 0) { context.sound } else { None };
    let now = context.seconds;
    // How loud the sound was `offset` seconds from the moment drawn, 0..1.
    let loudness = |offset: f64| -> f32 {
        let Some(sound) = hears else { return 0.0 };
        let request = SoundRequest {
            struct_size: std::mem::size_of::<SoundRequest>() as u32,
            kind: WFX_SOUND_LEVEL,
            layer: sound_layer,
            reserved: 0,
            offset,
            span: 0.05,
            low_hz: 0.0,
            high_hz: 0.0,
            range: 48.0,
            tilt: 0.0,
            fall: 0.0,
        };
        let mut level = 0.0f32;
        if sound(raw, &request, &mut level, 1) > 0 && level.is_finite() {
            clamp(level, 0.0, 1.0)
        } else {
            0.0
        }
    };
    // The rings out at this moment, the oldest first so the newest lies on top.
    let mut rings: Vec<Ring> = Vec::new();
    if rate > 0.0 && now >= 0.0 && now.is_finite() {
        let newest = (now * rate + 1e-9).floor() as i64;
        let oldest = max(max(0i64, (((now - life) * rate).floor() as i64).saturating_add(1)), newest.saturating_sub(MOST_RINGS - 1));
        // A star's edge comes nearest the Centre somewhere along it.
        let h = PI / f64::from(sides);
        let star_nearest = segment_gap(0.0, 0.0, 1.0, 0.0, inner * h.cos(), inner * h.sin());
        let ease = |t: f64| {
            let t = clamp(t, 0.0, 1.0);
            t * t * (3.0 - 2.0 * t)
        };
        for k in oldest..=newest {
            let born = k as f64 / rate;
            let age = now - born;
            if age < 0.0 || age >= life {
                continue;
            }
            let u = age / life;
            let mut strength = 1.0f64;
            if follow > 0 {
                let heard = if hears.is_some() { f64::from(loudness(born - now)) } else { 0.0 };
                strength = if gate >= 1.0 { 0.0 } else { clamp((heard - gate) / (1.0 - gate), 0.0, 1.0) };
            }
            let fade = (if fade_in > 0.0 { ease(u / fade_in) } else { 1.0 }) * (if fade_out > 0.0 { ease((1.0 - u) / fade_out) } else { 1.0 });
            let mix = u as f32;
            let line = (fade * strength) as f32 * (first.a + (last.a - first.a) * mix);
            let mut ring = Ring {
                radius: (start + speed * age) * scale,
                half: line_width * (1.0 - thin * u) * scale * 0.5,
                sigma: max(0.5, glow_size * scale / 2.5),
                turn: (rotation + spin * age) * PI / 180.0,
                r: first.r + (last.r - first.r) * mix,
                g: first.g + (last.g - first.g) * mix,
                b: first.b + (last.b - first.b) * mix,
                line,
                glow: if glow_size > 0.0 { glow as f32 * line } else { 0.0 },
                lo2: 0.0,
                hi2: 0.0,
            };
            if !(ring.line > 0.0) {
                continue;
            }
            let nearest = if shape == 0 {
                ring.radius
            } else if shape == 1 {
                ring.radius * (PI / f64::from(sides)).cos()
            } else {
                ring.radius * star_nearest
            };
            let margin = ring.half + (if ring.glow > 0.0 { ring.sigma * 4.5 } else { 0.0 }) + 1.0;
            let lo = max(0.0, nearest - margin);
            let hi = ring.radius + margin;
            ring.lo2 = lo * lo;
            ring.hi2 = hi * hi;
            rings.push(ring);
        }
    }
    if rings.is_empty() && draw != 0 {
        return 0;
    }
    let cx = area.x + f64::from(value(v, PR_CENTRE, 50.0)) / 100.0 * area.w - f64::from(place.x);
    let cy = area.y + f64::from(value(v, PR_CENTRE + 1, 50.0)) / 100.0 * area.h - f64::from(place.y);
    let sector = 2.0 * PI / f64::from(sides);
    let apothem = (PI / f64::from(sides)).cos();
    let half = PI / f64::from(sides);
    let (ch, sh, c2, s2) = (half.cos(), half.sin(), (2.0 * half).cos(), (2.0 * half).sin());
    let rows = Pixels::new(pixels, stride);
    each_row(rows, width, height, &context, #[inline(always)] |y, p| {
        let dy = f64::from(y) + 0.5 - cy;
        for (x, o) in p.chunks_exact_mut(4).enumerate() {
            let dx = x as f64 + 0.5 - cx;
            let r2 = dx * dx + dy * dy;
            let (mut ar, mut ag, mut ab, mut aa) = (0.0f32, 0.0f32, 0.0f32, 0.0f32); // premultiplied
            let (mut r, mut theta) = (-1.0f64, 0.0f64);
            for ring in &rings {
                if r2 < ring.lo2 || r2 > ring.hi2 {
                    continue;
                }
                if r < 0.0 {
                    r = r2.sqrt();
                    theta = dy.atan2(dx);
                }
                let d = if shape == 0 {
                    (r - ring.radius).abs()
                } else {
                    // Round from the first corner, which points straight up.
                    let mut rel = theta - ring.turn + PI * 0.5;
                    rel -= 2.0 * PI * (rel / (2.0 * PI)).floor();
                    if shape == 1 {
                        // Square to the side of this corner's sector.
                        let within = rel - sector * (rel / sector).floor();
                        (r * (within - sector * 0.5).cos() - ring.radius * apothem).abs()
                    } else {
                        // Between a corner and the next, and the edges either side.
                        let j = min(2 * sides - 1, trunc_f64_i32(rel / half));
                        let phi = rel - f64::from(j) * half;
                        let a = (if j % 2 == 0 { 1.0 } else { inner }) * ring.radius;
                        let b = (if j % 2 == 0 { inner } else { 1.0 }) * ring.radius;
                        let (px, py) = (r * phi.cos(), r * phi.sin());
                        min(
                            min(
                                segment_gap(px, py, b * ch, -b * sh, a, 0.0),
                                segment_gap(px, py, a, 0.0, b * ch, b * sh),
                            ),
                            segment_gap(px, py, b * ch, b * sh, a * c2, a * s2),
                        )
                    }
                };
                let cover = clamp(ring.half + 0.5 - d, 0.0, 1.0) * min(1.0, ring.half * 2.0);
                let mut alpha = f64::from(ring.line) * cover;
                if ring.glow > 0.0 {
                    let e = max(0.0, d - ring.half) / ring.sigma;
                    alpha += (1.0 - cover) * min(1.0, f64::from(ring.glow) * (-0.5 * e * e).exp());
                }
                if !(alpha > 0.0) {
                    continue;
                }
                let k = min(alpha, 1.0) as f32;
                ar = ar * (1.0 - k) + ring.r * k;
                ag = ag * (1.0 - k) + ring.g * k;
                ab = ab * (1.0 - k) + ring.b * k;
                aa = aa * (1.0 - k) + k;
            }
            if draw == 0 {
                o[0] = ar;
                o[1] = ag;
                o[2] = ab;
                o[3] = aa;
            } else if draw == 1 {
                let keep = 1.0 - aa;
                o[0] = ar + o[0] * keep;
                o[1] = ag + o[1] * keep;
                o[2] = ab + o[2] * keep;
                o[3] = aa + o[3] * keep;
            } else {
                let keep = 1.0 - clamp(o[3], 0.0, 1.0);
                o[0] += ar * keep;
                o[1] += ag * keep;
                o[2] += ab * keep;
                o[3] += aa * keep;
            }
        }
    });
    0
}

pub(crate) static RINGS_PARAMETERS: Shared<[Parameter; 28]> = Shared([
    point(c"centre", c"Centre", 50.0, 50.0, None),
    number(c"rate", c"Rings per Second", 0.0, 30.0, 2.0, 0.1, None, None),
    number(c"speed", c"Speed", 0.0, 5000.0, 250.0, 1.0, Some(c" px/s"), None),
    number(c"life", c"Life", 0.1, 20.0, 2.5, 0.05, Some(c" s"), None),
    number(c"start", c"Start Size", 0.0, 4000.0, 0.0, 1.0, Some(c" px"), None),
    group(c"Shape", false),
    choice(c"shape", c"Shape", c"Circle\nPolygon\nStar", 3, 0),
    number(c"sides", c"Sides", 3.0, 32.0, 6.0, 1.0, None, None),
    number(c"depth", c"Star Depth", 5.0, 95.0, 50.0, 1.0, Some(c" %"), None),
    angle(c"rotation", c"Rotation", 0.0, None),
    number(c"spin", c"Spin", -1440.0, 1440.0, 0.0, 1.0, Some(c"°/s"), None),
    number(c"width", c"Line Width", 0.0, 200.0, 6.0, 0.5, Some(c" px"), None),
    number(c"thin", c"Thin Out", 0.0, 100.0, 50.0, 1.0, Some(c" %"), None),
    group_end(),
    group(c"Colour", false),
    number(c"fadeIn", c"Fade In", 0.0, 100.0, 10.0, 1.0, Some(c" %"), None),
    number(c"fadeOut", c"Fade Out", 0.0, 100.0, 70.0, 1.0, Some(c" %"), None),
    color(c"color", c"Colour", 1.0, 1.0, 1.0, 1.0),
    color(c"endColor", c"End Colour", 0.45, 0.8, 1.0, 1.0),
    number(c"glow", c"Glow", 0.0, 200.0, 40.0, 1.0, Some(c" %"), None),
    number(c"glowSize", c"Glow Size", 0.0, 400.0, 14.0, 0.5, Some(c" px"), None),
    group_end(),
    group(c"Sound", false),
    choice(c"follow", c"Strength", c"Steady\nEvery Audio Layer\nOne Layer", 3, 0),
    layer(c"audioLayer", c"Audio Layer", None),
    number(c"gate", c"Ignore Below", 0.0, 100.0, 20.0, 1.0, Some(c" %"), None),
    group_end(),
    choice(c"draw", c"Draw", c"Rings Only\nOver the Layer\nBehind the Layer", 3, 0),
]);
pub(crate) static RINGS_HELP: Shared<[*const c_char; 28]> = Shared([
    c"Where the rings start from (Pick it in the viewer)".as_ptr(),
    c"How many rings go out each second".as_ptr(),
    c"How fast a ring grows, in layer pixels a second".as_ptr(),
    c"How long a ring lasts before it is gone".as_ptr(),
    c"How big a ring is when it goes out".as_ptr(),
    std::ptr::null(),
    c"Circle, a polygon with straight sides and sharp corners, or a star".as_ptr(),
    c"How many sides (or points) the shape has".as_ptr(),
    c"How deep a star's points are cut: more for spikier points".as_ptr(),
    c"Which way the shape faces as it goes out".as_ptr(),
    c"How fast each ring turns as it grows".as_ptr(),
    c"How thick a ring's line is when it goes out".as_ptr(),
    c"How much thinner the line grows by the end of its life".as_ptr(),
    std::ptr::null(),
    std::ptr::null(),
    c"How much of its life a ring takes to fade in".as_ptr(),
    c"How much of its life a ring takes to fade away at the end".as_ptr(),
    c"A ring's colour when it goes out".as_ptr(),
    c"A ring's colour at the end of its life; it changes on the way".as_ptr(),
    c"How bright the soft glow round each line is".as_ptr(),
    c"How far the glow reaches".as_ptr(),
    std::ptr::null(),
    std::ptr::null(),
    c"Steady: every ring as strong as the next. Every Audio Layer: each as strong as the Main was loud when it went out. One Layer: as loud as a layer picked below".as_ptr(),
    c"The layer whose sound sets the rings' strength: a song, or a drum part kept silent to drive the picture".as_ptr(),
    c"Sound quieter than this sends out no ring at all, so only the hits do".as_ptr(),
    std::ptr::null(),
    c"Rings Only: the layer's own picture goes. Over the Layer or Behind the Layer keeps it".as_ptr(),
]);
