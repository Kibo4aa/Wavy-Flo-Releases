// ---- Rain on Glass -------------------------------------------------------------------------
// Drops on a pane of glass in front of the layer, each a little lens: the
// picture seen through it is bent toward its middle -- past 100 per cent of
// Refraction turned upside down, the way a drop on a window shows the street
// -- its rim darker, a glint where the light catches it. Now and then a bigger
// drop runs down the pane, wandering as it goes and leaving a trail of
// droplets that dry away behind it. Mist fogs the glass between the drops,
// blurring the picture behind and paling it toward Mist Colour; the drops,
// and the ways the runners wipe, stay clear. The glass is the layer's box.
//
// The still drops sit in square cells two and a half Drop Sizes wide, laid
// from the box's middle, as many to a cell as Drops needs; a pixel asks its own
// cell and the eight round it. The runners run down lanes four of their widths
// wide, laid from the middle too, a few in turn in each, and a pixel asks its
// own lane and the two beside it. Of the drops over a
// pixel the one standing highest shows. The card blurs the mist across and
// then down in two passes before the drops; the processor blurs it the same
// way first, and lays out each frame's drops once rather than per pixel.
use super::*;

const RG_SEED: usize = 0;
const RG_DROPS: usize = 1;
const RG_SIZE: usize = 2;
const RG_VARIETY: usize = 3;
const RG_WOBBLE: usize = 4;
const RG_RUNNERS: usize = 5;
const RG_RUN_SPEED: usize = 6;
const RG_RUNNER_SIZE: usize = 7;
const RG_TRAIL: usize = 8;
const RG_REFRACTION: usize = 9;
const RG_EDGES: usize = 10;
const RG_HIGHLIGHT: usize = 11;
const RG_LIGHT: usize = 12;
const RG_MIST: usize = 13;
const RG_MIST_BLUR: usize = 14;
const RG_MIST_COLOUR: usize = 15;
const RG_CLEARING: usize = RG_MIST_COLOUR + 4;
const RG_AMOUNT: usize = RG_CLEARING + 1;
// Where each control sits in the panel's list, its groups counted.
const RGP_VARIETY: i32 = 4;
const RGP_WOBBLE: i32 = 5;
const RGP_RUN_SPEED: i32 = 9;
const RGP_RUNNER_SIZE: i32 = 10;
const RGP_TRAIL: i32 = 11;
const RGP_LIGHT: i32 = 17;
const RGP_MIST_BLUR: i32 = 21;
const RGP_MIST_COLOUR: i32 = 22;
const RGP_CLEARING: i32 = 23;
const _: () = assert!(RG_LIGHT == 12 && RG_MIST_COLOUR == 15 && RG_CLEARING == 19 && RG_AMOUNT == 20, "the values' places the shader reads");
#[inline]
fn glass_unit(h: u32) -> f32 {
    (h >> 8) as f32 / 16777216.0
}
#[inline]
fn glass_smooth(t: f32) -> f32 {
    let t = clamp(t, 0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}
fn glass_still(v: &[f32]) -> bool {
    if !(clamp(value(v, RG_AMOUNT, 100.0), 0.0, 100.0) > 0.0) {
        return true;
    }
    if clamp(value(v, RG_MIST, 0.0), 0.0, 100.0) > 0.0 {
        return false;
    }
    let drops = clamp(value(v, RG_DROPS, 30.0), 0.0, 100.0) > 0.0 || clamp(value(v, RG_RUNNERS, 0.5), 0.0, 20.0) > 0.0;
    let seen = clamp(value(v, RG_REFRACTION, 300.0), 0.0, 1000.0) > 0.0
        || clamp(value(v, RG_EDGES, 45.0), 0.0, 100.0) > 0.0
        || clamp(value(v, RG_HIGHLIGHT, 60.0), 0.0, 200.0) > 0.0;
    !(drops && seen)
}
pub(crate) unsafe extern "C" fn glass_inert(v: *const f32, n: i32) -> i32 {
    i32::from(glass_still(values(v, n)))
}
pub(crate) unsafe extern "C" fn glass_varies(v: *const f32, n: i32) -> i32 {
    let v = values(v, n);
    i32::from(!glass_still(v) && clamp(value(v, RG_RUNNERS, 0.5), 0.0, 20.0) > 0.0)
}
pub(crate) unsafe extern "C" fn glass_controls(v: *const f32, n: i32, parameter: i32) -> u32 {
    let v = values(v, n);
    let drops = value(v, RG_DROPS, 30.0) > 0.0;
    let runners = value(v, RG_RUNNERS, 0.5) > 0.0;
    let misted = value(v, RG_MIST, 0.0) > 0.0;
    let mut dimmed = false;
    if parameter == RGP_VARIETY {
        dimmed = !drops;
    } else if parameter == RGP_WOBBLE {
        dimmed = !drops && !runners;
    } else if parameter == RGP_RUN_SPEED || parameter == RGP_RUNNER_SIZE || parameter == RGP_TRAIL {
        dimmed = !runners;
    } else if parameter == RGP_LIGHT {
        dimmed = !(value(v, RG_HIGHLIGHT, 60.0) > 0.0);
    } else if parameter == RGP_MIST_BLUR || parameter == RGP_MIST_COLOUR {
        dimmed = !misted;
    } else if parameter == RGP_CLEARING {
        dimmed = !misted || !runners;
    }
    if dimmed {
        WFX_CONTROL_DIMMED
    } else {
        0
    }
}
/// The mist is blurred where there is mist and a blur at least half a pixel wide.
fn glass_blurred(v: &[f32], scale: f64) -> bool {
    clamp(value(v, RG_MIST, 0.0), 0.0, 100.0) > 0.0 && clamp(value(v, RG_MIST_BLUR, 10.0), 0.0, 100.0) * scale as f32 >= 0.5
}
pub(crate) unsafe extern "C" fn glass_shader_passes(v: *const f32, n: i32, context: *const Context) -> i32 {
    let v = values(v, n);
    let scale = Context::read(context).map_or(1.0, |c| scale_of(&c));
    if glass_blurred(v, scale) {
        3
    } else {
        1
    }
}
/// A frame's rain, in raster pixels and seconds, in floats as the card has them.
#[derive(Clone, Copy)]
struct GlassRain {
    bx: f32,
    by: f32,
    bw: f32,
    bh: f32,
    /// The middle of the box, which the drops' cells and the runners' lanes
    /// are laid from.
    mid_x: f32,
    mid_y: f32,
    seconds: f32,
    size: f32,
    cell: f32,
    spread: f32,
    wobble: f32,
    per_cell: f32,
    part: f32,
    drop_slots: i32,
    /// The first cell across and down, and how many cells there are each way.
    cell_x0: i32,
    cell_y0: i32,
    across: i32,
    down: i32,
    rr: f32,
    lane: f32,
    speed: f32,
    dry: f32,
    period: f32,
    per_lane: f32,
    run_part: f32,
    trail: f32,
    spacing: f32,
    wander: f32,
    wave: f32,
    ys: f32,
    run_slots: i32,
    /// The first lane, and how many lanes there are.
    lane0: i32,
    lanes: i32,
    bend: f32,
    edges: f32,
    highlight: f32,
    lx: f32,
    ly: f32,
    mist: f32,
    clearing: f32,
    sigma: f32,
    amount: f32,
    blurred: bool,
    mist_colour: Colour,
    seed: u32,
    run_seed: u32,
}
fn glass_rain(v: &[f32], context: &Context, area: &Rect) -> GlassRain {
    let scale = scale_of(context) as f32;
    let bx = area.x as f32;
    let by = area.y as f32;
    let bw = area.w as f32;
    let bh = area.h as f32;
    let seconds = context.seconds as f32;
    let size = clamp(value(v, RG_SIZE, 10.0), 2.0, 200.0) * scale;
    let cell = 2.5 * size;
    let spread = 0.85 * clamp(value(v, RG_VARIETY, 70.0), 0.0, 100.0) / 100.0;
    let wobble = clamp(value(v, RG_WOBBLE, 30.0), 0.0, 100.0) / 100.0;
    // Enough drops to a cell to cover Drops of the glass, were none to overlap.
    let mean_square = 1.0 - spread + spread * spread / 3.0;
    let per_cell = clamp(value(v, RG_DROPS, 30.0), 0.0, 100.0) / 100.0 * 6.25 / (3.14159265 * mean_square);
    let drop_slots = trunc_i32(min(per_cell, 12.0).floor());
    let part = if per_cell >= 12.0 { 0.0 } else { per_cell - drop_slots as f32 };
    // The cells and the lanes are laid from the box's middle: the drops stay
    // put on the layer however its raster is framed, and Drop Size and Runner
    // Size spread them out of its middle.
    let (mid_x, mid_y) = (bx + bw * 0.5, by + bh * 0.5);
    let cell_x0 = trunc_i32((-0.5 * bw / cell).floor());
    let cell_y0 = trunc_i32((-0.5 * bh / cell).floor());
    let across = trunc_i32((0.5 * bw / cell).ceil()) - cell_x0;
    let down = trunc_i32((0.5 * bh / cell).ceil()) - cell_y0;
    // A runner takes `travel` to run from above the box to below it, and its
    // trail `dry` more to dry away; then its slot starts another.
    let rr = max(size * clamp(value(v, RG_RUNNER_SIZE, 140.0), 20.0, 400.0) / 100.0, 1.0);
    let lane = 4.0 * rr;
    let speed = clamp(value(v, RG_RUN_SPEED, 180.0), 5.0, 5000.0) * scale;
    let travel = (bh + 4.0 * rr) / speed;
    let dry = 0.6 * travel;
    let period = travel + dry;
    let lane0 = trunc_i32((-0.5 * bw / lane).floor());
    let lanes = trunc_i32((0.5 * bw / lane).ceil()) - lane0;
    let per_lane = clamp(value(v, RG_RUNNERS, 0.5), 0.0, 20.0) * lane / max(bw, 1.0) * period;
    let run_slots = trunc_i32(min(per_lane, 6.0).floor());
    let run_part = if per_lane >= 6.0 { 0.0 } else { per_lane - run_slots as f32 };
    let trail = clamp(value(v, RG_TRAIL, 60.0), 0.0, 100.0) / 100.0;
    let spacing = 1.6 * rr;
    let wander = 1.2 * wobble * rr;
    let wave = 14.0 * rr;
    let ys = by - 2.0 * rr;
    let mut turns = value(v, RG_LIGHT, -45.0) / 360.0;
    turns -= turns.floor();
    let seed = scramble((max(0, whole(v, RG_SEED, 1)) as u32).wrapping_mul(7919).wrapping_add(23));
    GlassRain {
        bx,
        by,
        bw,
        bh,
        mid_x,
        mid_y,
        seconds,
        size,
        cell,
        spread,
        wobble,
        per_cell,
        part,
        drop_slots,
        cell_x0,
        cell_y0,
        across,
        down,
        rr,
        lane,
        speed,
        dry,
        period,
        per_lane,
        run_part,
        trail,
        spacing,
        wander,
        wave,
        ys,
        run_slots,
        lane0,
        lanes,
        bend: clamp(value(v, RG_REFRACTION, 300.0), 0.0, 1000.0) / 100.0,
        edges: clamp(value(v, RG_EDGES, 45.0), 0.0, 100.0) / 100.0,
        highlight: clamp(value(v, RG_HIGHLIGHT, 60.0), 0.0, 200.0) / 100.0,
        lx: (turns * TAU).sin(),
        ly: -(turns * TAU).cos(),
        mist: clamp(value(v, RG_MIST, 0.0), 0.0, 100.0) / 100.0,
        clearing: clamp(value(v, RG_CLEARING, 100.0), 0.0, 100.0) / 100.0,
        sigma: max(clamp(value(v, RG_MIST_BLUR, 10.0), 0.0, 100.0) * scale / 3.0, 0.3),
        amount: clamp(value(v, RG_AMOUNT, 100.0), 0.0, 100.0) / 100.0,
        blurred: glass_blurred(v, scale_of(context)),
        mist_colour: colour_at(v, RG_MIST_COLOUR, Colour { r: 0.78, g: 0.82, b: 0.86, a: 1.0 }),
        seed,
        run_seed: scramble(seed.wrapping_add(0x51ED270B)),
    }
}
/// The still drop in slot k of cell (i, j): where it sits, its size, and the
/// turns of its wobble.
#[derive(Clone, Copy)]
struct GlassDrop {
    x: f32,
    y: f32,
    r: f32,
    reach: f32,
    ca: f32,
    sa: f32,
    cb: f32,
    sb: f32,
}
/// None when the slot is empty or the drop lies outside the box.
fn glass_drop(g: &GlassRain, i: i32, j: i32, k: i32) -> Option<GlassDrop> {
    let h0 = scramble(g.seed ^ (i as u32).wrapping_mul(0x8DA6B343) ^ (j as u32).wrapping_mul(0xD8163841) ^ (k as u32).wrapping_mul(0xCB1AB31F));
    if k == g.drop_slots && !(glass_unit(h0) < g.part) {
        return None;
    }
    let h1 = scramble(h0.wrapping_add(0x6C8E9CF5));
    let h2 = scramble(h1.wrapping_add(0x6C8E9CF5));
    let h3 = scramble(h2.wrapping_add(0x6C8E9CF5));
    let h4 = scramble(h3.wrapping_add(0x6C8E9CF5));
    let h5 = scramble(h4.wrapping_add(0x6C8E9CF5));
    let x = g.mid_x + (i as f32 + glass_unit(h1)) * g.cell;
    let y = g.mid_y + (j as f32 + glass_unit(h2)) * g.cell;
    if !(x >= g.bx && y >= g.by && x < g.bx + g.bw && y < g.by + g.bh) {
        return None;
    }
    let r = g.size * (1.0 - g.spread * glass_unit(h3));
    let reach = r * (1.0 + 0.28 * g.wobble) + 1.0;
    let ta = TAU * glass_unit(h4);
    let tb = TAU * glass_unit(h5);
    Some(GlassDrop { x, y, r, reach, ca: ta.cos(), sa: ta.sin(), cb: tb.cos(), sb: tb.sin() })
}
/// Where a runner's path is across at a height of the raster. Its wander is
/// measured down from where runners start, just above the box: it stays put
/// on the layer however its raster is framed.
#[inline]
fn glass_path(g: &GlassRain, x0: f32, phase: f32, y: f32) -> f32 {
    let turns = (y - g.ys) / g.wave + phase;
    x0 + g.wander * (TAU * (turns - turns.floor())).sin()
}
/// The runner in slot k of a lane now: where its path starts across, its
/// wander's phase, how long it has run, where its head is, and the hash its
/// trail's droplets come from.
#[derive(Clone, Copy)]
struct GlassRunner {
    x0: f32,
    phase: f32,
    age: f32,
    xh: f32,
    yh: f32,
    h1: u32,
    first_droplet: usize,
}
/// None when the slot is empty.
fn glass_runner(g: &GlassRain, lane_index: i32, k: i32) -> Option<GlassRunner> {
    let h0 = scramble(g.run_seed ^ (lane_index as u32).wrapping_mul(0x9E3779B1) ^ (k as u32).wrapping_mul(0x85EBCA77));
    let shifted = g.seconds + glass_unit(h0) * g.period;
    let m = (shifted / g.period).floor();
    let age = shifted - m * g.period;
    let h1 = scramble(h0 ^ (trunc_i32(m) as u32).wrapping_mul(0x9E3779B9));
    if k == g.run_slots && !(glass_unit(h1) < g.run_part) {
        return None;
    }
    let h2 = scramble(h1.wrapping_add(0x6C8E9CF5));
    let h3 = scramble(h2.wrapping_add(0x6C8E9CF5));
    let x0 = g.mid_x + (lane_index as f32 + 0.25 + 0.5 * glass_unit(h2)) * g.lane;
    let phase = glass_unit(h3);
    let yh = g.ys + g.speed * age;
    let xh = glass_path(g, x0, phase, yh);
    Some(GlassRunner { x0, phase, age, xh, yh, h1, first_droplet: 0 })
}
/// Droplet q of a runner's trail: where it sits and how big it still is; off
/// where the slot drew none, the head has not passed yet, or it has dried.
#[derive(Clone, Copy)]
struct GlassDroplet {
    x: f32,
    y: f32,
    r: f32,
    on: bool,
}
fn glass_droplet(g: &GlassRain, r: &GlassRunner, q: i32) -> GlassDroplet {
    let mut e = GlassDroplet { x: 0.0, y: g.ys + (q as f32 + 0.5) * g.spacing, r: 0.0, on: false };
    let since = r.age - (e.y - g.ys) / g.speed;
    if !(since >= 0.0 && since < g.dry) {
        return e;
    }
    let e0 = scramble(r.h1 ^ (q as u32).wrapping_mul(0x27D4EB2F));
    if !(glass_unit(e0) < g.trail) {
        return e;
    }
    let e1 = scramble(e0.wrapping_add(0x6C8E9CF5));
    let e2 = scramble(e1.wrapping_add(0x6C8E9CF5));
    e.x = glass_path(g, r.x0, r.phase, e.y) + g.rr * 0.35 * (2.0 * glass_unit(e2) - 1.0);
    e.r = g.rr * (0.2 + 0.25 * glass_unit(e1)) * (1.0 - since / g.dry);
    e.on = e.r > 0.0;
    e
}
/// What stands highest over each pixel of a row so far: how much of the pixel it
/// covers, the way out from its middle there, how far out (1 at its rim) and its
/// radius that way, and which drop it is. Below 0 nothing stands there.
struct GlassTops {
    best: Vec<f32>,
    cover: Vec<f32>,
    nx: Vec<f32>,
    ny: Vec<f32>,
    sn: Vec<f32>,
    radius: Vec<f32>,
    which: Vec<i32>,
    /// How far the runners wiped the mist away.
    wiped: Vec<f32>,
}
impl GlassTops {
    fn new(wide: usize) -> GlassTops {
        let row = || vec![0.0f32; wide];
        GlassTops { best: row(), cover: row(), nx: row(), ny: row(), sn: row(), radius: row(), which: vec![0; wide], wiped: row() }
    }
}
/// A drop as it is laid: its middle, its radius, how far it can reach, its
/// wobble's turns, and how far it is stretched upward.
#[derive(Clone, Copy)]
struct GlassShape {
    x: f32,
    y: f32,
    r: f32,
    reach: f32,
    wob: f32,
    turns: [f32; 4],
    stretch: f32,
}
/// The shape laid over pixels from..to of the row whose middles are `px` across and
/// `py` down, its outline strayed by its wobble's turns: kept where it stands higher
/// than the drop so far.
#[inline(always)]
fn glass_touch(d: &GlassShape, which: i32, px: &[f32], py: f32, from: usize, to: usize, tops: &mut GlassTops) {
    if (py - d.y).abs() > d.reach {
        return;
    }
    // (With a pixel to spare; which of them it reaches is asked of each.)
    let left = from + px[from..to].partition_point(|x| *x < d.x - d.reach - 1.0);
    let right = left + px[left..to].partition_point(|x| *x <= d.x + d.reach + 1.0);
    if left >= right {
        return;
    }
    let GlassShape { x: cx, r, reach, wob, turns: [ca, sa, cb, sb], .. } = *d;
    let dy_raw = py - d.y;
    let dy = if dy_raw < 0.0 { dy_raw / d.stretch } else { dy_raw };
    let part = left..right;
    let (best, cover, which_there) = (&mut tops.best[part.clone()], &mut tops.cover[part.clone()], &mut tops.which[part.clone()]);
    let (nx, ny, sn_there, radius_there) = (&mut tops.nx[part.clone()], &mut tops.ny[part.clone()], &mut tops.sn[part.clone()], &mut tops.radius[part.clone()]);
    for (n, &px) in px[part].iter().enumerate() {
        let dx = px - cx;
        let dist = (dx * dx + dy * dy).sqrt();
        let off = dist > 1e-4;
        let cos_t = if off { dx / dist } else { 1.0 };
        let sin_t = if off { dy / dist } else { 0.0 };
        let strayed = r
            * (1.0
                + wob
                    * (0.18 * (2.0 * sin_t * cos_t * ca + (cos_t * cos_t - sin_t * sin_t) * sa)
                        + 0.1 * ((3.0 * sin_t - 4.0 * sin_t * sin_t * sin_t) * cb + (4.0 * cos_t * cos_t * cos_t - 3.0 * cos_t) * sb)));
        let radius = if wob > 0.0 { strayed } else { r };
        let sn = dist / radius;
        let covered = clamp((1.0 - sn) * radius + 0.5, 0.0, 1.0);
        let height = radius * max(1.0 - sn * sn, 0.0).sqrt();
        let higher = (dx.abs() <= reach) & (covered > 0.0) & (height > best[n]);
        best[n] = if higher { height } else { best[n] };
        cover[n] = if higher { covered } else { cover[n] };
        nx[n] = if higher { cos_t } else { nx[n] };
        ny[n] = if higher { sin_t } else { ny[n] };
        sn_there[n] = if higher { sn } else { sn_there[n] };
        radius_there[n] = if higher { radius } else { radius_there[n] };
        which_there[n] = if higher { which } else { which_there[n] };
    }
}
pub(crate) unsafe extern "C" fn glass_process(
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
    if width <= 0 || height <= 0 || glass_still(v) {
        return 0;
    }
    let g = glass_rain(v, &context, &box_of(&context, width, height));
    // The glass: the raster's pixels whose middles lie in the box.
    let gx0 = trunc_i32(clamp((g.bx - 0.5).ceil(), 0.0, width as f32));
    let gy0 = trunc_i32(clamp((g.by - 0.5).ceil(), 0.0, height as f32));
    let gx1 = trunc_i32(clamp((g.bx + g.bw - 0.5).ceil() - 1.0, -1.0, (width - 1) as f32));
    let gy1 = trunc_i32(clamp((g.by + g.bh - 0.5).ceil() - 1.0, -1.0, (height - 1) as f32));
    if gx1 < gx0 || gy1 < gy0 {
        return 0;
    }
    let gw = gx1 - gx0 + 1;
    let gh = gy1 - gy0 + 1;
    let (gwu, wu) = (gw as usize, width as usize);
    let count = gwu * gh as usize * 4;
    let rows = Pixels::new(pixels, stride);
    // The glass as it came, premultiplied: what the drops bend and the mist blurs.
    let mut kept_buffer = Scratch::new(count);
    let kept_ptr = Shared32(kept_buffer.as_mut_ptr());
    for_rows(&context, gh, #[inline(always)] |begin, end| {
        for y in begin..end {
            // SAFETY: row gy0 + y of the picture is only read; row y of the copy is this worker's alone.
            unsafe {
                std::ptr::copy_nonoverlapping(rows.row_ptr(gy0 + y).add(gx0 as usize * 4) as *const f32, kept_ptr.at(y as usize * gwu * 4), gwu * 4);
            }
        }
    });
    // The mist: the glass blurred across and then down as the card does it, a
    // Gaussian a third of Mist Blur wide with the glass's edge held.
    let mut across_buffer = Scratch::new(if g.blurred { count } else { 0 });
    let mut mist_buffer = Scratch::new(if g.blurred { count } else { 0 });
    let mut misty_ptr = kept_ptr;
    if g.blurred {
        let reach = trunc_i32((g.sigma * 3.0 - 0.001).ceil());
        let gap = max(1, (reach + 47) / 48);
        let taps = reach / gap;
        let mut weights = vec![0.0f32; (2 * taps + 1) as usize];
        let mut total = 0.0f32;
        for j in -taps..=taps {
            let d = (j * gap) as f32;
            weights[(j + taps) as usize] = (-d * d / (2.0 * g.sigma * g.sigma)).exp();
            total += weights[(j + taps) as usize];
        }
        let across = Shared32(across_buffer.as_mut_ptr());
        let blurred = Shared32(mist_buffer.as_mut_ptr());
        let weights = &weights;
        // A tap at a time over the whole row, so several pixels are added at once.
        for_rows(&context, gh, #[inline(always)] |begin, end| {
            let past = (taps * gap) as usize;
            // The row with its edge held on either side, as far as the taps reach.
            let mut held = vec![0.0f32; (gwu + 2 * past) * 4];
            for y in begin..end {
                // SAFETY: row y of the glass is only read; row y of the across pass is this worker's alone.
                let from = unsafe { std::slice::from_raw_parts(kept_ptr.at(y as usize * gwu * 4) as *const f32, gwu * 4) };
                let o = unsafe { std::slice::from_raw_parts_mut(across.at(y as usize * gwu * 4), gwu * 4) };
                held[past * 4..][..gwu * 4].copy_from_slice(from);
                for x in 0..past {
                    held[x * 4..][..4].copy_from_slice(&from[..4]);
                    held[(past + gwu + x) * 4..][..4].copy_from_slice(&from[(gwu - 1) * 4..]);
                }
                o.fill(0.0);
                for (j, &w) in weights.iter().enumerate() {
                    for (o, t) in o.iter_mut().zip(&held[j * gap as usize * 4..]) {
                        *o += w * *t;
                    }
                }
                for o in o {
                    *o /= total;
                }
            }
        });
        for_rows(&context, gh, #[inline(always)] |begin, end| {
            for y in begin..end {
                // SAFETY: the across pass is only read; row y of the blurred is this worker's alone.
                let o = unsafe { std::slice::from_raw_parts_mut(blurred.at(y as usize * gwu * 4), gwu * 4) };
                o.fill(0.0);
                for (j, &w) in (-taps..=taps).zip(weights) {
                    let row = clamp(y + j * gap, 0, gh - 1) as usize;
                    // SAFETY: a row of the across pass.
                    let from = unsafe { std::slice::from_raw_parts(across.at(row * gwu * 4) as *const f32, gwu * 4) };
                    for (o, t) in o.iter_mut().zip(from) {
                        *o += w * *t;
                    }
                }
                for o in o {
                    *o /= total;
                }
            }
        });
        misty_ptr = blurred;
    }
    // SAFETY: every worker is done; these two are only read from here on.
    let kept: &[f32] = std::slice::from_raw_parts(kept_ptr.at(0) as *const f32, count);
    let misty: &[f32] = std::slice::from_raw_parts(misty_ptr.at(0) as *const f32, count);
    // This frame's still drops, cell by cell, and its runners, lane by lane,
    // with their trails' droplets: worked out once here, where the card works
    // out each pixel's own. Both go through them in the same order.
    let mut drops: Vec<GlassDrop> = Vec::new();
    let mut cell_first: Vec<usize> = Vec::new();
    if g.per_cell > 0.0 {
        cell_first.reserve(max(0, g.across) as usize * max(0, g.down) as usize + 1);
        for j in g.cell_y0..g.cell_y0 + g.down {
            for i in g.cell_x0..g.cell_x0 + g.across {
                cell_first.push(drops.len());
                for k in 0..=g.drop_slots {
                    if let Some(d) = glass_drop(&g, i, j, k) {
                        drops.push(d);
                    }
                }
            }
        }
        cell_first.push(drops.len());
    }
    let mut runners: Vec<GlassRunner> = Vec::new();
    let mut lane_first: Vec<usize> = Vec::new();
    let mut droplets: Vec<GlassDroplet> = Vec::new();
    let per_trail = if g.per_lane > 0.0 { trunc_i32((g.speed * g.period / g.spacing).ceil()).wrapping_add(1) } else { 0 };
    if g.per_lane > 0.0 {
        for lane_index in g.lane0..g.lane0 + g.lanes {
            lane_first.push(runners.len());
            for k in 0..=g.run_slots {
                let Some(mut r) = glass_runner(&g, lane_index, k) else {
                    continue;
                };
                r.first_droplet = droplets.len();
                for q in 0..per_trail {
                    droplets.push(glass_droplet(&g, &r, q));
                }
                runners.push(r);
            }
        }
        lane_first.push(runners.len());
    }
    let (drops, cell_first, runners, lane_first, droplets) = (&drops, &cell_first, &runners, &lane_first, &droplets);
    // The glass as it came between pixels, mixed as the card mixes it, its edge held.
    let texel = {
        #[inline(always)]
        |tx: i32, ty: i32, c: usize| -> f32 {
            kept[((clamp(ty, gy0, gy1) - gy0) as usize * gwu + (clamp(tx, gx0, gx1) - gx0) as usize) * 4 + c]
        }
    };
    let seen = {
        #[inline(always)]
        |sx: f32, sy: f32| -> [f32; 4] {
            let qx = sx - 0.5;
            let qy = sy - 0.5;
            let fx = qx.floor();
            let fy = qy.floor();
            let ix = trunc_i32(fx);
            let iy = trunc_i32(fy);
            let tx = qx - fx;
            let ty = qy - fy;
            let mut out = [0.0f32; 4];
            for c in 0..4 {
                out[c] = (texel(ix, iy, c) * (1.0 - tx) + texel(ix.wrapping_add(1), iy, c) * tx) * (1.0 - ty)
                    + (texel(ix, iy.wrapping_add(1), c) * (1.0 - tx) + texel(ix.wrapping_add(1), iy.wrapping_add(1), c) * tx) * ty;
            }
            out
        }
    };
    // The pixels' middles across; and, the drops standing in cells and the runners in
    // lanes, each seen from its own and the two beside it, the pixels that see each
    // cell and each lane.
    let px: Vec<f32> = (0..gw).map(|xx| (gx0 + xx) as f32 + 0.5).collect();
    let seen_from = |size: f32, first: i32, count: i32| -> Vec<(usize, usize)> {
        let home: Vec<i32> = px.iter().map(|px| trunc_i32(((px - g.mid_x) / size).floor()).wrapping_sub(first)).collect();
        let past = |at: i32| home.partition_point(|h| *h < at);
        (0..max(0, count)).map(|i| (past(i - 1), past(i + 2))).collect()
    };
    let cells = if drops.is_empty() { Vec::new() } else { seen_from(g.cell, g.cell_x0, g.across) };
    let lanes = if lane_first.is_empty() { Vec::new() } else { seen_from(g.lane, g.lane0, g.lanes) };
    // Every drop there is, in the order each pixel meets them: the still ones, then
    // each runner with its trail.
    let mut shapes: Vec<GlassShape> = drops.iter().map(|d| GlassShape { x: d.x, y: d.y, r: d.r, reach: d.reach, wob: g.wobble, turns: [d.ca, d.sa, d.cb, d.sb], stretch: 1.0 }).collect();
    let first_runner = shapes.len();
    for r in runners {
        shapes.push(GlassShape { x: r.xh, y: r.yh, r: g.rr, reach: 1.35 * g.rr + 1.0, wob: 0.0, turns: [0.0; 4], stretch: 1.35 });
        for e in &droplets[r.first_droplet..][..max(0, per_trail) as usize] {
            shapes.push(GlassShape { x: e.x, y: e.y, r: e.r, reach: if e.on { e.r + 1.0 } else { -1.0 }, wob: 0.0, turns: [0.0; 4], stretch: 1.0 });
        }
    }
    let (px, cells, lanes, shapes) = (&px[..], &cells, &lanes, &shapes);
    let pale_to = [g.mist_colour.r, g.mist_colour.g, g.mist_colour.b];
    for_rows(&context, gh, #[inline(always)] |begin, end| {
        let mut tops = GlassTops::new(gwu);
        for yy in begin..end {
            let y = gy0 + yy;
            let py = y as f32 + 0.5;
            tops.best.fill(-1.0);
            if !drops.is_empty() {
                let hj = trunc_i32(((py - g.mid_y) / g.cell).floor());
                for dj in -1..=1i32 {
                    // The cells' row among those laid out.
                    let j = hj.wrapping_add(dj).wrapping_sub(g.cell_y0);
                    if j < 0 || j >= g.down {
                        continue;
                    }
                    let row = j as usize * g.across as usize;
                    for (i, &(from, to)) in cells.iter().enumerate() {
                        for k in cell_first[row + i]..cell_first[row + i + 1] {
                            glass_touch(&shapes[k], k as i32, px, py, from, to, &mut tops);
                        }
                    }
                }
            }
            if !lane_first.is_empty() {
                tops.wiped.fill(0.0);
                let q0 = trunc_i32(((py - g.ys) / g.spacing).floor());
                for (lane, &(from, to)) in lanes.iter().enumerate() {
                    for k in lane_first[lane]..lane_first[lane + 1] {
                        let r = &runners[k];
                        let head = first_runner + k * (1 + max(0, per_trail) as usize);
                        glass_touch(&shapes[head], head as i32, px, py, from, to, &mut tops);
                        // The way it wiped through the mist, misting over again.
                        if py < r.yh {
                            let since = r.age - (py - g.ys) / g.speed;
                            if since < g.dry {
                                let (path, left) = (glass_path(&g, r.x0, r.phase, py), 1.0 - since / g.dry);
                                for (wiped, px) in tops.wiped[from..to].iter_mut().zip(&px[from..to]) {
                                    let w = glass_smooth((0.9 * g.rr - (px - path).abs()) / (0.5 * g.rr));
                                    *wiped = max(*wiped, w * left);
                                }
                            }
                        }
                        for q in q0.wrapping_sub(1)..=q0.wrapping_add(1) {
                            if q >= 0 && q < per_trail {
                                let at = head + 1 + q as usize;
                                glass_touch(&shapes[at], at as i32, px, py, from, to, &mut tops);
                            }
                        }
                    }
                }
            }
            // SAFETY: row y of the picture, this worker's alone.
            let line = unsafe { rows.floats(y, wu * 4) };
            for xx in 0..gw {
                let n = xx as usize;
                let dropped = tops.best[n] >= 0.0;
                if !dropped && !(g.mist > 0.0) {
                    continue; // The clear glass, as it came.
                }
                let x = gx0 + xx;
                let px = px[n];
                let wiped = tops.wiped[n];
                // The glass, misted where it is not wiped clear; and the drop over it.
                let at = (yy as usize * gwu + xx as usize) * 4;
                let s0 = &kept[at..at + 4];
                let b0 = &misty[at..at + 4];
                let f = g.mist * (1.0 - g.clearing * wiped);
                let tint = 0.55 * f * g.mist_colour.a;
                let mut pane = [0.0f32; 4];
                for c in 0..4 {
                    pane[c] = s0[c] + (b0[c] - s0[c]) * f;
                }
                for c in 0..3 {
                    pane[c] = pane[c] * (1.0 - tint) + pale_to[c] * pane[3] * tint;
                }
                let mut shown = pane;
                if dropped {
                    let (sn, top) = (tops.sn[n], &shapes[tops.which[n] as usize]);
                    let offset = sn / max(1.0 - 0.8 * sn * sn, 0.2).sqrt() * g.bend * tops.radius[n];
                    let mut drop = seen(px - tops.nx[n] * offset, py - tops.ny[n] * offset);
                    let keep = 1.0 - g.edges * glass_smooth((sn - 0.55) / 0.45);
                    for c in 0..3 {
                        drop[c] *= keep;
                    }
                    let sx = px - (top.x + g.lx * (0.4 * top.r));
                    let sy = py - (top.y + g.ly * (0.4 * top.r));
                    let glint = g.highlight * (-(sx * sx + sy * sy) / max(0.04 * top.r * top.r, 1e-6)).exp();
                    for c in 0..3 {
                        drop[c] = min(drop[c] + glint * drop[3], drop[3]);
                    }
                    for c in 0..4 {
                        shown[c] = pane[c] + (drop[c] - pane[c]) * tops.cover[n];
                    }
                }
                let o = &mut line[x as usize * 4..x as usize * 4 + 4];
                for c in 0..4 {
                    o[c] = s0[c] + (shown[c] - s0[c]) * g.amount;
                }
            }
        }
    });
    0
}
// The same on the card: the mist blurred across and down in two passes when
// there is any, then each pixel's own cells and lanes, gone through in the
// processor's order.
pub(crate) const GLASS_SHADER: &str = concat!(
    r#"
uint rgScramble(uint h) { h ^= h >> 16u; h *= 0x7feb352du; h ^= h >> 15u; h *= 0x846ca68bu; h ^= h >> 16u; return h; }
float rgUnit(uint h) { return float(h >> 8u) / 16777216.; }
int rgWhole(float v) { return int(v < 0. ? -floor(-v + .5) : floor(v + .5)); }
float rgSmooth(float t) { t = clamp(t, 0., 1.); return t * t * (3. - 2. * t); }
float rgPath(float x0, float phase, float y, float ys, float wander, float wave) {
  float turns = (y - ys) / wave + phase;
  return x0 + wander * sin(6.28318531 * (turns - floor(turns)));
}
vec4 rgSharp(int x, int y, ivec4 pool) {
  vec4 t = wavyOriginal(ivec2(clamp(x, pool.x, pool.z), clamp(y, pool.y, pool.w)));
  return vec4(t.rgb * t.a, t.a);
}
vec4 rgSeen(vec2 at, ivec4 pool) {
  vec2 q = at - .5, f = floor(q), t = q - f;
  ivec2 i = ivec2(f);
  return (rgSharp(i.x, i.y, pool) * (1. - t.x) + rgSharp(i.x + 1, i.y, pool) * t.x) * (1. - t.y) +
         (rgSharp(i.x, i.y + 1, pool) * (1. - t.x) + rgSharp(i.x + 1, i.y + 1, pool) * t.x) * t.y;
}
void rgTouch(vec2 p, vec2 c0, float r, float wob, vec4 turn, float stretch, inout float best, inout vec4 hitA,
             inout vec4 hitB) {
  float dx = p.x - c0.x, dyRaw = p.y - c0.y, dy = dyRaw < 0. ? dyRaw / stretch : dyRaw;
  float dist = sqrt(dx * dx + dy * dy);
  float cosT = dist > 1e-4 ? dx / dist : 1., sinT = dist > 1e-4 ? dy / dist : 0.;
  float radius = r;
  if (wob > 0.)
    radius = r * (1. + wob * (.18 * (2. * sinT * cosT * turn.x + (cosT * cosT - sinT * sinT) * turn.y) +
                              .1 * ((3. * sinT - 4. * sinT * sinT * sinT) * turn.z +
                                    (4. * cosT * cosT * cosT - 3. * cosT) * turn.w)));
  float sn = dist / radius;
  float cover = clamp((1. - sn) * radius + .5, 0., 1.);
  if (!(cover > 0.)) return;
  float height = radius * sqrt(max(1. - sn * sn, 0.));
  if (!(height > best)) return;
  best = height;
  hitA = vec4(cover, cosT, sinT, sn);
  hitB = vec4(radius, c0, r);
}
vec4 wavyEffect(vec4 v, vec2 p, vec2 s) {
  vec4 b = wavyBox;
  if (!(b.z > 0. && b.w > 0.)) b = vec4(0., 0., s);
  vec2 first = ceil(b.xy - .5), last = ceil(b.xy + b.zw - .5) - 1.;
  ivec4 pool = ivec4(int(clamp(first.x, 0., s.x)), int(clamp(first.y, 0., s.y)),
                     int(clamp(last.x, -1., s.x - 1.)), int(clamp(last.y, -1., s.y - 1.)));
  ivec2 at = ivec2(floor(p));
  bool inside = !(at.x < pool.x || at.y < pool.y || at.x > pool.z || at.y > pool.w);
  float scale = wavyScale > 0. ? wavyScale : 1.;
  if (wavyPass < wavyPasses - 1) {
    // The mist blurred across, then down, the glass's edge held.
    if (!inside) return v;
    float sigma = max(clamp(param_mistBlur, 0., 100.) * scale / 3., .3);
    int reach = int(ceil(sigma * 3. - .001)), gap = max(1, (reach + 47) / 48), taps = reach / gap;
    vec4 sum = vec4(0.);
    float total = 0.;
    for (int j = -taps; j <= taps; ++j) {
      float d = float(j * gap), w = exp(-d * d / (2. * sigma * sigma));
      vec4 t4;
      if (wavyPass == 0) {
        t4 = wavyPixel(ivec2(clamp(at.x + j * gap, pool.x, pool.z), at.y));
        t4 = vec4(t4.rgb * t4.a, t4.a);
      } else {
        t4 = wavyPixel(ivec2(at.x, clamp(at.y + j * gap, pool.y, pool.w)));
      }
      sum += w * t4;
      total += w;
    }
    return sum / total;
  }
  vec4 o = wavyOriginal(at);
  if (!inside) return o;
  float now = wavySeconds;
  uint seed = rgScramble(uint(max(0, rgWhole(param_seed))) * 7919u + 23u), runSeed = rgScramble(seed + 0x51ED270Bu);
  float size = clamp(param_size, 2., 200.) * scale, cell = 2.5 * size;
  float spread = .85 * clamp(param_variety, 0., 100.) / 100., wobble = clamp(param_wobble, 0., 100.) / 100.;
  float meanSquare = 1. - spread + spread * spread / 3.;
  float perCell = clamp(param_drops, 0., 100.) / 100. * 6.25 / (3.14159265 * meanSquare);
  int dropSlots = int(floor(min(perCell, 12.)));
  float part = perCell >= 12. ? 0. : perCell - float(dropSlots);
  float best = -1.;
  vec4 hitA = vec4(0.), hitB = vec4(1.);
  vec2 boxMid = b.xy + b.zw * .5;
  if (perCell > 0.) {
    ivec2 home = ivec2(floor((p - boxMid) / cell));
    ivec2 cellFirst = ivec2(floor(-.5 * b.zw / cell)), cellPast = ivec2(ceil(.5 * b.zw / cell));
    for (int dj = -1; dj <= 1; ++dj) {
      for (int di = -1; di <= 1; ++di) {
        int i = home.x + di, j = home.y + dj;
        if (i < cellFirst.x || j < cellFirst.y || i >= cellPast.x || j >= cellPast.y) continue;
        for (int k = 0; k <= dropSlots; ++k) {
          uint h0 = rgScramble(seed ^ (uint(i) * 0x8DA6B343u) ^ (uint(j) * 0xD8163841u) ^ (uint(k) * 0xCB1AB31Fu));
          if (k == dropSlots && !(rgUnit(h0) < part)) continue;
          uint h1 = rgScramble(h0 + 0x6C8E9CF5u), h2 = rgScramble(h1 + 0x6C8E9CF5u), h3 = rgScramble(h2 + 0x6C8E9CF5u);
          uint h4 = rgScramble(h3 + 0x6C8E9CF5u), h5 = rgScramble(h4 + 0x6C8E9CF5u);
          vec2 c0 = vec2(boxMid.x + (float(i) + rgUnit(h1)) * cell, boxMid.y + (float(j) + rgUnit(h2)) * cell);
          if (!(c0.x >= b.x && c0.y >= b.y && c0.x < b.x + b.z && c0.y < b.y + b.w)) continue;
          float r = size * (1. - spread * rgUnit(h3)), reach = r * (1. + .28 * wobble) + 1.;
          if (abs(p.x - c0.x) > reach || abs(p.y - c0.y) > reach) continue;
          float ta = 6.28318531 * rgUnit(h4), tb = 6.28318531 * rgUnit(h5);
          rgTouch(p, c0, r, wobble, vec4(cos(ta), sin(ta), cos(tb), sin(tb)), 1., best, hitA, hitB);
        }
      }
    }
  }
  float rr = max(size * clamp(param_runnerSize, 20., 400.) / 100., 1.), laneWidth = 4. * rr;
  float speed = clamp(param_runSpeed, 5., 5000.) * scale;
  float travel = (b.w + 4. * rr) / speed, dryTime = .6 * travel, period = travel + dryTime;
  int laneFirst = int(floor(-.5 * b.z / laneWidth)), lanePast = int(ceil(.5 * b.z / laneWidth));
  float perLane = clamp(param_runners, 0., 20.) * laneWidth / max(b.z, 1.) * period;
  int runSlots = int(floor(min(perLane, 6.)));
  float runPart = perLane >= 6. ? 0. : perLane - float(runSlots);
  float trail = clamp(param_trail, 0., 100.) / 100., spacing = 1.6 * rr, wander = 1.2 * wobble * rr, wave = 14. * rr;
  float ys = b.y - 2. * rr, wiped = 0.;
  if (perLane > 0.) {
    int home = int(floor((p.x - boxMid.x) / laneWidth));
    for (int dl = -1; dl <= 1; ++dl) {
      int laneIndex = home + dl;
      if (laneIndex < laneFirst || laneIndex >= lanePast) continue;
      for (int k = 0; k <= runSlots; ++k) {
        uint g0 = rgScramble(runSeed ^ (uint(laneIndex) * 0x9E3779B1u) ^ (uint(k) * 0x85EBCA77u));
        float shifted = now + rgUnit(g0) * period;
        float m = floor(shifted / period), age = shifted - m * period;
        uint g1 = rgScramble(g0 ^ (uint(int(m)) * 0x9E3779B9u));
        if (k == runSlots && !(rgUnit(g1) < runPart)) continue;
        uint g2 = rgScramble(g1 + 0x6C8E9CF5u), g3 = rgScramble(g2 + 0x6C8E9CF5u);
        float x0 = boxMid.x + (float(laneIndex) + .25 + .5 * rgUnit(g2)) * laneWidth, phase = rgUnit(g3);
        float yh = ys + speed * age, xh = rgPath(x0, phase, yh, ys, wander, wave);
        if (abs(p.x - xh) <= 1.35 * rr + 1. && abs(p.y - yh) <= 1.35 * rr + 1.)
          rgTouch(p, vec2(xh, yh), rr, 0., vec4(0.), 1.35, best, hitA, hitB);
        if (p.y < yh) {
          float since = age - (p.y - ys) / speed;
          if (since < dryTime) {
            float w = rgSmooth((.9 * rr - abs(p.x - rgPath(x0, phase, p.y, ys, wander, wave))) / (.5 * rr));
            wiped = max(wiped, w * (1. - since / dryTime));
          }
        }
        int q0 = int(floor((p.y - ys) / spacing));
        for (int q = q0 - 1; q <= q0 + 1; ++q) {
          if (q < 0) continue;
          float yq = ys + (float(q) + .5) * spacing, sinceQ = age - (yq - ys) / speed;
          if (!(sinceQ >= 0. && sinceQ < dryTime)) continue;
          uint e0 = rgScramble(g1 ^ (uint(q) * 0x27D4EB2Fu));
          if (!(rgUnit(e0) < trail)) continue;
          uint e1 = rgScramble(e0 + 0x6C8E9CF5u), e2 = rgScramble(e1 + 0x6C8E9CF5u);
          float xq = rgPath(x0, phase, yq, ys, wander, wave) + rr * .35 * (2. * rgUnit(e2) - 1.);
          float rq = rr * (.2 + .25 * rgUnit(e1)) * (1. - sinceQ / dryTime);
          if (!(rq > 0.)) continue;
          if (abs(p.x - xq) <= rq + 1. && abs(p.y - yq) <= rq + 1.)
            rgTouch(p, vec2(xq, yq), rq, 0., vec4(0.), 1., best, hitA, hitB);
        }
      }
    }
  }
  float mist = clamp(param_mist, 0., 100.) / 100., clearing = clamp(param_clearing, 0., 100.) / 100.;
  vec4 sharp = vec4(o.rgb * o.a, o.a);
  vec4 fogged = wavyPasses > 1 ? wavyPixel(at) : sharp;
  float f = mist * (1. - clearing * wiped);
  vec4 mc = clamp(param_mistColour, 0., 1.);
  float tint = .55 * f * mc.a;
  vec4 pane = sharp + (fogged - sharp) * f;
  pane.rgb = pane.rgb * (1. - tint) + mc.rgb * pane.a * tint;
  vec4 shown = pane;
  if (best >= 0.) {
    float bend = clamp(param_refraction, 0., 1000.) / 100., edges = clamp(param_edges, 0., 100.) / 100.;
    float glow = clamp(param_highlight, 0., 200.) / 100.;
    float lightTurns = param_light / 360.;
    lightTurns -= floor(lightTurns);
    vec2 toLight = vec2(sin(lightTurns * 6.28318531), -cos(lightTurns * 6.28318531));
    float sn = hitA.w, push = sn / sqrt(max(1. - .8 * sn * sn, .2)) * bend * hitB.x;
    vec4 drop = rgSeen(p - hitA.yz * push, pool);
    drop.rgb *= 1. - edges * rgSmooth((sn - .55) / .45);
    vec2 sd = p - (hitB.yz + toLight * (.4 * hitB.w));
    float glint = glow * exp(-(sd.x * sd.x + sd.y * sd.y) / max(.04 * hitB.w * hitB.w, 1e-6));
    drop.rgb = min(drop.rgb + glint * drop.a, vec3(drop.a));
    shown = pane + (drop - pane) * hitA.x;
  }
  float amount = clamp(param_amount, 0., 100.) / 100.;
  return wavyUnpremultiply(sharp + (shown - sharp) * amount);
}"#,
    "\0"
);

pub(crate) static GLASS_PARAMETERS: Shared<[Parameter; 26]> = Shared([
    number(c"seed", c"Seed", 0.0, 10000.0, 1.0, 1.0, None, None),
    group(c"Drops", false),
    number(c"drops", c"Drops", 0.0, 100.0, 30.0, 1.0, Some(c" %"), None),
    number(c"size", c"Drop Size", 2.0, 200.0, 10.0, 0.5, Some(c" px"), None),
    number(c"variety", c"Size Variety", 0.0, 100.0, 70.0, 1.0, Some(c" %"), None),
    number(c"wobble", c"Wobble", 0.0, 100.0, 30.0, 1.0, Some(c" %"), None),
    group_end(),
    group(c"Running Drops", false),
    number(c"runners", c"Runners", 0.0, 20.0, 0.5, 0.1, Some(c" /s"), None),
    number(c"runSpeed", c"Run Speed", 5.0, 5000.0, 180.0, 1.0, Some(c" px/s"), None),
    number(c"runnerSize", c"Runner Size", 20.0, 400.0, 140.0, 1.0, Some(c" %"), None),
    number(c"trail", c"Trail", 0.0, 100.0, 60.0, 1.0, Some(c" %"), None),
    group_end(),
    group(c"Look", false),
    number(c"refraction", c"Refraction", 0.0, 1000.0, 300.0, 1.0, Some(c" %"), None),
    number(c"edges", c"Dark Rims", 0.0, 100.0, 45.0, 1.0, Some(c" %"), None),
    number(c"highlight", c"Highlight", 0.0, 200.0, 60.0, 1.0, Some(c" %"), None),
    angle(c"light", c"Light Direction", -45.0, None),
    group_end(),
    group(c"Mist", false),
    number(c"mist", c"Mist", 0.0, 100.0, 0.0, 1.0, Some(c" %"), None),
    number(c"mistBlur", c"Mist Blur", 0.0, 100.0, 10.0, 0.5, Some(c" px"), None),
    color(c"mistColour", c"Mist Colour", 0.78, 0.82, 0.86, 1.0),
    number(c"clearing", c"Wiped Clear", 0.0, 100.0, 100.0, 1.0, Some(c" %"), None),
    group_end(),
    number(c"amount", c"Amount", 0.0, 100.0, 100.0, 1.0, Some(c" %"), None),
]);

pub(crate) static GLASS_HELP: Shared<[*const c_char; 26]> = Shared([
    c"Other drops: where they sit, and when and where they run".as_ptr(),
    std::ptr::null(),
    c"How much of the glass the still drops cover".as_ptr(),
    c"How big the biggest drops are: from their middle to their rim, in layer pixels".as_ptr(),
    c"How much smaller than Drop Size the drops may be".as_ptr(),
    c"How far the drops' outlines stray from round, and how much the running drops wander".as_ptr(),
    std::ptr::null(),
    std::ptr::null(),
    c"How many drops start running down the glass each second, over its whole width".as_ptr(),
    c"How fast a running drop runs down, in layer pixels a second".as_ptr(),
    c"How big a running drop is, as a share of Drop Size".as_ptr(),
    c"How many droplets a running drop leaves behind it; they dry away".as_ptr(),
    std::ptr::null(),
    std::ptr::null(),
    c"How far a drop bends the picture seen through it; past 100% it shows it upside down".as_ptr(),
    c"How dark the drops' rims are".as_ptr(),
    c"How brightly the drops catch the light".as_ptr(),
    c"Where the light comes from".as_ptr(),
    std::ptr::null(),
    std::ptr::null(),
    c"How misted the glass between the drops is".as_ptr(),
    c"How blurred the picture behind the mist is".as_ptr(),
    c"The colour the mist pales the picture toward; its alpha says how far".as_ptr(),
    c"How clear the ways the running drops wipe through the mist are; they mist over again".as_ptr(),
    std::ptr::null(),
    c"How much of the rain's picture replaces the layer's".as_ptr(),
]);

