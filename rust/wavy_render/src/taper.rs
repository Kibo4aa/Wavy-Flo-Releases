//! Stroke Taper (engine.cpp's StrokeTaper, taperedStroke): a stroke narrowing
//! towards the ends of each path, as a pen lifted. Taper Start and Taper End
//! say over how much of the path's length the stroke grows from Start Width and
//! End Width to the whole of it, and the Eases how: 0 evenly, 100 along an S.

use tiny_skia::{Path, PathBuilder, PathSegment};
use wavy_core::project::frame::Frames;
use wavy_core::project::slot;

type P = (f64, f64);

fn clamp(v: f64, lo: f64, hi: f64) -> f64 {
    if v < lo {
        lo
    } else if hi < v {
        hi
    } else {
        v
    }
}

fn add(a: P, b: P) -> P {
    (a.0 + b.0, a.1 + b.1)
}

fn sub(a: P, b: P) -> P {
    (a.0 - b.0, a.1 - b.1)
}

fn mul(a: P, k: f64) -> P {
    (a.0 * k, a.1 * k)
}

fn apart(a: P, b: P) -> f64 {
    (a.0 - b.0).hypot(a.1 - b.1)
}

fn dot(a: P, b: P) -> f64 {
    a.0 * b.0 + a.1 * b.1
}

/// QPointF's ==.
fn same(a: P, b: P) -> bool {
    let near = |x: f64, y: f64| {
        if x == 0.0 || y == 0.0 {
            (x - y).abs() <= 1e-12
        } else {
            (x - y).abs() * 1e12 <= x.abs().min(y.abs())
        }
    };
    near(a.0, b.0) && near(a.1, b.1)
}

#[derive(Clone, Copy)]
pub(crate) struct Taper {
    start_length: f64,
    end_length: f64,
    start_width: f64,
    end_width: f64,
    start_ease: f64,
    end_ease: f64,
}

impl Taper {
    /// The layer's taper at its frame `t`; none while neither end both has a
    /// length and is narrower than the stroke.
    pub(crate) fn of(frames: &Frames, li: usize, t: f64) -> Option<Taper> {
        let share = |at: usize| clamp(crate::modifiers::drawn(frames, li, at, t), 0.0, 100.0) / 100.0;
        let taper = Taper {
            start_length: share(slot::SHAPE_TAPER_START_LENGTH),
            end_length: share(slot::SHAPE_TAPER_END_LENGTH),
            start_width: share(slot::SHAPE_TAPER_START_WIDTH),
            end_width: share(slot::SHAPE_TAPER_END_WIDTH),
            start_ease: share(slot::SHAPE_TAPER_START_EASE),
            end_ease: share(slot::SHAPE_TAPER_END_EASE),
        };
        (taper.starts() || taper.ends()).then_some(taper)
    }

    /// All it is, to be told from another by.
    pub(crate) fn numbers(&self) -> [f64; 6] {
        [self.start_length, self.end_length, self.start_width, self.end_width, self.start_ease, self.end_ease]
    }

    fn starts(&self) -> bool {
        self.start_length > 0.0 && self.start_width < 1.0
    }

    fn ends(&self) -> bool {
        self.end_length > 0.0 && self.end_width < 1.0
    }

    /// The share of the whole width the stroke has `along` a path `length` long.
    fn at(&self, along: f64, length: f64) -> f64 {
        let profile = |u: f64, ease: f64| {
            let u = clamp(u, 0.0, 1.0);
            u + ease * (u * u * (3.0 - 2.0 * u) - u)
        };
        let mut share: f64 = 1.0;
        if self.starts() && along < self.start_length * length {
            share = share.min(self.start_width + (1.0 - self.start_width) * profile(along / (self.start_length * length), self.start_ease));
        }
        let left = length - along;
        if self.ends() && left < self.end_length * length {
            share = share.min(self.end_width + (1.0 - self.end_width) * profile(left / (self.end_length * length), self.end_ease));
        }
        share
    }

    /// Whether the width can change anywhere from `from` to `to` along the path.
    fn changes(&self, from: f64, to: f64, length: f64) -> bool {
        (self.starts() && from < self.start_length * length) || (self.ends() && to > length - self.end_length * length)
    }
}

fn move_to(out: &mut PathBuilder, p: P) {
    out.move_to(p.0 as f32, p.1 as f32);
}

fn line_to(out: &mut PathBuilder, p: P) {
    out.line_to(p.0 as f32, p.1 as f32);
}

/// One side of a piece: its points, how far along the line each reaches, and
/// whether it is a plain one -- run out from a point of a straight run -- that
/// an inner corner may cut off.
#[derive(Default)]
struct Side {
    points: Vec<(P, f64, bool)>,
    /// Plain points up to here lie behind an inner corner.
    skip: f64,
}

/// The outline of a piece of a line, `points` with the half width `half` at
/// each (addTaperedPiece). Every piece is wound the same way.
fn piece(out: &mut PathBuilder, points: &[P], half: &[f64], round_cap: bool, step: f64) {
    let pi = 3.141592653589793;
    let n = points.len();
    if n == 0 {
        return;
    }
    if n == 1 {
        let h = half[0];
        if !round_cap || h <= 0.0 {
            return;
        }
        let steps = ((2.0 * pi * h / step).ceil() as i64).clamp(8, 128);
        move_to(out, add(points[0], (h, 0.0)));
        for k in 1..steps {
            let angle = 2.0 * pi * k as f64 / steps as f64;
            line_to(out, add(points[0], (h * angle.cos(), -h * angle.sin())));
        }
        out.close();
        return;
    }
    let mut along = vec![(0.0, 0.0); n - 1];
    let mut across = vec![(0.0, 0.0); n - 1];
    let mut at = vec![0.0; n];
    for i in 0..n - 1 {
        let d = sub(points[i + 1], points[i]);
        let len = d.0.hypot(d.1);
        along[i] = (d.0 / len, d.1 / len);
        across[i] = (-along[i].1, along[i].0);
        at[i + 1] = at[i] + len;
    }
    // Whether the line goes straight on at point i (1 .. n - 2).
    let straight = |i: usize| {
        let turn: f64 = along[i - 1].0 * along[i].1 - along[i - 1].1 * along[i].0;
        turn.abs() < 1e-12 && dot(along[i - 1], along[i]) > 0.0
    };
    // How far along the next bend after each point lies (or the end).
    let mut next_bend = vec![at[n - 1]; n];
    for i in (0..n - 1).rev() {
        next_bend[i] = if i + 1 < n - 1 && !straight(i + 1) { at[i + 1] } else { next_bend[i + 1] };
    }
    let mut sides = [Side { skip: -1.0, ..Side::default() }, Side { skip: -1.0, ..Side::default() }];
    sides[0].points.push((add(points[0], mul(across[0], half[0])), 0.0, false));
    sides[1].points.push((sub(points[0], mul(across[0], half[0])), 0.0, false));
    for i in 1..n - 1 {
        let (p, n0, n1, h) = (points[i], across[i - 1], across[i], half[i]);
        if straight(i) {
            if at[i] >= sides[0].skip {
                sides[0].points.push((add(p, mul(n1, h)), at[i], true));
            }
            if at[i] >= sides[1].skip {
                sides[1].points.push((sub(p, mul(n1, h)), at[i], true));
            }
            continue;
        }
        let middle = add(n0, n1);
        let middle_length = middle.0.hypot(middle.1);
        // Of the angle the line turns through.
        let cos_half = middle_length / 2.0;
        for (edge, sign) in sides.iter_mut().zip([1.0f64, -1.0]) {
            let inner = sign * dot(along[i], n0) > 0.0;
            if middle_length > 1e-9 {
                let mitre = add(p, mul(middle, sign * h / (cos_half * middle_length)));
                if inner {
                    // The corner's reach along the line, each way: the plain
                    // points within it are cut off behind it.
                    let reach = h * (1.0 - cos_half * cos_half).max(0.0).sqrt() / cos_half;
                    let mut keep = edge.points.len();
                    while keep > 1 && edge.points[keep - 1].2 && edge.points[keep - 1].1 > at[i] - reach {
                        keep -= 1;
                    }
                    if edge.points[keep - 1].1 <= at[i] - reach && at[i] + reach <= next_bend[i] {
                        edge.points.truncate(keep);
                        edge.points.push((mitre, at[i] + reach, false));
                        edge.skip = at[i] + reach;
                        continue;
                    }
                } else if cos_half >= 0.5 {
                    // A mitre no longer than twice the half width.
                    edge.points.push((mitre, at[i], false));
                    continue;
                }
            }
            edge.points.push((add(p, mul(n0, sign * h)), at[i], false));
            if inner {
                edge.points.push((p, at[i], false));
            }
            edge.points.push((add(p, mul(n1, sign * h)), at[i], false));
        }
    }
    let last = points[n - 1];
    let last_half = half[n - 1];
    sides[0].points.push((add(last, mul(across[n - 2], last_half)), at[n - 1], false));
    sides[1].points.push((sub(last, mul(across[n - 2], last_half)), at[n - 1], false));
    // A round cap: half a circle from one side to the other, round the end.
    let cap = |out: &mut PathBuilder, from: P, normal: P, forward: P, h: f64| {
        if !round_cap || h <= 0.0 {
            return;
        }
        let steps = ((pi * h / step).ceil() as i64).clamp(4, 64);
        for k in 1..steps {
            let angle = pi * k as f64 / steps as f64;
            line_to(out, add(add(from, mul(normal, h * angle.cos())), mul(forward, h * angle.sin())));
        }
    };
    move_to(out, sides[0].points[0].0);
    for p in &sides[0].points[1..] {
        line_to(out, p.0);
    }
    cap(out, last, across[n - 2], along[n - 2], last_half);
    for p in sides[1].points.iter().rev() {
        line_to(out, p.0);
    }
    cap(out, points[0], mul(across[0], -1.0), mul(along[0], -1.0), half[0]);
    out.close();
}

/// The corner where a closed line's end comes round to its start
/// (addSeamCorner).
fn seam_corner(out: &mut PathBuilder, at: P, into: P, on: P, in_half: f64, on_half: f64) {
    let turn = into.0 * on.1 - into.1 * on.0;
    if turn.abs() < 1e-12 {
        return;
    }
    let side = if turn > 0.0 { -1.0 } else { 1.0 };
    let from = add(at, mul((-into.1, into.0), side * in_half));
    let to = add(at, mul((-on.1, on.0), side * on_half));
    let mut corner = vec![at, from];
    let between = sub(to, from);
    let s = (between.0 * on.1 - between.1 * on.0) / turn;
    let mitre = add(from, mul(into, s));
    if s > 0.0 && apart(mitre, at) <= 2.0 * in_half.max(on_half) {
        corner.push(mitre);
    }
    corner.push(to);
    let mut area = 0.0;
    for i in 0..corner.len() {
        let (p, q) = (corner[i], corner[(i + 1) % corner.len()]);
        area += p.0 * q.1 - q.0 * p.1;
    }
    if area.abs() < 1e-12 {
        return;
    }
    if area > 0.0 {
        corner.reverse();
    }
    move_to(out, corner[0]);
    for &p in &corner[1..] {
        line_to(out, p);
    }
    out.close();
}

/// The subpaths of `path` as lines, each curve followed to within a tenth of a
/// step. A subpath that is no more than a place to start draws nothing.
fn lines(path: &Path, step: f64) -> Vec<Vec<P>> {
    let p = |q: tiny_skia::Point| (f64::from(q.x), f64::from(q.y));
    let mut all: Vec<Vec<P>> = Vec::new();
    let mut current: Vec<P> = Vec::new();
    let flush = |current: &mut Vec<P>, all: &mut Vec<Vec<P>>| {
        if current.len() > 1 {
            all.push(std::mem::take(current));
        }
        current.clear();
    };
    let cubic = |current: &mut Vec<P>, p1: P, p2: P, p3: P| {
        let Some(&p0) = current.last() else { return };
        let bend1 = add(sub(p0, mul(p1, 2.0)), p2);
        let bend2 = add(sub(p1, mul(p2, 2.0)), p3);
        let bend = bend1.0.hypot(bend1.1).max(bend2.0.hypot(bend2.1));
        let pieces = ((0.75 * bend / (0.1 * step)).sqrt().ceil() as i64).clamp(1, 1024);
        for k in 1..=pieces {
            let t = k as f64 / pieces as f64;
            let u = 1.0 - t;
            current.push(add(add(add(mul(p0, u * u * u), mul(p1, 3.0 * u * u * t)), mul(p2, 3.0 * u * t * t)), mul(p3, t * t * t)));
        }
    };
    for segment in path.segments() {
        match segment {
            PathSegment::MoveTo(a) => {
                flush(&mut current, &mut all);
                current.push(p(a));
            }
            PathSegment::LineTo(a) => current.push(p(a)),
            PathSegment::QuadTo(c, a) => {
                let Some(&p0) = current.last() else { continue };
                let (c, a) = (p(c), p(a));
                cubic(&mut current, add(p0, mul(sub(c, p0), 2.0 / 3.0)), add(a, mul(sub(c, a), 2.0 / 3.0)), a);
            }
            PathSegment::CubicTo(a, b, c) => cubic(&mut current, p(a), p(b), p(c)),
            PathSegment::Close => {
                if let (Some(&first), Some(&last)) = (current.first(), current.last()) {
                    if !same(first, last) {
                        current.push(first);
                    }
                }
            }
        }
    }
    flush(&mut current, &mut all);
    all
}

/// The stroke of `path`, `width` wide, narrowed by `taper` along each of its
/// subpaths and cut into dashes (`dash` long and `gap` apart, starting
/// `offset` into the pattern, afresh on each subpath); for the winding fill.
/// `step` is about a pixel of the picture in the path's own units.
#[allow(clippy::too_many_arguments)]
pub(crate) fn stroke(path: &Path, width: f64, taper: &Taper, round_cap: bool, dash: f64, gap: f64, offset: f64, step: f64) -> Option<Path> {
    if width <= 0.0 {
        return None;
    }
    let step = step.max(1e-4);
    let mut out = PathBuilder::new();
    for line in lines(path, step) {
        // Points that do not move along are no points of the line.
        let mut points: Vec<P> = Vec::new();
        for p in line {
            if points.last().is_none_or(|&q| apart(p, q) > 1e-9) {
                points.push(p);
            }
        }
        let Some(&first) = points.first() else { continue };
        // A line that ends where it starts is closed, as the stroker takes it
        // -- unless it is cut into dashes, each a line of its own.
        let closed_line = dash <= 0.0 && points.len() > 2 && same(points[points.len() - 1], first);
        let mut at = vec![0.0; points.len()];
        for i in 1..points.len() {
            at[i] = at[i - 1] + apart(points[i], points[i - 1]);
        }
        let length = at[at.len() - 1];
        // Where the width changes, points no further apart than a step.
        let fine_step = step.max(length / 20000.0);
        let mut fine: Vec<P> = Vec::new();
        let mut fine_at: Vec<f64> = Vec::new();
        for i in 0..points.len() {
            if i > 0 && taper.changes(at[i - 1], at[i], length) {
                let pieces = ((at[i] - at[i - 1]) / fine_step).ceil() as i64;
                for k in 1..pieces {
                    let t = k as f64 / pieces as f64;
                    fine.push(add(points[i - 1], mul(sub(points[i], points[i - 1]), t)));
                    fine_at.push(at[i - 1] + (at[i] - at[i - 1]) * t);
                }
            }
            fine.push(points[i]);
            fine_at.push(at[i]);
        }
        // What is drawn of the line: all of it, or its dashes.
        let mut spans: Vec<(f64, f64)> = Vec::new();
        if dash > 0.0 {
            let on = dash.max(0.01);
            let period = on + gap.max(0.01);
            let mut into = offset % period;
            if into < 0.0 {
                into += period;
            }
            let mut s = -into;
            while s <= length && spans.len() < 200000 {
                if s + on >= 0.0 {
                    spans.push((s.max(0.0), (s + on).min(length)));
                }
                s += period;
            }
        } else {
            spans.push((0.0, length));
        }
        // The point `s` along the line, on the piece from fine[i] onwards.
        let point_at = |s: f64, i: usize| {
            if i + 1 >= fine.len() {
                return fine[fine.len() - 1];
            }
            let run = fine_at[i + 1] - fine_at[i];
            let t = if run > 0.0 { clamp((s - fine_at[i]) / run, 0.0, 1.0) } else { 0.0 };
            add(fine[i], mul(sub(fine[i + 1], fine[i]), t))
        };
        let mut cursor = 0;
        for span in spans {
            let mut part: Vec<P> = Vec::new();
            let mut half: Vec<f64> = Vec::new();
            let mut put = |p: P, s: f64| {
                if part.last().is_some_and(|&q| apart(p, q) <= 1e-9) {
                    return;
                }
                part.push(p);
                half.push(width / 2.0 * taper.at(s, length));
            };
            while cursor + 1 < fine.len() && fine_at[cursor + 1] <= span.0 {
                cursor += 1;
            }
            put(point_at(span.0, cursor), span.0);
            let mut i = cursor + 1;
            while i < fine.len() && fine_at[i] < span.1 {
                put(fine[i], fine_at[i]);
                i += 1;
            }
            put(point_at(span.1, i - 1), span.1);
            piece(&mut out, &part, &half, round_cap && !closed_line, step);
            if closed_line && part.len() > 2 {
                let unit = |d: P| {
                    let len = d.0.hypot(d.1);
                    (d.0 / len, d.1 / len)
                };
                let n = part.len();
                seam_corner(&mut out, part[0], unit(sub(part[n - 1], part[n - 2])), unit(sub(part[1], part[0])), half[n - 1], half[0]);
            }
        }
    }
    out.finish()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn flat_line() -> Path {
        let mut b = PathBuilder::new();
        b.move_to(0.0, 0.0);
        b.line_to(100.0, 0.0);
        b.finish().expect("a line")
    }

    fn taper() -> Taper {
        Taper { start_length: 0.5, end_length: 0.0, start_width: 0.0, end_width: 1.0, start_ease: 0.0, end_ease: 0.0 }
    }

    #[test]
    fn the_width_grows_from_the_tip() {
        let t = taper();
        assert_eq!((t.at(0.0, 100.0), t.at(25.0, 100.0), t.at(50.0, 100.0), t.at(90.0, 100.0)), (0.0, 0.5, 1.0, 1.0));
        let out = stroke(&flat_line(), 20.0, &t, false, 0.0, 0.0, 0.0, 1.0).expect("an outline");
        let b = out.bounds();
        assert_eq!((b.left(), b.right(), b.top(), b.bottom()), (0.0, 100.0, -10.0, 10.0));
        // Dashes: one piece for each.
        let cut = stroke(&flat_line(), 20.0, &t, false, 20.0, 20.0, 0.0, 1.0).expect("dashes");
        assert_eq!(cut.segments().filter(|s| matches!(s, PathSegment::MoveTo(_))).count(), 3);
    }
}
