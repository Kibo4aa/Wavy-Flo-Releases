//! The strip a panel of Classic's is headed with: a tab with its grip, and at
//! the right three short lines that open the panel's menu. The docks draw
//! their own tabs (app.rs `dock_style`); the Timeline and the Panels, whose
//! docks have no title, draw theirs with these.

use eframe::egui::{self, Align2, Color32, CornerRadius, FontId, Painter, Pos2, Rect, Response, Sense, Stroke, StrokeKind, Vec2};

use crate::theme::two;

/// How tall the strip is, the line at its foot with it.
pub const HEIGHT: f32 = 24.0;

const GROUND: u32 = 0x252525;
const LINE: u32 = 0x232323;
const PANEL: u32 = 0x333333;
const BEHIND: u32 = 0x2E2E2E;

fn grey(v: u32) -> Color32 {
    two(v, v)
}

/// The dots a tab is taken by, their middle at `c`.
pub fn grip(painter: &Painter, c: Pos2) {
    for row in 0..4 {
        for column in 0..2 {
            let at = c + Vec2::new(column as f32 * 2.5 - 1.25, row as f32 * 2.5 - 3.75);
            painter.rect_filled(Rect::from_center_size(at, Vec2::splat(1.0)), 0.0, grey(0x7A7A7A));
        }
    }
}

/// The strip's ground and the line at its foot.
pub fn ground(painter: &Painter, strip: Rect) {
    painter.rect_filled(strip, 0.0, grey(GROUND));
    let y = strip.bottom() - 0.5;
    painter.line_segment([Pos2::new(strip.left(), y), Pos2::new(strip.right(), y)], Stroke::new(1.0, grey(LINE)));
}

/// A tab `name` with its left edge at `x`: its response, and whether its cross
/// (on the tab in front, if `closes`) was clicked.
pub fn tab(ui: &mut egui::Ui, strip: Rect, x: f32, name: &str, front: bool, closes: bool) -> (Response, bool) {
    let ink = grey(if front { 0xD8D8D8 } else { 0xA2A2A2 });
    let galley = ui.painter().layout_no_wrap(name.to_string(), FontId::proportional(11.0), ink);
    let cross = front && closes;
    let width = 18.0 + galley.size().x + if cross { 22.0 } else { 9.0 };
    let top = strip.top() + if front { 3.0 } else { 4.0 };
    let rect = Rect::from_min_max(Pos2::new(x, top), Pos2::new(x + width, strip.bottom() - if front { 0.0 } else { 1.0 }));
    let id = ui.scope_id().with(("strip tab", x as i32));
    let response = ui.interact(rect, id, Sense::click_and_drag()).on_hover_cursor(egui::CursorIcon::Grab);
    let painter = ui.painter();
    let round = CornerRadius { nw: 3, ne: 3, sw: 0, se: 0 };
    painter.rect(rect, round, grey(if front { PANEL } else if response.hovered() { 0x383838 } else { BEHIND }), Stroke::new(1.0, grey(LINE)), StrokeKind::Inside);
    if front {
        // Open to the panel under it.
        let foot = Rect::from_min_max(Pos2::new(rect.left() + 1.0, rect.bottom() - 1.0), Pos2::new(rect.right() - 1.0, rect.bottom()));
        painter.rect_filled(foot, 0.0, grey(PANEL));
    }
    let mid = rect.center().y;
    grip(painter, Pos2::new(rect.left() + 9.0, mid));
    let size = galley.size();
    painter.galley(Pos2::new(rect.left() + 17.0, mid - size.y / 2.0), galley, ink);
    let mut closed = false;
    if cross {
        let at = Rect::from_center_size(Pos2::new(rect.right() - 11.0, mid), Vec2::splat(14.0));
        let r = ui.interact(at, id.with("cross"), Sense::click()).on_hover_text("Close Panel");
        cross_mark(ui.painter(), at.center(), r.hovered());
        closed = r.clicked();
    }
    (response, closed)
}

/// A tab's cross.
pub fn cross_mark(painter: &Painter, c: Pos2, hovered: bool) {
    let pen = Stroke::new(1.0, grey(if hovered { 0xFFFFFF } else { 0x7A7A7A }));
    painter.line_segment([c + Vec2::new(-3.0, -3.0), c + Vec2::new(3.0, 3.0)], pen);
    painter.line_segment([c + Vec2::new(3.0, -3.0), c + Vec2::new(-3.0, 3.0)], pen);
}

/// The three lines that open a panel's menu, about `c`.
pub fn menu_mark(ui: &mut egui::Ui, c: Pos2, salt: impl std::hash::Hash + std::fmt::Debug, tip: String) -> Response {
    let at = Rect::from_center_size(c, Vec2::new(18.0, 16.0));
    let r = ui.interact(at, ui.scope_id().with(("panel menu", salt)), Sense::click()).on_hover_text(tip);
    let pen = Stroke::new(1.0, grey(if r.hovered() { 0xFFFFFF } else { 0xA2A2A2 }));
    for dy in [-3.0, 0.0, 3.0] {
        let y = (c.y + dy).floor() + 0.5;
        ui.painter().line_segment([Pos2::new(c.x - 4.5, y), Pos2::new(c.x + 4.5, y)], pen);
    }
    r
}

/// A panel's edge: gold round the one last clicked in.
pub fn edge(painter: &Painter, panel: Rect, front: bool) {
    painter.rect_stroke(panel, 0.0, Stroke::new(1.0, grey(if front { 0xB07F29 } else { LINE })), StrokeKind::Inside);
}

/// A magnifying glass at the left of a search field.
pub fn glass(painter: &Painter, c: Pos2, ink: Color32) {
    painter.circle_stroke(c + Vec2::new(-1.0, -1.0), 3.2, Stroke::new(1.1, ink));
    painter.line_segment([c + Vec2::new(1.4, 1.4), c + Vec2::new(4.2, 4.2)], Stroke::new(1.3, ink));
}

/// Words cut to a field's or a button's middle left.
pub fn words(painter: &Painter, at: Pos2, text: &str, ink: Color32) {
    painter.text(at, Align2::LEFT_CENTER, text, FontId::proportional(11.0), ink);
}
