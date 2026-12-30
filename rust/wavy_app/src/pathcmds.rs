//! Commands that carry things along a layer's paths (main.cpp's
//! emptiesFromPath and followPath / followPathCore): Layer > Empties on Path
//! Points, Empty Along Path, and Layer > Transform > Follow a Path.
//!
//! "The mask chosen in the viewer" is the first mask here: this version has no
//! way yet to choose one.

use crate::modal::ShowModal as _;
use std::sync::Arc;

use eframe::egui;
use wavy_core::edit;
use wavy_core::keys::Key;
use wavy_core::project::frame::Frames;
use wavy_core::project::{slot, Color, Json, KeyList, Layer, Wtf8, MAX_LAYERS_PER_COMPOSITION};

use wavy_script::V;

use crate::app::State;

const ARROW: &str = " \u{203A} ";
const NOTHING: &str = "Select a layer with a mask, or a shape layer, to put Empties on its path.";

fn quoted(text: &str) -> String {
    format!("\"{}\"", text.replace('\\', "\\\\").replace('"', "\\\""))
}

pub fn empties_on_points(s: &mut State) {
    empties(s, false);
}

pub fn empty_along(s: &mut State) {
    empties(s, true);
}

/// emptiesFromPath: Empties the selected layer's path carries -- a mask, else
/// a shape layer's own outline. `along` false: an Empty on each point. True:
/// one Empty going round as its Progress slider goes from 0 to 100 over the
/// layer's time. Expressions hold them there, so whatever moves the layer or
/// keys its Mask Path takes them along. How many were made.
pub fn empties(s: &mut State, along: bool) -> usize {
    let Some(index) = s.chosen.filter(|&i| s.scene.layers.get(i).is_some_and(|l| l.group_id == s.group)) else {
        s.status = NOTHING.into();
        return 0;
    };
    let source = s.scene.layers[index].clone();
    let t = s.scene.frame.round() - source.start;
    // The path: how an expression reaches it, what it is called, and its points.
    let mut reach = String::new();
    let mut label = String::new();
    let mut points: Vec<(f64, f64)> = Vec::new();
    if !source.masks.is_empty() {
        label = source.masks[0].as_object().and_then(|o| o.get("name")).map(Json::to_text).map(|t| t.to_string()).unwrap_or_else(|| "Mask 1".into());
        reach = format!("l.mask({}).maskPath", quoted(&label));
        if let Some(o) = wavy_render::path_outline(&s.scene, index, Some(0), t) {
            points = o.points;
        }
    } else if wavy_render::shape_from_points(&source) || !wavy_render::generator_kind(&source).is_empty() {
        label = "Outline".into();
        reach = "l.content(\"Shape\").path".into();
        if let Some(o) = wavy_render::path_outline(&s.scene, index, None, t) {
            points = o.points;
        }
    }
    if points.is_empty() {
        s.status = NOTHING.into();
        return 0;
    }
    let count = if along { 1 } else { points.len() };
    if s.scene.layers.len() + count > MAX_LAYERS_PER_COMPOSITION {
        s.status = format!("This Main can carry {MAX_LAYERS_PER_COMPOSITION} layers: {count} more would take it past that.");
        return 0;
    }
    let world = Frames::new(&s.scene).world_transform(index, s.scene.frame.round());
    let group = s.group.clone();
    let empty_named = |name: String, at: (f64, f64)| {
        let mut empty = Layer::default();
        empty.kind = Wtf8::from("empty");
        empty.name = Wtf8::from(name);
        empty.id = wavy_core::project::new_id();
        empty.group_id = group.clone();
        empty.structure_id = source.structure_id.clone();
        empty.color = Color::rgba8(0x81, 0x75, 0xee, 255);
        empty.start = source.start;
        empty.duration = source.duration;
        empty.p[0].base = at.0;
        empty.p[1].base = at.1;
        empty
    };
    let from = format!("var l = thisComp.layer({});\n", quoted(&source.name.to_string()));
    let mut made: Vec<Layer> = Vec::new();
    if !along {
        for (i, &p) in points.iter().enumerate() {
            let at = world.map(p.0, p.1);
            let mut empty = empty_named(format!("{} {label} Point {}", source.name, i + 1), at);
            let text = format!("{from}l.toComp({reach}.points()[{i}])");
            edit::set_expression_text(&mut empty.p[0], &text);
            edit::set_expression_text(&mut empty.p[1], &text);
            made.push(empty);
        }
    } else {
        let at = world.map(points[0].0, points[0].1);
        let mut empty = empty_named(format!("{} Along {label}", source.name), at);
        let progress = edit::add_expression_control(&mut empty, "slider", "Progress");
        edit::add_expression_control(&mut empty, "checkbox", "Loop");
        edit::add_expression_control(&mut empty, "checkbox", "Turn Along");
        // Round once over the layer's time, its last frame at 100.
        if let Some(curve) = empty.find_extra(&edit::expression_control_curve(&progress, "Slider")) {
            if let Some(p) = empty.at_mut(curve) {
                p.keys = KeyList::from_keys(&[Key { frame: 0.0, value: 0.0, ..Key::default() }, Key { frame: f64::max(1.0, source.duration.ceil() - 1.0), value: 100.0, ..Key::default() }]);
            }
        }
        let share = "var p = effect(\"Progress\")(\"Slider\") / 100;\nif (effect(\"Loop\")(\"Checkbox\") == 1) { p = p - Math.floor(p); }\np = clamp(p, 0, 1);\n";
        let position = format!("{from}{share}l.toComp({reach}.pointOnPath(p))");
        let turn = format!(
            "{from}{share}if (effect(\"Turn Along\")(\"Checkbox\") == 1) {{\n  var w = l.toCompVec({reach}.tangentOnPath(p));\n  value + radiansToDegrees(Math.atan2(w[1], w[0]));\n}} else value"
        );
        edit::set_expression_text(&mut empty.p[0], &position);
        edit::set_expression_text(&mut empty.p[1], &position);
        edit::set_expression_text(&mut empty.p[slot::ROTATION], &turn);
        made.push(empty);
    }
    let first = made[0].name.to_string();
    let source_name = source.name.to_string();
    s.change(|scene| {
        for (k, empty) in made.into_iter().enumerate() {
            scene.layers.insert(index + k, Arc::new(empty));
        }
        scene.selected = index as i32;
    });
    s.chosen = Some(index);
    s.picked = (index..index + count).collect();
    s.keys.clear();
    s.status = if along {
        format!("{first} goes along {source_name}'s {label}: key its Progress to time the trip.")
    } else {
        format!("{count} Empties stand on the points of {source_name}'s {label}.")
    };
    count
}

// ---- Follow a Path ---------------------------------------------------------------------------

/// How long one segment is, measured along it.
fn segment_length(s: &[(f64, f64); 4]) -> f64 {
    let mut length = 0.0;
    let mut last = s[0];
    for k in 1..=96 {
        let u = f64::from(k) / 96.0;
        let v = 1.0 - u;
        let at = |a: f64, b: f64, c: f64, d: f64| v * v * v * a + 3.0 * v * v * u * b + 3.0 * v * u * u * c + u * u * u * d;
        let p = (at(s[0].0, s[1].0, s[2].0, s[3].0), at(s[0].1, s[1].1, s[2].1, s[3].1));
        length += (p.0 - last.0).hypot(p.1 - last.1);
        last = p;
    }
    length
}

/// followPathCore: each of `movers` keyed to travel along mask `mask` of layer
/// `source` (None: that shape layer's outline) as it stands at the playhead --
/// a Position keyframe on each of the path's points, its handles the motion
/// path's. From `start` (a Main frame; None: each layer's in point) over
/// `frames`, timed by length so the pace is even. How many follow it.
#[allow(clippy::too_many_arguments)]
pub fn follow_path_core(s: &mut State, movers: &[usize], source: usize, mask: Option<usize>, start: Option<f64>, frames: f64, reverse: bool, orient: bool) -> usize {
    if source >= s.scene.layers.len() || !(frames > 0.0) || s.scene.layers[source].three_d {
        return 0;
    }
    let frame = s.scene.frame;
    let mut segments = wavy_render::path_segments_in_main(&s.scene, source, mask, frame);
    if segments.is_empty() {
        return 0;
    }
    if reverse {
        segments.reverse();
        for g in &mut segments {
            *g = [g[3], g[2], g[1], g[0]];
        }
    }
    let mut reach = vec![0.0];
    for g in &segments {
        let so_far = *reach.last().unwrap_or(&0.0);
        reach.push(so_far + segment_length(g));
    }
    let total = *reach.last().unwrap_or(&0.0);
    if total <= 1e-9 {
        return 0;
    }
    let world = Frames::new(&s.scene);
    let mut chosen = Vec::new();
    for &index in movers {
        if index == source || index >= s.scene.layers.len() {
            continue;
        }
        let l = &s.scene.layers[index];
        if l.kind == "camera" || l.kind == "light" || l.kind == "audio" || l.is_structure() || l.locked {
            continue;
        }
        if l.p[0].has_expression() || l.p[1].has_expression() {
            continue;
        }
        if chosen.iter().any(|(i, _)| *i == index) {
            continue;
        }
        if let Some(into) = world.parent_transform(index, frame).inverted() {
            chosen.push((index, into));
        }
    }
    if chosen.is_empty() {
        return 0;
    }
    let n = segments.len();
    s.change(|scene| {
        for (index, into) in &chosen {
            let l = Arc::make_mut(&mut scene.layers[*index]);
            let begin = start.unwrap_or(l.start);
            let shift = (l.main_x, l.main_y);
            let place = |p: (f64, f64)| {
                let m = into.map(p.0, p.1);
                [m.0 - shift.0, m.1 - shift.1]
            };
            // A path, not X and Y apart.
            l.separate_position = false;
            let mut across = Vec::with_capacity(n + 1);
            let mut down = Vec::with_capacity(n + 1);
            for k in 0..=n {
                let here = place(if k < n { segments[k][0] } else { segments[n - 1][3] });
                let toward = |p: [f64; 2]| [p[0] - here[0], p[1] - here[1]];
                let x = Key {
                    frame: begin + frames * reach[k] / total - l.start,
                    value: here[0],
                    has_spatial: true,
                    spatial_out: if k < n { toward(place(segments[k][1])) } else { [0.0, 0.0] },
                    spatial_in: if k > 0 { toward(place(segments[k - 1][2])) } else { [0.0, 0.0] },
                    ..Key::default()
                };
                let y = Key { value: here[1], ..x.clone() };
                across.push(x);
                down.push(y);
            }
            l.p[0].keys = KeyList::from_keys(&across);
            l.p[1].keys = KeyList::from_keys(&down);
            if orient {
                l.extra.insert("autoOrient", Json::Bool(true));
            }
        }
    });
    s.keys.clear();
    chosen.len()
}

/// Follow a Path's dialog as it is open.
pub struct Follow {
    /// What can be followed: the layer's id, its mask (None: its outline), and the name.
    sources: Vec<(Wtf8, Option<usize>, String)>,
    chosen: usize,
    movers: Vec<Wtf8>,
    at_in_point: bool,
    seconds: f64,
    reverse: bool,
    orient: bool,
}

pub fn follow_path(s: &mut State) {
    let mut sources = Vec::new();
    let mut layer_of = Vec::new();
    for (i, l) in s.scene.layers.iter().enumerate() {
        if l.three_d || l.kind == "camera" || l.kind == "light" || l.kind == "audio" || l.is_structure() {
            continue;
        }
        if l.kind == "shape" {
            sources.push((l.id.clone(), None, format!("{}{ARROW}Outline", l.name)));
            layer_of.push(i);
        }
        for (m, mask) in l.masks.iter().enumerate() {
            let Some(o) = mask.as_object() else { continue };
            if o.get("points").and_then(Json::as_array).map_or(0, <[Json]>::len) < 2 {
                continue;
            }
            let name = o.get("name").map(Json::to_text).map(|t| t.to_string()).filter(|t| !t.is_empty()).unwrap_or_else(|| format!("Mask {}", m + 1));
            sources.push((l.id.clone(), Some(m), format!("{}{ARROW}{name}", l.name)));
            layer_of.push(i);
        }
    }
    let movers = s.targets();
    if sources.is_empty() || movers.is_empty() {
        let text = if sources.is_empty() {
            "There is no path to follow: draw a mask on a layer, or a shape with the Pen tool, then select the layers to move along it."
        } else {
            "Select the layers to move along a path, then run Follow a Path."
        };
        s.dialogs.told = Some(("Follow a Path".into(), text.into()));
        return;
    }
    // A path on a layer that is not one of those moving.
    let chosen = layer_of.iter().position(|i| !movers.contains(i)).unwrap_or(0);
    let movers = movers.iter().map(|&i| s.scene.layers[i].id.clone()).collect();
    s.dialogs.follow = Some(Follow { sources, chosen, movers, at_in_point: false, seconds: 2.0, reverse: false, orient: true });
}

pub fn show(ctx: &egui::Context, s: &mut State) {
    let Some(mut d) = s.dialogs.follow.take() else { return };
    let mut open = true;
    let mut answer = None;
    egui::Window::new("Follow a Path").collapsible(false).resizable(false).open(&mut open).show_modal(ctx, |ui| {
        ui.set_max_width(420.0);
        egui::Grid::new("follow a path").num_columns(2).show(ui, |ui| {
            ui.label("Path");
            egui::ComboBox::from_id_salt("follow path").selected_text(d.sources[d.chosen].2.clone()).show_ui(ui, |ui| {
                for (i, source) in d.sources.iter().enumerate() {
                    ui.selectable_value(&mut d.chosen, i, source.2.as_str());
                }
            });
            ui.end_row();
            ui.label("Starts");
            egui::ComboBox::from_id_salt("follow starts").selected_text(if d.at_in_point { "At each layer's in point" } else { "At the playhead" }).show_ui(ui, |ui| {
                ui.selectable_value(&mut d.at_in_point, false, "At the playhead");
                ui.selectable_value(&mut d.at_in_point, true, "At each layer's in point");
            });
            ui.end_row();
            ui.label("Takes");
            ui.add(crate::params::DialogNumber::new(&mut d.seconds).range(0.05..=3600.0).fixed_decimals(2).speed(0.5).suffix(" s"));
            ui.end_row();
            ui.label("Direction");
            egui::ComboBox::from_id_salt("follow way").selected_text(if d.reverse { "The other way round" } else { "The way it is drawn" }).show_ui(ui, |ui| {
                ui.selectable_value(&mut d.reverse, false, "The way it is drawn");
                ui.selectable_value(&mut d.reverse, true, "The other way round");
            });
            ui.end_row();
            ui.label("");
            ui.checkbox(&mut d.orient, "Turn along the path");
            ui.end_row();
        });
        ui.label("Replaces the layers' Position keyframes. The path is taken as it is at the playhead.");
        if let Some(ok) = crate::modal::ok_cancel(ui, "OK") {
            answer = Some(ok);
        }
    });
    match answer {
        Some(true) => apply(s, d),
        None if open => s.dialogs.follow = Some(d),
        _ => {}
    }
}

fn apply(s: &mut State, d: Follow) {
    let find = |s: &State, id: &Wtf8| s.scene.layers.iter().position(|l| l.id == *id);
    let (id, mask, label) = d.sources[d.chosen].clone();
    let Some(source) = find(s, &id) else { return };
    let movers: Vec<usize> = d.movers.iter().filter_map(|id| find(s, id)).collect();
    let start = if d.at_in_point { None } else { Some(s.scene.frame) };
    let frames = d.seconds * f64::from(s.scene.fps.max(1));
    let moving = follow_path_core(s, &movers, source, mask, start, frames, d.reverse, d.orient);
    s.status = if moving == 0 { "Nothing could follow that path.".into() } else { format!("{moving} layers follow {label}.") };
}

// ---- Morph Shapes ----------------------------------------------------------------------------

fn is_shape(l: &Layer) -> bool {
    l.kind == "shape" || wavy_render::shape_is_parametric(l)
}

/// Editor::morphShapes: the highest of the chosen shapes keeps its look and
/// its Path is keyed -- its own outline at the playhead, then, `apart` frames
/// on each time, the next one's, placed where that shape stands now. How many
/// it turns into; the status says what happened.
pub fn morph_shapes(s: &mut State, layers: &[usize], apart: f64, hide_others: bool) -> usize {
    let chosen: std::collections::BTreeSet<usize> = layers.iter().copied().filter(|&i| s.scene.layers.get(i).is_some_and(|l| is_shape(l))).collect();
    let chosen: Vec<usize> = chosen.into_iter().collect();
    if chosen.len() < 2 {
        s.status = "Select two or more shape layers: the highest is morphed into the others in turn.".into();
        return 0;
    }
    let top = chosen[0];
    if s.scene.layers[top].locked {
        s.status = format!("{} is locked.", s.scene.layers[top].name);
        return 0;
    }
    let apart = (if apart.is_finite() { apart } else { 1.0 }).round().max(1.0);
    let frame = s.scene.frame;
    let Some(back) = wavy_render::to_main(&s.scene, top, frame).inverted() else {
        s.status = format!("{} is drawn at no size here: nothing to morph.", s.scene.layers[top].name);
        return 0;
    };
    let mut outlines = Vec::new();
    for &other in &chosen[1..] {
        let world = wavy_render::to_main(&s.scene, other, frame);
        let t = frame - s.scene.layers[other].start;
        let points = wavy_render::outline_points(&s.scene, other, t, &|x, y| {
            let at = world.map(x, y);
            back.map(at.0, at.1)
        });
        if !points.is_empty() {
            outlines.push(points);
        }
    }
    if outlines.is_empty() {
        s.status = "The other shapes have no outline to morph into.".into();
        return 0;
    }
    let t = frame - s.scene.layers[top].start;
    let own = (!wavy_render::shape_from_points(&s.scene.layers[top])).then(|| wavy_render::outline_points(&s.scene, top, t, &|x, y| (x, y)));
    let count = outlines.len();
    s.change(|scene| {
        let base = std::sync::Arc::make_mut(&mut scene.layers[top]);
        if let Some(points) = own {
            base.shape_points = points;
            base.kind = Wtf8::from("shape");
            base.shape_kind = Wtf8::from("path");
            base.shape_closed = true;
        }
        wavy_render::key_shape_path(base, t);
        for (k, points) in outlines.into_iter().enumerate() {
            wavy_render::set_shape_points_at(base, t + apart * (k + 1) as f64, points);
        }
        if hide_others {
            for &i in &chosen[1..] {
                std::sync::Arc::make_mut(&mut scene.layers[i]).visible = false;
            }
        }
    });
    let base = &s.scene.layers[top];
    let last = frame + apart * count as f64;
    s.status = format!(
        "{} morphs into {count} {}, one every {apart} frames, until frame {last}{}",
        base.name,
        if count == 1 { "shape" } else { "shapes" },
        if last > base.start + base.duration { " -- past the layer's end." } else { "." }
    );
    count
}

/// Morph Shapes' dialog as it is open.
#[derive(Clone, Copy)]
pub struct Morph {
    apart: f64,
    hide: bool,
}

pub fn morph(s: &mut State) {
    let chosen = s.targets().into_iter().filter(|&i| is_shape(&s.scene.layers[i])).count();
    if chosen < 2 {
        s.status = "Select two or more shape layers: the highest is morphed into the others in turn.".into();
        return;
    }
    let apart = Some(wavy_script::settings::app_get("morphShapes", "apart").num()).filter(|n| n.is_finite() && *n > 0.0);
    let kept = wavy_script::settings::app_get("morphShapes", "hide");
    let hide = kept.is_undef() || kept.string() != "false";
    s.dialogs.morph = Some(Morph { apart: apart.unwrap_or_else(|| f64::from(s.scene.fps.max(1))), hide });
}

pub fn show_morph(ctx: &egui::Context, s: &mut State) {
    let Some(mut d) = s.dialogs.morph.take() else { return };
    let mut open = true;
    let mut answer = None;
    egui::Window::new("Morph Shapes").collapsible(false).resizable(false).open(&mut open).show_modal(ctx, |ui| {
        ui.horizontal(|ui| {
            ui.label("Between shapes");
            ui.add(crate::params::DialogNumber::new(&mut d.apart).range(1.0..=6000.0).fixed_decimals(0).suffix(" frames"));
        });
        ui.checkbox(&mut d.hide, "Hide the shapes it turns into");
        if let Some(ok) = crate::modal::ok_cancel(ui, "OK") {
            answer = Some(ok);
        }
    });
    match answer {
        Some(true) => {
            wavy_script::settings::app_set("morphShapes", "apart", &V::from(d.apart.to_string()));
            wavy_script::settings::app_set("morphShapes", "hide", &V::from(d.hide.to_string()));
            let targets = s.targets();
            morph_shapes(s, &targets, d.apart, d.hide);
        }
        None if open => s.dialogs.morph = Some(d),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    //! The Qt program's own checks of Follow a Path and Empties on Path Points
    //! (main.cpp), with their scenes and numbers.
    use super::*;

    fn node(x: f64, y: f64, inn: (f64, f64), out: (f64, f64)) -> Json {
        let pair = |a: f64, b: f64| Json::Array(vec![Json::Double(a), Json::Double(b)]);
        let mut o = wavy_core::project::Object::new();
        o.insert("p", pair(x, y));
        o.insert("in", pair(inn.0, inn.1));
        o.insert("out", pair(out.0, out.1));
        Json::Object(o)
    }

    fn mask(name: &str, points: Vec<Json>, closed: bool) -> Json {
        let mut o = wavy_core::project::Object::new();
        o.insert("points", Json::Array(points));
        o.insert("closed", Json::Bool(closed));
        o.insert("name", Json::String(Wtf8::from(name)));
        Json::Object(o)
    }

    fn picture(name: &str, at: (f64, f64)) -> Layer {
        let mut l = Layer::default();
        l.kind = Wtf8::from("image");
        l.name = Wtf8::from(name);
        l.id = Wtf8::from(format!("layer-{name}"));
        l.start = 0.0;
        l.duration = 120.0;
        l.p[0].base = at.0;
        l.p[1].base = at.1;
        l
    }

    fn fresh(layers: Vec<Layer>) -> State {
        let mut s = State::for_tests();
        s.scene.width = 640;
        s.scene.height = 360;
        s.scene.fps = 30;
        s.scene.frames = 120;
        s.scene.frame = 10.0;
        s.scene.layers = layers.into_iter().map(Arc::new).collect();
        // Expressions ask the renderer for paths.
        s.renderer_ready();
        s
    }

    fn close(a: (f64, f64), b: (f64, f64)) -> bool {
        (a.0 - b.0).hypot(a.1 - b.1) < 1e-6
    }

    fn at(s: &State, i: usize, frame: f64) -> (f64, f64) {
        Frames::new(&s.scene).world_transform(i, frame).map(0.0, 0.0)
    }

    #[test]
    fn follow_a_path_as_the_cpp_checks_it() {
        let z = (0.0, 0.0);
        let square = mask("Square", vec![node(0.0, 0.0, z, z), node(100.0, 0.0, z, z), node(100.0, 100.0, z, z), node(0.0, 100.0, z, z)], true);
        let arc = mask("Arc", vec![node(0.0, 0.0, z, (50.0, 0.0)), node(100.0, 100.0, (0.0, -50.0), z)], false);
        let mut holder = picture("Holder", (200.0, 100.0));
        holder.masks = vec![square, arc];
        let ball = picture("Ball", (20.0, 20.0));
        let mut carrier = picture("Carrier", (50.0, 30.0));
        carrier.p[slot::ROTATION].base = 90.0;
        let mut s = fresh(vec![ball, holder, carrier]);
        let following = follow_path_core(&mut s, &[0, 1], 1, Some(0), Some(0.0), 40.0, false, true);
        let times: Vec<f64> = s.scene.layers[0].p[0].keys.keys().iter().map(|k| k.frame).collect();
        assert_eq!(following, 1);
        assert_eq!(times, vec![0.0, 10.0, 20.0, 30.0, 40.0]);
        for (frame, want) in [(0.0, (200.0, 100.0)), (5.0, (250.0, 100.0)), (10.0, (300.0, 100.0)), (15.0, (300.0, 150.0)), (25.0, (250.0, 200.0)), (40.0, (200.0, 100.0))] {
            assert!(close(at(&s, 0, frame), want), "at {frame}: {:?}", at(&s, 0, frame));
        }
        assert!(s.scene.layers[0].extra.get("autoOrient").is_some_and(|v| v.to_bool(false)));
        assert_eq!(s.history.steps().0, 1);
        s.undo();
        follow_path_core(&mut s, &[0], 1, Some(0), Some(0.0), 40.0, true, false);
        assert!(close(at(&s, 0, 10.0), (200.0, 200.0)) && close(at(&s, 0, 20.0), (300.0, 200.0)), "{:?}", at(&s, 0, 10.0));
        assert!(!s.scene.layers[0].extra.get("autoOrient").is_some_and(|v| v.to_bool(false)));
        s.undo();
        follow_path_core(&mut s, &[0], 1, Some(1), Some(10.0), 30.0, false, false);
        for (frame, want) in [(5.0, (200.0, 100.0)), (25.0, (268.75, 131.25)), (40.0, (300.0, 200.0))] {
            assert!(close(at(&s, 0, frame), want), "curved at {frame}: {:?}", at(&s, 0, frame));
        }
        s.undo();
        assert!(edit::set_layer_parent(&mut s.scene, 0, Some(2)));
        follow_path_core(&mut s, &[0], 1, Some(0), Some(0.0), 40.0, false, false);
        for (frame, want) in [(0.0, (200.0, 100.0)), (5.0, (250.0, 100.0)), (10.0, (300.0, 100.0))] {
            assert!(close(at(&s, 0, frame), want), "hung at {frame}: {:?}", at(&s, 0, frame));
        }
    }

    fn standing(s: &State, i: usize, frame: f64) -> (f64, f64) {
        let f = Frames::new(&s.scene);
        let t = frame - s.scene.layers[i].start;
        (f.value(i, 0, t), f.value(i, 1, t))
    }

    fn on_layer(s: &State, i: usize, frame: f64, p: (f64, f64)) -> (f64, f64) {
        Frames::new(&s.scene).world_transform(i, frame).map(p.0, p.1)
    }

    #[test]
    fn empties_on_a_path_as_the_cpp_checks_it() {
        let z = (0.0, 0.0);
        let edge = mask("Edge", vec![node(-40.0, -30.0, z, z), node(40.0, -30.0, z, z), node(40.0, 30.0, z, z), node(-40.0, 30.0, z, z)], true);
        let line = mask("Line", vec![node(0.0, 0.0, z, z), node(100.0, 0.0, z, z)], false);
        let mut frame = picture("Frame", (320.0, 180.0));
        frame.p[slot::ROTATION].base = 90.0;
        frame.masks = vec![edge, line];
        let plain = picture("Plain", (320.0, 180.0));
        let mut s = fresh(vec![frame, plain]);
        s.chosen = Some(0);
        let made = empties(&mut s, false);
        assert_eq!((made, s.scene.layers.len()), (4, 6));
        for i in 0..4 {
            let e = &s.scene.layers[i];
            assert_eq!(e.name.to_string(), format!("Frame Edge Point {}", i + 1));
            assert!(e.kind == "empty" && e.duration == 120.0);
        }
        assert!(s.chosen == Some(0) && s.picked == (0..4).collect() && s.history.steps().0 == 1);
        let corners = [(-40.0, -30.0), (40.0, -30.0), (40.0, 30.0), (-40.0, 30.0)];
        for (i, &c) in corners.iter().enumerate() {
            let meant = on_layer(&s, 4, 10.0, c);
            assert!(close(standing(&s, i, 10.0), meant), "{:?} {meant:?}", standing(&s, i, 10.0));
            let e = &s.scene.layers[i];
            assert!((e.p[0].base - meant.0).abs() < 1e-6 && (e.p[1].base - meant.1).abs() < 1e-6);
        }
        // They follow the layer as it moves.
        Arc::make_mut(&mut s.scene.layers[4]).p[0].base = 400.0;
        assert!(close(standing(&s, 0, 0.0), on_layer(&s, 4, 0.0, corners[0])));
        s.undo();
        assert!(s.scene.layers.len() == 2 && s.scene.layers[0].name == "Frame");
        // Along the first mask.
        s.chosen = Some(0);
        s.picked.clear();
        let along = empties(&mut s, true);
        assert_eq!((along, s.scene.layers.len()), (1, 3));
        assert_eq!(s.scene.layers[0].name.to_string(), "Frame Along Edge");
        let controls = edit::expression_controls(&s.scene.layers[0]);
        let named = |name: &str| controls.iter().find(|c| c.name == name).map(|c| c.uid.clone()).expect("a control");
        let curve = |s: &State, uid: &Wtf8, part: &str| s.scene.layers[0].find_extra(&edit::expression_control_curve(uid, part)).expect("its curve");
        let progress = curve(&s, &named("Progress"), "Slider");
        let keys = s.scene.layers[0].at(progress).expect("keys").keys.keys().to_vec();
        assert!(keys.len() == 2 && keys[1].frame == 119.0 && keys[1].value == 100.0);
        // A quarter of the way round the 280 pixel square is 70 along its top side.
        let quarter = standing(&s, 0, 29.75);
        assert!(close(quarter, on_layer(&s, 1, 29.75, (30.0, -30.0))), "{quarter:?}");
        // Turn Along turns it with the path.
        let turned = |s: &State| Frames::new(&s.scene).value(0, slot::ROTATION as i32, 29.75);
        assert!(turned(&s).abs() < 1e-9);
        let turn = curve(&s, &named("Turn Along"), "Checkbox");
        Arc::make_mut(&mut s.scene.layers[0]).at_mut(turn).expect("its curve").base = 1.0;
        assert!((turned(&s) - 90.0).abs() < 1e-6, "{}", turned(&s));
    }

    #[test]
    fn a_shape_without_masks_gives_its_outline() {
        let mut boxed = Layer::default();
        boxed.kind = Wtf8::from("shape");
        boxed.shape_kind = Wtf8::from("rect");
        boxed.name = Wtf8::from("Box");
        boxed.id = Wtf8::from("layer-Box");
        boxed.duration = 120.0;
        boxed.p[slot::SHAPE_WIDTH].base = 100.0;
        boxed.p[slot::SHAPE_HEIGHT].base = 60.0;
        boxed.p[0].base = 320.0;
        boxed.p[1].base = 180.0;
        let mut s = fresh(vec![boxed, picture("Plain", (320.0, 180.0))]);
        s.chosen = Some(0);
        assert_eq!(empties(&mut s, false), 4);
        assert_eq!(s.scene.layers[0].name.to_string(), "Box Outline Point 1");
        assert!(close(standing(&s, 0, 10.0), (270.0, 150.0)) && close(standing(&s, 2, 10.0), (370.0, 210.0)), "{:?} {:?}", standing(&s, 0, 10.0), standing(&s, 2, 10.0));
        s.chosen = Some(5);
        let before = s.history.steps().0;
        assert_eq!(empties(&mut s, false) + empties(&mut s, true), 0);
        s.chosen = None;
        assert_eq!(empties(&mut s, false), 0);
        assert_eq!(s.history.steps().0, before);
    }

    #[test]
    fn a_square_morphs_into_a_circle() {
        let mut square = Layer::default();
        square.id = Wtf8::from("sp-square");
        square.kind = Wtf8::from("shape");
        square.shape_kind = Wtf8::from("rect");
        square.p[slot::SHAPE_WIDTH].base = 80.0;
        square.p[slot::SHAPE_HEIGHT].base = 80.0;
        square.p[0].base = 320.0;
        square.p[1].base = 180.0;
        square.duration = 120.0;
        let mut round = square.clone();
        round.id = Wtf8::from("sp-round");
        round.shape_kind = Wtf8::from("circle");
        round.p[slot::SHAPE_WIDTH].base = 100.0;
        round.p[slot::SHAPE_HEIGHT].base = 100.0;
        round.p[0].base = 370.0;
        let mut s = State::for_tests();
        s.scene.width = 640;
        s.scene.height = 360;
        s.scene.frames = 120;
        s.scene.frame = 6.0;
        s.scene.layers = vec![Arc::new(square), Arc::new(round)];
        assert_eq!(morph_shapes(&mut s, &[0, 1], 24.0, true), 1, "{}", s.status);
        let l = &s.scene.layers[0];
        let curve = l.find_extra(&Wtf8::from("Shape/path")).expect("a Path curve");
        let keys: Vec<f64> = l.at(curve).unwrap().keys.keys().iter().map(|k| k.frame).collect();
        assert_eq!(keys, [6.0, 30.0]);
        assert!(!s.scene.layers[1].visible && s.history.steps().0 == 1);
        // The box of the outline's points and handles at a frame.
        let span = |t: f64| {
            let points = wavy_render::shape_points_at(&s.scene.layers[0], t);
            let mut xs = (f64::MAX, f64::MIN, f64::MAX, f64::MIN);
            for p in &points {
                let pair = p.as_object().and_then(|o| o.get("p")).and_then(Json::as_array).expect("a point");
                let (x, y) = (pair[0].to_double(0.0), pair[1].to_double(0.0));
                xs = (xs.0.min(x), xs.1.max(x), xs.2.min(y), xs.3.max(y));
            }
            xs
        };
        let end = span(30.0);
        let start = span(6.0);
        assert!(end.0.abs() < 0.5 && (end.1 - 100.0).abs() < 0.5 && (end.2 + 50.0).abs() < 0.5 && (end.3 - 50.0).abs() < 0.5, "{end:?}");
        assert!((start.0 + 40.0).abs() < 0.05 && (start.1 - 40.0).abs() < 0.05, "{start:?}");
        s.undo();
        assert!(s.scene.layers[1].visible && s.scene.layers[0].find_extra(&Wtf8::from("Shape/path")).is_none_or(|c| s.scene.layers[0].at(c).unwrap().keys.is_empty()));
    }
}
