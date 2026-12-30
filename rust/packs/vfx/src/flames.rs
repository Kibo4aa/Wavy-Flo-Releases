// ---- Flames ------------------------------------------------------------------------------
// Fire climbing from the layer: flames lick up from its shape -- or from its
// bright parts -- sway and flicker as they rise, and break into tongues at
// their tips, in the colours of a fire, a gas flame's blue, a chemical green
// or three of the user's own. Height is how far they climb, Flame Size how
// big their licks are, Turbulence how wildly they sway and break up, Speed how
// fast they rise; Wind bends them sideways. Over the layer, behind it, or the
// flames alone.
//
// How hot a pixel is: the most fuel on the way down from it (leaning against
// the wind), cooled the further it lies, as fuel times exp(-4 d / climb). That
// is worked out exactly in a few doubling steps -- after step k each pixel
// holds the best of the 2^k rows below it -- the card running a pass a step,
// the processor a sweep. The heat, read where a rising noise pushes it and
// spread sideways the more the higher (so the flames narrow to their tips),
// gives back how far the fuel is, and that the pixel's place on the flame:
// hot and whole at the fuel, eaten into tongues by a noise drawn out upward,
// gone at the top. Over the layer the flames' light is screened onto it, so
// it shows through them; behind it they are laid under it.
use super::*;

const FL_HEIGHT: usize = 0;
const FL_SIZE: usize = 1;
const FL_TURBULENCE: usize = 2;
const FL_SPEED: usize = 3;
const FL_INTENSITY: usize = 4;
const FL_WIND: usize = 5;
const FL_FUEL: usize = 6;
const FL_PALETTE: usize = 7;
const FL_CORE: usize = 8;
const FL_MID: usize = FL_CORE + 4;
const FL_EDGE: usize = FL_MID + 4;
const FL_LAYER: usize = FL_EDGE + 4;
const FL_SEED: usize = FL_LAYER + 1;
const FL_OPACITY: usize = FL_SEED + 1;
// The controls' places, for flames_controls().
const FLP_CORE: i32 = 8;
const FLP_MID: i32 = 9;
const FLP_EDGE: i32 = 10;
const _: () = assert!(FL_OPACITY == 22 && FL_LAYER == 20 && FL_PALETTE == 7 && FL_FUEL == 6, "the values' places the shader reads");
fn flames_still(v: &[f32]) -> bool {
    // The flames alone always change the layer: it goes.
    if clamp(whole(v, FL_LAYER, 1), 0, 2) == 2 {
        return false;
    }
    !(clamp(value(v, FL_OPACITY, 100.0), 0.0, 100.0) > 0.0) || !(clamp(value(v, FL_INTENSITY, 100.0), 0.0, 300.0) > 0.0)
}
pub(crate) unsafe extern "C" fn flames_inert(v: *const f32, n: i32) -> i32 {
    i32::from(flames_still(values(v, n)))
}
pub(crate) unsafe extern "C" fn flames_varies(v: *const f32, n: i32) -> i32 {
    let v = values(v, n);
    i32::from(!flames_still(v) && clamp(value(v, FL_SPEED, 1.2), 0.0, 10.0) > 0.0 && clamp(value(v, FL_TURBULENCE, 60.0), 0.0, 200.0) > 0.0)
}
/// Room for the flames round the layer: as high as they climb, as far as the
/// wind bends them, the noise pushes them and their tips spread.
pub(crate) unsafe extern "C" fn flames_reach(v: *const f32, n: i32, _scale: f64) -> f64 {
    let v = values(v, n);
    if flames_still(v) {
        return 0.0;
    }
    let climb = 1.25 * clamp(f64::from(value(v, FL_HEIGHT, 90.0)), 1.0, 1000.0);
    let lean = clamp(f64::from(value(v, FL_WIND, 0.0)), -100.0, 100.0).abs() / 100.0;
    let push =
        clamp(f64::from(value(v, FL_SIZE, 28.0)), 2.0, 400.0) * (clamp(f64::from(value(v, FL_TURBULENCE, 60.0)), 0.0, 200.0) / 100.0 + 0.6);
    ((climb * (1.0 + lean) + push + 4.0) / 16.0).ceil() * 16.0
}
/// How far from a pixel its heat comes from: up to twice the climb below it --
/// the doubling steps go that far, and what is left there still counts beside a
/// flame's edge --, leaning as the wind bends it, from where the noise pushes it.
pub(crate) unsafe extern "C" fn flames_reads(v: *const f32, n: i32, _scale: f64, _: *const Context) -> f64 {
    let v = values(v, n);
    let below = 2.5 * clamp(f64::from(value(v, FL_HEIGHT, 90.0)), 1.0, 1000.0);
    let lean = clamp(f64::from(value(v, FL_WIND, 0.0)), -100.0, 100.0).abs() / 100.0;
    let turbulence = clamp(f64::from(value(v, FL_TURBULENCE, 60.0)), 0.0, 200.0) / 100.0;
    let size = clamp(f64::from(value(v, FL_SIZE, 28.0)), 2.0, 400.0);
    // (Half a pixel a step for the rounding of the steps' shifts.)
    max(below + 0.5 * turbulence * size, below * lean + 8.0 + (0.7 * turbulence + 0.6) * size)
}
/// What the flames share, in raster pixels and seconds, in floats as the card has them.
#[derive(Clone, Copy, Default)]
struct FlameLook {
    climb: f32,
    size: f32,
    turb: f32,
    speed: f32,
    intensity: f32,
    lean: f32,
    opacity: f32,
    /// The middle of the layer's box: the licks' noise is laid from it, so it
    /// stays put on the layer and Flame Size grows it out of the middle.
    mid_x: f32,
    mid_y: f32,
    rise: f32,
    drift: f32,
    flicker: f32,
    fuel: i32,
    layer: i32,
    seed: u32,
    edge: [f32; 4],
    mid: [f32; 4],
    core: [f32; 4],
    hot: [f32; 4],
}
/// The doubling steps that carry the heat `climb` rows up: 2^steps - 1 >= climb.
pub(crate) fn flame_steps(climb: f32) -> i32 {
    let mut k = 1;
    while k < 16 && (((1 << k) - 1) as f32) < climb {
        k += 1;
    }
    k
}
const FLAME_PALETTES: [[[f32; 3]; 4]; 3] = [
    [[0.75, 0.12, 0.02], [1.0, 0.38, 0.03], [1.0, 0.82, 0.3], [1.0, 0.97, 0.85]],
    [[0.05, 0.08, 0.55], [0.12, 0.42, 1.0], [0.55, 0.82, 1.0], [0.92, 0.97, 1.0]],
    [[0.04, 0.4, 0.05], [0.2, 0.85, 0.12], [0.7, 1.0, 0.45], [0.95, 1.0, 0.9]],
];
fn flame_look(v: &[f32], context: &Context, area: &Rect) -> FlameLook {
    let mut k = FlameLook::default();
    let scale = scale_of(context) as f32;
    k.climb = 1.25 * clamp(value(v, FL_HEIGHT, 90.0), 1.0, 1000.0) * scale;
    k.size = max(0.5, clamp(value(v, FL_SIZE, 28.0), 2.0, 400.0) * scale);
    k.turb = clamp(value(v, FL_TURBULENCE, 60.0), 0.0, 200.0) / 100.0;
    k.speed = clamp(value(v, FL_SPEED, 1.2), 0.0, 10.0);
    k.intensity = clamp(value(v, FL_INTENSITY, 100.0), 0.0, 300.0) / 100.0;
    k.lean = clamp(value(v, FL_WIND, 0.0), -100.0, 100.0) / 100.0;
    k.opacity = clamp(value(v, FL_OPACITY, 100.0), 0.0, 100.0) / 100.0;
    k.mid_x = area.x as f32 + area.w as f32 * 0.5;
    k.mid_y = area.y as f32 + area.h as f32 * 0.5;
    let seconds = context.seconds as f32;
    k.rise = seconds * k.speed * 2.0;
    k.drift = 1.7 + seconds * k.speed * 1.1;
    k.flicker = seconds * k.speed * 0.7;
    k.fuel = clamp(whole(v, FL_FUEL, 0), 0, 1);
    k.layer = clamp(whole(v, FL_LAYER, 1), 0, 2);
    k.seed = scramble((max(0, whole(v, FL_SEED, 1)) as u32).wrapping_mul(7919).wrapping_add(41));
    let palette = clamp(whole(v, FL_PALETTE, 0), 0, 3);
    if palette < 3 {
        let p = palette as usize;
        for c in 0..3 {
            k.edge[c] = FLAME_PALETTES[p][0][c];
            k.mid[c] = FLAME_PALETTES[p][1][c];
            k.core[c] = FLAME_PALETTES[p][2][c];
            k.hot[c] = FLAME_PALETTES[p][3][c];
        }
        k.edge[3] = 1.0;
        k.mid[3] = 1.0;
        k.core[3] = 1.0;
        k.hot[3] = 1.0;
    } else {
        let e = colour_at(v, FL_EDGE, Colour { r: 0.6, g: 0.06, b: 0.02, a: 1.0 });
        let m = colour_at(v, FL_MID, Colour { r: 1.0, g: 0.4, b: 0.05, a: 1.0 });
        let c = colour_at(v, FL_CORE, Colour { r: 1.0, g: 0.85, b: 0.35, a: 1.0 });
        let edge = [e.r, e.g, e.b, e.a];
        let mid = [m.r, m.g, m.b, m.a];
        let core = [c.r, c.g, c.b, c.a];
        for i in 0..4 {
            k.edge[i] = edge[i];
            k.mid[i] = mid[i];
            k.core[i] = core[i];
            // White-hot: the core most of the way to white.
            k.hot[i] = if i < 3 { core[i] + (1.0 - core[i]) * 0.7 } else { core[i] };
        }
    }
    k
}
/// What burns at a pixel, from its straight colour: its coverage, or that
/// times how far its brightness is over the middle -- a faint haze or a dark
/// background does not catch.
#[inline]
pub(crate) fn flame_fuel(p: &[f32], mode: i32) -> f32 {
    let a = clamp((p[3] - 0.08) / 0.92, 0.0, 1.0);
    if mode == 0 {
        a
    } else {
        a * clamp((0.2126 * p[0] + 0.7152 * p[1] + 0.0722 * p[2] - 0.45) / 0.4, 0.0, 1.0)
    }
}
/// Where on the flame a heat lies: 1 at the fuel, falling straight to 0 at
/// the top of the climb.
#[inline(always)]
fn flame_shape(h: f32) -> f32 {
    clamp(1.0 + quick::ln(f64::from(max(h, 1e-20))) as f32 / 4.0, 0.0, 1.0)
}
/// A value noise over whole-number cells, eased between them.
#[inline(always)]
fn flame_lattice(i: i32, j: i32, seed: u32, salt: u32) -> f32 {
    (scramble(seed ^ (i as u32).wrapping_mul(0x8DA6B343) ^ (j as u32).wrapping_mul(0xD8163841) ^ salt.wrapping_mul(0xCB1AB31F)) >> 8) as f32
        / 16777216.0
}
#[inline(always)]
pub(crate) fn flame_noise(u: &Run, w: &Run, seed: u32, salt: u32) -> Run {
    hashed_noise(
        u,
        w,
        #[inline(always)]
        |i, j| flame_lattice(i, j, seed, salt),
    )
}
/// Two octaves, the finer drifting on through time of its own.
#[inline(always)]
pub(crate) fn flame_fbm(u: &Run, w: &Run, drift: f32, seed: u32, salt: u32) -> Run {
    let coarse = flame_noise(u, w, seed, salt);
    let fine = flame_noise(&run(|i| u[i] * 2.03 + 5.2), &run(|i| w[i] * 2.03 + drift), seed, salt + 1);
    run(|i| 0.65 * coarse[i] + 0.35 * fine[i])
}
/// A row of `width` numbers read at places from `from` to `to` along: the places
/// that find every one of them within it (0..0 where none does).
#[inline(always)]
pub(crate) fn within(from: i32, to: i32, width: usize) -> std::ops::Range<usize> {
    let wide = width as i64;
    let first = max(-i64::from(from), 0);
    let end = min(wide - i64::from(to), wide);
    if first < end {
        first as usize..end as usize
    } else {
        0..0
    }
}
/// The numbers `by` places along from each of those.
#[inline(always)]
pub(crate) fn along<'a, T>(row: &'a [T], inside: &std::ops::Range<usize>, by: i32) -> &'a [T] {
    let from = if inside.is_empty() { 0 } else { (inside.start as i64 + i64::from(by)) as usize };
    &row[from..][..inside.len()]
}
pub(crate) unsafe extern "C" fn flames_shader_passes(v: *const f32, n: i32, context: *const Context) -> i32 {
    let v = values(v, n);
    let scale = Context::read(context).map_or(1.0, |c| scale_of(&c)) as f32;
    flame_steps(1.25 * clamp(value(v, FL_HEIGHT, 90.0), 1.0, 1000.0) * scale) + 1
}
pub(crate) unsafe extern "C" fn flames_process(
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
    if width <= 0 || height <= 0 || flames_still(v) {
        return 0;
    }
    let k = flame_look(v, &context, &box_of(&context, width, height));
    let steps = flame_steps(k.climb);
    let (wu, hu) = (width as usize, height as usize);
    let count = wu * hu;
    let rows = Pixels::new(pixels, stride);
    let mut kept_heat = Scratch::new(count);
    let mut kept_spare = Scratch::new(count);
    let mut heat = Shared32(kept_heat.as_mut_ptr());
    let mut spare = Shared32(kept_spare.as_mut_ptr());
    for_rows(
        &context,
        height,
        #[inline(always)]
        |begin, end| {
            for y in begin..end {
                // SAFETY: row y of the picture is only read; row y of the heat is this worker's alone.
                let p = unsafe { std::slice::from_raw_parts(rows.row_ptr(y) as *const f32, wu * 4) };
                let o = unsafe { std::slice::from_raw_parts_mut(heat.at(y as usize * wu), wu) };
                for x in 0..wu {
                    o[x] = flame_fuel(&p[x * 4..x * 4 + 4], k.fuel);
                }
            }
        },
    );
    // Each step: the best of a pixel and the one `down` rows below it, shifted
    // against the wind and cooled by the way between them.
    for step in 0..steps {
        let down = 1i32 << step;
        let lean = -k.lean * down as f32;
        let shift = trunc_i32(if lean < 0.0 { -(-lean + 0.5).floor() } else { (lean + 0.5).floor() });
        let cool = (-(down as f32) * 4.0 / k.climb).exp();
        let (from, to) = (heat, spare);
        for_rows(
            &context,
            height,
            #[inline(always)]
            |begin, end| {
                for y in begin..end {
                    // SAFETY: row y of `to` is this worker's alone; `from` is only read.
                    let here = unsafe { std::slice::from_raw_parts(from.at(y as usize * wu) as *const f32, wu) };
                    let o = unsafe { std::slice::from_raw_parts_mut(to.at(y as usize * wu), wu) };
                    if y + down >= height {
                        o.copy_from_slice(here);
                        continue;
                    }
                    let below = unsafe { std::slice::from_raw_parts(from.at((y + down) as usize * wu) as *const f32, wu) };
                    let inside = within(shift, shift, wu);
                    for ((o, &here), &below) in o[inside.clone()].iter_mut().zip(&here[inside.clone()]).zip(along(below, &inside, shift)) {
                        let risen = below * cool;
                        *o = if here > risen { here } else { risen };
                    }
                    for x in (0..inside.start).chain(inside.end..wu) {
                        o[x] = max(here[x], 0.0);
                    }
                }
            },
        );
        std::mem::swap(&mut heat, &mut spare);
    }
    // Rows no flame can show in, however the noise pushes the heat: their
    // hottest neighbourhood stays below the faintest flame. Left as they came.
    let mut warm = vec![false; hu];
    let mut near = vec![false; hu];
    {
        let warm_slots = Slots::new(&mut warm);
        for_rows(
            &context,
            height,
            #[inline(always)]
            |begin, end| {
                for y in begin..end {
                    // SAFETY: row y of the heat, only read.
                    let h = unsafe { std::slice::from_raw_parts(heat.at(y as usize * wu) as *const f32, wu) };
                    let mut most = 0.0f32;
                    for x in 0..wu {
                        most = max(most, h[x]);
                    }
                    unsafe { *warm_slots.at(y as usize) = flame_shape(most) * k.intensity >= 0.025 };
                }
            },
        );
    }
    {
        let window = trunc_i32((k.turb * k.size * 0.5).ceil()) + 2;
        let mut before = vec![0i32; hu + 1];
        for y in 0..hu {
            before[y + 1] = before[y] + i32::from(warm[y]);
        }
        for y in 0..height {
            let a = max(0, y - window);
            let b = min(height - 1, y + window);
            near[y as usize] = before[b as usize + 1] - before[a as usize] > 0;
        }
    }
    let hot: &[f32] = std::slice::from_raw_parts(heat.at(0) as *const f32, count);
    let heat_near = {
        #[inline(always)]
        |x: &Run, y: &Run| -> Run { between::<1>(hot, wu, hu, x, y)[0] }
    };
    let near = &near;
    for_rows(
        &context,
        height,
        #[inline(always)]
        |begin, end| {
            for y in begin..end {
                // SAFETY: row y of the picture, this worker's alone.
                let o = unsafe { rows.floats(y, wu * 4) };
                if !near[y as usize] {
                    if k.layer == 2 {
                        o.fill(0.0);
                    }
                    continue;
                }
                let py = y as f32 + 0.5;
                for (block, o) in o.chunks_mut(RUN * 4).enumerate() {
                    let left = block * RUN;
                    let px = run(|i| (left + i) as f32 + 0.5);
                    let u = run(|i| (px[i] - k.mid_x) / k.size);
                    let w = (py - k.mid_y) / k.size + k.rise;
                    let mut sway = [0.0f32; RUN];
                    for (s, &h) in sway.iter_mut().zip(&hot[y as usize * wu + left..][..o.len() / 4]) {
                        *s = h;
                    }
                    let sway = run(|i| 0.35 + 0.65 * (1.0 - flame_shape(sway[i])));
                    let n1 = flame_fbm(&u, &[w; RUN], k.drift, k.seed, 0);
                    let n2 = flame_fbm(&run(|i| u[i] + 31.7), &[w + 11.3; RUN], k.drift, k.seed, 2);
                    // Pushed sideways either way, but only ever read from below: a flame
                    // leans and stretches up, it never hangs under what burns.
                    // The heat between pixels, where the noise pushed it.
                    // Spread sideways the more the higher, so the flames narrow to their tips.
                    let sx = run(|i| px[i] + (n1[i] * 2.0 - 1.0) * k.turb * k.size * 0.7 * sway[i] - 0.5);
                    let sy = run(|i| py + n2[i] * k.turb * k.size * 0.5 * sway[i] - 0.5);
                    let r = run(|i| k.size * 0.6 * sway[i]);
                    let (beside, middle, other) =
                        (heat_near(&run(|i| sx[i] - r[i]), &sy), heat_near(&sx, &sy), heat_near(&run(|i| sx[i] + r[i]), &sy));
                    let shape = run(|i| flame_shape(beside[i] * 0.25 + middle[i] * 0.5 + other[i] * 0.25));
                    // Tongues: a noise drawn out upward, rising with the flames, eats into them the higher the more.
                    // (Where there is nothing to eat into, nothing burns.)
                    let n3 = if any(|i| shape[i] > 0.0) {
                        flame_fbm(&run(|i| u[i] * 1.3 + 9.1), &[w * 0.55 + k.flicker; RUN], k.drift, k.seed, 4)
                    } else {
                        [0.0; RUN]
                    };
                    for (i, q) in o.chunks_exact_mut(4).enumerate() {
                        let (shape, n3) = (shape[i], n3[i]);
                        let cut = min(k.turb * 1.2 * clamp((n3 - 0.2) / 0.6, 0.0, 1.0), 0.97);
                        let fire = max(shape - cut, 0.0) / (1.0 - cut) * k.intensity;
                        let mut a = clamp((fire - 0.03) / 0.15, 0.0, 1.0);
                        a = a * a * (3.0 - 2.0 * a);
                        let heat_of = fire * fire;
                        let t1 = clamp((heat_of - 0.01) / 0.12, 0.0, 1.0);
                        let t2 = clamp((heat_of - 0.15) / 0.3, 0.0, 1.0);
                        let t3 = clamp((heat_of - 0.6) / 0.4, 0.0, 1.0);
                        let mut c = [0.0f32; 4];
                        for i in 0..4 {
                            c[i] = k.edge[i] + (k.mid[i] - k.edge[i]) * t1 + (k.core[i] - k.mid[i]) * t2 + (k.hot[i] - k.core[i]) * t3;
                        }
                        let alpha = a * c[3] * k.opacity;
                        if !(alpha > 0.0) {
                            if k.layer == 2 {
                                q.fill(0.0);
                            }
                            continue;
                        }
                        if k.layer == 2 {
                            for i in 0..3 {
                                q[i] = clamp(c[i], 0.0, 1.0);
                            }
                            q[3] = alpha;
                            continue;
                        }
                        let own = q[3];
                        let mut rgb = [0.0f32; 3];
                        let out;
                        if k.layer == 0 {
                            // Over: the flames' light screened onto the layer, which shows through them.
                            out = own + alpha * (1.0 - own);
                            for i in 0..3 {
                                let under = q[i] * own;
                                let lit = c[i] * alpha;
                                rgb[i] = if out > 0.0 { (under + lit - under * lit) / out } else { 0.0 };
                            }
                        } else {
                            out = own + alpha * (1.0 - own);
                            for i in 0..3 {
                                rgb[i] = if out > 0.0 { (q[i] * own + c[i] * alpha * (1.0 - own)) / out } else { 0.0 };
                            }
                        }
                        for i in 0..3 {
                            q[i] = clamp(rgb[i], 0.0, 1.0);
                        }
                        q[3] = out;
                    }
                }
            }
        },
    );
    0
}
/// The numbers of a picture of `N` a pixel between its pixels, at a run of places;
/// past its edges there is nothing.
#[inline(always)]
pub(crate) fn between<const N: usize>(all: &[f32], width: usize, height: usize, x: &Run, y: &Run) -> [Run; N] {
    let (mut ix, mut iy, mut tx, mut ty) = ([0i32; RUN], [0i32; RUN], [0.0f32; RUN], [0.0f32; RUN]);
    for i in 0..RUN {
        let (fx, fy) = (x[i].floor(), y[i].floor());
        (ix[i], iy[i]) = (whole_of(fx), whole_of(fy));
        (tx[i], ty[i]) = (x[i] - fx, y[i] - fy);
    }
    let (right, bottom) = (width as i32 - 1, height as i32 - 1);
    let mut corners = [[[0.0f32; RUN]; 4]; N];
    if !any(|i| (ix[i] < 0) | (iy[i] < 0) | (ix[i] >= right) | (iy[i] >= bottom)) {
        for i in 0..RUN {
            let at = (iy[i] as usize * width + ix[i] as usize) * N;
            for c in 0..N {
                // SAFETY: the pixel, the one beside it and the two under them are inside.
                unsafe {
                    corners[c][0][i] = *all.get_unchecked(at + c);
                    corners[c][1][i] = *all.get_unchecked(at + N + c);
                    corners[c][2][i] = *all.get_unchecked(at + width * N + c);
                    corners[c][3][i] = *all.get_unchecked(at + width * N + N + c);
                }
            }
        }
    } else {
        let read = {
            #[inline(always)]
            |x: i32, y: i32, c: usize| {
                if x >= 0 && y >= 0 && x <= right && y <= bottom {
                    all[(y as usize * width + x as usize) * N + c]
                } else {
                    0.0
                }
            }
        };
        for i in 0..RUN {
            let (x0, y0) = (ix[i], iy[i]);
            let (x1, y1) = (x0.wrapping_add(1), y0.wrapping_add(1));
            for (c, corners) in corners.iter_mut().enumerate() {
                (corners[0][i], corners[1][i]) = (read(x0, y0, c), read(x1, y0, c));
                (corners[2][i], corners[3][i]) = (read(x0, y1, c), read(x1, y1, c));
            }
        }
    }
    std::array::from_fn(|c| {
        let [a, b, d, e] = &corners[c];
        run(|i| (a[i] * (1.0 - tx[i]) + b[i] * tx[i]) * (1.0 - ty[i]) + (d[i] * (1.0 - tx[i]) + e[i] * tx[i]) * ty[i])
    })
}
// The same on the card: a pass a doubling step, then the flames.
pub(crate) const FLAMES_SHADER: &str = concat!(
    r#"
uint flScramble(uint h) { h ^= h >> 16u; h *= 0x7feb352du; h ^= h >> 15u; h *= 0x846ca68bu; h ^= h >> 16u; return h; }
int flWhole(float v) { return int(v < 0. ? -floor(-v + .5) : floor(v + .5)); }
float flFuel(vec4 t, int mode) {
  float a = clamp((t.a - .08) / .92, 0., 1.);
  return mode == 0 ? a : a * clamp((.2126 * t.r + .7152 * t.g + .0722 * t.b - .45) / .4, 0., 1.);
}
float flShape(float h) { return clamp(1. + log(max(h, 1e-20)) / 4., 0., 1.); }
float flLattice(int i, int j, uint seed, uint salt) {
  return float(flScramble(seed ^ (uint(i) * 0x8DA6B343u) ^ (uint(j) * 0xD8163841u) ^ (salt * 0xCB1AB31Fu)) >> 8u) / 16777216.;
}
float flNoise(float u, float w, uint seed, uint salt) {
  float fu = floor(u), fw = floor(w);
  int i = int(fu), j = int(fw);
  float tu = u - fu, tw = w - fw;
  tu = tu * tu * (3. - 2. * tu);
  tw = tw * tw * (3. - 2. * tw);
  float a = flLattice(i, j, seed, salt), b = flLattice(i + 1, j, seed, salt);
  float c = flLattice(i, j + 1, seed, salt), d = flLattice(i + 1, j + 1, seed, salt);
  float top = a + (b - a) * tu, bottom = c + (d - c) * tu;
  return top + (bottom - top) * tw;
}
float flFbm(float u, float w, float drift, uint seed, uint salt) {
  return .65 * flNoise(u, w, seed, salt) + .35 * flNoise(u * 2.03 + 5.2, w * 2.03 + drift, seed, salt + 1u);
}
float flHeat(ivec2 q) { return wavyPixel(q).r; }
float flNear(float x, float y) {
  float fx = floor(x), fy = floor(y);
  ivec2 i = ivec2(int(fx), int(fy));
  float tx = x - fx, ty = y - fy;
  return (flHeat(i) * (1. - tx) + flHeat(i + ivec2(1, 0)) * tx) * (1. - ty) +
         (flHeat(i + ivec2(0, 1)) * (1. - tx) + flHeat(i + ivec2(1, 1)) * tx) * ty;
}
vec3 flPalette(int p, int k) {
  if (p == 1) return k == 0 ? vec3(.05, .08, .55) : k == 1 ? vec3(.12, .42, 1.) : k == 2 ? vec3(.55, .82, 1.) : vec3(.92, .97, 1.);
  if (p == 2) return k == 0 ? vec3(.04, .4, .05) : k == 1 ? vec3(.2, .85, .12) : k == 2 ? vec3(.7, 1., .45) : vec3(.95, 1., .9);
  return k == 0 ? vec3(.75, .12, .02) : k == 1 ? vec3(1., .38, .03) : k == 2 ? vec3(1., .82, .3) : vec3(1., .97, .85);
}
vec4 wavyEffect(vec4 v, vec2 p, vec2 s) {
  if (wavyPasses < 2) return v;
  float scale = wavyScale > 0. ? wavyScale : 1.;
  float climb = 1.25 * clamp(param_height, 1., 1000.) * scale;
  float lean = clamp(param_wind, -100., 100.) / 100.;
  ivec2 q = ivec2(floor(p));
  if (wavyPass < wavyPasses - 1) {
    int down = 1 << wavyPass;
    float l = -lean * float(down);
    ivec2 b = q + ivec2(flWhole(l), down);
    float cool = exp(-float(down) * 4. / climb);
    if (wavyPass == 0) {
      int mode = clamp(flWhole(values[6]), 0, 1);
      return vec4(max(flFuel(v, mode), flFuel(wavyPixel(b), mode) * cool), 0., 0., 0.);
    }
    return vec4(max(v.r, flHeat(b) * cool), 0., 0., 0.);
  }
  vec4 own = wavyOriginal(q);
  int layer = clamp(flWhole(values[20]), 0, 2);
  float size = max(.5, clamp(param_size, 2., 400.) * scale);
  float turb = clamp(param_turbulence, 0., 200.) / 100.;
  float speed = clamp(param_speed, 0., 10.);
  float intensity = clamp(param_intensity, 0., 300.) / 100.;
  float opacity = clamp(param_opacity, 0., 100.) / 100.;
  uint seed = flScramble(uint(max(0, flWhole(values[21]))) * 7919u + 41u);
  vec4 bx = wavyBox;
  if (!(bx.z > 0. && bx.w > 0.)) bx = vec4(0., 0., s);
  vec2 boxMid = bx.xy + bx.zw * .5;
  float rise = wavySeconds * speed * 2.;
  float drift = 1.7 + wavySeconds * speed * 1.1;
  float flicker = wavySeconds * speed * .7;
  float u = (p.x - boxMid.x) / size, w = (p.y - boxMid.y) / size + rise;
  float sway = .35 + .65 * (1. - flShape(v.r));
  float n1 = flFbm(u, w, drift, seed, 0u), n2 = flFbm(u + 31.7, w + 11.3, drift, seed, 2u);
  float dx = (n1 * 2. - 1.) * turb * size * .7 * sway, dy = n2 * turb * size * .5 * sway;
  float sx = p.x + dx - .5, sy = p.y + dy - .5, r = size * .6 * sway;
  float h = flNear(sx - r, sy) * .25 + flNear(sx, sy) * .5 + flNear(sx + r, sy) * .25;
  float shape = flShape(h);
  float n3 = flFbm(u * 1.3 + 9.1, w * .55 + flicker, drift, seed, 4u);
  float cut = min(turb * 1.2 * clamp((n3 - .2) / .6, 0., 1.), .97);
  float fire = max(shape - cut, 0.) / (1. - cut) * intensity;
  float a = clamp((fire - .03) / .15, 0., 1.);
  a = a * a * (3. - 2. * a);
  float heat = fire * fire;
  float t1 = clamp((heat - .01) / .12, 0., 1.), t2 = clamp((heat - .15) / .3, 0., 1.), t3 = clamp((heat - .6) / .4, 0., 1.);
  int palette = clamp(flWhole(values[7]), 0, 3);
  vec4 edge, mid, core, hot;
  if (palette < 3) {
    edge = vec4(flPalette(palette, 0), 1.);
    mid = vec4(flPalette(palette, 1), 1.);
    core = vec4(flPalette(palette, 2), 1.);
    hot = vec4(flPalette(palette, 3), 1.);
  } else {
    edge = clamp(param_edge, 0., 1.);
    mid = clamp(param_mid, 0., 1.);
    core = clamp(param_core, 0., 1.);
    hot = vec4(core.rgb + (1. - core.rgb) * .7, core.a);
  }
  vec4 c = edge + (mid - edge) * t1 + (core - mid) * t2 + (hot - core) * t3;
  float alpha = a * c.a * opacity;
  if (!(alpha > 0.)) return layer == 2 ? vec4(0.) : own;
  if (layer == 2) return vec4(clamp(c.rgb, 0., 1.), alpha);
  float out_;
  vec3 rgb;
  if (layer == 0) {
    out_ = own.a + alpha * (1. - own.a);
    vec3 under = own.rgb * own.a, lit = c.rgb * alpha;
    rgb = out_ > 0. ? (under + lit - under * lit) / out_ : vec3(0.);
  } else {
    out_ = own.a + alpha * (1. - own.a);
    rgb = out_ > 0. ? (own.rgb * own.a + c.rgb * alpha * (1. - own.a)) / out_ : vec3(0.);
  }
  return vec4(clamp(rgb, 0., 1.), out_);
}"#,
    "\0"
);

pub(crate) unsafe extern "C" fn flames_controls(v: *const f32, n: i32, parameter: i32) -> u32 {
    match parameter {
        FLP_CORE | FLP_MID | FLP_EDGE => {
            if clamp(whole(values(v, n), FL_PALETTE, 0), 0, 3) == 3 {
                0
            } else {
                WFX_CONTROL_HIDDEN
            }
        }
        _ => 0,
    }
}
pub(crate) static FLAMES_PARAMETERS: Shared<[Parameter; 14]> = Shared([
    number(c"height", c"Height", 1.0, 1000.0, 90.0, 1.0, Some(c" px"), None),
    number(c"size", c"Flame Size", 2.0, 400.0, 28.0, 0.5, Some(c" px"), None),
    number(c"turbulence", c"Turbulence", 0.0, 200.0, 60.0, 1.0, Some(c" %"), None),
    number(c"speed", c"Speed", 0.0, 10.0, 1.2, 0.05, None, None),
    number(c"intensity", c"Intensity", 0.0, 300.0, 100.0, 1.0, Some(c" %"), None),
    number(c"wind", c"Wind", -100.0, 100.0, 0.0, 1.0, Some(c" %"), None),
    choice(c"fuel", c"Burns From", c"Shape\nBright Parts", 2, 0),
    choice(c"palette", c"Colours", c"Fire\nBlue Flame\nGreen Flame\nCustom", 4, 0),
    color(c"core", c"Core Colour", 1.0, 0.85, 0.35, 1.0),
    color(c"mid", c"Middle Colour", 1.0, 0.4, 0.05, 1.0),
    color(c"edge", c"Edge Colour", 0.6, 0.06, 0.02, 1.0),
    choice(c"layer", c"Layer", c"Flames Over\nFlames Behind\nFlames Only", 3, 1),
    number(c"seed", c"Seed", 0.0, 10000.0, 1.0, 1.0, None, None),
    number(c"opacity", c"Opacity", 0.0, 100.0, 100.0, 1.0, Some(c" %"), None),
]);

pub(crate) static FLAMES_HELP: Shared<[*const c_char; 14]> = Shared([
    c"How high the flames climb above what burns, in layer pixels".as_ptr(),
    c"How big the licks of flame are: small for a crackling fire, large for slow rolling flames".as_ptr(),
    c"How wildly the flames sway, and how much they break into separate tongues at their tips".as_ptr(),
    c"How fast the flames rise and flicker".as_ptr(),
    c"How hot the fire burns: above 100 % more of it glows yellow and white, and it climbs a little higher".as_ptr(),
    c"Bends the flames sideways: below 0 to the left, above 0 to the right".as_ptr(),
    c"What catches fire: the layer's whole shape, or only its bright parts (for footage)".as_ptr(),
    c"The fire's colours: an ordinary fire, a gas flame's blue, a chemical green, or three of your own".as_ptr(),
    c"The colour of the hottest part, by what burns".as_ptr(),
    c"The colour between the core and the edges".as_ptr(),
    c"The colour of the flames' cool edges and tips".as_ptr(),
    c"The flames over the layer, behind it (the layer stays in front, easy to read), or the flames alone".as_ptr(),
    c"Another fire: other licks and flickers".as_ptr(),
    c"How strongly the flames show".as_ptr(),
]);
