// ---- Outlines --------------------------------------------------------------------------
// What the cast is cut from: closed outlines of Bezier pieces, u to the right and v up,
// in units of their own. A bird is thirty feathers and a body; a fern is a stem and forty
// leaves. Each is laid where it goes by a function of the caller's (a wing bends, a stem
// sways), so the pieces are followed closely and only then made straight edges.
use std::f64::consts::PI;
use std::ffi::c_void;

use wavy_sdk::{Drawing, TakesOutline};

/// A corner of an outline, and the handles of the pieces that come to it and leave it,
/// counted from it.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Node {
    pub p: [f64; 2],
    pub come: [f64; 2],
    pub leave: [f64; 2],
}
pub(crate) type Outline = Vec<Node>;

pub(crate) fn corner(x: f64, y: f64) -> Node {
    Node { p: [x, y], come: [0.0; 2], leave: [0.0; 2] }
}

/// A feather, a leaf or a petal: `length` long from (x, y) the way `angle` points (radians,
/// anticlockwise from the right), `width` at its widest, a little past the middle. `tip`: 0
/// runs to a point, 1 ends round. `bend`: how far its tip is carried aside, in lengths.
pub(crate) fn feather(x: f64, y: f64, angle: f64, length: f64, width: f64, tip: f64, bend: f64) -> Outline {
    let (c, s) = (angle.cos(), angle.sin());
    let (l, w) = (length, width);
    let at = |u: f64, v: f64| {
        let v = v + if l.abs() > 1e-12 { bend * u * u / l } else { 0.0 };
        [x + u * c - v * s, y + u * s + v * c]
    };
    let nodes = [
        ([0.0, w * 0.18], [0.0, 0.0], [l * 0.2, w * 0.22]),
        ([l * 0.62, w * 0.5], [-l * 0.24, 0.0], [l * 0.22, 0.0]),
        ([l, 0.0], [-l * 0.02, w * 0.5 * tip], [-l * 0.02, -w * 0.5 * tip]),
        ([l * 0.62, -w * 0.5], [l * 0.22, 0.0], [-l * 0.24, 0.0]),
        ([0.0, -w * 0.18], [l * 0.2, -w * 0.22], [0.0, 0.0]),
    ];
    nodes
        .into_iter()
        .map(|(p, come, leave)| {
            let here = at(p[0], p[1]);
            let from = |h: [f64; 2]| {
                let there = at(p[0] + h[0], p[1] + h[1]);
                [there[0] - here[0], there[1] - here[1]]
            };
            Node { p: here, come: from(come), leave: from(leave) }
        })
        .collect()
}

/// A smooth outline through `points`; those in `corners` (by their number) stay sharp.
/// `pull`: how long the handles are, in distances to the next point.
pub(crate) fn smooth(points: &[[f64; 2]], corners: &[usize], pull: f64) -> Outline {
    let n = points.len();
    (0..n)
        .map(|i| {
            let (p, a, b) = (points[i], points[(i + n - 1) % n], points[(i + 1) % n]);
            if corners.contains(&i) {
                return corner(p[0], p[1]);
            }
            let way = [b[0] - a[0], b[1] - a[1]];
            let long = way[0].hypot(way[1]).max(1e-12);
            let (before, after) = ((p[0] - a[0]).hypot(p[1] - a[1]) * pull / long, (b[0] - p[0]).hypot(b[1] - p[1]) * pull / long);
            Node { p, come: [-way[0] * before, -way[1] * before], leave: [way[0] * after, way[1] * after] }
        })
        .collect()
}

/// A stem along `points`, `from` thick at the first and `to` at the last.
pub(crate) fn stem(points: &[[f64; 2]], from: f64, to: f64) -> Outline {
    blade(points, |t| from + (to - from) * t)
}

/// The same, as thick at each part of its way (0 to 1) as `thick` says.
pub(crate) fn blade(points: &[[f64; 2]], thick: impl Fn(f64) -> f64) -> Outline {
    let n = points.len();
    if n < 2 {
        return Vec::new();
    }
    let side = |i: usize, which: f64| {
        let (a, b, p) = (points[i.saturating_sub(1)], points[(i + 1).min(n - 1)], points[i]);
        let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
        let long = dx.hypot(dy).max(1e-12);
        let half = which * thick(i as f64 / (n - 1) as f64) / 2.0;
        [p[0] - dy / long * half, p[1] + dx / long * half]
    };
    let all: Vec<[f64; 2]> = (0..n).map(|i| side(i, 1.0)).chain((0..n).rev().map(|i| side(i, -1.0))).collect();
    smooth(&all, &[0, n - 1, n, 2 * n - 1], 0.34)
}

pub(crate) fn round(x: f64, y: f64, across: f64, up: f64) -> Outline {
    const K: f64 = 0.552_284_749_8;
    let (a, b) = (across, up);
    vec![
        Node { p: [x, y + b], come: [-a * K, 0.0], leave: [a * K, 0.0] },
        Node { p: [x + a, y], come: [0.0, b * K], leave: [0.0, -b * K] },
        Node { p: [x, y - b], come: [a * K, 0.0], leave: [-a * K, 0.0] },
        Node { p: [x - a, y], come: [0.0, -b * K], leave: [0.0, b * K] },
    ]
}

/// Where the cast stands on the layer: a unit is `size` pixels, turned by `turn` (radians,
/// clockwise as the layer's own turning is), about (x, y), and mirrored or not.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Stand {
    pub x: f64,
    pub y: f64,
    pub size: f64,
    pub turn: f64,
    pub mirrored: bool,
}
impl Stand {
    pub(crate) fn at(&self, u: f64, v: f64) -> [f64; 2] {
        let (c, s) = (self.turn.cos(), self.turn.sin());
        let (u, v) = (if self.mirrored { -u } else { u } * self.size, -v * self.size);
        [self.x + u * c - v * s, self.y + u * s + v * c]
    }
}

/// A straight piece of an outline, downwards on the picture; `way` is 1 where what the
/// outline goes round lies to its right, and -1 where it lies to its left.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Edge {
    pub x0: f32,
    pub y0: f32,
    pub x1: f32,
    pub y1: f32,
    pub way: f32,
}

/// Any number of outlines on the picture, all turning the same way round, so that where
/// they lie over one another they are one.
#[derive(Default)]
pub(crate) struct Shape {
    pub edges: Vec<Edge>,
    /// Left, top, right, bottom.
    pub bounds: Option<[f64; 4]>,
    /// The program that is told of them, as they are, instead of their being made edges.
    pub told: Option<Told>,
}

/// Whom outlines are told to (`Effect::draws`), and whether they are cut out.
#[derive(Clone, Copy)]
pub(crate) struct Told {
    pub host: *mut c_void,
    pub outline: TakesOutline,
    pub cuts: bool,
}

impl Shape {
    /// None of its own: each is told to the program.
    pub(crate) fn telling(drawing: &Drawing, cuts: bool) -> Option<Shape> {
        Some(Shape { told: Some(Told { host: drawing.host, outline: drawing.outline?, cuts }), ..Shape::default() })
    }

    /// `outline`, each of its places moved by `bent`, where `stand` puts it.
    pub(crate) fn add(&mut self, outline: &[Node], stand: &Stand, bent: impl Fn(f64, f64) -> [f64; 2]) {
        let n = outline.len();
        if n < 2 {
            return;
        }
        let place = |q: [f64; 2]| {
            let b = bent(q[0], q[1]);
            stand.at(b[0], b[1])
        };
        let mut points: Vec<[f64; 2]> = Vec::with_capacity(n * 8);
        for i in 0..n {
            let (a, b) = (&outline[i], &outline[(i + 1) % n]);
            let p1 = [a.p[0] + a.leave[0], a.p[1] + a.leave[1]];
            let p2 = [b.p[0] + b.come[0], b.p[1] + b.come[1]];
            let corners = [place(a.p), place(p1), place(p2), place(b.p)];
            // As many straight pieces as keep within a thirtieth of a pixel of the curve
            // (and a few of a straight one, which what moves it may bend).
            let off = |a: [f64; 2], b: [f64; 2], c: [f64; 2]| (a[0] - 2.0 * b[0] + c[0]).hypot(a[1] - 2.0 * b[1] + c[1]);
            let curved = off(corners[0], corners[1], corners[2]).max(off(corners[1], corners[2], corners[3]));
            if !curved.is_finite() {
                return;
            }
            let steps = ((curved * 0.75 * 30.0).sqrt().ceil() as usize + 1).clamp(3, 96);
            for k in 0..steps {
                let t = k as f64 / steps as f64;
                let r = 1.0 - t;
                let (c0, c1, c2, c3) = (r * r * r, 3.0 * r * r * t, 3.0 * r * t * t, t * t * t);
                points.push(place([
                    c0 * a.p[0] + c1 * p1[0] + c2 * p2[0] + c3 * b.p[0],
                    c0 * a.p[1] + c1 * p1[1] + c2 * p2[1] + c3 * b.p[1],
                ]));
            }
        }
        self.add_points(&points);
    }

    /// A closed outline of straight pieces, on the picture already.
    pub(crate) fn add_points(&mut self, points: &[[f64; 2]]) {
        let next = |i: usize| points[(i + 1) % points.len()];
        let area: f64 = points.iter().enumerate().map(|(i, p)| p[0] * next(i)[1] - next(i)[0] * p[1]).sum();
        if !area.is_finite() || area == 0.0 {
            return;
        }
        if let Some(told) = &self.told {
            // SAFETY: the program's own function, and so many corners of two numbers each.
            return unsafe { (told.outline)(told.host, points.as_ptr().cast(), points.len() as i32, i32::from(told.cuts)) };
        }
        // (Going round with the clock, its left side goes up.)
        let round = if area > 0.0 { -1.0 } else { 1.0 };
        for (i, p) in points.iter().enumerate() {
            let q = next(i);
            let b = self.bounds.get_or_insert([p[0], p[1], p[0], p[1]]);
            *b = [b[0].min(p[0]), b[1].min(p[1]), b[2].max(p[0]), b[3].max(p[1])];
            let (from, to, way) = if q[1] >= p[1] { (p, &q, round) } else { (&q, p, -round) };
            let edge = Edge { x0: from[0] as f32, y0: from[1] as f32, x1: to[0] as f32, y1: to[1] as f32, way };
            if edge.y1 > edge.y0 {
                self.edges.push(edge);
            }
        }
    }
}

pub(crate) fn radians(degrees: f64) -> f64 {
    degrees * PI / 180.0
}
