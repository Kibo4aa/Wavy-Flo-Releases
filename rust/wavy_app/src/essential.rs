//! Instances of a group (After Effects' Master Properties): a group with
//! controls is a template, and an instance a group layer that shows the
//! template's layers, with values of its own for those controls where it was
//! given them and the rest following the template. The controls are kept as
//! wavy_core::essential keeps them and an instance is drawn as
//! wavy_render::instances draws it; its values are in the Timeline, under
//! Essential Properties.

use std::sync::Arc;

use wavy_core::edit;
use wavy_core::essential::{self, Kind};
use wavy_core::project::frame::Frames;
use wavy_core::project::{settings, Color, Json, Layer, Object, Property, Scene, Wtf8, PROPERTY_COUNT};
use wavy_render::{instances, packs};
use wavy_sdk::{Parameter, WFX_COLOR};

use crate::app::State;

fn index_of(scene: &Scene, id: &Wtf8) -> Option<usize> {
    if id.is_empty() {
        return None;
    }
    scene.layers.iter().position(|l| l.id == *id)
}

/// A group that can be a template: any that is no instance.
fn can_be_template(l: &Layer) -> bool {
    l.kind == "group" && !essential::is_instance(l)
}

// ---- The controls -------------------------------------------------------------------

fn layer_named(scene: &Scene, o: &Object) -> Option<usize> {
    index_of(scene, &o.text("layer"))
}

// ---- Values -------------------------------------------------------------------------

fn text_of(o: &Object, key: &str) -> String {
    o.text(key).to_string()
}

fn property_index(l: &Layer, named: &str) -> Option<usize> {
    if let Some(n) = named.strip_prefix("p:") {
        return n.parse::<usize>().ok().filter(|&p| p < PROPERTY_COUNT);
    }
    named.strip_prefix("x:").and_then(|id| l.find_extra(&Wtf8::from(id)))
}

/// An effect's setting as its pack declares it.
fn parameter(effect: &str, key: &str) -> Option<Parameter> {
    let loaded = packs::program_packs(None);
    let e = loaded.effect(effect)?;
    packs::parameters(&e.api).iter().find(|p| crate::effects::text(p.id) == key).copied()
}

/// What of its layer an entry shows ("Position", "Source Text", an effect's
/// setting).
fn what_of(scene: &Scene, o: &Object, li: usize) -> String {
    let l = &scene.layers[li];
    match text_of(o, "kind").as_str() {
        "text" => "Source Text".to_string(),
        "color" => "Color".to_string(),
        "media" => "Media".to_string(),
        "effect" => {
            let key = text_of(o, "key");
            parameter(&text_of(o, "effect"), &key).map_or(key, |p| crate::effects::text(p.label))
        }
        _ => {
            let named = o.get("properties").and_then(Json::as_array).unwrap_or(&[]).to_vec();
            match named.first().and_then(|v| property_index(l, &v.to_text().to_string())) {
                None => "(a property that is gone)".to_string(),
                Some(first) => {
                    let mut what = crate::timelinerows::property_name(l, first);
                    if named.len() > 1 && what.ends_with(" X") {
                        what.truncate(what.len() - 2);
                    }
                    what
                }
            }
        }
    }
}

/// What an entry's controls show at its layer's frame `t`.
fn values_at(scene: &Scene, o: &Object, li: usize, t: f64) -> Vec<f64> {
    let o = o.clone();
    let l = &scene.layers[li];
    let shown = |p: Option<usize>| {
        p.map_or(f64::NAN, |p| {
            let value = Frames::new(scene).value(li, p as i32, t);
            if edit::shown_as_percent(p) {
                value * 100.0
            } else {
                value
            }
        })
    };
    match text_of(&o, "kind").as_str() {
        "property" => o.get("properties").and_then(Json::as_array).unwrap_or(&[]).iter().map(|named| shown(property_index(l, &named.to_text().to_string()))).collect(),
        "effect" => {
            let (effect, key) = (text_of(&o, "effect"), text_of(&o, "key"));
            if let Some(legacy) = packs::legacy_property(&effect, &key) {
                return vec![shown(Some(legacy))];
            }
            let initial = parameter(&effect, &key).map_or(0.0, |p| f64::from(p.initial));
            if let Some(curve) = l.find_extra(&crate::effects::curve_id(&effect, &key)) {
                return vec![Frames::new(scene).value(li, curve as i32, t)];
            }
            let stored = l.surface_effects.get(&effect).and_then(Json::as_object).and_then(|o| o.get(&key));
            vec![match stored {
                Some(Json::Bool(b)) => f64::from(u8::from(*b)),
                Some(v) => v.to_double(initial),
                None => initial,
            }]
        }
        _ => Vec::new(),
    }
}

/// An effect entry's colour on its layer `li`; none for any other.
fn colour_of(scene: &Scene, o: &Object, li: usize) -> Option<[f32; 4]> {
    let o = o.clone();
    let (effect, key) = (text_of(&o, "effect"), text_of(&o, "key"));
    let p = parameter(&effect, &key).filter(|p| p.kind == WFX_COLOR && text_of(&o, "kind") == "effect")?;
    Some(crate::settingrows::colour_in(scene, li, &effect, &key, p.initial_color))
}

/// The template's layer's frame that an instance's frame `frame` shows.
fn template_frame(scene: &Scene, instance: usize, frame: f64) -> f64 {
    let inst = &scene.layers[instance];
    let shift = essential::template_index(scene, instance).map_or(0.0, |t| essential::offset(inst, &scene.layers[t], scene.fps));
    frame - shift
}

/// Whether control `o` is an effect's colour.
fn is_colour(o: &Object) -> bool {
    essential::kind(o) == Kind::Effect && parameter(&o.text("effect").to_string(), &o.text("key").to_string()).is_some_and(|p| p.kind == WFX_COLOR)
}

/// The instance `i` given values of its own for control `o`, from what the
/// template has now (its curves' keys moved to the instance's time), where it
/// had none: the curves that hold its numbers, in the order the control
/// names them. The step is the caller's.
pub fn make_own(scene: &mut Scene, i: usize, o: &Object) -> Vec<usize> {
    let control = essential::control_id(o);
    let targets = instances::targets(o);
    let curves = |scene: &Scene| -> Vec<usize> { targets.iter().filter_map(|named| scene.layers[i].find_extra(&essential::curve_id(&control, named))).collect() };
    if essential::is_own(&scene.layers[i], &control) {
        let have = curves(scene);
        if have.len() == targets.len() {
            return have;
        }
    }
    let Some(t) = essential::template_index(scene, i) else { return Vec::new() };
    let Some(li) = layer_named(scene, o) else { return Vec::new() };
    let shift = essential::offset(&scene.layers[i], &scene.layers[t], scene.fps);
    let child = scene.layers[li].clone();
    // A template's key at its layer's frame k stands at the instance's frame:
    let by = child.start + shift - scene.layers[i].start;
    let kind = essential::kind(o);
    let colour = is_colour(o);
    let colour_now = if colour { colour_of(scene, o, li).map(crate::effects::colour_name) } else { None };
    let statics: Vec<f64> = values_at(scene, o, li, 0.0);
    let l = Arc::make_mut(&mut scene.layers[i]);
    essential::set_own(l, &control, true);
    match kind {
        Kind::Text => essential::set_own_value(l, &control, Some(Json::String(child.text.clone()))),
        Kind::Color => essential::set_own_value(l, &control, Some(Json::String(Wtf8::from(crate::effects::colour_name(child.color.rgba_f()).as_str())))),
        Kind::Media => essential::set_own_value(l, &control, Some(Json::String(child.path.clone()))),
        Kind::Effect if colour => essential::set_own_value(l, &control, colour_now.map(|c| Json::String(Wtf8::from(c.as_str())))),
        Kind::Property | Kind::Effect => {
            for (d, named) in targets.iter().enumerate() {
                let id = essential::curve_id(&control, named);
                if l.find_extra(&id).is_some() {
                    continue;
                }
                let from: Property = match essential::property_at(&child, named) {
                    Some(p) => child.at(p).cloned().unwrap_or_default(),
                    // An effect's setting kept as it is, with no curve.
                    None => Property::with_base(statics.get(d).copied().filter(|v| v.is_finite()).unwrap_or(0.0)),
                };
                let at = l.add_extra(&id, from.base);
                if let Some(p) = l.at_mut(at) {
                    *p = instances::shifted(&from, by);
                }
            }
        }
        Kind::Heading | Kind::Comment => {}
    }
    curves(scene)
}

/// Revert to Master: the instance follows the template for the control again.
pub fn revert(s: &mut State, i: usize, control: &Wtf8) {
    s.change(|scene| essential::forget_own(Arc::make_mut(&mut scene.layers[i]), control));
}

/// Push Override to Master: the instance's own value made the template's,
/// and the instance follows it again (as do the others that follow it).
pub fn push(s: &mut State, i: usize, control: &Wtf8) -> bool {
    let Some(t) = essential::template_index(&s.scene, i) else { return false };
    let Some((_, o)) = essential::find_control(&s.scene.layers[t], control) else { return false };
    let Some(li) = layer_named(&s.scene, &o) else { return false };
    if !essential::is_own(&s.scene.layers[i], control) || s.scene.layers[li].locked {
        return false;
    }
    let shift = essential::offset(&s.scene.layers[i], &s.scene.layers[t], s.scene.fps);
    let inst = s.scene.layers[i].clone();
    let by = inst.start - (s.scene.layers[li].start + shift);
    s.change(|scene| {
        let child = Arc::make_mut(&mut scene.layers[li]);
        match essential::kind(&o) {
            Kind::Text => {
                if let Some(Json::String(words)) = essential::own_value(&inst, control) {
                    crate::richtext::replace_all(child, &words.to_str());
                    edit::follow_text_name(child);
                }
            }
            Kind::Media => {
                if let Some(Json::String(file)) = essential::own_value(&inst, control).filter(|v| matches!(v, Json::String(f) if !f.is_empty())) {
                    child.picture = wavy_core::project::Picture::None;
                    child.path = file;
                }
            }
            Kind::Color => {
                if let Some(Json::String(name)) = essential::own_value(&inst, control) {
                    let colour = Color::from_name(&name.utf16());
                    if colour.valid {
                        child.color = colour;
                        crate::richtext::whole_changed(child, &[wavy_render::rich::Setting::Color]);
                    }
                }
            }
            Kind::Effect if essential::own_value(&inst, control).is_some() => {
                if let Some(v) = essential::own_value(&inst, control) {
                    let effect = o.text("effect").to_string();
                    settings::keep_colour(child, &effect, &o.text("key").to_string(), v);
                }
            }
            _ => {
                for named in instances::targets(&o) {
                    if let Some(c) = inst.find_extra(&essential::curve_id(control, &named)) {
                        if let Some(own) = inst.at(c) {
                            instances::put_curve(child, &named, instances::shifted(own, by));
                        }
                    }
                }
            }
        }
        essential::forget_own(Arc::make_mut(&mut scene.layers[i]), control);
    });
    true
}

// ---- Instances ----------------------------------------------------------------------

/// "<name> 2", 3...: the first not taken by a layer of the group `level`.
fn free_name(scene: &Scene, name: &str, level: &Wtf8) -> String {
    (2..).map(|n| format!("{name} {n}")).find(|n| !scene.layers.iter().any(|l| l.group_id == *level && l.name == n.as_str())).unwrap_or_default()
}

/// Create Instance: an instance of the template `t`, its own layer's look and
/// effects copied: just above `above` (the template, or another instance)
/// where it stands in the group being edited, else at the top of that group
/// from the playhead. Its place.
pub fn create_instance(s: &mut State, t: usize, above: Option<usize>) -> Option<usize> {
    let template = s.scene.layers.get(t).filter(|l| can_be_template(l))?.clone();
    let level = s.group.clone();
    if essential::would_hold_itself(&s.scene, &template.id, &level) {
        s.status = format!("{} cannot show itself: leave it first (the Main, or another group).", template.name);
        return None;
    }
    let above = above.filter(|&a| s.scene.layers.get(a).is_some_and(|l| l.group_id == level));
    // A group not fitted stays as big as the Main and its own transform does
    // not move it: the template is fitted to its visible pixels first (moving
    // nothing), so its instances are moved, turned and scaled as layers are.
    let mut next = s.scene.clone();
    if !template.group_fitted && !template.three_d {
        let renderer = s.renderer_ready();
        crate::visiblefit::fit_group(&mut next, t, renderer);
    }
    let template = next.layers[t].clone();
    let mut l = (*template).clone();
    l.id = wavy_core::project::new_id();
    l.group_id = level.clone();
    l.extra.remove(essential::TEMPLATE);
    l.extra.insert(essential::INSTANCE_OF, Json::String(template.id.clone()));
    l.name = Wtf8::from(free_name(&s.scene, &template.name.to_string(), &level).as_str());
    l.named_by_hand = true;
    l.locked = false;
    // Seen, whether or not its template is (a template is often kept
    // hidden), and matted by nothing of the template's.
    l.visible = true;
    l.isolated = false;
    l.track_matte_id = Wtf8::new();
    l.track_matte_inverted = false;
    let at = match above {
        Some(a) => {
            l.structure_id = s.scene.layers[a].structure_id.clone();
            a
        }
        None => {
            l.structure_id = Wtf8::new();
            l.start = s.scene.frame.round();
            if level.is_empty() {
                0
            } else {
                let first = s.scene.layers.iter().position(|c| c.group_id == level);
                first.or(index_of(&s.scene, &level).map(|g| g + 1)).unwrap_or(0)
            }
        }
    };
    let name = l.name.to_string();
    s.change(|scene| {
        *scene = next;
        scene.layers.insert(at, Arc::new(l));
    });
    s.chosen = Some(at);
    s.picked.clear();
    s.keys.clear();
    s.status = format!("{name}: an instance of {}. Its Essential Properties are in the Timeline; move it as any layer.", template.name);
    Some(at)
}

/// Layer > Group > Create Instance: of the group chosen (or the template of the
/// instance chosen), just above it.
pub fn create_instance_of_chosen(s: &mut State) {
    let Some(c) = s.chosen.filter(|&c| c < s.scene.layers.len()) else {
        s.status = "Select a group (a pre-comp) to make an instance of it.".into();
        return;
    };
    let t = if essential::is_instance(&s.scene.layers[c]) { essential::template_index(&s.scene, c) } else { Some(c).filter(|&c| can_be_template(&s.scene.layers[c])) };
    match t {
        Some(t) => {
            create_instance(s, t, Some(c));
        }
        None => s.status = "Select a group (a pre-comp) to make an instance of it.".into(),
    }
}

/// Layer > Group > Release Instance: the instance chosen made a group of its own.
pub fn release_chosen(s: &mut State) {
    let Some(i) = s.chosen.filter(|&c| s.scene.layers.get(c).is_some_and(|l| essential::is_instance(l))) else {
        s.status = "Select an instance to release it.".into();
        return;
    };
    let name = s.scene.layers[i].name.to_string();
    let made = s.change(|scene| instances::release(scene, i));
    match made {
        Some(ids) => s.status = format!("{name} holds {} layer{} of its own now.", ids.len(), if ids.len() == 1 { "" } else { "s" }),
        None => {
            s.history.drop_last();
            s.status = format!("{name}'s template is gone or holds it: nothing to release.");
        }
    }
}

/// Layers deleted (edit::delete_layers), a template among them first leaving
/// its instances one of their own.
pub fn delete_layers(scene: &mut Scene, targets: &[usize]) -> bool {
    let all = edit::layers_with_contents(scene, targets);
    let going: Vec<Wtf8> = all.iter().map(|&i| scene.layers[i].id.clone()).collect();
    let asked: Vec<Wtf8> = targets.iter().filter_map(|&i| scene.layers.get(i)).map(|l| l.id.clone()).collect();
    if instances::keep_instances_of(scene, &going) {
        let targets: Vec<usize> = (0..scene.layers.len()).filter(|&i| asked.contains(&scene.layers[i].id)).collect();
        return edit::delete_layers(scene, &targets);
    }
    edit::delete_layers(scene, targets)
}

// ---- The Timeline's Essential Properties ----------------------------------------------

/// An instance's rows under Essential Properties: each control of numbers
/// (not words or a colour) by its name, the curves that hold the instance's
/// own values (none while it follows the template), and its place among the
/// template's controls.
pub fn timeline_rows(scene: &Scene, i: usize) -> Vec<(String, Vec<usize>, usize)> {
    let Some(t) = essential::template_index(scene, i) else { return Vec::new() };
    let inst = &scene.layers[i];
    essential::controls(&scene.layers[t])
        .iter()
        .enumerate()
        .filter_map(|(k, o)| {
            if !matches!(essential::kind(o), Kind::Property | Kind::Effect) || is_colour(o) {
                return None;
            }
            let li = layer_named(scene, o)?;
            let control = essential::control_id(o);
            let label = o.text("label").to_string();
            let name = if label.trim().is_empty() { what_of(scene, o, li) } else { label };
            let axes = if essential::is_own(inst, &control) {
                instances::targets(o).iter().map(|named| inst.find_extra(&essential::curve_id(&control, named))).collect::<Option<Vec<usize>>>().unwrap_or_default()
            } else {
                Vec::new()
            };
            Some((name, axes, k))
        })
        .collect()
}

/// What an instance's row shows while it follows the template: each value
/// as its curve keeps it, and the template's layer and property that say how
/// it is written (the property none for an effect's setting with no curve).
pub fn followed(scene: &Scene, i: usize, k: usize) -> Vec<(f64, usize, usize)> {
    let Some(t) = essential::template_index(scene, i) else { return Vec::new() };
    let Some(o) = essential::controls(&scene.layers[t]).into_iter().nth(k) else { return Vec::new() };
    let Some(li) = layer_named(scene, &o) else { return Vec::new() };
    let child = &scene.layers[li];
    let at = template_frame(scene, i, scene.frame) - child.start;
    let frames = Frames::new(scene);
    let statics = values_at(scene, &o, li, at);
    instances::targets(&o)
        .iter()
        .enumerate()
        .map(|(d, named)| match essential::property_at(child, named) {
            Some(p) => (frames.value(li, p as i32, at), li, p),
            None => (statics.get(d).copied().unwrap_or(0.0), li, usize::MAX),
        })
        .collect()
}

/// The curves an instance's row keys and sets, made (from the template's
/// values) where it had none.
pub fn row_curves(scene: &mut Scene, i: usize, k: usize) -> Vec<usize> {
    let Some(t) = essential::template_index(scene, i) else { return Vec::new() };
    let Some(o) = essential::controls(&scene.layers[t]).into_iter().nth(k) else { return Vec::new() };
    make_own(scene, i, &o)
}

/// The control and instance a curve of an instance stands for, for the
/// property menu: the control's id.
pub fn own_curve_control(l: &Layer, p: usize) -> Option<Wtf8> {
    let id = l.extra_curve_ids.get(p.checked_sub(PROPERTY_COUNT)?)?.to_string();
    essential::read_curve_id(&id).map(|(control, _)| Wtf8::from(control))
}

/// A control on the template `t` for its layer `li`, as a project holds it.
#[cfg(test)]
pub fn with_control(s: &mut State, t: usize, li: usize, kind: &str, properties: &[usize]) -> Wtf8 {
    let id = essential::new_control_id();
    let mut o = Object::new();
    o.insert("id", Json::String(id.clone()));
    o.insert("kind", Json::String(Wtf8::from(kind)));
    o.insert("layer", Json::String(s.scene.layers[li].id.clone()));
    if !properties.is_empty() {
        o.insert("properties", Json::Array(properties.iter().map(|p| Json::String(Wtf8::from(format!("p:{p}").as_str()))).collect()));
    }
    s.change(|scene| {
        let mut list = essential::controls(&scene.layers[t]);
        list.push(o);
        essential::set_controls(Arc::make_mut(&mut scene.layers[t]), list);
    });
    id
}

#[cfg(test)]
mod tests {
    use super::*;
    use wavy_core::project::slot;

    /// A Main with a text and a box pre-composed into "Lyric Box".
    fn state() -> (State, usize) {
        let mut s = State::for_tests();
        s.change(|scene| {
            scene.layers.clear();
            edit::add_layer(scene, "rect", &Wtf8::new());
            edit::add_layer(scene, "text", &Wtf8::new());
        });
        s.chosen = Some(0);
        s.picked = [0, 1].into_iter().collect();
        s.group_layers("Lyric Box", false, false);
        let t = s.scene.layers.iter().position(|l| l.kind == "group").expect("the group");
        (s, t)
    }

    fn text_layer(s: &State) -> usize {
        s.scene.layers.iter().position(|l| l.kind == "text").expect("the text")
    }

    #[test]
    fn an_instance_gets_values_of_its_own_and_gives_them_back() {
        let (mut s, t) = state();
        let text = text_layer(&s);
        let words = with_control(&mut s, t, text, "text", &[]);
        let fade = with_control(&mut s, t, text, "property", &[slot::OPACITY]);
        assert!(essential::is_template(&s.scene.layers[t]));
        // An instance, just above the template.
        s.chosen = Some(t);
        create_instance_of_chosen(&mut s);
        let i = s.chosen.expect("the instance");
        assert!(essential::is_instance(&s.scene.layers[i]));
        let t = essential::template_index(&s.scene, i).expect("its template");
        // Its own words, as a project made before holds them; the template keeps its.
        let o = essential::find_control(&s.scene.layers[t], &words).unwrap().1;
        let li = layer_named(&s.scene, &o).unwrap();
        s.change(|scene| {
            make_own(scene, i, &o);
            essential::set_own_value(Arc::make_mut(&mut scene.layers[i]), &words, Some(Json::String("Instance words".into())));
        });
        let drawn = instances::expand(&s.scene);
        let copy = drawn.layers.iter().find(|l| l.group_id == s.scene.layers[i].id && l.kind == "text").expect("its copy");
        assert_eq!(copy.text.to_string(), "Instance words");
        assert_ne!(s.scene.layers[li].text.to_string(), "Instance words");
        // Its fade follows the template until it is given one, in the
        // Timeline: its one row of numbers.
        let k = essential::find_control(&s.scene.layers[t], &fade).unwrap().0;
        assert!((followed(&s.scene, i, k)[0].0 - 1.0).abs() < 1e-9);
        let rows = timeline_rows(&s.scene, i);
        assert_eq!((rows.len(), rows[0].1.len(), rows[0].2), (1, 0, k));
        let own = row_curves(&mut s.scene, i, k);
        assert_eq!(own.len(), 1);
        assert_eq!(own_curve_control(&s.scene.layers[i], own[0]), Some(fade.clone()));
        Arc::make_mut(&mut s.scene.layers[i]).at_mut(own[0]).unwrap().base = 0.4;
        assert!(essential::is_own(&s.scene.layers[i], &fade));
        assert_eq!(timeline_rows(&s.scene, i)[0].1, own);
        assert!((s.scene.layers[li].p[slot::OPACITY].base - 1.0).abs() < 1e-9, "the template's own is kept");
        // Pushed to the template: the template's fade, and the instance follows.
        assert!(push(&mut s, i, &fade));
        assert!((s.scene.layers[li].p[slot::OPACITY].base - 0.4).abs() < 1e-9);
        assert!(!essential::is_own(&s.scene.layers[i], &fade));
        assert!(timeline_rows(&s.scene, i)[0].1.is_empty());
        assert!((followed(&s.scene, i, k)[0].0 - 0.4).abs() < 1e-9);
        // Reverted: the words follow the template again.
        revert(&mut s, i, &words);
        assert!(essential::own(&s.scene.layers[i]).is_empty());
    }

    #[test]
    fn a_template_deleted_hands_its_layers_to_an_instance() {
        let (mut s, t) = state();
        let text = text_layer(&s);
        with_control(&mut s, t, text, "text", &[]);
        s.chosen = Some(t);
        create_instance_of_chosen(&mut s);
        let t = s.scene.layers.iter().position(|l| essential::is_template(l)).unwrap();
        let before = s.scene.layers.len();
        s.change(|scene| delete_layers(scene, &[t]));
        // The template and its two layers went; the instance holds copies.
        assert_eq!(s.scene.layers.len(), before - 3 + 2);
        let heir = s.scene.layers.iter().position(|l| l.kind == "group").unwrap();
        assert!(!essential::is_instance(&s.scene.layers[heir]));
        assert!(essential::is_template(&s.scene.layers[heir]));
        assert_eq!(essential::contents(&s.scene, heir).len(), 2);
    }

    #[test]
    fn released_and_never_inside_itself() {
        let (mut s, t) = state();
        s.chosen = Some(t);
        create_instance_of_chosen(&mut s);
        let i = s.chosen.unwrap();
        // Inside the template, no instance of it.
        let t = essential::template_index(&s.scene, i).unwrap();
        let id = s.scene.layers[t].id.clone();
        s.group = id;
        assert!(create_instance(&mut s, t, None).is_none());
        s.group = Wtf8::new();
        s.chosen = Some(i);
        release_chosen(&mut s);
        let i = s.scene.layers.iter().position(|l| l.name.to_string().ends_with(" 2")).unwrap();
        assert!(!essential::is_instance(&s.scene.layers[i]));
        assert_eq!(essential::contents(&s.scene, i).len(), 2);
    }
}
