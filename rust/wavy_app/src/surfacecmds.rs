//! Layer > Motion and Tracking > Surface Track (main.cpp's trackSurfaceCommand, pinLayerToSurface,
//! moveLayerWithSurface and holdSurfaceStill): a mask drawn round a flat
//! surface in footage -- a screen, a sign, a wall -- followed through the frames
//! as a whole, its turn and perspective with it, its Mask Path keyed at each;
//! then another layer pinned onto it, carried with it, or the footage itself
//! held still on it, each through Corner Pin keyed at every tracked frame.
//!
//! The following runs on a thread of its own (wavy_script::surfacetrack, the
//! tracker wavy_core::surface) and is merged into the mask as it goes.

use crate::modal::ShowModal as _;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Duration;

use eframe::egui::{self, RichText};
use wavy_core::edit::{TrackPoint, TrackSample};
use wavy_core::project::frame::Frames;
use wavy_core::project::transform::Transform;
use wavy_core::project::{Json, Layer, Object, Scene, Wtf8};
use wavy_core::surface::fit_perspective;
use wavy_render::{featherpts, maskshapes, packs};
use wavy_script::surfacetrack::{self, SurfaceJob, SurfaceRun};
use wavy_script::tracking::{composition_point, has_main_transform, main_transform};

use crate::app::State;
use crate::theme;

type Pt = (f64, f64);

/// The effect Pin Layer to Surface and its kin work through.
const CORNER_PIN: &str = "cornerPin";
const CORNERS: [&str; 4] = ["upperLeft", "upperRight", "lowerLeft", "lowerRight"];

fn plural(n: usize) -> &'static str {
    if n == 1 {
        ""
    } else {
        "s"
    }
}

fn frames_said(n: usize) -> String {
    format!("{n} frame{}", plural(n))
}

/// A run of Surface Track on the layer, merged as it goes.
struct Running {
    run: Arc<SurfaceRun>,
    layer: Wtf8,
    mask: usize,
    forward: bool,
    /// The layer frame it began at.
    from: i64,
    /// How many frames it was asked to go through.
    total: usize,
    merged: usize,
    /// The outline it began from, and how far Track Mask had moved the mask there.
    points: Vec<Json>,
    offset: Pt,
    undo_main: Option<[[f64; 3]; 3]>,
    kept: bool,
}

/// What Pin Layer to Surface and Move Layer with Surface are asking: which layer.
pub struct Choose {
    pin: bool,
    layer: Wtf8,
    mask: usize,
    /// The layers to choose from (ids) and the one chosen.
    listed: Vec<Wtf8>,
    at: usize,
}

#[derive(Default)]
pub struct Surface {
    running: Option<Running>,
    pub choose: Option<Choose>,
}

impl Surface {
    pub fn busy(&self) -> bool {
        self.running.is_some()
    }
}

// ---- The mask and its outline ---------------------------------------------------------------

/// surfaceMaskOf: the mask Surface Track goes by: the one selected on the
/// layer, else its only mask (the Subject Brush's left aside).
fn mask_of(s: &State, li: Option<usize>) -> Result<usize, String> {
    let Some(li) = li.filter(|&i| i < s.scene.layers.len()) else { return Err("Select the video layer with the surface to track.".into()) };
    if let Some(m) = crate::maskedit::chosen_mask(s, li) {
        return Ok(m);
    }
    let l = &s.scene.layers[li];
    let found: Vec<usize> = (0..l.masks.len()).filter(|&m| !l.masks[m].as_object().is_some_and(|o| o.bool_or("subject", false))).collect();
    match found.len() {
        1 => Ok(found[0]),
        0 => Err("Draw a mask round the surface to track first (a screen, a sign, a wall) with the Pen or a shape tool.".into()),
        _ => Err("Select the mask round the surface: the layer has more than one.".into()),
    }
}

/// surfaceCarried: a mask's outline carried by `carry` (the layer's own
/// coordinates at one frame to another's): each point carried, and each handle
/// as the place it reaches, carried and made relative again. `from_offset` and
/// `to_offset` are how far Track Mask has moved the mask at either frame.
fn carried(points: &[Json], from_offset: Pt, carry: &Transform, to_offset: Pt) -> Vec<Json> {
    points
        .iter()
        .map(|node| {
            let mut o: Object = node.as_object().cloned().unwrap_or_else(Object::new);
            let p = maskshapes::point(node, "p");
            let at = (p.0 + from_offset.0, p.1 + from_offset.1);
            let there = carry.map(at.0, at.1);
            o.insert("p", maskshapes::pair((there.0 - to_offset.0, there.1 - to_offset.1)));
            for side in ["in", "out"] {
                if node.as_object().and_then(|n| n.get(side)).is_none() {
                    continue;
                }
                let h = maskshapes::point(node, side);
                let reach = carry.map(at.0 + h.0, at.1 + h.1);
                o.insert(side, maskshapes::pair((reach.0 - there.0, reach.1 - there.1)));
            }
            Json::Object(o)
        })
        .collect()
}

/// surfacePlaces: a mask's points and the ends of its handles at layer frame
/// `t`, where they are drawn then (Track Mask's offset added): what a
/// perspective is fitted to.
fn places(scene: &Scene, frames: &Frames, li: usize, mask: usize, t: f64) -> Vec<Pt> {
    let l = &scene.layers[li];
    let Some(o) = l.masks.get(mask).and_then(Json::as_object) else { return Vec::new() };
    let offset = maskshapes::offset_at(l, o, frames, li, t);
    let mut out = Vec::new();
    for node in maskshapes::points_at(l, mask, t) {
        let p = maskshapes::point(&node, "p");
        let at = (p.0 + offset.0, p.1 + offset.1);
        out.push(at);
        for side in ["in", "out"] {
            if node.as_object().and_then(|n| n.get(side)).is_some() {
                let h = maskshapes::point(&node, side);
                out.push((at.0 + h.0, at.1 + h.1));
            }
        }
    }
    out
}

/// Whether the mask's outline is keyed at layer frame `t`.
fn keyed_at(l: &Layer, mask: usize, t: i64) -> bool {
    maskshapes::path_curve(l, mask).and_then(|c| l.at(c)).is_some_and(|p| p.keys.keys().iter().any(|k| (k.frame - t as f64).abs() < 0.5))
}

// ---- Track Surface Forward / Backward ----------------------------------------------------------

/// Layer > Motion and Tracking > Surface Track > Track Surface Forward (+1) or Backward (-1).
pub fn track_forward(s: &mut State) {
    track_command(s, 1);
}

pub fn track_backward(s: &mut State) {
    track_command(s, -1);
}

/// trackSurfaceCommand, trackSurface's start: the checks, then the run.
fn track_command(s: &mut State, direction: i64) {
    if s.surface.busy() {
        s.status = "Surface Track is running already.".into();
        return;
    }
    let li = s.chosen;
    let mask = match mask_of(s, li) {
        Ok(m) => m,
        Err(why) => {
            s.status = why;
            return;
        }
    };
    let li = li.unwrap_or(0);
    let l = (*s.scene.layers[li]).clone();
    let tell = |s: &mut State, m: &str| s.status = m.to_string();
    if l.kind != "video" {
        return tell(s, "Surface Track follows a surface in footage: select a video layer.");
    }
    if l.three_d {
        return tell(s, "Surface Track works on 2D layers.");
    }
    if l.locked {
        return tell(s, "The layer is locked.");
    }
    let drawn = l.masks[mask].as_object().cloned().unwrap_or_else(Object::new);
    if !maskshapes::closed(&drawn) {
        return tell(s, "The mask round the surface must be closed.");
    }
    let t0 = (s.scene.frame - l.start).round() as i64;
    let lo = ((-l.start - 1e-6).ceil() as i64).max(0);
    let hi = ((l.duration - 1e-6).ceil() as i64 - 1).min((f64::from(s.scene.frames) - 1.0 - l.start + 1e-6).floor() as i64);
    if t0 < lo || t0 > hi {
        return tell(s, "Put the playhead on the layer, at a frame where the mask is round the surface.");
    }
    let end = if direction > 0 { hi } else { lo };
    let total = (end - t0).unsigned_abs() as usize;
    if total == 0 {
        return tell(s, if direction > 0 { "The playhead is at the layer's last frame." } else { "The playhead is at the layer's first frame." });
    }
    let points = maskshapes::points_at(&l, mask, t0 as f64);
    if points.len() < 3 {
        return tell(s, "The mask needs three points or more round the surface.");
    }
    let frames = Frames::new(&s.scene);
    let offset = maskshapes::offset_at(&l, &drawn, &frames, li, t0 as f64);
    // The outline as a polygon, as the mask stands at the first frame.
    let outline: Vec<Pt> = featherpts::contours(&points).into_iter().flatten().map(|p| (p.0 + offset.0, p.1 + offset.1)).collect();
    let mut times = Vec::new();
    let mut t = t0;
    loop {
        times.push((t, wavy_media::footage::layer_footage_time(&l, &frames, li, t as f64, s.scene.fps)));
        if t == end {
            break;
        }
        t += direction;
    }
    let undo_main = if has_main_transform(&l) { main_transform(&l).inverted().map(|m| surfacetrack::matrix_of(&m)) } else { None };
    let job = SurfaceJob { frames: times, path: wavy_render::footage_source(&l), blend: l.frame_blend, outline, undo_main };
    s.surface.running = Some(Running { run: surfacetrack::start(job), layer: l.id.clone(), mask, forward: direction > 0, from: t0, total, merged: 0, points, offset, undo_main, kept: false });
    s.status = "Tracking the surface\u{2026}".into();
}

/// What the run has found merged into the mask, and how it ended said once it has.
pub fn poll(ctx: &egui::Context, s: &mut State) {
    let Some(r) = s.surface.running.as_mut() else { return };
    let (fresh, error, lost_at, picture, done) = {
        let found = r.run.found.lock().unwrap_or_else(|e| e.into_inner());
        (found.moves.iter().skip(r.merged).cloned().collect::<Vec<_>>(), found.error.clone(), found.lost_at, found.picture, r.run.done.load(Ordering::Acquire))
    };
    let (layer, mask, from) = (r.layer.clone(), r.mask, r.from);
    let Some(li) = s.scene.layers.iter().position(|l| l.id == layer) else {
        // The layer went (deleted, undone): nothing left to track into.
        r.run.cancel.store(true, Ordering::Relaxed);
        if done {
            s.surface.running = None;
        }
        return;
    };
    if !fresh.is_empty() {
        let into = surfacetrack::to_picture(r.undo_main.as_ref(), picture);
        let Some(back) = into.inverted() else {
            r.run.cancel.store(true, Ordering::Relaxed);
            s.status = "The layer's picture has no size.".into();
            return;
        };
        let (points, offset0, kept) = (r.points.clone(), r.offset, r.kept);
        r.merged += fresh.len();
        r.kept = true;
        if !kept {
            s.history.checkpoint(&s.scene);
            let l = Arc::make_mut(&mut s.scene.layers[li]);
            // The outline it started from stays where it is.
            if !keyed_at(l, mask, from) {
                maskshapes::key_path(l, mask, from as f64);
            }
        }
        for (frame, m) in &fresh {
            let found = surfacetrack::from_matrix(m);
            let carry = into.then(&found).then(&back);
            let offset = {
                let frames = Frames::new(&s.scene);
                let l = &s.scene.layers[li];
                match l.masks.get(mask).and_then(Json::as_object) {
                    Some(o) => maskshapes::offset_at(l, o, &frames, li, *frame as f64),
                    None => (0.0, 0.0),
                }
            };
            let next = carried(&points, offset0, &carry, offset);
            maskshapes::set_points_at(Arc::make_mut(&mut s.scene.layers[li]), mask, *frame as f64, next);
        }
        Arc::make_mut(&mut s.scene.layers[li]).masks_expanded = true;
        s.mark();
    }
    let Some(r) = s.surface.running.as_ref() else { return };
    if !done {
        s.status = format!("Tracking the surface\u{2026} {} of {} frames", r.merged, r.total);
        ctx.request_repaint_after(Duration::from_millis(50));
        return;
    }
    let (forward, total, merged, start) = (r.forward, r.total, r.merged, s.scene.layers[li].start);
    s.surface.running = None;
    let frames = frames_said(merged);
    s.status = if merged == 0 && !error.is_empty() {
        error
    } else if lost_at >= 0 {
        format!("Tracked the surface through {frames}; it was lost at frame {}: something covers it there, or it has left the picture. Fix the mask there and track on from it.", (start + lost_at as f64).round() as i64)
    } else if merged == total {
        format!("Tracked the surface {} through {frames}: the mask's Mask Path is keyed at each.", if forward { "forward" } else { "back" })
    } else {
        format!("Tracked the surface through {merged} of {total} frames.")
    };
}

/// The Surface Track window while it runs: how far it has got, and Stop.
pub fn window(ctx: &egui::Context, s: &mut State) {
    let Some(r) = s.surface.running.as_ref() else { return };
    let (merged, total, run) = (r.merged, r.total, r.run.clone());
    let mut stop = false;
    egui::Window::new("Surface Track").collapsible(false).resizable(false).show_modal(ctx, |ui| {
        ui.label("Tracking the surface\u{2026}");
        ui.add(egui::ProgressBar::new(merged as f32 / total.max(1) as f32).desired_width(260.0).text(format!("{merged} of {total}")));
        if ui.button("Stop").clicked() {
            stop = true;
        }
    });
    if stop {
        run.cancel.store(true, Ordering::Relaxed);
    }
}

// ---- Corner Pin on tracks -------------------------------------------------------------------------

/// pinCornersToTracks: `target`'s Corner Pin keyed so that its four corners
/// follow `corners` (tracks in `tracked`'s footage, upper left, upper right,
/// lower left, lower right) at every frame all four were found at. How many
/// frames were keyed; 0, and nothing changed, when they cannot be.
pub(crate) fn pin_corners_to_tracks(s: &mut State, scene: &mut Scene, tracked: usize, corners: &[TrackPoint], target: usize) -> i32 {
    if tracked >= scene.layers.len() || target >= scene.layers.len() || tracked == target || corners.len() < 4 {
        return 0;
    }
    if !corner_pin_loaded(s) {
        return 0;
    }
    let (mut from, mut to) = (f64::MIN, f64::MAX);
    for c in &corners[..4] {
        let (Some(first), Some(last)) = (c.samples.first(), c.samples.last()) else { return 0 };
        from = from.max(first.frame);
        to = to.min(last.frame);
    }
    if from > to + 1e-9 {
        return 0;
    }
    // Every frame any of the four was found at, where all four were tracked.
    let mut frames: Vec<f64> = corners[..4].iter().flat_map(|c| c.samples.iter().map(|x| x.frame)).filter(|&f| f >= from - 1e-9 && f <= to + 1e-9).collect();
    frames.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    frames.dedup_by(|a, b| (*a - *b).abs() < 1e-6);
    let video = (*scene.layers[tracked]).clone();
    // Where each corner goes, in percent of the layer's box as Corner Pin
    // reads it, worked out before anything of the layer's is changed.
    let mut placed: Vec<[Pt; 4]> = Vec::new();
    for &frame in &frames {
        let comp = video.start + frame;
        let mut at = [(0.0, 0.0); 4];
        for (c, place) in at.iter_mut().enumerate() {
            let world = composition_point(&Frames::new(scene), &video, tracked, comp, corners[c].at(frame));
            let Some(percent) = s.renderer_ready().effect_box_percent(scene, target, comp, world) else { return 0 };
            *place = percent;
        }
        placed.push(at);
    }
    let layer = Arc::make_mut(&mut scene.layers[target]);
    let start = layer.start;
    let keys: Vec<(f64, [Pt; 4])> = frames.iter().zip(placed).map(|(&f, at)| (video.start + f - start, at)).collect();
    put_corner_pin(layer, &keys);
    frames.len() as i32
}

/// Corner Pin on `layer` keyed at layer frames: where each corner stands, in
/// percent of the layer's box, the earlier keys gone.
fn put_corner_pin(layer: &mut Layer, keys: &[(f64, [Pt; 4])]) {
    // Every curve made before any is held: adding one can move the others.
    let mut curves = [[0usize; 2]; 4];
    for (c, id) in CORNERS.iter().enumerate() {
        for axis in 0..2 {
            curves[c][axis] = layer.add_extra(&Wtf8::from(packs::point_curve_id(CORNER_PIN, id, axis)), 0.0);
        }
    }
    for c in 0..4 {
        for axis in 0..2 {
            let Some(p) = layer.at_mut(curves[c][axis]) else { continue };
            p.keys.edit(|list| list.clear());
            for (frame, at) in keys {
                p.keys.edit(|list| wavy_core::keys::set(list, *frame, if axis == 0 { at[c].0 } else { at[c].1 }));
            }
        }
    }
    layer.applied_effects.insert(CORNER_PIN, Json::Bool(true));
    layer.hidden_effects.remove(CORNER_PIN);
}

/// Whether Corner Pin, which comes with the Wavy-Lens effects, is loaded. (The
/// tests run with no effect packs beside them: they take it as there.)
pub(crate) fn corner_pin_loaded(s: &mut State) -> bool {
    cfg!(test) || s.renderer_ready().packs().effect(CORNER_PIN).is_some()
}

/// effectBoxPercentToComposition.
fn percent_to_composition(s: &mut State, scene: &Scene, li: usize, frame: f64, percent: Pt) -> Pt {
    let b = s.renderer_ready().effect_box(scene, li, frame);
    Frames::new(scene).world_transform(li, frame).map(b.x + percent.0 / 100.0 * b.w, b.y + percent.1 / 100.0 * b.h)
}

// ---- How the surface moved -----------------------------------------------------------------------------

/// The frames Surface Track keyed a mask at, the one of them nearest layer
/// frame `here`, and how the surface moved from there to each: a perspective
/// in the layer's own coordinates (Track Mask's offset counted), fitted to the
/// mask's points and the ends of its handles.
struct Moves {
    reference: f64,
    frames: Vec<f64>,
    moves: Vec<Transform>,
}

enum NoMoves {
    NotTracked,
    TooFewPoints,
}

fn moves_of(scene: &Scene, li: usize, mask: usize, here: f64) -> Result<Moves, NoMoves> {
    let l = &scene.layers[li];
    let mut frames: Vec<f64> = maskshapes::path_curve(l, mask).and_then(|c| l.at(c)).map(|p| p.keys.keys().iter().map(|k| k.frame.round()).collect()).unwrap_or_default();
    frames.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    frames.dedup();
    if frames.len() < 2 {
        return Err(NoMoves::NotTracked);
    }
    let mut reference = frames[0];
    for &f in &frames {
        if (f - here).abs() < (reference - here).abs() {
            reference = f;
        }
    }
    let each = Frames::new(scene);
    let base = places(scene, &each, li, mask, reference);
    if base.len() < 4 {
        return Err(NoMoves::TooFewPoints);
    }
    let mut out = Moves { reference, frames: Vec::new(), moves: Vec::new() };
    for &f in &frames {
        let at = places(scene, &each, li, mask, f);
        if at.len() != base.len() {
            continue;
        }
        out.frames.push(f);
        out.moves.push(fit_perspective(&base, &at));
    }
    if out.frames.len() < 2 {
        return Err(NoMoves::NotTracked);
    }
    Ok(out)
}

const NOT_TRACKED: &str = "Track the surface first: Layer > Motion and Tracking > Surface Track > Track Surface Forward.";

/// The Main Transform undone, for tracks in the footage's own pixels.
fn undo_main_of(l: &Layer) -> Option<Transform> {
    if has_main_transform(l) {
        main_transform(l).inverted()
    } else {
        Some(Transform::identity())
    }
}

fn corner_tracks(per_corner: Vec<Vec<(f64, Pt)>>) -> Vec<TrackPoint> {
    let names = ["Surface Upper Left", "Surface Upper Right", "Surface Lower Left", "Surface Lower Right"];
    per_corner
        .into_iter()
        .zip(names)
        .map(|(samples, name)| {
            let mut t = TrackPoint { name: Wtf8::from(name), ..Default::default() };
            for (frame, at) in samples {
                t.set(TrackSample { frame, x: at.0, y: at.1, confidence: 1.0 });
            }
            t
        })
        .collect()
}

/// A change tried on a copy of the scene first, so one that cannot be made
/// leaves no undo step; then laid on the layer.
fn lay_trial(s: &mut State, trial: Scene, target: usize) {
    s.history.checkpoint(&s.scene);
    s.scene.layers[target] = trial.layers[target].clone();
    s.mark();
}

// ---- Pin Layer to Surface ----------------------------------------------------------------------------

/// pinLayerToSurface: another layer laid on the tracked surface: Corner Pin
/// keyed so that its corners sit on the mask's four points (or the corners of
/// the box round it) at every frame the mask was tracked through.
pub fn pin_layer_to_surface(s: &mut State, index: usize, mask: usize, target: usize) -> Result<i32, String> {
    let count = s.scene.layers.len();
    if index >= count || mask >= s.scene.layers[index].masks.len() {
        return Err("Select the video layer and the mask Surface Track keyed.".into());
    }
    if target >= count || target == index {
        return Err("Choose another layer to pin onto the surface.".into());
    }
    if !corner_pin_loaded(s) {
        return Err("Pin Layer to Surface needs Corner Pin, which comes with the Wavy-Lens effects: it is not loaded.".into());
    }
    let video = (*s.scene.layers[index]).clone();
    let here = (s.scene.frame - video.start).round();
    let moves = match moves_of(&s.scene, index, mask, here) {
        Ok(m) => m,
        Err(NoMoves::TooFewPoints) => return Err("Pin Layer to Surface needs a mask of four points or more.".into()),
        Err(NoMoves::NotTracked) => return Err(NOT_TRACKED.into()),
    };
    // Four points: the corners as they lie -- top left the one with the least
    // x + y, bottom right the most, top right the most x - y. Else the corners
    // of the box round the outline.
    let frames = Frames::new(&s.scene);
    let offset = match video.masks[mask].as_object() {
        Some(o) => maskshapes::offset_at(&video, o, &frames, index, moves.reference),
        None => (0.0, 0.0),
    };
    let nodes = maskshapes::points_at(&video, mask, moves.reference);
    let mut corners: Option<[Pt; 4]> = None;
    if nodes.len() == 4 {
        let at: Vec<Pt> = nodes.iter().map(|n| maskshapes::point(n, "p")).map(|p| (p.0 + offset.0, p.1 + offset.1)).collect();
        let (mut ul, mut ur, mut ll, mut lr) = (0, 0, 0, 0);
        for i in 1..4 {
            let c = at[i];
            if c.0 + c.1 < at[ul].0 + at[ul].1 {
                ul = i;
            }
            if c.0 + c.1 > at[lr].0 + at[lr].1 {
                lr = i;
            }
            if c.0 - c.1 > at[ur].0 - at[ur].1 {
                ur = i;
            }
            if c.0 - c.1 < at[ll].0 - at[ll].1 {
                ll = i;
            }
        }
        let mut distinct = [ul, ur, ll, lr];
        distinct.sort_unstable();
        if distinct.windows(2).all(|w| w[0] != w[1]) {
            corners = Some([at[ul], at[ur], at[ll], at[lr]]);
        }
    }
    let corners = corners.unwrap_or_else(|| {
        // The path's own bounding box: its points and handle ends.
        let mut b = (f64::MAX, f64::MAX, f64::MIN, f64::MIN);
        for n in &nodes {
            let p = maskshapes::point(n, "p");
            for h in [(0.0, 0.0), maskshapes::point(n, "in"), maskshapes::point(n, "out")] {
                let q = (p.0 + h.0 + offset.0, p.1 + h.1 + offset.1);
                b = (b.0.min(q.0), b.1.min(q.1), b.2.max(q.0), b.3.max(q.1));
            }
        }
        [(b.0, b.1), (b.2, b.1), (b.0, b.3), (b.2, b.3)]
    });
    // Each corner a track, carried as the mask was from frame to frame, in
    // the footage's own pixels (from before the layer's Main Transform).
    let undo = undo_main_of(&video).unwrap_or_else(Transform::identity);
    let mut per_corner: Vec<Vec<(f64, Pt)>> = vec![Vec::new(); 4];
    for (f, carry) in moves.frames.iter().zip(&moves.moves) {
        for (c, track) in per_corner.iter_mut().enumerate() {
            let there = carry.map(corners[c].0, corners[c].1);
            track.push((*f, undo.map(there.0, there.1)));
        }
    }
    let tracks = corner_tracks(per_corner);
    // Tried on a copy first, so a pin that cannot be made leaves no undo step.
    let mut trial = s.scene.clone();
    let keyed = pin_corners_to_tracks(s, &mut trial, index, &tracks, target);
    if keyed == 0 {
        return Err("The surface's corners could not be laid on that layer.".into());
    }
    lay_trial(s, trial, target);
    s.status = format!("{} is pinned onto the surface: Corner Pin keyed on {}.", s.scene.layers[target].name, frames_said(keyed as usize));
    Ok(keyed)
}

// ---- Move Layer with Surface -------------------------------------------------------------------------

/// moveLayerWithSurface: where the layer stands at the reference frame (its
/// Corner Pin there included) is taken into the footage layer's own
/// coordinates, carried by the surface's move to each tracked frame, and laid
/// back on the layer through Corner Pin -- a sticker put on a wall at one frame
/// stays on that spot of the wall.
pub fn move_layer_with_surface(s: &mut State, index: usize, mask: usize, target: usize) -> Result<i32, String> {
    let count = s.scene.layers.len();
    if index >= count || mask >= s.scene.layers[index].masks.len() {
        return Err("Select the video layer and the mask Surface Track keyed.".into());
    }
    if target >= count || target == index {
        return Err("Choose another layer to move with the surface.".into());
    }
    if !corner_pin_loaded(s) {
        return Err("Move Layer with Surface needs Corner Pin, which comes with the Wavy-Lens effects: it is not loaded.".into());
    }
    let video = (*s.scene.layers[index]).clone();
    let card = (*s.scene.layers[target]).clone();
    if card.locked {
        return Err(format!("{} is locked.", card.name));
    }
    let here = (s.scene.frame - video.start).round();
    let moves = moves_of(&s.scene, index, mask, here).map_err(|_| NOT_TRACKED.to_string())?;
    let video_name = video.name.to_string();
    let comp = video.start + moves.reference;
    let Some(to_video) = Frames::new(&s.scene).world_transform(index, comp).inverted() else { return Err("The footage layer has no size at that frame.".into()) };
    let Some(undo) = undo_main_of(&video) else { return Err("The footage layer's Main Transform has no size.".into()) };
    // The layer's corners at the reference frame, as Corner Pin has them now.
    let mut values: Vec<f32> = vec![0.0, 0.0, 100.0, 0.0, 0.0, 100.0, 100.0, 100.0];
    if card.applied_effects.bool_or(CORNER_PIN, false) {
        let own = {
            let renderer = s.renderer_ready();
            let packs_of = renderer.packs().clone();
            packs_of.effect(CORNER_PIN).map(|e| packs::values(&card, e, &Frames::new(&s.scene), target, comp - card.start)).unwrap_or_default()
        };
        if own.len() >= 8 {
            values = own;
        }
    }
    let scene = s.scene.clone();
    let mut local = [(0.0, 0.0); 4];
    for (c, place) in local.iter_mut().enumerate() {
        let on_main = percent_to_composition(s, &scene, target, comp, (f64::from(values[2 * c]), f64::from(values[2 * c + 1])));
        *place = to_video.map(on_main.0, on_main.1);
    }
    // Each corner a track in the footage's own pixels (before the layer's
    // Main Transform), as Pin Layer to Surface lays them.
    let mut per_corner: Vec<Vec<(f64, Pt)>> = vec![Vec::new(); 4];
    for (f, carry) in moves.frames.iter().zip(&moves.moves) {
        for (c, track) in per_corner.iter_mut().enumerate() {
            let there = carry.map(local[c].0, local[c].1);
            track.push((*f, undo.map(there.0, there.1)));
        }
    }
    let tracks = corner_tracks(per_corner);
    // Tried on a copy first, so a move that cannot be made leaves no undo step.
    let mut trial = s.scene.clone();
    let keyed = pin_corners_to_tracks(s, &mut trial, index, &tracks, target);
    if keyed == 0 {
        return Err("The surface's move could not be laid on that layer.".into());
    }
    lay_trial(s, trial, target);
    let mut message = format!("{} moves with the surface from frame {}: Corner Pin keyed on {}.", s.scene.layers[target].name, comp.round() as i64, frames_said(keyed as usize));
    let footage = &s.scene.layers[index];
    if footage.applied_effects.bool_or(CORNER_PIN, false) && !footage.hidden_effects.bool_or(CORNER_PIN, false) {
        message += &format!(" {video_name} holds the surface still: turn its Corner Pin off to see them move together.");
    }
    s.status = message;
    Ok(keyed)
}

// ---- Hold Surface Still ---------------------------------------------------------------------------------

/// holdSurfaceStill: Corner Pin on the tracked layer itself, its corners where
/// the box's own corners go when the surface's move from the reference frame
/// is undone -- each frame's picture carried back, so the surface stands where
/// it stood then.
pub fn hold_surface_still(s: &mut State, index: usize, mask: usize) -> Result<i32, String> {
    if index >= s.scene.layers.len() || mask >= s.scene.layers[index].masks.len() {
        return Err("Select the video layer and the mask Surface Track keyed.".into());
    }
    let video = (*s.scene.layers[index]).clone();
    if video.locked {
        return Err("The layer is locked.".into());
    }
    if !corner_pin_loaded(s) {
        return Err("Hold Surface Still needs Corner Pin, which comes with the Wavy-Lens effects: it is not loaded.".into());
    }
    let here = (s.scene.frame - video.start).round();
    let moves = moves_of(&s.scene, index, mask, here).map_err(|_| NOT_TRACKED.to_string())?;
    // Corner Pin works in the box of the footage.
    if video.kind == "video" && !s.renderer_ready().footage.contains_key(&video.id) {
        return Err("The layer's size is not known until its footage has been shown: put the playhead on the layer first.".into());
    }
    let scene = s.scene.clone();
    let b = s.renderer_ready().effect_box(&scene, index, video.start + moves.reference);
    if !(b.w > 0.0 && b.h > 0.0) {
        return Err("The layer's picture has no size.".into());
    }
    let corners = [(b.x, b.y), (b.x + b.w, b.y), (b.x, b.y + b.h), (b.x + b.w, b.y + b.h)];
    let mut keys: Vec<(f64, [Pt; 4])> = Vec::new();
    for (f, m) in moves.frames.iter().zip(&moves.moves) {
        let Some(back) = m.inverted() else { continue };
        let mut at = [(0.0, 0.0); 4];
        let mut finite = true;
        for (c, place) in at.iter_mut().enumerate() {
            let there = back.map(corners[c].0, corners[c].1);
            *place = ((there.0 - b.x) / b.w * 100.0, (there.1 - b.y) / b.h * 100.0);
            finite = finite && place.0.is_finite() && place.1.is_finite();
        }
        if finite {
            keys.push((*f, at));
        }
    }
    if keys.len() < 2 {
        return Err("The surface's move could not be undone on the layer.".into());
    }
    s.history.checkpoint(&s.scene);
    let held = Arc::make_mut(&mut s.scene.layers[index]);
    put_corner_pin(held, &keys);
    // The mask round the surface cuts where the surface is in the footage,
    // after Corner Pin has carried the picture back: it stops cutting.
    let mut drawn = held.masks[mask].as_object().cloned().unwrap_or_else(Object::new);
    let uncut = drawn.bool_or("enabled", true) && *drawn.text("mode").to_str() != *"None";
    if uncut {
        drawn.insert("mode", Json::String(Wtf8::from("None")));
        held.masks[mask] = Json::Object(drawn);
    }
    let name = held.name.to_string();
    let start = held.start;
    s.mark();
    let shown = keys.len();
    s.status = format!(
        "The surface holds still where it stands at frame {}: Corner Pin on {name} keyed on {}.{}",
        (start + moves.reference).round() as i64,
        frames_said(shown),
        if uncut { " The mask round it no longer cuts the picture (its mode is None)." } else { "" }
    );
    Ok(shown as i32)
}

pub fn hold_command(s: &mut State) {
    match mask_of(s, s.chosen) {
        Ok(mask) => {
            let index = s.chosen.unwrap_or(0);
            if let Err(why) = hold_surface_still(s, index, mask) {
                s.status = why;
            }
        }
        Err(why) => s.status = why,
    }
}

// ---- Choosing the layer ----------------------------------------------------------------------------------

/// chooseSurfaceLayer's list: the layers other than the footage that a picture,
/// a video or a text can be laid on the surface through.
fn open_choice(s: &mut State, pin: bool) {
    let li = s.chosen;
    let mask = match mask_of(s, li) {
        Ok(m) => m,
        Err(why) => {
            s.status = why;
            return;
        }
    };
    let index = li.unwrap_or(0);
    let mut listed = Vec::new();
    let mut at = 0;
    for (i, other) in s.scene.layers.iter().enumerate() {
        if i == index || matches!(other.kind.as_bytes(), b"audio" | b"camera" | b"light") || other.is_structure() || other.group_id != s.group {
            continue;
        }
        if i + 1 == index {
            at = listed.len();
        }
        listed.push(other.id.clone());
    }
    if listed.is_empty() {
        s.status = "Add the layer to lay on the surface first: a picture, a video or a text above the footage.".into();
        return;
    }
    s.surface.choose = Some(Choose { pin, layer: s.scene.layers[index].id.clone(), mask, listed, at });
}

pub fn pin_command(s: &mut State) {
    open_choice(s, true);
}

pub fn move_command(s: &mut State) {
    open_choice(s, false);
}

/// The dialog that asks which layer.
pub fn show(ctx: &egui::Context, s: &mut State) {
    let Some(mut choice) = s.surface.choose.take() else { return };
    let title = if choice.pin { "Pin Layer to Surface" } else { "Move Layer with Surface" };
    let (field, note, button) = if choice.pin {
        ("Layer to pin", "Its corners go on the mask's four points, or on the corners of the box round it, at every frame the surface was tracked.", "Pin")
    } else {
        ("Layer to move", "It stays where it stands at the playhead (its Corner Pin too, if it has one), and from there goes wherever the surface goes, turning and tipping with it.", "Move")
    };
    let name_of = |s: &State, id: &Wtf8| -> String {
        match s.scene.layers.iter().position(|l| l.id == *id) {
            Some(i) => format!("{}. {}", i + 1, s.scene.layers[i].name),
            None => String::new(),
        }
    };
    let mut open = true;
    let mut answer = None;
    egui::Window::new(title).collapsible(false).resizable(false).open(&mut open).show_modal(ctx, |ui| {
        ui.set_max_width(420.0);
        egui::Grid::new("surface_choice").num_columns(2).show(ui, |ui| {
            ui.label(field);
            egui::ComboBox::from_id_salt("surface_layer").selected_text(name_of(s, &choice.listed[choice.at.min(choice.listed.len() - 1)])).show_ui(ui, |ui| {
                for (k, id) in choice.listed.iter().enumerate() {
                    ui.selectable_value(&mut choice.at, k, name_of(s, id));
                }
            });
            ui.end_row();
        });
        ui.label(RichText::new(note).color(theme::QUIET()));
        if let Some(ok) = crate::modal::ok_cancel(ui, button) {
            answer = Some(ok);
        }
    });
    match answer {
        Some(true) => {
            let at = |id: &Wtf8| s.scene.layers.iter().position(|l| l.id == *id);
            let (Some(index), Some(target)) = (at(&choice.layer), at(&choice.listed[choice.at.min(choice.listed.len() - 1)])) else { return };
            let done = if choice.pin { pin_layer_to_surface(s, index, choice.mask, target) } else { move_layer_with_surface(s, index, choice.mask, target) };
            if let Err(why) = done {
                s.status = why;
            }
        }
        Some(false) => {}
        None if open => s.surface.choose = Some(choice),
        None => {}
    }
}


#[cfg(test)]
mod tests {
    use super::*;
    use wavy_core::edit;
    use wavy_core::project::slot;

    fn node(x: f64, y: f64) -> Json {
        let mut o = Object::new();
        o.insert("p", maskshapes::pair((x, y)));
        o.insert("in", maskshapes::pair((0.0, 0.0)));
        o.insert("out", maskshapes::pair((0.0, 0.0)));
        Json::Object(o)
    }

    /// The mask round the surface as it stands `shift` pixels to the right.
    fn outline(shift: f64) -> Vec<Json> {
        vec![node(-40.0 + shift, -30.0), node(40.0 + shift, -30.0), node(40.0 + shift, 30.0), node(-40.0 + shift, 30.0)]
    }

    /// A video layer (index 1) with a mask round a surface that slid 10 pixels
    /// a frame for four frames, as Surface Track keys it, under a shape layer
    /// (index 0) to lay on it; both stand with their middles at the Main's origin.
    fn tracked() -> State {
        let mut s = State::for_tests();
        s.change(|scene| {
            scene.layers.clear();
            edit::add_layer(scene, "rect", &Wtf8::new());
            edit::add_layer(scene, "rect", &Wtf8::new());
        });
        s.change(|scene| {
            for index in 0..2 {
                let l = Arc::make_mut(&mut scene.layers[index]);
                l.p[slot::POSITION_X].base = 0.0;
                l.p[slot::POSITION_Y].base = 0.0;
            }
            // The one added first is the lower of the two: the footage.
            let video = Arc::make_mut(&mut scene.layers[1]);
            video.kind = Wtf8::from("video");
            video.name = Wtf8::from("Footage");
            let mut mask = Object::new();
            mask.insert("name", Json::String(Wtf8::from("Mask 1")));
            mask.insert("closed", Json::Bool(true));
            mask.insert("enabled", Json::Bool(true));
            mask.insert("mode", Json::String(Wtf8::from("Add")));
            mask.insert("points", Json::Array(outline(0.0)));
            video.masks.push(Json::Object(mask));
            maskshapes::key_path(video, 0, 0.0);
            for t in 1..=4 {
                maskshapes::set_points_at(video, 0, f64::from(t), outline(10.0 * f64::from(t)));
            }
        });
        let id = s.scene.layers[1].id.clone();
        s.renderer_ready().footage.insert(id, wavy_render::Footage::whole(tiny_skia::Pixmap::new(160, 120).expect("a picture")));
        s.chosen = Some(1);
        s
    }

    fn corner_keys(l: &Layer, corner: &str, axis: usize) -> Vec<(f64, f64)> {
        let curve = l.find_extra(&Wtf8::from(packs::point_curve_id(CORNER_PIN, corner, axis))).unwrap_or_else(|| panic!("no {corner} curve"));
        l.at(curve).expect("a curve").keys.keys().iter().map(|k| (k.frame, k.value)).collect()
    }

    #[test]
    fn a_layer_is_pinned_onto_the_tracked_surface() {
        let mut s = tracked();
        let scene = s.scene.clone();
        let b = s.renderer_ready().effect_box(&scene, 0, 0.0);
        let steps = s.history.steps().0;
        let keyed = pin_layer_to_surface(&mut s, 1, 0, 0).expect("pinned");
        assert_eq!(keyed, 5, "{}", s.status);
        assert_eq!(s.history.steps().0, steps + 1, "one undo step");
        assert!(s.status.ends_with("Corner Pin keyed on 5 frames."), "{}", s.status);
        let pinned = &s.scene.layers[0];
        assert!(pinned.applied_effects.bool_or(CORNER_PIN, false));
        // The upper left of the surface is the mask's (-40, -30), carried 10 a frame, in percent of the box.
        let ul = corner_keys(pinned, "upperLeft", 0);
        assert_eq!(ul.len(), 5);
        for (frame, value) in ul {
            let want = (-40.0 + 10.0 * frame - b.x) / b.w * 100.0;
            assert!((value - want).abs() < 1e-6, "frame {frame}: {value} not {want}");
        }
        let lr = corner_keys(pinned, "lowerRight", 1);
        assert!(lr.iter().all(|&(_, v)| (v - (30.0 - b.y) / b.h * 100.0).abs() < 1e-6), "{lr:?}");
        // One that cannot be pinned leaves no step: a layer onto itself.
        let steps = s.history.steps().0;
        assert!(pin_layer_to_surface(&mut s, 1, 0, 1).is_err());
        assert_eq!(s.history.steps().0, steps);
        s.undo();
        assert!(!s.scene.layers[0].applied_effects.bool_or(CORNER_PIN, false));
    }

    #[test]
    fn a_layer_moves_with_the_surface_from_where_it_stands() {
        let mut s = tracked();
        let scene = s.scene.clone();
        let b = s.renderer_ready().effect_box(&scene, 0, 0.0);
        let keyed = move_layer_with_surface(&mut s, 1, 0, 0).expect("moved");
        assert_eq!(keyed, 5, "{}", s.status);
        assert!(s.status.starts_with("Shape 2 moves with the surface from frame 0: Corner Pin keyed on 5 frames."), "{}", s.status);
        // Its own corners at the start, each carried 10 pixels a frame to the right.
        for (frame, value) in corner_keys(&s.scene.layers[0], "upperRight", 0) {
            let want = 100.0 + 10.0 * frame / b.w * 100.0;
            assert!((value - want).abs() < 1e-6, "frame {frame}: {value} not {want}");
        }
        for (_, value) in corner_keys(&s.scene.layers[0], "lowerLeft", 1) {
            assert!((value - 100.0).abs() < 1e-6, "{value}");
        }
    }

    #[test]
    fn the_footage_is_held_still_on_the_surface() {
        let mut s = tracked();
        let keyed = hold_surface_still(&mut s, 1, 0).expect("held");
        assert_eq!(keyed, 5, "{}", s.status);
        assert!(s.status.contains("Corner Pin on Footage keyed on 5 frames."), "{}", s.status);
        assert!(s.status.contains("its mode is None"), "{}", s.status);
        // The footage is 160 wide: carried back 10 pixels a frame is 6.25 per cent of it.
        for (frame, value) in corner_keys(&s.scene.layers[1], "upperLeft", 0) {
            assert!((value - (-6.25 * frame)).abs() < 1e-6, "frame {frame}: {value}");
        }
        assert_eq!(*s.scene.layers[1].masks[0].as_object().expect("a mask").text("mode").to_str(), *"None");
        // A layer never shown has no size to hold still in.
        let mut s = tracked();
        let id = s.scene.layers[1].id.clone();
        s.renderer_ready().footage.remove(&id);
        assert!(hold_surface_still(&mut s, 1, 0).is_err());
    }

    #[test]
    fn the_surface_is_not_tracked_where_it_cannot_be_and_says_why() {
        let mut s = tracked();
        // A shape layer is no footage.
        s.change(|scene| {
            let mask = scene.layers[1].masks[0].clone();
            Arc::make_mut(&mut scene.layers[0]).masks.push(mask);
        });
        s.chosen = Some(0);
        track_forward(&mut s);
        assert_eq!(s.status, "Surface Track follows a surface in footage: select a video layer.");
        // A video layer with no mask.
        s.chosen = Some(1);
        s.change(|scene| Arc::make_mut(&mut scene.layers[1]).masks.clear());
        track_forward(&mut s);
        assert!(s.status.starts_with("Draw a mask round the surface to track first"), "{}", s.status);
        // Nothing tracked yet to pin.
        let mut s = tracked();
        s.change(|scene| {
            let l = Arc::make_mut(&mut scene.layers[1]);
            maskshapes::unkey_path(l, 0, 0.0);
        });
        assert_eq!(pin_layer_to_surface(&mut s, 1, 0, 0), Err(NOT_TRACKED.to_string()));
        // The playhead past the layer: the frame is said.
        let mut s = tracked();
        s.scene.frame = f64::from(s.scene.frames) + 5.0;
        track_forward(&mut s);
        assert!(s.status.starts_with("Put the playhead on the layer"), "{}", s.status);
    }

    #[test]
    fn a_run_whose_footage_cannot_be_read_says_so_and_changes_nothing() {
        let mut s = tracked();
        let steps = s.history.steps().0;
        track_forward(&mut s);
        assert!(s.surface.busy(), "{}", s.status);
        assert_eq!(s.status, "Tracking the surface\u{2026}");
        let ctx = egui::Context::default();
        for _ in 0..500 {
            poll(&ctx, &mut s);
            if !s.surface.busy() {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(!s.surface.busy(), "still running: {}", s.status);
        assert_eq!(s.status, "The layer's footage could not be read at this frame.");
        assert_eq!(s.history.steps().0, steps);
        // And a run in hand is not started again.
        s.surface.running = Some(Running { run: Arc::new(SurfaceRun::default()), layer: s.scene.layers[1].id.clone(), mask: 0, forward: true, from: 0, total: 1, merged: 0, points: Vec::new(), offset: (0.0, 0.0), undo_main: None, kept: false });
        track_backward(&mut s);
        assert_eq!(s.status, "Surface Track is running already.");
    }

    #[test]
    fn what_a_run_found_is_merged_into_the_mask_as_one_undo_step() {
        let mut s = tracked();
        // A fresh mask, keyed at no frame: the run keys the first frame itself.
        s.change(|scene| maskshapes::unkey_path(Arc::make_mut(&mut scene.layers[1]), 0, 0.0));
        let run = Arc::new(SurfaceRun::default());
        {
            let mut found = run.found.lock().expect("lock");
            found.picture = (160, 120);
            // The first picture's pixels moved 10 right at frame 1 and 20 at frame 2.
            found.moves.push((1, surfacetrack::matrix_of(&Transform::from_translate(10.0, 0.0))));
            found.moves.push((2, surfacetrack::matrix_of(&Transform::from_translate(20.0, 0.0))));
        }
        run.done.store(true, Ordering::Release);
        let points = maskshapes::points_at(&s.scene.layers[1], 0, 0.0);
        s.surface.running = Some(Running { run, layer: s.scene.layers[1].id.clone(), mask: 0, forward: true, from: 0, total: 2, merged: 0, points, offset: (0.0, 0.0), undo_main: None, kept: false });
        let steps = s.history.steps().0;
        poll(&egui::Context::default(), &mut s);
        assert!(!s.surface.busy());
        assert_eq!(s.history.steps().0, steps + 1, "one undo step");
        assert_eq!(s.status, "Tracked the surface forward through 2 frames: the mask's Mask Path is keyed at each.");
        let l = &s.scene.layers[1];
        for (t, shift) in [(0.0, 0.0), (1.0, 10.0), (2.0, 20.0)] {
            let at = maskshapes::point(&maskshapes::points_at(l, 0, t)[0], "p");
            assert!((at.0 - (-40.0 + shift)).abs() < 1e-9 && (at.1 + 30.0).abs() < 1e-9, "frame {t}: {at:?}");
        }
        s.undo();
        assert!(!keyed_at(&s.scene.layers[1], 0, 1));
    }
}
