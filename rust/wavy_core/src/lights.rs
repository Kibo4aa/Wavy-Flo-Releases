//! Light on a 3D layer (lights.cpp), term for term: how much of each lamp
//! reaches a point of a surface -- its falloff, a spot's cone, the layers in
//! its way (their silhouettes read between four samples) -- the diffuse light
//! and the highlight; and a layer's picture lit where it lies: the light
//! worked out on a grid laid on the frame every fourth pixel and blended
//! between, pixel by pixel where it bends too sharply for that, each colour
//! times its light plus the highlight, held to the pixel's own coverage, in
//! the four premultiplied formats a layer comes in.
//!
//! The arithmetic is Qt's and MSVC's: QVector3D's float operations, its
//! length (std::hypot of three floats, MSVC's __std_smf_hypot3f, from its
//! source), QMatrix4x4's map by its flags, std::pow of floats (the C
//! runtime's powf), std::max of a list of floats (__std_max_element_f, as the
//! SDK has it). The C++ makes the lights from the scene and the planes from
//! Qt's matrices; `--precision-self-test` holds this to the C++ it replaced
//! (src/rust_reference_lights.inl).

use crate::pool::{share, Out};
use crate::tracker::Parallel;

mod lots;

extern "C" {
    // The C runtime's, as std::pow(float, float) calls it.
    fn powf(x: f32, y: f32) -> f32;
}

/// A point or direction, QVector3D's way.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct V3 {
    pub x: f32,
    pub y: f32,
    pub z: f32,
}

impl V3 {
    const fn new(x: f32, y: f32, z: f32) -> V3 {
        V3 { x, y, z }
    }
    #[inline(always)]
    fn plus(self, o: V3) -> V3 {
        V3::new(self.x + o.x, self.y + o.y, self.z + o.z)
    }
    #[inline(always)]
    fn minus(self, o: V3) -> V3 {
        V3::new(self.x - o.x, self.y - o.y, self.z - o.z)
    }
    #[inline(always)]
    fn times(self, f: f32) -> V3 {
        V3::new(self.x * f, self.y * f, self.z * f)
    }
    #[inline(always)]
    fn over(self, f: f32) -> V3 {
        V3::new(self.x / f, self.y / f, self.z / f)
    }
    #[inline(always)]
    fn negated(self) -> V3 {
        V3::new(-self.x, -self.y, -self.z)
    }
    #[inline(always)]
    fn dot(a: V3, b: V3) -> f32 {
        a.x * b.x + a.y * b.y + a.z * b.z
    }
    #[inline(always)]
    fn length(self) -> f32 {
        hypot3(self.x, self.y, self.z)
    }
}

/// std::hypot of three floats as MSVC's library works it out
/// (crt/src/stl/special_math.cpp `_Hypot3`).
pub fn hypot3(x: f32, y: f32, z: f32) -> f32 {
    let (mut dx, mut dy, mut dz) = (x.abs(), y.abs(), z.abs());
    let infinity = f32::INFINITY;
    if dx == infinity || dy == infinity || dz == infinity {
        return infinity;
    }
    if dy > dx {
        std::mem::swap(&mut dx, &mut dy);
    }
    if dz > dx {
        std::mem::swap(&mut dx, &mut dz);
    }
    let eps = f32::EPSILON;
    if dx * eps >= dy && dx * eps >= dz {
        return dx;
    }
    let dy_dx = dy / dx;
    let dz_dx = dz / dx;
    dx * (1.0 + dy_dx * dy_dx + dz_dx * dz_dx).sqrt()
}

/// QMatrix4x4::map of a point, by the matrix's flags (Qt 6.8 qmatrix4x4.h):
/// `m` column by column (Qt's m[column][row]).
#[inline(always)]
fn map(m: &[f32; 16], flags: i32, p: V3) -> V3 {
    if flags == 0 {
        p
    } else if flags < 0x4 {
        // Translation | Scale
        V3::new(p.x * m[0] + m[12], p.y * m[5] + m[13], p.z * m[10] + m[14])
    } else if flags < 0x8 {
        // Translation | Scale | Rotation2D
        V3::new(p.x * m[0] + p.y * m[4] + m[12], p.x * m[1] + p.y * m[5] + m[13], p.z * m[10] + m[14])
    } else {
        let x = p.x * m[0] + p.y * m[4] + p.z * m[8] + m[12];
        let y = p.x * m[1] + p.y * m[5] + p.z * m[9] + m[13];
        let z = p.x * m[2] + p.y * m[6] + p.z * m[10] + m[14];
        let w = p.x * m[3] + p.y * m[7] + p.z * m[11] + m[15];
        if w == 1.0 {
            V3::new(x, y, z)
        } else {
            V3::new(x / w, y / w, z / w)
        }
    }
}

/// std::max({...}) of floats as MSVC's library works it out (the SDK's
/// max_list; vector_algorithms.cpp `__std_max_element_f`): fewer than four
/// one by one from minus infinity, a later one kept only when strictly
/// higher; four to seven first one SSE register reduced across its lanes
/// (where one is no number), the rest one by one after.
#[inline]
pub fn max_list(values: &[f32]) -> f32 {
    let Some(&first) = values.first() else { return 0.0 };
    let (mut result, mut best) = (first, f32::NEG_INFINITY);
    let mut rest = values;
    #[cfg(target_arch = "x86_64")]
    if (4..8).contains(&values.len()) && values[..4].iter().any(|v| v.is_nan()) && std::arch::is_x86_feature_detected!("sse4.2") {
        use std::arch::x86_64::*;
        // SAFETY: four floats are there to load; SSE is part of x86-64.
        unsafe {
            let cur = _mm_loadu_ps(values.as_ptr());
            let once = _mm_max_ps(_mm_shuffle_ps(cur, cur, 0xB1), cur);
            let across = _mm_max_ps(_mm_shuffle_ps(once, once, 0x4E), once);
            let lane0 = _mm_cvtss_f32(across);
            if best < lane0 {
                best = lane0;
                let lanes = _mm_movemask_ps(_mm_cmpeq_ps(across, cur));
                if lanes != 0 {
                    result = values[lanes.trailing_zeros() as usize];
                }
            }
        }
        rest = &values[4..];
    }
    for &v in rest {
        if best < v {
            result = v;
            best = v;
        }
    }
    result
}

/// `std::max(a, b)` as MSVC has it.
#[inline(always)]
fn max2(a: f32, b: f32) -> f32 {
    if a < b {
        b
    } else {
        a
    }
}

/// `std::clamp(v, lo, hi)` as MSVC has it: the upper bound looked at first.
#[inline(always)]
fn clamp(v: f32, lo: f32, hi: f32) -> f32 {
    if hi < v {
        hi
    } else if v < lo {
        lo
    } else {
        v
    }
}

/// `int(x)` as MSVC makes it: cut towards zero, the lowest int for anything
/// out of range or no number.
#[inline(always)]
fn cut(x: f32) -> i32 {
    #[cfg(target_arch = "x86_64")]
    {
        use core::arch::x86_64::{_mm_cvttss_si32, _mm_set_ss};
        // SAFETY: SSE is every x86-64 processor's.
        unsafe { _mm_cvttss_si32(_mm_set_ss(x)) }
    }
    #[cfg(not(target_arch = "x86_64"))]
    {
        if x.is_nan() || x >= 2147483648.0 || x < -2147483648.0 {
            i32::MIN
        } else {
            x as i32
        }
    }
}

pub const POINT: i32 = 0;
pub const SPOT: i32 = 1;
pub const SUN: i32 = 2;
pub const AMBIENT: i32 = 3;
pub const ENVIRONMENT: i32 = 4;

/// An Environment light's picture made into light from every side
/// (EnvironmentMap): a panorama, its middle straight ahead (+z), its top
/// straight up, its left and right edges meeting behind.
#[derive(Default)]
pub struct EnvironmentMap {
    /// What a surface facing each way is given by all of it at once: nine
    /// spherical harmonics, weighed for that and divided by pi.
    pub diffuse: [V3; 9],
    /// The picture at three blurs, sharpest first (128, 32 and 8 across):
    /// what a shiny surface shows of it.
    pub levels: [Level; 3],
}

#[derive(Default)]
pub struct Level {
    pub width: i32,
    pub height: i32,
    pub pixels: Vec<V3>,
}

pub const ENVIRONMENT_WIDE: usize = 128;
pub const ENVIRONMENT_TALL: usize = 64;

/// The picture averaged to `wide` by `tall` (premultiplied: where it is
/// see-through, the black behind it shows), each pixel the area of the
/// picture it covers; stretched where the picture is the smaller.
fn resized(rgba: &[u8], width: usize, height: usize, wide: usize, tall: usize) -> Vec<V3> {
    // For each new sample along an axis, the old ones it takes and how much.
    fn weights(from: usize, to: usize) -> Vec<Vec<(usize, f32)>> {
        let step = from as f64 / to as f64;
        (0..to)
            .map(|i| {
                if step <= 1.0 {
                    let at = (i as f64 + 0.5) * step - 0.5;
                    let low = at.floor().max(0.0) as usize;
                    let high = (low + 1).min(from - 1);
                    let part = (at - low as f64).clamp(0.0, 1.0) as f32;
                    return vec![(low, 1.0 - part), (high, part)];
                }
                let (a, b) = (i as f64 * step, (i as f64 + 1.0) * step);
                (a.floor() as usize..(b.ceil() as usize).min(from)).map(|k| (k, ((b.min(k as f64 + 1.0) - a.max(k as f64)) / step) as f32)).collect()
            })
            .collect()
    }
    let (across, down) = (weights(width, wide), weights(height, tall));
    let mut narrowed = vec![V3::default(); wide * height];
    for y in 0..height {
        for (x, take) in across.iter().enumerate() {
            let mut sum = V3::default();
            for &(k, w) in take {
                let p = &rgba[(y * width + k) * 4..];
                sum = sum.plus(V3::new(f32::from(p[0]), f32::from(p[1]), f32::from(p[2])).times(w));
            }
            narrowed[y * wide + x] = sum;
        }
    }
    let mut out = vec![V3::default(); wide * tall];
    for (y, take) in down.iter().enumerate() {
        for x in 0..wide {
            let mut sum = V3::default();
            for &(k, w) in take {
                sum = sum.plus(narrowed[k * wide + x].times(w));
            }
            out[y * wide + x] = sum.over(255.0);
        }
    }
    out
}

/// The nine spherical harmonics of a way, x right, y down, z ahead.
fn harmonics(d: V3) -> [f32; 9] {
    let V3 { x, y, z } = d;
    [
        0.282095,
        0.488603 * y,
        0.488603 * z,
        0.488603 * x,
        1.092548 * x * y,
        1.092548 * y * z,
        0.315392 * (3.0 * z * z - 1.0),
        1.092548 * x * z,
        0.546274 * (x * x - y * y),
    ]
}

/// environmentFromPicture: a picture (premultiplied RGBA), read as a
/// panorama, made into an environment.
pub fn environment_from_picture(rgba: &[u8], width: usize, height: usize) -> Option<EnvironmentMap> {
    if width < 1 || height < 1 || rgba.len() < width * height * 4 {
        return None;
    }
    let mut map = EnvironmentMap::default();
    map.levels[0] = Level { width: ENVIRONMENT_WIDE as i32, height: ENVIRONMENT_TALL as i32, pixels: resized(rgba, width, height, ENVIRONMENT_WIDE, ENVIRONMENT_TALL) };
    // Each blur after it a quarter as wide, every four by four pixels
    // averaged.
    for k in 1..3 {
        let from = &map.levels[k - 1];
        let (wide, tall) = (from.width as usize / 4, from.height as usize / 4);
        let mut pixels = vec![V3::default(); wide * tall];
        for y in 0..tall {
            for x in 0..wide {
                let mut sum = V3::default();
                for dy in 0..4 {
                    for dx in 0..4 {
                        sum = sum.plus(from.pixels[(y * 4 + dy) * from.width as usize + x * 4 + dx]);
                    }
                }
                pixels[y * wide + x] = sum.over(16.0);
            }
        }
        map.levels[k] = Level { width: wide as i32, height: tall as i32, pixels };
    }
    // All of it on a surface facing each way: every pixel weighed by how much
    // of the sphere round the scene it covers, then each harmonic by how much
    // of it reaches a surface (pi, 2 pi / 3, pi / 4 a band, then over pi).
    let pi = std::f32::consts::PI;
    let mut sum = [V3::default(); 9];
    let mut covered = 0.0f64;
    for y in 0..ENVIRONMENT_TALL {
        let theta = (y as f32 + 0.5) / ENVIRONMENT_TALL as f32 * pi;
        let area = theta.sin();
        for x in 0..ENVIRONMENT_WIDE {
            let phi = ((x as f32 + 0.5) / ENVIRONMENT_WIDE as f32 - 0.5) * 2.0 * pi;
            let way = V3::new(theta.sin() * phi.sin(), -theta.cos(), theta.sin() * phi.cos());
            let basis = harmonics(way);
            let seen = map.levels[0].pixels[y * ENVIRONMENT_WIDE + x];
            for k in 0..9 {
                sum[k] = sum[k].plus(seen.times(basis[k] * area));
            }
            covered += f64::from(area);
        }
    }
    let sphere = if covered > 0.0 { (4.0 * f64::from(pi) / covered) as f32 } else { 0.0 };
    let band = [1.0f32, 2.0 / 3.0, 2.0 / 3.0, 2.0 / 3.0, 0.25, 0.25, 0.25, 0.25, 0.25];
    for k in 0..9 {
        map.diffuse[k] = sum[k].times(sphere * band[k]);
    }
    Some(map)
}

/// A way in the scene, as a way in the light's picture: its layer's turn
/// undone, a unit long.
fn picture_way(light: &Light, way: V3) -> V3 {
    let m = &light.to_environment;
    let turned = V3::new(m[0] * way.x + m[4] * way.y + m[8] * way.z, m[1] * way.x + m[5] * way.y + m[9] * way.z, m[2] * way.x + m[6] * way.y + m[10] * way.z);
    let length = turned.length();
    if length > 1e-12 {
        turned.over(length)
    } else {
        V3::new(0.0, 0.0, 1.0)
    }
}

/// One of the picture's blurs between its pixels, round and round across,
/// held at the top and the bottom.
fn level_at(level: &Level, u: f32, v: f32) -> V3 {
    if level.width <= 0 || level.height <= 0 {
        return V3::default();
    }
    let (x, y) = (u * level.width as f32 - 0.5, v * level.height as f32 - 0.5);
    let (fx0, fy0) = (x.floor(), y.floor());
    let (fx, fy) = (x - fx0, y - fy0);
    let (x0, y0) = (cut(fx0), cut(fy0));
    let at = |px: i32, py: i32| -> V3 {
        let px = ((px % level.width) + level.width) % level.width;
        let py = py.clamp(0, level.height - 1);
        level.pixels[(py * level.width + px) as usize]
    };
    at(x0, y0).times(1.0 - fx).plus(at(x0 + 1, y0).times(fx)).times(1.0 - fy).plus(at(x0, y0 + 1).times(1.0 - fx).plus(at(x0 + 1, y0 + 1).times(fx)).times(fy))
}

fn environment_of(light: &Light) -> Option<&EnvironmentMap> {
    // SAFETY: the host's map, alive for the call.
    unsafe { light.environment.as_ref() }
}

/// The light an Environment light gives a surface facing `normal`, the
/// light's colour in it.
fn environment_light(light: &Light, normal: V3) -> V3 {
    let Some(map) = environment_of(light) else { return light.colour };
    let y = harmonics(picture_way(light, normal));
    let mut all = V3::default();
    for k in 0..9 {
        all = all.plus(map.diffuse[k].times(y[k]));
    }
    V3::new(light.colour.x * max2(0.0, all.x), light.colour.y * max2(0.0, all.y), light.colour.z * max2(0.0, all.z))
}

/// What a mirror shows of it along `direction`, the more blurred the lower
/// `gloss` (0..1).
fn environment_reflection(light: &Light, direction: V3, gloss: f32) -> V3 {
    let Some(map) = environment_of(light) else { return light.colour };
    let d = picture_way(light, direction);
    let u = d.x.atan2(d.z) / (2.0 * std::f32::consts::PI) + 0.5;
    let v = clamp(-d.y, -1.0, 1.0).acos() / std::f32::consts::PI;
    // Gloss 100 % the sharpest blur, 0 the softest, between them blended.
    let level = (1.0 - clamp(gloss, 0.0, 1.0)) * 2.0;
    let lower = cut(level).min(1);
    let between = level - lower as f32;
    let seen = level_at(&map.levels[lower as usize], u, v).times(1.0 - between).plus(level_at(&map.levels[lower as usize + 1], u, v).times(between));
    V3::new(light.colour.x * seen.x, light.colour.y * seen.y, light.colour.z * seen.z)
}

/// A plane's coverage as one softness of its shadow has it: how far it is
/// blurred, in the layer's own units, and where the map lies in its space.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct Soft {
    pub map: *const u8,
    pub width: i32,
    pub height: i32,
    pub left: f32,
    pub top: f32,
    pub resolution: f32,
    pub radius: f32,
}

/// A layer between a light and what it lights (lights.h ShadowCaster).
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct Caster {
    /// Its coverage, Alpha8, rows of `map_stride` bytes.
    pub map: *const u8,
    pub map_stride: i64,
    pub map_width: i32,
    pub map_height: i32,
    /// `float(bounds.left())`, `float(bounds.top())`.
    pub bounds_left: f32,
    pub bounds_top: f32,
    pub resolution: f32,
    pub opacity: f32,
    /// The scene into the layer's own coordinates, column by column, and the
    /// matrix's flags.
    pub to_local: [f32; 16],
    pub to_local_flags: i32,
    pub normal: V3,
    pub point: V3,
    pub layer: i32,
    /// A 3D model, solid: how near the lamp its surfaces are, seen from the
    /// lamp (modelShadowCaster) -- `size` by `size` depths along `ahead`,
    /// infinite where it is not. Null: a plane's coverage, above.
    pub depth: *const f32,
    pub size: i32,
    /// The sun's: straight along, not in perspective.
    pub parallel: i32,
    /// A point goes into the map across `right` and `up`, in depth along
    /// `ahead`, from `eye`.
    pub eye: V3,
    pub ahead: V3,
    pub right: V3,
    pub up: V3,
    /// Map pixels a unit across (at depth 1 in perspective), the map's middle,
    /// how far a soft edge reaches each way in map pixels, and how far behind
    /// its surface a point must be to be in its shadow.
    pub focal: f32,
    pub middle: f32,
    pub spread: f32,
    pub bias: f32,
    /// A plane's coverage at so many softnesses, the sharpest first, each the
    /// more blurred: what is read of it is as soft as its shadow is where it
    /// falls, and no finer than a pixel there. None: `map` alone, as it is.
    pub soft: *const Soft,
    pub soft_count: usize,
    /// How many of its own units one of the scene's is.
    pub units: f32,
}

impl Default for Caster {
    fn default() -> Caster {
        Caster {
            map: std::ptr::null(),
            map_stride: 0,
            map_width: 0,
            map_height: 0,
            bounds_left: 0.0,
            bounds_top: 0.0,
            resolution: 1.0,
            opacity: 1.0,
            to_local: [0.0; 16],
            to_local_flags: 0,
            normal: V3::default(),
            point: V3::default(),
            layer: -1,
            depth: std::ptr::null(),
            size: 0,
            parallel: 0,
            eye: V3::default(),
            ahead: V3::default(),
            right: V3::default(),
            up: V3::default(),
            focal: 1.0,
            middle: 0.0,
            spread: 0.0,
            bias: 0.0,
            soft: std::ptr::null(),
            soft_count: 0,
            units: 1.0,
        }
    }
}

/// A lamp (lights.h SceneLight).
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct Light {
    pub kind: i32,
    pub falloff: i32,
    pub colour: V3,
    pub position: V3,
    pub direction: V3,
    pub cone_outer: f32,
    pub cone_inner: f32,
    pub radius: f32,
    pub reach: f32,
    pub shadow_darkness: f32,
    pub casters: *const Caster,
    pub caster_count: usize,
    /// An Environment light's picture (null: its colour from every side),
    /// and the way from the scene's directions to the picture's own, column
    /// by column.
    pub environment: *const EnvironmentMap,
    pub to_environment: [f32; 16],
    /// What is left of the light where a shadow is whole, channel by channel:
    /// black, nothing.
    pub shadow_colour: V3,
    /// How soft a shadow is right behind what throws it, and how much softer for
    /// every unit it falls farther behind.
    pub softness: f32,
    pub diffusion: f32,
}

impl Default for Light {
    fn default() -> Light {
        Light {
            kind: POINT,
            falloff: 0,
            colour: V3::default(),
            position: V3::default(),
            direction: V3::new(0.0, 0.0, 1.0),
            cone_outer: -1.0,
            cone_inner: -1.0,
            radius: 0.0,
            reach: 0.0,
            shadow_darkness: 0.0,
            casters: std::ptr::null(),
            caster_count: 0,
            environment: std::ptr::null(),
            to_environment: [0.0; 16],
            shadow_colour: V3::default(),
            softness: 0.0,
            diffusion: 0.0,
        }
    }
}

/// The scene's lights and where the camera is (lights.h SceneLighting).
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct Lighting {
    pub eye: V3,
    pub lights: *const Light,
    pub light_count: usize,
}

/// What a point's colour is multiplied by, and the highlight added on top.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Amount {
    pub multiply: V3,
    pub add: V3,
}

// SAFETY: views of the host's lights and casters, read and never written
// while a call lasts -- on every worker of it at once.
unsafe impl Sync for Lighting {}
unsafe impl Send for Lighting {}
unsafe impl Sync for Light {}
unsafe impl Send for Light {}
unsafe impl Sync for Caster {}
unsafe impl Send for Caster {}
unsafe impl Sync for Soft {}
unsafe impl Send for Soft {}

impl Lighting {
    fn lights(&self) -> &[Light] {
        if self.lights.is_null() || self.light_count == 0 {
            &[]
        } else {
            // SAFETY: the host's lights, alive for the call.
            unsafe { std::slice::from_raw_parts(self.lights, self.light_count) }
        }
    }
}
impl Light {
    fn casters(&self) -> &[Caster] {
        if self.casters.is_null() || self.caster_count == 0 {
            &[]
        } else {
            // SAFETY: the host's casters, alive for the call.
            unsafe { std::slice::from_raw_parts(self.casters, self.caster_count) }
        }
    }
    /// Whether its shadows have a colour of their own.
    fn tints(&self) -> bool {
        self.shadow_colour != V3::default()
    }
    /// Whether the shadows it throws are worked out at every pixel: those that
    /// are as soft as where they fall makes them.
    fn exact(&self) -> bool {
        self.casters().iter().any(|c| c.soft_count > 0)
    }
}
impl Caster {
    fn soft(&self) -> &[Soft] {
        if self.soft.is_null() || self.soft_count == 0 {
            &[]
        } else {
            // SAFETY: the host's maps, alive for the call.
            unsafe { std::slice::from_raw_parts(self.soft, self.soft_count) }
        }
    }
}

/// How much of a lamp's light is left this far from it.
fn falloff_at(light: &Light, distance: f32) -> f32 {
    if light.falloff == 1 {
        if distance <= light.radius {
            return 1.0;
        }
        let x = (distance - light.radius) / max2(1.0, light.reach);
        return if x >= 1.0 { 0.0 } else { 1.0 - x * x * (3.0 - 2.0 * x) };
    }
    if light.falloff == 2 {
        let r = max2(1.0, light.radius);
        return if distance <= r { 1.0 } else { (r / distance) * (r / distance) };
    }
    1.0
}

/// How far inside a spot's cone a direction is: 1 in its middle, 0 outside.
fn cone_at(light: &Light, cosine: f32) -> f32 {
    if cosine <= light.cone_outer {
        return 0.0;
    }
    if cosine >= light.cone_inner {
        return 1.0;
    }
    let x = (cosine - light.cone_outer) / (light.cone_inner - light.cone_outer);
    x * x * (3.0 - 2.0 * x)
}

/// A caster's coverage where a line through it meets its plane, read between
/// its four nearest samples.
fn coverage_at(c: &Caster, u: f32, v: f32) -> f32 {
    read_map(c.map, c.map_stride as isize, (c.map_width, c.map_height), (u - c.bounds_left) * c.resolution - 0.5, (v - c.bounds_top) * c.resolution - 0.5)
}

/// A map of so many bytes a row, `w` by `h` samples, read at (x, y) between the
/// four nearest; nothing beyond its edges.
#[inline(always)]
fn read_map(map: *const u8, stride: isize, (w, h): (i32, i32), x: f32, y: f32) -> f32 {
    if x <= -1.0 || y <= -1.0 || x >= w as f32 || y >= h as f32 {
        return 0.0;
    }
    let (x0, y0) = (cut(x.floor()), cut(y.floor()));
    let (fx, fy) = (x - x0 as f32, y - y0 as f32);
    let at = |px: i32, py: i32| -> f32 {
        if px < 0 || py < 0 || px >= w || py >= h || map.is_null() {
            return 0.0;
        }
        // SAFETY: a sample of the map.
        f32::from(unsafe { *map.offset(py as isize * stride + px as isize) }) / 255.0
    };
    (at(x0, y0) * (1.0 - fx) + at(x0 + 1, y0) * fx) * (1.0 - fy) + (at(x0, y0 + 1) * (1.0 - fx) + at(x0 + 1, y0 + 1) * fx) * fy
}

/// The same as soft as `radius` has it: between the two of its maps that are the
/// next less and the next more blurred, so much of each that together they spread
/// as far as a blur of that radius does. Past the softest of them it goes on
/// thinning out as it would.
fn soft_coverage(maps: &[Soft], u: f32, v: f32, radius: f32) -> f32 {
    let read = |m: &Soft| read_map(m.map, m.width as isize, (m.width, m.height), (u - m.left) * m.resolution - 0.5, (v - m.top) * m.resolution - 0.5);
    let past = maps.iter().position(|m| m.radius > radius).unwrap_or(maps.len());
    if past == 0 {
        return read(&maps[0]);
    }
    let sharp = &maps[past - 1];
    let Some(soft) = maps.get(past) else {
        let thinner = sharp.radius / max2(radius, 1e-6);
        return read(sharp) * thinner * thinner;
    };
    let (near, far) = (sharp.radius * sharp.radius, soft.radius * soft.radius);
    let much = (radius * radius - near) / (far - near);
    let sharp = if much < 1.0 { read(sharp) * (1.0 - much) } else { 0.0 };
    sharp + if much > 0.0 { read(soft) * much } else { 0.0 }
}

/// How much of a model stands between a point and the lamp: the share of the
/// texels round where the point falls in its map whose surface is nearer the
/// lamp than the point, each lookup read between its four nearest -- a soft
/// edge 4 by 4 lookups across its spread.
fn solid_coverage(c: &Caster, point: V3) -> f32 {
    if c.depth.is_null() || c.size <= 0 {
        return 0.0;
    }
    let q = point.minus(c.eye);
    let z = V3::dot(q, c.ahead);
    let (x, y, limit);
    if c.parallel != 0 {
        x = c.middle + c.focal * V3::dot(q, c.right);
        y = c.middle + c.focal * V3::dot(q, c.up);
        limit = z - c.bias;
    } else {
        if !(z > 1e-3) {
            return 0.0; // beside the lamp, or behind it
        }
        x = c.middle + c.focal * V3::dot(q, c.right) / z;
        y = c.middle + c.focal * V3::dot(q, c.up) / z;
        limit = z - c.bias * z;
    }
    let (edge, reach) = (c.size as f32, c.spread + 2.0);
    if !(x > -reach && y > -reach && x < edge + reach && y < edge + reach) {
        return 0.0;
    }
    let size = c.size;
    // SAFETY: the map's size by size depths.
    let depth = unsafe { std::slice::from_raw_parts(c.depth, size as usize * size as usize) };
    let nearer = |px: i32, py: i32| -> f32 {
        if px < 0 || py < 0 || px >= size || py >= size {
            return 0.0;
        }
        f32::from(u8::from(depth[py as usize * size as usize + px as usize] < limit))
    };
    let between = |sx: f32, sy: f32| -> f32 {
        let (fx0, fy0) = (sx - 0.5, sy - 0.5);
        let (bx, by) = (fx0.floor(), fy0.floor());
        let (x0, y0) = (cut(bx), cut(by));
        let (fx, fy) = (fx0 - bx, fy0 - by);
        (nearer(x0, y0) * (1.0 - fx) + nearer(x0 + 1, y0) * fx) * (1.0 - fy) + (nearer(x0, y0 + 1) * (1.0 - fx) + nearer(x0 + 1, y0 + 1) * fx) * fy
    };
    if c.spread < 0.75 {
        return between(x, y);
    }
    let mut sum = 0.0;
    for j in 0..4 {
        for i in 0..4 {
            sum += between(x + c.spread * (i as f32 - 1.5) / 1.5, y + c.spread * (j as f32 - 1.5) / 1.5);
        }
    }
    sum / 16.0
}

/// How much of a light reaches a point past the layers in its way: 1 in the
/// clear, down to 1 - darkness behind a solid one. `own` is the lit layer, `grain`
/// how far apart in the scene the pixels are that see it there: a shadow is read
/// no finer than they can show it.
pub fn gets_through(light: &Light, point: V3, own: i32, grain: f32) -> f32 {
    let casters = light.casters();
    if casters.is_empty() {
        return 1.0;
    }
    // From the point to the lamp; a sun is as good as infinitely far away.
    let reach = if light.kind == SUN { light.direction.negated().times(1e7) } else { light.position.minus(point) };
    // Behind a layer is what is farther from it than a hundred-thousandth of the way
    // to a lamp, a twentieth of a unit towards a sun. (Of the sun's way too that was
    // the first of them, a hundred units: no layer nearer than that threw a shadow.)
    let least = if light.kind == SUN { 5e-9 } else { 1e-5 };
    let mut through = 1.0f32;
    for c in casters {
        if c.layer == own {
            continue;
        }
        if !c.depth.is_null() {
            let covered = solid_coverage(c, point);
            if covered <= 0.0 {
                continue;
            }
            through *= 1.0 - covered * c.opacity * light.shadow_darkness;
            if through <= 1e-4 {
                return 0.0;
            }
            continue;
        }
        let along = V3::dot(reach, c.normal);
        if along.abs() < 1e-9 {
            continue; // edge on to the light
        }
        let at = V3::dot(c.point.minus(point), c.normal) / along;
        if at <= least || at >= 1.0f32 - 1e-5f32 {
            continue; // not between the point and the lamp
        }
        let local = map(&c.to_local, c.to_local_flags, point.plus(reach.times(at)));
        let maps = c.soft();
        let covered = if maps.is_empty() {
            coverage_at(c, local.x, local.y)
        } else {
            // As soft as it is so far behind the layer, and as a pixel sees it (a
            // blur of `r` spreads as far as the mean over 1.732 r).
            let behind = light.softness + light.diffusion * c.units * at * reach.length();
            let pixel = grain * c.units;
            soft_coverage(maps, local.x, local.y, (behind * behind + pixel * pixel / 3.0).sqrt())
        };
        if covered <= 0.0 {
            continue;
        }
        through *= 1.0 - covered * c.opacity * light.shadow_darkness;
        if through <= 1e-4 {
            return 0.0;
        }
    }
    through
}

/// The light on one point of a surface facing `normal` (either way: the side
/// the camera sees is the one lit).
#[inline(always)]
pub fn light_at(lighting: &Lighting, point: V3, normal: V3, shine: f32, gloss: f32, own: i32, grain: f32) -> Amount {
    let mut amount = Amount::default();
    let to_eye = lighting.eye.minus(point);
    let eye_distance = to_eye.length();
    let v = if eye_distance > 1e-6 { to_eye.over(eye_distance) } else { V3::new(0.0, 0.0, -1.0) };
    let mut n = normal;
    if V3::dot(n, v) < 0.0 {
        n = n.negated(); // the side the camera sees
    }
    let exponent = 2.0f32 + gloss * gloss * 254.0;
    for light in lighting.lights() {
        if light.kind == AMBIENT {
            amount.multiply = amount.multiply.plus(light.colour);
            continue;
        }
        if light.kind == ENVIRONMENT {
            // From every side: all of its picture at once on a surface facing
            // this way, and what a mirror would show of it, blurred as Gloss
            // falls.
            amount.multiply = amount.multiply.plus(environment_light(light, n));
            if shine > 0.0 {
                let mirrored = n.times(2.0 * V3::dot(n, v)).minus(v);
                amount.add = amount.add.plus(environment_reflection(light, mirrored, gloss).times(shine));
            }
            continue;
        }
        let l;
        let mut strength = 1.0f32;
        if light.kind == SUN {
            l = light.direction.negated();
        } else {
            let to_light = light.position.minus(point);
            let distance = to_light.length();
            if distance < 1e-6 {
                continue;
            }
            l = to_light.over(distance);
            strength = falloff_at(light, distance);
            if light.kind == SPOT {
                strength *= cone_at(light, -V3::dot(l, light.direction));
            }
            if strength <= 0.0 {
                continue;
            }
        }
        let diffuse = V3::dot(n, l);
        if diffuse <= 0.0 {
            continue;
        }
        let through = gets_through(light, point, own, grain);
        if light.tints() && through < 1.0 {
            // What the layers in its way hold back of it comes as the shadow's
            // colour lets it.
            let (held, by) = (1.0 - through, diffuse * strength);
            let left = |light: f32, shadow: f32| light * by * held * shadow;
            amount.multiply = amount.multiply.plus(V3::new(left(light.colour.x, light.shadow_colour.x), left(light.colour.y, light.shadow_colour.y), left(light.colour.z, light.shadow_colour.z)));
        }
        strength *= through;
        if strength <= 0.0 {
            continue;
        }
        amount.multiply = amount.multiply.plus(light.colour.times(diffuse * strength));
        if shine > 0.0 {
            let h = l.plus(v);
            let length = h.length();
            if length > 1e-6 {
                let nh = V3::dot(n, h) / length;
                if nh > 0.0 {
                    // SAFETY: the C runtime's.
                    let power = unsafe { powf(nh, exponent) };
                    amount.add = amount.add.plus(light.colour.times(shine * power * strength));
                }
            }
        }
    }
    amount
}

/// shadowAt: how much the shadows darken a point, 0 to 1 -- the share of the
/// light landing on it that a caster holds back -- and as much of their colour,
/// each light's weighed by what is held of it.
#[inline(always)]
pub fn shadow_at(lighting: &Lighting, point: V3, normal: V3, own: i32, grain: f32) -> (f32, V3) {
    let to_eye = lighting.eye.minus(point);
    let mut n = normal;
    let toward = if to_eye.length() > 1e-6 { to_eye } else { V3::new(0.0, 0.0, -1.0) };
    if V3::dot(n, toward) < 0.0 {
        n = n.negated(); // the side the camera sees
    }
    let (mut reaching, mut held, mut tint) = (0.0f32, 0.0f32, V3::default());
    for light in lighting.lights() {
        // How bright the light is, as the eye weighs its colour.
        let bright = light.colour.x * 0.2126 + light.colour.y * 0.7152 + light.colour.z * 0.0722;
        if bright <= 0.0 {
            continue;
        }
        if light.kind == AMBIENT {
            reaching += bright;
            continue;
        }
        if light.kind == ENVIRONMENT {
            let all = environment_light(light, n);
            reaching += all.x * 0.2126 + all.y * 0.7152 + all.z * 0.0722;
            continue;
        }
        let l;
        let mut strength = 1.0f32;
        if light.kind == SUN {
            l = light.direction.negated();
        } else {
            let to_light = light.position.minus(point);
            let distance = to_light.length();
            if distance < 1e-6 {
                continue;
            }
            l = to_light.over(distance);
            strength = falloff_at(light, distance);
            if light.kind == SPOT {
                strength *= cone_at(light, -V3::dot(l, light.direction));
            }
            if strength <= 0.0 {
                continue;
            }
        }
        let diffuse = V3::dot(n, l);
        if diffuse <= 0.0 {
            continue;
        }
        let lands = bright * diffuse * strength;
        reaching += lands;
        if !light.casters().is_empty() {
            let back = lands * (1.0 - gets_through(light, point, own, grain));
            held += back;
            if light.tints() {
                tint = tint.plus(light.shadow_colour.times(back));
            }
        }
    }
    if reaching > 1e-6 {
        let part = |v: f32| clamp(v / reaching, 0.0, 1.0);
        (part(held), V3::new(part(tint.x), part(tint.y), part(tint.z)))
    } else {
        (0.0, V3::default())
    }
}

/// What shows of a layer the lights fall on.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Shows {
    /// All of it, lit.
    Lit,
    /// Only the shadows on it (Layer::shadowsOnly), in their own colour: black
    /// unless their light gives them another.
    Shadows,
    /// Itself, unlit, where shadows fall on it, and as much as they darken it.
    InShadow,
}

/// A channel of a premultiplied pixel.
trait Channel: Copy {
    /// Added before an integer channel is cut.
    const ROUND: f32;
    fn value(self) -> f32;
    fn from_value(v: f32) -> Self;
    fn clear(self) -> bool;
}
impl Channel for u8 {
    const ROUND: f32 = 0.5;
    #[inline(always)]
    fn value(self) -> f32 {
        f32::from(self)
    }
    #[inline(always)]
    fn from_value(v: f32) -> Self {
        cut(v) as u8
    }
    #[inline(always)]
    fn clear(self) -> bool {
        self == 0
    }
}
impl Channel for u16 {
    const ROUND: f32 = 0.5;
    #[inline(always)]
    fn value(self) -> f32 {
        f32::from(self)
    }
    #[inline(always)]
    fn from_value(v: f32) -> Self {
        cut(v) as u16
    }
    #[inline(always)]
    fn clear(self) -> bool {
        self == 0
    }
}
impl Channel for f32 {
    const ROUND: f32 = 0.0;
    #[inline(always)]
    fn value(self) -> f32 {
        self
    }
    #[inline(always)]
    fn from_value(v: f32) -> Self {
        v
    }
    #[inline(always)]
    fn clear(self) -> bool {
        self <= 0.0
    }
}

/// A run of premultiplied pixels lit by an amount that changes by a step from
/// one pixel to the next; R, G, B, A where each channel sits in a pixel.
///
/// # Safety
/// `row` holds pixels `from..to` of four `T` each.
#[inline(always)]
unsafe fn shade_run<T: Channel, const R: usize, const G: usize, const B: usize, const A: usize>(
    row: *mut u8, from: i32, to: i32, mut multiply: V3, mut add: V3, multiply_step: V3, add_step: V3,
) {
    let mut p = (row as *mut T).add(from.max(0) as usize * 4);
    for _ in from..to {
        let a = (*p.add(A)).value();
        if !(a <= 0.0) {
            // Premultiplied: no channel may come out brighter than the pixel is solid.
            *p.add(R) = T::from_value(clamp((*p.add(R)).value() * multiply.x + a * add.x, 0.0, a) + T::ROUND);
            *p.add(G) = T::from_value(clamp((*p.add(G)).value() * multiply.y + a * add.y, 0.0, a) + T::ROUND);
            *p.add(B) = T::from_value(clamp((*p.add(B)).value() * multiply.z + a * add.z, 0.0, a) + T::ROUND);
        }
        p = p.add(4);
        multiply = multiply.plus(multiply_step);
        add = add.plus(add_step);
    }
}

/// A run of premultiplied pixels where only the shadow on them shows: as solid
/// as each pixel was times how much the shadows darken it -- the first part of
/// `multiply`, stepping by `multiply_step`'s as shade_run's does -- and in their
/// colour, `add`, as much of it as they darken it.
///
/// # Safety
/// `row` holds pixels `from..to` of four `T` each.
#[inline(always)]
unsafe fn shadow_run<T: Channel, const R: usize, const G: usize, const B: usize, const A: usize>(
    row: *mut u8, from: i32, to: i32, mut multiply: V3, mut add: V3, multiply_step: V3, add_step: V3,
) {
    let mut p = (row as *mut T).add(from.max(0) as usize * 4);
    for _ in from..to {
        let a = (*p.add(A)).value();
        for (at, part) in [(R, add.x), (G, add.y), (B, add.z)] {
            *p.add(at) = if part > 0.0 && a > 0.0 { T::from_value(a * clamp(part, 0.0, 1.0) + T::ROUND) } else { T::from_value(0.0) };
        }
        if !(a <= 0.0) {
            *p.add(A) = T::from_value(a * clamp(multiply.x, 0.0, 1.0) + T::ROUND);
        }
        p = p.add(4);
        multiply = multiply.plus(multiply_step);
        add = add.plus(add_step);
    }
}

/// A run of premultiplied pixels that show as much as the shadows on them darken
/// them.
///
/// # Safety
/// `row` holds pixels `from..to` of four `T` each.
#[inline(always)]
unsafe fn revealed_run<T: Channel>(row: *mut u8, from: i32, to: i32, mut multiply: V3, multiply_step: V3) {
    let mut p = (row as *mut T).add(from.max(0) as usize * 4);
    for _ in from..to {
        let much = clamp(multiply.x, 0.0, 1.0);
        for at in 0..4 {
            *p.add(at) = T::from_value((*p.add(at)).value() * much + T::ROUND);
        }
        p = p.add(4);
        multiply = multiply.plus(multiply_step);
    }
}

/// The four formats a layer is lit in, as the C++ names them to the core.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Format {
    /// QImage::Format_RGBA8888_Premultiplied
    Rgba8888,
    /// QImage::Format_RGBA64_Premultiplied
    Rgba64,
    /// QImage::Format_RGBA32FPx4_Premultiplied
    Rgba32f,
    /// QImage::Format_ARGB32_Premultiplied (little-endian: B, G, R, A)
    Argb32,
}

impl Format {
    fn from_code(code: i32) -> Option<Format> {
        Some(match code {
            0 => Format::Rgba8888,
            1 => Format::Rgba64,
            2 => Format::Rgba32f,
            3 => Format::Argb32,
            _ => return None,
        })
    }
    /// # Safety
    /// As shade_run.
    #[inline(always)]
    unsafe fn shade(self, row: *mut u8, from: i32, to: i32, multiply: V3, add: V3, multiply_step: V3, add_step: V3) {
        match self {
            Format::Rgba8888 => shade_run::<u8, 0, 1, 2, 3>(row, from, to, multiply, add, multiply_step, add_step),
            Format::Rgba64 => shade_run::<u16, 0, 1, 2, 3>(row, from, to, multiply, add, multiply_step, add_step),
            Format::Rgba32f => shade_run::<f32, 0, 1, 2, 3>(row, from, to, multiply, add, multiply_step, add_step),
            Format::Argb32 => shade_run::<u8, 2, 1, 0, 3>(row, from, to, multiply, add, multiply_step, add_step),
        }
    }
    /// A run of pixels with only the shadow on them showing (shadow_run).
    ///
    /// # Safety
    /// As shade_run.
    #[inline(always)]
    unsafe fn shadow(self, row: *mut u8, from: i32, to: i32, multiply: V3, add: V3, multiply_step: V3, add_step: V3) {
        match self {
            Format::Rgba8888 => shadow_run::<u8, 0, 1, 2, 3>(row, from, to, multiply, add, multiply_step, add_step),
            Format::Rgba64 => shadow_run::<u16, 0, 1, 2, 3>(row, from, to, multiply, add, multiply_step, add_step),
            Format::Rgba32f => shadow_run::<f32, 0, 1, 2, 3>(row, from, to, multiply, add, multiply_step, add_step),
            Format::Argb32 => shadow_run::<u8, 2, 1, 0, 3>(row, from, to, multiply, add, multiply_step, add_step),
        }
    }
    /// A run of pixels shown as far as the shadows on them go (revealed_run).
    ///
    /// # Safety
    /// As shade_run.
    #[inline(always)]
    unsafe fn reveal(self, row: *mut u8, from: i32, to: i32, multiply: V3, multiply_step: V3) {
        match self {
            Format::Rgba8888 | Format::Argb32 => revealed_run::<u8>(row, from, to, multiply, multiply_step),
            Format::Rgba64 => revealed_run::<u16>(row, from, to, multiply, multiply_step),
            Format::Rgba32f => revealed_run::<f32>(row, from, to, multiply, multiply_step),
        }
    }
    /// Shaded as the picture is lit, or with only its shadows showing, or itself
    /// in them.
    ///
    /// # Safety
    /// As shade_run.
    #[inline(always)]
    #[allow(clippy::too_many_arguments)]
    unsafe fn paint(self, shows: Shows, row: *mut u8, from: i32, to: i32, multiply: V3, add: V3, multiply_step: V3, add_step: V3) {
        match shows {
            Shows::Lit => self.shade(row, from, to, multiply, add, multiply_step, add_step),
            Shows::Shadows => self.shadow(row, from, to, multiply, add, multiply_step, add_step),
            Shows::InShadow => self.reveal(row, from, to, multiply, multiply_step),
        }
    }
    /// Every pixel of a picture cleared to transparent.
    ///
    /// # Safety
    /// `pixels` holds `height` rows of `stride` bytes, `width` pixels each.
    pub unsafe fn clear_all(self, pixels: *mut u8, stride: isize, width: i32, height: i32) {
        let bytes = match self {
            Format::Rgba8888 | Format::Argb32 => 4,
            Format::Rgba64 => 8,
            Format::Rgba32f => 16,
        } * width.max(0) as usize;
        for y in 0..height.max(0) {
            std::ptr::write_bytes(pixels.offset(stride * y as isize), 0, bytes);
        }
    }
    /// # Safety
    /// `row` holds pixel x.
    #[inline(always)]
    unsafe fn transparent(self, row: *const u8, x: i32) -> bool {
        let x = x as usize;
        match self {
            Format::Rgba64 => (*(row as *const u16).add(x * 4 + 3)).clear(),
            Format::Rgba32f => (*(row as *const f32).add(x * 4 + 3)).clear(),
            Format::Argb32 | Format::Rgba8888 => (*row.add(x * 4 + 3)).clear(),
        }
    }
}

/// Where the picture's device pixels lie on the layer's plane: the inverse of
/// the layer's way to the device (QTransform's m11, m12, m13, m21, m22, m23,
/// dx, dy, m33) and the plane in the scene (its corner, and where one unit
/// across and down take it).
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct Plane {
    pub to_local: [f64; 9],
    pub origin_x: i32,
    pub origin_y: i32,
    pub corner: V3,
    pub across: V3,
    pub down: V3,
    pub normal: V3,
}

impl Plane {
    /// Where a device pixel's centre falls on the layer's plane, in the scene.
    #[inline(always)]
    fn point_at(&self, x: f64, y: f64) -> V3 {
        let t = &self.to_local;
        let x = x + (f64::from(self.origin_x) + 0.5);
        let y = y + (f64::from(self.origin_y) + 0.5);
        let w = t[2] * x + t[5] * y + t[8];
        let safe = if w.abs() < 1e-12 { 1e-12 } else { w };
        let u = (t[0] * x + t[3] * y + t[6]) / safe;
        let v = (t[1] * x + t[4] * y + t[7]) / safe;
        self.corner.plus(self.across.times(u as f32)).plus(self.down.times(v as f32))
    }

    /// The same, and how far apart in the scene the pixels lie there: the mean of
    /// how far the next one across is and the next one down, as areas have it.
    #[inline(always)]
    fn seen_at(&self, x: f64, y: f64) -> (V3, f32) {
        let t = &self.to_local;
        let x = x + (f64::from(self.origin_x) + 0.5);
        let y = y + (f64::from(self.origin_y) + 0.5);
        let w = t[2] * x + t[5] * y + t[8];
        let safe = if w.abs() < 1e-12 { 1e-12 } else { w };
        let u = (t[0] * x + t[3] * y + t[6]) / safe;
        let v = (t[1] * x + t[4] * y + t[7]) / safe;
        let apart = |k: usize| {
            let (du, dv) = ((t[k] - u * t[k + 2]) / safe, (t[k + 1] - v * t[k + 2]) / safe);
            self.across.times(du as f32).plus(self.down.times(dv as f32)).length()
        };
        (self.corner.plus(self.across.times(u as f32)).plus(self.down.times(v as f32)), (apart(0) * apart(3)).sqrt())
    }
}

/// A layer's picture lit where it lies (lightLayerImage, after the plane is
/// known): `on_frame` is where the picture's top left pixel lies in the frame,
/// so the grid is laid on the same points whichever band it is drawn in.
/// `shows`: all of it, lit; or only the shadows on it (Layer::shadowsOnly),
/// black, as solid as each pixel times how much they darken it there (shadow_at)
/// -- or itself as far as they do -- and nothing at all when no light throws one.
/// Where a shadow is as soft as where it falls makes it, every pixel is worked
/// out by itself: what is finer than the grid is there to be seen.
///
/// # Safety
/// `pixels` holds `height` rows of `stride` bytes, `width` pixels of the
/// format each, nobody else's; the lighting's lights and casters are alive.
#[allow(clippy::too_many_arguments)]
pub unsafe fn light_layer(
    pixels: *mut u8, stride: isize, width: i32, height: i32, format: Format, lighting: &Lighting, plane: &Plane, shine: f32,
    gloss: f32, own: i32, shows: Shows, on_frame_x: i32, on_frame_y: i32, rows: Parallel,
) {
    if width <= 0 || height <= 0 {
        return;
    }
    if shows != Shows::Lit && !lighting.lights().iter().any(|l| !l.casters().is_empty()) {
        format.clear_all(pixels, stride, width, height);
        return;
    }
    let exact = lighting.lights().iter().any(Light::exact);
    // Eight bits a channel, sixteen pixels at a time (lots.rs).
    match (format, exact) {
        (Format::Rgba8888, true) => return lots::every_pixel::<0, 16>(pixels, stride, width, height, lighting, plane, shine, gloss, own, shows, rows),
        (Format::Argb32, true) => return lots::every_pixel::<16, 0>(pixels, stride, width, height, lighting, plane, shine, gloss, own, shows, rows),
        (Format::Rgba8888, false) => return lots::by_grid::<0, 16>(pixels, stride, width, height, lighting, plane, shine, gloss, own, shows, [on_frame_x, on_frame_y], rows),
        (Format::Argb32, false) => return lots::by_grid::<16, 0>(pixels, stride, width, height, lighting, plane, shine, gloss, own, shows, [on_frame_x, on_frame_y], rows),
        _ => {}
    }
    plainly(pixels, stride, width, height, format, lighting, plane, shine, gloss, own, shows, on_frame_x, on_frame_y, rows);
}

/// light_layer pixel by pixel: for pictures of more than eight bits a channel, and what
/// `lots` is held to.
///
/// # Safety
/// As light_layer.
#[allow(clippy::too_many_arguments)]
unsafe fn plainly(
    pixels: *mut u8, stride: isize, width: i32, height: i32, format: Format, lighting: &Lighting, plane: &Plane, shine: f32,
    gloss: f32, own: i32, shows: Shows, on_frame_x: i32, on_frame_y: i32, rows: Parallel,
) {
    let px = Out(pixels);
    let row_at = move |y: i32| px.at().offset(stride * y as isize);
    let none = V3::default();
    let normal = plane.normal;
    if lighting.lights().iter().any(Light::exact) {
        share(rows, height, &{
            #[inline(always)]
            |from, to| {
                for y in from..to {
                    let row = row_at(y);
                    for x in 0..width {
                        // SAFETY: pixel x of this worker's row.
                        if unsafe { format.transparent(row, x) } {
                            continue;
                        }
                        let (point, grain) = plane.seen_at(f64::from(x), f64::from(y));
                        let amount = amount_of(lighting, point, normal, (shine, gloss), own, shows, grain);
                        // SAFETY: as above.
                        unsafe { format.paint(shows, row, x, x + 1, amount.multiply, amount.add, none, none) };
                    }
                }
            }
        });
        return;
    }

    // What a point is given: its light, or -- showing only the shadows on it --
    // how much they darken it, the same in all three parts.
    let amount_at = {
        #[inline(always)]
        |point: V3| amount_of(lighting, point, normal, (shine, gloss), own, shows, 0.0)
    };
    // Suns and ambient light alone, and no highlight: the same everywhere. (A
    // shadow never is: a light that throws one is a lamp's or a sun's.)
    let mut uniform = shows == Shows::Lit;
    for light in lighting.lights() {
        uniform &= light.kind == AMBIENT || (light.kind == ENVIRONMENT && shine <= 0.0) || (light.kind == SUN && shine <= 0.0 && light.casters().is_empty());
    }
    if uniform {
        let amount = amount_at(plane.point_at(f64::from(width) / 2.0, f64::from(height) / 2.0));
        share(rows, height, &|from, to| {
            for y in from..to {
                // SAFETY: row y, this worker's.
                unsafe { format.paint(shows, row_at(y), 0, width, amount.multiply, amount.add, none, none) };
            }
        });
        return;
    }

    // Worked out every fourth pixel and blended between, the grid laid on the
    // frame, with a point to spare all round (lights.cpp says why).
    const CELL: i32 = 4;
    let ox = ((on_frame_x % CELL) + CELL) % CELL;
    let oy = ((on_frame_y % CELL) + CELL) % CELL;
    let cell_columns = (width + ox + CELL - 1) / CELL;
    let cell_rows = (height + oy + CELL - 1) / CELL;
    let columns = cell_columns + 3;
    let grid_rows = cell_rows + 3;
    let points = (columns as usize) * (grid_rows as usize);
    let mut grid = vec![Amount::default(); points];
    {
        let into = Out(grid.as_mut_ptr());
        share(rows, columns * grid_rows, &{
            #[inline(always)]
            |from, to| {
                for n in from..to {
                    let x = f64::from((n % columns - 1) * CELL - ox);
                    let y = f64::from((n / columns - 1) * CELL - oy);
                    let amount = amount_at(plane.point_at(x, y));
                    // SAFETY: point n, this worker's.
                    unsafe { *into.at().add(n as usize) = amount };
                }
            }
        });
    }
    let at = |gx: i32, gy: i32| -> &Amount {
        &grid[(gy.clamp(0, grid_rows - 1) * columns + gx.clamp(0, columns - 1)) as usize]
    };
    let second = |a: &Amount, b: &Amount, c: &Amount| -> f32 {
        let m = a.multiply.plus(c.multiply).minus(b.multiply.times(2.0));
        let d = a.add.plus(c.add).minus(b.add.times(2.0));
        max_list(&[m.x.abs(), m.y.abs(), m.z.abs(), d.x.abs(), d.y.abs(), d.z.abs()])
    };
    // Only the outermost points, which no pixel reads, borrow from the point inside.
    let mut bend = vec![0f32; points];
    {
        let into = Out(bend.as_mut_ptr());
        share(rows, columns * grid_rows, &|from, to| {
            for n in from..to {
                let (gx, gy) = (n % columns, n / columns);
                let x = gx.clamp(1, 1.max(columns - 2));
                let y = gy.clamp(1, 1.max(grid_rows - 2));
                let value = max2(
                    second(at(x - 1, gy), at(x, gy), at(x + 1, gy)),
                    second(at(gx, y - 1), at(gx, y), at(gx, y + 1)),
                );
                // SAFETY: point n, this worker's.
                unsafe { *into.at().add(n as usize) = value };
            }
        });
    }
    const SHARPEST: f32 = 0.016; // an eighth of it is half of one 8-bit step
    let (grid, bend) = (&grid, &bend);
    share(rows, height, &{
        #[inline(always)]
        |from, to| {
            for y in from..to {
                let row = row_at(y);
                let cy = (y + oy) / CELL;
                let fy = (y + oy - cy * CELL) as f32 / CELL as f32;
                for cx in 0..cell_columns {
                    let start = cx * CELL - ox;
                    let (x0, x1) = (0.max(start), width.min(start + CELL));
                    if x0 >= x1 {
                        continue;
                    }
                    let here = (cy + 1) as usize * columns as usize + (cx + 1) as usize;
                    let c = columns as usize;
                    if max_list(&[bend[here], bend[here + 1], bend[here + c], bend[here + c + 1]]) < SHARPEST {
                        let (a00, a10, a01, a11) = (&grid[here], &grid[here + 1], &grid[here + c], &grid[here + c + 1]);
                        let mut left_multiply = a00.multiply.plus(a01.multiply.minus(a00.multiply).times(fy));
                        let right_multiply = a10.multiply.plus(a11.multiply.minus(a10.multiply).times(fy));
                        let mut left_add = a00.add.plus(a01.add.minus(a00.add).times(fy));
                        let right_add = a10.add.plus(a11.add.minus(a10.add).times(fy));
                        let multiply_step = right_multiply.minus(left_multiply).times(1.0 / CELL as f32);
                        let add_step = right_add.minus(left_add).times(1.0 / CELL as f32);
                        // A cell cut by the picture's left edge starts part way
                        // along, stepped there the way the run itself steps.
                        for _ in start..x0 {
                            left_multiply = left_multiply.plus(multiply_step);
                            left_add = left_add.plus(add_step);
                        }
                        // SAFETY: pixels x0..x1 of this worker's row.
                        unsafe { format.paint(shows, row, x0, x1, left_multiply, left_add, multiply_step, add_step) };
                        continue;
                    }
                    for x in x0..x1 {
                        // SAFETY: pixel x of this worker's row.
                        if unsafe { format.transparent(row, x) } {
                            continue;
                        }
                        let amount = amount_at(plane.point_at(f64::from(x), f64::from(y)));
                        // SAFETY: as above.
                        unsafe { format.paint(shows, row, x, x + 1, amount.multiply, amount.add, none, none) };
                    }
                }
            }
        }
    });
}

/// What a point of a plane is given: its light, or how much the shadows on it
/// darken it, the same in all three parts, and their colour.
#[inline(always)]
fn amount_of(lighting: &Lighting, point: V3, normal: V3, (shine, gloss): (f32, f32), own: i32, shows: Shows, grain: f32) -> Amount {
    if shows == Shows::Lit {
        return light_at(lighting, point, normal, shine, gloss, own, grain);
    }
    let (shadow, tint) = shadow_at(lighting, point, normal, own, grain);
    Amount { multiply: V3::new(shadow, shadow, shadow), add: tint }
}

/// A row of a picture (premultiplied RGBA, eight bits each) lit where it lies,
/// every pixel by itself: `pixels` are those of row `y` from column `x` on.
#[allow(clippy::too_many_arguments)]
pub fn light_row(pixels: &mut [u8], (x, y): (usize, usize), lighting: &Lighting, plane: &Plane, shine: f32, gloss: f32, own: i32, shows: Shows) {
    let none = V3::default();
    let exact = lighting.lights().iter().any(Light::exact);
    for (k, pixel) in pixels.chunks_exact_mut(4).enumerate() {
        if pixel[3] == 0 {
            continue;
        }
        let (at_x, at_y) = ((x + k) as f64, y as f64);
        let (point, grain) = if exact { plane.seen_at(at_x, at_y) } else { (plane.point_at(at_x, at_y), 0.0) };
        let amount = amount_of(lighting, point, plane.normal, (shine, gloss), own, shows, grain);
        // SAFETY: a pixel of four bytes, borrowed here.
        unsafe { Format::Rgba8888.paint(shows, pixel.as_mut_ptr(), 0, 1, amount.multiply, amount.add, none, none) };
    }
}

pub mod ffi {
    use super::*;
    use crate::tracker::ParallelFor;
    use std::ffi::c_void;

    /// lightAt: the light on one point.
    ///
    /// # Safety
    /// `lighting` and what it points to are the host's, alive for the call.
    #[no_mangle]
    pub unsafe extern "C" fn wavy_light_at(
        lighting: *const Lighting, point: *const V3, normal: *const V3, shine: f32, gloss: f32, own: i32, out: *mut Amount,
    ) {
        let (Some(lighting), Some(point), Some(normal)) = (lighting.as_ref(), point.as_ref(), normal.as_ref()) else { return };
        if !out.is_null() {
            *out = light_at(lighting, *point, *normal, shine, gloss, own, 0.0);
        }
    }

    /// lightGetsThrough: how much of one light reaches a point.
    ///
    /// # Safety
    /// As wavy_light_at.
    #[no_mangle]
    pub unsafe extern "C" fn wavy_light_gets_through(light: *const Light, point: *const V3, own: i32) -> f32 {
        match (light.as_ref(), point.as_ref()) {
            (Some(light), Some(point)) => gets_through(light, *point, own, 0.0),
            _ => 1.0,
        }
    }

    /// lightLayerImage's pixels: `format` 0 RGBA8888, 1 RGBA64, 2 RGBA32F,
    /// 3 ARGB32, all premultiplied. 1 when the format is none of them (nothing
    /// is lit).
    ///
    /// # Safety
    /// The picture, lighting and plane hold what they say.
    #[no_mangle]
    pub unsafe extern "C" fn wavy_light_layer(
        pixels: *mut u8, stride: i64, width: i32, height: i32, format: i32, lighting: *const Lighting, plane: *const Plane, shine: f32,
        gloss: f32, own: i32, on_frame_x: i32, on_frame_y: i32, rows: Option<ParallelFor>, host: *mut c_void,
    ) -> i32 {
        let (Some(format), Some(lighting), Some(plane), Some(rows)) = (Format::from_code(format), lighting.as_ref(), plane.as_ref(), rows)
        else {
            return 1;
        };
        if pixels.is_null() {
            return 1;
        }
        light_layer(pixels, stride as isize, width, height, format, lighting, plane, shine, gloss, own, Shows::Lit, on_frame_x, on_frame_y, Parallel { run: rows, host });
        0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hypot_as_msvc() {
        assert_eq!(hypot3(3.0, 4.0, 12.0), 13.0);
        assert_eq!(hypot3(f32::INFINITY, f32::NAN, 1.0), f32::INFINITY);
        assert!(hypot3(f32::NAN, 1.0, 2.0).is_nan());
        assert_eq!(hypot3(1e30, 1.0, 1.0), 1e30);
        assert_eq!(hypot3(0.0, 0.0, 0.0), 0.0);
    }

    #[test]
    fn a_sun_head_on_lights_fully() {
        let sun = Light {
            kind: SUN,
            falloff: 0,
            colour: V3::new(1.0, 0.5, 0.25),
            position: V3::default(),
            direction: V3::new(0.0, 0.0, 1.0),
            cone_outer: -1.0,
            cone_inner: -1.0,
            radius: 0.0,
            reach: 0.0,
            shadow_darkness: 1.0,
            casters: std::ptr::null(),
            caster_count: 0,
            environment: std::ptr::null(),
            to_environment: [0.0; 16],
            ..Light::default()
        };
        let lighting = Lighting { eye: V3::new(0.0, 0.0, -100.0), lights: &sun, light_count: 1 };
        let amount = light_at(&lighting, V3::default(), V3::new(0.0, 0.0, 1.0), 0.0, 0.0, -1, 0.0);
        assert_eq!(amount.multiply, V3::new(1.0, 0.5, 0.25));
        assert_eq!(amount.add, V3::default());
    }

    #[test]
    fn max_of_a_list_skips_what_is_no_number_when_short() {
        assert_eq!(max_list(&[f32::NAN, 0.5, 0.3]), 0.5);
        assert_eq!(max_list(&[0.1, 0.9, 0.3, 0.7, 0.2, 0.4]), 0.9);
    }
}
