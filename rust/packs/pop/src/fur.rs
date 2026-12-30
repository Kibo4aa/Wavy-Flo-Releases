// ---- Fur ---------------------------------------------------------------------------------
// Soft strands grown out of the layer: each roots on the layer's shape, grows
// outward or along Angle, droops, waves and sways, thinner toward its tip, and
// they lie over the layer. Drawn in bands of rows; a pixel's cover is
// 1 - (1 - c1)(1 - c2)... and its colour the strands' weighed by their cover.
use super::*;
use wavy_sdk::{angle, toggle, group, group_end};
use wavy_sdk::{Slots, WFX_CONTROL_DIMMED};
use wavy_lanes::*;

const FU_LENGTH: usize = 1;
const FU_DENSITY: usize = 2;
const FU_THICKNESS: usize = 3;
const FU_TAPER: usize = 4;
const FU_VARIETY: usize = 5;
const FU_ROOTS: usize = 6;
const FU_GROW: usize = 7;
const FU_ANGLE: usize = 8;
const FU_SPREAD: usize = 9;
const FU_DROOP: usize = 10;
const FU_WAVE: usize = 11;
const FU_SWAY: usize = 12;
const FU_SWAY_SPEED: usize = 13;
const FU_COLOUR_FROM: usize = 14;
const FU_COLOUR: usize = 15;
const FU_ROOT_SHADE: usize = FU_COLOUR + 4;
const FU_TIP_SHINE: usize = 20;
const FU_COLOUR_VARIETY: usize = 21;
const FU_AMOUNT: usize = 22;
const FU_ONLY: usize = 23;
const PIECES: usize = 6; // the pieces of a bent strand
const BAND: i32 = 16; // rows drawn together

/// Whether any strand shows at these values.
fn fur_shows(v: &[f32]) -> bool {
    clamp(value(v, FU_AMOUNT, 100.0), 0.0, 100.0) > 0.0
        && clamp(value(v, FU_LENGTH, 24.0), 0.0, 400.0) > 0.0
        && clamp(value(v, FU_DENSITY, 60.0), 0.0, 100.0) > 0.0
        && (whole(v, FU_COLOUR_FROM, 0) != 1 || clamp(value(v, FU_COLOUR + 3, 1.0), 0.0, 1.0) > 0.0)
}
// Nothing changes where no strand shows -- unless Fur Only takes the layer away.
fn fur_is_inert(v: &[f32]) -> bool {
    !fur_shows(v) && !(value(v, FU_ONLY, 0.0) > 0.5)
}
pub(crate) unsafe extern "C" fn fur_inert(v: *const f32, n: i32) -> i32 {
    i32::from(fur_is_inert(values(v, n)))
}
pub(crate) unsafe extern "C" fn fur_varies(v: *const f32, n: i32) -> i32 {
    let v = values(v, n);
    i32::from(
        fur_shows(v) && clamp(value(v, FU_SWAY, 0.0), 0.0, 90.0) > 0.0 && clamp(value(v, FU_SWAY_SPEED, 1.0), 0.0, 10.0) > 0.0,
    )
}
/// The furthest a strand's side can stand from its root.
fn fur_extent(length: f32, droop: f32, wave: f32, sway: f32, thickness: f32) -> f32 {
    length * (1.0 + 0.5 * droop.abs() + 0.2 * wave + min(sway, 1.5707964).sin()) + 0.5 * thickness + 1.0
}
pub(crate) unsafe extern "C" fn fur_reach(v: *const f32, n: i32, _scale: f64) -> f64 {
    let v = values(v, n);
    if !fur_shows(v) {
        return 0.0;
    }
    let room = fur_extent(
        clamp(value(v, FU_LENGTH, 24.0), 0.0, 400.0),
        clamp(value(v, FU_DROOP, 25.0), -100.0, 100.0) / 100.0,
        clamp(value(v, FU_WAVE, 10.0), 0.0, 100.0) / 100.0,
        clamp(value(v, FU_SWAY, 0.0), 0.0, 90.0) * (PI as f32) / 180.0,
        clamp(value(v, FU_THICKNESS, 1.4), 0.2, 20.0),
    );
    (room as f64 / 16.0).ceil() * 16.0
}
pub(crate) unsafe extern "C" fn fur_controls(v: *const f32, n: i32, parameter: i32) -> u32 {
    let v = values(v, n);
    // By each control's place in the panel's list, its groups counted.
    let dimmed = match parameter {
        18 => !(clamp(value(v, FU_SWAY, 0.0), 0.0, 90.0) > 0.0),
        22 => whole(v, FU_COLOUR_FROM, 0) != 1,
        _ => false,
    };
    if dimmed {
        WFX_CONTROL_DIMMED
    } else {
        0
    }
}
/// The values in raster pixels and radians.
struct Look {
    length: f32,
    gap: f32,
    thickness: f32,
    taper: f32,
    variety: f32,
    ax: f32,
    ay: f32,
    spread: f32,
    droop: f32,
    wave: f32,
    sway: f32,
    sway_at: f32,
    root_shade: f32,
    tip_shine: f32,
    colour_variety: f32,
    amount: f32,
    near_edge: bool,
    outward: bool,
    bent: bool,
    own_colour: bool,
    only: bool,
    colour: Colour,
    seed: u32,
}
fn fur_look(v: &[f32], scale: f64, seconds: f64) -> Look {
    let s = scale as f32;
    // From a strand every 8 layer pixels at the fewest to one every 1.2 at the most.
    let density = clamp(value(v, FU_DENSITY, 60.0), 0.0, 100.0) / 100.0;
    // 0 up, 90 to the right, 180 down, as a compass reads it.
    let toward = value(v, FU_ANGLE, 180.0) as f64 * PI / 180.0;
    let droop = clamp(value(v, FU_DROOP, 25.0), -100.0, 100.0) / 100.0;
    let wave = clamp(value(v, FU_WAVE, 10.0), 0.0, 100.0) / 100.0;
    let sway = clamp(value(v, FU_SWAY, 0.0), 0.0, 90.0) * (PI as f32) / 180.0;
    let turns = clamp(value(v, FU_SWAY_SPEED, 1.0), 0.0, 10.0) as f64 * seconds;
    Look {
        length: clamp(value(v, FU_LENGTH, 24.0), 0.0, 400.0) * s,
        gap: (1.2 + 6.8 * (1.0 - density).powf(1.5)) * s,
        thickness: clamp(value(v, FU_THICKNESS, 1.4), 0.2, 20.0) * s,
        taper: clamp(value(v, FU_TAPER, 85.0), 0.0, 100.0) / 100.0,
        variety: clamp(value(v, FU_VARIETY, 40.0), 0.0, 100.0) / 100.0,
        ax: toward.sin() as f32,
        ay: (-toward.cos()) as f32,
        spread: clamp(value(v, FU_SPREAD, 20.0), 0.0, 180.0) * (PI as f32) / 180.0,
        droop,
        wave,
        sway,
        sway_at: (turns - turns.floor()) as f32,
        root_shade: clamp(value(v, FU_ROOT_SHADE, 45.0), 0.0, 100.0) / 100.0,
        tip_shine: clamp(value(v, FU_TIP_SHINE, 25.0), 0.0, 100.0) / 100.0,
        colour_variety: clamp(value(v, FU_COLOUR_VARIETY, 20.0), 0.0, 100.0) / 100.0,
        amount: clamp(value(v, FU_AMOUNT, 100.0), 0.0, 100.0) / 100.0,
        near_edge: whole(v, FU_ROOTS, 0) == 1,
        outward: whole(v, FU_GROW, 0) != 1,
        bent: droop != 0.0 || wave > 0.0 || sway > 0.0,
        own_colour: whole(v, FU_COLOUR_FROM, 0) != 1,
        only: value(v, FU_ONLY, 0.0) > 0.5,
        colour: colour_at(v, FU_COLOUR, Colour { r: 0.95, g: 0.9, b: 0.85, a: 1.0 }),
        seed: max(0, whole(v, 0, 1)) as u32,
    }
}
/// A strand as it lies this frame: its pieces' ends, its colour, its rows.
#[derive(Clone, Copy)]
struct Strand {
    x: [f32; PIECES + 1],
    y: [f32; PIECES + 1],
    r: f32,
    g: f32,
    b: f32,
    a: f32,
    top: f32,
    bottom: f32,
    pieces: usize,
}
/// A plane read between its pixels' middles; nothing lies past its edges.
#[inline(always)]
fn fur_read(plane: &[f32], w: i32, h: i32, x: f32, y: f32) -> f32 {
    let (fx, fy) = (x - 0.5, y - 0.5);
    let (ix, iy) = (fx.floor(), fy.floor());
    let (tx, ty) = (fx - ix, fy - iy);
    let (x0, y0) = (trunc_i32(ix), trunc_i32(iy));
    let texel = |px: i32, py: i32| {
        if px < 0 || py < 0 || px >= w || py >= h {
            0.0
        } else {
            plane[py as usize * w as usize + px as usize]
        }
    };
    (texel(x0, y0) * (1.0 - tx) + texel(x0.wrapping_add(1), y0) * tx) * (1.0 - ty)
        + (texel(x0, y0.wrapping_add(1)) * (1.0 - tx) + texel(x0.wrapping_add(1), y0.wrapping_add(1)) * tx) * ty
}
/// A line blurred by one box `radius` either way; nothing lies past its ends.
#[inline(always)]
fn fur_box(input: &[f32], out: &mut [f32], radius: i32) {
    let share = 1.0 / (2 * radius + 1) as f64;
    let count = input.len() as i32;
    let mut sum = 0.0f64;
    let mut q = 0;
    while q <= radius && q < count {
        sum += input[q as usize] as f64;
        q += 1;
    }
    for q in 0..count {
        out[q as usize] = (sum * share) as f32;
        if q + radius + 1 < count {
            sum += input[(q + radius + 1) as usize] as f64;
        }
        if q - radius >= 0 {
            sum -= input[(q - radius) as usize] as f64;
        }
    }
}
/// The plane blurred by three such boxes along its rows, then down its columns.
fn fur_blur(plane: Shared32, w: i32, h: i32, radius: i32, context: &Context) {
    let (wide, high) = (w as usize, h as usize);
    for_rows(context, h, #[inline(always)] |from, to| {
        let mut one = vec![0.0f32; wide];
        let mut two = vec![0.0f32; wide];
        for y in from..to {
            // SAFETY: row y of the plane, this worker's alone.
            let line = unsafe { std::slice::from_raw_parts_mut(plane.at(y as usize * wide), wide) };
            fur_box(line, &mut one, radius);
            fur_box(&one, &mut two, radius);
            fur_box(&two, line, radius);
        }
    });
    let blocks = (w + 7) / 8;
    for_rows(context, blocks, #[inline(always)] |from, to| {
        let mut line = vec![0.0f32; high];
        let mut one = vec![0.0f32; high];
        let mut two = vec![0.0f32; high];
        for block in from..to {
            for x in block * 8..min(w, block * 8 + 8) {
                for y in 0..high {
                    // SAFETY: column x of the plane, this worker's alone.
                    line[y] = unsafe { *plane.at(y * wide + x as usize) };
                }
                fur_box(&line, &mut one, radius);
                fur_box(&one, &mut two, radius);
                fur_box(&two, &mut line, radius);
                for y in 0..high {
                    // SAFETY: as above.
                    unsafe { *plane.at(y * wide + x as usize) = line[y] };
                }
            }
        }
    });
}
/// A band's sums, a plane each: how much shows through its strands, each colour
/// weighed by its cover, and that weight. A row has room for the four pixels a
/// strand is drawn by at a time to run past its end.
struct Sums {
    line: usize,
    planes: Vec<f32>,
}
impl Sums {
    fn new(wide: usize) -> Sums {
        let line = wide + 4;
        Sums { line, planes: vec![0.0; line * BAND as usize * 5] }
    }
    fn clear(&mut self) {
        let (through, rest) = self.planes.split_at_mut(self.line * BAND as usize);
        through.fill(1.0);
        rest.fill(0.0);
    }
    /// Row `y` of the band in each plane.
    fn row(&self, y: usize, wide: usize) -> [&[f32]; 5] {
        std::array::from_fn(|k| &self.planes[(k * BAND as usize + y) * self.line..][..wide])
    }
}
/// The parts of a strand between its ends, a number of each beside the others', so
/// that a row asks four at once which of them touch it. (Two are left over, and
/// touch nothing.)
struct Pieces {
    x: [f32; 8],
    y: [f32; 8],
    vx: [f32; 8],
    vy: [f32; 8],
    /// How long it is, squared; one where it has no length.
    span: [f32; 8],
    /// One over its rise, and one where it lies flat.
    rise: [f32; 8],
    flat: [f32; 8],
    /// How far from it anything is covered, and the rows that is in.
    edge: [f32; 8],
    top: [f32; 8],
    bottom: [f32; 8],
}
/// One strand laid into a band's sums, four pixels of a row at a time. How much of a
/// pixel's width lies within the strand goes by how far its middle is from the
/// strand's; of the pieces that touch it, the one that covers the most counts.
#[inline(always)]
fn fur_draw(f: &Strand, k: &Look, y0: i32, y1: i32, width: i32, sums: &mut Sums) {
    let first = max(y0, trunc_i32(f.top.floor()));
    let last = min(y1 - 1, trunc_i32(f.bottom.floor()));
    let none = [0.0f32; 8];
    let mut p = Pieces { x: none, y: none, vx: none, vy: none, span: [1.0; 8], rise: none, flat: none, edge: none, top: [f32::INFINITY; 8], bottom: [f32::NEG_INFINITY; 8] };
    for q in 0..f.pieces {
        let (vx, vy) = (f.x[q + 1] - f.x[q], f.y[q + 1] - f.y[q]);
        let span = vx * vx + vy * vy;
        let flat = !(vy.abs() > 1e-6);
        (p.x[q], p.y[q], p.vx[q], p.vy[q]) = (f.x[q], f.y[q], vx, vy);
        p.span[q] = if span > 0.0 { span } else { 1.0 };
        p.rise[q] = if flat { 0.0 } else { 1.0 / vy };
        p.flat[q] = if flat { 1.0 } else { 0.0 };
        // Half a pixel past its side at its thicker end, and a little for rounding.
        let edge = 0.5 * k.thickness * (1.0 - k.taper * q as f32 / f.pieces as f32) + 0.52;
        p.edge[q] = edge;
        p.top[q] = min(f.y[q], f.y[q + 1]) - edge;
        p.bottom[q] = max(f.y[q], f.y[q + 1]) + edge;
    }
    let (line, plane, fours) = (sums.line, sums.line * BAND as usize, if f.pieces > 4 { 8 } else { 4 });
    // SAFETY: SSE is part of x86-64 (and made of NEON on ARM); four floats are read and
    // written from a pixel of the band on, for which each row has the room.
    unsafe {
        let set = |v: f32| _mm_set1_ps(v);
        let (zero, one, half) = (_mm_setzero_ps(), set(1.0), set(0.5));
        let (beyond, before) = (set(f32::INFINITY), set(f32::NEG_INFINITY));
        let count = set(f.pieces as f32);
        let (thickness, taper) = (set(k.thickness), set(k.taper));
        let (alpha, root_shade, tip_shine, quarter) = (set(f.a), set(k.root_shade), set(k.tip_shine), set(0.25));
        let tint = [set(f.r), set(f.g), set(f.b)];
        let steps = _mm_setr_ps(0.5, 1.5, 2.5, 3.5);
        for y in first..=last {
            let cy = y as f32 + 0.5;
            // The pieces that touch this row, a bit each, and the columns they do so in.
            // (A little more than what is covered does no harm.)
            let (mut touching, mut left, mut right) = (0u32, beyond, before);
            let here = set(cy);
            for q in (0..fours).step_by(4) {
                let of = |a: &[f32; 8]| _mm_loadu_ps(a.as_ptr().add(q));
                let (x, vx, rise, round) = (of(&p.x), of(&p.vx), of(&p.rise), of(&p.edge));
                let wy = _mm_sub_ps(here, of(&p.y));
                let ta = _mm_mul_ps(_mm_sub_ps(wy, round), rise);
                let tb = _mm_add_ps(_mm_mul_ps(_mm_add_ps(wy, round), rise), of(&p.flat));
                let t0 = _mm_min_ps(_mm_max_ps(_mm_min_ps(ta, tb), zero), one);
                let t1 = _mm_min_ps(_mm_max_ps(_mm_max_ps(ta, tb), zero), one);
                let (xa, xb) = (_mm_add_ps(x, _mm_mul_ps(vx, t0)), _mm_add_ps(x, _mm_mul_ps(vx, t1)));
                let touch = _mm_and_ps(_mm_cmple_ps(of(&p.top), here), _mm_cmpge_ps(of(&p.bottom), here));
                let either = |a, b| _mm_or_ps(_mm_and_ps(touch, a), _mm_andnot_ps(touch, b));
                left = _mm_min_ps(left, either(_mm_sub_ps(_mm_min_ps(xa, xb), round), beyond));
                right = _mm_max_ps(right, either(_mm_add_ps(_mm_max_ps(xa, xb), round), before));
                touching |= (_mm_movemask_ps(touch) as u32) << q;
            }
            if touching == 0 {
                continue;
            }
            let left = _mm_min_ps(left, _mm_shuffle_ps::<0b1110>(left, left));
            let left = _mm_cvtss_f32(_mm_min_ps(left, _mm_shuffle_ps::<0b01>(left, left)));
            let right = _mm_max_ps(right, _mm_shuffle_ps::<0b1110>(right, right));
            let right = _mm_cvtss_f32(_mm_max_ps(right, _mm_shuffle_ps::<0b01>(right, right)));
            let mut x = max(0, trunc_i32(left.floor()));
            let x1 = min(width - 1, trunc_i32(right.floor()));
            while x <= x1 {
                let cx = _mm_add_ps(set(x as f32), steps);
                let (mut best, mut along) = (zero, zero);
                let mut rest = touching;
                while rest != 0 {
                    let q = rest.trailing_zeros() as usize & 7;
                    rest &= rest - 1;
                    let (vx, vy) = (set(p.vx[q]), set(p.vy[q]));
                    let (wx, wy) = (_mm_sub_ps(cx, set(p.x[q])), set(cy - p.y[q]));
                    let u = _mm_div_ps(_mm_add_ps(_mm_mul_ps(wx, vx), _mm_mul_ps(wy, vy)), set(p.span[q]));
                    let u = _mm_min_ps(_mm_max_ps(u, zero), one);
                    let (ex, ey) = (_mm_sub_ps(wx, _mm_mul_ps(u, vx)), _mm_sub_ps(wy, _mm_mul_ps(u, vy)));
                    let t = _mm_div_ps(_mm_add_ps(set(q as f32), u), count);
                    let d = _mm_sqrt_ps(_mm_add_ps(_mm_mul_ps(ex, ex), _mm_mul_ps(ey, ey)));
                    let w = _mm_mul_ps(half, _mm_mul_ps(thickness, _mm_sub_ps(one, _mm_mul_ps(taper, t))));
                    let within = _mm_sub_ps(_mm_min_ps(_mm_add_ps(d, half), w), _mm_max_ps(_mm_sub_ps(d, half), _mm_sub_ps(zero, w)));
                    let more = _mm_cmpgt_ps(within, best);
                    best = _mm_max_ps(within, best);
                    along = _mm_or_ps(_mm_and_ps(more, t), _mm_andnot_ps(more, along));
                }
                // (Where nothing is covered this multiplies by one and adds nought.)
                let held = _mm_mul_ps(best, alpha);
                let far = _mm_sub_ps(one, along);
                let dark = _mm_sub_ps(one, _mm_mul_ps(_mm_mul_ps(root_shade, far), far));
                let shine = _mm_mul_ps(_mm_mul_ps(_mm_mul_ps(tip_shine, along), along), along);
                let on = _mm_add_ps(quarter, along);
                let weight = _mm_mul_ps(_mm_mul_ps(on, on), held);
                let at = sums.planes.as_mut_ptr().add((y - y0) as usize * line + x as usize);
                _mm_storeu_ps(at, _mm_mul_ps(_mm_loadu_ps(at), _mm_sub_ps(one, held)));
                for (ch, &tint) in tint.iter().enumerate() {
                    let lit = _mm_mul_ps(tint, dark);
                    let lit = _mm_add_ps(lit, _mm_mul_ps(_mm_max_ps(_mm_sub_ps(one, lit), zero), shine));
                    let m = at.add((ch + 1) * plane);
                    _mm_storeu_ps(m, _mm_add_ps(_mm_loadu_ps(m), _mm_mul_ps(weight, lit)));
                }
                let m = at.add(4 * plane);
                _mm_storeu_ps(m, _mm_add_ps(_mm_loadu_ps(m), weight));
                x += 4;
            }
        }
    }
}
pub(crate) unsafe extern "C" fn fur_process(
    pixels: *mut c_void,
    width: i32,
    height: i32,
    stride: i32,
    v: *const f32,
    n: i32,
    context: *const Context,
) -> i32 {
    let Some((v, context)) = begin(v, n, context) else { return 1 };
    if width <= 0 || height <= 0 || fur_is_inert(v) {
        return 0;
    }
    let scale = scale_of(&context);
    let k = fur_look(v, scale, context.seconds);
    let rows = Pixels::new(pixels, stride);
    let wide = width as usize;
    if !fur_shows(v) {
        // Fur Only, and no fur: nothing is left.
        each_row(rows, width, height, &context, #[inline(always)] |_, p| p.fill(0.0));
        return 0;
    }
    let area = box_of(&context, width, height);
    let count = wide * height as usize;
    // Strands closer than three quarters of a pixel show nothing more, nor do
    // more than about a million and a half cells over one raster.
    let gap = max(max(k.gap, 0.75), (count as f64 / 1.5e6).sqrt() as f32);
    let mut kept_cover = Scratch::new(count);
    let cover_at = Shared32(kept_cover.as_mut_ptr());
    for_rows(&context, height, #[inline(always)] |from, to| {
        for y in from..to {
            // SAFETY: row y of the layer and of the plane, this worker's alone.
            let p = unsafe { rows.floats(y, wide * 4) };
            let c = unsafe { std::slice::from_raw_parts_mut(cover_at.at(y as usize * wide), wide) };
            for x in 0..wide {
                c[x] = p[x * 4 + 3];
            }
        }
    });
    let cover: &[f32] = kept_cover.as_slice();
    // The coverage blurred: the way out of the shape, and how near its edge a root is.
    let softened = k.outward || k.near_edge;
    let radius = max(1, lround(0.25 * k.length));
    let sigma = (radius as f32 * (radius + 1) as f32).sqrt();
    let mut kept_soft = Scratch::new(if softened { count } else { 0 });
    if softened {
        let soft_at = Shared32(kept_soft.as_mut_ptr());
        // SAFETY: the plane holds `count` floats, filled before anything reads it.
        unsafe { std::ptr::copy_nonoverlapping(cover.as_ptr(), soft_at.at(0), count) };
        fur_blur(soft_at, width, height, radius, &context);
    }
    let soft: &[f32] = kept_soft.as_slice();
    // The roots, a row of cells at a time, from just above the raster to just
    // below it. The cells are laid from the box's middle, so the roots stay put
    // on the layer however its raster is framed, and Density gathers them
    // toward its middle or spreads them out of it.
    let (mid_x, mid_y) = (area.x + area.w * 0.5, area.y + area.h * 0.5);
    let first_column = trunc_i32(((0.0 - mid_x) / gap).floor()).wrapping_sub(1);
    let last_column = trunc_i32(((width as f32 - mid_x) / gap).floor()).wrapping_add(1);
    let first_line = trunc_i32(((0.0 - mid_y) / gap).floor()).wrapping_sub(1);
    let lines = trunc_i32(((height as f32 - mid_y) / gap).floor()).wrapping_add(2).wrapping_sub(first_line);
    let mut strands: Vec<Vec<Strand>> = vec![Vec::new(); max(lines, 0) as usize];
    {
        let slots = Slots::new(&mut strands);
        for_rows(&context, lines, #[inline(always)] |from, to| {
            for line in from..to {
                let j = first_line.wrapping_add(line);
                // SAFETY: this line's list, this worker's alone.
                let kept: &mut Vec<Strand> = unsafe { slots.at(line as usize) };
                let mut i = first_column;
                while i <= last_column {
                    let at = i;
                    i = i.wrapping_add(1);
                    let rx = mid_x + (at as f32 + hashed(at, j, k.seed, 0)) * gap;
                    let ry = mid_y + (j as f32 + hashed(at, j, k.seed, 1)) * gap;
                    if !(rx >= 0.0 && ry >= 0.0 && rx < width as f32 && ry < height as f32) {
                        continue;
                    }
                    if fur_read(cover, width, height, rx, ry) < 0.5 {
                        continue;
                    }
                    if k.near_edge && fur_read(soft, width, height, rx, ry) >= 0.97 {
                        continue;
                    }
                    let (mut dx, mut dy) = (k.ax, k.ay);
                    if k.outward {
                        let gx = 0.5 * (fur_read(soft, width, height, rx + 1.0, ry) - fur_read(soft, width, height, rx - 1.0, ry));
                        let gy = 0.5 * (fur_read(soft, width, height, rx, ry + 1.0) - fur_read(soft, width, height, rx, ry - 1.0));
                        let slope = (gx * gx + gy * gy).sqrt();
                        if slope > 1e-7 {
                            // Out of the shape near its edge, turning to Angle deep inside.
                            let pull = min(slope * sigma * 8.0, 1.0);
                            let mx = -gx / slope * pull + k.ax * (1.0 - pull);
                            let my = -gy / slope * pull + k.ay * (1.0 - pull);
                            let magnitude = (mx * mx + my * my).sqrt();
                            if magnitude > 1e-4 {
                                dx = mx / magnitude;
                                dy = my / magnitude;
                            } else if pull >= 0.5 {
                                dx = -gx / slope;
                                dy = -gy / slope;
                            }
                        }
                    }
                    let turn = k.spread * (hashed(at, j, k.seed, 2) + hashed(at, j, k.seed, 3) - 1.0);
                    if turn != 0.0 {
                        let (ct, st) = (turn.cos(), turn.sin());
                        let tx = dx * ct - dy * st;
                        dy = dx * st + dy * ct;
                        dx = tx;
                    }
                    let mut f = Strand {
                        x: [0.0; PIECES + 1],
                        y: [0.0; PIECES + 1],
                        r: 0.0,
                        g: 0.0,
                        b: 0.0,
                        a: 1.0,
                        top: 0.0,
                        bottom: 0.0,
                        pieces: 1,
                    };
                    if k.own_colour {
                        let px = clamp(trunc_i32(rx), 0, width - 1);
                        let py = clamp(trunc_i32(ry), 0, height - 1);
                        // SAFETY: a pixel of the layer; nothing writes it yet.
                        let p = unsafe {
                            let at = rows.row_ptr(py).add(px as usize * 4);
                            [*at, *at.add(1), *at.add(2), *at.add(3)]
                        };
                        if p[3] > 1e-6 {
                            f.r = max(p[0] / p[3], 0.0);
                            f.g = max(p[1] / p[3], 0.0);
                            f.b = max(p[2] / p[3], 0.0);
                        }
                    } else {
                        f.r = k.colour.r;
                        f.g = k.colour.g;
                        f.b = k.colour.b;
                        f.a = k.colour.a;
                    }
                    let vary = 1.0 + k.colour_variety * (hashed(at, j, k.seed, 5) - 0.5);
                    f.r *= vary;
                    f.g *= vary;
                    f.b *= vary;
                    // Its pieces: straight out, the wave and the wind across it, the droop down.
                    let len = k.length * (1.0 - k.variety * hashed(at, j, k.seed, 4));
                    let (nx, ny) = (-dy, dx);
                    let wave_phase = hashed(at, j, k.seed, 6);
                    let mut swing = 0.0f32;
                    if k.sway > 0.0 {
                        // A gust crossing the layer.
                        let mut phase = k.sway_at - (rx - area.x) / (scale as f32 * 300.0) + 0.25 * hashed(at, j, k.seed, 7);
                        phase -= phase.floor();
                        swing = (k.sway * (TAU * phase).sin()).sin();
                    }
                    f.pieces = if k.bent { PIECES } else { 1 };
                    f.top = ry;
                    f.bottom = ry;
                    for q in 0..=f.pieces {
                        let t = q as f32 / f.pieces as f32;
                        let waving = if k.wave > 0.0 { 0.2 * k.wave * t * (TAU * (0.75 * t + wave_phase)).sin() } else { 0.0 };
                        let side = len * (waving + swing * t * t);
                        f.x[q] = rx + len * t * dx + side * nx;
                        f.y[q] = ry + len * t * dy + side * ny + 0.5 * len * k.droop * t * t;
                        f.top = min(f.top, f.y[q]);
                        f.bottom = max(f.bottom, f.y[q]);
                    }
                    let edge = 0.5 * k.thickness + 1.0;
                    f.top -= edge;
                    f.bottom += edge;
                    kept.push(f);
                }
            }
        });
    }
    // Band by band: the strands that reach into it, laid over the layer.
    let reach_out = fur_extent(k.length, k.droop, k.wave, k.sway, k.thickness);
    let bands = (height + BAND - 1) / BAND;
    for_rows(&context, bands, #[inline(always)] |from_band, to_band| {
        let mut sums = Sums::new(wide);
        for band in from_band..to_band {
            let y0 = band * BAND;
            let y1 = min(height, y0 + BAND);
            sums.clear();
            let from = max(0, trunc_i32(((y0 as f32 - reach_out - mid_y) / gap).floor()).wrapping_sub(1).wrapping_sub(first_line));
            let to = min(lines - 1, trunc_i32(((y1 as f32 + reach_out - mid_y) / gap).floor()).wrapping_add(1).wrapping_sub(first_line));
            let mut line = from;
            while line <= to {
                for f in &strands[line as usize] {
                    if f.bottom >= y0 as f32 && f.top < y1 as f32 {
                        fur_draw(f, &k, y0, y1, width, &mut sums);
                    }
                }
                line += 1;
            }
            for y in y0..y1 {
                // SAFETY: row y of the layer, this band's alone.
                let p = unsafe { rows.floats(y, wide * 4) };
                let p = &mut p.as_chunks_mut::<4>().0[..wide];
                let [through, r, g, b, weight] = sums.row((y - y0) as usize, wide);
                for x in 0..wide {
                    let a = (1.0 - through[x]) * k.amount;
                    let keep = if k.only { 0.0 } else { 1.0 - a };
                    let share = if weight[x] > 0.0 { a / weight[x] } else { 0.0 };
                    p[x] = [r[x] * share + p[x][0] * keep, g[x] * share + p[x][1] * keep, b[x] * share + p[x][2] * keep, a + p[x][3] * keep];
                }
            }
        }
    });
    0
}

pub(crate) static FUR_PARAMETERS: Shared<[Parameter; 29]> = Shared([
    number(c"seed", c"Seed", 0.0, 10000.0, 1.0, 1.0, None, None),
    group(c"Strands", false),
    number(c"length", c"Length", 0.0, 400.0, 24.0, 0.5, Some(c" px"), None),
    number(c"density", c"Density", 0.0, 100.0, 60.0, 1.0, Some(c" %"), None),
    number(c"thickness", c"Thickness", 0.2, 20.0, 1.4, 0.1, Some(c" px"), None),
    number(c"taper", c"Taper", 0.0, 100.0, 85.0, 1.0, Some(c" %"), None),
    number(c"lengthVariety", c"Length Variety", 0.0, 100.0, 40.0, 1.0, Some(c" %"), None),
    choice(c"roots", c"Roots", c"All Over\nNear the Edge", 2, 0),
    group_end(),
    group(c"Direction", false),
    choice(c"grow", c"Grow", c"Outward\nAlong Angle", 2, 0),
    angle(c"angle", c"Angle", 180.0, None),
    number(c"spread", c"Spread", 0.0, 180.0, 20.0, 1.0, Some(c"°"), None),
    number(c"droop", c"Droop", -100.0, 100.0, 25.0, 1.0, Some(c" %"), None),
    number(c"wave", c"Wave", 0.0, 100.0, 10.0, 1.0, Some(c" %"), None),
    group_end(),
    group(c"Wind", false),
    number(c"sway", c"Sway", 0.0, 90.0, 0.0, 1.0, Some(c"°"), None),
    number(c"swaySpeed", c"Sway Speed", 0.0, 10.0, 1.0, 0.05, Some(c" /s"), None),
    group_end(),
    group(c"Colour", false),
    choice(c"colourFrom", c"Strand Colours", c"The Layer's Own\nColour", 2, 0),
    color(c"colour", c"Colour", 0.95, 0.9, 0.85, 1.0),
    number(c"rootShade", c"Root Shade", 0.0, 100.0, 45.0, 1.0, Some(c" %"), None),
    number(c"tipShine", c"Tip Shine", 0.0, 100.0, 25.0, 1.0, Some(c" %"), None),
    number(c"colourVariety", c"Colour Variety", 0.0, 100.0, 20.0, 1.0, Some(c" %"), None),
    group_end(),
    number(c"amount", c"Amount", 0.0, 100.0, 100.0, 1.0, Some(c" %"), None),
    toggle(c"furOnly", c"Fur Only", false, None),
]);
pub(crate) static FUR_HELP: Shared<[*const c_char; 29]> = Shared([
    c"Other strands: where each roots, which way it leans, how long it grows".as_ptr(),
    std::ptr::null(),
    c"How long the strands grow, in layer pixels".as_ptr(),
    c"How close together the strands root: 100% is a thick coat, a few percent a scattering of hairs".as_ptr(),
    c"How wide a strand is at its root, in layer pixels".as_ptr(),
    c"How much thinner a strand grows toward its tip: 100% ends it in a point".as_ptr(),
    c"How much shorter than Length a strand may be".as_ptr(),
    c"Where strands root: anywhere on the layer, lying over it as a coat, or only within reach of its outline, a fringe round a face left clear".as_ptr(),
    std::ptr::null(),
    std::ptr::null(),
    c"Which way the strands grow: out of the shape, all round it -- deep inside, toward Angle -- or all along Angle".as_ptr(),
    c"The way strands grow along: 0 up, 90 to the right, 180 down".as_ptr(),
    c"How far each strand may turn either way from where it would grow".as_ptr(),
    c"How much the strands bend down under their own weight; below 0 they float up".as_ptr(),
    c"How much the strands bend one way and back".as_ptr(),
    std::ptr::null(),
    std::ptr::null(),
    c"How far the wind swings the strands either way".as_ptr(),
    c"How many times a second the wind swings them".as_ptr(),
    std::ptr::null(),
    std::ptr::null(),
    c"The strands' colour: the layer's own where each roots, or Colour".as_ptr(),
    c"The strands' colour, when it is not the layer's own; its alpha says how thick they lie".as_ptr(),
    c"How much darker the strands are toward their roots, where they shade one another".as_ptr(),
    c"How much the strands' tips catch the light".as_ptr(),
    c"How much lighter or darker one strand may be than the next".as_ptr(),
    std::ptr::null(),
    c"How much of the fur lies over the layer".as_ptr(),
    c"Show the fur alone, without the layer it grows out of".as_ptr(),
]);
