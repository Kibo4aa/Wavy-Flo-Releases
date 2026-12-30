//! A value with its sign in front and a small v after it (the Character
//! panel's cells): dragged or clicked to type, as a [`number`](super::number).

use std::hash::Hash;

use eframe::egui::{self, Align2, Color32, FontId, Painter, Rect, Sense, Vec2};

use super::{number_at, Edit, Num};
use crate::theme::hex;

/// `value` in `rect` (111 x 22 there), its sign `mark` at the left, `help` on
/// the sign.
pub fn cell(ui: &mut egui::Ui, rect: Rect, salt: impl Hash + std::fmt::Debug, mark: fn(&Painter, Rect, Color32), value: &mut f64, spec: &Num, help: &str) -> Edit {
    let id = ui.scope_id().with(("params cell", salt));
    if ui.is_enabled() && ui.rect_contains_pointer(rect) {
        ui.painter().rect_filled(rect, 3.0, Color32::from_white_alpha(10));
    }
    let icon = Rect::from_min_size(egui::pos2(rect.left() + 4.0, rect.center().y - 9.0), Vec2::splat(18.0));
    let over = ui.interact(icon, id.with("mark"), Sense::hover());
    mark(&ui.painter_at(icon), icon, hex(if ui.is_enabled() { 0x9AA0B4 } else { 0x555A66 }));
    if !help.is_empty() {
        over.on_hover_text(help);
    }
    let arrow = egui::pos2(rect.right() - 8.0, rect.center().y - 1.0);
    ui.painter().text(arrow, Align2::CENTER_CENTER, "\u{25BE}", FontId::proportional(9.0), hex(0x5A6072));
    let at = Rect::from_min_max(egui::pos2(icon.right() + 2.0, rect.center().y - 10.0), egui::pos2(rect.right() - 14.0, rect.center().y + 10.0));
    number_at(ui, at, id, value, &spec.strong())
}
