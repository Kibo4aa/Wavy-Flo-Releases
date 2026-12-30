//! Layer > Motion and Tracking > Camera Solve (main.cpp: solveCameraFromFootage, solveCameraCommand,
//! putAtSolvedPoints, and the points' own viewer, Preview::solve*): the camera
//! that shot a piece of footage worked out from the footage -- every frame
//! followed corner by corner (wavy_core's camera_follow), the camera solved
//! from what was followed (camera_solve) and laid in the Main as a camera
//! layer keyed at every frame, with the points in space it found kept on that
//! layer (`cameraPoints`, as the Qt program keeps them). The points show in the
//! viewer with the Select tool on the camera: click one, Shift-click more, or
//! drag a box round them, then Put Empty, Fill, Text or Shadow Catcher at
//! Points sets a layer lying on the plane through them.

use crate::modal::ShowModal as _;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use eframe::egui::{self, Color32, Pos2, Shape, Stroke};
use wavy_core::camera_follow::Follower;
use wavy_core::camera_solve::{solve_camera, Options, Solution};
use wavy_core::edit;
use wavy_core::keys;
use wavy_core::project::frame::Frames;
use wavy_core::project::transform::Transform;
use wavy_core::project::{slot, Json, Layer, Object, Scene, Wtf8};
use wavy_core::view3d::{turns_of, CameraPlace};
use wavy_render::pixelmotion::{resized, Image};

use crate::app::State;
use crate::preview::Tool;

type V = [f64; 3];

// ---- The dialog ------------------------------------------------------------------------------

const LENSES: [&str; 2] = ["Found from the footage", "Known angle of view"];
const DETAILS: [&str; 3] = ["300 corners (quick)", "600 corners", "1200 corners (thorough)"];
const EXPLAINED: &str = "The footage's corners are followed from frame to frame and the camera that shot it is worked out: a camera layer keyed at every frame, and the points in space it found, to put layers on.";

/// The dialog's answers.
#[derive(Clone, Copy, Debug)]
pub struct Form {
    pub lens: usize,
    pub angle: f64,
    pub detail: usize,
}

impl Default for Form {
    fn default() -> Form {
        Form { lens: 0, angle: 60.0, detail: 1 }
    }
}

impl Form {
    /// The angle of view given, or 0 when it is to be found.
    fn angle_of_view(&self) -> f64 {
        if self.lens == 1 {
            self.angle
        } else {
            0.0
        }
    }

    /// How many corners to follow.
    fn wanted(&self) -> usize {
        match self.detail {
            0 => 300,
            2 => 1200,
            _ => 600,
        }
    }
}

// ---- The run ------------------------------------------------------------------------------------

/// What a solve goes over: each frame of the footage that is in the Main, and
/// the footage time of its picture.
#[derive(Clone, Debug)]
pub struct Job {
    pub path: String,
    pub blend: i32,
    /// The layer's frame and the footage's time of each picture.
    pub frames: Vec<(i64, i64)>,
    pub angle_of_view: f64,
    pub wanted: usize,
}

/// What the run came to.
pub struct Done {
    pub solved: Result<Solution, String>,
    /// How many of the frames were read and followed.
    pub followed: usize,
    /// The footage's pictures' size, and the size they were followed at.
    pub picture: (usize, usize),
    pub followed_size: (usize, usize),
}

#[derive(Default)]
pub struct Run {
    pub cancel: AtomicBool,
    pub done: AtomicBool,
    /// How far along, in thousandths.
    pub part: AtomicU32,
    pub found: Mutex<Option<Done>>,
}

pub struct Running {
    pub run: Arc<Run>,
    /// The footage layer, by id.
    pub layer: Wtf8,
    /// The first frame of it that was followed.
    pub lo: i64,
}

#[derive(Default)]
pub struct Solve {
    pub form: Option<Form>,
    pub running: Option<Running>,
    /// The points chosen in the viewer, of the camera `chosen_layer`.
    pub chosen: Vec<usize>,
    pub chosen_layer: Wtf8,
    pub hover: Option<usize>,
    press: Option<Press>,
}

struct Press {
    start: Pos2,
    now: Pos2,
    hit: Option<usize>,
    boxing: bool,
    adds: bool,
}

fn say_stopped(why: String) -> String {
    if why == "Stopped." {
        "Solve Camera stopped: nothing changed.".to_string()
    } else {
        why
    }
}

/// The pictures followed, then the camera solved from them (the first half of
/// solveCameraFromFootage): `read` is handed a footage time and gives that
/// picture, none when the footage has run out.
pub fn solve_through(job: &Job, run: &Run, read: &mut dyn FnMut(i64) -> Option<Image>) {
    let finish = |done: Done| *run.found.lock().unwrap_or_else(|e| e.into_inner()) = Some(done);
    let fail = |why: String, followed: usize, picture: (usize, usize), followed_size: (usize, usize)| Done { solved: Err(why), followed, picture, followed_size };
    let total = job.frames.len().max(1);
    let mut follower = Follower::new(job.wanted.clamp(100, 4000) as i32);
    let (mut picture, mut followed_size) = ((0usize, 0usize), (0usize, 0usize));
    let mut followed = 0usize;
    for (n, &(_, time)) in job.frames.iter().enumerate() {
        if run.cancel.load(Ordering::Relaxed) {
            return finish(fail("Solve Camera stopped: nothing changed.".into(), followed, picture, followed_size));
        }
        run.part.store((600.0 * n as f64 / total as f64) as u32, Ordering::Relaxed);
        let Some(image) = read(time).filter(|i| i.w > 0 && i.h > 0 && !i.is_null()) else {
            if followed == 0 {
                return finish(fail("The layer's footage could not be read at this frame.".into(), 0, picture, followed_size));
            }
            break; // the footage ends before the layer does
        };
        if picture.0 == 0 {
            picture = (image.w, image.h);
            let shrink = (1280.0 / image.w.max(1) as f64).min(1.0);
            followed_size = (((image.w as f64 * shrink).round() as usize).max(16), ((image.h as f64 * shrink).round() as usize).max(16));
        }
        if (image.w, image.h) != picture {
            break;
        }
        let image = if followed_size != picture { resized(&image, followed_size.0, followed_size.1) } else { image };
        follower.add(followed_size.0, followed_size.1, &image.rgba);
        followed += 1;
    }
    if followed < 8 {
        return finish(fail("Too little of the footage could be read to solve its camera.".into(), followed, picture, followed_size));
    }
    let mut options = Options::default();
    if job.angle_of_view > 0.0 {
        options.focal = followed_size.0 as f64 / 2.0 / (job.angle_of_view.clamp(1.0, 170.0).to_radians() / 2.0).tan();
    }
    let tracks = follower.tracks();
    let solved = solve_camera(&tracks, followed as i32, (followed_size.0 as i32, followed_size.1 as i32), &options, &mut |part| {
        run.part.store((600.0 + 400.0 * part) as u32, Ordering::Relaxed);
        !run.cancel.load(Ordering::Relaxed)
    });
    run.part.store(1000, Ordering::Relaxed);
    finish(Done { solved: solved.map_err(say_stopped), followed, picture, followed_size });
}

#[cfg(any(windows, target_vendor = "apple", target_os = "android"))]
fn start(job: Job) -> Arc<Run> {
    let run = Arc::new(Run::default());
    let running = run.clone();
    std::thread::spawn(move || {
        match wavy_media::native::Media::new() {
            Ok(mut media) => {
                solve_through(&job, &running, &mut |time| match wavy_media::footage::footage_frame(&mut media, &job.path, time, job.blend) {
                    Ok((picture, _, _)) if !picture.is_null() => Some(Image::new(picture.width as usize, picture.height as usize, picture.to_rgba())),
                    _ => None,
                });
            }
            Err(e) => {
                *running.found.lock().unwrap_or_else(|x| x.into_inner()) = Some(Done { solved: Err(format!("{e:?}")), followed: 0, picture: (0, 0), followed_size: (0, 0) });
            }
        }
        running.done.store(true, Ordering::Release);
    });
    run
}

#[cfg(not(any(windows, target_vendor = "apple", target_os = "android")))]
fn start(job: Job) -> Arc<Run> {
    let _ = job;
    let run = Arc::new(Run::default());
    *run.found.lock().unwrap_or_else(|e| e.into_inner()) = Some(Done { solved: Err("Solve Camera reads footage on Windows and macOS only.".into()), followed: 0, picture: (0, 0), followed_size: (0, 0) });
    run.done.store(true, Ordering::Release);
    run
}

/// Layer > Motion and Tracking > Camera Solve > Solve Camera...: the dialog.
pub fn open_dialog(s: &mut State) {
    if s.camsolve.running.is_some() {
        s.status = "A camera is being solved already.".into();
        return;
    }
    if !s.chosen.and_then(|i| s.scene.layers.get(i)).is_some_and(|l| l.kind == "video") {
        s.status = "Select the footage whose camera to solve: a video layer.".into();
        return;
    }
    s.camsolve.form = Some(Form::default());
}

/// What the footage is checked for before it is followed, and what is followed.
fn job_for(scene: &Scene, li: usize, form: &Form) -> Result<(Job, i64), String> {
    let Some(l) = scene.layers.get(li) else { return Err("Select the footage layer whose camera to solve.".into()) };
    if l.kind != "video" {
        return Err("Solve Camera works the camera out from footage: select a video layer.".into());
    }
    if l.three_d {
        return Err("Solve Camera works on footage laid in 2D, as it was shot.".into());
    }
    let lo = ((-l.start - 1e-6).ceil() as i64).max(0);
    let hi = ((l.duration - 1e-6).ceil() as i64 - 1).min((f64::from(scene.frames) - 1.0 - l.start + 1e-6).floor() as i64);
    if hi - lo + 1 < 8 {
        return Err("Solve Camera needs eight frames of the footage or more inside the Main.".into());
    }
    let frames_of_scene = Frames::new(scene);
    let frames = (lo..=hi).map(|t| (t, wavy_media::footage::layer_footage_time(l, &frames_of_scene, li, t as f64, scene.fps))).collect();
    Ok((Job { path: wavy_render::footage_source(l), blend: l.frame_blend, frames, angle_of_view: form.angle_of_view(), wanted: form.wanted() }, lo))
}

fn begin(s: &mut State, form: Form) {
    let Some(li) = s.chosen else {
        s.status = "Select the footage layer whose camera to solve.".into();
        return;
    };
    match job_for(&s.scene, li, &form) {
        Ok((job, lo)) => {
            let layer = s.scene.layers[li].id.clone();
            s.camsolve.running = Some(Running { run: start(job), layer, lo });
            s.status = "Solving the camera\u{2026}".into();
        }
        Err(why) => s.status = why,
    }
}

/// What the solving has come to, laid in the Main once it has. Called every
/// frame of the program.
pub fn poll(ctx: &egui::Context, s: &mut State) {
    let Some(r) = s.camsolve.running.as_ref() else { return };
    if !r.run.done.load(Ordering::Acquire) {
        ctx.request_repaint_after(Duration::from_millis(60));
        return;
    }
    let (layer, lo) = (r.layer.clone(), r.lo);
    let done = r.run.found.lock().unwrap_or_else(|e| e.into_inner()).take();
    s.camsolve.running = None;
    let Some(done) = done else { return };
    let Some(li) = s.scene.layers.iter().position(|l| l.id == layer) else {
        s.status = "The footage layer went: nothing changed.".into();
        return;
    };
    let solution = match &done.solved {
        Ok(found) => found,
        Err(why) => {
            s.status = why.clone();
            return;
        }
    };
    // Laid on a copy: when it cannot be, nothing changed and no step is taken.
    let mut next = s.scene.clone();
    let group = s.group.clone();
    match lay_in(&mut next, &group, li, lo, &done, solution) {
        Ok((at, said)) => {
            s.history.checkpoint(&s.scene);
            s.scene = next;
            s.mark();
            s.picked = [at].into_iter().collect();
            s.chosen = Some(at);
            s.camsolve.chosen.clear();
            s.camsolve.chosen_layer = s.scene.layers[at].id.clone();
            s.status = said;
        }
        Err(why) => s.status = why,
    }
}

/// The dialog and, while solving, the progress window with its Stop.
pub fn window(ctx: &egui::Context, s: &mut State) {
    if let Some(form) = s.camsolve.form.as_mut() {
        let (mut go, mut cancel) = (false, false);
        egui::Window::new("Solve Camera").collapsible(false).resizable(false).show_modal(ctx, |ui| {
            egui::Grid::new("solve_camera_form").num_columns(2).spacing([10.0, 6.0]).show(ui, |ui| {
                ui.label("Lens");
                egui::ComboBox::from_id_salt("solve_camera_lens").selected_text(LENSES[form.lens.min(1)]).show_ui(ui, |ui| {
                    for (i, name) in LENSES.iter().enumerate() {
                        ui.selectable_value(&mut form.lens, i, *name);
                    }
                });
                ui.end_row();
                ui.label("Angle of view");
                ui.add_enabled(form.lens == 1, crate::params::DialogNumber::new(&mut form.angle).range(5.0..=150.0).fixed_decimals(1).suffix(" degrees"));
                ui.end_row();
                ui.label("Follow");
                egui::ComboBox::from_id_salt("solve_camera_detail").selected_text(DETAILS[form.detail.min(2)]).show_ui(ui, |ui| {
                    for (i, name) in DETAILS.iter().enumerate() {
                        ui.selectable_value(&mut form.detail, i, *name);
                    }
                });
                ui.end_row();
            });
            ui.add_space(4.0);
            ui.add_sized([320.0, 0.0], egui::Label::new(EXPLAINED).wrap());
            ui.add_space(6.0);
            match crate::modal::ok_cancel(ui, "Solve") {
                Some(true) => go = true,
                Some(false) => cancel = true,
                None => {}
            }
        });
        let escape = ctx.input(|i| i.key_pressed(egui::Key::Escape));
        if go {
            let form = *form;
            s.camsolve.form = None;
            begin(s, form);
        } else if cancel || escape {
            s.camsolve.form = None;
        }
    }
    if let Some(r) = s.camsolve.running.as_ref() {
        let (run, part) = (r.run.clone(), r.run.part.load(Ordering::Relaxed));
        let mut stop = false;
        egui::Window::new("Solve Camera").id(egui::Id::unique("solve_camera_running")).collapsible(false).resizable(false).show_modal(ctx, |ui| {
            ui.label("Solving the camera\u{2026}");
            ui.add(egui::ProgressBar::new(part as f32 / 1000.0).desired_width(260.0).show_percentage());
            if ui.button("Stop").clicked() {
                stop = true;
            }
        });
        if stop {
            run.cancel.store(true, Ordering::Relaxed);
        }
    }
}

// ---- The solve laid in the Main --------------------------------------------------------------------------

fn determinant(t: &Transform) -> f64 {
    crate::subjectcmds::determinant(t)
}

/// The followed pictures' pixels to the Main's, as the layer lays the footage
/// there, at the first solved frame: None when the footage has no size.
fn followed_to_main(scene: &Scene, li: usize, lo: i64, home: usize, done: &Done) -> Option<Transform> {
    let footage = scene.layers.get(li)?;
    let from_picture = crate::subjectcmds::to_picture(footage, done.picture).inverted()?;
    let (pw, ph) = (done.picture.0 as f64, done.picture.1 as f64);
    let (fw, fh) = (done.followed_size.0 as f64, done.followed_size.1 as f64);
    let world = Frames::new(scene).world_transform(li, footage.start + (lo + home as i64) as f64);
    Some(Transform::from_scale(pw / fw, ph / fh).then(&from_picture).then(&world))
}

pub(crate) fn point(x: f64, y: f64, z: f64, error: f64) -> Json {
    let round = |v: f64| (v * 1000.0).round() / 1000.0;
    let mut o = Object::new();
    o.insert("x", Json::Double(round(x)));
    o.insert("y", Json::Double(round(y)));
    o.insert("z", Json::Double(round(z)));
    o.insert("e", Json::Double(round(error)));
    Json::Object(o)
}

/// The solve laid in the Main -- the first solved frame's camera standing
/// where a new camera stands, looking straight ahead, the footage's picture
/// filling its view as the layer fills the Main, and the middle depth of the
/// points it found at the Main's own plane (z = 0), where layers go by
/// default. The camera's place and the camera layer's index, and what to say.
pub fn lay_in(scene: &mut Scene, group: &Wtf8, li: usize, lo: i64, done: &Done, found: &Solution) -> Result<(usize, String), String> {
    let followed = done.followed;
    let home = (0..followed.min(found.poses.len())).find(|&i| found.poses[i].solved).ok_or("No frame of the footage could be solved.")?;
    let Some(to_main) = followed_to_main(scene, li, lo, home, done) else { return Err("The footage has no size.".into()) };
    let across = determinant(&to_main).abs().sqrt();
    if !(across > 1e-9) || !across.is_finite() {
        return Err("The footage has no size in the Main.".into());
    }
    let (fw, fh) = (done.followed_size.0 as f64, done.followed_size.1 as f64);
    let zoom = found.focal * across;
    let middle = to_main.map(fw / 2.0, fh / 2.0);
    let (width, height) = (f64::from(scene.width), f64::from(scene.height));
    let off_middle = (middle.0 - width / 2.0).hypot(middle.1 - height / 2.0) > 1.0;
    let layer_start = scene.layers[li].start;
    let footage_name = scene.layers[li].name.to_str().into_owned();
    // A point as the first solved camera sees it (x right, y down, z ahead),
    // and the middle depth of the points.
    let first = found.poses[home];
    let viewed = |x: &[f64; 3], axis: usize| first.r[axis][0] * (x[0] - first.c[0]) + first.r[axis][1] * (x[1] - first.c[1]) + first.r[axis][2] * (x[2] - first.c[2]);
    let mut depths: Vec<f64> = found.spots.iter().map(|spot| viewed(&spot.x, 2)).filter(|d| *d > 0.0 && d.is_finite()).collect();
    if depths.is_empty() {
        return Err("The solve found no points in front of the camera.".into());
    }
    depths.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let scale = zoom / depths[depths.len() / 2];
    let stands_at = [width / 2.0, height / 2.0, -zoom];
    let in_main = |x: &[f64; 3]| -> [f64; 3] { [0, 1, 2].map(|k| stands_at[k] + scale * viewed(x, k)) };
    let at = edit::add_layer(scene, "camera", group).ok_or("The camera could not be added.")?;
    let lens = zoom * 36.0 / f64::from(scene.width.max(1));
    let camera = Arc::make_mut(&mut scene.layers[at]);
    camera.name = Wtf8::from(format!("{footage_name} Camera"));
    camera.p[slot::CAMERA_ZOOM].base = zoom;
    camera.lens_focal_length = lens;
    camera.dof_focus_distance = zoom;
    let camera_start = camera.start;
    let mut last = CameraPlace::default();
    let mut keyed = 0usize;
    for i in 0..followed.min(found.poses.len()) {
        let pose = found.poses[i];
        if !pose.solved {
            continue;
        }
        // Its right, down and ahead in the Main: the first camera's turn, this one's undone.
        let mut stand = [[0.0f64; 3]; 3];
        for (a, row) in stand.iter_mut().enumerate() {
            for (b, v) in row.iter_mut().enumerate() {
                *v = first.r[a][0] * pose.r[b][0] + first.r[a][1] * pose.r[b][1] + first.r[a][2] * pose.r[b][2];
            }
        }
        let eye = in_main(&pose.c);
        let (rx, ry, rz) = turns_of(&stand, &last);
        last.rotation_x = rx;
        last.rotation_y = ry;
        last.rotation_z = rz;
        let t = layer_start + (lo + i as i64) as f64 - camera_start;
        for (channel, value) in [(slot::POSITION_X, eye[0]), (slot::POSITION_Y, eye[1]), (slot::POSITION_Z, eye[2]), (slot::ROTATION_X, rx), (slot::ROTATION_Y, ry), (slot::ROTATION, rz)] {
            camera.p[channel].keys.edit(|list| keys::set(list, t, value));
        }
        keyed += 1;
    }
    let mut points: Vec<Json> = Vec::new();
    for spot in &found.spots {
        let x = in_main(&spot.x);
        if x.iter().all(|v| v.is_finite()) {
            points.push(point(x[0], x[1], x[2], spot.error));
        }
    }
    let count = points.len();
    camera.extra.insert("cameraPoints", Json::Array(points));
    let camera_name = camera.name.to_str().into_owned();
    let wide = 2.0 * (fw / 2.0 / found.focal).atan().to_degrees();
    let said = format!(
        "Solved the camera through {keyed} of {} frames: {camera_name} is keyed at each, its lens {wide:.1} degrees across{}; {count} points found, {:.2} px off on average. Choose points in the viewer, then Put Empty, Fill, Text or Shadow Catcher at Points in Layer > Motion and Tracking > Camera Solve.{}",
        done.followed,
        if found.turn_only { " (the camera only turned where it stood)" } else { "" },
        found.error,
        if off_middle { " The footage is off the Main's middle: the camera sees it as if it were in the middle." } else { "" }
    );
    Ok((at, said))
}

// ---- The points ---------------------------------------------------------------------------------------

fn points_of(l: &Layer) -> &[Json] {
    l.extra.get("cameraPoints").and_then(Json::as_array).unwrap_or(&[])
}

fn xyz(j: &Json) -> V {
    match j.as_object() {
        Some(o) => [o.double_or("x", 0.0), o.double_or("y", 0.0), o.double_or("z", 0.0)],
        None => [0.0; 3],
    }
}

fn error_of(j: &Json) -> f64 {
    j.as_object().map_or(0.0, |o| o.double_or("e", 0.0))
}

fn sub(a: V, b: V) -> V {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn dot(a: V, b: V) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn cross(a: V, b: V) -> V {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}
fn scaled(a: V, k: f64) -> V {
    [a[0] * k, a[1] * k, a[2] * k]
}
fn length(a: V) -> f64 {
    dot(a, a).sqrt()
}
/// QVector3D::normalized: nothing for nothing.
fn normalized(a: V) -> V {
    let l = length(a);
    if l > 0.0 {
        scaled(a, 1.0 / l)
    } else {
        a
    }
}

/// A plane through chosen points: the middle of them, the camera's right at
/// the frame laid on the plane (so a text on it reads across the view), its
/// down, and the way it faces, away from the camera (a layer's own +Z runs
/// away from the eye, as a camera's does), and how far the points reach from
/// the middle across it.
#[derive(Clone, Copy, Debug)]
pub struct SolvedPlane {
    pub middle: V,
    pub across: V,
    pub downward: V,
    pub facing: V,
    pub reach: f64,
    /// The plane through the points, not one facing the camera.
    pub flat: bool,
}

/// solvedPlaneOf: fewer than three points, or points in a line, face the
/// camera. None with none.
pub fn solved_plane_of(scene: &Scene, camera: usize, frame: f64, chosen: &[usize]) -> Option<SolvedPlane> {
    let l = scene.layers.get(camera)?;
    let list = points_of(l);
    let at: Vec<V> = chosen.iter().filter_map(|&i| list.get(i)).map(xyz).collect();
    if at.is_empty() {
        return None;
    }
    let mut middle = [0.0f64; 3];
    for x in &at {
        for k in 0..3 {
            middle[k] += x[k] / at.len() as f64;
        }
    }
    let stand = Frames::new(scene).world_matrix(camera, frame);
    let column = |j: usize| -> V { [f64::from(stand.at(0, j)), f64::from(stand.at(1, j)), f64::from(stand.at(2, j))] };
    let eye = column(3);
    let right = normalized(column(0));
    let mut facing = normalized(column(2));
    let mut flat = false;
    if at.len() >= 3 {
        // How they spread, and its three ways (Jacobi): the plane is across the
        // two they spread along, if they spread far less along the third.
        let mut spread = [[0.0f64; 3]; 3];
        for x in &at {
            for a in 0..3 {
                for b in 0..3 {
                    spread[a][b] += (x[a] - middle[a]) * (x[b] - middle[b]);
                }
            }
        }
        let mut ways = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
        for _ in 0..30 {
            for a in 0..2 {
                for b in a + 1..3 {
                    let off = spread[a][b];
                    if off.abs() < 1e-300 {
                        continue;
                    }
                    let theta = (spread[b][b] - spread[a][a]) / (2.0 * off);
                    let tangent = (if theta >= 0.0 { 1.0 } else { -1.0 }) / (theta.abs() + (theta * theta + 1.0).sqrt());
                    let cosine = 1.0 / (tangent * tangent + 1.0).sqrt();
                    let sine = tangent * cosine;
                    for k in 0..3 {
                        let (ka, kb) = (spread[k][a], spread[k][b]);
                        spread[k][a] = cosine * ka - sine * kb;
                        spread[k][b] = sine * ka + cosine * kb;
                    }
                    for k in 0..3 {
                        let (ak, bk) = (spread[a][k], spread[b][k]);
                        spread[a][k] = cosine * ak - sine * bk;
                        spread[b][k] = sine * ak + cosine * bk;
                    }
                    for k in 0..3 {
                        let (ka, kb) = (ways[k][a], ways[k][b]);
                        ways[k][a] = cosine * ka - sine * kb;
                        ways[k][b] = sine * ka + cosine * kb;
                    }
                }
            }
        }
        let (mut least, mut most) = (0usize, 0usize);
        for k in 1..3 {
            if spread[k][k] < spread[least][least] {
                least = k;
            }
            if spread[k][k] > spread[most][most] {
                most = k;
            }
        }
        let between = 3 - least - most;
        if least != most && spread[between][between] > 0.0 && spread[least][least] < 0.2 * spread[between][between] {
            facing = normalized([ways[0][least], ways[1][least], ways[2][least]]);
            flat = true;
        }
    }
    if dot(facing, sub(middle, eye)) < 0.0 {
        facing = scaled(facing, -1.0);
    }
    let mut side = sub(right, scaled(facing, dot(right, facing)));
    if length(side) < 1e-4 {
        side = cross(normalized(column(1)), facing);
    }
    let across = normalized(side);
    let downward = normalized(cross(facing, across));
    let mut reach = 0.0f64;
    for x in &at {
        let d = sub(*x, middle);
        reach = reach.max(dot(d, across).abs()).max(dot(d, downward).abs());
    }
    Some(SolvedPlane { middle, across, downward, facing, reach, flat })
}

/// projectScenePoint: where a point of the scene is seen, in the Main's
/// pixels; None behind the camera.
pub fn project_scene_point(scene: &Scene, frame: f64, p: V) -> Option<(f64, f64)> {
    let (view, zoom) = Frames::new(scene).camera_view(frame);
    let v = view.map([p[0] as f32, p[1] as f32, p[2] as f32]);
    if v[2] <= 1.0 {
        return None;
    }
    Some((f64::from(scene.width) / 2.0 + zoom * f64::from(v[0]) / f64::from(v[2]), f64::from(scene.height) / 2.0 + zoom * f64::from(v[1]) / f64::from(v[2])))
}

// ---- Put ... at Points -------------------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Put {
    Empty,
    Fill,
    Text,
    ShadowCatcher,
}

pub fn put_empty(s: &mut State) {
    put_at_points(s, Put::Empty);
}
pub fn put_fill(s: &mut State) {
    put_at_points(s, Put::Fill);
}
pub fn put_text(s: &mut State) {
    put_at_points(s, Put::Text);
}
pub fn put_shadow_catcher(s: &mut State) {
    put_at_points(s, Put::ShadowCatcher);
}

/// putAtSolvedPoints: a layer at the middle of the chosen points of the
/// selected solved camera, lying on the plane through them -- its face to the
/// camera, its right the camera's right laid on the plane -- and, a Fill or a
/// text, as wide as the points spread. One undo step.
pub fn put_at_points(s: &mut State, what: Put) {
    let Some(camera) = s.chosen.filter(|&i| s.scene.layers.get(i).is_some_and(|l| l.kind == "camera" && !points_of(l).is_empty())) else {
        s.status = "Select a camera Solve Camera made, and choose some of its points in the viewer.".into();
        return;
    };
    let id = s.scene.layers[camera].id.clone();
    if s.camsolve.chosen_layer != id || s.camsolve.chosen.is_empty() {
        s.status = "Choose points of the solve in the viewer first: click them (Shift for more), or drag a box round them.".into();
        return;
    }
    let frame = s.scene.frame;
    let Some(plane) = solved_plane_of(&s.scene, camera, frame, &s.camsolve.chosen) else {
        s.status = "The chosen points are not there any more.".into();
        return;
    };
    let count = s.camsolve.chosen.iter().filter(|&&i| i < points_of(&s.scene.layers[camera]).len()).count();
    let stand = Frames::new(&s.scene).world_matrix(camera, frame);
    let eye = [f64::from(stand.at(0, 3)), f64::from(stand.at(1, 3)), f64::from(stand.at(2, 3))];
    let distance = length(sub(plane.middle, eye));
    let side = (2.4 * plane.reach).max(0.05 * distance);
    let turn = [[plane.across[0], plane.downward[0], plane.facing[0]], [plane.across[1], plane.downward[1], plane.facing[1]], [plane.across[2], plane.downward[2], plane.facing[2]]];
    let (rx, ry, rz) = turns_of(&turn, &CameraPlace::default());
    let catcher = what == Put::ShadowCatcher;
    // Whether a light throws shadows already: a shadow catcher needs one.
    let lit = s.scene.layers.iter().any(|l| l.kind == "light" && l.light_shadows);
    let (kind, label) = match what {
        Put::Empty => ("empty", "Empty"),
        Put::Fill => ("fill", "Fill"),
        Put::Text => ("text", "Text"),
        Put::ShadowCatcher => ("fill", "Shadow Catcher"),
    };
    s.history.checkpoint(&s.scene);
    let group = s.group.clone();
    let Some(mut made) = edit::add_layer(&mut s.scene, kind, &group) else {
        s.status = "The layer could not be added.".into();
        return;
    };
    let name = format!("{label} at Points");
    {
        let l = Arc::make_mut(&mut s.scene.layers[made]);
        l.three_d = true;
        l.p[slot::POSITION_X].base = plane.middle[0];
        l.p[slot::POSITION_Y].base = plane.middle[1];
        l.p[slot::POSITION_Z].base = plane.middle[2];
        l.p[slot::ROTATION_X].base = rx;
        l.p[slot::ROTATION_Y].base = ry;
        l.p[slot::ROTATION].base = rz;
        l.name = Wtf8::from(name.clone());
        if catcher {
            l.extra.insert("shadowsOnly", Json::Bool(true));
            l.accepts_lights = true;
        }
    }
    if what != Put::Empty {
        let scene = s.scene.clone();
        let bounds = s.renderer_ready().own_bounds(&scene, made, frame);
        if bounds.w > 0.0 {
            let l = Arc::make_mut(&mut s.scene.layers[made]);
            l.p[slot::SCALE_X].base = side / bounds.w;
            l.p[slot::SCALE_Y].base = side / bounds.w;
        }
    }
    // The light, in the same undo step: on the camera's side of the plane,
    // above the points and off to the right, so the shadows fall where they
    // can be seen.
    let lighted = catcher && !lit;
    if lighted {
        let made_id = s.scene.layers[made].id.clone();
        if let Some(at) = edit::add_layer(&mut s.scene, "light/Point", &group) {
            let place = [0, 1, 2].map(|k| plane.middle[k] - 0.8 * distance * plane.facing[k] + 0.4 * distance * plane.across[k]);
            let light = Arc::make_mut(&mut s.scene.layers[at]);
            if light.kind == "light" {
                light.p[slot::POSITION_X].base = place[0];
                light.p[slot::POSITION_Y].base = place[1];
                light.p[slot::POSITION_Z].base = place[2];
                light.light_shadows = true;
                light.name = Wtf8::from("Shadow Catcher Light");
            }
        }
        made = s.scene.layers.iter().position(|l| l.id == made_id).unwrap_or(made);
    }
    s.scene.selected = made as i32;
    s.chosen = Some(made);
    s.picked = [made].into_iter().collect();
    s.mark();
    s.status = format!(
        "{name} stands at the middle of {count} {}{}{}{} Undo takes it away.",
        if count == 1 { "point" } else { "points" },
        if plane.flat { ", lying on the plane through them." } else { ", facing the camera." },
        if lighted { " A Point light above them throws the shadows." } else { "" },
        if catcher { " Turn on Casts Shadows on the layers that should throw them." } else { "" }
    );
}

// ---- The points in the viewer ------------------------------------------------------------------------------

/// The camera whose points the Select tool shows: the chosen layer when it is
/// a camera that holds some, in the Main's own view.
fn active(s: &State) -> Option<usize> {
    if s.viewer.tool != Tool::Select || s.viewer.typing.is_some() || s.viewer.side.view != 0 || s.scene.view_camera_on {
        return None;
    }
    s.chosen.filter(|&i| s.scene.layers.get(i).is_some_and(|l| l.kind == "camera" && !points_of(l).is_empty()))
}

/// Where every point is seen at the playhead, in the Main's pixels.
fn points_in_main(s: &State, li: usize) -> Vec<Option<(f64, f64)>> {
    let frame = s.scene.frame;
    let frames = Frames::new(&s.scene);
    let (view, zoom) = frames.camera_view(frame);
    let (w, h) = (f64::from(s.scene.width), f64::from(s.scene.height));
    points_of(&s.scene.layers[li])
        .iter()
        .map(|j| {
            let p = xyz(j);
            let v = view.map([p[0] as f32, p[1] as f32, p[2] as f32]);
            (v[2] > 1.0).then(|| (w / 2.0 + zoom * f64::from(v[0]) / f64::from(v[2]), h / 2.0 + zoom * f64::from(v[1]) / f64::from(v[2])))
        })
        .collect()
}

/// Which camera's points are chosen: a change of camera lets them go.
fn keep_chosen_for(s: &mut State, li: usize) {
    let id = s.scene.layers[li].id.clone();
    if s.camsolve.chosen_layer != id {
        s.camsolve.chosen.clear();
        s.camsolve.chosen_layer = id;
    }
    // An undo may have taken away points that were chosen.
    let count = points_of(&s.scene.layers[li]).len();
    s.camsolve.chosen.retain(|&i| i < count);
}

/// The point under a place of the screen, within seven pixels.
fn point_at(s: &State, li: usize, at: Pos2, to_screen: &dyn Fn(f64, f64) -> Pos2) -> Option<usize> {
    let mut best = None;
    let mut nearest = 7.0f32;
    for (i, p) in points_in_main(s, li).into_iter().enumerate() {
        let Some((x, y)) = p else { continue };
        let apart = to_screen(x, y).distance(at);
        if apart < nearest {
            best = Some(i);
            nearest = apart;
        }
    }
    best
}

/// Pressed with the Select tool: a point chosen (Shift or Ctrl for more), or
/// a box begun. True when the press was taken.
pub fn press(s: &mut State, at: Pos2, modifiers: egui::Modifiers, to_screen: &dyn Fn(f64, f64) -> Pos2) -> bool {
    let Some(li) = active(s) else { return false };
    keep_chosen_for(s, li);
    let adds = modifiers.shift || modifiers.command;
    let hit = point_at(s, li, at, to_screen);
    if let Some(h) = hit {
        if adds {
            match s.camsolve.chosen.iter().position(|&c| c == h) {
                Some(p) => {
                    s.camsolve.chosen.remove(p);
                }
                None => s.camsolve.chosen.push(h),
            }
        } else if !s.camsolve.chosen.contains(&h) {
            s.camsolve.chosen = vec![h];
        }
    }
    s.camsolve.press = Some(Press { start: at, now: at, hit, boxing: false, adds });
    true
}

pub fn dragging(s: &State) -> bool {
    s.camsolve.press.is_some()
}

pub fn drag(s: &mut State, at: Pos2) {
    if let Some(p) = s.camsolve.press.as_mut() {
        p.now = at;
        if !p.boxing && p.hit.is_none() && p.start.distance(at) >= 4.0 {
            p.boxing = true;
        }
    }
}

/// The button came up: the points in a box chosen, a click beside the points
/// letting the chosen go -- with none chosen, the place to pick the layer under.
pub fn release(s: &mut State, to_screen: &dyn Fn(f64, f64) -> Pos2) -> Option<Pos2> {
    let press = s.camsolve.press.take()?;
    let li = active(s)?;
    if press.boxing {
        let area = egui::Rect::from_two_pos(press.start, press.now);
        let inside: Vec<usize> = points_in_main(s, li).into_iter().enumerate().filter(|(_, p)| p.is_some_and(|(x, y)| area.contains(to_screen(x, y)))).map(|(i, _)| i).collect();
        if press.adds {
            for i in inside {
                if !s.camsolve.chosen.contains(&i) {
                    s.camsolve.chosen.push(i);
                }
            }
        } else {
            s.camsolve.chosen = inside;
        }
        return None;
    }
    if press.hit.is_none() {
        if !s.camsolve.chosen.is_empty() {
            if !press.adds {
                s.camsolve.chosen.clear();
            }
        } else {
            return Some(press.start);
        }
    }
    None
}

/// The pointer over a point: it is ringed.
pub fn hover(s: &mut State, pointer: Option<Pos2>, to_screen: &dyn Fn(f64, f64) -> Pos2) {
    let over = match (active(s), pointer) {
        (Some(li), Some(p)) if s.camsolve.press.is_none() => point_at(s, li, p, to_screen),
        _ => None,
    };
    s.camsolve.hover = over;
}

/// Escape lets the chosen points go. True when there were some.
pub fn escape(s: &mut State) -> bool {
    let Some(li) = active(s) else { return false };
    if s.camsolve.chosen_layer != s.scene.layers[li].id || s.camsolve.chosen.is_empty() {
        return false;
    }
    s.camsolve.chosen.clear();
    true
}

/// Each point a small cross -- green where the solve put it where it was seen,
/// yellow a pixel off, red farther; the chosen ones white, ringed -- the plane
/// the chosen points lie on, a box being dragged, and what to do next.
pub fn draw(painter: &egui::Painter, s: &State, to_screen: &dyn Fn(f64, f64) -> Pos2, plate: egui::Rect) {
    let Some(li) = active(s) else { return };
    let camera = &s.scene.layers[li];
    let chosen: &[usize] = if s.camsolve.chosen_layer == camera.id { &s.camsolve.chosen } else { &[] };
    let list = points_of(camera);
    let shown_area = plate.expand(8.0);
    for (i, p) in points_in_main(s, li).into_iter().enumerate() {
        let Some((x, y)) = p else { continue };
        let at = to_screen(x, y);
        if !shown_area.contains(at) {
            continue;
        }
        let off = error_of(&list[i]);
        let colour = if off < 0.5 {
            Color32::from_rgb(96, 226, 128)
        } else if off < 1.5 {
            Color32::from_rgb(240, 206, 84)
        } else {
            Color32::from_rgb(240, 96, 84)
        };
        let is_chosen = chosen.contains(&i);
        let ink = if is_chosen { Color32::WHITE } else { colour };
        for pass in 0..2 {
            let pen = if pass == 0 { Stroke::new(3.0, Color32::from_black_alpha(150)) } else { Stroke::new(1.3, ink) };
            painter.line_segment([at + egui::vec2(-3.0, -3.0), at + egui::vec2(3.0, 3.0)], pen);
            painter.line_segment([at + egui::vec2(-3.0, 3.0), at + egui::vec2(3.0, -3.0)], pen);
        }
        if is_chosen || s.camsolve.hover == Some(i) {
            painter.circle_stroke(at, 6.5, Stroke::new(1.2, ink));
        }
    }
    // The plane the chosen points lie on: a ring on it round their middle.
    if !chosen.is_empty() {
        if let Some(plane) = solved_plane_of(&s.scene, li, s.scene.frame, chosen) {
            let stand = Frames::new(&s.scene).world_matrix(li, s.scene.frame);
            let eye = [f64::from(stand.at(0, 3)), f64::from(stand.at(1, 3)), f64::from(stand.at(2, 3))];
            let radius = plane.reach.max(length(sub(plane.middle, eye)) * 0.03);
            let mut ring = Vec::with_capacity(49);
            let mut whole = true;
            for k in 0..=48 {
                let angle = std::f64::consts::TAU * f64::from(k) / 48.0;
                let place = [0, 1, 2].map(|c| plane.middle[c] + radius * angle.cos() * plane.across[c] + radius * angle.sin() * plane.downward[c]);
                match project_scene_point(&s.scene, s.scene.frame, place) {
                    Some((x, y)) => ring.push(to_screen(x, y)),
                    None => {
                        whole = false;
                        break;
                    }
                }
            }
            if let (true, Some((cx, cy))) = (whole, project_scene_point(&s.scene, s.scene.frame, plane.middle)) {
                let centre = to_screen(cx, cy);
                let fill = Color32::from_rgba_unmultiplied(110, 190, 255, if plane.flat { 46 } else { 22 });
                painter.add(Shape::convex_polygon(ring.clone(), fill, Stroke::new(3.0, Color32::from_black_alpha(140))));
                painter.add(Shape::closed_line(ring, Stroke::new(1.4, Color32::from_rgb(130, 200, 255))));
                let pen = Stroke::new(1.4, Color32::from_rgb(130, 200, 255));
                painter.line_segment([centre + egui::vec2(-7.0, 0.0), centre + egui::vec2(7.0, 0.0)], pen);
                painter.line_segment([centre + egui::vec2(0.0, -7.0), centre + egui::vec2(0.0, 7.0)], pen);
            }
        }
    }
    if let Some(p) = s.camsolve.press.as_ref().filter(|p| p.boxing) {
        let area = egui::Rect::from_two_pos(p.start, p.now);
        painter.rect_filled(area, 0.0, Color32::from_white_alpha(24));
        painter.rect_stroke(area, 0.0, Stroke::new(1.0, Color32::from_white_alpha(200)), egui::StrokeKind::Inside);
    }
    let picked = chosen.len();
    let dot = "  \u{B7}  ";
    let hint = if picked == 0 {
        "Camera Solve: click a point to choose it (Shift for more), or drag a box round several".to_string()
    } else {
        format!("{picked} {} chosen{dot}Layer > Motion and Tracking > Camera Solve: Put Empty, Fill, Text or Shadow Catcher at Points{dot}Esc: let go", if picked == 1 { "point" } else { "points" })
    };
    let text = painter.layout_no_wrap(hint, egui::FontId::proportional(11.0), Color32::from_rgb(0xDE, 0xDE, 0xDE));
    let pill = egui::Rect::from_min_size(egui::pos2(plate.left() + 12.0, plate.bottom() - text.size().y - 20.0), egui::vec2(text.size().x + 16.0, text.size().y + 8.0));
    painter.rect_filled(pill, 5.0, Color32::from_rgba_unmultiplied(16, 18, 24, 200));
    painter.galley(pill.min + egui::vec2(8.0, 4.0), text, Color32::from_rgb(0xDE, 0xDE, 0xDE));
}

#[cfg(test)]
mod tests {
    use super::*;
    use wavy_core::camera_solve::{Pose, Spot};

    /// A project with a camera at its default place, holding `points` as
    /// the solve's points, chosen all.
    fn camera_with(points: &[V]) -> State {
        let mut s = State::for_tests();
        let at = edit::add_layer(&mut s.scene, "camera", &Wtf8::default()).expect("a camera");
        let l = Arc::make_mut(&mut s.scene.layers[at]);
        l.extra.insert("cameraPoints", Json::Array(points.iter().map(|p| point(p[0], p[1], p[2], 0.2)).collect()));
        s.chosen = Some(at);
        s.picked = [at].into_iter().collect();
        s.camsolve.chosen_layer = s.scene.layers[at].id.clone();
        s.camsolve.chosen = (0..points.len()).collect();
        s
    }

    fn grid_on_the_main_plane(s: &State) -> Vec<V> {
        let (w, h) = (f64::from(s.scene.width), f64::from(s.scene.height));
        let mut points = Vec::new();
        for i in 0..4 {
            for j in 0..3 {
                points.push([w * (0.3 + 0.13 * f64::from(i)), h * (0.3 + 0.17 * f64::from(j)), 0.0]);
            }
        }
        points
    }

    fn near(a: V, b: V) -> bool {
        (0..3).all(|k| (a[k] - b[k]).abs() < 1e-6)
    }

    #[test]
    fn points_on_a_plane_make_a_plane_and_a_few_make_one_facing_the_camera() {
        let mut s = State::for_tests();
        let points = grid_on_the_main_plane(&s);
        s = camera_with(&points);
        let camera = s.chosen.expect("a camera");
        let plane = solved_plane_of(&s.scene, camera, 0.0, &s.camsolve.chosen).expect("a plane");
        assert!(plane.flat, "twelve points on z = 0 lie on a plane");
        assert!(near(plane.facing, [0.0, 0.0, 1.0]), "{:?}", plane.facing);
        assert!(near(plane.across, [1.0, 0.0, 0.0]), "{:?}", plane.across);
        assert!(near(plane.downward, [0.0, 1.0, 0.0]), "{:?}", plane.downward);
        let (w, h) = (f64::from(s.scene.width), f64::from(s.scene.height));
        assert!((plane.middle[0] - w * 0.495).abs() < 1.0 && plane.middle[2].abs() < 1e-9, "{:?}", plane.middle);
        assert!(plane.reach > 0.0);
        // Two points are no plane: it faces the camera. Points in depth likewise.
        let two = solved_plane_of(&s.scene, camera, 0.0, &[0, 5]).expect("a plane");
        assert!(!two.flat && near(two.facing, [0.0, 0.0, 1.0]));
        assert!(solved_plane_of(&s.scene, camera, 0.0, &[]).is_none());
        assert!(solved_plane_of(&s.scene, camera, 0.0, &[99]).is_none());
        let mut cloud = Vec::new();
        for (x, y, z) in [(0.0, 0.0, 0.0), (1.0, 0.0, 0.0), (0.0, 1.0, 0.0), (1.0, 1.0, 0.0), (0.0, 0.0, 1.0), (1.0, 0.0, 1.0), (0.0, 1.0, 1.0), (1.0, 1.0, 1.0)] {
            cloud.push([100.0 + 200.0 * x, 100.0 + 160.0 * y, 120.0 * z]);
        }
        let mut c = camera_with(&cloud);
        c.camsolve.chosen = (0..8).collect();
        let round = solved_plane_of(&c.scene, c.chosen.expect("a camera"), 0.0, &c.camsolve.chosen).expect("a plane");
        assert!(!round.flat, "a cloud lies on no plane");
        let _ = h;
    }

    #[test]
    fn a_point_is_seen_where_the_camera_puts_it() {
        let s = camera_with(&[[0.0, 0.0, 0.0]]);
        let (w, h) = (f64::from(s.scene.width), f64::from(s.scene.height));
        // The camera stands over the Main's middle: that is where its middle point is seen.
        let (x, y) = project_scene_point(&s.scene, 0.0, [w / 2.0, h / 2.0, 0.0]).expect("seen");
        assert!((x - w / 2.0).abs() < 1e-3 && (y - h / 2.0).abs() < 1e-3, "{x} {y}");
        assert!(project_scene_point(&s.scene, 0.0, [w / 2.0, h / 2.0, -1.0e6]).is_none(), "behind the camera");
    }

    #[test]
    fn a_fill_put_at_points_lies_on_their_plane_and_one_undo_takes_it_away() {
        let probe = State::for_tests();
        let mut s = camera_with(&grid_on_the_main_plane(&probe));
        let before = s.scene.layers.len();
        put_at_points(&mut s, Put::Fill);
        assert_eq!(s.scene.layers.len(), before + 1, "{}", s.status);
        let made = &s.scene.layers[s.chosen.expect("chosen")];
        assert_eq!(made.kind.to_str(), "fill");
        assert!(made.three_d);
        assert_eq!(made.name.to_str(), "Fill at Points");
        assert!(made.p[slot::POSITION_Z].base.abs() < 1e-6, "on the Main's plane");
        assert!(made.p[slot::ROTATION_X].base.abs() < 1e-6 && made.p[slot::ROTATION_Y].base.abs() < 1e-6 && made.p[slot::ROTATION].base.abs() < 1e-6);
        assert!(made.p[slot::SCALE_X].base > 0.0, "sized to the points");
        assert!(s.status.contains("lying on the plane through them"), "{}", s.status);
        s.undo();
        assert_eq!(s.scene.layers.len(), before, "one undo step");
        // An Empty has no size to set.
        put_at_points(&mut s, Put::Empty);
        let empty = &s.scene.layers[s.chosen.expect("chosen")];
        assert_eq!(empty.kind.to_str(), "empty");
        assert_eq!(empty.name.to_str(), "Empty at Points");
    }

    #[test]
    fn a_shadow_catcher_brings_its_light_in_the_same_step() {
        let probe = State::for_tests();
        let mut s = camera_with(&grid_on_the_main_plane(&probe));
        let before = s.scene.layers.len();
        put_at_points(&mut s, Put::ShadowCatcher);
        assert_eq!(s.scene.layers.len(), before + 2, "{}", s.status);
        let made = &s.scene.layers[s.chosen.expect("chosen")];
        assert_eq!(made.name.to_str(), "Shadow Catcher at Points");
        assert!(made.extra.bool_or("shadowsOnly", false) && made.accepts_lights);
        let light = s.scene.layers.iter().find(|l| l.kind == "light").expect("a light");
        assert!(light.light_shadows && light.name.to_str() == "Shadow Catcher Light");
        assert!(light.p[slot::POSITION_Z].base < 0.0, "on the camera's side of the plane");
        assert!(s.status.contains("A Point light above them throws the shadows."), "{}", s.status);
        s.undo();
        assert_eq!(s.scene.layers.len(), before, "the layer and its light go in one undo step");
        // With a light that throws shadows already, none is added.
        let mut l = camera_with(&grid_on_the_main_plane(&probe));
        let lamp = edit::add_layer(&mut l.scene, "light/Point", &Wtf8::default()).expect("a light");
        Arc::make_mut(&mut l.scene.layers[lamp]).light_shadows = true;
        let camera = l.scene.layers.iter().position(|c| c.kind == "camera").expect("a camera");
        l.chosen = Some(camera);
        l.camsolve.chosen_layer = l.scene.layers[camera].id.clone();
        let count = l.scene.layers.len();
        put_at_points(&mut l, Put::ShadowCatcher);
        assert_eq!(l.scene.layers.len(), count + 1, "{}", l.status);
    }

    #[test]
    fn put_at_points_says_what_is_missing() {
        let mut s = State::for_tests();
        put_at_points(&mut s, Put::Fill);
        assert_eq!(s.status, "Select a camera Solve Camera made, and choose some of its points in the viewer.");
        let probe = State::for_tests();
        let mut c = camera_with(&grid_on_the_main_plane(&probe));
        c.camsolve.chosen.clear();
        put_at_points(&mut c, Put::Fill);
        assert_eq!(c.status, "Choose points of the solve in the viewer first: click them (Shift for more), or drag a box round them.");
        assert!(c.history.steps().0 == 0 || c.scene.layers.len() == 1, "nothing was added");
    }

    #[test]
    fn the_points_are_chosen_by_a_click_a_shift_click_and_a_box() {
        let probe = State::for_tests();
        let mut s = camera_with(&grid_on_the_main_plane(&probe));
        s.camsolve.chosen.clear();
        s.viewer.tool = Tool::Select;
        let to_screen = |x: f64, y: f64| Pos2::new(x as f32, y as f32);
        let seen = points_in_main(&s, s.chosen.expect("a camera"));
        let at = |i: usize| {
            let (x, y) = seen[i].expect("seen");
            Pos2::new(x as f32, y as f32)
        };
        let plain = egui::Modifiers::NONE;
        // A click on a point chooses it, a Shift-click adds the next and takes the first away again.
        assert!(press(&mut s, at(4), plain, &to_screen));
        assert_eq!(release(&mut s, &to_screen), None);
        assert_eq!(s.camsolve.chosen, vec![4]);
        assert!(press(&mut s, at(5), egui::Modifiers::SHIFT, &to_screen));
        release(&mut s, &to_screen);
        assert_eq!(s.camsolve.chosen, vec![4, 5]);
        assert!(press(&mut s, at(4), egui::Modifiers::SHIFT, &to_screen));
        release(&mut s, &to_screen);
        assert_eq!(s.camsolve.chosen, vec![5]);
        // A box round the first column of three.
        press(&mut s, at(0) - egui::vec2(20.0, 20.0), plain, &to_screen);
        drag(&mut s, at(2) + egui::vec2(20.0, 20.0));
        assert!(dragging(&s));
        assert_eq!(release(&mut s, &to_screen), None);
        assert_eq!(s.camsolve.chosen, vec![0, 1, 2]);
        // A click beside the points lets them go; again, it asks for the layer under it.
        let empty = Pos2::new(2.0, 2.0);
        press(&mut s, empty, plain, &to_screen);
        assert_eq!(release(&mut s, &to_screen), None);
        assert!(s.camsolve.chosen.is_empty());
        press(&mut s, empty, plain, &to_screen);
        assert_eq!(release(&mut s, &to_screen), Some(empty));
        // Escape lets chosen points go, once.
        s.camsolve.chosen = vec![3];
        assert!(escape(&mut s));
        assert!(!escape(&mut s));
        // Only the Select tool, on the camera, in the Main's own view.
        s.viewer.tool = Tool::Hand;
        assert!(!press(&mut s, at(4), plain, &to_screen));
    }

    // ---- A shot made of points in space ----

    fn lcg(seed: &mut u64) -> f64 {
        *seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        ((*seed >> 33) as f64) / ((1u64 << 31) as f64)
    }

    /// Dots at depths from 4 to 12, seen from a camera that has slid `slide` along x.
    fn dots_world() -> Vec<([f64; 3], f64)> {
        let mut seed = 99u64;
        (0..320)
            .map(|_| {
                let (x, y, z) = (lcg(&mut seed) * 13.0 - 6.5, lcg(&mut seed) * 6.0 - 3.0, 4.0 + lcg(&mut seed) * 8.0);
                let strength = (if lcg(&mut seed) < 0.5 { -1.0 } else { 1.0 }) * (60.0 + 80.0 * lcg(&mut seed));
                ([x, y, z], strength)
            })
            .collect()
    }

    fn dots_picture(world: &[([f64; 3], f64)], w: usize, h: usize, focal: f64, slide: f64) -> Image {
        let mut level = vec![120.0f64; w * h];
        for (p, strength) in world {
            let (u, v) = (w as f64 / 2.0 + focal * (p[0] - slide) / p[2], h as f64 / 2.0 + focal * p[1] / p[2]);
            let (x0, y0) = ((u - 5.0).floor().max(0.0) as usize, (v - 5.0).floor().max(0.0) as usize);
            for y in y0..(v + 6.0).ceil().min(h as f64) as usize {
                for x in x0..(u + 6.0).ceil().min(w as f64) as usize {
                    let d2 = (x as f64 + 0.5 - u).powi(2) + (y as f64 + 0.5 - v).powi(2);
                    level[y * w + x] += strength * (-d2 / (2.0 * 1.6 * 1.6)).exp();
                }
            }
        }
        let mut rgba = vec![255u8; w * h * 4];
        for (i, v) in level.iter().enumerate() {
            let c = v.clamp(0.0, 255.0) as u8;
            rgba[i * 4] = c;
            rgba[i * 4 + 1] = c;
            rgba[i * 4 + 2] = c;
        }
        Image::new(w, h, rgba)
    }

    fn footage_state(frames: i32) -> (State, usize) {
        let mut s = State::for_tests();
        s.scene.width = 640;
        s.scene.height = 360;
        s.scene.frames = frames;
        let li = edit::add_layer(&mut s.scene, "video", &Wtf8::default()).expect("a video layer");
        let l = Arc::make_mut(&mut s.scene.layers[li]);
        l.duration = f64::from(frames);
        l.name = Wtf8::from("Slide");
        s.chosen = Some(li);
        (s, li)
    }

    #[test]
    fn the_checks_before_following_say_what_is_wrong() {
        let (mut s, li) = footage_state(30);
        let form = Form::default();
        let (job, lo) = job_for(&s.scene, li, &form).expect("a job");
        assert_eq!((lo, job.frames.len()), (0, 30));
        assert_eq!((job.wanted, job.angle_of_view), (600, 0.0));
        let known = Form { lens: 1, angle: 50.0, detail: 2 };
        let (job, _) = job_for(&s.scene, li, &known).expect("a job");
        assert_eq!((job.wanted, job.angle_of_view), (1200, 50.0));
        Arc::make_mut(&mut s.scene.layers[li]).three_d = true;
        assert_eq!(job_for(&s.scene, li, &form).err().as_deref(), Some("Solve Camera works on footage laid in 2D, as it was shot."));
        Arc::make_mut(&mut s.scene.layers[li]).three_d = false;
        Arc::make_mut(&mut s.scene.layers[li]).duration = 5.0;
        assert_eq!(job_for(&s.scene, li, &form).err().as_deref(), Some("Solve Camera needs eight frames of the footage or more inside the Main."));
        Arc::make_mut(&mut s.scene.layers[li]).kind = Wtf8::from("image");
        assert_eq!(job_for(&s.scene, li, &form).err().as_deref(), Some("Solve Camera works the camera out from footage: select a video layer."));
        // The dialog opens on a video layer and says why not on anything else.
        let (mut t, _) = footage_state(30);
        open_dialog(&mut t);
        assert!(t.camsolve.form.is_some());
        let mut none = State::for_tests();
        open_dialog(&mut none);
        assert!(none.camsolve.form.is_none());
        assert_eq!(none.status, "Select the footage whose camera to solve: a video layer.");
    }

    #[test]
    fn a_camera_that_slid_past_dots_is_solved_and_laid_in_the_main() {
        let frames = 30;
        let (w, h, focal) = (320usize, 180usize, 280.0);
        let world = dots_world();
        let (mut s, li) = footage_state(frames);
        let (job, lo) = job_for(&s.scene, li, &Form { lens: 1, angle: 2.0 * (w as f64 / 2.0 / focal).atan().to_degrees(), detail: 1 }).expect("a job");
        let run = Run::default();
        let mut next = 0usize;
        solve_through(&job, &run, &mut |_| {
            let picture = dots_picture(&world, w, h, focal, 0.12 * next as f64);
            next += 1;
            Some(picture)
        });
        assert!(run.part.load(Ordering::Relaxed) >= 999);
        let done = run.found.lock().expect("lock").take().expect("it came to something");
        assert_eq!((done.followed, done.picture, done.followed_size), (frames as usize, (w, h), (w, h)));
        let solution = match &done.solved {
            Ok(solution) => solution,
            Err(why) => panic!("not solved: {why}"),
        };
        assert!(solution.solved_frames >= 26, "{} frames solved", solution.solved_frames);
        assert!(solution.error < 1.5, "error {}", solution.error);
        assert!(solution.spots.len() >= 30, "{} points", solution.spots.len());
        let layers_before = s.scene.layers.len();
        let (at, said) = lay_in(&mut s.scene, &Wtf8::default(), li, lo, &done, solution).expect("laid in");
        assert_eq!(s.scene.layers.len(), layers_before + 1);
        assert!(said.starts_with("Solved the camera through "), "{said}");
        let camera = &s.scene.layers[at];
        assert_eq!(camera.kind.to_str(), "camera");
        assert_eq!(camera.name.to_str(), "Slide Camera");
        assert!(camera.p[slot::POSITION_X].keys.keys().len() >= 26, "a key at every solved frame");
        assert!(camera.p[slot::CAMERA_ZOOM].base > 0.0 && camera.lens_focal_length > 0.0);
        let count = points_of(camera).len();
        assert!(count >= 30 && count <= solution.spots.len());
        // The camera looks at the points as the footage did: every point is seen,
        // in the Main, where the solve saw it in the footage's picture.
        let li = at + 1; // the footage moved down one
        let to_main = followed_to_main(&s.scene, li, lo, solution.poses.iter().position(|p| p.solved).expect("a solved frame"), &done).expect("a transform");
        let mut worst = 0.0f64;
        let mut compared = 0;
        for frame in [0usize, 9, 20, 29] {
            let pose: Pose = solution.poses[frame];
            if !pose.solved {
                continue;
            }
            for (k, spot) in solution.spots.iter().enumerate().take(count) {
                let Spot { x, .. } = *spot;
                let p = [0, 1, 2].map(|a| pose.r[a][0] * (x[0] - pose.c[0]) + pose.r[a][1] * (x[1] - pose.c[1]) + pose.r[a][2] * (x[2] - pose.c[2]));
                if p[2] <= 0.1 {
                    continue;
                }
                let want = to_main.map(w as f64 / 2.0 + solution.focal * p[0] / p[2], h as f64 / 2.0 + solution.focal * p[1] / p[2]);
                let at_point = xyz(&points_of(&s.scene.layers[at])[k]);
                let Some(got) = project_scene_point(&s.scene, (lo + frame as i64) as f64, at_point) else { continue };
                worst = worst.max((want.0 - got.0).hypot(want.1 - got.1));
                compared += 1;
            }
        }
        assert!(compared >= 60, "{compared} sightings compared");
        assert!(worst < 1.5, "the camera layer sees a point {worst} px from where the solve did");
    }

    #[test]
    fn a_stop_leaves_nothing_changed_and_a_blank_shot_says_why() {
        let (s, li) = footage_state(30);
        let (job, _) = job_for(&s.scene, li, &Form::default()).expect("a job");
        let run = Run::default();
        run.cancel.store(true, Ordering::Relaxed);
        solve_through(&job, &run, &mut |_| Some(Image::new(64, 36, vec![200u8; 64 * 36 * 4])));
        let done = run.found.lock().expect("lock").take().expect("done");
        assert_eq!(done.solved.err().as_deref(), Some("Solve Camera stopped: nothing changed."));
        let run = Run::default();
        solve_through(&job, &run, &mut |_| None);
        let done = run.found.lock().expect("lock").take().expect("done");
        assert_eq!(done.solved.err().as_deref(), Some("The layer's footage could not be read at this frame."));
        let run = Run::default();
        let mut reads = 0;
        solve_through(&job, &run, &mut |_| {
            reads += 1;
            (reads <= 5).then(|| Image::new(64, 36, vec![200u8; 64 * 36 * 4]))
        });
        let done = run.found.lock().expect("lock").take().expect("done");
        assert_eq!(done.solved.err().as_deref(), Some("Too little of the footage could be read to solve its camera."));
        // A flat picture has no corners to follow.
        let run = Run::default();
        solve_through(&job, &run, &mut |_| Some(Image::new(64, 36, vec![200u8; 64 * 36 * 4])));
        let done = run.found.lock().expect("lock").take().expect("done");
        assert_eq!(done.solved.err().as_deref(), Some("Too few points could be followed through the shot: it needs detail that stays in view."));
    }
}
