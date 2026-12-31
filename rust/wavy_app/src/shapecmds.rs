//! The Layer menu's commands on shape outlines: Reverse Path Direction and
//! Masks to Shape Layer (main.cpp's Editor::reverseShapePaths and
//! masksToShapeLayer). The outlines come from `wavy_render` -- the shape
//! before its modifiers, the masks as they stand at the playhead -- and what
//! is left to do here is to put them where the menu says.

use std::sync::Arc;

use wavy_core::project::{Color, Json, Layer, Object, Wtf8};

use crate::app::State;

fn plural(n: usize) -> &'static str {
    if n == 1 {
        ""
    } else {
        "s"
    }
}

// ---- Layer > Reverse Path Direction -------------------------------------------------------------

/// Each selected shape's outline the other way round: where Trim Paths starts
/// drawing and which way it goes, which way dashes march. A generated shape
/// (rectangle, ellipse, polygon, star) is turned into its points first, its
/// modifiers kept. One undo step.
pub fn reverse_path_direction(s: &mut State) {
    let frame = s.scene.frame;
    let mut turned: Vec<(usize, Vec<Json>)> = Vec::new();
    for index in s.targets() {
        let l = &s.scene.layers[index];
        if l.kind != "shape" && !wavy_render::shape_is_parametric(l) {
            continue;
        }
        let points = wavy_render::shape_reversed_outline(&s.scene, index, frame);
        if !points.is_empty() {
            turned.push((index, points));
        }
    }
    if turned.is_empty() {
        s.status = "Select a shape layer to reverse its path.".into();
        return;
    }
    s.history.checkpoint(&s.scene);
    for (index, points) in &turned {
        let l = Arc::make_mut(&mut s.scene.layers[*index]);
        if !wavy_render::shape_is_points(l) {
            l.shape_closed = true;
            l.kind = Wtf8::from("shape");
            l.shape_kind = Wtf8::from("path");
        }
        l.shape_points = points.clone();
        // Every outline its Path keys hold turns too, so they go on blending
        // point for point.
        let closed = l.shape_closed;
        if let Some(Json::Array(outlines)) = l.extra.get_mut("pathOutlines") {
            for outline in outlines.iter_mut() {
                let turned = wavy_render::shape_reversed_points(outline.as_array().unwrap_or(&[]), closed);
                *outline = Json::Array(turned);
            }
        }
    }
    s.mark();
    let n = turned.len();
    s.status = format!("{n} shape{} now run{} the other way.", plural(n), if n == 1 { "s" } else { "" });
}

// ---- Layer > Masks to Shape Layer ---------------------------------------------------------------

/// shapeLayerLike: a shape layer placed, timed, parented and moving as
/// `source` is, drawing none of what the source draws: a closed outline (none
/// yet) filled white, no stroke, masks, effects or footage.
pub(crate) fn shape_layer_like(source: &Layer) -> Layer {
    use wavy_core::project::{slot, Picture, PLACING};
    let mut shape = source.clone();
    shape.id = Layer::new().id;
    shape.kind = Wtf8::from("shape");
    shape.shape_kind = Wtf8::from("path");
    shape.shape_points.clear();
    shape.named_by_hand = true;
    shape.shape_closed = true;
    shape.shape_fill = true;
    shape.color = Color::WHITE;
    shape.stroke_width = 0.0;
    shape.visible = true;
    shape.isolated = false;
    shape.locked = false;
    shape.blend_mode = Wtf8::from("normal");
    // Placed, timed and moved as the layer is; what it draws is its own.
    shape.picture = Picture::None;
    shape.path = Wtf8::new();
    shape.pending_video_duration = false;
    shape.time_remap = false;
    shape.frame_blend = 0;
    shape.masks.clear();
    shape.track_matte_id = Wtf8::new();
    shape.track_matte_inverted = false;
    shape.applied_effects = Object::new();
    shape.hidden_effects = Object::new();
    shape.surface_effects = Object::new();
    shape.effect_order.clear();
    shape.character_animation = Object::new();
    shape.text_strokes.clear();
    shape.text_stroke_only = false;
    shape.blur = 0.0;
    shape.glow = 0.0;
    shape.shadow = 0.0;
    shape.repeater_enabled = false;
    shape.particles = Object::new();
    shape.particles_on = false;
    shape.tracks.clear();
    shape.main_anchor_x = 0.0;
    shape.main_anchor_y = 0.0;
    shape.main_scale_x = 1.0;
    shape.main_scale_y = 1.0;
    shape.main_rotation = 0.0;
    // The shape's own properties start as a new layer's; an Orientation is of where it stands.
    let plain = Layer::new();
    for i in (slot::SHAPE_WIDTH..slot::COUNT).filter(|i| !PLACING.contains(i)) {
        shape.p[i] = plain.p[i].clone();
    }
    let curves: Vec<Wtf8> = shape.extra_curve_ids.clone();
    for curve in curves {
        if !curve.to_str().starts_with("Xform/") {
            shape.remove_extra(&curve);
        }
    }
    shape
}

/// The selected layers' masks drawn as a shape layer above each -- placed,
/// timed, parented and moving as the layer does -- one outline a mask, filled;
/// a roto to fill, stroke or trim. A mask Track Mask has carried stands where
/// it is at the playhead. One undo step.
pub fn masks_to_shape_layer(s: &mut State) {
    let frame = s.scene.frame;
    let mut plan: Vec<(usize, tiny_skia::Path, bool)> = Vec::new();
    let mut flat = 0;
    for index in s.targets() {
        let l = &s.scene.layers[index];
        if l.masks.is_empty() {
            continue;
        }
        if l.three_d {
            flat += 1;
            continue;
        }
        if let Some((path, closed)) = wavy_render::masks_outline_in_main(&s.scene, index, frame) {
            plan.push((index, path, closed));
        }
    }
    if plan.is_empty() {
        s.status = if flat > 0 {
            "Masks to Shape Layer works on 2D layers: a 3D layer is seen through the camera.".into()
        } else {
            "Select a layer with masks to make a shape layer of them.".into()
        };
        return;
    }
    s.history.checkpoint(&s.scene);
    // From the bottom up, so each insertion leaves the places still to come alone.
    plan.sort_by(|a, b| b.0.cmp(&a.0));
    let mut made: Vec<Wtf8> = Vec::new();
    for (index, path, closed) in &plan {
        let mut shape = shape_layer_like(&s.scene.layers[*index]);
        shape.name = Wtf8::from(format!("{} Masks", s.scene.layers[*index].name.to_str()));
        shape.shape_closed = *closed;
        made.push(shape.id.clone());
        s.scene.layers.insert(*index, Arc::new(shape));
        // Its points: the outline back through the transform it is drawn with.
        if let Some(points) = wavy_render::outline_as_layer_points(&s.scene, *index, frame, path) {
            Arc::make_mut(&mut s.scene.layers[*index]).shape_points = points;
        }
    }
    s.keys.clear();
    s.picked = s.scene.layers.iter().enumerate().filter(|(_, l)| made.contains(&l.id)).map(|(i, _)| i).collect();
    s.chosen = s.picked.iter().next().copied();
    s.mark();
    let n = made.len();
    s.status = format!("{n} shape layer{} made from the masks, above the layer{} {} came from.", plural(n), plural(n), if n == 1 { "it" } else { "they" });
}

#[cfg(test)]
mod tests {
    use super::*;
    use wavy_core::project::slot;

    fn pair(x: f64, y: f64) -> Json {
        Json::Array(vec![Json::Double(x), Json::Double(y)])
    }

    fn node(x: f64, y: f64, inn: (f64, f64), out: (f64, f64)) -> Json {
        let mut o = Object::new();
        o.insert("p", pair(x, y));
        o.insert("in", pair(inn.0, inn.1));
        o.insert("out", pair(out.0, out.1));
        Json::Object(o)
    }

    fn places(points: &[Json]) -> Vec<(f64, f64)> {
        points.iter().map(|p| wavy_render::maskshapes::point(p, "p")).collect()
    }

    fn handles(points: &[Json], key: &str) -> Vec<(f64, f64)> {
        points.iter().map(|p| wavy_render::maskshapes::point(p, key)).collect()
    }

    /// What is made of a layer stands where that stands, Orientation and all, and is a new shape
    /// otherwise.
    #[test]
    fn a_shape_made_of_a_layer_is_turned_as_it_is() {
        let mut l = Layer::new();
        (l.kind, l.three_d) = ("text".into(), true);
        for (p, v) in [(slot::ROTATION_X, 20.0), (slot::ORIENTATION_X, 10.0), (slot::ORIENTATION_Z, 300.0), (slot::SHAPE_WIDTH, 777.0), (slot::SHAPE_TWIST, 40.0)] {
            l.p[p].base = v;
        }
        let new = Layer::new();
        for made in [shape_layer_like(&l), crate::trace::outline_layer(&l)] {
            assert_eq!([slot::ROTATION_X, slot::ORIENTATION_X, slot::ORIENTATION_Y, slot::ORIENTATION_Z].map(|p| made.p[p].base), [20.0, 10.0, 0.0, 300.0]);
            assert_eq!([slot::SHAPE_WIDTH, slot::SHAPE_TWIST].map(|p| made.p[p].base), [slot::SHAPE_WIDTH, slot::SHAPE_TWIST].map(|p| new.p[p].base));
        }
    }

    #[test]
    fn a_path_runs_the_other_way_and_back_again() {
        let mut s = State::for_tests();
        let mut shape = Layer::new();
        shape.kind = "shape".into();
        shape.shape_kind = "path".into();
        shape.shape_closed = true;
        shape.shape_points = vec![node(0.0, 0.0, (0.0, 0.0), (5.0, 0.0)), node(10.0, 0.0, (-5.0, 0.0), (0.0, 0.0)), node(10.0, 10.0, (0.0, 0.0), (0.0, 0.0))];
        s.scene.layers.push(Arc::new(shape));
        s.chosen = Some(0);
        reverse_path_direction(&mut s);
        assert_eq!(s.status, "1 shape now runs the other way.");
        let now = &s.scene.layers[0].shape_points;
        // A loop keeps its first point; the rest come back to front, handles traded.
        assert_eq!(places(now), vec![(0.0, 0.0), (10.0, 10.0), (10.0, 0.0)]);
        assert_eq!(handles(now, "in"), vec![(5.0, 0.0), (0.0, 0.0), (0.0, 0.0)]);
        assert_eq!(handles(now, "out"), vec![(0.0, 0.0), (0.0, 0.0), (-5.0, 0.0)]);
        // Twice is what it was.
        let before = places(&s.scene.layers[0].shape_points);
        reverse_path_direction(&mut s);
        assert_eq!(places(&s.scene.layers[0].shape_points), vec![(0.0, 0.0), (10.0, 0.0), (10.0, 10.0)]);
        s.undo();
        assert_eq!(places(&s.scene.layers[0].shape_points), before);
    }

    #[test]
    fn an_open_line_starts_at_its_end() {
        let mut s = State::for_tests();
        let mut shape = Layer::new();
        shape.kind = "shape".into();
        shape.shape_kind = "path".into();
        shape.shape_closed = false;
        shape.shape_points = vec![node(0.0, 0.0, (0.0, 0.0), (0.0, 0.0)), node(5.0, 0.0, (0.0, 0.0), (0.0, 0.0)), node(5.0, 5.0, (0.0, 0.0), (0.0, 0.0))];
        s.scene.layers.push(Arc::new(shape));
        s.chosen = Some(0);
        reverse_path_direction(&mut s);
        assert_eq!(places(&s.scene.layers[0].shape_points), vec![(5.0, 5.0), (5.0, 0.0), (0.0, 0.0)]);
        assert!(!s.scene.layers[0].shape_closed);
    }

    #[test]
    fn a_generated_shape_becomes_its_points_reversed() {
        let mut s = State::for_tests();
        let mut rect = Layer::new();
        rect.kind = "shape".into();
        rect.shape_kind = "rect".into();
        rect.p[slot::SHAPE_WIDTH].base = 100.0;
        rect.p[slot::SHAPE_HEIGHT].base = 60.0;
        s.scene.layers.push(Arc::new(rect));
        s.chosen = Some(0);
        let forwards = wavy_render::shape_outline(&s.scene, 0, 0.0).map(|p| wavy_render::shape_points_from_path(&p)).unwrap();
        reverse_path_direction(&mut s);
        let l = &s.scene.layers[0];
        assert!(wavy_render::shape_is_points(l) && l.shape_closed);
        let backwards = places(&l.shape_points);
        let mut again = places(&forwards);
        // The first point stays, the others come back to front.
        let first = again.remove(0);
        again.reverse();
        again.insert(0, first);
        assert_eq!(backwards, again);
        // A layer that is no shape is left alone.
        let mut text = Layer::new();
        text.kind = "text".into();
        s.scene.layers.push(Arc::new(text));
        s.chosen = Some(1);
        reverse_path_direction(&mut s);
        assert_eq!(s.status, "Select a shape layer to reverse its path.");
    }

    #[test]
    fn the_masks_become_a_shape_layer_above_where_they_stood() {
        let mut s = State::for_tests();
        s.scene.width = 200;
        s.scene.height = 100;
        let mut back = Layer::new();
        back.kind = "fill".into();
        back.name = "Back".into();
        back.p[slot::POSITION_X].base = 120.0;
        back.p[slot::POSITION_Y].base = 40.0;
        back.p[slot::ROTATION].base = 30.0;
        back.start = 0.0;
        back.duration = 30.0;
        let mut mask = Object::new();
        mask.insert("name", Json::String("Mask 1".into()));
        mask.insert("closed", Json::Bool(true));
        mask.insert("enabled", Json::Bool(true));
        let corners = [(-20.0, -10.0), (20.0, -10.0), (20.0, 10.0), (-20.0, 10.0)];
        mask.insert("points", Json::Array(corners.iter().map(|&(x, y)| node(x, y, (0.0, 0.0), (0.0, 0.0))).collect()));
        back.masks.push(Json::Object(mask));
        s.scene.layers.push(Arc::new(back));
        s.chosen = Some(0);
        masks_to_shape_layer(&mut s);
        assert_eq!(s.status, "1 shape layer made from the masks, above the layer it came from.");
        assert_eq!(s.scene.layers.len(), 2);
        let (shape, source) = (&s.scene.layers[0], &s.scene.layers[1]);
        assert_eq!(shape.name.to_str(), "Back Masks");
        assert!(shape.kind == "shape" && shape.shape_fill && shape.shape_closed && shape.masks.is_empty());
        assert_eq!(shape.stroke_width, 0.0);
        assert_eq!(source.kind.to_str(), "fill");
        assert_eq!(source.masks.len(), 1);
        assert_eq!((s.chosen, s.picked.len()), (Some(0), 1));
        // Seen in the Main, the shape lies where the mask does.
        let frames = wavy_core::project::frame::Frames::new(&s.scene);
        let world = frames.world_transform(0, 0.0);
        let drawn = wavy_render::shape_outline(&s.scene, 0, 0.0).unwrap();
        let (want, closed) = wavy_render::masks_outline_in_main(&s.scene, 1, 0.0).unwrap();
        assert!(closed);
        let seen: Vec<(f64, f64)> = drawn.points().iter().map(|p| world.map(f64::from(p.x), f64::from(p.y))).collect();
        assert_eq!(seen.len(), want.points().len());
        for (got, p) in seen.iter().zip(want.points()) {
            assert!((got.0 - f64::from(p.x)).abs() < 1e-3 && (got.1 - f64::from(p.y)).abs() < 1e-3, "{got:?} against {p:?}");
        }
        // One undo takes it back.
        s.undo();
        assert_eq!(s.scene.layers.len(), 1);
        // A layer without masks makes nothing.
        s.scene.layers = vec![Arc::new(Layer::new())];
        s.chosen = Some(0);
        masks_to_shape_layer(&mut s);
        assert_eq!(s.status, "Select a layer with masks to make a shape layer of them.");
    }
}
