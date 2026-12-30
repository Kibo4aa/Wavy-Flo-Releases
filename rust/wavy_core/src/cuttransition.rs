//! Layer > Transition at Cut (main.cpp's `addCutTransitionCore`): an Effect
//! Layer over a cut whose effects carry every layer beneath it across -- the
//! outgoing shot flung away faster and faster, the incoming one arriving the
//! same way and settling, blurred along the move at its fastest, the cut in
//! the middle. Transform does the moving, its Mirror Edges on so the frame
//! never empties; Zoom, Directional or Spin Blur smears it; Glitch tears the
//! picture at the cut instead. Nothing is moved at its first and last frames.

use std::sync::Arc;

use crate::keys;
use crate::project::{slot, Json, Layer, Object, Scene, Wtf8, MAX_LAYERS_PER_COMPOSITION};

/// The ways the picture is carried across a cut, in their order.
pub const NAMES: [&str; 8] = ["Zoom In", "Zoom Out", "Whip Left", "Whip Right", "Whip Up", "Whip Down", "Spin", "Glitch"];

/// The effects every kind is made of: the packs must hold them all.
pub const NEEDED: [&str; 5] = ["transform", "Zoom Blur", "Directional Blur", "spinBlur", "Glitch"];

struct CutKey {
    when: f64,
    value: f64,
    ease: &'static str,
}

fn keyed(l: &mut Layer, id: &str, list: &[CutKey]) {
    let at = l.add_extra(&Wtf8::from(id), 0.0);
    let curve = &mut l.extra_curves[at - crate::project::PROPERTY_COUNT];
    for k in list {
        curve.keys.edit(|keys_| {
            keys::set(keys_, k.when, k.value);
            for made in keys_.keys_mut() {
                if (made.frame - k.when).abs() < 1e-9 {
                    made.ease = keys::ease_by_name(k.ease);
                    made.custom = false;
                }
            }
        });
    }
}

fn settings(pairs: &[(&str, Json)]) -> Json {
    let mut o = Object::new();
    for (k, v) in pairs {
        o.insert(k, v.clone());
    }
    Json::Object(o)
}

fn use_effect(l: &mut Layer, effect: &str, with: Json) {
    l.applied_effects.insert(effect, Json::Bool(true));
    l.surface_effects.insert(effect, with);
    l.effect_order.push(Json::String(Wtf8::from(effect)));
}

fn curve(effect: &str, parameter: &str) -> String {
    format!("{effect}/{parameter}")
}

fn point_curve(effect: &str, parameter: &str, axis: usize) -> String {
    curve(effect, &format!("{parameter}.{}", ['x', 'y', 'z'][axis.min(2)]))
}

/// addCutTransitionCore: the transition `kind` (an index into `NAMES`) over
/// the cut at Main frame `cut`, `length` frames long, put in above layer
/// `above` (counting from the top). Its place, or None for a kind there is
/// not. The caller has seen that the packs hold `NEEDED`.
pub fn add_cut_transition(scene: &mut Scene, kind: usize, cut: f64, length: i32, above: usize, group: &Wtf8) -> Option<usize> {
    if kind >= NAMES.len() || scene.layers.len() >= MAX_LAYERS_PER_COMPOSITION {
        return None;
    }
    let length = length.clamp(4, 100_000);
    let half = length / 2;
    let cut = cut.round().max(f64::from(half));
    let place = above.min(scene.layers.len());
    let mut t = Layer::new();
    t.kind = Wtf8::from("effect");
    // Inside a group, in it, as anything made there; otherwise it joins what
    // the layer it is put above belongs to, so its layers stay together --
    // and the Layer Struktur of that layer, as a layer made there joins it.
    t.group_id = if !group.is_empty() {
        group.clone()
    } else {
        scene.layers.get(place).map(|l| l.group_id.clone()).unwrap_or_default()
    };
    if let Some(l) = scene.layers.get(place) {
        t.structure_id = l.structure_id.clone();
    }
    t.name = Wtf8::from(format!("Transition: {}", NAMES[kind]));
    t.named_by_hand = true;
    t.start = cut - f64::from(half);
    t.duration = f64::from(length);
    // Over the whole frame, as Add Effect Layer puts one.
    t.p[slot::POSITION_X].base = f64::from(scene.width) / 2.0;
    t.p[slot::POSITION_Y].base = f64::from(scene.height) / 2.0;
    // Its own frames: the first, the last before the cut, the cut's, the last.
    let (first, before, at, last) = (0.0, f64::from(half - 1), f64::from(half), f64::from(length - 1));
    // Away faster and faster to the cut, held there, then in from the other
    // side and settling.
    let across = |rest: f64, gone: f64, coming: f64| {
        [
            CutKey { when: first, value: rest, ease: "easeIn" },
            CutKey { when: before, value: gone, ease: "hold" },
            CutKey { when: at, value: coming, ease: "easeOut" },
            CutKey { when: last, value: rest, ease: "linear" },
        ]
    };
    // A blur rising to the cut and falling after.
    let smear = |most: f64| {
        [
            CutKey { when: first, value: 0.0, ease: "easeIn" },
            CutKey { when: before, value: most, ease: "linear" },
            CutKey { when: at, value: most, ease: "easeOut" },
            CutKey { when: last, value: 0.0, ease: "linear" },
        ]
    };
    // Blurs and tears measured in pixels are sized to the frame.
    let frame_scale = f64::from(scene.width.max(1)) / 1920.0;
    let mirror = || settings(&[("mirror", Json::Bool(true))]);
    match kind {
        0 | 1 => {
            let inward = kind == 0;
            use_effect(&mut t, "transform", mirror());
            keyed(&mut t, &curve("transform", "scale"), &across(100.0, if inward { 250.0 } else { 40.0 }, if inward { 40.0 } else { 250.0 }));
            use_effect(&mut t, "Zoom Blur", settings(&[]));
            keyed(&mut t, &curve("Zoom Blur", "amount"), &smear(55.0));
        }
        2..=5 => {
            // The pictures fly the way it says: a whole frame, the mirrored one
            // beside it coming in.
            let sideways = kind <= 3;
            let way = if kind == 2 || kind == 4 { -1.0 } else { 1.0 };
            use_effect(&mut t, "transform", mirror());
            keyed(&mut t, &point_curve("transform", "position", usize::from(!sideways)), &across(50.0, 50.0 + way * 100.0, 50.0 - way * 100.0));
            // A point is keyed on both its axes at the same frames.
            keyed(&mut t, &point_curve("transform", "position", usize::from(sideways)), &across(50.0, 50.0, 50.0));
            use_effect(&mut t, "Directional Blur", settings(&[("angle", Json::Integer(if sideways { 0 } else { 90 }))]));
            keyed(&mut t, &curve("Directional Blur", "length"), &smear((320.0 * frame_scale).round()));
        }
        6 => {
            use_effect(&mut t, "transform", mirror());
            keyed(&mut t, &curve("transform", "rotation"), &across(0.0, 180.0, -180.0));
            use_effect(&mut t, "spinBlur", settings(&[]));
            keyed(&mut t, &curve("spinBlur", "amount"), &smear(35.0));
        }
        _ => {
            use_effect(&mut t, "Glitch", settings(&[]));
            let tear = |most: f64| {
                [
                    CutKey { when: first, value: 0.0, ease: "easeIn" },
                    CutKey { when: at, value: most, ease: "easeOut" },
                    CutKey { when: last, value: 0.0, ease: "linear" },
                ]
            };
            keyed(&mut t, &curve("Glitch", "amount"), &tear((160.0 * frame_scale).round()));
            keyed(&mut t, &curve("Glitch", "split"), &tear((24.0 * frame_scale).round()));
        }
    }
    scene.layers.insert(place, Arc::new(t));
    Some(place)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scene() -> Scene {
        let mut s = Scene::default();
        s.width = 1920;
        s.height = 1080;
        s.fps = 30;
        s.frames = 300;
        for (name, start) in [("Incoming", 100.0), ("Outgoing", 0.0)] {
            let mut l = Layer::new();
            l.name = name.into();
            l.kind = "video".into();
            l.start = start;
            l.duration = 200.0;
            s.layers.push(Arc::new(l));
        }
        s
    }

    fn keys_of(l: &Layer, id: &str) -> Vec<(f64, f64)> {
        let at = l.find_extra(&Wtf8::from(id)).unwrap_or_else(|| panic!("no curve {id}"));
        l.at(at).unwrap().keys.keys().iter().map(|k| (k.frame, k.value)).collect()
    }

    #[test]
    fn a_zoom_in_carries_the_picture_across_the_cut() {
        let mut s = scene();
        assert_eq!(add_cut_transition(&mut s, 0, 100.0, 12, 0, &Wtf8::new()), Some(0));
        let t = &s.layers[0];
        assert_eq!(t.kind.to_str(), "effect");
        assert_eq!(t.name.to_str(), "Transition: Zoom In");
        // Centred on the cut, over the whole frame, above what it carries.
        assert_eq!((t.start, t.duration), (94.0, 12.0));
        assert_eq!((t.p[slot::POSITION_X].base, t.p[slot::POSITION_Y].base), (960.0, 540.0));
        assert!(t.applied_effects.bool_or("transform", false) && t.applied_effects.bool_or("Zoom Blur", false));
        let order: Vec<String> = t.effect_order.iter().map(|v| v.to_text().to_string()).collect();
        assert_eq!(order, vec!["transform", "Zoom Blur"]);
        assert!(t.surface_effects.get("transform").and_then(Json::as_object).is_some_and(|o| o.bool_or("mirror", false)));
        // Away to a zoom of 250 by the frame before the cut, in from 40 at the cut, level at both ends.
        assert_eq!(keys_of(t, "transform/scale"), vec![(0.0, 100.0), (5.0, 250.0), (6.0, 40.0), (11.0, 100.0)]);
        assert_eq!(keys_of(t, "Zoom Blur/amount"), vec![(0.0, 0.0), (5.0, 55.0), (6.0, 55.0), (11.0, 0.0)]);
        let eases: Vec<String> = t.extra_curves[0].keys.keys().iter().map(|k| keys::ease_name(k.ease)).collect();
        assert_eq!(eases, vec!["easeIn", "hold", "easeOut", "linear"]);
    }

    #[test]
    fn a_whip_moves_along_one_axis_and_a_glitch_tears_in_pixels() {
        let mut s = scene();
        add_cut_transition(&mut s, 2, 100.0, 12, 1, &Wtf8::new());
        let t = &s.layers[1];
        // Whip Left: x flung to -50 and in from 150; y keyed too, still at 50.
        assert_eq!(keys_of(t, "transform/position.x"), vec![(0.0, 50.0), (5.0, -50.0), (6.0, 150.0), (11.0, 50.0)]);
        assert_eq!(keys_of(t, "transform/position.y"), vec![(0.0, 50.0), (5.0, 50.0), (6.0, 50.0), (11.0, 50.0)]);
        assert_eq!(keys_of(t, "Directional Blur/length")[1], (5.0, 320.0));
        assert_eq!(t.surface_effects.get("Directional Blur").and_then(Json::as_object).map(|o| o.double_or("angle", -1.0)), Some(0.0));
        // Whip Down goes along y, its blur turned square.
        add_cut_transition(&mut s, 5, 100.0, 12, 0, &Wtf8::new());
        let d = &s.layers[0];
        assert_eq!(keys_of(d, "transform/position.y")[1], (5.0, 150.0));
        assert_eq!(d.surface_effects.get("Directional Blur").and_then(Json::as_object).map(|o| o.double_or("angle", -1.0)), Some(90.0));
        // A glitch on a frame half as wide tears half as far.
        let mut small = scene();
        small.width = 960;
        add_cut_transition(&mut small, 7, 100.0, 12, 0, &Wtf8::new());
        assert_eq!(keys_of(&small.layers[0], "Glitch/amount"), vec![(0.0, 0.0), (6.0, 80.0), (11.0, 0.0)]);
        assert_eq!(keys_of(&small.layers[0], "Glitch/split")[1], (6.0, 12.0));
    }

    #[test]
    fn it_joins_the_group_of_the_layer_it_is_put_above() {
        let mut s = scene();
        Arc::make_mut(&mut s.layers[1]).group_id = "g1".into();
        add_cut_transition(&mut s, 6, 1.0, 4, 1, &Wtf8::new());
        assert_eq!(s.layers[1].group_id.to_str(), "g1");
        // The cut cannot be before the start of the transition's first half.
        assert_eq!(s.layers[1].start, 0.0);
        // A group being edited has it inside; a kind there is not is refused.
        add_cut_transition(&mut s, 1, 100.0, 20, 0, &"edited".into());
        assert_eq!(s.layers[0].group_id.to_str(), "edited");
        assert_eq!(add_cut_transition(&mut s, 8, 100.0, 20, 0, &Wtf8::new()), None);
    }
}
