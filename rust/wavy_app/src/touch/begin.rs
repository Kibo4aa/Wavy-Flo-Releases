//! A project begun here: what it is called, its shape and size, how many frames a second it
//! has and how long it is. It lies among the others from then on, and is open in the
//! panels. And the sheet on which one of them is called something else.

use std::path::{Path, PathBuf};

use eframe::egui::{self, Align2, Color32, CornerRadius, Pos2, Rect, Vec2};
use wavy_script::settings;

use super::look::{self, Mark, AMBER, LIFTED, QUIET, RAISED, TEXT};
use super::movie::free_name;
use super::Room;

/// How wide for how high.
const SHAPES: [(&str, i32, i32); 4] = [("16:9", 16, 9), ("9:16", 9, 16), ("4:5", 4, 5), ("1:1", 1, 1)];
/// The shorter side's pixels.
const SIZES: [(&str, i32); 4] = [("720p", 720), ("1080p", 1080), ("1440p", 1440), ("4K", 2160)];
const RATES: [i32; 5] = [24, 25, 30, 50, 60];
/// What less and more go through, in seconds.
const LENGTHS: [f64; 19] = [1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 8.0, 10.0, 15.0, 20.0, 30.0, 45.0, 60.0, 90.0, 120.0, 150.0, 180.0, 240.0, 300.0];
/// What one is called that is given no name.
const UNNAMED: &str = "Untitled";
pub const ENDING: &str = "wavyflo";

/// What a project begins as.
#[derive(Clone, Debug, PartialEq)]
pub struct Start {
    pub path: PathBuf,
    pub width: i32,
    pub height: i32,
    pub fps: i32,
    pub frames: i32,
}

pub enum Asked {
    Begin(Start),
    /// This one, called that from now on.
    Rename(PathBuf, PathBuf),
}

pub struct Begin {
    /// The project that is given another name; none: one is begun.
    old: Option<PathBuf>,
    name: String,
    shape: usize,
    size: usize,
    rate: usize,
    seconds: f64,
    /// The length as it is being typed.
    typed: Option<String>,
    /// Why it was not done.
    pub fault: Option<String>,
    pub closed: bool,
}

impl Begin {
    /// As the last one was.
    pub fn new(folder: &Path) -> Begin {
        let kept = |name: &str, most: usize, otherwise: usize| settings::app_int("touch", name).map_or(otherwise, |n| (n.max(0) as usize).min(most));
        let name = free_name(folder, UNNAMED, ENDING).file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        Begin {
            old: None,
            name,
            shape: kept("newShape", SHAPES.len() - 1, 0),
            size: kept("newSize", SIZES.len() - 1, 1),
            rate: kept("newRate", RATES.len() - 1, 2),
            seconds: kept("newLength", 300_000, 10_000).max(10) as f64 / 1000.0,
            typed: None,
            fault: None,
            closed: false,
        }
    }

    pub fn rename(old: PathBuf) -> Begin {
        let name = old.file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        Begin { old: Some(old), name, shape: 0, size: 0, rate: 0, seconds: 1.0, typed: None, fault: None, closed: false }
    }

    fn pixels(&self) -> (i32, i32) {
        let ((_, x, y), (_, side)) = (SHAPES[self.shape], SIZES[self.size]);
        let shorter = x.min(y);
        (side * x / shorter, side * y / shorter)
    }

    fn frames(&self) -> i32 {
        ((self.seconds * f64::from(RATES[self.rate])).round() as i32).max(1)
    }

    /// What was asked for, once it was.
    pub fn show(&mut self, ctx: &egui::Context, room: Room, folder: &Path) -> Option<Asked> {
        let (there, going) = (ctx.animate_bool_with_time(egui::Id::unique("touch begin"), !self.closed, 0.16), self.closed);
        let mut asked = None;
        let beside = look::sheet(ctx, "begin", room, there, self.high(), |ui, inner| asked = if self.old.is_some() { self.called(ui, inner) } else { self.begun(ui, inner, folder) });
        self.closed |= beside;
        // (On its way out it is seen, and asks for nothing.)
        asked.filter(|_| !going)
    }

    /// It is put away, and has gone from the screen.
    pub fn gone(&self, ctx: &egui::Context) -> bool {
        self.closed && ctx.animate_bool_with_time(egui::Id::unique("touch begin"), false, 0.16) <= 0.0
    }

    fn high(&self) -> f32 {
        if self.old.is_some() { 206.0 } else { 444.0 }
    }

    fn begun(&mut self, ui: &mut egui::Ui, room: Rect, folder: &Path) -> Option<Asked> {
        // The rows closer to each other where there is less room for them.
        let tight = ((396.0 - room.height()) / 60.0).clamp(0.0, 1.0);
        let line = |k: f32| room.top() + 14.0 + k * (1.0 - tight * 0.17);
        let (width, height) = self.pixels();
        heading(ui, room, "New project");
        let what = format!("{width} \u{d7} {height}  \u{b7}  {} fps  \u{b7}  {} frames", RATES[self.rate], self.frames());
        let (what, ink) = self.fault.as_deref().map_or((what.as_str(), QUIET), |why| (why, AMBER));
        look::write(ui.painter(), Pos2::new(room.left(), line(28.0)), Align2::LEFT_CENTER, look::line(ui.painter(), what, look::plain(14.5), ink, room.width()));
        let right = |k: f32| Rect::from_min_max(Pos2::new(room.left() + 94.0, line(k) - 20.0), Pos2::new(room.right(), line(k) + 20.0));
        for (k, text) in [(80.0, "Name"), (132.0, "Shape"), (184.0, "Size"), (236.0, "Frame rate"), (288.0, "Length")] {
            look::write(ui.painter(), Pos2::new(room.left(), line(k)), Align2::LEFT_CENTER, look::line(ui.painter(), text, look::plain(16.0), TEXT, 92.0));
        }
        field(ui, right(80.0), "name", &mut self.name, egui::Align::Min);
        self.shape = look::one_of(ui, right(132.0), "shape", &SHAPES.map(|s| s.0), self.shape);
        self.size = look::one_of(ui, right(184.0), "size", &SIZES.map(|s| s.0), self.size);
        self.rate = look::one_of(ui, right(236.0), "rate", &RATES.map(|r| r.to_string()).each_ref().map(String::as_str), self.rate);
        self.length(ui, right(288.0));
        let (cancel, create) = look::halves(room);
        if look::word_button(ui, cancel, None, "Cancel", false).clicked() {
            self.closed = true;
        }
        if !look::word_button(ui, create, None, "Create", true).clicked() {
            return None;
        }
        self.take_typed();
        for (name, value) in [("newShape", self.shape as i32), ("newSize", self.size as i32), ("newRate", self.rate as i32), ("newLength", (self.seconds * 1000.0).round() as i32)] {
            settings::app_set("touch", name, &wavy_script::V::from(value));
        }
        let ((width, height), frames) = (self.pixels(), self.frames());
        Some(Asked::Begin(Start { path: free_name(folder, &written(&self.name), ENDING), width, height, fps: RATES[self.rate], frames }))
    }

    /// How long: less, more, or typed.
    fn length(&mut self, ui: &mut egui::Ui, room: Rect) {
        let side = |x: f32| Rect::from_min_size(Pos2::new(x, room.top()), Vec2::new(52.0, room.height()));
        for (at, which, name, more) in [(side(room.left()), Mark::Less, "Shorter", false), (side(room.right() - 52.0), Mark::New, "Longer", true)] {
            let r = look::touched(ui, at.expand(2.0), name, name);
            ui.painter().rect_filled(at, CornerRadius::same(10), if r.is_pointer_button_down_on() { LIFTED } else { RAISED });
            look::mark(ui.painter(), which, at.center(), 20.0, TEXT);
            if r.clicked() {
                self.take_typed();
                self.seconds = next(self.seconds, more);
            }
        }
        let middle = Rect::from_min_max(Pos2::new(room.left() + 60.0, room.top()), Pos2::new(room.right() - 60.0, room.bottom()));
        let mut text = self.typed.clone().unwrap_or_else(|| spoken(self.seconds));
        let r = field(ui, middle, "length", &mut text, egui::Align::Center);
        if r.changed() {
            self.typed = Some(text);
        }
        if r.lost_focus() {
            self.take_typed();
        }
    }

    fn take_typed(&mut self) {
        if let Some(seconds) = self.typed.take().and_then(|t| heard(&t)) {
            self.seconds = seconds.clamp(0.1, LENGTHS[LENGTHS.len() - 1]);
        }
    }

    fn called(&mut self, ui: &mut egui::Ui, room: Rect) -> Option<Asked> {
        heading(ui, room, "Rename");
        if let Some(why) = &self.fault {
            look::write(ui.painter(), Pos2::new(room.right(), room.top() + 14.0), Align2::RIGHT_CENTER, look::line(ui.painter(), why, look::plain(14.5), AMBER, room.width() - 110.0));
        }
        let r = field(ui, Rect::from_min_size(room.left_top() + Vec2::new(0.0, 44.0), Vec2::new(room.width(), 44.0)), "name", &mut self.name, egui::Align::Min);
        let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        let (cancel, rename) = look::halves(room);
        if look::word_button(ui, cancel, None, "Cancel", false).clicked() {
            self.closed = true;
        }
        if !look::word_button(ui, rename, None, "Rename", true).clicked() && !enter {
            return None;
        }
        let old = self.old.clone()?;
        let to = old.with_file_name(format!("{}.{ENDING}", written(&self.name)));
        if to == old {
            self.closed = true;
            return None;
        }
        // (Another letter's size alone is the same file on some disks.)
        if to.exists() && !to.to_string_lossy().eq_ignore_ascii_case(&old.to_string_lossy()) {
            self.fault = Some("There is one of that name.".into());
            return None;
        }
        Some(Asked::Rename(old, to))
    }
}

fn heading(ui: &egui::Ui, room: Rect, text: &str) {
    look::write(ui.painter(), room.left_top() + Vec2::new(0.0, 14.0), Align2::LEFT_CENTER, look::line(ui.painter(), text, look::heavy(22.0), TEXT, room.width()));
}

/// Where something is typed.
fn field(ui: &mut egui::Ui, room: Rect, id: &str, text: &mut String, align: egui::Align) -> egui::Response {
    ui.painter().rect_filled(room, CornerRadius::same(10), RAISED);
    let edit = egui::TextEdit::singleline(text).id_salt(id).font(look::plain(16.0)).text_color(TEXT).frame(egui::Frame::NONE.inner_margin(egui::Margin::symmetric(12, 0))).align(egui::Align2([align, egui::Align::Center])).desired_width(room.width()).min_size(room.size());
    let r = ui.put(room, edit);
    if r.gained_focus() {
        // (All of it chosen: what is typed takes its place.)
        if let Some(mut state) = egui::TextEdit::load_state(ui.ctx(), r.id) {
            let all = egui::text::CCursorRange::two(egui::text::CCursor::new(0), egui::text::CCursor::new(text.chars().count()));
            state.cursor.set_char_range(Some(all));
            state.store(ui.ctx(), r.id);
        }
    }
    if r.has_focus() {
        ui.painter().rect_stroke(room, CornerRadius::same(10), egui::Stroke::new(1.5, Color32::from_white_alpha(90)), egui::StrokeKind::Inside);
    }
    r
}

/// `name` as a file may be called.
fn written(name: &str) -> String {
    let fit: String = name.chars().map(|c| if c.is_control() || "/\\:*?\"<>|".contains(c) { ' ' } else { c }).collect();
    let fit = fit.split_whitespace().collect::<Vec<_>>().join(" ");
    let fit: String = fit.trim_start_matches('.').trim_end_matches('.').chars().take(80).collect();
    if fit.trim().is_empty() { UNNAMED.into() } else { fit.trim().into() }
}

/// The next length, more or less of it.
fn next(seconds: f64, more: bool) -> f64 {
    let close = 1e-6;
    if more { LENGTHS.into_iter().find(|&l| l > seconds + close).unwrap_or(LENGTHS[LENGTHS.len() - 1]) } else { LENGTHS.into_iter().rev().find(|&l| l < seconds - close).unwrap_or(LENGTHS[0]) }
}

/// So many seconds: 0:10, and 1:34.65 where they are not whole.
fn spoken(seconds: f64) -> String {
    let hundredths = (seconds * 100.0).round() as i64;
    let (m, s, h) = (hundredths / 6000, hundredths / 100 % 60, hundredths % 100);
    if h == 0 { format!("{m}:{s:02}") } else { format!("{m}:{s:02}.{h:02}").trim_end_matches('0').to_string() }
}

/// What was typed for a length: 1:30, 90, 94.65, 1:34,65.
fn heard(text: &str) -> Option<f64> {
    let mut all = 0.0;
    for part in text.trim().trim_end_matches('s').trim().split(':') {
        let part: f64 = part.trim().replace(',', ".").parse().ok().filter(|p: &f64| p.is_finite() && *p >= 0.0)?;
        all = all * 60.0 + part;
    }
    (all > 0.0).then_some(all)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_length_is_read_as_it_is_written() {
        assert_eq!((spoken(10.0).as_str(), spoken(94.65).as_str(), spoken(94.5).as_str(), spoken(300.0).as_str()), ("0:10", "1:34.65", "1:34.5", "5:00"));
        assert_eq!((heard("1:30"), heard(" 90 s"), heard("1:34,65"), heard("94.65")), (Some(90.0), Some(90.0), Some(94.65), Some(94.65)));
        assert_eq!((heard(""), heard("ab"), heard("0"), heard("-3")), (None, None, None, None));
        for seconds in LENGTHS {
            assert_eq!(heard(&spoken(seconds)), Some(seconds));
        }
        assert_eq!((next(10.0, true), next(10.0, false), next(12.0, true), next(12.0, false)), (15.0, 8.0, 15.0, 10.0));
        assert_eq!((next(300.0, true), next(1.0, false)), (300.0, 1.0));
    }

    #[test]
    fn a_name_is_one_a_file_may_have() {
        assert_eq!((written("  Sore / malam: 2 ").as_str(), written("..").as_str(), written("").as_str(), written("Lagu\u{e9}").as_str()), ("Sore malam 2", UNNAMED, UNNAMED, "Lagu\u{e9}"));
        let folder = std::env::temp_dir().join(format!("wavy-begin-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();
        assert_eq!(free_name(&folder, "Sore", ENDING), folder.join("Sore.wavyflo"));
        std::fs::write(folder.join("Sore.wavyflo"), "").unwrap();
        assert_eq!(free_name(&folder, "Sore", ENDING), folder.join("Sore 2.wavyflo"));
        // (Where it is one already, the next is offered from the first.)
        std::fs::write(folder.join("Untitled.wavyflo"), "").unwrap();
        assert_eq!(Begin::new(&folder).name, "Untitled 2");
        let _ = std::fs::remove_dir_all(&folder);
    }

    /// Every size there is to choose is one a movie can be made of.
    #[test]
    fn every_size_is_even_and_not_too_large() {
        let mut b = Begin::rename(PathBuf::from("a"));
        let mut all = Vec::new();
        for shape in 0..SHAPES.len() {
            for size in 0..SIZES.len() {
                (b.shape, b.size) = (shape, size);
                let (w, h) = b.pixels();
                assert!(w % 2 == 0 && h % 2 == 0 && w * h < 33_000_000, "{w} x {h}");
                all.push((w, h));
            }
        }
        assert!(all.contains(&(1920, 1080)) && all.contains(&(1080, 1920)) && all.contains(&(1080, 1350)) && all.contains(&(3840, 2160)));
    }
}
