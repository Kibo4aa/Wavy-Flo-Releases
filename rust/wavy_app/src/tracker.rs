//! The Tracker (main.cpp's openTracker, startTracking, pollTracking,
//! applyTrackMotion, stabilizeTrack): the work behind the Properties panel's
//! Tracker tab. Track points on a
//! video layer, each a patch of its footage followed forward or back from
//! the playhead on a thread of its own; a point's box dragged in the viewer
//! to place it; another layer carried with the point (Apply Motion), or the
//! footage held still on it (Stabilize).

use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Duration;

use eframe::egui::{self, Align2, Color32, FontId, Painter, Pos2, Shape, Stroke, Vec2};
use wavy_core::edit::{self, TrackPoint, TrackSample};
use wavy_core::project::frame::Frames;
use wavy_core::project::transform::Transform;
use wavy_core::project::{Scene, Wtf8};
use wavy_script::tracking::{self, TrackJob, TrackRun};

use crate::app::State;

/// A run under way.
struct Running {
    run: Arc<TrackRun>,
    layer: Wtf8,
    point: usize,
    merged: usize,
    lowest: f64,
}

#[derive(Default)]
pub struct Tracker {
    /// The point the buttons work on.
    pub active: usize,
    pub status: String,
    running: Option<Running>,
    /// The layer Apply Motion carries, or one of the tracked layer's own
    /// masks ("#mask:n").
    pub(crate) target: Option<Wtf8>,
    /// The second point, which turns and sizes what is carried; None for none.
    pub(crate) second: Option<usize>,
    /// Turn and Scale unticked (both are ticked to begin with).
    pub(crate) no_turn: bool,
    pub(crate) no_scale: bool,
}

impl Tracker {
    pub fn busy(&self) -> bool {
        self.running.is_some()
    }

    /// stopTracking.
    pub fn stop(&self) {
        if let Some(r) = &self.running {
            r.run.cancel.store(true, Ordering::Relaxed);
        }
    }
}

/// trackedLayerIndex: the chosen layer, if it is a video.
pub fn tracked(s: &State) -> Option<usize> {
    s.chosen.filter(|&i| i < s.scene.layers.len() && s.scene.layers[i].kind == "video")
}

/// openTracker (Layer > Track Motion): the Tracker tab for the chosen video
/// layer, a first point put on it when it has none.
pub fn open(s: &mut State) {
    let Some(li) = tracked(s) else {
        s.status = "Select a video layer to track motion in it.".into();
        return;
    };
    if s.scene.layers[li].tracks.is_empty() {
        add_point(s);
    }
    s.drawers.properties.tab = crate::properties::Tab::Tracker;
    s.drawers.reveal("properties");
}

/// addTrackPoint: a new point, in the middle of the footage, each a step
/// to the side of the last.
pub fn add_point(s: &mut State) {
    let Some(li) = tracked(s).filter(|_| !s.tracker.busy()) else { return };
    let frame = (s.scene.frame - s.scene.layers[li].start).round();
    let n = edit::layer_tracks(&s.scene.layers[li]).len();
    s.change(|scene| {
        let l = Arc::make_mut(&mut scene.layers[li]);
        let mut points = edit::layer_tracks(l);
        let mut point = TrackPoint { name: Wtf8::from(format!("Track Point {}", n + 1)), ..TrackPoint::default() };
        point.samples.push(TrackSample { frame, x: (n % 5) as f64 * 70.0, y: (n / 5) as f64 * 70.0, confidence: 1.0 });
        points.push(point);
        edit::set_layer_tracks(l, &points);
    });
    s.tracker.active = n;
    s.tracker.status.clear();
}

/// removeTrackPoint.
pub(crate) fn remove_point(s: &mut State) {
    let Some(li) = tracked(s).filter(|_| !s.tracker.busy()) else { return };
    let active = s.tracker.active;
    if active >= edit::layer_tracks(&s.scene.layers[li]).len() {
        return;
    }
    s.change(|scene| {
        let l = Arc::make_mut(&mut scene.layers[li]);
        let mut points = edit::layer_tracks(l);
        points.remove(active);
        edit::set_layer_tracks(l, &points);
    });
    s.tracker.active = active.saturating_sub(1);
    s.tracker.status.clear();
}

/// startTracking: the active point followed forward (or back) from the
/// playhead; what was tracked beyond it, that way, is let go first.
pub(crate) fn start(s: &mut State, forward: bool) {
    let Some(li) = tracked(s).filter(|_| !s.tracker.busy()) else { return };
    let active = s.tracker.active;
    let l = s.scene.layers[li].clone();
    let points = edit::layer_tracks(&l);
    let Some(point) = points.get(active).filter(|p| !p.samples.is_empty()) else { return };
    let path = l.path.to_string();
    if path.is_empty() || !std::path::Path::new(&path).exists() {
        s.tracker.status = "The footage for this layer cannot be found, so it cannot be tracked.".into();
        return;
    }
    let last = (l.duration.ceil() - 1.0).max(0.0);
    let frame = (s.scene.frame - l.start).round().clamp(0.0, last);
    let start = TrackSample { frame, x: point.at(frame).0, y: point.at(frame).1, confidence: point.sample_at(frame).map_or(1.0, |h| h.confidence) };
    let (feature, search) = (point.feature, point.search);
    s.change(|scene| {
        let l = Arc::make_mut(&mut scene.layers[li]);
        let mut points = edit::layer_tracks(l);
        let p = &mut points[active];
        p.samples.retain(|x| if forward { x.frame <= frame } else { x.frame >= frame });
        p.set(start);
        edit::set_layer_tracks(l, &points);
    });
    let job = TrackJob {
        path,
        source_offset_ms: l.source_offset_ms,
        source_duration_ms: l.source_duration_ms,
        fps: s.scene.fps,
        from_frame: frame,
        to_frame: if forward { frame.max(last) } else { 0.0 },
        start: (start.x, start.y),
        feature,
        search,
        lost_below: 0.0,
    };
    s.tracker.running = Some(Running { run: tracking::start_track(job), layer: l.id.clone(), point: active, merged: 0, lowest: 1.0 });
    s.tracker.status = if forward { "Tracking forward\u{2026}".into() } else { "Tracking backward\u{2026}".into() };
}

/// The point's Feature and Search Size, the area always 4 px or more the
/// wider.
pub(crate) fn set_sizes(s: &mut State, li: usize, index: usize, feature: i32, search: i32) {
    let l = Arc::make_mut(&mut s.scene.layers[li]);
    let mut points = edit::layer_tracks(l);
    if let Some(p) = points.get_mut(index) {
        p.feature = feature;
        p.search = search.max(feature + 4);
        edit::set_layer_tracks(l, &points);
    }
}

/// pollTracking: what the run has found merged into the point, and how it
/// ended said once it has.
pub fn poll(ctx: &egui::Context, s: &mut State) {
    let Some(running) = s.tracker.running.as_mut() else { return };
    let (fresh, error, done) = {
        let found = running.run.found.lock().unwrap_or_else(|e| e.into_inner());
        let fresh: Vec<TrackSample> = found.samples.iter().skip(running.merged).cloned().collect();
        (fresh, found.error.clone(), running.run.done.load(Ordering::Acquire))
    };
    running.merged += fresh.len();
    let (layer, point) = (running.layer.clone(), running.point);
    let Some(li) = s.scene.layers.iter().position(|l| l.id == layer) else {
        // The layer went (deleted, undone): nothing left to track into.
        running.run.cancel.store(true, Ordering::Relaxed);
        return;
    };
    if let Some(last) = fresh.last() {
        running.lowest = fresh.iter().fold(running.lowest, |m, x| m.min(x.confidence));
        let l = Arc::make_mut(&mut s.scene.layers[li]);
        let mut points = edit::layer_tracks(l);
        match points.get_mut(point) {
            Some(p) => {
                for sample in &fresh {
                    p.set(*sample);
                }
                edit::set_layer_tracks(l, &points);
                s.dirty = true;
                s.changes += 1;
                s.tracker.status = format!("Tracking\u{2026} frame {}, {} frames so far, match {:.2}", last.frame + s.scene.layers[li].start, running.merged, last.confidence);
            }
            None => running.run.cancel.store(true, Ordering::Relaxed),
        }
    }
    if !done {
        ctx.request_repaint_after(Duration::from_millis(50));
        return;
    }
    let Some(running) = s.tracker.running.take() else { return };
    let cancelled = running.run.cancel.load(Ordering::Relaxed);
    let count = running.merged;
    s.tracker.status = if !error.is_empty() {
        if count > 0 { format!("{count} frames tracked. {error}") } else { error }
    } else if cancelled {
        format!("Stopped after {count} frames.")
    } else {
        format!("Tracked {count} frames. The closest a match came to slipping: {:.2}.", running.lowest)
    };
    // Where it got to is where to look.
    if let Some(last) = edit::layer_tracks(&s.scene.layers[li]).get(point).and_then(|p| p.samples.last().copied()).filter(|_| count > 0) {
        let at = if let Some(f) = fresh.last() { f.frame } else { last.frame };
        s.scene.frame = (at + s.scene.layers[li].start).clamp(0.0, f64::from((s.scene.frames - 1).max(0)));
    }
}

/// moveTrackPoint: the point placed at `local` (the layer's own
/// coordinates) at the playhead.
pub fn move_point(s: &mut State, li: usize, index: usize, local: (f64, f64)) {
    let frame = (s.scene.frame - s.scene.layers[li].start).round();
    let l = Arc::make_mut(&mut s.scene.layers[li]);
    let mut points = edit::layer_tracks(l);
    if let Some(p) = points.get_mut(index) {
        p.set(TrackSample { frame, x: local.0, y: local.1, confidence: 1.0 });
        edit::set_layer_tracks(l, &points);
        s.changes += 1;
        s.dirty = true;
        s.tracker.status.clear();
    }
}

/// trackScreen: a point of the tracked layer's plane to the composition, its
/// own rotation, scale and anchor first.
pub fn plane(scene: &Scene, li: usize) -> Transform {
    let l = &scene.layers[li];
    let world = Frames::new(scene).world_transform(li, scene.frame);
    if tracking::has_main_transform(l) {
        tracking::main_transform(l).then(&world)
    } else {
        world
    }
}

/// The point whose box (3 px past the patch) is under the pointer, the
/// active one looked at first: which, and from the pointer to its middle.
pub fn box_under(scene: &Scene, li: usize, active: usize, pointer: Pos2, to_screen: &dyn Fn(f64, f64) -> Pos2) -> Option<(usize, Vec2)> {
    let l = &scene.layers[li];
    let points = edit::layer_tracks(l);
    let world = plane(scene, li);
    let screen = |px: f64, py: f64| {
        let (mx, my) = world.map(px, py);
        to_screen(mx, my)
    };
    let frame = scene.frame - l.start;
    std::iter::once(active).chain((0..points.len()).filter(|&i| i != active)).find_map(|i| {
        let p = points.get(i).filter(|p| !p.samples.is_empty())?;
        let (x, y) = p.at(frame);
        let h = f64::from(p.feature) / 2.0 + 3.0;
        let corners = [screen(x - h, y - h), screen(x + h, y - h), screen(x + h, y + h), screen(x - h, y + h)];
        // Inside a turned box: on the same side of all four edges.
        let side = |k: usize| {
            let (a, b) = (corners[k], corners[(k + 1) % 4]);
            (b.x - a.x) * (pointer.y - a.y) - (b.y - a.y) * (pointer.x - a.x)
        };
        let sides = [side(0), side(1), side(2), side(3)];
        let inside = sides.iter().all(|&v| v >= 0.0) || sides.iter().all(|&v| v <= 0.0);
        inside.then(|| (i, screen(x, y) - pointer))
    })
}

/// The track points drawn over the chosen video layer: each one's way, the
/// area it is looked for in (dashed) and the patch that is followed -- solid
/// where this frame has been tracked, dashed where it only holds the nearest
/// tracked place.
pub fn draw(painter: &Painter, s: &State, to_screen: &dyn Fn(f64, f64) -> Pos2) {
    let Some(li) = tracked(s).filter(|&i| !s.scene.layers[i].tracks.is_empty() && s.scene.layers[i].group_id == s.group) else { return };
    let l = &s.scene.layers[li];
    let world = plane(&s.scene, li);
    let screen = |px: f64, py: f64| {
        let (mx, my) = world.map(px, py);
        to_screen(mx, my)
    };
    let frame = s.scene.frame - l.start;
    for (n, p) in edit::layer_tracks(l).iter().enumerate() {
        if p.samples.is_empty() {
            continue;
        }
        let active = n == s.tracker.active;
        let colour = if active { Color32::from_rgb(0xFF, 0xD2, 0x4A) } else { Color32::from_rgb(0x7F, 0xD8, 0xFF) };
        let faint = Color32::from_rgba_unmultiplied(colour.r(), colour.g(), colour.b(), if active { 170 } else { 110 });
        let trail: Vec<Pos2> = p.samples.iter().map(|x| screen(x.x, x.y)).collect();
        if trail.len() > 1 {
            painter.add(Shape::line(trail.clone(), Stroke::new(1.0, faint)));
        }
        if trail.len() < 2000 {
            for &dot in &trail {
                painter.circle_filled(dot, 1.3, faint);
            }
        }
        let (x, y) = p.at(frame);
        let square = |size: i32| {
            let h = f64::from(size) / 2.0;
            vec![screen(x - h, y - h), screen(x + h, y - h), screen(x + h, y + h), screen(x - h, y + h)]
        };
        // Qt's dashes: four widths on, two off.
        let dashed = |mut corners: Vec<Pos2>, width: f32| {
            corners.push(corners[0]);
            painter.extend(Shape::dashed_line(&corners, Stroke::new(width, colour), 4.0 * width, 2.0 * width));
        };
        let search = square(p.search);
        let top_left = search.iter().fold(search[0], |a, b| a.min(*b));
        dashed(search, 1.0);
        let width = if active { 1.6 } else { 1.1 };
        if p.sample_at(frame.round()).is_some() {
            painter.add(Shape::closed_line(square(p.feature), Stroke::new(width, colour)));
        } else {
            dashed(square(p.feature), width);
        }
        let centre = screen(x, y);
        painter.line_segment([centre - Vec2::new(5.0, 0.0), centre + Vec2::new(5.0, 0.0)], Stroke::new(1.0, colour));
        painter.line_segment([centre - Vec2::new(0.0, 5.0), centre + Vec2::new(0.0, 5.0)], Stroke::new(1.0, colour));
        painter.text(top_left + Vec2::new(2.0, -1.0), Align2::LEFT_BOTTOM, p.name.to_string(), FontId::proportional(12.0), colour);
    }
}
