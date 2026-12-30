//! The shape modifiers, Wavy-Flo's way (After Effects has them as shape
//! operators). Every shape has them all, each a handful of its numbered
//! properties, and the outline goes through them in one order -- the order
//! listed here, as `shapes::modified`, the trim and the stroke take them. In
//! the Timeline only those in use are shown, each under a heading of its
//! own (added from the Shape Setup's Add, or set away from rest); each can
//! be switched off, its settings kept, for the picture to go round it.
//!
//! Kept among the layer's own settings: `shapeModifiers` (those added),
//! `shapeModifiersOff` (those switched off) and `shapeModifiersOpen` (their
//! headings' folds) -- the Qt program reads none of them, and draws a
//! switched-off modifier as on.

use wavy_core::project::frame::Frames;
use wavy_core::project::{slot, Json, Layer};

/// A modifier: what it is known by, what it is called, what it does (a line),
/// and its settings with what each stands at when it does nothing.
pub struct Modifier {
    pub id: &'static str,
    pub name: &'static str,
    pub what: &'static str,
    pub settings: &'static [(usize, f64)],
}

/// The modifiers, in the order the outline goes through them.
pub const MODIFIERS: [Modifier; 9] = [
    Modifier { id: "pucker", name: "Pucker & Bloat", what: "Pulls the corners in and pushes the sides out, or the other way round", settings: &[(slot::SHAPE_PUCKER_BLOAT, 0.0)] },
    Modifier { id: "zigzag", name: "Zig Zag", what: "Sharp ridges all along the outline", settings: &[(slot::SHAPE_ZIG_ZAG_SIZE, 0.0), (slot::SHAPE_ZIG_ZAG_RIDGES, 4.0)] },
    Modifier { id: "twist", name: "Twist", what: "Turns the outline more the farther it is from the middle", settings: &[(slot::SHAPE_TWIST, 0.0)] },
    Modifier { id: "round", name: "Round Corners", what: "Rounds every corner", settings: &[(slot::SHAPE_ROUND_CORNERS, 0.0)] },
    Modifier {
        id: "wiggle",
        name: "Wiggle Paths",
        what: "Shakes the outline, by itself, as time goes",
        settings: &[(slot::SHAPE_WIGGLE_SIZE, 0.0), (slot::SHAPE_WIGGLE_DETAIL, 3.0), (slot::SHAPE_WIGGLE_SPEED, 2.0), (slot::SHAPE_WIGGLE_SEED, 0.0)],
    },
    Modifier { id: "offset", name: "Offset Path", what: "Grows the outline outward, or shrinks it", settings: &[(slot::SHAPE_OFFSET_PATH, 0.0)] },
    Modifier {
        id: "trim",
        name: "Trim Paths",
        what: "Draws only part of the outline: write it on, wipe it off",
        settings: &[(slot::SHAPE_TRIM_START, 0.0), (slot::SHAPE_TRIM_END, 100.0), (slot::SHAPE_TRIM_OFFSET, 0.0)],
    },
    Modifier { id: "dashes", name: "Dashes", what: "Breaks the stroke into dashes", settings: &[(slot::SHAPE_DASH, 0.0), (slot::SHAPE_DASH_GAP, 10.0), (slot::SHAPE_DASH_OFFSET, 0.0)] },
    Modifier {
        id: "taper",
        name: "Taper",
        what: "Thins the stroke toward its ends, like a brush",
        settings: &[
            (slot::SHAPE_TAPER_START_LENGTH, 0.0),
            (slot::SHAPE_TAPER_END_LENGTH, 0.0),
            (slot::SHAPE_TAPER_START_WIDTH, 0.0),
            (slot::SHAPE_TAPER_END_WIDTH, 0.0),
            (slot::SHAPE_TAPER_START_EASE, 0.0),
            (slot::SHAPE_TAPER_END_EASE, 0.0),
        ],
    },
];

/// Those added (shown at rest too).
pub const ADDED: &str = "shapeModifiers";
/// Those switched off.
pub const OFF: &str = "shapeModifiersOff";
/// Their headings' folds: id to open.
pub const OPEN: &str = "shapeModifiersOpen";

/// The modifier known by `id`.
pub fn by_id(id: &str) -> Option<&'static Modifier> {
    MODIFIERS.iter().find(|m| m.id == id)
}

/// The modifier a numbered property is a setting of, and what it stands at
/// at rest.
pub fn of_setting(p: usize) -> Option<(&'static Modifier, f64)> {
    MODIFIERS.iter().find_map(|m| m.settings.iter().find(|&&(q, _)| q == p).map(|&(_, rest)| (m, rest)))
}

/// The ids a list among the layer's settings holds.
pub fn listed(l: &Layer, key: &str) -> Vec<String> {
    l.extra.get(key).and_then(Json::as_array).map_or_else(Vec::new, |list| list.iter().map(|v| v.to_text().to_string()).filter(|t| !t.is_empty()).collect())
}

/// Whether the modifier is switched off.
pub fn is_off(l: &Layer, id: &str) -> bool {
    listed(l, OFF).iter().any(|t| t == id)
}

/// Whether its heading is open (open until folded).
pub fn is_open(l: &Layer, id: &str) -> bool {
    l.extra.get(OPEN).and_then(Json::as_object).and_then(|o| o.get(id)).is_none_or(|v| v.to_bool(true))
}

/// Whether the modifier is in use: added, or any of its settings keyed,
/// driven by an expression, or away from rest.
pub fn in_use(l: &Layer, m: &Modifier) -> bool {
    listed(l, ADDED).iter().any(|t| t == m.id)
        || m.settings.iter().any(|&(p, rest)| l.at(p).is_some_and(|c| !c.keys.is_empty() || !c.expression.is_empty() || (c.base - rest).abs() > 1e-9))
}

/// What a setting stands at for the picture at layer frame `t`: its value,
/// or -- its modifier switched off -- what it is at rest.
pub fn drawn(frames: &Frames, li: usize, p: usize, t: f64) -> f64 {
    match of_setting(p) {
        Some((m, rest)) if frames.scene.layers.get(li).is_some_and(|l| is_off(l, m.id)) => rest,
        _ => frames.value(li, p as i32, t),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn modifiers_are_used_switched_and_kept() {
        let mut l = Layer::new();
        l.kind = "shape".into();
        let trim = by_id("trim").expect("Trim Paths");
        assert!(!in_use(&l, trim), "at rest and not added");
        l.p[slot::SHAPE_TRIM_END].base = 75.0;
        assert!(in_use(&l, trim));
        assert_eq!(of_setting(slot::SHAPE_DASH_GAP).map(|(m, rest)| (m.id, rest)), Some(("dashes", 10.0)));
        // Every setting of a modifier is its, once, and in the order drawn.
        let all: Vec<usize> = MODIFIERS.iter().flat_map(|m| m.settings.iter().map(|&(p, _)| p)).collect();
        let mut unique = all.clone();
        unique.sort_unstable();
        unique.dedup();
        assert_eq!(unique.len(), all.len());
        // At rest each is what a new layer has.
        let fresh = Layer::new();
        for m in &MODIFIERS {
            for &(p, rest) in m.settings {
                assert_eq!(fresh.p[p].base, rest, "{} {p}", m.name);
            }
        }
        // Switched off: the picture reads it at rest, the layer keeps it.
        l.extra.insert(OFF, Json::Array(vec![Json::String("trim".into())]));
        assert!(is_off(&l, "trim") && !is_off(&l, "dashes"));
        let scene = wavy_core::project::Scene { layers: vec![std::sync::Arc::new(l)], ..Default::default() };
        let frames = Frames::new(&scene);
        assert_eq!(drawn(&frames, 0, slot::SHAPE_TRIM_END, 0.0), 100.0);
        assert_eq!(frames.value(0, slot::SHAPE_TRIM_END as i32, 0.0), 75.0);
    }
}
