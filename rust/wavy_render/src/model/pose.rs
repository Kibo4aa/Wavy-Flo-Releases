//! A model posed at a layer's frame (poseModelLayer): its animation or Motion,
//! its shapes (the layer's sliders), its bones (the layer's Angle Controls,
//! Breathing, Idle Sway), its eyes following the camera or a layer, and its
//! springs swung on top.

use rayon::prelude::*;
use wavy_core::edit::{expression_control_curve, expression_controls, ExpressionControl};
use wavy_core::project::frame::Frames;
use wavy_core::project::matrix::Matrix4;
use wavy_core::project::{slot, Layer};
use wavy_core::sway::noise::{fbm1, hash32};

use super::math::{v3, Mat4, Quat, V3};
use super::{fit, motion, rig as tree, setting, springs, text_setting, Clip, Expression, LookRange, Mesh, Rig};

/// A model's points, their normals and the outline's directions, posed.
#[derive(Clone, Default)]
pub struct Posed {
    pub positions: Vec<V3>,
    pub normals: Vec<V3>,
    pub rounded: Vec<V3>,
}

// ---- What plays, and its shapes -------------------------------------------------

/// The layer's chosen clip of the file's animations; -1 for none.
pub fn animation(l: &Layer, mesh: &Mesh) -> i32 {
    let chosen = setting(l, "animation");
    let clip = if chosen.is_finite() { chosen.clamp(-1.0, 1e6).round() as i32 } else { -1 };
    if clip >= 0 && (clip as usize) < mesh.rig.clips.len() {
        clip
    } else {
        -1
    }
}

/// Where in a clip the layer is `t` frames in: from its Start, at its Speed,
/// round again (Loop) or held at its end.
pub fn played_seconds(l: &Layer, played: &Clip, t: f64, fps: i32) -> f64 {
    let length = played.last - played.first;
    let mut into = setting(l, "animationStart") + t / f64::from(fps.max(1)) * setting(l, "animationSpeed") / 100.0;
    if !into.is_finite() {
        into = 0.0;
    }
    if !(length > 0.0) {
        return played.first;
    }
    if setting(l, "animationLoop") >= 0.5 {
        into %= length;
        if into < 0.0 {
            into += length;
        }
    } else {
        into = into.clamp(0.0, length);
    }
    played.first + into
}

/// QString::simplified, lowercased, for names compared without case.
fn folded(name: &str) -> String {
    name.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase()
}

/// A layer control's curve read at `t`: None when it has none.
fn control_value(f: &Frames, li: usize, control: &ExpressionControl, part: &str, t: f64) -> Option<f64> {
    let l = &f.scene.layers[li];
    let curve = l.find_extra(&expression_control_curve(&control.uid, part))?;
    Some(f.value(li, curve as i32, t))
}

/// Every shape's weight: the file's, what plays, and the layer's sliders (100 a
/// whole one: one named as an expression adds each of its shapes by its weight
/// in it, one named as a shape adds it; what they touch stays 0..1).
pub fn shape_weights(f: &Frames, li: usize, mesh: &Mesh, t: f64, clip: Option<&Clip>, seconds: f64) -> Vec<f32> {
    let rig = &mesh.rig;
    let mut weights = tree::shape_weights(rig, clip, seconds);
    if weights.is_empty() {
        return weights;
    }
    let mut touched: Vec<bool> = Vec::new();
    for control in expression_controls(&f.scene.layers[li]) {
        if control.kind != "slider" {
            continue;
        }
        let amount = control_value(f, li, &control, "Slider", t).map_or(0.0, |v| v / 100.0);
        if !amount.is_finite() || amount == 0.0 {
            continue;
        }
        if touched.is_empty() {
            touched = vec![false; weights.len()];
        }
        let name = control.name.to_str().to_lowercase();
        if let Some(named) = rig.expressions.iter().find(|e| e.name.to_lowercase() == name) {
            let whole = expression_whole(named, amount);
            for &(shape, share) in &named.shapes {
                if shape >= 0 && (shape as usize) < weights.len() {
                    weights[shape as usize] += whole * share;
                    touched[shape as usize] = true;
                }
            }
            continue;
        }
        for (k, shape) in rig.shapes.iter().enumerate().take(weights.len()) {
            if shape.name.to_lowercase() == name {
                weights[k] += amount as f32;
                touched[k] = true;
            }
        }
    }
    for (w, _) in weights.iter_mut().zip(&touched).filter(|(_, &t)| t) {
        *w = w.clamp(0.0, 1.0);
    }
    weights
}

fn expression_whole(named: &Expression, weight: f64) -> f32 {
    if named.binary {
        f32::from(u8::from(weight > 0.5))
    } else {
        weight.clamp(0.0, 1.0) as f32
    }
}

/// The names the layer's sliders go by: the expressions', else the shapes'.
pub fn slider_names(mesh: &Mesh) -> Vec<String> {
    if !mesh.rig.expressions.is_empty() {
        return mesh.rig.expressions.iter().map(|e| e.name.clone()).collect();
    }
    let mut names: Vec<String> = Vec::new();
    for shape in &mesh.rig.shapes {
        if !names.iter().any(|n| n.to_lowercase() == shape.name.to_lowercase()) {
            names.push(shape.name.clone());
        }
    }
    names
}

// ---- Bones turned -------------------------------------------------------------

/// The names of the bones in `parts` (rig::part), as the controls name them.
pub fn pose_bones(mesh: &Mesh, parts: i32) -> Vec<String> {
    mesh.rig.bones.iter().filter(|b| tree::human_bone_part(&b.id) & parts != 0).map(|b| b.name.clone()).collect()
}

/// The turn about Z that brings a T-posed avatar's arm down to 70 degrees
/// below level (the left arm's; the right's the other way); 0 when it has none.
pub fn arms_down_turn(mesh: &Mesh, left: bool) -> f64 {
    let side = if left { "left" } else { "right" };
    let bone = |part: &str| mesh.rig.bones.iter().find(|b| b.id == format!("{side}{part}"));
    let (Some(upper), Some(lower)) = (bone("UpperArm"), bone("LowerArm").or_else(|| bone("Hand"))) else { return 0.0 };
    // Out from the body, as it faces the camera (its left on the right), and
    // down, y going down.
    let along = lower.at - upper.at;
    let out = if left { f64::from(along.x) } else { -f64::from(along.x) };
    let down = f64::from(along.y);
    if !(out.hypot(down) > 1e-9) {
        return 0.0;
    }
    let droop = down.atan2(out) * 57.29577951308232;
    let turn = (70.0 - droop).clamp(-180.0, 180.0);
    if left {
        turn
    } else {
        -turn
    }
}

/// One of the layer's Angle Controls that turns a bone: which bone, about which
/// axis, and its curve.
#[derive(Clone, Copy, Debug)]
pub struct BoneDriver {
    pub bone: usize,
    pub axis: usize,
    pub curve: usize,
}

/// The layer's Angle Controls named after a bone and an axis: "Head Y", "Left
/// Upper Arm Z Rotation".
pub fn bone_drivers(l: &Layer, rig: &Rig) -> Vec<BoneDriver> {
    let mut drivers = Vec::new();
    if rig.bones.is_empty() {
        return drivers;
    }
    for control in expression_controls(l) {
        if control.kind != "angle" {
            continue;
        }
        let mut name = folded(&control.name.to_str());
        if let Some(short) = name.strip_suffix(" rotation") {
            name = short.to_string();
        }
        let chars: Vec<char> = name.chars().collect();
        if chars.len() < 3 || chars[chars.len() - 2] != ' ' {
            continue;
        }
        let axis = match chars[chars.len() - 1] {
            'x' => 0,
            'y' => 1,
            'z' => 2,
            _ => continue,
        };
        let bone_name: String = chars[..chars.len() - 2].iter().collect();
        let Some(bone) = rig.bones.iter().position(|b| b.name.to_lowercase() == bone_name) else { continue };
        if let Some(curve) = l.find_extra(&expression_control_curve(&control.uid, "Angle")) {
            drivers.push(BoneDriver { bone, axis, curve });
        }
    }
    drivers
}

/// X first, then Y, then Z, as a 3D layer turns.
fn turn_of(a: [f64; 3]) -> Quat {
    Quat::from_axis_angle(V3::Z, a[2] as f32) * Quat::from_axis_angle(V3::Y, a[1] as f32) * Quat::from_axis_angle(V3::X, a[0] as f32)
}

/// The bones' turns at layer time `t`; empty when none turns.
pub fn turns_from(f: &Frames, li: usize, drivers: &[BoneDriver], bones: usize, t: f64) -> Vec<Quat> {
    let mut angles: Vec<[f64; 3]> = Vec::new();
    for driver in drivers {
        let degrees = f.value(li, driver.curve as i32, t);
        if !degrees.is_finite() || degrees == 0.0 || driver.bone >= bones {
            continue;
        }
        if angles.is_empty() {
            angles = vec![[0.0; 3]; bones];
        }
        angles[driver.bone][driver.axis] += degrees;
    }
    angles.into_iter().map(turn_of).collect()
}

/// A humanoid breathing and swaying where it stands, of its own: how much of
/// each, and its bones by part.
#[derive(Clone, Debug, Default)]
pub struct Idle {
    /// 1 is 100 percent.
    pub breathing: f64,
    pub rate: f64,
    pub sway: f64,
    pub seed: u32,
    pub fps: f64,
    torso: Vec<usize>,
    top: Vec<usize>,
    /// The model's left, then its right.
    shoulders: [i32; 2],
    arms: [i32; 2],
}

pub fn idle_of(l: &Layer, rig: &Rig, fps: i32) -> Idle {
    let mut m = Idle { rate: 15.0, fps: 30.0, shoulders: [-1; 2], arms: [-1; 2], ..Idle::default() };
    if rig.bones.is_empty() {
        return m;
    }
    let percent = |name: &str| {
        let v = setting(l, name);
        if v.is_finite() {
            v.clamp(0.0, 200.0) / 100.0
        } else {
            0.0
        }
    };
    m.breathing = percent("breathing");
    m.sway = percent("idleSway");
    if !(m.breathing > 0.0) && !(m.sway > 0.0) {
        return m;
    }
    m.rate = breath_rate(l);
    m.seed = setting(l, "idleSeed").round().clamp(0.0, 99999.0) as u32;
    m.fps = f64::from(fps.clamp(1, 1000));
    for (b, bone) in rig.bones.iter().enumerate() {
        match bone.id.as_str() {
            "spine" | "chest" | "upperChest" => m.torso.push(b),
            "neck" | "head" => m.top.push(b),
            "leftShoulder" => m.shoulders[0] = b as i32,
            "rightShoulder" => m.shoulders[1] = b as i32,
            "leftUpperArm" => m.arms[0] = b as i32,
            "rightUpperArm" => m.arms[1] = b as i32,
            _ => {}
        }
    }
    m
}

fn breath_rate(l: &Layer) -> f64 {
    let rate = setting(l, "breathRate");
    if rate.is_finite() {
        rate.clamp(2.0, 60.0)
    } else {
        15.0
    }
}

/// How far a breath has filled the body `seconds` in: 0 out .. 1 in, drawn in
/// over the first 0.4 of each breath and let out over the rest, eased at both
/// ends.
fn breath_in(seconds: f64, per_minute: f64) -> f64 {
    let u = seconds * per_minute / 60.0;
    if !u.is_finite() {
        return 0.0;
    }
    let u = u - u.floor();
    let eased = |x: f64| x * x * (3.0 - 2.0 * x);
    if u < 0.4 {
        eased(u / 0.4)
    } else {
        1.0 - eased((u - 0.4) / 0.6)
    }
}

pub fn breath_in_at(l: &Layer, t: f64, fps: i32) -> f64 {
    breath_in(t / f64::from(fps.clamp(1, 1000)), breath_rate(l))
}

/// Adds a body's breathing and swaying `t` frames into its layer to `turns`
/// (one a bone; made when empty and something turns), on top of what they
/// turn.
pub fn add_idle_turns(m: &Idle, t: f64, bones: usize, turns: &mut Vec<Quat>) {
    if (!(m.breathing > 0.0) && !(m.sway > 0.0)) || bones == 0 || !t.is_finite() {
        return;
    }
    let seconds = t / m.fps;
    let mut angles = vec![[0.0f64; 3]; bones];
    let mut any = false;
    let mut add = |bone: i32, x: f64, y: f64, z: f64| {
        if bone < 0 || bone as usize >= bones || (x == 0.0 && y == 0.0 && z == 0.0) {
            return;
        }
        let a = &mut angles[bone as usize];
        a[0] += x;
        a[1] += y;
        a[2] += z;
        any = true;
    };
    let torso_share = if m.torso.is_empty() { 0.0 } else { 1.0 / m.torso.len() as f64 };
    let top_share = if m.top.is_empty() { 0.0 } else { 1.0 / m.top.len() as f64 };
    // A breath: the chest leans back a little, the head kept level against it;
    // the shoulders rise, the arms hanging on below them.
    let filled = m.breathing * breath_in(seconds, m.rate);
    if filled > 0.0 {
        let lean = -2.4 * filled;
        for &b in &m.torso {
            add(b as i32, lean * torso_share, 0.0, 0.0);
        }
        if !m.torso.is_empty() {
            for &b in &m.top {
                add(b as i32, -0.85 * lean * top_share, 0.0, 0.0);
            }
        }
        if m.shoulders[0] >= 0 && m.shoulders[1] >= 0 {
            add(m.shoulders[0], 0.0, 0.0, -5.0 * filled);
            add(m.shoulders[1], 0.0, 0.0, 5.0 * filled);
            add(m.arms[0], 0.0, 0.0, 3.0 * filled);
            add(m.arms[1], 0.0, 0.0, -3.0 * filled);
        } else {
            add(m.arms[0], 0.0, 0.0, -2.0 * filled);
            add(m.arms[1], 0.0, 0.0, 2.0 * filled);
        }
    }
    // Swaying: slow wanders, each its own, the head's quicker than the body's;
    // the head and the arms kept upright against the body's roll.
    if m.sway > 0.0 {
        let wander = |k: u32, speed: f64| {
            let seed = hash32(m.seed.wrapping_mul(0x9E37_79B9).wrapping_add(k.wrapping_mul(0x85EB_CA6B)).wrapping_add(0x1D1E));
            fbm1(seconds * speed + 37.0 * f64::from(k), seed, 0)
        };
        let roll = 2.2 * m.sway * wander(0, 0.16);
        let yaw = 2.6 * m.sway * wander(1, 0.13);
        let pitch = m.sway * wander(2, 0.11);
        for &b in &m.torso {
            add(b as i32, pitch * torso_share, yaw * torso_share, roll * torso_share);
        }
        let body_roll = if m.torso.is_empty() { 0.0 } else { roll };
        let head_pitch = 2.5 * m.sway * wander(3, 0.19);
        let head_yaw = 4.0 * m.sway * wander(4, 0.23);
        let head_roll = 2.5 * m.sway * wander(5, 0.21) - 0.7 * body_roll;
        for &b in &m.top {
            add(b as i32, head_pitch * top_share, head_yaw * top_share, head_roll * top_share);
        }
        add(m.arms[0], 0.0, 0.0, 1.2 * m.sway * wander(6, 0.17) - 0.8 * body_roll);
        add(m.arms[1], 0.0, 0.0, 1.2 * m.sway * wander(7, 0.17) - 0.8 * body_roll);
    }
    if !any {
        return;
    }
    if turns.is_empty() {
        turns.resize(bones, Quat::IDENTITY);
    }
    for (turn, a) in turns.iter_mut().zip(&angles) {
        if *a != [0.0; 3] {
            *turn = turn_of(*a) * *turn;
        }
    }
}

/// The bones' turns at layer time `t`: the Angle Controls', and breathing and
/// swaying.
pub fn bone_turns(f: &Frames, li: usize, mesh: &Mesh, t: f64) -> Vec<Quat> {
    let l = &f.scene.layers[li];
    let drivers = bone_drivers(l, &mesh.rig);
    let mut turns = turns_from(f, li, &drivers, mesh.rig.bones.len(), t);
    add_idle_turns(&idle_of(l, &mesh.rig, f.scene.fps), t, mesh.rig.bones.len(), &mut turns);
    turns
}

// ---- The points ---------------------------------------------------------------

fn unit_length(v: V3) -> V3 {
    let length = v.length();
    if length > 0.0 && length.is_finite() {
        v / length
    } else {
        v
    }
}

/// A model posed from every node's place, its shapes at `shapes` (None: as the
/// file stands).
fn pose_from(mesh: &Mesh, world: &[Mat4], shapes: Option<&[f32]>) -> Posed {
    let rig = &mesh.rig;
    let points = rig.local.len();
    // Its shapes at their weights now: its points and normals moved from where
    // the file stands by how far each weight is from the file's.
    let mut own_points = std::borrow::Cow::Borrowed(&rig.local);
    let mut own_normals = std::borrow::Cow::Borrowed(&rig.local_normals);
    if let Some(now) = shapes.filter(|_| !rig.shapes.is_empty()) {
        let count = rig.shapes.len().min(rig.shape_rest.len()).min(now.len());
        if (0..count).any(|k| now[k] != rig.shape_rest[k]) {
            let mut shaped = rig.local.clone();
            let mut shaped_normals = rig.local_normals.clone();
            for (k, shape) in rig.shapes.iter().enumerate().take(count) {
                let by = now[k] - rig.shape_rest[k];
                if by == 0.0 || !by.is_finite() {
                    continue;
                }
                let entries = shape.points.len().min(shape.normals_at.len()).min(shape.moves.len()).min(shape.turns.len());
                for j in 0..entries {
                    let (point, normal) = (shape.points[j], shape.normals_at[j]);
                    if let Some(p) = usize::try_from(point).ok().and_then(|p| shaped.get_mut(p)) {
                        *p += by * shape.moves[j];
                    }
                    if let Some(n) = usize::try_from(normal).ok().and_then(|n| shaped_normals.get_mut(n)) {
                        *n += by * shape.turns[j];
                    }
                }
            }
            own_points = std::borrow::Cow::Owned(shaped);
            own_normals = std::borrow::Cow::Owned(shaped_normals);
        }
    }
    // Each slot's matrix now, its top three rows.
    let slots: Vec<[f32; 12]> = rig
        .hooks
        .iter()
        .map(|hook| {
            let node = if hook.node >= 0 { world.get(hook.node as usize).copied().unwrap_or(Mat4::IDENTITY) } else { Mat4::IDENTITY };
            let now = node.mul(&hook.inverse_bind);
            let mut s = [0.0; 12];
            for r in 0..3 {
                s[r * 4..r * 4 + 4].copy_from_slice(&now.m[r]);
            }
            s
        })
        .collect();
    let round = rig.turned_round;
    let axes = move |x: f32, y: f32, z: f32| if round { v3(-x, -y, z) } else { v3(x, -y, -z) };
    // Per point: where it goes, and how its normals turn -- the cofactors of
    // its turn, signed by its determinant.
    let worked: Vec<(V3, [f32; 9])> = (0..points)
        .into_par_iter()
        .with_min_len(512)
        .map(|i| {
            let mut m = [0.0f32; 12];
            for k in 0..4 {
                let w = rig.weights[i][k];
                if w == 0.0 {
                    continue;
                }
                let hang = rig.hangs[i][k];
                match usize::try_from(hang).ok().and_then(|h| slots.get(h)) {
                    Some(from) => {
                        for (m, f) in m.iter_mut().zip(from) {
                            *m += w * f;
                        }
                    }
                    None => {
                        m[0] += w;
                        m[5] += w;
                        m[10] += w;
                    }
                }
            }
            let p = own_points[i];
            let at = axes(
                m[0] * p.x + m[1] * p.y + m[2] * p.z + m[3],
                m[4] * p.x + m[5] * p.y + m[6] * p.z + m[7],
                m[8] * p.x + m[9] * p.y + m[10] * p.z + m[11],
            );
            let mut cof = [
                m[5] * m[10] - m[6] * m[9],
                m[6] * m[8] - m[4] * m[10],
                m[4] * m[9] - m[5] * m[8],
                m[2] * m[9] - m[1] * m[10],
                m[0] * m[10] - m[2] * m[8],
                m[1] * m[8] - m[0] * m[9],
                m[1] * m[6] - m[2] * m[5],
                m[2] * m[4] - m[0] * m[6],
                m[0] * m[5] - m[1] * m[4],
            ];
            if m[0] * cof[0] + m[1] * cof[1] + m[2] * cof[2] < 0.0 {
                cof.iter_mut().for_each(|c| *c = -*c);
            }
            (at, cof)
        })
        .collect();
    let turned = |point: usize, v: V3| {
        let c = &worked[point].1;
        unit_length(axes(c[0] * v.x + c[1] * v.y + c[2] * v.z, c[3] * v.x + c[4] * v.y + c[5] * v.z, c[6] * v.x + c[7] * v.y + c[8] * v.z))
    };
    let normals: Vec<V3> = (0..mesh.normals.len())
        .into_par_iter()
        .with_min_len(512)
        .map(|n| {
            let point = rig.normal_owner.get(n).copied().unwrap_or(-1);
            match own_normals.get(n) {
                Some(&own) if point >= 0 && (point as usize) < points => turned(point as usize, own),
                _ => mesh.normals[n],
            }
        })
        .collect();
    let rounded: Vec<V3> = (0..mesh.rounded.len())
        .into_par_iter()
        .with_min_len(512)
        .map(|i| if i < rig.local_rounded.len() && i < points { turned(i, rig.local_rounded[i]) } else { mesh.rounded[i] })
        .collect();
    Posed { positions: worked.into_iter().map(|w| w.0).collect(), normals, rounded }
}

fn rigged(mesh: &Mesh) -> bool {
    let points = mesh.rig.local.len();
    points == mesh.positions.len() && mesh.rig.hangs.len() == points && mesh.rig.weights.len() == points
}

/// A model posed: `played` `seconds` in, its shapes at `shapes`, its bones
/// turned by `bones`. None when it stands as the file has it.
pub fn pose_playing(
    mesh: &Mesh,
    played: Option<&Clip>,
    seconds: f64,
    shapes: Option<&[f32]>,
    bones: Option<&[Quat]>,
) -> Option<Posed> {
    let rig = &mesh.rig;
    let turning = bones.is_some_and(|b| b.iter().take(rig.bones.len()).any(|q| !q.is_identity()));
    if (played.is_none() && !turning && (shapes.is_none() || rig.shapes.is_empty())) || !rigged(mesh) {
        return None;
    }
    let world = tree::worlds(rig, played, seconds, bones.filter(|_| turning));
    let from_clip = (shapes.is_none() && !rig.shapes.is_empty()).then(|| tree::shape_weights(rig, played, seconds));
    let shapes = shapes.or(from_clip.as_deref());
    Some(pose_from(mesh, &world, shapes))
}

/// A model posed from every node's place.
pub fn pose_worlds(mesh: &Mesh, worlds: &[Mat4], shapes: Option<&[f32]>) -> Option<Posed> {
    (worlds.len() == mesh.rig.nodes.len() && rigged(mesh)).then(|| pose_from(mesh, worlds, shapes))
}

// ---- Its eyes -----------------------------------------------------------------

/// How far a VRM avatar's eyes turn (degrees; an expression's weight) for a
/// target `degrees` off, 0 and up, as `range` says.
fn look_mapped(range: &LookRange, degrees: f64) -> f64 {
    let input = if range.input > 0.0 { f64::from(range.input) } else { 90.0 };
    let x = (degrees / input).clamp(0.0, 1.0);
    let mut y = x;
    let c = &range.curve;
    if c.len() >= 8 && c.len() % 4 == 0 {
        let keys = c.len() / 4;
        if x <= f64::from(c[0]) {
            y = f64::from(c[1]);
        } else if x >= f64::from(c[(keys - 1) * 4]) {
            y = f64::from(c[(keys - 1) * 4 + 1]);
        } else {
            for k in 0..keys - 1 {
                let (from, to) = (f64::from(c[k * 4]), f64::from(c[(k + 1) * 4]));
                if x > to {
                    continue;
                }
                let span = to - from;
                if !(span > 0.0) {
                    y = f64::from(c[(k + 1) * 4 + 1]);
                    break;
                }
                let u = (x - from) / span;
                let (u2, u3) = (u * u, u * u * u);
                y = (2.0 * u3 - 3.0 * u2 + 1.0) * f64::from(c[k * 4 + 1])
                    + (u3 - 2.0 * u2 + u) * span * f64::from(c[k * 4 + 3])
                    + (-2.0 * u3 + 3.0 * u2) * f64::from(c[(k + 1) * 4 + 1])
                    + (u3 - u2) * span * f64::from(c[(k + 1) * 4 + 2]);
                break;
            }
        }
    }
    f64::from(range.output) * y
}

fn mapped(m: &Matrix4, p: V3) -> V3 {
    let [x, y, z] = m.map([p.x, p.y, p.z]);
    v3(x, y, z)
}

/// What the eyes follow (Eyes Follow: the camera, or a layer), in the model's
/// own space; None when they follow nothing.
pub fn look_target(f: &Frames, li: usize, mesh: &Mesh, t: f64) -> Option<V3> {
    let s = f.scene;
    let l = &s.layers[li];
    let follows = (setting(l, "lookAt").round() as i64).clamp(0, 2);
    if follows == 0 || mesh.rig.look_at.from < 0 || mesh.triangles.is_empty() || !t.is_finite() {
        return None;
    }
    let at = l.start + t;
    let point = if follows == 1 {
        match f.scene_camera_view(at).0.inverted() {
            Some(place) => mapped(&place, V3::ZERO),
            None => v3((f64::from(s.width) / 2.0) as f32, (f64::from(s.height) / 2.0) as f32, (f64::from(-s.width) * 1.2) as f32),
        }
    } else {
        let id = text_setting(l, "lookAtLayer");
        let oi = s.layers.iter().position(|o| !id.is_empty() && o.id == id.as_str() && o.id != l.id)?;
        let other = &s.layers[oi];
        // Its anchor, where it stands in the Main.
        let own = at - other.start;
        let z = if other.three_d { f.value(oi, slot::ANCHOR_Z as i32, own) } else { 0.0 };
        let anchor = v3(f.value(oi, slot::ANCHOR_X as i32, own) as f32, f.value(oi, slot::ANCHOR_Y as i32, own) as f32, z as f32);
        mapped(&f.world_matrix(oi, at), anchor)
    };
    let (middle, scale) = fit(l, mesh);
    let mut fitted = Matrix4::identity();
    fitted.scale(scale, scale, scale);
    fitted.translate(-middle.x, -middle.y, -middle.z);
    let into = f.world_matrix(li, at).mul(&fitted).inverted()?;
    let target = mapped(&into, point);
    target.finite().then_some(target)
}

/// The eyes turned toward `target`: its eye bones' turns (returned), or its
/// Look expressions weighed into `shapes`.
pub fn look_eyes(
    mesh: &Mesh,
    played: Option<&Clip>,
    seconds: f64,
    turns: &[Quat],
    target: V3,
    shapes: &mut [f32],
) -> Vec<Quat> {
    let rig = &mesh.rig;
    let look = &rig.look_at;
    if look.from < 0 || look.from as usize >= rig.nodes.len() {
        return Vec::new();
    }
    // The node they look from where it is now: only it and what it hangs from
    // worked.
    let mut only = vec![false; rig.nodes.len()];
    let mut n = look.from;
    while n >= 0 && (n as usize) < only.len() && !only[n as usize] {
        only[n as usize] = true;
        n = rig.nodes[n as usize].parent;
    }
    let (mut now, mut own, mut world) = (Vec::new(), Vec::new(), Vec::new());
    tree::locals(rig, played, seconds, (!turns.is_empty()).then_some(turns), &mut now, &mut own, Some(&only));
    tree::compose_worlds(rig, &now, &own, &mut world, Some(&only));
    let head = world[look.from as usize];
    // The target from the eyes in the file's axes, the head's own turn since it
    // stood as the file has it taken out; then in the avatar's own.
    let in_file = if rig.turned_round { v3(-target.x, -target.y, target.z) } else { v3(target.x, -target.y, -target.z) };
    let mut way = (look.rest * tree::world_turn(&head).conjugated()).rotate(in_file - head.map(look.offset));
    if rig.turned_round {
        way = v3(-way.x, way.y, -way.z);
    }
    if !(way.length_squared() > 1e-20) || !way.length_squared().is_finite() {
        return Vec::new();
    }
    // Degrees to its left (+) or right, and up (+) or down.
    let yaw = f64::from(way.x).atan2(f64::from(way.z)).to_degrees();
    let pitch = f64::from(way.y).atan2(f64::from(way.x).hypot(f64::from(way.z))).to_degrees();
    if look.by_expressions {
        let mut weigh = |expression: i32, weight: f64| {
            let named = usize::try_from(expression).ok().and_then(|k| rig.expressions.get(k));
            let Some(named) = named.filter(|_| weight > 0.0) else { return };
            let whole = expression_whole(named, weight);
            for &(shape, share) in &named.shapes {
                if let Some(s) = usize::try_from(shape).ok().and_then(|s| shapes.get_mut(s)) {
                    *s = (*s + whole * share).clamp(0.0, 1.0);
                }
            }
        };
        weigh(if yaw >= 0.0 { look.look_left } else { look.look_right }, look_mapped(&look.outward, yaw.abs()));
        let up_down = if pitch >= 0.0 { look_mapped(&look.upward, pitch) } else { look_mapped(&look.downward, -pitch) };
        weigh(if pitch >= 0.0 { look.look_up } else { look.look_down }, up_down);
        return Vec::new();
    }
    // Each eye about the avatar's up, then across it: outward (away from the
    // nose) the left eye turns to its left, the right eye to its right.
    let up_down = if pitch >= 0.0 { look_mapped(&look.upward, pitch) } else { -look_mapped(&look.downward, -pitch) };
    let eye_turn = |left: bool| {
        let outward = left == (yaw >= 0.0);
        let across = if yaw >= 0.0 { 1.0 } else { -1.0 } * look_mapped(if outward { &look.outward } else { &look.inward }, yaw.abs());
        let q = Quat::from_axis_angle(V3::Y, across as f32) * Quat::from_axis_angle(V3::X, -up_down as f32);
        // The avatar's axes to the layer's: half a turn about x.
        Quat::new(q.w, q.x, -q.y, -q.z)
    };
    let mut eyes = vec![Quat::IDENTITY; rig.bones.len()];
    if let Some(e) = usize::try_from(look.left_eye).ok().and_then(|b| eyes.get_mut(b)) {
        *e = eye_turn(true);
    }
    if let Some(e) = usize::try_from(look.right_eye).ok().and_then(|b| eyes.get_mut(b)) {
        *e = eye_turn(false);
    }
    eyes
}

// ---- The layer ------------------------------------------------------------------

/// The layer's model posed at its frame `t`; None when it stands as the file
/// has it.
pub fn pose_layer(f: &Frames, li: usize, mesh: &Mesh, t: f64) -> Option<Posed> {
    let l = &f.scene.layers[li];
    let playing = motion::playing(l, mesh);
    let played = playing.clip();
    let played_at = played.map_or(0.0, |c| played_seconds(l, c, t, f.scene.fps));
    let mut shapes = shape_weights(f, li, mesh, t, played, played_at);
    let mut turns = bone_turns(f, li, mesh, t);
    // Its eyes on the camera or on a layer (Eyes Follow).
    let eyes = match look_target(f, li, mesh, t) {
        Some(at) => look_eyes(mesh, played, played_at, &turns, at, &mut shapes),
        None => Vec::new(),
    };
    let reshaped = shapes.iter().enumerate().any(|(k, &w)| mesh.rig.shape_rest.get(k) != Some(&w));
    let shapes = (!shapes.is_empty()).then_some(shapes.as_slice());
    // A VRM avatar's springs, swung as its body has moved up to now.
    if let Some(worlds) = springs::worlds(f, li, mesh, t, (!eyes.is_empty()).then_some(eyes.as_slice())) {
        return pose_worlds(mesh, &worlds, shapes);
    }
    if !eyes.is_empty() {
        if turns.is_empty() {
            turns = vec![Quat::IDENTITY; eyes.len()];
        }
        for (turn, eye) in turns.iter_mut().zip(&eyes) {
            *turn = *eye * *turn;
        }
    }
    if played.is_some() || reshaped || !turns.is_empty() {
        pose_playing(mesh, played, played_at, shapes, Some(&turns))
    } else {
        None
    }
}
