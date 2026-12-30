//! View > 3D View (scene3d.cpp's aimThreeDView, cameraPlaceFromView): the
//! viewer looks at the Main from one side -- Front, Top, Bottom, Left, Right,
//! Back, or the Custom View turned any way -- instead of through the Main's
//! camera. Worked out on a copy of the Main the viewer draws, never saved,
//! never rendered; and New Camera from This View turns it into a camera.

use crate::project::matrix::Matrix4;
use crate::project::Scene;

/// How many views there are: the camera's own, six sides and the Custom View.
pub const COUNT: usize = 8;
/// The Custom View: turned any way round.
pub const CUSTOM: usize = 7;

/// threeDViewName.
pub const NAMES: [&str; COUNT] = ["Active Camera", "Front", "Top", "Bottom", "Left", "Right", "Back", "Custom View"];

/// threeDViewTitle: what a view is called to the person.
pub fn title(view: usize) -> String {
    let name = NAMES[view.min(COUNT - 1)];
    if view == CUSTOM {
        name.to_string()
    } else {
        format!("{name} view")
    }
}

/// Where each view is looked at from, said in a status line.
pub fn from_where(view: usize) -> &'static str {
    ["", "the front", "above", "below", "the left", "the right", "behind", "a corner the Camera tool turns"][view.min(COUNT - 1)]
}

/// What a side view frames: the Main's own frame at depth 0 and the 3D
/// layers' corners, the cameras and the lights over the frames given (any far
/// beyond the Main left out, so the view never shrinks to a dot).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ViewBox {
    pub low: [f32; 3],
    pub high: [f32; 3],
}

impl ViewBox {
    pub fn of_main(s: &Scene) -> ViewBox {
        ViewBox { low: [0.0; 3], high: [s.width as f32, s.height as f32, 0.0] }
    }

    /// A point taken in, unless it is not a number or lies far beyond the Main.
    pub fn take(&mut self, s: &Scene, point: [f32; 3]) {
        if !point.iter().all(|v| v.is_finite()) {
            return;
        }
        let middle = [s.width as f32 / 2.0, s.height as f32 / 2.0, 0.0];
        let reach = 20.0 * s.width.max(s.height).max(1) as f32;
        let d = [point[0] - middle[0], point[1] - middle[1], point[2] - middle[2]];
        if (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt() > reach {
            return;
        }
        for i in 0..3 {
            self.low[i] = self.low[i].min(point[i]);
            self.high[i] = self.high[i].max(point[i]);
        }
    }
}

/// Right, down and ahead of each side's eye. Right is always down x ahead, so
/// no side is a mirror.
const SIDES: [[f32; 9]; COUNT] = [
    [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0],    // the camera's own: not used
    [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0],    // Front: along +Z
    [1.0, 0.0, 0.0, 0.0, 0.0, -1.0, 0.0, 1.0, 0.0],   // Top: down, the front at the bottom
    [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, -1.0, 0.0],   // Bottom: up, the front at the top
    [0.0, 0.0, -1.0, 0.0, 1.0, 0.0, 1.0, 0.0, 0.0],   // Left: along +X
    [0.0, 0.0, 1.0, 0.0, 1.0, 0.0, -1.0, 0.0, 0.0],   // Right: along -X
    [-1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, -1.0],  // Back: along -Z
    [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0],    // Custom View: turned
];

fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

/// aimThreeDView: the Main looked at from `view` -- `fill` of the way to the
/// frame's edges, the Custom View turned `yaw` degrees about the Main's
/// up-down axis from the front towards the left and `pitch` degrees down
/// from above. View 0 takes the viewer's camera off.
pub fn aim(s: &mut Scene, view: usize, framed: &ViewBox, fill: f64, yaw: f64, pitch: f64) {
    if view == 0 || view >= COUNT {
        s.view_camera_on = false;
        return;
    }
    let custom = view == CUSTOM;
    let (right, down, ahead);
    if custom {
        // Any way round: ahead turned by the yaw about the up-down axis and
        // tipped by the pitch to look down from above; right level and square
        // to it, so the Main never leans.
        let (turn, tip) = (yaw.to_radians(), pitch.clamp(-89.0, 89.0).to_radians());
        ahead = [(turn.sin() * tip.cos()) as f32, tip.sin() as f32, (turn.cos() * tip.cos()) as f32];
        right = [turn.cos() as f32, 0.0, (-turn.sin()) as f32];
        down = cross(ahead, right);
    } else {
        let side = &SIDES[view];
        right = [side[0], side[1], side[2]];
        down = [side[3], side[4], side[5]];
        ahead = [side[6], side[7], side[8]];
    }
    let middle = [0, 1, 2].map(|i| (framed.low[i] + framed.high[i]) / 2.0);
    let half = [0, 1, 2].map(|i| (framed.high[i] - framed.low[i]) / 2.0);
    let across = |axis: [f32; 3]| f64::from(axis[0].abs() * half[0] + axis[1].abs() * half[1] + axis[2].abs() * half[2]);
    let (wide, tall, deep) = (across(right).max(1.0), across(down).max(1.0), across(ahead).max(1.0));
    // Forty times the box's size away: near and far differ by a few percent.
    // The Custom View from three times: near looks nearer, as through a lens,
    // and filling no more than 0.7, so what is nearest still fits.
    let distance = deep + (if custom { 3.0 } else { 40.0 }) * wide.max(tall).max(deep).max(100.0);
    let fill = if custom { fill.min(0.7) } else { fill };
    let eye = [0, 1, 2].map(|i| middle[i] - ahead[i] * distance as f32);
    let mut rows = [0.0f32; 16];
    rows[15] = 1.0;
    for i in 0..3 {
        rows[i * 4] = right[i];
        rows[i * 4 + 1] = down[i];
        rows[i * 4 + 2] = ahead[i];
        rows[i * 4 + 3] = eye[i];
    }
    let inverted = Matrix4::from_rows(&rows).inverted();
    s.view_camera = inverted.unwrap_or_else(Matrix4::identity);
    s.view_camera_zoom = fill.clamp(0.05, 1.0) * (f64::from(s.width) / 2.0 / wide).min(f64::from(s.height) / 2.0 / tall) * distance;
    s.view_camera_on = inverted.is_some();
}

/// Where a camera stands: its place and its turns about X, Y and Z, in degrees.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct CameraPlace {
    pub x: f64,
    pub y: f64,
    pub z: f64,
    pub rotation_x: f64,
    pub rotation_y: f64,
    pub rotation_z: f64,
}

/// turnsOf: the turns about X, Y and Z (applied Z, then Y, then X) that make
/// the rotation `r`, of the two ways there are the one nearer `near`.
pub fn turns_of(r: &[[f64; 3]; 3], near: &CameraPlace) -> (f64, f64, f64) {
    let toward = |angle: f64, to: f64| angle + 360.0 * ((to - angle) / 360.0).round();
    let sin_y = (-r[2][0]).clamp(-1.0, 1.0);
    let cos_y = r[0][0].hypot(r[1][0]);
    let (x1, y1, z1, x2, y2, z2);
    if cos_y > 1e-9 {
        let (a, b, c) = (sin_y.asin().to_degrees(), r[2][1].atan2(r[2][2]).to_degrees(), r[1][0].atan2(r[0][0]).to_degrees());
        (y1, x1, z1) = (a, b, c);
        (y2, x2, z2) = (180.0 - y1, x1 + 180.0, z1 + 180.0);
    } else {
        // Straight up or down: X and Z turn about the same axis, so Z keeps
        // its value and X takes the rest.
        z1 = near.rotation_z;
        z2 = z1;
        y1 = if sin_y > 0.0 { 90.0 } else { -90.0 };
        y2 = y1;
        x1 = if sin_y > 0.0 { z1 + r[0][1].atan2(r[0][2]).to_degrees() } else { (-r[0][1]).atan2(-r[0][2]).to_degrees() - z1 };
        x2 = x1;
    }
    let (x1, y1, z1) = (toward(x1, near.rotation_x), toward(y1, near.rotation_y), toward(z1, near.rotation_z));
    let (x2, y2, z2) = (toward(x2, near.rotation_x), toward(y2, near.rotation_y), toward(z2, near.rotation_z));
    let away1 = (x1 - near.rotation_x).abs() + (y1 - near.rotation_y).abs() + (z1 - near.rotation_z).abs();
    let away2 = (x2 - near.rotation_x).abs() + (y2 - near.rotation_y).abs() + (z2 - near.rotation_z).abs();
    if away2 < away1 {
        (x2, y2, z2)
    } else {
        (x1, y1, z1)
    }
}

/// cameraPlaceFromView: where a camera would stand to see the Main as the
/// viewer does, and its zoom.
pub fn camera_place_from_view(s: &Scene) -> Option<(CameraPlace, f64)> {
    if !s.view_camera_on {
        return None;
    }
    let stand = s.view_camera.inverted()?;
    // Its columns are the eye's right, down and ahead, and where the eye is: a
    // camera with no parent and no anchor stands so with these turns.
    let mut turn = [[0.0f64; 3]; 3];
    for (i, row) in turn.iter_mut().enumerate() {
        for (j, v) in row.iter_mut().enumerate() {
            *v = f64::from(stand.at(i, j));
        }
    }
    let (rotation_x, rotation_y, rotation_z) = turns_of(&turn, &CameraPlace::default());
    let place = CameraPlace { x: f64::from(stand.at(0, 3)), y: f64::from(stand.at(1, 3)), z: f64::from(stand.at(2, 3)), rotation_x, rotation_y, rotation_z };
    let finite = [place.x, place.y, place.z, rotation_x, rotation_y, rotation_z].iter().all(|v| v.is_finite());
    finite.then_some((place, s.view_camera_zoom.max(1.0)))
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::project::frame::Frames;
    use crate::project::slot;

    fn scene() -> Scene {
        Scene { width: 1280, height: 720, fps: 30, frames: 60, ..Scene::default() }
    }

    #[test]
    fn the_names_and_titles_are_the_menus() {
        assert_eq!(NAMES[CUSTOM], "Custom View");
        assert_eq!(title(1), "Front view");
        assert_eq!(title(CUSTOM), "Custom View");
        assert_eq!(from_where(2), "above");
    }

    #[test]
    fn the_front_looks_straight_at_the_main_and_the_camera_view_takes_it_off() {
        let mut s = scene();
        let framed = ViewBox::of_main(&s);
        aim(&mut s, 1, &framed, 0.9, 0.0, 0.0);
        assert!(s.view_camera_on);
        let frames = Frames::new(&s);
        let (view, zoom) = frames.camera_view(0.0);
        assert_eq!(zoom, s.view_camera_zoom);
        // The middle of the Main lands in the middle of the picture, and the
        // Main's width fills 0.9 of it.
        let at = |p: [f32; 3]| {
            let v = view.map(p);
            (f64::from(s.width) / 2.0 + zoom * f64::from(v[0] / v[2]), f64::from(s.height) / 2.0 + zoom * f64::from(v[1] / v[2]))
        };
        let (cx, cy) = at([640.0, 360.0, 0.0]);
        assert!((cx - 640.0).abs() < 0.5 && (cy - 360.0).abs() < 0.5, "{cx} {cy}");
        let (left, _) = at([0.0, 360.0, 0.0]);
        assert!((left - 640.0 * 0.1).abs() < 2.0, "{left}");
        aim(&mut s, 0, &framed, 0.9, 0.0, 0.0);
        assert!(!s.view_camera_on);
    }

    #[test]
    fn a_camera_put_where_the_view_is_sees_what_the_view_sees() {
        let framed = ViewBox { low: [-100.0, -50.0, -300.0], high: [1500.0, 800.0, 400.0] };
        for view in 1..COUNT {
            let mut s = scene();
            aim(&mut s, view, &framed, 0.8, 35.0, 20.0);
            let (place, zoom) = camera_place_from_view(&s).expect("a place");
            let mut with_camera = scene();
            let mut camera = crate::project::Layer::new();
            camera.kind = "camera".into();
            camera.three_d = true;
            camera.duration = 60.0;
            camera.p[slot::POSITION_X].base = place.x;
            camera.p[slot::POSITION_Y].base = place.y;
            camera.p[slot::POSITION_Z].base = place.z;
            camera.p[slot::ROTATION_X].base = place.rotation_x;
            camera.p[slot::ROTATION_Y].base = place.rotation_y;
            camera.p[slot::ROTATION].base = place.rotation_z;
            camera.p[slot::CAMERA_ZOOM].base = zoom;
            with_camera.layers.push(Arc::new(camera));
            let (own, own_zoom) = Frames::new(&with_camera).camera_view(0.0);
            assert!((own_zoom - zoom).abs() < 1e-6, "{view}: zoom");
            // Where points of the scene land in each picture.
            let landing = |view: &Matrix4, zoom: f64, p: [f32; 3]| {
                let v = view.map(p);
                (f64::from(s.width) / 2.0 + zoom * f64::from(v[0] / v[2]), f64::from(s.height) / 2.0 + zoom * f64::from(v[1] / v[2]))
            };
            for p in [[0.0, 0.0, 0.0], [1280.0, 0.0, 0.0], [640.0, 720.0, 100.0], [300.0, 200.0, -200.0]] {
                let a = landing(&s.view_camera, s.view_camera_zoom, p);
                let b = landing(&own, own_zoom, p);
                assert!((a.0 - b.0).abs() < 0.5 && (a.1 - b.1).abs() < 0.5, "{} {p:?}: {a:?} vs {b:?}", NAMES[view]);
            }
        }
    }

    #[test]
    fn the_custom_view_turns_with_the_yaw_and_never_leans() {
        let mut s = scene();
        let framed = ViewBox::of_main(&s);
        aim(&mut s, CUSTOM, &framed, 1.0, 90.0, 0.0);
        let (place, _) = camera_place_from_view(&s).expect("a place");
        // Turned a quarter: the eye stands off to the side, level with the middle.
        assert!((place.rotation_y.abs() - 90.0).abs() < 1e-3, "{place:?}");
        assert!(place.rotation_x.abs() < 1e-3 && place.rotation_z.abs() < 1e-3);
        assert!((place.y - 360.0).abs() < 1e-2);
        assert!((place.x - 640.0).abs() > 100.0);
    }

    #[test]
    fn the_box_takes_in_what_is_near_and_leaves_out_what_is_far() {
        let s = scene();
        let mut b = ViewBox::of_main(&s);
        b.take(&s, [2000.0, 100.0, -500.0]);
        b.take(&s, [f32::NAN, 0.0, 0.0]);
        b.take(&s, [1.0e9, 0.0, 0.0]);
        assert_eq!(b.high, [2000.0, 720.0, 0.0]);
        assert_eq!(b.low, [0.0, 0.0, -500.0]);
    }
}
