//! Numbered runs of pictures: File > Import Image Sequence, and Footage >
//! Footage Settings (the rate a run plays at).

use crate::modal::ShowModal as _;
use std::path::Path;
use std::sync::Arc;

use eframe::egui;
use wavy_core::keys::Key;
use wavy_core::project::{slot, Json, Layer, Scene, Wtf8};
use wavy_media::sequence::{image_sequence_files, image_sequence_of, parse_image_sequence};

use crate::app::State;
use crate::dialogs::{Ask, Then};

/// footageKey: a path's spelling made one.
fn footage_key(path: &str) -> String {
    path.replace('\\', "/").trim_end_matches('/').to_lowercase()
}

fn file_name(path: &str) -> String {
    Path::new(path).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

fn rate_of(value: Option<&Json>) -> f64 {
    value.map_or(0.0, |v| v.to_double(0.0))
}

/// The layer a run of pictures comes in as, at its own rate (after a bar) or
/// the Main's: video footage read picture by picture, with no sound. Or why
/// not.
pub fn run_layer(scene: &Scene, path: &str) -> Result<Layer, String> {
    let run = parse_image_sequence(path).ok_or_else(|| "not a run of pictures".to_string())?;
    let name = file_name(&run.name());
    let there = image_sequence_files(path);
    let Some(first) = there.first() else { return Err(format!("{name}: none of its pictures are there.")) };
    if !wavy_media::images::can_read_image_file(first) {
        let kind = Path::new(first).extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
        return Err(format!("{name}: {}", wavy_media::images::unreadable_picture_reason(&kind)));
    }
    let main_fps = f64::from(scene.fps.max(1));
    let fps = if run.fps > 0.0 { run.fps } else { main_fps };
    let mut l = Layer::default();
    l.name = Wtf8::from(name.as_str());
    l.kind = Wtf8::from("video");
    l.path = Wtf8::from(run.name().as_str());
    l.extra.insert("footageFps", Json::Double(fps));
    l.source_duration_ms = run.count() as f64 * 1000.0 / fps;
    l.duration = (run.count() as f64 * main_fps / fps - 1e-6).ceil().max(1.0);
    l.pending_video_duration = false;
    l.audio_enabled = false;
    l.p[slot::POSITION_X].base = f64::from(scene.width) / 2.0;
    l.p[slot::POSITION_Y].base = f64::from(scene.height) / 2.0;
    Ok(l)
}

/// File > Import Image Sequence: any picture of a numbered run brings the
/// whole run as one footage, at the rate asked for.
pub fn import(s: &mut State) {
    let pictures = wavy_media::images::import_image_suffixes();
    let picked = rfd::FileDialog::new().set_title("Import Image Sequence").add_filter("Pictures", &pictures).add_filter("All files", &["*"]).pick_file();
    let Some(file) = picked else { return };
    let text = file.to_string_lossy().replace('\\', "/");
    let Some((run, count)) = image_sequence_of(&text) else {
        s.dialogs.told = Some((
            "Import Image Sequence".into(),
            format!("{} is not one of a numbered run of pictures (name_0001.png, name_0002.png and on). File > Import Image / Video brings it in as a picture.", file_name(&text)),
        ));
        return;
    };
    let kept = wavy_script::settings::app_get("sequence", "fps").num();
    let fps = if kept.is_finite() && kept >= 1.0 { kept } else { f64::from(s.scene.fps.max(1)) };
    let label = format!("{}: {count} pictures. Frame rate (fps)", file_name(&run));
    s.dialogs.ask = Some(Ask::new("Import Image Sequence", &label, &shown(fps), Then::SequenceRate { run, pictures: count }));
}

/// A rate as `%.6g` writes it.
fn shown(rate: f64) -> String {
    let text = format!("{rate:.3}");
    text.trim_end_matches('0').trim_end_matches('.').to_string()
}

/// Import Image Sequence's answer.
pub fn rate_chosen(s: &mut State, run: &str, pictures: usize, text: &str) {
    let Ok(fps) = text.trim().trim_end_matches("fps").trim().replace(',', ".").parse::<f64>() else {
        s.status = "Type a frame rate, from 1 to 1000.".into();
        return;
    };
    let fps = fps.clamp(1.0, 1000.0);
    wavy_script::settings::app_set("sequence", "fps", &wavy_script::V::from(fps.to_string()));
    if crate::import::import_paths(s, &[std::path::PathBuf::from(format!("{run}|{fps}"))]) == 0 {
        return;
    }
    s.status = format!("{}: {pictures} pictures at {} fps, in Project Files. Double-click it, or drag it onto the Timeline, to put it in the Main.", file_name(run), shown(fps));
}

/// retimeImageSequence: every layer and Project item of the run `path` now
/// reading `now` at `fps` (0 keeps each one's rate), each starting on the
/// picture it did. How many layers changed.
pub fn retime(scene: &mut Scene, path: &str, now: &str, fps: f64) -> usize {
    let (Some(was), Some(is)) = (parse_image_sequence(path), parse_image_sequence(now)) else { return 0 };
    let key = footage_key(path);
    let (old_name, new_name) = (file_name(&was.name()), file_name(&is.name()));
    let main_fps = f64::from(scene.fps.max(1));
    let mut changed = 0;
    for l in &mut scene.layers {
        if l.kind != "video" || footage_key(&l.path.to_string()) != key {
            continue;
        }
        let l = Arc::make_mut(l);
        let kept = rate_of(l.extra.get("footageFps"));
        let before = if kept > 0.0 { kept } else { 30.0 };
        let after = if fps > 0.0 { fps } else { before };
        // The picture it starts on, and whether it ran to the run's last.
        let first_picture = was.first as f64 + l.source_offset_ms / 1000.0 * before;
        let to_the_end = l.source_duration_ms <= 0.0 || l.source_offset_ms + l.duration * 1000.0 / main_fps >= l.source_duration_ms - 500.0 / main_fps;
        l.path = Wtf8::from(is.name().as_str());
        if !l.named_by_hand && l.name == old_name.as_str() {
            l.name = Wtf8::from(new_name.as_str());
        }
        l.extra.insert("footageFps", Json::Double(after));
        l.source_duration_ms = is.count() as f64 * 1000.0 / after;
        l.source_offset_ms = ((first_picture - is.first as f64) / after * 1000.0).max(0.0);
        if l.time_remap {
            // Its curve says seconds into the run: the same pictures at the
            // new rate.
            let same = |seconds: f64| (was.first as f64 + seconds * before - is.first as f64) / after;
            let remap = &mut l.p[slot::TIME_REMAP];
            remap.base = same(remap.base);
            let keys: Vec<Key> = remap.keys.keys().iter().map(|k| Key { value: same(k.value), ..k.clone() }).collect();
            remap.keys = wavy_core::project::KeyList::from_keys(&keys);
        } else {
            let most = ((l.source_duration_ms - l.source_offset_ms) * main_fps / 1000.0 - 1e-6).ceil().max(1.0);
            l.duration = if to_the_end { most } else { l.duration.min(most) };
        }
        changed += 1;
    }
    for asset in &mut scene.assets {
        let Json::Object(o) = asset else { continue };
        if o.text("type") != "video" || footage_key(&o.text("path").to_string()) != key {
            continue;
        }
        let kept = rate_of(o.get("footageFps"));
        let before = if kept > 0.0 { kept } else { 30.0 };
        let after = if fps > 0.0 { fps } else { before };
        o.insert("path", Json::String(Wtf8::from(is.name().as_str())));
        if o.text("name") == old_name.as_str() {
            o.insert("name", Json::String(Wtf8::from(new_name.as_str())));
        }
        o.insert("footageFps", Json::Double(after));
        o.insert("sourceDurationMs", Json::Double(is.count() as f64 * 1000.0 / after));
        o.insert("duration", Json::Double((is.count() as f64 * main_fps / after - 1e-6).ceil().max(1.0)));
    }
    changed
}

/// footageSettingsCore: the run `path` played at `fps`, as one step; false
/// when nothing changes.
pub fn set_rate(s: &mut State, path: &str, fps: f64) -> bool {
    if parse_image_sequence(path).is_none() || !(fps > 0.0) || fps > 1000.0 {
        return false;
    }
    let key = footage_key(path);
    let differs = |rate: f64| ((if rate > 0.0 { rate } else { 30.0 }) - fps).abs() > 1e-9;
    let layers = s.scene.layers.iter().filter(|l| l.kind == "video" && footage_key(&l.path.to_string()) == key);
    let assets = s.scene.assets.iter().filter_map(Json::as_object).filter(|o| o.text("type") == "video" && footage_key(&o.text("path").to_string()) == key);
    let change = layers.map(|l| rate_of(l.extra.get("footageFps"))).chain(assets.map(|o| rate_of(o.get("footageFps")))).any(differs);
    if !change {
        return false;
    }
    s.change(|scene| {
        retime(scene, path, path, fps);
    });
    true
}

/// Footage Settings' dialog as it is open.
#[derive(Clone)]
pub struct Settings {
    path: String,
    rate: f64,
    count: i64,
    there: usize,
}

/// File > Footage > Footage Settings: of the selected footage layer, else
/// the Project panel's chosen item.
pub fn open_settings(s: &mut State) {
    let mut path = s
        .targets()
        .into_iter()
        .filter_map(|i| s.scene.layers.get(i))
        .find(|l| l.kind == "video" && !l.path.is_empty())
        .map_or_else(String::new, |l| l.path.to_string());
    if path.is_empty() {
        path = s
            .assets_picked
            .iter()
            .filter_map(|&i| s.scene.assets.get(i).and_then(Json::as_object))
            .find(|o| o.text("type") == "video")
            .map_or_else(String::new, |o| o.text("path").to_string());
    }
    let Some(run) = parse_image_sequence(&path) else {
        let said = if path.is_empty() {
            "Select a footage layer, or its item in the Project panel.".to_string()
        } else {
            format!("{} plays at the rate it was made at. A numbered run of pictures (File > Import Image Sequence) plays at the rate set here.", file_name(&path))
        };
        s.dialogs.told = Some(("Footage Settings".into(), said));
        return;
    };
    let key = footage_key(&path);
    let layers = s.scene.layers.iter().filter(|l| l.kind == "video" && footage_key(&l.path.to_string()) == key).map(|l| rate_of(l.extra.get("footageFps")));
    let assets = s.scene.assets.iter().filter_map(Json::as_object).filter(|o| footage_key(&o.text("path").to_string()) == key).map(|o| rate_of(o.get("footageFps")));
    let rate = layers.chain(assets).find(|r| *r > 0.0).unwrap_or_else(|| f64::from(s.scene.fps.max(1)));
    let there = image_sequence_files(&path).len();
    s.dialogs.footage = Some(Settings { path, rate, count: run.count(), there });
}

pub fn show(ctx: &egui::Context, s: &mut State) {
    let Some(mut d) = s.dialogs.footage.take() else { return };
    let main_fps = f64::from(s.scene.fps.max(1));
    let mut open = true;
    let mut answer = None;
    egui::Window::new("Footage Settings").collapsible(false).resizable(false).open(&mut open).show_modal(ctx, |ui| {
        egui::Grid::new("footage settings").num_columns(2).spacing([12.0, 6.0]).show(ui, |ui| {
            ui.label("Footage");
            ui.label(file_name(&d.path));
            ui.end_row();
            ui.label("Pictures");
            ui.label(if d.there as i64 == d.count { d.count.to_string() } else { format!("{} ({} of them there)", d.count, d.there) });
            ui.end_row();
            ui.label("Frame rate");
            ui.add(crate::params::DialogNumber::new(&mut d.rate).range(1.0..=1000.0).max_decimals(3).suffix(" fps"));
            ui.end_row();
            ui.label("Common rates");
            egui::ComboBox::from_id_salt("footage common").selected_text("Pick one\u{2026}").show_ui(ui, |ui| {
                for r in [23.976, 24.0, 25.0, 29.97, 30.0, 48.0, 50.0, 59.94, 60.0] {
                    if ui.selectable_label(false, format!("{r} fps")).clicked() {
                        d.rate = r;
                    }
                }
            });
            ui.end_row();
            ui.label("Length");
            let seconds = d.count as f64 / d.rate;
            ui.label(format!("{seconds:.2} s: {} frames of the Main", (seconds * main_fps - 1e-6).ceil()));
            ui.end_row();
        });
        ui.set_max_width(380.0);
        ui.label("Every layer and Project item of this footage plays at this rate, each starting on the picture it did.");
        if let Some(ok) = crate::modal::ok_cancel(ui, "OK") {
            answer = Some(ok);
        }
    });
    match answer {
        Some(true) => {
            if set_rate(s, &d.path, d.rate) {
                s.status = format!("{} plays at {} fps. Undo puts the old rate back.", file_name(&d.path), shown(d.rate));
            }
        }
        None if open => s.dialogs.footage = Some(d),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    //! The Qt program's own checks of image sequences (main.cpp).
    use super::*;

    #[test]
    fn a_run_imported_placed_and_retimed() {
        let folder = std::env::temp_dir().join(format!("wavy-run-{}", std::process::id())).join("renders");
        std::fs::create_dir_all(&folder).unwrap();
        let renders = folder.to_string_lossy().replace('\\', "/");
        for k in 1..=24u8 {
            let file = format!("{renders}/shot_{k:04}.png");
            let url = [k * 10, 0, 255 - k * 10, 255].repeat(64 * 36);
            let mut bytes = Vec::new();
            {
                let mut encoder = ::png::Encoder::new(&mut bytes, 64, 36);
                encoder.set_color(::png::ColorType::Rgba);
                encoder.set_depth(::png::BitDepth::Eight);
                encoder.write_header().unwrap().write_image_data(&url).unwrap();
            }
            std::fs::write(file, bytes).unwrap();
        }
        let mut s = State::for_tests();
        s.scene.width = 640;
        s.scene.height = 360;
        s.scene.fps = 30;
        s.scene.frames = 120;
        s.scene.frame = 0.0;
        s.scene.layers.clear();
        s.scene.assets.clear();
        // A folder of a render's pictures comes in as one footage, at the
        // Main's rate.
        assert_eq!(crate::import::import_paths(&mut s, &[folder.clone()]), 1);
        let run = format!("{renders}/shot_[0001-0024].png");
        let item = |s: &State| s.scene.assets[0].as_object().cloned().unwrap();
        assert_eq!((s.scene.assets.len(), item(&s).text("path").to_string(), item(&s).text("type").to_string()), (1, run.clone(), "video".into()));
        assert_eq!(rate_of(item(&s).get("footageFps")), 30.0);
        crate::import::add_asset(&mut s, 0, 0.0);
        let shot = |s: &State| s.scene.layers[0].clone();
        let l = shot(&s);
        assert_eq!((l.kind.to_string(), l.path.to_string(), l.duration), ("video".into(), run.clone(), 24.0));
        assert!((l.source_duration_ms - 800.0).abs() < 0.01);
        assert_eq!(wavy_render::footage_source(&l), format!("{run}|30"));
        // Footage Settings: 12 a second.
        let steps = s.history.steps().0;
        assert!(set_rate(&mut s, &run, 12.0));
        let l = shot(&s);
        assert_eq!((s.history.steps().0, l.duration, rate_of(l.extra.get("footageFps")), rate_of(item(&s).get("footageFps"))), (steps + 1, 60.0, 12.0, 12.0));
        assert!((l.source_duration_ms - 2000.0).abs() < 0.01);
        assert_eq!(wavy_render::footage_source(&l), format!("{run}|12"));
        assert!(!set_rate(&mut s, &run, 12.0) && !set_rate(&mut s, &format!("{renders}/shot_0001.png"), 12.0));
        // Drawn: at frame 5 of the Main the third picture (5 * 12 / 30 = 2).
        #[cfg(any(windows, target_vendor = "apple", target_os = "android"))]
        {
            let mut media = wavy_media::native::Media::new().unwrap();
            let shown = media.video_frame(&wavy_render::footage_source(&l), 5 * 10_000_000 / 30).unwrap();
            assert_eq!((shown.picture.data[2], shown.picture.data[0]), (30, 225));
        }
        s.undo();
        let l = shot(&s);
        assert_eq!((l.duration, rate_of(l.extra.get("footageFps")), rate_of(item(&s).get("footageFps"))), (24.0, 30.0, 30.0));
        // Kept with the project.
        assert!(set_rate(&mut s, &run, 12.0));
        let text = wavy_core::project::write_project(&s.scene, false);
        let read = wavy_core::project::read_project(&text).unwrap();
        assert_eq!((read.layers[0].path.to_string(), rate_of(read.layers[0].extra.get("footageFps")), read.layers[0].duration), (run.clone(), 12.0, 60.0));
        // Named with a rate after a bar, as Import Image Sequence brings it.
        assert_eq!(crate::import::import_paths(&mut s, &[std::path::PathBuf::from(format!("{run}|24"))]), 1);
        let last = s.scene.assets.last().and_then(Json::as_object).cloned().unwrap();
        assert_eq!((rate_of(last.get("footageFps")), last.text("path").to_string()), (24.0, run.clone()));
        std::fs::remove_dir_all(folder.parent().unwrap()).unwrap();
    }
}
