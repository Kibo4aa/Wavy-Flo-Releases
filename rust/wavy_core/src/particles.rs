//! Particle layers: every particle alive at a moment, worked out from its age
//! alone -- where it was born, how fast and which way it left, gravity, wind
//! and drag in closed form, a smooth wobble on top (particles.cpp `simulate`,
//! moved term for term). What only the project knows, the core asks of it:
//! the sliders' values at each particle's birth, where the layer was then.
//! The colour is Qt's own type and stays with the C++, made from the life and
//! the hue's shift handed back here.

use std::collections::HashMap;
use std::hash::{BuildHasherDefault, Hasher};

const PI: f64 = std::f64::consts::PI;

/// The sliders a particle takes at its birth, as the host is asked for them.
pub const LIFE: usize = 0;
pub const SPEED: usize = 1;
pub const DIRECTION: usize = 2;
pub const SPREAD: usize = 3;
pub const WIND: usize = 4;
pub const GRAVITY: usize = 5;
pub const TURBULENCE: usize = 6;
pub const SIZE: usize = 7;
pub const SPIN: usize = 8;
pub const SLOTS: usize = 9;

/// The layer's settings, each already clamped as particles.cpp `settingsOf` clamps it.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct Settings {
    /// 0 point, 1 line, 2 box, 3 disc, 4 ring, 5 the layer's own area.
    pub emitter: i32,
    pub burst: i32,
    pub max_particles: i32,
    pub random_rotation: u32,
    pub seed: u32,
    pub reserved: u32,
    pub emitter_width: f64,
    pub emitter_height: f64,
    pub color_variance: f64,
    pub size_variance: f64,
    pub speed_variance: f64,
    pub life_variance: f64,
    pub size_end: f64,
    pub fade_in: f64,
    pub fade_out: f64,
    pub opacity: f64,
    pub opacity_variance: f64,
    pub drag: f64,
    pub turbulence_frequency: f64,
    pub preroll: f64,
    pub depth: f64,
    pub speed_z: f64,
}

/// A QTransform: its nine numbers as m11 m12 m13 m21 m22 m23 m31 m32 m33,
/// and the kind Qt takes it for (`type()`: 0 none, 1 translate, 2 scale,
/// 4 rotate, 8 shear, 16 project), which decides how Qt maps a point.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Transform {
    pub m: [f64; 9],
    pub kind: i32,
    pub reserved: i32,
}

impl Transform {
    /// QTransform::map(QPointF), its arithmetic for each kind.
    pub fn map(&self, x: f64, y: f64) -> (f64, f64) {
        let m = &self.m;
        match self.kind {
            0 => (x, y),
            1 => (x + m[6], y + m[7]),
            2 => (m[0] * x + m[6], m[4] * y + m[7]),
            _ => {
                let mut nx = m[0] * x + m[3] * y + m[6];
                let mut ny = m[1] * x + m[4] * y + m[7];
                if self.kind == 16 {
                    let mut w = m[2] * x + m[5] * y + m[8];
                    if w < 0.000001 {
                        w = 0.000001; // Qt's Q_NEAR_CLIP
                    }
                    w = 1.0 / w;
                    nx *= w;
                    ny *= w;
                }
                (nx, ny)
            }
        }
    }
}

/// One particle as the core hands it back. The C++ makes its colour: the
/// start and end colours mixed by `life`, the hue moved by `hue_shift` (a
/// share of the circle) when the layer's colours vary.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Particle {
    pub x: f64,
    pub y: f64,
    pub vx: f64,
    pub vy: f64,
    pub size: f64,
    pub rotation: f64,
    pub opacity: f64,
    pub life: f64,
    pub flutter: f64,
    pub z: f64,
    pub velocity_z: f64,
    pub hue_shift: f64,
}

/// How many particles have been born by simulated time tau, and when the
/// n-th one was: straight division when the rate never changes, a table of
/// the count born by each step otherwise.
pub struct Emission<'a> {
    pub steady: bool,
    pub rate: f64,
    pub step: f64,
    pub table: &'a [f64],
}

impl Emission<'_> {
    pub fn born(&self, tau: f64) -> f64 {
        if tau <= 0.0 {
            return 0.0;
        }
        if self.steady {
            return self.rate * tau;
        }
        let at = tau / self.step;
        let k = at as usize;
        let table = self.table;
        if table.is_empty() || k >= table.len() - 1 {
            return table.last().copied().unwrap_or(0.0);
        }
        table[k] + (table[k + 1] - table[k]) * (at - k as f64)
    }
    pub fn when(&self, n: f64) -> f64 {
        if self.steady {
            return if self.rate > 0.0 { n / self.rate } else { 1e300 };
        }
        let table = self.table;
        match table.last() {
            Some(&last) if !(n > last) => {}
            _ => return 1e300,
        }
        // std::lower_bound: the first count not below n.
        let k = table.partition_point(|&v| v < n).max(1);
        let (Some(&a), Some(&b)) = (table.get(k - 1), table.get(k)) else { return 1e300 };
        let f = if b > a { (n - a) / (b - a) } else { 0.0 };
        ((k - 1) as f64 + f) * self.step
    }
}

/// What the core asks of the project.
pub trait Host {
    /// A slider's value at a layer frame.
    fn value(&mut self, slot: usize, frame: f64) -> f64;
    /// The layer's world transform at layer frame `quarter` / 4.
    fn birth_transform(&mut self, quarter: i64) -> Transform;
    /// How many particles there may be: no more are pushed.
    fn reserve(&mut self, count: usize);
    fn push(&mut self, particle: &Particle);
}

/// A frame of a layer: its settings and what the project said of it.
pub struct Input<'a> {
    pub settings: Settings,
    /// Simulated time: the layer's seconds and the pre-roll.
    pub tau: f64,
    pub fps: f64,
    /// The longest any particle can live.
    pub longest: f64,
    pub emission: Emission<'a>,
    /// Born in world space: the layer's world transform now, inverted, and
    /// how much it scales.
    pub world: Option<(Transform, f64)>,
    /// The layer's own area (left, top, width, height), for emitter 5.
    pub area: [f64; 4],
    /// The sliders whose value is the same at every frame: the C++ asked
    /// each particle's, and got this every time.
    pub constants: [Option<f64>; SLOTS],
}

fn mix_hash(mut h: u32) -> u32 {
    h ^= h >> 16;
    h = h.wrapping_mul(0x7feb352d);
    h ^= h >> 15;
    h = h.wrapping_mul(0x846ca68b);
    h ^= h >> 16;
    h
}

/// A number 0..1 for particle `index`, draw `k`: the same on every render.
fn random01(seed: u32, index: i64, k: i32) -> f64 {
    let h = mix_hash(
        seed.wrapping_mul(0x9e3779b9)
            ^ (index as u32).wrapping_mul(0x85ebca6b)
            ^ (((index as u64) >> 32) as u32).wrapping_mul(0x27d4eb2f)
            ^ (k as u32).wrapping_mul(0xc2b2ae35),
    );
    f64::from(h & 0xffffff) / 16777216.0
}

fn signed_random(seed: u32, index: i64, k: i32) -> f64 {
    random01(seed, index, k) * 2.0 - 1.0
}

/// A double to an int64 as MSVC converts one: past the range, or NaN, the lowest.
fn trunc_i64(v: f64) -> i64 {
    if v.is_nan() || v < -9223372036854775808.0 || v >= 9223372036854775808.0 {
        i64::MIN
    } else {
        v as i64
    }
}

/// Smooth noise -1..1 along one axis, the same stream for the same stream number.
fn smooth_noise(stream: u32, x: f64) -> f64 {
    let floor_x = x.floor();
    let i = trunc_i64(floor_x);
    let f = x - floor_x;
    let s = f * f * (3.0 - 2.0 * f);
    let a = random01(stream, i, 91) * 2.0 - 1.0;
    let b = random01(stream, i.wrapping_add(1), 91) * 2.0 - 1.0;
    a + (b - a) * s
}

/// std::max(a, b) and std::min(a, b): the first unless the second is
/// strictly beyond it.
fn max(a: f64, b: f64) -> f64 {
    if a < b {
        b
    } else {
        a
    }
}
fn min(a: f64, b: f64) -> f64 {
    if b < a {
        b
    } else {
        a
    }
}
fn clamp(v: f64, low: f64, high: f64) -> f64 {
    if v < low {
        low
    } else if high < v {
        high
    } else {
        v
    }
}

/// The birth transforms by quarter frame: an integer's own bits, mixed.
#[derive(Default)]
struct Mixed(u64);
impl Hasher for Mixed {
    fn finish(&self) -> u64 {
        self.0
    }
    fn write(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.0 = (self.0 ^ u64::from(b)).wrapping_mul(0x100000001b3);
        }
    }
    fn write_i64(&mut self, v: i64) {
        self.0 = (v as u64).wrapping_mul(0x9e3779b97f4a7c15);
    }
}

pub fn simulate(input: &Input, host: &mut impl Host) {
    let set = &input.settings;
    let tau = input.tau;
    let fps = input.fps;
    let emission = &input.emission;
    // The layer frame a moment of simulated time corresponds to; the pre-roll
    // runs on the layer's first values.
    let frame_at = |time: f64| max(0.0, (time - set.preroll) * fps);

    // Who could be alive: the burst, then the steady stream, newest last.
    let mut candidates: Vec<(i64, f64)> = Vec::new();
    if set.burst > 0 && tau < input.longest {
        candidates.extend((0..set.burst).map(|i| (-1 - i64::from(i), 0.0)));
    }
    let first = (emission.born(max(0.0, tau - input.longest)) - 1e-9).ceil();
    let last = (emission.born(tau) - 1e-9).floor();
    if last >= first && last.is_finite() {
        let to = trunc_i64(last);
        let from = trunc_i64(first).max(to.wrapping_sub(i64::from(set.max_particles)).wrapping_add(1));
        if from <= to {
            candidates.reserve(usize::try_from(to - from).unwrap_or(0).saturating_add(1).min(1 << 20));
            candidates.extend((from..=to).map(|i| (i, emission.when(i as f64))));
        }
    }
    let most = usize::try_from(set.max_particles).unwrap_or(usize::MAX);
    if candidates.len() > most {
        candidates.drain(..candidates.len() - most);
    }

    let world_scale = input.world.map_or(1.0, |(_, scale)| scale);
    let mut births: HashMap<i64, Transform, BuildHasherDefault<Mixed>> = HashMap::default();
    host.reserve(candidates.len());
    let seed = set.seed;
    for &(index, birth) in &candidates {
        let age = tau - birth;
        if age < 0.0 {
            continue;
        }
        let born_frame = frame_at(birth);
        let mut at = |slot: usize| match input.constants[slot] {
            Some(v) => v,
            None => host.value(slot, born_frame),
        };
        let life = max(0.05, at(LIFE) * (1.0 + signed_random(seed, index, 1) * set.life_variance));
        if age >= life {
            continue;
        }
        let t01 = age / life;
        // Where on the emitter it was born.
        let a = random01(seed, index, 2);
        let b = random01(seed, index, 3);
        let (ox, oy) = match set.emitter {
            1 => ((a - 0.5) * set.emitter_width, 0.0),
            2 => ((a - 0.5) * set.emitter_width, (b - 0.5) * set.emitter_height),
            3 => {
                let r = a.sqrt();
                let angle = b * 2.0 * PI;
                (angle.cos() * r * set.emitter_width / 2.0, angle.sin() * r * set.emitter_height / 2.0)
            }
            4 => {
                let angle = b * 2.0 * PI;
                (angle.cos() * set.emitter_width / 2.0, angle.sin() * set.emitter_height / 2.0)
            }
            5 => (input.area[0] + a * input.area[2], input.area[1] + b * input.area[3]),
            _ => (0.0, 0.0),
        };
        // How it left, and what pulls on it: all as they were at its birth.
        let speed = max(0.0, at(SPEED) * (1.0 + signed_random(seed, index, 4) * set.speed_variance));
        let direction = (at(DIRECTION) + signed_random(seed, index, 5) * at(SPREAD) / 2.0) * PI / 180.0;
        let (v0x, v0y) = (direction.sin() * speed, -direction.cos() * speed); // 0 degrees is straight up
        let (pull_x, pull_y) = (at(WIND), at(GRAVITY));
        let (mut tx, mut ty, vx, vy);
        if set.drag > 1e-6 {
            let k = set.drag;
            let decay = (-k * age).exp();
            let (terminal_x, terminal_y) = (pull_x / k, pull_y / k);
            let along = (1.0 - decay) / k;
            tx = terminal_x * age + (v0x - terminal_x) * along;
            ty = terminal_y * age + (v0y - terminal_y) * along;
            vx = terminal_x + (v0x - terminal_x) * decay;
            vy = terminal_y + (v0y - terminal_y) * decay;
        } else {
            let half = 0.5 * age * age;
            tx = v0x * age + pull_x * half;
            ty = v0y * age + pull_y * half;
            vx = v0x + pull_x * age;
            vy = v0y + pull_y * age;
        }
        // A wobble on top, growing in over the first moments of its life.
        let turbulence = at(TURBULENCE);
        if turbulence != 0.0 && set.turbulence_frequency > 0.0 {
            let phase = age * set.turbulence_frequency;
            let grow = min(1.0, phase);
            let stream = mix_hash(seed ^ (index as u32).wrapping_mul(0x9e3779b9));
            let strength = turbulence * grow;
            tx += smooth_noise(stream, phase + 17.3) * strength;
            ty += smooth_noise(stream ^ 0x5bd1e995, phase + 3.1) * strength;
        }
        let mut p = Particle::default();
        // Depth, for a 3D layer that asks for it: born somewhere in the Depth
        // front to back, carried by Z Speed (slowed by drag like the rest),
        // and wobbled by the turbulence the same way it wobbles them sideways.
        if set.depth > 0.0 || set.speed_z != 0.0 {
            let vz = set.speed_z * (1.0 + signed_random(seed, index, 15) * set.speed_variance);
            let mut z = signed_random(seed, index, 14) * set.depth / 2.0;
            if set.drag > 1e-6 {
                let decay = (-set.drag * age).exp();
                z += vz * (1.0 - decay) / set.drag;
                p.velocity_z = vz * decay;
            } else {
                z += vz * age;
                p.velocity_z = vz;
            }
            if turbulence != 0.0 && set.turbulence_frequency > 0.0 {
                let phase = age * set.turbulence_frequency;
                let stream = mix_hash(seed ^ (index as u32).wrapping_mul(0x9e3779b9)) ^ 0x27d4eb2f;
                z += smooth_noise(stream, phase + 9.7) * turbulence * min(1.0, phase);
            }
            p.z = z;
        }
        let size_at_birth = at(SIZE);
        let spin_at_birth = at(SPIN);
        if let Some((inverse, _)) = &input.world {
            let quarter = (born_frame * 4.0).round() as i64;
            let born = *births.entry(quarter).or_insert_with(|| host.birth_transform(quarter));
            let (bx, by) = born.map(ox, oy);
            (p.x, p.y) = inverse.map(bx + tx, by + ty);
            let (mx, my) = inverse.map(vx, vy);
            let (zx, zy) = inverse.map(0.0, 0.0);
            (p.vx, p.vy) = (mx - zx, my - zy);
        } else {
            (p.x, p.y) = (ox + tx, oy + ty);
            (p.vx, p.vy) = (vx, vy);
        }
        let size = max(0.0, size_at_birth * (1.0 + signed_random(seed, index, 6) * set.size_variance));
        p.size = size * (1.0 + (set.size_end - 1.0) * t01) / world_scale;
        let turn = if random01(seed, index, 8) < 0.5 { -1.0 } else { 1.0 };
        let spin = spin_at_birth * (0.5 + random01(seed, index, 7)) * turn;
        p.rotation = (if set.random_rotation != 0 { random01(seed, index, 9) * 360.0 } else { 0.0 }) + spin * age;
        p.flutter = random01(seed, index, 10) * 2.0 * PI + age * (2.0 + 3.0 * random01(seed, index, 11));
        let mut alpha = set.opacity * (1.0 - random01(seed, index, 12) * set.opacity_variance);
        if set.fade_in > 0.0 {
            alpha *= min(1.0, t01 / set.fade_in);
        }
        if set.fade_out > 0.0 {
            alpha *= min(1.0, (1.0 - t01) / set.fade_out);
        }
        p.opacity = clamp(alpha, 0.0, 1.0);
        p.life = t01;
        p.hue_shift = signed_random(seed, index, 13) * set.color_variance * 0.5;
        if p.opacity > 0.0 && p.size > 0.0 {
            host.push(&p);
        }
    }
}

// ---- writing marks ------------------------------------------------------------------

/// One particle as the pixels it is written into (particles.h `ParticleMark`):
/// a soft dot, a disc and a bokeh a distance from a centre, a streak a
/// distance from a line, a petal a circle in its own turned, squeezed units.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Mark {
    /// The pixels it can touch, inclusive.
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
    /// Its centre, or the tail of a streak, in pixels.
    pub cx: f32,
    pub cy: f32,
    /// A streak's tail to head, in pixels and in its own units.
    pub sx: f32,
    pub sy: f32,
    pub lsx: f32,
    pub lsy: f32,
    /// Pixels back to the particle's own units.
    pub i11: f32,
    pub i12: f32,
    pub i21: f32,
    pub i22: f32,
    /// Its radius or half width, in its own units.
    pub radius: f32,
    pub pixel_scale: f32,
    /// Straight colour 0..255, alpha 0..1.
    pub r: f32,
    pub g: f32,
    pub b: f32,
    pub a: f32,
}

fn minf(a: f32, b: f32) -> f32 {
    if b < a {
        b
    } else {
        a
    }
}
fn maxf(a: f32, b: f32) -> f32 {
    if a < b {
        b
    } else {
        a
    }
}
/// A float to an int as MSVC converts one: past the range, or NaN, the lowest.
fn trunc_i32(v: f32) -> i32 {
    if v.is_nan() || v >= 2147483648.0 || v < -2147483648.0 {
        i32::MIN
    } else {
        v as i32
    }
}

/// How opaque a round mark is at a fraction u of its radius.
fn round_alpha<const SHAPE: i32>(u: f32) -> f32 {
    if SHAPE == 1 || SHAPE == 4 {
        return 1.0;
    }
    if SHAPE == 0 {
        return if u < 0.45 { 1.0 - u / 0.45 * 0.45 } else { 0.55 * (1.0 - (u - 0.45) / 0.55) };
    }
    // bokeh
    if u < 0.78 {
        return 0.3;
    }
    if u < 0.93 {
        return 0.3 + (u - 0.78) / 0.15 * 0.55;
    }
    0.85 * (1.0 - (u - 0.93) / 0.07)
}

/// `strength` is how opaque the mark is here (its fade), `edge` how much of
/// the pixel it covers. Added light is weighed by the part of the pixel it
/// lands on, as QPainter does.
#[inline(always)]
fn blend_pixel<const ADD: bool>(pixel: &mut u32, m: &Mark, strength: f32, edge: f32) {
    let a = m.a * strength;
    if a <= 0.0 || edge <= 0.0 {
        return;
    }
    let (sr, sg, sb, sa) = (m.r * a, m.g * a, m.b * a, 255.0 * a);
    let p = *pixel;
    let (mut dr, mut dg, mut db, mut da) =
        (((p >> 16) & 0xff) as f32, ((p >> 8) & 0xff) as f32, (p & 0xff) as f32, (p >> 24) as f32);
    if ADD {
        dr += (minf(255.0, dr + sr) - dr) * edge;
        dg += (minf(255.0, dg + sg) - dg) * edge;
        db += (minf(255.0, db + sb) - db) * edge;
        da += (minf(255.0, da + sa) - da) * edge;
    } else {
        let keep = 1.0 - a * edge;
        dr = sr * edge + dr * keep;
        dg = sg * edge + dg * keep;
        db = sb * edge + db * keep;
        da = sa * edge + da * keep;
    }
    // qRgba: each part's low eight bits.
    let part = |v: f32| (trunc_i32(v + 0.5) & 0xff) as u32;
    *pixel = (part(da) << 24) | (part(dr) << 16) | (part(dg) << 8) | part(db);
}

/// Writes `marks` into the rows `first_row..first_row + rows` of a picture of
/// `width` pixels a row (ARGB32, premultiplied), `band` holding those rows
/// `stride` pixels apart (particles.cpp `writeMarks`, term for term). Shapes:
/// 0 soft dot, 1 disc, 3 streak, 4 petal, 6 bokeh.
pub fn write_marks(band: &mut [u32], stride: usize, width: i32, first_row: i32, rows: i32, marks: &[Mark], shape: i32, add: bool) {
    match (shape, add) {
        (0, false) => write::<0, false>(band, stride, width, first_row, rows, marks),
        (0, true) => write::<0, true>(band, stride, width, first_row, rows, marks),
        (1, false) => write::<1, false>(band, stride, width, first_row, rows, marks),
        (1, true) => write::<1, true>(band, stride, width, first_row, rows, marks),
        (3, false) => write::<3, false>(band, stride, width, first_row, rows, marks),
        (3, true) => write::<3, true>(band, stride, width, first_row, rows, marks),
        (4, false) => write::<4, false>(band, stride, width, first_row, rows, marks),
        (4, true) => write::<4, true>(band, stride, width, first_row, rows, marks),
        (_, false) => write::<6, false>(band, stride, width, first_row, rows, marks),
        (_, true) => write::<6, true>(band, stride, width, first_row, rows, marks),
    }
}

fn write<const SHAPE: i32, const ADD: bool>(
    band: &mut [u32],
    stride: usize,
    width: i32,
    first_row: i32,
    rows: i32,
    marks: &[Mark],
) {
    let to_row = first_row.saturating_add(rows);
    for m in marks {
        let top = m.top.max(first_row);
        let bottom = m.bottom.min(to_row - 1);
        if top > bottom {
            continue;
        }
        let left = m.left.max(0);
        let right = m.right.min(width - 1);
        if left > right {
            continue;
        }
        for y in top..=bottom {
            let start = (y - first_row) as usize * stride;
            let Some(row) = band.get_mut(start + left as usize..=start + right as usize) else { continue };
            let py = y as f32 + 0.5;
            for (pixel, x) in row.iter_mut().zip(left..) {
                let px = x as f32 + 0.5;
                let (dx, dy) = (px - m.cx, py - m.cy);
                let lx = m.i11 * dx + m.i12 * dy;
                let ly = m.i21 * dx + m.i22 * dy;
                let (strength, edge);
                if SHAPE == 3 {
                    // The nearest point on the line, and how far along from
                    // the tail: the fade is measured along the line in its
                    // own units, as a gradient on the pen is.
                    let length2 = m.lsx * m.lsx + m.lsy * m.lsy;
                    let along = if length2 > 1e-12 { (lx * m.lsx + ly * m.lsy) / length2 } else { 1.0 };
                    let t = if along < 0.0 {
                        0.0
                    } else if 1.0 < along {
                        1.0
                    } else {
                        along
                    };
                    let (ex, ey) = (lx - m.lsx * t, ly - m.lsy * t);
                    let distance = (ex * ex + ey * ey).sqrt();
                    let (ox, oy) = (dx - m.sx * t, dy - m.sy * t);
                    let scale = if distance > 1e-6 { (ox * ox + oy * oy).sqrt() / distance } else { m.pixel_scale };
                    edge = minf(1.0, (m.radius - distance) * scale + 0.5);
                    strength = t;
                } else if SHAPE == 4 {
                    // A petal is a thin ellipse: how far a pixel is from its
                    // edge, in pixels, is the distance in its own units over
                    // how fast that distance grows across the pixels.
                    let distance = (lx * lx + ly * ly).sqrt();
                    if distance > m.radius + 4.0 * (m.i11.abs() + m.i12.abs() + m.i21.abs() + m.i22.abs()) {
                        continue;
                    }
                    let mut gradient = if m.pixel_scale > 0.0 { 1.0 / m.pixel_scale } else { 1.0 };
                    if distance > 1e-6 {
                        let (qx, qy) = (lx / distance, ly / distance);
                        let (gx, gy) = (m.i11 * qx + m.i21 * qy, m.i12 * qx + m.i22 * qy);
                        gradient = (gx * gx + gy * gy).sqrt();
                    }
                    edge = minf(1.0, (m.radius - distance) / maxf(gradient, 1e-6) + 0.5);
                    if edge <= 0.0 {
                        continue;
                    }
                    strength = 1.0;
                } else {
                    let distance = (lx * lx + ly * ly).sqrt();
                    let scale = if distance > 1e-6 { (dx * dx + dy * dy).sqrt() / distance } else { m.pixel_scale };
                    edge = minf(1.0, (m.radius - distance) * scale + 0.5);
                    if edge <= 0.0 {
                        continue;
                    }
                    strength = round_alpha::<SHAPE>(minf(1.0, distance / m.radius));
                }
                blend_pixel::<ADD>(pixel, m, strength, edge);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_disc_covers_its_middle_and_not_beyond() {
        let (w, h) = (32usize, 32usize);
        let mut picture = vec![0u32; w * h];
        let mark = Mark {
            left: 6,
            top: 6,
            right: 26,
            bottom: 26,
            cx: 16.0,
            cy: 16.0,
            i11: 1.0,
            i22: 1.0,
            radius: 8.0,
            pixel_scale: 1.0,
            r: 255.0,
            g: 128.0,
            b: 0.0,
            a: 1.0,
            ..Mark::default()
        };
        write_marks(&mut picture, w, w as i32, 0, h as i32, &[mark], 1, false);
        assert_eq!(picture[16 * w + 16], 0xffff8000);
        assert_eq!(picture[0], 0);
        assert_eq!(picture[16 * w + 30], 0);
        // In two bands, as the render pool writes it: the same picture.
        let mut banded = vec![0u32; w * h];
        let (upper, lower) = banded.split_at_mut(13 * w);
        write_marks(upper, w, w as i32, 0, 13, &[mark], 1, false);
        write_marks(lower, w, w as i32, 13, (h - 13) as i32, &[mark], 1, false);
        assert_eq!(picture, banded);
    }

    struct Plain {
        out: Vec<Particle>,
    }
    impl Host for Plain {
        fn value(&mut self, slot: usize, _frame: f64) -> f64 {
            [2.0, 100.0, 0.0, 360.0, 0.0, 50.0, 10.0, 8.0, 90.0][slot]
        }
        fn birth_transform(&mut self, _quarter: i64) -> Transform {
            Transform { m: [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0], kind: 0, reserved: 0 }
        }
        fn reserve(&mut self, count: usize) {
            self.out.reserve(count);
        }
        fn push(&mut self, particle: &Particle) {
            self.out.push(*particle);
        }
    }

    fn settings() -> Settings {
        Settings {
            emitter: 2,
            max_particles: 5000,
            random_rotation: 1,
            seed: 1,
            emitter_width: 200.0,
            emitter_height: 200.0,
            size_variance: 0.3,
            speed_variance: 0.3,
            life_variance: 0.2,
            size_end: 1.0,
            fade_in: 0.1,
            fade_out: 0.3,
            opacity: 1.0,
            turbulence_frequency: 1.0,
            ..Settings::default()
        }
    }

    #[test]
    fn a_steady_stream_keeps_as_many_as_live() {
        // Fifty a second living two seconds (give or take a fifth): about a hundred alive.
        let input = Input {
            settings: settings(),
            tau: 10.0,
            fps: 30.0,
            longest: 2.0 * 1.2 + 1e-6,
            emission: Emission { steady: true, rate: 50.0, step: 0.0, table: &[] },
            world: None,
            area: [0.0; 4],
            constants: [None; SLOTS],
        };
        let mut host = Plain { out: Vec::new() };
        simulate(&input, &mut host);
        assert!((80..=120).contains(&host.out.len()), "{}", host.out.len());
        assert!(host.out.iter().all(|p| p.life >= 0.0 && p.life < 1.0 && p.opacity > 0.0 && p.opacity <= 1.0));
        // The same frame again: the same particles.
        let mut again = Plain { out: Vec::new() };
        simulate(&input, &mut again);
        assert_eq!(host.out, again.out);
    }

    #[test]
    fn a_table_counts_as_the_rate_did() {
        let table: Vec<f64> = (0..=40).map(|k| f64::from(k) * 0.5).collect();
        let e = Emission { steady: false, rate: 0.0, step: 0.25, table: &table };
        assert_eq!(e.born(1.0), 2.0);
        assert_eq!(e.when(2.0), 1.0);
        assert_eq!(e.when(1e9), 1e300);
        assert_eq!(e.born(1e9), 20.0);
    }
}
