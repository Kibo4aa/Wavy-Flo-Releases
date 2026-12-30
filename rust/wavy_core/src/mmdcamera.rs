//! Layer > Camera > Import MMD Camera Motion (.vmd): a new camera keyed from
//! an MMD camera motion on the frames of the Main from `start_frame` (the
//! motion's frame 0) -- where it runs straight on, the keys between left out;
//! MMD's cuts held up to the cut (model3d.cpp's readMmdCamera / mmdCameraAt and
//! main.cpp's importCameraVmd, here the way that sets MMD's origin under the
//! middle of the Main: there are no 3D model layers in this version to fit it
//! to).

use std::sync::Arc;

use crate::edit;
use crate::keys::{self, Ease};
use crate::project::{slot, Scene, Wtf8};
use crate::view3d::{turns_of, CameraPlace};

/// A key of an MMD camera: the point it looks at, in MMD's own space
/// (left-handed, y up, a model facing -z, in its units: a model some 20
/// high); its turns about x, y and z (radians); how far it stands from that
/// point (below 0 in front of it, as it is at first); its vertical field of
/// view (degrees); and the curves into it from the key before -- x, y and z,
/// the turns, the distance and the field of view -- each x1 y1 x2 y2 of 127.
#[derive(Clone, Copy, Debug)]
pub struct Key {
    pub frame: i32,
    pub interest: [f32; 3],
    pub turns: [f32; 3],
    pub distance: f32,
    pub view: f32,
    pub curves: [[u8; 4]; 6],
}

impl Default for Key {
    fn default() -> Key {
        Key { frame: 0, interest: [0.0; 3], turns: [0.0; 3], distance: -45.0, view: 30.0, curves: [[20, 20, 107, 107]; 6] }
    }
}

/// The camera keys of a .vmd in time, two at one frame the later.
#[derive(Clone, Debug, Default)]
pub struct MmdCamera {
    pub keys: Vec<Key>,
}

/// The longest a motion runs: twenty minutes, in MMD's frames.
const LONGEST: u32 = 30 * 60 * 20;

/// readMmdCamera. An error saying why when the file moves no camera.
pub fn read_camera(data: &[u8]) -> Result<MmdCamera, String> {
    if data.len() < 30 || &data[..20] != b"Vocaloid Motion Data" {
        return Err("it is not an MMD motion (.vmd)".into());
    }
    // "Vocaloid Motion Data file" as MMD wrote one first, its model's name
    // shorter; "... 0002" as it writes one now.
    let mut offset: usize = 30 + if &data[20..25] == b" file" { 10 } else { 20 };
    let has = |offset: usize, count: usize| data.len().saturating_sub(offset) >= count;
    let word = |offset: &mut usize| {
        let v = u32::from_le_bytes(data[*offset..*offset + 4].try_into().unwrap());
        *offset += 4;
        v
    };
    let number = |offset: &mut usize| {
        let v = f32::from_le_bytes(data[*offset..*offset + 4].try_into().unwrap());
        *offset += 4;
        v
    };
    // A model's bones' keys (111 bytes each) and its faces' (23) passed over.
    let mut model_keys: u64 = 0;
    for each in [111u64, 23] {
        if !has(offset, 4) {
            return Err("it moves no camera".into());
        }
        let section = word(&mut offset);
        model_keys += u64::from(section);
        let size = u64::from(section) * each;
        if ((data.len() - offset) as u64) < size {
            return Err("it is cut short".into());
        }
        offset += size as usize;
    }
    let camera_keys = if has(offset, 4) { word(&mut offset) } else { 0 };
    let mut made = MmdCamera::default();
    let mut k = 0;
    while k < camera_keys && has(offset, 61) {
        k += 1;
        let frame = word(&mut offset);
        let distance = number(&mut offset);
        let mut v = [0.0f32; 6];
        for value in &mut v {
            *value = number(&mut offset);
        }
        let curves = &data[offset..offset + 24];
        offset += 24;
        let view = word(&mut offset);
        offset += 1; // whether it looks in perspective
        if frame > LONGEST || !distance.is_finite() || !v.iter().all(|x| x.is_finite()) {
            continue;
        }
        let mut key = Key { frame: frame as i32, interest: [v[0], v[1], v[2]], turns: [v[3], v[4], v[5]], distance, view: view.clamp(1, 179) as f32, ..Key::default() };
        // Each curve as the file has it -- x1 x2 y1 y2 -- kept as x1 y1 x2 y2.
        for c in 0..6 {
            key.curves[c] = [curves[4 * c], curves[4 * c + 2], curves[4 * c + 1], curves[4 * c + 3]];
        }
        made.keys.push(key);
    }
    if made.keys.is_empty() {
        return Err(if model_keys > 0 { "it moves a model, not a camera" } else { "it moves no camera" }.into());
    }
    // In time; two at one frame, the later in the file.
    made.keys.sort_by_key(|k| k.frame);
    let mut kept: Vec<Key> = Vec::with_capacity(made.keys.len());
    for (r, key) in made.keys.iter().enumerate() {
        if r + 1 == made.keys.len() || made.keys[r + 1].frame != key.frame {
            kept.push(*key);
        }
    }
    made.keys = kept;
    Ok(made)
}

/// vmdEase: the share of the change a curve gives at the share `x` of the
/// time.
fn ease(curve: [u8; 4], x: f32) -> f32 {
    let (x1, y1, x2, y2) = (f32::from(curve[0]) / 127.0, f32::from(curve[1]) / 127.0, f32::from(curve[2]) / 127.0, f32::from(curve[3]) / 127.0);
    if x1 == y1 && x2 == y2 {
        return x; // straight
    }
    let (mut low, mut high, mut s) = (0.0f32, 1.0f32, x);
    for _ in 0..32 {
        s = (low + high) * 0.5;
        let u = 1.0 - s;
        if 3.0 * u * u * s * x1 + 3.0 * u * s * s * x2 + s * s * s < x {
            low = s;
        } else {
            high = s;
        }
    }
    let u = 1.0 - s;
    3.0 * u * u * s * y1 + 3.0 * u * s * s * y2 + s * s * s
}

/// Where an MMD camera stands, in MMD's space: its eye, its own right, up and
/// ahead, and its vertical field of view in degrees.
#[derive(Clone, Copy, Debug)]
pub struct Pose {
    pub eye: [f64; 3],
    pub right: [f64; 3],
    pub up: [f64; 3],
    pub ahead: [f64; 3],
    pub view: f64,
}

/// The turn about an axis (0 x, 1 y, 2 z) by `angle` radians, as a matrix.
fn turn_about(axis: usize, angle: f64) -> [[f64; 3]; 3] {
    let (c, s) = (angle.cos(), angle.sin());
    match axis {
        0 => [[1.0, 0.0, 0.0], [0.0, c, -s], [0.0, s, c]],
        1 => [[c, 0.0, s], [0.0, 1.0, 0.0], [-s, 0.0, c]],
        _ => [[c, -s, 0.0], [s, c, 0.0], [0.0, 0.0, 1.0]],
    }
}

fn product(a: &[[f64; 3]; 3], b: &[[f64; 3]; 3]) -> [[f64; 3]; 3] {
    let mut out = [[0.0; 3]; 3];
    for (i, row) in out.iter_mut().enumerate() {
        for (j, v) in row.iter_mut().enumerate() {
            *v = a[i][0] * b[0][j] + a[i][1] * b[1][j] + a[i][2] * b[2][j];
        }
    }
    out
}

/// mmdCameraAt: where an MMD camera stands at `frame` (MMD's, thirty a
/// second): between its keys along their curves -- keys a frame apart a cut,
/// the first held until the second -- turned about y, then x, then z, each the
/// other way round, as MMD turns it.
pub fn camera_at(camera: &MmdCamera, frame: f64) -> Pose {
    let mut key = Key { interest: [0.0, 10.0, 0.0], ..Key::default() };
    let keys = &camera.keys;
    if !keys.is_empty() {
        let later = keys.partition_point(|k| f64::from(k.frame) <= frame);
        if later == 0 {
            key = keys[0];
        } else if later == keys.len() {
            key = keys[keys.len() - 1];
        } else {
            let (from, to) = (keys[later - 1], keys[later]);
            key = from;
            // Keys a frame apart are a cut: the first held until the second.
            if to.frame - from.frame > 1 {
                let x = ((frame - f64::from(from.frame)) / f64::from(to.frame - from.frame)) as f32;
                for a in 0..3 {
                    key.interest[a] = from.interest[a] + (to.interest[a] - from.interest[a]) * ease(to.curves[a], x);
                }
                let turn_share = ease(to.curves[3], x);
                for a in 0..3 {
                    key.turns[a] = from.turns[a] + (to.turns[a] - from.turns[a]) * turn_share;
                }
                key.distance = from.distance + (to.distance - from.distance) * ease(to.curves[4], x);
                key.view = from.view + (to.view - from.view) * ease(to.curves[5], x);
            }
        }
    }
    // Turned about y, then x, then z, each the other way round (MMD's space is
    // left-handed); the eye `distance` along its ahead from the point it looks
    // at -- below 0, in front of it.
    let turn = product(&product(&turn_about(1, -f64::from(key.turns[1])), &turn_about(0, -f64::from(key.turns[0]))), &turn_about(2, -f64::from(key.turns[2])));
    let column = |c: usize| [turn[0][c], turn[1][c], turn[2][c]];
    let (right, up, ahead) = (column(0), column(1), column(2));
    let mut eye = [0.0; 3];
    for a in 0..3 {
        eye[a] = f64::from(key.interest[a]) + ahead[a] * f64::from(key.distance);
    }
    Pose { eye, right, up, ahead, view: f64::from(key.view) }
}

fn normalized(v: [f64; 3]) -> [f64; 3] {
    let l = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    if l > 0.0 {
        [v[0] / l, v[1] / l, v[2] / l]
    } else {
        v
    }
}

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

/// What `import_camera` made: what to tell the person.
pub fn import_camera(scene: &mut Scene, data: &[u8], name: &str, start_frame: i32, group: &Wtf8) -> Result<String, String> {
    import_camera_fitted(scene, data, name, start_frame, group, None)
}

/// MMD's space as it lies in the Main: a point of it (x, y, z, 1) through
/// these rows.
pub type Place = [[f64; 4]; 3];

/// A 3D model the camera is fitted to (modelMotionToMain): its layer's name,
/// and for each of a count of Main frames where MMD's space lies then; none
/// where the layer shows no model.
pub struct Fit<'a> {
    pub name: String,
    pub places: &'a dyn Fn(&Scene, usize) -> Option<Vec<Place>>,
}

/// importCameraVmd: as `import_camera`, framing a 3D model as MMD's camera
/// would, the model playing MMD dances, when `fit` says which.
pub fn import_camera_fitted(scene: &mut Scene, data: &[u8], name: &str, start_frame: i32, group: &Wtf8, fit: Option<Fit>) -> Result<String, String> {
    let mmd = read_camera(data).map_err(|why| format!("the file cannot be used: {why}."))?;
    let rate = if scene.fps > 0 { f64::from(scene.fps) } else { 30.0 };
    let last = mmd.keys[mmd.keys.len() - 1].frame;
    let sampled = (f64::from(last) * rate / 30.0 + 1e-6).floor() as usize + 1;
    if sampled > 100_000 {
        return Err("the camera moves for more than 100000 frames of the Main.".into());
    }
    let (width, height) = (f64::from(scene.width), f64::from(scene.height));
    // With no model: MMD's origin under the middle of the Main, as far below
    // and as large as its first look (10 up, 45 back, 30 degrees high) sees
    // the Main as it is -- the plane it looks at its own size.
    let unit = height / 2.0 / 15f64.to_radians().tan() / 45.0;
    let alone: Place = [[unit, 0.0, 0.0, width / 2.0], [0.0, -unit, 0.0, height / 2.0 + 10.0 * unit], [0.0, 0.0, unit, 0.0]];
    let places = match &fit {
        Some(fit) => Some((fit.places)(scene, sampled).filter(|p| p.len() == sampled).ok_or_else(|| format!("{} shows no model to fit the camera to.", fit.name))?),
        None => None,
    };
    // Each frame of the Main: Position X, Y and Z, the turns about X, Y and Z,
    // and the Zoom.
    let mut values: Vec<[f64; 7]> = Vec::with_capacity(sampled);
    let mut last_place = CameraPlace::default();
    for n in 0..sampled {
        let pose = camera_at(&mmd, n as f64 * 30.0 / rate);
        let place = places.as_ref().map_or(alone, |p| p[n]);
        let to_main_vector = |v: [f64; 3]| place.map(|r| r[0] * v[0] + r[1] * v[1] + r[2] * v[2]);
        let to_main = |p: [f64; 3]| {
            let v = to_main_vector(p);
            [v[0] + place[0][3], v[1] + place[1][3], v[2] + place[2][3]]
        };
        let eye = to_main(pose.eye);
        let ahead = normalized(to_main_vector(pose.ahead));
        let mut right = to_main_vector(pose.right);
        let along = dot(right, ahead);
        right = normalized([right[0] - ahead[0] * along, right[1] - ahead[1] * along, right[2] - ahead[2] * along]);
        let down = cross(ahead, right);
        let stand = [[right[0], down[0], ahead[0]], [right[1], down[1], ahead[1]], [right[2], down[2], ahead[2]]];
        let (rx, ry, rz) = turns_of(&stand, &last_place);
        last_place.rotation_x = rx;
        last_place.rotation_y = ry;
        last_place.rotation_z = rz;
        values.push([eye[0], eye[1], eye[2], rx, ry, rz, height / 2.0 / (pose.view.to_radians() / 2.0).tan()]);
    }
    // MMD's cuts -- a key a frame after the one before: the last frame of the
    // Main before each holds.
    let mut holds = vec![false; sampled];
    let mut cuts = 0;
    for k in 1..mmd.keys.len() {
        if mmd.keys[k].frame - mmd.keys[k - 1].frame > 1 {
            continue;
        }
        let after = (f64::from(mmd.keys[k].frame) * rate / 30.0 - 1e-6).ceil() as i64;
        if after < 1 || after > sampled as i64 - 1 || holds[(after - 1) as usize] {
            continue;
        }
        holds[(after - 1) as usize] = true;
        cuts += 1;
    }
    let at = edit::add_layer(scene, "camera", group).ok_or("the camera could not be added.")?;
    let made = Arc::make_mut(&mut scene.layers[at]);
    let given = name.trim();
    if !given.is_empty() {
        made.name = Wtf8::from(if given.to_lowercase().contains("cam") { given.to_string() } else { format!("{given} Camera") });
    }
    let channels = [slot::POSITION_X, slot::POSITION_Y, slot::POSITION_Z, slot::ROTATION_X, slot::ROTATION_Y, slot::ROTATION, slot::CAMERA_ZOOM];
    // How far a value may stray from the line through the keys either side and
    // be left out: a hundredth of a pixel, a thousandth of a degree.
    let straying = [0.01, 0.01, 0.01, 0.001, 0.001, 0.001, 0.01];
    let camera_start = made.start;
    for (c, &index) in channels.iter().enumerate() {
        let lowest = values.iter().map(|v| v[c]).fold(f64::INFINITY, f64::min);
        let highest = values.iter().map(|v| v[c]).fold(f64::NEG_INFINITY, f64::max);
        let channel = &mut made.p[index];
        channel.keys.edit(|list| list.clear());
        if highest - lowest <= 1e-6 * highest.abs().max(1.0) {
            channel.base = values[0][c];
            continue;
        }
        // Keyed where the values do not run straight on, and either side of a cut.
        let mut kept = vec![0usize];
        for n in 1..values.len().saturating_sub(1) {
            let from = *kept.last().unwrap();
            let mut needed = holds[n] || holds[n - 1] || n - from >= 2000;
            let mut m = from + 1;
            while m <= n && !needed {
                let part = (m - from) as f64 / (n + 1 - from) as f64;
                let line = values[from][c] + (values[n + 1][c] - values[from][c]) * part;
                needed = (values[m][c] - line).abs() > straying[c];
                m += 1;
            }
            if needed {
                kept.push(n);
            }
        }
        if values.len() > 1 {
            kept.push(values.len() - 1);
        }
        channel.keys.edit(|list| {
            for &n in &kept {
                let key_frame = f64::from(start_frame) + n as f64 - camera_start;
                keys::set(list, key_frame, values[n][c]);
                if holds[n] {
                    for key in list.keys_mut() {
                        if (key.frame - key_frame).abs() < 1e-6 {
                            key.ease = Ease { kind: keys::KIND_HOLD, name: 0 };
                            key.custom = false;
                        }
                    }
                }
            }
        });
    }
    made.lens_focal_length = values[0][6] * 36.0 / width.max(1.0);
    made.dof_focus_distance = values[0][6];
    let past_end = (0..sampled).filter(|&n| start_frame as i64 + n as i64 > i64::from(scene.frames) - 1).count();
    let camera_name = scene.layers[at].name.to_string();
    let mut said = format!("{camera_name} keyed from {} MMD camera keys, Main frames {start_frame} to {}", mmd.keys.len(), start_frame as i64 + sampled as i64 - 1);
    if let Some(fit) = &fit {
        said += &format!(", fitted to {} as it stands now", fit.name);
    }
    if cuts > 0 {
        said.push_str(&if cuts == 1 { ", its cut kept".to_string() } else { format!(", its {cuts} cuts kept") });
    }
    if past_end > 0 {
        said.push_str(&format!("; {past_end} of them past the Main's end"));
    }
    said.push('.');
    Ok(said)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::project::frame::Frames;

    /// A .vmd of camera keys: (frame, distance, interest, turns, view).
    fn vmd(keys: &[(u32, f32, [f32; 3], [f32; 3], u32)]) -> Vec<u8> {
        let mut out = b"Vocaloid Motion Data 0002".to_vec();
        out.resize(30 + 20, 0);
        out.extend(0u32.to_le_bytes()); // bones
        out.extend(0u32.to_le_bytes()); // faces
        out.extend((keys.len() as u32).to_le_bytes());
        for (frame, distance, interest, turns, view) in keys {
            out.extend(frame.to_le_bytes());
            out.extend(distance.to_le_bytes());
            for v in interest.iter().chain(turns) {
                out.extend(v.to_le_bytes());
            }
            // x1 x2 y1 y2 of each of the six curves: straight.
            for _ in 0..6 {
                out.extend([20u8, 107, 20, 107]);
            }
            out.extend(view.to_le_bytes());
            out.push(0);
        }
        out.extend(0u32.to_le_bytes()); // lights
        out
    }

    fn scene() -> Scene {
        Scene { width: 1280, height: 720, fps: 30, frames: 120, ..Scene::default() }
    }

    #[test]
    fn what_is_not_a_camera_motion_is_said() {
        assert_eq!(read_camera(b"nonsense").unwrap_err(), "it is not an MMD motion (.vmd)");
        assert_eq!(read_camera(&vmd(&[])).unwrap_err(), "it moves no camera");
        let mut cut = vmd(&[(0, -45.0, [0.0, 10.0, 0.0], [0.0; 3], 30)]);
        let fine = cut.clone();
        assert!(read_camera(&fine).is_ok());
        // Bone keys declared but not there.
        cut[50..54].copy_from_slice(&5u32.to_le_bytes());
        assert_eq!(read_camera(&cut).unwrap_err(), "it is cut short");
    }

    #[test]
    fn keys_come_in_time_and_the_later_of_two_at_one_frame_stays() {
        let read = read_camera(&vmd(&[(30, -50.0, [0.0; 3], [0.0; 3], 30), (0, -45.0, [0.0; 3], [0.0; 3], 30), (30, -60.0, [0.0; 3], [0.0; 3], 40)])).unwrap();
        assert_eq!(read.keys.iter().map(|k| k.frame).collect::<Vec<_>>(), [0, 30]);
        assert_eq!(read.keys[1].distance, -60.0);
        assert_eq!(read.keys[1].view, 40.0);
        // Between them, straight on.
        let mid = camera_at(&read, 15.0);
        assert!((mid.eye[2] - (-52.5)).abs() < 1e-4, "{:?}", mid.eye);
        assert!((mid.view - 35.0).abs() < 1e-4);
    }

    #[test]
    fn the_first_look_sees_the_main_as_it_is_and_a_dolly_is_keyed_straight() {
        let mut s = scene();
        // 10 up, 45 back, 30 degrees: MMD's first look; then 15 further back.
        let data = vmd(&[(0, -45.0, [0.0, 10.0, 0.0], [0.0; 3], 30), (30, -60.0, [0.0, 10.0, 0.0], [0.0; 3], 30)]);
        let said = import_camera(&mut s, &data, "dance", 10, &Wtf8::new()).expect("imports");
        assert!(said.starts_with("dance Camera keyed from 2 MMD camera keys, Main frames 10 to 40"), "{said}");
        let camera = &s.layers[0];
        assert_eq!(camera.kind.to_str(), "camera");
        // Only Z moves, along a straight line: two keys; the rest set once.
        assert_eq!(camera.p[slot::POSITION_Z].keys.len(), 2);
        assert_eq!(camera.p[slot::POSITION_X].keys.len(), 0);
        assert!((camera.p[slot::POSITION_X].base - 640.0).abs() < 1e-3);
        // The first look: the camera at the Main's middle, back as far as the
        // 30 degree view needs.
        let frames = Frames::new(&s);
        let first = frames.world_matrix(0, 10.0);
        assert!((f64::from(first.at(0, 3)) - 640.0).abs() < 0.01);
        assert!((f64::from(first.at(1, 3)) - 360.0).abs() < 0.01);
        let zoom = frames.value(0, slot::CAMERA_ZOOM as i32, 10.0);
        assert!((zoom - 360.0 / 15f64.to_radians().tan()).abs() < 0.05, "{zoom}");
        // Its Z is -zoom: it sees the Main at its own size.
        assert!((f64::from(first.at(2, 3)) + zoom).abs() < 0.5, "{}", first.at(2, 3));
        // Half way through the dolly it stands 7.5 MMD units further back.
        let unit = 360.0 / 15f64.to_radians().tan() / 45.0;
        let middle = Frames::new(&s).world_matrix(0, 25.0);
        assert!((f64::from(middle.at(2, 3)) - (-(zoom) - 7.5 * unit)).abs() < 0.5, "{}", middle.at(2, 3));
    }

    #[test]
    fn a_cut_holds_the_last_frame_before_it() {
        let mut s = scene();
        // Keys a frame apart are a cut.
        let data = vmd(&[(0, -45.0, [0.0, 10.0, 0.0], [0.0; 3], 30), (10, -45.0, [0.0, 10.0, 0.0], [0.0; 3], 30), (11, -30.0, [5.0, 10.0, 0.0], [0.0; 3], 30)]);
        let said = import_camera(&mut s, &data, "", 0, &Wtf8::new()).expect("imports");
        assert!(said.contains(", its cut kept"), "{said}");
        let z = &s.layers[0].p[slot::POSITION_Z];
        let held = z.keys.keys().iter().find(|k| (k.frame - 10.0).abs() < 1e-6).expect("a key before the cut");
        assert_eq!(held.ease.kind, keys::KIND_HOLD);
        let frames = Frames::new(&s);
        let before = f64::from(frames.world_matrix(0, 10.0).at(2, 3));
        let after = f64::from(frames.world_matrix(0, 11.0).at(2, 3));
        assert!(after > before + 100.0, "the camera jumps at the cut: {before} -> {after}");
    }
}
