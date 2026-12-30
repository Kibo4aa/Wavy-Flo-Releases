//! Layer > Spread Layers in Depth (main.cpp's `spreadLayersInDepthCore`,
//! `standsInDepth` and `scaleValuesAbout`): flat layers made 3D and stood one
//! behind another, a multiplane shot from flat pictures.

use std::sync::Arc;

use crate::keys::Key;
use crate::project::frame::Frames;
use crate::project::{slot, Layer, Property, Scene, Wtf8};

/// What Spread Layers in Depth is asked for.
#[derive(Clone, Copy, Debug)]
pub struct SpreadOptions {
    /// The Z of the nearest layer (the top of the stack) and the farthest.
    pub near_z: f64,
    pub far_z: f64,
    /// Even steps of how far each slides when the camera moves, not of depth.
    pub even_parallax: bool,
    /// Each slid along the camera's lines of sight and grown as far again, so
    /// the frame shows what it showed.
    pub keep_look: bool,
    /// 0 none added; 1 a camera framing the Main, when none does; 2 the same,
    /// drifting sideways by `move_by`; 3 pushing in by `move_by`.
    pub camera: i32,
    pub move_by: f64,
}

/// Whether a layer can be stood in depth: something seen (not a camera,
/// light, sound, Effect Layer, Empty or Struktur), standing on its own -- not
/// hung from another -- and not locked.
pub fn stands_in_depth(l: &Layer) -> bool {
    !["camera", "light", "audio", "effect", "empty", "group"].contains(&&*l.kind.to_str()) && !l.is_structure() && !l.locked && l.parent_id.is_empty()
}

/// Every value `p` takes -- its keyframes, their handles and curves on the
/// motion path, its value without keyframes -- moved as v -> origin + k (v -
/// origin): the same animation, scaled about a point.
fn scale_values_about(p: &mut Property, origin: f64, k: f64) {
    p.base = origin + k * (p.base - origin);
    if p.keys.is_empty() {
        return;
    }
    p.keys.edit(|list| {
        for key in list.keys_mut() {
            key.value = origin + k * (key.value - origin);
            if key.custom && key.absolute {
                key.curve[1] *= k;
                key.curve[3] *= k;
            }
            key.spatial_out = [key.spatial_out[0] * k, key.spatial_out[1] * k];
            key.spatial_in = [key.spatial_in[0] * k, key.spatial_in[1] * k];
        }
    });
}

/// activeCameraIndex: the first camera showing at `frame` that can be seen through.
pub fn active_camera(scene: &Scene, frame: f64) -> Option<usize> {
    let frames = Frames::new(scene);
    scene.layers.iter().enumerate().find_map(|(i, l)| {
        let showing = l.kind == "camera" && l.visible && frame >= l.start && frame < l.start + l.duration;
        (showing && frames.world_matrix(i, frame).inverted().is_some()).then_some(i)
    })
}

/// cameraEyePosition: where the camera (or the Main's own view) stands.
fn eye_position(scene: &Scene, frame: f64) -> [f64; 3] {
    let (view, _) = Frames::new(scene).camera_view(frame);
    match view.inverted() {
        Some(place) => {
            let e = place.map([0.0; 3]);
            [f64::from(e[0]), f64::from(e[1]), f64::from(e[2])]
        }
        None => [f64::from(scene.width) / 2.0, f64::from(scene.height) / 2.0, -f64::from(scene.width) * 1.2],
    }
}

fn parent_bound(l: &Layer) -> bool {
    let identity = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];
    let mut identity3d = [0.0f32; 16];
    for i in 0..4 {
        identity3d[i * 4 + i] = 1.0;
    }
    l.parent_bind != identity || (l.three_d && (l.parent_bind_3d_general || l.parent_bind_3d != identity3d))
}

/// spreadLayersInDepthCore: the layers of `layers` that can be, made 3D and
/// stood from Z `near_z` to Z `far_z`, the top of the stack nearest. A layer
/// whose depth is animated, or whose place or size comes from an expression,
/// is passed over. Returns the ids of the layers spread (in the order they
/// were stood, nearest first); a camera, when one is added, goes on top of
/// the group `group`.
pub fn spread_layers_in_depth(scene: &mut Scene, layers: &[usize], o: &SpreadOptions, group: &Wtf8) -> Vec<Wtf8> {
    let frame = scene.frame;
    let mut order: Vec<usize> = layers.iter().copied().filter(|&i| scene.layers.get(i).is_some_and(|l| stands_in_depth(l))).collect();
    order.sort_unstable();
    order.dedup();
    let mut ids: Vec<Wtf8> = Vec::new();
    for &index in &order {
        let l = &scene.layers[index];
        if l.three_d && l.p[slot::POSITION_Z].varies() {
            continue;
        }
        if o.keep_look && [slot::POSITION_X, slot::POSITION_Y, slot::SCALE_X, slot::SCALE_Y, slot::SCALE_Z].iter().any(|&p| l.p[p].has_expression()) {
            continue;
        }
        // Bound where it was once hung from a parent: its place is not its own.
        if parent_bound(l) {
            continue;
        }
        ids.push(l.id.clone());
    }
    if ids.is_empty() {
        return Vec::new();
    }
    let index_of = |scene: &Scene, id: &Wtf8| scene.layers.iter().position(|l| &l.id == id);
    let mut added_camera: Option<Wtf8> = None;
    if o.camera > 0 && active_camera(scene, frame).is_none() {
        // A new camera frames the Main's own plane, Z 0, as the Main shows it.
        if crate::edit::add_layer(scene, "camera", group).is_some() {
            added_camera = active_camera(scene, frame).map(|i| scene.layers[i].id.clone());
        }
    }
    let eye = eye_position(scene, frame);
    let eye_z = eye[2];
    let n = ids.len();
    let mut spread = Vec::new();
    let (mut from, mut to) = (1e18f64, -1e18f64);
    for (i, id) in ids.iter().enumerate() {
        let Some(index) = index_of(scene, id) else { continue };
        let l = Arc::make_mut(&mut scene.layers[index]);
        let u = if n > 1 { i as f64 / (n - 1) as f64 } else { 0.0 };
        let mut z = o.near_z + (o.far_z - o.near_z) * u;
        if o.even_parallax && o.near_z - eye_z > 1.0 && o.far_z - eye_z > 1.0 {
            let near_reach = 1.0 / (o.near_z - eye_z);
            let far_reach = 1.0 / (o.far_z - eye_z);
            z = eye_z + 1.0 / (near_reach + (far_reach - near_reach) * u);
        }
        let t = frame - l.start;
        let was = if l.three_d { l.p[slot::POSITION_Z].keyed_at(t) + l.main_z } else { 0.0 };
        if o.keep_look {
            // Each point of the layer slid along its own line of sight from the
            // eye, as far again as the new depth is: the camera sees it where
            // it was.
            if was - eye_z <= 1.0 || z - eye_z <= 1.0 {
                continue;
            }
            let k = (z - eye_z) / (was - eye_z);
            let (main_x, main_y) = (l.main_x, l.main_y);
            scale_values_about(&mut l.p[slot::POSITION_X], eye[0] - main_x, k);
            scale_values_about(&mut l.p[slot::POSITION_Y], eye[1] - main_y, k);
            for s in [slot::SCALE_X, slot::SCALE_Y, slot::SCALE_Z] {
                scale_values_about(&mut l.p[s], 0.0, k);
            }
        }
        l.three_d = true;
        let depth_to = z - l.main_z;
        let depth = &mut l.p[slot::POSITION_Z];
        if depth.keys.is_empty() {
            depth.base = depth_to;
        } else {
            depth.keys.edit(|list| {
                for k in list.keys_mut() {
                    k.value = depth_to;
                }
            });
        }
        from = from.min(l.start);
        to = to.max(l.start + l.duration);
        spread.push(id.clone());
    }
    // The camera's own move over the layers' time: a drift passes where it
    // stands now halfway through, a push starts there.
    let from = from.max(0.0).ceil();
    let to = to.min(f64::from(scene.frames)).floor() - 1.0;
    let camera = added_camera.as_ref().and_then(|id| index_of(scene, id));
    if let Some(c) = camera.filter(|_| o.camera >= 2 && o.move_by.abs() > 1e-9 && !spread.is_empty() && to - from >= 1.0) {
        let cam = Arc::make_mut(&mut scene.layers[c]);
        let at = if o.camera == 2 { slot::POSITION_X } else { slot::POSITION_Z };
        let here = cam.p[at].keyed_at(frame - cam.start);
        let (mut a, mut b) = (here - o.move_by / 2.0, here + o.move_by / 2.0);
        if o.camera == 3 {
            // Never through the nearest layer: at most most of the way to it.
            let room = (o.near_z.min(o.far_z) - eye_z) * 0.8;
            a = here;
            b = here + o.move_by.clamp(-room.abs() * 4.0, room.max(0.0));
        }
        let start = cam.start;
        cam.p[at].keys.edit(|list| {
            list.clear();
            list.push(Key { frame: from - start, value: a, ..Key::default() });
            list.push(Key { frame: to - start, value: b, ..Key::default() });
        });
    }
    spread
}

#[cfg(test)]
mod tests {
    use super::*;

    fn flat(name: &str, x: f64, frames: i32) -> Layer {
        let mut l = Layer::new();
        l.kind = "fill".into();
        l.name = name.into();
        l.p[slot::POSITION_X].base = x;
        l.p[slot::POSITION_Y].base = 300.0;
        l.duration = f64::from(frames);
        l
    }

    fn scene() -> Scene {
        let mut s = Scene::default();
        s.width = 1000;
        s.height = 600;
        s.fps = 24;
        s.frames = 48;
        s.frame = 10.0;
        // Top of the stack first: the nearest.
        for (name, x) in [("Front", 700.0), ("Middle", 700.0), ("Back", 700.0)] {
            s.layers.push(Arc::new(flat(name, x, 48)));
        }
        s
    }

    const NONE: SpreadOptions = SpreadOptions { near_z: 0.0, far_z: 1000.0, even_parallax: false, keep_look: true, camera: 0, move_by: 0.0 };

    #[test]
    fn layers_are_stood_one_behind_another_looking_as_they_did() {
        let mut s = scene();
        let done = spread_layers_in_depth(&mut s, &[0, 1, 2], &NONE, &Wtf8::new());
        assert_eq!(done.len(), 3);
        let eye_z = -1200.0;
        for (i, z) in [0.0, 500.0, 1000.0].iter().enumerate() {
            let l = &s.layers[i];
            assert!(l.three_d);
            assert_eq!(l.p[slot::POSITION_Z].base, *z);
            // Slid along the line of sight from the eye (500, 300) and grown as far again.
            let k = (z - eye_z) / (0.0 - eye_z);
            assert!((l.p[slot::POSITION_X].base - (500.0 + k * 200.0)).abs() < 1e-9, "{}", l.p[slot::POSITION_X].base);
            assert!((l.p[slot::POSITION_Y].base - 300.0).abs() < 1e-9);
            assert!((l.p[slot::SCALE_X].base - k).abs() < 1e-9, "{}", l.p[slot::SCALE_X].base);
        }
    }

    #[test]
    fn without_keeping_the_look_only_the_depth_changes() {
        let mut s = scene();
        let kept = SpreadOptions { keep_look: false, ..NONE };
        assert_eq!(spread_layers_in_depth(&mut s, &[2, 0], &kept, &Wtf8::new()).len(), 2);
        // Two layers: the top of the stack at the near Z, the other at the far.
        assert_eq!((s.layers[0].p[slot::POSITION_Z].base, s.layers[2].p[slot::POSITION_Z].base), (0.0, 1000.0));
        assert!(!s.layers[1].three_d);
        assert_eq!(s.layers[2].p[slot::POSITION_X].base, 700.0);
    }

    #[test]
    fn even_parallax_puts_the_middle_nearer_than_halfway() {
        let mut s = scene();
        let o = SpreadOptions { even_parallax: true, keep_look: false, ..NONE };
        spread_layers_in_depth(&mut s, &[0, 1, 2], &o, &Wtf8::new());
        let middle = s.layers[1].p[slot::POSITION_Z].base;
        let want = -1200.0 + 1.0 / ((1.0 / 1200.0 + 1.0 / 2200.0) / 2.0);
        assert!((middle - want).abs() < 1e-6 && middle < 500.0, "{middle}");
    }

    #[test]
    fn what_cannot_be_spread_is_left_alone() {
        let mut s = scene();
        Arc::make_mut(&mut s.layers[0]).locked = true;
        Arc::make_mut(&mut s.layers[1]).parent_id = s.layers[2].id.clone();
        let mut text = Layer::new();
        text.kind = "camera".into();
        text.visible = false;
        s.layers.push(Arc::new(text));
        assert_eq!(spread_layers_in_depth(&mut s, &[0, 1, 2, 3], &NONE, &Wtf8::new()).len(), 1);
        assert!(!s.layers[0].three_d && !s.layers[1].three_d && s.layers[2].three_d);
        // An expression on its place stops it, when the look is kept.
        let mut t = scene();
        Arc::make_mut(&mut t.layers[0]).p[slot::POSITION_X].expression = crate::project::Expression::read(&"value + 1".encode_utf16().collect::<Vec<u16>>());
        assert_eq!(spread_layers_in_depth(&mut t, &[0, 1], &NONE, &Wtf8::new()).len(), 1);
    }

    #[test]
    fn a_camera_added_drifts_over_the_layers_time() {
        let mut s = scene();
        let o = SpreadOptions { camera: 2, move_by: 40.0, ..NONE };
        let done = spread_layers_in_depth(&mut s, &[0, 1, 2], &o, &Wtf8::new());
        assert_eq!(done.len(), 3);
        assert_eq!(s.layers.len(), 4);
        let camera = &s.layers[0];
        assert_eq!(camera.kind.to_str(), "camera");
        let x = &camera.p[slot::POSITION_X].keys;
        assert_eq!(x.len(), 2);
        // About where it stands now (the middle of the frame), over frames 0 to 47.
        assert_eq!((x.keys()[0].frame, x.keys()[0].value), (0.0, 480.0));
        assert_eq!((x.keys()[1].frame, x.keys()[1].value), (47.0, 520.0));
        // Pushing in: from where it stands, towards the nearest layer, never through it.
        let mut p = scene();
        let o = SpreadOptions { camera: 3, move_by: 100.0, ..NONE };
        spread_layers_in_depth(&mut p, &[0, 1, 2], &o, &Wtf8::new());
        let z = &p.layers[0].p[slot::POSITION_Z].keys;
        assert_eq!(z.len(), 2);
        let here = -50.0 * 1000.0 / 36.0;
        assert!((z.keys()[0].value - here).abs() < 1e-6 && (z.keys()[1].value - (here + 100.0)).abs() < 1e-6, "{:?}", z.keys());
    }
}
