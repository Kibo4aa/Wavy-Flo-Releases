//! glTF 2.0 and GLB (a .vrm avatar is a .glb): readModelGltf. The file's
//! buffers and accessors, its meshes where its nodes place them (skins and
//! shapes posed as the file stands), its materials and pictures (VRM's MToon
//! among them); vrm.rs reads what moves it.

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::{Arc, LazyLock};

use wavy_core::project::{Json, Object};

use super::math::{map3, v3, Mat4, V3};
use super::obj::finish_mesh;
use super::{rig, whole_path, Corner, Material, Mesh, Picture, Rig, Shape, Slot, Triangle};

const GLB_MAGIC: u32 = 0x4654_6C67;
const GLB_JSON: u32 = 0x4E4F_534A;
const GLB_BINARY: u32 = 0x004E_4942;

// ---- JSON as QJsonValue reads it ----------------------------------------------

static EMPTY: LazyLock<Object> = LazyLock::new(Object::default);

pub(crate) trait Q<'a> {
    /// toObject.
    fn o(self) -> &'a Object;
    /// toArray.
    fn a(self) -> &'a [Json];
    /// toInt: a whole number that fits, else `or`.
    fn int(self, or: i32) -> i32;
    /// toDouble.
    fn num(self, or: f64) -> f64;
    /// toString.
    fn txt(self) -> String;
    /// toBool.
    fn flag(self, or: bool) -> bool;
}

impl<'a> Q<'a> for Option<&'a Json> {
    fn o(self) -> &'a Object {
        self.and_then(Json::as_object).unwrap_or(&EMPTY)
    }
    fn a(self) -> &'a [Json] {
        self.and_then(Json::as_array).unwrap_or(&[])
    }
    fn int(self, or: i32) -> i32 {
        match self {
            Some(Json::Integer(i)) => i32::try_from(*i).unwrap_or(or),
            Some(Json::Double(d)) if d.fract() == 0.0 && *d >= f64::from(i32::MIN) && *d <= f64::from(i32::MAX) => *d as i32,
            _ => or,
        }
    }
    fn num(self, or: f64) -> f64 {
        self.map_or(or, |v| v.to_double(or))
    }
    fn txt(self) -> String {
        match self {
            Some(Json::String(s)) => s.to_str().into_owned(),
            _ => String::new(),
        }
    }
    fn flag(self, or: bool) -> bool {
        self.map_or(or, |v| v.to_bool(or))
    }
}

impl<'a> Q<'a> for &'a Json {
    fn o(self) -> &'a Object {
        Some(self).o()
    }
    fn a(self) -> &'a [Json] {
        Some(self).a()
    }
    fn int(self, or: i32) -> i32 {
        Some(self).int(or)
    }
    fn num(self, or: f64) -> f64 {
        Some(self).num(or)
    }
    fn txt(self) -> String {
        Some(self).txt()
    }
    fn flag(self, or: bool) -> bool {
        Some(self).flag(or)
    }
}

/// A 3-number array, else `or`.
pub(crate) fn three(a: &[Json], or: V3) -> V3 {
    if a.len() == 3 {
        v3(a[0].num(0.0) as f32, a[1].num(0.0) as f32, a[2].num(0.0) as f32)
    } else {
        or
    }
}

// ---- The file ------------------------------------------------------------------

/// A JSON document's root object; None where the text is not one.
pub(crate) fn root_object(text: &[u8]) -> Option<Object> {
    let doc = wavy_core::json::parse(text);
    if doc.error().0 != wavy_core::json::NO_ERROR || doc.kind(doc.root()) != wavy_core::json::OBJECT {
        return None;
    }
    let root = Object::read(&doc, doc.root());
    (!root.is_empty()).then_some(root)
}

/// The JSON of a glTF file -- a .gltf's text, or the first chunk of a .glb
/// (a .vrm, a .vrma) -- and a .glb's binary chunk.
pub(crate) fn gltf_json(data: &[u8]) -> (&[u8], &[u8]) {
    let word = |at: usize| u32::from_le_bytes([data[at], data[at + 1], data[at + 2], data[at + 3]]);
    if data.len() < 12 || word(0) != GLB_MAGIC {
        return (data, &[]);
    }
    let (mut json, mut binary): (&[u8], &[u8]) = (&[], &[]);
    let mut at = 12;
    while at + 8 <= data.len() {
        let (length, kind) = (word(at) as usize, word(at + 4));
        at += 8;
        if length > data.len() - at {
            break;
        }
        if kind == GLB_JSON && json.is_empty() {
            json = &data[at..at + length];
        } else if kind == GLB_BINARY && binary.is_empty() {
            binary = &data[at..at + length];
        }
        at += length;
    }
    (json, binary)
}

fn percent_decoded(text: &str) -> Vec<u8> {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let hex = |c: u8| (c as char).to_digit(16);
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let (Some(a), Some(b)) = (hex(bytes[i + 1]), hex(bytes[i + 2])) {
                out.push((a * 16 + b) as u8);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    out
}

/// A file's bytes by a glTF uri: a data: uri, or a file beside it (listed).
pub(crate) fn uri_bytes(uri: &str, folder: &Path, files: &mut Vec<String>) -> Vec<u8> {
    if uri.is_empty() {
        return Vec::new();
    }
    if uri.starts_with("data:") {
        let Some(comma) = uri.find(',') else { return Vec::new() };
        let body = &uri[comma + 1..];
        return if uri[..comma].ends_with(";base64") { crate::base64(body.as_bytes()) } else { percent_decoded(body) };
    }
    let path = folder.join(String::from_utf8_lossy(&percent_decoded(uri)).as_ref());
    let Ok(bytes) = std::fs::read(&path) else { return Vec::new() };
    let whole = whole_path(&path);
    if !files.contains(&whole) {
        files.push(whole);
    }
    bytes
}

/// A glTF document: its accessors, views and buffers.
pub(crate) struct Gltf<'a> {
    accessors: &'a [Json],
    views: &'a [Json],
    buffers: Vec<Cow<'a, [u8]>>,
}

/// Where an accessor's values lie.
#[derive(Clone, Copy, Default)]
pub(crate) struct Span<'a> {
    bytes: &'a [u8],
    stride: usize,
    pub count: usize,
    pub components: usize,
    kind: i32,
    size: usize,
    normalized: bool,
}

fn component_count(kind: &str) -> usize {
    match kind {
        "SCALAR" => 1,
        "VEC2" => 2,
        "VEC3" => 3,
        "VEC4" => 4,
        "MAT4" => 16,
        _ => 0,
    }
}

fn component_size(kind: i32) -> usize {
    match kind {
        5125 | 5126 => 4,
        5122 | 5123 => 2,
        5120 | 5121 => 1,
        _ => 0,
    }
}

impl<'a> Gltf<'a> {
    pub(crate) fn new(root: &'a Object, binary: &'a [u8], folder: &Path, files: &mut Vec<String>) -> Gltf<'a> {
        let buffers = root
            .get("buffers")
            .a()
            .iter()
            .enumerate()
            .map(|(i, b)| {
                let uri = b.o().get("uri").txt();
                if !uri.is_empty() {
                    Cow::Owned(uri_bytes(&uri, folder, files))
                } else if i == 0 {
                    Cow::Borrowed(binary)
                } else {
                    Cow::Borrowed(&[][..])
                }
            })
            .collect();
        Gltf { accessors: root.get("accessors").a(), views: root.get("bufferViews").a(), buffers }
    }

    fn view(&self, index: i32) -> Option<(&'a Object, &[u8])> {
        let view = self.views.get(usize::try_from(index).ok()?)?.o();
        let buffer = self.buffers.get(usize::try_from(view.get("buffer").int(-1)).ok()?)?;
        Some((view, buffer))
    }

    /// An accessor's span; None where the file does not hold it (no buffer
    /// view: a sparse one).
    pub(crate) fn span(&self, index: i32) -> Option<Span<'_>> {
        let a = self.accessors.get(usize::try_from(index).ok()?)?.o();
        let components = component_count(&a.get("type").txt());
        let kind = a.get("componentType").int(0);
        let size = component_size(kind);
        let count = a.get("count").int(-1);
        if components == 0 || size == 0 || count < 0 {
            return None;
        }
        let (view, buffer) = self.view(a.get("bufferView").int(-1))?;
        let start = (view.get("byteOffset").num(0.0) as i64).saturating_add(a.get("byteOffset").num(0.0) as i64);
        let element = (size * components) as i64;
        let stride = if view.contains("byteStride") { view.get("byteStride").num(0.0) as i64 } else { element };
        if stride < element || start < 0 {
            return None;
        }
        if count > 0 && start.saturating_add(stride.saturating_mul(i64::from(count) - 1)).saturating_add(element) > buffer.len() as i64 {
            return None;
        }
        Some(Span {
            bytes: buffer.get(start as usize..).unwrap_or(&[]),
            stride: stride as usize,
            count: count as usize,
            components,
            kind,
            size,
            normalized: a.get("normalized").flag(false),
        })
    }

    /// `count` elements packed one after another from `offset` into buffer
    /// view `view`: a sparse accessor's indices or values.
    #[allow(clippy::too_many_arguments)]
    fn packed_span(&self, view: i32, offset: i64, kind: i32, components: usize, normalized: bool, count: usize) -> Option<Span<'_>> {
        let size = component_size(kind);
        if components == 0 || size == 0 || offset < 0 {
            return None;
        }
        let (view, buffer) = self.view(view)?;
        let start = (view.get("byteOffset").num(0.0) as i64).saturating_add(offset);
        let stride = size * components;
        if start < 0 || start.saturating_add((stride as i64).saturating_mul(count as i64)) > buffer.len() as i64 {
            return None;
        }
        Some(Span { bytes: &buffer[start as usize..], stride, count, components, kind, size, normalized })
    }

    /// An accessor's first `count` values, `components` numbers each: as its
    /// buffer view holds them, or zeros where it has none, its sparse ones laid
    /// over them. None where the file does not hold that many.
    pub(crate) fn numbers(&self, index: i32, components: usize, count: usize) -> Option<Vec<f32>> {
        let a = self.accessors.get(usize::try_from(index).ok()?)?.o();
        let has = component_count(&a.get("type").txt());
        if components == 0 || has < components || i64::from(a.get("count").int(-1)) < count as i64 {
            return None;
        }
        let mut numbers = vec![0.0; count * components];
        if a.contains("bufferView") {
            let dense = self.span(index)?;
            for i in 0..count {
                for k in 0..components {
                    numbers[i * components + k] = value(&dense, i, k);
                }
            }
        }
        let sparse = a.get("sparse").o();
        let many = usize::try_from(sparse.get("count").int(0)).unwrap_or(0);
        if many > 0 {
            let (indices, values) = (sparse.get("indices").o(), sparse.get("values").o());
            let which = self.packed_span(
                indices.get("bufferView").int(-1),
                indices.get("byteOffset").num(0.0) as i64,
                indices.get("componentType").int(0),
                1,
                false,
                many,
            )?;
            let what = self.packed_span(
                values.get("bufferView").int(-1),
                values.get("byteOffset").num(0.0) as i64,
                a.get("componentType").int(0),
                has,
                a.get("normalized").flag(false),
                many,
            )?;
            for j in 0..many {
                let i = index_value(&which, j) as usize;
                if i >= count {
                    continue;
                }
                for k in 0..components {
                    numbers[i * components + k] = value(&what, j, k);
                }
            }
        }
        Some(numbers)
    }

    /// The bytes of a buffer view.
    fn view_bytes(&self, index: i32) -> Vec<u8> {
        let Some((view, buffer)) = self.view(index) else { return Vec::new() };
        let from = (view.get("byteOffset").num(0.0).max(0.0) as usize).min(buffer.len());
        let length = view.get("byteLength").num(0.0).max(0.0) as usize;
        buffer[from..from.saturating_add(length).min(buffer.len())].to_vec()
    }
}

/// Value `i`'s number `k`, as glTF means it: normalized whole numbers 0..1 (or
/// -1..1).
pub(crate) fn value(span: &Span, i: usize, k: usize) -> f32 {
    let at = span.stride * i + span.size * k;
    let Some(p) = span.bytes.get(at..at + span.size) else { return 0.0 };
    match span.kind {
        5126 => f32::from_le_bytes([p[0], p[1], p[2], p[3]]),
        5125 => u32::from_le_bytes([p[0], p[1], p[2], p[3]]) as f32,
        5123 => {
            let v = f32::from(u16::from_le_bytes([p[0], p[1]]));
            if span.normalized {
                v / 65535.0
            } else {
                v
            }
        }
        5122 => {
            let v = f32::from(i16::from_le_bytes([p[0], p[1]]));
            if span.normalized {
                (v / 32767.0).max(-1.0)
            } else {
                v
            }
        }
        5121 => {
            let v = f32::from(p[0]);
            if span.normalized {
                v / 255.0
            } else {
                v
            }
        }
        5120 => {
            let v = f32::from(p[0] as i8);
            if span.normalized {
                (v / 127.0).max(-1.0)
            } else {
                v
            }
        }
        _ => 0.0,
    }
}

fn index_value(span: &Span, i: usize) -> u32 {
    let at = span.stride * i;
    let get = |n: usize| span.bytes.get(at..at + n);
    match span.kind {
        5125 => get(4).map(|p| u32::from_le_bytes([p[0], p[1], p[2], p[3]])),
        5123 => get(2).map(|p| u32::from(u16::from_le_bytes([p[0], p[1]]))),
        5121 => get(1).map(|p| u32::from(p[0])),
        _ => None,
    }
    .unwrap_or(u32::MAX)
}

/// A node's own matrix: its "matrix", or its translation, rotation and scale.
fn node_matrix(node: &Object) -> Mat4 {
    let matrix = node.get("matrix").a();
    if matrix.len() == 16 {
        let mut values = [0.0; 16];
        for (v, m) in values.iter_mut().zip(matrix) {
            *v = m.num(0.0) as f32;
        }
        return Mat4::from_columns(&values);
    }
    let (t, r, s) = (node.get("translation").a(), node.get("rotation").a(), node.get("scale").a());
    let mut m = Mat4::IDENTITY;
    if t.len() == 3 {
        m = m.mul(&Mat4::translation(three(t, V3::ZERO)));
    }
    if r.len() == 4 {
        m = m.mul(&Mat4::rotation(quat_of(r)));
    }
    if s.len() == 3 {
        m = m.mul(&Mat4::scaling(three(s, V3::ONE)));
    }
    m
}

/// glTF's x, y, z, w, made one long.
pub(crate) fn quat_of(r: &[Json]) -> super::math::Quat {
    let v = |k: usize| r.get(k).num(0.0) as f32;
    super::math::Quat::new(v(3), v(0), v(1), v(2)).normalized()
}

/// A colour glTF gives as light (linear), as it is shown.
pub(crate) fn shown_from_linear(v: f32) -> f32 {
    let v = v.clamp(0.0, 1.0);
    if v <= 0.0031308 {
        v * 12.92
    } else {
        1.055 * v.powf(1.0 / 2.4) - 0.055
    }
}

fn shown_colour(a: &[Json], scale: f64) -> V3 {
    let c = |k: usize| shown_from_linear((a[k].num(0.0) * scale) as f32);
    v3(c(0), c(1), c(2))
}

fn clamped_colour(a: &[Json]) -> V3 {
    let c = |k: usize| (a[k].num(0.0) as f32).clamp(0.0, 1.0);
    v3(c(0), c(1), c(2))
}

/// A glTF file's nodes as a rig's: each one's place, turn and size, or its
/// matrix, and the node it hangs from; then in an order parents come first.
pub(crate) fn rig_nodes(nodes: &[Json], into: &mut Rig) {
    into.nodes = nodes
        .iter()
        .map(|node| {
            let node = node.o();
            let mut n = super::Node::default();
            if node.get("matrix").a().len() == 16 {
                n.by_matrix = true;
                n.matrix = node_matrix(node);
            } else {
                let (t, r, s) = (node.get("translation").a(), node.get("rotation").a(), node.get("scale").a());
                if t.len() == 3 {
                    n.translation = three(t, V3::ZERO);
                }
                if r.len() == 4 {
                    n.rotation = quat_of(r);
                }
                if s.len() == 3 {
                    n.scale = three(s, V3::ONE);
                }
            }
            n
        })
        .collect();
    for (i, node) in nodes.iter().enumerate() {
        for child in node.o().get("children").a() {
            let under = child.int(-1);
            if under >= 0 && (under as usize) < nodes.len() && under as usize != i && into.nodes[under as usize].parent < 0 {
                into.nodes[under as usize].parent = i as i32;
            }
        }
    }
    rig::order(into);
}

/// MToon 0.x's light round the edges, as Unity kept it.
#[derive(Clone, Copy)]
struct OldRim {
    colour: V3,
    power: f32,
    lift: f32,
    mix: f32,
}

/// MToon 0.x's matcap and its pictures' movement.
#[derive(Clone, Copy)]
struct OldMoves {
    sphere: i32,
    mask: i32,
    scroll: [f32; 2],
    turns: f32,
}

/// VRM 0.x's materials, by name.
#[derive(Default)]
struct OldMaterials {
    shades: HashMap<String, V3>,
    rims: HashMap<String, OldRim>,
    moves: HashMap<String, OldMoves>,
}

impl OldMaterials {
    fn new(extensions: &Object) -> OldMaterials {
        let mut old = OldMaterials::default();
        for property in extensions.get("VRM").o().get("materialProperties").a() {
            let property = property.o();
            let name = property.get("name").txt();
            let vectors = property.get("vectorProperties").o();
            let numbers = property.get("floatProperties").o();
            let textures = property.get("textureProperties").o();
            let shade = vectors.get("_ShadeColor").a();
            if shade.len() >= 3 {
                old.shades.insert(name.clone(), clamped_colour(shade));
            }
            let rim = vectors.get("_RimColor").a();
            if rim.len() >= 3 {
                let f = |key: &str, or: f64| numbers.get(key).num(or) as f32;
                old.rims.insert(
                    name.clone(),
                    OldRim { colour: clamped_colour(rim), power: f("_RimFresnelPower", 1.0), lift: f("_RimLift", 0.0), mix: f("_RimLightingMix", 0.0) },
                );
            }
            let f = |key: &str| numbers.get(key).num(0.0) as f32;
            let moves = OldMoves {
                sphere: textures.get("_SphereAdd").int(-1),
                mask: textures.get("_UvAnimMaskTexture").int(-1),
                scroll: [f("_UvAnimScrollX"), f("_UvAnimScrollY")],
                turns: f("_UvAnimRotation"),
            };
            if moves.sphere >= 0 || moves.scroll != [0.0, 0.0] || moves.turns != 0.0 {
                old.moves.insert(name, moves);
            }
        }
        old
    }
}

/// What the reader builds as it goes over the scene.
pub(crate) struct Builder<'a> {
    pub g: Gltf<'a>,
    pub root: &'a Object,
    folder: &'a Path,
    pub nodes: &'a [Json],
    pub meshes: &'a [Json],
    pub m: Mesh,
    pub rig: Rig,
    pub turned_round: bool,
    old: OldMaterials,
    pub rest_world: Vec<Mat4>,
    /// Each slot's matrix as the file stands.
    pub slot_rest: Vec<Mat4>,
    node_slot: HashMap<i32, i32>,
    skin_first: Vec<i32>,
    skin_joints: Vec<i32>,
    pub shape_first: Vec<i32>,
    pub shape_count: Vec<i32>,
    pictures: HashMap<(i32, bool), Option<Arc<Picture>>>,
    material_at: HashMap<i32, i32>,
    compressed: bool,
}

impl<'a> Builder<'a> {
    fn add_slot(&mut self, node: i32, inverse_bind: Mat4) -> i32 {
        let node = if node >= 0 && (node as usize) < self.nodes.len() { node } else { -1 };
        self.rig.hooks.push(Slot { node, inverse_bind });
        let world = if node >= 0 { self.rest_world[node as usize] } else { Mat4::IDENTITY };
        self.slot_rest.push(world.mul(&inverse_bind));
        self.rig.hooks.len() as i32 - 1
    }

    /// A point of the file's in the layer's axes (and back: it is its own
    /// undoing).
    pub(crate) fn in_our_axes(&self, v: V3) -> V3 {
        if self.turned_round {
            v3(-v.x, -v.y, v.z)
        } else {
            v3(v.x, -v.y, -v.z)
        }
    }

    fn add_skins(&mut self) {
        for skin in self.root.get("skins").a() {
            let skin = skin.o();
            let joints = skin.get("joints").a();
            let binds = self.g.span(skin.get("inverseBindMatrices").int(-1)).filter(|b| b.components == 16);
            let read: Vec<Mat4> = (0..joints.len())
                .map(|j| match &binds {
                    Some(binds) if j < binds.count => {
                        let mut v = [0.0; 16];
                        for (e, v) in v.iter_mut().enumerate() {
                            *v = value(binds, j, e);
                        }
                        Mat4::from_columns(&v)
                    }
                    _ => Mat4::IDENTITY,
                })
                .collect();
            self.skin_first.push(self.rig.hooks.len() as i32);
            self.skin_joints.push(joints.len() as i32);
            for (joint, bind) in joints.iter().zip(read) {
                self.add_slot(joint.int(-1), bind);
            }
        }
    }

    /// Each mesh's shapes (morph targets), named as the file names them, at the
    /// weights it gives them -- a node's own over its mesh's.
    fn add_shapes(&mut self) {
        for (k, mesh) in self.meshes.iter().enumerate() {
            let mesh = mesh.o();
            let mut targets = 0;
            let mut names = mesh.get("extras").o().get("targetNames").a();
            for primitive in mesh.get("primitives").a() {
                let primitive = primitive.o();
                targets = targets.max(primitive.get("targets").a().len());
                if names.is_empty() {
                    names = primitive.get("extras").o().get("targetNames").a();
                }
            }
            let given = mesh.get("weights").a();
            let mesh_name = mesh.get("name").txt().trim().to_string();
            self.shape_first.push(self.rig.shapes.len() as i32);
            self.shape_count.push(targets as i32);
            for j in 0..targets {
                let mut name = names.get(j).txt().trim().to_string();
                if name.is_empty() {
                    let of = if mesh_name.is_empty() { format!("Mesh {}", k + 1) } else { mesh_name.clone() };
                    name = format!("{of} {}", j + 1);
                }
                self.rig.shapes.push(Shape { name, ..Shape::default() });
                let weight = given.get(j).num(0.0);
                self.rig.shape_rest.push(if weight.is_finite() { weight as f32 } else { 0.0 });
            }
        }
        for node in self.nodes {
            let node = node.o();
            let mesh = node.get("mesh").int(-1);
            let given = node.get("weights").a();
            if mesh < 0 || mesh as usize >= self.meshes.len() {
                continue;
            }
            for (j, w) in given.iter().take(self.shape_count[mesh as usize] as usize).enumerate() {
                let weight = w.num(0.0);
                self.rig.shape_rest[self.shape_first[mesh as usize] as usize + j] = if weight.is_finite() { weight as f32 } else { 0.0 };
            }
        }
    }

    /// A texture's picture, each read once (twice where an opaque material
    /// shares one with a cut-out one: the opaque one shows it whole).
    fn picture(&mut self, texture: i32, opaque: bool) -> Option<Arc<Picture>> {
        let textures = self.root.get("textures").a();
        let images = self.root.get("images").a();
        let texture = textures.get(usize::try_from(texture).ok()?)?;
        let source = texture.o().get("source").int(-1);
        let image = images.get(usize::try_from(source).ok()?)?.o();
        if let Some(known) = self.pictures.get(&(source, opaque)) {
            return known.clone();
        }
        let bytes = if image.contains("bufferView") {
            self.g.view_bytes(image.get("bufferView").int(-1))
        } else {
            uri_bytes(&image.get("uri").txt(), self.folder, &mut self.m.files)
        };
        let read = image::load_from_memory(&bytes).ok().map(|read| {
            let mut rgba = read.to_rgba8();
            if opaque {
                rgba.pixels_mut().for_each(|p| p[3] = 255);
            }
            let (w, h) = rgba.dimensions();
            Arc::new(Picture::from_straight(w, h, rgba.into_raw()))
        });
        self.pictures.insert((source, opaque), read.clone());
        read
    }

    /// Ours for the file's material `index`; -1 for none.
    fn material_for(&mut self, index: i32) -> i32 {
        let materials = self.root.get("materials").a();
        let Some(source) = usize::try_from(index).ok().and_then(|i| materials.get(i)) else { return -1 };
        if let Some(&known) = self.material_at.get(&index) {
            return known;
        }
        let source = source.o();
        let mut material = Material { name: source.get("name").txt(), colour: V3::ONE, cutoff: 0.0, ..Material::default() };
        let pbr = source.get("pbrMetallicRoughness").o();
        let factor = pbr.get("baseColorFactor").a();
        let mut alpha = 1.0;
        if factor.len() >= 3 {
            material.colour = shown_colour(factor, 1.0);
            if factor.len() >= 4 {
                alpha = (factor[3].num(0.0) as f32).clamp(0.0, 1.0);
            }
        }
        let mode = match source.get("alphaMode") {
            Some(Json::String(s)) => s.to_str().into_owned(),
            _ => "OPAQUE".into(),
        };
        if mode == "BLEND" {
            material.see_through = true;
            material.opacity = alpha;
        } else if mode == "MASK" {
            material.cutoff = source.get("alphaCutoff").num(0.5) as f32;
        }
        material.picture = self.picture(pbr.get("baseColorTexture").o().get("index").int(-1), mode == "OPAQUE");
        let extensions = source.get("extensions").o();
        let mtoon = extensions.get("VRMC_materials_mtoon").o();
        // VRM's MToon: the colour its side away from the light takes.
        let shade = mtoon.get("shadeColorFactor").a();
        if shade.len() >= 3 {
            material.shade = shown_colour(shade, 1.0);
        } else if let Some(&shade) = self.old.shades.get(&material.name) {
            material.shade = shade;
        }
        // The light it gives off itself (glTF's emissive).
        let glow = source.get("emissiveFactor").a();
        if glow.len() >= 3 {
            let strength = extensions.get("KHR_materials_emissive_strength").o().get("emissiveStrength").num(1.0).max(0.0);
            material.glow = shown_colour(glow, strength);
            if material.glow != V3::ZERO {
                material.glow_picture = self.picture(source.get("emissiveTexture").o().get("index").int(-1), true);
            }
        }
        // VRM's MToon: the light round its edges.
        let rim = mtoon.get("parametricRimColorFactor").a();
        if rim.len() >= 3 {
            material.rim = shown_colour(rim, 1.0);
            material.rim_power = mtoon.get("parametricRimFresnelPowerFactor").num(5.0) as f32;
            material.rim_lift = mtoon.get("parametricRimLiftFactor").num(0.0) as f32;
            material.rim_light_mix = mtoon.get("rimLightingMixFactor").num(1.0) as f32;
        } else if let Some(&kept) = self.old.rims.get(&material.name) {
            material.rim = kept.colour;
            material.rim_power = kept.power;
            material.rim_lift = kept.lift;
            material.rim_light_mix = kept.mix;
        }
        // VRM's MToon: a matcap added round it, and its pictures moving.
        let matcap = mtoon.get("matcapTexture").o().get("index").int(-1);
        if matcap >= 0 {
            material.matcap = self.picture(matcap, true);
            let factor = mtoon.get("matcapFactor").a();
            if factor.len() >= 3 {
                material.matcap_colour = shown_colour(factor, 1.0);
            }
            material.matcap_light_mix = (mtoon.get("rimLightingMixFactor").num(1.0) as f32).clamp(0.0, 1.0);
        }
        let across = mtoon.get("uvAnimationScrollXSpeedFactor").num(0.0);
        let down = mtoon.get("uvAnimationScrollYSpeedFactor").num(0.0);
        let turn = mtoon.get("uvAnimationRotationSpeedFactor").num(0.0);
        if across != 0.0 || down != 0.0 || turn != 0.0 {
            material.uv_scroll = [across as f32, -down as f32];
            material.uv_turn = -turn as f32;
            material.uv_scroll_first = false;
            material.uv_mask = self.picture(mtoon.get("uvAnimationMaskTexture").o().get("index").int(-1), true);
            material.uv_mask_channel = 2;
        } else if let Some(&moved) = self.old.moves.get(&material.name) {
            if material.matcap.is_none() && moved.sphere >= 0 {
                material.matcap = self.picture(moved.sphere, true);
            }
            material.uv_scroll = moved.scroll;
            material.uv_turn = (f64::from(moved.turns) * 2.0 * std::f64::consts::PI) as f32;
            material.uv_scroll_first = true;
            if moved.scroll != [0.0, 0.0] || moved.turns != 0.0 {
                material.uv_mask = self.picture(moved.mask, true);
            }
            material.uv_mask_channel = 0;
        }
        let ours = self.m.materials.len() as i32;
        self.m.materials.push(material);
        self.material_at.insert(index, ours);
        ours
    }

    fn add_primitive(&mut self, primitive: &Object, world: &Mat4, node: i32, skin: i32, mesh: i32) {
        let mode = primitive.get("mode").int(4);
        if !(4..=6).contains(&mode) {
            return; // points and lines show nothing here
        }
        if primitive.get("extensions").o().contains("KHR_draco_mesh_compression") {
            self.compressed = true;
        }
        let attributes = primitive.get("attributes").o();
        let attribute = |name: &str| attributes.get(name).int(-1);
        let positions_at = attribute("POSITION");
        // Its points, read before anything else is borrowed.
        let points: Vec<V3> = match self.g.span(positions_at).filter(|s| s.components >= 3) {
            Some(span) => (0..span.count).map(|i| v3(value(&span, i, 0), value(&span, i, 1), value(&span, i, 2))).collect(),
            None => {
                self.m.skipped_faces += 1;
                return;
            }
        };
        let count = points.len();
        let base = self.m.positions.len() as i32;
        // Its shapes: how far each moves its points and bends their normals at
        // its whole weight.
        let targets = primitive.get("targets").a();
        let shaped = mesh >= 0 && (mesh as usize) < self.shape_first.len();
        let first = if shaped { self.shape_first[mesh as usize] as usize } else { 0 };
        let many = if shaped { targets.len().min(self.shape_count[mesh as usize] as usize) } else { 0 };
        let moves: Vec<Vec<f32>> =
            (0..many).map(|k| self.g.numbers(targets[k].o().get("POSITION").int(-1), 3, count).unwrap_or_default()).collect();
        let bends: Vec<Vec<f32>> =
            (0..many).map(|k| self.g.numbers(targets[k].o().get("NORMAL").int(-1), 3, count).unwrap_or_default()).collect();
        let shaped_at = |rest: &[f32], by: &[Vec<f32>], i: usize, mut v: V3| {
            for (k, d) in by.iter().enumerate() {
                let w = rest[first + k];
                if w != 0.0 && d.len() >= count * 3 {
                    v += w * v3(d[i * 3], d[i * 3 + 1], d[i * 3 + 2]);
                }
            }
            v
        };
        // What its points hang on: the joints of its skin by their weights --
        // or the node it stands on.
        let mut sets: Vec<(Vec<[f32; 4]>, Vec<[f32; 4]>)> = Vec::new();
        if skin >= 0 && (skin as usize) < self.skin_joints.len() {
            for k in 0..2 {
                let read = |name: String| {
                    let span = self.g.span(attribute(&name))?;
                    (span.components == 4 && span.count >= count)
                        .then(|| (0..count).map(|i| [0, 1, 2, 3].map(|c| value(&span, i, c))).collect::<Vec<_>>())
                };
                let (Some(joints), Some(weights)) = (read(format!("JOINTS_{k}")), read(format!("WEIGHTS_{k}"))) else { break };
                sets.push((joints, weights));
            }
        }
        let skinned = !sets.is_empty();
        let mut still = -1;
        if !skinned && skin < 0 && node >= 0 {
            still = match self.node_slot.get(&node) {
                Some(&slot) => slot,
                None => {
                    let slot = self.add_slot(node, Mat4::IDENTITY);
                    self.node_slot.insert(node, slot);
                    slot
                }
            };
        }
        let mut rest: Vec<Mat4> = Vec::new();
        for i in 0..count {
            let mut hang = [-1; 4];
            let mut weight = [1.0, 0.0, 0.0, 0.0];
            if skinned {
                // The four that pull hardest, their weights made to add to 1.
                let mut pulls: Vec<(f32, i32)> = Vec::with_capacity(8);
                for (joints, weights) in &sets {
                    for k in 0..4 {
                        let joint = joints[i][k] as i32;
                        let pull = weights[i][k];
                        if pull > 0.0 && pull.is_finite() && joint >= 0 && joint < self.skin_joints[skin as usize] {
                            pulls.push((pull, self.skin_first[skin as usize] + joint));
                        }
                    }
                }
                pulls.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));
                pulls.truncate(4);
                let sum: f32 = pulls.iter().map(|p| p.0).sum();
                let mut blend = Mat4::IDENTITY;
                if sum > 0.0 {
                    for k in 0..4 {
                        hang[k] = pulls.get(k).map_or(-1, |p| p.1);
                        weight[k] = pulls.get(k).map_or(0.0, |p| p.0 / sum);
                    }
                    blend = self.slot_rest[hang[0] as usize].times(weight[0]);
                    for k in 1..pulls.len() {
                        blend = blend.plus(&self.slot_rest[hang[k] as usize].times(weight[k]));
                    }
                }
                rest.push(blend);
            } else {
                hang[0] = still;
            }
            let local = shaped_at(&self.rig.shape_rest, &moves, i, points[i]);
            self.rig.local.push(local);
            self.rig.hangs.push(hang);
            self.rig.weights.push(weight);
            let placed = if skinned { rest[i].map(local) } else { world.map(local) };
            self.m.positions.push(self.in_our_axes(placed));
        }
        let turn = world.normal_matrix();
        let mirrored = if skinned { rest.first().is_some_and(|r| r.determinant() < 0.0) } else { world.determinant() < 0.0 };
        // Normals, pictures' corners and colours: each by its point's number.
        let read3 = |index: i32| {
            self.g
                .span(index)
                .filter(|s| s.components >= 3 && s.count >= count)
                .map(|s| (0..count).map(|i| v3(value(&s, i, 0), value(&s, i, 1), value(&s, i, 2))).collect::<Vec<_>>())
        };
        let normals = read3(attribute("NORMAL"));
        let colours = read3(attribute("COLOR_0"));
        let uvs = self
            .g
            .span(attribute("TEXCOORD_0"))
            .filter(|s| s.components >= 2 && s.count >= count)
            .map(|s| (0..count).map(|i| [value(&s, i, 0), 1.0 - value(&s, i, 1)]).collect::<Vec<_>>());
        let normal_base = self.m.normals.len() as i32;
        let uv_base = self.m.uvs.len() as i32;
        if let Some(normals) = &normals {
            for i in 0..count {
                let n = shaped_at(&self.rig.shape_rest, &bends, i, normals[i]);
                let own = if skinned { rest[i].normal_matrix() } else { turn };
                self.m.normals.push(self.in_our_axes(map3(&own, n)));
            }
        }
        // What its shapes move: only the points each moves, and their normals.
        for k in 0..many {
            let (by, bent) = (&moves[k], &bends[k]);
            let has_moves = by.len() >= count * 3;
            let has_bends = normals.is_some() && bent.len() >= count * 3;
            if !has_moves && !has_bends {
                continue;
            }
            let shape = &mut self.rig.shapes[first + k];
            for i in 0..count {
                let at = i * 3;
                let by = if has_moves { v3(by[at], by[at + 1], by[at + 2]) } else { V3::ZERO };
                let bend = if has_bends { v3(bent[at], bent[at + 1], bent[at + 2]) } else { V3::ZERO };
                if (by == V3::ZERO && bend == V3::ZERO) || !by.finite() || !bend.finite() {
                    continue;
                }
                shape.points.push(base + i as i32);
                shape.normals_at.push(if has_bends { normal_base + i as i32 } else { -1 });
                shape.moves.push(by);
                shape.turns.push(bend);
            }
        }
        if let Some(uvs) = &uvs {
            self.m.uvs.extend_from_slice(uvs);
        }
        if colours.is_some() || !self.m.colours.is_empty() {
            self.m.colours.resize(base as usize, V3::ONE);
            for i in 0..count {
                let c = colours.as_ref().map_or(V3::ONE, |c| v3(shown_from_linear(c[i].x), shown_from_linear(c[i].y), shown_from_linear(c[i].z)));
                self.m.colours.push(c);
            }
        }
        let order: Vec<u32> = if primitive.contains("indices") {
            match self.g.span(primitive.get("indices").int(-1)).filter(|s| s.components == 1) {
                Some(span) => (0..span.count).map(|i| index_value(&span, i)).collect(),
                None => {
                    self.m.skipped_faces += 1;
                    return;
                }
            }
        } else {
            (0..count as u32).collect()
        };
        let material = self.material_for(primitive.get("material").int(-1));
        let m = &mut self.m;
        let has_normals = normals.is_some();
        let has_uvs = uvs.is_some();
        let mut triangle = |a: u32, mut b: u32, mut c: u32| {
            if a as usize >= count || b as usize >= count || c as usize >= count {
                m.skipped_faces += 1;
                return;
            }
            // Mirrored by its node, its fronts are wound the other way.
            if mirrored {
                std::mem::swap(&mut b, &mut c);
            }
            let mut t = Triangle { material, ..Triangle::default() };
            for (corner, at) in t.corners.iter_mut().zip([a, b, c]) {
                let n = normal_base + at as i32;
                *corner = Corner {
                    position: base + at as i32,
                    normal: if has_normals && m.normals[n as usize].length_squared() > 1e-24 { n } else { -1 },
                    uv: if has_uvs { uv_base + at as i32 } else { -1 },
                    lit: 0,
                };
            }
            m.triangles.push(t);
        };
        let n = order.len();
        match mode {
            4 => (0..n / 3).for_each(|i| triangle(order[i * 3], order[i * 3 + 1], order[i * 3 + 2])),
            5 => (0..n.saturating_sub(2)).for_each(|i| {
                if i % 2 == 0 {
                    triangle(order[i], order[i + 1], order[i + 2])
                } else {
                    triangle(order[i + 1], order[i], order[i + 2])
                }
            }),
            _ => (1..n.saturating_sub(1)).for_each(|i| triangle(order[0], order[i], order[i + 1])),
        }
    }

    /// The scene's nodes, each placed by those above it. A skinned mesh stands
    /// where its joints put it, whatever its own node says.
    fn visit(&mut self, index: i32, above: &Mat4, depth: i32, visited: &mut HashSet<i32>) {
        if index < 0 || index as usize >= self.nodes.len() || depth > 64 || !visited.insert(index) {
            return;
        }
        let node = self.nodes[index as usize].o();
        let world = above.mul(&node_matrix(node));
        let mesh = node.get("mesh").int(-1);
        if mesh >= 0 && (mesh as usize) < self.meshes.len() {
            let placed = if node.contains("skin") { Mat4::IDENTITY } else { world };
            let skin = if node.contains("skin") { node.get("skin").int(-1).max(0) } else { -1 };
            let meshes = self.meshes;
            for primitive in meshes[mesh as usize].o().get("primitives").a() {
                self.add_primitive(primitive.o(), &placed, index, skin, mesh);
            }
        }
        for child in node.get("children").a() {
            self.visit(child.int(-1), &world, depth + 1, visited);
        }
    }

    fn add_scene(&mut self) {
        let scenes = self.root.get("scenes").a();
        let at = self.root.get("scene").int(0);
        let roots: Vec<i32> = if at >= 0 && (at as usize) < scenes.len() {
            scenes[at as usize].o().get("nodes").a().iter().map(|n| n.int(-1)).collect()
        } else {
            // No scene: every node no other has under it.
            let under: HashSet<i32> = self.nodes.iter().flat_map(|n| n.o().get("children").a().iter().map(|c| c.int(-1))).collect();
            (0..self.nodes.len() as i32).filter(|i| !under.contains(i)).collect()
        };
        let mut visited = HashSet::new();
        for root in roots {
            self.visit(root, &Mat4::IDENTITY, 0, &mut visited);
        }
        if self.nodes.is_empty() {
            let meshes = self.meshes;
            for (k, mesh) in meshes.iter().enumerate() {
                for primitive in mesh.o().get("primitives").a() {
                    self.add_primitive(primitive.o(), &Mat4::IDENTITY, -1, -1, k as i32);
                }
            }
        }
    }
}

/// The mesh of a glTF file's bytes; `folder` is where its own files are.
pub fn read_gltf(data: &[u8], folder: &Path) -> Mesh {
    let mut m = Mesh::default();
    // A .glb (and a .vrm): a header, then chunks -- the JSON, then the binary.
    let (json, binary) = gltf_json(data);
    let Some(root) = root_object(json) else {
        m.error = "it is not a glTF file that can be read".into();
        return m;
    };
    if !root.get("asset").o().get("version").txt().starts_with('2') {
        m.error = "only glTF 2.0 files are read".into();
        return m;
    }
    // VRM 0.x avatars stand facing away (-z); VRM 1.0 and other glTF face +z.
    let extensions = root.get("extensions").o();
    let turned_round = extensions.contains("VRM") && !extensions.contains("VRMC_vrm");
    let g = Gltf::new(&root, binary, folder, &mut m.files);
    let nodes = root.get("nodes").a();
    let mut rig = Rig { turned_round, ..Rig::default() };
    rig_nodes(nodes, &mut rig);
    let rest_world = rig::worlds(&rig, None, 0.0, None);
    let mut b = Builder {
        g,
        root: &root,
        folder,
        nodes,
        meshes: root.get("meshes").a(),
        m,
        rig,
        turned_round,
        old: OldMaterials::new(extensions),
        rest_world,
        slot_rest: Vec::new(),
        node_slot: HashMap::new(),
        skin_first: Vec::new(),
        skin_joints: Vec::new(),
        shape_first: Vec::new(),
        shape_count: Vec::new(),
        pictures: HashMap::new(),
        material_at: HashMap::new(),
        compressed: false,
    };
    b.add_skins();
    b.add_shapes();
    b.add_scene();
    if !b.m.colours.is_empty() {
        let n = b.m.positions.len();
        b.m.colours.resize(n, V3::ONE);
    }
    finish_mesh(&mut b.m);
    if b.m.triangles.is_empty() && b.compressed {
        b.m.error = "its meshes are compressed (Draco), which is not read yet".into();
    }
    if !b.m.triangles.is_empty() {
        b.add_animations();
    }
    b.add_expressions();
    b.add_bones();
    b.add_look_at();
    b.add_springs();
    b.keep_rig();
    b.m
}
