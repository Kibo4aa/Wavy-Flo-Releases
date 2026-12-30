//! Typing on the canvas (the Qt viewer's Horizontal Type Tool and editText):
//! a click with the Type tool puts a new text layer there, a double-click
//! with the Selection tool on the chosen text opens it. The letters are
//! typed where they stand: the caret and the letters chosen are drawn over
//! them, the keys taken by a box kept out of sight. A press on the text puts
//! the caret there (dragged, it chooses letters); one anywhere else, a turn
//! of the wheel, Ctrl+Enter or Esc ends it. The whole of it is one step to
//! undo.

use std::ops::Range;
use std::sync::Arc;

use eframe::egui::text::{CCursor, CCursorRange};
use eframe::egui::{self, Color32, Key, Modifiers, Pos2, Rect, RichText, Stroke, Vec2};
use wavy_core::edit;
use wavy_core::project::{slot, Wtf8};
use wavy_render::rich::Style;

use crate::app::State;
use crate::commands::TypeChange;
use crate::theme;

/// A text layer being typed into.
pub struct Typing {
    pub layer: Wtf8,
    /// Given the keys once, as it opens.
    focused: bool,
    /// All of it chosen as it opens, to be typed over.
    over: bool,
    /// The letters chosen, when any are.
    pub chosen: Option<Range<usize>>,
    /// Where the caret is, and the other end of the letters chosen.
    cursor: CCursorRange,
    /// A press on the text still held: its drag chooses letters.
    pressing: bool,
    /// When the caret last moved, for its blinking.
    moved: f64,
}

/// The text layer `li` opened to type into: one step to undo from here.
pub fn start(s: &mut State, li: usize) {
    finish(s);
    let Some(l) = s.scene.layers.get(li).filter(|l| l.kind == "text" && !l.locked) else { return };
    let layer = l.id.clone();
    // Chosen before the step is taken: Undo keeps the layer typed into chosen.
    s.chosen = Some(li);
    s.note_chosen();
    s.history.checkpoint(&s.scene);
    s.viewer.typing = Some(Typing { layer, focused: false, over: false, chosen: None, cursor: CCursorRange::default(), pressing: false, moved: 0.0 });
    s.picked.clear();
    s.picked.insert(li);
}

/// The new text layer `li` opened to type over what it says.
pub fn start_over(s: &mut State, li: usize) {
    start(s, li);
    if let Some(typing) = &mut s.viewer.typing {
        typing.over = true;
    }
}

/// A new text layer at `at` (the Main's pixels), opened to type into.
pub fn start_new(s: &mut State, at: (f64, f64)) {
    finish(s);
    s.history.checkpoint(&s.scene);
    let group = s.group.clone();
    let Some(li) = edit::add_layer(&mut s.scene, "text", &group) else {
        s.history.drop_last();
        return;
    };
    let l = Arc::make_mut(&mut s.scene.layers[li]);
    l.p[slot::POSITION_X].base = at.0;
    l.p[slot::POSITION_Y].base = at.1;
    s.changes += 1;
    s.dirty = true;
    // (On a phone the caret is hard to put before what is there, and keys to rub it out with
    // are few.)
    if s.small {
        start_over(s, li);
    } else {
        start(s, li);
    }
}

/// The typing done: a layer left as it was is no step.
pub fn finish(s: &mut State) {
    if s.viewer.typing.take().is_some() {
        s.drop_unchanged_step();
    }
}

/// The layer typed into.
fn layer_of(s: &State) -> Option<usize> {
    let typing = s.viewer.typing.as_ref()?;
    s.scene.layers.iter().position(|l| l.id == typing.layer && !l.locked)
}

/// Where the text's carets stand on screen.
struct Places {
    corners: [Pos2; 4],
    /// Each caret's top and foot, and its line.
    carets: Vec<([Pos2; 2], usize)>,
}

impl Places {
    fn of(s: &mut State, li: usize, to_screen: &dyn Fn(f64, f64) -> Pos2) -> Option<Places> {
        let frame = s.scene.frame;
        let (corners, carets) = s.renderer.as_mut()?.text_carets(&s.scene, li, frame)?;
        let at = |p: (f64, f64)| to_screen(p.0, p.1);
        Some(Places { corners: corners.map(at), carets: carets.into_iter().map(|([a, b], line)| ([at(a), at(b)], line)).collect() })
    }

    /// Whether `p` is on the text: in its box, or close by a caret.
    fn inside(&self, p: Pos2) -> bool {
        let side = |i: usize| {
            let (a, b) = (self.corners[i], self.corners[(i + 1) % 4]);
            (b.x - a.x) * (p.y - a.y) - (b.y - a.y) * (p.x - a.x)
        };
        let within = (0..4).all(|i| side(i) >= 0.0) || (0..4).all(|i| side(i) <= 0.0);
        within || self.carets.iter().any(|&([a, b], _)| {
            let along = b - a;
            let t = if along.length_sq() > 0.0 { ((p - a).dot(along) / along.length_sq()).clamp(0.0, 1.0) } else { 0.0 };
            (a + along * t).distance(p) < 8.0
        })
    }

    /// The caret nearest `p`: on the line nearest it, the closest.
    fn nearest(&self, p: Pos2) -> usize {
        // How far off a line: across it, along its carets' height.
        let off = |&([a, b], _): &([Pos2; 2], usize)| {
            let across = (b - a).normalized();
            (p - a.lerp(b, 0.5)).dot(across).abs()
        };
        let Some(line) = self.carets.iter().min_by(|a, b| off(a).total_cmp(&off(b))).map(|c| c.1) else { return 0 };
        let near = |&i: &usize| self.carets[i].0[0].lerp(self.carets[i].0[1], 0.5).distance(p);
        (0..self.carets.len()).filter(|&i| self.carets[i].1 == line).min_by(|a, b| near(a).total_cmp(&near(b))).unwrap_or(0)
    }
}

/// The word about character `at` (letters and digits, else the one there).
fn word_about(text: &str, at: usize) -> Range<usize> {
    let chars: Vec<char> = text.chars().collect();
    let part = |c: &char| c.is_alphanumeric() || *c == '_' || *c == '\'';
    // Just past a word, the word.
    let at = if at > 0 && chars.get(at).is_none_or(|c| !part(c)) && chars.get(at - 1).is_some_and(part) { at - 1 } else { at };
    if !chars.get(at).is_some_and(part) {
        return at..(at + 1).min(chars.len());
    }
    let from = (0..at).rev().take_while(|&k| part(&chars[k])).last().unwrap_or(at);
    let to = (at..chars.len()).take_while(|&k| part(&chars[k])).last().map_or(at, |k| k + 1);
    from..to
}

/// What the pointer does over the canvas while a text is typed into. Whether
/// the press is the typing's, so the viewer's tools leave it.
pub fn pointer(ui: &egui::Ui, s: &mut State, response: &egui::Response, to_screen: &dyn Fn(f64, f64) -> Pos2) -> bool {
    let Some(li) = layer_of(s) else { return false };
    let Some(places) = Places::of(s, li, to_screen) else { return false };
    let (pressed, down, at, shift) = ui.input(|i| (i.pointer.primary_pressed(), i.pointer.primary_down(), i.pointer.interact_pos(), i.modifiers.shift));
    let on = at.filter(|&p| places.inside(p));
    if response.hovered() && on.is_some() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::Text);
    }
    let now = ui.input(|i| i.time);
    let text = s.scene.layers[li].text.to_string();
    let Some(typing) = s.viewer.typing.as_mut() else { return false };
    if pressed && response.hovered() {
        let Some(p) = on else {
            // Elsewhere: done, and the press is the tools'.
            finish(s);
            return false;
        };
        let head = CCursor::new(places.nearest(p));
        typing.cursor = if shift { CCursorRange { primary: head, ..typing.cursor } } else { CCursorRange::one(head) };
        typing.pressing = true;
        typing.moved = now;
        // A word half written by an input method stays where it is; a keyboard on the screen
        // that was put away comes back.
        ui.memory_mut(|m| m.interrupt_ime());
    }
    if !typing.pressing {
        return false;
    }
    if let Some(p) = at {
        let head = places.nearest(p);
        if response.triple_clicked() {
            typing.cursor = CCursorRange::two(CCursor::new(0), CCursor::new(text.chars().count()));
        } else if response.double_clicked() {
            let word = word_about(&text, head);
            typing.cursor = CCursorRange::two(CCursor::new(word.start), CCursor::new(word.end));
        } else if down && !pressed && response.dragged() {
            typing.cursor.primary = CCursor::new(head);
            typing.moved = now;
        }
    }
    if !down {
        typing.pressing = false;
    }
    true
}

/// Up and Down by the lines as they are set, wrapped ones too (Shift chooses).
fn line_keys(ui: &egui::Ui, places: &Places, typing: &mut Typing) {
    for (key, by) in [(Key::ArrowUp, -1isize), (Key::ArrowDown, 1)] {
        for shift in [true, false] {
            let modifiers = if shift { Modifiers::SHIFT } else { Modifiers::NONE };
            if !ui.input_mut(|i| i.consume_key(modifiers, key)) {
                continue;
            }
            let head = typing.cursor.primary.index.0;
            let Some(&([a, b], line)) = places.carets.get(head) else { continue };
            let Some(to) = line.checked_add_signed(by) else {
                continue;
            };
            let mid = a.lerp(b, 0.5);
            let along = (b - a).rot90().normalized();
            let near = |i: &usize| (places.carets[*i].0[0].lerp(places.carets[*i].0[1], 0.5) - mid).dot(along).abs();
            let target = (0..places.carets.len()).filter(|&i| places.carets[i].1 == to).min_by(|x, y| near(x).total_cmp(&near(y)));
            // Past the first or last line: to the text's start or end.
            let target = target.unwrap_or(if by < 0 { 0 } else { places.carets.len() - 1 });
            typing.cursor.primary = CCursor::new(target);
            if !shift {
                typing.cursor.secondary = typing.cursor.primary;
            }
        }
    }
}

/// The text typed into, on the canvas: its keys taken, the letters chosen and
/// the caret drawn, and ended by a press or a wheel turned elsewhere.
pub fn show(ui: &mut egui::Ui, s: &mut State, viewer: Rect, painter: &egui::Painter, to_screen: &dyn Fn(f64, f64) -> Pos2) {
    if s.viewer.typing.is_none() {
        return;
    }
    let Some(li) = layer_of(s) else {
        finish(s);
        return;
    };
    let places = Places::of(s, li, to_screen);
    let ctx = ui.ctx().clone();
    let now = ui.input(|i| i.time);
    let mut text = s.scene.layers[li].text.to_string();
    let Some(typing) = s.viewer.typing.as_mut() else { return };
    let id = field_id(&typing.layer);
    let first = !typing.focused;
    if first {
        // The caret at the end, as the Qt editor opens.
        let end = CCursor::new(text.chars().count());
        typing.cursor = if typing.over { CCursorRange::two(CCursor::new(0), end) } else { CCursorRange::one(end) };
        typing.focused = true;
        typing.moved = now;
    }
    let mut done = ui.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::Enter) || i.consume_key(Modifiers::NONE, Key::Escape));
    // The keys go to it, but while a value of the bar by it is typed.
    // (Asked for once: each time it is, what an input method has half written is ended.)
    let keys = ctx.memory(|m| m.focused());
    if keys != Some(id) && (first || keys.is_none()) {
        ctx.memory_mut(|m| m.request_focus(id));
    }
    if let Some(places) = &places {
        line_keys(ui, places, typing);
    }
    let mut state = egui::text_edit::TextEditState::load(&ctx, id).unwrap_or_default();
    let length = text.chars().count();
    let clamped = |c: CCursor| CCursor::new(c.index.0.min(length));
    typing.cursor = CCursorRange { primary: clamped(typing.cursor.primary), secondary: clamped(typing.cursor.secondary), ..typing.cursor };
    state.cursor.set_char_range(Some(typing.cursor));
    state.store(&ctx, id);
    let mut unseen = ui.new_child(egui::UiBuilder::new().max_rect(Rect::from_min_size(Pos2::new(-100_000.0, -100_000.0), Vec2::new(90_000.0, 1_000.0))));
    let field = unseen.add(egui::TextEdit::multiline(&mut text).id(id).desired_width(80_000.0).lock_focus(true));
    if ctx.memory(|m| m.has_focus(id)) {
        if let Some(range) = egui::text_edit::TextEditState::load(&ctx, id).and_then(|state| state.cursor.char_range()) {
            if range.primary != typing.cursor.primary || range.secondary != typing.cursor.secondary {
                typing.moved = now;
            }
            typing.cursor = range;
        }
    } else if ctx.memory(|m| m.focused()).is_none() {
        // (A click on the canvas is one beside the box, which gives the keys up for it: a
        // keyboard on the screen would go and come.)
        ctx.memory_mut(|m| m.request_focus(id));
    }
    let sorted = typing.cursor.as_sorted_char_range();
    typing.chosen = (sorted.start != sorted.end).then(|| sorted.start.0..sorted.end.0);
    let (cursor, chosen, moved) = (typing.cursor, typing.chosen.clone(), typing.moved);
    if field.changed() {
        let l = Arc::make_mut(&mut s.scene.layers[li]);
        crate::richtext::retype(l, &text);
        edit::follow_text_name(l);
        s.mark();
        ctx.request_repaint();
    }
    let places = if field.changed() { Places::of(s, li, to_screen) } else { places };
    // The box is out of sight, and so asks for nothing itself: a keyboard on the screen, and an
    // input method, whose list goes to the caret.
    crate::touch::several_lines(&field);
    if ctx.memory(|m| m.owns_ime_events(id)) {
        let caret = places.as_ref().and_then(|p| p.carets.get(cursor.primary.index.0)).map(|&([a, b], _)| Rect::from_two_pos(a, b).expand(1.0));
        let at = caret.unwrap_or(viewer);
        ctx.output_mut(|o| o.ime = Some(egui::output::IMEOutput { purpose: egui::IMEPurpose::Normal, rect: at, cursor_rect: at, should_interrupt_composition: false }));
    }
    let mut bar = Rect::NOTHING;
    if let Some(places) = &places {
        let painter = painter.with_clip_rect(viewer);
        // The letters chosen lit, line by line.
        if let Some(chosen) = &chosen {
            for i in chosen.clone() {
                let (Some(&([a, b], line)), Some(&([c, d], next))) = (places.carets.get(i), places.carets.get(i + 1)) else { continue };
                if line == next {
                    painter.add(egui::Shape::convex_polygon(vec![a, c, d, b], Color32::from_rgba_unmultiplied(0x2D, 0x8C, 0xFF, 80), Stroke::NONE));
                }
            }
        }
        // The caret, blinking.
        if let Some(&([a, b], _)) = places.carets.get(cursor.primary.index.0) {
            if (now - moved).rem_euclid(1.06) < 0.53 {
                painter.line_segment([a, b], Stroke::new(3.0, Color32::from_black_alpha(140)));
                painter.line_segment([a, b], Stroke::new(1.4, Color32::WHITE));
            }
            ctx.request_repaint_after(std::time::Duration::from_secs_f64(0.53 - (now - moved).rem_euclid(0.53)));
        }
        // Letters chosen: their own bold, slant, colour and size, under the text.
        if chosen.is_some() {
            let below = places.corners.iter().fold(Pos2::new(f32::MAX, f32::MIN), |p, c| Pos2::new(p.x.min(c.x), p.y.max(c.y)));
            let shown = egui::Area::new(id.with("bar")).order(egui::Order::Foreground).fixed_pos(below + Vec2::new(0.0, 8.0)).show(&ctx, |ui| {
                egui::Frame::popup(ui.style()).show(ui, |ui| style_bar(ui, s, li, chosen.clone()));
            });
            bar = shown.response.rect;
        }
    }
    // A press or a wheel turned elsewhere ends it (the canvas's own presses
    // are pointer's).
    let (pressed, at, wheel) = ui.input(|i| (i.pointer.any_pressed(), i.pointer.interact_pos(), i.events.iter().any(|e| matches!(e, egui::Event::MouseWheel { .. }))));
    let over_bar = at.is_some_and(|p| bar.contains(p));
    if !first && !egui::Popup::is_any_open(&ctx) && !over_bar && (wheel || (pressed && !at.is_some_and(|p| viewer.contains(p)))) {
        done = true;
    }
    if done {
        finish(s);
        ctx.memory_mut(|m| m.surrender_focus(id));
    }
}

fn field_id(layer: &Wtf8) -> egui::Id {
    egui::Id::unique(("typing", layer.to_string()))
}

/// The keys typing takes from the menus, as After Effects takes them while a
/// text is edited (typeKeyWhileTyping): Alt+Right and Alt+Left tracking (20
/// thousandths, with Ctrl 100), Alt+Down and Alt+Up leading (2 pixels, with
/// Ctrl 10), Ctrl+Shift+L, C, R and J alignment, Ctrl+Shift+K All Capitals.
pub fn keys(ctx: &egui::Context, s: &mut State) {
    let Some(typing) = &s.viewer.typing else { return };
    if !ctx.memory(|m| m.has_focus(field_id(&typing.layer))) {
        return;
    }
    let mut due = Vec::new();
    ctx.input_mut(|i| {
        i.events.retain(|event| {
            let egui::Event::Key { key, pressed: true, repeat, modifiers, .. } = event else { return true };
            match type_key(*key, *modifiers) {
                Some((change, repeats)) => {
                    if repeats || !*repeat {
                        due.push(change);
                    }
                    false
                }
                None => true,
            }
        });
    });
    for change in due {
        crate::commands::change_type(s, change);
    }
}

/// What a key typed does to the type, and whether it repeats while held.
fn type_key(key: Key, m: Modifiers) -> Option<(TypeChange, bool)> {
    let alt = m.alt && !m.command && !m.shift;
    let ctrl_alt = m.alt && m.command && !m.shift;
    let ctrl_shift = m.command && m.shift && !m.alt;
    let by = |small: f64, large: f64| if ctrl_alt { large } else { small };
    Some(match key {
        Key::ArrowRight if alt || ctrl_alt => (TypeChange::Tracking(by(20.0, 100.0)), true),
        Key::ArrowLeft if alt || ctrl_alt => (TypeChange::Tracking(-by(20.0, 100.0)), true),
        Key::ArrowDown if alt || ctrl_alt => (TypeChange::Leading(by(2.0, 10.0)), true),
        Key::ArrowUp if alt || ctrl_alt => (TypeChange::Leading(-by(2.0, 10.0)), true),
        Key::L if ctrl_shift => (TypeChange::Align(0), false),
        Key::C if ctrl_shift => (TypeChange::Align(1), false),
        Key::R if ctrl_shift => (TypeChange::Align(2), false),
        Key::J if ctrl_shift => (TypeChange::Align(3), false),
        Key::K if ctrl_shift => (TypeChange::Capitals, false),
        _ => return None,
    })
}

/// The letters chosen given a style of their own -- bold or not, slanted or
/// not, a colour, a size -- as the letters picked in a text being typed are
/// styled.
fn style_bar(ui: &mut egui::Ui, s: &mut State, li: usize, chosen: Option<Range<usize>>) {
    type Change = Box<dyn Fn(&mut Style)>;
    let Some(range) = chosen else { return };
    let now = crate::richtext::style_at(&s.scene.layers[li], range.start);
    let mut change: Option<Change> = None;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        let bold = now.weight.unwrap_or(400) >= 600;
        if ui.selectable_label(bold, RichText::new("B").strong().size(13.0)).on_hover_text("Bold: the letters chosen").clicked() {
            change = Some(Box::new(move |st: &mut Style| st.weight = Some(if bold { 400 } else { 700 })));
        }
        let italic = now.italic.unwrap_or(false);
        if ui.selectable_label(italic, RichText::new("I").italics().size(13.0)).on_hover_text("Italic: the letters chosen").clicked() {
            change = Some(Box::new(move |st: &mut Style| st.italic = Some(!italic)));
        }
        let mut rgba = now.color.unwrap_or([1.0; 4]);
        if theme::colour_button(ui, &mut rgba, "Text Color", false).on_hover_text("Colour: the letters chosen").changed() {
            change = Some(Box::new(move |st: &mut Style| st.color = Some(rgba)));
        }
        let mut size = now.size.unwrap_or(40.0);
        if ui.add(egui::DragValue::new(&mut size).speed(0.5).range(1.0..=2000.0).max_decimals(1).suffix(" px")).on_hover_text("Size: the letters chosen").changed() {
            change = Some(Box::new(move |st: &mut Style| st.size = Some(size)));
        }
    });
    if let Some(change) = change {
        crate::richtext::restyle(Arc::make_mut(&mut s.scene.layers[li]), range.start, range.end, &*change);
        s.mark();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A new text layer says "Wavy-Flo"; typed into, the adding and the
    /// typing are a step each, and left as it was, only the adding.
    #[test]
    fn typed_into_a_new_layer() {
        let mut s = State::for_tests();
        start_new(&mut s, (100.0, 200.0));
        assert_eq!(s.scene.layers.len(), 1);
        assert_eq!(s.scene.layers[0].p[slot::POSITION_X].base, 100.0);
        assert_eq!(s.scene.layers[0].text.to_str(), "Wavy-Flo");
        finish(&mut s);
        assert_eq!(s.history.steps().0, 1);
        start(&mut s, 0);
        Arc::make_mut(&mut s.scene.layers[0]).text = Wtf8::from("Hello");
        finish(&mut s);
        assert_eq!(s.history.steps().0, 2);
        s.undo();
        assert_eq!(s.scene.layers[0].text.to_str(), "Wavy-Flo");
        s.undo();
        assert!(s.scene.layers.is_empty());
    }

    /// Typed on the canvas itself: the Type tool's click makes the layer, the
    /// keys type at its end, a press before its first letter moves the caret
    /// there, and a press beside it ends the typing.
    #[test]
    fn typed_on_the_canvas() {
        let mut s = State::for_tests();
        let mut window = crate::preview::Window(egui::Context::default(), 0.0);
        crate::preview::set_tool(&mut s, crate::preview::Tool::Text);
        window.click(&mut s, Pos2::new(500.0, 300.0));
        assert_eq!(s.scene.layers.len(), 1);
        assert!(s.viewer.typing.is_some());
        window.text(&mut s, "!");
        assert_eq!(s.scene.layers[0].text.to_str(), "Wavy-Flo!");
        // A press at the text's left edge: the caret before its first letter.
        let frame_at = s.scene.frame;
        let (corners, _) = s.renderer.as_mut().expect("drawn").text_carets(&s.scene, 0, frame_at).expect("text");
        let (w, h) = (f64::from(s.scene.width), f64::from(s.scene.height));
        // The plate is fitted in the viewer with 16 pixels round it.
        let screen_of = |p: (f64, f64)| {
            let room = Vec2::new(1000.0, 700.0 - 35.0);
            let mut size = room - Vec2::splat(32.0);
            if f64::from(size.x / size.y) > w / h {
                size.x = (f64::from(size.y) * w / h) as f32;
            } else {
                size.y = (f64::from(size.x) * h / w) as f32;
            }
            let plate = Rect::from_center_size(Pos2::new(room.x / 2.0, room.y / 2.0), size);
            Pos2::new(plate.left() + (p.0 / w) as f32 * size.x, plate.top() + (p.1 / h) as f32 * size.y)
        };
        let left = screen_of(((corners[0].0 + corners[3].0) / 2.0 + 1.0, (corners[0].1 + corners[3].1) / 2.0));
        window.click(&mut s, left);
        assert!(s.viewer.typing.is_some(), "a press on the text keeps typing");
        window.text(&mut s, "My ");
        assert_eq!(s.scene.layers[0].text.to_str(), "My Wavy-Flo!");
        // Beside it: done, the layer's name following the words.
        window.click(&mut s, Pos2::new(40.0, 40.0));
        assert!(s.viewer.typing.is_none());
        assert_eq!(s.scene.layers[0].name.to_str(), "My Wavy-Flo!");
    }

    /// On a phone a text that is added is written in at once, over what it says; on a computer
    /// it is a layer like all others.
    #[test]
    fn on_a_phone_a_new_text_is_written_in() {
        for phone in [true, false] {
            let mut s = State::for_tests();
            s.small = phone;
            let mut window = crate::preview::Window(egui::Context::default(), 0.0);
            window.text(&mut s, "");
            s.add("text");
            assert_eq!(s.viewer.typing.is_some(), phone);
            window.text(&mut s, "");
            window.text(&mut s, "Halo");
            assert_eq!(s.scene.layers[0].text.to_str(), if phone { "Halo" } else { "Wavy-Flo" });
            finish(&mut s);
            assert_eq!(s.history.steps().0, if phone { 2 } else { 1 });
            // One that was there before is written on where it ends, on a phone too.
            start(&mut s, 0);
            window.text(&mut s, "!");
            assert_eq!(s.scene.layers[0].text.to_str(), if phone { "Halo!" } else { "Wavy-Flo!" });
        }
    }

    /// A keyboard on the screen comes while a text is typed on the canvas, though the box that
    /// takes the keys is out of sight; an input method is let write to the end of a word, and
    /// what it is at ends as the caret is put elsewhere.
    #[test]
    fn what_is_typed_on_the_canvas_asks_for_a_keyboard() {
        let mut s = State::for_tests();
        let ctx = egui::Context::default();
        let mut time = 0.0;
        let mut pass = |s: &mut State, events: Vec<egui::Event>| {
            time += 1.0 / 30.0;
            let screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(1000.0, 700.0));
            let input = egui::RawInput { screen_rect: Some(screen), time: Some(time), events, ..Default::default() };
            let mut out = ctx.run_ui(input, |ui| crate::preview::show(ui, s));
            out.textures_delta.clear();
            out.platform_output.ime
        };
        pass(&mut s, Vec::new());
        start_new(&mut s, (960.0, 540.0));
        pass(&mut s, Vec::new());
        let ime = pass(&mut s, Vec::new()).expect("typed into");
        assert!(ime.cursor_rect.height() > 4.0 && ime.cursor_rect.width() < 4.0, "at the caret: {:?}", ime.cursor_rect);
        assert!(!ime.should_interrupt_composition);
        for half in ["\u{306B}", "\u{306B}\u{307B}"] {
            pass(&mut s, vec![egui::Event::Ime(egui::ImeEvent::Preedit { text: half.to_string(), active_range_chars: None })]);
            assert_eq!(s.scene.layers[0].text.to_str(), format!("Wavy-Flo{half}"));
        }
        pass(&mut s, vec![egui::Event::Ime(egui::ImeEvent::Commit("\u{65E5}\u{672C}".to_string()))]);
        assert_eq!(s.scene.layers[0].text.to_str(), "Wavy-Flo\u{65E5}\u{672C}");
        let at = ime.cursor_rect.center() - Vec2::new(12.0, 0.0);
        pass(&mut s, vec![egui::Event::PointerMoved(at)]);
        let button = |pressed| egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
        assert!(pass(&mut s, vec![button(true)]).is_some_and(|ime| ime.should_interrupt_composition));
        // Let go: not for one pass is the keyboard asked to go.
        assert!(pass(&mut s, vec![button(false)]).is_some());
        assert!(pass(&mut s, Vec::new()).is_some_and(|ime| !ime.should_interrupt_composition));
        assert!(s.viewer.typing.is_some());
        finish(&mut s);
        pass(&mut s, Vec::new());
        assert!(pass(&mut s, Vec::new()).is_none());
    }

    /// The word about a caret, for a double-click.
    #[test]
    fn words() {
        assert_eq!(word_about("Wavy-Flo rocks", 1), 0..4);
        assert_eq!(word_about("Wavy-Flo rocks", 4), 0..4);
        assert_eq!(word_about("Wavy-Flo rocks", 9), 9..14);
        assert_eq!(word_about("Wavy-Flo rocks", 14), 9..14);
        assert_eq!(word_about("a  b", 2), 2..3);
    }

    /// The type keys: on a text selected the whole of it, its styled letters
    /// too; while typing, the chosen letters for size and case, the layer for
    /// tracking and leading (changeType).
    #[test]
    fn type_keys() {
        let mut s = State::for_tests();
        start_new(&mut s, (100.0, 200.0));
        let l = Arc::make_mut(&mut s.scene.layers[0]);
        l.text = Wtf8::from("Wavy");
        l.font_size = 80.0;
        l.tracking = 0.0;
        crate::richtext::restyle(l, 0, 1, &|st| st.size = Some(50.0));
        finish(&mut s);

        crate::commands::type_step(&mut s, 0);
        let l = &s.scene.layers[0];
        assert_eq!((l.font_size, crate::richtext::style_at(l, 0).size, crate::richtext::style_at(l, 1).size), (82.0, Some(52.0), Some(82.0)));
        crate::commands::type_step(&mut s, 4);
        assert!((s.scene.layers[0].tracking - 82.0 * 0.02).abs() < 1e-9);
        crate::commands::type_step(&mut s, 13);
        assert_eq!((s.scene.layers[0].capitals, crate::richtext::style_at(&s.scene.layers[0], 0).capitals), (1, Some(1)));
        crate::commands::type_step(&mut s, 13);
        assert_eq!(s.scene.layers[0].capitals, 0);

        // Typing, with "av" chosen.
        start(&mut s, 0);
        s.viewer.typing.as_mut().expect("typing").chosen = Some(1..3);
        crate::commands::type_step(&mut s, 2);
        let l = &s.scene.layers[0];
        assert_eq!(l.font_size, 82.0);
        assert_eq!([0, 1, 2, 3].map(|k| crate::richtext::style_at(l, k).size), [Some(52.0), Some(92.0), Some(92.0), Some(82.0)]);
        let leading = s.scene.layers[0].leading;
        crate::commands::type_step(&mut s, 7);
        assert!((s.scene.layers[0].leading - (leading + 2.0 / 82.0)).abs() < 1e-6);

        let ctrl_alt = Modifiers::ALT | Modifiers::COMMAND;
        assert_eq!(type_key(Key::ArrowRight, Modifiers::ALT), Some((TypeChange::Tracking(20.0), true)));
        assert_eq!(type_key(Key::ArrowLeft, ctrl_alt), Some((TypeChange::Tracking(-100.0), true)));
        assert_eq!(type_key(Key::ArrowUp, ctrl_alt), Some((TypeChange::Leading(-10.0), true)));
        assert_eq!(type_key(Key::K, Modifiers::COMMAND | Modifiers::SHIFT), Some((TypeChange::Capitals, false)));
        assert_eq!(type_key(Key::ArrowRight, Modifiers::NONE), None);
    }
}
