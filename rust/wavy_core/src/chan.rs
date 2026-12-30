//! Layer > Camera > Import / Export Camera Motion (.chan): a camera's path
//! from and to the plain text 3D programs trade it in, a line a frame -- the
//! frame, the place X Y Z, the turns about X, Y and Z in degrees and, for a
//! camera, its vertical field of view (main.cpp's importCameraChan and
//! exportCameraChan).
//!
//! `order` is the order the turns are made in, the first first ("XYZ" as
//! Blender writes them, "ZXY" as Nuke's cameras turn); `z_up` reads Z as up
//! (Blender's own axes), Y otherwise. A unit is `pixels_per_unit` pixels of
//! the Main, the origin the middle of the Main at Z 0, and the camera looks
//! along its own -Z with its +Y up, as theirs do.

use std::sync::Arc;

use crate::edit;
use crate::keys;
use crate::project::frame::Frames;
use crate::project::{slot, Scene, Wtf8};
use crate::view3d::{turns_of, CameraPlace};

/// A turn, row by row.
#[derive(Clone, Copy, Debug)]
pub struct Turn(pub [[f64; 3]; 3]);

/// The turn about X (0), Y (1) or Z (2) by `degrees`.
fn turn_about(axis: usize, degrees: f64) -> Turn {
    let (c, s) = (degrees.to_radians().cos(), degrees.to_radians().sin());
    Turn(match axis {
        0 => [[1.0, 0.0, 0.0], [0.0, c, -s], [0.0, s, c]],
        1 => [[c, 0.0, s], [0.0, 1.0, 0.0], [-s, 0.0, c]],
        _ => [[c, -s, 0.0], [s, c, 0.0], [0.0, 0.0, 1.0]],
    })
}

/// `b` made first, then `a`.
fn times(a: &Turn, b: &Turn) -> Turn {
    let mut out = [[0.0; 3]; 3];
    for (i, row) in out.iter_mut().enumerate() {
        for (j, v) in row.iter_mut().enumerate() {
            *v = a.0[i][0] * b.0[0][j] + a.0[i][1] * b.0[1][j] + a.0[i][2] * b.0[2][j];
        }
    }
    Turn(out)
}

fn transposed(a: &Turn) -> Turn {
    let mut out = [[0.0; 3]; 3];
    for (i, row) in out.iter_mut().enumerate() {
        for (j, v) in row.iter_mut().enumerate() {
            *v = a.0[j][i];
        }
    }
    Turn(out)
}

/// The file's axes in the Main's (x right, y down, z ahead into the picture):
/// its X is the Main's, its up the Main's -y, and the axis that comes out
/// towards the viewer -- +Z with Y up, -Y with Z up -- the Main's -z. With Y
/// up this is also a camera's own axes, theirs (right, up, back) in ours
/// (right, down, ahead).
fn axes(z_up: bool) -> Turn {
    Turn(if z_up { [[1.0, 0.0, 0.0], [0.0, 0.0, -1.0], [0.0, 1.0, 0.0]] } else { [[1.0, 0.0, 0.0], [0.0, -1.0, 0.0], [0.0, 0.0, -1.0]] })
}

/// A turn order such as "ZXY" (the first made first) as axes; none when it is
/// not one of the six.
pub fn order_of(text: &str) -> Option<[usize; 3]> {
    let upper = text.trim().to_uppercase();
    let letters: Vec<char> = upper.chars().collect();
    if letters.len() != 3 {
        return None;
    }
    let mut seen = [false; 3];
    let mut order = [0; 3];
    for (n, c) in letters.iter().enumerate() {
        let axis = (*c as i32) - ('X' as i32);
        if !(0..=2).contains(&axis) || seen[axis as usize] {
            return None;
        }
        seen[axis as usize] = true;
        order[n] = axis as usize;
    }
    Some(order)
}

/// The six orders a file may turn in.
pub const ORDERS: [&str; 6] = ["XYZ", "XZY", "YXZ", "YZX", "ZXY", "ZYX"];

/// The turns about X, Y and Z (degrees) made in `order`.
fn turn_of(turns: [f64; 3], order: [usize; 3]) -> Turn {
    let made = turn_about(order[0], turns[order[0]]);
    let made = times(&turn_about(order[1], turns[order[1]]), &made);
    times(&turn_about(order[2], turns[order[2]]), &made)
}

/// The turns about X, Y and Z (degrees) that, made in `order` ("XYZ"...),
/// give the turn `rows` (row by row): of the two sets that do, the one nearest
/// `nearest` -- for a path written frame by frame. None for an order that is
/// not one of the six.
pub fn turns_in_order(rows: [[f64; 3]; 3], order: &str, nearest: [f64; 3]) -> Option<[f64; 3]> {
    Some(chan_turns_of(&Turn(rows), order_of(order)?, nearest))
}

/// Back again: the turns about X, Y and Z that, made in `order`, give `r`. Of
/// the two sets that do, the one nearest `nearest`, each angle taken round
/// whole turns to it, so a path written frame by frame turns on smoothly where
/// the angles wrap; looking straight along the middle axis, where the first
/// and the last turn become one, the last stays as it was.
fn chan_turns_of(r: &Turn, order: [usize; 3], nearest: [f64; 3]) -> [f64; 3] {
    let (i, j, k) = (order[0], order[1], order[2]);
    let sign = if (j + 3 - i) % 3 == 1 { 1.0 } else { -1.0 };
    let m = &r.0;
    let across = m[k][j].hypot(m[k][k]);
    let middle = (-sign * m[k][i]).atan2(across).to_degrees();
    let mut sets = [[0.0f64; 3]; 2];
    let mut count = 1;
    if across > 1e-6 {
        let first = (sign * m[k][j]).atan2(m[k][k]).to_degrees();
        let last = (sign * m[j][i]).atan2(m[i][i]).to_degrees();
        sets[0][i] = first;
        sets[0][j] = middle;
        sets[0][k] = last;
        sets[1][i] = first + 180.0;
        sets[1][j] = 180.0 - middle;
        sets[1][k] = last + 180.0;
        count = 2;
    } else {
        let rest = times(&turn_about(k, -nearest[k]), r);
        sets[0][i] = (-sign * rest.0[j][k]).atan2(rest.0[j][j]).to_degrees();
        sets[0][j] = middle;
        sets[0][k] = nearest[k];
    }
    let mut best = f64::MAX;
    let mut out = nearest;
    for set in sets.iter().take(count) {
        let mut candidate = [0.0; 3];
        let mut off = 0.0;
        for axis in 0..3 {
            candidate[axis] = set[axis] + 360.0 * ((nearest[axis] - set[axis]) / 360.0).round();
            off += (candidate[axis] - nearest[axis]).abs();
        }
        if off < best {
            best = off;
            out = candidate;
        }
    }
    out
}

/// A line of a .chan file.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ChanLine {
    pub frame: f64,
    pub place: [f64; 3],
    pub turns: [f64; 3],
    /// The vertical field of view in degrees; 0 when the line gives none.
    pub view: f64,
}

/// The lines of a .chan file in frame order, blank lines and lines starting
/// with # passed over. An error saying so when a line is not a frame, a place
/// and three turns, or the text holds none.
pub fn lines_of(text: &str) -> Result<Vec<ChanLine>, String> {
    let mut lines: Vec<ChanLine> = Vec::new();
    for (row, raw) in text.split('\n').enumerate() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let words: Vec<&str> = line.split_whitespace().collect();
        let mut values = [0.0f64; 8];
        let mut fine = words.len() >= 7;
        for (w, word) in words.iter().take(8).enumerate() {
            if !fine {
                break;
            }
            match word.parse::<f64>() {
                Ok(v) if v.is_finite() => values[w] = v,
                _ => fine = false,
            }
        }
        let view_given = words.len() >= 8;
        if fine && view_given {
            fine = values[7] > 0.0 && values[7] < 180.0;
        }
        if !fine {
            let shown: String = line.chars().take(60).collect();
            return Err(format!("Line {} is not a frame, a place X Y Z and turns X Y Z (and a field of view under 180 degrees): {shown}", row + 1));
        }
        if lines.len() >= 100_000 {
            return Err("The file holds more than 100000 frames.".into());
        }
        lines.push(ChanLine {
            frame: values[0],
            place: [values[1], values[2], values[3]],
            turns: [values[4], values[5], values[6]],
            view: if view_given { values[7] } else { 0.0 },
        });
    }
    if lines.is_empty() {
        return Err("The file holds no camera lines: a frame, a place X Y Z and turns X Y Z on each.".into());
    }
    lines.sort_by(|a, b| a.frame.total_cmp(&b.frame));
    Ok(lines)
}

/// Whether every line gives a field of view.
pub fn view_given(lines: &[ChanLine]) -> bool {
    lines.iter().all(|l| l.view > 0.0)
}

/// importCameraChan: a new camera keyed on each line, the first landing on
/// Main frame `start_frame`; what never changes is set once, not keyed. What
/// to tell the person; an error when the text holds no camera path.
pub fn import_camera(scene: &mut Scene, text: &str, name: &str, order: &str, z_up: bool, pixels_per_unit: f64, start_frame: i32, group: &Wtf8) -> Result<String, String> {
    let Some(turn_order) = order_of(order) else { return Err("The turn order must be XYZ, XZY, YXZ, YZX, ZXY or ZYX.".into()) };
    if !(pixels_per_unit > 0.0) || !pixels_per_unit.is_finite() {
        return Err("A unit must be some pixels long.".into());
    }
    let lines = lines_of(text)?;
    let (stood_axes, own) = (axes(z_up), axes(false));
    let view_given = view_given(&lines);
    let (width, height) = (f64::from(scene.width), f64::from(scene.height));
    // Each line in the Main: Position X, Y and Z, the turns about X, Y and Z,
    // and the Zoom.
    let mut values: Vec<[f64; 7]> = Vec::with_capacity(lines.len());
    let mut last = CameraPlace::default();
    for line in &lines {
        let stand = times(&times(&stood_axes, &turn_of(line.turns, turn_order)), &own);
        let (rx, ry, rz) = turns_of(&stand.0, &last);
        last.rotation_x = rx;
        last.rotation_y = ry;
        last.rotation_z = rz;
        let mut v = [0.0f64; 7];
        for (a, slot) in v.iter_mut().take(3).enumerate() {
            *slot = pixels_per_unit * (stood_axes.0[a][0] * line.place[0] + stood_axes.0[a][1] * line.place[1] + stood_axes.0[a][2] * line.place[2]);
        }
        v[0] += width / 2.0;
        v[1] += height / 2.0;
        v[3] = rx;
        v[4] = ry;
        v[5] = rz;
        v[6] = if view_given { height / 2.0 / (line.view.to_radians() / 2.0).tan() } else { 0.0 };
        values.push(v);
    }
    let at = edit::add_layer(scene, "camera", group).ok_or("The camera could not be added.")?;
    let camera = Arc::make_mut(&mut scene.layers[at]);
    let given = name.trim();
    if !given.is_empty() {
        camera.name = Wtf8::from(if given.to_lowercase().contains("cam") { given.to_string() } else { format!("{given} Camera") });
    }
    let channels = [slot::POSITION_X, slot::POSITION_Y, slot::POSITION_Z, slot::ROTATION_X, slot::ROTATION_Y, slot::ROTATION, slot::CAMERA_ZOOM];
    let first_frame = lines[0].frame;
    let camera_start = camera.start;
    for (c, &index) in channels.iter().enumerate().take(if view_given { 7 } else { 6 }) {
        let lowest = values.iter().map(|v| v[c]).fold(f64::INFINITY, f64::min);
        let highest = values.iter().map(|v| v[c]).fold(f64::NEG_INFINITY, f64::max);
        let channel = &mut camera.p[index];
        channel.keys.edit(|list| list.clear());
        if highest - lowest <= 1e-6 * highest.abs().max(1.0) {
            channel.base = values[0][c];
            continue;
        }
        channel.keys.edit(|list| {
            for (n, line) in lines.iter().enumerate() {
                keys::set(list, f64::from(start_frame) + (line.frame - first_frame) - camera_start, values[n][c]);
            }
        });
    }
    if view_given {
        camera.lens_focal_length = values[0][6] * 36.0 / width.max(1.0);
        camera.dof_focus_distance = values[0][6];
    }
    let past_end = lines.iter().filter(|l| f64::from(start_frame) + (l.frame - first_frame) > f64::from(scene.frames) - 1.0 + 1e-9).count();
    let camera_name = scene.layers[at].name.to_string();
    let mut said = format!(
        "{camera_name} keyed from {} lines, Main frames {start_frame} to {}",
        lines.len(),
        f64::from(start_frame) + (lines[lines.len() - 1].frame - first_frame)
    );
    if !view_given {
        said.push_str("; the file gives no field of view, so it keeps a 50 mm lens");
    }
    if past_end > 0 {
        said.push_str(&format!("; {past_end} of them past the Main's end"));
    }
    said.push('.');
    Ok(said)
}

/// exportCameraChan: the camera as the Main is seen through it, on Main
/// frames `from` to `to`, the first numbered `first_number`.
pub fn export_camera(scene: &Scene, camera: usize, order: &str, z_up: bool, pixels_per_unit: f64, from: i32, to: i32, first_number: i32) -> Result<String, String> {
    let Some(layer) = scene.layers.get(camera).filter(|l| l.kind == "camera") else { return Err("Select the camera whose motion to export.".into()) };
    let Some(turn_order) = order_of(order) else { return Err("The turn order must be XYZ, XZY, YXZ, YZX, ZXY or ZYX.".into()) };
    if !(pixels_per_unit > 0.0) || !pixels_per_unit.is_finite() {
        return Err("A unit must be some pixels long.".into());
    }
    if to < from {
        return Err("There are no frames to export.".into());
    }
    if to - from >= 100_000 {
        return Err("That is more than 100000 frames.".into());
    }
    let (back_axes, own) = (transposed(&axes(z_up)), axes(false));
    let middle = [f64::from(scene.width) / 2.0, f64::from(scene.height) / 2.0, 0.0];
    let written = |v: f64| format!("{:.6}", if v.abs() < 5e-7 { 0.0 } else { v });
    let frames = Frames::new(scene);
    let mut out = String::new();
    let mut turned = [0.0f64; 3];
    for frame in from..=to {
        let stood = frames.world_matrix(camera, f64::from(frame));
        let at = |r: usize, c: usize| f64::from(stood.at(r, c));
        // Its right, down and ahead in the Main, made square and each one long.
        let mut right = [at(0, 0), at(1, 0), at(2, 0)];
        let mut down = [at(0, 1), at(1, 1), at(2, 1)];
        let right_length = (right[0] * right[0] + right[1] * right[1] + right[2] * right[2]).sqrt();
        if !(right_length > 1e-9) {
            return Err(format!("The camera is scaled to nothing on frame {frame}."));
        }
        right.iter_mut().for_each(|x| *x /= right_length);
        let along = down[0] * right[0] + down[1] * right[1] + down[2] * right[2];
        for a in 0..3 {
            down[a] -= along * right[a];
        }
        let down_length = (down[0] * down[0] + down[1] * down[1] + down[2] * down[2]).sqrt();
        if !(down_length > 1e-9) {
            return Err(format!("The camera is scaled to nothing on frame {frame}."));
        }
        down.iter_mut().for_each(|x| *x /= down_length);
        let ahead = [right[1] * down[2] - right[2] * down[1], right[2] * down[0] - right[0] * down[2], right[0] * down[1] - right[1] * down[0]];
        let mut stand = [[0.0; 3]; 3];
        for a in 0..3 {
            stand[a] = [right[a], down[a], ahead[a]];
        }
        let turns = chan_turns_of(&times(&times(&back_axes, &Turn(stand)), &own), turn_order, turned);
        turned = turns;
        let mut place = [0.0; 3];
        for a in 0..3 {
            for b in 0..3 {
                place[a] += back_axes.0[a][b] * (at(b, 3) - middle[b]);
            }
            place[a] /= pixels_per_unit;
        }
        let zoom = frames.value(camera, slot::CAMERA_ZOOM as i32, f64::from(frame) - layer.start).max(1.0);
        let mut line = vec![(first_number + frame - from).to_string()];
        line.extend(place.iter().map(|v| written(*v)));
        line.extend(turns.iter().map(|v| written(*v)));
        line.push(written((2.0 * (f64::from(scene.height) / 2.0 / zoom).atan()).to_degrees()));
        out.push_str(&line.join("\t"));
        out.push('\n');
    }
    Ok(out)
}

/// cameraToExport: the selected camera, the one the Main is seen through at
/// the playhead, or the first; none without one.
pub fn camera_to_export(scene: &Scene, selected: Option<usize>) -> Option<usize> {
    let is_camera = |i: usize| scene.layers.get(i).is_some_and(|l| l.kind == "camera");
    if let Some(i) = selected.filter(|&i| is_camera(i)) {
        return Some(i);
    }
    if let Some(i) = crate::depth::active_camera(scene, scene.frame) {
        return Some(i);
    }
    (0..scene.layers.len()).find(|&i| is_camera(i))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::project::Layer;

    fn scene() -> Scene {
        Scene { width: 1280, height: 720, fps: 30, frames: 100, ..Scene::default() }
    }

    #[test]
    fn a_text_of_lines_is_read_in_frame_order_and_a_bad_one_is_named() {
        let text = "# a camera\n\n3 1 2 3 10 20 30\n1\t0 0 0 0 0\n";
        let err = lines_of(text).unwrap_err();
        assert!(err.starts_with("Line 4 is not a frame"), "{err}");
        let lines = lines_of("2 1 2 3 10 20 30 50\n1 0 0 0 0 0 0 50\n").expect("reads");
        assert_eq!(lines.iter().map(|l| l.frame).collect::<Vec<_>>(), [1.0, 2.0]);
        assert_eq!(lines[1].place, [1.0, 2.0, 3.0]);
        assert_eq!(lines[1].turns, [10.0, 20.0, 30.0]);
        assert!(view_given(&lines));
        assert!(!view_given(&lines_of("1 0 0 0 0 0 0\n").unwrap()));
        assert!(lines_of("1 0 0 0 0 0 0 180\n").is_err(), "a field of view must be under 180");
        assert_eq!(lines_of("# nothing\n").unwrap_err(), "The file holds no camera lines: a frame, a place X Y Z and turns X Y Z on each.");
    }

    #[test]
    fn the_turn_orders_are_the_six() {
        for order in ORDERS {
            assert!(order_of(order).is_some(), "{order}");
        }
        assert_eq!(order_of(" zxy "), Some([2, 0, 1]));
        assert!(order_of("XXY").is_none() && order_of("XY").is_none() && order_of("ABC").is_none());
    }

    #[test]
    fn turns_made_in_an_order_come_back_out_of_it() {
        for order in ORDERS {
            let o = order_of(order).unwrap();
            for turns in [[10.0, 20.0, 30.0], [-70.0, 45.0, 100.0], [0.0, 0.0, 0.0], [170.0, -30.0, 5.0]] {
                let back = chan_turns_of(&turn_of(turns, o), o, turns);
                for a in 0..3 {
                    assert!((back[a] - turns[a]).abs() < 1e-6, "{order} {turns:?}: {back:?}");
                }
            }
        }
    }

    /// A camera keyed to move and turn, exported and imported again with the
    /// same settings, stands where it stood on every frame.
    #[test]
    fn a_camera_exported_and_imported_stands_where_it_stood() {
        for (order, z_up) in [("XYZ", false), ("ZXY", false), ("XYZ", true), ("YXZ", true)] {
            let mut s = scene();
            assert_eq!(edit::add_layer(&mut s, "camera", &Wtf8::new()), Some(0));
            {
                let c = Arc::make_mut(&mut s.layers[0]);
                c.duration = 100.0;
                for (index, a, b) in [
                    (slot::POSITION_X, 300.0, 900.0),
                    (slot::POSITION_Y, 200.0, 500.0),
                    (slot::POSITION_Z, -1500.0, -900.0),
                    (slot::ROTATION_X, -10.0, 25.0),
                    (slot::ROTATION_Y, 30.0, -40.0),
                    (slot::ROTATION, 0.0, 12.0),
                    (slot::CAMERA_ZOOM, 1200.0, 1800.0),
                ] {
                    c.p[index].keys.edit(|list| {
                        keys::set(list, 0.0, a);
                        keys::set(list, 20.0, b);
                    });
                }
            }
            let text = export_camera(&s, 0, order, z_up, 100.0, 0, 20, 1).expect("exports");
            assert_eq!(text.lines().count(), 21);
            assert!(text.starts_with("1\t"), "{text}");
            let mut again = scene();
            let said = import_camera(&mut again, &text, "Shot", order, z_up, 100.0, 5, &Wtf8::new()).expect("imports");
            assert!(said.starts_with("Shot Camera keyed from 21 lines, Main frames 5 to 25"), "{said}");
            assert_eq!(again.layers[0].name.to_str(), "Shot Camera");
            for n in 0..=20 {
                let before = Frames::new(&s).world_matrix(0, f64::from(n));
                let after = Frames::new(&again).world_matrix(0, f64::from(n + 5));
                for r in 0..3 {
                    for c in 0..4 {
                        let (a, b) = (f64::from(before.at(r, c)), f64::from(after.at(r, c)));
                        assert!((a - b).abs() < 0.05 + 1e-4 * a.abs(), "{order} z_up {z_up} frame {n} [{r}][{c}]: {a} vs {b}");
                    }
                }
                let zoom_before = Frames::new(&s).value(0, slot::CAMERA_ZOOM as i32, f64::from(n));
                let zoom_after = Frames::new(&again).value(0, slot::CAMERA_ZOOM as i32, f64::from(n + 5));
                assert!((zoom_before - zoom_after).abs() < 0.5, "{order}: zoom {zoom_before} vs {zoom_after}");
            }
        }
    }

    #[test]
    fn what_never_changes_is_set_once_and_a_file_without_a_view_keeps_the_lens() {
        let mut s = scene();
        let text = "1 0 0 5 0 0 0\n2 0 0 5 0 10 0\n3 0 0 5 0 20 0\n";
        let said = import_camera(&mut s, text, "", "XYZ", false, 100.0, 0, &Wtf8::new()).expect("imports");
        assert!(said.contains("keeps a 50 mm lens"), "{said}");
        let c = &s.layers[0];
        // Z and the place never change: not keyed. The turn about Y does.
        assert!(c.p[slot::POSITION_X].keys.is_empty() && c.p[slot::POSITION_Z].keys.is_empty());
        assert_eq!(c.p[slot::POSITION_X].keys.len(), 0);
        assert_eq!(c.p[slot::ROTATION_Y].keys.len() + c.p[slot::ROTATION_X].keys.len() + c.p[slot::ROTATION].keys.len() > 0, true);
        assert_eq!(c.p[slot::CAMERA_ZOOM].keys.len(), 0);
        assert!(import_camera(&mut s, text, "", "QQQ", false, 100.0, 0, &Wtf8::new()).is_err());
        assert!(import_camera(&mut s, text, "", "XYZ", false, 0.0, 0, &Wtf8::new()).is_err());
    }

    #[test]
    fn export_says_what_cannot_be_exported() {
        let mut s = scene();
        s.layers.push(Arc::new(Layer::new()));
        assert_eq!(export_camera(&s, 0, "XYZ", false, 100.0, 0, 5, 1).unwrap_err(), "Select the camera whose motion to export.");
        assert_eq!(edit::add_layer(&mut s, "camera", &Wtf8::new()), Some(0));
        assert_eq!(export_camera(&s, 0, "XYZ", false, 100.0, 5, 0, 1).unwrap_err(), "There are no frames to export.");
        assert_eq!(camera_to_export(&s, None), Some(0));
        assert_eq!(camera_to_export(&s, Some(1)), Some(0));
    }
}
