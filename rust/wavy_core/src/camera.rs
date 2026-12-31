//! Layer > Camera: the commands that work on a camera and the layer it is
//! pointed at -- Create Orbit Empty, Look at / Focus on / Follow Focus on /
//! Keep Aimed at the Selected Layer, Fit Depth Fog, Rack Focus, Dolly Zoom,
//! Handheld Camera and Camera on Beats (main.cpp's Editor::createOrbitEmpty
//! ... cameraOnBeatsCore). Each works on a Main and says what it did; the
//! undo step is the caller's.

use std::sync::Arc;

use crate::edit;
use crate::keys::{self, Ease};
use crate::orientation;
use crate::project::frame::Frames;
use crate::project::matrix::Matrix4;
use crate::project::{slot, Expression, Layer, Marker, Property, Scene, Wtf8};

/// The id of a camera's Focus Distance curve once it is animated.
pub const FOCUS_CURVE: &str = "Lens/Focus Distance";

fn focus_curve() -> Wtf8 {
    Wtf8::from(FOCUS_CURVE)
}

/// std::remainder: `x` less the multiple of `y` nearest to it.
fn remainder(x: f64, y: f64) -> f64 {
    x - y * (x / y).round_ties_even()
}

/// Whether Depth Fog falls on a layer (layerCanTakeDepthFog): a 3D layer --
/// not a camera, light, Empty, sound, Effect Layer, group or Layer Struktur.
pub fn can_take_depth_fog(l: &Layer) -> bool {
    l.three_d && !["camera", "light", "empty", "audio", "effect", "group"].iter().any(|k| l.kind == *k) && !l.is_structure()
}

/// cameraForCommand: the camera a command works on -- the first selected
/// one, or with none selected the camera showing at the playhead -- and the
/// first selected layer that is not a camera or a sound.
pub fn camera_for_command(scene: &Scene, targets: &[usize]) -> (Option<usize>, Option<usize>) {
    let mut camera = None;
    let mut subject = None;
    for &i in targets {
        let Some(l) = scene.layers.get(i) else { continue };
        if l.kind == "camera" {
            camera = camera.or(Some(i));
        } else if subject.is_none() && l.kind != "audio" {
            subject = Some(i);
        }
    }
    if camera.is_some() {
        return (camera, subject);
    }
    let frame = scene.frame;
    let seen = scene.layers.iter().position(|l| l.kind == "camera" && l.visible && !l.locked && frame >= l.start && frame < l.start + l.duration);
    (seen, subject)
}

/// How far ahead of the camera a layer stands at `frame`, as Focus on
/// Selected Layer measures it; none behind it or on it.
pub fn depth_ahead(scene: &Scene, camera: usize, subject: usize, frame: f64) -> Option<f64> {
    let frames = Frames::new(scene);
    let view = frames.world_matrix(camera, frame).inverted()?;
    let depth = f64::from(view.mul(&frames.world_matrix(subject, frame)).map([0.0; 3])[2]);
    (depth.is_finite() && depth >= 1.0).then_some(depth)
}

/// setCameraFocus: Focus Distance set to `value` where the playhead is -- a
/// key there once it is animated, else the distance itself.
pub fn set_camera_focus(scene: &mut Scene, camera: usize, value: f64) {
    let value = value.max(1.0);
    let frame = scene.frame;
    let l = Arc::make_mut(&mut scene.layers[camera]);
    let t = (frame - l.start).round();
    match l.find_extra(&focus_curve()) {
        None => l.dof_focus_distance = value,
        Some(at) => {
            let animated = l.at(at).is_some_and(|p| !p.keys.is_empty());
            if let Some(p) = l.at_mut(at) {
                if animated {
                    p.keys.edit(|list| keys::set(list, t, value));
                } else {
                    p.base = value;
                }
            }
            if !animated {
                l.dof_focus_distance = value;
            }
        }
    }
}

/// animateCameraFocus: Focus Distance keyed (a curve of its own, keyed here)
/// or taken off the way it stands now.
pub fn animate_camera_focus(scene: &mut Scene, camera: usize, on: bool) {
    let now = Frames::new(scene).focus_distance(camera, scene.frame);
    let frame = scene.frame;
    let l = Arc::make_mut(&mut scene.layers[camera]);
    let at = l.find_extra(&focus_curve());
    if on {
        let at = at.unwrap_or_else(|| l.add_extra(&focus_curve(), now));
        let t = (frame - l.start).round();
        if let Some(p) = l.at_mut(at) {
            p.keys.edit(|list| keys::set(list, t, now));
        }
    } else if at.is_some() {
        l.remove_extra(&focus_curve());
        l.dof_focus_distance = now;
    }
}

// ---- Create Orbit Empty ------------------------------------------------------------

/// createOrbitEmpty: a 3D Empty where the camera is focused (Focus Distance
/// straight ahead of it), made the camera's parent -- turn the Empty and the
/// camera swings round that point, still looking at it. Its index.
pub fn create_orbit_empty(scene: &mut Scene, camera: usize, group: &Wtf8) -> Option<usize> {
    let name = scene.layers.get(camera)?.name.clone();
    let (around, start, duration, structure) = {
        let frames = Frames::new(scene);
        let c = &scene.layers[camera];
        let focus = frames.focus_distance(camera, scene.frame).max(1.0);
        let around = frames.world_matrix(camera, scene.frame).map([0.0, 0.0, focus as f32]);
        (around, c.start, c.duration, c.structure_id.clone())
    };
    if !around.iter().all(|v| v.is_finite()) {
        return None;
    }
    let camera_id = scene.layers[camera].id.clone();
    let parent_id = scene.layers[camera].parent_id.clone();
    let at = edit::add_layer(scene, "empty", group)?;
    {
        let e = Arc::make_mut(&mut scene.layers[at]);
        e.name = Wtf8::from(format!("{name} Orbit"));
        e.structure_id = structure;
        e.three_d = true;
        e.start = start;
        e.duration = duration;
        e.p[slot::POSITION_X] = Property::with_base(f64::from(around[0]));
        e.p[slot::POSITION_Y] = Property::with_base(f64::from(around[1]));
        e.p[slot::POSITION_Z] = Property::with_base(f64::from(around[2]));
    }
    // Directly above the camera.
    let empty = scene.layers.remove(at);
    let above = scene.layers.iter().position(|l| l.id == camera_id)?;
    scene.layers.insert(above, empty);
    // Under the parent the camera had, keeping its place in the Main.
    if !parent_id.is_empty() {
        if let Some(parent) = scene.layers.iter().position(|l| l.id == parent_id) {
            edit::set_layer_parent(scene, above, Some(parent));
        }
    }
    let camera_at = scene.layers.iter().position(|l| l.id == camera_id)?;
    if !edit::set_layer_parent(scene, camera_at, Some(above)) {
        return None;
    }
    scene.selected = above as i32;
    Some(above)
}

// ---- Look at / Focus on / Follow Focus on / Keep Aimed -----------------------------

/// cameraTurnsToward: Rotation X and Y that turn `camera` to look at `point`
/// at `frame` -- its place, parent and roll as they are, Keep Aimed left out
/// -- the shorter way round from where they are, so a keyed camera does not
/// spin a whole turn between keys. None when it stands on the point.
pub fn camera_turns_toward(scene: &Scene, camera: usize, frame: f64, point: [f32; 3]) -> Option<(f64, f64)> {
    let mut upright = (*scene.layers[camera]).clone();
    upright.set_aim_at_id(&Wtf8::new());
    for index in [slot::ROTATION_X, slot::ROTATION_Y, slot::ANCHOR_X, slot::ANCHOR_Y, slot::ANCHOR_Z, slot::SCALE_X, slot::SCALE_Y, slot::SCALE_Z] {
        let p = &mut upright.p[index];
        p.keys.edit(|list| list.clear());
        p.expression = Expression::none();
        p.base = if matches!(index, slot::SCALE_X | slot::SCALE_Y | slot::SCALE_Z) { 1.0 } else { 0.0 };
    }
    upright.additional_transforms.clear();
    let mut probe = scene.clone();
    probe.layers[camera] = Arc::new(upright);
    let stood = Frames::new(&probe).world_matrix(camera, frame);
    let into = stood.inverted()?;
    let eye = stood.map([0.0; 3]);
    let mut way = into.map_vector([point[0] - eye[0], point[1] - eye[1], point[2] - eye[2]]);
    let length = (way[0] * way[0] + way[1] * way[1] + way[2] * way[2]).sqrt();
    if !(length > 1e-4) {
        return None;
    }
    way = [way[0] / length, way[1] / length, way[2] / length];
    let c = &scene.layers[camera];
    let t = frame.round() - c.start;
    let (now_x, now_y) = (c.p[slot::ROTATION_X].keyed_at(t), c.p[slot::ROTATION_Y].keyed_at(t));
    let mut turn_x = -f64::from(way[1]).clamp(-1.0, 1.0).asin().to_degrees();
    let mut turn_y = f64::from(way[0]).atan2(f64::from(way[2])).to_degrees();
    if now_x.is_finite() {
        turn_x = now_x + remainder(turn_x - now_x, 360.0);
    }
    if now_y.is_finite() {
        turn_y = now_y + remainder(turn_y - now_y, 360.0);
    }
    Some((turn_x, turn_y))
}

/// lookAtSelectedLayer: the camera turned (Rotation X and Y, at the
/// playhead) to look straight at the middle of the layer, staying where it
/// is and keeping its roll.
pub fn look_at(scene: &mut Scene, camera: usize, subject: usize) -> Result<(), &'static str> {
    let frame = scene.frame;
    let target = Frames::new(scene).world_matrix(subject, frame).map([0.0; 3]);
    let Some((turn_x, turn_y)) = camera_turns_toward(scene, camera, frame, target) else {
        return Err("The camera stands on the selected layer: there is no way to look.");
    };
    let t = frame.round() - scene.layers[camera].start;
    edit::set_property(scene, camera, slot::ROTATION_X, t, turn_x);
    edit::set_property(scene, camera, slot::ROTATION_Y, t, turn_y);
    Ok(())
}

/// focusOnSelectedLayer: Focus Distance set to how far ahead of the camera
/// the layer is, so Depth of Field leaves that layer sharp. The depth, or
/// none when it was focused there already.
pub fn focus_on(scene: &mut Scene, camera: usize, subject: usize) -> Result<Option<f64>, &'static str> {
    let frame = scene.frame;
    let Some(depth) = depth_ahead(scene, camera, subject, frame) else {
        return Err("The selected layer is not in front of the camera.");
    };
    let c = &scene.layers[camera];
    if c.dof_follow_id.is_empty() && (Frames::new(scene).focus_distance(camera, frame) - depth).abs() < 1e-9 {
        return Ok(None);
    }
    // Focused there now: no longer following another layer, and keyed there
    // when Focus Distance is animated.
    Arc::make_mut(&mut scene.layers[camera]).dof_follow_id = Wtf8::new();
    set_camera_focus(scene, camera, depth);
    Ok(Some(depth))
}

/// followFocusOnSelectedLayer: the camera keeps that layer sharp wherever it
/// goes; asked again on the layer it follows, it stops, focused where that
/// layer is. Whether it stopped.
pub fn follow_focus(scene: &mut Scene, camera: usize, subject: usize) -> bool {
    let followed = scene.layers[subject].id.clone();
    let stopping = scene.layers[camera].dof_follow_id == followed;
    if stopping {
        let now = Frames::new(scene).focus_distance(camera, scene.frame);
        set_camera_focus(scene, camera, now);
        Arc::make_mut(&mut scene.layers[camera]).dof_follow_id = Wtf8::new();
    } else {
        Arc::make_mut(&mut scene.layers[camera]).dof_follow_id = followed;
    }
    stopping
}

/// canKeepAimedAt: a camera, or a Spot or Sun light, keeps aimed at another
/// layer of its own Main or group that has a place: not itself, a sound, a
/// Layer Struktur, a camera or a light.
pub fn can_keep_aimed_at(aimer: &Layer, target: &Layer) -> bool {
    let aims = aimer.kind == "camera" || (aimer.kind == "light" && (aimer.light_kind == 1 || aimer.light_kind == 2));
    aims && target.id != aimer.id && target.group_id == aimer.group_id && target.kind != "audio" && target.kind != "camera" && target.kind != "light" && !target.is_structure()
}

/// setKeepAimed: the aimers keep aimed at `target_id` wherever either goes;
/// an empty id stops them, still aimed where that layer is at the playhead.
/// What to tell the person; an error when nothing changed.
pub fn set_keep_aimed(scene: &mut Scene, aimers: &[usize], target_id: &Wtf8) -> Result<String, String> {
    let target = if target_id.is_empty() {
        None
    } else {
        match scene.layers.iter().position(|l| l.id == *target_id) {
            Some(t) => Some(t),
            None => return Err("The layer to keep aimed at is not in the Main.".into()),
        }
    };
    let mut changing: Vec<usize> = Vec::new();
    let mut already = 0;
    for &i in aimers {
        let Some(l) = scene.layers.get(i) else { continue };
        if l.locked {
            continue;
        }
        if target.is_some_and(|t| !can_keep_aimed_at(l, &scene.layers[t])) {
            continue;
        }
        if l.aim_at_id() == *target_id {
            already += 1;
        } else if !changing.contains(&i) {
            changing.push(i);
        }
    }
    if changing.is_empty() {
        let Some(t) = target else { return Err("Nothing selected keeps aimed at a layer.".into()) };
        let name = &scene.layers[t].name;
        return Err(if already > 0 {
            format!("Keeping aimed at {name} already.")
        } else {
            format!("Nothing selected can keep aimed at {name}: a camera, or a Spot or Sun light, can.")
        });
    }
    let frame = scene.frame;
    let mut names = Vec::new();
    let mut keyed_turns = "";
    for &i in &changing {
        names.push(scene.layers[i].name.to_string());
        let t = frame.round() - scene.layers[i].start;
        if target.is_some() {
            // Aimed at the layer from here on: a camera's own Rotation and
            // Orientation X and Y, unless they are animated, no longer turn it
            // away from it.
            let camera = scene.layers[i].kind == "camera";
            let l = Arc::make_mut(&mut scene.layers[i]);
            for (turns, said) in [(&orientation::SLOTS[..], "Orientation"), (&[slot::ROTATION_X, slot::ROTATION_Y], "Rotation X and Y")].into_iter().filter(|_| camera) {
                if turns.iter().any(|&s| !l.p[s].keys.is_empty() || l.p[s].has_expression()) {
                    keyed_turns = said;
                } else {
                    turns[..2].iter().for_each(|&s| l.p[s].base = 0.0);
                }
            }
            l.set_aim_at_id(target_id);
            continue;
        }
        // Stopping: still aimed where that layer is at the playhead.
        let point = Frames::new(scene).aim_point(i, frame);
        Arc::make_mut(&mut scene.layers[i]).set_aim_at_id(&Wtf8::new());
        let Some(point) = point else { continue };
        let put = |scene: &mut Scene, index: usize, value: f64| {
            let keyed = !scene.layers[i].p[index].keys.is_empty();
            if keyed {
                edit::set_property(scene, i, index, t, value);
            } else {
                Arc::make_mut(&mut scene.layers[i]).p[index].base = value;
            }
        };
        if scene.layers[i].kind == "light" {
            put(scene, slot::LIGHT_AIM_X, f64::from(point[0]));
            put(scene, slot::LIGHT_AIM_Y, f64::from(point[1]));
            put(scene, slot::LIGHT_AIM_Z, f64::from(point[2]));
        } else if let Some((x, y)) = camera_turns_toward(scene, i, frame, point) {
            put(scene, slot::ROTATION_X, x);
            put(scene, slot::ROTATION_Y, y);
        }
    }
    let who = if names.len() == 1 { names[0].clone() } else { format!("{} and {} more", names[0], names.len() - 1) };
    Ok(match target {
        Some(t) => {
            let mut said = format!("{who} keeps aimed at {} wherever either goes.", scene.layers[t].name);
            if !keyed_turns.is_empty() {
                said.push_str(&format!(" Its own {keyed_turns} keys turn it on top."));
            }
            said
        }
        None => format!("{who} no longer keeps aimed at a layer: it stays aimed where that layer is now."),
    })
}

// ---- Fit Depth Fog ---------------------------------------------------------------

/// fitDepthFogToSelectedLayers: the camera's Depth Fog on, beginning at the
/// nearest of the layers and full at the farthest (with one, or all at one
/// depth, beginning halfway to it). Where it begins and is full.
pub fn fit_depth_fog(scene: &mut Scene, camera: usize, layers: &[usize]) -> Result<(f64, f64), &'static str> {
    let frame = scene.frame;
    let mut nearest = 0.0;
    let mut farthest = 0.0;
    let mut found = false;
    for &i in layers {
        let Some(l) = scene.layers.get(i) else { continue };
        if !can_take_depth_fog(l) {
            continue;
        }
        let Some(depth) = depth_ahead(scene, camera, i, frame) else { continue };
        nearest = if found { f64::min(nearest, depth) } else { depth };
        farthest = if found { f64::max(farthest, depth) } else { depth };
        found = true;
    }
    if !found {
        return Err("Select 3D layers in front of the camera to fit its Depth Fog to.");
    }
    let start = if farthest - nearest < 1.0 { farthest / 2.0 } else { nearest };
    let c = Arc::make_mut(&mut scene.layers[camera]);
    c.fog_enabled = true;
    c.fog_start = start;
    c.fog_end = farthest;
    if !(c.fog_amount > 0.0) {
        c.fog_amount = 100.0;
    }
    Ok((start, farthest))
}

// ---- Keys on a curve -------------------------------------------------------------

/// A key's ease set as the name says, and not drawn by hand.
fn ease_key(p: &mut Property, t: f64, ease: &str) {
    p.keys.edit(|list| {
        for k in list.keys_mut() {
            if (k.frame - t).abs() < 1e-9 {
                k.ease = keys::ease_by_name(ease);
                k.custom = false;
                k.absolute = false;
            }
        }
    });
}

/// The keys strictly between two frames removed.
fn clear_between(p: &mut Property, from: f64, to: f64) {
    p.keys.edit(|list| {
        let mut i = list.len();
        while i > 0 {
            i -= 1;
            let frame = list.keys()[i].frame;
            if frame > from + 1e-9 && frame < to - 1e-9 {
                list.erase(i, i + 1);
            }
        }
    });
}

/// keyMove: a curve keyed from `begin` at `from` to `end` at `to`, any keys
/// between gone, leaving the first key with `ease`.
fn key_move(p: &mut Property, from: f64, to: f64, begin: f64, end: f64, ease: &str) {
    clear_between(p, from, to);
    p.keys.edit(|list| {
        keys::set(list, from, begin);
        keys::set(list, to, end);
    });
    ease_key(p, from, ease);
}

// ---- Rack Focus ------------------------------------------------------------------

/// rackFocusCore: Focus Distance keyed from where it is at the playhead to
/// how far ahead the layer is `frames` later, eased. False when the layer is
/// not ahead of it then.
pub fn rack_focus(scene: &mut Scene, camera: usize, subject: usize, frames: i32) -> bool {
    let n = scene.layers.len();
    if camera >= n || subject >= n || camera == subject || scene.layers[camera].kind != "camera" {
        return false;
    }
    let frames = frames.clamp(1, 100_000);
    let from = scene.frame.round();
    let to = from + f64::from(frames);
    let Some(depth) = depth_ahead(scene, camera, subject, to) else { return false };
    let now = Frames::new(scene).focus_distance(camera, from);
    let l = Arc::make_mut(&mut scene.layers[camera]);
    l.dof_follow_id = Wtf8::new();
    let at = l.find_extra(&focus_curve()).unwrap_or_else(|| l.add_extra(&focus_curve(), now));
    let (start, end) = (from - l.start, to - l.start);
    if let Some(p) = l.at_mut(at) {
        key_move(p, start, end, now, depth, "easeInOut");
    }
    true
}

// ---- Dolly Zoom ------------------------------------------------------------------

/// dollyZoomCore: the camera keyed moving `share` of the way to the layer
/// along the way it looks (below zero, away from it) over `frames` from the
/// playhead, its Zoom keyed with it so the layer stays the size it is while
/// all nearer and further swells or shrinks round it. Focus Distance follows
/// the move when Depth of Field is on. False when the layer is not ahead of
/// the camera, or the camera would pass it.
pub fn dolly_zoom(scene: &mut Scene, camera: usize, subject: usize, share: f64, frames: i32, eased: bool) -> bool {
    let n = scene.layers.len();
    if camera >= n || subject >= n || camera == subject || scene.layers[camera].kind != "camera" || !share.is_finite() || share.abs() < 1e-6 {
        return false;
    }
    let frames = frames.clamp(1, 100_000);
    let from = scene.frame.round();
    let to = from + f64::from(frames);
    let Some(depth) = depth_ahead(scene, camera, subject, from) else { return false };
    let travel = depth * share;
    // Still ahead of the camera when it gets there.
    if depth - travel < 1.0 {
        return false;
    }
    let (step, focus_now) = {
        let frames = Frames::new(scene);
        let seen = frames.world_matrix(camera, from);
        // The way the camera looks, in the space its Position is in: its parent's.
        let ahead = seen.map_vector([0.0, 0.0, 1.0]);
        let length = (ahead[0] * ahead[0] + ahead[1] * ahead[1] + ahead[2] * ahead[2]).sqrt();
        if length < 1e-6 {
            return false;
        }
        let mut step = [ahead[0] / length * travel as f32, ahead[1] / length * travel as f32, ahead[2] / length * travel as f32];
        let parent = scene.layers[camera].parent_id.clone();
        if !parent.is_empty() {
            if let Some(holder) = scene.layers.iter().position(|h| h.id == parent) {
                let Some(back) = frames.world_matrix(holder, from).inverted() else { return false };
                step = back.map_vector(step);
            }
        }
        (step, frames.focus_distance(camera, from))
    };
    let pull_focus = scene.layers[camera].dof_enabled && scene.layers[camera].dof_follow_id.is_empty();
    let l = Arc::make_mut(&mut scene.layers[camera]);
    let (start_key, end_key) = (from - l.start, to - l.start);
    let ease = if eased { "easeInOut" } else { "linear" };
    for (axis, index) in [slot::POSITION_X, slot::POSITION_Y, slot::POSITION_Z].into_iter().enumerate() {
        let along = f64::from(step[axis]);
        if along.abs() < 1e-6 {
            continue;
        }
        let here = l.p[index].keyed_at(start_key);
        key_move(&mut l.p[index], start_key, end_key, here, here + along, ease);
    }
    // The layer's size on screen goes with Zoom over its depth: kept.
    let zoom_now = l.p[slot::CAMERA_ZOOM].keyed_at(start_key);
    key_move(&mut l.p[slot::CAMERA_ZOOM], start_key, end_key, zoom_now, zoom_now * (depth - travel) / depth, ease);
    if pull_focus {
        let at = l.find_extra(&focus_curve()).unwrap_or_else(|| l.add_extra(&focus_curve(), focus_now));
        if let Some(p) = l.at_mut(at) {
            key_move(p, start_key, end_key, focus_now, (focus_now - travel).max(1.0), ease);
        }
    }
    true
}

// ---- Camera Moves ----------------------------------------------------------------

/// What one of Camera Moves' moves does to the camera (Layer > Camera >
/// Camera Moves; the moves camera operators make, which After Effects leaves
/// to keyframes by hand and the Qt program has not).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Move {
    /// Along the camera's own axis -- 0 across (to its right), 1 down, 2 the
    /// way it looks -- `sign` the way along it.
    Slide { axis: usize, sign: f64 },
    /// Its own Rotation X (0, tilting up), Y (1, panning right) or Z (2,
    /// rolling right), `sign` the way.
    Turn { axis: usize, sign: f64 },
    /// Round the point it is focused on, by turning its Orbit Empty about
    /// Y: `sign` 1 to the camera's left.
    Orbit { sign: f64 },
    /// Round that point and toward it together: a spiral in.
    Spiral,
    /// Zoom pushed to the share given.
    Zoom,
}

/// One of Camera Moves' moves, as the menu lists it.
pub struct CameraMove {
    pub name: &'static str,
    pub how: Move,
    /// How much by default, in `unit` (a slide sized again to the Main and
    /// the camera, [`camera_move_default`]).
    pub amount: f64,
    pub unit: &'static str,
    /// How long by default.
    pub seconds: f64,
    /// Its first key's ease by default (a name keys::ease_by_name knows).
    pub ease: &'static str,
    /// Whether it turns motion blur on by default.
    pub blur: bool,
    pub about: &'static str,
}

pub const CAMERA_MOVES: [CameraMove; 18] = [
    CameraMove { name: "Dolly In", how: Move::Slide { axis: 2, sign: 1.0 }, amount: 400.0, unit: " px", seconds: 2.0, ease: "easeInOut", blur: false, about: "The camera travels forward, the way it looks: what is near grows faster than what is far." },
    CameraMove { name: "Dolly Out", how: Move::Slide { axis: 2, sign: -1.0 }, amount: 400.0, unit: " px", seconds: 2.0, ease: "easeInOut", blur: false, about: "The camera travels back, the way it looks, and the scene opens up round what it frames." },
    CameraMove { name: "Truck Left", how: Move::Slide { axis: 0, sign: -1.0 }, amount: 300.0, unit: " px", seconds: 2.0, ease: "easeInOut", blur: false, about: "The camera slides to its left, still looking ahead: the near passes faster than the far." },
    CameraMove { name: "Truck Right", how: Move::Slide { axis: 0, sign: 1.0 }, amount: 300.0, unit: " px", seconds: 2.0, ease: "easeInOut", blur: false, about: "The camera slides to its right, still looking ahead: the near passes faster than the far." },
    CameraMove { name: "Crane Up", how: Move::Slide { axis: 1, sign: -1.0 }, amount: 200.0, unit: " px", seconds: 2.0, ease: "easeInOut", blur: false, about: "The camera rises straight up its own upright (a pedestal), looking the way it does." },
    CameraMove { name: "Crane Down", how: Move::Slide { axis: 1, sign: 1.0 }, amount: 200.0, unit: " px", seconds: 2.0, ease: "easeInOut", blur: false, about: "The camera sinks straight down its own upright (a pedestal), looking the way it does." },
    CameraMove { name: "Pan Left", how: Move::Turn { axis: 1, sign: -1.0 }, amount: 30.0, unit: "\u{00B0}", seconds: 2.0, ease: "easeInOut", blur: false, about: "The camera turns to its left where it stands (Rotation Y)." },
    CameraMove { name: "Pan Right", how: Move::Turn { axis: 1, sign: 1.0 }, amount: 30.0, unit: "\u{00B0}", seconds: 2.0, ease: "easeInOut", blur: false, about: "The camera turns to its right where it stands (Rotation Y)." },
    CameraMove { name: "Tilt Up", how: Move::Turn { axis: 0, sign: 1.0 }, amount: 20.0, unit: "\u{00B0}", seconds: 2.0, ease: "easeInOut", blur: false, about: "The camera tips up where it stands (Rotation X)." },
    CameraMove { name: "Tilt Down", how: Move::Turn { axis: 0, sign: -1.0 }, amount: 20.0, unit: "\u{00B0}", seconds: 2.0, ease: "easeInOut", blur: false, about: "The camera tips down where it stands (Rotation X)." },
    CameraMove { name: "Roll Left", how: Move::Turn { axis: 2, sign: -1.0 }, amount: 15.0, unit: "\u{00B0}", seconds: 1.5, ease: "easeInOut", blur: false, about: "The camera leans its top to the left (a Dutch angle): the picture turns the other way." },
    CameraMove { name: "Roll Right", how: Move::Turn { axis: 2, sign: 1.0 }, amount: 15.0, unit: "\u{00B0}", seconds: 1.5, ease: "easeInOut", blur: false, about: "The camera leans its top to the right (a Dutch angle): the picture turns the other way." },
    CameraMove { name: "Orbit Left", how: Move::Orbit { sign: 1.0 }, amount: 90.0, unit: "\u{00B0}", seconds: 3.0, ease: "easeInOut", blur: false, about: "The camera swings to its left round the point it is focused on, looking at it all the way: its Orbit Empty turns (one is made if it has none)." },
    CameraMove { name: "Orbit Right", how: Move::Orbit { sign: -1.0 }, amount: 90.0, unit: "\u{00B0}", seconds: 3.0, ease: "easeInOut", blur: false, about: "The camera swings to its right round the point it is focused on, looking at it all the way: its Orbit Empty turns (one is made if it has none)." },
    CameraMove { name: "Spiral In", how: Move::Spiral, amount: 120.0, unit: "\u{00B0}", seconds: 3.0, ease: "easeInOut", blur: false, about: "The camera swings round the point it is focused on and closes in on it, two fifths of the way: a spiral. Below nought it swings the other way." },
    CameraMove { name: "Crash Zoom", how: Move::Zoom, amount: 200.0, unit: " %", seconds: 0.4, ease: "easeOut", blur: true, about: "Zoom shoots in where the camera stands -- to twice by default -- in a moment." },
    CameraMove { name: "Whip Pan Left", how: Move::Turn { axis: 1, sign: -1.0 }, amount: 90.0, unit: "\u{00B0}", seconds: 0.3, ease: "easeInOut", blur: true, about: "The camera whips round to its left so fast the picture streaks: a cut that moves." },
    CameraMove { name: "Whip Pan Right", how: Move::Turn { axis: 1, sign: 1.0 }, amount: 90.0, unit: "\u{00B0}", seconds: 0.3, ease: "easeInOut", blur: true, about: "The camera whips round to its right so fast the picture streaks: a cut that moves." },
];

/// What a move of the kind given takes by default for `camera`: a slide
/// ahead or back 30% of the way to the point it is focused on, one across
/// or up and down a fifth of the Main (to the nearest ten pixels); the others
/// as listed.
pub fn camera_move_default(scene: &Scene, camera: usize, kind: usize) -> f64 {
    let Some(m) = CAMERA_MOVES.get(kind) else { return 0.0 };
    let tens = |v: f64| (v / 10.0).round().max(1.0) * 10.0;
    match m.how {
        Move::Slide { axis: 2, .. } if camera < scene.layers.len() => tens(Frames::new(scene).focus_distance(camera, scene.frame.round()).max(1.0) * 0.3),
        Move::Slide { axis: 0, .. } => tens(f64::from(scene.width) * 0.2),
        Move::Slide { axis: 1, .. } => tens(f64::from(scene.height) * 0.2),
        _ => m.amount,
    }
}

/// What a camera move did besides keying the camera: the Orbit Empty it
/// turned, and how many layers it switched motion blur on for.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Moved {
    pub orbit_empty: Option<usize>,
    pub blurred: usize,
}

/// The camera keyed sliding `by` pixels along its own axis `axis` (0 to its
/// right, 1 down, 2 the way it looks) from Main frame `from` to `to`, in the
/// space its Position is in, as Dolly Zoom moves it; Focus Distance pulled
/// along with a move ahead while Depth of Field is on and follows no layer.
/// False where it has no way to go.
fn slide_camera(scene: &mut Scene, camera: usize, axis: usize, by: f64, from: f64, to: f64, ease: &str) -> bool {
    let (step, focus_now) = {
        let frames = Frames::new(scene);
        let seen = frames.world_matrix(camera, from);
        let mut unit = [0.0f32; 3];
        unit[axis] = 1.0;
        let way = seen.map_vector(unit);
        let length = (way[0] * way[0] + way[1] * way[1] + way[2] * way[2]).sqrt();
        if !(length > 1e-6) {
            return false;
        }
        let mut step = way.map(|v| v / length * by as f32);
        let parent = scene.layers[camera].parent_id.clone();
        if !parent.is_empty() {
            if let Some(holder) = scene.layers.iter().position(|h| h.id == parent) {
                let Some(back) = frames.world_matrix(holder, from).inverted() else { return false };
                step = back.map_vector(step);
            }
        }
        (step, frames.focus_distance(camera, from))
    };
    let pull_focus = axis == 2 && scene.layers[camera].dof_enabled && scene.layers[camera].dof_follow_id.is_empty();
    let l = Arc::make_mut(&mut scene.layers[camera]);
    let (start, end) = (from - l.start, to - l.start);
    // Every axis keyed, still or not, so Position's path keeps the keys together.
    for (k, index) in [slot::POSITION_X, slot::POSITION_Y, slot::POSITION_Z].into_iter().enumerate() {
        let here = l.p[index].keyed_at(start);
        key_move(&mut l.p[index], start, end, here, here + f64::from(step[k]), ease);
    }
    if pull_focus {
        let at = l.find_extra(&focus_curve()).unwrap_or_else(|| l.add_extra(&focus_curve(), focus_now));
        if let Some(p) = l.at_mut(at) {
            key_move(p, start, end, focus_now, (focus_now - by).max(1.0), ease);
        }
    }
    true
}

/// A layer's own property keyed from what it is at Main frame `from` to that
/// and `by` at `to`.
fn key_by(scene: &mut Scene, li: usize, index: usize, by: f64, from: f64, to: f64, ease: &str) {
    let l = Arc::make_mut(&mut scene.layers[li]);
    let (start, end) = (from - l.start, to - l.start);
    let here = l.p[index].keyed_at(start);
    key_move(&mut l.p[index], start, end, here, here + by, ease);
}

/// The camera's Orbit Empty: the 3D Empty it hangs from, or one made now
/// (Create Orbit Empty) where it hangs from none, or from another kind of layer.
fn orbit_empty_of(scene: &mut Scene, camera: usize, group: &Wtf8) -> Option<usize> {
    let parent = scene.layers[camera].parent_id.clone();
    if !parent.is_empty() {
        if let Some(at) = scene.layers.iter().position(|l| l.id == parent && l.kind == "empty" && l.three_d) {
            return Some(at);
        }
    }
    create_orbit_empty(scene, camera, group)
}

/// Motion blur on for the Main and for every 3D layer a camera sees (not a
/// camera, a light, an empty or a sound): how many layers it was switched on for.
fn blur_what_it_sees(scene: &mut Scene) -> usize {
    scene.motion_blur = true;
    let mut switched = 0;
    for l in &mut scene.layers {
        if l.three_d && !l.motion_blur && !["camera", "light", "empty", "audio"].iter().any(|k| l.kind == *k) {
            Arc::make_mut(l).motion_blur = true;
            switched += 1;
        }
    }
    switched
}

/// cameraMove: `CAMERA_MOVES[kind]` keyed on `camera` by `amount` (in its
/// unit) from the playhead over `frames`, the first keys eased as `ease`
/// names. An orbit or a spiral turns the camera's Orbit Empty, made first
/// where it has none; `blur` switches motion blur on for the Main and the 3D
/// layers the camera sees, for the streaks of a whip pan or a crash zoom.
/// Why not, where it cannot.
#[allow(clippy::too_many_arguments)]
pub fn camera_move(scene: &mut Scene, camera: usize, kind: usize, amount: f64, frames: i32, ease: &str, blur: bool, group: &Wtf8) -> Result<Moved, &'static str> {
    let Some(m) = CAMERA_MOVES.get(kind) else { return Err("There is no such camera move.") };
    if camera >= scene.layers.len() || scene.layers[camera].kind != "camera" {
        return Err("Add a camera, or select one, to move it.");
    }
    if !amount.is_finite() || amount.abs() < 1e-9 {
        return Err("A camera move needs an amount other than nought.");
    }
    let from = scene.frame.round();
    let to = from + f64::from(frames.clamp(1, 100_000));
    let id = scene.layers[camera].id.clone();
    let mut moved = Moved::default();
    match m.how {
        Move::Slide { axis, sign } => {
            if !slide_camera(scene, camera, axis, sign * amount, from, to, ease) {
                return Err("The camera has no way to go: its parent cannot be turned back.");
            }
        }
        Move::Turn { axis, sign } => {
            if axis < 2 && !scene.layers[camera].aim_at_id().is_empty() {
                return Err("The camera keeps aimed at a layer, which turns it: switch Keep Aimed off to pan or tilt it.");
            }
            key_by(scene, camera, [slot::ROTATION_X, slot::ROTATION_Y, slot::ROTATION][axis], sign * amount, from, to, ease);
        }
        Move::Orbit { sign } => {
            let empty = orbit_empty_of(scene, camera, group).ok_or("The camera could not be given an Orbit Empty to swing it.")?;
            key_by(scene, empty, slot::ROTATION_Y, sign * amount, from, to, ease);
            moved.orbit_empty = Some(empty);
        }
        Move::Spiral => {
            let empty = orbit_empty_of(scene, camera, group).ok_or("The camera could not be given an Orbit Empty to swing it.")?;
            let camera = scene.layers.iter().position(|l| l.id == id).ok_or("The camera is gone.")?;
            let frames = Frames::new(scene);
            let (eye, middle) = (frames.world_matrix(camera, from).map([0.0; 3]), frames.world_matrix(empty, from).map([0.0; 3]));
            let distance = f64::from(((eye[0] - middle[0]).powi(2) + (eye[1] - middle[1]).powi(2) + (eye[2] - middle[2]).powi(2)).sqrt());
            key_by(scene, empty, slot::ROTATION_Y, amount, from, to, ease);
            if distance > 1.0 && !slide_camera(scene, camera, 2, distance * 0.4, from, to, ease) {
                return Err("The camera has no way to go: its parent cannot be turned back.");
            }
            moved.orbit_empty = Some(empty);
        }
        Move::Zoom => {
            let l = Arc::make_mut(&mut scene.layers[camera]);
            let (start, end) = (from - l.start, to - l.start);
            let here = l.p[slot::CAMERA_ZOOM].keyed_at(start);
            key_move(&mut l.p[slot::CAMERA_ZOOM], start, end, here, here * amount / 100.0, ease);
        }
    }
    if blur {
        moved.blurred = blur_what_it_sees(scene);
    }
    Ok(moved)
}

// ---- Handheld Camera and Camera on Beats ------------------------------------------

/// How often each style wanders (times a second), in how many layers of
/// detail, and how far: Position X, Y and Z in pixels, then Rotation X, Y and
/// Z in degrees.
struct Wander {
    often: f64,
    detail: i32,
    reach: [f64; 6],
}

const WANDERS: [Wander; 4] = [
    Wander { often: 0.6, detail: 3, reach: [4.0, 3.0, 2.0, 0.3, 0.3, 0.2] },
    Wander { often: 1.2, detail: 3, reach: [6.0, 10.0, 4.0, 0.6, 0.5, 0.4] },
    Wander { often: 2.2, detail: 3, reach: [12.0, 20.0, 8.0, 1.2, 1.0, 0.8] },
    Wander { often: 6.0, detail: 2, reach: [25.0, 25.0, 10.0, 1.5, 1.5, 2.0] },
];

/// The names of the styles Handheld Camera and Camera on Beats offer.
pub const SHAKE_STYLES: [&str; 4] = ["Steady Hands", "Walking", "Running", "Earthquake"];

fn expression_text(p: &Property) -> String {
    String::from_utf16_lossy(p.expression.text())
}

/// The slider of the camera whose name starts so: its uid and name.
fn slider_of(l: &Layer, wanted: &str) -> Option<(Wtf8, String)> {
    edit::expression_controls(l).into_iter().find(|c| c.kind == "slider" && c.name.to_str().starts_with(wanted)).map(|c| (c.uid, c.name.to_string()))
}

fn slider_curve(uid: &Wtf8) -> Wtf8 {
    edit::expression_control_curve(uid, edit::expression_control_value_name("slider"))
}

/// Whether `p` carries the shake's own expression, made here before.
fn shaking(p: &Property, slider_name: &str) -> bool {
    let text = expression_text(p);
    !slider_name.is_empty() && text.starts_with("wiggle(") && text.contains(&format!("effect(\"{slider_name}\")"))
}

/// handheldCameraCore: the camera's Position and Rotation wander as a camera
/// held by hand does -- `style` 0 Steady Hands, 1 Walking, 2 Running, 3
/// Earthquake; -1 the shake taken off -- by wiggle expressions `speed`
/// percent as quick, as much as the camera's Shake Amount slider says
/// (`amount` percent, set when it is not keyed). A property with an
/// expression of the person's own is left as it is. How many properties
/// changed, -1 for no camera.
pub fn handheld_camera(scene: &mut Scene, camera: usize, style: i32, amount: f64, speed: f64) -> i32 {
    if camera >= scene.layers.len() || scene.layers[camera].kind != "camera" {
        return -1;
    }
    let shaken = [slot::POSITION_X, slot::POSITION_Y, slot::POSITION_Z, slot::ROTATION_X, slot::ROTATION_Y, slot::ROTATION];
    let wanted = "Shake Amount";
    let c = &scene.layers[camera];
    let slider = slider_of(c, wanted);
    let slider_name = slider.as_ref().map(|(_, n)| n.clone()).unwrap_or_default();
    let free = |p: &Property| expression_text(p).trim().is_empty() || shaking(p, &slider_name);
    let shakeable = shaken.iter().filter(|&&i| if style < 0 { shaking(&c.p[i], &slider_name) } else { free(&c.p[i]) }).count() as i32;
    if shakeable == 0 && (style >= 0 || slider.is_none()) {
        return 0;
    }
    if style < 0 {
        let l = Arc::make_mut(&mut scene.layers[camera]);
        for &i in &shaken {
            if shaking(&l.p[i], &slider_name) {
                l.p[i].expression = Expression::none();
            }
        }
        if let Some((uid, _)) = &slider {
            edit::remove_expression_control(l, uid);
        }
    } else {
        let w = &WANDERS[style.clamp(0, 3) as usize];
        // Which of them are free to shake, before the slider's name can change.
        let here: Vec<bool> = shaken.iter().map(|&i| free(&c.p[i])).collect();
        let l = Arc::make_mut(&mut scene.layers[camera]);
        let (uid, name) = match slider {
            Some(found) => found,
            None => {
                let uid = edit::add_expression_control(l, "slider", wanted);
                let name = edit::expression_controls(l).into_iter().find(|c| c.uid == uid).map(|c| c.name.to_string()).unwrap_or_default();
                (uid, name)
            }
        };
        if let Some(at) = l.find_extra(&slider_curve(&uid)) {
            if let Some(p) = l.at_mut(at) {
                if p.keys.is_empty() {
                    p.base = amount;
                }
            }
        }
        let often = edit::qt_g(w.often * speed.max(1.0) / 100.0);
        for (k, &i) in shaken.iter().enumerate() {
            if !here[k] {
                continue;
            }
            let text = format!("wiggle({often}, {} * effect(\"{name}\")(\"Slider\") / 100, {}, .5)", edit::qt_g(w.reach[k]), w.detail);
            edit::set_expression_text(&mut l.p[i], &text);
        }
    }
    Arc::make_mut(&mut scene.layers[camera]).expanded = true;
    shakeable
}

/// A slider's keys made anew: calm until the first hit, then on each hit the
/// value asked, easing out back to calm over the settle -- or up to the
/// frame before the next hit, when that comes sooner -- and calm until the
/// next.
fn key_hits(slider: &mut Property, hits: &[f64], settle: f64, calm: f64, on_hit: f64) {
    slider.keys.edit(|list| list.clear());
    let mut put = |t: f64, v: f64, kind: u32| {
        slider.keys.edit(|list| {
            keys::set(list, t, v);
            for k in list.keys_mut() {
                if (k.frame - t).abs() < 1e-9 {
                    k.ease = Ease { kind, name: 0 };
                    k.custom = false;
                }
            }
        });
    };
    put(hits[0] - 1.0, calm, keys::KIND_HOLD);
    for (i, &h) in hits.iter().enumerate() {
        let settled = if i + 1 < hits.len() { f64::min(h + settle, hits[i + 1] - 1.0) } else { h + settle };
        put(h, on_hit, keys::KIND_EASE_OUT);
        if settled > h {
            put(settled, calm, keys::KIND_HOLD);
        }
    }
}

/// How the camera's shake and punch are asked for (cameraOnBeatsCore).
#[derive(Clone, Debug)]
pub struct BeatOptions {
    /// 0..=3 a style of Handheld Camera; negative leaves the shake as it is.
    pub shake_style: i32,
    pub calm_percent: f64,
    pub hit_percent: f64,
    /// 0: no Zoom punch.
    pub punch_percent: f64,
    pub settle_frames: i32,
    pub every_nth: i32,
    pub hand_markers_too: bool,
}

impl Default for BeatOptions {
    fn default() -> BeatOptions {
        BeatOptions { shake_style: 3, calm_percent: 0.0, hit_percent: 250.0, punch_percent: 6.0, settle_frames: 8, every_nth: 1, hand_markers_too: false }
    }
}

/// cameraOnBeatsCore: the camera shaken, its Zoom punched in, or both, on the
/// Main's beat markers -- every Nth one, the markers placed by hand too when
/// asked -- each hit settling over the settle. Both are expressions reading
/// sliders keyed on the hits, so the keys can be moved and the values
/// changed. How many hits were keyed; -1 for a layer that is not a camera.
pub fn camera_on_beats(scene: &mut Scene, camera: usize, o: &BeatOptions) -> i32 {
    if camera >= scene.layers.len() || scene.layers[camera].kind != "camera" {
        return -1;
    }
    // The hits, in the camera's own whole frames, picked as Pulse on Beats picks them.
    let mut marks: Vec<Marker> = scene.markers.clone();
    marks.sort_by(|a, b| a.frame.total_cmp(&b.frame));
    let mut hits: Vec<f64> = Vec::new();
    {
        let seen = &scene.layers[camera];
        let mut counted = 0;
        for m in &marks {
            if !m.beat && !o.hand_markers_too {
                continue;
            }
            let this = counted;
            counted += 1;
            if this % o.every_nth.max(1) != 0 {
                continue;
            }
            let at = (m.frame - seen.start).round();
            if at < 0.0 || at >= seen.duration {
                continue;
            }
            if hits.last().is_none_or(|&last| at > last) {
                hits.push(at);
            }
        }
    }
    if hits.is_empty() {
        return 0;
    }
    let settle = f64::from(o.settle_frames.max(1));
    // The Zoom free to punch: no expression, or the punch's own.
    let punch_wanted = "Zoom Punch";
    let punch_slider = slider_of(&scene.layers[camera], punch_wanted);
    let mut punch = o.punch_percent > 0.0;
    if punch {
        let zoom = expression_text(&scene.layers[camera].p[slot::CAMERA_ZOOM]);
        punch = zoom.trim().is_empty() || punch_slider.as_ref().is_some_and(|(_, name)| zoom.contains(&format!("effect(\"{name}\")")));
    }
    if o.shake_style < 0 && !punch {
        return 0;
    }
    // The shake as Handheld Camera makes it; its step is this one.
    let shaken = o.shake_style >= 0 && handheld_camera(scene, camera, o.shake_style, o.calm_percent, 100.0) > 0;
    if !shaken && !punch {
        return 0;
    }
    let l = Arc::make_mut(&mut scene.layers[camera]);
    if shaken {
        if let Some((uid, _)) = slider_of(l, "Shake Amount") {
            if let Some(at) = l.find_extra(&slider_curve(&uid)) {
                if let Some(p) = l.at_mut(at) {
                    key_hits(p, &hits, settle, o.calm_percent, o.hit_percent);
                }
            }
        }
    }
    if punch {
        let (uid, name) = match punch_slider {
            Some(found) => found,
            None => {
                let uid = edit::add_expression_control(l, "slider", punch_wanted);
                let name = edit::expression_controls(l).into_iter().find(|c| c.uid == uid).map(|c| c.name.to_string()).unwrap_or_default();
                (uid, name)
            }
        };
        edit::set_expression_text(&mut l.p[slot::CAMERA_ZOOM], &format!("value * (1 + effect(\"{name}\")(\"Slider\") / 100)"));
        if let Some(at) = l.find_extra(&slider_curve(&uid)) {
            if let Some(p) = l.at_mut(at) {
                key_hits(p, &hits, settle, 0.0, o.punch_percent);
            }
        }
    }
    l.expanded = true;
    hits.len() as i32
}

/// The matrix a camera stands in, for tests and the app's checks.
pub fn camera_world(scene: &Scene, camera: usize, frame: f64) -> Matrix4 {
    Frames::new(scene).world_matrix(camera, frame)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A 1280 x 720 Main with a camera (index 0, standing back by its zoom)
    /// and a plain layer (index 1) five hundred pixels to the right of
    /// where the camera looks, on the picture plane.
    fn scene() -> Scene {
        let mut s = Scene::default();
        s.width = 1280;
        s.height = 720;
        s.fps = 30;
        s.frames = 300;
        let mut l = Layer::new();
        l.name = "Subject".into();
        l.kind = "shape".into();
        l.duration = 300.0;
        l.p[slot::POSITION_X].base = 640.0 + 500.0;
        l.p[slot::POSITION_Y].base = 360.0;
        s.layers.push(Arc::new(l));
        assert_eq!(edit::add_layer(&mut s, "camera", &Wtf8::new()), Some(0));
        s
    }

    fn zoom_of(s: &Scene) -> f64 {
        s.layers[0].p[slot::CAMERA_ZOOM].base
    }

    /// Where the camera stands in the Main at `frame`.
    fn eye(s: &Scene, camera: usize, frame: f64) -> [f64; 3] {
        Frames::new(s).world_matrix(camera, frame).map([0.0; 3]).map(f64::from)
    }

    /// Its own axis `unit` in the Main at `frame`, a unit long.
    fn axis_of(s: &Scene, camera: usize, frame: f64, unit: [f32; 3]) -> [f64; 3] {
        let v = Frames::new(s).world_matrix(camera, frame).map_vector(unit).map(f64::from);
        let n = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
        v.map(|x| x / n)
    }

    fn gap(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
        [b[0] - a[0], b[1] - a[1], b[2] - a[2]]
    }

    fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
        a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
    }

    fn length(a: [f64; 3]) -> f64 {
        dot(a, a).sqrt()
    }

    fn kind(name: &str) -> usize {
        CAMERA_MOVES.iter().position(|m| m.name == name).expect(name)
    }

    fn moved(s: &mut Scene, camera: usize, name: &str, amount: f64) -> Result<Moved, &'static str> {
        camera_move(s, camera, kind(name), amount, 30, "easeInOut", false, &Wtf8::new())
    }

    /// Dolly, Truck and Crane slide the camera along its own axes -- turned
    /// toward the subject, not the Main's -- from the playhead, keyed there
    /// and thirty frames on.
    #[test]
    fn camera_moves_slide_along_the_cameras_own_axes() {
        let mut s = scene();
        look_at(&mut s, 0, 1).expect("turns");
        s.frame = 10.0;
        let (before, ahead, right) = (eye(&s, 0, 10.0), axis_of(&s, 0, 10.0, [0.0, 0.0, 1.0]), axis_of(&s, 0, 10.0, [1.0, 0.0, 0.0]));
        moved(&mut s, 0, "Dolly In", 300.0).expect("dollies");
        let d = gap(before, eye(&s, 0, 40.0));
        assert!((0..3).all(|i| (d[i] - 300.0 * ahead[i]).abs() < 0.05), "{d:?} along {ahead:?}");
        assert!(length(gap(before, eye(&s, 0, 10.0))) < 1e-3, "still at the first key");
        let halfway = length(gap(before, eye(&s, 0, 25.0)));
        assert!((halfway - 150.0).abs() < 1.0, "eased in and out, halfway at the middle: {halfway}");
        let mut s = scene();
        look_at(&mut s, 0, 1).expect("turns");
        moved(&mut s, 0, "Truck Right", 250.0).expect("trucks");
        let d = gap(before_of(&scene_turned()), eye(&s, 0, 30.0));
        assert!((dot(d, right) - 250.0).abs() < 0.05 && dot(d, ahead).abs() < 0.05, "{d:?}");
        // Up its own upright: the Main's up for a camera not tipped.
        let mut s = scene();
        let before = eye(&s, 0, 0.0);
        moved(&mut s, 0, "Crane Up", 200.0).expect("rises");
        let d = gap(before, eye(&s, 0, 30.0));
        assert!((d[1] + 200.0).abs() < 0.05 && d[0].abs() < 0.05 && d[2].abs() < 0.05, "{d:?}");
    }

    fn scene_turned() -> Scene {
        let mut s = scene();
        look_at(&mut s, 0, 1).expect("turns");
        s
    }

    fn before_of(s: &Scene) -> [f64; 3] {
        eye(s, 0, 0.0)
    }

    /// Pan, Tilt and Roll turn it where it stands: Tilt Up looks up the Main
    /// (its Y the other way), Roll Right leans its top to the right.
    #[test]
    fn camera_moves_turn_it_where_it_stands() {
        let mut s = scene();
        let before = eye(&s, 0, 0.0);
        moved(&mut s, 0, "Pan Right", 30.0).expect("pans");
        assert!((s.layers[0].p[slot::ROTATION_Y].keyed_at(30.0) - 30.0).abs() < 1e-9);
        assert!(axis_of(&s, 0, 30.0, [0.0, 0.0, 1.0])[0] > 0.45, "looks right");
        assert!(length(gap(before, eye(&s, 0, 30.0))) < 1e-3, "where it stood");
        let mut s = scene();
        moved(&mut s, 0, "Tilt Up", 20.0).expect("tilts");
        assert!(axis_of(&s, 0, 30.0, [0.0, 0.0, 1.0])[1] < -0.3, "looks up");
        let mut s = scene();
        moved(&mut s, 0, "Roll Right", 15.0).expect("rolls");
        assert!(axis_of(&s, 0, 30.0, [0.0, -1.0, 0.0])[0] > 0.2, "its top to the right");
        // Kept aimed at a layer, it is the aim that turns it.
        let mut s = scene();
        let target = s.layers[1].id.clone();
        Arc::make_mut(&mut s.layers[0]).set_aim_at_id(&target);
        assert!(moved(&mut s, 0, "Pan Left", 30.0).is_err());
        assert!(moved(&mut s, 0, "Roll Left", 10.0).is_ok(), "a roll still turns it");
    }

    /// An orbit swings the camera round the point it is focused on by an
    /// Orbit Empty made for it: on an arc, as far from that point all the way,
    /// looking at it; Orbit Left to the camera's left. Again, the same Empty.
    #[test]
    fn camera_moves_orbit_round_the_point_in_focus() {
        let mut s = scene();
        let (before, right) = (eye(&s, 0, 0.0), axis_of(&s, 0, 0.0, [1.0, 0.0, 0.0]));
        let layers = s.layers.len();
        let done = moved(&mut s, 0, "Orbit Left", 90.0).expect("orbits");
        assert_eq!(s.layers.len(), layers + 1, "an Orbit Empty made");
        let empty = done.orbit_empty.expect("its Empty");
        let camera = s.layers.iter().position(|l| l.kind == "camera").expect("the camera");
        assert_eq!(s.layers[camera].parent_id, s.layers[empty].id);
        let middle = eye(&s, empty, 0.0);
        let reach = length(gap(middle, before));
        for frame in [0.0, 5.0, 10.0, 15.0, 20.0, 25.0, 30.0] {
            let at = eye(&s, camera, frame);
            assert!((length(gap(middle, at)) - reach).abs() < 0.5, "frame {frame}: {} from the middle, not {reach}", length(gap(middle, at)));
            let toward = gap(at, middle).map(|v| v / reach);
            assert!(dot(axis_of(&s, camera, frame, [0.0, 0.0, 1.0]), toward) > 0.999, "frame {frame}: looks at the middle");
        }
        assert!(dot(gap(before, eye(&s, camera, 30.0)), right) < -0.5 * reach, "to its left");
        // Its Empty turned again, not another made.
        s.frame = 30.0;
        let again = camera_move(&mut s, camera, kind("Orbit Right"), 90.0, 30, "easeInOut", false, &Wtf8::new()).expect("orbits back");
        assert_eq!((again.orbit_empty, s.layers.len()), (Some(empty), layers + 1));
        assert!(length(gap(before, eye(&s, camera, 60.0))) < 0.5, "back where it began");
    }

    /// A spiral swings round and closes in two fifths of the way; a crash
    /// zoom doubles Zoom and, asked, switches motion blur on for the 3D
    /// layers the camera sees.
    #[test]
    fn camera_moves_spiral_in_and_crash_zoom() {
        let mut s = scene();
        Arc::make_mut(&mut s.layers[1]).three_d = true;
        let before = eye(&s, 0, 0.0);
        let done = moved(&mut s, 0, "Spiral In", 120.0).expect("spirals");
        let empty = done.orbit_empty.expect("its Empty");
        let camera = s.layers.iter().position(|l| l.kind == "camera").expect("the camera");
        let middle = eye(&s, empty, 0.0);
        let (from, to) = (length(gap(middle, before)), length(gap(middle, eye(&s, camera, 30.0))));
        assert!((to - 0.6 * from).abs() < 0.5, "{to} of {from}");
        let mut s = scene();
        Arc::make_mut(&mut s.layers[1]).three_d = true;
        s.motion_blur = false;
        let zoom = zoom_of(&s);
        let done = camera_move(&mut s, 0, kind("Crash Zoom"), 200.0, 12, "easeOut", true, &Wtf8::new()).expect("zooms");
        assert!((s.layers[0].p[slot::CAMERA_ZOOM].keyed_at(12.0) - 2.0 * zoom).abs() < 1e-6);
        assert_eq!(done.blurred, 1);
        assert!(s.motion_blur && s.layers[1].motion_blur);
        assert!(moved(&mut s, 0, "Dolly In", 0.0).is_err(), "nought is no move");
    }

    #[test]
    fn the_camera_for_a_command_is_the_selected_one_or_the_one_showing() {
        let s = scene();
        assert_eq!(camera_for_command(&s, &[1]), (Some(0), Some(1)));
        assert_eq!(camera_for_command(&s, &[0, 1]), (Some(0), Some(1)));
        assert_eq!(camera_for_command(&s, &[]), (Some(0), None));
    }

    #[test]
    fn looking_at_a_layer_turns_the_camera_toward_it_and_nothing_else() {
        let mut s = scene();
        look_at(&mut s, 0, 1).expect("turns");
        let c = &s.layers[0];
        let expected = 500.0f64.atan2(zoom_of(&s)).to_degrees();
        assert!((c.p[slot::ROTATION_Y].base - expected).abs() < 1e-3, "{} vs {expected}", c.p[slot::ROTATION_Y].base);
        assert!(c.p[slot::ROTATION_X].base.abs() < 1e-3);
        // Now it looks straight at the middle of that layer.
        let frames = Frames::new(&s);
        let eye = frames.world_matrix(0, 0.0).map([0.0; 3]);
        let ahead = frames.world_matrix(0, 0.0).map_vector([0.0, 0.0, 1.0]);
        let to = [1140.0 - eye[0], 360.0 - eye[1], 0.0 - eye[2]];
        let k = (to[0] * to[0] + to[1] * to[1] + to[2] * to[2]).sqrt();
        let along = (ahead[0] * to[0] + ahead[1] * to[1] + ahead[2] * to[2]) / k;
        assert!(along > 0.99999, "{along}");
    }

    /// A camera turned by its Orientation looks at the layer all the same, and keeps aimed at it.
    #[test]
    fn a_turned_camera_looks_at_the_layer_all_the_same() {
        let looks_at_it = |s: &Scene| {
            let frames = Frames::new(s);
            let (m, target) = (frames.world_matrix(0, 0.0), frames.world_matrix(1, 0.0).map([0.0; 3]));
            let (eye, ahead) = (m.map([0.0; 3]), m.map_vector([0.0, 0.0, 1.0]));
            let to = [0, 1, 2].map(|k| target[k] - eye[k]);
            (0..3).map(|k| ahead[k] * to[k]).sum::<f32>() / to.iter().map(|v| v * v).sum::<f32>().sqrt()
        };
        let turned = |s: &mut Scene| {
            for (p, v) in orientation::SLOTS.into_iter().zip([12.0, 330.0, 20.0]) {
                Arc::make_mut(&mut s.layers[0]).p[p].base = v;
            }
        };
        let mut s = scene();
        turned(&mut s);
        assert!(looks_at_it(&s) < 0.999);
        look_at(&mut s, 0, 1).expect("turns");
        assert!(looks_at_it(&s) > 0.9999, "{}", looks_at_it(&s));
        assert_eq!(orientation::SLOTS.map(|p| s.layers[0].p[p].base), [12.0, 330.0, 20.0]);

        // Aimed from here on: only the lean about its own way of looking stays.
        let mut s = scene();
        turned(&mut s);
        let id = s.layers[1].id.clone();
        let said = set_keep_aimed(&mut s, &[0], &id).expect("aims");
        assert!(looks_at_it(&s) > 0.9999 && !said.contains("turn it on top"), "{said}");
        assert_eq!(orientation::SLOTS.map(|p| s.layers[0].p[p].base), [0.0, 0.0, 20.0]);
        let mut s = scene();
        for p in orientation::SLOTS {
            edit::set_animated(&mut s, 0, p, 0.0, 10.0, true);
        }
        let id = s.layers[1].id.clone();
        assert!(set_keep_aimed(&mut s, &[0], &id).expect("aims").contains("Its own Orientation keys turn it on top."));
    }

    #[test]
    fn a_camera_standing_on_the_layer_has_no_way_to_look() {
        let mut s = scene();
        let at = zoom_of(&s);
        Arc::make_mut(&mut s.layers[1]).three_d = true;
        Arc::make_mut(&mut s.layers[1]).p[slot::POSITION_X].base = 640.0;
        Arc::make_mut(&mut s.layers[1]).p[slot::POSITION_Z].base = -at;
        assert!(look_at(&mut s, 0, 1).is_err());
    }

    #[test]
    fn focusing_on_a_layer_sets_the_distance_to_how_far_ahead_it_is() {
        let mut s = scene();
        Arc::make_mut(&mut s.layers[1]).three_d = true;
        Arc::make_mut(&mut s.layers[1]).p[slot::POSITION_Z].base = 500.0;
        let depth = zoom_of(&s) + 500.0;
        let said = focus_on(&mut s, 0, 1).expect("in front").expect("changed");
        assert!((said - depth).abs() < 1e-3, "{said} vs {depth}");
        assert!((s.layers[0].dof_focus_distance - depth).abs() < 1e-3);
        // Again: already there.
        assert_eq!(focus_on(&mut s, 0, 1), Ok(None));
        // Behind the camera: not in front of it.
        Arc::make_mut(&mut s.layers[1]).p[slot::POSITION_Z].base = -10_000.0;
        assert!(focus_on(&mut s, 0, 1).is_err());
    }

    #[test]
    fn a_focus_distance_that_is_keyed_is_keyed_where_the_playhead_is() {
        let mut s = scene();
        animate_camera_focus(&mut s, 0, true);
        s.frame = 20.0;
        set_camera_focus(&mut s, 0, 800.0);
        let frames = Frames::new(&s);
        assert_eq!(frames.focus_distance(0, 20.0), 800.0);
        assert_eq!(s.layers[0].dof_focus_distance, zoom_of(&s));
        animate_camera_focus(&mut s, 0, false);
        assert!(s.layers[0].find_extra(&focus_curve()).is_none());
    }

    #[test]
    fn following_focus_keeps_the_layer_sharp_wherever_it_goes_and_asking_again_stops_it() {
        let mut s = scene();
        Arc::make_mut(&mut s.layers[1]).three_d = true;
        assert!(!follow_focus(&mut s, 0, 1));
        let near = Frames::new(&s).focus_distance(0, 0.0);
        assert!((near - zoom_of(&s)).abs() < 1e-3);
        // The layer moves back: the focus goes with it.
        Arc::make_mut(&mut s.layers[1]).p[slot::POSITION_Z].base = 300.0;
        let far = Frames::new(&s).focus_distance(0, 0.0);
        assert!((far - (zoom_of(&s) + 300.0)).abs() < 1e-3);
        assert!(follow_focus(&mut s, 0, 1));
        assert!(s.layers[0].dof_follow_id.is_empty());
        assert!((s.layers[0].dof_focus_distance - far).abs() < 1e-3);
    }

    #[test]
    fn keeping_aimed_turns_the_camera_to_the_layer_wherever_it_goes() {
        let mut s = scene();
        let id = s.layers[1].id.clone();
        let said = set_keep_aimed(&mut s, &[0], &id).expect("aims");
        assert!(said.contains("keeps aimed at Subject"), "{said}");
        let look = |s: &Scene| {
            let frames = Frames::new(s);
            let m = frames.world_matrix(0, 0.0);
            let eye = m.map([0.0; 3]);
            let ahead = m.map_vector([0.0, 0.0, 1.0]);
            let target = frames.world_matrix(1, 0.0).map([0.0; 3]);
            let to = [target[0] - eye[0], target[1] - eye[1], target[2] - eye[2]];
            let k = (to[0] * to[0] + to[1] * to[1] + to[2] * to[2]).sqrt();
            (ahead[0] * to[0] + ahead[1] * to[1] + ahead[2] * to[2]) / k
        };
        assert!(look(&s) > 0.99999);
        // The layer goes elsewhere: the camera follows it.
        Arc::make_mut(&mut s.layers[1]).p[slot::POSITION_X].base = 100.0;
        Arc::make_mut(&mut s.layers[1]).p[slot::POSITION_Y].base = 900.0;
        assert!(look(&s) > 0.99999);
        // Asked again with that layer: no more following, and left as it is.
        let said = set_keep_aimed(&mut s, &[0], &Wtf8::new()).expect("stops");
        assert!(said.contains("no longer keeps aimed"), "{said}");
        assert!(s.layers[0].aim_at_id().is_empty());
        assert!(look(&s) > 0.9999, "still aimed where it was: {}", look(&s));
    }

    #[test]
    fn a_light_keeps_aimed_too_and_nothing_can_be_aimed_at_a_camera() {
        let mut s = scene();
        let mut spot = Layer::new();
        spot.kind = "light".into();
        spot.light_kind = 1;
        s.layers.push(Arc::new(spot));
        let subject = s.layers[1].id.clone();
        assert!(set_keep_aimed(&mut s, &[2], &subject).is_ok());
        let camera = s.layers[0].id.clone();
        assert!(set_keep_aimed(&mut s, &[2], &camera).is_err());
        assert!(set_keep_aimed(&mut s, &[2], &subject).is_err(), "already");
    }

    #[test]
    fn fitting_depth_fog_spans_the_selected_layers() {
        let mut s = scene();
        for (z, name) in [(0.0, "Near"), (1000.0, "Far")] {
            let mut l = Layer::new();
            l.name = name.into();
            l.kind = "shape".into();
            l.three_d = true;
            l.p[slot::POSITION_Z].base = z;
            s.layers.push(Arc::new(l));
        }
        assert!(fit_depth_fog(&mut s, 0, &[1]).is_err(), "a flat layer takes no fog");
        let zoom = zoom_of(&s);
        let (start, end) = fit_depth_fog(&mut s, 0, &[2, 3]).expect("fits");
        assert!((start - zoom).abs() < 1e-3 && (end - (zoom + 1000.0)).abs() < 1e-3);
        assert!(s.layers[0].fog_enabled);
        // One layer: it begins halfway to it.
        let (start, end) = fit_depth_fog(&mut s, 0, &[3]).expect("fits");
        assert!((start - end / 2.0).abs() < 1e-6);
    }

    #[test]
    fn racking_focus_keys_the_distance_from_now_to_the_layer() {
        let mut s = scene();
        Arc::make_mut(&mut s.layers[1]).three_d = true;
        Arc::make_mut(&mut s.layers[1]).p[slot::POSITION_Z].base = 400.0;
        s.frame = 10.0;
        assert!(rack_focus(&mut s, 0, 1, 20));
        let at = s.layers[0].find_extra(&focus_curve()).expect("a curve");
        let keys: Vec<(f64, f64)> = s.layers[0].at(at).unwrap().keys.keys().iter().map(|k| (k.frame, k.value)).collect();
        assert_eq!(keys.len(), 2);
        assert_eq!(keys[0].0, 10.0);
        assert!((keys[0].1 - zoom_of(&s)).abs() < 1e-3);
        assert_eq!(keys[1].0, 30.0);
        assert!((keys[1].1 - (zoom_of(&s) + 400.0)).abs() < 1e-3);
        assert_eq!(s.layers[0].at(at).unwrap().keys.keys()[0].ease, keys::ease_by_name("easeInOut"));
        let frames = Frames::new(&s);
        assert!((frames.focus_distance(0, 30.0) - keys[1].1).abs() < 1e-3);
        // Once more, shorter: the keys between the two are gone, the one
        // past them stays.
        assert!(rack_focus(&mut s, 0, 1, 10));
        let frames_of: Vec<f64> = s.layers[0].at(at).unwrap().keys.keys().iter().map(|k| k.frame).collect();
        assert_eq!(frames_of, [10.0, 20.0, 30.0]);
    }

    #[test]
    fn a_dolly_zoom_keeps_the_layer_the_size_it_is() {
        let mut s = scene();
        let zoom = zoom_of(&s);
        // The size of the layer on the screen: zoom over its depth.
        let size = |s: &Scene, frame: f64| {
            let frames = Frames::new(s);
            let (view, z) = frames.camera_view(frame);
            z / f64::from(view.mul(&frames.world_matrix(1, frame)).map([0.0; 3])[2])
        };
        let before = size(&s, 0.0);
        assert!(dolly_zoom(&mut s, 0, 1, 0.5, 30, true));
        let after = size(&s, 30.0);
        assert!((before - after).abs() < 1e-6 * before, "{before} vs {after}");
        let halfway = size(&s, 15.0);
        assert!((before - halfway).abs() < 1e-3 * before, "{before} vs {halfway}");
        // It moved half the way to the layer, and Zoom shrank with it.
        let frames = Frames::new(&s);
        assert!((frames.value(0, slot::POSITION_Z as i32, 30.0) - (-zoom / 2.0)).abs() < 1e-3);
        assert!((frames.value(0, slot::CAMERA_ZOOM as i32, 30.0) - zoom / 2.0).abs() < 1e-3);
        // Too far: it would pass the layer.
        assert!(!dolly_zoom(&mut s, 0, 1, 1.5, 30, true));
    }

    #[test]
    fn an_orbit_empty_is_where_the_camera_is_focused_and_parents_it() {
        let mut s = scene();
        let before = Frames::new(&s).world_matrix(1, 0.0).at(0, 3);
        let eye = Frames::new(&s).world_matrix(0, 0.0).map([0.0; 3]);
        let made = create_orbit_empty(&mut s, 0, &Wtf8::new()).expect("made");
        assert_eq!(made, 0);
        let empty = &s.layers[0];
        assert_eq!(empty.kind.to_str(), "empty");
        assert_eq!(empty.name.to_str(), "Camera 2 Orbit");
        assert!(empty.three_d);
        // On the plane the camera is focused on, straight ahead of it.
        assert!((empty.p[slot::POSITION_Z].base - 0.0).abs() < 1e-3);
        assert!((empty.p[slot::POSITION_X].base - 640.0).abs() < 1e-3);
        let camera = &s.layers[1];
        assert_eq!(camera.parent_id, empty.id);
        // The camera stayed where it was.
        let now = Frames::new(&s).world_matrix(1, 0.0).map([0.0; 3]);
        assert!((now[0] - eye[0]).abs() < 1e-2 && (now[1] - eye[1]).abs() < 1e-2 && (now[2] - eye[2]).abs() < 1e-2);
        assert_eq!(before, Frames::new(&s).world_matrix(2, 0.0).at(0, 3));
        // Turning the Empty swings the camera round that point.
        edit::set_property(&mut s, 0, slot::ROTATION_Y, 0.0, 90.0);
        let swung = Frames::new(&s).world_matrix(1, 0.0).map([0.0; 3]);
        assert!(swung[2].abs() < 1e-2 && (swung[0] - 640.0).abs() > 100.0, "{swung:?}");
    }

    #[test]
    fn handheld_camera_wanders_by_a_slider_and_goes_again() {
        let mut s = scene();
        assert_eq!(handheld_camera(&mut s, 1, 0, 100.0, 100.0), -1, "not a camera");
        assert_eq!(handheld_camera(&mut s, 0, 3, 100.0, 100.0), 6);
        let c = &s.layers[0];
        let text = expression_text(&c.p[slot::POSITION_X]);
        assert!(text.starts_with("wiggle(6, 25 * effect(\"Shake Amount\")(\"Slider\") / 100, 2, .5)"), "{text}");
        let (uid, _) = slider_of(c, "Shake Amount").expect("a slider");
        let at = c.find_extra(&slider_curve(&uid)).unwrap();
        assert_eq!(c.at(at).unwrap().base, 100.0);
        // It moves, and a still camera does not.
        let frames = Frames::new(&s);
        let moved = (0..30).map(|t| frames.value(0, slot::POSITION_X as i32, f64::from(t))).fold((f64::MAX, f64::MIN), |(lo, hi), v| (lo.min(v), hi.max(v)));
        assert!(moved.1 - moved.0 > 1.0, "{moved:?}");
        // A property with an expression of its own is left alone.
        edit::set_expression(&mut s, 0, slot::POSITION_Y, "value + 1");
        assert_eq!(handheld_camera(&mut s, 0, 1, 50.0, 200.0), 5);
        assert_eq!(expression_text(&s.layers[0].p[slot::POSITION_Y]), "value + 1");
        assert!(expression_text(&s.layers[0].p[slot::POSITION_X]).starts_with("wiggle(2.4, 6 *"));
        // No shake: the shake's expressions and slider go.
        assert_eq!(handheld_camera(&mut s, 0, -1, 0.0, 0.0), 5);
        assert!(expression_text(&s.layers[0].p[slot::POSITION_X]).is_empty());
        assert!(slider_of(&s.layers[0], "Shake Amount").is_none());
        assert_eq!(expression_text(&s.layers[0].p[slot::POSITION_Y]), "value + 1");
    }

    #[test]
    fn a_camera_on_the_beats_keys_its_sliders_on_the_hits() {
        let mut s = scene();
        for frame in [10.0, 40.0, 70.0] {
            s.markers.push(Marker { frame, beat: true, ..Marker::default() });
        }
        s.markers.push(Marker { frame: 55.0, beat: false, ..Marker::default() });
        let options = BeatOptions { settle_frames: 8, ..BeatOptions::default() };
        assert_eq!(camera_on_beats(&mut s, 1, &options), -1);
        assert_eq!(camera_on_beats(&mut s, 0, &options), 3);
        let c = &s.layers[0];
        let (uid, _) = slider_of(c, "Shake Amount").expect("shake slider");
        let keys: Vec<(f64, f64)> = c.at(c.find_extra(&slider_curve(&uid)).unwrap()).unwrap().keys.keys().iter().map(|k| (k.frame, k.value)).collect();
        assert_eq!(keys, [(9.0, 0.0), (10.0, 250.0), (18.0, 0.0), (40.0, 250.0), (48.0, 0.0), (70.0, 250.0), (78.0, 0.0)]);
        let (punch, name) = slider_of(c, "Zoom Punch").expect("punch slider");
        let hits: Vec<f64> = c.at(c.find_extra(&slider_curve(&punch)).unwrap()).unwrap().keys.keys().iter().map(|k| k.value).collect();
        assert_eq!(hits.iter().filter(|&&v| v == 6.0).count(), 3);
        assert_eq!(expression_text(&c.p[slot::CAMERA_ZOOM]), format!("value * (1 + effect(\"{name}\")(\"Slider\") / 100)"));
        // The punch reaches the picture: Zoom swells on a hit.
        let frames = Frames::new(&s);
        let rest = frames.value(0, slot::CAMERA_ZOOM as i32, 30.0);
        let hit = frames.value(0, slot::CAMERA_ZOOM as i32, 40.0);
        assert!((hit / rest - 1.06).abs() < 1e-6, "{rest} -> {hit}");
        // Every second beat, and the hand-placed marker too: nothing new to
        // do for a Zoom that already carries the punch.
        let every = BeatOptions { every_nth: 2, hand_markers_too: true, shake_style: -1, ..options };
        assert!(camera_on_beats(&mut s, 0, &every) > 0);
    }

    #[test]
    fn nothing_to_hit_or_nothing_free_to_move_is_nothing_done() {
        let mut s = scene();
        assert_eq!(camera_on_beats(&mut s, 0, &BeatOptions::default()), 0, "no markers");
        s.markers.push(Marker { frame: 10.0, beat: true, ..Marker::default() });
        edit::set_expression(&mut s, 0, slot::CAMERA_ZOOM, "value * 2");
        let only_punch = BeatOptions { shake_style: -1, ..BeatOptions::default() };
        assert_eq!(camera_on_beats(&mut s, 0, &only_punch), 0, "a Zoom with an expression of its own is not punched");
    }
}
