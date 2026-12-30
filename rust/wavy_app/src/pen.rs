//! The Pen and the Mask tool (the Qt viewer's pathDraft, finishPath,
//! cancelPathDraft), and masks drawn with the shape tools (shapeNodes,
//! commitShapeMask). A path is drawn in the Main's coordinates -- a click a
//! corner, a drag a curve's handles, Shift at 45 degrees from the last
//! point, Alt on a point straightens it, a click on the first point closes
//! it, Enter leaves it open, Escape lets it go -- and is put where After
//! Effects puts one: with nothing chosen, a new Shape Layer; with a shape
//! chosen, another path of it; on any other layer, a mask.

use std::sync::Arc;

use eframe::egui::{self, Color32, Pos2, Shape, Stroke, Vec2};
use wavy_core::project::frame::Frames;
use wavy_core::project::transform::Transform;
use wavy_core::project::{Color, Json, Object, Scene, Wtf8};

use crate::app::State;

/// A point of a path, its handles as offsets from it.
#[derive(Clone, Copy, Debug, Default)]
pub struct Node {
    pub p: (f64, f64),
    pub i: (f64, f64),
    pub o: (f64, f64),
}

/// Where a path goes once it is finished.
#[derive(Clone, Debug)]
pub enum Target {
    Mask(Wtf8),
    /// A Shape Layer made for it from its first point (taken away again if
    /// the path is let go).
    NewShape(Wtf8),
    Shape(Wtf8),
    /// A shape's own open path taken up at an end and drawn on.
    Continue(Wtf8),
}

#[derive(Clone, Debug)]
pub struct Draft {
    pub nodes: Vec<Node>,
    pub target: Target,
    pub dragging: bool,
    /// The points a path taken up started with: taken back past them, it
    /// is let go.
    pub base: usize,
    /// The in handle as it was when Alt broke it from the out one.
    pub broken: Option<(f64, f64)>,
}

fn index_of(scene: &Scene, id: &Wtf8) -> Option<usize> {
    scene.layers.iter().position(|l| l.id == *id)
}

fn pair(v: (f64, f64)) -> Json {
    Json::Array(vec![Json::Double(v.0), Json::Double(v.1)])
}

/// Nodes in the Main's coordinates into a layer's own, through `back`.
fn local_points(nodes: &[Node], back: &Transform) -> Vec<Json> {
    nodes
        .iter()
        .map(|n| {
            let local = back.map(n.p.0, n.p.1);
            let handle = |h: (f64, f64)| {
                let at = back.map(n.p.0 + h.0, n.p.1 + h.1);
                (at.0 - local.0, at.1 - local.1)
            };
            let mut o = Object::new();
            o.insert("p", pair(local));
            o.insert("in", pair(handle(n.i)));
            o.insert("out", pair(handle(n.o)));
            Json::Object(o)
        })
        .collect()
}

fn world_inverse(s: &State, li: usize) -> Option<Transform> {
    let frames = Frames::new(&s.scene);
    wavy_core::edit::inverse_affine(&frames.world_transform(li, s.scene.frame))
}

/// A mask added to a layer from nodes in the Main's coordinates.
fn add_mask(s: &mut State, li: usize, nodes: &[Node]) {
    let Some(back) = world_inverse(s, li) else { return };
    let points = local_points(nodes, &back);
    s.change(|scene| {
        let l = Arc::make_mut(&mut scene.layers[li]);
        let mut m = Object::new();
        m.insert("name", Json::String(Wtf8::from(format!("Mask {}", l.masks.len() + 1))));
        m.insert("points", Json::Array(points));
        m.insert("enabled", Json::Bool(true));
        m.insert("inverted", Json::Bool(false));
        m.insert("expansion", Json::Double(0.0));
        m.insert("feather", Json::Double(0.0));
        l.masks.push(Json::Object(m));
        l.masks_expanded = true;
    });
    s.chosen = Some(li);
    s.status = "Mask drawn on the layer.".into();
}

/// shapeNodes: the outline a shape tool drag draws, as nodes, fitted to the box.
pub fn shape_nodes(kind: &str, a: (f64, f64), b: (f64, f64)) -> Vec<Node> {
    let (left, top, right, bottom) = (a.0.min(b.0), a.1.min(b.1), a.0.max(b.0), a.1.max(b.1));
    let (cx, cy) = ((left + right) / 2.0, (top + bottom) / 2.0);
    let (rx, ry) = ((right - left) / 2.0, (bottom - top) / 2.0);
    let n = |p: (f64, f64), i: (f64, f64), o: (f64, f64)| Node { p, i, o };
    match kind {
        "rect" => [(left, top), (right, top), (right, bottom), (left, bottom)].into_iter().map(|p| n(p, (0.0, 0.0), (0.0, 0.0))).collect(),
        "circle" => {
            let k = 0.552_284_749_8;
            vec![
                n((cx, cy - ry), (-k * rx, 0.0), (k * rx, 0.0)),
                n((cx + rx, cy), (0.0, -k * ry), (0.0, k * ry)),
                n((cx, cy + ry), (k * rx, 0.0), (-k * rx, 0.0)),
                n((cx - rx, cy), (0.0, k * ry), (0.0, -k * ry)),
            ]
        }
        _ => {
            let star = kind == "star";
            let corners = if star { 10 } else { 5 };
            (0..corners)
                .map(|i| {
                    let angle = -std::f64::consts::FRAC_PI_2 + 2.0 * std::f64::consts::PI * f64::from(i) / f64::from(corners);
                    let radius = if star && i % 2 == 1 { 0.45 } else { 1.0 };
                    n((cx + angle.cos() * rx * radius, cy + angle.sin() * ry * radius), (0.0, 0.0), (0.0, 0.0))
                })
                .collect()
        }
    }
}

/// commitShapeMask: a shape tool's box made a mask on the layer.
pub fn commit_shape_mask(s: &mut State, id: &Wtf8, kind: &str, a: (f64, f64), b: (f64, f64)) {
    if (a.0 - b.0).abs() < 2.0 || (a.1 - b.1).abs() < 2.0 {
        return; // a click, not a drag
    }
    if let Some(li) = index_of(&s.scene, id) {
        add_mask(s, li, &shape_nodes(kind, a, b));
    }
}

/// Whether a shape tool drag on the chosen layer makes a mask on it rather
/// than a new shape (a layer that is not a shape; Ctrl keeps a new shape).
pub fn masks_with_shapes(s: &State, ctrl: bool) -> Option<Wtf8> {
    if ctrl {
        return None;
    }
    let l = s.chosen.and_then(|i| s.scene.layers.get(i))?;
    let drawable = !matches!(l.kind.as_bytes(), b"shape" | b"camera" | b"light" | b"empty" | b"audio" | b"group" | b"structure");
    drawable.then(|| l.id.clone())
}

/// A press of the Pen (`mask` false) or the Mask tool at a point of the Main.
pub fn press(s: &mut State, at: (f64, f64), mask: bool, screen_scale: f64, modifiers: egui::Modifiers) {
    let mut at = at;
    if s.viewer.path.is_none() {
        let chosen = s.chosen.filter(|&i| i < s.scene.layers.len());
        let target = match chosen.map(|i| (i, s.scene.layers[i].kind.clone())) {
            _ if mask => match chosen {
                Some(i) if !matches!(s.scene.layers[i].kind.as_bytes(), b"camera" | b"light" | b"empty") => Target::Mask(s.scene.layers[i].id.clone()),
                _ => {
                    s.status = "Select a visible layer before drawing a mask.".into();
                    return;
                }
            },
            None => {
                // No selection: a fresh Shape Layer, there from the first point.
                let group = s.group.clone();
                let Some(li) = wavy_core::edit::add_layer(&mut s.scene, "shape", &group) else { return };
                let l = Arc::make_mut(&mut s.scene.layers[li]);
                l.shape_points.clear();
                l.shape_closed = false;
                l.shape_fill = false;
                l.stroke_width = 3.0;
                l.stroke_color = Color::WHITE;
                let id = l.id.clone();
                s.chosen = Some(li);
                s.picked.clear();
                s.changes += 1;
                s.status = "Drawing a new Shape Layer.".into();
                Target::NewShape(id)
            }
            Some((i, kind)) if kind == "shape" && s.scene.layers[i].shape_kind == "path" => {
                s.status = "Drawing another path in the selected Shape Layer.".into();
                Target::Shape(s.scene.layers[i].id.clone())
            }
            Some((i, kind)) if !matches!(kind.as_bytes(), b"camera" | b"light" | b"empty" | b"group" | b"shape") => {
                s.status = "Drawing a mask on the selected layer.".into();
                Target::Mask(s.scene.layers[i].id.clone())
            }
            Some(_) => {
                s.status = "Select a drawable layer, or deselect, to draw a new Shape Layer.".into();
                return;
            }
        };
        s.viewer.path = Some(Draft { nodes: Vec::new(), target, dragging: false, base: 0, broken: None });
        if !mask && resume(s, at, screen_scale) {
            return;
        }
    }
    let Some(draft) = s.viewer.path.as_mut() else { return };
    // On the first point: closed.
    if draft.nodes.len() >= 2 {
        let first = draft.nodes[0].p;
        if ((at.0 - first.0).powi(2) + (at.1 - first.1).powi(2)).sqrt() * screen_scale <= 14.0 {
            finish(s, true);
            return;
        }
    }
    // Alt on a point: its handles taken away.
    if modifiers.alt {
        if let Some(n) = draft.nodes.iter_mut().find(|n| ((at.0 - n.p.0).powi(2) + (at.1 - n.p.1).powi(2)).sqrt() * screen_scale <= 10.0) {
            n.i = (0.0, 0.0);
            n.o = (0.0, 0.0);
            return;
        }
    }
    // Shift: at 45 degrees from the last point.
    if modifiers.shift {
        if let Some(last) = draft.nodes.last() {
            let (dx, dy) = at_45((at.0 - last.p.0, at.1 - last.p.1));
            at = (last.p.0 + dx, last.p.1 + dy);
        }
    }
    draft.nodes.push(Node { p: at, i: (0.0, 0.0), o: (0.0, 0.0) });
    draft.dragging = true;
    draft.broken = None;
}

/// A press on an end of the chosen shape's open path takes it up there, to be
/// drawn on: from its first point, turned round.
fn resume(s: &mut State, at: (f64, f64), screen_scale: f64) -> bool {
    let Some(Draft { target: Target::Shape(id), .. }) = &s.viewer.path else { return false };
    let id = id.clone();
    let Some(li) = index_of(&s.scene, &id) else { return false };
    let l = &s.scene.layers[li];
    if l.shape_closed {
        return false;
    }
    let shown = wavy_render::shape_points_at(l, s.scene.frame - l.start);
    if shown.len() < 2 || shown.iter().any(|p| p.as_object().is_some_and(|o| o.bool_or("break", false))) {
        return false;
    }
    let world = Frames::new(&s.scene).world_transform(li, s.scene.frame);
    let mut nodes: Vec<Node> = shown
        .iter()
        .filter_map(|point| {
            let o = point.as_object()?;
            let pair_of = |key: &str| {
                let a = o.get(key).and_then(Json::as_array);
                let at = |k: usize| a.and_then(|a| a.get(k)).map_or(0.0, |v| v.to_double(0.0));
                (at(0), at(1))
            };
            let p = pair_of("p");
            let main = world.map(p.0, p.1);
            let handle = |h: (f64, f64)| {
                let to = world.map(p.0 + h.0, p.1 + h.1);
                (to.0 - main.0, to.1 - main.1)
            };
            Some(Node { p: main, i: handle(pair_of("in")), o: handle(pair_of("out")) })
        })
        .collect();
    let near = |n: &Node| ((at.0 - n.p.0).powi(2) + (at.1 - n.p.1).powi(2)).sqrt() * screen_scale < 10.0;
    let from_first = nodes.first().is_some_and(near);
    if !from_first && !nodes.last().is_some_and(near) {
        return false;
    }
    if from_first {
        nodes.reverse();
        for n in &mut nodes {
            std::mem::swap(&mut n.i, &mut n.o);
        }
    }
    let base = nodes.len();
    s.viewer.path = Some(Draft { nodes, target: Target::Continue(id), dragging: true, base, broken: None });
    s.status = "Continuing the selected open Pen path.".into();
    true
}

/// A drag from the point just put: its handles, the same either way (Shift:
/// at 45 degrees; Alt: the in handle kept, the out one alone turned).
pub fn drag(s: &mut State, at: (f64, f64), modifiers: egui::Modifiers) {
    let Some(draft) = s.viewer.path.as_mut().filter(|d| d.dragging) else { return };
    if let Some(n) = draft.nodes.last_mut() {
        let mut by = (at.0 - n.p.0, at.1 - n.p.1);
        if modifiers.shift {
            by = at_45(by);
        }
        n.o = by;
        if modifiers.alt {
            n.i = *draft.broken.get_or_insert(n.i);
        } else {
            draft.broken = None;
            n.i = (-by.0, -by.1);
        }
    }
}

/// An offset turned to the nearest 45 degrees, as long as it was.
fn at_45((dx, dy): (f64, f64)) -> (f64, f64) {
    let length = (dx * dx + dy * dy).sqrt();
    if length <= 1e-4 {
        return (dx, dy);
    }
    let step = std::f64::consts::FRAC_PI_4;
    let angle = (dy.atan2(dx) / step).round() * step;
    (angle.cos() * length, angle.sin() * length)
}

pub fn release(s: &mut State) {
    if let Some(draft) = s.viewer.path.as_mut() {
        draft.dragging = false;
    }
}

/// The keys while a path is drawn (the Qt viewer's event filter).
pub fn keys(ctx: &egui::Context, s: &mut State) {
    let pressed = |m: egui::Modifiers, k: egui::Key| ctx.input_mut(|i| crate::keymap::pressed(i, m, k));
    let none = egui::Modifiers::NONE;
    if pressed(none, egui::Key::Escape) {
        cancel(s);
    } else if pressed(none, egui::Key::Backspace) || pressed(none, egui::Key::Delete) || pressed(egui::Modifiers::COMMAND, egui::Key::Z) {
        take_back(s);
    } else if pressed(none, egui::Key::Enter) {
        // A mask is closed; an unfinished shape path stays open.
        let closed = matches!(s.viewer.path.as_ref().map(|d| &d.target), Some(Target::Mask(_)));
        finish(s, closed);
    }
}

/// The last point taken back; the path let go with the first.
pub fn take_back(s: &mut State) {
    let Some(draft) = s.viewer.path.as_mut() else { return };
    if draft.nodes.len() <= draft.base {
        cancel(s);
        return;
    }
    draft.nodes.pop();
    draft.dragging = false;
    if draft.nodes.is_empty() {
        cancel(s);
    }
}

/// cancelPathDraft: the path let go, and a Shape Layer made for it with it.
pub fn cancel(s: &mut State) {
    let Some(draft) = s.viewer.path.take() else { return };
    if let Target::NewShape(id) = draft.target {
        if let Some(li) = index_of(&s.scene, &id) {
            s.scene.layers.remove(li);
            s.chosen = None;
            s.picked.clear();
            s.changes += 1;
        }
    }
}

/// finishPath: the path put where it goes.
pub fn finish(s: &mut State, closed: bool) {
    let Some(draft) = s.viewer.path.take() else { return };
    if draft.nodes.len() < 2 {
        s.viewer.path = Some(draft);
        if !closed {
            cancel(s);
        }
        return;
    }
    match &draft.target {
        Target::Mask(id) => {
            if let Some(li) = index_of(&s.scene, id) {
                add_mask(s, li, &draft.nodes);
            }
        }
        Target::NewShape(id) => {
            let Some(li) = index_of(&s.scene, id) else { return };
            // About the middle of what was drawn.
            let (mut left, mut top, mut right, mut bottom) = (f64::MAX, f64::MAX, f64::MIN, f64::MIN);
            for n in &draft.nodes {
                left = left.min(n.p.0);
                right = right.max(n.p.0);
                top = top.min(n.p.1);
                bottom = bottom.max(n.p.1);
            }
            let centre = ((left + right) / 2.0, (top + bottom) / 2.0);
            let points = local_points(&draft.nodes, &Transform::from_translate(-centre.0, -centre.1));
            // The layer was made with the first point, outside any step: the
            // step is the Main without it.
            let mut before = s.scene.clone();
            before.layers.remove(li);
            s.history.checkpoint(&before);
            let l = Arc::make_mut(&mut s.scene.layers[li]);
            l.shape_points = points;
            l.shape_closed = closed;
            l.shape_fill = closed;
            l.p[wavy_core::project::slot::POSITION_X].base = centre.0;
            l.p[wavy_core::project::slot::POSITION_Y].base = centre.1;
            s.mark();
        }
        Target::Continue(id) => {
            let Some(li) = index_of(&s.scene, id) else { return };
            let Some(back) = world_inverse(s, li) else { return };
            let points = local_points(&draft.nodes, &back);
            s.change(|scene| {
                let t = scene.frame - scene.layers[li].start;
                let l = Arc::make_mut(&mut scene.layers[li]);
                wavy_render::set_shape_points_at(l, t, points);
                l.shape_closed = closed;
            });
        }
        Target::Shape(id) => {
            let Some(li) = index_of(&s.scene, id) else { return };
            let Some(back) = world_inverse(s, li) else { return };
            let mut points = local_points(&draft.nodes, &back);
            s.change(|scene| {
                let t = scene.frame - scene.layers[li].start;
                let l = Arc::make_mut(&mut scene.layers[li]);
                // The outline as it shows now, its Path keys and all.
                let mut whole = wavy_render::shape_points_at(l, t);
                if !whole.is_empty() {
                    if let Some(Json::Object(first)) = points.first_mut() {
                        first.insert("break", Json::Bool(true));
                    }
                }
                let fresh = whole.is_empty();
                whole.extend(points);
                wavy_render::set_shape_points_at(l, t, whole);
                if fresh {
                    l.shape_closed = closed;
                    l.shape_fill = closed;
                }
            });
        }
    }
}

/// The path being drawn, over the viewer.
pub fn draw(painter: &egui::Painter, draft: &Draft, to_screen: &dyn Fn(f64, f64) -> Pos2, hover: Option<Pos2>) {
    let colour = Color32::from_rgb(0x2D, 0x8C, 0xFF);
    let stroke = Stroke::new(1.5, colour);
    let at = |n: &Node| to_screen(n.p.0, n.p.1);
    for pair in draft.nodes.windows(2) {
        let (a, b) = (pair[0], pair[1]);
        let points = [at(&a), to_screen(a.p.0 + a.o.0, a.p.1 + a.o.1), to_screen(b.p.0 + b.i.0, b.p.1 + b.i.1), at(&b)];
        painter.add(Shape::CubicBezier(egui::epaint::CubicBezierShape::from_points_stroke(points, false, Color32::TRANSPARENT, stroke)));
    }
    if let (Some(last), Some(h)) = (draft.nodes.last(), hover) {
        if !draft.dragging {
            painter.line_segment([at(last), h], Stroke::new(1.0, colour.gamma_multiply(0.6)));
        }
    }
    for (k, n) in draft.nodes.iter().enumerate() {
        let p = at(n);
        for h in [n.i, n.o] {
            if h.0.abs() + h.1.abs() > 0.01 {
                let q = to_screen(n.p.0 + h.0, n.p.1 + h.1);
                painter.line_segment([p, q], Stroke::new(1.0, colour));
                painter.circle_filled(q, 2.5, colour);
            }
        }
        let size = if k == 0 { 4.0 } else { 3.0 };
        painter.rect_filled(egui::Rect::from_center_size(p, Vec2::splat(size * 2.0)), 0.0, if k == 0 { Color32::WHITE } else { colour });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_shape_closed_a_mask_and_a_path_let_go() {
        let none = egui::Modifiers::NONE;
        // Nothing chosen: a new Shape Layer, closed on its first point.
        let mut s = State::for_tests();
        press(&mut s, (100.0, 100.0), false, 1.0, none);
        release(&mut s);
        press(&mut s, (300.0, 100.0), false, 1.0, none);
        drag(&mut s, (350.0, 150.0), none);
        release(&mut s);
        press(&mut s, (200.0, 300.0), false, 1.0, none);
        release(&mut s);
        press(&mut s, (102.0, 101.0), false, 1.0, none);
        assert!(s.viewer.path.is_none());
        assert_eq!(s.scene.layers.len(), 1);
        let l = &s.scene.layers[0];
        assert_eq!((l.kind.to_string().as_str(), l.shape_kind.to_string().as_str(), l.shape_points.len(), l.shape_closed), ("shape", "path", 3, true));
        assert_eq!((l.p[0].base, l.p[1].base), (200.0, 200.0));
        let second = l.shape_points[1].as_object().unwrap();
        assert_eq!(second.get("out").and_then(Json::as_array).map(|a| a[0].to_double(0.0)), Some(50.0));
        assert_eq!(s.history.steps().0, 1, "one step for the new layer and its path");
        // An open path taken up at its first point: turned round and drawn on,
        // one step.
        let mut o = State::for_tests();
        press(&mut o, (100.0, 100.0), false, 1.0, none);
        release(&mut o);
        press(&mut o, (300.0, 100.0), false, 1.0, none);
        release(&mut o);
        finish(&mut o, false);
        press(&mut o, (101.0, 100.0), false, 1.0, none);
        assert!(matches!(o.viewer.path.as_ref().map(|d| &d.target), Some(Target::Continue(_))));
        drag(&mut o, (101.0, 150.0), egui::Modifiers::ALT);
        release(&mut o);
        press(&mut o, (100.0, 300.0), false, 1.0, none);
        release(&mut o);
        finish(&mut o, false);
        let l = &o.scene.layers[0];
        assert_eq!((o.scene.layers.len(), l.shape_points.len(), l.shape_closed, o.history.steps().0), (1, 3, false, 2));
        // A text layer chosen: the Mask tool draws on it.
        s.add("text");
        let text = s.chosen.unwrap();
        for at in [(10.0, 10.0), (60.0, 10.0), (60.0, 60.0)] {
            press(&mut s, at, true, 1.0, none);
            release(&mut s);
        }
        finish(&mut s, true);
        assert_eq!(s.scene.layers[text].masks.len(), 1);
        // Let go: the layer made for it goes with it.
        let mut s = State::for_tests();
        press(&mut s, (5.0, 5.0), false, 1.0, none);
        assert_eq!(s.scene.layers.len(), 1);
        cancel(&mut s);
        assert!(s.scene.layers.is_empty());
    }
}
