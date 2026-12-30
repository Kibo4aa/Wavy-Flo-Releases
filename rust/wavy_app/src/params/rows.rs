//! The lines of a panel's settings, as effect_ui.h's FxRows lays them out:
//! a small capital heading with its chevron, then 20 px lines -- the
//! keyframe icon, the name, the value in a column of its own -- with a hairline
//! under each and, but on Classic, the group's guide down the left.

use eframe::egui::text::{LayoutJob, TextFormat, TextWrapping};
use eframe::egui::{self, FontId, Rect, Sense, Stroke, Vec2};

use crate::theme;
use crate::touch::small::{self, Held as _};

/// How high a line is, on a phone and anywhere else.
#[allow(non_snake_case)]
fn LINE() -> f32 {
    small::pick(30.0, 20.0)
}
const START: f32 = 10.0;
const INDENT: f32 = 14.0;
const KEY: f32 = 16.0;
const NAMES: f32 = 140.0;
/// The room kept for the widest value while names narrow.
const VALUE: f32 = 64.0;
/// The chevron's centre, from the heading's left.
const CHEVRON: f32 = 5.0;

fn rule(ui: &egui::Ui, rect: Rect, depth: usize) {
    let painter = ui.painter();
    painter.line_segment([rect.left_bottom() - Vec2::new(0.0, 0.5), rect.right_bottom() - Vec2::new(0.0, 0.5)], Stroke::new(1.0, theme::hex(0x141416)));
    for level in 0..depth {
        guide(painter, rect.left() + START + level as f32 * INDENT + CHEVRON + 0.5, rect.top(), rect.bottom());
    }
}

/// A group's line down its left; Classic has none, here as in the Timeline.
fn guide(painter: &egui::Painter, x: f32, top: f32, bottom: f32) {
    if !theme::classic() {
        painter.line_segment([egui::pos2(x, top), egui::pos2(x, bottom)], Stroke::new(1.0, theme::hex(0x282828)));
    }
}

/// `text` on one line at most `width` wide, ending in "..." when it is cut.
fn elided(ui: &egui::Ui, text: &str, font: FontId, colour: egui::Color32, spacing: f32, width: f32) -> std::sync::Arc<egui::Galley> {
    let mut job = LayoutJob::default();
    job.append(text, 0.0, TextFormat { font_id: font, color: colour, extra_letter_spacing: spacing, ..Default::default() });
    job.wrap = TextWrapping { max_width: width.max(1.0), max_rows: 1, break_anywhere: true, ..Default::default() };
    ui.painter().layout_job(job)
}

/// A fold's name: small spaced capitals, on Classic plain words.
fn fold_words(ui: &egui::Ui, title: &str, ink: egui::Color32, width: f32) -> std::sync::Arc<egui::Galley> {
    let (font, spacing) = theme::pick((FontId::proportional(11.0), 0.0), (theme::semibold(10.0), 0.8));
    elided(ui, &theme::heading(title), font, ink, spacing, width)
}

/// A group's heading, which folds it: true when clicked.
pub fn heading(ui: &mut egui::Ui, title: &str, open: bool, help: &str) -> bool {
    heading_at(ui, 0, title, open, help)
}

/// [`heading`] of a group within `depth` others.
pub fn heading_at(ui: &mut egui::Ui, depth: usize, title: &str, open: bool, help: &str) -> bool {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), LINE()), Sense::hover());
    rule(ui, rect, depth);
    let left = rect.left() + START + depth as f32 * INDENT;
    let fold = Rect::from_min_max(egui::pos2(left, rect.top()), egui::pos2(rect.right() - 8.0, rect.bottom() - 1.0));
    let r = ui.interact(fold, ui.scope_id().with(("fx heading", title, rect.top() as i32)), Sense::click());
    let ink = theme::hex(if !ui.is_enabled() {
        0x757575
    } else if r.hovered() {
        0xE6E9F0
    } else {
        0x8C93A7
    });
    let c = egui::pos2(left + CHEVRON, rect.center().y + 0.5);
    super::buttons::triangle(ui.painter(), c, open, ink);
    let text = fold_words(ui, title, ink, fold.width() - 14.0);
    ui.painter().galley(egui::pos2(left + 14.0, rect.center().y - text.size().y / 2.0), text, ink);
    r.on_hover_text(help).clicked()
}

/// A page's margin, and the name column of its form from there
/// (main.cpp's fxAdoptPanel): the value 8 px after the column, so at 160.
const PAGE: f32 = 12.0;
const FORM_NAMES: f32 = 140.0;

/// A line of a Properties page's form, `height` tall (18; 22 with a button, 24
/// with a list) and 3 px of space after it: the name, a rule under the line,
/// and where its value goes, the line's height. In a `group` (under a fold) the
/// line sits 10 px in; [`form_guide`] draws the group's guide over its lines.
pub fn form_line(ui: &mut egui::Ui, group: bool, name: &str, tip: &str, height: f32, ruled: bool) -> Rect {
    let height = small::pick(height.max(LINE() - 3.0), height);
    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), height + 3.0), Sense::hover());
    let indent = if group { 10.0 } else { 0.0 };
    let x = rect.left() + PAGE + indent;
    let right = rect.right() - PAGE;
    let preferred = FORM_NAMES - indent;
    let width = (right - x - 8.0 - VALUE.max(shared_reserve(ui))).clamp(44.0, preferred);
    let text = elided(ui, name, FontId::proportional(11.0), theme::hex(0xD0D0D0), 0.0, width - 3.0);
    let cut = text.elided;
    let at = egui::pos2(x, rect.top() + (height / 2.0).floor() + 1.0 - text.size().y / 2.0);
    let over = Rect::from_min_size(at, text.size());
    ui.painter().galley(at, text, theme::hex(0xD0D0D0));
    let tip = if !tip.is_empty() { tip } else if cut { name } else { "" };
    if !tip.is_empty() {
        ui.interact(over, ui.scope_id().with(("form name", name, rect.top() as i32)), Sense::hover()).on_hover_text(tip);
    }
    // The hairline: across the page, or across a group's own width.
    let (from, to) = if group { (rect.left() + PAGE, right) } else { (rect.left(), rect.right()) };
    let y = rect.top() + height + 2.5;
    if ruled {
        ui.painter().line_segment([egui::pos2(from, y), egui::pos2(to, y)], Stroke::new(1.0, theme::hex(0x141416)));
    }
    let value = x + width + 8.0;
    Rect::from_min_max(egui::pos2(value, rect.top()), egui::pos2(right.max(value), rect.top() + height))
}

/// A group's fold on a page (FxFold): 20 px, the chevron under the page's
/// margin; true when clicked.
pub fn form_fold(ui: &mut egui::Ui, title: &str, open: bool) -> bool {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), LINE()), Sense::hover());
    let at = Rect::from_min_max(egui::pos2(rect.left() + PAGE, rect.top()), egui::pos2(rect.right() - PAGE, rect.bottom()));
    fold_at(ui, at, title, open).clicked()
}

/// [`form_fold`] filling `at` (FxFold), its chevron 5 px from the left.
pub fn fold_at(ui: &mut egui::Ui, at: Rect, title: &str, open: bool) -> egui::Response {
    let left = at.left();
    let r = ui.interact(at, ui.scope_id().with(("form fold", title, at.top() as i32)), Sense::click());
    let ink = theme::hex(if !ui.is_enabled() {
        0x757575
    } else if r.hovered() {
        0xE6E9F0
    } else {
        0x8C93A7
    });
    super::buttons::triangle(ui.painter(), egui::pos2(left + CHEVRON, at.center().y + 0.5), open, ink);
    let text = fold_words(ui, title, ink, at.width() - 18.0);
    ui.painter().galley(egui::pos2(left + 14.0, at.center().y - text.size().y / 2.0), text, ink);
    r.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// The guide down a page's group, under its fold's chevron, from `top` to `bottom`.
pub fn form_guide(ui: &egui::Ui, top: f32, bottom: f32) {
    guide(ui.painter(), ui.max_rect().left() + PAGE + CHEVRON + 0.5, top, bottom);
}

/// The expression of what a line sets.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Expression {
    /// It takes none.
    #[default]
    Never,
    None,
    /// Written, and switched off.
    Off,
    On,
}

/// The keyframe icon in front of a line's name: whether it is keyed, its
/// expression, and what it says.
#[derive(Clone, Copy)]
pub struct Key<'a> {
    pub on: bool,
    pub expression: Expression,
    pub tip: &'a str,
}

/// What a keyframe icon was asked for.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Press {
    #[default]
    None,
    /// Clicked: a key put here, or all of them taken off.
    Keys,
    /// A key at the playhead, keyed already or not.
    KeyHere,
    /// Alt+clicked: an expression put on, or taken off.
    Expression,
    /// The expression written, a new one or the one there.
    WriteExpression,
}

/// One line at `depth`: where its value goes, and what its icon was asked for.
pub fn line(ui: &mut egui::Ui, depth: usize, name: &str, help: &str, key: Option<Key>) -> (Rect, Press) {
    line_reserve(ui, depth, name, help, key, VALUE)
}

/// The lines `body` draws each keep at least `reserve` for their values: one
/// wide value (a 3D Point's three numbers) narrows every name of the group
/// alike, as the Qt columns do.
pub fn reserving<R>(ui: &mut egui::Ui, reserve: f32, body: impl FnOnce(&mut egui::Ui) -> R) -> R {
    let before = shared_reserve(ui);
    ui.data_mut(|d| d.insert_temp(shared_reserve_id(), reserve));
    let out = body(ui);
    ui.data_mut(|d| d.insert_temp(shared_reserve_id(), before));
    out
}

fn shared_reserve_id() -> egui::Id {
    egui::Id::unique("fx rows reserve")
}

fn shared_reserve(ui: &egui::Ui) -> f32 {
    ui.data(|d| d.get_temp(shared_reserve_id())).unwrap_or(0.0)
}

/// Where a panel's values start, of its width: a little past the middle, as
/// After Effects' Effect Controls has it.
const SHARE: f32 = 0.53;

/// A panel whose values all start in one column: the room they need after it,
/// known from the frame before, and that asked for so far in this one.
#[derive(Clone, Copy)]
struct Column {
    room: f32,
    asked: f32,
}

fn column_id() -> egui::Id {
    egui::Id::unique("fx rows column")
}

/// The lines `body` draws, of whichever effect and however deep in groups,
/// give their values one column, which moves along as the panel is widened.
pub fn column<R>(ui: &mut egui::Ui, body: impl FnOnce(&mut egui::Ui) -> R) -> R {
    let kept = ui.scope_id().with("fx column room");
    let room = ui.data(|d| d.get_temp(kept)).unwrap_or(VALUE);
    let before: Option<Column> = ui.data(|d| d.get_temp(column_id()));
    ui.data_mut(|d| d.insert_temp(column_id(), Column { room, asked: VALUE }));
    let out = body(ui);
    let asked = ui.data(|d| d.get_temp::<Column>(column_id())).map_or(room, |c| c.asked);
    ui.data_mut(|d| match before {
        Some(before) => {
            d.insert_temp(column_id(), before);
        }
        None => d.remove::<Column>(column_id()),
    });
    if asked != room {
        ui.data_mut(|d| d.insert_temp(kept, asked));
        ui.ctx().request_repaint();
    }
    out
}

/// Where the values of a line that fills `line` start, in a panel that gives
/// them one [`column`].
pub fn column_of(ui: &egui::Ui, line: Rect) -> Option<f32> {
    let c: Column = ui.data(|d| d.get_temp(column_id()))?;
    // A narrow panel keeps the values whole before the names; the least is
    // what a name two groups in can do with.
    let least = START + 2.0 * INDENT + KEY + 6.0 + 44.0 + 6.0;
    Some(line.left() + (line.width() * SHARE).min(line.width() - 8.0 - c.room).max(least).round())
}

/// A line whose value needs `reserve` of the width before the name gives way
/// (a point's two or three numbers).
pub fn line_reserve(ui: &mut egui::Ui, depth: usize, name: &str, help: &str, key: Option<Key>, reserve: f32) -> (Rect, Press) {
    let (rect, r) = ui.allocate_exact_size(Vec2::new(ui.available_width(), LINE()), Sense::hover());
    if r.contains_pointer() {
        ui.painter().rect_filled(rect, 0.0, theme::hex(0x262626));
    }
    rule(ui, rect, depth);
    let mut x = rect.left() + START + depth as f32 * INDENT;
    let mut press = Press::None;
    if let Some(key) = key {
        let at = Rect::from_min_size(egui::pos2(x, rect.center().y - 8.5), Vec2::splat(KEY));
        press = key_icon(ui, at, key, name);
    }
    // Names line up whether or not an icon leads them.
    x += KEY + 6.0;
    let reserve = reserve.max(shared_reserve(ui));
    let width = if let Some(from) = column_of(ui, rect) {
        ui.data_mut(|d| {
            if let Some(mut c) = d.get_temp::<Column>(column_id()) {
                c.asked = c.asked.max(reserve);
                d.insert_temp(column_id(), c);
            }
        });
        (from - 6.0 - x).max(20.0)
    } else {
        let preferred = (NAMES - depth as f32 * INDENT).max(64.0);
        (rect.right() - x - 6.0 - reserve - 8.0).clamp(44.0, preferred)
    };
    // A panel that fades nothing when disabled (Effect Setting) keeps the name.
    let ink = theme::hex(if ui.is_enabled() || ui.visuals().disabled_alpha >= 1.0 { 0xD0D0D0 } else { 0x757575 });
    let text = elided(ui, name, FontId::proportional(11.0), ink, 0.0, width - 4.0);
    let cut = text.elided;
    let at = egui::pos2(x, rect.center().y - 0.5 - text.size().y / 2.0);
    let over = Rect::from_min_size(at, text.size());
    ui.painter().galley(at, text, ink);
    // The help on the pointer, or else a cut name in full.
    let tip = if !help.is_empty() { help } else if cut { name } else { "" };
    if !tip.is_empty() {
        ui.interact(over, ui.scope_id().with(("fx name", name, rect.top() as i32)), Sense::hover()).on_hover_text(tip);
    }
    let from = x + width + 6.0;
    let value = Rect::from_min_max(egui::pos2(from, rect.top()), egui::pos2((rect.right() - 8.0).max(from), rect.bottom() - 1.0));
    (value, press)
}

/// A menu on the right button anywhere on `rect` -- a line's own menu --
/// which leaves the line's clicks to what is on it, its keyframe icon's menu
/// among them.
pub fn right_menu(ui: &mut egui::Ui, rect: Rect, salt: impl std::hash::Hash + std::fmt::Debug, add: impl FnOnce(&mut egui::Ui)) {
    let id = ui.scope_id().with(("right menu", salt));
    let row = ui.interact(rect, id, Sense::hover());
    let taken = ui.data(|d| d.get_temp::<u64>(icon_menu_id())) == Some(ui.ctx().cumulative_pass_nr());
    let right = !taken && ui.input(|i| i.pointer.secondary_clicked()) && ui.rect_contains_pointer(rect);
    egui::Popup::menu(&row).id(id.with("popup")).open_memory(right.then_some(egui::SetOpenCommand::Bool(true))).at_pointer_fixed().show(|ui| small::pushed(ui, add));
}

/// What `add` draws in a line's value column, flush left.
pub fn value<R>(ui: &mut egui::Ui, at: Rect, salt: impl std::hash::Hash + std::fmt::Debug, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    let mut inside = ui.new_child(egui::UiBuilder::new().max_rect(at).layout(egui::Layout::left_to_right(egui::Align::Center)).id_salt(salt));
    inside.spacing_mut().item_spacing = Vec2::new(4.0, 0.0);
    add(&mut inside)
}

/// A list in a line's value column, its words level with the name.
pub fn choice<S: AsRef<str>>(ui: &mut egui::Ui, at: Rect, salt: impl std::hash::Hash + std::fmt::Debug + Copy, current: &mut usize, items: &[S], help: &str) -> super::Edit {
    value(ui, at, salt, |ui| super::choice_tip(ui, salt, current, items, help, &[]))
}

/// [`choice`] of a layer: its names are the user's own, so on Classic the list
/// takes all the room the line has.
pub fn layer_choice<S: AsRef<str>>(ui: &mut egui::Ui, at: Rect, salt: impl std::hash::Hash + std::fmt::Debug + Copy, current: &mut usize, items: &[S]) -> super::Edit {
    value(ui, at, salt, |ui| {
        let room = ui.available_width();
        super::choice_wide(ui, salt, current, items, "", room)
    })
}

/// A number's look in a line: blue text, no box round it (ScrubSpin::compact).
pub fn hot(ui: &mut egui::Ui) {
    let style = ui.style_mut();
    style.override_font_id = Some(FontId::proportional(11.0));
    style.spacing.button_padding = Vec2::ZERO;
    style.spacing.interact_size = Vec2::new(40.0, 16.0);
    let widgets = &mut style.visuals.widgets;
    for (w, ink) in [(&mut widgets.inactive, 0x2D8CFF), (&mut widgets.hovered, 0x59A5FF), (&mut widgets.active, 0x59A5FF)] {
        w.weak_bg_fill = egui::Color32::TRANSPARENT;
        w.bg_stroke = Stroke::NONE;
        w.fg_stroke.color = theme::hex(ink);
    }
    widgets.noninteractive.fg_stroke.color = theme::hex(0x555555);
}

/// A note where lines would be.
pub fn note(ui: &mut egui::Ui, text: &str) {
    note_at(ui, 0, text, theme::hex(0x808080));
}

/// [`note`] within `depth` groups, in `ink`.
pub fn note_at(ui: &mut egui::Ui, depth: usize, text: &str, ink: egui::Color32) {
    let from = START + depth as f32 * INDENT;
    ui.add_space(2.0);
    let width = (ui.available_width() - from - 8.0).max(1.0);
    let galley = ui.painter().layout(text.to_string(), FontId::proportional(11.0), ink, width);
    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), galley.size().y + 4.0), Sense::hover());
    ui.painter().galley(rect.min + Vec2::new(from, 0.0), galley, ink);
}

/// Something that needs the line's room -- a button, a curve, colour wheels --
/// `height` tall from where the group's lines start, with 2 px above it and 3
/// below (FxRows::addWide): where it goes, as wide as the line.
pub fn wide(ui: &mut egui::Ui, depth: usize, height: f32) -> Rect {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), height + 5.0), Sense::hover());
    rule(ui, rect, depth);
    let from = rect.left() + START + depth as f32 * INDENT;
    Rect::from_min_max(egui::pos2(from, rect.top() + 2.0), egui::pos2((rect.right() - 8.0).max(from), rect.top() + 2.0 + height))
}

/// When a keyframe icon was last right-clicked, for the line's own menu to
/// leave that click to it.
fn icon_menu_id() -> egui::Id {
    egui::Id::unique("keyframe icon menu")
}

/// The icon in front of what can be animated: a click keys it or takes its keys
/// off, Alt+click puts an expression on or takes it off, and its menu has both
/// by name.
pub fn key_icon(ui: &mut egui::Ui, at: Rect, key: Key, name: &str) -> Press {
    let r = ui.interact(small::reach(at), ui.scope_id().with(("fx key", name, at.top() as i32)), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
    paint_key(ui.painter(), at.center(), key.on, key.expression == Expression::On, r.hovered(), ui.is_enabled());
    let takes = key.expression != Expression::Never;
    let r = if takes { r.on_hover_text(format!("{}\nAlt+click for an expression. Right-click for both.", key.tip)) } else { r.on_hover_text(key.tip) };
    if r.secondary_clicked() {
        let pass = ui.ctx().cumulative_pass_nr();
        ui.data_mut(|d| d.insert_temp(icon_menu_id(), pass));
    }
    let mut press = Press::None;
    r.held_menu(|ui| press = key_menu(ui, key.on, key.expression));
    if r.clicked() {
        press = if takes && ui.input(|i| i.modifiers.alt) { Press::Expression } else { Press::Keys };
    }
    press
}

/// The keyframe icon's menu.
pub fn key_menu(ui: &mut egui::Ui, on: bool, expression: Expression) -> Press {
    let mut press = Press::None;
    let mut entry = |ui: &mut egui::Ui, words: &str, what: Press| {
        if ui.button(words).clicked() {
            press = what;
            ui.close();
        }
    };
    entry(ui, "Add Keyframe", Press::KeyHere);
    if on {
        entry(ui, "Remove All Keyframes", Press::Keys);
    }
    if expression != Expression::Never {
        ui.separator();
        let written = expression != Expression::None;
        entry(ui, if written { "Edit Expression" } else { "Add Expression" }, Press::WriteExpression);
        if written {
            entry(ui, "Remove Expression", Press::Expression);
        }
    }
    press
}

/// Wavy-Flo's own icon for what can be animated, about `c`, 14 px each way: a
/// keyframe over a wave. The keyframe is an outline until the value is keyed,
/// the wave lights up while an expression drives it, each by itself.
pub fn paint_key(painter: &egui::Painter, c: egui::Pos2, keyed: bool, expression: bool, hovered: bool, enabled: bool) {
    use egui::emath::GuiRounding;
    let plain = if hovered { theme::hex(0xE0E0E0) } else { theme::two(0x707070, 0x8E8E8E) };
    let ink = |on: bool, lit: u32| if !enabled { theme::hex(0x444444) } else if on { theme::hex(lit) } else { plain };
    // On whole pixels, so that every row's looks the same.
    let c = c.round_to_pixel_center(painter.pixels_per_point());
    let at = |x: f32, y: f32| c + Vec2::new(x, y);
    let diamond = |reach: f32| vec![at(0.0, -2.0 - reach), at(reach, -2.0), at(0.0, -2.0 + reach), at(-reach, -2.0)];
    painter.add(if keyed {
        egui::Shape::convex_polygon(diamond(4.5), ink(true, 0x2D8CFF), Stroke::NONE)
    } else {
        egui::Shape::closed_line(diamond(3.6), Stroke::new(1.1, ink(false, 0)))
    });
    // One line of two bends, not two lines with a seam where they meet.
    let bends = [[at(-6.5, 5.0), at(-4.5, 2.6), at(-2.4, 2.8), at(0.0, 5.0)], [at(0.0, 5.0), at(2.4, 7.2), at(4.5, 7.2), at(6.5, 5.0)]];
    let mut wave: Vec<egui::Pos2> = Vec::with_capacity(17);
    for bend in bends {
        let curve = egui::epaint::CubicBezierShape::from_points_stroke(bend, false, egui::Color32::TRANSPARENT, Stroke::NONE);
        wave.extend((usize::from(!wave.is_empty())..=8).map(|k| curve.sample(k as f32 / 8.0)));
    }
    painter.add(egui::Shape::line(wave, Stroke::new(if expression { 1.7 } else { 1.2 }, ink(expression, EXPRESSION))));
}

/// The colour of what an expression drives: its icon, and its value.
pub const EXPRESSION: u32 = 0xFF7A93;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::params::testing::Bench;

    /// A line with a keyframe icon and one without give their values one column.
    #[test]
    fn values_share_a_column_with_or_without_an_icon() {
        let mut bench = Bench::new();
        let (mut keyed, mut plain) = (Rect::NOTHING, Rect::NOTHING);
        bench.frame(vec![], |ui| {
            keyed = line(ui, 0, "Rays", "", Some(Key { on: false, expression: Expression::None, tip: "" })).0;
            plain = line(ui, 0, "Colour A", "", None).0;
        });
        assert_eq!(keyed.left(), plain.left());
    }

    /// In a panel with one column, a line in a group and one outside it give
    /// their values the same place, narrow or wide, a point's too; a wider
    /// panel moves it to the right.
    #[test]
    fn a_panels_values_start_in_one_column() {
        let mut places = Vec::new();
        // (At 200 the names keep the least they can do with.)
        for wide in [200.0, 270.0, 900.0] {
            let mut bench = Bench::new();
            let mut lines = [Rect::NOTHING; 4];
            for _ in 0..3 {
                bench.frame(vec![], |ui| {
                    ui.set_width(wide);
                    column(ui, |ui| {
                        lines[0] = line(ui, 0, "Radius", "", None).0;
                        lines[1] = line(ui, 1, "Effect Opacity", "", Some(Key { on: false, expression: Expression::None, tip: "" })).0;
                        lines[2] = line(ui, 2, "A name rather longer than the room there is", "", None).0;
                        lines[3] = reserving(ui, 130.0, |ui| line(ui, 0, "Upper Left", "", None).0);
                    });
                });
            }
            assert!(lines.iter().all(|l| l.left() == lines[0].left()), "{wide}: {lines:?}");
            assert!(wide < 250.0 || lines[0].width() >= 129.0, "{wide}: a point has its room, {:?}", lines[0]);
            places.push(lines[0].left());
        }
        assert!(places[0] < places[1] && places[1] < places[2], "{places:?}");
    }

    /// A click asks for keys, Alt+click for an expression where the value takes
    /// one, and a right click opens the icon's menu, not the line's.
    #[test]
    fn the_icon_keys_and_with_alt_puts_an_expression_on() {
        use crate::params::testing::moved;
        use eframe::egui::{Event, Modifiers, PointerButton};
        let press = |button: PointerButton, pressed: bool, modifiers: Modifiers| Event::PointerButton { pos: egui::pos2(18.0, 8.0), button, pressed, modifiers };
        let asked = |button: PointerButton, modifiers: Modifiers, expression: Expression| {
            let mut bench = Bench::new();
            let (mut got, mut lines_menu) = (Press::None, false);
            for events in [vec![moved(18.0, 8.0)], vec![Event::ModifiersChanged(modifiers), press(button, true, modifiers)], vec![press(button, false, modifiers)], vec![], vec![]] {
                bench.frame(events, |ui| {
                    ui.spacing_mut().item_spacing = Vec2::ZERO;
                    let top = ui.cursor();
                    let (_, p) = line(ui, 0, "Radius", "", Some(Key { on: false, expression, tip: "" }));
                    got = if p == Press::None { got } else { p };
                    let rect = Rect::from_min_size(top.min, Vec2::new(300.0, LINE()));
                    right_menu(ui, rect, "line", |_| lines_menu = true);
                });
            }
            (got, lines_menu, egui::Popup::is_any_open(&bench.ctx))
        };
        let (left, right) = (PointerButton::Primary, PointerButton::Secondary);
        assert_eq!(asked(left, Modifiers::NONE, Expression::None), (Press::Keys, false, false));
        assert_eq!(asked(left, Modifiers::ALT, Expression::None), (Press::Expression, false, false));
        assert_eq!(asked(left, Modifiers::ALT, Expression::Never), (Press::Keys, false, false));
        assert_eq!(asked(right, Modifiers::NONE, Expression::None), (Press::None, false, true));
    }
}
