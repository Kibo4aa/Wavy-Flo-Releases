//! The Layer menu's own commands (main.cpp's layersMenu): particle layers
//! from a preset and every particle layer made 3D; the ready-made shapes; a
//! shape broken open into points, and its fill and stroke; a fill layer's
//! colour; a group seeing through the Main's camera and lights; the layer's
//! masks; 3D; the Time menu's commands on the layer chosen.

use crate::modal::ShowModal as _;
use std::sync::Arc;

use eframe::egui;
use tiny_skia::{PathBuilder, Transform as Sk};
use wavy_core::edit;
use wavy_core::project::{Color, Json, Wtf8};

use crate::app::State;
use crate::properties::Tab as Page;

/// A dialog of the Layer menu, open on a layer (by id).
pub enum Dialog {
    /// Shape Appearance: fill on, closed, fill colour, stroke width and colour.
    Appearance { layer: Wtf8, fill: bool, closed: bool, fill_colour: [f32; 4], stroke: f64, stroke_colour: [f32; 4] },
}

fn colour_of(c: [f32; 4]) -> Color {
    let b = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as i32;
    Color::rgba8(b(c[0]) as u8, b(c[1]) as u8, b(c[2]) as u8, b(c[3]) as u8)
}

/// The layer the menu works on: the chosen one, unlocked.
fn chosen(s: &State) -> Option<usize> {
    s.chosen.filter(|&i| i < s.scene.layers.len())
}

/// A circle of four quarter curves; the other way round when `back`, which
/// makes it a hole in what it lies in.
fn circle(pb: &mut PathBuilder, cx: f32, cy: f32, r: f32, back: bool) {
    const K: f32 = 0.552_284_8;
    let k = r * K;
    pb.move_to(cx + r, cy);
    if back {
        pb.cubic_to(cx + r, cy - k, cx + k, cy - r, cx, cy - r);
        pb.cubic_to(cx - k, cy - r, cx - r, cy - k, cx - r, cy);
        pb.cubic_to(cx - r, cy + k, cx - k, cy + r, cx, cy + r);
        pb.cubic_to(cx + k, cy + r, cx + r, cy + k, cx + r, cy);
    } else {
        // Clockwise on the screen: down, left, up and round.
        pb.cubic_to(cx + r, cy + k, cx + k, cy + r, cx, cy + r);
        pb.cubic_to(cx - k, cy + r, cx - r, cy + k, cx - r, cy);
        pb.cubic_to(cx - r, cy - k, cx - k, cy - r, cx, cy - r);
        pb.cubic_to(cx + k, cy - r, cx + r, cy - k, cx + r, cy);
    }
    pb.close();
}

/// Twice the signed area: above nought, clockwise on the screen.
fn area(points: &[(f32, f32)]) -> f32 {
    (0..points.len()).map(|i| {
        let (a, b) = (points[i], points[(i + 1) % points.len()]);
        a.0 * b.1 - b.0 * a.1
    }).sum()
}

/// A closed polygon, clockwise on the screen.
fn polygon(pb: &mut PathBuilder, points: &[(f32, f32)]) {
    let mut points = points.to_vec();
    if area(&points) < 0.0 {
        points.reverse();
    }
    pb.move_to(points[0].0, points[0].1);
    for &(x, y) in &points[1..] {
        pb.line_to(x, y);
    }
    pb.close();
}

/// A rounded rectangle, clockwise on the screen.
fn rounded(pb: &mut PathBuilder, x: f32, y: f32, w: f32, h: f32, r: f32) {
    let k = r * (1.0 - 0.552_284_8);
    pb.move_to(x + r, y);
    pb.line_to(x + w - r, y);
    pb.cubic_to(x + w - k, y, x + w, y + k, x + w, y + r);
    pb.line_to(x + w, y + h - r);
    pb.cubic_to(x + w, y + h - k, x + w - k, y + h, x + w - r, y + h);
    pb.line_to(x + r, y + h);
    pb.cubic_to(x + k, y + h, x, y + h - k, x, y + h - r);
    pb.line_to(x, y + r);
    pb.cubic_to(x, y + k, x + k, y, x + r, y);
    pb.close();
}

/// The ready-made shapes (addShapePreset's): their names and labels.
pub const SHAPE_PRESETS: [(&str, &str); 7] =
    [("triangle", "Triangle"), ("heart", "Heart"), ("plus", "Plus"), ("arrow", "Arrow"), ("ring", "Ring"), ("gear", "Gear"), ("bubble", "Speech Bubble")];

/// A speech bubble: its box and tail united into one outline, as Qt's
/// box.united(tail) makes it (the rounded corners flattened, as Qt's path
/// clipper flattens them), so a stroke goes round the whole of it.
fn speech_bubble() -> Option<tiny_skia::Path> {
    let mut boxed = PathBuilder::new();
    rounded(&mut boxed, -110.0, -70.0, 220.0, 140.0, 28.0);
    let mut tail = PathBuilder::new();
    polygon(&mut tail, &[(-50.0, 60.0), (-70.0, 112.0), (0.0, 64.0)]);
    let flat = |pb: PathBuilder| pb.finish().map(|p| wavy_render::booleans::flatten(&p, &|x, y| (x, y))).unwrap_or_default();
    let united = wavy_render::booleans::combine(&[flat(boxed), flat(tail)], "unite")?;
    wavy_render::booleans::path_of(&united, 0.0, 0.0)
}

/// addShapePreset: a ready-made shape layer. A ring's and a gear's holes are
/// contours turned the other way round; a speech bubble is one outline.
pub fn add_shape_preset(s: &mut State, name: &str) {
    if name == "triangle" {
        s.add("polygon");
        if let Some(c) = s.chosen {
            let l = Arc::make_mut(&mut s.scene.layers[c]);
            l.p[wavy_core::project::slot::SHAPE_POINTS].base = 3.0;
            l.name = Wtf8::from("Triangle");
        }
        return;
    }
    let mut pb = PathBuilder::new();
    match name {
        "heart" => {
            pb.move_to(0.0, 90.0);
            pb.cubic_to(-130.0, 0.0, -105.0, -95.0, -52.0, -95.0);
            pb.cubic_to(-20.0, -95.0, 0.0, -72.0, 0.0, -50.0);
            pb.cubic_to(0.0, -72.0, 20.0, -95.0, 52.0, -95.0);
            pb.cubic_to(105.0, -95.0, 130.0, 0.0, 0.0, 90.0);
            pb.close();
        }
        "plus" => {
            let (a, b) = (100.0, 30.0);
            polygon(&mut pb, &[(-b, -a), (b, -a), (b, -b), (a, -b), (a, b), (b, b), (b, a), (-b, a), (-b, b), (-a, b), (-a, -b), (-b, -b)]);
        }
        "arrow" => polygon(&mut pb, &[(-100.0, -28.0), (20.0, -28.0), (20.0, -70.0), (100.0, 0.0), (20.0, 70.0), (20.0, 28.0), (-100.0, 28.0)]),
        "ring" => {
            circle(&mut pb, 0.0, 0.0, 100.0, false);
            circle(&mut pb, 0.0, 0.0, 62.0, true);
        }
        "gear" => {
            const TEETH: usize = 12;
            let (outer, root) = (100.0f64, 78.0f64);
            let mut body = Vec::new();
            for i in 0..TEETH {
                let step = std::f64::consts::TAU / TEETH as f64;
                let a0 = step * i as f64 - std::f64::consts::FRAC_PI_2;
                for (angle, radius) in [(a0 - step * 0.16, outer), (a0 + step * 0.16, outer), (a0 + step * 0.34, root), (a0 + step * 0.66, root)] {
                    body.push(((angle.cos() * radius) as f32, (angle.sin() * radius) as f32));
                }
            }
            polygon(&mut pb, &body);
            circle(&mut pb, 0.0, 0.0, 34.0, true);
        }
        "bubble" => {}
        _ => return,
    }
    let Some(path) = (if name == "bubble" { speech_bubble() } else { pb.finish() }) else { return };
    let Some(b) = path.compute_tight_bounds() else { return };
    let Some(path) = path.transform(Sk::from_translate(-(b.left() + b.width() / 2.0), -(b.top() + b.height() / 2.0))) else { return };
    let points = wavy_render::shape_points_from_path(&path);
    s.add("shape");
    if let Some(c) = s.chosen {
        let l = Arc::make_mut(&mut s.scene.layers[c]);
        let mut title = name.to_string();
        title[..1].make_ascii_uppercase();
        l.name = Wtf8::from(title);
        l.shape_points = points;
        l.shape_closed = true;
        s.changes += 1;
    }
}

/// Make All Particles 3D: every particle layer of the project in depth at once.
pub fn make_all_particles_3d(s: &mut State) {
    let width = s.scene.width;
    let mut next = s.scene.clone();
    let mut made = 0;
    for l in &mut next.layers {
        if l.kind == "particles" {
            let mut layer = (**l).clone();
            if edit::make_particle_layer_deep(&mut layer, width) {
                *l = Arc::new(layer);
                made += 1;
            }
        }
    }
    if made == 0 {
        s.status = "Every particle layer already stands in depth.".into();
        return;
    }
    s.change(|scene| *scene = next);
    s.status = format!(
        "{made} particle layer{} now 3D, in depth. A 3D layer right beside them in the stack stands among the particles.",
        if made == 1 { " is" } else { "s are" }
    );
}

/// Whether the layer is a shape [`combine_shapes`] takes.
pub(crate) fn combines(l: &wavy_core::project::Layer) -> bool {
    l.kind == "shape" || wavy_render::shape_is_parametric(l)
}

/// booleanShapes: the picked shape layers made one -- united, the top one
/// cutting the rest, where they all overlap, or their overlaps left out --
/// a path shape in the place of the topmost, its looks from the one lowest
/// in the stack, as one step to undo. How many were combined (0: not two).
pub fn combine_shapes(s: &mut State, operation: &str) -> usize {
    let mut picked: Vec<usize> = s.picked.iter().copied().filter(|&i| i < s.scene.layers.len() && combines(&s.scene.layers[i])).collect();
    if let Some(c) = s.chosen.filter(|&c| c < s.scene.layers.len() && combines(&s.scene.layers[c]) && !picked.contains(&c)) {
        picked.push(c);
    }
    picked.sort_unstable();
    if picked.len() < 2 {
        s.status = "Select two or more shape layers (Ctrl-click in the timeline) to combine them.".into();
        return 0;
    }
    let frame = s.scene.frame;
    let frames = wavy_core::project::frame::Frames::new(&s.scene);
    let mut paths = Vec::new();
    for &i in &picked {
        let Some(path) = wavy_render::shape_outline(&s.scene, i, frame) else { continue };
        let world = frames.world_transform(i, frame);
        paths.push(wavy_render::booleans::flatten(&path, &|x, y| world.map(x, y)));
    }
    let Some(result) = wavy_render::booleans::combine(&paths, operation) else { return 0 };
    let (mut left, mut top, mut right, mut bottom) = (f64::MAX, f64::MAX, f64::MIN, f64::MIN);
    for p in result.iter().flatten() {
        left = left.min(p[0]);
        top = top.min(p[1]);
        right = right.max(p[0]);
        bottom = bottom.max(p[1]);
    }
    if result.is_empty() || right <= left || bottom <= top {
        s.status = format!("Nothing is left of those shapes after {operation}.");
        return 0;
    }
    let (cx, cy) = ((left + right) / 2.0, (top + bottom) / 2.0);
    let Some(path) = wavy_render::booleans::path_of(&result, -cx, -cy) else { return 0 };
    let points = wavy_render::shape_points_from_path(&path);
    // Looks come from the shape lowest in the stack, the one the others were laid on.
    let base = s.scene.layers[*picked.last().expect("two")].clone();
    let mut merged = wavy_core::project::Layer::new();
    merged.group_id = base.group_id.clone();
    merged.kind = Wtf8::from("shape");
    merged.shape_kind = Wtf8::from("path");
    let mut title = operation.to_string();
    if let Some(first) = title.get_mut(0..1) {
        first.make_ascii_uppercase();
    }
    merged.name = Wtf8::from(format!("{title} Shape"));
    merged.color = base.color;
    merged.shape_fill = base.shape_fill;
    merged.stroke_width = base.stroke_width;
    merged.stroke_color = base.stroke_color;
    merged.stroke_mode = base.stroke_mode;
    merged.shape_stroke_cap = base.shape_stroke_cap;
    merged.blend_mode = base.blend_mode.clone();
    merged.shape_points = points;
    merged.shape_closed = true;
    merged.p[wavy_core::project::slot::POSITION_X].base = cx;
    merged.p[wavy_core::project::slot::POSITION_Y].base = cy;
    merged.start = base.start;
    merged.duration = base.duration;
    let at = picked[0];
    let gone = picked.clone();
    s.change(move |scene| {
        for &i in gone.iter().rev() {
            scene.layers.remove(i);
        }
        scene.layers.insert(at, Arc::new(merged));
    });
    s.chosen = Some(at);
    s.picked = [at].into_iter().collect();
    s.status = format!("{} shapes combined.", picked.len());
    picked.len()
}

pub fn break_shape_open(s: &mut State) {
    let Some(li) = chosen(s) else { return };
    let l = &s.scene.layers[li];
    if !(l.kind == "shape" || wavy_render::shape_is_parametric(l)) {
        return;
    }
    if wavy_render::shape_is_points(l) {
        s.status = "This shape is already points.".into();
        return;
    }
    let Some(path) = wavy_render::shape_outline(&s.scene, li, s.scene.frame) else { return };
    let points = wavy_render::shape_points_from_path(&path);
    let n = points.len();
    s.change(|scene| {
        let l = Arc::make_mut(&mut scene.layers[li]);
        l.shape_points = points;
        l.shape_closed = true;
        l.kind = Wtf8::from("shape");
        l.shape_kind = Wtf8::from("path");
    });
    s.status = format!("Broken open into {n} points. Its width, height and roundness no longer drive it \u{2014} the points do.");
}

/// Shape Appearance...: its fill and stroke, for the chosen shape.
pub fn open_appearance(s: &mut State) {
    let Some(li) = chosen(s) else { return };
    let l = &s.scene.layers[li];
    if l.kind != "shape" && !wavy_render::shape_is_parametric(l) {
        return;
    }
    s.layer_dialog = Some(Dialog::Appearance {
        layer: l.id.clone(),
        fill: l.shape_fill,
        closed: l.shape_closed,
        fill_colour: l.color.rgba_f(),
        stroke: l.stroke_width,
        stroke_colour: l.stroke_color.rgba_f(),
    });
}

/// Fill Layer Color...: the colour dialog on the chosen fill layer.
pub fn open_fill_colour(s: &mut State) {
    let Some(li) = chosen(s).filter(|&i| s.scene.layers[i].kind == "fill") else { return };
    let l = &s.scene.layers[li];
    let (id, now) = (l.id.clone(), l.color.rgba_f());
    let set = move |s: &mut State, colour: [f32; 4]| {
        let Some(i) = s.scene.layers.iter().position(|l| l.id == id) else { return };
        Arc::make_mut(&mut s.scene.layers[i]).color = colour_of(colour);
    };
    s.colour_ask = Some(Box::new(crate::colorpick::Ask { title: "Fill Layer Color", alpha: true, now, project: true, set: Box::new(set) }));
}

/// Every frame: the dialog open, if one is.
pub fn dialog(ctx: &egui::Context, s: &mut State) {
    let Some(mut d) = s.layer_dialog.take() else { return };
    let id = match &d {
        Dialog::Appearance { layer, .. } => layer.clone(),
    };
    let Some(li) = s.scene.layers.iter().position(|l| l.id == id) else { return };
    let mut open = true;
    let mut keep = true;
    match &mut d {
        Dialog::Appearance { fill, closed, fill_colour, stroke, stroke_colour, .. } => {
            let mut answer = None;
            egui::Window::new("Shape Appearance").collapsible(false).resizable(false).open(&mut open).show_modal(ctx, |ui| {
                ui.checkbox(fill, "Enable Fill");
                ui.checkbox(closed, "Closed Path");
                ui.horizontal(|ui| {
                    ui.label("Fill Color");
                    crate::theme::colour_button(ui, fill_colour, "Fill Color", true);
                });
                ui.horizontal(|ui| {
                    ui.label("Stroke Width");
                    ui.add(crate::params::DialogNumber::new(stroke).range(0.0..=1000.0).max_decimals(1));
                });
                ui.horizontal(|ui| {
                    ui.label("Stroke Color");
                    crate::theme::colour_button(ui, stroke_colour, "Stroke Color", true);
                });
                if let Some(ok) = crate::modal::ok_cancel(ui, "OK") {
                    answer = Some(ok);
                }
            });
            match answer {
                Some(true) => {
                    let (fill, closed, colour, stroke, stroke_colour) = (*fill, *closed, colour_of(*fill_colour), *stroke, colour_of(*stroke_colour));
                    s.change(|scene| {
                        let l = Arc::make_mut(&mut scene.layers[li]);
                        l.shape_fill = fill;
                        l.shape_closed = closed;
                        l.color = colour;
                        l.stroke_color = stroke_colour;
                        l.stroke_width = stroke;
                    });
                    keep = false;
                }
                Some(false) => keep = false,
                None => {}
            }
        }
    }
    if keep && open {
        s.layer_dialog = Some(d);
    }
}

/// Group Shares the Main's Camera and Lights, for the chosen group.
pub fn toggle_shared_view(s: &mut State) {
    let Some(li) = chosen(s).filter(|&i| s.scene.layers[i].kind == "group") else { return };
    let on = !s.scene.layers[li].shares_main_view;
    s.change(|scene| Arc::make_mut(&mut scene.layers[li]).shares_main_view = on);
    s.status = if on {
        "The group's 3D layers are seen through the Main's camera and lit by its lights.".into()
    } else {
        "The group is its own Main: its own camera, and no light from outside.".into()
    };
}

/// 3D Layer: the chosen layer in depth or flat, and every picked one the way it goes.
pub fn toggle_3d(s: &mut State) {
    let Some(li) = chosen(s) else { return };
    let l = &s.scene.layers[li];
    if matches!(l.kind.as_bytes(), b"camera" | b"light") || l.locked {
        return;
    }
    let on = !l.three_d;
    let mut targets = s.targets();
    if !targets.contains(&li) {
        targets.push(li);
    }
    s.change(|scene| {
        for &i in &targets {
            if matches!(scene.layers[i].kind.as_bytes(), b"camera" | b"light") {
                continue;
            }
            let l = Arc::make_mut(&mut scene.layers[i]);
            crate::edit::set_three_d(l, on);
            l.expanded = true;
            l.transform_expanded = true;
        }
    });
}

/// Layer > Masks: each mask of the chosen layer, on or off, inverted or
/// not, or taken away.
pub fn masks_menu(ui: &mut egui::Ui, s: &mut State) {
    let Some(li) = chosen(s) else {
        ui.label("Select a layer first.");
        return;
    };
    let masks = s.scene.layers[li].masks.clone();
    if masks.is_empty() {
        ui.label("This layer has no masks.");
        return;
    }
    for (i, mask) in masks.iter().enumerate() {
        let o = mask.as_object();
        let name = o.map(|o| o.text("name").to_string()).filter(|n| !n.is_empty()).unwrap_or_else(|| format!("Mask {}", i + 1));
        let enabled = o.is_none_or(|o| o.bool_or("enabled", true));
        let inverted = o.is_some_and(|o| o.bool_or("inverted", false));
        ui.menu_button(name, |ui| {
            let set = |s: &mut State, key: &'static str, on: bool| {
                s.change(|scene| {
                    if let Some(Json::Object(m)) = Arc::make_mut(&mut scene.layers[li]).masks.get_mut(i) {
                        m.insert(key, Json::Bool(on));
                    }
                });
            };
            let mut on = enabled;
            if ui.checkbox(&mut on, "Enabled").changed() {
                set(s, "enabled", on);
            }
            let mut inv = inverted;
            if ui.checkbox(&mut inv, "Invert").changed() {
                set(s, "inverted", inv);
            }
            if ui.button("Delete").clicked() {
                s.change(|scene| {
                    edit::remove_layer_mask(Arc::make_mut(&mut scene.layers[li]), i);
                });
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layer_settings_opens_the_tab_that_keeps_them() {
        let mut s = State::for_tests();
        for (kind, page) in [("camera", Page::Lens), ("light", Page::Light), ("shape", Page::Shape), ("particles", Page::Particles)] {
            let group = s.group.clone();
            let li = edit::add_layer(&mut s.scene, kind, &group).expect("a layer");
            s.chosen = Some(li);
            s.picked.clear();
            s.picked.insert(li);
            s.changes += 1;
            layer_settings(&mut s);
            assert_eq!(s.drawers.properties.tab, page, "{kind}: {}", s.status);
        }
    }

    /// Two rectangles overlapping by half, united into one path shape over
    /// both, in the topmost's place; one alone is not combined.
    #[test]
    fn shapes_combined() {
        let mut s = State::for_tests();
        // A new layer goes on top: the first made is then the second.
        edit::add_layer(&mut s.scene, "rect", &Wtf8::new()).expect("a");
        edit::add_layer(&mut s.scene, "rect", &Wtf8::new()).expect("b");
        let width = s.scene.layers[1].p[wavy_core::project::slot::SHAPE_WIDTH].base;
        Arc::make_mut(&mut s.scene.layers[1]).p[wavy_core::project::slot::POSITION_X].base += width / 2.0;
        s.chosen = Some(0);
        assert_eq!(combine_shapes(&mut s, "unite"), 0);
        s.picked = [0, 1].into_iter().collect();
        assert_eq!(combine_shapes(&mut s, "unite"), 2, "{}", s.status);
        assert_eq!(s.scene.layers.len(), 1);
        let l = &s.scene.layers[0];
        assert_eq!((l.shape_kind.to_string().as_str(), l.name.to_string().as_str()), ("path", "Unite Shape"));
        let outline = wavy_render::shape_outline(&s.scene, 0, s.scene.frame).expect("an outline");
        let box_ = outline.bounds();
        assert!((f64::from(box_.width()) - width * 1.5).abs() < 0.5, "{box_:?}");
    }

    /// The ready-made shapes made, centred, their holes holes; a shape
    /// broken open; particles from a preset, in depth.
    #[test]
    fn shapes_and_particles_made() {
        let mut s = State::for_tests();
        for (name, _) in SHAPE_PRESETS {
            add_shape_preset(&mut s, name);
        }
        assert_eq!(s.scene.layers.len(), 7);
        let ring = s.scene.layers.iter().find(|l| l.name.to_string() == "Ring").expect("a ring");
        assert!(ring.shape_points.iter().any(|p| p.as_object().is_some_and(|o| o.bool_or("break", false))), "a ring has a hole");
        // The speech bubble one outline, its tail joined in: 220 wide, 182 high.
        let bubble = s.scene.layers.iter().position(|l| l.name.to_string() == "Bubble").expect("a bubble");
        assert!(!s.scene.layers[bubble].shape_points.iter().any(|p| p.as_object().is_some_and(|o| o.bool_or("break", false))), "one outline");
        let outline = wavy_render::shape_outline(&s.scene, bubble, s.scene.frame).expect("an outline").bounds();
        assert!((f64::from(outline.width()) - 220.0).abs() < 0.5 && (f64::from(outline.height()) - 182.0).abs() < 0.5, "{outline:?}");
        let at = s.scene.layers.iter().position(|l| l.name.to_string() == "Ring").expect("a ring");
        let (cx, cy) = (f64::from(s.scene.width) / 2.0, f64::from(s.scene.height) / 2.0);
        // Only the ring drawn: its middle empty, its band filled.
        for (i, l) in s.scene.layers.iter_mut().enumerate() {
            Arc::make_mut(l).visible = i == at;
        }
        let scene = s.scene.clone();
        let mut r = wavy_render::Renderer::new();
        let picture = r.render(&scene, 0.0, scene.width as u32, scene.height as u32);
        assert_eq!(picture.pixel(cx as u32, cy as u32).map_or(0, |p| p.alpha()), 0, "the hole");
        assert_eq!(picture.pixel((cx + 80.0) as u32, cy as u32).map_or(0, |p| p.alpha()), 255, "the band");
        // A rectangle broken open: points, the same box.
        let li = edit::add_layer(&mut s.scene, "rect", &Wtf8::new()).expect("a rectangle");
        s.chosen = Some(li);
        break_shape_open(&mut s);
        let l = &s.scene.layers[li];
        assert!(l.shape_kind == "path" && l.shape_points.len() >= 4, "{}", s.status);
        // Particles from a preset stand in depth.
        let pi = edit::add_layer(&mut s.scene, "particles/Snow", &Wtf8::new()).expect("snow");
        let p = &s.scene.layers[pi];
        assert!(p.three_d && p.name.to_string().starts_with("Snow "));
        assert!(p.particles.get("depth").is_some_and(|d| d.to_double(0.0) > 0.0));
        let plain = edit::add_layer(&mut s.scene, "particles", &Wtf8::new()).expect("plain");
        assert!(s.scene.layers[plain].three_d);
    }
}

/// Layer > Layer Settings (Ctrl+Shift+Y): where the selected layer's own
/// settings are kept, opened -- a fill's colour, a picture run's Footage
/// Settings, a text layer's Character drawer, or the Properties tab of a
/// camera, a light, a shape or a layer giving off particles. A layer with
/// none of its own says so (layerSettings).
pub fn layer_settings(s: &mut State) {
    let Some(li) = s.chosen.filter(|&i| i < s.scene.layers.len()) else {
        s.status = "Layer Settings: select a layer first.".into();
        return;
    };
    let l = &s.scene.layers[li];
    let name = l.name.to_string();
    let kind = l.kind.to_string();
    let footage = (kind == "image" || kind == "video") && wavy_media::sequence::parse_image_sequence(&l.path.to_string()).is_some();
    let tab = match kind.as_str() {
        "camera" => Some((Page::Lens, "Lens")),
        "light" => Some((Page::Light, "Light")),
        "shape" => Some((Page::Shape, "Shape Settings")),
        _ if kind == "particles" || l.particles_on => Some((Page::Particles, "Particles")),
        _ => None,
    };
    if kind == "fill" {
        open_fill_colour(s);
    } else if kind == "model" {
        crate::modelcmds::open_settings(s);
    } else if footage {
        crate::sequences::open_settings(s);
    } else if kind == "text" {
        crate::drawers::bring(s, "character");
        s.status = format!("{name}: its letters' settings are in the Character drawer.");
    } else if let Some((page, called)) = tab {
        crate::properties::open_tab(s, page);
        s.status = format!("{name}: its settings are in the {called} tab of Properties.");
    } else {
        s.status = format!("{name} has no settings of its own: its properties are in the timeline.");
    }
}
