//! Layer > Trace Outline (trace_outline.cpp and Editor::traceOutline): the
//! outline of what a layer shows, traced from its coverage at the playhead
//! into a Shape layer that moves as the layer does.
//!
//! The tracing is the Qt program's, number for number: contours between pixel
//! middles where the coverage crosses the threshold, as few points as keep
//! within a tolerance, and a curve through each point that does not turn
//! sharply. Which edge a loop is started at decides which points are kept, and
//! there the Qt program takes what its std::unordered_map gives first, so that
//! order is kept the same here (`EdgeMap`).

use std::collections::HashSet;
use std::sync::Arc;

use wavy_core::project::transform::Transform;
use wavy_core::project::{new_id, slot, Json, Layer, Object, Picture, Scene, Wtf8, PLACING, PROPERTY_COUNT};

use crate::app::State;

// ---- The order std::unordered_map<int, int> keeps ------------------------------------------

/// MSVC's hash table as far as `contours` uses it: one list of the entries in
/// the order they are walked, and for each bucket where its run begins and ends.
struct EdgeMap {
    /// (key, value, previous, next); entry 0 is the list's head.
    nodes: Vec<(i32, i32, usize, usize)>,
    /// (first, last) node of each bucket; 0 while empty.
    buckets: Vec<(usize, usize)>,
    len: usize,
}

/// std::hash<int>: FNV-1a over its four bytes.
fn hash(key: i32) -> u64 {
    key.to_le_bytes().iter().fold(14695981039346656037u64, |h, &b| (h ^ u64::from(b)).wrapping_mul(1099511628211))
}

impl EdgeMap {
    fn new() -> EdgeMap {
        EdgeMap { nodes: vec![(0, 0, 0, 0)], buckets: vec![(0, 0); 8], len: 0 }
    }

    fn bucket(&self, key: i32) -> usize {
        (hash(key) & (self.buckets.len() as u64 - 1)) as usize
    }

    fn reserve(&mut self, count: usize) {
        if count > self.buckets.len() {
            self.rehash(count);
        }
    }

    fn unlink(&mut self, n: usize) {
        let (_, _, prev, next) = self.nodes[n];
        self.nodes[prev].3 = next;
        self.nodes[next].2 = prev;
    }

    fn link_before(&mut self, n: usize, before: usize) {
        let after = self.nodes[before].2;
        self.nodes[n].2 = after;
        self.nodes[n].3 = before;
        self.nodes[after].3 = n;
        self.nodes[before].2 = n;
    }

    /// _Forced_rehash: the walk goes on in place; an entry whose bucket has
    /// begun moves to the front of that bucket's run.
    fn rehash(&mut self, buckets: usize) {
        self.buckets = vec![(0, 0); buckets.next_power_of_two()];
        let mut at = self.nodes[0].3;
        while at != 0 {
            let next = self.nodes[at].3;
            let b = self.bucket(self.nodes[at].0);
            if self.buckets[b].0 == 0 {
                self.buckets[b] = (at, at);
            } else {
                let lo = self.buckets[b].0;
                self.unlink(at);
                self.link_before(at, lo);
                self.buckets[b].0 = at;
            }
            at = next;
        }
    }

    fn find(&self, key: i32) -> usize {
        let (lo, hi) = self.buckets[self.bucket(key)];
        let mut at = hi;
        while at != 0 {
            if self.nodes[at].0 == key {
                return at;
            }
            if at == lo {
                break;
            }
            at = self.nodes[at].2;
        }
        0
    }

    fn set(&mut self, key: i32, value: i32) {
        let found = self.find(key);
        if found != 0 {
            self.nodes[found].1 = value;
            return;
        }
        // Grown when one more would pass one entry a bucket.
        if self.len + 1 > self.buckets.len() {
            let old = self.buckets.len();
            let wanted = (self.len + 1).max(8);
            let grown = if old >= wanted { old } else if old < 512 && old * 8 >= wanted { old * 8 } else { wanted };
            self.rehash(grown);
        }
        let b = self.bucket(key);
        let (lo, _) = self.buckets[b];
        let n = self.nodes.len();
        self.nodes.push((key, value, 0, 0));
        // An empty bucket's entry goes to the end of the list; else to the
        // front of the bucket's run.
        self.link_before(n, lo);
        if lo == 0 {
            self.buckets[b] = (n, n);
        } else {
            self.buckets[b].0 = n;
        }
        self.len += 1;
    }

    fn first(&self) -> Option<i32> {
        let n = self.nodes[0].3;
        (n != 0).then(|| self.nodes[n].0)
    }

    /// The value of `key`, taken out.
    fn take(&mut self, key: i32) -> Option<i32> {
        let n = self.find(key);
        if n == 0 {
            return None;
        }
        let b = self.bucket(key);
        let (lo, hi) = self.buckets[b];
        if hi == n {
            self.buckets[b] = if lo == n { (0, 0) } else { (lo, self.nodes[n].2) };
        } else if lo == n {
            self.buckets[b].0 = self.nodes[n].3;
        }
        self.unlink(n);
        self.len -= 1;
        Some(self.nodes[n].1)
    }
}

// ---- The tracing ----------------------------------------------------------------------------

type Point = (f64, f64);

/// The closed contours of where `alpha` is at or above `threshold`, in the
/// picture's pixels, each with what it holds on its right as it runs.
pub fn contours(alpha: &[u8], width: usize, height: usize, stride: usize, threshold: i32) -> Vec<Vec<Point>> {
    let mut loops = Vec::new();
    if width == 0 || height == 0 {
        return loops;
    }
    // A sample at every pixel's middle, with a ring of nothing round them all.
    let (gw, gh) = (width as i32 + 2, height as i32 + 2);
    let sample = |i: i32, j: i32| -> i32 {
        let (x, y) = (i - 1, j - 1);
        if x < 0 || y < 0 || x >= width as i32 || y >= height as i32 {
            0
        } else {
            i32::from(alpha[y as usize * stride + x as usize])
        }
    };
    let across = |i: i32, j: i32| 2 * (j * gw + i);
    let down = |i: i32, j: i32| 2 * (j * gw + i) + 1;
    let crossing = |edge: i32| -> Point {
        let cell = edge / 2;
        let (i, j) = (cell % gw, cell / gw);
        let is_across = edge & 1 == 0;
        let a = sample(i, j);
        let b = if is_across { sample(i + 1, j) } else { sample(i, j + 1) };
        let t = if a == b { 0.5 } else { ((f64::from(threshold) - 0.5 - f64::from(a)) / f64::from(b - a)).clamp(0.0, 1.0) };
        if is_across {
            (f64::from(i) + t - 0.5, f64::from(j) - 0.5)
        } else {
            (f64::from(i) - 0.5, f64::from(j) + t - 0.5)
        }
    };
    // Each piece of contour runs from one edge to another with what is inside
    // on its right; every crossed edge starts one piece and ends one.
    let mut next = EdgeMap::new();
    next.reserve(4 * (width + height));
    for j in 0..gh - 1 {
        for i in 0..gw - 1 {
            let (tl, tr, br, bl) = (sample(i, j), sample(i + 1, j), sample(i + 1, j + 1), sample(i, j + 1));
            let kind = if tl >= threshold { 8 } else { 0 } | if tr >= threshold { 4 } else { 0 } | if br >= threshold { 2 } else { 0 } | i32::from(bl >= threshold);
            if kind == 0 || kind == 15 {
                continue;
            }
            let (t, b, l, r) = (across(i, j), across(i, j + 1), down(i, j), down(i + 1, j));
            let middle = tl + tr + br + bl >= 4 * threshold;
            match kind {
                1 => next.set(l, b),
                2 => next.set(b, r),
                3 => next.set(l, r),
                4 => next.set(r, t),
                5 => {
                    if middle {
                        next.set(l, t);
                        next.set(r, b);
                    } else {
                        next.set(r, t);
                        next.set(l, b);
                    }
                }
                6 => next.set(b, t),
                7 => next.set(l, t),
                8 => next.set(t, l),
                9 => next.set(t, b),
                10 => {
                    if middle {
                        next.set(t, r);
                        next.set(b, l);
                    } else {
                        next.set(t, l);
                        next.set(b, r);
                    }
                }
                11 => next.set(t, r),
                12 => next.set(r, l),
                13 => next.set(r, b),
                14 => next.set(b, l),
                _ => {}
            }
        }
    }
    // Followed round, each piece into the next, until each loop closes.
    while let Some(start) = next.first() {
        let mut outline = Vec::new();
        let mut edge = start;
        let most = next.len;
        for _ in 0..=most {
            let Some(to) = next.take(edge) else { break };
            outline.push(crossing(edge));
            edge = to;
            if edge == start {
                break;
            }
        }
        if outline.len() >= 3 {
            loops.push(outline);
        }
    }
    loops
}

pub fn signed_area(polygon: &[Point]) -> f64 {
    let n = polygon.len();
    let mut twice = 0.0;
    for i in 0..n {
        let (a, b) = (polygon[i], polygon[(i + 1) % n]);
        twice += a.0 * b.1 - b.0 * a.1;
    }
    twice / 2.0
}

fn distance(a: Point, b: Point) -> f64 {
    (b.0 - a.0).hypot(b.1 - a.1)
}

fn distance_to_segment(p: Point, a: Point, b: Point) -> f64 {
    let ab = (b.0 - a.0, b.1 - a.1);
    let length = ab.0 * ab.0 + ab.1 * ab.1;
    if length <= 1e-18 {
        return distance(p, a);
    }
    let t = (((p.0 - a.0) * ab.0 + (p.1 - a.1) * ab.1) / length).clamp(0.0, 1.0);
    distance(p, (a.0 + ab.0 * t, a.1 + ab.1 * t))
}

/// A closed polygon with fewer points, none of the traced line further than
/// `tolerance` from what is kept.
pub fn simplified(outline: &[Point], tolerance: f64) -> Vec<Point> {
    let n = outline.len();
    if n < 4 {
        return outline.to_vec();
    }
    let (mut far, mut farthest) = (0, -1.0);
    for i in 1..n {
        let d = distance(outline[0], outline[i]);
        if d > farthest {
            farthest = d;
            far = i;
        }
    }
    let mut keep = vec![false; n];
    keep[0] = true;
    keep[far] = true;
    let mut runs = vec![(0, far), (far, n)];
    while let Some((from, to)) = runs.pop() {
        if to - from < 2 {
            continue;
        }
        let (a, b) = (outline[from % n], outline[to % n]);
        let (mut worst, mut worst_distance) = (None, tolerance);
        for i in from + 1..to {
            let d = distance_to_segment(outline[i % n], a, b);
            if d > worst_distance {
                worst_distance = d;
                worst = Some(i);
            }
        }
        let Some(worst) = worst else { continue };
        keep[worst % n] = true;
        runs.push((from, worst));
        runs.push((worst, to));
    }
    (0..n).filter(|&i| keep[i]).map(|i| outline[i]).collect()
}

/// A piece of a path as QPainterPath holds it.
#[derive(Clone, Copy)]
pub enum Piece {
    Line(Point),
    Cubic(Point, Point, Point),
}

/// A closed contour: where it starts and its pieces, back to the start.
pub struct Contour {
    pub start: Point,
    pub pieces: Vec<Piece>,
}

/// Closed polygons as curves: a corner where a point turns by more than
/// `corner_angle` degrees, a smooth curve through every other point.
pub fn smooth_path(loops: &[Vec<Point>], corner_angle: f64) -> Vec<Contour> {
    let limit = corner_angle.clamp(0.0, 180.0) * (std::f64::consts::PI / 180.0);
    let mut path = Vec::new();
    for outline in loops {
        let n = outline.len();
        if n < 3 {
            continue;
        }
        let mut handle_in = vec![(0.0, 0.0); n];
        let mut handle_out = vec![(0.0, 0.0); n];
        for i in 0..n {
            let (before, at, after) = (outline[(i + n - 1) % n], outline[i], outline[(i + 1) % n]);
            let a = (at.0 - before.0, at.1 - before.1);
            let b = (after.0 - at.0, after.1 - at.1);
            let (la, lb) = (a.0.hypot(a.1), b.0.hypot(b.1));
            if la < 1e-9 || lb < 1e-9 {
                continue;
            }
            let turn = ((a.0 * b.0 + a.1 * b.1) / (la * lb)).clamp(-1.0, 1.0).acos();
            if turn > limit {
                continue;
            }
            let mut tangent = (after.0 - before.0, after.1 - before.1);
            let lt = tangent.0.hypot(tangent.1);
            if lt < 1e-9 {
                continue;
            }
            tangent = (tangent.0 / lt, tangent.1 / lt);
            handle_in[i] = (-tangent.0 * (la / 3.0), -tangent.1 * (la / 3.0));
            handle_out[i] = (tangent.0 * (lb / 3.0), tangent.1 * (lb / 3.0));
        }
        let mut pieces = Vec::with_capacity(n);
        for i in 1..=n {
            let (from, to) = (i - 1, i % n);
            if handle_out[from] == (0.0, 0.0) && handle_in[to] == (0.0, 0.0) {
                pieces.push(Piece::Line(outline[to]));
            } else {
                let c1 = (outline[from].0 + handle_out[from].0, outline[from].1 + handle_out[from].1);
                let c2 = (outline[to].0 + handle_in[to].0, outline[to].1 + handle_in[to].1);
                pieces.push(Piece::Cubic(c1, c2, outline[to]));
            }
        }
        path.push(Contour { start: outline[0], pieces });
    }
    path
}

/// A picture's alpha traced: contours, specks left out, simplified and
/// smoothed, in the picture's pixels.
pub fn trace_alpha(alpha: &[u8], width: usize, height: usize) -> Vec<Contour> {
    trace_alpha_smallest(alpha, width, height, 6.0)
}

/// The same with the smallest area (square pixels) a shape may have.
pub fn trace_alpha_smallest(alpha: &[u8], width: usize, height: usize, smallest_area: f64) -> Vec<Contour> {
    let (threshold, tolerance, corner_angle) = (128, 0.6f64, 40.0);
    let mut kept = Vec::new();
    for outline in contours(alpha, width, height, width, threshold) {
        if signed_area(&outline).abs() < smallest_area {
            continue;
        }
        let fewer = simplified(&outline, tolerance.max(0.01));
        if fewer.len() >= 3 {
            kept.push(fewer);
        }
    }
    smooth_path(&kept, corner_angle)
}

/// shapePointsFromPath, of the contours carried by `map`.
pub(crate) fn shape_points(path: &[Contour], map: impl Fn(Point) -> Point) -> Vec<Json> {
    let pair = |(x, y): Point| Json::Array(vec![Json::Double(x), Json::Double(y)]);
    let mut points = Vec::new();
    for contour in path {
        // (point, handle in, handle out)
        let mut nodes = vec![(map(contour.start), (0.0, 0.0), (0.0, 0.0))];
        for piece in &contour.pieces {
            match *piece {
                Piece::Line(to) => nodes.push((map(to), (0.0, 0.0), (0.0, 0.0))),
                Piece::Cubic(c1, c2, to) => {
                    let (c1, c2, to) = (map(c1), map(c2), map(to));
                    if let Some(last) = nodes.last_mut() {
                        last.2 = (c1.0 - last.0 .0, c1.1 - last.0 .1);
                    }
                    nodes.push((to, (c2.0 - to.0, c2.1 - to.1), (0.0, 0.0)));
                }
            }
        }
        if nodes.len() < 2 {
            continue;
        }
        let (first, last) = (nodes[0], nodes[nodes.len() - 1]);
        if distance(first.0, last.0) < 1e-9 {
            nodes[0].1 = last.1;
            nodes.pop();
        }
        let again = !points.is_empty();
        for (n, node) in nodes.iter().enumerate() {
            let mut o = Object::new();
            o.insert("p", pair(node.0));
            o.insert("in", pair(node.1));
            o.insert("out", pair(node.2));
            if again && n == 0 {
                o.insert("break", Json::Bool(true));
            }
            points.push(Json::Object(o));
        }
    }
    points
}

// ---- The command -----------------------------------------------------------------------------

fn nine(t: &Transform) -> [f64; 9] {
    [t.m11(), t.m12(), t.m13(), t.m21(), t.m22(), t.m23(), t.dx(), t.dy(), t.m33()]
}

/// The shape layer made of a traced layer: placed, timed and moved as it is,
/// and nothing of what it drew.
pub(crate) fn outline_layer(source: &Layer) -> Layer {
    let mut shape = source.clone();
    shape.id = new_id();
    shape.kind = Wtf8::from("shape");
    shape.shape_kind = Wtf8::from("path");
    shape.name = Wtf8::from(format!("{} Outline", source.name));
    shape.named_by_hand = true;
    shape.shape_closed = true;
    shape.shape_fill = false;
    shape.stroke_width = 4.0;
    shape.stroke_color = wavy_core::project::Color::rgba8(45, 140, 255, 255);
    shape.stroke_mode = 2;
    shape.visible = true;
    shape.isolated = false;
    shape.locked = false;
    for switch in ["tucked", "reference"] {
        shape.extra.remove(switch);
    }
    shape.blend_mode = Wtf8::from("normal");
    shape.picture = Picture::None;
    shape.path = Wtf8::new();
    shape.pending_video_duration = false;
    shape.time_remap = false;
    shape.frame_blend = 0;
    shape.masks.clear();
    shape.track_matte_id = Wtf8::new();
    shape.track_matte_inverted = false;
    shape.applied_effects = Object::new();
    shape.hidden_effects = Object::new();
    shape.surface_effects = Object::new();
    shape.effect_order.clear();
    shape.character_animation = Object::new();
    shape.text_strokes.clear();
    shape.text_stroke_only = false;
    shape.blur = 0.0;
    shape.glow = 0.0;
    shape.shadow = 0.0;
    shape.repeater_enabled = false;
    shape.particles = Object::new();
    shape.particles_on = false;
    shape.tracks.clear();
    let plain = Layer::default();
    for i in (slot::SHAPE_WIDTH..PROPERTY_COUNT).filter(|i| !PLACING.contains(i)) {
        shape.p[i] = plain.p[i].clone();
    }
    // Its own transforms' curves kept; those of what it no longer has, not.
    for id in shape.extra_curve_ids.clone() {
        if !id.as_bytes().starts_with(b"Xform/") {
            shape.remove_extra(&id);
        }
    }
    shape
}

/// Editor::traceOutline.
pub fn trace_outline(s: &mut State) -> bool {
    let sources: Vec<usize> = s
        .targets()
        .into_iter()
        .filter(|&i| {
            let l = &s.scene.layers[i];
            !["camera", "light", "audio", "empty"].iter().any(|&k| l.kind == k) && !l.is_structure()
        })
        .collect();
    if sources.is_empty() {
        s.status = "Select a layer that shows something to trace its outline.".into();
        return false;
    }
    let scene = s.scene.clone();
    let frame = scene.frame;
    let (main_w, main_h) = (f64::from(scene.width.max(1)), f64::from(scene.height.max(1)));
    let mut traced: Vec<(usize, Vec<Contour>, Transform)> = Vec::new();
    let mut flat = 0;
    for &index in &sources {
        let source = &scene.layers[index];
        if source.three_d {
            flat += 1;
            continue;
        }
        // Drawn alone at the playhead, its effects left out: the layer -- with
        // what it holds, for a group -- inside the groups that hold it.
        let mut drawn: HashSet<Wtf8> = [source.id.clone()].into();
        if source.kind == "group" {
            let mut grew = true;
            while grew {
                grew = false;
                for l in &scene.layers {
                    if !drawn.contains(&l.id) && !l.group_id.is_empty() && drawn.contains(&l.group_id) {
                        drawn.insert(l.id.clone());
                        grew = true;
                    }
                }
            }
        }
        let mut holders: HashSet<Wtf8> = HashSet::new();
        let mut up = source.group_id.clone();
        while !up.is_empty() && !holders.contains(&up) {
            holders.insert(up.clone());
            up = scene.layers.iter().find(|l| l.id == up).map_or_else(Wtf8::new, |h| h.group_id.clone());
        }
        let mut alone: Scene = scene.clone();
        alone.motion_blur = false;
        for layer in alone.layers.iter_mut() {
            let l = Arc::make_mut(layer);
            l.isolated = false;
            if l.kind == "camera" || l.kind == "light" || l.kind == "audio" {
                continue;
            }
            if l.id == source.id {
                l.visible = true;
                l.applied_effects = Object::new();
            } else if holders.contains(&l.id) {
                l.visible = true;
            } else if !drawn.contains(&l.id) {
                l.visible = false;
                l.track_matte_id = Wtf8::new();
            }
        }
        // Drawn finely where it lies: at least a pixel a pixel of the Main, up
        // to four, its longer side near 2048.
        let renderer = s.renderer_ready();
        let bounds = renderer.own_bounds(&alone, index, frame);
        let world = wavy_core::project::frame::Frames::new(&alone).world_transform(index, frame);
        let corners = [(bounds.x, bounds.y), (bounds.right(), bounds.y), (bounds.right(), bounds.bottom()), (bounds.x, bounds.bottom())].map(|c| world.map(c.0, c.1));
        let left = (corners.iter().fold(f64::MAX, |a, c| a.min(c.0)) - 2.0).max(0.0);
        let top = (corners.iter().fold(f64::MAX, |a, c| a.min(c.1)) - 2.0).max(0.0);
        let right = (corners.iter().fold(f64::MIN, |a, c| a.max(c.0)) + 2.0).min(main_w);
        let bottom = (corners.iter().fold(f64::MIN, |a, c| a.max(c.1)) + 2.0).min(main_h);
        if !(right > left && bottom > top) {
            continue;
        }
        let k = (2048.0 / (right - left).max(bottom - top)).clamp(1.0, 4.0);
        let size = ((main_w * k).ceil() as u32, (main_h * k).ceil() as u32);
        let x0 = ((left * k).floor() as i64).max(0);
        let y0 = ((top * k).floor() as i64).max(0);
        let x1 = ((left * k + (right - left) * k).ceil() as i64).min(i64::from(size.0));
        let y1 = ((top * k + (bottom - top) * k).ceil() as i64).min(i64::from(size.1));
        if x1 <= x0 || y1 <= y0 {
            continue;
        }
        let picture = renderer.render(&alone, frame, size.0, size.1);
        let (w, h) = ((x1 - x0) as usize, (y1 - y0) as usize);
        let mut alpha = Vec::with_capacity(w * h);
        let data = picture.data();
        for y in y0..y1 {
            let row = y as usize * size.0 as usize;
            alpha.extend((x0..x1).map(|x| data[(row + x as usize) * 4 + 3]));
        }
        let outline = trace_alpha(&alpha, w, h);
        if outline.is_empty() {
            continue;
        }
        traced.push((index, outline, Transform::affine(1.0 / k, 0.0, 0.0, 1.0 / k, x0 as f64 / k, y0 as f64 / k)));
    }
    if traced.is_empty() {
        s.status = if flat == sources.len() {
            "Trace Outline works on 2D layers: a 3D layer is seen through the camera.".into()
        } else {
            "Nothing of the selected layer shows inside the Main at this frame.".into()
        };
        return false;
    }
    // From the bottom up, so each insertion leaves the places still to come alone.
    traced.sort_by(|a, b| b.0.cmp(&a.0));
    let mut out = s.scene.clone();
    let mut made: Vec<Wtf8> = Vec::new();
    for (index, outline, to_main) in &traced {
        let shape = outline_layer(&out.layers[*index]);
        made.push(shape.id.clone());
        out.layers.insert(*index, Arc::new(shape));
        // Into the shape's own coordinates, through the transform it is drawn
        // with -- worked out again should its points have moved it.
        for _pass in 0..3 {
            let world = wavy_core::project::frame::Frames::new(&out).world_transform(*index, frame);
            let Some(back) = world.inverted() else { break };
            let points = shape_points(outline, |p| {
                let main = to_main.map(p.0, p.1);
                back.map(main.0, main.1)
            });
            Arc::make_mut(&mut out.layers[*index]).shape_points = points;
            if nine(&wavy_core::project::frame::Frames::new(&out).world_transform(*index, frame)) == nine(&world) {
                break;
            }
        }
    }
    s.history.checkpoint(&s.scene);
    s.scene = out;
    s.mark();
    s.picked.clear();
    s.chosen = None;
    for i in 0..s.scene.layers.len() {
        if made.contains(&s.scene.layers[i].id) {
            s.picked.insert(i);
            s.chosen = Some(i);
            s.scene.selected = i as i32;
        }
    }
    s.keys.clear();
    s.status = format!("Traced the outline of {} layer{} at frame {}: a Shape Layer above each, stroked; Trim Paths draws it on.", made.len(), if made.len() == 1 { "" } else { "s" }, frame as i64);
    if flat > 0 {
        s.status.push_str(" 3D layers were left out.");
    }
    true
}

#[cfg(test)]
mod tests {
    //! The Qt program's own check of Trace Outline (main.cpp): a ring moved,
    //! scaled and turned, traced round its outside and its hole.
    use super::*;

    /// What MSVC 14.44's own std::unordered_map<int, int> walks after the same
    /// reserve, insertions and erasures (a probe program compiled with it):
    /// how many are left, the first 24 keys and a hash of all of them.
    #[test]
    fn the_hash_walk_matches_msvc() {
        let run = |reserve: usize, count: i32, seed: u32| {
            let mut map = EdgeMap::new();
            map.reserve(reserve);
            let mut s = seed;
            let mut next = || {
                s = s.wrapping_mul(1664525).wrapping_add(1013904223);
                ((s >> 8) % 5000) as i32
            };
            for i in 0..count {
                let k = next();
                map.set(k, i);
            }
            for _ in 0..count / 3 {
                let k = next();
                map.take(k);
            }
            let (mut h, mut walked) = (1469598103934665603u64, Vec::new());
            while let Some(k) = map.first() {
                h = (h ^ k as u64).wrapping_mul(1099511628211);
                walked.push(k);
                map.take(k);
            }
            (walked.len(), walked.into_iter().take(24).collect::<Vec<_>>(), h)
        };
        let small = run(16, 12, 1);
        assert_eq!((small.0, small.2), (12, 16168303284512193427));
        assert_eq!(small.1, [2065, 333, 978, 4777, 1295, 2981, 4489, 4768, 3365, 1710, 1872, 1323]);
        let grown = run(4, 40, 7);
        assert_eq!((grown.0, grown.2), (40, 14420493442361444870));
        assert_eq!(grown.1, [912, 976, 960, 2807, 1077, 904, 2168, 873, 577, 2665, 1325, 1595, 4004, 2723, 837, 2909, 1219, 819, 2898, 2148, 3351, 3080, 915, 4174]);
        for (reserve, count, seed, left, hash) in [(100, 90, 3, 89, 17433183732667090444u64), (64, 900, 11, 784, 7201627911549982876), (8, 4000, 5, 2118, 6483201858461194468)] {
            let r = run(reserve, count, seed);
            assert_eq!((r.0, r.2), (left, hash), "{reserve} {count} {seed}");
        }
    }

    #[test]
    fn a_ring_traced_round_outside_and_hole() {
        let mut rgba = vec![0u8; 120 * 120 * 4];
        for y in 0..120 {
            for x in 0..120 {
                let mut inside = 0;
                for sy in 0..8 {
                    for sx in 0..8 {
                        let d = (f64::from(x) + (f64::from(sx) + 0.5) / 8.0 - 60.0).hypot(f64::from(y) + (f64::from(sy) + 0.5) / 8.0 - 60.0);
                        if d <= 50.0 && d >= 20.0 {
                            inside += 1;
                        }
                    }
                }
                let a = (inside * 255 / 64) as u8;
                let at = (y * 120 + x) as usize * 4;
                rgba[at..at + 4].copy_from_slice(&[255, 255, 255, a]);
            }
        }
        let mut l = Layer::default();
        l.id = Wtf8::from("trace-probe");
        l.name = Wtf8::from("Ring");
        l.kind = Wtf8::from("image");
        l.picture = Picture::Data(crate::import::png_data_url(&rgba, 120, 120).expect("a picture"));
        l.duration = 120.0;
        l.p[0].base = 170.0;
        l.p[1].base = 95.0;
        l.p[2].base = 1.1;
        l.p[3].base = 1.1;
        l.p[4].base = 30.0;
        let mut s = State::for_tests();
        s.scene.width = 320;
        s.scene.height = 180;
        s.scene.frames = 120;
        s.scene.frame = 0.0;
        s.scene.layers = vec![Arc::new(l)];
        s.chosen = Some(0);
        s.picked.insert(0);
        assert!(trace_outline(&mut s), "{}", s.status);
        let shape = &s.scene.layers[0];
        assert_eq!(s.scene.layers.len(), 2);
        assert_eq!((shape.kind.to_string(), shape.name.to_string()), ("shape".to_string(), "Ring Outline".to_string()));
        assert!(!shape.shape_fill && shape.stroke_width > 0.0 && s.scene.layers[1].id == "trace-probe" && s.scene.layers[1].visible);
        // Each loop's nodes, carried to the Main: 55 px from the middle round
        // the outside, 22 round the hole.
        let world = wavy_core::project::frame::Frames::new(&s.scene).world_transform(0, 0.0);
        let mut loops: Vec<Vec<f64>> = Vec::new();
        for point in &shape.shape_points {
            let node = point.as_object().expect("a node");
            let pair = node.get("p").and_then(Json::as_array).expect("a point");
            let at = world.map(pair[0].to_double(0.0), pair[1].to_double(0.0));
            if loops.is_empty() || node.get("break").is_some() {
                loops.push(Vec::new());
            }
            loops.last_mut().expect("a loop").push((at.0 - 170.0).hypot(at.1 - 95.0));
        }
        assert_eq!(loops.len(), 2);
        let off = |loop_: &Vec<f64>, r: f64| loop_.iter().map(|d| (d - r).abs()).fold(0.0, f64::max);
        let (mut outer, mut inner) = (loops[0].clone(), loops[1].clone());
        if outer[0] < inner[0] {
            std::mem::swap(&mut outer, &mut inner);
        }
        assert!(off(&outer, 55.0) < 1.0 && off(&inner, 22.0) < 1.0, "{} {}", off(&outer, 55.0), off(&inner, 22.0));
        s.undo();
        assert!(s.scene.layers.len() == 1 && s.scene.layers[0].id == "trace-probe");
        // A 3D layer is left alone.
        Arc::make_mut(&mut s.scene.layers[0]).three_d = true;
        s.chosen = Some(0);
        s.picked.insert(0);
        assert!(!trace_outline(&mut s) && s.scene.layers.len() == 1);
    }
}
