//! effect_ui.h's FxChoice: a list shown as its choice in blue with a small
//! chevron after it, and a dark popup of the choices; and the boxed list
//! ([`combo`], a QComboBox of the panels).

use std::hash::Hash;

use eframe::egui::text::{LayoutJob, TextFormat, TextWrapping};
use eframe::egui::{self, Align2, Color32, CursorIcon, FontId, Frame, Id, Margin, Rect, Response, Sense, Shape, Stroke, StrokeKind, Vec2};

use super::Edit;
use crate::theme::{self, hex};
use crate::touch::small;

/// How high a list's choices are, on a phone and anywhere else.
#[allow(non_snake_case)]
fn ROW() -> f32 {
    small::pick(30.0, 22.0)
}
/// Qt's combo boxes show ten choices and scroll the rest.
const MOST: f32 = 10.0;

/// A list of `items` with `current` chosen.
pub fn choice<S: AsRef<str>>(ui: &mut egui::Ui, salt: impl Hash + std::fmt::Debug, current: &mut usize, items: &[S]) -> Edit {
    choice_tip(ui, salt, current, items, "", &[])
}

/// [`choice`] with `help` on the value and a tip on each of the choices that
/// `tips` gives one.
pub fn choice_tip<S: AsRef<str>>(ui: &mut egui::Ui, salt: impl Hash + std::fmt::Debug, current: &mut usize, items: &[S], help: &str, tips: &[&str]) -> Edit {
    choice_from(ui, salt, current, items, help, tips, CLASSIC)
}

/// [`choice`] that on Classic is at least `least` wide.
pub fn choice_wide<S: AsRef<str>>(ui: &mut egui::Ui, salt: impl Hash + std::fmt::Debug, current: &mut usize, items: &[S], help: &str, least: f32) -> Edit {
    choice_from(ui, salt, current, items, help, &[], least.max(CLASSIC))
}

fn choice_from<S: AsRef<str>>(ui: &mut egui::Ui, salt: impl Hash + std::fmt::Debug, current: &mut usize, items: &[S], help: &str, tips: &[&str], least: f32) -> Edit {
    let font = FontId::proportional(11.0);
    let widest = items.iter().map(|t| ui.painter().layout_no_wrap(t.as_ref().to_string(), font.clone(), Color32::WHITE).size().x).fold(0.0_f32, f32::max);
    let classic = theme::classic();
    let width = if classic { (widest + 30.0).max(least) } else { widest + 24.0 }.min(ui.available_width().max(24.0));
    let (rect, _) = ui.allocate_exact_size(Vec2::new(width, small::pick(26.0, 18.0)), Sense::hover());
    let id = ui.scope_id().with(("params choice", salt));
    let response = ui.interact(rect, id, Sense::click());
    let popup = id.with("list");
    let open = egui::Popup::is_id_open(ui.ctx(), popup);
    let enabled = ui.is_enabled();

    let painter = ui.painter();
    if classic {
        let box_at = rect.shrink2(Vec2::new(0.0, 0.5));
        list_box(ui, box_at, items.get(*current).map_or("", |s| s.as_ref()), response.hovered() || open, None);
        let picked = list(&response, popup, *current, items, tips, &[], rect.width() + 4.0);
        let response = response.on_hover_cursor(CursorIcon::PointingHand);
        if !help.is_empty() && !open {
            response.on_hover_text(help);
        }
        return chosen(current, picked);
    }
    if enabled && (response.hovered() || open) {
        painter.rect(rect.expand2(Vec2::new(4.0, 0.0)), 3.0, hex(0x26262B), Stroke::new(1.0, hex(0x383842)), StrokeKind::Inside);
    }
    let ink = hex(if !enabled { 0x757575 } else if response.hovered() { 0x59A5FF } else { 0x2D8CFF });
    let shown = items.get(*current).map_or("", |s| s.as_ref());
    let mut job = LayoutJob::default();
    job.append(shown, 0.0, TextFormat { font_id: font.clone(), color: ink, ..Default::default() });
    job.wrap = TextWrapping { max_width: (rect.width() - 13.0).max(1.0), max_rows: 1, break_anywhere: true, ..Default::default() };
    let galley = painter.layout_job(job);
    let text_width = galley.size().x;
    let left = rect.left();
    painter.galley(egui::pos2(left, rect.center().y - galley.size().y / 2.0), galley, ink);
    let c = egui::pos2((left + text_width + 6.0).min(rect.right() - 7.0), rect.center().y + 0.5);
    painter.add(Shape::convex_polygon(vec![c + Vec2::new(-3.5, -2.0), c + Vec2::new(3.5, -2.0), c + Vec2::new(0.0, 2.5)], ink, Stroke::NONE));

    let picked = list(&response, popup, *current, items, tips, &[], (rect.width() + 16.0).max(widest + 40.0));
    let response = response.on_hover_cursor(CursorIcon::PointingHand);
    if !help.is_empty() && !open {
        response.on_hover_text(help);
    }
    chosen(current, picked)
}

/// The width a list of Classic's has at least, so those of a panel stand in
/// one column.
const CLASSIC: f32 = 120.0;

/// Classic's list in `rect`: a button with the choice at its left, after its
/// `chip` if it has one, and an arrow at its right.
fn list_box(ui: &egui::Ui, rect: Rect, shown: &str, hovered: bool, chip: Option<Color32>) {
    let enabled = ui.is_enabled();
    let painter = ui.painter();
    theme::button_face(painter, rect, theme::Press { hovered: hovered && enabled, ..Default::default() });
    let mut left = rect.left() + 7.0;
    if let Some(chip) = chip {
        painter.rect_filled(Rect::from_min_size(egui::pos2(rect.left() + 6.0, rect.center().y - 5.5), Vec2::splat(11.0)), 0.0, chip);
        left += 16.0;
    }
    let ink = hex(if enabled { 0xDEDEDE } else { 0x666666 });
    let words = Rect::from_min_max(egui::pos2(left, rect.top()), egui::pos2(rect.right() - 15.0, rect.bottom()));
    let mut job = LayoutJob::single_section(shown.to_string(), TextFormat { font_id: FontId::proportional(11.0), color: ink, ..Default::default() });
    job.wrap = TextWrapping { max_width: words.width().max(1.0), max_rows: 1, break_anywhere: true, ..Default::default() };
    let galley = painter.layout_job(job);
    painter.galley(egui::pos2(left, rect.center().y - galley.size().y / 2.0), galley, ink);
    theme::list_arrow(painter, egui::pos2(rect.right() - 9.0, rect.center().y), ink);
}

/// How a boxed list is painted.
#[derive(Clone, Copy)]
pub struct ComboLook {
    pub fill: u32,
    pub edge: u32,
    pub hover_fill: u32,
    pub hover_edge: u32,
    pub ink: u32,
}

impl ComboLook {
    /// The panel pages' lists.
    pub const PANEL: ComboLook = ComboLook { fill: 0x181818, edge: 0x333333, hover_fill: 0x181818, hover_edge: 0x333333, ink: 0xE2E2E2 };
    /// The Character panel's.
    pub const CHARACTER: ComboLook = ComboLook { fill: 0x18191E, edge: 0x2B2E38, hover_fill: 0x22252F, hover_edge: 0x383D4C, ink: 0xDEDEDE };
}

/// A list in a box (QComboBox as the panels style it) filling `rect`: dark with
/// a hairline round it, the choice at its left and a small v at its right.
pub fn combo<S: AsRef<str>>(ui: &mut egui::Ui, rect: Rect, salt: impl Hash + std::fmt::Debug, current: &mut usize, items: &[S]) -> Edit {
    combo_look(ui, rect, salt, current, items, &[], ComboLook::PANEL, "")
}

/// [`combo`] painted as `look` says, with a square of `chips`' colour before
/// each item that has one, and `help` on the pointer.
pub fn combo_look<S: AsRef<str>>(ui: &mut egui::Ui, rect: Rect, salt: impl Hash + std::fmt::Debug, current: &mut usize, items: &[S], chips: &[Color32], look: ComboLook, help: &str) -> Edit {
    let id = ui.scope_id().with(("params combo", salt));
    let response = ui.interact(rect, id, Sense::click());
    let enabled = ui.is_enabled();
    let lit = enabled && response.hovered();
    if theme::classic() {
        list_box(ui, rect, items.get(*current).map_or("", |s| s.as_ref()), lit, chips.get(*current).copied());
        let picked = list(&response, id.with("list"), *current, items, &[], chips, rect.width() + 4.0);
        let response = response.on_hover_cursor(CursorIcon::PointingHand);
        if !help.is_empty() {
            response.on_hover_text(help);
        }
        return chosen(current, picked);
    }
    let painter = ui.painter();
    painter.rect(rect, 3.0, hex(if lit { look.hover_fill } else { look.fill }), Stroke::new(1.0, hex(if lit { look.hover_edge } else { look.edge })), StrokeKind::Inside);
    let ink = hex(if enabled { look.ink } else { 0x757575 });
    let shown = items.get(*current).map_or("", |s| s.as_ref());
    let mut left = rect.left() + 7.0;
    if let Some(&chip) = chips.get(*current) {
        painter.rect_filled(Rect::from_min_size(egui::pos2(rect.left() + 5.0, rect.center().y - 7.0), Vec2::splat(14.0)), 1.0, chip);
        left = rect.left() + 23.0;
    }
    let words = Rect::from_min_max(rect.min, egui::pos2(rect.right() - 15.0, rect.bottom()));
    painter.with_clip_rect(words.intersect(painter.clip_rect())).text(egui::pos2(left, rect.center().y), Align2::LEFT_CENTER, shown, FontId::proportional(11.0), ink);
    let c = egui::pos2(rect.right() - 9.0, rect.center().y + 0.5);
    painter.add(Shape::line(vec![c + Vec2::new(-3.0, -1.5), c + Vec2::new(0.0, 1.5), c + Vec2::new(3.0, -1.5)], Stroke::new(1.0, hex(0xB4BAC6))));
    let picked = list(&response, id.with("list"), *current, items, &[], chips, rect.width() + 4.0);
    let response = response.on_hover_cursor(CursorIcon::PointingHand);
    if !help.is_empty() {
        response.on_hover_text(help);
    }
    chosen(current, picked)
}

fn chosen(current: &mut usize, picked: Option<usize>) -> Edit {
    match picked {
        Some(k) if k != *current => {
            *current = k;
            Edit::AT_ONCE
        }
        _ => Edit::default(),
    }
}

/// The dark popup of the choices, under `response` and `width` wide; the one
/// clicked in it.
fn list<S: AsRef<str>>(response: &Response, popup: Id, current: usize, items: &[S], tips: &[&str], chips: &[Color32], width: f32) -> Option<usize> {
    let opening = response.clicked() && !egui::Popup::is_id_open(&response.ctx, popup);
    let mut picked = None;
    egui::Popup::from_toggle_button_response(response)
        .id(popup)
        .width(width - 4.0)
        .gap(0.0)
        .close_behavior(egui::PopupCloseBehavior::CloseOnClick)
        .frame(Frame::new().fill(hex(0x1E1E22)).stroke(Stroke::new(1.0, theme::two(0x3A3A44, 0x1A1A1A))).corner_radius(theme::pick(0.0, 4.0)).inner_margin(Margin::symmetric(1, 3)))
        .show(|ui| {
            ui.spacing_mut().item_spacing = Vec2::ZERO;
            ui.set_width(width - 4.0);
            egui::ScrollArea::vertical().max_height(ROW() * MOST).show(ui, |ui| {
                let top = ui.cursor().top();
                let over = ui
                    .input(|i| i.pointer.hover_pos())
                    .filter(|p| ui.clip_rect().contains(*p))
                    .map(|p| ((p.y - top) / ROW()).floor())
                    .filter(|&k| k >= 0.0 && (k as usize) < items.len())
                    .map(|k| k as usize);
                for (k, item) in items.iter().enumerate() {
                    let (row, r) = ui.allocate_exact_size(Vec2::new(ui.available_width(), ROW()), Sense::click());
                    // The highlight follows the pointer, else marks the choice.
                    let lit = over.map_or(k == current, |o| o == k);
                    if lit && theme::classic() {
                        ui.painter().rect_filled(row, 0.0, ui.visuals().selection.bg_fill);
                    } else if lit {
                        ui.painter().rect_filled(row.shrink2(Vec2::new(2.0, 1.0)), 3.0, hex(0x2D8CFF));
                    }
                    let (ink, font) = if lit && theme::classic() {
                        (ui.visuals().selection.stroke.color, FontId::proportional(11.0))
                    } else if lit { (Color32::WHITE, theme::bold(11.0)) } else { (hex(0xD8D8E2), FontId::proportional(11.0)) };
                    let mut left = row.left() + 12.0;
                    if let Some(&chip) = chips.get(k) {
                        ui.painter().rect_filled(Rect::from_min_size(egui::pos2(row.left() + 8.0, row.center().y - 7.0), Vec2::splat(14.0)), 1.0, chip);
                        left = row.left() + 28.0;
                    }
                    ui.painter().text(egui::pos2(left, row.center().y), Align2::LEFT_CENTER, item.as_ref(), font, ink);
                    if opening && k == current {
                        r.scroll_to_me(Some(egui::Align::Center));
                    }
                    let mut r = r.on_hover_cursor(CursorIcon::PointingHand);
                    if let Some(tip) = tips.get(k).filter(|t| !t.is_empty()) {
                        r = r.on_hover_text(*tip);
                    }
                    if r.clicked() {
                        picked = Some(k);
                    }
                }
            });
        });
    picked
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::params::testing::{button, moved, Bench};

    #[test]
    fn a_choice_is_picked_from_the_popup() {
        let items = ["Add", "Subtract", "Intersect"];
        let mut bench = Bench::new();
        let mut current = 0;
        let mut at = egui::Rect::NOTHING;
        let mut edits = Vec::new();
        let mut frame = |events: Vec<egui::Event>, current: &mut usize, at: &mut egui::Rect, edits: &mut Vec<Edit>| {
            bench.frame(events, |ui| {
                let before = ui.cursor().min;
                let e = choice(ui, "mode", current, &items);
                *at = egui::Rect::from_min_size(before, Vec2::new(40.0, 18.0));
                if e != Edit::default() {
                    edits.push(e);
                }
            });
        };
        frame(vec![], &mut current, &mut at, &mut edits);
        let p = at.center();
        frame(vec![moved(p.x, p.y)], &mut current, &mut at, &mut edits);
        frame(vec![button(p.x, p.y, true)], &mut current, &mut at, &mut edits);
        frame(vec![button(p.x, p.y, false)], &mut current, &mut at, &mut edits);
        frame(vec![], &mut current, &mut at, &mut edits);
        frame(vec![], &mut current, &mut at, &mut edits);
        // The third row of the popup under the list.
        let q = egui::pos2(at.left() + 20.0, at.bottom() + 3.0 + ROW() * 2.5);
        frame(vec![moved(q.x, q.y)], &mut current, &mut at, &mut edits);
        frame(vec![button(q.x, q.y, true)], &mut current, &mut at, &mut edits);
        frame(vec![button(q.x, q.y, false)], &mut current, &mut at, &mut edits);
        assert_eq!(current, 2);
        assert_eq!(edits, vec![Edit::AT_ONCE]);
    }
}
