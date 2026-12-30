//! The pictures layers are drawn through, kept from one frame to the next
//! (engine.cpp's effectedRasterKey and its raster cache): what a layer's
//! picture -- its effects run -- depends on at a frame, worked into a key,
//! and the pictures made, kept by their keys within a budget. A title that
//! only moves is drawn, glowed and shadowed once, and laid where it is each
//! frame; one whose letters animate is made afresh while they move.

use std::collections::hash_map::DefaultHasher;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::sync::{Arc, Condvar, Mutex, OnceLock, PoisonError};

use wavy_core::project::frame::Frames;
use wavy_core::project::{slot, Color, Json, Layer, Object, Scene};
use wavy_gpu::Still;

use crate::packs::{self, PackEffect, Packs};
use crate::raster::Rect;

/// A layer's picture's place, size and part, besides the layer itself.
#[derive(Clone, Copy)]
pub(crate) struct Framing {
    /// 0: the picture with its effects; 1: a halo worked out alone.
    pub part: u8,
    pub logical: Rect,
    pub bounds: Rect,
    pub scale: f64,
    pub radius: f64,
}

impl Hash for Framing {
    fn hash<H: Hasher>(&self, h: &mut H) {
        self.part.hash(h);
        for r in [&self.logical, &self.bounds] {
            for v in [r.x, r.y, r.w, r.h] {
                v.to_bits().hash(h);
            }
        }
        (self.scale.to_bits(), self.radius.to_bits()).hash(h);
    }
}

fn number(h: &mut DefaultHasher, v: f64) {
    v.to_bits().hash(h);
}

fn rect(h: &mut DefaultHasher, r: &Rect) {
    for v in [r.x, r.y, r.w, r.h] {
        number(h, v);
    }
}

fn colour(h: &mut DefaultHasher, c: Color) {
    for v in c.rgba_f() {
        v.to_bits().hash(h);
    }
}

fn json(h: &mut DefaultHasher, v: &Json) {
    match v {
        Json::Null => 0u8.hash(h),
        Json::Bool(b) => (1u8, *b).hash(h),
        Json::Integer(i) => (2u8, *i).hash(h),
        Json::Double(d) => (3u8, d.to_bits()).hash(h),
        Json::String(s) => {
            4u8.hash(h);
            s.as_bytes().hash(h);
        }
        Json::Array(a) => {
            (5u8, a.len()).hash(h);
            for x in a {
                json(h, x);
            }
        }
        Json::Object(o) => {
            6u8.hash(h);
            object(h, o);
        }
    }
}

fn object(h: &mut DefaultHasher, o: &Object) {
    o.len().hash(h);
    for m in o.members() {
        m.key.as_bytes().hash(h);
        json(h, &m.value);
    }
}

fn list(h: &mut DefaultHasher, items: &[Json]) {
    items.len().hash(h);
    for x in items {
        json(h, x);
    }
}

/// Anything with a Debug form, fed in as that.
fn debug(h: &mut DefaultHasher, v: &impl std::fmt::Debug) {
    struct Feed<'a>(&'a mut DefaultHasher);
    impl std::fmt::Write for Feed<'_> {
        fn write_str(&mut self, s: &str) -> std::fmt::Result {
            self.0.write(s.as_bytes());
            Ok(())
        }
    }
    use std::fmt::Write;
    let _ = write!(Feed(h), "{v:?}");
}

/// A curve as it moves: its value, its expression and every key -- where,
/// how much, how it eases and its handles (engine.cpp's writeCurve). Not the
/// curve's own Debug form: that names only how many keys it has, so a key
/// moved or a handle pulled kept the picture of the curve as it was.
fn curve(h: &mut DefaultHasher, p: &wavy_core::project::Property) {
    number(h, p.base);
    debug(h, &p.expression);
    p.expression_on.hash(h);
    debug(h, &p.keys.keys());
}

/// Two names of a picture as one.
pub(crate) fn mixed(a: u64, b: u64) -> u64 {
    let mut h = DefaultHasher::new();
    (a, b).hash(&mut h);
    h.finish()
}

/// effectedRasterKey: what the picture layer `li` is drawn through at layer
/// frame `t` depends on -- its own drawing, its effects at that frame, the
/// picture's place, size and part -- and not where it is placed (position,
/// rotation, scale, opacity, its added transforms), which is laid after.
/// `picture` names a picture layer's picture. The caller leaves out what
/// cannot be told this way: footage, particles, the program's own hosts.
#[allow(clippy::too_many_arguments)]
pub(crate) fn raster_key(l: &Layer, s: &Scene, frames: &Frames, li: usize, t: f64, look: f64, mask_t: f64, packs: &Packs, picture: u64, f: &Framing) -> u64 {
    layer_key(l, s, frames, li, t, look, mask_t, packs, picture, f, true)
}

/// The same of the layer's drawing before its effects run: what only its
/// chain of effects reads is left out, each link of that being named by
/// itself (`step_key`).
#[allow(clippy::too_many_arguments)]
pub(crate) fn drawn_key(l: &Layer, s: &Scene, frames: &Frames, li: usize, t: f64, mask_t: f64, packs: &Packs, picture: u64, f: &Framing) -> u64 {
    layer_key(l, s, frames, li, t, t, mask_t, packs, picture, f, false)
}

/// What the shadow a layer throws is cut out of (`Renderer::silhouette`): its
/// drawing before its effects, inside its masks as they are at `mask_t`, softened
/// by so much.
#[allow(clippy::too_many_arguments)]
pub(crate) fn silhouette_key(l: &Layer, s: &Scene, frames: &Frames, li: usize, t: f64, mask_t: f64, packs: &Packs, picture: u64, softness: f64) -> u64 {
    let anywhere = Framing { part: 4, logical: Rect::NULL, bounds: Rect::NULL, scale: 1.0, radius: softness };
    masked_key(l, frames, li, mask_t, drawn_key(l, s, frames, li, t, mask_t, packs, picture, &anywhere))
}

/// The same of a shadow that is what the layer's effects make of it, however soft
/// (`Renderer::thrown`).
#[allow(clippy::too_many_arguments)]
pub(crate) fn thrown_key(l: &Layer, s: &Scene, frames: &Frames, li: usize, t: f64, mask_t: f64, packs: &Packs, picture: u64) -> u64 {
    let anywhere = Framing { part: 5, logical: Rect::NULL, bounds: Rect::NULL, scale: 1.0, radius: 0.0 };
    masked_key(l, frames, li, mask_t, raster_key(l, s, frames, li, t, t, mask_t, packs, picture, &anywhere))
}

/// `drawing`, and where the layer's masks cut it at `mask_t`.
fn masked_key(l: &Layer, frames: &Frames, li: usize, mask_t: f64, drawing: u64) -> u64 {
    let mut h = DefaultHasher::new();
    drawing.hash(&mut h);
    // (A hard mask is no part of the drawing: it cuts it as it is laid.)
    if crate::masks::any(l) {
        let curves = || l.extra_curve_ids.iter().enumerate().filter(|(_, id)| id.as_bytes().starts_with(b"Mask/")).map(|(k, _)| slot::COUNT + k);
        // (Which moment it is says nothing where none of them moves.)
        if curves().any(|c| l.at(c).is_some_and(|p| !p.keys.is_empty() || p.has_expression())) {
            number(&mut h, mask_t);
        }
        for c in curves() {
            number(&mut h, frames.value(li, c as i32, mask_t));
        }
    }
    h.finish()
}

/// The effects whose settings the layer's own drawing reads as well as its
/// chain (textpath.rs), and the chain's own three, kept as numbers of the
/// layer.
const DRAWN_WITH: [&str; 1] = [crate::textpath::ID];
const HALOS: [&str; 3] = ["Drop Shadow", "Glow", "Gaussian Blur"];

/// Whether only the chain reads the effect `name`'s settings.
fn chain_only(packs: &Packs, name: &str) -> bool {
    HALOS.contains(&name) || (packs.effect(name).is_some() && !DRAWN_WITH.contains(&name))
}

/// `o` without the members `skip` names, fed in.
fn object_but(h: &mut DefaultHasher, o: &Object, skip: &dyn Fn(&str) -> bool) {
    for m in o.members().iter().filter(|m| !skip(&m.key.to_str())) {
        m.key.as_bytes().hash(h);
        json(h, &m.value);
    }
}

/// The settings a layer keeps for the effect `id` and what they are worth, as one
/// number.
pub(crate) fn kept_for(l: &Layer, id: &str, worth: impl Iterator<Item = f32>) -> u64 {
    let mut h = DefaultHasher::new();
    worth.for_each(|v| v.to_bits().hash(&mut h));
    if let Some(settings) = l.surface_effects.get(id) {
        json(&mut h, settings);
    }
    h.finish()
}

/// What an effect of a pack is told at a moment, fed in: what the layer keeps for
/// it and the numbers that move, its version, and the moment itself for one that
/// moves alone.
fn dosed(h: &mut DefaultHasher, l: &Layer, e: &PackEffect, frames: &Frames, li: usize, t: f64) {
    let dose = packs::dose(l, e, frames, li);
    let values = dose.at(frames, li, t);
    (e.revision, dose.named).hash(h);
    dose.beside(&values).for_each(|v| v.to_bits().hash(h));
    if packs::moves_alone(e, &values) {
        number(h, t);
    }
}

/// What a layer's key is made of whatever the moment, and what is to be asked of
/// each moment besides.
struct Settled {
    named: u64,
    /// Those of its own properties that may be another at another moment, and
    /// whether only the chain reads them.
    slots: Vec<(usize, bool)>,
    /// The same of its other curves, and whether it is a mask's.
    curves: Vec<(usize, bool, bool)>,
    /// Its outline drifts by the time; its letters are animated.
    wiggles: bool,
    lettered: bool,
}

impl Settled {
    /// With what is the same at every moment told by `named` where `folded`: the
    /// frames it is asked at are those of this very layer.
    fn read(l: &Layer, packs: &Packs, effects: bool, folded: bool) -> Settled {
        let mut h = DefaultHasher::new();
        // Left out of the drawing's key: an effect only the chain reads.
        let left_out = |name: &str| !effects && chain_only(packs, name);
        if effects {
            for v in [l.blur, l.glow, l.shadow] {
                number(&mut h, v);
            }
        } else {
            // Which of its fills and strokes are drawn with it, rather than run
            // over its picture: told by its whole stack (surface.rs).
            for name in crate::surface::folded_effects(l) {
                name.hash(&mut h);
            }
            crate::surface::vector_stroke(l).hash(&mut h);
        }
        // What it draws.
        for text in [&l.kind, &l.shape_kind, &l.text, &l.rich_html, &l.font, &l.font_style, &l.path] {
            text.as_bytes().hash(&mut h);
        }
        for c in [l.color, l.stroke_color] {
            colour(&mut h, c);
        }
        for v in [l.font_size, l.tracking, l.leading, l.stroke_width, l.paragraph_width] {
            number(&mut h, v);
        }
        (l.stroke_mode, l.shape_stroke_cap, l.capitals, l.align).hash(&mut h);
        (l.text_stroke_only, l.bold, l.faux_bold, l.faux_italic, l.shape_closed, l.shape_fill, l.particles_on).hash(&mut h);
        debug(&mut h, &l.text_strokes);
        list(&mut h, &l.shape_points);
        // A text's settings kept beside its fields: Font Features that change
        // no width leave its box, and so all else here, as they were.
        if l.kind == "text" {
            crate::text::kept_apart(l).hash(&mut h);
        }
        // The outlines its Path keys blend between.
        if let Some(outlines) = l.extra.get("pathOutlines") {
            debug(&mut h, outlines);
        }
        // Its shape modifiers switched off (modifiers.rs): drawn round.
        if let Some(off) = l.extra.get(crate::modifiers::OFF) {
            debug(&mut h, off);
        }
        // Its Gradient Fill and Stroke (their points are curves, below).
        for kept in [crate::shapegradient::FILL, crate::shapegradient::STROKE] {
            if let Some(g) = l.extra.get(kept) {
                debug(&mut h, g);
            }
        }
        list(&mut h, &l.masks);
        // Its effects and their settings, in their order.
        if effects {
            object(&mut h, &l.applied_effects);
            object(&mut h, &l.hidden_effects);
            object(&mut h, &l.surface_effects);
            list(&mut h, &l.effect_order);
        } else {
            for kept in [&l.applied_effects, &l.hidden_effects, &l.surface_effects] {
                object_but(&mut h, kept, &left_out);
                0u8.hash(&mut h);
            }
        }
        object(&mut h, &l.character_animation);
        // The main transform's rotation, scale and anchor are inside the picture;
        // its position is not.
        for v in [l.main_anchor_x, l.main_anchor_y, l.main_scale_x, l.main_scale_y, l.main_rotation] {
            number(&mut h, v);
        }
        // Its properties, but for those that only place it.
        let placing = [
            slot::POSITION_X,
            slot::POSITION_Y,
            slot::SCALE_X,
            slot::SCALE_Y,
            slot::ROTATION,
            slot::OPACITY,
            slot::ANCHOR_X,
            slot::ANCHOR_Y,
            slot::ANCHOR_Z,
            slot::POSITION_Z,
            slot::ROTATION_X,
            slot::ROTATION_Y,
            slot::SCALE_Z,
            slot::CAMERA_ZOOM,
        ];
        let still = |p: Option<&wavy_core::project::Property>| p.filter(|p| folded && p.keys.keys().is_empty() && !p.has_expression()).map(|p| p.keyed_at(0.0));
        let (mut slots, mut curves) = (Vec::new(), Vec::new());
        // Audio Levels draws nothing: it is numbered last and left out.
        for at in 0..slot::AUDIO_LEVELS {
            if !placing.contains(&at) && (effects || !WIPES.contains(&at)) {
                match still(l.p.get(at)) {
                    Some(v) => number(&mut h, v),
                    None => slots.push((at, WIPES.contains(&at))),
                }
            }
        }
        // Its other curves -- effects' sliders, a feathered mask's settings,
        // animated letters -- but for its added transforms', which place it, and a
        // hard mask's, which cuts it as it is laid.
        let feathered = crate::masks::has_feathered(l) || crate::textpath::stood_mask(l).is_some();
        for (k, id) in l.extra_curve_ids.iter().enumerate() {
            let name = id.as_bytes();
            if name.starts_with(b"Xform/") || (!feathered && name.starts_with(b"Mask/")) {
                continue;
            }
            let chain = id.to_str().split_once('/').is_some_and(|(effect, _)| chain_only(packs, effect));
            if !effects && chain {
                continue;
            }
            name.hash(&mut h);
            match still(l.extra_curves.get(k)) {
                Some(v) => number(&mut h, v),
                None => curves.push((slot::COUNT + k, chain, name.starts_with(b"Mask/"))),
            }
        }
        // Which of them move is told by which are asked for.
        slots.hash(&mut h);
        curves.hash(&mut h);
        let lettered = l.character_animation.get("enabled").is_some_and(|v| v.to_bool(false)) && !l.hidden_effects.bool_or("Text-Animation", false);
        // The curves its animated letters read, keys and handles too.
        if lettered {
            for at in [slot::STRENGTH_IN, slot::STRENGTH_OUT] {
                if let Some(p) = l.p.get(at) {
                    curve(&mut h, p);
                }
            }
            for (k, id) in l.extra_curve_ids.iter().enumerate() {
                if id.as_bytes().starts_with(b"TextAnim/") {
                    if let Some(p) = l.extra_curves.get(k) {
                        curve(&mut h, p);
                    }
                }
            }
        }
        Settled { named: h.finish(), slots, curves, wiggles: crate::shapes::wiggle_moves(l), lettered }
    }
}

#[allow(clippy::too_many_arguments)]
fn layer_key(l: &Layer, s: &Scene, frames: &Frames, li: usize, t: f64, look: f64, mask_t: f64, packs: &Packs, picture: u64, f: &Framing, effects: bool) -> u64 {
    let settled = match crate::recipe::of(l, frames, li) {
        Some(recipe) => recipe.once(packs.serial.number() << 1 | u64::from(effects), || Settled::read(l, packs, effects, true)),
        None => std::rc::Rc::new(Settled::read(l, packs, effects, false)),
    };
    let mut h = DefaultHasher::new();
    // What only the chain reads is read at the moment its effects are.
    let read_at = |chain: bool| if chain { look } else { t };
    settled.named.hash(&mut h);
    f.part.hash(&mut h);
    rect(&mut h, &f.logical);
    rect(&mut h, &f.bounds);
    number(&mut h, f.scale);
    number(&mut h, f.radius);
    picture.hash(&mut h);
    // The Main a fill takes its size from, and how its pixels are worked.
    (s.width, s.height, s.fps, s.processing_depth).hash(&mut h);
    if effects {
        (s.linear_light && (l.blur != 0.0 || l.glow != 0.0 || l.shadow != 0.0 || packs.applied(l).any(|e| e.own.is_some()))).hash(&mut h);
    }
    // Wiggle Paths drifts by the time, keys or not.
    if settled.wiggles {
        number(&mut h, t);
    }
    for &(at, chain) in &settled.slots {
        number(&mut h, frames.value(li, at as i32, read_at(chain)));
    }
    for &(at, chain, mask) in &settled.curves {
        number(&mut h, frames.value(li, at as i32, read_at(chain)));
        // A feathered mask is read at the Main's frame.
        if mask {
            number(&mut h, frames.value(li, at as i32, mask_t));
        }
    }
    // Letters that animate: the frame while they move (each reads its own
    // delay).
    if settled.lettered {
        if crate::text::at_rest(l, frames, li, t) {
            b"at rest".hash(&mut h);
        } else {
            number(&mut h, t);
        }
        for given in crate::text::range_amounts_key(l, frames, li, t) {
            number(&mut h, given);
        }
    }
    if !effects {
        return h.finish();
    }
    // Pack effects: which, which revision of each (an effect edited and saved
    // is another picture), their values at the frame, and the frame itself
    // for one that moves by itself.
    for e in packs.applied(l) {
        e.id.hash(&mut h);
        dosed(&mut h, l, e, frames, li, look);
    }
    // An effect that draws the Main's sound changes with it: the moment heard,
    // where the songs lie and whether they are heard.
    if packs.applied(l).any(|e| e.api.flags & wavy_sdk::WFX_HEARS_SOUND != 0) {
        crate::sound::sound_identity(s, l.begins() + look).hash(&mut h);
    }
    h.finish()
}

/// Whether anything a layer's chain of effects reads may be otherwise from one
/// moment to the next: a property keyed, an effect that moves by itself, hears
/// the sound or is shown other layers or moments. Cheap, and told rather too
/// often than too seldom.
pub(crate) fn chain_may_vary(l: &Layer, packs: &Packs, hosted: bool) -> bool {
    let moving = wavy_sdk::WFX_MOVES_ALONE | wavy_sdk::WFX_HEARS_SOUND | wavy_sdk::WFX_SEES_LAYERS | wavy_sdk::WFX_SEES_TIMES;
    let varies = |p: &wavy_core::project::Property| !p.keys.is_empty() || p.has_expression();
    hosted || (packs.carried(l) && (packs.applied(l).any(|e| e.api.flags & moving != 0) || l.extra_curves.iter().any(varies) || WIPES.iter().any(|&at| l.p.get(at).is_some_and(varies))))
}

/// All a layer's chain of effects does at its frame `t` (`step_key` of each);
/// None where that cannot be told.
pub(crate) fn chain_key(l: &Layer, s: &Scene, frames: &Frames, li: usize, t: f64, packs: &Packs, hosts: Option<&dyn crate::host::HostEffects>) -> Option<u64> {
    let mut key = 0;
    for name in crate::recipe::order(l, frames, li).iter() {
        key = mixed(key, step_key(name, l, s, frames, li, t, packs, hosts)?);
    }
    // What it is shown of other layers and moments is followed apart: taken
    // here as another at every moment.
    Some(if packs.asks_host(l) { mixed(key, t.to_bits()) } else { key })
}

/// The wipes' sliders, properties of the layer from before the packs.
const WIPES: [usize; 6] = [
    slot::WIPE_LINEAR_COMPLETION,
    slot::WIPE_LINEAR_ANGLE,
    slot::WIPE_LINEAR_FEATHER,
    slot::WIPE_RADIAL_COMPLETION,
    slot::WIPE_RADIAL_START,
    slot::WIPE_RADIAL_FEATHER,
];

/// What one effect of a layer's chain does to the picture it is given at
/// layer frame `t`: which effect, which revision of it, its settings and
/// values, and the moment for one that moves by itself. What it asks for
/// besides is followed apart (follow.rs). None where it cannot be told.
#[allow(clippy::too_many_arguments)]
pub(crate) fn step_key(name: &str, l: &Layer, s: &Scene, frames: &Frames, li: usize, t: f64, packs: &Packs, hosts: Option<&dyn crate::host::HostEffects>) -> Option<u64> {
    let mut h = DefaultHasher::new();
    name.hash(&mut h);
    let applied = l.applied_effects.bool_or(name, false);
    (applied, l.hidden_effects.bool_or(name, false)).hash(&mut h);
    match name {
        "Drop Shadow" => number(&mut h, l.shadow),
        "Glow" => number(&mut h, l.glow),
        "Gaussian Blur" => number(&mut h, l.blur),
        _ if !applied => return Some(h.finish()),
        _ => {}
    }
    if HALOS.contains(&name) {
        s.linear_light.hash(&mut h);
    }
    if let Some(e) = packs.effect(name) {
        dosed(&mut h, l, e, frames, li, t);
        if e.own.is_some() {
            s.linear_light.hash(&mut h);
        }
        if e.api.flags & wavy_sdk::WFX_HEARS_SOUND != 0 {
            crate::sound::sound_identity(s, l.begins() + t).hash(&mut h);
        }
        return Some(h.finish());
    }
    if let Some(settings) = l.surface_effects.get(name) {
        json(&mut h, settings);
    }
    if let Some(host) = hosts.filter(|host| host.has(name)) {
        host.named(l, name)?.hash(&mut h);
        if host.moves_alone(l, name) || host.identity(l, name).is_none() {
            number(&mut h, t);
        }
        // A plug-in may read a setting at any moment: its curves whole, which
        // an expression's answers cannot be told from.
        let own = format!("{name}/");
        for (k, id) in l.extra_curve_ids.iter().enumerate().filter(|(_, id)| id.as_bytes().starts_with(own.as_bytes())) {
            let p = l.extra_curves.get(k)?;
            if p.has_expression() {
                return None;
            }
            id.as_bytes().hash(&mut h);
            curve(&mut h, p);
        }
    }
    Some(h.finish())
}

/// What the Main is besides its layers, as far as a layer's picture may
/// depend on it. (A field added to Scene is asked for here.)
pub(crate) fn settings_key(s: &Scene) -> u64 {
    let Scene {
        width,
        height,
        fps,
        frames,
        processing_depth,
        frame,
        layers,
        assets,
        plugin_settings,
        background,
        selected: _,
        motion_blur,
        exposure,
        markers,
        render_queue: _,
        linear_light,
        play_start: _,
        play_end: _,
        view_camera_on,
        view_camera,
        view_camera_zoom,
        extra,
        composition_extra,
    } = s;
    let mut h = DefaultHasher::new();
    (width, height, fps, frames, processing_depth, layers.len()).hash(&mut h);
    for v in [*frame, *exposure, *view_camera_zoom] {
        number(&mut h, v);
    }
    list(&mut h, assets);
    for o in [plugin_settings, extra, composition_extra] {
        object(&mut h, o);
    }
    colour(&mut h, *background);
    (motion_blur, linear_light, view_camera_on).hash(&mut h);
    debug(&mut h, markers);
    debug(&mut h, view_camera);
    h.finish()
}

/// The pictures kept, by key, within a budget of bytes: a renderer's own, or
/// one store several renderers keep theirs in (`Pictures`), as the C++'s
/// threads all kept theirs in its one rasterCache.
pub(crate) struct Rasters {
    shelf: Shelf,
    /// The store it was given, where it may go over to the one beside it (`Shared`).
    home: Option<Arc<Shared>>,
    pub hits: u64,
    pub made: u64,
}

/// A renderer's hold on the store it keeps its pictures in: what any thread of
/// its frame may take from it or put there.
#[derive(Clone)]
pub(crate) struct Shelf {
    store: Arc<Shared>,
    /// This renderer's name in the store, its claims kept by it.
    me: u64,
    /// What it puts there is to last (`Rasters::set_lasting`).
    lasting: bool,
    /// The frame of the Main it draws, as bits.
    at: u64,
}

/// The store, and the word to those who wait that a picture is made.
///
/// And another beside it, once it is wanted: for those who draw by the processor alone while
/// others leave theirs to the card (hands.rs). A picture the card made is there and nowhere
/// else until somebody reads it, and whoever does stands in line for it behind the frames
/// that are left to the card; one after another, for each of a layer's pictures. A frame that
/// is a second and a half of work took seven so, and the film stood still for it.
pub(crate) struct Shared(Mutex<Store>, Condvar, OnceLock<Arc<Shared>>);

impl Shared {
    fn within(budget: usize) -> Arc<Shared> {
        Arc::new(Shared(Mutex::new(Store::new(budget)), Condvar::new(), OnceLock::new()))
    }

    /// The one beside it: half as much is kept there, for there are fewer who do.
    fn beside(&self) -> &Arc<Shared> {
        self.2.get_or_init(|| {
            let budget = self.store().budget / 2;
            let beside = Shared::within(budget);
            beside.store().allowance = Some(Default::default());
            beside
        })
    }

    fn store(&self) -> std::sync::MutexGuard<'_, Store> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// It, and the one beside it where there is one.
    fn both(&self) -> impl Iterator<Item = &Shared> {
        std::iter::once(self).chain(self.2.get().map(|beside| &**beside))
    }
}

/// The making of a picture others may be waiting for, until it is dropped
/// (Shelf::get_or_make).
pub(crate) struct Making {
    shelf: Shelf,
    key: u64,
}

impl Drop for Making {
    fn drop(&mut self) {
        self.shelf.store().making.remove(&self.key);
        self.shelf.store.1.notify_all();
    }
}

/// The pictures themselves, and what each renderer's frame being drawn has
/// claimed of them.
pub(crate) struct Store {
    kept: HashMap<u64, Kept>,
    /// The same by when they were used last: what makes room is at the head of
    /// it, not looked for among them all.
    by_age: BTreeSet<(u64, u64)>,
    /// Those of them no other frame has asked for yet, by when they were looked
    /// at last (`untried`), and what they hold.
    on_trial: BTreeSet<(u64, u64)>,
    trial_bytes: usize,
    bytes: usize,
    budget: usize,
    /// Less than the budget while memory runs low.
    allowance: Option<crate::machine::Allowance>,
    /// The most that those on trial may hold.
    young: usize,
    /// Frames begun, by any of the renderers: when a picture was used last.
    frame: u64,
    /// What each renderer's frame being drawn has claimed of the budget, by
    /// hitting a picture or adding one -- each once -- so that a frame whose
    /// layers are more than the budget holds keeps those that fit rather than
    /// pushing out at its end what it needs at its start
    /// (rasterFrameClaimed); nor does one renderer's frame push out what
    /// another's is using.
    claims: HashMap<u64, Claims>,
    /// The name the next renderer to keep its pictures here is given.
    next: u64,
    /// What is known besides (follow.rs).
    memory: crate::follow::Memory,
    /// The pictures being made now, and the thread each is made on.
    making: HashMap<u64, std::thread::ThreadId>,
    held: Held,
}

/// Pictures there was no room for, or no more: found as long as somebody holds them, for
/// what is there takes no room. (A shape that flies past the camera is one picture of 70 MB
/// at all thirty moments of its shutter. Where that was more than might be kept, it was
/// made thirty times over, and all of them held for the frame they were to be laid on.)
#[derive(Default)]
struct Held {
    by_key: HashMap<u64, std::sync::Weak<Still>>,
    /// Those nobody holds any more are looked for once there are so many.
    many: usize,
}

impl Held {
    fn note(&mut self, key: u64, picture: &Arc<Still>) {
        if self.by_key.len() >= self.many {
            self.by_key.retain(|_, p| p.strong_count() > 0);
            self.many = (self.by_key.len() * 2).max(64);
        }
        self.by_key.insert(key, Arc::downgrade(picture));
    }

    fn find(&self, key: u64) -> Option<Arc<Still>> {
        self.by_key.get(&key)?.upgrade().filter(|p| !p.lost())
    }
}

#[derive(Default)]
struct Claims {
    bytes: usize,
    keys: HashSet<u64>,
}

struct Kept {
    picture: Arc<Still>,
    used: u64,
    /// The frame of the Main it was made for.
    of: u64,
    /// When it was looked at last while no other frame has asked for it: none
    /// once one has.
    tried: Option<u64>,
    /// How many of the frames being drawn have claimed it.
    claims: u32,
}

/// The least of the budget pictures may hold that no other frame has asked for.
/// Most of what is made as a film plays is never asked for again -- it moves:
/// 16 of 16.5 GB in a film of 43 seconds -- and was kept until all of the budget
/// was full of it, in memory and on the card. What is asked for again is so
/// before a few hundred megabytes more were made, by one of the frames drawn
/// beside it.
const YOUNG: usize = 256 << 20;
/// How many of those are looked at for each put there: the store is not held
/// from the others for long.
const AT_A_TIME: usize = 4;

/// A store of layer pictures several renderers keep theirs in: a picture one
/// of them made, the others find (Renderer::share_pictures).
#[derive(Clone)]
pub struct Pictures(Arc<Shared>, Decoded);

/// The pictures of picture layers as read from their files, found by every
/// renderer that shares them while any of them holds one: a large photograph
/// takes a fifth of a second to read, and was read once by each. By the
/// picture's fingerprint and the times files were read again.
#[derive(Clone, Default)]
pub(crate) struct Decoded(Arc<Mutex<HashMap<(u64, u64), std::sync::Weak<Still>>>>);

impl Decoded {
    pub fn get(&self, key: (u64, u64)) -> Option<Arc<Still>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).get(&key)?.upgrade()
    }

    pub fn put(&self, key: (u64, u64), picture: &Arc<Still>) {
        let mut held = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        held.retain(|_, p| p.strong_count() > 0);
        held.insert(key, Arc::downgrade(picture));
    }
}

impl Default for Pictures {
    fn default() -> Pictures {
        Pictures::new()
    }
}

impl Pictures {
    /// Within the budget one renderer alone keeps (rasterBudgetKiB).
    pub fn new() -> Pictures {
        let pictures = Pictures::within(budget());
        pictures.0.store().allowance = Some(Default::default());
        pictures
    }

    fn within(budget: usize) -> Pictures {
        Pictures(Shared::within(budget), Decoded::default())
    }

    pub(crate) fn decoded(&self) -> &Decoded {
        &self.1
    }

    /// Nothing more is drawn for now: what no other frame asked for is let go.
    pub fn tidy(&self) {
        for shared in self.0.both() {
            let mut store = shared.store();
            let keys: Vec<u64> = store.on_trial.iter().map(|a| a.1).collect();
            let gone: Vec<Arc<Still>> = keys.into_iter().filter_map(|key| store.take(key)).collect();
            // (Their memory given back once the others may use the store again.)
            drop(store);
            drop(gone);
        }
    }
}

impl Default for Rasters {
    fn default() -> Rasters {
        Rasters::new(budget())
    }
}

impl Store {
    fn new(budget: usize) -> Store {
        Store { kept: HashMap::new(), by_age: BTreeSet::new(), on_trial: BTreeSet::new(), trial_bytes: 0, bytes: 0, budget, allowance: None, young: YOUNG.max(budget / 4), frame: 0, claims: HashMap::new(), next: 0, memory: Default::default(), making: HashMap::new(), held: Held::default() }
    }

    /// The most the pictures may take together now.
    fn most(&mut self) -> usize {
        let (budget, held) = (self.budget, self.bytes);
        self.allowance.as_mut().map_or(budget, |a| a.of(budget, held))
    }

    fn take(&mut self, key: u64) -> Option<Arc<Still>> {
        let k = self.kept.remove(&key)?;
        self.by_age.remove(&(k.used, key));
        self.bytes -= k.picture.bytes();
        if let Some(tried) = k.tried {
            self.on_trial.remove(&(tried, key));
            self.trial_bytes -= k.picture.bytes();
        }
        if Arc::strong_count(&k.picture) > 1 {
            self.held.note(key, &k.picture);
        }
        Some(k.picture)
    }

    /// Those tried longest let go while they hold more than they may, no more
    /// than so many looked at: none of a frame being drawn, which is looked at
    /// again when the others have been.
    fn untried(&mut self, many: usize) -> Vec<Arc<Still>> {
        let mut gone = Vec::new();
        for _ in 0..many {
            if self.trial_bytes <= self.young {
                break;
            }
            let Some(&(tried, key)) = self.on_trial.first() else { break };
            let now = self.frame;
            match self.kept.get_mut(&key) {
                Some(k) if k.claims > 0 => {
                    k.tried = Some(now);
                    self.on_trial.remove(&(tried, key));
                    self.on_trial.insert((now, key));
                }
                _ => gone.extend(self.take(key)),
            }
        }
        gone
    }

    fn claim(&mut self, me: u64, key: u64, size: usize) {
        let claims = self.claims.entry(me).or_default();
        if claims.keys.insert(key) {
            claims.bytes += size;
            if let Some(k) = self.kept.get_mut(&key) {
                k.claims += 1;
            }
        }
    }

    /// What `me` has claimed is claimed by it no more.
    fn unclaim(&mut self, me: u64) {
        let Some(claims) = self.claims.get_mut(&me) else { return };
        claims.bytes = 0;
        for key in claims.keys.drain() {
            if let Some(k) = self.kept.get_mut(&key) {
                k.claims = k.claims.saturating_sub(1);
            }
        }
    }
}

impl Rasters {
    /// Another renderer's, kept where `shelf`'s are, whoever draws.
    pub fn beside(shelf: &Shelf) -> Rasters {
        Rasters { shelf: Shelf::of(shelf.store.clone()), home: None, hits: 0, made: 0 }
    }

    /// Whether they are kept where `shelf`'s are.
    pub fn is_beside(&self, shelf: &Shelf) -> bool {
        Arc::ptr_eq(&self.shelf.store, &shelf.store)
    }

    /// A renderer's beside others: one part in `parts` of the budget.
    pub fn part(parts: usize) -> Rasters {
        Rasters::new(budget() / parts.max(1))
    }

    pub fn new(budget: usize) -> Rasters {
        Rasters::kept_in(&Pictures::within(budget))
    }

    /// A renderer's, kept in `pictures` with those of the others there.
    pub fn kept_in(pictures: &Pictures) -> Rasters {
        Rasters { shelf: Shelf::of(pictures.0.clone()), home: Some(pictures.0.clone()), hits: 0, made: 0 }
    }

    /// Its pictures kept from now on with those of the others who draw as it does: `alone`,
    /// without the card, while others draw with it.
    pub fn draws(&mut self, alone: bool) {
        let Some(home) = &self.home else { return };
        let store = if alone { home.beside() } else { home };
        if !Arc::ptr_eq(store, &self.shelf.store) {
            let shelf = Shelf { lasting: self.shelf.lasting, at: self.shelf.at, ..Shelf::of(store.clone()) };
            std::mem::replace(&mut self.shelf, shelf).leave();
        }
    }

    pub fn shelf(&self) -> &Shelf {
        &self.shelf
    }

    /// Whether what is put there from now on is kept though no other frame asks
    /// for it: what a drag will want of the frame on screen.
    pub fn set_lasting(&mut self, on: bool) {
        self.shelf.lasting = on;
    }

    /// A new frame begins, for the one of the Main at `at`: nothing of the budget
    /// claimed by it yet.
    pub fn begin_frame(&mut self, at: f64) {
        self.shelf.at = at.to_bits();
        let mut store = self.shelf.store();
        store.frame += 1;
        store.unclaim(self.shelf.me);
        store.memory.go_on();
    }

    pub fn get(&mut self, key: u64) -> Option<Arc<Still>> {
        let picture = self.shelf.get(key)?;
        self.hits += 1;
        Some(picture)
    }

    /// Whether there was room to keep it.
    pub fn put(&mut self, key: u64, picture: Arc<Still>) -> bool {
        self.made += 1;
        self.shelf.put(key, picture)
    }

    /// Every picture let go (clearRenderCaches), the others' too where they
    /// are kept with this one's.
    pub fn clear(&mut self) {
        for shared in self.home.as_ref().unwrap_or(&self.shelf.store).both() {
            let mut store = shared.store();
            store.kept.clear();
            store.by_age.clear();
            store.on_trial.clear();
            store.trial_bytes = 0;
            store.bytes = 0;
            store.claims.clear();
            store.held = Held::default();
            store.memory = Default::default();
        }
    }
}

impl Shelf {
    /// A hold on `store` by one more renderer.
    fn of(store: Arc<Shared>) -> Shelf {
        let me = {
            let mut store = store.store();
            store.next += 1;
            store.next
        };
        Shelf { store, me, lasting: false, at: 0 }
    }

    /// The renderer keeps nothing there any more: its claims let go.
    fn leave(&self) {
        let mut store = self.store();
        store.unclaim(self.me);
        store.claims.remove(&self.me);
    }

    fn store(&self) -> std::sync::MutexGuard<'_, Store> {
        self.store.store()
    }

    /// The picture under `key`, waited for where another renderer is making it
    /// now -- a heavy one is made once, however many draw it at once -- or the
    /// making of it, which the others wait for until it is dropped. None where
    /// it is to be made without a word: `given_up`, or no answer in a long time.
    pub fn get_or_make(&self, key: u64, given_up: &dyn Fn() -> bool) -> Result<Arc<Still>, Option<Making>> {
        self.found_or_making(key, given_up, || self.get(key))
    }

    /// The same of anything that is `found` once another has made it.
    pub fn found_or_making<T>(&self, key: u64, given_up: &dyn Fn() -> bool, found: impl Fn() -> Option<T>) -> Result<T, Option<Making>> {
        let me = std::thread::current().id();
        let began = std::time::Instant::now();
        loop {
            if let Some(it) = found() {
                return Ok(it);
            }
            let mut store = self.store();
            match store.making.get(&key) {
                None => {
                    store.making.insert(key, me);
                    return Err(Some(Making { shelf: self.clone(), key }));
                }
                // (Waiting for itself, it would wait for ever.)
                Some(&who) if who == me || given_up() || began.elapsed().as_secs() >= 30 => return Err(None),
                Some(_) => drop(self.store.1.wait_timeout(store, std::time::Duration::from_millis(20)).unwrap_or_else(PoisonError::into_inner)),
            }
        }
    }

    /// The bytes its pictures may take together.
    pub fn budget(&self) -> usize {
        self.store().budget
    }

    /// `f` with what is known besides the pictures.
    pub fn memory<T>(&self, f: impl FnOnce(&mut crate::follow::Memory) -> T) -> T {
        f(&mut self.store().memory)
    }

    pub fn get(&self, key: u64) -> Option<Arc<Still>> {
        let mut store = self.store();
        let store = &mut *store;
        let Some(kept) = store.kept.get(&key) else { return store.held.find(key) };
        if kept.picture.lost() {
            // The card was to make it and could not.
            store.take(key);
            return None;
        }
        let k = store.kept.get_mut(&key)?;
        let (picture, size) = (k.picture.clone(), k.picture.bytes());
        if k.used != store.frame {
            store.by_age.remove(&(k.used, key));
            store.by_age.insert((store.frame, key));
            k.used = store.frame;
        }
        if self.lasting || k.of != self.at {
            if let Some(tried) = k.tried.take() {
                store.on_trial.remove(&(tried, key));
                store.trial_bytes -= size;
            }
        }
        store.claim(self.me, key, size);
        Some(picture)
    }

    /// Whether there was room to keep it. (Where there is none it is found all the same for
    /// as long as somebody holds it.)
    pub fn put(&self, key: u64, picture: Arc<Still>) -> bool {
        let me = self.me;
        let size = picture.bytes();
        // (Their memory given back once the others may use the store again.)
        let mut gone = Vec::new();
        let mut store = self.store();
        let store = &mut *store;
        let most = store.most();
        if store.claims.get(&me).map_or(0, |c| c.bytes) + size > most {
            store.held.note(key, &picture);
            return false;
        }
        // Room made from the pictures used longest ago, never from those a
        // frame being drawn uses; none let go where that is not enough.
        if store.bytes + size > most {
            let mut left = store.bytes + size - most;
            let mut going = Vec::new();
            for &(_, key) in &store.by_age {
                if left == 0 {
                    break;
                }
                if let Some(k) = store.kept.get(&key).filter(|k| k.claims == 0) {
                    left = left.saturating_sub(k.picture.bytes());
                    going.push(key);
                }
            }
            // (Where memory ran low, what can be let go is, though it is not enough.)
            if left == 0 || most < store.budget {
                gone.extend(going.into_iter().filter_map(|key| store.take(key)));
            }
            if left > 0 {
                store.held.note(key, &picture);
                return false;
            }
        }
        let used = store.frame;
        let (lasts, claims) = store.kept.get(&key).map_or((false, 0), |k| (k.tried.is_none() || k.of != self.at, k.claims));
        gone.extend(store.take(key));
        let tried = (!lasts && !self.lasting).then_some(used);
        store.kept.insert(key, Kept { picture, used, of: self.at, tried, claims });
        store.by_age.insert((used, key));
        store.bytes += size;
        store.claim(me, key, size);
        if tried.is_some() {
            store.on_trial.insert((used, key));
            store.trial_bytes += size;
            gone.extend(store.untried(AT_A_TIME));
        }
        true
    }
}

impl Drop for Rasters {
    /// Its claims let go with it.
    fn drop(&mut self) {
        self.shelf.leave();
    }
}

/// rasterBudgetKiB: an eighth of the machine's memory, never less than
/// 128 MiB nor more than 1.5 GiB.
fn budget() -> usize {
    let physical = crate::machine::memory();
    let eighth = if physical == 0 { 1 << 30 } else { physical / 8 };
    eighth.clamp(128 << 20, 1536 << 20) as usize
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kept_within_the_budget() {
        let picture = |n: u32| Arc::new(Still::from(tiny_skia::Pixmap::new(n, n).unwrap()));
        // Room for two of 32 x 32 (4 KiB each).
        let mut r = Rasters::new(9000);
        r.begin_frame(1.0);
        r.put(1, picture(32));
        r.put(2, picture(32));
        assert!(r.get(1).is_some() && r.get(2).is_some());
        // The frame claims both: a third is not kept in their place.
        r.put(3, picture(32));
        assert!(r.get(3).is_none() && r.get(1).is_some());
        // The next frame uses 2 and adds 3: 1 goes.
        r.begin_frame(2.0);
        assert!(r.get(2).is_some());
        r.put(3, picture(32));
        assert!(r.get(3).is_some() && r.get(2).is_some() && r.get(1).is_none());
    }

    /// What there is no room for, or no more, is found while somebody holds it.
    #[test]
    fn what_is_held_is_found() {
        let picture = |n: u32| Arc::new(Still::from(tiny_skia::Pixmap::new(n, n).unwrap()));
        let mut r = Rasters::new(9000);
        r.begin_frame(1.0);
        let all: Vec<Arc<Still>> = (0..3).map(|_| picture(32)).collect();
        let kept: Vec<bool> = all.iter().zip(1..).map(|(p, key)| r.put(key, p.clone())).collect();
        assert_eq!(kept, [true, true, false]);
        assert!((1..=3).all(|key| r.get(key).is_some_and(|p| Arc::ptr_eq(&p, &all[key as usize - 1]))));
        // One made room for by letting go of the first.
        r.begin_frame(2.0);
        assert!(r.get(2).is_some() && r.put(4, picture(32)) && r.get(1).is_some_and(|p| Arc::ptr_eq(&p, &all[0])));
        // The first and the third are nobody's then.
        drop(all);
        assert!(r.get(1).is_none() && r.get(3).is_none() && r.get(2).is_some() && r.get(4).is_some());
        // (No more is known of those that are gone than of those that are held.)
        let held: Vec<Arc<Still>> = (0..40).map(|_| picture(32)).collect();
        for key in 100..1100 {
            r.put(key, if key % 25 == 0 { held[(key / 25 - 4) as usize].clone() } else { picture(32) });
        }
        assert!(r.shelf.store().held.by_key.len() <= 128);
        assert!((100..1100).step_by(25).all(|key| r.get(key).is_some()));
    }

    /// The one used longest ago goes first, however often the others were asked
    /// for since; what no letting go makes room for lets none go.
    #[test]
    fn the_oldest_goes_first() {
        let picture = |n: u32| Arc::new(Still::from(tiny_skia::Pixmap::new(n, n).unwrap()));
        let mut r = Rasters::new(5 * 4096 + 100);
        for key in 1..=5 {
            r.begin_frame(3.0);
            r.put(key, picture(32));
        }
        for key in [1, 3, 1, 4] {
            r.begin_frame(4.0);
            assert!(r.get(key).is_some() && r.get(key).is_some());
        }
        let held = |r: &Rasters| {
            let store = r.shelf.store();
            let mut by_age: Vec<u64> = store.by_age.iter().map(|k| k.1).collect();
            assert!(store.by_age.iter().all(|(used, key)| store.kept[key].used == *used), "each once, at its age");
            assert_eq!(store.bytes, store.kept.values().map(|k| k.picture.bytes()).sum::<usize>());
            assert_eq!(by_age.len(), store.kept.len());
            by_age.sort_unstable();
            by_age
        };
        r.begin_frame(5.0);
        r.put(6, picture(32));
        assert_eq!(held(&r), [1, 3, 4, 5, 6]);
        // One put again in its own place; one as large as two of them.
        r.put(6, picture(32));
        r.begin_frame(6.0);
        r.put(7, picture(45));
        assert_eq!(held(&r), [1, 4, 6, 7]);
        // Too large with what the frame uses already.
        assert!(r.get(1).is_some() && r.get(4).is_some());
        r.put(8, picture(50));
        assert_eq!(held(&r), [1, 4, 6, 7]);
    }

    /// Of what no other frame of the Main asked for only so much is kept, however
    /// much room there is: the oldest goes, but none of a frame being drawn. What
    /// another asked for stays, and what the viewer has a use for.
    #[test]
    fn what_is_never_asked_for_again_goes() {
        let picture = || Arc::new(Still::from(tiny_skia::Pixmap::new(32, 32).unwrap()));
        let shared = Pictures::within(1 << 30);
        shared.0 .0.lock().unwrap().young = 3 * 4096;
        let (mut lane, mut other, mut viewer) = (Rasters::kept_in(&shared), Rasters::kept_in(&shared), Rasters::kept_in(&shared));
        viewer.set_lasting(true);
        viewer.begin_frame(5.0);
        viewer.put(1, picture());
        lane.begin_frame(7.0);
        lane.put(2, picture());
        lane.put(3, picture());
        lane.put(4, picture());
        lane.begin_frame(7.0);
        // Again by a frame at the same place of the Main; and by one elsewhere.
        assert!(lane.get(3).is_some());
        other.begin_frame(8.0);
        assert!(other.get(2).is_some());
        for key in 10..13 {
            other.put(key, picture());
        }
        let held = || {
            let store = shared.0 .0.lock().unwrap();
            let mut keys: Vec<u64> = store.kept.keys().copied().collect();
            keys.sort_unstable();
            let tried: usize = store.kept.values().filter(|k| k.tried.is_some()).map(|k| k.picture.bytes()).sum();
            assert_eq!((store.trial_bytes, store.on_trial.len() * 4096), (tried, tried));
            assert_eq!((store.bytes, store.by_age.len()), (keys.len() * 4096, keys.len()));
            keys
        };
        assert_eq!(held(), [1, 2, 3, 10, 11, 12], "4 went for them; 3 is of the frame the lane draws");
        lane.begin_frame(9.0);
        lane.put(13, picture());
        assert_eq!(held(), [1, 2, 10, 11, 12, 13]);
        shared.tidy();
        assert_eq!(held(), [1, 2]);
        assert!(lane.get(2).is_some() && viewer.get(1).is_some());
    }

    /// Kept together, a picture one renderer made is found by the other; one
    /// renderer's frame does not push out what the other's is using.
    /// Those who draw without the card while others draw with it find what each of them made,
    /// and nothing of the others'; whoever goes over leaves no claim behind, and all there
    /// is is let go at once.
    #[test]
    fn who_draws_alone_keeps_his_own() {
        let picture = || Arc::new(Still::from(tiny_skia::Pixmap::new(32, 32).unwrap()));
        let pictures = Pictures::within(1 << 20);
        let [mut a, mut b, mut c] = [(); 3].map(|()| Rasters::kept_in(&pictures));
        a.begin_frame(0.0);
        assert!(a.put(1, picture()));
        for r in [&mut b, &mut c] {
            r.draws(true);
            r.begin_frame(0.0);
            assert!(r.get(1).is_none(), "made by who has the card");
        }
        assert!(b.put(2, picture()) && c.get(2).is_some() && a.get(2).is_none());
        // One of a's helpers stays where a's are, whoever draws.
        let mut helper = Rasters::beside(a.shelf());
        helper.draws(true);
        assert!(helper.is_beside(a.shelf()) && helper.get(1).is_some());
        // Back with the others: found again, and what it had there is claimed no more.
        let claims = |of: &Shared| of.store().claims.values().map(|c| c.bytes).sum::<usize>();
        let there = pictures.0.beside().clone();
        assert_eq!(claims(&there), 2 * 4096);
        b.draws(false);
        assert!(claims(&there) == 4096 && b.get(1).is_some() && b.get(2).is_none());
        assert_eq!(there.store().budget, pictures.0.store().budget / 2);
        a.clear();
        assert!(b.get(1).is_none() && c.get(2).is_none());
    }

    #[test]
    fn renderers_find_each_others_pictures() {
        let picture = |n: u32| Arc::new(Still::from(tiny_skia::Pixmap::new(n, n).unwrap()));
        let shared = Pictures::within(9000);
        let (mut a, mut b) = (Rasters::kept_in(&shared), Rasters::kept_in(&shared));
        a.begin_frame(7.0);
        b.begin_frame(8.0);
        a.put(1, picture(32));
        assert!(b.get(1).is_some(), "made by one, found by the other");
        b.put(2, picture(32));
        // a's next frame wants room for a third: not 1 nor 2, both claimed by
        // b's frame still being drawn.
        a.begin_frame(9.0);
        a.put(3, picture(32));
        assert!(b.get(1).is_some() && b.get(2).is_some() && a.get(3).is_none());
        // b's frame done and the next begun without them: room is made.
        b.begin_frame(10.0);
        a.put(3, picture(32));
        assert!(a.get(3).is_some());
        drop(b);
        assert_eq!(shared.0 .0.lock().unwrap().claims.len(), 1, "a renderer let go, its claims go with it");
    }

    /// Letters animated by In keys: the keys changed -- the first one's
    /// handle pulled up, as making it fast in the Graph Editor does -- the
    /// frame is drawn anew, not taken from the picture kept for the old keys.
    /// Frame 22 is past the last key, so In itself reads 100 either way;
    /// only the later letters, a delay behind, tell the curves apart. (The
    /// key read the curves by how many keys they had, so such a frame seen
    /// before the change came back as it was: letters out of step, a glitch
    /// while playing.)
    #[test]
    fn animated_letters_are_drawn_again_when_their_keys_change() {
        use wavy_core::keyframes::Point;
        use wavy_core::project::{Json, Scene};
        // (Not named `l`: the field test reads `l.<field>` in this file as the
        // key's.)
        let mut words = Layer::new();
        words.kind = "text".into();
        words.text = "Wavy".into();
        words.font = "Arial".into();
        words.font_size = 80.0;
        words.duration = 60.0;
        words.p[slot::POSITION_X].base = 160.0;
        words.p[slot::POSITION_Y].base = 90.0;
        words.character_animation.insert("enabled", Json::Bool(true));
        words.p[slot::STRENGTH_IN].keys.edit(|list| {
            wavy_core::keys::set(list, 0.0, 0.0);
            wavy_core::keys::set(list, 20.0, 100.0);
        });
        let scene = Scene { width: 320, height: 180, fps: 30, frames: 60, layers: vec![Arc::new(words)], ..Scene::default() };
        let mut kept = crate::Renderer::new();
        let before = kept.render(&scene, 22.0, 320, 180);
        if before.pixels().iter().all(|p| p.alpha() == 0) {
            return; // no face to draw letters with here
        }
        let mut fast = scene.clone();
        Arc::make_mut(&mut fast.layers[0]).p[slot::STRENGTH_IN].keys.edit(|list| {
            wavy_core::keys::set_segment(&mut list.keys_mut()[0], 20.0, 100.0, Point { x: 0.0, y: 88.8 }, Point { x: 0.0, y: 100.0 });
        });
        let again = kept.render(&fast, 22.0, 320, 180);
        let fresh = crate::Renderer::new().render(&fast, 22.0, 320, 180);
        assert!(before.data() != fresh.data(), "the new keys show another frame 22");
        assert!(again.data() == fresh.data(), "drawn anew, not the picture kept for the old keys");
    }

}

#[cfg(test)]
mod field_tests {
    /// The fields of a layer that do not change the picture its effects are
    /// run over -- what places it, times it, names it, or is the panels' own
    /// -- or that are named in the key another way.
    const NOT_IN_THE_PICTURE: &[&str] = &[
        // Where and how it is laid, after its picture is made.
        "parent_id", "group_id", "structure_id", "shares_main_view", "group_fitted", "group_box", "parent_bind", "parent_bind_3d",
        "parent_bind_3d_general", "three_d", "separate_position", "separate_scale", "separate_anchor", "separate_rotation", "motion_blur",
        "lock_scale", "scale_ratio", "transform_filter", "also_shown", "blend_mode", "track_matte_id", "track_matte_inverted", "main_x",
        "main_y", "main_z", "main_scale_locked", "additional_transforms", "visible", "isolated",
        // The Repeater lays the one picture again and again.
        "repeater_enabled", "repeater_copies", "repeater_offset", "repeater_position_x", "repeater_position_y", "repeater_position_z",
        "repeater_scale", "repeater_rotation", "repeater_spiral", "repeater_rows", "repeater_row_x", "repeater_row_y", "repeater_row_z",
        // Which of its moments each copy shows is the frame the key is made at.
        "repeater_time_offset", "repeater_row_time_offset", "repeater_time_loop", "repeater_only", "late", "aside",
        // The camera's and the lights', worked after the pictures are laid.
        "lens_focal_length", "dof_enabled", "dof_focus_distance", "dof_f_stop", "dof_blur_level", "dof_follow_id", "fog_enabled",
        "fog_start", "fog_end", "fog_amount", "fog_color", "light_kind", "light_falloff", "accepts_lights", "light_shadows",
        "casts_shadows",
        // Which of its moments is drawn: the frame the key is made at. (What an
        // effect hears is told by where it begins, `begins`.)
        "start", "duration", "source_duration_ms", "source_offset_ms", "pending_video_duration", "time_remap", "frame_blend",
        // Its names, and what the panels keep of it.
        "id", "name", "label_color", "named_by_hand", "locked", "audio_enabled", "expanded", "group_expanded", "transform_expanded",
        "effects_expanded", "text_animation_expanded", "masks_expanded", "folded_text_animations", "contents_expanded",
        "path_expanded", "extrude_expanded", "particles_expanded", "light_expanded", "surface_expanded", "tracks",
        // Named in the key another way: a picture layer's picture by its
        // fingerprint (picture_identity), particles never kept.
        "picture", "particles",
    ];

    /// Every field of a layer is either worked into the key its picture is
    /// kept by (`l.<field>` in this file) or named above as not changing that
    /// picture. A field added to Layer must go in one or the other: left out
    /// of both, a picture kept from before a change would be shown after it,
    /// and the speed the kept pictures give would cost a wrong frame.
    #[test]
    fn every_layer_field_is_in_the_key_or_named_as_not_in_the_picture() {
        let model = include_str!("../../wavy_core/src/project/model.rs");
        let keys = include_str!("keys.rs");
        let body = model.split("pub struct Layer {").nth(1).and_then(|b| b.split("\n}").next()).expect("Layer");
        let in_key = |field: &str| {
            let at = format!("l.{field}");
            keys.match_indices(&at).any(|(i, _)| !keys[i + at.len()..].starts_with(|c: char| c.is_ascii_alphanumeric() || c == '_'))
        };
        let mut fields = 0;
        let mut unplaced = Vec::new();
        for line in body.lines() {
            let Some(rest) = line.trim().strip_prefix("pub ") else { continue };
            let Some(field) = rest.split(':').next().filter(|f| !f.is_empty() && f.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')) else { continue };
            fields += 1;
            if !in_key(field) && !NOT_IN_THE_PICTURE.contains(&field) {
                unplaced.push(field);
            }
        }
        assert!(fields > 100, "Layer's fields were not found ({fields})");
        assert!(unplaced.is_empty(), "work these into raster_key, or name them in NOT_IN_THE_PICTURE: {unplaced:?}");
        // Nothing named as left out that the key does use, or that is gone.
        for field in NOT_IN_THE_PICTURE {
            assert!(!in_key(field), "{field} is in the key and named as not in the picture");
            assert!(body.contains(&format!("pub {field}:")), "{field} is no field of Layer now");
        }
    }
}
