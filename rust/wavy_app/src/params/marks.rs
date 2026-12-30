//! Buttons of drawn marks (the Character panel's style and paragraph rows) and
//! the marks themselves, painted as main.cpp paints their pictures.

use eframe::egui::text::{LayoutJob, TextFormat};
use eframe::egui::{self, Align2, Color32, CursorIcon, FontId, Painter, Rect, Response, Sense, Stroke, Vec2};

use crate::theme::{self, hex};

/// The size of a mark's button.
pub const SIZE: Vec2 = Vec2::new(26.0, 22.0);

/// A button with `mark` drawn on it: grey, white under the pointer and while
/// `on`, which fills it too.
pub fn button(ui: &mut egui::Ui, on: bool, help: &str, mark: impl FnOnce(&Painter, Rect, Color32)) -> Response {
    let (rect, response) = ui.allocate_exact_size(SIZE, Sense::click());
    let enabled = ui.is_enabled();
    let hover = enabled && response.hovered();
    if theme::classic() {
        theme::button_face(ui.painter(), rect, theme::Press { on, hovered: hover, down: enabled && response.is_pointer_button_down_on() });
    } else if on {
        ui.painter().rect_filled(rect, 3.0, hex(0x383D4C));
    } else if hover {
        ui.painter().rect_filled(rect, 3.0, Color32::from_white_alpha(20));
    }
    let ink = if theme::classic() { theme::button_ink(on, hover, enabled) } else { hex(if !enabled { 0x555A66 } else if on || hover { 0xFFFFFF } else { 0x8E94A4 }) };
    mark(ui.painter(), rect, ink);
    let response = response.on_hover_cursor(CursorIcon::PointingHand);
    if help.is_empty() {
        response
    } else {
        response.on_hover_text(help)
    }
}

/// The short line between two groups of a row of buttons.
pub fn divider(ui: &mut egui::Ui) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(1.0, SIZE.y), Sense::hover());
    ui.painter().rect_filled(Rect::from_center_size(rect.center(), Vec2::new(1.0, 14.0)), 0.0, hex(0x444A5E));
}

/// Letters for a mark ("B", "I", "AA", "fi"), slanted when `italic`.
pub fn letters(painter: &Painter, rect: Rect, ink: Color32, text: &str, font: FontId, italic: bool) {
    let mut job = LayoutJob::default();
    job.append(text, 0.0, TextFormat { font_id: font, color: ink, italics: italic, ..Default::default() });
    let galley = painter.layout_job(job);
    painter.galley(rect.center() - galley.size() / 2.0, galley, ink);
}

/// Small Caps: a capital and a smaller one on the same line.
pub fn small_caps(painter: &Painter, rect: Rect, ink: Color32) {
    let big = painter.layout_no_wrap("A".to_owned(), theme::bold(11.0), ink);
    let small = painter.layout_no_wrap("A".to_owned(), theme::bold(8.0), ink);
    let left = rect.center().x - (big.size().x + small.size().x + 1.0) / 2.0;
    let baseline = rect.center().y + 4.0;
    let wide = big.size().x;
    let (h_big, h_small) = (big.size().y, small.size().y);
    // Each galley reaches its descent below the line.
    painter.galley(egui::pos2(left, baseline + 2.8 - h_big), big, ink);
    painter.galley(egui::pos2(left + wide + 1.0, baseline + 2.0 - h_small), small, ink);
}

/// Where a mark drawn on an 18 x 18 picture goes: at 16 px in the middle of
/// `rect`, its points scaled.
fn picture(rect: Rect) -> impl Fn(f32, f32) -> egui::Pos2 {
    let k = 16.0 / 18.0;
    let o = rect.center() - Vec2::splat(8.0);
    move |x: f32, y: f32| o + Vec2::new(x, y) * k
}

/// Four lines of a paragraph, set left (0), centred (1), right (2) or
/// justified (3).
pub fn paragraph(painter: &Painter, rect: Rect, ink: Color32, kind: i32) {
    let p = picture(rect);
    let pen = Stroke::new(1.35, ink);
    for j in 0..4 {
        let length = if kind == 3 { 14.0 } else if j % 2 == 1 { 8.0 } else { 14.0 };
        let x = match kind {
            1 => (18.0 - length) / 2.0,
            2 => 16.0 - length,
            _ => 2.0,
        };
        let y = 3.0 + j as f32 * 4.0;
        painter.line_segment([p(x - 0.5, y), p(x + length + 0.5, y)], pen);
    }
}

/// Vertical text: three columns, the middle one shorter, and the way they
/// read -- down.
pub fn columns(painter: &Painter, rect: Rect, ink: Color32) {
    let p = picture(rect);
    let pen = Stroke::new(1.35, ink);
    for j in 0..3 {
        let x = 15.0 - j as f32 * 4.0;
        painter.line_segment([p(x, 3.0), p(x, if j == 1 { 10.0 } else { 15.0 })], pen);
    }
    painter.line_segment([p(3.0, 3.0), p(3.0, 14.0)], pen);
    painter.line_segment([p(3.0, 14.0), p(1.0, 11.5)], pen);
    painter.line_segment([p(3.0, 14.0), p(5.0, 11.5)], pen);
}

// The signs of the value cells, each on an 18 x 18 square.

/// Font size: a large T and a small one.
pub fn size(painter: &Painter, rect: Rect, ink: Color32) {
    let o = rect.min;
    painter.text(o + Vec2::new(1.0, 9.0), Align2::LEFT_CENTER, "T", theme::bold(14.5), ink);
    painter.text(o + Vec2::new(9.0, 10.0), Align2::LEFT_CENTER, "T", theme::bold(10.5), ink);
}

/// Leading: two lines of type and the line between them.
pub fn leading(painter: &Painter, rect: Rect, ink: Color32) {
    let o = rect.min;
    let font = theme::bold(9.0);
    painter.text(o + Vec2::new(9.0, 4.5), Align2::CENTER_CENTER, "A", font.clone(), ink);
    painter.line_segment([o + Vec2::new(2.0, 9.0), o + Vec2::new(16.0, 9.0)], Stroke::new(1.0, hex(0x707688)));
    painter.text(o + Vec2::new(9.0, 13.5), Align2::CENTER_CENTER, "A", font, ink);
}

/// Tracking: letters and an arrow both ways under them.
pub fn tracking(painter: &Painter, rect: Rect, ink: Color32) {
    let o = rect.min;
    painter.text(o + Vec2::new(9.0, 6.0), Align2::CENTER_CENTER, "VA", theme::bold(9.0), ink);
    let pen = Stroke::new(1.0, hex(0x707688));
    let p = |x: f32, y: f32| o + Vec2::new(x, y);
    painter.line_segment([p(3.0, 14.0), p(15.0, 14.0)], pen);
    for (at, way) in [(3.0, 2.0), (15.0, -2.0)] {
        painter.line_segment([p(at, 14.0), p(at + way, 12.0)], pen);
        painter.line_segment([p(at, 14.0), p(at + way, 16.0)], pen);
    }
}

/// Stroke width: three bars, each heavier.
pub fn stroke(painter: &Painter, rect: Rect, ink: Color32) {
    let o = rect.min;
    for (y, h, r) in [(4.0, 1.5, 0.75), (8.0, 2.5, 1.0), (13.0, 3.5, 1.25)] {
        painter.rect_filled(Rect::from_min_size(o + Vec2::new(2.0, y), Vec2::new(14.0, h)), r, ink);
    }
}
