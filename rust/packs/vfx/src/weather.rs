// ---- Rain and Snow -------------------------------------------------------------------
// Weather over the layer's box: drops or flakes falling through it and round
// again, each its own size, speed and brightness by how near it is (Depth:
// the far ones smaller, slower and fainter). Where each one is follows from
// the values and the time alone, so any frame and any strip of rows comes out
// the same, and the host may hand the picture over a strip at a time.
//
// Rain: thin streaks along the fall, leaning with Wind Angle, brighter at the
// head. Snow: soft flakes drifting with the Wind and swaying side to side.
// Each is laid over the layer, or on its own (Alone) for a layer of weather.
use super::*;

const RN_AMOUNT: usize = 0;
const RN_SPEED: usize = 1;
const RN_ANGLE: usize = 2;
const RN_LENGTH: usize = 3;
const RN_WIDTH: usize = 4;
const RN_DEPTH: usize = 5;
const RN_OPACITY: usize = 6;
const RN_COLOUR: usize = 7;
const RN_SEED: usize = RN_COLOUR + 4;
const RN_ALONE: usize = RN_SEED + 1;
const SN_AMOUNT: usize = 0;
const SN_SIZE: usize = 1;
const SN_VARIATION: usize = 2;
const SN_SPEED: usize = 3;
const SN_WIND: usize = 4;
const SN_SWAY: usize = 5;
const SN_SWAY_RATE: usize = 6;
const SN_DEPTH: usize = 7;
const SN_SOFTNESS: usize = 8;
const SN_OPACITY: usize = 9;
const SN_COLOUR: usize = 10;
const SN_SEED: usize = SN_COLOUR + 4;
const SN_ALONE: usize = SN_SEED + 1;
/// One drop or flake, worked out for the moment drawn: what it covers, in
/// raster pixels, and how to find its coverage at a pixel.
#[derive(Clone, Copy)]
struct Streak {
    hx: f64,
    hy: f64,
    tx: f64,
    ty: f64,
    half: f32,
    thin: f32,
    light: f32,
    left: f64,
    top: f64,
    right: f64,
    bottom: f64,
}
#[derive(Clone, Copy)]
struct Flake {
    x: f64,
    y: f64,
    radius: f32,
    inner: f32,
    light: f32,
    area: f32,
    left: f64,
    top: f64,
    right: f64,
    bottom: f64,
}
/// Over: a colour of `alpha` laid onto a premultiplied pixel.
pub(crate) fn lay_over(d: &mut [f32], c: &Colour, mut alpha: f32) {
    if alpha <= 0.0 {
        return;
    }
    alpha = min(alpha, 1.0);
    let keep = 1.0 - alpha;
    d[0] = d[0] * keep + c.r * alpha;
    d[1] = d[1] * keep + c.g * alpha;
    d[2] = d[2] * keep + c.b * alpha;
    d[3] = d[3] * keep + alpha;
}
/// Alone: the handed rows cleared first, so only the weather is left.
pub(crate) unsafe fn clear_rows(rows: &Pixels, width: i32, begin: i32, end: i32) {
    for y in begin..end {
        rows.floats(y, width as usize * 4).fill(0.0);
    }
}
/// A number that wraps into [0, period).
pub(crate) fn wrapped(value: f64, period: f64) -> f64 {
    if !(period > 0.0) {
        return 0.0;
    }
    let mut r = value % period;
    if r < 0.0 {
        r += period;
    }
    r
}

pub(crate) unsafe extern "C" fn rain_inert(v: *const f32, n: i32) -> i32 {
    let v = values(v, n);
    if value(v, RN_ALONE, 0.0) > 0.5 {
        return 0;
    }
    i32::from(whole(v, RN_AMOUNT, 800) <= 0 || divided(v, RN_OPACITY, 55.0, 100.0) <= 0.0 || value(v, RN_COLOUR + 3, 1.0) <= 0.0)
}
pub(crate) unsafe extern "C" fn rain_varies(v: *const f32, n: i32) -> i32 {
    let v = values(v, n);
    i32::from(whole(v, RN_AMOUNT, 800) > 0 && value(v, RN_SPEED, 1500.0).abs() > 1e-6)
}
fn rain_streaks(v: &[f32], context: &Context, area: &Rect) -> Vec<Streak> {
    let mut streaks: Vec<Streak> = Vec::new();
    let amount = clamp(whole(v, RN_AMOUNT, 800), 0, 50000);
    let opacity = clamp(divided(v, RN_OPACITY, 55.0, 100.0), 0.0, 1.0);
    let colour = colour_at(v, RN_COLOUR, Colour { r: 0.82, g: 0.87, b: 0.95, a: 1.0 });
    if amount <= 0 || opacity * colour.a <= 0.0 || area.w < 1.0 || area.h < 1.0 {
        return streaks;
    }
    let scale = scale_of(context);
    let speed = clamp(f64::from(value(v, RN_SPEED, 1500.0)), -20000.0, 20000.0) * scale;
    let angle = clamp(f64::from(value(v, RN_ANGLE, 10.0)), -80.0, 80.0) * PI / 180.0;
    let length = clamp(f64::from(value(v, RN_LENGTH, 45.0)), 0.0, 2000.0) * scale;
    let width = clamp(f64::from(value(v, RN_WIDTH, 1.5)), 0.1, 50.0) * scale;
    let depth = f64::from(clamp(divided(v, RN_DEPTH, 60.0, 100.0), 0.0, 1.0));
    let seed = scramble((max(0, whole(v, RN_SEED, 1)) as u32).wrapping_mul(7919).wrapping_add(3));
    let seconds = context.seconds;
    // The fall's way, leaning by the Wind Angle, and across it.
    let dx = angle.sin();
    let dy = angle.cos();
    let cx = area.x + area.w / 2.0;
    let cy = area.y + area.h / 2.0;
    // The box seen along the fall and across it: how far a drop's head goes
    // from coming in at one side to its tail leaving at the other.
    let half_across = ((area.w * dy).abs() + (area.h * dx).abs()) / 2.0;
    let half_along = ((area.w * dx).abs() + (area.h * dy).abs()) / 2.0;
    let pad = width * 2.0 + 2.0;
    let period = 2.0 * half_along + length + 2.0 * pad;
    streaks.reserve(amount as usize);
    for i in 0..amount {
        let id = i as u32;
        // How near it is: 1 nearest. The far ones are smaller, slower, fainter.
        let closeness = f64::from(hashed(seed, id, 1));
        let size = 1.0 - depth * (1.0 - closeness) * 0.75;
        let across = (f64::from(hashed(seed, id, 2)) * 2.0 - 1.0) * half_across;
        let fall = speed * (0.55 + 0.45 * size) * (0.9 + 0.2 * f64::from(hashed(seed, id, 4)));
        let head = -half_along - pad + wrapped(f64::from(hashed(seed, id, 3)) * period + fall * seconds, period);
        let tail = head - length * size;
        let hx = cx + across * dy + head * dx;
        let hy = cy - across * dx + head * dy;
        let tx = cx + across * dy + tail * dx;
        let ty = cy - across * dx + tail * dy;
        let half = width * size / 2.0;
        // A streak thinner than a pixel is drawn a pixel wide and fainter.
        let s_half = max(half, 0.5) as f32;
        let s_thin = min(1.0, half / 0.5) as f32;
        let s_light = (f64::from(opacity * colour.a) * (0.35 + 0.65 * size)) as f32;
        let s = Streak {
            hx,
            hy,
            tx,
            ty,
            half: s_half,
            thin: s_thin,
            light: s_light,
            left: min(hx, tx) - f64::from(s_half) - 1.0,
            right: max(hx, tx) + f64::from(s_half) + 1.0,
            top: min(hy, ty) - f64::from(s_half) - 1.0,
            bottom: max(hy, ty) + f64::from(s_half) + 1.0,
        };
        // Wholly outside the box: nothing of it shows.
        if s.right < area.x || s.left > area.x + area.w || s.bottom < area.y || s.top > area.y + area.h {
            continue;
        }
        streaks.push(s);
    }
    streaks
}
pub(crate) unsafe extern "C" fn rain_process(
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
    let alone = value(v, RN_ALONE, 0.0) > 0.5;
    let area = box_of(&context, width, height);
    let streaks = rain_streaks(v, &context, &area);
    let colour = colour_at(v, RN_COLOUR, Colour { r: 0.82, g: 0.87, b: 0.95, a: 1.0 });
    let opaque = Colour { r: colour.r, g: colour.g, b: colour.b, a: 1.0 };
    let place = raster_place(&context, width, height);
    let rows = Pixels::new(pixels, stride);
    // Nothing outside the box: the weather keeps to the layer's own picture.
    let (box_left, box_top, box_right, box_bottom) = (area.x, area.y, area.x + area.w, area.y + area.h);
    let w = width as usize;
    for_rows(&context, height, #[inline(always)] |begin, end| {
        if alone {
            // SAFETY: these rows are this worker's alone.
            unsafe { clear_rows(&rows, width, begin, end) };
        }
        let top = f64::from(place.y + begin);
        let bottom = f64::from(place.y + end);
        for s in &streaks {
            if s.bottom < top || s.top > bottom {
                continue;
            }
            let (ax, ay, bx, by) = (s.tx, s.ty, s.hx - s.tx, s.hy - s.ty);
            let length_squared = bx * bx + by * by;
            let y0 = max(begin, trunc_f64_i32(max(s.top, box_top).floor()) - place.y);
            let y1 = min(end - 1, trunc_f64_i32(min(s.bottom, box_bottom).ceil()) - place.y);
            let x0 = max(0, trunc_f64_i32(max(s.left, box_left).floor()) - place.x);
            let x1 = min(width - 1, trunc_f64_i32(min(s.right, box_right).ceil()) - place.x);
            for y in y0..=y1 {
                let py = f64::from(place.y + y) + 0.5;
                if py < box_top || py > box_bottom {
                    continue;
                }
                // SAFETY: row y of the picture, this worker's alone.
                let p = unsafe { rows.floats(y, w * 4) };
                for x in x0..=x1 {
                    let px = f64::from(place.x + x) + 0.5;
                    if px < box_left || px > box_right {
                        continue;
                    }
                    // Along the streak, 0 at its tail and 1 at its head, and how far off it.
                    let mut t = if length_squared > 1e-12 { ((px - ax) * bx + (py - ay) * by) / length_squared } else { 1.0 };
                    t = clamp(t, 0.0, 1.0);
                    let ox = px - (ax + bx * t);
                    let oy = py - (ay + by * t);
                    let off = (ox * ox + oy * oy).sqrt() as f32;
                    let cover = clamp(s.half + 0.5 - off, 0.0, 1.0);
                    if cover <= 0.0 {
                        continue;
                    }
                    lay_over(&mut p[x as usize * 4..x as usize * 4 + 4], &opaque, cover * s.thin * s.light * (0.25 + 0.75 * t as f32));
                }
            }
        }
    });
    0
}
pub(crate) static RAIN_PARAMETERS: Shared<[Parameter; 10]> = Shared([
    number(c"amount", c"Drops", 0.0, 50000.0, 800.0, 10.0, None, None),
    number(c"speed", c"Speed", -20000.0, 20000.0, 1500.0, 10.0, Some(c" px/s"), None),
    number(c"angle", c"Wind Angle", -80.0, 80.0, 10.0, 1.0, Some(c"°"), None),
    number(c"length", c"Length", 0.0, 2000.0, 45.0, 1.0, Some(c" px"), None),
    number(c"width", c"Width", 0.1, 50.0, 1.5, 0.1, Some(c" px"), None),
    number(c"depth", c"Depth", 0.0, 100.0, 60.0, 1.0, Some(c" %"), None),
    number(c"opacity", c"Opacity", 0.0, 100.0, 55.0, 1.0, Some(c" %"), None),
    color(c"color", c"Colour", 0.82, 0.87, 0.95, 1.0),
    number(c"seed", c"Seed", 0.0, 100000.0, 1.0, 1.0, None, None),
    toggle(c"alone", c"Rain Alone", false, None),
]);

pub(crate) static RAIN_HELP: Shared<[*const c_char; 10]> = Shared([
    c"How many drops are falling through the layer at once".as_ptr(),
    c"How fast the nearest drops fall, in layer pixels a second; the far ones fall slower. Below nought they rise".as_ptr(),
    c"How far the rain leans from straight down: above nought it falls to the right".as_ptr(),
    c"How long the nearest streaks are, in layer pixels".as_ptr(),
    c"How wide the nearest streaks are, in layer pixels".as_ptr(),
    c"How much smaller, slower and fainter the far drops are than the near ones".as_ptr(),
    c"How much the rain shows".as_ptr(),
    c"The rain's colour".as_ptr(),
    c"Another number, another fall of rain".as_ptr(),
    c"Leaves the rain on its own, with the layer's picture taken away: a layer of rain to lay over others".as_ptr(),
]);


pub(crate) unsafe extern "C" fn snow_inert(v: *const f32, n: i32) -> i32 {
    let v = values(v, n);
    if value(v, SN_ALONE, 0.0) > 0.5 {
        return 0;
    }
    i32::from(whole(v, SN_AMOUNT, 300) <= 0 || divided(v, SN_OPACITY, 85.0, 100.0) <= 0.0 || value(v, SN_COLOUR + 3, 1.0) <= 0.0)
}
pub(crate) unsafe extern "C" fn snow_varies(v: *const f32, n: i32) -> i32 {
    let v = values(v, n);
    if whole(v, SN_AMOUNT, 300) <= 0 {
        return 0;
    }
    i32::from(
        value(v, SN_SPEED, 90.0).abs() > 1e-6
            || value(v, SN_WIND, 15.0).abs() > 1e-6
            || (value(v, SN_SWAY, 25.0).abs() > 1e-6 && value(v, SN_SWAY_RATE, 0.4).abs() > 1e-6),
    )
}
fn snow_flakes(v: &[f32], context: &Context, area: &Rect) -> Vec<Flake> {
    let mut flakes: Vec<Flake> = Vec::new();
    let amount = clamp(whole(v, SN_AMOUNT, 300), 0, 50000);
    let opacity = clamp(divided(v, SN_OPACITY, 85.0, 100.0), 0.0, 1.0);
    let colour = colour_at(v, SN_COLOUR, Colour { r: 1.0, g: 1.0, b: 1.0, a: 1.0 });
    if amount <= 0 || opacity * colour.a <= 0.0 || area.w < 1.0 || area.h < 1.0 {
        return flakes;
    }
    let scale = scale_of(context);
    let size = clamp(f64::from(value(v, SN_SIZE, 7.0)), 0.2, 500.0) * scale;
    let variation = f64::from(clamp(divided(v, SN_VARIATION, 50.0, 100.0), 0.0, 1.0));
    let speed = clamp(f64::from(value(v, SN_SPEED, 90.0)), -10000.0, 10000.0) * scale;
    let wind = clamp(f64::from(value(v, SN_WIND, 15.0)), -10000.0, 10000.0) * scale;
    let sway = clamp(f64::from(value(v, SN_SWAY, 25.0)), 0.0, 2000.0) * scale;
    let sway_rate = clamp(f64::from(value(v, SN_SWAY_RATE, 0.4)), -20.0, 20.0);
    let depth = f64::from(clamp(divided(v, SN_DEPTH, 60.0, 100.0), 0.0, 1.0));
    let softness = f64::from(clamp(divided(v, SN_SOFTNESS, 50.0, 100.0), 0.0, 1.0));
    let seed = scramble((max(0, whole(v, SN_SEED, 1)) as u32).wrapping_mul(6271).wrapping_add(11));
    let seconds = context.seconds;
    let largest = size / 2.0;
    let pad_x = largest + sway + 2.0;
    let pad_y = largest + 2.0;
    let period_x = area.w + 2.0 * pad_x;
    let period_y = area.h + 2.0 * pad_y;
    flakes.reserve(amount as usize);
    for i in 0..amount {
        let id = i as u32;
        let closeness = f64::from(hashed(seed, id, 1));
        let nearness = 1.0 - depth * (1.0 - closeness) * 0.7;
        let radius = largest * nearness * (1.0 - variation * f64::from(hashed(seed, id, 5)));
        let fall = speed * (0.5 + 0.5 * nearness) * (0.85 + 0.3 * f64::from(hashed(seed, id, 4)));
        let drift = wind * (0.6 + 0.4 * nearness);
        let swaying = sway
            * nearness
            * (2.0 * PI * (sway_rate * (0.7 + 0.6 * f64::from(hashed(seed, id, 6))) * seconds + f64::from(hashed(seed, id, 7)))).sin();
        let x = area.x - pad_x + wrapped(f64::from(hashed(seed, id, 2)) * period_x + drift * seconds, period_x) + swaying;
        let y = area.y - pad_y + wrapped(f64::from(hashed(seed, id, 3)) * period_y + fall * seconds, period_y);
        // A flake smaller than a pixel is drawn a pixel across and fainter.
        let f_radius = max(radius, 0.5) as f32;
        let f_area = min(1.0, (radius * radius) / 0.25) as f32;
        // Soft from this far out: the far flakes softer, as out of focus.
        let soft = min(1.0, softness + depth * (1.0 - closeness) * 0.4);
        let f_inner = (f64::from(f_radius) * (1.0 - soft)) as f32;
        let f_light = (f64::from(opacity * colour.a) * (0.45 + 0.55 * nearness)) as f32;
        let f = Flake {
            x,
            y,
            radius: f_radius,
            inner: f_inner,
            light: f_light,
            area: f_area,
            left: x - f64::from(f_radius) - 1.0,
            right: x + f64::from(f_radius) + 1.0,
            top: y - f64::from(f_radius) - 1.0,
            bottom: y + f64::from(f_radius) + 1.0,
        };
        if f.right < area.x || f.left > area.x + area.w || f.bottom < area.y || f.top > area.y + area.h {
            continue;
        }
        flakes.push(f);
    }
    flakes
}
pub(crate) unsafe extern "C" fn snow_process(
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
    let alone = value(v, SN_ALONE, 0.0) > 0.5;
    let area = box_of(&context, width, height);
    let flakes = snow_flakes(v, &context, &area);
    let colour = colour_at(v, SN_COLOUR, Colour { r: 1.0, g: 1.0, b: 1.0, a: 1.0 });
    let opaque = Colour { r: colour.r, g: colour.g, b: colour.b, a: 1.0 };
    let place = raster_place(&context, width, height);
    let rows = Pixels::new(pixels, stride);
    let (box_left, box_top, box_right, box_bottom) = (area.x, area.y, area.x + area.w, area.y + area.h);
    let w = width as usize;
    for_rows(&context, height, #[inline(always)] |begin, end| {
        if alone {
            // SAFETY: these rows are this worker's alone.
            unsafe { clear_rows(&rows, width, begin, end) };
        }
        let top = f64::from(place.y + begin);
        let bottom = f64::from(place.y + end);
        for f in &flakes {
            if f.bottom < top || f.top > bottom {
                continue;
            }
            let y0 = max(begin, trunc_f64_i32(max(f.top, box_top).floor()) - place.y);
            let y1 = min(end - 1, trunc_f64_i32(min(f.bottom, box_bottom).ceil()) - place.y);
            let x0 = max(0, trunc_f64_i32(max(f.left, box_left).floor()) - place.x);
            let x1 = min(width - 1, trunc_f64_i32(min(f.right, box_right).ceil()) - place.x);
            // From full where the flake is solid to nothing half a pixel past its edge.
            let ramp = max(f.radius - f.inner + 0.5, 0.5);
            for y in y0..=y1 {
                let py = f64::from(place.y + y) + 0.5;
                if py < box_top || py > box_bottom {
                    continue;
                }
                // SAFETY: row y of the picture, this worker's alone.
                let p = unsafe { rows.floats(y, w * 4) };
                for x in x0..=x1 {
                    let px = f64::from(place.x + x) + 0.5;
                    if px < box_left || px > box_right {
                        continue;
                    }
                    let off = (px - f.x).hypot(py - f.y) as f32;
                    let mut cover = clamp((f.radius + 0.5 - off) / ramp, 0.0, 1.0);
                    if cover <= 0.0 {
                        continue;
                    }
                    cover = cover * cover * (3.0 - 2.0 * cover);
                    lay_over(&mut p[x as usize * 4..x as usize * 4 + 4], &opaque, cover * f.area * f.light);
                }
            }
        }
    });
    0
}
pub(crate) static SNOW_PARAMETERS: Shared<[Parameter; 13]> = Shared([
    number(c"amount", c"Flakes", 0.0, 50000.0, 300.0, 10.0, None, None),
    number(c"size", c"Size", 0.2, 500.0, 7.0, 0.1, Some(c" px"), None),
    number(c"variation", c"Size Variation", 0.0, 100.0, 50.0, 1.0, Some(c" %"), None),
    number(c"speed", c"Speed", -10000.0, 10000.0, 90.0, 1.0, Some(c" px/s"), None),
    number(c"wind", c"Wind", -10000.0, 10000.0, 15.0, 1.0, Some(c" px/s"), None),
    number(c"sway", c"Sway", 0.0, 2000.0, 25.0, 1.0, Some(c" px"), None),
    number(c"swayRate", c"Sway Speed", -20.0, 20.0, 0.4, 0.05, Some(c" /s"), None),
    number(c"depth", c"Depth", 0.0, 100.0, 60.0, 1.0, Some(c" %"), None),
    number(c"softness", c"Softness", 0.0, 100.0, 50.0, 1.0, Some(c" %"), None),
    number(c"opacity", c"Opacity", 0.0, 100.0, 85.0, 1.0, Some(c" %"), None),
    color(c"color", c"Colour", 1.0, 1.0, 1.0, 1.0),
    number(c"seed", c"Seed", 0.0, 100000.0, 1.0, 1.0, None, None),
    toggle(c"alone", c"Snow Alone", false, None),
]);

pub(crate) static SNOW_HELP: Shared<[*const c_char; 13]> = Shared([
    c"How many flakes are falling through the layer at once".as_ptr(),
    c"How wide the nearest, largest flakes are, in layer pixels".as_ptr(),
    c"How much smaller some flakes are than others".as_ptr(),
    c"How fast the nearest flakes fall, in layer pixels a second; the far ones fall slower. Below nought they rise".as_ptr(),
    c"How fast the flakes drift sideways: above nought to the right".as_ptr(),
    c"How far each flake sways from side to side as it falls".as_ptr(),
    c"How many times a second the flakes sway to and fro".as_ptr(),
    c"How much smaller, slower, softer and fainter the far flakes are than the near ones".as_ptr(),
    c"How soft the flakes' edges are".as_ptr(),
    c"How much the snow shows".as_ptr(),
    c"The snow's colour".as_ptr(),
    c"Another number, another fall of snow".as_ptr(),
    c"Leaves the snow on its own, with the layer's picture taken away: a layer of snow to lay over others".as_ptr(),
]);

