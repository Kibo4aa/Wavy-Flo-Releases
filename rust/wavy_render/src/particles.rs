//! Particle layers (particles.cpp): the layer's settings read as
//! `settingsOf` reads them, its rate summed into how many were born by when,
//! the longest any can live; every particle alive worked out by wavy_core's
//! particles.rs (bit for bit with the C++), the sliders asked at each
//! particle's birth and the layer's place then; each particle's colour from
//! its life and its hue's shift; then drawn shape by shape as paintParticle
//! draws them -- a soft dot, a disc, a square, a streak along its way, a
//! fluttering petal, a star, a bokeh disc brighter at its rim, confetti --
//! or, for a 3D layer with depth, each one where the camera sees it, far to
//! near, at the size its distance gives it (drawParticleVolume).
//!
//! Past the Qt program (After Effects' particle plug-ins have them): a heart,
//! a music note, and another layer's picture as every particle -- a sprite,
//! in its own colours or tinted with the particle's.
//!
//! The Qt program writes dots, discs, streaks and bokeh into the pixels
//! itself (write_marks); here they are painted as shapes, a difference only
//! at their soft edges.

use tiny_skia::{Color, FillRule, FilterQuality, GradientStop, LineCap, Paint, PathBuilder, Pixmap, PixmapPaint, Point, RadialGradient, LinearGradient, SpreadMode, Stroke, Transform as Sk};
use wavy_core::particles::{self as core, Emission, Input, Particle};
use wavy_core::project::frame::Frames;
use wavy_core::project::transform::Transform;
use wavy_core::project::{slot, Json, Layer, Scene};

use crate::raster::Rect;
use crate::Placed;

/// A particle as it is drawn (ParticleState).
#[derive(Clone, Debug)]
pub struct State {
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
    pub vz: f64,
    pub color: [f32; 4],
}

/// The particle shapes, in the order Particle Shape lists them: the Qt
/// program's eight, then a heart, a music note and a layer's picture.
pub const SHAPE_NAMES: [&str; 11] = ["Soft Dot", "Circle", "Square", "Streak", "Petal", "Star", "Bokeh", "Confetti", "Heart", "Music Note", "Layer"];

/// Particle Shape: Layer -- each particle another layer's picture.
pub const LAYER_SHAPE: i32 = 10;

/// The layer's Particle Shape, one of SHAPE_NAMES.
pub fn shape_of(l: &Layer) -> i32 {
    (setting(l, "shape") as i32).clamp(0, SHAPE_NAMES.len() as i32 - 1)
}

/// The layer whose picture each particle is, by its id, where Particle Shape
/// is Layer and one is chosen.
pub fn sprite_layer(l: &Layer) -> Option<wavy_core::project::Wtf8> {
    let id = l.particles.text("spriteLayer");
    (shape_of(l) == LAYER_SHAPE && !id.is_empty()).then_some(id)
}

/// Whether a sprite takes each particle's colour (Sprite Colors: Tinted).
pub fn sprite_tinted(l: &Layer) -> bool {
    setting(l, "spriteTint") >= 0.5
}

/// The settings that are not keyframed, with what each starts as.
const DEFAULTS: [(&str, f64); 25] = [
    ("emitter", 0.0),
    ("emitterWidth", 200.0),
    ("emitterHeight", 200.0),
    ("shape", 0.0),
    ("colorVariance", 0.0),
    ("sizeVariance", 30.0),
    ("speedVariance", 30.0),
    ("lifeVariance", 20.0),
    ("sizeEnd", 100.0),
    ("fadeIn", 10.0),
    ("fadeOut", 30.0),
    ("opacity", 100.0),
    ("opacityVariance", 0.0),
    ("drag", 0.0),
    ("turbulenceFrequency", 1.0),
    ("burst", 0.0),
    ("preroll", 0.0),
    ("seed", 1.0),
    ("maxParticles", 5000.0),
    ("space", 0.0),
    ("randomRotation", 1.0),
    ("blend", 0.0),
    ("depth", 0.0),
    ("speedZ", 0.0),
    ("spriteTint", 0.0),
];

/// particleSetting.
pub fn setting(l: &Layer, key: &str) -> f64 {
    let Some(&(_, fallback)) = DEFAULTS.iter().find(|(k, _)| *k == key) else { return 0.0 };
    match l.particles.get(key) {
        Some(Json::Bool(b)) => f64::from(u8::from(*b)),
        Some(v) => {
            let value = v.to_double(fallback);
            if value.is_finite() {
                value
            } else {
                fallback
            }
        }
        None => fallback,
    }
}

/// `std::clamp` as MSVC has it.
fn clamp(v: f64, lo: f64, hi: f64) -> f64 {
    if hi < v {
        hi
    } else if v < lo {
        lo
    } else {
        v
    }
}

/// particleColor: a colour kept as text, white where there is none.
fn colour_of(l: &Layer, key: &str) -> [f32; 4] {
    match l.particles.get(key) {
        Some(Json::String(t)) => {
            let c = wavy_core::project::Color::from_name(&t.utf16());
            if c.valid {
                return c.rgba_f();
            }
            [1.0; 4]
        }
        _ => [1.0; 4],
    }
}

/// layerEmitsParticles.
pub fn emits(l: &Layer) -> bool {
    l.kind == "particles" || l.particles_on
}

/// The sliders a particle takes at its birth, in the core's order.
const BIRTH: [usize; 9] = [
    slot::PARTICLE_LIFE,
    slot::PARTICLE_SPEED,
    slot::PARTICLE_DIRECTION,
    slot::PARTICLE_SPREAD,
    slot::PARTICLE_WIND,
    slot::PARTICLE_GRAVITY,
    slot::PARTICLE_TURBULENCE,
    slot::PARTICLE_SIZE,
    slot::PARTICLE_SPIN,
];

fn core_transform(t: &Transform) -> core::Transform {
    core::Transform { m: [t.m11(), t.m12(), t.m13(), t.m21(), t.m22(), t.m23(), t.dx(), t.dy(), t.m33()], kind: i32::from(t.kind()), reserved: 0 }
}

/// RGB to HSV and back, as QColor's floats do it.
fn hsv_of(c: [f32; 4]) -> (f32, f32, f32) {
    let (r, g, b) = (c[0], c[1], c[2]);
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let delta = max - min;
    let v = max;
    if max == 0.0 || delta == 0.0 {
        return (-1.0, 0.0, v);
    }
    let s = delta / max;
    let mut h = if r == max {
        (g - b) / delta
    } else if g == max {
        2.0 + (b - r) / delta
    } else {
        4.0 + (r - g) / delta
    };
    h *= 60.0;
    if h < 0.0 {
        h += 360.0;
    }
    (h / 360.0, s, v)
}

fn rgb_of(h: f32, s: f32, v: f32, a: f32) -> [f32; 4] {
    if s == 0.0 || h < 0.0 {
        return [v, v, v, a];
    }
    let h = if h >= 1.0 { 0.0 } else { h * 6.0 };
    let i = h.floor();
    let f = h - i;
    let (p, q, t) = (v * (1.0 - s), v * (1.0 - s * f), v * (1.0 - s * (1.0 - f)));
    match i as i32 {
        0 => [v, t, p, a],
        1 => [q, v, p, a],
        2 => [p, v, t, a],
        3 => [p, q, v, a],
        4 => [t, p, v, a],
        _ => [v, p, q, a],
    }
}

struct Host<'a> {
    frames: &'a Frames<'a>,
    li: usize,
    start: f64,
    color_start: [f32; 4],
    color_end: [f32; 4],
    color_variance: f64,
    out: Vec<State>,
}

impl core::Host for Host<'_> {
    fn value(&mut self, slot: usize, frame: f64) -> f64 {
        self.frames.value(self.li, BIRTH[slot] as i32, frame)
    }

    fn birth_transform(&mut self, quarter: i64) -> core::Transform {
        core_transform(&self.frames.world_transform(self.li, self.start + quarter as f64 / 4.0))
    }

    fn reserve(&mut self, count: usize) {
        self.out.reserve(count);
    }

    fn push(&mut self, p: &Particle) {
        let (a, b) = (self.color_start, self.color_end);
        let t = p.life;
        let lerp = |x: f32, y: f32| (f64::from(x) + (f64::from(y) - f64::from(x)) * t) as f32;
        let mut colour = [lerp(a[0], b[0]), lerp(a[1], b[1]), lerp(a[2], b[2]), lerp(a[3], b[3])];
        if self.color_variance > 0.0 {
            let (h, s, v) = hsv_of(colour);
            let h = if h < 0.0 { 0.0 } else { h };
            let h = ((f64::from(h) + p.hue_shift + 1.0) % 1.0) as f32;
            colour = rgb_of(h, s, v, colour[3]);
        }
        self.out.push(State {
            x: p.x,
            y: p.y,
            vx: p.vx,
            vy: p.vy,
            size: p.size,
            rotation: p.rotation,
            opacity: p.opacity,
            life: p.life,
            flutter: p.flutter,
            z: p.z,
            vz: p.velocity_z,
            color: colour,
        });
    }
}

/// particleStates: every particle alive at the layer's frame `t`, in the
/// layer's own space.
pub fn states(l: &Layer, s: &Scene, frames: &Frames, li: usize, t: f64, own_area: Rect) -> Vec<State> {
    if !emits(l) {
        return Vec::new();
    }
    let set = |k: &str| setting(l, k);
    let emitter = (set("emitter") as i32).clamp(0, 5);
    let preroll = clamp(set("preroll"), 0.0, 30.0);
    let settings = core::Settings {
        emitter,
        burst: (set("burst") as i32).clamp(0, 20000),
        max_particles: (set("maxParticles") as i32).clamp(1, 20000),
        random_rotation: u32::from(set("randomRotation") >= 0.5),
        seed: (set("seed") as i64) as u32,
        reserved: 0,
        emitter_width: set("emitterWidth").max(0.0),
        emitter_height: set("emitterHeight").max(0.0),
        color_variance: clamp(set("colorVariance"), 0.0, 100.0) / 100.0,
        size_variance: clamp(set("sizeVariance"), 0.0, 100.0) / 100.0,
        speed_variance: clamp(set("speedVariance"), 0.0, 100.0) / 100.0,
        life_variance: clamp(set("lifeVariance"), 0.0, 90.0) / 100.0,
        size_end: clamp(set("sizeEnd"), 0.0, 1000.0) / 100.0,
        fade_in: clamp(set("fadeIn"), 0.0, 100.0) / 100.0,
        fade_out: clamp(set("fadeOut"), 0.0, 100.0) / 100.0,
        opacity: clamp(set("opacity"), 0.0, 100.0) / 100.0,
        opacity_variance: clamp(set("opacityVariance"), 0.0, 100.0) / 100.0,
        drag: clamp(set("drag"), 0.0, 20.0),
        turbulence_frequency: clamp(set("turbulenceFrequency"), 0.0, 20.0),
        preroll,
        depth: clamp(set("depth"), 0.0, 100000.0),
        speed_z: clamp(set("speedZ"), -100000.0, 100000.0),
    };
    let fps = f64::from(s.fps.max(1));
    let tau = t / fps + preroll;
    if tau < 0.0 {
        return Vec::new();
    }
    let frame_at = |time: f64| 0f64.max((time - preroll) * fps);
    let at = |index: usize, frame: f64| frames.value(li, index as i32, frame);
    // How many have been born by when.
    let rate = &l.p[slot::PARTICLE_RATE];
    let mut table = Vec::new();
    let (steady, rate_value, step) = if !rate.varies() {
        (true, at(slot::PARTICLE_RATE, 0.0).max(0.0), 0.0)
    } else {
        let step = 1.0 / (fps * 4.0);
        let steps = (tau / step).ceil() as usize + 2;
        table.reserve(steps + 1);
        table.push(0.0);
        for k in 0..steps {
            let last = *table.last().expect("one or more");
            table.push(last + at(slot::PARTICLE_RATE, frame_at((k as f64 + 0.5) * step)).max(0.0) * step);
        }
        (false, 0.0, step)
    };
    // The longest any particle can live.
    let life = &l.p[slot::PARTICLE_LIFE];
    let mut longest = at(slot::PARTICLE_LIFE, frame_at(tau)).max(at(slot::PARTICLE_LIFE, 0.0));
    for k in life.keys.keys() {
        longest = longest.max(k.value);
    }
    if life.has_expression() {
        for k in 0..=32 {
            longest = longest.max(at(slot::PARTICLE_LIFE, frame_at(tau * f64::from(k) / 32.0)));
        }
    }
    longest = 0.05f64.max(longest) * (1.0 + settings.life_variance) + 1e-6;
    // In world space a particle is born where the layer was and goes its own
    // way: a moving emitter leaves a trail.
    let mut world = None;
    if (set("space") as i32).clamp(0, 1) == 0 && !l.three_d {
        let now = frames.world_transform(li, l.start + t);
        if let Some(inverse) = crate::raster::inverted(&now) {
            if now.is_affine() {
                let scale = (now.m11() * now.m22() - now.m12() * now.m21()).abs().sqrt();
                world = Some((core_transform(&inverse), scale));
            }
        }
    }
    let mut constants = [None; core::SLOTS];
    for (k, &p) in BIRTH.iter().enumerate() {
        if !l.p[p].varies() {
            constants[k] = Some(at(p, 0.0));
        }
    }
    let input = Input {
        settings,
        tau,
        fps,
        longest,
        emission: Emission { steady, rate: rate_value, step, table: &table },
        world,
        area: [own_area.x, own_area.y, own_area.w, own_area.h],
        constants,
    };
    let mut host = Host {
        frames,
        li,
        start: l.start,
        color_start: colour_of(l, "colorStart"),
        color_end: colour_of(l, "colorEnd"),
        color_variance: settings.color_variance,
        out: Vec::new(),
    };
    core::simulate(&input, &mut host);
    host.out
}

/// How far a particle's drawing reaches from its centre (reachOf).
fn reach_of(p: &State, shape: i32) -> f64 {
    let mut r = p.size / 2.0;
    if shape == 3 {
        r += p.vx.hypot(p.vy) * 0.04 + p.size;
    }
    r * 1.45 + 1.0
}

/// particleBounds: where the particles are, and the emitter.
pub fn bounds(l: &Layer, states: &[State]) -> Rect {
    let shape = shape_of(l);
    let mut b: Option<Rect> = None;
    for p in states {
        let r = reach_of(p, shape);
        let one = Rect::new(p.x - r, p.y - r, 2.0 * r, 2.0 * r);
        b = Some(match b {
            None => one,
            Some(a) => {
                let (l0, t0, r0, b0) = (a.x.min(one.x), a.y.min(one.y), a.right().max(one.right()), a.bottom().max(one.bottom()));
                Rect::new(l0, t0, r0 - l0, b0 - t0)
            }
        });
    }
    let (w, h) = (setting(l, "emitterWidth").max(2.0), setting(l, "emitterHeight").max(2.0));
    let source = match (setting(l, "emitter") as i32).clamp(0, 4) {
        0 => Rect::new(-1.0, -1.0, 2.0, 2.0),
        1 => Rect::new(-w / 2.0, -1.0, w, 2.0),
        _ => Rect::new(-w / 2.0, -h / 2.0, w, h),
    };
    match b {
        Some(b) => b.united(&source),
        None => source,
    }
}

fn color(c: [f32; 4], alpha: f32) -> Color {
    Color::from_rgba(c[0].clamp(0.0, 1.0), c[1].clamp(0.0, 1.0), c[2].clamp(0.0, 1.0), alpha.clamp(0.0, 1.0)).unwrap_or(Color::TRANSPARENT)
}

/// The star's outline, a unit across (starPath).
fn star(pb: &mut PathBuilder, r: f32) {
    for i in 0..10 {
        let k = if i % 2 == 1 { 0.42 } else { 1.0 };
        let a = -std::f64::consts::PI / 2.0 + f64::from(i) * std::f64::consts::PI / 5.0;
        let (x, y) = ((a.cos() * k) as f32 * r, (a.sin() * k) as f32 * r);
        if i == 0 {
            pb.move_to(x, y);
        } else {
            pb.line_to(x, y);
        }
    }
    pb.close();
}

/// A closed outline through `points`, turned the way push_rect turns, so
/// that pieces of one shape overlapping fill as one.
fn outline(pb: &mut PathBuilder, points: &[(f32, f32)]) {
    let turn: f32 = points.iter().zip(points.iter().cycle().skip(1)).map(|(a, b)| a.0 * b.1 - b.0 * a.1).sum();
    let mut ordered: Vec<(f32, f32)> = points.to_vec();
    if turn < 0.0 {
        ordered.reverse();
    }
    for (i, &(x, y)) in ordered.iter().enumerate() {
        if i == 0 {
            pb.move_to(x, y);
        } else {
            pb.line_to(x, y);
        }
    }
    pb.close();
}

/// A heart `r` from its middle to its widest, its point down: the parametric
/// heart (16 sin^3 t, 13 cos t - 5 cos 2t - 2 cos 3t - cos 4t), fitted.
fn heart(pb: &mut PathBuilder, r: f32) {
    let points: Vec<(f32, f32)> = (0..48)
        .map(|i| {
            let t = f64::from(i) * std::f64::consts::TAU / 48.0;
            let x = 16.0 * t.sin().powi(3);
            let y = -(13.0 * t.cos() - 5.0 * (2.0 * t).cos() - 2.0 * (3.0 * t).cos() - (4.0 * t).cos());
            // Its box runs x -16..16 and y about -12..17; middled and made 2r wide.
            ((x / 16.0) as f32 * r, ((y - 2.5) / 16.0) as f32 * r)
        })
        .collect();
    outline(pb, &points);
}

/// An eighth note, its stem up, about `r` from its middle: a tilted oval
/// head, the stem, and its flag.
fn note(pb: &mut PathBuilder, r: f32) {
    let head: Vec<(f32, f32)> = (0..24)
        .map(|i| {
            let a = f64::from(i) * std::f64::consts::TAU / 24.0;
            let (turn_sin, turn_cos) = (-0.42f64).sin_cos();
            let (ex, ey) = (0.36 * a.cos(), 0.25 * a.sin());
            ((-0.2 + ex * turn_cos - ey * turn_sin) as f32 * r, (0.62 + ex * turn_sin + ey * turn_cos) as f32 * r)
        })
        .collect();
    outline(pb, &head);
    outline(pb, &[(0.04 * r, -0.95 * r), (0.15 * r, -0.95 * r), (0.15 * r, 0.6 * r), (0.04 * r, 0.6 * r)]);
    let flag = [(0.1, -0.95), (0.3, -0.8), (0.56, -0.62), (0.7, -0.38), (0.64, -0.1), (0.52, 0.08), (0.58, -0.17), (0.55, -0.37), (0.4, -0.52), (0.1, -0.62)];
    outline(pb, &flag.map(|(x, y): (f32, f32)| (x * r, y * r)));
}

/// A layer's picture as particles wear it (Particle Shape: Layer): made
/// small enough for the largest of them, halving it, so that a big picture
/// shown small does not shimmer; tinted, once for each colour asked of it.
pub struct Sprite {
    picture: Pixmap,
    tinted: bool,
    tints: std::collections::HashMap<u32, Pixmap>,
    /// Where a colour past the kept ones is tinted, one particle at a time.
    spare: Option<Pixmap>,
}

/// The most tinted pictures kept for one drawing: particles of many colours
/// past these are tinted afresh, each into the spare picture.
const KEPT_TINTS: usize = 256;

/// `from`'s pixels times `by` (red, green, blue), written into `into`.
fn tint_into(from: &Pixmap, into: &mut Pixmap, by: [f32; 3]) {
    for (out, px) in into.data_mut().chunks_exact_mut(4).zip(from.data().chunks_exact(4)) {
        for c in 0..3 {
            out[c] = (f32::from(px[c]) * by[c]).round() as u8;
        }
        out[3] = px[3];
    }
}

/// A picture half as wide and as tall, each pixel four averaged.
fn halved(p: &Pixmap) -> Pixmap {
    let (w, h) = ((p.width() / 2).max(1), (p.height() / 2).max(1));
    let Some(mut out) = Pixmap::new(w, h) else { return p.clone() };
    let (src, across) = (p.data(), p.width() as usize);
    let dst = out.data_mut();
    for y in 0..h as usize {
        for x in 0..w as usize {
            for c in 0..4 {
                let at = |dx: usize, dy: usize| u32::from(src[((2 * y + dy) * across + 2 * x + dx) * 4 + c]);
                dst[(y * w as usize + x) * 4 + c] = ((at(0, 0) + at(1, 0) + at(0, 1) + at(1, 1) + 2) / 4) as u8;
            }
        }
    }
    out
}

impl Sprite {
    /// `source` worn by particles drawn at most `largest` pixels across.
    pub fn new(source: &Pixmap, largest: f64, tinted: bool) -> Sprite {
        let wanted = 2.0 * largest.max(4.0);
        let mut made: Option<Pixmap> = None;
        loop {
            let current = made.as_ref().unwrap_or(source);
            if f64::from(current.width().max(current.height())) <= wanted || current.width() < 2 || current.height() < 2 {
                break;
            }
            made = Some(halved(current));
        }
        Sprite { picture: made.unwrap_or_else(|| source.clone()), tinted, tints: std::collections::HashMap::new(), spare: None }
    }

    /// The picture a particle of colour `colour` wears: its own, or tinted --
    /// each pixel's colour times the particle's.
    fn worn(&mut self, colour: [f32; 4]) -> &Pixmap {
        if !self.tinted {
            return &self.picture;
        }
        let step = |c: f32| (c.clamp(0.0, 1.0) * 63.0).round() as u32;
        let key = step(colour[0]) << 12 | step(colour[1]) << 6 | step(colour[2]);
        let by = [key >> 12, (key >> 6) & 63, key & 63].map(|v| v as f32 / 63.0);
        let picture = &self.picture;
        if self.tints.len() >= KEPT_TINTS && !self.tints.contains_key(&key) {
            let spare = self.spare.get_or_insert_with(|| picture.clone());
            tint_into(picture, spare, by);
            return spare;
        }
        self.tints.entry(key).or_insert_with(|| {
            let mut out = picture.clone();
            tint_into(picture, &mut out, by);
            out
        })
    }
}

/// How wide the widest particle is drawn, in pixels, through `place`.
fn largest_drawn(states: &[State], place: &Placed) -> f64 {
    let widest = states.iter().fold(0.0f64, |m, p| m.max(p.size));
    let (cx, cy) = place.world.map(0.0, 0.0);
    let (ax, ay) = place.world.map(1.0, 0.0);
    let (bx, by) = place.world.map(0.0, 1.0);
    let world = ((ax - cx) * (by - cy) - (ay - cy) * (bx - cx)).abs().sqrt();
    widest * if world.is_finite() { world.max(1e-3) } else { 1.0 } * view_scale(place.view)
}

/// How much `view` enlarges.
fn view_scale(view: Sk) -> f64 {
    f64::from(view.sx * view.sy - view.kx * view.ky).abs().sqrt().max(1e-3)
}

/// paintParticle: one particle through `to` (the layer's space to pixels).
fn paint_particle(onto: &mut Pixmap, p: &State, shape: i32, to: Sk, add: bool, sprite: Option<&mut Sprite>) {
    let alpha = (f64::from(p.color[3]) * p.opacity).clamp(0.0, 1.0) as f32;
    let r = (p.size / 2.0) as f32;
    if !(r > 0.0) || alpha <= 0.0 {
        return;
    }
    let (x, y) = (p.x as f32, p.y as f32);
    let mut paint = Paint { anti_alias: true, ..Paint::default() };
    if add {
        paint.blend_mode = tiny_skia::BlendMode::Plus;
    }
    let circle = |pb: &mut PathBuilder| pb.push_circle(x, y, r);
    match shape {
        0 | 6 => {
            let stops = if shape == 0 {
                vec![
                    GradientStop::new(0.0, color(p.color, alpha)),
                    GradientStop::new(0.45, color(p.color, alpha * 0.55)),
                    GradientStop::new(1.0, color(p.color, 0.0)),
                ]
            } else {
                vec![
                    GradientStop::new(0.0, color(p.color, alpha * 0.3)),
                    GradientStop::new(0.78, color(p.color, alpha * 0.3)),
                    GradientStop::new(0.93, color(p.color, alpha * 0.85)),
                    GradientStop::new(1.0, color(p.color, 0.0)),
                ]
            };
            let Some(shader) = RadialGradient::new(Point::from_xy(x, y), 0.0, Point::from_xy(x, y), r, stops, SpreadMode::Pad, Sk::identity()) else { return };
            paint.shader = shader;
            let mut pb = PathBuilder::new();
            circle(&mut pb);
            if let Some(path) = pb.finish() {
                onto.fill_path(&path, &paint, FillRule::Winding, to, None);
            }
        }
        1 => {
            paint.set_color(color(p.color, alpha));
            let mut pb = PathBuilder::new();
            circle(&mut pb);
            if let Some(path) = pb.finish() {
                onto.fill_path(&path, &paint, FillRule::Winding, to, None);
            }
        }
        3 => {
            let speed = p.vx.hypot(p.vy);
            let along = if speed > 1e-6 { (p.vx / speed, p.vy / speed) } else { (0.0, -1.0) };
            let length = p.size + speed * 0.04;
            let tail = ((p.x - along.0 * length) as f32, (p.y - along.1 * length) as f32);
            let stops = vec![GradientStop::new(0.0, color(p.color, 0.0)), GradientStop::new(1.0, color(p.color, alpha))];
            let Some(shader) = LinearGradient::new(Point::from_xy(tail.0, tail.1), Point::from_xy(x, y), stops, SpreadMode::Pad, Sk::identity()) else {
                return;
            };
            paint.shader = shader;
            let mut pb = PathBuilder::new();
            pb.move_to(tail.0, tail.1);
            pb.line_to(x, y);
            let pen = Stroke { width: (0.75f64.max(p.size * 0.3)) as f32, line_cap: LineCap::Round, ..Stroke::default() };
            if let Some(path) = pb.finish() {
                onto.stroke_path(&path, &paint, &pen, to, None);
            }
        }
        LAYER_SHAPE => {
            // No layer chosen, or none to be had: a soft dot, as a plain emitter.
            let Some(sprite) = sprite else { return paint_particle(onto, p, 0, to, add, None) };
            let picture = sprite.worn(p.color);
            let (w, h) = (picture.width() as f32, picture.height() as f32);
            let across = (p.size as f32) / w.max(h);
            let t = Sk::from_translate(x, y).pre_concat(Sk::from_rotate(p.rotation as f32)).pre_scale(across, across).pre_translate(-w / 2.0, -h / 2.0).post_concat(to);
            let blend_mode = if add { tiny_skia::BlendMode::Plus } else { tiny_skia::BlendMode::SourceOver };
            onto.draw_pixmap(0, 0, picture.as_ref(), &PixmapPaint { opacity: alpha, blend_mode, quality: FilterQuality::Bilinear }, t, None);
        }
        _ => {
            // Shapes that turn: square, petal, star, confetti, heart, note.
            let mut t = Sk::from_translate(x, y).pre_concat(Sk::from_rotate(p.rotation as f32));
            if shape == 4 {
                t = t.pre_scale((0.35 + 0.65 * p.flutter.cos().abs()) as f32, 1.0);
            }
            if shape == 7 {
                t = t.pre_scale(1.0, (p.flutter * 1.7).cos() as f32);
            }
            let t = t.post_concat(to);
            paint.set_color(color(p.color, alpha));
            let mut pb = PathBuilder::new();
            match shape {
                2 => {
                    if let Some(rect) = tiny_skia::Rect::from_xywh(-r, -r, 2.0 * r, 2.0 * r) {
                        pb.push_rect(rect);
                    }
                }
                4 => {
                    if let Some(rect) = tiny_skia::Rect::from_xywh(-r * 0.55, -r, r * 1.1, 2.0 * r) {
                        pb.push_oval(rect);
                    }
                }
                5 => star(&mut pb, r),
                8 => heart(&mut pb, r),
                9 => note(&mut pb, r),
                _ => {
                    if let Some(rect) = tiny_skia::Rect::from_xywh(-r, -r * 0.6, 2.0 * r, 1.2 * r) {
                        pb.push_rect(rect);
                    }
                }
            }
            if let Some(path) = pb.finish() {
                onto.fill_path(&path, &paint, FillRule::Winding, t, None);
            }
        }
    }
}

/// drawStates: the particles through `place`; through a projection each
/// one where it lands, at the size the projection gives it there. `sprite`:
/// the picture each wears for Particle Shape Layer, and whether it is tinted.
pub fn draw_states(onto: &mut Pixmap, states: &[State], shape: i32, add: bool, place: &Placed, sprite: Option<(&Pixmap, bool)>) {
    let mut worn = sprite.filter(|_| shape == LAYER_SHAPE).map(|(picture, tinted)| Sprite::new(picture, largest_drawn(states, place), tinted));
    if place.is_affine() {
        let to = place.affine();
        for p in states {
            paint_particle(onto, p, shape, to, add, worn.as_mut());
        }
        return;
    }
    for p in states {
        let (cx, cy) = place.world.map(p.x, p.y);
        let (ax, ay) = place.world.map(p.x + 1.0, p.y);
        let (bx, by) = place.world.map(p.x, p.y + 1.0);
        let scale = ((ax - cx) * (by - cy) - (ay - cy) * (bx - cx)).abs().sqrt();
        if !scale.is_finite() || scale <= 0.0 {
            continue;
        }
        let mut q = p.clone();
        q.x = cx;
        q.y = cy;
        q.size = p.size * scale;
        let (nx, ny) = place.world.map(p.x + p.vx * 0.01, p.y + p.vy * 0.01);
        q.vx = (nx - cx) / 0.01;
        q.vy = (ny - cy) / 0.01;
        paint_particle(onto, &q, shape, place.view, add, worn.as_mut());
    }
}

/// particleVolume: a 3D particle layer with depth of its own.
pub fn volume(l: &Layer) -> bool {
    l.three_d && l.kind == "particles" && emits(l) && (setting(l, "depth") > 0.0 || setting(l, "speedZ") != 0.0)
}

/// drawParticleVolume: each particle where the camera sees it, at the size
/// its distance gives it, far to near.
#[allow(clippy::too_many_arguments)]
pub fn draw_volume(onto: &mut Pixmap, l: &Layer, s: &Scene, frames: &Frames, li: usize, frame: f64, states: &[State], view: Sk, window: (f64, f64), sprite: Option<(&Pixmap, bool)>) {
    let (camera, zoom) = frames.camera_view(frame);
    let m = camera.mul(&frames.world_matrix(li, frame));
    let e = |r: usize, c: usize| f64::from(m.at(r, c));
    let scale = ((e(0, 0).powi(2) + e(1, 0).powi(2) + e(2, 0).powi(2)).sqrt() + (e(0, 1).powi(2) + e(1, 1).powi(2) + e(2, 1).powi(2)).sqrt()) / 2.0;
    let (cx, cy) = (f64::from(s.width) / 2.0, f64::from(s.height) / 2.0);
    let step = 0.01;
    // The camera's Depth Fog: each particle toward the fog's colour as far as it
    // stands ahead of the lens -- or, adding light, fainter by as much.
    let fog = if wavy_core::camera::can_take_depth_fog(l) { crate::fog::scene_depth_fog(s, frames, frame) } else { Default::default() };
    let add = setting(l, "blend") >= 0.5;
    let mut seen: Vec<(f64, State)> = Vec::new();
    for p in states {
        let v = m.map([p.x as f32, p.y as f32, p.z as f32]);
        let depth = f64::from(v[2]);
        if depth <= 1.0 || depth < window.0 || depth >= window.1 {
            continue;
        }
        let mut q = p.clone();
        let thick = fog.thickness(depth as f32);
        if thick > 0.0 {
            if add {
                q.opacity *= 1.0 - f64::from(thick);
            } else {
                let keep = 1.0 - thick;
                for (c, fogged) in q.color.iter_mut().zip(fog.colour) {
                    *c = *c * keep + fogged * thick;
                }
            }
        }
        q.x = cx + zoom * f64::from(v[0]) / depth;
        q.y = cy + zoom * f64::from(v[1]) / depth;
        q.size = p.size * zoom * scale / depth;
        let ahead = m.map([(p.x + p.vx * step) as f32, (p.y + p.vy * step) as f32, (p.z + p.vz * step) as f32]);
        if ahead[2] > 1.0 {
            let (nx, ny) = (cx + zoom * f64::from(ahead[0]) / f64::from(ahead[2]), cy + zoom * f64::from(ahead[1]) / f64::from(ahead[2]));
            q.vx = (nx - q.x) / step;
            q.vy = (ny - q.y) / step;
        }
        if q.size <= 0.0 {
            continue;
        }
        seen.push((depth, q));
    }
    seen.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));
    let shape = shape_of(l);
    let widest = seen.iter().fold(0.0f64, |m, (_, p)| m.max(p.size)) * view_scale(view);
    let mut worn = sprite.filter(|_| shape == LAYER_SHAPE).map(|(picture, tinted)| Sprite::new(picture, widest, tinted));
    for (_, p) in &seen {
        paint_particle(onto, p, shape, view, add, worn.as_mut());
    }
}

/// particleVolumeDepths: the nearest and farthest particle in front of the
/// camera, if any is.
pub fn volume_depths(frames: &Frames, li: usize, frame: f64, states: &[State]) -> Option<(f64, f64)> {
    let (camera, _) = frames.camera_view(frame);
    let m = camera.mul(&frames.world_matrix(li, frame));
    let (mut nearest, mut farthest) = (1e300, -1e300);
    for p in states {
        let depth = f64::from(m.map([p.x as f32, p.y as f32, p.z as f32])[2]);
        if depth <= 1.0 {
            continue;
        }
        nearest = f64::min(nearest, depth);
        farthest = f64::max(farthest, depth);
    }
    if nearest <= farthest {
        Some((nearest, farthest))
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Renderer;

    /// A Main 200 x 200 with a red square 40 across (off, or not) and a
    /// particle layer bursting `count` particles 40 across, still, at its
    /// middle, with these settings.
    fn scene(shape: i32, square_on: bool, more: &str) -> Scene {
        let text = format!(
            r##"{{"format": "wavy-flo", "composition": {{"width": 200, "height": 200, "fps": 30, "duration": 60}}, "layers": [
                {{"id": "sq", "name": "Square", "type": "shape", "shapeKind": "rect", "fillColor": "#ff0000", "visible": {square_on}, "duration": 60, "properties": {{"positionX": {{"value": 100}}, "positionY": {{"value": 100}}, "shapeWidth": {{"value": 40}}, "shapeHeight": {{"value": 40}}}}}},
                {{"id": "p", "name": "Particles", "type": "particles", "duration": 60,
                  "particles": {{"shape": {shape}, "burst": 1, "maxParticles": 1, "sizeVariance": 0, "speedVariance": 0, "lifeVariance": 0, "sizeEnd": 100, "fadeIn": 0, "fadeOut": 0, "randomRotation": 0, "colorStart": "#00ff00", "colorEnd": "#00ff00"{more}}},
                  "properties": {{"positionX": {{"value": 100}}, "positionY": {{"value": 100}}, "particleRate": {{"value": 0}}, "particleLife": {{"value": 10}}, "particleSpeed": {{"value": 0}}, "particleSize": {{"value": 40}}, "particleGravity": {{"value": 0}}, "particleTurbulence": {{"value": 0}}, "particleSpin": {{"value": 0}}}}}}]}}"##
        );
        wavy_core::project::read_project(text.as_bytes()).expect("the project reads")
    }

    /// How many pixels are mostly red, mostly green, and drawn at all.
    fn counted(s: &Scene) -> (usize, usize, usize) {
        let picture = Renderer::new().render(s, 3.0, 200, 200);
        let mut n = (0, 0, 0);
        for p in picture.pixels() {
            if p.alpha() > 128 {
                n.2 += 1;
                if p.red() > 160 && p.green() < 80 {
                    n.0 += 1;
                }
                if p.green() > 160 && p.red() < 80 {
                    n.1 += 1;
                }
            }
        }
        n
    }

    /// A heart and a note are drawn, each its own outline, within the box a
    /// particle of their size has.
    #[test]
    fn hearts_and_notes_are_drawn_as_themselves() {
        let (_, heart, _) = counted(&scene(8, false, ""));
        let (_, note, _) = counted(&scene(9, false, ""));
        let (_, square, _) = counted(&scene(2, false, ""));
        assert!(square > 1400, "the square particle: {square}");
        // A heart fills about two thirds of its box; a note far less.
        assert!(heart > square / 2 && heart < square, "heart {heart} of {square}");
        assert!(note > square / 8 && note < heart, "note {note}");
    }

    /// Particle Shape Layer: each particle is that layer's picture -- the
    /// square, red, even with the square itself off -- or, tinted, the
    /// particle's colour; with no layer chosen, a soft dot.
    #[test]
    fn a_layer_is_worn_by_every_particle() {
        let (red, green, _) = counted(&scene(LAYER_SHAPE, false, r#", "spriteLayer": "sq""#));
        assert!(red > 1200 && green == 0, "the sprite in its own colours: red {red}, green {green}");
        let (red, green, _) = counted(&scene(LAYER_SHAPE, false, r#", "spriteLayer": "sq", "spriteTint": 1"#));
        // Red times green is black: the picture takes the particle's colour.
        assert!(red == 0 && green == 0, "tinted: red {red}, green {green}");
        let (red, green, _) = counted(&scene(LAYER_SHAPE, false, r##", "spriteLayer": "sq", "spriteTint": 1, "colorStart": "#ffff00", "colorEnd": "#ffff00""##));
        // Yellow is red and green: red times it stays red.
        assert!(red > 1200 && green == 0, "a yellow tint on red: {red} {green}");
        let (_, _, drawn) = counted(&scene(LAYER_SHAPE, false, ""));
        assert!(drawn > 0, "no layer chosen: a soft dot");
        // The square shown as well: both, in the same place.
        let (red, _, _) = counted(&scene(LAYER_SHAPE, true, r#", "spriteLayer": "sq""#));
        assert!(red > 1200, "{red}");
    }

    /// Tinted, a sprite keeps a picture for each of its first colours, and
    /// tints the rest afresh as they come: as right, and no more kept.
    #[test]
    fn many_colours_tint_without_keeping_a_picture_each() {
        let mut white = Pixmap::new(4, 4).expect("a picture");
        white.fill(Color::WHITE);
        let mut sprite = Sprite::new(&white, 4.0, true);
        for k in 0..300u32 {
            let colour = [(k % 64) as f32 / 63.0, (k / 64) as f32 / 63.0, 0.5, 1.0];
            let px = sprite.worn(colour).pixel(1, 1).expect("a pixel");
            let want = |c: f32| (c * 255.0).round() as i32;
            assert!((i32::from(px.red()) - want(colour[0])).abs() <= 1 && (i32::from(px.green()) - want(colour[1])).abs() <= 1, "{k}: {px:?}");
            assert_eq!(px.alpha(), 255);
        }
        assert_eq!(sprite.tints.len(), KEPT_TINTS);
    }

    /// A big picture worn small is made smaller first, halving.
    #[test]
    fn a_sprite_is_made_small_enough() {
        let big = Pixmap::new(1024, 512).expect("a picture");
        let sprite = Sprite::new(&big, 40.0, false);
        assert_eq!((sprite.picture.width(), sprite.picture.height()), (64, 32));
        let small = Pixmap::new(30, 30).expect("a picture");
        assert_eq!(Sprite::new(&small, 40.0, false).picture.width(), 30);
    }
}
