//! Sway's pins and the Pin tool (src/sway_pins.cpp, the viewer's Pin tool
//! and the Sway panel; the effect itself is the Sway pack, wavy_core::sway).
//!
//! A click on the chosen layer's picture puts a pin, which holds; a click on
//! a pin chooses it (Shift or Ctrl for more) and a drag poses the chosen
//! ones -- a key at this frame, as After Effects' Puppet Pin tool keys --
//! or, with Alt, moves where they rest; a drag from an empty place is a box
//! that chooses. Apply Sway makes the chosen pins one strand, in the order
//! they were put down (its first is its root), Hold makes them hold, Flip
//! Strand turns a strand round, Delete takes them away; Auto Pins finds them
//! by itself on every selected layer. The pins are kept with the layer as
//! the effect's "pins" data, which it reads every frame.

use std::collections::{BTreeMap, BTreeSet};
use std::hash::{BuildHasher, Hasher};
use std::sync::{Arc, Mutex};

use eframe::egui::{self, Align2, Color32, FontId, Pos2, RichText, Shape, Stroke, Vec2};
use wavy_core::project::frame::Frames;
use wavy_core::project::{Json, Layer, Object, Scene, Wtf8};
use wavy_core::sway::chain::{Physics, Wind};
use wavy_core::sway::pins::{PinKey, StoredPin};
use wavy_core::sway::strands::{Motion, Pin, PoseKey as StrandPose, Poses, Strands, STYLE_PHYSICS};
use wavy_core::sway::vec::Vec2 as V2;
use wavy_render::packs::{self, PackEffect};
use wavy_render::raster::Rect;

use crate::app::State;
use crate::preview::Tool;
use crate::theme;

/// The effect's id (swayEffectId).
pub const EFFECT: &str = "Sway";

/// A pose of a pin (SwayPinKey): where it was dragged to at a moment of the
/// layer (seconds from its start), as an offset from where it rests in
/// fractions of the layer's box; held until the next key, or straight on.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PoseKey {
    pub seconds: f64,
    pub offset: (f64, f64),
    pub hold: bool,
}

/// A pin (SwayPin): where it is, in fractions of the layer's box from its
/// top left; its strand (0 holds; pins sharing a number sway together, root
/// first); its poses, in time order.
#[derive(Clone, Debug, PartialEq)]
pub struct SwayPin {
    pub at: (f64, f64),
    pub strand: i32,
    pub keys: Vec<PoseKey>,
}

/// A number below `n`, different every time asked.
fn random_below(n: u32) -> u32 {
    let mut h = std::collections::hash_map::RandomState::new().build_hasher();
    h.write_u64(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos() as u64));
    (h.finish() % u64::from(n.max(1))) as u32
}

/// swayTakesLayer: a layer with a picture of its own.
pub fn takes_layer(l: &Layer) -> bool {
    !matches!(l.kind.as_bytes(), b"camera" | b"light" | b"empty" | b"audio") && !l.is_structure()
}

/// layerHasSway: on the layer, seen or not.
pub fn has_sway(l: &Layer) -> bool {
    l.applied_effects.bool_or(EFFECT, false)
}

/// A 3D model with springs, which feel the same wind as Sway.
fn springy(l: &Layer) -> bool {
    l.kind == "model" && !wavy_render::model::model_mesh(&l.path.to_str()).rig.spring_joints.is_empty()
}

/// The Wind is copied from Sway, or from a 3D model's springs.
fn blows(l: &Layer) -> bool {
    has_sway(l) || springy(l)
}

/// applySway: Sway on the layer at its defaults, first in its chain (a
/// shadow follows the hair, not the other way round), with a Seed of its own.
pub fn apply_sway(l: &mut Layer, seed: u32) {
    let mut settings = l.surface_effects.get(EFFECT).and_then(Json::as_object).cloned().unwrap_or_else(Object::new);
    if settings.get("seed").is_none() {
        settings.insert("seed", Json::Integer(i64::from(seed % 10000)));
    }
    l.surface_effects.insert(EFFECT, Json::Object(settings));
    l.applied_effects.insert(EFFECT, Json::Bool(true));
    l.hidden_effects.remove(EFFECT);
    if !l.effect_order.iter().any(|v| matches!(v, Json::String(t) if t.to_str() == EFFECT)) {
        let mut order = vec![Json::String(Wtf8::from(EFFECT))];
        order.append(&mut l.effect_order);
        l.effect_order = order;
    }
}

/// layerSwayPins.
pub fn layer_pins(l: &Layer) -> Vec<SwayPin> {
    let Some(Json::String(t)) = l.surface_effects.get(EFFECT).and_then(Json::as_object).and_then(|o| o.get("pins")) else { return Vec::new() };
    let Some(stored) = wavy_core::sway::pins::decode(&wavy_render::base64(t.as_bytes())) else { return Vec::new() };
    stored
        .into_iter()
        .map(|p| SwayPin {
            at: (f64::from(p.x), f64::from(p.y)),
            strand: i32::from(p.strand),
            keys: p.keys.iter().map(|k| PoseKey { seconds: f64::from(k.seconds), offset: (f64::from(k.dx), f64::from(k.dy)), hold: k.flags & 1 != 0 }).collect(),
        })
        .collect()
}

/// setLayerSwayPins: none takes the data away (Sway then finds its own).
pub fn set_layer_pins(l: &mut Layer, pins: &[SwayPin]) {
    let stored: Vec<StoredPin> = pins
        .iter()
        .map(|p| StoredPin {
            x: p.at.0 as f32,
            y: p.at.1 as f32,
            strand: p.strand.clamp(0, 65535) as u16,
            flags: 0,
            keys: p.keys.iter().map(|k| PinKey { seconds: k.seconds as f32, dx: k.offset.0 as f32, dy: k.offset.1 as f32, flags: u16::from(k.hold) }).collect(),
        })
        .collect();
    crate::effects::set_pack_data(l, EFFECT, "pins", &wavy_core::sway::pins::encode(&stored));
}

/// The pins as the effect's own code takes them, in the layer's pixels.
fn strand_pins(pins: &[SwayPin], size: (f64, f64)) -> Vec<Pin> {
    pins.iter().map(|p| Pin { at: V2::new(p.at.0 * size.0, p.at.1 * size.1), strand: p.strand, reserved: 0 }).collect()
}

/// The strands of a layer's pins, kept: Physics keeps what its chains have
/// worked out with them, and the viewer asks where the pins are on every paint
/// and every move of the pointer (keptStrands).
fn kept_strands(pins: &[SwayPin], size: (f64, f64)) -> Arc<Strands> {
    type Entry = (u64, u64, Arc<Strands>);
    static KEPT: Mutex<(Vec<Entry>, u64)> = Mutex::new((Vec::new(), 0));
    let mix = |h: u64, bytes: &[u8]| bytes.iter().fold(h, |h, &b| (h ^ u64::from(b)).wrapping_mul(1_099_511_628_211));
    let mut key = mix(mix(1_469_598_103_934_665_603, &size.0.to_le_bytes()), &size.1.to_le_bytes());
    for p in pins {
        key = mix(mix(mix(key, &p.at.0.to_le_bytes()), &p.at.1.to_le_bytes()), &p.strand.to_le_bytes());
    }
    let mut kept = KEPT.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    kept.1 += 1;
    let clock = kept.1;
    if let Some(entry) = kept.0.iter_mut().find(|e| e.0 == key) {
        entry.1 = clock;
        return entry.2.clone();
    }
    let made = Arc::new(Strands::build(&strand_pins(pins, size)));
    if kept.0.len() >= 48 {
        if let Some(oldest) = (0..kept.0.len()).min_by_key(|&i| kept.0[i].1) {
            kept.0.remove(oldest);
        }
    }
    kept.0.push((key, clock, made.clone()));
    made
}

/// What Sway's sliders say (plugins/sway/sway_values.h).
struct Settings {
    motion: Motion,
    seed: u32,
    hold: bool,
    /// The side the strand Sway finds hangs from: 0 top, 1 bottom, 2 left, 3 right.
    root: i64,
}

/// Whether, at these values, the effect leaves the picture as it is, poses
/// aside (restsAt). Physics moves with the wind alone, Distance 0 or not.
fn rests_at(s: &Settings) -> bool {
    if s.hold {
        return true;
    }
    let still = s.motion.distance < 1e-6;
    if s.motion.style == STYLE_PHYSICS {
        return still && s.motion.wind.strength * s.motion.physics.wind_response <= 1e-6;
    }
    still
}

fn settings_of(v: &[f32]) -> Settings {
    let value = |index: usize, fallback: f32| f64::from(v.get(index).copied().unwrap_or(fallback));
    let whole = |index: usize, fallback: f32| value(index, fallback).round() as i64;
    let held = |index: usize, fallback: f32, lo: f64, hi: f64| value(index, fallback).clamp(lo, hi);
    // Physics and Wind, declared after all Sway had before.
    let physics = Physics {
        stiffness: held(14, 45.0, 0.0, 100.0),
        bounce: held(15, 55.0, 0.0, 100.0),
        drag: held(16, 30.0, 0.0, 100.0),
        tip: held(17, 50.0, 0.0, 100.0),
        stretch: held(18, 0.0, 0.0, 100.0),
        wind_response: held(19, 100.0, 0.0, 300.0),
    };
    let wind = Wind {
        strength: held(20, 20.0, 0.0, 100.0),
        direction: value(21, 0.0),
        gusts: held(22, 50.0, 0.0, 100.0),
        turbulence: held(23, 35.0, 0.0, 100.0),
        speed: held(24, 0.6, 0.02, 10.0),
        steady: held(25, 30.0, 0.0, 100.0),
        seed: whole(26, 7.0).clamp(0, 99999) as u32,
        delay: held(27, 0.0, -60.0, 60.0),
        ..Wind::default()
    };
    let motion = Motion {
        distance: value(0, 30.0).clamp(0.0, 4000.0),
        speed: value(1, 0.5).clamp(0.0, 20.0),
        pin_delay: value(2, 0.12).clamp(0.0, 5.0),
        style: whole(3, 0.0).clamp(0, 3) as i32,
        direction: value(4, 0.0),
        follow: value(5, 30.0).clamp(0.0, 100.0),
        random: value(6, 30.0).clamp(0.0, 100.0),
        vary: value(7, 35.0).clamp(0.0, 100.0),
        offset: value(8, 0.0).clamp(-3600.0, 3600.0),
        loop_seconds: value(12, 0.0).clamp(0.0, 3600.0),
        physics,
        wind,
        ..Motion::default()
    };
    Settings { motion, seed: whole(9, 0.0).clamp(0, 99999) as u32, hold: value(13, 0.0) > 0.5, root: whole(11, 0.0).clamp(0, 3) }
}

/// layerSeed: a layer's own randomness, the same at every size it is drawn at.
fn layer_seed(seed: u32, w: f64, h: f64) -> u32 {
    let size = [(w + 0.507_812_5).floor() as i64, (h + 0.507_812_5).floor() as i64];
    let mut x = 0x9E37_79B9_7F4A_7C15u64;
    for b in size.iter().flat_map(|s| s.to_le_bytes()) {
        x = (x ^ u64::from(b)).wrapping_mul(1_099_511_628_211);
    }
    ((x ^ (x >> 32)) as u32).wrapping_mul(2_654_435_761).wrapping_add(seed.wrapping_mul(40503)).wrapping_add(1)
}

/// swayPinOffsetAt: where a pin's keys put it at `seconds`, as an offset
/// from where it rests -- through the effect's own reading of keys.
pub fn offset_at(pin: &SwayPin, seconds: f64) -> (f64, f64) {
    if pin.keys.is_empty() {
        return (0.0, 0.0);
    }
    let keys: Vec<PinKey> = pin.keys.iter().map(|k| PinKey { seconds: k.seconds as f32, dx: k.offset.0 as f32, dy: k.offset.1 as f32, flags: u16::from(k.hold) }).collect();
    wavy_core::sway::pins::offset_at(&keys, seconds).map_or((0.0, 0.0), |(dx, dy)| (f64::from(dx), f64::from(dy)))
}

/// swayPinKeyAt: its key within `slack` of `seconds`.
pub fn key_at(pin: &SwayPin, seconds: f64, slack: f64) -> Option<usize> {
    pin.keys.iter().position(|k| (k.seconds - seconds).abs() <= slack)
}

/// setSwayPinKey: a key at `seconds` putting the pin at `offset`; one
/// already there is moved.
pub fn set_key(pin: &mut SwayPin, seconds: f64, offset: (f64, f64), slack: f64) {
    if let Some(at) = key_at(pin, seconds, slack) {
        pin.keys[at].offset = offset;
        return;
    }
    let place = pin.keys.partition_point(|k| k.seconds < seconds);
    pin.keys.insert(place, PoseKey { seconds, offset, hold: false });
}

/// swayRestPlace: the place at rest of a point of the picture seen at `at`
/// while the pins are at `now`, carried back by what the pins near it moved.
pub fn rest_place(pins: &[SwayPin], now: &[(f64, f64)], at: (f64, f64), size: (f64, f64)) -> (f64, f64) {
    if pins.is_empty() || now.len() != pins.len() {
        return at;
    }
    let (mut moved, mut total) = ((0.0, 0.0), 0.0);
    for (p, n) in pins.iter().zip(now) {
        let (dx, dy) = ((n.0 - at.0) * size.0, (n.1 - at.1) * size.1);
        let weight = 1.0 / (dx * dx + dy * dy + 1.0);
        moved.0 += (n.0 - p.at.0) * weight;
        moved.1 += (n.1 - p.at.1) * weight;
        total += weight;
    }
    if total > 0.0 {
        (at.0 - moved.0 / total, at.1 - moved.1 / total)
    } else {
        at
    }
}

/// Whether the chosen pins are exactly one whole strand.
fn whole_strand(pins: &[SwayPin], chosen: &BTreeSet<usize>) -> bool {
    let (mut strand, mut count) = (-1, 0);
    for (i, p) in pins.iter().enumerate() {
        if !chosen.contains(&i) {
            continue;
        }
        if p.strand <= 0 || (strand >= 0 && p.strand != strand) {
            return false;
        }
        strand = p.strand;
        count += 1;
    }
    strand >= 0 && pins.iter().filter(|p| p.strand == strand).count() == count
}

/// swayPinsJoined: the chosen pins made one strand of their own, in the
/// order they were put down (already one whole strand, left as they are).
pub fn joined(mut pins: Vec<SwayPin>, chosen: &BTreeSet<usize>) -> Vec<SwayPin> {
    if !(0..pins.len()).any(|i| chosen.contains(&i)) || whole_strand(&pins, chosen) {
        return pins;
    }
    // The lowest number no other pin has.
    let taken: BTreeSet<i32> = pins.iter().enumerate().filter(|(i, p)| !chosen.contains(i) && p.strand > 0).map(|(_, p)| p.strand).collect();
    let mut number = 1;
    while taken.contains(&number) {
        number += 1;
    }
    for (i, p) in pins.iter_mut().enumerate() {
        if chosen.contains(&i) {
            p.strand = number;
        }
    }
    pins
}

/// swayPinsHeld.
pub fn held(mut pins: Vec<SwayPin>, chosen: &BTreeSet<usize>) -> Vec<SwayPin> {
    for (i, p) in pins.iter_mut().enumerate() {
        if chosen.contains(&i) {
            p.strand = 0;
        }
    }
    pins
}

/// swayPinsWithout: the chosen pins taken away; nothing chosen after.
pub fn without(pins: &[SwayPin], chosen: &mut BTreeSet<usize>) -> Vec<SwayPin> {
    let kept = pins.iter().enumerate().filter(|(i, _)| !chosen.contains(i)).map(|(_, p)| p.clone()).collect();
    chosen.clear();
    kept
}

/// swayStrandsReversed: every strand a chosen pin is in turned round, its
/// tip its root; what is chosen follows the pins to their new places.
pub fn reversed(mut pins: Vec<SwayPin>, chosen: &mut BTreeSet<usize>) -> Vec<SwayPin> {
    let strands: BTreeSet<i32> = pins.iter().enumerate().filter(|(i, p)| chosen.contains(i) && p.strand > 0).map(|(_, p)| p.strand).collect();
    let mut moved = chosen.clone();
    for strand in strands {
        let places: Vec<usize> = (0..pins.len()).filter(|&i| pins[i].strand == strand).collect();
        let before = pins.clone();
        for (k, &from) in places.iter().enumerate() {
            let to = places[places.len() - 1 - k];
            pins[to] = before[from].clone();
            if chosen.contains(&from) {
                moved.insert(to);
            } else {
                moved.remove(&to);
            }
        }
    }
    *chosen = moved;
    pins
}

/// swayPinOrders: each pin's place in its strand (0 first), None holding.
pub fn orders(pins: &[SwayPin]) -> Vec<Option<usize>> {
    let mut next: BTreeMap<i32, usize> = BTreeMap::new();
    pins.iter()
        .map(|p| {
            (p.strand > 0).then(|| {
                let n = next.entry(p.strand).or_insert(0);
                *n += 1;
                *n - 1
            })
        })
        .collect()
}

/// swayPinsStill: each pin that stays where it is (it holds, or roots its
/// strand), as the effect decides it.
pub fn still(pins: &[SwayPin], size: (f64, f64)) -> Vec<bool> {
    let strands = Strands::build(&strand_pins(pins, size));
    (0..pins.len()).map(|i| strands.stays(i as i32)).collect()
}

/// swayPinDescription: what a pin is, for the tip beside it.
pub fn description(pins: &[SwayPin], index: usize, size: (f64, f64)) -> String {
    let Some(p) = pins.get(index) else { return String::new() };
    if p.strand <= 0 {
        return format!("Pin {}: holds the picture still", index + 1);
    }
    let order = orders(pins)[index].unwrap_or(0);
    let stays = still(pins, size)[index];
    let count = pins.iter().filter(|q| q.strand == p.strand).count();
    format!("Strand {}, pin {} of {count}: {}", p.strand, order + 1, if stays { "its root, stays" } else { "sways" })
}

/// layerSwayPinsNow: where the layer's pins are at Main frame `frame` --
/// carried by the effect, posed by their keys -- in fractions of its box.
pub fn pins_now(s: &Scene, li: usize, frame: f64, b: Rect) -> Vec<(f64, f64)> {
    let l = &s.layers[li];
    let pins = layer_pins(l);
    let mut places: Vec<(f64, f64)> = pins.iter().map(|p| p.at).collect();
    let all = packs::program_packs(None);
    let Some(e) = all.effect(EFFECT) else { return places };
    if pins.is_empty() || !has_sway(l) || l.hidden_effects.bool_or(EFFECT, false) {
        return places;
    }
    let t = frame - l.start;
    let seconds = t / f64::from(s.fps.max(1));
    let posed = |places: Vec<(f64, f64)>| -> Vec<(f64, f64)> {
        places
            .iter()
            .zip(&pins)
            .map(|(p, pin)| {
                let o = offset_at(pin, seconds);
                (p.0 + o.0, p.1 + o.1)
            })
            .collect()
    };
    let settings = settings_of(&packs::values(l, e, &Frames::new(s), li, t));
    // As the effect decides it: under Physics a posed root swings its strand
    // even with no Distance and no wind.
    let physics = settings.motion.style == STYLE_PHYSICS;
    let keyed = pins.iter().any(|p| !p.keys.is_empty());
    let sway_on = !settings.hold && (!rests_at(&settings) || (physics && keyed));
    if !sway_on || !(b.w > 0.0 && b.h > 0.0) {
        return posed(places);
    }
    let strands = kept_strands(&pins, (b.w, b.h));
    if strands.swaying() == 0 {
        return posed(places);
    }
    let mut motion = settings.motion;
    motion.seed = layer_seed(settings.seed, b.w, b.h);
    // Every pose over time, in the layer's pixels: they carry Physics' roots.
    let poses = (physics && keyed).then(|| Poses {
        pins: pins
            .iter()
            .map(|p| {
                p.keys
                    .iter()
                    .map(|k| StrandPose {
                        seconds: f64::from(k.seconds as f32),
                        offset: V2::new(f64::from(k.offset.0 as f32) * b.w, f64::from(k.offset.1 as f32) * b.h),
                        hold: k.hold,
                    })
                    .collect()
            })
            .collect(),
    });
    let mut now = Vec::new();
    strands.pins_posed(&motion, seconds, &mut now, poses.as_ref());
    for (p, n) in places.iter_mut().zip(&now) {
        *p = (n.x / b.w, n.y / b.h);
    }
    posed(places)
}

/// layerSwayPinPaths: where the pins `which` go in the Main from a second
/// before `frame` to a second after it, a point a frame, and how many of the
/// points are before `frame`. The box is the one at `frame`.
pub fn pin_paths(s: &Scene, li: usize, frame: f64, b: Rect, which: &[usize]) -> (Vec<Vec<(f64, f64)>>, usize) {
    let l = &s.layers[li];
    let mut paths = vec![Vec::new(); which.len()];
    if which.is_empty() || !(frame >= l.start && frame < l.start + l.duration) {
        return (paths, 0);
    }
    let fps = s.fps.max(1);
    let (first, end) = (l.start.max(0.0), (l.start + l.duration).min(f64::from(s.frames.max(1))));
    let (mut before, mut after) = (0, 0);
    while before < fps && frame - f64::from(before + 1) >= first {
        before += 1;
    }
    while after < fps && frame + f64::from(after + 1) < end {
        after += 1;
    }
    let frames = Frames::new(s);
    for k in -before..=after {
        let at = frame + f64::from(k);
        let places = pins_now(s, li, at, b);
        for (path, &pin) in paths.iter_mut().zip(which) {
            if let Some(&place) = places.get(pin) {
                path.push(pin_to_main(&frames, li, at, b, place));
            }
        }
    }
    (paths, before as usize)
}

/// layerSwayStrandLength: how long the layer's longest strand is, in its
/// pixels; for one with none of its own, the one Sway finds, which runs down
/// the picture from its root side nearly all the way.
pub fn strand_length(s: &mut State, li: usize) -> f64 {
    let frame = s.scene.frame;
    let scene = s.scene.clone();
    let b = s.renderer_ready().effect_box(&scene, li, frame);
    if !(b.w > 0.0 && b.h > 0.0) {
        return 0.0;
    }
    let l = &scene.layers[li];
    let pins = layer_pins(l);
    if !pins.is_empty() {
        let longest = kept_strands(&pins, (b.w, b.h)).longest();
        if longest > 0.0 {
            return longest;
        }
    }
    let all = packs::program_packs(None);
    let root = match all.effect(EFFECT) {
        Some(e) if has_sway(l) => settings_of(&packs::values(l, e, &Frames::new(&scene), li, 0.0)).root,
        _ => 0,
    };
    (if root == 2 || root == 3 { b.w } else { b.h }) * 0.9
}

/// swayPinToComposition.
fn pin_to_main(frames: &Frames, li: usize, frame: f64, b: Rect, pin: (f64, f64)) -> (f64, f64) {
    frames.world_transform(li, frame).map(b.x + pin.0 * b.w, b.y + pin.1 * b.h)
}

/// compositionToSwayPin.
fn main_to_pin(frames: &Frames, li: usize, frame: f64, b: Rect, at: (f64, f64)) -> Option<(f64, f64)> {
    if !(b.w > 0.0 && b.h > 0.0) {
        return None;
    }
    let back = wavy_core::edit::inverse_affine(&frames.world_transform(li, frame))?;
    let (x, y) = back.map(at.0, at.1);
    let pin = ((x - b.x) / b.w, (y - b.y) / b.h);
    (pin.0.is_finite() && pin.1.is_finite()).then_some(pin)
}

/// The Pin tool's state: the chosen pins and whose, the one pointed at, and
/// a press under way.
#[derive(Default)]
pub struct Pinning {
    pub chosen: BTreeSet<usize>,
    pub layer: Wtf8,
    pub hover: Option<usize>,
    press: Option<Pressing>,
    /// The Sway panel shown.
    pub shown: bool,
    /// The person's own presets (sway/presets), read once.
    presets: Option<Vec<(String, Object)>>,
    preset: usize,
    /// The pin the right-click menu was opened on.
    menu_pin: Option<usize>,
    /// The motion paths shown, and what they were worked out for.
    paths: Option<(PathsFor, Vec<Vec<(f64, f64)>>, usize)>,
}

/// The Main's revision, the layer, the frame and the pins of motion paths.
type PathsFor = (u64, Wtf8, u64, Vec<usize>);

struct Pressing {
    at: Pos2,
    last: Pos2,
    pointer: Pos2,
    drag_pin: Option<usize>,
    moved: bool,
    add_on_click: bool,
    boxing: bool,
    box_adds: bool,
    rest: bool,
}

/// swayLayer: the chosen layer, when the Pin tool can work on it now.
pub fn pin_layer(s: &State) -> Option<usize> {
    let li = s.chosen.filter(|&i| i < s.scene.layers.len())?;
    let l = &s.scene.layers[li];
    if l.group_id != s.group || !takes_layer(l) || l.locked || packs::program_packs(None).effect(EFFECT).is_none() {
        return None;
    }
    let t = s.scene.frame - l.start;
    (t >= 0.0 && t < l.duration).then_some(li)
}

/// What the pins of the layer are drawn and found by: its box, and where
/// each pin is on the screen now.
fn screens(s: &mut State, li: usize, to_screen: &dyn Fn(f64, f64) -> Pos2) -> (Rect, Vec<Pos2>) {
    let frame = s.scene.frame;
    let scene = s.scene.clone();
    let b = s.renderer_ready().effect_box(&scene, li, frame);
    let frames = Frames::new(&scene);
    let places = pins_now(&scene, li, frame, b);
    (b, places.iter().map(|&p| pin_to_main(&frames, li, frame, b, p)).map(|(x, y)| to_screen(x, y)).collect())
}

/// swayPinAt: the pin within nine pixels of the pointer, the nearest.
fn pin_at(screens: &[Pos2], pointer: Pos2) -> Option<usize> {
    let mut best = 9.0;
    let mut found = None;
    for (i, p) in screens.iter().enumerate() {
        let d = p.distance(pointer);
        if d <= best {
            best = d;
            found = Some(i);
        }
    }
    found
}

/// swayPinUnder: the pin a point of the viewer would be, at rest.
fn pin_under(s: &mut State, li: usize, at: (f64, f64)) -> Option<((f64, f64), Rect)> {
    let frame = s.scene.frame;
    let scene = s.scene.clone();
    let b = s.renderer_ready().effect_box(&scene, li, frame);
    let pin = main_to_pin(&Frames::new(&scene), li, frame, b, at)?;
    let pins = layer_pins(&scene.layers[li]);
    Some((rest_place(&pins, &pins_now(&scene, li, frame, b), pin, (b.w, b.h)), b))
}

/// swayPinOnPicture: whether the layer's picture is at a pin's place, near
/// enough to be clicked on -- by its pixels for a picture, by its box else.
fn on_picture(s: &mut State, li: usize, pin: (f64, f64)) -> bool {
    if !((0.0..=1.0).contains(&pin.0) && (0.0..=1.0).contains(&pin.1)) {
        return false;
    }
    let l = s.scene.layers[li].clone();
    if l.kind != "image" || wavy_render::raster::has_main_transform(&l) {
        return true;
    }
    let Some(picture) = s.renderer_ready().layer_picture(&l) else { return true };
    let (w, h) = (i64::from(picture.width()), i64::from(picture.height()));
    let (cx, cy) = ((pin.0 * w as f64) as i64, (pin.1 * h as f64) as i64);
    let reach = (w.max(h) / 160).max(4);
    let step = (reach / 3).max(1);
    let mut dy = -reach;
    while dy <= reach {
        let mut dx = -reach;
        while dx <= reach {
            let (x, y) = (cx + dx, cy + dy);
            if x >= 0 && y >= 0 && x < w && y < h && picture.pixel(x as u32, y as u32).is_some_and(|p| p.alpha() > 10) {
                return true;
            }
            dx += step;
        }
        dy += step;
    }
    false
}

/// The front-most layer of the Main (or group) whose picture is under a
/// point, None for none (swayLayerUnder).
pub(crate) fn layer_under(s: &mut State, at: (f64, f64)) -> Option<usize> {
    let frame = s.scene.frame;
    let scene = s.scene.clone();
    let order: Vec<usize> = s.renderer_ready().draw_order(&scene, frame);
    for li in order.into_iter().rev() {
        let l = &s.scene.layers[li];
        let t = frame - l.start;
        if l.group_id != s.group || !l.visible || l.locked || t < 0.0 || t >= l.duration || !takes_layer(l) {
            continue;
        }
        let scene = s.scene.clone();
        let b = s.renderer_ready().effect_box(&scene, li, frame);
        if let Some(pin) = main_to_pin(&Frames::new(&scene), li, frame, b, at) {
            if on_picture(s, li, pin) {
                return Some(li);
            }
        }
    }
    None
}

/// The pins chosen, for the layer being worked on (none for another).
fn chosen_for(s: &mut State, li: usize) -> BTreeSet<usize> {
    if s.sway.layer != s.scene.layers[li].id {
        s.sway.chosen.clear();
        s.sway.layer = s.scene.layers[li].id.clone();
    }
    s.sway.chosen.clone()
}

/// swayPress.
pub fn press(s: &mut State, p: Pos2, at: (f64, f64), modifiers: egui::Modifiers, to_screen: &dyn Fn(f64, f64) -> Pos2) {
    let more = modifiers.shift || modifiers.command;
    s.sway.press = Some(Pressing { at: p, last: p, pointer: p, drag_pin: None, moved: false, add_on_click: false, boxing: false, box_adds: more, rest: modifiers.alt });
    if let Some(li) = pin_layer(s) {
        chosen_for(s, li);
        let (_, screens) = screens(s, li, to_screen);
        if let Some(hit) = pin_at(&screens, p) {
            if more {
                if !s.sway.chosen.remove(&hit) {
                    s.sway.chosen.insert(hit);
                }
            } else if !s.sway.chosen.contains(&hit) {
                s.sway.chosen = BTreeSet::from([hit]);
            }
            if s.sway.chosen.contains(&hit) {
                if let Some(press) = s.sway.press.as_mut() {
                    press.drag_pin = Some(hit);
                }
            }
            return;
        }
        if let Some((pin, _)) = pin_under(s, li, at) {
            if on_picture(s, li, pin) {
                // A pin goes here if the button comes up where it went down.
                if let Some(press) = s.sway.press.as_mut() {
                    press.add_on_click = true;
                }
                return;
            }
        }
    }
    // Beside the chosen layer's picture, on another's: that layer chosen.
    if let Some(under) = layer_under(s, at).filter(|&u| Some(u) != s.chosen) {
        s.sway.press = None;
        s.chosen = Some(under);
        s.picked = BTreeSet::from([under]);
        s.sway.chosen.clear();
        s.sway.layer = s.scene.layers[under].id.clone();
        return;
    }
    if !more {
        s.sway.chosen.clear();
    }
}

/// swayMove, with the button down.
pub fn drag(s: &mut State, p: Pos2, to_main: &dyn Fn(Pos2) -> (f64, f64)) {
    let Some(press) = s.sway.press.as_mut() else { return };
    press.pointer = p;
    let Some(pin) = press.drag_pin else {
        if !press.boxing && p.distance(press.at) >= 4.0 {
            press.boxing = true;
        }
        return;
    };
    if !press.moved && p.distance(press.at) < 3.0 {
        return;
    }
    let (last, rest) = (press.last, press.rest);
    let Some(li) = pin_layer(s) else { return };
    let frame = s.scene.frame;
    let scene = s.scene.clone();
    let b = s.renderer_ready().effect_box(&scene, li, frame);
    let frames = Frames::new(&scene);
    let (Some(from), Some(to)) = (main_to_pin(&frames, li, frame, b, to_main(last)), main_to_pin(&frames, li, frame, b, to_main(p))) else { return };
    if let Some(press) = s.sway.press.as_mut() {
        if !press.moved {
            s.history.checkpoint(&s.scene);
            press.moved = true;
        }
        press.last = p;
    }
    let _ = pin;
    let chosen = s.sway.chosen.clone();
    let fps = f64::from(s.scene.fps.max(1));
    let l = Arc::make_mut(&mut s.scene.layers[li]);
    let mut pins = layer_pins(l);
    if rest {
        // Alt: where they rest moved, the picture not posed.
        for &i in &chosen {
            if let Some(p) = pins.get_mut(i) {
                p.at = ((p.at.0 + to.0 - from.0).clamp(-0.5, 1.5), (p.at.1 + to.1 - from.1).clamp(-0.5, 1.5));
            }
        }
    } else {
        // Posed, as After Effects' Puppet Pin tool poses: a key at this frame.
        let seconds = (frame - l.start) / fps;
        let slack = 0.5 / fps;
        for &i in &chosen {
            if let Some(p) = pins.get_mut(i) {
                let o = offset_at(p, seconds);
                set_key(p, seconds, (o.0 + to.0 - from.0, o.1 + to.1 - from.1), slack);
            }
        }
    }
    set_layer_pins(l, &pins);
    s.dirty = true;
    s.changes += 1;
}

/// swayRelease.
pub fn release(s: &mut State, to_main: &dyn Fn(Pos2) -> (f64, f64), to_screen: &dyn Fn(f64, f64) -> Pos2) {
    let Some(press) = s.sway.press.take() else { return };
    let li = pin_layer(s);
    if press.drag_pin.is_some() {
        if press.moved {
            s.drop_unchanged_step();
        }
        return;
    }
    if press.boxing {
        if let Some(li) = li {
            let r = egui::Rect::from_two_pos(press.at, press.pointer);
            let (_, screens) = screens(s, li, to_screen);
            let inside: BTreeSet<usize> = screens.iter().enumerate().filter(|(_, p)| r.contains(**p)).map(|(i, _)| i).collect();
            s.sway.chosen = if press.box_adds { s.sway.chosen.union(&inside).copied().collect() } else { inside };
            s.sway.layer = s.scene.layers[li].id.clone();
        }
        return;
    }
    let Some(li) = li.filter(|_| press.add_on_click) else { return };
    let Some((pin, _)) = pin_under(s, li, to_main(press.at)) else { return };
    if layer_pins(&s.scene.layers[li]).len() >= 512 {
        s.status = "A layer takes 512 pins at most.".into();
        return;
    }
    let count = s.change(|scene| {
        let l = Arc::make_mut(&mut scene.layers[li]);
        if !has_sway(l) {
            apply_sway(l, random_below(10000));
        }
        let mut pins = layer_pins(l);
        pins.push(SwayPin { at: pin, strand: 0, keys: Vec::new() });
        set_layer_pins(l, &pins);
        pins.len()
    });
    s.sway.chosen = BTreeSet::from([count - 1]);
    s.sway.layer = s.scene.layers[li].id.clone();
}

/// The pointer over the viewer with no button down: the pin under it, and
/// what it is.
pub fn hover(s: &mut State, p: Option<Pos2>, to_screen: &dyn Fn(f64, f64) -> Pos2) -> Option<String> {
    let li = pin_layer(s)?;
    let (b, screens) = screens(s, li, to_screen);
    s.sway.hover = p.and_then(|p| pin_at(&screens, p));
    let i = s.sway.hover?;
    Some(description(&layer_pins(&s.scene.layers[li]), i, (b.w, b.h)))
}

/// swaySelectStrand: every pin of a pin's strand (the pin alone, holding).
fn select_strand(s: &mut State, li: usize, pin: usize) {
    let pins = layer_pins(&s.scene.layers[li]);
    let Some(strand) = pins.get(pin).map(|p| p.strand) else { return };
    s.sway.chosen = (0..pins.len()).filter(|&i| i == pin || (strand > 0 && pins[i].strand == strand)).collect();
    s.sway.layer = s.scene.layers[li].id.clone();
}

/// A double-click with the Pin tool: the pin's whole strand chosen.
pub fn double_click(s: &mut State, p: Pos2, to_screen: &dyn Fn(f64, f64) -> Pos2) {
    let Some(li) = pin_layer(s) else { return };
    let (_, screens) = screens(s, li, to_screen);
    if let Some(pin) = pin_at(&screens, p) {
        select_strand(s, li, pin);
    }
}

/// The Pin tool's right-click: the pin under the pointer chosen first, when it
/// was not (swayContextMenu).
pub fn right_press(s: &mut State, p: Pos2, to_screen: &dyn Fn(f64, f64) -> Pos2) {
    s.sway.menu_pin = None;
    let Some(li) = pin_layer(s) else { return };
    chosen_for(s, li);
    let (_, screens) = screens(s, li, to_screen);
    let hit = pin_at(&screens, p);
    if let Some(pin) = hit.filter(|pin| !s.sway.chosen.contains(pin)) {
        s.sway.chosen = BTreeSet::from([pin]);
    }
    s.sway.menu_pin = hit;
}

/// What the Sway panel's buttons do, on the pin under the pointer or on the
/// pins chosen.
pub fn menu(ui: &mut egui::Ui, s: &mut State) {
    let Some(li) = pin_layer(s) else { return };
    let any = !chosen_for(s, li).is_empty();
    let count = layer_pins(&s.scene.layers[li]).len();
    let item = |ui: &mut egui::Ui, text: &str, enabled: bool| {
        let clicked = ui.add_enabled(enabled, egui::Button::new(text)).clicked();
        if clicked {
            ui.close();
        }
        clicked
    };
    let mut what = None;
    if item(ui, "Apply Sway", any) {
        what = Some(Action::Apply);
    }
    if item(ui, "Hold", any) {
        what = Some(Action::Hold);
    }
    if item(ui, "Flip Strand", any) {
        what = Some(Action::Flip);
    }
    ui.separator();
    if item(ui, "Select Strand", s.sway.menu_pin.is_some()) {
        if let Some(pin) = s.sway.menu_pin {
            select_strand(s, li, pin);
        }
    }
    if item(ui, "Select All Pins", count > 0) {
        what = Some(Action::ChooseAll);
    }
    if item(ui, "Deselect", any) {
        what = Some(Action::ChooseNone);
    }
    ui.separator();
    if item(ui, "Delete Pins", any) {
        what = Some(Action::Remove);
    }
    if let Some(what) = what {
        act(s, what);
    }
}

/// Delete (or Backspace) and Esc, before the window's shortcuts see them:
/// Delete would take the layer away. Whether the key was the tool's.
pub fn keys(ctx: &egui::Context, s: &mut State) -> bool {
    if s.viewer.tool != Tool::Pin || ctx.egui_wants_keyboard_input() {
        return false;
    }
    let Some(li) = pin_layer(s) else { return false };
    let chosen = chosen_for(s, li);
    let count = layer_pins(&s.scene.layers[li]).len();
    let delete = count > 0 && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Delete) || i.consume_key(egui::Modifiers::NONE, egui::Key::Backspace));
    if delete {
        act(s, Action::Remove);
        return true;
    }
    if !chosen.is_empty() && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
        act(s, Action::ChooseNone);
        return true;
    }
    false
}

/// What the Sway panel's buttons do to the chosen pins (swayDo).
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Apply,
    Hold,
    Flip,
    Remove,
    ChooseAll,
    ChooseNone,
}

pub fn act(s: &mut State, what: Action) -> bool {
    let Some(li) = pin_layer(s) else {
        s.status = if packs::program_packs(None).effect(EFFECT).is_some() { "Select a layer first.".into() } else { "The Sway effect (Wavy-Sway.wfx) is not in the effects folder.".into() };
        return false;
    };
    let mut chosen = chosen_for(s, li);
    let before = layer_pins(&s.scene.layers[li]);
    if matches!(what, Action::ChooseAll | Action::ChooseNone) {
        s.sway.chosen = if what == Action::ChooseAll { (0..before.len()).collect() } else { BTreeSet::new() };
        return true;
    }
    if chosen.is_empty() {
        s.status = "Choose pins first: with the Pin Tool click one in the viewer, Shift-click for more, or drag a box round them.".into();
        return false;
    }
    let after = match what {
        Action::Apply => joined(before.clone(), &chosen),
        Action::Hold => held(before.clone(), &chosen),
        Action::Remove => without(&before, &mut chosen),
        _ => reversed(before.clone(), &mut chosen),
    };
    let same = after.len() == before.len() && after.iter().zip(&before).all(|(a, b)| a.at == b.at && a.strand == b.strand);
    if same {
        s.status = match what {
            Action::Apply => "The chosen pins already sway as one strand.",
            Action::Hold => "The chosen pins already hold.",
            _ => "Nothing to turn round: the chosen pins are in no strand.",
        }
        .into();
        return false;
    }
    s.change(|scene| set_layer_pins(Arc::make_mut(&mut scene.layers[li]), &after));
    s.sway.chosen = chosen;
    match what {
        Action::Apply => s.status = "The chosen pins sway as one strand, in the order they were put down. Space plays; the sliders are in Effect Setting.".into(),
        Action::Hold => s.status = "The chosen pins hold the picture still.".into(),
        _ => {}
    }
    true
}

/// swayFindPins (Auto Pins): Sway put on every selected layer that has it
/// not, and the pins it finds down the middle of each picture written onto
/// the layer, to be seen and moved; one step to undo.
pub fn find_pins(s: &mut State) {
    let all = packs::program_packs(None);
    let Some(e) = all.effect(EFFECT) else { return };
    let mut picked = s.picked.clone();
    picked.extend(s.chosen);
    let targets: Vec<usize> = picked
        .into_iter()
        .filter(|&i| i < s.scene.layers.len() && s.scene.layers[i].group_id == s.group && takes_layer(&s.scene.layers[i]) && !s.scene.layers[i].locked)
        .collect();
    if targets.is_empty() {
        s.status = "Select the layers to put pins on, then press Auto Pins.".into();
        return;
    }
    s.history.checkpoint(&s.scene);
    for &i in &targets {
        if !has_sway(&s.scene.layers[i]) {
            apply_sway(Arc::make_mut(&mut s.scene.layers[i]), random_below(10000));
        }
    }
    // The picture going into Sway on each, drawn from the Main (or the
    // group) the layers are seen in.
    let shown = if s.group.is_empty() { s.scene.clone() } else { wavy_core::edit::composition_scene(&s.scene, &s.group) };
    let frame = s.scene.frame;
    let mut found = 0;
    for &i in &targets {
        let id = s.scene.layers[i].id.clone();
        let Some(at) = shown.layers.iter().position(|l| l.id == id) else { continue };
        let (picture, note) = s.renderer_ready().effect_input(&shown, at, EFFECT, frame);
        let Some((pixels, w, h)) = picture else { continue };
        let owner = s.scene.layers[i].clone();
        let (result, reply) = packs::press(e, "placePins", &owner, &Frames::new(&s.scene), i, frame - owner.start, Some((&pixels, w, h)), &note);
        let Some((_, bytes)) = reply.changed.iter().find(|(id, _)| id == "pins").filter(|_| result == 0) else { continue };
        crate::effects::set_pack_data(Arc::make_mut(&mut s.scene.layers[i]), EFFECT, "pins", bytes);
        found += 1;
    }
    s.mark();
    s.sway.chosen.clear();
    let missed = targets.len() - found;
    s.status = format!(
        "Pins put on {found} layer{}{}. Choose pins and press Apply Sway or Hold in the Sway panel.",
        if found == 1 { "" } else { "s" },
        if missed > 0 { format!(" ({missed} had no picture at the playhead)") } else { String::new() }
    );
}

/// The layer's time at the playhead, in seconds, and a key's reach.
fn now_and_slack(s: &State, li: usize) -> (f64, f64) {
    let fps = f64::from(s.scene.fps.max(1));
    ((s.scene.frame - s.scene.layers[li].start) / fps, 0.5 / fps)
}

/// swayPoseStep: to the chosen pins' pose key before or after this frame
/// (every pin's with none chosen).
pub fn pose_step(s: &mut State, direction: i32) {
    let Some(li) = pin_layer(s) else { return };
    let pins = layer_pins(&s.scene.layers[li]);
    let (now, slack) = now_and_slack(s, li);
    let chosen = chosen_for(s, li);
    let mut best: Option<f64> = None;
    for (i, p) in pins.iter().enumerate() {
        if !chosen.is_empty() && !chosen.contains(&i) {
            continue;
        }
        for k in &p.keys {
            let fits = if direction < 0 { k.seconds < now - slack && best.is_none_or(|b| k.seconds > b) } else { k.seconds > now + slack && best.is_none_or(|b| k.seconds < b) };
            if fits {
                best = Some(k.seconds);
            }
        }
    }
    let Some(best) = best else {
        s.status = if direction < 0 { "No pose key before this frame." } else { "No pose key after this frame." }.into();
        return;
    };
    s.playing = None;
    let frame = (s.scene.layers[li].start + best * f64::from(s.scene.fps.max(1))).round().clamp(0.0, f64::from((s.scene.frames - 1).max(0)));
    s.go_to(frame);
}

/// swayPoseKey: the chosen pins keyed where they are, at this frame -- or,
/// keyed here every one of them, their keys here taken away.
pub fn pose_key(s: &mut State) {
    let Some(li) = pin_layer(s) else { return };
    let mut pins = layer_pins(&s.scene.layers[li]);
    let targets = chosen_for(s, li);
    if pins.is_empty() || targets.is_empty() {
        s.status = "Choose the pins to key first: click one, Shift for more.".into();
        return;
    }
    let (now, slack) = now_and_slack(s, li);
    let all_keyed = targets.iter().all(|&i| pins.get(i).is_none_or(|p| key_at(p, now, slack).is_some()));
    for &i in &targets {
        let Some(p) = pins.get_mut(i) else { continue };
        if all_keyed {
            if let Some(at) = key_at(p, now, slack) {
                p.keys.remove(at);
            }
        } else {
            let o = offset_at(p, now);
            set_key(p, now, o, slack);
        }
    }
    s.change(|scene| set_layer_pins(Arc::make_mut(&mut scene.layers[li]), &pins));
    s.status = if all_keyed { "The chosen pins' keys at this frame taken away." } else { "The chosen pins keyed where they are, at this frame." }.into();
}

/// swayPoseClear: every pose key off the chosen pins (every pin with none
/// chosen): they rest again.
pub fn pose_clear(s: &mut State) {
    let Some(li) = pin_layer(s) else { return };
    let mut pins = layer_pins(&s.scene.layers[li]);
    let chosen = chosen_for(s, li);
    let some = !chosen.is_empty();
    if !pins.iter().enumerate().any(|(i, p)| (!some || chosen.contains(&i)) && !p.keys.is_empty()) {
        s.status = "No pose keys to clear.".into();
        return;
    }
    for (i, p) in pins.iter_mut().enumerate() {
        if !some || chosen.contains(&i) {
            p.keys.clear();
        }
    }
    s.change(|scene| set_layer_pins(Arc::make_mut(&mut scene.layers[li]), &pins));
    s.status = if some { "The chosen pins rest again: their pose keys are gone." } else { "Every pin rests again: the pose keys are gone." }.into();
}

/// paintSwayPins, and the box being dragged and the tool's hint: drawn over
/// the viewer while the Pin tool is in hand.
pub fn draw(painter: &egui::Painter, s: &mut State, to_screen: &dyn Fn(f64, f64) -> Pos2, area: egui::Rect) {
    if s.viewer.tool != Tool::Pin {
        return;
    }
    let dot = "  \u{B7}  ";
    let hint;
    if let Some(li) = pin_layer(s) {
        let pins = layer_pins(&s.scene.layers[li]);
        let mut chosen = chosen_for(s, li);
        // An undo may have taken away pins that were chosen.
        chosen.retain(|&i| i < pins.len());
        s.sway.chosen = chosen.clone();
        if s.sway.hover.is_some_and(|h| h >= pins.len()) {
            s.sway.hover = None;
        }
        let (b, screens) = screens(s, li, to_screen);
        // Where the pins go, not while playing or while the pointer is down:
        // the picture shows it then.
        if !chosen.is_empty() && s.playing.is_none() && s.sway.press.is_none() {
            motion_paths(painter, s, li, b, &pins, &chosen, to_screen);
        }
        let (now, slack) = now_and_slack(s, li);
        let keyed_now: BTreeSet<usize> = pins.iter().enumerate().filter(|(_, p)| key_at(p, now, slack).is_some()).map(|(i, _)| i).collect();
        paint(painter, &pins, &screens, &still(&pins, (b.w, b.h)), &chosen, s.sway.hover, &keyed_now);
        if let Some(press) = s.sway.press.as_ref().filter(|p| p.boxing) {
            let r = egui::Rect::from_two_pos(press.at, press.pointer);
            painter.rect_filled(r, 0.0, Color32::from_white_alpha(24));
            painter.rect_stroke(r, 0.0, Stroke::new(1.0, Color32::from_white_alpha(200)), egui::StrokeKind::Inside);
        }
        hint = if !chosen.is_empty() {
            format!("drag: pose them, a key at this frame{dot}Alt+drag: move where they rest{dot}Sway panel: Apply Sway, Hold, Pose keys{dot}Esc: let go")
        } else if !pins.is_empty() {
            format!("Click a pin to choose it (Shift for more), or drag a box round several{dot}click the picture for another pin")
        } else if has_sway(&s.scene.layers[li]) {
            format!("This layer sways on pins it finds by itself{dot}Auto Pins in the Sway panel shows them{dot}click the picture to put your own")
        } else {
            format!("Click the picture to put pins{dot}or Auto Pins in the Sway panel")
        };
    } else {
        hint = if packs::program_packs(None).effect(EFFECT).is_some() {
            "Pin tool: click a layer to select it, then click its picture to put pins".into()
        } else {
            "Pin tool: the Sway effect (Wavy-Sway.wfx) is not in the effects folder".into()
        };
    }
    let font = FontId::proportional(11.0);
    let galley = painter.layout_no_wrap(hint, font, Color32::from_rgb(0xE6, 0xE6, 0xE6));
    let pill = egui::Rect::from_min_size(Pos2::new(area.left() + 12.0, area.bottom() - galley.size().y - 20.0), galley.size() + Vec2::new(16.0, 8.0));
    painter.rect_filled(pill, 5.0, Color32::from_rgba_unmultiplied(16, 18, 24, 200));
    painter.galley(pill.min + Vec2::new(8.0, 4.0), galley, Color32::WHITE);
}

/// The motion paths of the chosen pins and the rest of their strands, from a
/// second before this frame to a second after it, a dot a frame, fainter
/// behind the playhead.
fn motion_paths(painter: &egui::Painter, s: &mut State, li: usize, b: Rect, pins: &[SwayPin], chosen: &BTreeSet<usize>, to_screen: &dyn Fn(f64, f64) -> Pos2) {
    let strands: BTreeSet<i32> = chosen.iter().filter_map(|&i| pins.get(i)).map(|p| p.strand).filter(|&n| n > 0).collect();
    let which: Vec<usize> = (0..pins.len()).filter(|i| chosen.contains(i) || strands.contains(&pins[*i].strand)).collect();
    let wanted: PathsFor = (s.changes, s.scene.layers[li].id.clone(), s.scene.frame.to_bits(), which);
    if s.sway.paths.as_ref().is_none_or(|kept| kept.0 != wanted) {
        let scene = s.scene.clone();
        let (paths, now) = pin_paths(&scene, li, scene.frame, b, &wanted.3);
        s.sway.paths = Some((wanted, paths, now));
    }
    let Some((_, paths, now)) = &s.sway.paths else { return };
    let teal = |alpha: u8| Color32::from_rgba_unmultiplied(160, 245, 220, alpha);
    for path in paths {
        let path: Vec<Pos2> = path.iter().map(|&(x, y)| to_screen(x, y)).collect();
        let extent = egui::Rect::from_points(&path);
        if path.len() < 2 || extent.width() + extent.height() < 1.5 {
            continue;
        }
        painter.add(Shape::line(path.clone(), Stroke::new(2.6, Color32::from_black_alpha(110))));
        let here = (*now).min(path.len() - 1);
        for (from, to, alpha) in [(0, here, 100), (here, path.len() - 1, 210)] {
            if to > from {
                painter.add(Shape::line(path[from..=to].to_vec(), Stroke::new(1.1, teal(alpha))));
            }
        }
        // A dot a frame, as far apart as the pin goes in one: close where it
        // is slow.
        let mut last = Pos2::new(1e9, 1e9);
        for (k, &at) in path.iter().enumerate() {
            if at.distance(last) >= 3.0 {
                last = at;
                painter.circle_filled(at, 1.4, teal(if k < *now { 100 } else { 230 }));
            }
        }
    }
}

/// paintSwayPins: a line down each strand, a square for a pin that stays, a
/// round one with its number for one that sways, a ring on the chosen ones,
/// a diamond beside one keyed at this frame and a dot beside one posed.
fn paint(painter: &egui::Painter, pins: &[SwayPin], screens: &[Pos2], still: &[bool], chosen: &BTreeSet<usize>, hovered: Option<usize>, keyed_now: &BTreeSet<usize>) {
    if pins.is_empty() || screens.len() != pins.len() {
        return;
    }
    let (holds, sways, dark) = (Color32::from_rgb(0xFF, 0xD2, 0x4A), Color32::from_rgb(0x00, 0xD4, 0xA0), Color32::from_black_alpha(150));
    let orders = orders(pins);
    let mut strands: BTreeMap<i32, Vec<Pos2>> = BTreeMap::new();
    for (p, &c) in pins.iter().zip(screens) {
        if p.strand > 0 {
            strands.entry(p.strand).or_default().push(c);
        }
    }
    for line in strands.values().filter(|l| l.len() >= 2) {
        painter.add(Shape::line(line.clone(), Stroke::new(3.2, dark)));
        painter.add(Shape::line(line.clone(), Stroke::new(1.4, sways)));
    }
    for (i, (p, &c)) in pins.iter().zip(screens).enumerate() {
        let in_strand = p.strand > 0;
        let stays = still.get(i).copied().unwrap_or(!in_strand);
        let colour = if in_strand { sways } else { holds };
        if chosen.contains(&i) || hovered == Some(i) {
            painter.circle_stroke(c, 9.5, Stroke::new(3.4, dark));
            painter.circle_stroke(c, 9.5, Stroke::new(1.6, if chosen.contains(&i) { Color32::WHITE } else { Color32::from_white_alpha(150) }));
        }
        if stays {
            let r = egui::Rect::from_center_size(c, Vec2::splat(9.0));
            painter.rect_filled(r, 0.0, colour);
            painter.rect_stroke(r, 0.0, Stroke::new(1.2, dark), egui::StrokeKind::Middle);
        } else {
            painter.circle(c, 5.0, colour, Stroke::new(1.2, dark));
        }
        if keyed_now.contains(&i) || !p.keys.is_empty() {
            let mark = c + Vec2::new(-8.0, -8.0);
            let key = Color32::from_rgb(0xFF, 0xC9, 0x4D);
            if keyed_now.contains(&i) {
                let points = vec![mark + Vec2::new(0.0, -4.0), mark + Vec2::new(4.0, 0.0), mark + Vec2::new(0.0, 4.0), mark + Vec2::new(-4.0, 0.0)];
                painter.add(Shape::convex_polygon(points, key, Stroke::new(1.2, dark)));
            } else {
                painter.circle(mark, 2.2, key, Stroke::new(1.2, dark));
            }
        }
        if let Some(order) = orders[i] {
            let at = c + Vec2::new(8.0, -7.0);
            let number = (order + 1).to_string();
            let font = FontId::proportional(10.0);
            for shift in [Vec2::new(1.0, 0.0), Vec2::new(-1.0, 0.0), Vec2::new(0.0, 1.0), Vec2::new(0.0, -1.0)] {
                painter.text(at + shift, Align2::LEFT_BOTTOM, &number, font.clone(), dark);
            }
            painter.text(at, Align2::LEFT_BOTTOM, &number, font, Color32::WHITE);
        }
    }
}

// ---- the Sway panel -----------------------------------------------------------------

/// Wavy-Flo's presets, then the person's own (sway/presets).
fn presets(s: &mut State) -> Vec<(String, Object)> {
    let mut all = Vec::new();
    for (name, values) in [
        ("Gentle Hair", [18.0, 0.45, 0.12, 35.0, 30.0, 0.0]),
        ("Ribbon", [28.0, 0.7, 0.08, 50.0, 45.0, 2.0]),
        ("Tail", [40.0, 0.35, 0.18, 25.0, 15.0, 0.0]),
        ("Breeze", [12.0, 0.9, 0.05, 15.0, 70.0, 0.0]),
    ] {
        let mut o = Object::new();
        for (key, v) in ["distance", "speed", "pinDelay", "follow", "random", "style"].iter().zip(values) {
            o.insert(key, Json::Double(v));
        }
        all.push((name.to_string(), o));
    }
    // Wavy-Puppet's chain presets: how the chain feels, and how far its root
    // rocks as an angle ("rock", degrees) -- given to each layer as the
    // Distance that angle carries its longest strand's tip. They leave the
    // layer's Wind as it is.
    for (name, values) in [
        ("Physics: Hair", [4.0, 0.5, 40.0, 45.0, 50.0, 35.0, 50.0, 0.0, 100.0]),
        ("Physics: Long Hair", [5.0, 0.4, 45.0, 32.0, 50.0, 42.0, 60.0, 0.0, 120.0]),
        ("Physics: Bangs", [2.5, 0.6, 40.0, 62.0, 45.0, 30.0, 40.0, 0.0, 70.0]),
        ("Physics: Ribbon", [7.0, 0.55, 55.0, 26.0, 65.0, 25.0, 72.0, 0.0, 170.0]),
        ("Physics: Cloth Hem", [3.0, 0.45, 35.0, 50.0, 35.0, 55.0, 40.0, 0.0, 90.0]),
        ("Physics: Tail", [12.0, 0.35, 30.0, 38.0, 50.0, 20.0, 55.0, 0.0, 30.0]),
        ("Physics: Antenna Hair", [4.0, 0.9, 30.0, 70.0, 82.0, 10.0, 50.0, 0.0, 60.0]),
        ("Physics: Jelly", [2.0, 0.8, 20.0, 55.0, 90.0, 5.0, 20.0, 10.0, 20.0]),
        ("Physics: Leaf", [6.0, 0.5, 50.0, 45.0, 55.0, 35.0, 50.0, 0.0, 140.0]),
    ] {
        let mut o = Object::new();
        o.insert("style", Json::Double(3.0));
        for (key, v) in ["rock", "speed", "random", "stiffness", "bounce", "drag", "tip", "stretch", "windResponse"].iter().zip(values) {
            o.insert(key, Json::Double(v));
        }
        all.push((name.to_string(), o));
    }
    if s.sway.presets.is_none() {
        let own = match wavy_script::settings::app_get("sway", "presets") {
            wavy_script::V::Str(t) => {
                let doc = wavy_core::json::parse(t.to_string().as_bytes());
                match Json::read(&doc, doc.root()) {
                    Json::Object(o) => o.members().iter().filter_map(|m| m.value.as_object().map(|v| (m.key.to_string(), v.clone()))).collect(),
                    _ => Vec::new(),
                }
            }
            _ => Vec::new(),
        };
        s.sway.presets = Some(own);
    }
    all.extend(s.sway.presets.clone().unwrap_or_default());
    all
}

/// The slider of Sway named `id` on the layer as Effect Controls shows it.
fn value_of(s: &State, li: usize, e: &PackEffect, id: &str) -> f64 {
    let initial = packs::parameters(&e.api)
        .iter()
        .find(|p| !p.id.is_null() && unsafe { std::ffi::CStr::from_ptr(p.id) }.to_bytes() == id.as_bytes())
        .map_or(0.0, |p| f64::from(p.initial));
    crate::effects::shown_setting(s, li, EFFECT, id, initial)
}

/// setSway: settings given to a layer -- Sway put on first where it has
/// none -- a key at the playhead where a setting is animated.
fn give(l: &mut Layer, values: &Object, t: f64) {
    if !has_sway(l) {
        apply_sway(l, random_below(10000));
    }
    let mut settings = l.surface_effects.get(EFFECT).and_then(Json::as_object).cloned().unwrap_or_else(Object::new);
    for m in values.members() {
        let key = m.key.to_string();
        let curve = l.find_extra(&crate::effects::curve_id(EFFECT, &key));
        match (curve, &m.value) {
            (Some(c), Json::Double(_) | Json::Integer(_)) => {
                let v = m.value.to_double(0.0);
                if let Some(p) = l.at_mut(c) {
                    p.keys.edit(|list| wavy_core::keys::set(list, t, v));
                }
            }
            _ => settings.insert(&key, m.value.clone()),
        }
    }
    l.surface_effects.insert(EFFECT, Json::Object(settings));
}

/// The selected layers of the Main (or group) that can take Sway, with it
/// or not (swayCandidates), and those that have it (swayTargets).
fn candidates(s: &State, with_sway: bool) -> Vec<usize> {
    let mut picked = s.picked.clone();
    picked.extend(s.chosen);
    picked
        .into_iter()
        .filter(|&i| i < s.scene.layers.len())
        .filter(|&i| {
            let l = &s.scene.layers[i];
            l.group_id == s.group && !l.locked && takes_layer(l) && (!with_sway || has_sway(l))
        })
        .collect()
}

/// The Sway panel, while it is shown: what is on the layer being worked
/// on, what the Pin tool can do to the chosen pins, poses, presets and the
/// buttons for many layers at once.
/// The Sway panel, in the width it is given (a drawer of the Panels).
pub fn body(ui: &mut egui::Ui, s: &mut State) {
    let all = packs::program_packs(None);
    let pack = all.effect(EFFECT);
    let active = s.chosen.filter(|&i| i < s.scene.layers.len());
    let pinning = s.viewer.tool == Tool::Pin;
    let dot = " \u{B7} ";
    let (mut pin_count, mut chosen) = (0, 0);
    let status = match (pack, active) {
        (None, _) => "The Sway effect (Wavy-Sway.wfx) is not in the effects folder.".to_string(),
        (_, None) => "Select a layer. Then take the Pin Tool and click its picture to put pins, or press Auto Pins.".to_string(),
        (_, Some(li)) if !takes_layer(&s.scene.layers[li]) => format!("{}: this layer takes no pins.", s.scene.layers[li].name),
        (_, Some(li)) if !has_sway(&s.scene.layers[li]) => format!("{}: no Sway yet. Take the Pin Tool and click its picture to put pins, or press Auto Pins.", s.scene.layers[li].name),
        (_, Some(li)) => {
            let pins = layer_pins(&s.scene.layers[li]);
            pin_count = pins.len();
            let name = s.scene.layers[li].name.to_string();
            if pins.is_empty() {
                format!("{name}: Sway finds its own pins. Auto Pins puts them on the picture, to see and move.")
            } else {
                let frame = s.scene.frame;
                let scene = s.scene.clone();
                let b = s.renderer_ready().effect_box(&scene, li, frame);
                let swaying = still(&pins, (b.w, b.h)).iter().filter(|&&st| !st).count();
                if pinning && s.sway.layer == s.scene.layers[li].id {
                    chosen = s.sway.chosen.len();
                }
                let mut text = format!("{name}: {pin_count} pins, {swaying} sway, {} hold", pin_count - swaying);
                text += &if chosen > 0 {
                    format!("{dot}{chosen} chosen")
                } else if pinning {
                    format!("{dot}click pins to choose them")
                } else {
                    format!("{dot}take the Pin Tool to work on them")
                };
                text
            }
        }
    };
    let with_sway = candidates(s, true);
    let any = candidates(s, false);
    let lead = active.filter(|&li| has_sway(&s.scene.layers[li])).or_else(|| with_sway.first().copied());
    let list = presets(s);
    let mut todo: Vec<Box<dyn FnOnce(&mut State)>> = Vec::new();
    let width = (ui.available_width() - 16.0).max(120.0);
    egui::Frame::new().inner_margin(8).show(ui, |ui| {
        ui.set_width(width);
        ui.label(RichText::new(&status).size(11.0));
        let half = (width - 6.0) / 2.0;
        let button = |ui: &mut egui::Ui, text: &str, tip: &str, enabled: bool, wide: f32| {
            let add = |ui: &mut egui::Ui| ui.add_enabled(enabled, egui::Button::new(text).min_size(Vec2::new(wide, 22.0)));
            // One as wide as the panel in a row of its own, which sets its
            // words in the middle.
            let r = if wide > half { ui.horizontal(add).inner } else { add(ui) };
            r.on_hover_text(tip).clicked()
        };
        ui.horizontal(|ui| {
            let mut on = pinning;
            if ui
                .add_enabled(pack.is_some(), if on && theme::classic() { egui::Button::new(RichText::new("Pin Tool").color(theme::button_ink(true, false, true))).fill(theme::two(0, 0x585858)) } else { egui::Button::new("Pin Tool").selected(on) }.min_size(Vec2::new(half, 22.0)))
                .on_hover_text("Put pins on the selected layer in the viewer: click its picture for a pin, click a pin to choose it (Shift for more), or drag a box round several")
                .clicked()
            {
                on = !on;
                todo.push(Box::new(move |s: &mut State| crate::preview::set_tool(s, if on { Tool::Pin } else { Tool::Select })));
            }
            if button(ui, "Auto Pins", "Put pins down the middle of every selected layer's picture: the root holds, the rest sway", pack.is_some() && (active.is_some() || !s.picked.is_empty()), half) {
                todo.push(Box::new(find_pins));
            }
        });
        let heading = |ui: &mut egui::Ui, text: &str| {
            ui.add_space(4.0);
            ui.label(RichText::new(theme::heading(text)).size(theme::pick(11.0, 10.0)).strong().color(theme::QUIET()));
        };
        heading(ui, "Chosen pins");
        let some = chosen > 0;
        let full = width;
        let apply = theme::chief(egui::Button::new(RichText::new("Apply Sway").strong().color(Color32::WHITE)), Color32::from_rgb(0x25, 0x54, 0xC7));
        if ui
            .horizontal(|ui| ui.add_enabled(some, apply.min_size(Vec2::new(full, 24.0))))
            .inner
            .on_hover_text("The chosen pins sway as one strand, in the order they were put down; the first is its root")
            .clicked()
        {
            todo.push(Box::new(|s: &mut State| {
                act(s, Action::Apply);
            }));
        }
        ui.horizontal(|ui| {
            if button(ui, "Hold", "The chosen pins hold the picture still", some, half) {
                todo.push(Box::new(|s: &mut State| {
                    act(s, Action::Hold);
                }));
            }
            if button(ui, "Flip Strand", "Turn the chosen pins' strand round: its tip becomes its root", some, half) {
                todo.push(Box::new(|s: &mut State| {
                    act(s, Action::Flip);
                }));
            }
        });
        ui.horizontal(|ui| {
            if button(ui, "Select All Pins", "Choose every pin of the selected layer", pin_count > 0, half) {
                todo.push(Box::new(|s: &mut State| {
                    act(s, Action::ChooseAll);
                }));
            }
            if button(ui, "Deselect", "Let go of the chosen pins", some, half) {
                todo.push(Box::new(|s: &mut State| {
                    act(s, Action::ChooseNone);
                }));
            }
        });
        if button(ui, "Delete Pins", "Take the chosen pins away", some, full) {
            todo.push(Box::new(|s: &mut State| {
                act(s, Action::Remove);
            }));
        }
        heading(ui, "Pose");
        ui.horizontal(|ui| {
            let quarter = (full - 12.0) / 4.0;
            if button(ui, "\u{25C0}", "To the chosen pins' pose key before this frame (every pin's with none chosen)", pin_count > 0, quarter) {
                todo.push(Box::new(|s: &mut State| pose_step(s, -1)));
            }
            if button(ui, "\u{25C6} Key", "A pose key for the chosen pins where they are, at this frame -- or, where they have one here, take it away", some, quarter * 2.0) {
                todo.push(Box::new(pose_key));
            }
            if button(ui, "\u{25B6}", "To the chosen pins' next pose key (every pin's with none chosen)", pin_count > 0, quarter) {
                todo.push(Box::new(|s: &mut State| pose_step(s, 1)));
            }
        });
        if button(ui, "Clear Pose", "Every pose key off the chosen pins (every pin with none chosen): they rest again", pin_count > 0, full) {
            todo.push(Box::new(pose_clear));
        }
        heading(ui, "Motion");
        if button(ui, "Open in Effect Setting", "Distance, Speed, Pin Delay and the rest of the selected layer's Sway are in Effect Setting", active.is_some_and(|li| has_sway(&s.scene.layers[li])), full) {
            todo.push(Box::new(|s: &mut State| s.window_asks.push(crate::app::WindowAsk::Show(crate::app::Tab::Controls))));
        }
        heading(ui, "Presets");
        ui.horizontal(|ui| {
            let mut at = s.sway.preset.min(list.len().saturating_sub(1));
            egui::ComboBox::from_id_salt("sway preset").width(full * 0.45).selected_text(list.get(at).map_or("", |p| p.0.as_str())).show_ui(ui, |ui| {
                for (k, (name, _)) in list.iter().enumerate() {
                    ui.selectable_value(&mut at, k, name);
                }
            });
            s.sway.preset = at;
            if button(ui, "Apply", "Give every selected layer this preset (Sway put on those without it)", pack.is_some() && !any.is_empty(), full * 0.22) {
                if let Some((name, values)) = list.get(at).cloned() {
                    let targets = any.clone();
                    todo.push(Box::new(move |s: &mut State| {
                        let frame = s.scene.frame;
                        // A rocking angle becomes the Distance that carries
                        // each layer's longest strand that far round.
                        let each: Vec<(usize, Object)> = targets
                            .iter()
                            .map(|&i| {
                                let mut values = values.clone();
                                if let Some(rock) = values.get("rock").map(|r| r.to_double(0.0)) {
                                    values.remove("rock");
                                    let length = strand_length(s, i);
                                    values.insert("distance", Json::Double((length * rock * std::f64::consts::PI / 180.0).round().max(1.0)));
                                }
                                (i, values)
                            })
                            .collect();
                        s.change(|scene| {
                            for (i, values) in &each {
                                let t = frame - scene.layers[*i].start;
                                give(Arc::make_mut(&mut scene.layers[*i]), values, t);
                            }
                        });
                        s.status = format!("{name} on {} layer{}.", each.len(), if each.len() == 1 { "" } else { "s" });
                    }));
                }
            }
            if button(ui, "Save\u{2026}", "Keep the selected layer's Sway settings as a preset of your own", lead.is_some(), full * 0.22) {
                if let Some(li) = lead {
                    todo.push(Box::new(move |s: &mut State| save_preset(s, li)));
                }
            }
        });
        heading(ui, "Many layers");
        ui.horizontal(|ui| {
            let copy_ok = pack.is_some() && active.is_some_and(|li| has_sway(&s.scene.layers[li])) && any.len() > 1;
            if button(ui, "Copy to Selected", "Give every other selected layer the Sway settings of the layer being worked on (Sway put on those without it; their pins stay their own)", copy_ok, half) {
                if let (Some(li), Some(e)) = (active, pack) {
                    let mut values = Object::new();
                    for key in [
                        "distance", "speed", "pinDelay", "style", "direction", "follow", "random", "vary", "offset", "pinCount", "root", "loop", "hold",
                        "stiffness", "bounce", "drag", "tip", "stretch", "windResponse", "wind", "windDirection", "gusts", "turbulence", "gustSpeed",
                        "steady", "windSeed",
                    ] {
                        values.insert(key, Json::Double(value_of(s, li, e, key)));
                    }
                    let from = s.scene.layers[li].id.clone();
                    let targets: Vec<usize> = any.iter().copied().filter(|&i| s.scene.layers[i].id != from).collect();
                    todo.push(Box::new(move |s: &mut State| {
                        let frame = s.scene.frame;
                        s.change(|scene| {
                            for &i in &targets {
                                let t = frame - scene.layers[i].start;
                                give(Arc::make_mut(&mut scene.layers[i]), &values, t);
                            }
                        });
                        s.status = format!("Sway copied to {} layer{}.", targets.len(), if targets.len() == 1 { "" } else { "s" });
                    }));
                }
            }
            if button(ui, "Vary Timing", "Start every selected layer's swing at a moment of its own, so they do not move as one", !with_sway.is_empty(), half) {
                if let Some(e) = pack {
                    let targets = with_sway.clone();
                    let speeds: Vec<f64> = targets.iter().map(|&i| value_of(s, i, e, "speed").max(0.05)).collect();
                    todo.push(Box::new(move |s: &mut State| {
                        let frame = s.scene.frame;
                        s.change(|scene| {
                            for (&i, speed) in targets.iter().zip(&speeds) {
                                let offset = (f64::from(random_below(1_000_000)) / 1_000_000.0 / speed * 100.0).round() / 100.0;
                                let mut values = Object::new();
                                values.insert("seed", Json::Double(f64::from(random_below(10000))));
                                values.insert("offset", Json::Double(offset));
                                let t = frame - scene.layers[i].start;
                                give(Arc::make_mut(&mut scene.layers[i]), &values, t);
                            }
                        });
                        s.status = format!("Each of the {} layers starts its swing at a moment of its own.", targets.len());
                    }));
                }
            }
        });
        let from_here = pack.is_some() && active.is_some_and(|li| blows(&s.scene.layers[li])) && any.len() > 1;
        if button(ui, "Copy Wind to Selected", "Give every other selected layer the Wind of the layer being worked on, so one wind blows through them all (Physics and 3D models' springs feel it; their own feel stays)", from_here, full) {
            todo.push(Box::new(copy_wind));
        }
    });
    for job in todo {
        job(s);
    }
}

/// Copy Wind to Selected: one wind through every selected layer, each keeping
/// its own feel. The same Wind Seed gives them the same gusts, and a gust
/// sweeps through them: it reaches each as much later as it lies farther
/// downwind of the one copied from -- across the whole Main in 0.8 s.
fn copy_wind(s: &mut State) {
    let all = packs::program_packs(None);
    let Some(e) = all.effect(EFFECT) else { return };
    let Some(lead) = s.chosen.filter(|&i| i < s.scene.layers.len() && blows(&s.scene.layers[i])) else {
        s.status = "Select the layer to copy the Wind from first: it needs Sway, or a 3D model's springs.".into();
        return;
    };
    let from_model = !has_sway(&s.scene.layers[lead]);
    let read = |s: &State, key: &str| if from_model { wavy_render::model::setting(&s.scene.layers[lead], key) } else { value_of(s, lead, e, key) };
    let mut values = Object::new();
    for key in ["wind", "windDirection", "gusts", "turbulence", "gustSpeed", "steady", "windSeed"] {
        values.insert(key, Json::Double(read(s, key)));
    }
    let targets: Vec<usize> = candidates(s, false).into_iter().filter(|&i| i != lead).collect();
    if targets.is_empty() {
        s.status = "Select the other layers too: Ctrl+click them in the timeline.".into();
        return;
    }
    let towards = read(s, "windDirection").to_radians();
    let downwind = (towards.cos(), towards.sin());
    let across = f64::from(s.scene.width).hypot(f64::from(s.scene.height)).max(1.0);
    let frame = s.scene.frame;
    let scene = s.scene.clone();
    // Where each layer's middle is in the Main now.
    let middles: Vec<(f64, f64)> = std::iter::once(lead)
        .chain(targets.iter().copied())
        .map(|i| {
            let b = s.renderer_ready().content_bounds(&scene, i, frame);
            Frames::new(&scene).world_transform(i, frame).map(b.x + b.w / 2.0, b.y + b.h / 2.0)
        })
        .collect();
    let lead_delay = read(s, "windDelay");
    s.change(|scene| {
        for (&i, middle) in targets.iter().zip(&middles[1..]) {
            let apart = (middle.0 - middles[0].0, middle.1 - middles[0].1);
            let mut own = values.clone();
            own.insert("windDelay", Json::Double(lead_delay + (apart.0 * downwind.0 + apart.1 * downwind.1) / across * 0.8));
            let t = frame - scene.layers[i].start;
            let l = Arc::make_mut(&mut scene.layers[i]);
            // A 3D model's springs keep it in their own settings; Sway, where
            // the layer has it, in its own.
            let springs = springy(l);
            if springs {
                let mut settings = wavy_render::model::settings(l).cloned().unwrap_or_default();
                for m in own.members() {
                    settings.insert(&m.key.to_str(), m.value.clone());
                }
                l.extra.insert("model", Json::Object(settings));
            }
            if !springs || has_sway(l) {
                give(l, &own, t);
            }
        }
    });
    s.status = format!(
        "Wind copied to {} layer{}: one wind blows through them, each gust sweeping across from where it comes (Physics and 3D models' springs feel it).",
        targets.len(),
        if targets.len() == 1 { "" } else { "s" }
    );
}

/// Save Sway Preset: the layer's Sway settings kept as a preset of the
/// person's own, under a name asked for.
fn save_preset(s: &mut State, li: usize) {
    let all = packs::program_packs(None);
    let Some(e) = all.effect(EFFECT) else { return };
    let Some(name) = wavy_script::dialogs::prompt("Name of the preset:", "My Preset", "Save Sway Preset").map(|n| n.trim().to_string()).filter(|n| !n.is_empty()) else { return };
    let mut values = Object::new();
    for key in [
        "distance", "speed", "pinDelay", "follow", "random", "style", "direction", "vary", "loop", "stiffness", "bounce", "drag", "tip", "stretch",
        "windResponse", "wind", "windDirection", "gusts", "turbulence", "gustSpeed", "steady", "windSeed",
    ] {
        values.insert(key, Json::Double(value_of(s, li, e, key)));
    }
    presets(s);
    let mut own = s.sway.presets.take().unwrap_or_default();
    match own.iter_mut().find(|(n, _)| *n == name) {
        Some(kept) => kept.1 = values,
        None => own.push((name.clone(), values)),
    }
    let mut kept = Object::new();
    for (n, v) in &own {
        kept.insert(n, Json::Object(v.clone()));
    }
    let mut out = Vec::new();
    wavy_core::project::value::write_object_text(&kept, true, &mut out);
    let text = String::from_utf8_lossy(&out).into_owned();
    wavy_script::settings::app_set("sway", "presets", &wavy_script::V::from(text.as_str()));
    s.sway.presets = Some(own);
    s.sway.preset = presets(s).iter().position(|(n, _)| *n == name).unwrap_or(0);
    s.status = format!("Preset \"{name}\" kept: Apply gives it to the selected layers.");
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pin(x: f64, y: f64, strand: i32) -> SwayPin {
        SwayPin { at: (x, y), strand, keys: Vec::new() }
    }

    /// Pins joined into a strand of their own, held, turned round, taken
    /// away; kept with the layer and read back; poses keyed and read.
    #[test]
    fn pins_worked_on() {
        let pins = vec![pin(0.5, 0.1, 0), pin(0.5, 0.4, 0), pin(0.5, 0.8, 0), pin(0.2, 0.2, 1)];
        let chosen = BTreeSet::from([0, 1, 2]);
        let made = joined(pins.clone(), &chosen);
        assert_eq!(made.iter().map(|p| p.strand).collect::<Vec<_>>(), vec![2, 2, 2, 1]);
        // Already one whole strand: left as it is.
        assert_eq!(joined(made.clone(), &chosen), made);
        assert_eq!(orders(&made), vec![Some(0), Some(1), Some(2), Some(0)]);
        let mut turned = chosen.clone();
        let flipped = reversed(made.clone(), &mut turned);
        assert_eq!((flipped[0].at, flipped[2].at), ((0.5, 0.8), (0.5, 0.1)));
        assert_eq!(held(made.clone(), &BTreeSet::from([1]))[1].strand, 0);
        let mut gone = BTreeSet::from([3]);
        assert_eq!(without(&made, &mut gone).len(), 3);
        assert!(gone.is_empty());
        let mut l = Layer::new();
        apply_sway(&mut l, 1234);
        assert!(has_sway(&l));
        assert!(matches!(l.effect_order.first(), Some(Json::String(t)) if t.to_str() == EFFECT));
        let mut posed = made.clone();
        set_key(&mut posed[2], 1.0, (0.1, 0.0), 0.01);
        set_key(&mut posed[2], 0.5, (0.05, 0.0), 0.01);
        assert_eq!(posed[2].keys.iter().map(|k| k.seconds).collect::<Vec<_>>(), vec![0.5, 1.0]);
        set_layer_pins(&mut l, &posed);
        let back = layer_pins(&l);
        assert_eq!(back.len(), 4);
        assert!((back[2].at.1 - 0.8).abs() < 1e-6 && back[2].keys.len() == 2);
        let o = offset_at(&back[2], 1.0);
        assert!((o.0 - 0.1).abs() < 1e-6, "{o:?}");
        assert!(description(&back, 0, (100.0, 400.0)).starts_with("Strand 2, pin 1 of 3"));
        // Whether a strand's pin stays is the effect's own call.
        assert!(description(&back, 3, (100.0, 400.0)).starts_with("Strand 1, pin 1 of 1: "));
        assert_eq!(description(&held(back.clone(), &BTreeSet::from([3])), 3, (100.0, 400.0)), "Pin 4: holds the picture still");
        set_layer_pins(&mut l, &[]);
        assert!(layer_pins(&l).is_empty());
        // A point carried back to where it rests by the pins near it.
        let rest = rest_place(&[pin(0.5, 0.5, 1)], &[(0.6, 0.5)], (0.6, 0.5), (100.0, 100.0));
        assert!((rest.0 - 0.5).abs() < 1e-9);
    }

    /// Under Physics the pins swing downwind, their paths run a second each
    /// way, and Copy Wind gives the other layer the same wind, later downwind
    /// (`cargo test -p wavy_app sway_physics -- --ignored`, the packs built
    /// into target/release/effects).
    #[test]
    #[ignore]
    fn sway_physics_paths_and_wind() {
        let folder = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../target/release/effects");
        let all = packs::program_packs(Some(&folder));
        let e = all.effect(EFFECT).expect("the Sway pack");
        let mut s = State::for_tests();
        s.scene.frames = 300;
        let add = |s: &mut State, x: f64| {
            let li = wavy_core::edit::add_layer(&mut s.scene, "rect", &Wtf8::new()).expect("a lock of hair");
            let l = Arc::make_mut(&mut s.scene.layers[li]);
            l.p[wavy_core::project::slot::SHAPE_WIDTH].base = 60.0;
            l.p[wavy_core::project::slot::SHAPE_HEIGHT].base = 400.0;
            l.p[wavy_core::project::slot::POSITION_X].base = x;
            l.p[wavy_core::project::slot::POSITION_Y].base = 500.0;
            apply_sway(l, 5);
            l.id.clone()
        };
        let first = add(&mut s, 400.0);
        let other = add(&mut s, 1400.0);
        let at = |s: &State, id: &Wtf8| s.scene.layers.iter().position(|l| l.id == *id).expect("the layer");
        let (a, b) = (at(&s, &first), at(&s, &other));
        set_layer_pins(Arc::make_mut(&mut s.scene.layers[a]), &[pin(0.5, 0.02, 0), pin(0.5, 0.35, 1), pin(0.5, 0.68, 1), pin(0.5, 0.98, 1)]);
        let mut windy = Object::new();
        for (key, value) in [("style", 3.0), ("distance", 0.0), ("wind", 70.0), ("steady", 100.0), ("gusts", 0.0), ("turbulence", 0.0)] {
            windy.insert(key, Json::Double(value));
        }
        give(Arc::make_mut(&mut s.scene.layers[a]), &windy, 0.0);
        s.scene.frame = 90.0;
        let scene = s.scene.clone();
        let bounds = s.renderer_ready().effect_box(&scene, a, 90.0);
        let now = pins_now(&scene, a, 90.0, bounds);
        assert!(now[3].0 > 0.5 + 0.5 && (now[0].0 - 0.5).abs() < 1e-9, "{now:?}");
        let fps = s.scene.fps.max(1) as usize;
        let (paths, here) = pin_paths(&scene, a, 90.0, bounds, &[0, 3]);
        assert_eq!((paths[0].len(), paths[1].len(), here), (2 * fps + 1, 2 * fps + 1, fps));
        assert!((strand_length(&mut s, a) - 0.96 * 400.0).abs() < 1.0);
        select_strand(&mut s, a, 2);
        assert_eq!(s.sway.chosen, BTreeSet::from([1, 2, 3]));
        select_strand(&mut s, a, 0);
        assert_eq!(s.sway.chosen, BTreeSet::from([0]));
        s.chosen = Some(a);
        s.picked = BTreeSet::from([a, b]);
        copy_wind(&mut s);
        assert!(s.status.starts_with("Wind copied to 1 layer:"), "{}", s.status);
        assert!((value_of(&s, b, e, "wind") - 70.0).abs() < 1e-6);
        let delay = value_of(&s, b, e, "windDelay");
        let expected = 1000.0 / f64::from(s.scene.width).hypot(f64::from(s.scene.height)) * 0.8;
        assert!((delay - expected).abs() < 1e-3, "{delay} {expected}");
        if let Ok(out) = std::env::var("WAVY_SWAY_OUT") {
            s.scene.selected = a as i32;
            std::fs::write(std::path::PathBuf::from(out).join("sway-physics.wavyflo"), wavy_core::project::write_project(&s.scene, false)).expect("written");
        }
    }

    /// The Wind of a 3D model's springs copied to a lock of hair with Sway and
    /// to another such model (`cargo test -p wavy_app wind_of_springs --
    /// --ignored`, the effects beside the build).
    #[test]
    #[ignore]
    fn wind_of_springs_copied() {
        let folder = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../target/release/effects");
        let all = packs::program_packs(Some(&folder));
        let e = all.effect(EFFECT).expect("the Sway pack");
        let dir = std::env::temp_dir().join(format!("wavy_springs_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let text = r#"{"asset":{"version":"2.0"},"scene":0,"scenes":[{"nodes":[0,1]}],
"nodes":[{"mesh":0},{"name":"hair","translation":[0,1,0],"children":[2]},{"name":"tip","translation":[0,-0.3,0]}],
"meshes":[{"primitives":[{"attributes":{"POSITION":0}}]}],
"bufferViews":[{"buffer":0,"byteOffset":0,"byteLength":36}],"accessors":[{"bufferView":0,"componentType":5126,"count":3,"type":"VEC3"}],
"extensions":{"VRMC_springBone":{"specVersion":"1.0","springs":[{"name":"Hair","joints":[{"node":1},{"node":2}]}]}},
"buffers":[{"byteLength":36,"uri":"data:application/octet-stream;base64,AAAAAAAAAAAAAAAAAACAPwAAAAAAAAAAAAAAAAAAgD8AAAAA"}]}"#;
        std::fs::write(dir.join("hair.gltf"), text).unwrap();
        let mut s = State::for_tests();
        crate::modelcmds::add_model(&mut s, &dir.join("hair.gltf")).expect("added");
        assert!(springy(&s.scene.layers[0]), "it has a spring");
        assert!(crate::modelcmds::set_model_settings(&mut s, &[("wind", Json::Double(55.0)), ("windSeed", Json::Double(7.0))]));
        crate::modelcmds::add_model(&mut s, &dir.join("hair.gltf")).expect("added");
        let lock = wavy_core::edit::add_layer(&mut s.scene, "rect", &Wtf8::new()).expect("a lock of hair");
        apply_sway(Arc::make_mut(&mut s.scene.layers[lock]), 5);
        // The lock on top, then the second model, then the first.
        let (lock, lead) = (0, 2);
        s.chosen = Some(lead);
        s.picked = BTreeSet::from([0, 1, 2]);
        copy_wind(&mut s);
        assert!(s.status.starts_with("Wind copied to 2 layers:"), "{}", s.status);
        assert_eq!(value_of(&s, lock, e, "wind"), 55.0);
        assert_eq!(wavy_render::model::setting(&s.scene.layers[1], "wind"), 55.0);
        assert_eq!(wavy_render::model::setting(&s.scene.layers[1], "windSeed"), 7.0);
    }

    /// Auto Pins on a lock of hair, the pins below the root made a strand,
    /// one posed: where they are now moves with the effect
    /// (`cargo test -p wavy_app sway_pins_found -- --ignored`, the effects
    /// beside the build). WAVY_SWAY_OUT, when set, is where the project is
    /// written, to open in the program.
    #[test]
    #[ignore]
    fn sway_pins_found_and_swaying() {
        let folder = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../effects");
        packs::program_packs(Some(&folder));
        let mut s = State::for_tests();
        let li = wavy_core::edit::add_layer(&mut s.scene, "rect", &Wtf8::new()).expect("a lock of hair");
        {
            let l = Arc::make_mut(&mut s.scene.layers[li]);
            l.p[wavy_core::project::slot::SHAPE_WIDTH].base = 60.0;
            l.p[wavy_core::project::slot::SHAPE_HEIGHT].base = 600.0;
            l.p[wavy_core::project::slot::POSITION_X].base = 960.0;
            l.p[wavy_core::project::slot::POSITION_Y].base = 500.0;
        }
        s.chosen = Some(li);
        s.picked.insert(li);
        find_pins(&mut s);
        let pins = layer_pins(&s.scene.layers[li]);
        assert!(pins.len() >= 3, "{pins:?} {}", s.status);
        // Every pin but the root made one strand.
        s.sway.layer = s.scene.layers[li].id.clone();
        s.sway.chosen = (0..pins.len()).collect();
        assert!(act(&mut s, Action::Apply) || layer_pins(&s.scene.layers[li]).iter().all(|p| p.strand > 0), "{}", s.status);
        let swaying = layer_pins(&s.scene.layers[li]);
        assert!(swaying.iter().all(|p| p.strand > 0));
        let scene = s.scene.clone();
        let b = s.renderer_ready().effect_box(&scene, li, 0.0);
        let rest: Vec<(f64, f64)> = swaying.iter().map(|p| p.at).collect();
        let moved = pins_now(&scene, li, 20.0, b);
        assert!(rest.iter().zip(&moved).any(|(a, m)| (a.0 - m.0).abs() + (a.1 - m.1).abs() > 1e-4), "the tip sways: {rest:?} {moved:?}");
        if let Ok(out) = std::env::var("WAVY_SWAY_OUT") {
            std::fs::write(std::path::PathBuf::from(out).join("sway-check.wavyflo"), wavy_core::project::write_project(&s.scene, false)).expect("written");
        }
    }
}
