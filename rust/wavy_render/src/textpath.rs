//! Text Along Path (engine.cpp's textAlongPathOn, TextAlongPath,
//! textAlongPathAt, textAlongPathMask and textAlongPathReach, and
//! character_animation.h's standAlongPath): the text's lines bent onto a ring
//! or onto one of the layer's masks, every letter standing where its place
//! along the line falls and turned the way the path runs there. The effect in
//! the Motion pack only holds its settings; this is what does it.

use std::collections::HashMap;
use std::f64::consts::PI;

use wavy_core::project::frame::Frames;
use wavy_core::project::transform::Transform;
use wavy_core::project::{Json, Layer, Wtf8, PROPERTY_COUNT};

use crate::packs::{self, Packs};
use crate::shapes::{from_points, Step};
use crate::text::{Glyph, Pose};

pub const ID: &str = "Text Along Path";

/// The effect on the layer and not hidden (textAlongPathOn, but for the pack
/// being there).
pub fn applied(l: &Layer) -> bool {
    l.kind == "text" && l.applied_effects.bool_or(ID, false) && !l.hidden_effects.bool_or(ID, false)
}

/// The effect's values at layer frame `t`, where it is on.
fn values(packs: &Packs, l: &Layer, frames: &Frames, li: usize, t: f64) -> Option<Vec<f32>> {
    if !applied(l) {
        return None;
    }
    let v = packs::values(l, packs.effect(ID)?, frames, li, t);
    (v.len() >= 8).then_some(v)
}

fn whole(v: f32) -> i64 {
    f64::from(v).round() as i64
}

/// textAlongPathMask: the mask the letters stand on -- a guide, not a cut
/// (cuttingMasks). Read from the settings: neither the choice of path nor the
/// mask's number is keyed.
pub fn stood_mask(l: &Layer) -> Option<usize> {
    if l.masks.is_empty() || !applied(l) {
        return None;
    }
    let settings = crate::surface::kept(l, ID)?;
    if crate::surface::int_of(settings.get("shape"), 0) != 1 {
        return None;
    }
    let index = crate::surface::int_of(settings.get("mask"), -1);
    (index >= 0 && (index as usize) < l.masks.len()).then_some(index as usize)
}

/// The path at one moment, in the coordinates of the text's document.
pub struct AlongPath {
    circle: bool,
    centre: (f64, f64),
    radius: f64,
    /// A mask's, flattened, from its first point, and the distance along it
    /// to each.
    points: Vec<(f64, f64)>,
    run: Vec<f64>,
    closed: bool,
    /// Along the path, a share of its length.
    shift: f64,
    /// Off it, towards the letters' tops.
    lift: f64,
    reverse: bool,
    upright: bool,
    spread: bool,
}

impl AlongPath {
    pub fn length(&self) -> f64 {
        if self.circle {
            2.0 * PI * self.radius
        } else {
            self.run.last().copied().unwrap_or(0.0)
        }
    }

    /// How far letters standing on it go as it becomes `to`: along it, off it,
    /// and as the path itself goes from under them.
    pub fn travel(&self, to: &AlongPath) -> f64 {
        let (was, is) = (self.length(), to.length());
        let under = (0..=16).map(|k| {
            let share = f64::from(k) / 16.0 + self.shift;
            let ((a, _), (b, _)) = (self.at(share * was), to.at(share * is));
            (b.0 - a.0).hypot(b.1 - a.1)
        });
        (to.shift * is - self.shift * was).abs().min(was.max(is)) + under.fold(0.0, f64::max) + (to.lift - self.lift).abs()
    }

    /// Where `s` along it lands and the way it runs there (a unit vector).
    /// Past an open path's ends the line goes on straight; a closed one comes
    /// round again.
    pub fn at(&self, s: f64) -> ((f64, f64), (f64, f64)) {
        if self.circle {
            // From the bottom, clockwise as the frame shows it; reversed, from
            // the top the other way round.
            let r = 1e-6f64.max(self.radius);
            let angle = if self.reverse { 1.5 * PI - s / r } else { 0.5 * PI + s / r };
            let point = (self.centre.0 + angle.cos() * r, self.centre.1 + angle.sin() * r);
            let direction = if self.reverse { (angle.sin(), -angle.cos()) } else { (-angle.sin(), angle.cos()) };
            return (point, direction);
        }
        let total = self.length();
        if self.points.len() < 2 || !(total > 0.0) {
            return (self.points.first().copied().unwrap_or((0.0, 0.0)), (1.0, 0.0));
        }
        let on_line = |d: f64| {
            let d = d.clamp(0.0, total);
            let k = self.run.partition_point(|&x| x <= d).clamp(1, self.run.len() - 1);
            let span = self.run[k] - self.run[k - 1];
            let u = if span > 0.0 { (d - self.run[k - 1]) / span } else { 0.0 };
            let (a, b) = (self.points[k - 1], self.points[k]);
            (a.0 + (b.0 - a.0) * u, a.1 + (b.1 - a.1) * u)
        };
        let unit = |v: (f64, f64)| {
            let n = v.0.hypot(v.1);
            if n > 1e-12 {
                (v.0 / n, v.1 / n)
            } else {
                (1.0, 0.0)
            }
        };
        let across = |a: (f64, f64), b: (f64, f64)| unit((a.0 - b.0, a.1 - b.1));
        let wrap = |d: f64| {
            let d = d % total;
            if d < 0.0 {
                d + total
            } else {
                d
            }
        };
        // The way it runs, across a little of it either side: a letter turns
        // smoothly where the flattened curve bends from one piece to the next.
        let h = (total * 1e-3).clamp(0.05, 2.0);
        if self.closed {
            let s = wrap(s);
            return (on_line(s), across(on_line(wrap(s + h)), on_line(wrap(s - h))));
        }
        if s < 0.0 || s > total {
            // Past an end, on straight the way it ran there.
            let end = if s < 0.0 { 0.0 } else { total };
            let direction = across(on_line(end + h), on_line(end - h));
            let p = on_line(end);
            return ((p.0 + direction.0 * (s - end), p.1 + direction.1 * (s - end)), direction);
        }
        (on_line(s), across(on_line(s + h), on_line(s - h)))
    }
}

/// QBezier::addToPolygon: a cubic flattened as Qt flattens it.
fn flatten(curve: [(f64, f64); 4], out: &mut Vec<(f64, f64)>) {
    let mid = |a: (f64, f64), b: (f64, f64)| ((a.0 + b.0) * 0.5, (a.1 + b.1) * 0.5);
    let mut stack = vec![(curve, 9)];
    while let Some(([p1, p2, p3, p4], level)) = stack.pop() {
        let (dx, dy) = (p4.0 - p1.0, p4.1 - p1.1);
        let mut l = dx.abs() + dy.abs();
        let d = if l > 1.0 {
            (dx * (p1.1 - p2.1) - dy * (p1.0 - p2.0)).abs() + (dx * (p1.1 - p3.1) - dy * (p1.0 - p3.0)).abs()
        } else {
            l = 1.0;
            (p1.0 - p2.0).abs() + (p1.1 - p2.1).abs() + (p1.0 - p3.0).abs() + (p1.1 - p3.1).abs()
        };
        if d < 0.5 * l || level == 0 {
            out.push(p4);
            continue;
        }
        let (a, b, c) = (mid(p1, p2), mid(p2, p3), mid(p3, p4));
        let (ab, bc) = (mid(a, b), mid(b, c));
        let m = mid(ab, bc);
        stack.push(([m, bc, c, p4], level - 1));
        stack.push(([p1, a, ab, m], level - 1));
    }
}

/// The first contour of `steps`, its points put through `place` and flattened.
fn first_polygon(steps: &[Step], place: impl Fn(f64, f64) -> (f64, f64)) -> Vec<(f64, f64)> {
    let mut out: Vec<(f64, f64)> = Vec::new();
    let mut start = (0.0, 0.0);
    for step in steps {
        match *step {
            Step::Move(x, y) => {
                if out.len() > 1 {
                    break;
                }
                start = place(x, y);
                out = vec![start];
            }
            Step::Line(x, y) => out.push(place(x, y)),
            Step::Quad(x1, y1, x, y) => {
                let from = out.last().copied().unwrap_or(start);
                let (c, to) = (place(x1, y1), place(x, y));
                let third = |a: (f64, f64)| (a.0 + (c.0 - a.0) * 2.0 / 3.0, a.1 + (c.1 - a.1) * 2.0 / 3.0);
                flatten([from, third(from), third(to), to], &mut out);
            }
            Step::Cubic(x1, y1, x2, y2, x, y) => {
                let from = out.last().copied().unwrap_or(start);
                flatten([from, place(x1, y1), place(x2, y2), place(x, y)], &mut out);
            }
            Step::Close => {
                if out.last() != Some(&start) {
                    out.push(start);
                }
            }
        }
    }
    out
}

/// QPointF's equality: each ordinate fuzzily.
fn same_point(a: (f64, f64), b: (f64, f64)) -> bool {
    let close = |x: f64, y: f64| {
        if x == 0.0 || y == 0.0 {
            (x - y).abs() <= 1e-12
        } else {
            (x - y).abs() * 1e12 <= x.abs().min(y.abs())
        }
    };
    close(a.0, b.0) && close(a.1, b.1)
}

/// textAlongPathAt: the path at layer frame `t`, for a document whose corner
/// is at `origin` in the layer.
pub fn at(packs: &Packs, l: &Layer, frames: &Frames, li: usize, t: f64, origin: (f64, f64)) -> Option<AlongPath> {
    let v = values(packs, l, frames, li, t)?;
    let mut along = AlongPath {
        circle: true,
        centre: (0.0, 0.0),
        radius: 200.0,
        points: Vec::new(),
        run: Vec::new(),
        closed: true,
        shift: f64::from(v[3]) / 100.0,
        lift: f64::from(v[4]),
        reverse: v[5] >= 0.5,
        upright: v[6] >= 0.5,
        spread: v[7] >= 0.5,
    };
    // From the layer's coordinates -- where its masks are drawn, ahead of the
    // main transform -- into its document's.
    let mut to_document = Transform::identity();
    if crate::raster::has_main_transform(l) {
        to_document = crate::raster::inverted(&crate::main_transform(l))?;
    }
    let to_document = to_document.then(&Transform::from_translate(-origin.0, -origin.1));
    if whole(v[0]) == 0 {
        along.radius = 1f64.max(f64::from(v[2]));
        along.centre = to_document.map(0.0, 0.0);
        return Some(along);
    }
    let index = whole(v[1]);
    if index < 0 || index as usize >= l.masks.len() {
        return None;
    }
    let index = index as usize;
    let mask = l.masks[index].as_object()?;
    // Its first contour: a mask drawn in one go has only the one.
    let mut contour: Vec<Json> = Vec::new();
    for node in crate::maskshapes::points_at(l, index, t) {
        if !contour.is_empty() && node.as_object().is_some_and(|o| o.bool_or("break", false)) {
            break;
        }
        contour.push(node);
    }
    if contour.len() < 2 {
        return None;
    }
    along.circle = false;
    // A mask cuts as a closed shape whatever it was drawn as; one the Pen left
    // open is followed open.
    along.closed = mask.bool_or("closed", true);
    let carried = crate::maskshapes::offset_at(l, mask, frames, li, t);
    let mut steps = Vec::new();
    from_points(&contour, along.closed, &mut steps);
    // Flattened four times finer than the document's pixels.
    let flat = first_polygon(&steps, |x, y| {
        let (x, y) = to_document.map(x + carried.0, y + carried.1);
        (x * 4.0, y * 4.0)
    });
    for p in flat {
        let q = (p.0 / 4.0, p.1 / 4.0);
        if along.points.last().map_or(true, |&last| (q.0 - last.0).hypot(q.1 - last.1) > 1e-9) {
            along.points.push(q);
        }
    }
    if along.points.len() < 2 {
        return None;
    }
    if along.closed && !same_point(along.points[0], along.points[along.points.len() - 1]) {
        along.points.push(along.points[0]);
    }
    if along.reverse {
        along.points.reverse();
    }
    along.run = vec![0.0];
    for i in 1..along.points.len() {
        let (a, b) = (along.points[i - 1], along.points[i]);
        along.run.push(along.run[i - 1] + (b.0 - a.0).hypot(b.1 - a.1));
    }
    (along.length() > 1e-6).then_some(along)
}

/// standAlongPath: each letter's pose, after its animation, stood on the path.
/// A line starts at the path's start, has its middle at the path's middle or
/// ends at its end as the text is aligned, Shift moving it on from there.
pub fn stand(glyphs: &[Glyph], poses: &mut [Pose], along: &AlongPath, align: i32) {
    let length = along.length();
    if !(length > 1e-6) || glyphs.is_empty() || poses.len() != glyphs.len() {
        return;
    }
    // Each line's ends, from its letters' own outlines, and how many it has.
    let mut lines: HashMap<usize, (f64, f64, usize)> = HashMap::new();
    let mut first_line = glyphs[0].line;
    let mut first_baseline = glyphs[0].baseline;
    for g in glyphs {
        let line = lines.entry(g.line).or_insert((1e300, -1e300, 0));
        let b = g.path.compute_tight_bounds().unwrap_or_else(|| g.path.bounds());
        line.0 = line.0.min(f64::from(b.left()));
        line.1 = line.1.max(f64::from(b.right()));
        line.2 += 1;
        if g.line < first_line {
            first_line = g.line;
            first_baseline = g.baseline;
        }
    }
    // Left (and justified) lines start at the path's start; centred ones are
    // centred on its middle, right ones end at its end.
    let share = match align {
        2 => 1.0,
        1 => 0.5,
        _ => 0.0,
    };
    let loops = along.circle || along.closed;
    for (g, pose) in glyphs.iter().zip(poses.iter_mut()) {
        let (left, right, count) = lines.get(&g.line).copied().unwrap_or((0.0, 0.0, 0));
        let width = 0f64.max(right - left);
        // Spread Evenly: the line as long as the path. Round a loop, with as
        // much room after its last letter as a letter has.
        let mut stretch = 1.0;
        if along.spread && width > 1e-6 {
            stretch = if loops { length / (width + width / count.max(1) as f64) } else { length / width };
        }
        let m = pose.matrix.clone();
        let moved = m.map(0.0, 0.0);
        let centre = g.center;
        let s = (share + along.shift) * length + (centre.0 + moved.0 - (left + share * width)) * stretch;
        let (point, direction) = along.at(s);
        // The letter's middle stands this far below the path (above: less than 0).
        let below = centre.1 - first_baseline - along.lift;
        let placed = if along.upright {
            let normal = (-direction.1, direction.0);
            let to = (
                point.0 + normal.0 * (below + moved.1) - moved.0 - centre.0,
                point.1 + normal.1 * (below + moved.1) - moved.1 - centre.1,
            );
            m.then(&Transform::from_translate(to.0, to.1))
        } else {
            let angle = direction.1.atan2(direction.0);
            let (sin, cos) = (angle.sin(), angle.cos());
            let turned = (cos * -moved.0 - sin * below, sin * -moved.0 + cos * below);
            let to = (point.0 - centre.0 + turned.0, point.1 - centre.1 + turned.1);
            m.then(&Transform::affine(cos, sin, -sin, cos, 0.0, 0.0)).then(&Transform::from_translate(to.0, to.1))
        };
        pose.matrix = placed;
    }
}

/// textAlongPathReach: how far it can stand a letter past the text's own box
/// (`size`): as far as the ring or the mask reaches wherever its keys take it,
/// the lines' height off it and their Lift, and on an open mask the line
/// running on past its ends.
pub fn reach(packs: &Packs, l: &Layer, frames: &Frames, li: usize, size: (f64, f64)) -> f64 {
    let Some(now) = values(packs, l, frames, li, 0.0) else { return 0.0 };
    let curve = |id: String| l.find_extra(&Wtf8::from(id)).map(|at| (at, &l.extra_curves[at - PROPERTY_COUNT]));
    // The most a number comes to: unkeyed, its value; keyed, past its keys by
    // a quarter for a curve's overshoot; under an expression, wherever it goes
    // across the layer's life.
    let most = |parameter: &str, index: usize| {
        let mut m = f64::from(now[index]).abs();
        if let Some((at, property)) = curve(format!("{ID}/{parameter}")) {
            m = m.max(property.base.abs());
            for key in property.keys.keys().iter() {
                m = m.max(key.value.abs() * 1.25);
            }
            if property.has_expression() {
                for k in 0..=16 {
                    m = m.max(frames.value(li, at as i32, l.duration * f64::from(k) / 16.0).abs());
                }
            }
        }
        if m.is_finite() {
            m
        } else {
            0.0
        }
    };
    // A letter stands as tall as it is off the path, the lines after the first
    // further, and Lift further still.
    let stack = size.1 + 1f64.max(l.font_size) + most("lift", 4);
    if whole(now[0]) == 0 {
        return 1e5f64.min(most("radius", 2) + stack);
    }
    let index = whole(now[1]);
    if index < 0 || index as usize >= l.masks.len() {
        return 0.0;
    }
    let index = index as usize;
    let Some(mask) = l.masks[index].as_object() else { return 0.0 };
    let closed = mask.bool_or("closed", true);
    let to_document = if crate::raster::has_main_transform(l) { crate::raster::inverted(&crate::main_transform(l)) } else { None };
    let place = |x: f64, y: f64| match &to_document {
        Some(t) => t.map(x, y),
        None => (x, y),
    };
    // Every outline its Mask Path keys hold, as far as any of them reaches.
    let mut outlines: Vec<&[Json]> = vec![mask.get("points").and_then(Json::as_array).unwrap_or(&[])];
    for shape in mask.get("shapes").and_then(Json::as_array).unwrap_or(&[]) {
        outlines.push(shape.as_array().unwrap_or(&[]));
    }
    let (mut x0, mut y0, mut x1, mut y1) = (f64::MAX, f64::MAX, f64::MIN, f64::MIN);
    let mut length = 0.0;
    for points in outlines {
        let mut contour = Vec::new();
        from_points(points, closed, &mut contour);
        // Each contour of it, flattened.
        let starts: Vec<usize> = contour.iter().enumerate().filter(|(_, s)| matches!(s, Step::Move(..))).map(|(i, _)| i).collect();
        for &from in &starts {
            let flat = first_polygon(&contour[from..], place);
            for (i, &p) in flat.iter().enumerate() {
                x0 = x0.min(p.0);
                y0 = y0.min(p.1);
                x1 = x1.max(p.0);
                y1 = y1.max(p.1);
                if i > 0 {
                    length += (p.0 - flat[i - 1].0).hypot(p.1 - flat[i - 1].1);
                }
            }
        }
    }
    if x1 < x0 {
        (x0, y0, x1, y1) = (0.0, 0.0, 0.0, 0.0);
    }
    let mut grow = stack;
    // Past an open path's ends the line runs on straight: as far as the text
    // is long, and as far again as Shift carries it.
    if !closed {
        grow += size.0 + most("shift", 3) / 100.0 * length;
    }
    // As far as Track Mask carries it, any way.
    for axis in ["offsetX", "offsetY"] {
        if let Some((_, property)) = curve(format!("Mask/{index}/{axis}")) {
            let mut far = property.base.abs();
            for key in property.keys.keys().iter() {
                far = far.max(key.value.abs() * 1.25);
            }
            if far.is_finite() {
                grow += far;
            }
        }
    }
    let (left, top, right, bottom) = (x0 - grow, y0 - grow, x1 + grow, y1 + grow);
    let (half_w, half_h) = (size.0 / 2.0, size.1 / 2.0);
    1e5f64.min(0f64.max(-half_w - left).max(right - half_w).max(-half_h - top).max(bottom - half_h))
}

/// textAlongPathVaries: one of its numbers can differ from frame to frame.
pub fn varies(l: &Layer) -> bool {
    applied(l)
        && l.extra_curve_ids
            .iter()
            .zip(&l.extra_curves)
            .any(|(id, curve)| id.as_bytes().starts_with(b"Text Along Path/") && curve.varies())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(points: &[(f64, f64)], closed: bool) -> AlongPath {
        let mut run = vec![0.0];
        for i in 1..points.len() {
            run.push(run[i - 1] + (points[i].0 - points[i - 1].0).hypot(points[i].1 - points[i - 1].1));
        }
        AlongPath { circle: false, centre: (0.0, 0.0), radius: 1.0, points: points.to_vec(), run, closed, shift: 0.0, lift: 0.0, reverse: false, upright: false, spread: false }
    }

    #[test]
    fn a_path_is_walked_by_its_length() {
        let open = line(&[(0.0, 0.0), (100.0, 0.0), (100.0, 50.0)], false);
        assert_eq!(open.length(), 150.0);
        assert_eq!(open.at(25.0), ((25.0, 0.0), (1.0, 0.0)));
        // Past its ends on straight the way it ran there.
        assert_eq!(open.at(-10.0).0, (-10.0, 0.0));
        assert_eq!(open.at(160.0).0, (100.0, 60.0));
        let ring = line(&[(0.0, 0.0), (10.0, 0.0), (10.0, 10.0), (0.0, 10.0), (0.0, 0.0)], true);
        assert_eq!(ring.at(45.0).0, ring.at(5.0).0);
    }

    #[test]
    fn a_curve_is_flattened_to_its_end() {
        let mut out = vec![(0.0, 0.0)];
        flatten([(0.0, 0.0), (0.0, 100.0), (100.0, 100.0), (100.0, 0.0)], &mut out);
        assert!(out.len() > 8);
        assert_eq!(out.last(), Some(&(100.0, 0.0)));
        assert!(out.iter().all(|p| p.1 <= 75.0 + 1e-9));
    }
}
