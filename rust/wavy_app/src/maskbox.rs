//! The Mask Transform Box (main.cpp's maskTransformBox, beginMaskBox,
//! maskBoxPress, maskBoxMoveTo, maskBoxHoverAt, maskBoxKey and paintMaskBox):
//! Layer > Mask Transform Box, Ctrl+T while a mask is chosen with the Select
//! tool, or a double-click on a mask. A frame round the chosen masks'
//! outlines that moves them (dragged inside), scales them (by its handles --
//! Shift keeps their proportions, Ctrl scales about the centre mark) and
//! turns them (dragged just outside it; Shift in steps of 15 degrees), all of
//! them at once.
//!
//! The frame takes the unit square to the layer's own coordinates and turns
//! with the masks; the centre mark is the point they turn and scale about, in
//! the unit square, dragged where it is wanted. A drag works from the
//! outlines and the frame as they were when it began, and is one undo step.
//! Enter or Esc ends it.

use std::sync::Arc;

use eframe::egui::{self, Color32, Key, Modifiers, Pos2, Shape, Stroke};
use wavy_core::project::frame::Frames;
use wavy_core::project::transform::Transform;
use wavy_core::project::{Json, Layer, Object, Wtf8};
use wavy_render::maskshapes;

use crate::app::State;
use crate::preview::Tool;

type Point = (f64, f64);

/// The handles in the unit square, clockwise from the top left: the corners
/// and the middles of the sides between them.
const HANDLES: [Point; 8] = [(0.0, 0.0), (0.5, 0.0), (1.0, 0.0), (1.0, 0.5), (1.0, 1.0), (0.5, 1.0), (0.0, 1.0), (0.0, 0.5)];

/// A QTransform kept as its six numbers (it holds cells, so the state keeps
/// these instead).
type Six = [f64; 6];

fn six(t: &Transform) -> Six {
    [t.m11(), t.m12(), t.m21(), t.m22(), t.dx(), t.dy()]
}

fn tx(m: &Six) -> Transform {
    Transform::affine(m[0], m[1], m[2], m[3], m[4], m[5])
}

fn rotated(degrees: f64) -> Transform {
    let mut t = Transform::identity();
    t.rotate(degrees);
    t
}

/// The box standing on a layer.
struct Standing {
    layer: Wtf8,
    masks: Vec<usize>,
    /// From the unit square to the layer's coordinates.
    frame: Six,
    centre: Point,
    /// The outlines the box was last fitted to: outlines changed any other way
    /// (an undo, another frame of a keyed Mask Path) fit it again.
    shown: Vec<Vec<Json>>,
}

/// What a press on the box is doing.
struct Drag {
    /// 0 inside, 1 to 8 a handle (clockwise from the top left), 9 just
    /// outside, 10 the centre mark.
    part: u8,
    /// From the Main to the layer's coordinates, and back.
    back: Six,
    world: Six,
    frame: Six,
    centre: Point,
    press_main: Point,
    press_local: Point,
    grab: Point,
    outlines: Vec<Vec<Json>>,
    kept: bool,
}

#[derive(Default)]
pub struct MaskBox {
    standing: Option<Standing>,
    drag: Option<Drag>,
    /// The part the cursor was last given for.
    hover: i32,
}

impl MaskBox {
    pub fn is_standing(&self) -> bool {
        self.standing.is_some()
    }
}

fn add(a: Point, b: Point) -> Point {
    (a.0 + b.0, a.1 + b.1)
}

fn sub(a: Point, b: Point) -> Point {
    (a.0 - b.0, a.1 - b.1)
}

fn world(s: &State, li: usize) -> Transform {
    Frames::new(&s.scene).world_transform(li, s.scene.frame)
}

fn mask_object(l: &Layer, mask: usize) -> Object {
    l.masks[mask].as_object().cloned().unwrap_or_else(Object::new)
}

fn carry(s: &State, li: usize, mask: usize) -> Point {
    let l = &s.scene.layers[li];
    maskshapes::offset_at(l, &mask_object(l, mask), &Frames::new(&s.scene), li, s.scene.frame - l.start)
}

/// The outlines of the box's masks at the playhead, as they are.
fn outlines_of(s: &State, li: usize, masks: &[usize]) -> Vec<Vec<Json>> {
    let l = &s.scene.layers[li];
    let t = s.scene.frame - l.start;
    masks.iter().filter(|&&m| m < l.masks.len()).map(|&m| maskshapes::points_at(l, m, t)).collect()
}

/// An outline moved, scaled or turned by `by`, in the layer's coordinates as
/// it is shown (its Track Mask carry on): each point taken there, its handles
/// with it.
fn transformed_outline(points: &[Json], by: &Transform, carry: Point) -> Vec<Json> {
    points
        .iter()
        .map(|node| {
            let mut o = node.as_object().cloned().unwrap_or_else(Object::new);
            let at = add(maskshapes::point(node, "p"), carry);
            let moved = by.map(at.0, at.1);
            for key in ["in", "out"] {
                if o.get(key).and_then(Json::as_array).is_some_and(|a| a.len() >= 2) {
                    let h = add(at, maskshapes::point(node, key));
                    let h = by.map(h.0, h.1);
                    o.insert(key, maskshapes::pair(sub(h, moved)));
                }
            }
            o.insert("p", maskshapes::pair(sub(moved, carry)));
            Json::Object(o)
        })
        .collect()
}

/// The box of a cubic's extent along one axis: where its slope is nought.
fn extrema(a: f64, b: f64, c: f64, d: f64) -> Vec<f64> {
    // The derivative of the Bezier, a quadratic in t.
    let (qa, qb, qc) = (-a + 3.0 * b - 3.0 * c + d, 2.0 * (a - 2.0 * b + c), b - a);
    let mut at = Vec::new();
    if qa.abs() < 1e-12 {
        if qb.abs() > 1e-12 {
            at.push(-qc / qb);
        }
    } else {
        let disc = qb * qb - 4.0 * qa * qc;
        if disc >= 0.0 {
            let root = disc.sqrt();
            at.push((-qb + root) / (2.0 * qa));
            at.push((-qb - root) / (2.0 * qa));
        }
    }
    at.retain(|t| *t > 0.0 && *t < 1.0);
    at
}

/// The bounds of an outline's path as Qt gives them (the curves' own
/// extents, not their handles'): left, top, right, bottom.
fn outline_bounds(points: &[Json], closed: bool) -> Option<(f64, f64, f64, f64)> {
    let mut found: Option<(f64, f64, f64, f64)> = None;
    let mut take = |p: Point| {
        found = Some(match found {
            Some((l, t, r, b)) => (l.min(p.0), t.min(p.1), r.max(p.0), b.max(p.1)),
            None => (p.0, p.1, p.0, p.1),
        });
    };
    for (i, node) in points.iter().enumerate() {
        take(maskshapes::point(node, "p"));
        let Some(j) = maskshapes::next_node(points, i, closed) else { continue };
        let (p0, p3) = (maskshapes::point(node, "p"), maskshapes::point(&points[j], "p"));
        let (out, inn) = (maskshapes::point(node, "out"), maskshapes::point(&points[j], "in"));
        if out == (0.0, 0.0) && inn == (0.0, 0.0) {
            continue;
        }
        let (p1, p2) = (add(p0, out), add(p3, inn));
        let mut ts = extrema(p0.0, p1.0, p2.0, p3.0);
        ts.extend(extrema(p0.1, p1.1, p2.1, p3.1));
        for t in ts {
            let u = 1.0 - t;
            let (a, b, c, d) = (u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t);
            take((a * p0.0 + b * p1.0 + c * p2.0 + d * p3.0, a * p0.1 + b * p1.1 + c * p2.1 + d * p3.1));
        }
    }
    found
}

/// maskBoxAround: a frame round the outlines of `masks` at the layer's time
/// `t`: their bounds in its coordinates, a unit wide and high at the least (a
/// straight line still has a box to scale it by).
fn box_around(s: &State, li: usize, masks: &[usize]) -> Six {
    let l = &s.scene.layers[li];
    let t = s.scene.frame - l.start;
    let (mut left, mut top, mut right, mut bottom) = (0.0, 0.0, 0.0, 0.0);
    let mut any = false;
    for &m in masks {
        if m >= l.masks.len() {
            continue;
        }
        let points = maskshapes::points_at(l, m, t);
        if points.is_empty() {
            continue;
        }
        let closed = maskshapes::closed(&mask_object(l, m));
        let c = carry(s, li, m);
        let Some((a, b, c2, d)) = outline_bounds(&points, closed) else { continue };
        let (a, b, c2, d) = (a + c.0, b + c.1, c2 + c.0, d + c.1);
        if any {
            left = f64::min(left, a);
            top = f64::min(top, b);
            right = f64::max(right, c2);
            bottom = f64::max(bottom, d);
        } else {
            (left, top, right, bottom) = (a, b, c2, d);
        }
        any = true;
    }
    if right - left < 1.0 {
        let middle = (left + right) / 2.0;
        left = middle - 0.5;
        right = middle + 0.5;
    }
    if bottom - top < 1.0 {
        let middle = (top + bottom) / 2.0;
        top = middle - 0.5;
        bottom = middle + 0.5;
    }
    [right - left, 0.0, 0.0, bottom - top, left, top]
}

/// beginMaskBox: a box round `masks` of layer `li` (those with an outline
/// here). False when there are none.
pub fn begin(s: &mut State, li: usize, masks: Vec<usize>) -> bool {
    let Some(l) = s.scene.layers.get(li) else { return false };
    let t = s.scene.frame - l.start;
    let mut masks: Vec<usize> = masks.into_iter().filter(|&m| m < l.masks.len() && !maskshapes::points_at(l, m, t).is_empty()).collect();
    masks.sort_unstable();
    masks.dedup();
    if masks.is_empty() {
        return false;
    }
    let frame = box_around(s, li, &masks);
    let shown = outlines_of(s, li, &masks);
    s.mask_box.standing = Some(Standing { layer: s.scene.layers[li].id.clone(), masks, frame, centre: (0.5, 0.5), shown });
    s.mask_box.drag = None;
    crate::maskedit::let_go(s);
    s.masks.vertex = None;
    true
}

/// endMaskBox.
pub fn end(s: &mut State) {
    s.mask_box.standing = None;
    s.mask_box.drag = None;
    s.mask_box.hover = -2;
}

/// maskBoxLayer: the layer the box is on, while it still stands -- the Select
/// tool, its layer chosen in the Main shown, its masks there. Fitted again to
/// outlines changed some other way.
fn standing_layer(s: &mut State) -> Option<usize> {
    let standing = s.mask_box.standing.as_ref()?;
    let li = s.chosen.filter(|&i| s.scene.layers.get(i).is_some_and(|l| l.id == standing.layer && l.group_id == s.group));
    let ok = s.viewer.tool == Tool::Select
        && s.viewer.typing.is_none()
        && s.viewer.side.view == 0
        && li.is_some_and(|i| !standing.masks.is_empty() && standing.masks.iter().all(|&m| m < s.scene.layers[i].masks.len()));
    let Some(li) = li.filter(|_| ok) else {
        end(s);
        return None;
    };
    if s.mask_box.drag.is_none() {
        let masks = s.mask_box.standing.as_ref().map(|b| b.masks.clone()).unwrap_or_default();
        let now = outlines_of(s, li, &masks);
        if s.mask_box.standing.as_ref().is_some_and(|b| b.shown != now) {
            let frame = box_around(s, li, &masks);
            if let Some(b) = s.mask_box.standing.as_mut() {
                b.frame = frame;
                b.centre = (0.5, 0.5);
                b.shown = now;
            }
        }
    }
    Some(li)
}

/// What of the box is under `at` on the screen: 1 to 8 a handle, 10 the
/// centre mark, 0 inside, 9 just outside (within 50 pixels), -1 none of it.
fn part_at(s: &State, li: usize, at: Pos2, to_screen: &dyn Fn(f64, f64) -> Pos2) -> i32 {
    let Some(b) = &s.mask_box.standing else { return -1 };
    let unit = tx(&b.frame).then(&world(s, li));
    let screen = |p: Point| {
        let m = unit.map(p.0, p.1);
        to_screen(m.0, m.1)
    };
    for (i, h) in HANDLES.iter().enumerate() {
        if screen(*h).distance(at) <= 6.0 {
            return i as i32 + 1;
        }
    }
    if screen(b.centre).distance(at) <= 7.0 {
        return 10;
    }
    let corners: Vec<Pos2> = [(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)].iter().map(|&c| screen(c)).collect();
    // Inside: an even-odd test.
    let mut inside = false;
    for i in 0..4 {
        let (a, c) = (corners[i], corners[(i + 1) % 4]);
        if (a.y > at.y) != (c.y > at.y) && at.x < (c.x - a.x) * (at.y - a.y) / (c.y - a.y) + a.x {
            inside = !inside;
        }
    }
    if inside {
        return 0;
    }
    // Within 50 pixels of its edge.
    let near = (0..4).any(|i| {
        let (a, c) = (corners[i], corners[(i + 1) % 4]);
        let d = c - a;
        let len2 = d.length_sq();
        let u = if len2 > 0.0 { ((at - a).dot(d) / len2).clamp(0.0, 1.0) } else { 0.0 };
        (a + d * u).distance(at) <= 50.0
    });
    if near {
        9
    } else {
        -1
    }
}

/// A press with the box standing: the part under it grabbed; away from the
/// box, the box ended and the press left to what lies under it. True when the
/// box took it.
pub fn press(s: &mut State, at: Pos2, main: Point, to_screen: &dyn Fn(f64, f64) -> Pos2) -> bool {
    let Some(li) = standing_layer(s) else { return false };
    let part = part_at(s, li, at, to_screen);
    if part < 0 {
        end(s);
        return false;
    }
    let w = world(s, li);
    let (Some(back), Some(b)) = (w.inverted(), s.mask_box.standing.as_ref()) else { return true };
    let Some(to_unit) = tx(&b.frame).inverted() else { return true };
    let press_local = back.map(main.0, main.1);
    let mut grab = (0.0, 0.0);
    // What is grabbed stays as far from the pointer as it was.
    let under = to_unit.map(press_local.0, press_local.1);
    if (1..=8).contains(&part) {
        grab = sub(HANDLES[part as usize - 1], under);
    }
    if part == 10 {
        grab = sub(b.centre, under);
    }
    let outlines = outlines_of(s, li, &b.masks);
    let drag = Drag { part: part as u8, back: six(&back), world: six(&w), frame: b.frame, centre: b.centre, press_main: main, press_local, grab, outlines, kept: false };
    s.mask_box.drag = Some(drag);
    true
}

pub fn dragging(s: &State) -> bool {
    s.mask_box.drag.is_some()
}

/// The grabbed part follows the pointer (`main`, in the Main), the outlines
/// given again from how they were when the drag began, so nothing drifts on
/// the way.
pub fn drag(s: &mut State, main: Point, modifiers: Modifiers) {
    let Some(d) = s.mask_box.drag.as_ref() else { return };
    let Some(li) = s.chosen.filter(|&i| s.scene.layers.get(i).is_some_and(|l| s.mask_box.standing.as_ref().is_some_and(|b| b.layer == l.id))) else { return };
    let Some(to_unit) = tx(&d.frame).inverted() else { return };
    let (back, w, frame0) = (tx(&d.back), tx(&d.world), tx(&d.frame));
    let local = back.map(main.0, main.1);
    if d.part == 10 {
        let u = to_unit.map(local.0, local.1);
        let centre = add(u, d.grab);
        if let Some(b) = s.mask_box.standing.as_mut() {
            b.centre = centre;
        }
        return;
    }
    let (by, frame);
    if d.part == 0 {
        // Moved; with Shift only across or only up and down the viewer,
        // whichever way the pointer has gone further.
        let mut went = sub(main, d.press_main);
        if modifiers.shift {
            if went.0.abs() >= went.1.abs() {
                went.1 = 0.0;
            } else {
                went.0 = 0.0;
            }
        }
        let there = back.map(d.press_main.0 + went.0, d.press_main.1 + went.1);
        let shift = sub(there, d.press_local);
        by = Transform::from_translate(shift.0, shift.1);
        frame = frame0.then(&by);
    } else if d.part <= 8 {
        // Scaled from the handle opposite, or with Ctrl about the centre mark;
        // a side's middle scales one way only.
        let handle = HANDLES[d.part as usize - 1];
        let from = if modifiers.command { d.centre } else { (1.0 - handle.0, 1.0 - handle.1) };
        let u = add(to_unit.map(local.0, local.1), d.grab);
        let across = handle.1 == 0.5;
        let up_down = handle.0 == 0.5;
        let ratio = |now: f64, fixed: f64, was: f64| if (was - fixed).abs() > 1e-9 { (now - fixed) / (was - fixed) } else { 1.0 };
        let mut sx = if up_down { 1.0 } else { ratio(u.0, from.0, handle.0) };
        let mut sy = if across { 1.0 } else { ratio(u.1, from.1, handle.1) };
        if modifiers.shift {
            if across {
                sy = sx;
            } else if up_down {
                sx = sy;
            } else {
                // Proportions kept: as far along the diagonal as the pointer has gone.
                let diagonal = sub(handle, from);
                let went = sub(u, from);
                let length = diagonal.0 * diagonal.0 + diagonal.1 * diagonal.1;
                let k = if length > 1e-12 { (went.0 * diagonal.0 + went.1 * diagonal.1) / length } else { 1.0 };
                sx = k;
                sy = k;
            }
        }
        let kept = |v: f64| if v.abs() < 1e-3 { if v < 0.0 { -1e-3 } else { 1e-3 } } else { v };
        let scaled = Transform::from_translate(-from.0, -from.1).then(&Transform::from_scale(kept(sx), kept(sy))).then(&Transform::from_translate(from.0, from.1));
        by = to_unit.then(&scaled).then(&frame0);
        frame = scaled.then(&frame0);
    } else {
        // Turned about the centre mark as far as the pointer has gone round it
        // in the viewer; Shift in steps of 15 degrees.
        let pivot = frame0.map(d.centre.0, d.centre.1);
        let mark = w.map(pivot.0, pivot.1);
        let (was, now) = (sub(d.press_main, mark), sub(main, mark));
        let mut degrees = (now.1.atan2(now.0) - was.1.atan2(was.0)) * 180.0 / std::f64::consts::PI;
        // A mirrored layer turns the other way.
        if w.m11() * w.m22() - w.m12() * w.m21() < 0.0 {
            degrees = -degrees;
        }
        if modifiers.shift {
            degrees = (degrees / 15.0).round() * 15.0;
        }
        by = Transform::from_translate(-pivot.0, -pivot.1).then(&rotated(degrees)).then(&Transform::from_translate(pivot.0, pivot.1));
        frame = frame0.then(&by);
    }
    let outlines = d.outlines.clone();
    let kept = d.kept;
    let masks = s.mask_box.standing.as_ref().map(|b| b.masks.clone()).unwrap_or_default();
    if !kept {
        s.history.checkpoint(&s.scene);
        if let Some(d) = s.mask_box.drag.as_mut() {
            d.kept = true;
        }
    }
    let t = s.scene.frame - s.scene.layers[li].start;
    let carries: Vec<Point> = masks.iter().map(|&m| if m < s.scene.layers[li].masks.len() { carry(s, li, m) } else { (0.0, 0.0) }).collect();
    {
        let l = Arc::make_mut(&mut s.scene.layers[li]);
        for (i, &m) in masks.iter().enumerate() {
            if m >= l.masks.len() || i >= outlines.len() {
                continue;
            }
            maskshapes::set_points_at(l, m, t, transformed_outline(&outlines[i], &by, carries[i]));
        }
    }
    let shown = outlines_of(s, li, &masks);
    if let Some(b) = s.mask_box.standing.as_mut() {
        b.frame = six(&frame);
        b.shown = shown;
    }
    s.dirty = true;
    s.changes += 1;
}

pub fn release(s: &mut State) {
    s.mask_box.drag = None;
}

/// A cursor for what a press at `at` would do, with no button down.
pub fn hover(s: &mut State, at: Option<Pos2>, to_screen: &dyn Fn(f64, f64) -> Pos2) -> Option<egui::CursorIcon> {
    let li = standing_layer(s)?;
    let part = at.map_or(-1, |at| part_at(s, li, at, to_screen));
    s.mask_box.hover = part;
    use egui::CursorIcon as Icon;
    match part {
        p if p < 0 => None,
        0 | 10 => Some(Icon::Move),
        9 => Some(Icon::Grab),
        p => {
            // The way the handle pulls on the screen: across, up and down, or
            // along a diagonal.
            let b = s.mask_box.standing.as_ref()?;
            let unit = tx(&b.frame).then(&world(s, li));
            let (h, c) = (unit.map(HANDLES[p as usize - 1].0, HANDLES[p as usize - 1].1), unit.map(0.5, 0.5));
            let (h, c) = (to_screen(h.0, h.1), to_screen(c.0, c.1));
            let degrees = f64::from(h.y - c.y).atan2(f64::from(h.x - c.x)) * 180.0 / std::f64::consts::PI;
            Some(match (((degrees + 360.0 + 22.5) % 180.0) / 45.0).floor() as i32 & 3 {
                0 => Icon::ResizeHorizontal,
                1 => Icon::ResizeNwSe,
                2 => Icon::ResizeVertical,
                _ => Icon::ResizeNeSw,
            })
        }
    }
}

/// Enter, Return or Esc end the box.
pub fn keys(ctx: &egui::Context, s: &mut State) {
    if s.mask_box.standing.is_none() || ctx.egui_wants_keyboard_input() {
        return;
    }
    let pressed = |k: Key| ctx.input_mut(|i| i.consume_key(Modifiers::NONE, k));
    if pressed(Key::Enter) || pressed(Key::Escape) {
        end(s);
    }
}

/// The box: its frame, a square at each handle, and the centre mark.
pub fn draw(painter: &egui::Painter, s: &mut State, to_screen: &dyn Fn(f64, f64) -> Pos2) {
    let Some(li) = standing_layer(s) else { return };
    let Some(b) = s.mask_box.standing.as_ref() else { return };
    let unit = tx(&b.frame).then(&world(s, li));
    let screen = |p: Point| {
        let m = unit.map(p.0, p.1);
        to_screen(m.0, m.1)
    };
    let corners: Vec<Pos2> = [(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)].iter().map(|&c| screen(c)).collect();
    painter.add(Shape::closed_line(corners.clone(), Stroke::new(3.0, Color32::from_black_alpha(160))));
    painter.add(Shape::closed_line(corners, Stroke::new(1.2, Color32::WHITE)));
    for h in HANDLES {
        let c = screen(h);
        let square = egui::Rect::from_center_size(c, egui::vec2(7.0, 7.0));
        painter.rect_filled(square, 0.0, Color32::WHITE);
        painter.rect_stroke(square, 0.0, Stroke::new(1.0, Color32::from_black_alpha(200)), egui::StrokeKind::Middle);
    }
    let mark = screen(b.centre);
    for (colour, width) in [(Color32::from_black_alpha(180), 3.0), (Color32::WHITE, 1.2)] {
        let stroke = Stroke::new(width, colour);
        painter.circle_stroke(mark, 5.0, stroke);
        painter.line_segment([mark - egui::vec2(9.0, 0.0), mark + egui::vec2(9.0, 0.0)], stroke);
        painter.line_segment([mark - egui::vec2(0.0, 9.0), mark + egui::vec2(0.0, 9.0)], stroke);
    }
}

/// The mask of layer `li` whose point or outline is under `at` (the chosen one
/// first), or None (maskAt).
pub fn mask_at(s: &State, li: usize, at: Pos2, to_screen: &dyn Fn(f64, f64) -> Pos2) -> Option<usize> {
    let l = s.scene.layers.get(li)?;
    let w = world(s, li);
    let t = s.scene.frame - l.start;
    let chosen = crate::maskedit::chosen_mask(s, li);
    let order: Vec<usize> = chosen.into_iter().chain((0..l.masks.len()).filter(|&m| Some(m) != chosen)).collect();
    for m in order {
        let points = maskshapes::points_at(l, m, t);
        if points.is_empty() {
            continue;
        }
        let c = carry(s, li, m);
        let screen = |p: Point| {
            let q = add(p, c);
            let m = w.map(q.0, q.1);
            to_screen(m.0, m.1)
        };
        if points.iter().any(|n| screen(maskshapes::point(n, "p")).distance(at) <= 7.0) {
            return Some(m);
        }
        if points.len() < 2 {
            continue;
        }
        let closed = maskshapes::closed(&mask_object(l, m));
        for i in 0..points.len() {
            let Some(j) = maskshapes::next_node(&points, i, closed) else { continue };
            let (p0, p3) = (maskshapes::point(&points[i], "p"), maskshapes::point(&points[j], "p"));
            let (p1, p2) = (add(p0, maskshapes::point(&points[i], "out")), add(p3, maskshapes::point(&points[j], "in")));
            // A line is a stroke 10 wide: within 5 pixels of it.
            let mut previous = screen(p0);
            for k in 1..=24 {
                let u = f64::from(k) / 24.0;
                let v = 1.0 - u;
                let (a, b2, c2, d) = (v * v * v, 3.0 * v * v * u, 3.0 * v * u * u, u * u * u);
                let here = screen((a * p0.0 + b2 * p1.0 + c2 * p2.0 + d * p3.0, a * p0.1 + b2 * p1.1 + c2 * p2.1 + d * p3.1));
                let seg = here - previous;
                let len2 = seg.length_sq();
                let f = if len2 > 0.0 { ((at - previous).dot(seg) / len2).clamp(0.0, 1.0) } else { 0.0 };
                if (previous + seg * f).distance(at) <= 5.0 {
                    return Some(m);
                }
                previous = here;
            }
        }
    }
    None
}

/// maskTransformBox: the box round the chosen layer's masks -- the one chosen
/// in the viewer, else (unless only a chosen one is asked for) all of them --
/// with the Select tool in hand. False when there is no layer with masks to
/// put it on.
pub fn open(s: &mut State, only_chosen: bool, masks: Vec<usize>) -> bool {
    let Some(li) = s.chosen.filter(|&i| s.scene.layers.get(i).is_some_and(|l| !l.masks.is_empty() && l.group_id == s.group)) else { return false };
    if s.viewer.side.view != 0 {
        return false;
    }
    let mut masks = masks;
    if masks.is_empty() {
        masks.extend(crate::maskedit::chosen_mask(s, li));
    }
    if masks.is_empty() && !only_chosen {
        masks = (0..s.scene.layers[li].masks.len()).collect();
    }
    if masks.is_empty() {
        return false;
    }
    if s.viewer.tool != Tool::Select {
        crate::preview::set_tool(s, Tool::Select);
    }
    if !begin(s, li, masks.clone()) {
        return false;
    }
    let first = s.mask_box.standing.as_ref().and_then(|b| b.masks.first().copied());
    let chosen = crate::maskedit::chosen_mask(s, li);
    if chosen.is_none_or(|c| !masks.contains(&c)) {
        if let Some(first) = first {
            s.masks.selected = Some((s.scene.layers[li].id.clone(), first));
        }
    }
    s.status = "Mask Transform Box: drag inside to move, a handle to scale (Shift keeps the proportions, Ctrl scales about the centre mark), just outside to turn (Shift in 15-degree steps). Enter or Esc when done.".into();
    true
}

/// Layer > Mask Transform Box.
pub fn command(s: &mut State) {
    if !open(s, false, Vec::new()) {
        s.status = "Mask Transform Box: select a layer with masks in the Main first.".into();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use wavy_core::project::slot;

    /// A 200 x 100 Main with a layer at its middle and a square mask of 80
    /// round the layer's middle: (60, 10) to (140, 90) in the Main.
    fn state() -> State {
        let mut s = State::for_tests();
        s.change(|scene| {
            scene.width = 200;
            scene.height = 100;
            scene.layers.clear();
        });
        s.change(|scene| {
            wavy_core::edit::add_layer(scene, "rect", &Wtf8::new());
        });
        s.change(|scene| {
            let l = Arc::make_mut(&mut scene.layers[0]);
            l.p[slot::POSITION_X].base = 100.0;
            l.p[slot::POSITION_Y].base = 50.0;
        });
        s.select_ids(&[s.scene.layers[0].id.clone()]);
        crate::maskedit::test_mask(&mut s);
        s
    }

    fn corners(s: &State) -> Vec<Point> {
        crate::maskedit::test_points(s)
    }

    fn near(a: Point, b: Point) -> bool {
        (a.0 - b.0).abs() < 1e-6 && (a.1 - b.1).abs() < 1e-6
    }

    #[test]
    fn a_box_round_the_mask_moves_scales_and_turns_it() {
        let mut s = state();
        let to_screen = |x: f64, y: f64| Pos2::new(x as f32, y as f32);
        assert!(open(&mut s, false, Vec::new()), "{}", s.status);
        assert!(s.mask_box.is_standing());
        let b = s.mask_box.standing.as_ref().unwrap();
        assert_eq!(b.frame, [80.0, 0.0, 0.0, 80.0, -40.0, -40.0]);
        let steps = s.history.steps().0;
        // Dragged inside (away from the handles and the mark), by (10, -5): the
        // mask moves; one step to undo.
        assert!(press(&mut s, Pos2::new(80.0, 30.0), (80.0, 30.0), &to_screen));
        drag(&mut s, (90.0, 25.0), Modifiers::NONE);
        drag(&mut s, (90.0, 25.0), Modifiers::NONE);
        release(&mut s);
        assert!(near(corners(&s)[0], (-30.0, -45.0)), "{:?}", corners(&s));
        assert_eq!(s.history.steps().0, steps + 1);
        // The bottom right handle (at (150, 85) now) pulled to (170, 105): the
        // mask is 100 wide and 100 high from its top left.
        assert!(press(&mut s, Pos2::new(150.0, 85.0), (150.0, 85.0), &to_screen));
        drag(&mut s, (170.0, 105.0), Modifiers::NONE);
        release(&mut s);
        let c = corners(&s);
        assert!(near(c[0], (-30.0, -45.0)) && near(c[2], (70.0, 55.0)), "{c:?}");
        assert_eq!(s.history.steps().0, steps + 2);
        // A press away from the box ends it and is left to what lies under it.
        assert!(!press(&mut s, Pos2::new(-500.0, -500.0), (-500.0, -500.0), &to_screen));
        assert!(!s.mask_box.is_standing());
    }

    #[test]
    fn dragged_just_outside_it_turns_the_masks_about_the_centre_mark() {
        let mut s = state();
        let to_screen = |x: f64, y: f64| Pos2::new(x as f32, y as f32);
        assert!(open(&mut s, false, Vec::new()));
        // The box is (60, 10) to (140, 90) in the Main, its mark at (100, 50).
        // Pressed to the right of it, 10 out, and dragged up to 10 above the mark's
        // height: a quarter turn anticlockwise in the viewer.
        assert!(press(&mut s, Pos2::new(160.0, 50.0), (160.0, 50.0), &to_screen));
        assert_eq!(s.mask_box.drag.as_ref().unwrap().part, 9);
        drag(&mut s, (100.0, 0.0), Modifiers::NONE);
        release(&mut s);
        let c = corners(&s);
        // Its top left (-40, -40) went to (-40, 40): a quarter turn anticlockwise on screen.
        assert!(near(c[0], (-40.0, 40.0)), "{c:?}");
        assert!(near(c[1], (-40.0, -40.0)), "{c:?}");
        // Esc-like end: Enter or Esc ends it, through end().
        end(&mut s);
        assert!(!s.mask_box.is_standing());
    }

    #[test]
    fn the_centre_mark_moves_alone_and_ctrl_scales_about_it() {
        let mut s = state();
        let to_screen = |x: f64, y: f64| Pos2::new(x as f32, y as f32);
        assert!(open(&mut s, false, Vec::new()));
        let steps = s.history.steps().0;
        // The mark dragged to the box's top left corner (60, 10).
        assert!(press(&mut s, Pos2::new(100.0, 50.0), (100.0, 50.0), &to_screen));
        assert_eq!(s.mask_box.drag.as_ref().unwrap().part, 10);
        drag(&mut s, (60.0, 10.0), Modifiers::NONE);
        release(&mut s);
        assert_eq!(s.history.steps().0, steps, "the mark moves no outline");
        assert!(near(s.mask_box.standing.as_ref().unwrap().centre, (0.0, 0.0)), "{:?}", s.mask_box.standing.as_ref().unwrap().centre);
        // The bottom right handle at (140, 90), Ctrl: scaled about that mark, twice as big.
        assert!(press(&mut s, Pos2::new(140.0, 90.0), (140.0, 90.0), &to_screen));
        drag(&mut s, (220.0, 170.0), Modifiers::COMMAND);
        release(&mut s);
        let c = corners(&s);
        assert!(near(c[0], (-40.0, -40.0)) && near(c[2], (120.0, 120.0)), "{c:?}");
    }

    #[test]
    fn a_double_click_finds_the_mask_under_it_and_a_box_asks_for_masks() {
        let mut s = state();
        let to_screen = |x: f64, y: f64| Pos2::new(x as f32, y as f32);
        // On the top edge of the square, in the Main (100, 10).
        assert_eq!(mask_at(&s, 0, Pos2::new(100.0, 12.0), &to_screen), Some(0));
        assert_eq!(mask_at(&s, 0, Pos2::new(100.0, 30.0), &to_screen), None);
        s.masks.selected = None;
        // Asked for a chosen one only, none is chosen: no box.
        assert!(!open(&mut s, true, Vec::new()));
        assert!(open(&mut s, true, vec![0]));
        assert!(s.mask_box.is_standing());
        // A layer with no masks has no box to ask for.
        end(&mut s);
        s.change(|scene| Arc::make_mut(&mut scene.layers[0]).masks.clear());
        command(&mut s);
        assert_eq!(s.status, "Mask Transform Box: select a layer with masks in the Main first.");
    }
}
