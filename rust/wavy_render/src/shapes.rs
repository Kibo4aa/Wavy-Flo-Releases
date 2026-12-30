//! A shape layer's picture (shapes.cpp, engine.cpp's drawLayer): its
//! outline from its generator -- rectangle, ellipse, polygon, star, with
//! Roundness and Path Rotation, built in the order of QPainterPath's own
//! elements so a Trim Path starts where Qt's starts -- or from its points
//! (vectorPath); then its modifiers one after another (Pucker & Bloat, Zig
//! Zag, Twist, Round Corners, Offset Path) and its Trim Path, measured
//! along the outline as trimPath measures it; filled in its colour and
//! stroked as its Stroke says: inside, outside or on the line, mitred.
//!
//! Offset Path is drawn as the outline grown or cut by a round pen, not
//! the union Qt makes of the two (the same pixels but where the ring
//! overlaps the shape's own self-crossings).

use std::borrow::Cow;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::sync::{LazyLock, Mutex, PoisonError};

use tiny_skia::{FillRule, LineCap, LineJoin, Mask, PathBuilder, Pixmap, Stroke};
use wavy_core::project::frame::Frames;
use wavy_core::project::value::Json;
use wavy_core::project::{slot, Layer, Wtf8};

use crate::crossings::Lines;
use crate::raster::Rect;
use crate::seen::{Brush, Lies};
use crate::shapegradient::Ink;
use crate::{colour, Placed};
use wavy_core::project::transform::Transform;

/// The outline in the layer's own space, as points and curves.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Step {
    Move(f64, f64),
    Line(f64, f64),
    Quad(f64, f64, f64, f64),
    Cubic(f64, f64, f64, f64, f64, f64),
    Close,
}

/// QT_PATH_KAPPA: a quarter circle's handle, of its radius.
const KAPPA: f64 = 0.5522847498;

/// QPainterPath::addRect: from the top left, round to its start.
fn rect(steps: &mut Vec<Step>, x: f64, y: f64, w: f64, h: f64) {
    // Back to its start: closed, as Qt's stroker takes a subpath that ends
    // where it began.
    steps.extend([Step::Move(x, y), Step::Line(x + w, y), Step::Line(x + w, y + h), Step::Line(x, y + h), Step::Line(x, y), Step::Close]);
}

/// QPainterPath::addRoundedRect (absolute radii): from the left side under
/// the top left corner, its corners as quarter arcs, closed.
fn rounded_rect(steps: &mut Vec<Step>, x: f64, y: f64, w: f64, h: f64, r: f64) {
    let (rw, rh) = (r.min(w / 2.0), r.min(h / 2.0));
    if !(w > 0.0 && h > 0.0) {
        return;
    }
    if rw <= 0.0 || rh <= 0.0 {
        rect(steps, x, y, w, h);
        return;
    }
    let (kx, ky) = (rw * KAPPA, rh * KAPPA);
    let (l, t, rt, b) = (x, y, x + w, y + h);
    steps.push(Step::Move(l, t + rh));
    steps.push(Step::Cubic(l, t + rh - ky, l + rw - kx, t, l + rw, t));
    steps.push(Step::Line(rt - rw, t));
    steps.push(Step::Cubic(rt - rw + kx, t, rt, t + rh - ky, rt, t + rh));
    steps.push(Step::Line(rt, b - rh));
    steps.push(Step::Cubic(rt, b - rh + ky, rt - rw + kx, b, rt - rw, b));
    steps.push(Step::Line(l + rw, b));
    steps.push(Step::Cubic(l + rw - kx, b, l, b - rh + ky, l, b - rh));
    steps.push(Step::Close);
}

/// QPainterPath::addEllipse: from the right, down first, four quarter arcs.
fn ellipse(steps: &mut Vec<Step>, x: f64, y: f64, w: f64, h: f64) {
    let (rx, ry) = (w / 2.0, h / 2.0);
    let (cx, cy) = (x + rx, y + ry);
    let (kx, ky) = (rx * KAPPA, ry * KAPPA);
    steps.push(Step::Move(cx + rx, cy));
    steps.push(Step::Cubic(cx + rx, cy + ky, cx + kx, cy + ry, cx, cy + ry));
    steps.push(Step::Cubic(cx - kx, cy + ry, cx - rx, cy + ky, cx - rx, cy));
    steps.push(Step::Cubic(cx - rx, cy - ky, cx - kx, cy - ry, cx, cy - ry));
    steps.push(Step::Cubic(cx + kx, cy - ry, cx + rx, cy - ky, cx + rx, cy));
    steps.push(Step::Close);
}

/// `std::clamp` as MSVC has it.
fn clamp(v: f64, lo: f64, hi: f64) -> f64 {
    if hi < v {
        hi
    } else if v < lo {
        lo
    } else {
        v
    }
}

/// shapeGeneratorKind: what generates the layer's outline, if anything.
pub fn generator_kind(l: &Layer) -> &[u8] {
    match l.kind.as_bytes() {
        k @ (b"rect" | b"circle" | b"polygon" | b"star") => k,
        b"shape" => l.shape_kind.as_bytes(),
        _ => b"",
    }
}

/// parametricShape.
pub fn parametric(l: &Layer) -> bool {
    matches!(generator_kind(l), b"rect" | b"circle" | b"polygon" | b"star")
}

/// shapeFromPoints.
fn from_points_kind(l: &Layer) -> bool {
    (l.kind == "shape" && l.shape_kind == "path") || !l.shape_points.is_empty()
}

/// shapePointsAt: a path shape's outline at the layer's frame `t`: its points
/// or, with Path keys, those the keys blend between (kept in "pathOutlines").
pub fn points_at(l: &Layer, t: f64) -> Cow<'_, [Json]> {
    let own = || Cow::Borrowed(l.shape_points.as_slice());
    if l.extra_curve_ids.is_empty() {
        return own();
    }
    let curve = l.find_extra(&Wtf8::from("Shape/path".to_string()));
    let Some(path) = curve.and_then(|c| l.at(c)).filter(|p| !p.keys.is_empty()) else { return own() };
    // A key's value is the place of its outline; one that is not there -- a
    // key pasted from another curve -- stands for the points.
    let outlines = l.extra.get("pathOutlines").and_then(Json::as_array).unwrap_or(&[]);
    let outline_of = |value: f64| -> Cow<'_, [Json]> {
        let at = value.round();
        if at.is_finite() && at >= 0.0 && (at as usize) < outlines.len() {
            Cow::Borrowed(outlines[at as usize].as_array().unwrap_or(&[]))
        } else {
            own()
        }
    };
    let mut keys = path.keys.keys().to_vec();
    keys.sort_by(|a, b| a.frame.partial_cmp(&b.frame).unwrap_or(std::cmp::Ordering::Equal));
    if t <= keys[0].frame {
        return outline_of(keys[0].value);
    }
    for pair in keys.windows(2) {
        let (a, b) = (&pair[0], &pair[1]);
        if t > b.frame {
            continue;
        }
        if t >= b.frame {
            return outline_of(b.value);
        }
        // How far the curve has gone from the one key's value to the other's.
        let span = b.value - a.value;
        let u = if span.abs() > 1e-9 { (path.keyed_at(t) - a.value) / span } else { 0.0 };
        let u = if u.is_finite() { u } else { 0.0 };
        return Cow::Owned(crate::maskshapes::blend(&outline_of(a.value), &outline_of(b.value), u, l.shape_closed));
    }
    outline_of(keys[keys.len() - 1].value)
}

/// setShapePointsAt: the outline at `t` set -- with Path keys into the key
/// there (one of its own when it shares its outline), a new key where there is
/// none.
pub fn set_points_at(l: &mut Layer, t: f64, points: Vec<Json>) {
    l.shape_points = points.clone();
    let Some(curve) = l.find_extra(&Wtf8::from("Shape/path".to_string())) else { return };
    let keys = l.at(curve).map(|p| p.keys.keys().to_vec()).unwrap_or_default();
    if keys.is_empty() {
        return;
    }
    let mut outlines = l.extra.get("pathOutlines").and_then(Json::as_array).unwrap_or(&[]).to_vec();
    let slot = keys.iter().filter(|k| (k.frame - t).abs() < 0.001).map(|k| k.value.round() as i64).last().unwrap_or(-1);
    let sharing = keys.iter().filter(|k| k.value.round() as i64 == slot).count();
    if slot >= 0 && (slot as usize) < outlines.len() && sharing == 1 {
        outlines[slot as usize] = Json::Array(points);
    } else {
        outlines.push(Json::Array(points));
        let value = (outlines.len() - 1) as f64;
        if let Some(p) = l.at_mut(curve) {
            p.keys.edit(|list| wavy_core::keys::set(list, t, value));
        }
    }
    l.extra.insert("pathOutlines", Json::Array(outlines));
}

/// keyShapePath: the outline shown at the layer's frame `t` keyed there, its
/// curve "Shape/path" made when there is none. A first key starts the outlines
/// afresh; a frame already keyed is left.
pub fn key_path(l: &mut Layer, t: f64) {
    let shown = points_at(l, t).into_owned();
    let curve = l.add_extra(&Wtf8::from("Shape/path".to_string()), 0.0);
    let Some(path) = l.at(curve) else { return };
    if path.keys.keys().iter().any(|k| (k.frame - t).abs() < 0.001) {
        return;
    }
    let mut outlines = if path.keys.is_empty() {
        Vec::new()
    } else {
        l.extra.get("pathOutlines").and_then(Json::as_array).unwrap_or(&[]).to_vec()
    };
    outlines.push(Json::Array(shown.clone()));
    l.shape_points = shown;
    let value = (outlines.len() - 1) as f64;
    if let Some(p) = l.at_mut(curve) {
        p.keys.edit(|list| wavy_core::keys::set(list, t, value));
    }
    l.extra.insert("pathOutlines", Json::Array(outlines));
}

/// unkeyShapePath: the keys gone; what shows at `t` stays as the points.
pub fn unkey_path(l: &mut Layer, t: f64) {
    l.shape_points = points_at(l, t).into_owned();
    l.extra.remove("pathOutlines");
    let Some(curve) = l.find_extra(&Wtf8::from("Shape/path".to_string())) else { return };
    if let Some(p) = l.at_mut(curve) {
        p.keys.edit(|list| list.clear());
        p.base = 0.0;
    }
}

/// generatorPath: the generator's outline, turned by Path Rotation.
fn generated(kind: &[u8], frames: &Frames, li: usize, t: f64) -> Vec<Step> {
    let mut steps = Vec::new();
    let v = |at: usize| frames.value(li, at as i32, t);
    let w = clamp(v(slot::SHAPE_WIDTH), 0.01, 100000.0);
    let h = clamp(v(slot::SHAPE_HEIGHT), 0.01, 100000.0);
    let round = v(slot::SHAPE_ROUNDNESS).max(0.0);
    match kind {
        b"rect" => {
            let r = round.min(w.min(h) / 2.0);
            rounded_rect(&mut steps, -w / 2.0, -h / 2.0, w, h, r);
        }
        b"circle" => ellipse(&mut steps, -w / 2.0, -h / 2.0, w, h),
        b"polygon" | b"star" => {
            let star = kind == b"star";
            let count = (crate::raster::qround(v(slot::SHAPE_POINTS)) as i64).clamp(if star { 1 } else { 3 }, 1000) as usize;
            let vertices = if star { count * 2 } else { count };
            let outer = clamp(v(slot::OUTER_RADIUS), 0.01, 100000.0);
            let inner = clamp(v(slot::INNER_RADIUS), 0.0, outer);
            let pts: Vec<(f64, f64)> = (0..vertices)
                .map(|i| {
                    let angle = -std::f64::consts::PI / 2.0 + i as f64 * 2.0 * std::f64::consts::PI / vertices as f64;
                    let radius = if star && i % 2 == 1 { inner } else { outer };
                    (angle.cos() * radius, angle.sin() * radius)
                })
                .collect();
            if round == 0.0 || vertices < 3 {
                steps.push(Step::Move(pts[0].0, pts[0].1));
                for p in &pts[1..] {
                    steps.push(Step::Line(p.0, p.1));
                }
            } else {
                for i in 0..vertices {
                    let p = pts[i];
                    let previous = pts[(i + vertices - 1) % vertices];
                    let next = pts[(i + 1) % vertices];
                    let a = (previous.0 - p.0).hypot(previous.1 - p.1);
                    let b = (next.0 - p.0).hypot(next.1 - p.1);
                    let fa = if a > 0.0 { round.min(a / 2.0) / a } else { 0.0 };
                    let fb = if b > 0.0 { round.min(b / 2.0) / b } else { 0.0 };
                    let inn = (p.0 + (previous.0 - p.0) * fa, p.1 + (previous.1 - p.1) * fa);
                    let out = (p.0 + (next.0 - p.0) * fb, p.1 + (next.1 - p.1) * fb);
                    steps.push(if i == 0 { Step::Move(inn.0, inn.1) } else { Step::Line(inn.0, inn.1) });
                    steps.push(Step::Quad(p.0, p.1, out.0, out.1));
                }
            }
            steps.push(Step::Close);
        }
        _ => {}
    }
    let degrees = v(slot::PATH_ROTATION);
    if degrees != 0.0 {
        let mut turn = Transform::identity();
        turn.rotate(degrees);
        let at = |x: f64, y: f64| turn.map(x, y);
        for s in &mut steps {
            *s = match *s {
                Step::Move(x, y) => {
                    let (x, y) = at(x, y);
                    Step::Move(x, y)
                }
                Step::Line(x, y) => {
                    let (x, y) = at(x, y);
                    Step::Line(x, y)
                }
                Step::Quad(a, b, x, y) => {
                    let ((a, b), (x, y)) = (at(a, b), at(x, y));
                    Step::Quad(a, b, x, y)
                }
                Step::Cubic(a, b, c, d, x, y) => {
                    let ((a, b), (c, d), (x, y)) = (at(a, b), at(c, d), at(x, y));
                    Step::Cubic(a, b, c, d, x, y)
                }
                Step::Close => Step::Close,
            };
        }
    }
    steps
}

/// shapePointsFromPath: an outline as a shape's points -- each contour's
/// nodes with their handles, a cubic's control points being one node's
/// "out" and the next one's "in" (a quadratic raised to a cubic), a new
/// contour's first node marked "break", and a closed contour's last node,
/// back where it began, folded into its first.
pub fn shape_points_from_path(path: &tiny_skia::Path) -> Vec<Json> {
    type Node = ((f64, f64), (f64, f64), (f64, f64));
    let mut contours: Vec<Vec<Node>> = Vec::new();
    let mut current: Vec<Node> = Vec::new();
    let flush = |current: &mut Vec<Node>, contours: &mut Vec<Vec<Node>>| {
        if current.len() > 1 {
            contours.push(std::mem::take(current));
        }
        current.clear();
    };
    let xy = |p: tiny_skia::Point| (f64::from(p.x), f64::from(p.y));
    for segment in path.segments() {
        match segment {
            tiny_skia::PathSegment::MoveTo(p) => {
                flush(&mut current, &mut contours);
                current.push((xy(p), (0.0, 0.0), (0.0, 0.0)));
            }
            tiny_skia::PathSegment::LineTo(p) => {
                if !current.is_empty() {
                    current.push((xy(p), (0.0, 0.0), (0.0, 0.0)));
                }
            }
            tiny_skia::PathSegment::QuadTo(c, p) => {
                if let Some(last) = current.last_mut() {
                    let (from, c, to) = (last.0, xy(c), xy(p));
                    last.2 = ((c.0 - from.0) * 2.0 / 3.0, (c.1 - from.1) * 2.0 / 3.0);
                    current.push((to, ((c.0 - to.0) * 2.0 / 3.0, (c.1 - to.1) * 2.0 / 3.0), (0.0, 0.0)));
                }
            }
            tiny_skia::PathSegment::CubicTo(c1, c2, p) => {
                if let Some(last) = current.last_mut() {
                    let (from, c1, c2, to) = (last.0, xy(c1), xy(c2), xy(p));
                    last.2 = (c1.0 - from.0, c1.1 - from.1);
                    current.push((to, (c2.0 - to.0, c2.1 - to.1), (0.0, 0.0)));
                }
            }
            tiny_skia::PathSegment::Close => {
                // Qt's closeSubpath draws back to the start: the same node.
                if let (Some(first), Some(last)) = (current.first().copied(), current.last()) {
                    if (first.0 .0 - last.0 .0).hypot(first.0 .1 - last.0 .1) >= 1e-9 {
                        current.push((first.0, (0.0, 0.0), (0.0, 0.0)));
                    }
                }
            }
        }
    }
    flush(&mut current, &mut contours);
    let pair = |(x, y): (f64, f64)| Json::Array(vec![Json::Double(x), Json::Double(y)]);
    let mut points = Vec::new();
    for (k, contour) in contours.iter_mut().enumerate() {
        if contour.len() > 1 {
            let (first, last) = (contour[0], contour[contour.len() - 1]);
            if (first.0 .0 - last.0 .0).hypot(first.0 .1 - last.0 .1) < 1e-9 {
                contour[0].1 = last.1;
                contour.pop();
            }
        }
        for (n, node) in contour.iter().enumerate() {
            let mut o = wavy_core::project::Object::new();
            o.insert("p", pair(node.0));
            o.insert("in", pair(node.1));
            o.insert("out", pair(node.2));
            if k > 0 && n == 0 {
                o.insert("break", Json::Bool(true));
            }
            points.push(Json::Object(o));
        }
    }
    points
}

pub(crate) fn pair(node: Option<&Json>) -> (f64, f64) {
    let a = node.and_then(Json::as_array).unwrap_or(&[]);
    (a.first().map_or(0.0, |v| v.to_double(0.0)), a.get(1).map_or(0.0, |v| v.to_double(0.0)))
}

/// The outline a shape's points give (vectorPath): contours split where a
/// point says "break", each point's "out" and the next one's "in" its curve.
pub(crate) fn from_points(points: &[Json], closed: bool, steps: &mut Vec<Step>) {
    let mut contour: Vec<&Json> = Vec::new();
    let finish = |contour: &mut Vec<&Json>, steps: &mut Vec<Step>| {
        if contour.is_empty() {
            return;
        }
        let at = |n: &Json, key: &str| pair(n.as_object().and_then(|o| o.get(key)));
        let first = at(contour[0], "p");
        steps.push(Step::Move(first.0, first.1));
        let count = contour.len();
        for i in 1..count + usize::from(closed) {
            let previous = contour[(i - 1) % count];
            let next = contour[i % count];
            let (a, b) = (at(previous, "p"), at(next, "p"));
            let (out, inn) = (at(previous, "out"), at(next, "in"));
            if out == (0.0, 0.0) && inn == (0.0, 0.0) {
                steps.push(Step::Line(b.0, b.1));
            } else {
                steps.push(Step::Cubic(a.0 + out.0, a.1 + out.1, b.0 + inn.0, b.1 + inn.1, b.0, b.1));
            }
        }
        if closed {
            steps.push(Step::Close);
        }
        contour.clear();
    };
    for node in points {
        if node.as_object().is_some_and(|o| o.bool_or("break", false)) {
            finish(&mut contour, steps);
        }
        contour.push(node);
    }
    finish(&mut contour, steps);
}

/// The steps turned by `degrees` (QTransform::rotate) and put where the
/// layer goes.
pub(crate) fn built(steps: &[Step], degrees: f64, place: &Placed) -> PathBuilder {
    let (s, c) = if degrees == 0.0 { (0.0, 1.0) } else { (degrees.to_radians().sin(), degrees.to_radians().cos()) };
    let turn = |x: f64, y: f64| (x * c - y * s, x * s + y * c);
    let mut going = crate::perspective::Going::by(place);
    for step in steps {
        match *step {
            Step::Move(x, y) => going.move_to(turn(x, y)),
            Step::Line(x, y) => going.line_to(turn(x, y)),
            Step::Quad(x1, y1, x, y) => going.quad_to(turn(x1, y1), turn(x, y)),
            Step::Cubic(x1, y1, x2, y2, x, y) => going.cubic_to(turn(x1, y1), turn(x2, y2), turn(x, y)),
            Step::Close => going.close(),
        }
    }
    going.made
}

// ---- Contours of nodes (ShapeNode, shapeContours) --------------------------

type P = (f64, f64);

fn add(a: P, b: P) -> P {
    (a.0 + b.0, a.1 + b.1)
}

fn sub(a: P, b: P) -> P {
    (a.0 - b.0, a.1 - b.1)
}

fn mul(a: P, k: f64) -> P {
    (a.0 * k, a.1 * k)
}

fn length(a: P, b: P) -> f64 {
    (b.0 - a.0).hypot(b.1 - a.1)
}

/// A node of an outline: its point, the handle in and the handle out.
#[derive(Clone, Copy, Debug, Default)]
struct Node {
    point: P,
    inn: P,
    out: P,
}

type Contour = Vec<Node>;

/// shapeContours: the outline as QPainterPath holds its elements (a quad a
/// cubic, a close a line back to the start), each contour's nodes, a
/// repeated start folded away.
fn contours_of(steps: &[Step]) -> Vec<Contour> {
    let mut contours = Vec::new();
    let mut current: Contour = Vec::new();
    let mut start = (0.0, 0.0);
    let flush = |current: &mut Contour, contours: &mut Vec<Contour>| {
        if current.len() > 1 {
            contours.push(std::mem::take(current));
        }
        current.clear();
    };
    for step in steps {
        match *step {
            Step::Move(x, y) => {
                flush(&mut current, &mut contours);
                current.push(Node { point: (x, y), ..Node::default() });
                start = (x, y);
            }
            Step::Line(x, y) => {
                // QPainterPath::lineTo drops a line to where it already is.
                if current.last().is_some_and(|n| n.point != (x, y)) {
                    current.push(Node { point: (x, y), ..Node::default() });
                }
            }
            Step::Quad(cx, cy, x, y) => {
                let Some(last) = current.last_mut() else { continue };
                let p0 = last.point;
                let c1 = add(p0, mul(sub((cx, cy), p0), 2.0 / 3.0));
                let c2 = add((x, y), mul(sub((cx, cy), (x, y)), 2.0 / 3.0));
                last.out = sub(c1, p0);
                current.push(Node { point: (x, y), inn: sub(c2, (x, y)), out: (0.0, 0.0) });
            }
            Step::Cubic(x1, y1, x2, y2, x, y) => {
                let Some(last) = current.last_mut() else { continue };
                last.out = sub((x1, y1), last.point);
                current.push(Node { point: (x, y), inn: sub((x2, y2), (x, y)), out: (0.0, 0.0) });
            }
            Step::Close => {
                if current.last().is_some_and(|n| n.point != start) {
                    current.push(Node { point: start, ..Node::default() });
                }
            }
        }
    }
    flush(&mut current, &mut contours);
    for c in &mut contours {
        if c.len() > 1 && length(c[0].point, c[c.len() - 1].point) < 1e-9 {
            let last = c.pop().expect("two or more");
            c[0].inn = last.inn;
        }
    }
    contours
}

/// shapePathFromContours: every segment a cubic.
fn steps_from_contours(contours: &[Contour], closed: bool) -> Vec<Step> {
    let mut steps = Vec::new();
    for c in contours {
        if c.is_empty() {
            continue;
        }
        steps.push(Step::Move(c[0].point.0, c[0].point.1));
        let n = c.len();
        for i in 1..n + usize::from(closed) {
            let (a, b) = (c[(i - 1) % n], c[i % n]);
            let (c1, c2) = (add(a.point, a.out), add(b.point, b.inn));
            steps.push(Step::Cubic(c1.0, c1.1, c2.0, c2.1, b.point.0, b.point.1));
        }
        if closed {
            steps.push(Step::Close);
        }
    }
    steps
}

fn corner(n: &Node) -> bool {
    n.inn == (0.0, 0.0) && n.out == (0.0, 0.0)
}

/// flattenContour: a contour as a run of points, curves sampled about every
/// `step`, straight segments too when `split_straight`.
fn flatten(c: &Contour, closed: bool, step: f64, split_straight: bool) -> Vec<P> {
    let mut out = Vec::new();
    let n = c.len();
    if n == 0 {
        return out;
    }
    let segments = if closed { n } else { n - 1 };
    for i in 0..segments {
        let (a, b) = (c[i], c[(i + 1) % n]);
        out.push(a.point);
        let straight = a.out == (0.0, 0.0) && b.inn == (0.0, 0.0);
        let (p0, p1, p2, p3) = (a.point, add(a.point, a.out), add(b.point, b.inn), b.point);
        let len = if straight { length(p0, p3) } else { length(p0, p1) + length(p1, p2) + length(p2, p3) };
        if straight && !split_straight {
            continue;
        }
        let pieces = ((len / step) as i32).clamp(if straight { 1 } else { 2 }, 200);
        for j in 1..pieces {
            let t = f64::from(j) / f64::from(pieces);
            let u = 1.0 - t;
            if straight {
                out.push(add(p0, mul(sub(p3, p0), t)));
            } else {
                let w = (u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t);
                out.push((
                    w.0 * p0.0 + w.1 * p1.0 + w.2 * p2.0 + w.3 * p3.0,
                    w.0 * p0.1 + w.1 * p1.1 + w.2 * p2.1 + w.3 * p3.1,
                ));
            }
        }
    }
    if !closed {
        out.push(c[n - 1].point);
    }
    out
}

/// zigZag: points spaced evenly by length, thrown alternately to either
/// side of the line.
fn zig_zag(line: &[P], closed: bool, size: f64, ridges: f64) -> Vec<P> {
    if line.len() < 2 || size == 0.0 || ridges <= 0.0 {
        return line.to_vec();
    }
    let mut along = vec![0.0];
    for i in 1..line.len() {
        let next = along[i - 1] + length(line[i - 1], line[i]);
        along.push(next);
    }
    let last = *along.last().expect("one or more");
    let total = last + if closed { length(line[line.len() - 1], line[0]) } else { 0.0 };
    if total < 1e-6 {
        return line.to_vec();
    }
    let count = 2.max(((total / 100.0 * ridges + 0.5) as i32) * 2);
    let point_at = |s: f64| -> (P, P) {
        let mut s = s;
        if closed {
            s = ((s % total) + total) % total;
        }
        s = clamp(s, 0.0, total);
        let mut i = 1;
        while i < line.len() && along[i] < s {
            i += 1;
        }
        let (a, b);
        if i >= line.len() {
            if closed {
                a = line[line.len() - 1];
                b = line[0];
            } else {
                a = line[line.len() - 2];
                b = line[line.len() - 1];
            }
        } else {
            a = line[i - 1];
            b = line[i];
        }
        let len = length(a, b);
        let base = if i >= line.len() { last } else { along[i - 1] };
        let t = if len > 1e-9 { clamp((s - base) / len, 0.0, 1.0) } else { 0.0 };
        let tangent = if len > 1e-9 { mul(sub(b, a), 1.0 / len) } else { (1.0, 0.0) };
        (add(a, mul(sub(b, a), t)), tangent)
    };
    let mut out = Vec::new();
    for k in 0..count + if closed { 0 } else { 1 } {
        let s = total * f64::from(k) / f64::from(count);
        let (p, tangent) = point_at(s);
        let end = !closed && (k == 0 || k == count);
        let normal = (-tangent.1, tangent.0);
        out.push(if end { p } else { add(p, mul(normal, if k % 2 == 1 { size } else { -size })) });
    }
    out
}

/// nodeBounds.
fn node_bounds(contours: &[Contour]) -> Option<Rect> {
    let (mut x0, mut y0, mut x1, mut y1) = (1e300, 1e300, -1e300, -1e300);
    for c in contours {
        for n in c {
            x0 = f64::min(x0, n.point.0);
            x1 = f64::max(x1, n.point.0);
            y0 = f64::min(y0, n.point.1);
            y1 = f64::max(y1, n.point.1);
        }
    }
    if x0 > x1 {
        None
    } else {
        Some(Rect::new(x0, y0, x1 - x0, y1 - y0))
    }
}

/// puckerBloat.
fn pucker_bloat(contours: &mut [Contour], amount: f64) {
    if amount == 0.0 {
        return;
    }
    let center = node_bounds(contours).map_or((0.0, 0.0), |b| b.center());
    let a = amount / 100.0;
    for c in contours.iter_mut() {
        for n in c.iter_mut() {
            let moved = add(center, mul(sub(n.point, center), 1.0 - a * 0.5));
            let lean = mul(sub(n.point, moved), 1.1);
            n.inn = add(n.inn, lean);
            n.out = add(n.out, lean);
            n.point = moved;
        }
    }
}

/// roundCorners: every sharp corner given a curve of up to `radius`.
fn round_corners(contours: &[Contour], radius: f64, closed: bool) -> Vec<Contour> {
    if radius <= 0.0 {
        return contours.to_vec();
    }
    const K: f64 = 0.5522847498;
    let mut result = Vec::new();
    for c in contours {
        let n = c.len();
        let mut out = Vec::new();
        for i in 0..n {
            let node = c[i];
            let ends = !closed && (i == 0 || i == n - 1);
            if !corner(&node) || ends || n < 3 {
                out.push(node);
                continue;
            }
            let (prev, next, p) = (c[(i + n - 1) % n].point, c[(i + 1) % n].point, node.point);
            let (a, b) = (length(p, prev), length(p, next));
            if a < 1e-6 || b < 1e-6 {
                out.push(node);
                continue;
            }
            let r = radius.min(a / 2.0).min(b / 2.0);
            let start = add(p, mul(sub(prev, p), r / a));
            let end = add(p, mul(sub(next, p), r / b));
            out.push(Node { point: start, inn: (0.0, 0.0), out: mul(sub(p, start), K) });
            out.push(Node { point: end, inn: mul(sub(p, end), K), out: (0.0, 0.0) });
        }
        result.push(out);
    }
    result
}

// Wiggle Paths (shapes.cpp): the outline shaken by a smooth random field laid
// over the layer's own space. Detail says how many wiggles fit in a hundred
// pixels, Size how far a point is pushed on each axis, Speed how many times a
// second the field drifts to a new lie, Seed which field it is.

fn wiggle_mix(x: u64) -> u64 {
    let mut x = x.wrapping_add(0x9E37_79B9_7F4A_7C15);
    x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^ (x >> 31)
}

/// The field at one corner of its grid, on one axis, at one whole step of its
/// drift: -1 to 1.
fn wiggle_corner(seed: u64, column: i64, row: i64, axis: u64, step: i64) -> f64 {
    let mut h = wiggle_mix(seed ^ (column as u64).wrapping_mul(0xD6E8_FEB8_6659_FD93));
    h = wiggle_mix(h ^ (row as u64).wrapping_mul(0xA076_1D64_78BD_642F) ^ axis);
    h = wiggle_mix(h ^ step as u64);
    (h >> 11) as f64 / (1u64 << 52) as f64 - 1.0
}

/// Between the whole steps the corner glides through them (Catmull-Rom).
fn wiggle_corner_at(seed: u64, column: i64, row: i64, axis: u64, phase: f64) -> f64 {
    let whole = phase.floor();
    let step = whole as i64;
    let f = phase - whole;
    let at = |step: i64| wiggle_corner(seed, column, row, axis, step);
    let b = at(step);
    if f == 0.0 {
        return b;
    }
    let (a, c, d) = (at(step - 1), at(step + 1), at(step + 2));
    let v = b + 0.5 * f * (c - a + f * (2.0 * a - 5.0 * b + 4.0 * c - d + f * (3.0 * (b - c) + d - a)));
    clamp(v, -1.0, 1.0)
}

/// How far, in Size units, the field pushes a point.
fn wiggle_at(p: P, cell: f64, seed: u64, phase: f64) -> P {
    let (x, y) = (p.0 / cell, p.1 / cell);
    let (cx, cy) = (x.floor(), y.floor());
    let fade = |t: f64| t * t * t * (t * (t * 6.0 - 15.0) + 10.0);
    let (u, v) = (fade(x - cx), fade(y - cy));
    let (column, row) = (cx as i64, cy as i64);
    let pushed = |axis: u64| {
        let c00 = wiggle_corner_at(seed, column, row, axis, phase);
        let c10 = wiggle_corner_at(seed, column + 1, row, axis, phase);
        let c01 = wiggle_corner_at(seed, column, row + 1, axis, phase);
        let c11 = wiggle_corner_at(seed, column + 1, row + 1, axis, phase);
        (c00 * (1.0 - u) + c10 * u) * (1.0 - v) + (c01 * (1.0 - u) + c11 * u) * v
    };
    (pushed(0), pushed(1))
}

/// How far the field has drifted by layer frame `t`: Speed times the seconds,
/// or, when Speed changes, Speed summed over the time it has run.
fn wiggle_phase(frames: &Frames, li: usize, t: f64) -> f64 {
    let fps = if frames.scene.fps > 0 { f64::from(frames.scene.fps) } else { 30.0 };
    let speed = |at: f64| frames.value(li, slot::SHAPE_WIGGLE_SPEED as i32, at);
    if !frames.scene.layers[li].p[slot::SHAPE_WIGGLE_SPEED].varies() {
        return speed(t) * t / fps;
    }
    const STEPS: i32 = 96;
    let mut sum = 0.0;
    for i in 0..=STEPS {
        sum += speed(t * f64::from(i) / f64::from(STEPS)) * if i == 0 || i == STEPS { 0.5 } else { 1.0 };
    }
    sum * (t / f64::from(STEPS)) / fps
}

/// A contour as points about `step` apart, each marked a corner where the
/// outline turns at one of its own nodes.
fn wiggle_samples(c: &Contour, closed: bool, step: f64) -> Vec<(P, bool)> {
    let mut out = Vec::new();
    let n = c.len();
    if n == 0 {
        return out;
    }
    let null = |p: P| p.0 == 0.0 && p.1 == 0.0;
    let smooth = |node: &Node| {
        if null(node.inn) || null(node.out) {
            return false;
        }
        let cross = node.inn.0 * node.out.1 - node.inn.1 * node.out.0;
        let dot = node.inn.0 * node.out.0 + node.inn.1 * node.out.1;
        let lengths = node.inn.0.hypot(node.inn.1) * node.out.0.hypot(node.out.1);
        dot < 0.0 && cross.abs() <= 0.02 * lengths
    };
    let segments = if closed { n } else { n - 1 };
    for i in 0..segments {
        let (a, b) = (c[i], c[(i + 1) % n]);
        out.push((a.point, (!closed && i == 0) || !smooth(&a)));
        let straight = null(a.out) && null(b.inn);
        let (p0, p1, p2, p3) = (a.point, add(a.point, a.out), add(b.point, b.inn), b.point);
        let len = if straight { length(p0, p3) } else { length(p0, p1) + length(p1, p2) + length(p2, p3) };
        let pieces = ((len / step).ceil() as i64).clamp(1, 400);
        for j in 1..pieces {
            let t = j as f64 / pieces as f64;
            let u = 1.0 - t;
            let at = if straight {
                add(p0, mul(sub(p3, p0), t))
            } else {
                add(add(add(mul(p0, u * u * u), mul(p1, 3.0 * u * u * t)), mul(p2, 3.0 * u * t * t)), mul(p3, t * t * t))
            };
            out.push((at, false));
        }
    }
    if !closed {
        out.push((c[n - 1].point, true));
    }
    out
}

/// The shaken points as one contour: a curve through those that ran smoothly,
/// a corner at the rest.
fn wiggle_contour(points: &[(P, bool)], closed: bool) -> Contour {
    let n = points.len();
    let mut c = Contour::with_capacity(n);
    for i in 0..n {
        let (p, is_corner) = points[i];
        let end = !closed && (i == 0 || i == n - 1);
        let plain = Node { point: p, ..Node::default() };
        if is_corner || end || n < 3 {
            c.push(plain);
            continue;
        }
        let (prev, next) = (points[(i + n - 1) % n].0, points[(i + 1) % n].0);
        let along = sub(next, prev);
        let len = along.0.hypot(along.1);
        if len < 1e-9 {
            c.push(plain);
            continue;
        }
        let along = (along.0 / len, along.1 / len);
        let inn = mul((-along.0, -along.1), length(prev, p) / 3.0);
        c.push(Node { point: p, inn, out: mul(along, length(p, next) / 3.0) });
    }
    c
}

fn wiggle_paths(contours: &[Contour], closed: bool, size: f64, detail: f64, seed: u64, phase: f64) -> Vec<Contour> {
    let cell = clamp(100.0 / detail, 1.0, 100000.0);
    let step = clamp(cell / 4.0, 1.0, 6.0);
    contours
        .iter()
        .map(|c| {
            let mut points = wiggle_samples(c, closed, step);
            for p in &mut points {
                p.0 = add(p.0, mul(wiggle_at(p.0, cell, seed, phase), size));
            }
            wiggle_contour(&points, closed)
        })
        .collect()
}

/// shapeWiggleMoves: whether Wiggle Paths drifts on its own, a new picture
/// every frame, keys or not.
pub fn wiggle_moves(l: &Layer) -> bool {
    // Switched off, it stands still.
    if crate::modifiers::is_off(l, "wiggle") {
        return false;
    }
    let never = |at: usize| !l.p[at].varies() && l.p[at].keyed_at(0.0) == 0.0;
    if never(slot::SHAPE_WIGGLE_SIZE) || never(slot::SHAPE_WIGGLE_SPEED) {
        return false;
    }
    let detail = &l.p[slot::SHAPE_WIGGLE_DETAIL];
    if !detail.varies() && detail.keyed_at(0.0) <= 0.0 {
        return false;
    }
    l.kind == "shape" || parametric(l)
}

/// Offset Path, as modifiedShape does it: the outline united with a ring as
/// wide as the offset (a round pen), or the ring cut out of it; an open line
/// becomes the ring.
fn offset_steps(steps: Vec<Step>, offset: f64, closed: bool) -> Vec<Step> {
    let identity = Transform::identity();
    let place = Placed { world: &identity, view: tiny_skia::Transform::identity() };
    let Some(path) = built(&steps, 0.0, &place).finish() else { return steps };
    let round = Stroke { width: (offset.abs() * 2.0) as f32, line_cap: LineCap::Round, line_join: LineJoin::Round, ..Stroke::default() };
    let Some(ring) = path.stroke(&round, 4.0) else { return steps };
    let ring = crate::booleans::flatten_fine(&ring);
    let contours = if closed {
        let path = crate::booleans::flatten_fine(&path);
        // ("subtract" cuts the first of the two from the second.)
        let made = if offset > 0.0 { crate::booleans::combine(&[path, ring], "unite") } else { crate::booleans::combine(&[ring, path], "subtract") };
        made.unwrap_or_default()
    } else {
        ring
    };
    let mut out = Vec::new();
    for c in &contours {
        let Some(first) = c.first() else { continue };
        out.push(Step::Move(first[0], first[1]));
        out.extend(c[1..].iter().map(|p| Step::Line(p[0], p[1])));
        out.push(Step::Close);
    }
    out
}

/// modifiedShape: the outline after its modifiers.
fn modified(source: Vec<Step>, frames: &Frames, li: usize, t: f64, closed: bool) -> Vec<Step> {
    let v = |at: usize| crate::modifiers::drawn(frames, li, at, t);
    let round = v(slot::SHAPE_ROUND_CORNERS).max(0.0);
    let pucker = v(slot::SHAPE_PUCKER_BLOAT);
    let (zig_size, ridges) = (v(slot::SHAPE_ZIG_ZAG_SIZE), v(slot::SHAPE_ZIG_ZAG_RIDGES));
    let twist = v(slot::SHAPE_TWIST);
    let offset = v(slot::SHAPE_OFFSET_PATH);
    let zig = zig_size != 0.0 && ridges > 0.0;
    let (wiggle_size, wiggle_detail) = (v(slot::SHAPE_WIGGLE_SIZE), v(slot::SHAPE_WIGGLE_DETAIL));
    let wiggle = wiggle_size != 0.0 && wiggle_detail > 0.0;
    if round == 0.0 && pucker == 0.0 && !zig && twist == 0.0 && offset == 0.0 && !wiggle {
        return source;
    }
    if source.is_empty() {
        return source;
    }
    let mut contours = contours_of(&source);
    if contours.is_empty() {
        return source;
    }
    pucker_bloat(&mut contours, pucker);
    if zig || twist != 0.0 {
        let b = node_bounds(&contours).unwrap_or(Rect::NULL);
        let center = b.center();
        let reach = 1f64.max(b.w.hypot(b.h) / 2.0);
        contours = contours
            .iter()
            .map(|c| {
                let mut line = flatten(c, closed, 6.0, twist != 0.0);
                if zig {
                    line = zig_zag(&line, closed, zig_size, ridges);
                }
                if twist != 0.0 {
                    for p in &mut line {
                        let d = sub(*p, center);
                        let angle = twist * std::f64::consts::PI / 180.0 * d.0.hypot(d.1) / reach;
                        let (cs, sn) = (angle.cos(), angle.sin());
                        *p = add(center, (d.0 * cs - d.1 * sn, d.0 * sn + d.1 * cs));
                    }
                }
                line.into_iter().map(|p| Node { point: p, ..Node::default() }).collect()
            })
            .collect();
    }
    let mut contours = round_corners(&contours, round, closed);
    // The finished outline shaken, rounded corners and all; Offset Path then
    // grows or shrinks it as it shakes.
    if wiggle {
        let seed = wiggle_mix(v(slot::SHAPE_WIGGLE_SEED).round() as i64 as u64);
        contours = wiggle_paths(&contours, closed, wiggle_size, wiggle_detail, seed, wiggle_phase(frames, li, t));
    }
    let steps = steps_from_contours(&contours, closed);
    if offset == 0.0 {
        return steps;
    }
    offset_steps(steps, offset, closed)
}

/// A cubic, measured: 32 samples of the distance along it (MeasuredCubic).
struct Measured {
    curve: [P; 4],
    distance: [f64; 33],
    start: f64,
    length: f64,
    begins_contour: bool,
}

fn cubic_point(c: &[P; 4], t: f64) -> P {
    let a = add(c[0], mul(sub(c[1], c[0]), t));
    let b = add(c[1], mul(sub(c[2], c[1]), t));
    let d = add(c[2], mul(sub(c[3], c[2]), t));
    let e = add(a, mul(sub(b, a), t));
    let f = add(b, mul(sub(d, b), t));
    add(e, mul(sub(f, e), t))
}

fn split_cubic(c: &[P; 4], t: f64) -> ([P; 4], [P; 4]) {
    let a = add(c[0], mul(sub(c[1], c[0]), t));
    let b = add(c[1], mul(sub(c[2], c[1]), t));
    let d = add(c[2], mul(sub(c[3], c[2]), t));
    let e = add(a, mul(sub(b, a), t));
    let f = add(b, mul(sub(d, b), t));
    let point = add(e, mul(sub(f, e), t));
    ([c[0], a, e, point], [point, f, d, c[3]])
}

impl Measured {
    fn time_at(&self, wanted: f64) -> f64 {
        let wanted = clamp(wanted, 0.0, self.length);
        let upper = self.distance.partition_point(|&d| d <= wanted);
        if upper == 0 {
            return 0.0;
        }
        if upper == self.distance.len() {
            return 1.0;
        }
        let (a, b) = (self.distance[upper - 1], self.distance[upper]);
        let within = if b > a { (wanted - a) / (b - a) } else { 0.0 };
        (upper as f64 - 1.0 + within) / 32.0
    }
}

/// trimPath: the part of the outline from `start` to `end` of its length
/// (0..1), shifted round by `offset` turns.
fn trim(source: &[Step], closed: bool, start: f64, end: f64, offset: f64) -> Vec<Step> {
    let mut segments = Vec::new();
    let mut total = 0.0;
    for c in contours_of(source) {
        let n = c.len();
        let edges = if closed { n } else { n.saturating_sub(1) };
        for edge in 0..edges {
            let (from, to) = (c[edge], c[(edge + 1) % n]);
            let curve = [from.point, add(from.point, from.out), add(to.point, to.inn), to.point];
            let mut distance = [0.0; 33];
            let mut previous = curve[0];
            for sample in 1..=32 {
                let point = cubic_point(&curve, f64::from(sample) / 32.0);
                distance[sample as usize] = distance[sample as usize - 1] + length(previous, point);
                previous = point;
            }
            let len = distance[32];
            segments.push(Measured { curve, distance, start: total, length: len, begins_contour: edge == 0 });
            total += len;
        }
    }
    let mut out = Vec::new();
    if total <= 1e-9 || end <= start + 1e-9 {
        return out;
    }
    let span = end - start;
    let mut shifted = (start + offset) % 1.0;
    if shifted < 0.0 {
        shifted += 1.0;
    }
    let mut append = |from_fraction: f64, to_fraction: f64| {
        let (from_d, to_d) = (from_fraction * total, to_fraction * total);
        let mut drawing = false;
        for s in &segments {
            let segment_end = s.start + s.length;
            let (from, to) = (from_d.max(s.start), to_d.min(segment_end));
            if to <= from + 1e-9 || s.length <= 1e-9 {
                continue;
            }
            let (t0, t1) = (s.time_at(from - s.start), s.time_at(to - s.start));
            let mut piece = split_cubic(&s.curve, t1).0;
            if t0 > 0.0 && t1 > 1e-9 {
                piece = split_cubic(&piece, clamp(t0 / t1, 0.0, 1.0)).1;
            }
            if !drawing || (s.begins_contour && from <= s.start + 1e-9) {
                out.push(Step::Move(piece[0].0, piece[0].1));
            }
            out.push(Step::Cubic(piece[1].0, piece[1].1, piece[2].0, piece[2].1, piece[3].0, piece[3].1));
            drawing = true;
        }
    };
    let shifted_end = shifted + span;
    if shifted_end <= 1.0 {
        append(shifted, shifted_end);
    } else {
        append(shifted, 1.0);
        append(0.0, shifted_end - 1.0);
    }
    out
}

/// shapeTrimActive.
pub(crate) fn trim_active(frames: &Frames, li: usize, t: f64) -> bool {
    let start = clamp(crate::modifiers::drawn(frames, li, slot::SHAPE_TRIM_START, t), 0.0, 100.0);
    let end = clamp(crate::modifiers::drawn(frames, li, slot::SHAPE_TRIM_END, t), 0.0, 100.0);
    start > 0.000001 || end < 99.999999
}

/// shapeGeometry: the outline the layer draws at its frame `t`, and its
/// Offset Path.
pub(crate) fn geometry(l: &Layer, frames: &Frames, li: usize, t: f64) -> Vec<Step> {
    let points = from_points_kind(l);
    let closed = if points { l.shape_closed } else { true };
    let source = if points {
        let mut steps = Vec::new();
        from_points(&points_at(l, t), l.shape_closed, &mut steps);
        steps
    } else {
        generated(generator_kind(l), frames, li, t)
    };
    let source = modified(source, frames, li, t, closed);
    if !trim_active(frames, li, t) {
        return source;
    }
    let start = clamp(crate::modifiers::drawn(frames, li, slot::SHAPE_TRIM_START, t), 0.0, 100.0) / 100.0;
    let end = clamp(crate::modifiers::drawn(frames, li, slot::SHAPE_TRIM_END, t), 0.0, 100.0) / 100.0;
    if end <= start + 1e-9 {
        return Vec::new();
    }
    let turn = crate::modifiers::drawn(frames, li, slot::SHAPE_TRIM_OFFSET, t) / 360.0;
    trim(&source, l.shape_closed, start, end, turn)
}

/// shapeGeometry as a path in the layer's own space, filled or not (what
/// Break Shape Open turns into points).
pub fn outline(l: &Layer, frames: &Frames, li: usize, t: f64) -> Option<tiny_skia::Path> {
    let steps = geometry(l, frames, li, t);
    let identity = Transform::identity();
    let place = Placed { world: &identity, view: tiny_skia::Transform::identity() };
    built(&steps, 0.0, &place).finish()
}

/// shapeOutlineBeforeModifiers: the outline its points or its generator give,
/// before Offset Paths, Zig Zag and the rest, and before Trim Paths.
fn before_modifiers(l: &Layer, frames: &Frames, li: usize, t: f64) -> Vec<Step> {
    if from_points_kind(l) {
        let mut steps = Vec::new();
        from_points(&points_at(l, t), l.shape_closed, &mut steps);
        steps
    } else {
        generated(generator_kind(l), frames, li, t)
    }
}

/// A segment of a path: start, its two handles, end.
pub type Segment = [(f64, f64); 4];

/// pathSegments: the first contour of the steps, as QPainterPath holds them,
/// as segments of four points. A straight one is given handles a third of the
/// way along, so something moving along it keeps its pace to the corner.
fn path_segments(steps: &[Step]) -> Vec<Segment> {
    let straight = |a: (f64, f64), b: (f64, f64)| [a, (a.0 + (b.0 - a.0) / 3.0, a.1 + (b.1 - a.1) / 3.0), (b.0 - (b.0 - a.0) / 3.0, b.1 - (b.1 - a.1) / 3.0), b];
    let same = |a: (f64, f64), b: (f64, f64)| (b.0 - a.0).hypot(b.1 - a.1) <= 1e-9;
    let mut segments = Vec::new();
    let mut at = (0.0, 0.0);
    let mut start = (0.0, 0.0);
    let mut moved = false;
    for step in steps {
        match *step {
            Step::Move(x, y) => {
                // QPainterPath keeps one move where two follow each other.
                if moved && !segments.is_empty() {
                    break;
                }
                moved = true;
                at = (x, y);
                start = at;
            }
            Step::Line(x, y) => {
                if !same(at, (x, y)) {
                    segments.push(straight(at, (x, y)));
                }
                at = (x, y);
            }
            Step::Quad(cx, cy, x, y) => {
                let one = ((at.0 + 2.0 * cx) / 3.0, (at.1 + 2.0 * cy) / 3.0);
                let two = ((x + 2.0 * cx) / 3.0, (y + 2.0 * cy) / 3.0);
                push_curve(&mut segments, &mut at, one, two, (x, y));
            }
            Step::Cubic(ax, ay, bx, by, x, y) => push_curve(&mut segments, &mut at, (ax, ay), (bx, by), (x, y)),
            Step::Close => {
                if !same(at, start) {
                    segments.push(straight(at, start));
                }
                at = start;
            }
        }
    }
    segments
}

fn push_curve(segments: &mut Vec<Segment>, at: &mut (f64, f64), one: (f64, f64), two: (f64, f64), end: (f64, f64)) {
    let same = |a: (f64, f64), b: (f64, f64)| (b.0 - a.0).hypot(b.1 - a.1) <= 1e-9;
    let here = one;
    if same(*at, end) && same(*at, here) && same(*at, two) {
        return;
    }
    if same(*at, here) && same(two, end) {
        let (a, b) = (*at, end);
        segments.push([a, (a.0 + (b.0 - a.0) / 3.0, a.1 + (b.1 - a.1) / 3.0), (b.0 - (b.0 - a.0) / 3.0, b.1 - (b.1 - a.1) / 3.0), b]);
    } else {
        segments.push([*at, here, two, end]);
    }
    *at = end;
}

/// followPathCore's path: mask `mask` of layer `li` (None: a shape layer's own
/// outline before its modifiers) as it stands at Main frame `frame`, carried
/// where Track Mask has carried it, in the Main's pixels.
pub fn segments_in_main(l: &Layer, frames: &Frames, li: usize, mask: Option<usize>, frame: f64) -> Vec<Segment> {
    let t = frame - l.start;
    let steps = match mask {
        Some(m) => {
            let Some(o) = l.masks.get(m).and_then(Json::as_object) else { return Vec::new() };
            let points = crate::maskshapes::points_at(l, m, t);
            if points.len() < 2 {
                return Vec::new();
            }
            let mut steps = Vec::new();
            from_points(&points, crate::maskshapes::closed(o), &mut steps);
            let (dx, dy) = crate::maskshapes::offset_at(l, o, frames, li, t);
            if dx != 0.0 || dy != 0.0 {
                steps = mapped(&steps, &|x, y| (x + dx, y + dy));
            }
            steps
        }
        None => {
            if l.kind != "shape" {
                return Vec::new();
            }
            before_modifiers(l, frames, li, t)
        }
    };
    let world = frames.world_transform(li, frame);
    path_segments(&mapped(&steps, &|x, y| world.map(x, y)))
}

/// reversedShapePoints: an outline the other way round, as shape points. A
/// loop keeps its first point, a line starts at its end, and each node's
/// handles trade places. Empty when the outline has none.
fn reversed_steps(steps: &[Step], closed: bool) -> Vec<Json> {
    let mut contours = contours_of(steps);
    if contours.is_empty() {
        return Vec::new();
    }
    for c in &mut contours {
        let mut back: Contour = Vec::with_capacity(c.len());
        if closed {
            back.push(c[0]);
            back.extend(c[1..].iter().rev().copied());
        } else {
            back.extend(c.iter().rev().copied());
        }
        for node in &mut back {
            std::mem::swap(&mut node.inn, &mut node.out);
        }
        *c = back;
    }
    let identity = Transform::identity();
    let place = Placed { world: &identity, view: tiny_skia::Transform::identity() };
    match built(&steps_from_contours(&contours, closed), 0.0, &place).finish() {
        Some(path) => shape_points_from_path(&path),
        None => Vec::new(),
    }
}

/// Layer > Reverse Path Direction for one shape: its own outline (a
/// generator's turned into points) the other way round, at time `t`.
pub fn reversed_outline(l: &Layer, frames: &Frames, li: usize, t: f64) -> Vec<Json> {
    let closed = if from_points_kind(l) { l.shape_closed } else { true };
    reversed_steps(&before_modifiers(l, frames, li, t), closed)
}

/// A list of shape points the other way round (what each of a shape's
/// Path keys holds turns too, to go on blending point for point).
pub fn reversed_points(points: &[Json], closed: bool) -> Vec<Json> {
    let mut steps = Vec::new();
    from_points(points, closed, &mut steps);
    reversed_steps(&steps, closed)
}

/// The outline before modifiers, every point put through `map`, as shape
/// points (shapePointsFromPath of the mapped path), in full precision.
pub fn outline_points(l: &Layer, frames: &Frames, li: usize, t: f64, map: &dyn Fn(f64, f64) -> (f64, f64)) -> Vec<Json> {
    let pair = |(x, y): P| Json::Array(vec![Json::Double(x), Json::Double(y)]);
    let mut points = Vec::new();
    for contour in contours_of(&mapped(&before_modifiers(l, frames, li, t), map)) {
        let again = !points.is_empty();
        for (n, node) in contour.iter().enumerate() {
            let mut o = wavy_core::project::Object::new();
            o.insert("p", pair(node.point));
            o.insert("in", pair(node.inn));
            o.insert("out", pair(node.out));
            if again && n == 0 {
                o.insert("break", Json::Bool(true));
            }
            points.push(Json::Object(o));
        }
    }
    points
}

/// The steps with every point put through `f`.
fn mapped(steps: &[Step], f: &dyn Fn(f64, f64) -> (f64, f64)) -> Vec<Step> {
    steps
        .iter()
        .map(|step| match *step {
            Step::Move(x, y) => {
                let (x, y) = f(x, y);
                Step::Move(x, y)
            }
            Step::Line(x, y) => {
                let (x, y) = f(x, y);
                Step::Line(x, y)
            }
            Step::Quad(x1, y1, x, y) => {
                let ((x1, y1), (x, y)) = (f(x1, y1), f(x, y));
                Step::Quad(x1, y1, x, y)
            }
            Step::Cubic(x1, y1, x2, y2, x, y) => {
                let ((x1, y1), (x2, y2), (x, y)) = (f(x1, y1), f(x2, y2), f(x, y));
                Step::Cubic(x1, y1, x2, y2, x, y)
            }
            Step::Close => Step::Close,
        })
        .collect()
}

/// The steps as a path, every point where the steps say.
fn path_of_steps(steps: &[Step]) -> Option<tiny_skia::Path> {
    let identity = Transform::identity();
    let place = Placed { world: &identity, view: tiny_skia::Transform::identity() };
    built(steps, 0.0, &place).finish()
}

/// Layer > Masks to Shape Layer, the outline: every mask of the layer as it
/// stands at Main frame `frame` -- its Mask Path keys, the move Track Mask
/// carried it by -- through the layer's world transform, so in the Main's
/// pixels; and whether every one of them is closed. None without a mask of
/// two points or more.
pub fn masks_in_main(l: &Layer, frames: &Frames, li: usize, frame: f64) -> Option<(tiny_skia::Path, bool)> {
    let t = frame - l.start;
    let world = frames.world_transform(li, frame);
    let mut steps = Vec::new();
    let mut closed = true;
    for (at, mask) in l.masks.iter().enumerate() {
        let Some(o) = mask.as_object() else { continue };
        let points = crate::maskshapes::points_at(l, at, t);
        if points.len() < 2 {
            continue;
        }
        let shut = crate::maskshapes::closed(o);
        closed = closed && shut;
        let (dx, dy) = crate::maskshapes::offset_at(l, o, frames, li, t);
        let mut one = Vec::new();
        from_points(&points, shut, &mut one);
        steps.extend(mapped(&one, &|x, y| world.map(x + dx, y + dy)));
    }
    if steps.is_empty() {
        return None;
    }
    Some((path_of_steps(&steps)?, closed))
}

/// placeShapeOutline, the points: an outline in the Main's pixels as points
/// of the layer's own, back through the transform it is drawn with at
/// Main frame `frame`. None when that transform cannot be undone.
pub fn points_in_layer(world: &Transform, main: &tiny_skia::Path) -> Option<Vec<Json>> {
    let back = world.inverted()?;
    let xy = |p: tiny_skia::Point| (f64::from(p.x), f64::from(p.y));
    let mut steps = Vec::new();
    for segment in main.segments() {
        steps.push(match segment {
            tiny_skia::PathSegment::MoveTo(p) => Step::Move(xy(p).0, xy(p).1),
            tiny_skia::PathSegment::LineTo(p) => Step::Line(xy(p).0, xy(p).1),
            tiny_skia::PathSegment::QuadTo(c, p) => Step::Quad(xy(c).0, xy(c).1, xy(p).0, xy(p).1),
            tiny_skia::PathSegment::CubicTo(a, b, p) => Step::Cubic(xy(a).0, xy(a).1, xy(b).0, xy(b).1, xy(p).0, xy(p).1),
            tiny_skia::PathSegment::Close => Step::Close,
        });
    }
    let path = path_of_steps(&mapped(&steps, &|x, y| back.map(x, y)))?;
    Some(shape_points_from_path(&path))
}

/// Whether a shape is drawn from its own points (shapeFromPoints).
pub fn drawn_from_points(l: &Layer) -> bool {
    from_points_kind(l)
}

/// layerExtrudeOutline of a shape, in the layer's own space: its filled
/// outline, Offset Path and all, out to the edge of a stroke that reaches past
/// it; none when the shape is not filled.
pub fn wall_outline(l: &Layer, frames: &Frames, li: usize, t: f64) -> Option<tiny_skia::Path> {
    if !l.shape_fill {
        return None;
    }
    let steps = geometry(l, frames, li, t);
    let identity = Transform::identity();
    let place = Placed { world: &identity, view: tiny_skia::Transform::identity() };
    let mut path = built(&steps, 0.0, &place).finish()?;
    // An Inside stroke stays within the shape; any other carries its edge out.
    if (l.stroke_width > 0.0 && l.stroke_color.alpha >> 8 > 0 || crate::shapegradient::strokes(l)) && !(l.shape_closed && l.stroke_mode == 0) {
        if let Some(stroke) = stroke_outline(l, frames, li, t, &path) {
            let both = [crate::booleans::flatten_fine(&path), crate::booleans::flatten_fine(&stroke)];
            path = crate::booleans::path_of(&crate::booleans::combine(&both, "unite")?, 0.0, 0.0)?;
        }
    }
    Some(path)
}

/// layerOwnBounds of a shape: the box of its outline in its own space, and of
/// what its stroke covers where that reaches past it.
pub fn bounds(l: &Layer, frames: &Frames, li: usize, t: f64) -> Option<Rect> {
    let steps = geometry(l, frames, li, t);
    if steps.is_empty() {
        return None;
    }
    let identity = Transform::identity();
    let place = Placed { world: &identity, view: tiny_skia::Transform::identity() };
    let path = built(&steps, 0.0, &place).finish()?;
    let boxed = |b: tiny_skia::Rect| Rect::new(f64::from(b.left()), f64::from(b.top()), f64::from(b.width()), f64::from(b.height()));
    let r = boxed(path.compute_tight_bounds()?);
    if l.stroke_width <= 0.0 || (l.shape_closed && l.stroke_mode == 0) {
        return Some(r);
    }
    Some(match stroke_box(l, frames, li, t, &path) {
        Some(stroke) => r.united(&boxed(stroke)),
        None => r,
    })
}

/// The box of what the stroke of `path` covers, remembered by all it is made
/// of: asked for at every moment and for every copy the layer is drawn at, its
/// outline -- dashes, round caps -- takes longer than laying the layer does.
fn stroke_box(l: &Layer, frames: &Frames, li: usize, t: f64, path: &tiny_skia::Path) -> Option<tiny_skia::Rect> {
    static KNOWN: LazyLock<Mutex<HashMap<u64, Option<tiny_skia::Rect>>>> = LazyLock::new(Mutex::default);
    const MANY: usize = 4096;
    const READ: [usize; 9] = [
        slot::SHAPE_DASH,
        slot::SHAPE_DASH_GAP,
        slot::SHAPE_DASH_OFFSET,
        slot::SHAPE_TAPER_START_LENGTH,
        slot::SHAPE_TAPER_END_LENGTH,
        slot::SHAPE_TAPER_START_WIDTH,
        slot::SHAPE_TAPER_END_WIDTH,
        slot::SHAPE_TAPER_START_EASE,
        slot::SHAPE_TAPER_END_EASE,
    ];
    let mut h = std::collections::hash_map::DefaultHasher::new();
    for p in path.points() {
        (p.x.to_bits(), p.y.to_bits()).hash(&mut h);
    }
    for verb in path.verbs() {
        h.write_u8(*verb as u8);
    }
    (l.shape_closed, trim_active(frames, li, t), l.stroke_mode, l.stroke_width.to_bits(), l.shape_stroke_cap).hash(&mut h);
    READ.map(|at| crate::modifiers::drawn(frames, li, at, t).to_bits()).hash(&mut h);
    layer_metric(l, frames, li, t).map(|m| [m.sx, m.ky, m.kx, m.sy, m.tx, m.ty].map(f32::to_bits)).hash(&mut h);
    let key = h.finish();
    if let Some(known) = KNOWN.lock().unwrap_or_else(PoisonError::into_inner).get(&key) {
        return *known;
    }
    let found = stroke_outline(l, frames, li, t, path).and_then(|o| o.compute_tight_bounds());
    let mut known = KNOWN.lock().unwrap_or_else(PoisonError::into_inner);
    if known.len() >= MANY {
        known.clear();
    }
    known.insert(key, found);
    found
}

/// shapeStrokeOutline: what the stroke of `path` covers, in the layer's own
/// space -- its caps, dashes and taper, made as wide across as down where the
/// layer is stretched (normalizedShapeStrokeMetric).
fn stroke_outline(l: &Layer, frames: &Frames, li: usize, t: f64, path: &tiny_skia::Path) -> Option<tiny_skia::Path> {
    let closed = l.shape_closed && !trim_active(frames, li, t);
    let width = if !closed || l.stroke_mode == 2 { l.stroke_width } else { l.stroke_width * 2.0 };
    let cap = if l.shape_stroke_cap == 1 { LineCap::Butt } else { LineCap::Round };
    let metric = layer_metric(l, frames, li, t);
    let (shaped, back) = match metric.and_then(|m| Some((path.clone().transform(m)?, m.invert()?))) {
        Some((shaped, back)) => (shaped, Some(back)),
        None => (path.clone(), None),
    };
    let outline = match crate::taper::Taper::of(frames, li, t) {
        Some(taper) => {
            let v = |at: usize| crate::modifiers::drawn(frames, li, at, t);
            crate::taper::stroke(&shaped, width, &taper, cap != LineCap::Butt, v(slot::SHAPE_DASH), v(slot::SHAPE_DASH_GAP), v(slot::SHAPE_DASH_OFFSET), 0.75)?
        }
        None => {
            let dashed = match dashes_of(frames, li, t) {
                Some(dash) => opened(&shaped)?.dash(&dash, 4.0)?,
                None => shaped,
            };
            dashed.stroke(&Stroke { width: width as f32, line_cap: cap, line_join: LineJoin::Miter, miter_limit: 2.0, ..Stroke::default() }, 4.0)?
        }
    };
    match back {
        Some(back) => outline.transform(back),
        None => Some(outline),
    }
}

/// The first contour of the outline its points or its generator give, before
/// the modifiers, as points and handles; None for a layer that is no shape.
pub fn own_outline(l: &Layer, frames: &Frames, li: usize, t: f64) -> Option<wavy_core::project::services::Outline> {
    let points = from_points_kind(l);
    if !points && generator_kind(l).is_empty() {
        return None;
    }
    let mut out = wavy_core::project::services::Outline { closed: if points { l.shape_closed } else { true }, ..Default::default() };
    if let Some(first) = contours_of(&before_modifiers(l, frames, li, t)).first() {
        for node in first {
            out.points.push(node.point);
            out.ins.push(node.inn);
            out.outs.push(node.out);
        }
    }
    Some(out)
}

/// sourceRectAtTime of a shape: its outline's box, and with `extents` its
/// stroke's too.
pub fn source_box(l: &Layer, frames: &Frames, li: usize, t: f64, extents: bool) -> [f64; 4] {
    let steps = geometry(l, frames, li, t);
    let identity = Transform::identity();
    let place = Placed { world: &identity, view: tiny_skia::Transform::identity() };
    let Some(path) = built(&steps, 0.0, &place).finish() else { return [0.0; 4] };
    let Some(mut found) = path.compute_tight_bounds() else { return [0.0; 4] };
    if extents && l.stroke_width > 0.0 {
        let closed = l.shape_closed && !trim_active(frames, li, t);
        let width = if !closed || l.stroke_mode == 2 { l.stroke_width } else { l.stroke_width * 2.0 };
        let cap = if l.shape_stroke_cap == 1 { LineCap::Butt } else { LineCap::Round };
        let pen = Stroke { width: width as f32, line_cap: cap, line_join: LineJoin::Miter, miter_limit: 2.0, ..Stroke::default() };
        if let Some(around) = path.stroke(&pen, 4.0).and_then(|o| o.compute_tight_bounds()) {
            let (left, top) = (found.left().min(around.left()), found.top().min(around.top()));
            let (right, bottom) = (found.right().max(around.right()), found.bottom().max(around.bottom()));
            found = tiny_skia::Rect::from_ltrb(left, top, right, bottom).unwrap_or(found);
        }
    }
    [f64::from(found.left()), f64::from(found.top()), f64::from(found.width()), f64::from(found.height())]
}

/// drawLayer for a shape: its fill, then its stroke clipped inside or
/// outside it, or on the line.
/// Whether it drew, and the box it drew in where that is known (so the
/// picture need not be looked through for it).
pub fn draw(onto: &mut Pixmap, l: &Layer, frames: &Frames, li: usize, t: f64, place: &Placed) -> (bool, Option<[u32; 4]>) {
    match prepare(l, frames, li, t, place) {
        Some(p) => draw_prepared(onto, l, frames, li, t, &p),
        None => (false, None),
    }
}

/// `draw`, the shape made ready already (`prepare`, of the same layer at the
/// same moment).
pub(crate) fn draw_prepared(onto: &mut Pixmap, l: &Layer, frames: &Frames, li: usize, t: f64, p: &Prepared) -> (bool, Option<[u32; 4]>) {
    if let Some(thin) = &p.thin {
        return (draw_whole(onto, l, frames, li, t, p, thin), None);
    }
    let (w, h) = (onto.width(), onto.height());
    let rows = crate::bands::rows_in(p.reach, p.grow, h);
    crate::bands::strips(onto, rows, &|strip: &mut tiny_skia::PixmapMut, top: f32| p.paint(strip, 0.0, top));
    (p.filled || p.stroked, p.area(w, h))
}

/// A shape made ready to be drawn -- its outline and its stroke's where
/// they land, cut into lines, and their paints -- by `paint`, anywhere, on
/// any thread: in the frame (`draw`), or apart in a picture of its own box
/// (`draw_apart`), many at once.
pub(crate) struct Prepared {
    /// The box its outline lies in where it lands.
    reach: Option<tiny_skia::Rect>,
    /// Of one with a stroke a pixel thin or less its outline, what takes that to the
    /// frame, and how much wider than told its stroke lies along it: drawn whole, as
    /// tiny-skia draws a hairline (`draw` only).
    thin: Option<(tiny_skia::Path, tiny_skia::Transform, f64)>,
    filled: bool,
    stroked: bool,
    lines: Option<Lines>,
    stroke_lines: Option<Lines>,
    fill_paint: Option<Brush>,
    stroke_paint: Brush,
    /// The same two for the card, and where they lie.
    fill_ink: Option<Ink>,
    stroke_ink: Ink,
    lies: Lies,
    mode: i32,
    /// How far past its outline it may draw (its stroke, a mitred corner).
    grow: f32,
}

impl Prepared {
    /// Its fill, then its stroke inside, outside or on the line, onto a
    /// picture whose top left is at frame pixel (left, top).
    fn paint(&self, onto: &mut tiny_skia::PixmapMut, left: f32, top: f32) {
        let (lines, stroke_lines, mode) = (&self.lines, &self.stroke_lines, self.mode);
        // The shape's own outline, for a stroke inside or outside it. (Without one
        // nothing lies inside it, and all outside.)
        let none = Lines::default();
        let shape = lines.as_ref().unwrap_or(&none);
        // A filled Outside stroke: the whole outline first and the fill over
        // its inner half (shapeFillsOf) -- two antialiased edges clipped
        // against each other would leave a dark seam.
        let under = mode == 1 && self.fill_paint.is_some() && lines.is_some();
        if let Some(s) = stroke_lines.as_ref().filter(|_| under) {
            self.stroke_paint.fill(onto, s, left, top, None);
        }
        if let (Some(paint), Some(fill)) = (&self.fill_paint, lines) {
            paint.fill(onto, fill, left, top, None);
        }
        if let Some(s) = stroke_lines.as_ref().filter(|_| !under) {
            match mode {
                0 => self.stroke_paint.fill(onto, s, left, top, Some((shape, false))),
                1 => self.stroke_paint.fill(onto, s, left, top, Some((shape, true))),
                _ => self.stroke_paint.fill(onto, s, left, top, None),
            }
        }
    }

    /// The same for the card's stage to draw within box `b` of the frame: as
    /// `paint` draws it, but for its edges, whose cover is worked out whole
    /// there rather than from four lines a pixel. (What is made for the card
    /// from the first is outlines.rs's.) None where there is nothing to draw.
    pub(crate) fn on_the_card(&self, b: [u32; 4]) -> Option<wavy_gpu::What> {
        let back = self.lies.back(b);
        let filled = self.fill_ink.is_some() && self.lines.is_some();
        let stroked = crate::outlines::stroked(self.mode, filled);
        let [outline, stroke] = [&self.lines, &self.stroke_lines].map(|lines| lines.as_ref().map_or_else(Vec::new, |lines| lines.each().collect()));
        let plots = wavy_gpu::Plots::of(Some(&outline), Some(&stroke), stroked, filled, [0.52; 2])?;
        let place = [1.0, 0.0, -(b[0] as f32), 0.0, 1.0, -(b[1] as f32), 0.0, 0.0, 1.0];
        let fill = self.fill_ink.as_ref().filter(|_| filled).map_or(wavy_gpu::Paint::Colour([0.0; 4]), |ink| crate::outlines::painted(ink, back));
        Some(wavy_gpu::What::Shape { plots: std::sync::Arc::new(plots), place, fill, stroke: crate::outlines::painted(&self.stroke_ink, back), stroked })
    }

    /// One made ready of lines that lie in the frame already, for what was to be
    /// the card's: their inks where they lie.
    pub(crate) fn of_lines(lines: Option<Lines>, stroke_lines: Option<Lines>, inks: &(Option<Ink>, Ink), lies: Lies, mode: i32) -> Prepared {
        let paint = |ink: &Ink| Brush::new(ink, &lies);
        Prepared {
            reach: lines.as_ref().or(stroke_lines.as_ref()).and_then(Lines::reach).or(tiny_skia::Rect::from_xywh(0.0, 0.0, 1.0, 1.0)),
            thin: None,
            filled: inks.0.is_some(),
            stroked: stroke_lines.is_some(),
            fill_paint: inks.0.as_ref().map(paint),
            stroke_paint: paint(&inks.1),
            fill_ink: inks.0.clone(),
            stroke_ink: inks.1.clone(),
            lies,
            lines,
            stroke_lines,
            mode,
            grow: 2.0,
        }
    }

    /// Rows of a frame `w` pixels wide from `top` on, drawn on.
    pub(crate) fn rows(&self, onto: &mut [u32], w: usize, top: usize) {
        if let Some(mut strip) = crate::places::as_pixmap(onto, w) {
            self.paint(&mut strip, 0.0, top as f32);
        }
    }

    /// The box it is drawn in, a few rows at a time; None for a hairline, which
    /// is drawn whole, and where that is not known.
    pub(crate) fn by_rows(&self, w: u32, h: u32) -> Option<[u32; 4]> {
        if self.thin.is_some() { None } else { self.area(w, h) }
    }

    /// Where it may have drawn in a `w` x `h` frame: its outline where it
    /// lands, grown as its rows are.
    fn area(&self, w: u32, h: u32) -> Option<[u32; 4]> {
        let (w, h) = (w as f32, h as f32);
        let grow = self.grow;
        self.reach.map(|b| {
            [
                (b.left() - grow).floor().clamp(0.0, w) as u32,
                (b.top() - grow).floor().clamp(0.0, h) as u32,
                (b.right() + grow).ceil().clamp(0.0, w) as u32,
                (b.bottom() + grow).ceil().clamp(0.0, h) as u32,
            ]
        })
    }

    /// Drawn apart, in a picture of its own box `b` (from `apart`): the same
    /// pixels as drawn in the frame.
    pub(crate) fn draw_apart(&self, b: [u32; 4]) -> Option<Pixmap> {
        let mut own = Pixmap::new(b[2].checked_sub(b[0])?, b[3].checked_sub(b[1])?)?;
        self.paint(&mut own.as_mut(), b[0] as f32, b[1] as f32);
        Some(own)
    }

    /// Where it is drawn in a `w` x `h` frame (empty where it lies outside),
    /// if it may be drawn apart, to the same pixels `draw` gives: not a
    /// hairline, its colours worked out from where each pixel is in the frame,
    /// and small enough that `draw` draws it in one strip (a large one is
    /// sooner done by all the workers together).
    pub(crate) fn apart(&self, w: u32, h: u32) -> Option<[u32; 4]> {
        let may = self.thin.is_none()
            && (self.filled || self.stroked)
            && self.fill_paint.as_ref().is_none_or(Brush::goes_by_the_frame)
            && (!self.stroked || self.stroke_paint.goes_by_the_frame())
            && crate::bands::in_one_strip(crate::bands::rows_in(self.reach, self.grow, h), w, h);
        may.then(|| self.area(w, h)).flatten()
    }
}

/// Lines put into the frame by `place` and held to a 256th of a pixel there; none
/// where there are none, or they come to lie nowhere.
pub(crate) fn placed(lines: &[[f32; 4]], place: &[f64; 9]) -> Option<Lines> {
    Lines::placed(lines, |x, y| {
        let (x, y) = (f64::from(x), f64::from(y));
        let ahead = place[6] * x + place[7] * y + place[8];
        [(place[0] * x + place[1] * y + place[2]) / ahead, (place[3] * x + place[4] * y + place[5]) / ahead]
    })
}

/// What the shape is painted with: its fill, where it has one, and its stroke.
pub(crate) fn inks_of(l: &Layer, frames: &Frames, li: usize, t: f64, filled: bool) -> (Option<Ink>, Ink) {
    let box_of = || bounds(l, frames, li, t).unwrap_or(Rect::NULL);
    let stroke = crate::shapegradient::ink_at(l, frames, li, t, true, box_of()).unwrap_or(Ink::Colour(colour(l.stroke_color, 1.0)));
    (filled.then(|| fill_ink_of(l, frames, li, t)), stroke)
}

/// A shape made ready to be drawn (`Prepared`); none where it has nothing to
/// draw.
pub(crate) fn prepare(l: &Layer, frames: &Frames, li: usize, t: f64, place: &Placed) -> Option<Prepared> {
    let steps = geometry(l, frames, li, t);
    if steps.is_empty() {
        return None;
    }
    let path = built(&steps, 0.0, place).finish()?;
    let transform = place.affine();
    let filled = l.shape_closed && l.shape_fill;
    let closed = l.shape_closed && !trim_active(frames, li, t);
    let width = l.stroke_width;
    let stroked = crate::shapegradient::strokes(l);
    let mode = if closed { l.stroke_mode } else { 2 };
    let box_of = || bounds(l, frames, li, t).unwrap_or(Rect::NULL);
    // Its stroke's colour, or its Gradient Stroke put where the shape lands.
    let lies = Lies::of(place);
    let stroke_ink = crate::shapegradient::ink_at(l, frames, li, t, true, box_of()).unwrap_or(Ink::Colour(colour(l.stroke_color, 1.0)));
    let stroke_paint = Brush::new(&stroke_ink, &lies);
    let cap = if l.shape_stroke_cap == 1 { LineCap::Butt } else { LineCap::Round };
    let dashes = dashes_of(frames, li, t);
    let pen = |w: f64| Stroke { width: w as f32, line_cap: cap, line_join: LineJoin::Miter, miter_limit: 2.0, dash: dashes.clone(), ..Stroke::default() };
    let pen_width = if mode == 2 { width } else { width * 2.0 };
    // Seen in 3D, strokes are made in the layer's space and then put through
    // the projection, point by point, as QPainter's stroker does: narrower
    // where the layer turns away.
    let local = (!place.is_affine())
        .then(|| {
            let identity = Transform::identity();
            built(&steps, 0.0, &Placed { world: &identity, view: tiny_skia::Transform::identity() }).finish()
        })
        .flatten();
    // A stroke a pixel thin or less is drawn as tiny-skia draws a hairline,
    // in one piece (treat_as_hairline). Seen in 3D it is one where it lies no
    // wider there; where that is not the same all along it, or not the same
    // across as down, it is an outline like any other's. (And so is one that
    // is told wider and only looks thin from afar: many of those are drawn in
    // strips for all the moments of a shutter at once, a hairline for each.)
    let taper = crate::taper::Taper::of(frames, li, t);
    let wide = match &local {
        None => Some(1.0),
        Some(path) => crate::perspective::evenly(path, place).filter(|_| dashes.is_none()),
    };
    let thin = wide.filter(|wide| {
        let w = (pen_width * wide.max(1.0)) as f32;
        stroked && taper.is_none() && (transform.sx * w).hypot(transform.ky * w) <= 1.0 && (transform.kx * w).hypot(transform.sy * w) <= 1.0
    });
    let reach = crate::bands::box_through(&path, transform);
    if let Some(wide) = thin {
        let thin = Some((path, transform, wide));
        return Some(Prepared { reach, thin, filled, stroked, lines: None, stroke_lines: None, fill_paint: None, stroke_paint, fill_ink: None, stroke_ink, lies, mode, grow: 2.0 });
    }
    // In its colour -- or its Gradient Fill -- with a Fill or Gradient
    // effect folded into it: its shader put where the shape lands, as the
    // shape's lines are.
    let fill_ink = filled.then(|| fill_ink_of(l, frames, li, t));
    let fill_paint = fill_ink.as_ref().map(|ink| Brush::new(ink, &lies));
    // The outline and its stroke's, where they land, their curves cut into
    // lines (bands.rs): drawn in strips on the workers.
    let res = tiny_skia::PathStroker::compute_resolution_scale(&transform);
    let source = local.as_ref().unwrap_or(&path);
    let res = if local.is_some() { res.max(4.0) } else { res };
    // (Neither filled nor cutting its stroke, its own outline is not drawn.)
    let lines = (filled || mode != 2).then(|| crate::crossings::lines_of(&path, transform)).flatten();
    // Its stroke is made as the Main shows it -- as wide across as down where
    // the layer is stretched (normalizedShapeStrokeMetric).
    let stroke_lines = stroked
        .then(|| {
            let stroke = pen(pen_width);
            let metric = layer_metric(l, frames, li, t);
            let (shaped, rest) = match metric.and_then(|m| Some((source.clone().transform(m)?, m.invert()?))) {
                Some((shaped, back)) => (shaped, transform.pre_concat(back)),
                None => (source.clone(), transform),
            };
            let dashes = [slot::SHAPE_DASH, slot::SHAPE_DASH_GAP, slot::SHAPE_DASH_OFFSET].map(|at| crate::modifiers::drawn(frames, li, at, t));
            let size = match &taper {
                Some(_) => f64::from(transform.sx * transform.sy - transform.kx * transform.ky).abs().sqrt(),
                None => f64::from(res),
            };
            let size = if size.is_finite() && size > 1e-6 || taper.is_none() { size } else { 1.0 };
            // (Wherever it goes it is the same one: rims.rs.)
            let outlined = crate::rims::rim(&shaped, &crate::rims::Pen { stroke: &stroke, width: pen_width, dashes, taper: taper.as_ref(), size }, || match &taper {
                // A taper: the outline drawn here, its width changing along
                // the path, its curves followed to within a pixel or so.
                Some(taper) => crate::taper::stroke(&shaped, pen_width, taper, cap != LineCap::Butt, dashes[0], dashes[1], dashes[2], 0.75 / size),
                None => match &stroke.dash {
                    Some(dash) => opened(&shaped)?.dash(dash, res)?.stroke(&stroke, res),
                    None => shaped.stroke(&stroke, res),
                },
            })?;
            match local.is_some() {
                true => crate::crossings::lines_through(&outlined, place),
                false => crate::crossings::lines_of(&outlined, rest),
            }
        })
        .flatten();
    // How far past its outline it may draw: its stroke (a mitred corner as
    // far again), magnified where the projection brings the layer closer.
    let magnified = local.as_ref().map_or(1.0, |l| {
        let (a, b) = (l.bounds(), path.bounds());
        (b.width() / a.width().max(1.0)).max(b.height() / a.height().max(1.0)).max(1.0)
    });
    let grow = crate::bands::reach_through(transform, (width.max(0.0) * 4.0) as f32 * magnified) + 2.0;
    Some(Prepared { reach, thin: None, filled, stroked, lines, stroke_lines, fill_paint, stroke_paint, fill_ink, stroke_ink, lies, mode, grow })
}

/// What a shape is filled with, in its own space: its colour, or its Gradient
/// Fill; a Fill or Gradient effect folded into it paints over either, as After
/// Effects' effects come after a layer's contents.
fn fill_ink_of(l: &Layer, frames: &Frames, li: usize, t: f64) -> Ink {
    let b = bounds(l, frames, li, t).unwrap_or(Rect::NULL);
    // The stops carry their own alpha: the fill colour is not used.
    let own = crate::surface::folded_effects(l).is_empty().then(|| crate::shapegradient::ink_at(l, frames, li, t, false, b)).flatten();
    own.unwrap_or_else(|| crate::surface::drawing_ink(l, b))
}

/// Dashes: Dash long and Dash Gap apart, slid along by Dash Offset. None where
/// Dash is nothing: a solid stroke.
pub(crate) fn dashes_of(frames: &Frames, li: usize, t: f64) -> Option<tiny_skia::StrokeDash> {
    let v = |at: usize| crate::modifiers::drawn(frames, li, at, t);
    let dash = v(slot::SHAPE_DASH);
    if !(dash > 0.0) {
        return None;
    }
    let gap = v(slot::SHAPE_DASH_GAP).max(0.01);
    tiny_skia::StrokeDash::new(vec![dash.max(0.01) as f32, gap as f32], v(slot::SHAPE_DASH_OFFSET) as f32)
}

/// The path with each closed contour ended at its start instead: Qt cuts
/// dashes without joining the last to the first round the corner.
pub(crate) fn opened(path: &tiny_skia::Path) -> Option<tiny_skia::Path> {
    use tiny_skia::PathSegment;
    let mut out = PathBuilder::new();
    let mut start = tiny_skia::Point::zero();
    let mut last = start;
    for segment in path.segments() {
        match segment {
            PathSegment::MoveTo(p) => {
                out.move_to(p.x, p.y);
                (start, last) = (p, p);
            }
            PathSegment::LineTo(p) => {
                out.line_to(p.x, p.y);
                last = p;
            }
            PathSegment::QuadTo(c, p) => {
                out.quad_to(c.x, c.y, p.x, p.y);
                last = p;
            }
            PathSegment::CubicTo(a, b, p) => {
                out.cubic_to(a.x, a.y, b.x, b.y, p.x, p.y);
                last = p;
            }
            PathSegment::Close => {
                if last != start {
                    out.line_to(start.x, start.y);
                    last = start;
                }
            }
        }
    }
    out.finish()
}

/// normalizedShapeStrokeMetric: where the layer lands stretched or skewed, the
/// stretch alone, its size taken out; none where it only turns, flips and
/// scales evenly.
pub(crate) fn layer_metric(l: &Layer, frames: &Frames, li: usize, t: f64) -> Option<tiny_skia::Transform> {
    // Seen in 3D, the stroke is drawn in the layer's space and projected.
    let placed = crate::main_transform(l).then(&frames.world_transform(li, t + l.start));
    if !placed.is_affine() {
        return None;
    }
    let (o, x, y) = (placed.map(0.0, 0.0), placed.map(1.0, 0.0), placed.map(0.0, 1.0));
    stroke_metric(tiny_skia::Transform::from_row((x.0 - o.0) as f32, (x.1 - o.1) as f32, (y.0 - o.0) as f32, (y.1 - o.1) as f32, 0.0, 0.0))
}

fn stroke_metric(t: tiny_skia::Transform) -> Option<tiny_skia::Transform> {
    let (a, b, c, d) = (f64::from(t.sx), f64::from(t.ky), f64::from(t.kx), f64::from(t.sy));
    let scale = (a * d - c * b).abs().sqrt();
    if !scale.is_finite() || scale < 1e-8 {
        return None;
    }
    let (first, second) = (a * a + b * b, c * c + d * d);
    if (first - second).abs() <= 1e-5 * first.max(second) && (a * c + b * d).abs() <= 1e-5 * first.max(second) {
        return None;
    }
    let part = |v: f64| (v / scale) as f32;
    Some(tiny_skia::Transform::from_row(part(a), part(b), part(c), part(d), 0.0, 0.0))
}

/// The same drawn in one piece, as tiny-skia draws it: for a shape whose
/// stroke is a hairline.
fn draw_whole(onto: &mut Pixmap, l: &Layer, frames: &Frames, li: usize, t: f64, p: &Prepared, (path, transform, wide): &(tiny_skia::Path, tiny_skia::Transform, f64)) -> bool {
    let transform = *transform;
    let filled = l.shape_closed && l.shape_fill;
    let closed = l.shape_closed && !trim_active(frames, li, t);
    let width = l.stroke_width * wide;
    let stroked = crate::shapegradient::strokes(l);
    let mode = if closed { l.stroke_mode } else { 2 };
    // Its inks where they lie before `transform`, which takes them along.
    let lies = match p.lies {
        Lies::Flat(t) if t == transform => Lies::Flat(tiny_skia::Transform::identity()),
        Lies::Flat(t) => Lies::Flat(transform.invert().map_or(t, |before| t.post_concat(before))),
        seen => seen,
    };
    let stroke_paint = Brush::new(&p.stroke_ink, &lies);
    let cap = if l.shape_stroke_cap == 1 { LineCap::Butt } else { LineCap::Round };
    let dashes = dashes_of(frames, li, t);
    let open = dashes.as_ref().and_then(|_| opened(path));
    let line = open.as_ref().unwrap_or(path);
    let pen = |w: f64| Stroke { width: w as f32, line_cap: cap, line_join: LineJoin::Miter, miter_limit: 2.0, dash: dashes.clone(), ..Stroke::default() };
    let (mw, mh) = (onto.width(), onto.height());
    let over = p.area(mw, mh).unwrap_or([0, 0, mw, mh]).map(|v| v as f32);
    let shape_mask = |invert: bool| {
        let mut mask = Mask::new(mw, mh)?;
        mask.fill_path(path, FillRule::Winding, true, transform);
        if invert {
            mask.invert();
        }
        Some(mask)
    };
    let under = stroked && mode == 1 && filled;
    if under {
        stroke_paint.over(over, transform, |paint| onto.stroke_path(line, paint, &pen(width * 2.0), transform, None));
    }
    if filled {
        let paint = Brush::new(&fill_ink_of(l, frames, li, t), &lies);
        paint.over(over, transform, |paint| onto.fill_path(path, paint, FillRule::Winding, transform, None));
    }
    if stroked && !under {
        match mode {
            0 => stroke_paint.over(over, transform, |paint| onto.stroke_path(line, paint, &pen(width * 2.0), transform, shape_mask(false).as_ref())),
            1 => stroke_paint.over(over, transform, |paint| onto.stroke_path(line, paint, &pen(width * 2.0), transform, shape_mask(true).as_ref())),
            _ => stroke_paint.over(over, transform, |paint| onto.stroke_path(line, paint, &pen(width), transform, None)),
        }
    }
    filled || stroked
}

#[cfg(test)]
mod tests {
    use super::*;
    use wavy_core::project::Scene;

    /// A stroke's box as remembered is that of its outline, whatever of it --
    /// its width, its ends, its dashes, the time -- was another before.
    #[test]
    fn a_strokes_box_is_remembered_by_all_it_is_made_of() {
        let mut l = Layer::new();
        l.kind = "shape".into();
        l.shape_kind = "star".into();
        l.duration = 100.0;
        l.p[slot::OUTER_RADIUS].base = 80.0;
        l.p[slot::INNER_RADIUS].base = 30.0;
        let mut seen = std::collections::HashSet::new();
        for (width, cap, mode, dash, slides, stretch) in [
            (9.0, 0, 1, 0.0, false, 1.0),
            (14.0, 0, 1, 0.0, false, 1.0),
            (14.0, 1, 1, 30.0, false, 1.0),
            (14.0, 0, 1, 30.0, true, 1.0),
            (14.0, 0, 2, 30.0, true, 1.0),
            (14.0, 0, 2, 30.0, true, 2.5),
        ] {
            (l.stroke_width, l.shape_stroke_cap, l.stroke_mode) = (width, cap, mode);
            l.p[slot::SHAPE_DASH].base = dash;
            l.p[slot::SHAPE_DASH_GAP].base = 25.0;
            l.p[slot::SCALE_X].base = stretch;
            l.p[slot::SHAPE_DASH_OFFSET].keys.edit(|list| {
                list.clear();
                if slides {
                    wavy_core::keys::set(list, 0.0, 0.0);
                    wavy_core::keys::set(list, 50.0, 400.0);
                }
            });
            let s = Scene { width: 200, height: 200, frames: 100, layers: vec![std::sync::Arc::new(l.clone())], ..Scene::default() };
            let frames = Frames::new(&s);
            for t in [0.0, 13.0, 13.0, 0.0] {
                let identity = Transform::identity();
                let path = built(&geometry(&s.layers[0], &frames, 0, t), 0.0, &Placed { world: &identity, view: tiny_skia::Transform::identity() }).finish().unwrap();
                let made = stroke_outline(&s.layers[0], &frames, 0, t, &path).and_then(|o| o.compute_tight_bounds());
                assert_eq!(stroke_box(&s.layers[0], &frames, 0, t, &path), made);
                seen.insert(format!("{made:?}"));
            }
        }
        assert!(seen.len() >= 6, "they are not all one: {seen:?}");
    }

    /// Only a stroke told a pixel thin or less is a hairline, and only where it lies no
    /// wider: one that looks thin from afar is drawn in strips as any other is (a film of
    /// many such birds took an eighth longer while each was a hairline).
    #[test]
    fn what_only_looks_thin_from_afar_is_no_hairline() {
        for (width, near, hair) in [(0.8, 0.0, true), (0.8, 700.0, true), (0.8, -210.0, false), (3.0, 0.0, false), (3.0, 4000.0, false)] {
            let mut l = Layer::new();
            (l.kind, l.shape_kind) = ("shape".into(), "circle".into());
            (l.duration, l.three_d) = (100.0, true);
            (l.stroke_width, l.stroke_mode, l.stroke_color.alpha) = (width, 2, u16::MAX);
            (l.p[slot::POSITION_Z].base, l.p[slot::ROTATION_Y].base) = (near, 5.0);
            (l.p[slot::SHAPE_WIDTH].base, l.p[slot::SHAPE_HEIGHT].base) = (60.0, 60.0);
            (l.p[slot::POSITION_X].base, l.p[slot::POSITION_Y].base) = (160.0, 100.0);
            let s = Scene { width: 320, height: 200, frames: 100, layers: vec![std::sync::Arc::new(l)], ..Scene::default() };
            let frames = Frames::new(&s);
            let world = frames.world_transform(0, 0.0);
            let place = Placed { world: &world, view: tiny_skia::Transform::identity() };
            let shape = prepare(&s.layers[0], &frames, 0, 0.0, &place).expect("a circle");
            assert!(!place.is_affine());
            assert_eq!((shape.thin.is_some(), shape.stroke_lines.is_none()), (hair, hair), "{width} wide, {near} near");
        }
    }

    /// Offset Path grows or shrinks the outline itself, so the stroke goes
    /// round what it makes.
    #[test]
    fn the_stroke_follows_offset_path() {
        let pixel = |offset: f64, x: u32| {
            let mut l = Layer::new();
            l.kind = "shape".into();
            l.shape_kind = "rect".into();
            l.color = wavy_core::project::Color::rgba8(255, 0, 0, 255);
            l.stroke_color = wavy_core::project::Color::rgba8(0, 255, 0, 255);
            l.stroke_width = 4.0;
            l.stroke_mode = 1;
            l.duration = 10.0;
            l.p[slot::POSITION_X].base = 100.0;
            l.p[slot::POSITION_Y].base = 100.0;
            l.p[slot::SHAPE_WIDTH].base = 100.0;
            l.p[slot::SHAPE_HEIGHT].base = 100.0;
            l.p[slot::SHAPE_OFFSET_PATH].base = offset;
            let s = Scene { width: 200, height: 200, frames: 10, layers: vec![std::sync::Arc::new(l)], ..Scene::default() };
            let c = crate::Renderer::new().render(&s, 0.0, 200, 200).pixel(x, 100).expect("a pixel").demultiply();
            (c.red(), c.green())
        };
        // The rect's left edge is at 50: 20 out, the fill reaches 30 and the
        // stroke 26; 20 in, the fill starts at 70 and the stroke at 66.
        assert_eq!(pixel(20.0, 40), (255, 0));
        assert_eq!(pixel(20.0, 28), (0, 255));
        assert_eq!(pixel(-20.0, 72), (255, 0));
        assert_eq!(pixel(-20.0, 68), (0, 255));
    }

    #[test]
    fn a_rounded_rect_starts_where_qt_starts() {
        let mut steps = Vec::new();
        rounded_rect(&mut steps, 0.0, 0.0, 100.0, 50.0, 10.0);
        let c = contours_of(&steps);
        assert_eq!(c.len(), 1);
        assert_eq!(c[0][0].point, (0.0, 10.0));
        assert_eq!(c[0][1].point, (10.0, 0.0));
        assert_eq!(c[0].len(), 8);
    }

    /// A stroked shape's box reaches as far as its stroke does, no further
    /// (layerOwnBounds unites the stroke's outline).
    #[test]
    fn a_stroke_grows_the_box_by_what_it_covers() {
        let boxed = |mode: i32, width: f64| {
            let mut l = Layer::new();
            l.kind = "shape".into();
            l.shape_kind = "rect".into();
            l.stroke_width = width;
            l.stroke_mode = mode;
            let s = Scene { width: 640, height: 360, fps: 30, frames: 10, layers: vec![std::sync::Arc::new(l)], ..Scene::default() };
            let r = bounds(&s.layers[0], &Frames::new(&s), 0, 0.0).expect("a box");
            (r.w, r.h)
        };
        let bare = boxed(2, 0.0);
        let (centre, outside, inside) = (boxed(2, 20.0), boxed(1, 20.0), boxed(0, 20.0));
        assert!((centre.0 - bare.0 - 20.0).abs() < 0.1 && (centre.1 - bare.1 - 20.0).abs() < 0.1, "{bare:?} {centre:?}");
        assert!((outside.0 - bare.0 - 40.0).abs() < 0.1 && (outside.1 - bare.1 - 40.0).abs() < 0.1, "{bare:?} {outside:?}");
        assert_eq!(inside, bare);
    }

    #[test]
    fn half_a_trim_is_half_the_length() {
        let mut steps = Vec::new();
        rect(&mut steps, 0.0, 0.0, 100.0, 100.0);
        let half = trim(&steps, true, 0.0, 0.5, 0.0);
        // From the top left along the top and down the right side.
        let Some(Step::Cubic(_, _, _, _, x, y)) = half.last().copied() else { panic!("{half:?}") };
        assert!((x - 100.0).abs() < 1e-6 && (y - 100.0).abs() < 1e-6, "{x} {y}");
    }
}

#[cfg(test)]
mod path_keys {
    use super::*;

    fn node(x: f64, y: f64) -> Json {
        let pair = |a: f64, b: f64| Json::Array(vec![Json::Double(a), Json::Double(b)]);
        let mut o = wavy_core::project::Object::new();
        o.insert("p", pair(x, y));
        o.insert("in", pair(0.0, 0.0));
        o.insert("out", pair(0.0, 0.0));
        Json::Object(o)
    }

    fn first_x(points: &[Json]) -> f64 {
        points[0].as_object().and_then(|o| o.get("p")).and_then(Json::as_array).map_or(f64::NAN, |p| p[0].to_double(0.0))
    }

    #[test]
    fn path_keys_blend_the_outlines_they_name() {
        let mut l = Layer::new();
        l.shape_points = vec![node(1.0, 0.0), node(5.0, 0.0)];
        assert_eq!(first_x(&points_at(&l, 3.0)), 1.0);
        let curve = l.add_extra(&Wtf8::from("Shape/path".to_string()), 0.0);
        let outlines = vec![Json::Array(vec![node(0.0, 0.0), node(5.0, 0.0)]), Json::Array(vec![node(10.0, 0.0), node(5.0, 0.0)])];
        l.extra.insert("pathOutlines", Json::Array(outlines));
        if let Some(p) = l.at_mut(curve) {
            p.keys.edit(|list| {
                wavy_core::keys::set(list, 0.0, 0.0);
                wavy_core::keys::set(list, 10.0, 1.0);
            });
        }
        assert_eq!((first_x(&points_at(&l, 0.0)), first_x(&points_at(&l, 5.0)), first_x(&points_at(&l, 20.0))), (0.0, 5.0, 10.0));
        // Set between the keys: a key and an outline of its own there.
        set_points_at(&mut l, 5.0, vec![node(40.0, 0.0), node(5.0, 0.0)]);
        assert_eq!((first_x(&points_at(&l, 0.0)), first_x(&points_at(&l, 5.0)), first_x(&points_at(&l, 10.0))), (0.0, 40.0, 10.0));
        // Set on a key: that key's outline.
        set_points_at(&mut l, 10.0, vec![node(70.0, 0.0), node(5.0, 0.0)]);
        assert_eq!(first_x(&points_at(&l, 10.0)), 70.0);
    }

    #[test]
    fn keying_and_unkeying_a_path_keeps_what_shows() {
        let mut l = Layer::new();
        l.shape_points = vec![node(1.0, 0.0), node(5.0, 0.0)];
        let outlines = |l: &Layer| l.extra.get("pathOutlines").and_then(Json::as_array).map_or(0, <[Json]>::len);
        key_path(&mut l, 0.0);
        key_path(&mut l, 0.0); // a keyed frame is left as it is
        assert_eq!(outlines(&l), 1);
        key_path(&mut l, 10.0);
        set_points_at(&mut l, 10.0, vec![node(21.0, 0.0), node(5.0, 0.0)]);
        assert_eq!((outlines(&l), first_x(&points_at(&l, 5.0))), (2, 11.0));
        unkey_path(&mut l, 5.0);
        assert_eq!((outlines(&l), first_x(&l.shape_points)), (0, 11.0));
        assert_eq!(first_x(&points_at(&l, 10.0)), 11.0);
        // Keyed again, the outlines start afresh.
        key_path(&mut l, 3.0);
        assert_eq!((outlines(&l), first_x(&points_at(&l, 0.0))), (1, 11.0));
    }
}
