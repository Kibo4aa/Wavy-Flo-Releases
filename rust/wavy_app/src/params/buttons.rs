//! The buttons of headings and lines, drawn as effect_ui.h and main.cpp draw
//! them: a fold's chevron, the fx eye, the bin, a padlock, a point's pick
//! button and a push button.

use eframe::egui::{self, Align2, Color32, CornerRadius, CursorIcon, FontId, Pos2, Rect, Response, Sense, Shape, Stroke, StrokeKind, Vec2};

use crate::theme::{self, hex};
use crate::touch::small;

fn face(ui: &mut egui::Ui, size: Vec2, help: &str) -> (Rect, Response) {
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    let response = small::reached(ui, response, Sense::click());
    let response = response.on_hover_cursor(CursorIcon::PointingHand);
    let response = if help.is_empty() { response } else { response.on_hover_text(help) };
    (rect, response)
}

/// FxHeadButton's wash under the pointer.
fn wash(ui: &egui::Ui, rect: Rect, response: &Response, hover: Color32, pressed: Color32) {
    if !ui.is_enabled() {
        return;
    }
    if response.is_pointer_button_down_on() {
        ui.painter().rect_filled(rect.shrink(1.0), 4.0, pressed);
    } else if response.hovered() {
        ui.painter().rect_filled(rect.shrink(1.0), 4.0, hover);
    }
}

fn white(alpha: u8) -> Color32 {
    Color32::from_rgba_unmultiplied(255, 255, 255, alpha)
}

/// Open or folded: a chevron, down when open (FxChevron, 18 px).
pub fn chevron(ui: &mut egui::Ui, open: bool, help: &str) -> bool {
    let (rect, r) = face(ui, Vec2::splat(18.0), help);
    wash(ui, rect, &r, white(20), white(42));
    let down = r.is_pointer_button_down_on();
    let ink = hex(if down { 0x2D8CFF } else if r.hovered() { 0xFFFFFF } else { 0x9AA1B2 });
    let c = rect.center() + if down { Vec2::new(0.0, 0.5) } else { Vec2::ZERO };
    triangle(ui.painter(), c, open, ink);
    r.clicked()
}

/// The solid twirl triangle of a heading.
pub fn triangle(painter: &egui::Painter, c: Pos2, down: bool, ink: Color32) {
    let points = if down {
        vec![c + Vec2::new(-3.5, -2.0), c + Vec2::new(3.5, -2.0), c + Vec2::new(0.0, 2.5)]
    } else {
        vec![c + Vec2::new(-2.0, -3.5), c + Vec2::new(2.5, 0.0), c + Vec2::new(-2.0, 3.5)]
    };
    painter.add(Shape::convex_polygon(points, ink, Stroke::NONE));
}

/// Shown or hidden: After Effects' [fx] badge (FxEye, 22 x 16). Held and
/// dragged across the other badges of its `group`, it switches them all the
/// same way. `Some` when this one is to be switched now: `true` for a click
/// of its own or a swipe's first switch, `false` for the rest of a swipe.
pub fn eye(ui: &mut egui::Ui, on: bool, group: &str, help: &str) -> Option<bool> {
    // The drag is the badge's: a heading under it is not picked up with it.
    // (A finger's drag pushes the panel.)
    let (rect, r) = ui.allocate_exact_size(Vec2::new(22.0, 16.0), small::pick(Sense::click(), Sense::click_and_drag()));
    let r = small::reached(ui, r, Sense::click());
    let r = r.on_hover_cursor(CursorIcon::PointingHand);
    let r = if help.is_empty() { r } else { r.on_hover_text(help) };
    let hover = r.hovered() && ui.is_enabled();
    let down = r.is_pointer_button_down_on();
    wash(ui, rect, &r, white(22), white(45));
    if theme::classic() {
        fx_sign(ui.painter(), rect.center(), on, hover);
        return swipe(ui, rect, &r, group, on);
    }
    let c = rect.center();
    let patch = Rect::from_min_size(c - Vec2::new(10.0, 7.5), Vec2::new(20.0, 15.0));
    let (edge, width, fill) = if on {
        if down {
            (0x1F75D5, 1.2, Color32::from_rgb(22, 34, 50))
        } else if hover {
            (0x4DA6FF, 1.2, Color32::from_rgb(36, 52, 74))
        } else {
            (0x2D8CFF, 1.0, Color32::from_rgb(26, 36, 50))
        }
    } else if down {
        (0x383838, 1.0, Color32::from_rgb(18, 18, 18))
    } else if hover {
        (0x4E4E54, 1.0, Color32::from_rgb(30, 30, 32))
    } else {
        (0x323236, 1.0, Color32::from_rgb(22, 22, 24))
    };
    ui.painter().rect(patch, 3.0, fill, Stroke::new(width, hex(edge)), StrokeKind::Middle);
    let ink = hex(match (on, down, hover) {
        (true, true, _) => 0x80BFFF,
        (true, false, true) => 0xFFFFFF,
        (true, false, false) => 0x2D8CFF,
        (false, _, true) => 0x8E8E94,
        (false, _, false) => 0x5A5A60,
    });
    let mut job = egui::text::LayoutJob::default();
    job.append("fx", 0.0, egui::TextFormat { font_id: theme::bold(10.0), color: ink, italics: true, ..Default::default() });
    let galley = ui.painter().layout_job(job);
    ui.painter().galley(c - galley.size() / 2.0 - Vec2::new(0.0, 1.0), galley, ink);
    if !on {
        let slash = hex(if hover { 0x8E8E94 } else { 0x66666A });
        ui.painter().line_segment([patch.left_top() + Vec2::new(3.5, 11.5), patch.right_top() + Vec2::new(-3.5, 3.5)], Stroke::new(1.2, slash));
    }
    swipe(ui, rect, &r, group, on)
}

/// Classic's sign of an effect: "fx" in slanted letters and no box, faint and
/// struck through while the effect is off.
pub fn fx_sign(painter: &egui::Painter, c: Pos2, on: bool, hover: bool) {
    let ink = hex(match (on, hover) {
        (true, _) => 0xF0F0F0,
        (false, true) => 0x8E8E8E,
        (false, false) => 0x5A5A5A,
    });
    let galley = painter.layout_no_wrap("fx".to_string(), theme::effect_sign(12.0), ink);
    painter.galley(c - galley.size() / 2.0 - Vec2::new(0.0, 0.5), galley, ink);
    if !on {
        painter.line_segment([c + Vec2::new(-7.0, 4.5), c + Vec2::new(7.0, -4.5)], Stroke::new(1.2, ink));
    }
}

/// A swipe across [fx] badges (SwipeToggleFilter): what the one pressed is
/// being switched to, for those dragged over after it.
#[derive(Clone, Copy)]
struct Swipe {
    group: egui::Id,
    from: egui::Id,
    on: bool,
    /// Whether another badge has been passed over and switched.
    moved: bool,
}

/// What `eye` returns: the badge's own click, or its turn in a swipe.
fn swipe(ui: &egui::Ui, rect: Rect, r: &Response, group: &str, on: bool) -> Option<bool> {
    let key = egui::Id::unique("fx swipe");
    let group = egui::Id::unique(group);
    let clicked = r.clicked().then_some(true);
    let (pressed, down, released, pointer) = ui.input(|i| (i.pointer.primary_pressed(), i.pointer.primary_down(), i.pointer.primary_released(), i.pointer.interact_pos()));
    if pressed && r.is_pointer_button_down_on() {
        ui.data_mut(|d| d.insert_temp(key, Swipe { group, from: r.id, on: !on, moved: false }));
    }
    let Some(mut held) = ui.data(|d| d.get_temp::<Swipe>(key)).filter(|h| h.group == group) else { return clicked };
    if !down && !released {
        ui.data_mut(|d| d.remove::<Swipe>(key));
        return clicked;
    }
    // The one pressed keeps its click until the swipe goes on past it; then
    // it is switched with the rest, and letting go on it is no click.
    let own = held.from == r.id;
    if own && !held.moved {
        return clicked;
    }
    let over = own || (down && ui.is_enabled() && pointer.is_some_and(|p| rect.contains(p) && ui.clip_rect().contains(p)));
    if !over || on == held.on {
        return None;
    }
    let first = !held.moved;
    held.moved = true;
    ui.data_mut(|d| d.insert_temp(key, held));
    // The one pressed, drawn before this one, takes its turn next frame.
    ui.ctx().request_repaint();
    Some(first)
}

/// Remove: a bin, red under the pointer (FxBin, 22 px).
pub fn bin(ui: &mut egui::Ui, help: &str) -> bool {
    let (rect, r) = face(ui, Vec2::splat(22.0), help);
    wash(ui, rect, &r, hex(0x5A2A2E), white(45));
    let pen = Stroke::new(1.3, hex(if r.hovered() { 0xFF8A8A } else { 0x9AA0B0 }));
    let c = rect.center();
    let p = |x: f32, y: f32| c + Vec2::new(x, y);
    let painter = ui.painter();
    painter.line_segment([p(-5.5, -4.0), p(5.5, -4.0)], pen);
    painter.add(Shape::line(vec![p(-2.0, -4.0), p(-1.5, -6.0), p(1.5, -6.0), p(2.0, -4.0)], pen));
    painter.add(Shape::line(vec![p(-4.2, -2.5), p(-3.4, 6.0), p(3.4, 6.0), p(4.2, -2.5)], pen));
    painter.line_segment([p(-1.2, -1.0), p(-1.0, 4.0)], pen);
    painter.line_segment([p(1.2, -1.0), p(1.0, 4.0)], pen);
    r.clicked()
}

/// A padlock: blue and shut while locked (the Main Transform's Scale).
pub fn lock(ui: &mut egui::Ui, closed: bool, help: &str) -> bool {
    let (rect, r) = face(ui, Vec2::splat(18.0), help);
    if r.hovered() && ui.is_enabled() {
        ui.painter().rect_filled(rect, 3.0, hex(0x2A2E3B));
    }
    let mut colour = hex(if closed { 0x2D8CFF } else { 0x8A8A8A });
    if !ui.is_enabled() {
        colour = colour.gamma_multiply(0.45);
    }
    // main.cpp draws it on 18 units, shown as a 16 px icon.
    let k = 16.0 / 18.0;
    let origin = rect.center() - Vec2::splat(8.0);
    let p = |x: f32, y: f32| origin + Vec2::new(x, y) * k;
    let pen = Stroke::new(1.3 * k, colour);
    let shift = if closed { 0.0 } else { 3.0 };
    let (top, leg) = if closed { (2.5, 6.0) } else { (1.5, 5.0) };
    let middle = (8.5 + shift, top + 3.5);
    let arc: Vec<Pos2> = (0..=12)
        .map(|i| {
            let a = std::f32::consts::PI * (1.0 + i as f32 / 12.0);
            p(middle.0 + 3.5 * a.cos(), middle.1 + 3.5 * a.sin())
        })
        .collect();
    let painter = ui.painter();
    painter.add(Shape::line(arc, pen));
    painter.line_segment([p(5.0 + shift, leg), p(5.0 + shift, if closed { 8.5 } else { 6.5 })], pen);
    painter.line_segment([p(12.0 + shift, leg), p(12.0 + shift, 8.5)], pen);
    painter.rect_filled(Rect::from_min_max(p(3.5, 8.5), p(14.5, 15.5)), CornerRadius::same(1), colour);
    r.clicked()
}

/// A point's "pick it in the viewer" button: whether the point is being
/// picked, what it shows and what it says.
#[derive(Clone, Copy)]
pub struct PickButton<'a> {
    pub on: bool,
    pub mark: &'a str,
    pub help: &'a str,
}

impl PickButton<'static> {
    /// A point kept in percent of the layer's box (an effect's).
    pub fn in_box(on: bool) -> Self {
        let help = "Pick the point in the composition view: it is kept in percent of the layer's box, so it stays on the picture whatever the layer's size, place or turn";
        PickButton { on, mark: "\u{2316}", help }
    }
}

/// The pick button, pressed while picking.
pub fn pick(ui: &mut egui::Ui, button: PickButton) -> bool {
    let (rect, r) = face(ui, Vec2::splat(20.0), button.help);
    let (fill, edge, ink) = if button.on {
        (0x1B3F6E, 0x2D8CFF, 0x59A5FF)
    } else if r.hovered() {
        (0x383838, 0x2D8CFF, 0x2D8CFF)
    } else {
        (0x2A2A2A, 0x3E3E3E, 0xDEDEDE)
    };
    if theme::classic() {
        let at = rect.shrink(1.0);
        theme::button_face(ui.painter(), at, theme::Press { on: button.on, hovered: r.hovered(), down: r.is_pointer_button_down_on() });
        let ink = theme::button_ink(button.on, r.hovered(), true);
        if button.mark == "\u{2316}" {
            target(ui.painter(), rect.center(), ink);
        } else {
            ui.painter().text(rect.center(), Align2::CENTER_CENTER, button.mark, theme::bold(12.0), ink);
        }
        return r.clicked();
    }
    ui.painter().rect(rect, 3.0, hex(fill), Stroke::new(1.0, hex(edge)), StrokeKind::Inside);
    ui.painter().text(rect.center(), Align2::CENTER_CENTER, button.mark, theme::bold(13.0), hex(ink));
    r.clicked()
}

/// The sign of a point to be picked: a ring with four arms.
fn target(painter: &egui::Painter, c: Pos2, ink: Color32) {
    let pen = Stroke::new(1.1, ink);
    painter.circle_stroke(c, 2.6, pen);
    for (x, y) in [(1.0, 0.0), (-1.0, 0.0), (0.0, 1.0), (0.0, -1.0)] {
        let way = Vec2::new(x, y);
        painter.line_segment([c + way * 2.6, c + way * 5.5], pen);
    }
}

/// A small button of one mark (earlier, later, off the layer).
pub fn tool(ui: &mut egui::Ui, mark: &str, enabled: bool, help: &str) -> bool {
    let (rect, r) = ui.allocate_exact_size(Vec2::splat(18.0), if enabled { Sense::click() } else { Sense::hover() });
    let lit = enabled && r.hovered() && ui.is_enabled();
    if lit {
        ui.painter().rect_filled(rect, 3.0, hex(0x323232));
    }
    let ink = hex(if !enabled || !ui.is_enabled() {
        0x555555
    } else if lit {
        0xFFFFFF
    } else {
        0xD4D4D4
    });
    ui.painter().text(rect.center(), Align2::CENTER_CENTER, mark, FontId::proportional(12.0), ink);
    r.on_hover_text(help).clicked()
}

/// A push button of the lines' style.
pub fn push(ui: &mut egui::Ui, text: &str, help: &str) -> Response {
    let galley = ui.painter().layout_no_wrap(text.to_string(), FontId::proportional(11.0), Color32::PLACEHOLDER);
    let size = Vec2::new((galley.size().x + 22.0).max(40.0), galley.size().y + 6.0);
    let (rect, r) = face(ui, size, help);
    push_face(ui, rect, &r, galley);
    r
}

/// [`push`] filling `rect`: a panel's button the width of its page.
pub fn push_at(ui: &mut egui::Ui, rect: Rect, text: &str, help: &str) -> Response {
    let galley = ui.painter().layout_no_wrap(text.to_string(), FontId::proportional(11.0), Color32::PLACEHOLDER);
    let id = ui.scope_id().with(("params push", text));
    let response = ui.interact(rect, id, Sense::click()).on_hover_cursor(CursorIcon::PointingHand);
    let response = if help.is_empty() { response } else { response.on_hover_text(help) };
    push_face(ui, rect, &response, galley);
    response
}

/// The little arrow Qt draws at the foot of a button that opens a menu.
pub fn menu_mark(painter: &egui::Painter, button: Rect) {
    let tip = Pos2::new(button.right() - 7.0, button.bottom() - 5.0);
    painter.add(Shape::convex_polygon(vec![tip + Vec2::new(-4.0, -4.0), tip + Vec2::new(4.0, -4.0), tip], hex(0x9A9A9A), Stroke::NONE));
}

fn push_face(ui: &egui::Ui, rect: Rect, r: &Response, galley: std::sync::Arc<egui::Galley>) {
    let enabled = ui.is_enabled();
    let down = r.is_pointer_button_down_on() && enabled;
    let hover = r.hovered() && enabled;
    if theme::classic() {
        theme::button_face(ui.painter(), rect, theme::Press { on: false, hovered: hover, down });
        ui.painter().galley(rect.center() - galley.size() / 2.0, galley, hex(if !enabled { 0x555555 } else if hover { 0xFFFFFF } else { 0xDEDEDE }));
        return;
    }
    let (fill, edge) = if down { (0x1C1C1C, 0x262626) } else if hover { (0x323232, 0x4A4A4A) } else { (0x2A2A2A, 0x383838) };
    ui.painter().rect(rect, 3.0, hex(fill), Stroke::new(1.0, hex(edge)), StrokeKind::Inside);
    let ink = hex(if !enabled { 0x555555 } else if hover { 0xFFFFFF } else { 0xDEDEDE });
    ui.painter().galley(rect.center() - galley.size() / 2.0, galley, ink);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::params::testing::{button, moved, Bench};
    use eframe::egui::Event;

    /// Pressed and dragged across another badge, both switch the way the
    /// first goes, the rest of the swipe in the first switch's step; let go on
    /// the first again, it is not switched back.
    #[test]
    fn a_swipe_switches_the_badges_passed_over() {
        let mut bench = Bench::new();
        let mut on = [true, true];
        let mut steps = Vec::new();
        let mut frame = |events: Vec<Event>, on: &mut [bool; 2]| {
            bench.frame(events, |ui| {
                for (k, on) in on.iter_mut().enumerate() {
                    let at = Rect::from_min_size(Pos2::new(10.0, 10.0 + 40.0 * k as f32), Vec2::new(22.0, 16.0));
                    let mut inside = ui.new_child(egui::UiBuilder::new().max_rect(at).id_salt(k));
                    if let Some(step) = eye(&mut inside, *on, "test", "") {
                        *on = !*on;
                        steps.push(step);
                    }
                }
            });
        };
        frame(vec![moved(20.0, 18.0)], &mut on);
        frame(vec![button(20.0, 18.0, true)], &mut on);
        frame(vec![moved(20.0, 58.0)], &mut on);
        frame(Vec::new(), &mut on);
        assert_eq!(on, [false, false]);
        frame(vec![moved(20.0, 18.0)], &mut on);
        frame(vec![button(20.0, 18.0, false)], &mut on);
        frame(Vec::new(), &mut on);
        assert_eq!(on, [false, false]);
        // A click of its own again.
        frame(vec![button(20.0, 18.0, true)], &mut on);
        frame(vec![button(20.0, 18.0, false)], &mut on);
        assert_eq!(on, [true, false]);
        assert_eq!(steps, [true, false, true]);
    }
}
