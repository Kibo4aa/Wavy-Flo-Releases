//! What an expression asks of the renderer, which the core cannot work out on
//! its own: a path's outline, the box a layer's content covers, and the colour
//! of its own picture round a point. The renderer installs itself here once
//! (wavy_render's expression services).

use std::sync::OnceLock;

use super::frame::Frames;

/// An outline as expressions see it: its points, and each one's handles going
/// in and out, relative to the point, in the layer's own coordinates.
#[derive(Clone, Debug, Default)]
pub struct Outline {
    pub points: Vec<(f64, f64)>,
    pub ins: Vec<(f64, f64)>,
    pub outs: Vec<(f64, f64)>,
    pub closed: bool,
}

/// What sampleImage() asks for.
#[derive(Clone, Copy, Debug)]
pub struct Sample {
    /// In the layer's own coordinates.
    pub at: (f64, f64),
    pub radius: (f64, f64),
    /// Through the layer's effects too.
    pub effects: bool,
    /// The Main's frame.
    pub frame: f64,
}

pub trait Services: Send + Sync {
    /// Layer `li`'s mask `mask` as it is at its own frame `t`, carried where
    /// Track Mask has carried it -- or, without one, a shape layer's own
    /// outline before its modifiers. The first contour only.
    fn outline(&self, frames: &Frames, li: usize, mask: Option<usize>, t: f64) -> Result<Outline, String>;
    /// sourceRectAtTime: left, top, width, height at the layer's own frame `t`.
    fn source_rect(&self, frames: &Frames, li: usize, t: f64, extents: bool) -> [f64; 4];
    /// sampleImage: [r, g, b, a], 0 to 1, unpremultiplied.
    fn sample(&self, frames: &Frames, li: usize, sample: Sample) -> [f64; 4];
}

static SERVICES: OnceLock<Box<dyn Services>> = OnceLock::new();

/// Installs the renderer's answers; the first one stays.
pub fn install(services: Box<dyn Services>) {
    let _ = SERVICES.set(services);
}

pub fn services() -> Option<&'static dyn Services> {
    SERVICES.get().map(|s| s.as_ref())
}

/// The point `share` of the way round an outline, measured along it as the eye
/// would, and the way the outline heads there as a vector one long. Straight
/// pieces are measured end to end; curved ones in 48 steps, and the point and
/// the way then worked out on the curve itself. None for no points.
pub fn walk(v: &Outline, share: f64) -> Option<((f64, f64), (f64, f64))> {
    let count = v.points.len();
    if count == 0 {
        return None;
    }
    let pieces = if v.closed { count } else { count - 1 };
    if pieces == 0 {
        return Some((v.points[0], (1.0, 0.0)));
    }
    type P = (f64, f64);
    let add = |a: P, b: P| (a.0 + b.0, a.1 + b.1);
    let sub = |a: P, b: P| (a.0 - b.0, a.1 - b.1);
    let by = |k: f64, a: P| (k * a.0, k * a.1);
    struct Piece {
        a: (f64, f64),
        b: (f64, f64),
        c: (f64, f64),
        d: (f64, f64),
        straight: bool,
    }
    let is_null = |p: P| p.0 == 0.0 && p.1 == 0.0;
    let curve: Vec<Piece> = (0..pieces)
        .map(|i| {
            let j = (i + 1) % count;
            let (a, d) = (v.points[i], v.points[j]);
            let straight = is_null(v.outs[i]) && is_null(v.ins[j]);
            // A straight piece goes at one speed: its handles a third of the way.
            if straight {
                Piece { a, b: add(a, ((d.0 - a.0) / 3.0, (d.1 - a.1) / 3.0)), c: add(a, by(2.0 / 3.0, sub(d, a))), d, straight }
            } else {
                Piece { a, b: add(a, v.outs[i]), c: add(d, v.ins[j]), d, straight }
            }
        })
        .collect();
    let at = |i: usize, u: f64| {
        let p = &curve[i];
        let w = 1.0 - u;
        add(add(add(by(w * w * w, p.a), by(3.0 * w * w * u, p.b)), by(3.0 * w * u * u, p.c)), by(u * u * u, p.d))
    };
    let slope = |i: usize, u: f64| {
        let p = &curve[i];
        let w = 1.0 - u;
        add(add(by(3.0 * w * w, sub(p.b, p.a)), by(6.0 * w * u, sub(p.c, p.b))), by(3.0 * u * u, sub(p.d, p.c)))
    };
    let mut piece_of = vec![0usize];
    let mut parameter = vec![0.0f64];
    let mut along = vec![0.0f64];
    let mut last = curve[0].a;
    for i in 0..pieces {
        let steps = if curve[i].straight { 1 } else { 48 };
        for s in 1..=steps {
            let u = f64::from(s) / f64::from(steps);
            let here = at(i, u);
            let back = along[along.len() - 1];
            along.push(back + (here.0 - last.0).hypot(here.1 - last.1));
            piece_of.push(i);
            parameter.push(u);
            last = here;
        }
    }
    let total = along[along.len() - 1];
    if !(total > 0.0) {
        return Some((v.points[0], (1.0, 0.0)));
    }
    let goal = share.clamp(0.0, 1.0) * total;
    let k = along.partition_point(|&a| a <= goal).clamp(1, along.len() - 1);
    let span = along[k] - along[k - 1];
    let f = if span > 0.0 { ((goal - along[k - 1]) / span).clamp(0.0, 1.0) } else { 0.0 };
    let i = piece_of[k];
    // The step before may be the end of the piece before: this one starts at 0.
    let from = if piece_of[k - 1] == i { parameter[k - 1] } else { 0.0 };
    let u = from + (parameter[k] - from) * f;
    let point = at(i, u);
    let mut d = slope(i, u);
    // A handle drawn back onto its point leaves no slope there: look either side.
    if d.0.hypot(d.1) < 1e-12 {
        d = sub(at(i, (u + 1e-4).min(1.0)), at(i, (u - 1e-4).max(0.0)));
    }
    if d.0.hypot(d.1) < 1e-12 {
        d = sub(curve[i].d, curve[i].a);
    }
    let length = d.0.hypot(d.1);
    Some((point, if length > 0.0 { (d.0 / length, d.1 / length) } else { (1.0, 0.0) }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn walking_a_square() {
        let square = Outline {
            points: vec![(0.0, 0.0), (10.0, 0.0), (10.0, 10.0), (0.0, 10.0)],
            ins: vec![(0.0, 0.0); 4],
            outs: vec![(0.0, 0.0); 4],
            closed: true,
        };
        let (p, way) = walk(&square, 0.375).unwrap();
        assert!((p.0 - 10.0).abs() < 1e-9 && (p.1 - 5.0).abs() < 1e-9, "{p:?}");
        assert!(way.0.abs() < 1e-9 && (way.1 - 1.0).abs() < 1e-9);
    }
}
