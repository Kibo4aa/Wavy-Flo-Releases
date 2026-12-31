//! What an effect's settings do across the program: kept, keyed, listed in the
//! Timeline, linked to, reset and taken off, and moved in the viewer.

use std::sync::Arc;

use eframe::egui::Modifiers;
use wavy_core::edit;
use wavy_core::project::settings::{self, OPACITY};
use wavy_core::project::{slot, Json, Layer, Wtf8};
use wavy_render::packs;

use crate::app::State;
use crate::timelinerows::{PropertyRow, Row};

fn with(names: &[&str]) -> State {
    let mut s = State::for_tests();
    let li = edit::add_layer(&mut s.scene, "rect", &Wtf8::new()).expect("a layer");
    let l = Arc::make_mut(&mut s.scene.layers[li]);
    for name in names {
        crate::effects::apply_to(l, name);
    }
    l.expanded = true;
    s.pick(li, Modifiers::NONE);
    s
}

fn chosen(s: &State) -> &Layer {
    &s.scene.layers[s.chosen.expect("chosen")]
}

fn keyed(s: &mut State, id: &str, keys: &[(f64, f64)]) {
    let li = s.chosen.expect("chosen");
    let l = Arc::make_mut(&mut s.scene.layers[li]);
    let at = l.add_extra(&Wtf8::from(id), keys[0].1);
    l.at_mut(at).expect("made").keys.edit(|list| {
        for &(frame, v) in keys {
            wavy_core::keys::set(list, frame, v);
        }
    });
}

/// The rows of the Effect part, as "# key" and "name xN".
fn listed(s: &State) -> Vec<String> {
    crate::timeline::rows_of(s)
        .iter()
        .filter_map(|r| match r {
            Row::Group(_, 19, key) => Some(format!("# {key}")),
            Row::Property(PropertyRow { name, axes, name_left, .. }) if axes.iter().all(|&a| a >= wavy_core::project::PROPERTY_COUNT) => Some(format!("{name} x{} @{name_left}", axes.len())),
            _ => None,
        })
        .collect()
}

fn effect_rows(s: &mut State) -> Vec<String> {
    let li = s.chosen.expect("chosen");
    Arc::make_mut(&mut s.scene.layers[li]).effects_expanded = true;
    listed(s)
}

#[test]
fn each_effect_has_its_heading_and_its_settings_under_it() {
    let mut s = with(&["Glow", "Drop Shadow"]);
    assert_eq!(effect_rows(&mut s), ["# Glow", "# Drop Shadow"]);
    for (id, v) in [("r", 1.0), ("g", 0.5), ("b", 0.25), ("a", 1.0)] {
        keyed(&mut s, &format!("Drop Shadow/color.{id}"), &[(0.0, 0.0), (10.0, v)]);
    }
    keyed(&mut s, "Glow/@opacity", &[(0.0, 100.0), (10.0, 0.0)]);
    keyed(&mut s, "Drop Shadow/distance", &[(0.0, 5.0)]);
    let label = |effect: &str, id: &str| settings::find(effect, id).expect("a setting").label;
    let (colour, distance) = (label("Drop Shadow", "color"), label("Drop Shadow", "distance"));
    assert_eq!(effect_rows(&mut s), ["# Glow", "Effect Opacity x1 @132", "# Drop Shadow", &format!("{colour} x4 @132"), &format!("{distance} x1 @132")]);
    // Folded, its rows go and come back.
    let li = s.chosen.expect("chosen");
    crate::timelinerows::toggle_effect_open(Arc::make_mut(&mut s.scene.layers[li]), "Drop Shadow");
    assert_eq!(effect_rows(&mut s), ["# Glow", "Effect Opacity x1 @132", "# Drop Shadow"]);
    crate::timelinerows::toggle_effect_open(Arc::make_mut(&mut s.scene.layers[li]), "Drop Shadow");
    assert!(chosen(&s).extra.get("foldedEffects").is_none(), "nothing kept where nothing is folded");
    // The rows know how their numbers are written.
    let l = chosen(&s);
    let of = |id: &str| crate::timelinerows::written_as(l, l.find_extra(&Wtf8::from(id)).expect("there")).expect("known");
    assert_eq!(of("Glow/@opacity").unit, "%");
    assert_eq!(of("Glow/@opacity").range, Some((0.0, 100.0)));
    assert_eq!(of("Drop Shadow/distance").unit, " px");
}

#[test]
fn an_effect_picked_by_its_heading_is_copied_and_deleted() {
    let mut s = with(&["Glow", "Drop Shadow"]);
    keyed(&mut s, "Glow/@opacity", &[(0.0, 100.0)]);
    keyed(&mut s, "Drop Shadow/distance", &[(0.0, 5.0)]);
    let li = s.chosen.expect("chosen");
    let layers = s.scene.layers.len();
    let heading = Row::Group(li, 19, Wtf8::from("Glow"));
    crate::rowpicks::click(&mut s, &heading, Modifiers::NONE);
    s.copy();
    assert_eq!(s.effect_clipboard.len(), 1, "{}", s.status);
    s.delete();
    assert_eq!(s.scene.layers.len(), layers, "the effect, not the layer");
    assert!(!edit::effect_present(&s.scene.layers[li], "Glow"));
    assert!(edit::effect_present(&s.scene.layers[li], "Drop Shadow"));
    let l = &s.scene.layers[li];
    assert_eq!(l.extra_curve_ids.iter().map(ToString::to_string).collect::<Vec<_>>(), ["Drop Shadow/distance"]);
    s.undo();
    assert!(edit::effect_present(&s.scene.layers[li], "Glow"));
}

#[test]
fn reset_takes_a_settings_keys_with_it() {
    let mut s = with(&["Drop Shadow"]);
    let li = s.chosen.expect("chosen");
    keyed(&mut s, "Drop Shadow/distance", &[(0.0, 5.0), (9.0, 50.0)]);
    settings::keep(Arc::make_mut(&mut s.scene.layers[li]), "Drop Shadow", OPACITY, Json::Double(40.0));
    crate::effects::reset(&mut s, li, "Drop Shadow");
    let l = &s.scene.layers[li];
    assert!(l.extra_curve_ids.is_empty(), "{:?}", l.extra_curve_ids);
    assert_eq!(settings::opacity(l, "Drop Shadow"), 1.0);
    assert!(edit::effect_present(l, "Drop Shadow"));
}

#[test]
fn an_effect_goes_onto_every_picked_layer_in_one_step() {
    let mut s = with(&[]);
    s.add("rect");
    let all: Vec<usize> = (0..s.scene.layers.len()).collect();
    s.picked = all.iter().copied().collect();
    s.chosen = all.first().copied();
    let steps = s.history.steps().0;
    crate::effects::apply_to_picked(&mut s, "Glow");
    let on: Vec<bool> = all.iter().map(|&i| edit::effect_present(&s.scene.layers[i], "Glow")).collect();
    assert_eq!(on, [true, true], "{all:?} {}", s.status);
    assert_eq!(s.history.steps().0, steps + 1);
    assert_eq!(s.effect_setting.picked(), Some("Glow"));
}

/// Put on again, an effect is another beside the first, as in After Effects: named with its
/// number, set and keyed by itself, and gone with one Undo. Those there is one of stay one.
#[test]
fn an_effect_put_on_again_is_another() {
    let mut s = with(&[]);
    let li = s.chosen.expect("chosen");
    crate::effects::apply_to_picked(&mut s, "Glow");
    assert_eq!(s.status, "Applied Glow");
    Arc::make_mut(&mut s.scene.layers[li]).glow = 30.0;
    crate::effects::apply_to_picked(&mut s, "Glow");
    assert_eq!((s.status.as_str(), s.effect_setting.picked(), s.last_effect.as_deref()), ("Applied Glow 2", Some("Glow#2"), Some("Glow")));
    let strength = |s: &State, name: &str| settings::kept(&s.scene.layers[li], name, "radius").map(|v| v.to_double(0.0));
    assert_eq!((s.scene.layers[li].glow, strength(&s, "Glow#2")), (30.0, Some(12.0)));
    assert_eq!(effect_rows(&mut s), ["# Glow", "# Glow#2"]);
    // Its settings are the effect's, by their labels and units; a line in the Timeline
    // says whose it is.
    let label = settings::find("Glow", "radius").expect("a setting").label;
    assert_eq!(crate::effects::setting_label("Glow#2", "radius").as_deref(), Some(label));
    assert_eq!(crate::effects::setting_written("Glow#2", "radius"), crate::effects::setting_written("Glow", "radius"));
    keyed(&mut s, "Glow#2/radius", &[(0.0, 12.0), (10.0, 50.0)]);
    let l = chosen(&s);
    let at = l.find_extra(&Wtf8::from("Glow#2/radius")).expect("there");
    assert_eq!(crate::timelinerows::property_name(l, at), format!("Glow 2 {label}"));
    assert_eq!(effect_rows(&mut s), ["# Glow", "# Glow#2", &format!("{label} x1 @132")]);
    crate::effects::reset(&mut s, li, "Glow#2");
    assert_eq!((strength(&s, "Glow#2"), s.scene.layers[li].glow, chosen(&s).extra_curve_ids.len()), (Some(0.0), 30.0, 0));
    crate::effects::delete(&mut s, li, "Glow#2");
    assert_eq!(s.status, "Removed Glow 2");
    assert_eq!(effect_rows(&mut s), ["# Glow"]);
    // On several layers each is given one more than it has.
    s.add("rect");
    let all: Vec<usize> = (0..s.scene.layers.len()).collect();
    s.picked = all.iter().copied().collect();
    s.chosen = all.iter().copied().find(|&i| s.scene.layers[i].glow == 30.0);
    crate::effects::apply_to_picked(&mut s, "Glow");
    let mut on: Vec<(bool, bool)> = all.iter().map(|&i| (edit::effect_present(&s.scene.layers[i], "Glow"), edit::effect_present(&s.scene.layers[i], "Glow#2"))).collect();
    on.sort_unstable();
    assert_eq!((on, s.effect_setting.picked()), (vec![(true, false), (true, true)], Some("Glow#2")));
    s.undo();
    assert!(all.iter().all(|&i| !edit::effect_present(&s.scene.layers[i], "Glow#2")));
    // One clock to a layer.
    s.picked.clear();
    for _ in 0..2 {
        crate::effects::apply_to_picked(&mut s, "Posterize Time");
    }
    assert_eq!(s.status, "Applied Posterize Time");
    assert!(!edit::effect_present(chosen(&s), "Posterize Time#2"));
}

/// Duplicate with effects picked by their headings, and pasting: each new one runs where
/// it should, and is what shows.
#[test]
fn effects_are_duplicated_and_pasted_in_their_order() {
    let run = |s: &State, li: usize| -> Vec<String> {
        let l = &s.scene.layers[li];
        wavy_render::effects::effect_order(l).into_iter().filter(|n| edit::effect_present(l, n)).collect()
    };
    let mut s = with(&["Glow", "Fill", "Drop Shadow"]);
    let li = s.chosen.expect("chosen");
    let id = s.scene.layers[li].id.clone();
    let layers = s.scene.layers.len();
    crate::rowpicks::click(&mut s, &Row::Group(li, 19, Wtf8::from("Fill")), Modifiers::NONE);
    s.duplicate();
    assert_eq!((s.scene.layers.len(), s.status.as_str(), s.effect_setting.picked()), (layers, "Duplicated Fill as Fill 2.", Some("Fill#2")));
    assert_eq!(run(&s, li), ["Glow", "Fill", "Fill#2", "Drop Shadow"]);
    // The new one is picked now: done again, it is that one's.
    s.duplicate();
    assert_eq!(run(&s, li), ["Glow", "Fill", "Fill#2", "Fill#3", "Drop Shadow"]);
    s.undo();
    s.undo();
    assert_eq!(run(&s, li), ["Glow", "Fill", "Drop Shadow"]);
    // All of them on a layer with none, in the order they run in here; on one that has
    // some, those stay where they are.
    Arc::make_mut(&mut s.scene.layers[li]).effect_order = ["Drop Shadow", "Fill", "Glow"].iter().map(|n| Json::String(Wtf8::from(*n))).collect();
    s.timeline.picks.clear();
    s.copy_effects();
    s.add("rect");
    let new = s.chosen.expect("the new layer");
    assert!(s.scene.layers[new].id != id);
    s.paste_effects();
    assert_eq!(run(&s, new), ["Drop Shadow", "Fill", "Glow"], "{}", s.status);
    s.add("rect");
    let new = s.chosen.expect("the new layer");
    let l = Arc::make_mut(&mut s.scene.layers[new]);
    for name in ["Glow", "Gradient"] {
        crate::effects::apply_to(l, name);
    }
    s.paste_effects();
    assert_eq!(run(&s, new), ["Glow", "Gradient", "Drop Shadow", "Fill"]);
    // And pasted on the layer they are from, they are others there.
    let li = s.scene.layers.iter().position(|l| l.id == id).expect("there");
    s.pick(li, Modifiers::NONE);
    s.paste_effects();
    assert_eq!(run(&s, li), ["Drop Shadow", "Fill", "Glow", "Drop Shadow#2", "Fill#2", "Glow#2"]);
}

/// A script finds another of an effect by either of its names, and an expression by what
/// the panel shows.
#[test]
fn another_of_an_effect_is_called_by_either_name() {
    let key = |name: &str| crate::effects::effect_key(name);
    assert_eq!((key("Glow#2"), key("Glow 2"), key("glow 12")), (Some("Glow#2".into()), Some("Glow#2".into()), Some("Glow#12".into())));
    assert!(["Glow 1", "Glow 0", "Glow 2 2", "Text Animation 2", "Text-Animation#2", "Slider Control 2", "No Such 2"].iter().all(|name| key(name).is_none()));
    let mut s = with(&["Glow"]);
    let li = s.chosen.expect("chosen");
    crate::effects::duplicate(&mut s, &[(li, "Glow".to_string())]);
    settings::keep(Arc::make_mut(&mut s.scene.layers[li]), "Glow#2", "radius", Json::Double(31.0));
    keyed(&mut s, "Glow#2/radius", &[(0.0, 31.0), (30.0, 61.0)]);
    let l = Arc::make_mut(&mut s.scene.layers[li]);
    for (at, name) in [(slot::POSITION_X, "Glow 2"), (slot::POSITION_Y, "Glow#2"), (slot::ROTATION, "Glow")] {
        l.p[at].expression = wavy_core::project::Expression::read(&Wtf8::from(format!("effect(\"{name}\")(\"radius\")")).utf16());
        l.p[at].expression_on = true;
    }
    let frames = wavy_core::project::frame::Frames::new(&s.scene);
    let at = |p: usize| frames.value(li, p as i32, 10.0);
    assert_eq!((at(slot::POSITION_X), at(slot::POSITION_Y), at(slot::ROTATION)), (41.0, 41.0, 12.0));
}

#[test]
fn a_keyed_colour_is_set_as_a_key_and_seen_everywhere() {
    let mut s = with(&["Drop Shadow"]);
    let li = s.chosen.expect("chosen");
    for (id, v) in [("r", 0.0), ("g", 0.0), ("b", 0.0), ("a", 1.0)] {
        keyed(&mut s, &format!("Drop Shadow/color.{id}"), &[(0.0, v)]);
    }
    s.scene.frame = s.scene.layers[li].start + 10.0;
    let red = [1.0, 0.0, 0.0, 1.0];
    crate::settingrows::set_colour(&mut s, li, "Drop Shadow", "color", [0.0, 0.0, 0.0, 1.0], red, "#ff0000", true);
    let curves = settings::colour_curves(&s.scene.layers[li], "Drop Shadow", "color").expect("keyed");
    assert!(curves.iter().all(|&c| s.scene.layers[li].at(c).is_some_and(|c| c.keys.len() == 2)));
    assert_eq!(crate::settingrows::colour_in(&s.scene, li, "Drop Shadow", "color", [0.0; 4]), red);
    s.scene.frame -= 5.0;
    let half = crate::settingrows::colour_in(&s.scene, li, "Drop Shadow", "color", [0.0; 4]);
    assert!((half[0] - 0.5).abs() < 1e-3, "{half:?}");
}

/// The pick whip onto a colour, a control: what it writes finds them again.
#[test]
fn an_expression_links_to_a_setting_and_to_a_control() {
    let mut s = with(&["Glow"]);
    let li = s.chosen.expect("chosen");
    keyed(&mut s, "Glow/@opacity", &[(0.0, 40.0)]);
    crate::exprcontrols::add(&mut s, li, "slider");
    let l = &s.scene.layers[li];
    let control = edit::expression_controls(l).remove(0);
    let from = |id: &str| l.find_extra(&Wtf8::from(id)).expect("there");
    let slider = l.extra_curve_ids.iter().position(|id| id.to_str().starts_with("Control/")).expect("a control") + wavy_core::project::PROPERTY_COUNT;
    let links = crate::expressions::link_texts(l, &[from("Glow/@opacity"), slider]);
    assert!(links[0].ends_with("effect(\"Glow\")(\"@opacity\")"), "{links:?}");
    assert!(links[1].ends_with(&format!("effect(\"{}\")(\"Slider\")", control.name)), "{links:?}");
}

/// Corner Pin's corners as handles: only while it is picked, where the layer's
/// corners are, and dragged there (`-- --ignored`; after build.sh).
#[test]
#[ignore]
fn a_packs_points_are_dragged_in_the_viewer() {
    let folder = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../target/release/effects");
    let all = packs::program_packs(Some(&folder));
    assert!(all.effect("cornerPin").is_some(), "the lens pack");
    let mut s = with(&["cornerPin"]);
    let li = s.chosen.expect("chosen");
    let l = s.scene.layers[li].clone();
    let t = s.scene.frame - l.start;
    assert!(crate::packpoints::handles(&mut s, li, &l, t).is_empty(), "not picked");
    crate::effectsetting::pick(&mut s, "cornerPin");
    let corners = crate::packpoints::handles(&mut s, li, &l, t);
    assert_eq!(corners.len(), 4);
    let (a, b) = (corners[0].at, corners[3].at);
    assert!(b.0 > a.0 && b.1 > a.1, "{corners:?}");
    // The upper left corner taken half way in.
    let half = ((a.0 + b.0) / 2.0, (a.1 + b.1) / 2.0);
    crate::packpoints::move_point(&mut s, li, &corners[0], half);
    let now = s.scene.layers[li].clone();
    let moved = crate::packpoints::handles(&mut s, li, &now, t);
    assert!((moved[0].value.0 - 50.0).abs() < 1e-3 && (moved[0].value.1 - 50.0).abs() < 1e-3, "{moved:?}");
    assert!((moved[0].at.0 - half.0).abs() < 1e-3);
    // Animated: a drag is a key.
    keyed(&mut s, "cornerPin/lowerRight.x", &[(0.0, 100.0)]);
    keyed(&mut s, "cornerPin/lowerRight.y", &[(0.0, 100.0)]);
    s.scene.frame += 10.0;
    crate::packpoints::move_point(&mut s, li, &corners[3], half);
    let l = &s.scene.layers[li];
    assert_eq!(l.find_extra(&Wtf8::from("cornerPin/lowerRight.x")).and_then(|c| l.at(c)).map(|c| c.keys.len()), Some(2));
}
