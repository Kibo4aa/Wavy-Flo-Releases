//! A layer's masks (engine.cpp): each an outline of points with handles,
//! grown or shrunk by its Expansion (expandContourPath), turned inside out
//! within the layer's box when inverted (expandedMaskPath). Without a
//! feather they cut the layer as the painter's clip does, every enabled
//! mask narrowing it further, edges antialiased; once one feathers, all of
//! them are a matte worked out over the layer's raster (applyFeatheredMasks)
//! by wavy_core's feather.rs and laid by matte.rs, as the Qt program does.

use tiny_skia::{FillRule, Mask, Paint, PathBuilder, Pixmap, Transform as Sk};
use wavy_core::project::frame::Frames;
use wavy_core::project::transform::Transform;
use wavy_core::project::{Json, Layer, Object, Wtf8};

use crate::raster::Rect;
use crate::shapes::{built, from_points, pair, Step};
use crate::Placed;

/// The layer's masks as objects -- but the one Text Along Path stands the
/// letters on, which guides them and does not cut.
fn masks(l: &Layer) -> impl Iterator<Item = (usize, &Object)> {
    let guide = crate::textpath::stood_mask(l);
    l.masks.iter().enumerate().filter_map(move |(i, m)| m.as_object().filter(|_| Some(i) != guide).map(|o| (i, o)))
}

fn enabled(mask: &Object) -> bool {
    mask.bool_or("enabled", true)
}

/// How a mask meets the masks above it (maskJoinOf): Add and Lighten join it
/// to them, Subtract takes its shape away, Intersect and Darken keep only
/// where it overlaps them, Difference keeps what one or the other covers but
/// not both, None leaves the mask out.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Join {
    Add,
    Subtract,
    Intersect,
    Lighten,
    Darken,
    Difference,
    None,
}

fn join_of(mask: &Object) -> Join {
    let mode = match mask.get("mode") {
        Some(Json::String(m)) => m.to_str().into_owned(),
        _ => (if mask.bool_or("inverted", false) { "Subtract" } else { "Add" }).to_string(),
    };
    match mode.as_str() {
        "Subtract" => Join::Subtract,
        "Intersect" => Join::Intersect,
        "Lighten" => Join::Lighten,
        "Darken" => Join::Darken,
        "Difference" => Join::Difference,
        "None" => Join::None,
        _ => Join::Add,
    }
}

/// maskInsideOut: whether the shape is turned inside out before it meets the
/// others. The Inverted switch is how the timeline shows Subtract, so a
/// Subtract mask takes its shape away whichever way the switch stands.
fn inside_out(mask: &Object, join: Join) -> bool {
    join != Join::Subtract && mask.bool_or("inverted", false)
}

/// maskCuts: switched on and not None.
fn cuts(mask: &Object) -> bool {
    enabled(mask) && join_of(mask) != Join::None
}

/// maskJoinBrings: the joins a chain of clips cannot follow, each clip only
/// ever taking more away.
fn brings(join: Join) -> bool {
    matches!(join, Join::Add | Join::Lighten | Join::Difference)
}

/// The matte after a mask meets it where the shape covers `cover` (0..255):
/// Subtract takes the shape away at its opacity; the others bring the shape
/// (inside out, if it is turned) at its opacity.
fn joined(join: Join, inside_out: bool, opacity: i32, now: i32, cover: i32) -> i32 {
    if join == Join::Subtract {
        let taken = (cover * opacity + 127) / 255;
        return (now * (255 - taken) + 127) / 255;
    }
    let brought = ((if inside_out { 255 - cover } else { cover }) * opacity + 127) / 255;
    match join {
        Join::Add => 255.min(now + brought),
        Join::Lighten => now.max(brought),
        Join::Darken => now.min(brought),
        Join::Intersect => (now * brought + 127) / 255,
        Join::Difference => (now - brought).abs(),
        _ => now,
    }
}

/// maskCurveMeets: whether a mask's own curve for `what` (feather, opacity),
/// where it has one, ever meets `test` -- an expression could take it anywhere.
fn curve_meets(l: &Layer, index: usize, what: &str, test: impl Fn(f64) -> bool) -> bool {
    if l.extra_curve_ids.is_empty() {
        return false;
    }
    let Some(curve) = l.find_extra(&Wtf8::from(format!("Mask/{index}/{what}"))).and_then(|c| l.at(c)) else { return false };
    if curve.has_expression() {
        return true;
    }
    let keys = curve.keys.keys();
    if keys.is_empty() {
        return test(curve.base);
    }
    keys.iter().any(|k| test(k.value))
}

/// hasFeatheredMask: whether the masks need a matte -- a picture of where they
/// let the layer show -- rather than a chain of clips: a feather softens an
/// edge, a mask is partly see-through, has feather points, or joins the ones
/// above it (Add, Lighten, Difference).
pub fn has_feathered(l: &Layer) -> bool {
    let mut first = true;
    for (index, mask) in masks(l) {
        if !cuts(mask) {
            continue;
        }
        if mask.double_or("feather", 0.0) > 0.0 || mask.double_or("opacity", 100.0) < 99.99 {
            return true;
        }
        if crate::featherpts::widest(mask) > 0.0 {
            return true;
        }
        if curve_meets(l, index, "feather", |v| v > 0.0) || curve_meets(l, index, "opacity", |v| v < 0.9999) {
            return true;
        }
        if !first && brings(join_of(mask)) {
            return true;
        }
        first = false;
    }
    false
}

/// Whether any mask is on.
pub fn any(l: &Layer) -> bool {
    masks(l).any(|(_, m)| enabled(m))
}

/// expandContourPath: the outline grown outward by `expansion` (inward
/// when negative), each corner moved along its two edges' normals.
fn expand_contour(points: &[Json], expansion: f64, closed: bool) -> Vec<Step> {
    let mut steps = Vec::new();
    if points.is_empty() {
        return steps;
    }
    if expansion.abs() < 1e-5 {
        from_points(points, closed, &mut steps);
        return steps;
    }
    let at = |n: &Json, key: &str| pair(n.as_object().and_then(|o| o.get(key)));
    let mut subpaths: Vec<Vec<&Json>> = Vec::new();
    let mut current: Vec<&Json> = Vec::new();
    for node in points {
        if node.as_object().is_some_and(|o| o.bool_or("break", false)) && !current.is_empty() {
            subpaths.push(std::mem::take(&mut current));
        }
        current.push(node);
    }
    if !current.is_empty() {
        subpaths.push(current);
    }
    for nodes in subpaths {
        let n = nodes.len();
        if n < 2 {
            let owned: Vec<Json> = nodes.iter().map(|&j| j.clone()).collect();
            from_points(&owned, closed, &mut steps);
            continue;
        }
        let pts: Vec<(f64, f64)> = nodes.iter().map(|n| at(n, "p")).collect();
        let mut signed_area = 0.0;
        for i in 0..n {
            let (p0, p1) = (pts[i], pts[(i + 1) % n]);
            signed_area += p0.0 * p1.1 - p1.0 * p0.1;
        }
        let normals: Vec<(f64, f64)> = (0..n)
            .map(|i| {
                let (p0, p1) = (pts[i], pts[(i + 1) % n]);
                let (dx, dy) = (p1.0 - p0.0, p1.1 - p0.1);
                let len = dx.hypot(dy);
                if len > 1e-6 {
                    if signed_area >= 0.0 {
                        (dy / len, -dx / len)
                    } else {
                        (-dy / len, dx / len)
                    }
                } else {
                    (0.0, 0.0)
                }
            })
            .collect();
        let moved: Vec<(f64, f64)> = (0..n)
            .map(|i| {
                let (a, b) = (normals[(i + n - 1) % n], normals[i]);
                let dot = a.0 * b.0 + a.1 * b.1;
                let miter = 4f64.min(1.0 / 0.1f64.max(1.0 + dot));
                (pts[i].0 + expansion * miter * (a.0 + b.0), pts[i].1 + expansion * miter * (a.1 + b.1))
            })
            .collect();
        steps.push(Step::Move(moved[0].0, moved[0].1));
        for i in 1..n + usize::from(closed) {
            let (pi, ci) = ((i - 1) % n, i % n);
            let (a, b) = (moved[pi], moved[ci]);
            let (out, inn) = (at(nodes[pi], "out"), at(nodes[ci], "in"));
            if out == (0.0, 0.0) && inn == (0.0, 0.0) {
                steps.push(Step::Line(b.0, b.1));
            } else {
                steps.push(Step::Cubic(a.0 + out.0, a.1 + out.1, b.0 + inn.0, b.1 + inn.1, b.0, b.1));
            }
        }
        if closed {
            steps.push(Step::Close);
        }
    }
    steps
}

/// A mask's Expansion: its own, or its keyed curve's at the layer's frame.
fn expansion_of(mask: &Object, l: &Layer, frames: &Frames, li: usize, t: f64) -> f64 {
    if let Some(v) = mask.get("expansion") {
        return v.to_double(0.0);
    }
    // Looked up by its name, as engine.cpp does.
    let name = mask.get("name").map(Json::to_text);
    for (m, other) in masks(l) {
        if other.get("name").map(Json::to_text) == name {
            if let Some(c) = l.find_extra(&Wtf8::from(format!("Mask/{m}/expansion"))) {
                return frames.value(li, c as i32, t);
            }
            break;
        }
    }
    0.0
}

/// A keyed mask setting (`Mask/<i>/<what>`) at the layer's frame, else the
/// mask's own.
fn keyed(index: usize, what: &str, l: &Layer, frames: &Frames, li: usize, t: f64, own: f64) -> f64 {
    match l.find_extra(&Wtf8::from(format!("Mask/{index}/{what}"))) {
        Some(c) => frames.value(li, c as i32, t),
        None => own,
    }
}

/// The mask's points as they cut at the layer's frame: its keyed Mask Path,
/// moved by its offsets.
fn points_now(l: &Layer, index: usize, mask: &Object, frames: &Frames, li: usize, t: f64) -> Vec<Json> {
    let points = crate::maskshapes::points_at(l, index, t);
    crate::maskshapes::moved(&points, crate::maskshapes::offset_at(l, mask, frames, li, t))
}

/// The outline a mask cuts along, in the layer's space (before its main
/// transform).
fn outline(points: &[Json], expansion: f64) -> Vec<Step> {
    let expansion = expansion.clamp(-10000.0, 10000.0);
    let mut steps = Vec::new();
    if expansion == 0.0 {
        from_points(points, true, &mut steps);
        return steps;
    }
    expand_contour(points, expansion, true)
}

/// The path of `steps` placed by `place`.
fn path_of(steps: &[Step], place: &Placed) -> Option<tiny_skia::Path> {
    built(steps, 0.0, place).finish()
}

/// The masks as the painter's clip, in the frame's pixels (`world` the layer's
/// space to the Main's, `view` on to pixels). While each only takes more away
/// -- the first, and any Subtract, Intersect or Darken after it -- one clip a
/// mask, the layer's box less the outline for one turned inside out, all
/// multiplied together; otherwise they are joined as their modes say (maskClips).
/// `None` when no mask cuts.
#[allow(clippy::too_many_arguments)]
pub fn hard_mask(l: &Layer, frames: &Frames, li: usize, t: f64, world: &Transform, view: Sk, bounds: Rect, width: u32, height: u32) -> Option<Mask> {
    let place = Placed { world, view };
    let transform = place.affine();
    // Those that cut: on, not None, with an outline.
    let cutting: Vec<(&Object, Vec<Json>)> = masks(l)
        .filter(|(_, m)| cuts(m))
        .map(|(index, m)| (m, points_now(l, index, m, frames, li, t)))
        .filter(|(_, points)| !points.is_empty())
        .collect();
    let chain = cutting.iter().skip(1).all(|(m, _)| !brings(join_of(m)));
    let mut clip: Option<Mask> = None;
    let mut matte: Option<Vec<u8>> = None;
    for (mask, points) in &cutting {
        let join = join_of(mask);
        let expansion = expansion_of(mask, l, frames, li, t);
        let steps = outline(points, expansion);
        let mut one = Mask::new(width, height)?;
        if let Some(path) = path_of(&steps, &place) {
            one.fill_path(&path, FillRule::EvenOdd, true, transform);
        }
        if !chain {
            // Joined as their modes say, a byte a pixel.
            let out = inside_out(mask, join);
            let now = matte.get_or_insert_with(|| {
                let start = if matches!(join, Join::Subtract | Join::Intersect | Join::Darken) { 255 } else { 0 };
                vec![start; (width * height) as usize]
            });
            for (m, cover) in now.iter_mut().zip(one.data()) {
                *m = joined(join, out, 255, i32::from(*m), i32::from(*cover)) as u8;
            }
            continue;
        }
        if join == Join::Subtract || mask.bool_or("inverted", false) {
            // The layer's box less the outline.
            let mut b = Mask::new(width, height)?;
            let mut pb = PathBuilder::new();
            place.move_to(&mut pb, bounds.x, bounds.y);
            place.line_to(&mut pb, bounds.right(), bounds.y);
            place.line_to(&mut pb, bounds.right(), bounds.bottom());
            place.line_to(&mut pb, bounds.x, bounds.bottom());
            pb.close();
            if let Some(path) = pb.finish() {
                b.fill_path(&path, FillRule::Winding, true, transform);
            }
            for (o, inside) in b.data_mut().iter_mut().zip(one.data()) {
                *o = (u32::from(*o) * u32::from(255 - inside) / 255) as u8;
            }
            one = b;
        }
        clip = Some(match clip {
            None => one,
            Some(mut c) => {
                for (o, m) in c.data_mut().iter_mut().zip(one.data()) {
                    *o = ((u32::from(*o) * u32::from(*m) + 127) / 255) as u8;
                }
                c
            }
        });
    }
    if let Some(bytes) = matte {
        let mut all = Mask::new(width, height)?;
        all.data_mut().copy_from_slice(&bytes);
        return Some(all);
    }
    clip
}

/// applyFeatheredMasks: the masks as a matte over the layer's raster
/// (`logical` its place in the layer's space, `scale` its pixels a unit), each
/// with its feather points worked in, feathered as far as its Feather says,
/// faded by its Opacity, and joined to the ones above it as its mode says; the
/// raster is laid over by it.
pub fn feather(raster: &mut Pixmap, l: &Layer, frames: &Frames, li: usize, t: f64, logical: Rect, scale: f64) {
    let (w, h) = (raster.width() as i32, raster.height() as i32);
    let cutting: Vec<(usize, &Object)> = masks(l).filter(|(_, m)| cuts(m)).collect();
    if cutting.is_empty() {
        return;
    }
    // The matte while it is joined, a byte a pixel: 0 hides the layer, 255
    // shows it. Beyond the reach of every mask it is one value throughout,
    // `beyond`: Intersect, Darken and Subtract start from the whole layer and
    // take from it; Add, Lighten and Difference bring what they cover to nothing.
    let first_join = join_of(cutting[0].1);
    let mut beyond: i32 = if matches!(first_join, Join::Subtract | Join::Intersect | Join::Darken) { 255 } else { 0 };
    let mut matte = vec![beyond as u8; (w * h) as usize];
    let mut affected: Option<(i32, i32, i32, i32)> = None;
    for (index, mask) in cutting {
        let join = join_of(mask);
        let out = inside_out(mask, join);
        let points = points_now(l, index, mask, frames, li, t);
        if points.is_empty() {
            continue;
        }
        let feather_value = keyed(index, "feather", l, frames, li, t, mask.double_or("feather", 0.0));
        let opacity = match l.find_extra(&Wtf8::from(format!("Mask/{index}/opacity"))) {
            Some(c) => frames.value(li, c as i32, t) * 100.0,
            None => mask.double_or("opacity", 100.0),
        };
        let expansion = keyed(index, "expansion", l, frames, li, t, mask.double_or("expansion", 0.0));
        let steps = outline(&points, expansion);
        let feather = feather_value.clamp(0.0, 10000.0) * scale;
        let opacity = (opacity / 100.0).clamp(0.0, 1.0);
        let opacity = (opacity * 255.0).round() as i32;
        // Into the raster's pixels.
        let into = Transform::from_translate(-logical.x, -logical.y).then(&Transform::from_scale(scale, scale));
        let place = Placed { world: &into, view: Sk::identity() };
        // In the raster's pixels: a flat transform is the path's to carry.
        let path = path_of(&steps, &place).and_then(|p| p.transform(place.affine()));
        // The blur is limited to the boundary's neighbourhood; feather points
        // reach out of the mask by their widest outward width.
        let pad = 2.0 * feather + 4.0 + crate::featherpts::reach(mask).max(0.0) * scale;
        let roi = path.as_ref().map(|path| {
            let b = path.bounds();
            Rect::new(f64::from(b.left()) - pad, f64::from(b.top()) - pad, f64::from(b.width()) + 2.0 * pad, f64::from(b.height()) + 2.0 * pad)
                .aligned()
                .intersected(&Rect::new(0.0, 0.0, f64::from(w), f64::from(h)))
        });
        let (rx, ry, rw, rh) = roi.map_or((0, 0, 0, 0), |r| (r.x as i32, r.y as i32, r.w as i32, r.h as i32));
        if let (Some(path), true) = (path.as_ref(), rw > 0 && rh > 0) {
            affected = Some(match affected {
                None => (rx, ry, rx + rw, ry + rh),
                Some((l0, t0, r0, b0)) => (l0.min(rx), t0.min(ry), r0.max(rx + rw), b0.max(ry + rh)),
            });
            // How much of each pixel there the shape covers.
            let mut drawn = Pixmap::new(rw as u32, rh as u32).expect("a part of the raster");
            let mut white = Paint::default();
            white.set_color(tiny_skia::Color::WHITE);
            white.anti_alias = true;
            drawn.fill_path(path, &white, FillRule::EvenOdd, Sk::from_translate(-(rx as f32), -(ry as f32)), None);
            let mut plane: Vec<u8> = drawn.data().chunks_exact(4).map(|p| p[3]).collect();
            // Feather points: the outline's own widths, out of it or into it.
            if crate::featherpts::widest(mask) > 0.0 {
                let to_roi = |p: (f64, f64)| ((p.0 - logical.x) * scale - f64::from(rx), (p.1 - logical.y) * scale - f64::from(ry));
                let rings = crate::featherpts::flatten(&steps, &to_roi);
                let marks: Vec<((f64, f64), f64)> = mask
                    .get("featherPoints")
                    .and_then(Json::as_array)
                    .unwrap_or(&[])
                    .iter()
                    .filter_map(Json::as_object)
                    .filter_map(|fp| {
                        let (spot, _) = crate::featherpts::outline_place(&points, fp.double_or("at", 0.0), true)?;
                        Some((to_roi(spot), fp.double_or("width", 0.0).clamp(-10000.0, 10000.0) * scale))
                    })
                    .collect();
                crate::featherpts::along_outline(&mut plane, rw as usize, rh as usize, &rings, &marks);
            }
            let cover: Vec<u8> = if feather > 0.0 {
                let mut source = vec![0u8; plane.len() * 4];
                for (px, a) in source.chunks_exact_mut(4).zip(&plane) {
                    px.fill(*a);
                }
                let mut blurred = vec![0u8; plane.len() * 4];
                // SAFETY: both are rw x rh 32-bit pixels.
                unsafe {
                    wavy_core::feather::mask_feather(source.as_ptr(), rw as isize * 4, rw, rh, feather, false, false, blurred.as_mut_ptr(), rw as isize * 4, crate::effects::rows())
                };
                blurred.chunks_exact(4).map(|p| p[3]).collect()
            } else {
                plane
            };
            for y in 0..rh {
                let row = ((ry + y) * w + rx) as usize;
                for x in 0..rw as usize {
                    let at = row + x;
                    matte[at] = joined(join, out, opacity, i32::from(matte[at]), i32::from(cover[y as usize * rw as usize + x])) as u8;
                }
            }
        }
        // Beyond its reach the shape covers nothing, which changes the matte
        // only for a mask turned inside out, or one keeping only where it
        // overlaps.
        if joined(join, out, opacity, 0, 0) != 0 || joined(join, out, opacity, 255, 0) != 255 {
            for y in 0..h {
                let across = rw > 0 && rh > 0 && y >= ry && y < ry + rh;
                for x in 0..w {
                    if !across || x < rx || x >= rx + rw {
                        let at = (y * w + x) as usize;
                        matte[at] = joined(join, out, opacity, i32::from(matte[at]), 0) as u8;
                    }
                }
            }
            beyond = joined(join, out, opacity, beyond, 0);
        }
    }
    // Beyond every mask's reach: the layer as it is (255), nothing (0), or -- a
    // see-through mask turned inside out -- something between, which every
    // pixel then has to be worked for.
    let outside_opaque = beyond == 255;
    if beyond != 0 && beyond != 255 {
        affected = Some((0, 0, w, h));
    }
    let source = raster.data().to_vec();
    let out = raster.data_mut();
    if !outside_opaque {
        out.iter_mut().for_each(|v| *v = 0);
    }
    let Some((left, top, right, bottom)) = affected else { return };
    let combined: Vec<u8> = matte.iter().flat_map(|&a| [a, a, a, a]).collect();
    // SAFETY: the three pictures are w x h 32-bit pixels.
    unsafe {
        wavy_core::matte::lay_bytes(
            source.as_ptr(),
            w as isize * 4,
            out.as_mut_ptr(),
            w as isize * 4,
            combined.as_ptr(),
            w as isize * 4,
            left,
            top,
            right,
            bottom,
            outside_opaque,
            crate::effects::rows(),
        )
    };
}


#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use wavy_core::project::Scene;

    fn node(x: f64, y: f64) -> Json {
        let mut o = Object::new();
        o.insert("p", crate::maskshapes::pair((x, y)));
        o.insert("in", crate::maskshapes::pair((0.0, 0.0)));
        o.insert("out", crate::maskshapes::pair((0.0, 0.0)));
        Json::Object(o)
    }

    /// A square mask from (x0, y0) to (x1, y1) joined as `mode` says.
    fn square(x0: f64, y0: f64, x1: f64, y1: f64, mode: &str) -> Object {
        let mut o = Object::new();
        o.insert("points", Json::Array(vec![node(x0, y0), node(x1, y0), node(x1, y1), node(x0, y1)]));
        o.insert("closed", Json::Bool(true));
        o.insert("mode", Json::String(mode.to_string().into()));
        o.insert("name", Json::String(format!("{mode} {x0}").into()));
        o
    }

    /// A white 100 x 100 picture, through the masks: its alpha at the given places.
    fn through(masks: Vec<Object>, at: &[(usize, usize)]) -> (bool, Vec<u8>) {
        let mut l = Layer::new();
        l.kind = "rect".into();
        l.masks = masks.into_iter().map(Json::Object).collect();
        let needs = has_feathered(&l);
        let mut scene = Scene { width: 100, height: 100, fps: 30, frames: 30, ..Scene::default() };
        scene.layers = vec![Arc::new(l)];
        let frames = Frames::new(&scene);
        let mut picture = Pixmap::new(100, 100).unwrap();
        picture.fill(tiny_skia::Color::WHITE);
        feather(&mut picture, &scene.layers[0], &frames, 0, 0.0, Rect::new(0.0, 0.0, 100.0, 100.0), 1.0);
        (needs, at.iter().map(|&(x, y)| picture.pixels()[y * 100 + x].alpha()).collect())
    }

    #[test]
    fn two_add_masks_side_by_side_show_both_shapes() {
        let (needs, alpha) = through(vec![square(10.0, 10.0, 40.0, 90.0, "Add"), square(60.0, 10.0, 90.0, 90.0, "Add")], &[(25, 50), (75, 50), (50, 50), (5, 50)]);
        assert!(needs, "an Add after the first needs the matte");
        assert_eq!(alpha, vec![255, 255, 0, 0]);
    }

    #[test]
    fn intersect_keeps_the_overlap_and_subtract_cuts_a_hole() {
        let (_, alpha) = through(vec![square(10.0, 10.0, 70.0, 90.0, "Add"), square(40.0, 10.0, 90.0, 90.0, "Intersect")], &[(20, 50), (55, 50), (80, 50)]);
        assert_eq!(alpha, vec![0, 255, 0]);
        let (needs, alpha) = through(vec![square(10.0, 10.0, 90.0, 90.0, "Add"), square(40.0, 40.0, 60.0, 60.0, "Subtract")], &[(20, 20), (50, 50), (5, 5)]);
        assert!(!needs, "a Subtract only takes away: the clips do it");
        assert_eq!(alpha, vec![255, 0, 0]);
    }

    #[test]
    fn difference_keeps_what_one_covers_but_not_both() {
        let (needs, alpha) = through(vec![square(10.0, 10.0, 60.0, 90.0, "Add"), square(40.0, 10.0, 90.0, 90.0, "Difference")], &[(20, 50), (50, 50), (80, 50), (95, 50)]);
        assert!(needs);
        assert_eq!(alpha, vec![255, 0, 255, 0]);
    }

    #[test]
    fn a_mask_set_to_none_is_left_out_and_opacity_fades_one() {
        let (needs, _) = through(vec![square(10.0, 10.0, 40.0, 90.0, "None")], &[(25, 50)]);
        assert!(!needs);
        let mut half = square(10.0, 10.0, 90.0, 90.0, "Add");
        half.insert("opacity", Json::Double(50.0));
        let (needs, alpha) = through(vec![half], &[(50, 50), (5, 50)]);
        assert!(needs, "a see-through mask needs the matte");
        assert!((i32::from(alpha[0]) - 128).abs() <= 1 && alpha[1] == 0, "{alpha:?}");
    }

    #[test]
    fn a_feather_point_softens_the_edge_where_it_stands() {
        let mut m = square(30.0, 30.0, 70.0, 70.0, "Add");
        // Halfway along the top edge, 12 wide: the cover reaches out above it there only.
        let mut fp = Object::new();
        fp.insert("at", Json::Double(0.5));
        fp.insert("width", Json::Double(12.0));
        // And none at all halfway along the bottom one.
        let mut hard = Object::new();
        hard.insert("at", Json::Double(2.5));
        hard.insert("width", Json::Double(0.0));
        m.insert("featherPoints", Json::Array(vec![Json::Object(fp), Json::Object(hard)]));
        let (needs, alpha) = through(vec![m], &[(50, 50), (50, 25), (50, 15), (50, 80), (5, 50)]);
        assert!(needs);
        assert_eq!(alpha[0], 255);
        assert!(alpha[1] > 0 && alpha[1] < 255, "above the top edge it fades out: {alpha:?}");
        assert_eq!(alpha[2], 0);
        // The bottom edge stays hard where its mark says no width.
        assert_eq!(alpha[3], 0);
        assert_eq!(alpha[4], 0);
    }
}
