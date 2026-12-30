//! Feather points on a mask (engine.cpp's maskOutlinePlace, maskOutward,
//! maskFeatherPointReach / Widest, FeatherOutline, maskFeatherEdge and
//! featherAlongOutline). A mask's `featherPoints` are `{at, width}`: `at` is a
//! place on its outline (the index of the point the segment starts at plus how
//! far along it, 0 to 1) and `width` how far the edge there fades -- out of the
//! mask when it is more than nothing, into it when less -- in the layer's own
//! units. The widths ease from one point to the next all round their contour.

use wavy_core::project::{Json, Object};

use crate::maskshapes;
use crate::shapes::{from_points, Step};

pub type Pt = (f64, f64);

fn hypot(p: Pt) -> f64 {
    p.0.hypot(p.1)
}

fn clamped_width(fp: &Object) -> f64 {
    fp.double_or("width", 0.0).clamp(-10000.0, 10000.0)
}

fn feather_points(mask: &Object) -> &[Json] {
    mask.get("featherPoints").and_then(Json::as_array).unwrap_or(&[])
}

/// maskFeatherPointReach: how far the widest of them reaches out of the mask.
pub fn reach(mask: &Object) -> f64 {
    feather_points(mask).iter().filter_map(Json::as_object).fold(0.0, |r, fp| f64::max(r, clamped_width(fp)))
}

/// maskFeatherPointWidest: the widest of them either way.
pub fn widest(mask: &Object) -> f64 {
    feather_points(mask).iter().filter_map(Json::as_object).fold(0.0, |r, fp| f64::max(r, clamped_width(fp).abs()))
}

/// maskOutlinePlace: where `along` is on the outline -- the point and the way
/// the outline heads there. None for an outline with no points.
pub fn outline_place(points: &[Json], along: f64, closed: bool) -> Option<(Pt, Pt)> {
    let count = points.len();
    if count == 0 || !along.is_finite() {
        return None;
    }
    let i = along.floor().clamp(0.0, (count - 1) as f64) as usize;
    let u = (along - i as f64).clamp(0.0, 1.0);
    let p0 = maskshapes::point(&points[i], "p");
    let Some(j) = maskshapes::next_node(points, i, closed) else { return Some((p0, (0.0, 0.0))) };
    let p3 = maskshapes::point(&points[j], "p");
    let (out, inn) = (maskshapes::point(&points[i], "out"), maskshapes::point(&points[j], "in"));
    if out == (0.0, 0.0) && inn == (0.0, 0.0) {
        return Some(((p0.0 + (p3.0 - p0.0) * u, p0.1 + (p3.1 - p0.1) * u), (p3.0 - p0.0, p3.1 - p0.1)));
    }
    let (p1, p2) = ((p0.0 + out.0, p0.1 + out.1), (p3.0 + inn.0, p3.1 + inn.1));
    let v = 1.0 - u;
    let (a, b, c, d) = (v * v * v, 3.0 * v * v * u, 3.0 * v * u * u, u * u * u);
    let place = (p0.0 * a + p1.0 * b + p2.0 * c + p3.0 * d, p0.1 * a + p1.1 * b + p2.1 * c + p3.1 * d);
    let mut heading = (
        (p1.0 - p0.0) * (3.0 * v * v) + (p2.0 - p1.0) * (6.0 * v * u) + (p3.0 - p2.0) * (3.0 * u * u),
        (p1.1 - p0.1) * (3.0 * v * v) + (p2.1 - p1.1) * (6.0 * v * u) + (p3.1 - p2.1) * (3.0 * u * u),
    );
    if hypot(heading) < 1e-9 {
        heading = (p3.0 - p0.0, p3.1 - p0.1);
    }
    Some((place, heading))
}

/// Qt's flattening of curves, in pieces of a pixel or two: the polygons the
/// steps make, one a subpath (QPainterPath::toSubpathPolygons) -- a closed one
/// ends where it began -- with `map` applied to every point.
pub(crate) fn flatten(steps: &[Step], map: &dyn Fn(Pt) -> Pt) -> Vec<Vec<Pt>> {
    let mut out: Vec<Vec<Pt>> = Vec::new();
    let mut current: Vec<Pt> = Vec::new();
    let mut last = (0.0, 0.0);
    let cubic = |current: &mut Vec<Pt>, p0: Pt, p1: Pt, p2: Pt, p3: Pt| {
        let length = hypot((p1.0 - p0.0, p1.1 - p0.1)) + hypot((p2.0 - p1.0, p2.1 - p1.1)) + hypot((p3.0 - p2.0, p3.1 - p2.1));
        let n = ((length / 2.0).ceil() as usize).clamp(4, 256);
        for k in 1..=n {
            let u = k as f64 / n as f64;
            let v = 1.0 - u;
            let (a, b, c, d) = (v * v * v, 3.0 * v * v * u, 3.0 * v * u * u, u * u * u);
            current.push((p0.0 * a + p1.0 * b + p2.0 * c + p3.0 * d, p0.1 * a + p1.1 * b + p2.1 * c + p3.1 * d));
        }
    };
    for step in steps {
        match *step {
            Step::Move(x, y) => {
                if current.len() > 1 {
                    out.push(std::mem::take(&mut current));
                }
                current.clear();
                last = map((x, y));
                current.push(last);
            }
            Step::Line(x, y) => {
                last = map((x, y));
                current.push(last);
            }
            Step::Quad(x1, y1, x, y) => {
                let (p1, p2) = (map((x1, y1)), map((x, y)));
                // Raised to a cubic.
                let c1 = (last.0 + (p1.0 - last.0) * 2.0 / 3.0, last.1 + (p1.1 - last.1) * 2.0 / 3.0);
                let c2 = (p2.0 + (p1.0 - p2.0) * 2.0 / 3.0, p2.1 + (p1.1 - p2.1) * 2.0 / 3.0);
                cubic(&mut current, last, c1, c2, p2);
                last = p2;
            }
            Step::Cubic(x1, y1, x2, y2, x, y) => {
                let (p1, p2, p3) = (map((x1, y1)), map((x2, y2)), map((x, y)));
                cubic(&mut current, last, p1, p2, p3);
                last = p3;
            }
            Step::Close => {
                if let Some(&first) = current.first() {
                    if current.last() != Some(&first) {
                        current.push(first);
                    }
                    last = first;
                }
            }
        }
    }
    if current.len() > 1 {
        out.push(current);
    }
    out
}

/// The mask's outline as polygons in the layer's own coordinates, closed
/// (vectorPath(points, true), flattened).
pub fn contours(points: &[Json]) -> Vec<Vec<Pt>> {
    let mut steps = Vec::new();
    from_points(points, true, &mut steps);
    flatten(&steps, &|p| p)
}

/// QPainterPath::contains with the default odd-even fill.
fn inside(contours: &[Vec<Pt>], at: Pt) -> bool {
    let mut odd = false;
    for ring in contours {
        let n = ring.len();
        for k in 0..n {
            let (a, b) = (ring[k], ring[(k + 1) % n]);
            if (a.1 > at.1) != (b.1 > at.1) && at.0 < (b.0 - a.0) * (at.1 - a.1) / (b.1 - a.1) + a.0 {
                odd = !odd;
            }
        }
    }
    odd
}

/// maskOutward: the place `along` the outline and the unit direction that
/// points out of the mask from there. None where the outline has no heading.
pub fn outward(points: &[Json], along: f64) -> Option<(Pt, Pt)> {
    let (spot, heading) = outline_place(points, along, true)?;
    let length = hypot(heading);
    if length < 1e-12 {
        return None;
    }
    let right = (heading.1 / length, -heading.0 / length);
    let rings = contours(points);
    let (mut lo, mut hi) = ((f64::MAX, f64::MAX), (f64::MIN, f64::MIN));
    for p in rings.iter().flatten() {
        lo = (lo.0.min(p.0), lo.1.min(p.1));
        hi = (hi.0.max(p.0), hi.1.max(p.1));
    }
    let step = ((hi.0 - lo.0).max(hi.1 - lo.1) * 1e-3).clamp(1e-3, 0.75);
    let out = if inside(&rings, (spot.0 + right.0 * step, spot.1 + right.1 * step)) { (-right.0, -right.1) } else { right };
    Some((spot, out))
}

/// A piece of an outline: a straight stretch, which contour it is on and how
/// far along that contour it starts.
struct Piece {
    a: Pt,
    b: Pt,
    contour: usize,
    start: f64,
    length: f64,
}

/// An outline's contours as straight pieces and the feather points' widths
/// along each contour, eased from one to the next all round it.
struct Shaped {
    pieces: Vec<Piece>,
    perimeter: Vec<f64>,
    /// (how far along, width), in order.
    widths: Vec<Vec<(f64, f64)>>,
}

impl Shaped {
    /// Pieces no longer than `longest`: a long one would ask for a wide box of
    /// pixels far from it.
    fn new(contours: &[Vec<Pt>], longest: f64) -> Shaped {
        let mut pieces = Vec::new();
        let mut perimeter = Vec::new();
        for contour in contours {
            let index = perimeter.len();
            let mut along = 0.0;
            for k in 0..contour.len().saturating_sub(1) {
                let (a, b) = (contour[k], contour[k + 1]);
                let length = hypot((b.0 - a.0, b.1 - a.1));
                if !(length > 1e-9) || !length.is_finite() {
                    continue;
                }
                let parts = ((length / longest.max(1.0)).ceil() as usize).clamp(1, 4096);
                for part in 0..parts {
                    let (f0, f1) = (part as f64 / parts as f64, (part + 1) as f64 / parts as f64);
                    pieces.push(Piece {
                        a: (a.0 + (b.0 - a.0) * f0, a.1 + (b.1 - a.1) * f0),
                        b: (a.0 + (b.0 - a.0) * f1, a.1 + (b.1 - a.1) * f1),
                        contour: index,
                        start: along + length * part as f64 / parts as f64,
                        length: length / parts as f64,
                    });
                }
                along += length;
            }
            perimeter.push(along);
        }
        let widths = vec![Vec::new(); perimeter.len()];
        Shaped { pieces, perimeter, widths }
    }

    /// Where the outline comes nearest `spot`: which contour, how far along it.
    fn nearest_to(&self, spot: Pt) -> Option<(usize, f64)> {
        let mut best = 1e300;
        let mut found = None;
        for piece in &self.pieces {
            let d = (piece.b.0 - piece.a.0, piece.b.1 - piece.a.1);
            let u = (((spot.0 - piece.a.0) * d.0 + (spot.1 - piece.a.1) * d.1) / (piece.length * piece.length)).clamp(0.0, 1.0);
            let off = (piece.a.0 + d.0 * u - spot.0, piece.a.1 + d.1 * u - spot.1);
            let distance = off.0 * off.0 + off.1 * off.1;
            if distance < best {
                best = distance;
                found = Some((piece.contour, piece.start + u * piece.length));
            }
        }
        found
    }

    fn mark(&mut self, spot: Pt, width: f64) {
        if !width.is_finite() || !spot.0.is_finite() || !spot.1.is_finite() {
            return;
        }
        if let Some((contour, along)) = self.nearest_to(spot) {
            self.widths[contour].push((along, width));
        }
    }

    fn sort_marks(&mut self) {
        for each in &mut self.widths {
            each.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        }
    }

    /// The width `along` a contour: the marks' widths eased from one to the
    /// next (smoothstep), all round it.
    fn width_at(&self, contour: i32, along: f64) -> f64 {
        if contour < 0 || contour as usize >= self.widths.len() {
            return 0.0;
        }
        let marks = &self.widths[contour as usize];
        match marks.len() {
            0 => return 0.0,
            1 => return marks[0].1,
            _ => {}
        }
        let total = self.perimeter[contour as usize];
        let next = marks.partition_point(|m| m.0 <= along);
        let to = if next == marks.len() { marks[0] } else { marks[next] };
        let from = if next == 0 { marks[marks.len() - 1] } else { marks[next - 1] };
        let mut span = to.0 - from.0;
        let mut gone = along - from.0;
        if span <= 0.0 {
            span += total;
        }
        if gone < 0.0 {
            gone += total;
        }
        let u = if span > 1e-9 { (gone / span).clamp(0.0, 1.0) } else { 0.0 };
        from.1 + (to.1 - from.1) * u * u * (3.0 - 2.0 * u)
    }
}

/// maskFeatherEdge: the outline moved out (or in) by the feather points'
/// widths -- a ring a contour -- as the viewer draws where the edge reaches.
pub fn edge(points: &[Json], feather_points: &[Json]) -> Vec<Vec<Pt>> {
    let mut rings = Vec::new();
    if points.len() < 2 || feather_points.is_empty() {
        return rings;
    }
    let outline = contours(points);
    let mut shaped = Shaped::new(&outline, 1e9);
    for fp in feather_points.iter().filter_map(Json::as_object) {
        if let Some((spot, _)) = outline_place(points, fp.double_or("at", 0.0), true) {
            shaped.mark(spot, clamped_width(fp));
        }
    }
    shaped.sort_marks();
    let normal = |a: Pt, b: Pt| {
        let d = (b.0 - a.0, b.1 - a.1);
        let length = hypot(d);
        if length > 1e-9 {
            (d.1 / length, -d.0 / length)
        } else {
            (0.0, 0.0)
        }
    };
    for (c, contour) in outline.iter().enumerate() {
        if c >= shaped.widths.len() || shaped.widths[c].is_empty() {
            continue;
        }
        // A closed contour ends where it starts: that point once.
        let mut ring = contour.clone();
        if ring.len() > 1 && hypot((ring[0].0 - ring[ring.len() - 1].0, ring[0].1 - ring[ring.len() - 1].1)) < 1e-9 {
            ring.pop();
        }
        let count = ring.len();
        if count < 2 {
            continue;
        }
        // Which side is out: a step off the middle of its longest side.
        let (mut longest, mut longest_length) = (0, -1.0);
        for k in 0..count {
            let (a, b) = (ring[k], ring[(k + 1) % count]);
            let length = hypot((b.0 - a.0, b.1 - a.1));
            if length > longest_length {
                longest_length = length;
                longest = k;
            }
        }
        let (la, lb) = (ring[longest], ring[(longest + 1) % count]);
        let nm = normal(la, lb);
        let step = (longest_length / 4.0).clamp(1e-3, 0.75);
        let probe = ((la.0 + lb.0) / 2.0 + nm.0 * step, (la.1 + lb.1) / 2.0 + nm.1 * step);
        let side = if inside(&outline, probe) { -1.0 } else { 1.0 };
        let mut moved_ring = Vec::with_capacity(count + 1);
        let mut along = 0.0;
        for k in 0..=count {
            let i = k % count;
            let (before, here, after) = (ring[(i + count - 1) % count], ring[i], ring[(i + 1) % count]);
            let (n1, n2) = (normal(before, here), normal(here, after));
            let mut across = (n1.0 + n2.0, n1.1 + n2.1);
            let length = hypot(across);
            across = if length > 1e-9 { (across.0 / length, across.1 / length) } else { (0.0, 0.0) };
            let w = side * shaped.width_at(c as i32, along);
            moved_ring.push((here.0 + across.0 * w, here.1 + across.1 * w));
            along += hypot((after.0 - here.0, after.1 - here.1));
        }
        rings.push(moved_ring);
    }
    rings
}

/// featherAlongOutline: feather points worked into a mask's shape before its
/// own Feather. `plane` is how much of each pixel the outline covers (a byte a
/// pixel, `cols` by `rows`), `contours` the outline in the same pixels and
/// `marks` the feather points there with their widths in pixels. Each pixel
/// near the outline takes the width where the outline is nearest it and fades
/// over that width beyond the outline (out of the mask) or within it (into it),
/// eased; under a pixel and a half the hard edge comes back, so a width passing
/// through nothing leaves no seam. Every pixel is worked out alone, the same
/// whichever band it falls in.
pub(crate) fn along_outline(plane: &mut [u8], cols: usize, rows: usize, contours: &[Vec<Pt>], marks: &[(Pt, f64)]) {
    if plane.len() < cols * rows || cols == 0 || rows == 0 || contours.is_empty() || marks.is_empty() {
        return;
    }
    let widest = marks.iter().fold(0.0f64, |w, m| w.max(m.1.abs()));
    if !(widest > 1e-6) {
        return;
    }
    let range = widest.min(40000.0) + 1.5;
    let mut shaped = Shaped::new(contours, range.max(16.0));
    for &(spot, width) in marks {
        shaped.mark(spot, width);
    }
    shaped.sort_marks();
    if shaped.pieces.is_empty() {
        return;
    }
    let farthest = (range * range) as f32;
    const STRIPE: usize = 64;
    crate::share::chunks(&mut plane[..cols * rows], cols * STRIPE, |band, chunk| {
        let s0 = band * STRIPE;
        let s1 = s0 + chunk.len() / cols;
        let cells = (s1 - s0) * cols;
        // Each pixel's nearest piece of outline -- how far, which contour, how
        // far along it -- then its cover.
        let mut nearest = vec![farthest; cells];
        let mut contour_of = vec![-1i32; cells];
        let mut along_of = vec![0f32; cells];
        for piece in &shaped.pieces {
            let top = (s0 as f64).max((piece.a.1.min(piece.b.1) - range).floor());
            let bottom = ((s1 - 1) as f64).min((piece.a.1.max(piece.b.1) + range).ceil());
            if top > bottom {
                continue;
            }
            let left = 0f64.max((piece.a.0.min(piece.b.0) - range).floor());
            let right = ((cols - 1) as f64).min((piece.a.0.max(piece.b.0) + range).ceil());
            if left > right {
                continue;
            }
            let (dx, dy) = (piece.b.0 - piece.a.0, piece.b.1 - piece.a.1);
            let inverse = 1.0 / (piece.length * piece.length);
            for y in top as usize..=bottom as usize {
                let py = y as f64 + 0.5 - piece.a.1;
                let row = (y - s0) * cols;
                for x in left as usize..=right as usize {
                    let px = x as f64 + 0.5 - piece.a.0;
                    let u = ((px * dx + py * dy) * inverse).clamp(0.0, 1.0);
                    let (ox, oy) = (px - dx * u, py - dy * u);
                    let distance = (ox * ox + oy * oy) as f32;
                    if distance < nearest[row + x] {
                        nearest[row + x] = distance;
                        contour_of[row + x] = piece.contour as i32;
                        along_of[row + x] = (piece.start + u * piece.length) as f32;
                    }
                }
            }
        }
        for y in s0..s1 {
            let row = (y - s0) * cols;
            for x in 0..cols {
                let contour = contour_of[row + x];
                if contour < 0 {
                    continue;
                }
                let width = shaped.width_at(contour, f64::from(along_of[row + x]));
                let strength = (width.abs() / 1.5).min(1.0);
                if !(strength > 0.0) {
                    continue;
                }
                let cover_now = chunk[row + x];
                let hard = f64::from(cover_now) / 255.0;
                let is_inside = cover_now >= 128;
                let off = f64::from(nearest[row + x]).sqrt();
                let aim = if width > 0.0 {
                    let v = (off / width).clamp(0.0, 1.0);
                    if is_inside {
                        1.0
                    } else {
                        hard.max(1.0 - v * v * (3.0 - 2.0 * v))
                    }
                } else {
                    let v = (off / -width).clamp(0.0, 1.0);
                    if is_inside {
                        hard.min(v * v * (3.0 - 2.0 * v))
                    } else {
                        0.0
                    }
                };
                chunk[row + x] = ((hard + (aim - hard) * strength).clamp(0.0, 1.0) * 255.0).round() as u8;
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn node(x: f64, y: f64) -> Json {
        let mut o = Object::new();
        o.insert("p", maskshapes::pair((x, y)));
        o.insert("in", maskshapes::pair((0.0, 0.0)));
        o.insert("out", maskshapes::pair((0.0, 0.0)));
        Json::Object(o)
    }

    fn square() -> Vec<Json> {
        vec![node(10.0, 10.0), node(50.0, 10.0), node(50.0, 50.0), node(10.0, 50.0)]
    }

    #[test]
    fn a_place_along_the_outline_and_which_way_is_out() {
        let points = square();
        let (place, heading) = outline_place(&points, 0.5, true).unwrap();
        assert_eq!(place, (30.0, 10.0));
        assert_eq!(heading, (40.0, 0.0));
        // The last point's segment runs back to the first.
        let (place, _) = outline_place(&points, 3.5, true).unwrap();
        assert_eq!(place, (10.0, 30.0));
        // Out of the square at the top edge is up (y smaller), whichever way it is wound.
        let (_, out) = outward(&points, 0.5).unwrap();
        assert!(out.1 < -0.99 && out.0.abs() < 1e-9, "{out:?}");
        let reversed: Vec<Json> = points.iter().rev().cloned().collect();
        let (spot, out) = outward(&reversed, 0.5).unwrap();
        assert!(spot.1 == 10.0 || spot.0 == 10.0 || spot.1 == 50.0 || spot.0 == 50.0);
        let probe = (spot.0 + out.0 * 5.0, spot.1 + out.1 * 5.0);
        assert!(!inside(&contours(&reversed), probe), "{probe:?}");
    }

    #[test]
    fn widths_ease_from_one_mark_to_the_next_all_round() {
        let rings = contours(&square());
        let mut shaped = Shaped::new(&rings, 1e9);
        shaped.mark((10.0, 10.0), 0.0);
        shaped.mark((50.0, 10.0), 20.0);
        shaped.sort_marks();
        // At the first mark nothing, at the second the width, the middle between them is half.
        assert!(shaped.width_at(0, 0.0).abs() < 1e-9);
        assert!((shaped.width_at(0, 40.0) - 20.0).abs() < 1e-9);
        assert!((shaped.width_at(0, 20.0) - 10.0).abs() < 1e-9);
        // And back round to the first, the other way.
        assert!(shaped.width_at(0, 160.0).abs() < 1e-6);
        assert!(shaped.width_at(0, 100.0) > 0.0 && shaped.width_at(0, 100.0) < 20.0);
    }

    #[test]
    fn a_feather_point_fades_the_edge_out_of_the_mask_and_into_it() {
        // A 40 square of full cover in a 100 square plane, its edge pointed at (20, 20).
        let cols = 100;
        let mut plane = vec![0u8; cols * cols];
        for y in 30..70 {
            for x in 30..70 {
                plane[y * cols + x] = 255;
            }
        }
        let rings = vec![vec![(30.0, 30.0), (70.0, 30.0), (70.0, 70.0), (30.0, 70.0), (30.0, 30.0)]];
        let mut out = plane.clone();
        // A width of 10 on every corner: the cover fades outward over 10 pixels.
        let marks: Vec<(Pt, f64)> = vec![((30.0, 30.0), 10.0), ((70.0, 30.0), 10.0), ((70.0, 70.0), 10.0), ((30.0, 70.0), 10.0)];
        along_outline(&mut out, cols, cols, &rings, &marks);
        // Inside stays full; just outside the edge is nearly full and falls off with the distance.
        assert_eq!(out[50 * cols + 50], 255);
        let near = out[50 * cols + 29];
        let far = out[50 * cols + 24];
        let beyond = out[50 * cols + 15];
        assert!(near > 200 && far < near && far > 0 && beyond == 0, "{near} {far} {beyond}");
        // Into the mask: a negative width eats inward from the edge.
        let mut out = plane.clone();
        let marks: Vec<(Pt, f64)> = vec![((30.0, 30.0), -10.0), ((70.0, 30.0), -10.0), ((70.0, 70.0), -10.0), ((30.0, 70.0), -10.0)];
        along_outline(&mut out, cols, cols, &rings, &marks);
        assert_eq!(out[50 * cols + 50], 255);
        assert!(out[50 * cols + 31] < 100 && out[50 * cols + 38] > out[50 * cols + 31], "{} {}", out[50 * cols + 31], out[50 * cols + 38]);
        assert_eq!(out[50 * cols + 20], 0);
    }

    #[test]
    fn the_edge_ring_is_the_outline_moved_by_the_widths() {
        let points = square();
        let mut fp = Object::new();
        fp.insert("at", Json::Double(0.5));
        fp.insert("width", Json::Double(8.0));
        let rings = edge(&points, &[Json::Object(fp)]);
        assert_eq!(rings.len(), 1);
        // One mark: the same width all round, out of the square: every point 8 off its corner's bisector.
        let top_left = rings[0][0];
        assert!(top_left.0 < 10.0 && top_left.1 < 10.0, "{top_left:?}");
        assert!(rings[0].len() == 5, "{}", rings[0].len());
    }
}
