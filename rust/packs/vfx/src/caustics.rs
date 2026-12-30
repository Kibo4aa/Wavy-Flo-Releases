// ---- Caustics --------------------------------------------------------------------------
// Sunlight through moving water: the bright, wriggling net of lines it
// throws on a pool's floor. The net is drawn as the borders between cells,
// each cell gathering round a point that circles slowly in it, and bent into
// curves by the flowing water, a few long swells of it; a second, finer net
// over the first makes the light busier where they cross. A line is bright
// where the two nearest cell points are equally near, falling off away from
// the border. Pixel by pixel, and the same on the card; the swells' sines are
// laid out along the row once and the cells' points once a strip.
//
// A run of pixels is worked out at a time: the points of all the cells the run
// lies in and next to are looked at for every pixel of it, more than one alone
// needs and never one that changes what it finds, so that nothing is chosen
// pixel by pixel and the processor takes as many at once as it can.
use super::*;

const CA_SIZE: usize = 0;
const CA_WIDTH: usize = 1;
const CA_WARP: usize = 2;
const CA_SPEED: usize = 3;
const CA_SECOND: usize = 4;
const CA_DIRECTION: usize = 5;
const CA_DRIFT: usize = 6;
const CA_SEED: usize = 7;
const CA_MODE: usize = 8;
const CA_COLOUR: usize = 9;
const CA_DEPTH: usize = CA_COLOUR + 4;
const CA_INTENSITY: usize = CA_DEPTH + 4;
const CA_AMOUNT: usize = CA_INTENSITY + 1;
const CAP_DEPTH: i32 = 13;
const CAP_DIRECTION: i32 = 6;
fn caustics_mode(v: &[f32]) -> i32 {
    clamp(whole(v, CA_MODE, 0), 0, 2)
}
fn caustics_still(v: &[f32]) -> bool {
    value(v, CA_AMOUNT, 100.0) <= 0.0 || (caustics_mode(v) != 2 && value(v, CA_INTENSITY, 100.0) <= 0.0)
}
pub(crate) unsafe extern "C" fn caustics_inert(v: *const f32, n: i32) -> i32 {
    i32::from(caustics_still(values(v, n)))
}
pub(crate) unsafe extern "C" fn caustics_varies(v: *const f32, n: i32) -> i32 {
    let v = values(v, n);
    i32::from(!caustics_still(v) && (value(v, CA_SPEED, 0.5) > 0.0 || value(v, CA_DRIFT, 0.0) != 0.0))
}
pub(crate) unsafe extern "C" fn caustics_controls(v: *const f32, n: i32, parameter: i32) -> u32 {
    let v = values(v, n);
    if parameter == CAP_DEPTH && caustics_mode(v) != 2 {
        return WFX_CONTROL_HIDDEN;
    }
    if parameter == CAP_DIRECTION && value(v, CA_DRIFT, 0.0) == 0.0 {
        return WFX_CONTROL_DIMMED;
    }
    0
}
/// The swells that bend the net: how often each rises across and down a
/// cell, and how fast it moves on, in turns.
const CAUSTIC_SWELLS: [[f32; 3]; 4] = [[0.27, 0.41, 0.23], [-0.53, 0.71, -0.19], [0.43, -0.29, 0.21], [0.67, 0.47, -0.25]];
/// Where cell (i, j) of net `m` has its point at `seconds`, in cells: each
/// point goes round its own loop, across and down at their own paces. Four
/// numbers from a hash of the cell, `water` being the Seed's.
fn caustic_point(i: i32, j: i32, m: u32, water: u32, pace: f32, seconds: f32) -> (f32, f32) {
    let h1 = scramble(((i as u32).wrapping_mul(0x8DA6B343) ^ (j as u32).wrapping_mul(0xD8163841) ^ m.wrapping_mul(0xCB1AB31F)) ^ water);
    let h2 = scramble(h1.wrapping_add(0x6C8E9CF5));
    let h3 = scramble(h2.wrapping_add(0x6C8E9CF5));
    let h4 = scramble(h3.wrapping_add(0x6C8E9CF5));
    let mut a = (h1 >> 8) as f32 / 16777216.0 + seconds * pace * (0.6 + 0.8 * ((h3 >> 8) as f32 / 16777216.0));
    let mut b = (h2 >> 8) as f32 / 16777216.0 + seconds * pace * (0.6 + 0.8 * ((h4 >> 8) as f32 / 16777216.0));
    a -= a.floor();
    b -= b.floor();
    (i as f32 + 0.5 + 0.3 * (TAU * a).cos(), j as f32 + 0.5 + 0.3 * (TAU * b).sin())
}
/// The whole number at or below x, without the library's call.
fn caustic_floor(x: f32) -> i32 {
    let i = trunc_i32(x);
    i.wrapping_sub(i32::from(i as f32 > x))
}
/// The squared distances from each place of a run to the nearest cell point and
/// the next, of the cells of columns `ci` and rows `cj` that the run lies in and
/// those round them, of a net kept a row of `columns` at a time, its points' xs
/// and ys apart. With every point within .3 of its cell's middle the nearest two
/// always lie in the 3 x 3 cells round the one a place is in, nearer by .085 of a
/// cell at the least than any point beyond; so the others looked at here, for the
/// other places of the run, never change them.
#[inline(always)]
fn caustic_nearest(net: &Net, ci: (i32, i32), cj: (i32, i32), us: &Run, vs: &Run) -> (Run, Run) {
    let (mut nearest, mut next) = ([1e30f32; RUN], [1e30f32; RUN]);
    let (from, columns) = ((ci.0 - 1) as usize, (ci.1 - ci.0 + 3) as usize);
    for r in cj.0 - 1..=cj.1 + 1 {
        let first = r as usize * net.columns as usize + from;
        let (xs, ys) = (&net.xs[first..first + columns], &net.ys[first..first + columns]);
        // Three points at a time: the two kept are read and written a third as often.
        let (mut by_three, mut downs) = (xs.chunks_exact(3), ys.chunks_exact(3));
        for (x, y) in (&mut by_three).zip(&mut downs) {
            nearer(&mut nearest, &mut next, us, vs, [x[0], x[1], x[2]], [y[0], y[1], y[2]]);
        }
        for (x, y) in by_three.remainder().iter().zip(downs.remainder()) {
            nearer(&mut nearest, &mut next, us, vs, [*x], [*y]);
        }
    }
    (nearest, next)
}
/// The two nearest so far, `N` more points looked at.
#[inline(always)]
fn nearer<const N: usize>(nearest: &mut Run, next: &mut Run, us: &Run, vs: &Run, x: [f32; N], y: [f32; N]) {
    for k in 0..RUN {
        let (mut a, mut b) = (nearest[k], next[k]);
        for n in 0..N {
            let (dx, dy) = (x[n] - us[k], y[n] - vs[k]);
            let d = dx * dx + dy * dy;
            let beyond = if a < d { d } else { a };
            b = if beyond < b { beyond } else { b };
            a = if d < a { d } else { a };
        }
        (nearest[k], next[k]) = (a, b);
    }
}
/// The lowest of a run and the highest.
#[inline(always)]
fn caustic_ends(v: &Run) -> (f32, f32) {
    let (mut low, mut high) = ([f32::INFINITY; 8], [f32::NEG_INFINITY; 8]);
    for eight in v.chunks_exact(8) {
        for k in 0..8 {
            low[k] = if eight[k] < low[k] { eight[k] } else { low[k] };
            high[k] = if high[k] < eight[k] { eight[k] } else { high[k] };
        }
    }
    (low.into_iter().fold(f32::INFINITY, min), high.into_iter().fold(f32::NEG_INFINITY, max))
}
struct Net {
    i0: i32,
    j0: i32,
    columns: i32,
    rows: i32,
    scale: f32,
    offset_x: f32,
    offset_y: f32,
    xs: Vec<f32>,
    ys: Vec<f32>,
}
/// What the light makes of each pixel, laid over it: no brighter than white, the
/// colour kept within its alpha.
#[inline(always)]
fn caustic_laid(pixels: &mut [f32], lit: &Run, amount: f32, made: impl Fn(&[f32], f32) -> [f32; 4]) {
    for (q, lit) in pixels.chunks_exact_mut(4).zip(lit) {
        let made = made(q, *lit);
        for c in 0..4 {
            q[c] = q[c] * (1.0 - amount) + min(made[c], made[3]) * amount;
        }
    }
}
pub(crate) unsafe extern "C" fn caustics_process(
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
    let amount = clamp(value(v, CA_AMOUNT, 100.0) / 100.0, 0.0, 1.0);
    if amount <= 0.0 || width <= 0 || height <= 0 {
        return 0;
    }
    // Everything in floats as the card has it.
    let place = raster_place(&context, width, height);
    let area = box_of(&context, width, height);
    // The net is laid from the middle of the layer's box: it stays put on the
    // layer however its raster is framed, and Cell Size grows it out of the
    // middle.
    let (mid_x, mid_y) = (area.x as f32 + area.w as f32 * 0.5, area.y as f32 + area.h as f32 * 0.5);
    let scale = scale_of(&context) as f32;
    let cell = max(4.0, clamp(value(v, CA_SIZE, 140.0), 10.0, 2000.0) * scale);
    let line = clamp(value(v, CA_WIDTH, 6.0) / 100.0, 0.005, 0.5);
    let warp = clamp(value(v, CA_WARP, 60.0) / 100.0, 0.0, 2.0) * 0.35;
    let pace = clamp(value(v, CA_SPEED, 0.5), 0.0, 10.0);
    let second = clamp(value(v, CA_SECOND, 50.0) / 100.0, 0.0, 1.0);
    let mut direction = value(v, CA_DIRECTION, 0.0) / 360.0;
    direction -= direction.floor();
    let drift = clamp(value(v, CA_DRIFT, 0.0), -5000.0, 5000.0) * scale;
    let seed = max(0, whole(v, CA_SEED, 1)) as u32;
    let water = scramble(seed.wrapping_mul(0x9E3779B1).wrapping_add(0x7F4A7C15));
    let mode = caustics_mode(v);
    let colour = colour_at(v, CA_COLOUR, Colour { r: 0.8, g: 0.97, b: 1.0, a: 1.0 });
    let depth = colour_at(v, CA_DEPTH, Colour { r: 0.02, g: 0.18, b: 0.3, a: 1.0 });
    let intensity = clamp(value(v, CA_INTENSITY, 100.0) / 100.0, 0.0, 4.0);
    let seconds = context.seconds as f32;
    // How far the net has drifted, in pixels; then the first pixel's place in
    // cells, a pixel being 1 / cell of one.
    let angle = (if direction > 0.5 { direction - 1.0 } else { direction }) * TAU;
    let shift_x = drift * seconds * angle.cos();
    let shift_y = drift * seconds * angle.sin();
    // A pixel's place in cells, worked out from where it lies in the raster
    // alone, so that a strip finds the same as the whole raster.
    let origin_u = 0.5 - mid_x - shift_x;
    let origin_v = 0.5 - mid_y - shift_y;
    let across = 1.0 / cell;
    let first_u = (place.x as f32 + origin_u) * across;
    let first_v = (place.y as f32 + origin_v) * across;
    // The swells, each a sine of a turn that rises across the row and down the
    // column: along the row their sines and cosines at every pixel, a swell's
    // sines and then its cosines.
    let mut swell_start = [0.0f32; 4];
    for k in 0..4 {
        swell_start[k] = hashed(seed, 101 + k as u32, 7);
    }
    let wu = width as usize;
    let mut along = vec![0.0f32; if warp > 0.0 { wu * 8 } else { 0 }];
    if warp > 0.0 {
        for k in 0..4 {
            let (sines, cosines) = along[k * 2 * wu..(k * 2 + 2) * wu].split_at_mut(wu);
            let step = 2.0 * PI * f64::from(CAUSTIC_SWELLS[k][0]) * f64::from(across);
            let mut turns = f64::from(CAUSTIC_SWELLS[k][0]) * f64::from(first_u);
            turns -= turns.floor();
            let mut s = (2.0 * PI * turns).sin();
            let mut c = (2.0 * PI * turns).cos();
            let ts = step.sin();
            let tc = step.cos();
            for x in 0..wu {
                sines[x] = s as f32;
                cosines[x] = c as f32;
                let next = s * tc + c * ts;
                c = c * tc - s * ts;
                s = next;
            }
        }
    }
    // The nets' points, once for the cells this strip can reach: the first net
    // in cells, the second 1.41 times finer and moved off it.
    let reach = warp * 1.5 + 0.01;
    let last_u = ((place.x + width - 1) as f32 + origin_u) * across;
    let last_v = ((place.y + height - 1) as f32 + origin_v) * across;
    let mut nets = [
        Net { i0: 0, j0: 0, columns: 0, rows: 0, scale: 1.0, offset_x: 0.0, offset_y: 0.0, xs: Vec::new(), ys: Vec::new() },
        Net { i0: 0, j0: 0, columns: 0, rows: 0, scale: 1.41, offset_x: 0.37, offset_y: 0.61, xs: Vec::new(), ys: Vec::new() },
    ];
    let net_count = if second > 0.0 { 2 } else { 1 };
    for m in 0..net_count {
        let net = &mut nets[m];
        net.i0 = trunc_i32(((first_u - reach) * net.scale + net.offset_x).floor()) - 2;
        net.j0 = trunc_i32(((first_v - reach) * net.scale + net.offset_y).floor()) - 2;
        net.columns = trunc_i32(((last_u + reach) * net.scale + net.offset_x).floor()) + 4 - net.i0;
        net.rows = trunc_i32(((last_v + reach) * net.scale + net.offset_y).floor()) + 3 - net.j0;
        let total = net.columns as usize * net.rows as usize;
        net.xs = vec![0.0; total];
        net.ys = vec![0.0; total];
        for r in 0..net.rows {
            for c in 0..net.columns {
                let at = r as usize * net.columns as usize + c as usize;
                let (x, y) = caustic_point(net.i0 + c, net.j0 + r, m as u32, water, pace, seconds);
                net.xs[at] = x;
                net.ys[at] = y;
            }
        }
    }
    let inverse_line = 1.0 / line;
    let (nets, along) = (&nets, &along);
    let rows = Pixels::new(pixels, stride);
    for_rows(&context, height, #[inline(always)] |begin, end| {
        for y in begin..end {
            // SAFETY: row y of the picture, this worker's alone.
            let p = unsafe { rows.floats(y, wu * 4) };
            let row_v = ((place.y + y) as f32 + origin_v) * across;
            let mut down_sin = [0.0f32; 4];
            let mut down_cos = [0.0f32; 4];
            for k in 0..4 {
                let mut turns = f64::from(CAUSTIC_SWELLS[k][1]) * f64::from(row_v)
                    + f64::from(CAUSTIC_SWELLS[k][2]) * f64::from(pace) * f64::from(seconds)
                    + f64::from(swell_start[k]);
                turns -= turns.floor();
                down_sin[k] = (2.0 * PI * turns).sin() as f32;
                down_cos[k] = (2.0 * PI * turns).cos() as f32;
            }
            let mut at = 0;
            while at < wu {
                // (The last run of a row reaches past it: worked out, and not laid.)
                let here = min(RUN, wu - at);
                let first = place.x + at as i32;
                let mut us = run(#[inline(always)] |k| ((first + k as i32) as f32 + origin_u) * across);
                let mut ws = [row_v; RUN];
                if warp > 0.0 {
                    let mut swell = [[0.0f32; RUN]; 4];
                    for k in 0..4 {
                        let (sines, cosines) = (&along[k * 2 * wu + at..][..here], &along[(k * 2 + 1) * wu + at..][..here]);
                        let (down_cos, down_sin) = (down_cos[k], down_sin[k]);
                        for ((to, sine), cosine) in swell[k].iter_mut().zip(sines).zip(cosines) {
                            *to = sine * down_cos + cosine * down_sin;
                        }
                    }
                    for k in 0..RUN {
                        us[k] += warp * (swell[0][k] + 0.5 * swell[1][k]);
                        ws[k] += warp * (swell[2][k] + 0.5 * swell[3][k]);
                    }
                    if here < RUN {
                        // Beyond the row's end, the place of its last pixel.
                        let last = (us[here - 1], ws[here - 1]);
                        us[here..].fill(last.0);
                        ws[here..].fill(last.1);
                    }
                }
                // Each net: how much nearer the nearest cell point is than the next,
                // in its cells; nought on a border.
                let mut glow = [[0.0f32; RUN]; 2];
                for m in 0..net_count {
                    let net = &nets[m];
                    let nu = run(#[inline(always)] |k| us[k] * net.scale + net.offset_x);
                    let nv = run(#[inline(always)] |k| ws[k] * net.scale + net.offset_y);
                    let (across, down) = (caustic_ends(&nu), caustic_ends(&nv));
                    let column = |u: f32| clamp(caustic_floor(u).wrapping_sub(net.i0), 1, net.columns - 3);
                    let line = |v: f32| clamp(caustic_floor(v).wrapping_sub(net.j0), 1, net.rows - 2);
                    let (nearest, next) = caustic_nearest(net, (column(across.0), column(across.1)), (line(down.0), line(down.1)), &nu, &nv);
                    glow[m] = run(#[inline(always)] |k| {
                        let apart = (next[k].sqrt() - nearest[k].sqrt()) * inverse_line;
                        1.0 / (1.0 + apart * apart)
                    });
                }
                let lit = run(#[inline(always)] |k| {
                    let both = glow[0][k] + second * glow[1][k];
                    if both < 1.0 { both } else { 1.0 }
                });
                let pixels = &mut p[at * 4..(at + here) * 4];
                match mode {
                    // The layer lit by the light through the water: dimmer between the
                    // lines, brighter on them.
                    0 => caustic_laid(pixels, &lit, amount, #[inline(always)] |q, lit| {
                        let light = 0.5 + 1.5 * lit;
                        [
                            q[0] * max(0.0, 1.0 + intensity * (light * colour.r - 1.0)),
                            q[1] * max(0.0, 1.0 + intensity * (light * colour.g - 1.0)),
                            q[2] * max(0.0, 1.0 + intensity * (light * colour.b - 1.0)),
                            q[3],
                        ]
                    }),
                    // Only the bright net, added where the layer is.
                    1 => caustic_laid(pixels, &lit, amount, #[inline(always)] |q, lit| {
                        let bright = intensity * lit * colour.a;
                        [q[0] + q[3] * bright * colour.r, q[1] + q[3] * bright * colour.g, q[2] + q[3] * bright * colour.b, q[3]]
                    }),
                    // The net on the deep water's colour, over the whole layer.
                    _ => caustic_laid(pixels, &lit, amount, #[inline(always)] |_, lit| {
                        let bright = intensity * lit * colour.a;
                        let made = [depth.r * depth.a + bright * colour.r, depth.g * depth.a + bright * colour.g, depth.b * depth.a + bright * colour.b];
                        [made[0], made[1], made[2], min(1.0, max(max(max(depth.a, made[0]), made[1]), made[2]))]
                    }),
                }
                at += RUN;
            }
        }
    });
    0
}
pub(crate) static CAUSTICS_PARAMETERS: Shared<[Parameter; 17]> = Shared([
    group(c"Water", false),
    number(c"size", c"Cell Size", 10.0, 2000.0, 140.0, 1.0, Some(c" px"), None),
    number(c"width", c"Line Width", 0.5, 50.0, 6.0, 0.5, Some(c" %"), None),
    number(c"warp", c"Warp", 0.0, 200.0, 60.0, 1.0, Some(c" %"), None),
    number(c"speed", c"Speed", 0.0, 10.0, 0.5, 0.05, Some(c" /s"), None),
    number(c"second", c"Second Net", 0.0, 100.0, 50.0, 1.0, Some(c" %"), None),
    angle(c"direction", c"Drift Direction", 0.0, None),
    number(c"drift", c"Drift", -5000.0, 5000.0, 0.0, 1.0, Some(c" px/s"), None),
    number(c"seed", c"Seed", 0.0, 100000.0, 1.0, 1.0, None, None),
    group_end(),
    group(c"Light", false),
    choice(c"mode", c"Light", c"Light the Layer\nAdd Light\nCaustics Alone", 3, 0),
    color(c"colour", c"Colour", 0.8, 0.97, 1.0, 1.0),
    color(c"depth", c"Deep Water", 0.02, 0.18, 0.3, 1.0),
    number(c"intensity", c"Intensity", 0.0, 400.0, 100.0, 1.0, Some(c" %"), None),
    group_end(),
    number(c"amount", c"Amount", 0.0, 100.0, 100.0, 1.0, Some(c" %"), None),
]);

pub(crate) static CAUSTICS_HELP: Shared<[*const c_char; 17]> = Shared([
    std::ptr::null(),
    c"How wide the net's cells are, in layer pixels".as_ptr(),
    c"How thick the lines of light are, in a cell's width".as_ptr(),
    c"How far the flowing water bends the lines: 0 leaves straight-sided cells".as_ptr(),
    c"How many times a second the net's points go round: how fast the light wriggles".as_ptr(),
    c"How bright a second, finer net laid over the first is".as_ptr(),
    c"Which way the whole net drifts".as_ptr(),
    c"How fast the whole net drifts, in layer pixels a second".as_ptr(),
    c"Another water".as_ptr(),
    std::ptr::null(),
    std::ptr::null(),
    c"How the light falls: lighting the layer as if it lay on a pool's floor, adding only the bright net to it, or the net alone on deep water".as_ptr(),
    c"The light's colour".as_ptr(),
    c"The water's colour behind the net, when the net is alone".as_ptr(),
    c"How strong the light is".as_ptr(),
    std::ptr::null(),
    c"How much of the lit picture replaces the picture".as_ptr(),
]);

// The same on the card, line for line, but for the cells' points, found for
// each pixel; every sine is of a turn taken round to one turn, the card's
// sine being good only near nought.
pub(crate) const CAUSTICS_SHADER: &str = concat!(
    "uint caScramble(uint h){h^=h>>16u;h*=0x7feb352du;h^=h>>15u;h*=0x846ca68bu;h^=h>>16u;return h;}",
    "float caHash(uint seed,uint a,uint b){uint h=caScramble(seed*0x9E3779B1u^caScramble(a*0x85EBCA6Bu+0x165667B1u)^",
    "caScramble(b*0x27D4EB2Fu+0x61C88647u));return float(h>>8u)/16777216.;}",
    "int caWhole(float v){return int(v<0.?-floor(-v+.5):floor(v+.5));}",
    "vec2 caPoint(int i,int j,uint m,uint water,float pace,float t){",
    "uint h1=caScramble(((uint(i)*0x8DA6B343u)^(uint(j)*0xD8163841u)^(m*0xCB1AB31Fu))^water);",
    "uint h2=caScramble(h1+0x6C8E9CF5u),h3=caScramble(h2+0x6C8E9CF5u),h4=caScramble(h3+0x6C8E9CF5u);",
    "float a=float(h1>>8u)/16777216.+t*pace*(.6+.8*(float(h3>>8u)/16777216.));",
    "float b=float(h2>>8u)/16777216.+t*pace*(.6+.8*(float(h4>>8u)/16777216.));",
    "return vec2(float(i)+.5+.3*cos(6.28318531*fract(a)),float(j)+.5+.3*sin(6.28318531*fract(b)));}",
    "float caNet(vec2 at,uint m,uint water,float pace,float t,float inverseLine){",
    "int ci=int(floor(at.x)),cj=int(floor(at.y));float nearest=1e30,next=1e30;",
    "for(int dj=-1;dj<=1;++dj)for(int di=-1;di<=1;++di){vec2 q=caPoint(ci+di,cj+dj,m,water,pace,t);",
    "float dx=q.x-at.x,dy=q.y-at.y;float d=dx*dx+dy*dy;",
    "next=min(next,max(nearest,d));nearest=min(nearest,d);}",
    "float apart=(sqrt(next)-sqrt(nearest))*inverseLine;return 1./(1.+apart*apart);}",
    "vec4 wavyEffect(vec4 v,vec2 p,vec2 s){",
    "float amount=clamp(values[18]/100.,0.,1.);if(amount<=0.)return v;",
    "vec4 box=wavyBox;if(!(box.z>0.&&box.w>0.))box=vec4(0.,0.,s);",
    "float scale=wavyScale>0.?wavyScale:1.;float cell=max(4.,clamp(values[0],10.,2000.)*scale);",
    "float line=clamp(values[1]/100.,.005,.5);float warp=clamp(values[2]/100.,0.,2.)*.35;",
    "float pace=clamp(values[3],0.,10.);float second=clamp(values[4]/100.,0.,1.);",
    "float direction=values[5]/360.;direction-=floor(direction);",
    "float drift=clamp(values[6],-5000.,5000.)*scale;uint seed=uint(max(0,caWhole(values[7])));",
    "uint water=caScramble(seed*0x9E3779B1u+0x7F4A7C15u);int mode=clamp(caWhole(values[8]),0,2);",
    "vec4 colour=clamp(vec4(values[9],values[10],values[11],values[12]),0.,1.);",
    "vec4 depth=clamp(vec4(values[13],values[14],values[15],values[16]),0.,1.);",
    "float intensity=clamp(values[17]/100.,0.,4.);float t=wavySeconds;",
    "float angle=(direction>.5?direction-1.:direction)*6.28318531;",
    "float shiftX=drift*t*cos(angle),shiftY=drift*t*sin(angle);",
    "float u=(p.x-(box.x+box.z*.5)-shiftX)/cell,w=(p.y-(box.y+box.w*.5)-shiftY)/cell;",
    "if(warp>0.){",
    "float s0=sin(6.28318531*fract(.27*u+.41*w+.23*pace*t+caHash(seed,101u,7u)));",
    "float s1=sin(6.28318531*fract(-.53*u+.71*w-.19*pace*t+caHash(seed,102u,7u)));",
    "float s2=sin(6.28318531*fract(.43*u-.29*w+.21*pace*t+caHash(seed,103u,7u)));",
    "float s3=sin(6.28318531*fract(.67*u+.47*w-.25*pace*t+caHash(seed,104u,7u)));",
    "u+=warp*(s0+.5*s1);w+=warp*(s2+.5*s3);}",
    "float inverseLine=1./line;float lit=caNet(vec2(u,w),0u,water,pace,t,inverseLine);",
    "if(second>0.)lit=min(1.,lit+second*caNet(vec2(u*1.41+.37,w*1.41+.61),1u,water,pace,t,inverseLine));",
    "vec4 q=vec4(v.rgb*v.a,v.a);vec4 made;",
    "if(mode==0){float light=.5+1.5*lit;",
    "made=vec4(q.rgb*max(vec3(0.),vec3(1.)+intensity*(light*colour.rgb-vec3(1.))),q.a);}",
    "else{float bright=intensity*lit*colour.a;",
    "if(mode==1)made=vec4(q.rgb+q.a*bright*colour.rgb,q.a);",
    "else{vec3 c=depth.rgb*depth.a+bright*colour.rgb;made=vec4(c,min(1.,max(depth.a,max(c.r,max(c.g,c.b)))));}}",
    "made.rgb=min(made.rgb,vec3(made.a));",
    "vec4 d=q*(1.-amount)+made*amount;",
    "return d.a>0.?vec4(d.rgb/d.a,d.a):vec4(0.);}",
    "\0"
);

