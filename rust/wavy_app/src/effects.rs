//! The effects' settings in Effect Setting (main.cpp's buildPackGroup,
//! applyEffect, deleteEffect): the lines under each effect's heading
//! (effectsetting.rs) as the pack describes them -- a slider with its
//! keyframe icon (animated, it takes a key at the playhead in the curve
//! "effect/parameter"), a switch, a list of choices, a colour, a point, a
//! layer or a mask to read; the three built-in halos as their strengths --
//! and putting effects on, resetting and removing them, and the Effects list.

use std::ffi::CStr;
use std::os::raw::c_char;
use std::sync::Arc;

use eframe::egui::{self, RichText};
use wavy_core::project::frame::Frames;
use wavy_core::project::settings::{self, Kind};
use wavy_core::project::{Json, Layer, Object, Property, Wtf8};
use wavy_ofx::ControlKind;
use wavy_render::packs::{self, PackEffect};
use wavy_sdk::*;

use crate::app::State;
use crate::keying;
use crate::params::{self, rows, Num};
use crate::settingrows::{self, Row};
use crate::theme;
use crate::touch::small::Held as _;

pub(crate) fn text(p: *const c_char) -> String {
    if p.is_null() {
        return String::new();
    }
    // SAFETY: a pack's description, its strings its own statics.
    unsafe { CStr::from_ptr(p) }.to_string_lossy().into_owned()
}

/// packCurveId.
pub(crate) fn curve_id(effect: &str, parameter: &str) -> Wtf8 {
    Wtf8::from(format!("{effect}/{parameter}"))
}

/// userEffectsFolder: where the person's own effects written as text are --
/// where WAVY_EFFECTS_FOLDER says (the self-tests, a shared folder of
/// effects), else Documents/Wavy-Flo/Effects.
pub(crate) fn user_effects_folder() -> std::path::PathBuf {
    if let Some(elsewhere) = std::env::var_os("WAVY_EFFECTS_FOLDER").filter(|v| !v.is_empty()) {
        return std::path::PathBuf::from(elsewhere);
    }
    std::path::PathBuf::from(wavy_script::paths::documents()).join("Wavy-Flo").join("Effects")
}

/// The settings under an effect's heading (effectsetting.rs).
pub(crate) fn body(ui: &mut egui::Ui, s: &mut State, li: usize, name: &str) {
    if !settings::of(settings::kind_of(name)).is_empty() {
        settingrows::own(ui, s, li, name);
    } else {
        let packs = packs::program_packs(None);
        match (packs.effect(name), crate::ofxhost::entry(name)) {
            (Some(e), _) => pack_settings(ui, s, li, e),
            (None, Some(e)) => crate::ofxhost::settings(ui, s, li, name, &e),
            (None, None) => {
                let loading = crate::ofxhost::plugins().is_none();
                rows::note(ui, if loading { "OpenFX plug-ins are still loading, or are not loaded." } else { "This effect is not here: its pack or its OpenFX plug-in is missing." });
                return;
            }
        }
    }
    // Text Along Path sets the letters down: there is no picture before it to
    // let through.
    if name != wavy_render::textpath::ID {
        settingrows::compositing(ui, s, li, name);
    }
}

/// What the Effects list holds under each category: each effect's label
/// and what it is put on as (refillEffectBrowser): what Wavy-Flo draws
/// itself, then every pack's effect filed under its category, the
/// Expression Controls, and the OpenFX plug-ins under their groups.
pub(crate) fn browser_categories() -> Vec<(String, Vec<(String, String)>)> {
    let own = |names: &[&str]| names.iter().map(|n| (n.to_string(), n.to_string())).collect::<Vec<_>>();
    let mut categories: Vec<(String, Vec<(String, String)>)> = vec![
        ("Blur & Sharpen".into(), own(&["Gaussian Blur"])),
        ("Color Correction".into(), Vec::new()),
        ("Stylize".into(), own(&["Glow", "Drop Shadow", "Stroke"])),
        ("Noise & Distort".into(), Vec::new()),
        ("Transition".into(), Vec::new()),
        ("Generate".into(), own(&["Fill", "Gradient"])),
    ];
    let file = |categories: &mut Vec<(String, Vec<(String, String)>)>, category: &str, label: String, name: String| match categories.iter_mut().find(|c| c.0 == category) {
        Some(c) => c.1.push((label, name)),
        None => categories.push((category.to_string(), vec![(label, name)])),
    };
    let packs = packs::program_packs(None);
    for e in packs.effects.iter().filter(|e| e.legacy.is_none()) {
        let category = if e.category.is_empty() { "Other" } else { e.category.as_str() };
        file(&mut categories, category, e.name.clone(), e.id.clone());
    }
    for kind in control_kinds() {
        file(&mut categories, "Expression Controls", wavy_core::edit::expression_control_label(kind).to_string(), format!("{CONTROL}{kind}"));
    }
    // The older single-effect plug-ins, in a group of their own.
    for e in packs.effects.iter().filter(|e| e.legacy.is_some()) {
        file(&mut categories, wavy_render::legacy::CATEGORY, e.name.clone(), e.id.clone());
    }
    if let Some(p) = crate::ofxhost::plugins() {
        for e in p.entries() {
            let group = if e.group.trim().is_empty() { "OpenFX".to_string() } else { format!("OpenFX \u{00B7} {}", e.group.trim()) };
            file(&mut categories, &group, e.name.clone(), e.name.clone());
        }
    }
    categories.retain(|c| !c.1.is_empty());
    categories
}

/// The Effect menu's own part: every category a submenu of its effects by
/// name, the OpenFX plug-ins' groups together in one.
pub(crate) fn category_menus(ui: &mut egui::Ui, s: &mut State) {
    const HOSTED: &str = "OpenFX";
    let list = |ui: &mut egui::Ui, s: &mut State, effects: &mut Vec<(String, String)>| {
        ui.set_min_width(200.0);
        effects.sort_by_key(|e| e.0.to_lowercase());
        crate::menus::menu_scroll(ui).show(ui, |ui| {
            let chosen = s.chosen.is_some_and(|i| i < s.scene.layers.len());
            for (label, id) in effects.iter() {
                if ui.add_enabled(chosen, egui::Button::new(label)).on_disabled_hover_text("Select a layer to put it on.").clicked() {
                    put_from_list(s, id);
                    ui.close();
                }
            }
        });
    };
    let (mut hosted, own): (Vec<_>, Vec<_>) = browser_categories().into_iter().partition(|c| c.0.starts_with(HOSTED));
    for (category, mut effects) in own {
        ui.menu_button(category, |ui| list(ui, s, &mut effects));
    }
    if !hosted.is_empty() {
        ui.menu_button(HOSTED, |ui| {
            for (category, effects) in &mut hosted {
                let name = category.strip_prefix(HOSTED).unwrap_or(category).trim_start_matches([' ', '\u{00B7}']);
                ui.menu_button(if name.is_empty() { "Other" } else { name }, |ui| list(ui, s, effects));
            }
        });
    }
}

/// What an Expression Control is listed as: this, then its kind.
const CONTROL: &str = "@control:";

/// The kinds of Expression Control the Effects list holds: a Layer Control
/// is not among them.
fn control_kinds() -> impl Iterator<Item = &'static str> {
    wavy_core::edit::EXPRESSION_CONTROL_KINDS.into_iter().filter(|&k| k != "layer")
}

/// Whether what the list holds by this name is an Expression Control.
pub(crate) fn is_control(name: &str) -> bool {
    name.starts_with(CONTROL)
}

/// An effect from the list put on every layer picked, one step (applyEffect):
/// an Expression Control added as one, Text Animation only on text. Whether it
/// went on any.
pub(crate) fn put_from_list(s: &mut State, name: &str) -> bool {
    let Some(li) = s.chosen.filter(|&i| i < s.scene.layers.len()) else {
        s.status = "Select a layer to put the effect on.".into();
        return false;
    };
    let onto = if s.picked.len() > 1 { s.targets() } else { vec![li] };
    let changes = s.changes;
    match name.strip_prefix(CONTROL) {
        Some(kind) => crate::exprcontrols::add_to(s, &onto, kind),
        None => apply(s, &onto, name),
    }
    let put = s.changes != changes;
    if put {
        crate::quickeffects::used(&format!("{}{name}", crate::keymap::EFFECT));
    }
    put
}

/// Other names an effect is looked for by -- the ones motion designers know
/// it by from other programs, and plain words -- where Wavy-Flo's own name
/// differs: the effect by its name or its id, then what else it is called.
const ALSO_CALLED: &[(&str, &[&str])] = &[
    ("Fractal Noise", &["Turbulent Noise", "Perlin Noise", "Clouds", "Smoke Noise"]),
    ("Turbulent Displace", &["Displacement", "Noise Displace", "Wobble", "Warp Noise"]),
    ("Gradient Ramp", &["Ramp", "Gradient Overlay", "Gradient Fill", "Linear Gradient", "Radial Gradient", "Multi Gradient"]),
    ("Flow Gradient", &["Mesh Gradient", "Fluid Gradient", "Liquid Gradient", "Animated Gradient", "Moving Gradient", "Paper Cut", "Contour Lines", "Topographic Lines", "Marble", "Silk"]),
    ("Advanced Glow", &["Glow", "Bloom", "Neon Glow", "Light Glow"]),
    ("Turbulent Noise", &["Fractal Noise", "Perlin Noise", "Clouds", "Smoke Noise"]),
    ("Displacement Map", &["Turbulent Displace", "Noise Displace", "Wobble", "Warp Noise"]),
    ("displaceByLayer", &["Displacement Map", "Displace", "Map Displace"]),
    ("Gradient", &["Gradient Ramp", "Ramp", "Linear Gradient", "Radial Gradient"]),
    ("fourColorGradient", &["4-Color Gradient", "Four Color Gradient"]),
    ("Gradient Map", &["Colorama", "Tritone", "Color Map"]),
    ("Color Cycle", &["Colorama", "Hue Cycle"]),
    ("Gaussian Blur", &["Fast Blur", "Box Blur", "Fast Box Blur", "Blur"]),
    ("Tile Repeat", &["Motion Tile", "Tile", "Repeat Tile"]),
    ("Time Trails", &["Echo", "Trails", "Ghosting"]),
    ("Pixelate", &["Mosaic"]),
    ("Ragged Edges", &["Roughen Edges"]),
    ("Pulse Rings", &["Radio Waves", "Ripple Rings"]),
    ("Cells", &["Cell Pattern", "Voronoi"]),
    ("Light Sweep", &["Shine", "Light Sweep"]),
    ("Light Rays", &["God Rays", "Volumetric Light", "Light Burst", "Shine"]),
    ("Zoom Blur", &["Radial Blur"]),
    ("spinBlur", &["Radial Blur", "Spin Blur"]),
    ("Directional Blur", &["Motion Blur"]),
    ("lensBlur", &["Camera Lens Blur", "Bokeh Blur", "Lens Blur"]),
    ("HSL", &["Hue/Saturation", "Hue Saturation"]),
    ("Channel Shuffle", &["Invert", "Shift Channels", "Channel Mixer"]),
    ("Brightness & Contrast", &["Brightness Contrast"]),
    ("Black & White", &["Black and White", "Grayscale", "Greyscale", "Desaturate"]),
    ("Three-Way Color Corrector", &["Color Wheels", "Lift Gamma Gain"]),
    ("Emboss", &["Color Emboss"]),
    ("Erode & Dilate", &["Minimax", "Simple Choker", "Choke"]),
    ("matteChoker", &["Matte Choker"]),
    ("Flood Fill", &["Paint Bucket"]),
    ("Bevel Edges", &["Bevel Alpha", "Bevel and Emboss"]),
    ("Fill", &["Color Overlay", "Solid Color"]),
    ("Stroke", &["Outline"]),
    ("Glow", &["Bloom"]),
    ("Soft Bloom", &["Glow", "Bloom"]),
    ("Wave Warp", &["Wave", "Wavy"]),
    ("Twirl", &["Swirl", "Twist"]),
    ("Bulge", &["Bloat", "Pinch"]),
    ("Polar Coordinates", &["Polar"]),
    ("gridWarp", &["Mesh Warp", "Grid Warp"]),
    ("cornerPin", &["Corner Pin"]),
    ("Glitch", &["Digital Glitch", "Data Glitch"]),
    ("Shake", &["Camera Shake", "Wiggle"]),
    ("Audio Visualizer", &["Audio Spectrum", "Audio Waveform", "Equalizer", "Spectrum"]),
    ("Lightning Bolt", &["Advanced Lightning", "Lightning"]),
    ("Laser Beam", &["Beam"]),
    ("lensFlare", &["Lens Flare", "Optical Flare"]),
    ("Posterize Time", &["Frame Rate", "Stutter", "Choppy"]),
    ("Film Grain", &["Add Grain", "Grain"]),
    ("Scanlines", &["Venetian Blinds", "Lines"]),
    ("Halftone", &["Color Halftone", "Dots"]),
    ("Find Edges", &["Edge Detect"]),
    ("Shards", &["Shatter"]),
    ("Dust Away", &["Disintegrate", "Dissolve"]),
    ("RGB Split", &["Chromatic Aberration", "RGB Shift", "Channel Shift"]),
    ("Chromatic Aberration", &["RGB Split", "Prism"]),
    ("Kaleidoscope", &["Kaleida", "Mirror Tile"]),
    ("Pixel Sort", &["Pixel Sorter"]),
    ("Sharpen", &["Unsharp Mask"]),
    ("Cinematic Bars", &["Letterbox", "Black Bars", "Widescreen", "Pillarbox", "Cinemascope", "Movie Bars"]),
    ("Deep Glow", &["Glow", "Bloom", "Neon Glow", "Light Glow"]),
    ("Card Flip", &["Card Wipe"]),
    ("Radial Wipe", &["Clock Wipe"]),
    ("Star Glints", &["Starglow", "Star Filter", "Cross Glint"]),
    ("Edge Runner", &["Vegas"]),
    ("Doodle Fill", &["Scribble"]),
    ("Lamp Shadow", &["Radial Shadow"]),
    ("Matte from Layer", &["Set Matte"]),
    ("Screen Key", &["Keylight", "Green Screen"]),
    ("Chroma Key", &["Linear Color Key", "Color Key", "Green Screen"]),
    ("Spill Remover", &["Spill Suppressor", "Despill"]),
    ("Remove Noise", &["Remove Grain", "Denoise"]),
    ("Star Field", &["Star Burst", "Warp Speed"]),
    ("Ball Grid", &["Ball Action", "CC Ball Action"]),
    ("Strobe", &["Strobe Light"]),
    ("Pixel Scatter", &["Scatter"]),
    ("Time Displace", &["Time Displacement"]),
    ("Pixel Motion Blur", &["Force Motion Blur", "CC Force Motion Blur"]),
];

/// What else an effect is called, by its name or its id.
pub(crate) fn also_called(label: &str, id: &str) -> Vec<&'static str> {
    ALSO_CALLED.iter().filter(|(who, _)| *who == label || *who == id).flat_map(|(_, names)| names.iter().copied()).collect()
}

/// Whether an effect is one a search for `wanted` (in lower case) finds: by
/// its name, its category, or another name it is known by.
pub(crate) fn found(wanted: &str, category: &str, label: &str, id: &str) -> bool {
    let has = |words: &str| words.to_lowercase().contains(wanted);
    wanted.is_empty() || has(label) || has(category) || also_called(label, id).into_iter().any(has)
}

/// The Effects panel (the Qt Effects list): every effect under its
/// category, a search that narrows them, a double-click putting one on the
/// chosen layer, a right-click its menu; New Effect... beneath, and the
/// effects that did not load, with why.
///
/// On a phone one touch is enough. Its settings come up a moment after it: the second touch
/// of someone who is used to two falls on the list still, not on what is there instead.
pub fn browser(ui: &mut egui::Ui, s: &mut State) {
    const SECOND: f64 = 0.3;
    let settings = |a: &crate::app::WindowAsk| matches!(a, crate::app::WindowAsk::Show(crate::app::Tab::Controls));
    let small = crate::touch::small::now();
    let touched = egui::Id::unique("effects list touched");
    let now = ui.input(|i| i.time);
    let mut waits: Option<(String, f64)> = ui.data(|d| d.get_temp(touched));
    let search = egui::Id::unique("effects list search");
    let mut query: String = ui.data_mut(|d| d.get_temp(search).unwrap_or_default());
    ui.horizontal(|ui| {
        // The field's clear button.
        let width = ui.available_width() - if query.is_empty() { 0.0 } else { 20.0 + ui.spacing().item_spacing.x };
        ui.add(crate::touch::small::level(egui::TextEdit::singleline(&mut query).hint_text("Search effects\u{2026}").desired_width(width)));
        if !query.is_empty() && ui.add(egui::Button::new("\u{00d7}").frame(false).min_size(egui::vec2(20.0, 18.0))).on_hover_text("Clear").clicked() {
            query.clear();
        }
    });
    ui.data_mut(|d| d.insert_temp(search, query.clone()));
    let wanted = query.trim().to_lowercase();
    let categories = browser_categories();
    let packs = packs::program_packs(None);
    let foot = 30.0;
    egui::ScrollArea::vertical().auto_shrink([false, false]).max_height((ui.available_height() - foot).max(40.0)).show(ui, |ui| {
        for (category, effects) in &categories {
            let matching: Vec<&(String, String)> = effects.iter().filter(|(label, name)| found(&wanted, category, label, name)).collect();
            if matching.is_empty() {
                continue;
            }
            // A search opens every category it finds something in, under its
            // own state: cleared, the categories are as they were left.
            let header = egui::CollapsingHeader::new(category.as_str());
            let header = if wanted.is_empty() {
                header.id_salt(("effects list", category.as_str()))
            } else {
                header.id_salt(("effects search", category.as_str())).open(Some(true))
            };
            let shown = header.show(ui, |ui| {
                for (label, name) in matching {
                    let text_file = packs.effect(name).filter(|e| e.text.is_some()).map(|e| e.file.clone());
                    let mut tip = format!("{} to apply {label}", if small { "Touch" } else { "Double-click" });
                    let also = also_called(label, name);
                    if !also.is_empty() {
                        tip += &format!("\nAlso known as {}", also.join(", "));
                    }
                    if let Some(f) = &text_file {
                        tip += &format!("\n{}\nRight-click to {}", f.display(), if crate::effecteditor::is_users_own(f) { "edit it" } else { "read it, or make a copy of your own" });
                    }
                    let row = ui.selectable_label(waits.as_ref().is_some_and(|w| w.0 == *name), label.as_str()).on_hover_text(tip);
                    if small && row.clicked() && waits.is_none() {
                        if put_from_list(s, name) {
                            s.window_asks.retain(|a| !settings(a));
                            waits = Some((name.clone(), now));
                        }
                    } else if !small && row.double_clicked() {
                        put_from_list(s, name);
                    }
                    row.held_menu(|ui| {
                        if ui.add_enabled(s.chosen.is_some(), egui::Button::new("Apply to Selected Layer")).clicked() {
                            put_from_list(s, name);
                        }
                        if crate::owndefaults::has(name) && ui.button("Remove Own Default").on_hover_text("A new one starts as Wavy-Flo has it again").clicked() {
                            crate::owndefaults::forget(s, name);
                        }
                        if let Some(f) = &text_file {
                            ui.separator();
                            if crate::effecteditor::is_users_own(f) {
                                if ui.button("Edit Effect...").clicked() {
                                    crate::effecteditor::open(s, f);
                                }
                            } else {
                                if ui.button("View Effect...").clicked() {
                                    crate::effecteditor::open(s, f);
                                }
                                if ui.button("Duplicate to My Effects...").clicked() {
                                    crate::effecteditor::duplicate(s, f);
                                }
                            }
                            if ui.button(crate::effecteditor::SHOW).clicked() {
                                crate::effecteditor::reveal(f);
                            }
                        }
                        ui.separator();
                        if ui.button("New Effect...").clicked() {
                            crate::effecteditor::create_new(s, category);
                        }
                    });
                }
            });
            shown.header_response.held_menu(|ui| {
                if ui.button("New Effect...").clicked() {
                    crate::effecteditor::create_new(s, category);
                }
            });
        }
    });
    if let Some((name, since)) = waits {
        if now - since < SECOND {
            ui.data_mut(|d| d.insert_temp(touched, (name, since)));
            ui.ctx().request_repaint();
        } else {
            ui.data_mut(|d| d.remove::<(String, f64)>(touched));
            // (Not where the list was left meanwhile, and is seen again only now.)
            if now - since < 4.0 * SECOND {
                s.window_asks.push(crate::app::WindowAsk::Show(crate::app::Tab::Controls));
            }
        }
    }
    ui.horizontal(|ui| {
        if ui
            .button("New Effect...")
            .on_hover_text("Write an effect of your own: its controls and a shader, in one text file. Wavy-Flo runs it on the graphics card, and on every core of the processor where there is none.")
            .clicked()
        {
            crate::effecteditor::create_new(s, "");
        }
        let problems = &packs.text_problems;
        if !problems.is_empty() {
            let why: Vec<String> = problems.iter().map(|(f, w)| format!("{}: {w}", f.file_name().map_or_else(String::new, |n| n.to_string_lossy().into_owned()))).collect();
            let button = egui::Button::new(RichText::new(format!("\u{26A0} {} not loaded", problems.len())).color(egui::Color32::from_rgb(0xFF, 0xB4, 0x54))).frame(false);
            if ui.add(button).on_hover_text(why.join("\n")).clicked() {
                s.effect_editor.problems_shown();
            }
        }
    });
}

/// setPackEffectData: an effect's data kept with the layer, as base64 text
/// (none: taken away).
pub(crate) fn set_pack_data(l: &mut Layer, effect: &str, id: &str, bytes: &[u8]) {
    let mut settings = l.surface_effects.get(effect).and_then(Json::as_object).cloned().unwrap_or_else(Object::new);
    if bytes.is_empty() {
        settings.remove(id);
    } else {
        settings.insert(id, Json::String(Wtf8::from(crate::import::base64_encode(bytes).as_str())));
    }
    l.surface_effects.insert(effect, Json::Object(settings));
}

/// pressEffectButton: the effect told its button was pressed, with the
/// picture going into it drawn from the Main (or the group) the layer is
/// seen in; the data it hands back kept on the layer, one step to undo.
/// Whether it was done.
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn press_pack_button(s: &mut State, li: usize, e: &PackEffect, button: &str) -> bool {
    let p = prepare_press(s, li, e, button);
    let (result, reply) = packs::press_with_values(e, button, &p.owner, &p.values, p.t, p.picture.as_ref().map(|(px, w, h)| (px.as_slice(), *w, *h)), &p.note);
    finish_press(s, &p.held, e, result, reply)
}

/// What pressing an effect's button is handed, read from the project on
/// the window's thread: the layer as it is, its values at the playhead, the
/// picture going into the effect and what was said of it.
struct PressInput {
    held: Wtf8,
    owner: Arc<Layer>,
    values: Vec<f32>,
    t: f64,
    picture: Option<(Vec<f32>, usize, usize)>,
    note: String,
}

fn prepare_press(s: &mut State, li: usize, e: &PackEffect, _button: &str) -> PressInput {
    let held = s.scene.layers[li].id.clone();
    let frame = s.scene.frame;
    let t = frame - s.scene.layers[li].start;
    let shown = if s.group.is_empty() { s.scene.clone() } else { wavy_core::edit::composition_scene(&s.scene, &s.group) };
    let (picture, note) = match shown.layers.iter().position(|l| l.id == held) {
        Some(index) => s.renderer_ready().effect_input(&shown, index, &e.id, frame),
        None => (None, "no frame (the layer is gone)".to_string()),
    };
    let owner = s.scene.layers[li].clone();
    let values = packs::values(&owner, e, &Frames::new(&s.scene), li, t);
    PressInput { held, owner, values, t, picture, note }
}

/// What the effect handed back kept on its layer (found again by its id),
/// one step to undo; what it said shown. Whether it was done.
fn finish_press(s: &mut State, held: &Wtf8, e: &PackEffect, result: i32, reply: packs::Pressed) -> bool {
    if result != 0 {
        if !reply.message.is_empty() {
            rfd::MessageDialog::new().set_title(&e.name).set_level(rfd::MessageLevel::Warning).set_description(&reply.message).show();
        }
        return false;
    }
    if !reply.message.is_empty() {
        s.status = reply.message.clone();
    }
    let changed: Vec<(String, Vec<u8>)> = reply.changed.into_iter().filter(|(id, _)| e.data_ids.contains(id)).collect();
    if changed.is_empty() {
        return true;
    }
    let Some(li) = s.scene.layers.iter().position(|l| l.id == *held) else {
        s.status = format!("{}: the layer is gone, nothing was kept.", e.name);
        return false;
    };
    let effect = e.id.clone();
    s.change(|scene| {
        let l = Arc::make_mut(&mut scene.layers[li]);
        for (id, bytes) in &changed {
            set_pack_data(l, &effect, id, bytes);
        }
    });
    if reply.message.is_empty() {
        s.status = format!("{}: applied.", e.name);
    }
    true
}

/// An effect's button being pressed on a thread of its own: the effect may
/// keep a window open for as long as someone works in it, and Wavy-Flo's
/// stays drawn meanwhile, waiting -- nothing can change underneath what the
/// effect is going to hand back.
pub struct Pressing {
    effect: String,
    held: Wtf8,
    done: std::sync::mpsc::Receiver<(i32, packs::Pressed)>,
}

/// pressEffectButton from Effect Controls: the button pressed on a thread of
/// its own while a window says so.
pub(crate) fn start_pack_button(s: &mut State, li: usize, e: &PackEffect, button: &str) {
    if s.pressing.is_some() {
        return;
    }
    let input = prepare_press(s, li, e, button);
    let packs = packs::program_packs(None);
    let (effect, button) = (e.id.clone(), button.to_string());
    let (tx, rx) = std::sync::mpsc::channel();
    let held = input.held.clone();
    let started = std::thread::Builder::new().name("effect button".into()).spawn({
        let effect = effect.clone();
        move || {
            let outcome = match packs.effect(&effect) {
                Some(e) => {
                    let picture = input.picture.as_ref().map(|(px, w, h)| (px.as_slice(), *w, *h));
                    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| packs::press_with_values(e, &button, &input.owner, &input.values, input.t, picture, &input.note)))
                        .unwrap_or_else(|_| (-1, packs::Pressed { message: format!("{}: the button failed.", e.name), ..Default::default() }))
                }
                None => (-1, packs::Pressed { message: "The effect is no longer loaded.".into(), ..Default::default() }),
            };
            let _ = tx.send(outcome);
        }
    });
    if started.is_ok() {
        s.pressing = Some(Pressing { effect, held, done: rx });
    }
}

/// While a button is being pressed: the window saying so, over everything
/// else, until the effect hands back what it did.
pub(crate) fn pressing_frame(ctx: &egui::Context, s: &mut State) {
    let Some(p) = &s.pressing else { return };
    let packs = packs::program_packs(None);
    let name = packs.effect(&p.effect).map_or(p.effect.clone(), |e| e.name.clone());
    match p.done.try_recv() {
        Ok((result, reply)) => {
            let Some(p) = s.pressing.take() else { return };
            match packs.effect(&p.effect) {
                Some(e) => {
                    finish_press(s, &p.held, e, result, reply);
                }
                None => s.status = format!("{name}: the effect is no longer loaded."),
            }
        }
        Err(std::sync::mpsc::TryRecvError::Disconnected) => {
            s.pressing = None;
            s.status = format!("{name}: the button failed.");
        }
        Err(std::sync::mpsc::TryRecvError::Empty) => {
            egui::Modal::new(egui::Id::unique("effect button working")).show(ctx, |ui| {
                ui.set_min_width(360.0);
                ui.label(RichText::new(&name).strong());
                ui.label(format!("{name} is working in its own window.\nApply or Cancel there to come back to Wavy-Flo."));
            });
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
        }
    }
}

/// Apply Last Effect: an effect put on every layer picked, by the name the
/// project keeps.
pub(crate) fn apply_to_picked(s: &mut State, name: &str) {
    let onto = if s.picked.len() > 1 { s.targets() } else { s.chosen.into_iter().collect() };
    apply(s, &onto, name);
}

/// An effect put on the layer by the name the project keeps.
pub(crate) fn apply_named(s: &mut State, li: usize, name: &str) {
    apply(s, &[li], name);
}

/// A setting as Effect Controls shows it (`shown`).
pub(crate) fn shown_setting(s: &State, li: usize, effect: &str, id: &str, initial: f64) -> f64 {
    shown(s, li, effect, id, initial)
}

/// A setting set as Effect Controls sets it (`set`).
pub(crate) fn set_setting(s: &mut State, li: usize, effect: &str, id: &str, value: Json) {
    set(s, li, effect, id, value);
}

/// applyEffect, on each of the layers `onto`, one step. A layer that has the effect is
/// given another of it, as in After Effects -- save of those there is but one of.
fn apply(s: &mut State, onto: &[usize], name: &str) {
    let name = name.to_string();
    if onto.is_empty() {
        s.status = "Select a layer to put the effect on.".into();
        return;
    }
    let onto: Vec<usize> = onto.iter().copied().filter(|&i| s.scene.layers.get(i).is_some_and(|l| !l.is_structure() && (name != "Text-Animation" || onto.len() == 1 || l.kind == "text"))).collect();
    if onto.is_empty() {
        s.status = "A Layer Struktur draws nothing to put an effect on: select a layer inside it.".into();
        return;
    }
    let on: Vec<(usize, String)> = onto.iter().map(|&i| (i, wavy_core::edit::another_effect_name(&s.scene.layers[i], &name).unwrap_or_else(|| name.clone()))).collect();
    let own = crate::owndefaults::of(&name);
    s.change(|scene| {
        for (i, name) in &on {
            let l = Arc::make_mut(&mut scene.layers[*i]);
            let new = !wavy_core::edit::effect_present(l, name);
            apply_to(l, name);
            if let Some(own) = own.as_ref().filter(|_| new) {
                crate::owndefaults::put(l, own, name);
            }
        }
    });
    let own = if own.is_some() { ", as you saved it" } else { "" };
    s.status = match on.as_slice() {
        [(_, name)] => format!("Applied {}{own}", crate::effectsetting::title(name)),
        on => format!("Applied {} to {} layers{own}", crate::effectsetting::title(&name), on.len()),
    };
    // Picked, as After Effects picks the effect put on: its points show in the
    // viewer.
    if let Some((_, name)) = s.chosen.and_then(|li| on.iter().find(|(i, _)| *i == li)) {
        crate::effectsetting::pick(s, name);
    }
    s.last_effect = Some(name);
    // Effect Controls brought out, as applying an effect does in the Qt program.
    s.window_asks.push(crate::app::WindowAsk::Show(crate::app::Tab::Controls));
}

/// An effect put on a layer (applyEffect's change to it).
pub fn apply_to(l: &mut Layer, name: &str) {
    // An Expression Control is a value of the layer's, not a pass over its
    // pixels.
    if let Some(kind) = control_kinds().find(|k| wavy_core::edit::expression_control_label(k) == name) {
        wavy_core::edit::add_expression_control(l, kind, "");
        return;
    }
    let below = stacked_below(l, name);
    match name {
        "Gaussian Blur" => l.blur = 6.0,
        "Glow" => l.glow = 12.0,
        "Drop Shadow" => l.shadow = 8.0,
        "Text-Animation" => l.character_animation.insert("enabled", Json::Bool(true)),
        // Sway goes on as the Pin tool puts it on: ahead of the effects that
        // widen the picture, and with a Seed of its own, so layers given it
        // one after another do not all swing as one.
        "Sway" => {
            let seed = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.subsec_nanos() ^ (d.as_secs() as u32).rotate_left(7));
            crate::sway::apply_sway(l, seed);
            return;
        }
        // Another of a halo is as strong as a first one is put on.
        _ => {
            let begins = match settings::another(name) {
                Some(("Gaussian Blur", _)) => Some(("radius", 6.0)),
                Some(("Glow", _)) => Some(("radius", 12.0)),
                Some(("Drop Shadow", _)) => Some(("softness", 8.0)),
                _ => None,
            };
            if let Some((id, v)) = begins {
                settings::keep(l, name, id, Json::Double(v));
            }
        }
    }
    // An older plug-in has no strength of its own: its controls' starting
    // values are recorded, so the project keeps what it was run with.
    if let Some(e) = packs::program_packs(None).effect(name).filter(|e| e.legacy.is_some()) {
        wavy_render::legacy::fill_defaults(e, l);
    }
    if let Some(order) = below {
        l.effect_order = order;
    }
    l.applied_effects.insert(name, Json::Bool(true));
    l.hidden_effects.remove(name);
}

/// Where a new effect goes, as in After Effects: under the effects the layer
/// has, run after them and shown below them. The order they run in now
/// becomes the layer's own (none of them moves) with `name` at its end. None
/// where the layer has nothing for it to go under (its Text-Animation aside)
/// or has it already: the order stands as it is.
fn stacked_below(l: &Layer, name: &str) -> Option<Vec<Json>> {
    use wavy_core::edit::effect_present;
    if effect_present(l, name) {
        return None;
    }
    let has: Vec<String> = wavy_render::effects::effect_order(l).into_iter().filter(|n| effect_present(l, n)).collect();
    if !has.iter().any(|n| n != "Text-Animation") {
        return None;
    }
    Some(has.iter().map(String::as_str).chain([name]).map(|n| Json::String(Wtf8::from(n))).collect())
}

const BUILT_IN: [&str; 7] = ["Gaussian Blur", "Glow", "Drop Shadow", "Stroke", "Fill", "Gradient", "Text-Animation"];

/// What can be put on a layer as an effect: the built-in ones, every
/// pack's effect and every OpenFX plug-in loaded, by the name the project
/// keeps.
pub fn effect_names() -> Vec<String> {
    let mut names = own_effect_names();
    names.extend(control_kinds().map(|k| wavy_core::edit::expression_control_label(k).to_string()));
    if let Some(p) = crate::ofxhost::plugins() {
        names.extend(p.entries().iter().map(|e| e.name.clone()));
    }
    names
}

/// Which effect a script means (applyEffect): by the name the project keeps it
/// under, or as the Effects panel shows it, case aside; and so another of one, "Glow#2"
/// or "Glow 2".
pub fn effect_key(name: &str) -> Option<String> {
    named_effect(name).or_else(|| {
        let (first, nth) = settings::another(name).or_else(|| settings::shown_another(name))?;
        let first = named_effect(first).filter(|key| !wavy_core::edit::one_of_a_kind(key) && !control_kinds().any(|k| wavy_core::edit::expression_control_label(k) == *key))?;
        Some(settings::kept_as(&first, nth))
    })
}

fn named_effect(name: &str) -> Option<String> {
    let keys = effect_names();
    if let Some(key) = keys.iter().find(|k| *k == name) {
        return Some(key.clone());
    }
    let wanted = name.to_lowercase();
    let packs = packs::program_packs(None);
    keys.into_iter().find(|k| {
        let shown = match packs.effect(k) {
            _ if k == "Text-Animation" => "Text Animation".to_string(),
            Some(e) => e.name.clone(),
            None => k.clone(),
        };
        shown.to_lowercase() == wanted
    })
}

/// The built-in effects and the packs', by the name the project keeps.
pub(crate) fn own_effect_names() -> Vec<String> {
    let mut names: Vec<String> = BUILT_IN.iter().map(|n| n.to_string()).collect();
    names.extend(packs::program_packs(None).effects.iter().map(|e| e.id.clone()));
    names
}

/// Every effect as wavy.effects tells of it, as the Effects list files them
/// (main.cpp's effectInfo): name, label, category, kind, an OpenFX one's
/// identifier, and its parameters.
pub fn effect_info() -> Vec<wavy_script::V> {
    use wavy_script::V;
    let packs = packs::program_packs(None);
    let mut out = Vec::new();
    for (category, effects) in browser_categories() {
        for (label, listed) in effects {
            let control = listed.starts_with(CONTROL);
            let name = if control { label.clone() } else { listed };
            let mut fields = vec![("name", V::from(name.as_str())), ("label", V::from(label.as_str())), ("category", V::from(category.as_str()))];
            let mut params = Vec::new();
            if control {
                fields.push(("kind", V::from("control")));
            } else if let Some(e) = packs.effect(&name).filter(|e| e.legacy.is_some()) {
                fields.push(("kind", V::from("plugin")));
                params = plugin_params(e);
            } else if let Some(e) = packs.effect(&name) {
                fields.push(("kind", V::from("pack")));
                params = pack_params(e);
            } else if let Some(ofx) = crate::ofxhost::entry(&name) {
                fields.push(("kind", V::from("openfx")));
                fields.push(("plugin", V::from(ofx.identifier.as_str())));
                params = ofx_params(&ofx);
            } else {
                // Drawn by Wavy-Flo itself: their strength is a field of the
                // layer.
                fields.push(("kind", V::from("built-in")));
                let strength = match name.as_str() {
                    "Gaussian Blur" => Some(("blur", 6)),
                    "Glow" => Some(("glow", 12)),
                    "Drop Shadow" => Some(("shadow", 8)),
                    _ => None,
                };
                if let Some((field, initial)) = strength {
                    params.push(object(vec![("id", V::from(field)), ("label", V::from("Amount")), ("kind", V::from("number")), ("min", V::Int(0)), ("max", V::Int(1000)), ("default", V::Int(initial)), ("field", V::from(field))]));
                }
                params.extend(settings::of(&name).iter().filter(|set| !matches!(set.kind, Kind::Strength(_))).map(own_param));
            }
            fields.push(("params", V::List(params)));
            out.push(object(fields));
        }
    }
    out
}

/// A setting of an effect Wavy-Flo draws itself, as wavy.effects tells of it.
fn own_param(set: &settings::Setting) -> wavy_script::V {
    use wavy_script::V;
    let kind = match set.kind {
        Kind::Strength(_) | Kind::Number(..) => "number",
        Kind::Choice(_) => "choice",
        Kind::Switch => "switch",
        Kind::Colour => "color",
    };
    let default = match set.start {
        settings::Start::Colour(name) => V::from(name),
        start => V::Num(start.number()),
    };
    let mut fields = vec![
        ("id", V::from(set.id)),
        ("label", V::from(set.label)),
        ("kind", V::from(kind)),
        ("min", V::Num(0.0)),
        ("max", V::Num(set.kind.most())),
        ("default", default),
        ("animatable", V::Bool(true)),
    ];
    match set.kind {
        Kind::Choice(options) => fields.push(("choices", V::List(options.iter().map(|&o| V::from(o)).collect()))),
        Kind::Number(_, unit) => fields.push(("unit", V::from(unit))),
        _ => {}
    }
    object(fields)
}

/// An object of a script's, its keys in order as a QVariantMap holds them.
fn object(fields: Vec<(&str, wavy_script::V)>) -> wavy_script::V {
    let mut fields: Vec<(Wtf8, wavy_script::V)> = fields.into_iter().map(|(k, v)| (Wtf8::from(k), v)).collect();
    fields.sort_by(|a, b| a.0.utf16().cmp(&b.0.utf16()));
    wavy_script::V::Map(fields)
}

/// An older plug-in's controls, as wavy.effects tells of them.
fn plugin_params(e: &packs::PackEffect) -> Vec<wavy_script::V> {
    use wavy_script::V;
    const KINDS: [&str; 5] = ["", "number", "switch", "choice", "color"];
    packs::parameters(&e.api)
        .iter()
        .map(|p| {
            let kind = KINDS.get(p.kind as usize).map_or_else(|| p.kind.to_string(), |k| k.to_string());
            let mut fields = vec![
                ("id", V::from(text(p.id).as_str())),
                ("label", V::from(text(p.label).as_str())),
                ("kind", V::from(kind.as_str())),
                ("min", V::Num(f64::from(p.minimum))),
                ("max", V::Num(f64::from(p.maximum))),
                ("default", V::Num(f64::from(p.initial))),
                ("step", V::Num(f64::from(p.step))),
            ];
            if !p.choices.is_null() {
                fields.push(("choices", V::List(text(p.choices).split('\n').map(V::from).collect())));
            }
            object(fields)
        })
        .collect()
}

fn pack_params(e: &packs::PackEffect) -> Vec<wavy_script::V> {
    use wavy_script::V;
    const KINDS: [&str; 15] = ["", "number", "switch", "choice", "color", "curve", "data", "button", "group", "end of group", "layer", "mask", "point", "point3d", "gradient"];
    let numbers = |v: &[f32]| V::List(v.iter().map(|&x| V::Num(f64::from(x))).collect());
    packs::parameters(&e.api)
        .iter()
        .map(|p| {
            let default = match p.kind {
                wavy_sdk::WFX_GRADIENT => V::List(wavy_sdk::PLAIN_GRADIENT.iter().map(|s| numbers(&[s.at, s.rgba[0], s.rgba[1], s.rgba[2], s.rgba[3], s.mid])).collect()),
                WFX_COLOR => numbers(&p.initial_color),
                WFX_POINT => numbers(&p.initial_color[..2]),
                WFX_POINT_3D => numbers(&p.initial_color[..3]),
                _ => V::Num(f64::from(p.initial)),
            };
            let kind = KINDS.get(p.kind as usize).map_or_else(|| p.kind.to_string(), |k| k.to_string());
            let mut fields = vec![
                ("id", V::from(text(p.id).as_str())),
                ("label", V::from(text(p.label).as_str())),
                ("kind", V::from(kind.as_str())),
                ("min", V::Num(f64::from(p.minimum))),
                ("max", V::Num(f64::from(p.maximum))),
                ("default", default),
                ("step", V::Num(f64::from(p.step))),
                ("animatable", V::Bool(p.flags & WFX_PARAM_STILL == 0 && packs::parameter_floats(p) > 0)),
            ];
            if !p.choices.is_null() {
                fields.push(("choices", V::List(text(p.choices).split('\n').map(V::from).collect())));
            }
            if !p.unit.is_null() {
                fields.push(("unit", V::from(text(p.unit).as_str())));
            }
            if !p.section.is_null() {
                fields.push(("section", V::from(text(p.section).as_str())));
            }
            object(fields)
        })
        .collect()
}

fn ofx_params(e: &wavy_ofx::EffectEntry) -> Vec<wavy_script::V> {
    use wavy_script::V;
    const KINDS: [&str; 9] = ["number", "switch", "choice", "color", "text", "button", "group", "end of group", "input"];
    e.controls
        .iter()
        .map(|c| {
            let default = match c.kind {
                wavy_ofx::ControlKind::Colour => V::List(c.colour.iter().map(|&x| V::Num(x)).collect()),
                wavy_ofx::ControlKind::Text => V::from(c.text.as_str()),
                _ => V::Num(c.initial),
            };
            let mut fields = vec![
                ("id", V::from(c.id.as_str())),
                ("label", V::from(c.label.as_str())),
                ("kind", V::from(KINDS.get(c.kind as usize).copied().unwrap_or_default())),
                ("min", V::Num(c.minimum)),
                ("max", V::Num(c.maximum)),
                ("default", default),
                ("step", V::Num(c.step)),
            ];
            if c.kind == wavy_ofx::ControlKind::Choice {
                fields.push(("choices", V::List(c.choices.iter().map(|t| V::from(t.as_str())).collect())));
            }
            object(fields)
        })
        .collect()
}

/// deleteEffect.
pub(crate) fn delete(s: &mut State, li: usize, key: &str) {
    let key = key.to_string();
    s.change(|scene| {
        let l = Arc::make_mut(&mut scene.layers[li]);
        match key.as_str() {
            "Text-Animation" => clear_text_animation(l),
            // Every control, its curves with it.
            crate::effectsetting::CONTROLS => {
                for c in wavy_core::edit::expression_controls(l) {
                    wavy_core::edit::remove_expression_control(l, &c.uid);
                }
            }
            _ => {}
        }
        wavy_core::edit::remove_effect(l, &key);
    });
    s.status = format!("Removed {}", crate::effectsetting::title(&key));
}

/// Effects doubled on the layers they are on, each run straight after the one it is like
/// (Duplicate Effect), one step: the names the new ones are kept under, by their layer.
pub(crate) fn duplicate(s: &mut State, which: &[(usize, String)]) -> Vec<(usize, String)> {
    use wavy_core::edit;
    let title = crate::effectsetting::title;
    let which: Vec<&(usize, String)> = which.iter().filter(|(li, name)| s.scene.layers.get(*li).is_some_and(|l| edit::effect_present(l, name))).collect();
    let can: Vec<&(usize, String)> = which.iter().copied().filter(|(li, name)| edit::another_effect_name(&s.scene.layers[*li], name).is_some()).collect();
    if can.is_empty() {
        if let Some((_, name)) = which.first() {
            s.status = format!("A layer has no more than one {}.", title(name));
        }
        return Vec::new();
    }
    let made: Vec<(usize, String)> = s.change(|scene| {
        let mut double = |(li, name): &(usize, String)| {
            let l = Arc::make_mut(&mut scene.layers[*li]);
            let order = wavy_render::effects::effect_order(l);
            edit::duplicate_effect(l, name, &order).map(|made| (*li, made))
        };
        can.iter().filter_map(|&which| double(which)).collect()
    });
    s.status = match (made.as_slice(), can.as_slice()) {
        ([(_, made)], [(_, name)]) => format!("Duplicated {} as {}.", title(name), title(made)),
        (made, _) => format!("Duplicated {} effects.", made.len()),
    };
    made
}

/// Copied effects put on a layer: those it has stay where they are among its effects, and
/// what is new on it runs after them, in the order it was copied in. How many went on.
pub(crate) fn paste_copies(l: &mut Layer, copies: &[wavy_core::edit::EffectCopy]) -> usize {
    let run = |l: &Layer| wavy_render::effects::effect_order(l).into_iter().filter(|n| wavy_core::edit::effect_present(l, n)).collect::<Vec<String>>();
    let mut order = run(l);
    let put: Vec<String> = copies.iter().filter_map(|c| wavy_core::edit::paste_effect_copy(l, c)).collect();
    let now = run(l);
    for name in put.iter().chain(&now) {
        if now.contains(name) && !order.contains(name) {
            order.push(name.clone());
        }
    }
    if order != now {
        l.effect_order = order.iter().map(|n| Json::String(Wtf8::from(n.as_str()))).collect();
    }
    put.len()
}

/// A Text Animation taken back to none: its settings, its two sliders and its
/// stack's curves.
fn clear_text_animation(l: &mut Layer) {
    l.character_animation = Object::new();
    l.p[6] = Property::with_base(100.0);
    l.p[7] = Property::default();
    wavy_core::edit::clear_text_animator_curves(l);
}

/// The effect's settings as they start -- the person's own default, where they saved one --,
/// their keys gone (a heading's Reset), one step.
pub(crate) fn reset(s: &mut State, li: usize, name: &str) {
    let name = name.to_string();
    let own = crate::owndefaults::of(&name);
    s.change(|scene| {
        let l = Arc::make_mut(&mut scene.layers[li]);
        match name.as_str() {
            "Text-Animation" => clear_text_animation(l),
            // Every control's value back to where a new one starts.
            crate::effectsetting::CONTROLS => {
                for c in wavy_core::edit::expression_controls(l) {
                    let kind = c.kind.to_str();
                    for (k, part) in wavy_core::edit::expression_control_parts(&kind).iter().enumerate() {
                        let Some(at) = l.find_extra(&wavy_core::edit::expression_control_curve(&c.uid, part)) else { continue };
                        if let Some(p) = l.at_mut(at) {
                            *p = Property::with_base(if kind == "color" && (k == 0 || k == 3) { 1.0 } else { 0.0 });
                        }
                    }
                }
            }
            // A halo back to nought, still on the layer.
            own if !settings::of(settings::kind_of(own)).is_empty() => {
                wavy_core::edit::remove_effect_curves(l, own);
                l.surface_effects.remove(own);
                for set in settings::of(settings::kind_of(own)) {
                    settings::keep(l, own, set.id, set.start.json());
                }
            }
            _ => {
                wavy_core::edit::remove_effect_curves(l, &name);
                if let Some(e) = crate::ofxhost::entry(&name) {
                    reset_ofx(l, &name, &e);
                } else if let Some(e) = packs::program_packs(None).effect(&name) {
                    reset_pack(l, e);
                }
            }
        }
        if let Some(own) = &own {
            crate::owndefaults::put(l, own, &name);
        }
    });
}

/// An OpenFX effect's values back where its controls start, its typed texts
/// forgotten; the layers it was given stay.
fn reset_ofx(l: &mut Layer, name: &str, e: &wavy_ofx::EffectEntry) {
    let mut kept = l.surface_effects.get(name).and_then(Json::as_object).cloned().unwrap_or_else(Object::new);
    for c in &e.controls {
        match c.kind {
            ControlKind::Toggle | ControlKind::Choice | ControlKind::Number => kept.insert(&c.id, Json::Double(c.initial)),
            ControlKind::Colour => kept.insert(&c.id, Json::String(Wtf8::from(colour_name(c.colour.map(|v| v as f32)).as_str()))),
            ControlKind::Text => {
                kept.remove(&c.id);
            }
            _ => {}
        }
    }
    kept.remove(settings::OPACITY);
    l.surface_effects.insert(name, Json::Object(kept));
}

/// A pack effect's settings as its description starts them.
fn reset_pack(l: &mut Layer, e: &PackEffect) {
    let mut kept = l.surface_effects.get(&e.id).and_then(Json::as_object).cloned().unwrap_or_else(Object::new);
    kept.remove(settings::OPACITY);
    // An older plug-in's controls go back to where they start.
    if e.legacy.is_some() {
        for p in packs::parameters(&e.api) {
            if let Some(value) = wavy_render::legacy::initial_value(p) {
                kept.insert(&text(p.id), value);
            }
        }
        l.surface_effects.insert(&e.id, Json::Object(kept));
        return;
    }
    for (index, p) in packs::parameters(&e.api).iter().enumerate() {
        let id = text(p.id);
        if matches!(p.kind, WFX_BUTTON | WFX_GROUP | WFX_GROUP_END) {
            continue;
        }
        if p.kind == WFX_DATA {
            kept.remove(&id);
            continue;
        }
        if p.kind == wavy_sdk::WFX_GRADIENT {
            kept.insert(&id, packs::gradient_json(&packs::default_gradient(e, index)));
            continue;
        }
        // The wipes' sliders are the layer's own properties.
        if let Some(slot) = packs::legacy_property(&e.id, &id) {
            l.p[slot] = Property::with_base(f64::from(p.initial));
            continue;
        }
        let value = match p.kind {
            WFX_COLOR => Json::String(Wtf8::from(colour_name(p.initial_color).as_str())),
            WFX_CURVE => Json::Array([0.0, 0.25, 0.5, 0.75, 1.0].into_iter().map(Json::Double).collect()),
            WFX_BOOL => Json::Bool(p.initial >= 0.5),
            WFX_CHOICE | WFX_LAYER | WFX_MASK => Json::Integer(f64::from(p.initial).round() as i64),
            WFX_POINT => Json::Array(p.initial_color[..2].iter().map(|&v| Json::Double(f64::from(v))).collect()),
            WFX_POINT_3D => Json::Array(p.initial_color[..3].iter().map(|&v| Json::Double(f64::from(v))).collect()),
            _ => Json::Double(f64::from(p.initial)),
        };
        kept.insert(&id, value);
        if matches!(p.kind, WFX_CHOICE | WFX_LAYER | WFX_MASK) {
            kept.remove(&format!("{id}/layer"));
        }
    }
    l.surface_effects.insert(&e.id, Json::Object(kept));
}

/// A colour named as QColor::name names it: #rrggbb, or #aarrggbb when not opaque.
pub(crate) fn colour_name(c: [f32; 4]) -> String {
    let b = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    if b(c[3]) == 255 {
        format!("#{:02x}{:02x}{:02x}", b(c[0]), b(c[1]), b(c[2]))
    } else {
        format!("#{:02x}{:02x}{:02x}{:02x}", b(c[3]), b(c[0]), b(c[1]), b(c[2]))
    }
}

/// What a control shows: the curve at the playhead when there is one, the
/// setting kept when there is not, the parameter's own when neither.
fn shown(s: &State, li: usize, effect: &str, id: &str, initial: f64) -> f64 {
    let l = &s.scene.layers[li];
    if let Some(c) = l.find_extra(&curve_id(effect, id)) {
        return Frames::new(&s.scene).value(li, c as i32, s.scene.frame - l.start);
    }
    match settings::kept(l, effect, id) {
        Some(Json::Bool(b)) => f64::from(u8::from(b)),
        Some(v) => v.to_double(initial),
        None => initial,
    }
}

/// packParameterSpin: the range, step and unit the effect declared, written
/// as After Effects writes an angle where it is one that turns.
pub(crate) fn number_spec<'a>(p: &Parameter, unit: &'a str) -> Num<'a> {
    let step = if p.step > 0.0 { f64::from(p.step) } else { 0.1 };
    let decimals = if p.step >= 1.0 { 0 } else if p.step >= 0.01 { 2 } else { 3 };
    let spec = Num::new(f64::from(p.minimum), f64::from(p.maximum)).step(step).decimals(decimals).suffix(unit);
    if is_turn(p, unit) {
        spec.angle()
    } else if unit.trim() == "\u{B0}" {
        // Degrees that are an amount keep one place, as an angle's do.
        spec.shown(1)
    } else {
        spec
    }
}

/// An angle that turns, "0x+0,0°": one the pack calls an angle, degrees that go
/// all the way round either way, or a number without a unit named an angle with
/// a whole turn of range. (A shutter's or a feather's degrees stay "°", as
/// After Effects writes them, and a speed in "°/s" is no angle.)
fn is_turn(p: &Parameter, unit: &str) -> bool {
    if p.flags & WFX_PARAM_ANGLE != 0 {
        return true;
    }
    let (min, max) = (f64::from(p.minimum), f64::from(p.maximum));
    match unit.trim() {
        "\u{B0}" | "deg" | "degrees" => Num::new(min, max).goes_round(),
        "" => {
            let title = text(p.label).to_lowercase();
            let id = text(p.id).to_lowercase();
            let named = ["angle", "rotation", "direction", "phase", "twist"].iter().any(|w| title.contains(w)) || ["angle", "rotation", "direction"].iter().any(|w| id.contains(w));
            named && max - min >= 360.0
        }
        _ => false,
    }
}

/// An older plug-in's number: three decimals unless it steps by whole ones,
/// turning like an angle where its name says it is one.
fn plugin_number<'a>(p: &Parameter) -> Num<'a> {
    let step = if p.step > 0.0 { f64::from(p.step) } else { 0.1 };
    let spec = Num::new(f64::from(p.minimum), f64::from(p.maximum)).step(step).decimals(if p.step >= 1.0 { 0 } else { 3 });
    let title = text(p.label).to_lowercase();
    let id = text(p.id).to_lowercase();
    let named = ["angle", "rotation", "direction"].iter().any(|w| title.contains(w)) || ["angle", "rotation"].iter().any(|w| id.contains(w));
    if p.flags & WFX_PARAM_ANGLE != 0 || (named && spec.max - spec.min >= 360.0) {
        spec.angle()
    } else {
        spec
    }
}

/// A point parameter's curve along one axis ("<effect>/<parameter>.x"), as
/// packs.rs reads it.
pub(crate) fn point_curve(effect: &str, id: &str, axis: usize) -> Wtf8 {
    curve_id(effect, &format!("{id}.{}", ['x', 'y', 'z'][axis.min(2)]))
}

/// A point parameter at the playhead: each axis's curve where it is keyed,
/// the setting kept where it is not, `initial` where there is neither.
pub(crate) fn point_now(s: &State, li: usize, effect: &str, id: &str, initial: &[f64]) -> Vec<f64> {
    let l = &s.scene.layers[li];
    let stored: Vec<f64> = l
        .surface_effects
        .get(effect)
        .and_then(Json::as_object)
        .and_then(|o| o.get(id))
        .and_then(Json::as_array)
        .map(|a| a.iter().map(|v| v.to_double(0.0)).collect())
        .unwrap_or_default();
    let frames = Frames::new(&s.scene);
    let t = s.scene.frame - l.start;
    (0..initial.len())
        .map(|k| match l.find_extra(&point_curve(effect, id, k)) {
            Some(c) => frames.value(li, c as i32, t),
            None => stored.get(k).copied().unwrap_or(initial[k]),
        })
        .collect()
}

/// A point set: a key at the playhead on every axis that is keyed, else
/// the setting kept (packs' setPoint). `keys`: it may be keyed.
pub(crate) fn set_point(s: &mut State, li: usize, effect: &str, id: &str, point: &[f64], keys: bool) {
    let t = s.scene.frame - s.scene.layers[li].start;
    // Key Every Change: its curves started from where it was.
    if keys && wavy_core::edit::key_every_change() && (0..point.len()).all(|k| s.scene.layers[li].find_extra(&point_curve(effect, id, k)).is_none()) {
        let was = point_now(s, li, effect, id, point);
        if was.iter().zip(point).any(|(a, b)| (a - b).abs() > 1e-9) {
            let l = Arc::make_mut(&mut s.scene.layers[li]);
            for (k, &v) in was.iter().enumerate() {
                l.add_extra(&point_curve(effect, id, k), v);
            }
            for k in 0..point.len() {
                if let Some(p) = l.find_extra(&point_curve(effect, id, k)).and_then(|c| l.at_mut(c)) {
                    let v = point[k];
                    p.keys.edit(|list| wavy_core::keys::set(list, t, v));
                }
            }
            s.mark();
            return;
        }
    }
    let l = Arc::make_mut(&mut s.scene.layers[li]);
    let curves: Vec<Option<usize>> = (0..point.len()).map(|k| l.find_extra(&point_curve(effect, id, k))).collect();
    if curves.iter().all(Option::is_none) {
        let mut settings = l.surface_effects.get(effect).and_then(Json::as_object).cloned().unwrap_or_else(Object::new);
        settings.insert(id, Json::Array(point.iter().map(|&v| Json::Double(v)).collect()));
        l.surface_effects.insert(effect, Json::Object(settings));
    } else {
        for (k, c) in curves.into_iter().enumerate() {
            if let Some(p) = c.and_then(|c| l.at_mut(c)) {
                keying::write(p, t, point[k]);
            }
        }
    }
    s.mark();
}

/// A setting set: a key at the playhead in its curve when it is animated,
/// else kept as it is.
fn set(s: &mut State, li: usize, effect: &str, id: &str, value: Json) {
    let t = s.scene.frame - s.scene.layers[li].start;
    let l = Arc::make_mut(&mut s.scene.layers[li]);
    if let (Some(c), Some(v)) = (l.find_extra(&curve_id(effect, id)), match &value {
        Json::Double(v) => Some(*v),
        Json::Integer(v) => Some(*v as f64),
        _ => None,
    }) {
        if let Some(p) = l.at_mut(c) {
            keying::write(p, t, v);
        }
    } else {
        settings::keep(l, effect, id, value);
    }
    s.mark();
}

fn pack_settings(ui: &mut egui::Ui, s: &mut State, li: usize, e: &PackEffect) {
    let parameters = packs::parameters(&e.api);
    if parameters.is_empty() {
        rows::note(ui, "This effect has no settings.");
        return;
    }
    // Which controls are of use at these values, the effect decides (SDK 7):
    // asked of the values shown, so it sees what the person sees.
    let t = s.scene.frame - s.scene.layers[li].start;
    let values = packs::values(&s.scene.layers[li], e, &Frames::new(&s.scene), li, t);
    // A point's numbers (and a 2D one's pick button) set the width every
    // name of the effect leaves them.
    let reserve = (0..parameters.len()).map(|i| match (parameters[i].kind, axes_of(e, parameters, i, parameters.len())) {
        (WFX_POINT, _) | (_, 2) => 130.0,
        (WFX_POINT_3D, _) | (_, 3) => 150.0,
        _ => 0.0,
    });
    let reserve = reserve.fold(0.0_f32, f32::max);
    rows::reserving(ui, reserve, |ui| pack_rows(ui, s, li, e, &values, 0, parameters.len(), 0, false));
}

/// The parameter after a group's own end (its WFX_GROUP_END), or the last.
fn group_end(parameters: &[Parameter], group: usize) -> usize {
    let mut open = 0;
    for (k, p) in parameters.iter().enumerate().skip(group) {
        match p.kind {
            WFX_GROUP => open += 1,
            WFX_GROUP_END => {
                open -= 1;
                if open == 0 {
                    return k;
                }
            }
            _ => {}
        }
    }
    parameters.len()
}

/// How many parameters from `at` (before `to`) are the axes of one value,
/// "<name> X", "<name> Y" and "<name> Z", which share a line; 1 for one of its
/// own.
fn axes_of(e: &PackEffect, parameters: &[Parameter], at: usize, to: usize) -> usize {
    let number = |p: &Parameter| p.kind == WFX_FLOAT && packs::legacy_property(&e.id, &text(p.id)).is_none();
    let label = text(parameters[at].label);
    let Some(name) = label.strip_suffix(" X").filter(|_| number(&parameters[at])) else { return 1 };
    let mut n = 1;
    for axis in ["Y", "Z"] {
        match parameters[..to].get(at + n) {
            Some(p) if number(p) && text(p.section).is_empty() && text(p.label) == format!("{name} {axis}") => n += 1,
            _ => break,
        }
    }
    n
}

/// A group's heading at `depth`, which folds it: whether it is open.
pub(crate) fn fold(ui: &mut egui::Ui, depth: usize, title: &str, at_first: bool, help: &str, salt: (&str, usize)) -> bool {
    let id = egui::Id::unique(("pack fold", salt));
    let mut open = ui.data(|d| d.get_temp::<bool>(id)).unwrap_or(at_first);
    if rows::heading_at(ui, depth, title, open, help) {
        open = !open;
        ui.data_mut(|d| d.insert_temp(id, open));
    }
    open
}

/// The controls of parameters `from..to`, `depth` groups in: a group (or a
/// section) under a fold, curves in a row one curve editor with a channel
/// each, colour wheels in a row side by side, every other parameter a line of
/// its own. `headed`: the first one's section has its heading already.
#[allow(clippy::too_many_arguments)]
fn pack_rows(ui: &mut egui::Ui, s: &mut State, li: usize, e: &PackEffect, values: &[f32], from: usize, to: usize, depth: usize, headed: bool) {
    let parameters = packs::parameters(&e.api);
    let mut i = from;
    while i < to {
        let p = &parameters[i];
        if p.kind == WFX_GROUP_END {
            i += 1;
            continue;
        }
        let section = text(p.section);
        let sectioned = p.kind != WFX_GROUP && !section.is_empty() && !(headed && i == from);
        if p.kind == WFX_GROUP || sectioned {
            // A section runs to the next one, or to where a group starts or ends.
            let (end, state) = if sectioned {
                let next = (i + 1..to).find(|&k| matches!(parameters[k].kind, WFX_GROUP | WFX_GROUP_END) || !text(parameters[k].section).is_empty());
                (next.unwrap_or(to), 0)
            } else {
                (group_end(parameters, i).min(to), packs::control_state(e, values, i))
            };
            if state & WFX_CONTROL_HIDDEN == 0 {
                let (title, at_first, help) = if sectioned { (section, true, String::new()) } else { (text(p.label), p.flags & WFX_PARAM_COLLAPSED == 0, packs::help(e, i)) };
                ui.add_enabled_ui(state & WFX_CONTROL_DIMMED == 0, |ui| {
                    if fold(ui, depth, &title, at_first, &help, (&e.id, i)) {
                        let inside = if sectioned { i } else { i + 1 };
                        pack_rows(ui, s, li, e, values, inside, end, depth + 1, sectioned);
                    }
                });
            }
            i = if sectioned { end } else { end + 1 };
            continue;
        }
        // Consecutive curves are the channels of one editor; consecutive
        // wheels sit side by side, the way colourists read them.
        let wheel = |p: &Parameter| p.kind == WFX_COLOR && p.flags & WFX_PARAM_WHEEL != 0;
        let mut last = i + 1;
        if p.kind == WFX_CURVE || wheel(p) {
            while last < to && (if p.kind == WFX_CURVE { parameters[last].kind == WFX_CURVE } else { wheel(&parameters[last]) }) {
                last += 1;
            }
        } else {
            // X, Y (and Z), while the effect treats them alike.
            let axes = i + axes_of(e, parameters, i, to);
            let state = packs::control_state(e, values, i);
            if (i + 1..axes).all(|k| packs::control_state(e, values, k) == state) {
                last = axes;
            }
        }
        let paired = last > i + 1 && p.kind == WFX_FLOAT;
        // The line answers to its curve editor's last channel, a row of
        // wheels to its first wheel, as the Qt program has it.
        let line = if p.kind == WFX_CURVE { last - 1 } else { i };
        let state = packs::control_state(e, values, line);
        if state & WFX_CONTROL_HIDDEN != 0 {
            i = last;
            continue;
        }
        ui.add_enabled_ui(state & WFX_CONTROL_DIMMED == 0, |ui| {
            if p.kind == WFX_CURVE {
                curve_rows(ui, s, li, e, i, last, depth);
            } else if wheel(p) {
                wheel_row(ui, s, li, e, i, last, depth);
            } else if paired {
                axes_row(ui, s, li, e, i, last, depth);
            } else {
                pack_row(ui, s, li, e, i, depth);
            }
        });
        i = last;
    }
}

/// Key Every Change: a setting that can animate, with no keys yet, changed --
/// its curve started from what it was.
pub(crate) fn key_from(s: &mut State, li: usize, effect: &str, id: &str, was: f64, now: f64) {
    if !wavy_core::edit::key_every_change() || (was - now).abs() <= 1e-9 {
        return;
    }
    let curve = curve_id(effect, id);
    if s.scene.layers[li].find_extra(&curve).is_none() {
        Arc::make_mut(&mut s.scene.layers[li]).add_extra(&curve, was);
    }
}

/// The point picked next in the viewer: its layer's `effect` setting `id`.
fn pick_point(s: &mut State, li: usize, effect: &str, id: &str, title: &str, keys: bool) {
    let what = format!("{effect}/{id}");
    if s.picking.as_ref().is_some_and(|(w, _)| *w == what) {
        s.picking = None;
        return;
    }
    let (effect, id, layer, name) = (effect.to_string(), id.to_string(), s.scene.layers[li].id.clone(), title.to_string());
    s.picking = Some((
        what,
        Box::new(move |s: &mut State, at: (f64, f64)| {
            let Some(li) = s.scene.layers.iter().position(|l| l.id == layer) else { return };
            let (scene, frame) = (s.scene.clone(), s.scene.frame);
            match s.renderer_ready().effect_box_percent(&scene, li, frame, at) {
                Some((x, y)) => {
                    s.history.checkpoint(&s.scene);
                    let mut now = point_now(s, li, &effect, &id, &[x, y]);
                    now[0] = x;
                    now[1] = y;
                    set_point(s, li, &effect, &id, &now, keys);
                    s.status = format!("{name} placed at {x:.1}%, {y:.1}% of the layer's box.");
                }
                None => s.status = "That layer has no box to place the point in.".into(),
            }
        }),
    ));
    s.status = format!("Click in the viewer to place {title}. Esc cancels.");
}

/// A button on a wide line of its own, as wide as its words: clicked.
pub(crate) fn wide_button(ui: &mut egui::Ui, depth: usize, words: &str, help: &str) -> bool {
    let at = rows::wide(ui, depth, 20.0);
    let wide = ui.painter().layout_no_wrap(words.to_string(), egui::FontId::proportional(11.0), egui::Color32::PLACEHOLDER).size().x;
    let at = egui::Rect::from_min_size(at.min, egui::vec2((wide + 22.0).min(at.width()), at.height()));
    params::buttons::push_at(ui, at, words, help).clicked()
}

/// The values of parameters `from..to`, the X, Y (and Z) of one, on one line as
/// the Timeline writes a position; the keyframe icon keys them together.
fn axes_row(ui: &mut egui::Ui, s: &mut State, li: usize, e: &PackEffect, from: usize, to: usize, depth: usize) {
    let parameters = &packs::parameters(&e.api)[from..to];
    let label = text(parameters[0].label);
    let title = label.strip_suffix(" X").unwrap_or(&label);
    let ids: Vec<String> = parameters.iter().map(|p| text(p.id)).collect();
    let curves: Vec<Wtf8> = ids.iter().map(|id| curve_id(&e.id, id)).collect();
    let still = parameters.iter().all(|p| p.flags & WFX_PARAM_STILL != 0);
    let tip = format!("Animate {title}. With this on, moving the control sets a keyframe at the playhead and the parameter gets a row in the timeline.");
    let key = (!still).then(|| keying::of_curves(&s.scene.layers[li], &curves, &tip));
    let (at, press) = rows::line(ui, depth, title, &packs::help(e, from), key);
    let mut values: Vec<f64> = parameters.iter().zip(&ids).map(|(p, id)| shown(s, li, &e.id, id, f64::from(p.initial))).collect();
    let shown_now: Vec<(Wtf8, f64)> = curves.into_iter().zip(values.iter().copied()).collect();
    keying::press(s, li, press, title, &shown_now, |l, v| {
        for (id, &v) in ids.iter().zip(v) {
            settings::keep(l, &e.id, id, Json::Double(v));
        }
    });
    let units: Vec<String> = parameters.iter().map(unit_of).collect();
    let specs: Vec<Num> = parameters
        .iter()
        .zip(&units)
        .map(|(p, unit)| {
            let spec = spec_for(e, p, unit);
            // To one place, as a position is, unless its steps are finer.
            if p.step >= 0.1 {
                spec.shown(spec.decimals.min(1))
            } else {
                spec
            }
        })
        .collect();
    let was = values.clone();
    let done = rows::value(ui, at, from, |ui| params::transform::values(ui, (li, from), &mut values, &specs, None, 0.0));
    params::apply(s, done.edit, |s| {
        let k = done.which;
        if parameters[k].flags & WFX_PARAM_STILL == 0 {
            key_from(s, li, &e.id, &ids[k], was[k], values[k]);
        }
        set(s, li, &e.id, &ids[k], Json::Double(values[k]));
    });
}

/// A number's unit: its own, degrees where it is an angle without one.
fn unit_of(p: &Parameter) -> String {
    let unit = text(p.unit);
    if unit.is_empty() && p.flags & WFX_PARAM_ANGLE != 0 {
        "\u{00B0}".into()
    } else {
        unit
    }
}

/// Is `parameter` of `effect` -- a pack's or an OpenFX one -- an angle that
/// turns?
pub(crate) fn turning(effect: &str, parameter: &str) -> bool {
    if let Some(set) = settings::find(settings::kind_of(effect), parameter) {
        return matches!(set.kind, Kind::Number(_, "\u{00B0}"));
    }
    let packs = packs::program_packs(None);
    match packs.effect(effect) {
        Some(e) => packs::parameters(&e.api).iter().find(|p| text(p.id) == parameter).is_some_and(|p| spec_for(e, p, &unit_of(p)).angle),
        None => crate::ofxhost::turning(effect, parameter),
    }
}

/// What setting `id` of `effect` -- one drawn here, a pack's or an OpenFX
/// one -- is called: its label as Effect Setting gives it.
pub(crate) fn setting_label(effect: &str, id: &str) -> Option<String> {
    if id == settings::OPACITY {
        return Some(settings::OPACITY_LABEL.into());
    }
    if let Some(set) = settings::find(settings::kind_of(effect), id) {
        return Some(set.label.into());
    }
    let packs = packs::program_packs(None);
    match packs.effect(effect) {
        Some(e) => packs::parameters(&e.api).iter().find(|p| text(p.id) == id).map(|p| text(p.label)),
        None => crate::ofxhost::setting_label(effect, id),
    }
    .filter(|label| !label.is_empty())
}

/// How the numbers of one setting are kept, dragged and written in the Timeline.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Written {
    pub unit: String,
    pub decimals: usize,
    pub step: f64,
    pub range: Option<(f64, f64)>,
}

impl Written {
    fn of(spec: &Num, unit: &str) -> Written {
        Written { unit: unit.to_string(), decimals: spec.shown.unwrap_or(spec.decimals), step: spec.step, range: (!spec.angle).then_some((spec.min, spec.max)) }
    }

    /// One picked from a list, or a switch.
    fn whole(least: f64, most: f64) -> Written {
        Written { unit: String::new(), decimals: 0, step: 0.1, range: Some((least, most)) }
    }
}

/// [`Written`] of setting `id` of `effect`; none for one that is not known.
pub(crate) fn setting_written(effect: &str, id: &str) -> Option<Written> {
    if id == settings::OPACITY {
        let spec = settingrows::opacity_spec();
        return Some(Written::of(&spec, spec.suffix));
    }
    if let Some(set) = settings::find(settings::kind_of(effect), id) {
        return Some(match set.kind {
            Kind::Choice(_) | Kind::Switch => Written::whole(0.0, set.kind.most()),
            kind => {
                let spec = settingrows::spec_of(kind);
                Written::of(&spec, spec.suffix)
            }
        });
    }
    let packs = packs::program_packs(None);
    let Some(e) = packs.effect(effect) else { return crate::ofxhost::number_spec(effect, id).map(|spec| Written::of(&spec, spec.suffix)) };
    let p = packs::parameters(&e.api).iter().find(|p| text(p.id) == id)?;
    match p.kind {
        WFX_BOOL | WFX_CHOICE => Some(Written::whole(f64::from(p.minimum), f64::from(p.maximum))),
        WFX_POINT => Some(Written { unit: " %".into(), decimals: 1, step: 0.5, range: None }),
        WFX_FLOAT => {
            let unit = unit_of(p);
            Some(Written::of(&spec_for(e, p, &unit), &unit))
        }
        _ => None,
    }
}

/// How a number of `e`'s is written, `unit` its [`unit_of`].
fn spec_for<'a>(e: &PackEffect, p: &Parameter, unit: &'a str) -> Num<'a> {
    match e.legacy {
        Some(_) => plugin_number(p),
        None => number_spec(p, unit),
    }
}

/// One parameter's line -- a button, or what its data says, on a wide one.
fn pack_row(ui: &mut egui::Ui, s: &mut State, li: usize, e: &PackEffect, index: usize, depth: usize) {
    let p = &packs::parameters(&e.api)[index];
    let id = text(p.id);
    let title = text(p.label);
    let help = packs::help(e, index);
    let initial = f64::from(p.initial);
    let tip = format!("Animate {title}. With this on, moving the control sets a keyframe at the playhead and the parameter gets a row in the timeline.");
    let still = p.flags & WFX_PARAM_STILL != 0;
    let key = (!still).then(|| keying::of_curves(&s.scene.layers[li], &[curve_id(&e.id, &id)], &tip));
    match p.kind {
        WFX_GROUP | WFX_GROUP_END => {}
        // Data has no control of its own: the effect says what it holds.
        WFX_DATA => {
            let words = packs::description(&s.scene.layers[li], e);
            if !words.is_empty() {
                rows::note_at(ui, depth, &words, theme::hex(0x808080));
            }
        }
        WFX_BUTTON => {
            if wide_button(ui, depth, &title, &help) {
                start_pack_button(s, li, e, &id);
            }
        }
        WFX_BOOL => {
            let value = shown(s, li, &e.id, &id, initial);
            let (at, press) = rows::line(ui, depth, &title, &help, key);
            settingrows::press_setting(s, li, (&e.id, &id, &title), press, value, true);
            let mut on = value >= 0.5;
            let edit = rows::value(ui, at, index, |ui| params::check(ui, &mut on, ""));
            params::apply(s, edit, |s| {
                if !still {
                    key_from(s, li, &e.id, &id, f64::from(u8::from(!on)), f64::from(u8::from(on)));
                }
                // Kept as true or false in the file, as it always was; an
                // older plug-in's as 1 or 0.
                let animated = s.scene.layers[li].find_extra(&curve_id(&e.id, &id)).is_some();
                set(s, li, &e.id, &id, if animated || e.legacy.is_some() { Json::Integer(i64::from(on)) } else { Json::Bool(on) });
            });
        }
        WFX_CHOICE => {
            let choices: Vec<String> = text(p.choices).split('\n').filter(|c| !c.is_empty()).map(str::to_string).collect();
            let value = shown(s, li, &e.id, &id, initial);
            let (at, press) = rows::line(ui, depth, &title, &help, key);
            settingrows::press_setting(s, li, (&e.id, &id, &title), press, value, false);
            let was = (value.round() as i64).clamp(0, choices.len().max(1) as i64 - 1) as usize;
            let mut picked = was;
            let edit = rows::choice(ui, at, (li, index), &mut picked, &choices, "");
            params::apply(s, edit, |s| {
                if !still {
                    key_from(s, li, &e.id, &id, was as f64, picked as f64);
                }
                set(s, li, &e.id, &id, Json::Integer(picked as i64));
            });
        }
        WFX_LAYER | WFX_MASK => {
            let mut chosen = shown(s, li, &e.id, &id, initial).round() as i64;
            let mut options: Vec<(i64, String)> = vec![(-1, "None".into())];
            if p.kind == WFX_LAYER {
                options.extend(s.scene.layers.iter().enumerate().map(|(i, l)| (i as i64, format!("{}. {}", i + 1, if l.name.is_empty() { l.id.to_string() } else { l.name.to_string() }))));
                // The layer chosen, where it stands now.
                let kept = s.scene.layers[li].surface_effects.get(&e.id).and_then(Json::as_object).map(|o| o.text(&format!("{id}/layer")));
                if let Some(kept) = kept.filter(|k| !k.is_empty()) {
                    chosen = s.scene.layers.iter().position(|l| l.id == kept).map_or(-1, |i| i as i64);
                }
            } else {
                if p.flags & WFX_PARAM_ALL_MASKS != 0 {
                    options.push((-2, "All Masks".into()));
                }
                for (m, mask) in s.scene.layers[li].masks.iter().enumerate() {
                    let name = mask.as_object().map(|o| o.text("name").to_string()).filter(|n| !n.is_empty()).unwrap_or_else(|| format!("Mask {}", m + 1));
                    options.push((m as i64, name));
                }
            }
            let mut picked = options.iter().position(|(v, _)| *v == chosen).unwrap_or(0);
            let names: Vec<&str> = options.iter().map(|(_, n)| n.as_str()).collect();
            let (at, _) = rows::line(ui, depth, &title, &help, None);
            let edit = rows::layer_choice(ui, at, (li, index), &mut picked, &names);
            params::apply(s, edit, |s| {
                let value = options[picked].0;
                if p.kind != WFX_LAYER {
                    set(s, li, &e.id, &id, Json::Integer(value));
                    return;
                }
                // The place is what the effect is handed, the id what keeps the
                // choice on that layer as others are added, moved and removed.
                let held = usize::try_from(value).ok().and_then(|i| s.scene.layers.get(i)).map(|l| l.id.clone());
                let l = Arc::make_mut(&mut s.scene.layers[li]);
                let mut settings = l.surface_effects.get(&e.id).and_then(Json::as_object).cloned().unwrap_or_else(Object::new);
                settings.insert(&id, Json::Integer(value));
                match held {
                    Some(held) => settings.insert(&format!("{id}/layer"), Json::String(held)),
                    None => {
                        settings.remove(&format!("{id}/layer"));
                    }
                }
                l.surface_effects.insert(&e.id, Json::Object(settings));
            });
        }
        WFX_COLOR => {
            let legacy = e.legacy.is_some();
            // An older plug-in's colour is kept with its alpha always.
            let name_of = |c: [f32; 4]| match legacy {
                true => format!("#{:02x}{}", (c[3].clamp(0.0, 1.0) * 255.0).round() as u8, &colour_name([c[0], c[1], c[2], 1.0])[1..]),
                false => colour_name(c),
            };
            // An older plug-in reads its colours as they are kept.
            let row = Row { li, effect: &e.id, id: &id, title: &title, help: &help, depth, keyable: !still && !legacy };
            row.colour(ui, s, p.initial_color, name_of);
        }
        wavy_sdk::WFX_GRADIENT => {
            let _ = rows::line(ui, depth, &title, &help, None);
            let kept = s.scene.layers[li].surface_effects.get(&e.id).and_then(Json::as_object).and_then(|o| o.get(&id)).and_then(packs::gradient_from_json);
            let mut stops = kept.unwrap_or_else(|| packs::default_gradient(e, index));
            let at = rows::wide(ui, depth, 70.0);
            let mut inside = ui.new_child(egui::UiBuilder::new().max_rect(at).id_salt(("pack gradient", index)));
            let edit = params::gradient(&mut inside, (li, index), &mut stops, &help);
            params::apply(s, edit, |s| set(s, li, &e.id, &id, packs::gradient_json(&stops)));
        }
        WFX_POINT | WFX_POINT_3D => {
            let n = if p.kind == WFX_POINT { 2 } else { 3 };
            let initial: Vec<f64> = (0..n).map(|k| f64::from(p.initial_color[k])).collect();
            let mut point = point_now(s, li, &e.id, &id, &initial);
            // Its keyframe icon: every axis keyed together, or none.
            let curves: Vec<(Wtf8, f64)> = point.iter().enumerate().map(|(k, &v)| (point_curve(&e.id, &id, k), v)).collect();
            let names: Vec<Wtf8> = curves.iter().map(|c| c.0.clone()).collect();
            let key = (!still).then(|| keying::of_curves(&s.scene.layers[li], &names, &tip));
            let (at, press) = rows::line(ui, depth, &title, &help, key);
            keying::press(s, li, press, &title, &curves, |l, v| {
                settings::keep(l, &e.id, &id, Json::Array(v.iter().map(|&v| Json::Double(v)).collect()));
            });
            let (low, high) = (f64::from(p.minimum), f64::from(p.maximum));
            let (low, high) = if high > low { (low, high) } else { (-1e6, 1e6) };
            let spec = Num::new(low, high).step(if p.step > 0.0 { f64::from(p.step) } else { 1.0 }).decimals(1);
            // Picked in the viewer: kept in percent of the layer's box.
            let picking = s.picking.as_ref().is_some_and(|(w, _)| *w == format!("{}/{id}", e.id));
            let done = rows::value(ui, at, index, |ui| params::point(ui, (li, index), &mut point, &spec, (n == 2).then(|| params::buttons::PickButton::in_box(picking))));
            params::apply(s, done.edit, |s| set_point(s, li, &e.id, &id, &point, !still));
            if done.pick {
                pick_point(s, li, &e.id, &id, &title, !still);
            }
        }
        _ => {
            let unit = unit_of(p);
            let spec = spec_for(e, p, &unit);
            // A slider that was a layer property before its effect lived in a
            // pack: its keys are the layer's, set at the playhead the way the
            // timeline sets them.
            if let Some(slot) = packs::legacy_property(&e.id, &id) {
                let t = s.scene.frame - s.scene.layers[li].start;
                let mut v = Frames::new(&s.scene).value(li, slot as i32, t);
                let (at, _) = rows::line(ui, depth, &title, &help, None);
                let edit = rows::value(ui, at, index, |ui| params::number(ui, (li, index), &mut v, &spec));
                params::apply(s, edit, |s| wavy_core::edit::set_property(&mut s.scene, li, slot, t, v));
                return;
            }
            let value = shown(s, li, &e.id, &id, initial);
            let (at, press) = rows::line(ui, depth, &title, &help, key);
            settingrows::press_setting(s, li, (&e.id, &id, &title), press, value, false);
            let mut v = value;
            let spec = settingrows::in_ink(spec, s, li, &e.id, &id);
            let edit = rows::value(ui, at, index, |ui| params::number(ui, (li, index), &mut v, &spec));
            params::apply(s, edit, |s| {
                if !still {
                    key_from(s, li, &e.id, &id, value, v);
                }
                set(s, li, &e.id, &id, Json::Double(v));
            });
        }
    }
}

/// A drawn control held down: the step to undo begun as it is pressed, and
/// taken back when letting go changed nothing. Whether it is held now.
fn held_down(ui: &egui::Ui, s: &mut State, r: &egui::Response) -> bool {
    let key = r.id.with("held");
    let was = ui.data(|d| d.get_temp::<bool>(key)).unwrap_or(false);
    let down = r.is_pointer_button_down_on();
    if down && !was {
        s.history.checkpoint(&s.scene);
    }
    if !down && was {
        s.drop_unchanged_step();
    }
    ui.data_mut(|d| d.insert_temp(key, down));
    down
}

/// Consecutive curve parameters `first..last` as one editor (CurveEditor),
/// a channel each: five tonal points, the output at 0, .25, .5, .75 and 1.
fn curve_rows(ui: &mut egui::Ui, s: &mut State, li: usize, e: &PackEffect, first: usize, last: usize, depth: usize) {
    let parameters = packs::parameters(&e.api);
    let keys: Vec<String> = (first..last).map(|k| text(parameters[k].id)).collect();
    let labels: Vec<String> = (first..last).map(|k| text(parameters[k].label)).collect();
    let remembered = egui::Id::unique(("pack curve channel", &e.id, first));
    let mut channel = ui.data(|d| d.get_temp::<usize>(remembered)).unwrap_or(0).min(keys.len().saturating_sub(1));
    if keys.len() > 1 {
        let (at, _) = rows::line(ui, depth, "Channel", "", None);
        if rows::choice(ui, at, (li, first), &mut channel, &labels, "").changed {
            ui.data_mut(|d| d.insert_temp(remembered, channel));
        }
    }
    let name = labels[channel].to_lowercase();
    let accent = if name.starts_with("red") {
        egui::Color32::from_rgb(0xff, 0x64, 0x64)
    } else if name.starts_with("green") {
        egui::Color32::from_rgb(0x61, 0xdf, 0x91)
    } else if name.starts_with("blue") {
        egui::Color32::from_rgb(0x6a, 0xa8, 0xff)
    } else {
        egui::Color32::from_rgb(0xd8, 0xdc, 0xe6)
    };
    let key = &keys[channel];
    let saved: Vec<Json> = s.scene.layers[li].surface_effects.get(&e.id).and_then(Json::as_object).and_then(|o| o.get(key)).and_then(Json::as_array).map(<[Json]>::to_vec).unwrap_or_default();
    let mut points = [0.0, 0.25, 0.5, 0.75, 1.0];
    for (k, v) in saved.iter().take(5).enumerate() {
        points[k] = v.to_double(points[k]).clamp(0.0, 1.0);
    }
    let at = rows::wide(ui, depth, 150.0);
    if curve_editor(ui, s, at, (li, first), &mut points, accent) {
        set(s, li, &e.id, key, Json::Array(points.iter().map(|&v| Json::Double(v)).collect()));
    }
}

/// CurveEditor: a point dragged up and down (the nearest across where it
/// was pressed), a double click putting one back on the straight line.
/// Whether the points changed.
fn curve_editor(ui: &mut egui::Ui, s: &mut State, rect: egui::Rect, salt: (usize, usize), points: &mut [f64; 5], accent: egui::Color32) -> bool {
    let response = ui.interact(rect, ui.scope_id().with(("curve editor", salt)), egui::Sense::click_and_drag());
    let response = response.on_hover_text("Drag one of the five tonal points. Left is shadows, centre is midtones, right is highlights.");
    let g = rect.shrink(10.0);
    let across = |x: f32| (((x - g.left()) / g.width().max(1.0)).clamp(0.0, 1.0) * 4.0).round() as usize;
    let chosen = response.id.with("point");
    let mut held: Option<usize> = ui.data(|d| d.get_temp(chosen));
    let mut changed = false;
    if held_down(ui, s, &response) {
        if let Some(at) = response.interact_pointer_pos() {
            let k = *held.get_or_insert(across(at.x).min(4));
            let v = f64::from((1.0 - (at.y - g.top()) / g.height().max(1.0)).clamp(0.0, 1.0));
            if points[k] != v {
                points[k] = v;
                changed = true;
            }
        }
    } else {
        held = None;
    }
    if response.double_clicked() {
        if let Some(at) = response.interact_pointer_pos() {
            s.history.checkpoint(&s.scene);
            let k = across(at.x).min(4);
            points[k] = k as f64 * 0.25;
            changed = true;
        }
    }
    ui.data_mut(|d| match held {
        Some(k) => {
            d.insert_temp(chosen, k);
        }
        None => d.remove::<usize>(chosen),
    });
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 0.0, theme::hex(0x101219));
    let grid = egui::Stroke::new(1.0, theme::hex(0x292d39));
    for i in 0..=4 {
        let x = g.left() + g.width() * i as f32 / 4.0;
        let y = g.top() + g.height() * i as f32 / 4.0;
        painter.line_segment([egui::pos2(x, g.top()), egui::pos2(x, g.bottom())], grid);
        painter.line_segment([egui::pos2(g.left(), y), egui::pos2(g.right(), y)], grid);
    }
    painter.extend(egui::Shape::dashed_line(&[g.left_bottom(), g.right_top()], egui::Stroke::new(1.0, theme::hex(0x3e4456)), 4.0, 3.0));
    let point = |i: usize| egui::pos2(g.left() + g.width() * i as f32 / 4.0, g.bottom() - g.height() * points[i] as f32);
    painter.add(egui::Shape::line((0..5).map(point).collect(), egui::Stroke::new(2.0, accent)));
    for i in 0..5 {
        painter.circle(point(i), 4.5, if held == Some(i) { theme::hex(0xffffff) } else { accent }, egui::Stroke::new(1.0, theme::hex(0x101219)));
    }
    let quiet = theme::hex(0x777e91);
    painter.text(g.left_top() + egui::vec2(3.0, 2.0), egui::Align2::LEFT_TOP, "0", egui::FontId::proportional(11.0), quiet);
    painter.text(g.right_bottom() - egui::vec2(3.0, 2.0), egui::Align2::RIGHT_BOTTOM, "255", egui::FontId::proportional(11.0), quiet);
    changed
}

/// QColor::fromHsvF, opaque.
fn from_hsv(h: f32, s: f32, v: f32) -> [f32; 4] {
    let h = (h.rem_euclid(1.0)) * 6.0;
    let i = h.floor();
    let f = h - i;
    let (p, q, t) = (v * (1.0 - s), v * (1.0 - s * f), v * (1.0 - s * (1.0 - f)));
    let (r, g, b) = match i as i32 % 6 {
        0 => (v, t, p),
        1 => (q, v, p),
        2 => (p, v, t),
        3 => (p, q, v),
        4 => (t, p, v),
        _ => (v, p, q),
    };
    [r, g, b, 1.0]
}

/// QColor's hsvHueF (0 for a grey) and hsvSaturationF.
fn hue_saturation(c: [f32; 4]) -> (f32, f32) {
    let (max, min) = (c[0].max(c[1]).max(c[2]), c[0].min(c[1]).min(c[2]));
    let delta = max - min;
    if max <= 0.0 || delta <= 0.0 {
        return (0.0, 0.0);
    }
    let h = if max == c[0] {
        (c[1] - c[2]) / delta
    } else if max == c[1] {
        2.0 + (c[2] - c[0]) / delta
    } else {
        4.0 + (c[0] - c[1]) / delta
    };
    ((h / 6.0).rem_euclid(1.0), delta / max)
}

/// The colour a wheel gives: its hue and saturation at a fixed brightness,
/// a mid grey with none.
fn wheel_colour(hue: f32, saturation: f32) -> [f32; 4] {
    if saturation < 0.001 {
        [128.0 / 255.0, 128.0 / 255.0, 128.0 / 255.0, 1.0]
    } else {
        from_hsv(hue, saturation, 0.85)
    }
}

fn colour32(c: [f32; 4]) -> egui::Color32 {
    let b = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    egui::Color32::from_rgb(b(c[0]), b(c[1]), b(c[2]))
}

/// Consecutive colour wheels `first..last`, side by side, a name over each.
fn wheel_row(ui: &mut egui::Ui, s: &mut State, li: usize, e: &PackEffect, first: usize, last: usize, depth: usize) {
    let parameters = packs::parameters(&e.api);
    let at = rows::wide(ui, depth, 16.0 + 2.0 + 88.0);
    rows::value(ui, at, ("wheels", first), |ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        for p in &parameters[first..last] {
            let id = text(p.id);
            ui.vertical(|ui| {
                ui.set_width(88.0);
                ui.spacing_mut().item_spacing.y = 2.0;
                ui.vertical_centered(|ui| ui.label(RichText::new(text(p.label)).size(11.0).color(theme::hex(0xD0D0D0))));
                let now = settingrows::colour_now(s, li, &e.id, &id, p.initial_color);
                if let Some(picked) = colour_wheel(ui, s, now) {
                    settingrows::set_colour(s, li, &e.id, &id, now, picked, &colour_name(picked), true);
                }
            });
        }
    });
}

/// ColorWheel: hue around, saturation out from the middle; a double click
/// takes the colour back to grey. The colour picked, when one was.
fn colour_wheel(ui: &mut egui::Ui, s: &mut State, colour: [f32; 4]) -> Option<[f32; 4]> {
    let (rect, response) = ui.allocate_exact_size(egui::vec2(88.0, 88.0), egui::Sense::click_and_drag());
    let centre = rect.center();
    let radius = (rect.width().min(rect.height()) / 2.0 - 5.0).max(1.0);
    let (mut hue, mut saturation) = hue_saturation(colour);
    let mut picked = None;
    if held_down(ui, s, &response) {
        if let Some(at) = response.interact_pointer_pos() {
            let d = at - centre;
            hue = ((-d.y).atan2(d.x) / std::f32::consts::TAU + 1.0).rem_euclid(1.0);
            saturation = (d.length() / radius).clamp(0.0, 1.0);
            picked = Some(wheel_colour(hue, saturation));
        }
    }
    if response.double_clicked() {
        s.history.checkpoint(&s.scene);
        hue = 0.0;
        saturation = 0.0;
        picked = Some(wheel_colour(hue, saturation));
    }
    // The wheel: rings of hue at the brightness it gives.
    let mut mesh = egui::Mesh::default();
    const RINGS: usize = 10;
    const SEGMENTS: usize = 72;
    let corner = |d: f32, a: f32| (centre + egui::vec2(a.cos(), -a.sin()) * radius * d, colour32(from_hsv(a / std::f32::consts::TAU, d, 0.85)));
    for ring in 0..RINGS {
        let (d0, d1) = (ring as f32 / RINGS as f32, (ring + 1) as f32 / RINGS as f32);
        for k in 0..SEGMENTS {
            let (a0, a1) = (k as f32 / SEGMENTS as f32 * std::f32::consts::TAU, (k + 1) as f32 / SEGMENTS as f32 * std::f32::consts::TAU);
            let base = mesh.vertices.len() as u32;
            for (p, c) in [corner(d0, a0), corner(d0, a1), corner(d1, a1), corner(d1, a0)] {
                mesh.colored_vertex(p, c);
            }
            mesh.add_triangle(base, base + 1, base + 2);
            mesh.add_triangle(base, base + 2, base + 3);
        }
    }
    let painter = ui.painter_at(rect);
    painter.add(egui::Shape::mesh(mesh));
    let angle = hue * std::f32::consts::TAU;
    let marker = centre + egui::vec2(angle.cos(), -angle.sin()) * radius * saturation;
    painter.circle(marker, 5.0, colour32(wheel_colour(hue, saturation)), egui::Stroke::new(2.0, egui::Color32::WHITE));
    picked
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A pack's button pressed: Sway's Auto Pins finds pins down a lock of
    /// hair, kept with the layer as its data, one step to undo
    /// (`cargo test -p wavy_app a_pack_button -- --ignored`; the effects
    /// beside the build).
    #[test]
    #[ignore]
    fn a_pack_button_keeps_its_data() {
        let folder = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../effects");
        let all = packs::program_packs(Some(&folder));
        let sway = all.effect("Sway").expect("the Sway pack");
        let mut s = State::for_tests();
        let li = wavy_core::edit::add_layer(&mut s.scene, "rect", &Wtf8::new()).expect("a lock of hair");
        {
            let l = Arc::make_mut(&mut s.scene.layers[li]);
            l.p[wavy_core::project::slot::SHAPE_WIDTH].base = 40.0;
            l.p[wavy_core::project::slot::SHAPE_HEIGHT].base = 400.0;
            apply_to(l, "Sway");
        }
        let (steps, _) = s.history.steps();
        assert!(press_pack_button(&mut s, li, sway, "placePins"), "{}", s.status);
        let kept = packs::data(&s.scene.layers[li], sway, "pins");
        let pins = wavy_core::sway::pins::decode(&kept).expect("pins");
        assert!(pins.len() >= 2, "{pins:?}");
        assert_eq!(s.history.steps().0, steps + 1);
        // Remove Pins takes them away again.
        assert!(press_pack_button(&mut s, li, sway, "removePins"));
        assert!(packs::data(&s.scene.layers[li], sway, "pins").is_empty());
        // Pressed from Effect Controls: on a thread of its own, the window
        // waiting, and what it hands back kept as before.
        start_pack_button(&mut s, li, sway, "placePins");
        assert!(s.pressing.is_some());
        let ctx = egui::Context::default();
        let began = std::time::Instant::now();
        while s.pressing.is_some() && began.elapsed() < std::time::Duration::from_secs(30) {
            ctx.run_ui(egui::RawInput::default(), |ui| pressing_frame(ui.ctx(), &mut s)).textures_delta.clear();
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(s.pressing.is_none(), "the button never came back");
        let pins = wavy_core::sway::pins::decode(&packs::data(&s.scene.layers[li], sway, "pins")).expect("pins");
        assert!(pins.len() >= 2, "{pins:?}");
    }

    /// What turns is written "0x+0,0°"; degrees that are an amount, and
    /// speeds, stay plain.
    #[test]
    fn only_angles_that_turn_are_written_with_turns() {
        let turns = |p: &Parameter| number_spec(p, &unit_of(p)).angle;
        assert!(turns(&angle(c"angle", c"Angle", 0.0, None)));
        assert!(turns(&number(c"start", c"Start Angle", -3600.0, 3600.0, 0.0, 1.0, Some(c"\u{b0}"), None)));
        assert!(turns(&number(c"hue", c"Hue", -180.0, 180.0, 0.0, 1.0, Some(c"\u{b0}"), None)));
        assert!(turns(&number(c"direction", c"Direction", -360.0, 360.0, 0.0, 1.0, None, None)));
        assert!(!turns(&number(c"feather", c"Feather", 0.0, 360.0, 0.0, 1.0, Some(c"\u{b0}"), None)));
        assert!(!turns(&number(c"field", c"Field of View", 1.0, 360.0, 90.0, 1.0, Some(c"\u{b0}"), None)));
        assert!(!turns(&number(c"spin", c"Spin", -720.0, 720.0, 0.0, 1.0, Some(c"\u{b0}/s"), None)));
        assert!(!turns(&number(c"length", c"Twist Length", 1.0, 100.0, 40.0, 1.0, Some(c" %"), None)));
    }
}

#[cfg(test)]
mod stack_tests {
    use super::*;

    fn present(l: &Layer) -> Vec<String> {
        wavy_render::effects::effect_order(l).into_iter().filter(|n| wavy_core::edit::effect_present(l, n)).collect()
    }

    /// A new effect goes under those the layer has, as in After Effects, and
    /// they keep their order; a layer's first effect (a text's own
    /// Text-Animation aside) leaves the order as it was, and one applied
    /// again stays where it is.
    #[test]
    fn a_new_effect_goes_under_the_others() {
        let mut l = Layer::new();
        l.kind = "rect".into();
        apply_to(&mut l, "Glow");
        assert!(l.effect_order.is_empty());
        apply_to(&mut l, "Tint");
        assert_eq!(present(&l), ["Glow", "Tint"]);
        apply_to(&mut l, "Fill");
        assert_eq!(present(&l), ["Glow", "Tint", "Fill"]);
        apply_to(&mut l, "Glow");
        assert_eq!(present(&l), ["Glow", "Tint", "Fill"]);
        let mut t = Layer::new();
        t.kind = "text".into();
        apply_to(&mut t, "Glow");
        assert!(t.effect_order.is_empty());
        apply_to(&mut t, "Tint");
        assert_eq!(present(&t), ["Glow", "Text-Animation", "Tint"]);
    }
}

#[cfg(test)]
mod search_tests {
    use super::*;

    /// On a phone a touch in the list puts an effect on the layer, and once too for someone who
    /// touches it twice; on a computer that takes a double-click. Its settings come up then, on
    /// the phone after that second touch, and not where the list was left before it.
    #[test]
    fn a_touch_in_a_phones_list_puts_an_effect_on() {
        use crate::params::testing::{button, moved};
        fn place(shape: &egui::Shape, of: &str) -> Option<egui::Rect> {
            match shape {
                egui::Shape::Text(t) if t.galley.text() == of => Some(t.visual_bounding_rect()),
                egui::Shape::Vec(all) => all.iter().find_map(|s| place(s, of)),
                _ => None,
            }
        }
        for (phone, touches, left, put) in [(true, 1, false, 1), (true, 2, false, 1), (true, 1, true, 1), (false, 1, false, 0), (false, 2, false, 1)] {
            let _phone = phone.then(crate::touch::small::Phone::new);
            let mut s = State::for_tests();
            let li = wavy_core::edit::add_layer(&mut s.scene, "rect", &Wtf8::new()).expect("a layer");
            s.chosen = Some(li);
            let ctx = egui::Context::default();
            ctx.data_mut(|d| d.insert_temp(egui::Id::unique("effects list search"), "drop shadow".to_string()));
            let mut time = 0.0;
            let mut pass = |s: &mut State, seen: bool, events: Vec<egui::Event>| {
                time += 1.0 / 60.0;
                let raw = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(340.0, 600.0))), time: Some(time), events, ..Default::default() };
                let mut out = ctx.run_ui(raw, |ui| {
                    if seen {
                        browser(ui, s);
                    }
                });
                out.textures_delta.clear();
                out.shapes.iter().find_map(|c| place(&c.shape, "Drop Shadow"))
            };
            // (The category folds open.)
            let mut at = None;
            for _ in 0..30 {
                at = pass(&mut s, true, Vec::new());
            }
            let at = at.expect("the effect in the list").center();
            for _ in 0..touches {
                pass(&mut s, true, vec![moved(at.x, at.y)]);
                pass(&mut s, true, vec![button(at.x, at.y, true)]);
                pass(&mut s, true, vec![button(at.x, at.y, false)]);
            }
            let comes = |s: &State| s.window_asks.iter().filter(|a| matches!(a, crate::app::WindowAsk::Show(crate::app::Tab::Controls))).count();
            assert_eq!(s.history.steps().0, put, "phone {phone}, touched {touches} times: {}", s.status);
            assert_eq!(wavy_core::edit::effect_present(&s.scene.layers[li], "Drop Shadow"), put > 0);
            assert_eq!(comes(&s), if phone { 0 } else { put as usize }, "at once on a computer alone");
            for _ in 0..if left { 200 } else { 0 } {
                pass(&mut s, false, Vec::new());
            }
            for _ in 0..40 {
                pass(&mut s, true, Vec::new());
            }
            assert_eq!(comes(&s), if left { 0 } else { put as usize });
            assert_eq!(s.history.steps().0, put);
        }
    }

    /// A search finds an effect by the names it is known by elsewhere, as
    /// well as by its own and its category's.
    #[test]
    fn effects_are_found_by_other_names() {
        assert!(found("turbulent displace", "Noise & Distort", "Displacement Map", "Displacement Map"));
        assert!(found("fractal noise", "Noise & Distort", "Turbulent Noise", "Turbulent Noise"));
        assert!(found("displacement map", "Noise & Distort", "Displace by Layer", "displaceByLayer"));
        assert!(found("gradient ramp", "Generate", "Gradient", "Gradient"));
        assert!(found("mesh gradient", "Generate", "Flow Gradient", "Flow Gradient"));
        assert!(found("echo", "Time", "Time Trails", "Time Trails"));
        assert!(found("motion tile", "Stylize", "Tile Repeat", "Tile Repeat"));
        assert!(found("blur", "Blur & Sharpen", "Gaussian Blur", "Gaussian Blur"));
        assert!(found("", "Stylize", "Glow", "Glow"));
        assert!(!found("fractal noise", "Stylize", "Glow", "Glow"));
        // After Effects' names for what Wavy-Flo calls otherwise.
        assert!(found("card wipe", "Transition", "Card Flip", "Card Flip"));
        assert!(found("clock wipe", "Transition", "Radial Wipe", "Radial Wipe"));
        assert!(found("keylight", "Keying", "Screen Key", "screenKey"));
        assert!(found("vegas", "Generate", "Edge Runner", "Edge Runner"));
        assert!(found("bloom", "Stylize", "Deep Glow", "Deep Glow"));
        assert_eq!(also_called("Displace by Layer", "displaceByLayer"), ["Displacement Map", "Displace", "Map Displace"]);
    }
}
