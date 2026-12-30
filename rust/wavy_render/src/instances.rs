//! Instances of templates (Essential Graphics' Master Properties) as they are
//! drawn: before anything is, each instance is given copies of its template's
//! layers -- ids of their own, moved in time to where the instance's time
//! starts, the instance's own values put into them -- added at the end of the
//! Main, so every layer keeps its place and a group draws them as its own.
//! An instance inside a template is given its copies in turn; a template that
//! would show itself, however deep, shows nothing there.

use std::borrow::Cow;
use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Arc;

use wavy_core::essential::{self, Kind};
use wavy_core::project::{settings, Json, Layer, Object, Property, Scene, Wtf8, PROPERTY_COUNT};

/// How deep instances inside templates are followed, and the most layers
/// they may add.
const DEPTH: usize = 12;
const MOST_LAYERS: usize = 20_000;

/// The id the copy of a template's layer `child` goes by inside `instance`.
pub fn copy_id(instance: &Wtf8, child: &Wtf8) -> Wtf8 {
    Wtf8::from(format!("{instance}~{child}"))
}

/// What the instances add to a Main: their own layers as they are drawn (a
/// template's box is its instances'), and the layers made for them.
struct Made {
    changed: Vec<(usize, Arc<Layer>)>,
    added: Vec<Arc<Layer>>,
}

struct Last {
    layers: Vec<Arc<Layer>>,
    fps: i32,
    made: Arc<Made>,
}

thread_local!(static LAST: RefCell<Option<Last>> = const { RefCell::new(None) });

/// Whether the Main has an instance to give layers to.
pub fn has_instances(s: &Scene) -> bool {
    s.layers.iter().any(|l| essential::is_instance(l))
}

/// The groups that hold layers already: an instance among them was given
/// its layers (or holds some of its own), and is given no more.
fn filled(layers: &[Arc<Layer>]) -> std::collections::HashSet<Wtf8> {
    layers.iter().filter(|l| !l.group_id.is_empty()).map(|l| l.group_id.clone()).collect()
}

/// Whether an instance of the Main waits for its template's layers.
fn waiting(s: &Scene) -> bool {
    if !has_instances(s) {
        return false;
    }
    let filled = filled(&s.layers);
    s.layers.iter().any(|l| essential::is_instance(l) && !filled.contains(&l.id))
}

/// The Main as it is drawn: every instance with its template's layers. The
/// Main itself where none waits for them (a Main already made so among
/// them); the last one made again while the Main is the same.
pub fn expand(s: &Scene) -> Cow<'_, Scene> {
    if !waiting(s) {
        return Cow::Borrowed(s);
    }
    let made = LAST.with(|last| {
        let mut last = last.borrow_mut();
        if let Some(l) = last.as_ref() {
            if l.fps == s.fps && l.layers.len() == s.layers.len() && l.layers.iter().zip(&s.layers).all(|(a, b)| Arc::ptr_eq(a, b)) {
                return l.made.clone();
            }
        }
        let made = Arc::new(make(s));
        *last = Some(Last { layers: s.layers.clone(), fps: s.fps, made: made.clone() });
        made
    });
    let mut out = s.clone();
    for (i, l) in &made.changed {
        out.layers[*i] = l.clone();
    }
    out.layers.extend(made.added.iter().cloned());
    Cow::Owned(out)
}

fn make(s: &Scene) -> Made {
    let real = s.layers.len();
    let mut layers: Vec<Arc<Layer>> = s.layers.clone();
    let mut changed: Vec<usize> = Vec::new();
    let mut done = filled(&layers);
    // The templates an instance made here stands inside.
    let mut above: HashMap<Wtf8, Vec<Wtf8>> = HashMap::new();
    'rounds: for _ in 0..DEPTH {
        let todo: Vec<usize> = (0..layers.len()).filter(|&i| essential::is_instance(&layers[i]) && !done.contains(&layers[i].id)).collect();
        if todo.is_empty() {
            break;
        }
        for i in todo {
            let instance = layers[i].clone();
            done.insert(instance.id.clone());
            let wanted = essential::instance_of(&instance);
            // A template is a group of the Main's own, no instance itself.
            let Some(t) = (0..real).find(|&k| layers[k].id == wanted && layers[k].kind == "group" && !essential::is_instance(&layers[k])) else { continue };
            let chain = above.get(&instance.id).cloned().unwrap_or_default();
            if chain.contains(&wanted) || chain.len() >= DEPTH || is_inside(&layers, i, &wanted) {
                continue;
            }
            let template = layers[t].clone();
            // A fitted instance draws its template's box (Fit to Visible
            // Pixels fits them together); one not fitted stays as big as the
            // Main, its own transform not applied, as a group not fitted.
            if instance.group_fitted && template.group_fitted && instance.group_box != template.group_box {
                let l = Arc::make_mut(&mut layers[i]);
                l.group_box = template.group_box;
                if i < real {
                    changed.push(i);
                }
            }
            let inside = essential::contents_of(&layers[..real], t);
            let mut links: HashMap<Wtf8, Wtf8> = inside.iter().map(|&c| (layers[c].id.clone(), copy_id(&instance.id, &layers[c].id))).collect();
            links.insert(template.id.clone(), instance.id.clone());
            let shift = essential::offset(&instance, &template, s.fps);
            let controls = essential::controls(&template);
            let own = essential::own(&instance);
            let mut below = chain.clone();
            below.push(wanted.clone());
            for &c in &inside {
                let mut l: Layer = (*layers[c]).clone();
                let original = l.id.clone();
                relink(&mut l, &links);
                l.start += shift;
                for o in controls.iter().filter(|o| o.text("layer") == original) {
                    let control = essential::control_id(o);
                    if own.contains(&control) {
                        put_own(&mut l, o, &control, &instance);
                    }
                }
                if essential::is_instance(&l) {
                    above.insert(l.id.clone(), below.clone());
                }
                layers.push(Arc::new(l));
            }
            if layers.len() > real + MOST_LAYERS {
                break 'rounds;
            }
        }
    }
    changed.sort_unstable();
    changed.dedup();
    Made { changed: changed.into_iter().map(|i| (i, layers[i].clone())).collect(), added: layers.split_off(real) }
}

/// Whether layer `i` stands inside the group `id`, however deep.
fn is_inside(layers: &[Arc<Layer>], i: usize, id: &Wtf8) -> bool {
    let mut at = layers[i].group_id.clone();
    for _ in 0..64 {
        if at.is_empty() {
            return false;
        }
        if at == *id {
            return true;
        }
        match layers.iter().find(|l| l.id == at) {
            Some(l) => at = l.group_id.clone(),
            None => return false,
        }
    }
    false
}

/// A copy's links to the other copies (and to the template, the instance):
/// its id, its group, parent, matte, Struktur, focus, aim, light picture,
/// projection, and the layers its effects take.
pub(crate) fn relink(l: &mut Layer, links: &HashMap<Wtf8, Wtf8>) {
    if let Some(n) = links.get(&l.id) {
        l.id = n.clone();
    }
    for link in [&mut l.group_id, &mut l.parent_id, &mut l.track_matte_id, &mut l.structure_id, &mut l.dof_follow_id] {
        if let Some(n) = links.get(link) {
            *link = n.clone();
        }
    }
    if let Some(n) = links.get(&l.aim_at_id()) {
        l.set_aim_at_id(n);
    }
    if let Some(n) = links.get(&l.light_picture()) {
        l.set_light_picture(n);
    }
    let mut cast = l.projection();
    if links.contains_key(&cast.picture) || links.contains_key(&cast.camera) {
        cast.picture = links.get(&cast.picture).cloned().unwrap_or(cast.picture);
        cast.camera = links.get(&cast.camera).cloned().unwrap_or(cast.camera);
        l.set_projection(&cast);
    }
    if mentions(&l.surface_effects, links) {
        let mut v = Json::Object(std::mem::take(&mut l.surface_effects));
        relink_json(&mut v, links);
        if let Json::Object(o) = v {
            l.surface_effects = o;
        }
    }
}

fn mentions(o: &Object, links: &HashMap<Wtf8, Wtf8>) -> bool {
    fn within(v: &Json, links: &HashMap<Wtf8, Wtf8>) -> bool {
        match v {
            Json::String(s) => links.contains_key(s),
            Json::Array(a) => a.iter().any(|v| within(v, links)),
            Json::Object(o) => o.members().iter().any(|m| within(&m.value, links)),
            _ => false,
        }
    }
    o.members().iter().any(|m| within(&m.value, links))
}

fn relink_json(v: &mut Json, links: &HashMap<Wtf8, Wtf8>) {
    match v {
        Json::String(s) => {
            if let Some(n) = links.get(s) {
                *s = n.clone();
            }
        }
        Json::Array(a) => a.iter_mut().for_each(|v| relink_json(v, links)),
        Json::Object(o) => {
            let keys: Vec<String> = o.members().iter().map(|m| m.key.to_string()).collect();
            for k in keys {
                if let Some(v) = o.get_mut(&k) {
                    relink_json(v, links);
                }
            }
        }
        _ => {}
    }
}

pub use wavy_core::essential::{effect_target, targets};

/// A curve moved `by` frames later.
pub fn shifted(p: &Property, by: f64) -> Property {
    let mut q = p.clone();
    if by != 0.0 && !q.keys.is_empty() {
        q.keys.edit(|list| {
            for k in list.keys_mut() {
                k.frame += by;
            }
        });
    }
    q
}

/// The property `named` ("p:<n>", "x:<id>") of `l` made `value`, the curve
/// made where there is none.
pub fn put_curve(l: &mut Layer, named: &str, value: Property) {
    if let Some(n) = named.strip_prefix("p:").and_then(|n| n.parse::<usize>().ok()).filter(|&n| n < PROPERTY_COUNT) {
        l.p[n] = value;
    } else if let Some(id) = named.strip_prefix("x:") {
        let at = l.add_extra(&Wtf8::from(id), value.base);
        if let Some(p) = l.at_mut(at) {
            *p = value;
        }
    }
}

/// The instance's own values for control `o` put into the copy `l` of the
/// layer it names: its curves (their keys moved from the instance's time to
/// the copy's), its words, its colour.
fn put_own(l: &mut Layer, o: &Object, control: &Wtf8, instance: &Layer) {
    let by = instance.start - l.start;
    match essential::kind(o) {
        Kind::Text => {
            if let Some(Json::String(words)) = essential::own_value(instance, control) {
                if l.kind == "text" {
                    crate::rich::replace_words(l, &words.to_str());
                }
            }
        }
        Kind::Effect => {
            if let Some(Json::String(colour)) = essential::own_value(instance, control) {
                let effect = o.text("effect").to_string();
                settings::keep_colour(l, &effect, &o.text("key").to_string(), Json::String(colour));
                return;
            }
            put_curves(l, o, control, instance, by);
        }
        Kind::Property => put_curves(l, o, control, instance, by),
        Kind::Media => {
            // Its own file in place of the template's (Media Replacement).
            if let Some(Json::String(file)) = essential::own_value(instance, control) {
                if !file.is_empty() {
                    l.picture = wavy_core::project::Picture::None;
                    l.path = file;
                }
            }
        }
        Kind::Color => {
            if let Some(Json::String(name)) = essential::own_value(instance, control) {
                let colour = wavy_core::project::Color::from_name(&name.utf16());
                if colour.valid {
                    l.color = colour;
                    crate::rich::whole_changed(l, &[crate::rich::Setting::Color]);
                }
            }
        }
        Kind::Heading | Kind::Comment => {}
    }
}

fn put_curves(l: &mut Layer, o: &Object, control: &Wtf8, instance: &Layer, by: f64) {
    for named in targets(o) {
        let Some(c) = instance.find_extra(&essential::curve_id(control, &named)) else { continue };
        if let Some(own) = instance.at(c) {
            put_curve(l, &named, shifted(own, by));
        }
    }
}

// ---- Made apart --------------------------------------------------------------------

/// Release Instance: the instance made a group of its own -- the template's
/// layers copied into it with ids of their own and its own values put in, the
/// template's controls with them -- just below it. The ids of the layers
/// made, top first; none where it is no instance of a template there.
pub fn release(s: &mut Scene, i: usize) -> Option<Vec<Wtf8>> {
    let t = essential::template_index(s, i)?;
    if is_inside(&s.layers, i, &s.layers[t].id) {
        return None;
    }
    let instance = s.layers[i].clone();
    let template = s.layers[t].clone();
    // Its copies as they are drawn; those of the instances among them stay
    // theirs.
    let made = make(s);
    let mut parts: Vec<Layer> = made.added.iter().filter(|l| belongs_to(&made.added, l, &instance.id)).map(|l| (**l).clone()).collect();
    let map = wavy_core::edit::renew_layer_ids(&mut parts);
    // What the copies were called inside the instance, by what the template's
    // own were.
    let by_template: HashMap<Wtf8, Wtf8> = essential::contents_of(&s.layers, t)
        .into_iter()
        .filter_map(|c| {
            let copy = copy_id(&instance.id, &s.layers[c].id);
            map.get(&copy).map(|n| (s.layers[c].id.clone(), n.clone()))
        })
        .collect();
    let l = Arc::make_mut(&mut s.layers[i]);
    l.extra.remove(essential::INSTANCE_OF);
    l.extra.remove(essential::OWN);
    l.extra.remove(essential::VALUES);
    let gone: Vec<Wtf8> = l.extra_curve_ids.iter().filter(|id| id.to_str().starts_with(essential::CURVES)).cloned().collect();
    for id in gone {
        l.remove_extra(&id);
    }
    if l.group_fitted && template.group_fitted {
        l.group_box = template.group_box;
    }
    // The controls go with it, naming its own layers.
    let controls: Vec<Object> = essential::controls(&template)
        .into_iter()
        .map(|mut o| {
            if let Some(n) = by_template.get(&o.text("layer")) {
                o.insert("layer", Json::String(n.clone()));
            }
            o
        })
        .collect();
    essential::set_controls(l, controls);
    if let Some(name) = template.extra.get(essential::TEMPLATE).and_then(Json::as_object).map(|o| o.text("name")).filter(|n| !n.is_empty()) {
        essential::set_template_name(l, &name.to_str());
    }
    let ids: Vec<Wtf8> = parts.iter().map(|p| p.id.clone()).collect();
    for (k, part) in parts.into_iter().enumerate() {
        s.layers.insert(i + 1 + k, Arc::new(part));
    }
    Some(ids)
}

/// Whether a made layer is the instance `id`'s own copy: inside it, by made
/// groups that are no instances (an instance's copies are its own).
fn belongs_to(made: &[Arc<Layer>], l: &Layer, id: &Wtf8) -> bool {
    let mut at = l.group_id.clone();
    for _ in 0..64 {
        if at == *id {
            return true;
        }
        match made.iter().find(|m| m.id == at) {
            Some(m) if !essential::is_instance(m) => at = m.group_id.clone(),
            _ => return false,
        }
    }
    false
}

/// Before a template goes: its first instance that stays is made a group of
/// its own (Release Instance), and the others it had show that one now, so
/// none of them is left with nothing. `going` are the ids going; whether any
/// was kept so.
pub fn keep_instances_of(s: &mut Scene, going: &[Wtf8]) -> bool {
    let mut kept = false;
    for id in going {
        let Some(t) = s.layers.iter().position(|l| l.id == *id && l.kind == "group" && !essential::is_instance(l)) else { continue };
        let template_id = s.layers[t].id.clone();
        let staying: Vec<usize> = essential::instances_of(s, &template_id).into_iter().filter(|&i| !going.contains(&s.layers[i].id) && !going_with(s, i, going)).collect();
        let Some(&first) = staying.first() else { continue };
        let heir = s.layers[first].id.clone();
        if release(s, first).is_none() {
            continue;
        }
        for i in essential::instances_of(s, &template_id) {
            Arc::make_mut(&mut s.layers[i]).extra.insert(essential::INSTANCE_OF, Json::String(heir.clone()));
        }
        kept = true;
    }
    kept
}

/// Whether layer `i` goes with one of the groups going.
fn going_with(s: &Scene, i: usize, going: &[Wtf8]) -> bool {
    going.iter().any(|g| is_inside(&s.layers, i, g))
}

#[cfg(test)]
mod tests {
    use super::*;
    use wavy_core::project::slot;

    fn group(id: &str) -> Layer {
        let mut g = Layer::new();
        g.kind = "group".into();
        g.id = id.into();
        g.name = id.into();
        g.start = 0.0;
        g.duration = 90.0;
        g
    }

    fn text(id: &str, inside: &str, words: &str) -> Layer {
        let mut t = Layer::new();
        t.id = id.into();
        t.group_id = inside.into();
        t.text = words.into();
        t.start = 0.0;
        t.duration = 90.0;
        t
    }

    fn entry(pairs: &[(&str, Json)]) -> Object {
        let mut o = Object::new();
        for (k, v) in pairs {
            o.insert(k, v.clone());
        }
        o
    }

    fn s(v: &str) -> Json {
        Json::String(v.into())
    }

    /// A template "t" with a title "a" whose words and opacity are
    /// controls, and an instance "i" of it starting at frame 300.
    fn scene() -> Scene {
        let mut sc = Scene::default();
        let mut t = group("t");
        essential::set_controls(
            &mut t,
            vec![
                entry(&[("id", s("words")), ("layer", s("a")), ("kind", s("text"))]),
                entry(&[("id", s("fade")), ("layer", s("a")), ("kind", s("property")), ("properties", Json::Array(vec![s("p:5")]))]),
            ],
        );
        let mut a = text("a", "t", "Master");
        a.p[slot::OPACITY].keys.edit(|k| {
            wavy_core::keys::set(k, 0.0, 0.0);
            wavy_core::keys::set(k, 10.0, 1.0);
        });
        let mut i = group("i");
        i.start = 300.0;
        i.extra.insert(essential::INSTANCE_OF, s("t"));
        for l in [i, t, a] {
            sc.layers.push(Arc::new(l));
        }
        sc
    }

    #[test]
    fn an_instance_is_given_its_templates_layers_at_its_own_time() {
        let sc = scene();
        let drawn = expand(&sc);
        assert_eq!(drawn.layers.len(), 4, "one copy added at the end");
        let copy = &drawn.layers[3];
        assert_eq!(copy.id, copy_id(&"i".into(), &"a".into()));
        assert_eq!(copy.group_id.to_string(), "i");
        assert_eq!(copy.start, 300.0, "moved to where the instance starts");
        assert_eq!(copy.text.to_string(), "Master", "following the template");
        // The places of the Main's own layers are kept.
        for k in 0..3 {
            assert!(Arc::ptr_eq(&drawn.layers[k], &sc.layers[k]));
        }
        // The same Main again: the same copies.
        let again = expand(&sc);
        assert!(Arc::ptr_eq(&again.layers[3], &drawn.layers[3]));
    }

    #[test]
    fn an_instances_own_values_go_into_its_copies_and_no_others() {
        let mut sc = scene();
        {
            let i = Arc::make_mut(&mut sc.layers[0]);
            essential::set_own(i, &"words".into(), true);
            essential::set_own_value(i, &"words".into(), Some(s("Instance")));
            // Its own fade, keyed in its own time: half at its frame 10.
            essential::set_own(i, &"fade".into(), true);
            let at = i.add_extra(&essential::curve_id(&"fade".into(), "p:5"), 1.0);
            i.at_mut(at).unwrap().keys.edit(|k| {
                wavy_core::keys::set(k, 0.0, 0.0);
                wavy_core::keys::set(k, 10.0, 0.5);
            });
        }
        let drawn = expand(&sc);
        let copy = &drawn.layers[3];
        assert_eq!(copy.text.to_string(), "Instance");
        let frames = wavy_core::project::frame::Frames::new(&drawn);
        assert!((frames.value(3, slot::OPACITY as i32, 10.0) - 0.5).abs() < 1e-9);
        // Its own words only: the template keeps its.
        assert_eq!(drawn.layers[2].text.to_string(), "Master");
        // Not own: the template's again.
        Arc::make_mut(&mut sc.layers[0]).extra.remove(essential::OWN);
        assert_eq!(expand(&sc).layers[3].text.to_string(), "Master");
    }

    #[test]
    fn instances_inside_templates_are_followed_and_loops_stop() {
        let mut sc = scene();
        // A second template "u" holding an instance "j" of "t".
        let u = group("u");
        let mut j = group("j");
        j.group_id = "u".into();
        j.extra.insert(essential::INSTANCE_OF, s("t"));
        let mut k = group("k");
        k.extra.insert(essential::INSTANCE_OF, s("u"));
        for l in [u, j, k] {
            sc.layers.push(Arc::new(l));
        }
        let drawn = expand(&sc);
        let ids: Vec<String> = drawn.layers.iter().map(|l| l.id.to_string()).collect();
        // i's copy of a, j's copy of a, k's copy of j, and that copy's copy of a.
        assert!(ids.contains(&"i~a".to_string()));
        assert!(ids.contains(&"j~a".to_string()));
        assert!(ids.contains(&"k~j".to_string()));
        assert!(ids.contains(&"k~j~a".to_string()), "{ids:?}");
        // A template holding an instance of itself: drawn once, not forever.
        let mut looped = Scene::default();
        let t = group("t");
        let mut inner = group("inner");
        inner.group_id = "t".into();
        inner.extra.insert(essential::INSTANCE_OF, s("t"));
        looped.layers = vec![Arc::new(t), Arc::new(inner)];
        assert!(expand(&looped).layers.len() < 10);
    }

    /// Drawn: a fitted template's red square where it stands, and an
    /// instance of it 100 px to the right in a blue of its own.
    #[test]
    fn an_instance_is_drawn_where_it_stands_in_its_own_colour() {
        use wavy_core::project::Color as Paint;
        let mut t = group("t");
        t.duration = 10.0;
        t.group_fitted = true;
        t.group_box = [30.0, 40.0, 20.0, 20.0];
        for (k, v) in [(slot::POSITION_X, 40.0), (slot::POSITION_Y, 50.0), (slot::ANCHOR_X, 40.0), (slot::ANCHOR_Y, 50.0)] {
            t.p[k].base = v;
        }
        essential::set_controls(&mut t, vec![entry(&[("id", s("paint")), ("layer", s("square")), ("kind", s("color"))])]);
        let mut square = Layer::new();
        square.kind = "rect".into();
        square.id = "square".into();
        square.group_id = "t".into();
        square.duration = 10.0;
        square.color = Paint::rgba8(255, 0, 0, 255);
        square.p[slot::SHAPE_WIDTH].base = 20.0;
        square.p[slot::SHAPE_HEIGHT].base = 20.0;
        square.p[slot::POSITION_X].base = 40.0;
        square.p[slot::POSITION_Y].base = 50.0;
        let mut i = t.clone();
        i.id = "i".into();
        i.extra.remove(essential::TEMPLATE);
        i.extra.insert(essential::INSTANCE_OF, s("t"));
        i.p[slot::POSITION_X].base = 140.0;
        essential::set_own(&mut i, &"paint".into(), true);
        essential::set_own_value(&mut i, &"paint".into(), Some(s("#0000ff")));
        let sc = Scene { width: 200, height: 100, fps: 30, frames: 10, layers: vec![Arc::new(i), Arc::new(t), Arc::new(square)], ..Scene::default() };
        let mut r = crate::Renderer::new();
        let picture = r.render(&sc, 0.0, 200, 100);
        let at = |x: u32, y: u32| picture.pixel(x, y).map_or([0; 4], |p| [p.red(), p.green(), p.blue(), p.alpha()]);
        assert_eq!(at(40, 50), [255, 0, 0, 255], "the template's own");
        assert_eq!(at(140, 50), [0, 0, 255, 255], "the instance's, moved and blue");
        assert_eq!(at(90, 50), [0; 4]);
        // Picked by its pixels where it stands.
        assert!(r.shows_at(&sc, 0, 0.0, (140.0, 50.0), 0.0, 0));
        assert!(!r.shows_at(&sc, 0, 0.0, (40.0, 50.0), 0.0, 0));
    }

    /// Media Replacement: the template shows its red picture, an instance of
    /// it its own blue one in its place.
    #[test]
    fn an_instance_shows_a_picture_of_its_own() {
        let folder = std::env::temp_dir().join(format!("wavy_media_replacement_{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let picture = |name: &str, rgb: [u8; 3]| {
            let path = folder.join(name);
            image::RgbaImage::from_pixel(20, 20, image::Rgba([rgb[0], rgb[1], rgb[2], 255])).save(&path).unwrap();
            path.to_string_lossy().into_owned()
        };
        let (red, blue) = (picture("red.png", [255, 0, 0]), picture("blue.png", [0, 0, 255]));
        let mut t = group("t");
        t.duration = 10.0;
        essential::set_controls(&mut t, vec![entry(&[("id", s("photo")), ("layer", s("p")), ("kind", s("media"))])]);
        let mut p = Layer::new();
        p.kind = "image".into();
        p.id = "p".into();
        p.group_id = "t".into();
        p.duration = 10.0;
        p.path = red.as_str().into();
        p.p[slot::POSITION_X].base = 40.0;
        p.p[slot::POSITION_Y].base = 50.0;
        let mut i = group("i");
        i.duration = 10.0;
        i.extra.insert(essential::INSTANCE_OF, s("t"));
        essential::set_own(&mut i, &"photo".into(), true);
        essential::set_own_value(&mut i, &"photo".into(), Some(s(&blue)));
        // The instance alone shows: the template hidden.
        t.visible = false;
        let sc = Scene { width: 100, height: 100, fps: 30, frames: 10, layers: vec![Arc::new(i), Arc::new(t), Arc::new(p)], ..Scene::default() };
        let drawn = expand(&sc);
        assert_eq!(drawn.layers[3].path.to_string(), blue);
        let frame = crate::Renderer::new().render(&sc, 0.0, 100, 100);
        let px = frame.pixel(40, 50).map(|p| [p.red(), p.green(), p.blue()]).unwrap();
        assert_eq!(px, [0, 0, 255], "the instance's own picture");
        let _ = std::fs::remove_dir_all(&folder);
    }

    #[test]
    fn a_released_instance_holds_its_own_layers_and_controls() {
        let mut sc = scene();
        {
            let i = Arc::make_mut(&mut sc.layers[0]);
            essential::set_own(i, &"words".into(), true);
            essential::set_own_value(i, &"words".into(), s("Mine").into());
        }
        let made = release(&mut sc, 0).expect("released");
        assert_eq!(made.len(), 1);
        assert!(!essential::is_instance(&sc.layers[0]));
        let child = &sc.layers[1];
        assert_eq!(child.group_id.to_string(), "i");
        assert_eq!(child.text.to_string(), "Mine");
        assert_eq!(child.start, 300.0);
        let controls = essential::controls(&sc.layers[0]);
        assert_eq!(controls.len(), 2);
        assert_eq!(controls[0].text("layer"), child.id, "the controls name its own layers");
        assert!(!has_instances(&sc));
    }

    #[test]
    fn a_template_deleted_leaves_its_instances_a_template() {
        let mut sc = scene();
        let mut second = group("i2");
        second.extra.insert(essential::INSTANCE_OF, s("t"));
        sc.layers.insert(0, Arc::new(second));
        // i2, i, t, a: t and a go.
        assert!(keep_instances_of(&mut sc, &["t".into()]));
        // i2 was released (the first that stays), i shows it now.
        let heir = sc.layers.iter().find(|l| l.id == "i2").unwrap();
        assert!(!essential::is_instance(heir));
        let i = sc.layers.iter().find(|l| l.id == "i").unwrap();
        assert_eq!(essential::instance_of(i).to_string(), "i2");
        assert!(essential::controls(heir).len() == 2);
    }
}
