//! The Brush, Eraser and Clone Stamp tools (main.cpp's addBrushStroke,
//! eraseStroke, setCloneSource, cloneStroke and fillBrushMenu): strokes drawn
//! by hand in the viewer, smoothed; a shape layer of its own, a Subtract
//! mask, or a moved copy of a layer cut to the stroke.

use std::sync::Arc;

use eframe::egui::{self, Color32, Painter, Pos2, Shape, Stroke as Line};
use wavy_core::project::frame::Frames;
use wavy_core::project::{slot, Color, Json, Layer, Object, Wtf8};
use wavy_core::project::MAX_LAYERS_PER_COMPOSITION;
use wavy_script::{settings, V};

use crate::app::State;
use crate::preview::Tool;

/// The tools' settings, kept between sessions, and where the Clone Stamp
/// clones from.
pub struct Brush {
    /// In the Main's pixels.
    pub size: f64,
    pub color: Color,
    /// 0 none, 1 some, 2 much.
    pub smoothing: i32,
    /// Trim End draws each stroke as it was drawn.
    pub write_on: bool,
    /// Tapered Ends: each stroke narrows to a point at its ends.
    pub taper: bool,
    /// Later strokes of the Clone Stamp keep the first one's offset.
    pub aligned: bool,
    /// The layer cloned from, by id (empty: none set), and where, in the
    /// Main's pixels.
    pub source_layer: Wtf8,
    pub source: (f64, f64),
    /// From the source to where it is painted.
    pub offset: Option<(f64, f64)>,
    /// The copy the strokes go into, by id.
    copy: Wtf8,
}

impl Default for Brush {
    fn default() -> Brush {
        Brush { size: 8.0, color: Color::from_str("white"), smoothing: 1, write_on: false, taper: false, aligned: true, source_layer: Wtf8::new(), source: (0.0, 0.0), offset: None, copy: Wtf8::new() }
    }
}

fn number(key: &str, default: f64) -> f64 {
    let n = match settings::app_get("brush", key) {
        V::Int(i) => f64::from(i),
        V::Num(n) => n,
        V::Str(t) => t.to_string().trim().parse().unwrap_or(default),
        _ => default,
    };
    if n.is_finite() {
        n
    } else {
        default
    }
}

fn flag(key: &str, default: bool) -> bool {
    match settings::app_get("brush", key) {
        V::Bool(b) => b,
        V::Int(i) => i != 0,
        V::Str(t) => match t.to_string().trim() {
            "true" | "1" => true,
            "false" | "0" => false,
            _ => default,
        },
        _ => default,
    }
}

fn keep(key: &str, value: String) {
    settings::app_set("brush", key, &V::from(value));
}

impl Brush {
    /// As the program last had them (QSettings "brush/...").
    pub fn kept() -> Brush {
        let mut b = Brush::default();
        b.size = number("size", 8.0).clamp(0.5, 1000.0);
        if let V::Str(t) = settings::app_get("brush", "color") {
            let colour = Color::from_str(t.to_string().trim());
            if colour.valid {
                b.color = colour;
            }
        }
        b.smoothing = (number("smoothing", 1.0) as i32).clamp(0, 2);
        b.write_on = flag("writeOn", false);
        b.taper = flag("taper", false);
        b.aligned = flag("cloneAligned", true);
        b
    }
}

type Point = (f64, f64);

fn length(a: Point, b: Point) -> f64 {
    (b.0 - a.0).hypot(b.1 - a.1)
}

/// The points an open line needs, within `tolerance` of all it went through
/// (Ramer-Douglas-Peucker).
fn thinned_line(line: &[Point], tolerance: f64) -> Vec<Point> {
    if line.len() < 3 {
        return line.to_vec();
    }
    let mut needed = vec![false; line.len()];
    needed[0] = true;
    needed[line.len() - 1] = true;
    let mut spans = vec![(0, line.len() - 1)];
    while let Some((first, last)) = spans.pop() {
        if last - first < 2 {
            continue;
        }
        let from = line[first];
        let along = (line[last].0 - from.0, line[last].1 - from.1);
        let long = along.0.hypot(along.1);
        let (mut furthest, mut most) = (None, tolerance);
        for (i, p) in line.iter().enumerate().take(last).skip(first + 1) {
            let d = (p.0 - from.0, p.1 - from.1);
            let off = if long > 1e-9 { (along.0 * d.1 - along.1 * d.0).abs() / long } else { d.0.hypot(d.1) };
            if off > most {
                most = off;
                furthest = Some(i);
            }
        }
        if let Some(at) = furthest {
            needed[at] = true;
            spans.push((first, at));
            spans.push((at, last));
        }
    }
    line.iter().zip(needed).filter_map(|(p, keep)| keep.then_some(*p)).collect()
}

/// The same for a closed ring: thinned as two lines, split at its furthest
/// point from the first.
fn thinned_ring(ring: &[Point], tolerance: f64) -> Vec<Point> {
    if ring.len() < 4 {
        return ring.to_vec();
    }
    let mut split = 1;
    for i in 2..ring.len() {
        if length(ring[0], ring[i]) > length(ring[0], ring[split]) {
            split = i;
        }
    }
    let mut kept = thinned_line(&ring[..=split], tolerance);
    let mut rest = ring[split..].to_vec();
    rest.push(ring[0]);
    let rest = thinned_line(&rest, tolerance);
    if rest.len() > 2 {
        kept.extend_from_slice(&rest[1..rest.len() - 1]);
    }
    kept
}

/// A stroke drawn by hand -- `points` in the Main's pixels, as the pointer
/// went -- as the curve the Brush makes of it, for a brush `size` wide: the
/// hand's tremble smoothed away as much as `smoothing` says, only the points
/// the stroke needs kept, and a curve drawn through them (Catmull-Rom). A
/// click alone is a line too short to see between its round ends.
fn hand_drawn_path(points: &[Point], size: f64, smoothing: i32) -> Option<tiny_skia::Path> {
    let mut kept: Vec<Point> = Vec::new();
    for &at in points {
        if at.0.is_finite() && at.1.is_finite() && kept.last().is_none_or(|&l| length(l, at) >= 0.5) {
            kept.push(at);
        }
    }
    if kept.is_empty() {
        return None;
    }
    let passes = if smoothing <= 0 {
        0
    } else if smoothing == 1 {
        2
    } else {
        6
    };
    for _ in 0..passes {
        if kept.len() <= 2 {
            break;
        }
        let mut next = kept.clone();
        for i in 1..kept.len() - 1 {
            next[i] = ((kept[i - 1].0 + kept[i].0 * 2.0 + kept[i + 1].0) / 4.0, (kept[i - 1].1 + kept[i].1 * 2.0 + kept[i + 1].1) / 4.0);
        }
        kept = next;
    }
    let tolerance = (size * 0.12).clamp(0.6, 3.0) * if smoothing <= 0 { 0.6 } else if smoothing == 1 { 1.0 } else { 1.6 };
    let mut nodes = thinned_line(&kept, tolerance);
    // Ending exactly where it began, it is still a line with two ends.
    if nodes.len() > 2 && length(nodes[0], nodes[nodes.len() - 1]) < 0.01 {
        let last = nodes.len() - 1;
        nodes[last].0 += 0.01;
    }
    let mut path = tiny_skia::PathBuilder::new();
    path.move_to(nodes[0].0 as f32, nodes[0].1 as f32);
    if nodes.len() == 1 {
        path.line_to((nodes[0].0 + (size * 0.01).max(0.05)) as f32, nodes[0].1 as f32);
    }
    let last = nodes.len() - 1;
    for i in 0..last {
        let (before, from, to, after) = (nodes[i.saturating_sub(1)], nodes[i], nodes[i + 1], nodes[(i + 2).min(last)]);
        let c1 = (from.0 + (to.0 - before.0) / 6.0, from.1 + (to.1 - before.1) / 6.0);
        let c2 = (to.0 - (after.0 - from.0) / 6.0, to.1 - (after.1 - from.1) / 6.0);
        path.cubic_to(c1.0 as f32, c1.1 as f32, c2.0 as f32, c2.1 as f32, to.0 as f32, to.1 as f32);
    }
    path.finish()
}

/// The outline of what a brush `size` wide covers going along `main`, round
/// at its ends: one outline even where the stroke crossed itself, its corners
/// thinned to those it needs.
fn swept_outline(main: &tiny_skia::Path, size: f64) -> Option<tiny_skia::Path> {
    let mut out = tiny_skia::PathBuilder::new();
    for ring in wavy_render::swept_rings(main, size as f32) {
        let corners: Vec<Point> = ring.iter().map(|p| (p[0], p[1])).collect();
        if corners.len() < 3 {
            continue;
        }
        let thinned = thinned_ring(&corners, 0.25);
        out.move_to(thinned[0].0 as f32, thinned[0].1 as f32);
        for p in &thinned[1..] {
            out.line_to(p.0 as f32, p.1 as f32);
        }
        out.close();
    }
    out.finish()
}

/// How long a path is, its curves as short straight pieces.
fn path_length(path: &tiny_skia::Path) -> f64 {
    wavy_render::booleans::flatten(path, &|x, y| (x, y)).iter().map(|c| c.windows(2).map(|w| (w[1][0] - w[0][0]).hypot(w[1][1] - w[0][1])).sum::<f64>()).sum()
}

/// The Brush tool: a stroke made a shape layer of its own, an open outline
/// stroked round-ended in the brush's size and colour; with Write On, Trim End
/// draws it from the playhead in as long as it took (`seconds`).
pub fn add_stroke(s: &mut State, points: &[Point], seconds: f64) -> Option<usize> {
    let size = s.brush.size.clamp(0.5, 1000.0);
    let main = hand_drawn_path(points, size, s.brush.smoothing)?;
    if s.scene.layers.len() >= MAX_LAYERS_PER_COMPOSITION {
        s.status = format!("This Main already holds {MAX_LAYERS_PER_COMPOSITION} layers, which is the most it can carry.");
        return None;
    }
    let had = s.scene.layers.len();
    s.add("shape");
    let at = s.chosen.filter(|_| s.scene.layers.len() == had + 1)?;
    let earlier = s.scene.layers.iter().filter(|l| l.name.to_str().starts_with("Brush Stroke ")).count();
    let (colour, taper, write_on) = (s.brush.color, s.brush.taper, s.brush.write_on);
    let box_ = main.compute_tight_bounds()?;
    {
        let l = Arc::make_mut(&mut s.scene.layers[at]);
        l.name = Wtf8::from(format!("Brush Stroke {}", earlier + 1));
        l.named_by_hand = true;
        l.shape_kind = Wtf8::from("path");
        l.shape_closed = false;
        l.shape_fill = false;
        l.color = colour;
        l.stroke_color = colour;
        l.stroke_width = size;
        l.stroke_mode = 2; // on the line the hand drew
        l.shape_stroke_cap = 0; // round ends
        // Not a dot, which has no length to narrow over.
        if taper && path_length(&main) > size * 2.0 {
            l.p[slot::SHAPE_TAPER_START_LENGTH].base = 15.0;
            l.p[slot::SHAPE_TAPER_END_LENGTH].base = 30.0;
            l.p[slot::SHAPE_TAPER_START_EASE].base = 50.0;
            l.p[slot::SHAPE_TAPER_END_EASE].base = 50.0;
        }
        l.p[slot::POSITION_X].base = f64::from(box_.x() + box_.width() / 2.0);
        l.p[slot::POSITION_Y].base = f64::from(box_.y() + box_.height() / 2.0);
    }
    let frame = s.scene.frame;
    crate::svgshapes::place_outline(&mut s.scene, at, frame, &main);
    let mut writing = String::new();
    if write_on {
        let fps = f64::from(s.scene.fps);
        let l = Arc::make_mut(&mut s.scene.layers[at]);
        let from = frame - l.start;
        let frames = (seconds.max(0.0) * fps).round().max(1.0);
        let end = &mut l.p[slot::SHAPE_TRIM_END];
        end.keys.edit(|list| {
            list.clear();
            wavy_core::keys::set(list, from, 0.0);
            wavy_core::keys::set(list, from + frames, 100.0);
        });
        writing = format!(", written on from the playhead over {:.1} s", frames / fps.max(1.0));
    }
    s.mark();
    let l = &s.scene.layers[at];
    let count = l.shape_points.len();
    s.status = format!("{} drawn: {count} point{}{writing}.", l.name, if count == 1 { "" } else { "s" });
    Some(at)
}

/// The layer a tool works on: the chosen one seen here, else the front one
/// showing where the stroke began.
fn target(s: &mut State, at: Point) -> Option<usize> {
    let chosen = s.chosen.filter(|&i| s.scene.layers.get(i).is_some_and(|l| l.group_id == s.group));
    chosen.or_else(|| crate::preview::layer_under(s, at, 0.0))
}

fn in_scene(path: &tiny_skia::Path, scene: &wavy_core::project::Scene, li: usize, frame: f64) -> Option<Vec<Json>> {
    let points = wavy_render::outline_as_layer_points(scene, li, frame, path)?;
    (!points.is_empty()).then_some(points)
}

/// The first "`stem` N" no mask of the layer has.
fn mask_name(l: &Layer, stem: &str) -> String {
    let taken: Vec<String> = l.masks.iter().filter_map(|m| m.as_object()).map(|m| m.text("name").to_string()).collect();
    (1..).map(|n| format!("{stem} {n}")).find(|name| !taken.contains(name)).unwrap_or_default()
}

fn mask(name: &str, points: Vec<Json>, mode: &str, feather: f64) -> Json {
    let mut o = Object::new();
    o.insert("name", Json::String(Wtf8::from(name)));
    o.insert("points", Json::Array(points));
    o.insert("enabled", Json::Bool(true));
    o.insert("inverted", Json::Bool(false));
    o.insert("mode", Json::String(Wtf8::from(mode)));
    o.insert("expansion", Json::Double(0.0));
    o.insert("feather", Json::Double(feather));
    o.insert("closed", Json::Bool(true));
    Json::Object(o)
}

/// The Eraser tool: a stroke taken out of the layer it is drawn over, as a
/// Subtract mask of its own. The mask's index on that layer.
pub fn erase_stroke(s: &mut State, points: &[Point]) -> Option<usize> {
    let size = s.brush.size.clamp(0.5, 1000.0);
    let main = hand_drawn_path(points, size, s.brush.smoothing)?;
    let start = main.points().first().map(|p| (f64::from(p.x), f64::from(p.y)))?;
    let Some(at) = target(s, start) else {
        s.status = "The Eraser takes away from a layer: select one, or begin the stroke over one.".into();
        return None;
    };
    let over = &s.scene.layers[at];
    let name = over.name.to_string();
    let refused = if matches!(over.kind.as_bytes(), b"camera" | b"light" | b"empty") || over.is_structure() {
        Some(format!("{name} draws nothing for the Eraser to take away."))
    } else if over.three_d {
        Some("The Eraser works on 2D layers: a 3D layer is seen through the camera.".to_string())
    } else if over.locked {
        Some(format!("{name} is locked: unlock it to erase from it."))
    } else {
        None
    };
    if let Some(said) = refused {
        s.status = said;
        return None;
    }
    let swept = swept_outline(&main, size)?;
    let frame = s.scene.frame;
    let outline = in_scene(&swept, &s.scene, at, frame)?;
    let named = mask_name(&s.scene.layers[at], "Erase");
    let index = s.change(|scene| {
        let l = Arc::make_mut(&mut scene.layers[at]);
        l.masks.push(mask(&named, outline, "Subtract", 0.0));
        l.masks.len() - 1
    });
    s.chosen = Some(at);
    s.picked.clear();
    s.status = format!("Erased from {name} as {named}, a Subtract mask: switch it off to bring it back.");
    Some(index)
}

/// Whether the Clone Stamp can take what `l` draws, and why not.
fn cloneable(l: &Layer) -> Result<(), String> {
    if matches!(l.kind.as_bytes(), b"camera" | b"light" | b"empty" | b"audio" | b"group" | b"effect") || l.is_structure() {
        return Err(format!("{} draws nothing of its own to clone.", l.name));
    }
    if l.three_d {
        return Err("The Clone Stamp tool works on 2D layers: a 3D layer is seen through the camera.".into());
    }
    Ok(())
}

/// The Clone Stamp's Alt+click: where it clones from, on the chosen layer or
/// else the front one showing there.
pub fn set_clone_source(s: &mut State, at: Point) -> bool {
    let Some(source) = target(s, at) else {
        s.status = "Alt+click over a layer, or select one, to clone from it.".into();
        return false;
    };
    if let Err(why) = cloneable(&s.scene.layers[source]) {
        s.status = why;
        return false;
    }
    s.brush.source_layer = s.scene.layers[source].id.clone();
    s.brush.source = at;
    s.brush.offset = None;
    s.brush.copy = Wtf8::new();
    s.status = format!("Cloning from {} at {}, {}: paint where it should go.", s.scene.layers[source].name, at.0.round(), at.1.round());
    true
}

/// The Clone Stamp: a copy of the source layer just above it, moved by how
/// far the stroke is from the source and cut to the stroke (a soft-edged Add
/// mask). The copy's index.
pub fn clone_stroke(s: &mut State, points: &[Point]) -> Option<usize> {
    let source = (!s.brush.source_layer.is_empty()).then(|| s.scene.layers.iter().position(|l| l.id == s.brush.source_layer)).flatten();
    let Some(mut source) = source else {
        s.status = "Alt+click where to clone from first, with the Clone Stamp tool.".into();
        return None;
    };
    if let Err(why) = cloneable(&s.scene.layers[source]) {
        s.status = why;
        return None;
    }
    let size = s.brush.size.clamp(0.5, 1000.0);
    let main = hand_drawn_path(points, size, s.brush.smoothing)?;
    let start = main.points().first().map(|p| (f64::from(p.x), f64::from(p.y)))?;
    let held = s.brush.offset.filter(|_| s.brush.aligned);
    let offset = held.unwrap_or((start.0 - s.brush.source.0, start.1 - s.brush.source.1));
    // The copy the last stroke made, while the offset holds and it is there.
    let mut copy_at = held.and_then(|_| (!s.brush.copy.is_empty()).then(|| s.scene.layers.iter().position(|l| l.id == s.brush.copy)).flatten());
    if copy_at.is_none() && s.scene.layers.len() >= MAX_LAYERS_PER_COMPOSITION {
        s.status = format!("This Main already holds {MAX_LAYERS_PER_COMPOSITION} layers, which is the most it can carry.");
        return None;
    }
    // Moved by the offset: its anchor taken back by as much, in its own
    // pixels, so that whatever moves the source moves the copy alike.
    let frame = s.scene.frame;
    let world = Frames::new(&s.scene).world_transform(source, frame);
    let back = wavy_core::edit::inverse_affine(&world)?;
    let (o, p) = (back.map(0.0, 0.0), back.map(offset.0, offset.1));
    let shift = (p.0 - o.0, p.1 - o.1);
    let swept = swept_outline(&main, size)?;
    s.history.checkpoint(&s.scene);
    if copy_at.is_none() {
        let from = &s.scene.layers[source];
        let mut copy = (**from).clone();
        copy.id = wavy_core::project::new_id();
        let number = (1..).find(|n| !s.scene.layers.iter().any(|l| l.name.to_string() == format!("{} Clone {n}", from.name))).unwrap_or(1);
        copy.name = Wtf8::from(format!("{} Clone {number}", from.name));
        copy.named_by_hand = true;
        copy.masks.clear();
        let curves: Vec<Wtf8> = copy.extra_curve_ids.iter().filter(|c| c.to_str().starts_with("Mask/")).cloned().collect();
        for curve in &curves {
            copy.remove_extra(curve);
        }
        for (axis, by) in [(slot::ANCHOR_X, shift.0), (slot::ANCHOR_Y, shift.1)] {
            let anchor = &mut copy.p[axis];
            anchor.base -= by;
            anchor.keys.edit(|list| list.keys_mut().iter_mut().for_each(|k| k.value -= by));
        }
        s.brush.copy = copy.id.clone();
        s.scene.layers.insert(source, Arc::new(copy));
        copy_at = Some(source);
        source += 1;
    }
    let copy_at = copy_at?;
    let outline = in_scene(&swept, &s.scene, copy_at, frame)?;
    let named = mask_name(&s.scene.layers[copy_at], "Clone");
    Arc::make_mut(&mut s.scene.layers[copy_at]).masks.push(mask(&named, outline, "Add", (size * 0.2).max(1.0)));
    s.brush.offset = Some(offset);
    s.chosen = Some(source);
    s.picked.clear();
    s.keys.clear();
    s.mark();
    s.status = format!("Cloned into {}.", s.scene.layers[copy_at].name);
    Some(copy_at)
}

/// The tool's settings, on a right-click of its button.
pub fn menu(ui: &mut egui::Ui, s: &mut State, tool: Tool) {
    ui.horizontal(|ui| {
        ui.label("Size:").on_hover_text("How wide the Brush and Eraser tools draw, in the Main's pixels.");
        if ui.add(egui::DragValue::new(&mut s.brush.size).range(0.5..=1000.0).speed(0.5).max_decimals(1).suffix(" px")).changed() {
            keep("size", s.brush.size.to_string());
        }
    });
    // The Eraser takes away and the Clone Stamp brings what is elsewhere:
    // neither has a colour of its own.
    if tool == Tool::Brush && ui.button("Color...").clicked() {
        let set = |s: &mut State, rgba: [f32; 4]| {
            let to8 = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
            let [r, g, b, a] = rgba.map(to8);
            s.brush.color = Color::rgba8(r, g, b, a);
            // As QColor reads a name: #AARRGGBB.
            keep("color", format!("#{a:02x}{r:02x}{g:02x}{b:02x}"));
        };
        let now = s.brush.color.rgba_f();
        s.colour_ask = Some(Box::new(crate::colorpick::Ask { title: "Brush Color", alpha: true, now, project: false, set: Box::new(set) }));
        ui.close();
    }
    ui.separator();
    for (level, name) in ["No Smoothing", "Some Smoothing", "Much Smoothing"].iter().enumerate() {
        if ui.radio_value(&mut s.brush.smoothing, level as i32, *name).changed() {
            keep("smoothing", s.brush.smoothing.to_string());
        }
    }
    if tool == Tool::Clone {
        ui.separator();
        if ui
            .checkbox(&mut s.brush.aligned, "Aligned")
            .on_hover_text("Later strokes keep the first stroke's distance from the source; off, each starts from the source again")
            .changed()
        {
            s.brush.offset = None;
            s.brush.copy = Wtf8::new();
            keep("cloneAligned", s.brush.aligned.to_string());
        }
        return;
    }
    if tool == Tool::Eraser {
        return; // it draws nothing to write on
    }
    ui.separator();
    if ui.checkbox(&mut s.brush.write_on, "Write On").on_hover_text("Each stroke drawn from the playhead in as long as it took to draw (Trim End keyed 0 to 100)").changed() {
        keep("writeOn", s.brush.write_on.to_string());
    }
    if ui.checkbox(&mut s.brush.taper, "Tapered Ends").on_hover_text("Each stroke narrows to a point at its ends, as ink does (a Taper on its stroke)").changed() {
        keep("taper", s.brush.taper.to_string());
    }
}

/// The stroke being drawn, and where the Clone Stamp clones from.
pub fn draw(painter: &Painter, s: &State, tool: Tool, draft: &[Point], to_screen: &dyn Fn(f64, f64) -> Pos2) {
    let scale = (to_screen(1.0, 0.0).x - to_screen(0.0, 0.0).x).abs();
    if !draft.is_empty() {
        let ink = match tool {
            Tool::Eraser => Color32::from_rgba_unmultiplied(255, 255, 255, 110),
            Tool::Clone => Color32::from_rgba_unmultiplied(120, 200, 255, 120),
            _ => {
                let [r, g, b, a] = s.brush.color.rgba_f();
                let to8 = |v: f32| (v * 255.0).round() as u8;
                Color32::from_rgba_unmultiplied(to8(r), to8(g), to8(b), to8(a))
            }
        };
        let width = (s.brush.size as f32 * scale).max(1.0);
        let line: Vec<Pos2> = draft.iter().map(|&(x, y)| to_screen(x, y)).collect();
        // Round ends, as Qt's pen.
        painter.circle_filled(line[0], width / 2.0, ink);
        if line.len() > 1 {
            painter.circle_filled(line[line.len() - 1], width / 2.0, ink);
            painter.add(Shape::line(line, Line::new(width, ink)));
        }
    }
    if tool == Tool::Clone && !s.brush.source_layer.is_empty() {
        let at = match draft.last() {
            Some(&last) => {
                let offset = s.brush.offset.filter(|_| s.brush.aligned).unwrap_or((draft[0].0 - s.brush.source.0, draft[0].1 - s.brush.source.1));
                (last.0 - offset.0, last.1 - offset.1)
            }
            None => s.brush.source,
        };
        let c = to_screen(at.0, at.1);
        let r = (s.brush.size as f32 * scale / 2.0).max(4.0);
        for line in [Line::new(3.0, Color32::from_black_alpha(160)), Line::new(1.2, Color32::WHITE)] {
            painter.circle_stroke(c, r, line);
            for (dx, dy) in [(-1.0, 0.0), (1.0, 0.0), (0.0, -1.0), (0.0, 1.0)] {
                let way = egui::Vec2::new(dx, dy);
                painter.line_segment([c + way * (r - 3.0), c + way * (r + 5.0)], line);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use wavy_core::project::Picture;

    fn orange(p: tiny_skia::PremultipliedColorU8) -> bool {
        p.red() > 200 && p.green() > 90 && p.green() < 170 && p.blue() < 60
    }

    fn shot(s: &State) -> tiny_skia::Pixmap {
        wavy_render::Renderer::new().render(&s.scene, s.scene.frame, 640, 360)
    }

    fn state() -> State {
        let mut s = State::for_tests();
        s.scene.width = 640;
        s.scene.height = 360;
        s.scene.fps = 30;
        s.scene.frames = 120;
        s.scene.layers.clear();
        s.brush = Brush::default();
        s
    }

    fn wave() -> Vec<Point> {
        (0..=200).map(|i| (120.0 + f64::from(i) * 2.0, 180.0 + 60.0 * (f64::from(i) * 0.05).sin())).collect()
    }

    /// The Qt program's checks of the Brush tool.
    #[test]
    fn a_stroke_is_a_shape_layer_of_its_own() {
        let mut s = state();
        s.brush.size = 10.0;
        s.brush.color = Color::rgba8(255, 128, 0, 255);
        assert_eq!(add_stroke(&mut s, &wave(), 1.5), Some(0));
        let l = s.scene.layers[0].clone();
        assert_eq!(l.name.to_string(), "Brush Stroke 1");
        assert!(l.kind == "shape" && !l.shape_closed && !l.shape_fill && l.stroke_width == 10.0 && l.stroke_mode == 2 && l.shape_stroke_cap == 0);
        assert!(l.shape_points.len() >= 4 && l.shape_points.len() < 40, "{}", l.shape_points.len());
        let p = shot(&s);
        assert!(orange(p.pixel(320, 122).unwrap()), "{:?}", p.pixel(320, 122));
        assert!(!orange(p.pixel(320, 300).unwrap()));
        // A click alone draws a dot as wide as the brush.
        assert_eq!(add_stroke(&mut s, &[(560.0, 320.0)], 0.0), Some(0));
        assert_eq!(s.scene.layers[0].name.to_string(), "Brush Stroke 2");
        let p = shot(&s);
        assert!(orange(p.pixel(560, 320).unwrap()) && orange(p.pixel(557, 320).unwrap()) && !orange(p.pixel(568, 320).unwrap()));
        // Write On keys Trim End from the playhead for as long as it took.
        s.brush.write_on = true;
        s.scene.frame = 10.0;
        add_stroke(&mut s, &wave(), 1.0);
        let keys: Vec<(f64, f64)> = s.scene.layers[0].p[slot::SHAPE_TRIM_END].keys.keys().iter().map(|k| (k.frame, k.value)).collect();
        assert_eq!(keys, vec![(10.0, 0.0), (40.0, 100.0)]);
        for _ in 0..3 {
            s.undo();
        }
        assert!(s.scene.layers.is_empty(), "each stroke is one undo step");
    }

    fn picture(colour: impl Fn(u32) -> [u8; 3], w: u32, h: u32, name: &str) -> Layer {
        let mut pixels = vec![0u8; (w * h * 4) as usize];
        for (i, p) in pixels.chunks_exact_mut(4).enumerate() {
            let [r, g, b] = colour(i as u32 % w);
            p.copy_from_slice(&[r, g, b, 255]);
        }
        let mut l = Layer::new();
        l.kind = "image".into();
        l.name = Wtf8::from(name);
        l.picture = Picture::Data(crate::import::png_data_url(&pixels, w, h).unwrap());
        l.duration = 120.0;
        l.p[slot::POSITION_X].base = 320.0;
        l.p[slot::POSITION_Y].base = 180.0;
        l.p[slot::ANCHOR_X].base = 0.0;
        l.p[slot::ANCHOR_Y].base = 0.0;
        l
    }

    #[test]
    fn the_eraser_cuts_a_layer_with_a_mask_of_the_stroke() {
        let mut s = state();
        s.brush.size = 12.0;
        s.scene.layers.push(Arc::new(picture(|_| [40, 200, 90], 400, 200, "Plate")));
        s.chosen = Some(0);
        let across: Vec<Point> = (0..=60).map(|i| (150.0 + f64::from(i) * 5.0, 180.0 + 4.0 * (f64::from(i) * 0.3).sin())).collect();
        let green = |p: tiny_skia::PremultipliedColorU8| p.green() > 150 && p.red() < 90;
        let before = shot(&s);
        assert!(green(before.pixel(300, 181).unwrap()), "{:?}", before.pixel(300, 181));
        assert_eq!(erase_stroke(&mut s, &across), Some(0));
        let m = s.scene.layers[0].masks[0].as_object().unwrap().clone();
        assert_eq!((m.text("name").to_string(), m.text("mode").to_string()), ("Erase 1".into(), "Subtract".into()));
        let p = shot(&s);
        let at = |x, y| p.pixel(x, y).unwrap();
        assert!(!green(at(300, 181)) && !green(at(152, 180)), "{:?}", at(300, 181));
        assert!(green(at(300, 160)) && green(at(300, 200)) && green(at(130, 180)) && green(at(470, 180)));
        s.undo();
        assert!(s.scene.layers[0].masks.is_empty());
        // A loop takes its ring away and leaves its middle.
        let ring: Vec<Point> = (0..=72).map(|i| (320.0 + 60.0 * (f64::from(i) * std::f64::consts::PI / 36.0).cos(), 180.0 + 60.0 * (f64::from(i) * std::f64::consts::PI / 36.0).sin())).collect();
        assert_eq!(erase_stroke(&mut s, &ring), Some(0));
        let p = shot(&s);
        let at = |x, y| p.pixel(x, y).unwrap();
        assert!(green(at(320, 180)) && !green(at(380, 180)) && !green(at(320, 120)) && green(at(320, 100)));
    }

    #[test]
    fn the_clone_stamp_copies_what_is_at_the_source() {
        let mut s = state();
        s.brush.size = 16.0;
        // Red on the left, blue on the right.
        s.scene.layers.push(Arc::new(picture(|x| if x < 200 { [230, 40, 40] } else { [40, 40, 230] }, 400, 200, "Plate")));
        s.chosen = Some(0);
        let stroke = |y: f64| -> Vec<Point> { (0..=10).map(|i| (430.0 + f64::from(i) * 4.0, y)).collect() };
        assert_eq!(clone_stroke(&mut s, &stroke(180.0)), None);
        assert!(set_clone_source(&mut s, (200.0, 180.0)));
        let red = |p: tiny_skia::PremultipliedColorU8| p.red() > 180 && p.blue() < 90;
        let blue = |p: tiny_skia::PremultipliedColorU8| p.blue() > 180 && p.red() < 90;
        assert_eq!(clone_stroke(&mut s, &stroke(180.0)), Some(0));
        assert_eq!(s.scene.layers[0].name.to_string(), "Plate Clone 1");
        assert_eq!(s.chosen, Some(1));
        let p = shot(&s);
        let at = |x, y| p.pixel(x, y).unwrap();
        assert!(red(at(450, 180)) && blue(at(450, 150)) && red(at(300, 180)), "{:?} {:?}", at(450, 180), at(450, 150));
        // Aligned, the next stroke goes into the same copy.
        assert_eq!(clone_stroke(&mut s, &stroke(230.0)), Some(0));
        assert!(s.scene.layers.len() == 2 && s.scene.layers[0].masks.len() == 2 && red(shot(&s).pixel(450, 230).unwrap()));
        // Not aligned, from the source again, in a copy of its own.
        s.brush.aligned = false;
        assert_eq!(clone_stroke(&mut s, &stroke(130.0)), Some(1));
        assert_eq!(s.scene.layers[1].name.to_string(), "Plate Clone 2");
        assert!(red(shot(&s).pixel(450, 130).unwrap()));
    }
}
