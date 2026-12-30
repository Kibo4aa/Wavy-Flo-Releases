//! What moves in a model's tree: its animations sampled, every node's place
//! from those above it, its shapes' weights, and the humanoid bones VRM names
//! (also as Mixamo and the bones' own names spell them).

use std::collections::HashMap;
use std::sync::LazyLock;

use super::math::{v3, Mat4, Quat, V3};
use super::{Channel, Clip, Node, Rig};

/// The nodes in an order where each comes after the one above it; a node in a
/// loop (which no file should have), and those under it, are left out.
pub fn order(rig: &mut Rig) {
    let count = rig.nodes.len();
    let mut below = vec![Vec::new(); count];
    for (i, n) in rig.nodes.iter().enumerate() {
        if n.parent >= 0 && (n.parent as usize) < count {
            below[n.parent as usize].push(i as i32);
        }
    }
    rig.order = (0..count as i32).filter(|&i| rig.nodes[i as usize].parent < 0).collect();
    let mut k = 0;
    while k < rig.order.len() {
        let at = rig.order[k] as usize;
        rig.order.extend_from_slice(&below[at]);
        k += 1;
    }
}

/// A channel's `out.len()` numbers `seconds` in: held before its first key and
/// after its last, between them as it says -- straight (a turn the short way
/// round), in steps, or along a cubic spline. False (and nothing written) for a
/// channel with no keys, or fewer numbers than that.
pub fn sample_values(channel: &Channel, seconds: f64, out: &mut [f32]) -> bool {
    let times = &channel.times;
    let keys = times.len();
    let width = out.len();
    let (per_key, middle) = if channel.interpolation == 2 { (3, 1) } else { (1, 0) };
    if keys == 0 || width == 0 || channel.values.len() < keys * per_key * width {
        return false;
    }
    let value = |key: usize, part: usize, k: usize| channel.values[(key * per_key + part) * width + k];
    if keys == 1 || seconds <= f64::from(times[0]) || seconds >= f64::from(times[keys - 1]) {
        let key = if keys == 1 || seconds <= f64::from(times[0]) { 0 } else { keys - 1 };
        for (k, o) in out.iter_mut().enumerate() {
            *o = value(key, middle, k);
        }
        return true;
    }
    let at = seconds as f32;
    let a = times.partition_point(|&t| t <= at).saturating_sub(1).min(keys - 2);
    let b = a + 1;
    let span = times[b] - times[a];
    let f = if span > 0.0 { (((seconds - f64::from(times[a])) / f64::from(span)) as f32).clamp(0.0, 1.0) } else { 0.0 };
    if channel.interpolation == 1 {
        for (k, o) in out.iter_mut().enumerate() {
            *o = value(a, 0, k);
        }
    } else if channel.interpolation == 2 {
        let (f2, f3) = (f * f, f * f * f);
        let h00 = 2.0 * f3 - 3.0 * f2 + 1.0;
        let h10 = f3 - 2.0 * f2 + f;
        let h01 = -2.0 * f3 + 3.0 * f2;
        let h11 = f3 - f2;
        for (k, o) in out.iter_mut().enumerate() {
            *o = h00 * value(a, 1, k) + h10 * span * value(a, 2, k) + h01 * value(b, 1, k) + h11 * span * value(b, 0, k);
        }
    } else if channel.path == 1 && width == 4 {
        let from = Quat::new(value(a, 0, 3), value(a, 0, 0), value(a, 0, 1), value(a, 0, 2));
        let to = Quat::new(value(b, 0, 3), value(b, 0, 0), value(b, 0, 1), value(b, 0, 2));
        let q = Quat::slerp(from.normalized(), to.normalized(), f);
        out.copy_from_slice(&[q.x, q.y, q.z, q.w]);
    } else {
        for (k, o) in out.iter_mut().enumerate() {
            *o = value(a, 0, k) + (value(b, 0, k) - value(a, 0, k)) * f;
        }
    }
    true
}

/// A node's place, turn or size `seconds` into its channel.
fn sample_channel(channel: &Channel, seconds: f64, node: &mut Node) {
    if !(0..=2).contains(&channel.path) {
        return;
    }
    let mut out = [0.0, 0.0, 0.0, 1.0];
    let width = if channel.path == 1 { 4 } else { 3 };
    if !sample_values(channel, seconds, &mut out[..width]) {
        return;
    }
    match channel.path {
        0 => node.translation = v3(out[0], out[1], out[2]),
        1 => node.rotation = Quat::new(out[3], out[0], out[1], out[2]).normalized(),
        _ => node.scale = v3(out[0], out[1], out[2]),
    }
}

/// Every node's own matrix, and its parts: as the file has them, or `seconds`
/// into `clip`; with the bones `turns` turns (one a bone, in the layer's axes)
/// turned so, each about the model's own axes as it stands in the file, at the
/// bone, carried by the nodes above it. `only`: just the nodes it marks.
pub fn locals(
    rig: &Rig,
    clip: Option<&Clip>,
    seconds: f64,
    turns: Option<&[Quat]>,
    now: &mut Vec<Node>,
    out: &mut Vec<Mat4>,
    only: Option<&[bool]>,
) {
    now.clone_from(&rig.nodes);
    let wanted = |node: usize| only.is_none_or(|o| o.get(node).copied().unwrap_or(false));
    if let Some(clip) = clip {
        for channel in &clip.channels {
            let node = channel.node;
            if node >= 0 && (node as usize) < now.len() && wanted(node as usize) {
                sample_channel(channel, seconds, &mut now[node as usize]);
            }
        }
    }
    out.resize(now.len(), Mat4::IDENTITY);
    for (i, n) in now.iter().enumerate() {
        if !wanted(i) {
            continue;
        }
        out[i] = if n.by_matrix { n.matrix } else { Mat4::trs(n.translation, n.rotation, n.scale) };
    }
    let Some(turns) = turns else { return };
    for (q, bone) in turns.iter().zip(&rig.bones) {
        let node = bone.node;
        if node < 0 || node as usize >= now.len() || !wanted(node as usize) || q.is_identity() {
            continue;
        }
        // The layer's axes to the file's: half a turn about x (glTF, VRM 1.0)
        // or about z (VRM 0.x), each its own undoing.
        let in_file = if rig.turned_round { Quat::new(q.w, -q.x, -q.y, q.z) } else { Quat::new(q.w, q.x, -q.y, -q.z) };
        // Into the bone's own axes as it stands, so that it turns about the
        // model's: rest^-1 * turn * rest, on the right of its own matrix.
        let by = Mat4::rotation((bone.rest.conjugated() * in_file * bone.rest).normalized());
        out[node as usize] = out[node as usize].mul(&by);
    }
}

/// Every node's place from the nodes' own matrices, parents first; `only`:
/// just the nodes it marks, each one's parents marked too.
pub fn compose_worlds(rig: &Rig, now: &[Node], own: &[Mat4], world: &mut Vec<Mat4>, only: Option<&[bool]>) {
    world.clear();
    world.resize(now.len(), Mat4::IDENTITY);
    for &i in &rig.order {
        let i = i as usize;
        if only.is_some_and(|o| !o.get(i).copied().unwrap_or(false)) {
            continue;
        }
        let parent = now[i].parent;
        world[i] = if parent >= 0 { world[parent as usize].mul(&own[i]) } else { own[i] };
    }
}

/// Every node's place: as the file has them, or `seconds` into `clip`, with
/// the bones `turns` turns turned so.
pub fn worlds(rig: &Rig, clip: Option<&Clip>, seconds: f64, turns: Option<&[Quat]>) -> Vec<Mat4> {
    let (mut now, mut own, mut world) = (Vec::new(), Vec::new(), Vec::new());
    locals(rig, clip, seconds, turns, &mut now, &mut own, None);
    compose_worlds(rig, &now, &own, &mut world, None);
    world
}

/// The turn in a node's world matrix, its sizes taken out.
pub fn world_turn(w: &Mat4) -> Quat {
    let mut r = [[0.0f32; 3]; 3];
    for k in 0..3 {
        let axis = v3(w.m[0][k], w.m[1][k], w.m[2][k]);
        let length = axis.length();
        if !(length > 1e-12) || !length.is_finite() {
            return Quat::IDENTITY;
        }
        let axis: V3 = axis / length;
        r[0][k] = axis.x;
        r[1][k] = axis.y;
        r[2][k] = axis.z;
    }
    Quat::from_rotation(r).normalized()
}

/// Every shape's weight: as the file has them, or `seconds` into `clip` -- its
/// weights, and a motion's expressions weighed in (what those touch kept 0..1).
pub fn shape_weights(rig: &Rig, clip: Option<&Clip>, seconds: f64) -> Vec<f32> {
    let mut weights = rig.shape_rest.clone();
    let Some(clip) = clip else { return weights };
    let mut touched: Vec<bool> = Vec::new();
    for channel in &clip.channels {
        if channel.path == 4 {
            let mut weight = [0.0];
            let named = usize::try_from(channel.first_shape).ok().and_then(|k| rig.expressions.get(k));
            let Some(named) = named else { continue };
            if !sample_values(channel, seconds, &mut weight) || !weight[0].is_finite() || weight[0] == 0.0 {
                continue;
            }
            let whole = if named.binary { f32::from(u8::from(weight[0] > 0.5)) } else { weight[0].clamp(0.0, 1.0) };
            if touched.is_empty() {
                touched = vec![false; weights.len()];
            }
            for &(shape, share) in &named.shapes {
                if shape >= 0 && (shape as usize) < weights.len() {
                    weights[shape as usize] += whole * share;
                    touched[shape as usize] = true;
                }
            }
            continue;
        }
        let (first, many) = (channel.first_shape, channel.shape_count);
        if channel.path != 3 || first < 0 || many <= 0 || (first + many) as usize > weights.len() {
            continue;
        }
        let mut now = vec![0.0; many as usize];
        if sample_values(channel, seconds, &mut now) {
            weights[first as usize..(first + many) as usize].copy_from_slice(&now);
        }
    }
    for (w, _) in weights.iter_mut().zip(&touched).filter(|(_, &t)| t) {
        *w = w.clamp(0.0, 1.0);
    }
    weights
}

// ---- The humanoid bones ----------------------------------------------------------

/// A humanoid's bones as VRM 1.0 names them, in the order a body is worked.
pub fn human_bone_order() -> &'static [String] {
    static ORDER: LazyLock<Vec<String>> = LazyLock::new(|| {
        let mut o: Vec<String> =
            ["hips", "spine", "chest", "upperChest", "neck", "head", "leftEye", "rightEye", "jaw"].map(String::from).to_vec();
        for side in ["left", "right"] {
            o.extend(["Shoulder", "UpperArm", "LowerArm", "Hand"].map(|p| format!("{side}{p}")));
        }
        for side in ["left", "right"] {
            o.extend(["UpperLeg", "LowerLeg", "Foot", "Toes"].map(|p| format!("{side}{p}")));
        }
        for side in ["left", "right"] {
            for finger in ["Thumb", "Index", "Middle", "Ring", "Little"] {
                let joints = if finger == "Thumb" { ["Metacarpal", "Proximal", "Distal"] } else { ["Proximal", "Intermediate", "Distal"] };
                o.extend(joints.map(|j| format!("{side}{finger}{j}")));
            }
        }
        o
    });
    &ORDER
}

/// Where a bone comes in that order; past every one for what is no bone.
pub fn human_bone_rank(id: &str) -> usize {
    human_bone_order().iter().position(|b| b == id).unwrap_or(human_bone_order().len())
}

/// A humanoid bone's parent as VRM 1.0 has it ("leftUpperArm" hangs from
/// "leftShoulder"); "" for the hips, and for what is no bone.
pub fn human_bone_parent(id: &str) -> &'static str {
    static PARENTS: LazyLock<HashMap<String, String>> = LazyLock::new(|| {
        let mut p: HashMap<String, String> = [
            ("spine", "hips"),
            ("chest", "spine"),
            ("upperChest", "chest"),
            ("neck", "upperChest"),
            ("head", "neck"),
            ("leftEye", "head"),
            ("rightEye", "head"),
            ("jaw", "head"),
        ]
        .map(|(a, b)| (a.to_string(), b.to_string()))
        .into_iter()
        .collect();
        for side in ["left", "right"] {
            let s = |part: &str| format!("{side}{part}");
            p.insert(s("UpperLeg"), "hips".into());
            p.insert(s("LowerLeg"), s("UpperLeg"));
            p.insert(s("Foot"), s("LowerLeg"));
            p.insert(s("Toes"), s("Foot"));
            p.insert(s("Shoulder"), "upperChest".into());
            p.insert(s("UpperArm"), s("Shoulder"));
            p.insert(s("LowerArm"), s("UpperArm"));
            p.insert(s("Hand"), s("LowerArm"));
            p.insert(s("ThumbMetacarpal"), s("Hand"));
            p.insert(s("ThumbProximal"), s("ThumbMetacarpal"));
            p.insert(s("ThumbDistal"), s("ThumbProximal"));
            for finger in ["Index", "Middle", "Ring", "Little"] {
                let f = |part: &str| format!("{side}{finger}{part}");
                p.insert(f("Proximal"), s("Hand"));
                p.insert(f("Intermediate"), f("Proximal"));
                p.insert(f("Distal"), f("Intermediate"));
            }
        }
        p
    });
    PARENTS.get(id).map_or("", String::as_str)
}

/// "leftUpperArm" as the controls name it: "Left Upper Arm".
pub fn human_bone_name(id: &str) -> String {
    let mut out = String::new();
    let mut before: Option<char> = None;
    for ch in id.chars() {
        if before.is_some_and(|b| !b.is_uppercase()) && ch.is_uppercase() {
            out.push(' ');
        }
        match before {
            None => out.extend(ch.to_uppercase()),
            Some(_) => out.push(ch),
        }
        before = Some(ch);
    }
    out
}

/// The parts of a body its bones belong to (ModelPoseParts).
pub mod part {
    pub const HEAD: i32 = 1;
    pub const BODY: i32 = 2;
    pub const SHOULDERS: i32 = 4;
    pub const ARMS: i32 = 8;
    pub const HANDS: i32 = 16;
    pub const LEGS: i32 = 32;
    pub const EYES: i32 = 64;
    pub const FINGERS: i32 = 128;
}

/// Which part of a body a bone is; 0 for one VRM does not name.
pub fn human_bone_part(id: &str) -> i32 {
    if !human_bone_order().iter().any(|b| b == id) {
        return 0;
    }
    match id {
        "neck" | "head" | "jaw" => part::HEAD,
        "hips" | "spine" | "chest" | "upperChest" => part::BODY,
        _ if id.ends_with("Shoulder") => part::SHOULDERS,
        _ if id.ends_with("UpperArm") || id.ends_with("LowerArm") => part::ARMS,
        _ if id.ends_with("Hand") => part::HANDS,
        _ if id.ends_with("Leg") || id.ends_with("Foot") || id.ends_with("Toes") => part::LEGS,
        _ if id.ends_with("Eye") => part::EYES,
        _ => part::FINGERS,
    }
}

/// A node's name as a humanoid bone's id: Mixamo's names ("mixamorig:LeftForeArm",
/// "mixamorig1_Head"), or a bone's own in any case, spaced or not ("Head",
/// "Left Upper Arm"); None for any other.
pub fn human_bone_id(name: &str) -> Option<&'static str> {
    static KNOWN: LazyLock<HashMap<String, String>> = LazyLock::new(|| {
        let mut m: HashMap<String, String> = [
            ("hips", "hips"),
            ("spine", "spine"),
            ("spine1", "chest"),
            ("spine2", "upperChest"),
            ("neck", "neck"),
            ("head", "head"),
        ]
        .map(|(a, b)| (a.to_string(), b.to_string()))
        .into_iter()
        .collect();
        for side in ["left", "right"] {
            for (theirs, ours) in [
                ("shoulder", "Shoulder"),
                ("arm", "UpperArm"),
                ("forearm", "LowerArm"),
                ("hand", "Hand"),
                ("upleg", "UpperLeg"),
                ("leg", "LowerLeg"),
                ("foot", "Foot"),
                ("toebase", "Toes"),
                ("eye", "Eye"),
            ] {
                m.insert(format!("{side}{theirs}"), format!("{side}{ours}"));
            }
            for (theirs, ours) in [("thumb", "Thumb"), ("index", "Index"), ("middle", "Middle"), ("ring", "Ring"), ("pinky", "Little")] {
                let thumb = ours == "Thumb";
                m.insert(format!("{side}hand{theirs}1"), format!("{side}{ours}{}", if thumb { "Metacarpal" } else { "Proximal" }));
                m.insert(format!("{side}hand{theirs}2"), format!("{side}{ours}{}", if thumb { "Proximal" } else { "Intermediate" }));
                m.insert(format!("{side}hand{theirs}3"), format!("{side}{ours}Distal"));
            }
        }
        for id in human_bone_order() {
            m.insert(id.to_lowercase(), id.clone());
        }
        m
    });
    let mut name = name.trim();
    if name.contains(':') {
        name = name.rsplit(':').next().unwrap_or("");
    }
    if name.get(..9).is_some_and(|p| p.eq_ignore_ascii_case("mixamorig")) {
        let rest = name[9..].trim_start_matches(|c: char| c.is_ascii_digit());
        if let Some(after) = rest.strip_prefix('_') {
            name = after;
        }
    }
    let key: String = name.to_lowercase().chars().filter(|&c| c != ' ' && c != '_').collect();
    KNOWN.get(&key).map(String::as_str)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bones_by_name() {
        assert_eq!(human_bone_id("mixamorig:LeftForeArm"), Some("leftLowerArm"));
        assert_eq!(human_bone_id("mixamorig1_Head"), Some("head"));
        assert_eq!(human_bone_id("Left Upper Arm"), Some("leftUpperArm"));
        assert_eq!(human_bone_id("mixamorig:RightHandPinky1"), Some("rightLittleProximal"));
        assert_eq!(human_bone_id("Armature"), None);
        assert_eq!(human_bone_name("leftUpperArm"), "Left Upper Arm");
        assert_eq!(human_bone_part("rightThumbDistal"), part::FINGERS);
        assert_eq!(human_bone_part("rightUpperLeg"), part::LEGS);
        assert_eq!(human_bone_parent("leftUpperArm"), "leftShoulder");
        assert_eq!(human_bone_order().len(), 55);
    }

    /// A turn keyed at 0 and 1 s comes half way; a cubic holds its ends.
    #[test]
    fn keys_sampled() {
        let turn = Channel {
            node: 0,
            path: 1,
            interpolation: 0,
            times: vec![0.0, 1.0],
            values: vec![0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 1.0, 0.0],
            ..Channel::default()
        };
        let mut out = [0.0; 4];
        assert!(sample_values(&turn, 0.5, &mut out));
        let q = Quat::new(out[3], out[0], out[1], out[2]);
        assert!((q.rotate(V3::X) - V3::Y).length() < 1e-5, "half of 180 degrees about z");
        let spline = Channel { interpolation: 2, path: 0, times: vec![0.0, 2.0], values: vec![0.0, 1.0, 0.0, 0.0, 3.0, 0.0], ..Channel::default() };
        let mut one = [0.0];
        assert!(sample_values(&spline, 5.0, &mut one) && one[0] == 3.0);
        assert!(sample_values(&spline, 1.0, &mut one) && one[0] == 2.0);
    }
}
