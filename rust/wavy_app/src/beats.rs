//! Detect Beats from Audio (main.cpp's detectBeatMarkers): the beat of a
//! sound layer found (`wavy_core::beats`) and put down as beat markers -- at
//! the tempo that fits best or another it could also be heard as, on every
//! beat, every second or every fourth, the beat markers found before
//! replaced or kept. Markers placed by hand always stay.

use crate::modal::ShowModal as _;
use std::sync::Arc;
use std::time::{Duration, Instant};

use eframe::egui::{self, RichText};
use wavy_core::beats::BeatAnalysis;
use wavy_core::project::{Marker, Scene, Wtf8};
use wavy_media::waveform::AudioPeaks;

use crate::app::State;
use crate::theme;

/// The dialog: whose sound, what was found, what is chosen.
pub struct Dialog {
    layer: Wtf8,
    name: String,
    path: String,
    peaks: Option<Arc<AudioPeaks>>,
    found: BeatAnalysis,
    chosen: BeatAnalysis,
    choices: Vec<f64>,
    tempo: usize,
    every: usize,
    replace: bool,
    began: Instant,
}

/// The layer whose beat is wanted: the chosen one if it has sound, else the
/// first Audio layer, else the first video.
fn source(scene: &Scene, chosen: Option<usize>) -> Option<usize> {
    let has_sound = |i: usize| {
        let l = &scene.layers[i];
        (l.kind == "audio" || l.kind == "video") && !l.path.is_empty()
    };
    if let Some(c) = chosen.filter(|&c| c < scene.layers.len() && has_sound(c)) {
        return Some(c);
    }
    (0..scene.layers.len()).find(|&i| has_sound(i) && scene.layers[i].kind == "audio").or_else(|| (0..scene.layers.len()).find(|&i| has_sound(i)))
}

/// The beats in the Main's frames, where the layer plays them: whole frames,
/// inside the layer and the Main, each later than the last.
pub fn frames_of(scene: &Scene, layer: usize, analysis: &BeatAnalysis) -> Vec<f64> {
    let audio = &scene.layers[layer];
    let fps = f64::from(scene.fps.max(1));
    let mut frames: Vec<f64> = Vec::new();
    for &seconds in &analysis.beats {
        let f = (audio.start + (seconds - audio.source_offset_ms / 1000.0) * fps).round();
        if f >= audio.start.max(0.0) && f < audio.start + audio.duration && f < f64::from(scene.frames) && frames.last().is_none_or(|&last| f > last) {
            frames.push(f);
        }
    }
    frames
}

/// The tempos offered: what fits best first, then what it could also be
/// heard as -- music does not always settle whether its beat is this or
/// twice this.
pub fn tempo_choices(found: &BeatAnalysis) -> Vec<f64> {
    let mut choices: Vec<f64> = Vec::new();
    let mut offer = |bpm: f64| {
        if !(40.0..=240.0).contains(&bpm) || choices.iter().any(|&c| (c - bpm).abs() < bpm * 0.02) {
            return;
        }
        choices.push(bpm);
    };
    offer(found.bpm);
    for &(t, _) in &found.tempos {
        offer(t);
    }
    offer(found.bpm * 2.0);
    offer(found.bpm / 2.0);
    choices
}

/// Markers on every `every`th of these frames, the first named by its tempo;
/// the beat markers found before taken away first, when `replace`.
pub fn place_markers(scene: &mut Scene, frames: &[f64], bpm: f64, every: usize, replace: bool) -> usize {
    if replace {
        scene.markers.retain(|m| !m.beat);
    }
    let mut placed = 0;
    for &frame in frames.iter().step_by(every.max(1)) {
        let label = if placed == 0 { Wtf8::from(format!("{bpm:.1} BPM")) } else { Wtf8::new() };
        scene.markers.push(Marker { frame, label, beat: true, ..Default::default() });
        placed += 1;
    }
    scene.markers.sort_by(|a, b| a.frame.total_cmp(&b.frame));
    placed
}

/// Detect Beats from Audio...: the dialog opened on the layer whose beat is wanted.
pub fn open(s: &mut State) {
    let Some(li) = source(&s.scene, s.chosen) else {
        rfd::MessageDialog::new()
            .set_title("Detect Beats")
            .set_description("Add an Audio layer (or a video with sound) first: the beat is found in its sound.")
            .show();
        return;
    };
    let l = &s.scene.layers[li];
    s.beats = Some(Dialog {
        layer: l.id.clone(),
        name: l.name.to_string(),
        path: l.path.to_string(),
        peaks: None,
        found: BeatAnalysis::default(),
        chosen: BeatAnalysis::default(),
        choices: Vec::new(),
        tempo: 0,
        every: 1,
        replace: true,
        began: Instant::now(),
    });
}

/// Every frame: the sound read (in the background), then the dialog.
pub fn show(ctx: &egui::Context, s: &mut State) {
    let Some(mut d) = s.beats.take() else { return };
    let Some(li) = s.scene.layers.iter().position(|l| l.id == d.layer) else { return };
    if d.peaks.is_none() {
        match s.media.peaks(ctx, &d.path) {
            Some(peaks) => {
                d.found = peaks.beats(0.0);
                d.chosen = d.found.clone();
                d.choices = tempo_choices(&d.found);
                let frames = frames_of(&s.scene, li, &d.found);
                if d.found.bpm <= 0.0 || frames.len() < 2 {
                    rfd::MessageDialog::new().set_title("Detect Beats").set_description(format!("No steady beat was found in {}.", d.name)).show();
                    return;
                }
                d.every = if frames.len() > 400 { 4 } else { 1 };
                d.peaks = Some(peaks);
            }
            None if s.media.soundless(&d.path) || d.began.elapsed() > Duration::from_secs(120) => {
                rfd::MessageDialog::new()
                    .set_title("Detect Beats")
                    .set_level(rfd::MessageLevel::Warning)
                    .set_description(format!("The sound of {} could not be read.", d.name))
                    .show();
                return;
            }
            None => {
                let mut keep = true;
                egui::Window::new("Detect Beats").collapsible(false).resizable(false).show_modal(ctx, |ui| {
                    ui.label(format!("Reading the sound of {}\u{2026}", d.name));
                    ui.spinner();
                    if crate::modal::lone(ui, "Cancel", false) {
                        keep = false;
                    }
                });
                ctx.request_repaint_after(Duration::from_millis(100));
                if keep {
                    s.beats = Some(d);
                }
                return;
            }
        }
    }
    let frames = frames_of(&s.scene, li, &d.chosen);
    let mut open = true;
    let mut answer = None;
    egui::Window::new("Detect Beats").collapsible(false).resizable(false).open(&mut open).show_modal(ctx, |ui| {
        ui.label(RichText::new(format!("{:.1} BPM  \u{B7}  {} beats in {}", d.chosen.bpm, frames.len(), d.name)).strong());
        ui.horizontal(|ui| {
            ui.label("Tempo");
            let named = |i: usize, bpm: f64| if i == 0 { format!("{bpm:.1} BPM (fits best)") } else { format!("{bpm:.1} BPM") };
            let shown = d.choices.get(d.tempo).map_or_else(String::new, |&b| named(d.tempo, b));
            let mut picked = d.tempo;
            egui::ComboBox::from_id_salt("beat tempo").selected_text(shown).width(200.0).show_ui(ui, |ui| {
                for (i, &bpm) in d.choices.iter().enumerate() {
                    ui.selectable_value(&mut picked, i, named(i, bpm));
                }
            });
            if picked != d.tempo {
                d.tempo = picked;
                d.chosen = match (picked, &d.peaks) {
                    (0, _) | (_, None) => d.found.clone(),
                    (_, Some(peaks)) => peaks.beats(d.choices[picked]),
                };
            }
        });
        let everies = [(1, "A marker on every beat"), (2, "On every second beat"), (4, "On every fourth beat (about once a bar)")];
        let shown = everies.iter().find(|(n, _)| *n == d.every).map_or("", |(_, t)| *t);
        egui::ComboBox::from_id_salt("beat every").selected_text(shown).width(280.0).show_ui(ui, |ui| {
            for (n, text) in everies {
                ui.selectable_value(&mut d.every, n, text);
            }
        });
        ui.checkbox(&mut d.replace, "Replace beat markers found before (markers placed by hand stay)");
        if let Some(ok) = crate::modal::buttons(ui, "OK", frames.len() >= 2) {
            answer = Some(ok);
        }
        ui.label(RichText::new("Hold Shift while dragging layers, keys or the playhead to snap to them.").size(11.0).color(theme::QUIET()));
    });
    match answer {
        Some(true) => {
            let (bpm, every, replace) = (d.chosen.bpm, d.every, d.replace);
            let placed = s.change(|scene| place_markers(scene, &frames, bpm, every, replace));
            s.status = format!("{bpm:.1} BPM: {placed} beat markers placed.");
        }
        Some(false) => {}
        None if open => s.beats = Some(d),
        None => {}
    }
}

/// `--beats <sound> [--tempo <bpm>]`: the beat of a song, or of a video's sound, as the
/// dialog finds it, for a script that sets a film to it. One object of JSON: how long the
/// sound is, the tempo, every beat with how sharp the sound is on it, and the tempos it
/// could also be heard as with how well each fits.
pub fn print(args: &[std::ffi::OsString]) -> Option<i32> {
    let after = |name: &str| args.iter().position(|a| a == name).map(|i| args.get(i + 1).map(|a| a.to_string_lossy().into_owned()));
    let Some(path) = after("--beats")? else { return Some(2) };
    let tempo = after("--tempo").flatten().and_then(|v| v.trim().parse().ok()).unwrap_or(0.0);
    let sounds = wavy_media::sound::Sounds::new(|| {});
    let pcm = loop {
        match sounds.get(&path) {
            Some(pcm) => break pcm,
            None if sounds.pending(&path) => std::thread::sleep(Duration::from_millis(5)),
            None => {
                eprintln!("{path}: its sound could not be read");
                return Some(3);
            }
        }
    };
    println!("{}", told(&AudioPeaks::of_pcm(&pcm), tempo));
    Some(0)
}

/// The beat in these levels, as JSON.
fn told(peaks: &AudioPeaks, tempo: f64) -> String {
    let found = peaks.beats(tempo);
    let list = |values: &mut dyn Iterator<Item = String>| values.collect::<Vec<_>>().join(",");
    let beats = list(&mut found.beats.iter().map(|v| format!("{v:.4}")));
    let strengths = list(&mut found.strengths.iter().map(|v| format!("{v:.2}")));
    let tempos = list(&mut found.tempos.iter().map(|(bpm, fits)| format!("[{bpm:.3},{fits:.3}]")));
    format!("{{\"seconds\":{:.3},\"bpm\":{:.3},\"beats\":[{beats}],\"strengths\":[{strengths}],\"tempos\":[{tempos}]}}", peaks.seconds(), found.bpm)
}

#[cfg(test)]
mod tests {
    use super::*;
    use wavy_core::project::Json;

    /// What a script is told of a kick every 0.6 seconds, from the third on: numbers that
    /// can be read back, at the times they are heard.
    #[test]
    fn a_script_is_told_the_beat() {
        let mut pcm = vec![0i16; 48_000 * 2 * 24];
        for kick in 0..34 {
            let from = ((3.0 + 0.6 * f64::from(kick)) * 48_000.0) as usize;
            for i in 0..4_800 {
                let t = i as f64 / 48_000.0;
                let v = ((t * 80.0 * std::f64::consts::TAU).sin() * (-t * 40.0).exp() * 24_000.0) as i16;
                pcm[(from + i) * 2] = v;
                pcm[(from + i) * 2 + 1] = v;
            }
        }
        let text = told(&AudioPeaks::of_pcm(&pcm), 0.0);
        let doc = wavy_core::json::parse(text.as_bytes());
        let said = Json::read(&doc, doc.root());
        let value = |v: &Json| match v {
            Json::Integer(i) => *i as f64,
            Json::Double(d) => *d,
            _ => panic!("{text}"),
        };
        let said = said.as_object().unwrap_or_else(|| panic!("{text}"));
        let number = |name: &str| value(said.get(name).unwrap_or_else(|| panic!("{name} in {text}")));
        assert!((number("seconds") - 24.0).abs() < 0.01 && (number("bpm") - 100.0).abs() < 0.5, "{text}");
        let beats: Vec<f64> = said.get("beats").and_then(Json::as_array).expect("beats").iter().map(value).collect();
        assert!(beats.len() >= 30, "{text}");
        assert!(beats.iter().map(|t| (t - 3.0) / 0.6).all(|k| (k - k.round()).abs() * 0.6 < 0.02), "{text}");
    }

    /// The dialog itself, on a song whose hats are on the beat and whose chords
    /// come late: opened, waited for, OK pressed, and a marker is on the very
    /// frame of every beat.
    #[test]
    fn ok_puts_a_marker_on_the_frame_of_every_beat() {
        let (first, beat, seconds) = (0.7324, 60.0 / 100.72, 40.0);
        let truth: Vec<f64> = (0..65).map(|k| first + beat * f64::from(k)).collect();
        let mut pcm = vec![0i16; (seconds * 48_000.0) as usize * 2];
        for (k, &at) in truth.iter().enumerate() {
            let late = 0.006 + 0.004 * ((k * 7) % 6) as f64;
            let (chord, hat) = (((at + late) * 48_000.0) as usize, (at * 48_000.0).ceil() as usize);
            for i in 0..19_200 {
                let t = i as f64 / 48_000.0;
                let v = (t / 0.012).min(1.0) * (-t * 7.0).exp() * 9000.0 * ((t * 220.0 * std::f64::consts::TAU).sin() + (t * 73.4 * std::f64::consts::TAU).sin());
                for side in 0..2 {
                    pcm[(chord + i) * 2 + side] += v as i16;
                    // Every other sample up and down: all treble.
                    pcm[(hat + i) * 2 + side] += ((-t * 100.0).exp() * if i % 2 == 0 { 1800.0 } else { -1800.0 }) as i16;
                }
            }
        }
        let song = std::env::temp_dir().join(format!("wavy-flo-beats-{}.wav", std::process::id()));
        let mut file = Vec::new();
        wavy_media::audio::wav_header(&mut file, pcm.len() as u32 * 2).expect("a head");
        file.extend(pcm.iter().flat_map(|v| v.to_le_bytes()));
        std::fs::write(&song, file).expect("a song");

        let mut s = State::for_tests();
        let li = s.change(|scene| {
            scene.fps = 60;
            scene.frames = 2400;
            scene.layers.clear();
            let li = wavy_core::edit::add_layer(scene, "audio", &Wtf8::new()).expect("a layer");
            let l = Arc::make_mut(&mut scene.layers[li]);
            (l.path, l.start, l.duration) = (Wtf8::from(song.to_string_lossy().as_ref()), 0.0, 2400.0);
            li
        });
        s.chosen = Some(li);
        open(&mut s);
        let ctx = egui::Context::default();
        let pass = |s: &mut State, events: Vec<egui::Event>| {
            let mut out = ctx.run_ui(egui::RawInput { events, ..Default::default() }, |ui| show(ui.ctx(), s));
            out.textures_delta.clear();
            out
        };
        let began = Instant::now();
        while s.beats.as_ref().is_some_and(|d| d.peaks.is_none()) && began.elapsed() < Duration::from_secs(20) {
            pass(&mut s, Vec::new());
            std::thread::sleep(Duration::from_millis(5));
        }
        let _ = std::fs::remove_file(&song);
        let bpm = s.beats.as_ref().expect("the dialog").chosen.bpm;
        assert!((bpm - 100.72).abs() < 0.01, "{bpm}");
        // Where OK stands, once the window has settled in the middle.
        let mut ok = None;
        for _ in 0..4 {
            ok = pass(&mut s, Vec::new()).shapes.iter().find_map(|c| match &c.shape {
                egui::Shape::Text(t) if t.galley.text() == "OK" => Some(t.pos + t.galley.size() / 2.0),
                _ => None,
            });
        }
        let ok = ok.expect("an OK button");
        let press = |pressed| egui::Event::PointerButton { pos: ok, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
        pass(&mut s, vec![egui::Event::PointerMoved(ok)]);
        pass(&mut s, vec![press(true)]);
        pass(&mut s, vec![press(false)]);
        assert!(s.beats.is_none(), "closed by OK");
        let frames: Vec<f64> = s.scene.markers.iter().filter(|m| m.beat).map(|m| m.frame).collect();
        assert!((63..=67).contains(&frames.len()), "{}", frames.len());
        let on: Vec<f64> = truth.iter().map(|t| (t * 60.0).round()).collect();
        let missing: Vec<&f64> = on.iter().filter(|f| !frames.contains(f)).collect();
        assert!(missing.is_empty(), "no marker on {missing:?}");
    }

    /// Beats of a sound layer as Main frames, the tempos offered, and the
    /// markers put down on every second beat in place of the old beat ones.
    #[test]
    fn beats_become_markers() {
        let mut scene = Scene::default();
        let li = wavy_core::edit::add_layer(&mut scene, "audio", &Wtf8::new()).expect("a layer");
        {
            let l = Arc::make_mut(&mut scene.layers[li]);
            l.start = 30.0;
            l.duration = 120.0;
            l.source_offset_ms = 500.0;
        }
        // At 30 fps, the sound's second 1.0 plays at frame 30 + (1.0 - 0.5) * 30 = 45.
        let found = BeatAnalysis { bpm: 120.0, beats: vec![0.4, 1.0, 1.5, 2.0, 2.5, 9.0], strengths: vec![], tempos: vec![(120.0, 1.0), (60.0, 0.5)] };
        scene.fps = 30;
        let frames = frames_of(&scene, li, &found);
        assert_eq!(frames, vec![45.0, 60.0, 75.0, 90.0]);
        assert_eq!(tempo_choices(&found), vec![120.0, 60.0, 240.0]);
        scene.markers = vec![Marker { frame: 10.0, label: Wtf8::from("hand"), beat: false, ..Default::default() }, Marker { frame: 20.0, label: Wtf8::new(), beat: true, ..Default::default() }];
        assert_eq!(place_markers(&mut scene, &frames, 120.0, 2, true), 2);
        let got: Vec<(f64, String, bool)> = scene.markers.iter().map(|m| (m.frame, m.label.to_string(), m.beat)).collect();
        assert_eq!(got, vec![(10.0, "hand".into(), false), (45.0, "120.0 BPM".into(), true), (75.0, String::new(), true)]);
    }
}
