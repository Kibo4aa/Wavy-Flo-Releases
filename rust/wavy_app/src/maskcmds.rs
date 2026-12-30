//! The Layer menu's commands on masks: Reverse Mask Path, Remove Feather
//! Points, RotoBezier, and Set Keyframe > Mask Path (main.cpp's
//! Editor::reverseMaskPaths, removeFeatherPoints, toggleRotoBezier and
//! keyMaskPathsAtPlayhead). The outlines themselves are `wavy_render::
//! maskshapes`', as the viewer's edits will use them.
//!
//! A mask command works on the masks the person chose: those picked in the
//! timeline, else the one chosen in the viewer, else every mask of the
//! selected layers. This version has no way yet to pick a mask in either
//! place, so it is the last: every mask of the selected layers.

use std::sync::Arc;

use wavy_core::project::{Json, Object, Wtf8};
use wavy_render::maskshapes;

use crate::app::State;

fn plural(n: usize) -> &'static str {
    if n == 1 {
        ""
    } else {
        "s"
    }
}

/// maskCommandTargets: (layer, mask) for each mask the commands work on.
fn mask_targets(s: &State) -> Vec<(usize, usize)> {
    // The masks picked in the Timeline come first.
    let mut chosen = crate::rowpicks::picked_masks(s);
    if !chosen.is_empty() {
        return chosen;
    }
    // The mask chosen in the viewer, when its layer is among them.
    let targets = s.targets();
    if let Some(i) = s.chosen.filter(|i| targets.contains(i)) {
        if let Some(m) = crate::maskedit::chosen_mask(s, i) {
            return vec![(i, m)];
        }
    }
    for i in targets {
        for m in 0..s.scene.layers[i].masks.len() {
            chosen.push((i, m));
        }
    }
    chosen
}

fn mask_object(s: &State, layer: usize, mask: usize) -> Object {
    s.scene.layers[layer].masks[mask].as_object().cloned().unwrap_or_else(Object::new)
}

fn points_of(o: &Object, key: &str) -> Vec<Json> {
    o.get(key).and_then(Json::as_array).unwrap_or(&[]).to_vec()
}

// ---- Feather points ride on an outline's segments -------------------------------------------
//
// Each is placed by "at": the point a segment starts from, and how far along
// it is to the next. Each change to the points moves them with the outline:
// `to` says where one's place goes now -- below zero when its segment has gone.

/// moveFeatherPointsIn.
pub(crate) fn move_feather_points(o: &mut Object, to: &dyn Fn(f64) -> f64) {
    let before = points_of(o, "featherPoints");
    if before.is_empty() {
        return;
    }
    let mut kept = Vec::new();
    for value in &before {
        let mut fp = value.as_object().cloned().unwrap_or_else(Object::new);
        let was = fp.double_or("at", -1.0);
        // Not a place on the outline.
        if !(was >= 0.0 && was < 1e9) {
            continue;
        }
        let now = to(was);
        if !(now >= 0.0) {
            continue;
        }
        fp.insert("at", Json::Double(now));
        kept.push(Json::Object(fp));
    }
    if kept.is_empty() {
        o.remove("featherPoints");
    } else {
        o.insert("featherPoints", Json::Array(kept));
    }
}

/// featherContours: each contour of an outline, its first point and one past
/// its last.
fn feather_contours(points: &[Json]) -> Vec<(i64, i64)> {
    let mut contours = Vec::new();
    let mut from = 0usize;
    for i in 1..=points.len() {
        if i == points.len() || points[i].as_object().is_some_and(|o| o.bool_or("break", false)) {
            if i > from {
                contours.push((from as i64, i as i64));
            }
            from = i;
        }
    }
    contours
}

/// featherPointsReversed: each contour run the other way round
/// (`maskshapes::reversed`): a closed one keeps its first point, an open one
/// starts from its other end. `points` are the outline already reversed (its
/// contours are as long as before).
fn feather_points_reversed(points: &[Json], closed: bool) -> impl Fn(f64) -> f64 {
    let contours = feather_contours(points);
    move |along| {
        let k = along.floor() as i64;
        let f = along - k as f64;
        for &(first, second) in &contours {
            if k < first || k >= second {
                continue;
            }
            let count = second - first;
            let r = k - first;
            if !closed && r >= count - 1 {
                return first as f64;
            }
            let mut start = if closed { count - 1 - r } else { count - 2 - r };
            let mut u = 1.0 - f;
            if u >= 1.0 {
                u = 0.0;
                start = if closed { (start + 1) % count } else { start + 1 };
            }
            return (first + start) as f64 + u;
        }
        along
    }
}

// ---- Layer > Reverse Mask Path -----------------------------------------------------------------

/// Their outlines run the other way round.
pub fn reverse_mask_paths(s: &mut State) {
    let targets = mask_targets(s);
    if targets.is_empty() {
        s.status = "Select a layer with masks to reverse their outlines.".into();
        return;
    }
    s.history.checkpoint(&s.scene);
    for &(index, mask) in &targets {
        let mut o = mask_object(s, index, mask);
        let closed = maskshapes::closed(&o);
        let reversed = maskshapes::reversed(&points_of(&o, "points"), closed);
        o.insert("points", Json::Array(reversed.clone()));
        // Its feather points stay where they were on the outline.
        move_feather_points(&mut o, &feather_points_reversed(&reversed, closed));
        // Every outline its Mask Path keys hold, alike: they go on blending point for point.
        if o.contains("shapes") {
            let shapes: Vec<Json> =
                points_of(&o, "shapes").iter().map(|shape| Json::Array(maskshapes::reversed(shape.as_array().unwrap_or(&[]), closed))).collect();
            o.insert("shapes", Json::Array(shapes));
        }
        Arc::make_mut(&mut s.scene.layers[index]).masks[mask] = Json::Object(o);
    }
    s.masks.vertex = None;
    s.mark();
    let n = targets.len();
    s.status = format!("Reversed the outline of {n} mask{}.", plural(n));
}

// ---- Layer > Remove Feather Points --------------------------------------------------------------

/// The chosen masks' feather points taken away.
pub fn remove_feather_points(s: &mut State) {
    let targets = mask_targets(s);
    let taken: usize = targets.iter().map(|&(i, m)| points_of(&mask_object(s, i, m), "featherPoints").len()).sum();
    if taken == 0 {
        s.status = "The chosen masks have no feather points to take away.".into();
        return;
    }
    s.history.checkpoint(&s.scene);
    for &(index, mask) in &targets {
        let mut o = mask_object(s, index, mask);
        o.remove("featherPoints");
        Arc::make_mut(&mut s.scene.layers[index]).masks[mask] = Json::Object(o);
    }
    s.mark();
    s.status = format!("Took away {taken} feather point{} (Ctrl+Z brings them back).", plural(taken));
}

// ---- Layer > RotoBezier ---------------------------------------------------------------------------

/// RotoBezier on the chosen masks, or off when every one of them has it. On,
/// a mask's handles are worked out from its points -- a smooth curve through
/// them -- and kept so as the points move, keyed outlines alike. Off keeps
/// the curve as it is, its handles free to drag. One undo step.
pub fn toggle_roto_bezier(s: &mut State) {
    let targets = mask_targets(s);
    if targets.is_empty() {
        s.status = "Select a layer with masks: RotoBezier works out a mask's handles from its points.".into();
        return;
    }
    let all = targets.iter().all(|&(i, m)| mask_object(s, i, m).bool_or("rotoBezier", false));
    s.history.checkpoint(&s.scene);
    for &(index, mask) in &targets {
        let mut o = mask_object(s, index, mask);
        o.insert("rotoBezier", Json::Bool(!all));
        maskshapes::bake_roto_bezier(&mut o);
        Arc::make_mut(&mut s.scene.layers[index]).masks[mask] = Json::Object(o);
    }
    s.mark();
    let n = targets.len();
    s.status = format!("RotoBezier {} for {n} mask{}.", if all { "off" } else { "on" }, plural(n));
}

// ---- Animation > Set Keyframe > Mask Path -----------------------------------------------------------

/// keyMaskPath: the outline as it shows at `t` keyed there. A first key
/// starts the outlines afresh; where one is already, nothing changes.
pub(crate) fn key_mask_path(l: &mut wavy_core::project::Layer, mask: usize, t: f64) {
    if mask >= l.masks.len() {
        return;
    }
    let shown = maskshapes::points_at(l, mask, t);
    let curve = l.add_extra(&Wtf8::from(format!("Mask/{mask}/path")), 0.0);
    let Some(path) = l.at(curve) else { return };
    if path.keys.keys().iter().any(|k| (k.frame - t).abs() < 0.001) {
        return;
    }
    let first = path.keys.keys().is_empty();
    let mut o = l.masks[mask].as_object().cloned().unwrap_or_else(Object::new);
    let mut shapes = if first { Vec::new() } else { points_of(&o, "shapes") };
    shapes.push(Json::Array(shown.clone()));
    let value = (shapes.len() - 1) as f64;
    o.insert("shapes", Json::Array(shapes));
    o.insert("points", Json::Array(shown));
    l.masks[mask] = Json::Object(o);
    if let Some(p) = l.at_mut(curve) {
        p.keys.edit(|list| wavy_core::keys::set(list, t, value));
    }
}

/// Their outlines keyed at the playhead.
pub fn key_mask_paths_at_playhead(s: &mut State) {
    let targets = mask_targets(s);
    if targets.is_empty() {
        s.status = "Select a layer with masks to key their outlines.".into();
        return;
    }
    // Only outlines not keyed here already: nothing to do makes no undo step.
    let keying: Vec<(usize, usize)> = targets
        .into_iter()
        .filter(|&(index, mask)| {
            let l = &s.scene.layers[index];
            let t = s.scene.frame - l.start;
            !maskshapes::path_curve(l, mask).and_then(|c| l.at(c)).is_some_and(|p| p.keys.keys().iter().any(|k| (k.frame - t).abs() < 0.001))
        })
        .collect();
    if keying.is_empty() {
        s.status = "Those outlines are keyed at this frame already.".into();
        return;
    }
    s.history.checkpoint(&s.scene);
    let frame = s.scene.frame;
    for &(index, mask) in &keying {
        let l = Arc::make_mut(&mut s.scene.layers[index]);
        let t = frame - l.start;
        key_mask_path(l, mask, t);
        l.masks_expanded = true;
    }
    s.mark();
    let n = keying.len();
    s.status = format!("Keyed the outline of {n} mask{} at frame {}.", plural(n), frame.round() as i64);
}

// ---- Layer > New Mask ----------------------------------------------------------------------------------

/// nextMaskName: "Mask n", the first not taken.
pub(crate) fn next_mask_name(masks: &[Json]) -> String {
    let mut n = masks.len() + 1;
    loop {
        let name = format!("Mask {n}");
        if !masks.iter().any(|m| m.as_object().is_some_and(|o| *o.text("name").to_str() == *name)) {
            return name;
        }
        n += 1;
    }
}

/// On each selected layer that takes masks, a mask as big as the layer, its
/// four corners to be moved from there. One undo step.
pub fn new_mask_on_selection(s: &mut State) {
    let frame = s.scene.frame;
    let scene = s.scene.clone();
    let mut targets: Vec<(usize, wavy_render::raster::Rect)> = Vec::new();
    for index in s.targets() {
        let l = &scene.layers[index];
        // The layers a Shape tool drag masks.
        if matches!(l.kind.as_bytes(), b"shape" | b"camera" | b"light" | b"empty" | b"audio" | b"group") || wavy_render::shape_is_parametric(l) || l.is_structure() {
            continue;
        }
        let box_ = s.renderer_ready().bounds(&scene, index, frame);
        if box_.is_empty() {
            continue;
        }
        targets.push((index, box_));
    }
    if targets.is_empty() {
        s.status = "Select the layers to mask: a picture, video, text, fill or Effect Layer.".into();
        return;
    }
    s.history.checkpoint(&s.scene);
    for &(index, b) in &targets {
        let l = Arc::make_mut(&mut s.scene.layers[index]);
        let points: Vec<Json> = [(b.x, b.y), (b.right(), b.y), (b.right(), b.bottom()), (b.x, b.bottom())]
            .iter()
            .map(|&corner| {
                let mut node = Object::new();
                node.insert("p", maskshapes::pair(corner));
                node.insert("in", maskshapes::pair((0.0, 0.0)));
                node.insert("out", maskshapes::pair((0.0, 0.0)));
                Json::Object(node)
            })
            .collect();
        let mut mask = Object::new();
        mask.insert("name", Json::String(next_mask_name(&l.masks).as_str().into()));
        mask.insert("points", Json::Array(points));
        mask.insert("enabled", Json::Bool(true));
        mask.insert("inverted", Json::Bool(false));
        mask.insert("expansion", Json::Double(0.0));
        mask.insert("feather", Json::Double(0.0));
        l.masks.push(Json::Object(mask));
        l.masks_expanded = true;
    }
    s.mark();
    let first = &s.scene.layers[targets[0].0];
    s.status = if targets.len() == 1 {
        let name = first.masks.last().and_then(Json::as_object).map(|o| o.text("name").to_str().into_owned()).unwrap_or_default();
        format!("{name} added to {}. Drag its corners in the viewer.", first.name.to_str())
    } else {
        format!("A new mask on each of {} layers.", targets.len())
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    fn node(x: f64, y: f64) -> Json {
        let mut n = Object::new();
        n.insert("p", maskshapes::pair((x, y)));
        Json::Object(n)
    }

    #[test]
    fn a_closed_outline_keeps_its_feather_points_where_they_lay() {
        // Four points, a feather point a quarter of the way along the segment from point 1 to point 2.
        let points: Vec<Json> = (0..4).map(|i| node(i as f64, 0.0)).collect();
        let reversed = maskshapes::reversed(&points, true);
        let to = feather_points_reversed(&reversed, true);
        // The order is now 0, 3, 2, 1: the segment from 1 to 2 became the one from 2 (now at index 2) to 1 (index 3),
        // and a quarter along the old one is three quarters along the new one.
        assert!((to(1.25) - 2.75).abs() < 1e-12, "{}", to(1.25));
        // The segment from point 3 back to point 0 is the one from 0 (index 0) to 3 (index 1), turned.
        assert!((to(3.5) - 0.5).abs() < 1e-12, "{}", to(3.5));
    }

    #[test]
    fn an_open_outline_swaps_its_segments() {
        let points: Vec<Json> = (0..3).map(|i| node(i as f64, 0.0)).collect();
        let reversed = maskshapes::reversed(&points, false);
        let to = feather_points_reversed(&reversed, false);
        // Segments 0 -> 1 and 1 -> 2 swap places; a place past the last point lands on the contour's start.
        assert!((to(0.25) - 1.75).abs() < 1e-12);
        assert!((to(1.5) - 0.5).abs() < 1e-12);
        assert_eq!(to(2.0), 0.0);
    }

    /// A layer with one closed mask of four points and a feather point on it.
    fn state_with_a_mask() -> State {
        let mut s = State::for_tests();
        let mut l = wavy_core::project::Layer::new();
        let mut m = Object::new();
        m.insert("closed", Json::Bool(true));
        m.insert("points", Json::Array((0..4).map(|i| node(i as f64 * 10.0, (i % 2) as f64 * 10.0)).collect()));
        let mut fp = Object::new();
        fp.insert("at", Json::Double(1.25));
        m.insert("featherPoints", Json::Array(vec![Json::Object(fp)]));
        l.masks.push(Json::Object(m));
        s.scene.layers.push(Arc::new(l));
        s.chosen = Some(0);
        s
    }

    fn mask(s: &State) -> Object {
        s.scene.layers[0].masks[0].as_object().cloned().unwrap()
    }

    #[test]
    fn the_menu_commands_change_the_masks_and_undo() {
        let mut s = state_with_a_mask();
        let before = mask(&s);
        reverse_mask_paths(&mut s);
        let after = mask(&s);
        // The points run the other way (0, 3, 2, 1) and the feather point stayed on its segment.
        let xs: Vec<f64> = points_of(&after, "points").iter().map(|p| maskshapes::point(p, "p").0).collect();
        assert_eq!(xs, vec![0.0, 30.0, 20.0, 10.0], "{}", s.status);
        let fp = points_of(&after, "featherPoints");
        assert!((fp[0].as_object().unwrap().double_or("at", -1.0) - 2.75).abs() < 1e-12);
        assert_eq!(s.status, "Reversed the outline of 1 mask.");
        // Undo puts it back, redo turns it again, and once more reversed is the first outline.
        s.undo();
        assert_eq!(mask(&s), before, "undo");
        s.redo();
        assert_eq!(mask(&s), after, "redo");
        reverse_mask_paths(&mut s);
        assert_eq!(mask(&s), before);
        // RotoBezier gives the handles, a second time takes the switch off again.
        toggle_roto_bezier(&mut s);
        assert!(mask(&s).bool_or("rotoBezier", false));
        let handles = points_of(&mask(&s), "points");
        assert!(handles.iter().any(|p| maskshapes::point(p, "out") != (0.0, 0.0)), "no handles were worked out");
        toggle_roto_bezier(&mut s);
        assert!(!mask(&s).bool_or("rotoBezier", true));
        // The feather points go, and a second try says so.
        remove_feather_points(&mut s);
        assert!(!mask(&s).contains("featherPoints"));
        assert!(s.status.starts_with("Took away 1 feather point"), "{}", s.status);
        remove_feather_points(&mut s);
        assert_eq!(s.status, "The chosen masks have no feather points to take away.");
    }

    #[test]
    fn the_mask_path_is_keyed_once_per_frame() {
        let mut s = state_with_a_mask();
        s.scene.frame = 10.0;
        key_mask_paths_at_playhead(&mut s);
        assert!(s.status.starts_with("Keyed the outline of 1 mask at frame 10"), "{}", s.status);
        let l = &s.scene.layers[0];
        let curve = maskshapes::path_curve(l, 0).expect("a Mask Path curve");
        assert_eq!(l.at(curve).unwrap().keys.keys().len(), 1);
        assert_eq!(points_of(&mask(&s), "shapes").len(), 1);
        // The same frame again keys nothing and says so.
        key_mask_paths_at_playhead(&mut s);
        assert_eq!(s.status, "Those outlines are keyed at this frame already.");
        // Another frame adds a second outline, the first kept.
        s.scene.frame = 20.0;
        key_mask_paths_at_playhead(&mut s);
        assert_eq!(points_of(&mask(&s), "shapes").len(), 2);
        let l = &s.scene.layers[0];
        assert_eq!(l.at(maskshapes::path_curve(l, 0).unwrap()).unwrap().keys.keys().len(), 2);
        // With no layer chosen, nothing is keyed.
        s.chosen = None;
        key_mask_paths_at_playhead(&mut s);
        assert_eq!(s.status, "Select a layer with masks to key their outlines.");
    }

    #[test]
    fn a_new_mask_covers_the_layer_and_takes_the_next_name() {
        let mut s = State::for_tests();
        s.scene.width = 100;
        s.scene.height = 60;
        let mut fill = wavy_core::project::Layer::new();
        fill.kind = "fill".into();
        fill.name = "Back".into();
        s.scene.layers.push(Arc::new(fill));
        s.chosen = Some(0);
        new_mask_on_selection(&mut s);
        assert_eq!(s.status, "Mask 1 added to Back. Drag its corners in the viewer.");
        let corners: Vec<(f64, f64)> = points_of(&mask(&s), "points").iter().map(|p| maskshapes::point(p, "p")).collect();
        assert_eq!(corners, vec![(-50.0, -30.0), (50.0, -30.0), (50.0, 30.0), (-50.0, 30.0)]);
        assert!(mask(&s).bool_or("enabled", false) && !mask(&s).bool_or("inverted", true));
        new_mask_on_selection(&mut s);
        assert_eq!(s.scene.layers[0].masks.len(), 2);
        assert!(s.status.starts_with("Mask 2 added to Back."), "{}", s.status);
        s.undo();
        assert_eq!(s.scene.layers[0].masks.len(), 1);
        // A shape layer takes no mask from this command.
        let mut shape = wavy_core::project::Layer::new();
        shape.kind = "shape".into();
        s.scene.layers.push(Arc::new(shape));
        s.chosen = Some(1);
        new_mask_on_selection(&mut s);
        assert_eq!(s.status, "Select the layers to mask: a picture, video, text, fill or Effect Layer.");
    }

    #[test]
    fn feather_points_without_a_place_on_the_outline_go() {
        let mut o = Object::new();
        let mut kept = Object::new();
        kept.insert("at", Json::Double(1.5));
        let mut gone = Object::new();
        gone.insert("at", Json::Double(-1.0));
        o.insert("featherPoints", Json::Array(vec![Json::Object(kept), Json::Object(gone)]));
        move_feather_points(&mut o, &|along| along + 1.0);
        let left = points_of(&o, "featherPoints");
        assert_eq!(left.len(), 1);
        assert_eq!(left[0].as_object().unwrap().double_or("at", 0.0), 2.5);
        move_feather_points(&mut o, &|_| -1.0);
        assert!(!o.contains("featherPoints"));
    }
}
