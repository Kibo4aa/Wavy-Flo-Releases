//! A property's menu (the timeline's property row menu, main.cpp): its
//! expression added or edited, switched on or off, removed; its dimensions
//! separated; its value at the playhead copied, and pasted onto another
//! property or layer -- in the timeline and in Effect Controls alike.

use std::sync::Arc;

use eframe::egui;
use wavy_core::edit;
use wavy_core::project::frame::Frames;
use wavy_core::project::{slot, Wtf8, PROPERTY_COUNT};

use crate::app::State;
use crate::menus::item;

/// A value copied (valueClipboard): what it was, and from where.
#[derive(Clone, Debug)]
pub struct ValueCopy {
    pub name: String,
    /// Each number copied: its property, an extra curve's id (found again by
    /// it on another layer), and its value.
    pub values: Vec<(usize, Option<Wtf8>, f64)>,
}

/// The dimension group a property is in, and the layer's switch for it.
fn separate_switch(l: &mut wavy_core::project::Layer, index: usize) -> Option<&mut bool> {
    match index {
        slot::POSITION_X | slot::POSITION_Y | slot::POSITION_Z => Some(&mut l.separate_position),
        slot::SCALE_X | slot::SCALE_Y | slot::SCALE_Z => Some(&mut l.separate_scale),
        slot::ANCHOR_X | slot::ANCHOR_Y | slot::ANCHOR_Z => Some(&mut l.separate_anchor),
        slot::ROTATION | slot::ROTATION_X | slot::ROTATION_Y if l.three_d => Some(&mut l.separate_rotation),
        _ => None,
    }
}

/// The menu of property `index` of layer `li`, named `name`.
pub fn menu(ui: &mut egui::Ui, s: &mut State, li: usize, index: usize, name: &str) {
    let Some(p) = s.scene.layers.get(li).and_then(|l| l.at(index)) else { return };
    let (has, on) = (p.has_expression(), p.expression_on);
    if ui.button(if has { "Edit Expression" } else { "Add Expression" }).clicked() {
        let rows = s.scene.layers.get(li).map(|l| crate::keyassist::paired(l, index)).unwrap_or_default();
        // In its row in the Timeline (After Effects'), else the dialog.
        if !crate::exprfield::start(s, li, &rows) {
            crate::expressions::open(s, li, rows);
        }
        ui.close();
    }
    if has {
        let mut enabled = on;
        if ui.checkbox(&mut enabled, "Enable Expression").clicked() {
            s.change(|scene| {
                if let Some(p) = Arc::make_mut(&mut scene.layers[li]).at_mut(index) {
                    p.expression_on = enabled;
                }
            });
            ui.close();
        }
        if ui.button("Remove Expression").clicked() {
            s.change(|scene| edit::set_expression(scene, li, index, ""));
            ui.close();
        }
    }
    let mut probe = (*s.scene.layers[li]).clone();
    if let Some(separate) = separate_switch(&mut probe, index).map(|b| *b) {
        ui.separator();
        let mut apart = separate;
        if ui.checkbox(&mut apart, "Separate Dimensions").clicked() {
            s.change(|scene| {
                if let Some(b) = separate_switch(Arc::make_mut(&mut scene.layers[li]), index) {
                    *b = apart;
                }
            });
            ui.close();
        }
    }
    control_entries(ui, s, li, index);
    ui.separator();
    let rows = s.scene.layers.get(li).map(|l| crate::keyassist::paired(l, index)).unwrap_or_default();
    if item(ui, "Copy Keyframes\tCtrl+C", !s.keys.is_empty()) {
        s.copy();
        ui.close();
    }
    if item(ui, "Paste Keyframes\tCtrl+V", !s.key_clipboard.keys.is_empty()) {
        s.paste();
        ui.close();
    }
    if ui.button("Copy Value").clicked() {
        copy_value(s, li, &rows, name);
        ui.close();
    }
    if ui.add_enabled(s.value_clipboard.is_some(), egui::Button::new("Paste Value")).clicked() {
        paste_value(s, Some((li, rows.clone())));
        ui.close();
    }
    if ui.add_enabled(has, egui::Button::new("Copy Expression Only")).clicked() {
        crate::expressions::copy(s, li, &rows, false);
        ui.close();
    }
    if ui.button("Copy with Property Link").clicked() {
        crate::expressions::copy(s, li, &rows, true);
        ui.close();
    }
    if ui.add_enabled(s.expression_clipboard.is_some(), egui::Button::new("Paste Expression")).clicked() {
        crate::expressions::paste(s, Some((li, rows.clone())));
        ui.close();
    }
    // An instance's own value for a control of its template.
    if let Some(control) = crate::essential::own_curve_control(&s.scene.layers[li], index) {
        ui.separator();
        if ui.button("Revert to Master").clicked() {
            crate::essential::revert(s, li, &control);
            ui.close();
        }
        if ui.button("Push Override to Master").clicked() {
            crate::essential::push(s, li, &control);
            ui.close();
        }
    }
    ui.separator();
    if item(ui, "Stretch / Shrink Keyframes\u{2026}\tAlt+S", s.keys.len() >= 2) {
        s.stretch_keys_dialog();
        ui.close();
    }
    if ui.add_enabled(s.keys.len() >= 2, egui::Button::new("Time-Reverse Keyframes")).clicked() {
        s.reverse_keys();
        ui.close();
    }
}

/// An Expression Control's row: its name and its going.
fn control_entries(ui: &mut egui::Ui, s: &mut State, li: usize, index: usize) {
    let Some(l) = s.scene.layers.get(li) else { return };
    let Some(curve) = index.checked_sub(PROPERTY_COUNT).and_then(|at| l.extra_curve_ids.get(at)).map(|c| c.to_string()) else { return };
    let mut parts = curve.split('/');
    if parts.next() != Some("Control") {
        return;
    }
    let uid = Wtf8::from(parts.next().unwrap_or(""));
    let name = edit::expression_controls(l).into_iter().find(|c| c.uid == uid).map(|c| c.name.to_string()).unwrap_or_default();
    ui.separator();
    if ui.button("Rename Control...").clicked() {
        ui.close();
        if let Some(next) = wavy_script::dialogs::prompt("Name (as effect(\"...\") reads it):", &name, "Rename Control") {
            let next = next.trim().to_string();
            if !next.is_empty() && next != name {
                s.change(|scene| {
                    edit::rename_expression_control(Arc::make_mut(&mut scene.layers[li]), &uid, &next);
                });
            }
        }
    }
    if ui.button("Remove Control").clicked() {
        ui.close();
        s.change(|scene| {
            edit::remove_expression_control(Arc::make_mut(&mut scene.layers[li]), &uid);
        });
        s.keys.clear();
    }
}

/// copyValue: the values of these properties at the playhead (Position's
/// where the layer is seen, on its path).
pub fn copy_value(s: &mut State, li: usize, props: &[usize], name: &str) -> bool {
    let Some(l) = s.scene.layers.get(li) else { return false };
    let t = s.scene.frame.round() - l.start;
    let frames = Frames::new(&s.scene);
    let seen = frames.local_position(li, t);
    let values: Vec<(usize, Option<Wtf8>, f64)> = props
        .iter()
        .copied()
        .filter(|&p| l.at(p).is_some())
        .map(|p| {
            let value = match p {
                slot::POSITION_X => seen.0,
                slot::POSITION_Y => seen.1,
                _ => frames.value(li, p as i32, t),
            };
            let extra = (p >= PROPERTY_COUNT).then(|| l.extra_curve_ids.get(p - PROPERTY_COUNT).cloned()).flatten();
            (p, extra, value)
        })
        .collect();
    if values.is_empty() {
        return false;
    }
    let mut name = name.to_string();
    if values.len() > 1 && name.ends_with(" X") {
        name.truncate(name.len() - 2);
    }
    let shown: Vec<String> = values.iter().map(|&(p, _, v)| wavy_core::edit::qt_g(if crate::timelinerows::percent(l, p) { v * 100.0 } else { v })).collect();
    s.status = format!("Copied {name}: {}", shown.join(", "));
    s.value_clipboard = Some(ValueCopy { name, values });
    s.copied_here();
    s.mask_clipboard.clear();
    s.expression_clipboard = None;
    s.effect_clipboard.clear();
    // The newest copy is what Paste puts down.
    s.clipboard.clear();
    s.key_clipboard = edit::KeyClipboard::default();
    true
}

/// Paste with a value copied (Ctrl+V): onto the property row picked, else the
/// same properties of each picked layer.
pub fn paste_value_on_picked(s: &mut State) -> usize {
    paste_value(s, None)
}

/// pasteValue: the values copied onto `onto` (a layer and its properties), at
/// the playhead -- keys there where animated. Only onto the same kind of
/// value: as many numbers, or the same transform. How many layers took it.
pub fn paste_value(s: &mut State, onto: Option<(usize, Vec<usize>)>) -> usize {
    let Some(copied) = s.value_clipboard.clone() else { return 0 };
    let targets: Vec<(usize, Vec<usize>)> = match onto.or_else(|| crate::rowpicks::value_row(s).map(|(li, props, _)| (li, props))) {
        Some(given) => vec![given],
        None => s
            .targets()
            .into_iter()
            .filter(|&li| !s.scene.layers[li].is_structure())
            .filter_map(|li| {
                let l = &s.scene.layers[li];
                let props: Option<Vec<usize>> = copied
                    .values
                    .iter()
                    .map(|(p, extra, _)| match extra {
                        Some(id) => l.extra_curve_ids.iter().position(|e| e == id).map(|at| PROPERTY_COUNT + at),
                        None => Some(*p),
                    })
                    .collect();
                props.map(|props| (li, props))
            })
            .collect(),
    };
    let Some(&(from, ref from_extra, _)) = copied.values.first() else { return 0 };
    let frame = s.scene.frame.round();
    let mut unlike = false;
    let usable: Vec<(usize, Vec<usize>, f64)> = targets
        .into_iter()
        .filter_map(|(li, props)| {
            let l = s.scene.layers.get(li)?;
            let first = *props.first()?;
            let alike = props.len() == copied.values.len() || (from_extra.is_none() && first < PROPERTY_COUNT && crate::timelinerows::group_of(from) == crate::timelinerows::group_of(first));
            unlike = unlike || !alike;
            let t = frame - l.start;
            (alike && t >= 0.0 && t < l.duration).then_some((li, props, t))
        })
        .collect();
    if usable.is_empty() {
        s.status = if unlike { format!("{} is not that kind of value.", copied.name) } else { format!("Select a layer, with the playhead over it, to paste {} onto.", copied.name) };
        return 0;
    }
    s.change(|scene| {
        for (li, props, t) in &usable {
            // Each number as it was copied.
            for (&p, (_, _, value)) in props.iter().zip(&copied.values) {
                edit::set_property(scene, *li, p, *t, *value);
            }
        }
    });
    s.status = format!("Pasted {} onto {} layer{}.", copied.name, usable.len(), if usable.len() == 1 { "" } else { "s" });
    usable.len()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A value copied from one layer's Opacity and pasted on another picked
    /// layer; an expression switched off and removed; Position separated.
    #[test]
    fn values_and_expressions() {
        let mut s = State::for_tests();
        edit::add_layer(&mut s.scene, "text", &Wtf8::new());
        edit::add_layer(&mut s.scene, "text", &Wtf8::new());
        Arc::make_mut(&mut s.scene.layers[1]).p[slot::OPACITY].base = 0.25;
        copy_value(&mut s, 1, &[slot::OPACITY], "Opacity");
        s.picked.insert(0);
        s.chosen = Some(0);
        s.paste();
        assert_eq!(s.scene.layers[0].p[slot::OPACITY].base, 0.25);
        s.change(|scene| edit::set_expression(scene, 0, slot::ROTATION, "time * 10"));
        assert!(s.scene.layers[0].p[slot::ROTATION].has_expression());
        s.change(|scene| edit::set_expression(scene, 0, slot::ROTATION, ""));
        assert!(!s.scene.layers[0].p[slot::ROTATION].has_expression());
        let mut l = (*s.scene.layers[0]).clone();
        assert!(separate_switch(&mut l, slot::POSITION_Y).is_some() && separate_switch(&mut l, slot::OPACITY).is_none());
        assert!(separate_switch(&mut l, slot::ROTATION).is_none(), "2D rotation has one dimension");
    }
}
