//! A number that stands for what a shared thing holds, without reading it: a
//! layer or a picture behind an `Arc` is never changed in place while anyone
//! else holds it, so the same `Arc` is the same content. The number is kept
//! beside a `Weak` of it -- which lets the content go, yet keeps its address
//! from being given to anything else -- so it can never come to stand for
//! another. Changed (`Arc::make_mut`), it is another `Arc`, and has another
//! number. What an effect was shown of the rest of the Main is told apart
//! this way (follow.rs) without a pixel or a setting of it being looked at.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError, Weak};

use wavy_core::project::{Layer, Wtf8};
use wavy_gpu::Still;

/// Names given by address, the ones let go swept out as they add up.
struct Names<T>(Mutex<Option<HashMap<usize, (Weak<T>, u64)>>>);

static NEXT: AtomicU64 = AtomicU64::new(1);
/// Names kept before those of things let go are swept out.
const MANY: usize = 4096;

impl<T> Names<T> {
    const fn new() -> Names<T> {
        Names(Mutex::new(None))
    }

    fn of(&self, thing: &Arc<T>) -> u64 {
        let at = Arc::as_ptr(thing) as usize;
        let mut held = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let names = held.get_or_insert_with(HashMap::new);
        // The Weak kept beside the name holds the address: what lies there is
        // what was named.
        if let Some((_, name)) = names.get(&at) {
            return *name;
        }
        if names.len() >= MANY {
            names.retain(|_, (thing, _)| thing.strong_count() > 0);
        }
        let name = NEXT.fetch_add(1, Ordering::Relaxed);
        names.insert(at, (Arc::downgrade(thing), name));
        name
    }
}

static LAYERS: Names<Layer> = Names::new();
static PICTURES: Names<Still> = Names::new();

/// How a layer is taken into another Main: a group's own, or one that shows
/// another layer alone.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Taken {
    /// Out of its group, whose Main it is.
    FromGroup,
    /// The same, not to be seen there: what a camera hangs from or looks at.
    Unseen,
    /// Shown, whether its eye is on or not, and not as an isolated one.
    Shown,
    /// Not shown.
    Hidden,
}

/// The layers taken so, by the one each was made of.
static TAKEN: Mutex<Option<HashMap<(usize, Taken), (Weak<Layer>, Arc<Layer>)>>> = Mutex::new(None);

/// `l` taken into another Main: made once, so that from frame to frame the same
/// layer is the same one there too, and all that is kept by its name is found
/// again.
pub(crate) fn taken(l: &Arc<Layer>, how: Taken) -> Arc<Layer> {
    let as_it_is = match how {
        Taken::FromGroup => l.group_id.is_empty(),
        Taken::Unseen => l.group_id.is_empty() && !l.visible,
        Taken::Shown => l.visible && !l.isolated,
        Taken::Hidden => !l.visible && !l.isolated,
    };
    if as_it_is {
        return l.clone();
    }
    let at = (Arc::as_ptr(l) as usize, how);
    let mut held = TAKEN.lock().unwrap_or_else(PoisonError::into_inner);
    let all = held.get_or_insert_with(HashMap::new);
    if let Some((_, made)) = all.get(&at) {
        return made.clone();
    }
    if all.len() >= MANY {
        all.retain(|_, (from, _)| from.strong_count() > 0);
    }
    let mut made = Layer::clone(l);
    match how {
        Taken::FromGroup => made.group_id = Wtf8::new(),
        Taken::Unseen => (made.group_id, made.visible) = (Wtf8::new(), false),
        Taken::Shown => (made.visible, made.isolated) = (true, false),
        Taken::Hidden => (made.visible, made.isolated) = (false, false),
    }
    let made = Arc::new(made);
    all.insert(at, (Arc::downgrade(l), made.clone()));
    made
}

pub(crate) fn of_layer(l: &Arc<Layer>) -> u64 {
    LAYERS.of(l)
}

pub(crate) fn of_picture(p: &Arc<Still>) -> u64 {
    PICTURES.of(p)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_same_content_keeps_its_name_and_a_change_gives_another() {
        let mut l = Arc::new(Layer::new());
        let first = of_layer(&l);
        let held = l.clone();
        assert_eq!(of_layer(&held), first);
        // Changed while another holds it, and while none does.
        Arc::make_mut(&mut l).blur = 3.0;
        let second = of_layer(&l);
        assert_ne!(second, first);
        assert_eq!(of_layer(&held), first);
        Arc::make_mut(&mut l).blur = 4.0;
        assert_ne!(of_layer(&l), second, "changed where none else held it");
    }

    #[test]
    fn a_layer_taken_into_another_main_is_the_same_one_there_each_time() {
        let mut l = Arc::new(Layer { group_id: "g".into(), isolated: true, ..Layer::new() });
        let there = taken(&l, Taken::FromGroup);
        assert!(there.group_id.is_empty() && there.isolated && Arc::ptr_eq(&there, &taken(&l, Taken::FromGroup)));
        // One that is so already is itself.
        assert!(Arc::ptr_eq(&taken(&there, Taken::FromGroup), &there));
        let (hidden, shown) = (taken(&l, Taken::Hidden), taken(&l, Taken::Shown));
        assert!(!hidden.visible && !hidden.isolated && shown.visible && !shown.isolated && hidden.group_id == "g");
        Arc::make_mut(&mut l).blur = 3.0;
        let changed = taken(&l, Taken::FromGroup);
        assert!(changed.blur == 3.0 && there.blur == 0.0 && !Arc::ptr_eq(&changed, &there));
    }

    #[test]
    fn a_name_is_never_given_to_another_thing() {
        let mut seen = std::collections::HashSet::new();
        for _ in 0..3 * MANY {
            // Let go at once: its address would be used again for the next.
            assert!(seen.insert(of_picture(&Arc::new(Still::from(tiny_skia::Pixmap::new(1, 1).unwrap())))));
        }
    }
}
