//! The surface effects (surface_effects.cpp, engine.cpp): Fill, Gradient
//! and Stroke. Each is a pass over a layer's raster in straight float --
//! the Fill and the Gradient wavy_core's grade.rs, the Stroke the exact
//! distance fields of fields.rs blended by stroke.rs, as the Qt program
//! calls them -- unless it can be drawn as part of the layer: a Fill or a
//! Gradient at the head of the chain of a layer drawn in one flat colour
//! is the colour it is drawn with (foldedEffects, layerDrawingBrush), and a
//! Stroke on plain text strokes its letters (vectorEffectStroke).

use tiny_skia::{Color, Paint};
use wavy_core::project::{settings, Color as QColor, Json, Layer, Object};

use crate::effects::{effect_order, rows};
use crate::pixels::Image;
use crate::raster::Rect;
use crate::shapegradient::Ink;

/// The effect's settings (the layer's surfaceEffects entry).
pub fn kept<'a>(l: &'a Layer, name: &str) -> Option<&'a Object> {
    l.surface_effects.get(name).and_then(Json::as_object)
}

/// Applied, and not hidden.
pub fn on(l: &Layer, name: &str) -> bool {
    l.applied_effects.bool_or(name, false) && !l.hidden_effects.bool_or(name, false)
}

/// QJsonValue::toInt(default).
pub fn int_of(v: Option<&Json>, default: i32) -> i32 {
    match v {
        Some(Json::Integer(i)) => i32::try_from(*i).unwrap_or(default),
        Some(Json::Double(d)) => {
            let i = *d as i32;
            if f64::from(i) == *d {
                i
            } else {
                default
            }
        }
        _ => default,
    }
}

/// QJsonValue::toString(default) read as a QColor; a keyed one as worked out
/// for the frame (settings::shown_at).
pub fn colour_of(s: Option<&Object>, key: &str, default: &str) -> QColor {
    match s.and_then(|s| s.get(key)) {
        Some(v @ (Json::String(_) | Json::Array(_))) => settings::colour_of(v),
        _ => QColor::from_str(default),
    }
}

fn double_of(s: Option<&Object>, key: &str, default: f64) -> f64 {
    s.map_or(default, |s| s.double_or(key, default))
}

/// `std::clamp` as MSVC has it.
fn clamp(v: f64, lo: f64, hi: f64) -> f64 {
    if hi < v {
        hi
    } else if v < lo {
        lo
    } else {
        v
    }
}

/// solidFillLayer: drawn in one flat colour, so a colour effect can be the
/// colour it is drawn with.
fn solid_fill_layer(l: &Layer) -> bool {
    if if l.kind == "text" { !crate::text::layer_strokes(l).is_empty() } else { l.stroke_width > 0.0 } {
        return false;
    }
    if l.kind == "text" {
        if !l.rich_html.is_empty() {
            return false;
        }
        let animated = l.character_animation.get("enabled").is_some_and(|v| v.to_bool(false));
        // Letters drawn apart (animated, or stood along a path) are not one fill.
        if animated && !l.hidden_effects.bool_or("Text-Animation", false) || crate::textpath::applied(l) {
            return false;
        }
        return true;
    }
    l.kind == "fill" || l.kind == "shape"
}

/// foldedEffects: the Fill and Gradient at the head of the chain that are
/// drawn as the layer's colour.
pub fn folded_effects(l: &Layer) -> Vec<String> {
    let mut folded = Vec::new();
    if !l.applied_effects.bool_or("Fill", false) && !l.applied_effects.bool_or("Gradient", false) {
        return folded;
    }
    if !solid_fill_layer(l) {
        return folded;
    }
    for name in effect_order(l) {
        if l.hidden_effects.bool_or(&name, false) {
            continue;
        }
        let applied = match name.as_str() {
            "Gaussian Blur" => l.blur != 0.0,
            "Glow" => l.glow != 0.0,
            "Drop Shadow" => l.shadow != 0.0,
            _ => on(l, &name),
        };
        if !applied {
            continue;
        }
        // One let through in part is laid over what it was given.
        if (name != "Fill" && name != "Gradient") || settings::opacity(l, &name) < 1.0 {
            break;
        }
        folded.push(name);
    }
    folded
}

pub fn vector_fill(l: &Layer) -> bool {
    folded_effects(l).iter().any(|n| n == "Fill")
}

pub fn vector_gradient(l: &Layer) -> bool {
    folded_effects(l).iter().any(|n| n == "Gradient")
}

/// vectorEffectStroke: a Stroke on plain text, with nothing before it that
/// changes the letters' pixels, strokes the letters themselves.
pub fn vector_stroke(l: &Layer) -> bool {
    // (What is quickly told first: it is asked of every layer at every moment.)
    if l.kind != "text" || !on(l, "Stroke") || settings::opacity(l, "Stroke") < 1.0 {
        return false;
    }
    for name in effect_order(l) {
        if name == "Stroke" {
            break;
        }
        if l.hidden_effects.bool_or(&name, false) {
            continue;
        }
        if l.applied_effects.bool_or(&name, false) {
            return false;
        }
        if (name == "Gaussian Blur" && l.blur > 0.0) || (name == "Glow" && l.glow > 0.0) || (name == "Drop Shadow" && l.shadow > 0.0) {
            return false;
        }
    }
    crate::text::layer_strokes(l).is_empty() && (!on(l, "Gradient") || vector_gradient(l)) && (!on(l, "Fill") || vector_fill(l))
}

/// The Fill, Gradient or Tint that needs the layer's pixels (paintComposition's
/// `gradient`).
pub fn colour_pass(l: &Layer) -> bool {
    (on(l, "Gradient") && !vector_gradient(l)) || (on(l, "Fill") && !vector_fill(l)) || on(l, "Tint")
}

/// The Stroke that needs the layer's pixels.
pub fn stroke_pass_on(l: &Layer) -> bool {
    on(l, "Stroke") && !vector_stroke(l)
}

/// strokeOutwardReach: how far the Stroke reaches past the layer, held to
/// steps of 24 so nudging its width keeps the raster's size.
pub fn stroke_outward_reach(l: &Layer) -> f64 {
    let s = kept(l, "Stroke");
    let mode = int_of(s.and_then(|s| s.get("mode")), 1).clamp(0, 2);
    let width = clamp(double_of(s, "width", 4.0), 0.0, 200.0);
    let reach = match mode {
        0 => 0.0,
        2 => width / 2.0,
        _ => width,
    };
    if reach > 0.0 {
        (reach / 24.0).ceil() * 24.0
    } else {
        0.0
    }
}

/// How far from a pixel the Stroke looks for the edge it paints it for, on
/// whichever side of that it lies.
pub fn stroke_reads(l: &Layer) -> f64 {
    let s = kept(l, "Stroke");
    let width = clamp(double_of(s, "width", 4.0), 0.0, 200.0);
    if int_of(s.and_then(|s| s.get("mode")), 1) == 2 { width / 2.0 } else { width }
}

/// fillPass: every colour the Fill's, every alpha times its opacity
/// (straight float).
pub fn fill_pass(image: &mut Image, l: &Layer) {
    let s = kept(l, "Fill");
    let colour = colour_of(s, "color", "#ffffff");
    let [r, g, b, a] = colour.rgba_f();
    let opacity = clamp(double_of(s, "opacity", 100.0) / 100.0, 0.0, 1.0) * f64::from(a);
    let (w, h) = (image.width, image.height);
    let px = image.floats_mut();
    // SAFETY: the picture is w x h, four floats a pixel.
    unsafe { wavy_core::grade::fill(px.as_mut_ptr(), w as isize * 4, w, h, [r, g, b], opacity, rows()) };
}

/// gradientPass: each colour moved `amount` of the way to the gradient's
/// colour there; `b` the layer's box in the raster's pixels.
pub fn gradient_pass(image: &mut Image, l: &Layer, b: Rect) {
    let s = kept(l, "Gradient");
    let (start, end) = (colour_of(s, "start", "#ff6a00"), colour_of(s, "end", "#6633ff"));
    let angle = double_of(s, "angle", 0.0) * std::f64::consts::PI / 180.0;
    let (dx, dy) = (angle.cos(), angle.sin());
    let span = 1f64.max(dx.abs() * b.w + dy.abs() * b.h);
    let amount = clamp(double_of(s, "amount", 100.0) / 100.0, 0.0, 1.0);
    if amount == 0.0 {
        return;
    }
    let radial = int_of(s.and_then(|s| s.get("type")), 0) == 1;
    let (cx, cy) = b.center();
    let radius = 1f64.max(b.w.max(b.h) / 2.0);
    let [ar, ag, ab, _] = start.rgba_f();
    let [br, bg, bb, _] = end.rgba_f();
    let g = wavy_core::grade::Gradient {
        center_x: cx,
        center_y: cy,
        dx,
        dy,
        span,
        radius,
        amount,
        start: [f64::from(ar), f64::from(ag), f64::from(ab)],
        end: [f64::from(br), f64::from(bg), f64::from(bb)],
        radial: i32::from(radial),
    };
    let (w, h) = (image.width, image.height);
    let px = image.floats_mut();
    // SAFETY: as above.
    unsafe { wavy_core::grade::gradient(px.as_mut_ptr(), w as isize * 4, w, h, &g, rows()) };
}

/// The distance from each pixel to the nearest one that is (`inside`) or
/// is not covered.
fn distance_field(image: &Image, inside: bool) -> Vec<f32> {
    let (w, h) = (image.width, image.height);
    let mut d = vec![0f32; w.max(0) as usize * h.max(0) as usize];
    let px = image.floats();
    // SAFETY: the picture is w x h, the field as many floats.
    unsafe { wavy_core::fields::distance_field(px.as_ptr(), w as isize * 4, w, h, inside, d.as_mut_ptr(), rows(), crate::effects::each()) };
    d
}

/// strokePass: the Stroke from the layer's edge, inside, outside or on it,
/// as far as its width (times the raster's scale) reaches.
pub fn stroke_pass(image: &mut Image, l: &Layer, scale: f64) {
    let s = kept(l, "Stroke");
    let width = (clamp(double_of(s, "width", 4.0), 0.0, 200.0) * scale) as f32;
    if width <= 0.0 {
        return;
    }
    let mode = int_of(s.and_then(|s| s.get("mode")), 1).clamp(0, 2);
    let colour = colour_of(s, "color", "#ffffff");
    let only = s.map_or(false, |s| s.bool_or("strokeOnly", false));
    if colour.alpha >> 8 == 0 {
        if only {
            image.floats_mut().iter_mut().for_each(|v| *v = 0.0);
        }
        return;
    }
    let out = if mode == 0 { None } else { Some(distance_field(image, true)) };
    let inn = if mode == 1 { None } else { Some(distance_field(image, false)) };
    let radius = if mode == 2 { width / 2.0 } else { width };
    let (w, h) = (image.width, image.height);
    let paint = colour.rgba_f();
    let px = image.floats_mut();
    // SAFETY: the picture and the fields are w x h.
    unsafe {
        wavy_core::stroke::blend(
            px.as_mut_ptr(),
            w as isize * 4,
            w,
            h,
            inn.as_ref().map_or(std::ptr::null(), |f| f.as_ptr()),
            out.as_ref().map_or(std::ptr::null(), |f| f.as_ptr()),
            radius + 0.5,
            paint,
            only,
            rows(),
        )
    };
}

/// blendedTowards: `base` moved `amount` of the way to `towards`, its own
/// alpha kept.
fn blended(base: [f32; 4], towards: [f32; 4], amount: f64) -> Color {
    let mix = |a: f32, b: f32| (f64::from(a) * (1.0 - amount) + f64::from(b) * amount) as f32;
    Color::from_rgba(mix(base[0], towards[0]), mix(base[1], towards[1]), mix(base[2], towards[2]), base[3]).unwrap_or(Color::BLACK)
}

/// The colour or gradient a layer is drawn with, as tiny-skia paints with it.
pub fn drawing_paint(l: &Layer, b: Rect) -> Paint<'static> {
    let mut paint = Paint { anti_alias: true, ..Paint::default() };
    let [r, g, b_, a] = l.color.rgba_f();
    paint.set_color(Color::from_rgba(r, g, b_, a).unwrap_or(Color::BLACK));
    if let Some(shader) = drawing_ink(l, b).shader() {
        paint.shader = shader;
    }
    paint
}

/// layerDrawingBrush: the colour a layer is drawn with, its folded Fill and
/// Gradient in it; `b` the box the gradient spans, in the layer's space.
pub fn drawing_ink(l: &Layer, b: Rect) -> Ink {
    let mut base = l.color.rgba_f();
    let colour = |c: [f32; 4]| Ink::Colour(Color::from_rgba(c[0], c[1], c[2], c[3]).unwrap_or(Color::BLACK));
    let mut ink = colour(base);
    for name in folded_effects(l) {
        if name == "Fill" {
            let s = kept(l, "Fill");
            let c = colour_of(s, "color", "#ffffff").rgba_f();
            let opacity = clamp(double_of(s, "opacity", 100.0) / 100.0, 0.0, 1.0);
            base = [c[0], c[1], c[2], (f64::from(base[3]) * f64::from(c[3]) * opacity) as f32];
            ink = colour(base);
            continue;
        }
        let s = kept(l, "Gradient");
        let (from, to) = (colour_of(s, "start", "#ff6a00").rgba_f(), colour_of(s, "end", "#6633ff").rgba_f());
        let amount = clamp(double_of(s, "amount", 100.0) / 100.0, 0.0, 1.0);
        let stops = [(0.0, blended(base, from, amount)), (1.0, blended(base, to, amount))];
        let (cx, cy) = b.center();
        ink = if int_of(s.and_then(|s| s.get("type")), 0) == 1 {
            let radius = 1f64.max(b.w.max(b.h) / 2.0) as f32;
            Ink::ramp(true, (cx as f32, cy as f32), (cx as f32, cy as f32), radius, &stops)
        } else {
            let angle = double_of(s, "angle", 0.0) * std::f64::consts::PI / 180.0;
            let (ax, ay) = (angle.cos(), angle.sin());
            let span = 1f64.max(ax.abs() * b.w + ay.abs() * b.h);
            let from = ((cx - ax * span / 2.0) as f32, (cy - ay * span / 2.0) as f32);
            let to = ((cx + ax * span / 2.0) as f32, (cy + ay * span / 2.0) as f32);
            Ink::ramp(false, from, to, 0.0, &stops)
        };
    }
    ink
}
