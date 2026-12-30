//! The Subject Brush (main.cpp's paintSubjectStroke, subjectCutAt,
//! cutSubjectAtPlayhead, carrySubject, clearSubjectStrokes, removeSubject and
//! fillSubjectMenu; the "subject" tool, Alt+W): strokes painted over the
//! subject of a video or picture layer -- Alt: over what is not it -- cut it
//! out into the layer's Subject mask. For footage the mask's outline is keyed
//! at each frame cut, and Layer > Motion and Tracking > Subject Brush carries the cut on through the
//! frames the way the picture moves (wavy_render::subject does the cutting).
//!
//! The strokes are the layer's own ("subjectStrokes": frame, keep, radius,
//! points in the layer's coordinates), kept with the layer as the C++ version
//! keeps them. Carrying runs on a thread of its own and is merged into the mask
//! as it goes.

use crate::modal::ShowModal as _;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use eframe::egui::{self, Color32, Pos2, Shape, Stroke as Ink};
use wavy_core::project::frame::Frames;
use wavy_core::project::transform::Transform;
use wavy_core::project::{Json, Layer, Object, Wtf8};
use wavy_render::pixelmotion::Image;
use wavy_render::subject::{self, Colours, Mask};
use wavy_render::{featherpts, maskshapes};
use wavy_script::surfacetrack;
use wavy_script::tracking::{has_main_transform, main_transform};

use crate::app::State;
use crate::maskcmds::key_mask_path;
use crate::trace::{shape_points, trace_alpha_smallest};

type Pt = (f64, f64);

fn plural(n: usize) -> &'static str {
    if n == 1 {
        ""
    } else {
        "s"
    }
}

/// The Subject Brush's own state: its width, the stroke being painted, and a
/// carrying under way.
pub struct Subject {
    /// The brush's width, in the Main's pixels.
    pub size: f64,
    pub painting: bool,
    /// Over what is not the subject.
    pub away: bool,
    /// The stroke being painted, in the Main.
    pub draft: Vec<Pt>,
    /// Where its ring is drawn.
    pub pointer: Option<Pos2>,
    pub running: Option<Running>,
}

impl Default for Subject {
    fn default() -> Subject {
        Subject { size: 24.0, painting: false, away: false, draft: Vec::new(), pointer: None, running: None }
    }
}

/// As the program last had its width (QSettings "subject/size").
pub fn size_from_settings() -> f64 {
    let kept = wavy_script::settings::app_get("subject", "size");
    let size = match kept {
        wavy_script::V::Int(i) => f64::from(i),
        wavy_script::V::Num(n) => n,
        wavy_script::V::Str(t) => t.to_string().trim().parse().unwrap_or(24.0),
        _ => 24.0,
    };
    if size.is_finite() {
        size.clamp(2.0, 1000.0)
    } else {
        24.0
    }
}

fn keep_size(size: f64) {
    wavy_script::settings::app_set("subject", "size", &wavy_script::V::from(size.to_string()));
}

// ---- What the layer holds -------------------------------------------------------------------

/// A stroke as the layer holds it: in the layer's own coordinates.
#[derive(Clone, Debug, PartialEq)]
pub struct RawStroke {
    pub keep: bool,
    pub radius: f64,
    pub points: Vec<Pt>,
}

/// The layer's Subject mask, if it has one.
pub fn subject_mask_index(l: &Layer) -> Option<usize> {
    l.masks.iter().position(|m| m.as_object().is_some_and(|o| o.bool_or("subject", false)))
}

/// Whether the Subject mask's outline is keyed at layer frame `t`.
fn keyed_at(l: &Layer, mask: usize, t: i64) -> bool {
    maskshapes::path_curve(l, mask).and_then(|c| l.at(c)).is_some_and(|p| p.keys.keys().iter().any(|k| (k.frame - t as f64).abs() < 0.5))
}

fn strokes_of(l: &Layer) -> &[Json] {
    l.extra.get("subjectStrokes").and_then(Json::as_array).unwrap_or(&[])
}

/// The strokes painted at layer frame `t` (a still picture's whatever the
/// frame), in the layer's own coordinates.
pub fn raw_strokes_at(l: &Layer, t: i64) -> Vec<RawStroke> {
    let still = l.kind == "image";
    let mut out = Vec::new();
    for value in strokes_of(l) {
        let Some(o) = value.as_object() else { continue };
        if !still && o.double_or("frame", 0.0) as i64 != t {
            continue;
        }
        let xy = o.get("points").and_then(Json::as_array).unwrap_or(&[]);
        let points: Vec<Pt> = xy.chunks_exact(2).map(|p| (p[0].to_double(0.0), p[1].to_double(0.0))).collect();
        if !points.is_empty() {
            out.push(RawStroke { keep: o.bool_or("keep", true), radius: o.double_or("radius", 4.0), points });
        }
    }
    out
}

pub(crate) fn determinant(t: &Transform) -> f64 {
    let m = &t.m;
    m[0][0] * (m[2][2] * m[1][1] - m[2][1] * m[1][2]) - m[1][0] * (m[2][2] * m[0][1] - m[2][1] * m[0][2]) + m[2][0] * (m[1][2] * m[0][1] - m[1][1] * m[0][2])
}

/// subjectToPicture: from the layer's coordinates to its picture's pixels.
pub(crate) fn to_picture(l: &Layer, size: (usize, usize)) -> Transform {
    let undo = if has_main_transform(l) { main_transform(l).inverted().map(|m| surfacetrack::matrix_of(&m)) } else { None };
    surfacetrack::to_picture(undo.as_ref(), size)
}

/// subjectStrokesAt: the strokes in the picture's pixels.
pub fn strokes_in_picture(raw: &[RawStroke], to_picture: &Transform) -> Vec<subject::Stroke> {
    let scale = determinant(to_picture).abs().sqrt();
    raw.iter()
        .map(|r| subject::Stroke { keep: r.keep, radius: r.radius * scale, points: r.points.iter().map(|&(x, y)| to_picture.map(x, y)).collect() })
        .collect()
}

/// subjectOutlinePicture: the Subject mask's outline at layer frame `t`
/// filled in the picture's pixels -- what the cut goes on from. None where
/// there is none.
fn outline_picture(l: &Layer, mask: usize, t: i64, size: (usize, usize), to_picture: &Transform) -> Option<Mask> {
    let points = maskshapes::points_at(l, mask, t as f64);
    if points.len() < 3 || size.0 == 0 || size.1 == 0 {
        return None;
    }
    let rings: Vec<Vec<Pt>> = featherpts::contours(&points).into_iter().map(|ring| ring.into_iter().map(|p| to_picture.map(p.0, p.1)).collect()).collect();
    Some(subject::fill_even_odd(&rings, size.0, size.1))
}

/// The outline of a cut as mask points, in the layer's own coordinates
/// (setSubjectOutline's trace). A cut with nothing of the subject gets an
/// outline round nothing, so nothing of the layer shows there.
pub fn outline_points(cut: &Mask, to_picture: &Transform) -> Vec<Json> {
    let (w, h) = (cut.w, cut.h);
    let smallest = 6.0f64.max(w as f64 * h as f64 * 1e-5);
    let traced = trace_alpha_smallest(&cut.v, w, h, smallest);
    let mut points = Vec::new();
    if let (Some(back), false) = (to_picture.inverted(), traced.is_empty()) {
        points = shape_points(&traced, |p| back.map(p.0, p.1));
    }
    if points.is_empty() {
        let corner = (-(w as f64) / 2.0, -(h as f64) / 2.0);
        let node = |at: Pt| {
            let mut o = Object::new();
            o.insert("p", Json::Array(vec![Json::Double(at.0), Json::Double(at.1)]));
            Json::Object(o)
        };
        points = vec![node(corner), node((corner.0 + 0.001, corner.1)), node((corner.0, corner.1 + 0.001))];
    }
    points
}

/// A cut's outline put into the Subject mask at layer frame `t` (a still
/// picture's for every frame): the mask made the first time, its Mask Path
/// keyed for footage. The mask.
fn put_outline(l: &mut Layer, t: i64, points: Vec<Json>) -> usize {
    let still = l.kind == "image";
    let tf = t as f64;
    let mask = match subject_mask_index(l) {
        None => {
            let mut o = Object::new();
            o.insert("name", Json::String(Wtf8::from("Subject")));
            o.insert("subject", Json::Bool(true));
            o.insert("points", Json::Array(points));
            o.insert("closed", Json::Bool(true));
            o.insert("enabled", Json::Bool(true));
            o.insert("mode", Json::String(Wtf8::from("Add")));
            o.insert("inverted", Json::Bool(false));
            o.insert("expansion", Json::Double(0.0));
            o.insert("feather", Json::Double(0.0));
            l.masks.push(Json::Object(o));
            let mask = l.masks.len() - 1;
            if !still {
                key_mask_path(l, mask, tf);
            }
            mask
        }
        Some(mask) => {
            let keyed = maskshapes::path_curve(l, mask).and_then(|c| l.at(c)).is_some_and(|p| !p.keys.keys().is_empty());
            maskshapes::set_points_at(l, mask, tf, points);
            if !still && !keyed {
                key_mask_path(l, mask, tf);
            }
            mask
        }
    };
    l.masks_expanded = true;
    mask
}

// ---- Cutting ---------------------------------------------------------------------------------

fn image_of(pixmap: &tiny_skia::Pixmap) -> Image {
    Image::new(pixmap.width() as usize, pixmap.height() as usize, pixmap.data().to_vec())
}

/// subjectPicture: the picture of layer `li` to cut, at layer frame `t`.
fn picture_of(s: &mut State, li: usize, t: i64) -> Result<Image, String> {
    let l = s.scene.layers[li].clone();
    if l.three_d {
        return Err("The Subject Brush works on 2D layers.".into());
    }
    match l.kind.as_bytes() {
        b"image" => match s.renderer_ready().layer_picture(&l) {
            Some(p) => Ok(image_of(&p)),
            None => Err("The layer's picture could not be read.".into()),
        },
        b"video" => {
            let frames = Frames::new(&s.scene);
            match wavy_render::footage_picture(&l, &frames, li, t as f64, s.scene.fps) {
                Some(p) => Ok(image_of(&p)),
                None => Err("The layer's footage could not be read at this frame.".into()),
            }
        }
        _ => Err("The Subject Brush cuts the subject out of a video or picture layer.".into()),
    }
}

/// subjectCutAt: the cut of layer `li`'s frame `t`, from the strokes painted
/// there and the subject as it is there, or as it is carried there from the
/// frame before (or after) where it was cut.
fn cut_at(s: &mut State, li: usize, t: i64) -> Result<Mask, String> {
    let l = s.scene.layers[li].clone();
    let picture = picture_of(s, li, t)?;
    let size = (picture.w, picture.h);
    let still = l.kind == "image";
    let into = to_picture(&l, size);
    let mask = subject_mask_index(&l);
    let mut carried: Option<Mask> = None;
    if let Some(m) = mask {
        if still || keyed_at(&l, m, t) {
            carried = outline_picture(&l, m, t, size, &into);
        } else {
            for step in [-1i64, 1] {
                let from = t + step;
                if from < 0 || from >= (l.duration - 1e-6).ceil() as i64 || !keyed_at(&l, m, from) {
                    continue;
                }
                let Ok(from_picture) = picture_of(s, li, from) else { continue };
                if (from_picture.w, from_picture.h) != size {
                    continue;
                }
                carried = outline_picture(&l, m, from, size, &into).map(|o| subject::carry(&o, &from_picture, &picture));
                break;
            }
        }
    }
    let strokes = strokes_in_picture(&raw_strokes_at(&l, t), &into);
    if carried.is_none() && strokes.is_empty() {
        return Err("Nothing to cut from here: paint over the subject at this frame, or cut a frame next to it first.".into());
    }
    Ok(subject::cut(&picture, &strokes, carried.as_ref(), None))
}

/// A cut put into layer `li`'s Subject mask at frame `t`.
fn put_cut(s: &mut State, li: usize, t: i64, cut: &Mask) {
    let l = Arc::make_mut(&mut s.scene.layers[li]);
    let points = outline_points(cut, &to_picture(l, (cut.w, cut.h)));
    put_outline(l, t, points);
}

fn chosen(s: &State) -> Option<usize> {
    s.chosen.filter(|&i| i < s.scene.layers.len())
}

/// cutSubjectAtPlayhead.
pub fn cut_at_playhead(s: &mut State) -> bool {
    let Some(li) = chosen(s) else {
        s.status = "Select the video or picture layer whose subject to cut.".into();
        return false;
    };
    let t = (s.scene.frame - s.scene.layers[li].start).round() as i64;
    match cut_at(s, li, t) {
        Err(why) => {
            s.status = why;
            false
        }
        Ok(cut) => {
            s.history.checkpoint(&s.scene);
            put_cut(s, li, t, &cut);
            s.mark();
            true
        }
    }
}

/// addSubjectStroke: a stroke put on layer `li` at layer frame `t` (in the
/// layer's own coordinates), and the frame cut again with it.
fn add_stroke(s: &mut State, li: usize, t: i64, keep: bool, radius: f64, points: &[Pt]) -> bool {
    if li >= s.scene.layers.len() || points.is_empty() {
        return false;
    }
    let l = &s.scene.layers[li];
    let why = if t < 0 || t >= (l.duration - 1e-6).ceil() as i64 {
        Some("Put the playhead on the layer to paint its subject.".to_string())
    } else if l.locked {
        Some("The layer is locked.".to_string())
    } else {
        picture_of(s, li, t).err()
    };
    if let Some(why) = why {
        s.status = why;
        return false;
    }
    s.history.checkpoint(&s.scene);
    let mut stroke = Object::new();
    stroke.insert("frame", Json::Integer(t));
    stroke.insert("keep", Json::Bool(keep));
    stroke.insert("radius", Json::Double(radius.max(0.5)));
    stroke.insert("points", Json::Array(points.iter().flat_map(|&(x, y)| [Json::Double(x), Json::Double(y)]).collect()));
    {
        let l = Arc::make_mut(&mut s.scene.layers[li]);
        let mut all = strokes_of(l).to_vec();
        all.push(Json::Object(stroke));
        l.extra.insert("subjectStrokes", Json::Array(all));
    }
    if let Ok(cut) = cut_at(s, li, t) {
        put_cut(s, li, t, &cut);
    }
    s.mark();
    true
}

/// paintSubjectStroke: a stroke painted in the Main on the chosen layer.
pub fn paint_stroke(s: &mut State, stroke: &[Pt], keep: bool) -> bool {
    let Some(li) = chosen(s) else { return false };
    if stroke.is_empty() {
        return false;
    }
    let frames = Frames::new(&s.scene);
    let Some(to_layer) = frames.world_transform(li, s.scene.frame).inverted() else { return false };
    let points: Vec<Pt> = stroke.iter().map(|&(x, y)| to_layer.map(x, y)).collect();
    // As wide in the Main as the brush says, whatever the layer's scale.
    let radius = s.subject.size / 2.0 * determinant(&to_layer).abs().sqrt();
    let t = (s.scene.frame - s.scene.layers[li].start).round() as i64;
    if !add_stroke(s, li, t, keep, radius, &points) {
        return false;
    }
    s.status = if keep {
        "Cut out at this frame. Alt+paint over what is not the subject; Layer > Motion and Tracking > Subject Brush carries it on through the footage.".into()
    } else {
        "Taken out of the subject at this frame.".into()
    };
    true
}

/// clearSubjectStrokes: the strokes painted at this frame taken off (the cut
/// stays as it is). How many.
pub fn clear_strokes(s: &mut State) -> usize {
    let Some(li) = chosen(s) else { return 0 };
    let l = &s.scene.layers[li];
    let t = (s.scene.frame - l.start).round() as i64;
    let still = l.kind == "image";
    let (mut kept, mut gone) = (Vec::new(), 0usize);
    for value in strokes_of(l) {
        if still || value.as_object().is_some_and(|o| o.double_or("frame", 0.0) as i64 == t) {
            gone += 1;
        } else {
            kept.push(value.clone());
        }
    }
    if gone == 0 {
        s.status = "No Subject Brush strokes at this frame.".into();
        return 0;
    }
    s.history.checkpoint(&s.scene);
    let l = Arc::make_mut(&mut s.scene.layers[li]);
    if kept.is_empty() {
        l.extra.remove("subjectStrokes");
    } else {
        l.extra.insert("subjectStrokes", Json::Array(kept));
    }
    s.mark();
    s.status = format!("Took {gone} stroke{} off; the cut stays as it is.", plural(gone));
    gone
}

/// removeSubject: the Subject mask and every stroke taken off the layer.
pub fn remove_subject(s: &mut State) -> bool {
    let Some(li) = chosen(s) else { return false };
    let l = &s.scene.layers[li];
    let mask = subject_mask_index(l);
    if mask.is_none() && strokes_of(l).is_empty() {
        s.status = "The layer has no subject cut out.".into();
        return false;
    }
    s.history.checkpoint(&s.scene);
    let id = s.scene.layers[li].id.clone();
    let l = Arc::make_mut(&mut s.scene.layers[li]);
    if let Some(m) = mask {
        wavy_core::edit::remove_layer_mask(l, m);
    }
    l.extra.remove("subjectStrokes");
    if s.masks.selected.as_ref().is_some_and(|(layer, _)| *layer == id) {
        s.masks.selected = None;
    }
    s.mark();
    s.status = "The subject and its strokes are taken off the layer.".into();
    true
}

// ---- Carrying the subject on through the footage -----------------------------------------------

/// What a carry goes over: each frame, its footage time and its strokes, and
/// the subject to start from.
pub struct CarryJob {
    pub path: String,
    pub blend: i32,
    /// The layer frame and footage time of each picture, the one cut first.
    pub frames: Vec<(i64, i64)>,
    /// Each of those frames' strokes, in the layer's coordinates.
    pub strokes: Vec<Vec<RawStroke>>,
    /// The Subject mask's outline at the first frame, as polygons in the
    /// layer's coordinates.
    pub outline: Option<Vec<Vec<Pt>>>,
    pub undo_main: Option<[[f64; 3]; 3]>,
}

#[derive(Default)]
pub struct CarryFound {
    /// Each frame cut, and its outline as mask points.
    pub cuts: Vec<(i64, Vec<Json>)>,
    pub error: String,
}

#[derive(Default)]
pub struct CarryRun {
    pub cancel: AtomicBool,
    pub done: AtomicBool,
    pub found: Mutex<CarryFound>,
}

/// The run itself, whoever gives the pictures: `read` is handed a footage
/// time and gives that picture.
pub fn carry_through(job: &CarryJob, run: &CarryRun, read: &mut dyn FnMut(i64) -> Option<Image>) {
    let say = |why: &str| run.found.lock().unwrap_or_else(|e| e.into_inner()).error = why.to_string();
    let Some(&(_, first_time)) = job.frames.first() else { return };
    let Some(first) = read(first_time) else {
        say("The layer's footage could not be read at this frame.");
        return;
    };
    let size = (first.w, first.h);
    let into = surfacetrack::to_picture(job.undo_main.as_ref(), size);
    let mut before = match &job.outline {
        Some(rings) => {
            let rings: Vec<Vec<Pt>> = rings.iter().map(|r| r.iter().map(|&(x, y)| into.map(x, y)).collect()).collect();
            subject::fill_even_odd(&rings, size.0, size.1)
        }
        None => Mask::default(),
    };
    let mut picture = first;
    let mut colours = Colours::default();
    for (i, &(t, time)) in job.frames.iter().enumerate().skip(1) {
        if run.cancel.load(Ordering::Relaxed) {
            break;
        }
        let Some(next) = read(time) else { break };
        if (next.w, next.h) != size {
            break;
        }
        let carried = subject::carry(&before, &picture, &next);
        let strokes = strokes_in_picture(job.strokes.get(i).map_or(&[][..], |v| &v[..]), &into);
        let now = subject::cut(&next, &strokes, Some(&carried), Some(&mut colours));
        let points = outline_points(&now, &into);
        run.found.lock().unwrap_or_else(|e| e.into_inner()).cuts.push((t, points));
        picture = next;
        before = now;
    }
}

pub struct Running {
    pub run: Arc<CarryRun>,
    pub layer: Wtf8,
    pub forward: bool,
    pub total: usize,
    pub merged: usize,
}

#[cfg(any(windows, target_vendor = "apple", target_os = "android"))]
fn start(job: CarryJob) -> Arc<CarryRun> {
    let run = Arc::new(CarryRun::default());
    let running = run.clone();
    std::thread::spawn(move || {
        match wavy_media::native::Media::new() {
            Ok(mut media) => {
                carry_through(&job, &running, &mut |time| match wavy_media::footage::footage_frame(&mut media, &job.path, time, job.blend) {
                    Ok((picture, _, _)) if !picture.is_null() => Some(Image::new(picture.width as usize, picture.height as usize, picture.to_rgba())),
                    _ => None,
                });
            }
            Err(e) => running.found.lock().unwrap_or_else(|x| x.into_inner()).error = format!("{e:?}"),
        }
        running.done.store(true, Ordering::Release);
    });
    run
}

#[cfg(not(any(windows, target_vendor = "apple", target_os = "android")))]
fn start(job: CarryJob) -> Arc<CarryRun> {
    let run = Arc::new(CarryRun::default());
    let _ = job;
    run.found.lock().unwrap_or_else(|e| e.into_inner()).error = "The Subject Brush carries footage on Windows and macOS only.".into();
    run.done.store(true, Ordering::Release);
    run
}

/// carrySubjectCommand: the subject at the playhead carried on, frame by
/// frame, to the end of the layer (forward) or its start (back).
pub fn carry_command(s: &mut State, direction: i64) {
    if s.subject.running.is_some() {
        s.status = "The subject is being carried on already.".into();
        return;
    }
    let Some(li) = chosen(s) else {
        s.status = "Select a video layer to carry its subject on.".into();
        return;
    };
    let l = s.scene.layers[li].clone();
    if l.kind == "image" {
        s.status = "A still picture's subject is the same at every frame: there is nothing to carry on.".into();
        return;
    }
    if l.kind != "video" {
        s.status = "Select a video layer to carry its subject on.".into();
        return;
    }
    if l.three_d {
        s.status = "The Subject Brush works on 2D layers.".into();
        return;
    }
    let mask = subject_mask_index(&l);
    let t0 = (s.scene.frame - l.start).round() as i64;
    let lo = ((-l.start - 1e-6).ceil() as i64).max(0);
    let hi = ((l.duration - 1e-6).ceil() as i64 - 1).min((f64::from(s.scene.frames) - 1.0 - l.start + 1e-6).floor() as i64);
    if t0 < lo || t0 > hi {
        s.status = "Put the playhead on the layer, at a frame its subject is cut.".into();
        return;
    }
    let Some(mask) = mask.filter(|&m| keyed_at(&l, m, t0)) else {
        s.status = "Cut the subject at the playhead first: paint over it with the Subject Brush (Alt+W).".into();
        return;
    };
    let end = if direction > 0 { hi } else { lo };
    let total = (end - t0).unsigned_abs() as usize;
    if total == 0 {
        s.status = if direction > 0 { "The playhead is at the layer's last frame." } else { "The playhead is at the layer's first frame." }.into();
        return;
    }
    let frames_of_scene = Frames::new(&s.scene);
    let mut frames = Vec::new();
    let mut strokes = Vec::new();
    let mut t = t0;
    loop {
        frames.push((t, wavy_media::footage::layer_footage_time(&l, &frames_of_scene, li, t as f64, s.scene.fps)));
        strokes.push(raw_strokes_at(&l, t));
        if t == end {
            break;
        }
        t += direction;
    }
    let points = maskshapes::points_at(&l, mask, t0 as f64);
    let outline = (points.len() >= 3).then(|| featherpts::contours(&points));
    let undo_main = if has_main_transform(&l) { main_transform(&l).inverted().map(|m| surfacetrack::matrix_of(&m)) } else { None };
    let job = CarryJob { path: wavy_render::footage_source(&l), blend: l.frame_blend, frames, strokes, outline, undo_main };
    s.subject.running = Some(Running { run: start(job), layer: l.id.clone(), forward: direction > 0, total, merged: 0 });
    s.status = "Carrying the subject\u{2026}".into();
}

pub fn carry_forward(s: &mut State) {
    carry_command(s, 1);
}

pub fn carry_backward(s: &mut State) {
    carry_command(s, -1);
}

/// What the carrying has found merged into the mask, and how it ended said
/// once it has. Called every frame of the program.
pub fn poll(ctx: &egui::Context, s: &mut State) {
    let Some(r) = s.subject.running.as_mut() else { return };
    let (fresh, error, done) = {
        let found = r.run.found.lock().unwrap_or_else(|e| e.into_inner());
        (found.cuts.iter().skip(r.merged).cloned().collect::<Vec<_>>(), found.error.clone(), r.run.done.load(Ordering::Acquire))
    };
    let (layer, total, forward, first) = (r.layer.clone(), r.total, r.forward, r.merged == 0);
    r.merged += fresh.len();
    let merged = r.merged;
    let Some(li) = s.scene.layers.iter().position(|l| l.id == layer) else {
        // The layer went (deleted, undone): nothing left to carry into.
        r.run.cancel.store(true, Ordering::Relaxed);
        if done {
            s.subject.running = None;
        }
        return;
    };
    if !fresh.is_empty() {
        if first {
            s.history.checkpoint(&s.scene);
        }
        let l = Arc::make_mut(&mut s.scene.layers[li]);
        for (t, points) in fresh {
            put_outline(l, t, points);
        }
        s.mark();
    }
    if done {
        s.subject.running = None;
        s.status = if !error.is_empty() && merged == 0 {
            error
        } else if merged == total {
            format!("Carried the subject {} through {merged} frame{}.", if forward { "forward" } else { "back" }, plural(merged))
        } else {
            format!("Carried the subject through {merged} of {total} frames.")
        };
    } else {
        ctx.request_repaint_after(Duration::from_millis(60));
    }
}

/// The progress window and its Stop.
pub fn window(ctx: &egui::Context, s: &mut State) {
    let Some(r) = s.subject.running.as_ref() else { return };
    let (merged, total, run) = (r.merged, r.total, r.run.clone());
    let mut stop = false;
    egui::Window::new("Subject Brush").collapsible(false).resizable(false).show_modal(ctx, |ui| {
        ui.label("Carrying the subject\u{2026}");
        ui.add(egui::ProgressBar::new(merged as f32 / total.max(1) as f32).desired_width(260.0).text(format!("{merged} of {total}")));
        if ui.button("Stop").clicked() {
            stop = true;
        }
    });
    if stop {
        run.cancel.store(true, Ordering::Relaxed);
    }
}

// ---- The tool in the viewer ---------------------------------------------------------------------

/// The Subject Brush tool's tip.
pub const TIP: &str = "Subject Brush Tool \u{B7} Alt+W \u{B7} Paint over the subject of a video or picture layer to cut it out into its Subject mask; Alt+paint over what is not it \u{B7} right-click to carry it through the frames";

/// Pressed with the Subject Brush: a stroke starts on the chosen layer.
pub fn press(s: &mut State, at: Pt, alt: bool) {
    finish(s);
    let Some(li) = chosen(s).filter(|&i| matches!(s.scene.layers[i].kind.as_bytes(), b"video" | b"image")) else {
        s.status = "The Subject Brush cuts the subject out of the selected video or picture layer: select one first.".into();
        return;
    };
    let l = &s.scene.layers[li];
    let t = s.scene.frame - l.start;
    if t < 0.0 || t >= l.duration {
        s.status = "Put the playhead on the layer to paint its subject.".into();
        return;
    }
    s.subject.draft = vec![at];
    s.subject.away = alt;
    s.subject.painting = true;
}

/// The pointer moved with the button held: a point each pixel and a half it
/// moves on screen. `screen_scale` is screen pixels to a Main pixel.
pub fn drag(s: &mut State, at: Pt, screen_scale: f64) {
    if !s.subject.painting {
        return;
    }
    let far = s.subject.draft.last().is_none_or(|&(x, y)| (at.0 - x).hypot(at.1 - y) * screen_scale >= 1.5);
    if far {
        s.subject.draft.push(at);
    }
}

/// Let go: the stroke goes on the layer, and its frame is cut again.
pub fn finish(s: &mut State) {
    if !s.subject.painting {
        return;
    }
    s.subject.painting = false;
    let stroke = std::mem::take(&mut s.subject.draft);
    paint_stroke(s, &stroke, !s.subject.away);
}

const KEEP_INK: Color32 = Color32::from_rgb(60, 220, 90);
const AWAY_INK: Color32 = Color32::from_rgb(235, 60, 60);

fn with_alpha(c: Color32, a: u8) -> Color32 {
    Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), a)
}

/// A polyline as wide as `width`, its ends round.
fn thick_line(painter: &egui::Painter, points: Vec<Pos2>, width: f32, ink: Color32) {
    match points.len() {
        0 => {}
        1 => {
            painter.circle_filled(points[0], width / 2.0, ink);
        }
        _ => {
            let (a, b) = (points[0], points[points.len() - 1]);
            painter.add(Shape::line(points, Ink::new(width, ink)));
            painter.circle_filled(a, width / 2.0, ink);
            painter.circle_filled(b, width / 2.0, ink);
        }
    }
}

/// The strokes painted at this frame (green over the subject, red over what is
/// not it), the one being painted, and the brush's ring.
pub fn draw(painter: &egui::Painter, s: &State, to_screen: &dyn Fn(f64, f64) -> Pos2) {
    if s.viewer.tool != crate::preview::Tool::Subject {
        return;
    }
    let screen_scale = f64::from(to_screen(1.0, 0.0).x - to_screen(0.0, 0.0).x);
    if let Some(li) = chosen(s) {
        let l = &s.scene.layers[li];
        if !strokes_of(l).is_empty() {
            let t = (s.scene.frame - l.start).round() as i64;
            let world = Frames::new(&s.scene).world_transform(li, s.scene.frame);
            let layer_scale = determinant(&world).abs().sqrt() * screen_scale;
            for r in raw_strokes_at(l, t) {
                let line: Vec<Pos2> = r.points.iter().map(|&(x, y)| {
                    let m = world.map(x, y);
                    to_screen(m.0, m.1)
                }).collect();
                let ink = with_alpha(if r.keep { KEEP_INK } else { AWAY_INK }, 90);
                thick_line(painter, line, (2.0 * r.radius * layer_scale).max(1.5) as f32, ink);
            }
        }
    }
    let sub = &s.subject;
    if sub.painting && !sub.draft.is_empty() {
        let line: Vec<Pos2> = sub.draft.iter().map(|&(x, y)| to_screen(x, y)).collect();
        let ink = with_alpha(if sub.away { AWAY_INK } else { KEEP_INK }, 160);
        thick_line(painter, line, (sub.size * screen_scale).max(1.5) as f32, ink);
    }
    if let Some(at) = sub.pointer {
        let r = (sub.size * screen_scale / 2.0).max(3.0) as f32;
        let away = if sub.painting { sub.away } else { painter.ctx().input(|i| i.modifiers.alt) };
        let ink = if away { AWAY_INK } else { KEEP_INK };
        for pass in 0..2 {
            let pen = if pass == 0 { Ink::new(3.0, Color32::from_black_alpha(150)) } else { Ink::new(1.4, ink) };
            painter.circle_stroke(at, r, pen);
            painter.line_segment([at - egui::vec2(3.0, 0.0), at + egui::vec2(3.0, 0.0)], pen);
            if !away {
                painter.line_segment([at - egui::vec2(0.0, 3.0), at + egui::vec2(0.0, 3.0)], pen);
            }
        }
    }
}

/// The Subject Brush's menu (its button's right-click and the viewer's): its
/// size, and what is done with what it cut.
pub fn menu(ui: &mut egui::Ui, s: &mut State, with_size: bool) {
    if with_size {
        let mut size = s.subject.size;
        ui.horizontal(|ui| {
            ui.label("Size");
            ui.add(egui::DragValue::new(&mut size).range(2.0..=1000.0).suffix(" px").speed(0.5));
        });
        if size != s.subject.size && size.is_finite() {
            s.subject.size = size.clamp(2.0, 1000.0);
            keep_size(s.subject.size);
        }
        ui.separator();
    }
    let entries: [(&str, fn(&mut State)); 3] = [("Cut Subject at Playhead", |s| {
        cut_at_playhead(s);
    }), ("Carry Subject Forward", carry_forward), ("Carry Subject Backward", carry_backward)];
    for (name, run) in entries {
        if ui.button(name).clicked() {
            run(s);
            ui.close();
        }
    }
    ui.separator();
    if ui.button("Clear Strokes at Playhead").clicked() {
        clear_strokes(s);
        ui.close();
    }
    if ui.button("Remove Subject").clicked() {
        remove_subject(s);
        ui.close();
    }
}

#[cfg(test)]
/// A picture of a red disc on a green-grey ground with a little texture.
pub(crate) fn disc_rgba(w: usize, h: usize, cx: f64, cy: f64, r: f64) -> Vec<u8> {
    let mut rgba = vec![0u8; w * h * 4];
    for y in 0..h {
        for x in 0..w {
            let inside = ((x as f64 + 0.5 - cx).powi(2) + (y as f64 + 0.5 - cy).powi(2)).sqrt() < r;
            let n = (((x * 7 + y * 13) % 11) as f64 - 5.0) * 1.5;
            let (red, green, blue) = if inside { (200.0 + n, 40.0 + n, 40.0 + n) } else { (60.0 + n, 120.0 + n, 90.0 + n) };
            let o = (y * w + x) * 4;
            rgba[o] = red as u8;
            rgba[o + 1] = green as u8;
            rgba[o + 2] = blue as u8;
            rgba[o + 3] = 255;
        }
    }
    rgba
}

/// A project with one picture layer (a 160 x 120 disc) in the middle of a Main the same size.
#[cfg(test)]
pub(crate) fn still_state() -> State {
    let mut l = Layer::default();
    l.id = Wtf8::from("subject-probe");
    l.name = Wtf8::from("Disc");
    l.kind = Wtf8::from("image");
    l.picture = wavy_core::project::Picture::Data(crate::import::png_data_url(&disc_rgba(160, 120, 80.0, 60.0, 30.0), 160, 120).expect("a picture"));
    l.duration = 60.0;
    l.p[0].base = 80.0;
    l.p[1].base = 60.0;
    let mut s = State::for_tests();
    s.scene.width = 160;
    s.scene.height = 120;
    s.scene.frames = 60;
    s.scene.frame = 0.0;
    s.scene.layers = vec![Arc::new(l)];
    s.chosen = Some(0);
    s.picked.insert(0);
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    fn subject_points(s: &State) -> Vec<Pt> {
        let l = &s.scene.layers[0];
        let m = subject_mask_index(l).expect("a Subject mask");
        let world_free = maskshapes::points_at(l, m, 0.0);
        featherpts::contours(&world_free).into_iter().flatten().collect()
    }

    #[test]
    fn a_stroke_over_a_picture_cuts_its_subject_into_a_mask_and_undoes_in_one_step() {
        let mut s = still_state();
        let before = s.history.steps().0;
        // Over the middle of the disc, in the Main's pixels (the layer sits at the Main's middle, its picture as big as it).
        assert!(paint_stroke(&mut s, &[(70.0, 60.0), (90.0, 60.0)], true), "{}", s.status);
        assert_eq!(s.history.steps().0, before + 1);
        let l = &s.scene.layers[0];
        let m = subject_mask_index(l).expect("a Subject mask");
        let mask = l.masks[m].as_object().expect("a mask");
        assert!(mask.bool_or("subject", false) && mask.bool_or("closed", false) && mask.text("name").to_string() == "Subject");
        assert_eq!(strokes_of(l).len(), 1);
        // The outline is round the disc: every point about 30 from its middle (picture middle 0, 0 in the layer).
        let ring = subject_points(&s);
        assert!(ring.len() > 8);
        for p in &ring {
            let d = p.0.hypot(p.1);
            assert!((d - 30.0).abs() < 3.5, "{p:?} is {d} from the middle");
        }
        // A stroke over the ground with Alt is kept as one over the rest; another step.
        assert!(paint_stroke(&mut s, &[(10.0, 10.0), (30.0, 12.0)], false));
        assert_eq!(strokes_of(&s.scene.layers[0]).len(), 2);
        assert_eq!(strokes_of(&s.scene.layers[0])[1].as_object().map(|o| o.bool_or("keep", true)), Some(false));
        assert_eq!(s.history.steps().0, before + 2);
        s.undo();
        assert_eq!(strokes_of(&s.scene.layers[0]).len(), 1);
        s.undo();
        assert!(strokes_of(&s.scene.layers[0]).is_empty() && subject_mask_index(&s.scene.layers[0]).is_none());
    }

    #[test]
    fn strokes_are_cleared_and_the_subject_taken_off() {
        let mut s = still_state();
        assert_eq!(clear_strokes(&mut s), 0);
        assert_eq!(s.status, "No Subject Brush strokes at this frame.");
        assert!(!remove_subject(&mut s));
        assert_eq!(s.status, "The layer has no subject cut out.");
        assert!(paint_stroke(&mut s, &[(70.0, 60.0), (90.0, 60.0)], true));
        assert_eq!(clear_strokes(&mut s), 1);
        assert_eq!(s.status, "Took 1 stroke off; the cut stays as it is.");
        assert!(strokes_of(&s.scene.layers[0]).is_empty() && subject_mask_index(&s.scene.layers[0]).is_some());
        // With the stroke gone, Cut Subject at Playhead goes on from the mask as it is.
        assert!(cut_at_playhead(&mut s), "{}", s.status);
        assert!(remove_subject(&mut s));
        assert!(subject_mask_index(&s.scene.layers[0]).is_none() && s.scene.layers[0].masks.is_empty());
        assert!(!cut_at_playhead(&mut s));
        assert_eq!(s.status, "Nothing to cut from here: paint over the subject at this frame, or cut a frame next to it first.");
    }

    #[test]
    fn the_brush_says_what_is_wrong_before_it_paints() {
        let mut s = still_state();
        s.chosen = None;
        press(&mut s, (80.0, 60.0), false);
        assert!(!s.subject.painting);
        assert_eq!(s.status, "The Subject Brush cuts the subject out of the selected video or picture layer: select one first.");
        s.chosen = Some(0);
        s.scene.frame = 70.0;
        press(&mut s, (80.0, 60.0), false);
        assert!(!s.subject.painting);
        assert_eq!(s.status, "Put the playhead on the layer to paint its subject.");
        s.scene.frame = 0.0;
        press(&mut s, (80.0, 60.0), true);
        assert!(s.subject.painting && s.subject.away);
        // A point each pixel and a half it moves on screen; a smaller move is left out.
        drag(&mut s, (80.4, 60.0), 1.0);
        drag(&mut s, (82.0, 60.0), 1.0);
        assert_eq!(s.subject.draft.len(), 2);
        finish(&mut s);
        assert!(!s.subject.painting && s.subject.draft.is_empty());
        assert_eq!(strokes_of(&s.scene.layers[0]).len(), 1);
        // A locked layer is not painted.
        let mut s = still_state();
        Arc::make_mut(&mut s.scene.layers[0]).locked = true;
        assert!(!paint_stroke(&mut s, &[(70.0, 60.0)], true));
        assert_eq!(s.status, "The layer is locked.");
        // Carrying: a picture's subject is the same at every frame.
        let mut s = still_state();
        carry_command(&mut s, 1);
        assert_eq!(s.status, "A still picture's subject is the same at every frame: there is nothing to carry on.");
        s.chosen = None;
        carry_command(&mut s, 1);
        assert_eq!(s.status, "Select a video layer to carry its subject on.");
    }

    #[test]
    fn a_video_layer_wants_its_subject_cut_before_it_is_carried() {
        let mut s = still_state();
        Arc::make_mut(&mut s.scene.layers[0]).kind = Wtf8::from("video");
        carry_command(&mut s, 1);
        assert_eq!(s.status, "Cut the subject at the playhead first: paint over it with the Subject Brush (Alt+W).");
        s.scene.frame = 59.0;
        carry_command(&mut s, 1);
        assert_eq!(s.status, "Cut the subject at the playhead first: paint over it with the Subject Brush (Alt+W).");
    }

    #[test]
    fn the_cut_is_carried_through_the_frames_a_run_goes_over() {
        // The disc moves 3 pixels right each frame; the outline at the first frame is round it.
        let (w, h) = (160usize, 120usize);
        let at = |t: i64| disc_rgba(w, h, 60.0 + 3.0 * t as f64, 60.0, 26.0);
        let ring: Vec<Pt> = (0..48).map(|k| {
            let a = k as f64 / 48.0 * std::f64::consts::TAU;
            (60.0 - 80.0 + 26.0 * a.cos(), 26.0 * a.sin())
        }).collect();
        let job = CarryJob {
            path: String::new(),
            blend: 0,
            frames: (0..5).map(|t| (t, t)).collect(),
            strokes: vec![Vec::new(); 5],
            outline: Some(vec![ring]),
            undo_main: None,
        };
        let run = CarryRun::default();
        carry_through(&job, &run, &mut |time| Some(Image::new(w, h, at(time))));
        let found = run.found.lock().expect("found");
        assert!(found.error.is_empty(), "{}", found.error);
        assert_eq!(found.cuts.len(), 4);
        for (i, (t, points)) in found.cuts.iter().enumerate() {
            assert_eq!(*t, i as i64 + 1);
            let flat: Vec<Pt> = featherpts::contours(points).into_iter().flatten().collect();
            assert!(flat.len() > 8);
            // About the disc's middle at that frame (layer coordinates: the picture's middle is 0, 0).
            let (mx, my) = (flat.iter().map(|p| p.0).sum::<f64>() / flat.len() as f64, flat.iter().map(|p| p.1).sum::<f64>() / flat.len() as f64);
            let want = 60.0 + 3.0 * *t as f64 - 80.0;
            assert!((mx - want).abs() < 3.0 && my.abs() < 3.0, "frame {t}: the middle is {mx}, {my} where {want}, 0 was wanted");
        }
        drop(found);
        // Stopped, it goes no further; footage that cannot be read ends it.
        let stopped = CarryRun::default();
        stopped.cancel.store(true, Ordering::Relaxed);
        carry_through(&job, &stopped, &mut |time| Some(Image::new(w, h, at(time))));
        assert!(stopped.found.lock().expect("found").cuts.is_empty());
        let unreadable = CarryRun::default();
        carry_through(&job, &unreadable, &mut |_| None);
        assert_eq!(unreadable.found.lock().expect("found").error, "The layer's footage could not be read at this frame.");
    }
}
