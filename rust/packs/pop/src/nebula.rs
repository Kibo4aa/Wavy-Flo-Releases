// ---- Nebula ------------------------------------------------------------------------------
// Deep space over the layer: clouds of glowing gas, swirled and churning, dark
// dust, twinkling stars and a glow at Centre; with Arms a spiral galaxy.
use super::*;
use wavy_sdk::noise::{any, run, Corners, Run, RUN};
use wavy_sdk::quick;
use wavy_sdk::{group, group_end, point};
use wavy_sdk::{RasterPlace, WFX_CONTROL_DIMMED};

const NB_SIZE: usize = 1;
const NB_DETAIL: usize = 2;
const NB_DENSITY: usize = 3;
const NB_SWIRL: usize = 4;
const NB_FLOW: usize = 5;
const NB_DUST: usize = 6;
const NB_ARMS: usize = 7;
const NB_TWIST: usize = 8;
const NB_SPIN: usize = 9;
const NB_CENTRE: usize = 10;
const NB_RADIUS: usize = NB_CENTRE + 2;
const NB_TILT: usize = 13;
const NB_STARS: usize = 14;
const NB_STAR_SIZE: usize = 15;
const NB_TWINKLE: usize = 16;
const NB_COLOUR: usize = 17;
const NB_SECOND: usize = NB_COLOUR + 4;
const NB_CORE: usize = NB_SECOND + 4;
const NB_CORE_GLOW: usize = NB_CORE + 4;
const NB_CORE_SIZE: usize = 30;
const NB_BRIGHTNESS: usize = 31;
const NB_BACKGROUND: usize = 32;
const NB_AMOUNT: usize = 33;

pub(crate) unsafe extern "C" fn nebula_inert(v: *const f32, n: i32) -> i32 {
    let v = values(v, n);
    if clamp(divided(v, NB_AMOUNT, 100.0, 100.0), 0.0, 1.0) <= 0.0 {
        return 1;
    }
    i32::from(
        clamp(whole(v, NB_BACKGROUND, 0), 0, 3) == 0
            && (value(v, NB_BRIGHTNESS, 100.0) <= 0.0
                || (value(v, NB_DENSITY, 65.0) <= 0.0 && value(v, NB_STARS, 8.0) <= 0.0 && value(v, NB_CORE_GLOW, 0.0) <= 0.0)),
    )
}
pub(crate) unsafe extern "C" fn nebula_varies(v: *const f32, n: i32) -> i32 {
    let v = values(v, n);
    if value(v, NB_BRIGHTNESS, 100.0) <= 0.0 {
        return 0;
    }
    let clouds = value(v, NB_DENSITY, 65.0) > 0.0 || value(v, NB_DUST, 50.0) > 0.0;
    let churns = value(v, NB_SWIRL, 60.0) > 0.0 && value(v, NB_FLOW, 0.1) != 0.0;
    i32::from((clouds && (churns || value(v, NB_SPIN, 0.0) != 0.0)) || (value(v, NB_STARS, 8.0) > 0.0 && value(v, NB_TWINKLE, 40.0) > 0.0))
}
pub(crate) unsafe extern "C" fn nebula_controls(v: *const f32, n: i32, parameter: i32) -> u32 {
    let v = values(v, n);
    // By each control's place in the panel's list, its groups counted.
    let dimmed = match parameter {
        6 => value(v, NB_SWIRL, 60.0) <= 0.0,
        11 | 14 => clamp(whole(v, NB_ARMS, 0), 0, 8) == 0,
        19 | 20 => value(v, NB_STARS, 8.0) <= 0.0,
        27 => value(v, NB_CORE_GLOW, 0.0) <= 0.0,
        _ => false,
    };
    if dimmed {
        WFX_CONTROL_DIMMED
    } else {
        0
    }
}
/// The numbers at the corners of the clouds' noise, made once a frame.
pub(crate) fn noise_table(seed: u32) -> Corners {
    Corners::new(|i, j| hashed(i, j, seed, 70))
}
#[derive(Clone, Copy, Default)]
struct Star {
    x: f32,
    y: f32,
    size: f32,
    peak: f32,
    red: f32,
    green: f32,
    blue: f32,
}
struct Sky {
    /// The middle of the layer's box, which the stars are laid out from.
    mid_x: f32,
    mid_y: f32,
    seed: u32,
    detail: i32,
    arms: i32,
    background: i32,
    cell: f32,
    lo: f32,
    swirl: f32,
    flow_at: f32,
    dust: f32,
    twist: f32,
    cs: f32,
    sn: f32,
    cx: f32,
    cy: f32,
    radius: f32,
    squash: f32,
    star_cell: f32,
    star_size: f32,
    twinkle: f32,
    t: f32,
    core_glow: f32,
    core_size: f32,
    brightness: f32,
    colour: Colour,
    second: Colour,
    core: Colour,
    two_colours: bool,
    table: Option<Corners>,
}
fn nebula_sky(v: &[f32], context: &Context, area: Rect) -> Sky {
    let sc = scale_of(context) as f32;
    let t = context.seconds as f32;
    let seed = max(0, whole(v, 0, 1)) as u32;
    let to_radians = (PI / 180.0) as f32;
    // Spin taken round to one turn first, as the card does.
    let turns = clamp(value(v, NB_SPIN, 0.0), -90.0, 90.0) * t / 360.0;
    let turn = TAU * (turns - turns.floor());
    let stars = clamp(value(v, NB_STARS, 8.0), 0.0, 100.0);
    let colour = colour_at(v, NB_COLOUR, Colour { r: 0.95, g: 0.3, b: 0.75, a: 1.0 });
    let second = colour_at(v, NB_SECOND, Colour { r: 0.25, g: 0.45, b: 1.0, a: 1.0 });
    let core = colour_at(v, NB_CORE, Colour { r: 1.0, g: 0.92, b: 0.8, a: 1.0 });
    let mut k = Sky {
        mid_x: area.x + area.w * 0.5,
        mid_y: area.y + area.h * 0.5,
        seed,
        detail: clamp(whole(v, NB_DETAIL, 5), 1, 6),
        arms: clamp(whole(v, NB_ARMS, 0), 0, 8),
        background: clamp(whole(v, NB_BACKGROUND, 0), 0, 3),
        cell: max(clamp(value(v, NB_SIZE, 60.0), 5.0, 400.0) / 100.0 * area.w, 1.0),
        lo: 1.0 - 0.8 * (clamp(value(v, NB_DENSITY, 65.0), 0.0, 100.0) / 100.0),
        swirl: clamp(value(v, NB_SWIRL, 60.0), 0.0, 200.0) / 100.0 * 1.5,
        flow_at: clamp(value(v, NB_FLOW, 0.1), -5.0, 5.0) * t,
        dust: clamp(value(v, NB_DUST, 50.0), 0.0, 100.0) / 100.0,
        twist: clamp(value(v, NB_TWIST, 240.0), -1080.0, 1080.0) * to_radians,
        cs: turn.cos(),
        sn: turn.sin(),
        cx: area.x + area.w * clamp(value(v, NB_CENTRE, 50.0) / 100.0, -1.0, 2.0),
        cy: area.y + area.h * clamp(value(v, NB_CENTRE + 1, 50.0) / 100.0, -1.0, 2.0),
        radius: max(clamp(value(v, NB_RADIUS, 45.0), 5.0, 200.0) / 100.0 * area.w, 1.0),
        squash: 1.0 / (clamp(value(v, NB_TILT, 0.0), 0.0, 80.0) * to_radians).cos(),
        star_cell: if stars > 0.0 { 100.0 * sc / stars.sqrt() } else { 0.0 },
        star_size: clamp(value(v, NB_STAR_SIZE, 1.2), 0.2, 10.0) * sc,
        twinkle: clamp(value(v, NB_TWINKLE, 40.0), 0.0, 100.0) / 100.0,
        t,
        core_glow: clamp(value(v, NB_CORE_GLOW, 0.0), 0.0, 400.0) / 100.0,
        core_size: max(clamp(value(v, NB_CORE_SIZE, 12.0), 1.0, 100.0) / 100.0 * area.w, 0.5),
        brightness: clamp(value(v, NB_BRIGHTNESS, 100.0), 0.0, 400.0) / 100.0,
        colour,
        second,
        core,
        two_colours: colour.r != second.r || colour.g != second.g || colour.b != second.b || colour.a != second.a,
        table: None,
    };
    if k.lo < 1.0 || k.dust > 0.0 {
        k.table = Some(noise_table(seed));
    }
    k
}
/// Every star that can reach the pixels handed over, each worked out once.
/// The stars sit one to a cell of a grid laid from the box's middle, their
/// places measured from it: they stay put on the layer however its raster is
/// framed, and fewer Stars spread them out of its middle.
#[derive(Default)]
struct Stars {
    left: i32,
    top: i32,
    columns: i32,
    rows: i32,
    cells: Vec<Star>,
}
fn nebula_stars(k: &Sky, place: &RasterPlace, width: i32, height: i32) -> Stars {
    let mut s = Stars::default();
    if k.star_cell <= 0.0 {
        return s;
    }
    let cell_of = |at: i32, from: f32| trunc_i32(((at as f32 + 0.5 - from) / k.star_cell).floor());
    let first_x = cell_of(place.x, k.mid_x);
    let last_x = cell_of(place.x + width - 1, k.mid_x);
    let first_y = cell_of(place.y, k.mid_y);
    let last_y = cell_of(place.y + height - 1, k.mid_y);
    s.left = first_x.wrapping_sub(1);
    s.top = first_y.wrapping_sub(1);
    s.columns = last_x.wrapping_sub(first_x).wrapping_add(3);
    s.rows = last_y.wrapping_sub(first_y).wrapping_add(3);
    s.cells.resize(s.columns as usize * s.rows as usize, Star::default());
    for gy in 0..s.rows {
        for gx in 0..s.columns {
            let cell_x = s.left.wrapping_add(gx) as f32;
            let cell_y = s.top.wrapping_add(gy) as f32;
            let i = trunc_i32(cell_x).wrapping_add(1048576);
            let j = trunc_i32(cell_y).wrapping_add(1048576);
            let star = &mut s.cells[gy as usize * s.columns as usize + gx as usize];
            let hb = hashed(i, j, k.seed, 82);
            star.size = min(k.star_size * (0.5 + hb), k.star_cell / 3.0);
            star.x = (cell_x + hashed(i, j, k.seed, 80)) * k.star_cell;
            star.y = (cell_y + hashed(i, j, k.seed, 81)) * k.star_cell;
            // Most faint, a few bright; each twinkling at its own pace.
            let hb2 = hb * hb;
            star.peak = 0.12 + 0.88 * hb2 * hb2;
            if k.twinkle > 0.0 {
                let x = k.t * (0.4 + 2.2 * hashed(i, j, k.seed, 83)) + hashed(i, j, k.seed, 84);
                star.peak *= 1.0 - k.twinkle * (0.5 + 0.5 * (TAU * (x - x.floor())).sin());
            }
            let hc = hashed(i, j, k.seed, 85);
            star.red = 0.78 + 0.22 * hc;
            star.green = 0.86 + 0.04 * hc;
            star.blue = 1.0 - 0.25 * hc;
        }
    }
    s
}
/// The light of the nebula's clouds and core at a run of pixels of a row, and how
/// much of it, and of the stars', the dust lets through.
#[inline(always)]
fn nebula_clouds(k: &Sky, px: &Run, py: f32) -> ([Run; 3], Run) {
    let mut sum = [[0.0f32; RUN]; 3];
    let mut absorb = [1.0f32; RUN];
    let dy = (py - k.cy) * k.squash;
    let dx = run(|i| px[i] - k.cx);
    let gx = run(|i| dx[i] * k.cs + dy * k.sn);
    let gy = run(|i| dy * k.cs - dx[i] * k.sn);
    let r = run(|i| (dx[i] * dx[i] + dy * dy).sqrt());
    let (mut env, mut arm_light) = ([1.0f32; RUN], [1.0f32; RUN]);
    if k.arms > 0 {
        for i in 0..RUN {
            let rr = r[i] / k.radius;
            let th = if r[i] > 1e-4 { quick::atan2_f32(gy[i], gx[i]) } else { 0.0 };
            let turns = k.arms as f32 * (th - k.twist * rr) / TAU;
            let wave = 0.5 + 0.5 * quick::sin_cos_f32(TAU * (turns - turns.floor())).1;
            env[i] = if rr > 2.2 { 0.0 } else { quick::exp_f32(-3.0 * rr * rr) };
            arm_light[i] = 0.25 + 0.75 * wave * wave;
        }
    }
    if let (Some(table), true) = (&k.table, any(|i| env[i] > 0.0)) {
        let (qx, qy) = (run(|i| gx[i] / k.cell), run(|i| gy[i] / k.cell));
        let (mut wx, mut wy) = (qx, qy);
        if k.swirl > 0.0 {
            let ax = table.layered(&run(|i| qx[i] + (5.2 + k.flow_at)), &run(|i| qy[i] + 1.3), 3);
            let ay = table.layered(&run(|i| qx[i] + 1.7), &run(|i| qy[i] + (9.2 - k.flow_at)), 3);
            wx = run(|i| qx[i] + k.swirl * (2.0 * ax[i] - 1.0));
            wy = run(|i| qy[i] + k.swirl * (2.0 * ay[i] - 1.0));
        }
        if k.lo < 1.0 {
            let dense = table.layered(&wx, &wy, k.detail);
            let cover = run(|i| smooth01((dense[i] - k.lo) / 0.35));
            if any(|i| cover[i] > 0.0) {
                let mut m = [0.0f32; RUN];
                if k.two_colours {
                    let other = table.layered(&run(|i| 0.5 * wx[i] + 31.4), &run(|i| 0.5 * wy[i] + 47.1), 2);
                    m = run(|i| smooth01((other[i] - 0.35) / 0.3));
                }
                let hot = run(|i| (cover[i] * cover[i]) * (cover[i] * cover[i]));
                let tint = {
                    #[inline(always)]
                    |a: f32, b: f32, core: f32| {
                        run(|i| {
                            let t = if k.two_colours { a + (b - a) * m[i] } else { a };
                            t + (core - t) * hot[i]
                        })
                    }
                };
                let a = tint(k.colour.a, k.second.a, k.core.a);
                let f = run(|i| a[i] * cover[i] * env[i] * arm_light[i]);
                for (c, (a, b, core)) in
                    [(k.colour.r, k.second.r, k.core.r), (k.colour.g, k.second.g, k.core.g), (k.colour.b, k.second.b, k.core.b)]
                        .into_iter()
                        .enumerate()
                {
                    let t = tint(a, b, core);
                    for i in 0..RUN {
                        sum[c][i] += t[i] * f[i];
                    }
                }
            }
        }
        if k.dust > 0.0 {
            let d = table.layered(&run(|i| 1.7 * wx[i] + 13.1), &run(|i| 1.7 * wy[i] + 3.7), min(k.detail, 4));
            absorb = run(|i| 1.0 - k.dust * env[i] * smooth01((d[i] - 0.5) / 0.15));
        }
    }
    if k.core_glow > 0.0 {
        let f = run(|i| {
            let kr = r[i] / k.core_size;
            k.core.a * k.core_glow * quick::exp_f32(-kr * kr)
        });
        for (c, core) in [k.core.r, k.core.g, k.core.b].into_iter().enumerate() {
            for i in 0..RUN {
                sum[c][i] += core * f[i];
            }
        }
    }
    (sum, absorb)
}
/// The stars that reach a row laid over its light, each over the pixels it reaches,
/// which never are past the cells beside its own: a pixel meets them row of cells
/// by row of cells. `first` is the row's first pixel's middle, measured from the
/// box's, and `sy` the row's.
#[inline(always)]
fn nebula_starlight(s: &Stars, first: f32, sy: f32, light: &mut [[f32; 3]]) {
    for row in s.cells.chunks_exact(max(s.columns, 1) as usize) {
        for star in row {
            let ey = star.y - sy;
            let far = 9.0 * star.size * star.size;
            if ey * ey >= far {
                continue;
            }
            let across = (far - ey * ey).sqrt() + 1.0;
            let from = max(0, trunc_i32(star.x - across - first));
            let to = min(light.len() as i32 - 1, trunc_i32(star.x + across - first) + 1);
            for x in from..=to {
                let ex = star.x - (first + x as f32);
                let d2 = ex * ex + ey * ey;
                if d2 >= far {
                    continue;
                }
                let f = star.peak * (-d2 / (star.size * star.size)).exp();
                let sum = &mut light[x as usize];
                sum[0] += star.red * f;
                sum[1] += star.green * f;
                sum[2] += star.blue * f;
            }
        }
    }
}
pub(crate) unsafe extern "C" fn nebula_process(
    pixels: *mut c_void,
    width: i32,
    height: i32,
    stride: i32,
    v: *const f32,
    n: i32,
    context: *const Context,
) -> i32 {
    let Some((v, context)) = begin(v, n, context) else { return 1 };
    let amount = clamp(divided(v, NB_AMOUNT, 100.0, 100.0), 0.0, 1.0);
    if amount <= 0.0 || width <= 0 || height <= 0 {
        return 0;
    }
    let k = nebula_sky(v, &context, box_of(&context, width, height));
    let place = raster_place(&context, width, height);
    let stars = nebula_stars(&k, &place, width, height);
    let rows = Pixels::new(pixels, stride);
    for_rows(
        &context,
        height,
        #[inline(always)]
        |from, to| {
            let wide = width as usize;
            let mut light = vec![[0.0f32; 3]; wide];
            let mut through = vec![0.0f32; wide];
            for y in from..to {
                // SAFETY: row y of the layer, this worker's alone.
                let p = unsafe { rows.floats(y, wide * 4) };
                let py = (place.y + y) as f32 + 0.5;
                for (block, (light, through)) in light.chunks_mut(RUN).zip(through.chunks_mut(RUN)).enumerate() {
                    let left = place.x + (block * RUN) as i32;
                    let (sum, absorb) = nebula_clouds(&k, &run(|i| (left + i as i32) as f32 + 0.5), py);
                    for (i, (l, t)) in light.iter_mut().zip(through).enumerate() {
                        *l = [sum[0][i], sum[1][i], sum[2][i]];
                        *t = absorb[i];
                    }
                }
                if !stars.cells.is_empty() {
                    nebula_starlight(&stars, place.x as f32 + 0.5 - k.mid_x, py - k.mid_y, &mut light);
                }
                for ((q, sum), absorb) in p.chunks_exact_mut(4).zip(&light).zip(&through) {
                    let l = sum.map(|v| min(1.0, v * (k.brightness * absorb)));
                    let most = max(l[0], max(l[1], l[2]));
                    let mut lit = [0.0f32; 4];
                    if k.background == 0 {
                        for c in 0..3 {
                            lit[c] = q[c] + l[c] * (1.0 - q[c]);
                        }
                        lit[3] = min(1.0, max(max(q[3], lit[0]), max(lit[1], lit[2])));
                    } else if k.background == 1 {
                        lit = [l[0], l[1], l[2], 1.0];
                    } else {
                        let inside = if k.background == 3 { q[3] } else { 1.0 };
                        lit = [l[0] * inside, l[1] * inside, l[2] * inside, most * inside];
                    }
                    for c in 0..4 {
                        q[c] = q[c] * (1.0 - amount) + lit[c] * amount;
                    }
                }
            }
        },
    );
    0
}

pub(crate) static NEBULA_PARAMETERS: Shared<[Parameter; 32]> = Shared([
    number(c"seed", c"Seed", 0.0, 100000.0, 1.0, 1.0, None, None),
    group(c"Clouds", false),
    number(c"size", c"Cloud Size", 5.0, 400.0, 60.0, 1.0, Some(c" %"), None),
    number(c"detail", c"Detail", 1.0, 6.0, 5.0, 1.0, None, None),
    number(c"density", c"Density", 0.0, 100.0, 65.0, 1.0, Some(c" %"), None),
    number(c"swirl", c"Swirl", 0.0, 200.0, 60.0, 1.0, Some(c" %"), None),
    number(c"flow", c"Flow", -5.0, 5.0, 0.1, 0.01, Some(c" /s"), None),
    number(c"dust", c"Dust", 0.0, 100.0, 50.0, 1.0, Some(c" %"), None),
    group_end(),
    group(c"Spiral", false),
    number(c"arms", c"Arms", 0.0, 8.0, 0.0, 1.0, None, None),
    number(c"twist", c"Twist", -1080.0, 1080.0, 240.0, 1.0, Some(c"°"), None),
    number(c"spin", c"Spin", -90.0, 90.0, 0.0, 0.1, Some(c"°/s"), None),
    point(c"center", c"Centre", 50.0, 50.0, None),
    number(c"radius", c"Radius", 5.0, 200.0, 45.0, 0.5, Some(c" %"), None),
    number(c"tilt", c"Tilt", 0.0, 80.0, 0.0, 0.5, Some(c"°"), None),
    group_end(),
    group(c"Stars", false),
    number(c"stars", c"Stars", 0.0, 100.0, 8.0, 0.1, None, None),
    number(c"starSize", c"Star Size", 0.2, 10.0, 1.2, 0.05, Some(c" px"), None),
    number(c"twinkle", c"Twinkle", 0.0, 100.0, 40.0, 1.0, Some(c" %"), None),
    group_end(),
    group(c"Light", false),
    color(c"color", c"Colour", 0.95, 0.3, 0.75, 1.0),
    color(c"second", c"Second Colour", 0.25, 0.45, 1.0, 1.0),
    color(c"core", c"Core Colour", 1.0, 0.92, 0.8, 1.0),
    number(c"coreGlow", c"Core Glow", 0.0, 400.0, 0.0, 1.0, Some(c" %"), None),
    number(c"coreSize", c"Core Size", 1.0, 100.0, 12.0, 0.5, Some(c" %"), None),
    number(c"brightness", c"Brightness", 0.0, 400.0, 100.0, 1.0, Some(c" %"), None),
    group_end(),
    choice(c"background", c"Background", c"Over the Layer\nOn Black\nNebula Only\nInside the Layer", 4, 0),
    number(c"amount", c"Amount", 0.0, 100.0, 100.0, 1.0, Some(c" %"), None),
]);
pub(crate) static NEBULA_HELP: Shared<[*const c_char; 32]> = Shared([
    c"Another sky: where the gas, the dust and the stars fall".as_ptr(),
    std::ptr::null(),
    c"How big the clouds are, as a share of the box's width".as_ptr(),
    c"How many finer and finer layers of detail the clouds have".as_ptr(),
    c"How much of the sky the gas fills; 0 leaves only the stars and the glow at Centre".as_ptr(),
    c"How much the clouds are swirled and stretched".as_ptr(),
    c"How fast the swirled clouds churn, in cloud sizes a second".as_ptr(),
    c"How much dark dust drifts through the gas, the stars and the glow".as_ptr(),
    std::ptr::null(),
    std::ptr::null(),
    c"How many spiral arms the gas gathers into round Centre; 0 leaves it an open cloud".as_ptr(),
    c"How far the arms wind round from Centre out to Radius".as_ptr(),
    c"How fast the clouds turn round Centre, degrees a second".as_ptr(),
    c"Where the clouds turn and the core glows, across and down the box".as_ptr(),
    c"How far the galaxy reaches from Centre, as a share of the box's width; it fades out past it".as_ptr(),
    c"How far the clouds and the core are tipped back, squashed toward a flat ellipse".as_ptr(),
    std::ptr::null(),
    std::ptr::null(),
    c"How many stars there are in each 100 by 100 layer pixels".as_ptr(),
    c"How big the stars are, in layer pixels; the brightest are bigger".as_ptr(),
    c"How much the stars flicker, each at a pace of its own".as_ptr(),
    std::ptr::null(),
    std::ptr::null(),
    c"The gas's colour".as_ptr(),
    c"The colour the gas turns to across the sky".as_ptr(),
    c"The colour of the glow at Centre, and of the gas where it is thickest".as_ptr(),
    c"How bright the glow at Centre is".as_ptr(),
    c"How far the glow at Centre reaches, as a share of the box's width".as_ptr(),
    c"How bright the nebula is".as_ptr(),
    std::ptr::null(),
    c"What the nebula is laid on: the layer, screened over it; black; nothing; or nothing, but only inside the layer".as_ptr(),
    c"How much of the nebula's picture replaces the layer's".as_ptr(),
]);
pub(crate) const NEBULA_SHADER: &str = concat!(
    pop_glsl!(),
    pop_fill_glsl!(),
    pop_noise_glsl!(),
    "vec4 wavyEffect(vec4 v,vec2 p,vec2 s){float amount=clamp(values[33]/100.,0.,1.);if(amount<=0.)return v;",
    "vec4 box=popBox(s);float sc=wavyScale>0.?wavyScale:1.,t=wavySeconds;uint seed=uint(max(0,popWhole(values[0])));",
    "float cell=max(clamp(values[1],5.,400.)/100.*box.z,1.);int detail=clamp(popWhole(values[2]),1,6);",
    "float lo=1.-.8*(clamp(values[3],0.,100.)/100.),swirl=clamp(values[4],0.,200.)/100.*1.5;",
    "float flowAt=clamp(values[5],-5.,5.)*t,dust=clamp(values[6],0.,100.)/100.;int arms=clamp(popWhole(values[7]),0,8);",
    "float twist=radians(clamp(values[8],-1080.,1080.)),turn=popTurn(clamp(values[9],-90.,90.)*t/360.);",
    "float cs=cos(turn),sn=sin(turn),cx=box.x+box.z*clamp(values[10]/100.,-1.,2.);",
    "float cy=box.y+box.w*clamp(values[11]/100.,-1.,2.),radius=max(clamp(values[12],5.,200.)/100.*box.z,1.);",
    "float squash=1./cos(radians(clamp(values[13],0.,80.))),stars=clamp(values[14],0.,100.);",
    "float starCell=stars>0.?100.*sc/sqrt(stars):0.,starSize=clamp(values[15],.2,10.)*sc;",
    "float twinkle=clamp(values[16],0.,100.)/100.;vec4 colour=popColour(17),second=popColour(21),core=popColour(25);",
    "float coreGlow=clamp(values[29],0.,400.)/100.,coreSize=max(clamp(values[30],1.,100.)/100.*box.z,.5);",
    "float brightness=clamp(values[31],0.,400.)/100.;int background=clamp(popWhole(values[32]),0,3);",
    "float dx=p.x-cx,dy=(p.y-cy)*squash,gx=dx*cs+dy*sn,gy=dy*cs-dx*sn,r=sqrt(dx*dx+dy*dy),env=1.,armLight=1.;",
    "if(arms>0){float rr=r/radius;if(rr>2.2)env=0.;else{float th=r>1e-4?atan(gy,gx):0.;",
    "float wave=.5+.5*cos(popTurn(float(arms)*(th-twist*rr)/6.28318531));env=exp(-3.*rr*rr);",
    "armLight=.25+.75*wave*wave;}}",
    "vec3 sum=vec3(0.);float absorb=1.;",
    "if((lo<1.||dust>0.)&&env>0.){vec2 q=vec2(gx,gy)/cell,w=q;",
    "if(swirl>0.){float ax=popLayered(q+vec2(5.2+flowAt,1.3),3,seed),ay=popLayered(q+vec2(1.7,9.2-flowAt),3,seed);",
    "w=q+swirl*vec2(2.*ax-1.,2.*ay-1.);}",
    "if(lo<1.){float cover=popSmooth((popLayered(w,detail,seed)-lo)/.35);if(cover>0.){",
    "vec4 tint=colour+(second-colour)*popSmooth((popLayered(.5*w+vec2(31.4,47.1),2,seed)-.35)/.3);",
    "float hot=cover*cover;hot*=hot;tint+=(core-tint)*hot;sum+=tint.rgb*(tint.a*cover*env*armLight);}}",
    "if(dust>0.)absorb=1.-dust*env*popSmooth((popLayered(1.7*w+vec2(13.1,3.7),detail<4?detail:4,seed)-.5)/.15);}",
    "if(coreGlow>0.){float k=r/coreSize;sum+=core.rgb*(core.a*coreGlow*exp(-k*k));}",
    "if(starCell>0.){vec2 fromMid=p-(box.xy+box.zw*.5),g=floor(fromMid/starCell);",
    "for(int dj=-1;dj<=1;++dj)for(int di=-1;di<=1;++di){vec2 cellAt=g+vec2(float(di),float(dj));",
    "int i=int(cellAt.x)+1048576,j=int(cellAt.y)+1048576;float hb=popHashed(i,j,seed,82u);",
    "float size=min(starSize*(.5+hb),starCell/3.);",
    "vec2 d=(cellAt+vec2(popHashed(i,j,seed,80u),popHashed(i,j,seed,81u)))*starCell-fromMid;",
    "float d2=d.x*d.x+d.y*d.y;if(d2>=9.*size*size)continue;float hb2=hb*hb,peak=.12+.88*hb2*hb2;",
    "if(twinkle>0.)peak*=1.-twinkle*(.5+.5*sin(popTurn(t*(.4+2.2*popHashed(i,j,seed,83u))+popHashed(i,j,seed,84u))));",
    "float hc=popHashed(i,j,seed,85u);sum+=vec3(.78+.22*hc,.86+.04*hc,1.-.25*hc)*(peak*exp(-d2/(size*size)));}}",
    "vec4 pre=vec4(v.rgb*v.a,v.a);vec3 l=min(vec3(1.),brightness*absorb*sum);float most=max(l.r,max(l.g,l.b));vec4 lit;",
    "if(background==0){lit.rgb=pre.rgb+l*(1.-pre.rgb);lit.a=min(1.,max(max(pre.a,lit.r),max(lit.g,lit.b)));}",
    "else if(background==1)lit=vec4(l,1.);else{float inside=background==3?pre.a:1.;lit=vec4(l*inside,most*inside);}",
    "return popStraight(pre*(1.-amount)+lit*amount);}",
    "\0"
);
