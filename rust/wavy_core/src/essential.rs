//! Essential Graphics and Master Properties, as After Effects has them: a
//! group (a pre-comp) made a template shows some of what its layers hold as
//! controls of its own, each under a name; an instance of it is a group layer
//! that holds no layers of its own but shows the template's, with values of
//! its own for those controls where it was given them -- the rest follow the
//! template, as an After Effects pre-comp's Master Properties follow theirs
//! until overridden.
//!
//! The controls are kept as the Controls Board keeps its entries (a layer by
//! its id and what of it: "property" with the "properties" it shows, "effect"
//! with the "effect" and its setting's "key", "text" for the words, "color"
//! for the layer's own colour -- a text's, a shape's, a solid's -- and "media"
//! for a picture's or a video's file, replaced in each instance), each with
//! an "id" of its own and the "label" it was given; "heading" rows gather the
//! controls under them and "comment" rows say something. Everything is kept
//! among a layer's own settings, so a project with templates reads anywhere:
//!
//! - on the template: "essentialGraphics": {"name", "controls": [...]};
//! - on an instance: "instanceOf" (the template's id), "essentialOwn" (the
//!   controls given values of their own) and "essentialValues" (those values
//!   that are words or colours); its numbers are its own curves
//!   "Essential/<control>/<what>", keyed and driven as any other.

use std::collections::HashMap;

use crate::project::{Json, Layer, Object, Scene, Wtf8, PROPERTY_COUNT};

pub const TEMPLATE: &str = "essentialGraphics";
pub const INSTANCE_OF: &str = "instanceOf";
pub const OWN: &str = "essentialOwn";
pub const VALUES: &str = "essentialValues";
pub const OPEN: &str = "essentialExpanded";
/// The curves an instance's numbers are kept in start so.
pub const CURVES: &str = "Essential/";

/// What a control shows, by its "kind".
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Property,
    Effect,
    Text,
    Color,
    Media,
    Heading,
    Comment,
}

pub fn kind(o: &Object) -> Kind {
    match o.text("kind").to_str().as_ref() {
        "effect" => Kind::Effect,
        "text" => Kind::Text,
        "color" => Kind::Color,
        "media" => Kind::Media,
        "heading" => Kind::Heading,
        "comment" => Kind::Comment,
        _ => Kind::Property,
    }
}

/// A control of a layer: one that shows a value (not a heading or comment).
pub fn shows_value(o: &Object) -> bool {
    !matches!(kind(o), Kind::Heading | Kind::Comment)
}

fn template_of_layer(l: &Layer) -> Option<&Object> {
    l.extra.get(TEMPLATE).and_then(Json::as_object)
}

/// The template's controls, in order.
pub fn controls(l: &Layer) -> Vec<Object> {
    template_of_layer(l)
        .and_then(|t| t.get("controls"))
        .and_then(Json::as_array)
        .map(|a| a.iter().filter_map(Json::as_object).cloned().collect())
        .unwrap_or_default()
}

/// The controls written back; a template with none and no name of its own
/// is no template.
pub fn set_controls(l: &mut Layer, list: Vec<Object>) {
    let mut held = template_of_layer(l).cloned().unwrap_or_default();
    if list.is_empty() {
        held.remove("controls");
    } else {
        held.insert("controls", Json::Array(list.into_iter().map(Json::Object).collect()));
    }
    if held.is_empty() {
        l.extra.remove(TEMPLATE);
    } else {
        l.extra.insert(TEMPLATE, Json::Object(held));
    }
}

/// Whether the group has controls for its instances.
pub fn is_template(l: &Layer) -> bool {
    l.kind == "group" && !is_instance(l) && controls(l).iter().any(shows_value)
}

/// The template's name (After Effects' "Name" field): its own, else the
/// group's.
pub fn template_name(l: &Layer) -> Wtf8 {
    let own = template_of_layer(l).map(|t| t.text("name")).unwrap_or_default();
    if own.to_str().trim().is_empty() {
        l.name.clone()
    } else {
        own
    }
}

pub fn set_template_name(l: &mut Layer, name: &str) {
    let mut held = template_of_layer(l).cloned().unwrap_or_default();
    if name.trim().is_empty() || name.trim() == l.name.to_str() {
        held.remove("name");
    } else {
        held.insert("name", Json::String(Wtf8::from(name.trim())));
    }
    if held.is_empty() {
        l.extra.remove(TEMPLATE);
    } else {
        l.extra.insert(TEMPLATE, Json::Object(held));
    }
}

pub fn control_id(o: &Object) -> Wtf8 {
    o.text("id")
}

/// A control's own id: eight hex digits, as an Expression Control's uid.
pub fn new_control_id() -> Wtf8 {
    Wtf8::from(crate::project::new_id().to_str()[..8].to_string())
}

/// The control `id` of the template and its place.
pub fn find_control(l: &Layer, id: &Wtf8) -> Option<(usize, Object)> {
    controls(l).into_iter().enumerate().find(|(_, o)| control_id(o) == *id)
}

// ---- Instances ------------------------------------------------------------------------

/// The template an instance shows (its id), empty for any other layer.
pub fn instance_of(l: &Layer) -> Wtf8 {
    if l.kind != "group" {
        return Wtf8::new();
    }
    l.extra.text(INSTANCE_OF)
}

pub fn is_instance(l: &Layer) -> bool {
    l.kind == "group" && l.extra.get(INSTANCE_OF).is_some_and(|v| matches!(v, Json::String(s) if !s.is_empty()))
}

/// The template layer `i` is an instance of: a group that is no instance
/// itself, by its id.
pub fn template_index(scene: &Scene, i: usize) -> Option<usize> {
    let id = instance_of(scene.layers.get(i)?);
    if id.is_empty() {
        return None;
    }
    scene.layers.iter().position(|l| l.id == id && l.kind == "group" && !is_instance(l))
}

/// The instances of the template `id`, in the Main's order.
pub fn instances_of(scene: &Scene, id: &Wtf8) -> Vec<usize> {
    (0..scene.layers.len()).filter(|&i| is_instance(&scene.layers[i]) && instance_of(&scene.layers[i]) == *id).collect()
}

/// The controls an instance has values of its own for.
pub fn own(l: &Layer) -> Vec<Wtf8> {
    l.extra.get(OWN).and_then(Json::as_array).map(|a| a.iter().filter_map(|v| if let Json::String(s) = v { Some(s.clone()) } else { None }).collect()).unwrap_or_default()
}

pub fn is_own(l: &Layer, control: &Wtf8) -> bool {
    own(l).contains(control)
}

pub fn set_own(l: &mut Layer, control: &Wtf8, on: bool) {
    let mut list = own(l);
    let there = list.contains(control);
    if on == there {
        return;
    }
    if on {
        list.push(control.clone());
    } else {
        list.retain(|c| c != control);
    }
    if list.is_empty() {
        l.extra.remove(OWN);
    } else {
        l.extra.insert(OWN, Json::Array(list.into_iter().map(Json::String).collect()));
    }
}

/// An instance's own words or colour for a control.
pub fn own_value(l: &Layer, control: &Wtf8) -> Option<Json> {
    l.extra.get(VALUES).and_then(Json::as_object).and_then(|o| o.get(&control.to_str())).cloned()
}

pub fn set_own_value(l: &mut Layer, control: &Wtf8, value: Option<Json>) {
    let mut held = l.extra.get(VALUES).and_then(Json::as_object).cloned().unwrap_or_default();
    match value {
        Some(v) => held.insert(&control.to_str(), v),
        None => {
            held.remove(&control.to_str());
        }
    }
    if held.is_empty() {
        l.extra.remove(VALUES);
    } else {
        l.extra.insert(VALUES, Json::Object(held));
    }
}

/// "Essential/<control>/<what>": the curve an instance keeps a number of
/// its own in; `what` is the property it stands for ("p:<n>" for one of a
/// layer's own, "x:<id>" for another curve).
pub fn curve_id(control: &Wtf8, what: &str) -> Wtf8 {
    Wtf8::from(format!("{CURVES}{control}/{what}"))
}

/// The control and the property a curve of an instance stands for.
pub fn read_curve_id(id: &str) -> Option<(&str, &str)> {
    let rest = id.strip_prefix(CURVES)?;
    let (control, what) = rest.split_once('/')?;
    (!control.is_empty() && !what.is_empty()).then_some((control, what))
}

/// The instance's own values for the control taken away: it follows its
/// template again (Revert to Master).
pub fn forget_own(l: &mut Layer, control: &Wtf8) {
    set_own(l, control, false);
    set_own_value(l, control, None);
    let prefix = format!("{CURVES}{control}/");
    let gone: Vec<Wtf8> = l.extra_curve_ids.iter().filter(|id| id.to_str().starts_with(&prefix)).cloned().collect();
    for id in gone {
        l.remove_extra(&id);
    }
}

/// The curves of an instance that stand for the control, by what each stands
/// for.
pub fn own_curves(l: &Layer, control: &Wtf8) -> Vec<(String, usize)> {
    let prefix = format!("{CURVES}{control}/");
    l.extra_curve_ids
        .iter()
        .enumerate()
        .filter_map(|(k, id)| id.to_str().strip_prefix(&prefix).map(|what| (what.to_string(), PROPERTY_COUNT + k)))
        .collect()
}

/// "p:<n>" or "x:<id>": the property a control's entry names, on `l`.
pub fn property_at(l: &Layer, named: &str) -> Option<usize> {
    if let Some(n) = named.strip_prefix("p:") {
        return n.parse::<usize>().ok().filter(|&p| p < PROPERTY_COUNT);
    }
    named.strip_prefix("x:").and_then(|id| l.find_extra(&Wtf8::from(id)))
}

/// packLegacyProperty: the wipes' sliders, layer properties of their own
/// from before the wipes moved into a pack.
pub fn legacy_slot(effect: &str, key: &str) -> Option<usize> {
    use crate::project::slot;
    match (effect, key) {
        ("Linear Wipe", "completion") => Some(slot::WIPE_LINEAR_COMPLETION),
        ("Linear Wipe", "angle") => Some(slot::WIPE_LINEAR_ANGLE),
        ("Linear Wipe", "feather") => Some(slot::WIPE_LINEAR_FEATHER),
        ("Radial Wipe", "completion") => Some(slot::WIPE_RADIAL_COMPLETION),
        ("Radial Wipe", "start") => Some(slot::WIPE_RADIAL_START),
        ("Radial Wipe", "feather") => Some(slot::WIPE_RADIAL_FEATHER),
        _ => None,
    }
}

/// The property an effect's setting is kept in: one of the layer's own for
/// the wipes, else its curve "<effect>/<setting>".
pub fn effect_target(effect: &str, key: &str) -> String {
    match legacy_slot(effect, key) {
        Some(p) => format!("p:{p}"),
        None => format!("x:{effect}/{key}"),
    }
}

/// What a control's numbers stand for on its layer, in order ("p:<n>",
/// "x:<id>"); none for words or a colour.
pub fn targets(o: &Object) -> Vec<String> {
    match kind(o) {
        Kind::Property => o.get("properties").and_then(Json::as_array).unwrap_or(&[]).iter().map(|v| v.to_text().to_string()).collect(),
        Kind::Effect => vec![effect_target(&o.text("effect").to_string(), &o.text("key").to_string())],
        _ => Vec::new(),
    }
}

/// The name a control goes by: its own, else its layer's and what of it
/// ("Title \u{B7} Opacity").
pub fn control_name(scene: &Scene, o: &Object) -> String {
    let label = o.text("label").to_string();
    if !label.trim().is_empty() {
        return label.trim().to_string();
    }
    let Some(l) = scene.layers.iter().find(|l| l.id == o.text("layer")) else { return String::new() };
    let what = match kind(o) {
        Kind::Text => "Source Text".to_string(),
        Kind::Color => "Color".to_string(),
        Kind::Media => "Media".to_string(),
        Kind::Effect => o.text("key").to_string(),
        _ => match targets(o).first().and_then(|t| property_at(l, t)) {
            Some(p) if p < PROPERTY_COUNT => {
                let name = crate::project::name_of(l, p);
                name.strip_prefix("X ").filter(|_| targets(o).len() > 1).unwrap_or(name).to_string()
            }
            Some(p) => l.extra_curve_ids[p - PROPERTY_COUNT].to_string().rsplit('/').next().unwrap_or("").to_string(),
            None => String::new(),
        },
    };
    format!("{} \u{B7} {what}", l.name)
}

/// Where a layer's markers and time count from (layerSourceStart).
fn source_start(l: &Layer, fps: i32) -> f64 {
    crate::project::layer_source_start(l, fps)
}

/// How many frames an instance's layers stand after its template's: the
/// template's time starts where the instance's does.
pub fn offset(instance: &Layer, template: &Layer, fps: i32) -> f64 {
    source_start(instance, fps) - source_start(template, fps)
}

// ---- Copies -------------------------------------------------------------------------

/// renewLayerIds for templates: the layers a copied template's controls name
/// pointed at their copies, an instance of a template copied with it at the
/// copy.
pub fn renew_links(l: &mut Layer, map: &HashMap<Wtf8, Wtf8>) {
    if let Some(to) = map.get(&instance_of(l)) {
        l.extra.insert(INSTANCE_OF, Json::String(to.clone()));
    }
    let list = controls(l);
    if list.iter().any(|o| map.contains_key(&o.text("layer"))) {
        let list = list
            .into_iter()
            .map(|mut o| {
                if let Some(to) = map.get(&o.text("layer")) {
                    o.insert("layer", Json::String(to.clone()));
                }
                o
            })
            .collect();
        set_controls(l, list);
    }
}

/// The layers inside the group `i` however deep (by the groups they are
/// in), in the Main's order, the group not among them.
pub fn contents(scene: &Scene, i: usize) -> Vec<usize> {
    contents_of(&scene.layers, i)
}

pub fn contents_of(layers: &[std::sync::Arc<Layer>], i: usize) -> Vec<usize> {
    let Some(group) = layers.get(i) else { return Vec::new() };
    let mut inside: Vec<Wtf8> = vec![group.id.clone()];
    let mut more = true;
    while more {
        more = false;
        for l in layers {
            if l.kind == "group" && inside.contains(&l.group_id) && !inside.contains(&l.id) {
                inside.push(l.id.clone());
                more = true;
            }
        }
    }
    (0..layers.len()).filter(|&k| k != i && inside.contains(&layers[k].group_id)).collect()
}

/// A group seen alone (edit::composition_scene) given the templates its
/// instances show that stand outside it, with their layers, hidden: drawn
/// only in their instances.
pub fn bring_templates(alone: &mut Scene, whole: &Scene) {
    for _ in 0..16 {
        let present: std::collections::HashSet<Wtf8> = alone.layers.iter().map(|l| l.id.clone()).collect();
        let wanted: Vec<Wtf8> = alone.layers.iter().filter(|l| is_instance(l)).map(|l| instance_of(l)).filter(|t| !present.contains(t)).collect();
        let mut added = false;
        for id in wanted {
            if alone.layers.iter().any(|l| l.id == id) {
                continue;
            }
            let Some(t) = whole.layers.iter().position(|l| l.id == id && l.kind == "group" && !is_instance(l)) else { continue };
            let mut template = (*whole.layers[t]).clone();
            template.visible = false;
            alone.layers.push(std::sync::Arc::new(template));
            for c in contents(whole, t) {
                if !present.contains(&whole.layers[c].id) {
                    alone.layers.push(whole.layers[c].clone());
                }
            }
            added = true;
        }
        if !added {
            break;
        }
    }
}

/// Whether placing an instance of the template `template` inside the group
/// `level` (empty: the Main) would put the template inside itself.
pub fn would_hold_itself(scene: &Scene, template: &Wtf8, level: &Wtf8) -> bool {
    let mut at = level.clone();
    let mut seen = 0;
    while !at.is_empty() && seen < 64 {
        if at == *template {
            return true;
        }
        let Some(l) = scene.layers.iter().find(|l| l.id == at) else { return false };
        // Inside an instance of it, too.
        if instance_of(l) == *template {
            return true;
        }
        at = l.group_id.clone();
        seen += 1;
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(pairs: &[(&str, &str)]) -> Object {
        let mut o = Object::new();
        for (k, v) in pairs {
            o.insert(k, Json::String(Wtf8::from(*v)));
        }
        o
    }

    #[test]
    fn controls_kept_on_the_group_and_followed_into_copies() {
        let mut g = Layer::new();
        g.kind = "group".into();
        g.name = "Lyric Box".into();
        assert!(!is_template(&g));
        set_controls(&mut g, vec![entry(&[("id", "c1"), ("layer", "a"), ("kind", "text")]), entry(&[("id", "h1"), ("kind", "heading"), ("label", "Colours")])]);
        assert!(is_template(&g));
        assert_eq!(template_name(&g).to_string(), "Lyric Box");
        set_template_name(&mut g, "  Title Card ");
        assert_eq!(template_name(&g).to_string(), "Title Card");
        let map: HashMap<Wtf8, Wtf8> = [(Wtf8::from("a"), Wtf8::from("b"))].into_iter().collect();
        renew_links(&mut g, &map);
        assert_eq!(controls(&g)[0].text("layer").to_string(), "b");
        assert_eq!(kind(&controls(&g)[1]), Kind::Heading);
        set_controls(&mut g, Vec::new());
        assert_eq!(template_name(&g).to_string(), "Title Card", "the name stays");
        set_template_name(&mut g, "");
        assert!(!g.extra.contains(TEMPLATE));
    }

    /// An Orientation of an instance's own turns as the template's does: the shortest way, once
    /// around -- a layer's own (its three known by their numbers) and a stacked transform's.
    #[test]
    fn an_instances_own_orientation_turns_the_shortest_way() {
        use crate::{edit, orientation};
        let c = Wtf8::from("c1");
        for named in [["p:80", "p:81", "p:82"], ["x:Xform/t/OrientationX", "x:Xform/t/OrientationY", "x:Xform/t/OrientationZ"]] {
            let mut s = Scene::default();
            let mut i = Layer::new();
            i.kind = "group".into();
            i.extra.insert(INSTANCE_OF, Json::String("t".into()));
            let [x, y, z] = named.map(|what| i.add_extra(&curve_id(&c, what), 0.0));
            let other = i.add_extra(&curve_id(&c, "p:8"), 0.0);
            s.layers.push(std::sync::Arc::new(i));
            for (p, from) in [(x, 0.0), (y, 350.0), (z, 0.0)] {
                edit::set_animated(&mut s, 0, p, 0.0, from, true);
            }
            // One of the three keyed is all of them keyed.
            edit::set_property(&mut s, 0, y, 20.0, 10.0);
            let l = &s.layers[0];
            for p in [x, y, z] {
                let frames: Vec<f64> = l.at(p).map(|q| q.keys.keys().iter().map(|k| k.frame).collect()).unwrap_or_default();
                assert_eq!((l.dimensions_with(p), frames), (vec![x, y, z], vec![0.0, 20.0]), "{named:?}");
            }
            assert_eq!(l.dimensions_with(other), [other]);
            for (t, angle) in [(5.0, 355.0), (15.0, 5.0), (20.0, 10.0)] {
                assert!((l.keyed_at(y, t) - angle).abs() < 1e-9, "{named:?} at {t}: {}", l.keyed_at(y, t));
            }
            assert!(orientation::is_angle(l, z) && !orientation::is_angle(l, other));
        }
    }

    #[test]
    fn an_instance_keeps_its_own_values_apart() {
        let mut i = Layer::new();
        i.kind = "group".into();
        i.extra.insert(INSTANCE_OF, Json::String("t".into()));
        assert!(is_instance(&i));
        let c = Wtf8::from("c1");
        set_own(&mut i, &c, true);
        set_own_value(&mut i, &c, Some(Json::String("Hello".into())));
        let at = i.add_extra(&curve_id(&c, "p:5"), 0.5);
        assert_eq!(read_curve_id(&i.extra_curve_ids[at - PROPERTY_COUNT].to_string()), Some(("c1", "p:5")));
        assert_eq!(own_curves(&i, &c), vec![("p:5".to_string(), at)]);
        assert!(is_own(&i, &c));
        forget_own(&mut i, &c);
        assert!(!is_own(&i, &c) && own_value(&i, &c).is_none() && i.extra_curves.is_empty());
        assert!(!i.extra.contains(OWN) && !i.extra.contains(VALUES));
        let map: HashMap<Wtf8, Wtf8> = [(Wtf8::from("t"), Wtf8::from("t2"))].into_iter().collect();
        renew_links(&mut i, &map);
        assert_eq!(instance_of(&i).to_string(), "t2");
    }

    #[test]
    fn a_group_seen_alone_brings_the_templates_its_instances_show() {
        let mut s = Scene::default();
        let mut t = Layer::new();
        t.kind = "group".into();
        t.id = "t".into();
        let mut a = Layer::new();
        a.id = "a".into();
        a.group_id = "t".into();
        let mut g = Layer::new();
        g.kind = "group".into();
        g.id = "g".into();
        let mut inst = Layer::new();
        inst.kind = "group".into();
        inst.id = "i".into();
        inst.group_id = "g".into();
        inst.extra.insert(INSTANCE_OF, Json::String("t".into()));
        for l in [t, a, g, inst] {
            s.layers.push(std::sync::Arc::new(l));
        }
        let alone = crate::edit::composition_scene(&s, &"g".into());
        let ids: Vec<String> = alone.layers.iter().map(|l| l.id.to_string()).collect();
        assert_eq!(ids, ["i", "t", "a"]);
        assert!(!alone.layers[1].visible, "the template brought along draws nothing of itself");
    }

    /// Saved and read again, a template's controls and an instance's own
    /// values (words and a keyed curve) are as they were.
    #[test]
    fn templates_and_instances_are_saved_and_read() {
        let mut s = Scene::default();
        let mut g = Layer::new();
        g.kind = "group".into();
        g.name = "Lyric Box".into();
        let template = g.id.clone();
        set_controls(&mut g, vec![{
            let mut o = Object::new();
            o.insert("id", Json::String("c1".into()));
            o.insert("kind", Json::String("text".into()));
            o.insert("layer", Json::String("x".into()));
            o.insert("label", Json::String("Title".into()));
            o
        }]);
        set_template_name(&mut g, "Lyric");
        let mut i = Layer::new();
        i.kind = "group".into();
        i.extra.insert(INSTANCE_OF, Json::String(template.clone()));
        let c = Wtf8::from("c1");
        set_own(&mut i, &c, true);
        set_own_value(&mut i, &c, Some(Json::String("Kotonoha".into())));
        let at = i.add_extra(&curve_id(&c, "p:5"), 0.5);
        i.at_mut(at).unwrap().keys.edit(|k| crate::keys::set(k, 12.0, 0.25));
        s.layers = vec![std::sync::Arc::new(i), std::sync::Arc::new(g)];
        let text = crate::project::write::write_project(&s, false);
        let back = crate::project::read_project(&text).expect("reads");
        assert!(is_instance(&back.layers[0]));
        assert_eq!(template_index(&back, 0), Some(1));
        assert_eq!(own_value(&back.layers[0], &c), Some(Json::String("Kotonoha".into())));
        assert_eq!(own_curves(&back.layers[0], &c).len(), 1);
        let curve = back.layers[0].at(own_curves(&back.layers[0], &c)[0].1).unwrap();
        assert_eq!(curve.keys.keys()[0].frame, 12.0);
        assert_eq!(template_name(&back.layers[1]).to_string(), "Lyric");
        assert_eq!(controls(&back.layers[1])[0].text("label").to_string(), "Title");
    }

    #[test]
    fn a_template_is_never_put_inside_itself() {
        let mut s = Scene::default();
        let mut g = Layer::new();
        g.kind = "group".into();
        g.id = "t".into();
        let mut inner = Layer::new();
        inner.kind = "group".into();
        inner.id = "inner".into();
        inner.group_id = "t".into();
        let mut other = Layer::new();
        other.kind = "group".into();
        other.id = "o".into();
        let mut inst = Layer::new();
        inst.kind = "group".into();
        inst.id = "i".into();
        inst.extra.insert(INSTANCE_OF, Json::String("t".into()));
        for l in [g, inner, other, inst] {
            s.layers.push(std::sync::Arc::new(l));
        }
        assert!(would_hold_itself(&s, &"t".into(), &"t".into()));
        assert!(would_hold_itself(&s, &"t".into(), &"inner".into()));
        assert!(would_hold_itself(&s, &"t".into(), &"i".into()));
        assert!(!would_hold_itself(&s, &"t".into(), &"o".into()));
        assert!(!would_hold_itself(&s, &"t".into(), &Wtf8::new()));
        assert_eq!(template_index(&s, 3), Some(0));
        assert_eq!(instances_of(&s, &"t".into()), vec![3]);
        assert_eq!(contents(&s, 0), vec![1]);
    }
}
