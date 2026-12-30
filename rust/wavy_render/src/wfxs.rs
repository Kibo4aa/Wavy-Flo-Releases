//! Effects written as text (effect_packs.cpp's readTextEffect), and the
//! SDK 10 shader host around them. A `.wfxs` file is a description -- JSON
//! in its leading comment, `/* Wavy-Flo effect { ... } */` -- and then a
//! GLSL function, `vec4 wavyEffect(vec4 colour, vec2 coord, vec2 size)`.
//!
//! Read here into an effect the host keeps as it keeps a pack's: its
//! shader, with what the host puts around it (the parameters by name, the
//! helpers, the wrapper the card would run), compiled for the processor
//! (wavy_core::shader) and run there a round at a time; and what it says of
//! its values (inert, varies, reach, passes, a control's state) as
//! expressions of them, each compiled to give one number.

use std::collections::HashSet;
use std::ffi::{c_char, c_void, CString};
use std::path::Path;
use std::ptr::null;
use std::sync::Arc;

use wavy_core::json;
use wavy_core::project::{Json, Object};
use wavy_core::shader::{self, Inputs, Pictures, Program};
use wavy_core::tracker::{Parallel, RowsFn};
use wavy_lanes::squares::Squares;
use wavy_sdk::{
    Context, Effect, Parameter, WFX_BOOL, WFX_CHOICE, WFX_COLOR, WFX_CURVE, WFX_FLOAT, WFX_GROUP, WFX_GROUP_END, WFX_LAYER, WFX_MASK, WFX_MOVES_ALONE,
    WFX_PARAM_ANGLE, WFX_PARAM_COLLAPSED, WFX_PARAM_STILL, WFX_PARAM_WHEEL, WFX_PER_PIXEL, WFX_POINT, WFX_POINT_3D, WFX_WHOLE_LAYER,
};

use crate::packs::{parameter_floats, text, validate, PackEffect};

/// An effect written as text, as loaded: everything its description points
/// at, and its expressions compiled for the processor.
pub struct TextEffect {
    /// Where every string the description names lives.
    strings: Vec<CString>,
    parameters: Vec<Parameter>,
    help: Vec<*const c_char>,
    /// The effect's own text after its description, the description's lines
    /// left blank: line 12 of it is line 12 of the file.
    pub body: String,
    inert: Option<Program>,
    varies: Option<Program>,
    any_size: Option<Program>,
    reach: Option<Program>,
    reads: Option<Program>,
    reads_beneath: Option<Program>,
    pub(crate) passes: Option<Program>,
    /// By parameter; none for one without a rule.
    controls: Vec<Option<Program>>,
    has_controls: bool,
    /// Its gradients' own stops, by parameter, where its description gives them.
    gradients: Vec<(usize, Vec<wavy_sdk::GradientStop>)>,
}

// SAFETY: never changed once read; the pointers are into its own strings.
unsafe impl Send for TextEffect {}
unsafe impl Sync for TextEffect {}

impl TextEffect {
    /// Gradient parameter `index`'s stops before any are set, where the
    /// description gives them.
    pub fn gradient_default(&self, index: usize) -> Option<&[wavy_sdk::GradientStop]> {
        self.gradients.iter().find(|(at, _)| *at == index).map(|(_, stops)| stops.as_slice())
    }

    /// Its "inert": true when it changes nothing at these values. A broken
    /// answer (NaN) changes nothing.
    pub fn inert(&self, values: &[f32]) -> Option<bool> {
        self.inert.as_ref().map(|p| {
            let r = answer(p, values, 1.0, None);
            !r.is_nan() && r != 0.0
        })
    }

    /// Its "varies": whether it moves with time at these values; when it
    /// cannot tell, it moves.
    pub fn varies(&self, values: &[f32]) -> Option<bool> {
        self.varies.as_ref().map(|p| {
            let r = answer(p, values, 1.0, None);
            r.is_nan() || r != 0.0
        })
    }

    #[cfg(test)]
    pub fn says_any_size(&self) -> bool {
        self.any_size.is_some()
    }

    /// Its "anySize": whether at these values it looks the same however large the picture
    /// is that it is run over (`wavy_sdk::Effect::any_size`). Not saying it, or failing to,
    /// it does not.
    pub fn any_size(&self, values: &[f32]) -> i32 {
        self.any_size.as_ref().map_or(0, |p| {
            let r = answer(p, values, 1.0, None);
            if r.is_finite() { r as i32 } else { 0 }
        })
    }

    /// Whether it says how far it reaches.
    pub fn says_reach(&self) -> bool {
        self.reach.is_some()
    }

    /// Its "reach": how far past the layer's edges it draws.
    pub fn reach(&self, values: &[f32], scale: f64) -> Option<f64> {
        self.reach.as_ref().map(|p| {
            let r = answer(p, values, scale, None);
            if r.is_finite() {
                r.max(0.0)
            } else {
                0.0
            }
        })
    }

    pub fn says_what_it_reads(&self) -> bool {
        self.reads.is_some()
    }

    /// Its "reads": how far from a pixel it reads, `context` telling the
    /// layer's box. None when it does not say.
    pub fn reads(&self, values: &[f32], context: &Context) -> Option<f64> {
        self.reads.as_ref().map(|p| answer(p, values, 1.0, Some(context)))
    }

    pub fn says_what_it_reads_beneath(&self) -> bool {
        self.reads_beneath.is_some()
    }

    /// Its "readsBeneath": how far past the picture it is to make it reads what
    /// lies beneath an Effect Layer, `context` telling that picture and the part
    /// of it the layer covers, its box. None when it does not say.
    pub fn reads_beneath(&self, values: &[f32], context: &Context) -> Option<f64> {
        self.reads_beneath.as_ref().map(|p| answer(p, values, 1.0, Some(context)))
    }

    /// Its "passes": how many rounds its shader runs, 1 to 64.
    pub fn passes(&self, values: &[f32], context: &Context) -> Option<i32> {
        self.passes.as_ref().map(|p| {
            let r = answer(p, values, 1.0, Some(context));
            if r.is_nan() {
                1
            } else {
                r.clamp(1.0, 64.0) as i32
            }
        })
    }

    /// Its "controls": whether a parameter's control is shown, dimmed or
    /// hidden at these values (WFX_CONTROL_*). None when it has no rules.
    pub fn control_state(&self, values: &[f32], parameter: i32) -> Option<u32> {
        if !self.has_controls {
            return None;
        }
        let rule = usize::try_from(parameter).ok().and_then(|i| self.controls.get(i)).and_then(Option::as_ref);
        Some(rule.map_or(0, |p| {
            let r = answer(p, values, 1.0, None);
            if r.is_nan() {
                0
            } else {
                (r as i32).clamp(0, 3) as u32
            }
        }))
    }
}

/// An expression's value at these values (and, for "passes", the raster).
fn answer(p: &Program, values: &[f32], scale: f64, context: Option<&Context>) -> f64 {
    let mut inputs = Inputs {
        values: values.as_ptr(),
        value_count: values.len() as i32,
        seconds: 0.0,
        frame: 0.0,
        scale: scale as f32,
        box_: [0.0; 4],
        depth: 32,
        pass: 0,
        passes: 1,
        raster_width: 0,
        raster_height: 0,
    };
    if let Some(c) = context {
        inputs.seconds = c.seconds as f32;
        inputs.frame = c.frame as f32;
        inputs.scale = c.scale as f32;
        inputs.box_ = [c.box_x as f32, c.box_y as f32, c.box_width as f32, c.box_height as f32];
        inputs.depth = c.depth;
        inputs.raster_width = c.raster_width;
        inputs.raster_height = c.raster_height;
    }
    // SAFETY: the values are values.len() floats, alive for the call.
    unsafe { shader::evaluate(p, &inputs) }
}

// ---- What the host puts around an effect's shader --------------------------------

/// A parameter id as a GLSL name: anything but letters, digits and _ becomes _.
fn glsl_name(id: &str) -> String {
    id.bytes().map(|b| if b.is_ascii_alphanumeric() || b == b'_' { b as char } else { '_' }).collect()
}

/// The helpers that need nothing but numbers: a curve read, a luma, whole-
/// number hashing (the same bits on every card and processor, as
/// fract(sin(...)) is not) and the noise made from it.
const VALUE_HELPERS: &str = r#"#define WAVY_SHOWN 0
#define WAVY_DIMMED 1
#define WAVY_HIDDEN 2
float wavyCurve(int at, float x) {
  x = clamp(x, 0.0, 1.0);
  float f = x * 4.0;
  int i = min(3, int(f));
  return mix(values[at + i], values[at + i + 1], f - float(i));
}
float wavyLuma(vec3 c) { return dot(c, vec3(0.2126, 0.7152, 0.0722)); }
vec4 wavyGradient(int at, float t) {
  int n = clamp(int(values[at] + 0.5), 1, 12);
  t = clamp(t, 0.0, 1.0);
  int first = at + 1;
  if (t <= values[first]) return vec4(values[first + 1], values[first + 2], values[first + 3], values[first + 4]);
  for (int k = 0; k < 11; ++k) {
    if (k + 1 >= n) break;
    int a = first + k * 6;
    int b = a + 6;
    if (t <= values[b]) {
      float f = values[b] > values[a] ? (t - values[a]) / (values[b] - values[a]) : 1.0;
      f = pow(f, log(0.5) / log(clamp(values[a + 5], 0.01, 0.99)));
      return mix(vec4(values[a + 1], values[a + 2], values[a + 3], values[a + 4]), vec4(values[b + 1], values[b + 2], values[b + 3], values[b + 4]), f);
    }
  }
  int last = first + (n - 1) * 6;
  return vec4(values[last + 1], values[last + 2], values[last + 3], values[last + 4]);
}
uint wavyHash(uint x) {
  x ^= x >> 16; x *= 0x7feb352du; x ^= x >> 15; x *= 0x846ca68bu; x ^= x >> 16;
  return x;
}
float wavyRandom(vec2 p, float seed) {
  ivec2 i = ivec2(floor(p));
  uint h = wavyHash(uint(i.x) ^ wavyHash(uint(i.y) ^ wavyHash(floatBitsToUint(seed))));
  return float(h >> 8u) * (1.0 / 16777216.0);
}
float wavyNoise(vec2 p, float seed) {
  vec2 i = floor(p);
  vec2 f = p - i;
  vec2 u = f * f * (3.0 - 2.0 * f);
  float a = wavyRandom(i, seed);
  float b = wavyRandom(i + vec2(1.0, 0.0), seed);
  float c = wavyRandom(i + vec2(0.0, 1.0), seed);
  float d = wavyRandom(i + vec2(1.0, 1.0), seed);
  return mix(mix(a, b, u.x), mix(c, d, u.x), u.y);
}
"#;

/// The picture between pixels, mixed in premultiplied colour so clear pixels
/// lend no colour, clear beyond the raster -- and the same with its edge held. The
/// four pixels it is mixed of are there for an effect to mix itself.
const SAMPLE_HELPERS: &str = r#"vec4 wavyPremultiply(vec4 c) { return vec4(c.rgb * c.a, c.a); }
vec4 wavyUnpremultiply(vec4 c) { return c.a > 0.0 ? vec4(c.rgb / c.a, c.a) : vec4(0.0); }
void wavyFour(ivec2 p, out vec4 a, out vec4 b, out vec4 c, out vec4 d) { a = wavyPixel(p); b = wavyPixel(p + ivec2(1, 0)); c = wavyPixel(p + ivec2(0, 1)); d = wavyPixel(p + ivec2(1, 1)); }
vec4 wavySample(vec2 p) {
  vec2 q = p - 0.5;
  vec2 f = floor(q);
  vec2 t = q - f;
  ivec2 i = ivec2(f);
  vec4 a = wavyPremultiply(wavyPixel(i));
  vec4 b = wavyPremultiply(wavyPixel(i + ivec2(1, 0)));
  vec4 c = wavyPremultiply(wavyPixel(i + ivec2(0, 1)));
  vec4 d = wavyPremultiply(wavyPixel(i + ivec2(1, 1)));
  return wavyUnpremultiply(mix(mix(a, b, t.x), mix(c, d, t.x), t.y));
}
vec4 wavySampleEdge(vec2 p) { return wavySample(clamp(p, vec2(0.5), sourceSize - 0.5)); }
"#;

/// What every shader effect may call besides (Wavy-Flo's own, written once so
/// that an effect need not be): noise in space that may loop, fractal noise
/// as a motion designer knows it, blend modes, colour in hue, saturation and
/// lightness, a turn. All of it the same bits on every card and processor,
/// as it is made from whole-number hashing.
const MOTION_HELPERS: &str = r#"uint wavyHash3(ivec3 c, float seed) {
  return wavyHash(uint(c.x) ^ wavyHash(uint(c.y) ^ wavyHash(uint(c.z) ^ wavyHash(floatBitsToUint(seed)))));
}
float wavyLattice(ivec3 c, float seed) { return float(wavyHash3(c, seed) >> 8u) * (2.0 / 16777216.0) - 1.0; }
int wavyWrap(int c, int period) { return period > 0 ? c - period * int(floor(float(c) / float(period))) : c; }
float wavyCorner(ivec3 c, float seed, vec3 f) {
  uint h = wavyHash3(c, seed) & 15u;
  float u = h < 8u ? f.x : f.y;
  float v = h < 4u ? f.y : ((h == 12u || h == 14u) ? f.x : f.z);
  return ((h & 1u) == 0u ? u : -u) + ((h & 2u) == 0u ? v : -v);
}
// Noise in space, -1 to 1. kind: 0 Block, 1 Linear, 2 Soft Linear, 3 Spline
// (smooth, the gradients between the points). z repeats every zPeriod whole
// units (0: never), so a noise moved along z by time loops.
float wavyNoise3(vec3 p, float seed, int kind, int zPeriod) {
  vec3 i = floor(p);
  vec3 f = p - i;
  ivec3 c = ivec3(i);
  int z0 = wavyWrap(c.z, zPeriod);
  int z1 = wavyWrap(c.z + 1, zPeriod);
  if (kind == 0) {
    return mix(wavyLattice(ivec3(c.x, c.y, z0), seed), wavyLattice(ivec3(c.x, c.y, z1), seed), f.z);
  }
  if (kind >= 3) {
    vec3 u = f * f * f * (f * (f * 6.0 - 15.0) + 10.0);
    float a = mix(wavyCorner(ivec3(c.x, c.y, z0), seed, f), wavyCorner(ivec3(c.x + 1, c.y, z0), seed, f - vec3(1.0, 0.0, 0.0)), u.x);
    float b = mix(wavyCorner(ivec3(c.x, c.y + 1, z0), seed, f - vec3(0.0, 1.0, 0.0)), wavyCorner(ivec3(c.x + 1, c.y + 1, z0), seed, f - vec3(1.0, 1.0, 0.0)), u.x);
    float d = mix(wavyCorner(ivec3(c.x, c.y, z1), seed, f - vec3(0.0, 0.0, 1.0)), wavyCorner(ivec3(c.x + 1, c.y, z1), seed, f - vec3(1.0, 0.0, 1.0)), u.x);
    float e = mix(wavyCorner(ivec3(c.x, c.y + 1, z1), seed, f - vec3(0.0, 1.0, 1.0)), wavyCorner(ivec3(c.x + 1, c.y + 1, z1), seed, f - vec3(1.0, 1.0, 1.0)), u.x);
    return clamp(mix(mix(a, b, u.y), mix(d, e, u.y), u.z), -1.0, 1.0);
  }
  vec3 u = kind == 2 ? f * f * (3.0 - 2.0 * f) : f;
  float a = mix(wavyLattice(ivec3(c.x, c.y, z0), seed), wavyLattice(ivec3(c.x + 1, c.y, z0), seed), u.x);
  float b = mix(wavyLattice(ivec3(c.x, c.y + 1, z0), seed), wavyLattice(ivec3(c.x + 1, c.y + 1, z0), seed), u.x);
  float d = mix(wavyLattice(ivec3(c.x, c.y, z1), seed), wavyLattice(ivec3(c.x + 1, c.y, z1), seed), u.x);
  float e = mix(wavyLattice(ivec3(c.x, c.y + 1, z1), seed), wavyLattice(ivec3(c.x + 1, c.y + 1, z1), seed), u.x);
  return mix(mix(a, b, u.y), mix(d, e, u.y), u.z);
}
// Fractal noise, 0 to 1: octaves of wavyNoise3, each `scale` the size of the
// one before (0.5: twice as fine), `influence` its weight (0.7: 70 %), turned
// `rotation` degrees and moved by `offset` from it. octaves may be fractional:
// the last fades in. fractal: 0 Basic, 1 Turbulent Basic, 2 Turbulent Smooth,
// 3 Turbulent Sharp, 4 Dynamic, 5 Max, 6 Smoky, 7 Rocky.
float wavyFractal(vec3 p, float seed, int kind, int fractal, float octaves, float influence, float scale, float rotation, vec2 offset, int zPeriod) {
  vec3 q = p;
  if (fractal == 4) {
    q.xy += 0.75 * vec2(wavyNoise3(p + vec3(5.2, 1.3, 0.0), seed + 101.0, kind, zPeriod), wavyNoise3(p + vec3(1.7, 9.2, 0.0), seed + 211.0, kind, zPeriod));
  }
  float turn = radians(rotation);
  float s = sin(turn);
  float c = cos(turn);
  float shrink = 1.0 / max(scale, 0.01);
  float total = 0.0;
  float weights = 0.0;
  float weight = 1.0;
  float most = clamp(octaves, 1.0, 20.0);
  for (int o = 0; o < 20; ++o) {
    float share = clamp(most - float(o), 0.0, 1.0);
    if (share <= 0.0) break;
    float n = wavyNoise3(q, seed + float(o) * 17.0, kind, zPeriod);
    float v = n * 0.5 + 0.5;
    if (fractal == 1) v = abs(n);
    else if (fractal == 2) v = n * n;
    else if (fractal == 3) v = sqrt(abs(n));
    else if (fractal == 6) v = 1.0 - (1.0 - abs(n)) * (1.0 - abs(n));
    else if (fractal == 7) v = (1.0 - abs(n)) * (1.0 - abs(n));
    float w = weight * share;
    if (fractal == 5) {
      total = max(total, v * w);
      weights = max(weights, w);
    } else {
      total += v * w;
      weights += w;
    }
    weight *= influence;
    q.xy = vec2(c * q.x - s * q.y, s * q.x + c * q.y) * shrink + offset;
  }
  return clamp(total / max(weights, 1e-6), 0.0, 1.0);
}
// The colour `t` laid on `b` by a blend mode, straight colours 0 to 1:
// 0 Normal, 1 Add, 2 Multiply, 3 Screen, 4 Overlay, 5 Soft Light, 6 Hard
// Light, 7 Color Dodge, 8 Color Burn, 9 Darken, 10 Lighten, 11 Difference,
// 12 Exclusion, 13 Subtract, 14 Divide, 15 Linear Burn, 16 Linear Light.
vec3 wavyBlendRgb(vec3 b, vec3 t, int mode) {
  if (mode == 1) return min(b + t, vec3(1.0));
  if (mode == 2) return b * t;
  if (mode == 3) return b + t - b * t;
  if (mode == 4) return mix(2.0 * b * t, 1.0 - 2.0 * (1.0 - b) * (1.0 - t), step(vec3(0.5), b));
  if (mode == 5) return mix(b - (1.0 - 2.0 * t) * b * (1.0 - b), b + (2.0 * t - 1.0) * (sqrt(b) - b), step(vec3(0.5), t));
  if (mode == 6) return mix(2.0 * b * t, 1.0 - 2.0 * (1.0 - b) * (1.0 - t), step(vec3(0.5), t));
  if (mode == 7) return min(b / max(1.0 - t, vec3(1e-5)), vec3(1.0));
  if (mode == 8) return 1.0 - min((1.0 - b) / max(t, vec3(1e-5)), vec3(1.0));
  if (mode == 9) return min(b, t);
  if (mode == 10) return max(b, t);
  if (mode == 11) return abs(b - t);
  if (mode == 12) return b + t - 2.0 * b * t;
  if (mode == 13) return max(b - t, vec3(0.0));
  if (mode == 14) return min(b / max(t, vec3(1e-5)), vec3(1.0));
  if (mode == 15) return max(b + t - 1.0, vec3(0.0));
  if (mode == 16) return clamp(b + 2.0 * t - 1.0, 0.0, 1.0);
  return t;
}
// `top` over `base`, straight alpha both, its colour blended by `mode` where
// the base shows, at `opacity`.
vec4 wavyBlend(vec4 base, vec4 top, int mode, float opacity) {
  float ta = clamp(top.a * opacity, 0.0, 1.0);
  vec3 laid = mix(top.rgb, wavyBlendRgb(base.rgb, top.rgb, mode), base.a);
  float a = ta + base.a * (1.0 - ta);
  return a > 0.0 ? vec4((laid * ta + base.rgb * base.a * (1.0 - ta)) / a, a) : vec4(0.0);
}
// Hue, saturation, lightness, each 0 to 1, and back.
vec3 wavyRgbToHsl(vec3 c) {
  float hi = max(c.r, max(c.g, c.b));
  float lo = min(c.r, min(c.g, c.b));
  float l = (hi + lo) * 0.5;
  float d = hi - lo;
  if (d <= 0.0) return vec3(0.0, 0.0, l);
  float s = l > 0.5 ? d / (2.0 - hi - lo) : d / (hi + lo);
  float h = hi == c.r ? (c.g - c.b) / d + (c.g < c.b ? 6.0 : 0.0) : (hi == c.g ? (c.b - c.r) / d + 2.0 : (c.r - c.g) / d + 4.0);
  return vec3(h / 6.0, s, l);
}
vec3 wavyHslToRgb(vec3 hsl) {
  vec3 rgb = clamp(abs(mod(hsl.x * 6.0 + vec3(0.0, 4.0, 2.0), 6.0) - 3.0) - 1.0, 0.0, 1.0);
  return hsl.z + hsl.y * (rgb - 0.5) * (1.0 - abs(2.0 * hsl.z - 1.0));
}
// A point turned about the origin, degrees clockwise on the screen (y down).
vec2 wavyRotate(vec2 p, float degrees) {
  float a = radians(degrees);
  return vec2(cos(a) * p.x - sin(a) * p.y, sin(a) * p.x + cos(a) * p.y);
}
#line 1
"#;

/// How an effect reads the pictures.
macro_rules! own_pixels {
    () => {
        concat!(
            // Any pixel of the picture entering the effect, straight alpha;
            // transparent beyond its edges.
            "vec4 wavyPixel(ivec2 p){if(p.x<0||p.y<0||p.x>=int(sourceSize.x)||p.y>=int(sourceSize.y))return vec4(0.);",
            "return texelFetch(src,p,0);}\n",
            // The same of the picture as it came to the effect's first pass.
            "vec4 wavyOriginal(ivec2 p){ivec2 s=textureSize(wavyOriginalTexture,0);",
            "if(p.x<0||p.y<0||p.x>=s.x||p.y>=s.y)return vec4(0.);return texelFetch(wavyOriginalTexture,p,0);}\n",
        )
    };
}

/// packShaderSource's head: the plugin writes a function, everything around
/// it is the host's, so it never sees a sampler, a coordinate system or a
/// version pragma.
const WRAPPER_HEAD: &str = concat!(
    "#version 330 core\n",
    "uniform sampler2D src;uniform float values[256];uniform vec2 sourceSize;\n",
    "uniform int processingDepth;\n",
    "uniform float wavySeconds;uniform float wavyFrame;uniform float wavyScale;uniform vec4 wavyBox;\n",
    "uniform int wavyPass;uniform int wavyPasses;\n",
    "uniform sampler2D wavyOriginalTexture;\n",
    "out vec4 result;\n",
    own_pixels!(),
    "#define anjimEffect wavyEffect\n",
);

const WRAPPER_TAIL: &str = "\nvoid main(){ivec2 p=ivec2(gl_FragCoord.xy);\nresult=wavyEffect(texelFetch(src,p,0),gl_FragCoord.xy,sourceSize);}\n";

/// What an expression sees besides the parameters: the uniforms, no picture,
/// and for "reads" and "readsBeneath" a word for all there is.
const EXPRESSION_HEAD: &str = concat!(
    "#define WAVY_ALL 1e30\n",
    "uniform float values[256];uniform vec2 sourceSize;uniform int processingDepth;\n",
    "uniform float wavySeconds;uniform float wavyFrame;uniform float wavyScale;uniform vec4 wavyBox;\n",
    "uniform int wavyPass;uniform int wavyPasses;\n",
);

/// valuesPrelude: the parameters by name (`param_<id>`), and the helpers.
pub fn values_prelude(parameters: &[Parameter]) -> String {
    let mut out = String::from("// Wavy-Flo SDK 10: the parameters by name.\n");
    let mut named = HashSet::new();
    let mut at = 0usize;
    for p in parameters {
        let id = text(p.id);
        let name = format!("param_{}", glsl_name(&id));
        let v = |k: usize| format!("values[{}]", at + k);
        let meaning = match p.kind {
            WFX_FLOAT => format!("({})", v(0)),
            WFX_BOOL => format!("({} > 0.5)", v(0)),
            WFX_CHOICE | WFX_LAYER | WFX_MASK => format!("int({})", v(0)),
            WFX_COLOR => format!("vec4({}, {}, {}, {})", v(0), v(1), v(2), v(3)),
            WFX_POINT => format!("vec2({}, {})", v(0), v(1)),
            WFX_POINT_3D => format!("vec3({}, {}, {})", v(0), v(1), v(2)),
            WFX_CURVE => format!("(x) wavyCurve({at}, x)"),
            wavy_sdk::WFX_GRADIENT => format!("(x) wavyGradient({at}, x)"),
            _ => String::new(),
        };
        if !meaning.is_empty() && !id.is_empty() && named.insert(name.clone()) {
            let call = p.kind == WFX_CURVE || p.kind == wavy_sdk::WFX_GRADIENT;
            out += &format!("#define {name}{}{meaning}\n", if call { "" } else { " " });
        }
        at += parameter_floats(p);
    }
    out + VALUE_HELPERS
}

/// packShaderPrelude: what the host puts before an SDK 10 effect's body.
pub fn shader_prelude(parameters: &[Parameter]) -> String {
    values_prelude(parameters) + SAMPLE_HELPERS + MOTION_HELPERS
}

/// packShaderSource: the whole fragment shader around `body`.
pub fn shader_source(body: &str) -> String {
    format!("{WRAPPER_HEAD}{body}{WRAPPER_TAIL}")
}

/// The same on the card, where no more of the pictures may be there than a part, and no
/// more be drawn: from the pixel `wavyFrom` on `wavyHas` of them, and what is drawn from
/// `wavyAt` on (`wavy_gpu`'s Step::seen).
const CARD_PIXELS: &str = "uniform ivec2 wavyFrom;uniform ivec2 wavyHas;uniform ivec2 wavyAt;\
vec4 wavyThere(ivec2 p){return texelFetch(src,p,0);}\
vec4 wavyPixel(ivec2 p){p-=wavyFrom;if(uint(p.x)>=uint(wavyHas.x)||uint(p.y)>=uint(wavyHas.y))return vec4(0.);return texelFetch(src,p,0);}
vec4 wavyOriginal(ivec2 p){p-=wavyFrom;if(uint(p.x)>=uint(wavyHas.x)||uint(p.y)>=uint(wavyHas.y))return vec4(0.);return texelFetch(wavyOriginalTexture,p,0);}
";

/// wavyFour there: whether all of them are in what there is of the picture is asked once.
/// (A question before every pixel keeps a card from reading the next while the one before
/// is on its way: for an effect that reads many it was a quarter of all it took.) And the
/// lines of wavySample that read its four one by one, to go by that.
const FOUR: &str = "{ a = wavyPixel(p); b = wavyPixel(p + ivec2(1, 0)); c = wavyPixel(p + ivec2(0, 1)); d = wavyPixel(p + ivec2(1, 1)); }";
const CARD_FOUR: &str = "{ ivec2 q = p - wavyFrom; \
if (q.x >= 0 && q.y >= 0 && q.x + 1 < wavyHas.x && q.y + 1 < wavyHas.y) { a = wavyThere(q); b = wavyThere(q + ivec2(1, 0)); c = wavyThere(q + ivec2(0, 1)); d = wavyThere(q + ivec2(1, 1)); } \
else { a = wavyPixel(p); b = wavyPixel(p + ivec2(1, 0)); c = wavyPixel(p + ivec2(0, 1)); d = wavyPixel(p + ivec2(1, 1)); } }";
const SAMPLED: &str = "  vec4 a = wavyPremultiply(wavyPixel(i));
  vec4 b = wavyPremultiply(wavyPixel(i + ivec2(1, 0)));
  vec4 c = wavyPremultiply(wavyPixel(i + ivec2(0, 1)));
  vec4 d = wavyPremultiply(wavyPixel(i + ivec2(1, 1)));
";
const CARD_SAMPLED: &str = "  vec4 a, b, c, d;
  wavyFour(i, a, b, c, d);
  a = wavyPremultiply(a); b = wavyPremultiply(b);
  c = wavyPremultiply(c); d = wavyPremultiply(d);
";

/// (Where a pixel's middle is, told in halves of one: a sum with one half in it a card may
/// take apart and add up in another order, and come to another last digit in a part than in
/// the whole. Half of a whole number is the same however it is worked out.)
const CARD_TAIL: &str = "\nvoid main(){ivec2 p=ivec2(gl_FragCoord.xy)+wavyAt;\nresult=wavyEffect(wavyPixel(p),vec2(p+p+1)*.5,sourceSize);}\n";

/// What an effect that reads its pictures itself reads through on the card:
/// nothing beyond their edges, the nearest pixel inside them, as the
/// processor's shader machine has it.
const CARD_READS: &str = "vec4 wavyFetch(sampler2D s,ivec2 p){p-=wavyFrom;\
return p.x<0||p.y<0||p.x>=wavyHas.x||p.y>=wavyHas.y?vec4(0.):texelFetch(s,p,0);}
vec4 wavyNearest(sampler2D s,vec2 u){return wavyFetch(s,clamp(ivec2(floor(u*sourceSize)),ivec2(0),ivec2(sourceSize)-1));}
#define texelFetch(s,p,l) wavyFetch(s,p)
#define texture(s,u) wavyNearest(s,u)
";

/// And one that asks where on the picture it is.
const CARD_PLACE: &str = "#define wavyFragCoord vec4(vec2(2*(ivec2(gl_FragCoord.xy)+wavyAt)+1)*.5,gl_FragCoord.zw)\n";

/// shader_source for the card, whose textures may be larger than the picture
/// that lies in them (`wavy_gpu`): sizes asked for are the picture's, and what
/// is read beyond it is nothing. Its lines keep the numbers they have in
/// shader_source, for what the card's compiler says of them.
pub fn card_source(body: &str) -> String {
    let (version, head) = WRAPPER_HEAD.split_once('\n').unwrap_or(("", WRAPPER_HEAD));
    let head = head.replace(own_pixels!(), CARD_PIXELS);
    let place = body.contains("gl_FragCoord");
    let mut more = String::new();
    if body.contains("texelFetch") || body.contains("texture(") {
        more += CARD_READS;
    }
    if place {
        more += CARD_PLACE;
    }
    if !more.is_empty() {
        more += &format!("#line {}\n", WRAPPER_HEAD.matches('\n').count() + 1);
    }
    let body = body.replacen(FOUR, CARD_FOUR, 1).replacen(SAMPLED, CARD_SAMPLED, 1);
    let body = if place { body.replace("gl_FragCoord", "wavyFragCoord") } else { body };
    format!("{version}\n#define textureSize(s,l) ivec2(sourceSize)\n#line 2\n{head}{more}{body}{CARD_TAIL}")
}

/// cpuShaderProgram: a shader (the prelude and the body) compiled for the
/// processor, or where and why it cannot be.
pub fn compile_shader(shader: &str) -> Result<Program, String> {
    shader::compile(shader_source(shader).as_bytes(), b"main").map_err(|why| String::from_utf8_lossy(&why).into_owned())
}

/// textExpression: an expression of the parameters, compiled to give one
/// number of `kind` (bool, int, float).
fn expression(parameters: &[Parameter], kind: &str, expression: &str) -> Result<Program, String> {
    let source = format!("{EXPRESSION_HEAD}{}#line 1\n{kind} wavyAnswer() {{ return {kind}({expression}); }}\n", values_prelude(parameters));
    shader::compile(source.as_bytes(), b"wavyAnswer").map_err(|why| String::from_utf8_lossy(&why).into_owned())
}

// ---- Reading one ---------------------------------------------------------------------

/// A gradient's stops as a description gives them: colours evenly spaced
/// ("#000000", "#ffffff"), [place, colour] or [place, colour, halfway], or
/// {"at", "colour", "mid"}; none at all, black to white. None when it is
/// something else.
fn read_gradient(v: Option<&Json>) -> Option<Vec<wavy_sdk::GradientStop>> {
    let Some(v) = v else { return Some(wavy_sdk::PLAIN_GRADIENT.to_vec()) };
    let list = v.as_array()?;
    let n = list.len();
    let mut stops = Vec::new();
    for (k, entry) in list.iter().enumerate() {
        let even = if n > 1 { k as f64 / (n - 1) as f64 } else { 0.0 };
        let (at, colour, mid) = match entry {
            Json::String(_) => (even, read_colour(Some(entry))?, 0.5),
            Json::Array(pair) => (pair.first()?.to_double(even), read_colour(pair.get(1))?, pair.get(2).map_or(0.5, |m| m.to_double(0.5))),
            Json::Object(o) => (
                number(o.get("at"), even),
                read_colour(o.get("colour").or_else(|| o.get("color")))?,
                number(o.get("mid"), 0.5),
            ),
            _ => return None,
        };
        stops.push(wavy_sdk::GradientStop { at: at as f32, rgba: colour, mid: mid as f32 });
    }
    Some(wavy_sdk::gradient_tidied(&stops))
}

/// Whether a shader's body reads no pixel but the one it is given: it names
/// none of the ways to another (wavyPixel, wavyFour, wavySample, wavyOriginal, the
/// textures) nor the rounds.
fn reads_own_pixel_only(body: &str) -> bool {
    const OTHERS: [&str; 11] = ["wavyPixel", "wavyFour", "wavySample", "wavySampleEdge", "wavyOriginal", "texelFetch", "texture", "textureSize", "src", "wavyPass", "wavyPasses"];
    let mut word = String::new();
    for c in body.chars().chain(std::iter::once(' ')) {
        if c.is_ascii_alphanumeric() || c == '_' {
            word.push(c);
        } else if !word.is_empty() {
            if OTHERS.contains(&word.as_str()) {
                return false;
            }
            word.clear();
        }
    }
    true
}

/// Whether a shader's body may lay something out from where the picture it is
/// given begins or how large that is -- it uses the place or the size it is
/// told, `coord` and `size`, whatever it calls them -- and never asks where the
/// layer lies in it (wavyBox). A ramp of `coord.x / size.x` runs from one side
/// to the other of any part of the layer.
pub(crate) fn laid_out_by_the_picture(body: &str) -> bool {
    let words = words_of(body);
    if words.iter().any(|w| w == "wavyBox") {
        return false;
    }
    let mut told = vec!["gl_FragCoord", "sourceSize"];
    // Its own words for them: the last of each of its second and third.
    let mut own = 0;
    if let Some(at) = words.iter().position(|w| w == "wavyEffect") {
        let taken = words[at + 1..].iter().take_while(|w| *w != ")");
        let taken: Vec<&str> = taken.map(String::as_str).filter(|w| *w != "(").collect();
        for one in taken.split(|w| *w == ",").skip(1).filter(|one| one.len() > 1) {
            told.push(one[one.len() - 1]);
            own += 1;
        }
    }
    words.iter().filter(|w| told.contains(&w.as_str())).count() > own
}

/// The names in a shader and the marks between them, one after another, its
/// comments left out.
fn words_of(body: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut word = String::new();
    let mut rest = body.chars().peekable();
    while let Some(c) = rest.next() {
        if c.is_ascii_alphanumeric() || c == '_' {
            word.push(c);
            continue;
        }
        if !word.is_empty() {
            words.push(std::mem::take(&mut word));
        }
        match (c, rest.peek()) {
            ('/', Some('/')) => {
                rest.by_ref().find(|&c| c == '\n');
            }
            ('/', Some('*')) => {
                rest.next();
                let mut before = ' ';
                rest.by_ref().find(|&c| std::mem::replace(&mut before, c) == '*' && c == '/');
            }
            _ if c.is_whitespace() => {}
            _ => words.push(c.to_string()),
        }
    }
    if !word.is_empty() {
        words.push(word);
    }
    words
}

/// QJsonParseError::errorString.
fn json_problem(code: i32) -> &'static str {
    match code {
        json::NO_ERROR => "no error occurred",
        json::UNTERMINATED_OBJECT => "unterminated object",
        json::MISSING_NAME_SEPARATOR => "missing name separator",
        json::UNTERMINATED_ARRAY => "unterminated array",
        json::MISSING_VALUE_SEPARATOR => "missing value separator",
        json::ILLEGAL_VALUE => "illegal value",
        json::TERMINATION_BY_NUMBER => "invalid termination by number",
        json::ILLEGAL_NUMBER => "illegal number",
        json::ILLEGAL_ESCAPE_SEQUENCE => "invalid escape sequence",
        9 => "invalid UTF8 string",
        json::UNTERMINATED_STRING => "unterminated string",
        json::MISSING_OBJECT => "object is missing after a comma",
        json::DEEP_NESTING => "too deeply nested document",
        json::DOCUMENT_TOO_LARGE => "too large document",
        json::GARBAGE_AT_END => "garbage at the end of the document",
        _ => "unknown error",
    }
}

/// `QJsonValue::toString()`.
fn string(v: Option<&Json>) -> String {
    string_or(v, "")
}

/// `QJsonValue::toString(default)`: the text of a string, else the default.
fn string_or(v: Option<&Json>, default: &str) -> String {
    match v {
        Some(Json::String(s)) => s.to_str().into_owned(),
        _ => default.to_string(),
    }
}

/// `QJsonValue::toDouble(default)`.
fn number(v: Option<&Json>, default: f64) -> f64 {
    v.map_or(default, |v| v.to_double(default))
}

/// `QJsonValue::toBool()`.
fn boolean(v: Option<&Json>) -> bool {
    v.is_some_and(|v| v.to_bool(false))
}

/// `QJsonValue::toInt(default)`: a whole number, else the default.
fn whole(v: Option<&Json>, default: i64) -> i64 {
    match v {
        Some(Json::Integer(i)) if i32::try_from(*i).is_ok() => *i,
        Some(Json::Double(d)) if d.fract() == 0.0 && d.abs() <= f64::from(i32::MAX) => *d as i64,
        _ => default,
    }
}

/// readColour: "#rrggbb", "#rrggbbaa", or [r, g, b, a] from 0 to 1.
fn read_colour(v: Option<&Json>) -> Option<[f32; 4]> {
    if let Some(a) = v.and_then(Json::as_array) {
        if a.len() < 3 || a.len() > 4 {
            return None;
        }
        let mut out = [1.0f32; 4];
        for (k, o) in out.iter_mut().enumerate() {
            *o = a.get(k).map_or(1.0, |c| c.to_double(0.0)) as f32;
        }
        return Some(out);
    }
    let t = string(v);
    let t = t.trim();
    if !t.starts_with('#') || (t.len() != 7 && t.len() != 9) {
        return None;
    }
    let mut out = [1.0f32; 4];
    for (k, o) in out.iter_mut().enumerate() {
        if 1 + k * 2 < t.len() {
            *o = f32::from(u8::from_str_radix(t.get(1 + k * 2..3 + k * 2)?, 16).ok()?) / 255.0;
        }
    }
    Some(out)
}

/// `QString::number(x, 'g', 9)`.
fn number_text(x: f64) -> String {
    if x.is_nan() {
        return "nan".into();
    }
    if x.is_infinite() {
        return if x > 0.0 { "inf".into() } else { "-inf".into() };
    }
    if x == 0.0 {
        return "0".into();
    }
    let trim = |s: String| if s.contains('.') { s.trim_end_matches('0').trim_end_matches('.').to_string() } else { s };
    let scientific = format!("{x:.8e}");
    let (mantissa, exponent) = scientific.split_once('e').unwrap_or((&scientific, "0"));
    let e: i32 = exponent.parse().unwrap_or(0);
    if !(-4..9).contains(&e) {
        format!("{}e{}{:02}", trim(mantissa.to_string()), if e < 0 { '-' } else { '+' }, e.abs())
    } else {
        trim(format!("{x:.*}", (8 - e).max(0) as usize))
    }
}

/// A parameter id the shader can name: letters, digits and _.
fn plain(id: &str) -> bool {
    let mut bytes = id.bytes();
    bytes.next().is_some_and(|b| b.is_ascii_alphabetic() || b == b'_') && bytes.all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

/// A string kept where the description can point at it.
fn keep(strings: &mut Vec<CString>, s: &str) -> *const c_char {
    let s = s.split('\0').next().unwrap_or("");
    strings.push(CString::new(s).unwrap_or_default());
    strings.last().map_or(null(), |c| c.as_ptr())
}

/// The keys a description may have.
const KNOWN: [&str; 22] = [
    "id",
    "name",
    "category",
    "parameters",
    "perPixel",
    "movesAlone",
    "wholeLayer",
    "halves",
    "clearBeyond",
    "alongEdges",
    "inert",
    "varies",
    "anySize",
    "reach",
    "reads",
    "readsBeneath",
    "passes",
    "controls",
    "description",
    "author",
    "version",
    "flags",
];

/// readTextEffect: the effect written as text in `bytes` (from `file`), or
/// why it cannot be used.
pub fn read_text_effect(bytes: &[u8], file: &Path) -> Result<PackEffect, String> {
    let all = String::from_utf8_lossy(bytes).into_owned();
    // The description: the leading comment, "Wavy-Flo effect" and then JSON.
    let start = all.len() - all.trim_start().len();
    if !all[start..].starts_with("/*") {
        return Err("it does not start with its description: /* Wavy-Flo effect { ... } */".into());
    }
    let Some(close) = all[start + 2..].find("*/").map(|i| i + start + 2) else {
        return Err("its description is never closed with */".into());
    };
    let raw = &all[start + 2..close];
    let head = raw.trim();
    if !head.starts_with("Wavy-Flo effect") {
        return Err("its first comment does not begin \"Wavy-Flo effect\"".into());
    }
    let head = &head["Wavy-Flo effect".len()..];
    let doc = json::parse(head.as_bytes());
    let root = doc.root();
    if root == json::NONE || doc.kind(root) != json::OBJECT {
        // Where in the file: the JSON starts after "Wavy-Flo effect".
        let (code, offset) = doc.error();
        let lead = raw.len() - raw.trim_start().len();
        let at = (start + 2 + lead + 15 + offset.max(0) as usize).min(all.len());
        let line = all.as_bytes()[..at].iter().filter(|&&b| b == b'\n').count() + 1;
        return Err(format!("its description is not JSON, line {line}: {}", json_problem(code)));
    }
    let o = Object::read(&doc, root);
    for m in o.members() {
        let key = m.key.to_str();
        if !KNOWN.contains(&key.as_ref()) {
            return Err(format!("its description has \"{key}\", which is not a key Wavy-Flo knows"));
        }
    }
    // The body keeps the file's line numbers: the description's lines come
    // back blank, so an error at line 12 of the body is line 12 of the file.
    let body = "\n".repeat(all[..close + 2].matches('\n').count()) + &all[close + 2..];

    let id = string(o.get("id")).trim().to_string();
    if id.is_empty() {
        return Err("its description has no \"id\"".into());
    }
    let flags = o.get("flags").and_then(Json::as_array).unwrap_or(&[]);
    let flag = |key: &str| boolean(o.get(key)) || flags.iter().any(|f| matches!(f, Json::String(s) if s.to_str() == key));
    let name = string_or(o.get("name"), &id);
    let category = string_or(o.get("category"), "Plugins");
    let mut t = TextEffect {
        strings: Vec::new(),
        parameters: Vec::new(),
        help: Vec::new(),
        body: String::new(),
        inert: None,
        varies: None,
        any_size: None,
        reach: None,
        reads: None,
        reads_beneath: None,
        passes: None,
        controls: Vec::new(),
        has_controls: false,
        gradients: Vec::new(),
    };
    let mut api = Effect::new(c"", c"", c"", 4, 0, &[]);
    api.abi_version = 10;
    api.id = keep(&mut t.strings, &id);
    api.name = keep(&mut t.strings, &name);
    api.category = keep(&mut t.strings, &category);
    api.supported_depths = 4;
    // Pixel by pixel as stated -- or, where nothing is said, as found: a
    // shader of one round that reads no pixel but its own is run with the
    // effects beside it a strip at a time, whether its author said so or not.
    let stated = o.get("perPixel").is_some() || flags.iter().any(|f| matches!(f, Json::String(s) if s.to_str() == "perPixel"));
    let per_pixel = if stated { flag("perPixel") } else { o.get("passes").is_none() && !flag("wholeLayer") && reads_own_pixel_only(&body) };
    api.flags = (if per_pixel { WFX_PER_PIXEL } else { 0 })
        | (if flag("movesAlone") { WFX_MOVES_ALONE } else { 0 })
        | (if flag("wholeLayer") { WFX_WHOLE_LAYER } else { 0 })
        | (if flag("halves") { wavy_sdk::WFX_HALVES } else { 0 })
        | (if flag("clearBeyond") { wavy_sdk::WFX_CLEAR_BEYOND } else { 0 })
        | (if flag("alongEdges") { wavy_sdk::WFX_ALONG_EDGES } else { 0 });
    let list = o.get("parameters").and_then(Json::as_array).unwrap_or(&[]);
    if list.len() > 64 {
        return Err("it has more than 64 parameters".into());
    }
    let nothing = Object::new();
    let mut any_help = false;
    for entry in list {
        let p = entry.as_object().unwrap_or(&nothing);
        let kind = string_or(p.get("kind"), "float");
        let code = match kind.as_str() {
            "float" | "angle" => WFX_FLOAT,
            "bool" => WFX_BOOL,
            "choice" => WFX_CHOICE,
            "color" | "colour" => WFX_COLOR,
            "curve" => WFX_CURVE,
            "point" => WFX_POINT,
            "point3d" => WFX_POINT_3D,
            "gradient" => wavy_sdk::WFX_GRADIENT,
            "group" => WFX_GROUP,
            "end" => WFX_GROUP_END,
            _ => return Err(format!("a parameter of a kind Wavy-Flo does not know: {kind}")),
        };
        let mut w = Parameter {
            struct_size: std::mem::size_of::<Parameter>() as u32,
            kind: code,
            id: null(),
            label: null(),
            minimum: 0.0,
            maximum: 0.0,
            initial: 0.0,
            step: 0.0,
            choices: null(),
            unit: null(),
            section: null(),
            flags: 0,
            initial_color: [0.0; 4],
        };
        let pid = string(p.get("id"));
        let what = if pid.is_empty() { format!("a {kind}") } else { pid.clone() };
        if code != WFX_GROUP && code != WFX_GROUP_END {
            if pid.is_empty() {
                return Err(format!("a {kind} parameter without an \"id\""));
            }
            if !plain(&pid) {
                return Err(format!("parameter id \"{pid}\": use letters, digits and _ (it names param_{pid} in the shader)"));
            }
            w.id = keep(&mut t.strings, &pid);
        }
        w.label = keep(&mut t.strings, &string_or(p.get("label"), &pid));
        if p.contains("unit") {
            w.unit = keep(&mut t.strings, &string(p.get("unit")));
        }
        if p.contains("section") {
            w.section = keep(&mut t.strings, &string(p.get("section")));
        }
        w.step = number(p.get("step"), 0.0) as f32;
        if boolean(p.get("still")) {
            w.flags |= WFX_PARAM_STILL;
        }
        if boolean(p.get("collapsed")) {
            w.flags |= WFX_PARAM_COLLAPSED;
        }
        if boolean(p.get("wheel")) {
            w.flags |= WFX_PARAM_WHEEL;
        }
        if kind == "angle" || boolean(p.get("angle")) {
            w.flags |= WFX_PARAM_ANGLE;
        }
        match code {
            WFX_FLOAT => {
                let angle = w.flags & WFX_PARAM_ANGLE != 0;
                w.minimum = number(p.get("min"), if angle { -36000.0 } else { 0.0 }) as f32;
                w.maximum = number(p.get("max"), if angle { 36000.0 } else { 100.0 }) as f32;
                w.initial = number(p.get("default"), f64::from(if w.minimum > 0.0 { w.minimum } else { 0f32.min(w.maximum) })) as f32;
                // A step to suit the range when none is given: whole numbers
                // across a hundred or more, tenths below that, hundredths
                // below one -- not three decimals on "24 px".
                if !p.contains("step") {
                    let range = w.maximum - w.minimum;
                    w.step = if angle {
                        0.1
                    } else if range >= 100.0 {
                        1.0
                    } else if range >= 1.0 {
                        0.1
                    } else {
                        0.01
                    };
                }
            }
            WFX_BOOL => {
                w.maximum = 1.0;
                let d = p.get("default");
                w.initial = if boolean(d) || number(d, 0.0) > 0.5 { 1.0 } else { 0.0 };
            }
            WFX_CHOICE => {
                let choices: Vec<String> = p.get("choices").and_then(Json::as_array).unwrap_or(&[]).iter().map(|c| string(Some(c))).collect();
                if choices.is_empty() {
                    return Err(format!("choice {what} has no \"choices\""));
                }
                w.choices = keep(&mut t.strings, &choices.join("\n"));
                w.maximum = (choices.len() - 1) as f32;
                w.initial = whole(p.get("default"), 0).clamp(0, choices.len() as i64 - 1) as f32;
            }
            WFX_COLOR => {
                w.maximum = 1.0;
                w.initial_color = [1.0; 4];
                if p.contains("default") {
                    match read_colour(p.get("default")) {
                        Some(c) => w.initial_color = c,
                        None => return Err(format!("colour {what}: its default is not \"#rrggbb\", \"#rrggbbaa\" or [r, g, b, a]")),
                    }
                }
            }
            wavy_sdk::WFX_GRADIENT => {
                let stops = read_gradient(p.get("default")).ok_or_else(|| format!("gradient {what}: its default is not a list of colours, of [place, colour] or of {{\"at\", \"colour\"}}"))?;
                t.gradients.push((t.parameters.len(), stops));
            }
            WFX_POINT | WFX_POINT_3D => {
                let d = p.get("default").and_then(Json::as_array).unwrap_or(&[]);
                for k in 0..(if code == WFX_POINT { 2 } else { 3 }) {
                    w.initial_color[k] = d.get(k).map_or(0.0, |v| v.to_double(0.0)) as f32;
                }
                w.minimum = number(p.get("min"), -1e6) as f32;
                w.maximum = number(p.get("max"), 1e6) as f32;
            }
            _ => {}
        }
        t.parameters.push(w);
        let help = string(p.get("help"));
        any_help |= !help.is_empty();
        let kept = if help.is_empty() { null() } else { keep(&mut t.strings, &help) };
        t.help.push(kept);
    }
    api.parameter_count = t.parameters.len() as i32;
    api.parameters = t.parameters.as_ptr();
    api.shader = keep(&mut t.strings, &body);
    if any_help {
        api.help = t.help.as_ptr();
    }
    if let Some(why) = validate(&api) {
        return Err(why);
    }
    let mut offsets = Vec::new();
    let mut value_count = 0;
    for p in &t.parameters {
        offsets.push(value_count);
        value_count += parameter_floats(p);
    }
    let shader = shader_prelude(&t.parameters) + &body;
    let program = compile_shader(&shader).map_err(|why| format!("its shader does not compile: {why}"))?;

    // What it says about its values, as expressions of them.
    for (key, kind) in [("inert", "bool"), ("varies", "bool"), ("anySize", "int"), ("reach", "float"), ("reads", "float"), ("readsBeneath", "float"), ("passes", "int")] {
        let v = match o.get(key) {
            None | Some(Json::Null) => continue,
            Some(v) => v,
        };
        let text = match v {
            Json::String(s) => s.to_str().into_owned(),
            Json::Bool(b) if kind == "int" => (if *b { "1" } else { "0" }).to_string(),
            Json::Bool(b) => (if *b { "true" } else { "false" }).to_string(),
            other => number_text(other.to_double(0.0)),
        };
        let made = expression(&t.parameters, kind, &text).map_err(|why| format!("its \"{key}\" does not compile: {why}"))?;
        match key {
            "inert" => t.inert = Some(made),
            "varies" => t.varies = Some(made),
            "anySize" => t.any_size = Some(made),
            "reach" => t.reach = Some(made),
            "reads" => t.reads = Some(made),
            "readsBeneath" => t.reads_beneath = Some(made),
            _ => t.passes = Some(made),
        }
    }
    t.controls = (0..t.parameters.len()).map(|_| None).collect();
    if let Some(controls) = o.get("controls").and_then(Json::as_object) {
        for m in controls.members() {
            let key = m.key.to_str();
            let index = t.parameters.iter().rposition(|p| !p.id.is_null() && text(p.id) == key);
            let Some(index) = index else {
                return Err(format!("\"controls\" names {key}, which is no parameter of it"));
            };
            let made = expression(&t.parameters, "int", &string(Some(&m.value))).map_err(|why| format!("its control rule for {key} does not compile: {why}"))?;
            t.controls[index] = Some(made);
        }
        t.has_controls = !controls.is_empty();
    }
    let by_the_picture = laid_out_by_the_picture(&body);
    t.body = body;
    let shader: Arc<str> = shader.into();
    Ok(PackEffect {
        api,
        id,
        name,
        category,
        file: file.to_path_buf(),
        offsets,
        value_count,
        data_ids: Vec::new(),
        card: Some(Arc::new(crate::card::OnCard::new(shader.clone()))),
        shader,
        program: Some(Arc::new(program)),
        text: Some(Arc::new(t)),
        revision: 0,
        legacy: None,
        by_the_picture,
        serial: crate::packs::Serial::default(),
        own: None,
        next: Default::default(),
    })
}

// ---- Running one -------------------------------------------------------------------

/// Rows run where they are asked for: a strip already on a worker of its own.
unsafe extern "C" fn rows_here(_host: *mut c_void, count: i32, rows: RowsFn, job: *mut c_void) {
    if count > 0 {
        // SAFETY: the job's own rows, as the caller asked.
        unsafe { rows(job, 0, count) };
    }
}

/// The rows of a run on the worker running it.
pub fn here() -> Parallel {
    Parallel { run: rows_here, host: std::ptr::null_mut() }
}

/// A shader's rounds over a picture of straight float pixels (four floats a
/// pixel, `width` by `height`, placed at `origin` in a raster of `raster`
/// pixels): each round reads the one before, wavyOriginal() the picture as it
/// came (cpuRunPasses, runShaderStrip). The last round's pixels; none when
/// the program cannot run.
#[allow(clippy::too_many_arguments)]
pub fn run_rounds(program: &Program, pixels: &[f32], width: i32, height: i32, inputs: &Inputs, rounds: i32, origin: (i32, i32), raster: (i32, i32), parallel: Parallel) -> Option<Vec<f32>> {
    run_rounds_in(program, pixels, width, height, inputs, rounds, origin, raster, None, parallel)
}

/// The same where `parts` tells the squares of the picture it is given that hold anything,
/// and those of what it makes that are looked at: no more is made than these of the last
/// round, and those of the ones before it, which it reads as far off as all of them do.
#[allow(clippy::too_many_arguments)]
pub(crate) fn run_rounds_in(program: &Program, pixels: &[f32], width: i32, height: i32, inputs: &Inputs, rounds: i32, origin: (i32, i32), raster: (i32, i32), parts: Option<(Squares, Squares)>, parallel: Parallel) -> Option<Vec<f32>> {
    let count = width.max(0) as usize * height.max(0) as usize * 4;
    if pixels.len() < count || rounds < 1 {
        return None;
    }
    let stride = i64::from(width.max(0)) * 4;
    let mut last: Option<Vec<f32>> = None;
    // (Not cleared: a round writes every pixel of its target that is looked at.)
    let mut spare = crate::pixels::as_left(count);
    for round in 0..rounds {
        let asked = parts.map(|(given, wanted)| if round + 1 == rounds { wanted } else { given });
        let mut at = *inputs;
        at.pass = round;
        at.passes = rounds;
        let ran = {
            let source = last.as_deref().unwrap_or(pixels);
            let pictures = Pictures {
                source: source.as_ptr(),
                source_stride: stride,
                width,
                height,
                original: pixels.as_ptr(),
                original_stride: stride,
                original_width: width,
                original_height: height,
                target: spare.as_mut_ptr(),
                target_stride: stride,
            };
            // SAFETY: every picture is width x height at that stride, alive
            // for the run, and the target is neither of the others.
            unsafe { shader::run_where(program, &pictures, &at, origin, raster, asked, parallel) }
        };
        if !ran {
            return None;
        }
        let done = std::mem::take(&mut spare);
        spare = last.replace(done).unwrap_or_else(|| crate::pixels::as_left(if round + 1 < rounds { count } else { 0 }));
    }
    last
}

// ---- --check-effect ----------------------------------------------------------------

/// QColor::fromHsvF's red, green and blue.
fn hsv(h: f64, s: f64, v: f64) -> [f64; 3] {
    let h = h.rem_euclid(1.0) * 6.0;
    let i = h.floor();
    let f = h - i;
    let (p, q, t) = (v * (1.0 - s), v * (1.0 - s * f), v * (1.0 - s * (1.0 - f)));
    match i as i32 % 6 {
        0 => [v, t, p],
        1 => [q, v, p],
        2 => [p, v, t],
        3 => [p, q, v],
        4 => [t, p, v],
        _ => [v, p, q],
    }
}

/// checkPicture: a picture with something in it for every kind of effect --
/// colour across, light down, hard edges, a soft shape, and a clear border
/// with half-clear pixels inside it. Straight float RGBA.
pub fn check_picture(width: usize, height: usize) -> Vec<f32> {
    let (w, h) = (width as f64, height as f64);
    let mut out = vec![0f32; width * height * 4];
    for y in 0..height {
        for x in 0..width {
            let hue = hsv(x as f64 / w, 0.8, 1.0);
            let light = 0.15 + 0.85 * (1.0 - y as f64 / h);
            let checker = ((x * 16 / width) + (y * 9 / height)) % 2 == 1;
            let round = (x as f64 / w - 0.62).hypot((y as f64 / h - 0.45) * h / w);
            let spot = ((0.18 - round) / 0.03).clamp(0.0, 1.0);
            let border = (x as f64) < w * 0.04 || x as f64 >= w * 0.96 || (y as f64) < h * 0.05 || y as f64 >= h * 0.95;
            let p = &mut out[(y * width + x) * 4..(y * width + x) * 4 + 4];
            for k in 0..3 {
                let c = hue[k] * light * if checker { 1.0 } else { 0.7 };
                p[k] = (c * (1.0 - spot) + spot) as f32;
            }
            p[3] = if border {
                0.0
            } else if y as f64 > h * 0.8 {
                0.5
            } else {
                1.0
            };
        }
    }
    out
}

/// `QString::number(x, 'g', precision)`.
fn number_g(x: f64, precision: usize) -> String {
    if !x.is_finite() || x == 0.0 {
        return number_text(x);
    }
    let precision = precision.max(1);
    let trim = |s: String| if s.contains('.') { s.trim_end_matches('0').trim_end_matches('.').to_string() } else { s };
    let scientific = format!("{x:.*e}", precision - 1);
    let (mantissa, exponent) = scientific.split_once('e').unwrap_or((&scientific, "0"));
    let e: i32 = exponent.parse().unwrap_or(0);
    if e < -4 || e >= precision as i32 {
        format!("{}e{}{:02}", trim(mantissa.to_string()), if e < 0 { '-' } else { '+' }, e.abs())
    } else {
        trim(format!("{x:.*}", (precision as i32 - 1 - e).max(0) as usize))
    }
}

/// checkEffectCommand (`--check-effect <file>`): an effect file checked as
/// its author would before handing it out -- read, its shader compiled, run
/// on the processor at its defaults and with every slider at either end,
/// timed on a 1920x1080 frame -- and the report written beside it
/// (`<file>.check.txt`, each effect's picture at its defaults as
/// `<name>.<id>.check.png`). The report, and whether everything holds. (The
/// graphics card's half of the check comes with the card's host.)
pub fn check_effect(path: &Path) -> (String, bool) {
    use crate::packs::{self, When};
    use crate::pixels::{Format, Image, Store};
    let mut out: Vec<String> = Vec::new();
    let ok = std::cell::Cell::new(true);
    let bad = |out: &mut Vec<String>, line: String| {
        out.push(format!("  PROBLEM: {line}"));
        ok.set(false);
    };
    let absolute = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    out.push(format!("Wavy-Flo effect check: {}", absolute.display()));
    let mut effects: Vec<Arc<PackEffect>> = Vec::new();
    let written = absolute.extension().is_some_and(|x| x.eq_ignore_ascii_case("wfxs"));
    if !absolute.is_file() {
        bad(&mut out, "there is no such file".into());
    } else if written {
        match std::fs::read(&absolute) {
            Ok(bytes) => match read_text_effect(&bytes, &crate::packs::full_name(&absolute)) {
                Ok(e) => effects.push(Arc::new(e)),
                Err(problem) => bad(&mut out, format!("not loaded: {problem}")),
            },
            Err(_) => bad(&mut out, "not loaded: it cannot be read".into()),
        }
    } else {
        match packs::library_effects(&crate::packs::full_name(&absolute)) {
            Err(packs::Library::NotLoaded) => bad(&mut out, "not loaded: it cannot be loaded".into()),
            Err(packs::Library::NoPack) => bad(&mut out, "not a pack: it exports no wfxEffectCount and wfxEffectAt".into()),
            Ok(made) => {
                for (i, e) in made.into_iter().enumerate() {
                    match e {
                        Ok(e) => effects.push(Arc::new(e)),
                        Err(problem) => bad(&mut out, format!("effect {i} not loaded: {problem}")),
                    }
                }
            }
        }
    }
    let (sw, sh, lw, lh) = (480usize, 270usize, 1920usize, 1080usize);
    let small = check_picture(sw, sh);
    let large = check_picture(lw, lh);
    let inside = |w: usize, h: usize| crate::raster::Rect::new(w as f64 * 0.04, h as f64 * 0.05, w as f64 * 0.92, h as f64 * 0.9);
    let context_at = |w: usize, h: usize| {
        let mut c = packs::context_for(32, inside(w, h), 1.0, 1.0, 30.0, None);
        c.raster_width = w as i32;
        c.raster_height = h as i32;
        c
    };
    for e in &effects {
        let api = &e.api;
        out.push(String::new());
        out.push(format!("== {} (id \"{}\", {})", e.name, e.id, e.category));
        let mut flags = Vec::new();
        if api.flags & wavy_sdk::WFX_PER_PIXEL != 0 {
            flags.push("per pixel");
        }
        if api.flags & WFX_MOVES_ALONE != 0 {
            flags.push("moves with time");
        }
        if api.flags & WFX_WHOLE_LAYER != 0 {
            flags.push("whole layer");
        }
        if api.flags & wavy_sdk::WFX_PREMULTIPLIED != 0 {
            flags.push("premultiplied process()");
        }
        out.push(format!(
            "  {} parameter(s), {} value(s){}; {}",
            api.parameter_count,
            e.value_count,
            if flags.is_empty() { String::new() } else { format!("; {}", flags.join(", ")) },
            if api.process.is_some() { "has process()" } else { "a shader and nothing else: the host runs it everywhere" }
        ));
        // How the viewer keeps its pictures, and what a drag costs with it; what it
        // draws of a layer that is cut to what the frame shows; what it does on an
        // Effect Layer that covers a part of that; the shadow it throws in 3D; where all
        // lies that it leaves; and what it makes where it is asked for a part of it alone,
        // by its process() and on the card.
        let found = [Some(crate::viewercheck::in_the_viewer(e)), Some(crate::cutcheck::on_a_large_layer(e)), crate::cutcheck::on_an_effect_layer(e), crate::cutcheck::told_by_itself(e), crate::cutcheck::told_where(e), crate::cutcheck::told_drawn(e), crate::cutcheck::made_in_parts(e), crate::cutcheck::drawn_in_part(e)];
        let (problems, notes): (Vec<_>, Vec<_>) = found.into_iter().flatten().map(|found| (found.problems, found.note)).unzip();
        for problem in problems.into_iter().flatten() {
            bad(&mut out, problem);
        }
        out.extend(notes.into_iter().map(|note| format!("  {note}")));
        if e.shader.is_empty() {
            out.push("  no shader: it runs on the processor only, through process(), and keeps a layer's chain off the card".into());
            continue;
        }
        let program = compile_shader(&e.shader);
        match &program {
            Ok(p) => out.push(format!("  processor: compiles ({} instructions)", p.instructions)),
            Err(why) => bad(&mut out, format!("processor: does not compile: {why}")),
        }
        // The card compiles the very same text, where there is one.
        let source = wavy_gpu::Shader::new(card_source(&e.shader));
        let card = wavy_gpu::card().filter(|c| match c.problem(&source) {
            None => {
                out.push("  card: compiles".into());
                true
            }
            Some(why) => {
                bad(&mut out, format!("card: does not compile: {}", why.lines().next().unwrap_or("")));
                false
            }
        });
        if wavy_gpu::card().is_none() {
            out.push(format!("  card: no usable graphics card ({}) (not checked)", wavy_gpu::why_not()));
        }
        let Ok(program) = program else { continue };
        let uniforms_of = |i: &Inputs, values: &[f32]| wavy_gpu::Uniforms { values: values.to_vec(), depth: i.depth, seconds: i.seconds, frame: i.frame, scale: i.scale, box_: i.box_ };
        // Its defaults, and every slider at either end of its range.
        let mut cases: Vec<(&str, wavy_core::project::Layer)> = vec![("defaults", wavy_core::project::Layer::default())];
        for high in [false, true] {
            let mut l = wavy_core::project::Layer::default();
            let mut settings = Object::new();
            for p in packs::parameters(api) {
                if p.kind == WFX_FLOAT && !p.id.is_null() {
                    settings.insert(&text(p.id), Json::Double(f64::from(if high { p.maximum } else { p.minimum })));
                }
            }
            l.surface_effects.insert(&e.id, Json::Object(settings));
            cases.push((if high { "every slider at its maximum" } else { "every slider at its minimum" }, l));
        }
        let values_of = |l: wavy_core::project::Layer| {
            let mut scene = wavy_core::project::Scene::default();
            scene.layers.push(Arc::new(l));
            let frames = wavy_core::project::frame::Frames::new(&scene);
            packs::values(&scene.layers[0], e, &frames, 0, 30.0)
        };
        let rounds_at = |values: &[f32], w: usize, h: usize| if values.len() > 256 { 0 } else { packs::shader_rounds(e, values, &context_at(w, h)) };
        let inputs_at = |values: &[f32], w: usize, h: usize| {
            let c = context_at(w, h);
            Inputs {
                values: values.as_ptr(),
                value_count: values.len() as i32,
                seconds: c.seconds as f32,
                frame: c.frame as f32,
                scale: c.scale as f32,
                box_: [c.box_x as f32, c.box_y as f32, c.box_width as f32, c.box_height as f32],
                depth: 32,
                pass: 0,
                passes: 1,
                raster_width: w as i32,
                raster_height: h as i32,
            }
        };
        for (label, layer) in cases {
            let values = values_of(layer);
            if packs::inert(e, &values) {
                out.push(format!("  {label}: inert (the host skips it)"));
                continue;
            }
            let rounds = rounds_at(&values, sw, sh);
            if rounds < 1 {
                out.push(format!("  {label}: left to process() at these values"));
                continue;
            }
            let inputs = inputs_at(&values, sw, sh);
            let Some(processor) = run_rounds(&program, &small, sw as i32, sh as i32, &inputs, rounds, (0, 0), (sw as i32, sh as i32), crate::effects::rows()) else {
                bad(&mut out, format!("{label}: the processor could not run it"));
                continue;
            };
            let mut line = format!("  {label}: ");
            match card {
                Some(c) => match c.run(source.text(), &small, sw as i32, sh as i32, &uniforms_of(&inputs, &values), rounds) {
                    Err(_) => line += "the card could not run it; ",
                    Ok(gpu) => {
                        // Compared as seen: premultiplied, so colour under
                        // clear pixels does not count.
                        let (mut most, mut total) = (0f64, 0f64);
                        for (a, b) in processor.chunks_exact(4).zip(gpu.chunks_exact(4)) {
                            for k in 0..4 {
                                let (x, y) = if k == 3 { (a[3], b[3]) } else { (a[k] * a[3], b[k] * b[3]) };
                                let d = (f64::from(x) - f64::from(y)).abs();
                                most = most.max(d);
                                total += d;
                            }
                        }
                        let mean = total / (processor.len().max(1) as f64);
                        let same = most < 2e-3 || (mean < 2e-4 && most < 0.05);
                        line += &format!(
                            "card and processor {} (largest difference {}, mean {})",
                            if same { "draw the same picture" } else { "DIFFER" },
                            number_g(most, 3),
                            number_g(mean, 3)
                        );
                        if !same {
                            ok.set(false);
                            line += " -- see PLUGINS.md, \"The same picture everywhere\"";
                        }
                    }
                },
                None => line += "drawn on the processor",
            }
            out.push(line);
        }
        // Timed where it matters: a full HD frame.
        let values = values_of(wavy_core::project::Layer::default());
        let time = |run: &mut dyn FnMut()| {
            run(); // once to warm up
            let clock = std::time::Instant::now();
            let mut runs = 0u32;
            loop {
                run();
                runs += 1;
                if clock.elapsed().as_millis() >= 600 || runs >= 20 {
                    break;
                }
            }
            clock.elapsed().as_secs_f64() * 1000.0 / f64::from(runs)
        };
        let mut timings = Vec::new();
        let rounds = rounds_at(&values, lw, lh);
        if rounds >= 1 {
            let inputs = inputs_at(&values, lw, lh);
            let ms = time(&mut || {
                let _ = run_rounds(&program, &large, lw as i32, lh as i32, &inputs, rounds, (0, 0), (lw as i32, lh as i32), crate::effects::rows());
            });
            timings.push(format!("processor {ms:.1} ms"));
            if let Some(c) = card {
                let uniforms = uniforms_of(&inputs, &values);
                let ms = time(&mut || {
                    let _ = c.run(source.text(), &large, lw as i32, lh as i32, &uniforms, rounds);
                });
                timings.push(format!("card {ms:.1} ms (the picture there and back included)"));
            }
        }
        if api.process.is_some() {
            let when = When { b: inside(lw, lh), scale: 1.0, seconds: 1.0, frame: 30.0 };
            let plain = wavy_core::project::Layer::default();
            let ms = time(&mut || {
                let mut copy = Image { width: lw as i32, height: lh as i32, format: Format::F32, store: Store::Floats(large.clone()) };
                packs::run_in_place(&mut copy, &plain, e, &values, when);
            });
            timings.push(format!("its process() {ms:.1} ms"));
        }
        out.push(format!("  1920x1080 at its defaults: {}", timings.join(", ")));
        // What it says about its values at its defaults.
        let mut answers = Vec::new();
        let reach = match &e.text {
            Some(t) => t.reach(&values, 1.0),
            // SAFETY: the effect's own function, its values.
            None => api.reach.map(|f| unsafe { f(values.as_ptr(), values.len() as i32, 1.0) }),
        };
        if let Some(r) = reach {
            answers.push(format!("reach {} px", number_g(r, 4)));
        }
        let says_varies = e.text.as_ref().map_or(api.varies.is_some(), |t| t.varies(&values).is_some());
        if says_varies {
            let moves = match &e.text {
                Some(t) => t.varies(&values).unwrap_or(true),
                // SAFETY: as above.
                None => api.varies.is_some_and(|f| unsafe { f(values.as_ptr(), values.len() as i32) } != 0),
            };
            answers.push(format!("moves with time: {}", if moves { "yes" } else { "no" }));
        }
        let says_passes = e.text.as_ref().map_or(api.shader_passes.is_some(), |t| t.passes.is_some());
        if says_passes {
            let mut c = packs::context_for(32, crate::raster::Rect::NULL, 1.0, 0.0, 0.0, None);
            c.raster_width = lw as i32;
            c.raster_height = lh as i32;
            answers.push(format!("{} pass(es)", packs::shader_rounds(e, &values, &c)));
        }
        if !answers.is_empty() {
            out.push(format!("  at its defaults: {}", answers.join(", ")));
        }
        // A picture of it, to look at.
        let rounds = rounds_at(&values, sw, sh);
        let inputs = inputs_at(&values, sw, sh);
        let shown = if rounds >= 1 { run_rounds(&program, &small, sw as i32, sh as i32, &inputs, rounds, (0, 0), (sw as i32, sh as i32), crate::effects::rows()) } else { None };
        if let Some(shown) = shown {
            let name: String = e.id.chars().map(|c| if c.is_alphanumeric() { c } else { '-' }).collect();
            let stem = absolute.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
            let picture = absolute.with_file_name(format!("{stem}.{name}.check.png"));
            let bytes: Vec<u8> = shown.iter().map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8).collect();
            if image::save_buffer(&picture, &bytes, sw as u32, sh as u32, image::ExtendedColorType::Rgba8).is_ok() {
                out.push(format!("  its picture at its defaults: {}", picture.display()));
            }
        }
    }
    out.push(String::new());
    out.push(if ok.get() { "Everything holds.".into() } else { "Something needs looking at: see PROBLEM and DIFFER above.".into() });
    let report = out.join("\n") + "\n";
    let name = absolute.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let _ = std::fs::write(absolute.with_file_name(format!("{name}.check.txt")), report.as_bytes());
    (report, ok.get())
}

#[cfg(test)]
mod tests {
    use super::*;

    const SMALL: &str = r##"/* Wavy-Flo effect
{
  "id": "Lift",
  "parameters": [
    {"id": "amount", "label": "Amount", "min": 0, "max": 100, "default": 50},
    {"id": "tint", "kind": "colour", "default": "#ff8000"},
    {"id": "shape", "kind": "choice", "choices": ["A", "B", "C"], "default": 2},
    {"id": "gone", "kind": "bool"}
  ],
  "inert": "param_amount <= 0.0",
  "reach": 4.5,
  "controls": {"tint": "param_gone ? WAVY_HIDDEN : WAVY_SHOWN"}
}
*/
vec4 wavyEffect(vec4 colour, vec2 coord, vec2 size) {
  return vec4(colour.rgb + param_amount / 100.0, colour.a);
}
"##;

    /// A shader that goes by the picture it is given, and not by where the layer
    /// lies in it, is told by its words: the place and the size it is handed,
    /// whatever it calls them, and not where they stand in a comment.
    #[test]
    fn what_is_laid_out_from_the_picture_is_told() {
        let by = |words: &str, body: &str| laid_out_by_the_picture(&format!("float half(float v) {{ return v / 2.0; }}\nvec4 wavyEffect({words}) {{ {body} }}"));
        const USUAL: &str = "vec4 colour, vec2 coord, vec2 size";
        assert!(by(USUAL, "return vec4(coord.x / size.x);"));
        assert!(by(USUAL, "return colour * half(size.y);"));
        assert!(by("vec4 c, vec2 at, vec2 room", "return c * at.x;"));
        assert!(by("vec4, vec2, vec2", "return vec4(gl_FragCoord.x / sourceSize.x);"));
        assert!(!by(USUAL, "return vec4((coord.x - wavyBox.x) / wavyBox.z);"));
        assert!(!by(USUAL, "return colour.bgra; // not by coord\n"));
        assert!(!by(USUAL, "/* coord / size */ vec2 coords = colour.rg; return coords.xyxy;"));
        assert!(!by("vec4, vec2, vec2", "return vec4(1.0);"));
    }

    /// A description read as Qt reads it: defaults, kinds, the expressions;
    /// and the shader run, line numbers kept.
    #[test]
    fn a_text_effect_read_and_run() {
        let e = read_text_effect(SMALL.as_bytes(), Path::new("lift.wfxs")).expect("it reads");
        assert_eq!((e.id.as_str(), e.name.as_str(), e.category.as_str()), ("Lift", "Lift", "Plugins"));
        assert_eq!(e.value_count, 1 + 4 + 1 + 1);
        let p = crate::packs::parameters(&e.api);
        assert_eq!((p[0].initial, p[0].step), (50.0, 1.0));
        assert_eq!(p[1].initial_color, [1.0, 128.0 / 255.0, 0.0, 1.0]);
        assert_eq!((p[2].initial, p[2].maximum, text(p[2].choices).as_str()), (2.0, 2.0, "A\nB\nC"));
        let t = e.text.as_ref().unwrap();
        let mut values = vec![50.0, 1.0, 0.5, 0.0, 1.0, 2.0, 0.0];
        assert_eq!(t.inert(&values), Some(false));
        assert_eq!(t.reach(&values, 1.0), Some(4.5));
        assert_eq!(t.control_state(&values, 1), Some(0));
        values[6] = 1.0;
        assert_eq!(t.control_state(&values, 1), Some(2));
        values[0] = 0.0;
        assert_eq!(t.inert(&values), Some(true));
        // The description's 13 lines and the rest of its last come back blank.
        assert!(t.body.starts_with(&format!("{}vec4 wavyEffect", "\n".repeat(14))));
        // Run: every pixel lifted by half.
        let pixels = vec![0.25f32, 0.5, 0.0, 1.0, 0.0, 0.0, 0.0, 0.5];
        let held = [50.0f32, 1.0, 0.5, 0.0, 1.0, 2.0, 0.0];
        let inputs = Inputs { values: held.as_ptr(), value_count: 7, seconds: 0.0, frame: 0.0, scale: 1.0, box_: [0.0; 4], depth: 32, pass: 0, passes: 1, raster_width: 2, raster_height: 1 };
        let out = run_rounds(e.program.as_ref().unwrap(), &pixels, 2, 1, &inputs, 1, (0, 0), (2, 1), here()).expect("it runs");
        assert_eq!(out, vec![0.75, 1.0, 0.5, 1.0, 0.5, 0.5, 0.5, 0.5]);
        // Problems said as Qt says them, at the file's own lines.
        let broken = SMALL.replace("\"reach\": 4.5,", "\"reach\": 4.5,,");
        let why = read_text_effect(broken.as_bytes(), Path::new("x")).err().unwrap();
        assert!(why.starts_with("its description is not JSON, line 11: "), "{why}");
        let wrong = SMALL.replace("colour.a);", "colour.a)");
        let why = read_text_effect(wrong.as_bytes(), Path::new("x")).err().unwrap();
        assert!(why.starts_with("its shader does not compile: line 1"), "{why}");
        let unknown = SMALL.replace("\"id\": \"Lift\",", "\"id\": \"Lift\", \"colour\": 1,");
        assert_eq!(read_text_effect(unknown.as_bytes(), Path::new("x")).err().unwrap(), "its description has \"colour\", which is not a key Wavy-Flo knows");
        assert_eq!(number_text(2.0), "2");
        assert_eq!(number_text(0.1), "0.1");
        assert_eq!(number_text(1e10), "1e+10");
    }

    /// An effect's values at rest: every parameter at its default.
    fn defaults(e: &PackEffect) -> Vec<f32> {
        crate::packs::default_values(e)
    }

    /// The effects written as text that come with Wavy-Flo, read from its
    /// effects folder and run: Duotone pixel by pixel, a strip at a time and
    /// over the whole picture alike; Soft Bloom in its two rounds, the glow
    /// reaching past the shape it comes from.
    #[test]
    fn the_shipped_text_effects_run() {
        use crate::packs::{run_in_place, run_per_pixel, Packs, When};
        use crate::pixels::{Format, Image, Store};
        let folder = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../resources/shipped/effects");
        let mut packs = Packs::default();
        packs.load_text(&folder, false);
        assert!(packs.text_problems.is_empty(), "{:?}", packs.text_problems);
        let l = wavy_core::project::Layer::default();
        let when = When { b: crate::raster::Rect::new(0.0, 0.0, 64.0, 64.0), scale: 1.0, seconds: 0.0, frame: 0.0 };

        let duotone = packs.effect("Duotone").expect("Duotone");
        assert!(crate::packs::per_pixel(duotone));
        let values = defaults(duotone);
        assert_eq!(values.len(), 4 + 4 + 5 + 1);
        let picture = || Image { width: 2, height: 1, format: Format::F32, store: Store::Floats(vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0, 1.0]) };
        let dark = [27.0 / 255.0, 20.0 / 255.0, 70.0 / 255.0];
        let light = [1.0, 196.0 / 255.0, 107.0 / 255.0];
        let near = |a: &[f32], b: &[f32]| a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-5);
        let mut strips = picture();
        assert!(run_per_pixel(&mut strips, Format::F32, &[(duotone, values.clone())], &l, when));
        let mut whole = picture();
        run_in_place(&mut whole, &l, duotone, &values, when);
        for out in [&strips, &whole] {
            let f = out.floats();
            assert!(near(&f[..3], &dark) && near(&f[4..7], &light) && f[3] == 1.0 && f[7] == 1.0, "{f:?}");
        }
        let mut none = values.clone();
        none[13] = 0.0;
        assert!(crate::packs::inert(duotone, &none) && !crate::packs::inert(duotone, &values));

        let bloom = packs.effect("Soft Bloom").expect("Soft Bloom");
        assert!(!crate::packs::per_pixel(bloom));
        let values = defaults(bloom);
        let context = crate::packs::context_for(32, when.b, 1.0, 0.0, 0.0, None);
        assert_eq!(crate::packs::shader_rounds(bloom, &values, &context), 2);
        assert_eq!(bloom.text.as_ref().unwrap().reach(&values, 1.0), Some(18.0));
        // A white square of 8 in the middle of a clear 64.
        let mut floats = vec![0f32; 64 * 64 * 4];
        for y in 28..36 {
            for x in 28..36 {
                floats[(y * 64 + x) * 4..(y * 64 + x) * 4 + 4].copy_from_slice(&[1.0; 4]);
            }
        }
        let mut image = Image { width: 64, height: 64, format: Format::F32, store: Store::Floats(floats) };
        run_in_place(&mut image, &l, bloom, &values, when);
        assert_eq!(image.format, Format::F32);
        let at = |x: usize, y: usize| image.floats()[(y * 64 + x) * 4..(y * 64 + x) * 4 + 4].to_vec();
        assert!(near(&at(32, 32), &[1.0, 1.0, 1.0, 1.0]), "{:?}", at(32, 32));
        let glow = at(32, 40);
        assert!(glow[3] > 0.05 && glow[3] < 1.0, "{glow:?}");
        assert!(at(32, 60)[3] < glow[3] && at(0, 0)[3] < 1e-3, "{:?}", at(32, 60));
        // Its control rule: the tint is of no use with no intensity.
        assert_eq!(crate::packs::control_state(bloom, &values, 3), 0);
        let mut off = values.clone();
        off[2] = 0.0;
        assert_eq!(crate::packs::control_state(bloom, &off, 3), wavy_sdk::WFX_CONTROL_DIMMED);
        assert_eq!(crate::packs::help(bloom, 0), "How bright a part must be to glow.");
        assert_eq!(crate::packs::help(bloom, 2), "");
    }
}

#[cfg(test)]
mod helper_tests {
    use super::*;

    /// Each helper called, its answers laid out pixel by pixel.
    const HELPERS: &str = r##"/* Wavy-Flo effect
{"id": "Helpers", "parameters": []}
*/
vec4 wavyEffect(vec4 colour, vec2 coord, vec2 size) {
  int x = int(coord.x);
  if (x == 0) {
    return vec4(wavyNoise3(vec3(1.3, 2.7, 0.4), 5.0, 3, 4), wavyNoise3(vec3(1.3, 2.7, 4.4), 5.0, 3, 4),
                wavyNoise3(vec3(1.3, 2.7, 0.4), 5.0, 1, 4), wavyNoise3(vec3(1.3, 2.7, 4.4), 5.0, 1, 4)) * 0.5 + 0.5;
  }
  if (x == 1) {
    return vec4(wavyFractal(vec3(0.3, 0.9, 1.25), 2.0, 3, 1, 6.0, 0.7, 0.56, 0.0, vec2(0.0), 3),
                wavyFractal(vec3(0.3, 0.9, 4.25), 2.0, 3, 1, 6.0, 0.7, 0.56, 0.0, vec2(0.0), 3),
                wavyFractal(vec3(0.3, 0.9, 1.25), 2.0, 0, 7, 3.5, 0.7, 0.56, 30.0, vec2(0.2, 0.1), 0),
                wavyFractal(vec3(0.3, 0.9, 1.25), 2.0, 2, 4, 2.0, 0.5, 0.5, 0.0, vec2(0.0), 0));
  }
  if (x == 2) {
    vec3 back = wavyHslToRgb(wavyRgbToHsl(vec3(0.2, 0.6, 0.9)));
    return vec4(wavyBlendRgb(vec3(0.5), vec3(0.5), 3).r, wavyBlendRgb(vec3(0.5), vec3(0.5), 2).r, back.g, back.b);
  }
  if (x == 3) {
    return vec4(wavyRotate(vec2(1.0, 0.0), 90.0) * 0.5 + 0.5, wavyRgbToHsl(vec3(1.0, 0.0, 0.0)).x, wavyHslToRgb(vec3(1.0 / 3.0, 1.0, 0.5)).g);
  }
  return wavyBlend(vec4(0.0), vec4(1.0, 0.0, 0.0, 1.0), 3, 1.0) * 0.5 + wavyBlend(vec4(0.0, 0.0, 1.0, 1.0), vec4(1.0, 1.0, 0.0, 0.5), 2, 1.0) * 0.5;
}
"##;

    /// Noise that loops along z repeats a period on, the same in each kind;
    /// fractals stay within 0 and 1 and loop too; the blend modes, the colour
    /// round trip and the turn come out as worked by hand.
    #[test]
    fn the_motion_helpers_answer_as_they_say() {
        let e = read_text_effect(HELPERS.as_bytes(), Path::new("helpers.wfxs")).expect("it compiles");
        let pixels = vec![0f32; 5 * 4];
        let inputs = Inputs { values: [0f32; 1].as_ptr(), value_count: 0, seconds: 0.0, frame: 0.0, scale: 1.0, box_: [0.0; 4], depth: 32, pass: 0, passes: 1, raster_width: 5, raster_height: 1 };
        let out = run_rounds(e.program.as_ref().unwrap(), &pixels, 5, 1, &inputs, 1, (0, 0), (5, 1), here()).expect("it runs");
        let near = |a: f32, b: f32| (a - b).abs() < 1e-5;
        let p = |x: usize| &out[x * 4..x * 4 + 4];
        assert!(near(p(0)[0], p(0)[1]) && near(p(0)[2], p(0)[3]), "a period on, the same noise: {:?}", p(0));
        assert!(p(0).iter().all(|v| (0.0..=1.0).contains(v)) && !near(p(0)[0], 0.5), "{:?}", p(0));
        assert!(near(p(1)[0], p(1)[1]), "the fractal loops: {:?}", p(1));
        assert!(p(1).iter().all(|v| *v > 0.0 && *v < 1.0), "{:?}", p(1));
        assert!(near(p(2)[0], 0.75) && near(p(2)[1], 0.25) && near(p(2)[2], 0.6) && near(p(2)[3], 0.9), "{:?}", p(2));
        assert!(near(p(3)[0], 0.5) && near(p(3)[1], 1.0) && near(p(3)[2], 0.0) && near(p(3)[3], 1.0), "{:?}", p(3));
        // Screen over nothing is the colour itself; multiply of yellow at half
        // over blue: half blue, half black (0, 0, 0.5) at full cover.
        assert!(near(p(4)[0], 0.5) && near(p(4)[1], 0.0) && near(p(4)[2], 0.25) && near(p(4)[3], 1.0), "{:?}", p(4));
        // The same answers again: nothing in them depends on the run.
        let again = run_rounds(e.program.as_ref().unwrap(), &pixels, 5, 1, &inputs, 1, (0, 0), (5, 1), here()).expect("it runs");
        assert_eq!(out, again);
    }
}

#[cfg(test)]
mod per_pixel_tests {
    use super::*;

    fn effect(extra: &str, body: &str) -> PackEffect {
        let text = format!("/* Wavy-Flo effect\n{{\"id\": \"Found\"{extra}, \"parameters\": []}}\n*/\nvec4 wavyEffect(vec4 colour, vec2 coord, vec2 size) {{\n  {body}\n}}\n");
        read_text_effect(text.as_bytes(), Path::new("found.wfxs")).expect("it reads")
    }

    /// A shader of one round reading only its own pixel is run pixel by pixel
    /// though nothing says so; one reading another pixel, one of rounds, or
    /// one whose author said otherwise is not.
    #[test]
    fn a_shader_reading_its_own_pixel_only_is_found_pixel_by_pixel() {
        let own = "return vec4(1.0 - colour.rgb, colour.a);";
        let other = "return wavySample(coord + vec2(2.0, 0.0));";
        assert!(crate::packs::per_pixel(&effect("", own)));
        assert!(!crate::packs::per_pixel(&effect("", other)));
        assert!(!crate::packs::per_pixel(&effect(", \"passes\": \"2\"", own)));
        assert!(!crate::packs::per_pixel(&effect(", \"perPixel\": false", own)));
        assert!(crate::packs::per_pixel(&effect(", \"perPixel\": true", own)));
        assert!(reads_own_pixel_only("float wavyPixelish = 1.0;") && !reads_own_pixel_only("x = texture(src, p);"));
    }
}

#[cfg(test)]
pub(crate) mod shipped_tests {
    use super::*;
    use crate::packs::{run_in_place, Packs, When};
    use crate::pixels::{Format, Image, Store};

    /// The effects that come with Wavy-Flo, read from where they are shipped.
    pub(crate) fn shipped() -> Packs {
        let folder = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../resources/shipped/effects");
        let mut packs = Packs::default();
        packs.load_text(&folder, false);
        assert!(packs.text_problems.is_empty(), "{:?}", packs.text_problems);
        packs
    }

    /// An effect's values at rest, and where each parameter's first number is.
    pub(crate) fn defaults_by_id(e: &PackEffect) -> (Vec<f32>, std::collections::HashMap<String, usize>) {
        let mut at = std::collections::HashMap::new();
        let mut next = 0;
        for p in crate::packs::parameters(&e.api) {
            if !p.id.is_null() {
                at.insert(text(p.id), next);
            }
            next += parameter_floats(p);
        }
        (crate::packs::default_values(e), at)
    }

    /// Stripes across a 64 by 64 picture, opaque.
    pub(crate) fn stripes() -> Image {
        let mut floats = Vec::with_capacity(64 * 64 * 4);
        for y in 0..64 {
            for x in 0..64 {
                let on = if (x / 4) % 2 == 0 { 1.0 } else { 0.0 };
                floats.extend_from_slice(&[on, 1.0 - on, (y as f32) / 63.0, 1.0]);
            }
        }
        Image { width: 64, height: 64, format: Format::F32, store: Store::Floats(floats) }
    }

    pub(crate) fn when(seconds: f64) -> When {
        When { b: crate::raster::Rect::new(0.0, 0.0, 64.0, 64.0), scale: 1.0, seconds, frame: seconds * 30.0 }
    }

    fn run(e: &PackEffect, values: &[f32], seconds: f64) -> Vec<f32> {
        let mut image = stripes();
        run_in_place(&mut image, &wavy_core::project::Layer::default(), e, values, when(seconds));
        image.floats().to_vec()
    }

    /// Cinematic Bars: a scope frame on a square box leaves bars above and
    /// below, a portrait one bars at the sides; Bars In brings them part of
    /// the way, Picture Offset moves the window, and at nought it does nothing.
    #[test]
    fn cinematic_bars_leave_a_window_of_the_ratio() {
        let packs = shipped();
        let e = packs.effect("Cinematic Bars").expect("Cinematic Bars");
        assert!(crate::packs::per_pixel(e));
        let (values, at) = defaults_by_id(e);
        let still = stripes().floats().to_vec();
        let at_px = |f: &[f32], x: usize, y: usize| f[(y * 64 + x) * 4..(y * 64 + x) * 4 + 4].to_vec();
        let black = |p: &[f32]| p[0] < 1e-4 && p[1] < 1e-4 && p[2] < 1e-4 && (p[3] - 1.0).abs() < 1e-4;
        // 2.39:1 on 64 x 64: a window 26.8 tall, bars of 18.6 above and below.
        let out = run(e, &values, 0.0);
        for (x, y) in [(5, 2), (40, 17), (9, 46), (20, 61)] {
            assert!(black(&at_px(&out, x, y)), "a bar at ({x}, {y}): {:?}", at_px(&out, x, y));
        }
        for (x, y) in [(5, 20), (40, 32), (9, 43)] {
            assert_eq!(at_px(&out, x, y), at_px(&still, x, y), "the picture at ({x}, {y})");
        }
        // Half in: bars of 9.3.
        let mut half = values.clone();
        half[at["open"]] = 50.0;
        let out = run(e, &half, 0.0);
        assert!(black(&at_px(&out, 30, 5)) && at_px(&out, 30, 12) == at_px(&still, 30, 12));
        // Moved down 10: the top bar 28.6, the bottom one 8.6.
        let mut lower = values.clone();
        lower[at["offset"]] = 10.0;
        let out = run(e, &lower, 0.0);
        assert!(black(&at_px(&out, 30, 27)) && at_px(&out, 30, 50) == at_px(&still, 30, 50) && black(&at_px(&out, 30, 60)));
        // 9:16 on a square: bars at the sides, 14 each.
        let mut portrait = values.clone();
        portrait[at["aspect"]] = 7.0;
        let out = run(e, &portrait, 0.0);
        assert!(black(&at_px(&out, 3, 30)) && black(&at_px(&out, 60, 30)) && at_px(&out, 32, 30) == at_px(&still, 32, 30));
        let mut none = values.clone();
        none[at["open"]] = 0.0;
        assert!(crate::packs::inert(e, &none) && !crate::packs::inert(e, &values));
    }

    /// Turbulent Displace moves the picture in each of its kinds, does
    /// nothing at no amount, comes back to the start after a cycle of its
    /// evolution, holds its pinned edges, and keeps still unless it has a
    /// speed.
    #[test]
    fn turbulent_displace_moves_loops_and_pins() {
        let packs = shipped();
        let e = packs.effect("Turbulent Displace").expect("Turbulent Displace");
        assert!(!crate::packs::per_pixel(e));
        let (values, at) = defaults_by_id(e);
        let still = stripes().floats().to_vec();
        let moved = run(e, &values, 0.0);
        assert_ne!(moved, still, "the picture moves");
        for kind in 0..9 {
            let mut v = values.clone();
            v[at["type"]] = kind as f32;
            v[at["amount"]] = 80.0;
            assert_ne!(run(e, &v, 0.0), still, "kind {kind} moves the picture");
        }
        let mut none = values.clone();
        none[at["amount"]] = 0.0;
        assert!(crate::packs::inert(e, &none) && !crate::packs::inert(e, &values));
        // A cycle of two turns: the evolution at 0 and at 720 degrees alike;
        // at 180 not.
        let mut cycled = values.clone();
        cycled[at["cycle"]] = 1.0;
        cycled[at["revolutions"]] = 2.0;
        let start = run(e, &cycled, 0.0);
        cycled[at["evolution"]] = 720.0;
        assert_eq!(run(e, &cycled, 0.0), start, "a whole cycle on, the same picture");
        cycled[at["evolution"]] = 180.0;
        assert_ne!(run(e, &cycled, 0.0), start);
        // Pinned all round, the corner pixel stays.
        let mut pinned = values.clone();
        pinned[at["pinning"]] = 1.0;
        pinned[at["amount"]] = 200.0;
        let held = run(e, &pinned, 0.0);
        assert_eq!(&held[..4], &still[..4], "the corner holds");
        // Still unless it has a speed: time alone changes nothing.
        assert_eq!(run(e, &values, 2.0), moved);
        assert!(!crate::packs::moves_alone(e, &values));
        let mut fast = values.clone();
        fast[at["speed"]] = 1.0;
        assert!(crate::packs::moves_alone(e, &fast));
        assert_ne!(run(e, &fast, 0.25), run(e, &fast, 0.0));
    }

    /// Fractal Noise fills the layer with noise between its two colours,
    /// pixel by pixel; Invert mirrors it; a cycle of its evolution loops; a
    /// seed makes another; the strips and the whole picture come out alike;
    /// at no opacity it does nothing.
    #[test]
    fn fractal_noise_fills_inverts_and_loops() {
        let packs = shipped();
        let e = packs.effect("Fractal Noise").expect("Fractal Noise");
        assert!(crate::packs::per_pixel(e), "found pixel by pixel");
        let (values, at) = defaults_by_id(e);
        let noise = run(e, &values, 0.0);
        let greys: Vec<f32> = noise.chunks_exact(4).map(|p| p[0]).collect();
        assert!(noise.chunks_exact(4).all(|p| p[3] == 1.0 && p[0] == p[1] && p[1] == p[2] && (0.0..=1.0).contains(&p[0])), "grey, opaque");
        let (lo, hi) = greys.iter().fold((1f32, 0f32), |(lo, hi), &g| (lo.min(g), hi.max(g)));
        assert!(hi - lo > 0.15, "it varies: {lo}..{hi}");
        let mut inverted = values.clone();
        inverted[at["invert"]] = 1.0;
        let flipped = run(e, &inverted, 0.0);
        assert!(flipped.chunks_exact(4).zip(noise.chunks_exact(4)).all(|(a, b)| (a[0] + b[0] - 1.0).abs() < 1e-4), "inverted");
        for fractal in 0..8 {
            for kind in 0..4 {
                let mut v = values.clone();
                v[at["fractal"]] = fractal as f32;
                v[at["noise"]] = kind as f32;
                let out = run(e, &v, 0.0);
                assert!(out.iter().all(|x| x.is_finite() && (0.0..=1.0).contains(x)), "fractal {fractal}, noise {kind}");
            }
        }
        let mut cycled = values.clone();
        cycled[at["cycle"]] = 1.0;
        cycled[at["revolutions"]] = 3.0;
        let start = run(e, &cycled, 0.0);
        cycled[at["evolution"]] = 3.0 * 360.0;
        assert_eq!(run(e, &cycled, 0.0), start, "a whole cycle on, the same noise");
        let mut other = values.clone();
        other[at["seed"]] = 5.0;
        assert_ne!(run(e, &other, 0.0), noise);
        // The two ways it may be run give the same picture.
        let mut strips = stripes();
        assert!(crate::packs::run_per_pixel(&mut strips, Format::F32, &[(e, values.clone())], &wavy_core::project::Layer::default(), when(0.0)));
        let near = strips.floats().iter().zip(&noise).all(|(a, b)| (a - b).abs() < 1e-5);
        assert!(near, "strips and the whole alike");
        let mut clear = values.clone();
        clear[at["opacity"]] = 0.0;
        assert!(crate::packs::inert(e, &clear));
    }
}

#[cfg(test)]
mod gradient_param_tests {
    use super::*;

    const RAMP: &str = r##"/* Wavy-Flo effect
{"id": "Ramp Test", "parameters": [
  {"id": "amount", "default": 100},
  {"id": "colours", "kind": "gradient", "default": [[0, "#ff0000"], [0.5, "#00ff00", 0.25], {"at": 1, "colour": "#0000ff80"}]}
]}
*/
vec4 wavyEffect(vec4 colour, vec2 coord, vec2 size) {
  return param_colours(coord.x / size.x);
}
"##;

    /// A gradient parameter reads its default from the description, is
    /// handed to the shader as a function of the place along it, comes out
    /// as the SDK's gradient_at reads the same values, and is read back from
    /// what the layer keeps.
    #[test]
    fn a_gradient_parameter_reaches_the_shader() {
        let e = read_text_effect(RAMP.as_bytes(), Path::new("ramp.wfxs")).expect("it reads");
        assert_eq!(e.value_count, 1 + wavy_sdk::WFX_GRADIENT_FLOATS);
        let stops = crate::packs::default_gradient(&e, 1);
        assert_eq!(stops.len(), 3);
        assert_eq!((stops[1].at, stops[1].mid, stops[2].rgba[3]), (0.5, 0.25, 128.0 / 255.0));
        let values = crate::packs::default_values(&e);
        let pixels = vec![0f32; 8 * 4];
        let inputs = Inputs { values: values.as_ptr(), value_count: values.len() as i32, seconds: 0.0, frame: 0.0, scale: 1.0, box_: [0.0; 4], depth: 32, pass: 0, passes: 1, raster_width: 8, raster_height: 1 };
        let out = run_rounds(e.program.as_ref().unwrap(), &pixels, 8, 1, &inputs, 1, (0, 0), (8, 1), here()).expect("it runs");
        for x in 0..8 {
            let want = wavy_sdk::gradient_at(&values[1..], (x as f32 + 0.5) / 8.0);
            let got = &out[x * 4..x * 4 + 4];
            assert!(got.iter().zip(&want).all(|(a, b)| (a - b).abs() < 1e-4), "pixel {x}: {got:?} against {want:?}");
        }
        // What the layer keeps is read back as its stops.
        let kept = crate::packs::gradient_json(&stops);
        assert_eq!(crate::packs::gradient_from_json(&kept), Some(stops));
        assert_eq!(crate::packs::gradient_from_json(&wavy_core::project::Json::Double(1.0)), None);
    }
}

#[cfg(test)]
mod ramp_tests {
    use super::shipped_tests::{defaults_by_id, shipped, when};
    use super::*;
    use crate::packs::run_in_place;
    use crate::pixels::{Format, Image, Store};

    /// 64 by 64: its left half clear, its right half opaque white.
    fn half() -> Image {
        let mut floats = Vec::with_capacity(64 * 64 * 4);
        for _y in 0..64 {
            for x in 0..64 {
                floats.extend_from_slice(if x < 32 { &[0.0, 0.0, 0.0, 0.0] } else { &[1.0, 1.0, 1.0, 1.0] });
            }
        }
        Image { width: 64, height: 64, format: Format::F32, store: Store::Floats(floats) }
    }

    fn run(e: &PackEffect, values: &[f32]) -> Vec<f32> {
        let mut image = half();
        run_in_place(&mut image, &wavy_core::project::Layer::default(), e, values, when(0.0));
        image.floats().to_vec()
    }

    fn px(out: &[f32], x: usize, y: usize) -> [f32; 4] {
        let at = (y * 64 + x) * 4;
        [out[at], out[at + 1], out[at + 2], out[at + 3]]
    }

    fn near(a: [f32; 4], b: [f32; 4], by: f32) -> bool {
        a.iter().zip(&b).all(|(x, y)| (x - y).abs() <= by)
    }

    /// Gradient Ramp runs top to bottom black to white on the layer's shape
    /// alone, or over the whole box; through any number of stops; in circles
    /// about its start; mirrored and slid along; pixel by pixel.
    #[test]
    fn gradient_ramp_colours_the_shape_along_its_stops() {
        let packs = shipped();
        let e = packs.effect("Gradient Ramp").expect("Gradient Ramp");
        assert!(crate::packs::per_pixel(e));
        let (values, at) = defaults_by_id(e);
        let out = run(e, &values);
        let grey = |v: f32| [v, v, v, 1.0];
        assert!(near(px(&out, 48, 0), grey(0.5 / 64.0), 0.01), "{:?}", px(&out, 48, 0));
        assert!(near(px(&out, 48, 63), grey(63.5 / 64.0), 0.01), "{:?}", px(&out, 48, 63));
        assert!(near(px(&out, 48, 32), grey(0.5), 0.02), "{:?}", px(&out, 48, 32));
        assert_eq!(px(&out, 10, 32)[3], 0.0, "nothing where the layer is clear");
        // Over the whole box: the clear half filled too.
        let mut whole = values.clone();
        whole[at["apply"]] = 1.0;
        assert!(near(px(&run(e, &whole), 10, 32), grey(0.5), 0.02));
        // Red, green, blue: green halfway.
        let mut three = values.clone();
        let stops = [
            wavy_sdk::GradientStop::new(0.0, [1.0, 0.0, 0.0, 1.0]),
            wavy_sdk::GradientStop::new(0.5, [0.0, 1.0, 0.0, 1.0]),
            wavy_sdk::GradientStop::new(1.0, [0.0, 0.0, 1.0, 1.0]),
        ];
        three[at["colours"]..at["colours"] + wavy_sdk::WFX_GRADIENT_FLOATS].copy_from_slice(&wavy_sdk::gradient_values(&stops));
        let rgb = run(e, &three);
        assert!(near(px(&rgb, 48, 32), [0.0, 1.0, 0.0, 1.0], 0.04), "{:?}", px(&rgb, 48, 32));
        assert!(near(px(&rgb, 48, 0), [1.0, 0.0, 0.0, 1.0], 0.04) && near(px(&rgb, 48, 63), [0.0, 0.0, 1.0, 1.0], 0.04));
        // Radial from the middle to the right edge: dark in the middle.
        let mut radial = values.clone();
        radial[at["shape"]] = 1.0;
        radial[at["start"]..at["start"] + 2].copy_from_slice(&[50.0, 50.0]);
        radial[at["end"]..at["end"] + 2].copy_from_slice(&[100.0, 50.0]);
        let round = run(e, &radial);
        assert!(px(&round, 32, 32)[0] < 0.05 && px(&round, 63, 63)[0] > 0.95);
        // Mirrored and slid half along: the top row is grey, the middle white.
        let mut slid = values.clone();
        slid[at["repeat"]] = 2.0;
        slid[at["offset"]] = 50.0;
        let flowed = run(e, &slid);
        assert!(near(px(&flowed, 48, 0), grey(0.5), 0.02) && px(&flowed, 48, 32)[0] > 0.97, "{:?}", px(&flowed, 48, 32));
        // Every shape and blend mode stays within bounds.
        for shape in 0..5 {
            for blend in [0.0, 3.0, 4.0, 11.0] {
                let mut v = values.clone();
                v[at["shape"]] = shape as f32;
                v[at["blend"]] = blend;
                assert!(run(e, &v).iter().all(|x| x.is_finite() && (0.0..=1.0).contains(x)));
            }
        }
        let mut gone = values.clone();
        gone[at["opacity"]] = 0.0;
        assert!(crate::packs::inert(e, &gone));
    }

    /// Flow Gradient colours the layer's shape alone, or all of its box. It is back
    /// where it began after a whole turn, by the clock or by hand, its colours having
    /// run through once more or not. Cut into as many bands as it has colours it draws
    /// those and no others but where two of them meet. Its lines may stand alone, clear
    /// between them. Every look and blend mode stays within bounds.
    #[test]
    fn flow_gradient_flows_and_comes_back() {
        let packs = shipped();
        let e = packs.effect("Flow Gradient").expect("Flow Gradient");
        assert!(crate::packs::per_pixel(e));
        let (values, at) = defaults_by_id(e);
        let set = |of: &[(&str, f32)]| {
            let mut v = values.clone();
            of.iter().for_each(|(id, x)| v[at[*id]] = *x);
            v
        };
        let at_second = |v: &[f32], seconds: f64| {
            let mut image = half();
            run_in_place(&mut image, &wavy_core::project::Layer::default(), e, v, when(seconds));
            image.floats().to_vec()
        };
        let furthest = |a: &[f32], b: &[f32]| a.iter().zip(b).map(|(x, y)| (x - y).abs()).fold(0f32, f32::max);
        let out = run(e, &values);
        assert_eq!(px(&out, 10, 32)[3], 0.0, "nothing where the layer is clear");
        assert_eq!(px(&out, 48, 32)[3], 1.0);
        assert_eq!(px(&run(e, &set(&[("apply", 1.0)])), 10, 32)[3], 1.0, "over the whole box");
        // A turn is a loop.
        let moves = |v: &[f32]| e.text.as_ref().expect("text").varies(v);
        assert_eq!((moves(&values), moves(&set(&[("speed", 0.0)]))), (Some(true), Some(false)));
        for look in 0..4 {
            let v = set(&[("look", look as f32), ("speed", 0.25), ("travel", 1.0)]);
            let start = at_second(&v, 0.0);
            assert!(furthest(&start, &at_second(&v, 4.0)) < 1e-3, "look {look} comes back");
            assert!(furthest(&start, &at_second(&v, 1.0)) > 0.1, "look {look} moves");
            let turned = set(&[("look", look as f32), ("speed", 0.0), ("travel", 1.0), ("evolution", 360.0)]);
            assert!(furthest(&start, &at_second(&turned, 7.0)) < 1e-3, "look {look} by hand");
        }
        // Four colours in four bands.
        let colours = [[1.0, 0.0, 0.0, 1.0], [0.0, 1.0, 0.0, 1.0], [0.0, 0.0, 1.0, 1.0], [1.0, 1.0, 1.0, 1.0]];
        let stops: Vec<wavy_sdk::GradientStop> = colours.iter().enumerate().map(|(k, c)| wavy_sdk::GradientStop::new(k as f32 / 3.0, *c)).collect();
        let mut flat = set(&[("look", 1.0), ("bands", 4.0), ("folds", 0.0), ("angle", 0.0), ("grain", 0.0), ("apply", 1.0)]);
        flat[at["colours"]..at["colours"] + wavy_sdk::WFX_GRADIENT_FLOATS].copy_from_slice(&wavy_sdk::gradient_values(&stops));
        let bands = run(e, &flat);
        let mut met = [0; 4];
        for x in 0..64 {
            if let Some(k) = colours.iter().position(|c| near(px(&bands, x, 20), *c, 2e-3)) {
                met[k] += 1;
            }
        }
        assert!(met.iter().all(|&n| n >= 4) && met.iter().sum::<i32>() >= 56, "{met:?}");
        // The lines, and nothing between them.
        let alone = run(e, &set(&[("look", 3.0), ("alone", 1.0), ("line", 1.0)]));
        let covered: Vec<f32> = (0..64 * 64).filter(|k| k % 64 >= 32).map(|k| alone[k * 4 + 3]).collect();
        assert!(covered.iter().any(|&a| a > 0.9) && covered.iter().filter(|&&a| a == 0.0).count() > 400);
        assert_eq!(px(&alone, 10, 32)[3], 0.0);
        // What is of no use in a look is dimmed there.
        let of = |id: &str| crate::packs::parameters(&e.api).iter().position(|p| !p.id.is_null() && text(p.id) == id).expect("one");
        assert_eq!(crate::packs::control_state(e, &values, of("bands")), wavy_sdk::WFX_CONTROL_DIMMED);
        assert_eq!(crate::packs::control_state(e, &set(&[("look", 2.0)]), of("bands")), 0);
        for look in 0..4 {
            for blend in [0.0, 3.0, 4.0, 11.0] {
                for (folds, detail) in [(0.0, 1.0), (60.0, 3.0), (150.0, 6.0)] {
                    let v = set(&[("look", look as f32), ("blend", blend), ("folds", folds), ("detail", detail)]);
                    assert!(run(e, &v).iter().all(|x| x.is_finite() && (0.0..=1.0001).contains(x)), "look {look}, blend {blend}, folds {folds}");
                }
            }
        }
    }
}

#[cfg(test)]
mod glow_tests {
    use super::shipped_tests::{defaults_by_id, shipped, when};
    use super::*;
    use crate::packs::run_in_place;
    use crate::pixels::{Format, Image, Store};

    /// A white square of 8 in the middle of a clear 64.
    fn square() -> Image {
        let mut floats = vec![0f32; 64 * 64 * 4];
        for y in 28..36 {
            for x in 28..36 {
                floats[(y * 64 + x) * 4..(y * 64 + x) * 4 + 4].copy_from_slice(&[1.0; 4]);
            }
        }
        Image { width: 64, height: 64, format: Format::F32, store: Store::Floats(floats) }
    }

    fn run(e: &PackEffect, values: &[f32]) -> Vec<f32> {
        let mut image = square();
        run_in_place(&mut image, &wavy_core::project::Layer::default(), e, values, when(0.0));
        image.floats().to_vec()
    }

    fn px(out: &[f32], x: usize, y: usize) -> [f32; 4] {
        let at = (y * 64 + x) * 4;
        [out[at], out[at + 1], out[at + 2], out[at + 3]]
    }

    /// Advanced Glow spreads light round what is bright, stronger with more
    /// intensity; nothing below its threshold glows; behind, the picture
    /// stays on top; alone, the glow is all; coloured, it takes colour A in
    /// its middle; only across, it does not spread up and down.
    #[test]
    fn advanced_glow_spreads_light_round_what_is_bright() {
        let packs = shipped();
        let e = packs.effect("Advanced Glow").expect("Advanced Glow");
        let (values, at) = defaults_by_id(e);
        let out = run(e, &values);
        assert_eq!(px(&out, 32, 32), [1.0; 4], "the square itself, on top");
        let halo = px(&out, 32, 40)[3];
        assert!(halo > 0.02 && halo < 1.0, "a glow beside it: {halo}");
        assert!(px(&out, 32, 63)[3] < halo && px(&out, 0, 0)[3] < 1e-3);
        let mut strong = values.clone();
        strong[at["intensity"]] = 3.0;
        assert!(px(&run(e, &strong), 32, 40)[3] > halo);
        let mut high = values.clone();
        high[at["threshold"]] = 100.0;
        assert!(px(&run(e, &high), 32, 40)[3] < 1e-3, "nothing is bright enough");
        // The glow alone, coloured A in the middle.
        let mut alone = values.clone();
        alone[at["intensity"]] = 4.0;
        alone[at["composite"]] = 2.0;
        alone[at["colours"]] = 1.0;
        alone[at["looping"]] = 0.0;
        alone[at["colourA"]..at["colourA"] + 4].copy_from_slice(&[1.0, 0.0, 0.0, 1.0]);
        let red = run(e, &alone);
        let middle = px(&red, 32, 32);
        assert!(middle[0] > 0.5 && middle[1] < 0.2 && middle[2] < 0.2, "{middle:?}");
        // Across only: beside it glows, above it does not.
        let mut across = values.clone();
        across[at["dimensions"]] = 1.0;
        across[at["radius"]] = 6.0;
        let streak = run(e, &across);
        assert!(px(&streak, 40, 32)[3] > 0.02 && px(&streak, 32, 40)[3] < 1e-3, "{:?} {:?}", px(&streak, 40, 32), px(&streak, 32, 40));
        for op in 0..9 {
            for colours in 0..3 {
                let mut v = values.clone();
                v[at["composite"]] = 0.0;
                v[at["operation"]] = op as f32;
                v[at["colours"]] = colours as f32;
                assert!(run(e, &v).iter().all(|x| x.is_finite() && (0.0..=1.0).contains(x)), "operation {op}, colours {colours}");
            }
        }
        let mut none = values.clone();
        none[at["intensity"]] = 0.0;
        assert!(crate::packs::inert(e, &none));
    }
}
