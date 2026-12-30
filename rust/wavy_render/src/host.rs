//! Effects the program hosts beyond the packs (engine.h's HostLayerEffects):
//! OpenFX plug-ins, run where they sit in a layer's chain of effects. The
//! program hands them over once they are loaded (`set_host_effects`), and
//! every renderer reads them from then on.

use std::sync::{Arc, RwLock};

use tiny_skia::Pixmap;
use wavy_core::project::frame::Frames;
use wavy_core::project::Layer;

use crate::raster::Rect;

/// What a host effect may know of the render it is in (HostEffectRender),
/// beyond the picture it works on. Both are asked from whatever thread the
/// effect works on; each answer is premultiplied RGBA, the raster's size.
#[derive(Clone, Copy, Default)]
pub struct HostRender<'a> {
    /// The picture as it reaches this effect at another of the layer's
    /// frames -- the layer drawn then, through the effects before this one
    /// -- for an effect that reads the frames around the one it draws.
    /// None where there is no such picture to be had (the effect is given
    /// this frame's); its answer None where that frame cannot be drawn.
    pub other_frame: Option<&'a (dyn Fn(f64) -> Option<Pixmap> + Sync)>,
    /// Another layer's picture, by id, for an effect that takes one as an
    /// input (a matte, a map): where that layer is in the Main, seen from
    /// this one -- or, stretched, its own picture stretched over this
    /// layer's box. None where there is no such layer (or it is this one).
    pub other_layer: Option<&'a (dyn Fn(&str, bool) -> Option<Pixmap> + Sync)>,
}

/// What the program hosts, as the renderer asks it.
pub trait HostEffects: Send + Sync {
    /// Whether `name` is one of its effects.
    fn has(&self, name: &str) -> bool;
    /// How far, in the layer's own units, the effect draws beyond the
    /// layer's picture, `content` (width, height) big, at layer frame `t`:
    /// the room its picture is given round it.
    fn reach(&self, l: &Layer, frames: &Frames, li: usize, t: f64, fps: i32, name: &str, content: (f64, f64)) -> f64;
    /// How far from a pixel, in the layer's own units, lie the pixels the
    /// effect makes it from, asked as `reach` is: a layer far larger than the
    /// frame is made only so far round what shows of it. Infinite, the default,
    /// where that may be anywhere or cannot be told: it is given all of the
    /// layer.
    #[allow(clippy::too_many_arguments)]
    fn reads(&self, _l: &Layer, _frames: &Frames, _li: usize, _t: f64, _fps: i32, _name: &str, _content: (f64, f64)) -> f64 {
        f64::INFINITY
    }
    /// The effect run on a premultiplied RGBA picture `width` by `height`
    /// (rows top down) in place, at layer frame `t`; the layer's own
    /// picture lies at `content` in it, `scale` pixels to a unit of the
    /// layer; `more`, the layer at other times and other layers as inputs.
    #[allow(clippy::too_many_arguments)]
    fn apply(&self, l: &Layer, frames: &Frames, li: usize, t: f64, fps: i32, name: &str, pixels: &mut [u8], width: u32, height: u32, content: Rect, scale: f64, more: &HostRender);
    /// What names the effect itself, as one number -- the plug-in it is --
    /// where its picture can be told from the layer's own picture and its
    /// settings at the frame alone: a layer wearing it is then kept from one
    /// frame to the next like any other, and drawn again only when something
    /// it depends on changes. None, the default, where it cannot be told
    /// (it reads the layer at other moments, or other layers): drawn afresh
    /// every time, as before.
    fn identity(&self, _l: &Layer, _name: &str) -> Option<u64> {
        None
    }
    /// What names the effect itself, whatever it reads besides its picture:
    /// what it asks for through `HostRender` -- the layer at other moments,
    /// other layers -- is followed by the program (follow.rs), so an effect
    /// that asks is kept too, until something it was shown changes. None where
    /// it draws from anything else.
    fn named(&self, l: &Layer, name: &str) -> Option<u64> {
        self.identity(l, name)
    }
    /// Whether the effect draws something different at every frame with its
    /// settings held still -- grain, a flicker, a shake (ofxVariesWithTime).
    /// True, the default, where it cannot be told.
    fn moves_alone(&self, _l: &Layer, _name: &str) -> bool {
        true
    }
    /// Whether it reads the layer at moments other than the one it draws (an
    /// echo, a frame blend, a retimer). True, the default, where it cannot be
    /// told.
    fn reads_other_moments(&self, _l: &Layer, _name: &str) -> bool {
        true
    }
}

static HOST: RwLock<Option<Arc<dyn HostEffects>>> = RwLock::new(None);

/// The program's hosted effects, from now on (None: none).
pub fn set_host_effects(host: Option<Arc<dyn HostEffects>>) {
    *HOST.write().unwrap_or_else(|e| e.into_inner()) = host;
}

/// The hosted effects, once the program has handed them over.
pub fn host_effects() -> Option<Arc<dyn HostEffects>> {
    HOST.read().unwrap_or_else(|e| e.into_inner()).clone()
}

/// The layer's hosted effects that are on and showing, in no order.
pub fn hosted<'a>(host: &'a dyn HostEffects, l: &'a Layer) -> impl Iterator<Item = String> + 'a {
    l.applied_effects
        .members()
        .iter()
        .filter(|m| m.value.to_bool(false))
        .map(|m| m.key.to_str().into_owned())
        .filter(move |name| !l.hidden_effects.bool_or(name, false) && host.has(name))
}

/// What a layer's hosted effects add to the key its picture is kept by at
/// layer frame `t`: each one's identity, by name, and the moment itself for
/// those that move by themselves. None when any of them cannot say: the
/// picture is then drawn afresh every time.
pub fn identity(host: &dyn HostEffects, l: &Layer, t: f64) -> Option<u64> {
    use std::hash::{Hash, Hasher};
    let mut names: Vec<String> = hosted(host, l).collect();
    names.sort();
    let mut h = std::collections::hash_map::DefaultHasher::new();
    for name in &names {
        name.hash(&mut h);
        host.identity(l, name)?.hash(&mut h);
        if host.moves_alone(l, name) {
            t.to_bits().hash(&mut h);
        }
    }
    Some(h.finish())
}

/// Whether a layer's hosted effects draw alike at two of its frames where
/// its picture and settings are alike (sameCompositionPixels): none of them
/// moving by itself, none reading other moments.
pub fn hold_still(host: &dyn HostEffects, l: &Layer) -> bool {
    hosted(host, l).all(|name| !host.moves_alone(l, &name) && !host.reads_other_moments(l, &name))
}

/// How far a layer's hosted effects draw beyond its picture, summed down
/// its stack (hostEffects.reach); never more than a hundred thousand units.
pub fn reach(host: &dyn HostEffects, l: &Layer, frames: &Frames, li: usize, t: f64, fps: i32, content: (f64, f64)) -> f64 {
    let total: f64 = hosted(host, l).map(|name| host.reach(l, frames, li, t, fps, &name, content)).filter(|r| r.is_finite() || *r > 0.0).sum();
    if total.is_finite() {
        total.clamp(0.0, 1e5)
    } else {
        1e5
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use wavy_core::project::{slot, Json, Scene};

    /// A hosted effect that halves the red of what it is given and counts
    /// how often it runs; what it says of itself, as set.
    struct Counted {
        runs: AtomicUsize,
        named: bool,
        moves: bool,
    }

    impl HostEffects for Counted {
        fn has(&self, name: &str) -> bool {
            name == "Counted Tint"
        }
        fn reach(&self, _: &Layer, _: &Frames, _: usize, _: f64, _: i32, _: &str, _: (f64, f64)) -> f64 {
            0.0
        }
        fn apply(&self, _: &Layer, _: &Frames, _: usize, _: f64, _: i32, _: &str, pixels: &mut [u8], _: u32, _: u32, _: Rect, _: f64, _: &HostRender) {
            self.runs.fetch_add(1, Ordering::SeqCst);
            for p in pixels.chunks_exact_mut(4) {
                p[0] /= 2;
            }
        }
        fn identity(&self, _: &Layer, _: &str) -> Option<u64> {
            self.named.then_some(7)
        }
        fn moves_alone(&self, _: &Layer, _: &str) -> bool {
            self.moves
        }
        fn reads_other_moments(&self, _: &Layer, _: &str) -> bool {
            false
        }
    }

    /// A still box wearing the hosted effect.
    fn still_box() -> Scene {
        let mut s = Scene { width: 160, height: 90, fps: 30, frames: 30, ..Scene::default() };
        let mut l = Layer::new();
        l.kind = "shape".into();
        l.shape_kind = "rect".into();
        l.duration = 30.0;
        l.p[slot::POSITION_X].base = 80.0;
        l.p[slot::POSITION_Y].base = 45.0;
        l.p[slot::SHAPE_WIDTH].base = 60.0;
        l.p[slot::SHAPE_HEIGHT].base = 40.0;
        l.applied_effects.insert("Counted Tint", Json::Bool(true));
        s.layers.push(Arc::new(l));
        s
    }

    /// A plug-in that says what names it is drawn once for a still layer and
    /// kept; one that moves by itself, or cannot say, is drawn every frame.
    /// Two frames of a still layer are told alike unless the plug-in moves.
    #[test]
    fn hosted_effects_are_kept_when_they_say_what_names_them() {
        let s = still_box();
        let packs = crate::packs::Packs::default();
        let mut runs = Vec::new();
        let mut alike = Vec::new();
        for (named, moves) in [(true, false), (true, true), (false, false)] {
            let counted = Arc::new(Counted { runs: AtomicUsize::new(0), named, moves });
            let host: Arc<dyn HostEffects> = counted.clone();
            set_host_effects(Some(host));
            let mut r = crate::Renderer::new();
            let first = r.render(&s, 0.0, 160, 90);
            let second = r.render(&s, 1.0, 160, 90);
            assert_eq!(first.data(), second.data(), "the same picture either way");
            assert!(first.pixels().iter().any(|p| p.alpha() == 255 && p.red() < p.green()), "the plug-in ran");
            runs.push(counted.runs.load(Ordering::SeqCst));
            alike.push(crate::same::same_pixels(&s, &packs, 0.0, 1.0));
        }
        set_host_effects(None);
        assert_eq!(runs, [1, 2, 2]);
        assert_eq!(alike, [true, false, true]);
    }
}
