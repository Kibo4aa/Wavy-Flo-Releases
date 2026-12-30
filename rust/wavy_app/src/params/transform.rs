//! The arrangement of the Timeline's Transform rows, which every position,
//! scale, anchor and angle keeps: the values one after another with "x"
//! between them, "797,8 x 560,0", each as wide as its own number, and Scale's
//! lock before them. Angles ("0x+90,0°", an "x" of their own) stand apart
//! instead. The Timeline draws its rows with [`times`] and [`padlock`]; the
//! panels write theirs with [`values`].

use std::hash::Hash;

use eframe::egui::{self, Align2, FontId, Painter, Pos2, Rect, Sense, Shape, Stroke, StrokeKind, Vec2};

use super::{number, Edit, Num};
use crate::theme::hex;
use crate::touch::small;

/// The room of the "x" between two values.
pub const TIMES: f32 = 8.0;
/// The lock's room before the values it holds.
pub const LOCK: f32 = 20.0;
/// The room between two angles.
pub const APART: f32 = 10.0;
/// A value being typed into has at least this.
const TYPED: f32 = 64.0;
/// The ink of the "x" and of an open lock, and of both when switched off.
const QUIET: u32 = 0x85859D;
const OFF: u32 = 0x4A4A52;

/// The "x" between two values, about `at`, as large as they are ([`Num::size`]).
pub fn times(painter: &Painter, at: Pos2, size: f32, enabled: bool) {
    painter.text(at, Align2::CENTER_CENTER, "x", FontId::proportional(11.0 * size), hex(if enabled { QUIET } else { OFF }));
}

/// The padlock about `c`: shut and blue while Scale keeps its ratio.
pub fn padlock(painter: &Painter, c: Pos2, shut: bool, enabled: bool) {
    let ink = hex(if !enabled { OFF } else if shut { 0x2D8CFF } else { QUIET });
    painter.rect_stroke(Rect::from_min_size(c + Vec2::new(-3.5, -0.5), Vec2::new(7.0, 6.0)), 1.2, Stroke::new(1.3, ink), StrokeKind::Middle);
    let lift = if shut { 0.0 } else { 1.5 };
    let hoop = [(-2.5, -0.5), (-2.5, -3.0 - lift), (0.0, -5.0 - lift), (2.5, -3.0 - lift), (2.5, if shut { -0.5 } else { -3.0 })];
    painter.add(Shape::line(hoop.iter().map(|&(x, y)| c + Vec2::new(x, y)).collect(), Stroke::new(1.3, ink)));
}

/// What [`values`] did.
#[derive(Clone, Copy, Default)]
pub struct Done {
    pub edit: Edit,
    /// Which value the edit changed.
    pub which: usize,
    /// The lock was clicked.
    pub lock: bool,
}

/// How value `k` is written: as `specs[k]` says, the last of them for those
/// past it.
fn spec_of<'s, 'a>(specs: &'s [Num<'a>], k: usize) -> &'s Num<'a> {
    &specs[k.min(specs.len() - 1)]
}

/// Whether the values before and at `k` are both angles: no "x" between them.
fn apart(specs: &[Num], k: usize) -> bool {
    k > 0 && spec_of(specs, k - 1).angle && spec_of(specs, k).angle
}

/// The room between the values before and at `k`.
fn gap(specs: &[Num], k: usize) -> f32 {
    if k == 0 {
        0.0
    } else if apart(specs, k) {
        APART
    } else {
        TIMES
    }
}

/// A value's room: its text and a little more.
fn cell(ui: &egui::Ui, value: f64, spec: &Num) -> f32 {
    (number::text_width(ui, value, spec) + 4.0).max(20.0)
}

/// The room [`values`] takes for these, for a line that keeps room for them.
pub fn width(ui: &egui::Ui, values: &[f64], specs: &[Num], lock: bool) -> f32 {
    let cells: f32 = values.iter().enumerate().map(|(k, &v)| cell(ui, v, spec_of(specs, k))).sum();
    cells + (0..values.len()).map(|k| gap(specs, k)).sum::<f32>() + if lock { LOCK } else { 0.0 }
}

/// `values` from the cursor on, each written as its spec says ([`spec_of`]),
/// `lock` -- shut or not, and its tip -- before them. `keep` is room wanted
/// after them; too wide for the rest, each value gives up its share (and on a
/// phone is written so much smaller, for all of it to be seen).
pub fn values(ui: &mut egui::Ui, salt: impl Hash + std::fmt::Debug, values: &mut [f64], specs: &[Num], lock: Option<(bool, &str)>, keep: f32) -> Done {
    let id = ui.scope_id().with(("transform values", salt));
    let lead = if lock.is_some() { LOCK } else { 0.0 };
    let mut widths: Vec<f32> = values
        .iter()
        .enumerate()
        .map(|(k, &v)| {
            let spec = spec_of(specs, k);
            let width = cell(ui, v, spec);
            // An angle typed into has its part's field besides the rest.
            if number::typing(ui, id.with(k)) { width.max(if spec.angle { width + 32.0 } else { TYPED }) } else { width }
        })
        .collect();
    let between = lead + (0..values.len()).map(|k| gap(specs, k)).sum::<f32>();
    let room = ui.available_width() - between - keep;
    let wanted: f32 = widths.iter().sum();
    let mut own = Vec::new();
    let mut specs = specs;
    if wanted > room {
        let share = (room / wanted.max(1.0)).max(0.0);
        widths.iter_mut().for_each(|w| *w = (*w * share).max(16.0));
        if small::now() {
            own.extend(specs.iter().map(|spec| spec.size(share.max(0.6))));
            specs = &own;
        }
    }

    let (rect, _) = ui.allocate_exact_size(Vec2::new(between + widths.iter().sum::<f32>(), small::pick(28.0, 18.0)), Sense::hover());
    let enabled = ui.is_enabled();
    let mid = rect.center().y;
    let mut done = Done::default();
    let mut x = rect.left();
    if let Some((shut, tip)) = lock {
        // Where the Timeline has it beside its values' text.
        let c = Pos2::new(x + 7.0, mid);
        padlock(ui.painter(), c, shut, enabled);
        let hit = ui.interact(Rect::from_center_size(c, Vec2::new(15.0, small::pick(28.0, 15.0))), id.with("lock"), if enabled { Sense::click() } else { Sense::hover() });
        done.lock = hit.on_hover_text(tip).clicked();
        x += LOCK;
    }
    for (k, (value, width)) in values.iter_mut().zip(widths).enumerate() {
        if k > 0 && !apart(specs, k) {
            times(ui.painter(), Pos2::new(x + 3.0, mid), 1.0, enabled);
        }
        x += gap(specs, k);
        let one = Rect::from_min_size(Pos2::new(x, rect.top()), Vec2::new(width, rect.height()));
        let edit = number::number_at(ui, one, id.with(k), value, spec_of(specs, k));
        if edit.changed {
            done.which = k;
        }
        done.edit.merge(edit);
        x += width;
    }
    done
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::params::testing::{button, moved, Bench};
    use eframe::egui::Event;

    /// The values sit one after another, each as wide as its number, the lock
    /// before them; a drag on the second changes that one alone, and a click
    /// on the lock says so.
    #[test]
    fn values_follow_each_other_and_a_drag_takes_its_own() {
        let specs = [Num::new(-10000.0, 10000.0).shown(1)];
        let mut bench = Bench::new();
        let mut v = [100.0, 560.0];
        let at = std::cell::Cell::new(Rect::NOTHING);
        let (mut clicks, mut which) = (0, 9);
        let mut frame = |events: Vec<Event>, v: &mut [f64; 2]| {
            bench.frame(events, |ui| {
                let wide = width(ui, v, &specs, true);
                let from = ui.cursor().left_top();
                let done = values(ui, "p", v, &specs, Some((true, "lock")), 0.0);
                at.set(Rect::from_min_size(from, Vec2::new(wide, 18.0)));
                clicks += i32::from(done.lock);
                if done.edit.changed {
                    which = done.which;
                }
            });
        };
        frame(vec![], &mut v);
        // The lock.
        let lock = Pos2::new(at.get().left() + 7.0, at.get().center().y);
        frame(vec![moved(lock.x, lock.y)], &mut v);
        frame(vec![button(lock.x, lock.y, true)], &mut v);
        frame(vec![button(lock.x, lock.y, false)], &mut v);
        // The second value, at the end of them.
        let second = Pos2::new(at.get().right() - 6.0, at.get().center().y);
        frame(vec![moved(second.x, second.y)], &mut v);
        frame(vec![button(second.x, second.y, true)], &mut v);
        frame(vec![moved(second.x + 10.0, second.y)], &mut v);
        frame(vec![button(second.x + 10.0, second.y, false)], &mut v);
        assert_eq!((v, which, clicks), ([100.0, 570.0], 1, 1));
    }

    /// In a line too narrow for them the values are cut short on a computer; a phone, whose
    /// lines are all narrow, writes them so much smaller that all of each is seen.
    #[test]
    fn a_phone_writes_long_values_smaller() {
        let specs = [Num::new(-10000.0, 10000.0).shown(1)];
        let whole = |phone: bool| {
            let _phone = phone.then(small::Phone::new);
            let screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(120.0, 40.0));
            let input = egui::RawInput { screen_rect: Some(screen), ..Default::default() };
            let mut out = egui::Context::default().run_ui(input, |ui| {
                values(ui, "p", &mut [1920.0, 1080.0, -1500.0], &specs, None, 0.0);
            });
            out.textures_delta.clear();
            let words: Vec<_> = out.shapes.iter().filter_map(|c| if let Shape::Text(t) = &c.shape { Some((t.visual_bounding_rect(), c.clip_rect)) } else { None }).collect();
            assert_eq!(words.len(), 5, "three values and two x");
            words.iter().all(|(word, clip)| word.right() <= clip.right() + 0.5 && word.right() <= screen.right())
        };
        assert_eq!([whole(true), whole(false)], [true, false]);
    }
}
