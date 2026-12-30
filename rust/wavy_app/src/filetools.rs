//! The File, Edit and Tools menus' remaining commands (main.cpp):
//! Project Settings... (the colour depth everything works at), Add Selected
//! Items to Main, Export current frame PNG, Clear Cache, Cache folder... and
//! Run Python tool... (a tool that reads the project on its input and gives
//! back commands for it).

use crate::modal::ShowModal as _;
use std::io::Write;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use eframe::egui::{self, RichText};
use wavy_core::project::Json;
use wavy_script::V;

use crate::app::State;
use crate::theme;

/// A path as Windows writes it (QDir::toNativeSeparators).
pub fn native(path: &std::path::Path) -> String {
    let text = path.display().to_string();
    if cfg!(windows) {
        text.replace('/', std::path::MAIN_SEPARATOR_STR)
    } else {
        text
    }
}

/// Project Settings: the colour depth being chosen.
pub struct ProjectSettings {
    depth: i32,
}

pub fn open_project_settings(s: &mut State) {
    s.project_settings = Some(ProjectSettings { depth: s.scene.processing_depth });
}

/// setProjectDepth: every Main and group, the preview and every render at
/// this many bits a channel, as one step to undo.
fn set_project_depth(s: &mut State, bits: i32) {
    let bits = match bits {
        32 => 32,
        16 => 16,
        _ => 8,
    };
    if bits == s.scene.processing_depth {
        return;
    }
    s.change(|scene| scene.processing_depth = bits);
    s.status = format!("The project now works at {bits} bpc: preview, timeline and renders.");
}

/// Project Settings..., each frame.
pub fn frame(ctx: &egui::Context, s: &mut State) {
    let Some(mut d) = s.project_settings.take() else { return };
    let mut open = true;
    let mut answer = None;
    egui::Window::new("Project Settings").collapsible(false).resizable(false).open(&mut open).show_modal(ctx, |ui| {
        ui.set_max_width(420.0);
        ui.horizontal(|ui| {
            ui.label("Color depth");
            let name = |bits: i32| match bits {
                16 => "16 bits per channel (16 bpc)",
                32 => "32 bits per channel (float)",
                _ => "8 bits per channel (8 bpc)",
            };
            egui::ComboBox::from_id_salt("project depth").selected_text(name(d.depth)).width(240.0).show_ui(ui, |ui| {
                for bits in [8, 16, 32] {
                    ui.selectable_value(&mut d.depth, bits, name(bits));
                }
            });
        });
        let note = if d.depth == 8 {
            "Every Main and group, the preview, the frames the timeline keeps and every render work at 8 bits per channel: the quickest, and the preview can use the graphics card. Pictures with more than 8 bits are brought down to 8.".to_string()
        } else {
            format!(
                "Every Main and group, the preview, the frames the timeline keeps and every render work at {}: smooth gradients, no banding under heavy grades{}. {}",
                if d.depth == 16 { "16 bits per channel" } else { "32-bit float" },
                if d.depth == 32 { ", light brighter than white kept" } else { "" },
                if d.depth == 32 { "The slowest: the preview is drawn on the processor." } else { "Slower than 8 bpc; the preview can still use the graphics card." }
            )
        };
        ui.label(RichText::new(note).color(theme::hex(0x9090A8)).size(10.0));
        if let Some(ok) = crate::modal::ok_cancel(ui, "OK") {
            answer = Some(ok);
        }
    });
    match answer {
        Some(true) => set_project_depth(s, d.depth),
        Some(false) => {}
        None if open => s.project_settings = Some(d),
        None => {}
    }
}

/// Add Selected Items to Main (Ctrl+/), as After Effects adds footage to its
/// composition: every asset picked in the Project panel.
pub fn add_selected_items(s: &mut State) {
    let picked: Vec<usize> = s.assets_picked.iter().copied().filter(|&k| k < s.scene.assets.len()).collect();
    let footage: Vec<usize> = picked.into_iter().filter(|&k| s.scene.assets[k].as_object().is_some_and(|o| o.text("type") != "folder")).collect();
    if footage.is_empty() {
        s.status = "Choose footage in the Project panel first.".into();
        return;
    }
    for k in footage {
        crate::import::add_asset(s, k, 0.0);
    }
}

/// Export current frame PNG: the Main at the playhead, at its own size.
pub fn export_frame(s: &mut State) {
    let Some(path) = rfd::FileDialog::new().set_title("Export PNG").add_filter("PNG", &["png"]).save_file() else { return };
    let path = if path.extension().is_none() { path.with_extension("png") } else { path };
    let (w, h) = (s.scene.width.max(1) as u32, s.scene.height.max(1) as u32);
    let (frame, mut scene) = (s.scene.frame, s.scene.clone());
    crate::layertools::leave_out_reference(&mut scene);
    let picture = s.renderer_ready().render(&scene, frame, w, h);
    let rgba = crate::snapshots::straight(picture.data());
    match crate::png::write(&path, w, h, &rgba) {
        Ok(()) => s.status = format!("Exported {}", path.display()),
        Err(e) => {
            rfd::MessageDialog::new().set_title("Export failed").set_description(format!("PNG could not be written: {e}")).set_level(rfd::MessageLevel::Warning).show();
        }
    }
}

/// Clear Cache: the pictures kept to draw quicker let go -- made again as
/// they are next needed.
pub fn clear_cache(s: &mut State) {
    let (frames, bytes) = let_go(s);
    // And what a session that crashed left on the drive.
    let bytes = bytes + crate::prerender::clear_stale_session_folders(&crate::prerender::cache_base(), s.prerender.folder().as_deref()) as usize;
    s.status = format!("Cache cleared: {frames} frames, {:.0} MB freed", bytes as f64 / (1024.0 * 1024.0));
}

/// What is kept to draw quicker let go of: how many pictures, and their bytes.
pub fn let_go(s: &mut State) -> (usize, usize) {
    #[cfg(any(windows, target_vendor = "apple", target_os = "android"))]
    let (frames, bytes) = s.media.clear_cache();
    #[cfg(not(any(windows, target_vendor = "apple", target_os = "android")))]
    let (frames, bytes) = (0usize, 0usize);
    // The frames drawn ahead, and the pictures layers were drawn through.
    let (ahead, ahead_bytes) = s.prerender.clear();
    if let Some(r) = s.renderer.as_mut() {
        r.footage.clear();
        r.forget_pictures();
    }
    s.live.files += 1;
    s.changes += 1;
    (frames + ahead, bytes + ahead_bytes)
}

/// Whether the graphics card takes shader effects too (Edit > Cache and Performance > Use GPU as
/// well, render/useGpu): on unless switched off.
pub fn use_gpu() -> bool {
    match wavy_script::settings::app_get("render", "useGpu") {
        V::Bool(b) => b,
        V::Str(t) => t.to_string() != "false",
        V::Int(i) => i != 0,
        _ => true,
    }
}

/// Use GPU as well: the card takes the shader effects whose rounds it runs
/// quicker, the processor the rest; the picture is the same. Kept.
pub fn gpu_menu_item(ui: &mut egui::Ui, s: &mut State) {
    let mut on = use_gpu();
    let _ = wavy_gpu::card();
    let card = wavy_render::card::standing().and_then(Result::ok);
    let tip = match card {
        Some(c) => format!("Let the graphics card ({}) take the shader effects it runs quicker, with the processor doing the rest. On by default; each goes to whichever is quicker for it, and the picture is the same.", c.description()),
        None => format!("No usable graphics card here: {}", wavy_render::card::standing().and_then(Result::err).unwrap_or_default()),
    };
    if ui.add_enabled(card.is_some(), egui::Checkbox::new(&mut on, "Use GPU as well")).on_hover_text(tip).changed() {
        set_use_gpu(s, on);
    }
}

/// Use GPU as well, or not: kept, and the picture drawn again.
pub fn set_use_gpu(s: &mut State, on: bool) {
    wavy_script::settings::app_set("render", "useGpu", &V::from(on));
    wavy_render::card::set_enabled(on);
    s.changes += 1;
    s.status = if on { "The graphics card takes shader effects it runs quicker.".into() } else { "Everything is drawn on the processor.".into() };
}

/// Cache folder...: where pre-rendered frames go when the cache is kept on
/// disk (an SSD is best).
pub fn choose_cache_folder(s: &mut State) {
    if !pick_cache_folder() {
        return;
    }
    if s.prerender.on_disk() || wavy_script::settings::app_bool("render", "cacheOnDisk").unwrap_or(false) {
        if let Some(why) = s.prerender.apply_location(true, true) {
            s.status = why;
        }
    } else {
        s.status = "Saved. It is used when the cache is set to On disk.".into();
    }
}

/// Asks for the folder of the cache on disk; whether one was chosen.
pub fn pick_cache_folder() -> bool {
    let start = match wavy_script::settings::app_get("render", "cacheFolder") {
        V::Str(t) => PathBuf::from(t.to_string()),
        _ => PathBuf::new(),
    };
    let mut dialog = rfd::FileDialog::new().set_title("Folder for pre-rendered frames (an SSD is best)");
    if let Some(parent) = start.parent().filter(|p| p.is_dir()) {
        dialog = dialog.set_directory(parent);
    }
    let Some(chosen) = dialog.pick_folder() else { return false };
    let folder = chosen.join("WavyFloCache");
    wavy_script::settings::app_set("render", "cacheFolder", &V::from(folder.to_string_lossy().as_ref()));
    true
}

/// The Python to run tools with: the one chosen before, WAVY_FLO_PYTHON, or
/// python3 (or python) on the PATH.
fn python() -> Option<PathBuf> {
    if let V::Str(t) = wavy_script::settings::app_get("", "python") {
        let p = PathBuf::from(t.to_string());
        if p.is_file() {
            return Some(p);
        }
    }
    if let Some(p) = std::env::var_os("WAVY_FLO_PYTHON").map(PathBuf::from).filter(|p| p.is_file()) {
        return Some(p);
    }
    let path = std::env::var_os("PATH")?;
    for folder in std::env::split_paths(&path) {
        for name in ["python3.exe", "python.exe"] {
            let p = folder.join(name);
            // The Store's stand-in that only opens the Store is no Python.
            if p.is_file() && !p.to_string_lossy().to_lowercase().contains("windowsapps") {
                return Some(p);
            }
        }
    }
    None
}

/// Run Python tool...: a tool given the project on its input, as JSON, and
/// expected to give back {"commands": [...]} on its output within 15
/// seconds; what it asks for done as one step to undo.
pub fn run_python(s: &mut State) {
    let tools = wavy_core::place::folder().map(|p| p.join("tools"));
    let mut dialog = rfd::FileDialog::new().set_title("Run Python tool").add_filter("Python", &["py"]);
    if let Some(t) = tools.filter(|t| t.is_dir()) {
        dialog = dialog.set_directory(t);
    }
    let Some(script) = dialog.pick_file() else { return };
    let python = match python() {
        Some(p) => p,
        None => {
            let Some(chosen) = rfd::FileDialog::new().set_title("Choose Python 3 executable").pick_file() else { return };
            wavy_script::settings::app_set("", "python", &V::from(chosen.to_string_lossy().as_ref()));
            chosen
        }
    };
    let warn = |text: String| {
        rfd::MessageDialog::new().set_title("Python").set_description(text).set_level(rfd::MessageLevel::Warning).show();
    };
    let mut child = match std::process::Command::new(&python).arg(&script).stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped()).spawn() {
        Ok(c) => c,
        Err(e) => return warn(e.to_string()),
    };
    let project = wavy_core::project::write_project(&s.scene, true);
    if let Some(mut input) = child.stdin.take() {
        // Written beside, so a tool that reads only part of it cannot hold
        // the program up.
        std::thread::spawn(move || {
            let _ = input.write_all(&project);
        });
    }
    // Its output read as it comes, so a full pipe never stops it.
    let read = |pipe: Option<Box<dyn std::io::Read + Send>>| {
        std::thread::spawn(move || {
            let mut out = Vec::new();
            if let Some(mut p) = pipe {
                let _ = p.read_to_end(&mut out);
            }
            out
        })
    };
    let out = read(child.stdout.take().map(|p| Box::new(p) as Box<dyn std::io::Read + Send>));
    let err = read(child.stderr.take().map(|p| Box::new(p) as Box<dyn std::io::Read + Send>));
    let began = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) if began.elapsed() >= Duration::from_secs(15) => {
                let _ = child.kill();
                let _ = child.wait();
                break None;
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(20)),
            Err(_) => break None,
        }
    };
    let (stdout, stderr) = (out.join().unwrap_or_default(), err.join().unwrap_or_default());
    let Some(status) = status else { return warn("Tool exceeded 15 seconds".into()) };
    if !status.success() {
        return warn(String::from_utf8_lossy(&stderr).chars().take(4000).collect());
    }
    let doc = wavy_core::json::parse(&stdout);
    let commands = match Json::read(&doc, doc.root()) {
        Json::Object(o) => o.get("commands").and_then(Json::as_array).map(<[Json]>::to_vec),
        _ => None,
    };
    let Some(commands) = commands else { return warn("Tool must return JSON {commands:[...]} on stdout".into()) };
    let mut done = s.scene.clone();
    match wavy_core::edit::apply_tool_commands(&mut done, &commands) {
        Ok(()) => {
            s.change(|scene| *scene = done);
            if s.scene.selected >= 0 {
                s.chosen = Some(s.scene.selected as usize);
            }
            s.status = "Python tool applied".into();
        }
        Err(why) => {
            rfd::MessageDialog::new().set_title("Tool rejected").set_description(why).set_level(rfd::MessageLevel::Warning).show();
        }
    }
}

/// Layer > Save Look as LUT File: what the layer's colour effects do to each
/// colour, as a 33-point .cube table to take to another program.
pub fn save_look_as_lut(s: &mut State) {
    let Some(li) = s.chosen.filter(|&i| i < s.scene.layers.len()) else {
        s.status = "Select the layer whose look to save: an Effect Layer with a grade, or any layer with colour effects.".into();
        return;
    };
    let mut name: String = s.scene.layers[li].name.to_string().trim().chars().map(|c| if "\\/:*?\"<>|".contains(c) { '_' } else { c }).collect();
    if name.is_empty() {
        name = "Look".into();
    }
    let scene = s.scene.clone();
    let look = match s.renderer_ready().look_as_lut(&scene, li, 33) {
        Ok(look) => look,
        Err(why) => {
            s.status = format!("Nothing saved. {why}");
            return;
        }
    };
    let Some(mut path) = rfd::FileDialog::new().set_title("Save Look as LUT File").set_file_name(format!("{name}.cube")).add_filter("Cube LUT", &["cube"]).save_file() else { return };
    if path.extension().is_none() {
        path.set_extension("cube");
    }
    let file = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    s.status = match std::fs::write(&path, look.cube.as_bytes()) {
        Ok(()) => format!(
            "{}'s look saved as a {}-point LUT, {file}{}.",
            scene.layers[li].name,
            look.side,
            if look.spread { " (its blur, glow and shadow left out: a LUT holds colour only)" } else { "" }
        ),
        Err(_) => format!("Nothing saved. Could not write {}.", path.display()),
    };
}
