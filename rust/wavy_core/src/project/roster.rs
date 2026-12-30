//! What is asked of a Main's layers as a whole, over and over, for every layer
//! drawn at every moment: which are its cameras and lights, which layer has
//! this id, whether anything moves, what the camera sees now. In a Main of a
//! thousand layers each such question went through all of them; here it is
//! answered once for the same layers.
//!
//! They are known to be the same by where they lie: a layer behind an `Arc` is
//! never changed in place while anyone else holds it, and a roster holds its
//! layers, so the same row of `Arc`s is the same layers. Whoever changes one
//! has another `Arc` then, and asks another roster. Kept by each thread for
//! itself, the latest few: the Main, its groups' own.

use std::any::{Any, TypeId};
use std::cell::{OnceCell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

use super::matrix::Matrix4;
use super::{Layer, Scene, Wtf8};

/// Rosters kept by a thread.
const KEPT: usize = 8;
/// The camera's views kept by one: the moments of a shutter's opening, and of
/// what is drawn with it.
const VIEWS: usize = 64;

pub struct Roster {
    layers: Vec<Arc<Layer>>,
    cameras: OnceCell<Vec<Camera>>,
    lights: OnceCell<Vec<usize>>,
    matted: OnceCell<Vec<usize>>,
    keyed_motion: OnceCell<bool>,
    places: OnceCell<HashMap<Wtf8, usize>>,
    views: RefCell<HashMap<(u64, u64, i32, i32), (Matrix4, f64)>>,
    more: RefCell<HashMap<(TypeId, u64), Rc<dyn Any>>>,
}

struct Camera {
    at: usize,
    /// Where it is hangs on nothing but its own keys and those of what it hangs
    /// from and looks at: no expression, which may read anything.
    by_keys: bool,
}

thread_local! {
    static LATEST: RefCell<Vec<Rc<Roster>>> = const { RefCell::new(Vec::new()) };
}

impl Roster {
    /// The roster of these layers: the one made for them before, or a new one.
    pub fn of(layers: &[Arc<Layer>]) -> Rc<Roster> {
        LATEST.with(|latest| {
            let mut latest = latest.borrow_mut();
            let same = |r: &Rc<Roster>| r.layers.len() == layers.len() && r.layers.iter().zip(layers).all(|(a, b)| Arc::ptr_eq(a, b));
            if let Some(at) = latest.iter().rposition(same) {
                if at + 1 < latest.len() {
                    let found = latest.remove(at);
                    latest.push(found);
                }
                return latest[latest.len() - 1].clone();
            }
            if latest.len() >= KEPT {
                latest.remove(0);
            }
            let made = Rc::new(Roster {
                layers: layers.to_vec(),
                cameras: OnceCell::new(),
                lights: OnceCell::new(),
                matted: OnceCell::new(),
                keyed_motion: OnceCell::new(),
                places: OnceCell::new(),
                views: RefCell::default(),
                more: RefCell::default(),
            });
            latest.push(made.clone());
            made
        })
    }

    fn of_kind(&self, kind: &str) -> Vec<usize> {
        self.layers.iter().enumerate().filter(|(_, l)| l.kind == kind).map(|(i, _)| i).collect()
    }

    fn all_cameras(&self) -> &[Camera] {
        self.cameras.get_or_init(|| self.of_kind("camera").into_iter().map(|at| Camera { at, by_keys: self.by_keys(at) }).collect())
    }

    /// The places of its cameras, the uppermost first.
    pub fn cameras(&self) -> impl Iterator<Item = usize> + '_ {
        self.all_cameras().iter().map(|c| c.at)
    }

    /// The places of its lights.
    pub fn lights(&self) -> &[usize] {
        self.lights.get_or_init(|| self.of_kind("light"))
    }

    /// The places of the layers that ask for a track matte.
    pub fn matted(&self) -> &[usize] {
        self.matted.get_or_init(|| self.layers.iter().enumerate().filter(|(_, l)| !l.track_matte_id.is_empty()).map(|(i, _)| i).collect())
    }

    /// Whether any property of any layer can differ from frame to frame.
    pub fn keyed_motion(&self) -> bool {
        *self.keyed_motion.get_or_init(|| self.layers.iter().any(|l| l.p.iter().any(|p| p.varies()) || l.extra_curves.iter().any(|p| p.varies())))
    }

    /// The place of the first layer whose id this is.
    pub fn place_of(&self, id: &Wtf8) -> Option<usize> {
        let places = self.places.get_or_init(|| {
            let mut places = HashMap::with_capacity(self.layers.len());
            for (i, l) in self.layers.iter().enumerate() {
                places.entry(l.id.clone()).or_insert(i);
            }
            places
        });
        places.get(id).copied()
    }

    /// Whether where layer `at` is, is told by keys alone, however far up it
    /// hangs or looks.
    fn by_keys(&self, at: usize) -> bool {
        let mut todo = vec![at];
        let mut seen = Vec::new();
        while let Some(i) = todo.pop() {
            if seen.contains(&i) {
                continue;
            }
            seen.push(i);
            let l = &self.layers[i];
            let turns = |name: &str| l.extra.get(name).is_some();
            if l.p.iter().chain(&l.extra_curves).any(|p| p.has_expression()) || turns("faceCamera") {
                return false;
            }
            for id in [&l.parent_id, &l.aim_at_id()] {
                if !id.is_empty() {
                    todo.extend(self.place_of(id));
                }
            }
        }
        true
    }

    /// `work`, which is what the camera of `s` (whose layers these are) that shows at the
    /// frame `shows` sees at `frame`: done once, where that can be told by keys alone.
    pub(super) fn view(&self, s: &Scene, (frame, shows): (f64, f64), work: impl FnOnce() -> (Matrix4, f64)) -> (Matrix4, f64) {
        if !self.all_cameras().iter().all(|c| c.by_keys) {
            return work();
        }
        let key = (frame.to_bits(), shows.to_bits(), s.width, s.height);
        if let Some(known) = self.views.borrow().get(&key) {
            return known.clone();
        }
        let view = work();
        let mut views = self.views.borrow_mut();
        if views.len() >= VIEWS {
            views.clear();
        }
        views.insert(key, view.clone());
        view
    }

    /// Anything else that hangs on these layers alone, made once: `key` tells
    /// apart what is of the same type.
    pub fn once<T: 'static>(&self, key: u64, make: impl FnOnce() -> T) -> Rc<T> {
        let key = (TypeId::of::<T>(), key);
        if let Some(known) = self.more.borrow().get(&key).cloned().and_then(|known| known.downcast::<T>().ok()) {
            return known;
        }
        let made = Rc::new(make());
        self.more.borrow_mut().insert(key, made.clone());
        made
    }
}

#[cfg(test)]
mod tests {
    use super::super::frame::Frames;
    use super::super::slot;
    use super::*;

    fn scene() -> Scene {
        let layer = |id: &str, kind: &str| {
            let mut l = Layer::new();
            (l.id, l.kind, l.duration) = (id.into(), kind.into(), 100.0);
            Arc::new(l)
        };
        let mut s = Scene { width: 640, height: 360, fps: 30, frames: 100, ..Scene::default() };
        s.layers = vec![layer("a", "shape"), layer("eye", "camera"), layer("lamp", "light"), layer("a", "text")];
        Arc::make_mut(&mut s.layers[1]).p[slot::POSITION_X].keys.edit(|list| {
            crate::keys::set(list, 0.0, 0.0);
            crate::keys::set(list, 10.0, 100.0);
        });
        s
    }

    #[test]
    fn the_same_layers_have_the_same_roster_and_a_change_another() {
        let mut s = scene();
        let r = Roster::of(&s.layers);
        assert!(Rc::ptr_eq(&r, &Roster::of(&s.clone().layers)));
        assert_eq!((r.cameras().collect::<Vec<_>>(), r.lights()), (vec![1], &[2][..]));
        assert_eq!((r.place_of(&"a".into()), r.place_of(&"lamp".into()), r.place_of(&"none".into())), (Some(0), Some(2), None));
        assert!(r.keyed_motion() && r.matted().is_empty());
        assert_eq!(*r.once(1, || 5usize), 5);
        assert_eq!((*r.once(1, || 6usize), *r.once(2, || 6usize)), (5, 6));
        Arc::make_mut(&mut s.layers[2]).kind = "camera".into();
        let other = Roster::of(&s.layers);
        assert!(!Rc::ptr_eq(&r, &other));
        assert_eq!(other.cameras().collect::<Vec<_>>(), [1, 2]);
    }

    /// What the camera sees is what it sees without being kept, also as it goes
    /// and once it is changed.
    #[test]
    fn what_the_camera_sees_is_kept_by_the_moment() {
        let mut s = scene();
        let seen = |s: &Scene, at: f64| Frames::new(s).scene_camera_view(at).0.at(0, 3);
        let (first, later) = (seen(&s, 0.0), seen(&s, 10.0));
        assert!((first - later).abs() > 50.0, "{first} {later}");
        assert_eq!((seen(&s, 0.0), seen(&s, 10.0)), (first, later));
        Arc::make_mut(&mut s.layers[1]).main_x = 40.0;
        assert_ne!(seen(&s, 0.0), first);
    }
}
