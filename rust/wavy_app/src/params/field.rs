//! A line of text in a dark box with a hairline border (QLineEdit as the panels
//! style it). The words are the person's until the typing ends -- Enter, or the
//! focus gone, Qt's editingFinished -- when they are given back.

use std::hash::Hash;

use eframe::egui::{self, Align2, FontId, Frame, Margin, Rect, Response, RichText, Stroke, StrokeKind};

use crate::theme::{self, hex};

/// The field at `rect`, showing `kept`; `Some` with what it holds as the typing
/// ends, which may be `kept` still.
pub fn field(ui: &mut egui::Ui, rect: Rect, salt: impl Hash + std::fmt::Debug, kept: &str, hint: &str) -> Option<String> {
    let id = ui.scope_id().with(("params field", salt));
    let held: Option<String> = ui.data_mut(|d| d.get_temp(id));
    let typing = held.is_some();
    let mut typed = held.unwrap_or_else(|| kept.to_string());
    if theme::classic() {
        theme::field_box(ui.painter(), rect, typing);
    } else {
        ui.painter().rect(rect, 2.0, hex(0x161616), Stroke::new(1.0, hex(0x333333)), StrokeKind::Inside);
    }
    let edit = egui::TextEdit::singleline(&mut typed)
        .id(id)
        .font(FontId::proportional(11.0))
        .hint_text(RichText::new(hint).size(11.0))
        .frame(Frame::NONE.inner_margin(Margin { left: 9, right: 4, top: 0, bottom: 0 }))
        .desired_width(rect.width())
        .align(Align2::LEFT_CENTER);
    // A child of its own, so the lines after it are placed as before.
    let response: Response = ui.new_child(egui::UiBuilder::new().max_rect(rect).id_salt(id)).put(rect, edit);
    if response.has_focus() {
        ui.data_mut(|d| d.insert_temp(id, typed.clone()));
    } else {
        ui.data_mut(|d| d.remove::<String>(id));
    }
    // egui says the focus is lost for two frames; the words go back once.
    (typing && response.lost_focus()).then_some(typed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::params::testing::{button, moved, Bench};
    use eframe::egui::{Event, Key, Modifiers, Pos2, Vec2};

    #[test]
    fn typing_is_given_back_once_on_enter() {
        let at = Rect::from_min_size(Pos2::new(10.0, 10.0), Vec2::new(160.0, 19.0));
        let mut bench = Bench::new();
        let mut given: Vec<String> = Vec::new();
        let mut draw = |events: Vec<Event>| {
            bench.frame(events, |ui| {
                if let Some(text) = field(ui, at, "typed", "ab", "hint") {
                    given.push(text);
                }
            });
        };
        draw(vec![]);
        draw(vec![moved(20.0, 20.0), button(20.0, 20.0, true)]);
        draw(vec![button(20.0, 20.0, false)]);
        draw(vec![Event::Key { key: Key::End, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE }]);
        draw(vec![Event::Text("c".into())]);
        draw(vec![]);
        draw(vec![Event::Key { key: Key::Enter, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE }]);
        draw(vec![]);
        assert_eq!(given, ["abc"]);
    }
}
