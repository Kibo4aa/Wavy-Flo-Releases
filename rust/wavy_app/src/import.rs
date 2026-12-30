//! Import (main.cpp's importMediaPaths, addProjectAsset, importPsdAsLayers,
//! psd_layers.cpp's addPsdLayers): files brought into the Project as
//! assets -- each a layer as the project file keeps it, with an assetId --
//! pictures, footage (an animated GIF or WebP plays as footage), sound, a
//! Photoshop file cut into layers or flattened; an asset put into the Main
//! as a layer of its own.

use std::path::Path;
use std::sync::Arc;

use wavy_core::project::{self, new_id, slot, Json, Layer, Object, Picture, Scene, Wtf8, MAX_LAYERS_PER_COMPOSITION};
use wavy_media::images;

use crate::app::State;

/// A layer as the project file has it (Scene::json's layers[0]).
pub fn layer_object(scene: &Scene, l: &Layer) -> Option<Object> {
    let mut one = Scene::default();
    one.width = scene.width;
    one.height = scene.height;
    one.fps = scene.fps;
    one.frames = scene.frames;
    one.processing_depth = scene.processing_depth;
    one.layers = vec![Arc::new(l.clone())];
    let text = project::write_project(&one, true);
    let doc = wavy_core::json::parse(&text);
    let root = Json::read(&doc, doc.root());
    root.as_object()?.get("layers")?.as_array()?.first()?.as_object().cloned()
}

/// The layer an asset stands for, read as the C++ reads it: a one-layer
/// document of the Main's size.
pub fn layer_of_asset(scene: &Scene, asset: &Object) -> Option<Layer> {
    let mut composition = Object::new();
    composition.insert("width", Json::Integer(i64::from(scene.width)));
    composition.insert("height", Json::Integer(i64::from(scene.height)));
    composition.insert("processingDepth", Json::Integer(i64::from(scene.processing_depth)));
    composition.insert("fps", Json::Integer(i64::from(scene.fps)));
    composition.insert("duration", Json::Integer(i64::from(scene.frames)));
    let mut document = Object::new();
    document.insert("format", Json::String(Wtf8::from("wavy-flo")));
    document.insert("version", Json::Integer(1));
    document.insert("composition", Json::Object(composition));
    document.insert("layers", Json::Array(vec![Json::Object(asset.clone())]));
    document.insert("assets", Json::Array(Vec::new()));
    document.insert("background", Json::String(Wtf8::from(scene.background.name().as_str())));
    document.insert("frame", Json::Double(scene.frame));
    let mut text = Vec::new();
    project::value::write_object_text(&document, true, &mut text);
    let read = project::read_project(&text).ok()?;
    read.layers.first().map(|l| (**l).clone())
}

/// setVideoSourceDuration: a footage's length known, the layer as long as
/// the footage when it was waiting for it.
pub fn set_source_duration(l: &mut Layer, ms: i64, fps: i32) {
    if ms <= 0 {
        return;
    }
    l.source_duration_ms = ms as f64;
    if l.pending_video_duration {
        l.duration = 1f64.max(((l.source_duration_ms - l.source_offset_ms) * f64::from(fps.max(1)) / 1000.0).ceil());
        l.pending_video_duration = false;
    }
}

fn suffix(path: &Path) -> String {
    path.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default()
}

/// A picture's pixels (straight RGBA) as the data a project keeps for a
/// picture with no file of its own: a PNG, base64, in a data URL.
pub(crate) fn png_data_url(rgba: &[u8], width: u32, height: u32) -> Option<Wtf8> {
    let mut bytes = Vec::new();
    {
        let mut encoder = ::png::Encoder::new(&mut bytes, width, height);
        encoder.set_color(::png::ColorType::Rgba);
        encoder.set_depth(::png::BitDepth::Eight);
        let mut writer = encoder.write_header().ok()?;
        writer.write_image_data(rgba).ok()?;
    }
    Some(Wtf8::from(format!("data:image/png;base64,{}", base64_encode(&bytes))))
}

/// Bytes as base64 text (QByteArray::toBase64), padded.
pub(crate) fn base64_encode(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len() * 4 / 3 + 4);
    for chunk in bytes.chunks(3) {
        let b = [chunk[0], *chunk.get(1).unwrap_or(&0), *chunk.get(2).unwrap_or(&0)];
        let n = (u32::from(b[0]) << 16) | (u32::from(b[1]) << 8) | u32::from(b[2]);
        for (k, shift) in [18, 12, 6, 0].into_iter().enumerate() {
            if k <= chunk.len() {
                out.push(TABLE[((n >> shift) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

/// Where a new layer goes: on top, or on top of the group being edited.
fn insert_place(scene: &Scene, group: &Wtf8) -> usize {
    if group.is_empty() {
        return 0;
    }
    let group_at = scene.layers.iter().position(|l| &l.id == group);
    let first_child = scene.layers.iter().position(|l| &l.group_id == group);
    first_child.or(group_at.map(|g| g + 1)).unwrap_or(0)
}

/// importMediaPaths: the files as assets of the Project; how many came in.
pub fn import_paths(s: &mut State, paths: &[std::path::PathBuf]) -> usize {
    if paths.is_empty() {
        return 0;
    }
    s.history.checkpoint(&s.scene);
    let mut imported = 0;
    // What could not come in: the box's title, and the line.
    let mut said: Vec<(&str, String)> = Vec::new();
    for path in &with_folders(paths) {
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let text = path.to_string_lossy().replace('\\', "/");
        let kind = suffix(path);
        if wavy_media::sequence::is_image_sequence_name(&text) {
            match crate::sequences::run_layer(&s.scene, &text) {
                Ok(l) => imported += usize::from(register(s, &l)),
                Err(why) => said.push(("Unsupported media", why)),
            }
            continue;
        }
        // Data read by expressions (footage("name").sourceData): an item of the
        // Project panel, never a layer.
        if matches!(kind.as_str(), "json" | "csv" | "tsv") {
            match wavy_core::project::data::data_file(&text) {
                Err(why) => said.push(("Data", format!("{why}."))),
                Ok(_) => {
                    let whole = std::path::absolute(path).map_or_else(|_| text.clone(), |p| p.to_string_lossy().replace('\\', "/"));
                    let mut object = Object::new();
                    object.insert("type", Json::String(Wtf8::from("data")));
                    object.insert("name", Json::String(Wtf8::from(name.as_str())));
                    object.insert("path", Json::String(Wtf8::from(whole.as_str())));
                    object.insert("assetId", Json::String(new_id()));
                    object.insert("folderId", Json::String(Wtf8::new()));
                    s.scene.assets.push(Json::Object(object));
                    imported += 1;
                }
            }
            continue;
        }
        let mut l = Layer::default();
        l.name = Wtf8::from(name.as_str());
        l.path = Wtf8::from(text.as_str());
        l.duration = f64::from(s.scene.frames);
        l.p[slot::POSITION_X].base = f64::from(s.scene.width) / 2.0;
        l.p[slot::POSITION_Y].base = f64::from(s.scene.height) / 2.0;
        if kind == "psd" {
            if psd_as_layers(s, path) {
                imported += 1;
                continue;
            }
            l.kind = Wtf8::from("image");
        } else if wavy_render::model::model_suffix(&kind) {
            // A 3D model: an OBJ, its .mtl and pictures read from beside it,
            // or a glTF -- .gltf, .glb, a VRM avatar.
            let mesh = wavy_render::model::model_mesh(&text);
            if mesh.triangles.is_empty() {
                said.push(("3D Model", format!("{name}: {}.", mesh.error)));
                continue;
            }
            l.kind = Wtf8::from("model");
            l.name = Wtf8::from(path.file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default().as_str());
            l.three_d = true;
            l.extra.insert("model", Json::Object(wavy_render::model::default_settings(&s.scene)));
        } else if images::import_video_suffixes().contains(&kind.as_str()) {
            l.kind = Wtf8::from("video");
            l.pending_video_duration = true;
            #[cfg(any(windows, target_vendor = "apple", target_os = "android"))]
            if let Some(ms) = wavy_media::native::media_duration_ms(&text) {
                l.source_duration_ms = ms as f64;
            }
        } else if images::import_audio_suffixes().contains(&kind.as_str()) {
            // Sound only: nothing is drawn.
            l.kind = Wtf8::from("audio");
            l.name = Wtf8::from(path.file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default().as_str());
            l.pending_video_duration = true;
            #[cfg(any(windows, target_vendor = "apple", target_os = "android"))]
            if let Some(ms) = wavy_media::native::media_duration_ms(&text) {
                l.source_duration_ms = ms as f64;
            }
        } else if wavy_media::animated::is_animated_image_name(&text) && wavy_media::animated::animated_image_info(&text).frames > 1 {
            // An animated GIF is footage that plays over and over: as long
            // as a picture, the whole Main.
            l.kind = Wtf8::from("video");
            l.audio_enabled = false;
        } else if images::import_image_suffixes().contains(&kind.as_str()) || images::can_read_image_file(&text) {
            if !images::can_read_image_file(&text) {
                said.push(("Unsupported media", format!("{name}: {}", images::unreadable_picture_reason(&kind))));
                continue;
            }
            l.kind = Wtf8::from("image");
        } else {
            said.push(("Unsupported media", format!("{name}: Wavy-Flo cannot read this kind of file ({}).", if kind.is_empty() { "no extension".to_string() } else { format!(".{kind}") })));
            continue;
        }
        // Its keys left out: an asset is the layer as it starts.
        for p in l.p.iter_mut() {
            p.keys.edit(|list| list.clear());
        }
        imported += usize::from(register(s, &l));
    }
    if imported > 0 {
        s.mark();
        s.status = if imported == 1 { "Imported to Project Files".into() } else { format!("Imported {imported} files to Project Files") };
    } else {
        s.history.drop_last();
    }
    if let Some(&(first, _)) = said.first() {
        let title = if said.iter().all(|(t, _)| *t == first) { first } else { "Unsupported media" };
        s.dialogs.told = Some((title.into(), said.into_iter().map(|(_, line)| line).collect::<Vec<_>>().join("\n")));
    }
    imported
}

/// The layer `l` as a new item of the Project.
fn register(s: &mut State, l: &Layer) -> bool {
    let Some(mut object) = layer_object(&s.scene, l) else { return false };
    object.insert("assetId", Json::String(new_id()));
    object.insert("folderId", Json::String(Wtf8::new()));
    if l.source_duration_ms > 0.0 {
        object.insert("sourceDurationMs", Json::Double(l.source_duration_ms));
    }
    s.scene.assets.push(Json::Object(object));
    true
}

/// A folder brings the runs of pictures in it, each as one footage, and the
/// other footage in it (not in its folders) as each would come on its own.
fn with_folders(paths: &[std::path::PathBuf]) -> Vec<std::path::PathBuf> {
    let key = |p: &str| p.replace('\\', "/").to_lowercase();
    let mut out = Vec::new();
    for path in paths {
        if !path.is_dir() {
            out.push(path.clone());
            continue;
        }
        let folder = path.to_string_lossy().replace('\\', "/");
        let runs = wavy_media::sequence::image_sequences_in(&folder);
        let in_runs: std::collections::HashSet<String> = runs.iter().flat_map(|r| wavy_media::sequence::image_sequence_files(r)).map(|f| key(&f)).collect();
        out.extend(runs.iter().map(std::path::PathBuf::from));
        let mut kinds = images::import_image_suffixes();
        kinds.extend(images::import_video_suffixes());
        kinds.extend(images::import_audio_suffixes());
        kinds.push("psd");
        kinds.extend(wavy_render::model::SUFFIXES);
        let mut files: Vec<std::path::PathBuf> = std::fs::read_dir(path).map(|d| d.flatten().map(|e| e.path()).filter(|p| p.is_file()).collect()).unwrap_or_default();
        files.sort();
        for file in files {
            if kinds.contains(&suffix(&file).as_str()) && !in_runs.contains(&key(&std::path::absolute(&file).unwrap_or_else(|_| file.clone()).to_string_lossy())) {
                out.push(file);
            }
        }
    }
    out
}

/// importPsdAsLayers: a Photoshop file cut into layers brought in as those
/// layers, under one Empty in the middle of the Main, and as pictures in a
/// folder of the Project. False when it is to come in as one picture.
fn psd_as_layers(s: &mut State, path: &Path) -> bool {
    let Ok(bytes) = std::fs::read(path) else { return false };
    let read = wavy_core::psd::read(&bytes, 2 << 30);
    let file = read.file;
    if read.error.is_some() || file.layers.len() < 2 || file.width <= 0 || file.height <= 0 {
        return false;
    }
    let name = path.file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let bigger = file.width > s.scene.width || file.height > s.scene.height;
    let answer = rfd::MessageDialog::new()
        .set_title("Import PSD")
        .set_description(format!(
            "{} has {} layers.\n\nYes: every layer of the file becomes a layer of the Main where it lies there, under one Empty that moves and scales them together{}.\nNo: the file comes in flattened, as one picture.\nCancel: it is left out.",
            path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
            file.layers.len(),
            if bigger { format!(" (the file is {} x {}, bigger than the Main: brought down to fit)", file.width, file.height) } else { String::new() }
        ))
        .set_buttons(rfd::MessageButtons::YesNoCancel)
        .show();
    match answer {
        rfd::MessageDialogResult::Yes => {}
        rfd::MessageDialogResult::No => return false,
        _ => return true,
    }
    if s.scene.layers.len() + file.layers.len() + 1 > MAX_LAYERS_PER_COMPOSITION {
        s.status = format!("{name} has {} layers: more than this Main can still take.", file.layers.len());
        return true;
    }
    let group = s.group.clone();
    let insert_at = insert_place(&s.scene, &group);
    let (w, h) = (f64::from(s.scene.width), f64::from(s.scene.height));
    // The canvas in the middle of the Main, one pixel of it a unit of the Main.
    let origin = ((w - f64::from(file.width)) / 2.0, (h - f64::from(file.height)) / 2.0);
    let mut carrier = Layer::default();
    carrier.kind = Wtf8::from("empty");
    carrier.name = Wtf8::from(name.as_str());
    carrier.group_id = group.clone();
    carrier.color = wavy_core::project::Color::from_str("#8175ee");
    carrier.transform_expanded = true;
    carrier.duration = f64::from(s.scene.frames);
    carrier.p[slot::POSITION_X].base = w / 2.0;
    carrier.p[slot::POSITION_Y].base = h / 2.0;
    // Brought down to fit, by the Empty that carries it, when it is bigger.
    let fit = (w / f64::from(file.width)).min(h / f64::from(file.height));
    if bigger && fit > 0.0 && fit < 1.0 {
        carrier.p[slot::SCALE_X].base = fit;
        carrier.p[slot::SCALE_Y].base = fit;
    }
    let mut made = vec![carrier.clone()];
    // A Main keeps its top layer first; the file its bottom one.
    for picture in file.layers.iter().rev() {
        let Some(data) = png_data_url(&picture.pixels, picture.width as u32, picture.height as u32) else { continue };
        let mut l = Layer::default();
        l.kind = Wtf8::from("image");
        l.name = Wtf8::from(String::from_utf8_lossy(&picture.name).as_ref());
        l.picture = Picture::Data(data);
        l.group_id = group.clone();
        l.duration = f64::from(s.scene.frames);
        l.visible = picture.visible;
        l.blend_mode = Wtf8::from(blend_of(&picture.blend));
        l.p[slot::OPACITY].base = picture.opacity;
        // A picture layer is placed by its middle.
        l.p[slot::POSITION_X].base = origin.0 + f64::from(picture.left) + f64::from(picture.width) / 2.0;
        l.p[slot::POSITION_Y].base = origin.1 + f64::from(picture.top) + f64::from(picture.height) / 2.0;
        // Hung from the Empty where it stands (setLayerParent).
        l.parent_id = carrier.id.clone();
        l.parent_bind = [1.0, 0.0, 0.0, 1.0, -w / 2.0, -h / 2.0];
        l.parent_bind_3d = [1.0, 0.0, 0.0, (-w / 2.0) as f32, 0.0, 1.0, 0.0, (-h / 2.0) as f32, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0];
        l.parent_bind_3d_general = true;
        made.push(l);
    }
    // The pictures in the Project too, in a folder of the file's name.
    let folder = new_id();
    let mut folder_object = Object::new();
    folder_object.insert("type", Json::String(Wtf8::from("folder")));
    folder_object.insert("name", Json::String(Wtf8::from(name.as_str())));
    folder_object.insert("assetId", Json::String(folder.clone()));
    folder_object.insert("folderId", Json::String(Wtf8::new()));
    folder_object.insert("expanded", Json::Bool(false));
    s.scene.assets.push(Json::Object(folder_object));
    for picture in made.iter().skip(1) {
        let mut asset = picture.clone();
        asset.parent_id = Wtf8::new();
        asset.parent_bind = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];
        asset.parent_bind_3d = [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0];
        asset.parent_bind_3d_general = false;
        asset.group_id = Wtf8::new();
        if let Some(mut object) = layer_object(&s.scene, &asset) {
            object.insert("assetId", Json::String(new_id()));
            object.insert("folderId", Json::String(folder.clone()));
            s.scene.assets.push(Json::Object(object));
        }
    }
    for (k, l) in made.into_iter().enumerate() {
        s.scene.layers.insert(insert_at + k, Arc::new(l));
    }
    s.chosen = Some(insert_at);
    s.picked.clear();
    true
}

/// Photoshop's four letters for a blend mode, as Wavy-Flo names it.
fn blend_of(code: &[u8]) -> &'static str {
    match code {
        b"dark" => "darken",
        b"mul " => "multiply",
        b"idiv" => "colorBurn",
        b"lite" => "lighten",
        b"scrn" => "screen",
        b"div " => "colorDodge",
        b"lddg" => "add",
        b"over" => "overlay",
        b"sLit" => "softLight",
        b"hLit" => "hardLight",
        b"diff" => "difference",
        b"smud" => "exclusion",
        _ => "normal",
    }
}

/// addProjectAsset: the asset put into the Main (or the group being
/// edited) as a layer of its own, from `start`, chosen.
pub fn add_asset(s: &mut State, asset: usize, start: f64) {
    let Some(object) = s.scene.assets.get(asset).and_then(Json::as_object).cloned() else { return };
    if matches!(object.text("type").to_string().as_str(), "folder" | "data") {
        return;
    }
    if s.scene.layers.len() >= MAX_LAYERS_PER_COMPOSITION {
        s.status = format!("This Main already holds {MAX_LAYERS_PER_COMPOSITION} layers, which is the most it can carry.");
        return;
    }
    let Some(mut layer) = layer_of_asset(&s.scene, &object) else {
        s.status = format!("Cannot read {}", object.text("name"));
        return;
    };
    let group = s.group.clone();
    let frames = s.scene.frames;
    layer.id = new_id();
    layer.group_id = group.clone();
    layer.parent_id = Wtf8::new();
    layer.parent_bind = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];
    layer.parent_bind_3d = [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0];
    layer.parent_bind_3d_general = false;
    layer.start = if start >= 0.0 { start.clamp(0.0, f64::from((frames - 1).max(0))) } else { 0.0 };
    layer.duration = 1f64.max(f64::from(frames) - layer.start);
    if layer.kind == "video" || layer.kind == "audio" {
        layer.source_offset_ms = 0.0;
        layer.pending_video_duration = true;
        let ms = layer.source_duration_ms as i64;
        set_source_duration(&mut layer, ms, s.scene.fps);
    }
    let at = insert_place(&s.scene, &group);
    s.change(|scene| {
        scene.layers.insert(at, Arc::new(layer));
        scene.selected = at as i32;
    });
    s.chosen = Some(at);
    s.picked.clear();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_model_and_a_data_file_come_into_the_project() {
        let folder = std::env::temp_dir().join(format!("wavy_import_model_{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("tri.obj"), "v -1 -1 0\nv 1 -1 0\nv 0 1 0\nf 1 2 3\n").unwrap();
        std::fs::write(folder.join("scores.csv"), "name,score\nAna,3\n").unwrap();
        std::fs::write(folder.join("empty.obj"), "# nothing\n").unwrap();
        let mut s = State::for_tests();
        let n = import_paths(&mut s, &[folder.join("tri.obj"), folder.join("scores.csv"), folder.join("empty.obj")]);
        assert_eq!(n, 2);
        let asset = |i: usize| s.scene.assets[i].as_object().unwrap().clone();
        assert_eq!((asset(0).text("type").to_string(), asset(0).text("name").to_string()), ("model".into(), "tri".into()));
        assert_eq!((asset(1).text("type").to_string(), asset(1).text("name").to_string()), ("data".into(), "scores.csv".into()));
        assert_eq!(s.dialogs.told.as_ref().map(|t| t.0.as_str()), Some("3D Model"));
        // Into the Main: a model layer, as it was imported.
        let l = layer_of_asset(&s.scene, &asset(0)).expect("a layer");
        assert!(l.kind == "model" && l.three_d && wavy_render::model::settings(&l).is_some());
    }

    #[test]
    fn an_asset_read_back_as_its_layer() {
        let mut scene = Scene::default();
        scene.width = 640;
        scene.height = 360;
        let mut l = Layer::default();
        l.kind = Wtf8::from("image");
        l.name = Wtf8::from("cat.png");
        l.path = Wtf8::from("D:/pictures/cat.png");
        l.p[slot::POSITION_X].base = 320.0;
        let object = layer_object(&scene, &l).expect("written");
        assert_eq!(object.text("type"), "image");
        let back = layer_of_asset(&scene, &object).expect("read");
        assert_eq!(back.name, l.name);
        assert_eq!(back.path, l.path);
        assert_eq!(back.p[slot::POSITION_X].base, 320.0);
    }

    #[test]
    fn a_picture_kept_as_data() {
        let url = png_data_url(&[255, 0, 0, 255], 1, 1).expect("made");
        assert!(url.to_str().starts_with("data:image/png;base64,iVBORw0KGgo"));
    }
}
