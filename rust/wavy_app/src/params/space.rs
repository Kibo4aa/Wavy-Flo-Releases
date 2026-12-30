//! How far apart the parts of a panel stand: one place for the panels'
//! spacing, so that panels built of this kit look alike.

use eframe::egui::{self, Rect, Sense, Vec2};

/// Between the numbers of a point or a position (X, Y, Z), and before the
/// button after them.
pub const FIELD_GAP: f32 = 8.0;
/// The Character panel's grid (the Text Setting drawer): the gap between its
/// columns and between its rows.
pub const GAP: f32 = 6.0;
pub const ROW_GAP: f32 = 4.0;
/// A control's height there, and the width of a value cell (two of the four
/// columns of a 228 px grid).
pub const CONTROL: f32 = 22.0;
pub const CELL: f32 = 111.0;
/// Between the buttons of a row of drawn marks.
pub const BUTTON_GAP: f32 = 2.0;

/// The next row of a panel, `height` tall and as wide as the panel.
pub fn row(ui: &mut egui::Ui, height: f32) -> Rect {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), height), Sense::hover());
    rect
}

/// A row's two halves, [`GAP`] apart, each [`CELL`] wide where there is room.
pub fn halves(row: Rect) -> [Rect; 2] {
    let width = ((row.width() - GAP) / 2.0).min(CELL);
    let left = Rect::from_min_size(row.min, Vec2::new(width, row.height()));
    let right = Rect::from_min_size(egui::pos2(row.right() - width, row.top()), Vec2::new(width, row.height()));
    [left, right]
}
