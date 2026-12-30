//! Layer > Import Lyrics... and Layer > Lyric Motion... (main.cpp's
//! importLyrics, lyricMotion and tapLyricTimes): a song's words as text
//! layers at their times, or laid out as moving type in time with the song
//! (wavy_core::lyrics). Lines without times are fitted to the song as a
//! first draft, or tapped in by ear while it plays.

use crate::modal::ShowModal as _;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use eframe::egui::{self, RichText};
use wavy_core::lyrics::{self, LyricCue, LyricMotionOptions};
use wavy_core::project::{Color, Layer, Wtf8, MAX_LAYERS_PER_COMPOSITION};
use wavy_core::subtitles;
use wavy_media::sound::Song;
use wavy_media::waveform::{AudioPeaks, PER_SECOND};

use crate::app::State;
use crate::dialogs::{Ask, Then};
use crate::theme;

const TIMINGS: [&str; 3] = ["Times from the lyrics or the .times file", "Fit to the song (a first draft)", "Tap them in now..."];
const STYLES: [&str; 3] = ["By the music: quiet lines written on, loud lines punched in", "Always written on", "Always punched in"];

fn told(title: &str, text: &str) {
    rfd::MessageDialog::new().set_title(title).set_description(text).show();
}

fn warned(title: &str, text: &str) {
    rfd::MessageDialog::new().set_title(title).set_level(rfd::MessageLevel::Warning).set_description(text).show();
}

/// A file's text (bad UTF-8 replaced, as Qt's fromUtf8 does), when it can be
/// read and is no bigger than `most` bytes.
fn read_text(path: &str, most: u64) -> Option<String> {
    if std::fs::metadata(path).ok()?.len() > most {
        return None;
    }
    std::fs::read(path).ok().map(|b| String::from_utf8_lossy(&b).into_owned())
}

fn lyrics_file(title: &str) -> Option<PathBuf> {
    rfd::FileDialog::new().set_title(title).add_filter("Lyrics and subtitles", &["lrc", "srt", "vtt", "ass", "ssa", "txt"]).add_filter("All files", &["*"]).pick_file()
}

/// The layers just put on top of the stack: the top one chosen.
fn top_chosen(s: &mut State, count: usize) {
    s.chosen = (count > 0).then_some(0);
    s.picked.clear();
    s.keys.clear();
}

/// The style question's answer that takes every style.
pub const EVERY_STYLE: &str = "Every style";

/// Import Lyrics...: an .lrc, .srt, .vtt, .ass or .txt read, a text layer for
/// each line. An .ass whose lines come in several styles -- the words, their
/// romaji, a translation -- is asked which of them to set.
pub fn import(s: &mut State) {
    let Some(path) = lyrics_file("Import lyrics") else { return };
    let Some(content) = read_text(&path.to_string_lossy(), 4 << 20) else {
        warned("Import lyrics", "The file cannot be read or is too large.");
        return;
    };
    if subtitles::looks_like_ass(&content) {
        let styles = subtitles::ass_lyric_styles(&content);
        if styles.len() > 1 {
            let mut choices = vec![EVERY_STYLE.to_string()];
            choices.extend(styles);
            s.dialogs.ask = Some(Ask::choose("Import lyrics", "The file's lines are set in several styles. Import:", choices, 1, Then::LyricStyle { content }));
            return;
        }
    }
    import_lines(s, &content, "");
}

/// The lines of a lyrics file placed, an .ass in one style or (empty) all.
pub fn import_lines(s: &mut State, content: &str, style: &str) {
    let (lines, timed) = lyrics::parse_lyric_lines(content, style);
    if lines.is_empty() {
        told("Import lyrics", "No lyric lines were found in that file.");
        return;
    }
    let (made, sung) = lyrics::import_lyric_layers(&s.scene, &lines, timed);
    if s.scene.layers.len() + made.len() > MAX_LAYERS_PER_COMPOSITION {
        warned("Import lyrics", "That many lines would take this Main past the most layers it can carry.");
        return;
    }
    let count = made.len();
    if count > 0 {
        let group = s.group.clone();
        // The first line ends up on top of the stack and the last at the
        // bottom, the order they are read in.
        s.change(|scene| lyrics::place_on_top(scene, made.into_iter().rev().collect(), &group));
        top_chosen(s, count);
    }
    s.status = if !timed {
        format!("{count} lyric lines spread evenly: the file has no [mm:ss] times, so add them to line them up with the song.")
    } else if sung > 0 {
        format!("{count} lyric lines placed at their times; {sung} of them colour their words as they are sung (their Sung animation).")
    } else {
        format!("{count} lyric lines placed at their times.")
    };
}

/// Lyric Motion: the song, the words and how they are to move.
pub struct Motion {
    song: Wtf8,
    path: String,
    pasted: String,
    times_path: String,
    timing: usize,
    style: usize,
    font: String,
    key_font: String,
    accent: [u8; 3],
    snap: bool,
    cues: Vec<LyricCue>,
    timed: bool,
    times: Vec<f64>,
    about: String,
    stage: Stage,
}

enum Stage {
    Asking,
    Tapping(Tap),
    /// The song being read for its beat and its loud parts, since when.
    Reading(Instant),
}

/// Tap Timing: when each line was tapped (-1 not yet), the next one to tap,
/// the song playing (and how long it is, in seconds).
struct Tap {
    taps: Vec<f64>,
    next: usize,
    song: Option<(Song, f64)>,
    /// Play was pressed while the song was still being read.
    asked: bool,
    /// The next line to be scrolled to.
    scroll: bool,
}

/// The first .times file in a folder, by name.
fn first_times_file(dir: &Path) -> Option<String> {
    let mut found: Vec<PathBuf> = std::fs::read_dir(dir)
        .ok()?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.is_file() && p.extension().is_some_and(|x| x.eq_ignore_ascii_case("times")))
        .collect();
    found.sort();
    found.first().map(|p| p.to_string_lossy().into_owned())
}

/// Lyric Motion...: the dialog, on the Main's first Audio layer.
pub fn open_motion(s: &mut State) {
    let Some(song) = s.scene.layers.iter().find(|l| l.kind == "audio") else {
        told("Lyric Motion", "Import the song first (File > Import Image / Video) and put it on the timeline as an audio layer.");
        return;
    };
    // When each line begins, kept apart from the words: one beside the
    // project is taken as given.
    let times_path = s.path.as_deref().and_then(Path::parent).and_then(first_times_file).unwrap_or_default();
    s.lyrics = Some(Motion {
        song: song.id.clone(),
        path: String::new(),
        pasted: String::new(),
        times_path,
        timing: 0,
        style: 0,
        font: "Yu Gothic".into(),
        key_font: "Yu Gothic".into(),
        accent: [0xff, 0x7f, 0xae],
        snap: false,
        cues: Vec::new(),
        timed: false,
        times: Vec::new(),
        about: "No words yet.".into(),
        stage: Stage::Asking,
    });
    // The font list read meanwhile.
    let _ = wavy_render::fonts::catalog();
}

/// The words and the times read again, from what is pasted or the file.
fn load(d: &mut Motion) {
    d.cues.clear();
    let mut words = d.pasted.clone();
    if words.trim().is_empty() && !d.path.is_empty() {
        match read_text(&d.path, 4 << 20) {
            Some(text) => words = text,
            None => {
                d.about = "That file cannot be read.".into();
                return;
            }
        }
    }
    (d.cues, d.timed) = lyrics::parse_lyric_cues(&words);
    d.times.clear();
    if !d.times_path.is_empty() {
        if let Some(text) = read_text(&d.times_path, (1 << 20) - 1) {
            d.times = lyrics::parse_lyric_times(&text);
        }
    }
    let n = d.cues.len();
    let from_times = !d.timed && n > 0 && d.times.len() >= n;
    d.about = if n == 0 {
        "No lyric lines yet.".into()
    } else if d.timed {
        format!("{n} lines with their times.")
    } else if from_times {
        format!("{n} lines, timed by {} ({} times).", wavy_script::paths::file_name(&d.times_path), d.times.len())
    } else if !d.times.is_empty() {
        format!("{n} lines but only {} times: fit them to the song, or tap them in.", d.times.len())
    } else {
        format!("{n} lines without times: fit them to the song, or tap them in.")
    };
    d.timing = if d.timed || from_times { 0 } else { 1 };
}

/// A family from the font list (QFontComboBox); typed while the list is
/// still being read.
fn font_choice(ui: &mut egui::Ui, id: &str, font: &mut String, catalog: Option<&wavy_render::fonts::Catalog>) {
    let Some(catalog) = catalog else {
        ui.add(egui::TextEdit::singleline(font).desired_width(240.0));
        return;
    };
    egui::ComboBox::from_id_salt(id).selected_text(font.as_str()).width(240.0).height(320.0).show_ui(ui, |ui| {
        for f in &catalog.families {
            ui.selectable_value(font, f.name.clone(), &f.name);
        }
    });
}

fn choice(ui: &mut egui::Ui, id: &str, at: &mut usize, items: &[&str], width: f32) {
    egui::ComboBox::from_id_salt(id).selected_text(items[*at]).width(width).show_ui(ui, |ui| {
        for (i, item) in items.iter().enumerate() {
            ui.selectable_value(at, i, *item);
        }
    });
}

/// "m:ss.xx".
fn clock(seconds: f64) -> String {
    format!("{}:{:05.2}", (seconds / 60.0) as i64, seconds % 60.0)
}

/// Before the panels see the keyboard: Space taps the next line in, while
/// Tap Timing is open, and Backspace takes the last tap back. Whether it is
/// open (the other shortcuts then wait).
pub fn tap_keys(ctx: &egui::Context, s: &mut State) -> bool {
    let Some(Motion { stage: Stage::Tapping(t), .. }) = s.lyrics.as_mut() else { return false };
    let (space, back) = ctx.input_mut(|i| (i.consume_key(egui::Modifiers::NONE, egui::Key::Space), i.consume_key(egui::Modifiers::NONE, egui::Key::Backspace)));
    let position = t.song.as_ref().map_or(0.0, |(song, _)| song.position());
    let playing = t.song.as_ref().is_some_and(|(_, length)| position < *length);
    if space && playing && t.next < t.taps.len() {
        // A tap lands a moment after the line begins; take back the usual reaction.
        t.taps[t.next] = (position - 0.12).max(0.0);
        t.next += 1;
        t.scroll = true;
    }
    if back && t.next > 0 {
        t.next -= 1;
        t.taps[t.next] = -1.0;
        t.scroll = true;
    }
    true
}

/// Every frame: the dialog, Tap Timing, or the song being read.
pub fn show(ctx: &egui::Context, s: &mut State) {
    let Some(mut d) = s.lyrics.take() else { return };
    let Some(li) = s.scene.layers.iter().position(|l| l.id == d.song) else { return };
    let path = s.scene.layers[li].path.to_string();
    let keep = match d.stage {
        Stage::Asking => asking(ctx, s, &mut d, &path),
        Stage::Tapping(_) => tapping(ctx, s, &mut d, &path),
        Stage::Reading(since) => match s.media.peaks(ctx, &path) {
            Some(peaks) => {
                make(s, &mut d, li, &peaks);
                false
            }
            None if s.media.soundless(&path) || since.elapsed() > Duration::from_secs(120) => {
                warned("Lyric Motion", &format!("The sound of {} could not be read.", s.scene.layers[li].name));
                false
            }
            None => {
                let mut keep = true;
                egui::Window::new("Lyric Motion").collapsible(false).resizable(false).show_modal(ctx, |ui| {
                    ui.label("Reading the song for its beat and its loud parts\u{2026}");
                    ui.spinner();
                    if crate::modal::lone(ui, "Cancel", false) {
                        keep = false;
                    }
                });
                ctx.request_repaint_after(Duration::from_millis(100));
                keep
            }
        },
    };
    if keep {
        s.lyrics = Some(d);
    }
}

fn asking(ctx: &egui::Context, s: &mut State, d: &mut Motion, path: &str) -> bool {
    // The song read ahead, while the words are chosen.
    let _ = s.media.peaks(ctx, path);
    let catalog = wavy_render::fonts::catalog();
    if catalog.is_none() {
        ctx.request_repaint_after(Duration::from_millis(200));
    }
    let mut open = true;
    let mut said = None;
    let mut reload = false;
    egui::Window::new("Lyric Motion").collapsible(false).resizable(false).open(&mut open).show_modal(ctx, |ui| {
        egui::Grid::new("lyric motion").num_columns(2).spacing([10.0, 6.0]).show(ui, |ui| {
            ui.label("Lyrics");
            ui.horizontal(|ui| {
                reload |= ui.add(egui::TextEdit::singleline(&mut d.path).hint_text("An .lrc, .srt or .ass with times, or a .txt with one line each").desired_width(330.0)).lost_focus();
                if ui.button("Browse...").clicked() {
                    if let Some(p) = lyrics_file("Lyrics") {
                        d.path = p.to_string_lossy().into_owned();
                        reload = true;
                    }
                }
            });
            ui.end_row();
            ui.label("Or paste");
            let words = ui.add(egui::TextEdit::multiline(&mut d.pasted).hint_text("...or paste the words here, one line each").desired_rows(9).desired_width(410.0));
            crate::modal::keep_enter(ui, &words);
            reload |= words.changed();
            ui.end_row();
            ui.label("");
            ui.label(RichText::new(&d.about).color(theme::QUIET()));
            ui.end_row();
            ui.label("Times");
            ui.horizontal(|ui| {
                reload |= ui.add(egui::TextEdit::singleline(&mut d.times_path).hint_text("A .times file: when each line begins (optional)").desired_width(330.0)).lost_focus();
                if ui.button("Browse...").clicked() {
                    if let Some(p) = rfd::FileDialog::new().set_title("Times").add_filter("Times", &["times", "txt"]).add_filter("All files", &["*"]).pick_file() {
                        d.times_path = p.to_string_lossy().into_owned();
                        reload = true;
                    }
                }
            });
            ui.end_row();
            ui.label("Timing");
            choice(ui, "lyric timing", &mut d.timing, &TIMINGS, 330.0);
            ui.end_row();
            ui.label("Style");
            choice(ui, "lyric style", &mut d.style, &STYLES, 410.0);
            ui.end_row();
            ui.label("Words");
            font_choice(ui, "lyric words font", &mut d.font, catalog.as_deref());
            ui.end_row();
            ui.label("Key characters");
            font_choice(ui, "lyric key font", &mut d.key_font, catalog.as_deref());
            ui.end_row();
            ui.label("Highlight");
            ui.horizontal(|ui| {
                crate::theme::rgb_button(ui, &mut d.accent, "Highlight colour");
                let [r, g, b] = d.accent;
                ui.label(format!("#{r:02x}{g:02x}{b:02x}"));
            });
            ui.end_row();
        });
        ui.checkbox(&mut d.snap, "Start lines on the nearest half beat");
        if let Some(ok) = crate::modal::ok_cancel(ui, "OK") {
            said = Some(ok);
        }
    });
    if reload {
        load(d);
    }
    match said {
        Some(true) => {
            if d.cues.is_empty() {
                return false;
            }
            if d.timing == 0 && !d.timed && lyrics::apply_lyric_times(&mut d.cues, &d.times) {
                d.timed = true;
            }
            d.stage = if d.timing == 2 {
                // The Main stops playing while the song is tapped along to.
                s.playing = None;
                Stage::Tapping(Tap { taps: vec![-1.0; d.cues.len()], next: 0, song: None, asked: false, scroll: true })
            } else {
                Stage::Reading(Instant::now())
            };
            true
        }
        Some(false) => false,
        None => open,
    }
}

fn tapping(ctx: &egui::Context, s: &mut State, d: &mut Motion, path: &str) -> bool {
    let Stage::Tapping(t) = &mut d.stage else { return true };
    // Play pressed: the song started from its beginning once it is read.
    if t.asked {
        if let Some(pcm) = s.media.pcm(ctx, path) {
            let length = pcm.len() as f64 / 96000.0;
            t.song = Some((Song::start(pcm), length));
            t.asked = false;
            t.next = 0;
            t.taps.fill(-1.0);
            t.scroll = true;
        } else if s.media.pcm_failed(ctx, path) {
            t.asked = false;
            warned("Tap Timing", "The song could not be read.");
        }
    }
    if t.song.is_some() || t.asked {
        ctx.request_repaint_after(Duration::from_millis(30));
    }
    let position = t.song.as_ref().map_or(0.0, |(song, _)| song.position());
    let mut open = true;
    let mut said = None;
    let cues = &d.cues;
    egui::Window::new("Tap Timing").collapsible(false).default_size([560.0, 620.0]).open(&mut open).show_modal(ctx, |ui| {
        ui.label("Press Space the moment each line begins. Backspace takes the last tap back.\nThe song plays from the start when you press Play.");
        egui::ScrollArea::vertical().max_height(470.0).auto_shrink([false, true]).show(ui, |ui| {
            for (i, cue) in cues.iter().enumerate() {
                let time = if t.taps[i] < 0.0 { "--:--.--".to_string() } else { clock(t.taps[i]) };
                let row = ui.selectable_label(i == t.next, format!("{time}   {}", cue.text));
                if i == t.next && t.scroll {
                    row.scroll_to_me(Some(egui::Align::Center));
                }
            }
        });
        t.scroll = false;
        ui.label(RichText::new(if t.asked { "Reading the song\u{2026}".to_string() } else { clock(position) }).monospace().size(15.0));
        ui.horizontal(|ui| {
            if ui.button("Play").clicked() {
                t.song = None;
                t.asked = true;
            }
            if ui.button("Done").clicked() {
                said = Some(true);
            }
            if ui.button("Cancel").clicked() {
                said = Some(false);
            }
        });
    });
    // Buttons clicked keep no hold on Space: the taps are its.
    if said.is_none() {
        ctx.memory_mut(|m| {
            if let Some(focused) = m.focused() {
                m.surrender_focus(focused);
            }
        });
    }
    match said {
        Some(true) => {
            let Stage::Tapping(t) = std::mem::replace(&mut d.stage, Stage::Asking) else { return false };
            drop(t.song);
            if t.next == 0 {
                return false;
            }
            // Lines never tapped are left out; each tapped one lasts until the next.
            let mut timed: Vec<LyricCue> = t.taps.iter().zip(&d.cues).filter(|(&at, _)| at >= 0.0).map(|(&at, c)| LyricCue { start: at, end: -1.0, text: c.text.clone(), sung: Vec::new() }).collect();
            for i in 0..timed.len() {
                let after = timed.get(i + 1).map_or(timed[i].start + 5.0, |n| n.start);
                timed[i].end = (after - 0.08).min(timed[i].start + 8.0);
            }
            d.cues = timed;
            keep_taps(s, d);
            d.timed = true;
            d.stage = Stage::Reading(Instant::now());
            true
        }
        Some(false) => false,
        None => open,
    }
}

/// The taps kept as a .times file beside the project (or the lyrics), so
/// they are never lost and can be used again.
fn keep_taps(s: &mut State, d: &Motion) {
    let home = match (&s.path, d.path.is_empty()) {
        (Some(project), _) => project.parent().map(Path::to_path_buf).unwrap_or_default(),
        (None, false) => Path::new(&d.path).parent().map(Path::to_path_buf).unwrap_or_default(),
        (None, true) => PathBuf::from(wavy_script::paths::documents()),
    };
    let kept = home.join("lyrics.tapped.times");
    let mut text = String::from("# When each line begins, tapped in by ear.\n");
    for c in &d.cues {
        text += &format!("{:.2}\n", c.start);
    }
    if let Some(last) = d.cues.last() {
        text += &format!("{:.2}\n", last.end);
    }
    let _ = std::fs::write(&kept, text);
    s.status = format!("Tapped times kept in {}", kept.display());
}

/// The layers made and put in: fitted to the song when they have no times,
/// pulsing on its beat, set large over its loud parts.
fn make(s: &mut State, d: &mut Motion, li: usize, peaks: &AudioPeaks) {
    let beat = peaks.beats(0.0);
    let mut cues = std::mem::take(&mut d.cues);
    if !d.timed {
        lyrics::fit_lyric_cues(&mut cues, &peaks.rms, PER_SECOND, &beat);
    }
    if d.snap && beat.beats.len() > 1 {
        for c in &mut cues {
            let mut best = c.start;
            for w in beat.beats.windows(2) {
                for at in [w[0], (w[0] + w[1]) / 2.0] {
                    if (at - c.start).abs() < (best - c.start).abs() {
                        best = at;
                    }
                }
            }
            if (best - c.start).abs() < 0.15 {
                c.start = best;
            }
        }
    }
    let song = &s.scene.layers[li];
    let fps = f64::from(s.scene.fps.max(1));
    let [r, g, b] = d.accent;
    let options = LyricMotionOptions {
        font: d.font.clone(),
        key_font: d.key_font.clone(),
        accent: Color::rgba8(r, g, b, 255),
        style: d.style as i32,
        loud: lyrics::loud_spans(&peaks.rms, PER_SECOND),
        beats: beat.beats,
        fps,
        width: s.scene.width,
        height: s.scene.height,
        song_start_frame: song.start - song.source_offset_ms / 1000.0 * fps,
        ..LyricMotionOptions::default()
    };
    let renderer = s.renderer_ready();
    let layers = lyrics::lyric_motion_layers(&cues, &options, &mut |font, px, text| {
        let mut l = Layer::without_id();
        l.kind = Wtf8::from("text");
        l.font = Wtf8::from(font);
        l.font_size = px;
        l.text = Wtf8::from(text);
        l.tracking = 0.0;
        renderer.text_size(&l).map_or(px * 0.6 * text.chars().count() as f64, |(w, _)| w)
    });
    if s.scene.layers.len() + layers.len() > MAX_LAYERS_PER_COMPOSITION {
        warned("Lyric Motion", "That many lines would take this Main past the most layers it can carry.");
        return;
    }
    let group = s.group.clone();
    // Bottom of each line first, so the last one given ends up on top.
    let count = s.change(|scene| lyrics::place_on_top(scene, layers, &group));
    top_chosen(s, count);
    s.status = format!("{} lyric lines set in motion.", cues.len());
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Words pasted and times beside them: read, counted, the timing offered.
    #[test]
    fn words_and_times_read() {
        let dir = std::env::temp_dir().join(format!("wavy-lyrics-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("a folder");
        let times = dir.join("song.times");
        std::fs::write(&times, "# taps\n1.0\n2.5\n4.0\n").expect("written");
        assert_eq!(first_times_file(&dir).as_deref(), Some(&*times.to_string_lossy()));
        let mut d = Motion {
            song: Wtf8::new(),
            path: String::new(),
            pasted: "one\ntwo\n".into(),
            times_path: times.to_string_lossy().into_owned(),
            timing: 1,
            style: 0,
            font: "Yu Gothic".into(),
            key_font: "Yu Gothic".into(),
            accent: [0xff, 0x7f, 0xae],
            snap: false,
            cues: Vec::new(),
            timed: false,
            times: Vec::new(),
            about: String::new(),
            stage: Stage::Asking,
        };
        load(&mut d);
        assert_eq!((d.cues.len(), d.times.len(), d.timing), (2, 3, 0));
        assert_eq!(d.about, "2 lines, timed by song.times (3 times).");
        d.pasted = "[00:01.00]one\n[00:02.00]two\n".into();
        load(&mut d);
        assert!(d.timed);
        assert_eq!(d.about, "2 lines with their times.");
        d.pasted = "one\ntwo\nthree\nfour\n".into();
        load(&mut d);
        assert_eq!((d.timing, d.about.as_str()), (1, "4 lines but only 3 times: fit them to the song, or tap them in."));
        assert_eq!(clock(83.456), "1:23.46");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Lyric Motion's layers drawn at a few moments, for looking at:
    /// `cargo test -p wavy_app lyric_motion_pictures -- --ignored`, the
    /// pictures (and the project) in WAVY_LYRIC_OUT or the temp folder.
    #[test]
    #[ignore]
    fn lyric_motion_pictures() {
        let out = std::env::var("WAVY_LYRIC_OUT").map(PathBuf::from).unwrap_or_else(|_| std::env::temp_dir());
        let mut scene = wavy_core::project::Scene::default();
        (scene.width, scene.height, scene.fps, scene.frames) = (1920, 1080, 30, 600);
        let cues = vec![
            LyricCue { start: 1.0, end: 4.0, text: "\u{541b}\u{306e}\u{58f0}\u{304c}\u{805e}\u{3053}\u{3048}\u{308b}".into(), ..Default::default() },
            LyricCue { start: 4.5, end: 8.0, text: "\u{591c}\u{660e}\u{3051}\u{306e}\u{7a7a}\u{306b}\u{97ff}\u{304f}\u{6b4c} \u{3092}\u{805e}\u{3044}\u{3066}".into(), ..Default::default() },
            LyricCue { start: 8.5, end: 12.0, text: "WE ARE ALIVE".into(), ..Default::default() },
            LyricCue { start: 12.5, end: 16.0, text: "the morning light is ours".into(), ..Default::default() },
        ];
        let beats: Vec<f64> = (0..40).map(|i| 0.5 * f64::from(i)).collect();
        let o = LyricMotionOptions { beats, loud: vec![(8.0, 12.0)], ..LyricMotionOptions::default() };
        let mut renderer = wavy_render::Renderer::new();
        renderer.set_packs(wavy_render::packs::program_packs(None));
        let layers = lyrics::lyric_motion_layers(&cues, &o, &mut |font, px, text| {
            let mut l = Layer::without_id();
            l.kind = Wtf8::from("text");
            l.font = Wtf8::from(font);
            l.font_size = px;
            l.text = Wtf8::from(text);
            renderer.text_size(&l).map_or(0.0, |(w, _)| w)
        });
        assert_eq!(layers.len(), 5 + 5 + 2 + 5);
        lyrics::place_on_top(&mut scene, layers, &Wtf8::new());
        std::fs::write(out.join("lyric-motion.wavyflo"), wavy_core::project::write_project(&scene, false)).expect("kept");
        for frame in [45, 75, 150, 200, 265, 300, 420] {
            let mut picture = renderer.render(&scene, f64::from(frame), 960, 540);
            // Over black.
            for p in picture.data_mut().chunks_mut(4) {
                p[3] = 255;
            }
            crate::png::write(&out.join(format!("lyric-{frame}.png")), 960, 540, picture.data()).expect("written");
        }
    }
}
