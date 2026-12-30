//! Moving layers with the music (main.cpp's audioToKeyframes, pulseOnBeats,
//! lineUpLayers): a layer moved by the loudness of a song, layers pulsing on
//! the beat markers, layers started one after another a set number of
//! frames apart or on the markers.

use crate::modal::ShowModal as _;
use std::time::{Duration, Instant};

use eframe::egui::{self, RichText};
use wavy_core::edit::{self, LineUpSettings, PulseSettings, AUDIO_MOVES};
use wavy_core::project::Wtf8;

use crate::app::State;
use crate::theme;

/// Audio to Keyframes: which song, what it moves and how.
pub struct AudioKeys {
    song: Wtf8,
    target: Wtf8,
    move_kind: usize,
    strength: f64,
    smooth: f64,
    /// Waiting for the song to be read, since when.
    waiting: Option<Instant>,
}

/// Pulse on Beats.
pub struct Pulse {
    settings: PulseSettings,
}

/// Line Up in Time: on the markers or a set number of frames apart, the
/// bottom layer first, from the playhead.
pub struct LineUp {
    on_markers: bool,
    step: f64,
    every: i32,
    fill: bool,
    bottom_first: bool,
    from_playhead: bool,
}

#[derive(Default)]
pub struct Dialogs {
    pub audio: Option<AudioKeys>,
    pub pulse: Option<Pulse>,
    pub line_up: Option<LineUp>,
}

fn told(title: &str, text: &str) {
    rfd::MessageDialog::new().set_title(title).set_description(text).show();
}

/// Audio to Keyframes...: the chosen layer moved by a song of the Main.
pub fn open_audio(s: &mut State) {
    let Some(song) = s.scene.layers.iter().find(|l| l.kind == "audio") else {
        told("Audio to Keyframes", "Import a song first (File > Import Image / Video), and put it on the timeline as an audio layer.");
        return;
    };
    let Some(target) = s.chosen.filter(|&c| c < s.scene.layers.len() && s.scene.layers[c].kind != "audio") else {
        told("Audio to Keyframes", "Select the layer that should move with the music.");
        return;
    };
    s.music.audio = Some(AudioKeys { song: song.id.clone(), target: s.scene.layers[target].id.clone(), move_kind: 0, strength: AUDIO_MOVES[0].1, smooth: 0.5, waiting: None });
}

/// Pulse on Beats...: the picked layers pulse on the beat markers.
pub fn open_pulse(s: &mut State) {
    let beats = s.scene.markers.iter().filter(|m| m.beat).count();
    if s.scene.markers.is_empty() {
        told("Pulse on Beats", "There are no markers to pulse on. Detect the beats first (Main > Markers > Detect Beats from Audio\u{2026}), or add markers on the ruler with *.");
        return;
    }
    if pulse_targets(s).is_empty() {
        told("Pulse on Beats", "Select the layers that should pulse with the music.");
        return;
    }
    s.music.pulse = Some(Pulse { settings: PulseSettings { move_kind: 0, strength: 0.15, settle: 6, every: 1, hand_markers: beats == 0 } });
}

/// The picked layers that can pulse: not sound, a camera, a light or a
/// structure.
fn pulse_targets(s: &State) -> Vec<usize> {
    s.targets().into_iter().filter(|&i| !matches!(s.scene.layers[i].kind.as_bytes(), b"audio" | b"camera" | b"light" | b"structure")).collect()
}

/// Line Up in Time...: two or more picked layers one after another.
pub fn open_line_up(s: &mut State) {
    if s.targets().len() < 2 {
        told("Line Up in Time", "Select two or more layers (Ctrl+click their names) to start one after another.");
        return;
    }
    s.music.line_up = Some(LineUp { on_markers: false, step: 5.0, every: 1, fill: false, bottom_first: false, from_playhead: true });
}

/// OK and Cancel, at the foot of a dialog.
fn answer(ui: &mut egui::Ui) -> Option<bool> {
    let mut said = None;
    if let Some(ok) = crate::modal::ok_cancel(ui, "OK") {
        said = Some(ok);
    }
    said
}

/// Every frame: whichever of the dialogs is open.
pub fn show(ctx: &egui::Context, s: &mut State) {
    audio(ctx, s);
    pulse(ctx, s);
    line_up(ctx, s);
}

fn audio(ctx: &egui::Context, s: &mut State) {
    let Some(mut d) = s.music.audio.take() else { return };
    let (Some(song), Some(target)) = (s.scene.layers.iter().position(|l| l.id == d.song), s.scene.layers.iter().position(|l| l.id == d.target)) else { return };
    if let Some(since) = d.waiting {
        // The song being read: the keys written once it is.
        let path = s.scene.layers[song].path.to_string();
        match s.media.pcm(ctx, &path) {
            Some(pcm) => {
                let (kind, strength, smooth) = (d.move_kind, d.strength, d.smooth);
                let written = s.change(|scene| edit::audio_to_keyframes(scene, song, target, kind, strength, smooth, &pcm));
                s.status = if written < 0 { "The sound could not be read.".into() } else { format!("{written} keyframes written from the music.") };
            }
            None if s.media.pcm_failed(ctx, &path) || since.elapsed() > Duration::from_secs(120) => s.status = "The sound could not be read.".into(),
            None => {
                let mut keep = true;
                egui::Window::new("Audio to Keyframes").collapsible(false).resizable(false).show_modal(ctx, |ui| {
                    ui.label(format!("Reading the sound of {}\u{2026}", s.scene.layers[song].name));
                    ui.spinner();
                    if crate::modal::lone(ui, "Cancel", false) {
                        keep = false;
                    }
                });
                ctx.request_repaint_after(Duration::from_millis(100));
                if keep {
                    s.music.audio = Some(d);
                }
            }
        }
        return;
    }
    let songs: Vec<(Wtf8, String)> = s.scene.layers.iter().filter(|l| l.kind == "audio").map(|l| (l.id.clone(), l.name.to_string())).collect();
    let mut open = true;
    let mut said = None;
    egui::Window::new("Audio to Keyframes").collapsible(false).resizable(false).open(&mut open).show_modal(ctx, |ui| {
        egui::Grid::new("audio to keyframes").num_columns(2).show(ui, |ui| {
            ui.label("Song");
            let shown = songs.iter().find(|(id, _)| *id == d.song).map_or_else(String::new, |(_, n)| n.clone());
            egui::ComboBox::from_id_salt("audio song").selected_text(shown).show_ui(ui, |ui| {
                for (id, name) in &songs {
                    ui.selectable_value(&mut d.song, id.clone(), name);
                }
            });
            ui.end_row();
            ui.label("Move");
            let before = d.move_kind;
            egui::ComboBox::from_id_salt("audio move").selected_text(AUDIO_MOVES[d.move_kind].0).show_ui(ui, |ui| {
                for (k, (name, _)) in AUDIO_MOVES.iter().enumerate() {
                    ui.selectable_value(&mut d.move_kind, k, *name);
                }
            });
            if d.move_kind != before {
                d.strength = AUDIO_MOVES[d.move_kind].1;
            }
            ui.end_row();
            ui.label("Strength");
            ui.add(crate::params::DialogNumber::new(&mut d.strength).range(0.0..=1000.0).max_decimals(2)).on_hover_text("A scale ratio, an opacity share, pixels or degrees");
            ui.end_row();
            ui.label("Smoothing");
            ui.add(egui::Slider::new(&mut d.smooth, 0.0..=1.0).text("0 punchy .. 1 flowing"));
            ui.end_row();
        });
        said = answer(ui);
    });
    match said {
        Some(true) => {
            d.waiting = Some(Instant::now());
            s.music.audio = Some(d);
        }
        Some(false) => {}
        None if open => s.music.audio = Some(d),
        None => {}
    }
}

fn pulse(ctx: &egui::Context, s: &mut State) {
    let Some(mut d) = s.music.pulse.take() else { return };
    let (beats, hand) = (s.scene.markers.iter().filter(|m| m.beat).count(), s.scene.markers.iter().filter(|m| !m.beat).count());
    let mut open = true;
    let mut said = None;
    egui::Window::new("Pulse on Beats").collapsible(false).resizable(false).open(&mut open).show_modal(ctx, |ui| {
        let p = &mut d.settings;
        egui::Grid::new("pulse on beats").num_columns(2).show(ui, |ui| {
            let moves = ["Scale (pulse)", "Opacity (flash)", "Position Y (bounce)", "Rotation (kick)"];
            ui.label("Move");
            let before = p.move_kind;
            egui::ComboBox::from_id_salt("pulse move").selected_text(moves[p.move_kind.clamp(0, 3) as usize]).show_ui(ui, |ui| {
                for (k, name) in moves.iter().enumerate() {
                    ui.selectable_value(&mut p.move_kind, k as i32, *name);
                }
            });
            if p.move_kind != before {
                p.strength = [0.15, 0.7, 30.0, 6.0][p.move_kind.clamp(0, 3) as usize];
            }
            ui.end_row();
            ui.label("Strength (scale ratio, opacity share, pixels, degrees)");
            ui.add(crate::params::DialogNumber::new(&mut p.strength).range(0.0..=1000.0).max_decimals(2));
            ui.end_row();
            ui.label("Settles in");
            ui.add(crate::params::DialogNumber::new(&mut p.settle).range(1..=240).suffix(" frames"));
            ui.end_row();
            ui.label("On");
            let everies = [(1, "Every beat"), (2, "Every 2nd beat"), (4, "Every 4th beat"), (8, "Every 8th beat")];
            let shown = everies.iter().find(|(n, _)| *n == p.every).map_or("", |(_, t)| *t);
            egui::ComboBox::from_id_salt("pulse every").selected_text(shown).show_ui(ui, |ui| {
                for (n, text) in everies {
                    ui.selectable_value(&mut p.every, n, text);
                }
            });
            ui.end_row();
        });
        ui.add_enabled(beats > 0 && hand > 0, egui::Checkbox::new(&mut p.hand_markers, "Pulse on the markers placed by hand too"));
        ui.label(RichText::new(format!("{beats} beat markers, {hand} placed by hand. The layer's keys on that property are replaced.")).size(11.0).color(theme::QUIET()));
        said = answer(ui);
    });
    match said {
        Some(true) => {
            let targets = pulse_targets(s);
            let settings = d.settings.clone();
            let written = s.change(|scene| {
                let markers = scene.markers.clone();
                targets.iter().map(|&i| edit::pulse_on_markers(std::sync::Arc::make_mut(&mut scene.layers[i]), &markers, &settings)).sum::<i32>()
            });
            s.status = if written > 0 { format!("{written} keyframes written on the beat.") } else { "No marker falls inside the selected layers.".into() };
        }
        Some(false) => {}
        None if open => s.music.pulse = Some(d),
        None => {}
    }
}

fn line_up(ctx: &egui::Context, s: &mut State) {
    let Some(mut d) = s.music.line_up.take() else { return };
    let mut open = true;
    let mut said = None;
    egui::Window::new("Line Up in Time").collapsible(false).resizable(false).open(&mut open).show_modal(ctx, |ui| {
        egui::Grid::new("line up in time").num_columns(2).show(ui, |ui| {
            ui.label("Each starts");
            ui.add_enabled_ui(!s.scene.markers.is_empty(), |ui| {
                egui::ComboBox::from_id_salt("line up how").selected_text(if d.on_markers { "On the markers (beats)" } else { "A set number of frames apart" }).show_ui(ui, |ui| {
                    ui.selectable_value(&mut d.on_markers, false, "A set number of frames apart");
                    ui.selectable_value(&mut d.on_markers, true, "On the markers (beats)");
                });
            });
            ui.end_row();
            ui.label("Apart by");
            ui.add(crate::params::DialogNumber::new(&mut d.step).range(-600.0..=600.0).max_decimals(0).suffix(" frames"));
            ui.end_row();
            // On each bar rather than every beat: every so many markers.
            ui.label("On every");
            let suffix = if d.every == 1 { " marker" } else { " markers" };
            ui.add_enabled(d.on_markers, crate::params::DialogNumber::new(&mut d.every).range(1..=64).suffix(suffix));
            ui.end_row();
            ui.label("Order");
            egui::ComboBox::from_id_salt("line up order").selected_text(if d.bottom_first { "Bottom layer first" } else { "Top layer first" }).show_ui(ui, |ui| {
                ui.selectable_value(&mut d.bottom_first, false, "Top layer first");
                ui.selectable_value(&mut d.bottom_first, true, "Bottom layer first");
            });
            ui.end_row();
            ui.label("The first starts");
            egui::ComboBox::from_id_salt("line up from").selected_text(if d.from_playhead { "At the playhead" } else { "Where the first of them starts now" }).show_ui(ui, |ui| {
                ui.selectable_value(&mut d.from_playhead, true, "At the playhead");
                ui.selectable_value(&mut d.from_playhead, false, "Where the first of them starts now");
            });
            ui.end_row();
            ui.label("");
            ui.checkbox(&mut d.fill, "Each lasts until the next one starts").on_hover_text("A picture is lengthened or shortened to meet the next; footage is only shortened.");
            ui.end_row();
        });
        ui.label(format!("{} layers. Each moves whole, its keyframes and footage with it.", s.targets().len()));
        said = answer(ui);
    });
    match said {
        Some(true) => {
            let mut order = s.targets();
            order.sort_unstable();
            if d.bottom_first {
                order.reverse();
            }
            let Some(&first) = order.first() else { return };
            let settings = LineUpSettings { from: if d.from_playhead { s.scene.frame.round() } else { s.scene.layers[first].start }, step: d.step, on_markers: d.on_markers, every: d.every, fill: d.fill };
            let moved = s.change(|scene| {
                let markers = scene.markers.clone();
                edit::line_up_in_time(&mut scene.layers, &order, &markers, &settings)
            });
            s.status = format!("{moved} layers lined up in time.");
        }
        Some(false) => {}
        None if open => s.music.line_up = Some(d),
        None => {}
    }
}
