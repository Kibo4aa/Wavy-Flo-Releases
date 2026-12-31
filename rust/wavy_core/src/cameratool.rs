//! The Camera tool's moves (scene3d.cpp's cameraStand, cameraPivotDistance
//! and movedCamera): the camera the Main is seen through turned round what it
//! looks at, slid across its view or pushed along it.

use crate::edit;
use crate::orientation;
use crate::project::frame::Frames;
use crate::project::matrix::Matrix4;
use crate::project::{slot, Scene};
use crate::view3d::{turns_of, CameraPlace};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum CameraMove {
    Orbit,
    Slide,
    Push,
}

/// A turn, row by row.
type Turn = [[f64; 3]; 3];
type Point = [f64; 3];

/// As QMatrix4x4::rotate turns about X (0), Y (1) or Z (2).
fn turn_about(axis: usize, degrees: f64) -> Turn {
    let (c, s) = (degrees.to_radians().cos(), degrees.to_radians().sin());
    match axis {
        0 => [[1.0, 0.0, 0.0], [0.0, c, -s], [0.0, s, c]],
        1 => [[c, 0.0, s], [0.0, 1.0, 0.0], [-s, 0.0, c]],
        _ => [[c, -s, 0.0], [s, c, 0.0], [0.0, 0.0, 1.0]],
    }
}

/// `b` made first, then `a`.
fn times(a: &Turn, b: &Turn) -> Turn {
    let mut out = [[0.0; 3]; 3];
    for (i, row) in out.iter_mut().enumerate() {
        for (j, v) in row.iter_mut().enumerate() {
            *v = a[i][0] * b[0][j] + a[i][1] * b[1][j] + a[i][2] * b[2][j];
        }
    }
    out
}

fn transposed(a: &Turn) -> Turn {
    let mut out = [[0.0; 3]; 3];
    for (i, row) in out.iter_mut().enumerate() {
        for (j, v) in row.iter_mut().enumerate() {
            *v = a[j][i];
        }
    }
    out
}

fn rotated(a: &Turn, v: Point) -> Point {
    [0, 1, 2].map(|i| a[i][0] * v[0] + a[i][1] * v[1] + a[i][2] * v[2])
}

fn plus(a: Point, b: Point) -> Point {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

fn minus(a: Point, b: Point) -> Point {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn scaled(a: Point, k: f64) -> Point {
    [a[0] * k, a[1] * k, a[2] * k]
}

fn column(a: &Turn, j: usize) -> Point {
    [a[0][j], a[1][j], a[2][j]]
}

/// Its values as they are at `frame` (cameraPlace).
pub fn camera_place(scene: &Scene, li: usize, frame: f64) -> CameraPlace {
    let l = &scene.layers[li];
    let frames = Frames::new(scene);
    let t = frame - l.start;
    let (x, y) = frames.local_position(li, t);
    let at = |index: usize| frames.value(li, index as i32, t);
    CameraPlace { x, y, z: at(slot::POSITION_Z), rotation_x: at(slot::ROTATION_X), rotation_y: at(slot::ROTATION_Y), rotation_z: at(slot::ROTATION) }
}

/// What a layer hangs from, as its place in the Main takes it: the parent's
/// world and the binding taken when it was parented.
fn hanging_from(scene: &Scene, li: usize, frame: f64) -> Matrix4 {
    let l = &scene.layers[li];
    let binding = if l.parent_bind_3d_general { Matrix4::from_rows(&l.parent_bind_3d) } else { Matrix4::identity() };
    if !l.parent_id.is_empty() {
        if let Some(p) = scene.layers.iter().position(|p| p.id == l.parent_id) {
            return Frames::new(scene).world_matrix(p, frame).mul(&binding);
        }
    }
    binding
}

/// Where a camera stands in the Main: what it hangs from (A x + c, A's
/// inverse, and A's turn with its scale taken out), its turn in the Main and
/// its eye.
struct Stand {
    unhang: Turn,
    hang_turn: Turn,
    /// Its Orientation, outside of the turns a `CameraPlace` has.
    oriented: Turn,
    turn: Turn,
    shift: Point,
    anchor: Point,
    eye: Point,
}

fn stand_of(scene: &Scene, li: usize, frame: f64, place: &CameraPlace) -> Option<Stand> {
    let l = &scene.layers[li];
    let t = frame - l.start;
    let parent = hanging_from(scene, li, frame);
    let (mut hang, mut shift) = ([[0.0; 3]; 3], [0.0; 3]);
    for i in 0..3 {
        for j in 0..3 {
            hang[i][j] = f64::from(parent.at(i, j));
        }
        shift[i] = f64::from(parent.at(i, 3));
    }
    let h = &hang;
    let det = h[0][0] * (h[1][1] * h[2][2] - h[1][2] * h[2][1]) - h[0][1] * (h[1][0] * h[2][2] - h[1][2] * h[2][0]) + h[0][2] * (h[1][0] * h[2][1] - h[1][1] * h[2][0]);
    if !det.is_finite() || det.abs() < 1e-12 {
        return None;
    }
    let mut unhang = [[0.0; 3]; 3];
    for i in 0..3 {
        for j in 0..3 {
            let (r0, r1, c0, c1) = ((j + 1) % 3, (j + 2) % 3, (i + 1) % 3, (i + 2) % 3);
            unhang[i][j] = (h[r0][c0] * h[r1][c1] - h[r0][c1] * h[r1][c0]) / det;
        }
    }
    let mut hang_turn = [[0.0; 3]; 3];
    for j in 0..3 {
        let length = (h[0][j] * h[0][j] + h[1][j] * h[1][j] + h[2][j] * h[2][j]).sqrt();
        for i in 0..3 {
            hang_turn[i][j] = if length > 1e-12 {
                h[i][j] / length
            } else if i == j {
                1.0
            } else {
                0.0
            };
        }
    }
    let at = |index: usize| Frames::new(scene).value(li, index as i32, t);
    let [x, y, z] = orientation::SLOTS.map(at);
    let oriented = times(&times(&turn_about(0, x), &turn_about(1, y)), &turn_about(2, z));
    let turns = times(&times(&turn_about(2, place.rotation_z), &turn_about(1, place.rotation_y)), &turn_about(0, place.rotation_x));
    let own = times(&oriented, &turns);
    let turn = times(&hang_turn, &own);
    let position = [place.x + l.main_x, place.y + l.main_y, place.z + l.main_z];
    let anchor = [at(slot::ANCHOR_X) * at(slot::SCALE_X), at(slot::ANCHOR_Y) * at(slot::SCALE_Y), at(slot::ANCHOR_Z) * at(slot::SCALE_Z)];
    let eye = plus(rotated(&hang, minus(position, rotated(&own, anchor))), shift);
    Some(Stand { unhang, hang_turn, oriented, turn, shift, anchor, eye })
}

/// How far ahead the point the camera turns round is: where it looks at the
/// plane of the picture, else its Zoom.
pub fn pivot_distance(scene: &Scene, li: usize, frame: f64) -> f64 {
    let l = &scene.layers[li];
    let zoom = Frames::new(scene).value(li, slot::CAMERA_ZOOM as i32, frame - l.start).max(1.0);
    let Some(stand) = stand_of(scene, li, frame, &camera_place(scene, li, frame)) else { return zoom };
    let ahead = column(&stand.turn, 2);
    if ahead[2].abs() > 1e-9 {
        let distance = -stand.eye[2] / ahead[2];
        // Far beyond what it frames -- a camera looking along the plane -- is
        // no point to turn round.
        if distance.is_finite() && distance > 1.0 && distance < 100.0 * zoom {
            return distance;
        }
    }
    zoom
}

/// The camera moved from where it stands at `frame`: turned by `a` and `b`
/// degrees round what it looks at (Orbit), slid by `a`, `b` of the Main's
/// pixels (Slide), or brought to `a` times as far (Push).
pub fn moved_camera(scene: &Scene, li: usize, frame: f64, how: CameraMove, a: f64, b: f64, distance: f64) -> CameraPlace {
    let from = camera_place(scene, li, frame);
    if !a.is_finite() || !b.is_finite() || !distance.is_finite() || distance <= 0.0 || (how == CameraMove::Push && a <= 0.0) {
        return from;
    }
    let l = &scene.layers[li];
    let t = frame - l.start;
    let Some(stand) = stand_of(scene, li, frame, &from) else { return from };
    let turn = stand.turn;
    let (moved_turn, moved_eye) = match how {
        CameraMove::Orbit => {
            let pivot = plus(stand.eye, scaled(column(&turn, 2), distance));
            let moved = times(&times(&turn_about(1, a), &turn), &turn_about(0, -b));
            (moved, minus(pivot, scaled(column(&moved, 2), distance)))
        }
        CameraMove::Slide => {
            let unit = distance / Frames::new(scene).value(li, slot::CAMERA_ZOOM as i32, t).max(1.0);
            (turn, minus(stand.eye, plus(scaled(column(&turn, 0), a * unit), scaled(column(&turn, 1), b * unit))))
        }
        CameraMove::Push => (turn, plus(stand.eye, scaled(column(&turn, 2), distance * (1.0 - a)))),
    };
    // Back into what it hangs from.
    let moved_own = times(&transposed(&stand.hang_turn), &moved_turn);
    let position = plus(rotated(&stand.unhang, minus(moved_eye, stand.shift)), rotated(&moved_own, stand.anchor));
    let mut to = from;
    to.x = position[0] - l.main_x;
    to.y = position[1] - l.main_y;
    to.z = position[2] - l.main_z;
    // Sliding and pushing turn nothing: the turns stay exactly as they were.
    if how == CameraMove::Orbit {
        let (x, y, z) = turns_of(&times(&transposed(&stand.oriented), &moved_own), &from);
        (to.rotation_x, to.rotation_y, to.rotation_z) = (x, y, z);
    }
    to
}

/// The camera written at `place`, keyed at the playhead where it is animated
/// (Editor::placeCamera).
pub fn place_camera(scene: &mut Scene, li: usize, place: &CameraPlace) {
    let Some(l) = scene.layers.get(li) else { return };
    let t = scene.frame.round() - l.start;
    if l.locked || t < 0.0 || t >= l.duration {
        return;
    }
    let values = [
        (slot::POSITION_X, place.x),
        (slot::POSITION_Y, place.y),
        (slot::POSITION_Z, place.z),
        (slot::ROTATION_X, place.rotation_x),
        (slot::ROTATION_Y, place.rotation_y),
        (slot::ROTATION, place.rotation_z),
    ];
    for (index, value) in values {
        let same = scene.layers[li].at(index).is_some_and(|p| (p.keyed_at(t) - value).abs() < 1e-9);
        if value.is_finite() && !same {
            edit::set_property(scene, li, index, t, value);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::project::Wtf8;

    /// The Qt program's scene for the tool: 1000 x 800, a camera standing
    /// back by its zoom.
    fn scene() -> Scene {
        let mut s = Scene { width: 1000, height: 800, fps: 30, frames: 90, ..Scene::default() };
        assert_eq!(edit::add_layer(&mut s, "camera", &Wtf8::new()), Some(0));
        s
    }

    fn zoom(s: &Scene) -> f64 {
        s.layers[0].p[slot::CAMERA_ZOOM].base
    }

    fn apply(s: &mut Scene, how: CameraMove, a: f64, b: f64) {
        let distance = pivot_distance(s, 0, 0.0);
        let to = moved_camera(s, 0, 0.0, how, a, b, distance);
        place_camera(s, 0, &to);
    }

    fn values(s: &Scene) -> [f64; 6] {
        [slot::POSITION_X, slot::POSITION_Y, slot::POSITION_Z, slot::ROTATION_X, slot::ROTATION_Y, slot::ROTATION].map(|i| s.layers[0].p[i].base)
    }

    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-6
    }

    #[test]
    fn a_turn_goes_round_what_it_looks_at() {
        let mut s = scene();
        let z = zoom(&s);
        // 80 pixels to the right is 24 degrees: round to the left.
        apply(&mut s, CameraMove::Orbit, 24.0, 0.0);
        let [x, y, depth, rx, ry, rz] = values(&s);
        let r = 24f64.to_radians();
        assert!(close(x, 500.0 - z * r.sin()) && close(y, 400.0) && close(depth, -z * r.cos()), "{:?}", values(&s));
        assert!(close(ry, 24.0) && close(rx, 0.0) && close(rz, 0.0), "{:?}", values(&s));
        // 50 pixels down is 15 degrees: up over it.
        let mut s = scene();
        apply(&mut s, CameraMove::Orbit, 0.0, 15.0);
        let [_, y, _, rx, ry, _] = values(&s);
        assert!(close(y, 400.0 - z * 15f64.to_radians().sin()) && close(rx, -15.0) && close(ry, 0.0), "{:?}", values(&s));
    }

    /// One turned by its Orientation goes round the same point, seen the same way, and its
    /// Orientation is left as it is.
    #[test]
    fn a_turned_cameras_moves_leave_its_orientation() {
        let looks = |s: &Scene| {
            let m = Frames::new(s).world_matrix(0, 0.0);
            let far = zoom(s) as f32;
            [m.map([0.0; 3]), m.map([0.0, 0.0, far]), m.map([0.0, 100.0, 0.0])]
        };
        let near = |a: [[f32; 3]; 3], b: [[f32; 3]; 3]| (0..9).all(|k| (a[k / 3][k % 3] - b[k / 3][k % 3]).abs() < 0.02);
        // The same turn made by its rotations and by its Orientation.
        let mut by_rotation = scene();
        Arc::make_mut(&mut by_rotation.layers[0]).p[slot::ROTATION_Y].base = 30.0;
        let mut by_orientation = scene();
        Arc::make_mut(&mut by_orientation.layers[0]).p[slot::ORIENTATION_Y].base = 30.0;
        assert!(near(looks(&by_rotation), looks(&by_orientation)));
        for (how, a, b) in [(CameraMove::Orbit, 24.0, 15.0), (CameraMove::Slide, 100.0, -40.0), (CameraMove::Push, 0.5, 0.0)] {
            let (mut one, mut other) = (by_rotation.clone(), by_orientation.clone());
            apply(&mut one, how, a, b);
            apply(&mut other, how, a, b);
            assert!(near(looks(&one), looks(&other)), "{how:?}: {:?} {:?}", looks(&one), looks(&other));
            assert_eq!(orientation::SLOTS.map(|p| other.layers[0].p[p].base), [0.0, 30.0, 0.0]);
            assert!(!near(looks(&other), looks(&by_orientation)), "it moved");
        }
    }

    #[test]
    fn a_slide_follows_the_pointer_and_a_push_goes_in() {
        let z = zoom(&scene());
        let mut s = scene();
        apply(&mut s, CameraMove::Slide, 100.0, -40.0);
        let [x, y, depth, ..] = values(&s);
        assert!(close(x, 400.0) && close(y, 440.0) && close(depth, -z), "{:?}", values(&s));
        let mut s = scene();
        apply(&mut s, CameraMove::Push, (-0.7f64).exp(), 0.0);
        let [x, _, depth, ..] = values(&s);
        assert!(close(x, 500.0) && close(depth, -z * (-0.7f64).exp()), "{:?}", values(&s));
    }

    #[test]
    fn an_animated_camera_is_keyed_at_the_playhead() {
        let mut s = scene();
        let z = zoom(&s);
        let l = Arc::make_mut(&mut s.layers[0]);
        l.p[slot::POSITION_X].keys.edit(|list| {
            crate::keys::set(list, 0.0, 500.0);
            crate::keys::set(list, 40.0, 500.0);
        });
        s.frame = 10.0;
        let distance = pivot_distance(&s, 0, 10.0);
        let to = moved_camera(&s, 0, 10.0, CameraMove::Orbit, 24.0, 0.0, distance);
        place_camera(&mut s, 0, &to);
        let c = &s.layers[0];
        let keyed = |i: usize| c.p[i].keys.keys().iter().any(|k| (k.frame - 10.0).abs() < 1e-6);
        assert_eq!(c.p[slot::POSITION_X].keys.keys().len(), 3);
        assert!(keyed(slot::POSITION_X) && keyed(slot::POSITION_Y) && keyed(slot::POSITION_Z));
        assert!(close(c.p[slot::POSITION_X].keyed_at(10.0), 500.0 - z * 24f64.to_radians().sin()));
        assert!(close(c.p[slot::POSITION_X].keyed_at(0.0), 500.0));
        assert!(c.p[slot::ROTATION_Y].keys.is_empty() && close(c.p[slot::ROTATION_Y].base, 24.0));
    }
}
