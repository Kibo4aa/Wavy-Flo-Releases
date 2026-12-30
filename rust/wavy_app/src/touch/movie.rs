//! A movie made of the project that is open, for whoever has no Wavy-Flo: how it is to
//! be, how far it has got, and handed on when it is there.

use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::PoisonError;
use std::time::{Duration, Instant};

use eframe::egui::{self, Align2, CornerRadius, Pos2, Rect, Vec2};

use super::look::{self, Mark, AMBER, MINT, QUIET, RAISED, TEXT};
use super::Room;
use crate::app::State;
use crate::dialogs::Rendering;
use crate::export::RenderSettings;

/// H.264, which plays everywhere, and H.265, half as large.
const KINDS: [i32; 2] = [0, crate::export::RENDER_FORMAT_HEVC];

/// Megabits a second for a Main of 1920 by 1080 at 60 frames a second in H.264.
const QUALITIES: [(&str, f64); 4] = [("Small", 10.0), ("Good", 22.0), ("High", 45.0), ("Best", 90.0)];

pub struct Movie {
    kind: usize,
    quality: usize,
    sound: bool,
    going: Option<(Rendering, Instant)>,
    done: Option<Result<PathBuf, String>>,
    closed: bool,
}

/// How the last one was made.
fn last() -> (usize, usize, bool) {
    let kept = |name: &str, most: usize, otherwise: usize| wavy_script::settings::app_int("touch", name).map_or(otherwise, |n| (n.max(0) as usize).min(most));
    (kept("movieKind", KINDS.len() - 1, 0), kept("movieQuality", QUALITIES.len() - 1, 2), kept("movieSound", 1, 1) == 1)
}

impl Movie {
    pub fn new() -> Movie {
        let (kind, quality, sound) = last();
        Movie { kind, quality, sound, going: None, done: None, closed: false }
    }

    pub fn going(&self) -> bool {
        self.going.is_some()
    }

    /// Megabits a second for this Main.
    fn rate(&self, s: &State) -> i32 {
        let pixels = f64::from(s.scene.width) * f64::from(s.scene.height) * f64::from(s.scene.fps.clamp(1, 240));
        let share = pixels / (1920.0 * 1080.0 * 60.0) * if self.kind == 1 { 0.6 } else { 1.0 };
        // (Twice as many pixels are not twice as much to say.)
        (QUALITIES[self.quality].1 * share.powf(0.8)).round().clamp(2.0, 400.0) as i32
    }

    fn begin(&mut self, s: &State, folder: &Path, name: &str) {
        for (key, now) in [("movieKind", self.kind), ("movieQuality", self.quality), ("movieSound", usize::from(self.sound))] {
            wavy_script::settings::app_set("touch", key, &wavy_script::V::Int(now as i32));
        }
        let (w, h) = (s.scene.width, s.scene.height);
        if w <= 0 || h <= 0 || s.scene.frames <= 0 {
            self.done = Some(Err("The project has no size or no length.".into()));
            return;
        }
        if w % 2 != 0 || h % 2 != 0 {
            self.done = Some(Err(format!("A movie's width and height must be even numbers. This project is {w} \u{d7} {h}: make it one larger under Edit \u{203A} Main \u{203A} Main Settings.")));
            return;
        }
        let folder = folder.join(super::home::MOVIES);
        if let Err(why) = std::fs::create_dir_all(&folder) {
            self.done = Some(Err(format!("The folder for it could not be made: {why}")));
            return;
        }
        let settings = RenderSettings { format: KINDS[self.kind], bitrate_mbps: self.rate(s), include_audio: self.sound, first_frame: s.scene.play_first(), last_frame: s.scene.play_last(), ..RenderSettings::default() };
        self.going = Some((crate::dialogs::render_apart(s.scene.clone(), settings, free_name(&folder, name, "mp4")), Instant::now()));
    }

    fn follow(&mut self) {
        let Some((r, _)) = &self.going else { return };
        let Some(ended) = r.ended.lock().unwrap_or_else(PoisonError::into_inner).take() else { return };
        let target = r.target.clone();
        self.going = None;
        match ended {
            Ok(()) => self.done = Some(Ok(target)),
            // Stopped by the person: as if it had never begun.
            Err(why) if why == "Canceled" => {
                let _ = std::fs::remove_file(&target);
                self.closed = true;
            }
            Err(why) => {
                let _ = std::fs::remove_file(&target);
                self.done = Some(Err(why));
            }
        }
    }

    /// Over everything else, until it is put away: then false. `folder`: where movies go.
    pub fn show(&mut self, ctx: &egui::Context, s: &State, room: Room, folder: &Path, name: &str) -> bool {
        self.follow();
        let there = ctx.animate_bool_with_time(egui::Id::unique("touch movie"), !self.closed, 0.16);
        if self.closed && there <= 0.0 {
            return false;
        }
        let high = match (&self.going, &self.done) {
            (Some(_), _) => 264.0,
            (None, Some(Ok(_))) => 238.0,
            (None, Some(Err(_))) => 284.0,
            (None, None) => 392.0,
        };
        let beside = look::sheet(ctx, "movie", room, there, high, |ui, inner| {
            if self.going.is_some() {
                self.under_way(ui, inner);
            } else if self.done.is_some() {
                self.ended(ui, s, inner);
            } else {
                self.asked(ui, s, inner, folder, name);
            }
        });
        // (Where nothing is lost by that.)
        self.closed |= beside && self.going.is_none() && self.done.is_none();
        true
    }

    fn asked(&mut self, ui: &egui::Ui, s: &State, room: Rect, folder: &Path, name: &str) {
        let painter = ui.painter();
        // The rows closer to each other where there is less room for them.
        let tight = ((344.0 - room.height()) / 56.0).clamp(0.0, 1.0);
        let line = |k: f32| room.top() + 14.0 + k * (1.0 - tight * 0.16);
        look::write(painter, Pos2::new(room.left(), line(0.0)), Align2::LEFT_CENTER, look::line(painter, "Export a movie", look::heavy(22.0), TEXT, room.width()));
        let seconds = f64::from(s.scene.play_last() - s.scene.play_first() + 1) / f64::from(s.scene.fps.max(1));
        let what = format!("{} \u{d7} {}  \u{b7}  {} fps  \u{b7}  {}", s.scene.width, s.scene.height, s.scene.fps, super::home::length(seconds));
        look::write(painter, Pos2::new(room.left(), line(28.0)), Align2::LEFT_CENTER, look::line(painter, &what, look::plain(14.5), QUIET, room.width()));
        let right = |k: f32| Rect::from_min_max(Pos2::new(room.left() + 84.0, line(k) - 20.0), Pos2::new(room.right(), line(k) + 20.0));
        let named = |k: f32, text: &str| {
            look::write(painter, Pos2::new(room.left(), line(k)), Align2::LEFT_CENTER, look::line(painter, text, look::plain(16.0), TEXT, 84.0));
        };
        named(82.0, "Format");
        self.kind = look::one_of(ui, right(82.0), "kind", &["H.264", "H.265"], self.kind);
        named(134.0, "Quality");
        self.quality = look::one_of(ui, right(134.0), "quality", &QUALITIES.map(|q| q.0), self.quality);
        named(186.0, "Sound");
        look::switch(ui, Pos2::new(room.right(), line(186.0)), &mut self.sound, "Sound");
        // What comes of it.
        let rate = self.rate(s);
        let most = (f64::from(rate) + if self.sound { 0.32 } else { 0.0 }) * seconds / 8.0;
        let kind = if self.kind == 0 { "Plays everywhere." } else { "Half the size, for newer devices." };
        // (Android's encoders come near what they are asked for, from either side.)
        let said = if cfg!(target_os = "android") { format!("{kind} About {rate} Mbit/s: {}.", size(most * 1e6)) } else { format!("{kind} At most {rate} Mbit/s: {} or less.", size(most * 1e6)) };
        look::write(painter, Pos2::new(room.left(), line(226.0)), Align2::LEFT_TOP, look::lines(painter, &said, look::plain(14.5), QUIET, room.width()));
        let (cancel, export) = look::halves(room);
        if look::word_button(ui, cancel, None, "Cancel", false).clicked() {
            self.closed = true;
        }
        if look::word_button(ui, export, None, "Export", true).clicked() {
            self.begin(s, folder, name);
        }
    }

    fn under_way(&mut self, ui: &egui::Ui, room: Rect) {
        ui.ctx().request_repaint_after(Duration::from_millis(100));
        let Some((r, began)) = &self.going else { return };
        let (done, total, _) = r.progress.lock().unwrap_or_else(PoisonError::into_inner).clone();
        let stopping = r.cancel.load(Ordering::Relaxed);
        let share = (f64::from(done) / f64::from(total.max(1))).clamp(0.0, 1.0);
        // (One more than there are frames is counted, for closing the file.)
        let frames = (total - 1).max(0);
        let painter = ui.painter();
        look::write(painter, room.left_top() + Vec2::new(0.0, 14.0), Align2::LEFT_CENTER, look::line(painter, if stopping { "Stopping\u{2026}" } else { "Exporting" }, look::heavy(22.0), TEXT, room.width() - 90.0));
        look::figures(painter, room.right_top() + Vec2::new(0.0, 14.0), Align2::RIGHT_CENTER, &format!("{:.0}%", (share * 100.0).floor()), look::heavy(22.0), TEXT);
        let bar = Rect::from_min_size(room.left_top() + Vec2::new(0.0, 52.0), Vec2::new(room.width(), 8.0));
        painter.rect_filled(bar, CornerRadius::same(4), RAISED);
        painter.rect_filled(Rect::from_min_size(bar.min, Vec2::new((bar.width() * share as f32).max(8.0), 8.0)), CornerRadius::same(4), MINT);
        let left = left_over(began.elapsed(), share).map_or_else(|| "Working out how long it takes\u{2026}".to_string(), |left| format!("About {left} left"));
        look::write(painter, room.left_top() + Vec2::new(0.0, 84.0), Align2::LEFT_CENTER, look::line(painter, &left, look::plain(16.0), TEXT, room.width() - 150.0));
        look::figures(painter, room.right_top() + Vec2::new(0.0, 84.0), Align2::RIGHT_CENTER, &format!("{} / {frames}", done.min(frames)), look::plain(14.5), QUIET);
        let stay = "Keep Wavy-Flo on the screen until it is done.";
        look::write(painter, room.left_top() + Vec2::new(0.0, 122.0), Align2::LEFT_CENTER, look::line(painter, stay, look::plain(14.5), QUIET, room.width()));
        let button = Rect::from_min_max(Pos2::new(room.left(), room.bottom() - 48.0), room.max);
        if look::word_button(ui, button, None, "Stop", false).clicked() {
            r.cancel.store(true, Ordering::Relaxed);
        }
    }

    fn ended(&mut self, ui: &egui::Ui, s: &State, room: Rect) {
        let _ = s;
        let painter = ui.painter();
        let (mark, ink, heading) = match &self.done {
            Some(Ok(_)) => (Mark::Done, MINT, "Your movie is ready"),
            _ => (Mark::Missing, AMBER, "The movie was not made"),
        };
        look::mark(painter, mark, room.left_top() + Vec2::new(14.0, 14.0), 28.0, ink);
        look::write(painter, room.left_top() + Vec2::new(42.0, 14.0), Align2::LEFT_CENTER, look::line(painter, heading, look::heavy(22.0), TEXT, room.width() - 42.0));
        let button = Rect::from_min_max(Pos2::new(room.left(), room.bottom() - 48.0), room.max);
        match self.done.clone() {
            Some(Ok(file)) => {
                let name = file.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                look::write(painter, room.left_top() + Vec2::new(0.0, 60.0), Align2::LEFT_CENTER, look::line(painter, &name, look::strong(17.0), TEXT, room.width()));
                let bytes = std::fs::metadata(&file).map_or(0, |m| m.len());
                let place = if cfg!(target_os = "android") {
                    format!("{}  \u{b7}  Share\u{2026} puts it into the Gallery and hands it on", size(bytes as f64))
                } else if cfg!(target_os = "ios") { format!("{}  \u{b7}  Files \u{203A} On My iPad \u{203A} Wavy-Flo \u{203A} {}", size(bytes as f64), super::home::MOVIES) } else { format!("{}  \u{b7}  {}", size(bytes as f64), file.parent().map(|p| p.display().to_string()).unwrap_or_default()) };
                look::write(painter, room.left_top() + Vec2::new(0.0, 80.0), Align2::LEFT_TOP, look::lines(painter, &place, look::plain(14.5), QUIET, room.width()));
                let (close, share) = look::halves(room);
                if look::word_button(ui, close, None, "Done", false).clicked() {
                    self.closed = true;
                }
                if look::word_button(ui, share, Some(Mark::Share), "Share\u{2026}", true).clicked() {
                    super::system::share(&file, share);
                }
            }
            Some(Err(why)) => {
                look::write(painter, room.left_top() + Vec2::new(0.0, 48.0), Align2::LEFT_TOP, look::lines(painter, &why, look::plain(15.5), QUIET, room.width()));
                if look::word_button(ui, button, None, "Close", false).clicked() {
                    self.closed = true;
                }
            }
            None => {}
        }
    }
}

/// `name` with `ending` in `folder`, with a number where there is one already.
pub fn free_name(folder: &Path, name: &str, ending: &str) -> PathBuf {
    (1..).map(|n| folder.join(if n == 1 { format!("{name}.{ending}") } else { format!("{name} {n}.{ending}") })).find(|p| !p.exists()).expect("one of so many")
}

/// So many bytes as the system counts them.
fn size(bytes: f64) -> String {
    match bytes {
        b if b >= 1e9 => format!("{:.1} GB", b / 1e9),
        b if b >= 1e7 => format!("{:.0} MB", b / 1e6),
        b => format!("{:.1} MB", (b / 1e6).max(0.1)),
    }
}

/// How much longer it takes, `share` of it done after `gone`; None until that can be told.
fn left_over(gone: Duration, share: f64) -> Option<String> {
    let gone = gone.as_secs_f64();
    if gone < 2.0 || share < 0.005 {
        return None;
    }
    let left = gone / share * (1.0 - share);
    Some(match left {
        l if l < 10.0 => "a few seconds".into(),
        l if l < 55.0 => format!("{:.0} seconds", (l / 5.0).ceil() * 5.0),
        l if l < 90.0 => "a minute".into(),
        l if l < 3570.0 => format!("{:.0} minutes", (l / 60.0).round()),
        l => format!("{} h {:02} min", (l / 3600.0) as u32, (l / 60.0) as u32 % 60),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_a_movie_will_be_is_told_beforehand() {
        let mut s = State::for_tests();
        (s.scene.width, s.scene.height, s.scene.fps) = (1920, 1080, 60);
        let mut m = Movie { kind: 0, quality: 2, sound: true, going: None, done: None, closed: false };
        assert_eq!(m.rate(&s), 45);
        m.kind = 1;
        assert_eq!(m.rate(&s), 30);
        (m.kind, s.scene.width, s.scene.height) = (0, 3840, 2160);
        assert_eq!(m.rate(&s), 136);
        (s.scene.width, s.scene.height, s.scene.fps, m.quality) = (320, 180, 12, 0);
        assert_eq!(m.rate(&s), 2);
        assert_eq!((size(1.46e9).as_str(), size(318e6).as_str(), size(2.34e6).as_str(), size(10.0).as_str()), ("1.5 GB", "318 MB", "2.3 MB", "0.1 MB"));
        let left = |gone: f64, share: f64| left_over(Duration::from_secs_f64(gone), share);
        assert_eq!((left(1.0, 0.5), left(30.0, 0.001)), (None, None));
        assert_eq!(left(60.0, 0.25).as_deref(), Some("3 minutes"));
        assert_eq!(left(30.0, 0.5).as_deref(), Some("30 seconds"));
        assert_eq!(left(3600.0, 0.5).as_deref(), Some("1 h 00 min"));
    }

    /// A movie of a project made here lies among the others under the project's name, a
    /// second one beside it; one that cannot be is said.
    #[test]
    #[cfg(target_vendor = "apple")]
    fn a_movie_is_made_and_lies_under_its_name() {
        let folder = std::env::temp_dir().join(format!("wavy-movie-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        let mut s = State::for_tests();
        (s.scene.width, s.scene.height, s.scene.fps, s.scene.frames) = (320, 180, 30, 6);
        let make = |s: &State| {
            let mut m = Movie { kind: 0, quality: 1, sound: false, going: None, done: None, closed: false };
            m.begin(s, &folder, "Dawn");
            let began = Instant::now();
            while m.done.is_none() && began.elapsed() < Duration::from_secs(60) {
                m.follow();
                std::thread::sleep(Duration::from_millis(5));
            }
            m.done.expect("it ended")
        };
        let first = make(&s).expect("made");
        assert_eq!(first, folder.join("Exports/Dawn.mp4"));
        assert!(std::fs::metadata(&first).unwrap().len() > 500);
        assert_eq!(make(&s).expect("made"), folder.join("Exports/Dawn 2.mp4"));
        s.scene.width = 321;
        assert!(make(&s).unwrap_err().contains("321 \u{d7} 180"));
        let _ = std::fs::remove_dir_all(&folder);
    }
}
