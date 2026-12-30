//! A project played: its picture over all of the screen, and what plays it, which goes
//! away while it plays. The playing itself, the frames drawn ahead and the sound are the
//! program's own (playback.rs, prerender.rs), as under its Preview.

use std::time::{Duration, Instant};

use eframe::egui::{self, Align2, Color32, CornerRadius, Pos2, Rect, Sense, Vec2};

use super::look::{self, Mark, AMBER, LIFTED, MINT, QUIET, RAISED, TEXT};
use super::{Go, Room};
use crate::app::State;

/// While it plays, what plays it is there for so long after the last touch.
const STAYS: Duration = Duration::from_millis(3000);

/// How far a picture is brought near with two fingers, at the most.
const NEAREST: f32 = 8.0;

/// From so wide a screen on what plays it is one row: an iPad on its side has it below a
/// picture of 16 by 9, and nothing lies on that.
const ONE_ROW: f32 = 960.0;

pub struct Player {
    /// What plays it is shown: gone while it plays, back at a touch.
    shown: bool,
    touched: Instant,
    /// It played when it was shown last.
    played: bool,
    /// Brought near with two fingers, and moved.
    zoom: f32,
    pan: Vec2,
    /// It was playing when the playhead was taken in hand, and goes on when it is let go.
    goes_on: bool,
    /// How many of the project's files are nowhere to be found.
    pub missing: usize,
    menu: bool,
}

impl Player {
    pub fn new(missing: usize) -> Player {
        Player { shown: true, touched: Instant::now(), played: false, zoom: 1.0, pan: Vec2::ZERO, goes_on: false, missing, menu: false }
    }

    /// Playing, with nothing over the picture.
    pub fn alone(&self, s: &State) -> bool {
        s.playing.is_some() && !self.shown
    }

    /// `name` of the project; `busy`: a movie is made of it, which has the machine for
    /// itself.
    pub fn show(&mut self, ui: &mut egui::Ui, s: &mut State, room: Room, name: &str, busy: bool) -> Option<Go> {
        let ctx = ui.ctx().clone();
        let whole = room.whole;
        let r = ui.interact(whole, ui.scope_id().with("the picture"), Sense::click_and_drag());
        self.fingers(&ctx, s, whole, &r);
        let plate = self.plate(s, whole);
        let painter = ui.painter_at(whole);
        painter.rect_filled(whole, 0.0, Color32::BLACK);
        let main = (f64::from(s.scene.width.max(1)), f64::from(s.scene.height.max(1)));
        s.viewer.seen = crate::preview::seen_share(plate, whole, None, main);
        if !busy {
            crate::preview::picture_for(ui, s, plate.size());
        }
        painter.rect_filled(plate, 0.0, super::ground_of(&s.scene));
        crate::preview::lay_picture(&painter, s, plate);

        // Gone once nothing was touched for a while, and back when it stands still.
        let playing = s.playing.is_some();
        if ctx.input(|i| i.any_touches() || i.pointer.any_down()) || self.menu {
            self.touched = Instant::now();
        }
        if !playing && !self.goes_on {
            // (A touch puts it away then too, to look at a frame.)
            self.shown |= std::mem::take(&mut self.played);
        } else if self.shown {
            match STAYS.checked_sub(self.touched.elapsed()) {
                Some(left) if !left.is_zero() => ctx.request_repaint_after(left),
                _ => self.shown = false,
            }
        }
        self.played |= playing;
        let there = ctx.animate_bool_with_time(egui::Id::unique("touch controls"), self.shown, 0.18);
        if there <= 0.0 {
            return None;
        }
        let mut over = ui.new_child(egui::UiBuilder::new().max_rect(whole).id_salt("controls"));
        over.set_opacity(there);
        if !self.shown {
            over.disable();
        }
        let top = self.top(&over, s, room, plate, name);
        let bottom = self.bottom(&mut over, s, room, plate);
        top.or(bottom)
    }

    /// The Main as large as there is room for it, or as near as it was brought.
    fn plate(&self, s: &State, whole: Rect) -> Rect {
        let aspect = s.scene.width.max(1) as f32 / s.scene.height.max(1) as f32;
        let size = if whole.width() / whole.height() > aspect { Vec2::new(whole.height() * aspect, whole.height()) } else { Vec2::new(whole.width(), whole.width() / aspect) };
        Rect::from_center_size(whole.center() + self.pan, size * self.zoom)
    }

    /// A touch on the picture shows what plays it, or puts it away; two fingers bring the
    /// picture near; two touches put it back as it was.
    fn fingers(&mut self, ctx: &egui::Context, s: &State, whole: Rect, r: &egui::Response) {
        let before = self.zoom;
        if let Some(two) = ctx.multi_touch() {
            self.zoom = (self.zoom * two.zoom_delta).clamp(1.0, NEAREST);
            // What is between the fingers stays between them.
            let at = two.center_pos - whole.center();
            self.pan = at - (at - self.pan) * (self.zoom / before) + two.translation_delta;
        } else if r.dragged() && self.zoom > 1.0 {
            self.pan += r.drag_delta();
        } else if r.double_clicked() {
            (self.zoom, self.pan) = (1.0, Vec2::ZERO);
        }
        if r.clicked() {
            self.shown = !self.shown;
        }
        // Never so far that there is nothing where there could be picture.
        let spare = ((self.plate(s, whole).size() - whole.size()) / 2.0).max(Vec2::ZERO);
        self.pan = self.pan.clamp(-spare, spare);
    }

    fn top(&mut self, ui: &egui::Ui, s: &State, room: Room, plate: Rect, name: &str) -> Option<Go> {
        let (whole, safe) = (room.whole, room.safe);
        let mut go = None;
        let bar = Rect::from_min_max(whole.min, Pos2::new(whole.right(), safe.top().max(whole.top() + 6.0) + 52.0));
        // (A button's height and the clock's come to what an iPad on its side leaves above
        // a picture of 16 by 9: nothing lies on it.)
        if plate.top() < bar.bottom() - 7.0 {
            look::shade(ui.painter(), bar, true, 34.0);
        }
        let line = bar.bottom() - 26.0;
        let small = safe.width() < 600.0;
        let edge = if small { 12.0 } else { 20.0 };
        // Back to the projects.
        let back = "Projects";
        let text = look::line(ui.painter(), back, look::plain(17.0), TEXT, 120.0);
        let at = Rect::from_min_size(Pos2::new(safe.left() + edge - 6.0, line - 22.0), Vec2::new(if small { 44.0 } else { 40.0 + text.size().x }, 44.0));
        let r = look::touched(ui, at, "back", back);
        let ink = if r.is_pointer_button_down_on() { QUIET } else { TEXT };
        look::mark(ui.painter(), Mark::Back, Pos2::new(at.left() + 14.0, line), 24.0, ink);
        if !small {
            ui.painter().galley_with_override_text_color(Pos2::new(at.left() + 28.0, line - text.size().y / 2.0), text, ink);
        }
        if r.clicked() {
            go = Some(Go::Home);
        }
        // What can be done with it.
        let mut right = safe.right() - edge;
        for (which, word, asked, to) in [(Mark::Share, "Export", true, Go::Movie), (Mark::Edit, "Edit", false, Go::Edit)] {
            let wide = look::brief_width(ui.painter(), which, word, small);
            let at = Rect::from_min_size(Pos2::new(right - wide, line - 20.0), Vec2::new(wide, 40.0));
            right = at.left() - 10.0;
            if look::brief_button(ui, at, which, word, asked, small).clicked() {
                go = Some(to);
            }
        }
        // Its name, in the middle of what is left.
        let left = at.right() + 12.0;
        let middle = whole.center().x.clamp(left, right);
        let most = 2.0 * (middle - left).min(right - 12.0 - middle);
        let title = format!("{name}{}", if s.dirty { " \u{2022}" } else { "" });
        look::write(ui.painter(), Pos2::new(middle, line), Align2::CENTER_CENTER, look::line(ui.painter(), &title, look::strong(17.0), TEXT, most));
        if self.missing > 0 && self.lost(ui, Pos2::new(whole.center().x, bar.bottom() + 26.0)) {
            go = Some(Go::Find);
        }
        go
    }

    /// Files it reads are nowhere to be found: that is said, and asked about.
    fn lost(&self, ui: &egui::Ui, middle: Pos2) -> bool {
        let n = self.missing;
        let said = look::line(ui.painter(), &format!("{n} file{} it uses {} missing", if n == 1 { "" } else { "s" }, if n == 1 { "is" } else { "are" }), look::plain(15.0), TEXT, 400.0);
        let find = look::line(ui.painter(), "Find\u{2026}", look::strong(15.0), AMBER, 80.0);
        let wide = said.size().x + find.size().x + 74.0;
        let at = Rect::from_center_size(middle, Vec2::new(wide, FINGER_WORD));
        let r = look::touched(ui, at, "find", "Find the missing files");
        let painter = ui.painter();
        painter.rect(at, CornerRadius::same(20), if r.is_pointer_button_down_on() { LIFTED } else { RAISED }, look::hairline(), egui::StrokeKind::Inside);
        look::mark(painter, Mark::Missing, Pos2::new(at.left() + 24.0, middle.y), 20.0, AMBER);
        look::write(painter, Pos2::new(at.left() + 42.0, middle.y), Align2::LEFT_CENTER, said);
        look::write(painter, Pos2::new(at.right() - 18.0, middle.y), Align2::RIGHT_CENTER, find);
        r.clicked()
    }

    fn bottom(&mut self, ui: &mut egui::Ui, s: &mut State, room: Room, plate: Rect) -> Option<Go> {
        let (whole, safe) = (room.whole, room.safe);
        let small = safe.width() < 600.0;
        let one_row = safe.width() >= ONE_ROW;
        let edge = if small { 16.0 } else { 28.0 };
        let line = safe.bottom().min(whole.bottom() - 6.0) - 22.0;
        let (left, right) = (safe.left() + edge, safe.right() - edge);
        let above = line - if one_row { 30.0 } else { 74.0 };
        if plate.bottom() > above {
            look::shade(ui.painter(), Rect::from_min_max(Pos2::new(whole.left(), above), whole.max), false, 56.0);
        }
        // Where each of them has its middle.
        let apart = if small { 62.0 } else if one_row { 56.0 } else { 80.0 };
        let play = if one_row { left + 14.0 + apart } else { safe.center().x };
        let looped = if one_row { right - 258.0 } else { left + 14.0 };
        let track = if one_row { Rect::from_min_max(Pos2::new(play + apart + 34.0, line - 22.0), Pos2::new(looped - 40.0, line + 22.0)) } else { Rect::from_min_max(Pos2::new(left, line - 72.0), Pos2::new(right, line - 28.0)) };
        self.scrubber(ui, s, track);
        // Playing, and a frame at a time.
        let playing = s.playing.is_some();
        if look::mark_button(ui, Pos2::new(play, line), if playing { Mark::Pause } else { Mark::Play }, 38.0, TEXT, if playing { "Pause" } else { "Play" }).clicked() {
            s.toggle_play();
            self.touched = Instant::now();
        }
        for (side, which, name, by) in [(-1.0, Mark::StepBack, "Back a frame", -1.0), (1.0, Mark::StepOn, "On a frame", 1.0)] {
            if look::mark_button(ui, Pos2::new(play + side * apart, line), which, 26.0, TEXT, name).clicked() {
                s.step(by);
            }
        }
        // Over and over; heard.
        let round = !s.viewer.shows.play_once;
        if look::mark_button(ui, Pos2::new(looped, line), Mark::Loop, 24.0, if round { MINT } else { QUIET }, "Loop").clicked() {
            crate::playback::toggle_loop(s);
        }
        let quiet = s.media.muted;
        if look::mark_button(ui, Pos2::new(looped + 52.0, line), if quiet { Mark::NoSound } else { Mark::Sound }, 24.0, if quiet { QUIET } else { TEXT }, "Sound").clicked() {
            s.media.muted = !quiet;
        }
        self.sharpness(ui, s, Pos2::new(right, line), small);
        None
    }

    /// How many of the Main's pixels are drawn, and how many frames a second go by where
    /// they are fewer than they should be.
    fn sharpness(&mut self, ui: &mut egui::Ui, s: &mut State, right: Pos2, small: bool) {
        const EACH: [&str; 5] = ["Auto", "Full", "Half", "Third", "Quarter"];
        let now = usize::from(s.viewer.shows.resolution).min(4);
        let name = look::line(ui.painter(), EACH[now], look::strong(16.0), TEXT, 90.0);
        let at = Rect::from_min_max(Pos2::new(right.x - name.size().x - 26.0, right.y - 20.0), Pos2::new(right.x, right.y + 20.0));
        let r = look::touched(ui, at.expand(2.0), "resolution", "Resolution");
        ui.painter().rect_filled(at, CornerRadius::same(12), if r.is_pointer_button_down_on() || self.menu { LIFTED } else { RAISED });
        look::write(ui.painter(), at.center(), Align2::CENTER_CENTER, name);
        let rate = s.pace.rate().filter(|_| s.playing.is_some());
        let (said, ink) = match rate {
            Some(rate) => (format!("{rate:.0} of {} fps", s.scene.fps), AMBER),
            None => (format!("{} fps", s.scene.fps), QUIET),
        };
        if !small {
            look::write(ui.painter(), Pos2::new(at.left() - 14.0, right.y), Align2::RIGHT_CENTER, look::line(ui.painter(), &said, look::plain(15.0), ink, 130.0));
        }
        if r.clicked() {
            self.menu = !self.menu;
        }
        egui::Popup::from_response(&r).open_bool(&mut self.menu).align(egui::RectAlign::TOP_END).gap(10.0).frame(look::menu_frame()).close_behavior(egui::PopupCloseBehavior::CloseOnClick).show(|ui| {
            for (k, name) in EACH.into_iter().enumerate() {
                if look::menu_row(ui, name, TEXT, k == now).clicked() {
                    crate::commands::set_resolution(s, k as u8, name);
                }
            }
        });
    }

    /// The Main's time from end to end, the frames that are drawn already lighter in it,
    /// and the playhead, to take in hand.
    fn scrubber(&mut self, ui: &egui::Ui, s: &mut State, room: Rect) {
        let (first, last) = (s.scene.play_first(), s.scene.play_last());
        let many = f64::from((last - first).max(1));
        let fps = s.scene.fps.max(1);
        let (font, line) = (look::plain(15.0), room.center().y);
        let wide = 78.0;
        let track = Rect::from_min_max(Pos2::new(room.left() + wide, line - 2.0), Pos2::new(room.right() - wide, line + 2.0));
        let held = Rect::from_min_max(Pos2::new(track.left() - 16.0, room.top()), Pos2::new(track.right() + 16.0, room.bottom()));
        let r = ui.interact(held, ui.scope_id().with("scrubber"), Sense::click_and_drag());
        r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Slider, true, "Time"));
        let x_of = |frame: f64| egui::remap_clamp((frame - f64::from(first)) / many, 0.0..=1.0, f64::from(track.left())..=f64::from(track.right())) as f32;
        if r.is_pointer_button_down_on() {
            if let Some(at) = r.interact_pointer_pos() {
                if s.playing.is_some() {
                    s.playing = None;
                    self.goes_on = true;
                }
                let share = f64::from(((at.x - track.left()) / track.width()).clamp(0.0, 1.0));
                s.scene.frame = (f64::from(first) + share * many).round();
            }
        } else if std::mem::take(&mut self.goes_on) {
            s.toggle_play();
        }
        let down = r.is_pointer_button_down_on();
        let thick = ui.ctx().animate_bool_with_time(r.id, down, 0.12);
        let painter = ui.painter();
        let bar = |from: f32, to: f32, colour: Color32| {
            let high = 2.0 + thick;
            painter.rect_filled(Rect::from_min_max(Pos2::new(from, line - high), Pos2::new(to, line + high)), CornerRadius::same(3), colour);
        };
        bar(track.left(), track.right(), Color32::from_white_alpha(46));
        for (from, to) in s.prerender.kept_runs() {
            if to >= first && from <= last {
                let (from, to) = (x_of(f64::from(from)), x_of(f64::from(to) + 1.0));
                if to - from > 0.5 {
                    painter.rect_filled(Rect::from_min_max(Pos2::new(from, line - 2.0 - thick), Pos2::new(to, line + 2.0 + thick)), 0.0, Color32::from_white_alpha(70));
                }
            }
        }
        let at = x_of(s.scene.frame);
        bar(track.left(), at.max(track.left() + 1.0), MINT);
        painter.circle_filled(Pos2::new(at, line), 7.5 + 4.0 * thick, TEXT);
        let time = |frame: i32| time_code(frame, fps);
        let now = s.scene.frame.round() as i32 - first;
        look::figures(painter, Pos2::new(room.left(), line), Align2::LEFT_CENTER, &time(now), font.clone(), TEXT);
        look::figures(painter, Pos2::new(room.right(), line), Align2::RIGHT_CENTER, &time(last - first + 1), font, Color32::from_white_alpha(170));
        // Where the finger is over it, the time above it.
        if thick > 0.0 {
            let middle = Pos2::new(at.clamp(track.left() + 20.0, track.right() - 20.0), line - 46.0);
            let mut over = painter.clone();
            over.multiply_opacity(thick);
            over.rect_filled(Rect::from_center_size(middle, Vec2::new(104.0, 36.0)), CornerRadius::same(10), RAISED);
            look::figures(&over, middle, Align2::CENTER_CENTER, &time(now), look::strong(18.0), TEXT);
        }
    }
}

const FINGER_WORD: f32 = 42.0;

/// Minutes, seconds and frames: 3:07:12.
fn time_code(frame: i32, fps: i32) -> String {
    let (frame, fps) = (frame.max(0), fps.max(1));
    let (s, f) = (frame / fps, frame % fps);
    if s >= 3600 {
        return format!("{}:{:02}:{:02}:{f:02}", s / 3600, s / 60 % 60, s % 60);
    }
    format!("{}:{:02}:{f:02}", s / 60, s % 60)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_are_written_with_their_frames() {
        assert_eq!((time_code(0, 60).as_str(), time_code(11_232, 60).as_str(), time_code(12_720, 60).as_str()), ("0:00:00", "3:07:12", "3:32:00"));
        assert_eq!(time_code(24 * 3700 + 5, 24), "1:01:40:05");
    }

    /// Two fingers bring the picture near about what is between them, never so far that
    /// the screen shows nothing where there could be picture.
    #[test]
    fn a_picture_brought_near_covers_the_screen() {
        let mut s = State::for_tests();
        (s.scene.width, s.scene.height) = (1920, 1080);
        let whole = Rect::from_min_size(Pos2::ZERO, Vec2::new(1180.0, 820.0));
        let mut p = Player::new(0);
        assert_eq!(p.plate(&s, whole), Rect::from_center_size(whole.center(), Vec2::new(1180.0, 663.75)));
        let ctx = egui::Context::default();
        let _ = ctx.run_ui(egui::RawInput::default(), |ui| {
            let r = ui.interact(whole, egui::Id::unique("p"), Sense::click_and_drag());
            (p.zoom, p.pan) = (4.0, Vec2::new(9000.0, -9000.0));
            p.fingers(ui.ctx(), &s, whole, &r);
        });
        let plate = p.plate(&s, whole);
        assert!(plate.contains_rect(whole) && (plate.left() - whole.left()).abs() < 0.01 && (plate.bottom() - whole.bottom()).abs() < 0.01, "{plate:?}");
        p.zoom = 1.0;
        let _ = ctx.run_ui(egui::RawInput::default(), |ui| {
            let r = ui.interact(whole, egui::Id::unique("p"), Sense::click_and_drag());
            p.fingers(ui.ctx(), &s, whole, &r);
        });
        assert_eq!(p.pan, Vec2::ZERO);
    }
}
