// ---- Ball Grid ---------------------------------------------------------------------------
// The layer rebuilt from a grid of shaded balls, each the colour of the square
// of the picture it stands on: a mosaic of beads that can burst apart -- pushed
// out from a centre, swirled round it, thrown about.
use super::*;
use wavy_sdk::{angle, point};
use std::sync::Mutex;
use wavy_sdk::trunc_f64_i32;

extern "C" {
    fn hypot(x: f64, y: f64) -> f64;
}
fn hypot_c(x: f64, y: f64) -> f64 {
    // SAFETY: a pure function of two numbers.
    unsafe { hypot(x, y) }
}
struct Look {
    grid: f64,
    size: f64,
    variation: f64,
    scatter: f64,
    spread: f64,
    centre_x: f64,
    centre_y: f64,
    twist: f64,
    shading: f64,
    light: f64,
    highlight: f64,
    seed: u32,
}
fn ball_look(v: &[f32]) -> Look {
    let at = |index: usize, fallback: f32| f64::from(value(v, index, fallback));
    Look {
        grid: clamp(at(0, 16.0), 2.0, 400.0),
        size: clamp(at(1, 90.0), 0.0, 300.0) / 100.0,
        variation: clamp(at(2, 0.0), 0.0, 100.0) / 100.0,
        scatter: clamp(at(3, 0.0), 0.0, 4000.0),
        spread: clamp(at(4, 0.0), 0.0, 2000.0) / 100.0,
        centre_x: clamp(at(5, 50.0), -10000.0, 10000.0) / 100.0,
        centre_y: clamp(at(6, 50.0), -10000.0, 10000.0) / 100.0,
        twist: clamp(at(7, 0.0), -36000.0, 36000.0),
        shading: clamp(at(8, 70.0), 0.0, 100.0) / 100.0,
        light: at(9, 315.0),
        highlight: clamp(at(10, 60.0), 0.0, 200.0) / 100.0,
        seed: clamp(lround(value(v, 11, 1.0)), 0, 100000) as u32,
    }
}
/// The farthest a corner of the box lies from a point.
fn ball_farthest(bx: f64, by: f64, bw: f64, bh: f64, cx: f64, cy: f64) -> f64 {
    let mut far = 0.0f64;
    for x in [bx, bx + bw] {
        for y in [by, by + bh] {
            far = max(far, hypot_c(x - cx, y - cy));
        }
    }
    far
}
fn most(of: &[f64]) -> f64 {
    let mut m = 0.0f64;
    for &x in of {
        m = max(m, x);
    }
    m
}
/// Room for the balls past the box.
pub(crate) unsafe extern "C" fn ball_reach(v: *const f32, n: i32, _scale: f64, context: *const Context) -> f64 {
    let k = ball_look(values(v, n));
    let mut past = k.grid * 0.5 + k.size * k.grid * 0.5 + k.scatter + 2.0;
    if let Some(context) = Context::read(context) {
        if context.box_width > 0.0 && context.box_height > 0.0 {
            let (bx, by) = (context.box_x, context.box_y);
            let (bw, bh) = (context.box_width, context.box_height);
            let (cx, cy, grow) = (bx + k.centre_x * bw, by + k.centre_y * bh, 1.0 + k.spread);
            if k.twist.abs() > 1e-9 {
                let far = ball_farthest(bx, by, bw, bh, cx, cy) * grow;
                past += most(&[bx - (cx - far), cx + far - (bx + bw), by - (cy - far), cy + far - (by + bh)]);
            } else {
                let (x0, x1) = (cx + (bx - cx) * grow, cx + (bx + bw - cx) * grow);
                let (y0, y1) = (cy + (by - cy) * grow, cy + (by + bh - cy) * grow);
                past += most(&[bx - x0, x1 - (bx + bw), by - y0, y1 - (by + bh)]);
            }
        }
    }
    (min(past + 1.0, 4096.0) / 8.0).ceil() * 8.0
}
#[derive(Clone, Copy)]
struct Ball {
    x: f32,
    y: f32,
    radius: f32,
    r: f32,
    g: f32,
    b: f32,
    a: f32,
}
const BAND: i32 = 16;
pub(crate) unsafe extern "C" fn ball_process(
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
        return 1;
    }
    let k = ball_look(v);
    let scale = scale_of(&context);
    let area = box_of(&context, width, height);
    let (bx, by) = (f64::from(area.x), f64::from(area.y));
    let (bw, bh) = (f64::from(area.w), f64::from(area.h));
    let g = k.grid * scale;
    if !(bw > 0.0 && bh > 0.0) || !(g > 0.0) {
        return 0;
    }
    // The squares are laid with one centred on the box's middle: the balls
    // stay put on the layer however its raster is framed, and Grid Size
    // spreads them out of its middle. Square (i, j) is the (first_x + i)-th
    // across from the middle one and the (first_y + j)-th down.
    let (mx, my) = (bx + bw / 2.0, by + bh / 2.0);
    let first_x = ((bx - mx) / g + 0.5).floor();
    let first_y = ((by - my) / g + 0.5).floor();
    let columns = clamp(trunc_f64_i32(((bx + bw - mx) / g - 0.5 - 1e-9).ceil() - first_x) + 1, 1, 4096) as usize;
    let square_rows = clamp(trunc_f64_i32(((by + bh - my) / g - 0.5 - 1e-9).ceil() - first_y) + 1, 1, 4096) as usize;
    // Which pixels each square holds: those whose centres lie in it and in the box.
    let edge = |at: f64, limit: i32| clamp(trunc_f64_i32((at - 0.5).ceil()), 0, limit);
    let (left, right) = (edge(bx, width), edge(bx + bw, width));
    let (top, bottom) = (edge(by, height), edge(by + bh, height));
    let mut xs: Vec<i32> = (0..=columns).map(|i| clamp(edge(mx + (first_x + i as f64 - 0.5) * g, width), left, right)).collect();
    let mut ys: Vec<i32> = (0..=square_rows).map(|j| clamp(edge(my + (first_y + j as f64 - 0.5) * g, height), top, bottom)).collect();
    xs[columns] = right;
    ys[square_rows] = bottom;
    // Each square's colour: the premultiplied mean of its pixels, a row of
    // squares to a worker.
    let sums = Mutex::new(vec![0.0f64; columns * square_rows * 5]);
    let rows = Pixels::new(pixels, stride);
    let wide = width as usize;
    for_rows(&context, square_rows as i32, #[inline(always)] |from_row, to_row| {
        let mut own = vec![0.0f64; (to_row - from_row).max(0) as usize * columns * 5];
        for j in from_row..to_row {
            for y in ys[j as usize]..ys[j as usize + 1] {
                // SAFETY: a pixel row of this worker's squares alone.
                let p = unsafe { rows.floats(y, wide * 4) };
                for i in 0..columns {
                    let s = &mut own[((j - from_row) as usize * columns + i) * 5..][..5];
                    for x in xs[i]..xs[i + 1] {
                        let q = &p[x as usize * 4..x as usize * 4 + 4];
                        s[0] += f64::from(q[0]);
                        s[1] += f64::from(q[1]);
                        s[2] += f64::from(q[2]);
                        s[3] += f64::from(q[3]);
                    }
                    s[4] += f64::from(xs[i + 1] - xs[i]);
                }
            }
        }
        let mut all = sums.lock().unwrap_or_else(|e| e.into_inner());
        let at = from_row.max(0) as usize * columns * 5;
        all[at..at + own.len()].copy_from_slice(&own);
    });
    let sums = sums.into_inner().unwrap_or_else(|e| e.into_inner());
    // The balls, square by square in rows: pushed out, swirled and thrown.
    let (cx, cy) = (bx + k.centre_x * bw, by + k.centre_y * bh);
    let far = max(ball_farthest(bx, by, bw, bh, cx, cy), 1e-9);
    let grow = 1.0 + k.spread;
    let twist = k.twist * PI / 180.0;
    let mut balls: Vec<Ball> = Vec::with_capacity(columns * square_rows);
    for j in 0..square_rows {
        for i in 0..columns {
            let s = &sums[(j * columns + i) * 5..][..5];
            if !(s[4] > 0.0) || !(s[3] > 1e-6) {
                continue;
            }
            let alpha = min(s[3] / s[4], 1.0);
            let mut dx = mx + (first_x + i as f64) * g - cx;
            let mut dy = my + (first_y + j as f64) * g - cy;
            let turn = twist * hypot_c(dx, dy) / far;
            dx *= grow;
            dy *= grow;
            if turn != 0.0 {
                let (c, sn) = (turn.cos(), turn.sin());
                let tx = dx * c - dy * sn;
                dy = dx * sn + dy * c;
                dx = tx;
            }
            // Each ball thrown and sized by its own square's place.
            let (i, j) = (trunc_f64_i32(first_x).wrapping_add(i as i32), trunc_f64_i32(first_y).wrapping_add(j as i32));
            if k.scatter > 0.0 {
                let angle = f64::from(hashed(i, j, k.seed, 1)) * 2.0 * PI;
                let reach = k.scatter * scale * f64::from(hashed(i, j, k.seed, 2)).sqrt();
                dx += angle.cos() * reach;
                dy += angle.sin() * reach;
            }
            let radius = k.size * g * 0.5 * (1.0 - k.variation * f64::from(hashed(i, j, k.seed, 3)));
            if !(radius > 0.0) {
                continue;
            }
            balls.push(Ball {
                x: (cx + dx) as f32,
                y: (cy + dy) as f32,
                radius: radius as f32,
                r: min(s[0] / s[3], 1.0) as f32,
                g: min(s[1] / s[3], 1.0) as f32,
                b: min(s[2] / s[3], 1.0) as f32,
                a: alpha as f32,
            });
        }
    }
    // Bands of rows, each with the balls that reach it in the same order.
    let bands = (height + BAND - 1) / BAND;
    let mut start = vec![0i32; bands as usize + 1];
    let bands_of = |b: &Ball| {
        let top = f64::from(b.y) - f64::from(b.radius) - 1.0;
        let bottom = f64::from(b.y) + f64::from(b.radius) + 1.0;
        let first = clamp(trunc_f64_i32((top / f64::from(BAND)).floor()), 0, bands - 1);
        let last = clamp(trunc_f64_i32((bottom / f64::from(BAND)).floor()), 0, bands - 1);
        (bottom >= 0.0 && top < f64::from(height), first, last)
    };
    for b in &balls {
        let (shows, first, last) = bands_of(b);
        if shows {
            for band in first..=last {
                start[band as usize + 1] += 1;
            }
        }
    }
    for band in 0..bands as usize {
        start[band + 1] += start[band];
    }
    let mut list = vec![0i32; start[bands as usize] as usize];
    {
        let mut fill: Vec<i32> = start[..bands as usize].to_vec();
        for (index, b) in balls.iter().enumerate() {
            let (shows, first, last) = bands_of(b);
            if shows {
                for band in first..=last {
                    let next = &mut fill[band as usize];
                    list[*next as usize] = index as i32;
                    *next += 1;
                }
            }
        }
    }
    // The light, round the picture and raised to meet the balls at an angle; the
    // highlight half way between it and the eye.
    let la = k.light * PI / 180.0;
    let (lx, ly, lz) = ((la.sin() * 0.6) as f32, (-la.cos() * 0.6) as f32, 0.8f32);
    let hl = (lx * lx + ly * ly + (lz + 1.0) * (lz + 1.0)).sqrt();
    let (hx, hy, hz) = (lx / hl, ly / hl, (lz + 1.0) / hl);
    let (shading, highlight) = (k.shading as f32, k.highlight as f32);
    for_rows(&context, bands, #[inline(always)] |from_band, to_band| {
        for band in from_band..to_band {
            let y0 = band * BAND;
            let y1 = min(height, y0 + BAND);
            for y in y0..y1 {
                // SAFETY: a pixel row of this band, this worker's alone.
                unsafe { rows.floats(y, wide * 4) }.fill(0.0);
            }
            for &which in &list[start[band as usize] as usize..start[band as usize + 1] as usize] {
                let b = &balls[which as usize];
                let reach = b.radius + 0.5;
                let top0 = max(y0, trunc_i32((b.y - reach).floor()));
                let bottom0 = min(y1 - 1, trunc_i32((b.y + reach).ceil()));
                let left0 = max(0, trunc_i32((b.x - reach).floor()));
                let right0 = min(width - 1, trunc_i32((b.x + reach).ceil()));
                for y in top0..=bottom0 {
                    // SAFETY: a pixel row of this band, this worker's alone.
                    let p = unsafe { rows.floats(y, wide * 4) };
                    let dy = y as f32 + 0.5 - b.y;
                    for x in left0..=right0 {
                        let dx = x as f32 + 0.5 - b.x;
                        let d2 = dx * dx + dy * dy;
                        if d2 > reach * reach {
                            continue;
                        }
                        let d = d2.sqrt();
                        let cover = clamp(b.radius - d + 0.5, 0.0, 1.0) * b.a;
                        if !(cover > 0.0) {
                            continue;
                        }
                        // The ball's surface here: its normal, toward the light and the eye.
                        let inside = if d > b.radius { b.radius / d } else { 1.0 };
                        let (nx, ny) = (dx / b.radius * inside, dy / b.radius * inside);
                        let nz = max(0.0, 1.0 - nx * nx - ny * ny).sqrt();
                        let diffuse = max(0.0, nx * lx + ny * ly + nz * lz);
                        let lit = 1.0 - shading * (1.0 - (0.25 + 0.75 * diffuse));
                        let mut shine = max(0.0, nx * hx + ny * hy + nz * hz);
                        for _ in 0..5 {
                            shine *= shine; // to the 32nd power
                        }
                        shine *= highlight;
                        let o = &mut p[x as usize * 4..x as usize * 4 + 4];
                        let keep = 1.0 - cover;
                        o[0] = min(b.r * lit + shine, 1.0) * cover + o[0] * keep;
                        o[1] = min(b.g * lit + shine, 1.0) * cover + o[1] * keep;
                        o[2] = min(b.b * lit + shine, 1.0) * cover + o[2] * keep;
                        o[3] = cover + o[3] * keep;
                    }
                }
            }
        }
    });
    0
}

pub(crate) static BALL_PARAMETERS: Shared<[Parameter; 11]> = Shared([
    number(c"grid", c"Grid Size", 2.0, 400.0, 16.0, 1.0, Some(c" px"), None),
    number(c"size", c"Ball Size", 0.0, 300.0, 90.0, 1.0, Some(c" %"), None),
    number(c"variation", c"Size Variation", 0.0, 100.0, 0.0, 1.0, Some(c" %"), None),
    number(c"scatter", c"Scatter", 0.0, 4000.0, 0.0, 1.0, Some(c" px"), None),
    number(c"spread", c"Spread", 0.0, 2000.0, 0.0, 1.0, Some(c" %"), None),
    point(c"center", c"Centre", 50.0, 50.0, None),
    angle(c"twist", c"Twist", 0.0, None),
    number(c"shading", c"Shading", 0.0, 100.0, 70.0, 1.0, Some(c" %"), None),
    angle(c"light", c"Light Direction", 315.0, None),
    number(c"highlight", c"Highlight", 0.0, 200.0, 60.0, 1.0, Some(c" %"), None),
    number(c"seed", c"Seed", 0.0, 100000.0, 1.0, 1.0, None, None),
]);
pub(crate) static BALL_HELP: Shared<[*const c_char; 11]> = Shared([
    c"How far apart the balls are, in layer pixels: each takes the colour of its square of the picture".as_ptr(),
    c"How big a ball is, in percent of its square: 100 % balls touch, more overlap".as_ptr(),
    c"How much smaller some balls are than others".as_ptr(),
    c"How far the balls are thrown about, each its own way, in layer pixels".as_ptr(),
    c"How far the balls are pushed out from the Centre: 100 % doubles their distance from it".as_ptr(),
    c"The point the balls spread out from and swirl round".as_ptr(),
    c"How far the balls swirl round the Centre: the farthest the whole turn, the nearest hardly at all".as_ptr(),
    c"How round the balls look: 0 % flat discs, 100 % lit spheres".as_ptr(),
    c"Where the light comes from: 0° from above, turning clockwise".as_ptr(),
    c"The shine on each ball where the light catches it".as_ptr(),
    c"Another number throws the balls and sizes them another way".as_ptr(),
]);
