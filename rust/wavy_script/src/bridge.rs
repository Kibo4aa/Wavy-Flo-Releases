//! The native bridge (script_host.cpp's ScriptBridge): what wavy.js, ae.js
//! and scriptui.js are built on, exposed to them as __wf. Frames are the
//! Main's (a layer's keys are told and taken in them, not in the layer's
//! own); colours are [r, g, b, a] from 0 to 1.
//!
//! It runs beside the Main -- on the editor's side -- and answers one call at
//! a time: a call that waits (a movie rendered, a point tracked, a dialog)
//! is taken apart by the script's side into calls that do not.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::sync::Arc;
use std::time::{Duration, Instant};

use wavy_core::edit;
use wavy_core::keys;
use wavy_core::orientation;
use wavy_core::project::frame::Frames;
use wavy_core::project::{self, slot, Color, Json, Layer, Object, Property, Scene, Wtf8, BLEND_MODES, MAX_LAYERS_PER_COMPOSITION, PROPERTY_COUNT, PROPERTY_KEYS, PROPERTY_NAMES};

use crate::host::{Host, Work};
use crate::paths::{self, native_path};
use crate::places;
use crate::tracking::{self, TrackJob, TrackRun};
use crate::ui::Tree;
use crate::value::{color_from, color_list, map, V};

/// wavy.image's picture: straight RGBA, 8 bits a channel.
#[derive(Clone)]
pub struct Image {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

struct Timer {
    every: Duration,
    repeat: bool,
    due: Instant,
}

enum Job {
    Render { work: Arc<Work>, target: String, name: String },
    Track { run: Arc<TrackRun>, layer: Wtf8, point: usize, points: Vec<edit::TrackPoint>, total: i32 },
}

/// One script's side of the editor: what it made and holds.
pub struct Bridge {
    /// What it wrote (wavy.log, $.writeln, and its dialogs' messages).
    pub output: Vec<String>,
    /// Dialogs answered at once: alert passed, confirm yes, prompt its preset.
    pub unattended: bool,
    depth: i32,
    touched: bool,
    stepped: bool,
    pub ui: Tree,
    pub images: BTreeMap<i32, Image>,
    next_image: i32,
    timers: BTreeMap<i32, Timer>,
    next_timer: i32,
    listening: BTreeSet<String>,
    seen_frame: f64,
    seen_selection: Vec<String>,
    seen_playing: bool,
    seen_revision: u64,
    commands: BTreeSet<i32>,
    next_command: i32,
    jobs: BTreeMap<i32, Job>,
    next_job: i32,
    renderer: Option<wavy_render::Renderer>,
    /// The footage readers of the frames scripts draw.
    #[cfg(any(windows, target_vendor = "apple", target_os = "android"))]
    readers: wavy_export::Readers,
    /// The Script Console's runs: whether each ran, and what is shown for it.
    pub console: Vec<(bool, String)>,
    /// The names Tab could finish with, once worked out.
    pub completions: Option<Vec<String>>,
}

impl Default for Bridge {
    fn default() -> Bridge {
        Bridge::new()
    }
}

type Done = Result<V, String>;

fn gone() -> String {
    "The layer is gone (it was deleted)".into()
}

fn index_of(scene: &Scene, id: &Wtf8) -> Option<usize> {
    scene.layers.iter().position(|l| l.id == *id)
}

fn property_count(l: &Layer) -> usize {
    PROPERTY_COUNT + l.extra_curves.len()
}

fn ease_named(name: &str) -> keys::Ease {
    keys::ease_by_name(name)
}

fn ease_text(e: keys::Ease) -> String {
    keys::ease_name(e)
}

/// A value deep-merged into another: objects field by field, anything else replaced.
fn merged(into: &Json, patch: &Json) -> Json {
    match (into, patch) {
        (Json::Object(a), Json::Object(p)) => {
            let mut out = a.clone();
            for m in p.members() {
                let key = m.key.to_str();
                let next = merged(a.get(&key).unwrap_or(&Json::Null), &m.value);
                out.insert(&key, next);
            }
            Json::Object(out)
        }
        _ => patch.clone(),
    }
}

/// The Main's numbers in a scene of its own, to read a layer through.
fn holder_of(scene: &Scene) -> Scene {
    Scene { width: scene.width, height: scene.height, fps: scene.fps, frames: scene.frames, ..Scene::default() }
}

fn document_of(holder: &Scene) -> Object {
    let bytes = project::write_project(holder, true);
    let doc = wavy_core::json::parse(&bytes);
    match Json::read(&doc, doc.root()) {
        Json::Object(o) => o,
        _ => Object::new(),
    }
}

/// layerJson: the layer whole, as the project file keeps it.
pub fn layer_json(scene: &Scene, l: &Layer) -> Object {
    let mut holder = holder_of(scene);
    holder.layers = vec![Arc::new(l.clone())];
    document_of(&holder).get("layers").and_then(Json::as_array).and_then(|a| a.first()).and_then(Json::as_object).cloned().unwrap_or_default()
}

/// qt_div_257: a 16-bit channel as 8 bits, as QColor::red() gives it.
fn eight(v: u16) -> u8 {
    let x = u32::from(v);
    ((x - (x >> 8) + 0x80) >> 8) as u8
}

/// SourceOver of a premultiplied frame on a colour (overBackground), as
/// straight RGBA.
fn over_background(frame: &[u8], background: &Color) -> Vec<u8> {
    let (r, g, b, a) = (eight(background.red), eight(background.green), eight(background.blue), eight(background.alpha));
    let byte_mul = |x: u32, s: u32| {
        let t = x * s;
        (t + (t >> 8) + 0x80) >> 8
    };
    // The background premultiplied, then the frame over it.
    let bg = [byte_mul(u32::from(r), u32::from(a)), byte_mul(u32::from(g), u32::from(a)), byte_mul(u32::from(b), u32::from(a)), u32::from(a)];
    let mut out = vec![0u8; frame.len()];
    for (o, px) in out.chunks_exact_mut(4).zip(frame.chunks_exact(4)) {
        let inv = 255 - u32::from(px[3]);
        let mut pre = [0u8; 4];
        for c in 0..4 {
            pre[c] = (u32::from(px[c]) + byte_mul(bg[c], inv)).min(255) as u8;
        }
        o.copy_from_slice(&pre);
    }
    wavy_render::pixels::unpremultiply_all(&mut out);
    out
}

fn image_of_read(read: wavy_media::images::Read) -> Image {
    let mut rgba = read.rgba;
    if read.premultiplied {
        wavy_render::pixels::unpremultiply_all(&mut rgba);
    }
    Image { width: read.width, height: read.height, rgba }
}

/// A picture saved by its ending (png, jpg, bmp, gif, tif, webp), `quality`
/// 0..100 for JPEG (-1 the usual).
fn save_image(im: &Image, target: &str, quality: i32) -> bool {
    let Some(buffer) = image::RgbaImage::from_raw(im.width, im.height, im.rgba.clone()) else { return false };
    if let Some(parent) = std::path::Path::new(target).parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let lower = target.to_lowercase();
    if lower.ends_with(".jpg") || lower.ends_with(".jpeg") {
        let Ok(file) = std::fs::File::create(target) else { return false };
        let q = if (0..=100).contains(&quality) { quality as u8 } else { 75 };
        let mut writer = std::io::BufWriter::new(file);
        let rgb = image::DynamicImage::ImageRgba8(buffer).to_rgb8();
        return image::codecs::jpeg::JpegEncoder::new_with_quality(&mut writer, q).encode_image(&rgb).is_ok();
    }
    buffer.save(target).is_ok()
}

fn file_info(path: &str) -> V {
    let Ok(meta) = std::fs::metadata(path) else { return V::Map(Vec::new()) };
    let ms = |t: std::io::Result<std::time::SystemTime>| t.ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0.0, |d| d.as_millis() as f64);
    let name = paths::file_name(path);
    #[cfg(windows)]
    let hidden = {
        use std::os::windows::fs::MetadataExt;
        meta.file_attributes() & 0x2 != 0 || name.starts_with('.')
    };
    #[cfg(not(windows))]
    let hidden = name.starts_with('.');
    map([
        ("size", V::Num(meta.len() as f64)),
        ("modified", V::Num(ms(meta.modified()))),
        ("created", V::Num(ms(meta.created()))),
        ("folder", V::Bool(meta.is_dir())),
        ("hidden", V::Bool(hidden)),
        ("readonly", V::Bool(meta.permissions().readonly())),
    ])
}

/// A wildcard ("*.jsx", "a?.txt") against a name, the case not minded.
fn wildcard(pattern: &str, name: &str) -> bool {
    let p: Vec<char> = pattern.to_lowercase().chars().collect();
    let n: Vec<char> = name.to_lowercase().chars().collect();
    let (mut pi, mut ni, mut star, mut mark) = (0, 0, None, 0);
    while ni < n.len() {
        if pi < p.len() && (p[pi] == '?' || p[pi] == n[ni]) {
            pi += 1;
            ni += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star = Some(pi);
            mark = ni;
            pi += 1;
        } else if let Some(s) = star {
            pi = s + 1;
            mark += 1;
            ni = mark;
        } else {
            return false;
        }
    }
    while pi < p.len() && p[pi] == '*' {
        pi += 1;
    }
    pi == p.len()
}

/// Text in an encoding ("UTF-8" unless said; "BINARY" byte for byte).
fn decode_text(bytes: &[u8], encoding: &str) -> String {
    let e = encoding.to_ascii_uppercase().replace('_', "-");
    match e.as_str() {
        "BINARY" | "ISO-8859-1" | "LATIN1" | "LATIN-1" => bytes.iter().map(|&b| char::from(b)).collect(),
        "UTF-16" | "UTF-16LE" | "UCS-2" => {
            let body = bytes.strip_prefix(&[0xFF, 0xFE]).unwrap_or(bytes);
            String::from_utf16_lossy(&body.chunks_exact(2).map(|b| u16::from_le_bytes([b[0], b[1]])).collect::<Vec<_>>())
        }
        "UTF-16BE" => String::from_utf16_lossy(&bytes.strip_prefix(&[0xFE, 0xFF]).unwrap_or(bytes).chunks_exact(2).map(|b| u16::from_be_bytes([b[0], b[1]])).collect::<Vec<_>>()),
        _ => {
            let text = String::from_utf8_lossy(bytes).into_owned();
            text.strip_prefix('\u{FEFF}').map(str::to_string).unwrap_or(text)
        }
    }
}

fn encode_text(text: &str, encoding: &str) -> Vec<u8> {
    let e = encoding.to_ascii_uppercase().replace('_', "-");
    match e.as_str() {
        "BINARY" | "ISO-8859-1" | "LATIN1" | "LATIN-1" => text.chars().map(|c| if (c as u32) < 256 { c as u8 } else { b'?' }).collect(),
        "UTF-16" | "UTF-16LE" | "UCS-2" => text.encode_utf16().flat_map(u16::to_le_bytes).collect(),
        "UTF-16BE" => text.encode_utf16().flat_map(u16::to_be_bytes).collect(),
        _ => text.as_bytes().to_vec(),
    }
}

/// renderSettingsFrom: format ("mp4", "png" -- a sequence --, "mov",
/// "movpng", "prores", "gif", "webm", "webp", "apng", or 0..8), depth,
/// bitrate, audio, alpha, from, to.
fn render_settings(o: &V) -> Result<Object, String> {
    const NAMES: [&str; 9] = ["mp4", "png", "mov", "movpng", "prores", "gif", "webm", "webp", "apng"];
    let format = match o.get("format") {
        None => 0,
        Some(V::Str(s)) => NAMES.iter().position(|n| *n == s.to_str().to_lowercase()).ok_or("format is one of mp4, png, mov, movpng, prores, gif, webm, webp, apng")? as i32,
        Some(other) => other.int().clamp(0, 8),
    };
    let depth = o.int_or("depth", 0);
    let mut s = Object::new();
    s.insert("format", Json::Integer(i64::from(format)));
    s.insert("processingDepth", Json::Integer(if matches!(depth, 8 | 16 | 32) { i64::from(depth) } else { 0 }));
    s.insert("bitrateMbps", Json::Integer(i64::from(o.int_or("bitrate", 50).clamp(1, 2000))));
    s.insert("includeAudio", Json::Bool(o.flag_or("audio", true)));
    s.insert("preserveTransparency", Json::Bool(o.flag_or("alpha", false)));
    s.insert("firstFrame", Json::Integer(i64::from(o.int_or("from", 0).max(0))));
    s.insert("lastFrame", Json::Integer(i64::from(o.int_or("to", -1))));
    Ok(s)
}

fn safe_name(name: &str) -> String {
    let made: String = name.chars().map(|c| if "<>:\"/\\|?*".contains(c) || (c as u32) < 32 { '_' } else { c }).collect();
    let made = made.trim().to_string();
    if made.is_empty() {
        "Render".into()
    } else {
        made
    }
}

/// renderQueueTarget: a movie's file with the ending its format needs, or a
/// PNG sequence's folder (one not there yet).
pub fn render_target(output: &str, name: &str, format: i32) -> String {
    let extension = match format {
        0 | 9 | 10 => ".mp4",
        5 => ".gif",
        6 => ".webm",
        7 => ".webp",
        8 => ".png",
        2..=4 | 11 | 12 => ".mov",
        _ => "",
    };
    let current = || paths::clean_path(&std::env::current_dir().unwrap_or_default().to_string_lossy());
    if format == 1 {
        let parent = if output.is_empty() { current() } else { paths::absolute(output) };
        let base = format!("{} frames", safe_name(name));
        let mut candidate = format!("{parent}/{base}");
        let mut n = 2;
        while std::path::Path::new(&candidate).exists() && n < 10000 {
            candidate = format!("{parent}/{base} {n}");
            n += 1;
        }
        return candidate;
    }
    // An APNG may be named .apng as well as .png.
    if output.to_lowercase().ends_with(extension) || (format == 8 && output.to_lowercase().ends_with(".apng")) {
        return output.to_string();
    }
    let p = std::path::Path::new(output);
    if output.is_empty() || p.is_dir() {
        let folder = if output.is_empty() { current() } else { paths::absolute(output) };
        format!("{folder}/{}{extension}", safe_name(name))
    } else {
        let stem = p.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        format!("{}/{stem}{extension}", paths::folder_of(output))
    }
}

impl Bridge {
    pub fn new() -> Bridge {
        Bridge {
            output: Vec::new(),
            unattended: false,
            depth: 0,
            touched: false,
            stepped: false,
            ui: Tree::default(),
            images: BTreeMap::new(),
            next_image: 1,
            timers: BTreeMap::new(),
            next_timer: 1,
            listening: BTreeSet::new(),
            seen_frame: 0.0,
            seen_selection: Vec::new(),
            seen_playing: false,
            seen_revision: 0,
            commands: BTreeSet::new(),
            next_command: 1,
            jobs: BTreeMap::new(),
            next_job: 1,
            renderer: None,
            #[cfg(any(windows, target_vendor = "apple", target_os = "android"))]
            readers: Default::default(),
            console: Vec::new(),
            completions: None,
        }
    }

    /// Entered from outside: one step for Undo.
    pub fn enter(&mut self) {
        if self.depth == 0 {
            self.touched = false;
            self.stepped = false;
        }
        self.depth += 1;
    }

    /// ... and the editor brought up to date when it is done, if anything changed.
    pub fn leave(&mut self, host: &mut dyn Host) {
        self.depth -= 1;
        if self.depth > 0 {
            return;
        }
        self.depth = 0;
        if self.touched {
            host.refresh();
        }
        if let Some(r) = host.revision() {
            self.seen_revision = r;
        }
    }

    fn change(&mut self, host: &mut dyn Host) {
        self.touched = true;
        if self.stepped {
            return;
        }
        self.stepped = true;
        host.checkpoint();
    }

    fn refresh_if_touched(&mut self, host: &mut dyn Host) {
        if self.touched {
            host.refresh();
        }
    }

    /// Whether a window it opened, a timer, a menu item or something it
    /// listens for is still there.
    pub fn alive(&self) -> bool {
        if !self.timers.is_empty() || !self.listening.is_empty() || !self.commands.is_empty() {
            return true;
        }
        self.ui.controls.iter().any(|(&id, c)| c.alive && c.parent == 0 && (c.external || self.ui.visible(id)))
    }

    /// The timers due now (and those that repeat set going again).
    pub fn due_timers(&mut self) -> Vec<i32> {
        let now = Instant::now();
        let due: Vec<i32> = self.timers.iter().filter(|(_, t)| t.due <= now).map(|(&id, _)| id).collect();
        for id in &due {
            if let Some(t) = self.timers.get_mut(id) {
                if t.repeat {
                    t.due = now + t.every;
                }
            }
        }
        due
    }

    /// When the next timer is due.
    pub fn next_due(&self) -> Option<Instant> {
        self.timers.values().map(|t| t.due).min()
    }

    pub fn timer_repeats(&self, id: i32) -> bool {
        self.timers.get(&id).is_some_and(|t| t.repeat)
    }

    pub fn listens(&self, event: &str) -> bool {
        self.listening.contains(event)
    }

    /// poll: what changed in the editor since it last looked.
    pub fn poll(&mut self, host: &mut dyn Host) -> Vec<(String, V)> {
        let mut out = Vec::new();
        if self.listening.is_empty() || self.depth > 0 {
            return out;
        }
        let frame = host.scene().frame;
        if self.listening.contains("frame") && frame != self.seen_frame {
            self.seen_frame = frame;
            out.push(("frame".into(), V::Num(frame)));
        }
        if self.listening.contains("selection") {
            if let Some(now) = host.selected_layers() {
                if now != self.seen_selection {
                    self.seen_selection = now.clone();
                    out.push(("selection".into(), V::from(now)));
                }
            }
        }
        if self.listening.contains("play") || self.listening.contains("stop") {
            if let Some(now) = host.playing() {
                if now != self.seen_playing {
                    self.seen_playing = now;
                    out.push((if now { "play" } else { "stop" }.into(), V::Num(host.scene().frame)));
                }
            }
        }
        if self.listening.contains("change") {
            if let Some(now) = host.revision() {
                if now != self.seen_revision {
                    self.seen_revision = now;
                    out.push(("change".into(), V::Undef));
                }
            }
        }
        out
    }

    /// wavy.script.end, and the end of the runner: its timers, its menu
    /// items, what it listened for.
    pub fn end_all(&mut self, host: &mut dyn Host) {
        self.timers.clear();
        self.listening.clear();
        for id in std::mem::take(&mut self.commands) {
            host.remove_command(id);
        }
    }

    /// The renderer of scripts' own frames, with the program's effects.
    fn renderer(&mut self) -> &mut wavy_render::Renderer {
        self.renderer.get_or_insert_with(|| {
            let mut renderer = wavy_render::Renderer::new();
            renderer.set_packs(wavy_render::packs::program_packs(None));
            renderer
        })
    }

    /// A frame of a composition as straight RGBA, `width` wide (0: its own size).
    fn render_image(&mut self, host: &mut dyn Host, composition: &Wtf8, frame: f64, width: i32, transparent: bool) -> Option<Image> {
        self.refresh_if_touched(host);
        let mut shown = edit::composition_scene(host.scene(), composition);
        if frame.is_finite() {
            shown.frame = frame;
        }
        // A script's frame is a rendered one: no Reference Layers in it.
        project::leave_out_reference_layers(&mut shown);
        let (mut w, mut h) = (shown.width.max(1), shown.height.max(1));
        if width > 0 {
            h = ((f64::from(width) * f64::from(shown.height) / f64::from(shown.width.max(1))).round() as i32).max(1);
            w = width;
        }
        let picture = match host.render(&shown, shown.frame, w as u32, h as u32) {
            Some(p) => p,
            None => {
                self.renderer();
                let renderer = self.renderer.as_mut()?;
                #[cfg(any(windows, target_vendor = "apple", target_os = "android"))]
                {
                    let frames = wavy_core::project::frame::Frames::new(&shown);
                    // Footage that cannot be read is left out, as in a render.
                    let _ = wavy_export::set_footage(renderer, &shown, &frames, shown.frame, &mut self.readers);
                }
                renderer.render(&shown, shown.frame, w as u32, h as u32)
            }
        };
        let mut rgba = picture.data().to_vec();
        if transparent {
            wavy_render::pixels::unpremultiply_all(&mut rgba);
        } else {
            rgba = over_background(&rgba, &shown.background);
        }
        Some(Image { width: picture.width(), height: picture.height(), rgba })
    }

    fn keep_image(&mut self, image: Image) -> i32 {
        if image.width == 0 || image.height == 0 {
            return 0;
        }
        let id = self.next_image;
        self.next_image += 1;
        self.images.insert(id, image);
        id
    }

    fn image(&self, id: i32) -> Result<&Image, String> {
        self.images.get(&id).ok_or_else(|| "That picture is gone (it was freed)".to_string())
    }

    /// One of the bridge's calls, by name, with the script's arguments.
    pub fn call(&mut self, host: &mut dyn Host, name: &str, a: &[V]) -> Done {
        let undef = V::Undef;
        let arg = |i: usize| a.get(i).unwrap_or(&undef);
        let text = |i: usize| arg(i).text();
        let num = |i: usize| arg(i).num();
        let int = |i: usize| arg(i).int();
        let flag = |i: usize| arg(i).flag();
        match name {
            // --- The project --------------------------------------------------------
            "project" => {
                let main = host.main_name().unwrap_or_else(|| "Main 01".into());
                let file = host.project_file().unwrap_or_default();
                let active = host.active_composition().unwrap_or_default();
                let version = host.version();
                let s = host.scene();
                Ok(map([
                    ("width", V::Int(s.width)),
                    ("height", V::Int(s.height)),
                    ("fps", V::Int(s.fps)),
                    ("frames", V::Int(s.frames)),
                    ("frame", V::Num(s.frame)),
                    ("depth", V::Int(s.processing_depth)),
                    ("background", color_list(&s.background)),
                    ("linearLight", V::Bool(s.linear_light)),
                    ("motionBlur", V::Bool(s.motion_blur)),
                    ("hideTucked", V::Bool(s.extra.get("hideTucked").is_some_and(|v| v.to_bool(false)))),
                    ("playStart", V::Int(s.play_start)),
                    ("playEnd", V::Int(s.play_end)),
                    ("mainName", V::from(main)),
                    ("file", V::from(file)),
                    ("active", V::from(active)),
                    ("version", V::from(version)),
                ]))
            }
            "setProject" => {
                let key = text(0).to_string();
                let value = arg(1);
                if key == "frame" {
                    let s = host.scene();
                    s.frame = value.num().round().clamp(0.0, f64::from((s.frames - 1).max(0)));
                    self.touched = true;
                    return Ok(V::Undef);
                }
                self.change(host);
                let s = host.scene();
                match key.as_str() {
                    "width" => s.width = value.int().clamp(16, 7680),
                    "height" => s.height = value.int().clamp(16, 7680),
                    "frames" => s.frames = value.int().clamp(1, 30 * 60 * 120),
                    "depth" => {
                        let bits = value.int();
                        s.processing_depth = if bits == 32 { 32 } else if bits == 16 { 16 } else { 8 };
                    }
                    "background" => s.background = color_from(value),
                    "linearLight" => s.linear_light = value.flag(),
                    "motionBlur" => s.motion_blur = value.flag(),
                    "hideTucked" => {
                        if value.flag() {
                            s.extra.insert("hideTucked", Json::Bool(true));
                        } else {
                            s.extra.remove("hideTucked");
                        }
                    }
                    "playStart" => s.play_start = value.int(),
                    "playEnd" => s.play_end = value.int(),
                    _ => return Err(format!("The project has no setting \"{key}\" a script can set")),
                }
                Ok(V::Undef)
            }
            "compositions" => {
                let main = host.main_name().unwrap_or_else(|| "Main 01".into());
                let mut out = vec![map([("id", V::from("")), ("name", V::from(main))])];
                for l in &host.scene().layers {
                    // An instance shows another's layers: a layer, not a composition.
                    if l.kind == "group" && !wavy_core::essential::is_instance(l) {
                        out.push(map([("id", V::from(&l.id)), ("name", V::from(&l.name))]));
                    }
                }
                Ok(V::List(out))
            }
            "openComposition" => {
                host.open_composition(&text(0).to_str());
                Ok(V::Undef)
            }
            "layerIds" => {
                let comp = text(0);
                let all = comp == "*";
                Ok(V::List(host.scene().layers.iter().filter(|l| all || l.group_id == comp).map(|l| V::from(&l.id)).collect()))
            }
            "selectedLayers" => Ok(V::from(host.selected_layers().unwrap_or_default())),
            "selectLayers" => {
                let ids: Vec<String> = arg(0).texts().iter().map(Wtf8::to_string).collect();
                host.select_layers(&ids);
                self.touched = true;
                Ok(V::Undef)
            }

            // --- A layer --------------------------------------------------------------
            "layerGet" => self.layer_get(host, &text(0), &text(1).to_str()),
            "layerSet" => self.layer_set(host, &text(0), &text(1).to_str(), arg(2)),
            "layerData" => {
                let id = text(0);
                let li = index_of(host.scene(), &id).ok_or_else(gone)?;
                let s = host.scene();
                Ok(V::from_object(&layer_json(s, &s.layers[li])))
            }
            "layerPatch" => self.layer_patch(host, &text(0), arg(1)),
            "addLayer" => self.add_layer(host, &text(0), &text(1).to_str(), arg(2)),
            "addStructure" => {
                let (group, ids) = (text(0), arg(1).texts());
                self.change(host);
                let s = host.scene();
                let picked: Vec<usize> = ids.iter().filter_map(|id| index_of(s, id)).collect();
                match edit::wrap_in_structure(s, &picked, &group) {
                    Some((id, _)) => Ok(V::Str(id)),
                    None => Err("This project already holds the most layers it can carry".into()),
                }
            }
            "removeLayer" => {
                let id = text(0);
                let Some(_) = index_of(host.scene(), &id) else { return Ok(V::Undef) };
                self.change(host);
                let sc = host.scene();
                let mut going: HashSet<Wtf8> = HashSet::from([id.clone()]);
                let mut more = true;
                while more {
                    more = false;
                    for l in &sc.layers {
                        if !going.contains(&l.id) && going.contains(&l.group_id) {
                            going.insert(l.id.clone());
                            more = true;
                        }
                    }
                }
                for i in 0..sc.layers.len() {
                    if !going.contains(&sc.layers[i].id) && going.contains(&sc.layers[i].parent_id) {
                        edit::set_layer_parent(sc, i, None);
                    }
                }
                for l in sc.layers.iter_mut() {
                    if going.contains(&l.track_matte_id) {
                        Arc::make_mut(l).track_matte_id = Wtf8::new();
                    }
                }
                sc.layers.retain(|l| !going.contains(&l.id));
                sc.selected = sc.selected.min(sc.layers.len() as i32 - 1);
                Ok(V::Undef)
            }
            "moveLayer" => {
                let id = text(0);
                let Some(from) = index_of(host.scene(), &id) else { return Ok(V::Undef) };
                let sc = host.scene();
                let comp = sc.layers[from].group_id.clone();
                let places: Vec<usize> = (0..sc.layers.len()).filter(|&i| sc.layers[i].group_id == comp).collect();
                let index = int(1).clamp(1, places.len() as i32);
                let to = places[(index - 1) as usize];
                if to == from {
                    return Ok(V::Undef);
                }
                self.change(host);
                let sc = host.scene();
                let selected = usize::try_from(sc.selected).ok().and_then(|i| sc.layers.get(i)).map(|l| l.id.clone());
                let moving = sc.layers.remove(from);
                sc.layers.insert(to.min(sc.layers.len()), moving);
                if let Some(sel) = selected {
                    sc.selected = index_of(sc, &sel).map_or(-1, |i| i as i32);
                }
                Ok(V::Undef)
            }
            "duplicateLayer" => {
                let id = text(0);
                let Some(at) = index_of(host.scene(), &id) else { return Ok(V::from("")) };
                if host.scene().layers[at].kind == "group" {
                    return Err("A group cannot be duplicated from a script yet".into());
                }
                self.change(host);
                let sc = host.scene();
                let mut copy = (*sc.layers[at]).clone();
                copy.id = project::new_id();
                let new_id = copy.id.clone();
                sc.layers.insert(at, Arc::new(copy));
                Ok(V::from(new_id))
            }
            "shiftKeys" => {
                let id = text(0);
                let frames = num(1);
                index_of(host.scene(), &id).ok_or_else(gone)?;
                if frames == 0.0 {
                    return Ok(V::Undef);
                }
                self.change(host);
                let li = index_of(host.scene(), &id).ok_or_else(gone)?;
                let l = Arc::make_mut(&mut host.scene().layers[li]);
                for p in edit::curves_mut(l) {
                    p.keys.edit(|list| {
                        for k in list.keys_mut() {
                            k.frame += frames;
                        }
                    });
                }
                Ok(V::Undef)
            }
            "layerBounds" => {
                let id = text(0);
                let li = index_of(host.scene(), &id).ok_or_else(gone)?;
                let mut copy = host.scene().clone();
                if num(1).is_finite() {
                    copy.frame = num(1);
                }
                let frame = copy.frame;
                let r = self.renderer().bounds(&copy, li, frame);
                Ok(V::List(vec![V::Num(r.x), V::Num(r.y), V::Num(r.w), V::Num(r.h)]))
            }
            "toComposition" => {
                let id = text(0);
                let li = index_of(host.scene(), &id).ok_or_else(gone)?;
                let s = host.scene();
                let frame = if num(3).is_finite() { num(3) } else { s.frame };
                let (x, y) = Frames::new(s).world_transform(li, frame).map(num(1), num(2));
                Ok(V::List(vec![V::Num(x), V::Num(y)]))
            }

            // --- Properties -------------------------------------------------------------
            "propertyNames" => Ok(V::List(
                (0..PROPERTY_COUNT).map(|i| map([("index", V::Int(i as i32)), ("key", V::from(PROPERTY_KEYS[i])), ("name", V::from(PROPERTY_NAMES[i]))])).collect(),
            )),
            "curveIds" => {
                let id = text(0);
                let s = host.scene();
                Ok(index_of(s, &id).map_or(V::List(Vec::new()), |li| V::List(s.layers[li].extra_curve_ids.iter().map(V::from).collect())))
            }
            "curve" => {
                let (id, curve, create, initial) = (text(0), text(1), flag(2), num(3));
                let li = index_of(host.scene(), &id).ok_or_else(gone)?;
                let mut at = host.scene().layers[li].find_extra(&curve);
                if at.is_none() && create {
                    self.change(host);
                    let l = Arc::make_mut(&mut host.scene().layers[li]);
                    at = Some(l.add_extra(&curve, initial));
                }
                Ok(V::Int(at.map_or(-1, |i| i as i32)))
            }
            "value" => {
                let (li, index) = self.property(host, &text(0), int(1))?;
                let s = host.scene();
                let frame = if num(2).is_finite() { num(2) } else { s.frame };
                let t = frame - s.layers[li].start;
                Ok(V::Num(Frames::new(s).value(li, index as i32, t)))
            }
            "keyedValue" => {
                let (li, index) = self.property(host, &text(0), int(1))?;
                let s = host.scene();
                let frame = if num(2).is_finite() { num(2) } else { s.frame };
                let l = &s.layers[li];
                Ok(V::Num(l.keyed_at(index, frame - l.start)))
            }
            "base" => {
                let (li, index) = self.property(host, &text(0), int(1))?;
                Ok(V::Num(host.scene().layers[li].at(index).map_or(0.0, |p| p.base)))
            }
            "setBase" => {
                let (li, index) = self.property(host, &text(0), int(1))?;
                if host.scene().layers[li].at(index).is_some_and(|p| !p.keys.is_empty()) {
                    return Err("It has keyframes: set a value at a time instead (setValueAtTime / setAt)".into());
                }
                self.change(host);
                let l = Arc::make_mut(&mut host.scene().layers[li]);
                let value = orientation::written(l, index, 0.0, num(2));
                if let Some(p) = l.at_mut(index) {
                    p.base = value;
                }
                Ok(V::Undef)
            }
            "keys" => {
                let (li, index) = self.property(host, &text(0), int(1))?;
                let l = &host.scene().layers[li];
                let start = l.start;
                let p = l.at(index).cloned().unwrap_or_default();
                // An Orientation's angles are told once around, whatever way its keys go on.
                let once = orientation::is_angle(l, index);
                Ok(V::List(
                    p.keys
                        .keys()
                        .iter()
                        .map(|k| {
                            map([
                                ("frame", V::Num(k.frame + start)),
                                ("value", V::Num(if once { orientation::wrapped(k.value) } else { k.value })),
                                ("ease", V::from(ease_text(k.ease))),
                                ("custom", V::Bool(k.custom)),
                                ("absolute", V::Bool(k.absolute)),
                                ("curve", V::List(k.curve.iter().map(|&c| V::Num(c)).collect())),
                                ("continuous", V::Bool(k.continuous)),
                                ("spatial", V::Bool(k.has_spatial)),
                                ("spatialIn", V::List(vec![V::Num(k.spatial_in[0]), V::Num(k.spatial_in[1])])),
                                ("spatialOut", V::List(vec![V::Num(k.spatial_out[0]), V::Num(k.spatial_out[1])])),
                                ("timing", V::Bool(k.timing)),
                                ("label", V::Int(i32::from(k.label))),
                            ])
                        })
                        .collect(),
                ))
            }
            "setKey" => {
                let (li, index) = self.property(host, &text(0), int(1))?;
                self.change(host);
                let l = Arc::make_mut(&mut host.scene().layers[li]);
                let t = num(2) - l.start;
                let value = orientation::written(l, index, t, num(3));
                if let Some(p) = l.at_mut(index) {
                    p.keys.edit(|list| keys::set(list, t, value));
                }
                Ok(V::Undef)
            }
            "removeKey" => {
                let (li, index) = self.property(host, &text(0), int(1))?;
                self.change(host);
                let l = Arc::make_mut(&mut host.scene().layers[li]);
                let at = num(2) - l.start;
                if let Some(p) = l.at_mut(index) {
                    p.keys.edit(|list| {
                        let mut i = 0;
                        while i < list.len() {
                            if (list.keys()[i].frame - at).abs() < 1e-3 {
                                list.erase(i, i + 1);
                            } else {
                                i += 1;
                            }
                        }
                    });
                }
                Ok(V::Undef)
            }
            "clearKeys" => {
                let (li, index) = self.property(host, &text(0), int(1))?;
                if host.scene().layers[li].at(index).is_none_or(|p| p.keys.is_empty()) {
                    return Ok(V::Undef);
                }
                self.change(host);
                let frame = host.scene().frame;
                let l = Arc::make_mut(&mut host.scene().layers[li]);
                let t = frame - l.start;
                // An Orientation lets go of its three at once: they are one turn.
                let all = if orientation::is_angle(l, index) { l.dimensions_with(index) } else { vec![index] };
                let held: Vec<(usize, f64)> = all.into_iter().map(|i| (i, l.keyed_at(i, t))).collect();
                for (i, value) in held {
                    if let Some(p) = l.at_mut(i).filter(|p| !p.keys.is_empty()) {
                        p.keys.edit(|list| list.clear());
                        p.base = value;
                    }
                }
                Ok(V::Undef)
            }
            "setKeyData" => {
                let (li, index) = self.property(host, &text(0), int(1))?;
                let frame = num(2);
                let data = arg(3);
                let found = {
                    let l = &host.scene().layers[li];
                    l.at(index).and_then(|p| p.keys.keys().iter().position(|k| (k.frame - (frame - l.start)).abs() < 1e-3))
                };
                let Some(k) = found else { return Err(format!("There is no key at frame {}", crate::value::number_text(frame))) };
                self.change(host);
                let l = Arc::make_mut(&mut host.scene().layers[li]);
                if let Some(p) = l.at_mut(index) {
                    p.keys.edit(|list| {
                        let key = &mut list.keys_mut()[k];
                        if let Some(v) = data.get("label") {
                            key.label = v.int().clamp(0, 16) as u8;
                        }
                        if let Some(e) = data.get("ease") {
                            let e = e.string();
                            key.ease = ease_named(&e);
                            key.custom = e == "custom";
                            if !key.custom {
                                key.has_norm_curve = false;
                            }
                        }
                        if let Some(c) = data.get("curve") {
                            for (n, v) in c.items().iter().take(4).enumerate() {
                                key.curve[n] = v.num();
                            }
                            key.custom = true;
                            key.ease = keys::Ease::CUSTOM;
                        }
                        if let Some(v) = data.get("absolute") {
                            key.absolute = v.flag();
                        }
                        if let Some(v) = data.get("continuous") {
                            key.continuous = v.flag();
                        }
                        if let Some(v) = data.get("spatial") {
                            key.has_spatial = v.flag();
                        }
                        let point = |v: &V| {
                            let l = v.items();
                            if l.len() >= 2 {
                                [l[0].num(), l[1].num()]
                            } else {
                                [0.0, 0.0]
                            }
                        };
                        if let Some(v) = data.get("spatialIn") {
                            key.spatial_in = point(v);
                            key.has_spatial = true;
                        }
                        if let Some(v) = data.get("spatialOut") {
                            key.spatial_out = point(v);
                            key.has_spatial = true;
                        }
                        if let Some(v) = data.get("timing") {
                            key.timing = v.flag();
                        }
                    });
                }
                Ok(V::Undef)
            }
            "setHandles" => {
                let (li, index) = self.property(host, &text(0), int(1))?;
                let start = host.scene().layers[li].start;
                let at = num(2) - start;
                let found = host.scene().layers[li].at(index).and_then(|p| {
                    let k = p.keys.keys();
                    (0..k.len().saturating_sub(1)).find(|&i| (k[i].frame - at).abs() < 1e-3)
                });
                let Some(i) = found else { return Err(format!("There is no move from a key at frame {}", crate::value::number_text(num(2)))) };
                self.change(host);
                let l = Arc::make_mut(&mut host.scene().layers[li]);
                if let Some(p) = l.at_mut(index) {
                    p.keys.edit(|list| {
                        let next = list.keys()[i + 1];
                        let out = wavy_core::keyframes::Point { x: num(3) - start, y: num(4) };
                        let inn = wavy_core::keyframes::Point { x: num(5) - start, y: num(6) };
                        keys::set_segment(&mut list.keys_mut()[i], next.frame, next.value, out, inn);
                    });
                }
                Ok(V::Undef)
            }
            "handles" => {
                let (li, index) = self.property(host, &text(0), int(1))?;
                let l = &host.scene().layers[li];
                let at = num(2) - l.start;
                let Some(p) = l.at(index) else { return Ok(V::List(Vec::new())) };
                let k = p.keys.keys();
                for i in 0..k.len().saturating_sub(1) {
                    if (k[i].frame - at).abs() < 1e-3 {
                        let c = keys::segment_points(&k[i], &k[i + 1]);
                        return Ok(V::List(vec![V::Num(c[1].x + l.start), V::Num(c[1].y), V::Num(c[2].x + l.start), V::Num(c[2].y)]));
                    }
                }
                Ok(V::List(Vec::new()))
            }
            "expression" => {
                let (li, index) = self.property(host, &text(0), int(1))?;
                let units = host.scene().layers[li].at(index).map(|p| p.expression.text().to_vec()).unwrap_or_default();
                Ok(V::Str(Wtf8::from_utf16(&units)))
            }
            "setExpression" => {
                let (li, index) = self.property(host, &text(0), int(1))?;
                self.change(host);
                let units = text(2).utf16();
                let l = Arc::make_mut(&mut host.scene().layers[li]);
                let mut error = Vec::new();
                if let Some(p) = l.at_mut(index) {
                    p.expression = project::Expression::read(&units);
                    error = p.expression.error().to_vec();
                }
                Ok(V::Str(Wtf8::from_utf16(&error)))
            }
            "expressionError" => {
                let (li, index) = self.property(host, &text(0), int(1))?;
                let l = &host.scene().layers[li];
                Ok(V::Str(l.at(index).map_or_else(Wtf8::new, |p| Wtf8::from_utf16(p.expression.error()))))
            }
            "expressionOn" => {
                let (li, index) = self.property(host, &text(0), int(1))?;
                Ok(V::Bool(host.scene().layers[li].at(index).is_some_and(|p| p.expression_on)))
            }
            "setExpressionOn" => {
                let (li, index) = self.property(host, &text(0), int(1))?;
                self.change(host);
                if let Some(p) = Arc::make_mut(&mut host.scene().layers[li]).at_mut(index) {
                    p.expression_on = flag(2);
                }
                Ok(V::Undef)
            }

            // --- Effects ----------------------------------------------------------------
            "effectNames" => Ok(V::from(host.effect_names())),
            "effects" => {
                let id = text(0);
                let s = host.scene();
                let Some(li) = index_of(s, &id) else { return Err(gone()) };
                let l = &s.layers[li];
                Ok(V::List(
                    wavy_render::effects::effect_order(l)
                        .into_iter()
                        .filter(|n| l.applied_effects.bool_or(n, false))
                        .map(|n| {
                            let enabled = !l.hidden_effects.bool_or(&n, false);
                            map([("name", V::from(n)), ("enabled", V::Bool(enabled))])
                        })
                        .collect(),
                ))
            }
            "applyEffect" => {
                let (id, effect) = (text(0), text(1));
                if index_of(host.scene(), &id).is_none() {
                    return Err(gone());
                }
                if !host.applies_effects() {
                    return Ok(V::Bool(false));
                }
                self.change(host);
                Ok(V::Bool(host.apply_effect(&id.to_str(), &effect.to_str()).unwrap_or(false)))
            }
            "effectKey" => Ok(V::from(host.effect_key(&text(0).to_str()).unwrap_or_default())),
            // What one more of an effect would be kept as on a layer, "" where a layer has
            // but one of it.
            "anotherEffect" => {
                let (id, effect) = (text(0), text(1).to_string());
                let li = index_of(host.scene(), &id).ok_or_else(gone)?;
                Ok(V::from(edit::another_effect_name(&host.scene().layers[li], &effect).unwrap_or_default()))
            }
            "duplicateEffect" => {
                let (id, effect) = (text(0), text(1).to_string());
                let li = index_of(host.scene(), &id).ok_or_else(gone)?;
                let l = &host.scene().layers[li];
                if !edit::effect_present(l, &effect) || edit::another_effect_name(l, &effect).is_none() {
                    return Ok(V::from(""));
                }
                self.change(host);
                let l = Arc::make_mut(&mut host.scene().layers[li]);
                let order = wavy_render::effects::effect_order(l);
                Ok(V::from(edit::duplicate_effect(l, &effect, &order).unwrap_or_default()))
            }
            "removeEffect" => {
                let (id, effect) = (text(0), text(1).to_string());
                let li = index_of(host.scene(), &id).ok_or_else(gone)?;
                if !host.scene().layers[li].applied_effects.contains(&effect) {
                    return Ok(V::Undef);
                }
                self.change(host);
                let l = Arc::make_mut(&mut host.scene().layers[li]);
                wavy_core::edit::remove_effect(l, &effect);
                Ok(V::Undef)
            }
            "setEffectEnabled" => {
                let (id, effect) = (text(0), text(1).to_string());
                let li = index_of(host.scene(), &id).ok_or_else(gone)?;
                self.change(host);
                let l = Arc::make_mut(&mut host.scene().layers[li]);
                if flag(2) {
                    l.hidden_effects.remove(&effect);
                } else {
                    l.hidden_effects.insert(&effect, Json::Bool(true));
                }
                Ok(V::Undef)
            }
            "effectSettings" => {
                let (id, effect) = (text(0), text(1).to_string());
                let li = index_of(host.scene(), &id).ok_or_else(gone)?;
                let l = &host.scene().layers[li];
                let mut settings = l.surface_effects.get(&effect).and_then(Json::as_object).cloned().unwrap_or_default();
                // How strong a blur, glow or shadow is is the layer's own number.
                if edit::effect_present(l, &effect) {
                    for s in project::settings::of(&effect).iter().filter(|s| project::settings::is_strength(&effect, s.id)) {
                        if let Some(v) = project::settings::kept(l, &effect, s.id) {
                            settings.insert(s.id, v);
                        }
                    }
                }
                Ok(V::from_object(&settings))
            }
            "setEffectSetting" => {
                let (id, effect, setting) = (text(0), text(1).to_string(), text(2).to_string());
                let li = index_of(host.scene(), &id).ok_or_else(gone)?;
                self.change(host);
                let l = Arc::make_mut(&mut host.scene().layers[li]);
                if project::settings::is_strength(&effect, &setting) {
                    project::settings::keep(l, &effect, &setting, arg(3).to_json());
                    return Ok(V::Undef);
                }
                let mut settings = l.surface_effects.get(&effect).and_then(Json::as_object).cloned().unwrap_or_default();
                settings.insert(&setting, arg(3).to_json());
                // A layer chosen by its place is no longer the one Effect Setting chose by id.
                if !setting.ends_with("/layer") {
                    settings.remove(&format!("{setting}/layer"));
                }
                l.surface_effects.insert(&effect, Json::Object(settings));
                Ok(V::Undef)
            }

            // --- Markers ------------------------------------------------------------------
            "markers" => Ok(V::List(
                host.scene()
                    .markers
                    .iter()
                    .map(|m| {
                        map([
                            ("frame", V::Num(m.frame)),
                            ("label", V::from(&m.label)),
                            ("beat", V::Bool(m.beat)),
                            ("number", V::Int(m.number)),
                            ("duration", V::Num(m.duration)),
                            ("color", V::Int(m.color)),
                        ])
                    })
                    .collect(),
            )),
            // How long a marker lasts, in frames (below 0: as it was), and its
            // label colour, 0 to 16 (below 0: as it was).
            "setMarkerSpan" => {
                let (i, duration, color) = (int(0), num(1), int(2));
                if i < 0 || i as usize >= host.scene().markers.len() {
                    return Ok(V::Undef);
                }
                self.change(host);
                let s = host.scene();
                let frames = f64::from(s.frames);
                let m = &mut s.markers[i as usize];
                if duration.is_finite() && duration >= 0.0 {
                    m.duration = duration.min((frames - m.frame).max(0.0));
                }
                if color >= 0 {
                    m.color = color.min(16);
                }
                Ok(V::Undef)
            }
            // A layer's own markers, by frames of the Main; each kept counted
            // from where the layer's source begins, so it moves with it.
            "layerMarkers" => {
                let s = host.scene();
                let Some(li) = index_of(s, &text(0)) else { return Ok(V::List(Vec::new())) };
                let l = &s.layers[li];
                let start = project::layer_source_start(l, s.fps);
                Ok(V::List(
                    project::layer_markers(l)
                        .iter()
                        .map(|m| {
                            map([
                                ("frame", V::Num(start + m.frame)),
                                ("label", V::from(&m.label)),
                                ("beat", V::Bool(m.beat)),
                                ("duration", V::Num(m.duration)),
                                ("color", V::Int(m.color)),
                            ])
                        })
                        .collect(),
                ))
            }
            "addLayerMarker" => {
                let (id, frame, label, beat) = (text(0), num(1), text(2), flag(3));
                if !frame.is_finite() || index_of(host.scene(), &id).is_none() {
                    return Ok(V::Undef);
                }
                self.change_layer_markers(host, &id, |markers, start| {
                    markers.push(project::Marker { frame: frame - start, label: label.left16(200), beat, ..Default::default() });
                    project::sort_markers(markers);
                })
            }
            "removeLayerMarker" | "setLayerMarker" | "setLayerMarkerSpan" => {
                let (id, i) = (text(0), int(1));
                let count = index_of(host.scene(), &id).map_or(0, |li| project::layer_markers(&host.scene().layers[li]).len());
                if i < 0 || i as usize >= count {
                    return Ok(V::Undef);
                }
                let i = i as usize;
                match name {
                    "removeLayerMarker" => self.change_layer_markers(host, &id, |markers, _| {
                        markers.remove(i);
                    }),
                    "setLayerMarker" => {
                        let (frame, label) = (num(2), text(3));
                        if !frame.is_finite() {
                            return Ok(V::Undef);
                        }
                        self.change_layer_markers(host, &id, |markers, start| {
                            markers[i].frame = frame - start;
                            markers[i].label = label.left16(200);
                            project::sort_markers(markers);
                        })
                    }
                    _ => {
                        let (duration, color) = (num(2), int(3));
                        self.change_layer_markers(host, &id, |markers, _| {
                            if duration.is_finite() && duration >= 0.0 {
                                markers[i].duration = duration.min(1e7);
                            }
                            if color >= 0 {
                                markers[i].color = color.min(16);
                            }
                        })
                    }
                }
            }
            "addMarker" => {
                self.change(host);
                let s = host.scene();
                s.markers.push(project::Marker { frame: num(0), label: text(1), beat: flag(2), ..Default::default() });
                project::sort_markers(&mut s.markers);
                Ok(V::Undef)
            }
            "removeMarker" => {
                let i = int(0);
                if i < 0 || i as usize >= host.scene().markers.len() {
                    return Ok(V::Undef);
                }
                self.change(host);
                host.scene().markers.remove(i as usize);
                Ok(V::Undef)
            }
            "setMarker" => {
                let i = int(0);
                if i < 0 || i as usize >= host.scene().markers.len() {
                    return Ok(V::Undef);
                }
                self.change(host);
                let s = host.scene();
                s.markers[i as usize].frame = num(1);
                s.markers[i as usize].label = text(2);
                project::sort_markers(&mut s.markers);
                Ok(V::Undef)
            }

            // --- Rendering, the project file, history -----------------------------------------
            "renderFrame" => {
                let (composition, frame, path, width, transparent) = (text(0), num(1), text(2), int(3), flag(4));
                let target = native_path(&path.to_str());
                let Some(image) = self.render_image(host, &composition, frame, width, transparent) else { return Ok(V::from("")) };
                Ok(V::from(if save_image(&image, &target, -1) { target } else { String::new() }))
            }
            "saveProject" => Ok(V::Bool(host.save_project(&native_path(&text(0).to_str())))),
            "importFiles" => {
                let natives: Vec<String> = arg(0).texts().iter().map(|p| native_path(&p.to_str())).collect();
                host.import_files(&natives);
                Ok(V::Undef)
            }
            // Any picture of a numbered run brings the whole run as one
            // footage, at `fps` a second.
            "importSequence" => {
                let path = native_path(&text(0).to_str());
                let fps = num(1);
                let Some((run, _)) = wavy_media::sequence::image_sequence_of(&path) else { return Ok(V::Bool(false)) };
                host.import_files(&[if fps > 0.0 { format!("{run}|{fps}") } else { run }]);
                Ok(V::Bool(true))
            }
            "undo" => {
                host.undo();
                Ok(V::Undef)
            }
            "redo" => {
                host.redo();
                Ok(V::Undef)
            }

            // --- Files ---------------------------------------------------------------------
            "fsNative" => Ok(V::from(native_path(&text(0).to_str()))),
            "fsExists" => Ok(V::Bool(std::path::Path::new(&native_path(&text(0).to_str())).exists())),
            "fsIsFolder" => Ok(V::Bool(std::path::Path::new(&native_path(&text(0).to_str())).is_dir())),
            "fsRead" => {
                let path = native_path(&text(0).to_str());
                match std::fs::read(&path) {
                    Ok(bytes) => Ok(V::from(decode_text(&bytes, &text(1).to_str()))),
                    Err(_) => Ok(V::Undef),
                }
            }
            "fsWrite" => {
                let target = native_path(&text(0).to_str());
                if let Some(parent) = std::path::Path::new(&target).parent() {
                    let _ = std::fs::create_dir_all(parent);
                }
                let bytes = encode_text(&text(1).to_str(), &text(3).to_str());
                let written = if flag(2) {
                    use std::io::Write;
                    std::fs::OpenOptions::new().append(true).create(true).open(&target).and_then(|mut f| f.write_all(&bytes)).is_ok()
                } else {
                    std::fs::write(&target, &bytes).is_ok()
                };
                Ok(V::Bool(written))
            }
            "fsList" => {
                let folder = native_path(&text(0).to_str());
                let mask = text(1).to_string();
                let filters: Vec<&str> = mask.split([';', ',']).map(str::trim).filter(|f| !f.is_empty()).collect();
                let mut names: Vec<String> = std::fs::read_dir(&folder)
                    .map(|entries| entries.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect())
                    .unwrap_or_default();
                names.retain(|n| filters.is_empty() || filters.iter().any(|f| wildcard(f, n)));
                names.sort();
                let base = paths::absolute(&folder);
                Ok(V::List(names.into_iter().map(|n| V::from(format!("{base}/{n}"))).collect()))
            }
            "fsMakeFolder" => Ok(V::Bool(std::fs::create_dir_all(native_path(&text(0).to_str())).is_ok())),
            "fsRemove" => {
                let p = native_path(&text(0).to_str());
                Ok(V::Bool(if std::path::Path::new(&p).is_dir() { std::fs::remove_dir(&p).is_ok() } else { std::fs::remove_file(&p).is_ok() }))
            }
            "fsCopy" => {
                let target = native_path(&text(1).to_str());
                if std::path::Path::new(&target).exists() {
                    let _ = std::fs::remove_file(&target);
                }
                Ok(V::Bool(std::fs::copy(native_path(&text(0).to_str()), &target).is_ok()))
            }
            "fsRename" => {
                let (from, to) = (native_path(&text(0).to_str()), native_path(&text(1).to_str()));
                if std::path::Path::new(&to).exists() || !std::path::Path::new(&from).exists() {
                    return Ok(V::Bool(false));
                }
                Ok(V::Bool(std::fs::rename(&from, &to).is_ok()))
            }
            "fsStat" => Ok(file_info(&native_path(&text(0).to_str()))),
            "fsSpecial" => Ok(V::from(match text(0).to_string().as_str() {
                "documents" => paths::documents(),
                "desktop" => paths::desktop(),
                "temp" => paths::clean_path(&std::env::temp_dir().to_string_lossy()),
                "userData" => paths::clean_path(&places::user_data().to_string_lossy()),
                "appData" => paths::clean_path(&places::kept().to_string_lossy()),
                "home" => paths::home(),
                "program" => paths::program_folder(),
                "current" => paths::clean_path(&std::env::current_dir().unwrap_or_default().to_string_lossy()),
                "scripts" => paths::script_folders().get(1).cloned().unwrap_or_default(),
                _ => String::new(),
            })),
            "fsOpen" => {
                let given = text(0).to_string();
                let target = if given.contains("://") { given } else { native_path(&given) };
                Ok(V::Bool(open_with_shell(&target)))
            }

            // --- Settings, programs, time ------------------------------------------------------
            "settingGet" => Ok(crate::settings::get(&text(0).to_str(), &text(1).to_str())),
            "settingSet" => {
                crate::settings::set(&text(0).to_str(), &text(1).to_str(), arg(2));
                Ok(V::Undef)
            }
            "settingHave" => Ok(V::Bool(crate::settings::have(&text(0).to_str(), &text(1).to_str()))),
            "env" => Ok(V::from(std::env::var(text(0).to_string()).unwrap_or_default())),
            "log" => {
                let line = text(0).to_string();
                host.log(&line);
                self.output.push(line);
                Ok(V::Undef)
            }
            "os" => Ok(V::from(crate::settings::os_name())),
            "windows" => Ok(V::Bool(cfg!(windows))),
            "timer" => {
                let id = self.next_timer;
                self.next_timer += 1;
                let every = Duration::from_millis(int(0).max(0) as u64);
                self.timers.insert(id, Timer { every, repeat: flag(1), due: Instant::now() + every });
                Ok(V::Int(id))
            }
            "cancelTimer" => {
                self.timers.remove(&int(0));
                Ok(V::Undef)
            }

            // --- The editor (wavy.app, wavy.on) ---------------------------------------------
            "listen" => {
                let event = text(0).to_string();
                if !flag(1) {
                    self.listening.remove(&event);
                    return Ok(V::Undef);
                }
                if self.listening.insert(event) {
                    self.seen_frame = host.scene().frame;
                    if let Some(s) = host.selected_layers() {
                        self.seen_selection = s;
                    }
                    if let Some(p) = host.playing() {
                        self.seen_playing = p;
                    }
                    if let Some(r) = host.revision() {
                        self.seen_revision = r;
                    }
                }
                Ok(V::Undef)
            }
            "commands" => Ok(V::from(host.commands())),
            "runCommand" => {
                let path = text(0).to_string();
                match host.command_state(&path) {
                    None => Ok(V::Bool(false)),
                    Some(false) => Err(format!("\"{path}\" cannot be done now (it is greyed out)")),
                    Some(true) => {
                        self.change(host);
                        host.run_command(&path);
                        Ok(V::Bool(true))
                    }
                }
            }
            "addCommand" => {
                if !host.has_menus() {
                    return Ok(V::Int(0));
                }
                let mut parts: Vec<String> = text(0).to_string().split('/').map(|p| p.trim().to_string()).filter(|p| !p.is_empty()).collect();
                if parts.is_empty() {
                    return Err("A command needs a name".into());
                }
                if parts.len() == 1 {
                    parts.insert(0, "Scripts".into());
                }
                let id = self.next_command;
                match host.add_command(id, &parts, &text(1).to_str()) {
                    None => Ok(V::Int(0)),
                    Some(Err(why)) => Err(why),
                    Some(Ok(())) => {
                        self.next_command += 1;
                        self.commands.insert(id);
                        Ok(V::Int(id))
                    }
                }
            }
            "removeCommand" => {
                if self.commands.remove(&int(0)) {
                    host.remove_command(int(0));
                }
                Ok(V::Undef)
            }
            "playing" => Ok(V::Bool(host.playing().unwrap_or(false))),
            "setPlaying" => {
                host.set_playing(flag(0));
                Ok(V::Undef)
            }
            "newStep" => {
                self.stepped = false;
                Ok(V::Undef)
            }
            "status" => {
                host.status(&text(0).to_str(), int(1));
                Ok(V::Undef)
            }

            // --- What Wavy-Flo does to layers ------------------------------------------------
            "effectInfo" => Ok(V::List(host.effect_info())),
            "pulse" => {
                let id = text(0);
                let o = arg(1);
                let li = index_of(host.scene(), &id).ok_or_else(gone)?;
                self.change(host);
                let d = edit::PulseSettings::default();
                let settings = edit::PulseSettings {
                    move_kind: o.int_or("move", d.move_kind).clamp(0, 3),
                    strength: o.num_or("strength", d.strength),
                    settle: o.int_or("settle", d.settle).max(1),
                    every: o.int_or("every", d.every).max(1),
                    hand_markers: o.flag_or("handMarkers", d.hand_markers),
                };
                let s = host.scene();
                let markers = s.markers.clone();
                Ok(V::Int(edit::pulse_on_markers(Arc::make_mut(&mut s.layers[li]), &markers, &settings)))
            }
            "lineUp" => {
                let ids = arg(0).texts();
                let o = arg(1);
                let order: Vec<usize> = ids.iter().filter_map(|id| index_of(host.scene(), id)).collect();
                if order.is_empty() {
                    return Ok(V::Int(0));
                }
                self.change(host);
                let d = edit::LineUpSettings::default();
                let settings = edit::LineUpSettings {
                    from: o.num_or("from", d.from),
                    step: o.num_or("step", d.step),
                    on_markers: o.flag_or("onMarkers", d.on_markers),
                    every: o.int_or("every", d.every).max(1),
                    fill: o.flag_or("fill", d.fill),
                };
                let s = host.scene();
                let markers = s.markers.clone();
                Ok(V::Int(edit::line_up_in_time(&mut s.layers, &order, &markers, &settings)))
            }
            "reverseKeys" => {
                let id = text(0);
                let (prop, first) = (int(1), int(2));
                let mut last = int(3);
                let li = index_of(host.scene(), &id).ok_or_else(gone)?;
                let l = &host.scene().layers[li];
                if prop < 0 || prop as usize >= property_count(l) {
                    return Ok(V::Bool(false));
                }
                let count = l.at(prop as usize).map_or(0, |p| p.keys.len()) as i32;
                if last < 0 {
                    last = count - 1;
                }
                if first < 0 || last <= first || last >= count {
                    return Ok(V::Bool(false));
                }
                self.change(host);
                let l = Arc::make_mut(&mut host.scene().layers[li]);
                Ok(V::Bool(l.at_mut(prop as usize).is_some_and(|p| p.keys.edit(|list| keys::reverse(list, first, last)))))
            }
            "transforms" => {
                let id = text(0);
                let s = host.scene();
                Ok(V::List(index_of(s, &id).map_or(Vec::new(), |li| {
                    s.layers[li].additional_transforms.iter().map(|t| map([("id", V::from(&t.id)), ("name", V::from(&t.name))])).collect()
                })))
            }
            "addTransform" => {
                let id = text(0);
                let li = index_of(host.scene(), &id).ok_or_else(gone)?;
                self.change(host);
                Ok(V::from(edit::add_additional_transform(Arc::make_mut(&mut host.scene().layers[li]), &text(1).to_str())))
            }
            "removeTransform" => {
                let (id, which) = (text(0), text(1));
                let li = index_of(host.scene(), &id).ok_or_else(gone)?;
                if !host.scene().layers[li].additional_transforms.iter().any(|t| t.id == which) {
                    return Ok(V::Undef);
                }
                self.change(host);
                edit::remove_additional_transform(Arc::make_mut(&mut host.scene().layers[li]), &which);
                Ok(V::Undef)
            }

            // --- Pictures (wavy.image) ----------------------------------------------------
            "imageRender" => {
                let image = self.render_image(host, &text(0), num(1), int(2), flag(3));
                Ok(V::Int(image.map_or(0, |i| self.keep_image(i))))
            }
            "imageLoad" => {
                let path = native_path(&text(0).to_str());
                match wavy_media::images::read_image_file(&path) {
                    Ok(read) => Ok(V::Int(self.keep_image(image_of_read(read)))),
                    Err(_) => Err(format!("Cannot read the picture {}", text(0))),
                }
            }
            "imageNew" => {
                let (w, h) = (int(0), int(1));
                if w < 1 || h < 1 || i64::from(w) * i64::from(h) > 400_000_000 {
                    return Err("A picture is from 1x1 to 20000x20000".into());
                }
                let c = if arg(2).is_undef() { Color::INVALID } else { color_from(arg(2)) };
                let px = if c.valid { [eight(c.red), eight(c.green), eight(c.blue), eight(c.alpha)] } else { [0, 0, 0, 0] };
                let rgba = px.iter().copied().cycle().take(w as usize * h as usize * 4).collect();
                Ok(V::Int(self.keep_image(Image { width: w as u32, height: h as u32, rgba })))
            }
            "imageInfo" => {
                let im = self.image(int(0))?;
                Ok(map([("width", V::Int(im.width as i32)), ("height", V::Int(im.height as i32))]))
            }
            "imagePixels" => {
                let im = self.image(int(0))?;
                let r = clip(int(1), int(2), int(3), int(4), im);
                let mut out = Vec::with_capacity((r.2 * r.3 * 4) as usize);
                for row in r.1..r.1 + r.3 {
                    let start = (row as usize * im.width as usize + r.0 as usize) * 4;
                    out.extend(im.rgba[start..start + r.2 as usize * 4].iter().map(|&b| V::Int(i32::from(b))));
                }
                Ok(V::List(out))
            }
            "imageSetPixels" => {
                let id = int(0);
                let (x, y, w, h) = (int(1), int(2), int(3), int(4));
                let values = arg(5).items().to_vec();
                let im = self.images.get_mut(&id).ok_or("That picture is gone (it was freed)")?;
                let (iw, ih) = (im.width as i32, im.height as i32);
                let mut i = 0usize;
                for row in y..y.saturating_add(h) {
                    for col in x..x.saturating_add(w) {
                        for c in 0..4 {
                            if (0..iw).contains(&col) && (0..ih).contains(&row) && i < values.len() {
                                im.rgba[(row as usize * iw as usize + col as usize) * 4 + c] = values[i].int().clamp(0, 255) as u8;
                            }
                            i += 1;
                        }
                    }
                }
                Ok(V::Undef)
            }
            "imageAverage" => {
                let im = self.image(int(0))?;
                let r = clip(int(1), int(2), int(3), int(4), im);
                if r.2 <= 0 || r.3 <= 0 {
                    return Ok(V::List(vec![V::Int(0), V::Int(0), V::Int(0), V::Int(0)]));
                }
                let mut sum = [0f64; 4];
                for row in r.1..r.1 + r.3 {
                    for col in r.0..r.0 + r.2 {
                        let at = (row as usize * im.width as usize + col as usize) * 4;
                        for c in 0..4 {
                            sum[c] += f64::from(im.rgba[at + c]);
                        }
                    }
                }
                let n = f64::from(r.2) * f64::from(r.3);
                Ok(V::List(sum.iter().map(|s| V::Num(s / n)).collect()))
            }
            "imageScaled" => {
                let (w, h) = (int(1), int(2));
                let im = self.image(int(0))?;
                if w < 1 || h < 1 {
                    return Ok(V::Int(0));
                }
                let buffer = image::RgbaImage::from_raw(im.width, im.height, im.rgba.clone()).ok_or("The picture cannot be read")?;
                let filter = if flag(3) { image::imageops::FilterType::Triangle } else { image::imageops::FilterType::Nearest };
                let scaled = image::imageops::resize(&buffer, w as u32, h as u32, filter);
                Ok(V::Int(self.keep_image(Image { width: w as u32, height: h as u32, rgba: scaled.into_raw() })))
            }
            "imageCopy" => {
                let (x, y, w, h) = (int(1), int(2), int(3), int(4));
                let im = self.image(int(0))?.clone();
                if w < 1 || h < 1 {
                    return Ok(V::Int(0));
                }
                let mut rgba = vec![0u8; w as usize * h as usize * 4];
                for row in 0..h {
                    for col in 0..w {
                        let (sx, sy) = (x + col, y + row);
                        if sx >= 0 && sy >= 0 && sx < im.width as i32 && sy < im.height as i32 {
                            let from = (sy as usize * im.width as usize + sx as usize) * 4;
                            let to = (row as usize * w as usize + col as usize) * 4;
                            rgba[to..to + 4].copy_from_slice(&im.rgba[from..from + 4]);
                        }
                    }
                }
                Ok(V::Int(self.keep_image(Image { width: w as u32, height: h as u32, rgba })))
            }
            "imageSave" => {
                let target = native_path(&text(1).to_str());
                let im = self.image(int(0))?;
                Ok(V::from(if save_image(im, &target, int(2)) { target } else { String::new() }))
            }
            "imageFree" => {
                self.images.remove(&int(0));
                Ok(V::Undef)
            }

            // --- Movies, the Render Queue ----------------------------------------------------
            "__renderStart" => {
                self.refresh_if_touched(host);
                let (composition, output, o) = (text(0), text(1), arg(2));
                let settings = render_settings(o)?;
                let name = if composition.is_empty() {
                    host.main_name().unwrap_or_else(|| "Main 01".into())
                } else {
                    index_of(host.scene(), &composition).map_or_else(|| "Main".into(), |i| host.scene().layers[i].name.to_string())
                };
                let target = render_target(&native_path(&output.to_str()), &name, edit::json_int(settings.get("format"), 0));
                if let Some(parent) = std::path::Path::new(&target).parent() {
                    let _ = std::fs::create_dir_all(parent);
                }
                let scene = edit::composition_scene(host.scene(), &composition);
                let work = host.render_video(scene, &settings, std::path::Path::new(&target))?;
                work.gated.store(flag(3), std::sync::atomic::Ordering::Release);
                let id = self.next_job;
                self.next_job += 1;
                self.jobs.insert(id, Job::Render { work, target, name });
                Ok(V::Int(id))
            }
            "__renderFinish" => {
                let Some(Job::Render { work, target, .. }) = self.jobs.remove(&int(0)) else { return Ok(V::Undef) };
                let outcome = work.outcome.lock().unwrap_or_else(|e| e.into_inner()).clone().unwrap_or_else(|| Err("Canceled".into()));
                let why = outcome.err().unwrap_or_default();
                host.status(&if why.is_empty() { format!("Rendered {target}") } else { format!("Render: {why}") }, 8000);
                Ok(map([("ok", V::Bool(why.is_empty())), ("file", V::from(target)), ("error", V::from(why))]))
            }
            "__jobPoll" => {
                let id = int(0);
                match self.jobs.get(&id) {
                    Some(Job::Render { work, name, .. }) => {
                        let (done, total) = work.progress();
                        let finished = work.finished.load(std::sync::atomic::Ordering::Acquire);
                        let name = name.clone();
                        host.status(&format!("Rendering {name}: {done} of {total}"), 0);
                        Ok(V::List(vec![V::Int(done), V::Int(total), V::Bool(finished)]))
                    }
                    Some(Job::Track { run, total, .. }) => {
                        let done = run.found.lock().unwrap_or_else(|e| e.into_inner()).samples.len() as i32;
                        Ok(V::List(vec![V::Int(done), V::Int(*total), V::Bool(run.done.load(std::sync::atomic::Ordering::Acquire))]))
                    }
                    None => Ok(V::List(vec![V::Int(0), V::Int(0), V::Bool(true)])),
                }
            }
            "__jobHeard" => {
                if let Some(Job::Render { work, .. }) = self.jobs.get(&int(0)) {
                    work.heard.store(int(1), std::sync::atomic::Ordering::Release);
                }
                Ok(V::Undef)
            }
            "__jobCancel" => {
                match self.jobs.get(&int(0)) {
                    Some(Job::Render { work, .. }) => work.cancel.store(true, std::sync::atomic::Ordering::Relaxed),
                    Some(Job::Track { run, .. }) => run.cancel.store(true, std::sync::atomic::Ordering::Relaxed),
                    None => {}
                }
                Ok(V::Undef)
            }
            "renderQueueItems" => Ok(V::List(host.render_queue_items())),
            "renderQueueAdd" => {
                let (composition, output, o) = (text(0), text(1), arg(2));
                let settings = render_settings(o)?;
                let mut item = settings.clone();
                let id = project::new_id();
                let name = match o.get("name") {
                    Some(n) => n.text(),
                    None if composition.is_empty() => Wtf8::from(host.main_name().unwrap_or_else(|| "Main 01".into())),
                    None => index_of(host.scene(), &composition).map_or_else(|| Wtf8::from("Main"), |i| host.scene().layers[i].name.clone()),
                };
                item.insert("id", Json::String(id.clone()));
                item.insert("composition", Json::String(composition));
                item.insert("name", Json::String(name));
                item.insert("output", Json::String(Wtf8::from(native_path(&output.to_str()))));
                item.insert("enabled", Json::Bool(o.flag_or("enabled", true)));
                item.insert("done", Json::Bool(false));
                if !host.render_queue_add(&item) {
                    return Err("The Render Queue cannot take a render now (it is rendering, or there is none)".into());
                }
                Ok(V::from(id))
            }
            "renderQueueRemove" => Ok(V::Bool(host.render_queue_remove(&text(0).to_str()))),
            "renderQueueRun" => {
                host.render_queue_run(flag(0));
                Ok(V::Undef)
            }
            "renderQueueBusy" => Ok(V::Bool(host.render_queue_busy())),

            // --- Text Animations ---------------------------------------------------------------
            "textAnimators" => {
                let id = text(0);
                let li = index_of(host.scene(), &id).ok_or_else(gone)?;
                let l = &host.scene().layers[li];
                if !l.applied_effects.bool_or("Text-Animation", false) {
                    return Ok(V::List(Vec::new()));
                }
                let edited = edit::text_animator_uid(&l.character_animation);
                Ok(V::List(
                    edit::text_animator_list(l, true)
                        .into_iter()
                        .map(|(uid, settings)| {
                            let own = edit::text_animator_own_settings(&settings);
                            map([
                                ("uid", V::from(&uid)),
                                ("name", V::from(own.text("name"))),
                                ("off", V::Bool(own.bool_or("off", false))),
                                ("edited", V::Bool(uid == edited)),
                                ("settings", V::from_object(&own)),
                                ("summary", V::from(edit::text_animator_summary(&own))),
                            ])
                        })
                        .collect(),
                ))
            }
            "addTextAnimator" => {
                let id = text(0);
                let li = index_of(host.scene(), &id).ok_or_else(gone)?;
                if host.scene().layers[li].kind != "text" {
                    return Err("Text Animation is for text layers".into());
                }
                self.change(host);
                let l = Arc::make_mut(&mut host.scene().layers[li]);
                let uid = if !l.applied_effects.bool_or("Text-Animation", false) {
                    l.applied_effects.insert("Text-Animation", Json::Bool(true));
                    l.hidden_effects.remove("Text-Animation");
                    let mut fresh = Object::new();
                    fresh.insert("enabled", Json::Bool(true));
                    if let Some(uid) = l.character_animation.get("uid") {
                        fresh.insert("uid", uid.clone());
                    }
                    l.character_animation = fresh;
                    l.p[slot::STRENGTH_IN] = Property::with_base(100.0);
                    l.p[slot::STRENGTH_OUT] = Property::default();
                    edit::text_animator_uid(&l.character_animation)
                } else {
                    l.character_animation.insert("enabled", Json::Bool(true));
                    edit::add_text_animator(l)
                };
                for (k, v) in arg(1).pairs() {
                    edit::set_text_animator_setting(l, &uid, &k.to_str(), Some(v.to_json()));
                }
                Ok(V::from(uid))
            }
            "setTextAnimatorSetting" => {
                let (id, uid, key) = (text(0), text(1), text(2).to_string());
                let li = self.with_animator(host, &id, &uid)?;
                self.change(host);
                let l = Arc::make_mut(&mut host.scene().layers[li]);
                if key == "off" {
                    edit::set_text_animator_off(l, &uid, arg(3).flag());
                } else {
                    edit::set_text_animator_setting(l, &uid, &key, Some(arg(3).to_json()));
                }
                Ok(V::Undef)
            }
            "textAnimatorCurve" => {
                let (id, uid, which) = (text(0), text(1), text(2).to_string());
                let li = self.with_animator(host, &id, &uid)?;
                let l = &host.scene().layers[li];
                if uid == edit::text_animator_uid(&l.character_animation) {
                    if which == "In" {
                        return Ok(V::Int(6));
                    }
                    if which == "Out" {
                        return Ok(V::Int(7));
                    }
                }
                let curve = project::text_animation_curve(&uid, &which);
                if let Some(at) = l.find_extra(&curve) {
                    return Ok(V::Int(at as i32));
                }
                if !edit::TEXT_RANGE_CURVES.contains(&which.as_str()) {
                    return Ok(V::Int(-1));
                }
                self.change(host);
                let l = Arc::make_mut(&mut host.scene().layers[li]);
                let mut initial = if which == "Range End" { 100.0 } else { 0.0 };
                for (u, settings) in edit::text_animator_list(l, true) {
                    if u == uid {
                        let key = match which.as_str() {
                            "Range Start" => "rangeStart",
                            "Range End" => "rangeEnd",
                            _ => "rangeOffset",
                        };
                        initial = settings.double_or(key, initial);
                    }
                }
                Ok(V::Int(l.add_extra(&curve, initial) as i32))
            }
            "editTextAnimator" => {
                let (id, uid) = (text(0), text(1));
                let li = self.with_animator(host, &id, &uid)?;
                if uid == edit::text_animator_uid(&host.scene().layers[li].character_animation) {
                    return Ok(V::Bool(true));
                }
                self.change(host);
                edit::select_text_animator(Arc::make_mut(&mut host.scene().layers[li]), &uid);
                Ok(V::Bool(true))
            }
            "moveTextAnimator" => {
                let (id, uid, to) = (text(0), text(1), int(2));
                let li = self.with_animator(host, &id, &uid)?;
                let mut order = edit::text_animator_order(&host.scene().layers[li].character_animation);
                order.retain(|u| *u != uid);
                order.insert(to.clamp(0, order.len() as i32) as usize, uid);
                self.change(host);
                edit::set_text_animator_order(Arc::make_mut(&mut host.scene().layers[li]), &order);
                Ok(V::Bool(true))
            }
            "duplicateTextAnimator" => {
                let (id, uid) = (text(0), text(1));
                let li = self.with_animator(host, &id, &uid)?;
                self.change(host);
                let l = Arc::make_mut(&mut host.scene().layers[li]);
                edit::select_text_animator(l, &uid);
                Ok(V::from(edit::duplicate_text_animator(l)))
            }
            "removeTextAnimator" => {
                let (id, uid) = (text(0), text(1));
                let li = self.with_animator(host, &id, &uid)?;
                self.change(host);
                let l = Arc::make_mut(&mut host.scene().layers[li]);
                let last = edit::text_animator_order(&l.character_animation).len() <= 1;
                edit::select_text_animator(l, &uid);
                edit::remove_text_animator(l);
                if last {
                    l.applied_effects.remove("Text-Animation");
                    l.character_animation = Object::new();
                }
                Ok(V::Undef)
            }
            "textPresets" => Ok(V::List(host.text_presets())),

            // --- Expression Controls ----------------------------------------------------------
            "controls" => {
                let id = text(0);
                let li = index_of(host.scene(), &id).ok_or_else(gone)?;
                let l = &host.scene().layers[li];
                Ok(V::List(
                    edit::expression_controls(l)
                        .into_iter()
                        .map(|c| {
                            let kind = c.kind.to_string();
                            let curves = edit::expression_control_parts(&kind)
                                .iter()
                                .map(|part| V::Int(l.find_extra(&edit::expression_control_curve(&c.uid, part)).map_or(-1, |i| i as i32)))
                                .collect();
                            map([
                                ("uid", V::from(&c.uid)),
                                ("name", V::from(&c.name)),
                                ("kind", V::from(kind.as_str())),
                                ("label", V::from(edit::expression_control_label(&kind))),
                                ("valueName", V::from(edit::expression_control_value_name(&kind))),
                                ("layer", V::from(&c.layer)),
                                ("curves", V::List(curves)),
                            ])
                        })
                        .collect(),
                ))
            }
            "addControl" => {
                let (id, kind, name) = (text(0), text(1).to_string(), text(2).to_string());
                let li = index_of(host.scene(), &id).ok_or_else(gone)?;
                if !edit::EXPRESSION_CONTROL_KINDS.contains(&kind.as_str()) {
                    return Err(format!("A control is one of {}", edit::EXPRESSION_CONTROL_KINDS.join(", ")));
                }
                self.change(host);
                Ok(V::from(edit::add_expression_control(Arc::make_mut(&mut host.scene().layers[li]), &kind, &name)))
            }
            "renameControl" | "removeControl" | "setControlLayer" => {
                let (id, uid) = (text(0), text(1));
                let li = index_of(host.scene(), &id).ok_or_else(gone)?;
                self.change(host);
                let l = Arc::make_mut(&mut host.scene().layers[li]);
                Ok(V::Bool(match name {
                    "renameControl" => edit::rename_expression_control(l, &uid, &text(2).to_str()),
                    "removeControl" => edit::remove_expression_control(l, &uid),
                    _ => edit::set_expression_control_layer(l, &uid, &text(2)),
                }))
            }

            // --- Motion tracking --------------------------------------------------------------
            "tracks" => {
                let id = text(0);
                let li = index_of(host.scene(), &id).ok_or_else(gone)?;
                let l = &host.scene().layers[li];
                Ok(V::List(
                    edit::layer_tracks(l)
                        .into_iter()
                        .map(|p| {
                            let samples = p.samples.iter().map(|s| V::List(vec![V::Num(s.frame + l.start), V::Num(s.x), V::Num(s.y), V::Num(s.confidence)])).collect();
                            map([("name", V::from(&p.name)), ("feature", V::Int(p.feature)), ("search", V::Int(p.search)), ("samples", V::List(samples))])
                        })
                        .collect(),
                ))
            }
            "addTrackPoint" => {
                let (id, wanted) = (text(0), text(1).to_string());
                let li = index_of(host.scene(), &id).ok_or_else(gone)?;
                self.change(host);
                let l = Arc::make_mut(&mut host.scene().layers[li]);
                let mut points = edit::layer_tracks(l);
                let base = if wanted.trim().is_empty() { "Track Point".to_string() } else { wanted.trim().to_string() };
                let mut unique = if wanted.trim().is_empty() { format!("Track Point {}", points.len() + 1) } else { base.clone() };
                let mut n = 2;
                while points.iter().any(|p| p.name == unique.as_str()) {
                    unique = format!("{base} {n}");
                    n += 1;
                }
                let feature = int(5).clamp(8, 400);
                let mut point = edit::TrackPoint { name: Wtf8::from(unique.clone()), feature, search: int(6).clamp(feature + 4, 1200), samples: Vec::new() };
                point.set(edit::TrackSample { frame: (num(4) - l.start).round(), x: num(2), y: num(3), confidence: 1.0 });
                points.push(point);
                edit::set_layer_tracks(l, &points);
                Ok(V::from(unique))
            }
            "setTrackPoint" | "setTrackSample" | "removeTrackPoint" => {
                let (id, point) = (text(0), text(1));
                let li = index_of(host.scene(), &id).ok_or_else(gone)?;
                let at = track_index(&host.scene().layers[li], &point)?;
                self.change(host);
                let l = Arc::make_mut(&mut host.scene().layers[li]);
                let mut points = edit::layer_tracks(l);
                match name {
                    "setTrackPoint" => {
                        let c = arg(2);
                        let p = &mut points[at];
                        if c.has("feature") {
                            p.feature = c.int_or("feature", 40).clamp(8, 400);
                        }
                        if c.has("search") {
                            p.search = c.int_or("search", 120).clamp(p.feature + 4, 1200);
                        }
                        let renamed = c.text_or("name", "").to_string();
                        if c.has("name") && !renamed.trim().is_empty() {
                            p.name = Wtf8::from(renamed.trim());
                        }
                        if c.has("clear") {
                            p.samples.clear();
                        }
                    }
                    "setTrackSample" => {
                        let start = l.start;
                        points[at].set(edit::TrackSample { frame: (num(2) - start).round(), x: num(3), y: num(4), confidence: 1.0 });
                    }
                    _ => {
                        points.remove(at);
                    }
                }
                edit::set_layer_tracks(l, &points);
                Ok(V::Undef)
            }
            "__trackStart" => {
                let (id, point_name, from, to, lost_below) = (text(0), text(1), num(2), num(3), num(4));
                let li = index_of(host.scene(), &id).ok_or_else(gone)?;
                let at = track_index(&host.scene().layers[li], &point_name)?;
                {
                    let l = &host.scene().layers[li];
                    if l.path.is_empty() || !std::path::Path::new(&l.path.to_string()).exists() {
                        return Err("The layer's footage cannot be found, so it cannot be tracked".into());
                    }
                }
                self.change(host);
                let fps = host.scene().fps;
                let l = &host.scene().layers[li];
                let mut points = edit::layer_tracks(l);
                let last = (l.duration.ceil() - 1.0).max(0.0);
                let from_frame = (from - l.start).round().clamp(0.0, last);
                let to_frame = (to - l.start).round().clamp(0.0, last);
                let forward = to_frame >= from_frame;
                let point = &mut points[at];
                let here = point.sample_at(from_frame).map_or(1.0, |s| s.confidence);
                let (sx, sy) = point.at(from_frame);
                point.samples.retain(|s| if forward { !(s.frame > from_frame && s.frame <= to_frame) } else { !(s.frame < from_frame && s.frame >= to_frame) });
                point.set(edit::TrackSample { frame: from_frame, x: sx, y: sy, confidence: here });
                let job = TrackJob {
                    path: l.path.to_string(),
                    source_offset_ms: l.source_offset_ms,
                    source_duration_ms: if l.source_duration_ms > 0.0 { l.source_duration_ms } else { l.duration * 1000.0 / f64::from(fps.max(1)) },
                    fps,
                    from_frame,
                    to_frame,
                    start: (sx, sy),
                    feature: point.feature,
                    search: point.search,
                    lost_below: if lost_below > 0.0 { lost_below } else { 0.6 },
                };
                let total = (to_frame - from_frame).abs() as i32;
                let run = tracking::start_track(job);
                let job_id = self.next_job;
                self.next_job += 1;
                self.jobs.insert(job_id, Job::Track { run, layer: id, point: at, points, total });
                Ok(V::Int(job_id))
            }
            "__trackFinish" => {
                let Some(Job::Track { run, layer, point, mut points, .. }) = self.jobs.remove(&int(0)) else { return Ok(V::Undef) };
                let found = run.found.lock().unwrap_or_else(|e| e.into_inner()).clone();
                let mut lowest: f64 = 1.0;
                for s in &found.samples {
                    points[point].set(*s);
                    lowest = lowest.min(s.confidence);
                }
                let Some(li) = index_of(host.scene(), &layer) else { return Err("The layer was removed while its point was being tracked".into()) };
                let l = Arc::make_mut(&mut host.scene().layers[li]);
                let start = l.start;
                edit::set_layer_tracks(l, &points);
                Ok(map([
                    ("frames", V::Int(found.samples.len() as i32)),
                    ("lostAt", V::Num(if found.lost_at >= 0.0 { found.lost_at + start } else { -1.0 })),
                    ("lowest", V::Num(lowest)),
                    ("stopped", V::Bool(run.cancel.load(std::sync::atomic::Ordering::Relaxed))),
                    ("error", V::from(found.error)),
                ]))
            }
            "applyTrack" | "stabilizeTrack" => {
                let (id, point_name) = (text(0), text(1));
                let Some(tracked) = index_of(host.scene(), &id) else { return Ok(V::Int(0)) };
                let onto = if name == "applyTrack" {
                    match index_of(host.scene(), &text(2)) {
                        Some(i) => Some(i),
                        None => return Ok(V::Int(0)),
                    }
                } else {
                    None
                };
                let at = track_index(&host.scene().layers[tracked], &point_name)?;
                self.change(host);
                let point = edit::layer_tracks(&host.scene().layers[tracked]).swap_remove(at);
                Ok(V::Int(match onto {
                    Some(target) => tracking::apply_track_to_layer(host.scene(), tracked, &point, target, num(3)),
                    None => tracking::stabilize_with_track(host.scene(), tracked, &point, num(2)),
                }))
            }

            "endScript" => {
                self.end_all(host);
                let tops: Vec<i32> = self.ui.controls.iter().filter(|(_, c)| c.alive && !c.external && c.parent == 0).map(|(&k, _)| k).collect();
                for id in tops {
                    self.ui.closed(id);
                }
                Ok(V::Undef)
            }
            "evalFileText" => {
                let file = native_path(&text(0).to_str());
                let Some(code) = paths::read_text(&file) else { return Err(format!("Cannot read {}", text(0))) };
                let mut out = String::new();
                let mut origins = Vec::new();
                paths::preprocess(&paths::absolute(&file), &code, Vec::new(), &mut HashSet::new(), &mut out, &mut origins, 0)?;
                Ok(V::from(out))
            }

            // --- Windows (ScriptUI, wavy.ui) -------------------------------------------------
            "uiCreate" => Ok(V::Int(self.ui.create(int(0), &text(1).to_str(), arg(2))?)),
            "uiSet" => {
                self.ui.set(int(0), &text(1).to_str(), arg(2));
                Ok(V::Undef)
            }
            "uiGet" => Ok(self.ui.get_value(int(0), &text(1).to_str())),
            "__uiShowBegin" => {
                let id = int(0);
                let Some(c) = self.ui.get(id).cloned() else { return Ok(V::Undef) };
                self.refresh_if_touched(host);
                if !c.is_window() {
                    if let Some(k) = self.ui.controls.get_mut(&id) {
                        k.hidden = false;
                    }
                }
                Ok(map([("window", V::Bool(c.is_window())), ("dialog", V::Bool(c.kind == "dialog"))]))
            }
            "__uiShown" => {
                if let Some(k) = self.ui.controls.get_mut(&int(0)) {
                    k.shown = true;
                    k.result = 0;
                    k.accepted = false;
                }
                Ok(V::Undef)
            }
            "uiHide" => {
                if let Some(k) = self.ui.controls.get_mut(&int(0)).filter(|k| k.alive) {
                    if k.is_window() {
                        k.shown = false;
                    } else {
                        k.hidden = true;
                    }
                }
                Ok(V::Undef)
            }
            "__uiCloseBegin" => {
                let id = int(0);
                let Some(k) = self.ui.controls.get_mut(&id).filter(|k| k.alive) else { return Ok(V::Bool(false)) };
                k.result = int(1);
                if !k.is_window() {
                    k.hidden = true;
                    return Ok(V::Bool(false));
                }
                if k.kind == "dialog" {
                    k.shown = false;
                    k.accepted = int(1) != 2;
                }
                Ok(V::Bool(true))
            }
            "__uiModalState" => {
                // Undefined while the dialog is open; then what show() gives.
                Ok(match self.ui.get(int(0)) {
                    Some(c) if c.shown => V::Undef,
                    Some(c) => V::Int(if c.result != 0 {
                        c.result
                    } else if c.accepted {
                        1
                    } else {
                        2
                    }),
                    None => V::Int(2),
                })
            }
            "__uiClosed" => {
                self.ui.closed(int(0));
                Ok(V::Undef)
            }
            "uiItems" => {
                let items: Vec<String> = arg(1).texts().iter().map(Wtf8::to_string).collect();
                self.ui.items(int(0), &items);
                Ok(V::Undef)
            }
            "uiRemove" => {
                self.ui.remove(int(0));
                Ok(V::Undef)
            }
            "uiLayout" => Ok(V::Undef),
            "uiAlive" => Ok(V::Bool(self.ui.alive(int(0)))),
            "uiDock" => {
                let title = text(0).to_string();
                let id = self.ui.adopt_panel(&title, false);
                let docked = host.dock_panel(id, &title);
                if let Some(k) = self.ui.controls.get_mut(&id) {
                    k.dock = docked;
                }
                Ok(V::Int(id))
            }
            "__panel" => Ok(V::Int(self.ui.adopt_panel(&text(0).to_str(), false))),
            "__press" => {
                let Some(id) = self.ui.find(&text(0).to_str()) else { return Ok(V::Bool(false)) };
                if !self.ui.get(id).is_some_and(|c| c.is_button()) {
                    return Ok(V::Bool(false));
                }
                Ok(events(self.ui.click(id)))
            }
            "__setControl" => {
                let Some(id) = self.ui.find(&text(0).to_str()) else { return Ok(V::Bool(false)) };
                match self.ui.set_by_person(id, arg(1)) {
                    Some(list) => Ok(events(list)),
                    None => Ok(V::Bool(false)),
                }
            }
            "__note" => {
                // alert, confirm, prompt: the editor shows what the script did
                // first, and the message is kept.
                self.refresh_if_touched(host);
                self.output.push(format!("{}: {}", text(0), text(1)));
                Ok(V::Bool(self.unattended))
            }
            "__output" => Ok(V::from(self.output.clone())),
            "__console" => {
                self.console.push((flag(0), text(1).to_string()));
                Ok(V::Undef)
            }
            "__completions" => {
                self.completions = Some(arg(0).texts().iter().map(Wtf8::to_string).collect());
                Ok(V::Undef)
            }
            "__enter" => {
                self.enter();
                Ok(V::Undef)
            }
            "__leave" => {
                self.leave(host);
                Ok(V::Undef)
            }
            "__alive" => Ok(V::Bool(self.alive())),
            "__unattended" => {
                self.unattended = flag(0);
                Ok(V::Undef)
            }
            "__errorLog" => {
                let line = format!("Error: {}", text(0));
                host.log(&format!("Script error: {}", text(0)));
                self.output.push(line);
                Ok(V::Undef)
            }
            _ => Err(format!("__wf.{name} is not a function")),
        }
    }

    fn property(&mut self, host: &mut dyn Host, id: &Wtf8, index: i32) -> Result<(usize, usize), String> {
        let li = index_of(host.scene(), id).ok_or_else(gone)?;
        let l = &host.scene().layers[li];
        if index < 0 || index as usize >= property_count(l) {
            return Err(format!("The layer has no property {index}"));
        }
        Ok((li, index as usize))
    }

    fn with_animator(&mut self, host: &mut dyn Host, id: &Wtf8, uid: &Wtf8) -> Result<usize, String> {
        let li = index_of(host.scene(), id).ok_or_else(gone)?;
        if edit::text_animator_order(&host.scene().layers[li].character_animation).contains(uid) {
            Ok(li)
        } else {
            Err(format!("This layer has no Text Animation {uid}"))
        }
    }

    /// A change to a layer's own markers, one step; `change` is told where
    /// the markers count from.
    fn change_layer_markers(&mut self, host: &mut dyn Host, id: &Wtf8, change: impl FnOnce(&mut Vec<project::Marker>, f64)) -> Done {
        index_of(host.scene(), id).ok_or_else(gone)?;
        self.change(host);
        let li = index_of(host.scene(), id).ok_or_else(gone)?;
        let s = host.scene();
        let fps = s.fps;
        let l = Arc::make_mut(&mut s.layers[li]);
        let start = project::layer_source_start(l, fps);
        let mut markers = project::layer_markers(l);
        change(&mut markers, start);
        project::set_layer_markers(l, &markers);
        Ok(V::Undef)
    }

    fn layer_get(&mut self, host: &mut dyn Host, id: &Wtf8, field: &str) -> Done {
        let s = host.scene();
        let li = index_of(s, id).ok_or_else(gone)?;
        let l = &s.layers[li];
        Ok(match field {
            "index" => V::Int(s.layers.iter().filter(|o| o.group_id == l.group_id).position(|o| o.id == l.id).map_or(0, |i| i as i32 + 1)),
            "name" => V::from(&l.name),
            "type" => V::from(&l.kind),
            "shapeKind" => V::from(&l.shape_kind),
            "composition" => V::from(&l.group_id),
            "parent" => V::from(&l.parent_id),
            "start" => V::Num(l.start),
            "duration" => V::Num(l.duration),
            "visible" => V::Bool(l.visible),
            "isolated" => V::Bool(l.isolated),
            "locked" => V::Bool(l.locked),
            "tucked" => V::Bool(l.extra.get("tucked").is_some_and(|v| v.to_bool(false))),
            "reference" => V::Bool(l.is_reference()),
            "sourceText" => V::from(edit::source_text(l).0),
            "sourceTextEnabled" => V::Bool(edit::source_text(l).1),
            // What the text shows now, and why its expression failed.
            "shownText" | "sourceTextError" => {
                let (shown, why) = Frames::new(s).shown_text_and_why(li, s.frame - l.start);
                if field == "shownText" {
                    V::from(&shown)
                } else {
                    V::from(if edit::source_text(l).0.is_empty() { String::new() } else { why.unwrap_or_default() })
                }
            }
            "threeD" => V::Bool(l.three_d),
            "blendMode" => V::from(&l.blend_mode),
            "motionBlur" => V::Bool(l.motion_blur),
            "color" => color_list(&l.color),
            "labelColor" => {
                if l.label_color.valid {
                    color_list(&l.label_color)
                } else {
                    V::Undef
                }
            }
            "trackMatte" => V::from(&l.track_matte_id),
            "trackMatteInverted" => V::Bool(l.track_matte_inverted),
            "audioEnabled" => V::Bool(l.audio_enabled),
            "path" => V::from(&l.path),
            "text" => V::from(&l.text),
            "font" => V::from(&l.font),
            "fontStyle" => V::from(&l.font_style),
            "fontSize" => V::Num(l.font_size),
            "tracking" => V::Num(l.tracking),
            "leading" => V::Num(l.leading),
            "align" => V::Int(l.align),
            "fauxBold" => V::Bool(l.faux_bold),
            "fauxItalic" => V::Bool(l.faux_italic),
            "vertical" => V::Bool(l.extra.bool_or("vertical", false)),
            "paragraphSpace" | "indentStart" | "indentEnd" | "indentFirst" => V::Num(l.extra.double_or(field, 0.0)),
            "bold" => V::Bool(l.bold),
            "capitals" => V::Int(l.capitals),
            "paragraphWidth" => V::Num(l.paragraph_width),
            "strokeOnly" => V::Bool(l.text_stroke_only),
            "strokeWidth" => V::Num(l.stroke_width),
            "strokeColor" => color_list(&l.stroke_color),
            "strokes" => V::List(
                l.text_strokes
                    .iter()
                    .map(|st| map([("width", V::Num(st.width)), ("color", color_list(&st.color)), ("mode", V::Int(st.mode)), ("join", V::Int(st.join))]))
                    .collect(),
            ),
            "blur" => V::Num(l.blur),
            "glow" => V::Num(l.glow),
            "shadow" => V::Num(l.shadow),
            "separatePosition" => V::Bool(l.separate_position),
            "separateScale" => V::Bool(l.separate_scale),
            "lockScale" => V::Bool(l.lock_scale),
            "timeRemap" => V::Bool(l.time_remap),
            "lightKind" => V::Int(l.light_kind),
            "namedByHand" => V::Bool(l.named_by_hand),
            _ => {
                let data = layer_json(s, l);
                match data.get(field) {
                    Some(v) => V::from_json(v),
                    None => return Err(format!("A layer has no field \"{field}\"")),
                }
            }
        })
    }

    fn layer_set(&mut self, host: &mut dyn Host, id: &Wtf8, field: &str, value: &V) -> Done {
        index_of(host.scene(), id).ok_or_else(gone)?;
        self.change(host);
        let li = index_of(host.scene(), id).ok_or_else(gone)?;
        if field == "parent" {
            let parent_id = value.text();
            let parent = if parent_id.is_empty() { None } else { Some(index_of(host.scene(), &parent_id).ok_or("No such parent layer")?) };
            if !edit::set_layer_parent(host.scene(), li, parent) {
                return Err("That layer cannot be the parent (it would parent itself)".into());
            }
            return Ok(V::Undef);
        }
        if field == "sourceText" && host.scene().layers[li].kind != "text" {
            return Err("Only a text layer has Source Text".into());
        }
        if field == "blendMode" && !BLEND_MODES.iter().any(|(key, _)| value.text() == *key) {
            return Err(format!("There is no blend mode \"{}\"", value.text()));
        }
        let handled = {
            let l = Arc::make_mut(&mut host.scene().layers[li]);
            let mut handled = true;
            match field {
                "name" => {
                    l.name = value.text();
                    l.named_by_hand = true;
                }
                "start" => l.start = value.num(),
                "duration" => l.duration = value.num().max(1.0),
                "visible" => l.visible = value.flag(),
                "isolated" => l.isolated = value.flag(),
                "locked" => l.locked = value.flag(),
                "tucked" | "reference" => {
                    if value.flag() {
                        l.extra.insert(field, Json::Bool(true));
                    } else {
                        l.extra.remove(field);
                    }
                }
                "sourceText" => {
                    let expression = value.text();
                    if expression.is_empty() {
                        l.extra.remove("textExpression");
                    } else {
                        l.extra.insert("textExpression", Json::String(expression));
                    }
                }
                "sourceTextEnabled" => {
                    if value.flag() {
                        l.extra.remove("textExpressionOn");
                    } else {
                        l.extra.insert("textExpressionOn", Json::Bool(false));
                    }
                }
                "threeD" => {
                    l.three_d = value.flag();
                    if l.three_d && !l.parent_bind_3d_general {
                        let b = l.parent_bind;
                        let identity = b == [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];
                        if !identity {
                            l.parent_bind_3d = [b[0] as f32, b[2] as f32, 0.0, b[4] as f32, b[1] as f32, b[3] as f32, 0.0, b[5] as f32, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0];
                            l.parent_bind_3d_general = true;
                        }
                    }
                }
                "blendMode" => l.blend_mode = value.text(),
                "motionBlur" => l.motion_blur = value.flag(),
                "color" => l.color = color_from(value),
                "labelColor" => l.label_color = if value.is_null() || value.is_undef() { Color::INVALID } else { color_from(value) },
                "trackMatte" => l.track_matte_id = value.text(),
                "trackMatteInverted" => l.track_matte_inverted = value.flag(),
                "audioEnabled" => l.audio_enabled = value.flag(),
                "text" => {
                    l.text = value.text();
                    l.rich_html = Wtf8::new();
                    edit::follow_text_name(l);
                }
                "font" => l.font = value.text(),
                "fontStyle" => l.font_style = value.text(),
                "fontSize" => l.font_size = value.num().max(1.0),
                "tracking" => l.tracking = value.num(),
                "leading" => l.leading = value.num().max(0.1),
                "align" => l.align = value.int().clamp(0, 3),
                "fauxBold" => l.faux_bold = value.flag(),
                "fauxItalic" => l.faux_italic = value.flag(),
                "vertical" => {
                    if value.flag() {
                        l.extra.insert("vertical", Json::Bool(true));
                    } else {
                        l.extra.remove("vertical");
                    }
                }
                // Paragraph Spacing, written only when not nought.
                "paragraphSpace" | "indentStart" | "indentEnd" | "indentFirst" => {
                    let v = value.num();
                    let v = if v.is_finite() { v } else { 0.0 };
                    let v = v.clamp(if field == "indentFirst" { -10000.0 } else { 0.0 }, 10000.0);
                    if v != 0.0 {
                        l.extra.insert(field, Json::Double(v));
                    } else {
                        l.extra.remove(field);
                    }
                }
                "bold" => l.bold = value.flag(),
                "capitals" => l.capitals = value.int().clamp(0, 3),
                "paragraphWidth" => l.paragraph_width = value.num().max(0.0),
                "strokeOnly" => l.text_stroke_only = value.flag(),
                "strokeWidth" => l.stroke_width = value.num().max(0.0),
                "strokeColor" => l.stroke_color = color_from(value),
                "strokes" => {
                    l.text_strokes = value
                        .items()
                        .iter()
                        .map(|m| {
                            let mut st = project::TextStroke { width: m.num_or("width", 4.0), ..Default::default() };
                            if let Some(c) = m.get("color") {
                                st.color = color_from(c);
                            }
                            st.mode = m.int_or("mode", 1).clamp(0, 2);
                            st.join = if m.int_or("join", 0) == 1 { 1 } else { 0 };
                            st
                        })
                        .collect();
                }
                "blur" => l.blur = value.num().max(0.0),
                "glow" => l.glow = value.num().max(0.0),
                "shadow" => l.shadow = value.num().max(0.0),
                "separatePosition" => l.separate_position = value.flag(),
                "separateScale" => l.separate_scale = value.flag(),
                "lockScale" => l.lock_scale = value.flag(),
                "timeRemap" => l.time_remap = value.flag(),
                _ => handled = false,
            }
            handled
        };
        if handled {
            return Ok(V::Undef);
        }
        self.layer_patch(host, id, &V::Map(vec![(Wtf8::from(field), value.clone())]))
    }

    /// layerPatch: a change merged into the layer as the project file keeps
    /// it (objects field by field, anything else replaced), read back.
    fn layer_patch(&mut self, host: &mut dyn Host, id: &Wtf8, patch: &V) -> Done {
        let li = index_of(host.scene(), id).ok_or_else(gone)?;
        let (made, old_id) = {
            let s = host.scene();
            let l = &s.layers[li];
            let mut data = match merged(&Json::Object(layer_json(s, l)), &Json::Object(patch.to_object())) {
                Json::Object(o) => o,
                _ => Object::new(),
            };
            data.insert("id", Json::String(l.id.clone()));
            let mut document = document_of(&holder_of(s));
            document.insert("layers", Json::Array(vec![Json::Object(data)]));
            let mut bytes = Vec::new();
            project::value::write_object_text(&document, true, &mut bytes);
            match project::read_project(&bytes) {
                Ok(back) if back.layers.len() == 1 => ((*back.layers[0]).clone(), l.id.clone()),
                Ok(_) => return Err("The layer did not take that: ".into()),
                Err(why) => return Err(format!("The layer did not take that: {why}")),
            }
        };
        self.change(host);
        let li = index_of(host.scene(), &old_id).ok_or_else(gone)?;
        host.scene().layers[li] = Arc::new(made);
        Ok(V::Undef)
    }

    /// addLayer: a new layer at the top of a composition. Its id.
    fn add_layer(&mut self, host: &mut dyn Host, composition: &Wtf8, kind: &str, options: &V) -> Done {
        if host.scene().layers.len() >= MAX_LAYERS_PER_COMPOSITION {
            return Err(format!("The Main already holds {MAX_LAYERS_PER_COMPOSITION} layers, the most it can carry"));
        }
        const TYPES: [&str; 13] = ["text", "shape", "fill", "empty", "camera", "light", "effect", "group", "particles", "audio", "image", "video", "model"];
        if !TYPES.contains(&kind) {
            return Err(format!("There is no layer type \"{kind}\""));
        }
        // A 3D model's file, whole: refused before anything changes when it
        // holds no model.
        let mut model_file = String::new();
        if kind == "model" {
            let file = options.text_or("path", "").to_str().into_owned();
            let whole = if file.is_empty() { String::new() } else { std::path::absolute(&file).map_or_else(|_| file.clone(), |p| p.to_string_lossy().replace('\\', "/")) };
            let mesh = wavy_render::model::model_mesh(&whole);
            if file.is_empty() || mesh.triangles.is_empty() {
                let why = if file.is_empty() {
                    "no path was given".to_string()
                } else {
                    format!("{}: {}", whole.rsplit('/').next().unwrap_or(""), mesh.error)
                };
                return Err(format!("No 3D model was added: {why}"));
            }
            model_file = whole;
        }
        if !composition.is_empty() && index_of(host.scene(), composition).is_none() {
            return Err("No such composition".into());
        }
        self.change(host);
        let sc = host.scene();
        let mut l = Layer::new();
        l.group_id = composition.clone();
        l.kind = Wtf8::from(kind);
        let count = sc.layers.len() + 1;
        let (w, h) = (f64::from(sc.width), f64::from(sc.height));
        l.p[slot::POSITION_X].base = w / 2.0;
        l.p[slot::POSITION_Y].base = h / 2.0;
        l.duration = f64::from(sc.frames);
        if kind != "text" {
            l.color = Color::from_str("#8175ee");
        }
        match kind {
            "text" => l.text = options.text_or("text", "Text"),
            "shape" => {
                l.shape_kind = options.text_or("shapeKind", "rect");
                l.name = Wtf8::from(format!("Shape {count}"));
                if l.shape_kind == "circle" {
                    l.p[slot::SHAPE_WIDTH].base = 160.0;
                    l.p[slot::SHAPE_HEIGHT].base = 160.0;
                }
            }
            "fill" => {
                l.name = Wtf8::from(format!("Fill {count}"));
                l.color = Color::from_str("#808080");
            }
            "empty" => l.name = Wtf8::from(format!("Empty {count}")),
            "camera" => {
                l.name = Wtf8::from(format!("Camera {count}"));
                l.three_d = true;
                l.lens_focal_length = 50.0;
                l.p[slot::CAMERA_ZOOM].base = l.lens_focal_length * w / 36.0;
                l.p[slot::POSITION_Z].base = -l.p[slot::CAMERA_ZOOM].base;
                l.dof_focus_distance = l.p[slot::CAMERA_ZOOM].base;
            }
            "light" => {
                l.name = Wtf8::from(format!("Light {count}"));
                l.three_d = true;
                l.color = Color::WHITE;
                l.p[slot::POSITION_X].base = w * 0.35;
                l.p[slot::POSITION_Y].base = h * 0.25;
                l.p[slot::POSITION_Z].base = -w * 0.45;
                l.p[slot::LIGHT_AIM_X].base = w / 2.0;
                l.p[slot::LIGHT_AIM_Y].base = h / 2.0;
                l.p[slot::LIGHT_RADIUS].base = w * 0.3;
                l.p[slot::LIGHT_FALLOFF_DISTANCE].base = w * 0.5;
            }
            "effect" => l.name = Wtf8::from(format!("Effect Layer {count}")),
            "group" => l.name = Wtf8::from(format!("Group {count}")),
            "model" => {
                l.three_d = true;
                let mut settings = wavy_render::model::default_settings(sc);
                if let Some(V::Map(given)) = options.get("model") {
                    for (key, value) in given {
                        settings.insert(&key.to_str(), value.to_json());
                    }
                }
                l.extra.insert("model", Json::Object(settings));
                l.name = Wtf8::from(std::path::Path::new(&model_file).file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default().as_str());
            }
            other => l.name = Wtf8::from(format!("{other} {count}")),
        }
        if let Some(n) = options.get("name") {
            l.name = n.text();
            l.named_by_hand = true;
        }
        if let Some(c) = options.get("color") {
            l.color = color_from(c);
        }
        if let Some(v) = options.get("width") {
            l.p[slot::SHAPE_WIDTH].base = v.num();
        }
        if let Some(v) = options.get("height") {
            l.p[slot::SHAPE_HEIGHT].base = v.num();
        }
        if let Some(v) = options.get("start") {
            l.start = v.num();
        }
        if let Some(v) = options.get("duration") {
            l.duration = v.num().max(1.0);
        }
        if let Some(v) = options.get("path") {
            l.path = if kind == "model" { Wtf8::from(model_file.as_str()) } else { v.text() };
        }
        edit::follow_text_name(&mut l);
        let at = if composition.is_empty() {
            0
        } else {
            let group = sc.layers.iter().position(|x| x.id == *composition);
            let first_child = sc.layers.iter().position(|x| x.group_id == *composition);
            first_child.unwrap_or_else(|| group.map_or(0, |g| g + 1))
        };
        let id = l.id.clone();
        sc.layers.insert(at, Arc::new(l));
        if sc.selected >= at as i32 {
            sc.selected += 1;
        }
        Ok(V::from(id))
    }
}

fn track_index(l: &Layer, name: &Wtf8) -> Result<usize, String> {
    edit::layer_tracks(l).iter().position(|p| p.name == *name).ok_or_else(|| format!("The layer has no track point \"{name}\""))
}

/// The part of a box within a picture: x, y, width, height.
fn clip(x: i32, y: i32, w: i32, h: i32, im: &Image) -> (i32, i32, i32, i32) {
    let (left, top) = (x.max(0), y.max(0));
    let right = x.saturating_add(w).min(im.width as i32);
    let bottom = y.saturating_add(h).min(im.height as i32);
    (left, top, (right - left).max(0), (bottom - top).max(0))
}

fn events(list: Vec<crate::ui::Event>) -> V {
    V::List(list.into_iter().map(|(id, e)| V::List(vec![V::Int(id), V::from(e)])).collect())
}

/// QDesktopServices::openUrl: a file, folder or address opened as the system
/// opens it.
pub fn open_with_shell(target: &str) -> bool {
    #[cfg(windows)]
    {
        use windows::core::PCWSTR;
        use windows::Win32::UI::Shell::ShellExecuteW;
        use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
        let wide: Vec<u16> = target.replace('/', if target.contains("://") { "/" } else { "\\" }).encode_utf16().chain(Some(0)).collect();
        let verb: Vec<u16> = "open".encode_utf16().chain(Some(0)).collect();
        // SAFETY: the shell's own call, with text that outlives it.
        let done = unsafe { ShellExecuteW(None, PCWSTR(verb.as_ptr()), PCWSTR(wide.as_ptr()), PCWSTR::null(), PCWSTR::null(), SW_SHOWNORMAL) };
        done.0 as isize > 32
    }
    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("/usr/bin/open").arg(target).status().is_ok_and(|s| s.success())
    }
    #[cfg(any(target_os = "ios", target_os = "android"))]
    {
        crate::places::handed(target)
    }
    #[cfg(not(any(windows, target_os = "macos", target_os = "ios", target_os = "android")))]
    {
        let _ = target;
        false
    }
}
