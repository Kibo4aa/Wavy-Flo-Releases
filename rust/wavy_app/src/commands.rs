//! The commands of the menus past the basics (app.rs and layerops.rs have
//! those): files and recent projects, selections, markers, layer order,
//! keys at the playhead, type and view helpers. Each does what the Qt
//! program's command does (main.cpp), one undo step.

use std::collections::{BTreeSet, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use eframe::egui;
use wavy_core::project::frame::Frames;
use wavy_core::project::{slot, Json, Layer, Marker, Scene, Wtf8};
use wavy_script::{places, V};

use crate::app::State;
use crate::edit;

fn plural(n: usize) -> &'static str {
    if n == 1 {
        ""
    } else {
        "s"
    }
}

// ---- Files -----------------------------------------------------------------------------

const RECENT: usize = 10;

pub fn recent_list() -> Vec<String> {
    match wavy_script::settings::app_get("recent", "projects") {
        V::List(items) => items.iter().map(V::string).filter(|p| !p.is_empty()).collect(),
        V::Str(t) => vec![t.to_string()].into_iter().filter(|p| !p.is_empty() && !p.starts_with("@Invalid")).collect(),
        _ => Vec::new(),
    }
}

fn set_recent(mut list: Vec<String>) {
    list.retain(|p| !p.is_empty());
    list.truncate(RECENT);
    wavy_script::settings::app_set("recent", "projects", &V::List(list.into_iter().map(V::from).collect()));
}

/// The project just opened or saved, at the head of Open Recent.
pub fn note_recent(path: &Path) {
    let full = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf()).to_string_lossy().replace('\\', "/");
    let mut list = recent_list();
    list.retain(|kept| kept.replace('\\', "/").to_lowercase() != full.to_lowercase());
    list.insert(0, full);
    set_recent(list);
}

pub fn clear_recent(s: &mut State) {
    set_recent(Vec::new());
    s.status = "The list of recent projects is cleared. The projects themselves are not touched.".into();
}

pub fn open_recent(s: &mut State, path: &str) {
    if !Path::new(path).exists() {
        let mut list = recent_list();
        list.retain(|p| p != path);
        set_recent(list);
        s.status = format!("Not found any more, so taken off the list: {path}");
        return;
    }
    if s.let_go() {
        s.open_noted(PathBuf::from(path));
    }
}

/// File > Save a Copy: written elsewhere, the open project left as it was.
pub fn save_copy(s: &mut State) {
    let name = s.path.as_ref().and_then(|p| p.file_stem()).map_or("Untitled".to_string(), |n| n.to_string_lossy().into_owned());
    let mut dialog = rfd::FileDialog::new().add_filter("Wavy-Flo project", &["wavyflo"]).set_title("Save a Copy").set_file_name(format!("{name} copy.wavyflo"));
    if let Some(folder) = s.path.as_ref().and_then(|p| p.parent()) {
        dialog = dialog.set_directory(folder);
    }
    let Some(path) = dialog.save_file() else { return };
    let (was, dirty) = (s.path.clone(), s.dirty);
    s.save_to(path.clone());
    let saved = !s.dirty;
    s.path = was;
    s.dirty = dirty;
    if saved {
        let open = s.path.as_ref().and_then(|p| p.file_name()).map_or("unsaved".to_string(), |n| n.to_string_lossy().into_owned());
        s.status = format!("A copy is saved as {}. The open project is still {open}.", path.display());
    }
}

/// The next version of a project's name: a number at the end goes up by
/// one, as wide as it was; a name without one gets _01. A name taken is
/// passed over.
fn incremented(path: &Path) -> Option<PathBuf> {
    let folder = path.parent()?;
    let stem = path.file_stem()?.to_string_lossy().into_owned();
    let ending = path.extension().map_or("wavyflo".to_string(), |e| e.to_string_lossy().into_owned());
    let digits = stem.chars().rev().take_while(char::is_ascii_digit).count();
    let head = &stem[..stem.len() - digits];
    let marked = head.ends_with([' ', '_', '-', 'v', 'V']);
    let (head, mut number, width) = if digits > 0 && digits <= 9 && marked {
        (head.to_string(), stem[stem.len() - digits..].parse::<u64>().unwrap_or(0), digits)
    } else {
        (format!("{stem}_"), 0, 2)
    };
    for _ in 0..100_000 {
        number += 1;
        let candidate = folder.join(format!("{head}{number:0width$}.{ending}"));
        if !candidate.exists() {
            return Some(candidate);
        }
    }
    None
}

pub fn increment_and_save(s: &mut State) {
    let Some(path) = s.path.clone() else {
        s.save_as();
        return;
    };
    let was = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let Some(next) = incremented(&path) else { return };
    s.save_to(next.clone());
    if !s.dirty {
        s.status = format!("Saved as {}. {was} is kept as it was last saved.", next.file_name().unwrap_or_default().to_string_lossy());
    }
}

/// Back to the project as last saved: one undo step.
pub fn revert(s: &mut State) {
    let Some(path) = s.path.clone().filter(|p| p.exists()) else {
        s.status = if s.path.is_none() { "This project has not been saved yet, so there is nothing to go back to.".into() } else { "The saved project is no longer there.".into() };
        return;
    };
    if !s.dirty {
        s.status = "Nothing has changed since the project was saved.".into();
        return;
    }
    let read = std::fs::read(&path).map_err(|e| e.to_string()).and_then(|text| wavy_core::project::read_project(&text));
    match read {
        Ok(mut saved) => {
            s.history.checkpoint(&s.scene);
            saved.frame = s.scene.frame.clamp(0.0, f64::from((saved.frames - 1).max(0)));
            s.scene = saved;
            s.playing = None;
            s.group = Wtf8::new();
            s.picked.clear();
            s.keys.clear();
            s.chosen = s.chosen.filter(|&c| c < s.scene.layers.len());
            s.changes += 1;
            s.dirty = false;
            s.status = "Back to the project as it was last saved. Undo brings the changes back.".into();
        }
        Err(why) => s.status = format!("The saved project could not be read: {why}"),
    }
}

pub fn show_project(s: &mut State) {
    match s.path.as_ref().filter(|p| p.exists()) {
        Some(p) => {
            places::reveal(p);
        }
        None => s.status = "Save the project first: it is not in a folder yet.".into(),
    }
}

pub fn autosave_minutes(s: &State) -> u32 {
    s.autosave.as_ref().map_or(0, |a| a.minutes)
}

pub fn set_autosave(s: &mut State, minutes: u32) {
    if let Some(a) = s.autosave.as_mut() {
        a.minutes = minutes;
    }
    wavy_script::settings::set_app_int("autosave", "minutes", i64::from(minutes));
    s.status = if minutes == 0 { "Autosave is off.".into() } else { format!("Unsaved work is copied aside every {minutes} minute{}.", plural(minutes as usize)) };
}

pub fn open_autosave_folder(s: &mut State) {
    let folder = crate::autosave::folder();
    let _ = std::fs::create_dir_all(&folder);
    if !places::open(&folder) {
        s.status = format!("The folder is {}", folder.display());
    }
}

/// Footage read again from disk. A run of pictures is looked for again:
/// rendered on, or cut short, it is from now on the pictures its folder has.
pub fn reload_footage(s: &mut State) {
    let runs: Vec<(String, String)> = {
        let layers = s.scene.layers.iter().filter(|l| l.kind == "video").map(|l| l.path.to_string());
        let assets = s.scene.assets.iter().filter_map(Json::as_object).filter(|o| o.text("type") == "video").map(|o| o.text("path").to_string());
        let mut seen = HashSet::new();
        layers
            .chain(assets)
            .filter(|p| wavy_media::sequence::is_image_sequence_name(p) && seen.insert(p.to_lowercase()))
            .filter_map(|was| {
                let (now, _) = wavy_media::sequence::image_sequence_of(&wavy_media::sequence::footage_first_file(&was))?;
                (now.to_lowercase() != was.replace('\\', "/").to_lowercase()).then_some((was, now))
            })
            .collect()
    };
    if !runs.is_empty() {
        s.change(|scene| {
            for (was, now) in &runs {
                crate::sequences::retime(scene, was, now, 0.0);
            }
        });
    }
    crate::proxies::recheck_proxies();
    #[cfg(any(windows, target_vendor = "apple", target_os = "android"))]
    s.media.forget_files();
    if let Some(r) = s.renderer.as_mut() {
        r.forget_files();
    }
    s.live.files += 1;
    s.prerender.clear();
    s.changes += 1;
    s.status = "Footage reloaded.".into();
}

/// File > Footage > Reload Changed Footage Automatically: the files the
/// project reads looked at every second and a half; one saved in another
/// program is read again once its writes have stopped.
#[derive(Default)]
pub struct Watch {
    pub on: bool,
    seen: std::collections::HashMap<String, (Option<std::time::SystemTime>, u64)>,
    changed: Option<std::time::Instant>,
    looked: Option<std::time::Instant>,
}

impl Watch {
    /// As the program last had it (on, unless switched off).
    pub fn from_settings() -> Watch {
        let kept = wavy_script::settings::app_get("footage", "autoReload");
        Watch { on: kept.is_undef() || kept.string() != "false", ..Watch::default() }
    }

    /// The paths looked at again: true when a change has settled.
    pub fn look(&mut self, paths: &[String], now: std::time::Instant) -> bool {
        if self.looked.is_none_or(|at| now.duration_since(at).as_millis() >= if self.changed.is_some() { 400 } else { 1500 }) {
            self.looked = Some(now);
            let mut changed = false;
            let mut seen = std::collections::HashMap::new();
            for path in paths {
                let Ok(file) = std::fs::metadata(path) else { continue };
                if !file.is_file() || file.len() == 0 {
                    // Being put back by a save that replaces it.
                    if let Some(was) = self.seen.get(path) {
                        seen.insert(path.clone(), *was);
                    }
                    continue;
                }
                let is = (file.modified().ok(), file.len());
                changed |= self.seen.get(path).is_some_and(|was| *was != is);
                seen.insert(path.clone(), is);
            }
            self.seen = seen;
            if changed {
                // A save comes in several writes: read once they stop.
                self.changed = Some(now);
                return false;
            }
        }
        if self.changed.is_some_and(|at| now.duration_since(at).as_millis() >= 400) {
            self.changed = None;
            return true;
        }
        false
    }
}

/// The files the project reads, each once.
fn read_paths(s: &State) -> Vec<String> {
    let layers = s.scene.layers.iter().filter(|l| matches!(l.kind.as_bytes(), b"image" | b"video" | b"audio")).map(|l| l.path.to_string());
    let assets = s
        .scene
        .assets
        .iter()
        .filter_map(Json::as_object)
        .filter(|o| ["image", "video", "audio", "data"].contains(&o.text("type").to_string().as_str()))
        .map(|o| o.text("path").to_string());
    let mut seen = HashSet::new();
    layers.chain(assets).filter(|p| !p.is_empty() && !p.starts_with("data:") && seen.insert(p.to_lowercase())).collect()
}

/// Called every pass over the window.
pub fn watch_footage(ctx: &eframe::egui::Context, s: &mut State) {
    if !s.watch.on {
        return;
    }
    let paths = read_paths(s);
    if paths.is_empty() {
        return;
    }
    // Not under a hand still dragging: a moment later instead.
    if !ctx.input(|i| i.pointer.any_down()) && s.watch.look(&paths, std::time::Instant::now()) {
        reload_footage(s);
        s.status = format!("Changed on disk, {}", s.status.replace("Footage reloaded.", "footage read again."));
    }
    ctx.request_repaint_after(std::time::Duration::from_millis(if s.watch.changed.is_some() { 450 } else { 1600 }));
}

pub fn toggle_watch(s: &mut State) {
    s.watch = Watch { on: !s.watch.on, ..Watch::default() };
    wavy_script::settings::app_set("footage", "autoReload", &wavy_script::V::from(s.watch.on.to_string()));
}

fn layer_path(s: &State) -> Option<PathBuf> {
    let l = s.scene.layers.get(s.chosen?)?;
    (!l.path.is_empty()).then(|| PathBuf::from(l.path.to_string()))
}

/// Edit > Edit Original: the layer's file in the program it belongs to.
pub fn edit_original(s: &mut State) {
    match layer_path(s).filter(|p| p.exists()) {
        Some(p) => {
            places::open(&p);
        }
        None => s.status = "Select a layer made from a file.".into(),
    }
}

pub fn reveal_source(s: &mut State) {
    match layer_path(s).filter(|p| p.exists()) {
        Some(p) => {
            places::reveal(&p);
        }
        None => s.status = "Select a layer made from a file.".into(),
    }
}

// ---- Selection -------------------------------------------------------------------------

/// The layers of the group being edited that `wanted` takes, selected.
fn choose(s: &mut State, wanted: impl Fn(&Layer) -> bool, what: &str) {
    let found: Vec<usize> = (0..s.scene.layers.len()).filter(|&i| s.scene.layers[i].group_id == s.group && wanted(&s.scene.layers[i])).collect();
    if found.is_empty() {
        s.status = format!("No {what}.");
        return;
    }
    s.picked = found.iter().copied().collect();
    s.chosen = found.first().copied();
    s.scene.selected = s.chosen.map_or(-1, |c| c as i32);
    s.status = format!("{} {what} selected.", found.len());
}

/// Edit > Select: 0 invert, 1 children, 2 parent, 3 same kind, 4 same label.
pub fn select_related(s: &mut State, how: u8) {
    let now = s.targets();
    if how != 0 && now.is_empty() {
        s.status = "Select a layer first.".into();
        return;
    }
    let layers = s.scene.layers.clone();
    let ids: HashSet<Wtf8> = now.iter().map(|&i| layers[i].id.clone()).collect();
    match how {
        0 => choose(s, |l| !ids.contains(&l.id), "other layers"),
        1 => {
            let mut family = ids.clone();
            let mut found = HashSet::new();
            loop {
                let before = family.len();
                for l in &layers {
                    if !l.parent_id.is_empty() && family.contains(&l.parent_id) && !family.contains(&l.id) {
                        family.insert(l.id.clone());
                        found.insert(l.id.clone());
                    }
                }
                if family.len() == before {
                    break;
                }
            }
            choose(s, |l| found.contains(&l.id), "child layers");
        }
        2 => {
            let parents: HashSet<Wtf8> = now.iter().map(|&i| layers[i].parent_id.clone()).filter(|p| !p.is_empty()).collect();
            choose(s, |l| parents.contains(&l.id), "parent layers");
        }
        3 => {
            let kinds: HashSet<Wtf8> = now.iter().map(|&i| layers[i].kind.clone()).collect();
            choose(s, |l| kinds.contains(&l.kind), "layers of that kind");
        }
        _ => {
            let labels: Vec<Option<(u16, u16, u16)>> = now.iter().map(|&i| {
                let c = layers[i].label_color;
                c.is_valid().then_some((c.red, c.green, c.blue))
            }).collect();
            choose(
                s,
                |l| {
                    let c = l.label_color;
                    labels.contains(&c.is_valid().then_some((c.red, c.green, c.blue)))
                },
                "layers with that label",
            );
        }
    }
}

// ---- Keyframe labels ----------------------------------------------------------------------

/// The picked keys that are still there.
fn picked_keys_there(s: &State) -> Vec<(usize, usize, usize)> {
    s.keys.iter().copied().filter(|&(li, p, k)| s.scene.layers.get(li).and_then(|l| l.at(p)).is_some_and(|c| k < c.keys.len())).collect()
}

/// The label all the picked keys share (chosenKeyframeLabel); None when they
/// differ or none is picked.
pub fn picked_key_label(s: &State) -> Option<u8> {
    let mut shared = None;
    for (li, p, k) in picked_keys_there(s) {
        let label = s.scene.layers[li].at(p)?.keys.keys()[k].label;
        if shared.is_some_and(|was| was != label) {
            return None;
        }
        shared = Some(label);
    }
    shared
}

/// labelSelectedKeyframes: how many keys changed.
pub fn label_picked_keys(s: &mut State, label: u8) -> usize {
    let label = label.min(edit::LABEL_COLOURS.len() as u8);
    let keys = picked_keys_there(s);
    if keys.is_empty() {
        s.status = "Choose keyframes in the timeline to give them a label.".into();
        return 0;
    }
    let changed = keys.iter().filter(|&&(li, p, k)| s.scene.layers[li].at(p).is_some_and(|c| c.keys.keys()[k].label != label)).count();
    if changed > 0 {
        let picked = keys.clone();
        s.change(|scene| {
            for (li, p, k) in picked {
                if let Some(c) = std::sync::Arc::make_mut(&mut scene.layers[li]).at_mut(p) {
                    c.keys.edit(|list| list.keys_mut()[k].label = label);
                }
            }
        });
    }
    let (count, s_) = (keys.len(), if keys.len() == 1 { "" } else { "s" });
    s.status = match label {
        0 => format!("{count} keyframe{s_} without a label."),
        n => format!("{count} keyframe{s_} labelled {}.", edit::LABEL_COLOURS[usize::from(n) - 1].0),
    };
    changed
}

/// selectKeyframeLabelGroup: every key of the Main (or the group being
/// edited) with that label picked, their layers opened to them.
pub fn select_key_label_group(s: &mut State, label: u8) -> usize {
    let mut keys = std::collections::BTreeSet::new();
    let mut keyed = Vec::new();
    for (li, l) in s.scene.layers.iter().enumerate() {
        if l.group_id != s.group {
            continue;
        }
        let before = keys.len();
        for p in edit::animated_slots(l) {
            for (k, key) in l.at(p).map(|c| c.keys.keys()).unwrap_or_default().iter().enumerate() {
                if key.label == label {
                    keys.insert((li, p, k));
                }
            }
        }
        if keys.len() > before {
            keyed.push(li);
        }
    }
    let which = match label {
        0 => "without a label".to_string(),
        n => format!("labelled {}", edit::LABEL_COLOURS[usize::from(n) - 1].0),
    };
    if keys.is_empty() {
        s.status = if label == 0 { "Every keyframe in this Main has a label.".into() } else { format!("No keyframe in this Main is {which}.") };
        return 0;
    }
    for &li in &keyed {
        crate::timeline::show_only(s, li, &[-2]);
    }
    let count = keys.len();
    s.status = format!(
        "Select Label Group: {count} keyframe{} {which}, on {} layer{}.",
        if count == 1 { "" } else { "s" },
        keyed.len(),
        if keyed.len() == 1 { "" } else { "s" }
    );
    s.keys = keys;
    count
}

/// Animation > Keyframe Label and the keyframe menu's Label.
pub fn key_label_menu(ui: &mut egui::Ui, s: &mut State) {
    let any = !picked_keys_there(s).is_empty();
    let shared = picked_key_label(s);
    let mark = |ui: &mut egui::Ui, s: &mut State, n: u8, name: String, ink: Option<egui::Color32>| {
        ui.horizontal(|ui| {
            match ink {
                Some(ink) => ui.colored_label(ink, "\u{25A0}"),
                None => ui.label("\u{25A1}"),
            };
            if ui.add_enabled(any, egui::Button::selectable(shared == Some(n), name)).clicked() {
                label_picked_keys(s, n);
                ui.close();
            }
        });
    };
    mark(ui, s, 0, "None".into(), None);
    ui.separator();
    for (n, (name, hex)) in edit::LABEL_COLOURS.iter().enumerate() {
        let [r, g, b, _] = wavy_core::project::Color::from_str(hex).rgba_f();
        let ink = egui::Color32::from_rgb((r * 255.0) as u8, (g * 255.0) as u8, (b * 255.0) as u8);
        mark(ui, s, n as u8 + 1, format!("{}. {name}", n + 1), Some(ink));
    }
    ui.separator();
    // The first picked key's label names the group.
    let group = picked_keys_there(s).first().and_then(|&(li, p, k)| s.scene.layers[li].at(p).map(|c| c.keys.keys()[k].label));
    if ui.add_enabled(group.is_some(), egui::Button::new("Select Label Group")).clicked() {
        select_key_label_group(s, group.unwrap_or(0));
        ui.close();
    }
}

/// Edit > Select All Keyframes: every key of the selected layers.
pub fn select_all_keys(s: &mut State) {
    let layers = s.targets();
    if layers.is_empty() {
        s.status = "Select a layer first.".into();
        return;
    }
    s.keys.clear();
    for li in layers {
        for p in edit::animated_slots(&s.scene.layers[li]) {
            if let Some(c) = s.scene.layers[li].at(p) {
                for k in 0..c.keys.len() {
                    s.keys.insert((li, p, k));
                }
            }
        }
    }
    s.status = format!("{} keyframes selected.", s.keys.len());
}

/// Edit > Select > Select Previous / Following / Equal Keyframes, from those
/// chosen, on their own properties.
pub fn select_related_keys(s: &mut State, how: i32) {
    if s.keys.is_empty() {
        s.status = "That starts from a chosen keyframe: choose one first.".into();
        return;
    }
    let chosen: Vec<(usize, usize, usize)> = s.keys.iter().copied().collect();
    let mut more = s.keys.clone();
    let mut done: HashSet<(usize, usize)> = HashSet::new();
    for &(li, p, _) in &chosen {
        if !done.insert((li, p)) {
            continue;
        }
        let Some(curve) = s.scene.layers.get(li).and_then(|l| l.at(p)) else { continue };
        let keys = curve.keys.keys();
        let picked: Vec<usize> = chosen.iter().filter(|c| c.0 == li && c.1 == p && c.2 < keys.len()).map(|c| c.2).collect();
        let first = picked.iter().map(|&k| keys[k].frame).fold(f64::MAX, f64::min);
        let last = picked.iter().map(|&k| keys[k].frame).fold(f64::MIN, f64::max);
        let held: Vec<f64> = picked.iter().map(|&k| keys[k].value).collect();
        for (j, key) in keys.iter().enumerate() {
            let take = match how {
                -1 => key.frame < first - 1e-9,
                1 => key.frame > last + 1e-9,
                _ => held.iter().any(|&v| (key.value - v).abs() <= 1e-6 * v.abs().max(1.0)),
            };
            if take {
                more.insert((li, p, j));
            }
        }
    }
    s.status = format!("{} keyframes selected.", more.len());
    s.keys = more;
}

// ---- Text style ------------------------------------------------------------------------

/// Edit > Copy Special > Copy Text Style: the look of a text layer kept for others.
pub fn copy_text_style(s: &mut State) {
    let from = s.chosen.into_iter().chain(s.targets()).find(|&i| s.scene.layers.get(i).is_some_and(|l| l.kind == "text"));
    match from {
        Some(i) => {
            s.text_style = Some((*s.scene.layers[i]).clone());
            s.status = format!("The look of {} is copied: Edit > Paste Special > Paste Text Style gives it to the selected text layers.", s.scene.layers[i].name.to_str());
        }
        None => s.status = "Select a text layer: its look is what is copied.".into(),
    }
}

/// Edit > Paste Special > Paste Text Style (pasteTextStyle): the copied look given to the
/// selected text layers that are not locked -- face, size, colour, spacing,
/// case, alignment, font features, strokes and paragraph spacing -- their
/// words left as they are. Letters formatted apart take the copied look all
/// alike: the copied text's first letter's, when it was formatted letter by
/// letter. One undo step.
pub fn paste_text_style(s: &mut State) {
    let Some(from) = s.text_style.clone() else {
        s.status = "Copy a text layer's look first: Edit > Copy Special > Copy Text Style.".into();
        return;
    };
    let targets: Vec<usize> = s.targets().into_iter().filter(|&i| s.scene.layers[i].kind == "text" && !s.scene.layers[i].locked).collect();
    if targets.is_empty() {
        s.status = "Select the text layers to give the look to.".into();
        return;
    }
    let n = targets.len();
    // copyTextStyle's textStyleLetters: the copied text's first letter's look.
    let letters = crate::richtext::letters_of(&from).and_then(|all| all.into_iter().next()).map(|(_, look)| look);
    s.change(|scene| {
        for i in targets {
            let l = Arc::make_mut(&mut scene.layers[i]);
            l.font = from.font.clone();
            l.font_style = from.font_style.clone();
            l.font_size = from.font_size;
            l.tracking = from.tracking;
            l.leading = from.leading;
            l.color = from.color;
            l.bold = from.bold;
            l.faux_bold = from.faux_bold;
            l.faux_italic = from.faux_italic;
            l.capitals = from.capitals;
            l.align = from.align;
            l.stroke_color = from.stroke_color;
            l.stroke_width = from.stroke_width;
            l.stroke_mode = from.stroke_mode;
            l.text_strokes = from.text_strokes.clone();
            l.text_stroke_only = from.text_stroke_only;
            // The font's features, the emoji's colours and the paragraph
            // spacing, kept among the layer's own settings.
            for key in ["fontFeatures", "plainEmoji", "paragraphSpace", "indentStart", "indentEnd", "indentFirst"] {
                match from.extra.get(key) {
                    Some(v) => l.extra.insert(key, v.clone()),
                    None => {
                        l.extra.remove(key);
                    }
                }
            }
            l.rich_html = Wtf8::new();
            if let Some(look) = &letters {
                crate::richtext::all_alike(l, look);
            }
        }
    });
    s.status = format!("{n} text layer{} given the look of {}. Undo puts theirs back.", plural(n), from.name.to_str());
}

fn texts(s: &State) -> Vec<usize> {
    s.targets().into_iter().filter(|&i| s.scene.layers[i].kind == "text").collect()
}

/// Layer > Change Case: 0 UPPERCASE, 1 lowercase, 2 Title, 3 Sentence -- the
/// words of the selected text layers, or of every one with none selected, each
/// letter keeping its look.
pub fn change_case(s: &mut State, mode: u8) {
    const NAMED: [&str; 4] = ["UPPERCASE", "lowercase", "Title Case", "Sentence case"];
    let picked = s.targets();
    let targets = if picked.is_empty() {
        (0..s.scene.layers.len()).filter(|&i| s.scene.layers[i].group_id == s.group).collect()
    } else {
        picked
    };
    let open: Vec<usize> = targets.into_iter().filter(|&i| {
        let l = &s.scene.layers[i];
        l.kind == "text" && !l.locked && wavy_core::project::frame::text_expression(l).is_none()
    }).collect();
    let cased = |t: &str| match mode {
        0 => t.to_uppercase(),
        1 => t.to_lowercase(),
        2 => {
            let mut out = String::with_capacity(t.len());
            let mut inside = false;
            for c in t.chars() {
                if c.is_alphabetic() {
                    if inside {
                        out.extend(c.to_lowercase());
                    } else {
                        out.extend(c.to_uppercase());
                    }
                    inside = true;
                } else {
                    out.push(c);
                    inside = c == '\'' && inside;
                }
            }
            out
        }
        _ => {
            let mut out = String::with_capacity(t.len());
            let mut starting = true;
            for c in t.chars() {
                if c.is_alphabetic() {
                    if starting {
                        out.extend(c.to_uppercase());
                        starting = false;
                    } else {
                        out.extend(c.to_lowercase());
                    }
                } else {
                    out.push(c);
                    if matches!(c, '.' | '!' | '?' | '\n') {
                        starting = true;
                    }
                }
            }
            out
        }
    };
    let changes: Vec<(usize, String)> = open.iter().filter_map(|&i| {
        let before = s.scene.layers[i].text.to_string();
        let now = cased(&before);
        (now != before).then_some((i, now))
    }).collect();
    if changes.is_empty() {
        s.status = if open.is_empty() { "Select the text layers to change, or none for every one.".into() } else { format!("The words are in {} already.", NAMED[usize::from(mode.min(3))]) };
        return;
    }
    s.change(|scene| {
        for (i, now) in &changes {
            let l = Arc::make_mut(&mut scene.layers[*i]);
            crate::richtext::recased(l, now);
            edit::follow_text_name(l);
        }
    });
    s.status = format!("{} text layer{} in {}.", changes.len(), if changes.len() == 1 { "" } else { "s" }, NAMED[usize::from(mode.min(3))]);
}

/// What the type keys and Layer > Type change.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum TypeChange {
    /// Pixels added to every letter's size.
    Size(f64),
    /// Thousandths of the layer's size added to its tracking.
    Tracking(f64),
    ResetTracking,
    /// Pixels of the layer's size added to its leading.
    Leading(f64),
    /// 0 left, 1 centred, 2 right, 3 justified.
    Align(i32),
    /// All Capitals on or off.
    Capitals,
}

impl TypeChange {
    /// A setting of the whole layer's, never of chosen letters alone.
    fn layered(self) -> bool {
        matches!(self, TypeChange::Tracking(_) | TypeChange::ResetTracking | TypeChange::Leading(_) | TypeChange::Align(_))
    }

    fn whole(self, l: &mut wavy_core::project::Layer, capitals: bool) {
        match self {
            TypeChange::Size(by) => l.font_size = (l.font_size + by).max(1.0),
            TypeChange::Tracking(by) => l.tracking += by / 1000.0 * l.font_size,
            TypeChange::ResetTracking => l.tracking = 0.0,
            TypeChange::Leading(by) => l.leading = (l.leading + by / l.font_size.max(1.0)).clamp(0.25, 10.0),
            TypeChange::Align(to) => l.align = to.clamp(0, 3),
            TypeChange::Capitals => l.capitals = i32::from(capitals),
        }
    }

    /// The same for a letter styled on its own, `base` the layer's look before.
    fn letter(self, style: &mut wavy_render::rich::Style, base: &wavy_render::rich::Style, capitals: bool) {
        match self {
            TypeChange::Size(by) => style.size = Some((style.size.or(base.size).unwrap_or(1.0) + by).max(1.0).round()),
            TypeChange::Capitals => style.capitals = Some(u8::from(capitals)),
            _ => {}
        }
    }
}

/// What a type key does: while a text is typed into, to its chosen letters,
/// or with none chosen to all of them and the layer's own settings; otherwise
/// to every selected text layer, the letters of one styled letter by letter
/// too (changeType).
pub fn change_type(s: &mut State, what: TypeChange) {
    let typing = s.viewer.typing.as_ref().map(|t| (t.layer.clone(), t.chosen.clone()));
    if let Some((id, chosen)) = typing {
        let Some(li) = s.scene.layers.iter().position(|l| l.id == id && l.kind == "text") else { return };
        let chosen = chosen.filter(|_| !what.layered());
        let l = Arc::make_mut(&mut s.scene.layers[li]);
        let base = wavy_render::rich::layer_style(l);
        let own = l.capitals.clamp(0, 3) as u8;
        // All Capitals off when what it works on is all capitals already.
        let on = match &chosen {
            Some(range) => {
                let letters = crate::richtext::letters_of(l);
                !range.clone().all(|k| letters.as_ref().and_then(|v| v.get(k)).is_none_or(|(c, st)| *c == '\n' || st.capitals.unwrap_or(own) == 1) && (letters.is_some() || own == 1))
            }
            None => l.capitals != 1,
        };
        match chosen {
            Some(range) => crate::richtext::restyle(l, range.start, range.end, &|st| what.letter(st, &base, on)),
            None => {
                what.whole(l, on);
                if !what.layered() && !l.rich_html.is_empty() {
                    crate::richtext::restyle(l, 0, usize::MAX, &|st| what.letter(st, &base, on));
                }
            }
        }
        s.mark();
        return;
    }
    let targets = texts(s);
    if targets.is_empty() {
        s.status = "Select a text layer, or type into one, first.".into();
        return;
    }
    let on = s.scene.layers[targets[0]].capitals != 1;
    s.change(|scene| {
        for i in targets {
            let l = Arc::make_mut(&mut scene.layers[i]);
            // Read with the settings it had, so letters that take theirs from
            // the layer change from what they were.
            let base = wavy_render::rich::layer_style(l);
            what.whole(l, on);
            if !what.layered() && !l.rich_html.is_empty() {
                crate::richtext::restyle(l, 0, usize::MAX, &|st| what.letter(st, &base, on));
            }
        }
    });
}

/// Layer > Type: 0 larger, 1 smaller, 2 much larger, 3 much smaller, 4 wider
/// tracking, 5 tighter, 6 reset tracking, 7 lines further, 8 closer, 9-12
/// align left/centre/right/justify, 13 all capitals.
pub fn type_step(s: &mut State, what: u8) {
    change_type(s, match what {
        0 => TypeChange::Size(2.0),
        1 => TypeChange::Size(-2.0),
        2 => TypeChange::Size(10.0),
        3 => TypeChange::Size(-10.0),
        4 => TypeChange::Tracking(20.0),
        5 => TypeChange::Tracking(-20.0),
        6 => TypeChange::ResetTracking,
        7 => TypeChange::Leading(2.0),
        8 => TypeChange::Leading(-2.0),
        9..=12 => TypeChange::Align(i32::from(what - 9)),
        _ => TypeChange::Capitals,
    });
}

// ---- Time and markers ------------------------------------------------------------------

/// Main > Next / Previous Edit Point: the layers' ins and outs.
pub fn edit_point(s: &mut State, direction: i32) {
    let last = f64::from((s.scene.frames - 1).max(0));
    let mut points = vec![0.0, last];
    for l in &s.scene.layers {
        if l.group_id != s.group || l.is_structure() {
            continue;
        }
        points.push(l.start.clamp(0.0, last));
        points.push((l.start + l.duration).clamp(0.0, last));
    }
    let now = s.scene.frame;
    let target = if direction > 0 {
        points.into_iter().filter(|&p| p > now + 1e-6).fold(None, |m: Option<f64>, p| Some(m.map_or(p, |m| m.min(p))))
    } else {
        points.into_iter().filter(|&p| p < now - 1e-6).fold(None, |m: Option<f64>, p| Some(m.map_or(p, |m| m.max(p))))
    };
    match target {
        Some(f) => {
            s.go_to(f);
            s.status = format!("Edit point at frame {f:.0}");
        }
        None => s.status = if direction > 0 { "No edit point after the playhead.".into() } else { "No edit point before the playhead.".into() },
    }
}

fn sort_markers(markers: &mut [Marker]) {
    markers.sort_by(|a, b| a.frame.total_cmp(&b.frame));
}

/// Main > Numbered Markers > Set Marker N at Playhead.
pub fn set_numbered(s: &mut State, number: i32) {
    let at = s.scene.frame.round().clamp(0.0, f64::from((s.scene.frames - 1).max(0)));
    let had = s.scene.markers.iter().position(|m| m.number == number);
    let here = s.scene.markers.iter().position(|m| !m.beat && (m.frame - at).abs() < 0.5);
    if had.is_some_and(|h| (s.scene.markers[h].frame - at).abs() < 0.5) {
        s.status = format!("Marker {number} is here already.");
        return;
    }
    let said = s.change(|scene| {
        let said = if let Some(here) = here {
            if let Some(had) = had {
                scene.markers[had].number = -1;
            }
            scene.markers[here].number = number;
            format!("The marker here is marker {number} now")
        } else if let Some(had) = had {
            scene.markers[had].frame = at;
            format!("Marker {number} moved to the playhead")
        } else {
            scene.markers.push(Marker { frame: at, number, ..Default::default() });
            format!("Marker {number} set at the playhead")
        };
        sort_markers(&mut scene.markers);
        said
    });
    s.status = format!("{said}. The {number} key goes to it.");
}

pub fn go_numbered(s: &mut State, number: i32) {
    match s.scene.markers.iter().find(|m| m.number == number).map(|m| m.frame) {
        Some(f) => s.go_to(f),
        None => s.status = format!("No marker {number} yet: Ctrl+{number} sets it at the playhead."),
    }
}

fn marker_frames(scene: &Scene, from: f64, to: f64) -> Vec<f64> {
    let mut found: Vec<f64> = scene.markers.iter().map(|m| m.frame).filter(|&f| f >= from - 1e-6 && f <= to + 1e-6).collect();
    found.sort_by(f64::total_cmp);
    found.dedup_by(|a, b| (*a - *b).abs() < 1e-6);
    found
}

pub fn split_at_markers(s: &mut State) {
    let mut plan = Vec::new();
    for i in s.targets() {
        let l = &s.scene.layers[i];
        let at: Vec<f64> = marker_frames(&s.scene, l.start, l.start + l.duration).into_iter().filter(|&f| f > l.start + 1e-6 && f < l.start + l.duration - 1e-6).collect();
        if !at.is_empty() {
            plan.push((l.id.clone(), at));
        }
    }
    let cuts: usize = plan.iter().map(|p| p.1.len()).sum();
    if cuts == 0 {
        s.status = if s.scene.markers.is_empty() { "There are no markers to cut on. Add some with *, or detect the beats from the music.".into() } else { "No marker falls inside the selected layers.".into() };
        return;
    }
    let mut pieces: HashSet<Wtf8> = HashSet::new();
    s.change(|scene| {
        for (id, at) in &plan {
            pieces.insert(id.clone());
            for &f in at.iter().rev() {
                let Some(head) = scene.layers.iter().position(|l| &l.id == id) else { break };
                if let Some(tail) = edit::split_layer(scene, head, f) {
                    pieces.insert(scene.layers[tail].id.clone());
                }
            }
        }
    });
    s.picked = (0..s.scene.layers.len()).filter(|&i| pieces.contains(&s.scene.layers[i].id)).collect();
    s.chosen = s.picked.iter().next().copied();
    s.status = format!("{cuts} cut{} on the markers: {} pieces, selected.", plural(cuts), pieces.len());
}

pub fn sequence_to_markers(s: &mut State) {
    let mut layers = s.targets();
    layers.sort_unstable();
    let at = marker_frames(&s.scene, s.scene.frame.round(), f64::from((s.scene.frames - 1).max(0)));
    if layers.is_empty() || at.is_empty() {
        s.status = if layers.is_empty() { "Select the layers to lay on the markers.".into() } else { "There is no marker at or after the playhead to start from.".into() };
        return;
    }
    let placed = layers.len().min(at.len());
    s.change(|scene| {
        for (k, &i) in layers.iter().take(placed).enumerate() {
            let l = Arc::make_mut(&mut scene.layers[i]);
            l.start = at[k];
            if k + 1 < at.len() {
                let span = at[k + 1] - at[k];
                l.duration = if l.kind == "video" || l.kind == "audio" { l.duration.min(span) } else { span };
            }
        }
    });
    let left = layers.len() - placed;
    s.status = if left > 0 { format!("{placed} layers laid on the markers; {left} had no marker left and stay where they are.") } else { format!("{placed} layer{} laid on the markers from the playhead on.", plural(placed)) };
}

fn nearest(at: &[f64], to: f64) -> f64 {
    at.iter().copied().fold(at[0], |best, f| if (f - to).abs() < (best - to).abs() { f } else { best })
}

pub fn snap_layers_to_markers(s: &mut State) {
    let at = marker_frames(&s.scene, -1e9, 1e9);
    if at.is_empty() {
        s.status = "There are no markers to snap to.".into();
        return;
    }
    let moves: Vec<(usize, f64)> = s.targets().into_iter().filter_map(|i| {
        let start = s.scene.layers[i].start;
        let best = nearest(&at, start);
        ((best - start).abs() > 1e-6).then_some((i, best))
    }).collect();
    if moves.is_empty() {
        s.status = "The selected layers start on markers already.".into();
        return;
    }
    let n = moves.len();
    s.change(|scene| {
        for (i, start) in moves {
            Arc::make_mut(&mut scene.layers[i]).start = start;
        }
    });
    s.status = format!("{n} layer{} moved onto the nearest marker.", plural(n));
}

pub fn snap_keys_to_markers(s: &mut State) {
    let at = marker_frames(&s.scene, -1e9, 1e9);
    if at.is_empty() || s.keys.is_empty() {
        s.status = if at.is_empty() { "There are no markers to snap to.".into() } else { "Select the keyframes to snap.".into() };
        return;
    }
    // Each picked key moved by its own distance, the picks followed.
    let picked: Vec<(usize, usize, f64)> = s.keys.iter().filter_map(|&(li, p, k)| s.scene.layers.get(li).and_then(|l| l.at(p)).and_then(|c| c.keys.keys().get(k)).map(|key| (li, p, key.frame))).collect();
    let mut moved = 0;
    let mut next = s.scene.clone();
    let mut now: BTreeSet<(usize, usize, usize)> = BTreeSet::new();
    for &(li, p, frame) in &picked {
        let start = next.layers[li].start;
        let to = nearest(&at, start + frame) - start;
        let index = next.layers[li].at(p).and_then(|c| c.keys.keys().iter().position(|k| (k.frame - frame).abs() < 1e-9));
        if let Some(k) = index {
            let taken = next.layers[li].at(p).is_some_and(|c| c.keys.keys().iter().any(|key| (key.frame - to).abs() < 1e-6));
            if !taken {
                edit::move_keys(&mut next, &[(li, p, k)], to - frame);
                moved += 1;
            }
        }
    }
    for &(li, p, frame) in &picked {
        let start = next.layers[li].start;
        let to = nearest(&at, start + frame) - start;
        if let Some(k) = next.layers[li].at(p).and_then(|c| c.keys.keys().iter().position(|k| (k.frame - to).abs() < 1e-6 || (k.frame - frame).abs() < 1e-9)) {
            now.insert((li, p, k));
        }
    }
    if moved == 0 {
        s.status = "The picked keyframes are on markers already.".into();
        return;
    }
    s.history.checkpoint(&s.scene);
    s.scene = next;
    s.keys = now;
    s.mark();
    s.status = format!("{moved} keyframe{} moved onto the nearest marker.", plural(moved));
}

const MARKER_KINDS: [&str; 5] = ["chapters", "Audacity labels", "CSV", "SubRip subtitles", "WebVTT subtitles"];

fn clock(seconds: f64, mark: char) -> String {
    let ms = (seconds.max(0.0) * 1000.0).round() as i64;
    format!("{:02}:{:02}:{:02}{mark}{:03}", ms / 3_600_000, ms / 60_000 % 60, ms / 1000 % 60, ms % 1000)
}

fn markers_to_text(markers: &[Marker], kind: usize, fps: f64, frames: f64) -> String {
    let fps = fps.max(1.0);
    let seconds = |f: f64| f / fps;
    let simple = |t: &str| t.split_whitespace().collect::<Vec<_>>().join(" ");
    let named = |i: usize| {
        let words = simple(&markers[i].label.to_string());
        if words.is_empty() {
            format!("Marker {}", i + 1)
        } else {
            words
        }
    };
    let cue_end = |i: usize| {
        let m = &markers[i];
        if m.duration > 0.0 {
            return m.frame + m.duration;
        }
        let next = markers.get(i + 1).map_or(m.frame + 2.0 * fps, |n| n.frame);
        (m.frame + 1.0).max(next.min(frames.max(m.frame + 1.0)))
    };
    let mut out = String::new();
    if kind == 2 {
        out.push_str("Name,Start,End,Duration,Colour\n");
    }
    if kind == 4 {
        out.push_str("WEBVTT\n\n");
    }
    for (i, m) in markers.iter().enumerate() {
        match kind {
            0 => {
                let t = (seconds(m.frame) + 1e-9).floor() as i64;
                let at = if t >= 3600 { format!("{}:{:02}:{:02}", t / 3600, t / 60 % 60, t % 60) } else { format!("{}:{:02}", t / 60, t % 60) };
                out.push_str(&format!("{at} {}\n", named(i)));
            }
            1 => out.push_str(&format!("{:.6}\t{:.6}\t{}\n", seconds(m.frame), seconds(m.frame + m.duration), simple(&m.label.to_string()))),
            2 => {
                let mut name = simple(&m.label.to_string());
                if name.contains([',', '"', '\n']) {
                    name = format!("\"{}\"", name.replace('"', "\"\""));
                }
                out.push_str(&format!("{name},{:.3},{:.3},{:.3},{}\n", seconds(m.frame), seconds(m.frame + m.duration), seconds(m.duration), m.color));
            }
            3 => out.push_str(&format!("{}\n{} --> {}\n{}\n\n", i + 1, clock(seconds(m.frame), ','), clock(seconds(cue_end(i)), ','), named(i))),
            _ => out.push_str(&format!("{} --> {}\n{}\n\n", clock(seconds(m.frame), '.'), clock(seconds(cue_end(i)), '.'), named(i))),
        }
    }
    out
}

/// Main > Export Markers: those placed by hand (the beats when there are no
/// others), in the format chosen.
pub fn export_markers(s: &mut State) {
    let mut chosen: Vec<Marker> = s.scene.markers.iter().filter(|m| !m.beat).cloned().collect();
    if chosen.is_empty() {
        chosen = s.scene.markers.clone();
    }
    if chosen.is_empty() {
        s.status = "The Main has no markers to export.".into();
        return;
    }
    sort_markers(&mut chosen);
    let base = s.path.as_ref().and_then(|p| p.file_stem()).map_or("Main".to_string(), |n| n.to_string_lossy().into_owned());
    let Some(path) = rfd::FileDialog::new()
        .set_title("Export Markers")
        .add_filter("Chapters for a video description", &["txt"])
        .add_filter("CSV", &["csv"])
        .add_filter("SubRip subtitles", &["srt"])
        .add_filter("WebVTT subtitles", &["vtt"])
        .set_file_name(format!("{base} markers"))
        .save_file()
    else {
        return;
    };
    let ext = path.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    let kind = match ext.as_str() {
        "csv" => 2,
        "srt" => 3,
        "vtt" => 4,
        _ => 0,
    };
    let path = if ext.is_empty() { path.with_extension("txt") } else { path };
    let mut bytes = markers_to_text(&chosen, kind, f64::from(s.scene.fps), f64::from(s.scene.frames)).into_bytes();
    if kind == 2 {
        bytes.splice(0..0, [0xEF, 0xBB, 0xBF]);
    }
    s.status = match std::fs::write(&path, bytes) {
        Ok(()) => format!("{} marker{} written to {} as {}.", chosen.len(), plural(chosen.len()), path.display(), MARKER_KINDS[kind]),
        Err(_) => format!("Export Markers: {} could not be written.", path.display()),
    };
}

/// A time as other programs write it, in seconds: 83.5, 1:23.5,
/// 01:01:23,500, or timecode with frames last.
fn file_seconds(text: &str, fps: f64) -> Option<f64> {
    let text = text.trim().replace(';', ":");
    if text.is_empty() {
        return None;
    }
    let mut parts: Vec<&str> = text.split(':').collect();
    if parts.len() > 4 {
        return None;
    }
    let mut frames = 0.0;
    if parts.len() == 4 {
        frames = parts.pop()?.parse::<f64>().ok().filter(|f| *f >= 0.0)?;
    }
    let mut seconds = 0.0;
    for part in parts {
        let v = part.replace(',', ".").parse::<f64>().ok().filter(|v| *v >= 0.0)?;
        seconds = seconds * 60.0 + v;
    }
    seconds += frames / fps.max(1.0);
    seconds.is_finite().then_some(seconds)
}

/// The markers a file holds: LRC lyrics and subtitles, an Audacity label
/// track, a CSV, or a chapter list.
fn markers_from_text(content: &str, extension: &str, fps: f64, frames: f64) -> Vec<Marker> {
    let fps = fps.max(1.0);
    let text = content.trim_start_matches('\u{FEFF}').replace("\r\n", "\n").replace('\r', "\n");
    let mut out: Vec<Marker> = Vec::new();
    let mut add = |start: f64, end: f64, name: &str, colour: i32| {
        if !(start >= 0.0) {
            return;
        }
        let frame = (start * fps).round();
        if frame >= frames {
            return;
        }
        let name = name.split_whitespace().collect::<Vec<_>>().join(" ");
        let duration = if end.is_finite() && end > start { ((end - start) * fps).round().min(frames - frame) } else { 0.0 };
        out.push(Marker { frame, label: Wtf8::from(name.chars().take(200).collect::<String>().as_str()), duration, color: colour.clamp(0, 16), ..Default::default() });
    };
    // Subtitle cues (.srt, .vtt, .ass), each with its words and its length.
    if wavy_core::subtitles::looks_like_subtitles(&text) {
        for cue in wavy_core::subtitles::parse_subtitle_cues(&text, " ") {
            add(cue.start, cue.end, &cue.text, 0);
        }
        return out;
    }
    // LRC: [mm:ss.xx] leading the lines.
    let digits = |t: &str| !t.is_empty() && t.bytes().all(|b| b.is_ascii_digit());
    let stamped = |line: &str| {
        let stamp = line.trim_start().strip_prefix('[').and_then(|r| r.split_once(']'));
        stamp.and_then(|(t, _)| t.split_once(':')).is_some_and(|(m, s)| digits(m) && s.split_once(['.', ':']).is_some_and(|(a, b)| digits(a) && digits(b)))
    };
    if extension.eq_ignore_ascii_case("lrc") || text.lines().any(stamped) {
        let (cues, timed) = wavy_core::lyrics::parse_lyric_cues(&text);
        if timed {
            for cue in cues {
                add(cue.start, cue.end, &cue.text, 0);
            }
            return out;
        }
    }
    // An Audacity label track.
    let labels: Vec<(f64, f64, &str)> = text
        .lines()
        .filter(|l| !l.trim().is_empty() && !l.starts_with('\\'))
        .map_while(|l| {
            let mut cells = l.split('\t');
            let a = cells.next()?.trim().parse::<f64>().ok()?;
            let b = cells.next()?.trim().parse::<f64>().ok()?;
            Some((a, b, cells.next().unwrap_or("")))
        })
        .collect();
    let lines = text.lines().filter(|l| !l.trim().is_empty() && !l.starts_with('\\')).count();
    if !labels.is_empty() && labels.len() == lines {
        for (a, b, name) in labels {
            add(a, b, name, 0);
        }
        return out;
    }
    // A CSV whose first line names its columns.
    let head = text.lines().find(|l| !l.trim().is_empty()).unwrap_or("");
    let sep = if head.contains('\t') { '\t' } else if head.matches(';').count() > head.matches(',').count() { ';' } else { ',' };
    let cells = |line: &str| {
        let mut out = Vec::new();
        let mut cell = String::new();
        let mut quoted = false;
        let mut chars = line.chars().peekable();
        while let Some(c) = chars.next() {
            if quoted {
                if c != '"' {
                    cell.push(c);
                } else if chars.peek() == Some(&'"') {
                    cell.push('"');
                    chars.next();
                } else {
                    quoted = false;
                }
            } else if c == '"' {
                quoted = true;
            } else if c == sep {
                out.push(std::mem::take(&mut cell));
            } else {
                cell.push(c);
            }
        }
        out.push(cell);
        out
    };
    let names = cells(head);
    let column = |words: &[&str]| names.iter().position(|n| {
        let n = n.trim().to_lowercase();
        words.iter().any(|w| n == *w || n.starts_with(&format!("{w} ")))
    });
    let name = column(&["name", "label", "title", "marker name", "marker", "description", "comment"]);
    if let Some(start) = column(&["start", "in", "time", "position", "begin", "start time", "timecode"]) {
        let end = column(&["end", "out", "end time", "stop"]);
        let length = column(&["duration", "length"]);
        let colour = column(&["colour", "color"]);
        for line in text.lines().skip_while(|l| l.trim().is_empty()).skip(1).filter(|l| !l.trim().is_empty()) {
            let c = cells(line);
            let get = |at: Option<usize>| at.and_then(|i| c.get(i)).map(String::as_str).unwrap_or("");
            let Some(a) = file_seconds(get(Some(start)), fps) else { continue };
            let b = file_seconds(get(end), fps).or_else(|| file_seconds(get(length), fps).map(|l| a + l)).unwrap_or(-1.0);
            add(a, b, get(name), get(colour).trim().parse().unwrap_or(0));
        }
        return out;
    }
    // Chapters: "0:00 Intro" a line, each lasting to the next.
    let mut parts: Vec<(f64, String)> = Vec::new();
    for line in text.lines() {
        let line = line.trim().trim_start_matches(['(', '[']);
        let Some((at, rest)) = line.split_once(|c: char| c.is_whitespace() || c == ')' || c == ']') else { continue };
        if !at.contains(':') {
            continue;
        }
        if let Some(t) = file_seconds(at, fps) {
            parts.push((t, rest.trim_start_matches([' ', '-', '\u{2013}', '\u{2014}', ':', '|', ')', ']']).to_string()));
        }
    }
    parts.sort_by(|a, b| a.0.total_cmp(&b.0));
    for i in 0..parts.len() {
        let end = parts.get(i + 1).map_or(frames / fps, |n| n.0);
        add(parts[i].0, end, &parts[i].1, 0);
    }
    out
}

/// Main > Import Markers.
pub fn import_markers(s: &mut State) {
    let Some(path) = rfd::FileDialog::new()
        .set_title("Import Markers")
        .add_filter("Markers, cues and lyrics", &["srt", "vtt", "ass", "ssa", "lrc", "txt", "csv", "tsv"])
        .add_filter("All files", &["*"])
        .pick_file()
    else {
        return;
    };
    // Bad UTF-8 replaced, as Qt's fromUtf8 does.
    let Ok(bytes) = std::fs::read(&path) else {
        s.status = format!("{} could not be read.", path.display());
        return;
    };
    let extension = path.extension().map(|x| x.to_string_lossy().into_owned()).unwrap_or_default();
    let found = markers_from_text(&String::from_utf8_lossy(&bytes), &extension, f64::from(s.scene.fps), f64::from(s.scene.frames));
    if found.is_empty() {
        s.status = "No markers, cues or chapters were found in that file.".into();
        return;
    }
    let n = found.len();
    s.change(|scene| {
        for m in found {
            match scene.markers.iter().position(|x| !x.beat && (x.frame - m.frame).abs() < 0.5) {
                Some(at) => {
                    let number = scene.markers[at].number;
                    scene.markers[at] = Marker { number, ..m };
                }
                None => scene.markers.push(m),
            }
        }
        sort_markers(&mut scene.markers);
    });
    s.status = format!("{n} marker{} imported.", plural(n));
}

// ---- Layers ----------------------------------------------------------------------------

/// Layer > Arrange: 0 reverse, 1 by start, 2 by name, 3 left to right, 4 top
/// to bottom, 5 shuffle -- the selected layers, put in the places they held.
pub fn reorder(s: &mut State, how: u8) {
    let mut chosen = s.targets();
    chosen.sort_unstable();
    if chosen.len() < 2 {
        s.status = "Select two or more layers to order.".into();
        return;
    }
    let scene = s.scene.clone();
    let mut order = chosen.clone();
    match how {
        0 => order.reverse(),
        1 => order.sort_by(|&a, &b| scene.layers[a].start.total_cmp(&scene.layers[b].start)),
        2 => order.sort_by(|&a, &b| scene.layers[a].name.to_string().to_lowercase().cmp(&scene.layers[b].name.to_string().to_lowercase())),
        3 | 4 => {
            let frames = Frames::new(&scene);
            let at = |i: usize| {
                let t = scene.frame - scene.layers[i].start;
                let p = if how == 3 { slot::POSITION_X } else { slot::POSITION_Y };
                frames.value(i, p as i32, t)
            };
            order.sort_by(|&a, &b| at(a).total_cmp(&at(b)));
        }
        _ => {
            use std::hash::BuildHasher;
            let mut seed = std::collections::hash_map::RandomState::new().hash_one(std::time::SystemTime::now());
            for k in (1..order.len()).rev() {
                seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
                order.swap(k, (seed >> 33) as usize % (k + 1));
            }
        }
    }
    let moved: Vec<Arc<Layer>> = order.iter().map(|&i| scene.layers[i].clone()).collect();
    s.change(|next| {
        for (&at, layer) in chosen.iter().zip(moved) {
            next.layers[at] = layer;
        }
    });
    s.picked = chosen.iter().copied().collect();
    s.chosen = chosen.first().copied();
}

/// Layer > Parent to New Empty: an Empty in the middle of the layers, which
/// then follow it.
pub fn parent_to_empty(s: &mut State) {
    let chosen: Vec<usize> = s.targets().into_iter().filter(|&i| s.scene.layers[i].kind != "audio" && !s.scene.layers[i].is_structure()).collect();
    if chosen.is_empty() {
        s.status = "Select the layers to parent to a new Empty.".into();
        return;
    }
    let ids: HashSet<Wtf8> = chosen.iter().map(|&i| s.scene.layers[i].id.clone()).collect();
    let roots: Vec<Wtf8> = chosen.iter().map(|&i| &s.scene.layers[i]).filter(|l| l.parent_id.is_empty() || !ids.contains(&l.parent_id)).map(|l| l.id.clone()).collect();
    // The middle of where they stand at the playhead.
    let (x, y) = {
        let frames = Frames::new(&s.scene);
        let mut sum = (0.0, 0.0);
        for &i in &chosen {
            let l = &s.scene.layers[i];
            let t = s.scene.frame - l.start;
            sum.0 += frames.value(i, slot::POSITION_X as i32, t);
            sum.1 += frames.value(i, slot::POSITION_Y as i32, t);
        }
        (sum.0 / chosen.len() as f64, sum.1 / chosen.len() as f64)
    };
    let first = chosen.iter().map(|&i| s.scene.layers[i].start).fold(f64::MAX, f64::min);
    let last = chosen.iter().map(|&i| s.scene.layers[i].start + s.scene.layers[i].duration).fold(f64::MIN, f64::max);
    let group = s.group.clone();
    let made = s.change(|scene| {
        let at = edit::add_layer(scene, "empty", &group)?;
        {
            let l = Arc::make_mut(&mut scene.layers[at]);
            l.start = first;
            l.duration = (last - first).max(1.0);
            l.p[slot::POSITION_X] = wavy_core::project::Property::with_base(x);
            l.p[slot::POSITION_Y] = wavy_core::project::Property::with_base(y);
        }
        for id in &roots {
            let Some(child) = scene.layers.iter().position(|l| &l.id == id) else { continue };
            let at = scene.layers.iter().position(|l| l.kind == "empty" && l.id == scene.layers[at].id).unwrap_or(at);
            edit::set_layer_parent(scene, child, Some(at));
        }
        Some(at)
    });
    if let Some(at) = made {
        s.chosen = Some(at);
        s.picked.clear();
    }
    s.status = format!("{} layer{} parented to a new Empty.", roots.len(), plural(roots.len()));
}

/// Animation > Set Keyframe: 0 Position, 2 Scale, 4 Rotation, 5 Opacity, or
/// Anchor Point (slot::ANCHOR_X), at the playhead on every selected layer.
pub fn key_transform(s: &mut State, group: usize) {
    let (name, slots): (&str, Vec<usize>) = match group {
        0 => ("Position", vec![slot::POSITION_X, slot::POSITION_Y, slot::POSITION_Z]),
        2 => ("Scale", vec![slot::SCALE_X, slot::SCALE_Y]),
        4 => ("Rotation", vec![slot::ROTATION]),
        5 => ("Opacity", vec![slot::OPACITY]),
        _ => ("Anchor Point", vec![slot::ANCHOR_X, slot::ANCHOR_Y, slot::ANCHOR_Z]),
    };
    let frame = s.scene.frame.round();
    let keyed: Vec<usize> = s
        .targets()
        .into_iter()
        .filter(|&i| {
            let l = &s.scene.layers[i];
            let takes = match l.kind.as_bytes() {
                b"audio" => false,
                b"camera" | b"light" => group == 0 || group == 4,
                _ => true,
            };
            takes && frame >= l.start && frame < l.start + l.duration
        })
        .collect();
    if keyed.is_empty() {
        s.status = if s.chosen.is_some() { "Put the playhead over the layer to set a keyframe.".into() } else { "Select a layer to set a keyframe.".into() };
        return;
    }
    let n = keyed.len();
    s.change(|scene| {
        for i in keyed {
            let l = scene.layers[i].clone();
            let t = frame - l.start;
            let own = edit::transform_slots(&l);
            let values: Vec<(usize, f64)> = {
                let frames = Frames::new(scene);
                slots.iter().filter(|p| own.iter().any(|(q, _)| q == *p)).map(|&p| (p, frames.value(i, p as i32, t))).collect()
            };
            for (p, v) in values {
                if scene.layers[i].at(p).is_some_and(|c| c.keys.is_empty()) {
                    edit::set_animated(scene, i, p, t, v, true);
                } else {
                    edit::set_property(scene, i, p, t, v);
                }
            }
        }
    });
    s.status = format!("{name} keyframe set at frame {frame:.0} on {n} layer{}.", plural(n));
}

/// Layer > Transform > Center in View: each layer's Position to the middle.
pub fn center_in_view(s: &mut State) {
    let targets: Vec<usize> = s.targets().into_iter().filter(|&i| !matches!(s.scene.layers[i].kind.as_bytes(), b"camera" | b"light" | b"audio")).collect();
    if targets.is_empty() {
        s.status = "Select a layer.".into();
        return;
    }
    let (w, h) = (f64::from(s.scene.width), f64::from(s.scene.height));
    s.change(|scene| {
        for i in targets {
            let t = scene.frame.round() - scene.layers[i].start;
            edit::set_property(scene, i, slot::POSITION_X, t, w / 2.0);
            edit::set_property(scene, i, slot::POSITION_Y, t, h / 2.0);
        }
    });
}

/// Layer > Expand or Collapse Selected Layers.
pub fn expand_collapse(s: &mut State) {
    let targets = s.targets();
    let open = targets.iter().any(|&i| !s.scene.layers[i].expanded);
    for i in targets {
        crate::timeline::open_layer(s, i, open);
        Arc::make_mut(&mut s.scene.layers[i]).transform_expanded = open;
    }
    s.dirty = true;
}

/// Animation > Reveal Modified Properties: the selected layers opened.
pub fn reveal_modified(s: &mut State) {
    for i in s.targets() {
        crate::timeline::open_layer(s, i, true);
        let l = Arc::make_mut(&mut s.scene.layers[i]);
        l.transform_expanded = true;
        l.effects_expanded = true;
    }
}

pub fn step_blend(s: &mut State, direction: i32) {
    let Some(i) = s.chosen.filter(|&i| i < s.scene.layers.len()) else { return };
    let modes = wavy_core::project::BLEND_MODES;
    let at = modes.iter().position(|(k, _)| s.scene.layers[i].blend_mode.to_str() == *k).unwrap_or(0);
    let next = (at as i32 + direction).rem_euclid(modes.len() as i32) as usize;
    s.set_blend(modes[next].0);
}

pub fn set_frame_blend(s: &mut State, mode: i32) {
    let targets: Vec<usize> = s.targets().into_iter().filter(|&i| s.scene.layers[i].kind == "video").collect();
    if targets.is_empty() {
        s.status = "Select a video layer.".into();
        return;
    }
    s.change(|scene| {
        for i in targets {
            Arc::make_mut(&mut scene.layers[i]).frame_blend = mode;
        }
    });
}

/// Keys of a property with at least three picked, spread evenly in time.
pub fn space_keys_evenly(s: &mut State) {
    let mut groups: std::collections::BTreeMap<(usize, usize), Vec<usize>> = Default::default();
    for &(li, p, k) in &s.keys {
        groups.entry((li, p)).or_default().push(k);
    }
    if !groups.values().any(|k| k.len() >= 3) {
        s.status = "Pick three or more keyframes of a property first.".into();
        return;
    }
    let mut next = s.scene.clone();
    let mut moved = 0;
    for ((li, p), mut ks) in groups {
        if ks.len() < 3 {
            continue;
        }
        ks.sort_unstable();
        let Some(curve) = next.layers[li].at(p) else { continue };
        let frames: Vec<f64> = ks.iter().filter_map(|&k| curve.keys.keys().get(k).map(|key| key.frame)).collect();
        let (first, last) = (frames[0], frames[frames.len() - 1]);
        let step = (last - first) / (frames.len() - 1) as f64;
        // From the last back, so a key never lands on one not yet moved.
        for (n, &k) in ks.iter().enumerate().rev().skip(1) {
            if n == 0 {
                continue;
            }
            let to = (first + step * n as f64).round();
            let now = next.layers[li].at(p).and_then(|c| c.keys.keys().get(k)).map_or(to, |key| key.frame);
            if (to - now).abs() > 1e-9 {
                edit::move_keys(&mut next, &[(li, p, k)], to - now);
                moved += 1;
            }
        }
    }
    if moved > 0 {
        s.history.checkpoint(&s.scene);
        s.scene = next;
        s.mark();
    }
    s.status = format!("{moved} keyframe{} moved.", plural(moved));
}

// ---- The viewer ------------------------------------------------------------------------

pub fn zoom_by(s: &mut State, factor: f32) {
    let now = if s.viewer.zoom > 0.0 { s.viewer.zoom } else { 1.0 };
    s.viewer.zoom = (now * factor).clamp(0.1, 4.0);
}

pub fn fit_viewer(s: &mut State) {
    s.viewer.zoom = 1.0;
    s.viewer.pan = egui::Vec2::ZERO;
}

pub fn set_resolution(s: &mut State, k: u8, name: &str) {
    s.viewer.shows.resolution = k;
    wavy_script::settings::app_set("preview", "resolutionAuto", &V::from(k == 0));
    wavy_script::settings::app_set("preview", "resolutionDivisor", &V::Int(i32::from(k.max(1))));
    s.status = format!("Preview resolution: {name}. What is exported keeps every pixel.");
}

#[cfg(test)]
mod label_tests {
    use super::*;
    use wavy_core::keys::Key;
    use wavy_core::project::KeyList;

    #[test]
    fn keys_labelled_and_picked_by_label() {
        let key = |frame: f64| Key { frame, value: 1.0, ..Key::default() };
        let mut a = Layer::default();
        a.kind = Wtf8::from("shape");
        a.p[5].keys = KeyList::from_keys(&[key(0.0), key(10.0)]);
        let mut b = a.clone();
        b.p[5].keys = KeyList::from_keys(&[key(5.0), key(90.0)]);
        let mut s = State::for_tests();
        s.scene.layers = vec![Arc::new(a), Arc::new(b)];
        s.keys = [(0, 5, 1), (1, 5, 1)].into();
        assert_eq!((label_picked_keys(&mut s, 1), label_picked_keys(&mut s, 1)), (2, 0));
        assert_eq!((picked_key_label(&s), s.history.steps().0), (Some(1), 1));
        s.keys = [(0, 5, 0), (0, 5, 1)].into();
        assert_eq!(picked_key_label(&s), None);
        assert_eq!(select_key_label_group(&mut s, 1), 2);
        assert_eq!(s.keys, [(0, 5, 1), (1, 5, 1)].into());
        assert!(s.scene.layers[0].expanded && s.scene.layers[0].transform_filter == -2);
        assert_eq!(select_key_label_group(&mut s, 0), 2);
        assert_eq!(select_key_label_group(&mut s, 3), 0);
        assert_eq!(s.status, "No keyframe in this Main is labelled Aqua.");
    }
}

#[cfg(test)]
mod text_style_tests {
    use super::*;
    use wavy_core::project::TextStroke;
    use wavy_render::rich::{self, Style};

    /// Paste Text Style gives what the Qt program's gives: the strokes, the
    /// font's features and the paragraph spacing too; letters formatted apart
    /// take the copied text's first letter's look; a locked layer keeps its
    /// own.
    #[test]
    fn a_text_style_goes_whole_to_the_unlocked_texts() {
        let mut s = State::for_tests();
        s.change(|scene| {
            scene.layers.clear();
            for _ in 0..3 {
                edit::add_layer(scene, "text", &Wtf8::new());
            }
        });
        let red = [1.0, 0.0, 0.0, 1.0];
        {
            let from = Arc::make_mut(&mut s.scene.layers[0]);
            from.text = "Hi".into();
            from.text_strokes = vec![TextStroke { width: 6.0, ..TextStroke::default() }];
            from.sync_legacy_text_stroke();
            from.extra.insert("fontFeatures", Json::String("smcp".into()));
            from.extra.insert("plainEmoji", Json::Bool(true));
            from.extra.insert("paragraphSpace", Json::Double(12.0));
            let letters = [('H', Style { color: Some(red), ..Style::default() }), ('i', Style::default())];
            from.rich_html = Wtf8::from(rich::html(&rich::from_letters(&letters), &rich::layer_style(from)).as_str());
        }
        Arc::make_mut(&mut s.scene.layers[2]).locked = true;
        s.chosen = Some(0);
        copy_text_style(&mut s);
        s.picked = [1, 2].into_iter().collect();
        paste_text_style(&mut s);
        let to = &s.scene.layers[1];
        assert_eq!((to.text_strokes.len(), to.stroke_width), (1, 6.0));
        assert_eq!((to.extra.text("fontFeatures").to_str().into_owned(), to.extra.double_or("paragraphSpace", 0.0)), ("smcp".to_owned(), 12.0));
        assert!(to.extra.bool_or("plainEmoji", false));
        let letters = crate::richtext::letters_of(to).expect("its letters formatted alike");
        assert!(!letters.is_empty() && letters.iter().all(|(_, look)| look.color == Some(red)));
        assert!(s.scene.layers[2].text_strokes.is_empty(), "a locked layer keeps its own");
        assert!(s.status.contains("given the look of"));
    }
}

#[cfg(test)]
mod watch_tests {
    use super::*;

    #[test]
    fn a_saved_file_is_read_again_once_its_writes_stop() {
        let file = std::env::temp_dir().join(format!("wavy-watch-{}.txt", std::process::id()));
        std::fs::write(&file, "one").unwrap();
        let paths = vec![file.to_string_lossy().into_owned()];
        let start = std::time::Instant::now();
        let at = |ms: u64| start + std::time::Duration::from_millis(ms);
        let mut watch = Watch { on: true, ..Watch::default() };
        assert!(!watch.look(&paths, at(0)) && !watch.look(&paths, at(1600)));
        std::fs::write(&file, "three").unwrap();
        assert!(!watch.look(&paths, at(3200)));
        std::fs::write(&file, "fifteen letters").unwrap();
        assert!(!watch.look(&paths, at(3600)));
        assert!(watch.look(&paths, at(4000)));
        assert!(!watch.look(&paths, at(5600)));
        std::fs::remove_file(&file).unwrap();
    }
}
