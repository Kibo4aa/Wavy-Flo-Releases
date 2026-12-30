//! Paragraph settings of a text (the Character panel's): the alignment
//! buttons and the room about paragraphs.

use eframe::egui::{self, FontId, Vec2};

use super::{marks, number_at, space, Edit, Num};
use crate::theme::hex;

const ALIGN: [&str; 4] = ["Align Left", "Align Center", "Align Right", "Justify"];

/// The four alignment buttons in a row, the one in use (0 left, 1 centre,
/// 2 right, 3 justify) filled; the one clicked.
pub fn align(ui: &mut egui::Ui, current: i32) -> Option<i32> {
    let mut clicked = None;
    for (k, help) in (0..).zip(ALIGN) {
        if marks::button(ui, current == k, help, |p, r, ink| marks::paragraph(p, r, ink, k)).clicked() {
            clicked = Some(k);
        }
    }
    clicked
}

/// Name, tip and least value of each number of [`spacing`], in its order.
pub const SPACING: [(&str, &str, f64); 4] = [
    ("Space Between", "Room added between one paragraph and the next", 0.0),
    ("Indent Start", "Every line moved in from its start: the left, the top in vertical text", 0.0),
    ("Indent End", "Every line kept back from its end: the right, the bottom in vertical text", 0.0),
    ("First Line", "Each paragraph's first line indented beyond the start; below 0 it hangs out, back to the start", -10000.0),
];

/// Space Between, Indent Start, Indent End and First Line, each on a row: its
/// name, then its number in px. Which of them changed.
pub fn spacing(ui: &mut egui::Ui, values: &mut [f64; 4]) -> (Edit, usize) {
    let mut edit = Edit::default();
    let mut which = 0;
    for (k, ((name, tip, least), value)) in SPACING.into_iter().zip(values.iter_mut()).enumerate() {
        let row = space::row(ui, 20.0);
        let [left, right] = space::halves(row);
        ui.painter().text(left.left_center(), egui::Align2::LEFT_CENTER, name, FontId::proportional(11.0), hex(if ui.is_enabled() { 0x8A90A4 } else { 0x5C6070 }));
        let at = right.shrink2(Vec2::new(0.0, 1.0));
        let id = ui.scope_id().with(("params paragraph", name));
        let spec = Num::new(least, 10000.0).decimals(1).suffix(" px").strong().tip(tip);
        let e = number_at(ui, at, id, value, &spec);
        if e.changed {
            which = k;
        }
        edit.merge(e);
    }
    (edit, which)
}
