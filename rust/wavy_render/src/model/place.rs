//! Where a model layer stands in the Main: the box's outline as the camera
//! sees it, how far its points go between two moments (motion blur), and the
//! world a Motion moves it in (for an MMD camera).

use wavy_core::project::frame::Frames;
use wavy_core::project::matrix::Matrix4;

use super::math::{v3, V3};
use super::{fit, model_mesh, pose, rig as tree, Mesh};

/// The layer's own space, fitted, then as the camera sees it, and its zoom.
fn camera_of(f: &Frames, li: usize, mesh: &Mesh, frame: f64) -> (Matrix4, f64) {
    let (middle, scale) = fit(&f.scene.layers[li], mesh);
    let mut fitted = Matrix4::identity();
    fitted.scale(scale, scale, scale);
    fitted.translate(-middle.x, -middle.y, -middle.z);
    let (view, zoom) = f.camera_view(frame);
    (view.mul(&f.world_matrix(li, frame)).mul(&fitted), zoom)
}

fn mapped(m: &Matrix4, p: V3) -> V3 {
    let [x, y, z] = m.map([p.x, p.y, p.z]);
    v3(x, y, z)
}

fn is_model(f: &Frames, li: usize) -> bool {
    f.scene.layers.get(li).is_some_and(|l| l.kind == "model")
}

/// The box round the model as the camera sees it: the convex hull of its
/// corners, in Main pixels. Empty when it cannot be seen.
pub fn outline_in_main(f: &Frames, li: usize, frame: f64) -> Vec<[f64; 2]> {
    let s = f.scene;
    let mesh = model_mesh(&s.layers[li].path.to_str());
    if mesh.triangles.is_empty() {
        return Vec::new();
    }
    let (camera, zoom) = camera_of(f, li, &mesh, frame);
    let mut points: Vec<[f64; 2]> = Vec::with_capacity(8);
    for corner in 0..8 {
        let at = v3(
            if corner & 1 != 0 { mesh.high.x } else { mesh.low.x },
            if corner & 2 != 0 { mesh.high.y } else { mesh.low.y },
            if corner & 4 != 0 { mesh.high.z } else { mesh.low.z },
        );
        let v = mapped(&camera, at);
        if !(v.z > 1.0) {
            return Vec::new();
        }
        let (x, y, z) = (f64::from(v.x), f64::from(v.y), f64::from(v.z));
        points.push([f64::from(s.width) / 2.0 + zoom * x / z, f64::from(s.height) / 2.0 + zoom * y / z]);
    }
    hull(points)
}

/// The convex hull of the points (Andrew's monotone chain).
fn hull(mut points: Vec<[f64; 2]>) -> Vec<[f64; 2]> {
    points.sort_by(|a, b| a[0].total_cmp(&b[0]).then(a[1].total_cmp(&b[1])));
    let turn = |o: [f64; 2], a: [f64; 2], b: [f64; 2]| (a[0] - o[0]) * (b[1] - o[1]) - (a[1] - o[1]) * (b[0] - o[0]);
    let mut made: Vec<[f64; 2]> = Vec::with_capacity(points.len() * 2);
    for &p in &points {
        while made.len() >= 2 && turn(made[made.len() - 2], made[made.len() - 1], p) <= 0.0 {
            made.pop();
        }
        made.push(p);
    }
    let lower = made.len() + 1;
    for &p in points.iter().rev().skip(1) {
        while made.len() >= lower && turn(made[made.len() - 2], made[made.len() - 1], p) <= 0.0 {
            made.pop();
        }
        made.push(p);
    }
    made.pop();
    if made.len() >= 3 {
        made
    } else {
        Vec::new()
    }
}

/// How far (Main pixels) the model's points go between layer times `from` and
/// `to` of themselves -- its animation, Motion, springs -- as the camera sees
/// them.
pub fn points_travel(f: &Frames, li: usize, from: f64, to: f64) -> f64 {
    if !is_model(f, li) || !((to - from).abs() > 0.0) {
        return 0.0;
    }
    let s = f.scene;
    let l = &s.layers[li];
    let mesh = model_mesh(&l.path.to_str());
    if mesh.triangles.is_empty() || mesh.positions.is_empty() {
        return 0.0;
    }
    let first = pose::pose_layer(f, li, &mesh, from);
    let last = pose::pose_layer(f, li, &mesh, to);
    if first.is_none() && last.is_none() {
        return 0.0;
    }
    let before = first.as_ref().map_or(&mesh.positions, |p| &p.positions);
    let after = last.as_ref().map_or(&mesh.positions, |p| &p.positions);
    let (camera, zoom) = camera_of(f, li, &mesh, l.start + (from + to) / 2.0);
    let (cx, cy) = (f64::from(s.width) / 2.0, f64::from(s.height) / 2.0);
    let count = before.len().min(after.len());
    // A few thousand of its points tell how far it goes as well as all of them.
    let step = (count / 4096).max(1);
    let mut travel = 0.0f64;
    for i in (0..count).step_by(step) {
        let (a, b) = (mapped(&camera, before[i]), mapped(&camera, after[i]));
        if !(a.z > 1.0) || !(b.z > 1.0) {
            continue;
        }
        let ax = cx + zoom * f64::from(a.x) / f64::from(a.z);
        let ay = cy + zoom * f64::from(a.y) / f64::from(a.z);
        let bx = cx + zoom * f64::from(b.x) / f64::from(b.z);
        let by = cy + zoom * f64::from(b.y) / f64::from(b.z);
        if ax.is_finite() && ay.is_finite() && bx.is_finite() && by.is_finite() {
            travel = travel.max((bx - ax).hypot(by - ay));
        }
    }
    travel
}

/// The world a 3D model layer's Motion moves it in -- right-handed, y up, the
/// avatar facing +z, the motion's hips `hips_high` up (in its units: an MMD
/// model's 11.6) as high as the avatar's -- as it lies in the Main at `frame`.
/// None when the layer shows no model.
pub fn motion_to_main(f: &Frames, li: usize, frame: f64, hips_high: f64) -> Option<Matrix4> {
    if !is_model(f, li) || !(hips_high > 0.0) || !hips_high.is_finite() {
        return None;
    }
    let l = &f.scene.layers[li];
    let mesh = model_mesh(&l.path.to_str());
    if mesh.triangles.is_empty() {
        return None;
    }
    let (middle, scale) = fit(l, &mesh);
    // The avatar's hips as high as the motion's, as retargeting has them; a
    // model with none, its hips some .55 of its height up.
    let rig = &mesh.rig;
    let mut height = 0.0f32;
    if let Some(hips) = rig.bones.iter().find(|b| b.id == "hips") {
        let rest = tree::worlds(rig, None, 0.0, None);
        if let Some(at) = usize::try_from(hips.node).ok().and_then(|n| rest.get(n)) {
            height = at.map(V3::ZERO).y;
        }
    }
    if !(height > 1e-6) || !height.is_finite() {
        height = 0.55 * (mesh.high.y - mesh.low.y);
    }
    let unit = (f64::from(height) / hips_high) as f32;
    if !(unit > 0.0) || !unit.is_finite() {
        return None;
    }
    let mut out = f.world_matrix(li, frame);
    out.scale(scale, scale, scale);
    out.translate(-middle.x, -middle.y, -middle.z);
    // The motion's axes to the layer's: y down, the avatar's front toward the
    // camera -- a VRM 0.x file's and its motion each half a turn the other way.
    out.scale(unit, -unit, -unit);
    Some(out)
}
