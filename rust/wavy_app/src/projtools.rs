//! The Project's housekeeping: File > Footage's Find Missing Files, Remove
//! Unused and Merge Duplicate Items and Fonts in Project, Pack Project, and
//! Layer's Replace Source and Reveal in Project.

use crate::modal::ShowModal as _;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use eframe::egui::{self, RichText};
use wavy_core::project::{Json, Layer, Object, Scene, Wtf8};

use crate::app::State;
use crate::projectpanel::Focus;
use crate::theme;

fn plural(n: usize) -> &'static str {
    if n == 1 {
        ""
    } else {
        "s"
    }
}

/// footageKey: a path as one file is told from another.
fn key_of(path: &str) -> String {
    path.replace('\\', "/").trim_end_matches('/').to_lowercase()
}

fn footage(kind: &str) -> bool {
    kind == "image" || kind == "video" || kind == "audio"
}

fn read_file(kind: &str) -> bool {
    footage(kind) || kind == "data"
}

fn asset_text(s: &State, i: usize, key: &str) -> String {
    s.scene.assets.get(i).and_then(Json::as_object).map(|o| o.text(key).to_string()).unwrap_or_default()
}

/// The assets without those at `gone`, as one step.
fn drop_assets(s: &mut State, gone: &HashSet<usize>) {
    s.change(|scene| {
        let mut k = 0;
        scene.assets.retain(|_| {
            k += 1;
            !gone.contains(&(k - 1))
        });
    });
    s.assets_picked.clear();
    s.project.focus = None;
}

pub fn remove_unused(s: &mut State) {
    let used: HashSet<String> = s.scene.layers.iter().filter(|l| footage(&l.kind.to_str()) && !l.path.is_empty()).map(|l| key_of(&l.path.to_string())).collect();
    let gone: HashSet<usize> = (0..s.scene.assets.len())
        .filter(|&i| {
            let (kind, path) = (asset_text(s, i, "type"), asset_text(s, i, "path"));
            footage(&kind) && !path.is_empty() && !used.contains(&key_of(&path))
        })
        .collect();
    if gone.is_empty() {
        s.status = "Every footage item in the project is shown by a layer.".into();
        return;
    }
    let n = gone.len();
    drop_assets(s, &gone);
    s.status = format!("{n} unused item{} taken out of the Project panel. Undo brings {} back.", plural(n), if n == 1 { "it" } else { "them" });
}

pub fn merge_duplicates(s: &mut State) {
    let mut seen = HashSet::new();
    let gone: HashSet<usize> = (0..s.scene.assets.len())
        .filter(|&i| {
            let (kind, path) = (asset_text(s, i, "type"), asset_text(s, i, "path"));
            footage(&kind) && !path.is_empty() && !seen.insert(format!("{kind}|{}", key_of(&path)))
        })
        .collect();
    if gone.is_empty() {
        s.status = "No file is in the Project panel twice.".into();
        return;
    }
    let n = gone.len();
    drop_assets(s, &gone);
    s.status = format!("{n} duplicate item{} merged into the first of each file. Undo brings {} back.", plural(n), if n == 1 { "it" } else { "them" });
}

/// The files the project reads that are not where it says.
pub fn missing_files(s: &State) -> Vec<String> {
    missing_in(&s.scene)
}

fn missing_in(scene: &Scene) -> Vec<String> {
    let layers = scene.layers.iter().filter(|l| footage(&l.kind.to_str())).map(|l| l.path.to_string());
    let assets = scene.assets.iter().filter_map(Json::as_object).filter(|o| read_file(&o.text("type").to_string())).map(|o| o.text("path").to_string());
    let mut seen = HashSet::new();
    layers.chain(assets).filter(|p| !p.is_empty() && !p.starts_with("data:") && seen.insert(key_of(p)) && !wavy_media::sequence::footage_file_exists(p)).collect()
}

/// Each missing path's file: where it lies in the program's own folder, which is called
/// otherwise by now, or else found under `folder`: by name (a run of pictures by its first
/// one's), the one whose folders agree the furthest.
fn found_in(missing: &[String], folder: &Path) -> HashMap<String, String> {
    let own = |p: &String| Some((key_of(p), wavy_script::places::called_now(p).filter(|now| wavy_media::sequence::footage_file_exists(now))?));
    let mut moves: HashMap<String, String> = missing.iter().filter_map(own).collect();
    let missing: Vec<&String> = missing.iter().filter(|p| !moves.contains_key(&key_of(p))).collect();
    if missing.is_empty() {
        return moves;
    }
    let name_of = |p: &str| file_name(&wavy_media::sequence::footage_first_file(p)).to_lowercase();
    let wanted: HashSet<String> = missing.iter().map(|p| name_of(p)).collect();
    let mut seen: HashMap<String, Vec<PathBuf>> = HashMap::new();
    let began = std::time::Instant::now();
    let mut looked = 0;
    let mut folders = vec![folder.to_path_buf()];
    // A whole drive picked: what was found so far.
    while let Some(next) = folders.pop() {
        let Ok(entries) = std::fs::read_dir(&next) else { continue };
        for entry in entries.flatten() {
            if entry.file_type().is_ok_and(|t| t.is_dir()) {
                folders.push(entry.path());
                continue;
            }
            looked += 1;
            let name = entry.file_name().to_string_lossy().to_lowercase();
            if wanted.contains(&name) {
                seen.entry(name).or_default().push(entry.path());
            }
        }
        if looked > 300_000 || began.elapsed().as_secs() > 20 {
            break;
        }
    }
    let parts = |p: &str| key_of(p).split('/').filter(|s| !s.is_empty()).map(str::to_string).collect::<Vec<_>>();
    for old in missing {
        let Some(candidates) = seen.get(&name_of(old)) else { continue };
        let was = parts(old);
        let agree = |c: &PathBuf| parts(&c.to_string_lossy()).iter().rev().zip(was.iter().rev()).take_while(|(a, b)| a == b).count();
        let mut best: Option<(usize, &PathBuf)> = None;
        for c in candidates {
            let n = agree(c);
            if best.is_none_or(|(m, _)| n > m) {
                best = Some((n, c));
            }
        }
        if let Some((_, c)) = best {
            let run = wavy_media::sequence::is_image_sequence_name(old).then(|| c.with_file_name(file_name(old)));
            moves.insert(key_of(old), forward(run.as_ref().unwrap_or(c)));
        }
    }
    moves
}

fn move_paths(s: &mut State, moves: &HashMap<String, String>) {
    s.change(|scene| move_in(scene, moves));
}

fn move_in(scene: &mut Scene, moves: &HashMap<String, String>) {
    for l in &mut scene.layers {
        if footage(&l.kind.to_str()) {
            if let Some(to) = moves.get(&key_of(&l.path.to_string())) {
                Arc::make_mut(l).path = Wtf8::from(to.as_str());
            }
        }
    }
    for asset in &mut scene.assets {
        let Json::Object(o) = asset else { continue };
        if !read_file(&o.text("type").to_string()) {
            continue;
        }
        if let Some(to) = moves.get(&key_of(&o.text("path").to_string())) {
            o.insert("path", Json::String(Wtf8::from(to.as_str())));
        }
    }
}

/// A project brought over with its files from another computer, whose folders are others:
/// what is not where it says is read from `folder`, where it lies beside it -- pictures,
/// footage, sound, models, what effects read. How many of its files are found nowhere
/// there.
pub(crate) fn read_beside(scene: &mut Scene, folder: &Path) -> usize {
    let away = |p: &String| looks_like_path(p) && !wavy_media::sequence::footage_file_exists(p);
    let mut missing = missing_in(scene);
    missing.extend(scene.layers.iter().filter(|l| l.kind == "model").map(|l| l.path.to_string()).filter(away));
    let known = missing.len();
    // (What only may be a file's name: read from there if one of that name is, and else
    // not spoken of.)
    let mut others = Vec::new();
    for l in &scene.layers {
        settings_of(l).into_iter().for_each(|o| paths_in(o, &mut others));
    }
    paths_in(&scene.plugin_settings, &mut others);
    let mut seen: HashSet<String> = missing.iter().map(|p| key_of(p)).collect();
    missing.extend(others.into_iter().filter(|p| seen.insert(key_of(p)) && away(p)));
    if missing.is_empty() {
        return 0;
    }
    let moves = found_in(&missing, folder);
    let mut to = |text: &str| moves.get(&key_of(text)).cloned();
    move_in(scene, &moves);
    for l in &mut scene.layers {
        let mut named = Vec::new();
        settings_of(l).into_iter().for_each(|o| paths_in(o, &mut named));
        let model = to(&l.path.to_string()).filter(|_| l.kind == "model");
        if model.is_none() && !named.iter().any(|p| moves.contains_key(&key_of(p))) {
            continue;
        }
        let l = Arc::make_mut(l);
        if let Some(model) = model {
            l.path = Wtf8::from(model.as_str());
        }
        for o in [&mut l.applied_effects, &mut l.hidden_effects, &mut l.surface_effects, &mut l.particles, &mut l.extra] {
            map_paths_in(o, &mut to);
        }
    }
    map_paths_in(&mut scene.plugin_settings, &mut to);
    missing[..known].iter().filter(|p| !moves.contains_key(&key_of(p))).count()
}

/// Where a layer keeps settings that may name a file: a look-up table an effect reads, a
/// picture its particles are.
fn settings_of(l: &Layer) -> [&Object; 5] {
    [&l.applied_effects, &l.hidden_effects, &l.surface_effects, &l.particles, &l.extra]
}

/// Every text in `o` that looks like a file's path.
fn paths_in(o: &Object, into: &mut Vec<String>) {
    fn look(v: &Json, into: &mut Vec<String>) {
        match v {
            Json::String(text) => {
                let text = text.to_string();
                if looks_like_path(&text) {
                    into.push(text);
                }
            }
            Json::Array(items) => items.iter().for_each(|x| look(x, into)),
            Json::Object(o) => paths_in(o, into),
            _ => {}
        }
    }
    o.members().iter().for_each(|m| look(&m.value, into));
}

pub fn find_missing(s: &mut State) {
    let missing = missing_files(s);
    if missing.is_empty() {
        s.status = "Every file the project uses is where it says.".into();
        return;
    }
    let mut dialog = rfd::FileDialog::new().set_title(&format!("Find {} Missing File{} in", missing.len(), plural(missing.len())));
    if let Some(parent) = s.path.as_ref().and_then(|p| p.parent()) {
        dialog = dialog.set_directory(parent);
    }
    let Some(folder) = dialog.pick_folder() else { return };
    let moves = found_in(&missing, &folder);
    if moves.is_empty() {
        s.status = format!("None of the {} missing file{} is in {} or the folders in it.", missing.len(), plural(missing.len()), folder.display());
        return;
    }
    move_paths(s, &moves);
    s.status = format!("Found {} of the {} missing file{} in {}. Undo puts the old paths back.", moves.len(), missing.len(), plural(missing.len()), folder.display());
}

// ---- Replace Footage File ---------------------------------------------------------

/// Editor::replaceFootageFile: the item at `asset` reads `path` from now on,
/// and every layer showing its old file follows, keeping everything done to
/// it -- footage renamed or moved, or a newer cut of the same shot. A name that
/// was the old file's becomes the new one's. One undo step. How many layers
/// followed; `None` when nothing changed (why in the status line).
pub fn replace_footage_file(s: &mut State, asset: usize, path: &str) -> Option<usize> {
    let object = s.scene.assets.get(asset).and_then(Json::as_object).filter(|_| !path.is_empty())?;
    let kind = object.text("type").to_string();
    let old = object.text("path").to_string();
    let shown = path.replace('/', std::path::MAIN_SEPARATOR_STR);
    // A data file keeps its name, so every expression reading it by that name
    // reads the new file.
    if kind == "data" {
        if let Err(why) = wavy_core::project::data::data_file(path) {
            s.status = format!("{why}: nothing was changed.");
            return None;
        }
        let whole = std::path::absolute(path).map_or_else(|_| path.to_string(), |p| p.to_string_lossy().replace('\\', "/"));
        s.change(|scene| {
            if let Some(Json::Object(o)) = scene.assets.get_mut(asset) {
                o.insert("path", Json::String(Wtf8::from(whole.as_str())));
            }
        });
        forget_files(s);
        s.status = format!("{} now reads {shown}. Undo puts the old file back.", asset_text(s, asset, "name"));
        return Some(0);
    }
    if !footage(&kind) {
        s.status = "Only a picture, video or sound item reads a file of its own.".into();
        return None;
    }
    if kind == "image" && wavy_media::images::read_image_file(path).is_err() {
        s.status = format!("{} cannot be read as a picture: nothing was changed.", file_name(path));
        return None;
    }
    let (before, after) = (PathBuf::from(&old), PathBuf::from(path));
    let part = |p: &PathBuf, stem: bool| {
        let part = if stem { p.file_stem() } else { p.file_name() };
        part.map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
    };
    let renamed = |name: &str| {
        for stem in [false, true] {
            if !old.is_empty() && name == part(&before, stem) {
                return part(&after, stem);
            }
        }
        name.to_string()
    };
    let same = |other: &str| !old.is_empty() && !other.is_empty() && key_of(other) == key_of(&old);
    let followed = s.change(|scene| {
        if let Some(Json::Object(o)) = scene.assets.get_mut(asset) {
            let name = renamed(&o.text("name").to_string());
            o.insert("path", Json::String(Wtf8::from(path)));
            o.insert("name", Json::String(Wtf8::from(name.as_str())));
            // Read from the file from now on.
            o.remove("imageData");
            o.remove("floatImage");
        }
        let mut followed = 0;
        for l in &mut scene.layers {
            if !footage(&l.kind.to_str()) || !same(&l.path.to_string()) {
                continue;
            }
            let l = Arc::make_mut(l);
            l.path = Wtf8::from(path);
            l.name = Wtf8::from(renamed(&l.name.to_string()).as_str());
            if l.kind == "image" {
                l.picture = wavy_core::project::Picture::None;
            } else {
                // Its length is read again from the new file; the layer's own stays.
                l.source_duration_ms = 0.0;
                l.pending_video_duration = false;
            }
            followed += 1;
        }
        followed
    });
    forget_files(s);
    s.status = format!("{} now reads {shown}, and {followed} layer{} with it. Undo puts the old file back.", asset_text(s, asset, "name"), plural(followed));
    Some(followed)
}

fn file_name(path: &str) -> &str {
    path.rsplit(['/', '\\']).next().unwrap_or(path)
}

/// Pictures, sound and data read from their files again.
fn forget_files(s: &mut State) {
    #[cfg(any(windows, target_vendor = "apple", target_os = "android"))]
    s.media.forget_files();
    if let Some(r) = s.renderer.as_mut() {
        r.forget_files();
    }
    s.live.files += 1;
    s.drawn = None;
}

/// The new file for the item at `asset`, asked among files of its kind.
pub fn ask_replacement(s: &mut State, asset: usize) {
    use wavy_media::images;
    let Some(object) = s.scene.assets.get(asset).and_then(Json::as_object) else { return };
    let (kind, name, old) = (object.text("type").to_string(), object.text("name").to_string(), object.text("path").to_string());
    let (label, suffixes) = match kind.as_str() {
        "image" => {
            let mut suffixes = images::import_image_suffixes();
            suffixes.push("psd");
            ("Pictures", suffixes)
        }
        "video" => ("Video", images::import_video_suffixes()),
        "data" => ("Data", vec!["json", "csv", "tsv"]),
        "model" => ("3D models", wavy_render::model::SUFFIXES.to_vec()),
        _ => ("Audio", images::import_audio_suffixes()),
    };
    let mut dialog = rfd::FileDialog::new().set_title(&format!("Replace Footage File: {name}")).add_filter(label, &suffixes).add_filter("All files", &["*"]);
    let folder = Path::new(&old).parent().filter(|p| !old.is_empty() && p.is_dir());
    if let Some(folder) = folder.or_else(|| s.path.as_ref().and_then(|p| p.parent())) {
        dialog = dialog.set_directory(folder);
    }
    if let Some(chosen) = dialog.pick_file() {
        replace_footage_file(s, asset, &chosen.to_string_lossy().replace('\\', "/"));
    }
}

// ---- Replace Source, Reveal in Project -------------------------------------------

pub fn replace_source(s: &mut State) {
    let Some(Focus::Asset(asset)) = s.project.focus else {
        s.status = "Choose the new footage in the Project panel, with the layers it replaces selected.".into();
        return;
    };
    let targets: Vec<usize> = s.targets().into_iter().filter(|&i| footage(&s.scene.layers[i].kind.to_str())).collect();
    if targets.is_empty() {
        s.status = "Select the picture, video or sound layers whose source to replace.".into();
        return;
    }
    let source = s.scene.assets.get(asset).and_then(Json::as_object).cloned().and_then(|o| crate::import::layer_of_asset(&s.scene, &o));
    let Some(source) = source.filter(|l| footage(&l.kind.to_str())) else {
        s.status = "That item cannot be a layer's source.".into();
        return;
    };
    s.change(|scene| {
        for &i in &targets {
            replace(Arc::make_mut(&mut scene.layers[i]), &source);
        }
    });
    let shown = if targets.len() == 1 { s.scene.layers[targets[0]].name.to_string() } else { format!("{} layers", targets.len()) };
    let file = Path::new(&source.path.to_string()).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    s.status = format!("{shown} now show{} {file}. Undo puts the old source back.", if targets.len() == 1 { "s" } else { "" });
}

fn replace(l: &mut Layer, source: &Layer) {
    let old = l.path.to_string();
    let old = Path::new(&old);
    let name = l.name.to_string();
    let named_after_file = name.is_empty()
        || old.file_name().is_some_and(|n| n.to_string_lossy() == name)
        || old.file_stem().is_some_and(|n| n.to_string_lossy() == name);
    l.kind = source.kind.clone();
    l.path = source.path.clone();
    l.picture = source.picture.clone();
    l.source_duration_ms = source.source_duration_ms;
    // The layer keeps its own length; footage that starts later than the new
    // one lasts starts from its beginning.
    l.pending_video_duration = false;
    if (l.kind != "video" && l.kind != "audio") || (l.source_duration_ms > 0.0 && l.source_offset_ms >= l.source_duration_ms) {
        l.source_offset_ms = 0.0;
    }
    if named_after_file {
        l.name = source.name.clone();
    }
}

pub fn reveal_in_project(s: &mut State) {
    let path = s.chosen.and_then(|i| s.scene.layers.get(i)).map(|l| key_of(&l.path.to_string())).unwrap_or_default();
    let found = (0..s.scene.assets.len()).find(|&i| !path.is_empty() && key_of(&asset_text(s, i, "path")) == path);
    match found {
        Some(i) => {
            s.project.focus = Some(Focus::Asset(i));
            s.assets_picked = [i].into_iter().collect();
            s.status = format!("{} is chosen in the Project panel.", asset_text(s, i, "name"));
        }
        None => s.status = "That layer shows nothing the Project panel holds.".into(),
    }
}

// ---- Pack Project ------------------------------------------------------------------

/// Every path in the document turned into its copy by `pack`.
fn map_paths(v: &mut Json, pack: &mut dyn FnMut(&str) -> Option<String>) {
    match v {
        Json::String(text) => {
            if let Some(to) = pack(&text.to_string()) {
                *text = Wtf8::from(to.as_str());
            }
        }
        Json::Array(items) => items.iter_mut().for_each(|x| map_paths(x, pack)),
        Json::Object(o) => map_paths_in(o, pack),
        _ => {}
    }
}

fn map_paths_in(o: &mut Object, pack: &mut dyn FnMut(&str) -> Option<String>) {
    let keys: Vec<String> = o.members().iter().map(|m| m.key.to_string()).collect();
    for key in keys {
        if let Some(x) = o.get_mut(&key) {
            map_paths(x, pack);
        }
    }
}

/// looksLikeFilePath: a drive's or a share's (off Windows, one from the root),
/// and no data.
fn looks_like_path(text: &str) -> bool {
    let b = text.as_bytes();
    if !(5..=2048).contains(&text.encode_utf16().count()) || text.contains('\n') {
        return false;
    }
    let slash = |c: u8| c == b'/' || c == b'\\';
    let drive = b[0].is_ascii_alphabetic() && b[1] == b':' && slash(b[2]);
    let share = (text.starts_with("//") || text.starts_with("\\\\")) && !slash(b[2]);
    drive || share || (cfg!(not(windows)) && b[0] == b'/')
}

fn forward(p: &Path) -> String {
    p.to_string_lossy().replace('\\', "/")
}

/// A name in the Footage folder none of the others has: `stem` and `suffix`,
/// or with a number between them.
fn free_name(footage: &Path, taken: &mut HashSet<String>, stem: &str, suffix: &str) -> String {
    let mut name = format!("{stem}{suffix}");
    let mut n = 2;
    while taken.contains(&name.to_lowercase()) || footage.join(&name).exists() {
        name = format!("{stem} ({n}){suffix}");
        n += 1;
    }
    taken.insert(name.to_lowercase());
    name
}

/// What Pack Project is to write: the project's text and where, and the files
/// to copy, from and to.
pub struct PackPlan {
    pub project: PathBuf,
    text: Vec<u8>,
    copies: Vec<(PathBuf, PathBuf)>,
}

/// packProjectTo's first half: every file the project reads given its place
/// in `folder`'s Footage, and the project written to read them there.
pub fn plan_pack(s: &State, folder: &Path) -> Result<PackPlan, String> {
    let footage_folder = folder.join("Footage");
    let cannot = |e: std::io::Error| format!("the folder {} cannot be made: {e}", folder.display());
    std::fs::create_dir_all(&footage_folder).map_err(cannot)?;
    let mut scene = s.scene.clone();
    #[cfg(any(windows, target_vendor = "apple", target_os = "android"))]
    {
        scene.render_queue = crate::queue::items_json(&s.queue.items);
    }
    let written = wavy_core::project::write_project(&scene, false);
    let doc = wavy_core::json::parse(&written);
    let mut document = Json::read(&doc, doc.root());
    let own = s.path.as_ref().map(|p| key_of(&p.to_string_lossy()));
    let mut targets: HashMap<String, String> = HashMap::new();
    let mut copies: Vec<(PathBuf, PathBuf)> = Vec::new();
    let mut taken: HashSet<String> = HashSet::new();
    let mut failed = None;
    let mut pack = |text: &str| -> Option<String> {
        if !looks_like_path(text) {
            return None;
        }
        // A run of pictures: every picture of it there, in a folder of its own.
        if wavy_media::sequence::is_image_sequence_name(text) {
            let pictures = wavy_media::sequence::image_sequence_files(text);
            if pictures.is_empty() {
                return None;
            }
            let key = key_of(text);
            if let Some(known) = targets.get(&key) {
                return Some(known.clone());
            }
            let name = file_name(text);
            let base = name.split('[').next().unwrap_or(name).trim_end_matches(['_', '-', '.', ' ']);
            let base = if base.is_empty() { "Pictures" } else { base };
            let sub = free_name(&footage_folder, &mut taken, base, "");
            let inside = footage_folder.join(&sub);
            if let Err(e) = std::fs::create_dir_all(&inside) {
                failed.get_or_insert(cannot(e));
            }
            for picture in &pictures {
                copies.push((PathBuf::from(picture), inside.join(file_name(picture))));
            }
            let target = forward(&inside.join(name));
            targets.insert(key, target.clone());
            return Some(target);
        }
        let path = Path::new(text);
        if !path.is_file() {
            return None;
        }
        let key = key_of(text);
        if own.as_deref() == Some(key.as_str()) {
            return None;
        }
        if let Some(known) = targets.get(&key) {
            return Some(known.clone());
        }
        let stem = path.file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let suffix = path.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
        // A 3D model: in a folder of its own, with the .mtl files and pictures
        // it reads where it looks for them -- as they were beside it, or, from
        // outside its folder, by their names alone.
        if wavy_render::model::model_suffix(suffix.trim_start_matches('.')) {
            let base = if stem.is_empty() { "Model" } else { stem.as_str() };
            let sub = free_name(&footage_folder, &mut taken, base, "");
            let inside = footage_folder.join(&sub);
            if let Err(e) = std::fs::create_dir_all(&inside) {
                failed.get_or_insert(cannot(e));
            }
            let name = file_name(text);
            let target = forward(&inside.join(name));
            targets.insert(key, target.clone());
            let model = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
            copies.push((model.clone(), inside.join(name)));
            let beside = model.parent().map(|p| forward(p) + "/").unwrap_or_default();
            let mut placed: HashSet<String> = [name.to_lowercase()].into();
            for used in &wavy_render::model::model_mesh(&forward(&model)).files {
                let whole = used.replace('\\', "/");
                let relative = match whole.get(..beside.len()) {
                    Some(head) if head.to_lowercase() == beside.to_lowercase() && !whole[beside.len()..].contains("..") => whole[beside.len()..].to_string(),
                    _ => file_name(&whole).to_string(),
                };
                if !placed.insert(relative.to_lowercase()) {
                    continue;
                }
                let to = inside.join(&relative);
                if let Some(parent) = to.parent() {
                    if let Err(e) = std::fs::create_dir_all(parent) {
                        failed.get_or_insert(cannot(e));
                    }
                }
                copies.push((PathBuf::from(used), to));
            }
            return Some(target);
        }
        let name = free_name(&footage_folder, &mut taken, &stem, &suffix);
        let to = footage_folder.join(&name);
        let target = forward(&to);
        targets.insert(key, target.clone());
        copies.push((path.to_path_buf(), to));
        Some(target)
    };
    // The keys that hold files read: not where renders go.
    if let Json::Object(o) = &mut document {
        for key in ["layers", "assets", "pluginSettings"] {
            if let Some(v) = o.get_mut(key) {
                map_paths(v, &mut pack);
            }
        }
    }
    if let Some(why) = failed {
        return Err(why);
    }
    let name = s.path.as_ref().and_then(|p| p.file_stem()).map_or_else(|| "Untitled".into(), |n| n.to_string_lossy().into_owned());
    let project = folder.join(format!("{name}.wavyflo"));
    let Json::Object(object) = document else { return Err("the project could not be written".into()) };
    let mut out = Vec::new();
    wavy_core::project::value::write_object_text(&object, false, &mut out);
    Ok(PackPlan { project, text: out, copies })
}

/// packProjectTo's second half: the files copied a piece at a time -- `going`
/// told how far (bytes done, of how many), and stopping it when it says false
/// -- and the project written. How many files went.
pub fn run_pack(plan: &PackPlan, going: &mut dyn FnMut(u64, u64) -> bool) -> Result<usize, String> {
    use std::io::{Read, Write};
    let total: u64 = plan.copies.iter().map(|(from, _)| std::fs::metadata(from).map_or(0, |m| m.len())).sum();
    let mut done = 0u64;
    let mut files = 0;
    let mut piece = vec![0u8; 8 << 20];
    for (from, to) in &plan.copies {
        let mut reading = std::fs::File::open(from).map_err(|_| format!("{} cannot be read", from.display()))?;
        let mut writing = std::fs::File::create(to).map_err(|_| format!("{} cannot be written", to.display()))?;
        loop {
            let n = reading.read(&mut piece).map_err(|_| format!("{} cannot be read", from.display()))?;
            if n == 0 {
                break;
            }
            if let Err(e) = writing.write_all(&piece[..n]) {
                drop(writing);
                let _ = std::fs::remove_file(to);
                return Err(format!("{} cannot be written: {e}", to.display()));
            }
            done += n as u64;
            if !going(done, total) {
                drop(writing);
                let _ = std::fs::remove_file(to);
                return Err("packing was cancelled".into());
            }
        }
        files += 1;
    }
    std::fs::write(&plan.project, &plan.text).map_err(|e| format!("{} cannot be written: {e}", plan.project.display()))?;
    Ok(files)
}

/// The project and every file it reads, copied into `folder`: the project in
/// it, the files in its Footage folder. (All of Pack Project but its panel, for the
/// tests.)
#[cfg(test)]
pub fn pack_into(s: &State, folder: &Path) -> Result<(PathBuf, usize), String> {
    let plan = plan_pack(s, folder)?;
    let files = run_pack(&plan, &mut |_, _| true)?;
    Ok((plan.project, files))
}

/// Pack Project copying: how far it has got, and how it ended.
pub struct Packing {
    folder: PathBuf,
    progress: Arc<Mutex<(u64, u64)>>,
    cancel: Arc<AtomicBool>,
    ended: Arc<Mutex<Option<Result<usize, String>>>>,
    began: Instant,
}

fn could_not_pack(why: &str) {
    rfd::MessageDialog::new().set_title("Pack Project").set_description(format!("The project could not be packed: {why}.")).set_level(rfd::MessageLevel::Warning).show();
}

pub fn pack_project(s: &mut State) {
    if s.packing.is_some() {
        return;
    }
    let mut dialog = rfd::FileDialog::new().set_title("Pack Project Into");
    if let Some(parent) = s.path.as_ref().and_then(|p| p.parent()) {
        dialog = dialog.set_directory(parent);
    }
    let Some(parent) = dialog.pick_folder() else { return };
    let name = s.path.as_ref().and_then(|p| p.file_stem()).map_or_else(|| "Untitled".into(), |n| n.to_string_lossy().into_owned());
    let mut folder = parent.join(format!("{name} (packed)"));
    let mut n = 2;
    while folder.exists() {
        folder = parent.join(format!("{name} (packed) {n}"));
        n += 1;
    }
    let plan = match plan_pack(s, &folder) {
        Ok(plan) => plan,
        Err(why) => return could_not_pack(&why),
    };
    let progress = Arc::new(Mutex::new((0, 1)));
    let cancel = Arc::new(AtomicBool::new(false));
    let ended = Arc::new(Mutex::new(None));
    let (p, c, e) = (progress.clone(), cancel.clone(), ended.clone());
    std::thread::spawn(move || {
        let result = run_pack(&plan, &mut |done, total| {
            *p.lock().unwrap_or_else(|e| e.into_inner()) = (done, total);
            !c.load(Ordering::Relaxed)
        });
        *e.lock().unwrap_or_else(|e| e.into_inner()) = Some(result);
    });
    s.packing = Some(Packing { folder, progress, cancel, ended, began: Instant::now() });
}

/// The copy followed: told how it ended, and shown going on when it takes a
/// while.
pub fn packing(ctx: &egui::Context, s: &mut State) {
    let Some(job) = &s.packing else { return };
    ctx.request_repaint_after(std::time::Duration::from_millis(100));
    let ended = job.ended.lock().unwrap_or_else(|e| e.into_inner()).take();
    if let Some(result) = ended {
        let folder = job.folder.display().to_string();
        s.packing = None;
        match result {
            Ok(files) => s.status = format!("Packed into {folder} with {files} file{}. The open project is left as it was.", plural(files)),
            Err(why) => could_not_pack(&why),
        }
        return;
    }
    if job.began.elapsed() < std::time::Duration::from_millis(400) {
        return;
    }
    let (done, total) = *job.progress.lock().unwrap_or_else(|e| e.into_inner());
    let cancel = job.cancel.clone();
    egui::Modal::new(egui::Id::unique("pack project")).show(ctx, |ui| {
        ui.set_width(340.0);
        ui.strong("Pack Project");
        ui.label("Packing the project and its files\u{2026}");
        ui.add(egui::ProgressBar::new(done as f32 / total.max(1) as f32).show_percentage());
        if crate::modal::lone(ui, "Cancel", false) {
            cancel.store(true, Ordering::Relaxed);
        }
    });
}

// ---- Fonts in Project ----------------------------------------------------------

pub struct Fonts {
    /// For each family being replaced, the one it becomes.
    to: BTreeMap<String, String>,
}

/// The families a text layer's letters are set in: its own and any given to
/// some of its letters.
fn families(l: &Layer) -> HashSet<String> {
    let mut out = HashSet::new();
    if l.kind != "text" {
        return out;
    }
    out.insert(l.font.to_string());
    if !l.rich_html.is_empty() {
        for paragraph in wavy_render::rich::paragraphs(&l.rich_html.to_str()).into_iter().flatten() {
            out.extend(paragraph.runs.into_iter().filter_map(|(_, style)| style.family));
        }
    }
    out.retain(|f| !f.is_empty());
    out
}

pub fn open_fonts(s: &mut State) {
    if s.scene.layers.iter().all(|l| families(l).is_empty()) {
        s.status = "No text layer in this project names a font.".into();
        return;
    }
    s.fonts_window = Some(Fonts { to: BTreeMap::new() });
}

fn replace_family(s: &mut State, from: &str, to: &str) {
    s.change(|scene| {
        for l in &mut scene.layers {
            if !families(l).contains(from) {
                continue;
            }
            let l = Arc::make_mut(l);
            if l.font.to_string() == from {
                l.font = Wtf8::from(to);
            }
            if !l.rich_html.is_empty() {
                let html = l.rich_html.to_string().replace(&format!("'{from}'"), &format!("'{to}'"));
                l.rich_html = Wtf8::from(html.as_str());
            }
        }
    });
}

pub fn windows(ctx: &egui::Context, s: &mut State) {
    let Some(mut d) = s.fonts_window.take() else { return };
    let catalog = wavy_render::fonts::catalog();
    let mut used: BTreeMap<String, usize> = BTreeMap::new();
    for l in &s.scene.layers {
        for f in families(l) {
            *used.entry(f).or_default() += 1;
        }
    }
    let mut open = true;
    let mut replaced = None;
    egui::Window::new("Fonts in Project").open(&mut open).collapsible(false).default_width(520.0).show_modal(ctx, |ui| {
        egui::ScrollArea::vertical().max_height(360.0).show(ui, |ui| {
            egui::Grid::new("fonts used").num_columns(4).spacing([12.0, 6.0]).striped(true).show(ui, |ui| {
                for (family, layers) in &used {
                    let installed = catalog.as_ref().is_none_or(|c| c.find(family).is_some());
                    ui.label(RichText::new(family).color(if installed { theme::TEXT() } else { theme::KEY() }));
                    ui.label(format!("{layers} layer{}{}", plural(*layers), if installed { "" } else { " \u{B7} not installed" }));
                    let chosen = d.to.entry(family.clone()).or_default();
                    egui::ComboBox::from_id_salt(("font to", family.as_str())).selected_text(if chosen.is_empty() { "Replace with\u{2026}" } else { chosen.as_str() }).width(200.0).height(300.0).show_ui(ui, |ui| {
                        for f in catalog.as_ref().map(|c| c.families.as_slice()).unwrap_or_default() {
                            ui.selectable_value(chosen, f.name.clone(), &f.name);
                        }
                    });
                    if ui.add_enabled(!chosen.is_empty() && chosen != family, egui::Button::new("Replace")).clicked() {
                        replaced = Some((family.clone(), chosen.clone()));
                    }
                    ui.end_row();
                }
            });
        });
    });
    if let Some((from, to)) = replaced {
        replace_family(s, &from, &to);
        s.status = format!("{from} replaced with {to}. Undo puts it back.");
        d.to.remove(&from);
    }
    if open && !ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
        s.fonts_window = Some(d);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packed_with_its_footage_and_found_again() {
        let folder = std::env::temp_dir().join(format!("wavy-pack-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(folder.join("source")).expect("a folder");
        let picture = folder.join("source").join("cat.png");
        std::fs::write(&picture, b"png").expect("a file");
        let path = picture.to_string_lossy().replace('\\', "/");
        let mut s = State::for_tests();
        let mut asset = Object::new();
        asset.insert("type", Json::String("image".into()));
        asset.insert("path", Json::String(Wtf8::from(path.as_str())));
        asset.insert("assetId", Json::String("a".into()));
        s.scene.assets.push(Json::Object(asset.clone()));
        s.scene.assets.push(Json::Object(asset));
        merge_duplicates(&mut s);
        assert_eq!(s.scene.assets.len(), 1);
        let (project, files) = pack_into(&s, &folder.join("packed")).expect("packed");
        assert_eq!(files, 1);
        let back = wavy_core::project::read_project(&std::fs::read(&project).expect("read")).expect("a project");
        let packed = back.assets[0].as_object().expect("an object").text("path").to_string();
        assert!(packed.ends_with("Footage/cat.png") && Path::new(&packed).is_file(), "{packed}");
        // Moved away, then found by its name.
        std::fs::create_dir_all(folder.join("moved")).expect("a folder");
        std::fs::rename(&picture, folder.join("moved").join("cat.png")).expect("moved");
        assert_eq!(missing_files(&s), vec![path.clone()]);
        let moves = found_in(&missing_files(&s), &folder.join("moved"));
        move_paths(&mut s, &moves);
        assert!(missing_files(&s).is_empty());
        remove_unused(&mut s);
        assert!(s.scene.assets.is_empty());
        let _ = std::fs::remove_dir_all(&folder);
    }

    /// A project carried to another computer with the folder it lies in: whatever it
    /// reads is found there, named as that other computer named it, and what is not is
    /// counted; and there is nothing to undo.
    #[test]
    fn what_lies_beside_a_project_is_read_from_there() {
        let folder = std::env::temp_dir().join(format!("wavy-beside-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        for (within, name) in [("Footage", "cat.png"), ("Footage/walk", "walk_0001.png"), ("Footage/walk", "walk_0002.png"), ("Footage/cube", "cube.obj"), ("Looks", "warm.cube"), ("Old", "cat.png")] {
            std::fs::create_dir_all(folder.join(within)).unwrap();
            std::fs::write(folder.join(within).join(name), b"x").unwrap();
        }
        let layer = |kind: &str, path: &str| {
            let mut l = Layer::new();
            (l.kind, l.path) = (kind.into(), path.into());
            Arc::new(l)
        };
        let mut looked = Layer::new();
        looked.kind = "solid".into();
        looked.extra.insert("look", Json::Array(vec![Json::String("D:/Looks/warm.cube".into()), Json::String("/not/a/file".into())]));
        let mut asset = Object::new();
        asset.insert("type", Json::String("image".into()));
        asset.insert("path", Json::String("C:\\Work\\Footage\\cat.png".into()));
        let mut scene = Scene { assets: vec![Json::Object(asset)], ..Scene::default() };
        scene.layers = vec![
            layer("image", "C:\\Work\\Footage\\cat.png"),
            layer("video", "C:/Work/Footage/walk/walk_[0001-0002].png"),
            layer("model", "C:/Work/Footage/cube/cube.obj"),
            Arc::new(looked),
            layer("audio", "C:/Work/gone.wav"),
        ];
        assert_eq!(read_beside(&mut scene, &folder), 1, "the sound");
        let there = |rest: &str| format!("{}/{rest}", forward(&folder));
        let paths: Vec<String> = scene.layers.iter().map(|l| l.path.to_string()).collect();
        assert_eq!(paths, [there("Footage/cat.png"), there("Footage/walk/walk_[0001-0002].png"), there("Footage/cube/cube.obj"), String::new(), "C:/Work/gone.wav".into()]);
        assert_eq!(scene.assets[0].as_object().unwrap().text("path").to_string(), there("Footage/cat.png"));
        let mut left = Vec::new();
        paths_in(&scene.layers[3].extra, &mut left);
        assert_eq!(left.first(), Some(&there("Looks/warm.cube")));
        // Once more: all of it is there, but for that one.
        assert_eq!(read_beside(&mut scene, &folder), 1);
        let _ = std::fs::remove_dir_all(&folder);
    }

    #[test]
    fn a_model_and_a_run_of_pictures_go_with_what_they_read() {
        let folder = std::env::temp_dir().join(format!("wavy-pack-model-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        let source = folder.join("source");
        std::fs::create_dir_all(source.join("maps")).expect("a folder");
        std::fs::write(source.join("cube.obj"), "mtllib cube.mtl\nv 0 0 0\nv 1 0 0\nv 0 1 0\nusemtl red\nf 1 2 3\n").unwrap();
        std::fs::write(source.join("cube.mtl"), "newmtl red\nmap_Kd maps/skin.png\n").unwrap();
        let mut skin = Vec::new();
        {
            let mut encoder = ::png::Encoder::new(&mut skin, 1, 1);
            encoder.set_color(::png::ColorType::Rgba);
            encoder.set_depth(::png::BitDepth::Eight);
            encoder.write_header().unwrap().write_image_data(&[200, 80, 40, 255]).unwrap();
        }
        std::fs::write(source.join("maps").join("skin.png"), skin).unwrap();
        for n in 1..=3 {
            std::fs::write(source.join(format!("walk_{n:04}.png")), b"png").unwrap();
        }
        let path = |p: PathBuf| p.to_string_lossy().replace('\\', "/");
        let mut s = State::for_tests();
        crate::modelcmds::add_model(&mut s, &source.join("cube.obj")).expect("added");
        let run = format!("{}/walk_[0001-0003].png", path(source.clone()));
        let mut asset = Object::new();
        asset.insert("type", Json::String("video".into()));
        asset.insert("path", Json::String(Wtf8::from(run.as_str())));
        asset.insert("assetId", Json::String("run".into()));
        s.scene.assets.push(Json::Object(asset));
        let (project, files) = pack_into(&s, &folder.join("packed")).expect("packed");
        assert_eq!(files, 6, "the model, its .mtl and picture, the three pictures");
        let footage = folder.join("packed").join("Footage");
        for there in ["cube/cube.obj", "cube/cube.mtl", "cube/maps/skin.png", "walk/walk_0002.png"] {
            assert!(footage.join(there).is_file(), "{there}");
        }
        let back = wavy_core::project::read_project(&std::fs::read(&project).expect("read")).expect("a project");
        assert!(back.layers[0].path.to_str().ends_with("Footage/cube/cube.obj"), "{}", back.layers[0].path);
        let moved = back.assets[0].as_object().expect("an object").text("path").to_string();
        assert!(moved.ends_with("Footage/walk/walk_[0001-0003].png"), "{moved}");
        let _ = std::fs::remove_dir_all(&folder);
    }
}
