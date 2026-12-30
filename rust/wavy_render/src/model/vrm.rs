//! What moves a glTF model (readModelGltf's second half): its animations, a
//! VRM avatar's expressions, humanoid bones, eyes and springs (VRM 0.x and
//! 1.0), and what posing needs kept with the mesh.

use std::collections::HashMap;

use wavy_core::project::{Json, Object};

use super::gltf::{three, value, Builder, Gltf, Q};
use super::math::{v3, Mat4, V3};
use super::{rig, Bone, Channel, Clip, Collider, Expression, LookAt, LookRange, Spring, SpringJoint};

/// An animation channel's keys from its sampler: their times, and their values
/// -- in, value and out each along a cubic spline -- as many numbers a key as
/// `moving`'s path (and its shapes) say. False when they cannot be read, or
/// their times go back.
pub(crate) fn channel_keys(g: &Gltf, sampler: &Object, moving: &mut Channel) -> bool {
    let how = match sampler.get("interpolation") {
        Some(Json::String(s)) => s.to_str().into_owned(),
        _ => "LINEAR".into(),
    };
    moving.interpolation = match how.as_str() {
        "STEP" => 1,
        "CUBICSPLINE" => 2,
        _ => 0,
    };
    let width = match moving.path {
        3 => moving.shape_count.max(0) as usize,
        1 => 4,
        _ => 3,
    };
    let per_key = if moving.interpolation == 2 { 3 } else { 1 };
    let (Some(input), Some(output)) = (g.span(sampler.get("input").int(-1)), g.span(sampler.get("output").int(-1))) else {
        return false;
    };
    if input.components != 1
        || input.count < 1
        || output.components != if moving.path == 3 { 1 } else { width }
        || (output.count * output.components) < input.count * per_key * width
    {
        return false;
    }
    moving.times = (0..input.count).map(|i| value(&input, i, 0)).collect();
    if !moving.times.iter().enumerate().all(|(i, t)| t.is_finite() && (i == 0 || *t >= moving.times[i - 1])) {
        return false;
    }
    moving.values = (0..input.count * per_key * width).map(|j| value(&output, j / output.components, j % output.components)).collect();
    true
}

fn expression_name(preset: &str) -> Option<&'static str> {
    Some(match preset {
        "a" => "A",
        "i" => "I",
        "u" => "U",
        "e" => "E",
        "o" => "O",
        "blink" => "Blink",
        "blink_l" => "Blink Left",
        "blink_r" => "Blink Right",
        "joy" => "Joy",
        "angry" => "Angry",
        "sorrow" => "Sorrow",
        "fun" => "Fun",
        "neutral" => "Neutral",
        "lookup" => "Look Up",
        "lookdown" => "Look Down",
        "lookleft" => "Look Left",
        "lookright" => "Look Right",
        _ => return None,
    })
}

fn new_expression_name(preset: &str) -> Option<&'static str> {
    Some(match preset {
        "aa" => "A",
        "ih" => "I",
        "ou" => "U",
        "ee" => "E",
        "oh" => "O",
        "blink" => "Blink",
        "blinkLeft" => "Blink Left",
        "blinkRight" => "Blink Right",
        "happy" => "Happy",
        "angry" => "Angry",
        "sad" => "Sad",
        "relaxed" => "Relaxed",
        "surprised" => "Surprised",
        "neutral" => "Neutral",
        "lookUp" => "Look Up",
        "lookDown" => "Look Down",
        "lookLeft" => "Look Left",
        "lookRight" => "Look Right",
        _ => return None,
    })
}

/// The faces a model that is no VRM avatar makes by the names rigs give its
/// shapes (compared without case, spaces, dots, dashes or underscores):
/// VRChat's visemes, VRoid's, MMD's, ARKit's, Ready Player Me's, plain ones.
const NAMED_FACES: [(&str, &[&str]); 13] = [
    ("A", &["a", "aa", "vrc.v_aa", "v_aa", "fcl_mth_a", "\u{3042}", "viseme_aa", "mouth_a", "jawOpen", "mouthOpen"]),
    ("I", &["i", "ih", "vrc.v_ih", "v_ih", "fcl_mth_i", "\u{3044}", "viseme_i", "viseme_ih", "mouth_i"]),
    ("U", &["u", "ou", "vrc.v_ou", "v_ou", "fcl_mth_u", "\u{3046}", "viseme_u", "viseme_ou", "mouth_u", "mouthPucker"]),
    ("E", &["e", "ee", "vrc.v_e", "vrc.v_ee", "v_e", "fcl_mth_e", "\u{3048}", "viseme_e", "mouth_e"]),
    ("O", &["o", "oh", "vrc.v_oh", "v_oh", "fcl_mth_o", "\u{304a}", "viseme_o", "viseme_oh", "mouth_o", "mouthFunnel"]),
    ("Blink", &["blink", "vrc.blink", "fcl_eye_close", "\u{307e}\u{3070}\u{305f}\u{304d}", "eyes_closed", "blink_both"]),
    ("Blink Left", &["blink_l", "blink_left", "vrc.blink_left", "fcl_eye_close_l", "\u{30a6}\u{30a3}\u{30f3}\u{30af}", "eyeBlinkLeft", "eyeBlink_L"]),
    ("Blink Right", &["blink_r", "blink_right", "vrc.blink_right", "fcl_eye_close_r", "\u{30a6}\u{30a3}\u{30f3}\u{30af}\u{53f3}", "eyeBlinkRight", "eyeBlink_R"]),
    ("Happy", &["happy", "joy", "fcl_all_joy", "\u{7b11}\u{3044}"]),
    ("Angry", &["angry", "fcl_all_angry", "\u{6012}\u{308a}"]),
    ("Sad", &["sad", "sorrow", "fcl_all_sorrow", "\u{56f0}\u{308b}"]),
    ("Relaxed", &["relaxed", "fun", "fcl_all_fun", "\u{306a}\u{3054}\u{307f}"]),
    ("Surprised", &["surprised", "fcl_all_surprised", "\u{3073}\u{3063}\u{304f}\u{308a}"]),
];

/// In the order a face is worked: the mouth, the eyes, the moods; the file's
/// own after them, as it has them.
const FACE_ORDER: [&str; 21] = [
    "A", "I", "U", "E", "O", "Blink", "Blink Left", "Blink Right", "Joy", "Happy", "Angry", "Sorrow", "Sad", "Fun", "Relaxed",
    "Surprised", "Neutral", "Look Up", "Look Down", "Look Left", "Look Right",
];

/// Three numbers: an array, or VRM 0.x's {x, y, z}; else `or`.
fn vec3_of(value: Option<&Json>, or: V3) -> V3 {
    let a = value.a();
    if a.len() == 3 {
        return three(a, or);
    }
    let o = value.o();
    if o.contains("x") || o.contains("y") || o.contains("z") {
        let f = |k: &str| o.get(k).num(0.0) as f32;
        return v3(f("x"), f("y"), f("z"));
    }
    or
}

impl Builder<'_> {
    pub(crate) fn add_animations(&mut self) {
        let root = self.root;
        for (a, animation) in root.get("animations").a().iter().enumerate() {
            let animation = animation.o();
            let samplers = animation.get("samplers").a();
            let mut clip = Clip { name: animation.get("name").txt().trim().to_string(), ..Clip::default() };
            if clip.name.is_empty() {
                clip.name = format!("Animation {}", a + 1);
            }
            for channel in animation.get("channels").a() {
                let channel = channel.o();
                let target = channel.get("target").o();
                let mut moving = Channel { node: target.get("node").int(-1), ..Channel::default() };
                moving.path = match target.get("path").txt().as_str() {
                    "translation" => 0,
                    "rotation" => 1,
                    "scale" => 2,
                    "weights" => 3,
                    _ => -1,
                };
                if moving.path < 0 || moving.node < 0 || moving.node as usize >= self.nodes.len() {
                    continue;
                }
                if moving.path == 3 {
                    // Weights: one a key for each shape of the node's mesh.
                    let mesh = self.nodes[moving.node as usize].o().get("mesh").int(-1);
                    if mesh < 0 || mesh as usize >= self.meshes.len() || self.shape_count[mesh as usize] <= 0 {
                        continue;
                    }
                    moving.first_shape = self.shape_first[mesh as usize];
                    moving.shape_count = self.shape_count[mesh as usize];
                } else if self.rig.nodes[moving.node as usize].by_matrix {
                    continue;
                }
                let sampler = usize::try_from(channel.get("sampler").int(-1)).ok().and_then(|k| samplers.get(k));
                let Some(sampler) = sampler else { continue };
                if !channel_keys(&self.g, sampler.o(), &mut moving) {
                    continue;
                }
                let (from, to) = (f64::from(moving.times[0]), f64::from(*moving.times.last().unwrap_or(&0.0)));
                let first_one = clip.channels.is_empty();
                clip.first = if first_one { from } else { clip.first.min(from) };
                clip.last = if first_one { to } else { clip.last.max(to) };
                clip.channels.push(moving);
            }
            if !clip.channels.is_empty() {
                self.rig.clips.push(clip);
            }
        }
    }

    fn add_expression(&mut self, name: &str, moved: Vec<(i32, f32)>, binary: bool) {
        if moved.is_empty() {
            return;
        }
        let mut name = name.trim().to_string();
        if name.is_empty() {
            name = format!("Expression {}", self.rig.expressions.len() + 1);
        }
        let lower = name.to_lowercase();
        if self.rig.expressions.iter().any(|e| e.name.to_lowercase() == lower) {
            return;
        }
        self.rig.expressions.push(Expression { name, shapes: moved, binary });
    }

    /// A VRM avatar's expressions -- its mouth's A I U E O, its blinks, its
    /// moods -- each some of its shapes at once. Those that move no shape are
    /// left out.
    pub(crate) fn add_expressions(&mut self) {
        if self.rig.shapes.is_empty() {
            return;
        }
        let shape_of = |b: &Builder, mesh: i32, index: i32| {
            if mesh >= 0 && (mesh as usize) < b.meshes.len() && index >= 0 && index < b.shape_count[mesh as usize] {
                b.shape_first[mesh as usize] + index
            } else {
                -1
            }
        };
        let extensions = self.root.get("extensions").o();
        for group in extensions.get("VRM").o().get("blendShapeMaster").o().get("blendShapeGroups").a() {
            let group = group.o();
            let mut moved = Vec::new();
            for bind in group.get("binds").a() {
                let b = bind.o();
                let shape = shape_of(self, b.get("mesh").int(-1), b.get("index").int(-1));
                let weight = b.get("weight").num(100.0) / 100.0; // VRM 0.x: 0..100
                if shape >= 0 && weight.is_finite() && weight != 0.0 {
                    moved.push((shape, weight as f32));
                }
            }
            let preset = group.get("presetName").txt().to_lowercase();
            let name = expression_name(&preset).map_or_else(|| group.get("name").txt(), str::to_string);
            self.add_expression(&name, moved, group.get("isBinary").flag(false));
        }
        let sets = extensions.get("VRMC_vrm").o().get("expressions").o();
        for set in ["preset", "custom"] {
            for member in sets.get(set).o().members() {
                let key = member.key.to_str().into_owned();
                let expression = member.value.o();
                let mut moved = Vec::new();
                for bind in expression.get("morphTargetBinds").a() {
                    let b = bind.o();
                    let node = b.get("node").int(-1);
                    let mesh = usize::try_from(node).ok().and_then(|n| self.nodes.get(n)).map_or(-1, |n| n.o().get("mesh").int(-1));
                    let shape = shape_of(self, mesh, b.get("index").int(-1));
                    let weight = b.get("weight").num(1.0); // VRM 1.0: 0..1
                    if shape >= 0 && weight.is_finite() && weight != 0.0 {
                        moved.push((shape, weight as f32));
                    }
                }
                let name = if set == "preset" { new_expression_name(&key).map_or_else(|| key.clone(), str::to_string) } else { key };
                self.add_expression(&name, moved, expression.get("isBinary").flag(false));
            }
        }
        if !extensions.contains("VRM") && !extensions.contains("VRMC_vrm") {
            self.add_named_expressions();
        }
        let rank = |e: &Expression| FACE_ORDER.iter().position(|&n| n == e.name).unwrap_or(FACE_ORDER.len());
        self.rig.expressions.sort_by_key(rank);
    }

    /// A model that is no VRM avatar: a face for each its shapes make by the
    /// names rigs give them (NAMED_FACES) -- every shape of that name, on
    /// every mesh, wholly -- so Lip Sync and Auto Blink find its mouth and
    /// eyes; then each shape as an expression of its own name, so every shape
    /// stays a slider as before.
    fn add_named_expressions(&mut self) {
        let key = |name: &str| -> String { name.trim().to_lowercase().chars().filter(|c| !matches!(c, ' ' | '_' | '.' | '-')).collect() };
        let keys: Vec<String> = self.rig.shapes.iter().map(|s| key(&s.name)).collect();
        for (face, names) in NAMED_FACES {
            let wanted: Vec<String> = names.iter().map(|n| key(n)).collect();
            let moved: Vec<(i32, f32)> = keys.iter().enumerate().filter(|(_, k)| wanted.contains(k)).map(|(i, _)| (i as i32, 1.0)).collect();
            self.add_expression(face, moved, false);
        }
        let names: Vec<String> = self.rig.shapes.iter().map(|s| s.name.clone()).collect();
        for (i, name) in names.iter().enumerate() {
            self.add_expression(name, vec![(i as i32, 1.0)], false);
        }
    }

    /// A humanoid's bones: a VRM avatar's (0.x lists them, 1.0 names them),
    /// else a rig's by the names its nodes have. Each kept with how it stands
    /// turned in the file and where, in the order a body is worked.
    pub(crate) fn add_bones(&mut self) {
        let extensions = self.root.get("extensions").o();
        let nodes = self.nodes.len();
        let mut found: HashMap<String, i32> = HashMap::new();
        let mut take = |id: &str, node: i32| {
            if !id.is_empty() && node >= 0 && (node as usize) < nodes {
                found.entry(id.to_string()).or_insert(node);
            }
        };
        for bone in extensions.get("VRM").o().get("humanoid").o().get("humanBones").a() {
            let bone = bone.o();
            let mut id = bone.get("bone").txt();
            // VRM 0.x names the thumb's joints one further out than 1.0 does.
            if id.ends_with("ThumbProximal") {
                id = id.replace("ThumbProximal", "ThumbMetacarpal");
            } else if id.ends_with("ThumbIntermediate") {
                id = id.replace("ThumbIntermediate", "ThumbProximal");
            }
            take(&id, bone.get("node").int(-1));
        }
        for member in extensions.get("VRMC_vrm").o().get("humanoid").o().get("humanBones").o().members() {
            take(&member.key.to_str(), member.value.o().get("node").int(-1));
        }
        if !extensions.contains("VRM") && !extensions.contains("VRMC_vrm") {
            // A rig's own names: Mixamo's, Unreal's, VRoid's, DAZ's...
            let names: Vec<String> = self.nodes.iter().map(|n| n.o().get("name").txt()).collect();
            for (i, id) in super::motion::bone_ids(&names).iter().enumerate() {
                take(id, i as i32);
            }
        }
        let mut bones: Vec<Bone> = found
            .into_iter()
            .filter(|&(_, node)| (node as usize) < self.rest_world.len())
            .map(|(id, node)| {
                let w = self.rest_world[node as usize];
                Bone { name: rig::human_bone_name(&id), id, node, rest: rig::world_turn(&w), at: self.in_our_axes(w.map(V3::ZERO)) }
            })
            .collect();
        bones.sort_by(|a, b| rig::human_bone_rank(&a.id).cmp(&rig::human_bone_rank(&b.id)).then_with(|| a.id.cmp(&b.id)));
        self.rig.bones = bones;
    }

    /// Where a VRM avatar's eyes look from and how far they turn (VRM 1.0's
    /// lookAt, 0.x's firstPerson); a rig's eye bones as a VRM avatar's look by
    /// default, from between them.
    pub(crate) fn add_look_at(&mut self) {
        let bone_of = |id: &str| self.rig.bones.iter().position(|b| b.id == id).map_or(-1, |k| k as i32);
        let expression_of = |name: &str| self.rig.expressions.iter().position(|e| e.name == name).map_or(-1, |k| k as i32);
        let mut look = LookAt {
            left_eye: bone_of("leftEye"),
            right_eye: bone_of("rightEye"),
            look_left: expression_of("Look Left"),
            look_right: expression_of("Look Right"),
            look_up: expression_of("Look Up"),
            look_down: expression_of("Look Down"),
            ..LookAt::default()
        };
        let head = bone_of("head");
        let mut look_from = if head >= 0 { self.rig.bones[head as usize].node } else { -1 };
        let extensions = self.root.get("extensions").o();
        let newer = extensions.get("VRMC_vrm").o().get("lookAt").o();
        let older = extensions.get("VRM").o().get("firstPerson").o();
        let told = !newer.is_empty() || !older.is_empty();
        let mut placed = false;
        let mut offset = v3(0.0, 0.06, 0.0);
        if !newer.is_empty() {
            look.by_expressions = newer.get("type").txt() == "expression";
            let given = newer.get("offsetFromHeadBone").a();
            if given.len() == 3 {
                offset = three(given, offset);
                placed = true;
            }
            let full = if look.by_expressions { 1.0 } else { 10.0 };
            let range = |key: &str| {
                let o = newer.get(key).o();
                LookRange { input: o.get("inputMaxValue").num(90.0) as f32, output: o.get("outputScale").num(full) as f32, curve: Vec::new() }
            };
            look.inward = range("rangeMapHorizontalInner");
            look.outward = range("rangeMapHorizontalOuter");
            look.downward = range("rangeMapVerticalDown");
            look.upward = range("rangeMapVerticalUp");
        } else if !older.is_empty() {
            look.by_expressions = older.get("lookAtTypeName").txt().eq_ignore_ascii_case("BlendShape");
            let first_person = older.get("firstPersonBone").int(-1);
            if first_person >= 0 && (first_person as usize) < self.nodes.len() {
                look_from = first_person;
            }
            let given = older.get("firstPersonBoneOffset").o();
            if given.contains("x") || given.contains("y") || given.contains("z") {
                // In Unity's axes: z the other way.
                let f = |k: &str| given.get(k).num(0.0) as f32;
                offset = v3(f("x"), f("y"), -f("z"));
                placed = true;
            }
            let full = if look.by_expressions { 1.0 } else { 10.0 };
            let range = |key: &str| {
                let o = older.get(key).o();
                let mut curve: Vec<f32> = o.get("curve").a().iter().map(|v| v.num(0.0) as f32).collect();
                if curve.len() < 8 || curve.len() % 4 != 0 {
                    curve.clear();
                }
                LookRange { input: o.get("xRange").num(90.0) as f32, output: o.get("yRange").num(full) as f32, curve }
            };
            look.inward = range("lookAtHorizontalInner");
            look.outward = range("lookAtHorizontalOuter");
            look.downward = range("lookAtVerticalDown");
            look.upward = range("lookAtVerticalUp");
        }
        let can_turn = if look.by_expressions {
            look.look_left >= 0 || look.look_right >= 0 || look.look_up >= 0 || look.look_down >= 0
        } else {
            look.left_eye >= 0 || look.right_eye >= 0
        };
        if can_turn && look_from >= 0 && (look_from as usize) < self.rest_world.len() {
            // A rig's: from between its eyes.
            if !placed && !told && look.left_eye >= 0 && look.right_eye >= 0 {
                let from = self.rest_world[look_from as usize];
                let left = self.rig.bones[look.left_eye as usize].node as usize;
                let right = self.rig.bones[look.right_eye as usize].node as usize;
                if from.determinant() != 0.0 && left < self.rest_world.len() && right < self.rest_world.len() {
                    let middle = (self.rest_world[left].map(V3::ZERO) + self.rest_world[right].map(V3::ZERO)) / 2.0;
                    offset = from.inverted().map(middle);
                }
            }
            look.from = look_from;
            look.offset = offset;
            look.rest = rig::world_turn(&self.rest_world[look_from as usize]);
            self.rig.look_at = look;
        }
    }

    fn valid_node(&self, node: i32) -> bool {
        node >= 0 && (node as usize) < self.nodes.len() && (node as usize) < self.rest_world.len()
    }

    fn place_of(&self, node: i32) -> V3 {
        self.rest_world[node as usize].map(V3::ZERO)
    }

    #[allow(clippy::too_many_arguments)]
    fn add_joint(&mut self, taken: &mut [bool], node: i32, spring: i32, tip: V3, stiffness: f64, gravity: f64, gravity_dir: V3, drag: f64, hit: f64) {
        if !self.valid_node(node) || taken[node as usize] || self.rig.nodes[node as usize].by_matrix {
            return;
        }
        let length = (tip - self.place_of(node)).length();
        let world = self.rest_world[node as usize];
        if !(length > 1e-6) || !length.is_finite() || world.determinant() == 0.0 {
            return;
        }
        let way = gravity_dir.length();
        let joint = SpringJoint {
            node,
            spring,
            tail_at: world.inverted().map(tip),
            length,
            stiffness: if stiffness.is_finite() { stiffness.max(0.0) as f32 } else { 1.0 },
            gravity: if gravity.is_finite() { gravity.max(0.0) as f32 } else { 0.0 },
            gravity_dir: if way > 1e-6 && way.is_finite() { gravity_dir / way } else { v3(0.0, -1.0, 0.0) },
            drag: if drag.is_finite() { drag.clamp(0.0, 1.0) as f32 } else { 0.4 },
            hit_radius: if hit.is_finite() { hit.max(0.0) as f32 } else { 0.0 },
            ..SpringJoint::default()
        };
        taken[node as usize] = true;
        let at = self.rig.spring_joints.len() as i32;
        self.rig.springs[spring as usize].joints.push(at);
        self.rig.spring_joints.push(joint);
    }

    /// A VRM avatar's springs: VRM 1.0's, each its joints in a chain, the next
    /// one its tip; VRM 0.x's bone groups, each every node under the bones it
    /// names, a node's first child its tip (a chain's end: 7 cm on, the way it
    /// heads). The colliders they keep off, spheres and capsules on the body.
    pub(crate) fn add_springs(&mut self) {
        let extensions = self.root.get("extensions").o();
        let spring_bone = extensions.get("VRMC_springBone").o();
        let secondary = extensions.get("VRM").o().get("secondaryAnimation").o();
        let mut taken = vec![false; self.nodes.len()];
        let add_collider = |into: &mut Vec<i32>, collider: i32| {
            if collider >= 0 && !into.contains(&collider) {
                into.push(collider);
            }
        };
        // VRM 1.0.
        let new_colliders = spring_bone.get("colliders").a();
        let mut collider_at = vec![-1; new_colliders.len()];
        for (k, collider) in new_colliders.iter().enumerate() {
            let collider = collider.o();
            let node = collider.get("node").int(-1);
            let shape = collider.get("shape").o();
            let capsule = shape.contains("capsule");
            let form = shape.get(if capsule { "capsule" } else { "sphere" }).o();
            if !self.valid_node(node) || form.is_empty() {
                continue;
            }
            let offset = vec3_of(form.get("offset"), V3::ZERO);
            collider_at[k] = self.rig.colliders.len() as i32;
            self.rig.colliders.push(Collider {
                node,
                offset,
                tail: vec3_of(form.get("tail"), offset),
                radius: form.get("radius").num(0.0).max(0.0) as f32,
                capsule,
            });
        }
        let new_groups = spring_bone.get("colliderGroups").a();
        for spring in spring_bone.get("springs").a() {
            let spring = spring.o();
            let joints = spring.get("joints").a();
            if joints.len() < 2 {
                continue;
            }
            let mut made = Spring { name: spring.get("name").txt(), ..Spring::default() };
            for group in spring.get("colliderGroups").a() {
                let Some(group) = usize::try_from(group.int(-1)).ok().and_then(|g| new_groups.get(g)) else { continue };
                for listed in group.o().get("colliders").a() {
                    if let Some(&k) = usize::try_from(listed.int(-1)).ok().and_then(|k| collider_at.get(k)) {
                        add_collider(&mut made.colliders, k);
                    }
                }
            }
            let index = self.rig.springs.len() as i32;
            self.rig.springs.push(made);
            for j in 0..joints.len() - 1 {
                let joint = joints[j].o();
                let tip = joints[j + 1].o().get("node").int(-1);
                if !self.valid_node(tip) {
                    continue;
                }
                let tip = self.place_of(tip);
                self.add_joint(
                    &mut taken,
                    joint.get("node").int(-1),
                    index,
                    tip,
                    joint.get("stiffness").num(1.0),
                    joint.get("gravityPower").num(0.0),
                    vec3_of(joint.get("gravityDir"), v3(0.0, -1.0, 0.0)),
                    joint.get("dragForce").num(0.5),
                    joint.get("hitRadius").num(0.0),
                );
            }
        }
        // VRM 0.x: its offsets and directions in Unity's axes, z the other way.
        let from_unity = |v: V3| v3(v.x, v.y, -v.z);
        let old_groups = secondary.get("colliderGroups").a();
        let mut group_colliders = vec![Vec::new(); old_groups.len()];
        for (g, group) in old_groups.iter().enumerate() {
            let group = group.o();
            let node = group.get("node").int(-1);
            if !self.valid_node(node) {
                continue;
            }
            for listed in group.get("colliders").a() {
                let collider = listed.o();
                let offset = from_unity(vec3_of(collider.get("offset"), V3::ZERO));
                group_colliders[g].push(self.rig.colliders.len() as i32);
                self.rig.colliders.push(Collider {
                    node,
                    offset,
                    tail: offset,
                    radius: collider.get("radius").num(0.0).max(0.0) as f32,
                    capsule: false,
                });
            }
        }
        for group in secondary.get("boneGroups").a() {
            let group = group.o();
            let mut made = Spring { name: group.get("comment").txt(), ..Spring::default() };
            for listed in group.get("colliderGroups").a() {
                if let Some(colliders) = usize::try_from(listed.int(-1)).ok().and_then(|g| group_colliders.get(g)) {
                    for &collider in colliders {
                        add_collider(&mut made.colliders, collider);
                    }
                }
            }
            let index = self.rig.springs.len() as i32;
            self.rig.springs.push(made);
            // "stiffiness": as VRM 0.x spells it.
            let stiffness = group.get("stiffiness").num(group.get("stiffness").num(1.0));
            let gravity = group.get("gravityPower").num(0.0);
            let drag = group.get("dragForce").num(0.4);
            let hit = group.get("hitRadius").num(0.02);
            let gravity_dir = from_unity(vec3_of(group.get("gravityDir"), v3(0.0, -1.0, 0.0)));
            // Every node under each bone it names, the bone too, parents first.
            let mut pending: Vec<i32> = group.get("bones").a().iter().map(|b| b.int(-1)).collect();
            let mut seen = vec![false; self.nodes.len()];
            let mut k = 0;
            while k < pending.len() {
                let node = pending[k];
                k += 1;
                if !self.valid_node(node) || seen[node as usize] {
                    continue;
                }
                seen[node as usize] = true;
                let below = self.nodes[node as usize].o().get("children").a();
                let first = below.first().map_or(-1, |c| c.int(-1));
                let tip = if self.valid_node(first) {
                    self.place_of(first)
                } else {
                    let parent = self.rig.nodes[node as usize].parent;
                    let from = if self.valid_node(parent) { self.place_of(parent) } else { V3::ZERO };
                    let heading = self.place_of(node) - from;
                    if !(heading.length() > 1e-6) {
                        continue;
                    }
                    self.place_of(node) + heading.normalized() * 0.07
                };
                self.add_joint(&mut taken, node, index, tip, stiffness, gravity, gravity_dir, drag, hit);
                pending.extend(below.iter().map(|c| c.int(-1)));
            }
        }
        if self.rig.spring_joints.is_empty() {
            self.rig.springs.clear();
            self.rig.colliders.clear();
            return;
        }
        let rig = &mut self.rig;
        rig.spring_of = vec![-1; rig.nodes.len()];
        for (j, joint) in rig.spring_joints.iter().enumerate() {
            rig.spring_of[joint.node as usize] = j as i32;
        }
        // What every step works: the joints, the colliders' nodes, and every
        // node above them.
        rig.spring_needs = vec![false; rig.nodes.len()];
        let wanted: Vec<i32> = rig.spring_joints.iter().map(|j| j.node).chain(rig.colliders.iter().map(|c| c.node)).collect();
        for mut node in wanted {
            while node >= 0 && (node as usize) < rig.spring_needs.len() && !rig.spring_needs[node as usize] {
                rig.spring_needs[node as usize] = true;
                node = rig.nodes[node as usize].parent;
            }
        }
        // How far along its spring each joint is, for the wind: a gust reaches
        // a tip a little later, and moves it most.
        let mut deepest = vec![0; rig.springs.len()];
        for &i in &rig.order {
            let Some(&j) = rig.spring_of.get(i as usize).filter(|&&j| j >= 0) else { continue };
            let parent = rig.nodes[i as usize].parent;
            let above = if parent >= 0 { rig.spring_of[parent as usize] } else { -1 };
            let spring = rig.spring_joints[j as usize].spring;
            let place = if above >= 0 && rig.spring_joints[above as usize].spring == spring {
                rig.spring_joints[above as usize].place + 1
            } else {
                0
            };
            rig.spring_joints[j as usize].place = place;
            deepest[spring as usize] = deepest[spring as usize].max(place);
        }
        for joint in &mut rig.spring_joints {
            let most = deepest[joint.spring as usize];
            joint.along = if most > 0 { joint.place as f32 / most as f32 } else { 1.0 };
        }
    }

    /// Keeps the rig with a mesh that moves: each normal turned by a point it
    /// is used at, the outline's directions by their own, kept in that point's
    /// own space.
    pub(crate) fn keep_rig(&mut self) {
        let r = &self.rig;
        if r.clips.is_empty() && r.shapes.is_empty() && r.bones.is_empty() && r.spring_joints.is_empty()
            || r.local.len() != self.m.positions.len()
        {
            return;
        }
        let rest_of = |point: usize| {
            let (hang, weight) = (self.rig.hangs[point], self.rig.weights[point]);
            let mut blend: Option<Mat4> = None;
            for k in 0..4 {
                if weight[k] == 0.0 {
                    continue;
                }
                let of = if hang[k] >= 0 { self.slot_rest[hang[k] as usize] } else { Mat4::IDENTITY };
                let part = of.times(weight[k]);
                blend = Some(blend.map_or(part, |b| b.plus(&part)));
            }
            blend.unwrap_or(Mat4::IDENTITY)
        };
        // Normals were turned by the inverse of their point's turn, transposed;
        // its transpose turns them back. Made one long again, as the file's are.
        let into_own = |point: usize, v: V3| {
            let l = rest_of(point).m;
            let a = self.in_our_axes(v);
            let own = v3(
                l[0][0] * a.x + l[1][0] * a.y + l[2][0] * a.z,
                l[0][1] * a.x + l[1][1] * a.y + l[2][1] * a.z,
                l[0][2] * a.x + l[1][2] * a.y + l[2][2] * a.z,
            );
            let length = own.length();
            if length > 0.0 && length.is_finite() {
                own / length
            } else {
                own
            }
        };
        let mut owner = vec![-1; self.m.normals.len()];
        for t in &self.m.triangles {
            for corner in &t.corners {
                if corner.normal >= 0 && owner[corner.normal as usize] < 0 {
                    owner[corner.normal as usize] = corner.position;
                }
            }
        }
        let local_normals: Vec<V3> = owner
            .iter()
            .zip(&self.m.normals)
            .map(|(&o, &n)| if o >= 0 { into_own(o as usize, n) } else { V3::ZERO })
            .collect();
        let local_rounded: Vec<V3> = self.m.rounded.iter().enumerate().map(|(i, &n)| into_own(i, n)).collect();
        self.rig.normal_owner = owner;
        self.rig.local_normals = local_normals;
        self.rig.local_rounded = local_rounded;
        self.m.rig = std::mem::take(&mut self.rig);
    }
}
