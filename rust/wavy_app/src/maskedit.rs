//! The selected layer's masks in the viewer (maskPress, maskMoveTo,
//! maskPenPress, maskKey, paintMasks): each outline in its colour, dashed
//! while it is switched off; with the Select tool the points of the chosen one
//! -- dragged, their handles too, the whole mask by its outline, Alt on a point
//! turns it smooth or a corner --; with the Pen a click on an outline adds a
//! point, Ctrl on a point takes it away, Alt turns it; Delete takes the chosen
//! point. Each gesture is one undo step.
//!
//! Several points at once, as After Effects chooses them (the Qt program took
//! one): Shift (or Ctrl) on a point adds it or lets it go, a box dragged from
//! a place where no layer is takes the chosen mask's points in it, Alt on an
//! outline takes all its points, Ctrl+A too; dragging one of them moves them
//! all, the arrows nudge them (ten pixels with Shift), Delete takes them.

use std::collections::BTreeSet;
use std::sync::Arc;

use eframe::egui::{self, Color32, Key, Modifiers, Pos2, Shape, Stroke};
use wavy_core::project::frame::Frames;
use wavy_core::project::transform::Transform;
use wavy_core::project::{Json, Layer, Object, Wtf8};
use wavy_render::maskshapes;

use crate::app::State;
use crate::preview::Tool;

type Point = (f64, f64);

/// What is chosen among the viewer's masks.
#[derive(Default)]
pub struct MaskState {
    /// The layer (by id) and the mask.
    pub selected: Option<(Wtf8, usize)>,
    /// The chosen mask's chosen point, its handles shown.
    pub vertex: Option<usize>,
    /// The points chosen with it (it among them): Shift-clicked, boxed, or all
    /// of them -- moved, nudged and taken together.
    pub picked: BTreeSet<usize>,
    grab: Option<Grab>,
    /// A box being dragged round the chosen mask's points.
    boxing: Option<PointBox>,
    /// The press now held is the masks': the layers under it are left be.
    pub took: bool,
}

/// A box dragged from an empty place round mask points, on the screen.
struct PointBox {
    start: Pos2,
    now: Pos2,
    /// Shift (or Ctrl): the points in it are added to those chosen.
    adds: bool,
    /// Far enough from where it began to be a box, not a click.
    moved: bool,
}

struct Grab {
    layer: Wtf8,
    mask: usize,
    vertex: usize,
    /// 0 the point, 1 its in handle, 2 its out handle, 3 the whole outline.
    part: u8,
    /// From the pointer to the part taken, in the layer's own space.
    offset: Point,
    /// Where the part taken was, in the mask's own space: Shift keeps a drag
    /// to one axis from there.
    from: Point,
    /// The undo step has been taken.
    kept: bool,
}

/// The layer whose masks the viewer edits: the chosen one.
fn masked(s: &State) -> Option<usize> {
    s.chosen.filter(|&i| {
        s.scene.layers.get(i).is_some_and(|l| {
            let t = s.scene.frame - l.start;
            !l.masks.is_empty() && l.group_id == s.group && !l.locked && t >= 0.0 && t < l.duration
        })
    })
}

/// The mask chosen on layer `li`, if any.
pub fn chosen_mask(s: &State, li: usize) -> Option<usize> {
    let l = s.scene.layers.get(li)?;
    let (id, m) = s.masks.selected.as_ref()?;
    (*id == l.id && *m < l.masks.len()).then_some(*m)
}

/// The chosen mask's chosen points, `vertex` among them: those chosen with
/// it, or it alone where it was chosen some other way.
pub fn picked_points(s: &State) -> Vec<usize> {
    match s.masks.vertex {
        None => Vec::new(),
        Some(v) if s.masks.picked.contains(&v) => s.masks.picked.iter().copied().collect(),
        Some(v) => vec![v],
    }
}

/// `vertex` alone chosen.
fn pick_only(s: &mut State, vertex: usize) {
    s.masks.picked = [vertex].into_iter().collect();
    s.masks.vertex = Some(vertex);
}

/// No point chosen.
fn let_points_go(s: &mut State) {
    s.masks.picked.clear();
    s.masks.vertex = None;
}

pub(crate) fn object(l: &Layer, mask: usize) -> Object {
    l.masks[mask].as_object().cloned().unwrap_or_else(Object::new)
}

pub(crate) fn carry(s: &State, li: usize, mask: usize) -> Point {
    let l = &s.scene.layers[li];
    let frames = Frames::new(&s.scene);
    maskshapes::offset_at(l, &object(l, mask), &frames, li, s.scene.frame - l.start)
}

pub(crate) fn outline_points(s: &State, li: usize, mask: usize) -> Vec<Json> {
    let l = &s.scene.layers[li];
    maskshapes::points_at(l, mask, s.scene.frame - l.start)
}

/// From a layer's own space (where its masks are) to the Main.
pub(crate) fn world(s: &State, li: usize) -> Transform {
    Frames::new(&s.scene).world_transform(li, s.scene.frame)
}

fn add(a: Point, b: Point) -> Point {
    (a.0 + b.0, a.1 + b.1)
}

fn sub(a: Point, b: Point) -> Point {
    (a.0 - b.0, a.1 - b.1)
}

/// The segment from point `i` to `j`: its four control points.
pub(crate) fn segment(points: &[Json], i: usize, j: usize) -> [Point; 4] {
    let (a, b) = (maskshapes::point(&points[i], "p"), maskshapes::point(&points[j], "p"));
    [a, add(a, maskshapes::point(&points[i], "out")), add(b, maskshapes::point(&points[j], "in")), b]
}

fn cubic_at(c: &[Point; 4], t: f64) -> Point {
    let u = 1.0 - t;
    let (a, b, d, e) = (u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t);
    (a * c[0].0 + b * c[1].0 + d * c[2].0 + e * c[3].0, a * c[0].1 + b * c[1].1 + d * c[2].1 + e * c[3].1)
}

/// A screen view of a layer's mask space: where a point of it lands, and the
/// distance to the pointer.
pub(crate) struct View<'a> {
    pub world: &'a Transform,
    pub carry: Point,
    pub to_screen: &'a dyn Fn(f64, f64) -> Pos2,
}

impl View<'_> {
    pub(crate) fn screen(&self, local: Point) -> Pos2 {
        let p = add(local, self.carry);
        let w = self.world.map(p.0, p.1);
        (self.to_screen)(w.0, w.1)
    }

    pub(crate) fn off(&self, local: Point, at: Pos2) -> f32 {
        self.screen(local).distance(at)
    }
}

/// How near the pointer comes to the segment, and how far along.
pub(crate) fn nearest_on(view: &View, c: &[Point; 4], at: Pos2) -> (f64, f32) {
    let off = |u: f64| view.off(cubic_at(c, u), at);
    let (mut u, mut nearest) = (0.0, f32::MAX);
    for k in 1..64 {
        let d = off(f64::from(k) / 64.0);
        if d < nearest {
            nearest = d;
            u = f64::from(k) / 64.0;
        }
    }
    // Closer, between the samples either side.
    let (mut lo, mut hi) = ((u - 1.0 / 64.0).max(1e-3), (u + 1.0 / 64.0).min(1.0 - 1e-3));
    for _ in 0..30 {
        let (a, b) = (lo + (hi - lo) / 3.0, hi - (hi - lo) / 3.0);
        if off(a) < off(b) {
            hi = b;
        } else {
            lo = a;
        }
    }
    let u = (lo + hi) / 2.0;
    (u, off(u))
}

/// The chosen mask first, then the others.
pub(crate) fn order(count: usize, chosen: Option<usize>) -> Vec<usize> {
    chosen.into_iter().chain((0..count).filter(|&m| Some(m) != chosen)).collect()
}

/// A press with the Select tool at `at` (on the screen), `main` the same in the
/// Main, `over_layer` whether a layer is under it: true when a mask took it.
pub fn press(s: &mut State, at: Pos2, main: Point, modifiers: Modifiers, over_layer: bool, to_screen: &dyn Fn(f64, f64) -> Pos2) -> bool {
    s.masks.grab = None;
    let Some(li) = masked(s) else { return false };
    let count = s.scene.layers[li].masks.len();
    let chosen = chosen_mask(s, li);
    let world = world(s, li);
    let Some(back) = wavy_render::raster::inverted(&world) else { return false };
    let carries: Vec<Point> = (0..count).map(|m| carry(s, li, m)).collect();
    let points: Vec<Vec<Json>> = (0..count).map(|m| outline_points(s, li, m)).collect();
    let view = |m: usize| View { world: &world, carry: carries[m], to_screen };
    // (mask, vertex, part, where it is in the layer's space)
    let mut hit: Option<(usize, usize, u8, Point)> = None;
    // The chosen points' handles.
    if let Some(m) = chosen.filter(|&m| !object(&s.scene.layers[li], m).bool_or("rotoBezier", false)) {
        'handles: for v in picked_points(s) {
            if v >= points[m].len() {
                continue;
            }
            let base = maskshapes::point(&points[m][v], "p");
            for (part, key) in [(1u8, "in"), (2, "out")] {
                let handle = maskshapes::point(&points[m][v], key);
                if (handle.0 != 0.0 || handle.1 != 0.0) && view(m).off(add(base, handle), at) <= 6.0 {
                    hit = Some((m, v, part, add(add(base, handle), carries[m])));
                    break 'handles;
                }
            }
        }
    }
    // A point: the chosen mask's first, then the others'.
    for m in order(count, chosen) {
        if hit.is_some() {
            break;
        }
        let mut nearest = 7.0;
        for (i, node) in points[m].iter().enumerate() {
            let p = maskshapes::point(node, "p");
            let off = view(m).off(p, at);
            if off <= nearest {
                nearest = off;
                hit = Some((m, i, 0, add(p, carries[m])));
            }
        }
    }
    // An outline: the whole mask, carried by its first point.
    for m in order(count, chosen) {
        if hit.is_some() {
            break;
        }
        if points[m].len() < 2 {
            continue;
        }
        let closed = maskshapes::closed(&object(&s.scene.layers[li], m));
        for i in 0..points[m].len() {
            let Some(j) = maskshapes::next_node(&points[m], i, closed) else { continue };
            if nearest_on(&view(m), &segment(&points[m], i, j), at).1 <= 5.0 {
                hit = Some((m, 0, 3, add(maskshapes::point(&points[m][0], "p"), carries[m])));
                break;
            }
        }
    }
    let adds = modifiers.shift || modifiers.command;
    let Some((mask, vertex, part, local)) = hit else {
        // Nothing of the masks there. Where no layer is, a box round the
        // chosen mask's points begins; else the press is the layers', and the
        // chosen points let go.
        if chosen.is_some() && !over_layer {
            s.masks.boxing = Some(PointBox { start: at, now: at, adds, moved: false });
            s.masks.took = true;
            return true;
        }
        let_points_go(s);
        return false;
    };
    s.masks.took = true;
    // Alt-click on a point turns it smooth, or back into a corner.
    if part == 0 && modifiers.alt {
        turn_point(s, li, mask, vertex);
        return true;
    }
    let id = s.scene.layers[li].id.clone();
    let now = if chosen == Some(mask) { picked_points(s) } else { Vec::new() };
    s.masks.selected = Some((id.clone(), mask));
    match part {
        0 if adds && now.contains(&vertex) => {
            // Shift on a chosen point lets it go, and nothing is dragged.
            s.masks.picked = now.into_iter().filter(|&v| v != vertex).collect();
            s.masks.vertex = s.masks.picked.iter().next_back().copied();
            return true;
        }
        0 if adds => {
            s.masks.picked = now.into_iter().chain([vertex]).collect();
            s.masks.vertex = Some(vertex);
        }
        // One of several chosen: they all go with it.
        0 if now.contains(&vertex) => s.masks.vertex = Some(vertex),
        0 => pick_only(s, vertex),
        // Alt on an outline chooses all its points (and drags the whole mask).
        3 if modifiers.alt => {
            s.masks.picked = (0..points[mask].len()).collect();
            s.masks.vertex = s.masks.picked.iter().next().copied();
        }
        3 => {
            if chosen != Some(mask) {
                let_points_go(s);
            }
        }
        // A handle of one of the chosen points.
        _ => s.masks.vertex = Some(vertex),
    }
    let under = back.map(main.0, main.1);
    s.masks.grab = Some(Grab { layer: id, mask, vertex, part, offset: sub(local, under), from: sub(local, carries[mask]), kept: false });
    true
}

/// Whether a mask's part is being dragged, or a box round its points.
pub fn dragging(s: &State) -> bool {
    s.masks.grab.is_some() || s.masks.boxing.is_some()
}

/// The grabbed part follows the pointer (`main` in the Main, `at` on the
/// screen) -- with several points chosen, all of them as far; `shift` keeps
/// it to one axis from where it was -- or the box round points grows.
pub fn drag(s: &mut State, main: Point, at: Pos2, shift: bool) {
    if let Some(b) = s.masks.boxing.as_mut() {
        b.now = at;
        b.moved |= b.start.distance(at) >= 4.0;
        return;
    }
    let Some((layer, mask, vertex, part, offset, from, kept)) = s.masks.grab.as_ref().map(|g| (g.layer.clone(), g.mask, g.vertex, g.part, g.offset, g.from, g.kept)) else { return };
    let Some(li) = s.scene.layers.iter().position(|l| l.id == layer) else { return };
    if mask >= s.scene.layers[li].masks.len() {
        return;
    }
    let Some(back) = wavy_render::raster::inverted(&world(s, li)) else { return };
    let mut local = sub(add(back.map(main.0, main.1), offset), carry(s, li, mask));
    if shift {
        let d = sub(local, from);
        local = if d.0.abs() >= d.1.abs() { (local.0, from.1) } else { (from.0, local.1) };
    }
    // The outline as it is here -- the one a keyed Mask Path gives -- moved,
    // and given back: into the key here, a new one when there is none.
    let mut points = outline_points(s, li, mask);
    if part == 0 || part == 3 {
        let now = points.get(if part == 3 { 0 } else { vertex }).map(|n| maskshapes::point(n, "p"));
        if now.is_some_and(|p| (p.0 - local.0).hypot(p.1 - local.1) < 1e-9) {
            return;
        }
    }
    let together = if part == 0 && chosen_mask(s, li) == Some(mask) { picked_points(s) } else { Vec::new() };
    if together.len() > 1 {
        // Every chosen point as far as the one dragged.
        let Some(here) = points.get(vertex).map(|n| maskshapes::point(n, "p")) else { return };
        let by = sub(local, here);
        for &v in &together {
            if let Some(p) = points.get(v).map(|n| maskshapes::point(n, "p")) {
                maskshapes::move_part(&mut points, v, 0, add(p, by));
            }
        }
    } else if !maskshapes::move_part(&mut points, if part == 3 { 0 } else { vertex }, part, local) {
        return;
    }
    if !kept {
        s.history.checkpoint(&s.scene);
        if let Some(g) = &mut s.masks.grab {
            g.kept = true;
        }
    }
    let t = s.scene.frame - s.scene.layers[li].start;
    maskshapes::set_points_at(Arc::make_mut(&mut s.scene.layers[li]), mask, t, points);
    s.dirty = true;
    s.changes += 1;
}

/// The button came up. A box chooses the chosen mask's points in it (Shift
/// adds them to those chosen); a click in an empty place lets the chosen
/// points go -- and with none chosen gives the place back, for the layers.
pub fn release(s: &mut State, to_screen: &dyn Fn(f64, f64) -> Pos2) -> Option<Pos2> {
    s.masks.grab = None;
    let b = s.masks.boxing.take()?;
    let li = masked(s)?;
    let mask = chosen_mask(s, li)?;
    if !b.moved {
        if picked_points(s).is_empty() {
            return Some(b.start);
        }
        if !b.adds {
            let_points_go(s);
        }
        return None;
    }
    let area = egui::Rect::from_two_pos(b.start, b.now);
    let world = world(s, li);
    let view = View { world: &world, carry: carry(s, li, mask), to_screen };
    let mut chosen: BTreeSet<usize> = if b.adds { picked_points(s).into_iter().collect() } else { BTreeSet::new() };
    chosen.extend(outline_points(s, li, mask).iter().enumerate().filter(|(_, n)| area.contains(view.screen(maskshapes::point(n, "p")))).map(|(i, _)| i));
    match chosen.iter().next_back().copied() {
        Some(last) => {
            s.masks.picked = chosen;
            s.masks.vertex = Some(last);
        }
        None => let_points_go(s),
    }
    None
}

/// Whatever is held of the masks let go, a box included, nothing chosen by it.
pub fn let_go(s: &mut State) {
    s.masks.grab = None;
    s.masks.boxing = None;
}

/// The chosen points nudged by (`dx`, `dy`) pixels of the Main, one undo step.
pub fn nudge_points(s: &mut State, li: usize, mask: usize, dx: f64, dy: f64) {
    let picked = picked_points(s);
    if picked.is_empty() {
        return;
    }
    let Some(back) = wavy_render::raster::inverted(&world(s, li)) else { return };
    let by = sub(back.map(dx, dy), back.map(0.0, 0.0));
    let mut points = outline_points(s, li, mask);
    for &v in &picked {
        if let Some(p) = points.get(v).map(|n| maskshapes::point(n, "p")) {
            maskshapes::move_part(&mut points, v, 0, add(p, by));
        }
    }
    let t = s.scene.frame - s.scene.layers[li].start;
    s.change(|scene| maskshapes::set_points_at(Arc::make_mut(&mut scene.layers[li]), mask, t, points));
}

/// eachMaskOutline: every outline of a mask with `count` points -- its points,
/// and those its Mask Path keys hold -- changed the same way, so keyed
/// outlines go on blending point for point.
pub(crate) fn each_outline(l: &mut Layer, mask: usize, count: usize, change: &dyn Fn(&mut Vec<Json>)) {
    if mask >= l.masks.len() {
        return;
    }
    let mut o = object(l, mask);
    if let Some(mut points) = o.get("points").and_then(Json::as_array).map(<[Json]>::to_vec) {
        if points.len() == count {
            change(&mut points);
            o.insert("points", Json::Array(points));
        }
    }
    if let Some(shapes) = o.get("shapes").and_then(Json::as_array).map(<[Json]>::to_vec) {
        let shapes: Vec<Json> = shapes
            .into_iter()
            .map(|shape| match shape.as_array() {
                Some(points) if points.len() == count => {
                    let mut points = points.to_vec();
                    change(&mut points);
                    Json::Array(points)
                }
                _ => shape,
            })
            .collect();
        o.insert("shapes", Json::Array(shapes));
    }
    // RotoBezier: the handles follow the points.
    maskshapes::bake_roto_bezier(&mut o);
    l.masks[mask] = Json::Object(o);
}

/// Feather points ride on the outline's segments: `to` says where one's place
/// goes now -- below zero when its segment has gone.
pub(crate) fn move_feather(l: &mut Layer, mask: usize, to: &dyn Fn(f64) -> f64) {
    if mask >= l.masks.len() {
        return;
    }
    let mut o = object(l, mask);
    if !o.contains("featherPoints") {
        return;
    }
    crate::maskcmds::move_feather_points(&mut o, to);
    l.masks[mask] = Json::Object(o);
}

/// A segment split at `u` after point `i` (splitMaskSegment): the new point's
/// place.
fn split_segment(points: &mut Vec<Json>, i: usize, u: f64, closed: bool) {
    let Some(j) = maskshapes::next_node(points, i, closed) else { return };
    let c = segment(points, i, j);
    let mix = |a: Point, b: Point| (a.0 + (b.0 - a.0) * u, a.1 + (b.1 - a.1) * u);
    let zero = |p: Point| p.0 == 0.0 && p.1 == 0.0;
    let node = |p: Point, inn: Point, out: Point| {
        let mut o = Object::new();
        o.insert("p", maskshapes::pair(p));
        o.insert("in", maskshapes::pair(inn));
        o.insert("out", maskshapes::pair(out));
        Json::Object(o)
    };
    let set = |points: &mut Vec<Json>, at: usize, key: &str, v: Point| {
        let mut o = points[at].as_object().cloned().unwrap_or_else(Object::new);
        o.insert(key, maskshapes::pair(v));
        points[at] = Json::Object(o);
    };
    let made = if zero(maskshapes::point(&points[i], "out")) && zero(maskshapes::point(&points[j], "in")) {
        node(mix(c[0], c[3]), (0.0, 0.0), (0.0, 0.0))
    } else {
        let (q0, q1, q2) = (mix(c[0], c[1]), mix(c[1], c[2]), mix(c[2], c[3]));
        let (r0, r1) = (mix(q0, q1), mix(q1, q2));
        let s = mix(r0, r1);
        set(points, i, "out", sub(q0, c[0]));
        set(points, j, "in", sub(q2, c[3]));
        node(s, sub(r0, s), sub(r1, s))
    };
    points.insert(i + 1, made);
}

/// removeMaskPoint: at least three points left (two on an open mask), as one
/// undo step. True when the point was the mask's to take.
pub fn remove_point(s: &mut State, li: usize, mask: usize, vertex: usize) -> bool {
    remove_points(s, li, mask, &[vertex])
}

/// Several points taken together, as one undo step, at least three left (two
/// on an open mask). True when they were the mask's to take.
pub fn remove_points(s: &mut State, li: usize, mask: usize, vertices: &[usize]) -> bool {
    if s.scene.layers.get(li).is_none_or(|l| mask >= l.masks.len()) {
        return false;
    }
    let shown = outline_points(s, li, mask);
    let doomed: BTreeSet<usize> = vertices.iter().copied().filter(|&v| v < shown.len()).collect();
    if doomed.is_empty() {
        return false;
    }
    let closed = maskshapes::closed(&object(&s.scene.layers[li], mask));
    let least = if closed { 3 } else { 2 };
    if shown.len() - doomed.len() < least {
        s.status = format!("A mask keeps at least {least} points: delete the mask itself to take it away.");
        return true;
    }
    s.change(|scene| {
        let l = Arc::make_mut(&mut scene.layers[li]);
        let mut left = shown.clone();
        // The last first, so the others keep their places.
        for &vertex in doomed.iter().rev() {
            let before = maskshapes::previous_node(&left, vertex, closed).map_or(-1, |k| k as i64);
            let after = maskshapes::next_node(&left, vertex, closed).map_or(-1, |k| k as i64);
            each_outline(l, mask, left.len(), &|outline| maskshapes::remove_node(outline, vertex));
            // Its feather points stay on the outline: those either side of the
            // point now on the segment across the gap.
            let i = vertex as i64;
            move_feather(l, mask, &|along| {
                let k = along.floor() as i64;
                let f = along - k as f64;
                let shifted = |index: i64| if index > i { index - 1 } else { index } as f64;
                let bridged = before >= 0 && after >= 0;
                if k == i {
                    return if bridged { shifted(before) + 0.5 + 0.5 * f } else { -1.0 };
                }
                if k == before {
                    return if bridged { shifted(before) + 0.5 * f } else { -1.0 };
                }
                shifted(k) + f
            });
            maskshapes::remove_node(&mut left, vertex);
        }
    });
    let_points_go(s);
    true
}

/// turnMaskPoint: smooth, or back into a corner, into the key at the playhead.
pub fn turn_point(s: &mut State, li: usize, mask: usize, vertex: usize) {
    if s.scene.layers.get(li).is_none_or(|l| mask >= l.masks.len()) {
        return;
    }
    let mut points = outline_points(s, li, mask);
    if vertex >= points.len() {
        return;
    }
    let o = object(&s.scene.layers[li], mask);
    let closed = maskshapes::closed(&o);
    let t = s.scene.frame - s.scene.layers[li].start;
    if o.bool_or("rotoBezier", false) {
        // A smooth point made a corner (its tension full), or smooth again;
        // the handles are worked out.
        let mut node = points[vertex].as_object().cloned().unwrap_or_else(Object::new);
        let tension = node.double_or("tension", 0.0);
        node.insert("tension", Json::Double(if tension > 0.5 { 0.0 } else { 1.0 }));
        points[vertex] = Json::Object(node);
    } else {
        maskshapes::turn_node(&mut points, vertex, closed);
    }
    s.change(|scene| maskshapes::set_points_at(Arc::make_mut(&mut scene.layers[li]), mask, t, points));
    let id = s.scene.layers[li].id.clone();
    s.masks.selected = Some((id, mask));
    pick_only(s, vertex);
}

/// The Pen over the chosen layer's masks: Ctrl on a point takes it away, Alt
/// turns it, a click on an outline puts a point there. True when taken.
pub fn pen_press(s: &mut State, at: Pos2, modifiers: Modifiers, to_screen: &dyn Fn(f64, f64) -> Pos2) -> bool {
    let Some(li) = masked(s) else { return false };
    let count = s.scene.layers[li].masks.len();
    let chosen = chosen_mask(s, li);
    let world = world(s, li);
    let carries: Vec<Point> = (0..count).map(|m| carry(s, li, m)).collect();
    let points: Vec<Vec<Json>> = (0..count).map(|m| outline_points(s, li, m)).collect();
    let view = |m: usize| View { world: &world, carry: carries[m], to_screen };
    if modifiers.command || modifiers.alt {
        for m in order(count, chosen) {
            for (i, node) in points[m].iter().enumerate() {
                if view(m).off(maskshapes::point(node, "p"), at) > 7.0 {
                    continue;
                }
                let id = s.scene.layers[li].id.clone();
                s.masks.selected = Some((id, m));
                if modifiers.command {
                    remove_point(s, li, m, i);
                } else {
                    turn_point(s, li, m, i);
                }
                return true;
            }
        }
        return false;
    }
    // The nearest outline within six pixels: which mask, which segment, how
    // far along.
    let mut best: Option<(usize, usize, f64, f32)> = None;
    for m in order(count, chosen) {
        let closed = maskshapes::closed(&object(&s.scene.layers[li], m));
        for i in 0..points[m].len() {
            let Some(j) = maskshapes::next_node(&points[m], i, closed) else { continue };
            let (u, off) = nearest_on(&view(m), &segment(&points[m], i, j), at);
            if off < best.map_or(6.0, |b| b.3) {
                best = Some((m, i, u, off));
            }
        }
    }
    let Some((mask, i, u, _)) = best else { return false };
    let closed = maskshapes::closed(&object(&s.scene.layers[li], mask));
    // The ends belong to the points already there.
    let j = maskshapes::next_node(&points[mask], i, closed).unwrap_or(i);
    for end in [i, j] {
        if view(mask).off(maskshapes::point(&points[mask][end], "p"), at) <= 7.0 {
            return false;
        }
    }
    let total = points[mask].len();
    let name = object(&s.scene.layers[li], mask).text("name").to_string();
    s.change(|scene| {
        let l = Arc::make_mut(&mut scene.layers[li]);
        each_outline(l, mask, total, &|outline| split_segment(outline, i, u, closed));
        move_feather(l, mask, &|along| {
            let k = along.floor() as i64;
            let f = along - k as f64;
            let i = i as i64;
            if k < i {
                return along;
            }
            if k > i {
                return along + 1.0;
            }
            if f < u {
                return i as f64 + if u > 1e-9 { f / u } else { 0.0 };
            }
            (i + 1) as f64 + if u < 1.0 - 1e-9 { (f - u) / (1.0 - u) } else { 0.0 }
        });
    });
    let id = s.scene.layers[li].id.clone();
    s.masks.selected = Some((id, mask));
    pick_only(s, i + 1);
    s.status = format!("Added a point to {}.", if name.is_empty() { "the mask" } else { &name });
    true
}

/// The chosen points' keys, before Delete takes the layer away and the
/// arrows move it: Delete or Backspace takes them, Esc lets them go, Ctrl+A
/// chooses all the mask's points, the arrows nudge them a pixel of the Main
/// (ten with Shift) while the viewer is worked in.
pub fn keys(ctx: &egui::Context, s: &mut State) {
    if s.masks.vertex.is_none() || !matches!(s.viewer.tool, Tool::Select | Tool::Pen) || ctx.egui_wants_keyboard_input() || s.viewer.typing.is_some() {
        return;
    }
    let Some(li) = masked(s) else {
        let_points_go(s);
        return;
    };
    let Some(mask) = chosen_mask(s, li) else {
        let_points_go(s);
        return;
    };
    let pressed = |m: Modifiers, k: Key| ctx.input_mut(|i| crate::keymap::pressed(i, m, k));
    if pressed(Modifiers::NONE, Key::Escape) {
        let_points_go(s);
    } else if pressed(Modifiers::NONE, Key::Delete) || pressed(Modifiers::NONE, Key::Backspace) {
        let picked = picked_points(s);
        remove_points(s, li, mask, &picked);
    } else if pressed(Modifiers::COMMAND, Key::A) {
        s.masks.picked = (0..outline_points(s, li, mask).len()).collect();
        if !s.masks.vertex.is_some_and(|v| s.masks.picked.contains(&v)) {
            s.masks.vertex = s.masks.picked.iter().next().copied();
        }
    } else if s.viewer.focused && s.viewer.tool == Tool::Select {
        for (key, x, y) in [(Key::ArrowLeft, -1.0, 0.0), (Key::ArrowRight, 1.0, 0.0), (Key::ArrowUp, 0.0, -1.0), (Key::ArrowDown, 0.0, 1.0)] {
            for (m, far) in [(Modifiers::SHIFT, 10.0), (Modifiers::NONE, 1.0)] {
                if pressed(m, key) {
                    nudge_points(s, li, mask, x * far, y * far);
                }
            }
        }
    }
}

/// Layer > Set First Mask Point: the chosen point starts its outline.
pub fn set_first_point(s: &mut State) {
    let none = "Choose a mask point in the viewer to start its outline there.";
    let chosen = masked(s).and_then(|li| chosen_mask(s, li).map(|m| (li, m))).zip(s.masks.vertex);
    let Some(((li, mask), vertex)) = chosen else {
        s.status = none.into();
        return;
    };
    let shown = outline_points(s, li, mask);
    if vertex >= shown.len() {
        s.status = none.into();
        return;
    }
    let breaks = |i: usize| shown[i].as_object().is_some_and(|o| o.bool_or("break", false));
    // The contour it is in: from the break at or before it up to the next.
    let mut from = vertex;
    while from > 0 && !breaks(from) {
        from -= 1;
    }
    let mut to = vertex + 1;
    while to < shown.len() && !breaks(to) {
        to += 1;
    }
    if vertex == from {
        s.status = "That point starts its outline already.".into();
        return;
    }
    let closed = maskshapes::closed(&object(&s.scene.layers[li], mask));
    if !closed && vertex != to - 1 {
        s.status = "An open mask starts at one of its ends: choose its last point.".into();
        return;
    }
    let total = shown.len();
    s.change(|scene| {
        let l = Arc::make_mut(&mut scene.layers[li]);
        each_outline(l, mask, total, &|points| *points = maskshapes::starting_at(points, from, to, vertex, closed));
        move_feather(l, mask, &|along| {
            let k = along.floor() as i64;
            if k < from as i64 || k >= to as i64 {
                return along;
            }
            let f = along - k as f64;
            let (count, r) = ((to - from) as i64, k - from as i64);
            if closed {
                return (from as i64 + ((r - (vertex - from) as i64) % count + count) % count) as f64 + f;
            }
            if r >= count - 1 {
                return from as f64;
            }
            let mut start = count - 2 - r;
            let mut u = 1.0 - f;
            if u >= 1.0 {
                u = 0.0;
                start += 1;
            }
            (from as i64 + start) as f64 + u
        });
    });
    pick_only(s, from);
    s.status = "The chosen point starts its outline now.".into();
}

const PALETTE: [Color32; 8] = [
    Color32::from_rgb(0xE2, 0x54, 0xFF),
    Color32::from_rgb(0xFF, 0xFF, 0x00),
    Color32::from_rgb(0x00, 0xE5, 0xFF),
    Color32::from_rgb(0x50, 0xFF, 0x50),
    Color32::from_rgb(0xFF, 0x8C, 0x00),
    Color32::from_rgb(0xFF, 0x40, 0x40),
    Color32::from_rgb(0x9D, 0x65, 0xFF),
    Color32::from_rgb(0x00, 0xB0, 0xFF),
];

/// paintMasks: the chosen layer's masks over the viewer.
pub fn draw(painter: &egui::Painter, s: &State, to_screen: &dyn Fn(f64, f64) -> Pos2) {
    let Some(li) = s.chosen.filter(|&i| {
        s.scene.layers.get(i).is_some_and(|l| {
            let t = s.scene.frame - l.start;
            !l.masks.is_empty() && l.group_id == s.group && t >= 0.0 && t < l.duration
        })
    }) else {
        return;
    };
    let chosen = chosen_mask(s, li);
    let world = world(s, li);
    for m in 0..s.scene.layers[li].masks.len() {
        let points = outline_points(s, li, m);
        if points.len() < 2 {
            continue;
        }
        let mask = object(&s.scene.layers[li], m);
        let view = View { world: &world, carry: carry(s, li, m), to_screen };
        let closed = maskshapes::closed(&mask);
        let colour = if mask.contains("color") {
            let c = wavy_core::project::Color::from_name(&mask.text("color").utf16());
            if c.valid {
                let v = c.rgba_f().map(|v| (v * 255.0).round() as u8);
                Color32::from_rgb(v[0], v[1], v[2])
            } else {
                PALETTE[m % 8]
            }
        } else {
            PALETTE[m % 8]
        };
        // Each contour as a line of its own.
        let mut contours: Vec<(Vec<Pos2>, bool)> = Vec::new();
        for i in 0..points.len() {
            let starts = i == 0 || points[i].as_object().is_some_and(|o| o.bool_or("break", false));
            if starts {
                contours.push((vec![view.screen(maskshapes::point(&points[i], "p"))], false));
            }
            let Some(j) = maskshapes::next_node(&points, i, closed) else { continue };
            let c = segment(&points, i, j);
            if let Some((line, loops)) = contours.last_mut() {
                line.extend((1..=24).map(|k| view.screen(cubic_at(&c, f64::from(k) / 24.0))));
                *loops |= closed;
            }
        }
        let width = if chosen == Some(m) { 1.6 } else { 1.1 };
        let enabled = mask.bool_or("enabled", true);
        for (line, loops) in &contours {
            if line.len() < 2 {
                continue;
            }
            let shape = |stroke: Stroke| if *loops { Shape::closed_line(line.clone(), stroke) } else { Shape::line(line.clone(), stroke) };
            painter.add(shape(Stroke::new(3.2, Color32::from_black_alpha(150))));
            if enabled {
                painter.add(shape(Stroke::new(width, colour)));
            } else {
                painter.extend(Shape::dashed_line(line, Stroke::new(width, colour), 5.0, 3.0));
            }
        }
        // The Feather Point tool: each mask's feather points.
        if s.viewer.tool == Tool::FeatherPoint {
            crate::featherpt::draw(painter, s, &view, &s.scene.layers[li].id, m, &points, &mask, colour);
            continue;
        }
        if chosen != Some(m) || s.viewer.tool != Tool::Select {
            continue;
        }
        let roto = mask.bool_or("rotoBezier", false);
        let picked = picked_points(s);
        for (i, node) in points.iter().enumerate() {
            let p = maskshapes::point(node, "p");
            let c = view.screen(p);
            let is_picked = picked.contains(&i);
            if is_picked && !roto {
                // RotoBezier handles are worked out.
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
    }
    // The box being dragged round points.
    if let Some(b) = s.masks.boxing.as_ref().filter(|b| b.moved) {
        let area = egui::Rect::from_two_pos(b.start, b.now);
        painter.rect_filled(area, 0.0, Color32::from_white_alpha(24));
        painter.rect_stroke(area, 0.0, Stroke::new(1.0, Color32::from_white_alpha(200)), egui::StrokeKind::Inside);
    }
}

/// A square mask on the first layer, for the tests.
#[cfg(test)]
pub(crate) fn test_mask(s: &mut State) {
    let node = |x: f64, y: f64| {
        let mut o = Object::new();
        o.insert("p", maskshapes::pair((x, y)));
        o.insert("in", maskshapes::pair((0.0, 0.0)));
        o.insert("out", maskshapes::pair((0.0, 0.0)));
        Json::Object(o)
    };
    let mut o = Object::new();
    o.insert("points", Json::Array(vec![node(-40.0, -40.0), node(40.0, -40.0), node(40.0, 40.0), node(-40.0, 40.0)]));
    o.insert("closed", Json::Bool(true));
    s.change(|scene| Arc::make_mut(&mut scene.layers[0]).masks.push(Json::Object(o)));
    let id = s.scene.layers[0].id.clone();
    s.masks.selected = Some((id, 0));
}

#[cfg(test)]
pub(crate) fn test_points(s: &State) -> Vec<Point> {
    outline_points(s, 0, 0).iter().map(|n| maskshapes::point(n, "p")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use wavy_core::project::slot;

    fn square() -> Json {
        let node = |x: f64, y: f64| {
            let mut o = Object::new();
            o.insert("p", maskshapes::pair((x, y)));
            o.insert("in", maskshapes::pair((0.0, 0.0)));
            o.insert("out", maskshapes::pair((0.0, 0.0)));
            Json::Object(o)
        };
        let mut o = Object::new();
        o.insert("points", Json::Array(vec![node(-40.0, -40.0), node(40.0, -40.0), node(40.0, 40.0), node(-40.0, 40.0)]));
        o.insert("closed", Json::Bool(true));
        Json::Object(o)
    }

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
            l.masks.push(square());
        });
        s.select_ids(&[s.scene.layers[0].id.clone()]);
        s
    }

    fn corner(s: &State, i: usize) -> Point {
        maskshapes::point(&outline_points(s, 0, 0)[i], "p")
    }

    #[test]
    fn points_dragged_added_taken_and_started_at() {
        let mut s = state();
        let to_screen = |x: f64, y: f64| Pos2::new(x as f32, y as f32);
        let steps = s.history.steps().0;
        // The corner at (140, 10) of the Main dragged by (10, 5).
        assert!(press(&mut s, Pos2::new(140.0, 10.0), (140.0, 10.0), Modifiers::NONE, true, &to_screen));
        assert_eq!(s.masks.vertex, Some(1));
        drag(&mut s, (150.0, 15.0), Pos2::new(150.0, 15.0), false);
        drag(&mut s, (150.0, 15.0), Pos2::new(150.0, 15.0), false);
        release(&mut s, &to_screen);
        assert_eq!(corner(&s, 1), (50.0, -35.0));
        assert_eq!(s.history.steps().0, steps + 1);
        // A click on a point alone takes no step.
        assert!(press(&mut s, Pos2::new(60.0, 10.0), (60.0, 10.0), Modifiers::NONE, true, &to_screen));
        release(&mut s, &to_screen);
        assert_eq!(s.history.steps().0, steps + 1);
        // The Pen on the bottom edge (its middle at (100, 90)): a point there.
        assert!(pen_press(&mut s, Pos2::new(100.0, 90.0), Modifiers::NONE, &to_screen), "{}", s.status);
        assert_eq!(outline_points(&s, 0, 0).len(), 5);
        assert_eq!(s.masks.vertex, Some(3));
        let p = corner(&s, 3);
        assert!(p.0.abs() < 0.5 && (p.1 - 40.0).abs() < 0.5, "{p:?}");
        // The point taken again; then no fewer than three.
        assert!(remove_point(&mut s, 0, 0, 3));
        assert_eq!(outline_points(&s, 0, 0).len(), 4);
        assert!(remove_point(&mut s, 0, 0, 3));
        assert!(remove_point(&mut s, 0, 0, 2));
        assert_eq!(outline_points(&s, 0, 0).len(), 3);
        // The refusal took no step: one undo gives the fourth back.
        s.undo();
        assert_eq!(outline_points(&s, 0, 0).len(), 4);
        // The third point starts the outline.
        s.masks.vertex = Some(2);
        let third = corner(&s, 2);
        set_first_point(&mut s);
        assert_eq!(corner(&s, 0), third, "{}", s.status);
        assert_eq!(s.masks.vertex, Some(0));
        // Alt on a corner turns it smooth.
        assert!(press(&mut s, Pos2::new(60.0, 10.0), (60.0, 10.0), Modifiers::ALT, true, &to_screen));
        let smooth = outline_points(&s, 0, 0).iter().any(|n| maskshapes::point(n, "out") != (0.0, 0.0));
        assert!(smooth);
        // A click on the layer away from the masks lets the point go, and is the layer's.
        assert!(!press(&mut s, Pos2::new(5.0, 95.0), (5.0, 95.0), Modifiers::NONE, true, &to_screen));
        assert_eq!(s.masks.vertex, None);
    }

    /// Several points chosen at once, as After Effects chooses them: Shift
    /// adds one or lets it go, a box from a place where no layer is takes
    /// those in it, Alt on the outline takes them all; dragging one moves them
    /// all, a nudge moves them, Delete takes them together -- each one undo
    /// step; a click in an empty place lets them go, and with none chosen is
    /// the layers' click.
    #[test]
    fn several_points_are_chosen_moved_and_taken_together() {
        let mut s = state();
        let to_screen = |x: f64, y: f64| Pos2::new(x as f32, y as f32);
        // The corners in the Main: 0 (60, 10), 1 (140, 10), 2 (140, 90), 3 (60, 90).
        assert!(press(&mut s, Pos2::new(60.0, 10.0), (60.0, 10.0), Modifiers::NONE, true, &to_screen));
        release(&mut s, &to_screen);
        assert!(press(&mut s, Pos2::new(140.0, 10.0), (140.0, 10.0), Modifiers::SHIFT, true, &to_screen));
        assert_eq!(picked_points(&s), vec![0, 1]);
        let steps = s.history.steps().0;
        drag(&mut s, (150.0, 20.0), Pos2::new(150.0, 20.0), false);
        release(&mut s, &to_screen);
        assert_eq!((corner(&s, 0), corner(&s, 1), corner(&s, 2)), ((-30.0, -30.0), (50.0, -30.0), (40.0, 40.0)));
        assert_eq!(s.history.steps().0, steps + 1, "both moved as one step");
        // Shift on a chosen one lets it go, dragging nothing.
        assert!(press(&mut s, Pos2::new(70.0, 20.0), (70.0, 20.0), Modifiers::SHIFT, true, &to_screen));
        assert_eq!(picked_points(&s), vec![1]);
        release(&mut s, &to_screen);
        // A box from an empty place round the bottom two.
        assert!(press(&mut s, Pos2::new(50.0, 80.0), (50.0, 80.0), Modifiers::NONE, false, &to_screen));
        drag(&mut s, (150.0, 99.0), Pos2::new(150.0, 99.0), false);
        assert_eq!(release(&mut s, &to_screen), None);
        assert_eq!(picked_points(&s), vec![2, 3]);
        // Nudged ten pixels down, together.
        nudge_points(&mut s, 0, 0, 0.0, 10.0);
        assert_eq!((corner(&s, 2), corner(&s, 3), corner(&s, 1)), ((40.0, 50.0), (-40.0, 50.0), (50.0, -30.0)));
        // Alt on the top edge chooses all four.
        assert!(press(&mut s, Pos2::new(110.0, 20.0), (110.0, 20.0), Modifiers::ALT, true, &to_screen));
        release(&mut s, &to_screen);
        assert_eq!(picked_points(&s), vec![0, 1, 2, 3]);
        // Taking all but one would leave fewer than three: refused, no step.
        let steps = s.history.steps().0;
        assert!(remove_points(&mut s, 0, 0, &[0, 1]));
        assert_eq!((outline_points(&s, 0, 0).len(), s.history.steps().0), (4, steps));
        // A click in an empty place lets them go; again, with none chosen, it is the layers'.
        assert!(press(&mut s, Pos2::new(5.0, 5.0), (5.0, 5.0), Modifiers::NONE, false, &to_screen));
        assert_eq!(release(&mut s, &to_screen), None);
        assert!(picked_points(&s).is_empty());
        assert!(press(&mut s, Pos2::new(5.0, 5.0), (5.0, 5.0), Modifiers::NONE, false, &to_screen));
        assert_eq!(release(&mut s, &to_screen), Some(Pos2::new(5.0, 5.0)));
        // A fifth point on the bottom edge (now at y 100), then two taken at once.
        assert!(pen_press(&mut s, Pos2::new(100.0, 100.0), Modifiers::NONE, &to_screen), "{}", s.status);
        assert_eq!(outline_points(&s, 0, 0).len(), 5);
        let steps = s.history.steps().0;
        assert!(remove_points(&mut s, 0, 0, &[1, 3]));
        assert_eq!((outline_points(&s, 0, 0).len(), s.history.steps().0), (3, steps + 1));
        s.undo();
        assert_eq!(outline_points(&s, 0, 0).len(), 5);
    }
}
