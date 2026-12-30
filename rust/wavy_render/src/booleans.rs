//! Shapes combined (main.cpp's booleanShapes, with QPainterPath's boolean
//! operations): each outline flattened into polygons where it lies in the
//! Main, then united, subtracted, intersected or their overlap left out --
//! by i_overlay, winding as Qt's WindingFill counts it.

use i_overlay::core::fill_rule::FillRule;
use i_overlay::core::overlay_rule::OverlayRule;
use i_overlay::float::single::SingleFloatOverlay;

/// Closed polygons, each a list of points.
pub type Contours = Vec<Vec<[f64; 2]>>;

/// A path's contours as straight lines, every point taken through `map`;
/// a curve cut into pieces of about three pixels where it lands.
pub fn flatten(path: &tiny_skia::Path, map: &dyn Fn(f64, f64) -> (f64, f64)) -> Contours {
    use tiny_skia::PathSegment::{Close, CubicTo, LineTo, MoveTo, QuadTo};
    let mut out = Vec::new();
    let mut current: Vec<[f64; 2]> = Vec::new();
    let mut last = (0.0f64, 0.0f64);
    let put = |c: &mut Vec<[f64; 2]>, x: f64, y: f64| {
        let (mx, my) = map(x, y);
        if c.last() != Some(&[mx, my]) {
            c.push([mx, my]);
        }
    };
    let pieces = |points: &[(f64, f64)]| -> usize {
        let mapped: Vec<(f64, f64)> = points.iter().map(|&(x, y)| map(x, y)).collect();
        let length: f64 = mapped.windows(2).map(|w| (w[1].0 - w[0].0).hypot(w[1].1 - w[0].1)).sum();
        ((length / 3.0).ceil() as usize).clamp(4, 96)
    };
    let finish = |c: &mut Vec<[f64; 2]>, out: &mut Contours| {
        if c.len() > 1 && c.first() == c.last() {
            c.pop();
        }
        if c.len() >= 3 {
            out.push(std::mem::take(c));
        } else {
            c.clear();
        }
    };
    for segment in path.segments() {
        match segment {
            MoveTo(p) => {
                finish(&mut current, &mut out);
                last = (f64::from(p.x), f64::from(p.y));
                put(&mut current, last.0, last.1);
            }
            LineTo(p) => {
                last = (f64::from(p.x), f64::from(p.y));
                put(&mut current, last.0, last.1);
            }
            QuadTo(c, p) => {
                let (c, p) = ((f64::from(c.x), f64::from(c.y)), (f64::from(p.x), f64::from(p.y)));
                let n = pieces(&[last, c, p]);
                for i in 1..=n {
                    let t = i as f64 / n as f64;
                    let u = 1.0 - t;
                    put(&mut current, u * u * last.0 + 2.0 * u * t * c.0 + t * t * p.0, u * u * last.1 + 2.0 * u * t * c.1 + t * t * p.1);
                }
                last = p;
            }
            CubicTo(c1, c2, p) => {
                let (c1, c2, p) = ((f64::from(c1.x), f64::from(c1.y)), (f64::from(c2.x), f64::from(c2.y)), (f64::from(p.x), f64::from(p.y)));
                let n = pieces(&[last, c1, c2, p]);
                for i in 1..=n {
                    let t = i as f64 / n as f64;
                    let u = 1.0 - t;
                    let (a, b, c, d) = (u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t);
                    put(&mut current, a * last.0 + b * c1.0 + c * c2.0 + d * p.0, a * last.1 + b * c1.1 + c * c2.1 + d * p.1);
                }
                last = p;
            }
            Close => finish(&mut current, &mut out),
        }
    }
    finish(&mut current, &mut out);
    out
}

/// A path's contours in the path's own units, its curves cut into pieces of
/// about a unit and a half.
pub fn flatten_fine(path: &tiny_skia::Path) -> Contours {
    const FINE: f64 = 2.0;
    let mut out = flatten(path, &|x, y| (x * FINE, y * FINE));
    for point in out.iter_mut().flatten() {
        *point = [point[0] / FINE, point[1] / FINE];
    }
    out
}

fn overlay(a: &Contours, b: &Contours, rule: OverlayRule) -> Contours {
    a.overlay(b, rule, FillRule::NonZero).into_iter().flatten().filter(|c| c.len() >= 3).collect()
}

/// The outline of what a round brush `width` wide covers going along `path`
/// (QPainterPathStroker, round caps and joins, simplified()): one outline
/// even where the stroke crosses itself.
pub fn swept(path: &tiny_skia::Path, width: f32) -> Contours {
    let stroke = tiny_skia::Stroke { width, line_cap: tiny_skia::LineCap::Round, line_join: tiny_skia::LineJoin::Round, ..tiny_skia::Stroke::default() };
    // Curves of the outline as close as a quarter of a pixel.
    let Some(outline) = path.stroke(&stroke, 4.0) else { return Vec::new() };
    overlay(&flatten(&outline, &|x, y| (x, y)), &Vec::new(), OverlayRule::Subject)
}

/// booleanShapes' sums over the shapes' contours, top shape first: "unite";
/// "subtract", the top one cutting the rest united; "intersect"; "exclude",
/// each next one's overlap with what is so far left out. None for an
/// operation not known.
pub fn combine(paths: &[Contours], operation: &str) -> Option<Contours> {
    let first = paths.first()?.clone();
    // Each shape on its own first, as Qt's simplified() made it: its own
    // overlaps counted by winding.
    let alone = |c: &Contours| overlay(c, &Vec::new(), OverlayRule::Subject);
    Some(match operation {
        "unite" => paths[1..].iter().fold(alone(&first), |r, p| overlay(&r, p, OverlayRule::Union)),
        "subtract" => {
            let rest = paths.get(1)?;
            let base = paths[2..].iter().fold(alone(rest), |r, p| overlay(&r, p, OverlayRule::Union));
            overlay(&base, &first, OverlayRule::Difference)
        }
        "intersect" => paths[1..].iter().fold(alone(&first), |r, p| overlay(&r, p, OverlayRule::Intersect)),
        "exclude" => paths[1..].iter().fold(alone(&first), |r, p| overlay(&r, p, OverlayRule::Xor)),
        _ => return None,
    })
}

/// Contours as a path: each closed.
pub fn path_of(contours: &Contours, dx: f64, dy: f64) -> Option<tiny_skia::Path> {
    let mut b = tiny_skia::PathBuilder::new();
    for c in contours {
        let Some(first) = c.first() else { continue };
        b.move_to((first[0] + dx) as f32, (first[1] + dy) as f32);
        for p in &c[1..] {
            b.line_to((p[0] + dx) as f32, (p[1] + dy) as f32);
        }
        b.close();
    }
    b.finish()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn square(x: f64, y: f64, side: f64) -> Contours {
        vec![vec![[x, y], [x + side, y], [x + side, y + side], [x, y + side]]]
    }

    fn area(c: &Contours) -> f64 {
        c.iter()
            .map(|p| {
                let mut a = 0.0;
                for i in 0..p.len() {
                    let (q, r) = (p[i], p[(i + 1) % p.len()]);
                    a += q[0] * r[1] - r[0] * q[1];
                }
                a / 2.0
            })
            .sum::<f64>()
            .abs()
    }

    /// Two squares overlapping by a quarter: the four sums' areas.
    #[test]
    fn two_squares_combined() {
        let (a, b) = (square(0.0, 0.0, 10.0), square(5.0, 5.0, 10.0));
        let sum = |op: &str| area(&combine(&[a.clone(), b.clone()], op).expect("known"));
        assert!((sum("unite") - 175.0).abs() < 1e-6, "{}", sum("unite"));
        assert!((sum("intersect") - 25.0).abs() < 1e-6);
        assert!((sum("subtract") - 75.0).abs() < 1e-6);
        assert!((sum("exclude") - 150.0).abs() < 1e-6);
        assert!(combine(&[a], "melt").is_none());
        // A circle flattened: close to its area.
        let mut pb = tiny_skia::PathBuilder::new();
        pb.push_circle(0.0, 0.0, 100.0);
        let circle = flatten(&pb.finish().expect("a circle"), &|x, y| (x, y));
        let a = area(&circle);
        assert!((a - std::f64::consts::PI * 10000.0).abs() / a < 0.01, "{a}");
    }
}
