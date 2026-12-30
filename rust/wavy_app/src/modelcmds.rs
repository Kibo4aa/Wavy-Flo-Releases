//! The Layer menu's 3D model commands (main.cpp): Add 3D Model, 3D Model
//! Settings, Add 3D Model Sliders, Add 3D Model Pose Controls and Play VRM
//! Animation.

use crate::modal::ShowModal as _;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use eframe::egui;
use wavy_core::edit;
use wavy_core::project::{Json, Layer, Wtf8, MAX_LAYERS_PER_COMPOSITION};
use wavy_render::model::{self, draw, motion, pose, rig::part, Mesh};

use crate::app::State;

const NONE_CHOSEN: &str = "Select a 3D Model layer first: Layer > New > Add 3D Model brings one in.";

/// A dialog of the 3D model commands.
pub enum Dialog {
    Settings(Box<Settings>),
    Pose { parts: i32, lower: bool },
}

fn file_name(path: &str) -> String {
    Path::new(path).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

/// An absolute path, with forward slashes.
fn whole(path: &Path) -> String {
    std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf()).to_string_lossy().replace('\\', "/")
}

fn documents() -> Option<PathBuf> {
    Some(wavy_script::places::home().join("Documents")).filter(|p| p.is_dir())
}

/// The selected layers that are models (never a locked one).
fn model_targets(s: &State) -> Vec<usize> {
    s.targets().into_iter().filter(|&i| s.scene.layers[i].kind == "model").collect()
}

fn in_folder(mut dialog: rfd::FileDialog, file: &str) -> rfd::FileDialog {
    if let Some(folder) = Path::new(file).parent().filter(|p| p.is_dir()) {
        dialog = dialog.set_directory(folder);
    }
    dialog
}

fn model_files(title: &str) -> rfd::FileDialog {
    rfd::FileDialog::new().set_title(title).add_filter("3D models", &model::SUFFIXES).add_filter("All files", &["*"])
}

fn motion_files(title: &str) -> rfd::FileDialog {
    rfd::FileDialog::new()
        .set_title(title)
        .add_filter("Motions", &motion::SUFFIXES)
        .add_filter("VRM Animation", &["vrma"])
        .add_filter("Motion capture", &["bvh"])
        .add_filter("MMD motion", &["vmd"])
        .add_filter("MMD pose", &["vpd"])
        .add_filter("FBX animation (Mixamo, Unreal...)", &["fbx"])
        .add_filter("All files", &["*"])
}

// ---- Add 3D Model -----------------------------------------------------------------

/// Layer > New > Add 3D Model: a file asked for.
pub fn add_dialog(s: &mut State) {
    let mut dialog = model_files("Add 3D Model");
    if let Some(folder) = s.path.as_ref().and_then(|p| p.parent()).map(Path::to_path_buf).or_else(documents) {
        dialog = dialog.set_directory(folder);
    }
    let Some(path) = dialog.pick_file() else { return };
    if let Err(why) = add_model(s, &path) {
        s.dialogs.told = Some(("3D Model".into(), format!("No model was added. {why}.")));
    }
}

/// addModelLayer: the file as a 3D model layer on top of the stack, or why not.
pub fn add_model(s: &mut State, path: &Path) -> Result<usize, String> {
    let full = || format!("this Main already holds {MAX_LAYERS_PER_COMPOSITION} layers, the most it can carry");
    if s.scene.layers.len() >= MAX_LAYERS_PER_COMPOSITION {
        return Err(full());
    }
    let text = whole(path);
    let mesh = model::model_mesh(&text);
    if mesh.triangles.is_empty() {
        let why = if mesh.error.is_empty() { "there is no model in it" } else { mesh.error.as_str() };
        return Err(format!("{}: {why}", file_name(&text)));
    }
    let name = Path::new(&text).file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let settings = model::default_settings(&s.scene);
    let group = s.group.clone();
    let at = s.change(|scene| edit::add_model_layer(scene, &text, &name, settings, &group)).ok_or_else(full)?;
    s.chosen = Some(at);
    s.picked.clear();
    s.keys.clear();
    s.status = format!("{name}: {} triangles. Turn it with its Rotation; a Light layer lights it.", mesh.triangles.len());
    Ok(at)
}

// ---- Changing settings -------------------------------------------------------------

/// QJsonValue's equality: numbers by their value.
fn same(a: Option<&Json>, b: &Json) -> bool {
    match (a, b) {
        (None, _) => false,
        (Some(x @ (Json::Integer(_) | Json::Double(_))), y @ (Json::Integer(_) | Json::Double(_))) => x.to_double(0.0) == y.to_double(0.0),
        (Some(Json::Array(x)), Json::Array(y)) => x.len() == y.len() && x.iter().zip(y).all(|(x, y)| same(Some(x), y)),
        (Some(x), y) => x == y,
    }
}

/// setModelSettings: `changes` made to every selected model, one step for
/// them all; "path" the layer's file.
pub fn set_model_settings(s: &mut State, changes: &[(&str, Json)]) -> bool {
    let targets = model_targets(s);
    if targets.is_empty() || changes.is_empty() {
        return false;
    }
    let differs = targets.iter().any(|&i| {
        let l = &s.scene.layers[i];
        changes.iter().any(|(key, value)| {
            if *key == "path" {
                Json::String(l.path.clone()) != *value
            } else {
                !same(model::settings(l).and_then(|o| o.get(key)), value)
            }
        })
    });
    if !differs {
        return false;
    }
    s.change(|scene| {
        for &i in &targets {
            let l = Arc::make_mut(&mut scene.layers[i]);
            for (key, value) in changes {
                if *key == "path" {
                    l.path = value.to_text();
                } else {
                    let mut o = model::settings(l).cloned().unwrap_or_default();
                    o.insert(key, value.clone());
                    l.extra.insert("model", Json::Object(o));
                }
            }
        }
    });
    true
}

// ---- Play VRM Animation -------------------------------------------------------------

/// Layer > Play VRM Animation: a motion file as the selected models' Motion.
pub fn play_motion_dialog(s: &mut State) {
    let Some(&first) = model_targets(s).first() else {
        s.status = NONE_CHOSEN.into();
        return;
    };
    let l = &s.scene.layers[first];
    let current = model::text_setting(l, "motion");
    let from = if current.is_empty() { l.path.to_str().into_owned() } else { current };
    let Some(chosen) = in_folder(motion_files("Play VRM Animation"), &from).pick_file() else { return };
    if let Err(why) = play_motion(s, &chosen) {
        s.dialogs.told = Some(("Play VRM Animation".into(), why));
    }
}

/// The selected models made to play the motion file, or why it cannot be.
pub fn play_motion(s: &mut State, path: &Path) -> Result<(), String> {
    let text = whole(path);
    let read = motion::motion(&text);
    if !read.error.is_empty() {
        return Err(format!("{}: {}.", file_name(&text), read.error));
    }
    s.status = if set_model_settings(s, &[("motion", Json::String(text.as_str().into()))]) {
        format!("The selected models play {}.", file_name(&text))
    } else {
        "The selected models play it already.".into()
    };
    Ok(())
}

// ---- Add 3D Model Sliders -----------------------------------------------------------

/// Layer > New > Add 3D Model Sliders: a Slider Control on each selected model for
/// each of its VRM expressions, else for each of its shapes by name (64 at
/// most), those it has not already. How many were added.
pub fn add_sliders(s: &mut State) -> usize {
    let mut planned: Vec<(usize, Vec<String>)> = Vec::new();
    let mut any_model = false;
    for i in model_targets(s) {
        any_model = true;
        let l = &s.scene.layers[i];
        let mesh = model::model_mesh(&l.path.to_str());
        let controls = edit::expression_controls(l);
        let mut missing: Vec<String> = Vec::new();
        for name in pose::slider_names(&mesh).into_iter().take(64) {
            let has = controls.iter().any(|c| c.name.to_str().to_lowercase() == name.to_lowercase());
            if !has && !missing.iter().any(|m| m.to_lowercase() == name.to_lowercase()) {
                missing.push(name);
            }
        }
        if !missing.is_empty() {
            planned.push((i, missing));
        }
    }
    if !any_model {
        s.status = NONE_CHOSEN.into();
        return 0;
    }
    let total: usize = planned.iter().map(|p| p.1.len()).sum();
    if planned.is_empty() {
        s.status = "No sliders to add: the model has one for each of its expressions and shapes already, or its file has \
                    none (a glTF or VRM file's shapes are what they move)."
            .into();
        return 0;
    }
    s.change(|scene| {
        for (i, names) in &planned {
            let l = Arc::make_mut(&mut scene.layers[*i]);
            for name in names {
                edit::add_expression_control(l, "slider", name);
            }
        }
    });
    s.status = format!(
        "{total} slider{} added, each named after what it moves: at 100 it is on fully. Key them in the timeline, or drive them from expressions.",
        if total == 1 { "" } else { "s" }
    );
    total
}

// ---- Add 3D Model Pose Controls -----------------------------------------------------

pub fn open_pose_controls(s: &mut State) {
    if model_targets(s).is_empty() {
        s.status = NONE_CHOSEN.into();
        return;
    }
    s.model_dialog = Some(Dialog::Pose { parts: part::HEAD | part::BODY | part::ARMS, lower: true });
}

/// Angle Controls -- "<bone> X", "Y" and "Z" -- for the bones of each selected
/// model among `parts` (rig::part), those it has not already; the arms' Z
/// started turned down from a T-pose with `arms_down`. How many were added.
pub fn add_pose_controls(s: &mut State, parts: i32, arms_down: bool) -> usize {
    struct Planned {
        layer: usize,
        names: Vec<String>,
        left: f64,
        right: f64,
    }
    let mut planned = Vec::new();
    let (mut any_model, mut any_bones) = (false, false);
    for i in model_targets(s) {
        any_model = true;
        let l = &s.scene.layers[i];
        let mesh = model::model_mesh(&l.path.to_str());
        any_bones = any_bones || !mesh.rig.bones.is_empty();
        let controls = edit::expression_controls(l);
        let mut missing: Vec<String> = Vec::new();
        for bone in pose::pose_bones(&mesh, parts) {
            for axis in ["X", "Y", "Z"] {
                let name = format!("{bone} {axis}");
                if !controls.iter().any(|c| c.name.to_str().to_lowercase() == name.to_lowercase()) && missing.len() < 120 {
                    missing.push(name);
                }
            }
        }
        if !missing.is_empty() {
            planned.push(Planned { layer: i, names: missing, left: pose::arms_down_turn(&mesh, true), right: pose::arms_down_turn(&mesh, false) });
        }
    }
    if !any_model {
        s.status = NONE_CHOSEN.into();
        return 0;
    }
    if planned.is_empty() {
        s.status = if any_bones {
            "No pose controls to add: the model has them for those parts already, or no bones there.".into()
        } else {
            "This model has no bones to pose: a VRM avatar's are posed, and a rig's named as Mixamo names them.".into()
        };
        return 0;
    }
    let total: usize = planned.iter().map(|p| p.names.len()).sum();
    s.change(|scene| {
        for plan in &planned {
            let l = Arc::make_mut(&mut scene.layers[plan.layer]);
            for name in &plan.names {
                let uid = edit::add_expression_control(l, "angle", name);
                let (left, right) = (name == "Left Upper Arm Z", name == "Right Upper Arm Z");
                if !arms_down || (!left && !right) {
                    continue;
                }
                if let Some(at) = l.find_extra(&edit::expression_control_curve(&uid, "Angle")) {
                    if let Some(p) = l.at_mut(at) {
                        p.base = ((if left { plan.left } else { plan.right }) * 10.0).round() / 10.0;
                    }
                }
            }
        }
    });
    s.status = format!(
        "{total} pose control{} added: each turns its bone about the model's own X, Y or Z, as a 3D layer turns. Key them in the timeline, or drive them from expressions.",
        if total == 1 { "" } else { "s" }
    );
    total
}

// ---- 3D Model Settings ----------------------------------------------------------------

/// What the dialog's boxes say.
#[derive(Clone)]
pub struct Settings {
    /// The first of the models it was opened on (by id).
    layer: Wtf8,
    was: String,
    path: String,
    size: f64,
    shading: usize,
    wire: f64,
    bands: i32,
    shade: i32,
    tint: [u8; 3],
    outline: f64,
    ink: [u8; 3],
    rim: i32,
    rim_width: i32,
    rim_colour: [u8; 3],
    matcap_was: String,
    matcap: String,
    /// The picture files the Matcap box lists.
    matcap_files: Vec<String>,
    matcap_amount: i32,
    back_faces: bool,
    edges: usize,
    animation: i32,
    speed: f64,
    start_at: f64,
    looping: bool,
    motion: String,
    /// The motion's name line and its tip, for the file it was read for.
    motion_line: (String, String, String),
    springs: bool,
    /// Wind, Wind Direction, Gusts, Turbulence, Gust Speed, Steady.
    wind: [f64; 6],
    wind_started: [f64; 6],
    wind_seed: i32,
    /// Eyes: nothing, the camera, or the layer `watched`.
    eyes: i32,
    watched: Wtf8,
    /// The layers the eyes may follow, by id, and what each is called.
    others: Vec<(Wtf8, String)>,
    /// Breathing, Breath Rate, Idle Sway.
    idle: [f64; 3],
    idle_started: [f64; 3],
    idle_seed: i32,
    /// The parts unticked, by name.
    hidden: Vec<String>,
    part_matte: bool,
}

const WIND_KEYS: [(&str, &str, f64, f64, i32, &str, &str); 6] = [
    ("wind", "Wind", 0.0, 100.0, 0, "", "How hard the wind blows on its springs: 0 is none."),
    ("windDirection", "Wind Direction", -360.0, 360.0, 0, "\u{b0}", "Where it blows to: 0 to the right, 90 down, 180 to the left."),
    ("gusts", "Gusts", 0.0, 100.0, 0, "", "An even breeze (0) .. calm moments and sudden gusts (100)."),
    ("turbulence", "Turbulence", 0.0, 100.0, 0, "", "Sideways flutter, strongest at the tips."),
    ("gustSpeed", "Gust Speed", 0.02, 10.0, 2, " /s", "How quickly gusts come and go, a second."),
    ("steady", "Steady", 0.0, 100.0, 0, " %", "The share of the wind that blows all the time."),
];
const IDLE_KEYS: [(&str, &str, f64, f64, i32, &str, &str); 3] = [
    ("breathing", "Breathing", 0.0, 200.0, 0, " %", "How deeply it breathes of its own: 0 not at all, 100 a calm breath."),
    ("breathRate", "Breath Rate", 2.0, 60.0, 0, " a minute", "How many breaths it takes a minute."),
    ("idleSway", "Idle Sway", 0.0, 200.0, 0, " %", "How far its body and head wander where it stands: 0 not at all."),
];

/// A number to a box's decimals, as a QDoubleSpinBox holds one.
fn rounded(v: f64, decimals: i32) -> f64 {
    let p = 10f64.powi(decimals);
    (v * p).round() / p
}

fn held(v: f64, low: f64, high: f64, decimals: i32) -> f64 {
    rounded(if v.is_finite() { v.clamp(low, high) } else { low }, decimals)
}

fn whole_setting(l: &Layer, name: &str, low: i32, high: i32) -> i32 {
    let v = model::setting(l, name);
    if v.is_finite() {
        (v.round() as i64).clamp(i64::from(low), i64::from(high)) as i32
    } else {
        low
    }
}

fn hex(c: [u8; 3]) -> String {
    format!("#{:02x}{:02x}{:02x}", c[0], c[1], c[2])
}

/// Layer > 3D Model Settings.
pub fn open_settings(s: &mut State) {
    let Some(&first) = model_targets(s).first() else {
        s.status = NONE_CHOSEN.into();
        return;
    };
    let l = s.scene.layers[first].clone();
    let path = l.path.to_str().into_owned();
    let mesh = model::model_mesh(&path);
    let group = s.group.clone();
    let others = s
        .scene
        .layers
        .iter()
        .enumerate()
        .filter(|(i, o)| *i != first && !o.id.is_empty() && o.group_id == group)
        .map(|(i, o)| (o.id.clone(), format!("{}. {}", i + 1, o.name)))
        .collect();
    let matcap = model::text_setting(&l, "matcap");
    let mut matcap_files = Vec::new();
    if !matcap.is_empty() && !draw::MATCAP_LOOKS.contains(&matcap.as_str()) {
        matcap_files.push(matcap.clone());
    }
    let follows = whole_setting(&l, "lookAt", 0, 2);
    let watched = model::text_setting(&l, "lookAtLayer");
    let wind = std::array::from_fn(|k| {
        let (key, _, low, high, decimals, ..) = WIND_KEYS[k];
        held(model::setting(&l, key), low, high, decimals)
    });
    let idle = std::array::from_fn(|k| {
        let (key, _, low, high, decimals, ..) = IDLE_KEYS[k];
        held(model::setting(&l, key), low, high, decimals)
    });
    let names = model::part_names(&mesh);
    let shown = model::parts_shown(&l, &mesh);
    let hidden = match model::settings(&l).and_then(|o| o.get("hiddenParts")) {
        Some(Json::Array(list)) => list.iter().filter_map(|v| if let Json::String(t) = v { Some(t.to_str().into_owned()) } else { None }).collect(),
        _ => names.iter().enumerate().filter(|(i, _)| !shown.get(*i).copied().unwrap_or(true)).map(|(_, n)| n.clone()).collect(),
    };
    let animation = pose::animation(&l, &mesh);
    s.model_dialog = Some(Dialog::Settings(Box::new(Settings {
        layer: l.id.clone(),
        was: path.clone(),
        path,
        size: held(model::setting(&l, "size"), 1.0, 100_000.0, 0),
        shading: whole_setting(&l, "shading", 0, 3) as usize,
        wire: held(model::setting(&l, "wire"), 0.1, 50.0, 1),
        bands: whole_setting(&l, "bands", 2, 8),
        shade: whole_setting(&l, "shade", 0, 100),
        tint: model::tint(&l),
        outline: held(model::setting(&l, "outline"), 0.0, 200.0, 1),
        ink: model::outline_colour(&l),
        rim: whole_setting(&l, "rim", 0, 100),
        rim_width: whole_setting(&l, "rimWidth", 1, 99),
        rim_colour: model::rim_colour(&l),
        matcap_was: matcap.clone(),
        matcap,
        matcap_files,
        matcap_amount: whole_setting(&l, "matcapAmount", 0, 100),
        back_faces: model::setting(&l, "backFaces") >= 0.5,
        edges: whole_setting(&l, "edges", 0, 2) as usize,
        animation,
        speed: held(model::setting(&l, "animationSpeed"), -1000.0, 1000.0, 1),
        start_at: held(model::setting(&l, "animationStart"), -3600.0, 3600.0, 2),
        looping: model::setting(&l, "animationLoop") >= 0.5,
        motion: model::text_setting(&l, "motion"),
        motion_line: (String::from("\u{1}"), String::new(), String::new()),
        springs: model::setting(&l, "springs") >= 0.5,
        wind,
        wind_started: wind,
        wind_seed: whole_setting(&l, "windSeed", 0, 99_999),
        eyes: if follows == 1 { 1 } else if follows == 2 { 2 } else { 0 },
        watched: watched.as_str().into(),
        others,
        idle,
        idle_started: idle,
        idle_seed: whole_setting(&l, "idleSeed", 0, 99_999),
        hidden,
        part_matte: model::part_matte(&l),
    })));
}

fn described(mesh: &Mesh) -> String {
    if mesh.triangles.is_empty() {
        return format!("Not read: {}", mesh.error);
    }
    let plural = |n: usize, one: &str| format!(", {n} {one}{}", if n == 1 { "" } else { "s" });
    let mut out = format!("{} triangles, {} material{}", mesh.triangles.len(), mesh.materials.len(), if mesh.materials.len() == 1 { "" } else { "s" });
    let (clips, expressions, shapes) = (mesh.rig.clips.len(), mesh.rig.expressions.len(), mesh.rig.shapes.len());
    let springs = mesh.rig.springs.iter().filter(|s| !s.joints.is_empty()).count();
    for (n, one) in [(clips, "animation"), (expressions, "expression"), (shapes, "shape"), (springs, "spring")] {
        if n > 0 {
            out += &plural(n, one);
        }
    }
    if mesh.rig.look_at.from >= 0 {
        out += ", eyes that look around";
    }
    out
}

/// The motion's name line and tip.
fn motion_line(path: &str) -> (String, String, String) {
    if path.is_empty() {
        return (String::new(), "None (the file's own animation)".into(), String::new());
    }
    let read = motion::motion(path);
    let length = read.rig.clips.first().map_or(0.0, |c| c.last - c.first);
    let said = if read.error.is_empty() { format!("{length:.2} s") } else { read.error.clone() };
    (path.to_string(), format!("{} ({said})", file_name(path)), path.replace('/', std::path::MAIN_SEPARATOR_STR))
}

fn colour_row(ui: &mut egui::Ui, label: &str, title: &str, colour: &mut [u8; 3]) {
    ui.label(label);
    ui.horizontal(|ui| {
        crate::theme::rgb_button(ui, colour, title);
        ui.label(hex(*colour));
    });
    ui.end_row();
}

fn number(ui: &mut egui::Ui, v: &mut f64, low: f64, high: f64, decimals: i32, step: f64, suffix: &str) -> egui::Response {
    ui.add(crate::params::DialogNumber::new(v).range(low..=high).speed(step).fixed_decimals(decimals as usize).suffix(suffix.to_string()))
}

fn whole_number(ui: &mut egui::Ui, v: &mut i32, low: i32, high: i32, suffix: &str) -> egui::Response {
    ui.add(crate::params::DialogNumber::new(v).range(low..=high).suffix(suffix.to_string()))
}

fn choice(ui: &mut egui::Ui, id: &str, at: &mut usize, names: &[&str]) {
    egui::ComboBox::from_id_salt(id).selected_text(names[(*at).min(names.len() - 1)]).show_ui(ui, |ui| {
        for (k, name) in names.iter().enumerate() {
            ui.selectable_value(at, k, *name);
        }
    });
}

/// The dialog's rows; the mesh of the file chosen.
fn rows(ui: &mut egui::Ui, d: &mut Settings, mesh: &Mesh) {
    egui::Grid::new("3d model settings").num_columns(2).spacing([12.0, 6.0]).show(ui, |ui| {
        ui.label("File");
        ui.horizontal(|ui| {
            ui.label(file_name(&d.path)).on_hover_text(d.path.clone());
            if ui.button("Replace\u{2026}").clicked() {
                if let Some(chosen) = in_folder(model_files("Replace 3D Model"), &d.path).pick_file() {
                    let text = whole(&chosen);
                    let read = model::model_mesh(&text);
                    if read.triangles.is_empty() {
                        rfd::MessageDialog::new().set_title("3D Model").set_description(format!("{}: {}.", file_name(&text), read.error)).set_level(rfd::MessageLevel::Warning).show();
                    } else {
                        d.path = text;
                        d.animation = if read.rig.clips.is_empty() { -1 } else { d.animation.clamp(-1, read.rig.clips.len() as i32 - 1) };
                    }
                }
            }
        });
        ui.end_row();
        ui.label("");
        ui.label(described(mesh));
        ui.end_row();
        ui.label("Size");
        number(ui, &mut d.size, 1.0, 100_000.0, 0, 1.0, " px").on_hover_text("How big its largest side is.");
        ui.end_row();
        ui.label("Shading");
        choice(ui, "model shading", &mut d.shading, &["Smooth", "Flat", "Toon (light in steps)", "Wireframe"]);
        ui.end_row();
        ui.label("Wire Width");
        ui.add_enabled_ui(d.shading == 3, |ui| number(ui, &mut d.wire, 0.1, 50.0, 1, 0.5, " px").on_hover_text("Wireframe: how wide its lines are."));
        ui.end_row();
        ui.label("Toon Steps");
        ui.add_enabled_ui(d.shading == 2, |ui| whole_number(ui, &mut d.bands, 2, 8, "").on_hover_text("Toon: how many steps the light takes from dark to full."));
        ui.end_row();
        ui.label("Own Light Shade");
        whole_number(ui, &mut d.shade, 0, 100, " %").on_hover_text("How dark the side away from its own light goes, while the Main has no lights.");
        ui.end_row();
        colour_row(ui, "Tint", "Tint", &mut d.tint);
        ui.label("Outline");
        number(ui, &mut d.outline, 0.0, 200.0, 1, 0.5, " px").on_hover_text("A line round the model this many pixels wide; 0 for none.");
        ui.end_row();
        colour_row(ui, "Outline Colour", "Outline Colour", &mut d.ink);
        ui.label("Rim Light");
        whole_number(ui, &mut d.rim, 0, 100, " %").on_hover_text("A light round the model's edges, as if from behind it; 0 for none.");
        ui.end_row();
        ui.label("Rim Width");
        whole_number(ui, &mut d.rim_width, 1, 99, " %").on_hover_text("How far in from the edges the rim light is half as strong, as a share of a ball's radius.");
        ui.end_row();
        colour_row(ui, "Rim Colour", "Rim Light Colour", &mut d.rim_colour);
        ui.label("Matcap");
        matcap_box(ui, d);
        ui.end_row();
        ui.label("Matcap Amount");
        whole_number(ui, &mut d.matcap_amount, 0, 100, " %").on_hover_text("How much of the light the matcap gives; the rest stays the model's own.");
        ui.end_row();
        ui.label("");
        ui.checkbox(&mut d.back_faces, "Draw faces seen from behind");
        ui.end_row();
        ui.label("Edges");
        choice(ui, "model edges", &mut d.edges, &["Hard", "Smooth (4 samples a pixel)", "Finest (16 samples a pixel)"]);
        ui.end_row();
        animation_rows(ui, d, mesh);
        wind_rows(ui, d, mesh);
        ui.label("Parts");
        let names = model::part_names(mesh);
        ui.add_enabled_ui(!names.is_empty(), |ui| {
            egui::ScrollArea::vertical().id_salt("model parts").max_height(110.0).show(ui, |ui| {
                ui.vertical(|ui| {
                    for name in &names {
                        let mut ticked = !d.hidden.contains(name);
                        if ui.checkbox(&mut ticked, name).changed() {
                            if ticked {
                                d.hidden.retain(|h| h != name);
                            } else {
                                d.hidden.push(name.clone());
                            }
                        }
                    }
                });
            })
        })
        .response
        .on_hover_text("The model's parts, one for each of its materials. Unticked, a part is not drawn and throws no shadow -- to keep the hair alone for a glow on a copy of the layer, say.");
        ui.end_row();
        ui.label("");
        ui.checkbox(&mut d.part_matte, "Parts as Matte").on_hover_text("The parts it shows drawn plain white, unlit and with no outline: a matte of them for another layer's Track Matte, or for an effect to keep to.");
        ui.end_row();
    });
}

fn matcap_box(ui: &mut egui::Ui, d: &mut Settings) {
    let shown = |look: &str| {
        if look.is_empty() {
            "None".to_string()
        } else if draw::MATCAP_LOOKS.contains(&look) {
            look[..1].to_uppercase() + &look[1..]
        } else {
            file_name(look)
        }
    };
    let mut pick = false;
    egui::ComboBox::from_id_salt("model matcap")
        .selected_text(shown(&d.matcap))
        .show_ui(ui, |ui| {
            let listed: Vec<String> = std::iter::once(String::new()).chain(draw::MATCAP_LOOKS.iter().map(|s| s.to_string())).chain(d.matcap_files.iter().cloned()).collect();
            for look in listed {
                let text = shown(&look);
                ui.selectable_value(&mut d.matcap, look, text);
            }
            pick = ui.selectable_label(false, "Picture File\u{2026}").clicked();
        })
        .response
        .on_hover_text("A picture of a lit ball that shades the model by which way each point faces the camera.");
    if pick {
        let dialog = rfd::FileDialog::new().set_title("Matcap Picture").add_filter("Pictures", &["png", "jpg", "jpeg", "bmp", "webp", "tif", "tiff"]);
        if let Some(chosen) = dialog.pick_file() {
            let text = whole(&chosen);
            if !d.matcap_files.contains(&text) {
                d.matcap_files.push(text.clone());
            }
            d.matcap = text;
        }
    }
}

fn animation_rows(ui: &mut egui::Ui, d: &mut Settings, mesh: &Mesh) {
    let any = !mesh.rig.clips.is_empty();
    let moves = !mesh.rig.bones.is_empty() || !mesh.rig.expressions.is_empty();
    let plays = moves && !d.motion.is_empty();
    ui.label("Animation");
    let clip = |k: i32| match usize::try_from(k).ok().and_then(|k| mesh.rig.clips.get(k)) {
        Some(c) => format!("{} ({:.2} s)", c.name, c.last - c.first),
        None => "None (as the file stands)".into(),
    };
    ui.add_enabled_ui(any && !plays, |ui| {
        egui::ComboBox::from_id_salt("model animation").selected_text(clip(d.animation)).show_ui(ui, |ui| {
            for k in -1..mesh.rig.clips.len() as i32 {
                ui.selectable_value(&mut d.animation, k, clip(k));
            }
        })
    })
    .response
    .on_hover_text("Which of the file's animations it plays.");
    ui.end_row();
    ui.label("Motion");
    if d.motion_line.0 != d.motion || d.motion_line.1.is_empty() {
        d.motion_line = motion_line(&d.motion);
    }
    ui.horizontal(|ui| {
        let name = ui.label(d.motion_line.1.clone());
        if !d.motion_line.2.is_empty() {
            name.on_hover_text(d.motion_line.2.clone());
        }
        let tip = "A VRM Animation (.vrma), a motion capture (.bvh), an MMD dance (.vmd) or an MMD pose (.vpd) for it to play instead of the file's own animations.";
        if ui.add_enabled(moves, egui::Button::new("Choose\u{2026}")).on_hover_text(tip).clicked() {
            let from = if d.motion.is_empty() { d.path.clone() } else { d.motion.clone() };
            if let Some(chosen) = in_folder(motion_files("Choose Motion"), &from).pick_file() {
                let text = whole(&chosen);
                let read = motion::motion(&text);
                if read.error.is_empty() {
                    d.motion = text;
                } else {
                    rfd::MessageDialog::new().set_title("Motion").set_description(format!("{}: {}.", file_name(&text), read.error)).set_level(rfd::MessageLevel::Warning).show();
                }
            }
        }
        if ui.add_enabled(moves && !d.motion.is_empty(), egui::Button::new("None")).clicked() {
            d.motion.clear();
        }
    });
    ui.end_row();
    ui.label("Speed");
    ui.add_enabled_ui(any || plays, |ui| number(ui, &mut d.speed, -1000.0, 1000.0, 1, 10.0, " %").on_hover_text("How fast it plays; below 0, backwards."));
    ui.end_row();
    ui.label("Start At");
    ui.add_enabled_ui(any || plays, |ui| number(ui, &mut d.start_at, -3600.0, 3600.0, 2, 0.1, " s").on_hover_text("Where in the animation the layer's first frame is."));
    ui.end_row();
    ui.label("");
    ui.add_enabled(any || plays, egui::Checkbox::new(&mut d.looping, "Start over at its end")).on_hover_text("Off: it holds its last pose.");
    ui.end_row();
}

fn wind_rows(ui: &mut egui::Ui, d: &mut Settings, mesh: &Mesh) {
    let swings = !mesh.rig.spring_joints.is_empty();
    ui.label("Springs");
    ui.add_enabled(swings, egui::Checkbox::new(&mut d.springs, "Hair and clothes swing as it moves")).on_hover_text("A VRM avatar's springs, swung as its body moves.");
    ui.end_row();
    for (k, &(_, label, low, high, decimals, suffix, tip)) in WIND_KEYS.iter().enumerate() {
        ui.label(label);
        ui.add_enabled_ui(swings, |ui| number(ui, &mut d.wind[k], low, high, decimals, if decimals > 0 { 0.05 } else { 1.0 }, suffix).on_hover_text(tip));
        ui.end_row();
    }
    ui.label("Wind Seed");
    ui.add_enabled_ui(swings, |ui| whole_number(ui, &mut d.wind_seed, 0, 99_999, "").on_hover_text("Which gusts: the same on several layers blows through them together."));
    ui.end_row();
    ui.label("Eyes Follow");
    let called = |d: &Settings| match d.eyes {
        1 => "The Camera".to_string(),
        2 => d.others.iter().find(|o| o.0 == d.watched).map_or_else(|| "Nothing (as it stands)".to_string(), |o| o.1.clone()),
        _ => "Nothing (as it stands)".to_string(),
    };
    ui.add_enabled_ui(mesh.rig.look_at.from >= 0, |ui| {
        egui::ComboBox::from_id_salt("model eyes").selected_text(called(d)).show_ui(ui, |ui| {
            ui.selectable_value(&mut d.eyes, 0, "Nothing (as it stands)");
            ui.selectable_value(&mut d.eyes, 1, "The Camera");
            for (id, name) in &d.others {
                if ui.selectable_label(d.eyes == 2 && d.watched == *id, name).clicked() {
                    d.eyes = 2;
                    d.watched = id.clone();
                }
            }
        })
    })
    .response
    .on_hover_text("Where its eyes look: at the camera, or at a layer, wherever it goes.");
    ui.end_row();
    let breathes = !mesh.rig.bones.is_empty();
    for (k, &(_, label, low, high, decimals, suffix, tip)) in IDLE_KEYS.iter().enumerate() {
        ui.label(label);
        ui.add_enabled_ui(breathes, |ui| number(ui, &mut d.idle[k], low, high, decimals, 1.0, suffix).on_hover_text(tip));
        ui.end_row();
    }
    ui.label("Idle Seed");
    ui.add_enabled_ui(breathes, |ui| whole_number(ui, &mut d.idle_seed, 0, 99_999, "").on_hover_text("Which wander: avatars with other seeds sway each their own way."));
    ui.end_row();
}

/// OK: only what was changed here goes to the models; with several selected,
/// the rest of each stays its own.
fn accept(s: &mut State, d: &Settings) {
    let Some(l) = s.scene.layers.iter().find(|l| l.id == d.layer).cloned() else { return };
    let mesh = model::model_mesh(&d.path);
    let mut changes: Vec<(&str, Json)> = Vec::new();
    let mut changed = |key: &'static str, now: Json, same: bool| {
        if !same {
            changes.push((key, now));
        }
    };
    let number = |v: f64| Json::Double(v);
    let int = |v: i32| Json::Double(f64::from(v));
    let text = |t: &str| Json::String(t.into());
    let close = |a: f64, b: f64| (a - b).abs() < 1e-9;
    let size = rounded(d.size, 0);
    changed("size", number(size), size == model::setting(&l, "size"));
    changed("shading", int(d.shading as i32), d.shading as i32 == whole_setting(&l, "shading", 0, 3));
    let wire = rounded(d.wire, 1);
    changed("wire", number(wire), close(wire, model::setting(&l, "wire").clamp(0.1, 50.0)));
    changed("bands", int(d.bands), d.bands == whole_setting(&l, "bands", 2, 8));
    changed("shade", int(d.shade), f64::from(d.shade) == model::setting(&l, "shade").round());
    changed("tint", text(&hex(d.tint)), d.tint == model::tint(&l));
    let outline = rounded(d.outline, 1);
    changed("outline", number(outline), close(outline, model::setting(&l, "outline").clamp(0.0, 200.0)));
    changed("outlineColor", text(&hex(d.ink)), d.ink == model::outline_colour(&l));
    changed("rim", int(d.rim), d.rim == whole_setting(&l, "rim", 0, 100));
    changed("rimWidth", int(d.rim_width), d.rim_width == whole_setting(&l, "rimWidth", 1, 99));
    changed("rimColor", text(&hex(d.rim_colour)), d.rim_colour == model::rim_colour(&l));
    changed("matcap", text(&d.matcap), d.matcap == d.matcap_was);
    changed("matcapAmount", int(d.matcap_amount), d.matcap_amount == whole_setting(&l, "matcapAmount", 0, 100));
    changed("backFaces", Json::Bool(d.back_faces), d.back_faces == (model::setting(&l, "backFaces") >= 0.5));
    changed("edges", int(d.edges as i32), d.edges as i32 == whole_setting(&l, "edges", 0, 2));
    let any = !mesh.rig.clips.is_empty();
    let moves = !mesh.rig.bones.is_empty() || !mesh.rig.expressions.is_empty();
    let plays = moves && !d.motion.is_empty();
    if any && !plays {
        changed("animation", int(d.animation), f64::from(d.animation) == model::setting(&l, "animation").round());
    }
    if moves {
        changed("motion", text(&d.motion), d.motion == model::text_setting(&l, "motion"));
    }
    if any || plays {
        let (speed, start) = (rounded(d.speed, 1), rounded(d.start_at, 2));
        changed("animationSpeed", number(speed), close(speed, model::setting(&l, "animationSpeed")));
        changed("animationStart", number(start), close(start, model::setting(&l, "animationStart")));
        changed("animationLoop", Json::Bool(d.looping), d.looping == (model::setting(&l, "animationLoop") >= 0.5));
    }
    if !mesh.rig.spring_joints.is_empty() {
        changed("springs", Json::Bool(d.springs), d.springs == (model::setting(&l, "springs") >= 0.5));
        for (k, &(key, _, _, _, decimals, ..)) in WIND_KEYS.iter().enumerate() {
            let v = rounded(d.wind[k], decimals);
            changed(key, number(v), v == d.wind_started[k]);
        }
        changed("windSeed", int(d.wind_seed), d.wind_seed == whole_setting(&l, "windSeed", 0, 99_999));
    }
    if mesh.rig.look_at.from >= 0 {
        changed("lookAt", int(d.eyes), d.eyes == whole_setting(&l, "lookAt", 0, 2));
        if d.eyes == 2 {
            changed("lookAtLayer", Json::String(d.watched.clone()), d.watched.to_str() == model::text_setting(&l, "lookAtLayer").as_str());
        }
    }
    if !mesh.rig.bones.is_empty() {
        for (k, &(key, _, _, _, decimals, ..)) in IDLE_KEYS.iter().enumerate() {
            let v = rounded(d.idle[k], decimals);
            changed(key, number(v), v == d.idle_started[k]);
        }
        changed("idleSeed", int(d.idle_seed), d.idle_seed == whole_setting(&l, "idleSeed", 0, 99_999));
    }
    let hidden: Vec<Json> = model::part_names(&mesh).iter().filter(|n| d.hidden.contains(n)).map(|n| text(n)).collect();
    let was: &[Json] = model::settings(&l).and_then(|o| o.get("hiddenParts")).and_then(Json::as_array).unwrap_or(&[]);
    let unchanged = hidden.len() == was.len() && hidden.iter().zip(was).all(|(a, b)| a == b);
    changed("hiddenParts", Json::Array(hidden), unchanged);
    changed("partMatte", Json::Bool(d.part_matte), d.part_matte == model::part_matte(&l));
    if d.path != d.was {
        changes.push(("path", text(&d.path)));
    }
    s.status = if set_model_settings(s, &changes) { "The 3D model's settings are changed." } else { "The 3D model's settings are as they were." }.into();
}

// ---- Every frame ---------------------------------------------------------------------

/// The dialog open, if one is.
pub fn dialog(ctx: &egui::Context, s: &mut State) {
    let Some(dialog) = s.model_dialog.take() else { return };
    let mut open = true;
    let mut answer = None;
    let title = match dialog {
        Dialog::Settings(_) => "3D Model Settings",
        Dialog::Pose { .. } => "Add 3D Model Pose Controls",
    };
    let mut dialog = dialog;
    egui::Window::new(title).collapsible(false).resizable(false).open(&mut open).show_modal(ctx, |ui| {
        match &mut dialog {
            Dialog::Settings(d) => {
                let mesh = model::model_mesh(&d.path);
                let room = (ctx.content_rect().height() - 140.0).max(200.0);
                egui::ScrollArea::vertical().max_height(room).show(ui, |ui| rows(ui, d, &mesh));
            }
            Dialog::Pose { parts, lower } => {
                ui.set_max_width(380.0);
                ui.label(
                    "Angle Controls that turn the model's bones -- three a bone, X, Y and Z, as a 3D layer turns -- about the \
                     model's own axes, each at its bone and carried by the bones above it. A VRM avatar's bones are posed, and \
                     a rig's named as Mixamo names them.",
                );
                for (bit, label) in [
                    (part::HEAD, "Head and neck"),
                    (part::BODY, "Body: hips, spine and chest"),
                    (part::SHOULDERS, "Shoulders"),
                    (part::ARMS, "Arms"),
                    (part::HANDS, "Hands"),
                    (part::LEGS, "Legs and feet"),
                    (part::EYES, "Eyes"),
                    (part::FINGERS, "Fingers"),
                ] {
                    let mut on = *parts & bit != 0;
                    if ui.checkbox(&mut on, label).changed() {
                        *parts ^= bit;
                    }
                }
                ui.checkbox(lower, "Lower the arms from a T-pose").on_hover_text("The upper arms' Z controls start turned so the arms hang 70 degrees below level.");
            }
        }
        ui.separator();
        if let Some(ok) = crate::modal::ok_cancel(ui, "OK") {
            answer = Some(ok);
        }
    });
    match answer {
        Some(true) => match dialog {
            Dialog::Settings(d) => accept(s, &d),
            Dialog::Pose { parts, lower } => {
                if parts != 0 {
                    add_pose_controls(s, parts, lower);
                }
            }
        },
        Some(false) => {}
        None if open => s.model_dialog = Some(dialog),
        None => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder() -> PathBuf {
        let p = std::env::temp_dir().join(format!("wavy_modelcmds_{}", std::process::id()));
        std::fs::create_dir_all(&p).unwrap();
        p
    }

    /// Written once: the tests run side by side, and a file half written over
    /// is a model with no parts.
    fn box_file() -> PathBuf {
        static MADE: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
        MADE.get_or_init(|| {
            let p = folder().join("box.obj");
            std::fs::write(&p, "v -1 -1 0\nv 1 -1 0\nv 1 1 0\nv -1 1 0\nf 1 2 3 4\n").unwrap();
            p
        })
        .clone()
    }

    #[test]
    fn a_model_is_added_and_its_settings_changed() {
        let mut s = State::for_tests();
        let at = add_model(&mut s, &box_file()).expect("added");
        assert_eq!(at, 0);
        let l = &s.scene.layers[0];
        assert!(l.kind == "model" && l.three_d && l.name == "box");
        assert_eq!(s.chosen, Some(0));
        assert!(add_model(&mut s, &folder().join("nothing.obj")).is_err());
        assert!(set_model_settings(&mut s, &[("size", Json::Double(123.0))]));
        assert!(!set_model_settings(&mut s, &[("size", Json::Integer(123))]), "as it is already");
        assert_eq!(model::setting(&s.scene.layers[0], "size"), 123.0);
        // The dialog's OK with nothing touched changes nothing.
        open_settings(&mut s);
        let Some(Dialog::Settings(d)) = s.model_dialog.take() else { panic!("opens") };
        accept(&mut s, &d);
        assert_eq!(s.status, "The 3D model's settings are as they were.");
        // Saved and opened again, it is the model it was.
        let text = wavy_core::project::write_project(&s.scene, false);
        let read = wavy_core::project::read_project(&text).expect("a project with a model opens");
        let l = &read.layers[0];
        assert!(l.kind == "model" && l.three_d && model::setting(l, "size") == 123.0);
        // A part hidden by name, and the rest drawn as a matte.
        let mut d = (*d).clone();
        d.hidden = vec!["Plain".into()];
        d.part_matte = true;
        accept(&mut s, &d);
        let l = &s.scene.layers[0];
        assert_eq!(model::parts_shown(l, &model::model_mesh(&l.path.to_str())), [false]);
        assert!(model::part_matte(l));
    }

    #[test]
    fn sliders_and_pose_controls_want_a_model() {
        let mut s = State::for_tests();
        assert_eq!(add_sliders(&mut s), 0);
        assert_eq!(s.status, NONE_CHOSEN);
        add_model(&mut s, &box_file()).expect("added");
        assert_eq!(add_sliders(&mut s), 0, "a box has nothing to slide");
        assert_eq!(add_pose_controls(&mut s, part::HEAD, true), 0);
        assert!(s.status.starts_with("This model has no bones"), "{}", s.status);
    }
}
