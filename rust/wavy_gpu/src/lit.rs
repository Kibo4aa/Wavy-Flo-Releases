//! Light on a thing as the card draws it (wavy_core's lights.rs, sum for sum).
//!
//! The processor lights a layer after it is drawn: once for every moment of the
//! shutter, over all the pixels it covers, on a grid it then blends between. Here
//! a thing is lit where it is drawn, at each pixel the frame has of it and at no
//! other. Which way a pixel looks onto the layer's plane is what its fog knows as
//! well; the lamps of a moment, and what stands in their way, are told the card
//! once for all the things they fall on.

use std::collections::HashMap;
use std::sync::Arc;

/// The scene's lamps at one moment, and where the camera is.
#[derive(Clone, Debug, Default)]
pub struct Lamps {
    pub eye: [f32; 3],
    pub lamps: Vec<Lamp>,
}

/// One of them: its kind and its falloff as wavy_core counts them.
#[derive(Clone, Debug)]
pub struct Lamp {
    pub kind: i32,
    pub falloff: i32,
    pub colour: [f32; 3],
    pub position: [f32; 3],
    pub direction: [f32; 3],
    /// The cosines a spot's cone ends and is whole at.
    pub cone: [f32; 2],
    pub radius: f32,
    pub reach: f32,
    pub darkness: f32,
    /// What is left of the light where a shadow is whole; how soft one is right
    /// behind what throws it, and how much softer for every unit farther.
    pub shadow: [f32; 3],
    pub softness: f32,
    pub diffusion: f32,
    pub casters: Vec<Caster>,
    pub around: Option<Around>,
}

/// An Environment light's picture, and the scene's ways into its own, rows of a
/// 3 x 3.
#[derive(Clone, Debug)]
pub struct Around {
    pub map: Arc<Environment>,
    pub turned: [f32; 9],
}

#[derive(Clone, Debug, Default)]
pub struct Environment {
    pub diffuse: [[f32; 3]; 9],
    /// The picture at three blurs, the sharpest first: how many across and down.
    pub levels: [([i32; 2], Vec<[f32; 3]>); 3],
}

/// A layer that stands in a lamp's way.
#[derive(Clone, Debug)]
pub struct Caster {
    /// Its number: it throws no shadow on itself.
    pub layer: i32,
    pub opacity: f32,
    pub shade: Shade,
}

#[derive(Clone, Debug)]
pub enum Shade {
    /// A plane: how much of it is there, a byte each, `to_local` the scene into
    /// its own space, rows of a 4 x 4 without the third.
    Flat { map: Arc<Vec<u8>>, size: [i32; 2], corner: [f32; 2], resolution: f32, to_local: [[f32; 4]; 3], normal: [f32; 3], point: [f32; 3] },
    /// A plane at every softness its shadow may have, the sharpest first, all in
    /// the same bytes; `units` of its own to one of the scene's.
    Soft { bytes: Arc<Vec<u8>>, maps: Vec<Softness>, to_local: [[f32; 4]; 3], normal: [f32; 3], point: [f32; 3], units: f32 },
    /// A solid: how near the lamp it is, `size` by `size`.
    Solid { depth: Arc<Vec<f32>>, size: i32, parallel: bool, eye: [f32; 3], ahead: [f32; 3], right: [f32; 3], up: [f32; 3], focal: f32, middle: f32, spread: f32, bias: f32 },
}

/// One of a plane's maps: where it begins in its bytes (at a multiple of 16), how
/// large it is and where it lies, and how far it is blurred.
#[derive(Clone, Copy, Debug)]
pub struct Softness {
    pub from: usize,
    pub size: [i32; 2],
    pub corner: [f32; 2],
    pub resolution: f32,
    pub radius: f32,
}

/// What shows of a thing the lamps fall on: all of it, lit; only the shadows on
/// it, in their own colour; or itself, unlit, as far as they darken it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Shows {
    Lit,
    Shadows,
    InShadow,
}

impl Lamps {
    /// The most fours of numbers a thing in their light may have: eight of its
    /// own, no more than seven for a lamp and seven for each of its casters.
    pub const MOST: usize = 4096;
}

/// How the light falls on a thing.
#[derive(Clone, Debug)]
pub struct Lit {
    pub lamps: Arc<Lamps>,
    /// A pixel (x, y, 1) of the frame, counted from the corner of the box the
    /// thing is drawn in, to its own plane, rows of a 3 x 3.
    pub back: [f32; 9],
    /// The plane in the scene: its corner, where one across and one down take it,
    /// and the way it faces.
    pub corner: [f32; 3],
    pub across: [f32; 3],
    pub down: [f32; 3],
    pub normal: [f32; 3],
    pub shine: f32,
    pub gloss: f32,
    /// The layer's number.
    pub own: i32,
    pub shows: Shows,
}

/// What falls on a thing, whatever the numbers: each has a shader made for it,
/// in which every number is where the card has it at hand, and nothing is asked
/// at a pixel that is the same for all of them.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct Kind {
    lamps: Vec<Falls>,
    shines: bool,
    shows: Shows,
}

/// What one lamp is, and how many planes and solids stand in its way.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct Falls {
    kind: i32,
    falloff: i32,
    flats: usize,
    softs: usize,
    solids: usize,
    picture: bool,
    /// Whether its shadows have a colour.
    tints: bool,
}

/// Numbers a thing has besides its lamps', a lamp's, a picture's all round, a
/// plane's and a solid's, in fours.
const OWN: usize = 8;
const LAMP: usize = 5;
const TURNED: usize = 3;
const FLAT: usize = 7;
const SOLID: usize = 5;
/// Those of one thing begin at a multiple of so many.
pub(crate) const STEP: usize = 16;
/// The bytes of the maps the card reads at once (a table holds only so many of what
/// is read at once): a map begins at a multiple of so many.
const TOGETHER: usize = 16;

/// The most bytes there may be of them in a frame where a table holds so many rows:
/// as many as a weak card has room for beside all the rest.
pub(crate) fn most_bytes(table: usize) -> usize {
    table.saturating_mul(TOGETHER).min(128 << 20)
}

impl Falls {
    fn rows(&self) -> usize {
        LAMP + if self.picture { TURNED } else { 0 } + (self.flats + self.softs) * FLAT + self.solids * SOLID
    }
}

/// The light on one thing: its kind, and where its numbers are.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Block {
    pub(crate) kind: usize,
    pub(crate) from: usize,
    pub(crate) rows: usize,
}

/// What the shaders read of all of it: the numbers of each thing, those of the
/// pictures that are all round, and the maps.
#[derive(Default)]
pub(crate) struct Lists {
    pub(crate) kinds: Vec<Kind>,
    pub(crate) blocks: Vec<Block>,
    pub(crate) rows: Vec<[f32; 4]>,
    pub(crate) around: Vec<[f32; 4]>,
    pub(crate) flat: Vec<u8>,
    pub(crate) solid: Vec<f32>,
}

/// Which maps are in them already, and from where.
#[derive(Default)]
pub(crate) struct Known(HashMap<usize, f32>);

fn four(v: [f32; 3], w: f32) -> [f32; 4] {
    [v[0], v[1], v[2], w]
}

impl Lists {
    /// The light on a thing told: which of the blocks it is.
    pub(crate) fn thing(&mut self, lit: &Lit, known: &mut Known) -> u32 {
        self.rows.resize(self.rows.len().next_multiple_of(STEP), [0.0; 4]);
        let from = self.rows.len();
        let b = &lit.back;
        self.rows.extend([
            [b[0], b[1], b[2], lit.shine],
            [b[3], b[4], b[5], lit.gloss],
            [b[6], b[7], b[8], 0.0],
            four(lit.corner, 0.0),
            four(lit.across, 0.0),
            four(lit.down, 0.0),
            four(lit.normal, 0.0),
            four(lit.lamps.eye, 0.0),
        ]);
        let mut lamps = Vec::with_capacity(lit.lamps.lamps.len());
        for lamp in &lit.lamps.lamps {
            // (It throws no shadow on itself.)
            let others = || lamp.casters.iter().filter(|c| c.layer != lit.own);
            let around = lamp.around.as_ref();
            let at = around.map_or(0.0, |a| self.around(&a.map, known));
            self.rows.extend([
                four(lamp.colour, lamp.darkness),
                four(lamp.position, lamp.radius),
                four(lamp.direction, lamp.reach),
                [lamp.cone[0], lamp.cone[1], at, lamp.diffusion],
                four(lamp.shadow, lamp.softness),
            ]);
            if let Some(Around { turned: t, .. }) = around {
                self.rows.extend([[t[0], t[1], t[2], 0.0], [t[3], t[4], t[5], 0.0], [t[6], t[7], t[8], 0.0]]);
            }
            let mut falls = Falls { kind: lamp.kind, falloff: lamp.falloff, flats: 0, softs: 0, solids: 0, picture: around.is_some(), tints: lamp.shadow != [0.0; 3] };
            for caster in others() {
                let Shade::Flat { map, size, corner, resolution, to_local: [u, v, w], normal, point } = &caster.shade else { continue };
                let at = *known.0.entry(map.as_ptr() as usize).or_insert_with(|| self.bytes(map));
                self.rows.extend([[caster.opacity, at, size[0] as f32, size[1] as f32], *u, *v, *w, four(*normal, *resolution), four(*point, 0.0), [corner[0], corner[1], 0.0, 0.0]]);
                falls.flats += 1;
            }
            for caster in others() {
                let Shade::Soft { bytes, maps, to_local: [u, v, w], normal, point, units } = &caster.shade else { continue };
                // (Told where its maps are where those of the pictures all round are.)
                let at = *known.0.entry(bytes.as_ptr() as usize).or_insert_with(|| {
                    let from = self.bytes(bytes);
                    let at = self.around.len();
                    for m in maps {
                        self.around.extend([[from + (m.from / TOGETHER) as f32, m.size[0] as f32, m.size[1] as f32, m.radius], [m.corner[0], m.corner[1], m.resolution, 0.0]]);
                    }
                    at as f32
                });
                self.rows.extend([[caster.opacity, at, maps.len() as f32, 0.0], *u, *v, *w, four(*normal, *units), four(*point, 0.0), [0.0; 4]]);
                falls.softs += 1;
            }
            for caster in others() {
                let Shade::Solid { depth, size, parallel, eye, ahead, right, up, focal, middle, spread, bias } = &caster.shade else { continue };
                let at = *known.0.entry(depth.as_ptr() as usize).or_insert_with(|| {
                    self.solid.extend_from_slice(depth);
                    (self.solid.len() - depth.len()) as f32
                });
                let along = if *parallel { 1.0 } else { 0.0 };
                self.rows.extend([[caster.opacity, at, *spread, *bias], four(*eye, *size as f32), four(*ahead, along), four(*right, *focal), four(*up, *middle)]);
                falls.solids += 1;
            }
            lamps.push(falls);
        }
        let kind = Kind { lamps, shines: lit.shine > 0.0, shows: lit.shows };
        let which = self.kinds.iter().position(|k| *k == kind).unwrap_or_else(|| {
            self.kinds.push(kind);
            self.kinds.len() - 1
        });
        self.blocks.push(Block { kind: which, from, rows: self.rows.len() - from });
        self.blocks.len() as u32 - 1
    }

    /// A map of bytes put with the others: where it begins, in sixteens of them --
    /// a number that is told whole however many there are.
    fn bytes(&mut self, map: &[u8]) -> f32 {
        let from = self.flat.len();
        self.flat.extend_from_slice(map);
        self.flat.resize(self.flat.len().next_multiple_of(TOGETHER), 0);
        (from / TOGETHER) as f32
    }

    fn around(&mut self, map: &Arc<Environment>, known: &mut Known) -> f32 {
        *known.0.entry(Arc::as_ptr(map) as usize).or_insert_with(|| {
            let from = self.around.len();
            self.around.extend(map.diffuse.iter().map(|c| four(*c, 0.0)));
            let mut at = from + 9 + 3;
            for (size, pixels) in &map.levels {
                self.around.push([size[0] as f32, size[1] as f32, at as f32, 0.0]);
                at += pixels.len();
            }
            for (_, pixels) in &map.levels {
                self.around.extend(pixels.iter().map(|c| four(*c, 0.0)));
            }
            from as f32
        })
    }
}

impl Kind {
    /// `lighted`: a thing's colour at a pixel as the lamps have it, `at` the pixel
    /// counted from the corner of the thing's box.
    pub(crate) fn shader(&self) -> String {
        let rows = OWN + self.lamps.iter().map(Falls::rows).sum::<usize>();
        let mut text = format!("layout(std140) uniform Light {{ vec4 l[{rows}]; }};{LIBRARY}");
        text.push_str(LIGHTED);
        let mut at = OWN;
        for lamp in &self.lamps {
            text.push_str(&self.falls(lamp, at));
            at += lamp.rows();
        }
        text.push_str(match self.shows {
            Shows::Shadows => "return reaching > 1e-6 ? seen.a * clamp(vec4(tint, held) / reaching, 0.0, 1.0) : vec4(0.0);\n}\n",
            Shows::InShadow => "return seen * (reaching > 1e-6 ? clamp(held / reaching, 0.0, 1.0) : 0.0);\n}\n",
            Shows::Lit => "return vec4(clamp(seen.rgb * multiply + seen.a * add, 0.0, seen.a), seen.a);\n}\n",
        });
        text
    }

    /// What one lamp adds, its numbers from `r` on.
    fn falls(&self, lamp: &Falls, r: usize) -> String {
        const BRIGHT: &str = "vec3(0.2126, 0.7152, 0.0722)";
        let only = self.shows != Shows::Lit;
        let shines = self.shines && !only;
        match lamp.kind {
            // Ambient; all round.
            3 if only => return format!("reaching += max(dot(l[{r}].rgb, {BRIGHT}), 0.0);\n"),
            3 => return format!("multiply += l[{r}].rgb;\n"),
            4 => {
                let (given, seen) = if lamp.picture {
                    let turn = r + LAMP;
                    (format!("l[{r}].rgb * all_round(int(l[{}].z), turned({turn}, n))", r + 3), format!("l[{r}].rgb * mirrored(int(l[{}].z), turned({turn}, n * (2.0 * dot(n, v)) - v), gloss)", r + 3))
                } else {
                    (format!("l[{r}].rgb"), format!("l[{r}].rgb"))
                };
                if only {
                    return format!("if (dot(l[{r}].rgb, {BRIGHT}) > 0.0) reaching += dot({given}, {BRIGHT});\n");
                }
                let mirror = if shines { format!("add += {seen} * shine;\n") } else { String::new() };
                return format!("multiply += {given};\n{mirror}");
            }
            _ => {}
        }
        let past = r + LAMP + if lamp.picture { TURNED } else { 0 };
        let each = |many: usize, from: usize, size: usize, what: &str, more: &str| match many {
            0 => String::new(),
            1..=4 => (0..many).map(|k| format!("left *= {what}({}, whole, point, darkness{more});\n", from + k * size)).collect(),
            _ => format!("for (int k = 0; k < {many}; ++k) left *= {what}({from} + k * {size}, whole, point, darkness{more});\n"),
        };
        // (A sun is ten million away: behind a layer there is what is farther than a
        // twentieth of a pixel.)
        let least = if lamp.kind == 2 { "5e-9" } else { "1e-5" };
        let softs = past + lamp.flats * FLAT;
        let through = [
            each(lamp.flats, past, FLAT, "past_flat", &format!(", {least}")),
            each(lamp.softs, softs, FLAT, "past_soft", &format!(", {least}, grain, vec2(l[{}].w, l[{}].w)", r + 4, r + 3)),
            each(lamp.solids, softs + lamp.softs * FLAT, SOLID, "past_solid", ""),
        ]
        .concat();
        let casts = lamp.flats + lamp.softs + lamp.solids > 0;
        let (way, strength) = if lamp.kind == 2 {
            (format!("vec3 way = -l[{}].xyz, whole = way * 1e7; bool there = true;", r + 2), String::new())
        } else {
            let mut strength = match lamp.falloff {
                1 => format!("strength = smooth_fall(l[{}].w, l[{}].w, far);\n", r + 1, r + 2),
                2 => format!("strength = square_fall(l[{}].w, far);\n", r + 1),
                _ => String::new(),
            };
            if lamp.kind == 1 {
                strength += &format!("strength *= in_cone(l[{}].xy, -dot(way, l[{}].xyz));\n", r + 3, r + 2);
            }
            (format!("vec3 whole = l[{}].xyz - point; float far = length(whole); vec3 way = whole / max(far, 1e-9); bool there = far >= 1e-6;", r + 1), strength)
        };
        let lit = if only {
            let tint = if lamp.tints { format!("tint += lands * (1.0 - left) * l[{}].rgb;\n", r + 4) } else { String::new() };
            let held = if casts { format!("float left = 1.0, darkness = l[{r}].w;\n{through}held += lands * (1.0 - left);\n{tint}") } else { String::new() };
            format!("float lands = dot(l[{r}].rgb, {BRIGHT}) * diffuse * strength;\nreaching += max(lands, 0.0);\nif (lands > 0.0) {{\n{held}}}\n")
        } else {
            let tint = if lamp.tints { format!("multiply += l[{r}].rgb * l[{}].rgb * (diffuse * strength * (1.0 - left));\n", r + 4) } else { String::new() };
            let past = if casts { format!("float left = 1.0, darkness = l[{r}].w;\n{through}{tint}strength *= left;\n") } else { String::new() };
            let shine = if shines { format!("add += l[{r}].rgb * (shine * highlight(way + v, n, exponent) * strength);\n") } else { String::new() };
            format!("{past}multiply += l[{r}].rgb * (diffuse * strength);\n{shine}")
        };
        format!("{{\n{way}\nfloat diffuse = dot(n, way), strength = 1.0;\n{strength}if (there && diffuse > 0.0 && strength > 0.0) {{\n{lit}}}\n}}\n")
    }
}

const LIBRARY: &str = "
uniform samplerBuffer around;
uniform usamplerBuffer flatMaps;
uniform samplerBuffer solidMaps;
float flatAt(int from, ivec2 size, ivec2 p) {
  if (p.x < 0 || p.y < 0 || p.x >= size.x || p.y >= size.y) return 0.0;
  int at = p.y * size.x + p.x;
  return float((texelFetch(flatMaps, from + (at >> 4))[(at >> 2) & 3] >> uint((at & 3) * 8)) & 255u) / 255.0;
}
// A map, `wide` samples large, at p: read between its four nearest.
float mapAt(int from, vec2 wide, vec2 p) {
  if (p.x <= -1.0 || p.y <= -1.0 || p.x >= wide.x || p.y >= wide.y) return 0.0;
  vec2 f = floor(p), w = p - f;
  ivec2 i = ivec2(f), size = ivec2(wide);
  return mix(mix(flatAt(from, size, i), flatAt(from, size, i + ivec2(1, 0)), w.x),
             mix(flatAt(from, size, i + ivec2(0, 1)), flatAt(from, size, i + ivec2(1, 1)), w.x), w.y);
}
// Where the way to a lamp meets a plane, in its own space, and how far along it
// is (z): no way there below 0.
vec3 met(int c, vec3 whole, vec3 point, float least) {
  float along = dot(whole, l[c + 4].xyz);
  if (abs(along) < 1e-9) return vec3(-1.0);
  float t = dot(l[c + 5].xyz - point, l[c + 4].xyz) / along;
  if (t <= least || t >= 1.0 - 1e-5) return vec3(-1.0);
  vec4 on = vec4(point + whole * t, 1.0);
  return vec3(vec2(dot(l[c + 1], on), dot(l[c + 2], on)) / dot(l[c + 3], on), t);
}
// What gets past a plane.
float past_flat(int c, vec3 whole, vec3 point, float darkness, float least) {
  vec3 q = met(c, whole, point, least);
  if (q.z < 0.0) return 1.0;
  float covered = mapAt(int(l[c].y), l[c].zw, (q.xy - l[c + 6].xy) * l[c + 4].w - 0.5);
  return 1.0 - covered * l[c].x * darkness;
}
// One of a plane's maps, the k-th fours telling of it.
float softAt(int k, vec2 q) {
  vec4 a = texelFetch(around, k), b = texelFetch(around, k + 1);
  return mapAt(int(a.x), a.yz, (q - b.xy) * b.z - 0.5);
}
// What gets past a plane whose shadow is as soft as it is so far behind it, and as
// a pixel sees it (lights.rs's soft_coverage).
float past_soft(int c, vec3 whole, vec3 point, float darkness, float least, float grain, vec2 soft) {
  vec3 q = met(c, whole, point, least);
  if (q.z < 0.0) return 1.0;
  float units = l[c + 4].w, behind = soft.x + soft.y * units * q.z * length(whole), pixel = grain * units;
  float radius = sqrt(behind * behind + pixel * pixel / 3.0), before = 0.0, covered;
  int from = int(l[c].y), many = int(l[c].z), past = 0;
  for (; past < many; ++past) {
    float next = texelFetch(around, from + 2 * past).w;
    if (next > radius) break;
    before = next;
  }
  if (past == 0) covered = softAt(from, q.xy);
  else if (past == many) {
    float thinner = before / max(radius, 1e-6);
    covered = softAt(from + 2 * (many - 1), q.xy) * thinner * thinner;
  } else {
    float next = texelFetch(around, from + 2 * past).w, much = (radius * radius - before * before) / (next * next - before * before);
    covered = mix(softAt(from + 2 * (past - 1), q.xy), softAt(from + 2 * past, q.xy), much);
  }
  return 1.0 - covered * l[c].x * darkness;
}
float nearer(int from, int size, ivec2 p, float limit) {
  return p.x < 0 || p.y < 0 || p.x >= size || p.y >= size ? 0.0 : (texelFetch(solidMaps, from + p.y * size + p.x).r < limit ? 1.0 : 0.0);
}
float between(int from, int size, vec2 p, float limit) {
  p -= 0.5;
  vec2 f = floor(p), w = p - f;
  ivec2 i = ivec2(f);
  return mix(mix(nearer(from, size, i, limit), nearer(from, size, i + ivec2(1, 0), limit), w.x),
             mix(nearer(from, size, i + ivec2(0, 1), limit), nearer(from, size, i + ivec2(1, 1), limit), w.x), w.y);
}
// What gets past a solid: how much of it stands between a point and the lamp.
float past_solid(int c, vec3 whole, vec3 point, float darkness) {
  vec3 q = point - l[c + 1].xyz;
  float z = dot(q, l[c + 2].xyz);
  bool along = l[c + 2].w > 0.5;
  if (!along && !(z > 1e-3)) return 1.0;
  vec2 p = l[c + 4].w + l[c + 3].w * vec2(dot(q, l[c + 3].xyz), dot(q, l[c + 4].xyz)) / (along ? 1.0 : z);
  float spread = l[c].z, limit = z - (along ? l[c].w : l[c].w * z), wide = l[c + 1].w, reach = spread + 2.0;
  if (!(p.x > -reach && p.y > -reach && p.x < wide + reach && p.y < wide + reach)) return 1.0;
  int size = int(wide), from = int(l[c].y);
  float covered = 0.0;
  if (spread < 0.75) covered = between(from, size, p, limit);
  else {
    for (int j = 0; j < 4; ++j)
      for (int i = 0; i < 4; ++i) covered += between(from, size, p + spread * (vec2(i, j) - 1.5) / 1.5, limit);
    covered /= 16.0;
  }
  return 1.0 - covered * l[c].x * darkness;
}
// The scene's way as one in the picture that is all round.
vec3 turned(int r, vec3 way) {
  vec3 to = vec3(dot(l[r].xyz, way), dot(l[r + 1].xyz, way), dot(l[r + 2].xyz, way));
  float len = length(to);
  return len > 1e-12 ? to / len : vec3(0.0, 0.0, 1.0);
}
vec3 all_round(int from, vec3 d) {
  float y[9] = float[9](0.282095, 0.488603 * d.y, 0.488603 * d.z, 0.488603 * d.x, 1.092548 * d.x * d.y, 1.092548 * d.y * d.z,
                        0.315392 * (3.0 * d.z * d.z - 1.0), 1.092548 * d.x * d.z, 0.546274 * (d.x * d.x - d.y * d.y));
  vec3 all = vec3(0.0);
  for (int k = 0; k < 9; ++k) all += texelFetch(around, from + k).xyz * y[k];
  return max(all, vec3(0.0));
}
vec3 levelAt(int level, vec2 uv) {
  vec4 of = texelFetch(around, level);
  ivec2 size = ivec2(of.xy);
  vec2 p = uv * of.xy - 0.5, f = floor(p), w = p - f;
  ivec2 i = ivec2(f);
  int from = int(of.z);
  int x0 = ((i.x % size.x) + size.x) % size.x, x1 = (((i.x + 1) % size.x) + size.x) % size.x;
  int y0 = clamp(i.y, 0, size.y - 1) * size.x, y1 = clamp(i.y + 1, 0, size.y - 1) * size.x;
  return mix(mix(texelFetch(around, from + y0 + x0).xyz, texelFetch(around, from + y0 + x1).xyz, w.x),
             mix(texelFetch(around, from + y1 + x0).xyz, texelFetch(around, from + y1 + x1).xyz, w.x), w.y);
}
vec3 mirrored(int from, vec3 d, float gloss) {
  const float PI = 3.14159265358979;
  vec2 uv = vec2(atan(d.x, d.z) / (2.0 * PI) + 0.5, acos(clamp(-d.y, -1.0, 1.0)) / PI);
  float level = (1.0 - clamp(gloss, 0.0, 1.0)) * 2.0;
  int lower = min(int(level), 1);
  return mix(levelAt(from + 9 + lower, uv), levelAt(from + 10 + lower, uv), level - float(lower));
}
float smooth_fall(float radius, float reach, float far) {
  float x = clamp((far - radius) / max(1.0, reach), 0.0, 1.0);
  return 1.0 - x * x * (3.0 - 2.0 * x);
}
float square_fall(float radius, float far) {
  float r = max(1.0, radius) / max(far, max(1.0, radius));
  return r * r;
}
float in_cone(vec2 cone, float cosine) {
  float x = clamp((cosine - cone.x) / (cone.y - cone.x), 0.0, 1.0);
  return x * x * (3.0 - 2.0 * x);
}
float highlight(vec3 h, vec3 n, float exponent) {
  float len = length(h), nh = len > 1e-6 ? dot(n, h) / len : 0.0;
  return nh > 0.0 ? pow(nh, exponent) : 0.0;
}
";

const LIGHTED: &str = "vec4 lighted(vec4 seen, vec3 at) {
  if (seen.a <= 0.0) return seen;
  float under = dot(l[2].xyz, at);
  vec2 uv = vec2(dot(l[0].xyz, at), dot(l[1].xyz, at)) / (abs(under) < 1e-12 ? 1e-12 : under);
  vec3 point = l[3].xyz + l[4].xyz * uv.x + l[5].xyz * uv.y;
  float shine = l[0].w, gloss = l[1].w, exponent = 2.0 + gloss * gloss * 254.0;
  vec3 v = l[7].xyz - point, n = l[6].xyz;
  float away = length(v);
  v = away > 1e-6 ? v / away : vec3(0.0, 0.0, -1.0);
  if (dot(n, v) < 0.0) n = -n;
  vec3 multiply = vec3(0.0), add = vec3(0.0), tint = vec3(0.0);
  float reaching = 0.0, held = 0.0;
  // How far apart in the scene the pixels lie here.
  vec4 to = vec4(l[0].xy - uv.x * l[2].xy, l[1].xy - uv.y * l[2].xy) / (abs(under) < 1e-12 ? 1e-12 : under);
  float grain = sqrt(length(l[4].xyz * to.x + l[5].xyz * to.z) * length(l[4].xyz * to.y + l[5].xyz * to.w));
";
