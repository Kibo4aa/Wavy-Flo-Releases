//! OpenFX plug-ins as layer effects (main.cpp's OfxPluginAdapter,
//! registerHostEffects, layerPluginValues, layerPluginTexts, pressOfxButton
//! and the OpenFX lines of the Effect Controls; the host itself is
//! wavy_ofx). They are loaded in the background as the program starts --
//! each run in a plug-in host process of its own (this program started with
//! --ofx-worker), so one that crashes or hangs takes only that down -- and
//! offered under Add Effect > OpenFX by the group each files itself in.
//!
//! An effect is kept as any plug-in's is: on in applied_effects, its
//! settings in surface_effects -- numbers, switches and choices, colours by
//! name, texts and what the plug-in keeps without a control, the layers it
//! takes -- and a setting that is animated in the curve "effect/setting".
//! `--no-ofx` (or ofx/enabled false in the settings) loads none,
//! `--ofx-rescan` asks again of plug-ins turned away before, and
//! `--ofx-in-process` runs them in this process, for looking into one.

use crate::modal::ShowModal as _;
use std::collections::{BTreeMap, HashMap, HashSet};
#[cfg(test)]
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

use eframe::egui;
use wavy_core::edit;
use wavy_core::project::frame::Frames;
use wavy_core::project::settings;
use wavy_core::project::transform::Transform;
use wavy_core::project::{Color, Json, Layer, Object, Wtf8};
use wavy_ofx::{Control, ControlKind, EffectEntry, EffectKind, OtherTimes, Picture, Pixels, RenderOptions, TextMode};
use wavy_render::host::HostRender;
use wavy_render::raster::Rect;

use crate::app::State;
use crate::effects::{colour_name, curve_id, key_from, set_setting, shown_setting};
use crate::keying;
use crate::params::{self, rows, Num};
use crate::settingrows::{in_ink, press_setting, Row};
use crate::theme::hex;
use crate::theme;

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// The plug-ins loaded, each by the name the project keeps for it.
pub struct Plugins {
    entries: Vec<EffectEntry>,
    by_name: HashMap<String, usize>,
    /// What went wrong last (shown once), and what is waiting to be shown.
    problem: Mutex<(String, Option<String>)>,
    /// region_reach's answers, by what decides them.
    reaches: Mutex<HashMap<String, f64>>,
}

static LOADED: OnceLock<Arc<Plugins>> = OnceLock::new();

/// The plug-ins, once they are loaded.
pub fn plugins() -> Option<Arc<Plugins>> {
    LOADED.get().cloned()
}

/// The plug-in named so in the project, if one is loaded.
pub fn entry(name: &str) -> Option<EffectEntry> {
    plugins().and_then(|p| p.entry(name).cloned())
}

impl Plugins {
    /// The plug-in named so -- or the one it is another of, on a layer with more than one
    /// (settings::another): each a copy of its own to the plug-in (`instance`).
    pub fn entry(&self, name: &str) -> Option<&EffectEntry> {
        let first = || wavy_core::project::settings::another(name).and_then(|(first, _)| self.by_name.get(first));
        self.by_name.get(name).or_else(first).map(|&i| &self.entries[i])
    }

    pub fn entries(&self) -> &[EffectEntry] {
        &self.entries
    }

    /// reportOfxProblem: shown once, not again while it is the same.
    fn report(&self, problem: String) {
        if problem.is_empty() {
            return;
        }
        let mut held = lock(&self.problem);
        if held.0 == problem {
            return;
        }
        held.0 = problem.clone();
        held.1 = Some(problem);
    }

    /// What went wrong and has not been shown yet.
    pub fn take_problem(&self) -> Option<String> {
        lock(&self.problem).1.take()
    }
}

/// The copy of an effect one layer keeps (plug-ins keep state between frames).
pub fn instance(l: &Layer, name: &str) -> String {
    format!("{}|{}", l.id, name)
}

/// Started with the program: the plug-ins loaded on a thread of their own
/// and handed to the renderers; `ready` is called once they are.
pub fn start(args: &[String], ready: impl Fn() + Send + 'static) {
    let off = match wavy_script::settings::app_get("ofx", "enabled") {
        wavy_script::V::Str(t) => t.to_string() == "false",
        wavy_script::V::Bool(b) => !b,
        _ => false,
    };
    if off || args.iter().any(|a| a == "--no-ofx") {
        return;
    }
    let in_process = args.iter().any(|a| a == "--ofx-in-process");
    let rescan = args.iter().any(|a| a == "--ofx-rescan");
    let _ = std::thread::Builder::new().name("OpenFX".into()).spawn(move || {
        // In a process of their own, so one that crashes or hangs cannot take
        // the editor with it. Plug-ins turned away for what this host cannot
        // do are remembered and skipped at the next start.
        wavy_ofx::use_worker(!in_process, None);
        let home = wavy_script::places::kept();
        let _ = std::fs::create_dir_all(&home);
        wavy_ofx::remember_refusals(Some(&home.join("ofx-refused.json")), rescan);
        let mut problems = Vec::new();
        let found = wavy_ofx::load_effects(&wavy_ofx::plugin_folders(), &mut problems);
        for p in &problems {
            eprintln!("OpenFX: {p}");
        }
        install(found);
        ready();
    });
}

/// The plug-ins found, named as the project keeps them, handed to the
/// renderers: a name a built-in effect or a pack has, or another plug-in,
/// takes its group after it (and the plug-in is left out if that is taken
/// too).
fn install(found: Vec<EffectEntry>) -> Arc<Plugins> {
    let mut taken: HashSet<String> = crate::effects::own_effect_names().into_iter().collect();
    let mut entries = Vec::new();
    for mut e in found {
        if e.name.is_empty() {
            continue;
        }
        if taken.contains(&e.name) {
            if !e.group.is_empty() {
                e.name = format!("{} ({})", e.name, e.group);
            }
            if taken.contains(&e.name) {
                continue;
            }
        }
        taken.insert(e.name.clone());
        entries.push(e);
    }
    let by_name = entries.iter().enumerate().map(|(i, e)| (e.name.clone(), i)).collect();
    let plugins = Arc::new(Plugins { entries, by_name, problem: Mutex::new((String::new(), None)), reaches: Mutex::new(HashMap::new()) });
    if LOADED.set(plugins.clone()).is_ok() {
        wavy_render::host::set_host_effects(Some(plugins.clone()));
    }
    plugins
}

/// layerPluginValues: the effect's controls packed as render takes them --
/// a curve's value where the control is animated (`curve` reads curve
/// `index` of the layer), else what is kept, else what it starts at;
/// within its range, whole for switches and choices. A colour is kept by name,
/// a keyed one's channels in four curves (settings.rs).
fn values_with(l: &Layer, e: &EffectEntry, name: &str, curve: &dyn Fn(usize) -> f64) -> Vec<f32> {
    let kept = l.surface_effects.get(name).and_then(Json::as_object);
    let mut out = Vec::with_capacity(e.value_count());
    for c in e.controls.iter().filter(|c| c.has_values()) {
        if c.kind == ControlKind::Colour {
            if let Some(curves) = settings::colour_curves(l, name, &c.id) {
                out.extend(curves.map(|index| {
                    let v = curve(index);
                    if v.is_finite() { v.clamp(0.0, 1.0) as f32 } else { 0.0 }
                }));
                continue;
            }
            let stored = kept.and_then(|o| o.get(&c.id)).map(|v| Color::from_str(&v.to_text().to_str())).filter(|c| c.valid);
            match stored {
                Some(colour) => out.extend(colour.rgba_f()),
                None => out.extend(c.colour.iter().map(|&v| v.clamp(0.0, 1.0) as f32)),
            }
            continue;
        }
        let fix = |v: f64| {
            let v = if v.is_finite() { v } else { c.initial };
            let v = if c.minimum <= c.maximum { v.clamp(c.minimum, c.maximum) } else { v };
            if matches!(c.kind, ControlKind::Choice | ControlKind::Toggle) {
                v.round()
            } else {
                v
            }
        };
        if let Some(index) = l.find_extra(&curve_id(name, &c.id)) {
            out.push(fix(curve(index)) as f32);
            continue;
        }
        let v = match kept.and_then(|o| o.get(&c.id)) {
            Some(Json::Bool(b)) => f64::from(u8::from(*b)),
            Some(v) => v.to_double(c.initial),
            None => c.initial,
        };
        out.push(fix(v) as f32);
    }
    out
}

/// The controls at layer frame `t`, curves read by their keys alone.
fn values_at(l: &Layer, e: &EffectEntry, name: &str, t: f64) -> Vec<f32> {
    values_with(l, e, name, &|index| l.at(index).map_or(0.0, |p| p.keyed_at(t)))
}

/// layerPluginTexts: the text controls, and what the plug-in keeps without
/// a control, as kept with the layer or as they start.
fn texts(l: &Layer, e: &EffectEntry, name: &str) -> BTreeMap<String, String> {
    let kept = l.surface_effects.get(name).and_then(Json::as_object);
    let stored = |id: &str| match kept.and_then(|o| o.get(id)) {
        Some(Json::String(s)) => Some(s.to_string()),
        _ => None,
    };
    let mut texts = BTreeMap::new();
    for c in e.controls.iter().filter(|c| c.kind == ControlKind::Text && c.text_mode != TextMode::Label) {
        texts.insert(c.id.clone(), stored(&c.id).unwrap_or_else(|| c.text.clone()));
    }
    for (key, initial) in &e.hidden {
        texts.insert(key.clone(), stored(key).unwrap_or_else(|| initial.clone()));
    }
    texts
}

/// layerPluginKeys: for each control holding values, the frames of its keys.
fn keys(l: &Layer, e: &EffectEntry, name: &str) -> Vec<Vec<f64>> {
    e.controls
        .iter()
        .filter(|c| c.has_values())
        .map(|c| {
            let frames_of = |i: usize| l.at(i).map_or_else(Vec::new, |p| p.keys.keys().iter().map(|k| k.frame).collect::<Vec<f64>>());
            if c.kind == ControlKind::Colour {
                let mut all: Vec<f64> = settings::colour_curves(l, name, &c.id).into_iter().flatten().flat_map(frames_of).collect();
                all.sort_by(f64::total_cmp);
                all.dedup();
                return all;
            }
            l.find_extra(&curve_id(name, &c.id)).map_or_else(Vec::new, frames_of)
        })
        .collect()
}

/// A premultiplied picture as the plug-ins are handed one.
fn picture_of(p: tiny_skia::Pixmap) -> Picture {
    Picture { width: p.width() as usize, height: p.height() as usize, pixels: Pixels::Byte(p.take()) }
}

/// The layers the effect's inputs are set to, as the render draws them for
/// it -- where each is in the Main seen from this layer, or its own picture
/// stretched over this one's ("placed" 1) -- by the input's id; an input
/// set to none, or to a layer there is not, left out (not connected).
fn input_pictures(l: &Layer, e: &EffectEntry, name: &str, more: &HostRender) -> Vec<(String, Picture)> {
    let (Some(other), Some(kept)) = (more.other_layer, l.surface_effects.get(name).and_then(Json::as_object)) else { return Vec::new() };
    let mut pictures = Vec::new();
    for c in e.controls.iter().filter(|c| c.kind == ControlKind::Input) {
        let id = kept.text(&c.id).to_string();
        if id.is_empty() {
            continue;
        }
        let stretched = kept.get(&format!("{}/placed", c.id)).is_some_and(|v| v.to_double(0.0).round() as i64 == 1);
        if let Some(p) = other(&id, stretched) {
            pictures.push((c.id.clone(), picture_of(p)));
        }
    }
    pictures
}

/// A box in pixels, as QRectF::toAlignedRect makes it, cut to the picture.
fn pixel_box(r: Rect, width: u32, height: u32) -> wavy_ofx::Rect {
    let (x0, y0) = (r.x.floor() as i32, r.y.floor() as i32);
    let (x1, y1) = (r.right().ceil() as i32, r.bottom().ceil() as i32);
    wavy_ofx::Rect { x: x0, y: y0, width: x1 - x0, height: y1 - y0 }.intersected(&wavy_ofx::Rect { x: 0, y: 0, width: width as i32, height: height as i32 })
}

/// A point an OpenFX effect on a layer works with (Control::point), as a
/// handle on the preview (OfxPointHandle): the effect, the two controls it
/// sets, its name, whether its values are fractions of the layer's box,
/// what they are now -- the plug-in's way round, from the box's lower
/// left, y up -- and where that is in the Main. (A pack effect's point is one
/// setting, `x_id`, in percent of the box from its upper left: packpoints.rs.)
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PointHandle {
    pub effect: String,
    pub x_id: String,
    pub y_id: String,
    pub label: String,
    pub normalised: bool,
    pub value: (f64, f64),
    pub at: (f64, f64),
}

/// The points an effect's controls make -- a Number for each of a point's
/// two axes -- with their values among `values` (as values_with packs
/// them), by the points' names.
fn points_of(name: &str, e: &EffectEntry, values: &[f32]) -> Vec<PointHandle> {
    let mut found: BTreeMap<&str, PointHandle> = BTreeMap::new();
    let mut at = 0;
    for c in e.controls.iter().filter(|c| c.has_values()) {
        if !c.point.is_empty() && (c.axis == 0 || c.axis == 1) && at < values.len() {
            let h = found.entry(c.point.as_str()).or_default();
            h.effect = name.to_string();
            // "Centre X": the point's name without its axis.
            h.label = c.label.rsplit_once(' ').map_or(String::new(), |(point, _)| point.to_string());
            h.normalised = c.normalised;
            let v = f64::from(values[at]);
            if c.axis == 0 {
                h.x_id = c.id.clone();
                h.value.0 = v;
            } else {
                h.y_id = c.id.clone();
                h.value.1 = v;
            }
        }
        at += c.value_count();
    }
    found.into_values().filter(|h| !h.x_id.is_empty() && !h.y_id.is_empty()).collect()
}

/// hostEffectPointToComposition: a point as the plug-in has it -- from the
/// lower left of the layer's effect box `b`, y up; a fraction of the box
/// when `normalised` -- where it is in the Main, `world` the layer's place.
fn point_in_main(value: (f64, f64), normalised: bool, b: Rect, world: &Transform) -> (f64, f64) {
    let (x, y) = if normalised { (value.0 * b.w, value.1 * b.h) } else { value };
    world.map(b.x + x, b.bottom() - y)
}

/// compositionToHostEffectPoint: a point of the Main as the plug-in has its
/// points (point_in_main undone). None where the layer cannot be undone.
fn main_to_point(at: (f64, f64), normalised: bool, b: Rect, world: &Transform) -> Option<(f64, f64)> {
    let back = world.inverted()?;
    let (lx, ly) = back.map(at.0, at.1);
    let (x, y) = (lx - b.x, b.bottom() - ly);
    let point = if normalised { (x / b.w.max(1e-9), y / b.h.max(1e-9)) } else { (x, y) };
    (point.0.is_finite() && point.1.is_finite()).then_some(point)
}

/// What the handles of Point and 3D Point Controls are of.
const CONTROLS: &str = "Expression Controls";

/// ofxPointHandles: the points layer `li`'s OpenFX effects (on and
/// showing, in its own order) work with, then its Point and 3D Point
/// Controls, and where they are now; none while the playhead is off the
/// layer.
pub fn point_handles(s: &mut State, li: usize) -> Vec<PointHandle> {
    let Some(l) = s.scene.layers.get(li).cloned() else { return Vec::new() };
    let t = s.scene.frame - l.start;
    if t < 0.0 || t >= l.duration {
        return Vec::new();
    }
    let mut handles = plugin_handles(s, li, &l, t);
    handles.extend(crate::packpoints::handles(s, li, &l, t));
    handles.extend(control_handles(&l, t));
    handles.extend(gradient_handles(s, li, &l, t));
    handles
}

/// A shape's Gradient Fill and Stroke: their Start and End Points, where
/// they stand in the Main, dragged as an effect's point is. Not one an
/// expression works out: that would not move.
fn gradient_handles(s: &State, li: usize, l: &Layer, t: f64) -> Vec<PointHandle> {
    use wavy_render::shapegradient as sg;
    let mut out = Vec::new();
    let place = wavy_render::to_main(&s.scene, li, s.scene.frame);
    for stroke in [false, true] {
        let on = sg::gradient_of(l, stroke).is_some() && if stroke { l.stroke_width > 0.0 } else { l.shape_fill };
        if !on {
            continue;
        }
        for end in [false, true] {
            let [x_id, y_id] = [0, 1].map(|axis| sg::point_curve(stroke, end, axis));
            let (Some(x), Some(y)) = (l.find_extra(&x_id).and_then(|i| l.at(i)), l.find_extra(&y_id).and_then(|i| l.at(i))) else { continue };
            if [x, y].iter().any(|p| p.has_expression()) {
                continue;
            }
            let value = (x.keyed_at(t), y.keyed_at(t));
            let label = format!("{} {}", if stroke { "Stroke" } else { "Fill" }, if end { "End" } else { "Start" });
            out.push(PointHandle { effect: sg::curves_of(stroke).into(), x_id: x_id.to_str().into_owned(), y_id: y_id.to_str().into_owned(), label, value, at: place.map(value.0, value.1), ..PointHandle::default() });
        }
    }
    out
}

/// The layer's Point and 3D Point Controls: their X and Y, where they are in
/// the Main (as the pick button sets them), dragged as an effect's point is.
/// Not one an expression works out: that would not move.
fn control_handles(l: &Layer, t: f64) -> Vec<PointHandle> {
    edit::expression_controls(l)
        .into_iter()
        .filter(|c| matches!(c.kind.as_bytes(), b"point" | b"point3d"))
        .filter_map(|c| {
            let [x_id, y_id] = ["X", "Y"].map(|part| edit::expression_control_curve(&c.uid, part));
            let x = l.find_extra(&x_id).and_then(|i| l.at(i))?;
            let y = l.find_extra(&y_id).and_then(|i| l.at(i))?;
            if [x, y].iter().any(|p| p.expression_on && !p.expression.is_empty()) {
                return None;
            }
            let at = (x.keyed_at(t), y.keyed_at(t));
            Some(PointHandle { effect: CONTROLS.into(), x_id: x_id.to_str().into_owned(), y_id: y_id.to_str().into_owned(), label: c.name.to_string(), at, value: at, ..PointHandle::default() })
        })
        .collect()
}

/// The points of the layer's OpenFX effects.
fn plugin_handles(s: &mut State, li: usize, l: &Layer, t: f64) -> Vec<PointHandle> {
    let Some(p) = plugins() else { return Vec::new() };
    let frame = s.scene.frame;
    let mut handles = Vec::new();
    let frames = Frames::new(&s.scene);
    for name in wavy_render::effects::effect_order(l) {
        if !l.applied_effects.bool_or(&name, false) || l.hidden_effects.bool_or(&name, false) {
            continue;
        }
        let Some(e) = p.entry(&name) else { continue };
        let values = values_with(l, e, &name, &|index| frames.value(li, index as i32, t));
        handles.extend(points_of(&name, e, &values));
    }
    if handles.is_empty() {
        return handles;
    }
    let world = frames.world_transform(li, frame);
    s.renderer_ready();
    let Some(r) = s.renderer.as_mut() else { return Vec::new() };
    let b = r.effect_box(&s.scene, li, frame);
    for h in &mut handles {
        h.at = point_in_main(h.value, h.normalised, b, &world);
    }
    handles
}

/// moveOfxPoint: handle `h` of layer `li` put at `at` in the Main -- each
/// of its two controls held to its range, keyed at the playhead where it
/// is animated, else kept. A Point Control's X and Y take the point as it
/// is; a 3D Point's depth stays.
pub fn move_point(s: &mut State, li: usize, h: &PointHandle, at: (f64, f64)) {
    if li >= s.scene.layers.len() {
        return;
    }
    if crate::packpoints::is_one(h) {
        crate::packpoints::move_point(s, li, h, at);
        return;
    }
    let frame = s.scene.frame;
    // A gradient's point: the Main's place taken into the layer's own space.
    if h.effect == wavy_render::shapegradient::curves_of(false) || h.effect == wavy_render::shapegradient::curves_of(true) {
        let Some(back) = wavy_render::to_main(&s.scene, li, frame).inverted() else { return };
        let local = back.map(at.0, at.1);
        let t = frame - s.scene.layers[li].start;
        let l = Arc::make_mut(&mut s.scene.layers[li]);
        for (id, v) in [(&h.x_id, local.0), (&h.y_id, local.1)] {
            let Some(curve) = l.find_extra(&Wtf8::from(id.as_str())) else { continue };
            let Some(p) = l.at_mut(curve) else { continue };
            if p.keys.keys().is_empty() {
                p.base = v;
            } else {
                p.keys.edit(|list| wavy_core::keys::set(list, t, v));
            }
        }
        s.mark();
        return;
    }
    if h.effect == CONTROLS {
        let t = frame - s.scene.layers[li].start;
        let l = Arc::make_mut(&mut s.scene.layers[li]);
        for (id, v) in [(&h.x_id, at.0), (&h.y_id, at.1)] {
            let Some(curve) = l.find_extra(&Wtf8::from(id.as_str())) else { continue };
            let Some(p) = l.at_mut(curve) else { continue };
            if p.keys.keys().is_empty() {
                p.base = v;
            } else {
                p.keys.edit(|list| wavy_core::keys::set(list, t, v));
            }
        }
        s.mark();
        return;
    }
    let Some(p) = plugins() else { return };
    let Some(e) = p.entry(&h.effect) else { return };
    let world = Frames::new(&s.scene).world_transform(li, frame);
    s.renderer_ready();
    let Some(r) = s.renderer.as_mut() else { return };
    let b = r.effect_box(&s.scene, li, frame);
    let Some(point) = main_to_point(at, h.normalised, b, &world) else { return };
    let t = frame - s.scene.layers[li].start;
    let l = Arc::make_mut(&mut s.scene.layers[li]);
    let mut kept = l.surface_effects.get(&h.effect).and_then(Json::as_object).cloned().unwrap_or_else(Object::new);
    for (id, v) in [(&h.x_id, point.0), (&h.y_id, point.1)] {
        let Some(c) = e.controls.iter().find(|c| c.id == *id) else { continue };
        let held = if c.minimum <= c.maximum { v.clamp(c.minimum, c.maximum) } else { v };
        match l.find_extra(&curve_id(&h.effect, id)).and_then(|i| l.at_mut(i)) {
            Some(curve) => curve.keys.edit(|list| wavy_core::keys::set(list, t, held)),
            None => kept.insert(id, Json::Double(held)),
        }
    }
    l.surface_effects.insert(&h.effect, Json::Object(kept));
    s.mark();
}

/// The chosen layer's OpenFX points as handles to drag (with the Select
/// tool in hand, nothing being typed): a ring and a cross each, and its
/// name; the one held brighter.
pub fn draw_points(painter: &egui::Painter, s: &mut State, held: Option<&PointHandle>, to_screen: &dyn Fn(f64, f64) -> egui::Pos2) {
    let Some(li) = s.chosen.filter(|&i| i < s.scene.layers.len() && s.scene.layers[i].group_id == s.group) else { return };
    let handles = point_handles(s, li);
    crate::packpoints::draw_lines(painter, &handles, to_screen);
    // A gradient's Start and End joined by a line, as After Effects draws them.
    for (k, start) in handles.iter().enumerate() {
        if !start.label.ends_with(" Start") || !start.effect.starts_with("Gradient ") {
            continue;
        }
        if let Some(end) = handles[k + 1..].iter().find(|h| h.effect == start.effect && h.label.ends_with(" End")) {
            let (a, b) = (to_screen(start.at.0, start.at.1), to_screen(end.at.0, end.at.1));
            painter.line_segment([a, b], egui::Stroke::new(3.0, egui::Color32::from_black_alpha(120)));
            painter.line_segment([a, b], egui::Stroke::new(1.2, egui::Color32::from_rgb(0xFF, 0x9A, 0x4A)));
        }
    }
    // A grid's points are not all named at once: the one pointed at is.
    let (many, pointer) = (handles.len() > 8, painter.ctx().pointer_hover_pos());
    for h in handles {
        let c = to_screen(h.at.0, h.at.1);
        let holding = held.is_some_and(|d| d.effect == h.effect && d.x_id == h.x_id);
        let colour = if holding { egui::Color32::from_rgb(0xFF, 0xD2, 0x4A) } else { egui::Color32::from_rgb(0xFF, 0x9A, 0x4A) };
        painter.circle_stroke(c, 6.0, egui::Stroke::new(3.0, egui::Color32::from_black_alpha(140)));
        let pen = egui::Stroke::new(1.6, colour);
        painter.circle_stroke(c, 6.0, pen);
        for (from, to) in [((-10.0, 0.0), (-3.0, 0.0)), ((3.0, 0.0), (10.0, 0.0)), ((0.0, -10.0), (0.0, -3.0)), ((0.0, 3.0), (0.0, 10.0))] {
            painter.line_segment([c + egui::vec2(from.0, from.1), c + egui::vec2(to.0, to.1)], pen);
        }
        if many && !holding && !pointer.is_some_and(|p| p.distance(c) <= 9.0) {
            continue;
        }
        let name = if h.label.is_empty() { h.effect.as_str() } else { h.label.as_str() };
        painter.text(c + egui::vec2(9.0, -8.0), egui::Align2::LEFT_BOTTOM, name, egui::FontId::proportional(11.0), colour);
    }
}

/// The chosen layer's OpenFX point whose handle is within nine pixels of
/// `pointer` on the screen, the first of them.
pub fn point_under(s: &mut State, pointer: egui::Pos2, to_screen: &dyn Fn(f64, f64) -> egui::Pos2) -> Option<(usize, PointHandle)> {
    let li = s.chosen.filter(|&i| i < s.scene.layers.len() && s.scene.layers[i].group_id == s.group)?;
    point_handles(s, li).into_iter().find(|h| to_screen(h.at.0, h.at.1).distance(pointer) <= 9.0).map(|h| (li, h))
}

impl wavy_render::host::HostEffects for Plugins {
    fn has(&self, name: &str) -> bool {
        self.entry(name).is_some()
    }

    fn reach(&self, l: &Layer, frames: &Frames, li: usize, t: f64, fps: i32, name: &str, content: (f64, f64)) -> f64 {
        let Some(e) = self.entry(name) else { return 0.0 };
        if e.kind == EffectKind::Generator {
            return 0.0;
        }
        let values = values_with(l, e, name, &|index| frames.value(li, index as i32, t));
        // Asked of the plug-in once for the settings and size it is asked at.
        let key = format!("{}|{name}|{values:?}|{}|{}", l.id, (content.0 * 4.0).round(), (content.1 * 4.0).round());
        if let Some(&known) = lock(&self.reaches).get(&key) {
            return known;
        }
        let reach = wavy_ofx::region_reach(e, &instance(l, name), content, t, f64::from(fps.max(1)), &values);
        let mut known = lock(&self.reaches);
        if known.len() > 4096 {
            known.clear();
        }
        known.insert(key, reach);
        reach
    }

    fn apply(&self, l: &Layer, frames: &Frames, li: usize, t: f64, fps: i32, name: &str, pixels: &mut [u8], width: u32, height: u32, content: Rect, scale: f64, more: &HostRender) {
        let Some(e) = self.entry(name) else { return };
        if width == 0 || height == 0 || pixels.len() != width as usize * height as usize * 4 {
            return;
        }
        let values = values_with(l, e, name, &|index| frames.value(li, index as i32, t));
        // The controls as they are animated, for a plug-in that reads them
        // at other times (a speed summed from the start, a trail); and the
        // layer's picture then, through the effects before this one.
        let other_values = |when: &[f64]| when.iter().map(|&at| values_at(l, e, name, at)).collect::<Vec<_>>();
        let other_frame = |at: f64| more.other_frame.and_then(|f| f(at)).map(picture_of);
        let times = OtherTimes {
            at: more.other_frame.map(|_| &other_frame as &(dyn Fn(f64) -> Option<Picture> + Sync)),
            values: Some(&other_values),
            keys: keys(l, e, name),
            first: 0.0,
            last: (l.duration.ceil() - 1.0).max(0.0),
        };
        // The other layers it takes, drawn into this picture.
        let inputs = input_pictures(l, e, name, more);
        let options = RenderOptions {
            times: Some(&times),
            draft: false,
            content: Some(pixel_box(content, width, height)),
            texts: texts(l, e, name),
            inputs: inputs.iter().map(|(id, p)| (id.clone(), p)).collect(),
        };
        let mut picture = Picture { width: width as usize, height: height as usize, pixels: Pixels::Byte(pixels.to_vec()) };
        let fps = f64::from(fps.max(1));
        match wavy_ofx::render(e, &instance(l, name), &mut picture, t, fps, &values, if scale > 0.0 { scale } else { 1.0 }, &options) {
            Ok(()) => {
                if let Pixels::Byte(drawn) = &picture.pixels {
                    if drawn.len() == pixels.len() {
                        pixels.copy_from_slice(drawn);
                    }
                }
            }
            Err(problem) => self.report(problem),
        }
        // What it said in passing -- a warning, a note -- shown once.
        for notice in wavy_ofx::take_notices() {
            self.report(notice);
        }
    }

    fn identity(&self, l: &Layer, name: &str) -> Option<u64> {
        use std::hash::{Hash, Hasher};
        let e = self.entry(name)?;
        // What it reads besides its own picture is not in its settings: the
        // layer at other moments, other layers as inputs.
        if self.reads_other_moments(l, name) || takes_layers(l, e, name) {
            return None;
        }
        let mut h = std::collections::hash_map::DefaultHasher::new();
        (e.identifier.as_str(), e.binary.as_str()).hash(&mut h);
        Some(h.finish())
    }

    /// The plug-in, whatever it reads besides its picture: the layer at other
    /// moments and the other layers all come through `HostRender`, which the
    /// renderer follows -- so an echo, a retimer or a matte is kept too, until
    /// a picture it was shown changes. How long the layer lasts, it is told.
    fn named(&self, l: &Layer, name: &str) -> Option<u64> {
        use std::hash::{Hash, Hasher};
        let e = self.entry(name)?;
        let mut h = std::collections::hash_map::DefaultHasher::new();
        (e.identifier.as_str(), e.binary.as_str(), l.duration.to_bits()).hash(&mut h);
        Some(h.finish())
    }

    fn moves_alone(&self, _l: &Layer, name: &str) -> bool {
        self.entry(name).is_none_or(wavy_ofx::varies_with_time)
    }

    fn reads_other_moments(&self, _l: &Layer, name: &str) -> bool {
        self.entry(name).is_none_or(|e| e.other_frames || e.kind == EffectKind::Retimer)
    }
}

/// Whether any of an effect's inputs is set to another layer.
fn takes_layers(l: &Layer, e: &EffectEntry, name: &str) -> bool {
    let Some(kept) = l.surface_effects.get(name).and_then(Json::as_object) else { return false };
    e.controls.iter().filter(|c| c.kind == ControlKind::Input).any(|c| !kept.text(&c.id).to_string().is_empty())
}

/// Every frame: what went wrong shown in the status line, a button being
/// answered, and the copies of effects no layer keeps any more let go of.
pub fn frame(ctx: &egui::Context, s: &mut State) {
    let Some(p) = plugins() else { return };
    // Just loaded: the picture drawn again with them, and said.
    if !s.ofx_ready {
        s.ofx_ready = true;
        s.changes += 1;
        let n = p.entries().len();
        if n > 0 {
            s.status = format!("{n} OpenFX effect{} loaded.", if n == 1 { "" } else { "s" });
        }
    }
    if let Some(problem) = p.take_problem() {
        s.status = format!("OpenFX: {problem}");
    }
    pressing(ctx, s, &p);
    // ofxDropInstances: after a change, at most once a second.
    if s.changes != s.ofx_seen.0 && s.ofx_seen.1.elapsed() > Duration::from_secs(1) {
        s.ofx_seen = (s.changes, Instant::now());
        let live: HashSet<String> = s
            .scene
            .layers
            .iter()
            .flat_map(|l| {
                l.applied_effects.members().iter().filter(|m| m.value.to_bool(false)).map(|m| instance(l, &m.key.to_str())).collect::<Vec<_>>()
            })
            .collect();
        wavy_ofx::drop_instances(|k| live.contains(k));
    }
}

/// The effect's settings as the plug-in arranged them: its groups folding
/// what they hold, its text and buttons among the controls holding values,
/// the layers it takes; above them what it keeps saying of this copy.
pub fn settings(ui: &mut egui::Ui, s: &mut State, li: usize, name: &str, e: &EffectEntry) {
    let said = wavy_ofx::effect_message(e, &instance(&s.scene.layers[li], name));
    if let Some((kind, words)) = said.split_once(": ") {
        let colour = match kind {
            "error" => egui::Color32::from_rgb(0xef, 0x7a, 0x7a),
            "warning" => egui::Color32::from_rgb(0xf0, 0xb4, 0x5a),
            _ => egui::Color32::from_rgb(0x9a, 0xa3, 0xad),
        };
        rows::note_at(ui, 0, words, colour);
    } else {
        // The message's line stays, empty, as the Qt panel keeps it.
        rows::wide(ui, 0, 0.0);
    }
    if e.card == 2 {
        rows::note(ui, "This effect draws only on the graphics card, which this host does not offer.");
    }
    if e.controls.is_empty() {
        rows::note(ui, "This effect has no settings.");
        return;
    }
    let mut at = 0;
    // A layer input's two boxes narrow every name of the effect alike.
    let reserve = if e.controls.iter().any(|c| c.kind == ControlKind::Input) { 270.0 } else { 0.0 };
    while at < e.controls.len() {
        at = rows::reserving(ui, reserve, |ui| controls(ui, s, li, name, e, at, 0));
    }
}

/// The controls from `from` to the end of the group they are in (its
/// GroupEnd taken too), `depth` groups in: where the next ones start.
fn controls(ui: &mut egui::Ui, s: &mut State, li: usize, name: &str, e: &EffectEntry, from: usize, depth: usize) -> usize {
    let mut at = from;
    while at < e.controls.len() {
        let c = &e.controls[at];
        at += 1;
        match c.kind {
            ControlKind::GroupEnd => return at,
            ControlKind::GroupBegin => {
                if crate::effects::fold(ui, depth, &c.label, c.open, "", (name, at - 1)) {
                    controls(ui, s, li, name, e, at, depth + 1);
                }
                // Folded, the group's controls are passed over all the same.
                at = group_end(e, at);
            }
            ControlKind::Number if !c.point.is_empty() => match point_group(&e.controls, at - 1) {
                // A point's other axis is on its first one's line.
                None => {}
                Some(axes) if axes.len() > 1 => point_control(ui, s, li, name, &axes, depth),
                Some(_) => control(ui, s, li, name, e, c, depth),
            },
            _ => control(ui, s, li, name, e, c, depth),
        }
    }
    at
}

/// Where the group whose controls start at `from` ends (after its GroupEnd).
fn group_end(e: &EffectEntry, from: usize) -> usize {
    let mut depth = 1;
    for (i, c) in e.controls.iter().enumerate().skip(from) {
        match c.kind {
            ControlKind::GroupBegin => depth += 1,
            ControlKind::GroupEnd => {
                depth -= 1;
                if depth == 0 {
                    return i + 1;
                }
            }
            _ => {}
        }
    }
    e.controls.len()
}

/// The Numbers of the OpenFX point `controls[at]` makes, by axis; `None` where
/// an earlier one has them on its line.
fn point_group(controls: &[Control], at: usize) -> Option<Vec<&Control>> {
    let point = &controls[at].point;
    let same = |c: &Control| c.kind == ControlKind::Number && c.point == *point;
    if controls[..at].iter().any(|c| same(c)) {
        return None;
    }
    let mut axes: Vec<&Control> = controls[at..].iter().filter(|c| same(c)).collect();
    axes.sort_by_key(|c| c.axis);
    Some(axes)
}

/// An OpenFX point on one line, its values as the Timeline writes a position;
/// the keyframe icon keys every axis together.
fn point_control(ui: &mut egui::Ui, s: &mut State, li: usize, name: &str, axes: &[&Control], depth: usize) {
    let first = axes[0];
    // "Centre X": the point's name without its axis.
    let label = first.label.rsplit_once(' ').map_or(first.label.as_str(), |(point, _)| point);
    let curves: Vec<Wtf8> = axes.iter().map(|c| curve_id(name, &c.id)).collect();
    let tip = format!("Animate {label}. With this on, moving the control sets a keyframe at the playhead and the parameter gets a row in the timeline.");
    let key = keying::of_curves(&s.scene.layers[li], &curves, &tip);
    let (at, press) = rows::line_reserve(ui, depth, label, "", Some(key), 130.0);
    let mut values: Vec<f64> = axes.iter().map(|c| shown_setting(s, li, name, &c.id, c.initial)).collect();
    let shown_now: Vec<(Wtf8, f64)> = curves.into_iter().zip(values.iter().copied()).collect();
    keying::press(s, li, press, label, &shown_now, |l, v| {
        for (c, &v) in axes.iter().zip(v) {
            settings::keep(l, name, &c.id, Json::Double(v));
        }
    });
    let was = values.clone();
    let specs: Vec<Num> = axes.iter().map(|c| number_of(c)).collect();
    let done = rows::value(ui, at, (name, &first.id), |ui| params::transform::values(ui, (name, &first.id), &mut values, &specs, None, 0.0));
    params::apply(s, done.edit, |s| {
        let k = done.which;
        key_from(s, li, name, &axes[k].id, was[k], values[k]);
        set_setting(s, li, name, &axes[k].id, Json::Double(values[k]));
    });
}

/// What the control `id` of the OpenFX effect `name` is called.
pub(crate) fn setting_label(name: &str, id: &str) -> Option<String> {
    entry(name)?.controls.iter().find(|c| c.id == id).map(|c| c.label.clone())
}

/// How a Number control of the OpenFX effect `name` is dragged and written.
pub(crate) fn number_spec(name: &str, id: &str) -> Option<Num<'static>> {
    entry(name)?.controls.iter().find(|c| c.id == id && c.kind == ControlKind::Number).map(number_of)
}

/// Is the control `id` of the OpenFX effect `name` an angle that turns?
pub(crate) fn turning(name: &str, id: &str) -> bool {
    entry(name).is_some_and(|e| e.controls.iter().any(|c| c.id == id && matches!(c.kind, ControlKind::Number) && number_of(c).angle))
}

/// A Number control's range, step and places; an angle where its name says so
/// and it has a whole turn of room.
fn number_of(c: &Control) -> Num<'static> {
    let step = if c.step > 0.0 { c.step } else { 0.1 };
    let (low, high) = if c.minimum <= c.maximum { (c.minimum, c.maximum) } else { (-1e9, 1e9) };
    let mut spec = Num::new(low, high).step(step).decimals(if c.step >= 1.0 { 0 } else { 3 });
    // A point in pixels is written as the Timeline writes a position.
    if !c.point.is_empty() && !c.normalised {
        spec = spec.shown(1);
    }
    let (words, key) = (c.label.to_lowercase(), c.id.to_lowercase());
    let named = ["angle", "rotation", "direction"].iter().any(|w| words.contains(w)) || ["angle", "rotation"].iter().any(|w| key.contains(w));
    if named && high - low >= 360.0 {
        spec = spec.angle();
    }
    spec
}

/// A text control's text as kept, or as it starts.
fn kept_text(l: &Layer, name: &str, c: &Control) -> String {
    match l.surface_effects.get(name).and_then(Json::as_object).and_then(|o| o.get(&c.id)) {
        Some(Json::String(t)) => t.to_string(),
        _ => c.text.clone(),
    }
}

fn control(ui: &mut egui::Ui, s: &mut State, li: usize, name: &str, e: &EffectEntry, c: &Control, depth: usize) {
    let id = c.id.as_str();
    let tip = format!("Animate {}. With this on, moving the control sets a keyframe at the playhead and the parameter gets a row in the timeline.", c.label);
    let key = keying::of_curves(&s.scene.layers[li], &[curve_id(name, id)], &tip);
    match c.kind {
        ControlKind::Toggle => {
            let value = shown_setting(s, li, name, id, c.initial);
            let (at, press) = rows::line(ui, depth, &c.label, "", Some(key));
            press_setting(s, li, (name, id, &c.label), press, value, false);
            let mut on = value >= 0.5;
            let edit = rows::value(ui, at, (name, id), |ui| params::check(ui, &mut on, ""));
            params::apply(s, edit, |s| {
                key_from(s, li, name, id, f64::from(u8::from(!on)), f64::from(u8::from(on)));
                let animated = s.scene.layers[li].find_extra(&curve_id(name, id)).is_some();
                set_setting(s, li, name, id, if animated { Json::Integer(i64::from(on)) } else { Json::Bool(on) });
            });
        }
        ControlKind::Choice => {
            let value = shown_setting(s, li, name, id, c.initial);
            let (at, press) = rows::line(ui, depth, &c.label, "", Some(key));
            press_setting(s, li, (name, id, &c.label), press, value, false);
            let was = (value.round() as i64).clamp(0, c.choices.len().max(1) as i64 - 1) as usize;
            let mut picked = was;
            let edit = rows::choice(ui, at, (name, id), &mut picked, &c.choices, "");
            params::apply(s, edit, |s| {
                key_from(s, li, name, id, was as f64, picked as f64);
                set_setting(s, li, name, id, Json::Integer(picked as i64));
            });
        }
        ControlKind::Colour => {
            let row = Row { li, effect: name, id, title: &c.label, help: "", depth, keyable: true };
            row.colour(ui, s, c.colour.map(|v| v.clamp(0.0, 1.0) as f32), colour_name);
        }
        ControlKind::Number => {
            let value = shown_setting(s, li, name, id, c.initial);
            let (at, press) = rows::line(ui, depth, &c.label, "", Some(key));
            press_setting(s, li, (name, id, &c.label), press, value, false);
            let spec = in_ink(number_of(c), s, li, name, id);
            let mut v = value;
            let edit = rows::value(ui, at, (name, id), |ui| params::number(ui, (name, id), &mut v, &spec));
            params::apply(s, edit, |s| {
                key_from(s, li, name, id, value, v);
                set_setting(s, li, name, id, Json::Double(v));
            });
        }
        ControlKind::Button => {
            if crate::effects::wide_button(ui, depth, &c.label, "") {
                press(s, li, name, e, id);
            }
        }
        // Words from the plug-in, to read.
        ControlKind::Text if c.text_mode == TextMode::Label => rows::note_at(ui, depth, &c.text, theme::hex(0x808080)),
        ControlKind::Text => text_control(ui, s, li, name, c, depth),
        ControlKind::Input => input_control(ui, s, li, name, c, depth),
        ControlKind::GroupBegin | ControlKind::GroupEnd => {}
    }
}

/// What is typed is kept as it is finished -- on Enter or on leaving the
/// box -- not on every key, each of which would draw the frame again.
fn text_control(ui: &mut egui::Ui, s: &mut State, li: usize, name: &str, c: &Control, depth: usize) {
    let stored = kept_text(&s.scene.layers[li], name, c);
    let multiline = c.text_mode == TextMode::MultiLine;
    let browse = matches!(c.text_mode, TextMode::FilePath | TextMode::FolderPath);
    let (mut at, _) = rows::line(ui, depth, &c.label, "", None);
    if multiline {
        at = rows::wide(ui, depth, 56.0);
    }
    // 160 wide, as the Qt box, unless the column is narrower.
    let width = (at.width() - if browse { 32.0 } else { 0.0 }).clamp(40.0, 160.0);
    let chosen = rows::value(ui, at, (name, &c.id), |ui| {
        let mut chosen = None;
        let (rect, _) = ui.allocate_exact_size(egui::vec2(width, if multiline { 56.0 } else { 19.0 }), egui::Sense::hover());
        if multiline {
            let field = ui.make_persistent_id(("ofx text", li, name, &c.id));
            let editing = ui.memory(|m| m.has_focus(field));
            let mut buffer = if editing { ui.data(|d| d.get_temp::<String>(field)).unwrap_or_else(|| stored.clone()) } else { stored.clone() };
            ui.painter().rect(rect, 2.0, hex(0x161616), egui::Stroke::new(1.0, hex(0x333333)), egui::StrokeKind::Inside);
            let edit = egui::TextEdit::multiline(&mut buffer).id(field).font(egui::FontId::proportional(11.0)).desired_rows(3).desired_width(width).frame(egui::Frame::NONE.inner_margin(4));
            let r = ui.new_child(egui::UiBuilder::new().max_rect(rect).id_salt(field)).put(rect, edit);
            crate::touch::several_lines(&r);
            if r.has_focus() {
                ui.data_mut(|d| d.insert_temp(field, buffer.clone()));
            }
            if r.lost_focus() && buffer != stored {
                chosen = Some(buffer);
            }
        } else if let Some(typed) = params::field(ui, rect, ("ofx text", li, name, &c.id), &stored, "") {
            chosen = Some(typed).filter(|t| *t != stored);
        }
        if browse {
            let folder = c.text_mode == TextMode::FolderPath;
            if params::buttons::push(ui, "\u{2026}", if folder { "Choose a folder" } else { "Choose a file" }).clicked() {
                let mut dialog = rfd::FileDialog::new().set_title(&c.label);
                let here = std::path::Path::new(&stored);
                if let Some(dir) = if folder { Some(here) } else { here.parent() }.filter(|d| d.is_dir()) {
                    dialog = dialog.set_directory(dir);
                }
                let picked = if folder { dialog.pick_folder() } else { dialog.pick_file() };
                if let Some(p) = picked {
                    chosen = Some(p.to_string_lossy().into_owned());
                }
            }
        }
        chosen
    });
    if let Some(text) = chosen {
        s.history.checkpoint(&s.scene);
        set_setting(s, li, name, &c.id, Json::String(Wtf8::from(text.as_str())));
    }
}

/// Another layer of the same Main (or group) to give the effect -- hidden
/// ones too, as a matte usually is -- and where its picture goes.
fn input_control(ui: &mut egui::Ui, s: &mut State, li: usize, name: &str, c: &Control, depth: usize) {
    let here = &s.scene.layers[li];
    let kept = here.surface_effects.get(name).and_then(Json::as_object);
    let chosen = kept.map(|o| o.text(&c.id).to_string()).unwrap_or_default();
    let placed = kept.and_then(|o| o.get(&format!("{}/placed", c.id))).map_or(0, |v| v.to_double(0.0).round().clamp(0.0, 1.0) as usize);
    let others: Vec<(String, String)> = s
        .scene
        .layers
        .iter()
        .filter(|o| o.id != here.id && o.group_id == here.group_id && !["camera", "light", "audio"].contains(&&*o.kind.to_str()))
        .map(|o| (o.id.to_string(), o.name.to_string()))
        .collect();
    let none = if c.optional { "None" } else { "None (choose a layer)" };
    let what = if c.mask { "The mask to use: its alpha counts.".to_string() } else { format!("A layer to give the effect as {}.", c.label) };
    let help = if c.optional { what } else { format!("{what} The effect needs one.") };
    let names: Vec<&str> = std::iter::once(none).chain(others.iter().map(|(_, n)| n.as_str())).collect();
    let mut picked = others.iter().position(|(id, _)| *id == chosen).map_or(0, |k| k + 1);
    let mut way = placed;
    let (at, _) = rows::line(ui, depth, &c.label, "", None);
    // Qt's boxes stand taller than the line, their words three pixels lower.
    let (pick, place) = rows::value(ui, at.translate(egui::vec2(0.0, 3.0)), (name, &c.id), |ui| {
        let pick = params::choice_tip(ui, (name, &c.id, "input"), &mut picked, &names, &help, &[]);
        let place = params::choice_tip(
            ui,
            (name, &c.id, "placed"),
            &mut way,
            &["As in the Main", "Stretched over this layer"],
            "Where the chosen layer's picture goes: where it is in the Main, seen from this layer, or its own picture stretched over this layer.",
            &[],
        );
        (pick, place)
    });
    let id = picked.checked_sub(1).and_then(|k| others.get(k)).map_or(String::new(), |(id, _)| id.clone());
    params::apply(s, pick, |s| set_setting(s, li, name, &c.id, Json::String(Wtf8::from(id.as_str()))));
    params::apply(s, place, |s| set_setting(s, li, name, &format!("{}/placed", c.id), Json::Integer(way as i64)));
}

/// A button being answered: whose, as things were before, how far the
/// plug-in says it has got, and the answer once it comes.
pub struct Pressing {
    layer: Wtf8,
    name: String,
    entry: EffectEntry,
    time: f64,
    values: Vec<f32>,
    texts: BTreeMap<String, String>,
    progress: Arc<(Mutex<(String, f64)>, AtomicBool)>,
    began: Instant,
    raised: bool,
    answer: Option<std::thread::JoinHandle<(Result<(), String>, Vec<f32>, BTreeMap<String, String>)>>,
}

/// pressOfxButton: the button told on a thread of its own -- it may open a
/// window of the plug-in's (an "Edit Look") and keep it open as long as
/// someone works in it -- and what the plug-in set its controls to in
/// answer kept on the layer.
fn press(s: &mut State, li: usize, name: &str, e: &EffectEntry, button: &str) {
    if s.ofx_press.is_some() {
        s.status = "An OpenFX effect is still answering its button.".into();
        return;
    }
    let l = s.scene.layers[li].clone();
    let time = s.scene.frame - l.start;
    let values = values_with(&l, e, name, &|index| Frames::new(&s.scene).value(li, index as i32, time));
    let texts = texts(&l, e, name);
    let progress = Arc::new((Mutex::new((String::new(), -1.0)), AtomicBool::new(false)));
    let (entry, held, button, heard) = (e.clone(), instance(&l, name), button.to_string(), progress.clone());
    let (mut v, mut t) = (values.clone(), texts.clone());
    let fps = f64::from(s.scene.fps.max(1));
    // Its window belongs to the plug-in host, behind Wavy-Flo: this click is
    // Wavy-Flo's, so the right to come in front is handed on.
    wavy_ofx::let_plugin_windows_forward();
    let answer = std::thread::spawn(move || {
        let told = |label: &str, fraction: f64| {
            *lock(&heard.0) = (label.to_string(), fraction);
            !heard.1.load(Ordering::Relaxed)
        };
        let result = wavy_ofx::press_button(&entry, &held, &button, time, fps, &mut v, &mut t, None, Some(&told));
        (result, v, t)
    });
    s.ofx_press = Some(Pressing { layer: l.id.clone(), name: name.to_string(), entry: e.clone(), time, values, texts, progress, began: Instant::now(), raised: false, answer: Some(answer) });
}

/// While a button is answered: a window saying so after a moment, with how
/// far the plug-in says it has got and a way to stop it; then the answer.
fn pressing(ctx: &egui::Context, s: &mut State, _plugins: &Plugins) {
    let Some(mut p) = s.ofx_press.take() else { return };
    if !p.answer.as_ref().is_some_and(|a| a.is_finished()) {
        ctx.request_repaint_after(Duration::from_millis(50));
        if p.began.elapsed() > Duration::from_millis(300) {
            // The plug-in's window put in front once it shows.
            if !p.raised && p.began.elapsed().as_millis() / 200 % 2 == 0 {
                p.raised = wavy_ofx::raise_plugin_window();
            }
            let (label, fraction) = lock(&p.progress.0).clone();
            egui::Window::new(&p.name).collapsible(false).resizable(false).show_modal(ctx, |ui| {
                ui.label(if label.is_empty() || fraction < 0.0 {
                    format!("{} is answering its button, perhaps in a window of its own.\nFinish there to come back to Wavy-Flo.", p.name)
                } else {
                    label
                });
                if fraction >= 0.0 {
                    ui.add(egui::ProgressBar::new(fraction.clamp(0.0, 1.0) as f32));
                    let stopping = p.progress.1.load(Ordering::Relaxed);
                    if ui.add_enabled(!stopping, egui::Button::new(if stopping { "Stopping..." } else { "Cancel" })).clicked() {
                        p.progress.1.store(true, Ordering::Relaxed);
                    }
                }
            });
        }
        s.ofx_press = Some(p);
        return;
    }
    let Some(Ok((result, values, texts))) = p.answer.take().map(std::thread::JoinHandle::join) else { return };
    if let Err(error) = result {
        s.status = error;
        return;
    }
    // Kept on the layer it was pressed for, if it is still there.
    let Some(li) = s.scene.layers.iter().position(|l| l.id == p.layer) else { return };
    let (name, e, time) = (p.name.clone(), p.entry.clone(), p.time);
    let (before, texts_before) = (p.values, p.texts);
    s.change(|scene| {
        let l = Arc::make_mut(&mut scene.layers[li]);
        let mut kept = l.surface_effects.get(&name).and_then(Json::as_object).cloned().unwrap_or_else(Object::new);
        let mut at = 0;
        for c in e.controls.iter().filter(|c| c.has_values()) {
            let n = c.value_count();
            if at + n > values.len() || at + n > before.len() {
                break;
            }
            if values[at..at + n] != before[at..at + n] {
                if let Some(curves) = Some(c).filter(|c| c.kind == ControlKind::Colour).and_then(|c| settings::colour_curves(l, &name, &c.id)) {
                    for (i, &v) in curves.into_iter().zip(&values[at..at + n]) {
                        if let Some(p) = l.at_mut(i) {
                            p.keys.edit(|list| wavy_core::keys::set(list, time, f64::from(v.clamp(0.0, 1.0))));
                        }
                    }
                } else if c.kind == ControlKind::Colour {
                    let b = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
                    let [r, g, bl, a] = [b(values[at]), b(values[at + 1]), b(values[at + 2]), b(values[at + 3])];
                    kept.insert(&c.id, Json::String(Wtf8::from(format!("#{a:02x}{r:02x}{g:02x}{bl:02x}").as_str())));
                } else {
                    let v = f64::from(values[at]);
                    let v = if c.minimum <= c.maximum { v.clamp(c.minimum, c.maximum) } else { v };
                    // An animated control takes a key at the playhead, as moving it does.
                    match l.find_extra(&curve_id(&name, &c.id)).and_then(|i| l.at_mut(i)) {
                        Some(curve) => curve.keys.edit(|list| wavy_core::keys::set(list, time, v)),
                        None => kept.insert(&c.id, Json::Double(v)),
                    }
                }
            }
            at += n;
        }
        for (key, text) in &texts {
            if texts_before.get(key) != Some(text) {
                kept.insert(key, Json::String(Wtf8::from(text.as_str())));
            }
        }
        l.surface_effects.insert(&name, Json::Object(kept));
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Controls packed as render takes them: curves win, kept values next,
    /// then where they start; colours by name; texts and hidden values.
    #[test]
    fn controls_read_off_the_layer() {
        let mut e = EffectEntry::default();
        e.controls = vec![
            Control { kind: ControlKind::Number, id: "gain".into(), minimum: 0.0, maximum: 4.0, initial: 1.0, ..Control::default() },
            Control { kind: ControlKind::Toggle, id: "on".into(), maximum: 1.0, initial: 0.0, ..Control::default() },
            Control { kind: ControlKind::Colour, id: "tint".into(), colour: [1.0, 0.5, 0.0, 1.0], ..Control::default() },
            Control { kind: ControlKind::Text, id: "caption".into(), text: "Hello".into(), ..Control::default() },
            Control { kind: ControlKind::Choice, id: "mode".into(), maximum: 2.0, initial: 1.0, choices: vec!["a".into(), "b".into(), "c".into()], ..Control::default() },
        ];
        e.hidden.insert("look".into(), "plain".into());
        let mut l = Layer::new();
        assert_eq!(values_at(&l, &e, "Fx", 0.0), vec![1.0, 0.0, 1.0, 0.5, 0.0, 1.0, 1.0]);
        let mut kept = Object::new();
        kept.insert("gain", Json::Double(9.0));
        kept.insert("on", Json::Bool(true));
        kept.insert("tint", Json::String(Wtf8::from("#ff0000ff")));
        kept.insert("caption", Json::String(Wtf8::from("Bye")));
        kept.insert("look", Json::String(Wtf8::from("warm")));
        l.surface_effects.insert("Fx", Json::Object(kept));
        let curve = l.add_extra(&curve_id("Fx", "mode"), 0.0);
        l.at_mut(curve).expect("a curve").keys.edit(|list| {
            wavy_core::keys::set(list, 0.0, 0.0);
            wavy_core::keys::set(list, 10.0, 2.0);
        });
        // 9 held to the range, the switch on, blue from its name, the
        // choice off its curve, whole.
        assert_eq!(values_at(&l, &e, "Fx", 4.0), vec![4.0, 1.0, 0.0, 0.0, 1.0, 1.0, 1.0]);
        assert_eq!(keys(&l, &e, "Fx"), vec![vec![], vec![], vec![], vec![0.0, 10.0]]);
        let t = texts(&l, &e, "Fx");
        assert_eq!((t["caption"].as_str(), t["look"].as_str()), ("Bye", "warm"));
        let r = pixel_box(Rect::new(10.4, 5.5, 20.0, 10.2), 25, 100);
        assert_eq!((r.x, r.y, r.width, r.height), (10, 5, 15, 11));
    }

    /// A point's axes share one line: the first of them takes them all, in axis
    /// order, and the others none.
    #[test]
    fn a_points_axes_share_one_line() {
        let number = |id: &str, point: &str, axis: i32| Control { kind: ControlKind::Number, id: id.into(), point: point.into(), axis, ..Control::default() };
        let controls = [number("centre/y", "centre", 1), number("gain", "", -1), number("centre/x", "centre", 0), number("tip/x", "tip", 0)];
        let ids = |axes: Vec<&Control>| axes.iter().map(|c| c.id.clone()).collect::<Vec<_>>();
        assert_eq!(point_group(&controls, 0).map(ids), Some(vec!["centre/x".to_string(), "centre/y".to_string()]));
        assert!(point_group(&controls, 2).is_none());
        assert_eq!(point_group(&controls, 3).map(ids), Some(vec!["tip/x".to_string()]));
    }

    /// A point's two Numbers made one handle, named without its axis; where
    /// it is in the Main -- from the effect box's lower left, y up, a
    /// fraction of the box when normalised -- and back again, turned too.
    #[test]
    fn points_handled_in_the_main() {
        let mut e = EffectEntry::default();
        let axis = |id: &str, label: &str, k: i32| Control { kind: ControlKind::Number, id: id.into(), label: label.into(), point: "centre".into(), axis: k, normalised: true, minimum: -10.0, maximum: 10.0, ..Control::default() };
        e.controls = vec![
            Control { kind: ControlKind::Colour, id: "tint".into(), colour: [1.0; 4], ..Control::default() },
            axis("centre/y", "Flare Centre Y", 1),
            Control { kind: ControlKind::Number, id: "gain".into(), maximum: 4.0, ..Control::default() },
            axis("centre/x", "Flare Centre X", 0),
        ];
        let points = points_of("Flare", &e, &[1.0, 1.0, 1.0, 1.0, 0.75, 2.0, 0.25]);
        assert_eq!(points.len(), 1);
        let h = &points[0];
        assert_eq!((h.effect.as_str(), h.x_id.as_str(), h.y_id.as_str(), h.label.as_str()), ("Flare", "centre/x", "centre/y", "Flare Centre"));
        assert_eq!(h.value, (0.25, 0.75));
        let near = |a: (f64, f64), b: (f64, f64)| (a.0 - b.0).abs() < 1e-9 && (a.1 - b.1).abs() < 1e-9;
        let b = Rect::new(-100.0, -50.0, 200.0, 100.0);
        // A quarter across and three quarters up: 50 in from the left, 25
        // down from the top.
        let world = Transform::from_translate(320.0, 180.0);
        let at = point_in_main(h.value, true, b, &world);
        assert!(near(at, (270.0, 155.0)), "{at:?}");
        assert!(near(main_to_point(at, true, b, &world).expect("undone"), h.value));
        // In the layer's units.
        let at = point_in_main((150.0, 100.0), false, b, &world);
        assert!(near(at, (370.0, 130.0)), "{at:?}");
        assert!(near(main_to_point(at, false, b, &world).expect("undone"), (150.0, 100.0)));
        // Turned a quarter: the box's left is up.
        let turned = Transform::affine(0.0, 1.0, -1.0, 0.0, 320.0, 180.0);
        let at = point_in_main(h.value, true, b, &turned);
        assert!(near(at, (345.0, 130.0)), "{at:?}");
        assert!(near(main_to_point(at, true, b, &turned).expect("undone"), h.value));
        // Flattened to nothing: no way back.
        assert_eq!(main_to_point(at, true, b, &Transform::from_scale(0.0, 1.0)), None);
        // One axis alone is no point.
        e.controls.pop();
        assert!(points_of("Flare", &e, &[1.0, 1.0, 1.0, 1.0, 0.75, 2.0]).is_empty());
    }

    /// A Point Control's handle where its X and Y put it, dragged: a value
    /// written, or a key at the playhead once it is animated.
    #[test]
    fn point_controls_dragged_in_the_viewer() {
        let mut s = State::for_tests();
        let li = wavy_core::edit::add_layer(&mut s.scene, "rect", &Wtf8::new()).expect("a layer");
        crate::exprcontrols::add(&mut s, li, "point3d");
        let handles = point_handles(&mut s, li);
        assert_eq!((handles.len(), handles[0].label.as_str()), (1, "3D Point Control"));
        move_point(&mut s, li, &handles[0], (180.0, 80.0));
        assert_eq!(point_handles(&mut s, li)[0].at, (180.0, 80.0));
        let x = s.scene.layers[li].find_extra(&Wtf8::from(handles[0].x_id.as_str())).expect("a curve");
        Arc::make_mut(&mut s.scene.layers[li]).at_mut(x).expect("it").keys.edit(|list| wavy_core::keys::set(list, 0.0, 10.0));
        s.scene.frame = 12.0;
        move_point(&mut s, li, &handles[0], (40.0, 90.0));
        assert_eq!(s.scene.layers[li].at(x).expect("it").keys.keys().len(), 2);
        assert_eq!(point_handles(&mut s, li)[0].at, (40.0, 90.0));
    }

    /// A Gradient Fill's Start and End as handles where they stand in the
    /// Main, on a layer moved and turned; dragged, the point kept in the
    /// layer's own space follows, keyed once it is animated.
    #[test]
    fn gradient_points_dragged_in_the_viewer() {
        use wavy_core::project::slot;
        use wavy_render::shapegradient as sg;
        let mut s = State::for_tests();
        let li = wavy_core::edit::add_layer(&mut s.scene, "rect", &Wtf8::new()).expect("a layer");
        {
            let l = Arc::make_mut(&mut s.scene.layers[li]);
            l.p[slot::POSITION_X].base = 300.0;
            l.p[slot::POSITION_Y].base = 200.0;
            l.p[slot::ROTATION].base = 90.0;
        }
        crate::timeline::set_look(&mut s, li, false, sg::LINEAR);
        let handles = point_handles(&mut s, li);
        assert_eq!(handles.iter().map(|h| h.label.as_str()).collect::<Vec<_>>(), ["Fill Start", "Fill End"]);
        // The 200-wide box's left middle, turned a quarter: above its middle.
        let start = handles[0].at;
        assert!((start.0 - 300.0).abs() < 1.0 && start.1 < 200.0 - 90.0, "{start:?}");
        move_point(&mut s, li, &handles[1], (320.0, 250.0));
        let moved = point_handles(&mut s, li)[1].at;
        assert!((moved.0 - 320.0).abs() < 1e-6 && (moved.1 - 250.0).abs() < 1e-6, "{moved:?}");
        let x = s.scene.layers[li].find_extra(&sg::point_curve(false, true, 0)).expect("its curve");
        Arc::make_mut(&mut s.scene.layers[li]).at_mut(x).expect("it").keys.edit(|list| wavy_core::keys::set(list, 0.0, 0.0));
        s.scene.frame = 12.0;
        move_point(&mut s, li, &handles[1], (300.0, 300.0));
        assert_eq!(s.scene.layers[li].at(x).expect("it").keys.keys().len(), 2);
    }

    /// The test plug-ins' point -- Wavy-Flo Test Controls draws a blue dot
    /// at its Centre -- as a handle, on a layer moved and turned: where the
    /// dot is drawn, and dragged, the dot following. `cargo test -p
    /// wavy_app a_point_handle -- --ignored`.
    #[test]
    #[ignore]
    fn a_point_handle_on_its_dot() {
        let folder = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../build-msvc1444/ofx-test");
        assert!(folder.is_dir(), "no test plug-ins in {}", folder.display());
        wavy_ofx::use_worker(false, None);
        let mut problems = Vec::new();
        let plugins = install(wavy_ofx::load_effects(&[folder], &mut problems));
        let name = "Wavy-Flo Test Controls";
        assert!(plugins.entry(name).is_some(), "{problems:?}");
        let mut s = State::for_tests();
        (s.scene.width, s.scene.height, s.scene.fps, s.scene.frames) = (320, 180, 30, 60);
        let li = wavy_core::edit::add_layer(&mut s.scene, "rect", &Wtf8::new()).expect("a layer");
        {
            let l = Arc::make_mut(&mut s.scene.layers[li]);
            l.p[wavy_core::project::slot::POSITION_X].base = 150.0;
            l.p[wavy_core::project::slot::POSITION_Y].base = 95.0;
            l.p[wavy_core::project::slot::ROTATION].base = 30.0;
            crate::effects::apply_to(l, name);
        }
        s.chosen = Some(li);
        // Where the plug-in drew its dot: the middle of its blue pixels.
        let dot = |s: &mut State| {
            let (scene, frame) = (s.scene.clone(), s.scene.frame);
            let picture = s.renderer_ready().render(&scene, frame, 320, 180);
            let (mut sx, mut sy, mut n) = (0.0, 0.0, 0.0);
            for y in 0..180 {
                for x in 0..320 {
                    let p = picture.pixel(x, y).expect("a pixel");
                    if p.blue() > 200 && p.red() < 128 && p.green() < 128 {
                        sx += f64::from(x) + 0.5;
                        sy += f64::from(y) + 0.5;
                        n += 1.0;
                    }
                }
            }
            assert!(n > 0.0, "no dot drawn");
            (sx / n, sy / n)
        };
        let near = |a: (f64, f64), b: (f64, f64)| (a.0 - b.0).hypot(a.1 - b.1) < 1.5;
        let handles = point_handles(&mut s, li);
        assert_eq!(handles.len(), 1, "{handles:?}");
        let h = handles[0].clone();
        assert_eq!((h.label.as_str(), h.normalised), ("Centre", true));
        let drawn = dot(&mut s);
        assert!(near(h.at, drawn), "handle {:?}, dot {drawn:?}", h.at);
        // Dragged: the dot follows, and the handle with it.
        move_point(&mut s, li, &h, (180.0, 80.0));
        let drawn = dot(&mut s);
        assert!(near(drawn, (180.0, 80.0)), "dot {drawn:?}");
        let moved = point_handles(&mut s, li);
        assert!(near(moved[0].at, (180.0, 80.0)), "{:?}", moved[0].at);
        if let Ok(out) = std::env::var("WAVY_OFX_OUT") {
            std::fs::write(PathBuf::from(out).join("ofx-point.wavyflo"), wavy_core::project::write_project(&s.scene, false)).expect("written");
        }
    }

    /// The test plug-ins given what they ask of the render: Wavy-Flo Test
    /// Matte keeps a layer where another layer's alpha is -- that layer where
    /// it is in the Main (hidden, as a matte is), or its own picture
    /// stretched over this one -- and Wavy-Flo Test Retime shows the layer
    /// as it was at another frame. `cargo test -p wavy_app
    /// inputs_and_other_frames -- --ignored`.
    #[test]
    #[ignore]
    fn inputs_and_other_frames() {
        use wavy_core::project::{slot, Scene};
        let folder = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../build-msvc1444/ofx-test");
        assert!(folder.is_dir(), "no test plug-ins in {}", folder.display());
        wavy_ofx::use_worker(false, None);
        let mut problems = Vec::new();
        let plugins = install(wavy_ofx::load_effects(&[folder], &mut problems));
        let (matte, retime) = ("Wavy-Flo Test Matte", "Wavy-Flo Test Retime");
        assert!(plugins.entry(matte).is_some() && plugins.entry(retime).is_some(), "{problems:?}");
        let mut scene = Scene::default();
        (scene.width, scene.height, scene.fps, scene.frames) = (320, 180, 30, 60);
        let mut ids = Vec::new();
        for _ in 0..2 {
            let li = wavy_core::edit::add_layer(&mut scene, "rect", &Wtf8::new()).expect("a layer");
            ids.push(scene.layers[li].id.clone());
        }
        let at = |scene: &Scene, k: usize| scene.layers.iter().position(|l| l.id == ids[k]).expect("there");
        let (red, cut) = (at(&scene, 0), at(&scene, 1));
        {
            let l = Arc::make_mut(&mut scene.layers[red]);
            l.color = Color::from_str("#ff0000");
            (l.p[slot::POSITION_X].base, l.p[slot::POSITION_Y].base) = (160.0, 90.0);
            (l.p[slot::SHAPE_WIDTH].base, l.p[slot::SHAPE_HEIGHT].base) = (200.0, 120.0);
            crate::effects::apply_to(l, matte);
            let mut kept = Object::new();
            kept.insert("Matte", Json::String(ids[1].clone()));
            l.surface_effects.insert(matte, Json::Object(kept));
        }
        {
            let m = Arc::make_mut(&mut scene.layers[cut]);
            m.color = Color::from_str("#ffffff");
            (m.p[slot::POSITION_X].base, m.p[slot::POSITION_Y].base) = (200.0, 90.0);
            (m.p[slot::SHAPE_WIDTH].base, m.p[slot::SHAPE_HEIGHT].base) = (40.0, 40.0);
            m.visible = false;
        }
        let mut renderer = wavy_render::Renderer::new();
        let alpha = |renderer: &mut wavy_render::Renderer, scene: &Scene, frame: f64, x: u32, y: u32| renderer.render(scene, frame, 320, 180).pixel(x, y).expect("a pixel").alpha();
        // Kept where the matte is, gone beside it; the matte itself not drawn.
        assert_eq!(alpha(&mut renderer, &scene, 0.0, 200, 90), 255);
        assert_eq!(alpha(&mut renderer, &scene, 0.0, 120, 90), 0);
        // The matte's own picture stretched over the layer: all of it kept.
        {
            let l = Arc::make_mut(&mut scene.layers[red]);
            let mut kept = l.surface_effects.get(matte).and_then(Json::as_object).cloned().expect("kept");
            kept.insert("Matte/placed", Json::Integer(1));
            l.surface_effects.insert(matte, Json::Object(kept));
        }
        assert_eq!(alpha(&mut renderer, &scene, 0.0, 120, 90), 255);
        // Retimed: 50 wide at frame 0, 200 at 30; shown at 30 as it was at 0.
        {
            let l = Arc::make_mut(&mut scene.layers[red]);
            l.applied_effects = Object::new();
            l.surface_effects = Object::new();
            l.p[slot::SHAPE_WIDTH].keys.edit(|list| {
                wavy_core::keys::set(list, 0.0, 50.0);
                wavy_core::keys::set(list, 30.0, 200.0);
            });
            crate::effects::apply_to(l, retime);
        }
        assert_eq!(alpha(&mut renderer, &scene, 30.0, 220, 90), 255, "drawn as it is at frame 30");
        {
            let l = Arc::make_mut(&mut scene.layers[red]);
            let mut kept = Object::new();
            kept.insert("WavyFlo.TimeOffset", Json::Double(-30.0));
            l.surface_effects.insert(retime, Json::Object(kept));
        }
        assert_eq!(alpha(&mut renderer, &scene, 30.0, 220, 90), 0, "as it was at frame 0: 50 wide");
        assert_eq!(alpha(&mut renderer, &scene, 30.0, 160, 90), 255);
    }

    /// A video layer retimed through the test plug-in: its footage read at
    /// the frame asked for, so frame 30 shows what frame 0 does. `cargo
    /// test -p wavy_app a_video_retimed -- --ignored`.
    #[test]
    #[ignore]
    #[cfg(windows)]
    fn a_video_retimed() {
        use wavy_core::project::{slot, Scene};
        let video = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../Tracker-Demo-Footage.mp4");
        assert!(video.is_file(), "no footage at {}", video.display());
        let folder = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../build-msvc1444/ofx-test");
        wavy_ofx::use_worker(false, None);
        let mut problems = Vec::new();
        let plugins = install(wavy_ofx::load_effects(&[folder], &mut problems));
        let retime = "Wavy-Flo Test Retime";
        assert!(plugins.entry(retime).is_some(), "{problems:?}");
        let mut scene = Scene::default();
        (scene.width, scene.height, scene.fps, scene.frames) = (320, 180, 30, 90);
        let li = wavy_core::edit::add_layer(&mut scene, "rect", &Wtf8::new()).expect("a layer");
        let path = video.to_string_lossy().replace('\\', "/");
        {
            let l = Arc::make_mut(&mut scene.layers[li]);
            l.kind = Wtf8::from("video");
            l.path = Wtf8::from(path.as_str());
            l.source_duration_ms = wavy_media::native::media_duration_ms(&path).unwrap_or(0) as f64;
            (l.p[slot::POSITION_X].base, l.p[slot::POSITION_Y].base) = (160.0, 90.0);
            (l.p[slot::SCALE_X].base, l.p[slot::SCALE_Y].base) = (0.15, 0.15);
        }
        let mut renderer = wavy_render::Renderer::new();
        let mut readers = crate::prerender::Readers::default();
        let mut frame = |renderer: &mut wavy_render::Renderer, scene: &Scene, at: f64| {
            crate::prerender::set_footage(renderer, scene, at, &mut readers);
            renderer.render(scene, at, 320, 180)
        };
        let apart = |a: &tiny_skia::Pixmap, b: &tiny_skia::Pixmap| {
            let sum: u64 = a.data().iter().zip(b.data()).map(|(x, y)| u64::from(x.abs_diff(*y))).sum();
            sum as f64 / a.data().len() as f64
        };
        let first = frame(&mut renderer, &scene, 0.0);
        let later = frame(&mut renderer, &scene, 30.0);
        let moved = apart(&first, &later);
        assert!(moved > 0.2, "the footage moves: {moved}");
        {
            let l = Arc::make_mut(&mut scene.layers[li]);
            crate::effects::apply_to(l, retime);
            let mut kept = Object::new();
            kept.insert("WavyFlo.TimeOffset", Json::Double(-30.0));
            l.surface_effects.insert(retime, Json::Object(kept));
        }
        let retimed = frame(&mut renderer, &scene, 30.0);
        let back = apart(&first, &retimed);
        eprintln!("frame 30 from frame 0: {moved}; retimed to 0: {back}");
        assert!(back < moved / 10.0, "frame 30 retimed to 0: {back} apart, frame 30 itself {moved}");
    }

    /// The test plug-ins (build-msvc1444\ofx-test) loaded here, handed to
    /// the renderer, and a layer drawn through one: `cargo test -p wavy_app
    /// an_ofx_effect_draws -- --ignored`. WAVY_OFX_OUT, when set, is where a
    /// project using them is written, to open in the program.
    #[test]
    #[ignore]
    fn an_ofx_effect_draws_on_a_layer() {
        let folder = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../build-msvc1444/ofx-test");
        assert!(folder.is_dir(), "no test plug-ins in {}", folder.display());
        wavy_ofx::use_worker(false, None);
        let mut problems = Vec::new();
        let plugins = install(wavy_ofx::load_effects(&[folder], &mut problems));
        assert!(plugins.entry("OFX Invert Example").is_some() && plugins.entry("OFX Gain Example").is_some(), "{problems:?}");
        let mut scene = wavy_core::project::Scene::default();
        (scene.width, scene.height, scene.fps, scene.frames) = (320, 180, 30, 60);
        let li = wavy_core::edit::add_layer(&mut scene, "rect", &Wtf8::new()).expect("a layer");
        {
            let l = Arc::make_mut(&mut scene.layers[li]);
            l.color = Color::from_str("#ff0000");
            l.p[wavy_core::project::slot::POSITION_X].base = 160.0;
            l.p[wavy_core::project::slot::POSITION_Y].base = 90.0;
        }
        let mut renderer = wavy_render::Renderer::new();
        let at = |renderer: &mut wavy_render::Renderer, scene: &wavy_core::project::Scene, x: u32| {
            let picture = renderer.render(scene, 0.0, 320, 180);
            let p = picture.pixel(x, 90).expect("a pixel");
            [p.red(), p.green(), p.blue(), p.alpha()]
        };
        assert_eq!(at(&mut renderer, &scene, 160), [255, 0, 0, 255]);
        assert_eq!(at(&mut renderer, &scene, 55), [0, 0, 0, 0]);
        // The SDK's Invert turns every channel over, alpha too: the layer's
        // middle left clear -- its colour over nothing is not laid, as Qt's
        // AVX2 SourceOver leaves eight clear pixels -- and the room round it
        // (the layer's left side at 60) white.
        crate::effects::apply_to(Arc::make_mut(&mut scene.layers[li]), "OFX Invert Example");
        assert_eq!(at(&mut renderer, &scene, 160), [0, 0, 0, 0]);
        assert_eq!(at(&mut renderer, &scene, 55), [255, 255, 255, 255]);
        if let Ok(out) = std::env::var("WAVY_OFX_OUT") {
            // And Gain, its scale animated, under it, for its controls.
            let l = Arc::make_mut(&mut scene.layers[li]);
            crate::effects::apply_to(l, "OFX Gain Example");
            let curve = l.add_extra(&curve_id("OFX Gain Example", "scale"), 1.0);
            l.at_mut(curve).expect("a curve").keys.edit(|list| {
                wavy_core::keys::set(list, 0.0, 0.5);
                wavy_core::keys::set(list, 30.0, 2.0);
            });
            std::fs::write(PathBuf::from(out).join("ofx-check.wavyflo"), wavy_core::project::write_project(&scene, false)).expect("written");
        }
    }
}
