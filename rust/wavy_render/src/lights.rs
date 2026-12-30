//! Lights (lights.cpp): the scene's lamps made from its light layers --
//! where each stands, where it points, its cone, falloff and reach, and the
//! layers that throw shadows from it, each a small blurred silhouette
//! (layerSilhouette) on its plane -- and a 3D layer's picture lit where it
//! lies, pixel by pixel, by wavy_core's lights.rs (lightLayerImage), as the
//! Qt program lights it.

use std::sync::{Arc, Mutex, OnceLock, PoisonError, Weak};

use tiny_skia::{Pixmap, Transform as Sk};
use wavy_core::lights::{self as core, Caster, Format, Light, Lighting, Plane, Shows, Soft, V3};
use wavy_core::project::frame::Frames;
use wavy_core::project::matrix::Matrix4;
use wavy_core::project::roster::Roster;
use wavy_core::project::transform::Transform;
use wavy_core::project::{slot, Layer, Scene};

use crate::raster::Rect;
use crate::Still;

/// lightShowing.
fn showing(l: &Layer, frame: f64) -> bool {
    l.kind == "light" && l.visible && frame >= l.start && frame < l.start + l.duration
}

/// sceneHasLights.
pub fn scene_has_lights(s: &Scene, frame: f64) -> bool {
    Roster::of(&s.layers).lights().iter().any(|&i| showing(&s.layers[i], frame))
}

/// What shows of a layer in the lights: all of it, only the shadows on it, or
/// itself where they fall.
pub(crate) fn shows(l: &Layer) -> Shows {
    match (l.shadows_only(), l.shown_in_shadow()) {
        (false, _) => Shows::Lit,
        (true, false) => Shows::Shadows,
        (true, true) => Shows::InShadow,
    }
}

/// layerCanTakeLight.
pub fn can_take_light(l: &Layer) -> bool {
    l.three_d && l.accepts_lights && !matches!(l.kind.as_bytes(), b"camera" | b"light" | b"empty" | b"audio" | b"effect" | b"group")
}

fn v3(x: f32, y: f32, z: f32) -> V3 {
    V3 { x, y, z }
}

fn length(v: V3) -> f32 {
    (v.x * v.x + v.y * v.y + v.z * v.z).sqrt()
}

fn normalized(v: V3) -> V3 {
    let len = length(v);
    if (len - 1.0).abs() <= 0.00001 {
        v
    } else if len.abs() <= 0.00001 {
        v3(0.0, 0.0, 0.0)
    } else {
        v3(v.x / len, v.y / len, v.z / len)
    }
}

/// QMatrix4x4::mapVector: the upper 3x3 alone.
fn map_vector(m: &Matrix4, v: V3) -> V3 {
    let a = &m.m;
    v3(
        a[0][0] * v.x + a[1][0] * v.y + a[2][0] * v.z,
        a[0][1] * v.x + a[1][1] * v.y + a[2][1] * v.z,
        a[0][2] * v.x + a[1][2] * v.y + a[2][2] * v.z,
    )
}

/// A plane's normal: normalMatrix's third column (the inverse transpose of
/// the upper 3x3 on z), normalized.
fn plane_normal(m: &Matrix4) -> Option<V3> {
    let a = &m.m;
    let (c0, c1) = (v3(a[0][0], a[0][1], a[0][2]), v3(a[1][0], a[1][1], a[1][2]));
    let c2 = v3(a[2][0], a[2][1], a[2][2]);
    let cross = v3(c0.y * c1.z - c0.z * c1.y, c0.z * c1.x - c0.x * c1.z, c0.x * c1.y - c0.y * c1.x);
    let det = cross.x * c2.x + cross.y * c2.y + cross.z * c2.z;
    if det == 0.0 {
        return None;
    }
    let n = v3(cross.x / det, cross.y / det, cross.z / det);
    if n.x * n.x + n.y * n.y + n.z * n.z < 1e-20 {
        return None;
    }
    Some(normalized(n))
}

/// The map a caster points at: how much of a plane is there, once or at every
/// softness its shadow may have, or a 3D model's depths.
enum Map {
    Flat(Arc<Vec<u8>>),
    Soft(Arc<Vec<u8>>, Arc<Vec<Soft>>),
    Solid(Arc<Vec<f32>>),
}

/// The scene's lights for one frame, with everything they point at held here.
pub struct SceneLighting {
    eye: V3,
    lights: Vec<Light>,
    /// Each light's, and the map of each of those.
    casters: Vec<(Vec<Caster>, Vec<Map>)>,
    /// Each Environment light's picture, by the light's place in `lights`.
    environments: Vec<(usize, Arc<core::EnvironmentMap>)>,
    /// The same as the card is told of them.
    told: OnceLock<Arc<wavy_gpu::Lamps>>,
}

// SAFETY: all that the lights and their casters point at is this value's own,
// and nothing of it is changed once it is made.
unsafe impl Send for SceneLighting {}
unsafe impl Sync for SceneLighting {}

/// What is made of something held elsewhere: made once, and had by all for as
/// long as that is held.
struct MadeOf<A, B>(Mutex<Vec<(Weak<A>, Arc<B>)>>);

impl<A, B> MadeOf<A, B> {
    fn of(&self, from: &Arc<A>, make: impl FnOnce() -> Option<B>) -> Option<Arc<B>> {
        let held = || self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let there = held().iter().find(|(a, _)| std::ptr::eq(a.as_ptr(), Arc::as_ptr(from))).map(|(_, b)| b.clone());
        if there.is_some() {
            return there;
        }
        let made = Arc::new(make()?);
        let mut held = held();
        held.retain(|(a, _)| a.strong_count() > 0);
        held.push((Arc::downgrade(from), made.clone()));
        Some(made)
    }
}

/// An Environment light's picture made into light: once, for all the moments and
/// all who draw them while it is the same picture.
pub(crate) fn all_round(picture: &Arc<Still>) -> Option<Arc<core::EnvironmentMap>> {
    static MADE: MadeOf<Still, core::EnvironmentMap> = MadeOf(Mutex::new(Vec::new()));
    MADE.of(picture, || core::environment_from_picture(picture.data(), picture.width() as usize, picture.height() as usize))
}

/// The same as the card is told of it: one that is the same is sent there once a
/// frame, not with every moment.
fn told(map: &Arc<core::EnvironmentMap>) -> Arc<wavy_gpu::Environment> {
    static TOLD: MadeOf<core::EnvironmentMap, wavy_gpu::Environment> = MadeOf(Mutex::new(Vec::new()));
    let level = |l: &core::Level| ([l.width, l.height], l.pixels.iter().map(|p| [p.x, p.y, p.z]).collect());
    let [sharp, soft, softest] = &map.levels;
    let made = || wavy_gpu::Environment { diffuse: map.diffuse.map(|c| [c.x, c.y, c.z]), levels: [level(sharp), level(soft), level(softest)] };
    TOLD.of(map, || Some(made())).expect("made of any")
}

/// The most the maps of a moment's lights may hold, in bytes, for the card to be
/// told of them; and those of shadows as fine as they are seen.
const MAPS_FOR_THE_CARD: usize = 1 << 20;
const FINE_FOR_THE_CARD: usize = 48 << 20;

impl SceneLighting {
    /// Whether the card can light what they fall on: their maps are small, and
    /// they are not too many.
    pub(crate) fn for_the_card(&self) -> bool {
        // (No caster has more than so many numbers, nor any lamp.)
        if 8 + self.casters.iter().map(|(casters, _)| 8 + casters.len() * 7).sum::<usize>() > wavy_gpu::Lamps::MOST {
            return false;
        }
        let (mut maps, mut fine) = (0, 0);
        for map in self.casters.iter().flat_map(|(_, maps)| maps) {
            match map {
                Map::Flat(map) => maps += map.len(),
                Map::Solid(depth) => maps += depth.len() * 4,
                Map::Soft(bytes, _) => fine += bytes.len(),
            }
        }
        maps <= MAPS_FOR_THE_CARD && fine <= FINE_FOR_THE_CARD
    }

    fn lamps(&self) -> &Arc<wavy_gpu::Lamps> {
        let three = |v: V3| [v.x, v.y, v.z];
        let caster = |(c, map): (&Caster, &Map)| {
            let m = &c.to_local;
            let row = |r: usize| [m[r], m[4 + r], m[8 + r], m[12 + r]];
            let shade = match map {
                Map::Flat(map) => wavy_gpu::Shade::Flat {
                    map: map.clone(),
                    size: [c.map_width, c.map_height],
                    corner: [c.bounds_left, c.bounds_top],
                    resolution: c.resolution,
                    to_local: [row(0), row(1), row(3)],
                    normal: three(c.normal),
                    point: three(c.point),
                },
                Map::Soft(bytes, maps) => wavy_gpu::Shade::Soft {
                    maps: maps
                        .iter()
                        .map(|m| wavy_gpu::Softness {
                            // SAFETY: one of the maps in these bytes.
                            from: unsafe { m.map.offset_from(bytes.as_ptr()) } as usize,
                            size: [m.width, m.height],
                            corner: [m.left, m.top],
                            resolution: m.resolution,
                            radius: m.radius,
                        })
                        .collect(),
                    bytes: bytes.clone(),
                    to_local: [row(0), row(1), row(3)],
                    normal: three(c.normal),
                    point: three(c.point),
                    units: c.units,
                },
                Map::Solid(depth) => wavy_gpu::Shade::Solid {
                    depth: depth.clone(),
                    size: c.size,
                    parallel: c.parallel != 0,
                    eye: three(c.eye),
                    ahead: three(c.ahead),
                    right: three(c.right),
                    up: three(c.up),
                    focal: c.focal,
                    middle: c.middle,
                    spread: c.spread,
                    bias: c.bias,
                },
            };
            wavy_gpu::Caster { layer: c.layer, opacity: c.opacity, shade }
        };
        let around = |k: usize, light: &Light| {
            let (_, map) = self.environments.iter().find(|(at, _)| *at == k)?;
            let m = &light.to_environment;
            let turned = [m[0], m[4], m[8], m[1], m[5], m[9], m[2], m[6], m[10]];
            Some(wavy_gpu::Around { map: told(map), turned })
        };
        self.told.get_or_init(|| {
            let lamps = self.lights.iter().zip(&self.casters).enumerate().map(|(k, (l, (casters, maps)))| wavy_gpu::Lamp {
                kind: l.kind,
                falloff: l.falloff,
                colour: three(l.colour),
                position: three(l.position),
                direction: three(l.direction),
                cone: [l.cone_outer, l.cone_inner],
                radius: l.radius,
                reach: l.reach,
                darkness: l.shadow_darkness,
                shadow: three(l.shadow_colour),
                softness: l.softness,
                diffusion: l.diffusion,
                casters: casters.iter().zip(maps).map(caster).collect(),
                around: around(k, l),
            });
            Arc::new(wavy_gpu::Lamps { eye: three(self.eye), lamps: lamps.collect() })
        })
    }

    /// Whether any lamp is on.
    pub fn any(&self) -> bool {
        !self.lights.is_empty()
    }

    /// The Ambient lamps' colours added: the light every side has.
    pub fn ambient(&self) -> V3 {
        self.lights.iter().filter(|l| l.kind == core::AMBIENT).fold(v3(0.0, 0.0, 0.0), |a, l| v3(a.x + l.colour.x, a.y + l.colour.y, a.z + l.colour.z))
    }

    /// The lights, each pointing at its casters and its picture, once they are
    /// all there.
    fn pointed(mut self) -> SceneLighting {
        for (light, (casters, _)) in self.lights.iter_mut().zip(&self.casters) {
            light.casters = if casters.is_empty() { std::ptr::null() } else { casters.as_ptr() };
            light.caster_count = casters.len();
        }
        for (at, map) in &self.environments {
            self.lights[*at].environment = Arc::as_ptr(map);
        }
        self
    }

    /// The view the core reads.
    pub fn view(&self) -> Lighting {
        Lighting { eye: self.eye, lights: if self.lights.is_empty() { std::ptr::null() } else { self.lights.as_ptr() }, light_count: self.lights.len() }
    }
}

/// A layer that throws a shadow: its coverage drawn small and softened,
/// where it lies in its own space, and how small (layerSilhouette).
#[derive(Clone)]
pub struct Silhouette {
    pub map: Arc<Vec<u8>>,
    pub width: i32,
    pub height: i32,
    pub bounds: Rect,
    pub resolution: f64,
    /// The same at every softness (shade.rs), all in `map`, the first of them what
    /// the rest of this tells of; none of a shadow as soft as it is wherever it
    /// falls.
    pub soft: Arc<Vec<Soft>>,
}

/// Where a light stands at `frame`, and which way it points.
pub(crate) fn stands(s: &Scene, frames: &Frames, li: usize, frame: f64) -> (V3, V3) {
    let at = |index: usize| frames.value(li, index as i32, frame - s.layers[li].start);
    let m = frames.world_matrix(li, frame);
    let p = m.map([at(slot::ANCHOR_X) as f32, at(slot::ANCHOR_Y) as f32, at(slot::ANCHOR_Z) as f32]);
    let position = v3(p[0], p[1], p[2]);
    // Pointed at its aim; one standing on it shines ahead.
    let mut aim = v3(at(slot::LIGHT_AIM_X) as f32, at(slot::LIGHT_AIM_Y) as f32, at(slot::LIGHT_AIM_Z) as f32);
    // Keeping aimed at a layer, it is aimed at that layer wherever it goes.
    if let Some(p) = frames.aim_point(li, frame) {
        aim = v3(p[0], p[1], p[2]);
    }
    let mut direction = v3(aim.x - position.x, aim.y - position.y, aim.z - position.z);
    let squared = |v: V3| v.x * v.x + v.y * v.y + v.z * v.z;
    if squared(direction) < 1e-6 {
        direction = map_vector(&m, v3(0.0, 0.0, 1.0));
    }
    (position, if squared(direction) < 1e-12 { v3(0.0, 0.0, 1.0) } else { normalized(direction) })
}

/// What a layer is asked for that throws its shadow: which, the frame it stands as
/// at, and by which light, as soft as that has it.
pub struct Cast {
    pub layer: usize,
    pub frame: f64,
    pub kind: i32,
    pub position: [f64; 3],
    pub direction: [f64; 3],
    pub softness: f64,
}

/// Whether the layer throws a shadow at `frame`, where a light has it do so.
pub(crate) fn throws_at(c: &Layer, frame: f64) -> bool {
    // (A copy drawn apart is one that is there: repeat.rs.)
    let on = c.repeater_only.is_some() || (frame >= c.start && frame < c.start + c.duration);
    crate::reads::throws(c) && c.visible && c.group_id.is_empty() && on
}

/// Whether a shadow of it falls at `frame`: there is a light on that has it throw one.
pub(crate) fn throws_a_shadow(s: &Scene, l: &Layer, frame: f64) -> bool {
    throws_at(l, frame) && Roster::of(&s.layers).lights().iter().any(|&i| showing(&s.layers[i], frame) && s.layers[i].light_shadows)
}

/// sceneLighting: every light on, as it is at `frame`, each with the layers that
/// throw its shadows; `silhouette` draws a caster's coverage. `center`: the
/// frame this is a moment of, which says what is on, and where a layer that is not
/// blurred as it moves throws its shadow from.
pub fn scene_lighting(
    s: &Scene,
    frames: &Frames,
    (frame, center): (f64, f64),
    packs: &crate::packs::Packs,
    silhouette: &mut dyn FnMut(&Cast) -> Option<Silhouette>,
    // The Environment lights' pictures made into light, by their layers.
    pictures: &[(usize, Arc<core::EnvironmentMap>)],
) -> SceneLighting {
    // cameraEyePosition.
    let (view, _) = frames.camera_view(frame);
    let eye = match view.inverted() {
        Some(place) => {
            let p = place.map([0.0, 0.0, 0.0]);
            v3(p[0], p[1], p[2])
        }
        None => v3(s.width as f32 / 2.0, s.height as f32 / 2.0, -(s.width as f32) * 1.2),
    };
    let mut out = SceneLighting { eye, lights: Vec::new(), casters: Vec::new(), environments: Vec::new(), told: OnceLock::new() };
    for (li, l) in s.layers.iter().enumerate() {
        if !showing(l, center) {
            continue;
        }
        let t = frame - l.start;
        let at = |index: usize| frames.value(li, index as i32, t);
        let kind = l.light_kind.clamp(0, 4);
        let intensity = at(slot::LIGHT_INTENSITY).max(0.0) / 100.0;
        let c = if l.color.valid { l.color.rgba_f() } else { [1.0; 4] };
        let colour = v3(c[0] * intensity as f32, c[1] * intensity as f32, c[2] * intensity as f32);
        let (position, direction) = stands(s, frames, li, frame);
        let half = at(slot::LIGHT_CONE_ANGLE).clamp(0.0, 180.0) / 2.0 * std::f64::consts::PI / 180.0;
        let feather = at(slot::LIGHT_CONE_FEATHER).clamp(0.0, 100.0) / 100.0;
        let cone_outer = half.cos() as f32;
        let cone_inner = 1f32.min(((half * (1.0 - feather)).cos() as f32).max(cone_outer + 0.0015));
        let shadow_darkness = (at(slot::LIGHT_SHADOW_DARKNESS).clamp(0.0, 100.0) / 100.0) as f32;
        let (mut casters, mut maps) = (Vec::new(), Vec::new());
        // An Environment light: turned as its layer is, a way in the scene
        // taken back into the picture.
        let mut to_environment = [0f32; 16];
        if kind == core::ENVIRONMENT {
            if let Some(back) = frames.world_matrix(li, frame).inverted() {
                for col in 0..4 {
                    for row in 0..4 {
                        to_environment[col * 4 + row] = back.m[col][row];
                    }
                }
            }
            if let Some((_, map)) = pictures.iter().find(|p| p.0 == li) {
                out.environments.push((out.lights.len(), map.clone()));
            }
        }
        let softness = at(slot::LIGHT_SHADOW_SOFTNESS).clamp(0.0, 2000.0);
        if l.light_shadows && kind != core::AMBIENT && kind != core::ENVIRONMENT && shadow_darkness > 0.0 {
            for (ci, c) in s.layers.iter().enumerate() {
                // Where it stands as it is seen: held to its span, in Posterize Time's
                // steps. (Not so what throws its shadow as it did before 0.57.)
                let own = c.casts_its_effects();
                if !throws_at(c, center) {
                    continue;
                }
                let ct = if own {
                    let at = if c.motion_blur { frame } else { center } - c.start;
                    crate::posterized(packs, c, s, frames, ci, at.clamp(0.0, (c.duration - 1e-6).max(0.0)))
                } else {
                    frame - c.start
                };
                let frame = if own { c.start + ct } else { frame };
                let opacity = frames.value(ci, slot::OPACITY as i32, ct).clamp(0.0, 1.0) as f32;
                let late = c.repeater_runs_late();
                if opacity <= 0.0 && !late {
                    continue;
                }
                // A 3D model throws its own shape: how near the lamp its
                // surfaces are, seen from the lamp.
                if c.kind == "model" {
                    let own = |v: V3| crate::model::v3(v.x, v.y, v.z);
                    if let Some(solid) = crate::model::draw::shadow_caster(frames, ci, frame, kind, own(position), own(direction), softness) {
                        let theirs = |v: crate::model::V3| v3(v.x, v.y, v.z);
                        casters.push(Caster {
                            depth: solid.depth.as_ptr(),
                            size: solid.size,
                            parallel: i32::from(solid.parallel),
                            eye: theirs(solid.eye),
                            ahead: theirs(solid.ahead),
                            right: theirs(solid.right),
                            up: theirs(solid.up),
                            focal: solid.focal,
                            middle: solid.middle,
                            spread: solid.spread,
                            bias: solid.bias,
                            opacity,
                            layer: ci as i32,
                            ..Caster::default()
                        });
                        maps.push(Map::Solid(solid.depth));
                    }
                    continue;
                }
                let own = |v: V3| [v.x, v.y, v.z].map(f64::from);
                let mut shape_at = |frame: f64| silhouette(&Cast { layer: ci, frame, kind, position: own(position), direction: own(direction), softness });
                // (Each copy that runs late throws the shadow it has then.)
                let of_all = if late { None } else { shape_at(frame) };
                let copies = match &of_all {
                    Some(_) => crate::repeater_range(c).take(64).map(|copy| (crate::repeater_copy_world(frames, c, ci, frame, copy), ct, opacity)).collect(),
                    None if late => crate::repeat::casters(c, frames, ci, frame),
                    None => continue,
                };
                for (world, ct, opacity) in copies {
                    let Some(shape) = of_all.clone().or_else(|| shape_at(c.start + ct)) else { continue };
                    let Some(to_local) = world.inverted() else { continue };
                    let side = |c: usize| length(v3(world.m[c][0], world.m[c][1], world.m[c][2]));
                    let Some(normal) = plane_normal(&world) else { continue };
                    let mut columns = [0f32; 16];
                    for col in 0..4 {
                        for row in 0..4 {
                            columns[col * 4 + row] = to_local.m[col][row];
                        }
                    }
                    casters.push(Caster {
                        map: shape.map.as_ptr(),
                        map_stride: i64::from(shape.width),
                        map_width: shape.width,
                        map_height: shape.height,
                        bounds_left: shape.bounds.x as f32,
                        bounds_top: shape.bounds.y as f32,
                        resolution: shape.resolution as f32,
                        opacity,
                        to_local: columns,
                        to_local_flags: i32::from(to_local.flags),
                        normal,
                        point: v3(world.m[3][0], world.m[3][1], world.m[3][2]),
                        layer: ci as i32,
                        soft: if shape.soft.is_empty() { std::ptr::null() } else { shape.soft.as_ptr() },
                        soft_count: shape.soft.len(),
                        units: 1.0 / (side(0) * side(1)).sqrt().max(1e-6),
                        ..Caster::default()
                    });
                    maps.push(if shape.soft.is_empty() { Map::Flat(shape.map.clone()) } else { Map::Soft(shape.map.clone(), shape.soft.clone()) });
                }
            }
        }
        out.lights.push(Light {
            kind,
            falloff: l.light_falloff.clamp(0, 2),
            colour,
            position,
            direction,
            cone_outer,
            cone_inner,
            radius: at(slot::LIGHT_RADIUS).max(0.0) as f32,
            reach: at(slot::LIGHT_FALLOFF_DISTANCE).max(1.0) as f32,
            shadow_darkness,
            casters: std::ptr::null(),
            caster_count: 0,
            environment: std::ptr::null(),
            to_environment,
            shadow_colour: {
                let [r, g, b, _] = l.shadow_colour().rgba_f();
                v3(r, g, b)
            },
            softness: softness as f32,
            diffusion: (at(slot::LIGHT_SHADOW_DIFFUSION).clamp(0.0, 1000.0) / 100.0) as f32,
        });
        out.casters.push((casters, maps));
    }
    out.pointed()
}

/// QTransform::inverted of any kind: the adjoint over the determinant, in
/// QTransform's order (m11, m12, m13, m21, m22, m23, dx, dy, m33).
pub(crate) fn inverse(t: &Transform) -> Option<[f64; 9]> {
    let (m11, m12, m13, m21, m22, m23, m31, m32, m33) = (t.m11(), t.m12(), t.m13(), t.m21(), t.m22(), t.m23(), t.dx(), t.dy(), t.m33());
    let det = m11 * (m33 * m22 - m32 * m23) - m21 * (m33 * m12 - m32 * m13) + m31 * (m23 * m12 - m22 * m13);
    if det.abs() <= 1e-12 {
        return None;
    }
    let h = [
        m22 * m33 - m23 * m32,
        m13 * m32 - m12 * m33,
        m12 * m23 - m13 * m22,
        m23 * m31 - m21 * m33,
        m11 * m33 - m13 * m31,
        m13 * m21 - m11 * m23,
        m21 * m32 - m22 * m31,
        m12 * m31 - m11 * m32,
        m11 * m22 - m12 * m21,
    ];
    Some(h.map(|v| v / det))
}

/// lightLayerImage: a 3D layer's picture (premultiplied RGBA, the frame's
/// pixels) lit where it lies. `local_to_device` takes the layer's own
/// space to the picture's pixels; `world` is its plane in the scene; `within` the
/// box of the picture that holds all there is of it.
#[allow(clippy::too_many_arguments)]
pub fn light_picture(picture: &mut Pixmap, within: [u32; 4], local_to_device: &Transform, world: &Matrix4, lighting: &SceneLighting, shine: f32, gloss: f32, own: i32, shows: Shows) {
    let (w, h) = (picture.width(), picture.height());
    let [x0, y0, x1, y1] = [within[0].min(w), within[1].min(h), within[2].min(w), within[3].min(h)];
    if x1 <= x0 || y1 <= y0 {
        return;
    }
    let Some(mut plane) = plane_of(local_to_device, world) else {
        // Showing only the shadows on it, where none can fall nothing shows.
        if shows != Shows::Lit {
            crate::lay::clear_box(picture, [x0, y0, x1, y1]);
        }
        return;
    };
    let view = lighting.view();
    let (left, top, stride) = (x0 as i32, y0 as i32, w as usize * 4);
    (plane.origin_x, plane.origin_y) = (left, top);
    let first = &mut picture.data_mut()[y0 as usize * stride + x0 as usize * 4..];
    let (wide, high) = ((x1 - x0) as i32, (y1 - y0) as i32);
    // SAFETY: the box is the picture's, four bytes a pixel, its rows `stride` apart;
    // the lights' casters are `lighting`'s own, alive for the call.
    unsafe {
        core::light_layer(first.as_mut_ptr(), stride as isize, wide, high, Format::Rgba8888, &view, &plane, shine, gloss, own, shows, left, top, crate::effects::rows_for(wide as usize * high as usize * 4))
    };
}

/// Where a picture's pixels lie on the layer's plane in the scene; none on one
/// seen edge on.
fn plane_of(local_to_device: &Transform, world: &Matrix4) -> Option<Plane> {
    let column = |c: usize| v3(world.m[c][0], world.m[c][1], world.m[c][2]);
    Some(Plane { to_local: inverse(local_to_device)?, origin_x: 0, origin_y: 0, corner: column(3), across: column(0), down: column(1), normal: plane_normal(world)? })
}

/// The light as it falls on one plane, where a picture shows it (`light_picture`):
/// what lights it as it is laid, by the card or here.
#[derive(Clone)]
pub(crate) struct OnPlane {
    lighting: Arc<SceneLighting>,
    plane: Plane,
    shine: f32,
    gloss: f32,
    own: i32,
    shows: Shows,
}

impl OnPlane {
    pub(crate) fn new(local_to_device: &Transform, world: &Matrix4, lighting: &Arc<SceneLighting>, (shine, gloss): (f32, f32), own: i32, shows: Shows) -> Option<OnPlane> {
        Some(OnPlane { lighting: lighting.clone(), plane: plane_of(local_to_device, world)?, shine, gloss, own, shows })
    }

    /// The same for the card, a pixel counted from (x, y).
    pub(crate) fn from(&self, (x, y): (f64, f64)) -> wavy_gpu::Lit {
        let (t, three) = (&self.plane.to_local, |v: V3| [v.x, v.y, v.z]);
        let mut back = [0.0f32; 9];
        for (k, row) in back.chunks_exact_mut(3).enumerate() {
            row.copy_from_slice(&[t[k], t[k + 3], t[k] * x + t[k + 3] * y + t[k + 6]].map(|v| v as f32));
        }
        wavy_gpu::Lit {
            lamps: self.lighting.lamps().clone(),
            back,
            corner: three(self.plane.corner),
            across: three(self.plane.across),
            down: three(self.plane.down),
            normal: three(self.plane.normal),
            shine: self.shine,
            gloss: self.gloss,
            own: self.own,
            shows: match self.shows {
                Shows::Lit => wavy_gpu::Shows::Lit,
                Shows::Shadows => wavy_gpu::Shows::Shadows,
                Shows::InShadow => wavy_gpu::Shows::InShadow,
            },
        }
    }

    /// `pixels` (premultiplied RGBA), row `y` of the picture's from column `x` on,
    /// lit.
    pub(crate) fn row(&self, pixels: &mut [u8], x: usize, y: usize) {
        core::light_row(pixels, (x, y), &self.lighting.view(), &self.plane, self.shine, self.gloss, self.own, self.shows);
    }
}

/// The view's transform as one of the scene's own.
pub fn view_transform(view: Sk) -> Transform {
    Transform::affine(f64::from(view.sx), f64::from(view.ky), f64::from(view.kx), f64::from(view.sy), f64::from(view.tx), f64::from(view.ty))
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use wavy_core::edit;
    use wavy_core::project::{slot, Json, Scene, Wtf8};

    use crate::Renderer;

    /// A Main with a fill laid on its plane, a square 80 deep in front of it that casts shadows, and a point
    /// light up and to the left in front of both: the square's shadow lies down and to the right on the plane.
    fn lit_scene(catcher: bool, with_light: bool) -> Scene {
        let mut scene = Scene::default();
        scene.width = 200;
        scene.height = 120;
        scene.frames = 10;
        scene.layers.clear();
        let none = Wtf8::default();
        let floor = edit::add_layer(&mut scene, "fill", &none).expect("a fill");
        {
            let l = Arc::make_mut(&mut scene.layers[floor]);
            l.three_d = true;
            l.accepts_lights = true;
            if catcher {
                l.extra.insert("shadowsOnly", Json::Bool(true));
            }
        }
        let square = edit::add_layer(&mut scene, "rect", &none).expect("a square");
        {
            let l = Arc::make_mut(&mut scene.layers[square]);
            l.three_d = true;
            l.casts_shadows = true;
            l.p[slot::POSITION_X].base = 100.0;
            l.p[slot::POSITION_Y].base = 60.0;
            l.p[slot::POSITION_Z].base = -80.0;
            l.p[slot::SHAPE_WIDTH].base = 60.0;
            l.p[slot::SHAPE_HEIGHT].base = 60.0;
        }
        if with_light {
            let lamp = edit::add_layer(&mut scene, "light/Point", &none).expect("a light");
            let l = Arc::make_mut(&mut scene.layers[lamp]);
            l.light_shadows = true;
            l.p[slot::POSITION_X].base = 30.0;
            l.p[slot::POSITION_Y].base = 20.0;
            l.p[slot::POSITION_Z].base = -200.0;
        }
        scene
    }

    fn alpha(picture: &tiny_skia::Pixmap, x: u32, y: u32) -> u8 {
        picture.pixel(x, y).expect("a pixel").alpha()
    }

    #[test]
    fn a_shadow_catcher_shows_only_the_shadow_that_falls_on_it() {
        let mut renderer = Renderer::new();
        let caught = renderer.render(&lit_scene(true, true), 0.0, 200, 120);
        // The shadow of the square (centred near 147, 87), black and part solid.
        let shadow = caught.pixel(170, 110).expect("a pixel");
        assert!(shadow.alpha() > 40, "the shadow is there: alpha {}", shadow.alpha());
        assert!(shadow.red() == 0 && shadow.green() == 0 && shadow.blue() == 0, "and it is black");
        // Where none falls, nothing shows of the fill.
        assert_eq!(alpha(&caught, 20, 100), 0, "no shadow, no fill");
        assert_eq!(alpha(&caught, 190, 10), 0);
        // The same scene with a plain fill shows the fill everywhere.
        let plain = renderer.render(&lit_scene(false, true), 0.0, 200, 120);
        assert!(alpha(&plain, 20, 100) > 200 && alpha(&plain, 190, 10) > 200);
        // With no light to throw a shadow, a shadow catcher shows nothing at all.
        let dark = renderer.render(&lit_scene(true, false), 0.0, 200, 120);
        assert_eq!(alpha(&dark, 170, 110), 0);
        assert_eq!(alpha(&dark, 20, 100), 0);
    }
}
