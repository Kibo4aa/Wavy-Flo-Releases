//! The stage: a frame put together on the card. It is told what to do as a
//! list of acts -- things laid over one another, the mean of a shutter's
//! moments, a layer blended with what lies beneath it -- and does all of them
//! there in one go; only the finished frame comes back, or stays there too, for
//! more to be done with it. A thing is a picture (a layer's, its effects run by
//! whoever runs them) or a shape's outline, and where it goes: forty-eight
//! moments of a layer are one picture put in forty-eight places, which costs
//! the card next to nothing.
//!
//! Pictures stay on the card for as long as whoever made them keeps them: sent
//! up once, or made there and never sent anywhere (still.rs).
//!
//! An outline's cover is worked out exactly: each of its lines adds, to every
//! pixel right of it, how much of that pixel's height it spans, and to the
//! pixels it crosses the part to its right; what is summed is the area inside,
//! once for each time round. A pixel need not ask all of them: the outline is
//! cut up beforehand (plots.rs), only the plots with anything in them are
//! drawn, and each knows the few lines that matter there.
//!
//! What is drawn where, and in what order, is worked out by whoever asks
//! (worked.rs): the moments of many layers side by side on one sheet, then all
//! of them laid. Everything is summed and laid in floats: nothing is rounded
//! before the frame is done.

use std::collections::HashMap;
use std::sync::Arc;

use crate::down::{Pack, Packs};
use crate::holds::Noted;
use crate::lit::{self, Lit};
use crate::plots::Plots;
use crate::still::{Pictures, Still};
use crate::worked::{Into, Of, Op, Put, Worked, ROWS, THE_SHEET};
use crate::{plain_texture, Able, Gl, Named, COUNTED};

/// How a picture is read where a frame's pixel falls between its own.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Read {
    /// The nearest, nothing past its edges.
    Nearest,
    /// Between the four nearest, held to its edges, nothing past them.
    Held,
    /// Between the four nearest, clear past its edges, and nothing where the
    /// projection turns behind the eye.
    Faded,
}

/// The fog on a plane, for a pixel (x, y, 1) of the frame, counted from the
/// corner of the box its thing is drawn in: how far ahead the plane is there is
/// `ahead` over `under`.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Fog {
    pub ahead: [f32; 3],
    pub under: [f32; 3],
    pub start: f32,
    pub end: f32,
    pub amount: f32,
    pub colour: [f32; 3],
}

/// A gradient, in a space of its own: from `from` on, straight to `to` or, a
/// `round` one, about it as far as `reach`; its colours (straight, not
/// premultiplied) at so much of the way each, the first and the last past the
/// ends.
#[derive(Clone, Debug, PartialEq)]
pub struct Ramp {
    pub round: bool,
    pub from: [f32; 2],
    pub to: [f32; 2],
    pub reach: f32,
    pub stops: Vec<(f32, [f32; 4])>,
}

/// What an outline is painted with.
#[derive(Clone, Debug)]
pub enum Paint {
    /// One colour, premultiplied.
    Colour([f32; 4]),
    /// A gradient: `back` takes a pixel of the frame to its space, rows of a
    /// 3 x 3 (the last 0, 0, 1 where it lies flat).
    Ramp { ramp: Arc<Ramp>, back: [f32; 9] },
}

/// Where a stroke goes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Stroked {
    Over,
    /// Beneath the fill.
    Under,
    /// Only within the outline that is filled.
    Inside,
    /// Only outside it.
    Outside,
}

#[derive(Clone, Debug)]
pub enum What {
    /// A picture: `back` takes a pixel of the frame -- counted from the corner
    /// of the box it is drawn in -- to the picture's, rows of a 3 x 3.
    Picture { picture: Arc<Still>, back: [f32; 9], read: Read },
    /// A shape: its outlines cut up, `place` what takes them to the frame's
    /// pixels, counted from the corner of the box it is drawn in.
    Shape { plots: Arc<Plots>, place: [f32; 9], fill: Paint, stroke: Paint, stroked: Stroked },
}

#[derive(Clone, Debug)]
pub struct Thing {
    pub what: What,
    /// The box of the frame it is drawn in.
    pub covers: [u32; 4],
    pub opacity: f32,
    /// The light on it, before its fog.
    pub lit: Option<Arc<Lit>>,
    pub fog: Option<Fog>,
}

impl Thing {
    /// What of it lies in a box of the frame, if anything does.
    pub(crate) fn within(&self, b: [u32; 4]) -> Option<Thing> {
        let c = self.covers;
        let covers = [c[0].max(b[0]), c[1].max(b[1]), c[2].min(b[2]), c[3].min(b[3])];
        if covers[2] <= covers[0] || covers[3] <= covers[1] {
            return None;
        }
        // All that is counted from the box's corner is counted from its new one.
        let (dx, dy) = ((covers[0] - c[0]) as f32, (covers[1] - c[1]) as f32);
        let further = |row: &mut [f32]| row[2] += row[0] * dx + row[1] * dy;
        let mut part = Thing { covers, ..self.clone() };
        match &mut part.what {
            What::Picture { back, .. } => back.chunks_exact_mut(3).for_each(further),
            What::Shape { place, fill, stroke, .. } => {
                let [.., g, h, i] = *place;
                for (row, by) in place.chunks_exact_mut(3).zip([dx, dy]) {
                    (row[0], row[1], row[2]) = (row[0] - by * g, row[1] - by * h, row[2] - by * i);
                }
                for paint in [fill, stroke] {
                    if let Paint::Ramp { back, .. } = paint {
                        back.chunks_exact_mut(3).for_each(further);
                    }
                }
            }
        }
        if let Some(fog) = &mut part.fog {
            further(&mut fog.ahead);
            further(&mut fog.under);
        }
        if let Some(lit) = &mut part.lit {
            Arc::make_mut(lit).back.chunks_exact_mut(3).for_each(further);
        }
        Some(part)
    }
}

/// How something goes onto what is there: a layer's blend mode.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Blend {
    Over,
    Plus,
    Multiply,
    Screen,
    Overlay,
    Darken,
    Lighten,
    ColorDodge,
    ColorBurn,
    HardLight,
    SoftLight,
    Difference,
    Exclusion,
    /// Only where something is there.
    Atop,
    /// What is there kept only where it is.
    KeepIn,
    /// What is there cut out where it is.
    CutOut,
    LinearBurn,
    DarkerColor,
    LighterColor,
    LinearLight,
    VividLight,
    PinLight,
    HardMix,
    Subtract,
    Divide,
    Hue,
    Saturation,
    Color,
    Luminosity,
}

impl Blend {
    /// Whether the mean of what several moments make of what is there is what
    /// their mean makes of it.
    pub fn of_the_mean(self) -> bool {
        matches!(self, Blend::Over | Blend::Multiply | Blend::Screen | Blend::Overlay | Blend::Exclusion | Blend::Atop | Blend::KeepIn | Blend::CutOut)
    }

    /// Whether the card does it by itself as it draws (`how`), with nothing read
    /// back of what is there: one of them where it blends by `two` colours. (Added,
    /// only what is laid once: each moment of it is held to white by itself.)
    pub(crate) fn by_itself(self, two: bool) -> bool {
        self.of_the_mean() && self != Blend::Overlay && (two || self != Blend::Multiply) || self == Blend::Plus
    }
}

/// The mean of `samples` moments -- those given, any others clear --, what a
/// moment holds laid over one another, put onto what is there. Where it is not
/// laid plainly over it each moment is blended with what is there by itself,
/// and the mean is of what that makes.
#[derive(Clone, Debug)]
pub struct Act {
    pub samples: u32,
    pub moments: Vec<Vec<Thing>>,
    pub blend: Blend,
    pub cut: Option<Cut>,
}

/// What the moments of an act are cut by before they are put anywhere: a track
/// matte. As much of each is kept as what is laid here is there, or `inverted`,
/// as much as it is not. `samples`: the mean of so many moments cuts every one
/// of the act's; nought: each cuts the act's of the same place.
#[derive(Clone, Debug)]
pub struct Cut {
    pub by: Vec<Vec<Thing>>,
    pub samples: u32,
    pub inverted: bool,
}

impl Act {
    /// Its moments, and those of what cuts them after them.
    pub(crate) fn all(&self) -> impl Iterator<Item = &Vec<Thing>> {
        self.moments.iter().chain(self.cut.iter().flat_map(|c| &c.by))
    }
}

/// What a frame took.
#[derive(Clone, Copy, Debug, Default)]
pub struct Spent {
    /// Milliseconds: until the card's thread came to it, sending what it is made
    /// of up, asking for it to be drawn, and until it was drawn and back.
    pub waited: f64,
    pub sending: f64,
    pub asking: f64,
    pub coming: f64,
    /// Bytes of pictures sent up for it, and how many of them.
    pub sent: usize,
    pub pictures: usize,
    pub things: usize,
}

impl Spent {
    pub fn add(&mut self, one: &Spent) {
        self.waited += one.waited;
        self.sending += one.sending;
        self.asking += one.asking;
        self.coming += one.coming;
        self.sent += one.sent;
        self.pictures += one.pictures;
        self.things += one.things;
    }
}

const NOTHING: &str = "#version 330 core
void main(){ vec2 p = vec2((gl_VertexID << 1) & 2, gl_VertexID & 2); gl_Position = vec4(p * 2.0 - 1.0, 0.0, 1.0); }";

/// What every shader that draws a thing begins with; what it has besides its
/// colour is how much of what is there it leaves (`Blend::Multiply`). (Things
/// that light falls on have programs of their own, lit.rs's.)
const THING: &str = "
layout(location = 0, index = 0) out vec4 color;
layout(location = 0, index = 1) out vec4 left;
// The light and the fog on it, and faded.
void lay(vec4 seen, vec3 at, vec4 how, vec4 ahead, vec4 under, vec4 mist) {
#ifdef LIT
  seen = lighted(seen, at);
#endif
  if (how.w > 0.0 && seen.a > 0.0) {
    float below = dot(under.xyz, at);
    float depth = dot(ahead.xyz, at) / (abs(below) < 1e-12 ? 1e-12 : below);
    float ramp = under.w > ahead.w ? clamp((depth - ahead.w) / (under.w - ahead.w), 0.0, 1.0) : (depth >= ahead.w ? 1.0 : 0.0);
    float f = mist.a * ramp;
    seen.rgb = clamp(seen.rgb * (1.0 - f) + mist.rgb * (seen.a * f), 0.0, seen.a);
  }
  color = seen * how.x;
  left = vec4(color.rgb + (1.0 - color.a), 1.0);
}
";

const PICTURE_VERTEX: &str = "#version 330 core
uniform samplerBuffer things;
uniform usamplerBuffer spots;
uniform sampler2D notes;
uniform int first;
uniform vec2 size;
// Where the picture holds anything (holds.rs): the blocks across and down, and the side of
// one; and the cells of each thing's box, one where it is drawn whole.
uniform ivec4 noted;
uniform int cells;
flat out vec4 box, how, a, b, c, ahead, under, mist;
// Whether a cell of the box may show anything of the picture.
bool shows(vec2 from, vec2 to) {
  vec2 least = vec2(0.0), most = vec2(0.0);
  int behind = 0;
  for (int n = 0; n < 4; ++n) {
    vec3 at = vec3((n & 1) == 0 ? from.x : to.x, n < 2 ? from.y : to.y, 1.0);
    float z = dot(c.xyz, at);
    if (!(z > 0.0)) { behind += 1; continue; }
    vec2 p = vec2(dot(a.xyz, at), dot(b.xyz, at)) / z;
    least = n == 0 ? p : min(least, p);
    most = n == 0 ? p : max(most, p);
  }
  // Nothing is seen behind the eye; and what reaches there may be anywhere.
  if (behind > 0) return behind < 4;
  // (Read between its pixels; and nobody reckons to the last digit.)
  vec2 near = 2.0 + (most - least) * 0.015625;
  float block = float(noted.z);
  vec2 low = max(floor((least - near) / block), vec2(0.0)), high = min(floor((most + near) / block), vec2(noted.xy - 1));
  if (!(low.x <= high.x && low.y <= high.y)) return false;
  if (high.x - low.x > 7.0 || high.y - low.y > 7.0) return true;
  for (int y = int(low.y); y <= int(high.y); ++y)
    for (int x = int(low.x); x <= int(high.x); ++x)
      if (texelFetch(notes, ivec2(x, y), 0).r > 0.0) return true;
  return false;
}
void main() {
  int k = int(texelFetch(spots, first + gl_InstanceID / cells).x) * ROWS;
  box = texelFetch(things, k); how = texelFetch(things, k + 1);
  a = texelFetch(things, k + 2); b = texelFetch(things, k + 3); c = texelFetch(things, k + 4);
  ahead = texelFetch(things, k + 5); under = texelFetch(things, k + 6); mist = texelFetch(things, k + 7);
  vec2 corner = vec2(float(gl_VertexID & 1), float((gl_VertexID >> 1) & 1));
  vec4 part = box;
  if (cells > 1) {
    int own = gl_InstanceID % cells, side = int(how.z);
    ivec2 wide = ivec2(box.zw - box.xy);
    int across = (wide.x + side - 1) / side;
    ivec2 from = ivec2(own % across, own / across) * side, to = min(from + side, wide);
    if (from.y >= wide.y || !shows(vec2(from), vec2(to))) {
      gl_Position = vec4(2.0, 2.0, 2.0, 1.0);
      return;
    }
    part = box.xyxy + vec4(vec2(from), vec2(to));
  }
  gl_Position = vec4(mix(part.xy, part.zw, corner) / size * 2.0 - 1.0, 0.0, 1.0);
}";

/// A picture at a pixel. (What is the same at all of them it is handed: asked
/// for at each it took the card longer than the picture.)
const PICTURE_FRAGMENT: &str = "
uniform sampler2D picture;
flat in vec4 box, how, a, b, c, ahead, under, mist;
vec4 texel(ivec2 t, ivec2 size, bool held) {
  if (held) t = clamp(t, ivec2(0), size - 1);
  else if (t.x < 0 || t.y < 0 || t.x >= size.x || t.y >= size.y) return vec4(0.0);
  return texelFetch(picture, t, 0);
}
void main() {
  vec3 at = vec3(gl_FragCoord.xy - box.xy, 1.0);
  int kind = int(how.y);
  vec4 seen;
  vec3 p = vec3(dot(a.xyz, at), dot(b.xyz, at), dot(c.xyz, at));
  ivec2 size = ivec2(a.w, b.w);
  vec2 wide = vec2(size);
  if (kind == 2) {
    if (!(p.z > 1e-12)) discard;
    p.xy /= p.z;
    if (p.x < -0.5 || p.y < -0.5 || p.x > wide.x + 0.5 || p.y > wide.y + 0.5) discard;
  } else if (!(p.x >= 0.0 && p.y >= 0.0 && p.x < wide.x && p.y < wide.y)) discard;
  if (kind == 0) seen = texelFetch(picture, ivec2(floor(p.xy)), 0);
  else {
    vec2 f = p.xy - 0.5, i = floor(f), w = f - i;
    ivec2 t = ivec2(i);
    bool held = kind == 1;
    seen = mix(mix(texel(t, size, held), texel(t + ivec2(1, 0), size, held), w.x),
               mix(texel(t + ivec2(0, 1), size, held), texel(t + ivec2(1, 1), size, held), w.x), w.y);
  }
  lay(seen, at, how, ahead, under, mist);
}";

/// A plot of a shape's outlines, where the shape goes. Two that lie side by side
/// have their corners from the same sums: every pixel is one plot's.
const PLOT_VERTEX: &str = "#version 330 core
uniform samplerBuffer things;
uniform usamplerBuffer spots;
uniform samplerBuffer plots;
uniform int first;
uniform vec2 size;
flat out ivec2 which;
void main() {
  uvec2 spot = texelFetch(spots, first + gl_InstanceID).xy;
  which = ivec2(int(spot.x) * ROWS, int(spot.y) * 2);
  vec4 a = texelFetch(things, which.x + 10), b = texelFetch(things, which.x + 11), c = texelFetch(things, which.x + 12);
  vec2 corner = vec2(float(gl_VertexID & 1), float((gl_VertexID >> 1) & 1));
  vec3 p = vec3((texelFetch(plots, which.y).xy + corner) * vec2(a.w, b.w), 1.0);
  vec2 q = vec2(dot(a.xyz, p), dot(b.xyz, p)) / dot(c.xyz, p) + texelFetch(things, which.x).xy;
  gl_Position = vec4(q / size * 2.0 - 1.0, 0.0, 1.0);
}";

/// A shape at a pixel: its colours by how much its outlines cover. A line adds
/// how much of the pixel's height it spans, times the mean part of it that lies
/// right of the line there. Ends are held to a 256th of a pixel, so that what
/// two lines that meet add up to right of them is exactly nothing.
const PLOT_FRAGMENT: &str = "
uniform samplerBuffer things;
uniform samplerBuffer plots;
uniform samplerBuffer lines;
uniform samplerBuffer ramps;
flat in ivec2 which;
float upto(float x) { return x < 0.0 ? x : (x < 1.0 ? x - 0.5 * x * x : 0.5); }
float covered(int from, int many, float round, vec3 a, vec3 b, vec3 c, vec2 pixel) {
  float sum = round;
  for (int n = from; n < from + many; ++n) {
    vec4 e = texelFetch(lines, n);
    vec3 s = vec3(e.xy, 1.0), t = vec3(e.zw, 1.0);
    vec2 p = floor(vec2(dot(a, s), dot(b, s)) / dot(c, s) * 256.0 + 0.5) / 256.0 - pixel;
    vec2 q = floor(vec2(dot(a, t), dot(b, t)) / dot(c, t) * 256.0 + 0.5) / 256.0 - pixel;
    float ya = clamp(p.y, 0.0, 1.0), yb = clamp(q.y, 0.0, 1.0);
    if (ya == yb) continue;
    float slope = (q.x - p.x) / (q.y - p.y);
    float xa = p.x + (ya - p.y) * slope, xb = p.x + (yb - p.y) * slope;
    float lo = min(xa, xb), hi = max(xa, xb);
    sum += (yb - ya) * (hi - lo > 1e-3 ? (upto(hi) - upto(lo)) / (hi - lo) : clamp(1.0 - 0.5 * (lo + hi), 0.0, 1.0));
  }
  return min(abs(sum), 1.0);
}
vec4 painted(vec4 colour, float which, vec3 at, vec4 x, vec4 y, float z) {
  int r = int(which);
  if (r < 0) return colour;
  vec4 kind = texelFetch(ramps, r), to = texelFetch(ramps, r + 1);
  vec2 p = vec2(dot(x.xyz, at), dot(y.xyz, at));
  if (x.w != 0.0 || y.w != 0.0) p /= dot(vec3(x.w, y.w, z), at);
  p -= kind.zw;
  float t = kind.x > 0.5 ? length(p) / to.z : dot(p, to.xy) / dot(to.xy, to.xy);
  int count = int(kind.y);
  vec4 c = texelFetch(ramps, r + 3);
  for (int n = 1; n < count; ++n) {
    float a = texelFetch(ramps, r + 2 * n).x, b = texelFetch(ramps, r + 2 * n + 2).x;
    if (t < a) break;
    vec4 next = texelFetch(ramps, r + 2 * n + 3);
    c = t < b ? mix(texelFetch(ramps, r + 2 * n + 1), next, (t - a) / (b - a)) : next;
  }
  return vec4(c.rgb * c.a, c.a);
}
void main() {
  int k = which.x;
  vec4 box = texelFetch(things, k);
  vec3 at = vec3(gl_FragCoord.xy - box.xy, 1.0);
  if (at.x < 0.0 || at.y < 0.0 || gl_FragCoord.x > box.z || gl_FragCoord.y > box.w) discard;
  vec4 how = texelFetch(things, k + 1), kinds = texelFetch(things, k + 2);
  vec4 a = texelFetch(things, k + 10), b = texelFetch(things, k + 11), c = texelFetch(things, k + 12);
  vec4 held = texelFetch(plots, which.y + 1);
  int from = int(c.w) + int(texelFetch(plots, which.y).z), laid = int(how.z);
  vec2 pixel = floor(at.xy);
  float f = covered(from, int(held.x), held.z * kinds.z, a.xyz, b.xyz, c.xyz, pixel);
  float s = covered(from + int(held.x), int(held.y), held.w * kinds.z, a.xyz, b.xyz, c.xyz, pixel);
  if (laid == 2) s *= f;
  if (laid == 3) s *= 1.0 - f;
  vec4 x = texelFetch(things, k + 8), y = texelFetch(things, k + 9);
  vec4 fill = f > 0.0 ? painted(texelFetch(things, k + 3), kinds.x, at, x, y, kinds.w) * f : vec4(0.0);
  vec4 stroke = s > 0.0 ? painted(texelFetch(things, k + 4), kinds.y, at, x, y, kinds.w) * s : vec4(0.0);
  vec4 ahead = vec4(0.0), under = ahead, mist = ahead;
  if (how.w > 0.0) {
    ahead = texelFetch(things, k + 5); under = texelFetch(things, k + 6); mist = texelFetch(things, k + 7);
  }
  lay(laid == 1 ? fill + stroke * (1.0 - fill.a) : stroke + fill * (1.0 - stroke.a), at, how, ahead, under, mist);
}";

/// Tiles put onto a box (worked.rs's `Put`): `much` of all of them together,
/// each cut by its own first or all of them by the mean of what cuts them; or
/// what blending each, or their mean, changes of what is there: the sums of
/// wavy_core's composite.rs and wavy_render's blend.rs.
const PUT_HEAD: &str = "#version 330 core
uniform sampler2D under;
uniform sampler2D moments;
uniform sampler2D cutter;
uniform ivec2 from;
uniform ivec2 tile;
uniform ivec4 own;
uniform ivec4 by;
uniform int cutting;
uniform int inverted;
uniform float byMuch;
uniform float much;
uniform int mode;
uniform int apart;
layout(location = 0, index = 0) out vec4 color;
layout(location = 0, index = 1) out vec4 left;
";
const BLENDS: &str = "float lum(vec3 c) { return dot(c, vec3(0.3, 0.59, 0.11)); }
float least(vec3 c) { return min(min(c.r, c.g), c.b); }
float most(vec3 c) { return max(max(c.r, c.g), c.b); }
float sat(vec3 c) { return most(c) - least(c); }
vec3 with_lum(vec3 c, float l) {
  c += l - lum(c);
  l = lum(c);
  float lo = least(c), hi = most(c);
  if (lo < 0.0 && l - lo > 1e-7) c = l + (c - l) * (l / (l - lo));
  if (hi > 1.0 && hi - l > 1e-7) c = l + (c - l) * ((1.0 - l) / (hi - l));
  return c;
}
vec3 with_sat(vec3 c, float s) {
  float lo = least(c), hi = most(c);
  return hi > lo ? (c - lo) * (s / (hi - lo)) : vec3(0.0);
}
float burn(float b, float s) { return b >= 1.0 ? 1.0 : (s <= 0.0 ? 0.0 : 1.0 - min(1.0, (1.0 - b) / s)); }
float dodge(float b, float s) { return b <= 0.0 ? 0.0 : (s >= 1.0 ? 1.0 : min(1.0, b / (1.0 - s))); }
// Premultiplied: a colour of what is there, and of what is put on it.
float mixed(float d, float s, float da, float sa) {
  float rest = s * (1.0 - da) + d * (1.0 - sa);
  if (mode == 2) return s * d + rest;
  if (mode == 3) return s + d - s * d;
  if (mode == 4) return (2.0 * d < da ? 2.0 * s * d : sa * da - 2.0 * (da - d) * (sa - s)) + rest;
  if (mode == 5) return min(s * da, d * sa) + rest;
  if (mode == 6) return max(s * da, d * sa) + rest;
  if (mode == 7) {
    if (s * da + d * sa > sa * da) return sa * da + rest;
    return s == sa || sa == 0.0 ? rest : d * sa / (1.0 - s / sa) + rest;
  }
  if (mode == 8) {
    if (s * da + d * sa < sa * da) return rest;
    return s == 0.0 ? d * sa + rest : sa * (s * da + d * sa - sa * da) / s + rest;
  }
  if (mode == 9) return (2.0 * s < sa ? 2.0 * s * d : sa * da - 2.0 * (da - d) * (sa - s)) + rest;
  if (mode == 10) {
    float b = da != 0.0 ? clamp(d / da, 0.0, 1.0) : 0.0, twice = 2.0 * s;
    if (twice < sa) return d * (sa + (twice - sa) * (1.0 - b)) + rest;
    float up = 4.0 * d <= da ? ((16.0 * b - 12.0) * b + 3.0) * b : sqrt(b) - b;
    return d * sa + da * (twice - sa) * up + rest;
  }
  if (mode == 11) return s + d - 2.0 * min(s * da, d * sa);
  return s + d - 2.0 * s * d;
}
// Straight colours of the thirteen modes: what is there, and what is put on it.
float channel(float b, float s) {
  if (mode == 16) return max(0.0, b + s - 1.0);
  if (mode == 19) return clamp(b + 2.0 * s - 1.0, 0.0, 1.0);
  if (mode == 20) return s <= 0.5 ? burn(b, 2.0 * s) : dodge(b, 2.0 * s - 1.0);
  if (mode == 21) return s <= 0.5 ? min(b, 2.0 * s) : max(b, 2.0 * s - 1.0);
  if (mode == 22) return b + s >= 1.0 - 1e-4 ? 1.0 : 0.0;
  if (mode == 23) return max(0.0, b - s);
  return s <= 0.0 ? (b > 0.0 ? 1.0 : 0.0) : min(1.0, b / s);
}";
const PUT_MAIN: &str = "
vec4 changed(vec4 d, vec4 s) {
  vec4 r;
  float da = clamp(d.a, 0.0, 1.0), sa = clamp(s.a, 0.0, 1.0);
  if (mode == 0) r = s + d * (1.0 - sa);
  else if (mode == 1) r = min(s + d, 1.0);
  else if (mode < 13) r = vec4(mixed(d.r, s.r, da, sa), mixed(d.g, s.g, da, sa), mixed(d.b, s.b, da, sa), sa + da - sa * da);
  else if (mode == 13) r = s * da + d * (1.0 - sa);
  else if (mode == 14) r = d * sa;
  else if (mode == 15) r = d * (1.0 - sa);
  else if (sa <= 0.0) r = d;
  else if (da <= 0.0) r = s;
  else {
    vec3 top = clamp(s.rgb / sa, 0.0, 1.0), b = clamp(d.rgb / da, 0.0, 1.0), c;
    if (mode == 25) c = with_lum(with_sat(top, sat(b)), lum(b));
    else if (mode == 26) c = with_lum(with_sat(b, sat(top)), lum(b));
    else if (mode == 27) c = with_lum(top, lum(b));
    else if (mode == 28) c = with_lum(b, lum(top));
    else if (mode == 17) c = lum(top) < lum(b) ? top : b;
    else if (mode == 18) c = lum(top) > lum(b) ? top : b;
    else c = vec3(channel(b.r, top.r), channel(b.g, top.g), channel(b.b, top.b));
    float a = sa + da - sa * da;
    r = vec4(clamp(s.rgb * (1.0 - da) + d.rgb * (1.0 - sa) + sa * da * c, 0.0, a), a);
  }
  return r - d;
}
float cut(int k, ivec2 at) { return texelFetch(cutter, at + by.xy + ivec2(k % by.z, k / by.z) * tile, 0).a; }
void main() {
  ivec2 here = ivec2(gl_FragCoord.xy), at = here - from;
  vec4 d = mode >= 0 ? texelFetch(under, here, 0) : vec4(0.0), sum = vec4(0.0);
  float all = 1.0;
  if (cutting == 1) {
    all = 0.0;
    for (int k = 0; k < by.w; ++k) all += cut(k, at);
    all *= byMuch;
    if (inverted != 0) all = 1.0 - all;
  }
  for (int k = 0; k < own.w; ++k) {
    vec4 s = texelFetch(moments, at + own.xy + ivec2(k % own.z, k / own.z) * tile, 0);
    if (s == vec4(0.0)) continue;
    if (cutting == 2) all = inverted != 0 ? 1.0 - cut(k, at) : cut(k, at);
    s *= all;
    sum += apart != 0 ? changed(d, s) : s;
  }
  sum *= much;
  if (mode >= 0 && apart == 0) sum = changed(d, sum);
  color = sum;
  left = vec4(sum.rgb + (1.0 - sum.a), 1.0);
}";

/// White everywhere: what is there held to it.
const WHITE: &str = "#version 330 core
out vec4 color;
void main(){ color = vec4(1.0); }";

/// The frame in eight bits, each channel the nearest of its 256 steps.
const BYTES: &str = "#version 330 core
uniform sampler2D picture;
out vec4 color;
void main(){
  vec4 p = clamp(texelFetch(picture, ivec2(gl_FragCoord.xy), 0), 0.0, 1.0);
  color = floor(vec4(min(p.rgb, p.a), p.a) * 255.0 + 0.5) / 255.0;
}";

/// Numbers the shaders read, a few at a time.
pub(crate) struct Table {
    buffer: glow::Buffer,
    texture: glow::Texture,
    kind: u32,
}

impl Table {
    pub(crate) unsafe fn new(gl: &Gl, kind: u32) -> Result<Table, String> {
        unsafe { Ok(Table { buffer: gl.create_buffer()?, texture: gl.create_texture()?, kind }) }
    }

    pub(crate) unsafe fn fill<T: Copy + Default>(&self, gl: &Gl, rows: &[T], most: usize) -> Result<(), String> {
        if rows.len() > most {
            return Err(crate::TOO_MUCH.into());
        }
        unsafe {
            let none = [T::default()];
            let rows = if rows.is_empty() { &none[..] } else { rows };
            let bytes = std::slice::from_raw_parts(rows.as_ptr().cast::<u8>(), std::mem::size_of_val(rows));
            gl.bind_buffer(glow::TEXTURE_BUFFER, Some(self.buffer));
            gl.buffer_data_u8_slice(glow::TEXTURE_BUFFER, bytes, glow::STREAM_DRAW);
            gl.bind_texture(glow::TEXTURE_BUFFER, Some(self.texture));
            gl.tex_buffer(glow::TEXTURE_BUFFER, self.kind, Some(self.buffer));
            gl.bind_buffer(glow::TEXTURE_BUFFER, None);
        }
        Ok(())
    }

    /// The same of rows that lie apart, `all` of them together.
    pub(crate) unsafe fn fill_with<'a, T: Copy + Default + 'a>(&self, gl: &Gl, parts: impl Iterator<Item = &'a [T]>, all: usize, most: usize) -> Result<(), String> {
        if all > most {
            return Err(crate::TOO_MUCH.into());
        }
        let bytes = all.max(1) * size_of::<T>();
        unsafe {
            gl.bind_buffer(glow::TEXTURE_BUFFER, Some(self.buffer));
            gl.buffer_data_size(glow::TEXTURE_BUFFER, bytes as i32, glow::STREAM_DRAW);
            // (Memory of its own just now: nothing reads it yet.)
            let to = gl.map_buffer_range(glow::TEXTURE_BUFFER, 0, bytes as i32, glow::MAP_WRITE_BIT | glow::MAP_INVALIDATE_BUFFER_BIT | glow::MAP_UNSYNCHRONIZED_BIT);
            if to.is_null() {
                gl.bind_buffer(glow::TEXTURE_BUFFER, None);
                return Err("the card gave no memory for its numbers".into());
            }
            let mut left = all;
            let mut at = to.cast::<T>();
            for part in parts {
                let many = part.len().min(left);
                std::ptr::copy_nonoverlapping(part.as_ptr(), at, many);
                (at, left) = (at.add(many), left - many);
            }
            gl.unmap_buffer(glow::TEXTURE_BUFFER);
            gl.bind_texture(glow::TEXTURE_BUFFER, Some(self.texture));
            gl.tex_buffer(glow::TEXTURE_BUFFER, self.kind, Some(self.buffer));
            gl.bind_buffer(glow::TEXTURE_BUFFER, None);
        }
        Ok(())
    }

    pub(crate) unsafe fn read(&self, gl: &Gl, unit: u32) {
        unsafe {
            gl.active_texture(glow::TEXTURE0 + unit);
            gl.bind_texture(glow::TEXTURE_BUFFER, Some(self.texture));
        }
    }
}

/// A picture drawn into, of the size asked for or larger.
pub(crate) struct Target {
    pub(crate) texture: glow::Texture,
    pub(crate) fbo: glow::Framebuffer,
    size: (i32, i32),
    inner: u32,
}

impl Target {
    pub(crate) unsafe fn new(gl: &Gl, inner: u32) -> Result<Target, String> {
        unsafe { Ok(Target { texture: gl.create_texture()?, fbo: gl.create_framebuffer()?, size: (0, 0), inner }) }
    }

    /// Whether it had to be made anew.
    pub(crate) unsafe fn room(&mut self, gl: &Gl, held: &mut Pictures, width: i32, height: i32) -> Result<bool, String> {
        if self.size.0 >= width && self.size.1 >= height {
            return Ok(false);
        }
        let size = (width.max(self.size.0), height.max(self.size.1));
        unsafe {
            gl.delete_texture(self.texture);
            held.given_back(self.bytes());
            self.size = size;
            let bytes = self.bytes();
            self.size = (0, 0);
            if let Err(why) = held.room_for(gl, bytes) {
                self.texture = gl.create_texture()?;
                return Err(why);
            }
            self.texture = plain_texture(gl, self.inner, size)?;
            self.size = size;
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(self.fbo));
            gl.framebuffer_texture_2d(glow::FRAMEBUFFER, glow::COLOR_ATTACHMENT0, glow::TEXTURE_2D, Some(self.texture), 0);
            if gl.check_framebuffer_status(glow::FRAMEBUFFER) != glow::FRAMEBUFFER_COMPLETE {
                self.size = (0, 0);
                return Err("the card cannot draw into float pictures".into());
            }
        }
        Ok(true)
    }

    fn bytes(&self) -> usize {
        let pixel = match self.inner {
            glow::RGBA32F => 16,
            glow::RGBA16F => 8,
            _ => 4,
        };
        self.size.0 as usize * self.size.1 as usize * pixel
    }

    /// Given back where it takes more bytes than `most`.
    pub(crate) unsafe fn trim(&mut self, gl: &Gl, held: &mut Pictures, most: usize) {
        if self.bytes() <= most {
            return;
        }
        unsafe {
            gl.delete_texture(self.texture);
            held.given_back(self.bytes());
            self.size = (0, 0);
            if let Ok(texture) = gl.create_texture() {
                self.texture = texture;
            }
        }
    }
}

/// The most bytes one of the pictures a frame is drawn in keeps with nothing asked for.
pub(crate) const KEPT: usize = 40 << 20;

pub(crate) struct Stage {
    vao: glow::VertexArray,
    picture: Named,
    plot: Named,
    /// Those of things in the light, by how it falls on them and whether they are
    /// plots.
    lit: HashMap<(lit::Kind, bool), Named>,
    put: Named,
    white: Named,
    bytes: Named,
    things: Table,
    spots: Table,
    plots: Table,
    lines: Table,
    ramps: Table,
    /// The numbers of the light on each thing; the pictures all round, and the
    /// maps of what stands in the light's way: planes, solids.
    light: glow::Buffer,
    around: Table,
    flat: Table,
    solid: Table,
    /// The frame; moments side by side; moments added up; the sum of more than
    /// a sheet holds; what a blend changes.
    frame: Target,
    sheet: Target,
    added: Target,
    total: Target,
    change: Target,
    down: Target,
    /// What a frame that stays on the card is drawn through.
    out: glow::Framebuffer,
    /// The most pixels a side a picture may have, and the most fours of numbers
    /// a table holds.
    limit: i32,
    table: usize,
}

/// The frame under way.
struct Frame<'a> {
    width: i32,
    height: i32,
    work: &'a Worked,
    /// The textures of its pictures, and where each holds anything, where that is known.
    pictures: Vec<glow::Texture>,
    noted: Vec<Option<Noted>>,
}

/// The program of pictures, or of plots, `kind` of light on them.
unsafe fn thing_program(gl: &Gl, plots: bool, kind: Option<&lit::Kind>) -> Result<Named, String> {
    let (vertex, fragment) = if plots { (PLOT_VERTEX, PLOT_FRAGMENT) } else { (PICTURE_VERTEX, PICTURE_FRAGMENT) };
    let lights = kind.map_or_else(String::new, |kind| ["#define LIT\n", &kind.shader()].concat());
    let fragment = ["#version 330 core\n", &lights, THING, fragment].concat();
    unsafe {
        let named = Named::new(gl, &[(glow::VERTEX_SHADER, &vertex.replace("ROWS", &ROWS.to_string())), (glow::FRAGMENT_SHADER, &fragment)], &[&READ[..], &TOLD].concat())?;
        if kind.is_some() {
            if let Some(block) = gl.get_uniform_block_index(named.program, "Light") {
                gl.uniform_block_binding(named.program, block, 0);
            }
        }
        Ok(named)
    }
}

/// What the shaders of things read, each from the unit of its place here.
const READ: [&str; 10] = ["picture", "notes", "things", "spots", "plots", "lines", "ramps", "around", "flatMaps", "solidMaps"];
const TOLD: [&str; 4] = ["first", "size", "noted", "cells"];

/// How something is added to what is there, and laid over it.
const ADDED: [u32; 4] = [glow::ONE, glow::ONE, glow::ONE, glow::ONE];
const OVER: [u32; 4] = [glow::ONE, glow::ONE_MINUS_SRC_ALPHA, glow::ONE, glow::ONE_MINUS_SRC_ALPHA];

/// How the card blends what it draws with what is there by itself
/// (`Blend::by_itself`): so much of the one and of the other, their colours'
/// and their alphas'. The same sums as in the shader.
fn how(blend: Blend) -> [u32; 4] {
    match blend {
        Blend::Plus => ADDED,
        Blend::Multiply => [glow::ONE_MINUS_DST_ALPHA, glow::SRC1_COLOR, glow::ONE, glow::ONE_MINUS_SRC_ALPHA],
        Blend::Screen => [glow::ONE, glow::ONE_MINUS_SRC_COLOR, glow::ONE, glow::ONE_MINUS_SRC_ALPHA],
        Blend::Exclusion => [glow::ONE_MINUS_DST_COLOR, glow::ONE_MINUS_SRC_COLOR, glow::ONE, glow::ONE_MINUS_SRC_ALPHA],
        Blend::Atop => [glow::DST_ALPHA, glow::ONE_MINUS_SRC_ALPHA, glow::DST_ALPHA, glow::ONE_MINUS_SRC_ALPHA],
        Blend::KeepIn => [glow::ZERO, glow::SRC_ALPHA, glow::ZERO, glow::SRC_ALPHA],
        Blend::CutOut => [glow::ZERO, glow::ONE_MINUS_SRC_ALPHA, glow::ZERO, glow::ONE_MINUS_SRC_ALPHA],
        _ => OVER,
    }
}

pub(crate) fn united(a: [u32; 4], b: [u32; 4]) -> [u32; 4] {
    [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])]
}

impl Stage {
    /// # Safety
    /// `gl` is current on this thread, here and in what follows.
    pub(crate) unsafe fn new(gl: &Gl) -> Result<Stage, String> {
        let put = [PUT_HEAD, BLENDS, PUT_MAIN].concat();
        unsafe {
            let able = Able::of(gl);
            // (Forty-eight parts of a whole added in half floats would not come to it. Where
            // the card adds nothing to whole ones there are never that many: worked.rs.)
            let sums = if able.sums { glow::RGBA32F } else { glow::RGBA16F };
            Ok(Stage {
                vao: gl.create_vertex_array()?,
                picture: thing_program(gl, false, None)?,
                plot: thing_program(gl, true, None)?,
                lit: HashMap::new(),
                put: Named::new(gl, &[(glow::VERTEX_SHADER, NOTHING), (glow::FRAGMENT_SHADER, &put)], &["under", "moments", "cutter", "from", "tile", "own", "by", "cutting", "inverted", "byMuch", "much", "mode", "apart"])?,
                white: Named::new(gl, &[(glow::VERTEX_SHADER, NOTHING), (glow::FRAGMENT_SHADER, WHITE)], &[])?,
                bytes: Named::new(gl, &[(glow::VERTEX_SHADER, NOTHING), (glow::FRAGMENT_SHADER, BYTES)], &["picture"])?,
                things: Table::new(gl, glow::RGBA32F)?,
                spots: Table::new(gl, glow::RG32UI)?,
                plots: Table::new(gl, glow::RGBA32F)?,
                lines: Table::new(gl, glow::RGBA32F)?,
                ramps: Table::new(gl, glow::RGBA32F)?,
                light: gl.create_buffer()?,
                around: Table::new(gl, glow::RGBA32F)?,
                flat: Table::new(gl, glow::RGBA32UI)?,
                solid: Table::new(gl, glow::R32F)?,
                frame: Target::new(gl, glow::RGBA16F)?,
                sheet: Target::new(gl, glow::RGBA16F)?,
                added: Target::new(gl, sums)?,
                total: Target::new(gl, sums)?,
                change: Target::new(gl, glow::RGBA16F)?,
                down: Target::new(gl, glow::RGBA8)?,
                out: gl.create_framebuffer()?,
                limit: gl.get_parameter_i32(glow::MAX_TEXTURE_SIZE),
                table: able.table,
            })
        }
    }

    /// The frame asked for, `width` x `height` (premultiplied RGBA8, rows top
    /// down), clear to begin with: it stays on the card as `into`, or comes down
    /// in what is given back.
    #[allow(clippy::too_many_arguments)]
    pub(crate) unsafe fn begin(&mut self, gl: &Gl, held: &mut Pictures, packs: &mut Packs, work: &Worked, width: i32, height: i32, into: Option<&Arc<Still>>) -> Result<(Option<Pack>, Spent), String> {
        let began = std::time::Instant::now();
        if [width, height, work.sheet[0], work.sheet[1], work.added[0], work.added[1]].iter().any(|v| *v > self.limit) || width <= 0 || height <= 0 {
            return Err("a frame the card cannot hold".into());
        }
        held.next();
        unsafe {
            gl.pixel_store_i32(glow::UNPACK_ALIGNMENT, 4);
            gl.pixel_store_i32(glow::PACK_ALIGNMENT, 4);
            gl.pixel_store_i32(glow::UNPACK_ROW_LENGTH, 0);
            for off in [glow::BLEND, glow::DEPTH_TEST, glow::SCISSOR_TEST, glow::DITHER, glow::FRAMEBUFFER_SRGB, glow::CULL_FACE] {
                gl.disable(off);
            }
            gl.bind_vertex_array(Some(self.vao));
            gl.blend_equation(glow::FUNC_ADD);
            let whole = [width, height];
            let puts = |to: Into| work.ops.iter().any(|op| matches!(op, Op::Put(put) if put.into == to));
            let needed = [
                (&mut self.frame, whole),
                (&mut self.sheet, work.sheet),
                (&mut self.added, work.added),
                (&mut self.total, if puts(Into::Total) { whole } else { [0; 2] }),
                (&mut self.change, if puts(Into::Change) { whole } else { [0; 2] }),
                (&mut self.down, if into.is_none() { whole } else { [0; 2] }),
            ];
            for (target, [w, h]) in needed {
                if w > 0 && h > 0 {
                    // (Grown by large steps: made anew it takes the card long.)
                    let step = |v: i32| if [w, h] == whole { v } else { (v + 255) / 256 * 256 }.min(self.limit);
                    target.room(gl, held, step(w), step(h))?;
                }
            }
            let mut frame = Frame { width, height, work, pictures: Vec::with_capacity(work.pictures.len()), noted: Vec::new() };
            let (sent, pictures) = self.send(gl, held, &mut frame)?;
            let sending = began.elapsed().as_secs_f64() * 1000.0;
            frame.noted = held.look(gl, &work.pictures);
            self.clear(gl, &self.frame, [0, 0, width as u32, height as u32], false);
            for op in &work.ops {
                self.act(gl, &frame, op);
            }
            gl.disable(glow::BLEND);
            let made = match into {
                Some(_) => {
                    let texture = held.texture(gl, (width, height))?;
                    gl.bind_framebuffer(glow::FRAMEBUFFER, Some(self.out));
                    gl.framebuffer_texture_2d(glow::FRAMEBUFFER, glow::COLOR_ATTACHMENT0, glow::TEXTURE_2D, Some(texture), 0);
                    Some(texture)
                }
                None => {
                    gl.bind_framebuffer(glow::FRAMEBUFFER, Some(self.down.fbo));
                    None
                }
            };
            gl.only(width, height);
            gl.viewport(0, 0, width, height);
            gl.use_program(Some(self.bytes.program));
            self.bytes.int(gl, "picture", 0);
            gl.active_texture(glow::TEXTURE0);
            gl.bind_texture(glow::TEXTURE_2D, Some(self.frame.texture));
            gl.draw_arrays(glow::TRIANGLES, 0, 3);
            let pack = match made {
                Some(_) => {
                    gl.framebuffer_texture_2d(glow::FRAMEBUFFER, glow::COLOR_ATTACHMENT0, glow::TEXTURE_2D, None, 0);
                    None
                }
                None => Some(packs.ask(gl, (width, height), false)?),
            };
            gl.bind_framebuffer(glow::FRAMEBUFFER, None);
            if let (Some(still), Some(texture)) = (into, made) {
                held.made(still, texture);
            }
            let whole = began.elapsed().as_secs_f64() * 1000.0;
            Ok((pack, Spent { waited: 0.0, sending, asking: whole - sending, coming: 0.0, sent, pictures, things: work.things }))
        }
    }

    unsafe fn act(&self, gl: &Gl, frame: &Frame, op: &Op) {
        unsafe {
            match op {
                // (Made clear all over, all of it would be written again, however
                // little of it is used.)
                Op::Sheet(draws, [w, h]) => {
                    self.clear(gl, &self.sheet, [0, 0, *w as u32, *h as u32], true);
                    self.draw(gl, frame, draws.clone(), (*w, *h), OVER);
                }
                Op::Added(draws, [w, h]) => {
                    self.clear(gl, &self.added, [0, 0, *w as u32, *h as u32], true);
                    self.draw(gl, frame, draws.clone(), (*w, *h), ADDED);
                }
                Op::Frame(draws, blend, b) => {
                    gl.bind_framebuffer(glow::FRAMEBUFFER, Some(self.frame.fbo));
                    self.draw(gl, frame, draws.clone(), (frame.width, frame.height), how(*blend));
                    if *blend == Blend::Plus {
                        self.hold_to_white(gl, frame, *b);
                    }
                }
                Op::Total(b) => self.clear(gl, &self.total, *b, false),
                Op::Put(put) => self.put(gl, frame, put),
            }
        }
    }

    /// Tiles put where they go.
    unsafe fn put(&self, gl: &Gl, frame: &Frame, put: &Put) {
        let b = put.onto.map(|v| v as i32);
        let (w, h) = (b[2] - b[0], b[3] - b[1]);
        let of = |of: Of| match of {
            Of::Sheet => self.sheet.texture,
            Of::Added => self.added.texture,
            Of::Total => self.total.texture,
            Of::Change => self.change.texture,
        };
        let whole = (frame.width, frame.height);
        let (target, size, at, blending) = match put.into {
            Into::Frame(blend) => (&self.frame, whole, [b[0], b[1]], Some(how(blend))),
            Into::Frames => (&self.frame, whole, [b[0], b[1]], Some(ADDED)),
            Into::Added(at) => (&self.added, self.added.size, at, Some(ADDED)),
            Into::Total => (&self.total, whole, [b[0], b[1]], Some(ADDED)),
            Into::Change => (&self.change, whole, [b[0], b[1]], None),
        };
        let mode = put.blend.map_or(-1, |(blend, _)| blend as i32);
        unsafe {
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(target.fbo));
            gl.viewport(0, 0, size.0, size.1);
            gl.enable(glow::SCISSOR_TEST);
            gl.scissor(at[0], at[1], w, h);
            match blending {
                Some([a, b, c, d]) => {
                    gl.enable(glow::BLEND);
                    gl.blend_func_separate(a, b, c, d);
                }
                None => gl.disable(glow::BLEND),
            }
            let to = &self.put;
            gl.use_program(Some(to.program));
            to.int(gl, "under", 0);
            to.int(gl, "moments", 1);
            to.int(gl, "cutter", 2);
            to.two_ints(gl, "from", (at[0], at[1]));
            to.two_ints(gl, "tile", (w, h));
            let tiles = put.tiles;
            gl.uniform_4_i32(to.at.get("own"), tiles.at[0], tiles.at[1], tiles.across, tiles.many);
            to.int(gl, "cutting", put.cut.map_or(0, |cut| if cut.each { 2 } else { 1 }));
            if let Some(cut) = put.cut {
                gl.uniform_4_i32(to.at.get("by"), cut.tiles.at[0], cut.tiles.at[1], cut.tiles.across, cut.tiles.many);
                gl.uniform_1_f32(to.at.get("byMuch"), cut.much);
                to.int(gl, "inverted", i32::from(cut.inverted));
            }
            gl.uniform_1_f32(to.at.get("much"), put.much);
            to.int(gl, "mode", mode);
            to.int(gl, "apart", put.blend.map_or(0, |(_, apart)| i32::from(apart)));
            let read = [(0, put.blend.map(|_| self.frame.texture)), (1, Some(of(tiles.of))), (2, put.cut.map(|cut| of(cut.tiles.of)))];
            for (unit, texture) in read {
                gl.active_texture(glow::TEXTURE0 + unit);
                gl.bind_texture(glow::TEXTURE_2D, texture);
            }
            gl.draw_arrays(glow::TRIANGLES, 0, 3);
            // (Not read while they are next drawn into.)
            for (unit, _) in read {
                gl.active_texture(glow::TEXTURE0 + unit);
                gl.bind_texture(glow::TEXTURE_2D, None);
            }
            gl.disable(glow::SCISSOR_TEST);
            if put.into == Into::Frame(Blend::Plus) {
                self.hold_to_white(gl, frame, put.onto);
            }
        }
    }

    /// Nothing in box `b` of the frame brighter than white: what was added to
    /// it may have been.
    unsafe fn hold_to_white(&self, gl: &Gl, frame: &Frame, b: [u32; 4]) {
        unsafe {
            gl.viewport(0, 0, frame.width, frame.height);
            gl.enable(glow::SCISSOR_TEST);
            gl.scissor(b[0] as i32, b[1] as i32, (b[2] - b[0]) as i32, (b[3] - b[1]) as i32);
            gl.enable(glow::BLEND);
            gl.blend_equation(glow::MIN);
            gl.use_program(Some(self.white.program));
            gl.draw_arrays(glow::TRIANGLES, 0, 3);
            gl.blend_equation(glow::FUNC_ADD);
            gl.disable(glow::SCISSOR_TEST);
        }
    }

    /// A box of a target made clear: what is drawn into next. `only`: no more of the target
    /// than that is used, from its first pixel on.
    unsafe fn clear(&self, gl: &Gl, target: &Target, b: [u32; 4], only: bool) {
        unsafe {
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(target.fbo));
            if only {
                gl.only(b[2] as i32, b[3] as i32);
            }
            gl.enable(glow::SCISSOR_TEST);
            gl.scissor(b[0] as i32, b[1] as i32, (b[2] - b[0]) as i32, (b[3] - b[1]) as i32);
            gl.clear_color(0.0, 0.0, 0.0, 0.0);
            gl.clear(glow::COLOR_BUFFER_BIT);
            gl.disable(glow::SCISSOR_TEST);
        }
    }

    /// What the frame's things are made of sent to the card: their pictures,
    /// their lines, and what the shaders are to know of each. How many bytes
    /// of pictures went up, and how many of them.
    unsafe fn send(&mut self, gl: &Gl, held: &mut Pictures, frame: &mut Frame) -> Result<(usize, usize), String> {
        let (mut sent, mut pictures) = (0, 0);
        let work = frame.work;
        unsafe {
            for (picture, _) in &work.pictures {
                let before = sent;
                frame.pictures.push(held.keep(gl, picture, &mut sent)?);
                pictures += usize::from(sent > before);
            }
            self.things.fill(gl, &work.rows, self.table)?;
            self.spots.fill(gl, &work.spots, self.table)?;
            self.plots.fill(gl, &work.plots, self.table)?;
            self.lines.fill(gl, &work.lines, self.table.min(COUNTED))?;
            self.ramps.fill(gl, &work.ramps, self.table)?;
            let lights = &work.lights;
            if !lights.blocks.is_empty() {
                for (kind, plots) in work.draws.iter().filter_map(|d| Some((&lights.kinds[lights.blocks[d.lit? as usize].kind], d.picture.is_none()))) {
                    if !self.lit.contains_key(&(kind.clone(), plots)) {
                        self.lit.insert((kind.clone(), plots), thing_program(gl, plots, Some(kind))?);
                    }
                }
                gl.bind_buffer(glow::UNIFORM_BUFFER, Some(self.light));
                gl.buffer_data_u8_slice(glow::UNIFORM_BUFFER, std::slice::from_raw_parts(lights.rows.as_ptr().cast::<u8>(), std::mem::size_of_val(&lights.rows[..])), glow::STREAM_DRAW);
                gl.bind_buffer(glow::UNIFORM_BUFFER, None);
                self.around.fill(gl, &lights.around, self.table.min(COUNTED))?;
                self.flat.fill(gl, &lights.flat, lit::most_bytes(self.table))?;
                self.solid.fill(gl, &lights.solid, self.table.min(COUNTED))?;
            }
        }
        Ok((sent, pictures))
    }

    /// Nothing has been asked for a while: what is held much of given back, any that takes
    /// more bytes than `most`.
    pub(crate) unsafe fn trim(&mut self, gl: &Gl, held: &mut Pictures, most: usize) {
        for target in [&mut self.frame, &mut self.sheet, &mut self.added, &mut self.total, &mut self.change, &mut self.down] {
            unsafe { target.trim(gl, held, most) };
        }
    }

    /// Draws of the frame, in turn, into what is bound, `size` large: each put
    /// on what is there as `how` has it.
    unsafe fn draw(&self, gl: &Gl, frame: &Frame, draws: std::ops::Range<usize>, size: (i32, i32), how: [u32; 4]) {
        if draws.is_empty() {
            return;
        }
        unsafe {
            gl.viewport(0, 0, size.0, size.1);
            gl.enable(glow::BLEND);
            gl.blend_func_separate(how[0], how[1], how[2], how[3]);
            for (unit, table) in [(2, &self.things), (3, &self.spots), (4, &self.plots), (5, &self.lines), (6, &self.ramps)] {
                table.read(gl, unit);
            }
            let lights = &frame.work.lights;
            if frame.work.draws[draws.clone()].iter().any(|d| d.lit.is_some()) {
                for (unit, table) in [(7, &self.around), (8, &self.flat), (9, &self.solid)] {
                    table.read(gl, unit);
                }
            }
            gl.active_texture(glow::TEXTURE0);
            let mut using = None;
            let draws = &frame.work.draws[draws];
            let mut next = 0;
            while let Some(draw) = draws.get(next) {
                next += 1;
                let noted = draw.picture.and_then(|picture| *frame.noted.get(picture as usize)?);
                // (Kept apart for their cells alone, they go together where each is drawn whole.)
                let mut spots = draw.spots.clone();
                while let Some(more) = draws.get(next).filter(|d| noted.is_none() && d.picture == draw.picture && d.lit == draw.lit && d.spots.start == spots.end) {
                    (spots.end, next) = (more.spots.end, next + 1);
                }
                let (plots, block) = (draw.picture.is_none(), draw.lit.map(|lit| lights.blocks[lit as usize]));
                let kind = (plots, block.map(|b| b.kind));
                let own = block.and_then(|b| self.lit.get(&(lights.kinds[b.kind].clone(), plots)));
                let to = own.unwrap_or(if plots { &self.plot } else { &self.picture });
                if using != Some(kind) {
                    using = Some(kind);
                    gl.use_program(Some(to.program));
                    for (name, unit) in READ.into_iter().zip(0..) {
                        if to.at.contains_key(name) {
                            to.int(gl, name, unit);
                        }
                    }
                    to.two(gl, "size", size);
                }
                let mut cells = 1;
                if let Some(picture) = draw.picture {
                    let texture = if picture == THE_SHEET { self.sheet.texture } else { frame.pictures[picture as usize] };
                    gl.bind_texture(glow::TEXTURE_2D, Some(texture));
                    if let Some(noted) = noted {
                        cells = draw.cells.max(1) as i32;
                        gl.uniform_4_i32(to.at.get("noted"), noted.many.0, noted.many.1, noted.block, 0);
                        gl.active_texture(glow::TEXTURE1);
                        gl.bind_texture(glow::TEXTURE_2D, Some(noted.texture));
                        gl.active_texture(glow::TEXTURE0);
                    }
                    to.int(gl, "cells", cells);
                }
                if let Some(b) = block {
                    let bytes = |rows: usize| (rows * 16) as i32;
                    gl.bind_buffer_range(glow::UNIFORM_BUFFER, 0, Some(self.light), bytes(b.from), bytes(b.rows));
                }
                to.int(gl, "first", spots.start as i32);
                gl.draw_arrays_instanced(glow::TRIANGLE_STRIP, 0, 4, spots.len() as i32 * cells);
            }
            gl.bind_texture(glow::TEXTURE_2D, None);
        }
    }
}
