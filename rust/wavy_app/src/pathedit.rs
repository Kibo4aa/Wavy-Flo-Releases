//! A path shape's points in the viewer, edited as After Effects edits a shape
//! layer's path (the Qt program edits none once it is drawn). A double-click
//! on the chosen path shape with the Select tool shows its points:
//!
//! - a point is dragged, and its handles, shown on the chosen points; Alt on a
//!   point turns it smooth or back into a corner;
//! - Shift (or Ctrl) on a point adds it to those chosen, or lets it go; a box
//!   dragged from a place where no layer is takes the points in it (Shift adds
//!   them); Alt on the outline takes them all, Ctrl+A too; a segment dragged
//!   takes its two points and moves them;
//! - the chosen points move together, the arrows nudge them a pixel of the
//!   Main (ten with Shift), Delete takes them;
//! - Esc lets the chosen points go, and with none chosen puts the points away,
//!   as a click away from the shape does.
//!
//! Each change is one undo step, written into the Path key at the playhead
//! where the path is keyed (a key made there where it is keyed elsewhere).

use std::collections::BTreeSet;
use std::sync::Arc;

use eframe::egui::{self, Color32, Key, Modifiers, Pos2, Stroke};
use wavy_core::project::transform::Transform;
use wavy_core::project::{Json, Layer, Scene, Wtf8};
use wavy_render::maskshapes;

use crate::app::State;
use crate::maskedit::{nearest_on, segment, View};
use crate::preview::Tool;

type Point = (f64, f64);

/// The path shape whose points are shown, and what of them is chosen.
#[derive(Default)]
pub struct PathEdit {
    /// The layer (by id) whose points are shown, after a double-click on it.
    pub layer: Option<Wtf8>,
    /// The point last chosen, its handles shown with the others chosen.
    pub vertex: Option<usize>,
    /// The points chosen with it (it among them).
    pub picked: BTreeSet<usize>,
    grab: Option<Grab>,
    boxing: Option<PointBox>,
}

struct Grab {
    vertex: usize,
    /// 0 the point (and every chosen one with it), 1 its in handle, 2 its out handle.
    part: u8,
    /// From the pointer to the part taken, in the layer's own space.
    offset: Point,
    /// Where the part taken was: Shift keeps a drag to one axis from there.
    from: Point,
    /// The undo step has been taken.
    kept: bool,
}

/// A box dragged from an empty place round points, on the screen.
struct PointBox {
    start: Pos2,
    now: Pos2,
    adds: bool,
    moved: bool,
}

fn add(a: Point, b: Point) -> Point {
    (a.0 + b.0, a.1 + b.1)
}

fn sub(a: Point, b: Point) -> Point {
    (a.0 - b.0, a.1 - b.1)
}

/// Whether a layer is a shape made of points of its own, to be edited so.
pub fn editable(l: &Layer) -> bool {
    l.kind == "shape" && wavy_render::shape_from_points(l)
}

/// The layer whose points are shown: the chosen one, still the one
/// double-clicked, a path, free to change and shown at the playhead.
fn active(s: &State) -> Option<usize> {
    let id = s.paths.layer.as_ref()?;
    let li = s.chosen.filter(|&i| i < s.scene.layers.len())?;
    let l = &s.scene.layers[li];
    let t = s.scene.frame - l.start;
    (l.id == *id && editable(l) && !l.locked && l.group_id == s.group && t >= 0.0 && t < l.duration && s.viewer.tool == Tool::Select).then_some(li)
}

/// Whether a path's points are shown for editing.
pub fn editing(s: &State) -> bool {
    active(s).is_some()
}

/// A double-click on path shape `li`: its points shown.
pub fn begin(s: &mut State, li: usize) {
    let Some(l) = s.scene.layers.get(li).filter(|l| editable(l)) else { return };
    s.paths = PathEdit { layer: Some(l.id.clone()), ..PathEdit::default() };
    s.status = "Path points: click, Shift-click or box them (from an empty place), Alt-click the outline for all; drag, arrows, Delete. Esc when done.".into();
}

/// The points put away.
pub fn end(s: &mut State) {
    s.paths = PathEdit::default();
}

/// The path's outline at the playhead, in the layer's own space.
fn points_of(s: &State, li: usize) -> Vec<Json> {
    let l = &s.scene.layers[li];
    wavy_render::shape_points_at(l, s.scene.frame - l.start)
}

/// From the layer's own space (where its points are) to the Main.
fn to_main(s: &State, li: usize) -> Transform {
    wavy_render::to_main(&s.scene, li, s.scene.frame)
}

/// The chosen points, `vertex` among them.
pub fn picked_points(s: &State) -> Vec<usize> {
    match s.paths.vertex {
        None => Vec::new(),
        Some(v) if s.paths.picked.contains(&v) => s.paths.picked.iter().copied().collect(),
        Some(v) => vec![v],
    }
}

fn pick_only(s: &mut State, vertex: usize) {
    s.paths.picked = [vertex].into_iter().collect();
    s.paths.vertex = Some(vertex);
}

fn let_points_go(s: &mut State) {
    s.paths.picked.clear();
    s.paths.vertex = None;
}

/// The outline written at the playhead (into the Path key there, where it is keyed).
fn put(scene: &mut Scene, li: usize, t: f64, points: Vec<Json>) {
    wavy_render::set_shape_points_at(Arc::make_mut(&mut scene.layers[li]), t, points);
}

/// Every outline of the path with `count` points -- its points, and those its
/// Path keys hold -- changed alike, so keyed outlines go on blending point for point.
fn each_outline(l: &mut Layer, count: usize, change: &dyn Fn(&mut Vec<Json>)) {
    if l.shape_points.len() == count {
        let mut points = l.shape_points.clone();
        change(&mut points);
        l.shape_points = points;
    }
    if let Some(list) = l.extra.get("pathOutlines").and_then(Json::as_array).map(<[Json]>::to_vec) {
        let list: Vec<Json> = list
            .into_iter()
            .map(|outline| match outline.as_array() {
                Some(points) if points.len() == count => {
                    let mut points = points.to_vec();
                    change(&mut points);
                    Json::Array(points)
                }
                _ => outline,
            })
            .collect();
        l.extra.insert("pathOutlines", Json::Array(list));
    }
}

/// A press with the Select tool at `at` (on the screen), `main` the same in
/// the Main, `over_layer` whether a layer is under it: true when the path's
/// points took it.
pub fn press(s: &mut State, at: Pos2, main: Point, modifiers: Modifiers, over_layer: bool, to_screen: &dyn Fn(f64, f64) -> Pos2) -> bool {
    s.paths.grab = None;
    let Some(li) = active(s) else {
        if s.paths.layer.is_some() {
            end(s);
        }
        return false;
    };
    let world = to_main(s, li);
    let Some(back) = wavy_render::raster::inverted(&world) else { return false };
    let points = points_of(s, li);
    let closed = s.scene.layers[li].shape_closed;
    let view = View { world: &world, carry: (0.0, 0.0), to_screen };
    let adds = modifiers.shift || modifiers.command;
    let chosen = picked_points(s);
    // (vertex, part, where it is in the layer's space); part 3: a segment from `vertex`.
    let mut hit: Option<(usize, u8, Point)> = None;
    'handles: for &v in &chosen {
        let Some(node) = points.get(v) else { continue };
        let base = maskshapes::point(node, "p");
        for (part, key) in [(1u8, "in"), (2, "out")] {
            let handle = maskshapes::point(node, key);
            if (handle.0 != 0.0 || handle.1 != 0.0) && view.off(add(base, handle), at) <= 6.0 {
                hit = Some((v, part, add(base, handle)));
                break 'handles;
            }
        }
    }
    if hit.is_none() {
        let mut nearest = 7.0;
        for (i, node) in points.iter().enumerate() {
            let p = maskshapes::point(node, "p");
            let off = view.off(p, at);
            if off <= nearest {
                nearest = off;
                hit = Some((i, 0, p));
            }
        }
    }
    if hit.is_none() {
        for i in 0..points.len() {
            let Some(j) = maskshapes::next_node(&points, i, closed) else { continue };
            if nearest_on(&view, &segment(&points, i, j), at).1 <= 5.0 {
                hit = Some((i, 3, maskshapes::point(&points[i], "p")));
                break;
            }
        }
    }
    let Some((vertex, part, local)) = hit else {
        // Where no layer is, a box round points begins; on a layer, the
        // points are put away and the press is the layers'.
        if !over_layer {
            s.paths.boxing = Some(PointBox { start: at, now: at, adds, moved: false });
            return true;
        }
        end(s);
        return false;
    };
    let t = s.scene.frame - s.scene.layers[li].start;
    let mut part = part;
    match part {
        0 if modifiers.alt => {
            // Alt on a point turns it smooth, or back into a corner.
            let mut turned = points.clone();
            maskshapes::turn_node(&mut turned, vertex, closed);
            s.change(|scene| put(scene, li, t, turned));
            pick_only(s, vertex);
            return true;
        }
        0 if adds && chosen.contains(&vertex) => {
            s.paths.picked = chosen.into_iter().filter(|&v| v != vertex).collect();
            s.paths.vertex = s.paths.picked.iter().next_back().copied();
            return true;
        }
        0 if adds => {
            s.paths.picked = chosen.into_iter().chain([vertex]).collect();
            s.paths.vertex = Some(vertex);
        }
        0 if chosen.contains(&vertex) => s.paths.vertex = Some(vertex),
        0 => pick_only(s, vertex),
        3 if modifiers.alt => {
            // Alt on the outline: every point, dragged together.
            s.paths.picked = (0..points.len()).collect();
            s.paths.vertex = Some(vertex);
            part = 0;
        }
        3 => {
            // A segment: its two points, dragged together.
            let next = maskshapes::next_node(&points, vertex, closed).unwrap_or(vertex);
            let mut both: BTreeSet<usize> = if adds { chosen.into_iter().collect() } else { BTreeSet::new() };
            both.extend([vertex, next]);
            s.paths.picked = both;
            s.paths.vertex = Some(vertex);
            part = 0;
        }
        _ => s.paths.vertex = Some(vertex),
    }
    let under = back.map(main.0, main.1);
    s.paths.grab = Some(Grab { vertex, part, offset: sub(local, under), from: local, kept: false });
    true
}

/// Whether a point, a handle or a box is being dragged.
pub fn dragging(s: &State) -> bool {
    s.paths.grab.is_some() || s.paths.boxing.is_some()
}

/// The grabbed part follows the pointer (`main` in the Main, `at` on the
/// screen) -- every chosen point as far as the one dragged; `shift` keeps it
/// to one axis from where it was -- or the box grows.
pub fn drag(s: &mut State, main: Point, at: Pos2, shift: bool) {
    if let Some(b) = s.paths.boxing.as_mut() {
        b.now = at;
        b.moved |= b.start.distance(at) >= 4.0;
        return;
    }
    let Some((vertex, part, offset, from, kept)) = s.paths.grab.as_ref().map(|g| (g.vertex, g.part, g.offset, g.from, g.kept)) else { return };
    let Some(li) = active(s) else { return };
    let Some(back) = wavy_render::raster::inverted(&to_main(s, li)) else { return };
    let mut local = add(back.map(main.0, main.1), offset);
    if shift {
        let d = sub(local, from);
        local = if d.0.abs() >= d.1.abs() { (local.0, from.1) } else { (from.0, local.1) };
    }
    let mut points = points_of(s, li);
    if part == 0 {
        let Some(here) = points.get(vertex).map(|n| maskshapes::point(n, "p")) else { return };
        let by = sub(local, here);
        if by.0.hypot(by.1) < 1e-9 {
            return;
        }
        for v in picked_points(s) {
            if let Some(p) = points.get(v).map(|n| maskshapes::point(n, "p")) {
                maskshapes::move_part(&mut points, v, 0, add(p, by));
            }
        }
    } else if !maskshapes::move_part(&mut points, vertex, part, local) {
        return;
    }
    if !kept {
        s.history.checkpoint(&s.scene);
        if let Some(g) = &mut s.paths.grab {
            g.kept = true;
        }
    }
    let t = s.scene.frame - s.scene.layers[li].start;
    put(&mut s.scene, li, t, points);
    s.dirty = true;
    s.changes += 1;
}

/// The button came up: a box chooses the points in it (Shift adds them); a
/// click in an empty place lets the chosen points go, and with none chosen
/// puts the points away and gives the place back, for the layers.
pub fn release(s: &mut State, to_screen: &dyn Fn(f64, f64) -> Pos2) -> Option<Pos2> {
    s.paths.grab = None;
    let b = s.paths.boxing.take()?;
    let Some(li) = active(s) else {
        end(s);
        return Some(b.start);
    };
    if !b.moved {
        if picked_points(s).is_empty() {
            end(s);
            return Some(b.start);
        }
        if !b.adds {
            let_points_go(s);
        }
        return None;
    }
    let area = egui::Rect::from_two_pos(b.start, b.now);
    let world = to_main(s, li);
    let view = View { world: &world, carry: (0.0, 0.0), to_screen };
    let mut chosen: BTreeSet<usize> = if b.adds { picked_points(s).into_iter().collect() } else { BTreeSet::new() };
    chosen.extend(points_of(s, li).iter().enumerate().filter(|(_, n)| area.contains(view.screen(maskshapes::point(n, "p")))).map(|(i, _)| i));
    match chosen.iter().next_back().copied() {
        Some(last) => {
            s.paths.picked = chosen;
            s.paths.vertex = Some(last);
        }
        None => let_points_go(s),
    }
    None
}

/// The chosen points nudged by (`dx`, `dy`) pixels of the Main, one undo step.
pub fn nudge_points(s: &mut State, dx: f64, dy: f64) {
    let Some(li) = active(s) else { return };
    let picked = picked_points(s);
    if picked.is_empty() {
        return;
    }
    let Some(back) = wavy_render::raster::inverted(&to_main(s, li)) else { return };
    let by = sub(back.map(dx, dy), back.map(0.0, 0.0));
    let mut points = points_of(s, li);
    for v in picked {
        if let Some(p) = points.get(v).map(|n| maskshapes::point(n, "p")) {
            maskshapes::move_part(&mut points, v, 0, add(p, by));
        }
    }
    let t = s.scene.frame - s.scene.layers[li].start;
    s.change(|scene| put(scene, li, t, points));
}

/// The chosen points taken, as one undo step, at least three left (two on an
/// open path). True when they were the path's to take.
pub fn remove_points(s: &mut State) -> bool {
    let Some(li) = active(s) else { return false };
    let shown = points_of(s, li);
    let doomed: BTreeSet<usize> = picked_points(s).into_iter().filter(|&v| v < shown.len()).collect();
    if doomed.is_empty() {
        return false;
    }
    let least = if s.scene.layers[li].shape_closed { 3 } else { 2 };
    if shown.len() - doomed.len() < least {
        s.status = format!("A path keeps at least {least} points: delete the layer to take it all away.");
        return true;
    }
    let count = shown.len();
    s.change(|scene| {
        let l = Arc::make_mut(&mut scene.layers[li]);
        each_outline(l, count, &|outline| {
            for &v in doomed.iter().rev() {
                maskshapes::remove_node(outline, v);
            }
        });
    });
    let_points_go(s);
    true
}

/// The keys of the path's points, before Delete takes the layer away and the
/// arrows move it: Esc lets the chosen points go (with none chosen, puts the
/// points away), Delete or Backspace takes them, Ctrl+A chooses them all, the
/// arrows nudge them while the viewer is worked in.
pub fn keys(ctx: &egui::Context, s: &mut State) {
    if s.paths.layer.is_none() || ctx.egui_wants_keyboard_input() || s.viewer.typing.is_some() {
        return;
    }
    let Some(li) = active(s) else {
        end(s);
        return;
    };
    let pressed = |m: Modifiers, k: Key| ctx.input_mut(|i| crate::keymap::pressed(i, m, k));
    if pressed(Modifiers::NONE, Key::Escape) {
        if picked_points(s).is_empty() {
            end(s);
        } else {
            let_points_go(s);
        }
    } else if pressed(Modifiers::COMMAND, Key::A) {
        s.paths.picked = (0..points_of(s, li).len()).collect();
        if !s.paths.vertex.is_some_and(|v| s.paths.picked.contains(&v)) {
            s.paths.vertex = s.paths.picked.iter().next().copied();
        }
    } else if !picked_points(s).is_empty() {
        if pressed(Modifiers::NONE, Key::Delete) || pressed(Modifiers::NONE, Key::Backspace) {
            remove_points(s);
        } else if s.viewer.focused {
            for (key, x, y) in [(Key::ArrowLeft, -1.0, 0.0), (Key::ArrowRight, 1.0, 0.0), (Key::ArrowUp, 0.0, -1.0), (Key::ArrowDown, 0.0, 1.0)] {
                for (m, far) in [(Modifiers::SHIFT, 10.0), (Modifiers::NONE, 1.0)] {
                    if pressed(m, key) {
                        nudge_points(s, x * far, y * far);
                    }
                }
            }
        }
    }
}

/// The path's points over the viewer while they are edited: each a small
/// square, the chosen ones filled with their handles; the box being dragged.
pub fn draw(painter: &egui::Painter, s: &State, to_screen: &dyn Fn(f64, f64) -> Pos2) {
    let Some(li) = active(s) else { return };
    let world = to_main(s, li);
    let view = View { world: &world, carry: (0.0, 0.0), to_screen };
    let colour = crate::theme::HIGHLIGHT();
    let picked = picked_points(s);
    for (i, node) in points_of(s, li).iter().enumerate() {
        let p = maskshapes::point(node, "p");
        let c = view.screen(p);
        let is_picked = picked.contains(&i);
        if is_picked {
            for key in ["in", "out"] {
                let handle = maskshapes::point(node, key);
                if handle.0 == 0.0 && handle.1 == 0.0 {
                    continue;
                }
                let h = view.screen(add(p, handle));
                painter.line_segment([c, h], Stroke::new(1.0, colour));
                painter.circle_filled(h, 3.0, colour);
            }
        }
        let square = egui::Rect::from_center_size(c, egui::vec2(6.0, 6.0));
        painter.rect_filled(square, 0.0, if is_picked { colour } else { Color32::from_rgb(20, 22, 28) });
        painter.rect_stroke(square, 0.0, Stroke::new(1.0, colour), egui::StrokeKind::Middle);
    }
    if let Some(b) = s.paths.boxing.as_ref().filter(|b| b.moved) {
        let area = egui::Rect::from_two_pos(b.start, b.now);
        painter.rect_filled(area, 0.0, Color32::from_white_alpha(24));
        painter.rect_stroke(area, 0.0, Stroke::new(1.0, Color32::from_white_alpha(200)), egui::StrokeKind::Inside);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use wavy_core::project::slot;

    /// A Main 200 x 100 with a square path shape 80 across at its middle.
    fn state() -> State {
        let mut s = State::for_tests();
        s.change(|scene| {
            scene.width = 200;
            scene.height = 100;
            scene.layers.clear();
        });
        s.change(|scene| {
            wavy_core::edit::add_layer(scene, "shape", &Wtf8::new());
        });
        let node = |x: f64, y: f64| {
            let mut o = wavy_core::project::Object::new();
            o.insert("p", maskshapes::pair((x, y)));
            o.insert("in", maskshapes::pair((0.0, 0.0)));
            o.insert("out", maskshapes::pair((0.0, 0.0)));
            Json::Object(o)
        };
        s.change(|scene| {
            let l = Arc::make_mut(&mut scene.layers[0]);
            l.shape_kind = "path".into();
            l.shape_points = vec![node(-40.0, -40.0), node(40.0, -40.0), node(40.0, 40.0), node(-40.0, 40.0)];
            l.shape_closed = true;
            l.p[slot::POSITION_X].base = 100.0;
            l.p[slot::POSITION_Y].base = 50.0;
        });
        s.select_ids(&[s.scene.layers[0].id.clone()]);
        s
    }

    /// Where point `i` is in the Main, and on this test's screen.
    fn spot(s: &State, i: usize) -> (Point, Pos2) {
        let p = maskshapes::point(&points_of(s, 0)[i], "p");
        let m = to_main(s, 0).map(p.0, p.1);
        (m, Pos2::new(m.0 as f32, m.1 as f32))
    }

    fn local(s: &State, i: usize) -> Point {
        maskshapes::point(&points_of(s, 0)[i], "p")
    }

    /// A double-click shows the points; a point dragged, Shift adds another
    /// and both move as one step; a segment takes its two points; a box from an
    /// empty place takes those in it; nudged, two taken together -- one undo
    /// step each; Esc lets go, then puts the points away.
    #[test]
    fn a_paths_points_are_chosen_moved_and_taken() {
        let mut s = state();
        let to_screen = |x: f64, y: f64| Pos2::new(x as f32, y as f32);
        assert!(!editing(&s), "only after a double-click");
        begin(&mut s, 0);
        assert!(editing(&s));
        let (m0, p0) = spot(&s, 0);
        assert!(press(&mut s, p0, m0, Modifiers::NONE, true, &to_screen));
        release(&mut s, &to_screen);
        let (m1, p1) = spot(&s, 1);
        assert!(press(&mut s, p1, m1, Modifiers::SHIFT, true, &to_screen));
        assert_eq!(picked_points(&s), vec![0, 1]);
        let steps = s.history.steps().0;
        let to = (m1.0 + 10.0, m1.1 + 10.0);
        drag(&mut s, to, Pos2::new(to.0 as f32, to.1 as f32), false);
        release(&mut s, &to_screen);
        assert_eq!((local(&s, 0), local(&s, 1), local(&s, 2)), ((-30.0, -30.0), (50.0, -30.0), (40.0, 40.0)));
        assert_eq!(s.history.steps().0, steps + 1);
        // The bottom segment (2 to 3): its two points.
        let (m2, _) = spot(&s, 2);
        let (m3, _) = spot(&s, 3);
        let middle = ((m2.0 + m3.0) / 2.0, (m2.1 + m3.1) / 2.0);
        assert!(press(&mut s, Pos2::new(middle.0 as f32, middle.1 as f32), middle, Modifiers::NONE, true, &to_screen));
        release(&mut s, &to_screen);
        assert_eq!(picked_points(&s), vec![2, 3]);
        // A box from an empty place round the top two.
        assert!(press(&mut s, Pos2::new(40.0, 1.0), (40.0, 1.0), Modifiers::NONE, false, &to_screen));
        drag(&mut s, (190.0, 25.0), Pos2::new(190.0, 25.0), false);
        assert_eq!(release(&mut s, &to_screen), None);
        assert_eq!(picked_points(&s), vec![0, 1]);
        // Nudged down five pixels.
        nudge_points(&mut s, 0.0, 5.0);
        assert_eq!((local(&s, 0), local(&s, 1)), ((-30.0, -25.0), (50.0, -25.0)));
        // Taking both would leave two of a closed path: refused; one is fine.
        let steps = s.history.steps().0;
        s.paths.picked = [0, 1].into_iter().collect();
        s.paths.vertex = Some(1);
        assert!(remove_points(&mut s));
        assert_eq!(points_of(&s, 0).len(), 4);
        s.paths.picked = [1].into_iter().collect();
        assert!(remove_points(&mut s));
        assert_eq!((points_of(&s, 0).len(), s.history.steps().0), (3, steps + 1));
        // A click in an empty place with nothing chosen: put away, the click the layers'.
        assert!(press(&mut s, Pos2::new(2.0, 98.0), (2.0, 98.0), Modifiers::NONE, false, &to_screen));
        assert_eq!(release(&mut s, &to_screen), Some(Pos2::new(2.0, 98.0)));
        assert!(!editing(&s));
    }

    /// Keyed paths take a point away from every keyed outline, so they go on
    /// blending point for point.
    #[test]
    fn a_point_taken_leaves_every_keyed_outline() {
        let mut s = state();
        s.change(|scene| {
            let l = Arc::make_mut(&mut scene.layers[0]);
            wavy_render::key_shape_path(l, 0.0);
        });
        s.scene.frame = 30.0;
        let mut moved = points_of(&s, 0);
        maskshapes::move_part(&mut moved, 2, 0, (60.0, 60.0));
        s.change(|scene| put(scene, 0, 30.0, moved));
        begin(&mut s, 0);
        s.paths.picked = [3].into_iter().collect();
        s.paths.vertex = Some(3);
        assert!(remove_points(&mut s));
        let outlines = s.scene.layers[0].extra.get("pathOutlines").and_then(Json::as_array).expect("keyed outlines").to_vec();
        assert!(outlines.len() >= 2 && outlines.iter().all(|o| o.as_array().is_some_and(|a| a.len() == 3)), "{outlines:?}");
        assert_eq!(local(&s, 2), (60.0, 60.0), "the key at 30 keeps its own place for the point");
    }
}
