//! A Properties page's lines, one call each (main.cpp's forms in the tabs of
//! the Properties panel): the name in its column, the control where the Qt
//! program puts it, and an [`Edit`] back.
//!
//! ```ignore
//! page::title(ui, "Repeater", 0x9090A8);
//! let mut copies = f64::from(l.repeater_copies);
//! let edit = page::number(ui, Line::new("Copies").on(enabled), &mut copies, &Num::new(1.0, 1000.0).decimals(0));
//! params::apply(s, edit, |s| ...);
//! ```
//!
//! | line                         | call                           |
//! |------------------------------|--------------------------------|
//! | a number, dragged or typed   | [`number`]                     |
//! | an angle, "0x+0,0°"          | [`number`] with `Num::angle()` |
//! | a list                       | [`choice`]                     |
//! | a switch                     | [`check`], [`check_words`]     |
//! | a colour                     | [`swatch`]                     |
//! | words only                   | [`readout`]                    |
//! | anything else in the column  | [`Line::room`] and [`place`]   |
//!
//! Around the lines: [`title`], [`hint`], [`fold`], [`button`] and
//! [`wide_button`].

use std::hash::Hash;

use eframe::egui::text::{LayoutJob, TextFormat};
use eframe::egui::{self, Align, FontId, Layout, Pos2, Rect, Sense, Stroke, UiBuilder, Vec2};

use super::{buttons, rows, transform, Edit, Num};
use crate::theme::{self, hex};
use crate::touch::small;

/// The page's margin, and how much further in a fold's lines sit.
pub const MARGIN: f32 = 12.0;
pub const INDENT: f32 = 10.0;

/// A line of a page: its name and tip, whether it is under a fold, and whether
/// it can be used.
#[derive(Clone, Copy)]
pub struct Line<'a> {
    pub name: &'a str,
    pub tip: &'a str,
    pub group: bool,
    pub on: bool,
    /// The hairline under it.
    pub ruled: bool,
}

impl<'a> Line<'a> {
    pub fn new(name: &'a str) -> Line<'a> {
        Line { name, tip: "", group: false, on: true, ruled: true }
    }

    /// A line with no hairline under it.
    pub fn bare(mut self) -> Self {
        self.ruled = false;
        self
    }

    pub fn tip(mut self, tip: &'a str) -> Self {
        self.tip = tip;
        self
    }

    /// Under a fold ([`fold`]).
    pub fn group(mut self, group: bool) -> Self {
        self.group = group;
        self
    }

    /// Whether its control can be used.
    pub fn on(mut self, on: bool) -> Self {
        self.on = on;
        self
    }

    /// The line drawn, `height` tall (18; 22 with a button, 24 with a list),
    /// and where its control goes -- a pixel down, as the Qt form sets them.
    pub fn room(self, ui: &mut egui::Ui, height: f32) -> Rect {
        rows::form_line(ui, self.group, self.name, self.tip, height, self.ruled).translate(Vec2::new(0.0, 1.0))
    }
}

/// A control's own place at `at`: switched off unless `on`, in the kit's own
/// disabled colours rather than egui's fading.
pub fn place(ui: &mut egui::Ui, at: Rect, salt: impl Hash + std::fmt::Debug, on: bool) -> egui::Ui {
    let mut inside = ui.new_child(UiBuilder::new().max_rect(at).layout(Layout::left_to_right(Align::Center)).id_salt(salt));
    inside.spacing_mut().item_spacing = Vec2::new(4.0, 0.0);
    if !on {
        inside.visuals_mut().disabled_alpha = 1.0;
        inside.disable();
    }
    inside
}

/// A number: 96 px at the most.
pub fn number(ui: &mut egui::Ui, line: Line, value: &mut f64, spec: &Num) -> Edit {
    let at = line.room(ui, 18.0);
    number_in(ui, at, (line.name, line.group), line.on, value, spec)
}

/// A number at the left of `at`.
pub fn number_in(ui: &mut egui::Ui, at: Rect, salt: impl Hash + std::fmt::Debug, on: bool, value: &mut f64, spec: &Num) -> Edit {
    let mut inside = place(ui, at, salt, on);
    let width = spec.width.unwrap_or(96.0);
    let rect = Rect::from_min_size(at.min, Vec2::new(at.width().min(width), small::pick(at.height(), 18.0)));
    let id = inside.scope_id().with("number");
    super::number_at(&mut inside, rect, id, value, spec)
}

/// Values at `at` as the Timeline's Transform rows arrange them
/// ([`transform::values`]).
pub fn values(ui: &mut egui::Ui, at: Rect, salt: impl Hash + std::fmt::Debug, on: bool, values: &mut [f64], specs: &[Num], lock: Option<(bool, &str)>) -> transform::Done {
    let mut inside = place(ui, at, salt, on);
    transform::values(&mut inside, "values", values, specs, lock, 0.0)
}

/// A list of `items`, `current` the one chosen; `tips` for the choices.
pub fn choice<S: AsRef<str>>(ui: &mut egui::Ui, line: Line, current: &mut usize, items: &[S], tips: &[&str]) -> Edit {
    let at = line.room(ui, 24.0);
    let mut inside = place(ui, at, (line.name, line.group), line.on);
    super::choice_tip(&mut inside, line.name, current, items, line.tip, tips)
}

/// A switch, its name in the name column.
pub fn check(ui: &mut egui::Ui, line: Line, on: &mut bool) -> Edit {
    let at = line.room(ui, 18.0);
    // Level with the name's letters, which sit a pixel below the middle.
    let rect = Rect::from_min_size(Pos2::new(at.left(), at.center().y - 6.0), Vec2::splat(14.0));
    let mut inside = place(ui, rect, (line.name, line.group), line.on);
    super::check(&mut inside, on, line.tip)
}

/// A switch with words of its own after it, in the value column.
pub fn check_words(ui: &mut egui::Ui, line: Line, on: &mut bool, words: &str) -> Edit {
    let at = line.room(ui, 18.0);
    let rect = Rect::from_min_size(Pos2::new(at.left(), at.center().y - 6.0), Vec2::new(at.width(), 14.0));
    let mut inside = place(ui, rect, (line.name, words), line.on);
    super::check_words(&mut inside, on, words, line.tip)
}

/// A colour, its dialog called and shaped as `dialog` says.
pub fn swatch(ui: &mut egui::Ui, line: Line, rgba: &mut [f32; 4], dialog: super::SwatchDialog) -> Edit {
    let at = line.room(ui, 18.0);
    let rect = small::pick(Rect::from_min_size(Pos2::new(at.left(), at.center().y - 9.0), Vec2::new(44.0, 18.0)), Rect::from_min_size(Pos2::new(at.left(), at.center().y - 5.0), Vec2::new(30.0, 12.0)));
    let mut inside = place(ui, rect, (line.name, line.group), line.on);
    super::swatch(&mut inside, line.name, rgba, line.tip, dialog)
}

/// What a line reads out, small and grey.
pub fn readout(ui: &mut egui::Ui, line: Line, text: &str) {
    let at = line.room(ui, 18.0);
    let ink = hex(0x9090A8);
    let galley = ui.painter().layout_no_wrap(text.to_string(), FontId::proportional(10.0), ink);
    ui.painter().galley(Pos2::new(at.left(), at.center().y - galley.size().y / 2.0), galley, ink);
}

/// A full-width strip of the page, `height` tall.
pub fn strip(ui: &mut egui::Ui, height: f32) -> Rect {
    ui.allocate_exact_size(Vec2::new(ui.available_width(), height), Sense::hover()).0
}

/// `text` with its left end and vertical middle at `at`.
pub fn words(ui: &egui::Ui, at: Pos2, text: &str, font: FontId, spacing: f32, ink: egui::Color32) {
    let format = TextFormat { font_id: font, color: ink, extra_letter_spacing: spacing, ..Default::default() };
    let galley = ui.painter().layout_job(LayoutJob::single_section(text.to_string(), format));
    ui.painter().galley(Pos2::new(at.x, at.y - galley.size().y / 2.0), galley, ink);
}

/// A page's capital heading, and the room down to its first line.
pub fn title(ui: &mut egui::Ui, text: &str, ink: u32) {
    if theme::classic() {
        let rect = strip(ui, 30.0);
        words(ui, Pos2::new(rect.left() + MARGIN, rect.top() + 15.0), text, theme::bold(11.0), 0.0, theme::TEXT());
        return;
    }
    let rect = strip(ui, 38.0);
    words(ui, Pos2::new(rect.left() + MARGIN, rect.top() + 18.0), &text.to_uppercase(), theme::bold(10.0), 1.4, hex(ink));
}

/// Wrapped words of the page, `size` px in `ink`, a pixel down as a Qt label
/// sets them.
pub fn text(ui: &mut egui::Ui, text: &str, size: f32, ink: egui::Color32, group: bool) {
    let left = MARGIN + if group { INDENT } else { 0.0 };
    let width = (ui.available_width() - left - MARGIN).max(40.0);
    let galley = ui.painter().layout(text.to_string(), FontId::proportional(size), ink, width);
    let rect = strip(ui, galley.size().y + 1.0);
    ui.painter().galley(Pos2::new(rect.left() + left, rect.top() + 1.0), galley, ink);
}

/// A page's note on what its settings do; under a fold it is a line of the
/// form, with the line's rule and space after it.
pub fn hint(ui: &mut egui::Ui, words: &str, group: bool) {
    text(ui, words, 10.0, hex(0x9090A8), group);
    if group {
        let rect = strip(ui, 4.0);
        let y = rect.top() + 3.5;
        let line = [Pos2::new(rect.left() + MARGIN, y), Pos2::new(rect.right() - MARGIN, y)];
        ui.painter().line_segment(line, Stroke::new(1.0, hex(0x141416)));
    }
}

/// A fold with its lines under it when `open` (main.cpp's FxFold), a guide
/// down their left; true when its heading was clicked.
pub fn fold(ui: &mut egui::Ui, title: &str, open: bool, body: impl FnOnce(&mut egui::Ui)) -> bool {
    let clicked = rows::form_fold(ui, title, open);
    if open {
        ui.add_space(4.0);
        let top = ui.cursor().top();
        body(ui);
        ui.add_space(1.0);
        rows::form_guide(ui, top - 2.0, ui.cursor().top());
    }
    clicked
}

/// A push button with its left top at `at`: what it did and where it is.
pub fn button(ui: &mut egui::Ui, at: Pos2, text: &str, tip: &str, on: bool) -> egui::Response {
    let rect = Rect::from_min_size(at, Vec2::new(320.0, 23.0));
    let mut inside = ui.new_child(UiBuilder::new().max_rect(rect).layout(Layout::left_to_right(Align::Min)).id_salt(("page button", text)));
    if !on {
        inside.visuals_mut().disabled_alpha = 1.0;
        inside.disable();
    }
    buttons::push(&mut inside, text, tip)
}

/// A push button the width of the page (of the fold's lines in a `group`),
/// `height` tall; in a group the line's 3 px of space follows it.
pub fn wide_button(ui: &mut egui::Ui, text: &str, tip: &str, on: bool, group: bool, height: f32) -> bool {
    let height = small::pick(height.max(28.0), height);
    let rect = strip(ui, height + if group { 3.0 } else { 0.0 });
    let left = MARGIN + if group { INDENT } else { 0.0 };
    let at = Rect::from_min_max(Pos2::new(rect.left() + left, rect.top()), Pos2::new(rect.right() - MARGIN, rect.top() + height));
    let mut inside = place(ui, at, ("wide button", text), on);
    buttons::push_at(&mut inside, at, text, tip).clicked()
}
