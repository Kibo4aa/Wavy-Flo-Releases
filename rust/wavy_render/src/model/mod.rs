//! 3D Model layers (type "model", model3d.cpp): a mesh read from a Wavefront
//! OBJ file with its .mtl materials and pictures, or a glTF 2.0 one (.gltf,
//! .glb, and VRM avatars, which are .glb files), drawn through the camera
//! triangle by triangle, the nearer covering the farther, lit by the Main's
//! lights or, with none, by a light of its own from above and to the left.
//!
//! The settings that are not keyframed live in the layer's "model" object
//! (size, shading, outline, tint, animation, springs, wind, lookAt, motion,
//! breathing, idleSway... as model3d.h lists them).

pub mod draw;
pub mod fbx;
pub mod gltf;
pub mod math;
pub mod motion;
pub mod obj;
pub mod place;
pub mod pmx;
pub mod pose;
pub mod rig;
pub mod springs;
#[cfg(test)]
pub(crate) mod tests;
mod vrm;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::SystemTime;

use wavy_core::project::{Json, Layer, Object, Scene};

pub use math::{v3, Mat4, Quat, V3};

/// A picture: premultiplied RGBA, row by row (QImage's ARGB32_Premultiplied).
#[derive(Clone, PartialEq)]
pub struct Picture {
    pub width: u32,
    pub height: u32,
    pub data: Vec<u8>,
}

impl std::fmt::Debug for Picture {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Picture({}x{})", self.width, self.height)
    }
}

impl Picture {
    /// From straight RGBA, premultiplied as QImage does.
    pub fn from_straight(width: u32, height: u32, mut data: Vec<u8>) -> Picture {
        for p in data.chunks_exact_mut(4) {
            crate::pixels::premultiply8(p);
        }
        Picture { width, height, data }
    }
    /// The picture in a file's bytes (PNG, JPEG, BMP, TGA, GIF, WebP, TIFF).
    pub fn decode(bytes: &[u8], hint: Option<image::ImageFormat>) -> Option<Picture> {
        let decoded = match hint {
            Some(format) => image::load_from_memory_with_format(bytes, format).or_else(|_| image::load_from_memory(bytes)),
            None => image::load_from_memory(bytes),
        }
        .ok()?
        .to_rgba8();
        let (w, h) = decoded.dimensions();
        Some(Picture::from_straight(w, h, decoded.into_raw()))
    }
    /// The picture at `path`.
    pub fn open(path: &Path) -> Option<Picture> {
        let bytes = std::fs::read(path).ok()?;
        Picture::decode(&bytes, image::ImageFormat::from_path(path).ok())
    }
}

/// A material (ModelMaterial).
#[derive(Clone, Debug)]
pub struct Material {
    pub name: String,
    /// Kd.
    pub colour: V3,
    /// d, or 1 - Tr.
    pub opacity: f32,
    /// map_Kd.
    pub picture: Option<Arc<Picture>>,
    /// Its picture is solid where more than this much there (0: everywhere).
    pub cutoff: f32,
    /// Laid over far to near, its picture's own see-through kept (glTF BLEND).
    pub see_through: bool,
    /// VRM MToon: the colour its side away from the light takes; x < 0: none.
    pub shade: V3,
    /// glTF emissive: the light it gives off itself, as shown; black: none.
    pub glow: V3,
    pub glow_picture: Option<Arc<Picture>>,
    /// VRM MToon: the light round its edges, as shown; black: none.
    pub rim: V3,
    pub rim_power: f32,
    pub rim_lift: f32,
    /// 0: as bright in shadow as in light; 1: as lit as the side it is on.
    pub rim_light_mix: f32,
    /// VRM MToon: a lit ball's picture added round it, read where it faces.
    pub matcap: Option<Arc<Picture>>,
    pub matcap_colour: V3,
    pub matcap_light_mix: f32,
    /// VRM MToon: its pictures moving -- scrolled, pictures a second (v up)...
    pub uv_scroll: [f32; 2],
    /// ...turned about their middle, radians a second, counter-clockwise...
    pub uv_turn: f32,
    /// ...scrolled before the turn (0.x) or after it (1.0)...
    pub uv_scroll_first: bool,
    /// ...as far as its mask says; None: all of them, all the way.
    pub uv_mask: Option<Arc<Picture>>,
    /// 0.x reads its mask's red (0), 1.0 its blue (2).
    pub uv_mask_channel: usize,
}

impl Default for Material {
    fn default() -> Material {
        Material {
            name: String::new(),
            colour: v3(0.8, 0.8, 0.8),
            opacity: 1.0,
            picture: None,
            cutoff: 0.5,
            see_through: false,
            shade: v3(-1.0, -1.0, -1.0),
            glow: V3::ZERO,
            glow_picture: None,
            rim: V3::ZERO,
            rim_power: 5.0,
            rim_lift: 0.0,
            rim_light_mix: 1.0,
            matcap: None,
            matcap_colour: V3::ONE,
            matcap_light_mix: 0.0,
            uv_scroll: [0.0, 0.0],
            uv_turn: 0.0,
            uv_scroll_first: false,
            uv_mask: None,
            uv_mask_channel: 2,
        }
    }
}

/// One corner of a triangle.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Corner {
    pub position: i32,
    pub normal: i32,
    /// -1: none.
    pub uv: i32,
    /// Its (position, normal) pair in `lit`: lit once a frame.
    pub lit: i32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Triangle {
    pub corners: [Corner; 3],
    /// -1: the plain default.
    pub material: i32,
    /// Which of its sides are the face's own (bit 0: corner 0 to 1, bit 1: 1
    /// to 2, bit 2: 2 to 0) and not a cut across a polygon of more sides.
    pub edges: u8,
}

impl Default for Triangle {
    fn default() -> Triangle {
        Triangle { corners: [Corner::default(); 3], material: -1, edges: 7 }
    }
}

/// A node of a glTF file's tree.
#[derive(Clone, Debug)]
pub struct Node {
    pub parent: i32,
    pub translation: V3,
    pub scale: V3,
    pub rotation: Quat,
    /// A node given by a matrix, which no animation moves.
    pub matrix: Mat4,
    pub by_matrix: bool,
}

impl Default for Node {
    fn default() -> Node {
        Node { parent: -1, translation: V3::ZERO, scale: V3::ONE, rotation: Quat::IDENTITY, matrix: Mat4::IDENTITY, by_matrix: false }
    }
}

/// One moving part of an animation.
#[derive(Clone, Debug, Default)]
pub struct Channel {
    pub node: i32,
    /// 0 translation, 1 rotation, 2 scale, 3 weights (the shapes of its
    /// node's mesh), 4 an expression's weight (a motion's: first_shape is
    /// which of `expressions`).
    pub path: i32,
    /// 0 straight, 1 steps, 2 cubic spline.
    pub interpolation: i32,
    pub first_shape: i32,
    pub shape_count: i32,
    pub times: Vec<f32>,
    /// 3 or 4 numbers a key (weights: one a shape); a cubic spline's three
    /// times that (in, value, out).
    pub values: Vec<f32>,
}

#[derive(Clone, Debug, Default)]
pub struct Clip {
    pub name: String,
    /// Seconds: its earliest key and its latest.
    pub first: f64,
    pub last: f64,
    pub channels: Vec<Channel>,
}

/// What a point can hang on: a node -- a skin's joint, `inverse_bind` taking
/// the point into the joint's own space, or the node a still part stands on.
#[derive(Clone, Copy, Debug)]
pub struct Slot {
    pub node: i32,
    pub inverse_bind: Mat4,
}

impl Default for Slot {
    fn default() -> Slot {
        Slot { node: -1, inverse_bind: Mat4::IDENTITY }
    }
}

/// A shape (morph target): how far it moves the points it moves, and bends
/// their normals, at its whole weight.
#[derive(Clone, Debug, Default)]
pub struct Shape {
    pub name: String,
    pub points: Vec<i32>,
    /// The normal bent with each point (-1: none).
    pub normals_at: Vec<i32>,
    pub moves: Vec<V3>,
    pub turns: Vec<V3>,
}

/// A VRM avatar's expression: some shapes at once.
#[derive(Clone, Debug, Default)]
pub struct Expression {
    pub name: String,
    /// A shape, and its weight at the whole expression.
    pub shapes: Vec<(i32, f32)>,
    /// All or nothing.
    pub binary: bool,
}

/// A humanoid's bone.
#[derive(Clone, Debug, Default)]
pub struct Bone {
    /// As VRM 1.0 names it: "head", "leftUpperArm"...
    pub id: String,
    /// As the controls name it: "Head", "Left Upper Arm"...
    pub name: String,
    pub node: i32,
    /// How it stands turned in the file (its world's turn).
    pub rest: Quat,
    /// Where it stands in the file, in the layer's axes.
    pub at: V3,
}

/// One joint of a VRM avatar's spring, swinging its tip.
#[derive(Clone, Copy, Debug)]
pub struct SpringJoint {
    pub node: i32,
    pub spring: i32,
    /// Its tip, in its own space as it stands.
    pub tail_at: V3,
    /// How far its tip is from it, in the file's units.
    pub length: f32,
    pub stiffness: f32,
    pub gravity: f32,
    pub drag: f32,
    pub hit_radius: f32,
    /// In the file's axes.
    pub gravity_dir: V3,
    /// Its place in its chain, from the root.
    pub place: i32,
    /// How far along its spring: 0 at its root .. 1 at its tip.
    pub along: f32,
}

impl Default for SpringJoint {
    fn default() -> SpringJoint {
        SpringJoint {
            node: -1,
            spring: 0,
            tail_at: V3::ZERO,
            length: 0.0,
            stiffness: 1.0,
            gravity: 0.0,
            drag: 0.4,
            hit_radius: 0.02,
            gravity_dir: v3(0.0, -1.0, 0.0),
            place: 0,
            along: 1.0,
        }
    }
}

/// A sphere or capsule on a body that springs are kept off.
#[derive(Clone, Copy, Debug)]
pub struct Collider {
    pub node: i32,
    /// In its node's space; tail: a capsule's other end.
    pub offset: V3,
    pub tail: V3,
    pub radius: f32,
    pub capsule: bool,
}

impl Default for Collider {
    fn default() -> Collider {
        Collider { node: -1, offset: V3::ZERO, tail: V3::ZERO, radius: 0.0, capsule: false }
    }
}

#[derive(Clone, Debug, Default)]
pub struct Spring {
    pub name: String,
    /// Into spring_joints and colliders.
    pub joints: Vec<i32>,
    pub colliders: Vec<i32>,
}

/// How far the eyes turn for a target that far off.
#[derive(Clone, Debug)]
pub struct LookRange {
    pub input: f32,
    pub output: f32,
    /// VRM 0.x: each key its time, value and slopes in and out.
    pub curve: Vec<f32>,
}

impl Default for LookRange {
    fn default() -> LookRange {
        LookRange { input: 90.0, output: 10.0, curve: Vec::new() }
    }
}

/// A VRM avatar's eyes (or a rig's eye bones).
#[derive(Clone, Debug)]
pub struct LookAt {
    /// The node the eyes look from; -1: it has none to turn.
    pub from: i32,
    /// The eyes, in that node's space (the file's units).
    pub offset: V3,
    /// How that node stands turned in the file.
    pub rest: Quat,
    pub by_expressions: bool,
    /// Into bones.
    pub left_eye: i32,
    pub right_eye: i32,
    /// Into expressions.
    pub look_left: i32,
    pub look_right: i32,
    pub look_up: i32,
    pub look_down: i32,
    pub inward: LookRange,
    pub outward: LookRange,
    pub downward: LookRange,
    pub upward: LookRange,
}

impl Default for LookAt {
    fn default() -> LookAt {
        LookAt {
            from: -1,
            offset: V3::ZERO,
            rest: Quat::IDENTITY,
            by_expressions: false,
            left_eye: -1,
            right_eye: -1,
            look_left: -1,
            look_right: -1,
            look_up: -1,
            look_down: -1,
            inward: LookRange::default(),
            outward: LookRange::default(),
            downward: LookRange::default(),
            upward: LookRange::default(),
        }
    }
}

/// A glTF model's moving parts (ModelRig).
#[derive(Clone, Debug, Default)]
pub struct Rig {
    pub nodes: Vec<Node>,
    /// Parents before children.
    pub order: Vec<i32>,
    pub clips: Vec<Clip>,
    pub hooks: Vec<Slot>,
    /// Per point: where it is in its own mesh (the file's axes), and the hooks
    /// it hangs on (-1: none) by weight, the weights adding to 1.
    pub local: Vec<V3>,
    pub hangs: Vec<[i32; 4]>,
    pub weights: Vec<[f32; 4]>,
    /// Per normal, the point whose hooks turn it.
    pub normal_owner: Vec<i32>,
    pub local_normals: Vec<V3>,
    pub local_rounded: Vec<V3>,
    pub shapes: Vec<Shape>,
    pub shape_rest: Vec<f32>,
    pub expressions: Vec<Expression>,
    pub bones: Vec<Bone>,
    pub spring_joints: Vec<SpringJoint>,
    pub colliders: Vec<Collider>,
    pub springs: Vec<Spring>,
    /// Per node: its joint in spring_joints, -1 for none.
    pub spring_of: Vec<i32>,
    /// Per node: worked at every step (a joint, a collider's, or above one).
    pub spring_needs: Vec<bool>,
    pub look_at: LookAt,
    /// A VRM 0.x avatar's axes.
    pub turned_round: bool,
}

/// A model read (ModelMesh). In the layer's axes: x to the right, y down, z
/// away from the camera; a file's own (y up, its front toward +z) is turned
/// half a turn about x on the way in.
#[derive(Clone, Debug, Default)]
pub struct Mesh {
    pub positions: Vec<V3>,
    /// Per position where the file gives them; else empty.
    pub colours: Vec<V3>,
    /// The file's, then the ones worked out where it gave none.
    pub normals: Vec<V3>,
    pub uvs: Vec<[f32; 2]>,
    pub triangles: Vec<Triangle>,
    pub materials: Vec<Material>,
    /// The (position, normal) pairs the corners use.
    pub lit: Vec<(i32, i32)>,
    /// The box round the positions.
    pub low: V3,
    pub high: V3,
    /// Why nothing could be read; empty when it was.
    pub error: String,
    /// Faces that named points the file does not have.
    pub skipped_faces: i32,
    /// Per position: the faces round it added by area -- the way an outline
    /// pushes it out.
    pub rounded: Vec<V3>,
    /// The .mtl files and pictures it read, whole paths (Pack Project takes
    /// them along).
    pub files: Vec<String>,
    pub rig: Rig,
}

/// A path as Qt writes an absolute file path.
pub(crate) fn whole_path(path: &Path) -> String {
    let full = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    full.to_string_lossy().replace('\\', "/")
}

/// The file suffixes a 3D model is read from.
pub const SUFFIXES: [&str; 6] = ["obj", "gltf", "glb", "vrm", "pmx", "fbx"];

pub fn model_suffix(suffix: &str) -> bool {
    SUFFIXES.iter().any(|s| s.eq_ignore_ascii_case(suffix))
}

fn stamp(path: &Path) -> Option<(SystemTime, u64)> {
    let meta = std::fs::metadata(path).ok().filter(|m| m.is_file())?;
    Some((meta.modified().unwrap_or(SystemTime::UNIX_EPOCH), meta.len()))
}

type KeptMeshes = HashMap<PathBuf, ((SystemTime, u64), Arc<Mesh>)>;
static MESHES: Mutex<Option<KeptMeshes>> = Mutex::new(None);

/// The mesh in a file, read once and kept while the file stays as it was. A
/// file that cannot be read gives a mesh with no triangles and `error`.
pub fn model_mesh(path: &str) -> Arc<Mesh> {
    let file = PathBuf::from(path);
    let failed = |why: &str| Arc::new(Mesh { error: why.to_string(), ..Mesh::default() });
    if path.is_empty() {
        return failed("no file is chosen");
    }
    let Some(now) = stamp(&file) else { return failed("the file is not there") };
    if let Some((then, mesh)) = MESHES.lock().unwrap_or_else(std::sync::PoisonError::into_inner).get_or_insert_with(HashMap::new).get(&file) {
        if *then == now {
            return mesh.clone();
        }
    }
    let folder = file.parent().map(Path::to_path_buf).unwrap_or_default();
    let read = if now.1 > 1024 * 1024 * 1024 { Err("the file is larger than 1 GB") } else { std::fs::read(&file).map_err(|_| "the file cannot be read") };
    let mesh = match read {
        Err(why) => failed(why),
        Ok(bytes) => {
            let suffix = file.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
            if matches!(suffix.as_str(), "gltf" | "glb" | "vrm") || bytes.starts_with(b"glTF") {
                Arc::new(gltf::read_gltf(&bytes, &folder))
            } else if suffix == "pmx" || bytes.starts_with(b"PMX ") {
                Arc::new(pmx::read_pmx(&bytes, &folder))
            } else if suffix == "fbx" || bytes.starts_with(b"Kaydara FBX") {
                Arc::new(fbx::read_fbx(&bytes, &folder))
            } else {
                Arc::new(obj::read_obj(&bytes, &folder))
            }
        }
    };
    let mut kept = MESHES.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let kept = kept.get_or_insert_with(HashMap::new);
    if kept.len() >= 24 && !kept.contains_key(&file) {
        // A handful of files at once.
        if let Some(any) = kept.keys().next().cloned() {
            kept.remove(&any);
        }
    }
    kept.insert(file, (now, mesh.clone()));
    mesh
}

/// Every mesh read so far let go, to be read again when next asked for; every
/// motion too.
pub fn forget_meshes() {
    *MESHES.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = None;
    motion::forget();
    draw::forget();
}

// ---- The layer's settings ------------------------------------------------------

/// The layer's "model" object.
pub fn settings(l: &Layer) -> Option<&Object> {
    l.extra.get("model").and_then(Json::as_object)
}

/// modelSetting: a number (or a switch), or what it starts as.
pub fn setting(l: &Layer, name: &str) -> f64 {
    match settings(l).and_then(|o| o.get(name)) {
        Some(Json::Bool(b)) => return f64::from(u8::from(*b)),
        Some(v @ (Json::Integer(_) | Json::Double(_))) => return v.to_double(0.0),
        _ => {}
    }
    match name {
        "size" => 400.0,
        "shade" => 60.0,
        "backFaces" | "edges" | "animationLoop" | "springs" => 1.0,
        "bands" => 3.0,
        "wire" => 1.5,
        "animationSpeed" => 100.0,
        "gusts" => 50.0,
        "turbulence" => 35.0,
        "gustSpeed" => 0.6,
        "steady" => 30.0,
        "windSeed" => 7.0,
        "breathRate" => 15.0,
        "rimWidth" => 10.0,
        "matcapAmount" => 100.0,
        _ => 0.0,
    }
}

/// A setting's text ("" when it has none).
pub fn text_setting(l: &Layer, name: &str) -> String {
    match settings(l).and_then(|o| o.get(name)) {
        Some(Json::String(t)) => t.to_str().into_owned(),
        _ => String::new(),
    }
}

/// A colour setting, `fallback` when it has none or one that cannot be read.
pub fn colour_setting(l: &Layer, name: &str, fallback: [u8; 3]) -> [u8; 3] {
    let text = text_setting(l, name);
    let c = wavy_core::project::Color::from_str(&text);
    if text.is_empty() || !c.valid {
        return fallback;
    }
    [(c.red >> 8) as u8, (c.green >> 8) as u8, (c.blue >> 8) as u8]
}

pub fn tint(l: &Layer) -> [u8; 3] {
    colour_setting(l, "tint", [255, 255, 255])
}
pub fn outline_colour(l: &Layer) -> [u8; 3] {
    colour_setting(l, "outlineColor", [32, 32, 32])
}
pub fn rim_colour(l: &Layer) -> [u8; 3] {
    colour_setting(l, "rimColor", [255, 255, 255])
}

/// Rim Light's Width -- the share of a ball's radius, in from its edge, where
/// the light is half as strong -- as the power the light falls off by.
pub fn rim_power(width: f64) -> f32 {
    let out = 1.0 - width.clamp(1.0, 99.0) / 100.0;
    let facing = (1.0 - out * out).sqrt();
    (0.5f64.ln() / (1.0 - facing).ln()) as f32
}

/// A model's parts, one for each of its materials in order, and "Plain" last
/// when some of its faces have none.
pub fn part_names(mesh: &Mesh) -> Vec<String> {
    let mut names: Vec<String> = mesh
        .materials
        .iter()
        .enumerate()
        .map(|(i, m)| {
            let own = m.name.trim();
            if own.is_empty() {
                format!("Part {}", i + 1)
            } else {
                own.to_string()
            }
        })
        .collect();
    if mesh.triangles.iter().any(|t| t.material < 0 || t.material as usize >= mesh.materials.len()) {
        names.push("Plain".into());
    }
    names
}

/// The part a face belongs to, as parts_shown counts them.
pub fn part_index(mesh: &Mesh, triangle: &Triangle) -> usize {
    usize::try_from(triangle.material).ok().filter(|&i| i < mesh.materials.len()).unwrap_or(mesh.materials.len())
}

/// Whether each part is drawn: a part is hidden by naming it in "hiddenParts".
pub fn parts_shown(l: &Layer, mesh: &Mesh) -> Vec<bool> {
    let mut shown = vec![true; mesh.materials.len() + 1];
    let Some(Json::Array(hidden)) = settings(l).and_then(|o| o.get("hiddenParts")) else { return shown };
    if hidden.is_empty() {
        return shown;
    }
    let names = part_names(mesh);
    for value in hidden {
        let Json::String(name) = value else { continue };
        let name = name.to_str();
        for (i, part) in names.iter().enumerate() {
            if *part == *name {
                shown[i.min(mesh.materials.len())] = false;
            }
        }
    }
    shown
}

/// Parts as Matte: the parts shown drawn plain white over their own coverage.
pub fn part_matte(l: &Layer) -> bool {
    setting(l, "partMatte") != 0.0
}

/// What a new model layer starts with in a Main of this size.
pub fn default_settings(s: &Scene) -> Object {
    let mut o = Object::new();
    let size = (f64::from(s.width.min(s.height)) * 0.5).max(64.0).round();
    for (key, value) in [("size", size), ("shading", 0.0), ("shade", 60.0)] {
        o.insert(key, Json::Double(value));
    }
    o.insert("tint", Json::String("#ffffff".into()));
    o.insert("backFaces", Json::Bool(true));
    o.insert("edges", Json::Double(1.0));
    o.insert("bands", Json::Double(3.0));
    o.insert("outline", Json::Double(0.0));
    o.insert("outlineColor", Json::String("#202020".into()));
    o.insert("animation", Json::Double(0.0));
    o.insert("animationSpeed", Json::Double(100.0));
    o.insert("animationStart", Json::Double(0.0));
    o.insert("animationLoop", Json::Bool(true));
    o.insert("springs", Json::Bool(true));
    o
}

/// How the mesh is fitted to the layer: its middle on the anchor, its largest
/// side `size` pixels.
pub fn fit(l: &Layer, mesh: &Mesh) -> (V3, f32) {
    let middle = (mesh.low + mesh.high) / 2.0;
    let extent = mesh.high - mesh.low;
    let largest = extent.x.max(extent.y).max(extent.z);
    let scale = if largest > 0.0 { (setting(l, "size").clamp(1.0, 100_000.0) / f64::from(largest)) as f32 } else { 1.0 };
    (middle, scale)
}

/// The box the model stands in, side to side and top to bottom, at its size.
pub fn layer_size(l: &Layer) -> (f64, f64) {
    let mesh = model_mesh(&l.path.to_str());
    let size = setting(l, "size").clamp(1.0, 100_000.0);
    if mesh.triangles.is_empty() {
        return (size, size);
    }
    let (_, scale) = fit(l, &mesh);
    let extent = (mesh.high - mesh.low) * scale;
    (f64::from(extent.x).max(1.0), f64::from(extent.y).max(1.0))
}
