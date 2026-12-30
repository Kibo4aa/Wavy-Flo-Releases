//! A layer's recipe: what its effects come to, read out of the layer once.
//!
//! A layer keeps its effects as its file does: by their names, their settings as
//! they were written. Every moment of every frame asks the same of them again --
//! in which order they run, which of them do anything at all, what each of their
//! settings is worth now -- and nearly all of that is the same whatever the
//! moment. Here it is read once, whichever effect it is and whoever made it, and
//! a moment works out nothing but what moves.
//!
//! A layer is known again by where it lies. One behind an `Arc` is never changed
//! where it is while a `Weak` to it is held -- whoever changes it has another
//! then, elsewhere --, and its place is nobody else's for as long: what is found
//! under an address is of the layer that is there. Each thread keeps its own,
//! for none to wait for another.

use std::any::{Any, TypeId};
use std::cell::RefCell;
use std::collections::HashMap;
use std::hash::{BuildHasherDefault, Hasher};
use std::rc::Rc;
use std::sync::{Arc, Weak};

use wavy_core::project::frame::Frames;
use wavy_core::project::{settings, Layer};

use crate::packs::{Dose, PackEffect};
use crate::surface;

/// Recipes a thread keeps: of the layers of a large Main and of its groups.
const MANY: usize = 4096;

pub(crate) struct Recipe {
    /// Its effects in the order they run (`effects::effect_order`).
    pub order: Arc<[String]>,
    /// Which of them do nothing, whatever the moment and whoever they are.
    asleep: Vec<bool>,
    doses: RefCell<Vec<Rc<Dose>>>,
    more: RefCell<Vec<((TypeId, u64), Rc<dyn Any>)>>,
}

/// A place in memory, told apart by its upper bits.
#[derive(Default)]
struct Place(u64);

impl Hasher for Place {
    fn finish(&self) -> u64 {
        self.0
    }

    fn write(&mut self, bytes: &[u8]) {
        bytes.iter().for_each(|b| self.write_usize(usize::from(*b)));
    }

    fn write_usize(&mut self, n: usize) {
        self.0 = (self.0 ^ (n as u64 >> 4)).wrapping_mul(0x9E37_79B9_7F4A_7C15).rotate_left(23);
    }
}

type Known = HashMap<usize, (Weak<Layer>, Rc<Recipe>), BuildHasherDefault<Place>>;

thread_local! {
    static KNOWN: RefCell<Known> = RefCell::default();
}

/// The recipe of layer `l`, where it has been read by this thread.
pub(crate) fn known(l: &Layer) -> Option<Rc<Recipe>> {
    KNOWN.with(|known| known.borrow().get(&(std::ptr::from_ref(l) as usize)).map(|(_, recipe)| recipe.clone()))
}

/// The recipe of layer `li` of the frames' scene; none where `l` is not that
/// one, but one made of it for a while.
pub(crate) fn of(l: &Layer, frames: &Frames, li: usize) -> Option<Rc<Recipe>> {
    let held = frames.scene.layers.get(li).filter(|held| std::ptr::eq(&raw const ***held, l))?;
    if let Some(recipe) = known(l) {
        return Some(recipe);
    }
    let recipe = Rc::new(Recipe::read(l));
    KNOWN.with(|known| {
        let mut known = known.borrow_mut();
        if known.len() >= MANY {
            known.retain(|_, (layer, _)| layer.strong_count() > 0);
            if known.len() >= MANY {
                known.clear();
            }
        }
        known.insert(std::ptr::from_ref(l) as usize, (Arc::downgrade(held), recipe.clone()));
    });
    Some(recipe)
}

/// A layer's effects in the order they run.
pub(crate) fn order(l: &Layer, frames: &Frames, li: usize) -> Arc<[String]> {
    of(l, frames, li).map_or_else(|| crate::effects::effect_order(l).into(), |recipe| recipe.order.clone())
}

/// How many of a layer's effects do something at one moment or another.
pub(crate) fn awake(l: &Layer, frames: &Frames, li: usize) -> usize {
    of(l, frames, li).map_or_else(|| crate::effects::effect_order(l).iter().filter(|name| !asleep(l, name)).count(), |recipe| recipe.asleep.iter().filter(|asleep| !**asleep).count())
}

impl Recipe {
    fn read(l: &Layer) -> Recipe {
        let order = crate::effects::effect_order(l);
        let asleep = order.iter().map(|name| asleep(l, name)).collect();
        Recipe { order: order.into(), asleep, doses: RefCell::default(), more: RefCell::default() }
    }

    /// Whether the effect `name` does nothing on this layer at any moment.
    pub fn asleep(&self, name: &str) -> bool {
        self.order.iter().position(|o| o == name).is_some_and(|k| self.asleep[k])
    }

    /// What effect `e` is told on this layer, which is `l`.
    pub fn dose(&self, l: &Layer, e: &PackEffect) -> Rc<Dose> {
        if let Some(known) = self.doses.borrow().iter().find(|dose| dose.is_of(e)) {
            return known.clone();
        }
        let dose = Rc::new(Dose::read(l, e, true));
        self.doses.borrow_mut().push(dose.clone());
        dose
    }

    /// Anything else that hangs on this layer alone, made once: `key` tells
    /// apart what is of the same type.
    pub fn once<T: 'static>(&self, key: u64, make: impl FnOnce() -> T) -> Rc<T> {
        let key = (TypeId::of::<T>(), key);
        let known = self.more.borrow().iter().find(|(k, _)| *k == key).map(|(_, known)| known.clone());
        if let Some(known) = known.and_then(|known| known.downcast::<T>().ok()) {
            return known;
        }
        let made = Rc::new(make());
        self.more.borrow_mut().push((key, made.clone()));
        made
    }
}

/// Whether the effect `name` does nothing on the layer, whatever the packs hold
/// and the moment is (`effects::step_of`).
fn asleep(l: &Layer, name: &str) -> bool {
    if settings::opacity(l, name) <= 0.0 {
        return true;
    }
    if surface::on(l, name) {
        return match name {
            "Fill" => surface::vector_fill(l),
            "Gradient" => surface::vector_gradient(l),
            _ => false,
        };
    }
    settings::strength(l, name).is_none_or(|v| v == 0.0) || l.hidden_effects.bool_or(name, false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use wavy_core::project::{Json, Scene};

    fn scene() -> Scene {
        let mut l = Layer { id: "a".into(), kind: "shape".into(), duration: 100.0, ..Layer::new() };
        l.applied_effects.insert("Tile", Json::Bool(true));
        let mut s = Scene { width: 640, height: 360, fps: 30, frames: 100, ..Scene::default() };
        s.layers = vec![Arc::new(l)];
        s
    }

    #[test]
    fn a_layers_recipe_is_read_once_and_again_when_it_is_changed() {
        let mut s = scene();
        let read = |s: &Scene| of(&s.layers[0], &Frames::new(s), 0).expect("a layer of the scene");
        let first = read(&s);
        assert!(Rc::ptr_eq(&first, &read(&s)) && Rc::ptr_eq(&first, &read(&s.clone())));
        assert!(!first.asleep("Tile") && first.asleep("Gaussian Blur") && first.asleep("Fill"));
        // Changed while nobody else holds it: where it lay is not taken for it.
        Arc::make_mut(&mut s.layers[0]).blur = 4.0;
        let second = read(&s);
        assert!(!Rc::ptr_eq(&first, &second) && !second.asleep("Gaussian Blur"));
        Arc::make_mut(&mut s.layers[0]).applied_effects.insert("Tile", Json::Bool(false));
        assert!(first.order.iter().any(|o| o == "Tile") && !read(&s).order.iter().any(|o| o == "Tile"));
        assert_eq!((*first.once(1, || 5usize), *first.once(1, || 6usize), *first.once(2, || 6usize)), (5, 5, 6));
    }

    /// One made of a layer for a while is nobody's recipe.
    #[test]
    fn a_layer_that_is_not_the_scenes_has_none() {
        let s = scene();
        let other = (*s.layers[0]).clone();
        assert!(of(&other, &Frames::new(&s), 0).is_none() && known(&other).is_none());
        assert_eq!(&*order(&other, &Frames::new(&s), 0), &*order(&s.layers[0], &Frames::new(&s), 0));
    }
}
