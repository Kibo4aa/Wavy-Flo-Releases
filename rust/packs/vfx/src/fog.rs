// ---- Fog ---------------------------------------------------------------------------------
// Fog drifting over the layer: soft banks of a fractal noise rolling along
// with the wind and slowly changing shape, thicker toward the ground, the sky
// or the same all over, in a colour of its own -- in front of the layer,
// behind it (where it is clear), or the fog alone. The fog keeps to the
// layer's box, as Rain and Snow do. Each pixel on its own, from where it lies
// in the box: the host may hand the picture over a strip at a time.
use super::*;

const FG_DENSITY: usize = 0;
const FG_SCALE: usize = 1;
const FG_DETAIL: usize = 2;
const FG_CONTRAST: usize = 3;
const FG_DIRECTION: usize = 4;
const FG_SPEED: usize = 5;
const FG_EVOLUTION: usize = 6;
const FG_FADE: usize = 7;
const FG_LENGTH: usize = 8;
const FG_COLOUR: usize = 9;
const FG_LAYER: usize = FG_COLOUR + 4;
const FG_SEED: usize = FG_LAYER + 1;
const FG_OPACITY: usize = FG_SEED + 1;
// The controls' places, for fog_controls().
const FGP_LENGTH: i32 = 8;
const _: () = assert!(FG_OPACITY == 15 && FG_LAYER == 13 && FG_FADE == 7, "the values' places the shader reads");
fn fog_still(v: &[f32]) -> bool {
    // The fog alone always changes the layer: it goes.
    if clamp(whole(v, FG_LAYER, 0), 0, 2) == 2 {
        return false;
    }
    !(clamp(value(v, FG_DENSITY, 80.0), 0.0, 200.0) > 0.0)
        || !(clamp(value(v, FG_OPACITY, 100.0), 0.0, 100.0) > 0.0)
        || !(colour_at(v, FG_COLOUR, Colour { r: 0.85, g: 0.88, b: 0.92, a: 1.0 }).a > 0.0)
}
pub(crate) unsafe extern "C" fn fog_inert(v: *const f32, n: i32) -> i32 {
    i32::from(fog_still(values(v, n)))
}
pub(crate) unsafe extern "C" fn fog_varies(v: *const f32, n: i32) -> i32 {
    let v = values(v, n);
    i32::from(!fog_still(v) && (clamp(value(v, FG_SPEED, 30.0), 0.0, 2000.0) > 0.0 || clamp(value(v, FG_EVOLUTION, 0.2), 0.0, 10.0) > 0.0))
}
/// What every pixel shares, in raster pixels and seconds, in floats as the card has them.
#[derive(Clone, Copy)]
struct FogLook {
    density: f32,
    scale: f32,
    contrast: f32,
    cx: f32,
    cy: f32,
    evolve: f32,
    length: f32,
    opacity: f32,
    bx: f32,
    by: f32,
    bw: f32,
    bh: f32,
    octaves: i32,
    fade: i32,
    layer: i32,
    seed: u32,
    colour: Colour,
}
fn fog_look(v: &[f32], context: &Context, area: &Rect) -> FogLook {
    let scale = scale_of(context) as f32;
    // Drift Direction as a light's: 0 up, 90 to the right.
    let mut turns = value(v, FG_DIRECTION, 90.0) / 360.0;
    turns -= turns.floor();
    let seconds = context.seconds as f32;
    let travel = clamp(value(v, FG_SPEED, 30.0), 0.0, 2000.0) * scale * seconds;
    FogLook {
        density: clamp(value(v, FG_DENSITY, 80.0), 0.0, 200.0) / 100.0,
        scale: max(2.0, clamp(value(v, FG_SCALE, 300.0), 10.0, 5000.0) * scale),
        octaves: clamp(whole(v, FG_DETAIL, 4), 1, 6),
        contrast: clamp(value(v, FG_CONTRAST, 40.0), 0.0, 100.0) / 100.0,
        cx: (turns * TAU).sin() * travel,
        cy: -(turns * TAU).cos() * travel,
        evolve: seconds * clamp(value(v, FG_EVOLUTION, 0.2), 0.0, 10.0),
        fade: clamp(whole(v, FG_FADE, 1), 0, 2),
        length: clamp(value(v, FG_LENGTH, 60.0), 1.0, 100.0) / 100.0,
        opacity: clamp(value(v, FG_OPACITY, 100.0), 0.0, 100.0) / 100.0,
        layer: clamp(whole(v, FG_LAYER, 0), 0, 2),
        seed: scramble((max(0, whole(v, FG_SEED, 1)) as u32).wrapping_mul(7919).wrapping_add(53)),
        colour: colour_at(v, FG_COLOUR, Colour { r: 0.85, g: 0.88, b: 0.92, a: 1.0 }),
        bx: area.x as f32,
        by: area.y as f32,
        bw: area.w as f32,
        bh: area.h as f32,
    }
}
/// How much fog covers the middles of a run of pixels of a row: 0 outside the box.
#[inline(always)]
fn fog_at(k: &FogLook, px: &Run, py: f32) -> Run {
    if !(py >= k.by && py < k.by + k.bh) {
        return [0.0; RUN];
    }
    // Banks lie wider than they stand tall, as fog does. Laid from the box's
    // middle: the banks stay put on the layer however its raster is framed,
    // and Size grows them out of its middle.
    let mut u = run(|i| (px[i] - (k.bx + k.bw * 0.5) - k.cx) / k.scale);
    let mut w = [(py - (k.by + k.bh * 0.5) - k.cy) / (k.scale * 0.6); RUN];
    let mut sum = [0.0f32; RUN];
    let mut amp = 0.5f32;
    let mut norm = 0.0f32;
    let mut f = 1.0f32;
    for o in 0..k.octaves {
        // Each octave drifts on through time of its own, so the banks change shape.
        let e = k.evolve * (0.35 + 0.15 * o as f32);
        let one = flame_noise(&run(|i| u[i] * f + o as f32 * 17.31 + e), &run(|i| w[i] * f + o as f32 * 9.13 - e * 0.6), k.seed, o as u32);
        for i in 0..RUN {
            sum[i] += amp * one[i];
            // The finer wisps turned a little from the coarser, so no grid shows through.
            let turned = 0.825336 * u[i] - 0.564642 * w[i];
            w[i] = 0.564642 * u[i] + 0.825336 * w[i];
            u[i] = turned;
        }
        norm += amp;
        amp *= 0.5;
        f *= 2.0;
    }
    let cut = k.contrast * 0.45;
    let mut t = 1.0f32;
    if k.fade != 0 {
        let mut along = (py - k.by) / k.bh;
        if k.fade == 2 {
            along = 1.0 - along;
        }
        t = clamp((along - (1.0 - k.length)) / k.length, 0.0, 1.0);
        t = t * t * (3.0 - 2.0 * t);
    }
    run(|i| {
        let amount = clamp((sum[i] / norm - cut) / (1.0 - cut) * (1.0 + k.contrast), 0.0, 1.0) * t;
        let covers = min(amount * k.density, 1.0) * k.colour.a * k.opacity;
        if (px[i] >= k.bx) & (px[i] < k.bx + k.bw) {
            covers
        } else {
            0.0
        }
    })
}
pub(crate) unsafe extern "C" fn fog_process(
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
    if width <= 0 || height <= 0 || fog_still(v) {
        return 0;
    }
    let k = fog_look(v, &context, &box_of(&context, width, height));
    let place = raster_place(&context, width, height);
    let c = [k.colour.r, k.colour.g, k.colour.b];
    let rows = Pixels::new(pixels, stride);
    let wu = width as usize;
    for_rows(
        &context,
        height,
        #[inline(always)]
        |begin, end| {
            for y in begin..end {
                // SAFETY: row y of the picture, this worker's alone.
                let o = unsafe { rows.floats(y, wu * 4) };
                let py = (place.y + y) as f32 + 0.5;
                for (block, o) in o.chunks_mut(RUN * 4).enumerate() {
                    let left = place.x + (block * RUN) as i32;
                    let covers = fog_at(&k, &run(|i| (left + i as i32) as f32 + 0.5), py);
                    for (q, &alpha) in o.chunks_exact_mut(4).zip(&covers) {
                        if !(alpha > 0.0) {
                            if k.layer == 2 {
                                q.fill(0.0);
                            }
                            continue;
                        }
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
// The same on the card.
pub(crate) const FOG_SHADER: &str = concat!(
    r#"
uint fgScramble(uint h) { h ^= h >> 16u; h *= 0x7feb352du; h ^= h >> 15u; h *= 0x846ca68bu; h ^= h >> 16u; return h; }
int fgWhole(float v) { return int(v < 0. ? -floor(-v + .5) : floor(v + .5)); }
float fgLattice(int i, int j, uint seed, uint salt) {
  return float(fgScramble(seed ^ (uint(i) * 0x8DA6B343u) ^ (uint(j) * 0xD8163841u) ^ (salt * 0xCB1AB31Fu)) >> 8u) / 16777216.;
}
float fgNoise(float u, float w, uint seed, uint salt) {
  float fu = floor(u), fw = floor(w);
  int i = int(fu), j = int(fw);
  float tu = u - fu, tw = w - fw;
  tu = tu * tu * (3. - 2. * tu);
  tw = tw * tw * (3. - 2. * tw);
  float a = fgLattice(i, j, seed, salt), b = fgLattice(i + 1, j, seed, salt);
  float c = fgLattice(i, j + 1, seed, salt), d = fgLattice(i + 1, j + 1, seed, salt);
  float top = a + (b - a) * tu, bottom = c + (d - c) * tu;
  return top + (bottom - top) * tw;
}
vec4 wavyEffect(vec4 v, vec2 p, vec2 s) {
  int layer = clamp(fgWhole(values[13]), 0, 2);
  vec4 colour = clamp(param_color, 0., 1.);
  float density = clamp(param_density, 0., 200.) / 100.;
  float opacity = clamp(param_opacity, 0., 100.) / 100.;
  if (layer != 2 && (!(density > 0.) || !(opacity > 0.) || !(colour.a > 0.))) return v;
  vec4 b = wavyBox;
  if (!(b.z > 0. && b.w > 0.)) b = vec4(0., 0., s);
  float alpha = 0.;
  if (p.x >= b.x && p.y >= b.y && p.x < b.x + b.z && p.y < b.y + b.w) {
    float scale = wavyScale > 0. ? wavyScale : 1.;
    float size = max(2., clamp(param_scale, 10., 5000.) * scale);
    int octaves = clamp(fgWhole(param_detail), 1, 6);
    float contrast = clamp(param_contrast, 0., 100.) / 100.;
    float turns = param_direction / 360.;
    turns -= floor(turns);
    float travel = clamp(param_speed, 0., 2000.) * scale * wavySeconds;
    float cx = sin(turns * 6.28318531) * travel, cy = -cos(turns * 6.28318531) * travel;
    float evolve = wavySeconds * clamp(param_evolution, 0., 10.);
    int fade = clamp(fgWhole(values[7]), 0, 2);
    float len = clamp(param_fadeLength, 1., 100.) / 100.;
    uint seed = fgScramble(uint(max(0, fgWhole(param_seed))) * 7919u + 53u);
    float u = (p.x - (b.x + b.z * .5) - cx) / size, w = (p.y - (b.y + b.w * .5) - cy) / (size * .6);
    float sum = 0., amp = .5, norm = 0., f = 1.;
    for (int o = 0; o < 6; ++o) {
      if (o >= octaves) break;
      float e = evolve * (.35 + .15 * float(o));
      sum += amp * fgNoise(u * f + float(o) * 17.31 + e, w * f + float(o) * 9.13 - e * .6, seed, uint(o));
      norm += amp;
      amp *= .5;
      f *= 2.;
      float turned = .825336 * u - .564642 * w;
      w = .564642 * u + .825336 * w;
      u = turned;
    }
    float g = sum / norm, cut = contrast * .45;
    float amount = clamp((g - cut) / (1. - cut) * (1. + contrast), 0., 1.);
    if (fade != 0) {
      float along = (p.y - b.y) / b.w;
      if (fade == 2) along = 1. - along;
      float t = clamp((along - (1. - len)) / len, 0., 1.);
      t = t * t * (3. - 2. * t);
      amount *= t;
    }
    alpha = min(amount * density, 1.) * colour.a * opacity;
  }
  if (!(alpha > 0.)) return layer == 2 ? vec4(0.) : v;
  if (layer == 2) return vec4(colour.rgb, alpha);
  float out_ = layer == 0 ? alpha + v.a * (1. - alpha) : v.a + alpha * (1. - v.a);
  vec3 mixed = layer == 0 ? colour.rgb * alpha + v.rgb * v.a * (1. - alpha) : v.rgb * v.a + colour.rgb * alpha * (1. - v.a);
  return out_ > 0. ? vec4(clamp(mixed / out_, 0., 1.), out_) : vec4(0.);
}"#,
    "\0"
);

pub(crate) unsafe extern "C" fn fog_controls(v: *const f32, n: i32, parameter: i32) -> u32 {
    if parameter == FGP_LENGTH && clamp(whole(values(v, n), FG_FADE, 1), 0, 2) == 0 {
        return WFX_CONTROL_DIMMED;
    }
    0
}
pub(crate) static FOG_PARAMETERS: Shared<[Parameter; 13]> = Shared([
    number(c"density", c"Density", 0.0, 200.0, 80.0, 1.0, Some(c" %"), None),
    number(c"scale", c"Size", 10.0, 5000.0, 300.0, 1.0, Some(c" px"), None),
    number(c"detail", c"Detail", 1.0, 6.0, 4.0, 1.0, None, None),
    number(c"contrast", c"Patchiness", 0.0, 100.0, 40.0, 1.0, Some(c" %"), None),
    angle(c"direction", c"Drift Direction", 90.0, None),
    number(c"speed", c"Drift Speed", 0.0, 2000.0, 30.0, 1.0, Some(c" px/s"), None),
    number(c"evolution", c"Evolution", 0.0, 10.0, 0.2, 0.05, None, None),
    choice(c"fade", c"Thicker", c"All Over\nToward the Bottom\nToward the Top", 3, 1),
    number(c"fadeLength", c"Fade Length", 1.0, 100.0, 60.0, 1.0, Some(c" %"), None),
    color(c"color", c"Colour", 0.85, 0.88, 0.92, 1.0),
    choice(c"layer", c"Layer", c"Fog Over\nFog Behind\nFog Only", 3, 0),
    number(c"seed", c"Seed", 0.0, 10000.0, 1.0, 1.0, None, None),
    number(c"opacity", c"Opacity", 0.0, 100.0, 100.0, 1.0, Some(c" %"), None),
]);

pub(crate) static FOG_HELP: Shared<[*const c_char; 13]> = Shared([
    c"How thick the fog is: above 100 % its banks close up into a wall".as_ptr(),
    c"How wide the fog's banks are, in layer pixels".as_ptr(),
    c"How many finer layers of wisps lie over the banks".as_ptr(),
    c"How patchy the fog is: 0 an even haze, 100 separate drifting wisps".as_ptr(),
    c"Which way the wind carries the fog: 0 up, 90 to the right".as_ptr(),
    c"How fast the fog drifts, in layer pixels a second".as_ptr(),
    c"How fast the banks change shape as they drift".as_ptr(),
    c"Where the fog lies thickest: all over the layer, toward its bottom like ground mist, or toward its top".as_ptr(),
    c"How far up (or down) the fog reaches from where it is thickest, in percent of the layer's height".as_ptr(),
    c"The fog's colour; its alpha thins it".as_ptr(),
    c"The fog in front of the layer, behind it (only where it is clear), or the fog alone".as_ptr(),
    c"Another fog: other banks and wisps".as_ptr(),
    c"How strongly the fog shows".as_ptr(),
]);
