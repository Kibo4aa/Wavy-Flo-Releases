//! View > 3D View under the pointer (main.cpp's sideViewPress, sideViewMoveTo
//! and the Custom View's turning): the Select tool takes a 3D layer, camera or
//! light and moves it across the side it is seen from, the Camera tool turns
//! the Custom View, and the Hand and Zoom tools work as ever. The other tools
//! are for the view through the camera.

use std::sync::Arc;

use eframe::egui::{self, Key, PointerButton, Pos2, Rect};
use wavy_core::cameratool::place_camera;
use wavy_core::project::frame::Frames;
use wavy_core::project::matrix::Matrix4;
use wavy_core::project::{slot, Property, Scene, Wtf8};
use wavy_core::view3d::{self, CameraPlace};

use crate::app::State;
use crate::camerasolve::project_scene_point;
use crate::preview::{Drag, Tool};

/// How far the pointer goes before a press is a drag (Qt's startDragDistance).
const DRAG_STARTS: f32 = 10.0;

/// A 3D layer being moved across a side (SideViewDrag).
pub struct SideDrag {
    id: Wtf8,
    pressed_at: Pos2,
    /// The Main's pixels to a screen point.
    scale: (f64, f64),
    /// Where its Position was at the press.
    from: [f64; 3],
    /// A move in the scene as a move of its Position, whatever it hangs from.
    to_position: Matrix4,
    right: [f32; 3],
    down: [f32; 3],
    /// The scene's units a Main pixel covers at its depth.
    unit: f64,
    moved: bool,
}

/// What the pointer does while the viewer looks from a side.
#[allow(clippy::too_many_arguments)]
pub fn pointing(ui: &egui::Ui, s: &mut State, response: &egui::Response, shown: &Scene, rect: Rect, plate: Rect, to_screen: &dyn Fn(f64, f64) -> Pos2) {
    let (pointer, pressed, any_pressed, down, space, modifiers) = ui.input(|i| (i.pointer.interact_pos(), i.pointer.primary_pressed(), i.pointer.any_pressed(), i.pointer.primary_down(), i.key_down(Key::Space), i.modifiers));
    if s.viewer.side_drag.is_some() {
        match pointer.filter(|_| down) {
            Some(p) => move_to(s, p, modifiers.shift),
            None => release(s),
        }
        return;
    }
    let tool = s.viewer.tool;
    let custom = s.viewer.side.view == view3d::CUSTOM;
    // The Hand and Zoom tools and the Spacebar's hand, as ever.
    if response.drag_started_by(PointerButton::Middle) && tool != Tool::Camera || response.drag_started_by(PointerButton::Primary) && (tool == Tool::Hand || space) {
        s.viewer.drag = Some(Drag::Pan);
    }
    if matches!(s.viewer.drag, Some(Drag::Pan)) {
        s.viewer.pan += response.drag_delta();
        if response.drag_stopped() {
            s.viewer.drag = None;
        }
        return;
    }
    if space || tool == Tool::Hand {
        return;
    }
    if tool == Tool::Zoom {
        if let Some(p) = pointer.filter(|_| response.clicked()) {
            let old = s.viewer.zoom;
            s.viewer.zoom = (if modifiers.alt { old / 1.5 } else { old * 1.5 }).clamp(0.1, 8.0);
            let at = p.to_vec2() - rect.center().to_vec2();
            s.viewer.pan = at - (at - s.viewer.pan) * (s.viewer.zoom / old);
        }
        return;
    }
    // The Custom View being turned: 0.3 of a degree a point, as the Camera tool
    // turns a camera.
    if let Some((from, yaw, pitch)) = s.viewer.side.turning {
        match pointer.filter(|_| down && custom) {
            Some(p) => {
                let across = p - from;
                let turned = yaw + f64::from(across.x) * 0.3;
                s.viewer.side.yaw = turned - 360.0 * (turned / 360.0).round();
                s.viewer.side.pitch = (pitch + f64::from(across.y) * 0.3).clamp(-89.0, 89.0);
                ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
                ui.ctx().request_repaint();
            }
            None => s.viewer.side.turning = None,
        }
        return;
    }
    let orbit = tool == Tool::Camera;
    if orbit && custom && response.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::Grab);
    }
    if !response.hovered() || !(pressed || orbit && any_pressed) {
        return;
    }
    let Some(at) = pointer else { return };
    if tool == Tool::Select {
        press(s, shown, at, plate, to_screen);
    } else if orbit && custom && pressed {
        s.viewer.side.turning = Some((at, s.viewer.side.yaw, s.viewer.side.pitch));
    } else {
        s.status = if custom {
            "In the Custom View the Camera tool turns the view and the Select tool moves 3D layers: View > 3D View > Active Camera (F12) for the rest.".into()
        } else {
            format!("In the {} only the Select tool works, moving 3D layers: View > 3D View > Custom View turns round, Active Camera (F12) for the rest.", view3d::title(s.viewer.side.view))
        };
    }
}

/// The point a layer is held by: a camera where it stands, else its anchor.
fn handle_of(frames: &Frames, li: usize, t: f64, camera: bool) -> [f32; 3] {
    if camera {
        [0.0; 3]
    } else {
        [slot::ANCHOR_X, slot::ANCHOR_Y, slot::ANCHOR_Z].map(|i| frames.value(li, i as i32, t) as f32)
    }
}

/// On a layer's outline or inside it: seen edge on, it is a line.
fn on_outline(outline: &[Pos2], at: Pos2) -> bool {
    let mut inside = false;
    for (k, &a) in outline.iter().enumerate() {
        let b = outline[(k + 1) % outline.len()];
        // Odd-even: a ray to the right crosses an odd number of edges.
        if (a.y > at.y) != (b.y > at.y) && at.x < a.x + (at.y - a.y) / (b.y - a.y) * (b.x - a.x) {
            inside = !inside;
        }
        let along = b - a;
        let length = along.length_sq();
        let near = if length > 0.0 { ((at - a).dot(along) / length).clamp(0.0, 1.0) } else { 0.0 };
        if at.distance(a + along * near) <= 5.0 {
            return true;
        }
    }
    inside
}

/// The Select tool pressed on a side: the 3D layer, camera or light under the
/// pointer -- a camera or a light before a layer, then the nearest -- chosen
/// and taken up; where there is none, the selection cleared.
pub fn press(s: &mut State, shown: &Scene, pointer: Pos2, plate: Rect, to_screen: &dyn Fn(f64, f64) -> Pos2) {
    s.viewer.side_drag = None;
    let frame = shown.frame;
    let see = |p: [f32; 3]| project_scene_point(shown, frame, p.map(f64::from)).map(|(x, y)| to_screen(x, y));
    let frames = Frames::new(shown);
    let mut chosen: Option<(u8, f32, usize)> = None;
    for li in 0..shown.layers.len() {
        let l = &shown.layers[li];
        if !l.three_d || !l.visible || l.locked || frame < l.start || frame >= l.start + l.duration || l.kind == "audio" || l.is_structure() {
            continue;
        }
        let place = frames.world_matrix(li, frame);
        let handle = handle_of(&frames, li, frame - l.start, l.kind == "camera");
        // A camera by where it stands, a light by its lamp: drawn small, taken first.
        let small = l.kind == "camera" || l.kind == "light";
        let hit = if small {
            see(place.map(handle)).is_some_and(|at| at.distance(pointer) <= 11.0)
        } else {
            let b = s.renderer_ready().content_bounds(shown, li, frame);
            let corners: Option<Vec<Pos2>> = [(b.x, b.y), (b.x + b.w, b.y), (b.x + b.w, b.y + b.h), (b.x, b.y + b.h)].into_iter().map(|(x, y)| see(place.map([x as f32, y as f32, 0.0]))).collect();
            corners.is_some_and(|c| on_outline(&c, pointer))
        };
        if !hit {
            continue;
        }
        let rank = u8::from(!small);
        let depth = shown.view_camera.map(place.map(handle))[2];
        if chosen.is_none_or(|(r, d, _)| rank < r || (rank == r && depth < d)) {
            chosen = Some((rank, depth, li));
        }
    }
    // Chosen in the Main by its id: a group's layers are its own copies.
    let index = chosen.and_then(|(_, _, li)| s.scene.layers.iter().position(|l| l.id == shown.layers[li].id));
    s.picked.clear();
    s.chosen = index;
    s.scene.selected = index.map_or(-1, |i| i as i32);
    let Some((_, _, li)) = chosen.filter(|_| index.is_some() && plate.width() > 0.0 && plate.height() > 0.0) else { return };
    // How Position X, Y and Z move it in the scene, whatever it hangs from: the
    // way it goes for a step of each, on a copy where nothing else sets them.
    let l = &shown.layers[li];
    let t = s.scene.frame.round() - l.start;
    let handle = handle_of(&frames, li, frame - l.start, l.kind == "camera");
    let (x, y) = frames.local_position(li, t);
    let z = l.p[slot::POSITION_Z].keyed_at(t);
    let mut probe = shown.clone();
    let mut standing = |to: [f64; 3]| {
        let moving = Arc::make_mut(&mut probe.layers[li]);
        for (i, value) in [slot::POSITION_X, slot::POSITION_Y, slot::POSITION_Z].into_iter().zip(to) {
            moving.p[i] = Property::with_base(value);
        }
        Frames::new(&probe).world_matrix(li, frame).map(handle)
    };
    let start = standing([x, y, z]);
    let along = [[x + 100.0, y, z], [x, y + 100.0, z], [x, y, z + 100.0]].map(|to| {
        let at = standing(to);
        [0, 1, 2].map(|k| (at[k] - start[k]) / 100.0)
    });
    let by_position = Matrix4::from_rows(&[
        along[0][0], along[1][0], along[2][0], 0.0, //
        along[0][1], along[1][1], along[2][1], 0.0, //
        along[0][2], along[1][2], along[2][2], 0.0, //
        0.0, 0.0, 0.0, 1.0,
    ]);
    let view = &shown.view_camera;
    let depth = view.map(start)[2];
    let Some(to_position) = by_position.inverted().filter(|_| depth > 1.0) else {
        s.status = format!("{} cannot be moved from the {}: something else sets where it is.", l.name, view3d::title(s.viewer.side.view));
        return;
    };
    s.viewer.side_drag = Some(SideDrag {
        id: l.id.clone(),
        pressed_at: pointer,
        scale: (f64::from(shown.width) / f64::from(plate.width()), f64::from(shown.height) / f64::from(plate.height())),
        from: [x, y, z],
        to_position,
        right: [view.at(0, 0), view.at(0, 1), view.at(0, 2)],
        down: [view.at(1, 0), view.at(1, 1), view.at(1, 2)],
        unit: f64::from(depth) / shown.view_camera_zoom.max(1.0),
        moved: false,
    });
}

/// The pointer moved with it held: Position keyed at the playhead where it is
/// animated, one undo; Shift keeps it to the way gone furthest.
pub fn move_to(s: &mut State, pointer: Pos2, shift: bool) {
    let Some(drag) = s.viewer.side_drag.as_ref() else { return };
    if !drag.moved && pointer.distance(drag.pressed_at) < DRAG_STARTS {
        return;
    }
    let Some(index) = s.scene.layers.iter().position(|l| l.id == drag.id).filter(|&i| !s.scene.layers[i].locked) else {
        release(s);
        return;
    };
    // One movement after another is one gesture, and one undo.
    if !drag.moved {
        s.history.checkpoint(&s.scene);
    }
    let Some(drag) = s.viewer.side_drag.as_mut() else { return };
    drag.moved = true;
    let moved = pointer - drag.pressed_at;
    let (mut across, mut down) = (f64::from(moved.x) * drag.scale.0, f64::from(moved.y) * drag.scale.1);
    if shift {
        if across.abs() >= down.abs() {
            down = 0.0;
        } else {
            across = 0.0;
        }
    }
    let way = [0, 1, 2].map(|k| (drag.right[k] * across as f32 + drag.down[k] * down as f32) * drag.unit as f32);
    // A way the side does not go stays exactly as it was, not off by a float's dust.
    let change = drag.to_position.map_vector(way).map(|v| if v.abs() < 1e-3 { 0.0 } else { f64::from(v) });
    let from = drag.from;
    let l = &s.scene.layers[index];
    let t = s.scene.frame.round() - l.start;
    // Its turns as they are: only where it stands changes.
    let place = CameraPlace {
        x: from[0] + change[0],
        y: from[1] + change[1],
        z: from[2] + change[2],
        rotation_x: l.p[slot::ROTATION_X].keyed_at(t),
        rotation_y: l.p[slot::ROTATION_Y].keyed_at(t),
        rotation_z: l.p[slot::ROTATION].keyed_at(t),
    };
    place_camera(&mut s.scene, index, &place);
    s.changes += 1;
    s.dirty = true;
    s.status = format!("{}: X {:.1}, Y {:.1}, Z {:.1} (Shift: one way only)", s.scene.layers[index].name, place.x, place.y, place.z);
}

/// The drag over: the side framed again where it landed (kept while all of the
/// Main still shows in it).
pub fn release(s: &mut State) {
    if s.viewer.side_drag.take().is_some_and(|d| d.moved) {
        s.drawn = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::Vec2;

    /// A 3D layer taken up from a side and moved across it: from the front X
    /// and Y, from above X and Z; Shift keeps it to one way; one undo.
    #[test]
    fn a_3d_layer_is_moved_across_a_side() {
        for (view, down_axis, still) in [(1, slot::POSITION_Y, slot::POSITION_Z), (2, slot::POSITION_Z, slot::POSITION_Y)] {
            let mut s = State::for_tests();
            s.add("shape");
            let li = s.chosen.expect("added");
            Arc::make_mut(&mut s.scene.layers[li]).three_d = true;
            crate::cameracmds::show_three_d_view(&mut s, view);
            let base = s.scene.clone();
            let shown = crate::preview::side_scene(&mut s, base);
            let plate = Rect::from_min_size(Pos2::ZERO, Vec2::new(shown.width as f32, shown.height as f32));
            let to_screen = |x: f64, y: f64| Pos2::new(x as f32, y as f32);
            let value = |s: &State, i: usize| s.scene.layers[li].p[i].keyed_at(s.scene.frame);
            let before = [slot::POSITION_X, down_axis, still].map(|i| value(&s, i));
            let at = project_scene_point(&shown, shown.frame, [before_at(&s, li, 0), before_at(&s, li, 1), before_at(&s, li, 2)]).expect("seen");
            let at = to_screen(at.0, at.1);
            s.chosen = None;
            press(&mut s, &shown, at, plate, &to_screen);
            assert_eq!(s.chosen, Some(li), "view {view}");
            // Short of a drag: nothing moves.
            move_to(&mut s, at + Vec2::new(4.0, 0.0), false);
            assert_eq!(value(&s, slot::POSITION_X), before[0]);
            move_to(&mut s, at + Vec2::new(100.0, 40.0), false);
            let after = [slot::POSITION_X, down_axis, still].map(|i| value(&s, i));
            assert!(after[0] > before[0] + 20.0, "view {view}: {before:?} {after:?}");
            assert!((after[1] - before[1]).abs() > 8.0, "view {view}: {before:?} {after:?}");
            assert!((after[2] - before[2]).abs() < 1e-6, "view {view}: {before:?} {after:?}");
            move_to(&mut s, at + Vec2::new(100.0, 40.0), true);
            assert!((value(&s, down_axis) - before[1]).abs() < 1e-6 && value(&s, slot::POSITION_X) > before[0] + 20.0);
            release(&mut s);
            assert!(s.viewer.side_drag.is_none());
            s.undo();
            assert!((value(&s, slot::POSITION_X) - before[0]).abs() < 1e-6);
            // Pressed where there is nothing: the selection cleared.
            press(&mut s, &shown, Pos2::new(2.0, 2.0), plate, &to_screen);
            assert_eq!(s.chosen, None);
        }
    }

    fn before_at(s: &State, li: usize, axis: usize) -> f64 {
        let i = [slot::POSITION_X, slot::POSITION_Y, slot::POSITION_Z][axis];
        s.scene.layers[li].p[i].keyed_at(s.scene.frame)
    }

    #[test]
    fn inside_an_outline_and_near_its_edge() {
        let square = [Pos2::new(0.0, 0.0), Pos2::new(10.0, 0.0), Pos2::new(10.0, 10.0), Pos2::new(0.0, 10.0)];
        assert!(on_outline(&square, Pos2::new(5.0, 5.0)));
        assert!(on_outline(&square, Pos2::new(14.0, 5.0)));
        assert!(!on_outline(&square, Pos2::new(16.0, 5.0)));
        // Seen edge on: a line, taken within five points of it.
        let line = [Pos2::new(0.0, 0.0), Pos2::new(10.0, 0.0), Pos2::new(10.0, 0.0), Pos2::new(0.0, 0.0)];
        assert!(on_outline(&line, Pos2::new(5.0, 4.0)));
        assert!(!on_outline(&line, Pos2::new(5.0, 6.0)));
    }
}
