//! Layer > Create Masks from Text (createMasksFromText): the outlines of a
//! text's letters as masks -- each letter's outer contour added and each hole
//! in it (the eye of an O) taken away.

use tiny_skia::{Path, PathBuilder, PathSegment};
use wavy_core::project::{Json, Layer, Object, Wtf8};

use crate::shapes::shape_points_from_path;
use crate::Renderer;

/// What the letters of a text come to as masks.
pub struct TextMasks {
    pub masks: Vec<Json>,
    pub outlines: usize,
    pub holes: usize,
    /// Where they reach, about the layer's middle: (left, top, right, bottom).
    pub reach: Option<(f64, f64, f64, f64)>,
}

struct Contour {
    path: Path,
    polygon: Vec<(f64, f64)>,
}

/// How many straight pieces a curve is cut into to be told apart from a
/// hole's edge: enough that the polygon is the curve to a fraction of a pixel.
const CURVE_STEPS: usize = 16;

/// The contours of a path, each as a path of its own and as a polygon.
fn contours_of(path: &Path) -> Vec<Contour> {
    let mut found = Vec::new();
    let mut builder = PathBuilder::new();
    let mut polygon: Vec<(f64, f64)> = Vec::new();
    let mut at = (0.0f64, 0.0f64);
    let xy = |p: tiny_skia::Point| (f64::from(p.x), f64::from(p.y));
    fn keep(builder: &mut PathBuilder, polygon: &mut Vec<(f64, f64)>, found: &mut Vec<Contour>) {
        let (b, p) = (std::mem::take(builder), std::mem::take(polygon));
        if p.len() >= 2 {
            if let Some(path) = b.finish() {
                found.push(Contour { path, polygon: p });
            }
        }
    }
    for segment in path.segments() {
        match segment {
            PathSegment::MoveTo(p) => {
                keep(&mut builder, &mut polygon, &mut found);
                builder.move_to(p.x, p.y);
                at = xy(p);
                polygon.push(at);
            }
            PathSegment::LineTo(p) => {
                builder.line_to(p.x, p.y);
                at = xy(p);
                polygon.push(at);
            }
            PathSegment::QuadTo(c, p) => {
                builder.quad_to(c.x, c.y, p.x, p.y);
                let (c, p) = (xy(c), xy(p));
                for i in 1..=CURVE_STEPS {
                    let t = i as f64 / CURVE_STEPS as f64;
                    let u = 1.0 - t;
                    polygon.push((u * u * at.0 + 2.0 * u * t * c.0 + t * t * p.0, u * u * at.1 + 2.0 * u * t * c.1 + t * t * p.1));
                }
                at = p;
            }
            PathSegment::CubicTo(c1, c2, p) => {
                builder.cubic_to(c1.x, c1.y, c2.x, c2.y, p.x, p.y);
                let (c1, c2, p) = (xy(c1), xy(c2), xy(p));
                for i in 1..=CURVE_STEPS {
                    let t = i as f64 / CURVE_STEPS as f64;
                    let u = 1.0 - t;
                    let (a, b, c, d) = (u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t);
                    polygon.push((a * at.0 + b * c1.0 + c * c2.0 + d * p.0, a * at.1 + b * c1.1 + c * c2.1 + d * p.1));
                }
                at = p;
            }
            PathSegment::Close => builder.close(),
        }
    }
    keep(&mut builder, &mut polygon, &mut found);
    found
}

/// Whether the letter (every contour of it, filled as Qt's WindingFill does)
/// covers the point.
fn covers(contours: &[Contour], p: (f64, f64)) -> bool {
    let mut winding = 0;
    for c in contours {
        let n = c.polygon.len();
        for i in 0..n {
            let (a, b) = (c.polygon[i], c.polygon[(i + 1) % n]);
            let side = (b.0 - a.0) * (p.1 - a.1) - (p.0 - a.0) * (b.1 - a.1);
            if a.1 <= p.1 {
                if b.1 > p.1 && side > 0.0 {
                    winding += 1;
                }
            } else if b.1 <= p.1 && side < 0.0 {
                winding -= 1;
            }
        }
    }
    winding != 0
}

/// Twice the signed area of a polygon.
fn twice_area(polygon: &[(f64, f64)]) -> f64 {
    let n = polygon.len();
    (0..n)
        .map(|i| {
            let (a, b) = (polygon[i], polygon[(i + 1) % n]);
            a.0 * b.1 - b.0 * a.1
        })
        .sum()
}

/// A hole is an outline with nothing just inside it. Asked a little inside its
/// longest edges -- straight ones, mostly, where the edge drawn is the edge
/// filled -- and the most of them decide.
fn is_hole(contour: &Contour, twice: f64, letter: &[Contour]) -> bool {
    let polygon = &contour.polygon;
    let n = polygon.len();
    let mut edges: Vec<(f64, usize)> = (0..n).map(|i| (((polygon[(i + 1) % n].0 - polygon[i].0).hypot(polygon[(i + 1) % n].1 - polygon[i].1)), i)).collect();
    edges.sort_by(|a, b| b.0.total_cmp(&a.0).then(b.1.cmp(&a.1)));
    let (mut inside, mut asked) = (0, 0);
    for &(length, i) in &edges {
        if asked >= 7 || length < 1e-3 {
            break;
        }
        let (a, b) = (polygon[i], polygon[(i + 1) % n]);
        // Inward: to the left of the way it runs when it runs round the positive
        // way, to the right otherwise.
        let along = ((b.0 - a.0) / length, (b.1 - a.1) / length);
        let inward = if twice > 0.0 { (-along.1, along.0) } else { (along.1, -along.0) };
        let step = 0.25f64.min(length / 4.0);
        asked += 1;
        if covers(letter, ((a.0 + b.0) / 2.0 + inward.0 * step, (a.1 + b.1) / 2.0 + inward.1 * step)) {
            inside += 1;
        }
    }
    asked > 0 && inside * 2 < asked
}

impl Renderer {
    /// The masks a text's letters come to, in the layer's own space; None with
    /// no letters.
    pub fn masks_from_text(&mut self, l: &Layer) -> Option<TextMasks> {
        let doc = self.letters.doc(l)?;
        // The text as it is drawn: what each letter is called.
        let raw = l.text.to_str().into_owned();
        let shown = match l.capitals {
            1 | 2 => raw.to_uppercase(),
            3 => raw.to_lowercase(),
            _ => raw,
        };
        let paragraphs: Vec<&str> = shown.split('\n').map(|p| p.strip_suffix('\r').unwrap_or(p)).collect();
        let shift = crate::affine(&doc.placement(crate::text::vertical(l)));
        let mut masks = Vec::new();
        let (mut outlines, mut holes) = (0, 0);
        let mut reach: Option<(f64, f64, f64, f64)> = None;
        let mut names: std::collections::HashSet<String> = std::collections::HashSet::new();
        for glyph in &doc.glyphs {
            let Some(letter_path) = glyph.path.clone().transform(shift) else { continue };
            if letter_path.is_empty() {
                continue;
            }
            let contours = contours_of(&letter_path);
            struct Found {
                points: Vec<Json>,
                area: f64,
                hole: bool,
                bounds: (f64, f64, f64, f64),
            }
            let mut found: Vec<Found> = Vec::new();
            for contour in &contours {
                let twice = twice_area(&contour.polygon);
                if twice.abs() / 2.0 < 0.5 {
                    continue;
                }
                let points = shape_points_from_path(&contour.path);
                if points.len() < 2 {
                    continue;
                }
                let (mut l, mut t, mut r, mut b) = (f64::MAX, f64::MAX, f64::MIN, f64::MIN);
                for &(x, y) in &contour.polygon {
                    (l, t, r, b) = (l.min(x), t.min(y), r.max(x), b.max(y));
                }
                found.push(Found { points, area: twice.abs() / 2.0, hole: is_hole(contour, twice, &contours), bounds: (l, t, r, b) });
            }
            // The largest first: an outline before the holes in it, a hole before
            // whatever stands inside it.
            found.sort_by(|a, b| b.area.total_cmp(&a.area));
            let base = paragraphs.get(glyph.paragraph).and_then(|p| p.get(glyph.bytes.0..glyph.bytes.1)).map(str::trim).filter(|s| !s.is_empty()).unwrap_or("Letter").to_string();
            for outline in found {
                let mut name = base.clone();
                let mut n = 2;
                while names.contains(&name) {
                    name = format!("{base} {n}");
                    n += 1;
                }
                names.insert(name.clone());
                let mut mask = Object::new();
                mask.insert("name", Json::String(Wtf8::from(name.as_str())));
                mask.insert("points", Json::Array(outline.points));
                mask.insert("closed", Json::Bool(true));
                mask.insert("enabled", Json::Bool(true));
                mask.insert("mode", Json::String(Wtf8::from(if outline.hole { "Subtract" } else { "Add" })));
                mask.insert("inverted", Json::Bool(outline.hole));
                mask.insert("expansion", Json::Double(0.0));
                mask.insert("feather", Json::Double(0.0));
                masks.push(Json::Object(mask));
                let (l, t, r, b) = outline.bounds;
                reach = Some(match reach {
                    Some((a, c, d, e)) => (a.min(l), c.min(t), d.max(r), e.max(b)),
                    None => (l, t, r, b),
                });
                if outline.hole {
                    holes += 1;
                } else {
                    outlines += 1;
                }
            }
        }
        if masks.is_empty() {
            return None;
        }
        Some(TextMasks { masks, outlines, holes, reach })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_ring_is_an_outline_and_its_hole() {
        // A square with a square hole cut in it, wound the other way.
        let mut pb = PathBuilder::new();
        for (i, &(x, y)) in [(0.0f32, 0.0f32), (40.0, 0.0), (40.0, 40.0), (0.0, 40.0)].iter().enumerate() {
            if i == 0 {
                pb.move_to(x, y)
            } else {
                pb.line_to(x, y)
            }
        }
        pb.close();
        for (i, &(x, y)) in [(10.0f32, 10.0f32), (10.0, 30.0), (30.0, 30.0), (30.0, 10.0)].iter().enumerate() {
            if i == 0 {
                pb.move_to(x, y)
            } else {
                pb.line_to(x, y)
            }
        }
        pb.close();
        let contours = contours_of(&pb.finish().unwrap());
        assert_eq!(contours.len(), 2);
        let verdicts: Vec<bool> = contours.iter().map(|c| is_hole(c, twice_area(&c.polygon), &contours)).collect();
        assert_eq!(verdicts, vec![false, true]);
        assert!(covers(&contours, (5.0, 5.0)) && !covers(&contours, (20.0, 20.0)) && !covers(&contours, (50.0, 5.0)));
        // A hole wound the same way as its outline (a nonzero fill would fill it):
        // the one inside is then not a hole to Qt's WindingFill either.
        let mut pb = PathBuilder::new();
        for (i, &(x, y)) in [(0.0f32, 0.0f32), (40.0, 0.0), (40.0, 40.0), (0.0, 40.0)].iter().enumerate() {
            if i == 0 {
                pb.move_to(x, y)
            } else {
                pb.line_to(x, y)
            }
        }
        pb.close();
        for (i, &(x, y)) in [(10.0f32, 10.0f32), (30.0, 10.0), (30.0, 30.0), (10.0, 30.0)].iter().enumerate() {
            if i == 0 {
                pb.move_to(x, y)
            } else {
                pb.line_to(x, y)
            }
        }
        pb.close();
        let contours = contours_of(&pb.finish().unwrap());
        assert!(contours.iter().all(|c| !is_hole(c, twice_area(&c.polygon), &contours)));
    }

    /// An O has an outline and a hole, named for the letter; needs a system
    /// face to lay the letter out.
    #[test]
    fn an_o_comes_to_an_outline_and_a_hole() {
        let mut r = Renderer::new();
        let mut l = Layer::new();
        l.kind = "text".into();
        l.text = "O".into();
        l.font_size = 80.0;
        let Some(made) = r.masks_from_text(&l) else {
            eprintln!("no face to lay the letter out: skipped");
            return;
        };
        assert_eq!((made.outlines, made.holes), (1, 1), "an outline and the eye of it");
        let names: Vec<String> = made.masks.iter().map(|m| m.as_object().unwrap().text("name").to_string()).collect();
        assert_eq!(names, vec!["O".to_string(), "O 2".to_string()]);
        let modes: Vec<String> = made.masks.iter().map(|m| m.as_object().unwrap().text("mode").to_string()).collect();
        assert_eq!(modes, vec!["Add".to_string(), "Subtract".to_string()]);
        assert!(made.reach.is_some());
        // Spaces are no letters: a text of blanks has no masks.
        l.text = "   ".into();
        assert!(r.masks_from_text(&l).is_none());
    }
}
