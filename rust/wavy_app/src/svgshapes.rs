//! Layer > Shape > Shapes from SVG Layer (shapesFromSvgLayer): what an SVG layer's
//! file draws made again as shape layers above it, in a Layer Struktur of
//! their own, and the SVG layer hidden. A gradient fill or stroke comes as
//! the layer's Gradient Fill or Gradient Stroke (the Qt program made it one
//! colour).

use std::sync::Arc;

use wavy_core::project::frame::Frames;
use wavy_core::project::transform::Transform;
use wavy_core::project::{slot, tidy_structures, Color, Layer, Scene, Wtf8, MAX_LAYERS_PER_COMPOSITION};
use wavy_media::svg::{self, Seg, Shape};
use wavy_render::booleans;
use wavy_render::shapegradient::{self, ShapeGradient};

use crate::app::State;

/// Shape layers fill odd-even. A winding outline that would fill otherwise
/// that way -- parts that overlap wound the same way, a star drawn in one
/// line -- comes as the outline of what it fills, its curves made short
/// lines; the rest are kept as they are, curves and all.
fn filled_odd_even(path: &tiny_skia::Path) -> Option<tiny_skia::Path> {
    let bounds = path.bounds();
    if !(bounds.width() > 0.0 && bounds.height() > 0.0) {
        return None;
    }
    const SIDE: u32 = 256;
    let to_picture = tiny_skia::Transform::from_row(SIDE as f32 / bounds.width(), 0.0, 0.0, SIDE as f32 / bounds.height(), -bounds.left() * SIDE as f32 / bounds.width(), -bounds.top() * SIDE as f32 / bounds.height());
    let filled = |rule| {
        let mut picture = tiny_skia::Pixmap::new(SIDE, SIDE)?;
        let mut paint = tiny_skia::Paint::default();
        paint.set_color(tiny_skia::Color::WHITE);
        paint.anti_alias = false;
        picture.fill_path(path, &paint, rule, to_picture, None);
        Some(picture)
    };
    if filled(tiny_skia::FillRule::Winding)?.data() == filled(tiny_skia::FillRule::EvenOdd)?.data() {
        return None;
    }
    let contours = booleans::flatten(path, &|x, y| (x, y));
    let union = booleans::combine(&[contours], "unite")?;
    let mut b = tiny_skia::PathBuilder::new();
    for contour in &union {
        for (i, p) in contour.iter().enumerate() {
            if i == 0 {
                b.move_to(p[0] as f32, p[1] as f32);
            } else {
                b.line_to(p[0] as f32, p[1] as f32);
            }
        }
        b.close();
    }
    b.finish()
}

/// The outline carried into the Main.
fn mapped(segs: &[Seg], world: &Transform) -> Vec<Seg> {
    let m = |p: (f64, f64)| world.map(p.0, p.1);
    segs.iter()
        .map(|s| match *s {
            Seg::Move(x, y) => {
                let p = m((x, y));
                Seg::Move(p.0, p.1)
            }
            Seg::Line(x, y) => {
                let p = m((x, y));
                Seg::Line(p.0, p.1)
            }
            Seg::Cubic(a, b, p) => Seg::Cubic(m(a), m(b), m(p)),
            Seg::Close => Seg::Close,
        })
        .collect()
}

/// The stops of a gradient, twelve at most as Wavy-Flo's gradients hold
/// them: spread evenly over the file's, its first and last kept.
fn twelve_stops(stops: &[(f64, [f64; 4])]) -> Vec<wavy_sdk::GradientStop> {
    let most = wavy_sdk::WFX_GRADIENT_STOPS;
    let n = stops.len();
    let picked: Vec<(f64, [f64; 4])> = if n <= most { stops.to_vec() } else { (0..most).map(|k| stops[(k * (n - 1) + (most - 1) / 2) / (most - 1)]).collect() };
    picked.into_iter().map(|(at, c)| wavy_sdk::GradientStop::new(at as f32, c.map(|v| v as f32))).collect()
}

/// A gradient of the file (its points in the Main's pixels) made the layer
/// at `at`'s Gradient Fill or Stroke, its points in the layer's own space.
fn take_gradient(scene: &mut Scene, at: usize, frame: f64, g: &svg::Gradient, stroke: bool) {
    let Some(back) = Frames::new(scene).world_transform(at, frame).inverted() else { return };
    let kind = if g.radial { shapegradient::RADIAL } else { shapegradient::LINEAR };
    let l = Arc::make_mut(&mut scene.layers[at]);
    shapegradient::set_gradient(l, stroke, Some(&ShapeGradient { kind, stops: twelve_stops(&g.stops) }));
    for (end, (x, y)) in [(false, g.start), (true, g.end)] {
        let own = back.map(x, y);
        for (axis, v) in [(0, own.0), (1, own.1)] {
            let id = shapegradient::point_curve(stroke, end, axis);
            match l.find_extra(&id) {
                Some(i) => {
                    if let Some(c) = l.at_mut(i) {
                        c.base = v;
                    }
                }
                None => {
                    l.add_extra(&id, v);
                }
            }
        }
    }
}

struct Made {
    index: usize,
    /// In the Main's pixels.
    shapes: Vec<Shape>,
}

fn colour(c: [f64; 4]) -> Color {
    let byte = |v: f64| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    Color::rgba8(byte(c[0]), byte(c[1]), byte(c[2]), byte(c[3]))
}

/// The layer at `at` given the outline `main` (in the Main's pixels) as
/// points of its own, worked out again should its points have moved it.
pub(crate) fn place_outline(scene: &mut Scene, at: usize, frame: f64, main: &tiny_skia::Path) {
    for _ in 0..3 {
        let world = Frames::new(scene).world_transform(at, frame);
        let Some(points) = wavy_render::outline_as_layer_points(scene, at, frame, main) else { break };
        Arc::make_mut(&mut scene.layers[at]).shape_points = points;
        if Frames::new(scene).world_transform(at, frame) == world {
            break;
        }
    }
}

/// How many shape layers were made.
pub fn make(s: &mut State) -> usize {
    let frame = s.scene.frame;
    let (mut plan, mut flat, mut adding, mut why) = (Vec::new(), 0, 0, String::new());
    for index in s.targets() {
        let l = &s.scene.layers[index];
        if l.kind != "image" || !l.path.to_str().to_lowercase().ends_with(".svg") {
            continue;
        }
        if l.three_d {
            flat += 1;
            continue;
        }
        let path = l.path.to_str().into_owned();
        let Ok(data) = std::fs::read(&path) else {
            why = format!("Could not read {}.", path.replace('/', std::path::MAIN_SEPARATOR_STR));
            continue;
        };
        let scene = s.scene.clone();
        let box_ = s.renderer_ready().own_bounds(&scene, index, frame);
        let mut shapes = match svg::shapes(&data, [box_.x, box_.y, box_.w, box_.h]) {
            Ok(shapes) => shapes,
            Err(said) => {
                why = said;
                continue;
            }
        };
        let world = Frames::new(&s.scene).world_transform(index, frame);
        for shape in &mut shapes {
            shape.path = mapped(&shape.path, &world);
            for g in [shape.fill_gradient.as_mut(), shape.stroke_gradient.as_mut()].into_iter().flatten() {
                g.start = world.map(g.start.0, g.start.1);
                g.end = world.map(g.end.0, g.end.1);
            }
        }
        adding += shapes.len() + usize::from(shapes.len() > 1);
        plan.push(Made { index, shapes });
    }
    if plan.is_empty() {
        s.status = if flat > 0 {
            "Shapes from SVG Layer works on 2D layers: a 3D layer is seen through the camera.".into()
        } else if !why.is_empty() {
            why
        } else {
            "Select a layer imported from an SVG file to make shape layers of what it draws.".into()
        };
        return 0;
    }
    if s.scene.layers.len() + adding > MAX_LAYERS_PER_COMPOSITION {
        s.status = format!("That would make {} layers, more than a project can carry ({MAX_LAYERS_PER_COMPOSITION}).", s.scene.layers.len() + adding);
        return 0;
    }
    // From the bottom up, so each insertion leaves the places still to come
    // alone.
    plan.sort_by(|a, b| b.index.cmp(&a.index));
    let mut made: Vec<Wtf8> = Vec::new();
    s.change(|scene| {
        for m in &plan {
            let source = (*scene.layers[m.index]).clone();
            let mut at = m.index;
            let mut structure_id = source.structure_id.clone();
            if m.shapes.len() > 1 {
                // One fold for them all, at the layer's level, named after it.
                let mut structure = Layer::new();
                structure.kind = "structure".into();
                structure.name = Wtf8::from(format!("{} Shapes", source.name.to_str()));
                structure.named_by_hand = true;
                structure.text = Wtf8::new();
                structure.color = Color::from_str("transparent");
                structure.group_id = source.group_id.clone();
                structure.structure_id = source.structure_id.clone();
                structure.expanded = m.shapes.len() <= 12;
                structure.start = source.start;
                structure.duration = source.duration;
                structure_id = structure.id.clone();
                scene.layers.insert(at, Arc::new(structure));
                at += 1;
            }
            // Each inserted above those drawn before it.
            for piece in &m.shapes {
                let Some(mut outline) = svg::path_of(&piece.path) else { continue };
                if piece.fill.is_some() && piece.may_cross && !piece.even_odd {
                    if let Some(simple) = filled_odd_even(&outline) {
                        outline = simple;
                    }
                }
                let mut shape = crate::shapecmds::shape_layer_like(&source);
                shape.name = Wtf8::from(piece.name.as_str());
                shape.structure_id = structure_id.clone();
                shape.shape_closed = piece.closed;
                shape.shape_fill = piece.fill.is_some();
                if let Some(fill) = piece.fill {
                    shape.color = colour(fill);
                }
                shape.stroke_width = if piece.stroke.is_some() { piece.stroke_width } else { 0.0 };
                if let Some(stroke) = piece.stroke {
                    shape.stroke_color = colour(stroke);
                }
                shape.stroke_mode = 2; // centred on the outline, as SVG strokes
                shape.p[slot::OPACITY].base *= piece.opacity;
                let opacity = piece.opacity;
                shape.p[slot::OPACITY].keys.edit(|keys| {
                    for key in keys.keys_mut() {
                        key.value *= opacity;
                    }
                });
                made.push(shape.id.clone());
                scene.layers.insert(at, Arc::new(shape));
                place_outline(scene, at, frame, &outline);
                for (g, stroke) in [(&piece.fill_gradient, false), (&piece.stroke_gradient, true)] {
                    if let Some(g) = g {
                        take_gradient(scene, at, frame, g, stroke);
                    }
                }
            }
            // The SVG layer, now below them all, hidden.
            if let Some(l) = scene.layers.iter_mut().find(|l| l.id == source.id) {
                Arc::make_mut(l).visible = false;
            }
        }
        tidy_structures(scene);
    });
    s.keys.clear();
    s.select_ids(&made);
    let n = made.len();
    s.status = format!("{n} shape layer{} made from the SVG, which is hidden.", if n == 1 { "" } else { "s" });
    n
}

/// The menu command.
pub fn run(s: &mut State) {
    make(s);
}

#[cfg(all(test, any(windows, target_vendor = "apple", target_os = "android")))]
mod tests {
    use super::*;

    #[test]
    fn an_svg_imported_then_made_into_shape_layers() {
        let file = std::env::temp_dir().join(format!("wavy-shapes-{}.svg", std::process::id()));
        // A square and a star drawn in one line.
        std::fs::write(
            &file,
            br##"<svg xmlns="http://www.w3.org/2000/svg" width="200" height="100"><rect id="box" width="60" height="60" fill="#ff0000"/><path id="star" d="M130 10 L150 90 L100 40 L170 40 L110 90 Z" fill="#00ff00" opacity="0.5"/></svg>"##,
        )
        .unwrap();
        let mut s = State::for_tests();
        s.change(|scene| {
            scene.width = 200;
            scene.height = 100;
            scene.layers.clear();
        });
        assert_eq!(crate::import::import_paths(&mut s, std::slice::from_ref(&file)), 1, "{}", s.status);
        crate::import::add_asset(&mut s, 0, 0.0);
        let picture = s.chosen.unwrap();
        assert_eq!(s.scene.layers[picture].kind.to_str(), "image");
        let scene = s.scene.clone();
        let before = s.renderer_ready().render(&scene, 0.0, 200, 100);
        let red = before.pixel(30, 30).unwrap();
        assert!(red.red() > 200 && red.green() < 40, "{red:?}");
        let steps = s.history.steps().0;
        assert_eq!(make(&mut s), 2, "{}", s.status);
        assert_eq!(s.history.steps().0, steps + 1);
        let names: Vec<String> = s.scene.layers.iter().map(|l| l.name.to_string()).collect();
        assert!(names[0].ends_with(".svg Shapes") && names[1] == "star" && names[2] == "box" && names[3].ends_with(".svg"), "{names:?}");
        assert!(!s.scene.layers[3].visible);
        // The shapes draw where the SVG did.
        let scene = s.scene.clone();
        let after = s.renderer_ready().render(&scene, 0.0, 200, 100);
        for (x, y) in [(30, 30), (135, 45), (190, 90), (80, 80)] {
            let (a, b) = (before.pixel(x, y).unwrap(), after.pixel(x, y).unwrap());
            let off = i32::from(a.red()).abs_diff(i32::from(b.red())) + i32::from(a.green()).abs_diff(i32::from(b.green())) + i32::from(a.blue()).abs_diff(i32::from(b.blue()));
            assert!(off < 30, "({x}, {y}) {a:?} {b:?}");
        }
        s.undo();
        assert_eq!(s.scene.layers.len(), 1);
        let _ = std::fs::remove_file(file);
    }

    /// A gradient the SVG fills with comes as the shape layer's Gradient
    /// Fill, drawn as the SVG drew it.
    #[test]
    fn an_svg_gradient_comes_as_the_layers_gradient_fill() {
        let file = std::env::temp_dir().join(format!("wavy-gradient-{}.svg", std::process::id()));
        std::fs::write(
            &file,
            br##"<svg xmlns="http://www.w3.org/2000/svg" width="200" height="100"><linearGradient id="g"><stop offset="0" stop-color="#000"/><stop offset="1" stop-color="#fff"/></linearGradient><rect id="ramp" width="200" height="100" fill="url(#g)"/></svg>"##,
        )
        .unwrap();
        let mut s = State::for_tests();
        s.change(|scene| {
            scene.width = 200;
            scene.height = 100;
            scene.layers.clear();
        });
        assert_eq!(crate::import::import_paths(&mut s, std::slice::from_ref(&file)), 1, "{}", s.status);
        crate::import::add_asset(&mut s, 0, 0.0);
        let scene = s.scene.clone();
        let before = s.renderer_ready().render(&scene, 0.0, 200, 100);
        assert_eq!(make(&mut s), 1, "{}", s.status);
        let ramp = s.scene.layers.iter().find(|l| l.name.to_str() == "ramp").expect("the shape layer").clone();
        let g = shapegradient::gradient_of(&ramp, false).expect("a Gradient Fill");
        assert_eq!((g.kind, g.stops.len()), (shapegradient::LINEAR, 2));
        let scene = s.scene.clone();
        let after = s.renderer_ready().render(&scene, 0.0, 200, 100);
        for x in [10, 100, 190] {
            let (a, b) = (before.pixel(x, 50).unwrap(), after.pixel(x, 50).unwrap());
            assert!(i32::from(a.red()).abs_diff(i32::from(b.red())) < 12, "x {x}: {a:?} {b:?}");
        }
        assert!(after.pixel(10, 50).unwrap().red() < 30 && after.pixel(190, 50).unwrap().red() > 225);
        let _ = std::fs::remove_file(file);
    }

    #[test]
    fn at_most_twelve_stops_first_and_last_kept() {
        let many: Vec<(f64, [f64; 4])> = (0..30).map(|i| (f64::from(i) / 29.0, [0.0, 0.0, 0.0, 1.0])).collect();
        let kept = twelve_stops(&many);
        assert_eq!(kept.len(), 12);
        assert_eq!((kept[0].at, kept[11].at), (0.0, 1.0));
        assert_eq!(twelve_stops(&many[..5]).len(), 5);
    }
}
