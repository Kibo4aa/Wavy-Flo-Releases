//! A shape's Gradient Fill and Gradient Stroke, as After Effects' shape
//! layers have them: linear or radial, through the stops the gradient editor
//! gives (their colours, alpha and halfway points), from a Start Point to an
//! End Point in the layer's own space -- each point keyed, driven and graphed
//! as any property. A radial one is centred on its Start Point and reaches as
//! far as its End Point.
//!
//! Kept among the layer's own settings ("gradientFill", "gradientStroke": the
//! kind and the stops, as an effect's gradient keeps them) and its curves
//! "Gradient Fill/Start.x" and so on; a project with none reads as before.

use std::sync::Arc;

use tiny_skia::{Color, GradientStop as Stop, LinearGradient, Point, RadialGradient, Shader, SpreadMode, Transform as Sk};
use wavy_core::project::frame::Frames;
use wavy_core::project::value::Json;
use wavy_core::project::{Layer, Object, Wtf8};
use wavy_gpu::Ramp;
use wavy_sdk::GradientStop;

use crate::raster::Rect;

pub const FILL: &str = "gradientFill";
pub const STROKE: &str = "gradientStroke";

/// Solid colour, or a gradient (After Effects' Fill Options).
pub const SOLID: i32 = 0;
pub const LINEAR: i32 = 1;
pub const RADIAL: i32 = 2;

/// A Gradient Fill's or Stroke's kind and stops.
#[derive(Clone, Debug, PartialEq)]
pub struct ShapeGradient {
    pub kind: i32,
    pub stops: Vec<GradientStop>,
}

fn key(stroke: bool) -> &'static str {
    if stroke {
        STROKE
    } else {
        FILL
    }
}

/// "Gradient Fill" or "Gradient Stroke": what its curves start with.
pub fn curves_of(stroke: bool) -> &'static str {
    if stroke {
        "Gradient Stroke"
    } else {
        "Gradient Fill"
    }
}

/// The curve of a point's axis: "Gradient Fill/Start.x" ...
pub fn point_curve(stroke: bool, end: bool, axis: usize) -> Wtf8 {
    Wtf8::from(format!("{}/{}.{}", curves_of(stroke), if end { "End" } else { "Start" }, if axis == 0 { 'x' } else { 'y' }))
}

/// Whether a curve id is one of a gradient's points.
pub fn is_point_curve(id: &str) -> bool {
    id.starts_with("Gradient Fill/") || id.starts_with("Gradient Stroke/")
}

/// What a point curve is called: "Fill Start Point X" ...
pub fn point_curve_name(id: &str) -> Option<String> {
    let (whole, rest) = id.split_once('/')?;
    let side = match whole {
        "Gradient Fill" => "Fill",
        "Gradient Stroke" => "Stroke",
        _ => return None,
    };
    let (which, axis) = rest.split_once('.')?;
    Some(format!("{side} {which} Point {}", axis.to_uppercase()))
}

/// Whether the layer is a shape that can be filled or stroked so.
pub fn takes_gradients(l: &Layer) -> bool {
    l.kind == "shape" || crate::shapes::parametric(l)
}

/// The layer's Gradient Fill (or Stroke): None for a solid colour.
pub fn gradient_of(l: &Layer, stroke: bool) -> Option<ShapeGradient> {
    if !takes_gradients(l) {
        return None;
    }
    let o = l.extra.get(key(stroke)).and_then(Json::as_object)?;
    let kind = o.get("type").map_or(0, |v| v.to_double(0.0) as i32);
    if kind != LINEAR && kind != RADIAL {
        return None;
    }
    let stops = o.get("stops").and_then(crate::packs::gradient_from_json).unwrap_or_else(|| wavy_sdk::gradient_tidied(&WHITE_TO_BLACK));
    Some(ShapeGradient { kind, stops })
}

/// After Effects' first Gradient Fill: white to black.
pub const WHITE_TO_BLACK: [GradientStop; 2] = [GradientStop::new(0.0, [1.0, 1.0, 1.0, 1.0]), GradientStop::new(1.0, [0.0, 0.0, 0.0, 1.0])];

/// The layer's fill (or stroke) made `g`, or solid again (None). Its points'
/// curves stay, for the next time it is a gradient.
pub fn set_gradient(l: &mut Layer, stroke: bool, g: Option<&ShapeGradient>) {
    match g {
        Some(g) if g.kind == LINEAR || g.kind == RADIAL => {
            let mut o = Object::new();
            o.insert("stops", crate::packs::gradient_json(&g.stops));
            o.insert("type", Json::Integer(i64::from(g.kind)));
            l.extra.insert(key(stroke), Json::Object(o));
        }
        _ => {
            l.extra.remove(key(stroke));
        }
    }
}

/// Its points' curves made where they are missing: across the middle of `b`
/// (the shape's box in its own space) from left to right; a radial one from
/// the middle to the right edge.
pub fn ensure_points(l: &mut Layer, stroke: bool, kind: i32, b: Rect) {
    let (cx, cy) = b.center();
    let start = if kind == RADIAL { (cx, cy) } else { (b.x, cy) };
    let end = (b.right(), cy);
    for (end_point, (x, y)) in [(false, start), (true, end)] {
        for (axis, v) in [(0, x), (1, y)] {
            let id = point_curve(stroke, end_point, axis);
            if l.find_extra(&id).is_none() {
                l.add_extra(&id, if v.is_finite() { v } else { 0.0 });
            }
        }
    }
}

/// Where its Start and End Points stand at the layer's frame `t`; where
/// their curves are missing (a gradient a script or a file gave), where
/// [`ensure_points`] would make them: across the box's middle line, a radial
/// one from the middle.
pub fn points_at(l: &Layer, frames: &Frames, li: usize, t: f64, stroke: bool, b: Rect) -> ((f64, f64), (f64, f64)) {
    let (cx, cy) = b.center();
    let radial = gradient_of(l, stroke).is_some_and(|g| g.kind == RADIAL);
    let value = |end: bool, axis: usize, or: f64| l.find_extra(&point_curve(stroke, end, axis)).map_or(or, |c| frames.value(li, c as i32, t));
    let start = (value(false, 0, if radial { cx } else { b.x }), value(false, 1, cy));
    let end = (value(true, 0, b.right()), value(true, 1, cy));
    (start, end)
}

/// The stops tiny-skia draws, as places and colours: each stop's colour at
/// its place, and between two whose halfway point is off the middle, the bend
/// drawn by stops of its own (as gradient_at bends it).
fn drawn_stops(stops: &[GradientStop], opacity: f32) -> Vec<(f32, Color)> {
    let stops = wavy_sdk::gradient_tidied(stops);
    let values = wavy_sdk::gradient_values(&stops);
    let colour = |c: [f32; 4]| Color::from_rgba(c[0].clamp(0.0, 1.0), c[1].clamp(0.0, 1.0), c[2].clamp(0.0, 1.0), (c[3] * opacity).clamp(0.0, 1.0)).unwrap_or(Color::BLACK);
    let mut out = Vec::new();
    for (k, s) in stops.iter().enumerate() {
        out.push((s.at, colour(s.rgba)));
        if let Some(next) = stops.get(k + 1) {
            if (s.mid - 0.5).abs() > 1e-3 && next.at > s.at {
                for j in 1..8 {
                    let at = s.at + (next.at - s.at) * j as f32 / 8.0;
                    out.push((at, colour(wavy_sdk::gradient_at(&values, at))));
                }
            }
        }
    }
    out
}

/// What a shape is painted with: a colour, or a gradient in the layer's own
/// space. tiny-skia paints with it here, the card's stage there.
#[derive(Clone, Debug)]
pub enum Ink {
    Colour(Color),
    Ramp(Arc<Ramp>),
}

impl Ink {
    /// A gradient from `from` to `to` through stops at so much of the way
    /// (0 to 1); a `round` one, about `from` as far as `reach`.
    pub fn ramp(round: bool, from: (f32, f32), to: (f32, f32), reach: f32, stops: &[(f32, Color)]) -> Ink {
        let held = |c: &Color| [c.red(), c.green(), c.blue(), c.alpha()];
        Ink::Ramp(Arc::new(Ramp { round, from: [from.0, from.1], to: [to.0, to.1], reach, stops: stops.iter().map(|(at, c)| (*at, held(c))).collect() }))
    }

    /// As tiny-skia paints with it; None for a gradient it cannot make.
    pub fn shader(&self) -> Option<Shader<'static>> {
        let ramp = match self {
            Ink::Colour(c) => return Some(Shader::SolidColor(*c)),
            Ink::Ramp(ramp) => ramp,
        };
        let point = |p: [f32; 2]| Point::from_xy(p[0], p[1]);
        let (from, to) = (point(ramp.from), point(ramp.to));
        let stops: Vec<Stop> = ramp.stops.iter().map(|&(at, c)| Stop::new(at, Color::from_rgba(c[0], c[1], c[2], c[3]).unwrap_or(Color::BLACK))).collect();
        if ramp.round {
            RadialGradient::new(from, 0.0, from, ramp.reach, stops, SpreadMode::Pad, Sk::identity())
        } else {
            LinearGradient::new(from, to, stops, SpreadMode::Pad, Sk::identity())
        }
    }
}

/// What a gradient paints with, from `start` to `end` in the layer's own
/// space.
pub fn ink(g: &ShapeGradient, start: (f64, f64), end: (f64, f64), opacity: f32) -> Ink {
    let drawn = drawn_stops(&g.stops, opacity);
    let reach = (end.0 - start.0).hypot(end.1 - start.1);
    if !(reach > 1e-6) || !reach.is_finite() || drawn.len() < 2 {
        // Start and End on one spot: the last colour all over.
        return Ink::Colour(drawn.last().map_or(Color::BLACK, |s| s.1));
    }
    let at = |p: (f64, f64)| (p.0 as f32, p.1 as f32);
    Ink::ramp(g.kind == RADIAL, at(start), at(end), reach as f32, &drawn)
}

/// The layer's Gradient Fill (or Stroke) at `t`, in its own space; None for a
/// solid colour.
pub fn ink_at(l: &Layer, frames: &Frames, li: usize, t: f64, stroke: bool, b: Rect) -> Option<Ink> {
    let g = gradient_of(l, stroke)?;
    let (start, end) = points_at(l, frames, li, t, stroke, b);
    Some(ink(&g, start, end, 1.0))
}

/// Whether the layer strokes at all: a stroke as wide as something, and a
/// colour that shows or a gradient.
pub fn strokes(l: &Layer) -> bool {
    l.stroke_width > 0.0 && (l.stroke_color.alpha > 0 || gradient_of(l, true).is_some())
}

#[cfg(test)]
mod tests {
    use super::*;
    use wavy_core::project::slot;

    fn square(kind_of_fill: i32) -> Layer {
        let mut l = Layer::new();
        l.kind = "shape".into();
        l.shape_kind = "rect".into();
        l.p[slot::SHAPE_WIDTH].base = 100.0;
        l.p[slot::SHAPE_HEIGHT].base = 100.0;
        if kind_of_fill != SOLID {
            set_gradient(&mut l, false, Some(&ShapeGradient { kind: kind_of_fill, stops: WHITE_TO_BLACK.to_vec() }));
        }
        l
    }

    #[test]
    fn a_gradient_is_kept_and_its_points_made_across_the_shape() {
        let mut l = square(LINEAR);
        let g = gradient_of(&l, false).expect("a gradient fill");
        assert_eq!((g.kind, g.stops.len()), (LINEAR, 2));
        assert!(gradient_of(&l, true).is_none(), "the stroke stays solid");
        ensure_points(&mut l, false, LINEAR, Rect::new(-50.0, -50.0, 100.0, 100.0));
        let s = wavy_core::project::Scene { layers: vec![std::sync::Arc::new(l.clone())], ..Default::default() };
        let f = Frames::new(&s);
        let (a, b) = points_at(&l, &f, 0, 0.0, false, Rect::new(-50.0, -50.0, 100.0, 100.0));
        assert_eq!((a, b), ((-50.0, 0.0), (50.0, 0.0)));
        // A radial one with no points of its own (a script's or a file's)
        // starts from the middle, as one made here does.
        let round = square(RADIAL);
        let (a, b) = points_at(&round, &f, 0, 0.0, false, Rect::new(-50.0, -50.0, 100.0, 100.0));
        assert_eq!((a, b), ((0.0, 0.0), (50.0, 0.0)));
        assert_eq!(point_curve_name("Gradient Fill/End.y").as_deref(), Some("Fill End Point Y"));
        set_gradient(&mut l, false, None);
        assert!(gradient_of(&l, false).is_none() && !l.extra.contains(FILL));
        // A text is no shape: never a gradient.
        let mut text = Layer::new();
        text.extra.insert(FILL, l.extra.get(FILL).cloned().unwrap_or(Json::Null));
        assert!(gradient_of(&text, false).is_none());
    }

    /// Drawn: a 100 x 60 box filled red to blue from its left edge to its
    /// right, its 10 px stroke green to yellow from top to bottom.
    #[test]
    fn a_box_is_filled_and_stroked_along_its_gradients() {
        use std::sync::Arc;
        let mut l = Layer::new();
        l.kind = "rect".into();
        l.duration = 10.0;
        l.p[slot::SHAPE_WIDTH].base = 100.0;
        l.p[slot::SHAPE_HEIGHT].base = 60.0;
        l.p[slot::POSITION_X].base = 100.0;
        l.p[slot::POSITION_Y].base = 50.0;
        l.stroke_width = 10.0;
        l.stroke_mode = 2;
        let red_to_blue = ShapeGradient { kind: LINEAR, stops: vec![GradientStop::new(0.0, [1.0, 0.0, 0.0, 1.0]), GradientStop::new(1.0, [0.0, 0.0, 1.0, 1.0])] };
        let green_to_yellow = ShapeGradient { kind: LINEAR, stops: vec![GradientStop::new(0.0, [0.0, 1.0, 0.0, 1.0]), GradientStop::new(1.0, [1.0, 1.0, 0.0, 1.0])] };
        set_gradient(&mut l, false, Some(&red_to_blue));
        set_gradient(&mut l, true, Some(&green_to_yellow));
        let probe = wavy_core::project::Scene { width: 200, height: 100, fps: 30, frames: 10, layers: vec![Arc::new(l.clone())], ..Default::default() };
        let b = crate::shapes::bounds(&l, &Frames::new(&probe), 0, 0.0).expect("its box");
        // The fill across the box's middle line, the stroke from its top to its bottom.
        ensure_points(&mut l, false, LINEAR, Rect::new(b.x + 10.0, b.y + 10.0, b.w - 20.0, b.h - 20.0));
        for (end, (x, y)) in [(false, (b.center().0, b.y)), (true, (b.center().0, b.bottom()))] {
            for (axis, v) in [(0, x), (1, y)] {
                l.add_extra(&point_curve(true, end, axis), v);
            }
        }
        let s = wavy_core::project::Scene { width: 200, height: 100, fps: 30, frames: 10, layers: vec![Arc::new(l)], ..Default::default() };
        let picture = crate::Renderer::new().render(&s, 0.0, 200, 100);
        let at = |x: u32, y: u32| picture.pixel(x, y).map_or([0; 4], |p| [p.red(), p.green(), p.blue(), p.alpha()]);
        // Inside the fill (the stroke covers 45 to 55 and 145 to 155).
        let (left, right) = (at(65, 50), at(135, 50));
        assert!(left[0] > 200 && left[2] < 60, "red at the left: {left:?}");
        assert!(right[2] > 200 && right[0] < 60, "blue at the right: {right:?}");
        let (top, bottom) = (at(100, 20), at(100, 80));
        assert!(top[1] > 200 && top[0] < 80 && top[2] < 40, "green along the top: {top:?}");
        assert!(bottom[0] > 200 && bottom[1] > 200, "yellow along the bottom: {bottom:?}");
    }

    /// A shape in a Gradient Fill, a Gradient Stroke or a Gradient effect of one
    /// colour all over is that colour: at any opacity, in any blend, the same
    /// picture as the shape in the colour itself.
    #[test]
    fn a_gradient_fades_with_its_layer() {
        use std::sync::Arc;
        let ink = wavy_core::project::Color::rgba8(64, 96, 128, 255);
        let one = |a: f32| ShapeGradient { kind: LINEAR, stops: vec![GradientStop::new(0.0, [64.0 / 255.0, 96.0 / 255.0, 128.0 / 255.0, a]), GradientStop::new(1.0, [64.0 / 255.0, 96.0 / 255.0, 128.0 / 255.0, a])] };
        let square = |half: f64, colour: wavy_core::project::Color| {
            let mut l = Layer::new();
            l.kind = "rect".into();
            l.duration = 10.0;
            l.p[slot::SHAPE_WIDTH].base = half * 2.0;
            l.p[slot::SHAPE_HEIGHT].base = half * 2.0;
            l.p[slot::POSITION_X].base = 50.0;
            l.p[slot::POSITION_Y].base = 50.0;
            l.color = colour;
            l
        };
        let seen = |l: Layer| {
            let under = square(50.0, wavy_core::project::Color::rgba8(192, 128, 64, 255));
            let s = wavy_core::project::Scene { width: 100, height: 100, fps: 30, frames: 10, layers: vec![Arc::new(l), Arc::new(under)], ..Default::default() };
            crate::Renderer::new().render(&s, 0.0, 100, 100).data().to_vec()
        };
        for blend in ["normal", "multiply", "screen"] {
            for opacity in [1.0, 0.75, 0.3, 0.0] {
                let mut plain = square(30.0, ink);
                (plain.p[slot::OPACITY].base, plain.blend_mode) = (opacity, blend.into());
                let expected = seen(plain.clone());
                let mut filled = plain.clone();
                set_gradient(&mut filled, false, Some(&one(1.0)));
                let mut effect = plain.clone();
                effect.applied_effects.insert("Gradient", Json::Bool(true));
                effect.effect_order = vec![Json::String("Gradient".into())];
                let mut o = Object::new();
                for (k, v) in [("start", "#ff406080"), ("end", "#ff406080")] {
                    o.insert(k, Json::String(v.into()));
                }
                effect.surface_effects.insert("Gradient", Json::Object(o));
                let mut stroked = square(20.0, wavy_core::project::Color::rgba8(0, 0, 0, 0));
                (stroked.p[slot::OPACITY].base, stroked.blend_mode, stroked.stroke_width, stroked.stroke_mode) = (opacity, blend.into(), 8.0, 2);
                stroked.stroke_color = ink;
                let line = seen(stroked.clone());
                set_gradient(&mut stroked, true, Some(&one(1.0)));
                for (what, l, like) in [("fill", filled, &expected), ("effect", effect, &expected), ("stroke", stroked, &line)] {
                    let got = seen(l);
                    let off = got.iter().zip(like).map(|(a, b)| a.abs_diff(*b)).max().unwrap_or(0);
                    assert!(off <= 2, "{what}, {blend} at {opacity}: {off} off");
                }
            }
        }
    }

    #[test]
    fn a_halfway_point_off_the_middle_bends_the_blend() {
        let even = drawn_stops(&WHITE_TO_BLACK, 1.0);
        assert_eq!(even.len(), 2);
        let mut bent = WHITE_TO_BLACK;
        bent[0].mid = 0.2;
        assert_eq!(drawn_stops(&bent, 1.0).len(), 9);
    }
}
