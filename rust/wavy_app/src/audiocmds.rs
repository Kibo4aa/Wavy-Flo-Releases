//! Layer > Audio's commands (main.cpp): Fade Audio In and Out, Normalize,
//! Lower Under Voice, Cut Out Silences, Line Up by Sound and Clean Up Voice,
//! each with its dialog, its settings kept and its words in the status bar.

use crate::modal::ShowModal as _;
use std::collections::HashSet;
use std::sync::Arc;

use eframe::egui;
use wavy_core::edit;
use wavy_core::keys::{Ease, Key};
use wavy_core::project::frame::Frames;
use wavy_core::project::{slot, Wtf8};
use wavy_render::voice;
use wavy_script::settings::{app_get, app_set};
use wavy_script::V;

use crate::app::State;
use crate::soundcmds::sound_targets;
use crate::timelinerows::has_sound;

/// A dialog open now, and what it was asked about: the layers by id, as the
/// list may move while it stands open.
pub enum Draft {
    Fades { fade_in: f64, fade_out: f64, ids: Vec<Wtf8> },
    Normalize { loudness: bool, peak: f64, loud: f64, together: bool, ids: Vec<Wtf8> },
    Lower { voices: Vec<(Wtf8, String, bool)>, by: f64, threshold: f64, down: f64, up: f64, bridge: f64, ids: Vec<Wtf8> },
    Silences { threshold: f64, longer: f64, keep: f64, ids: Vec<Wtf8> },
    Clean { reduce: f64, strength: i32, ids: Vec<Wtf8> },
}

fn number(key: &str, default: f64) -> f64 {
    match app_get("audio", key) {
        V::Num(v) => v,
        V::Int(v) => f64::from(v),
        V::Str(t) => t.to_string().trim().parse().unwrap_or(default),
        _ => default,
    }
}

fn keep(key: &str, value: f64) {
    app_set("audio", key, &V::Num(value));
}

fn ids_of(s: &State, layers: &[usize]) -> Vec<Wtf8> {
    layers.iter().map(|&i| s.scene.layers[i].id.clone()).collect()
}

fn indices_of(s: &State, ids: &[Wtf8]) -> Vec<usize> {
    ids.iter().filter_map(|id| s.scene.layers.iter().position(|l| l.id == *id)).collect()
}

fn plural(n: usize) -> &'static str {
    if n == 1 {
        ""
    } else {
        "s"
    }
}

// ---- The menu ------------------------------------------------------------------------------

pub fn fades(s: &mut State) {
    let targets = sound_targets(s);
    if targets.is_empty() {
        s.status = "Select the layers to fade: an Audio layer, or footage with its sound.".into();
        return;
    }
    s.dialogs.audio = Some(Draft::Fades { fade_in: number("fadeIn", 1.0).clamp(0.0, 60.0), fade_out: number("fadeOut", 1.0).clamp(0.0, 60.0), ids: ids_of(s, &targets) });
}

pub fn normalize(s: &mut State) {
    let targets = sound_targets(s);
    if targets.is_empty() {
        s.status = "Select the layers to normalize: an Audio layer, or footage with its sound.".into();
        return;
    }
    let together = matches!(app_get("audio", "normalizeTogether"), V::Bool(true)) || matches!(app_get("audio", "normalizeTogether"), V::Str(t) if t.to_string() == "true");
    s.dialogs.audio = Some(Draft::Normalize {
        loudness: number("normalizeMode", 0.0) == 1.0,
        peak: number("normalizePeak", -1.0).clamp(-60.0, 0.0),
        loud: number("normalizeLoudness", -14.0).clamp(-60.0, 0.0),
        together,
        ids: ids_of(s, &targets),
    });
}

pub fn lower_under_voice(s: &mut State) {
    let targets = sound_targets(s);
    if targets.is_empty() {
        s.status = "Select the layers to lower (the music), then choose the voice they make room for.".into();
        return;
    }
    let voices: Vec<(Wtf8, String, bool)> = (0..s.scene.layers.len())
        .filter(|i| has_sound(&s.scene.layers[*i]) && !targets.contains(i))
        .map(|i| (s.scene.layers[i].id.clone(), s.scene.layers[i].name.to_string(), true))
        .collect();
    if voices.is_empty() {
        s.status = "There is no other layer with sound to listen to: bring the voice in as a layer first.".into();
        return;
    }
    s.dialogs.audio = Some(Draft::Lower {
        voices,
        by: number("lowerBy", 12.0).clamp(1.0, 40.0),
        threshold: number("lowerThreshold", -40.0).clamp(-80.0, -10.0),
        down: number("lowerDown", 300.0).clamp(0.0, 2000.0),
        up: number("lowerUp", 800.0).clamp(0.0, 5000.0),
        bridge: number("lowerBridge", 700.0).clamp(0.0, 5000.0),
        ids: ids_of(s, &targets),
    });
}

pub fn cut_silences(s: &mut State) {
    let targets = sound_targets(s);
    if targets.is_empty() {
        s.status = "Select the talk to cut: footage or an Audio layer with sound.".into();
        return;
    }
    s.dialogs.audio = Some(Draft::Silences {
        threshold: number("silenceThreshold", -45.0).clamp(-80.0, -10.0),
        longer: number("silenceLonger", 600.0).clamp(100.0, 10000.0),
        keep: number("silenceKeep", 150.0).clamp(0.0, 2000.0),
        ids: ids_of(s, &targets),
    });
}

pub fn clean_up(s: &mut State) {
    let targets = sound_targets(s);
    if targets.is_empty() {
        s.status = "Select the recordings to clean up: an Audio layer, or footage with its sound.".into();
        return;
    }
    s.playing = None;
    s.dialogs.audio = Some(Draft::Clean { reduce: number("cleanReduce", 15.0).clamp(0.0, 40.0), strength: number("cleanStrength", 50.0).clamp(0.0, 100.0) as i32, ids: ids_of(s, &targets) });
}

pub fn line_up(s: &mut State) {
    let targets = sound_targets(s);
    let lead = s.chosen;
    let (moved, said) = line_up_core(s, &targets, lead);
    s.status = if moved == 0 { format!("Nothing moved. {said}") } else { format!("Lined up by sound: {said}.") };
}

// ---- The dialogs --------------------------------------------------------------------------

fn spin(ui: &mut egui::Ui, value: &mut f64, lowest: f64, highest: f64, decimals: usize, step: f64, unit: &str) {
    ui.add(crate::params::DialogNumber::new(value).range(lowest..=highest).fixed_decimals(decimals).speed(step).suffix(unit));
}

/// The dialog's buttons: Some(true) for OK, Some(false) for Cancel.
fn buttons(ui: &mut egui::Ui) -> Option<bool> {
    let mut answer = None;
    if let Some(ok) = crate::modal::ok_cancel(ui, "OK") {
        answer = Some(ok);
    }
    answer
}

pub fn show(ctx: &egui::Context, s: &mut State) {
    let Some(mut draft) = s.dialogs.audio.take() else { return };
    let title = match draft {
        Draft::Fades { .. } => "Fade Audio In and Out",
        Draft::Normalize { .. } => "Normalize Audio",
        Draft::Lower { .. } => "Lower Under Voice",
        Draft::Silences { .. } => "Cut Out Silences",
        Draft::Clean { .. } => "Clean Up Voice",
    };
    let mut open = true;
    let mut answer = None;
    egui::Window::new(title).collapsible(false).resizable(false).open(&mut open).show_modal(ctx, |ui| {
        ui.set_max_width(420.0);
        match &mut draft {
            Draft::Fades { fade_in, fade_out, .. } => {
                egui::Grid::new("fades").num_columns(2).show(ui, |ui| {
                    ui.label("Fade in");
                    spin(ui, fade_in, 0.0, 60.0, 2, 0.25, " s");
                    ui.end_row();
                    ui.label("Fade out");
                    spin(ui, fade_out, 0.0, 60.0, 2, 0.25, " s");
                    ui.end_row();
                });
                ui.label("From silence at the layer's in-point up to its Audio Levels, and back down to silence at its out-point. 0 leaves that end as it is.");
            }
            Draft::Normalize { loudness, peak, loud, together, ids } => {
                egui::Grid::new("normalize").num_columns(2).show(ui, |ui| {
                    ui.label("Normalize by");
                    egui::ComboBox::from_id_salt("normalize by").selected_text(if *loudness { "Loudness" } else { "Peak" }).show_ui(ui, |ui| {
                        ui.selectable_value(loudness, false, "Peak");
                        ui.selectable_value(loudness, true, "Loudness");
                    });
                    ui.end_row();
                    ui.label("Target");
                    if *loudness {
                        spin(ui, loud, -60.0, 0.0, 1, 0.5, " LUFS");
                    } else {
                        spin(ui, peak, -60.0, 0.0, 1, 0.5, " dB");
                    }
                    ui.end_row();
                });
                if ids.len() > 1 {
                    ui.checkbox(together, "Move them together, keeping their balance");
                }
                ui.label("Measured as a render mixes each layer, at its Audio Levels, over the part of the Main it plays. Peak: its loudest sample. Loudness: how loud it sounds, in LUFS (-14 suits most streaming sites, -23 broadcast). The levels move by the difference, keys and all, so fades keep their shape.");
            }
            Draft::Lower { voices, by, threshold, down, up, bridge, .. } => {
                egui::Grid::new("lower voice").num_columns(2).show(ui, |ui| {
                    ui.label("Listen to");
                    egui::ScrollArea::vertical().max_height(120.0).show(ui, |ui| {
                        ui.vertical(|ui| {
                            for (_, name, on) in voices.iter_mut() {
                                ui.checkbox(on, name.as_str());
                            }
                        });
                    });
                    ui.end_row();
                    ui.label("Lower by");
                    spin(ui, by, 1.0, 40.0, 1, 1.0, " dB");
                    ui.end_row();
                    ui.label("Voice louder than");
                    spin(ui, threshold, -80.0, -10.0, 1, 1.0, " dB");
                    ui.end_row();
                    ui.label("Ease down over");
                    spin(ui, down, 0.0, 2000.0, 0, 1.0, " ms");
                    ui.end_row();
                    ui.label("Ease back up over");
                    spin(ui, up, 0.0, 5000.0, 0, 1.0, " ms");
                    ui.end_row();
                    ui.label("Stay down through gaps under");
                    spin(ui, bridge, 0.0, 5000.0, 0, 1.0, " ms");
                    ui.end_row();
                });
                ui.label("Keys go on the selected layers' Audio Levels, riding on any they have. Undo takes them off.");
            }
            Draft::Silences { threshold, longer, keep, .. } => {
                egui::Grid::new("cut silences").num_columns(2).show(ui, |ui| {
                    ui.label("Quieter than");
                    spin(ui, threshold, -80.0, -10.0, 1, 1.0, " dB");
                    ui.end_row();
                    ui.label("For longer than");
                    spin(ui, longer, 100.0, 10000.0, 0, 10.0, " ms");
                    ui.end_row();
                    ui.label("Keep beside each word");
                    spin(ui, keep, 0.0, 2000.0, 0, 5.0, " ms");
                    ui.end_row();
                });
                ui.label("Each silence is cut out of all the selected layers at once, so footage and its own recorded sound stay in step; what follows moves up. Undo puts it all back.");
            }
            Draft::Clean { reduce, strength, .. } => {
                egui::Grid::new("clean voice").num_columns(2).show(ui, |ui| {
                    ui.label("Turn the noise down by");
                    spin(ui, reduce, 0.0, 40.0, 1, 1.0, " dB");
                    ui.end_row();
                    ui.label("Strength");
                    ui.add(crate::params::DialogNumber::new(strength).range(0..=100).suffix("%"));
                    ui.end_row();
                });
                ui.label("The quietest tenth of each recording -- before the first word, between words -- is learnt as its noise: a fan, hiss, the hum of a room. Every pitch is then kept by how far it stands above that noise. Strength is how far above it a sound must stand to be kept whole: higher takes more, and can thin a soft voice. The cleaned copy is written to a Cleaned Sound folder beside the project and plays from a layer of its own under the recording, whose own sound is turned off.");
            }
        }
        answer = buttons(ui);
    });
    match answer {
        Some(true) => apply(s, draft),
        Some(false) => {}
        None if open => s.dialogs.audio = Some(draft),
        None => {}
    }
}

fn apply(s: &mut State, draft: Draft) {
    match draft {
        Draft::Fades { fade_in, fade_out, ids } => {
            keep("fadeIn", fade_in);
            keep("fadeOut", fade_out);
            let fps = f64::from(s.scene.fps.max(1));
            let targets = indices_of(s, &ids);
            let faded = fades_core(s, &targets, fade_in * fps, fade_out * fps);
            s.status = if faded == 0 { "Nothing to fade: both lengths are 0.".into() } else { format!("Faded {faded} layer{}. L shows their Audio Levels in the timeline.", plural(faded)) };
        }
        Draft::Normalize { loudness, peak, loud, together, ids } => {
            keep("normalizeMode", if loudness { 1.0 } else { 0.0 });
            keep("normalizePeak", peak);
            keep("normalizeLoudness", loud);
            if ids.len() > 1 {
                app_set("audio", "normalizeTogether", &V::Bool(together));
            }
            let targets = indices_of(s, &ids);
            let (moved, said) = normalize_core(s, &targets, loudness, if loudness { loud } else { peak }, targets.len() > 1 && together);
            s.status = if moved == 0 { format!("Nothing to normalize. {said}") } else { format!("Normalized {moved} layer{}. {said}", plural(moved)) };
        }
        Draft::Lower { voices, by, threshold, down, up, bridge, ids } => {
            keep("lowerBy", by);
            keep("lowerThreshold", threshold);
            keep("lowerDown", down);
            keep("lowerUp", up);
            keep("lowerBridge", bridge);
            let chosen: Vec<Wtf8> = voices.iter().filter(|v| v.2).map(|v| v.0.clone()).collect();
            let targets = indices_of(s, &ids);
            let voices = indices_of(s, &chosen);
            let (lowered, said) = lower_core(s, &targets, &voices, by, threshold, down / 1000.0, up / 1000.0, bridge / 1000.0);
            s.status = if lowered == 0 { format!("Nothing lowered. {said}") } else { format!("Lowered {lowered} layer{} under the voice: {said}", plural(lowered)) };
        }
        Draft::Silences { threshold, longer, keep: beside, ids } => {
            keep("silenceThreshold", threshold);
            keep("silenceLonger", longer);
            keep("silenceKeep", beside);
            let targets = indices_of(s, &ids);
            let (cuts, said) = cut_core(s, &targets, threshold, longer / 1000.0, beside / 1000.0);
            s.status = if cuts == 0 { format!("Nothing cut. {said}") } else { format!("Cut Out Silences: {said}.") };
        }
        Draft::Clean { reduce, strength, ids } => {
            keep("cleanReduce", reduce);
            keep("cleanStrength", f64::from(strength));
            let mut told = Vec::new();
            for id in ids {
                // Each by its id: the layers move as each cleaned one goes in.
                let Some(index) = s.scene.layers.iter().position(|l| l.id == id) else { continue };
                let folder = cleaned_folder(s, &s.scene.layers[index].path.to_string());
                told.push(clean_core(s, index, reduce, f64::from(strength), &folder).unwrap_or_else(|why| why));
            }
            s.status = told.join(" ");
        }
    }
}

// ---- What each command does ---------------------------------------------------------------

/// Each of `layers` with sound keyed up from silence over `rise` frames at its
/// in-point and back down over `fall` at its out-point. One undo step.
pub fn fades_core(s: &mut State, layers: &[usize], rise: f64, fall: f64) -> usize {
    let rise = if rise.is_finite() { rise.max(0.0) } else { 0.0 };
    let fall = if fall.is_finite() { fall.max(0.0) } else { 0.0 };
    if rise <= 0.0 && fall <= 0.0 {
        return 0;
    }
    let chosen: Vec<usize> = (0..s.scene.layers.len()).filter(|i| layers.contains(i) && !s.scene.layers[*i].locked && has_sound(&s.scene.layers[*i]) && s.scene.layers[*i].duration > 0.0).collect();
    if chosen.is_empty() {
        return 0;
    }
    s.change(|scene| {
        for &index in &chosen {
            let l = Arc::make_mut(&mut scene.layers[index]);
            let length = l.duration;
            let levels = &mut l.p[slot::AUDIO_LEVELS];
            let (mut rise, mut fall) = (rise, fall);
            if rise + fall > length {
                rise *= length / (rise + fall);
                fall = length - rise;
            }
            // What the levels come to where each fade ends, before the fades go in.
            let (inner, outer) = (levels.keyed_at(rise), levels.keyed_at(length - fall));
            let meet = rise > 0.0 && fall > 0.0 && (rise - (length - fall)).abs() < 1e-9;
            let mut kept: Vec<Key> = levels.keys.keys().iter().copied().filter(|k| !(rise > 0.0 && k.frame <= rise + 1e-9) && !(fall > 0.0 && k.frame >= length - fall - 1e-9)).collect();
            if rise > 0.0 {
                kept.push(Key { frame: 0.0, value: -96.0, ease: Ease::CUSTOM, custom: true, curve: [0.0, 1.0, 0.25, 1.0], ..Key::default() });
                if !meet {
                    kept.push(Key { frame: rise, value: inner, ..Key::default() });
                }
            }
            if fall > 0.0 {
                kept.push(Key { frame: length - fall, value: if meet { inner } else { outer }, ease: Ease::CUSTOM, custom: true, curve: [0.75, 0.0, 1.0, 0.0], ..Key::default() });
                kept.push(Key { frame: length, value: -96.0, ..Key::default() });
            }
            kept.sort_by(|a, b| a.frame.total_cmp(&b.frame));
            levels.keys.edit(|list| {
                list.clear();
                for k in kept {
                    list.push(k);
                }
            });
        }
    });
    chosen.len()
}

/// Each layer's levels moved so it measures `target` (dB at its peak, or LUFS).
pub fn normalize_core(s: &mut State, layers: &[usize], loudness: bool, target: f64, together: bool) -> (usize, String) {
    if !target.is_finite() {
        return (0, String::new());
    }
    let frames = Frames::new(&s.scene);
    let mut measured: Vec<(usize, f64)> = Vec::new();
    let mut notes: Vec<String> = Vec::new();
    let mut seen = HashSet::new();
    for &index in layers {
        if index >= s.scene.layers.len() || !seen.insert(index) {
            continue;
        }
        let l = &s.scene.layers[index];
        if l.locked || !has_sound(l) {
            continue;
        }
        if l.p[slot::AUDIO_LEVELS].has_expression() {
            notes.push(format!("{}: its levels follow an expression", l.name));
            continue;
        }
        let Some(m) = voice::measure_layer_sound(&s.scene, &frames, index) else {
            notes.push(format!("{}: silent", l.name));
            continue;
        };
        let level = if loudness { m.loudness } else { 20.0 * m.peak.log10() };
        if !level.is_finite() {
            notes.push(format!("{}: too quiet to measure", l.name));
            continue;
        }
        measured.push((index, level));
    }
    if measured.is_empty() {
        return (0, notes.join("; "));
    }
    let loudest = measured.iter().fold(f64::NEG_INFINITY, |a, m| a.max(m.1));
    let unit = if loudness { " LUFS" } else { " dB" };
    s.change(|scene| {
        for &(index, level) in &measured {
            let l = Arc::make_mut(&mut scene.layers[index]);
            let name = l.name.to_string();
            let levels = &mut l.p[slot::AUDIO_LEVELS];
            let by = target - if together { loudest } else { level };
            let mut capped = false;
            let mut moved = |value: f64| {
                if value <= -96.0 {
                    return value;
                }
                if value + by > 24.0 {
                    capped = true;
                }
                (value + by).clamp(-96.0, 24.0)
            };
            levels.base = moved(levels.base);
            levels.keys.edit(|list| list.keys_mut().iter_mut().for_each(|k| k.value = moved(k.value)));
            notes.push(format!(
                "{name}: {level:.1}{unit}, {}{by:.1} dB{}",
                if by >= 0.0 { "+" } else { "" },
                if capped { " (held at +24 dB)" } else { "" }
            ));
        }
    });
    (measured.len(), notes.join("; "))
}

/// Each of `layers` keyed down by `by_db` wherever any of `voices` is heard.
#[allow(clippy::too_many_arguments)]
pub fn lower_core(s: &mut State, layers: &[usize], voices: &[usize], by_db: f64, threshold_db: f64, down: f64, up: f64, bridge: f64) -> (usize, String) {
    let within = |v: f64, lo: f64, hi: f64, other: f64| if v.is_finite() { v.clamp(lo, hi) } else { other };
    let by_db = within(by_db, 0.0, 60.0, 0.0);
    let threshold_db = within(threshold_db, -90.0, 0.0, -40.0);
    let (down, up, bridge) = (within(down, 0.0, 10.0, 0.0), within(up, 0.0, 10.0, 0.0), within(bridge, 0.0, 10.0, 0.0));
    if by_db <= 0.0 || s.scene.fps <= 0 {
        return (0, String::new());
    }
    let heard: Vec<usize> = (0..s.scene.layers.len()).filter(|i| voices.contains(i) && has_sound(&s.scene.layers[*i])).collect();
    if heard.is_empty() {
        return (0, "Choose the voice to listen to: a layer with sound.".into());
    }
    let mut notes: Vec<String> = Vec::new();
    let mut chosen = Vec::new();
    let mut seen = HashSet::new();
    for &index in layers {
        if index >= s.scene.layers.len() || heard.contains(&index) || !seen.insert(index) {
            continue;
        }
        let l = &s.scene.layers[index];
        if l.locked || !has_sound(l) || !(l.duration > 0.0) {
            continue;
        }
        if l.p[slot::AUDIO_LEVELS].has_expression() {
            notes.push(format!("{}: its levels follow an expression", l.name));
            continue;
        }
        chosen.push(index);
    }
    if chosen.is_empty() {
        return (0, if notes.is_empty() { "Select the layers to lower: the music, not the voice itself.".into() } else { notes.join("; ") });
    }
    let stretches = voice::voice_stretches(&s.scene, &Frames::new(&s.scene), &heard, threshold_db, bridge);
    if stretches.is_empty() {
        return (0, format!("No voice is heard louder than {threshold_db:.1} dB."));
    }
    // Each dip in frames of the Main: down from `from` to `low`, held until
    // `high`, back up by `to`; dips whose easing would meet stay down between.
    struct Dip {
        from: f64,
        low: f64,
        high: f64,
        to: f64,
    }
    let fps = f64::from(s.scene.fps);
    let (ease_down, ease_up) = (down * fps, up * fps);
    let mut dips: Vec<Dip> = Vec::new();
    for &(a, b) in &stretches {
        let dip = Dip { from: a - ease_down, low: a, high: b, to: b + ease_up };
        match dips.last_mut() {
            Some(last) if dip.from <= last.to => {
                last.high = dip.high;
                last.to = dip.to;
            }
            _ => dips.push(dip),
        }
    }
    let dip_at = |frame: f64| {
        for dip in &dips {
            if frame <= dip.from || frame >= dip.to {
                continue;
            }
            if frame < dip.low {
                return -by_db * (frame - dip.from) / (dip.low - dip.from);
            }
            if frame > dip.high {
                return -by_db * (dip.to - frame) / (dip.to - dip.high);
            }
            return -by_db;
        }
        0.0
    };
    let mut planned: Vec<(usize, Vec<Key>)> = Vec::new();
    for &index in &chosen {
        let l = &s.scene.layers[index];
        let levels = &l.p[slot::AUDIO_LEVELS];
        let mut places: Vec<f64> = levels.keys.keys().iter().map(|k| k.frame).collect();
        let mut touched = false;
        for dip in &dips {
            for turn in [dip.from, dip.low, dip.high, dip.to] {
                let inside = turn - l.start;
                if inside > 0.0 && inside < l.duration {
                    places.push(inside);
                    touched = true;
                }
            }
        }
        for edge in [0.0, l.duration] {
            if dip_at(edge + l.start) != 0.0 {
                places.push(edge);
                touched = true;
            }
        }
        if !touched {
            continue;
        }
        places.sort_by(f64::total_cmp);
        places.dedup_by(|a, b| (*a - *b).abs() < 1e-6);
        let keys = places
            .iter()
            .map(|&frame| {
                let mut key = levels.keys.keys().iter().rev().copied().find(|k| (k.frame - frame).abs() < 1e-6).unwrap_or_default();
                let was = levels.keyed_at(frame);
                key.frame = frame;
                key.value = if was <= -96.0 { was } else { (was + dip_at(frame + l.start)).clamp(-96.0, 24.0) };
                key
            })
            .collect();
        planned.push((index, keys));
    }
    if planned.is_empty() {
        return (0, "The voice is heard only where the selected layers are not.".into());
    }
    let lowered = planned.len();
    s.change(|scene| {
        for (index, keys) in planned {
            let l = Arc::make_mut(&mut scene.layers[index]);
            l.p[slot::AUDIO_LEVELS].keys.edit(|list| {
                list.clear();
                for k in keys {
                    list.push(k);
                }
            });
        }
    });
    notes.insert(0, format!("{} stretch{} of voice, {by_db:.1} dB down", stretches.len(), if stretches.len() == 1 { "" } else { "es" }));
    (lowered, notes.join("; "))
}

/// The stretches where none of `layers` is heard taken out of all of them.
pub fn cut_core(s: &mut State, layers: &[usize], threshold_db: f64, longer: f64, beside: f64) -> (usize, String) {
    let within = |v: f64, lo: f64, hi: f64, other: f64| if v.is_finite() { v.clamp(lo, hi) } else { other };
    let threshold_db = within(threshold_db, -90.0, 0.0, -45.0);
    let longer = within(longer, 0.05, 60.0, 0.6);
    let beside = within(beside, 0.0, 10.0, 0.15);
    if s.scene.fps <= 0 {
        return (0, String::new());
    }
    let mut chosen = Vec::new();
    let mut ids: HashSet<Wtf8> = HashSet::new();
    let (mut first, mut last) = (f64::INFINITY, f64::NEG_INFINITY);
    for &index in layers {
        let Some(l) = s.scene.layers.get(index) else { continue };
        if l.locked || !has_sound(l) || !(l.duration > 0.0) || ids.contains(&l.id) {
            continue;
        }
        chosen.push(index);
        ids.insert(l.id.clone());
        first = first.min(l.start);
        last = last.max(l.start + l.duration);
    }
    if chosen.is_empty() {
        return (0, "Select the talk to cut: footage or an Audio layer with sound.".into());
    }
    let heard = voice::voice_stretches(&s.scene, &Frames::new(&s.scene), &chosen, threshold_db, longer);
    if heard.is_empty() {
        return (0, format!("Nothing in them is louder than {threshold_db:.1} dB, so nothing was cut."));
    }
    // The silences before, between and after what is heard, less what is kept.
    let fps = f64::from(s.scene.fps);
    let (keep, least) = (beside * fps, longer * fps);
    let mut cuts: Vec<(f64, f64)> = Vec::new();
    let mut add = |from: f64, to: f64, keep_before: bool, keep_after: bool| {
        if to - from < least {
            return;
        }
        let a = if keep_before { (from + keep).round() } else { from };
        let b = if keep_after { (to - keep).round() } else { to };
        if b - a >= 1.0 {
            cuts.push((a, b));
        }
    };
    add(first, heard[0].0, false, true);
    for pair in heard.windows(2) {
        add(pair[0].1, pair[1].0, true, true);
    }
    add(heard[heard.len() - 1].1, last, true, false);
    if cuts.is_empty() {
        return (0, "No silence in them is long enough to cut.".into());
    }
    let mut removed = 0.0;
    let rate = s.scene.fps;
    s.change(|scene| {
        // From the last cut back, so the frames of those still to come stay.
        for &(from, to) in cuts.iter().rev() {
            let gap = to - from;
            let order: Vec<usize> = (0..scene.layers.len()).rev().filter(|&i| ids.contains(&scene.layers[i].id)).collect();
            let mut earlier: HashSet<Wtf8> = HashSet::new();
            let mut doomed: HashSet<Wtf8> = HashSet::new();
            for index in order {
                let (start, end, id) = {
                    let l = &scene.layers[index];
                    (l.start, l.start + l.duration, l.id.clone())
                };
                if start >= to {
                    earlier.insert(id);
                } else if end <= from {
                    continue;
                } else if start >= from && end <= to {
                    doomed.insert(id);
                } else if start < from && end > to {
                    // Across it: the part before stays, the part after becomes
                    // a layer of its own.
                    let tail = edit::split_layer(scene, index, to);
                    if let Some(head) = scene.layers.iter().position(|l| l.id == id) {
                        Arc::make_mut(&mut scene.layers[head]).duration = from - start;
                    }
                    if let Some(tail) = tail {
                        earlier.insert(scene.layers[tail].id.clone());
                        ids.insert(scene.layers[tail].id.clone());
                    }
                } else if start < from {
                    Arc::make_mut(&mut scene.layers[index]).duration = from - start;
                } else {
                    edit::drop_opening(Arc::make_mut(&mut scene.layers[index]), to - start, rate);
                    earlier.insert(id);
                }
            }
            for l in scene.layers.iter_mut() {
                if earlier.contains(&l.id) {
                    Arc::make_mut(l).start -= gap;
                }
            }
            if !doomed.is_empty() {
                for index in 0..scene.layers.len() {
                    if doomed.contains(&scene.layers[index].parent_id) {
                        edit::set_layer_parent(scene, index, None);
                    }
                    if doomed.contains(&scene.layers[index].track_matte_id) {
                        let l = Arc::make_mut(&mut scene.layers[index]);
                        l.track_matte_id = Wtf8::new();
                        l.track_matte_inverted = false;
                    }
                }
                scene.layers.retain(|l| !doomed.contains(&l.id));
                for id in &doomed {
                    ids.remove(id);
                }
            }
            removed += gap;
        }
        scene.selected = -1;
    });
    // The pieces picked.
    s.picked = (0..s.scene.layers.len()).filter(|&i| ids.contains(&s.scene.layers[i].id)).collect();
    s.chosen = s.picked.iter().next().copied();
    s.scene.selected = s.chosen.map_or(-1, |c| c as i32);
    let n = cuts.len();
    (n, format!("{n} silence{} cut, {:.2} s taken out", plural(n), removed / fps))
}

/// Each of `layers` but the lead slid to where its sound lines up with it.
pub fn line_up_core(s: &mut State, layers: &[usize], lead: Option<usize>) -> (usize, String) {
    let mut chosen: Vec<usize> = Vec::new();
    for &index in layers {
        if index < s.scene.layers.len() && has_sound(&s.scene.layers[index]) && !chosen.contains(&index) {
            chosen.push(index);
        }
    }
    if chosen.len() < 2 {
        return (0, "Select two or more layers with sound, the one to keep where it is first.".into());
    }
    let lead = lead.filter(|l| chosen.contains(l)).unwrap_or(chosen[0]);
    let frames = Frames::new(&s.scene);
    let mut notes: Vec<String> = Vec::new();
    let mut moves: Vec<(usize, f64)> = Vec::new();
    for &index in &chosen {
        if index == lead {
            continue;
        }
        let l = &s.scene.layers[index];
        if l.locked {
            notes.push(format!("{}: locked", l.name));
            continue;
        }
        let Some(samples) = voice::sound_offset(&s.scene, &frames, lead, index) else {
            notes.push(format!("{}: no place where it lines up with {}", l.name, s.scene.layers[lead].name));
            continue;
        };
        let by = samples as f64 * f64::from(s.scene.fps) / 48000.0;
        if by.abs() < 1e-6 {
            notes.push(format!("{}: lined up already", l.name));
            continue;
        }
        moves.push((index, l.start - by));
        notes.push(format!("{}: {:.3} s {}", l.name, (samples as f64).abs() / 48000.0, if samples > 0 { "earlier" } else { "later" }));
    }
    let said = notes.join("; ");
    if moves.is_empty() {
        return (0, said);
    }
    let n = moves.len();
    s.change(|scene| {
        for (index, start) in moves {
            Arc::make_mut(&mut scene.layers[index]).start = start;
        }
    });
    (n, said)
}

/// A Cleaned Sound folder beside the project, or beside the recording while
/// the project has never been saved.
fn cleaned_folder(s: &State, recording: &str) -> std::path::PathBuf {
    let beside = s
        .path
        .as_ref()
        .and_then(|p| p.parent().map(std::path::Path::to_path_buf))
        .or_else(|| std::path::Path::new(recording).parent().filter(|p| !recording.is_empty() && p.is_dir()).map(std::path::Path::to_path_buf))
        .unwrap_or_else(|| wavy_script::places::home().join("Music"));
    beside.join("Cleaned Sound")
}

/// The layer's sound with its noise turned down, written beside the project,
/// brought in and put just under the recording, whose own sound goes off.
pub fn clean_core(s: &mut State, index: usize, reduce: f64, strength: f64, folder: &std::path::Path) -> Result<String, String> {
    let Some(original) = s.scene.layers.get(index).cloned() else { return Err("Select a layer with sound to clean up.".into()) };
    let name = original.name.to_string();
    if !has_sound(&original) {
        return Err(format!("{name} has no sound to clean up."));
    }
    if original.locked {
        return Err(format!("{name} is locked."));
    }
    let recorded = voice::recorded_sound(&original);
    if recorded.len() < 4 {
        return Err(format!("{name}: its sound could not be read."));
    }
    let Some((cleaned, noise_db)) = voice::clean_up_sound(&recorded, reduce, strength) else {
        return Err(format!("{name}: no noise to learn -- under a second of sound, or silent all through."));
    };
    let shown = folder.to_string_lossy().replace('/', std::path::MAIN_SEPARATOR_STR);
    if std::fs::create_dir_all(folder).is_err() {
        return Err(format!("The folder {shown} could not be made."));
    }
    let path = original.path.to_string();
    let stem = std::path::Path::new(&path).file_stem().map(|s| s.to_string_lossy().into_owned()).filter(|s| !s.is_empty()).unwrap_or_else(|| name.clone());
    let mut target = folder.join(format!("{stem} cleaned.wav"));
    let mut n = 2;
    while target.exists() {
        target = folder.join(format!("{stem} cleaned {n}.wav"));
        n += 1;
    }
    voice::write_sound_file(&target, &cleaned).map_err(|why| format!("The cleaned sound could not be written: {why}"))?;
    // Brought in (the one undo step), then put just under the recording.
    let told = target.to_string_lossy().replace('/', std::path::MAIN_SEPARATOR_STR);
    if crate::import::import_paths(s, &[target.clone()]) == 0 {
        return Err(format!("The cleaned sound in {told} could not be read back."));
    }
    let asset = s.scene.assets.len() - 1;
    let before = s.scene.layers.len();
    crate::import::add_asset(s, asset, original.start);
    if s.scene.layers.len() == before {
        return Err("The cleaned sound could not be put in the Main.".into());
    }
    s.history.drop_last();
    let Some(made) = s.chosen.filter(|&i| i < s.scene.layers.len() && s.scene.layers[i].kind == "audio") else {
        return Err("The cleaned sound could not be put in the Main.".into());
    };
    let mut sound = (*s.scene.layers.remove(made)).clone();
    sound.name = Wtf8::from(format!("{name} (cleaned)").as_str());
    sound.named_by_hand = true;
    sound.group_id = original.group_id.clone();
    sound.structure_id = original.structure_id.clone();
    sound.start = original.start;
    sound.duration = original.duration;
    sound.source_offset_ms = original.source_offset_ms;
    sound.source_duration_ms = (cleaned.len() / 2) as f64 * 1000.0 / 48000.0;
    sound.pending_video_duration = false;
    sound.time_remap = original.time_remap;
    sound.p[slot::TIME_REMAP] = original.p[slot::TIME_REMAP].clone();
    sound.p[slot::AUDIO_LEVELS] = original.p[slot::AUDIO_LEVELS].clone();
    for key in ["markers", "soundEffects"] {
        match original.extra.get(key) {
            Some(value) => {
                sound.extra.insert(key, value.clone());
            }
            None => {
                sound.extra.remove(key);
            }
        }
    }
    sound.extra_curves.clear();
    sound.extra_curve_ids.clear();
    for (id, curve) in original.extra_curve_ids.iter().zip(&original.extra_curves) {
        if id.to_string().starts_with("Sound/") {
            sound.extra_curve_ids.push(id.clone());
            sound.extra_curves.push(curve.clone());
        }
    }
    let id = sound.id.clone();
    let mut below = s.scene.layers.len();
    if let Some(at) = s.scene.layers.iter().position(|l| l.id == original.id) {
        Arc::make_mut(&mut s.scene.layers[at]).audio_enabled = false;
        below = at + 1;
    }
    s.scene.layers.insert(below, Arc::new(sound));
    wavy_core::project::structures::tidy_structures(&mut s.scene);
    if let Some(at) = s.scene.layers.iter().position(|l| l.id == id) {
        s.chosen = Some(at);
        s.picked.clear();
        s.scene.selected = at as i32;
    }
    s.mark();
    Ok(format!(
        "{name}: its noise, at {noise_db:.1} dB, turned down by up to {} dB into {told}; its own sound is off, and the cleaned sound plays from the layer under it.",
        if reduce.fract() == 0.0 { format!("{reduce:.0}") } else { format!("{reduce:.1}") }
    ))
}

#[cfg(test)]
mod tests {
    //! The Qt program's own checks of these commands (main.cpp's
    //! checkLowerUnderVoice, checkCutOutSilences, checkLineUpBySound and the
    //! Normalize Audio check), with their sounds and numbers.
    use super::*;
    use wavy_core::project::Layer;
    use wavy_render::sound::{forget_decoded_sound, set_decoded_sound};

    const TURN: f64 = 6.283185307179586;

    fn layer(name: &str, path: &str, duration: f64) -> Arc<Layer> {
        let mut l = Layer::default();
        l.kind = Wtf8::from("audio");
        l.name = Wtf8::from(name);
        l.path = Wtf8::from(path);
        l.id = Wtf8::from(format!("{path}-{name}").as_str());
        l.start = 0.0;
        l.duration = duration;
        l.source_duration_ms = 10000.0;
        Arc::new(l)
    }

    fn state_with(frames: i32, layers: Vec<Arc<Layer>>) -> State {
        let mut s = State::for_tests();
        s.scene.fps = 30;
        s.scene.frames = frames;
        s.scene.width = 320;
        s.scene.height = 180;
        s.scene.layers = layers;
        s
    }

    /// `seconds` of sound made by `shape`, the same on both sides.
    fn sound(samples: i64, shape: impl Fn(i64) -> f64) -> Vec<i16> {
        (0..samples)
            .flat_map(|n| {
                let v = (shape(n).round() as i64).clamp(-32768, 32767) as i16;
                [v, v]
            })
            .collect()
    }

    fn levels(s: &State, i: usize) -> &wavy_core::project::Property {
        &s.scene.layers[i].p[slot::AUDIO_LEVELS]
    }

    #[test]
    fn normalize_as_the_cpp_checks_it() {
        let tone = |amplitude: f64| sound(48000 * 4, move |i| 32767.0 * amplitude * (2.0 * std::f64::consts::PI * 997.0 * i as f64 / 48000.0).sin());
        set_decoded_sound("au-loud", tone(0.25));
        set_decoded_sound("au-soft", tone(0.1));
        set_decoded_sound("au-faint", tone(0.01));
        set_decoded_sound("au-quiet", vec![0; 96000]);
        let mut still = Layer::default();
        still.kind = Wtf8::from("image");
        still.name = Wtf8::from("Still");
        still.duration = 90.0;
        let mut s = state_with(90, vec![layer("Loud", "au-loud", 90.0), layer("Soft", "au-soft", 90.0), layer("Quiet", "au-quiet", 90.0), Arc::new(still), layer("Faint", "au-faint", 90.0)]);
        let frames = Frames::new(&s.scene);
        let loud = voice::measure_layer_sound(&s.scene, &frames, 0).expect("loud");
        let soft = voice::measure_layer_sound(&s.scene, &frames, 1).expect("soft");
        let loud_peak = 20.0 * loud.peak.log10();
        assert!((loud_peak - 20.0 * 0.25f64.log10()).abs() < 0.05 && (soft.loudness + 20.0).abs() < 0.2 && (loud.loudness - loud_peak).abs() < 0.2);
        assert!(voice::measure_layer_sound(&s.scene, &frames, 2).is_none() && voice::measure_layer_sound(&s.scene, &frames, 3).is_none());
        let (by_peak, said) = normalize_core(&mut s, &[0, 3], false, -1.0, false);
        let again = voice::measure_layer_sound(&s.scene, &Frames::new(&s.scene), 0).expect("again");
        assert!(by_peak == 1 && s.history.steps().0 == 1 && (levels(&s, 0).base - (-1.0 - loud_peak)).abs() < 1e-9 && (20.0 * again.peak.log10() + 1.0).abs() < 0.05, "{said}");
        s.undo();
        assert!(levels(&s, 0).base == 0.0 && s.history.steps().0 == 0);
        let (by_loudness, said) = normalize_core(&mut s, &[1, 2], true, -14.0, false);
        assert!(by_loudness == 1 && (levels(&s, 1).base - (-14.0 - soft.loudness)).abs() < 1e-9 && (levels(&s, 1).base - 6.0).abs() < 0.2, "{said}");
        assert!(said.contains("Quiet: silent") && levels(&s, 2).base == 0.0, "{said}");
        s.undo();
        normalize_core(&mut s, &[0, 1], false, -1.0, true);
        let (a, b) = (levels(&s, 0).base, levels(&s, 1).base);
        assert!((a - b).abs() < 1e-9 && (a - (-1.0 - loud_peak)).abs() < 1e-9, "{a} {b}");
        s.undo();
        fades_core(&mut s, &[0], 15.0, 15.0);
        normalize_core(&mut s, &[0], false, -1.0, false);
        let keys = levels(&s, 0).keys.keys();
        assert!(keys.len() == 4 && keys[0].value == -96.0 && keys[3].value == -96.0 && (keys[1].value - (-1.0 - loud_peak)).abs() < 0.02 && keys[2].value == keys[1].value);
        s.undo();
        s.undo();
        let (_, said) = normalize_core(&mut s, &[4], false, -1.0, false);
        assert!(levels(&s, 4).base == 24.0 && said.contains("held at +24 dB"), "{said}");
        s.undo();
        edit::set_expression_text(&mut Arc::make_mut(&mut s.scene.layers[1]).p[slot::AUDIO_LEVELS], "value - 3");
        let (followed, said) = normalize_core(&mut s, &[1], true, -14.0, false);
        assert!(followed == 0 && said.contains("follow an expression") && levels(&s, 1).base == 0.0, "{said}");
        for p in ["au-loud", "au-soft", "au-faint", "au-quiet"] {
            forget_decoded_sound(p);
        }
    }

    #[test]
    fn lower_under_voice_as_the_cpp_checks_it() {
        set_decoded_sound("lv-music", sound(480000, |n| 9000.0 * (TURN * 220.0 * n as f64 / 48000.0).sin()));
        set_decoded_sound(
            "lv-voice",
            sound(480000, |n| {
                let speaking = (144000..240000).contains(&n) || (259200..288000).contains(&n) || (384000..384480).contains(&n);
                if speaking {
                    6000.0 * (TURN * 300.0 * n as f64 / 48000.0).sin()
                } else {
                    0.0
                }
            }),
        );
        let mut s = state_with(300, vec![layer("Music", "lv-music", 300.0), layer("Voice", "lv-voice", 300.0)]);
        let frames = Frames::new(&s.scene);
        let bridged = voice::voice_stretches(&s.scene, &frames, &[1], -40.0, 0.7);
        let apart = voice::voice_stretches(&s.scene, &frames, &[1], -40.0, 0.2);
        assert!(bridged.len() == 1 && (bridged[0].0 - 90.0).abs() < 1e-6 && (bridged[0].1 - 180.0).abs() < 1e-6, "{bridged:?}");
        assert!(apart.len() == 2 && (apart[1].0 - 162.0).abs() < 1e-6 && voice::voice_stretches(&s.scene, &frames, &[1], -10.0, 0.7).is_empty(), "{apart:?}");
        let (lowered, said) = lower_core(&mut s, &[0, 1], &[1], 12.0, -40.0, 0.3, 0.8, 0.7);
        let m = levels(&s, 0);
        assert!(lowered == 1 && s.history.steps().0 == 1 && m.keys.len() == 4, "{said}");
        assert!(m.keyed_at(60.0) == 0.0 && m.keyed_at(81.0) == 0.0 && (m.keyed_at(85.5) + 6.0).abs() < 1e-9);
        assert!(m.keyed_at(120.0) == -12.0 && m.keyed_at(170.0) == -12.0 && m.keyed_at(240.0) == 0.0);
        assert!(levels(&s, 1).keys.is_empty() && said.contains("1 stretch of voice"), "{said}");
        s.undo();
        assert!(levels(&s, 0).keys.is_empty() && s.history.steps().0 == 0);
        fades_core(&mut s, &[0], 15.0, 15.0);
        lower_core(&mut s, &[0], &[1], 12.0, -40.0, 0.3, 0.8, 0.7);
        let faded = levels(&s, 0).keys.keys();
        assert!(faded.len() == 8 && faded[0].value == -96.0 && faded[7].value == -96.0, "{}", faded.len());
        assert!(levels(&s, 0).keyed_at(15.0) == 0.0 && levels(&s, 0).keyed_at(120.0) == -12.0 && s.history.steps().0 == 2);
        s.undo();
        s.undo();
        let (unheard, said) = lower_core(&mut s, &[0], &[1], 12.0, -10.0, 0.3, 0.8, 0.7);
        assert!(unheard == 0 && said.contains("No voice") && levels(&s, 0).keys.is_empty() && s.history.steps().0 == 0, "{said}");
        forget_decoded_sound("lv-music");
        forget_decoded_sound("lv-voice");
    }

    #[test]
    fn cut_out_silences_as_the_cpp_checks_it() {
        let talk = |amplitude: f64| {
            sound(480000, move |n| {
                let speaking = n < 96000 || (192000..240000).contains(&n) || (254400..336000).contains(&n);
                if speaking {
                    amplitude * (TURN * 200.0 * n as f64 / 48000.0).sin()
                } else {
                    0.0
                }
            })
        };
        set_decoded_sound("co-camera", talk(3000.0));
        set_decoded_sound("co-mic", talk(8000.0));
        set_decoded_sound("co-music", vec![2000; 960000]);
        let mut s = state_with(300, vec![layer("Music", "co-music", 300.0), layer("Camera", "co-camera", 300.0), layer("Mic", "co-mic", 300.0)]);
        let (cuts, said) = cut_core(&mut s, &[1, 2], -40.0, 0.6, 0.15);
        let mut spans: Vec<String> = s.scene.layers.iter().map(|l| format!("{} {}-{}@{}", l.name, l.start, l.start + l.duration, l.source_offset_ms.round())).collect();
        spans.sort();
        let seen = spans.join(", ");
        assert!(cuts == 2 && s.history.steps().0 == 1, "{said}");
        assert_eq!(seen, "Camera 0-65@0, Camera 65-164@3867, Mic 0-65@0, Mic 65-164@3867, Music 0-300@0");
        assert!(s.picked.len() == 4 && said.contains("2 silences cut"), "{said}");
        let (mix, heard) = wavy_render::sound::main_sound(&s.scene, &Frames::new(&s.scene), -1, 120000, 4800);
        let power: f64 = mix.iter().map(|&v| f64::from(v) * f64::from(v)).sum();
        assert!(heard && (power / 4800.0).sqrt() > 0.15);
        s.undo();
        assert!(s.scene.layers.len() == 3 && s.scene.layers[2].duration == 300.0 && s.history.steps().0 == 0);
        let (quiet, quiet_said) = cut_core(&mut s, &[1, 2], -10.0, 0.6, 0.15);
        let (short, said) = cut_core(&mut s, &[1, 2], -40.0, 5.0, 0.15);
        assert!(quiet == 0 && quiet_said.contains("Nothing in them") && short == 0 && said.contains("long enough"), "{quiet_said} / {said}");
        assert!(s.history.steps().0 == 0 && s.scene.layers.len() == 3);
        for p in ["co-camera", "co-mic", "co-music"] {
            forget_decoded_sound(p);
        }
    }

    #[test]
    fn line_up_by_sound_as_the_cpp_checks_it() {
        const WORDS: [[f64; 4]; 9] = [[0.3, 0.5, 150.0, 0.9], [1.1, 0.3, 210.0, 0.5], [1.7, 0.8, 180.0, 1.0], [3.0, 0.4, 260.0, 0.7], [3.6, 0.6, 150.0, 0.4], [4.6, 0.2, 210.0, 1.0], [5.0, 0.9, 180.0, 0.6], [6.3, 0.5, 260.0, 0.8], [7.2, 0.3, 150.0, 0.5]];
        let speak = |t: f64| {
            for w in WORDS {
                if t >= w[0] && t < w[0] + w[1] {
                    let into = t - w[0];
                    let swell = f64::min(1.0, into / 0.01) * f64::min(1.0, (w[1] - into) / 0.01);
                    return w[3] * swell * 6000.0 * (TURN * w[2] * into).sin();
                }
            }
            0.0
        };
        let recording = |louder: f64, later: f64| sound(480000, move |n| louder * speak(n as f64 / 48000.0 - later));
        set_decoded_sound("lu-camera", recording(0.4, 0.0));
        set_decoded_sound("lu-mic", recording(1.0, 1.5));
        set_decoded_sound("lu-quiet", vec![0; 960000]);
        let mut s = state_with(300, vec![layer("Camera", "lu-camera", 300.0), layer("Mic", "lu-mic", 300.0), layer("Quiet", "lu-quiet", 300.0)]);
        let samples = voice::sound_offset(&s.scene, &Frames::new(&s.scene), 0, 1);
        assert_eq!(samples, Some(72000));
        let (moved, said) = line_up_core(&mut s, &[0, 1, 2], Some(0));
        assert!(moved == 1 && (s.scene.layers[1].start + 45.0).abs() < 1e-9 && s.scene.layers[0].start == 0.0 && s.scene.layers[2].start == 0.0 && s.history.steps().0 == 1, "{said}");
        assert!(said.contains("Mic: 1.500 s earlier") && said.contains("Quiet: no place"), "{said}");
        s.undo();
        let (back, said) = line_up_core(&mut s, &[0, 1], Some(1));
        assert!(back == 1 && s.scene.layers[1].start == 0.0 && (s.scene.layers[0].start - 45.0).abs() < 1e-9 && said.contains("later"), "{said}");
        s.undo();
        let (alone, said) = line_up_core(&mut s, &[0], Some(0));
        assert!(alone == 0 && said.contains("two or more") && s.history.steps().0 == 0, "{said}");
        for p in ["lu-camera", "lu-mic", "lu-quiet"] {
            forget_decoded_sound(p);
        }
    }
}
