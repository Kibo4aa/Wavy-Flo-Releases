//! What a model layer's Motion plays: a VRM Animation (.vrma), a motion
//! capture (.bvh), an MMD dance (.vmd) or pose (.vpd) -- a humanoid moving,
//! read once and kept -- retargeted to the avatar's bones as three-vrm does it.
//! (An MMD camera motion is wavy_core::mmdcamera's.)

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex, PoisonError, Weak};
use std::time::SystemTime;

use wavy_core::project::Layer;

use super::gltf::{self, Gltf, Q};
use super::math::{v3, Mat4, Quat, V3};
use super::obj::number_prefix;
use super::rig::{self as tree, human_bone_id, human_bone_parent, human_bone_rank};
use super::{model_mesh, pose, text_setting, vrm, Channel, Clip, Mesh, Node, Rig};

/// One of a motion's humanoid bones.
#[derive(Clone, Debug, Default)]
pub struct MotionBone {
    /// As VRM 1.0 names it: "hips", "leftUpperArm"...
    pub id: String,
    pub node: i32,
    /// Its humanoid parent's turn as it stands, and its own turn as it stands
    /// undone.
    pub before: Quat,
    pub after: Quat,
}

#[derive(Clone, Debug, Default)]
pub struct MotionExpression {
    /// A preset's, as VRM 1.0 names it ("aa", "blink", "happy"...), or a
    /// custom one's.
    pub name: String,
    /// The node whose place's x is its weight.
    pub node: i32,
    pub custom: bool,
}

/// A humanoid moving (ModelMotion): made for any avatar to play.
#[derive(Clone, Debug)]
pub struct Motion {
    /// Why it cannot be played; empty when it can.
    pub error: String,
    /// Its nodes as the file has them, and its animation (clips[0]).
    pub rig: Rig,
    pub bones: Vec<MotionBone>,
    /// Its hips' node; -1: none.
    pub hips: i32,
    /// Where they hang from, as it stands.
    pub hips_parent: Mat4,
    /// How high they stand, in its own units.
    pub hips_height: f32,
    pub expressions: Vec<MotionExpression>,
    /// The files its buffers were read from, whole paths.
    pub files: Vec<String>,
}

impl Default for Motion {
    fn default() -> Motion {
        Motion {
            error: String::new(),
            rig: Rig::default(),
            bones: Vec::new(),
            hips: -1,
            hips_parent: Mat4::IDENTITY,
            hips_height: 0.0,
            expressions: Vec::new(),
            files: Vec::new(),
        }
    }
}

fn failed(why: &str) -> Motion {
    Motion { error: why.to_string(), ..Motion::default() }
}

/// The file suffixes a Motion is read from.
pub const SUFFIXES: [&str; 5] = ["vrma", "bvh", "vmd", "vpd", "fbx"];

// ---- VRM Animation (.vrma) ------------------------------------------------------

/// A VRM Animation's bytes (.vrma, a .glb; or glTF text).
pub fn read_vrma(data: &[u8], folder: &Path) -> Motion {
    let (json, binary) = gltf::gltf_json(data);
    let Some(root) = gltf::root_object(json) else { return failed("it is not a glTF file that can be read") };
    if !root.get("asset").o().get("version").txt().starts_with('2') {
        return failed("only glTF 2.0 files are read");
    }
    let vrma = root.get("extensions").o().get("VRMC_vrm_animation").o();
    if vrma.is_empty() {
        return failed("it is not a VRM Animation (.vrma)");
    }
    let mut m = Motion::default();
    let g = Gltf::new(&root, binary, folder, &mut m.files);
    let nodes = root.get("nodes").a();
    gltf::rig_nodes(nodes, &mut m.rig);
    let rest = tree::worlds(&m.rig, None, 0.0, None);
    // Its humanoid's bones, each with how it stands turned, and how its
    // humanoid parent does -- the nearest above it the file has, the hips'
    // parent for the hips -- as three-vrm reads them.
    let mut bone_nodes: Vec<(String, usize)> = Vec::new();
    for member in vrma.get("humanoid").o().get("humanBones").o().members() {
        let node = Some(&member.value).o().get("node").int(-1);
        if node >= 0 && (node as usize) < nodes.len() && (node as usize) < rest.len() {
            bone_nodes.push((member.key.to_str().into_owned(), node as usize));
        }
    }
    let node_of = |id: &str| bone_nodes.iter().find(|(b, _)| b == id).map(|&(_, n)| n);
    if let Some(hips) = node_of("hips") {
        m.hips = hips as i32;
        let above = m.rig.nodes[hips].parent;
        if above >= 0 && (above as usize) < rest.len() {
            m.hips_parent = rest[above as usize];
        }
        m.hips_height = rest[hips].map(V3::ZERO).y;
    }
    for (id, node) in &bone_nodes {
        let mut parent = human_bone_parent(id);
        while !parent.is_empty() && node_of(parent).is_none() {
            parent = human_bone_parent(parent);
        }
        let before = match node_of(parent).filter(|_| !parent.is_empty()) {
            Some(p) => tree::world_turn(&rest[p]),
            None => tree::world_turn(&m.hips_parent),
        };
        let after = tree::world_turn(&rest[*node]).conjugated();
        m.bones.push(MotionBone { id: id.clone(), node: *node as i32, before, after });
    }
    m.bones.sort_by(|x, y| human_bone_rank(&x.id).cmp(&human_bone_rank(&y.id)).then_with(|| x.id.cmp(&y.id)));
    // Its expressions: each a node, its place's x the weight.
    let sets = vrma.get("expressions").o();
    for set in ["preset", "custom"] {
        for member in sets.get(set).o().members() {
            let node = Some(&member.value).o().get("node").int(-1);
            if node < 0 || node as usize >= nodes.len() {
                continue;
            }
            m.expressions.push(MotionExpression { name: member.key.to_str().into_owned(), node, custom: set == "custom" });
        }
    }
    // Its animation: the first that moves anything; turns and places alone.
    for (a, animation) in root.get("animations").a().iter().enumerate() {
        if !m.rig.clips.is_empty() {
            break;
        }
        let animation = Some(animation).o();
        let samplers = animation.get("samplers").a();
        let mut clip = Clip { name: animation.get("name").txt().trim().to_string(), ..Clip::default() };
        if clip.name.is_empty() {
            clip.name = format!("Animation {}", a + 1);
        }
        for value in animation.get("channels").a() {
            let channel = Some(value).o();
            let target = channel.get("target").o();
            let path = match target.get("path").txt().as_str() {
                "translation" => 0,
                "rotation" => 1,
                _ => -1,
            };
            let mut moving = Channel { node: target.get("node").int(-1), path, ..Channel::default() };
            let sampler = channel.get("sampler").int(-1);
            if moving.path < 0
                || moving.node < 0
                || moving.node as usize >= nodes.len()
                || m.rig.nodes[moving.node as usize].by_matrix
                || sampler < 0
                || sampler as usize >= samplers.len()
                || !vrm::channel_keys(&g, Some(&samplers[sampler as usize]).o(), &mut moving)
            {
                continue;
            }
            let (first, last) = (f64::from(moving.times[0]), f64::from(moving.times[moving.times.len() - 1]));
            let first_one = clip.channels.is_empty();
            clip.first = if first_one { first } else { clip.first.min(first) };
            clip.last = if first_one { last } else { clip.last.max(last) };
            clip.channels.push(moving);
        }
        if !clip.channels.is_empty() {
            m.rig.clips.push(clip);
        }
    }
    if m.rig.clips.is_empty() {
        m.error = "it has no animation".into();
    } else if m.bones.is_empty() && m.expressions.is_empty() {
        m.error = "it moves no humanoid bones and no expressions".into();
    }
    m
}

/// An FBX file's first take as a motion (a Mixamo animation, with its
/// character or without): made over into a VRM Animation, its bones known by
/// their names (bone_id).
pub fn read_fbx_motion(data: &[u8], folder: &Path) -> Motion {
    match super::fbx::as_vrma(data, folder, &bone_ids) {
        Ok(vrma) => read_vrma(&vrma, folder),
        Err(why) => failed(&why),
    }
}

// ---- Shared by captures and dances ----------------------------------------------

/// The bones in the order a body is worked, each a node of its own; for each,
/// the one it hangs from among them (-1: none).
fn lay_bones(m: &mut Motion, ids: &[String]) -> Vec<i32> {
    let mut above = Vec::with_capacity(ids.len());
    for (b, id) in ids.iter().enumerate() {
        m.rig.nodes.push(Node::default());
        m.rig.order.push(b as i32);
        m.bones.push(MotionBone { id: id.clone(), node: b as i32, ..MotionBone::default() });
        let mut parent = human_bone_parent(id);
        while !parent.is_empty() && !ids.iter().any(|i| i == parent) {
            parent = human_bone_parent(parent);
        }
        above.push(ids.iter().position(|i| i == parent).map_or(-1, |p| p as i32));
    }
    m.hips = ids.iter().position(|i| i == "hips").map_or(-1, |p| p as i32);
    above
}

/// Each bone's turn this moment, as its humanoid parent's is, put in its keys
/// (the way round nearest the key before).
fn key_turns(turns: &mut [Channel], normal: &[Quat], above: &[i32], seconds: f32) {
    for (b, channel) in turns.iter_mut().enumerate() {
        let mut local = match usize::try_from(above[b]) {
            Ok(a) => normal[a].conjugated() * normal[b],
            Err(_) => normal[b],
        }
        .normalized();
        let n = channel.values.len();
        if n >= 4 {
            let before = Quat::new(channel.values[n - 1], channel.values[n - 4], channel.values[n - 3], channel.values[n - 2]);
            if local.dot(before) < 0.0 {
                local = -local;
            }
        }
        channel.times.push(seconds);
        channel.values.extend([local.x, local.y, local.z, local.w]);
    }
}

fn turn_channels(count: usize, frames: usize) -> Vec<Channel> {
    (0..count)
        .map(|b| Channel {
            node: b as i32,
            path: 1,
            times: Vec::with_capacity(frames),
            values: Vec::with_capacity(frames * 4),
            ..Channel::default()
        })
        .collect()
}

/// QQuaternion::fromAxes.
fn from_axes(x: V3, y: V3, z: V3) -> Quat {
    Quat::from_rotation([[x.x, y.x, z.x], [x.y, y.y, z.y], [x.z, y.z, z.z]])
}

// ---- Motion capture (.bvh) ------------------------------------------------------

/// A rig's joint names as humanoid bones' ids, each as bone_id reads it --
/// save that on a side with a knee, its "leg" is the upper leg: Cats' and
/// VRChat's names (leg, knee, ankle), not Mixamo's (UpLeg, Leg, Foot), whose
/// Leg is the lower.
pub(crate) fn bone_ids(names: &[String]) -> Vec<String> {
    let mut ids: Vec<String> = names.iter().map(|n| bone_id(n)).collect();
    let plain = |name: &str| -> String {
        let bare = name.rsplit(':').next().unwrap_or(name);
        bare.to_lowercase().chars().filter(|c| c.is_alphanumeric()).collect()
    };
    for side in ["left", "right"] {
        let (lower, upper) = (format!("{side}LowerLeg"), format!("{side}UpperLeg"));
        let kneed = names.iter().zip(&ids).any(|(n, id)| *id == lower && plain(n).contains("knee"));
        if !kneed || ids.contains(&upper) {
            continue;
        }
        for (n, id) in names.iter().zip(ids.iter_mut()) {
            let p = plain(n);
            if *id == lower && p.ends_with("leg") && !p.contains("low") {
                *id = upper.clone();
            }
        }
    }
    ids
}

/// A rig's joint name as a humanoid bone's id: as human_bone_id reads names
/// (Mixamo's, VRM's own), or as other rigs name theirs -- DAZ's ("lShldr",
/// "abdomen"), Biped's ("Bip01 L Thigh"), VRoid's ("J_Bip_L_UpperArm"),
/// Unreal's ("pelvis", "spine_02", "upperarm_l", "ball_r", "index_01_l"),
/// "LeftCollar", "LeftToe"...; empty for any other ("LowerBack", "LHipJoint",
/// "Neck1"), whose turns the bone under it carries.
pub(crate) fn bone_id(name: &str) -> String {
    if let Some(known) = human_bone_id(name) {
        return known.to_string();
    }
    let mut bare = name.trim();
    if bare.contains(':') {
        bare = bare.rsplit(':').next().unwrap_or("");
    }
    // Its words: apart at anything but letters and digits, and where a capital
    // starts one ("lShldr": l, Shldr; "LHipJoint": L, Hip, Joint).
    let chars: Vec<char> = bare.chars().collect();
    let mut words: Vec<String> = Vec::new();
    let mut word = String::new();
    for (i, &ch) in chars.iter().enumerate() {
        if !ch.is_alphanumeric() {
            if !word.is_empty() {
                words.push(word.to_lowercase());
            }
            word.clear();
            continue;
        }
        if ch.is_uppercase()
            && word.chars().last().is_some_and(|last| {
                last.is_lowercase() || (last.is_uppercase() && chars.get(i + 1).is_some_and(|c| c.is_lowercase()))
            })
        {
            words.push(word.to_lowercase());
            word.clear();
        }
        word.push(ch);
    }
    if !word.is_empty() {
        words.push(word.to_lowercase());
    }
    let mut side = 0; // 1 its left, 2 its right
    let mut core = String::new();
    for each in &words {
        match each.as_str() {
            "l" | "left" => side = 1,
            "r" | "right" => side = 2,
            "c" | "center" | "j" | "bip" | "bip01" | "bip001" | "def" | "jnt" => {}
            _ => core.push_str(each),
        }
    }
    if side == 0 {
        return match core.as_str() {
            "hips" | "hip" | "pelvis" => "hips",
            "spine" | "abdomen" | "spine01" => "spine",
            "chest" | "abdomen2" | "spine02" => "chest",
            "upperchest" | "chest2" | "spine03" => "upperChest",
            "neck" | "neck01" => "neck",
            "head" => "head",
            "jaw" => "jaw",
            _ => "",
        }
        .to_string();
    }
    let prefix = if side == 1 { "left" } else { "right" };
    let part = match core.as_str() {
        "shoulder" | "clavicle" | "collar" => "Shoulder",
        "upperarm" | "arm" | "shldr" | "uparm" => "UpperArm",
        "lowerarm" | "forearm" | "elbow" => "LowerArm",
        "hand" | "wrist" => "Hand",
        "upperleg" | "upleg" | "thigh" | "hip" => "UpperLeg",
        "lowerleg" | "leg" | "shin" | "calf" | "knee" => "LowerLeg",
        "foot" | "ankle" => "Foot",
        "toe" | "toes" | "toebase" | "toe0" | "ball" => "Toes",
        "eye" => "Eye",
        _ => "",
    };
    if !part.is_empty() {
        return format!("{prefix}{part}");
    }
    // A finger's joint, 1 to 3 out from the hand: "LeftHandIndex1", "lIndex2".
    let mut finger: &str = &core;
    if let Some(rest) = finger.strip_prefix("hand") {
        finger = rest;
    } else if let Some(rest) = finger.strip_prefix("finger") {
        finger = rest;
    }
    let joint = finger.chars().last().and_then(|c| c.to_digit(10)).unwrap_or(0) as usize;
    if !(1..=3).contains(&joint) {
        return String::new();
    }
    // Unreal's "index_01": the joint's number written with a nought.
    finger = finger[..finger.len() - 1].trim_end_matches('0');
    let which = match finger {
        "thumb" => "Thumb",
        "index" => "Index",
        "middle" => "Middle",
        "ring" => "Ring",
        "pinky" | "little" => "Little",
        _ => return String::new(),
    };
    let joints = if which == "Thumb" { ["Metacarpal", "Proximal", "Distal"] } else { ["Proximal", "Intermediate", "Distal"] };
    format!("{prefix}{which}{}", joints[joint - 1])
}

/// A motion capture's joint as its file has it.
#[derive(Default)]
struct BvhJoint {
    name: String,
    parent: i32,
    offset: V3,
    /// As the file lists them: 0 to 2 its place's x, y, z; 3 to 5 its turns
    /// about x, y, z.
    channels: Vec<usize>,
    /// Where its numbers start among a frame's.
    first: usize,
    /// Its End Sites.
    ends: Vec<V3>,
}

/// A .bvh file's words one by one, '{' and '}' each one of its own.
#[derive(Clone, Copy)]
struct Words<'a> {
    text: &'a [u8],
    at: usize,
}

impl<'a> Words<'a> {
    fn blank(c: u8) -> bool {
        matches!(c, b' ' | b'\t' | b'\r' | b'\n')
    }

    /// The next word (empty past the last), and whether a line ends before it.
    fn next_word(&mut self) -> (&'a [u8], bool) {
        let mut crossed = false;
        while self.text.get(self.at).is_some_and(|&c| Self::blank(c)) {
            crossed = crossed || self.text[self.at] == b'\n';
            self.at += 1;
        }
        let from = self.at;
        if matches!(self.text.get(self.at), Some(b'{' | b'}')) {
            self.at += 1;
            return (&self.text[from..self.at], crossed);
        }
        while self.text.get(self.at).is_some_and(|&c| !Self::blank(c) && c != b'{' && c != b'}') {
            self.at += 1;
        }
        (&self.text[from..self.at], crossed)
    }

    fn word(&mut self) -> &'a [u8] {
        self.next_word().0
    }
}

fn number_of<T: std::str::FromStr>(word: &[u8]) -> Option<T> {
    std::str::from_utf8(word).ok()?.trim().parse().ok()
}

fn bvh_number(word: &[u8]) -> Option<f32> {
    number_of::<f64>(word).map(|v| v as f32).filter(|v| v.is_finite())
}

/// A motion capture (.bvh): a body's joints and their turns frame by frame, as
/// a mocap suit or a pose tracker records them, as a humanoid's motion. Its
/// joints are known by their names; each bone's turn is taken from the pose the
/// file rests in, faced the avatar's way first -- whichever way it faces and
/// stands up, as its hips, head and two sides say -- and a limb resting away
/// from a T-pose turned to it. Its hips move from where they start.
pub fn read_bvh(text: &[u8]) -> Motion {
    let mut words = Words { text, at: 0 };
    if words.word() != b"HIERARCHY" {
        return failed("it is not a motion capture (.bvh)");
    }
    // Its joints, parents before children.
    let mut joints: Vec<BvhJoint> = Vec::new();
    let mut nest: Vec<i32> = Vec::new(); // the joints whose '{' is open, -1 an End Site's
    let mut coming = -2i32; // whose '{' comes next: a joint; -1 an End Site; -2 nothing's
    let mut per_frame = 0usize; // numbers a frame
    let unread = "its joints cannot be read";
    loop {
        let word = words.word();
        if word.is_empty() {
            return failed("it has no MOTION");
        }
        if word == b"MOTION" {
            break;
        }
        let top = nest.last().copied().unwrap_or(-1);
        match word {
            b"ROOT" | b"JOINT" => {
                if word == b"JOINT" && (nest.is_empty() || top < 0) {
                    return failed(unread);
                }
                let mut joint = BvhJoint { parent: if nest.is_empty() { -1 } else { top }, ..BvhJoint::default() };
                // Its name: the rest of the line ("Bip01 L Thigh").
                let mut name: Vec<String> = Vec::new();
                loop {
                    let mut ahead = words;
                    let (part, starts_line) = ahead.next_word();
                    if part.is_empty() || starts_line || part == b"{" {
                        break;
                    }
                    words = ahead;
                    name.push(String::from_utf8_lossy(part).into_owned());
                }
                joint.name = name.join(" ");
                joints.push(joint);
                coming = joints.len() as i32 - 1;
            }
            b"End" => {
                let mut ahead = words;
                if ahead.word() == b"Site" {
                    words = ahead;
                }
                if nest.is_empty() || top < 0 {
                    return failed(unread);
                }
                coming = -1;
            }
            b"{" => {
                if coming < -1 {
                    return failed(unread);
                }
                nest.push(coming);
                coming = -2;
            }
            b"}" => {
                if nest.pop().is_none() {
                    return failed(unread);
                }
            }
            b"OFFSET" => {
                let mut v = [0.0f32; 3];
                for each in &mut v {
                    let Some(n) = bvh_number(words.word()) else { return failed(unread) };
                    *each = n;
                }
                if nest.is_empty() {
                    return failed(unread);
                }
                if top >= 0 {
                    joints[top as usize].offset = V3::from_array(v);
                } else {
                    let Some(&over) = nest.len().checked_sub(2).and_then(|k| nest.get(k)) else { return failed(unread) };
                    let Some(joint) = usize::try_from(over).ok().and_then(|j| joints.get_mut(j)) else { return failed(unread) };
                    joint.ends.push(V3::from_array(v));
                }
            }
            b"CHANNELS" => {
                if nest.is_empty() || top < 0 {
                    return failed(unread);
                }
                let Some(count) = number_of::<i32>(words.word()).filter(|&c| (0..=6).contains(&c)) else { return failed(unread) };
                let joint = &mut joints[top as usize];
                joint.first = per_frame;
                joint.channels.clear();
                const KINDS: [&[u8]; 6] = [b"xposition", b"yposition", b"zposition", b"xrotation", b"yrotation", b"zrotation"];
                for _ in 0..count {
                    let kind = words.word().to_ascii_lowercase();
                    let Some(c) = KINDS.iter().position(|k| *k == kind.as_slice()) else { return failed(unread) };
                    joint.channels.push(c);
                }
                per_frame += count as usize;
            }
            _ => return failed(unread),
        }
    }
    if joints.is_empty() || !nest.is_empty() {
        return failed(unread);
    }
    if per_frame == 0 {
        return failed("its joints have no channels to move by");
    }
    // "Frames: n" and "Frame Time: seconds".
    fn labelled<'a>(words: &mut Words<'a>, said: &'a [u8], skip: usize) -> &'a [u8] {
        let mut rest = said.get(skip..).unwrap_or(&[]);
        if rest.first() == Some(&b':') {
            rest = &rest[1..];
        }
        if rest.is_empty() {
            rest = words.word();
        }
        if rest == b":" {
            rest = words.word();
        }
        rest
    }
    let label = words.word();
    if !label.starts_with(b"Frames") {
        return failed("it says not how many frames it has");
    }
    let Some(declared) = number_of::<i64>(labelled(&mut words, label, 6)).filter(|&n| n >= 1) else { return failed("it has no frames") };
    if words.word() != b"Frame" {
        return failed("it says not how long a frame lasts");
    }
    let label = words.word();
    if !label.starts_with(b"Time") {
        return failed("it says not how long a frame lasts");
    }
    let frame_time = number_of::<f64>(labelled(&mut words, label, 4)).filter(|&t| t > 1e-6 && t.is_finite()).unwrap_or(1.0 / 30.0);
    // Its frames' numbers, as many as there are whole frames of.
    let wanted = (declared as u64).min((1u64 << 30) / per_frame as u64) as usize * per_frame;
    let mut numbers: Vec<f32> = Vec::with_capacity(wanted.min((1 << 16) * per_frame));
    let mut p = words.at;
    while p < text.len() && numbers.len() < wanted {
        while text.get(p).is_some_and(|&c| Words::blank(c)) {
            p += 1;
        }
        if p >= text.len() {
            break;
        }
        if text[p] == b'+' {
            p += 1;
        }
        let Some((_, length)) = number_prefix(&text[p..]) else { break };
        let Some(value) = number_of::<f64>(&text[p..p + length]).filter(|v| v.is_finite()) else { break };
        numbers.push(value as f32);
        p += length;
    }
    let frames = numbers.len() / per_frame;
    if frames < 1 {
        return failed("its frames cannot be read");
    }
    // Its humanoid bones: each the first joint named so, nearest the root.
    let count = joints.len();
    let mut joint_of: HashMap<String, usize> = HashMap::new();
    let ids = bone_ids(&joints.iter().map(|j| j.name.clone()).collect::<Vec<_>>());
    for (j, id) in ids.into_iter().enumerate() {
        if !id.is_empty() {
            joint_of.entry(id).or_insert(j);
        }
    }
    if !joint_of.contains_key("hips") {
        // Named as none: where its legs and spine part, the first joint with
        // three under it; else its root.
        let mut under = vec![0; count];
        for each in &joints {
            if let Ok(parent) = usize::try_from(each.parent) {
                under[parent] += 1;
            }
        }
        let hips = under.iter().position(|&n| n >= 3).unwrap_or(0);
        joint_of.retain(|_, &mut j| j != hips);
        joint_of.insert("hips".into(), hips);
    }
    if joint_of.len() < 3 {
        return failed("its joints are not named as a body's bones are (Hips, Spine, Head, LeftArm...)");
    }
    let hips_joint = joint_of["hips"];
    // As it rests: every turn none.
    let mut rest = vec![V3::ZERO; count];
    for j in 0..count {
        rest[j] = usize::try_from(joints[j].parent).map_or(V3::ZERO, |p| rest[p]) + joints[j].offset;
    }
    // Which way it faces and stands up as it rests -- up from its hips to its
    // head, its left from its right hip (or arm) to its left, each the nearest
    // of the file's axes -- turned as an avatar stands: its left +x, up +y,
    // facing +z.
    let nearest_axis = |v: V3, skip: Option<usize>| {
        let v = v.array();
        let mut best: Option<usize> = None;
        for k in 0..3 {
            if Some(k) != skip && best.map_or(true, |b| v[k].abs() > v[b].abs()) {
                best = Some(k);
            }
        }
        let best = best.unwrap_or(0);
        let mut axis = [0.0; 3];
        axis[best] = if v[best] < 0.0 { -1.0 } else { 1.0 };
        (best, V3::from_array(axis))
    };
    let (mut up, mut left) = (V3::Y, V3::X);
    if let Some(&j) = ["head", "neck", "upperChest", "chest", "spine"].iter().find_map(|id| joint_of.get(*id)) {
        up = rest[j] - rest[hips_joint];
    }
    for (l, r) in [("leftUpperLeg", "rightUpperLeg"), ("leftUpperArm", "rightUpperArm"), ("leftShoulder", "rightShoulder")] {
        if let (Some(&l), Some(&r)) = (joint_of.get(l), joint_of.get(r)) {
            left = rest[l] - rest[r];
            break;
        }
    }
    let mut facing = Quat::IDENTITY;
    if up.length() > 1e-6 && left.length() > 1e-6 {
        let upward = nearest_axis(up, None);
        let leftward = nearest_axis(left, Some(upward.0));
        facing = from_axes(leftward.1, upward.1, leftward.1.cross(upward.1)).conjugated();
    }
    let unfacing = facing.conjugated();
    // A limb resting away from a T-pose -- an A-pose's arms -- is turned to it
    // first (more than 10 degrees off), so its turns are taken from the T-pose
    // an avatar stands in: an arm's bones out to its side, a leg's down.
    let mut to_t_pose = vec![Quat::IDENTITY; count];
    const LIMBS: [(&str, &str, V3); 10] = [
        ("leftUpperArm", "leftLowerArm", v3(1.0, 0.0, 0.0)),
        ("leftLowerArm", "leftHand", v3(1.0, 0.0, 0.0)),
        ("leftHand", "leftMiddleProximal", v3(1.0, 0.0, 0.0)),
        ("rightUpperArm", "rightLowerArm", v3(-1.0, 0.0, 0.0)),
        ("rightLowerArm", "rightHand", v3(-1.0, 0.0, 0.0)),
        ("rightHand", "rightMiddleProximal", v3(-1.0, 0.0, 0.0)),
        ("leftUpperLeg", "leftLowerLeg", v3(0.0, -1.0, 0.0)),
        ("leftLowerLeg", "leftFoot", v3(0.0, -1.0, 0.0)),
        ("rightUpperLeg", "rightLowerLeg", v3(0.0, -1.0, 0.0)),
        ("rightLowerLeg", "rightFoot", v3(0.0, -1.0, 0.0)),
    ];
    for (bone, after, way) in LIMBS {
        let Some(&j) = joint_of.get(bone) else { continue };
        let mut toward = joint_of.get(after).map_or(V3::ZERO, |&beyond| rest[beyond] - rest[j]);
        for joint in joints.iter().skip(j + 1) {
            if toward != V3::ZERO {
                break;
            }
            if joint.parent == j as i32 {
                toward = joint.offset;
            }
        }
        if toward == V3::ZERO {
            if let Some(&end) = joints[j].ends.first() {
                toward = end;
            }
        }
        toward = facing.rotate(toward);
        if !(toward.length() > 1e-6) {
            continue;
        }
        let toward = toward.normalized();
        if f64::from(toward.dot(way)) < (10.0f64).to_radians().cos() {
            to_t_pose[j] = Quat::rotation_to(toward, way);
        }
    }
    // The bones, in the order a body is worked, each a node of its own; each
    // turned from its humanoid parent among them, as VRM hangs them.
    let mut ids: Vec<String> = joint_of.keys().cloned().collect();
    ids.sort_by(|x, y| human_bone_rank(x).cmp(&human_bone_rank(y)).then_with(|| x.cmp(y)));
    let mut m = Motion::default();
    let above = lay_bones(&mut m, &ids);
    let bone_joint: Vec<usize> = ids.iter().map(|id| joint_of[id]).collect();
    // How high its hips stand over its lowest joint as it rests.
    let mut lowest = 1e30f32;
    for j in 0..count {
        lowest = lowest.min(facing.rotate(rest[j]).y);
        for &tip in &joints[j].ends {
            lowest = lowest.min(facing.rotate(rest[j] + tip).y);
        }
    }
    m.hips_height = facing.rotate(rest[hips_joint]).y - lowest;
    // Its frames: each bone's turn, and its hips' place.
    let mut clip = Clip { name: "Motion capture".into(), last: (frames - 1) as f64 * frame_time, ..Clip::default() };
    let bone_count = ids.len();
    let mut turns = turn_channels(bone_count, frames);
    let mut place = Channel { node: m.hips, path: 0, times: Vec::with_capacity(frames), values: Vec::with_capacity(frames * 3), ..Channel::default() };
    let mut world = vec![Quat::IDENTITY; count];
    let mut normal = vec![Quat::IDENTITY; bone_count];
    let mut at = vec![V3::ZERO; count];
    let mut ground = 0.0f32;
    let mut start = V3::ZERO;
    for f in 0..frames {
        let v = &numbers[f * per_frame..(f + 1) * per_frame];
        for (j, joint) in joints.iter().enumerate() {
            let mut turn = Quat::IDENTITY;
            let mut offset = joint.offset.array();
            for (k, &c) in joint.channels.iter().enumerate() {
                let value = v[joint.first + k];
                if c < 3 {
                    offset[c] = value;
                } else {
                    let axis = [V3::X, V3::Y, V3::Z][c - 3];
                    turn = turn * Quat::from_axis_angle(axis, value);
                }
            }
            let offset = V3::from_array(offset);
            match usize::try_from(joint.parent) {
                Ok(parent) => {
                    world[j] = world[parent] * turn;
                    at[j] = at[parent] + world[parent].rotate(offset);
                }
                Err(_) => {
                    world[j] = turn;
                    at[j] = offset;
                }
            }
        }
        if f == 0 {
            // The ground: as low as any joint or End Site stands in its first
            // frame.
            ground = 1e30;
            for j in 0..count {
                ground = ground.min(facing.rotate(at[j]).y);
                for &tip in &joints[j].ends {
                    ground = ground.min(facing.rotate(at[j] + world[j].rotate(tip)).y);
                }
            }
            start = facing.rotate(at[hips_joint]);
        }
        let seconds = (f as f64 * frame_time) as f32;
        for (b, n) in normal.iter_mut().enumerate() {
            let j = bone_joint[b];
            *n = facing * world[j] * unfacing * to_t_pose[j].conjugated();
        }
        key_turns(&mut turns, &normal, &above, seconds);
        let hips = facing.rotate(at[hips_joint]);
        place.times.push(seconds);
        place.values.extend([hips.x - start.x, hips.y - ground, hips.z - start.z]);
    }
    clip.channels = turns;
    clip.channels.push(place);
    m.rig.clips.push(clip);
    m
}

// ---- MMD dances (.vmd) and poses (.vpd) -----------------------------------------

#[cfg(windows)]
#[link(name = "kernel32")]
extern "system" {
    fn MultiByteToWideChar(code_page: u32, flags: u32, text: *const u8, length: i32, wide: *mut u16, wide_length: i32) -> i32;
}

#[cfg(target_vendor = "apple")]
#[link(name = "CoreFoundation", kind = "framework")]
extern "C" {
    fn CFStringCreateWithBytes(allocator: *const std::ffi::c_void, text: *const u8, length: isize, encoding: u32, marked: u8) -> *const std::ffi::c_void;
    fn CFStringGetLength(string: *const std::ffi::c_void) -> isize;
    fn CFStringGetCharacterAtIndex(string: *const std::ffi::c_void, index: isize) -> u16;
    fn CFRelease(object: *const std::ffi::c_void);
}

/// Text of Windows' code page 932 as macOS reads it; none where it is not that.
#[cfg(target_vendor = "apple")]
fn shift_jis(bytes: &[u8]) -> Option<String> {
    const DOS_JAPANESE: u32 = 0x0420;
    // SAFETY: as many bytes as there are, read; the string made is asked only
    // for the characters it has, and let go of once.
    unsafe {
        let made = CFStringCreateWithBytes(std::ptr::null(), bytes.as_ptr(), bytes.len() as isize, DOS_JAPANESE, 0);
        if made.is_null() {
            return None;
        }
        let wide: Vec<u16> = (0..CFStringGetLength(made)).map(|i| CFStringGetCharacterAtIndex(made, i)).collect();
        CFRelease(made);
        Some(String::from_utf16_lossy(&wide))
    }
}

/// The same as Android reads it.
#[cfg(target_os = "android")]
fn shift_jis(bytes: &[u8]) -> Option<String> {
    (wavy_core::place::told()?.japanese)(bytes)
}

/// A name as an MMD file writes it: Shift-JIS (Windows' code page 932), ended
/// by a zero or its room.
fn vmd_text(bytes: &[u8]) -> String {
    let length = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
    let bytes = &bytes[..length];
    if bytes.is_empty() {
        return String::new();
    }
    #[cfg(windows)]
    {
        let mut wide = [0u16; 64];
        // Safety: the lengths given are those of the buffers.
        let made = unsafe { MultiByteToWideChar(932, 0, bytes.as_ptr(), bytes.len() as i32, wide.as_mut_ptr(), 64) };
        if made > 0 {
            return String::from_utf16_lossy(&wide[..made as usize]);
        }
    }
    // A name too long for its room may end in half a letter: then without it.
    #[cfg(any(target_vendor = "apple", target_os = "android"))]
    if let Some(name) = shift_jis(bytes).or_else(|| shift_jis(&bytes[..bytes.len() - 1])) {
        return name;
    }
    bytes.iter().map(|&b| b as char).collect()
}

/// A name made plain, as the bones and faces below are looked for: wide
/// letters and digits narrowed ("IK", "2"), narrow kana widened.
fn plain(name: &str) -> String {
    icu_normalizer::ComposingNormalizerBorrowed::new_nfkc().normalize(name).into_owned()
}

/// How far along its way a key has a value `x` of the way in time: MMD's curve
/// from (0,0) to (1,1) by (x1,y1) and (x2,y2), each of 127.
fn ease(curve: [u8; 4], x: f32) -> f32 {
    let [x1, y1, x2, y2] = curve.map(|c| f32::from(c) / 127.0);
    if x1 == y1 && x2 == y2 {
        return x; // straight
    }
    let (mut low, mut high, mut s) = (0.0f32, 1.0f32, x);
    for _ in 0..32 {
        s = (low + high) * 0.5;
        let u = 1.0 - s;
        if 3.0 * u * u * s * x1 + 3.0 * u * s * s * x2 + s * s * s < x {
            low = s;
        } else {
            high = s;
        }
    }
    let u = 1.0 - s;
    3.0 * u * u * s * y1 + 3.0 * u * s * s * y2 + s * s * s
}

#[derive(Clone, Copy)]
struct BoneKey {
    frame: i32,
    /// Right-handed: MMD's z the other way round.
    place: V3,
    turn: Quat,
    /// x, y, z and the turn's: x1 y1 x2 y2.
    curves: [[u8; 4]; 4],
}

/// One bone of the model an MMD dance is made for.
struct SkeletonBone {
    name: String,
    parent: i32,
    rest: V3,
    /// The humanoid bone it turns; empty: none.
    human: String,
    /// An arm's: 1 the left, -1 the right.
    side: i32,
    /// 0 the body; 1 the left hand's fingers, 2 the right's; 3 the eyes.
    group: usize,
}

#[derive(Clone, Copy, Default)]
struct Leg {
    thigh: usize,
    knee: usize,
    ankle: usize,
    toe: usize,
    /// The leg's IK, and its toe's.
    reach: usize,
    toe_reach: usize,
}

struct Skeleton {
    bones: Vec<SkeletonBone>,
    by_name: HashMap<String, usize>,
    lower_body: usize,
    legs: [Leg; 2],
}

/// The model an MMD dance is made for: the usual build of MMD's own models
/// (some 20 units high, a unit about 8 cm), its bones by their names made
/// plain, each where it rests -- right-handed, its left +x, up +y, facing +z --
/// and the humanoid bone each gives its turn to. Its arms rest 35 degrees down
/// (an A-pose); its legs reach for their IK targets.
fn skeleton() -> &'static Skeleton {
    static BUILT: LazyLock<Skeleton> = LazyLock::new(|| {
        let mut s = Skeleton { bones: Vec::new(), by_name: HashMap::new(), lower_body: 0, legs: [Leg::default(); 2] };
        fn add(s: &mut Skeleton, name: &str, parent: i32, mmd: V3, human: &str, side: i32, group: usize) -> usize {
            let name = plain(name);
            s.by_name.insert(name.clone(), s.bones.len());
            s.bones.push(SkeletonBone { name, parent, rest: v3(mmd.x, mmd.y, -mmd.z), human: human.to_string(), side, group });
            s.bones.len() - 1
        }
        let all = add(&mut s, "\u{5168}\u{3066}\u{306e}\u{89aa}", -1, v3(0.0, 0.0, 0.0), "", 0, 0) as i32; // all parents
        let center = add(&mut s, "\u{30bb}\u{30f3}\u{30bf}\u{30fc}", all, v3(0.0, 8.0, 0.0), "", 0, 0) as i32;
        let groove = add(&mut s, "\u{30b0}\u{30eb}\u{30fc}\u{30d6}", center, v3(0.0, 8.0, 0.0), "", 0, 0) as i32;
        let waist = add(&mut s, "\u{8170}", groove, v3(0.0, 11.6, 0.0), "", 0, 0) as i32;
        s.lower_body = add(&mut s, "\u{4e0b}\u{534a}\u{8eab}", waist, v3(0.0, 11.6, 0.0), "hips", 0, 0);
        let upper = add(&mut s, "\u{4e0a}\u{534a}\u{8eab}", waist, v3(0.0, 11.6, 0.0), "spine", 0, 0) as i32;
        let upper2 = add(&mut s, "\u{4e0a}\u{534a}\u{8eab}2", upper, v3(0.0, 13.0, 0.0), "chest", 0, 0) as i32;
        let neck = add(&mut s, "\u{9996}", upper2, v3(0.0, 16.0, 0.0), "neck", 0, 0) as i32;
        let head = add(&mut s, "\u{982d}", neck, v3(0.0, 17.0, 0.0), "head", 0, 0) as i32;
        let eyes = add(&mut s, "\u{4e21}\u{76ee}", head, v3(0.0, 18.0, -0.6), "", 0, 3) as i32; // both eyes
        let down = 35.0f32 * std::f32::consts::PI / 180.0;
        let fingers = [("\u{89aa}\u{6307}", "Thumb"), ("\u{4eba}\u{6307}", "Index"), ("\u{4e2d}\u{6307}", "Middle"), ("\u{85ac}\u{6307}", "Ring"), ("\u{5c0f}\u{6307}", "Little")];
        for k in 0..2 {
            let x = if k == 0 { 1.0 } else { -1.0 };
            let side = if k == 0 { 1 } else { -1 };
            let named = if k == 0 { "\u{5de6}" } else { "\u{53f3}" };
            let human = if k == 0 { "left" } else { "right" };
            add(&mut s, &format!("{named}\u{76ee}"), eyes, v3(0.3 * x, 18.0, -0.6), &format!("{human}Eye"), 0, 3);
            let shoulder = add(&mut s, &format!("{named}\u{80a9}"), upper2, v3(0.25 * x, 15.5, 0.0), &format!("{human}Shoulder"), 0, 0) as i32;
            // The arm, out and down: its twists' turns carried by the bones they
            // twist, as an avatar has no twist bones.
            let arm_at = v3(1.4 * x, 15.2, 0.0);
            let way = v3(down.cos() * x, -down.sin(), 0.0);
            let arm = add(&mut s, &format!("{named}\u{8155}"), shoulder, arm_at, "", side, 0) as i32;
            let arm_twist = add(&mut s, &format!("{named}\u{8155}\u{6369}"), arm, arm_at + way * 1.4, &format!("{human}UpperArm"), side, 0) as i32;
            let elbow = add(&mut s, &format!("{named}\u{3072}\u{3058}"), arm_twist, arm_at + way * 2.8, "", side, 0) as i32;
            let hand_twist = add(&mut s, &format!("{named}\u{624b}\u{6369}"), elbow, arm_at + way * 4.0, &format!("{human}LowerArm"), side, 0) as i32;
            let wrist = add(&mut s, &format!("{named}\u{624b}\u{9996}"), hand_twist, arm_at + way * 5.2, &format!("{human}Hand"), side, 0) as i32;
            for (finger, english) in fingers {
                let thumb = english == "Thumb";
                let joints = if thumb { ["Metacarpal", "Proximal", "Distal"] } else { ["Proximal", "Intermediate", "Distal"] };
                let mut parent = wrist;
                for (j, joint) in joints.iter().enumerate() {
                    let number = if thumb { j } else { j + 1 };
                    parent = add(
                        &mut s,
                        &format!("{named}{finger}{number}"),
                        parent,
                        arm_at + way * (6.0 + 0.4 * j as f32),
                        &format!("{human}{english}{joint}"),
                        side,
                        k + 1,
                    ) as i32;
                }
            }
            let mut leg = Leg::default();
            let hip = s.lower_body as i32;
            leg.thigh = add(&mut s, &format!("{named}\u{8db3}"), hip, v3(0.9 * x, 10.4, 0.0), &format!("{human}UpperLeg"), 0, 0);
            leg.knee = add(&mut s, &format!("{named}\u{3072}\u{3056}"), leg.thigh as i32, v3(0.9 * x, 5.8, 0.0), &format!("{human}LowerLeg"), 0, 0);
            leg.ankle = add(&mut s, &format!("{named}\u{8db3}\u{9996}"), leg.knee as i32, v3(0.9 * x, 1.2, 0.0), &format!("{human}Foot"), 0, 0);
            leg.toe = add(&mut s, &format!("{named}\u{3064}\u{307e}\u{5148}"), leg.ankle as i32, v3(0.9 * x, 0.0, -1.4), "", 0, 0);
            leg.reach = add(&mut s, &format!("{named}\u{8db3}IK"), all, v3(0.9 * x, 1.2, 0.0), "", 0, 0);
            leg.toe_reach = add(&mut s, &format!("{named}\u{3064}\u{307e}\u{5148}IK"), leg.reach as i32, v3(0.9 * x, 0.0, -1.4), "", 0, 0);
            s.legs[k] = leg;
        }
        s
    });
    &BUILT
}

/// An MMD model's faces as VRM's presets have them -- its mouth's vowels, its
/// blinks and winks, smiling, angry, troubled, surprised; None for any other.
fn preset_of(name: &str) -> Option<&'static str> {
    static PRESETS: LazyLock<HashMap<String, &'static str>> = LazyLock::new(|| {
        [
            ("\u{3042}", "aa"),
            ("\u{3044}", "ih"),
            ("\u{3046}", "ou"),
            ("\u{3048}", "ee"),
            ("\u{304a}", "oh"),
            ("\u{307e}\u{3070}\u{305f}\u{304d}", "blink"),
            ("\u{30a6}\u{30a3}\u{30f3}\u{30af}", "blinkLeft"),
            ("\u{30a6}\u{30a3}\u{30f3}\u{30af}\u{53f3}", "blinkRight"),
            ("\u{7b11}\u{3044}", "happy"),
            ("\u{6012}\u{308a}", "angry"),
            ("\u{56f0}\u{308b}", "sad"),
            ("\u{3073}\u{3063}\u{304f}\u{308a}", "surprised"),
        ]
        .into_iter()
        .map(|(jp, preset)| (plain(jp), preset))
        .collect()
    });
    PRESETS.get(name).copied()
}

/// An MMD file read from the front.
struct Bytes<'a> {
    data: &'a [u8],
    at: usize,
}

impl<'a> Bytes<'a> {
    fn has(&self, count: u64) -> bool {
        (self.data.len() as u64).saturating_sub(self.at as u64) >= count
    }
    /// `count` bytes; only after `has` said there are.
    fn take(&mut self, count: usize) -> &'a [u8] {
        let taken = &self.data[self.at..self.at + count];
        self.at += count;
        taken
    }
    fn word(&mut self) -> u32 {
        let b = self.take(4);
        u32::from_le_bytes([b[0], b[1], b[2], b[3]])
    }
    fn number(&mut self) -> f32 {
        f32::from_bits(self.word())
    }
}

/// An MMD dance's longest, in its frames: twenty minutes.
const LONGEST: u32 = 30 * 60 * 20;

/// Each key's last at a frame, in time.
fn in_time<T: Copy>(keys: &mut Vec<T>, frame: impl Fn(&T) -> i32) {
    keys.sort_by_key(|k| frame(k));
    let mut kept = 0;
    for r in 0..keys.len() {
        if r + 1 == keys.len() || frame(&keys[r + 1]) != frame(&keys[r]) {
            keys[kept] = keys[r];
            kept += 1;
        }
    }
    keys.truncate(kept);
}

/// An MMD dance (.vmd) -- MikuMikuDance's keys of a model's bones and faces by
/// their Japanese names, thirty a second -- as a humanoid's motion any avatar
/// can play: its bones' keys eased along their curves, turned from MMD's
/// left-handed space; its twist bones carried by the arms they twist; its legs
/// reaching for their IK targets (where its IK switches leave them on), the
/// knees bending ahead; its arms taken from the A-pose to the T-pose.
pub fn read_vmd(data: &[u8]) -> Motion {
    if data.len() < 30 || &data[..20] != b"Vocaloid Motion Data" {
        return failed("it is not an MMD motion (.vmd)");
    }
    // "Vocaloid Motion Data file" as MMD wrote one first, its model's name
    // shorter; "... 0002" as it writes one now.
    let name_room = if &data[20..25] == b" file" { 10 } else { 20 };
    let mut b = Bytes { data, at: 30 };
    if !b.has(name_room as u64 + 4) {
        return failed("it has no keys");
    }
    let model_name = vmd_text(b.take(name_room)).trim().to_string();
    let sk = skeleton();
    let bone_count = sk.bones.len();
    // Its bones' keys, by the bone each moves -- a name looked for once; a bone
    // no body has (hair, a skirt) passed over.
    let mut keyed: Vec<Vec<BoneKey>> = vec![Vec::new(); bone_count];
    let mut bone_of: HashMap<&[u8], Option<usize>> = HashMap::new();
    let bone_keys = b.word();
    let mut read = 0u32;
    while read < bone_keys && b.has(111) {
        let name = b.take(15);
        let raw = &name[..name.iter().position(|&c| c == 0).unwrap_or(15)];
        let bone = *bone_of.entry(raw).or_insert_with(|| sk.by_name.get(&plain(&vmd_text(name))).copied());
        let frame = b.word();
        let v: [f32; 7] = std::array::from_fn(|_| b.number());
        let curves = b.take(64);
        read += 1;
        let Some(bone) = bone else { continue };
        if frame > LONGEST || !v.iter().all(|x| x.is_finite()) {
            continue;
        }
        let turn = Quat::new(v[6], -v[3], -v[4], v[5]);
        keyed[bone].push(BoneKey {
            frame: frame as i32,
            place: v3(v[0], v[1], -v[2]),
            turn: if turn.dot(turn).sqrt() > 1e-6 { turn.normalized() } else { Quat::IDENTITY },
            curves: std::array::from_fn(|c| [curves[c], curves[c + 4], curves[c + 8], curves[c + 12]]),
        });
    }
    let mut whole = read == bone_keys;
    // Its faces' keys, by name, in the order first keyed.
    let mut faces: Vec<(&[u8], Vec<(i32, f32)>)> = Vec::new();
    let mut face_of: HashMap<&[u8], usize> = HashMap::new();
    if whole && b.has(4) {
        let face_keys = b.word();
        let mut taken = 0u32;
        while taken < face_keys && b.has(23) {
            let name = b.take(15);
            let raw = &name[..name.iter().position(|&c| c == 0).unwrap_or(15)];
            let frame = b.word();
            let weight = b.number();
            taken += 1;
            if raw.is_empty() || frame > LONGEST || !weight.is_finite() {
                continue;
            }
            let at = *face_of.entry(raw).or_insert_with(|| {
                faces.push((raw, Vec::new()));
                faces.len() - 1
            });
            faces[at].1.push((frame as i32, weight));
        }
        whole = taken == face_keys;
    } else {
        whole = false;
    }
    // A camera's keys, a light's and a shadow's passed over; then whether its
    // legs' IK is on, frame by frame.
    let mut camera_keys = 0u32;
    for (k, size) in [61u64, 28, 9].into_iter().enumerate() {
        if !whole {
            break;
        }
        if !b.has(4) {
            whole = false;
            break;
        }
        let count = b.word();
        if k == 0 {
            camera_keys = count;
        }
        let skip = u64::from(count) * size;
        if !b.has(skip) {
            whole = false;
            break;
        }
        b.take(skip as usize);
    }
    // 0 and 1: the left leg's IK and the right's; 2 and 3: their toes'.
    let mut switches: [Vec<(i32, bool)>; 4] = Default::default();
    if whole && b.has(4) {
        let count = b.word();
        for _ in 0..count {
            if !b.has(9) {
                break;
            }
            let frame = b.word().min(LONGEST) as i32;
            b.take(1); // shown or hidden
            let iks = b.word();
            if !b.has(u64::from(iks) * 21) {
                break;
            }
            for _ in 0..iks {
                let name = plain(&vmd_text(b.take(20)));
                let on = b.take(1)[0] != 0;
                for (leg, l) in sk.legs.iter().enumerate() {
                    if name == sk.bones[l.reach].name {
                        switches[leg].push((frame, on));
                    } else if name == sk.bones[l.toe_reach].name {
                        switches[2 + leg].push((frame, on));
                    }
                }
            }
        }
    }
    for list in &mut switches {
        list.sort_by_key(|s| s.0);
    }
    if keyed.iter().all(Vec::is_empty) && faces.is_empty() {
        return failed(if camera_keys > 0 { "it moves a camera, not a model" } else { "it keys no bone of an MMD model's body, nor a face" });
    }
    // Each bone's and face's keys in time; two at one frame, the later.
    let mut last_frame = 0;
    for keys in &mut keyed {
        in_time(keys, |k| k.frame);
        if let Some(k) = keys.last() {
            last_frame = last_frame.max(k.frame);
        }
    }
    for (_, keys) in &mut faces {
        in_time(keys, |k| k.0);
        if let Some(k) = keys.last() {
            last_frame = last_frame.max(k.0);
        }
    }
    // The humanoid bones it moves: the body's every one; a hand's fingers and
    // the eyes where it keys them.
    let mut group_keyed = [true, false, false, false];
    for (i, keys) in keyed.iter().enumerate() {
        if !keys.is_empty() {
            group_keyed[sk.bones[i].group] = true;
        }
    }
    let mut source_of: HashMap<String, usize> = HashMap::new();
    let mut ids: Vec<String> = Vec::new();
    for (i, bone) in sk.bones.iter().enumerate() {
        if bone.human.is_empty() || !group_keyed[bone.group] {
            continue;
        }
        ids.push(bone.human.clone());
        source_of.insert(bone.human.clone(), i);
    }
    ids.sort_by_key(|id| human_bone_rank(id));
    let mut m = Motion::default();
    let above = lay_bones(&mut m, &ids);
    let source: Vec<usize> = ids.iter().map(|id| source_of[id]).collect();
    let out_count = ids.len();
    m.hips_height = sk.bones[sk.lower_body].rest.y;
    // Its frames, thirty a second: each bone's turn from the T-pose, as its
    // humanoid parent's is; its hips' place, as high over MMD's floor as they
    // stand.
    let mut clip = Clip {
        name: if model_name.is_empty() { "MMD motion".into() } else { model_name },
        last: f64::from(last_frame) / 30.0,
        ..Clip::default()
    };
    let frames = last_frame as usize + 1;
    let mut turns = turn_channels(out_count, frames);
    let mut place = Channel { node: m.hips, path: 0, times: Vec::with_capacity(frames), values: Vec::with_capacity(frames * 3), ..Channel::default() };
    // MMD's models rest with their arms 35 degrees down: an arm's bones turned
    // from there to the T-pose.
    let rest_left = Quat::from_axis_angle(V3::Z, -35.0);
    let rest_right = Quat::from_axis_angle(V3::Z, 35.0);
    let mut cursor = vec![0usize; bone_count];
    let mut own = vec![Quat::IDENTITY; bone_count];
    let mut world = vec![Quat::IDENTITY; bone_count];
    let mut normal = vec![Quat::IDENTITY; out_count];
    let mut placed = vec![V3::ZERO; bone_count];
    let switched_on = |list: &[(i32, bool)], frame: i32| {
        let Some(first) = list.first() else { return true };
        let mut on = first.1;
        for &(at, now) in list {
            if at > frame {
                break;
            }
            on = now;
        }
        on
    };
    for f in 0..=last_frame {
        for i in 0..bone_count {
            let mut movement = V3::ZERO;
            let mut turn = Quat::IDENTITY;
            let keys = &keyed[i];
            if !keys.is_empty() {
                let c = &mut cursor[i];
                while *c + 1 < keys.len() && keys[*c + 1].frame <= f {
                    *c += 1;
                }
                let from = &keys[*c];
                if f <= from.frame || *c + 1 >= keys.len() {
                    movement = from.place;
                    turn = from.turn;
                } else {
                    // Between two keys: each of its four ways along the later
                    // key's curve.
                    let to = &keys[*c + 1];
                    let x = (f - from.frame) as f32 / (to.frame - from.frame) as f32;
                    let (a, b) = (from.place.array(), to.place.array());
                    movement = V3::from_array(std::array::from_fn(|axis| a[axis] + (b[axis] - a[axis]) * ease(to.curves[axis], x)));
                    turn = Quat::slerp(from.turn, to.turn, ease(to.curves[3], x));
                }
            }
            own[i] = turn;
            match usize::try_from(sk.bones[i].parent) {
                Ok(parent) => {
                    world[i] = world[parent] * turn;
                    placed[i] = placed[parent] + world[parent].rotate(sk.bones[i].rest - sk.bones[parent].rest + movement);
                }
                Err(_) => {
                    world[i] = turn;
                    placed[i] = sk.bones[i].rest + movement;
                }
            }
        }
        // Its legs reach for their IK targets, as MMD's do: the thigh and shin
        // found from where the hip and the target stand, the knee bending ahead
        // (the way the thigh's front faces as keyed) as far as it must; the
        // foot turned to its toe's target.
        for (k, leg) in sk.legs.iter().enumerate() {
            let (mut thigh, mut shin, mut foot) = (world[leg.thigh], world[leg.knee], world[leg.ankle]);
            let mut ankle_at = placed[leg.ankle];
            if switched_on(&switches[k], f) {
                let hip = placed[leg.thigh];
                let rest_thigh = sk.bones[leg.knee].rest - sk.bones[leg.thigh].rest;
                let rest_shin = sk.bones[leg.ankle].rest - sk.bones[leg.knee].rest;
                let (a, b) = (rest_thigh.length(), rest_shin.length());
                let reach = placed[leg.reach] - hip;
                let mut d = reach.length();
                let way = if d > 1e-6 { reach / d } else { v3(0.0, -1.0, 0.0) };
                d = d.clamp((a - b).abs() + 1e-4, (a + b).max((a - b).abs() + 1e-4));
                let cos_hip = ((a * a + d * d - b * b) / (2.0 * a * d)).clamp(-1.0, 1.0);
                let sin_hip = (1.0 - cos_hip * cos_hip).max(0.0).sqrt();
                let mut ahead = V3::ZERO;
                for facing in [thigh, world[sk.lower_body], Quat::IDENTITY] {
                    ahead = facing.rotate(v3(0.0, 0.0, 1.0));
                    ahead -= way * ahead.dot(way);
                    if ahead.length() > 1e-3 {
                        break;
                    }
                }
                if !(ahead.length() > 1e-3) {
                    ahead = v3(1.0, 0.0, 0.0).cross(way);
                }
                let ahead = ahead.normalized();
                // The thigh toward the knee, its front the knee's.
                let thigh_way = way * cos_hip + ahead * sin_hip;
                let front = ahead * cos_hip - way * sin_hip;
                let knee_at = hip + thigh_way * a;
                let shin_way = (hip + way * d - knee_at).normalized();
                let rest_down = rest_thigh.normalized();
                let rest_front = (v3(0.0, 0.0, 1.0) - rest_down * rest_down.z).normalized();
                thigh = from_axes(thigh_way.cross(front), thigh_way, front)
                    * from_axes(rest_down.cross(rest_front), rest_down, rest_front).conjugated();
                shin = Quat::rotation_to(thigh.rotate(rest_shin.normalized()), shin_way) * thigh;
                ankle_at = knee_at + shin_way * b;
                foot = shin * own[leg.ankle];
            }
            if switched_on(&switches[2 + k], f) {
                let toward = foot.rotate(sk.bones[leg.toe].rest - sk.bones[leg.ankle].rest);
                let wanted = placed[leg.toe_reach] - ankle_at;
                if toward.length() > 1e-6 && wanted.length() > 1e-6 {
                    foot = Quat::rotation_to(toward, wanted) * foot;
                }
            }
            world[leg.thigh] = thigh;
            world[leg.knee] = shin;
            world[leg.ankle] = foot;
        }
        let seconds = (f64::from(f) / 30.0) as f32;
        for (b, n) in normal.iter_mut().enumerate() {
            let i = source[b];
            *n = match sk.bones[i].side {
                1.. => world[i] * rest_left,
                ..=-1 => world[i] * rest_right,
                0 => world[i],
            };
        }
        key_turns(&mut turns, &normal, &above, seconds);
        let hips = placed[sk.lower_body];
        place.times.push(seconds);
        place.values.extend([hips.x, hips.y, hips.z]);
    }
    clip.channels = turns;
    clip.channels.push(place);
    // Its faces: a preset's by VRM's name, any other by its own.
    let mut taken: HashSet<&str> = HashSet::new();
    for (name, keys) in &faces {
        let own = vmd_text(name);
        let preset = preset_of(&plain(&own));
        if own.is_empty() || keys.is_empty() || preset.is_some_and(|p| taken.contains(p)) {
            continue;
        }
        if let Some(p) = preset {
            taken.insert(p);
        }
        let node = m.rig.nodes.len() as i32;
        m.rig.nodes.push(Node::default());
        m.rig.order.push(node);
        let mut weighed = Channel { node, path: 0, ..Channel::default() };
        for &(frame, weight) in keys {
            weighed.times.push((f64::from(frame) / 30.0) as f32);
            weighed.values.extend([weight, 0.0, 0.0]);
        }
        m.expressions.push(MotionExpression { name: preset.map_or(own, str::to_string), node, custom: preset.is_none() });
        clip.channels.push(weighed);
    }
    m.rig.clips.push(clip);
    m
}

/// QByteArray::trimmed: the ASCII spaces at both ends.
fn trimmed(mut bytes: &[u8]) -> &[u8] {
    let space = |c: &u8| matches!(c, b' ' | b'\t' | b'\n' | 0x0b | 0x0c | b'\r');
    while bytes.first().is_some_and(space) {
        bytes = &bytes[1..];
    }
    while bytes.last().is_some_and(space) {
        bytes = &bytes[..bytes.len() - 1];
    }
    bytes
}

/// An MMD pose (.vpd): Shift-JIS text, each bone's place and turn as
/// MikuMikuDance keeps a pose and each face's weight, read as a dance of one
/// frame -- the same bytes an MMD motion (.vmd) has, made from it -- and so
/// played as one is, the pose held.
pub fn read_vpd(text: &[u8]) -> Motion {
    if !text.starts_with(b"Vocaloid Pose Data file") {
        return failed("it is not an MMD pose (.vpd)");
    }
    // Its lines, what follows "//" on each left out, blank ones dropped.
    let lines: Vec<&[u8]> = text
        .split(|&c| c == b'\n')
        .map(|line| {
            let line = line.windows(2).position(|w| w == b"//").map_or(line, |at| &line[..at]);
            trimmed(line)
        })
        .filter(|line| !line.is_empty())
        .collect();
    let numbers = |line: &[u8], out: &mut [f32]| {
        let body = line.strip_suffix(b";").unwrap_or(line);
        let parts: Vec<&[u8]> = body.split(|&c| c == b',').collect();
        parts.len() == out.len()
            && parts.iter().zip(out).all(|(part, out)| match number_of::<f32>(trimmed(part)) {
                Some(v) if v.is_finite() => {
                    *out = v;
                    true
                }
                _ => false,
            })
    };
    let named = |out: &mut Vec<u8>, name: &[u8]| {
        let mut room = [0u8; 15];
        let n = name.len().min(15);
        room[..n].copy_from_slice(&name[..n]);
        out.extend_from_slice(&room);
    };
    // "Bone0{name", then "x,y,z;" and "x,y,z,w;"; "Morph0{name", then "w;".
    let (mut bones, mut faces): (Vec<u8>, Vec<u8>) = (Vec::new(), Vec::new());
    let (mut bone_count, mut face_count) = (0u32, 0u32);
    let mut i = 0;
    while i < lines.len() {
        let line = lines[i];
        let Some(brace) = line.iter().position(|&c| c == b'{') else {
            i += 1;
            continue;
        };
        let (kind, name) = (&line[..brace], trimmed(&line[brace + 1..]));
        if name.is_empty() {
            i += 1;
            continue;
        }
        if kind.starts_with(b"Bone") && i + 2 < lines.len() {
            let mut v = [0.0f32; 7];
            let (place, turn) = v.split_at_mut(3);
            if !numbers(lines[i + 1], place) || !numbers(lines[i + 2], turn) {
                i += 1;
                continue;
            }
            named(&mut bones, name);
            bones.extend_from_slice(&0u32.to_le_bytes());
            for x in v {
                bones.extend_from_slice(&x.to_le_bytes());
            }
            // Straight curves.
            bones.extend((0..64).map(|c| if c % 16 < 8 { 20u8 } else { 107 }));
            bone_count += 1;
            i += 2;
        } else if kind.starts_with(b"Morph") && i + 1 < lines.len() {
            let mut weight = [0.0f32];
            if !numbers(lines[i + 1], &mut weight) {
                i += 1;
                continue;
            }
            named(&mut faces, name);
            faces.extend_from_slice(&0u32.to_le_bytes());
            faces.extend_from_slice(&weight[0].to_le_bytes());
            face_count += 1;
            i += 1;
        }
        i += 1;
    }
    if bone_count + face_count == 0 {
        return failed("it holds no bone's pose, nor a face's");
    }
    let mut dance = b"Vocaloid Motion Data 0002".to_vec();
    dance.resize(dance.len() + (30 - dance.len()) + 20, 0);
    dance.extend_from_slice(&bone_count.to_le_bytes());
    dance.extend_from_slice(&bones);
    dance.extend_from_slice(&face_count.to_le_bytes());
    dance.extend_from_slice(&faces);
    dance.extend_from_slice(&[0; 12]); // no camera, light or shadow
    let mut made = read_vmd(&dance);
    if made.error.is_empty() {
        if let Some(clip) = made.rig.clips.first_mut() {
            clip.name = "MMD pose".into();
        }
    }
    made
}

// ---- The motions kept -----------------------------------------------------------

type KeptMotions = HashMap<PathBuf, ((SystemTime, u64), Arc<Motion>)>;
static MOTIONS: LazyLock<Mutex<KeptMotions>> = LazyLock::new(|| Mutex::new(HashMap::new()));

fn stamp(path: &Path) -> Option<(SystemTime, u64)> {
    let meta = std::fs::metadata(path).ok().filter(|m| m.is_file())?;
    Some((meta.modified().unwrap_or(SystemTime::UNIX_EPOCH), meta.len()))
}

/// The motion in a file, by its suffix, read once and kept while the file stays
/// as it was. One that cannot be read has `error` saying why.
pub fn motion(path: &str) -> Arc<Motion> {
    if path.is_empty() {
        return Arc::new(failed("no file is chosen"));
    }
    let file = PathBuf::from(path);
    let Some(now) = stamp(&file) else { return Arc::new(failed("the file is not there")) };
    let mut kept = MOTIONS.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some((then, motion)) = kept.get(&file) {
        if *then == now {
            return motion.clone();
        }
    }
    let made = if now.1 > 512 * 1024 * 1024 {
        failed("the file is larger than 512 MB")
    } else {
        match std::fs::read(&file) {
            Err(_) => failed("the file cannot be read"),
            Ok(bytes) => {
                let suffix = file.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
                let folder = file.parent().map(Path::to_path_buf).unwrap_or_default();
                let mut made = match suffix.as_str() {
                    // A motion capture, a dance, a pose or an FBX's take (as
                    // Mixamo's are), its clip named as its file is.
                    "bvh" => read_bvh(&bytes),
                    "vmd" => read_vmd(&bytes),
                    "vpd" => read_vpd(&bytes),
                    "fbx" => read_fbx_motion(&bytes, &folder),
                    _ => read_vrma(&bytes, &folder),
                };
                if matches!(suffix.as_str(), "bvh" | "vmd" | "vpd" | "fbx") && made.error.is_empty() {
                    let name = file.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                    // completeBaseName: up to the last dot.
                    let base = name.rfind('.').map_or(name.as_str(), |dot| &name[..dot]).to_string();
                    if let Some(clip) = made.rig.clips.first_mut() {
                        clip.name = base;
                    }
                }
                made
            }
        }
    };
    let made = Arc::new(made);
    if kept.len() >= 24 && !kept.contains_key(&file) {
        if let Some(any) = kept.keys().next().cloned() {
            kept.remove(&any);
        }
    }
    kept.insert(file, (now, made.clone()));
    made
}

// ---- Retargeting ----------------------------------------------------------------

/// A motion as an animation of `mesh`'s own nodes, as three-vrm retargets one:
/// each bone it shares turned as the motion's is from the T-pose, about the
/// world's axes (half a turn about up for a VRM 0.x avatar, which faces the
/// other way), on top of how it stands in its file; its hips placed as far as
/// its height to the motion's; its expressions by name (VRM 0.x's Joy, Sorrow
/// and Fun for happy, sad and relaxed). None when it moves nothing of the
/// mesh's.
pub fn retarget(motion: &Motion, mesh: &Mesh) -> Option<Clip> {
    let rig = &mesh.rig;
    if motion.rig.clips.is_empty() || (rig.bones.is_empty() && rig.expressions.is_empty()) {
        return None;
    }
    let source = &motion.rig.clips[0];
    let rest = tree::worlds(rig, None, 0.0, None);
    let mut made = Clip { name: source.name.clone(), first: source.first, last: source.last, ..Clip::default() };
    // A VRM 0.x avatar stands facing the other way: the motion's turns and
    // places half a turn about up for it.
    let round = if rig.turned_round { Quat::new(0.0, 0.0, 1.0, 0.0) } else { Quat::IDENTITY };
    for bone in &motion.bones {
        let node = rig.bones.iter().find(|own| own.id == bone.id).map_or(-1, |own| own.node);
        let Some(n) = usize::try_from(node).ok().filter(|&n| n < rig.nodes.len() && n < rest.len() && !rig.nodes[n].by_matrix) else {
            continue;
        };
        let parent = usize::try_from(rig.nodes[n].parent).ok().filter(|&p| p < rest.len());
        // Its turn from the T-pose about the world's axes (the motion's: before
        // * key * after), taken into the bone's own as three-vrm takes it: the
        // turn of what it hangs from undone, how it stands in its file after.
        let above = parent.map_or(Quat::IDENTITY, |p| tree::world_turn(&rest[p]));
        let left = above.conjugated() * round * bone.before;
        let right = bone.after * round.conjugated() * above * rig.nodes[n].rotation;
        // The hips' place: where the motion's are in its world, as far as the
        // avatar's hips stand high to its, in the space of what they hang from.
        let mut placing = bone.node == motion.hips;
        let mut into = Mat4::IDENTITY;
        let mut scale = 1.0f32;
        if placing {
            let from = parent.map_or(Mat4::IDENTITY, |p| rest[p]);
            let det = from.determinant();
            placing = det != 0.0 && det.is_finite();
            into = from.inverted();
            let height = rest[n].map(V3::ZERO).y;
            if motion.hips_height.abs() > 1e-6 && motion.hips_height.is_finite() && height.is_finite() {
                scale = height / motion.hips_height;
            }
        }
        for channel in &source.channels {
            if channel.node != bone.node || (channel.path != 1 && !(placing && channel.path == 0)) {
                continue;
            }
            let mut moved = channel.clone();
            moved.node = node;
            if channel.path == 1 {
                for k in moved.values.chunks_exact_mut(4) {
                    let turned = left * Quat::new(k[3], k[0], k[1], k[2]) * right;
                    k.copy_from_slice(&[turned.x, turned.y, turned.z, turned.w]);
                }
            } else {
                let spline = moved.interpolation == 2;
                for (i, k) in moved.values.chunks_exact_mut(3).enumerate() {
                    // A spline's slopes (in, out) are ways, not places: never
                    // moved.
                    let slope = spline && i % 3 != 1;
                    let v = v3(k[0], k[1], k[2]);
                    let p = if slope { motion.hips_parent.map_vector(v) } else { motion.hips_parent.map(v) } * scale;
                    let p = round.rotate(p);
                    let p = if slope { into.map_vector(p) } else { into.map(p) };
                    k.copy_from_slice(&[p.x, p.y, p.z]);
                }
            }
            made.channels.push(moved);
        }
    }
    // Its expressions by name: a preset as the avatar names it, a custom one by
    // its own.
    for expression in &motion.expressions {
        let names: &[&str] = match (expression.custom, expression.name.as_str()) {
            (false, "aa") => &["A"],
            (false, "ih") => &["I"],
            (false, "ou") => &["U"],
            (false, "ee") => &["E"],
            (false, "oh") => &["O"],
            (false, "blink") => &["Blink"],
            (false, "blinkLeft") => &["Blink Left"],
            (false, "blinkRight") => &["Blink Right"],
            (false, "happy") => &["Happy", "Joy"],
            (false, "angry") => &["Angry"],
            (false, "sad") => &["Sad", "Sorrow"],
            (false, "relaxed") => &["Relaxed", "Fun"],
            (false, "surprised") => &["Surprised"],
            (false, "neutral") => &["Neutral"],
            (false, "lookUp") => &["Look Up"],
            (false, "lookDown") => &["Look Down"],
            (false, "lookLeft") => &["Look Left"],
            (false, "lookRight") => &["Look Right"],
            _ => &[],
        };
        let own = [expression.name.as_str()];
        let names = if names.is_empty() { &own[..] } else { names };
        let found = names
            .iter()
            .find_map(|name| rig.expressions.iter().position(|e| e.name.to_lowercase() == name.to_lowercase()));
        let Some(found) = found else { continue };
        for channel in &source.channels {
            if channel.node != expression.node || channel.path != 0 {
                continue;
            }
            made.channels.push(Channel {
                node: -1,
                path: 4,
                interpolation: channel.interpolation,
                first_shape: found as i32,
                shape_count: 1,
                times: channel.times.clone(),
                values: channel.values.chunks_exact(3).map(|k| k[0]).collect(),
            });
        }
    }
    (!made.channels.is_empty()).then_some(made)
}

/// A motion retargeted to a mesh kept for a layer's file, with what it was made
/// from.
struct Retargeting {
    mesh: Weak<Mesh>,
    motion: Arc<Motion>,
    clip: Option<Arc<Clip>>,
    serial: u64,
    used: u64,
}

#[derive(Default)]
struct Retargetings {
    kept: Vec<Retargeting>,
    serial: u64,
    clock: u64,
}

static RETARGETINGS: LazyLock<Mutex<Retargetings>> = LazyLock::new(|| Mutex::new(Retargetings::default()));

/// What a model layer plays: its Motion where it has one that plays on it, else
/// the file's own animation it chose.
pub struct Playing<'m> {
    mesh: &'m Mesh,
    own: i32,
    retargeted: Option<Arc<Clip>>,
    /// Tells retargetings apart (0: the file's own).
    pub serial: u64,
}

impl Playing<'_> {
    /// The animation, of the mesh's nodes; None: nothing plays.
    pub fn clip(&self) -> Option<&Clip> {
        match &self.retargeted {
            Some(clip) => Some(clip),
            None => usize::try_from(self.own).ok().and_then(|k| self.mesh.rig.clips.get(k)),
        }
    }
}

pub fn playing<'m>(l: &Layer, mesh: &'m Mesh) -> Playing<'m> {
    let path = text_setting(l, "motion");
    if !path.is_empty() && (!mesh.rig.bones.is_empty() || !mesh.rig.expressions.is_empty()) {
        let motion = motion(&path);
        if motion.error.is_empty() {
            // Kept with the mesh kept for the layer's file; for a mesh of a
            // test's own, made afresh.
            let held = model_mesh(&l.path.to_str());
            let keeps = std::ptr::eq(Arc::as_ptr(&held), mesh);
            let mut all = RETARGETINGS.lock().unwrap_or_else(PoisonError::into_inner);
            let found = keeps
                .then(|| {
                    all.kept.iter().position(|r| Arc::ptr_eq(&r.motion, &motion) && r.mesh.upgrade().is_some_and(|m| Arc::ptr_eq(&m, &held)))
                })
                .flatten();
            let at = match found {
                Some(at) => at,
                None => {
                    let clip = retarget(&motion, mesh).map(Arc::new);
                    all.serial += 1;
                    let serial = all.serial;
                    if !keeps {
                        if let Some(clip) = clip {
                            return Playing { mesh, own: -1, retargeted: Some(clip), serial };
                        }
                        return Playing { mesh, own: pose::animation(l, mesh), retargeted: None, serial: 0 };
                    }
                    if all.kept.len() >= 16 {
                        // The one used longest ago goes.
                        if let Some(oldest) = (0..all.kept.len()).min_by_key(|&i| all.kept[i].used) {
                            all.kept.remove(oldest);
                        }
                    }
                    all.kept.push(Retargeting { mesh: Arc::downgrade(&held), motion: motion.clone(), clip, serial, used: 0 });
                    all.kept.len() - 1
                }
            };
            all.clock += 1;
            let clock = all.clock;
            let r = &mut all.kept[at];
            r.used = clock;
            if let Some(clip) = &r.clip {
                return Playing { mesh, own: -1, retargeted: Some(clip.clone()), serial: r.serial };
            }
        }
    }
    Playing { mesh, own: pose::animation(l, mesh), retargeted: None, serial: 0 }
}

/// Every motion read and retargeting made, let go.
pub fn forget() {
    MOTIONS.lock().unwrap_or_else(PoisonError::into_inner).clear();
    RETARGETINGS.lock().unwrap_or_else(PoisonError::into_inner).kept.clear();
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::*;

    #[test]
    fn a_name_in_shift_jis_is_read() {
        assert_eq!(vmd_text(b"\x8D\xB6\x98\x72\0\xFD\xFD"), "\u{5DE6}\u{8155}");
        assert_eq!(vmd_text(b"\x83\x5A\x83\x93\x83\x5E\x81\x5B"), "\u{30BB}\u{30F3}\u{30BF}\u{30FC}");
        assert_eq!((vmd_text(b"camera 1"), vmd_text(b"\0\0"), vmd_text(b"")), ("camera 1".into(), String::new(), String::new()));
        // Its room ended in the middle of a letter.
        assert_eq!(vmd_text(b"\x8D\xB6\x98"), "\u{5DE6}");
    }
}
