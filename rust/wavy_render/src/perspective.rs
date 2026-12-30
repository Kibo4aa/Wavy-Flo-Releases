//! Curves seen in perspective.
//!
//! A curve of an outline is told by its two ends and one or two points that lead it from the
//! one to the other. Moved, turned or stretched, those points tell the moved curve. Put
//! through a plane seen in space they do not: what is nearer takes a larger part of it, and
//! the curve they would tell strays from where the true one goes -- by a whole pixel on an
//! arch close to the camera, so that the line along it was drawn half as wide as it is, and
//! otherwise than the card has it, which cuts a curve into lines before it looks at it.
//!
//! So each curve is looked at where it goes. Mostly its own points are as good as right there,
//! and are kept. Where they are not it is led in and out as the true one is; and where one
//! curve cannot follow it, in two halves.

use tiny_skia::{Path, PathBuilder, PathSegment};
use wavy_core::project::transform::Transform;

use crate::Placed;

type P = (f64, f64);

/// How far a curve may stray from the true one, in pixels of the frame: a fifth of what
/// cutting it into lines may add to that (bands.rs).
const STRAYS: f64 = 0.02;

/// In so many halves of halves at the most: a curve that passes the eye has no end of them.
const HALVES: u32 = 10;

/// A path made where a layer goes, step by step.
pub(crate) struct Going<'a> {
    place: &'a Placed<'a>,
    seen: Option<Seen>,
    /// Where the contour began and where it is, before it is put anywhere.
    start: P,
    last: P,
    pub(crate) made: PathBuilder,
}

impl<'a> Going<'a> {
    pub(crate) fn by(place: &'a Placed<'a>) -> Going<'a> {
        Going { place, seen: (!place.is_affine()).then(|| Seen::by(place)), start: (0.0, 0.0), last: (0.0, 0.0), made: PathBuilder::new() }
    }

    pub(crate) fn move_to(&mut self, p: P) {
        self.place.move_to(&mut self.made, p.0, p.1);
        (self.start, self.last) = (p, p);
    }

    pub(crate) fn line_to(&mut self, p: P) {
        self.place.line_to(&mut self.made, p.0, p.1);
        self.last = p;
    }

    pub(crate) fn quad_to(&mut self, by: P, p: P) {
        let from = std::mem::replace(&mut self.last, p);
        let made = &mut self.made;
        let told = self.seen.as_ref().map_or(Told::AsItWas, |s| s.quad([from, by, p], &mut |a, b, p| cubic_onto(made, a, b, p)));
        if told == Told::AsItWas {
            self.place.quad_to(&mut self.made, by.0, by.1, p.0, p.1);
        }
    }

    pub(crate) fn cubic_to(&mut self, one: P, two: P, p: P) {
        let from = std::mem::replace(&mut self.last, p);
        let made = &mut self.made;
        let told = self.seen.as_ref().map_or(Told::AsItWas, |s| s.cubic([from, one, two, p], &mut |a, b, p| cubic_onto(made, a, b, p)));
        if told == Told::AsItWas {
            self.place.cubic_to(&mut self.made, one.0, one.1, two.0, two.1, p.0, p.1);
        }
    }

    pub(crate) fn close(&mut self) {
        self.made.close();
        self.last = self.start;
    }
}

fn cubic_onto(made: &mut PathBuilder, a: P, b: P, p: P) {
    made.cubic_to(a.0 as f32, a.1 as f32, b.0 as f32, b.1 as f32, p.0 as f32, p.1 as f32);
}

/// Whether the points of a path put through `place` tell all of its curves well enough.
pub(crate) fn tells(path: &Path, place: &Placed) -> bool {
    let seen = Seen::by(place);
    let of = |p: tiny_skia::Point| (f64::from(p.x), f64::from(p.y));
    let (mut start, mut last) = ((0.0, 0.0), (0.0, 0.0));
    path.segments().all(|segment| match segment {
        PathSegment::MoveTo(p) => {
            (start, last) = (of(p), of(p));
            true
        }
        PathSegment::LineTo(p) => {
            last = of(p);
            true
        }
        PathSegment::QuadTo(c, p) => {
            let from = std::mem::replace(&mut last, of(p));
            seen.strays_quad([from, of(c), last].map(|p| seen.far(p))) != Some(true)
        }
        PathSegment::CubicTo(a, b, p) => {
            let from = std::mem::replace(&mut last, of(p));
            seen.strays_cubic([from, of(a), of(b), last].map(|p| seen.far(p))) != Some(true)
        }
        PathSegment::Close => {
            last = start;
            true
        }
    })
}

/// How much larger than it is what lies along `path` is seen through the plane, before the
/// frame's own scale: where that is nearly the same all along it, and the same across as down.
pub(crate) fn evenly(path: &Path, place: &Placed) -> Option<f64> {
    let seen = Seen::by(place);
    let [[a, b, _], [d, e, _], [g, h, _]] = seen.m;
    let o = path.bounds();
    let corners = [(o.left(), o.top()), (o.right(), o.top()), (o.left(), o.bottom()), (o.right(), o.bottom())];
    let far = corners.map(|(x, y)| seen.far((f64::from(x), f64::from(y))));
    if !in_front(&far) {
        return None;
    }
    let (mut least, mut most) = (f64::MAX, 0.0f64);
    for p in far {
        let (x, y) = at(p);
        // How far a step across goes there, and one down: the longest and the shortest any
        // step comes out.
        let [a, b, d, e] = [a - x * g, b - x * h, d - y * g, e - y * h].map(|v| v / p[2]);
        let (whole, turned) = (a * a + b * b + d * d + e * e, (a * e - b * d).abs());
        let (sum, between) = ((whole + 2.0 * turned).sqrt(), (whole - 2.0 * turned).max(0.0).sqrt());
        (least, most) = (least.min((sum - between) * 0.5), most.max((sum + between) * 0.5));
    }
    (most <= 1.1 * least).then(|| (least * most).sqrt())
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Told {
    /// Its own points put through the plane tell it (or some of it is not in front: then it
    /// is put there point by point, as it always was).
    AsItWas,
    /// It has been told in parts.
    InParts,
}

/// What a plane is seen by.
struct Seen {
    m: [[f64; 3]; 3],
    /// How far a curve may stray where it is seen, before the frame's own scale.
    strays: f64,
}

/// A place before it is divided by how far off it is.
type Far = [f64; 3];

fn middle(a: Far, b: Far) -> Far {
    [0, 1, 2].map(|k| (a[k] + b[k]) * 0.5)
}

fn at(p: Far) -> P {
    (p[0] / p[2], p[1] / p[2])
}

impl Seen {
    fn by(place: &Placed) -> Seen {
        let (w, v): (&Transform, _) = (place.world, place.view);
        let scale = f64::from(v.sx).hypot(f64::from(v.ky)).max(f64::from(v.kx).hypot(f64::from(v.sy)));
        Seen { m: [[w.m11(), w.m21(), w.dx()], [w.m12(), w.m22(), w.dy()], [w.m13(), w.m23(), w.m33()]], strays: STRAYS / scale.max(1e-9) }
    }

    fn far(&self, (x, y): P) -> Far {
        self.m.map(|[a, b, c]| a * x + b * y + c)
    }

    /// Whether a curve told by its own points put through the plane strays from the true
    /// one; None where some of it is not in front.
    fn strays_cubic(&self, far: [Far; 4]) -> Option<bool> {
        in_front(&far).then(|| self.strays(far.map(at), &cut(far)))
    }

    /// The same of a curve led by one point. (Half of its way is where the two are furthest
    /// apart.)
    fn strays_quad(&self, far: [Far; 3]) -> Option<bool> {
        in_front(&far).then(|| {
            let truly = at(middle(middle(far[0], far[1]), middle(far[1], far[2])));
            let [a, b, c] = far.map(at);
            let off = ((a.0 + 2.0 * b.0 + c.0) * 0.25 - truly.0).hypot((a.1 + 2.0 * b.1 + c.1) * 0.25 - truly.1);
            off > self.strays
        })
    }

    /// The curve from the first of the points by the next two to the last as it is seen: each
    /// part of it told to `part` by the points that lead it and its end.
    fn cubic(&self, points: [P; 4], part: &mut impl FnMut(P, P, P)) -> Told {
        let far = points.map(|p| self.far(p));
        if self.strays_cubic(far) != Some(true) {
            return Told::AsItWas;
        }
        self.halved(far, HALVES, part);
        Told::InParts
    }

    fn quad(&self, [from, by, to]: [P; 3], part: &mut impl FnMut(P, P, P)) -> Told {
        if self.strays_quad([from, by, to].map(|p| self.far(p))) != Some(true) {
            return Told::AsItWas;
        }
        let toward = |end: P| (end.0 + (by.0 - end.0) * 2.0 / 3.0, end.1 + (by.1 - end.1) * 2.0 / 3.0);
        self.halved([from, toward(from), toward(to), to].map(|p| self.far(p)), HALVES, part);
        Told::InParts
    }

    fn halved(&self, far: [Far; 4], left: u32, part: &mut impl FnMut(P, P, P)) {
        // Led in and out as it truly goes there.
        let [a, b, c, d] = far.map(at);
        let (more, less) = (far[1][2] / far[0][2], far[2][2] / far[3][2]);
        let one = (a.0 + (b.0 - a.0) * more, a.1 + (b.1 - a.1) * more);
        let two = (d.0 + (c.0 - d.0) * less, d.1 + (c.1 - d.1) * less);
        let cut = cut(far);
        if left == 0 || !self.strays([a, one, two, d], &cut) {
            return part(one, two, d);
        }
        self.halved(cut.first, left - 1, part);
        self.halved(cut.second, left - 1, part);
    }

    /// Whether the curve these points tell is, at a quarter, half and three quarters of its
    /// way, elsewhere than the true one. (Only further along it would be no harm, but where
    /// it turns back sharply, as a tail's end does.)
    fn strays(&self, [a, b, c, d]: [P; 4], cut: &Cut) -> bool {
        let half = at(cut.second[0]);
        [(0.25f64, half_of(&cut.first)), (0.5, half), (0.75, half_of(&cut.second))].into_iter().any(|(s, truly)| {
            let r = 1.0 - s;
            let of = |a: f64, b: f64, c: f64, d: f64| r * r * r * a + 3.0 * r * r * s * b + 3.0 * r * s * s * c + s * s * s * d;
            (of(a.0, b.0, c.0, d.0) - truly.0).hypot(of(a.1, b.1, c.1, d.1) - truly.1) > self.strays
        })
    }
}

/// Whether all of it lies before the eye. (As many come out on one side of it as on the
/// other: all of it behind is as good.)
fn in_front(far: &[Far]) -> bool {
    let ahead = far[0][2];
    far.iter().all(|p| p[2] * ahead > 0.0 && p[2].abs() > 1e-6 * ahead.abs() && p.iter().all(|v| v.is_finite()))
}

/// A curve's two halves.
struct Cut {
    first: [Far; 4],
    second: [Far; 4],
}

fn cut([a, b, c, d]: [Far; 4]) -> Cut {
    let (ab, bc, cd) = (middle(a, b), middle(b, c), middle(c, d));
    let (abc, bcd) = (middle(ab, bc), middle(bc, cd));
    let half = middle(abc, bcd);
    Cut { first: [a, ab, abc, half], second: [half, bcd, cd, d] }
}

/// Where a curve is half of its way.
fn half_of(&[a, b, c, d]: &[Far; 4]) -> P {
    let bc = middle(b, c);
    at(middle(middle(middle(a, b), bc), middle(bc, middle(c, d))))
}

#[cfg(test)]
mod tests {
    use super::*;
    use tiny_skia::Transform as Sk;

    /// How far `(x, y)` is from the nearest of `lines`.
    fn off(lines: &[[f32; 4]], (x, y): P) -> f64 {
        let to = |&[x0, y0, x1, y1]: &[f32; 4]| {
            let [x0, y0, x1, y1] = [x0, y0, x1, y1].map(f64::from);
            let (dx, dy) = (x1 - x0, y1 - y0);
            let s = (((x - x0) * dx + (y - y0) * dy) / (dx * dx + dy * dy).max(1e-12)).clamp(0.0, 1.0);
            (x0 + dx * s - x).hypot(y0 + dy * s - y)
        };
        lines.iter().map(to).fold(f64::INFINITY, f64::min)
    }

    /// An arch that stands close to the eye and turned well away from it: the film in which
    /// the line along it came out half as wide as it is.
    #[test]
    fn a_curve_goes_where_it_is_truly_seen() {
        let points = [[(-408.0, 860.0), (-408.0, 634.7), (-225.3, 452.0), (0.0, 452.0)], [(0.0, 452.0), (225.3, 452.0), (408.0, 634.7), (408.0, 860.0)]];
        let world = Transform::projective(0.05, 0.0, 0.0022, 0.0, 1.0, 0.0, 40.0, 0.0, 1.05);
        let view = Sk::from_row(1.5, 0.0, 0.0, 1.5, 300.0, -20.0);
        let place = Placed { world: &world, view };
        assert!(!place.is_affine());
        let truly = |[a, b, c, d]: [P; 4], s: f64| {
            let r = 1.0 - s;
            let of = |a: f64, b: f64, c: f64, d: f64| r * r * r * a + 3.0 * r * r * s * b + 3.0 * r * s * s * c + s * s * s * d;
            let (x, y) = world.map(of(a.0, b.0, c.0, d.0), of(a.1, b.1, c.1, d.1));
            (x * 1.5 + 300.0, y * 1.5 - 20.0)
        };
        // (Its points put through the plane, as it was: well off.)
        let mut before = PathBuilder::new();
        place.move_to(&mut before, points[0][0].0, points[0][0].1);
        let mut now = Going::by(&place);
        now.move_to(points[0][0]);
        // (And the same outline cut from a path of its own, as strokes are.)
        let mut flat = PathBuilder::new();
        flat.move_to(points[0][0].0 as f32, points[0][0].1 as f32);
        for [_, a, b, p] in points {
            place.cubic_to(&mut before, a.0, a.1, b.0, b.1, p.0, p.1);
            now.cubic_to(a, b, p);
            cubic_onto(&mut flat, a, b, p);
        }
        let lines = |path: PathBuilder| crate::crossings::lines_of(&path.finish().unwrap(), view).unwrap().each().collect::<Vec<_>>();
        let through = crate::crossings::lines_through(&flat.finish().unwrap(), &place).unwrap().each().collect::<Vec<_>>();
        let furthest = |lines: &[[f32; 4]]| points.iter().flat_map(|&c| (0..=400).map(move |k| truly(c, f64::from(k) / 400.0))).map(|p| off(lines, p)).fold(0.0, f64::max);
        let (before, now, through) = (furthest(&lines(before)), furthest(&lines(now.made)), furthest(&through));
        assert!(before > 1.0, "it was {before} off");
        assert!(now < 0.14 && through < 0.14, "{now}, {through} off");
    }

    /// The same of any curve, told by one point or by two, wherever it is seen from; and
    /// where its own points tell it there, it is put there by them as it always was.
    #[test]
    fn whatever_the_curve_and_wherever_it_is_seen_from() {
        let mut seed = 0x9E37_79B9_7F4A_7C15u64;
        let mut v = |far: f64| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed % 20_001) as f64 / 10_000.0 * far - far
        };
        let (mut kept, mut parted, mut worst) = (0, 0, 0.0f64);
        for round in 0..6000 {
            // (From nearly level to nearly on edge.)
            let near = [0.002, 0.0002, 0.000_02][round % 3];
            let world = Transform::projective(1.0 + v(0.6), v(0.5), v(near), v(0.5), 1.0 + v(0.6), v(near), v(200.0), v(90.0), 1.0 + v(0.3));
            let place = Placed { world: &world, view: Sk::identity() };
            let seen = Seen::by(&place);
            // (A letter's, or one as large as the frame.)
            let size = [300.0, 15.0][round / 3 % 2];
            let c = [(); 4].map(|()| (v(size), v(size)));
            let far = c.map(|p| seen.far(p));
            if place.is_affine() || !in_front(&far) || far.iter().any(|p| (p[2] / far[0][2] - 1.0).abs() > 0.8 || p[2] < 0.1) {
                continue;
            }
            for led in [1, 2] {
                let mut going = Going::by(&place);
                going.move_to(c[0]);
                let truly = |s: f64| {
                    let r = 1.0 - s;
                    let of = |a: f64, b: f64, c: f64, d: f64| match led {
                        1 => r * r * a + 2.0 * r * s * b + s * s * d,
                        _ => r * r * r * a + 3.0 * r * r * s * b + 3.0 * r * s * s * c + s * s * s * d,
                    };
                    world.map(of(c[0].0, c[1].0, c[2].0, c[3].0), of(c[0].1, c[1].1, c[2].1, c[3].1))
                };
                if led == 1 { going.quad_to(c[1], c[3]) } else { going.cubic_to(c[1], c[2], c[3]) }
                let Some(path) = going.made.finish() else { continue };
                if path.verbs().len() == 2 { kept += 1 } else { parted += 1 }
                let lines = crate::crossings::lines_of(&path, Sk::identity()).unwrap().each().collect::<Vec<_>>();
                for k in 0..=60 {
                    let p = truly(f64::from(k) / 60.0);
                    if p.0.abs() < 4000.0 && p.1.abs() < 4000.0 {
                        worst = worst.max(off(&lines, p));
                    }
                }
            }
        }
        println!("{kept} kept, {parted} in parts, {worst:.3} off at the most");
        assert!(kept > 1000 && parted > 1000, "{kept} kept, {parted} in parts");
        assert!(worst < 0.15, "{worst} off");
    }
}
