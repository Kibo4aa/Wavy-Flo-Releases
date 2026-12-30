//! MMD models (.pmx, PMX 2.0 and 2.1), read whole -- points, faces,
//! materials and their pictures, bones, morphs, rigid bodies -- and made over
//! into the glTF a VRM 1.0 avatar is, in memory and never written, so the one
//! reader (gltf.rs) takes it: skinned to its bones, its morphs as shapes,
//! あいうえお and まばたき as the expressions lip sync and blinking drive, its
//! bones named as a humanoid's for the dances (VMD, BVH, VRMA), and the rigid
//! bodies its hair and skirts hang from as spring bones.
//!
//! MMD's space is left-handed (its z toward the back); glTF's right-handed:
//! z turned round, the faces' corners taken the other way about, and the
//! unit (about 8 cm) made metres as a VRM avatar measures.

use std::fmt::Write as _;
use std::path::Path;

use super::Mesh;

/// MMD's unit, about 8 cm, in metres.
const UNIT: f32 = 0.08;
/// The most morphs taken: past it, the rest are left.
const MOST_MORPHS: usize = 1024;

/// The file read, piece by piece.
struct Reader<'a> {
    data: &'a [u8],
    at: usize,
    utf8: bool,
    /// The sizes of its numbers for vertices, textures, materials, bones,
    /// morphs and rigid bodies.
    sizes: [usize; 6],
}

const VERTEX: usize = 0;
const TEXTURE: usize = 1;
const MATERIAL: usize = 2;
const BONE: usize = 3;
const MORPH: usize = 4;
const BODY: usize = 5;

type Read<T> = Result<T, String>;

impl Reader<'_> {
    fn take(&mut self, n: usize) -> Read<&[u8]> {
        let end = self.at.checked_add(n).filter(|&e| e <= self.data.len()).ok_or("the file ends too soon")?;
        let piece = &self.data[self.at..end];
        self.at = end;
        Ok(piece)
    }
    fn u8(&mut self) -> Read<u8> {
        Ok(self.take(1)?[0])
    }
    fn u16(&mut self) -> Read<u16> {
        let b = self.take(2)?;
        Ok(u16::from_le_bytes([b[0], b[1]]))
    }
    fn i32(&mut self) -> Read<i32> {
        let b = self.take(4)?;
        Ok(i32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }
    fn f32(&mut self) -> Read<f32> {
        let b = self.take(4)?;
        Ok(f32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }
    fn floats<const N: usize>(&mut self) -> Read<[f32; N]> {
        let mut out = [0.0; N];
        for v in &mut out {
            *v = self.f32()?;
        }
        Ok(out)
    }
    /// A count, never below 0 nor past what the file could hold.
    fn count(&mut self, each: usize) -> Read<usize> {
        let n = self.i32()?;
        let n = usize::try_from(n).map_err(|_| "a count below zero")?;
        if n.saturating_mul(each.max(1)) > self.data.len() - self.at {
            return Err("a count past the end of the file".into());
        }
        Ok(n)
    }
    fn text(&mut self) -> Read<String> {
        let n = self.count(1)?;
        let utf8 = self.utf8;
        let bytes = self.take(n)?;
        Ok(if utf8 {
            String::from_utf8_lossy(bytes).into_owned()
        } else {
            let units: Vec<u16> = bytes.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
            String::from_utf16_lossy(&units)
        })
    }
    /// An index: -1 for none. A vertex's is unsigned in one and two bytes.
    fn index(&mut self, kind: usize) -> Read<i32> {
        Ok(match (self.sizes[kind], kind == VERTEX) {
            (1, true) => i32::from(self.u8()?),
            (2, true) => i32::from(self.u16()?),
            (1, false) => i32::from(self.u8()? as i8),
            (2, false) => i32::from(self.u16()? as i16),
            _ => self.i32()?,
        })
    }
}

struct Vertex {
    position: [f32; 3],
    normal: [f32; 3],
    uv: [f32; 2],
    joints: [i32; 4],
    weights: [f32; 4],
}

struct Material {
    name: String,
    diffuse: [f32; 4],
    double_sided: bool,
    texture: i32,
    sphere: i32,
    /// 1 multiplied, 2 added.
    sphere_mode: u8,
    /// How many corners of the faces are its.
    corners: usize,
}

struct Bone {
    name: String,
    position: [f32; 3],
    parent: i32,
}

#[derive(Default)]
struct Morph {
    name: String,
    /// A vertex morph's: which points it moves and how far.
    moves: Vec<(u32, [f32; 3])>,
    /// A group morph's: which morphs, how much of each.
    group: Vec<(i32, f32)>,
}

struct Body {
    bone: i32,
    /// 0 sphere, 1 box, 2 capsule.
    shape: u8,
    size: [f32; 3],
    position: [f32; 3],
    turn: [f32; 3],
    /// 0 follows its bone; 1 and 2 swing with physics.
    mode: u8,
}

struct Model {
    name: String,
    vertices: Vec<Vertex>,
    corners: Vec<u32>,
    textures: Vec<String>,
    materials: Vec<Material>,
    bones: Vec<Bone>,
    morphs: Vec<Morph>,
    bodies: Vec<Body>,
}

fn read(data: &[u8]) -> Read<Model> {
    let mut r = Reader { data, at: 0, utf8: false, sizes: [4; 6] };
    if r.take(4)? != b"PMX " {
        return Err("it is not a PMX model".into());
    }
    let version = r.f32()?;
    if !(1.99..2.2).contains(&version) {
        return Err(format!("it is PMX {version}, which Wavy-Flo does not read"));
    }
    let globals = usize::from(r.u8()?);
    if globals < 8 {
        return Err("its header is too short".into());
    }
    let g = r.take(globals)?.to_vec();
    r.utf8 = g[0] == 1;
    let extra_uvs = usize::from(g[1].min(4));
    for (k, size) in r.sizes.iter_mut().enumerate() {
        *size = usize::from(g[2 + k]);
        if ![1, 2, 4].contains(size) {
            return Err("its header names numbers of a size PMX has not".into());
        }
    }
    let name = r.text()?;
    let _ = (r.text()?, r.text()?, r.text()?);

    // The least a point takes: its place, normal, corner, one bone and its outline.
    let n = r.count(38)?;
    let mut vertices = Vec::with_capacity(n);
    for _ in 0..n {
        let position = r.floats::<3>()?;
        let normal = r.floats::<3>()?;
        let uv = r.floats::<2>()?;
        r.take(16 * extra_uvs)?;
        let (mut joints, mut weights) = ([-1; 4], [0.0f32; 4]);
        match r.u8()? {
            0 => {
                joints[0] = r.index(BONE)?;
                weights[0] = 1.0;
            }
            kind @ (1 | 3) => {
                // BDEF2, and SDEF taken as it (its centre and two ends read past).
                joints[0] = r.index(BONE)?;
                joints[1] = r.index(BONE)?;
                weights[0] = r.f32()?;
                weights[1] = 1.0 - weights[0];
                if kind == 3 {
                    r.floats::<9>()?;
                }
            }
            2 | 4 => {
                // BDEF4, and QDEF taken as it.
                for j in &mut joints {
                    *j = r.index(BONE)?;
                }
                weights = r.floats::<4>()?;
            }
            kind => return Err(format!("a point is weighted in a way PMX has not ({kind})")),
        }
        vertices.push(Vertex { position, normal, uv, joints, weights });
        r.f32()?; // the outline's scale at the point
    }

    let n = r.count(1)?;
    let mut corners = Vec::with_capacity(n);
    for _ in 0..n {
        corners.push(u32::try_from(r.index(VERTEX)?).unwrap_or(0));
    }
    let n = r.count(4)?;
    let mut textures = Vec::with_capacity(n);
    for _ in 0..n {
        textures.push(r.text()?);
    }
    let n = r.count(4)?;
    let mut materials = Vec::with_capacity(n);
    for _ in 0..n {
        let name = r.text()?;
        let _ = r.text()?;
        let diffuse = r.floats::<4>()?;
        let _specular = r.floats::<4>()?;
        let _ambient = r.floats::<3>()?;
        let flags = r.u8()?;
        let _edge = r.floats::<5>()?;
        let texture = r.index(TEXTURE)?;
        let sphere = r.index(TEXTURE)?;
        let sphere_mode = r.u8()?;
        if r.u8()? == 0 {
            r.index(TEXTURE)?;
        } else {
            r.u8()?;
        }
        let _memo = r.text()?;
        let corners = usize::try_from(r.i32()?).unwrap_or(0);
        materials.push(Material { name, diffuse, double_sided: flags & 1 != 0, texture, sphere, sphere_mode, corners });
    }
    let n = r.count(4)?;
    let mut bones = Vec::with_capacity(n);
    for _ in 0..n {
        let name = r.text()?;
        let _ = r.text()?;
        let position = r.floats::<3>()?;
        let parent = r.index(BONE)?;
        let _layer = r.i32()?;
        let flags = r.u16()?;
        if flags & 0x0001 != 0 {
            r.index(BONE)?;
        } else {
            r.floats::<3>()?;
        }
        if flags & 0x0300 != 0 {
            r.index(BONE)?;
            r.f32()?;
        }
        if flags & 0x0400 != 0 {
            r.floats::<3>()?;
        }
        if flags & 0x0800 != 0 {
            r.floats::<6>()?;
        }
        if flags & 0x2000 != 0 {
            r.i32()?;
        }
        if flags & 0x0020 != 0 {
            r.index(BONE)?;
            r.i32()?;
            r.f32()?;
            let links = r.count(1)?;
            for _ in 0..links {
                r.index(BONE)?;
                if r.u8()? != 0 {
                    r.floats::<6>()?;
                }
            }
        }
        bones.push(Bone { name, position, parent });
    }
    let n = r.count(4)?;
    let mut morphs = Vec::with_capacity(n.min(MOST_MORPHS));
    for _ in 0..n {
        let mut m = Morph { name: r.text()?, ..Morph::default() };
        let _ = r.text()?;
        let _panel = r.u8()?;
        let kind = r.u8()?;
        let offsets = r.count(1)?;
        for _ in 0..offsets {
            match kind {
                0 | 9 => {
                    let morph = r.index(MORPH)?;
                    let weight = r.f32()?;
                    if kind == 0 {
                        m.group.push((morph, weight));
                    }
                }
                1 => {
                    let at = r.index(VERTEX)?;
                    let by = r.floats::<3>()?;
                    m.moves.push((u32::try_from(at).unwrap_or(u32::MAX), by));
                }
                2 => {
                    r.index(BONE)?;
                    r.floats::<7>()?;
                }
                3..=7 => {
                    r.index(VERTEX)?;
                    r.floats::<4>()?;
                }
                8 => {
                    r.index(MATERIAL)?;
                    r.take(1 + 4 * 28)?;
                }
                10 => {
                    r.index(BODY)?;
                    r.take(1 + 4 * 6)?;
                }
                _ => return Err(format!("a morph of a kind PMX has not ({kind})")),
            }
        }
        if morphs.len() < MOST_MORPHS {
            morphs.push(m);
        }
    }
    // Display frames, read past.
    let n = r.count(4)?;
    for _ in 0..n {
        let _ = (r.text()?, r.text()?, r.u8()?);
        let frames = r.count(1)?;
        for _ in 0..frames {
            let kind = r.u8()?;
            r.index(if kind == 0 { BONE } else { MORPH })?;
        }
    }
    // Rigid bodies: their joints and soft bodies after them are not needed.
    let mut bodies = Vec::new();
    if let Ok(n) = r.count(4) {
        for _ in 0..n {
            let _ = (r.text()?, r.text()?);
            let bone = r.index(BONE)?;
            let _ = (r.u8()?, r.u16()?);
            let shape = r.u8()?;
            let size = r.floats::<3>()?;
            let position = r.floats::<3>()?;
            let turn = r.floats::<3>()?;
            r.floats::<5>()?;
            let mode = r.u8()?;
            bodies.push(Body { bone, shape, size, position, turn, mode });
        }
    }
    Ok(Model { name, vertices, corners, textures, materials, bones, morphs, bodies })
}

/// A point of MMD's space in glTF's: z turned round, in metres.
fn place(p: [f32; 3]) -> [f32; 3] {
    [p[0] * UNIT, p[1] * UNIT, -p[2] * UNIT]
}

/// Text as JSON writes it.
fn quoted(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            c if (c as u32) < 0x20 => {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn numbers(v: &[f32]) -> String {
    let parts: Vec<String> = v.iter().map(|x| if x.is_finite() { format!("{x}") } else { "0".into() }).collect();
    format!("[{}]", parts.join(","))
}

/// A name made plain to be matched: wide letters and digits narrowed, narrow
/// kana widened (as motion.rs reads a dance's bones).
fn plain(name: &str) -> String {
    icu_normalizer::ComposingNormalizerBorrowed::new_nfkc().normalize(name.trim()).into_owned()
}

/// The humanoid's bones by the names MMD's models give them, each the first
/// of its names the model has. A leg's deforming bones (足D...) carry its
/// points where a model has them, its own turned by them.
fn human_names() -> Vec<(String, Vec<String>)> {
    let mut out: Vec<(String, Vec<String>)> = vec![
        ("hips".into(), vec!["下半身".into(), "センター".into()]),
        ("spine".into(), vec!["上半身".into()]),
        ("chest".into(), vec!["上半身2".into()]),
        ("upperChest".into(), vec!["上半身3".into()]),
        ("neck".into(), vec!["首".into()]),
        ("head".into(), vec!["頭".into()]),
    ];
    for (side, mark) in [("left", "左"), ("right", "右")] {
        let named = |names: &[&str]| names.iter().map(|n| format!("{mark}{n}")).collect::<Vec<_>>();
        out.push((format!("{side}Eye"), named(&["目"])));
        out.push((format!("{side}Shoulder"), named(&["肩"])));
        out.push((format!("{side}UpperArm"), named(&["腕"])));
        out.push((format!("{side}LowerArm"), named(&["ひじ", "肘"])));
        out.push((format!("{side}Hand"), named(&["手首"])));
        out.push((format!("{side}UpperLeg"), named(&["足D", "足"])));
        out.push((format!("{side}LowerLeg"), named(&["ひざD", "ひざ", "膝"])));
        out.push((format!("{side}Foot"), named(&["足首D", "足首"])));
        out.push((format!("{side}Toes"), named(&["足先EX", "つま先"])));
        out.push((format!("{side}ThumbMetacarpal"), named(&["親指0"])));
        out.push((format!("{side}ThumbProximal"), named(&["親指1"])));
        out.push((format!("{side}ThumbDistal"), named(&["親指2"])));
        for (finger, mmd) in [("Index", "人指"), ("Middle", "中指"), ("Ring", "薬指"), ("Little", "小指")] {
            for (k, joint) in ["Proximal", "Intermediate", "Distal"].iter().enumerate() {
                out.push((format!("{side}{finger}{joint}"), named(&[&format!("{mmd}{}", k + 1)])));
            }
        }
    }
    out
}

/// The expressions a VRM avatar has, by the morphs MMD's models name them.
const EXPRESSIONS: [(&str, &[&str]); 13] = [
    ("aa", &["あ"]),
    ("ih", &["い"]),
    ("ou", &["う"]),
    ("ee", &["え"]),
    ("oh", &["お"]),
    ("blink", &["まばたき"]),
    ("blinkLeft", &["ウィンク", "ウィンク2"]),
    ("blinkRight", &["ウィンク右", "ウィンク2右"]),
    ("happy", &["笑い"]),
    ("angry", &["怒り"]),
    ("sad", &["困る"]),
    ("surprised", &["びっくり"]),
    ("relaxed", &["なごみ"]),
];

/// The binary part being built and the views and accessors into it.
#[derive(Default)]
struct Built {
    bin: Vec<u8>,
    views: Vec<String>,
    accessors: Vec<String>,
}

impl Built {
    fn view(&mut self, bytes: &[u8]) -> usize {
        while !self.bin.len().is_multiple_of(4) {
            self.bin.push(0);
        }
        let at = self.bin.len();
        self.bin.extend_from_slice(bytes);
        self.views.push(format!(r#"{{"buffer":0,"byteOffset":{at},"byteLength":{}}}"#, bytes.len()));
        self.views.len() - 1
    }
    fn floats(&mut self, v: &[f32], kind: &str, count: usize, bounds: Option<([f32; 3], [f32; 3])>) -> usize {
        let bytes: Vec<u8> = v.iter().flat_map(|x| x.to_le_bytes()).collect();
        let view = self.view(&bytes);
        let bounds = bounds.map_or_else(String::new, |(lo, hi)| format!(r#","min":{},"max":{}"#, numbers(&lo), numbers(&hi)));
        self.accessors.push(format!(r#"{{"bufferView":{view},"componentType":5126,"count":{count},"type":"{kind}"{bounds}}}"#));
        self.accessors.len() - 1
    }
    fn whole(&mut self, v: &[u32], count: usize) -> usize {
        let bytes: Vec<u8> = v.iter().flat_map(|x| x.to_le_bytes()).collect();
        let view = self.view(&bytes);
        self.accessors.push(format!(r#"{{"bufferView":{view},"componentType":5125,"count":{count},"type":"SCALAR"}}"#));
        self.accessors.len() - 1
    }
    fn shorts(&mut self, v: &[u16], count: usize) -> usize {
        let bytes: Vec<u8> = v.iter().flat_map(|x| x.to_le_bytes()).collect();
        let view = self.view(&bytes);
        self.accessors.push(format!(r#"{{"bufferView":{view},"componentType":5123,"count":{count},"type":"VEC4"}}"#));
        self.accessors.len() - 1
    }
    /// A morph's moves: zero but at the points it lists.
    fn sparse(&mut self, count: usize, moves: &[(u32, [f32; 3])]) -> usize {
        let indices: Vec<u8> = moves.iter().flat_map(|m| m.0.to_le_bytes()).collect();
        let values: Vec<u8> = moves.iter().flat_map(|m| place(m.1).into_iter().flat_map(f32::to_le_bytes)).collect();
        let (iv, vv) = (self.view(&indices), self.view(&values));
        self.accessors.push(format!(
            r#"{{"componentType":5126,"count":{count},"type":"VEC3","sparse":{{"count":{},"indices":{{"bufferView":{iv},"componentType":5125}},"values":{{"bufferView":{vv}}}}}}}"#,
            moves.len()
        ));
        self.accessors.len() - 1
    }
}

/// A PMX model as the glTF of a VRM 1.0 avatar: the document and its binary.
fn as_gltf(m: &Model) -> (String, Vec<u8>) {
    let mut b = Built::default();
    let count = m.vertices.len();
    let bones = m.bones.len();
    // Points, normals, picture corners, joints and weights.
    let mut positions = Vec::with_capacity(count * 3);
    let (mut lo, mut hi) = ([f32::MAX; 3], [f32::MIN; 3]);
    let mut normals = Vec::with_capacity(count * 3);
    let mut uvs = Vec::with_capacity(count * 2);
    let mut joints = Vec::with_capacity(count * 4);
    let mut weights = Vec::with_capacity(count * 4);
    for v in &m.vertices {
        let p = place(v.position);
        for k in 0..3 {
            lo[k] = lo[k].min(p[k]);
            hi[k] = hi[k].max(p[k]);
        }
        positions.extend_from_slice(&p);
        normals.extend_from_slice(&[v.normal[0], v.normal[1], -v.normal[2]]);
        uvs.extend_from_slice(&v.uv);
        let mut w = [0.0f32; 4];
        let mut j = [0u16; 4];
        for k in 0..4 {
            if v.joints[k] >= 0 && (v.joints[k] as usize) < bones && v.weights[k] > 0.0 && v.weights[k].is_finite() {
                j[k] = v.joints[k] as u16;
                w[k] = v.weights[k];
            }
        }
        let sum: f32 = w.iter().sum();
        if sum > 0.0 {
            w.iter_mut().for_each(|x| *x /= sum);
        } else {
            w[0] = 1.0;
        }
        joints.extend_from_slice(&j);
        weights.extend_from_slice(&w);
    }
    if count == 0 {
        (lo, hi) = ([0.0; 3], [0.0; 3]);
    }
    let position = b.floats(&positions, "VEC3", count, Some((lo, hi)));
    let normal = b.floats(&normals, "VEC3", count, None);
    let uv = b.floats(&uvs, "VEC2", count, None);
    let skinned = bones > 0;
    let (joint, weight) = if skinned { (Some(b.shorts(&joints, count)), Some(b.floats(&weights, "VEC4", count, None))) } else { (None, None) };

    // The morphs that move points, as shapes; the morph each became.
    let mut target_of = vec![-1i32; m.morphs.len()];
    let mut targets = Vec::new();
    let mut target_names = Vec::new();
    for (k, morph) in m.morphs.iter().enumerate() {
        let moves: Vec<(u32, [f32; 3])> = morph.moves.iter().copied().filter(|(at, _)| (*at as usize) < count).collect();
        if moves.is_empty() {
            continue;
        }
        target_of[k] = targets.len() as i32;
        targets.push(b.sparse(count, &moves));
        target_names.push(quoted(&morph.name));
    }
    let target_list = targets.iter().map(|a| format!(r#"{{"POSITION":{a}}}"#)).collect::<Vec<_>>().join(",");

    // One primitive a material, its share of the faces, corners the other way about.
    let mut primitives = Vec::new();
    let mut first = 0usize;
    for (k, material) in m.materials.iter().enumerate() {
        let end = (first + material.corners).min(m.corners.len());
        let mut faces: Vec<u32> = Vec::with_capacity(end - first);
        for tri in m.corners[first..end].chunks_exact(3) {
            if tri.iter().all(|&c| (c as usize) < count) {
                faces.extend_from_slice(&[tri[0], tri[2], tri[1]]);
            }
        }
        first = end;
        if faces.is_empty() {
            continue;
        }
        let indices = b.whole(&faces, faces.len());
        let mut attributes = format!(r#""POSITION":{position},"NORMAL":{normal},"TEXCOORD_0":{uv}"#);
        if let (Some(j), Some(w)) = (joint, weight) {
            let _ = write!(attributes, r#","JOINTS_0":{j},"WEIGHTS_0":{w}"#);
        }
        let targets = if target_list.is_empty() { String::new() } else { format!(r#","targets":[{target_list}]"#) };
        primitives.push(format!(r#"{{"attributes":{{{attributes}}},"indices":{indices},"material":{k}{targets}}}"#));
    }

    // Bones as nodes, each placed from its parent; the mesh's node after them.
    let rest: Vec<[f32; 3]> = m.bones.iter().map(|bone| place(bone.position)).collect();
    let parent_of = |i: usize| -> i32 {
        // A parent that is missing, or one that loops back, is none.
        let p = m.bones[i].parent;
        if p < 0 || p as usize >= bones || p as usize == i {
            return -1;
        }
        let mut seen = 0;
        let mut up = p;
        while up >= 0 && seen <= bones {
            if up as usize == i {
                return -1;
            }
            up = m.bones[up as usize].parent;
            if up >= 0 && up as usize >= bones {
                break;
            }
            seen += 1;
        }
        p
    };
    let parents: Vec<i32> = (0..bones).map(parent_of).collect();
    let mut children = vec![Vec::new(); bones];
    for (i, &p) in parents.iter().enumerate() {
        if p >= 0 {
            children[p as usize].push(i);
        }
    }
    let mut nodes = Vec::with_capacity(bones + 1);
    for (i, bone) in m.bones.iter().enumerate() {
        let from = if parents[i] >= 0 { rest[parents[i] as usize] } else { [0.0; 3] };
        let t = [rest[i][0] - from[0], rest[i][1] - from[1], rest[i][2] - from[2]];
        let kids = if children[i].is_empty() { String::new() } else { format!(r#","children":[{}]"#, children[i].iter().map(usize::to_string).collect::<Vec<_>>().join(",")) };
        nodes.push(format!(r#"{{"name":{},"translation":{}{kids}}}"#, quoted(&bone.name), numbers(&t)));
    }
    let mesh_node = nodes.len();
    nodes.push(format!(r#"{{"name":{},"mesh":0{}}}"#, quoted(&m.name), if skinned { r#","skin":0"# } else { "" }));
    let roots: Vec<String> = (0..bones).filter(|&i| parents[i] < 0).map(|i| i.to_string()).chain(std::iter::once(mesh_node.to_string())).collect();

    let skins = if skinned {
        let binds: Vec<f32> = rest.iter().flat_map(|p| [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, -p[0], -p[1], -p[2], 1.0]).collect();
        let inverse = b.floats(&binds, "MAT4", bones, None);
        format!(r#","skins":[{{"joints":[{}],"inverseBindMatrices":{inverse}}}]"#, (0..bones).map(|i| i.to_string()).collect::<Vec<_>>().join(","))
    } else {
        String::new()
    };

    // Materials: the diffuse colour (sRGB) as glTF's linear base colour, the
    // picture, a sphere added as a matcap, shading toon-like as MMD's.
    let linear = |c: f32| if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) };
    let mut materials = Vec::new();
    for material in &m.materials {
        let d = material.diffuse;
        let base = [linear(d[0].clamp(0.0, 1.0)), linear(d[1].clamp(0.0, 1.0)), linear(d[2].clamp(0.0, 1.0)), d[3].clamp(0.0, 1.0)];
        let texture = usize::try_from(material.texture).ok().filter(|&t| t < m.textures.len());
        let picture = texture.map_or_else(String::new, |t| format!(r#","baseColorTexture":{{"index":{t}}}"#));
        let mode = if base[3] < 0.999 {
            r#""alphaMode":"BLEND""#.to_string()
        } else if texture.is_some() {
            r#""alphaMode":"MASK","alphaCutoff":0.1"#.to_string()
        } else {
            r#""alphaMode":"OPAQUE""#.to_string()
        };
        let sphere = usize::try_from(material.sphere).ok().filter(|&t| t < m.textures.len() && material.sphere_mode == 2);
        let matcap = sphere.map_or_else(String::new, |t| format!(r#","matcapFactor":[1,1,1],"matcapTexture":{{"index":{t}}}"#));
        let shade = numbers(&[base[0] * 0.6, base[1] * 0.6, base[2] * 0.6]);
        materials.push(format!(
            r#"{{"name":{},"pbrMetallicRoughness":{{"baseColorFactor":{},"metallicFactor":0,"roughnessFactor":1{picture}}},{mode},"doubleSided":{},"extensions":{{"VRMC_materials_mtoon":{{"specVersion":"1.0","shadeColorFactor":{shade},"shadingToonyFactor":0.9{matcap}}}}}}}"#,
            quoted(&material.name),
            numbers(&base),
            material.double_sided
        ));
    }
    let images: Vec<String> = m.textures.iter().map(|t| format!(r#"{{"uri":{}}}"#, quoted(&t.replace('\\', "/").replace('%', "%25")))).collect();
    let textures: Vec<String> = (0..m.textures.len()).map(|i| format!(r#"{{"source":{i},"sampler":0}}"#)).collect();

    // The humanoid, by its bones' names.
    let plain_names: Vec<String> = m.bones.iter().map(|bone| plain(&bone.name)).collect();
    let mut human = Vec::new();
    for (id, names) in human_names() {
        if let Some(node) = names.iter().find_map(|n| plain_names.iter().position(|b| b == n)) {
            human.push(format!(r#"{}:{{"node":{node}}}"#, quoted(&id)));
        }
    }
    // The expressions, by the morphs' names: a group morph by what it is made of.
    let plain_morphs: Vec<String> = m.morphs.iter().map(|morph| plain(&morph.name)).collect();
    let mut expressions = Vec::new();
    for (id, names) in EXPRESSIONS {
        let Some(k) = names.iter().find_map(|n| plain_morphs.iter().position(|p| p == n)) else { continue };
        let mut binds = Vec::new();
        bind(m, &target_of, k, 1.0, 0, &mut binds);
        if binds.is_empty() {
            continue;
        }
        let list: Vec<String> = binds.iter().map(|(t, w)| format!(r#"{{"node":{mesh_node},"index":{t},"weight":{}}}"#, w.clamp(0.0, 1.0))).collect();
        expressions.push(format!(r#""{id}":{{"morphTargetBinds":[{}]}}"#, list.join(",")));
    }
    let springs = spring_bones(m, &parents, &rest);

    let mesh = format!(
        r#"{{"name":{},"primitives":[{}]{}{}}}"#,
        quoted(&m.name),
        primitives.join(","),
        if targets.is_empty() { String::new() } else { format!(r#","weights":[{}]"#, vec!["0"; targets.len()].join(",")) },
        if target_names.is_empty() { String::new() } else { format!(r#","extras":{{"targetNames":[{}]}}"#, target_names.join(",")) }
    );
    let mut used = vec![r#""VRMC_vrm""#, r#""VRMC_materials_mtoon""#];
    if !springs.is_empty() {
        used.push(r#""VRMC_springBone""#);
    }
    let vrm = format!(
        r#""VRMC_vrm":{{"specVersion":"1.0","meta":{{"name":{},"authors":["MMD"],"licenseUrl":""}},"humanoid":{{"humanBones":{{{}}}}},"expressions":{{"preset":{{{}}}}},"lookAt":{{"type":"bone"}}}}"#,
        quoted(&m.name),
        human.join(","),
        expressions.join(",")
    );
    let mut extensions = vrm;
    if !springs.is_empty() {
        let _ = write!(extensions, r#","VRMC_springBone":{springs}"#);
    }
    let json = format!(
        r#"{{"asset":{{"version":"2.0","generator":"Wavy-Flo PMX"}},"extensionsUsed":[{}],"scene":0,"scenes":[{{"nodes":[{}]}}],"nodes":[{}],"meshes":[{mesh}]{skins},"materials":[{}],"textures":[{}],"images":[{}],"samplers":[{{}}],"accessors":[{}],"bufferViews":[{}],"buffers":[{{"byteLength":{}}}],"extensions":{{{extensions}}}}}"#,
        used.join(","),
        roots.join(","),
        nodes.join(","),
        materials.join(","),
        textures.join(","),
        images.join(","),
        b.accessors.join(","),
        b.views.join(","),
        b.bin.len()
    );
    (json, b.bin)
}

/// The shapes and weights morph `k` moves, a group's by what it is made of.
fn bind(m: &Model, target_of: &[i32], k: usize, weight: f32, depth: u32, out: &mut Vec<(i32, f32)>) {
    if depth > 8 || k >= m.morphs.len() {
        return;
    }
    if target_of[k] >= 0 {
        out.push((target_of[k], weight));
    }
    for &(part, w) in &m.morphs[k].group {
        if let Ok(part) = usize::try_from(part) {
            bind(m, target_of, part, weight * w, depth + 1, out);
        }
    }
}

/// The rigid bodies as VRM spring bones: each chain of bones whose bodies
/// swing (hair, a skirt, a ribbon) a spring, kept off the bodies that follow
/// their bones (the head, the body) as colliders. As near as springs come to
/// MMD's physics; "" when there is none.
fn spring_bones(m: &Model, parents: &[i32], rest: &[[f32; 3]]) -> String {
    let bones = m.bones.len();
    let mut swinging = vec![None; bones];
    let mut colliders = Vec::new();
    for body in &m.bodies {
        let Ok(bone) = usize::try_from(body.bone) else { continue };
        if bone >= bones {
            continue;
        }
        let radius = (body.size[0] * UNIT).max(0.005);
        if body.mode == 0 {
            // A body that follows its bone: a sphere, or a capsule along its turned up.
            let offset = place(body.position);
            let offset = [offset[0] - rest[bone][0], offset[1] - rest[bone][1], offset[2] - rest[bone][2]];
            let shape = if body.shape == 2 {
                // Its own up, (0, 1, 0) turned by MMD's angles (y, then x,
                // then z: R = Ry Rx Rz), half its height either way, z round.
                let [x, y, z] = body.turn;
                let up = [-z.sin() * y.cos() + z.cos() * x.sin() * y.sin(), z.cos() * x.cos(), z.sin() * y.sin() + z.cos() * x.sin() * y.cos()];
                let h = body.size[1] * UNIT / 2.0;
                let up = [up[0] * h, up[1] * h, -up[2] * h];
                let from = [offset[0] - up[0], offset[1] - up[1], offset[2] - up[2]];
                let tail = [offset[0] + up[0], offset[1] + up[1], offset[2] + up[2]];
                format!(r#"{{"capsule":{{"offset":{},"tail":{},"radius":{radius}}}}}"#, numbers(&from), numbers(&tail))
            } else {
                let r = if body.shape == 1 { body.size.iter().fold(0f32, |a, &s| a.max(s)) * UNIT } else { radius };
                format!(r#"{{"sphere":{{"offset":{},"radius":{r}}}}}"#, numbers(&offset))
            };
            colliders.push(format!(r#"{{"node":{bone},"shape":{shape}}}"#));
        } else {
            swinging[bone] = Some(radius);
        }
    }
    // Chains: from a swinging bone whose parent does not swing, down through
    // the first of its children that swings.
    let mut springs = Vec::new();
    for start in 0..bones {
        if swinging[start].is_none() || (parents[start] >= 0 && swinging[parents[start] as usize].is_some()) {
            continue;
        }
        let mut chain = vec![start];
        let mut at = start;
        while chain.len() < 64 {
            let Some(next) = (0..bones).find(|&c| parents[c] == at as i32 && swinging[c].is_some()) else { break };
            chain.push(next);
            at = next;
        }
        // A joint swings to the next as its tip: the last one to the child it
        // has, where it has one (a VRM 1.0 spring's last joint is only a tip).
        if let Some(child) = (0..bones).find(|&c| parents[c] == at as i32) {
            chain.push(child);
        }
        if chain.len() < 2 {
            continue;
        }
        let joints: Vec<String> = chain
            .iter()
            .map(|&j| format!(r#"{{"node":{j},"hitRadius":{},"stiffness":0.8,"gravityPower":0.15,"gravityDir":[0,-1,0],"dragForce":0.45}}"#, swinging[j].unwrap_or(0.01)))
            .collect();
        let groups = if colliders.is_empty() { String::new() } else { r#","colliderGroups":[0]"#.to_string() };
        springs.push(format!(r#"{{"name":{},"joints":[{}]{groups}}}"#, quoted(&m.bones[start].name), joints.join(",")));
    }
    if springs.is_empty() {
        return String::new();
    }
    let groups = if colliders.is_empty() { String::new() } else { format!(r#","colliderGroups":[{{"colliders":[{}]}}]"#, (0..colliders.len()).map(|i| i.to_string()).collect::<Vec<_>>().join(",")) };
    format!(r#"{{"specVersion":"1.0","colliders":[{}]{groups},"springs":[{}]}}"#, colliders.join(","), springs.join(","))
}

/// The document and its binary as one .glb.
fn glb(json: &str, bin: &[u8]) -> Vec<u8> {
    let mut text = json.as_bytes().to_vec();
    while !text.len().is_multiple_of(4) {
        text.push(b' ');
    }
    let mut data = bin.to_vec();
    while !data.len().is_multiple_of(4) {
        data.push(0);
    }
    let total = 12 + 8 + text.len() + 8 + data.len();
    let mut out = Vec::with_capacity(total);
    out.extend_from_slice(b"glTF");
    out.extend_from_slice(&2u32.to_le_bytes());
    out.extend_from_slice(&(total as u32).to_le_bytes());
    out.extend_from_slice(&(text.len() as u32).to_le_bytes());
    out.extend_from_slice(b"JSON");
    out.extend_from_slice(&text);
    out.extend_from_slice(&(data.len() as u32).to_le_bytes());
    out.extend_from_slice(b"BIN\0");
    out.extend_from_slice(&data);
    out
}

/// A PMX model's mesh, its pictures read from beside it (`folder`); one that
/// cannot be read gives a mesh with no faces and why.
pub fn read_pmx(data: &[u8], folder: &Path) -> Mesh {
    match read(data) {
        Ok(model) => {
            let (json, bin) = as_gltf(&model);
            super::gltf::read_gltf(&glb(&json, &bin), folder)
        }
        Err(why) => Mesh { error: why, ..Mesh::default() },
    }
}

/// The glTF a PMX model becomes, as a .glb (for a check, or to keep).
pub fn pmx_as_glb(data: &[u8]) -> Result<Vec<u8>, String> {
    let model = read(data)?;
    let (json, bin) = as_gltf(&model);
    Ok(glb(&json, &bin))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A PMX 2.0 file written as MMD writes one: UTF-16 names, vertices in
    /// two bytes, textures, materials, morphs and bodies in one, bones in two.
    struct Writer(Vec<u8>);

    impl Writer {
        fn f(&mut self, v: &[f32]) {
            for x in v {
                self.0.extend_from_slice(&x.to_le_bytes());
            }
        }
        fn i(&mut self, v: i32) {
            self.0.extend_from_slice(&v.to_le_bytes());
        }
        fn b(&mut self, v: u8) {
            self.0.push(v);
        }
        fn s(&mut self, v: u16) {
            self.0.extend_from_slice(&v.to_le_bytes());
        }
        fn t(&mut self, text: &str) {
            let units: Vec<u16> = text.encode_utf16().collect();
            self.i(units.len() as i32 * 2);
            for u in units {
                self.s(u);
            }
        }
    }

    /// A small body: a centre, hips, spine, neck, head, a left arm and two
    /// hair bones; a face before the head, a patch on the chest, a point
    /// weighted SDEF; あ and まばたき moving points, 笑い made of half of あ;
    /// the head a body that follows it, the hair two that swing.
    fn model() -> Vec<u8> {
        let mut w = Writer(b"PMX ".to_vec());
        w.f(&[2.0]);
        w.b(8);
        for g in [0, 0, 2, 1, 1, 2, 1, 1] {
            w.b(g);
        }
        for text in ["テスト", "Test", "", ""] {
            w.t(text);
        }
        // Vertices: four on the face (the head's), four on the chest (half spine,
        // half arm), one SDEF.
        let face = [[-1.0, 15.0, -1.0], [1.0, 15.0, -1.0], [1.0, 17.0, -1.0], [-1.0, 17.0, -1.0]];
        let chest = [[-1.0, 11.0, -1.0], [1.0, 11.0, -1.0], [1.0, 13.0, -1.0], [-1.0, 13.0, -1.0]];
        w.i(9);
        for (k, p) in face.iter().chain(chest.iter()).enumerate() {
            w.f(p);
            w.f(&[0.0, 0.0, -1.0, 0.0, 0.0]);
            if k < 4 {
                w.b(0);
                w.s(4);
            } else {
                w.b(1);
                w.s(2);
                w.s(5);
                w.f(&[0.5]);
            }
            w.f(&[1.0]);
        }
        w.f(&[0.0, 14.0, -1.5, 0.0, 0.0, -1.0, 0.5, 0.5]);
        w.b(3);
        w.s(4);
        w.s(3);
        w.f(&[0.7, 0.0, 15.0, 0.0, 0.0, 16.0, 0.0, 0.0, 14.0, 0.0]);
        w.f(&[1.0]);
        // Faces: the face's two triangles, then the chest's and one to the SDEF point.
        let corners: [u16; 15] = [0, 1, 2, 0, 2, 3, 4, 5, 6, 4, 6, 7, 4, 5, 8];
        w.i(corners.len() as i32);
        for c in corners {
            w.s(c);
        }
        w.i(0); // no textures
        w.i(2);
        for (k, (name, count)) in [("顔", 6), ("体", 9)].iter().enumerate() {
            w.t(name);
            w.t("");
            w.f(&[1.0, 0.8, 0.7, 1.0, 0.0, 0.0, 0.0, 5.0, 0.5, 0.5, 0.5]);
            w.b(if k == 0 { 1 } else { 0 });
            w.f(&[0.0, 0.0, 0.0, 1.0, 1.0]);
            w.b(255);
            w.b(255);
            w.b(0);
            w.b(1);
            w.b(0);
            w.t("");
            w.i(*count);
        }
        // Bones.
        let bones: [(&str, [f32; 3], i16); 8] = [
            ("センター", [0.0, 8.0, 0.0], -1),
            ("下半身", [0.0, 10.0, 0.0], 0),
            ("上半身", [0.0, 11.0, 0.0], 0),
            ("首", [0.0, 15.0, 0.0], 2),
            ("頭", [0.0, 16.0, 0.0], 3),
            ("左腕", [2.0, 14.0, 0.0], 2),
            ("髪1", [0.0, 17.0, 1.0], 4),
            ("髪2", [0.0, 15.0, 1.2], 6),
        ];
        w.i(bones.len() as i32);
        for (name, at, parent) in bones {
            w.t(name);
            w.t("");
            w.f(&at);
            w.s(parent as u16);
            w.i(0);
            w.s(0x001a);
            w.f(&[0.0, 1.0, 0.0]);
        }
        // Morphs: あ and まばたき move points; 笑い is half of あ.
        w.i(3);
        for (name, moved) in [("あ", [0u16, 1]), ("まばたき", [2, 3])] {
            w.t(name);
            w.t("");
            w.b(3);
            w.b(1);
            w.i(2);
            for at in moved {
                w.s(at);
                w.f(&[0.0, -0.5, 0.0]);
            }
        }
        w.t("笑い");
        w.t("");
        w.b(3);
        w.b(0);
        w.i(1);
        w.b(0);
        w.f(&[0.5]);
        w.i(0); // no display frames
        // Bodies: the head follows its bone; the hair swings.
        w.i(3);
        for (bone, shape, mode, at) in [(4u16, 0u8, 0u8, [0.0f32, 16.5, 0.0]), (6, 2, 1, [0.0, 16.0, 1.1]), (7, 0, 1, [0.0, 14.5, 1.2])] {
            w.t("");
            w.t("");
            w.s(bone);
            w.b(0);
            w.s(0);
            w.b(shape);
            w.f(&[0.5, 1.0, 0.5]);
            w.f(&at);
            w.f(&[0.0, 0.0, 0.0, 1.0, 0.5, 0.5, 0.0, 0.5]);
            w.b(mode);
        }
        w.i(0); // no joints
        w.0
    }

    /// A PMX read: its faces, both materials, the humanoid by MMD's names,
    /// the expressions by its morphs (a group's too), its two vertex morphs as
    /// shapes, the hair as a spring kept off the head; what is not one said so.
    #[test]
    fn an_mmd_model_reads_as_an_avatar() {
        let mesh = read_pmx(&model(), Path::new("."));
        assert!(mesh.error.is_empty(), "{}", mesh.error);
        assert_eq!((mesh.triangles.len(), mesh.materials.len()), (5, 2));
        let ids: Vec<&str> = mesh.rig.bones.iter().map(|b| b.id.as_str()).collect();
        for id in ["hips", "spine", "neck", "head", "leftUpperArm"] {
            assert!(ids.contains(&id), "{id} in {ids:?}");
        }
        assert_eq!(mesh.rig.shapes.len(), 2);
        let faces: Vec<&str> = mesh.rig.expressions.iter().map(|e| e.name.as_str()).collect();
        assert!(faces.len() >= 3, "{faces:?}");
        // 笑い is half of あ.
        assert!(mesh.rig.expressions.iter().any(|e| e.shapes == vec![(0, 0.5)]), "{:?}", mesh.rig.expressions);
        assert!(!mesh.rig.springs.is_empty() && !mesh.rig.spring_joints.is_empty() && !mesh.rig.colliders.is_empty(), "{:?}", mesh.rig.springs);
        // The face stands before the head and above the chest, as the layer's axes have it (y down).
        let (head, chest) = (mesh.positions[2], mesh.positions[4]);
        assert!(head.y < chest.y, "{head:?} {chest:?}");
        // What is not a PMX, or ends too soon, says so.
        assert_eq!(read_pmx(b"PMY 1234", Path::new(".")).error, "it is not a PMX model");
        let cut = model();
        let why = read_pmx(&cut[..cut.len() / 2], Path::new(".")).error;
        assert!(why == "the file ends too soon" || why == "a count past the end of the file", "{why}");
        assert!(pmx_as_glb(&model()).is_ok_and(|g| g.starts_with(b"glTF")));
    }
}
