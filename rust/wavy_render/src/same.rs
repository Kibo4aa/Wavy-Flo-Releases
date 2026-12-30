//! Whether a Main shows the same picture at two frames (engine.cpp's
//! sameCompositionPixels): a still title over a still picture is then drawn
//! once, and that picture stands for the other frame too. Where it cannot be
//! told, the answer is "no" -- the frame is drawn again, as before.

use wavy_core::project::frame::{text_expression, Frames};
use wavy_core::project::{slot, Layer, Scene, PROPERTY_COUNT};
use wavy_sdk::{WFX_HEARS_SOUND, WFX_SEES_TIMES};

use crate::packs::Packs;

/// Whether the frames `from` and `to` of `s` come out alike.
pub fn same_pixels(s: &Scene, packs: &Packs, from: f64, to: f64) -> bool {
    if from == to {
        return true;
    }
    // The layers an instance shows move as they do (Essential Graphics).
    let expanded = crate::instances::expand(s);
    let s: &Scene = &expanded;
    let frames = Frames::new(s);
    let hosts = crate::host::host_effects();
    (0..s.layers.len()).all(|li| layer_holds(s, packs, hosts.as_deref(), &frames, li, from, to))
}

/// Whether layer `li` draws -- and places what hangs from it -- alike at both.
/// Hidden layers are asked too: a matte, a texture or an effect may read one.
fn layer_holds(s: &Scene, packs: &Packs, hosts: Option<&dyn crate::host::HostEffects>, frames: &Frames, li: usize, from: f64, to: f64) -> bool {
    let l: &Layer = &s.layers[li];
    let (a, b) = (from - l.start, to - l.start);
    let active = |f: f64| f >= 0.0 && f < l.duration;
    if active(a) != active(b) {
        return false;
    }
    // Its curves' values, and with motion blur those across the shutter.
    let (opens, closes) = (s.shutter_opens(), s.shutter_closes());
    let at_shutter = |i: usize| opens + i as f64 / 7.0 * s.shutter_length();
    let holds = |index: usize| {
        let value = |t: f64| frames.value(li, index as i32, t);
        value(a) == value(b) && (!s.motion_blur || (0..8).all(|i| value(a + at_shutter(i)) == value(b + at_shutter(i))))
    };
    let mut curves_change = false;
    for (index, p) in l.p.iter().enumerate() {
        // How loud it plays draws nothing.
        if index == slot::AUDIO_LEVELS || !p.varies() {
            continue;
        }
        curves_change = true;
        if !holds(index) {
            return false;
        }
    }
    for (k, p) in l.extra_curves.iter().enumerate() {
        if !p.varies() {
            continue;
        }
        curves_change = true;
        if !holds(PROPERTY_COUNT + k) {
            return false;
        }
    }
    // A path's keys hold the outlines they name: the outlines themselves.
    if curves_change && (crate::shapes::points_at(l, a) != crate::shapes::points_at(l, b) || (0..l.masks.len()).any(|m| crate::maskshapes::points_at(l, m, a) != crate::maskshapes::points_at(l, m, b))) {
        return false;
    }
    // Time Trails shows earlier moments, and Posterize Time holds the clock in
    // steps of its own: with anything moving (a group's layers are not looked
    // into from here), not told apart.
    let on = |id: &str| l.applied_effects.bool_or(id, false) && !l.hidden_effects.bool_or(id, false);
    if (curves_change || l.kind == "group") && (on("Time Trails") || on("Posterize Time")) {
        return false;
    }
    // A layer starting or ending within reach of the shutter.
    if s.motion_blur && l.motion_blur {
        let edge = (-opens).max(closes).max(0.25) + 0.25;
        if [a, b].iter().any(|&f| f.abs() <= edge || (f - l.duration).abs() <= edge) {
            return false;
        }
    }
    if !active(a) {
        return true;
    }
    // What moves without a key: footage, particles, a model's own motion, a
    // wiggling path, letters along an animated path.
    if l.kind == "video" || l.kind == "model" || crate::particles::emits(l) || crate::shapes::wiggle_moves(l) || crate::textpath::varies(l) {
        return false;
    }
    if text_expression(l).is_some() && frames.shown_text(li, a) != frames.shown_text(li, b) {
        return false;
    }
    let animated = l.character_animation.get("enabled").is_some_and(|v| v.to_bool(false)) && !l.hidden_effects.bool_or("Text-Animation", false);
    if animated {
        // At rest at both, and through the shutter around each.
        let around = [if opens < -0.25 { opens - 0.35 } else { -0.6 }, 0.0, if closes > 0.25 { closes + 0.35 } else { 0.6 }];
        if [a, b].iter().any(|&f| around.iter().any(|&o| !crate::text::at_rest(l, frames, li, f + o))) {
            return false;
        }
        if crate::text::range_amounts_key(l, frames, li, a) != crate::text::range_amounts_key(l, frames, li, b) {
            return false;
        }
    }
    // A hosted effect (an OpenFX plug-in) that moves by itself -- grain, a
    // flicker -- or reads other moments.
    if hosts.is_some_and(|h| !crate::host::hold_still(h, l)) {
        return false;
    }
    packs.applied(l).all(|e| {
        e.api.flags & (WFX_HEARS_SOUND | WFX_SEES_TIMES) == 0
            && !crate::packs::pins_move(l, e)
            && [a, b].iter().all(|&t| !crate::packs::moves_alone(e, &crate::packs::values(l, e, frames, li, t)))
    })
}

/// How a layer's picture on its own hangs on the frame it is seen at.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Hangs {
    /// Not at all: no property of it moves, nor anything it draws or wears.
    Never,
    /// On that alone: its own keys, an effect that moves by itself.
    OnTheTime,
    /// On something else as well, or it cannot be told.
    OnMore,
}

/// How layer `li` hangs on the frame while it is on. (What expressions read,
/// other layers, the sound, a host's effects are not looked into.)
fn hangs(s: &Scene, li: usize, packs: &Packs, hosts: Option<&dyn crate::host::HostEffects>) -> Hangs {
    let l: &Layer = &s.layers[li];
    let on = |id: &str| l.applied_effects.bool_or(id, false) && !l.hidden_effects.bool_or(id, false);
    let animated = l.character_animation.get("enabled").is_some_and(|v| v.to_bool(false)) && !l.hidden_effects.bool_or("Text-Animation", false);
    let by_itself = matches!(l.kind.as_bytes(), b"rect" | b"circle" | b"shape" | b"star" | b"polygon" | b"fill" | b"text" | b"image")
        && !l.p.iter().chain(&l.extra_curves).any(|p| p.has_expression())
        && text_expression(l).is_none()
        && !animated
        && !hosts.is_some_and(|h| crate::host::hosted(h, l).next().is_some())
        && !crate::particles::emits(l)
        && !crate::dress::uses_texture(l)
        && packs.applied(l).all(|e| e.api.flags & (WFX_HEARS_SOUND | wavy_sdk::WFX_SEES_LAYERS) == 0);
    if !by_itself {
        return Hangs::OnMore;
    }
    let still = l.p.iter().enumerate().all(|(index, p)| index == slot::AUDIO_LEVELS || !p.varies())
        && l.extra_curves.iter().all(|p| !p.varies())
        && !on("Time Trails")
        && !on("Posterize Time")
        && !crate::shapes::wiggle_moves(l)
        && packs.applied(l).all(|e| {
            // (Its settings are the same whenever they are read.)
            e.api.flags & WFX_SEES_TIMES == 0 && !crate::packs::pins_move(l, e) && !crate::packs::moves_alone(e, &crate::packs::values(l, e, &Frames::new(s), li, 0.0))
        });
    if still { Hangs::Never } else { Hangs::OnTheTime }
}

/// Whether layer `li`, seen alone, is what it is by itself and nothing else in
/// the Main: hung from none, in no group, seen by no camera, lit by nothing and
/// cut by none.
fn stands_alone(s: &Scene, li: usize) -> bool {
    let l = &s.layers[li];
    !l.three_d && l.parent_id.is_empty() && l.group_id.is_empty() && l.track_matte_id.is_empty() && l.projection().picture.is_empty()
}

/// What names layer `li`'s picture on its own at `frame` (`placed`: where it
/// lies in the frame, else unmoved): the same name, the same picture -- at every
/// frame it is on where it never changes, for all who ask at that frame where
/// it does. None where it hangs on more than the layer and the time. `files`:
/// the times files were read again.
pub(crate) fn named_alone(s: &Scene, li: usize, frame: f64, placed: bool, packs: &Packs, hosts: Option<&dyn crate::host::HostEffects>, files: u64) -> Option<u64> {
    use std::hash::{Hash, Hasher};
    let l = &s.layers[li];
    if frame < l.start || frame >= l.start + l.duration || (placed && !stands_alone(s, li)) {
        return None;
    }
    let mut h = std::collections::hash_map::DefaultHasher::new();
    match hangs(s, li, packs, hosts) {
        Hangs::Never => {}
        Hangs::OnTheTime => frame.to_bits().hash(&mut h),
        Hangs::OnMore => return None,
    }
    crate::names::of_layer(l).hash(&mut h);
    (s.width, s.height, s.fps, s.frames, s.processing_depth, s.linear_light, files, placed).hash(&mut h);
    for e in packs.applied(l) {
        e.revision.hash(&mut h);
    }
    Some(h.finish())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use wavy_core::project::Json;

    fn still() -> Scene {
        let mut s = Scene { width: 320, height: 180, fps: 30, frames: 90, ..Scene::default() };
        let mut l = Layer::new();
        l.kind = "shape".into();
        l.shape_kind = "rect".into();
        l.duration = 90.0;
        l.p[slot::POSITION_X].base = 160.0;
        l.p[slot::POSITION_Y].base = 90.0;
        s.layers.push(Arc::new(l));
        s
    }

    fn first(s: &mut Scene) -> &mut Layer {
        Arc::make_mut(&mut s.layers[0])
    }

    #[test]
    fn a_still_main_is_drawn_once_and_a_moving_one_each_time() {
        let packs = Packs::default();
        let s = still();
        assert!(same_pixels(&s, &packs, 10.0, 40.0));
        // Keys: the same while they hold, another picture while they move.
        let mut moving = still();
        first(&mut moving).p[slot::POSITION_X].keys.edit(|list| {
            wavy_core::keys::set(list, 0.0, 0.0);
            wavy_core::keys::set(list, 30.0, 100.0);
        });
        assert!(!same_pixels(&moving, &packs, 10.0, 11.0));
        assert!(same_pixels(&moving, &packs, 40.0, 70.0), "after the last key");
        // A layer coming or going.
        let mut later = still();
        first(&mut later).start = 20.0;
        assert!(!same_pixels(&later, &packs, 19.0, 20.0));
        assert!(same_pixels(&later, &packs, 25.0, 50.0));
        // Under motion blur, near the layer's edge the shutter still reads it.
        later.motion_blur = true;
        first(&mut later).motion_blur = true;
        assert!(!same_pixels(&later, &packs, 20.0, 50.0));
        assert!(same_pixels(&later, &packs, 25.0, 50.0));
    }

    #[test]
    fn what_moves_by_itself_is_drawn_each_frame() {
        let packs = Packs::default();
        let mut video = still();
        first(&mut video).kind = "video".into();
        assert!(!same_pixels(&video, &packs, 10.0, 11.0));
        let mut sparks = still();
        first(&mut sparks).particles_on = true;
        assert!(!same_pixels(&sparks, &packs, 10.0, 11.0));
        // Words that change by their Source Text expression.
        let mut counter = still();
        {
            let l = first(&mut counter);
            l.kind = "text".into();
            l.text = "0".into();
            l.extra.insert("textExpression", Json::String("floor(time * 10)".into()));
        }
        assert!(!same_pixels(&counter, &packs, 30.0, 45.0));
        assert!(same_pixels(&counter, &packs, 30.0, 31.0), "the same tenth of a second");
        // Letters still coming in, then at rest.
        let mut typed = still();
        {
            let l = first(&mut typed);
            l.kind = "text".into();
            l.text = "Hello".into();
            l.character_animation.insert("enabled", Json::Bool(true));
            l.p[slot::STRENGTH_IN].keys.edit(|list| {
                wavy_core::keys::set(list, 0.0, 0.0);
                wavy_core::keys::set(list, 10.0, 100.0);
            });
        }
        assert!(!same_pixels(&typed, &packs, 5.0, 6.0));
        assert!(same_pixels(&typed, &packs, 60.0, 61.0));
    }
}
