//! A groove and a round handle, as the Qt program's QSliders look.

use std::hash::Hash;

use eframe::egui::{self, CursorIcon, Pos2, Rect, Sense, Vec2};

use super::Edit;
use crate::theme::{self, hex};
use crate::touch::small::{self, Way};

/// A slider's colours: its groove, the part filled from the start (if any) and
/// its handle, at rest and under the pointer.
#[derive(Clone, Copy)]
pub struct SliderLook {
    pub groove: u32,
    pub filled: Option<u32>,
    pub handle: u32,
    pub lit: u32,
}

impl SliderLook {
    /// The window's own style.
    pub const PLAIN: SliderLook = SliderLook { groove: 0x282828, filled: None, handle: 0x2D8CFF, lit: 0x59A5FF };
    /// A level, such as the volume's: filled up to the handle.
    pub const LEVEL: SliderLook = SliderLook { groove: 0x333333, filled: Some(0x3E6AE1), handle: 0xD4D4D4, lit: 0xFFFFFF };
}

/// A drag of the handle: where on it the pointer is, and whether it changed.
#[derive(Clone, Copy)]
struct Grab {
    off: f32,
    began: bool,
    /// What it was, and whether it was touched by a finger that has not gone anywhere.
    old: f64,
    touched: bool,
}

/// A value on a groove from `range.0` to `range.1` in steps of `step`; a click
/// on the groove moves a page (ten steps) towards it.
pub fn slider(ui: &mut egui::Ui, salt: impl Hash + std::fmt::Debug, value: &mut f64, range: (f64, f64), step: f64, look: SliderLook) -> Edit {
    let mut edit = Edit::default();
    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width().max(24.0), small::pick(28.0, 16.0)), Sense::hover());
    let id = ui.scope_id().with(("params slider", salt));
    let enabled = ui.is_enabled();
    let response = ui.interact(rect, id, Sense::click_and_drag());
    let (low, high) = range;
    let span = (high - low).max(f64::EPSILON);
    let (start, end) = (rect.left() + 6.0, rect.right() - 6.0);
    let along = |v: f64| start + ((v - low) / span).clamp(0.0, 1.0) as f32 * (end - start);
    let at = |x: f32| low + f64::from(((x - start) / (end - start).max(1.0)).clamp(0.0, 1.0)) * span;
    let snap = |v: f64| if step > 0.0 { (low + ((v - low) / step).round() * step).clamp(low, high) } else { v.clamp(low, high) };

    let grab = ui.data(|d| d.get_temp::<Grab>(id));
    let held = enabled && response.is_pointer_button_down_on() && ui.input(|i| i.pointer.primary_down());
    let went = small::way(ui, id, held);
    let page = if step > 0.0 { step * 10.0 } else { span / 10.0 };
    if held {
        let pointer = ui.input(|i| i.pointer.latest_pos()).unwrap_or(Pos2::new(along(*value), rect.center().y));
        let (mut g, next) = match (went, grab) {
            // A finger takes the handle along from wherever on the groove it goes across.
            (Some((way, from)), g) => {
                let g = Grab { touched: way == Way::Still, ..g.unwrap_or(Grab { off: 0.0, began: false, old: *value, touched: true }) };
                (g, if way == Way::Across { snap(at(along(g.old) + pointer.x - from.x)) } else { *value })
            }
            (None, Some(g)) => (g, snap(at(pointer.x - g.off))),
            (None, None) => {
                let handle = along(*value);
                let g = Grab { off: 0.0, began: false, old: *value, touched: false };
                if (pointer.x - handle).abs() <= 6.0 {
                    (Grab { off: pointer.x - handle, ..g }, *value)
                } else {
                    (g, snap(*value + if pointer.x > handle { page } else { -page }))
                }
            }
        };
        if next != *value {
            edit.began |= !g.began;
            g.began = true;
            *value = next;
            edit.changed = true;
        }
        ui.data_mut(|d| d.insert_temp(id, g));
    } else if let Some(g) = grab {
        ui.data_mut(|d| d.remove::<Grab>(id));
        edit.ended |= g.began;
        // (A finger's touch is known for one once it is gone.)
        let to = ui.input(|i| i.pointer.latest_pos()).filter(|_| g.touched).map(|p| snap(*value + if p.x > along(*value) { page } else { -page }));
        if let Some(to) = to.filter(|to| to != value) {
            *value = to;
            edit = Edit { began: true, changed: true, ended: true };
        }
    }

    let painter = ui.painter();
    let groove = Rect::from_min_max(Pos2::new(rect.left(), rect.center().y - 2.0), Pos2::new(rect.right(), rect.center().y + 2.0));
    painter.rect_filled(groove, 2.0, theme::two(look.groove, 0x242424));
    let x = along(*value);
    if let Some(filled) = look.filled {
        painter.rect_filled(Rect::from_min_max(groove.min, Pos2::new(x, groove.max.y)), 2.0, hex(filled));
    }
    let lit = enabled && (response.hovered() || held);
    let ink = hex(if !enabled { 0x555555 } else if lit { look.lit } else { look.handle });
    painter.circle_filled(Pos2::new(x, rect.center().y), 6.0, ink);
    response.on_hover_cursor(CursorIcon::PointingHand);
    edit
}
