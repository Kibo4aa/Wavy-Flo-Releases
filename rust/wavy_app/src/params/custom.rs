//! A parameter of your own, drawn and handled by the caller -- After Effects'
//! custom UI (Drawbot): a rectangle, a painter clipped to it and where the
//! pointer is. What the closure changes is one undo step per press, told by
//! an [`Edit`] as every other control tells it.
//!
//! ```ignore
//! let mut at = [0.5_f32, 0.5];
//! let edit = params::custom(ui, "pad", Vec2::splat(80.0), &mut at, |canvas, at| {
//!     if canvas.held {
//!         if let Some(u) = canvas.unit() {
//!             *at = u;
//!         }
//!     }
//!     canvas.painter.circle_filled(canvas.from_unit(*at), 3.0, Color32::WHITE);
//! });
//! params::apply(s, edit, |s| ...);
//! ```

use std::hash::Hash;

use eframe::egui::{self, Id, Modifiers, Painter, Pos2, Rect, Sense, Vec2};

use super::Edit;

/// What a custom parameter is drawn on and what the pointer does there.
pub struct Canvas {
    pub rect: Rect,
    pub painter: Painter,
    /// Where the pointer is while it is over the canvas or holds it.
    pub pointer: Option<Pos2>,
    /// The press that began holding it, this frame.
    pub pressed: bool,
    /// Held down (dragging).
    pub held: bool,
    /// Let go, this frame.
    pub released: bool,
    pub hovered: bool,
    pub enabled: bool,
    pub modifiers: Modifiers,
}

impl Canvas {
    /// The pointer as fractions of the canvas, each held within 0..1.
    pub fn unit(&self) -> Option<[f32; 2]> {
        let p = self.pointer?;
        let part = |v: f32, from: f32, size: f32| if size > 0.0 { ((v - from) / size).clamp(0.0, 1.0) } else { 0.0 };
        Some([part(p.x, self.rect.left(), self.rect.width()), part(p.y, self.rect.top(), self.rect.height())])
    }

    /// Where the fractions `u` of the canvas are on the screen.
    pub fn from_unit(&self, u: [f32; 2]) -> Pos2 {
        self.rect.min + Vec2::new(u[0] * self.rect.width(), u[1] * self.rect.height())
    }
}

/// A press being held: whether its undo step is taken.
#[derive(Clone, Copy)]
struct Held {
    began: bool,
}

/// A canvas `size` big in the layout.
pub fn custom<T: Clone + PartialEq>(ui: &mut egui::Ui, salt: impl Hash + std::fmt::Debug, size: Vec2, value: &mut T, run: impl FnOnce(&Canvas, &mut T)) -> Edit {
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    let id = ui.scope_id().with(("params custom", salt));
    custom_at(ui, rect, id, value, run)
}

/// A canvas filling `rect`.
pub fn custom_at<T: Clone + PartialEq>(ui: &mut egui::Ui, rect: Rect, id: Id, value: &mut T, run: impl FnOnce(&Canvas, &mut T)) -> Edit {
    let response = ui.interact(rect, id, Sense::click_and_drag());
    let enabled = ui.is_enabled();
    let was = ui.data(|d| d.get_temp::<Held>(id));
    let down = enabled && response.is_pointer_button_down_on() && ui.input(|i| i.pointer.primary_down());
    // Pressed and let go within one frame.
    let quick = enabled && !down && was.is_none() && response.clicked();
    let pointer = if down || quick || response.hovered() { ui.input(|i| i.pointer.latest_pos()).or_else(|| response.interact_pointer_pos()) } else { None };
    let canvas = Canvas {
        rect,
        painter: ui.painter_at(rect),
        pointer,
        pressed: (down && was.is_none()) || quick,
        held: down || quick,
        released: was.is_some() && !down,
        hovered: enabled && response.hovered(),
        enabled,
        modifiers: ui.input(|i| i.modifiers),
    };
    let before = value.clone();
    run(&canvas, value);
    if !enabled {
        *value = before;
        return Edit::default();
    }
    let changed = *value != before;
    let began = was.is_some_and(|h| h.began);
    let mut edit = Edit { began: changed && !began, changed, ended: false };
    if down {
        ui.data_mut(|d| d.insert_temp(id, Held { began: began || changed }));
    } else {
        if was.is_some() {
            ui.data_mut(|d| d.remove::<Held>(id));
        }
        // The step begun by the press, or this frame's own, is over.
        edit.ended = began || changed;
    }
    edit
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::params::testing::{button, moved, Bench};

    /// A pad dragged across: one step, from the first change to the release.
    #[test]
    fn a_drag_is_one_step() {
        let mut bench = Bench::new();
        let mut at = [0.0_f32, 0.0];
        let mut edits = Vec::new();
        let mut frame = |events: Vec<egui::Event>, at: &mut [f32; 2], edits: &mut Vec<Edit>| {
            bench.frame(events, |ui| {
                let rect = Rect::from_min_size(Pos2::new(100.0, 100.0), Vec2::splat(100.0));
                let e = custom_at(ui, rect, Id::unique("pad"), at, |canvas, at| {
                    if canvas.held {
                        if let Some(u) = canvas.unit() {
                            *at = u;
                        }
                    }
                });
                if e != Edit::default() {
                    edits.push(e);
                }
            });
        };
        frame(vec![], &mut at, &mut edits);
        frame(vec![moved(150.0, 125.0)], &mut at, &mut edits);
        assert_eq!(at, [0.0, 0.0], "hovering changes nothing");
        frame(vec![button(150.0, 125.0, true)], &mut at, &mut edits);
        assert_eq!(at, [0.5, 0.25]);
        frame(vec![moved(175.0, 150.0)], &mut at, &mut edits);
        // Past the edge: held within the canvas.
        frame(vec![moved(400.0, 160.0)], &mut at, &mut edits);
        assert_eq!(at, [1.0, 0.6]);
        frame(vec![button(400.0, 160.0, false)], &mut at, &mut edits);
        let began: Vec<bool> = edits.iter().map(|e| e.began).collect();
        assert_eq!(began.iter().filter(|&&b| b).count(), 1, "{edits:?}");
        assert!(edits.first().is_some_and(|e| e.began && e.changed && !e.ended), "{edits:?}");
        assert!(edits.last().is_some_and(|e| e.ended), "{edits:?}");
    }
}
