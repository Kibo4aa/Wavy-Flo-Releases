//! Character strokes built from the distance to the letters rather than by
//! stroking their outlines with a very wide pen (surface_effects.cpp's
//! textStrokeStackPass): the letters' pixels measured out and in by a distance
//! field, the outlines themselves where a band's soft edge crosses, Miter
//! corners kept sharp, and the bands shaded under and over the letters -- each
//! letter of an animated text at its own opacity and size.

use rayon::prelude::*;
use tiny_skia::{FillRule, LineCap, LineJoin, Paint, Path, PathSegment, Pixmap, Stroke, Transform as Sk};
use wavy_core::project::TextStroke;

use crate::share;

/// How far past a stroke's width a Miter corner may reach, in widths.
pub const MITER_LIMIT: f64 = 4.0;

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
fn dot(a: P, b: P) -> f64 {
    a.0 * b.0 + a.1 * b.1
}
fn cross(a: P, b: P) -> f64 {
    a.0 * b.1 - a.1 * b.0
}
fn length(a: P) -> f64 {
    a.0.hypot(a.1)
}
fn unit(a: P) -> P {
    let l = length(a);
    if l > 1e-12 {
        mul(a, 1.0 / l)
    } else {
        (0.0, 0.0)
    }
}
fn is_null(a: P) -> bool {
    a.0 == 0.0 && a.1 == 0.0
}

/// A piece of an outline.
#[derive(Clone, Copy)]
enum Segment {
    Line(P, P),
    Cubic(P, P, P, P),
}

/// A path's contours as lines and cubics (a quad raised to a cubic), each
/// closed.
fn contours(path: &Path) -> Vec<Vec<Segment>> {
    let at = |p: tiny_skia::Point| (f64::from(p.x), f64::from(p.y));
    let mut out = Vec::new();
    let mut now: Vec<Segment> = Vec::new();
    let (mut start, mut current) = ((0.0, 0.0), (0.0, 0.0));
    let finish = |out: &mut Vec<Vec<Segment>>, now: &mut Vec<Segment>, start: P, current: P| {
        if !now.is_empty() {
            if length(sub(current, start)) > 1e-7 {
                now.push(Segment::Line(current, start));
            }
            out.push(std::mem::take(now));
        }
    };
    for segment in path.segments() {
        match segment {
            PathSegment::MoveTo(p) => {
                finish(&mut out, &mut now, start, current);
                start = at(p);
                current = start;
            }
            PathSegment::LineTo(p) => {
                let p = at(p);
                if length(sub(p, current)) > 1e-9 {
                    now.push(Segment::Line(current, p));
                    current = p;
                }
            }
            PathSegment::QuadTo(c, p) => {
                let (c, p) = (at(c), at(p));
                let c1 = add(current, mul(sub(c, current), 2.0 / 3.0));
                let c2 = add(p, mul(sub(c, p), 2.0 / 3.0));
                now.push(Segment::Cubic(current, c1, c2, p));
                current = p;
            }
            PathSegment::CubicTo(c1, c2, p) => {
                let p = at(p);
                now.push(Segment::Cubic(current, at(c1), at(c2), p));
                current = p;
            }
            PathSegment::Close => {
                finish(&mut out, &mut now, start, current);
                current = start;
            }
        }
    }
    finish(&mut out, &mut now, start, current);
    out
}

fn distance_to_segment(p: P, a: P, b: P) -> f64 {
    let (e, w) = (sub(b, a), sub(p, a));
    let squared = dot(e, e);
    let t = if squared > 1e-18 { (dot(w, e) / squared).clamp(0.0, 1.0) } else { 0.0 };
    length(sub(w, mul(e, t)))
}

/// A cubic's points, cut in halves until both inner control points lie within
/// `tolerance` of the chord.
fn flatten(a: P, b: P, c: P, d: P, tolerance: f64, depth: u32, points: &mut Vec<P>) {
    if depth >= 18 || distance_to_segment(b, a, d).max(distance_to_segment(c, a, d)) <= tolerance {
        points.push(d);
        return;
    }
    let half = |a: P, b: P| mul(add(a, b), 0.5);
    let (ab, bc, cd) = (half(a, b), half(b, c), half(c, d));
    let (abc, bcd) = (half(ab, bc), half(bc, cd));
    let middle = half(abc, bcd);
    flatten(a, ab, abc, middle, tolerance, depth + 1, points);
    flatten(middle, bcd, cd, d, tolerance, depth + 1, points);
}

/// A letter's contours as polygons.
fn polygons(letter: &[Vec<Segment>], tolerance: f64) -> Vec<Vec<P>> {
    letter
        .iter()
        .map(|contour| {
            let mut points = Vec::new();
            for segment in contour {
                match *segment {
                    Segment::Line(a, _) => points.push(a),
                    Segment::Cubic(a, b, c, d) => {
                        points.push(a);
                        flatten(a, b, c, d, tolerance, 0, &mut points);
                        points.pop();
                    }
                }
            }
            points
        })
        .collect()
}

/// Whether `p` lies in the polygons, counted by winding.
fn holds(polygons: &[Vec<P>], p: P) -> bool {
    let mut winding = 0;
    for poly in polygons {
        for k in 0..poly.len() {
            let (a, b) = (poly[k], poly[(k + 1) % poly.len()]);
            if a.1 <= p.1 {
                if b.1 > p.1 && cross(sub(b, a), sub(p, a)) > 0.0 {
                    winding += 1;
                }
            } else if b.1 <= p.1 && cross(sub(b, a), sub(p, a)) < 0.0 {
                winding -= 1;
            }
        }
    }
    winding != 0
}

/// A point on the letters' outline where its direction jumps.
struct Corner {
    at: P,
    /// The normals of the two edges meeting there and the bisector between
    /// them, pointing away from the side the corner is sharp on.
    n1: P,
    n2: P,
    bisector: P,
    /// Sharp towards the space around the letters, or towards the letters.
    outward: bool,
}

/// A rectangle as its corners, left, top, right and bottom.
type Box4 = [f64; 4];

fn overlap(a: Box4, b: Box4) -> bool {
    a[0] < b[2] && b[0] < a[2] && a[1] < b[3] && b[1] < a[3]
}

fn box_of(path: &Path) -> Box4 {
    let b = path.bounds();
    [f64::from(b.left()), f64::from(b.top()), f64::from(b.right()), f64::from(b.bottom())]
}

/// The corners of every letter's contours, only those on the outline everybody
/// sees: one letter's corner buried inside a neighbour it overlaps is sharp
/// towards nothing.
fn letter_corners(letters: &[Vec<Vec<Segment>>], boxes: &[Box4], area: Box4) -> Vec<Corner> {
    let filled: Vec<Vec<Vec<P>>> = letters.par_iter().map(|l| polygons(l, 0.01)).collect();
    let material = |p: P| {
        boxes.iter().zip(&filled).any(|(b, f)| p.0 >= b[0] && p.0 <= b[2] && p.1 >= b[1] && p.1 <= b[3] && holds(f, p))
    };
    let direction = |candidates: [P; 3]| candidates.into_iter().find(|&c| length(c) > 1e-7).map(unit).unwrap_or((0.0, 0.0));
    let per_letter: Vec<Vec<Corner>> = letters
        .par_iter()
        .zip(boxes.par_iter())
        .map(|(letter, b)| {
            let mut out = Vec::new();
            if !overlap(*b, area) {
                return out;
            }
            for contour in letter {
                // From, to, the way it leaves and the way it arrives.
                let pieces: Vec<(P, P, P, P)> = contour
                    .iter()
                    .filter_map(|segment| match *segment {
                        Segment::Line(a, b) => {
                            let d = unit(sub(b, a));
                            Some((a, b, d, d))
                        }
                        Segment::Cubic(a, c1, c2, b) => {
                            let leaves = direction([sub(c1, a), sub(c2, a), sub(b, a)]);
                            let arrives = direction([sub(b, c2), sub(b, c1), sub(b, a)]);
                            (!is_null(leaves) && !is_null(arrives)).then_some((a, b, leaves, arrives))
                        }
                    })
                    .collect();
                let count = pieces.len();
                if count < 2 {
                    continue;
                }
                for k in 0..count {
                    let (tin, tout) = (pieces[k].3, pieces[(k + 1) % count].2);
                    if is_null(tin) || is_null(tout) {
                        continue;
                    }
                    if cross(tin, tout).abs().atan2(dot(tin, tout)) < std::f64::consts::PI / 180.0 {
                        continue;
                    }
                    let inward = unit(sub(tout, tin));
                    if is_null(inward) {
                        continue;
                    }
                    let at = pieces[k].1;
                    let probe = 0.05;
                    let inside = material(add(at, mul(inward, probe)));
                    let outside = material(sub(at, mul(inward, probe)));
                    if inside == outside {
                        continue;
                    }
                    let bisector = mul(inward, -1.0);
                    let (mut n1, mut n2) = ((-tin.1, tin.0), (-tout.1, tout.0));
                    if dot(n1, bisector) < 0.0 {
                        n1 = mul(n1, -1.0);
                    }
                    if dot(n2, bisector) < 0.0 {
                        n2 = mul(n2, -1.0);
                    }
                    out.push(Corner { at, n1, n2, bisector, outward: inside });
                }
            }
            out
        })
        .collect();
    per_letter.into_iter().flatten().collect()
}

/// The region a miter `reach` wide can cover at a corner: out to its tip, or
/// to the cut across the bisector where the limit stops it. None where the
/// corner is no corner.
fn mitre_area(c: &Corner, reach: f64, limit: f64) -> Option<Vec<P>> {
    let (n1, n2, b) = (c.n1, c.n2, c.bisector);
    if cross(n1, n2).abs() < 1e-6 {
        return None;
    }
    let half_cos = dot(n1, b).max(1e-6);
    let mut area = vec![c.at, add(c.at, mul(n1, reach))];
    let tip = reach / half_cos;
    if tip <= limit * reach {
        area.push(add(c.at, mul(b, tip)));
    } else {
        let (e1, e2) = ((-n1.1, n1.0), (-n2.1, n2.0));
        let along1 = if dot(e1, b) > 0.0 { e1 } else { mul(e1, -1.0) };
        let along2 = if dot(e2, b) > 0.0 { e2 } else { mul(e2, -1.0) };
        let run = (limit * reach - reach * half_cos) / dot(along1, b).max(1e-6);
        area.push(add(add(c.at, mul(n1, reach)), mul(along1, run)));
        area.push(add(add(c.at, mul(n2, reach)), mul(along2, run)));
    }
    area.push(add(c.at, mul(n2, reach)));
    Some(area)
}

fn bounding(points: &[P]) -> Box4 {
    points.iter().fold([f64::MAX, f64::MAX, f64::MIN, f64::MIN], |b, p| [b[0].min(p.0), b[1].min(p.1), b[2].max(p.0), b[3].max(p.1)])
}

/// mitredStrokeBox: `glyph`'s box grown by `reach`, and out to the tips of its
/// outer Miter corners: left, top, right, bottom.
pub fn mitred_box(glyph: &Path, reach: f64) -> [f64; 4] {
    let own = box_of(glyph);
    let mut out = [own[0] - reach, own[1] - reach, own[2] + reach, own[3] + reach];
    if reach <= 0.0 {
        return out;
    }
    let letter = vec![contours(glyph)];
    let far = reach * MITER_LIMIT;
    let area = [out[0] - far, out[1] - far, out[2] + far, out[3] + far];
    for corner in letter_corners(&letter, &[own], area) {
        if !corner.outward {
            continue;
        }
        if let Some(points) = mitre_area(&corner, reach, MITER_LIMIT) {
            let b = bounding(&points);
            out = [out[0].min(b[0]), out[1].min(b[1]), out[2].max(b[2]), out[3].max(b[3])];
        }
    }
    out
}

/// The corners of one side whose mitred join can reach each cell of 32 pixels:
/// the mitred distance at a pixel is the least over them.
struct CornerCells {
    columns: usize,
    /// At x, y; the normals; the bisector; which way the wedge turns.
    corners: Vec<[f32; 9]>,
    first: Vec<u32>,
    members: Vec<u32>,
}

const CORNER_CELL: usize = 32;

impl CornerCells {
    fn empty() -> Self {
        CornerCells { columns: 0, corners: Vec::new(), first: Vec::new(), members: Vec::new() }
    }

    fn new(all: &[Corner], outward: bool, reach: f64, limit: f64, width: usize, height: usize) -> Self {
        let mut corners = Vec::new();
        let mut boxes = Vec::new();
        for c in all.iter().filter(|c| c.outward == outward) {
            let Some(area) = mitre_area(c, reach, limit) else { continue };
            let b = bounding(&area);
            let x0 = (b[0].floor() as i64 - 1).max(0);
            let y0 = (b[1].floor() as i64 - 1).max(0);
            let x1 = (b[2].ceil() as i64 + 1).min(width as i64);
            let y1 = (b[3].ceil() as i64 + 1).min(height as i64);
            if x1 <= x0 || y1 <= y0 {
                continue;
            }
            let sign = if cross(c.n1, c.n2) > 0.0 { 1.0 } else { -1.0 };
            corners.push([c.at.0 as f32, c.at.1 as f32, c.n1.0 as f32, c.n1.1 as f32, c.n2.0 as f32, c.n2.1 as f32, c.bisector.0 as f32, c.bisector.1 as f32, sign]);
            boxes.push([x0 as usize, y0 as usize, (x1 - 1) as usize, (y1 - 1) as usize]);
        }
        if corners.is_empty() {
            return Self::empty();
        }
        let columns = width.div_ceil(CORNER_CELL);
        let rows = height.div_ceil(CORNER_CELL);
        let mut first = vec![0u32; columns * rows + 1];
        let cells = |b: [usize; 4]| (b[1] / CORNER_CELL..=b[3] / CORNER_CELL).flat_map(move |r| (b[0] / CORNER_CELL..=b[2] / CORNER_CELL).map(move |c| r * columns + c));
        for &b in &boxes {
            for cell in cells(b) {
                first[cell + 1] += 1;
            }
        }
        for cell in 0..columns * rows {
            first[cell + 1] += first[cell];
        }
        let mut members = vec![0u32; first[columns * rows] as usize];
        let mut filled = first.clone();
        for (k, &b) in boxes.iter().enumerate() {
            for cell in cells(b) {
                members[filled[cell] as usize] = k as u32;
                filled[cell] += 1;
            }
        }
        CornerCells { columns, corners, first, members }
    }

    fn is_empty(&self) -> bool {
        self.corners.is_empty()
    }

    fn at(&self, x: usize, y: usize, limit: f64) -> f32 {
        let cell = y / CORNER_CELL * self.columns + x / CORNER_CELL;
        let cut = (1.0 / limit) as f32;
        let mut best = 1e30f32;
        for &k in &self.members[self.first[cell] as usize..self.first[cell + 1] as usize] {
            let [cx, cy, nx1, ny1, nx2, ny2, bx, by, sign] = self.corners[k as usize];
            let (dx, dy) = (x as f32 + 0.5 - cx, y as f32 + 0.5 - cy);
            // Inside the wedge: on n2's side of n1 and n1's side of n2.
            if (nx1 * dy - ny1 * dx) * sign < 0.0 || (dx * ny2 - dy * nx2) * sign < 0.0 {
                continue;
            }
            best = best.min((dx * nx1 + dy * ny1).max(dx * nx2 + dy * ny2).max((dx * bx + dy * by) * cut) + 0.5);
        }
        best
    }
}

/// The outlines as straight pieces no longer than a cell, filed by the cells
/// they cross.
struct Pieces {
    left: f32,
    top: f32,
    columns: i64,
    rows: i64,
    /// From x, y to x, y.
    lines: Vec<[f32; 4]>,
    first: Vec<u32>,
    members: Vec<u32>,
}

const PIECE_CELL: f32 = 8.0;

impl Pieces {
    fn new(letters: &[Vec<Vec<Segment>>], area: Box4, tolerance: f64) -> Self {
        let mut lines = Vec::new();
        let mut put = |a: P, b: P| {
            if a.0.max(b.0) < area[0] || a.0.min(b.0) > area[2] || a.1.max(b.1) < area[1] || a.1.min(b.1) > area[3] {
                return;
            }
            let parts = (length(sub(b, a)) / f64::from(PIECE_CELL)).ceil().max(1.0) as usize;
            for k in 0..parts {
                let from = add(a, mul(sub(b, a), k as f64 / parts as f64));
                let to = add(a, mul(sub(b, a), (k + 1) as f64 / parts as f64));
                lines.push([from.0 as f32, from.1 as f32, to.0 as f32, to.1 as f32]);
            }
        };
        let mut points = Vec::new();
        for segment in letters.iter().flatten().flatten() {
            match *segment {
                Segment::Line(a, b) => put(a, b),
                Segment::Cubic(a, b, c, d) => {
                    points.clear();
                    flatten(a, b, c, d, tolerance, 0, &mut points);
                    let mut current = a;
                    for &next in &points {
                        put(current, next);
                        current = next;
                    }
                }
            }
        }
        let (left, top) = (area[0] as f32, area[1] as f32);
        let columns = (((area[2] - area[0]) / f64::from(PIECE_CELL)).ceil() as i64 + 1).max(1);
        let rows = (((area[3] - area[1]) / f64::from(PIECE_CELL)).ceil() as i64 + 1).max(1);
        let range = |l: &[f32; 4]| {
            let c = |v: f32| (((v - left) / PIECE_CELL).floor() as i64).clamp(0, columns - 1);
            let r = |v: f32| (((v - top) / PIECE_CELL).floor() as i64).clamp(0, rows - 1);
            (c(l[0].min(l[2])), c(l[0].max(l[2])), r(l[1].min(l[3])), r(l[1].max(l[3])))
        };
        let count = (columns * rows) as usize;
        let mut first = vec![0u32; count + 1];
        for l in &lines {
            let (c0, c1, r0, r1) = range(l);
            for r in r0..=r1 {
                for c in c0..=c1 {
                    first[(r * columns + c) as usize + 1] += 1;
                }
            }
        }
        for cell in 0..count {
            first[cell + 1] += first[cell];
        }
        let mut members = vec![0u32; first[count] as usize];
        let mut filled = first.clone();
        for (m, l) in lines.iter().enumerate() {
            let (c0, c1, r0, r1) = range(l);
            for r in r0..=r1 {
                for c in c0..=c1 {
                    let cell = (r * columns + c) as usize;
                    members[filled[cell] as usize] = m as u32;
                    filled[cell] += 1;
                }
            }
        }
        Pieces { left, top, columns, rows, lines, first, members }
    }

    fn is_empty(&self) -> bool {
        self.lines.is_empty()
    }

    /// From (px, py) to the nearest piece within `outer`, knowing none lies
    /// nearer than `inner`; 1e15 when nothing lies within `outer`.
    fn nearest_in_ring(&self, px: f32, py: f32, inner: f32, outer: f32) -> f32 {
        let inner = inner.max(0.0);
        let mut best = outer * outer;
        let mut found = false;
        let mut visit = |r: i64, c: i64| {
            let cell = (r * self.columns + c) as usize;
            for &m in &self.members[self.first[cell] as usize..self.first[cell + 1] as usize] {
                let [ax, ay, bx, by] = self.lines[m as usize];
                let (ex, ey) = (bx - ax, by - ay);
                let (wx, wy) = (px - ax, py - ay);
                let squared = ex * ex + ey * ey;
                let t = if squared > 0.0 { ((wx * ex + wy * ey) / squared).clamp(0.0, 1.0) } else { 0.0 };
                let (dx, dy) = (wx - t * ex, wy - t * ey);
                let d = dx * dx + dy * dy;
                if d <= best {
                    best = d;
                    found = true;
                }
            }
        };
        let r0 = (((py - outer - self.top) / PIECE_CELL).floor() as i64).max(0);
        let r1 = (((py + outer - self.top) / PIECE_CELL).floor() as i64).min(self.rows - 1);
        for r in r0..=r1 {
            let y0 = self.top + r as f32 * PIECE_CELL;
            let y1 = y0 + PIECE_CELL;
            let near_y = if py < y0 { y0 - py } else if py > y1 { py - y1 } else { 0.0 };
            let far_y = (py - y0).abs().max((py - y1).abs());
            if near_y > outer {
                continue;
            }
            let half = (outer * outer - near_y * near_y).sqrt();
            let c0 = (((px - half - self.left) / PIECE_CELL).floor() as i64).max(0);
            let c1 = (((px + half - self.left) / PIECE_CELL).floor() as i64).min(self.columns - 1);
            // The cells of this row wholly inside the inner circle hold nothing.
            let (mut h0, mut h1) = (c1 + 1, c1);
            if far_y < inner {
                let hollow = (inner * inner - far_y * far_y).sqrt();
                h0 = ((px - hollow - self.left) / PIECE_CELL).ceil() as i64;
                h1 = ((px + hollow - self.left) / PIECE_CELL).floor() as i64 - 1;
            }
            if h0 > h1 {
                for c in c0..=c1 {
                    visit(r, c);
                }
                continue;
            }
            for c in c0..=c1.min(h0 - 1) {
                visit(r, c);
            }
            for c in c0.max(h1 + 1)..=c1 {
                visit(r, c);
            }
        }
        if found {
            best.sqrt()
        } else {
            1e15
        }
    }
}

/// A distance field between pixel centres, and -- asked for -- the pixel each
/// one measured to.
struct SiteField {
    /// 1e6 where there is nothing to measure to.
    distance: Vec<f32>,
    /// y * width + x, or -1; empty unless asked for.
    site: Vec<i32>,
}

/// The lower envelope of the parabolas of `f`: each place's squared distance
/// and the place it came from.
fn envelope(f: &[f32], v: &mut [usize], z: &mut [f32], out: &mut [f32], site: &mut [u32]) {
    let n = f.len();
    let mut k = 0;
    v[0] = 0;
    z[0] = -1e20;
    z[1] = 1e20;
    for q in 1..n {
        let s = loop {
            let r = v[k];
            let s = ((f[q] + q as f32 * q as f32) - (f[r] + r as f32 * r as f32)) / (2.0 * (q - r) as f32);
            if s > z[k] || k == 0 {
                break s;
            }
            k -= 1;
        };
        k += 1;
        v[k] = q;
        z[k] = s;
        z[k + 1] = 1e20;
    }
    k = 0;
    for q in 0..n {
        while z[k + 1] < q as f32 {
            k += 1;
        }
        let d = q as f32 - v[k] as f32;
        out[q] = d * d + f[v[k]];
        site[q] = v[k] as u32;
    }
}

/// The field towards the letters' pixels (`towards`) or away from them.
fn site_field(inside: &[u8], w: usize, h: usize, towards: bool, sites: bool) -> SiteField {
    const FAR: f32 = 1e12;
    /// So many rows, or columns, are one part of the work.
    const LINES: usize = 8;
    let mut across = vec![0f32; w * h];
    let mut row_site = vec![0u32; w * h];
    share::chunks2_with(
        &mut across,
        w * LINES,
        &mut row_site,
        w * LINES,
        || (vec![0f32; w], vec![0usize; w], vec![0f32; w + 1]),
        |(f, v, z), k, across, sites| {
            for ((out, site), row) in across.chunks_mut(w).zip(sites.chunks_mut(w)).zip(inside[k * LINES * w..].chunks(w)) {
                for x in 0..w {
                    f[x] = if (row[x] != 0) == towards { 0.0 } else { FAR };
                }
                envelope(f, v, z, out, site);
            }
        },
    );
    // Down the columns, then back along the rows.
    let mut columns = vec![0f32; w * h];
    share::each_row(&mut columns, h, h, |x, column| {
        for (y, value) in column.iter_mut().enumerate() {
            *value = across[y * w + x];
        }
    });
    let mut distances = vec![0f32; w * h];
    let mut found = vec![-1i32; if sites { w * h } else { 0 }];
    let finish = |x: usize, out: &mut [f32], from: &[u32], distance: &mut [f32], site: Option<&mut [i32]>| {
        for y in 0..h {
            distance[y] = if out[y] >= FAR / 10.0 { 1e6 } else { out[y].sqrt() };
        }
        if let Some(site) = site {
            for y in 0..h {
                if out[y] < FAR / 10.0 {
                    let row = from[y] as usize;
                    site[y] = (row * w) as i32 + row_site[row * w + x] as i32;
                }
            }
        }
    };
    let workspace = || (vec![0f32; h], vec![0u32; h], vec![0usize; h], vec![0f32; h + 1]);
    let of_column = |x: usize| &columns[x * h..(x + 1) * h];
    if sites {
        share::chunks2_with(&mut distances, h * LINES, &mut found, h * LINES, workspace, |(out, from, v, z), k, distances, sites| {
            for (x, (distance, site)) in distances.chunks_mut(h).zip(sites.chunks_mut(h)).enumerate().map(|(j, both)| (k * LINES + j, both)) {
                envelope(of_column(x), v, z, out, from);
                finish(x, out, from, distance, Some(site));
            }
        });
    } else {
        share::chunks_with(&mut distances, h * LINES, workspace, |(out, from, v, z), k, distances| {
            for (x, distance) in distances.chunks_mut(h).enumerate().map(|(j, distance)| (k * LINES + j, distance)) {
                envelope(of_column(x), v, z, out, from);
                finish(x, out, from, distance, None);
            }
        });
    }
    let mut distance = vec![0f32; w * h];
    share::each_row(&mut distance, w, w, |y, row| {
        for (x, value) in row.iter_mut().enumerate() {
            *value = distances[x * h + y];
        }
    });
    let mut site = vec![-1i32; found.len()];
    if sites {
        share::each_row(&mut site, w, w, |y, row| {
            for (x, value) in row.iter_mut().enumerate() {
                *value = found[x * h + y];
            }
        });
    }
    SiteField { distance, site }
}

/// What the pass strokes.
pub struct StrokePass<'a> {
    pub strokes: &'a [TextStroke],
    /// The picture's pixels for each of the layer's.
    pub scale: f64,
    /// The letters' outlines in the picture's pixels: Miter corners are taken
    /// from them.
    pub letters: &'a [Path],
    /// Only the strokes, the letters left out.
    pub stroke_only: bool,
    /// An animated text's letters: each one's opacity and size, as many as
    /// `letters`, or none.
    pub opacity: &'a [f64],
    pub size: &'a [f64],
}

#[derive(Clone, Copy)]
struct Band {
    outside: f32,
    inside: f32,
    rgba: [f32; 4],
    mitred: bool,
}

/// textStrokeStackPass: the strokes round the letters of `pix`, which holds the
/// letters alone, filled. `owners` is told which of the letters (from 1) each
/// pixel went with, for an animated text.
pub fn stroke_pass(pix: &mut Pixmap, pass: &StrokePass, owners: Option<&mut Vec<u16>>) {
    let active: Vec<&TextStroke> = pass.strokes.iter().filter(|s| s.width > 0.0 && s.color.alpha > 0).collect();
    if active.is_empty() {
        if pass.stroke_only {
            // Nothing but strokes, and no strokes: nothing.
            pix.fill(tiny_skia::Color::TRANSPARENT);
        }
        return;
    }
    // How far each stroke reaches from the edge of the letters, out and in, in
    // the picture's pixels: the first sits against the letters, each one after
    // beyond the last.
    let mut bands = Vec::new();
    let (mut outside_so_far, mut inside_so_far) = (0.0f64, 0.0f64);
    let (mut mitred_outside, mut mitred_inside) = (0.0f64, 0.0f64);
    let (mut outside_edges, mut inside_edges) = (Vec::new(), Vec::new());
    for stroke in &active {
        let width = stroke.width.max(0.0);
        let mode = stroke.mode.clamp(0, 2);
        outside_so_far += match mode {
            1 => width,
            2 => width / 2.0,
            _ => 0.0,
        };
        inside_so_far += match mode {
            0 => width,
            2 => width / 2.0,
            _ => 0.0,
        };
        let band = Band {
            outside: if mode == 0 { 0.0 } else { (outside_so_far * pass.scale) as f32 },
            inside: if mode == 1 { 0.0 } else { (inside_so_far * pass.scale) as f32 },
            rgba: stroke.color.rgba_f(),
            mitred: stroke.join == 0 && !pass.letters.is_empty(),
        };
        if band.outside > 0.0 {
            outside_edges.push(band.outside);
        }
        if band.inside > 0.0 {
            inside_edges.push(band.inside);
        }
        if band.mitred {
            mitred_outside = mitred_outside.max(f64::from(band.outside));
            mitred_inside = mitred_inside.max(f64::from(band.inside));
        }
        bands.push(band);
    }
    let any_outside = !outside_edges.is_empty();
    let any_inside = !inside_edges.is_empty();
    let outside_most = (outside_so_far * pass.scale) as f32;
    let labelled = !pass.letters.is_empty() && pass.opacity.len() == pass.letters.len() && pass.size.len() == pass.letters.len();
    let largest = if labelled { pass.size.iter().fold(1.0f64, |a, &b| a.max(b)) } else { 1.0 };
    let widest = bands.iter().fold(0.0f64, |a, b| a.max(f64::from(b.outside)).max(f64::from(b.inside)));
    // Only where the letters and their strokes can be: the rest is nothing.
    let (full_w, full_h) = (pix.width() as usize, pix.height() as usize);
    let area = if pass.letters.is_empty() {
        [0, 0, full_w, full_h]
    } else {
        let grow = widest * largest * MITER_LIMIT + 4.0;
        let b = pass.letters.iter().fold([f64::MAX, f64::MAX, f64::MIN, f64::MIN], |a, l| {
            let b = box_of(l);
            [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])]
        });
        let clamp = |v: f64, most: usize| v.clamp(0.0, most as f64) as usize;
        [clamp((b[0] - grow).floor(), full_w), clamp((b[1] - grow).floor(), full_h), clamp((b[2] + grow).ceil(), full_w), clamp((b[3] + grow).ceil(), full_h)]
    };
    let (w, h) = (area[2].saturating_sub(area[0]), area[3].saturating_sub(area[1]));
    if w == 0 || h == 0 {
        return;
    }
    let shift = Sk::from_translate(-(area[0] as f32), -(area[1] as f32));
    let letters: Vec<Path> = pass.letters.iter().filter_map(|l| l.clone().transform(shift)).collect();
    let labelled = labelled && letters.len() == pass.letters.len();
    // The letters' pixels as the field counts them, half covered or more.
    let mut inside = vec![0u8; w * h];
    let data = pix.data();
    share::each_row(&mut inside, w, w, |y, row| {
        let from = ((area[1] + y) * full_w + area[0]) * 4;
        for (x, value) in row.iter_mut().enumerate() {
            *value = u8::from(data[from + x * 4 + 3] >= 128);
        }
    });
    // Which letter a pixel is, for an animated text: each painted its number.
    let ids: Vec<u32> = if labelled {
        match Pixmap::new(w as u32, h as u32) {
            Some(mut ids) => {
                for (i, letter) in letters.iter().enumerate() {
                    let n = i as u32 + 1;
                    let mut paint = Paint { anti_alias: false, ..Paint::default() };
                    paint.set_color_rgba8(n as u8, (n >> 8) as u8, (n >> 16) as u8, 255);
                    ids.fill_path(letter, &paint, FillRule::Winding, Sk::identity(), None);
                    let pen = Stroke { width: 1.5, line_cap: LineCap::Square, line_join: LineJoin::Bevel, ..Stroke::default() };
                    ids.stroke_path(letter, &paint, &pen, Sk::identity(), None);
                }
                ids.data().chunks_exact(4).map(|p| u32::from(p[0]) | u32::from(p[1]) << 8 | u32::from(p[2]) << 16).collect()
            }
            None => return,
        }
    } else {
        Vec::new()
    };
    let outer = any_outside.then(|| site_field(&inside, w, h, true, labelled));
    let inner = any_inside.then(|| site_field(&inside, w, h, false, false));
    // The outlines for the exact edge, and the corners a Miter stroke keeps
    // sharp, out to the tips of their joins.
    let reach = widest * largest + 4.0;
    let outlines: Vec<Vec<Vec<Segment>>> = letters.iter().map(contours).collect();
    let pieces = Pieces::new(&outlines, [-reach, -reach, w as f64 + reach, h as f64 + reach], 0.04);
    let (mut out_corners, mut in_corners) = (CornerCells::empty(), CornerCells::empty());
    if mitred_outside > 0.0 || mitred_inside > 0.0 {
        let corner_reach = mitred_outside.max(mitred_inside) * largest + 2.0;
        let far = corner_reach * MITER_LIMIT;
        let boxes: Vec<Box4> = letters.iter().map(box_of).collect();
        let corners = letter_corners(&outlines, &boxes, [-far, -far, w as f64 + far, h as f64 + far]);
        if mitred_outside > 0.0 && outer.is_some() {
            out_corners = CornerCells::new(&corners, true, mitred_outside * largest + 2.0, MITER_LIMIT, w, h);
        }
        if mitred_inside > 0.0 && inner.is_some() {
            in_corners = CornerCells::new(&corners, false, mitred_inside * largest + 2.0, MITER_LIMIT, w, h);
        }
    }
    // The letter a pixel belongs to: itself inside one, else the nearest.
    let own = |i: usize| -> Option<usize> {
        if !labelled {
            return None;
        }
        let from = if inside[i] != 0 { i as i64 } else { outer.as_ref().map_or(-1, |f| i64::from(f.site[i])) };
        if from < 0 {
            return None;
        }
        match ids[from as usize] as usize {
            // A speck of an emoji's picture that its outline leaves out: with
            // the letter whose box is nearest.
            0 => {
                let (x, y) = ((from as usize % w) as f64 + 0.5, (from as usize / w) as f64 + 0.5);
                let off = |b: Box4| (b[0] - x).max(x - b[2]).max(0.0).hypot((b[1] - y).max(y - b[3]).max(0.0));
                (0..letters.len()).min_by(|&a, &b| off(box_of(&letters[a])).total_cmp(&off(box_of(&letters[b]))))
            }
            n => Some(n - 1).filter(|&k| k < letters.len()),
        }
    };
    // The field's distance, or -- where an edge of one of `edges` passes
    // through the pixel -- the distance to the outlines themselves (half a
    // pixel past the outline, as the field measures).
    let measured = |field: &SiteField, edges: &[f32], i: usize, x: usize, y: usize, grow: f32| -> f32 {
        let coarse = field.distance[i];
        if pieces.is_empty() {
            return coarse;
        }
        if !edges.iter().any(|&width| {
            let off = coarse - width * grow;
            (-1.5..=1.1).contains(&off)
        }) {
            return coarse;
        }
        let exact = pieces.nearest_in_ring(x as f32 + 0.5, y as f32 + 0.5, coarse - 1.1, coarse + 0.45) + 0.5;
        if (exact - coarse).abs() <= 2.0 {
            exact
        } else {
            coarse
        }
    };
    // A Miter join only reaches past where a round one does.
    let narrowest = |side: fn(&Band) -> f32| bands.iter().filter(|b| b.mitred && side(b) > 0.0).fold(1e30f32, |a, b| a.min(side(b)));
    let narrowest_outside = narrowest(|b| b.outside);
    let narrowest_inside = narrowest(|b| b.inside);
    // One pixel, straight colour in and out; false where nothing reaches it.
    let shade = |i: usize, x: usize, y: usize, rgb: &mut [f32; 3], a: &mut f32| -> bool {
        let letter = a.clamp(0.0, 1.0);
        let owner = own(i);
        let grow = owner.map_or(1.0, |k| pass.size[k] as f32);
        let show = owner.map_or(1.0, |k| pass.opacity[k].clamp(0.0, 1.0) as f32);
        // An opaque letter pixel with nothing drawn over it.
        if letter >= 1.0 && !pass.stroke_only && inner.is_none() {
            *a = show;
            return true;
        }
        let (mut out_round, mut out_mitred, mut in_round, mut in_mitred) = (1e6f32, 1e6f32, 1e6f32, 1e6f32);
        if let Some(out) = &outer {
            let coarse = out.distance[i];
            let mitre = if out_corners.is_empty() || coarse < narrowest_outside * grow - 1.5 { 1e30 } else { out_corners.at(x, y, MITER_LIMIT) };
            // Past every outside stroke and none of the letters: nothing.
            if letter <= 0.0 && coarse.min(mitre) > outside_most * grow + 2.5 {
                return false;
            }
            out_round = if inside[i] != 0 { coarse } else { measured(out, &outside_edges, i, x, y, grow) };
            out_mitred = out_round.min(mitre);
        } else if letter <= 0.0 {
            return false;
        }
        if let Some(field) = &inner {
            let inward = field.distance[i];
            in_round = if inside[i] != 0 { measured(field, &inside_edges, i, x, y, grow) } else { inward };
            in_mitred = if in_corners.is_empty() || inward < narrowest_inside * grow - 1.5 { in_round } else { in_round.min(in_corners.at(x, y, MITER_LIMIT)) };
        }
        let mut c = [0f32; 4];
        let mut over = |s: [f32; 3], sa: f32| {
            if sa <= 0.0 {
                return;
            }
            // Opaque on top, or nothing under it: it, as it is.
            if sa >= 1.0 || c[3] <= 0.0 {
                c = [s[0], s[1], s[2], sa.min(1.0)];
                return;
            }
            let next = sa + c[3] * (1.0 - sa);
            if next <= 0.0 {
                return;
            }
            let k = 1.0 / next;
            for n in 0..3 {
                c[n] = (s[n] * sa + c[n] * c[3] * (1.0 - sa)) * k;
            }
            c[3] = next;
        };
        // Outside bands, widest first, each narrower one restoring the band
        // inside it; under the letters, which cover them next.
        if outer.is_some() {
            for band in bands.iter().rev().filter(|b| b.outside > 0.0) {
                let distance = if band.mitred { out_mitred } else { out_round };
                let cover = (band.outside * grow + 0.5 - distance).clamp(0.0, 1.0);
                over([band.rgba[0], band.rgba[1], band.rgba[2]], cover * band.rgba[3] * if pass.stroke_only { 1.0 - letter } else { 1.0 });
            }
        }
        if !pass.stroke_only {
            over(*rgb, letter);
        }
        // Inside bands on top, held to the letters' own coverage.
        if inner.is_some() {
            for band in bands.iter().rev().filter(|b| b.inside > 0.0) {
                let distance = if band.mitred { in_mitred } else { in_round };
                let mut cover = (band.inside * grow + 0.5 - distance).clamp(0.0, 1.0) * letter;
                // A Center stroke on the edge's own smoothed pixels: its outer
                // half's share makes up what the inner half leaves.
                if band.outside > 0.0 && letter > 0.0 && letter < 1.0 && outer.is_some() {
                    let beyond = if band.mitred { out_mitred } else { out_round };
                    cover += (band.outside * grow + 0.5 - beyond).clamp(0.0, 1.0) * (1.0 - letter);
                }
                over([band.rgba[0], band.rgba[1], band.rgba[2]], cover.min(1.0) * band.rgba[3]);
            }
        }
        *rgb = [c[0], c[1], c[2]];
        *a = c[3] * show;
        true
    };
    if let Some(owners) = owners {
        owners.clear();
        if labelled && letters.len() < 65535 {
            owners.resize(full_w * full_h, 0);
            for y in 0..h {
                for x in 0..w {
                    owners[(area[1] + y) * full_w + area[0] + x] = own(y * w + x).map_or(0, |k| k as u16 + 1);
                }
            }
        }
    }
    // An opaque letter pixel with nothing over it stays as it is.
    let letters_on_top = inner.is_none() && !pass.stroke_only && !labelled;
    let stride = full_w * 4;
    let data = pix.data_mut();
    // (Several strokes to a pixel, each with its corners.)
    share::each_row(&mut data[area[1] * stride..(area[1] + h) * stride], stride, 8 * w, |y, row| {
        for x in 0..w {
            let pixel = &mut row[(area[0] + x) * 4..(area[0] + x) * 4 + 4];
            let alpha = pixel[3];
            if alpha == 255 && letters_on_top {
                continue;
            }
            let mut a = f32::from(alpha) / 255.0;
            let mut rgb = [0f32; 3];
            if alpha != 0 {
                let k = 1.0 / f32::from(alpha);
                rgb = [f32::from(pixel[0]) * k, f32::from(pixel[1]) * k, f32::from(pixel[2]) * k];
            }
            if !shade(y * w + x, x, y, &mut rgb, &mut a) {
                continue;
            }
            let scaled = a.clamp(0.0, 1.0) * 255.0;
            for n in 0..3 {
                pixel[n] = (rgb[n].clamp(0.0, 1.0) * scaled + 0.5) as u8;
            }
            pixel[3] = (scaled + 0.5) as u8;
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use tiny_skia::PathBuilder;
    use wavy_core::project::Color;

    fn square(x: f32, y: f32, side: f32) -> Path {
        let mut pb = PathBuilder::new();
        pb.move_to(x, y);
        pb.line_to(x + side, y);
        pb.line_to(x + side, y + side);
        pb.line_to(x, y + side);
        pb.close();
        pb.finish().unwrap()
    }

    fn filled(path: &Path) -> Pixmap {
        let mut pix = Pixmap::new(80, 80).unwrap();
        let mut paint = Paint::default();
        paint.set_color_rgba8(255, 255, 255, 255);
        paint.anti_alias = true;
        pix.fill_path(path, &paint, FillRule::Winding, Sk::identity(), None);
        pix
    }

    fn red(width: f64, mode: i32, join: i32) -> TextStroke {
        TextStroke { width, color: Color { valid: true, alpha: 65535, red: 65535, green: 0, blue: 0 }, mode, join }
    }

    fn pass(pix: &mut Pixmap, letter: &Path, strokes: &[TextStroke], stroke_only: bool) {
        let letters = [letter.clone()];
        let p = StrokePass { strokes, scale: 1.0, letters: &letters, stroke_only, opacity: &[], size: &[] };
        stroke_pass(pix, &p, None);
    }

    fn at(pix: &Pixmap, x: u32, y: u32) -> [u8; 4] {
        let p = pix.pixel(x, y).unwrap();
        [p.red(), p.green(), p.blue(), p.alpha()]
    }

    #[test]
    fn an_outside_stroke_keeps_its_corners_sharp_or_round() {
        let letter = square(30.0, 30.0, 20.0);
        let mut miter = filled(&letter);
        pass(&mut miter, &letter, &[red(8.0, 1, 0)], false);
        // Beside the letter, red to its width; the letter itself white.
        assert_eq!(at(&miter, 26, 40), [255, 0, 0, 255]);
        assert_eq!(at(&miter, 40, 40), [255, 255, 255, 255]);
        assert_eq!(at(&miter, 20, 40)[3], 0);
        // The corner of a Miter stroke reaches into the square round it.
        assert_eq!(at(&miter, 23, 23), [255, 0, 0, 255]);
        let mut round = filled(&letter);
        pass(&mut round, &letter, &[red(8.0, 1, 1)], false);
        assert_eq!(at(&round, 26, 40), [255, 0, 0, 255]);
        assert_eq!(at(&round, 23, 23)[3], 0, "a round corner stops at the width");
    }

    #[test]
    fn an_inside_stroke_stays_in_the_letter_and_stroke_only_leaves_it_out() {
        let letter = square(30.0, 30.0, 20.0);
        let mut inside = filled(&letter);
        pass(&mut inside, &letter, &[red(4.0, 0, 0)], false);
        assert_eq!(at(&inside, 31, 40), [255, 0, 0, 255]);
        assert_eq!(at(&inside, 40, 40), [255, 255, 255, 255]);
        assert_eq!(at(&inside, 28, 40)[3], 0);
        let mut only = filled(&letter);
        pass(&mut only, &letter, &[red(4.0, 1, 0)], true);
        assert_eq!(at(&only, 27, 40), [255, 0, 0, 255]);
        assert_eq!(at(&only, 40, 40)[3], 0, "the letter is left out");
    }

    #[test]
    fn strokes_stack_outwards_and_an_animated_letter_fades_with_its_own() {
        let letters = [square(10.0, 30.0, 10.0), square(50.0, 30.0, 10.0)];
        let mut pix = filled(&letters[0]);
        let mut paint = Paint::default();
        paint.set_color_rgba8(255, 255, 255, 255);
        pix.fill_path(&letters[1], &paint, FillRule::Winding, Sk::identity(), None);
        let green = TextStroke { width: 3.0, color: Color { valid: true, alpha: 65535, red: 0, green: 65535, blue: 0 }, mode: 1, join: 1 };
        let strokes = [red(3.0, 1, 1), green];
        let mut owners = Vec::new();
        let p = StrokePass { strokes: &strokes, scale: 1.0, letters: &letters, stroke_only: false, opacity: &[1.0, 0.5], size: &[1.0, 1.0] };
        stroke_pass(&mut pix, &p, Some(&mut owners));
        assert_eq!(at(&pix, 8, 35), [255, 0, 0, 255]);
        assert_eq!(at(&pix, 5, 35), [0, 255, 0, 255]);
        let faded = at(&pix, 48, 35);
        assert!((126..=129).contains(&faded[3]), "{faded:?}");
        assert_eq!(owners[35 * 80 + 8], 1);
        assert_eq!(owners[35 * 80 + 48], 2);
    }

    // textStrokeStackPass's own checks, ported: the same numbers.
    fn canvas(side: u32) -> Pixmap {
        Pixmap::new(side, side).unwrap()
    }

    fn paint(pix: &mut Pixmap, path: &Path, rule: FillRule, rgb: [u8; 3]) {
        let mut paint = Paint::default();
        paint.set_color_rgba8(rgb[0], rgb[1], rgb[2], 255);
        paint.anti_alias = true;
        pix.fill_path(path, &paint, rule, Sk::identity(), None);
    }

    fn polygon(points: &[(f32, f32)]) -> Path {
        let mut pb = PathBuilder::new();
        pb.move_to(points[0].0, points[0].1);
        for p in &points[1..] {
            pb.line_to(p.0, p.1);
        }
        pb.close();
        pb.finish().unwrap()
    }

    fn stroked(pix: &mut Pixmap, letters: &[Path], strokes: &[TextStroke], scale: f64) {
        stroke_pass(pix, &StrokePass { strokes, scale, letters, stroke_only: false, opacity: &[], size: &[] }, None);
    }

    fn black(width: f64, mode: i32, join: i32) -> TextStroke {
        TextStroke { width, color: Color { valid: true, alpha: 65535, red: 0, green: 0, blue: 0 }, mode, join }
    }

    fn alpha(pix: &Pixmap, x: u32, y: u32) -> f32 {
        f32::from(at(pix, x, y)[3]) / 255.0
    }

    #[test]
    fn a_round_stroke_rounds_a_corner_and_a_miter_stroke_keeps_it_square() {
        let outline = square(80.0, 80.0, 40.0);
        let mut round = canvas(200);
        paint(&mut round, &outline, FillRule::Winding, [255; 3]);
        let mut sharp = round.clone();
        let mut unknown = round.clone();
        stroked(&mut round, std::slice::from_ref(&outline), &[black(20.0, 1, 1)], 1.0);
        assert!(alpha(&round, 135, 100) >= 0.95, "a stroke reaches its full width out from a straight edge");
        assert!(alpha(&round, 145, 100) <= 0.05, "and no further");
        assert!(alpha(&round, 135, 64) <= 0.05, "a Round stroke is round at a corner");
        assert!(alpha(&round, 131, 68) >= 0.95, "while covering everything within its width of it");

        stroked(&mut sharp, std::slice::from_ref(&outline), &[black(20.0, 1, 0)], 1.0);
        assert!(alpha(&sharp, 135, 64) >= 0.95 && alpha(&sharp, 138, 61) >= 0.95, "a Miter stroke fills the square corner: {}", alpha(&sharp, 138, 61));
        assert!(alpha(&sharp, 145, 70) <= 0.05 && alpha(&sharp, 130, 55) <= 0.05 && alpha(&sharp, 143, 57) <= 0.05, "and stops at its width from each edge");
        assert!(alpha(&sharp, 135, 100) >= 0.95 && alpha(&sharp, 145, 100) <= 0.05, "along a straight edge it is the Round stroke");

        // Without outlines there are no corners to know about: drawn round.
        stroked(&mut unknown, &[], &[black(20.0, 1, 0)], 1.0);
        assert!(alpha(&unknown, 135, 64) <= 0.05, "a Miter stroke with no outlines falls back to round");
    }

    #[test]
    fn a_strokes_edge_is_the_outlines_own_all_round_a_curve() {
        let mut worst = 0f32;
        for radius in [60.0f32, 60.25, 60.6] {
            let (cx, cy) = (150.3f32, 150.7f32);
            let circle = PathBuilder::from_circle(cx, cy, radius).unwrap();
            let mut disc = canvas(300);
            paint(&mut disc, &circle, FillRule::Winding, [255; 3]);
            stroked(&mut disc, std::slice::from_ref(&circle), &[black(40.0, 1, 1)], 1.0);
            for y in 0..300 {
                for x in 0..300 {
                    let reach = radius + 40.0 - (x as f32 + 0.5 - cx).hypot(y as f32 + 0.5 - cy);
                    if (-1.5..=2.5).contains(&reach) {
                        worst = worst.max((alpha(&disc, x, y) - reach.clamp(0.0, 1.0)).abs());
                    }
                }
            }
        }
        assert!(worst <= 0.05, "off by {worst} of a pixel");
    }

    #[test]
    fn an_inner_corner_is_square_inside_a_miter_stroke() {
        let ell = polygon(&[(40.0, 40.0), (80.0, 40.0), (80.0, 120.0), (160.0, 120.0), (160.0, 160.0), (40.0, 160.0)]);
        let inside = |join: i32| {
            let mut pix = canvas(200);
            paint(&mut pix, &ell, FillRule::Winding, [255; 3]);
            stroked(&mut pix, std::slice::from_ref(&ell), &[red(10.0, 0, join)], 1.0);
            pix
        };
        let (mitred, round) = (inside(0), inside(1));
        let corner = at(&mitred, 71, 128);
        assert!(corner[0] >= 200 && corner[1] <= 60, "an inside Miter stroke keeps the inner corner square: {corner:?}");
        assert!(at(&round, 71, 128)[1] >= 200, "and an inside Round stroke rounds it");
        assert!(alpha(&mitred, 90, 110) <= 0.05, "neither reaches outside the letter");
        assert!(at(&mitred, 60, 60)[1] >= 200, "or into the middle of its stem");
    }

    #[test]
    fn a_very_sharp_point_is_cut_at_the_miter_limit_and_a_ring_has_no_holes() {
        let half = (10.0f32).to_radians().tan() * 200.0;
        let spike = polygon(&[(150.0, 60.0), (150.0 - half, 260.0), (150.0 + half, 260.0)]);
        let mut point = canvas(300);
        paint(&mut point, &spike, FillRule::Winding, [255; 3]);
        stroked(&mut point, std::slice::from_ref(&spike), &[black(10.0, 1, 0)], 1.0);
        assert!(alpha(&point, 150, 25) >= 0.95, "a Miter stroke carries a sharp point on: {}", alpha(&point, 150, 25));
        assert!(alpha(&point, 150, 15) <= 0.05, "and cuts it off at the miter limit: {}", alpha(&point, 150, 15));

        let band = {
            let mut pb = PathBuilder::new();
            pb.push_circle(120.0, 120.0, 40.0);
            pb.push_circle(120.0, 120.0, 25.0);
            pb.finish().unwrap()
        };
        let mut ring = canvas(240);
        paint(&mut ring, &band, FillRule::EvenOdd, [255; 3]);
        stroked(&mut ring, std::slice::from_ref(&band), &[black(20.0, 1, 0)], 1.0);
        let mut gaps = 0;
        for step in 0..24 {
            let angle = step as f64 * std::f64::consts::PI / 12.0;
            for radius in [44.0, 50.0, 56.0] {
                let (x, y) = ((120.0 + radius * angle.cos()).round() as u32, (120.0 + radius * angle.sin()).round() as u32);
                gaps += i32::from(alpha(&ring, x, y) < 0.95);
            }
        }
        assert_eq!(gaps, 0, "a stroke round a ring has no holes in it");
        assert!(alpha(&ring, 120, 120) <= 0.05, "it stops short inside the hole");
        assert!(alpha(&ring, 135, 120) >= 0.95, "and fills the part of the hole within reach");
    }

    #[test]
    fn a_stack_sits_outward_and_letters_keep_their_colours() {
        let outline = square(80.0, 80.0, 40.0);
        let mut stack = canvas(200);
        paint(&mut stack, &outline, FillRule::Winding, [255; 3]);
        let blue = TextStroke { width: 10.0, color: Color { valid: true, alpha: 65535, red: 0, green: 0, blue: 65535 }, mode: 1, join: 0 };
        stroked(&mut stack, &[], &[red(10.0, 1, 0), blue], 1.0);
        let (near, far) = (at(&stack, 125, 100), at(&stack, 135, 100));
        assert!(near[0] >= 200 && near[2] <= 50, "the first stroke sits against the shape: {near:?}");
        assert!(far[2] >= 200 && far[0] <= 50, "and the second beyond it: {far:?}");

        let inner = square(60.0, 60.0, 80.0);
        let mut pix = canvas(200);
        paint(&mut pix, &inner, FillRule::Winding, [255; 3]);
        stroked(&mut pix, &[], &[red(8.0, 0, 0)], 1.0);
        let edge = at(&pix, 64, 100);
        assert!(edge[0] >= 200 && edge[1] <= 60, "an inside stroke lines the inside edge: {edge:?}");
        assert!(at(&pix, 100, 100)[1] >= 200, "and leaves the middle alone");
        assert!(alpha(&pix, 56, 100) <= 0.05, "nothing outside the shape");

        let mut rich = canvas(200);
        paint(&mut rich, &polygon(&[(60.0, 80.0), (100.0, 80.0), (100.0, 120.0), (60.0, 120.0)]), FillRule::Winding, [255, 0, 0]);
        paint(&mut rich, &polygon(&[(100.0, 80.0), (140.0, 80.0), (140.0, 120.0), (100.0, 120.0)]), FillRule::Winding, [0, 255, 0]);
        stroked(&mut rich, &[], &[black(6.0, 1, 0)], 1.0);
        assert!(at(&rich, 75, 100)[0] >= 200 && at(&rich, 125, 100)[1] >= 200, "a stroke leaves each letter the colour it was");
    }

    #[test]
    fn a_faded_letter_keeps_its_stroke_and_widths_scale_with_the_raster() {
        let outline = square(80.0, 80.0, 40.0);
        let mut faint = canvas(200);
        paint(&mut faint, &outline, FillRule::Winding, [255; 3]);
        let letters = [outline.clone()];
        let strokes = [black(10.0, 1, 0)];
        stroke_pass(&mut faint, &StrokePass { strokes: &strokes, scale: 1.0, letters: &letters, stroke_only: false, opacity: &[0.3], size: &[1.0] }, None);
        assert!((alpha(&faint, 125, 100) - 0.3).abs() <= 0.05, "a faded letter keeps its stroke, faded with it: {}", alpha(&faint, 125, 100));
        assert!((alpha(&faint, 100, 100) - 0.3).abs() <= 0.05, "and its own fill faded the same");

        let mut doubled = canvas(200);
        paint(&mut doubled, &outline, FillRule::Winding, [255; 3]);
        stroked(&mut doubled, &[], &strokes, 2.0);
        assert!(alpha(&doubled, 135, 100) >= 0.95 && alpha(&doubled, 145, 100) <= 0.05, "a stroke scales with the raster it is drawn into");
    }
}
