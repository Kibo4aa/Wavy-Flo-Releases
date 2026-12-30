//! Which layers hang on which: all that is drawn otherwise when some of the
//! layers change, and so all that a step of a drag has to draw again.
//!
//! Told from what is written, once for each layer for as long as it is the
//! same: the ids its file holds -- a parent, a matte, what an effect or a
//! camera is given --, the names its expressions ask for, what it is (a 3D
//! layer is seen by the cameras and lit by the lights, a group shows its
//! members). Where the words do not tell which layer is meant, any may be.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError, Weak};

use rayon::prelude::*;
use wavy_core::expr::{self, Asks};
use wavy_core::project::{layer_json, Json, Layer, Scene};

use crate::packs::{self, Packs};
use crate::{host, instances, lights};

/// What a layer's file says of others.
struct Says {
    /// Every text and every word in it, each as a number, in order.
    words: Vec<u64>,
    asks: Asks,
}

/// What each layer says, by where it lies (names.rs), the ones let go swept out
/// as they add up.
static SAID: Mutex<Option<HashMap<usize, (Weak<Layer>, Arc<Says>)>>> = Mutex::new(None);
const MANY: usize = 4096;

/// A word as a number.
fn named(word: &[u8]) -> u64 {
    word.iter().fold(0xcbf2_9ce4_8422_2325, |h, b| (h ^ u64::from(*b)).wrapping_mul(0x0000_0100_0000_01b3))
}

/// What an id is made of when it can be told from what stands round it.
fn in_a_word(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'-' | b'{' | b'}')
}

impl Says {
    fn read(l: &Layer) -> Says {
        let mut says = Says { words: Vec::new(), asks: Asks::default() };
        if let Some(o) = layer_json(l).as_object() {
            // (In a group, it is drawn in it: it does not read it.)
            o.members().iter().filter(|m| m.key != "groupId").for_each(|m| says.member(&m.key.to_str(), &m.value));
        }
        says.words.sort_unstable();
        says.words.dedup();
        says
    }

    fn word(&mut self, text: &[u8]) {
        self.words.push(named(text));
        if !text.iter().all(|&b| in_a_word(b)) {
            self.words.extend(text.split(|&b| !in_a_word(b)).filter(|w| !w.is_empty()).map(named));
        }
    }

    fn member(&mut self, key: &str, value: &Json) {
        self.word(key.as_bytes());
        match value {
            Json::String(text) => {
                self.word(text.as_bytes());
                if key.to_ascii_lowercase().contains("expression") {
                    let Asks { named, camera, any } = expr::asks(&text.utf16());
                    self.asks.named.extend(named);
                    self.asks.camera |= camera;
                    self.asks.any |= any;
                }
            }
            Json::Array(all) => all.iter().for_each(|v| self.member("", v)),
            Json::Object(o) => o.members().iter().for_each(|m| self.member(&m.key.to_str(), &m.value)),
            _ => {}
        }
    }

    fn of(l: &Arc<Layer>) -> Arc<Says> {
        let at = Arc::as_ptr(l) as usize;
        let held = || SAID.lock().unwrap_or_else(PoisonError::into_inner);
        // (The Weak holds the address: what lies there is what was read.)
        if let Some((_, says)) = held().get_or_insert_with(HashMap::new).get(&at) {
            return says.clone();
        }
        let says = Arc::new(Says::read(l));
        let mut held = held();
        let all = held.get_or_insert_with(HashMap::new);
        if all.len() >= MANY {
            all.retain(|_, (layer, _)| layer.strong_count() > 0);
        }
        all.insert(at, (Arc::downgrade(l), says.clone()));
        says
    }
}

/// Whether the layer throws a shadow where a light has it do so.
pub(crate) fn throws(l: &Layer) -> bool {
    l.casts_shadows && l.three_d && !matches!(l.kind.as_bytes(), b"camera" | b"light" | b"empty" | b"audio" | b"effect" | b"group")
}

/// Whether a change of the layer from `was` to `now` may change the shadow it
/// throws: any but one of its effects alone, which a shadow does not show unless it
/// is what they make of it.
pub(crate) fn reshapes(now: &Layer, was: &Layer) -> bool {
    if !throws(now) && !throws(was) {
        return false;
    }
    if now.casts_its_effects() || was.casts_its_effects() {
        return layer_json(now) != layer_json(was);
    }
    let mut like = now.clone();
    like.surface_effects = was.surface_effects.clone();
    like.applied_effects = was.applied_effects.clone();
    like.hidden_effects = was.hidden_effects.clone();
    like.effect_order = was.effect_order.clone();
    (like.blur, like.glow, like.shadow) = (was.blur, was.glow, was.shadow);
    // A curve of one of its effects' settings.
    let effects = |l: &Layer| l.applied_effects.members().iter().map(|m| m.key.to_str().into_owned()).collect::<Vec<_>>();
    let known = [effects(now), effects(was)].concat();
    let of_effect = |id: &str| id.split_once('/').is_some_and(|(effect, _)| known.iter().any(|k| k == effect));
    if now.extra_curve_ids == was.extra_curve_ids {
        for (k, id) in now.extra_curve_ids.iter().enumerate() {
            if of_effect(&id.to_str()) {
                like.extra_curves[k] = was.extra_curves[k].clone();
            }
        }
    }
    layer_json(&like) != layer_json(was)
}

/// Every layer drawn otherwise, or read otherwise by another, once the layers
/// `changed` are: they themselves, and all that hang on one of them however far.
/// `reshaped`: those of them whose shadows change with them.
pub(crate) fn touched(s: &Scene, changed: &[usize], reshaped: &[usize], packs: &Packs) -> Vec<bool> {
    let n = s.layers.len();
    let mut touched = vec![false; n];
    if changed.is_empty() {
        return touched;
    }
    // An id with other signs in it is found as a whole text only: not in the
    // name a template's copies go by.
    let plain = s.layers.iter().all(|l| !l.id.is_empty() && l.id.as_bytes().iter().all(|&b| in_a_word(b) || b == b'~'));
    if !plain && instances::has_instances(s) {
        return vec![true; n];
    }
    let says: Vec<Arc<Says>> = s.layers.par_iter().with_min_len(16).map(Says::of).collect();
    let mut ids: HashMap<u64, Vec<u32>> = HashMap::with_capacity(n);
    let mut names: HashMap<Vec<u16>, Vec<u32>> = HashMap::new();
    for (k, l) in s.layers.iter().enumerate() {
        ids.entry(named(l.id.as_bytes())).or_default().push(k as u32);
        names.entry(l.name.utf16()).or_default().push(k as u32);
    }
    let all = |is: &dyn Fn(&Layer) -> bool| -> Vec<u32> { (0..n as u32).filter(|&k| is(&s.layers[k as usize])).collect() };
    let (cameras, lamps) = (all(&|l| l.kind == "camera"), all(&|l| l.kind == "light"));
    let heard = all(&|l| matches!(l.kind.as_bytes(), b"audio" | b"video"));
    let shadows = lamps.iter().any(|&k| s.layers[k as usize].light_shadows);
    let hosts = host::host_effects();
    // By layer, those that read it; and all that take light as readers of the
    // shadows there are.
    let mut readers: Vec<Vec<u32>> = vec![Vec::new(); n];
    let mut lit: Vec<u32> = Vec::new();
    let mut todo: Vec<usize> = Vec::new();
    for (j, l) in s.layers.iter().enumerate() {
        let mut reads = |of: &[u32]| of.iter().filter(|&&k| k as usize != j).for_each(|&k| readers[k as usize].push(j as u32));
        let Says { words, asks } = &*says[j];
        words.iter().filter_map(|w| ids.get(w)).for_each(|of| reads(of));
        asks.named.iter().filter_map(|name| names.get(name)).for_each(|of| reads(of));
        if asks.camera || l.three_d {
            reads(&cameras);
        }
        if lights::can_take_light(l) {
            reads(&lamps);
            lit.push(j as u32);
        }
        if !l.group_id.is_empty() {
            if let Some(groups) = ids.get(&named(l.group_id.as_bytes())) {
                readers[j].extend(groups);
            }
        }
        let mut any = asks.any || hosts.as_deref().is_some_and(|h| host::hosted(h, l).next().is_some());
        for e in packs.applied(l) {
            any |= packs::picks_by_number(l, e);
            if e.api.flags & wavy_sdk::WFX_HEARS_SOUND != 0 {
                heard.iter().filter(|&&k| k as usize != j).for_each(|&k| readers[k as usize].push(j as u32));
            }
        }
        if any {
            todo.push(j);
        }
    }
    todo.extend(changed);
    let mut lit = Some(lit).filter(|_| shadows);
    while let Some(k) = todo.pop() {
        if std::mem::replace(&mut touched[k], true) {
            continue;
        }
        todo.extend(readers[k].iter().map(|&j| j as usize));
        if throws(&s.layers[k]) && (!changed.contains(&k) || reshaped.contains(&k)) {
            todo.extend(lit.take().into_iter().flatten().map(|j| j as usize));
        }
    }
    touched
}

#[cfg(test)]
mod tests {
    use super::*;
    use wavy_core::project::{slot, Expression, Wtf8};

    fn layer(name: &str) -> Layer {
        let mut l = Layer::new();
        l.name = name.into();
        l.kind = "shape".into();
        l
    }

    fn says(l: &mut Layer, text: &str) {
        l.p[slot::POSITION_X].expression = Expression::read(&text.encode_utf16().collect::<Vec<u16>>());
    }

    fn of(layers: Vec<Layer>, changed: &[usize]) -> Vec<usize> {
        let s = Scene { layers: layers.into_iter().map(Arc::new).collect(), ..Scene::default() };
        let packs = Packs::default();
        touched(&s, changed, changed, &packs).into_iter().enumerate().filter(|(_, t)| *t).map(|(i, _)| i).collect()
    }

    #[test]
    fn a_layer_hangs_on_what_it_names() {
        // 0 alone; 1 hangs from 2; 3 asks for 1 by its name; 4 for any.
        let (mut hung, held) = (layer("hung"), layer("held"));
        hung.parent_id = held.id.clone();
        let mut asks = layer("asks");
        says(&mut asks, "thisComp.layer(\"hung\").transform.position[0]");
        let mut any = layer("any");
        says(&mut any, "thisComp.layer(index - 1).transform.position[0]");
        let mut itself = layer("itself");
        says(&mut itself, "value + wiggle(2, thisLayer.index)");
        let all = vec![layer("alone"), hung, held, asks, any, itself];
        assert_eq!(of(all.clone(), &[2]), [1, 2, 3, 4]);
        assert_eq!(of(all.clone(), &[1]), [1, 3, 4]);
        assert_eq!(of(all.clone(), &[0]), [0, 4]);
        assert_eq!(of(all, &[]), [0; 0]);
    }

    #[test]
    fn a_group_shows_its_members_and_they_do_not_read_it() {
        let mut group = layer("group");
        group.kind = "group".into();
        let mut inside = layer("inside");
        inside.group_id = group.id.clone();
        let mut deep = layer("deep group");
        deep.kind = "group".into();
        deep.group_id = group.id.clone();
        let mut within = layer("within");
        within.group_id = deep.id.clone();
        let all = vec![group, inside, deep, within, layer("beside")];
        assert_eq!(of(all.clone(), &[3]), [0, 2, 3]);
        assert_eq!(of(all.clone(), &[1]), [0, 1]);
        assert_eq!(of(all, &[0]), [0]);
    }

    #[test]
    fn what_stands_in_depth_hangs_on_cameras_and_lights() {
        let deep = |name: &str| Layer { three_d: true, accepts_lights: true, casts_shadows: false, ..layer(name) };
        let mut camera = layer("camera");
        camera.kind = "camera".into();
        let mut light = layer("light");
        (light.kind, light.light_shadows) = ("light".into(), true);
        let mut caster = deep("caster");
        caster.casts_shadows = true;
        let mut unlit = deep("unlit");
        unlit.accepts_lights = false;
        let all = vec![camera, light, caster, deep("lit"), unlit, layer("flat")];
        assert_eq!(of(all.clone(), &[0]), [0, 2, 3, 4]);
        assert_eq!(of(all.clone(), &[1]), [1, 2, 3]);
        assert_eq!(of(all.clone(), &[2]), [2, 3]);
        assert_eq!(of(all.clone(), &[3]), [3]);
        // One of its effects dragged, its shadow stays as it is.
        let s = Scene { layers: all.into_iter().map(Arc::new).collect(), ..Scene::default() };
        assert_eq!(touched(&s, &[2], &[], &Packs::default()).iter().filter(|t| **t).count(), 1);
    }

    #[test]
    fn a_shadow_changes_with_the_layer_not_with_its_effects() {
        let mut was = layer("caster");
        (was.three_d, was.casts_shadows) = (true, true);
        let mut blurred = was.clone();
        blurred.blur = 4.0;
        blurred.surface_effects.insert("Drop Shadow", Json::Object(Default::default()));
        assert!(!reshapes(&blurred, &was));
        let mut moved = was.clone();
        moved.p[slot::POSITION_X].base += 3.0;
        assert!(reshapes(&moved, &was));
        moved.casts_shadows = false;
        assert!(reshapes(&moved, &was));
        was.casts_shadows = false;
        assert!(!reshapes(&moved, &was));
    }

    #[test]
    fn an_id_is_found_in_what_a_copy_goes_by() {
        let (template, mut copy) = (layer("template"), layer("copy"));
        copy.id = Wtf8::from(format!("{}~{}", layer("instance").id, template.id));
        assert_eq!(of(vec![template, copy, layer("beside")], &[0]), [0, 1]);
    }
}
