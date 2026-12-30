//! The Character panel (main.cpp's characterCompact, in the Text Setting
//! drawer): font and style, fill and stroke, the letters' switches and
//! features, paragraph alignment, size, leading, tracking, the strokes,
//! Background & Texture and Paragraph Spacing. Built of the parameter kit
//! (params).

use std::sync::Arc;

use eframe::egui::{self, Align2, Color32, FontId, Rect, RichText, Sense, Stroke, StrokeKind, Vec2};
use wavy_core::project::frame::Frames;
use wavy_core::project::{Color, Json, Layer, Object, TextStroke, Wtf8};
use wavy_render::rich::Setting;

use crate::app::State;
use crate::params::{self, marks, paragraph, rows, space, ComboLook, Num, SwatchFrame};
use crate::theme::{self, hex};

/// The panel's width there: 244 px less its margins.
const WIDTH: f32 = 228.0;
const SWATCH: SwatchFrame = SwatchFrame { edge: 0x5A6072, lit: 0x2D8CFF, round: 2.0, width: 1.0 };
/// The background colour's: a wide dark rim.
const BACKDROP_SWATCH: SwatchFrame = SwatchFrame { edge: 0x3C3C48, lit: 0x5A6072, round: 2.0, width: 3.0 };
/// The colours of strokes as they are added, one after another.
const STROKE_COLOURS: [&str; 4] = ["#484c58", "#e53b44", "#2f7df4", "#ffffff"];

pub fn panel(ui: &mut egui::Ui, s: &mut State) {
    let li = s.chosen.filter(|&c| c < s.scene.layers.len() && s.scene.layers[c].kind == "text");
    if let Some(li) = li {
        adopt_stroke(s, li);
    }
    egui::Frame::new().inner_margin(egui::Margin { left: 8, right: 8, top: 18, bottom: 4 }).show(ui, |ui| {
        ui.set_width(ui.available_width().min(WIDTH));
        ui.spacing_mut().item_spacing = Vec2::new(space::GAP, space::ROW_GAP);
        // With no text layer chosen the panel is there, greyed.
        if li.is_none() {
            ui.disable();
        }
        let l = li.map_or_else(|| Arc::new(Layer::new()), |i| s.scene.layers[i].clone());
        faces(ui, s, li, &l);
        switches(ui, s, li, &l);
        alignment(ui, s, li, &l);
        values(ui, s, li, &l);
        strokes(ui, s, li, &l);
        dress_fold(ui, s, li, &l);
        paragraph_fold(ui, s, li, &l);
    });
}

/// A stroke width kept the old way (strokeWidth) is a Character stroke here
/// (syncTextStrokeUi): the same drawing, no step of its own. The Timeline's
/// bar asks it too, so its stroke is this one with the panel shut.
pub(crate) fn adopt_stroke(s: &mut State, li: usize) {
    let l = &s.scene.layers[li];
    if l.text_strokes.is_empty() && l.stroke_width > 0.0 {
        let l = Arc::make_mut(&mut s.scene.layers[li]);
        l.text_strokes.push(TextStroke { width: l.stroke_width, color: l.stroke_color, mode: l.stroke_mode, join: 0 });
    }
}

/// What `add` draws in `at`, greyed when not `on`.
fn within<R>(ui: &mut egui::Ui, name: &str, at: Rect, on: bool, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    let layout = egui::Layout::left_to_right(egui::Align::Center);
    let mut inside = ui.new_child(egui::UiBuilder::new().max_rect(at).layout(layout).id_salt(("character", name)));
    if !on {
        inside.disable();
    }
    add(&mut inside)
}

fn colour32(c: Color) -> Color32 {
    let [r, g, b, _] = c.rgba_f().map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8);
    Color32::from_rgb(r, g, b)
}

// ---- Font, style, fill and stroke -------------------------------------------------

fn faces(ui: &mut egui::Ui, s: &mut State, li: Option<usize>, l: &Layer) {
    let top = space::row(ui, 52.0);
    let font = Rect::from_min_size(top.min, Vec2::new(176.0, 24.0));
    let style = font.translate(Vec2::new(0.0, 28.0));
    match li {
        Some(li) => within(ui, "faces", top, true, |ui| {
            // The font box as characterCompact frames it.
            let v = ui.visuals_mut();
            v.extreme_bg_color = hex(0x18191E);
            v.widgets.inactive.bg_stroke = Stroke::new(1.0, hex(0x2B2E38));
            v.widgets.hovered.bg_stroke = Stroke::new(1.0, hex(0x383D4C));
            v.selection.stroke = Stroke::new(1.0, hex(0x2D8CFF));
            crate::fontpick::field(ui, s, li, font);
            crate::fontpick::style_field(ui, s, li, style);
        }),
        None => {
            for at in [font, style] {
                ui.painter().rect(at, 3.0, hex(0x18191E), Stroke::new(1.0, hex(0x2B2E38)), StrokeKind::Inside);
            }
        }
    }
    let area = Rect::from_min_size(egui::pos2(top.right() - 46.0, top.top() + 1.0), Vec2::new(46.0, 50.0));
    swatches(ui, s, li, l, area);
}

/// Fill over stroke (the one clicked last lying on top) and the swap mark.
fn swatches(ui: &mut egui::Ui, s: &mut State, li: Option<usize>, l: &Layer, area: Rect) {
    let fill_at = Rect::from_min_size(area.min + Vec2::new(4.0, 6.0), Vec2::splat(22.0));
    let stroke_at = Rect::from_min_size(area.min + Vec2::new(16.0, 20.0), Vec2::splat(22.0));
    let key = egui::Id::unique("character swatch on top");
    let stroke_on_top = ui.data(|d| d.get_temp::<bool>(key)).unwrap_or(false);
    let at = selected(ui, l);
    for stroke in if stroke_on_top { [false, true] } else { [true, false] } {
        let clicked = if !stroke {
            let mut rgba = l.color.rgba_f();
            let (e, r) = params::swatch_at(ui, fill_at, "text fill", &mut rgba, "Text fill color", SWATCH, ("Text Color", false));
            if let Some(li) = li {
                params::apply(s, e, |s| {
                    let l = Arc::make_mut(&mut s.scene.layers[li]);
                    l.color = crate::properties::to_colour(rgba);
                    crate::richtext::whole_changed(l, &[Setting::Color]);
                });
            }
            r.clicked()
        } else if let Some(t) = l.text_strokes.get(at) {
            let mut rgba = t.color.rgba_f();
            let (e, r) = params::swatch_at(ui, stroke_at, "text stroke", &mut rgba, "Stroke color", SWATCH, ("Stroke Color", false));
            if let Some(li) = li {
                params::apply(s, e, |s| {
                    let l = Arc::make_mut(&mut s.scene.layers[li]);
                    if let Some(t) = l.text_strokes.get_mut(at) {
                        t.color = crate::properties::to_colour(rgba);
                    }
                    l.sync_legacy_text_stroke();
                });
            }
            r.clicked()
        } else {
            ui.painter().rect(stroke_at, 2.0, hex(0x22242B), Stroke::new(1.0, hex(0x5A6072)), StrokeKind::Inside);
            false
        };
        if clicked {
            ui.data_mut(|d| d.insert_temp(key, stroke));
        }
    }
    let swap = Rect::from_min_size(area.min + Vec2::new(28.0, 0.0), Vec2::splat(16.0));
    let r = ui.interact(swap, ui.scope_id().with("swap text colours"), Sense::click());
    let ink = hex(if ui.is_enabled() && r.hovered() { 0xFFFFFF } else { 0x8A90A4 });
    ui.painter().text(swap.center(), Align2::CENTER_CENTER, "\u{21C4}", FontId::proportional(11.0), ink);
    if r.on_hover_text("Swap Fill and Stroke colors").clicked() {
        if let Some(li) = li {
            s.change(|scene| swap_colours(Arc::make_mut(&mut scene.layers[li])));
        }
    }
}

/// Fill and the first stroke's colour changed over; a text with no stroke
/// gets one 4 px wide in the fill's colour.
fn swap_colours(l: &mut Layer) {
    match l.text_strokes.first_mut() {
        Some(first) => {
            std::mem::swap(&mut l.color, &mut first.color);
            crate::richtext::whole_changed(l, &[Setting::Color]);
        }
        None => l.text_strokes.push(TextStroke { width: 4.0, color: l.color, mode: 1, join: 0 }),
    }
    l.sync_legacy_text_stroke();
}

// ---- The letters' switches ----------------------------------------------------------

fn switches(ui: &mut egui::Ui, s: &mut State, li: Option<usize>, l: &Layer) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = space::BUTTON_GAP;
        // Faux bold and italic belong to the whole layer, drawn into its letters.
        let faux = [
            (l.faux_bold, "Faux Bold: thicker letters, over any style", "B", theme::bold(12.0), false),
            (l.faux_italic, "Faux Italic: slanted letters, over any style", "I", FontId::proportional(12.0), true),
        ];
        for (k, (on, tip, text, font, italic)) in faux.into_iter().enumerate() {
            if marks::button(ui, on, tip, |p, r, ink| marks::letters(p, r, ink, text, font, italic)).clicked() {
                if let Some(li) = li {
                    s.change(|scene| {
                        let l = Arc::make_mut(&mut scene.layers[li]);
                        if k == 0 {
                            l.faux_bold = !on;
                        } else {
                            l.faux_italic = !on;
                        }
                    });
                }
            }
        }
        marks::divider(ui);
        // One case at a time; chosen again, the letters as typed.
        for (k, tip) in [(1, "All Caps"), (2, "Small Caps"), (3, "All Lowercase")] {
            let on = l.capitals == k;
            let clicked = marks::button(ui, on, tip, |p, r, ink| match k {
                1 => marks::letters(p, r, ink, "AA", theme::bold(10.0), false),
                2 => marks::small_caps(p, r, ink),
                _ => marks::letters(p, r, ink, "aa", theme::bold(11.0), false),
            })
            .clicked();
            if clicked {
                if let Some(li) = li {
                    s.change(|scene| Arc::make_mut(&mut scene.layers[li]).capitals = if on { 0 } else { k });
                }
            }
        }
        marks::divider(ui);
        features_button(ui, s, l);
    });
}

/// Font Features: the font's own forms, from a menu; the button filled while
/// the text has any.
fn features_button(ui: &mut egui::Ui, s: &mut State, l: &Layer) {
    let have = l.extra.text("fontFeatures").to_str().into_owned();
    let plain = l.extra.bool_or("plainEmoji", false);
    let button = marks::button(ui, !have.is_empty() || plain, "Font Features: the font's own digits, joined letters, alternates and kana widths, and the colors of emoji", |p, r, ink| marks::letters(p, r, ink, "fi", FontId::proportional(12.0), true));
    egui::Popup::menu(&button).show(|ui| {
        let item = |ui: &mut egui::Ui, s: &mut State, label: &str, tag: &str, tip: &str| {
            let mut on = feature_on(&have, tag);
            if ui.checkbox(&mut on, label).on_hover_text(tip).clicked() {
                change_features(s, |f| features_with(f, tag, on));
            }
        };
        let section = |ui: &mut egui::Ui, name: &str| {
            ui.label(RichText::new(name).size(10.0).color(theme::QUIET()));
        };
        section(ui, "Letters");
        item(ui, s, "Joined Letters", "liga", "Letters the font joins into one, as fi and fl (on unless turned off)");
        item(ui, s, "Letters Fitted Together", "calt", "Letters that change to fit those beside them (on unless turned off)");
        item(ui, s, "Kerning", "kern", "The font's own spacing between pairs of letters (on unless turned off)");
        item(ui, s, "More Joined Letters", "dlig", "Joined letters kept for display, as ct and st");
        item(ui, s, "Alternate Letters", "salt", "The font's other drawing of its letters");
        item(ui, s, "Swashes", "swsh", "Letters with flourishes");
        item(ui, s, "Titling Letters", "titl", "Capitals drawn for large titles");
        item(ui, s, "Punctuation for Capitals", "case", "Brackets, dashes and the like raised to sit with capitals");
        ui.menu_button("Stylistic Sets", |ui| {
            for set in 1..=20 {
                item(ui, s, &format!("Set {set}"), &format!("ss{set:02}"), "One of the font's own sets of alternate letters");
            }
        });
        section(ui, "Digits");
        item(ui, s, "Even-Width Digits", "tnum", "Every digit as wide as the others, so changing numbers stand still");
        item(ui, s, "Proportional Digits", "pnum", "Each digit only as wide as itself");
        item(ui, s, "Old-Style Digits", "onum", "Digits that rise and fall as lowercase letters do");
        item(ui, s, "Lining Digits", "lnum", "Digits as tall as capitals");
        item(ui, s, "Slashed Zero", "zero", "A zero with a slash through it, apart from the letter O");
        item(ui, s, "Fractions", "frac", "Numbers either side of a slash made into a fraction");
        item(ui, s, "Ordinals", "ordn", "Raised letters after numbers, as in 1st and 2nd");
        item(ui, s, "Superscript", "sups", "Raised small letters and digits");
        item(ui, s, "Subscript", "subs", "Lowered small letters and digits");
        section(ui, "Japanese");
        item(ui, s, "Proportional Kana", "palt", "Kana and punctuation set by their own widths, closer together (across; vertical text keeps em squares)");
        item(ui, s, "Half-Width Forms", "hwid", "Letters in their half-width forms");
        item(ui, s, "Full-Width Forms", "fwid", "Letters in their full-width forms");
        section(ui, "Emoji");
        let mut on = plain;
        if ui.checkbox(&mut on, "Emoji in the Text's Color").on_hover_text("Emoji drawn as one shape in the color of the text, instead of in their own colors").clicked() {
            color_emoji(s, !on);
        }
        ui.separator();
        if ui.add_enabled(!have.is_empty(), egui::Button::new("Clear Features")).clicked() {
            change_features(s, |_| String::new());
        }
    });
}

/// The selected texts' emoji in their own colours, or all in the text's.
fn color_emoji(s: &mut State, own: bool) {
    let texts: Vec<usize> = s.targets().into_iter().filter(|&li| s.scene.layers[li].kind == "text").collect();
    if texts.is_empty() {
        return;
    }
    s.change(|scene| {
        for li in texts {
            let l = Arc::make_mut(&mut scene.layers[li]);
            if own {
                l.extra.remove("plainEmoji");
            } else {
                l.extra.insert("plainEmoji", Json::Bool(true));
            }
        }
    });
}

/// The selected texts' features changed alike, in one step.
fn change_features(s: &mut State, change: impl Fn(&str) -> String) {
    let mut changed = Vec::new();
    for li in s.targets() {
        let l = &s.scene.layers[li];
        if l.kind != "text" {
            continue;
        }
        let now = l.extra.text("fontFeatures").to_str().into_owned();
        let next = change(&now);
        if next != now {
            changed.push((li, next));
        }
    }
    if changed.is_empty() {
        return;
    }
    s.change(|scene| {
        for (li, next) in changed {
            let l = Arc::make_mut(&mut scene.layers[li]);
            if next.is_empty() {
                l.extra.remove("fontFeatures");
            } else {
                l.extra.insert("fontFeatures", Json::String(Wtf8::from(next.as_str())));
            }
        }
    });
}

/// What the shaper turns on of itself for every font: listed only when off.
const ON_BY_DEFAULT: [&str; 10] = ["liga", "clig", "calt", "kern", "rlig", "ccmp", "locl", "mark", "mkmk", "rclt"];
/// Features of which one at a time.
const PAIRS: [[&str; 2]; 4] = [["tnum", "pnum"], ["onum", "lnum"], ["hwid", "fwid"], ["sups", "subs"]];

fn is_tag(tag: &str) -> bool {
    tag.len() == 4 && tag.bytes().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
}

/// The list in its one form (textFeaturesCleaned): each tag once, the last
/// said winning, and only what differs from the font as it is.
fn features_cleaned(features: &str) -> String {
    let mut kept: Vec<&str> = Vec::new();
    for word in features.split(' ').filter(|w| !w.is_empty()) {
        let (tag, off) = word.strip_prefix('-').map_or((word, false), |t| (t, true));
        if !is_tag(tag) {
            continue;
        }
        kept.retain(|&k| k != tag && k.strip_prefix('-') != Some(tag));
        if off == ON_BY_DEFAULT.contains(&tag) {
            kept.push(word);
        }
    }
    let spare = kept.len().saturating_sub(64);
    kept.drain(..spare);
    kept.join(" ")
}

/// `features` with `tag` turned on or off (textFeaturesWith).
fn features_with(features: &str, tag: &str, on: bool) -> String {
    let mut list = features.to_owned();
    if is_tag(tag) {
        list.push(' ');
        if !on {
            list.push('-');
        }
        list.push_str(tag);
        if on {
            for pair in PAIRS {
                for side in 0..2 {
                    if pair[side] == tag {
                        list.push_str(" -");
                        list.push_str(pair[1 - side]);
                    }
                }
            }
        }
    }
    features_cleaned(&list)
}

/// Whether `tag` is in force with `features` (textFeatureOn).
fn feature_on(features: &str, tag: &str) -> bool {
    let cleaned = features_cleaned(features);
    let mut words = cleaned.split(' ');
    if words.clone().any(|w| w == tag) {
        return true;
    }
    !words.any(|w| w.strip_prefix('-') == Some(tag)) && ON_BY_DEFAULT.contains(&tag)
}

// ---- Alignment ------------------------------------------------------------------------

fn alignment(ui: &mut egui::Ui, s: &mut State, li: Option<usize>, l: &Layer) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = space::BUTTON_GAP;
        if let (Some(k), Some(li)) = (paragraph::align(ui, l.align), li) {
            set_align(s, li, k);
        }
        marks::divider(ui);
        let column = l.extra.bool_or("vertical", false);
        if marks::button(ui, column, "Vertical Text: lines run down in columns, right to left", marks::columns).clicked() && li.is_some() {
            crate::layertools::convert_direction(s, !column);
        }
    });
}

/// Alignment `k`; justified text needs a box, as wide as the text is now.
fn set_align(s: &mut State, li: usize, k: i32) {
    let l = &s.scene.layers[li];
    let boxless = k == 3 && l.paragraph_width <= 0.0;
    if l.align == k && !boxless {
        return;
    }
    let column = l.extra.bool_or("vertical", false) && !wavy_render::text_along_path(l);
    let width = boxless.then(|| {
        let scene = s.scene.clone();
        let bounds = s.renderer_ready().bounds(&scene, li, scene.frame);
        // A column's box runs down the frame.
        if column {
            f64::from(scene.height).min(bounds.h.max(100.0))
        } else {
            f64::from(scene.width).min(bounds.w.max(100.0))
        }
    });
    s.change(|scene| {
        let l = Arc::make_mut(&mut scene.layers[li]);
        l.align = k;
        if let Some(width) = width {
            l.paragraph_width = width;
        }
    });
}

// ---- Size, leading, tracking and stroke width -------------------------------------

fn values(ui: &mut egui::Ui, s: &mut State, li: Option<usize>, l: &Layer) {
    let [a, b] = space::halves(space::row(ui, space::CONTROL));
    let mut size = l.font_size;
    let e = params::cell(ui, a, "size", marks::size, &mut size, &Num::new(1.0, 2000.0).suffix(" px"), "Font Size");
    if let Some(li) = li {
        params::apply(s, e, |s| {
            let l = Arc::make_mut(&mut s.scene.layers[li]);
            l.font_size = size;
            crate::richtext::whole_changed(l, &[Setting::Size]);
        });
    }
    let mut leading = l.leading;
    let e = params::cell(ui, b, "leading", marks::leading, &mut leading, &Num::new(0.05, 1000.0).step(0.01).suffix("\u{00D7}"), "Leading / Line Spacing");
    if let Some(li) = li {
        params::apply(s, e, |s| Arc::make_mut(&mut s.scene.layers[li]).leading = leading);
    }

    let [a, b] = space::halves(space::row(ui, space::CONTROL));
    let mut tracking = l.tracking;
    let e = params::cell(ui, a, "tracking", marks::tracking, &mut tracking, &Num::new(-100000.0, 100000.0).suffix(" px"), "Tracking / Character Spacing");
    // Tracking is the whole layer's, and every selected text's.
    params::apply(s, e, |s| {
        for li in s.targets() {
            if s.scene.layers[li].kind == "text" {
                Arc::make_mut(&mut s.scene.layers[li]).tracking = tracking;
            }
        }
    });
    let at = selected(ui, l);
    let stroke = l.text_strokes.get(at);
    let mut width = stroke.map_or(0.0, |t| t.width);
    let has = stroke.is_some();
    let e = within(ui, "stroke width", b, has, |ui| params::cell(ui, b, "stroke", marks::stroke, &mut width, &Num::new(0.0, 100000.0).step(0.1).suffix(" px"), "Selected Stroke Width"));
    if let Some(li) = li {
        params::apply(s, e, |s| {
            let l = Arc::make_mut(&mut s.scene.layers[li]);
            if let Some(t) = l.text_strokes.get_mut(at) {
                t.width = width;
            }
            l.sync_legacy_text_stroke();
        });
    }
}

// ---- The strokes ------------------------------------------------------------------------

fn selected_key(l: &Layer) -> egui::Id {
    egui::Id::unique(("character stroke", l.id.to_string()))
}

/// The stroke the panel is on.
fn selected(ui: &egui::Ui, l: &Layer) -> usize {
    ui.data(|d| d.get_temp::<usize>(selected_key(l))).unwrap_or(0).min(l.text_strokes.len().saturating_sub(1))
}

fn select(ui: &egui::Ui, l: &Layer, k: usize) {
    ui.data_mut(|d| d.insert_temp(selected_key(l), k));
}

/// timelineTextStroke: the stroke of a text the Timeline's bar shows and sets
/// -- the one this panel is on (its first until another is chosen); none
/// while the text has no stroke.
pub(crate) fn chosen_stroke(ui: &egui::Ui, l: &Layer) -> Option<usize> {
    (!l.text_strokes.is_empty()).then(|| selected(ui, l))
}

/// The stroke `k` of the text made the one this panel (and the bar) is on.
pub(crate) fn choose_stroke(ui: &egui::Ui, l: &Layer, k: usize) {
    select(ui, l, k);
}

/// A text's stroke colour from the Timeline's bar: the stroke `picked` takes
/// it; with none yet, one is added, 4 px outside (layerStrokeSwatch). The
/// stroke added, if one was.
pub(crate) fn colour_stroke(l: &mut Layer, picked: Option<usize>, colour: Color) -> Option<usize> {
    let added = match picked.and_then(|at| l.text_strokes.get_mut(at)) {
        Some(t) => {
            t.color = colour;
            None
        }
        None => {
            l.text_strokes.push(TextStroke { color: colour, ..TextStroke::default() });
            Some(l.text_strokes.len() - 1)
        }
    };
    l.sync_legacy_text_stroke();
    added
}

/// A text's stroke width from the Timeline's bar (setStrokeWidth): the stroke
/// `picked` takes it; with none yet, a width above nought adds one outside, in
/// the layer's stroke colour. The stroke added, if one was.
pub(crate) fn widen_stroke(l: &mut Layer, picked: Option<usize>, width: f64) -> Option<usize> {
    let added = match picked.and_then(|at| l.text_strokes.get_mut(at)) {
        Some(t) => {
            t.width = width;
            None
        }
        None if width > 0.0 => {
            let color = l.stroke_color;
            l.text_strokes.push(TextStroke { width, color, mode: 1, join: 0 });
            Some(l.text_strokes.len() - 1)
        }
        None => return None,
    };
    l.sync_legacy_text_stroke();
    added
}

/// "+" or "-" in the panel's blue.
fn sign(ui: &mut egui::Ui, at: Rect, mark: &str, on: bool, help: &str) -> bool {
    let on = on && ui.is_enabled();
    let r = ui.interact(at, ui.scope_id().with(("character sign", help)), if on { Sense::click() } else { Sense::hover() });
    let lit = on && r.hovered();
    if lit {
        ui.painter().rect_filled(at, 3.0, Color32::from_white_alpha(20));
    }
    let ink = hex(if !on { 0x757575 } else if lit { 0x59A5FF } else { 0x2D8CFF });
    ui.painter().text(at.center(), Align2::CENTER_CENTER, mark, theme::bold(14.0), ink);
    r.on_hover_text(help).clicked() && on
}

fn strokes(ui: &mut egui::Ui, s: &mut State, li: Option<usize>, l: &Layer) {
    let count = l.text_strokes.len();
    let at = selected(ui, l);
    let has = count > 0;

    let [a, b] = space::halves(space::row(ui, space::CONTROL));
    let list = Rect::from_min_size(a.min, Vec2::new(67.0, 22.0));
    let plus = Rect::from_min_size(egui::pos2(list.right() + 2.0, a.top()), Vec2::new(20.0, 22.0));
    let minus = plus.translate(Vec2::new(22.0, 0.0));
    let chips: Vec<Color32> = l.text_strokes.iter().map(|t| colour32(t.color)).collect();
    let numbers: Vec<String> = (1..=count).map(|n| n.to_string()).collect();
    let mut current = at;
    let e = within(ui, "stroke list", list, has, |ui| params::combo_look(ui, list, "stroke list", &mut current, &numbers, &chips, ComboLook::CHARACTER, "Select a Character stroke to edit"));
    if e.changed {
        select(ui, l, current);
    }
    if sign(ui, plus, "+", li.is_some() && count < 32, "Add another text stroke") {
        if let Some(li) = li {
            s.change(|scene| {
                let l = Arc::make_mut(&mut scene.layers[li]);
                l.text_strokes.push(TextStroke { width: 4.0, color: Color::from_str(STROKE_COLOURS[count % 4]), mode: 1, join: 0 });
                l.sync_legacy_text_stroke();
            });
            select(ui, l, count);
        }
    }
    if sign(ui, minus, "\u{2212}", li.is_some() && has, "Delete selected text stroke") {
        if let Some(li) = li {
            s.change(|scene| {
                let l = Arc::make_mut(&mut scene.layers[li]);
                l.text_strokes.remove(at);
                l.sync_legacy_text_stroke();
            });
            select(ui, l, at.min(count.saturating_sub(2)));
        }
    }
    let stroke = l.text_strokes.get(at);
    let mut mode = stroke.map_or(1, |t| t.mode.clamp(0, 2)) as usize;
    let help = "Stroke Align: where the selected stroke sits on the letters' edge";
    let e = within(ui, "stroke mode", b, has, |ui| params::combo_look(ui, b, "stroke mode", &mut mode, &["Inside", "Outside", "Center"], &[], ComboLook::CHARACTER, help));
    if let Some(li) = li {
        params::apply(s, e, |s| {
            let l = Arc::make_mut(&mut s.scene.layers[li]);
            if let Some(t) = l.text_strokes.get_mut(at) {
                t.mode = mode as i32;
            }
            l.sync_legacy_text_stroke();
        });
    }

    let [a, b] = space::halves(space::row(ui, space::CONTROL));
    let mut join = stroke.map_or(0, |t| t.join.clamp(0, 1)) as usize;
    let help = "Line Join of the selected stroke: Miter (sharp corners) or Round";
    let e = within(ui, "stroke join", a, has, |ui| params::combo_look(ui, a, "stroke join", &mut join, &["Miter", "Round"], &[], ComboLook::CHARACTER, help));
    if let Some(li) = li {
        params::apply(s, e, |s| {
            let l = Arc::make_mut(&mut s.scene.layers[li]);
            if let Some(t) = l.text_strokes.get_mut(at) {
                t.join = join as i32;
            }
        });
    }
    let mut only = l.text_stroke_only;
    let e = within(ui, "stroke only", b, has, |ui| params::check_inked(ui, &mut only, "Stroke Only", 0x8A90A4, "Draw only the strokes: hollow outlines"));
    if let Some(li) = li {
        params::apply(s, e, |s| Arc::make_mut(&mut s.scene.layers[li]).text_stroke_only = only);
    }
}

// ---- Background & Texture ---------------------------------------------------------------

/// The column the rows' values start at, past their names.
const NAMES: f32 = 62.0;

/// A fold of the panel, open or folded as the Qt program keeps it in
/// "textSettingGroups".
fn fold(ui: &mut egui::Ui, group: &str, title: &str, tip: &str) -> bool {
    let key = egui::Id::unique(("character fold", group));
    let open = ui.data(|d| d.get_temp::<bool>(key)).unwrap_or_else(|| wavy_script::settings::app_bool("textSettingGroups", group).unwrap_or(false));
    ui.data_mut(|d| d.insert_temp(key, open));
    let row = space::row(ui, 20.0);
    if rows::fold_at(ui, row, title, open).on_hover_text(tip).clicked() {
        ui.data_mut(|d| d.insert_temp(key, !open));
        wavy_script::settings::app_set("textSettingGroups", group, &wavy_script::V::from(!open));
    }
    open
}

/// A row's name, in the panel's quiet ink.
fn name(ui: &mut egui::Ui, at: Rect, text: &str, tip: &str) {
    let ink = hex(if ui.is_enabled() { 0x8A90A4 } else { 0x5C6070 });
    ui.painter().text(egui::pos2(at.left(), at.center().y), Align2::LEFT_CENTER, text, FontId::proportional(11.0), ink);
    if !tip.is_empty() {
        ui.interact(at, ui.scope_id().with(("character name", text)), Sense::hover()).on_hover_text(tip);
    }
}

fn letters_of(l: &Layer) -> Object {
    l.surface_effects.get("Letters").and_then(Json::as_object).cloned().unwrap_or_else(Object::new)
}

fn letters_curve(l: &Layer, key: &str) -> Option<usize> {
    l.find_extra(&Wtf8::from(format!("Letters/{key}").as_str()))
}

/// The curve's value at the playhead.
fn playing(s: &State, li: usize, curve: usize) -> f64 {
    let t = s.scene.frame - s.scene.layers[li].start;
    Frames::new(&s.scene).value(li, curve as i32, t)
}

/// A key on `curve` at layer frame `t`.
fn key_at(l: &mut Layer, curve: usize, t: f64, value: f64) {
    if let Some(p) = l.at_mut(curve) {
        p.keys.edit(|list| wavy_core::keys::set(list, t, value));
    }
}

/// The layer's "Letters" settings changed.
fn change_letters(l: &mut Layer, change: impl FnOnce(&mut Object)) {
    let mut o = letters_of(l);
    change(&mut o);
    l.surface_effects.insert("Letters", Json::Object(o));
}

/// A number of the letters' dress (`key`), kept in "Letters" or, animated,
/// keyed on its curve at the playhead.
#[allow(clippy::too_many_arguments)]
fn dress_number(ui: &mut egui::Ui, s: &mut State, li: Option<usize>, l: &Layer, at: Rect, on: bool, key: &str, fallback: f64, spec: Num) {
    let curve = letters_curve(l, key);
    let mut value = match (curve, li) {
        (Some(c), Some(li)) => playing(s, li, c),
        _ => letters_of(l).double_or(key, fallback),
    };
    let id = ui.scope_id().with(("character dress", key));
    let e = within(ui, key, at, on, |ui| params::number_at(ui, at, id, &mut value, &spec.strong().centred()));
    if let Some(li) = li {
        params::apply(s, e, |s| {
            let t = s.scene.frame - s.scene.layers[li].start;
            let l = Arc::make_mut(&mut s.scene.layers[li]);
            match curve {
                Some(c) => key_at(l, c, t, value),
                None => change_letters(l, |o| {
                    o.insert(key, Json::Double(value));
                }),
            }
        });
    }
}

/// The layers whose picture can be a texture: every other one with a picture
/// of its own.
fn textures(s: &State, l: &Layer) -> Vec<(String, Wtf8)> {
    let drawn = |o: &&Arc<Layer>| o.id != l.id && !matches!(o.kind.as_bytes(), b"camera" | b"light" | b"audio" | b"empty" | b"effect" | b"group") && !o.is_structure();
    s.scene.layers.iter().filter(drawn).map(|o| (o.name.to_str().into_owned(), o.id.clone())).collect()
}

/// The texture `key` chosen: kept, or keyed as its place in the list the keys
/// move between; a background's picture turns the backgrounds on, one to each
/// unless chosen otherwise.
fn choose_texture(l: &mut Layer, key: &str, id: &Wtf8, t: f64) {
    let curve = letters_curve(l, key);
    let mut place = 0;
    change_letters(l, |o| {
        if curve.is_some() {
            let listed = format!("{key}List");
            let mut list = o.get(&listed).and_then(Json::as_array).map(<[Json]>::to_vec).unwrap_or_default();
            place = list.iter().position(|v| v.to_text() == *id).unwrap_or(list.len());
            if place == list.len() {
                list.push(Json::String(id.clone()));
            }
            o.insert(&listed, Json::Array(list));
        } else if id.is_empty() {
            o.remove(key);
        } else {
            o.insert(key, Json::String(id.clone()));
        }
        if key == "backgroundTexture" && !id.is_empty() {
            o.insert("background", Json::Bool(true));
            if !o.contains("textureEach") {
                o.insert("textureEach", Json::Bool(true));
            }
        }
    });
    if let Some(c) = curve {
        key_at(l, c, t, place as f64);
    }
}

/// The list of texture layers for `key`, at what the settings (or its curve)
/// choose now.
fn texture_choice(ui: &mut egui::Ui, s: &mut State, li: Option<usize>, l: &Layer, at: Rect, on: bool, key: &str, tip: &str) {
    let others = textures(s, l);
    let o = letters_of(l);
    let chosen = match (letters_curve(l, key), li) {
        (Some(c), Some(li)) => {
            let list = o.get(&format!("{key}List")).and_then(Json::as_array).unwrap_or(&[]);
            let k = (playing(s, li, c).round().max(0.0) as usize).min(list.len().saturating_sub(1));
            list.get(k).map(Json::to_text).unwrap_or_default()
        }
        _ => o.text(key),
    };
    let items: Vec<String> = std::iter::once("None".to_owned()).chain(others.iter().map(|(n, _)| n.clone())).collect();
    let mut current = others.iter().position(|(_, id)| *id == chosen).map_or(0, |k| k + 1);
    let e = within(ui, key, at, on, |ui| params::combo_look(ui, at, key, &mut current, &items, &[], ComboLook::CHARACTER, tip));
    if let Some(li) = li {
        params::apply(s, e, |s| {
            let id = current.checked_sub(1).and_then(|k| others.get(k)).map_or_else(Wtf8::new, |(_, id)| id.clone());
            let t = s.scene.frame - s.scene.layers[li].start;
            choose_texture(Arc::make_mut(&mut s.scene.layers[li]), key, &id, t);
        });
    }
}

fn dress_fold(ui: &mut egui::Ui, s: &mut State, li: Option<usize>, l: &Layer) {
    let o = letters_of(l);
    let on = li.is_some() && o.bool_or("background", false);
    let used = li.is_some() && (on || !o.text("letterTexture").is_empty() || letters_curve(l, "letterTexture").is_some());
    let title = if used { "Background & Texture  \u{00B7}  on" } else { "Background & Texture" };
    if !fold(ui, "letters", title, "A background behind every letter, word or line, and pictures from other layers as textures") {
        return;
    }
    // A row: its name, then its value.
    let line = |ui: &mut egui::Ui, height: f32| {
        let row = space::row(ui, height);
        let names = Rect::from_min_size(row.min, Vec2::new(NAMES - space::GAP, height));
        let value = Rect::from_min_max(egui::pos2(row.left() + NAMES, row.top()), row.max);
        (names, value)
    };
    let half = |value: Rect| Rect::from_min_size(value.min, Vec2::new((value.width() - 44.0) / 2.0, value.height()));

    // Background and its colour.
    let (row, _) = line(ui, 22.0);
    let mut checked = on;
    let e = within(ui, "background", row.with_max_x(row.left() + 110.0), li.is_some(), |ui| {
        params::check_inked(ui, &mut checked, "Background", 0xC0C4D4, "Put every letter, word or line (Per) on a background of its own")
    });
    if let Some(li) = li {
        params::apply(s, e, |s| {
            change_letters(Arc::make_mut(&mut s.scene.layers[li]), |o| {
                o.insert("background", Json::Bool(checked));
            })
        });
    }
    let at = Rect::from_min_size(egui::pos2(row.left() + 95.0, row.center().y - 10.0), Vec2::splat(20.0));
    backdrop_colour(ui, s, li, l, at, on);

    let (names, value) = line(ui, 22.0);
    name(ui, names, "Per", "");
    let mut per = o.double_or("per", 0.0).clamp(0.0, 2.0) as usize;
    let help = "A background behind each letter, each word, or each line";
    let e = within(ui, "per", value, on, |ui| params::combo_look(ui, value, "per", &mut per, &["Letter", "Word", "Line"], &[], ComboLook::CHARACTER, help));
    if let Some(li) = li {
        params::apply(s, e, |s| {
            change_letters(Arc::make_mut(&mut s.scene.layers[li]), |o| {
                o.insert("per", Json::Integer(per as i64));
            })
        });
    }

    let (names, value) = line(ui, 22.0);
    name(ui, names, "Shape", "");
    let curve = letters_curve(l, "shape");
    let shown = match (curve, li) {
        (Some(c), Some(li)) => playing(s, li, c).round(),
        _ => o.double_or("shape", 0.0),
    };
    let mut shape = shown.clamp(0.0, 2.0) as usize;
    let help = "Fit: as wide as each letter, word or line \u{00B7} Same Size: every background alike \u{00B7} Circle";
    let e = within(ui, "shape", value, on, |ui| params::combo_look(ui, value, "shape", &mut shape, &["Fit", "Same Size", "Circle"], &[], ComboLook::CHARACTER, help));
    if let Some(li) = li {
        params::apply(s, e, |s| {
            let t = s.scene.frame - s.scene.layers[li].start;
            let l = Arc::make_mut(&mut s.scene.layers[li]);
            match curve {
                Some(c) => key_at(l, c, t, shape as f64),
                None => change_letters(l, |o| {
                    o.insert("shape", Json::Integer(shape as i64));
                }),
            }
        });
    }

    let (names, value) = line(ui, 20.0);
    name(ui, names, "Padding", "");
    let spec = Num::new(0.0, 500.0).decimals(1).suffix(" px").tip("Room around each letter inside its background");
    dress_number(ui, s, li, l, half(value), on, "padding", 10.0, spec);
    let round_name = Rect::from_min_size(egui::pos2(half(value).right() + space::GAP, value.top()), Vec2::new(32.0, value.height()));
    name(ui, round_name, "Round", "");
    let round_at = Rect::from_min_max(egui::pos2(round_name.right() + space::GAP, value.top()), value.max);
    let spec = Num::new(0.0, 100.0).decimals(1).suffix(" %").tip("How round the background's corners are");
    dress_number(ui, s, li, l, round_at, on, "round", 30.0, spec);

    let (names, value) = line(ui, 20.0);
    name(ui, names, "Opacity", "");
    let spec = Num::new(0.0, 100.0).decimals(1).suffix(" %").tip("Background opacity");
    dress_number(ui, s, li, l, half(value), on, "opacity", 100.0, spec);

    // Textures: another layer's picture in the backgrounds, or in the letters.
    let (names, _) = line(ui, 16.0);
    let ink = hex(if li.is_some() { 0x6F7689 } else { 0x5C6070 });
    let heading = ui.painter().layout_job(egui::text::LayoutJob::single_section(
        theme::heading("Texture"),
        egui::TextFormat { font_id: theme::pick(egui::FontId::proportional(11.0), theme::semibold(9.0)), color: ink, extra_letter_spacing: theme::pick(0.0, 1.0), ..Default::default() },
    ));
    ui.painter().galley(egui::pos2(names.left(), names.bottom() - heading.size().y), heading, ink);

    let (names, value) = line(ui, 22.0);
    name(ui, names, "Custom", "The picture that fills the backgrounds");
    texture_choice(ui, s, li, l, value, on, "backgroundTexture", "A layer whose picture fills the backgrounds instead of the color");

    let (names, value) = line(ui, 22.0);
    name(ui, names, "Fit", "How the picture fills the backgrounds");
    let mut fit = usize::from(!o.bool_or("textureEach", false));
    let help = "Each: one copy of the picture behind every letter, word or line\nAcross: one picture spread over all backgrounds";
    let e = within(ui, "texture fit", value, on, |ui| params::combo_look(ui, value, "texture fit", &mut fit, &["Each", "Across"], &[], ComboLook::CHARACTER, help));
    if let Some(li) = li {
        params::apply(s, e, |s| {
            change_letters(Arc::make_mut(&mut s.scene.layers[li]), |o| {
                o.insert("textureEach", Json::Bool(fit == 0));
            })
        });
    }

    let (names, value) = line(ui, 22.0);
    name(ui, names, "Letters", "The picture that fills the letters themselves");
    texture_choice(ui, s, li, l, value, li.is_some(), "letterTexture", "A layer whose picture fills the letters themselves");

    let (names, value) = line(ui, 20.0);
    name(ui, names, "Scale", "How large the pictures are laid");
    let spec = Num::new(10.0, 2000.0).step(5.0).decimals(1).suffix(" %").tip("How large the texture is laid over the text");
    dress_number(ui, s, li, l, half(value), li.is_some(), "textureScale", 100.0, spec);
}

/// The backgrounds' colour: its three curves keyed when it is animated; a
/// colour chosen turns the backgrounds on.
fn backdrop_colour(ui: &mut egui::Ui, s: &mut State, li: Option<usize>, l: &Layer, at: Rect, on: bool) {
    let o = letters_of(l);
    let curves = ["colorR", "colorG", "colorB"].map(|key| letters_curve(l, key));
    let shown = match (curves[0], li) {
        (Some(_), Some(li)) => {
            let c = curves.map(|c| c.map_or(0.0, |c| playing(s, li, c)).clamp(0.0, 255.0).round() as u8);
            Color::rgba8(c[0], c[1], c[2], 255)
        }
        _ => {
            let text = o.text("color").to_str().into_owned();
            Color::from_str(if text.is_empty() { "#1d1d27" } else { &text })
        }
    };
    let mut rgba = shown.rgba_f();
    let e = within(ui, "background colour", at, on, |ui| params::swatch_at(ui, at, "background colour", &mut rgba, "Background color", BACKDROP_SWATCH, ("Letter Background", false)).0);
    let Some(li) = li else { return };
    params::apply(s, e, |s| {
        let chosen = crate::properties::to_colour(rgba);
        let t = s.scene.frame - s.scene.layers[li].start;
        let l = Arc::make_mut(&mut s.scene.layers[li]);
        if curves[0].is_some() {
            let channels = chosen.rgba();
            for (key, shift) in [("colorR", 16), ("colorG", 8), ("colorB", 0)] {
                let value = f64::from((channels >> shift) & 0xff);
                let c = l.add_extra(&Wtf8::from(format!("Letters/{key}").as_str()), value);
                key_at(l, c, t, value);
            }
        } else {
            change_letters(l, |o| {
                o.insert("color", Json::String(Wtf8::from(chosen.name().as_str())));
                o.insert("background", Json::Bool(true));
            });
        }
    });
}

// ---- Paragraph Spacing ------------------------------------------------------------------

/// The keys of a layer's paragraph spacing, in [`paragraph::SPACING`]'s order.
const SPACING_KEYS: [&str; 4] = ["paragraphSpace", "indentStart", "indentEnd", "indentFirst"];

fn paragraph_fold(ui: &mut egui::Ui, s: &mut State, li: Option<usize>, l: &Layer) {
    let mut values = SPACING_KEYS.map(|key| l.extra.double_or(key, 0.0));
    let spaced = values.iter().any(|&v| v != 0.0);
    let title = if spaced { "Paragraph Spacing  \u{00B7}  on" } else { "Paragraph Spacing" };
    if !fold(ui, "paragraph", title, "Room between paragraphs, and indents from the start and the end of every line") {
        return;
    }
    let (e, which) = paragraph::spacing(ui, &mut values);
    if let Some(li) = li {
        params::apply(s, e, |s| set_spacing(Arc::make_mut(&mut s.scene.layers[li]), which, values[which]));
    }
}

/// One number of Paragraph Spacing: written only when not nought, as the Qt
/// program writes it, and a styled text's letters written anew without the
/// margins their rich text kept.
fn set_spacing(l: &mut Layer, which: usize, value: f64) {
    let value = value.clamp(paragraph::SPACING[which].2.min(0.0), 10000.0);
    if value != 0.0 {
        l.extra.insert(SPACING_KEYS[which], Json::Double(value));
    } else {
        l.extra.remove(SPACING_KEYS[which]);
    }
    crate::richtext::whole_changed(l, &[]);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::params::testing::Bench;

    #[test]
    fn font_features_as_the_qt_program_lists_them() {
        assert_eq!(features_with("", "liga", false), "-liga");
        assert_eq!(features_with("-liga", "liga", true), "");
        assert_eq!(features_with("", "tnum", true), "tnum");
        assert_eq!(features_with("tnum", "pnum", true), "pnum");
        assert_eq!(features_with("ss01 salt", "salt", false), "ss01");
        // Words that are no four-letter tag are dropped, a default turned on
        // says nothing, and the last word said about a tag wins.
        assert_eq!(features_cleaned("salt nope! x  liga -kern salt"), "-kern salt");
        assert!(feature_on("", "liga") && !feature_on("-liga", "liga") && !feature_on("", "salt") && feature_on("salt", "salt"));
    }

    #[test]
    fn paragraph_spacing_is_written_only_when_used() {
        let mut l = Layer::new();
        set_spacing(&mut l, 0, 24.0);
        set_spacing(&mut l, 3, -30.0);
        set_spacing(&mut l, 1, -5.0);
        assert_eq!((l.extra.double_or("paragraphSpace", 0.0), l.extra.double_or("indentFirst", 0.0)), (24.0, -30.0));
        assert!(!l.extra.contains("indentStart"));
        set_spacing(&mut l, 0, 0.0);
        assert!(!l.extra.contains("paragraphSpace"));
    }

    /// Fill and stroke changed over, and a stroke added where there was none.
    #[test]
    fn colours_are_swapped() {
        let mut l = Layer::new();
        l.color = Color::from_str("#ff0000");
        swap_colours(&mut l);
        assert_eq!((l.text_strokes.len(), l.stroke_width), (1, 4.0));
        l.text_strokes[0].color = Color::from_str("#00ff00");
        swap_colours(&mut l);
        assert_eq!((l.color.rgba_f(), l.text_strokes[0].color.rgba_f()), (Color::from_str("#00ff00").rgba_f(), Color::from_str("#ff0000").rgba_f()));
    }

    /// The panel drawn for a text layer and for none, the paragraph rows open.
    #[test]
    fn the_panel_draws() {
        let mut s = State::for_tests();
        let group = s.group.clone();
        let li = wavy_core::edit::add_layer(&mut s.scene, "text", &group).expect("a text layer");
        let mut bench = Bench::new();
        crate::theme::apply(&bench.ctx);
        for chosen in [None, Some(li)] {
            s.chosen = chosen;
            for _ in 0..2 {
                bench.frame(Vec::new(), |ui| {
                    for group in ["letters", "paragraph"] {
                        ui.data_mut(|d| d.insert_temp(egui::Id::unique(("character fold", group)), true));
                    }
                    panel(ui, &mut s);
                });
            }
        }
        assert_eq!(s.scene.layers[li].surface_effects.get("Letters"), None, "drawing the panel writes nothing");
    }

    /// A background's texture chosen turns the backgrounds on, one to each;
    /// taken away it leaves them as they are.
    #[test]
    fn a_texture_turns_the_backgrounds_on() {
        let mut l = Layer::new();
        let id = Wtf8::from("fill");
        choose_texture(&mut l, "backgroundTexture", &id, 0.0);
        let o = letters_of(&l);
        assert!(o.bool_or("background", false) && o.bool_or("textureEach", false));
        assert_eq!(o.text("backgroundTexture"), id);
        choose_texture(&mut l, "backgroundTexture", &Wtf8::new(), 0.0);
        assert!(!letters_of(&l).contains("backgroundTexture") && letters_of(&l).bool_or("background", false));
        // Animated, a choice is its place in the list the keys move between.
        choose_texture(&mut l, "letterTexture", &id, 0.0);
        let c = l.add_extra(&Wtf8::from("Letters/letterTexture"), 0.0);
        choose_texture(&mut l, "letterTexture", &Wtf8::from("other"), 5.0);
        let o = letters_of(&l);
        assert_eq!(o.get("letterTextureList").and_then(Json::as_array).map(<[Json]>::len), Some(1));
        assert_eq!(l.at(c).map(|p| p.keyed_at(5.0)), Some(0.0));
    }
}
