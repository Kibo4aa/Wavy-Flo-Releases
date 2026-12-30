//! The viewer's right-click menu, as After Effects' Composition panel has it
//! (viewerContextMenu): on a layer, that layer chosen and its commands; on the
//! Main around them, new layers and the Main's own. Each entry is the menu
//! bar's, shortcut and all.

use eframe::egui::{self, Modifiers};

use crate::app::State;
use crate::menus;
use crate::touch::small;

/// The right click at `at` (the Main's pixels): the layer under it (with Alt,
/// the one beneath the chosen) chosen, unless it is picked already.
pub fn pressed(s: &mut State, at: (f64, f64), reach: f64, alt: bool) {
    let hit = crate::preview::layer_under_pointer(s, at, reach, alt);
    if let Some(i) = hit {
        if s.chosen != Some(i) && !s.picked.contains(&i) {
            s.pick(i, Modifiers::NONE);
        }
    }
    s.viewer.menu_on_layer = hit.is_some();
}

pub fn menu(ui: &mut egui::Ui, s: &mut State) {
    if s.viewer.menu_on_layer {
        for name in ["Duplicate", "Split Layer at Playhead"] {
            menus::offer(ui, s, "Edit", name);
        }
        for name in ["Pre-compose / Group Layers\u{2026}", "Fit to Visible Pixels"] {
            menus::offer(ui, s, "Layer", name);
        }
        ui.separator();
        for name in ["Transform", "Time", "Arrange"] {
            menus::offer(ui, s, "Layer", name);
        }
        ui.separator();
        menus::offer(ui, s, "Layer", "Lock Layer");
        menus::offer(ui, s, "Layer", "Hide Other Layers");
        menus::offer(ui, s, "Edit", "Delete");
    } else {
        ui.menu_button("New", |ui| new_layers(ui, s, true));
        ui.separator();
        if menus::plain_button(ui, "Main Settings\u{2026}", "Ctrl+K", true).clicked() {
            s.dialogs.open_main_settings(&s.scene);
            ui.close();
        }
        menus::offer(ui, s, "Layer", "Show All Layers");
    }
    ui.separator();
    menus::offer(ui, s, "View", "Title / Action Safe");
}

/// addNewLayerItems: under New, or in the Timeline's empty space as "Add ..."
/// entries.
pub(crate) fn new_layers(ui: &mut egui::Ui, s: &mut State, under_new: bool) {
    let named = move |what: &str| if under_new { what.to_string() } else { format!("Add {what}") };
    let item = |ui: &mut egui::Ui, s: &mut State, text: &str, run: fn(&mut State)| {
        if menus::plain_button(ui, &named(text), "", true).clicked() {
            run(s);
            ui.close();
        }
    };
    item(ui, s, "Text Layer", |s| s.add("text"));
    item(ui, s, "Fill Layer", |s| s.add("fill"));
    item(ui, s, "Effect Layer", |s| s.add("effect"));
    ui.menu_button(named("Particle Layer"), |ui| small::pushed(ui, |ui| menus::particle_menu(ui, s)));
    ui.menu_button(named("Shape Layer"), |ui| small::pushed(ui, |ui| menus::contents(ui, s, "Layer", "Add Shape Layer")));
    item(ui, s, "Camera", |s| s.add("camera"));
    ui.menu_button(named("Light"), |ui| menus::contents(ui, s, "Layer", "Add Light"));
    item(ui, s, "Empty", |s| s.add("empty"));
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every entry the menu offers is one of the menu bar's; a right click on
    /// a layer chooses it, Alt the one beneath; off every layer, the Main's.
    #[test]
    fn the_menu_and_what_it_opens_on() {
        for (menu, name) in [
            ("Edit", "Duplicate"),
            ("Edit", "Split Layer at Playhead"),
            ("Edit", "Delete"),
            ("Layer", "Pre-compose / Group Layers\u{2026}"),
            ("Layer", "Fit to Visible Pixels"),
            ("Layer", "Transform"),
            ("Layer", "Time"),
            ("Layer", "Arrange"),
            ("Layer", "Lock Layer"),
            ("Layer", "Hide Other Layers"),
            ("Layer", "Show All Layers"),
            ("Layer", "Add Shape Layer"),
            ("Layer", "Add Light"),
            ("View", "Title / Action Safe"),
        ] {
            assert!(menus::has_entry(menu, name), "{menu}/{name}");
        }
        let mut s = State::for_tests();
        s.add("fill");
        s.add("fill");
        s.deselect();
        let middle = (f64::from(s.scene.width) / 2.0, f64::from(s.scene.height) / 2.0);
        pressed(&mut s, middle, 4.0, false);
        let top = s.chosen.expect("a layer");
        assert!(s.viewer.menu_on_layer);
        pressed(&mut s, middle, 4.0, true);
        assert!(s.chosen.is_some_and(|i| i != top));
        s.scene.layers.iter_mut().for_each(|l| std::sync::Arc::make_mut(l).visible = false);
        pressed(&mut s, middle, 4.0, false);
        assert!(!s.viewer.menu_on_layer);
    }
}
