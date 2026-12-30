// ---- Star Field --------------------------------------------------------------------
// Stars over the layer's box, in one of two ways.
//
// Fly Through: the field comes at the viewer from Center. Every star keeps its
// place across the field and only comes nearer: far off it is a faint dot near
// Center; as it nears it grows, brightens and sweeps outward ever faster, and
// once past the viewer it starts again far off. Spin turns the field about
// Center as it comes.
//
// Drift: stars sliding across the box in Direction, the near ones bigger,
// faster and brighter than the far ones (Depth); at Speed 0 a still sky.
//
// Either way Streak Length draws each star as the line it has just travelled,
// and every star twinkles, takes a tint of its own (blue white to orange, as
// far as Colour Variation lets it) and a soft glow. As with Rain and Snow,
// where every star is follows from the values and the time alone.
use super::*;

const SF_MOTION: usize = 0;
const SF_AMOUNT: usize = 1;
const SF_SIZE: usize = 2;
const SF_VARIATION: usize = 3;
const SF_SPEED: usize = 4;
const SF_DIRECTION: usize = 5;
const SF_CENTRE: usize = 6;
const SF_SPIN: usize = SF_CENTRE + 2;
const SF_STREAK: usize = SF_SPIN + 1;
const SF_DEPTH: usize = SF_STREAK + 1;
const SF_GLOW: usize = SF_DEPTH + 1;
const SF_COLOUR: usize = SF_GLOW + 1;
const SF_TINT: usize = SF_COLOUR + 4;
const SF_OPACITY: usize = SF_TINT + 1;
const SF_TWINKLE: usize = SF_OPACITY + 1;
const SF_TWINKLE_RATE: usize = SF_TWINKLE + 1;
const SF_SEED: usize = SF_TWINKLE_RATE + 1;
const SF_ALONE: usize = SF_SEED + 1;
// The controls' own places, the group and its end counted, for star_controls().
const SP_DIRECTION: i32 = 5;
const SP_CENTRE: i32 = 6;
const SP_SPIN: i32 = 7;
const SP_DEPTH: i32 = 9;
const SP_TWINKLE_RATE: i32 = 16;
/// One star at the moment drawn: a line from its tail to its head (a dot
/// where they meet), its half width, how much of it shows, its colour, and its
/// glow's strength and reach.
#[derive(Clone, Copy)]
struct Star {
    hx: f64,
    hy: f64,
    tx: f64,
    ty: f64,
    half: f32,
    light: f32,
    glow: f32,
    glow_reach: f32,
    soft: f32,
    colour: Colour,
    streaked: bool,
    left: f64,
    top: f64,
    right: f64,
    bottom: f64,
}
/// The nearest a star comes in Fly Through, the farthest being 1: it ends 25
/// times as far from Center as it began, and 25 times the size.
const STAR_NEAR: f64 = 0.04;

pub(crate) unsafe extern "C" fn star_inert(v: *const f32, n: i32) -> i32 {
    let v = values(v, n);
    if value(v, SF_ALONE, 0.0) > 0.5 {
        return 0;
    }
    i32::from(whole(v, SF_AMOUNT, 1500) <= 0 || divided(v, SF_OPACITY, 100.0, 100.0) <= 0.0 || value(v, SF_COLOUR + 3, 1.0) <= 0.0)
}
pub(crate) unsafe extern "C" fn star_varies(v: *const f32, n: i32) -> i32 {
    let v = values(v, n);
    if whole(v, SF_AMOUNT, 1500) <= 0 {
        return 0;
    }
    let fly = whole(v, SF_MOTION, 0) == 0;
    i32::from(
        value(v, SF_SPEED, 40.0).abs() > 1e-6
            || (fly && value(v, SF_SPIN, 0.0).abs() > 1e-6)
            || (value(v, SF_TWINKLE, 30.0) > 0.0 && value(v, SF_TWINKLE_RATE, 2.0).abs() > 1e-6),
    )
}
pub(crate) unsafe extern "C" fn star_controls(v: *const f32, n: i32, parameter: i32) -> u32 {
    let v = values(v, n);
    let fly = whole(v, SF_MOTION, 0) == 0;
    match parameter {
        SP_DIRECTION | SP_DEPTH => {
            if fly {
                WFX_CONTROL_HIDDEN
            } else {
                0
            }
        }
        SP_CENTRE | SP_SPIN => {
            if fly {
                0
            } else {
                WFX_CONTROL_HIDDEN
            }
        }
        SP_TWINKLE_RATE => {
            if value(v, SF_TWINKLE, 30.0) <= 0.0 {
                WFX_CONTROL_DIMMED
            } else {
                0
            }
        }
        _ => 0,
    }
}
/// A star's own colour, one of four: blue white, white, yellow white, orange.
fn star_tint(pick: f32) -> Colour {
    if pick < 0.3 {
        return Colour { r: 0.72, g: 0.82, b: 1.0, a: 1.0 };
    }
    if pick < 0.55 {
        return Colour { r: 1.0, g: 1.0, b: 1.0, a: 1.0 };
    }
    if pick < 0.8 {
        return Colour { r: 1.0, g: 0.94, b: 0.78, a: 1.0 };
    }
    Colour { r: 1.0, g: 0.76, b: 0.52, a: 1.0 }
}
pub(crate) fn star_ease(t: f64) -> f64 {
    let t = clamp(t, 0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}
fn star_list(v: &[f32], context: &Context, area: &Rect) -> Vec<Star> {
    let mut stars: Vec<Star> = Vec::new();
    let amount = clamp(whole(v, SF_AMOUNT, 1500), 0, 50000);
    let opacity = clamp(divided(v, SF_OPACITY, 100.0, 100.0), 0.0, 1.0);
    let colour = colour_at(v, SF_COLOUR, Colour { r: 1.0, g: 1.0, b: 1.0, a: 1.0 });
    if amount <= 0 || opacity * colour.a <= 0.0 || area.w < 1.0 || area.h < 1.0 {
        return stars;
    }
    let fly = whole(v, SF_MOTION, 0) == 0;
    let scale = scale_of(context);
    // The biggest star's half width: the nearest in Fly Through, the near layer in Drift.
    let largest = clamp(f64::from(value(v, SF_SIZE, 8.0)), 0.2, 200.0) * scale / 2.0;
    let variation = f64::from(clamp(divided(v, SF_VARIATION, 70.0, 100.0), 0.0, 1.0));
    // Trips a second through the field in Fly Through; in Drift, quarters of the box.
    let speed = f64::from(clamp(divided(v, SF_SPEED, 40.0, 100.0), -5.0, 5.0));
    // How long ago the tail of a streak was where it is: .3 s at 100%.
    let streak = f64::from(clamp(divided(v, SF_STREAK, 0.0, 100.0), 0.0, 1.0)) * 0.3;
    let depth = f64::from(clamp(divided(v, SF_DEPTH, 60.0, 100.0), 0.0, 1.0));
    let glow = clamp(divided(v, SF_GLOW, 15.0, 100.0), 0.0, 1.0);
    let tint = clamp(divided(v, SF_TINT, 35.0, 100.0), 0.0, 1.0);
    let twinkle = clamp(divided(v, SF_TWINKLE, 30.0, 100.0), 0.0, 1.0);
    let twinkle_rate = clamp(f64::from(value(v, SF_TWINKLE_RATE, 2.0)), -50.0, 50.0);
    let seed = scramble((max(0, whole(v, SF_SEED, 1)) as u32).wrapping_mul(4099).wrapping_add(17));
    let seconds = context.seconds;
    let box_right = area.x + area.w;
    let box_bottom = area.y + area.h;
    // Fly Through: Center, how far out across the field the stars are laid,
    // and the field's turn. Far off they lie within the middle two fifths of
    // the way to the box's farthest corner and fill the box by the time they
    // are two fifths as far: most stars cross the picture on their way past.
    let cx = area.x + area.w * f64::from(value(v, SF_CENTRE, 50.0)) / 100.0;
    let cy = area.y + area.h * f64::from(value(v, SF_CENTRE + 1, 50.0)) / 100.0;
    let across = 0.4
        * max(
            max(
                max(max((area.x - cx).hypot(area.y - cy), (box_right - cx).hypot(area.y - cy)), (area.x - cx).hypot(box_bottom - cy)),
                (box_right - cx).hypot(box_bottom - cy),
            ),
            1.0,
        );
    let spin = clamp(f64::from(value(v, SF_SPIN, 0.0)), -3600.0, 3600.0) * PI / 180.0;
    // Drift: the way the stars slide, the nearest going a quarter of the box's
    // longer side a second at 100% (a sky drifts slowly), and the room round
    // the box they wrap through.
    let direction = f64::from(value(v, SF_DIRECTION, 90.0)) * PI / 180.0;
    let dir_x = direction.sin();
    let dir_y = -direction.cos();
    let drift = speed * 0.25 * max(area.w, area.h);
    // The room holds the longest streak, so that a longer or shorter one moves
    // no star.
    let pad = max(largest, 0.5) * 4.0 + 4.0 + drift.abs() * 0.3;
    let period_x = area.w + 2.0 * pad;
    let period_y = area.h + 2.0 * pad;
    // Each star's size: most of them small, a few as big as Size, the more so
    // the more Size Variation.
    let sized = |id: u32| {
        let pick = f64::from(hashed(seed, id, 5));
        1.0 - variation * (1.0 - pick * pick * pick)
    };
    stars.reserve(min(amount, 20000) as usize);
    for i in 0..amount {
        let id = i as u32;
        let (hx, hy, mut tx, mut ty, radius, bright);
        if fly {
            // Its place across the field, and how far along its trip it is: 0 far
            // off, 1 nearest.
            let ax = (f64::from(hashed(seed, id, 2)) * 2.0 - 1.0) * across;
            let ay = (f64::from(hashed(seed, id, 3)) * 2.0 - 1.0) * across;
            let along = wrapped(f64::from(hashed(seed, id, 4)) + speed * seconds, 1.0);
            let place_at = |u: f64, t: f64| {
                let z = 1.0 - u * (1.0 - STAR_NEAR);
                let turn = spin * t;
                let c = turn.cos();
                let s = turn.sin();
                (cx + (ax * c - ay * s) / z, cy + (ax * s + ay * c) / z)
            };
            (hx, hy) = place_at(along, seconds);
            tx = hx;
            ty = hy;
            // The tail: where it was a streak's time ago, on this trip.
            let back = clamp(along - speed * streak, 0.0, 1.0);
            if streak > 0.0 && back != along {
                (tx, ty) = place_at(back, seconds - (along - back) / speed);
            }
            let nearness = STAR_NEAR / (1.0 - along * (1.0 - STAR_NEAR));
            // Far off every star is a small point, not a speck too small to see; it
            // grows from a seventh of the way in.
            radius = largest * max(nearness, 0.15) * sized(id);
            // In from nothing far off, out to nothing as it passes; the far ones fainter.
            bright = star_ease(along / 0.12) * star_ease((1.0 - along) / 0.05) * (0.75 + 0.25 * min(1.0, nearness * 4.0));
        } else {
            let closeness = f64::from(hashed(seed, id, 1));
            let nearness = 1.0 - depth * (1.0 - closeness) * 0.75;
            radius = largest * nearness * sized(id);
            let travel = drift * (0.35 + 0.65 * nearness);
            hx = area.x - pad + wrapped(f64::from(hashed(seed, id, 2)) * period_x + travel * dir_x * seconds, period_x);
            hy = area.y - pad + wrapped(f64::from(hashed(seed, id, 3)) * period_y + travel * dir_y * seconds, period_y);
            tx = hx - travel * dir_x * streak;
            ty = hy - travel * dir_y * streak;
            bright = 0.45 + 0.55 * nearness;
        }
        if !(bright > 0.0) {
            continue;
        }
        // A star smaller than a pixel is drawn a pixel wide and fainter, but a far
        // star still shows as a point of light.
        let half = max(radius, 0.5) as f32;
        let soft = clamp((half - 1.5) / 2.5, 0.0, 1.0);
        let glow_reach = if glow > 0.0 { half * 3.0 + 1.5 } else { 0.0 };
        let reach = f64::from(max(half + 1.0, glow_reach)) + 1.0;
        let left = min(hx, tx) - reach;
        let right = max(hx, tx) + reach;
        let top = min(hy, ty) - reach;
        let bottom = max(hy, ty) + reach;
        // Wholly outside the box: nothing of it shows.
        if right < area.x || left > box_right || bottom < area.y || top > box_bottom {
            continue;
        }
        let small = clamp(radius / 0.3, 0.7, 1.0);
        let wave = 0.5
            + 0.5 * (2.0 * PI * (twinkle_rate * (0.6 + 0.8 * f64::from(hashed(seed, id, 7))) * seconds + f64::from(hashed(seed, id, 6)))).sin();
        let light = (f64::from(opacity * colour.a) * bright * small * (0.6 + 0.4 * f64::from(hashed(seed, id, 9))) * (1.0 - f64::from(twinkle) * wave))
            as f32;
        if !(light > 0.0) {
            continue;
        }
        let pick = star_tint(hashed(seed, id, 8));
        stars.push(Star {
            hx,
            hy,
            tx,
            ty,
            half,
            light,
            glow: glow * 0.6,
            glow_reach,
            soft,
            colour: Colour {
                r: colour.r * (1.0 - tint + tint * pick.r),
                g: colour.g * (1.0 - tint + tint * pick.g),
                b: colour.b * (1.0 - tint + tint * pick.b),
                a: 1.0,
            },
            streaked: (hx - tx).hypot(hy - ty) > 1e-6,
            left,
            top,
            right,
            bottom,
        });
    }
    stars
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
    let Some((v, context)) = begin(v, n, context) else {
        return 1;
    };
    let alone = value(v, SF_ALONE, 0.0) > 0.5;
    let area = box_of(&context, width, height);
    let stars = star_list(v, &context, &area);
    let place = raster_place(&context, width, height);
    let rows = Pixels::new(pixels, stride);
    // Nothing outside the box: the stars keep to the layer's own picture.
    let (box_left, box_top, box_right, box_bottom) = (area.x, area.y, area.x + area.w, area.y + area.h);
    let w = width as usize;
    for_rows(&context, height, #[inline(always)] |begin, end| {
        if alone {
            // SAFETY: these rows are this worker's alone.
            unsafe { clear_rows(&rows, width, begin, end) };
        }
        let top = f64::from(place.y + begin);
        let bottom = f64::from(place.y + end);
        for s in &stars {
            if s.bottom < top || s.top > bottom {
                continue;
            }
            let (ax, ay, bx, by) = (s.tx, s.ty, s.hx - s.tx, s.hy - s.ty);
            let length_squared = bx * bx + by * by;
            let y0 = max(begin, trunc_f64_i32(max(s.top, box_top).floor()) - place.y);
            let y1 = min(end - 1, trunc_f64_i32(min(s.bottom, box_bottom).ceil()) - place.y);
            let x0 = max(0, trunc_f64_i32(max(s.left, box_left).floor()) - place.x);
            let x1 = min(width - 1, trunc_f64_i32(min(s.right, box_right).ceil()) - place.x);
            // How far from its line a pixel can be lit, and the line's length: a
            // slanting streak's box is mostly dark, so each row is walked only
            // where it passes within that reach of the line.
            let reach = f64::from(max(s.half + 1.0, s.glow_reach)) + 1.0;
            let length = length_squared.sqrt();
            let slanting = s.streaked && by.abs() > 1e-6;
            for y in y0..=y1 {
                let py = f64::from(place.y + y) + 0.5;
                if py < box_top || py > box_bottom {
                    continue;
                }
                let mut from = x0;
                let mut to = x1;
                if slanting {
                    // Kept to the row before turning to whole numbers: a line nearly
                    // along the row crosses it far off.
                    let cross = ax + (py - ay) * bx / by - f64::from(place.x);
                    let spread = reach * length / by.abs();
                    from = max(from, trunc_f64_i32(clamp((cross - spread).floor(), -1.0, f64::from(width))));
                    to = min(to, trunc_f64_i32(clamp((cross + spread).ceil(), -1.0, f64::from(width))));
                }
                // SAFETY: row y of the picture, this worker's alone.
                let p = unsafe { rows.floats(y, w * 4) };
                for x in from..=to {
                    let px = f64::from(place.x + x) + 0.5;
                    if px < box_left || px > box_right {
                        continue;
                    }
                    // Along the line, 0 at its tail and 1 at its head, and how far off it.
                    let mut t = if length_squared > 1e-12 { ((px - ax) * bx + (py - ay) * by) / length_squared } else { 1.0 };
                    t = clamp(t, 0.0, 1.0);
                    let ox = px - (ax + bx * t);
                    let oy = py - (ay + by * t);
                    let off = (ox * ox + oy * oy).sqrt() as f32;
                    // A small star is a sharp point; a big one is brightest in its
                    // middle and fades to its edge, not a flat disc.
                    let disc = clamp(s.half + 0.5 - off, 0.0, 1.0);
                    let u = min(off / (s.half + 0.5), 1.0);
                    let bump = 1.0 - u * u * (3.0 - 2.0 * u);
                    let core = disc + (bump - disc) * s.soft;
                    let mut halo = 0.0f32;
                    if s.glow_reach > 0.0 && off < s.glow_reach {
                        let k = 1.0 - off / s.glow_reach;
                        halo = s.glow * k * k;
                    }
                    let cover = core + (1.0 - core) * halo;
                    if cover <= 0.0 {
                        continue;
                    }
                    lay_over(
                        &mut p[x as usize * 4..x as usize * 4 + 4],
                        &s.colour,
                        cover * s.light * (if s.streaked { 0.25 + 0.75 * t as f32 } else { 1.0 }),
                    );
                }
            }
        }
    });
    0
}
pub(crate) static STAR_PARAMETERS: Shared<[Parameter; 20]> = Shared([
    choice(c"motion", c"Motion", c"Fly Through\nDrift", 2, 0),
    number(c"amount", c"Stars", 0.0, 50000.0, 1500.0, 10.0, None, None),
    number(c"size", c"Size", 0.2, 200.0, 8.0, 0.1, Some(c" px"), None),
    number(c"variation", c"Size Variation", 0.0, 100.0, 70.0, 1.0, Some(c" %"), None),
    number(c"speed", c"Speed", -500.0, 500.0, 40.0, 1.0, Some(c" %/s"), None),
    angle(c"direction", c"Direction", 90.0, None),
    point(c"center", c"Center", 50.0, 50.0, None),
    number(c"spin", c"Spin", -3600.0, 3600.0, 0.0, 1.0, Some(c"°/s"), None),
    number(c"streak", c"Streak Length", 0.0, 100.0, 0.0, 1.0, Some(c" %"), None),
    number(c"depth", c"Depth", 0.0, 100.0, 60.0, 1.0, Some(c" %"), None),
    number(c"glow", c"Glow", 0.0, 100.0, 15.0, 1.0, Some(c" %"), None),
    color(c"color", c"Colour", 1.0, 1.0, 1.0, 1.0),
    number(c"tint", c"Colour Variation", 0.0, 100.0, 35.0, 1.0, Some(c" %"), None),
    number(c"opacity", c"Opacity", 0.0, 100.0, 100.0, 1.0, Some(c" %"), None),
    group(c"Twinkle", false),
    number(c"twinkle", c"Twinkle", 0.0, 100.0, 30.0, 1.0, Some(c" %"), None),
    number(c"twinkleRate", c"Twinkle Speed", 0.0, 50.0, 2.0, 0.1, Some(c" /s"), None),
    group_end(),
    number(c"seed", c"Seed", 0.0, 100000.0, 1.0, 1.0, None, None),
    toggle(c"alone", c"Stars Alone", false, None),
]);

pub(crate) static STAR_HELP: Shared<[*const c_char; 20]> = Shared([
    c"Fly Through: the stars come at you from Center. Drift: they slide across the layer".as_ptr(),
    c"How many stars there are".as_ptr(),
    c"How wide the biggest stars are, in layer pixels: the nearest in Fly Through, the near ones in Drift".as_ptr(),
    c"How much smaller most stars are than the biggest: the more, the fewer big ones".as_ptr(),
    c"Fly Through: how much of a star's trip from far off to past you it makes in a second; below nought the field falls away. Drift: at 100% the near stars go a quarter of the way across the layer in a second".as_ptr(),
    c"Which way the stars drift".as_ptr(),
    c"Where the stars come from in Fly Through".as_ptr(),
    c"Turns the field about Center as it comes, in degrees a second".as_ptr(),
    c"Draws each star as the line it has just travelled: warp streaks".as_ptr(),
    c"How much smaller, slower and fainter the far stars are than the near ones".as_ptr(),
    c"A soft light round each star".as_ptr(),
    c"The stars' colour".as_ptr(),
    c"How far each star takes a tint of its own, from blue white to orange".as_ptr(),
    c"How much the stars show".as_ptr(),
    std::ptr::null(),
    c"How much the stars flicker".as_ptr(),
    c"How many times a second a star flickers, give or take its own".as_ptr(),
    std::ptr::null(),
    c"Another number, another field of stars".as_ptr(),
    c"Leaves the stars on their own, with the layer's picture taken away: a layer of stars to lay over others".as_ptr(),
]);

