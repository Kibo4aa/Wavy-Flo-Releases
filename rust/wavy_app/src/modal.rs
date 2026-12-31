//! Qt's dialogs are modal (exec()): until one is closed, the program behind it
//! takes neither clicks nor keys. A dialog shown with [`ShowModal::show_modal`]
//! lies on a sheet over everything below it, which takes the clicks; the keys
//! and the raw mouse are held back with [`behind`] and [`open`]. The few the
//! C++ shows with show() -- the Render Queue, the update window, the Effect
//! Editor and its check, a script's palette -- stay `show`.
//!
//! As a QDialog, it comes up in the middle of the window and Escape closes it;
//! its buttons are [`ok_cancel`].

use eframe::egui::{self, vec2, Align, Color32, Event, InnerResponse, Key, Layout, Response, RichText, Sense, Stroke, Ui, Vec2};

use crate::theme;
use crate::touch::small;

pub trait ShowModal {
    /// `show`, as exec() shows a dialog.
    fn show_modal<R>(self, ctx: &egui::Context, add: impl FnOnce(&mut Ui) -> R) -> Option<InnerResponse<Option<R>>>;
    /// `show`, as QDialog::show() shows one: newly up, in the middle.
    fn show_centered<R>(self, ctx: &egui::Context, add: impl FnOnce(&mut Ui) -> R) -> Option<InnerResponse<Option<R>>>;
}

impl ShowModal for egui::Window<'_> {
    fn show_centered<R>(self, ctx: &egui::Context, add: impl FnOnce(&mut Ui) -> R) -> Option<InnerResponse<Option<R>>> {
        let shown = self.show(ctx, add)?;
        to_middle(ctx, &shown.response);
        Some(shown)
    }

    fn show_modal<R>(self, ctx: &egui::Context, add: impl FnOnce(&mut Ui) -> R) -> Option<InnerResponse<Option<R>>> {
        let shown = self.show(ctx, |ui| {
            let mine = keys_are_for(ui);
            let inner = add(ui);
            // Escape rejects it, unless something in it took the key first.
            if mine && ui.input(|i| i.key_pressed(Key::Escape)) {
                ui.close_kind(egui::UiKind::Window);
            }
            inner
        })?;
        let window = shown.response.layer_id;
        to_middle(ctx, &shown.response);
        // The sheet, unseen, as egui::Modal lays one; the window stays on it.
        let screen = ctx.content_rect();
        let sheet = egui::Area::new(sheet_of(window).id).order(window.order).fixed_pos(screen.min).show(ctx, |ui| {
            ui.allocate_response(screen.size(), Sense::click_and_drag());
            // (On a phone it is seen: a dialog is most of the screen there.)
            if small::now() {
                ui.painter().with_clip_rect(ctx.viewport_rect()).rect_filled(ctx.viewport_rect(), 0.0, Color32::from_black_alpha(120));
            }
        });
        ctx.set_sublayer(sheet.response.layer_id, window);
        ctx.memory_mut(|m| m.set_modal_layer(window));
        Some(shown)
    }
}

/// The sheet under a modal window.
fn sheet_of(window: egui::LayerId) -> egui::LayerId {
    egui::LayerId::new(window.order, window.id.with("behind"))
}

/// Keeps the modal window `window` in front of all in its order, its sheet
/// with it: for one that must lie over whatever else came up.
pub fn keep_on_top(ctx: &egui::Context, window: egui::LayerId) {
    ctx.move_to_top(sheet_of(window));
}

/// A window newly up goes to the middle of the program's.
fn to_middle(ctx: &egui::Context, shown: &Response) {
    let window = shown.layer_id;
    small::dialog(shown.rect.size());
    // (On a phone again once all was made smaller for it to be seen whole, or it was turned.)
    let room = ctx.content_rect().size();
    let other_room = small::now() && ctx.data_mut(|d| std::mem::replace(d.get_temp_mut_or(window.id.with("room round it"), room), room) != room);
    if ctx.memory(|m| m.areas().visible_last_frame(&window)) && !other_room {
        return;
    }
    if let Some(mut state) = egui::AreaState::load(ctx, window.id) {
        state.set_left_top_pos(ctx.content_rect().center() - shown.rect.size() / 2.0);
        ctx.memory_mut(|m| m.areas_mut().set_state(window, state));
        ctx.request_discard("a dialog put in the middle");
    }
}

/// Whether Enter and Escape are this dialog's: the topmost one, up since the
/// last frame (the key that opened it is not its own).
fn keys_are_for(ui: &Ui) -> bool {
    has_keys(ui.ctx(), ui.layer_id())
}

/// [`keys_are_for`] a dialog that reads them itself, by its window's layer.
pub fn has_keys(ctx: &egui::Context, layer: egui::LayerId) -> bool {
    ctx.memory(|m| m.areas().visible_last_frame(&layer) && m.top_modal_layer().is_none_or(|top| top == layer))
}

/// A dialog's button, at least as large as Qt's.
pub const BUTTON: Vec2 = vec2(100.0, 24.0);

/// The button that accepts, in blue (QPushButton[primary="true"]).
pub fn primary(ui: &mut Ui, text: &str, enabled: bool) -> Response {
    // On Classic a button like the others, with a gold line round it.
    if theme::classic() {
        let response = ui.add_enabled(enabled, egui::Button::new(RichText::new(text)).min_size(BUTTON));
        if enabled {
            ui.painter().rect_stroke(response.rect, 3.0, Stroke::new(1.0, theme::two(0, 0xB07F29)), egui::StrokeKind::Outside);
        }
        return response;
    }
    ui.scope(|ui| {
        let visuals = ui.visuals_mut();
        let looks = if enabled {
            [(0x2D8CFF, Color32::WHITE), (0x439BFF, Color32::WHITE), (0x1E7CEB, Color32::WHITE)]
        } else {
            // Its own dim blue, not the fade egui gives a disabled button.
            visuals.disabled_alpha = 1.0;
            [(0x243247, theme::hex(0x7D8696)); 3]
        };
        let w = &mut visuals.widgets;
        for (state, (fill, ink)) in [&mut w.inactive, &mut w.hovered, &mut w.active].into_iter().zip(looks) {
            state.weak_bg_fill = theme::hex(fill);
            state.bg_stroke = Stroke::new(1.0, theme::hex(fill));
            state.fg_stroke.color = ink;
        }
        ui.add_enabled(enabled, egui::Button::new(RichText::new(text).font(theme::semibold(12.0))).min_size(BUTTON))
    })
    .inner
}

/// Qt's dialog buttons: `ok` and Cancel together at the right, `ok` in blue
/// (a QDialogButtonBox under a Wavy dialog's style). Enter presses `ok`, Escape
/// Cancel. Some(true) when accepted.
pub fn ok_cancel(ui: &mut Ui, ok: &str) -> Option<bool> {
    Row { ok, blue: true, ..Row::default() }.show(ui, |_| {})
}

/// [`ok_cancel`] of a dialog that has no lists or menus of its own: one that is open is of what
/// lies behind it (a gradient's stops, from the Timeline), and Enter presses `ok` all the same.
pub fn ok_cancel_without_lists(ui: &mut Ui, ok: &str) -> Option<bool> {
    Row { ok, blue: true, lists: false, ..Row::default() }.show(ui, |_| {})
}

/// [`ok_cancel`] with `ok` gray as Cancel is: a row of plain push buttons, or a
/// button box the Wavy style is not put on.
pub fn ok_cancel_plain(ui: &mut Ui, ok: &str) -> Option<bool> {
    Row { ok, ..Row::default() }.show(ui, |_| {})
}

/// [`ok_cancel`] with `ok` greyed unless `enabled`.
pub fn buttons(ui: &mut Ui, ok: &str, enabled: bool) -> Option<bool> {
    Row { ok, enabled, blue: true, ..Row::default() }.show(ui, |_| {})
}

/// True once, when a dialog has just come up and can take the keyboard: for
/// the field it starts in, as a QDialog gives its first one.
pub fn first_field(ui: &Ui) -> bool {
    let id = ui.layer_id().id.with("first field");
    let frame = ui.ctx().cumulative_frame_nr();
    let (seen, mut waiting) = ui.data(|d| d.get_temp::<(u64, bool)>(id)).unwrap_or((0, true));
    // Not drawn the frame before: come up anew. Its first pass only sizes it.
    waiting |= frame > seen + 1;
    let now = waiting && !ui.is_sizing_pass() && ui.is_enabled();
    ui.data_mut(|d| d.insert_temp(id, (frame, waiting && !now)));
    now
}

/// The field a dialog starts in, all its text selected as it comes up.
pub fn first_text(ui: &Ui, field: &Response, text: &str) {
    if first_field(ui) {
        field.request_focus();
        let mut state = egui::TextEdit::load_state(ui.ctx(), field.id).unwrap_or_default();
        let all = egui::text::CCursorRange::two(egui::text::CCursor::new(0), egui::text::CCursor::new(text.chars().count()));
        state.cursor.set_char_range(Some(all));
        egui::TextEdit::store_state(ui.ctx(), field.id, state);
    }
}

/// Enter in a text of several lines is a new line, not the dialog's OK. Called
/// right after the field, which has had the key already.
pub fn keep_enter(ui: &mut Ui, lines: &Response) {
    crate::touch::several_lines(lines);
    if lines.has_focus() {
        ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::Enter));
    }
}

/// The same pair with other words on it, gray: a question's Yes and No.
pub fn pair(ui: &mut Ui, ok: &str, cancel: &str) -> Option<bool> {
    Row { ok, cancel, ..Row::default() }.show(ui, |_| {})
}

/// [`ok_cancel`] or [`ok_cancel_plain`] with `left` at the left end of the row,
/// as a button box puts Restore Defaults.
pub fn ok_cancel_after(ui: &mut Ui, ok: &str, blue: bool, left: impl FnOnce(&mut Ui)) -> Option<bool> {
    Row { ok, blue, ..Row::default() }.show(ui, left)
}

/// One button at the right: a message's OK, a licence's Close, a progress's
/// Cancel. True when pressed, by Escape, or (`enter`) by Enter.
pub fn lone(ui: &mut Ui, label: &str, enter: bool) -> bool {
    let mine = keys_are_for(ui);
    let mut pressed = right_aligned(ui, |ui| button(ui, label).clicked());
    if mine {
        pressed |= ui.input(|i| i.key_pressed(Key::Escape) || (enter && i.key_pressed(Key::Enter)));
    }
    pressed
}

/// A dialog's button.
pub fn button(ui: &mut Ui, label: &str) -> Response {
    ui.add(egui::Button::new(label).min_size(BUTTON))
}

/// A row of a dialog's buttons at its right, as wide as what is above it:
/// `add` lays them from the right.
pub fn right_aligned<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    // The window grows no wider for its buttons.
    let width = ui.min_rect().width().max(BUTTON.x);
    ui.add_space(4.0);
    ui.allocate_ui_with_layout(vec2(width, BUTTON.y), Layout::right_to_left(Align::Center), add).inner
}

/// `window` for a dialog that lays itself out: what it holds goes to its edges. (The bar of its
/// title is as high as any other's all the same.)
pub fn to_the_edges<'a>(ctx: &egui::Context, window: egui::Window<'a>) -> egui::Window<'a> {
    let frame = egui::Frame::window(&ctx.global_style());
    let title = frame.inner_margin(egui::Margin::symmetric(theme::pick(8, 0), theme::pick(6, 0)));
    window.frame(frame.inner_margin(0.0)).title_frame(title)
}

/// The foot of such a dialog, whose insides are `content`: from `top` down to the window's own
/// edge, a little below what is laid out. On Classic a bar of its own.
pub fn foot(ui: &Ui, content: egui::Rect, top: f32) -> egui::Rect {
    let end = ui.ctx().memory(|m| m.area_rect(ui.layer_id().id)).map_or(0.0, |w| w.bottom() - 1.0);
    let foot = egui::Rect::from_min_max(egui::pos2(content.left(), top), egui::pos2(content.right(), end.max(content.bottom())));
    if theme::classic() {
        let round = ui.visuals().window_corner_radius;
        ui.painter().rect_filled(foot, egui::CornerRadius { nw: 0, ne: 0, ..round }, theme::two(0, 0x2E2E2E));
        ui.painter().line_segment([egui::pos2(foot.left(), top + 0.5), egui::pos2(foot.right(), top + 0.5)], Stroke::new(1.0, theme::RULE()));
    }
    foot
}

/// OK and Cancel, as one dialog has them.
struct Row<'a> {
    ok: &'a str,
    cancel: &'a str,
    enabled: bool,
    blue: bool,
    /// A list that is open may be its own: Enter picks from that.
    lists: bool,
}

impl Default for Row<'_> {
    fn default() -> Self {
        Self { ok: "OK", cancel: "Cancel", enabled: true, blue: false, lists: true }
    }
}

impl Row<'_> {
    fn show(self, ui: &mut Ui, left: impl FnOnce(&mut Ui)) -> Option<bool> {
        let mine = keys_are_for(ui);
        let spacing = ui.spacing().item_spacing.x;
        let width = ui.min_rect().width().max(2.0 * BUTTON.x + spacing);
        let (mut accepted, mut cancelled) = (false, false);
        ui.add_space(4.0);
        ui.allocate_ui_with_layout(vec2(width, BUTTON.y), Layout::left_to_right(Align::Center), |ui| {
            left(ui);
            // Qt's order on Windows: OK, then Cancel, at the right.
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                cancelled = button(ui, self.cancel).clicked();
                accepted = match self.blue {
                    true => primary(ui, self.ok, self.enabled).clicked(),
                    false => ui.add_enabled(self.enabled, egui::Button::new(self.ok).min_size(BUTTON)).clicked(),
                };
            });
        });
        if mine {
            let (return_key, escape) = ui.input(|i| (i.key_pressed(Key::Enter) && i.modifiers.is_none(), i.key_pressed(Key::Escape)));
            // Enter on another button presses that one, as in Qt.
            let free = ui.memory(|m| m.focused()).is_none_or(|id| egui::TextEdit::load_state(ui.ctx(), id).is_some());
            accepted |= self.enabled && return_key && free && !(self.lists && egui::Popup::is_any_open(ui.ctx()));
            cancelled |= escape;
        }
        match (cancelled, accepted) {
            (true, _) => Some(false),
            (_, true) => Some(true),
            _ => None,
        }
    }
}

/// Escape with a drop-down, a menu or a colour popup open closes only that, as
/// in Qt: not the dialog it is in, and no layer deselected.
pub fn popup_escape(ctx: &egui::Context, raw: &mut egui::RawInput) {
    let escape = |e: &Event| matches!(e, Event::Key { key: Key::Escape, pressed: true, .. });
    if raw.events.iter().any(escape) && egui::Popup::is_any_open(ctx) {
        egui::Popup::close_all(ctx);
        raw.events.retain(|e| !matches!(e, Event::Key { key: Key::Escape, .. }));
    }
}

/// Whether a modal dialog was up in the last frame.
pub fn open(ctx: &egui::Context) -> bool {
    ctx.memory(|m| m.top_modal_layer().is_some())
}

/// Draws what lies behind the dialogs with the keys and the mouse held back
/// while a modal one is up; the dialog, drawn after, has them.
pub fn behind<R>(ctx: &egui::Context, draw: impl FnOnce() -> R) -> R {
    if !open(ctx) {
        return draw();
    }
    let (events, keys, pointer) = ctx.input_mut(|i| {
        let all = i.events.clone();
        i.events.retain(|e| !matches!(e, Event::Key { .. } | Event::Text(_) | Event::Copy | Event::Cut | Event::Paste(_) | Event::PasteImage(_) | Event::Ime(_)));
        (all, std::mem::take(&mut i.keys_down), std::mem::take(&mut i.pointer))
    });
    let drawn = draw();
    ctx.input_mut(|i| {
        i.events = events;
        i.keys_down = keys;
        i.pointer = pointer;
    });
    drawn
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::params::testing::{button, moved, Bench};
    use eframe::egui::{Key, Modifiers, Pos2};

    /// A frame with a button on the window and, with `dialog`, one in a dialog
    /// over it: which were clicked, and where each is.
    fn draw(bench: &mut Bench, events: Vec<Event>, dialog: bool) -> ([bool; 2], [Pos2; 2]) {
        let (mut clicked, mut at) = ([false; 2], [Pos2::ZERO; 2]);
        bench.frame(events, |ui| {
            let behind = ui.button("behind");
            (clicked[0], at[0]) = (clicked[0] | behind.clicked(), behind.rect.center());
            if dialog {
                egui::Window::new("dialog").fixed_pos([120.0, 120.0]).show_modal(ui.ctx(), |ui| {
                    let inside = ui.button("inside");
                    (clicked[1], at[1]) = (clicked[1] | inside.clicked(), inside.rect.center());
                });
            }
        });
        (clicked, at)
    }

    fn click(bench: &mut Bench, at: Pos2, dialog: bool) -> [bool; 2] {
        let mut clicked = [false; 2];
        for events in [vec![moved(at.x, at.y)], vec![button(at.x, at.y, true)], vec![button(at.x, at.y, false)], vec![]] {
            let (now, _) = draw(bench, events, dialog);
            clicked = [clicked[0] | now[0], clicked[1] | now[1]];
        }
        clicked
    }

    #[test]
    fn what_is_behind_a_dialog_takes_no_click() {
        let mut bench = Bench::new();
        let (_, at) = draw(&mut bench, vec![], false);
        let behind = at[0];
        assert!(!open(&bench.ctx));
        draw(&mut bench, vec![], true);
        let (_, at) = draw(&mut bench, vec![], true);
        assert!(open(&bench.ctx));
        // Twice: a press on the sheet raises it, and the dialog must stay on top.
        for _ in 0..2 {
            assert_eq!(click(&mut bench, behind, true), [false, false]);
            assert_eq!(click(&mut bench, at[1], true), [false, true]);
        }
        // Closed, the window answers again.
        draw(&mut bench, vec![], false);
        draw(&mut bench, vec![], false);
        assert!(!open(&bench.ctx));
        assert_eq!(click(&mut bench, behind, false), [true, false]);
    }

    /// A frame with a dialog holding a drop-down: where its field is, where its
    /// item is once it is open, and whether that was clicked.
    fn drop_down(bench: &mut Bench, events: Vec<Event>) -> (Pos2, Option<Pos2>, bool) {
        let (mut field, mut item, mut picked) = (Pos2::ZERO, None, false);
        bench.frame(events, |ui| {
            egui::Window::new("dialog").fixed_pos([40.0, 40.0]).show_modal(ui.ctx(), |ui| {
                let combo = egui::ComboBox::from_id_salt("pick").selected_text("one").show_ui(ui, |ui| {
                    let two = ui.selectable_label(false, "two");
                    (item, picked) = (Some(two.rect.center()), picked | two.clicked());
                });
                field = combo.response.rect.center();
            });
        });
        (field, item, picked)
    }

    #[test]
    fn a_dialogs_drop_down_opens_over_the_sheet() {
        let mut bench = Bench::new();
        let click = |bench: &mut Bench, at: Pos2| {
            let mut picked = false;
            for events in [vec![moved(at.x, at.y)], vec![button(at.x, at.y, true)], vec![button(at.x, at.y, false)], vec![], vec![]] {
                picked |= drop_down(bench, events).2;
            }
            picked
        };
        drop_down(&mut bench, vec![]);
        let (field, item, _) = drop_down(&mut bench, vec![]);
        assert!(item.is_none());
        click(&mut bench, field);
        let item = drop_down(&mut bench, vec![]).1.expect("the drop-down opened");
        assert!(click(&mut bench, item));
    }

    #[test]
    fn what_is_behind_a_dialog_takes_no_key_or_raw_press() {
        let mut bench = Bench::new();
        let typed = || vec![Event::Key { key: Key::Delete, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE }, moved(5.0, 5.0), button(5.0, 5.0, true)];
        // What a panel behind sees of a Delete and a press, read from the
        // input itself, and what the dialog does.
        let mut frame = |dialog: bool, events: Vec<Event>| {
            let mut seen = [(false, false); 2];
            bench.frame(events, |ui| {
                let ctx = ui.ctx().clone();
                let read = |ui: &Ui| ui.input(|i| (i.key_pressed(Key::Delete), i.pointer.any_pressed()));
                seen[0] = behind(&ctx, || read(ui));
                if dialog {
                    egui::Window::new("dialog").fixed_pos([120.0, 120.0]).show_modal(&ctx, |ui| seen[1] = read(ui));
                }
            });
            seen
        };
        assert_eq!(frame(false, typed())[0], (true, true));
        frame(true, vec![button(5.0, 5.0, false)]);
        frame(true, vec![]);
        assert_eq!(frame(true, typed()), [(false, false), (true, true)]);
    }

    fn key(key: Key) -> Event {
        Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE }
    }

    /// A frame with a dialog of one field over OK and Cancel, while `open`.
    fn asked(bench: &mut Bench, events: Vec<Event>, lines: bool, text: &mut String, open: &mut bool) -> Option<bool> {
        let mut answer = None;
        let shown = *open;
        bench.frame(events, |ui| {
            if shown {
                egui::Window::new("asked").id(egui::Id::unique("asked")).open(open).show_modal(ui.ctx(), |ui| {
                    let field = if lines { ui.text_edit_multiline(text) } else { ui.text_edit_singleline(text) };
                    first_text(ui, &field, text);
                    if lines {
                        keep_enter(ui, &field);
                    }
                    answer = ok_cancel(ui, "OK");
                });
            }
        });
        answer
    }

    #[test]
    fn a_dialog_comes_up_in_the_middle_and_takes_enter_and_escape() {
        let mut bench = Bench::new();
        let (mut text, mut open) = ("old".to_string(), true);
        // The key that opened it is not its own.
        assert_eq!(asked(&mut bench, vec![key(Key::Enter)], false, &mut text, &mut open), None);
        for _ in 0..3 {
            asked(&mut bench, vec![], false, &mut text, &mut open);
        }
        let at = egui::AreaState::load(&bench.ctx, egui::Id::unique("asked")).expect("shown").rect();
        assert!((at.center() - egui::pos2(200.0, 150.0)).length() < 8.0, "{at:?}");
        // Its field has the keys, all of it selected.
        asked(&mut bench, vec![Event::Text("new".into())], false, &mut text, &mut open);
        assert_eq!(text, "new");
        assert_eq!(asked(&mut bench, vec![key(Key::Enter)], false, &mut text, &mut open), Some(true));
        assert_eq!(asked(&mut bench, vec![key(Key::Escape)], false, &mut text, &mut open), Some(false));
        assert!(!open, "Escape closes it");
    }

    #[test]
    fn enter_in_a_text_of_lines_is_a_new_line() {
        let mut bench = Bench::new();
        let (mut text, mut open) = (String::new(), true);
        for _ in 0..3 {
            asked(&mut bench, vec![], true, &mut text, &mut open);
        }
        asked(&mut bench, vec![Event::Text("one".into())], true, &mut text, &mut open);
        assert_eq!(asked(&mut bench, vec![key(Key::Enter)], true, &mut text, &mut open), None);
        asked(&mut bench, vec![Event::Text("two".into())], true, &mut text, &mut open);
        assert_eq!(text, "one\ntwo");
        assert!(open);
    }

    #[test]
    fn escape_closes_a_drop_down_before_its_dialog() {
        let mut bench = Bench::new();
        let ctx = bench.ctx.clone();
        let mut open = true;
        // As eframe gives a frame: the app's raw input hook first.
        let mut frame = |events: Vec<Event>, open: &mut bool| {
            let mut raw = egui::RawInput { events, ..Default::default() };
            popup_escape(&ctx, &mut raw);
            let (mut field, shown) = (Pos2::ZERO, *open);
            bench.frame(raw.events, |ui| {
                if shown {
                    egui::Window::new("dialog").open(open).show_modal(ui.ctx(), |ui| {
                        field = egui::ComboBox::from_id_salt("pick").selected_text("one").show_ui(ui, |ui| ui.label("two")).response.rect.center();
                        ok_cancel(ui, "OK");
                    });
                }
            });
            field
        };
        for _ in 0..3 {
            frame(vec![], &mut open);
        }
        let field = frame(vec![], &mut open);
        for events in [vec![moved(field.x, field.y)], vec![button(field.x, field.y, true)], vec![button(field.x, field.y, false)], vec![]] {
            frame(events, &mut open);
        }
        assert!(egui::Popup::is_any_open(&ctx), "the drop-down opened");
        frame(vec![key(Key::Escape)], &mut open);
        frame(vec![], &mut open);
        assert!(!egui::Popup::is_any_open(&ctx) && open, "only the drop-down closes");
        frame(vec![key(Key::Escape)], &mut open);
        assert!(!open);
    }
}
