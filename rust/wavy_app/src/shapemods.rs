//! Shape Setup's modifiers in the Timeline (wavy_render::modifiers says what
//! they are). Each one in use has a heading of its own, in the order the
//! outline goes through them: a little picture of what it does, its name, an
//! eye that switches it off with its settings kept, and -- folded -- what it
//! is set to, read at a glance. The Shape Setup heading's Add puts one on; a
//! modifier's menu switches it, sets it back to rest, takes it off, or gives
//! it a ready look (Draw On, Marching Ants, Electric...). After Effects lists
//! its shape operators so; Wavy-Flo keeps one of each, in a fixed order, and
//! says what each is set to without opening it.

use std::sync::Arc;

use eframe::egui::{self, Align2, Color32, FontId, Pos2, Rect, Sense, Shape, Stroke, Vec2};
use wavy_core::keys;
use wavy_core::project::{slot, Expression, Json, Layer, Object, Scene, Wtf8};
use wavy_render::modifiers::{self as mods, Modifier, MODIFIERS};

use crate::app::State;
use crate::theme;
use crate::timeline::Places;
use crate::tlpaint;
use crate::touch::small;

/// Where a property row's values begin: a folded heading says there what its
/// modifier is set to, and the Shape Setup heading has its Add there.
const VALUES: f32 = 240.0;

// ---- Changing them --------------------------------------------------------------

fn set_list(l: &mut Layer, key: &str, ids: Vec<String>) {
    if ids.is_empty() {
        l.extra.remove(key);
    } else {
        l.extra.insert(key, Json::Array(ids.into_iter().map(|t| Json::String(t.as_str().into())).collect()));
    }
}

fn with(l: &Layer, key: &str, id: &str, on: bool) -> Vec<String> {
    let mut ids: Vec<String> = mods::listed(l, key).into_iter().filter(|t| t != id).collect();
    if on {
        ids.push(id.to_string());
    }
    ids
}

/// Its heading folded or opened (kept with the layer, as the other folds).
pub(crate) fn set_open(l: &mut Layer, id: &str, open: bool) {
    let mut o = l.extra.get(mods::OPEN).and_then(Json::as_object).cloned().unwrap_or_else(Object::new);
    o.insert(id, Json::Bool(open));
    l.extra.insert(mods::OPEN, Json::Object(o));
}

pub(crate) fn toggle_open(l: &mut Layer, id: &str) {
    let open = mods::is_open(l, id);
    set_open(l, id, !open);
}

/// Its settings back at rest: keys and expressions gone.
fn rest(l: &mut Layer, m: &Modifier) {
    for &(p, at_rest) in m.settings {
        let c = &mut l.p[p];
        c.keys.edit(|list| list.clear());
        c.expression = Expression::none();
        c.base = at_rest;
    }
}

/// The layer changed, one undo step -- not when it is locked, which is said.
fn changed(s: &mut State, li: usize, f: impl FnOnce(&mut Layer)) -> bool {
    let Some(l) = s.scene.layers.get(li) else { return false };
    if l.locked {
        s.status = crate::timeline::locked_words(l);
        return false;
    }
    s.change(|scene| f(Arc::make_mut(&mut scene.layers[li])));
    true
}

/// Put on: added, on, its heading open -- one undo step.
pub(crate) fn add(s: &mut State, li: usize, id: &str) {
    let Some(m) = mods::by_id(id) else { return };
    let done = changed(s, li, |l| {
        let added = with(l, mods::ADDED, id, true);
        set_list(l, mods::ADDED, added);
        let off = with(l, mods::OFF, id, false);
        set_list(l, mods::OFF, off);
        set_open(l, id, true);
        l.contents_expanded = true;
    });
    if done {
        s.status = format!("{} added: {}.", m.name, m.what.to_lowercase());
    }
}

/// Taken off: its settings back at rest, its heading gone.
pub(crate) fn remove(s: &mut State, li: usize, id: &str) {
    let Some(m) = mods::by_id(id) else { return };
    let done = changed(s, li, |l| {
        rest(l, m);
        for key in [mods::ADDED, mods::OFF] {
            let left = with(l, key, id, false);
            set_list(l, key, left);
        }
    });
    if done {
        s.status = format!("{} removed.", m.name);
    }
}

/// Back at rest, still shown.
pub(crate) fn reset(s: &mut State, li: usize, id: &str) {
    let Some(m) = mods::by_id(id) else { return };
    changed(s, li, |l| {
        rest(l, m);
        let added = with(l, mods::ADDED, id, true);
        set_list(l, mods::ADDED, added);
    });
}

/// Switched off (its settings kept, the picture going round it) or on.
pub(crate) fn switch(s: &mut State, li: usize, id: &str) {
    let Some(m) = mods::by_id(id) else { return };
    let mut now_off = false;
    let done = changed(s, li, |l| {
        now_off = !mods::is_off(l, id);
        let off = with(l, mods::OFF, id, now_off);
        set_list(l, mods::OFF, off);
        // Kept on show while off, whatever its settings.
        let added = with(l, mods::ADDED, id, true);
        set_list(l, mods::ADDED, added);
    });
    if done {
        s.status = format!("{} {}.", m.name, if now_off { "switched off (its settings kept)" } else { "on" });
    }
}

/// A ready look given from the playhead, one undo step -- not on a locked
/// layer, which is said.
pub(crate) fn give(s: &mut State, li: usize, id: &str, look: &str) {
    let Some(m) = mods::by_id(id) else { return };
    let Some(l) = s.scene.layers.get(li) else { return };
    if l.locked {
        s.status = crate::timeline::locked_words(l);
        return;
    }
    let fps = f64::from(s.scene.fps.max(1));
    let t = (s.scene.frame - l.start).round();
    s.change(|scene| give_look(scene, li, id, look, t, fps));
    s.status = format!("{}: {look}.", m.name);
}

// ---- Ready looks ------------------------------------------------------------------

/// The looks a modifier offers, in its menu.
pub(crate) fn looks(id: &str) -> &'static [&'static str] {
    match id {
        "trim" => &["Draw On", "Draw Off", "Draw On and Off", "Trace"],
        "dashes" => &["Dashed", "Dotted", "Marching Ants"],
        "wiggle" => &["Gentle", "Jittery", "Electric"],
        "zigzag" => &["Fine Ridges", "Bold Ridges"],
        "round" => &["Soft Corners", "Very Round"],
        "pucker" => &["Bloat", "Pucker"],
        "twist" => &["Quarter Turn", "Swirl"],
        "offset" => &["Grow", "Shrink"],
        "taper" => &["Pointed Ends", "Brush Stroke"],
        _ => &[],
    }
}

/// A curve keyed from `a` at `from` to `b` at `to`, the first key eased so.
fn keyed(l: &mut Layer, p: usize, (from, a): (f64, f64), (to, b): (f64, f64), ease: &str) {
    let c = &mut l.p[p];
    c.expression = Expression::none();
    c.keys.edit(|list| {
        keys::set(list, from, a);
        keys::set(list, to, b);
        for k in list.keys_mut() {
            if (k.frame - from).abs() < 1e-9 {
                k.ease = keys::ease_by_name(ease);
                k.custom = false;
            }
        }
    });
}

fn set(l: &mut Layer, values: &[(usize, f64)]) {
    for &(p, v) in values {
        let c = &mut l.p[p];
        c.keys.edit(|list| list.clear());
        c.expression = Expression::none();
        c.base = v;
    }
}

fn driven(l: &mut Layer, p: usize, text: &str) {
    crate::edit::set_expression_text(&mut l.p[p], text);
}

/// The look `look` given to modifier `id` of the layer, from layer frame `t`
/// for those that move (a second at `fps`): put on, on, at rest first.
pub(crate) fn give_look(scene: &mut Scene, li: usize, id: &str, look: &str, t: f64, fps: f64) {
    let Some(m) = mods::by_id(id) else { return };
    let l = Arc::make_mut(&mut scene.layers[li]);
    rest(l, m);
    let second = t + fps.max(1.0);
    match (id, look) {
        ("trim", "Draw On") => keyed(l, slot::SHAPE_TRIM_END, (t, 0.0), (second, 100.0), "easeInOut"),
        ("trim", "Draw Off") => keyed(l, slot::SHAPE_TRIM_START, (t, 0.0), (second, 100.0), "easeInOut"),
        ("trim", "Draw On and Off") => {
            keyed(l, slot::SHAPE_TRIM_END, (t, 0.0), (second, 100.0), "easeInOut");
            keyed(l, slot::SHAPE_TRIM_START, (t + fps * 0.35, 0.0), (second + fps * 0.35, 100.0), "easeInOut");
        }
        ("trim", "Trace") => {
            set(l, &[(slot::SHAPE_TRIM_END, 25.0)]);
            driven(l, slot::SHAPE_TRIM_OFFSET, "time * 180");
        }
        ("dashes", "Dashed") => set(l, &[(slot::SHAPE_DASH, 12.0), (slot::SHAPE_DASH_GAP, 8.0)]),
        ("dashes", "Dotted") => {
            set(l, &[(slot::SHAPE_DASH, 0.5), (slot::SHAPE_DASH_GAP, 10.0)]);
            // Dots want round ends.
            l.shape_stroke_cap = 0;
        }
        ("dashes", "Marching Ants") => {
            set(l, &[(slot::SHAPE_DASH, 8.0), (slot::SHAPE_DASH_GAP, 8.0)]);
            driven(l, slot::SHAPE_DASH_OFFSET, "time * -32");
        }
        ("wiggle", "Gentle") => set(l, &[(slot::SHAPE_WIGGLE_SIZE, 4.0), (slot::SHAPE_WIGGLE_DETAIL, 3.0), (slot::SHAPE_WIGGLE_SPEED, 1.5)]),
        ("wiggle", "Jittery") => set(l, &[(slot::SHAPE_WIGGLE_SIZE, 8.0), (slot::SHAPE_WIGGLE_DETAIL, 6.0), (slot::SHAPE_WIGGLE_SPEED, 6.0)]),
        ("wiggle", "Electric") => set(l, &[(slot::SHAPE_WIGGLE_SIZE, 14.0), (slot::SHAPE_WIGGLE_DETAIL, 12.0), (slot::SHAPE_WIGGLE_SPEED, 18.0)]),
        ("zigzag", "Fine Ridges") => set(l, &[(slot::SHAPE_ZIG_ZAG_SIZE, 4.0), (slot::SHAPE_ZIG_ZAG_RIDGES, 10.0)]),
        ("zigzag", "Bold Ridges") => set(l, &[(slot::SHAPE_ZIG_ZAG_SIZE, 14.0), (slot::SHAPE_ZIG_ZAG_RIDGES, 3.0)]),
        ("round", "Soft Corners") => set(l, &[(slot::SHAPE_ROUND_CORNERS, 8.0)]),
        ("round", "Very Round") => set(l, &[(slot::SHAPE_ROUND_CORNERS, 40.0)]),
        ("pucker", "Bloat") => set(l, &[(slot::SHAPE_PUCKER_BLOAT, 40.0)]),
        ("pucker", "Pucker") => set(l, &[(slot::SHAPE_PUCKER_BLOAT, -40.0)]),
        ("twist", "Quarter Turn") => set(l, &[(slot::SHAPE_TWIST, 90.0)]),
        ("twist", "Swirl") => set(l, &[(slot::SHAPE_TWIST, 360.0)]),
        ("offset", "Grow") => set(l, &[(slot::SHAPE_OFFSET_PATH, 10.0)]),
        ("offset", "Shrink") => set(l, &[(slot::SHAPE_OFFSET_PATH, -10.0)]),
        ("taper", "Pointed Ends") => set(
            l,
            &[(slot::SHAPE_TAPER_START_LENGTH, 30.0), (slot::SHAPE_TAPER_END_LENGTH, 30.0), (slot::SHAPE_TAPER_START_EASE, 50.0), (slot::SHAPE_TAPER_END_EASE, 50.0)],
        ),
        ("taper", "Brush Stroke") => set(
            l,
            &[
                (slot::SHAPE_TAPER_START_LENGTH, 12.0),
                (slot::SHAPE_TAPER_END_LENGTH, 60.0),
                (slot::SHAPE_TAPER_START_WIDTH, 35.0),
                (slot::SHAPE_TAPER_START_EASE, 30.0),
                (slot::SHAPE_TAPER_END_EASE, 60.0),
            ],
        ),
        _ => {}
    }
    let added = with(l, mods::ADDED, id, true);
    set_list(l, mods::ADDED, added);
    let off = with(l, mods::OFF, id, false);
    set_list(l, mods::OFF, off);
    set_open(l, id, true);
}

// ---- What a folded heading says ---------------------------------------------------------

fn number(v: f64) -> String {
    crate::params::written(v, if (v - v.round()).abs() < 1e-6 { 0 } else { 1 })
}

fn signed(v: f64) -> String {
    if v > 0.0 {
        format!("+{}", number(v))
    } else if v < 0.0 {
        format!("\u{2212}{}", number(-v))
    } else {
        number(v)
    }
}

/// What modifier `m` is set to at layer frame `t`, in a few words.
pub(crate) fn summary(l: &Layer, m: &Modifier, t: f64) -> String {
    let v = |p: usize| l.p[p].keyed_at(t);
    match m.id {
        "pucker" => format!("{} %", signed(v(slot::SHAPE_PUCKER_BLOAT))),
        "zigzag" => format!("{} px \u{b7} {} ridges", number(v(slot::SHAPE_ZIG_ZAG_SIZE)), number(v(slot::SHAPE_ZIG_ZAG_RIDGES))),
        "twist" => format!("{}\u{b0}", signed(v(slot::SHAPE_TWIST))),
        "round" => format!("{} px", number(v(slot::SHAPE_ROUND_CORNERS))),
        "wiggle" => format!(
            "{} px \u{b7} detail {} \u{b7} {}/s",
            number(v(slot::SHAPE_WIGGLE_SIZE)),
            number(v(slot::SHAPE_WIGGLE_DETAIL)),
            number(v(slot::SHAPE_WIGGLE_SPEED))
        ),
        "offset" => format!("{} px", signed(v(slot::SHAPE_OFFSET_PATH))),
        "trim" => {
            let turn = v(slot::SHAPE_TRIM_OFFSET);
            let mut said = format!("{} % \u{2192} {} %", number(v(slot::SHAPE_TRIM_START)), number(v(slot::SHAPE_TRIM_END)));
            if turn != 0.0 {
                said += &format!(" \u{b7} {}\u{b0}", signed(turn));
            }
            said
        }
        "dashes" => {
            let mut said = format!("dash {} \u{b7} gap {}", number(v(slot::SHAPE_DASH)), number(v(slot::SHAPE_DASH_GAP)));
            let shift = v(slot::SHAPE_DASH_OFFSET);
            if shift != 0.0 {
                said += &format!(" \u{b7} {}", signed(shift));
            }
            said
        }
        "taper" => format!("start {} % \u{b7} end {} %", number(v(slot::SHAPE_TAPER_START_LENGTH)), number(v(slot::SHAPE_TAPER_END_LENGTH))),
        _ => String::new(),
    }
}

// ---- The headings ------------------------------------------------------------------------

/// A little picture of what modifier `id` does, about 14 by 10 at `c`.
pub(crate) fn icon(painter: &egui::Painter, id: &str, c: Pos2, ink: Color32) {
    let pen = Stroke::new(1.3, ink);
    let at = |x: f32, y: f32| c + Vec2::new(x, y);
    match id {
        "pucker" => {
            let points: Vec<Pos2> = (0..=32)
                .map(|k| {
                    let a = k as f32 / 32.0 * std::f32::consts::TAU;
                    let r = 5.0 - 1.8 * (4.0 * a).cos();
                    at(r * a.cos(), r * a.sin())
                })
                .collect();
            painter.add(Shape::line(points, pen));
        }
        "zigzag" => {
            painter.add(Shape::line(vec![at(-7.0, 3.0), at(-4.5, -3.0), at(-1.5, 3.0), at(1.5, -3.0), at(4.5, 3.0), at(7.0, -3.0)], pen));
        }
        "twist" => {
            let points: Vec<Pos2> = (0..=28)
                .map(|k| {
                    let u = k as f32 / 28.0;
                    let a = u * 1.6 * std::f32::consts::TAU;
                    at(u * 6.0 * a.cos(), u * 6.0 * a.sin())
                })
                .collect();
            painter.add(Shape::line(points, pen));
        }
        "round" => {
            painter.add(Shape::line(vec![at(-6.0, 5.0), at(-6.0, -1.0)], pen));
            let arc: Vec<Pos2> = (0..=10)
                .map(|k| {
                    let a = std::f32::consts::PI + k as f32 / 10.0 * std::f32::consts::FRAC_PI_2;
                    at(-1.0 + 5.0 * a.cos(), -1.0 + 5.0 * a.sin())
                })
                .collect();
            painter.add(Shape::line(arc, pen));
            painter.add(Shape::line(vec![at(-1.0, -6.0), at(6.0, -6.0)], pen));
        }
        "wiggle" => {
            let points: Vec<Pos2> = (0..=24).map(|k| at(-7.0 + 14.0 * k as f32 / 24.0, 3.0 * (k as f32 / 24.0 * 3.0 * std::f32::consts::TAU).sin())).collect();
            painter.add(Shape::line(points, pen));
        }
        "offset" => {
            painter.rect_stroke(Rect::from_center_size(c, Vec2::new(6.0, 6.0)), 0.0, pen, egui::StrokeKind::Middle);
            painter.rect_stroke(Rect::from_center_size(c, Vec2::new(12.0, 11.0)), 2.0, Stroke::new(1.0, ink.gamma_multiply(0.7)), egui::StrokeKind::Middle);
        }
        "trim" => {
            painter.line_segment([at(-7.0, 2.0), at(1.0, 2.0)], Stroke::new(2.0, ink));
            painter.line_segment([at(3.0, 2.0), at(7.0, 2.0)], Stroke::new(1.0, ink.gamma_multiply(0.45)));
            painter.circle_filled(at(1.0, 2.0), 1.8, ink);
            painter.line_segment([at(-2.0, -4.0), at(1.0, 0.5)], pen);
        }
        "dashes" => {
            for x in [-7.0, -2.0, 3.0] {
                painter.line_segment([at(x, 0.0), at(x + 3.0, 0.0)], Stroke::new(2.0, ink));
            }
        }
        "taper" => {
            painter.add(Shape::convex_polygon(vec![at(-7.0, -0.4), at(0.0, -2.6), at(7.0, -0.2), at(7.0, 0.2), at(0.0, 2.6), at(-7.0, 0.4)], ink, Stroke::NONE));
        }
        _ => {}
    }
}

/// The colour a modifier's picture is drawn in: what changes the outline,
/// what draws part of it, what shapes the stroke.
pub(crate) fn tint(id: &str) -> u32 {
    match id {
        "trim" => 0x7FE0A8,
        "dashes" | "taper" => 0xFFB86B,
        _ => 0x8FB8FF,
    }
}

/// Where a modifier heading's name starts, past its picture.
pub(crate) const NAME_PAST_PICTURE: f32 = 20.0;

/// The Shape Setup heading's Add, and a modifier heading's eye, picture and
/// (folded) settings, over what `section_heading` drew.
#[allow(clippy::too_many_arguments)]
pub(crate) fn heading_cells(ui: &mut egui::Ui, s: &mut State, painter: &egui::Painter, places: Places, li: usize, section: u8, key: &Wtf8, top: f32, h: f32) {
    let Some(l) = s.scene.layers.get(li).cloned() else { return };
    let mid = top + h / 2.0;
    let Places { eye, under, values } = places;
    let values = small::pick(values, under + VALUES);
    let reach = small::pick(Vec2::new(24.0, h), Vec2::splat(15.0));
    let salt = ui.scope_id().with(("shape modifiers", li, section, key.to_string()));
    match section {
        4 => {
            let text = "+ Add Modifier";
            let at = Pos2::new(values, mid);
            let width = 92.0;
            let hit = ui.interact(Rect::from_min_size(Pos2::new(at.x - 2.0, top + 2.0), Vec2::new(width, h - 4.0)), salt.with("add"), Sense::click());
            let ink = theme::hex(if hit.hovered() { 0x6CB6FF } else { 0x2D8CFF });
            painter.text(at, Align2::LEFT_CENTER, text, FontId::proportional(11.0), ink);
            let hit = hit.on_hover_text("Put a modifier on the shape: they work on the outline in the order listed");
            egui::Popup::menu(&hit).show(|ui| small::pushed(ui, |ui| add_menu(ui, s, li, &l)));
        }
        18 => {
            let id = key.to_string();
            let Some(m) = mods::by_id(&id) else { return };
            let off = mods::is_off(&l, &id);
            // The eye: off, the picture goes round it; its settings stay.
            tlpaint::eye(painter, eye, mid, !off);
            let eye = ui.interact(Rect::from_center_size(Pos2::new(eye, mid), reach), salt.with("eye"), Sense::click());
            if eye.on_hover_text(if off { "Switch the modifier on" } else { "Switch the modifier off (its settings kept)" }).clicked() {
                switch(s, li, &id);
            }
            let ink = theme::hex(tint(&id));
            icon(painter, &id, Pos2::new(under + crate::timeline::inward(88.0) + 14.0 + 8.0, mid), if off { ink.gamma_multiply(0.35) } else { ink });
            if !mods::is_open(&l, &id) && !small::now() {
                let t = s.scene.frame - l.start;
                let said = if off { format!("off \u{b7} {}", summary(&l, m, t)) } else { summary(&l, m, t) };
                painter.text(Pos2::new(values, mid), Align2::LEFT_CENTER, said, FontId::proportional(11.0), theme::hex(if off { 0x50546A } else { 0x7A7A94 }));
            }
        }
        _ => {}
    }
}

/// The modifiers to put on: those not on yet, each with what it does.
pub(crate) fn add_menu(ui: &mut egui::Ui, s: &mut State, li: usize, l: &Layer) {
    for m in &MODIFIERS {
        let on = mods::in_use(l, m);
        let button = ui.add_enabled(!on, egui::Button::new(m.name)).on_hover_text(m.what).on_disabled_hover_text("On the shape already");
        if button.clicked() {
            add(s, li, m.id);
            ui.close();
        }
    }
}

/// A modifier heading's menu: on or off, its ready looks, back to rest, off
/// the shape.
pub(crate) fn menu(ui: &mut egui::Ui, s: &mut State, li: usize, key: &Wtf8) {
    let id = key.to_string();
    let Some(m) = mods::by_id(&id) else {
        ui.close();
        return;
    };
    let off = s.scene.layers.get(li).is_some_and(|l| mods::is_off(l, &id));
    if ui.button(if off { "Switch On" } else { "Switch Off" }).clicked() {
        switch(s, li, &id);
        ui.close();
    }
    let ready = looks(&id);
    if !ready.is_empty() {
        ui.menu_button("Looks", |ui| {
            for &look in ready {
                if ui.button(look).clicked() {
                    give(s, li, &id, look);
                    ui.close();
                }
            }
        });
    }
    ui.separator();
    if ui.button("Reset").on_hover_text("Its settings back at rest, keys and expressions gone").clicked() {
        reset(s, li, &id);
        ui.close();
    }
    if ui.button(format!("Remove {}", m.name)).clicked() {
        remove(s, li, &id);
        ui.close();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shape_state() -> State {
        let mut s = State::for_tests();
        s.change(|scene| {
            scene.layers.clear();
            crate::edit::add_layer(scene, "star", &Wtf8::new());
        });
        s
    }

    #[test]
    fn modifiers_go_on_switch_off_and_come_off() {
        let mut s = shape_state();
        let trim = mods::by_id("trim").unwrap();
        assert!(!mods::in_use(&s.scene.layers[0], trim));
        add(&mut s, 0, "trim");
        assert!(mods::in_use(&s.scene.layers[0], trim) && mods::is_open(&s.scene.layers[0], "trim"));
        Arc::make_mut(&mut s.scene.layers[0]).p[slot::SHAPE_TRIM_END].base = 40.0;
        switch(&mut s, 0, "trim");
        assert!(mods::is_off(&s.scene.layers[0], "trim"));
        assert_eq!(s.scene.layers[0].p[slot::SHAPE_TRIM_END].base, 40.0, "its settings kept");
        switch(&mut s, 0, "trim");
        assert!(!mods::is_off(&s.scene.layers[0], "trim"));
        remove(&mut s, 0, "trim");
        assert!(!mods::in_use(&s.scene.layers[0], trim));
        assert_eq!(s.scene.layers[0].p[slot::SHAPE_TRIM_END].base, 100.0, "back at rest");
        s.undo();
        assert_eq!(s.scene.layers[0].p[slot::SHAPE_TRIM_END].base, 40.0, "one step to undo");
    }

    #[test]
    fn a_locked_layer_keeps_its_modifiers() {
        let mut s = shape_state();
        Arc::make_mut(&mut s.scene.layers[0]).locked = true;
        add(&mut s, 0, "trim");
        give(&mut s, 0, "dashes", "Marching Ants");
        switch(&mut s, 0, "round");
        remove(&mut s, 0, "wiggle");
        let l = &s.scene.layers[0];
        assert!(MODIFIERS.iter().all(|m| !mods::in_use(l, m)), "nothing put on");
        assert!(l.extra.get(mods::ADDED).is_none() && l.extra.get(mods::OFF).is_none());
        assert!(l.p[slot::SHAPE_DASH_OFFSET].expression.is_empty() && l.p[slot::SHAPE_DASH].base == 0.0);
        assert_eq!(s.status, crate::timeline::locked_words(l));
    }

    #[test]
    fn looks_are_given_and_said_folded() {
        let mut s = shape_state();
        s.change(|scene| give_look(scene, 0, "trim", "Draw On", 0.0, 30.0));
        let l = &s.scene.layers[0];
        let end = &l.p[slot::SHAPE_TRIM_END];
        assert_eq!((end.keys.len(), end.keyed_at(0.0), end.keyed_at(30.0)), (2, 0.0, 100.0));
        assert_eq!(summary(l, mods::by_id("trim").unwrap(), 30.0), format!("{} % \u{2192} {} %", number(0.0), number(100.0)));
        s.change(|scene| give_look(scene, 0, "dashes", "Marching Ants", 0.0, 30.0));
        let l = &s.scene.layers[0];
        assert!(!l.p[slot::SHAPE_DASH_OFFSET].expression.is_empty());
        assert_eq!(summary(l, mods::by_id("dashes").unwrap(), 0.0), format!("dash {} \u{b7} gap {}", number(8.0), number(8.0)));
        // Every look of every modifier does something.
        for m in &MODIFIERS {
            for &look in looks(m.id) {
                let mut scene = shape_state().scene;
                give_look(&mut scene, 0, m.id, look, 0.0, 30.0);
                let l = &scene.layers[0];
                let moved = m.settings.iter().any(|&(p, at_rest)| l.p[p].base != at_rest || !l.p[p].keys.is_empty() || !l.p[p].expression.is_empty());
                assert!(moved, "{} {look} changes nothing", m.name);
            }
        }
    }
}
