//! The Project panel as the Qt program has it: what is selected at the top
//! (its picture, its name, its kind and its length), a search and a filter,
//! the tree of Mains, folders and footage in columns Name, Type and Info, and
//! the bar of buttons below.

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::{Arc, OnceLock};
use std::time::Instant;

use eframe::egui::{self, Align2, Color32, CornerRadius, FontId, Pos2, Rect, RichText, Sense, Stroke, StrokeKind, Vec2};
use wavy_core::project::{new_id, Color, Json, Layer, Object, Wtf8};

use crate::app::State;
use crate::theme;
use crate::touch::small::Held as _;

/// A file shown in its folder, by the name of what shows it.
const REVEAL: &str = if cfg!(target_os = "macos") { "Reveal in Finder" } else if cfg!(any(target_os = "ios", target_os = "android")) { "Reveal in Files" } else { "Reveal in Explorer" };

/// What the panel's selection is.
#[derive(Clone, PartialEq)]
pub enum Focus {
    Main,
    Group(Wtf8),
    Asset(usize),
}

#[derive(Default)]
pub struct Panel {
    search: String,
    filter: usize,
    grid: bool,
    pub focus: Option<Focus>,
    /// The tree was the last thing pressed (Qt's keyboard focus), where it
    /// was drawn, and in which pass.
    has_focus: bool,
    rect: Option<egui::Rect>,
    drawn: u64,
    renaming: Option<(Focus, String)>,
    /// Whether a footage file is there, looked at now and then.
    there: HashMap<String, (bool, Instant)>,
    sizes: HashMap<String, Option<(u32, u32)>>,
    probe: Option<(String, Arc<OnceLock<Probe>>)>,
    picture: Option<egui::TextureHandle>,
}

const ROW: f32 = 20.0;
const TYPE_WIDTH: f32 = 46.0;
const INFO_WIDTH: f32 = 62.0;

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Main,
    Group,
    Folder,
    Video,
    Audio,
    Image,
    Data,
}

struct Row {
    at: Focus,
    depth: usize,
    kind: Kind,
    name: String,
    class: &'static str,
    info: String,
    tip: String,
    missing: bool,
    /// A folder: whether it is open.
    open: Option<bool>,
}

fn text(o: &Object, key: &str) -> String {
    o.text(key).to_string()
}

fn there(p: &mut Panel, path: &str) -> bool {
    if path.is_empty() {
        return true;
    }
    if let Some(&(yes, seen)) = p.there.get(path) {
        if seen.elapsed().as_secs() < 3 {
            return yes;
        }
    }
    let yes = wavy_media::sequence::footage_file_exists(path) || Path::new(path).exists();
    p.there.insert(path.to_string(), (yes, Instant::now()));
    yes
}

fn image_size(p: &mut Panel, path: &str) -> Option<(u32, u32)> {
    *p.sizes.entry(path.to_string()).or_insert_with(|| wavy_media::images::read_image_file(path).ok().map(|r| (r.width, r.height)))
}

/// The tree's rows, folders open or shut as they were left.
fn rows(s: &mut State) -> Vec<Row> {
    let mut out = Vec::new();
    let proxies_on = crate::proxies::use_proxies(s);
    let scene = &s.scene;
    let panel = &mut s.project;
    let row = |at, depth, kind, name: String, class, info: String| Row { at, depth, kind, name, class, info, tip: String::new(), missing: false, open: None };
    if scene.layers.iter().any(|l| l.kind == "group") {
        out.push(row(Focus::Main, 0, Kind::Main, crate::mainsettings::main_name(scene), "Main", format!("{}\u{00d7}{}", scene.width, scene.height)));
        // An instance shows another's layers: it is a layer, not a Comp.
        for l in scene.layers.iter().filter(|l| l.kind == "group" && !wavy_core::essential::is_instance(l)) {
            let inside = scene.layers.iter().filter(|c| c.group_id == l.id).count();
            let mut r = row(Focus::Group(l.id.clone()), 0, Kind::Group, l.name.to_string(), "Comp", format!("{inside} layers"));
            let instances = wavy_core::essential::instances_of(scene, &l.id).len();
            if instances > 0 {
                r.tip = format!("{} instance{} of it", instances, if instances == 1 { "" } else { "s" });
            }
            out.push(r);
        }
    }
    let assets: Vec<Option<&Object>> = scene.assets.iter().map(Json::as_object).collect();
    let folder_ids: HashSet<String> = assets.iter().flatten().filter(|o| text(o, "type") == "folder").map(|o| text(o, "assetId")).collect();
    // The children of each folder ("" for the top), folders first.
    let parent_of = |o: &Object| {
        let p = text(o, "folderId");
        if folder_ids.contains(&p) {
            p
        } else {
            String::new()
        }
    };
    let mut children: HashMap<String, Vec<usize>> = HashMap::new();
    for (i, o) in assets.iter().enumerate() {
        let Some(o) = o else { continue };
        children.entry(parent_of(o)).or_default().push(i);
    }
    for list in children.values_mut() {
        list.sort_by_key(|&i| usize::from(assets[i].is_some_and(|o| text(o, "type") != "folder")));
    }
    let mut seen: HashSet<usize> = HashSet::new();
    let mut stack: Vec<(usize, usize)> = children.get("").map(|l| l.iter().rev().map(|&i| (i, 0)).collect()).unwrap_or_default();
    while let Some((i, depth)) = stack.pop() {
        if !seen.insert(i) {
            continue;
        }
        let Some(o) = assets[i] else { continue };
        let kind = text(o, "type");
        let name = o.get("name").map(|_| text(o, "name")).unwrap_or_else(|| "Unnamed media".into());
        let path = text(o, "path");
        if kind == "folder" {
            let id = text(o, "assetId");
            let open = o.bool_or("expanded", true);
            let kids = children.get(&id).cloned().unwrap_or_default();
            let mut r = row(Focus::Asset(i), depth, Kind::Folder, name, "Folder", format!("{} items", kids.len()));
            r.open = Some(open);
            out.push(r);
            // Every row, a shut folder's too: the filter looks in them.
            stack.extend(kids.iter().rev().map(|&c| (c, depth + 1)));
            continue;
        }
        let missing = !there(panel, &path);
        let (k, class, mut info) = match kind.as_str() {
            "video" => (Kind::Video, "Video", "Video".to_string()),
            "audio" => (Kind::Audio, "Audio", "Audio".to_string()),
            "data" => (Kind::Data, "Data", Path::new(&path).extension().map(|e| e.to_string_lossy().to_uppercase()).unwrap_or_default()),
            _ => (Kind::Image, "Image", "Image".to_string()),
        };
        if k == Kind::Image && !missing && !path.is_empty() {
            if let Some((w, h)) = image_size(panel, &path) {
                info = format!("{w}\u{00d7}{h}");
            }
        }
        let mut r = row(Focus::Asset(i), depth, k, name, class, info);
        r.tip = path;
        if k == Kind::Data {
            r.tip += &format!("\nRead by expressions: {}", reading_of(o));
        }
        // Its proxy, when it has one.
        if k == Kind::Video {
            let (state, proxy) = crate::proxies::proxy_state(&crate::proxies::asset_source(o));
            match state {
                crate::proxies::ProxyState::Ready => {
                    r.info = if proxies_on { "Video, proxy" } else { "Video, proxy off" }.into();
                    r.tip += &format!("\nProxy: {} ({}x{})", proxy.path.split('|').next().unwrap_or(""), proxy.size.0, proxy.size.1);
                }
                crate::proxies::ProxyState::Old => {
                    r.info = "Video, old proxy".into();
                    r.tip += "\nIts proxy was made before the footage was saved again: File > Footage > Create Proxies makes it again.";
                }
                _ => {}
            }
        }
        if missing {
            r.missing = true;
            r.info = "Missing".into();
            r.tip = format!("File not found: {}", r.tip);
        }
        out.push(r);
    }
    out
}

/// filterProjectTree, over every row, shut folders' too: a row is shown when
/// it matches or something in it does; searching opens the folders that hold a
/// match.
fn filtered(mut rows: Vec<Row>, search: &str, filter: usize) -> Vec<Row> {
    let wanted = search.to_lowercase();
    let all = search.is_empty() && filter == 0;
    let own: Vec<bool> = rows
        .iter()
        .map(|r| {
            let by_kind = match filter {
                1 => matches!(r.kind, Kind::Main | Kind::Group),
                2 => matches!(r.kind, Kind::Video | Kind::Audio | Kind::Image | Kind::Data),
                3 => r.kind == Kind::Folder,
                _ => true,
            };
            by_kind && (wanted.is_empty() || r.name.to_lowercase().contains(&wanted) || r.class.to_lowercase().contains(&wanted))
        })
        .collect();
    // Whether anything inside each row matches.
    let mut inside = vec![false; rows.len()];
    let mut up: Vec<usize> = Vec::new();
    for i in 0..rows.len() {
        while up.last().is_some_and(|&k| rows[k].depth >= rows[i].depth) {
            up.pop();
        }
        if own[i] {
            for &k in &up {
                inside[k] = true;
            }
        }
        up.push(i);
    }
    if !wanted.is_empty() {
        for (i, r) in rows.iter_mut().enumerate() {
            if inside[i] && r.open.is_some() {
                r.open = Some(true);
            }
        }
    }
    let mut shut: Option<usize> = None;
    rows.into_iter()
        .enumerate()
        .filter_map(|(i, r)| {
            if shut.is_some_and(|d| r.depth > d) {
                return None;
            }
            shut = (r.open == Some(false)).then_some(r.depth);
            (all || own[i] || inside[i]).then_some(r)
        })
        .collect()
}

// ---- Drawings (main.cpp's makeProjectKindIcon and friends) ---------------------------

fn line(p: &egui::Painter, a: Pos2, b: Pos2, w: f32, c: u32) {
    p.line_segment([a, b], Stroke::new(w, theme::hex(c)));
}

fn box_(p: &egui::Painter, r: Rect, radius: u8, fill: u32, pen: u32) {
    p.rect(r, CornerRadius::same(radius), theme::hex(fill), Stroke::new(1.0, theme::hex(pen)), StrokeKind::Middle);
}

/// A row's sign of what it is, in a 16 by 16 square at `o`.
fn kind_icon(p: &egui::Painter, o: Pos2, kind: Kind) {
    let at = |x: f32, y: f32| o + Vec2::new(x, y);
    let rect = |x: f32, y: f32, w: f32, h: f32| Rect::from_min_size(at(x, y), Vec2::new(w, h));
    match kind {
        Kind::Folder => {
            let points = vec![at(1.5, 4.0), at(6.0, 4.0), at(7.5, 5.5), at(14.5, 5.5), at(14.5, 13.0), at(1.5, 13.0)];
            p.add(egui::Shape::convex_polygon(points, theme::hex(0xD9AE4E), Stroke::new(1.0, theme::hex(0xB8923A))));
            line(p, at(2.5, 7.0), at(13.5, 7.0), 1.0, 0xF0CC74);
        }
        Kind::Video => {
            box_(p, rect(1.5, 3.0, 13.0, 10.0), 2, 0x2B3445, 0x8FA3C0);
            for i in 0..4 {
                p.rect_filled(rect(3.0 + i as f32 * 3.0, 4.0, 1.6, 1.4), 0.0, theme::hex(0x8FA3C0));
                p.rect_filled(rect(3.0 + i as f32 * 3.0, 10.6, 1.6, 1.4), 0.0, theme::hex(0x8FA3C0));
            }
            p.add(egui::Shape::convex_polygon(vec![at(6.6, 6.2), at(10.0, 8.0), at(6.6, 9.8)], theme::hex(0x5FA8FF), Stroke::NONE));
        }
        Kind::Data => {
            box_(p, rect(1.5, 3.0, 13.0, 10.0), 2, 0x2B3445, 0x8FA3C0);
            p.rect_filled(rect(2.0, 3.5, 12.0, 2.5), 0.0, theme::hex(0xE8A33D));
            line(p, at(2.0, 9.2), at(14.0, 9.2), 0.8, 0x8FA3C0);
            line(p, at(6.2, 6.0), at(6.2, 12.5), 0.8, 0x8FA3C0);
            line(p, at(10.2, 6.0), at(10.2, 12.5), 0.8, 0x8FA3C0);
        }
        Kind::Audio => {
            for (i, h) in [3.0, 6.0, 9.0, 5.0, 8.0, 4.0].into_iter().enumerate() {
                let x = 3.0 + i as f32 * 2.0;
                line(p, at(x, 8.0 - h / 2.0), at(x, 8.0 + h / 2.0), 1.4, 0x4CC38A);
            }
        }
        Kind::Main | Kind::Group => {
            box_(p, rect(1.0, 2.0, 14.0, 12.0), 2, 0x1B4B99, 0x75B2FF);
            line(p, at(4.0, 3.0), at(7.0, 6.0), 1.0, 0xEAEAEA);
            line(p, at(9.0, 3.0), at(12.0, 6.0), 1.0, 0xEAEAEA);
        }
        Kind::Image => {
            box_(p, rect(1.5, 3.0, 13.0, 10.0), 2, 0x2B3445, 0x8FA3C0);
            p.circle_filled(at(10.6, 6.2), 1.4, theme::hex(0xE8C547));
            p.add(egui::Shape::convex_polygon(vec![at(2.5, 12.0), at(6.5, 7.2), at(9.5, 10.2), at(11.0, 9.0), at(13.5, 12.0)], theme::hex(0x6FBF73), Stroke::NONE));
        }
    }
}

/// The preview box's placeholder, 76 by 44.
fn placeholder(p: &egui::Painter, r: Rect, kind: Kind) {
    let c = r.center();
    let at = |x: f32, y: f32| c + Vec2::new(x, y);
    let rect = |x: f32, y: f32, w: f32, h: f32| Rect::from_min_size(at(x, y), Vec2::new(w, h));
    match kind {
        Kind::Main | Kind::Group => {
            box_(p, rect(-16.0, -11.0, 32.0, 22.0), 3, 0x15253A, 0x3B82F6);
            for k in [-10.0, -3.0, 4.0] {
                line(p, at(k, -9.0), at(k + 4.0, -3.0), 1.2, 0x75B2FF);
            }
        }
        Kind::Folder => {
            box_(p, rect(-15.0, -9.0, 30.0, 18.0), 2, 0x2B2215, 0xF59E0B);
            p.rect_filled(rect(-15.0, -11.0, 12.0, 3.0), 0.0, theme::hex(0xF59E0B));
        }
        Kind::Audio => {
            for i in -4i32..=4 {
                let h = if i == 0 {
                    16.0
                } else if i.abs() % 2 == 0 {
                    8.0
                } else {
                    12.0
                };
                line(p, at(i as f32 * 3.0, -h / 2.0), at(i as f32 * 3.0, h / 2.0), 1.5, 0x10B981);
            }
        }
        Kind::Data => {
            box_(p, rect(-15.0, -10.0, 30.0, 20.0), 2, 0x2B2215, 0xE8A33D);
            p.rect_filled(rect(-14.4, -9.4, 28.8, 5.0), 0.0, theme::hex(0xE8A33D));
            line(p, at(-5.0, -4.4), at(-5.0, 9.4), 1.0, 0xB8862E);
            line(p, at(5.0, -4.4), at(5.0, 9.4), 1.0, 0xB8862E);
            line(p, at(-14.4, 2.6), at(14.4, 2.6), 1.0, 0xB8862E);
        }
        Kind::Video | Kind::Image => {
            box_(p, rect(-15.0, -10.0, 30.0, 20.0), 2, 0x1E182B, 0x8B5CF6);
            let path = vec![at(-11.0, 6.0), at(-3.0, -3.0), at(3.0, 3.0), at(7.0, -1.0), at(11.0, 6.0)];
            p.add(egui::Shape::line(path, Stroke::new(1.2, theme::hex(0xA78BFA))));
            p.circle_stroke(at(6.0, -5.0), 2.0, Stroke::new(1.2, theme::hex(0xA78BFA)));
        }
    }
}

/// mm:ss:ff of `frames` at `fps`, on Classic hh:mm:ss:ff.
fn length(frames: f64, fps: i32) -> String {
    let fps = fps.max(1);
    let seconds = (frames / f64::from(fps)) as i64;
    let rest = frames as i64 % i64::from(fps);
    if theme::classic() {
        // With the hours, as the Timeline's own time.
        return format!("{:02}:{:02}:{:02}:{:02}", seconds / 3600, seconds / 60 % 60, seconds % 60, rest);
    }
    format!("{:02}:{:02}:{:02}", seconds / 60, seconds % 60, rest)
}

// ---- The panel -----------------------------------------------------------------------

struct Head {
    kind: Kind,
    name: String,
    badge: String,
    blue: bool,
    meta: String,
    duration: String,
    footage: Option<Asked>,
}

fn head_of(s: &State) -> Head {
    let sc = &s.scene;
    let chosen = s.project.focus.is_some();
    let focus = s.project.focus.clone().unwrap_or(Focus::Main);
    let main = || Head {
        kind: Kind::Main,
        name: crate::mainsettings::main_name(sc),
        badge: "MAIN".into(),
        blue: true,
        // With no row current the Qt program's refresh writes it spaced out;
        // picking the Main's row writes it close.
        meta: if chosen { format!("{}\u{00d7}{} \u{2022} {}fps", sc.width, sc.height, sc.fps) } else { format!("{} \u{00d7} {} \u{00b7} {} fps", sc.width, sc.height, sc.fps) },
        duration: length(f64::from(sc.frames), sc.fps),
        footage: None,
    };
    match focus {
        Focus::Main => main(),
        Focus::Group(id) => {
            let Some(l) = sc.layers.iter().find(|l| l.id == id) else { return main() };
            let inside = sc.layers.iter().filter(|c| c.group_id == id).count();
            Head {
                kind: Kind::Group,
                name: l.name.to_string(),
                badge: "COMP".into(),
                blue: true,
                meta: format!("{}\u{00d7}{} \u{2022} {inside} layers", sc.width, sc.height),
                duration: length(l.duration, sc.fps),
                footage: None,
            }
        }
        Focus::Asset(i) => {
            let Some(o) = sc.assets.get(i).and_then(Json::as_object) else { return main() };
            let kind = text(o, "type");
            if kind == "folder" {
                let id = text(o, "assetId");
                let inside = sc.assets.iter().filter_map(Json::as_object).filter(|c| text(c, "folderId") == id).count();
                return Head { kind: Kind::Folder, name: text(o, "name"), badge: "FOLDER".into(), blue: false, meta: format!("{inside} items"), duration: String::new(), footage: None };
            }
            let path = text(o, "path");
            let mut badge = Path::new(&path).extension().map(|e| e.to_string_lossy().to_uppercase()).unwrap_or_default();
            if badge.is_empty() {
                badge = kind.to_uppercase();
            }
            let fps = o.double_or("footageFps", 0.0);
            let fps = if fps > 0.0 { fps } else { f64::from(sc.fps.max(1)) };
            let asked = Asked { path, kind: kind.clone(), badge: badge.clone(), fps };
            let kind = match kind.as_str() {
                "video" => Kind::Video,
                "audio" => Kind::Audio,
                "data" => Kind::Data,
                _ => Kind::Image,
            };
            Head {
                kind,
                name: text(o, "name"),
                meta: badge.clone(),
                badge,
                blue: false,
                duration: if kind == Kind::Audio { "Audio".into() } else { String::new() },
                footage: Some(asked),
            }
        }
    }
}

/// A footage file the inspector looks into.
#[derive(Clone)]
struct Asked {
    path: String,
    kind: String,
    badge: String,
    /// A run of pictures' rate.
    fps: f64,
}

/// What it found (showAssetInfo): the meta line, the length, a picture.
#[derive(Default)]
struct Probe {
    meta: String,
    duration: String,
    picture: Option<egui::ColorImage>,
}

/// A rate with six figures at most, as Qt's %g writes it.
fn significant(v: f64) -> String {
    let places = (5 - v.abs().max(1.0).log10().floor() as i32).max(0) as usize;
    let text = format!("{v:.places$}");
    if text.contains('.') {
        text.trim_end_matches('0').trim_end_matches('.').to_string()
    } else {
        text
    }
}

/// "MM:SS.hh" of a run of pictures or an animated one.
fn clock(ms: i64) -> String {
    let seconds = ms / 1000;
    format!("{:02}:{:02}.{:02}", seconds / 60, seconds % 60, ms % 1000 / 10)
}

/// A picture no wider than the preview needs, from four bytes a pixel.
fn small_picture(width: u32, height: u32, rgba: &[u8]) -> Option<egui::ColorImage> {
    let step = (width / 300).max(1) as usize;
    let (w, h) = (width as usize / step, height as usize / step);
    if w == 0 || h == 0 || rgba.len() < width as usize * height as usize * 4 {
        return None;
    }
    let pixels = (0..h)
        .flat_map(|y| (0..w).map(move |x| (x * step, y * step)))
        .map(|(x, y)| {
            let at = (y * width as usize + x) * 4;
            Color32::from_rgba_unmultiplied(rgba[at], rgba[at + 1], rgba[at + 2], rgba[at + 3])
        })
        .collect();
    Some(egui::ColorImage::new([w, h], pixels))
}

fn probe(a: &Asked) -> Probe {
    use wavy_media::{animated, sequence};
    let kind = &a.badge;
    let still = |path: &str| wavy_media::images::read_image_file(path).ok().and_then(|r| small_picture(r.width, r.height, &r.rgba));
    let mut p = Probe { meta: kind.clone(), ..Probe::default() };
    match a.kind.as_str() {
        "video" if sequence::is_image_sequence_name(&a.path) => {
            // A run of pictures: its first one, and its rate its length.
            let count = sequence::parse_image_sequence(&a.path).map_or(0, |run| run.count());
            p.meta = format!("{kind} sequence \u{00b7} {count} pictures \u{00b7} {} fps", significant(a.fps));
            p.duration = clock((count as f64 * 1000.0 / a.fps).round() as i64);
            p.picture = still(&sequence::footage_first_file(&a.path));
        }
        "video" if animated::is_animated_image_name(&a.path) => {
            let info = animated::animated_image_info(&a.path);
            if info.frames > 0 {
                p.meta = format!("{kind} \u{00b7} {} frames", info.frames);
            }
            if info.duration_ms > 0 {
                p.duration = clock(info.duration_ms);
            }
            p.picture = still(&a.path);
        }
        "video" => {
            #[cfg(any(windows, target_vendor = "apple", target_os = "android"))]
            {
                let fps = wavy_media::native::video_rate(&a.path).unwrap_or(0.0);
                if fps > 0.0 {
                    let places = if (fps - fps.round()).abs() < 0.001 { 0 } else { 3 };
                    p.meta = format!("{kind} \u{00b7} {fps:.places$} fps");
                }
                if let Some(ms) = wavy_media::native::media_duration_ms(&a.path).filter(|&ms| ms > 0) {
                    let frames = ((ms % 1000) as f64 * if fps > 0.0 { fps } else { 30.0 } / 1000.0) as i64;
                    p.duration = format!("{:02}:{:02}:{frames:02}", ms / 60_000, ms / 1000 % 60);
                }
                // The first frame (a tenth of a second in).
                if let Ok(mut media) = wavy_media::native::Media::new() {
                    media.set_shrink(4);
                    if let Ok(shown) = media.video_frame(&a.path, 1_000_000) {
                        p.picture = small_picture(shown.picture.width, shown.picture.height, &shown.picture.to_rgba());
                    }
                }
            }
        }
        "data" => p.meta = format!("{kind} \u{00b7} {}", wavy_core::project::data::summary(&a.path)),
        "audio" => p.duration = "Audio".into(),
        _ => p.picture = still(&a.path),
    }
    p
}

/// What is known of the footage selected, looked at off the window's thread
/// and again when its file changes.
fn probed(ctx: &egui::Context, p: &mut Panel, a: &Asked) -> Option<Arc<OnceLock<Probe>>> {
    let stamp = std::fs::metadata(a.path.split('|').next().unwrap_or(""))
        .and_then(|m| m.modified())
        .ok();
    let key = format!("{}|{}|{:?}|{}", a.kind, a.path, stamp, a.fps);
    if p.probe.as_ref().is_none_or(|(kept, _)| *kept != key) {
        let made = Arc::new(OnceLock::new());
        let (out, a, ctx) = (made.clone(), a.clone(), ctx.clone());
        std::thread::spawn(move || {
            let _ = out.set(probe(&a));
            ctx.request_repaint();
        });
        p.probe = Some((key, made));
        p.picture = None;
    }
    p.probe.as_ref().map(|(_, found)| found.clone())
}

fn inspector(ui: &mut egui::Ui, s: &mut State) {
    let mut head = head_of(s);
    let found = head.footage.clone().and_then(|a| probed(ui.ctx(), &mut s.project, &a));
    let found = found.as_deref().and_then(OnceLock::get);
    if let Some(found) = found {
        head.meta = found.meta.clone();
        head.duration = found.duration.clone();
    }
    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 68.0), Sense::hover());
    let p = ui.painter().clone();
    p.rect_filled(rect, 0.0, theme::two(0x1A1A1A, 0x2E2E2E));
    foot(&p, rect, 0x242424);
    let preview = Rect::from_min_size(rect.min + Vec2::new(10.0, 12.0), Vec2::new(76.0, 44.0));
    if theme::classic() {
        p.rect(preview, 0.0, theme::two(0, 0x262626), Stroke::new(1.0, theme::two(0, 0x1D1D1D)), StrokeKind::Inside);
    } else {
        box_(&p, preview, 3, 0x0C0C0C, 0x2E2E2E);
    }
    let mut drawn = false;
    if let Some(image) = found.and_then(|f| f.picture.as_ref()) {
        let t = s.project.picture.get_or_insert_with(|| ui.ctx().load_texture("project preview", image.clone(), egui::TextureOptions::LINEAR));
        let size = t.size_vec2();
        let k = (72.0 / size.x).min(40.0 / size.y);
        let shown = Rect::from_center_size(preview.center(), size * k);
        p.image(t.id(), shown, Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)), Color32::WHITE);
        drawn = true;
    }
    if !drawn {
        placeholder(&p, preview, head.kind);
    }
    let left = preview.right() + 10.0;
    let right = rect.right() - 10.0;
    // The badge at the right of the name's row.
    let badge_font = theme::bold(9.0);
    let badge_width = p.layout_no_wrap(head.badge.clone(), badge_font.clone(), Color32::WHITE).size().x + 12.0;
    let badge = Rect::from_min_size(Pos2::new(right - badge_width, rect.top() + 10.0), Vec2::new(badge_width, 16.0));
    // On Classic the badge is only its words.
    if !theme::classic() {
        p.rect_filled(badge, CornerRadius::same(3), theme::hex(if head.blue { 0x1B4B99 } else { 0x2A2A2A }));
    }
    p.text(badge.center(), Align2::CENTER_CENTER, &head.badge, badge_font, theme::two(if head.blue { 0x75B2FF } else { 0x999999 }, 0x8A8A8A));
    let clip = p.with_clip_rect(Rect::from_min_max(Pos2::new(left, rect.top()), Pos2::new(badge.left() - 6.0, rect.bottom())));
    clip.text(Pos2::new(left, rect.top() + 18.0), Align2::LEFT_CENTER, &head.name, theme::bold(13.0), theme::hex(0xEAEAEA));
    p.text(Pos2::new(left, rect.top() + 37.0), Align2::LEFT_CENTER, &head.meta, FontId::proportional(11.0), theme::hex(0x888888));
    p.text(Pos2::new(left, rect.top() + 54.0), Align2::LEFT_CENTER, &head.duration, theme::mono_bold(10.0), theme::hex(0x4CA3FF));
}

fn search_bar(ui: &mut egui::Ui, s: &mut State) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 36.0), Sense::hover());
    let p = ui.painter().clone();
    p.rect_filled(rect, 0.0, theme::two(0x161616, 0x333333));
    foot(&p, rect, 0x222222);
    let y = rect.center().y;
    let mut right = rect.right() - 6.0;
    // Grid and list.
    for grid in [true, false] {
        let r = Rect::from_min_size(Pos2::new(right - 20.0, y - 10.0), Vec2::splat(20.0));
        let on = s.project.grid == grid;
        let response = ui.interact(r, ui.scope_id().with(("project view", grid)), Sense::click()).on_hover_text(if grid { "Grid view" } else { "List view" });
        if theme::classic() {
            theme::button_face(&p, r, theme::Press { on, hovered: response.hovered(), down: false });
        } else {
            p.rect(r, CornerRadius::same(3), theme::hex(if on { 0x2A2A2A } else { 0x161616 }), Stroke::new(1.0, theme::hex(if on { 0x3B82F6 } else { 0x2A2A2A })), StrokeKind::Inside);
        }
        let ink = if on { 0x3B82F6 } else { 0xAAAAAA };
        let c = r.center();
        if grid {
            for (dx, dy) in [(-4.0, -4.0), (1.0, -4.0), (-4.0, 1.0), (1.0, 1.0)] {
                p.rect_stroke(Rect::from_min_size(c + Vec2::new(dx, dy), Vec2::splat(3.5)), 0.0, Stroke::new(1.0, theme::hex(ink)), StrokeKind::Middle);
            }
        } else {
            for dy in [-3.5, 0.0, 3.5] {
                line(&p, c + Vec2::new(-4.5, dy), c + Vec2::new(4.5, dy), 1.2, ink);
            }
        }
        if response.clicked() {
            s.project.grid = grid;
        }
        right -= 24.0;
    }
    let high = crate::touch::small::pick(ui.spacing().interact_size.y, 22.0);
    let combo = Rect::from_min_size(Pos2::new(right - 56.0, y - high / 2.0), Vec2::new(56.0, high));
    right = combo.left() - 4.0;
    let field = Rect::from_min_max(Pos2::new(rect.left() + 6.0, y - 11.0), Pos2::new(right, y + 11.0));
    let mut inside = field.shrink2(Vec2::new(6.0, 2.0));
    if theme::classic() {
        let field = Rect::from_center_size(field.center(), Vec2::new(field.width(), 20.0));
        theme::field_box(&p, field, false);
        crate::strip::glass(&p, Pos2::new(field.left() + 12.0, field.center().y), theme::two(0, 0x9A9A9A));
        inside.min.x += 16.0;
    } else {
        box_(&p, field, 3, 0x0E0E0E, 0x282828);
    }
    let mut inner = ui.new_child(egui::UiBuilder::new().max_rect(inside).layout(egui::Layout::left_to_right(egui::Align::Center)));
    inner.add(crate::touch::small::level(egui::TextEdit::singleline(&mut s.project.search).frame(egui::Frame::NONE).font(FontId::proportional(11.0)).hint_text("Search project...").desired_width(f32::INFINITY)));
    let mut at = ui.new_child(egui::UiBuilder::new().max_rect(combo).layout(egui::Layout::left_to_right(egui::Align::Center)));
    const FILTERS: [&str; 4] = ["All", "Main", "Footage", "Folders"];
    egui::ComboBox::from_id_salt("project filter").width(52.0).selected_text(RichText::new(FILTERS[s.project.filter.min(3)]).size(10.0)).show_ui(&mut at, |ui| {
        for (k, name) in FILTERS.iter().enumerate() {
            ui.selectable_value(&mut s.project.filter, k, *name);
        }
    });
}

/// The name column's width, the others taking the rest from the right.
fn columns(rect: Rect) -> (f32, f32) {
    let info = rect.right() - INFO_WIDTH;
    (info - TYPE_WIDTH, info)
}

fn header(ui: &mut egui::Ui) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 22.0), Sense::hover());
    let p = ui.painter();
    p.rect_filled(rect, 0.0, theme::two(0x181818, 0x3B3B3B));
    foot(p, rect, 0x222222);
    let (class, info) = columns(rect);
    for (x, name) in [(rect.left(), "Name"), (class, "Type"), (info, "Info")] {
        p.text(Pos2::new(x + 6.0, rect.center().y), Align2::LEFT_CENTER, name, theme::pick(FontId::proportional(11.0), theme::bold(11.0)), theme::two(0x777777, 0xD8D8D8));
        if x > rect.left() && !theme::classic() {
            line(p, Pos2::new(x - 0.5, rect.top()), Pos2::new(x - 0.5, rect.bottom()), 1.0, 0x222222);
        }
    }
}

enum Do {
    Pick(Focus),
    Open(Focus),
    Fold(usize),
    NewFolder,
    Rename(Focus),
    Delete,
    AddToMain(usize),
    SelectUsing(usize),
    Reveal(usize),
    Reload,
    Original(usize),
    CopyReading(usize),
    Import,
    ReplaceFile(usize),
    GiveToSelected,
    Settings,
    Move(usize, Place),
    /// An instance of the Comp put in the group being edited.
    Instance(Wtf8),
}

/// Where a dragged item is let go in the tree.
#[derive(Clone, Copy, PartialEq)]
enum Place {
    /// Above the Mains: the first of the top level.
    Front,
    /// The end of the top level (let go below the rows).
    End,
    Into(usize),
    Before(usize),
    After(usize),
}

/// The place a drop at height `y` over the row means: a folder takes what is
/// dropped in its middle, a row's halves say above or below.
fn place_at(r: &Row, rect: Rect, y: f32) -> Place {
    let Focus::Asset(i) = r.at else { return Place::Front };
    if r.kind == Kind::Folder {
        if y < rect.top() + 5.0 {
            Place::Before(i)
        } else if y > rect.bottom() - 5.0 {
            Place::After(i)
        } else {
            Place::Into(i)
        }
    } else if y < rect.center().y {
        Place::Before(i)
    } else {
        Place::After(i)
    }
}

fn tree(ui: &mut egui::Ui, s: &mut State, list: &[Row], todo: &mut Vec<Do>) {
    let area = ui.available_rect_before_wrap();
    ui.painter().rect_filled(area, 0.0, theme::two(0x141414, 0x333333));
    if !s.project.grid {
        header(ui);
    }
    let blank = ui.interact(ui.available_rect_before_wrap(), ui.scope_id().with("project blank"), Sense::click());
    blank.held_menu(|ui| {
        if ui.button("New Folder").clicked() {
            todo.push(Do::NewFolder);
            ui.close();
        }
    });
    if blank.double_clicked() {
        todo.push(Do::Import);
    }
    if blank.clicked() {
        todo.push(Do::Pick(Focus::Main));
    }
    let has_targets = !s.targets().is_empty();
    let below_header = ui.available_rect_before_wrap();
    let mut rows_end = below_header.top();
    egui::ScrollArea::vertical().id_salt("project tree").auto_shrink(false).show(ui, |ui| {
        ui.spacing_mut().item_spacing = Vec2::ZERO;
        for r in list {
            let (rect, response) = ui.allocate_exact_size(Vec2::new(ui.available_width(), ROW), Sense::click_and_drag());
            let chosen = s.project.focus.as_ref() == Some(&r.at) || matches!(r.at, Focus::Asset(i) if s.assets_picked.contains(&i));
            let p = ui.painter().clone();
            if chosen {
                p.rect_filled(rect, 0.0, theme::two(0x1A3254, 0x4E4E4E));
            } else if response.hovered() {
                p.rect_filled(rect, 0.0, theme::two(0x1C1C1C, 0x3B3B3B));
            }
            let (class, info) = columns(rect);
            // Grid view: no header, and no arrows at the top level.
            let bare = s.project.grid && r.depth == 0;
            let mut x = rect.left() + 4.0 + 16.0 * r.depth as f32 - if s.project.grid { 10.0 } else { 0.0 };
            if let Some(open) = r.open.filter(|_| !bare) {
                let c = Pos2::new(x + 4.0, rect.center().y);
                let points = if open {
                    vec![c + Vec2::new(-3.5, -2.0), c + Vec2::new(3.5, -2.0), c + Vec2::new(0.0, 2.5)]
                } else {
                    vec![c + Vec2::new(-2.0, -3.5), c + Vec2::new(2.5, 0.0), c + Vec2::new(-2.0, 3.5)]
                };
                p.add(egui::Shape::convex_polygon(points, theme::hex(0x999999), Stroke::NONE));
                if response.clicked() && response.interact_pointer_pos().is_some_and(|at| at.x < x + 10.0) {
                    if let Focus::Asset(i) = r.at {
                        todo.push(Do::Fold(i));
                    }
                }
            }
            x += 10.0;
            kind_icon(&p, Pos2::new(x, rect.center().y - 8.0), r.kind);
            if r.missing {
                p.text(Pos2::new(x + 8.0, rect.center().y), Align2::CENTER_CENTER, "!", theme::bold(12.0), theme::hex(0xFF6B6B));
            }
            let name_at = x + 21.0;
            let name_end = class - 4.0;
            let ink = theme::hex(if r.missing { 0xFF6B6B } else { 0xCCCCCC });
            let renaming = s.project.renaming.as_ref().is_some_and(|(at, _)| *at == r.at);
            if renaming {
                let field = Rect::from_min_max(Pos2::new(name_at, rect.top() + 1.0), Pos2::new(name_end, rect.bottom() - 1.0));
                let mut text_ui = ui.new_child(egui::UiBuilder::new().max_rect(field));
                if let Some((_, typed)) = s.project.renaming.as_mut() {
                    let edit = text_ui.add(egui::TextEdit::singleline(typed).font(FontId::proportional(11.5)).desired_width(field.width()));
                    edit.request_focus();
                    crate::touch::small::whole(&text_ui, &edit, typed);
                    if text_ui.input(|i| i.key_pressed(egui::Key::Enter) || i.key_pressed(egui::Key::Escape)) || edit.clicked_elsewhere() {
                        let escaped = text_ui.input(|i| i.key_pressed(egui::Key::Escape));
                        if let Some((at, typed)) = s.project.renaming.take() {
                            if !escaped {
                                rename(s, &at, typed.trim());
                            }
                        }
                    }
                }
            } else {
                let clip = p.with_clip_rect(Rect::from_min_max(Pos2::new(name_at, rect.top()), Pos2::new(name_end, rect.bottom())));
                clip.text(Pos2::new(name_at, rect.center().y), Align2::LEFT_CENTER, &r.name, FontId::proportional(11.5), ink);
            }
            {
                let quiet = theme::hex(if r.missing { 0xFF6B6B } else { 0x999999 });
                let class_clip = p.with_clip_rect(Rect::from_min_max(Pos2::new(class, rect.top()), Pos2::new(info - 2.0, rect.bottom())));
                class_clip.text(Pos2::new(class + 6.0, rect.center().y), Align2::LEFT_CENTER, r.class, FontId::proportional(11.0), quiet);
                let info_clip = p.with_clip_rect(Rect::from_min_max(Pos2::new(info, rect.top()), rect.right_bottom()));
                info_clip.text(Pos2::new(info + 6.0, rect.center().y), Align2::LEFT_CENTER, &r.info, FontId::proportional(11.0), quiet);
            }
            let response = if r.tip.is_empty() { response } else { response.on_hover_text(&r.tip) };
            rows_end = rows_end.max(rect.bottom());
            if let Focus::Asset(i) = r.at {
                response.dnd_set_drag_payload(AssetDrag(i));
                if response.dragged() {
                    if let Some(at) = ui.input(|i| i.pointer.interact_pos()) {
                        egui::Area::new(egui::Id::unique("asset drag")).order(egui::Order::Tooltip).fixed_pos(at + Vec2::new(12.0, 8.0)).interactable(false).show(ui.ctx(), |ui| {
                            egui::Frame::popup(ui.style()).show(ui, |ui| ui.label(&r.name));
                        });
                    }
                }
            }
            // Something dragged over the row: where it would go, marked; let
            // go, it goes there.
            if let Some(y) = ui.input(|i| i.pointer.interact_pos()).map(|p| p.y) {
                let place = place_at(r, rect, y);
                if response.dnd_hover_payload::<AssetDrag>().is_some_and(|d| r.at != Focus::Asset(d.0)) {
                    let blue = theme::hex(0x3B82F6);
                    match place {
                        Place::Into(_) => {
                            p.rect_stroke(rect.shrink(0.5), 2.0, Stroke::new(1.0, blue), StrokeKind::Inside);
                        }
                        Place::Before(_) | Place::Front => line(&p, rect.left_top() + Vec2::new(0.0, 1.0), rect.right_top() + Vec2::new(0.0, 1.0), 2.0, 0x3B82F6),
                        _ => line(&p, rect.left_bottom() - Vec2::new(0.0, 1.0), rect.right_bottom() - Vec2::new(0.0, 1.0), 2.0, 0x3B82F6),
                    }
                }
                if let Some(drag) = response.dnd_release_payload::<AssetDrag>() {
                    todo.push(Do::Move(drag.0, place));
                }
            }
            if response.double_clicked() {
                todo.push(Do::Open(r.at.clone()));
            } else if response.clicked() {
                todo.push(Do::Pick(r.at.clone()));
            }
            if response.secondary_clicked() && !chosen {
                todo.push(Do::Pick(r.at.clone()));
            }
            let editable = !matches!(r.at, Focus::Main);
            let sequence = matches!(r.at, Focus::Asset(i) if wavy_media::sequence::is_image_sequence_name(&asset_path(s, i)));
            response.held_menu(|ui| {
                let mut act = |ui: &mut egui::Ui, text: &str, what: Do| {
                    if ui.button(text).clicked() {
                        todo.push(what);
                        ui.close();
                    }
                };
                act(ui, "New Folder", Do::NewFolder);
                if editable {
                    act(ui, "Rename", Do::Rename(r.at.clone()));
                    act(ui, "Delete", Do::Delete);
                }
                if let Focus::Group(id) = &r.at {
                    ui.separator();
                    act(ui, "Create Instance", Do::Instance(id.clone()));
                }
                if let Focus::Asset(i) = r.at {
                    match r.kind {
                        Kind::Data => {
                            ui.separator();
                            act(ui, "Copy Expression That Reads It", Do::CopyReading(i));
                            act(ui, "Replace Footage File\u{2026}", Do::ReplaceFile(i));
                            act(ui, "Edit Original", Do::Original(i));
                            act(ui, REVEAL, Do::Reveal(i));
                        }
                        Kind::Folder => {}
                        _ => {
                            ui.separator();
                            act(ui, "Add to Main", Do::AddToMain(i));
                            ui.add_enabled_ui(has_targets, |ui| act(ui, "Replace Source of Selected Layers", Do::GiveToSelected));
                            act(ui, "Replace Footage File\u{2026}", Do::ReplaceFile(i));
                            act(ui, "Reload Footage", Do::Reload);
                            if sequence {
                                act(ui, "Footage Settings\u{2026}", Do::Settings);
                            }
                            act(ui, "Edit Original", Do::Original(i));
                            act(ui, "Select Layers Using It", Do::SelectUsing(i));
                            act(ui, REVEAL, Do::Reveal(i));
                        }
                    }
                }
            });
        }
    });
    // Let go below the rows: the end of the top level.
    let below = Rect::from_min_max(Pos2::new(below_header.left(), rows_end), below_header.max);
    if let Some(at) = ui.input(|i| i.pointer.interact_pos()) {
        if below.contains(at) && ui.input(|i| i.pointer.any_released()) {
            if let Some(drag) = egui::DragAndDrop::take_payload::<AssetDrag>(ui.ctx()) {
                todo.push(Do::Move(drag.0, Place::End));
            }
        }
    }
    // Files from outside held over the tree (the Qt program's overlay).
    if ui.input(|i| !i.raw.hovered_files.is_empty()) {
        if crate::timeline::system_pointer(ui.ctx()).is_some_and(|at| area.contains(at)) {
            let r = area.shrink(6.0);
            let p = ui.painter();
            p.rect_filled(r, 4.0, Color32::from_rgba_unmultiplied(59, 130, 246, 25));
            let edge = Stroke::new(1.0, theme::hex(0x3B82F6));
            for (a, b) in [(r.left_top(), r.right_top()), (r.right_top(), r.right_bottom()), (r.right_bottom(), r.left_bottom()), (r.left_bottom(), r.left_top())] {
                p.extend(egui::Shape::dashed_line(&[a, b], edge, 4.0, 3.0));
            }
            p.text(r.center(), Align2::CENTER_CENTER, "Drop media here to import", theme::bold(14.5), theme::hex(0x75B2FF));
        }
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(60));
    }
}

/// A footage item dragged out of the Project panel (onto the Timeline).
pub struct AssetDrag(pub usize);

fn asset_path(s: &State, i: usize) -> String {
    s.scene.assets.get(i).and_then(Json::as_object).map(|o| text(o, "path")).unwrap_or_default()
}

fn rename(s: &mut State, at: &Focus, name: &str) {
    match at {
        Focus::Main => {}
        Focus::Group(id) => {
            let name = if name.is_empty() { "Group" } else { name };
            let id = id.clone();
            let found = s.scene.layers.iter().position(|l| l.id == id);
            if let Some(i) = found.filter(|&i| s.scene.layers[i].name != name) {
                s.change(|scene| {
                    let l = Arc::make_mut(&mut scene.layers[i]);
                    l.name = Wtf8::from(name);
                    l.named_by_hand = true;
                });
            }
        }
        Focus::Asset(i) => {
            let name = if name.is_empty() { "Untitled" } else { name };
            let i = *i;
            let Some(mut object) = s.scene.assets.get(i).and_then(Json::as_object).cloned() else { return };
            if text(&object, "name") == name {
                return;
            }
            object.insert("name", Json::String(Wtf8::from(name)));
            s.change(|scene| scene.assets[i] = Json::Object(object));
        }
    }
}

fn new_folder(s: &mut State) {
    // In the folder selected, or beside the footage selected.
    let parent = match s.project.focus {
        Some(Focus::Asset(i)) => s
            .scene
            .assets
            .get(i)
            .and_then(Json::as_object)
            .map(|o| if text(o, "type") == "folder" { o.text("assetId") } else { o.text("folderId") })
            .unwrap_or_default(),
        _ => Wtf8::new(),
    };
    let mut folder = Object::new();
    folder.insert("type", Json::String(Wtf8::from("folder")));
    folder.insert("name", Json::String(Wtf8::from("New Folder")));
    folder.insert("assetId", Json::String(new_id()));
    folder.insert("folderId", Json::String(parent));
    folder.insert("expanded", Json::Bool(true));
    s.change(|scene| scene.assets.push(Json::Object(folder)));
    let at = s.scene.assets.len() - 1;
    s.project.focus = Some(Focus::Asset(at));
    s.assets_picked = [at].into_iter().collect();
    s.project.renaming = Some((Focus::Asset(at), "New Folder".into()));
}

/// New Composition / Group: an empty group at the top of what is being edited.
fn new_group(s: &mut State) {
    let name = (1..)
        .map(|n| format!("Group {n}"))
        .find(|name| !s.scene.layers.iter().any(|l| l.kind == "group" && l.name == name.as_str()))
        .unwrap_or_default();
    let mut group = Layer::new();
    group.id = new_id();
    group.kind = Wtf8::from("group");
    group.name = Wtf8::from(name.as_str());
    group.text = Wtf8::new();
    group.color = Color { valid: true, alpha: 0, red: 0, green: 0, blue: 0 };
    group.group_id = s.group.clone();
    group.shares_main_view = true;
    group.start = 0.0;
    group.duration = f64::from(s.scene.frames);
    group.source_duration_ms = group.duration * 1000.0 / f64::from(s.scene.fps.max(1));
    s.change(|scene| {
        scene.layers.insert(0, Arc::new(group));
        scene.selected = 0;
    });
    s.chosen = Some(0);
    s.picked.clear();
    s.status = format!("Created {name} in Project.");
}

/// What is selected taken out of the project: footage and folders (with what
/// is in them), or a group with everything in it.
/// Delete and Backspace with the Project panel in use (pressed last, or the
/// pointer on it) take out what is picked there, not the layer.
pub fn keys(ctx: &egui::Context, s: &mut State) {
    let p = &s.project;
    if p.focus.is_none() || p.drawn + 1 < ctx.cumulative_pass_nr() || ctx.egui_wants_keyboard_input() {
        return;
    }
    if !(p.has_focus || ctx.input(|i| i.pointer.hover_pos()).is_some_and(|at| p.rect.is_some_and(|r| r.contains(at)))) {
        return;
    }
    if ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Delete) || i.consume_key(egui::Modifiers::NONE, egui::Key::Backspace)) {
        delete_selection(s);
    }
}

fn delete_selection(s: &mut State) {
    match s.project.focus.clone() {
        Some(Focus::Group(id)) => {
            let Some(i) = s.scene.layers.iter().position(|l| l.id == id && l.kind == "group") else { return };
            s.chosen = Some(i);
            s.picked.clear();
            s.delete();
            s.project.focus = None;
            s.status = "Removed group from Project".into();
        }
        Some(Focus::Asset(focus)) => {
            let mut gone: HashSet<usize> = s.assets_picked.iter().copied().chain([focus]).filter(|&i| i < s.scene.assets.len()).collect();
            // What is in the folders taken out goes with them.
            loop {
                let ids: HashSet<String> = gone.iter().filter_map(|&i| s.scene.assets[i].as_object()).filter(|o| text(o, "type") == "folder").map(|o| text(o, "assetId")).collect();
                let more: Vec<usize> = (0..s.scene.assets.len()).filter(|i| !gone.contains(i) && s.scene.assets[*i].as_object().is_some_and(|o| ids.contains(&text(o, "folderId")))).collect();
                if more.is_empty() {
                    break;
                }
                gone.extend(more);
            }
            if gone.is_empty() {
                return;
            }
            let n = gone.len();
            s.change(|scene| {
                let mut k = 0;
                scene.assets.retain(|_| {
                    k += 1;
                    !gone.contains(&(k - 1))
                });
            });
            s.assets_picked.clear();
            s.project.focus = None;
            s.status = if n == 1 { "Removed from Project Files".into() } else { format!("Removed {n} Project items") };
        }
        _ => {}
    }
}

fn select_using(s: &mut State, i: usize) {
    let path = asset_path(s, i);
    let using: Vec<usize> = (0..s.scene.layers.len()).filter(|&k| !path.is_empty() && s.scene.layers[k].path.to_string() == path).collect();
    match using.first() {
        Some(&first) => {
            s.group = s.scene.layers[first].group_id.clone();
            s.chosen = Some(first);
            s.picked = using.iter().copied().filter(|&k| s.scene.layers[k].group_id == s.group).collect();
            s.status = format!("{} layer{} use it.", using.len(), if using.len() == 1 { "" } else { "s" });
        }
        None => s.status = "No layer uses it.".into(),
    }
}

fn reading_expression(s: &State, i: usize) -> String {
    s.scene.assets.get(i).and_then(Json::as_object).map(reading_of).unwrap_or_default()
}

/// dataReadingExpression: how an expression reads a data item.
fn reading_of(o: &Object) -> String {
    let name = text(o, "name").replace('\\', "\\\\").replace('"', "\\\"");
    let json = Path::new(&text(o, "path")).extension().is_some_and(|e| e.eq_ignore_ascii_case("json"));
    format!("footage(\"{name}\"){}", if json { ".sourceData" } else { ".dataValue([0, 0])" })
}

/// The line along a bar's foot, `v` its colour in Dark.
fn foot(p: &egui::Painter, bar: Rect, v: u32) {
    let y = bar.bottom() - 0.5;
    p.line_segment([Pos2::new(bar.left(), y), Pos2::new(bar.right(), y)], Stroke::new(1.0, theme::two(v, 0x232323)));
}

fn bar_button(ui: &mut egui::Ui, p: &egui::Painter, at: Pos2, id: &str, tip: &str) -> (Rect, egui::Response) {
    let r = Rect::from_min_size(at, Vec2::new(24.0, 22.0));
    let response = ui.interact(r, ui.scope_id().with(id), Sense::click()).on_hover_text(tip);
    if theme::classic() {
        theme::button_face(p, r.shrink2(Vec2::new(0.0, 1.0)), theme::Press { on: false, hovered: response.hovered(), down: response.is_pointer_button_down_on() });
    } else if response.hovered() {
        box_(p, r, 3, 0x282828, 0x383838);
    }
    (r, response)
}

fn bottom_bar(ui: &mut egui::Ui, s: &mut State, count: usize, todo: &mut Vec<Do>) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 28.0), Sense::hover());
    let p = ui.painter().clone();
    p.rect_filled(rect, 0.0, theme::two(0x181818, 0x3B3B3B));
    p.line_segment([rect.left_top() + Vec2::new(0.0, 0.5), rect.right_top() + Vec2::new(0.0, 0.5)], Stroke::new(1.0, theme::two(0x242424, 0x232323)));
    let mut x = rect.left() + 6.0;
    let top = rect.top() + 3.0;
    // The icons are drawn on a 16 by 16 square.
    let icon_at = |r: Rect| r.center() - Vec2::splat(8.0);
    let (r, folder) = bar_button(ui, &p, Pos2::new(x, top), "new folder", "New Folder");
    let o = icon_at(r);
    p.rect_stroke(Rect::from_min_size(o + Vec2::new(1.0, 4.0), Vec2::new(10.0, 10.0)), 1.5, Stroke::new(1.2, theme::hex(0xCCCCCC)), StrokeKind::Middle);
    p.rect_filled(Rect::from_min_size(o + Vec2::new(1.0, 2.0), Vec2::new(5.0, 3.0)), 0.0, theme::hex(0xCCCCCC));
    line(&p, o + Vec2::new(13.0, 7.0), o + Vec2::new(13.0, 13.0), 1.5, 0x3B82F6);
    line(&p, o + Vec2::new(10.0, 10.0), o + Vec2::new(16.0, 10.0), 1.5, 0x3B82F6);
    x += 28.0;
    let (r, group) = bar_button(ui, &p, Pos2::new(x, top), "new comp", "New Composition / Group");
    let o = icon_at(r);
    box_(&p, Rect::from_min_size(o + Vec2::new(1.0, 3.0), Vec2::new(10.0, 10.0)), 2, 0x1B4B99, 0x75B2FF);
    line(&p, o + Vec2::new(3.0, 4.0), o + Vec2::new(5.0, 6.0), 1.0, 0xEAEAEA);
    line(&p, o + Vec2::new(7.0, 4.0), o + Vec2::new(9.0, 6.0), 1.0, 0xEAEAEA);
    line(&p, o + Vec2::new(13.0, 7.0), o + Vec2::new(13.0, 13.0), 1.5, 0x3B82F6);
    line(&p, o + Vec2::new(10.0, 10.0), o + Vec2::new(16.0, 10.0), 1.5, 0x3B82F6);
    x += 28.0;
    let (r, import) = bar_button(ui, &p, Pos2::new(x, top), "import", "Import Media...");
    let o = icon_at(r);
    for (a, b) in [((2.0, 9.0), (2.0, 14.0)), ((2.0, 14.0), (14.0, 14.0)), ((14.0, 14.0), (14.0, 9.0))] {
        line(&p, o + Vec2::new(a.0, a.1), o + Vec2::new(b.0, b.1), 1.2, 0xCCCCCC);
    }
    for (a, b) in [((8.0, 2.0), (8.0, 10.0)), ((5.0, 7.0), (8.0, 10.0)), ((11.0, 7.0), (8.0, 10.0))] {
        line(&p, o + Vec2::new(a.0, a.1), o + Vec2::new(b.0, b.1), 1.5, 0x3B82F6);
    }
    x += 28.0;
    let label = format!("{} bpc", s.scene.processing_depth);
    let width = p.layout_no_wrap(label.clone(), FontId::proportional(10.0), Color32::WHITE).size().x + 10.0;
    let r = Rect::from_min_size(Pos2::new(x, top), Vec2::new(width, 22.0));
    let depth = ui.interact(r, ui.scope_id().with("depth"), Sense::click()).on_hover_text("Color depth of the whole project: the preview, the timeline's frames and every render work at it.\nClick: Project Settings \u{00b7} Alt+click: 8 \u{2192} 16 \u{2192} 32 bpc");
    if theme::classic() {
        theme::button_face(&p, r.shrink2(Vec2::new(0.0, 1.0)), theme::Press { on: false, hovered: depth.hovered(), down: depth.is_pointer_button_down_on() });
    } else if depth.hovered() {
        box_(&p, r, 3, 0x282828, 0x383838);
    }
    p.text(r.center(), Align2::CENTER_CENTER, label, FontId::proportional(10.0), theme::hex(0xAAB4C8));
    let (r, delete) = bar_button(ui, &p, Pos2::new(rect.right() - 30.0, top), "delete", "Delete Selected");
    let o = icon_at(r);
    p.rect_stroke(Rect::from_min_size(o + Vec2::new(3.0, 5.0), Vec2::new(10.0, 10.0)), 1.0, Stroke::new(1.2, theme::hex(0xAAAAAA)), StrokeKind::Middle);
    for (a, b) in [((1.0, 4.0), (15.0, 4.0)), ((6.0, 2.0), (10.0, 2.0)), ((6.0, 7.0), (6.0, 12.0)), ((10.0, 7.0), (10.0, 12.0))] {
        line(&p, o + Vec2::new(a.0, a.1), o + Vec2::new(b.0, b.1), 1.2, 0xAAAAAA);
    }
    p.text(Pos2::new(r.left() - 8.0, rect.center().y), Align2::RIGHT_CENTER, format!("{count} Items"), FontId::proportional(10.0), theme::hex(0x666666));
    if folder.clicked() {
        todo.push(Do::NewFolder);
    }
    if group.clicked() {
        new_group(s);
    }
    if import.clicked() {
        todo.push(Do::Import);
    }
    if depth.clicked() {
        if ui.input(|i| i.modifiers.alt) {
            let next = match s.scene.processing_depth {
                8 => 16,
                16 => 32,
                _ => 8,
            };
            s.change(|scene| scene.processing_depth = next);
            s.status = format!("The project now works at {next} bpc: preview, timeline and renders.");
        } else {
            crate::filetools::open_project_settings(s);
        }
    }
    if delete.clicked() {
        todo.push(Do::Delete);
    }
}

pub fn show(ui: &mut egui::Ui, s: &mut State) {
    ui.spacing_mut().item_spacing = Vec2::ZERO;
    ui.add_space(4.0);
    if let Some(Focus::Asset(i)) = s.project.focus {
        if i >= s.scene.assets.len() {
            s.project.focus = None;
        }
    }
    inspector(ui, s);
    search_bar(ui, s);
    let all = rows(s);
    // Every item, in shut folders too.
    let count = all.len();
    let list = filtered(all, &s.project.search, s.project.filter);
    let mut todo = Vec::new();
    // The tree above the bar of buttons, which stays at the foot.
    let tree_area = {
        let mut r = ui.available_rect_before_wrap();
        r.max.y = (r.max.y - 28.0).max(r.min.y);
        r
    };
    let mut inside = ui.new_child(egui::UiBuilder::new().max_rect(tree_area).id_salt("project list"));
    inside.set_clip_rect(tree_area.intersect(ui.clip_rect()));
    inside.spacing_mut().item_spacing = Vec2::ZERO;
    tree(&mut inside, s, &list, &mut todo);
    ui.advance_cursor_after_rect(tree_area);
    bottom_bar(ui, s, count, &mut todo);
    // Where the panel is, and whether it is what was pressed last: its Delete
    // key is taken before the layer's (keys, below).
    let panel = ui.max_rect();
    s.project.rect = Some(panel);
    s.project.drawn = ui.ctx().cumulative_pass_nr();
    if let Some(at) = ui.input(|i| i.pointer.any_pressed().then(|| i.pointer.interact_pos()).flatten()) {
        s.project.has_focus = panel.contains(at);
    }
    let modifiers = ui.input(|i| i.modifiers);
    for what in todo {
        match what {
            Do::Pick(at) => {
                match at {
                    Focus::Asset(i) if modifiers.command => {
                        if !s.assets_picked.remove(&i) {
                            s.assets_picked.insert(i);
                        }
                    }
                    Focus::Asset(i) => s.assets_picked = [i].into_iter().collect(),
                    _ => s.assets_picked.clear(),
                }
                s.project.focus = Some(at);
            }
            Do::Open(at) => match at {
                Focus::Main => s.leave_group(Wtf8::new()),
                Focus::Group(id) => {
                    if let Some(i) = s.scene.layers.iter().position(|l| l.id == id && l.kind == "group") {
                        s.open_group(i);
                    }
                }
                Focus::Asset(i) => {
                    let folder = s.scene.assets.get(i).and_then(Json::as_object).is_some_and(|o| text(o, "type") == "folder");
                    if folder {
                        fold(s, i);
                    } else {
                        crate::import::add_asset(s, i, 0.0);
                    }
                }
            },
            Do::Fold(i) => fold(s, i),
            Do::NewFolder => new_folder(s),
            Do::Rename(at) => {
                let name = match &at {
                    Focus::Group(id) => s.scene.layers.iter().find(|l| l.id == *id).map(|l| l.name.to_string()),
                    Focus::Asset(i) => s.scene.assets.get(*i).and_then(Json::as_object).map(|o| text(o, "name")),
                    Focus::Main => None,
                };
                if let Some(name) = name {
                    s.project.renaming = Some((at, name));
                }
            }
            Do::Delete => delete_selection(s),
            Do::AddToMain(i) => crate::import::add_asset(s, i, 0.0),
            Do::SelectUsing(i) => select_using(s, i),
            Do::Reveal(i) => {
                wavy_script::places::reveal(Path::new(&asset_path(s, i)));
            }
            Do::Reload => crate::commands::reload_footage(s),
            Do::ReplaceFile(i) => crate::projtools::ask_replacement(s, i),
            Do::GiveToSelected => crate::projtools::replace_source(s),
            Do::Settings => crate::sequences::open_settings(s),
            Do::Move(from, place) => move_asset(s, from, place),
            Do::Original(i) => {
                let path = asset_path(s, i);
                if Path::new(&path).exists() {
                    wavy_script::places::open(Path::new(&path));
                }
            }
            Do::CopyReading(i) => {
                let reading = reading_expression(s, i);
                ui.ctx().copy_text(reading.clone());
                s.status = format!("Copied {reading}: paste it into an expression.");
            }
            Do::Import => s.import_dialog(),
            Do::Instance(id) => {
                if let Some(t) = s.scene.layers.iter().position(|l| l.id == id) {
                    crate::essential::create_instance(s, t, None);
                }
            }
        }
    }
}

/// syncProjectStructure: an item dragged to a new place in the tree, the
/// footage listed in the tree's order after it. A change to the project's
/// filing, not an undo step, as in the Qt program.
fn move_asset(s: &mut State, from: usize, place: Place) {
    let assets = &s.scene.assets;
    let n = assets.len();
    let target = match place {
        Place::Into(y) | Place::Before(y) | Place::After(y) => Some(y),
        _ => None,
    };
    if from >= n || target.is_some_and(|y| y >= n || y == from) {
        return;
    }
    let field = |i: usize, key: &str| assets[i].as_object().map(|o| text(o, key)).unwrap_or_default();
    let is_folder = |i: usize| field(i, "type") == "folder";
    let folders: HashMap<String, usize> = (0..n).filter(|&i| is_folder(i)).map(|i| (field(i, "assetId"), i)).collect();
    let mut parent: Vec<String> = (0..n).map(|i| Some(field(i, "folderId")).filter(|p| folders.contains_key(p)).unwrap_or_default()).collect();
    let into = match place {
        Place::Into(f) if is_folder(f) => field(f, "assetId"),
        Place::Into(_) => return,
        Place::Before(y) | Place::After(y) => parent[y].clone(),
        Place::Front | Place::End => String::new(),
    };
    // A folder never goes into itself or what it holds.
    if is_folder(from) {
        let own = field(from, "assetId");
        let mut at = into.clone();
        for _ in 0..=n {
            if at == own {
                return;
            }
            match folders.get(&at) {
                Some(&f) => at = parent[f].clone(),
                None => break,
            }
        }
    }
    // Each folder's items in the tree's order: folders first.
    let mut children: HashMap<String, Vec<usize>> = HashMap::new();
    for (i, p) in parent.iter().enumerate() {
        children.entry(p.clone()).or_default().push(i);
    }
    for list in children.values_mut() {
        list.sort_by_key(|&i| usize::from(!is_folder(i)));
    }
    if let Some(list) = children.get_mut(&parent[from]) {
        list.retain(|&i| i != from);
    }
    let list = children.entry(into.clone()).or_default();
    let found = |y: usize| list.iter().position(|&i| i == y);
    let at = match place {
        Place::Front => 0,
        Place::Before(y) => found(y).unwrap_or(list.len()),
        Place::After(y) => found(y).map_or(list.len(), |k| k + 1),
        Place::Into(_) | Place::End => list.len(),
    };
    list.insert(at, from);
    parent[from] = into;
    // The tree walked from the top: the order the footage is kept in.
    let mut order = Vec::with_capacity(n);
    let mut seen = vec![false; n];
    let mut stack: Vec<usize> = children.get("").map(|l| l.iter().rev().copied().collect()).unwrap_or_default();
    while let Some(i) = stack.pop() {
        if std::mem::replace(&mut seen[i], true) {
            continue;
        }
        order.push(i);
        if is_folder(i) {
            if let Some(kids) = children.get(&field(i, "assetId")) {
                stack.extend(kids.iter().rev().copied());
            }
        }
    }
    order.extend((0..n).filter(|&i| !seen[i]));
    let moved: Vec<Json> = order
        .iter()
        .map(|&i| {
            let mut v = assets[i].clone();
            if let Json::Object(o) = &mut v {
                o.insert("folderId", Json::String(Wtf8::from(parent[i].as_str())));
            }
            v
        })
        .collect();
    let new_at = |old: usize| order.iter().position(|&i| i == old);
    let focus = match s.project.focus {
        Some(Focus::Asset(i)) => new_at(i).map(Focus::Asset),
        ref other => other.clone(),
    };
    let picked = s.assets_picked.iter().filter_map(|&i| new_at(i)).collect();
    s.scene.assets = moved;
    s.project.focus = focus;
    s.assets_picked = picked;
    s.dirty = true;
}

fn fold(s: &mut State, i: usize) {
    let Some(Json::Object(o)) = s.scene.assets.get_mut(i) else { return };
    let open = o.bool_or("expanded", true);
    o.insert("expanded", Json::Bool(!open));
    s.dirty = true;
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Items dragged in the tree: into a folder, above another, a folder never
    /// into itself; the selection follows.
    #[test]
    fn items_move_in_the_tree() {
        let mut s = State::for_tests();
        let asset = |kind: &str, id: &str, folder: &str| {
            let mut o = Object::new();
            for (k, v) in [("type", kind), ("assetId", id), ("name", id), ("folderId", folder)] {
                o.insert(k, Json::String(Wtf8::from(v)));
            }
            Json::Object(o)
        };
        s.scene.assets = vec![asset("image", "a", ""), asset("folder", "f", ""), asset("image", "b", "f"), asset("folder", "g", "f"), asset("image", "c", "")];
        let tree = |s: &State| s.scene.assets.iter().filter_map(Json::as_object).map(|o| format!("{}{}{}", text(o, "assetId"), if text(o, "folderId").is_empty() { "" } else { "<" }, text(o, "folderId"))).collect::<Vec<_>>().join(" ");
        s.project.focus = Some(Focus::Asset(4));
        s.assets_picked = [4].into_iter().collect();
        move_asset(&mut s, 4, Place::Into(1));
        assert_eq!(tree(&s), "f g<f b<f c<f a");
        assert!(s.project.focus == Some(Focus::Asset(3)) && s.assets_picked.contains(&3));
        // The folder into what it holds: nothing.
        move_asset(&mut s, 0, Place::Into(1));
        assert_eq!(tree(&s), "f g<f b<f c<f a");
        move_asset(&mut s, 4, Place::Before(2));
        assert_eq!(tree(&s), "f g<f a<f b<f c<f");
        move_asset(&mut s, 2, Place::End);
        assert_eq!(tree(&s), "f g<f b<f c<f a");
        // Search looks into the shut folder and opens it.
        for o in s.scene.assets.iter_mut() {
            if let Json::Object(o) = o {
                o.insert("expanded", Json::Bool(false));
            }
        }
        let names = |rows: Vec<Row>| rows.iter().map(|r| r.name.clone()).collect::<Vec<_>>().join(" ");
        assert_eq!(names(filtered(rows(&mut s), "", 0)), "f a");
        assert_eq!(names(filtered(rows(&mut s), "b", 0)), "f b");
        assert_eq!(names(filtered(rows(&mut s), "", 3)), "f", "a type filter opens nothing");
    }

    /// The inspector's look into a movie written here: its rate, length and
    /// first picture.
    #[cfg(any(windows, target_vendor = "apple", target_os = "android"))]
    #[test]
    fn a_movie_looked_into() {
        let path = std::env::temp_dir().join(format!("wavy-probe-{}.mp4", std::process::id()));
        let file = path.to_string_lossy().into_owned();
        let mut media = wavy_media::native::Media::new().expect("Media Foundation");
        media.begin_movie(&file, 320, 180, 25, 2_000_000, false).expect("writer");
        let red: Vec<u8> = [0u8, 0, 255, 255].repeat(320 * 180);
        for f in 0..50 {
            media.write_frame(&red, 320, 180, f, 25).expect("frame");
        }
        media.finish_movie().expect("written");
        drop(media);
        let found = probe(&Asked { path: file.clone(), kind: "video".into(), badge: "MP4".into(), fps: 30.0 });
        let _ = std::fs::remove_file(&path);
        assert_eq!(found.meta, "MP4 \u{00b7} 25 fps");
        assert!(found.duration.starts_with("00:02:"), "{}", found.duration);
        let picture = found.picture.expect("first frame");
        let c = picture.pixels[picture.pixels.len() / 2];
        assert!(c.r() > 180 && c.g() < 60 && c.b() < 60, "{c:?}");
    }
}
