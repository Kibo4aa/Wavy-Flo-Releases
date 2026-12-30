//! Layer > Furigana from Readings (furiganaCore, furiganaDialog): the readings
//! written into the selected text layers -- `{base|reading}`, `base《reading》`
//! right after kanji, `|base《reading》`, or `kanji(reading)` in kana -- taken
//! out of the text and set above their words: each a small text layer in the
//! text's style, a share of its letters' size and a gap of that away, a child
//! of the text that follows it wherever it goes. One undo step.
//!
//! The reading of the markup is wavy_core::furigana; where the letters stand
//! comes from the renderer's text layout. Text formatted letter by letter
//! (rich text) and vertical text -- which the renderer does not lay out -- are
//! left out for now.

use crate::modal::ShowModal as _;
use std::sync::Arc;

use eframe::egui::{self, RichText};
use wavy_core::edit;
use wavy_core::furigana::reading_markup_of;
use wavy_core::project::{new_id, slot, Layer, Property, Wtf8, MAX_LAYERS_PER_COMPOSITION};
use wavy_render::raster::qround;

use crate::app::State;
use crate::theme;

/// What the dialog was asked last: the size as a share of the letters below,
/// and the gap as a share of that size.
pub const FIRST_ASKED: (f64, f64) = (50.0, 10.0);

/// Whether Text Along Path is setting the letters of this layer on its path.
fn along_a_path(l: &Layer) -> bool {
    l.applied_effects.bool_or("Text Along Path", false) && !l.hidden_effects.bool_or("Text Along Path", false)
}

/// furiganaCore: the readings of `layers`' texts set; how many were.
pub fn core(s: &mut State, layers: &[usize], size_percent: f64, gap_percent: f64) -> usize {
    struct Plan {
        index: usize,
        clean: Layer,
        readings: Vec<Layer>,
    }
    let mut plans: Vec<Plan> = Vec::new();
    let mut why = String::new();
    let mut count = 0;
    let share = size_percent.clamp(10.0, 200.0) / 100.0;
    let mut chosen = layers.to_vec();
    chosen.sort_unstable();
    chosen.dedup();
    for index in chosen {
        let Some(l) = s.scene.layers.get(index).map(|l| (**l).clone()) else { continue };
        if &*l.kind.to_str() != "text" {
            continue;
        }
        let name = l.name.to_string();
        if l.locked {
            why = format!("{name} is locked.");
            continue;
        }
        if along_a_path(&l) {
            why = "Text Along Path sets these letters on its path: turn it off to give the text furigana.".into();
            continue;
        }
        if !l.extra.text("textExpression").to_str().trim().is_empty() {
            why = format!("{name}'s text comes from a Source Text expression: the readings go into the text itself.");
            continue;
        }
        if !l.rich_html.is_empty() {
            why = format!("{name} is formatted letter by letter: furigana for such text is not in the Rust version yet.");
            continue;
        }
        let markup = reading_markup_of(&l.text.utf16());
        if markup.readings.is_empty() {
            why = "Write each reading into the text after its word first: {word|reading}, or the reading in double angle brackets or in brackets right after the kanji.".into();
            continue;
        }
        // The readings taken out.
        let mut clean = l.clone();
        clean.text = Wtf8::from_utf16(&markup.text);
        edit::follow_text_name(&mut clean);
        // Where the letters stand now, in the text layer's own coordinates.
        let renderer = s.renderer_ready();
        let letters = renderer.text_ranges(&clean, 2);
        let lines = renderer.text_ranges(&clean, 0);
        let letter_size = f64::from(qround(clean.font_size).max(1));
        let mut readings = Vec::new();
        for r in &markup.readings {
            let word = letters.iter().filter(|p| p.from < r.to && p.to > r.from).map(|p| p.ink).reduce(|a, b| a.united(&b));
            let Some(word) = word else { continue };
            let line = lines.iter().find(|p| p.from <= r.from && r.from < p.to).map_or(word, |p| p.ink);
            let mut ruby = clean.clone();
            ruby.id = new_id();
            ruby.text = Wtf8::from(r.reading.as_str());
            ruby.rich_html = Wtf8::new();
            ruby.paragraph_width = 0.0;
            ruby.font_size = (letter_size * share).max(1.0);
            ruby.tracking *= share;
            ruby.stroke_width *= share;
            for stroke in &mut ruby.text_strokes {
                stroke.width *= share;
            }
            ruby.name = Wtf8::from(format!("{} (furigana)", r.reading));
            ruby.named_by_hand = true;
            // A child of its text with no move of its own: it stands in the
            // text's coordinates and goes wherever the text goes. Opacity,
            // effects, animation and time stay the text's.
            ruby.parent_id = clean.id.clone();
            ruby.parent_bind = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];
            ruby.parent_bind_3d = [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0];
            ruby.parent_bind_3d_general = false;
            ruby.extra.remove("autoOrient");
            ruby.main_anchor_x = 0.0;
            ruby.main_anchor_y = 0.0;
            ruby.main_x = 0.0;
            ruby.main_y = 0.0;
            ruby.main_z = 0.0;
            ruby.main_scale_x = 1.0;
            ruby.main_scale_y = 1.0;
            ruby.main_rotation = 0.0;
            for place in [slot::POSITION_X, slot::POSITION_Y, slot::POSITION_Z, slot::SCALE_X, slot::SCALE_Y, slot::SCALE_Z, slot::ROTATION, slot::ROTATION_X, slot::ROTATION_Y, slot::ANCHOR_X, slot::ANCHOR_Y, slot::ANCHOR_Z] {
                ruby.p[place] = Property::with_base(if matches!(place, slot::SCALE_X | slot::SCALE_Y | slot::SCALE_Z) { 1.0 } else { 0.0 });
            }
            let own: Vec<Wtf8> = ruby.additional_transforms.iter().map(|t| t.id.clone()).collect();
            for id in &own {
                edit::remove_additional_transform(&mut ruby, id);
            }
            ruby.masks.clear();
            let curves: Vec<Wtf8> = ruby.extra_curve_ids.iter().filter(|id| id.as_bytes().starts_with(b"Mask/")).cloned().collect();
            for id in &curves {
                ruby.remove_extra(id);
            }
            let Some(ink) = s.renderer_ready().letters_box(&ruby) else { continue };
            // Above its word, the bottom of its letters a gap over the top of
            // the line; in a column, to its right, a gap past the column.
            let gap = letter_size * gap_percent.clamp(0.0, 200.0) / 100.0;
            let column = clean.extra.bool_or("vertical", false) && !wavy_render::text_along_path(&clean);
            let anchor = if column { (ink.x, ink.center().1) } else { (ink.center().0, ink.bottom()) };
            let place = if column { (line.right() + gap, word.center().1) } else { (word.center().0, line.y - gap) };
            ruby.p[slot::ANCHOR_X].base = anchor.0;
            ruby.p[slot::ANCHOR_Y].base = anchor.1;
            ruby.p[slot::POSITION_X].base = place.0;
            ruby.p[slot::POSITION_Y].base = place.1;
            readings.push(ruby);
        }
        if readings.is_empty() {
            why = format!("The words in {name} that have readings draw nothing to set them over.");
            continue;
        }
        count += readings.len();
        plans.push(Plan { index, clean, readings });
    }
    if plans.is_empty() {
        s.status = if why.is_empty() { "Select a text layer with readings written into it.".into() } else { why };
        return 0;
    }
    if s.scene.layers.len() + count > MAX_LAYERS_PER_COMPOSITION {
        s.status = format!("That would make {} layers, more than a Main can carry.", s.scene.layers.len() + count);
        return 0;
    }
    s.history.checkpoint(&s.scene);
    // From the lowest text up, so the places of those still to come hold; the
    // readings go in just above their text, the first on top.
    plans.sort_by(|a, b| b.index.cmp(&a.index));
    let mut made = Vec::new();
    for plan in plans {
        made.push(plan.clean.id.clone());
        s.scene.layers[plan.index] = Arc::new(plan.clean);
        for (k, ruby) in plan.readings.into_iter().enumerate() {
            made.push(ruby.id.clone());
            s.scene.layers.insert(plan.index + k, Arc::new(ruby));
        }
    }
    s.select_ids(&made);
    s.mark();
    count
}

/// Layer > Furigana from Readings: asks the size and the gap.
pub fn open(s: &mut State) {
    let any_text = s.targets().iter().any(|&i| s.scene.layers.get(i).is_some_and(|l| &*l.kind.to_str() == "text"));
    if !any_text {
        s.status = "Select a text layer with readings written into it.".into();
        return;
    }
    s.dialogs.furigana = Some(s.dialogs.furigana_kept.unwrap_or(FIRST_ASKED));
}

/// furiganaDialog.
pub fn show(ctx: &egui::Context, s: &mut State) {
    let Some((mut size, mut gap)) = s.dialogs.furigana.take() else { return };
    let mut open = true;
    let mut answer = None;
    egui::Window::new("Furigana from Readings").collapsible(false).resizable(false).open(&mut open).show_modal(ctx, |ui| {
        ui.set_max_width(420.0);
        ui.label("Write each reading into the text after its word: \u{6F22}\u{5B57}\u{300A}\u{304B}\u{3093}\u{3058}\u{300B}, {\u{6F22}\u{5B57}|\u{304B}\u{3093}\u{3058}}, \u{FF5C}\u{6F22}\u{5B57}\u{300A}\u{304B}\u{3093}\u{3058}\u{300B} or \u{6F22}\u{5B57}(\u{304B}\u{3093}\u{3058}). The readings leave the text and stand over their words, each a small text layer that goes wherever its text goes.");
        egui::Grid::new("furigana").num_columns(2).show(ui, |ui| {
            ui.label("Size, of the letters below");
            ui.add(crate::params::DialogNumber::new(&mut size).range(20.0..=100.0).max_decimals(0).suffix(" %"));
            ui.end_row();
            ui.label("Gap, of the letters' size");
            ui.add(crate::params::DialogNumber::new(&mut gap).range(0.0..=100.0).max_decimals(0).suffix(" %"));
            ui.end_row();
        });
        ui.label(RichText::new("Each reading keeps the text's font, colours, strokes, effects and animation, at its own size. One undo step takes them all back.").color(theme::QUIET()));
        if let Some(ok) = crate::modal::ok_cancel_plain(ui, "OK") {
            answer = Some(ok);
        }
    });
    match answer {
        Some(true) => {
            s.dialogs.furigana_kept = Some((size.round(), gap.round()));
            let targets = s.targets();
            let set = core(s, &targets, size.round(), gap.round());
            if set > 0 {
                s.status = format!("{set} {} over the words now, each a small text layer that follows its text.", if set == 1 { "reading stands" } else { "readings stand" });
            }
        }
        Some(false) => {}
        None if open => s.dialogs.furigana = Some((size, gap)),
        None => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state(text: &str) -> State {
        let mut s = State::for_tests();
        s.change(|scene| {
            scene.width = 400;
            scene.height = 200;
            scene.layers.clear();
        });
        s.change(|scene| {
            wavy_core::edit::add_layer(scene, "text", &Wtf8::new());
        });
        s.change(|scene| {
            let l = Arc::make_mut(&mut scene.layers[0]);
            l.text = Wtf8::from(text);
            l.font_size = 60.0;
        });
        s.select_ids(&[s.scene.layers[0].id.clone()]);
        s
    }

    #[test]
    fn a_reading_leaves_the_text_and_stands_over_its_word_as_a_child() {
        // Roman letters stand in for a word with a reading: the markup does not care what the letters are,
        // only that what the reading is written after is a run of kanji, so the braces form is used.
        let mut s = state("{WORD|read}ing here");
        let steps = s.history.steps().0;
        let set = core(&mut s, &[0], 50.0, 10.0);
        assert_eq!(set, 1, "{}", s.status);
        assert_eq!(s.scene.layers.len(), 2);
        assert_eq!(s.history.steps().0, steps + 1, "one undo step");
        // The reading is on top, a child of the text, which has the reading taken out.
        let (ruby, text) = ((*s.scene.layers[0]).clone(), (*s.scene.layers[1]).clone());
        assert_eq!(ruby.text.to_string(), "read");
        assert_eq!(text.text.to_string(), "WORDing here");
        assert_eq!(ruby.parent_id, text.id);
        assert_eq!(ruby.name.to_string(), "read (furigana)");
        assert!((ruby.font_size - 30.0).abs() < 1e-9, "half the size: {}", ruby.font_size);
        // Over the text's top, in its own coordinates: its anchor is at the bottom of its letters,
        // and it stands above the text's ink (y grows downward).
        let top = s.renderer_ready().letters_box(&text).map(|b| b.y).unwrap();
        assert!(ruby.p[slot::POSITION_Y].base < top, "{} over {top}", ruby.p[slot::POSITION_Y].base);
        // Both are selected, the reading first (the lead).
        assert_eq!(s.picked.len(), 2);
        s.undo();
        assert_eq!(s.scene.layers.len(), 1);
        assert_eq!(s.scene.layers[0].text.to_string(), "{WORD|read}ing here");
    }

    #[test]
    fn the_dialog_opens_asks_and_draws() {
        let mut s = state("{WORD|read}");
        open(&mut s);
        assert_eq!(s.dialogs.furigana, Some(FIRST_ASKED));
        let ctx = egui::Context::default();
        for _ in 0..3 {
            let mut out = ctx.run_ui(egui::RawInput::default(), |ui| show(ui.ctx(), &mut s));
            out.textures_delta.clear();
        }
        assert!(s.dialogs.furigana.is_some(), "still open");
        // No text selected: no dialog, and it says what to do.
        let mut s = State::for_tests();
        open(&mut s);
        assert!(s.dialogs.furigana.is_none());
        assert_eq!(s.status, "Select a text layer with readings written into it.");
    }

    #[test]
    fn nothing_to_set_says_why() {
        let mut s = state("no readings here");
        assert_eq!(core(&mut s, &[0], 50.0, 10.0), 0);
        assert!(s.status.starts_with("Write each reading into the text"), "{}", s.status);
        let mut s = state("{WORD|read}");
        s.change(|scene| Arc::make_mut(&mut scene.layers[0]).locked = true);
        assert_eq!(core(&mut s, &[0], 50.0, 10.0), 0);
        assert!(s.status.ends_with("is locked."), "{}", s.status);
    }
}
