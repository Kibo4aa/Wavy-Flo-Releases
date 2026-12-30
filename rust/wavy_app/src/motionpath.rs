//! The motion path in the viewer (the Qt viewer's Motion Path): the chosen
//! layer's way across its Position keys -- the line it travels, a dot a
//! frame showing its speed, a diamond at each key, and each move's spatial
//! handles. A diamond dragged moves where the layer is at that key; a handle
//! bends the move, the key's other handle turning with it unless Alt is
//! held; Shift keeps a drag to one axis.

use std::sync::Arc;

use eframe::egui::{Color32, Painter, Pos2, Stroke};
use wavy_core::keys;
use wavy_core::motion_path;
use wavy_core::project::frame::Frames;
use wavy_core::project::{slot, Layer, Property, Scene};

/// What of the path is grabbed.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Part {
    /// The key at this frame of the layer.
    Key(f64),
    /// The handle out of the first key of move `n`.
    Out(usize),
    /// The handle into the last key of move `n`.
    In(usize),
}

/// Whether the layer has a path drawn: one that moves across keys -- a 3D
/// layer's seen through the camera.
pub fn shown(l: &Layer) -> bool {
    !l.is_structure() && !["camera", "light", "audio"].contains(&&*l.kind.to_str()) && path_frames(l).len() >= 2
}

/// positionPathFrames: the frames (the layer's own) the path has points at.
pub fn path_frames(l: &Layer) -> Vec<f64> {
    motion_path::path_frames(l.p[slot::POSITION_X].keys.keys(), l.p[slot::POSITION_Y].keys.keys())
}

/// findMotionPathKey.
fn find_key(p: &Property, f: f64) -> Option<usize> {
    p.keys.keys().iter().position(|k| (k.frame - f).abs() <= 1e-3)
}

/// motionPathSegmentOffsets: the handles of the move from `f0` to `f1`, as
/// offsets of Position from its keys -- a third of the way along the move
/// where none was drawn.
fn offsets(l: &Layer, f0: f64, f1: f64) -> ((f64, f64), (f64, f64)) {
    let (px, py) = (&l.p[slot::POSITION_X], &l.p[slot::POSITION_Y]);
    let value = |p: &Property, f: f64| find_key(p, f).map_or_else(|| p.keyed_at(f), |i| p.keys.keys()[i].value);
    let (dx, dy) = (value(px, f1) - value(px, f0), value(py, f1) - value(py, f0));
    let spatial = |f: f64, out: bool| -> Option<(f64, f64)> {
        for p in [px, py] {
            if let Some(i) = find_key(p, f) {
                let k = &p.keys.keys()[i];
                if k.has_spatial {
                    let v = if out { k.spatial_out } else { k.spatial_in };
                    return Some((v[0], v[1]));
                }
            }
        }
        None
    };
    (spatial(f0, true).unwrap_or((dx / 3.0, dy / 3.0)), spatial(f1, false).unwrap_or((-dx / 3.0, -dy / 3.0)))
}

/// layerAnchorPosition: where the layer's anchor is in the Main at Main
/// frame `frame` -- a 3D layer's through the camera.
fn anchor_at(frames: &Frames, scene: &Scene, li: usize, frame: f64) -> (f64, f64) {
    let l = &scene.layers[li];
    let t = frame - l.start;
    let (ax, ay) = (frames.value(li, slot::ANCHOR_X as i32, t), frames.value(li, slot::ANCHOR_Y as i32, t));
    if !l.three_d || l.kind == "camera" {
        return frames.world_transform(li, frame).map(ax, ay);
    }
    let (view, zoom) = frames.camera_view(frame);
    let p = view.mul(&frames.world_matrix(li, frame)).map([ax as f32, ay as f32, frames.value(li, slot::ANCHOR_Z as i32, t) as f32]);
    let z = f64::from(p[2]).max(1.0);
    (f64::from(scene.width) / 2.0 + zoom * f64::from(p[0]) / z, f64::from(scene.height) / 2.0 + zoom * f64::from(p[1]) / z)
}

/// motionPathOffsetToComp: a handle's offset of Position, in the Main -- for
/// a 3D layer, where its anchor would be with Position moved so.
fn offset_to_main(frames: &Frames, scene: &Scene, li: usize, frame: f64, offset: (f64, f64)) -> (f64, f64) {
    let l = &scene.layers[li];
    if l.three_d && l.kind != "camera" {
        let t = frame - l.start;
        let (x, y) = (frames.value(li, slot::POSITION_X as i32, t), frames.value(li, slot::POSITION_Y as i32, t));
        let moved = crate::preview::with_position(scene, li, x + offset.0, y + offset.1);
        return anchor_at(&Frames::new(&moved), &moved, li, frame);
    }
    let parent = frames.parent_transform(li, frame);
    let (ox, oy) = parent.map(offset.0, offset.1);
    let (zx, zy) = parent.map(0.0, 0.0);
    let (ax, ay) = anchor_at(frames, scene, li, frame);
    (ax + ox - zx, ay + oy - zy)
}

/// The path's points on the screen: each key, and each move's handles.
fn points(scene: &Scene, li: usize, to_screen: &dyn Fn(f64, f64) -> Pos2) -> Vec<(f64, f64, Pos2, Pos2, Pos2, Pos2)> {
    let l = &scene.layers[li];
    let frames = Frames::new(scene);
    let kfs = path_frames(l);
    let screen = |p: (f64, f64)| to_screen(p.0, p.1);
    kfs.windows(2)
        .map(|w| {
            let (f0, f1) = (w[0], w[1]);
            let (out, inn) = offsets(l, f0, f1);
            (
                f0,
                f1,
                screen(anchor_at(&frames, scene, li, l.start + f0)),
                screen(anchor_at(&frames, scene, li, l.start + f1)),
                screen(offset_to_main(&frames, scene, li, l.start + f0, out)),
                screen(offset_to_main(&frames, scene, li, l.start + f1, inn)),
            )
        })
        .collect()
}

/// The path drawn: the line the layer travels, a dot a frame, the handles
/// that bend each move, a diamond at each key.
pub fn draw(painter: &Painter, scene: &Scene, li: usize, to_screen: &dyn Fn(f64, f64) -> Pos2) {
    let l = &scene.layers[li];
    let frames = Frames::new(scene);
    let kfs = path_frames(l);
    if kfs.len() < 2 {
        return;
    }
    let at = |f: f64| {
        let (x, y) = anchor_at(&frames, scene, li, l.start + f);
        to_screen(x, y)
    };
    let mut line = Vec::new();
    for w in kfs.windows(2) {
        let (f0, f1) = (w[0], w[1]);
        let steps = ((f1 - f0) * 2.0).ceil().clamp(16.0, 96.0) as usize;
        for s in 0..=steps {
            line.push(at(f0 + (f1 - f0) * s as f64 / steps as f64));
        }
    }
    painter.add(eframe::egui::Shape::line(line.clone(), Stroke::new(2.8, Color32::from_rgba_unmultiplied(12, 16, 24, 190))));
    painter.add(eframe::egui::Shape::line(line, Stroke::new(1.4, Color32::from_rgb(0x38, 0xA4, 0xFF))));
    // A dot a frame: where they bunch, the layer is slow.
    let (first, last) = (kfs[0].ceil() as i64, kfs[kfs.len() - 1].floor() as i64);
    if last >= first && last - first <= 600 {
        for f in first..=last {
            painter.circle_filled(at(f as f64), 1.6, Color32::from_rgba_unmultiplied(150, 218, 255, 190));
        }
    }
    let handle = Color32::from_rgb(0xFF, 0xB8, 0x4D);
    for (_, _, p0, p1, c1, c2) in points(scene, li, to_screen) {
        if p0.distance(p1) >= 18.0 || p0.distance(c1) >= 8.0 || p1.distance(c2) >= 8.0 {
            for (a, b) in [(p0, c1), (p1, c2)] {
                painter.line_segment([a, b], Stroke::new(2.2, Color32::from_rgba_unmultiplied(12, 16, 24, 180)));
                painter.line_segment([a, b], Stroke::new(1.1, handle));
                painter.circle(b, 4.0, handle, Stroke::new(1.2, Color32::from_rgb(0x14, 0x18, 0x20)));
            }
        }
    }
    for &f in &kfs {
        let c = at(f);
        let diamond = vec![c + eframe::egui::vec2(0.0, -5.0), c + eframe::egui::vec2(5.0, 0.0), c + eframe::egui::vec2(0.0, 5.0), c + eframe::egui::vec2(-5.0, 0.0)];
        painter.add(eframe::egui::Shape::convex_polygon(diamond, Color32::from_rgb(0xE8, 0xC5, 0x47), Stroke::new(1.0, Color32::from_rgb(0x14, 0x18, 0x20))));
    }
}

/// What of the path is under the pointer: a handle first, then a key.
pub fn hit(scene: &Scene, li: usize, pointer: Pos2, to_screen: &dyn Fn(f64, f64) -> Pos2) -> Option<Part> {
    let near = |p: Pos2| p.distance(pointer) <= 6.0;
    let pts = points(scene, li, to_screen);
    for (n, &(_, _, p0, p1, c1, c2)) in pts.iter().enumerate() {
        let drawn = p0.distance(p1) >= 18.0 || p0.distance(c1) >= 8.0 || p1.distance(c2) >= 8.0;
        if drawn && near(c1) {
            return Some(Part::Out(n));
        }
        if drawn && near(c2) {
            return Some(Part::In(n));
        }
    }
    for &(f0, f1, p0, p1, _, _) in &pts {
        if near(p0) {
            return Some(Part::Key(f0));
        }
        if near(p1) {
            return Some(Part::Key(f1));
        }
    }
    None
}

/// ensureMotionPathKeyPairs: a key on both X and Y at every frame of the path.
pub fn pair_keys(l: &mut Layer) {
    for f in path_frames(l) {
        for axis in [slot::POSITION_X, slot::POSITION_Y] {
            if find_key(&l.p[axis], f).is_none() {
                let v = l.p[axis].keyed_at(f);
                l.p[axis].keys.edit(|list| keys::set(list, f, v));
            }
        }
    }
}

/// Where a drag of `part` starts from: a key's Position, or a handle's
/// offset; and the length of the key's other handle, which turns with it.
pub fn initial(l: &Layer, part: Part) -> ((f64, f64), f64) {
    let kfs = path_frames(l);
    let length = |v: (f64, f64)| v.0.hypot(v.1);
    match part {
        Part::Key(f) => ((l.p[slot::POSITION_X].keyed_at(f), l.p[slot::POSITION_Y].keyed_at(f)), 0.0),
        Part::Out(n) => {
            let (out, _) = offsets(l, kfs[n], kfs[n + 1]);
            let other = if n > 0 { length(offsets(l, kfs[n - 1], kfs[n]).1) } else { 0.0 };
            (out, other)
        }
        Part::In(n) => {
            let (_, inn) = offsets(l, kfs[n], kfs[n + 1]);
            let other = if n + 2 < kfs.len() { length(offsets(l, kfs[n + 1], kfs[n + 2]).0) } else { 0.0 };
            (inn, other)
        }
    }
}

/// The Main with `part` of layer `li`'s path moved by `by` (in the space
/// its Position is written in) from where it was (`was`); `other` is the
/// length of the key's other handle, turned with it unless `alt`.
pub fn moved(base: &Scene, li: usize, part: Part, was: (f64, f64), by: (f64, f64), other: f64, alt: bool) -> Scene {
    let mut scene = base.clone();
    let l = Arc::make_mut(&mut scene.layers[li]);
    let kfs = path_frames(l);
    let next = (was.0 + by.0, was.1 + by.1);
    let set_key = |l: &mut Layer, f: f64, f_out: Option<(f64, f64)>, f_in: Option<(f64, f64)>| {
        for axis in [slot::POSITION_X, slot::POSITION_Y] {
            if let Some(i) = find_key(&l.p[axis], f) {
                l.p[axis].keys.edit(|list| {
                    let k = &mut list.keys_mut()[i];
                    if let Some(o) = f_out {
                        k.spatial_out = [o.0, o.1];
                    }
                    if let Some(v) = f_in {
                        k.spatial_in = [v.0, v.1];
                    }
                    k.has_spatial = true;
                });
            }
        }
    };
    let opposite = |v: (f64, f64)| {
        let len = v.0.hypot(v.1);
        (len > 1e-6 && other > 1e-6).then(|| (-v.0 / len * other, -v.1 / len * other))
    };
    match part {
        Part::Key(f) => {
            for (axis, v) in [(slot::POSITION_X, next.0), (slot::POSITION_Y, next.1)] {
                if find_key(&l.p[axis], f).is_some() {
                    l.p[axis].keys.edit(|list| keys::set(list, f, v));
                }
            }
        }
        Part::Out(n) if n + 1 < kfs.len() => {
            let turned = if n > 0 && !alt { opposite(next) } else { None };
            set_key(l, kfs[n], Some(next), turned);
        }
        Part::In(n) if n + 1 < kfs.len() => {
            let turned = if n + 2 < kfs.len() && !alt { opposite(next) } else { None };
            set_key(l, kfs[n + 1], turned, Some(next));
        }
        _ => {}
    }
    scene
}

#[cfg(test)]
mod tests {
    use super::*;
    use wavy_core::project::Wtf8;

    /// A layer moved from left to right: its path has two keys; the handle
    /// out of the first bent upward bends the path; the second key dragged
    /// moves where the layer ends.
    #[test]
    fn a_path_bent_and_its_key_moved() {
        let mut scene = Scene::default();
        let li = wavy_core::edit::add_layer(&mut scene, "rect", &Wtf8::new()).expect("a layer");
        {
            let l = Arc::make_mut(&mut scene.layers[li]);
            l.p[slot::POSITION_X].keys.edit(|list| {
                keys::set(list, 0.0, 100.0);
                keys::set(list, 30.0, 400.0);
            });
            l.p[slot::POSITION_Y].keys.edit(|list| {
                keys::set(list, 0.0, 300.0);
                keys::set(list, 30.0, 300.0);
            });
        }
        assert!(shown(&scene.layers[li]));
        assert_eq!(path_frames(&scene.layers[li]), vec![0.0, 30.0]);
        let (was, _) = initial(&scene.layers[li], Part::Out(0));
        assert!((was.0 - 100.0).abs() < 1e-6 && was.1.abs() < 1e-6, "{was:?}");
        let bent = moved(&scene, li, Part::Out(0), was, (0.0, -150.0), 0.0, false);
        let middle = motion_path::position(bent.layers[li].p[slot::POSITION_X].keys.keys(), 0.0, bent.layers[li].p[slot::POSITION_Y].keys.keys(), 0.0, 15.0);
        assert!(middle.1 < 290.0, "bent upward: {middle:?}");
        let (end, _) = initial(&scene.layers[li], Part::Key(30.0));
        let shifted = moved(&scene, li, Part::Key(30.0), end, (50.0, 20.0), 0.0, false);
        assert_eq!(shifted.layers[li].p[slot::POSITION_X].keyed_at(30.0), 450.0);
        assert_eq!(shifted.layers[li].p[slot::POSITION_Y].keyed_at(30.0), 320.0);
    }

    /// A 3D layer: its path where the camera sees it, and a move on the
    /// screen read back as a move across the plane its Position sweeps --
    /// one for one at the camera's own distance, more where it is further.
    #[test]
    fn a_3d_layer_seen_through_the_camera() {
        let mut scene = Scene { width: 1000, height: 600, ..Scene::default() };
        let li = wavy_core::edit::add_layer(&mut scene, "rect", &Wtf8::new()).expect("a layer");
        {
            let l = Arc::make_mut(&mut scene.layers[li]);
            l.three_d = true;
            l.p[slot::POSITION_X].keys.edit(|list| {
                keys::set(list, 0.0, 300.0);
                keys::set(list, 30.0, 700.0);
            });
            l.p[slot::POSITION_Y].keys.edit(|list| {
                keys::set(list, 0.0, 200.0);
                keys::set(list, 30.0, 200.0);
            });
        }
        assert!(shown(&scene.layers[li]), "a 3D layer has its path");
        let frames = Frames::new(&scene);
        let start = anchor_at(&frames, &scene, li, scene.layers[li].start);
        assert!((start.0 - 300.0).abs() < 0.01 && (start.1 - 200.0).abs() < 0.01, "{start:?}");
        let near = |a: (f64, f64), b: (f64, f64)| (a.0 - b.0).abs() < 0.01 && (a.1 - b.1).abs() < 0.01;
        let by = crate::preview::position_delta_3d(&scene, li, 0.0, (10.0, 5.0)).expect("a plane");
        assert!(near(by, (10.0, 5.0)), "{by:?}");
        // Half as far again from the camera (zoom 1200, now 1800 away): a
        // pixel on the screen is one and a half across the plane.
        Arc::make_mut(&mut scene.layers[li]).p[slot::POSITION_Z].base = 600.0;
        let by = crate::preview::position_delta_3d(&scene, li, 0.0, (10.0, 0.0)).expect("a plane");
        assert!(near(by, (15.0, 0.0)), "{by:?}");
    }
}
