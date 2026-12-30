//! The switches: effect_ui.h's small square of a line (filled blue when on),
//! and a box with its words beside it (fxCheckBoxStyle: a white tick).

use eframe::egui::{self, CursorIcon, FontId, Rect, Sense, Shape, Stroke, StrokeKind, Vec2};

use super::Edit;
use crate::theme::{self, hex};
use crate::touch::small;

/// Classic's box: a line round it and nothing in it, a white tick when on.
pub(crate) fn plain_box(painter: &egui::Painter, at: Rect, on: bool, hovered: bool, enabled: bool) {
    let at = at.shrink(1.0);
    let edge = hex(if !enabled {
        0x404040
    } else if hovered {
        0x2D8CFF
    } else {
        0x6E6E6E
    });
    painter.rect(at, 1.0, egui::Color32::TRANSPARENT, Stroke::new(1.0, edge), StrokeKind::Inside);
    if on {
        let tick = [(-2.8, 0.1), (-0.8, 2.2), (3.0, -2.2)].map(|(x, y)| at.center() + Vec2::new(x, y)).to_vec();
        painter.add(Shape::line(tick, Stroke::new(1.5, hex(if enabled { 0xF0F0F0 } else { 0x666666 }))));
    }
}

/// The lines' square: filled blue when on.
fn square(ui: &egui::Ui, at: Rect, on: bool, hovered: bool) {
    if theme::classic() {
        plain_box(ui.painter(), at, on, hovered, ui.is_enabled());
        return;
    }
    let fill = hex(if on { 0x2D8CFF } else { 0x1E1E1E });
    let edge = hex(if !ui.is_enabled() {
        0x333333
    } else if on || hovered {
        0x2D8CFF
    } else {
        0x444444
    });
    ui.painter().rect(at, 2.0, fill, Stroke::new(1.0, edge), StrokeKind::Inside);
}

/// A switch whose name stands in the line's name column.
pub fn check(ui: &mut egui::Ui, on: &mut bool, help: &str) -> Edit {
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(14.0), Sense::click());
    let response = small::reached(ui, response, Sense::click());
    let edit = flip(on, response.clicked());
    square(ui, rect, *on, response.hovered());
    let response = response.on_hover_cursor(CursorIcon::PointingHand);
    if !help.is_empty() {
        response.on_hover_text(help);
    }
    edit
}

/// The lines' square with its words straight after it (effect_ui.h's lines
/// style gives a box with text no spacing, and no other ink when off).
pub fn check_words(ui: &mut egui::Ui, on: &mut bool, text: &str, help: &str) -> Edit {
    let ink = hex(0xDEDEDE);
    let galley = ui.painter().layout_no_wrap(text.to_string(), FontId::proportional(11.0), ink);
    let size = Vec2::new(14.0 + 1.0 + theme::pick(3.0, 0.0) + galley.size().x, 14.0);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    let response = small::reached(ui, response, Sense::click());
    let edit = flip(on, response.clicked());
    square(ui, Rect::from_min_size(rect.min, Vec2::splat(14.0)), *on, response.hovered());
    ui.painter().galley(egui::pos2(rect.left() + 15.0 + theme::pick(3.0, 0.0), rect.center().y - galley.size().y / 2.0), galley, ink);
    let response = response.on_hover_cursor(CursorIcon::PointingHand);
    if !help.is_empty() {
        response.on_hover_text(help);
    }
    edit
}

/// A switch with its words.
pub fn check_text(ui: &mut egui::Ui, on: &mut bool, text: &str, help: &str) -> Edit {
    check_inked(ui, on, text, 0xC0C4D4, help)
}

/// [`check_text`] with its words in `ink`.
pub fn check_inked(ui: &mut egui::Ui, on: &mut bool, text: &str, ink: u32, help: &str) -> Edit {
    let enabled = ui.is_enabled();
    let ink = hex(if enabled { ink } else { 0x5C6070 });
    let galley = ui.painter().layout_no_wrap(text.to_string(), FontId::proportional(11.0), ink);
    let size = Vec2::new(14.0 + 6.0 + galley.size().x, galley.size().y.max(14.0));
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    let edit = flip(on, response.clicked());
    let at = Rect::from_min_size(egui::pos2(rect.left(), rect.center().y - 7.0), Vec2::splat(14.0));
    let hovered = enabled && response.hovered();
    let (fill, edge) = match (*on, enabled) {
        (true, true) if hovered => (hex(0x4DA3FF), hex(0x4DA3FF)),
        (true, true) => (hex(0x2D8CFF), hex(0x2D8CFF)),
        (true, false) => (hex(0x34445E), hex(0x34445E)),
        (false, true) => (hex(0x15171C), hex(if hovered { 0x2D8CFF } else { 0x7A8296 })),
        (false, false) => (egui::Color32::TRANSPARENT, hex(0x454A58)),
    };
    let painter = ui.painter();
    if theme::classic() {
        plain_box(painter, at, *on, hovered, enabled);
    } else {
        painter.rect(at, 3.0, fill, Stroke::new(1.0, edge), StrokeKind::Inside);
    }
    if *on && !theme::classic() {
        // resources/check.svg, in the 12 px inside the border.
        let o = at.min + Vec2::splat(1.0);
        let tick = vec![o + Vec2::new(2.6, 6.3), o + Vec2::new(4.9, 8.5), o + Vec2::new(9.4, 3.6)];
        painter.add(Shape::line(tick, Stroke::new(1.7, egui::Color32::WHITE)));
    }
    painter.galley(egui::pos2(at.right() + 6.0, rect.center().y - galley.size().y / 2.0), galley, ink);
    let response = response.on_hover_cursor(CursorIcon::PointingHand);
    if !help.is_empty() {
        response.on_hover_text(help);
    }
    edit
}

fn flip(on: &mut bool, clicked: bool) -> Edit {
    if clicked {
        *on = !*on;
        Edit::AT_ONCE
    } else {
        Edit::default()
    }
}
