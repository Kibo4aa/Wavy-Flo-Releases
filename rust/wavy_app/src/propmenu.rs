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

/// Separate Dimensions: the value that property `index` of layer `li` is a dimension of -- of the
/// layer's own transform or of one stacked on it -- written apart, a row for each, or as one again.
fn separate(s: &mut State, li: usize, index: usize, apart: bool) {
    s.change(|scene| {
        let l = Arc::make_mut(&mut scene.layers[li]);
        if let Some(switch) = l.dimension(index).and_then(|d| l.separate_switch(d)) {
            *switch = apart;
        }
    });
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
    let l = &s.scene.layers[li];
    if let Some(mut apart) = l.dimension(index).and_then(|d| l.separated(d)) {
        ui.separator();
        if ui.checkbox(&mut apart, "Separate Dimensions").clicked() {
            separate(s, li, index, apart);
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
    }

    /// What the menu of the row of property `index` says.
    fn entries(s: &mut State, index: usize) -> Vec<String> {
        let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::Vec2::new(400.0, 800.0))), ..Default::default() };
        let mut out = egui::Context::default().run_ui(input, |ui| menu(ui, s, 0, index, "it"));
        out.textures_delta.clear();
        out.shapes.iter().filter_map(|c| if let egui::Shape::Text(t) = &c.shape { Some(t.galley.text().to_string()) } else { None }).collect()
    }

    /// Separate Dimensions is there for a transform stacked on the layer's own as for that: each
    /// has rows of its own then, keyed one by one, and the other is left as it is. A rotation, an
    /// Orientation and an Opacity are of one piece and have none.
    #[test]
    fn a_stacked_transforms_dimensions_are_separated_too() {
        let mut s = State::for_tests();
        edit::add_layer(&mut s.scene, "text", &Wtf8::new());
        let l = Arc::make_mut(&mut s.scene.layers[0]);
        (l.three_d, l.expanded, l.transform_expanded) = (true, true, true);
        let id = edit::add_additional_transform(l, "");
        let of = |s: &State, part: &str| s.scene.layers[0].find_extra(&wavy_core::project::transform_curve(&id, part)).unwrap();
        let apart = |s: &mut State, index: usize| entries(s, index).iter().any(|e| e == "Separate Dimensions");
        for own in [slot::POSITION_X, slot::SCALE_Y, slot::ANCHOR_Z] {
            assert!(apart(&mut s, own));
        }
        for part in ["PositionX", "ScaleY", "AnchorZ"] {
            let index = of(&s, part);
            assert!(apart(&mut s, index), "{part}");
        }
        for index in [slot::OPACITY, slot::ROTATION, slot::ORIENTATION_X, of(&s, "Rotation"), of(&s, "OrientationY")] {
            assert!(!apart(&mut s, index), "{index}");
        }

        let rows = |s: &State| {
            let rows = crate::timeline::rows_of(s);
            rows.iter().filter_map(|r| if let crate::timelinerows::Row::Property(p) = r { Some((p.name.clone(), p.axes.clone())) } else { None }).collect::<Vec<_>>()
        };
        let named = |s: &State, name: &str| rows(s).into_iter().filter(|(n, _)| n == name).map(|(_, axes)| axes).collect::<Vec<_>>();
        let [x, y, z] = ["PositionX", "PositionY", "PositionZ"].map(|part| of(&s, part));
        assert_eq!(named(&s, "Position"), [vec![slot::POSITION_X, slot::POSITION_Y, slot::POSITION_Z], vec![x, y, z]]);
        separate(&mut s, 0, y, true);
        assert_eq!(named(&s, "Position"), [[slot::POSITION_X, slot::POSITION_Y, slot::POSITION_Z]]);
        assert_eq!(["X Position", "Y Position", "Z Position"].map(|n| named(&s, n)), [[[x]], [[y]], [[z]]]);
        s.change(|scene| edit::set_animated(scene, 0, y, 0.0, 5.0, true));
        s.change(|scene| edit::set_property(scene, 0, y, 20.0, 90.0));
        assert_eq!([x, y, z].map(|p| s.scene.layers[0].at(p).unwrap().keys.len()), [0, 2, 0]);
        separate(&mut s, 0, x, false);
        assert_eq!(named(&s, "Position").len(), 2);
        // The step is taken back like any other.
        s.undo();
        assert!(s.scene.layers[0].additional_transforms[0].separate_position);
    }

    /// An Orientation is copied and pasted as the one thing it is: what it is at the playhead,
    /// and its keys, between which the other layer turns the same short way.
    #[test]
    fn an_orientation_is_copied_and_pasted_whole() {
        let mut s = State::for_tests();
        for _ in 0..2 {
            edit::add_layer(&mut s.scene, "text", &Wtf8::new());
        }
        s.scene.layers.iter_mut().for_each(|l| Arc::make_mut(l).three_d = true);
        let slots = wavy_core::orientation::SLOTS;
        s.change(|scene| {
            for (p, v) in slots.into_iter().zip([350.0, 0.0, 30.0]) {
                edit::set_property(scene, 1, p, 0.0, v);
            }
            for p in slots {
                let now = scene.layers[1].keyed_at(p, 10.0);
                edit::set_animated(scene, 1, p, 10.0, now, true);
            }
            edit::set_property(scene, 1, slots[0], 30.0, 10.0);
        });
        let at = |s: &State, li: usize, frame: f64| slots.map(|p| (s.scene.layers[li].keyed_at(p, frame) * 1e6).round() / 1e6 % 360.0);
        assert_eq!([10.0, 20.0, 30.0].map(|t| at(&s, 1, t)), [[350.0, 0.0, 30.0], [0.0, 0.0, 30.0], [10.0, 0.0, 30.0]]);

        s.scene.frame = 30.0;
        let all = crate::keyassist::paired(&s.scene.layers[1], slots[1]);
        assert!(copy_value(&mut s, 1, &all, "Orientation"));
        assert_eq!(s.status, "Copied Orientation: 10, 0, 30");
        (s.picked, s.chosen) = ([0].into(), Some(0));
        s.paste();
        assert_eq!(at(&s, 0, 0.0), [10.0, 0.0, 30.0]);

        s.keys = slots.iter().flat_map(|&p| [(1, p, 0), (1, p, 1)]).collect();
        s.copy();
        (s.picked, s.chosen, s.scene.frame) = ([0].into(), Some(0), 50.0);
        s.paste();
        assert!(slots.iter().all(|&p| s.scene.layers[0].p[p].keys.keys().iter().map(|k| k.frame).eq([50.0, 70.0])));
        assert_eq!([50.0, 60.0, 70.0].map(|t| at(&s, 0, t)), [10.0, 20.0, 30.0].map(|t| at(&s, 1, t)));
    }
}
