//! The arrangement of the Timeline's Transform rows, which every position,
//! scale, anchor and angle keeps, as After Effects has it: the values one after
//! another, "960.0,540.0", each as wide as its own number and a comma straight
//! after it; the unit once, at their end, "100.0,100.0%"; what holds Scale's
//! together before them. Angles ("0x+90.0°") stand apart instead. The Timeline
//! draws its rows with [`comma`] and [`link`]; the panels write theirs with
//! [`values`].

use std::hash::Hash;

use eframe::egui::{self, Align2, Color32, FontId, Painter, Pos2, Rect, Sense, Shape, Stroke, StrokeKind, Vec2};

use super::{number, Edit, Num};
use crate::theme::{self, hex};
use crate::touch::small;

/// The room of the comma between two values: on a phone more, for a finger to tell them apart.
#[allow(non_snake_case)]
pub fn COMMA() -> f32 {
    small::pick(8.0, 4.0)
}
/// The room of the link before the values it holds together.
#[allow(non_snake_case)]
pub fn LINK() -> f32 {
    small::pick(20.0, 15.0)
}
/// The room between two angles.
pub const APART: f32 = 10.0;
/// A value being typed into has at least this.
const TYPED: f32 = 64.0;

/// The comma straight after a value that ends at `x`, level with it at `mid` and as large
/// ([`Num::size`]).
pub fn comma(painter: &Painter, x: f32, mid: f32, size: f32, enabled: bool) {
    painter.text(Pos2::new(x, mid), Align2::LEFT_CENTER, between(number::decimal_mark()), FontId::proportional(11.0 * size), number::unit_ink(enabled));
}

/// What stands between two values: a comma, but for where that is the decimal sign.
fn between(decimal: char) -> &'static str {
    if decimal == ',' {
        ";"
    } else {
        ","
    }
}

/// Where the link's middle is, of values from `x` on.
pub fn link_at(x: f32) -> f32 {
    x + small::pick(8.0, 5.5)
}

/// What holds Scale's values together, about `c`: After Effects' square, a chain in it for as
/// long as they keep their ratio.
pub fn link(painter: &Painter, c: Pos2, held: bool, enabled: bool) {
    let square = Rect::from_center_size(c, Vec2::splat(11.0));
    if theme::classic() {
        // As dark as the squares of a layer's switches.
        painter.rect(square, 1.0, Color32::from_black_alpha(105), Stroke::new(1.0, Color32::from_black_alpha(70)), StrokeKind::Inside);
    } else {
        painter.rect(square, 1.0, hex(0x26262B), Stroke::new(1.0, hex(0x3E3E46)), StrokeKind::Inside);
    }
    if !held {
        return;
    }
    // Two links of it, one through the other, along the square's diagonal.
    let pen = Stroke::new(1.1, if enabled { hex(0xD8D8D8) } else { number::unit_ink(false) });
    let (along, across) = (Vec2::new(1.0, -1.0) / 2f32.sqrt(), Vec2::new(1.0, 1.0) / 2f32.sqrt());
    for middle in [-1.75, 1.75] {
        let ring = (0..16).map(|k| {
            let a = k as f32 / 16.0 * std::f32::consts::TAU;
            c + along * (middle + 1.0 * a.cos().signum() + 1.5 * a.cos()) + across * (1.5 * a.sin())
        });
        painter.add(Shape::closed_line(ring.collect(), pen));
    }
}

/// What [`values`] did.
#[derive(Clone, Copy, Default)]
pub struct Done {
    pub edit: Edit,
    /// Which value the edit changed.
    pub which: usize,
    /// The link was clicked.
    pub lock: bool,
}

/// How each of `count` values is written: as `specs` says, the last of them for those past it,
/// a unit that the next one has too left to that.
fn specs_of<'a>(specs: &[Num<'a>], count: usize) -> Vec<Num<'a>> {
    let of = |k: usize| specs[k.min(specs.len() - 1)];
    (0..count).map(|k| if k + 1 < count && of(k + 1).suffix == of(k).suffix { of(k).suffix("") } else { of(k) }).collect()
}

/// Whether the values before and at `k` are both angles: no comma between them.
fn apart(specs: &[Num], k: usize) -> bool {
    k > 0 && specs[k - 1].angle && specs[k].angle
}

/// The room between the values before and at `k`.
fn gap(specs: &[Num], k: usize) -> f32 {
    if k == 0 {
        0.0
    } else if apart(specs, k) {
        APART
    } else {
        COMMA()
    }
}

/// The room of value `k`: its text, and at their end (and for a finger) a little more.
fn cell(ui: &egui::Ui, value: f64, specs: &[Num], k: usize) -> f32 {
    let text = number::text_width(ui, value, &specs[k]);
    if k + 1 == specs.len() || small::now() {
        (text + 4.0).max(20.0)
    } else {
        text
    }
}

/// The room [`values`] takes for these, for a line that keeps room for them.
pub fn width(ui: &egui::Ui, values: &[f64], specs: &[Num], lock: bool) -> f32 {
    let specs = specs_of(specs, values.len());
    let cells: f32 = values.iter().enumerate().map(|(k, &v)| cell(ui, v, &specs, k)).sum();
    cells + (0..values.len()).map(|k| gap(&specs, k)).sum::<f32>() + if lock { LINK() } else { 0.0 }
}

/// `values` from the cursor on, each written as its spec says ([`specs_of`]),
/// `lock` -- shut or not, and its tip -- before them. `keep` is room wanted
/// after them; too wide for the rest, each value gives up its share (and on a
/// phone is written so much smaller, for all of it to be seen).
pub fn values(ui: &mut egui::Ui, salt: impl Hash + std::fmt::Debug, values: &mut [f64], specs: &[Num], lock: Option<(bool, &str)>, keep: f32) -> Done {
    let id = ui.scope_id().with(("transform values", salt));
    let lead = if lock.is_some() { LINK() } else { 0.0 };
    let mut specs = specs_of(specs, values.len());
    let mut widths: Vec<f32> = values
        .iter()
        .enumerate()
        .map(|(k, &v)| {
            let width = cell(ui, v, &specs, k);
            // An angle typed into has its part's field besides the rest.
            if number::typing(ui, id.with(k)) { width.max(if specs[k].angle { width + 32.0 } else { TYPED }) } else { width }
        })
        .collect();
    let between = lead + (0..values.len()).map(|k| gap(&specs, k)).sum::<f32>();
    let room = ui.available_width() - between - keep;
    let wanted: f32 = widths.iter().sum();
    let mut size = 1.0;
    if wanted > room {
        let share = (room / wanted.max(1.0)).max(0.0);
        widths.iter_mut().for_each(|w| *w = (*w * share).max(16.0));
        if small::now() {
            size = share.max(0.6);
            specs.iter_mut().for_each(|spec| *spec = spec.size(size));
        }
    }

    let (rect, _) = ui.allocate_exact_size(Vec2::new(between + widths.iter().sum::<f32>(), small::pick(28.0, 18.0)), Sense::hover());
    let enabled = ui.is_enabled();
    let mid = rect.center().y;
    let mut done = Done::default();
    let mut x = rect.left();
    if let Some((shut, tip)) = lock {
        let c = Pos2::new(link_at(x), mid);
        link(ui.painter(), c, shut, enabled);
        let hit = ui.interact(Rect::from_center_size(c, Vec2::new(15.0, small::pick(28.0, 15.0))), id.with("lock"), if enabled { Sense::click() } else { Sense::hover() });
        done.lock = hit.on_hover_text(tip).clicked();
        x += LINK();
    }
    for (k, (value, width)) in values.iter_mut().zip(widths).enumerate() {
        x += gap(&specs, k);
        let one = Rect::from_min_size(Pos2::new(x, rect.top()), Vec2::new(width, rect.height()));
        let edit = number::number_at(ui, one, id.with(k), value, &specs[k]);
        if edit.changed {
            done.which = k;
        }
        done.edit.merge(edit);
        if k + 1 < specs.len() && !apart(&specs, k + 1) {
            // After the number itself, or the field it is typed in.
            let end = if number::typing(ui, id.with(k)) { width } else { number::text_width(ui, *value, &specs[k]).min(width) };
            comma(ui.painter(), x + end, mid, size, enabled);
        }
        x += width;
    }
    done
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::params::testing::{button, moved, Bench};
    use eframe::egui::Event;

    /// The values sit one after another, each as wide as its number, the link
    /// before them; a drag on the second changes that one alone, and a click
    /// on the link says so.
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
        // The link.
        let lock = Pos2::new(link_at(at.get().left()), at.get().center().y);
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
            let screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(100.0, 40.0));
            let input = egui::RawInput { screen_rect: Some(screen), ..Default::default() };
            let mut out = egui::Context::default().run_ui(input, |ui| {
                values(ui, "p", &mut [1920.0, 1080.0, -1500.0], &specs, None, 0.0);
            });
            out.textures_delta.clear();
            let words: Vec<_> = out.shapes.iter().filter_map(|c| if let Shape::Text(t) = &c.shape { Some((t.visual_bounding_rect(), c.clip_rect)) } else { None }).collect();
            assert_eq!(words.len(), 5, "three values and two commas");
            words.iter().all(|(word, clip)| word.right() <= clip.right() + 0.5 && word.right() <= screen.right())
        };
        assert_eq!([whole(true), whole(false)], [true, false]);
    }

    /// As After Effects writes them: a comma straight after each number but the last, their
    /// unit once, straight after that -- and where the comma is the decimal sign, another.
    #[test]
    fn values_are_written_close_with_their_unit_once() {
        let percent = Num::new(-10000.0, 10000.0).shown(1).suffix(" %");
        let mut words = Vec::new();
        let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(400.0, 40.0))), ..Default::default() };
        let mut out = egui::Context::default().run_ui(input, |ui| {
            values(ui, "p", &mut [100.0, 50.5, 246.0], &[percent], None, 0.0);
        });
        out.textures_delta.clear();
        for shape in &out.shapes {
            if let Shape::Text(t) = &shape.shape {
                words.push((t.galley.text().to_string(), t.pos.x, t.pos.x + t.galley.size().x));
            }
        }
        words.sort_by(|a, b| a.1.total_cmp(&b.1));
        let mark = number::decimal_mark();
        let said: String = words.iter().map(|(word, ..)| word.as_str()).collect();
        assert_eq!(said, format!("100{mark}0{c}50{mark}5{c}246{mark}0%", c = between(mark)));
        assert!(words.windows(2).all(|two| (-0.1..2.0).contains(&(two[1].1 - two[0].2))), "close by each other: {words:?}");
        assert_eq!([between('.'), between(',')], [",", ";"]);
    }
}
