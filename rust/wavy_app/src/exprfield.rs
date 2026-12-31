//! The expression field (After Effects' expression editor, in the Timeline;
//! the Qt program wrote expressions in a dialog). Under a property an
//! expression drives, a row "Expression: Position" with its four switches --
//! Enable Expression (=), Show Post-Expression Graph, the expression pick
//! whip and the Expression Language menu -- and across the bars beside it the
//! expression itself, written there: coloured as code, its lines numbered,
//! what is wrong with it said under it. Alt+click on a keyframe icon puts one on
//! (or takes it off), its text selected to be written over.
//!
//! The text goes on the properties when the field is left (or with
//! Ctrl+Enter), one undo step; Escape leaves them as they were. Properties
//! keyed as one (Position's dimensions) share one text, each taking its own
//! share of what it gives, as After Effects writes one expression for them;
//! the pick whip's `...position[0]`, `...position[1]` read as one.

use std::sync::Arc;

use eframe::egui::text::{CCursor, CCursorRange, LayoutJob, TextFormat};
use eframe::egui::{self, Align2, FontFamily, FontId, Pos2, Rect, Sense, Shape, Stroke, StrokeKind, Vec2};
use wavy_core::project::frame::Frames;
use wavy_core::project::{Layer, Wtf8};

use crate::app::State;
use crate::edit;
use crate::theme;
use crate::timelinerows::{ExprRow, Keys, PropertyRow};
use crate::touch::small;

/// The expression being written in its row: the layer (by its id) and the
/// properties it drives, the text so far and as it was.
#[derive(Clone, Debug)]
pub struct Writing {
    pub layer: Wtf8,
    pub axes: Vec<usize>,
    pub text: String,
    pub was: String,
    /// Begun by Alt+click: the text all selected, to be written over.
    pub select_all: bool,
    /// Begun elsewhere than in the field: the field takes the keys.
    pub fresh: bool,
}

/// How tall a line of the text is.
pub(crate) const LINE: f32 = 15.0;
/// The most lines a row grows to; past them the text is cut.
const MOST_LINES: usize = 40;

fn font() -> FontId {
    FontId::new(12.0, FontFamily::Name("consolas".into()))
}

// ---- What a row shows -----------------------------------------------------------

/// One text for properties driven together: the same on each, or the pick
/// whip's one a dimension -- `base[0]`, `base[1]`... -- read as `base`; None
/// where they say different things.
pub(crate) fn shared_text(l: &Layer, axes: &[usize]) -> Option<String> {
    let texts: Vec<String> = axes.iter().map(|&q| l.at(q).map_or_else(String::new, |c| String::from_utf16_lossy(c.expression.text()))).collect();
    let first = texts.first()?;
    if texts.iter().all(|t| t == first) {
        return Some(first.clone());
    }
    let base = first.trim().strip_suffix("[0]")?;
    texts.iter().enumerate().all(|(k, t)| t.trim() == format!("{base}[{k}]")).then(|| base.to_string())
}

/// Whether a property has an expression written on it -- on or off, and
/// reading or not: its row stays to be put right.
fn written(l: &Layer, q: usize) -> bool {
    l.at(q).is_some_and(|c| !c.expression.is_empty())
}

/// The text a row shows: the one being written, else the properties' own.
fn text_of(s: &State, l: &Layer, axes: &[usize]) -> String {
    match &s.timeline.expression {
        Some(w) if w.layer == l.id && w.axes == axes => w.text.clone(),
        _ => shared_text(l, axes).unwrap_or_else(|| axes.first().and_then(|&q| l.at(q)).map_or_else(String::new, |c| String::from_utf16_lossy(c.expression.text()))),
    }
}

/// The expression rows under property row `p`: one for its properties
/// together where one text drives them, else one for each that has one.
pub(crate) fn rows_under(s: &State, p: &PropertyRow) -> Vec<ExprRow> {
    if !matches!(p.keys, Keys::Numbers) {
        return Vec::new();
    }
    let Some(l) = s.scene.layers.get(p.layer) else { return Vec::new() };
    let driven: Vec<usize> = p.axes.iter().copied().filter(|&q| written(l, q)).collect();
    if driven.is_empty() {
        return Vec::new();
    }
    let groups: Vec<Vec<usize>> = if shared_text(l, &driven).is_some() { vec![driven] } else { driven.into_iter().map(|q| vec![q]).collect() };
    groups
        .into_iter()
        .map(|axes| {
            let text = text_of(s, l, &axes);
            let name = if axes.len() == p.axes.len() { p.name.clone() } else { crate::timelinerows::property_name(l, axes[0]) };
            let wrong = s.timeline.expr_wrong.get(&(l.id.clone(), axes[0])).cloned();
            ExprRow { layer: p.layer, axes, name, name_left: p.name_left, guides: p.guides, lines: text.matches('\n').count() + 1, wrong }
        })
        .collect()
}

/// How tall a row is: its lines, and one more for what is wrong.
pub(crate) fn height(row: &ExprRow) -> f32 {
    field_height(row) + if row.wrong.is_some() { LINE + 4.0 } else { 0.0 }
}

fn field_height(row: &ExprRow) -> f32 {
    (row.lines.clamp(1, MOST_LINES) as f32 * LINE + 6.0).max(22.0)
}

/// What is wrong with each expression row shown, worked out once a frame
/// for the next (rows_under reads it): the text being written as it reads,
/// else the expression as it works at the playhead.
pub(crate) fn refresh_wrong(s: &mut State, rows: &[crate::timelinerows::Row]) {
    let mut said = std::collections::HashMap::new();
    if !rows.iter().any(|r| matches!(r, crate::timelinerows::Row::Expression(_))) {
        s.timeline.expr_wrong = said;
        return;
    }
    let frames = Frames::new(&s.scene);
    for row in rows {
        let crate::timelinerows::Row::Expression(e) = row else { continue };
        let Some(l) = s.scene.layers.get(e.layer) else { continue };
        let writing = s.timeline.expression.as_ref().filter(|w| w.layer == l.id && w.axes == e.axes);
        let why = match writing {
            Some(w) => compile_error(&w.text),
            None => {
                let text = text_of(s, l, &e.axes);
                compile_error(&text).or_else(|| frames.expression_failure(e.layer, e.axes[0], s.scene.frame - l.start))
            }
        };
        if let Some(why) = why {
            said.insert((l.id.clone(), e.axes[0]), why);
        }
    }
    s.timeline.expr_wrong = said;
}

fn compile_error(text: &str) -> Option<String> {
    let units: Vec<u16> = text.encode_utf16().collect();
    wavy_core::expr::compile(&units).err().map(|why| String::from_utf16_lossy(&why))
}

// ---- Writing --------------------------------------------------------------------

/// The text the properties take: `value` -- the property's own value, which
/// is what After Effects' `transform.position` on Position itself reads.
fn first_text() -> String {
    "value".to_string()
}

/// Alt+click on a keyframe icon (After Effects' on its stopwatch): an expression put on the
/// properties and written at once, its text selected to be written over --
/// or, where they have one, taken off. One undo step.
pub(crate) fn alt_click(s: &mut State, li: usize, axes: &[usize]) {
    let Some(l) = s.scene.layers.get(li) else { return };
    if axes.is_empty() || l.locked {
        return;
    }
    if axes.iter().any(|&q| written(l, q)) {
        s.change(|scene| {
            for &q in axes {
                edit::set_expression(scene, li, q, "");
            }
        });
        s.timeline.expression = None;
        s.status = "Expression removed. Alt+click the keyframe icon again to add one.".into();
        return;
    }
    let text = first_text();
    let id = l.id.clone();
    s.change(|scene| {
        let l = Arc::make_mut(&mut scene.layers[li]);
        for &q in axes {
            if let Some(c) = l.at_mut(q) {
                edit::set_expression_text(c, &text);
                c.expression_on = true;
            }
        }
    });
    s.timeline.expression = Some(Writing { layer: id, axes: axes.to_vec(), text: text.clone(), was: text, select_all: true, fresh: true });
    s.status = "Write the expression in its row (Ctrl+Enter or a click elsewhere puts it on; Escape leaves it).".into();
}

/// Its expression to be written in its row (Add / Edit Expression): put on
/// first where there is none. False where the row cannot be seen in the
/// Timeline, for the dialog to take it.
pub(crate) fn start(s: &mut State, li: usize, axes: &[usize]) -> bool {
    let shown = crate::timeline::rows_of(s).iter().any(|r| matches!(r, crate::timelinerows::Row::Property(p) if p.layer == li && axes.iter().all(|q| p.axes.contains(q))));
    if !shown || s.timeline.graph {
        return false;
    }
    let Some(l) = s.scene.layers.get(li) else { return false };
    if !axes.iter().any(|&q| written(l, q)) {
        alt_click(s, li, axes);
        return true;
    }
    let driven: Vec<usize> = axes.iter().copied().filter(|&q| written(l, q)).collect();
    let together = if shared_text(l, &driven).is_some() { driven } else { vec![driven[0]] };
    let text = text_of(s, l, &together);
    s.timeline.expression = Some(Writing { layer: l.id.clone(), axes: together, text: text.clone(), was: text, select_all: false, fresh: true });
    true
}

/// The text written put on its properties, if it changed: one undo step;
/// none at all takes the expression off.
fn commit(s: &mut State, w: Writing) {
    if w.text == w.was {
        return;
    }
    let Some(li) = s.scene.layers.iter().position(|l| l.id == w.layer) else { return };
    let gone = w.text.trim().is_empty();
    s.change(|scene| {
        for &q in &w.axes {
            if gone {
                edit::set_expression(scene, li, q, "");
            } else if let Some(c) = Arc::make_mut(&mut scene.layers[li]).at_mut(q) {
                edit::set_expression_text(c, &w.text);
            }
        }
    });
    if gone {
        s.status = "The expression is empty: taken off.".into();
    }
}

fn field_id(row: &ExprRow, layer: &Wtf8) -> egui::Id {
    egui::Id::unique(("expression field", layer.to_string(), row.axes.clone()))
}

/// `snippet` put into the row's text where its cursor is (over what is
/// selected), the row written from there on.
fn insert(ctx: &egui::Context, s: &mut State, row: &ExprRow, snippet: &str) {
    let Some(l) = s.scene.layers.get(row.layer) else { return };
    let id = l.id.clone();
    let field = field_id(row, &id);
    let mut w = match s.timeline.expression.take() {
        Some(w) if w.layer == id && w.axes == row.axes => w,
        other => {
            // Another left first, as a click elsewhere leaves it.
            if let Some(other) = other {
                commit(s, other);
            }
            let Some(l) = s.scene.layers.get(row.layer) else { return };
            let text = text_of(s, l, &row.axes);
            // Not yet in the field: after what is there.
            let mut state = egui::TextEdit::load_state(ctx, field).unwrap_or_default();
            let end = CCursor::new(text.chars().count());
            state.cursor.set_char_range(Some(CCursorRange::one(end)));
            egui::TextEdit::store_state(ctx, field, state);
            Writing { layer: id, axes: row.axes.clone(), text: text.clone(), was: text, select_all: false, fresh: true }
        }
    };
    crate::expressions::insert(ctx, field, &mut w.text, snippet);
    w.fresh = true;
    w.select_all = false;
    s.timeline.expression = Some(w);
}

/// The expression pick whip let go over property row `to` (After Effects'):
/// what reads that property put in the row's text where its cursor is.
pub(crate) fn whip_into(ctx: &egui::Context, s: &mut State, row: &ExprRow, to: &PropertyRow) {
    let Some(other) = s.scene.layers.get(to.layer) else { return };
    let texts = crate::expressions::link_texts(other, &to.axes);
    let joined = match texts.as_slice() {
        [] => return,
        [one] => one.clone(),
        [first, ..] => {
            let base = first.strip_suffix("[0]").unwrap_or(first);
            if texts.iter().enumerate().all(|(k, t)| *t == format!("{base}[{k}]")) {
                base.to_string()
            } else {
                first.clone()
            }
        }
    };
    if joined.is_empty() {
        return;
    }
    insert(ctx, s, row, &joined);
}

// ---- The row's left side ------------------------------------------------------------

/// How far before the column of the values the switches' room begins: the first
/// one's mark then begins where a property row's values do.
const SWITCHES: f32 = 4.0;
/// How far before its property's name a row's begins: under the keyframe icon,
/// for it to be read whole ("Expression: Anchor Point").
const BEFORE: f32 = 18.0;

/// The row's name and its switches, and a warning where it is wrong. The
/// pick whip pressed: where it was, for the Timeline to drag it from.
pub(crate) fn cells(ui: &mut egui::Ui, s: &mut State, painter: &egui::Painter, (left, values, marks): (f32, f32, Option<(f32, f32)>), row: &ExprRow, top: f32) -> Option<Pos2> {
    let Some(l) = s.scene.layers.get(row.layer).cloned() else { return None };
    let mid = top + 11.0;
    let id = ui.scope_id().with(("expression row", row.layer, row.axes.clone()));
    // (On a phone they are the marks beside the time, each as broad as those: it is seen what
    // they are of, for that is the row over this one.)
    let name_room = if marks.is_some() { Rect::NOTHING } else { Rect::from_min_max(Pos2::new(left + row.name_left - BEFORE, top), Pos2::new(values - SWITCHES - 4.0, top + 22.0)) };
    painter.with_clip_rect(name_room.intersect(painter.clip_rect())).text(
        Pos2::new(name_room.left(), mid),
        Align2::LEFT_CENTER,
        format!("Expression: {}", row.name),
        FontId::proportional(11.0),
        theme::hex(0xC8CCD4),
    );
    let on = row.axes.iter().any(|&q| l.at(q).is_some_and(|c| c.expression_on));
    let x0 = values - SWITCHES;
    let place = |k: f32| Pos2::new(marks.map_or(x0 + 8.0 + 18.0 * k, |(from, wide)| from + wide * (k + 0.5)), mid);
    let reach = marks.map_or(Vec2::splat(15.0), |(_, wide)| Vec2::new(wide, 22.0));
    let hit = |ui: &mut egui::Ui, at: Pos2, salt: &str, tip: &str| ui.interact(Rect::from_center_size(at, reach), id.with(salt), Sense::click()).on_hover_text(tip);

    // Enable Expression: = while it works, crossed out while it is off.
    let at = place(0.0);
    let ink = Stroke::new(1.4, theme::hex(if on { 0x2D8CFF } else { 0x6E7088 }));
    painter.line_segment([at + Vec2::new(-4.0, -2.0), at + Vec2::new(4.0, -2.0)], ink);
    painter.line_segment([at + Vec2::new(-4.0, 2.0), at + Vec2::new(4.0, 2.0)], ink);
    if !on {
        painter.line_segment([at + Vec2::new(-3.0, 5.0), at + Vec2::new(3.0, -5.0)], ink);
    }
    if hit(ui, at, "enable", if on { "Disable Expression" } else { "Enable Expression" }).clicked() {
        let li = row.layer;
        let axes = row.axes.clone();
        s.change(|scene| {
            let l = Arc::make_mut(&mut scene.layers[li]);
            for &q in &axes {
                if let Some(c) = l.at_mut(q) {
                    c.expression_on = !on;
                }
            }
        });
    }

    // Show Post-Expression Graph: the Graph Editor showing what it makes.
    let at = place(1.0);
    let key = (l.id.clone(), row.axes[0]);
    let shown = s.timeline.post_expression.contains(&key);
    let ink = Stroke::new(1.3, theme::hex(if shown { 0x2D8CFF } else { 0x8E8E9A }));
    painter.add(Shape::line(vec![at + Vec2::new(-5.0, 4.0), at + Vec2::new(-2.0, -1.0), at + Vec2::new(1.0, 2.0), at + Vec2::new(5.0, -4.0)], ink));
    painter.rect_stroke(Rect::from_center_size(at, Vec2::new(13.0, 11.0)), 1.0, Stroke::new(1.0, theme::hex(0x4A4C58)), StrokeKind::Inside);
    if hit(ui, at, "graph", "Show Post-Expression Graph").clicked() {
        if shown {
            s.timeline.post_expression.remove(&key);
        } else {
            s.timeline.post_expression.insert(key);
            s.timeline.graph = true;
            s.timeline.graph_prop = Some((row.layer, row.axes[0]));
        }
    }

    // The expression pick whip.
    let at = place(2.0);
    let held = hit(ui, at, "whip", "Expression pick whip: drag onto a property to put what reads it in the expression");
    let ink = theme::hex(if held.hovered() { 0x2D8CFF } else { 0x8E8E9A });
    painter.circle_stroke(at, 4.5, Stroke::new(1.2, ink));
    painter.circle_filled(at, 1.6, ink);
    painter.line_segment([at + Vec2::new(3.2, 3.2), at + Vec2::new(6.0, 6.0)], Stroke::new(1.2, ink));
    let whip = (held.is_pointer_button_down_on() && ui.input(|i| i.pointer.primary_pressed())).then_some(at);

    // The Expression Language menu.
    let at = place(3.0);
    let menu = hit(ui, at, "language", "Expression Language Menu");
    let ink = theme::hex(if menu.hovered() { 0x2D8CFF } else { 0x8E8E9A });
    painter.circle_stroke(at, 5.5, Stroke::new(1.1, ink));
    painter.add(Shape::convex_polygon(vec![at + Vec2::new(-1.6, -3.0), at + Vec2::new(2.8, 0.0), at + Vec2::new(-1.6, 3.0)], ink, Stroke::NONE));
    let ctx = ui.ctx().clone();
    egui::Popup::menu(&menu).show(|ui| {
        let mut chosen = None;
        small::pushed(ui, |ui| chosen = language_menu(ui));
        if let Some(snippet) = chosen {
            insert(&ctx, s, row, &snippet);
            ui.close();
        }
    });

    // What is wrong with it. (On a phone it is written under it, and there is no fifth mark.)
    if let Some(why) = row.wrong.as_ref().filter(|_| marks.is_none()) {
        let at = place(4.0);
        let amber = theme::hex(0xFFB454);
        painter.add(Shape::convex_polygon(vec![at + Vec2::new(0.0, -6.0), at + Vec2::new(6.0, 5.0), at + Vec2::new(-6.0, 5.0)], amber, Stroke::NONE));
        painter.text(at + Vec2::new(0.0, 1.0), Align2::CENTER_CENTER, "!", FontId::proportional(9.0), theme::hex(0x1A1A1E));
        hit(ui, at, "wrong", why);
    }
    whip
}

// ---- The field ----------------------------------------------------------------------

/// The expression written across the bars, in `area` (the row's part of
/// them): coloured as code, its lines numbered, written into where clicked;
/// what is wrong with it under it.
pub(crate) fn field(ui: &mut egui::Ui, s: &mut State, area: Rect, row: &ExprRow) {
    let Some(l) = s.scene.layers.get(row.layer).cloned() else { return };
    let rect = Rect::from_min_size(area.min, Vec2::new(area.width(), field_height(row) - 2.0));
    let id = field_id(row, &l.id);
    let mine = s.timeline.expression.as_ref().is_some_and(|w| w.layer == l.id && w.axes == row.axes);
    let focused = ui.memory(|m| m.has_focus(id));
    let painter = ui.painter().with_clip_rect(area.intersect(ui.clip_rect()));
    // Well darker than the tracks around it: where to write is seen at once.
    painter.rect_filled(rect, 2.0, theme::two(0x0C0C0E, 0x161616));
    painter.rect_stroke(rect, 2.0, Stroke::new(1.0, theme::hex(if focused { 0x2D8CFF } else { 0x2A2C33 })), StrokeKind::Inside);

    // Escape leaves the properties as they were; Ctrl+Enter puts it on --
    // while it is being written, whatever else let go of the keys first.
    let mut done = false;
    if mine {
        if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
            if let Some(w) = s.timeline.expression.as_mut() {
                w.text = w.was.clone();
            }
            done = true;
        }
        if ui.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::Enter)) {
            done = true;
        }
    }

    let char_width = ui.ctx().fonts_mut(|f| f.glyph_width(&font(), '9'));
    let digits = row.lines.max(1).to_string().len().max(2);
    let gutter = 12.0 + char_width * digits as f32;
    let text_rect = Rect::from_min_max(Pos2::new(rect.left() + gutter, rect.top() + 3.0), Pos2::new(rect.right() - 4.0, rect.bottom() - 2.0));
    let mut shown = text_of(s, &l, &row.axes);
    let mut layouter = |ui: &egui::Ui, text: &dyn egui::TextBuffer, _wrap: f32| ui.ctx().fonts_mut(|f| f.layout_job(highlight(text.as_str(), &font())));
    let out = ui
        .scope_builder(egui::UiBuilder::new().max_rect(text_rect), |ui| {
            egui::TextEdit::multiline(&mut shown).id(id).code_editor().frame(egui::Frame::NONE).desired_width(text_rect.width()).desired_rows(row.lines.max(1)).lock_focus(true).layouter(&mut layouter).show(ui)
        })
        .inner;
    let response = &out.response.response;
    crate::touch::several_lines(response);

    // Written from now on: the text kept between frames.
    if mine {
        if let Some(w) = s.timeline.expression.as_mut() {
            w.text = shown.clone();
            if w.fresh {
                w.fresh = false;
                response.request_focus();
                let mut state = egui::TextEdit::load_state(ui.ctx(), id).unwrap_or_default();
                if w.select_all {
                    state.cursor.set_char_range(Some(CCursorRange::two(CCursor::default(), CCursor::new(shown.chars().count()))));
                }
                egui::TextEdit::store_state(ui.ctx(), id, state);
            }
        }
    } else if response.has_focus() || response.gained_focus() {
        // Clicked into: another being written is put on first.
        if let Some(other) = s.timeline.expression.take() {
            commit(s, other);
        }
        let was = l.at(row.axes[0]).map_or_else(String::new, |_| shared_text(&l, &row.axes).unwrap_or_else(|| String::from_utf16_lossy(l.at(row.axes[0]).map_or(&[][..], |c| c.expression.text()))));
        s.timeline.expression = Some(Writing { layer: l.id.clone(), axes: row.axes.clone(), text: shown.clone(), was, select_all: false, fresh: false });
    }
    if (done || (response.lost_focus() && mine)) && mine {
        if done {
            ui.memory_mut(|m| m.surrender_focus(id));
        }
        if let Some(w) = s.timeline.expression.take() {
            commit(s, w);
        }
    }

    // The lines numbered beside them, the one the cursor is on brighter.
    let current = out.cursor_range.filter(|_| focused).map(|r| shown.chars().take(r.primary.index.0).filter(|&c| c == '\n').count() + 1);
    let mut number = 1;
    for galley_row in out.galley.rows.iter() {
        let r = galley_row.rect().translate(out.galley_pos.to_vec2());
        if r.top() > rect.bottom() {
            break;
        }
        let ink = theme::hex(if current == Some(number) { 0xC8CCD4 } else { 0x5A5E6B });
        painter.text(Pos2::new(rect.left() + gutter - 6.0, r.center().y), Align2::RIGHT_CENTER, number.to_string(), font(), ink);
        if galley_row.ends_with_newline {
            number += 1;
        }
    }

    // What is wrong with it, on a line of its own under it.
    if let Some(why) = &row.wrong {
        let line = Rect::from_min_size(Pos2::new(rect.left(), rect.bottom() + 2.0), Vec2::new(rect.width(), LINE + 1.0));
        painter.rect_filled(line, 2.0, theme::hex(0x3A2E14));
        painter.text(Pos2::new(line.left() + 6.0, line.center().y), Align2::LEFT_CENTER, format!("\u{26A0} {why}"), FontId::proportional(11.0), theme::hex(0xFFB454));
    }
}

// ---- Colours -------------------------------------------------------------------------

const KEYWORDS: [&str; 21] =
    ["var", "let", "const", "if", "else", "for", "while", "do", "break", "continue", "function", "return", "switch", "case", "default", "true", "false", "null", "undefined", "new", "typeof"];

/// Names the language knows besides its own words: what the evaluator
/// answers to, and what layers and properties are asked for.
fn known(word: &str) -> bool {
    const MORE: [&str; 30] = [
        "layer", "toComp", "fromComp", "toWorld", "fromWorld", "toCompVec", "fromCompVec", "toWorldVec", "fromWorldVec", "sourceRectAtTime", "sourceText", "numKeys",
        "numLayers", "nearestKey", "key", "marker", "width", "height", "duration", "frameDuration", "activeCamera", "hasParent", "parent", "name", "startTime", "active",
        "enabled", "comment", "points", "pointOnPath",
    ];
    wavy_core::expr::GLOBALS.iter().any(|&(name, _)| name == word) || MORE.contains(&word)
}

/// The text coloured as code: its words, names, numbers, text and comments.
pub(crate) fn highlight(text: &str, font: &FontId) -> LayoutJob {
    let mut job = LayoutJob::default();
    let plain = 0xD4D4D8;
    let put = |job: &mut LayoutJob, piece: &str, colour: u32, italics: bool| {
        if !piece.is_empty() {
            job.append(piece, 0.0, TextFormat { font_id: font.clone(), color: theme::hex(colour), italics, ..Default::default() });
        }
    };
    let b = text.as_bytes();
    let (mut i, mut at) = (0, 0);
    while i < b.len() {
        let c = b[i];
        let run = if c == b'/' && b.get(i + 1) == Some(&b'/') {
            let end = text[i..].find('\n').map_or(b.len(), |n| i + n);
            Some((end, 0x6A9955, true))
        } else if c == b'/' && b.get(i + 1) == Some(&b'*') {
            let end = text[i + 2..].find("*/").map_or(b.len(), |n| i + 2 + n + 2);
            Some((end, 0x6A9955, true))
        } else if c == b'"' || c == b'\'' {
            let mut end = i + 1;
            while end < b.len() && b[end] != c && b[end] != b'\n' {
                end += if b[end] == b'\\' { 2 } else { 1 };
            }
            Some(((end + 1).min(b.len()), 0xCE9178, false))
        } else if c.is_ascii_digit() || (c == b'.' && b.get(i + 1).is_some_and(u8::is_ascii_digit)) {
            let mut end = i;
            while end < b.len() && (b[end].is_ascii_alphanumeric() || b[end] == b'.') {
                end += 1;
            }
            Some((end, 0xB5CEA8, false))
        } else if c.is_ascii_alphabetic() || c == b'_' || c == b'$' {
            let mut end = i;
            while end < b.len() && (b[end].is_ascii_alphanumeric() || b[end] == b'_' || b[end] == b'$') {
                end += 1;
            }
            let word = &text[i..end];
            if KEYWORDS.contains(&word) {
                Some((end, 0x569CD6, false))
            } else if known(word) {
                Some((end, 0xDCDCAA, false))
            } else {
                i = end;
                continue;
            }
        } else {
            None
        };
        match run {
            Some((end, colour, italics)) if text.is_char_boundary(end) => {
                put(&mut job, &text[at..i], plain, false);
                put(&mut job, &text[i..end], colour, italics);
                at = end;
                i = end;
            }
            _ => i += 1,
        }
    }
    put(&mut job, &text[at..], plain, false);
    job
}

// ---- The Expression Language menu ---------------------------------------------------------

/// After Effects' Expression Language menu, as far as Wavy-Flo's expressions
/// read it: what each entry puts in the text.
const LANGUAGE: &[(&str, &[&str])] = &[
    ("Global", &["thisComp", "thisLayer", "thisProperty", "time", "value", "posterizeTime(framesPerSecond)", "timeToFrames(t)", "framesToTime(frames)", "timeToTimecode(t)"]),
    (
        "Vector Math",
        &["add(vec1, vec2)", "sub(vec1, vec2)", "mul(vec, amount)", "div(vec, amount)", "clamp(value, limit1, limit2)", "dot(vec1, vec2)", "cross(vec1, vec2)", "normalize(vec)", "length(vec)", "length(point1, point2)", "lookAt(fromPoint, atPoint)"],
    ),
    ("Random Numbers", &["seedRandom(offset, true)", "random()", "random(maxValOrArray)", "random(minValOrArray, maxValOrArray)", "gaussRandom()", "gaussRandom(maxValOrArray)", "noise(valOrArray)"]),
    (
        "Interpolation",
        &["linear(t, tMin, tMax, value1, value2)", "linear(t, value1, value2)", "ease(t, tMin, tMax, value1, value2)", "ease(t, value1, value2)", "easeIn(t, tMin, tMax, value1, value2)", "easeOut(t, tMin, tMax, value1, value2)"],
    ),
    ("Color Conversion", &["rgbToHsl(rgbaArray)", "hslToRgb(hslaArray)", "hexToRgb(\"#FF8800\")"]),
    ("Other Math", &["degreesToRadians(degrees)", "radiansToDegrees(radians)"]),
    (
        "JavaScript Math",
        &["Math.abs(x)", "Math.sin(x)", "Math.cos(x)", "Math.tan(x)", "Math.atan2(y, x)", "Math.sqrt(x)", "Math.pow(x, y)", "Math.exp(x)", "Math.log(x)", "Math.min(a, b)", "Math.max(a, b)", "Math.floor(x)", "Math.ceil(x)", "Math.round(x)", "Math.PI"],
    ),
    (
        "Comp",
        &["thisComp.layer(index)", "thisComp.layer(\"name\")", "thisComp.numLayers", "thisComp.activeCamera", "thisComp.width", "thisComp.height", "thisComp.duration", "thisComp.frameDuration", "thisComp.marker"],
    ),
    (
        "Layer",
        &[
            "index",
            "inPoint",
            "outPoint",
            "marker",
            "thisLayer.name",
            "thisLayer.startTime",
            "thisLayer.hasParent",
            "thisLayer.parent",
            "thisLayer.enabled",
            "thisLayer.active",
            "thisLayer.width",
            "thisLayer.height",
            "thisLayer.sourceRectAtTime()",
            "thisLayer.text.sourceText",
            "effect(\"name\")(\"parameter\")",
        ],
    ),
    ("Layer Transform", &["transform.anchorPoint", "transform.position", "transform.scale", "transform.rotation", "transform.opacity", "transform.orientation", "transform.xRotation", "transform.yRotation"]),
    (
        "Layer Space Transforms",
        &[
            "thisLayer.toComp(point)",
            "thisLayer.fromComp(point)",
            "thisLayer.toWorld(point)",
            "thisLayer.fromWorld(point)",
            "thisLayer.toCompVec(vec)",
            "thisLayer.fromCompVec(vec)",
            "thisLayer.toWorldVec(vec)",
            "thisLayer.fromWorldVec(vec)",
        ],
    ),
    (
        "Property",
        &[
            "value",
            "valueAtTime(t)",
            "velocityAtTime(t)",
            "speedAtTime(t)",
            "wiggle(freq, amp)",
            "temporalWiggle(freq, amp)",
            "smooth(width, samples)",
            "loopIn(\"cycle\")",
            "loopOut(\"cycle\")",
            "loopInDuration(\"cycle\", duration)",
            "loopOutDuration(\"cycle\", duration)",
            "key(index)",
            "nearestKey(t)",
            "numKeys",
        ],
    ),
    ("Key", &["key(1).value", "key(1).time", "key(1).index"]),
    ("Marker Key", &["marker.key(1).time", "marker.key(1).duration", "marker.key(1).comment", "marker.numKeys", "marker.nearestKey(time)"]),
];

/// The menu shown; what was chosen, to be put in the text.
fn language_menu(ui: &mut egui::Ui) -> Option<String> {
    let mut chosen = None;
    for (heading, entries) in LANGUAGE {
        let shown = |ui: &mut egui::Ui| {
            for &entry in *entries {
                if ui.button(entry).clicked() {
                    chosen = Some(entry.to_string());
                    ui.close();
                }
            }
        };
        ui.menu_button(*heading, |ui| small::pushed(ui, shown));
    }
    ui.separator();
    ui.menu_button("Wavy-Flo Snippets", |ui| {
        egui::ScrollArea::vertical().max_height(360.0).show(ui, |ui| {
            for (name, snippet) in crate::expressions::IDIOMS {
                if ui.button(name).clicked() {
                    chosen = Some(snippet.to_string());
                    ui.close();
                }
            }
        });
    });
    chosen
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_text_for_a_property_driven_together() {
        let mut l = Layer::new();
        let (x, y) = (wavy_core::project::slot::POSITION_X, wavy_core::project::slot::POSITION_Y);
        edit::set_expression_text(&mut l.p[x], "wiggle(2, 30)");
        edit::set_expression_text(&mut l.p[y], "wiggle(2, 30)");
        assert_eq!(shared_text(&l, &[x, y]).as_deref(), Some("wiggle(2, 30)"));
        // The pick whip's, one a dimension, read as After Effects writes it.
        edit::set_expression_text(&mut l.p[x], "thisComp.layer(\"A\").transform.position[0]");
        edit::set_expression_text(&mut l.p[y], "thisComp.layer(\"A\").transform.position[1]");
        assert_eq!(shared_text(&l, &[x, y]).as_deref(), Some("thisComp.layer(\"A\").transform.position"));
        // Two of their own: none shared.
        edit::set_expression_text(&mut l.p[y], "time * 10");
        assert_eq!(shared_text(&l, &[x, y]), None);
    }

    #[test]
    fn code_is_coloured_by_what_it_is() {
        let job = highlight("var a = wiggle(2, 30); // shake\n\"text\"", &font());
        let coloured: Vec<(String, u32)> = job
            .sections
            .iter()
            .map(|s| {
                let c = s.format.color;
                (job.text[s.byte_range.start.0..s.byte_range.end.0].to_string(), u32::from(c.r()) << 16 | u32::from(c.g()) << 8 | u32::from(c.b()))
            })
            .collect();
        let of = |piece: &str| coloured.iter().find(|(t, _)| t == piece).map(|&(_, c)| c);
        assert_eq!(of("var"), Some(0x569CD6));
        assert_eq!(of("wiggle"), Some(0xDCDCAA));
        assert_eq!(of("2"), Some(0xB5CEA8));
        assert_eq!(of("// shake"), Some(0x6A9955));
        assert_eq!(of("\"text\""), Some(0xCE9178));
        assert_eq!(job.text, "var a = wiggle(2, 30); // shake\n\"text\"");
    }

    /// Every entry names what the language knows (its words to fill in --
    /// `freq`, `amp` -- are After Effects' and are written over).
    #[test]
    fn every_language_entry_names_what_is_known() {
        for (_, entries) in LANGUAGE {
            for entry in *entries {
                let head: String = entry.chars().take_while(|c| c.is_ascii_alphanumeric() || *c == '_').collect();
                assert!(known(&head) || ["thisComp", "thisLayer", "thisProperty", "Math", "text", "transform", "value", "time"].contains(&head.as_str()), "{entry}: {head} is not known");
                // Read, once its words to fill in are numbers (whole words,
                // never one after a dot: `thisComp.width` is a member).
                const PLACEHOLDERS: [&str; 36] = [
                    "framesPerSecond", "t", "frames", "vec1", "vec2", "vec", "amount", "limit1", "limit2", "point", "point1", "point2", "fromPoint", "atPoint", "offset", "maxValOrArray",
                    "minValOrArray", "valOrArray", "tMin", "tMax", "value1", "value2", "rgbaArray", "hslaArray", "degrees", "radians", "x", "y", "a", "b", "index", "freq", "amp", "width",
                    "samples", "duration",
                ];
                let (mut filled, mut word, mut after_dot) = (String::new(), String::new(), false);
                let flush = |word: &mut String, filled: &mut String, after_dot: bool| {
                    filled.push_str(if !after_dot && PLACEHOLDERS.contains(&word.as_str()) { "1" } else { word.as_str() });
                    word.clear();
                };
                for c in entry.chars() {
                    if c.is_ascii_alphanumeric() || c == '_' {
                        word.push(c);
                    } else {
                        flush(&mut word, &mut filled, after_dot);
                        after_dot = c == '.';
                        filled.push(c);
                    }
                }
                flush(&mut word, &mut filled, after_dot);
                let units: Vec<u16> = filled.encode_utf16().collect();
                assert!(wavy_core::expr::compile(&units).is_ok(), "{entry} (as {filled}) does not read");
            }
        }
    }
}
