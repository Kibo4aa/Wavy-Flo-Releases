//! Undo and Redo (main.cpp's undoStack and redoStack): the Main as it was
//! before each change, kept whole. A Main's layers are shared between the
//! steps until one of them writes a layer (Arc::make_mut), so a step costs
//! what its changed layers hold, as the C++ history's shared Layers did.

use std::collections::VecDeque;
use std::sync::Arc;

use wavy_core::project::Scene;

/// The most steps kept, and the most layers across them: a thousand-layer
/// project keeps twenty steps and an everyday one the hundred (checkpoint).
const MOST_STEPS: usize = 100;
const MOST_LAYERS: usize = 20_000;

#[derive(Default)]
pub struct History {
    undo: VecDeque<Scene>,
    redo: VecDeque<Scene>,
    /// While above 0, a change takes no step of its own: it is part of a
    /// step already taken (a script's run, its menu item run within it).
    held: u32,
}

impl History {
    /// Before a change: the Main as it is now becomes the step Undo goes back
    /// to, and what was undone can no longer be redone.
    pub fn checkpoint(&mut self, scene: &Scene) {
        if self.held > 0 {
            return;
        }
        self.undo.push_back(scene.clone());
        let mut layers: usize = self.undo.iter().map(|s| s.layers.len()).sum();
        while self.undo.len() > 1 && (self.undo.len() > MOST_STEPS || layers > MOST_LAYERS) {
            layers -= self.undo.pop_front().map_or(0, |s| s.layers.len());
        }
        self.redo.clear();
    }

    /// The step Undo would go back to.
    pub fn top(&self) -> Option<&Scene> {
        self.undo.back()
    }

    /// The step before, the Main as it is kept to redo.
    pub fn undo(&mut self, scene: &mut Scene) -> bool {
        let Some(before) = self.undo.pop_back() else { return false };
        self.redo.push_back(std::mem::replace(scene, before));
        true
    }

    pub fn redo(&mut self, scene: &mut Scene) -> bool {
        let Some(after) = self.redo.pop_back() else { return false };
        self.undo.push_back(std::mem::replace(scene, after));
        true
    }

    /// A new project: nothing to step through.
    pub fn clear(&mut self) {
        self.undo.clear();
        self.redo.clear();
    }

    /// The last step taken back, as when a change turned out to change
    /// nothing.
    pub fn drop_last(&mut self) {
        self.undo.pop_back();
    }

    /// Changes from now on part of the step already taken (withinStep).
    pub fn hold(&mut self) -> u32 {
        self.held += 1;
        self.held
    }

    pub fn release(&mut self, _held: u32) {
        self.held = self.held.saturating_sub(1);
    }

    /// How many steps there are to undo and to redo.
    pub fn steps(&self) -> (usize, usize) {
        (self.undo.len(), self.redo.len())
    }
}

/// Whether two Mains share every layer (nothing was written since one was
/// taken from the other) and hold the same settings.
pub fn unchanged(a: &Scene, b: &Scene) -> bool {
    a.layers.len() == b.layers.len()
        && a.layers.iter().zip(&b.layers).all(|(x, y)| Arc::ptr_eq(x, y))
        && a.width == b.width
        && a.height == b.height
        && a.fps == b.fps
        && a.frames == b.frames
}

#[cfg(test)]
mod tests {
    use super::*;
    use wavy_core::project::{slot, Wtf8};

    #[test]
    fn steps_gone_through() {
        let mut s = Scene::default();
        let mut h = History::default();
        h.checkpoint(&s);
        wavy_core::edit::add_layer(&mut s, "rect", &Wtf8::new());
        h.checkpoint(&s);
        Arc::make_mut(&mut s.layers[0]).p[slot::OPACITY].base = 0.5;
        assert!(h.undo(&mut s) && s.layers[0].p[slot::OPACITY].base == 1.0);
        assert!(h.undo(&mut s) && s.layers.is_empty() && !h.undo(&mut s));
        assert!(h.redo(&mut s) && s.layers.len() == 1);
        assert_eq!(h.steps(), (1, 1));
        assert!(h.redo(&mut s) && s.layers[0].p[slot::OPACITY].base == 0.5 && !h.redo(&mut s));
    }
}
