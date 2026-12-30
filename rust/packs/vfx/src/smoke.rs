// ---- Smoke -------------------------------------------------------------------------------
// Smoke rising from the layer: from its shape -- or its bright parts -- a
// plume climbs, widening and thinning as it goes, curls and breaks into
// wisps that roll upward with time, bent by the wind; thick smoke darker
// than thin. Over the layer, behind it, or the smoke alone.
//
// How much smoke a pixel holds: all the fuel on the way down from it, each
// row thinned as exp(-3 d / height) and spread sideways the further it lies,
// added up -- and with it the mean of how far that fuel lies, the smoke's
// age, which sets how far it curls and when it is gone (nothing is left a
// Height above the nearest fuel). Both sums are worked out in a few doubling
// steps: step k adds to each pixel the sums 2^k rows below it, through a
// five-tap spread whose gaps grow with 2^k -- the card running a pass a step,
// the processor a sweep. A rising noise then pushes where each pixel reads
// the sums, and rolls billows through them.
use super::*;

const SM_HEIGHT: usize = 0;
const SM_SPREAD: usize = 1;
const SM_SIZE: usize = 2;
const SM_TURBULENCE: usize = 3;
const SM_SPEED: usize = 4;
const SM_DENSITY: usize = 5;
const SM_WIND: usize = 6;
const SM_SOURCE: usize = 7;
const SM_COLOUR: usize = 8;
const SM_SHADING: usize = SM_COLOUR + 4;
const SM_LAYER: usize = SM_SHADING + 1;
const SM_SEED: usize = SM_LAYER + 1;
const SM_OPACITY: usize = SM_SEED + 1;
const _: () = assert!(SM_OPACITY == 15 && SM_LAYER == 13 && SM_SOURCE == 7, "the values' places the shader reads");
fn smoke_still(v: &[f32]) -> bool {
    // The smoke alone always changes the layer: it goes.
    if clamp(whole(v, SM_LAYER, 1), 0, 2) == 2 {
        return false;
    }
    !(clamp(value(v, SM_OPACITY, 100.0), 0.0, 100.0) > 0.0)
        || !(clamp(value(v, SM_DENSITY, 100.0), 0.0, 400.0) > 0.0)
        || !(colour_at(v, SM_COLOUR, Colour { r: 0.62, g: 0.62, b: 0.65, a: 1.0 }).a > 0.0)
}
pub(crate) unsafe extern "C" fn smoke_inert(v: *const f32, n: i32) -> i32 {
    i32::from(smoke_still(values(v, n)))
}
pub(crate) unsafe extern "C" fn smoke_varies(v: *const f32, n: i32) -> i32 {
    let v = values(v, n);
    i32::from(!smoke_still(v) && clamp(value(v, SM_SPEED, 1.0), 0.0, 10.0) > 0.0 && clamp(value(v, SM_TURBULENCE, 100.0), 0.0, 200.0) > 0.0)
}
/// Room for the smoke round the layer: as high as it rises, or as far as it
/// spreads and the wind bends it (with a pixel and a half a doubling step for
/// the rounding of the steps' shifts), and as far as the noise pushes it.
pub(crate) unsafe extern "C" fn smoke_reach(v: *const f32, n: i32, _scale: f64) -> f64 {
    let v = values(v, n);
    if smoke_still(v) {
        return 0.0;
    }
    let climb = clamp(f64::from(value(v, SM_HEIGHT, 220.0)), 1.0, 2000.0);
    let lean = clamp(f64::from(value(v, SM_WIND, 0.0)), -100.0, 100.0).abs() / 100.0;
    let spread = clamp(f64::from(value(v, SM_SPREAD, 60.0)), 0.0, 100.0) / 100.0;
    let push =
        clamp(f64::from(value(v, SM_SIZE, 60.0)), 2.0, 400.0) * clamp(f64::from(value(v, SM_TURBULENCE, 100.0)), 0.0, 200.0) / 100.0 * 0.9;
    ((max(climb, (lean + spread) * climb + 24.0) + push + 4.0) / 16.0).ceil() * 16.0
}
/// How far from a pixel its smoke comes from: up to twice the height below it, as
/// far as the doubling steps go (a twentieth of thick smoke rises from past the
/// first), as wide as that spreads and leans, from where the noise pushes it.
pub(crate) unsafe extern "C" fn smoke_reads(v: *const f32, n: i32, _scale: f64, _: *const Context) -> f64 {
    let v = values(v, n);
    let below = 2.0 * clamp(f64::from(value(v, SM_HEIGHT, 220.0)), 1.0, 2000.0);
    let lean = clamp(f64::from(value(v, SM_WIND, 0.0)), -100.0, 100.0).abs() / 100.0;
    let spread = clamp(f64::from(value(v, SM_SPREAD, 60.0)), 0.0, 100.0) / 100.0;
    let push = clamp(f64::from(value(v, SM_SIZE, 60.0)), 2.0, 400.0) * clamp(f64::from(value(v, SM_TURBULENCE, 100.0)), 0.0, 200.0) / 100.0;
    max(below + 0.5 * push, below * (lean + spread) + 24.0 + 0.9 * push)
}
/// What the smoke shares, in raster pixels and seconds, in floats as the card has them.
#[derive(Clone, Copy)]
struct SmokeLook {
    climb: f32,
    spread: f32,
    size: f32,
    turb: f32,
    density: f32,
    lean: f32,
    shading: f32,
    opacity: f32,
    /// The middle of the layer's box: the billows' noise is laid from it, so
    /// it stays put on the layer and Billow Size grows it out of the middle.
    mid_x: f32,
    mid_y: f32,
    rise: f32,
    drift: f32,
    flicker: f32,
    thickness: f32,
    source: i32,
    layer: i32,
    seed: u32,
    colour: Colour,
}
fn smoke_look(v: &[f32], context: &Context, area: &Rect) -> SmokeLook {
    let scale = scale_of(context) as f32;
    let speed = clamp(value(v, SM_SPEED, 1.0), 0.0, 10.0);
    let seconds = context.seconds as f32;
    SmokeLook {
        climb: clamp(value(v, SM_HEIGHT, 220.0), 1.0, 2000.0) * scale,
        spread: clamp(value(v, SM_SPREAD, 60.0), 0.0, 100.0) / 100.0,
        size: max(0.5, clamp(value(v, SM_SIZE, 60.0), 2.0, 400.0) * scale),
        turb: clamp(value(v, SM_TURBULENCE, 100.0), 0.0, 200.0) / 100.0,
        density: clamp(value(v, SM_DENSITY, 100.0), 0.0, 400.0) / 100.0,
        lean: clamp(value(v, SM_WIND, 0.0), -100.0, 100.0) / 100.0,
        shading: clamp(value(v, SM_SHADING, 50.0), 0.0, 100.0) / 100.0,
        opacity: clamp(value(v, SM_OPACITY, 100.0), 0.0, 100.0) / 100.0,
        mid_x: area.x as f32 + area.w as f32 * 0.5,
        mid_y: area.y as f32 + area.h as f32 * 0.5,
        rise: seconds * speed * 1.2,
        drift: 1.7 + seconds * speed * 0.8,
        flicker: seconds * speed * 0.5,
        // Fuel this deep below a pixel makes its smoke 63 % thick at 100 % Density.
        thickness: 12.0 * scale,
        source: clamp(whole(v, SM_SOURCE, 0), 0, 1),
        layer: clamp(whole(v, SM_LAYER, 1), 0, 2),
        seed: scramble((max(0, whole(v, SM_SEED, 1)) as u32).wrapping_mul(7919).wrapping_add(67)),
        colour: colour_at(v, SM_COLOUR, Colour { r: 0.62, g: 0.62, b: 0.65, a: 1.0 }),
    }
}
pub(crate) unsafe extern "C" fn smoke_shader_passes(v: *const f32, n: i32, context: *const Context) -> i32 {
    let v = values(v, n);
    let scale = Context::read(context).map_or(1.0, |c| scale_of(&c)) as f32;
    flame_steps(clamp(value(v, SM_HEIGHT, 220.0), 1.0, 2000.0) * scale) + 1
}
pub(crate) unsafe extern "C" fn smoke_process(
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
    if width <= 0 || height <= 0 || smoke_still(v) {
        return 0;
    }
    let k = smoke_look(v, &context, &box_of(&context, width, height));
    let steps = flame_steps(k.climb);
    let (wu, hu) = (width as usize, height as usize);
    let count = wu * hu;
    let rows = Pixels::new(pixels, stride);
    // Two sums a pixel: how much smoke, and how much times how far it came.
    let mut kept_sums = Scratch::new(count * 2);
    let mut kept_spare = Scratch::new(count * 2);
    let mut sums = Shared32(kept_sums.as_mut_ptr());
    let mut spare = Shared32(kept_spare.as_mut_ptr());
    for_rows(
        &context,
        height,
        #[inline(always)]
        |begin, end| {
            for y in begin..end {
                // SAFETY: row y of the picture is only read; row y of the sums is this worker's alone.
                let p = unsafe { std::slice::from_raw_parts(rows.row_ptr(y) as *const f32, wu * 4) };
                let o = unsafe { std::slice::from_raw_parts_mut(sums.at(y as usize * wu * 2), wu * 2) };
                for x in 0..wu {
                    o[x * 2] = flame_fuel(&p[x * 4..x * 4 + 4], k.source);
                    o[x * 2 + 1] = 0.0;
                }
            }
        },
    );
    // Each step: the sums `down` rows below, shifted against the wind, spread
    // over five taps `gap` apart (the outer ones Spread x down out, so the plume
    // widens by Spread each side for every row it rises) and thinned by the way.
    for step in 0..steps {
        let down = 1i32 << step;
        let lean = -k.lean * down as f32;
        let wide = k.spread * down as f32 * 0.5;
        let shift = trunc_i32(if lean < 0.0 { -(-lean + 0.5).floor() } else { (lean + 0.5).floor() });
        let gap = trunc_i32((wide + 0.5).floor());
        let thin = (-(down as f32) * 3.0 / k.climb).exp();
        let (from, to) = (sums, spare);
        for_rows(
            &context,
            height,
            #[inline(always)]
            |begin, end| {
                for y in begin..end {
                    // SAFETY: row y of `to` is this worker's alone; `from` is only read.
                    let here = unsafe { std::slice::from_raw_parts(from.at(y as usize * wu * 2) as *const f32, wu * 2) };
                    let o = unsafe { std::slice::from_raw_parts_mut(to.at(y as usize * wu * 2), wu * 2) };
                    if y + down >= height {
                        o.copy_from_slice(here);
                        continue;
                    }
                    let below = unsafe { std::slice::from_raw_parts(from.at((y + down) as usize * wu * 2) as *const f32, wu * 2) };
                    // Where all five taps fall inside the row the processor takes several
                    // pixels at once; at its ends each is looked at. The same sums either way.
                    let inside = within(shift - 2 * gap, shift + 2 * gap, wu);
                    {
                        let below = below.as_chunks::<2>().0;
                        let taps = [-2, -1, 0, 1, 2].map(|k| along(below, &inside, shift + k * gap));
                        let here = &here.as_chunks::<2>().0[inside.clone()];
                        let o = &mut o.as_chunks_mut::<2>().0[inside.clone()];
                        let count = o.len();
                        let [t0, t1, t2, t3, t4] = taps.map(|t| &t[..count]);
                        let (here, down) = (&here[..count], down as f32);
                        for x in 0..count {
                            let of = {
                                #[inline(always)]
                                |c: usize| (t0[x][c] + 2.0 * t1[x][c] + 3.0 * t2[x][c] + 2.0 * t3[x][c] + t4[x][c]) / 9.0
                            };
                            let (s, m) = (of(0), of(1));
                            o[x] = [here[x][0] + thin * s, here[x][1] + thin * (m + down * s)];
                        }
                    }
                    let tap = {
                        #[inline(always)]
                        |x: i32, c: usize| if x >= 0 && x < width { below[x as usize * 2 + c] } else { 0.0 }
                    };
                    for x in (0..inside.start).chain(inside.end..wu) {
                        let c0 = x as i32 + shift;
                        let of = {
                            #[inline(always)]
                            |c: usize| {
                                (tap(c0 - 2 * gap, c)
                                    + 2.0 * tap(c0 - gap, c)
                                    + 3.0 * tap(c0, c)
                                    + 2.0 * tap(c0 + gap, c)
                                    + tap(c0 + 2 * gap, c))
                                    / 9.0
                            }
                        };
                        let (s, m) = (of(0), of(1));
                        o[x * 2] = here[x * 2] + thin * s;
                        o[x * 2 + 1] = here[x * 2 + 1] + thin * (m + down as f32 * s);
                    }
                }
            },
        );
        std::mem::swap(&mut sums, &mut spare);
    }
    // Rows no smoke can show in, however the noise pushes where they read: no
    // smoke in reach. Left as they came.
    let mut smoky = vec![false; hu];
    let mut reached = vec![false; hu];
    {
        let smoky_slots = Slots::new(&mut smoky);
        for_rows(
            &context,
            height,
            #[inline(always)]
            |begin, end| {
                for y in begin..end {
                    // SAFETY: row y of the sums, only read.
                    let h = unsafe { std::slice::from_raw_parts(sums.at(y as usize * wu * 2) as *const f32, wu * 2) };
                    let mut any = false;
                    let mut x = 0;
                    while x < wu && !any {
                        any = h[x * 2] > 0.0;
                        x += 1;
                    }
                    unsafe { *smoky_slots.at(y as usize) = any };
                }
            },
        );
    }
    {
        let window = trunc_i32((k.turb * k.size * 0.5).ceil()) + 2;
        let mut before = vec![0i32; hu + 1];
        for y in 0..hu {
            before[y + 1] = before[y] + i32::from(smoky[y]);
        }
        for y in 0..height {
            let a = max(0, y - window);
            let b = min(height - 1, y + window);
            reached[y as usize] = before[b as usize + 1] - before[a as usize] > 0;
        }
    }
    let held: &[f32] = std::slice::from_raw_parts(sums.at(0) as *const f32, count * 2);
    let reached = &reached;
    for_rows(
        &context,
        height,
        #[inline(always)]
        |begin, end| {
            for y in begin..end {
                // SAFETY: row y of the picture, this worker's alone.
                let o = unsafe { rows.floats(y, wu * 4) };
                if !reached[y as usize] {
                    if k.layer == 2 {
                        o.fill(0.0);
                    }
                    continue;
                }
                let py = y as f32 + 0.5;
                for (block, o) in o.chunks_mut(RUN * 4).enumerate() {
                    let left = block * RUN;
                    let px = run(|i| (left + i) as f32 + 0.5);
                    // Old smoke curls the most; young smoke, and the clear air beside what
                    // smokes, hardly at all -- going smoothly from one to the other.
                    let mut sway = [0.0f32; RUN];
                    for (s, here) in sway.iter_mut().zip(held[(y as usize * wu + left) * 2..][..o.len() / 2].as_chunks::<2>().0) {
                        *s = here[1] / (here[0] + k.thickness * 0.004);
                    }
                    let sway = run(|i| 0.15 + 0.85 * clamp(sway[i] / k.climb, 0.0, 1.0));
                    let u = run(|i| (px[i] - k.mid_x) / k.size);
                    let w = (py - k.mid_y) / k.size + k.rise;
                    let n1 = flame_fbm(&u, &[w; RUN], k.drift, k.seed, 0);
                    let n2 = flame_fbm(&run(|i| u[i] + 31.7), &[w + 11.3; RUN], k.drift, k.seed, 2);
                    // Pushed sideways either way, but only ever read from below: smoke
                    // drifts and rolls upward, it never sinks under what smokes.
                    let sx = run(|i| px[i] + (n1[i] * 2.0 - 1.0) * k.turb * k.size * 0.9 * sway[i] - 0.5);
                    let sy = run(|i| py + n2[i] * k.turb * k.size * 0.5 * sway[i] - 0.5);
                    let [thick, came] = between::<2>(held, wu, hu, &sx, &sy);
                    let mut dens = [0.0f32; RUN];
                    if any(|i| thick[i] > 0.0) {
                        let along = run(|i| clamp((came[i] + k.climb * 1e-4) / (thick[i] + 1e-4) / k.climb, 0.0, 1.0));
                        // Billows: a noise curled by the push itself, rolling through the
                        // smoke the more the older it is.
                        let across = run(|i| u[i] * 1.1 + 9.1 + (n1[i] - 0.5) * 1.6 * k.turb);
                        let down = run(|i| w * 0.8 + k.flicker + (n2[i] - 0.5) * 1.6 * k.turb);
                        let n3 = flame_fbm(&across, &down, k.drift, k.seed, 4);
                        for i in 0..RUN {
                            let fade = 1.0 - along[i];
                            let billow = max(0.0, 1.0 + (n3[i] - 0.5) * 3.6 * k.turb * (0.35 + 0.65 * along[i]));
                            let so = 1.0 - quick::exp_f32(-k.density * thick[i] * billow * fade * fade / k.thickness);
                            dens[i] = if thick[i] > 0.0 { so } else { 0.0 };
                        }
                    }
                    for (q, &dens) in o.chunks_exact_mut(4).zip(&dens) {
                        let alpha = dens * k.colour.a * k.opacity;
                        if !(alpha > 0.0) {
                            if k.layer == 2 {
                                q.fill(0.0);
                            }
                            continue;
                        }
                        let dark = 1.0 - k.shading * 0.6 * dens;
                        let c = [k.colour.r * dark, k.colour.g * dark, k.colour.b * dark];
                        if k.layer == 2 {
                            q[0] = c[0];
                            q[1] = c[1];
                            q[2] = c[2];
                            q[3] = alpha;
                            continue;
                        }
                        let own = q[3];
                        let out = if k.layer == 0 { alpha + own * (1.0 - alpha) } else { own + alpha * (1.0 - own) };
                        for i in 0..3 {
                            let mixed = if k.layer == 0 {
                                c[i] * alpha + q[i] * own * (1.0 - alpha)
                            } else {
                                q[i] * own + c[i] * alpha * (1.0 - own)
                            };
                            q[i] = if out > 0.0 { clamp(mixed / out, 0.0, 1.0) } else { 0.0 };
                        }
                        q[3] = out;
                    }
                }
            }
        },
    );
    0
}
// The same on the card: a pass a doubling step, then the smoke.
pub(crate) const SMOKE_SHADER: &str = concat!(
    r#"
uint smScramble(uint h) { h ^= h >> 16u; h *= 0x7feb352du; h ^= h >> 15u; h *= 0x846ca68bu; h ^= h >> 16u; return h; }
int smWhole(float v) { return int(v < 0. ? -floor(-v + .5) : floor(v + .5)); }
float smFuel(vec4 t, int mode) {
  float a = clamp((t.a - .08) / .92, 0., 1.);
  return mode == 0 ? a : a * clamp((.2126 * t.r + .7152 * t.g + .0722 * t.b - .45) / .4, 0., 1.);
}
float smLattice(int i, int j, uint seed, uint salt) {
  return float(smScramble(seed ^ (uint(i) * 0x8DA6B343u) ^ (uint(j) * 0xD8163841u) ^ (salt * 0xCB1AB31Fu)) >> 8u) / 16777216.;
}
float smNoise(float u, float w, uint seed, uint salt) {
  float fu = floor(u), fw = floor(w);
  int i = int(fu), j = int(fw);
  float tu = u - fu, tw = w - fw;
  tu = tu * tu * (3. - 2. * tu);
  tw = tw * tw * (3. - 2. * tw);
  float a = smLattice(i, j, seed, salt), b = smLattice(i + 1, j, seed, salt);
  float c = smLattice(i, j + 1, seed, salt), d = smLattice(i + 1, j + 1, seed, salt);
  float top = a + (b - a) * tu, bottom = c + (d - c) * tu;
  return top + (bottom - top) * tw;
}
float smFbm(float u, float w, float drift, uint seed, uint salt) {
  return .65 * smNoise(u, w, seed, salt) + .35 * smNoise(u * 2.03 + 5.2, w * 2.03 + drift, seed, salt + 1u);
}
vec2 smSums(ivec2 q) { return wavyPixel(q).rg; }
vec2 smNear(float x, float y) {
  float fx = floor(x), fy = floor(y);
  ivec2 i = ivec2(int(fx), int(fy));
  float tx = x - fx, ty = y - fy;
  return (smSums(i) * (1. - tx) + smSums(i + ivec2(1, 0)) * tx) * (1. - ty) +
         (smSums(i + ivec2(0, 1)) * (1. - tx) + smSums(i + ivec2(1, 1)) * tx) * ty;
}
vec4 wavyEffect(vec4 v, vec2 p, vec2 s) {
  if (wavyPasses < 2) return v;
  float scale = wavyScale > 0. ? wavyScale : 1.;
  float climb = clamp(param_height, 1., 2000.) * scale;
  ivec2 q = ivec2(floor(p));
  if (wavyPass < wavyPasses - 1) {
    int down = 1 << wavyPass;
    float lean = clamp(param_wind, -100., 100.) / 100.;
    float l = -lean * float(down);
    int gap = smWhole(clamp(param_spread, 0., 100.) / 100. * float(down) * .5);
    float thin = exp(-float(down) * 3. / climb);
    ivec2 b = q + ivec2(smWhole(l), down);
    ivec2 g1 = ivec2(gap, 0), g2 = ivec2(2 * gap, 0);
    if (wavyPass == 0) {
      int mode = clamp(smWhole(values[7]), 0, 1);
      float f = (smFuel(wavyPixel(b - g2), mode) + 2. * smFuel(wavyPixel(b - g1), mode) + 3. * smFuel(wavyPixel(b), mode) +
                 2. * smFuel(wavyPixel(b + g1), mode) + smFuel(wavyPixel(b + g2), mode)) / 9.;
      return vec4(smFuel(v, mode) + thin * f, 0. + thin * (0. + float(down) * f), 0., 0.);
    }
    vec2 sum = (smSums(b - g2) + 2. * smSums(b - g1) + 3. * smSums(b) + 2. * smSums(b + g1) + smSums(b + g2)) / 9.;
    return vec4(v.r + thin * sum.x, v.g + thin * (sum.y + float(down) * sum.x), 0., 0.);
  }
  vec4 own = wavyOriginal(q);
  int layer = clamp(smWhole(values[13]), 0, 2);
  float size = max(.5, clamp(param_size, 2., 400.) * scale);
  float turb = clamp(param_turbulence, 0., 200.) / 100.;
  float speed = clamp(param_speed, 0., 10.);
  float density = clamp(param_density, 0., 400.) / 100.;
  float shading = clamp(param_shading, 0., 100.) / 100.;
  float opacity = clamp(param_opacity, 0., 100.) / 100.;
  vec4 colour = clamp(param_color, 0., 1.);
  uint seed = smScramble(uint(max(0, smWhole(param_seed))) * 7919u + 67u);
  vec4 bx = wavyBox;
  if (!(bx.z > 0. && bx.w > 0.)) bx = vec4(0., 0., s);
  vec2 boxMid = bx.xy + bx.zw * .5;
  float rise = wavySeconds * speed * 1.2;
  float drift = 1.7 + wavySeconds * speed * .8;
  float flicker = wavySeconds * speed * .5;
  float thickness = 12. * scale;
  float age0 = v.g / (v.r + thickness * .004);
  float sway = .15 + .85 * clamp(age0 / climb, 0., 1.);
  float u = (p.x - boxMid.x) / size, w = (p.y - boxMid.y) / size + rise;
  float n1 = smFbm(u, w, drift, seed, 0u), n2 = smFbm(u + 31.7, w + 11.3, drift, seed, 2u);
  float dx = (n1 * 2. - 1.) * turb * size * .9 * sway, dy = n2 * turb * size * .5 * sway;
  vec2 sm = smNear(p.x + dx - .5, p.y + dy - .5);
  float along = clamp((sm.y + climb * 1e-4) / (sm.x + 1e-4) / climb, 0., 1.);
  float fade = 1. - along;
  float n3 = smFbm(u * 1.1 + 9.1 + (n1 - .5) * 1.6 * turb, w * .8 + flicker + (n2 - .5) * 1.6 * turb, drift, seed, 4u);
  float billow = max(0., 1. + (n3 - .5) * 3.6 * turb * (.35 + .65 * along));
  float dens = 1. - exp(-density * sm.x * billow * fade * fade / thickness);
  float alpha = dens * colour.a * opacity;
  if (!(alpha > 0.)) return layer == 2 ? vec4(0.) : own;
  vec3 c = colour.rgb * (1. - shading * .6 * dens);
  if (layer == 2) return vec4(c, alpha);
  float out_ = layer == 0 ? alpha + own.a * (1. - alpha) : own.a + alpha * (1. - own.a);
  vec3 mixed = layer == 0 ? c * alpha + own.rgb * own.a * (1. - alpha) : own.rgb * own.a + c * alpha * (1. - own.a);
  return out_ > 0. ? vec4(clamp(mixed / out_, 0., 1.), out_) : vec4(0.);
}"#,
    "\0"
);

pub(crate) static SMOKE_PARAMETERS: Shared<[Parameter; 13]> = Shared([
    number(c"height", c"Height", 1.0, 2000.0, 220.0, 1.0, Some(c" px"), None),
    number(c"spread", c"Spread", 0.0, 100.0, 60.0, 1.0, Some(c" %"), None),
    number(c"size", c"Billow Size", 2.0, 400.0, 60.0, 0.5, Some(c" px"), None),
    number(c"turbulence", c"Turbulence", 0.0, 200.0, 100.0, 1.0, Some(c" %"), None),
    number(c"speed", c"Speed", 0.0, 10.0, 1.0, 0.05, None, None),
    number(c"density", c"Density", 0.0, 400.0, 100.0, 1.0, Some(c" %"), None),
    number(c"wind", c"Wind", -100.0, 100.0, 0.0, 1.0, Some(c" %"), None),
    choice(c"source", c"Rises From", c"Shape\nBright Parts", 2, 0),
    color(c"color", c"Colour", 0.62, 0.62, 0.65, 1.0),
    number(c"shading", c"Shading", 0.0, 100.0, 50.0, 1.0, Some(c" %"), None),
    choice(c"layer", c"Layer", c"Smoke Over\nSmoke Behind\nSmoke Only", 3, 1),
    number(c"seed", c"Seed", 0.0, 10000.0, 1.0, 1.0, None, None),
    number(c"opacity", c"Opacity", 0.0, 100.0, 100.0, 1.0, Some(c" %"), None),
]);

pub(crate) static SMOKE_HELP: Shared<[*const c_char; 13]> = Shared([
    c"How high the smoke rises before it has thinned away, in layer pixels".as_ptr(),
    c"How much the smoke widens as it rises: 0 a straight column".as_ptr(),
    c"How big the smoke's billows and curls are".as_ptr(),
    c"How much the smoke curls, rolls and breaks into wisps".as_ptr(),
    c"How fast the smoke rises and rolls".as_ptr(),
    c"How thick the smoke is: more fuel below makes thicker smoke too".as_ptr(),
    c"Bends the smoke sideways: below 0 to the left, above 0 to the right".as_ptr(),
    c"What smokes: the layer's whole shape, or only its bright parts (for footage)".as_ptr(),
    c"The smoke's colour; its alpha thins it".as_ptr(),
    c"How much darker the smoke is where it is thick".as_ptr(),
    c"The smoke in front of the layer, behind it (the layer stays in front, easy to read), or the smoke alone".as_ptr(),
    c"Other smoke: other billows and curls".as_ptr(),
    c"How strongly the smoke shows".as_ptr(),
]);
