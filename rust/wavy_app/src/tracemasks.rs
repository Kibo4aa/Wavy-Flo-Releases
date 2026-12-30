//! Layer > Trace Masks (traceMasksCore, traceMasks): masks traced from what a
//! layer shows -- its alpha, its brightness or one colour -- at the playhead,
//! or at each frame of the layer as one mask's Mask Path keys: a roto from a
//! keyed shot, a logo's shapes as masks to feather, expand and animate.

use crate::modal::ShowModal as _;
use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use eframe::egui;
use wavy_core::project::frame::Frames;
use wavy_core::project::{Json, Object, Scene, Wtf8};
use wavy_render::maskshapes;
use wavy_render::Renderer;

use crate::app::State;
use crate::maskcmds::{key_mask_path, next_mask_name};
use crate::trace::{contours, shape_points, signed_area, simplified, smooth_path};

/// MaskTraceOptions.
#[derive(Clone, Debug, PartialEq)]
pub struct Options {
    /// 0 alpha, 1 brightness, 2 red, 3 green, 4 blue.
    pub channel: usize,
    /// Percent: where the outline runs.
    pub threshold: i32,
    /// The other side of it traced.
    pub invert: bool,
    /// With the layer's effects, as it shows.
    pub effects: bool,
    /// Main pixels the kept outline may stray from the traced one.
    pub tolerance: f64,
    /// Square Main pixels: smaller shapes are left out.
    pub smallest: f64,
    /// Degrees: a point turning more is a corner.
    pub corner_angle: f64,
    /// A mask for each shape, with its holes (at the playhead).
    pub apart: bool,
    /// Each frame of the layer: one mask, a Mask Path key a frame.
    pub every_frame: bool,
    /// A key every this many frames.
    pub step: i32,
}

impl Default for Options {
    fn default() -> Options {
        Options { channel: 0, threshold: 50, invert: false, effects: true, tolerance: 0.6, smallest: 12.0, corner_angle: 40.0, apart: true, every_frame: false, step: 1 }
    }
}

/// A layer to trace: its id, and the Main's frames to trace it at.
#[derive(Clone)]
struct Source {
    id: Wtf8,
    frames: Vec<f64>,
}

/// What was traced on one layer: at each frame, the points of each mask.
pub struct Traced {
    id: Wtf8,
    frames: Vec<(f64, Vec<Vec<Json>>)>,
}

type Point = (f64, f64);

/// Whether `p` lies inside the polygon (odd-even).
fn inside(polygon: &[Point], p: Point) -> bool {
    let n = polygon.len();
    let mut within = false;
    for i in 0..n {
        let (a, b) = (polygon[i], polygon[(i + 1) % n]);
        if (a.1 <= p.1 && p.1 < b.1) || (b.1 <= p.1 && p.1 < a.1) {
            if a.0 + (p.1 - a.1) / (b.1 - a.1) * (b.0 - a.0) <= p.0 {
                within = !within;
            }
        }
    }
    within
}

/// What one layer shows at a Main frame, traced: the points of a mask for each
/// shape with the holes in it (or one for everything), in the layer's own
/// coordinates.
fn trace_at(renderer: &mut Renderer, scene: &Scene, index: usize, frame: f64, options: &Options) -> Vec<Vec<Json>> {
    let source = &scene.layers[index];
    let mut drawn: HashSet<Wtf8> = [source.id.clone()].into();
    if source.kind == "group" {
        let mut grew = true;
        while grew {
            grew = false;
            for l in &scene.layers {
                if !drawn.contains(&l.id) && !l.group_id.is_empty() && drawn.contains(&l.group_id) {
                    drawn.insert(l.id.clone());
                    grew = true;
                }
            }
        }
    }
    let mut holders: HashSet<Wtf8> = HashSet::new();
    let mut up = source.group_id.clone();
    while !up.is_empty() && !holders.contains(&up) {
        holders.insert(up.clone());
        up = scene.layers.iter().find(|l| l.id == up).map_or_else(Wtf8::new, |h| h.group_id.clone());
    }
    let mut alone: Scene = scene.clone();
    alone.frame = frame;
    alone.motion_blur = false;
    for layer in alone.layers.iter_mut() {
        let l = Arc::make_mut(layer);
        l.isolated = false;
        if l.kind == "camera" || l.kind == "light" || l.kind == "audio" {
            continue;
        }
        if l.id == source.id {
            l.visible = true;
            l.masks.clear();
            if !options.effects {
                l.applied_effects = Object::new();
            }
        } else if holders.contains(&l.id) {
            l.visible = true;
        } else if !drawn.contains(&l.id) {
            // Hidden, and no longer taking anything as its matte: a layer used
            // as one would not draw as itself.
            l.visible = false;
            l.track_matte_id = Wtf8::new();
        }
    }
    // Drawn finely where it lies: at least a pixel a pixel of the Main, up to
    // four, its longer side near 2048.
    let (main_w, main_h) = (f64::from(scene.width.max(1)), f64::from(scene.height.max(1)));
    let bounds = renderer.own_bounds(&alone, index, frame);
    let world = Frames::new(&alone).world_transform(index, frame);
    let corners = [(bounds.x, bounds.y), (bounds.right(), bounds.y), (bounds.right(), bounds.bottom()), (bounds.x, bounds.bottom())].map(|c| world.map(c.0, c.1));
    let left = (corners.iter().fold(f64::MAX, |a, c| a.min(c.0)) - 2.0).max(0.0);
    let top = (corners.iter().fold(f64::MAX, |a, c| a.min(c.1)) - 2.0).max(0.0);
    let right = (corners.iter().fold(f64::MIN, |a, c| a.max(c.0)) + 2.0).min(main_w);
    let bottom = (corners.iter().fold(f64::MIN, |a, c| a.max(c.1)) + 2.0).min(main_h);
    if !(right > left && bottom > top) {
        return Vec::new();
    }
    let k = (2048.0 / (right - left).max(bottom - top)).clamp(1.0, 4.0);
    let size = ((main_w * k).ceil() as u32, (main_h * k).ceil() as u32);
    let x0 = ((left * k).floor() as i64).max(0);
    let y0 = ((top * k).floor() as i64).max(0);
    let x1 = ((left * k + (right - left) * k).ceil() as i64).min(i64::from(size.0));
    let y1 = ((top * k + (bottom - top) * k).ceil() as i64).min(i64::from(size.1));
    if x1 <= x0 || y1 <= y0 {
        return Vec::new();
    }
    let picture = renderer.render(&alone, frame, size.0, size.1);
    let (w, h) = ((x1 - x0) as usize, (y1 - y0) as usize);
    // The coverage traced: the alpha, the brightness or one colour, each as
    // much as shows (premultiplied: nothing where the layer is clear).
    let mut coverage = Vec::with_capacity(w * h);
    let data = picture.data();
    for y in y0..y1 {
        let row = y as usize * size.0 as usize;
        coverage.extend((x0..x1).map(|x| {
            let at = (row + x as usize) * 4;
            let (r, g, b) = (u32::from(data[at]), u32::from(data[at + 1]), u32::from(data[at + 2]));
            let v = match options.channel {
                1 => ((2126 * r + 7152 * g + 722 * b + 5000) / 10000) as u8,
                2 => data[at],
                3 => data[at + 1],
                4 => data[at + 2],
                _ => data[at + 3],
            };
            if options.invert {
                255 - v
            } else {
                v
            }
        }));
    }
    let threshold = ((f64::from(options.threshold) * 2.55).round() as i32).clamp(1, 255);
    let mut kept: Vec<(Vec<Point>, f64)> = Vec::new();
    for outline in contours(&coverage, w, h, w, threshold) {
        let area = signed_area(&outline);
        if area.abs() < options.smallest.max(0.0) * k * k {
            continue;
        }
        let fewer = simplified(&outline, (options.tolerance * k).max(0.01));
        if fewer.len() >= 3 {
            kept.push((fewer, area));
        }
    }
    if kept.is_empty() {
        return Vec::new();
    }
    // The largest first. It is always a shape's outline -- a hole lies inside
    // something larger -- and the way it runs round tells shapes from holes.
    kept.sort_by(|a, b| b.1.abs().total_cmp(&a.1.abs()));
    let shape_way = kept[0].1 > 0.0;
    let mut groups: Vec<Vec<Vec<Point>>> = Vec::new();
    if !(options.apart && !options.every_frame) {
        groups.push(kept.iter().map(|l| l.0.clone()).collect());
    } else {
        let mut group_of: Vec<Option<usize>> = vec![None; kept.len()];
        for i in 0..kept.len() {
            if (kept[i].1 > 0.0) == shape_way {
                group_of[i] = Some(groups.len());
                groups.push(vec![kept[i].0.clone()]);
                continue;
            }
            // A hole goes with the smallest shape round it.
            for j in (0..i).rev() {
                if let Some(g) = group_of[j] {
                    if inside(&kept[j].0, kept[i].0[0]) {
                        groups[g].push(kept[i].0.clone());
                        break;
                    }
                }
            }
        }
    }
    let Some(back) = Frames::new(scene).world_transform(index, frame).inverted() else { return Vec::new() };
    let carry = |p: Point| back.map(p.0 / k + x0 as f64 / k, p.1 / k + y0 as f64 / k);
    groups.iter().map(|group| shape_points(&smooth_path(group, options.corner_angle), carry)).filter(|points| !points.is_empty()).collect()
}

/// The layers of `layers` that can be traced, and how many 3D ones were left
/// out.
fn sources(scene: &Scene, layers: &[usize], options: &Options) -> (Vec<Source>, usize) {
    let (mut found, mut flat) = (Vec::new(), 0);
    for &i in layers {
        let Some(l) = scene.layers.get(i) else { continue };
        if matches!(l.kind.as_bytes(), b"camera" | b"light" | b"audio" | b"empty") || l.is_structure() {
            continue;
        }
        if l.three_d {
            flat += 1;
            continue;
        }
        let frames = if options.every_frame {
            let first = (l.start - 1e-6).ceil().max(0.0);
            let last = (f64::from(scene.frames.max(1)) - 1.0).min((l.start + l.duration - 1e-6).ceil() - 1.0);
            let step = f64::from(options.step.max(1));
            (0..).map(|k| first + f64::from(k) * step).take_while(|&f| f <= last + 1e-6).collect()
        } else {
            vec![scene.frame]
        };
        found.push(Source { id: l.id.clone(), frames });
    }
    (found, flat)
}

/// Every source traced; `progress` answering false stops it (none).
fn trace(renderer: &mut Renderer, scene: &Scene, sources: &[Source], options: &Options, progress: &mut dyn FnMut(f64) -> bool) -> Option<Vec<Traced>> {
    let total: usize = sources.iter().map(|s| s.frames.len()).sum();
    let mut done = 0;
    let mut all = Vec::new();
    for source in sources {
        let Some(index) = scene.layers.iter().position(|l| l.id == source.id) else { continue };
        let mut frames = Vec::new();
        for &frame in &source.frames {
            if !progress(if total > 0 { done as f64 / total as f64 } else { 0.0 }) {
                return None;
            }
            frames.push((frame, trace_at(renderer, scene, index, frame, options)));
            done += 1;
        }
        all.push(Traced { id: source.id.clone(), frames });
    }
    progress(1.0);
    Some(all)
}

fn new_mask(l: &mut wavy_core::project::Layer, points: Vec<Json>) -> usize {
    let mut o = Object::new();
    o.insert("name", Json::String(Wtf8::from(next_mask_name(&l.masks).as_str())));
    o.insert("points", Json::Array(points));
    o.insert("closed", Json::Bool(true));
    o.insert("enabled", Json::Bool(true));
    o.insert("mode", Json::String(Wtf8::from("Add")));
    o.insert("inverted", Json::Bool(false));
    o.insert("expansion", Json::Double(0.0));
    o.insert("feather", Json::Double(0.0));
    l.masks.push(Json::Object(o));
    l.masks.len() - 1
}

fn plural(n: usize) -> &'static str {
    if n == 1 {
        ""
    } else {
        "s"
    }
}

/// The traced masks put on their layers, one undo step; how many masks.
fn apply(s: &mut State, traced: &[Traced], options: &Options, flat: usize) -> usize {
    let shapes: usize = traced.iter().flat_map(|t| &t.frames).map(|f| f.1.len()).sum();
    if shapes == 0 {
        s.status = if options.every_frame {
            "Nothing of the selected layer shows inside the Main to trace.".into()
        } else {
            "Nothing of the selected layer shows inside the Main at this frame.".into()
        };
        return 0;
    }
    let (mut made, mut keyed, mut layers_traced) = (0usize, 0usize, 0usize);
    s.change(|scene| {
        for t in traced {
            let Some(index) = scene.layers.iter().position(|l| l.id == t.id) else { continue };
            let l = Arc::make_mut(&mut scene.layers[index]);
            let before = made;
            if !options.every_frame {
                for points in t.frames.first().map(|f| f.1.clone()).unwrap_or_default() {
                    new_mask(l, points);
                    made += 1;
                }
            } else {
                // One mask, its outline keyed at each frame traced.
                let mut mask = None;
                for (frame, paths) in &t.frames {
                    let Some(points) = paths.first().cloned() else { continue };
                    let at = frame - l.start;
                    match mask {
                        None => {
                            let m = new_mask(l, points);
                            made += 1;
                            key_mask_path(l, m, at);
                            mask = Some(m);
                        }
                        Some(m) => maskshapes::set_points_at(l, m, at, points),
                    }
                    keyed += 1;
                }
            }
            if made > before {
                l.masks_expanded = true;
                layers_traced += 1;
            }
        }
    });
    let mut message = if options.every_frame {
        format!("Traced {keyed} frame{} into Mask Path keys on {layers_traced} layer{}.", plural(keyed), plural(layers_traced))
    } else {
        format!("Traced {made} mask{} on {layers_traced} layer{}.", plural(made), plural(layers_traced))
    };
    if flat > 0 {
        message += " 3D layers were left out.";
    }
    s.status = message;
    made
}

fn nothing(flat: usize) -> String {
    if flat > 0 {
        "Trace Masks works on 2D layers: a 3D layer is seen through the camera.".into()
    } else {
        "Select a layer that shows something to trace masks from.".into()
    }
}

/// traceMasksCore: traced and applied at once (tests and scripts).
#[cfg(test)]
pub fn trace_masks(s: &mut State, layers: &[usize], options: &Options) -> usize {
    let (found, flat) = sources(&s.scene, layers, options);
    if found.is_empty() {
        s.status = nothing(flat);
        return 0;
    }
    let scene = s.scene.clone();
    let traced = trace(s.renderer_ready(), &scene, &found, options, &mut |_| true).unwrap_or_default();
    apply(s, &traced, options, flat)
}

struct Running {
    options: Options,
    flat: usize,
    stop: Arc<AtomicBool>,
    done: Arc<Mutex<f64>>,
    thread: std::thread::JoinHandle<Option<Vec<Traced>>>,
}

#[derive(Default)]
pub struct TraceMasks {
    /// The dialog, open.
    dialog: Option<Options>,
    running: Option<Running>,
}

fn kept_options() -> Options {
    let number = |key: &str, none: f64, low: f64, high: f64| {
        let v = wavy_script::settings::app_get("traceMasks", key);
        let n = if v.is_undef() { none } else { v.num() };
        if n.is_finite() {
            n.clamp(low, high)
        } else {
            none
        }
    };
    let switch = |key: &str, none: bool| {
        let v = wavy_script::settings::app_get("traceMasks", key);
        if v.is_undef() {
            none
        } else {
            v.string() == "true"
        }
    };
    Options {
        channel: number("channel", 0.0, 0.0, 4.0) as usize,
        threshold: number("threshold", 50.0, 1.0, 99.0) as i32,
        invert: switch("invert", false),
        effects: switch("effects", true),
        tolerance: number("tolerance", 0.6, 0.1, 20.0),
        smallest: number("smallest", 12.0, 0.0, 1e6).floor(),
        corner_angle: number("corner", 40.0, 0.0, 180.0).floor(),
        apart: switch("apart", true),
        every_frame: switch("everyFrame", false),
        step: number("step", 1.0, 1.0, 60.0) as i32,
    }
}

fn keep_options(o: &Options) {
    for (key, value) in [
        ("channel", o.channel.to_string()),
        ("threshold", o.threshold.to_string()),
        ("invert", o.invert.to_string()),
        ("effects", o.effects.to_string()),
        ("tolerance", o.tolerance.to_string()),
        ("smallest", (o.smallest as i64).to_string()),
        ("corner", (o.corner_angle as i64).to_string()),
        ("apart", o.apart.to_string()),
        ("everyFrame", o.every_frame.to_string()),
        ("step", o.step.to_string()),
    ] {
        wavy_script::settings::app_set("traceMasks", key, &wavy_script::V::from(value));
    }
}

/// The menu command: how to trace.
pub fn open(s: &mut State) {
    if s.targets().is_empty() {
        s.status = "Select a layer to trace masks from.".into();
        return;
    }
    if s.masks_tracing.running.is_none() {
        s.masks_tracing.dialog = Some(kept_options());
    }
}

/// The dialog and the tracing; called every pass over the window.
pub fn frame(ctx: &egui::Context, s: &mut State) {
    if let Some(mut o) = s.masks_tracing.dialog.take() {
        let mut shown = true;
        let mut answer = None;
        egui::Window::new("Trace Masks").collapsible(false).resizable(false).open(&mut shown).show_modal(ctx, |ui| {
            egui::Grid::new("trace masks").num_columns(2).spacing([12.0, 5.0]).show(ui, |ui| {
                let choose = |ui: &mut egui::Ui, id: &str, names: &[&str], value: &mut usize| {
                    egui::ComboBox::from_id_salt(id).selected_text(names[(*value).min(names.len() - 1)]).show_ui(ui, |ui| {
                        for (i, name) in names.iter().enumerate() {
                            ui.selectable_value(value, i, *name);
                        }
                    });
                };
                ui.label("Trace");
                choose(ui, "channel", &["Alpha", "Brightness", "Red", "Green", "Blue"], &mut o.channel);
                ui.end_row();
                ui.label("Threshold");
                ui.add(crate::params::DialogNumber::new(&mut o.threshold).range(1..=99).suffix(" %"));
                ui.end_row();
                ui.label("");
                ui.checkbox(&mut o.invert, "The other side: where it does not show");
                ui.end_row();
                ui.label("");
                ui.checkbox(&mut o.effects, "With the layer's effects, as it shows");
                ui.end_row();
                ui.label("Tolerance");
                ui.add(crate::params::DialogNumber::new(&mut o.tolerance).range(0.1..=20.0).speed(0.1).fixed_decimals(1).suffix(" px"));
                ui.end_row();
                ui.label("Smallest shape");
                ui.add(crate::params::DialogNumber::new(&mut o.smallest).range(0.0..=1e6).max_decimals(0).suffix(" square px"));
                ui.end_row();
                ui.label("Corner angle");
                ui.add(crate::params::DialogNumber::new(&mut o.corner_angle).range(0.0..=180.0).max_decimals(0).suffix(" degrees"));
                ui.end_row();
                ui.label("Masks");
                let mut how = usize::from(!o.apart);
                ui.add_enabled_ui(!o.every_frame, |ui| choose(ui, "masks", &["A mask for each shape", "One mask for everything"], &mut how));
                o.apart = how == 0;
                ui.end_row();
                ui.label("Time span");
                let mut span = usize::from(o.every_frame);
                choose(ui, "span", &["This frame", "Each frame of the layer, as Mask Path keys"], &mut span);
                o.every_frame = span == 1;
                ui.end_row();
                ui.label("A key every");
                ui.add_enabled(o.every_frame, crate::params::DialogNumber::new(&mut o.step).range(1..=60).suffix(" frames"));
                ui.end_row();
            });
            ui.set_max_width(420.0);
            ui.label("Traces what each selected layer shows inside the Main, its own masks left off, into masks on it. Each frame of the layer gives one mask with a Mask Path key at every frame traced: a roto of a keyed shot, to refine. Tolerance is how far the outline may stray to keep fewer points; a point turning more than the corner angle stays a corner.");
            if let Some(ok) = crate::modal::ok_cancel(ui, "OK") {
                answer = Some(ok);
            }
        });
        match answer {
            Some(true) => start(s, o),
            None if shown => s.masks_tracing.dialog = Some(o),
            _ => {}
        }
    }
    let Some(running) = &s.masks_tracing.running else { return };
    if running.thread.is_finished() {
        let Some(r) = s.masks_tracing.running.take() else { return };
        match r.thread.join().ok().flatten() {
            Some(traced) => {
                apply(s, &traced, &r.options, r.flat);
            }
            None => s.status = "Trace Masks stopped: nothing was changed.".into(),
        }
        return;
    }
    let done = *running.done.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let stop = running.stop.clone();
    egui::Window::new("Trace Masks").id(egui::Id::unique("tracing masks")).collapsible(false).resizable(false).show_modal(ctx, |ui| {
        ui.label("Tracing masks\u{2026}");
        ui.add(egui::ProgressBar::new(done as f32).desired_width(260.0));
        if ui.button("Stop").clicked() {
            stop.store(true, Ordering::Relaxed);
        }
    });
    ctx.request_repaint_after(std::time::Duration::from_millis(100));
}

fn start(s: &mut State, options: Options) {
    keep_options(&options);
    let layers = s.targets();
    let (found, flat) = sources(&s.scene, &layers, &options);
    if found.is_empty() {
        s.status = nothing(flat);
        return;
    }
    let scene = s.scene.clone();
    let (stop, done) = (Arc::new(AtomicBool::new(false)), Arc::new(Mutex::new(0.0)));
    let (stop2, done2, o) = (stop.clone(), done.clone(), options.clone());
    let thread = std::thread::spawn(move || {
        let mut renderer = Renderer::new();
        renderer.set_packs(wavy_render::packs::program_packs(None));
        trace(&mut renderer, &scene, &found, &o, &mut |f| {
            *done2.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = f;
            !stop2.load(Ordering::Relaxed)
        })
    });
    s.masks_tracing.running = Some(Running { options, flat, stop, done, thread });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_solid_traced_into_a_mask_and_keys() {
        let mut s = State::for_tests();
        s.change(|scene| {
            scene.width = 200;
            scene.height = 100;
            scene.frames = 10;
            scene.frame = 0.0;
            scene.layers.clear();
        });
        s.change(|scene| {
            wavy_core::edit::add_layer(scene, "rect", &Wtf8::new());
        });
        s.change(|scene| {
            let l = Arc::make_mut(&mut scene.layers[0]);
            l.start = 2.0;
            l.duration = 5.0;
        });
        let steps = s.history.steps().0;
        // Before the layer starts there is nothing to trace.
        assert_eq!(trace_masks(&mut s, &[0], &Options::default()), 0);
        s.scene.frame = 3.0;
        assert_eq!(trace_masks(&mut s, &[0], &Options::default()), 1);
        assert_eq!(s.status, "Traced 1 mask on 1 layer.");
        assert_eq!(s.history.steps().0, steps + 1);
        let l = s.scene.layers[0].clone();
        let mask = l.masks[0].as_object().unwrap();
        assert_eq!((mask.text("name").to_string(), mask.text("mode").to_string(), l.masks_expanded), ("Mask 1".into(), "Add".into(), true));
        // The outline runs round the shape, in the layer's own coordinates.
        let now = s.scene.clone();
        let bounds = s.renderer_ready().own_bounds(&now, 0, 3.0);
        let points = maskshapes::points_at(&l, 0, 1.0);
        assert!(points.len() >= 4);
        for node in &points {
            let p = maskshapes::point(node, "p");
            assert!(p.0 >= bounds.x - 2.0 && p.0 <= bounds.right() + 2.0 && p.1 >= bounds.y - 2.0 && p.1 <= bounds.bottom() + 2.0, "{p:?} {bounds:?}");
        }
        s.undo();
        assert!(s.scene.layers[0].masks.is_empty());
        // Each frame of the layer: one mask, a key at each.
        let each = Options { every_frame: true, step: 2, ..Options::default() };
        assert_eq!(trace_masks(&mut s, &[0], &each), 1);
        assert_eq!(s.status, "Traced 3 frames into Mask Path keys on 1 layer.");
        let l = &s.scene.layers[0];
        let curve = maskshapes::path_curve(l, 0).unwrap();
        let at: Vec<f64> = l.at(curve).unwrap().keys.keys().iter().map(|k| k.frame).collect();
        assert_eq!(at, vec![0.0, 2.0, 4.0]);
    }
}
