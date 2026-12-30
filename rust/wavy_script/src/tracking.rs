//! Motion tracking (tracker.cpp): a patch of footage followed from frame to
//! frame on a thread of its own, and a track used -- a layer carried with
//! the point, or the footage held still on it.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use wavy_core::edit::{inverse_affine, TrackPoint, TrackSample};
use wavy_core::keys;
use wavy_core::project::frame::Frames;
use wavy_core::project::transform::Transform;
use wavy_core::project::{slot, Scene, Wtf8};
use wavy_core::tracker::{match_patch, Luma};

/// One run of the tracker over a video layer, forward or back from a frame.
#[derive(Clone, Debug)]
pub struct TrackJob {
    pub path: String,
    pub source_offset_ms: f64,
    pub source_duration_ms: f64,
    pub fps: i32,
    /// Layer frames; `to_frame` below `from_frame` tracks backwards.
    pub from_frame: f64,
    pub to_frame: f64,
    /// Layer coordinates at `from_frame`.
    pub start: (f64, f64),
    pub feature: i32,
    pub search: i32,
    /// Below this the patch is taken as lost and the run stops there.
    pub lost_below: f64,
}

/// What a run has found so far, read while it runs.
#[derive(Default)]
pub struct TrackRun {
    pub cancel: AtomicBool,
    pub done: AtomicBool,
    pub found: Mutex<TrackFound>,
}

#[derive(Default, Clone)]
pub struct TrackFound {
    /// In the order found.
    pub samples: Vec<TrackSample>,
    pub error: String,
    /// The frame the patch was lost at, or -1.
    pub lost_at: f64,
}

struct Grey {
    width: i32,
    height: i32,
    pixels: Vec<u8>,
}

impl Grey {
    fn luma(&self) -> Luma<'_> {
        Luma { width: self.width, height: self.height, pixels: &self.pixels }
    }
}

/// lumaOf: a frame in grey, (77 R + 150 G + 29 B) >> 8.
#[cfg(any(windows, target_vendor = "apple", target_os = "android"))]
fn grey_of(p: &wavy_media::Picture) -> Grey {
    let (w, h) = (p.width as usize, p.height as usize);
    let mut pixels = vec![0u8; w * h];
    for (o, px) in pixels.iter_mut().zip(p.data.chunks_exact(4)) {
        // Footage comes as BGRA.
        *o = ((77 * u32::from(px[2]) + 150 * u32::from(px[1]) + 29 * u32::from(px[0])) >> 8) as u8;
    }
    Grey { width: w as i32, height: h as i32, pixels }
}

fn source_time(job: &TrackJob, frame: f64) -> i64 {
    ((job.source_offset_ms + frame * 1000.0 / f64::from(job.fps.max(1))) * 10000.0).round() as i64
}

/// collectFrames: the pictures on screen at `times` (ascending, 100 ns),
/// decoded in one pass, each handed over in grey.
#[cfg(any(windows, target_vendor = "apple", target_os = "android"))]
fn collect_frames(media: &mut wavy_media::native::Media, job: &TrackJob, times: &[i64], run: &TrackRun, using: &mut dyn FnMut(usize, Grey) -> bool) -> Result<bool, String> {
    if times.is_empty() {
        return Ok(true);
    }
    let mut next = 0usize;
    let mut held: Option<Grey> = None;
    let mut stopped = false;
    const SLACK: i64 = 5000;
    let opened = media
        .read_video(&job.path, times[0], &mut |timestamp, picture| {
            if run.cancel.load(Ordering::Relaxed) {
                stopped = true;
                return false;
            }
            while next < times.len() && times[next] + SLACK < timestamp {
                let grey = match &held {
                    Some(g) => Grey { width: g.width, height: g.height, pixels: g.pixels.clone() },
                    None => grey_of(picture),
                };
                if !using(next, grey) {
                    stopped = true;
                    return false;
                }
                next += 1;
            }
            held = Some(grey_of(picture));
            next < times.len()
        })
        .map_err(|e| format!("{e:?}"))?;
    if !opened {
        return Err("The footage has no video the tracker can read".into());
    }
    // The footage ran out first: what was last on screen stays there.
    while !stopped && next < times.len() {
        let Some(g) = &held else { break };
        if !using(next, Grey { width: g.width, height: g.height, pixels: g.pixels.clone() }) {
            return Ok(false);
        }
        next += 1;
    }
    Ok(!stopped)
}

/// runTrack.
pub fn run_track(job: &TrackJob, run: &TrackRun) {
    #[cfg(any(windows, target_vendor = "apple", target_os = "android"))]
    if let Err(why) = track(job, run) {
        run.found.lock().unwrap_or_else(|e| e.into_inner()).error = why;
    }
    #[cfg(not(any(windows, target_vendor = "apple", target_os = "android")))]
    {
        run.found.lock().unwrap_or_else(|e| e.into_inner()).error = "Tracking needs Windows or macOS".into();
    }
    run.done.store(true, Ordering::Release);
}

#[cfg(any(windows, target_vendor = "apple", target_os = "android"))]
fn track(job: &TrackJob, run: &TrackRun) -> Result<(), String> {
    let direction = if job.to_frame >= job.from_frame { 1.0 } else { -1.0 };
    let mut frames = Vec::new();
    let mut f = job.from_frame.round();
    while if direction > 0.0 { f <= job.to_frame + 1e-9 } else { f >= job.to_frame - 1e-9 } {
        if f < 0.0 {
            break;
        }
        if job.source_duration_ms > 0.0 && job.source_offset_ms + f * 1000.0 / f64::from(job.fps.max(1)) >= job.source_duration_ms {
            break;
        }
        frames.push(f);
        f += direction;
    }
    if frames.len() < 2 {
        return Ok(());
    }
    let mut media = wavy_media::native::Media::new().map_err(|e| format!("{e:?}"))?;
    let mut reference: Option<Grey> = None;
    let mut previous: Option<Grey> = None;
    let (mut reference_at, mut previous_at, mut velocity) = ((0.0, 0.0), (0.0, 0.0), (0.0, 0.0));
    let mut step = |frame: f64, luma: Grey| -> bool {
        if run.cancel.load(Ordering::Relaxed) {
            return false;
        }
        let centre = (f64::from(luma.width) / 2.0, f64::from(luma.height) / 2.0);
        let Some(prev) = &previous else {
            // The frame the point was put on: what every later match is held to.
            reference_at = (job.start.0 + centre.0, job.start.1 + centre.1);
            previous_at = reference_at;
            reference = Some(Grey { width: luma.width, height: luma.height, pixels: luma.pixels.clone() });
            previous = Some(luma);
            return true;
        };
        let guess = (previous_at.0 + velocity.0, previous_at.1 + velocity.1);
        let mut found = match_patch(&prev.luma(), previous_at, job.feature, &luma.luma(), guess, job.search, None);
        if found.found != 0 {
            if let Some(r) = &reference {
                let held = match_patch(&r.luma(), reference_at, job.feature, &luma.luma(), (found.x, found.y), job.feature + 7, None);
                let apart = ((held.x - found.x).powi(2) + (held.y - found.y).powi(2)).sqrt();
                if held.found != 0 && held.score > 0.85 && apart < 3.0 {
                    found.x = held.x;
                    found.y = held.y;
                    found.score = found.score.max(held.score);
                }
            }
        }
        if found.found == 0 || found.score < job.lost_below {
            let mut f = run.found.lock().unwrap_or_else(|e| e.into_inner());
            f.lost_at = frame;
            f.error = format!(
                "Lost the point at frame {} (match {:.2}). Move it back onto the feature and track on from there.",
                wavy_core::edit::qt_g(frame),
                if found.found != 0 { found.score } else { 0.0 }
            );
            return false;
        }
        velocity = (found.x - previous_at.0, found.y - previous_at.1);
        previous_at = (found.x, found.y);
        previous = Some(luma);
        let mut f = run.found.lock().unwrap_or_else(|e| e.into_inner());
        f.samples.push(TrackSample { frame, x: found.x - centre.0, y: found.y - centre.1, confidence: found.score.clamp(0.0, 1.0) });
        true
    };
    if direction > 0.0 {
        let times: Vec<i64> = frames.iter().map(|&f| source_time(job, f)).collect();
        collect_frames(&mut media, job, &times, run, &mut |i, luma| step(frames[i], luma))?;
    } else {
        // Footage only decodes forwards: back in pieces, each decoded
        // forwards and then walked backwards.
        const PIECE: usize = 24;
        let mut i = 0;
        while i < frames.len() && !run.cancel.load(Ordering::Relaxed) {
            let end = frames.len().min(i + PIECE);
            let times: Vec<i64> = (i..end).rev().map(|k| source_time(job, frames[k])).collect();
            let mut pictures: Vec<Option<Grey>> = (i..end).map(|_| None).collect();
            let count = pictures.len();
            let whole = collect_frames(&mut media, job, &times, run, &mut |at, luma| {
                pictures[count - 1 - at] = Some(luma);
                true
            })?;
            if !whole {
                break;
            }
            let mut going = true;
            for (k, picture) in (i..end).zip(pictures) {
                let Some(picture) = picture else { break };
                going = step(frames[k], picture);
                if !going {
                    break;
                }
            }
            if !going {
                break;
            }
            i = end;
        }
    }
    Ok(())
}

/// A run started on a thread of its own.
pub fn start_track(job: TrackJob) -> Arc<TrackRun> {
    let run = Arc::new(TrackRun { found: Mutex::new(TrackFound { lost_at: -1.0, ..Default::default() }), ..Default::default() });
    let running = run.clone();
    std::thread::spawn(move || run_track(&job, &running));
    run
}

pub fn main_transform(l: &wavy_core::project::Layer) -> Transform {
    let mut t = Transform::identity();
    t.rotate(l.main_rotation);
    t.scale(l.main_scale_x, l.main_scale_y);
    t.translate(-l.main_anchor_x, -l.main_anchor_y);
    t
}

pub fn has_main_transform(l: &wavy_core::project::Layer) -> bool {
    l.main_scale_x != 1.0 || l.main_scale_y != 1.0 || l.main_rotation != 0.0 || l.main_anchor_x != 0.0 || l.main_anchor_y != 0.0
}

/// compositionPoint: where a point of the layer lands in the composition.
pub fn composition_point(frames: &Frames, l: &wavy_core::project::Layer, li: usize, comp_frame: f64, local: (f64, f64)) -> (f64, f64) {
    let mut t = frames.world_transform(li, comp_frame);
    if has_main_transform(l) {
        t = main_transform(l).then(&t);
    }
    t.map(local.0, local.1)
}

/// inParentSpace: the same point in the space a layer's Position is written in.
fn in_parent_space(frames: &Frames, li: usize, comp_frame: f64, point: (f64, f64)) -> (f64, f64) {
    match inverse_affine(&frames.parent_transform(li, comp_frame)) {
        Some(back) => back.map(point.0, point.1),
        None => point,
    }
}

fn clamp_to_track(point: &TrackPoint, layer_frame: f64) -> f64 {
    let first = point.samples.first().map_or(0.0, |s| s.frame);
    let last = point.samples.last().map_or(0.0, |s| s.frame);
    layer_frame.clamp(first, last.max(first))
}

/// applyTrackToLayer: Position keys for `target` that carry it with the
/// point, as it is now relative to the point at `reference` (a frame of the
/// Main). How many keys were set.
pub fn apply_track_to_layer(s: &mut Scene, tracked: usize, point: &TrackPoint, target: usize, reference_frame: f64) -> i32 {
    apply_track_to_pair(s, tracked, point, target, reference_frame, None, false, false)
}

/// The same with a second point: the layer rides on the pair as a card laid on
/// them would, its Rotation keyed as the line from `point` to `second` turns
/// (`turn`) and its Scale as the line stretches (`scale`), about the first
/// point, from how it is at `reference`. Position alone when there is no
/// second point, or it lies on the first.
#[allow(clippy::too_many_arguments)]
pub fn apply_track_to_pair(s: &mut Scene, tracked: usize, point: &TrackPoint, target: usize, reference_frame: f64, second: Option<&TrackPoint>, mut turn: bool, mut scale: bool) -> i32 {
    if tracked >= s.layers.len() || target >= s.layers.len() || tracked == target || point.samples.is_empty() {
        return 0;
    }
    struct Placed {
        frame: f64,
        at: (f64, f64),
        angle: f64,
        factor: f64,
    }
    let second = second.filter(|p| !p.samples.is_empty());
    let (placed, offset, rotation0, scale0) = {
        let frames = Frames::new(s);
        let video = &s.layers[tracked];
        let layer = &s.layers[target];
        let reference = clamp_to_track(point, reference_frame - video.start);
        let reference_comp = video.start + reference;
        // Both points where the layer's Position is written, at a frame of the footage.
        let in_parent = |p: &TrackPoint, layer_frame: f64| {
            let comp = video.start + layer_frame;
            in_parent_space(&frames, target, comp, composition_point(&frames, video, tracked, comp, p.at(layer_frame)))
        };
        // The line from the point to the second one, as it is at the frame chosen.
        let line0 = second.map_or((0.0, 0.0), |p| {
            let (b, a) = (in_parent(p, reference), in_parent(point, reference));
            (b.0 - a.0, b.1 - a.1)
        });
        let length0 = line0.0.hypot(line0.1);
        if !(length0 > 1e-6) {
            turn = false;
            scale = false;
        }
        // Where the layer sits now against the point -- and how it is turned
        // and sized -- kept all the way along.
        let t0 = reference_comp - layer.start;
        let value = |p: usize| frames.value(target, p as i32, t0);
        let anchor0 = in_parent(point, reference);
        let offset = (value(slot::POSITION_X) - anchor0.0, value(slot::POSITION_Y) - anchor0.1);
        let rotation0 = value(slot::ROTATION);
        let scale0 = (value(slot::SCALE_X), value(slot::SCALE_Y));
        let mut placed: Vec<Placed> = point
            .samples
            .iter()
            .map(|sample| {
                let mut k = Placed { frame: video.start + sample.frame - layer.start, at: in_parent(point, sample.frame), angle: 0.0, factor: 1.0 };
                if let Some(p) = second.filter(|_| turn || scale) {
                    let b = in_parent(p, sample.frame);
                    let line = (b.0 - k.at.0, b.1 - k.at.1);
                    // The turn from the chosen frame's line to this one, -pi to
                    // pi; made continuous below so a full turn keeps turning.
                    k.angle = (line0.0 * line.1 - line0.1 * line.0).atan2(line0.0 * line.0 + line0.1 * line.1);
                    k.factor = line.0.hypot(line.1) / length0;
                }
                k
            })
            .collect();
        if turn && !placed.is_empty() {
            use std::f64::consts::PI;
            for i in 1..placed.len() {
                while placed[i].angle - placed[i - 1].angle > PI {
                    placed[i].angle -= 2.0 * PI;
                }
                while placed[i].angle - placed[i - 1].angle < -PI {
                    placed[i].angle += 2.0 * PI;
                }
            }
            // Nought at the frame chosen, whatever turns came before it.
            let mut nearest = 0;
            for i in 1..placed.len() {
                if (placed[i].frame - t0).abs() < (placed[nearest].frame - t0).abs() {
                    nearest = i;
                }
            }
            let whole = 2.0 * PI * (placed[nearest].angle / (2.0 * PI)).round();
            placed.iter_mut().for_each(|k| k.angle -= whole);
        }
        (placed, offset, rotation0, scale0)
    };
    let layer = Arc::make_mut(&mut s.layers[target]);
    let mut cleared = vec![slot::POSITION_X, slot::POSITION_Y];
    if turn {
        cleared.push(slot::ROTATION);
    }
    if scale {
        cleared.extend([slot::SCALE_X, slot::SCALE_Y]);
    }
    for &p in &cleared {
        layer.p[p].keys.edit(|list| list.clear());
    }
    for k in &placed {
        let (angle, factor) = (if turn { k.angle } else { 0.0 }, if scale { k.factor } else { 1.0 });
        let (c, n) = (angle.cos() * factor, angle.sin() * factor);
        let carried = (offset.0 * c - offset.1 * n, offset.0 * n + offset.1 * c);
        let mut set = |p: usize, v: f64| {
            layer.p[p].keys.edit(|list| keys::set(list, k.frame, v));
        };
        set(slot::POSITION_X, k.at.0 + carried.0);
        set(slot::POSITION_Y, k.at.1 + carried.1);
        if turn {
            set(slot::ROTATION, rotation0 + angle * 180.0 / std::f64::consts::PI);
        }
        if scale {
            set(slot::SCALE_X, scale0.0 * factor);
            set(slot::SCALE_Y, scale0.1 * factor);
        }
    }
    placed.len() as i32
}

/// Track Mask (applyTrackToMask): Mask Offset keys for one of the tracked
/// layer's own masks that carry it with the point from where it is at
/// `reference` (a frame of the Main). How many keys were set.
pub fn apply_track_to_mask(s: &mut Scene, tracked: usize, point: &TrackPoint, mask: usize, reference_frame: f64) -> i32 {
    if tracked >= s.layers.len() || point.samples.is_empty() || mask >= s.layers[tracked].masks.len() {
        return 0;
    }
    let reference = clamp_to_track(point, reference_frame - s.layers[tracked].start);
    // Both curves made before either is held: adding one can move the other.
    let (x_at, y_at) = {
        let video = Arc::make_mut(&mut s.layers[tracked]);
        let x = video.add_extra(&Wtf8::from(format!("Mask/{mask}/offsetX").as_str()), 0.0);
        (x, video.add_extra(&Wtf8::from(format!("Mask/{mask}/offsetY").as_str()), 0.0))
    };
    // Where the mask is now is where it stays against the point.
    let keep = {
        let frames = Frames::new(s);
        (frames.value(tracked, x_at as i32, reference), frames.value(tracked, y_at as i32, reference))
    };
    let video = Arc::make_mut(&mut s.layers[tracked]);
    // Masks are drawn in the layer's own space, before its Main Transform;
    // the track is found in the footage, after it.
    let main = if has_main_transform(video) { main_transform(video) } else { Transform::identity() };
    let (rx, ry) = point.at(reference);
    let from = main.map(rx, ry);
    for (at, kept, axis) in [(x_at, keep.0, 0), (y_at, keep.1, 1)] {
        let Some(p) = video.at_mut(at) else { continue };
        p.keys.edit(|list| list.clear());
        for sample in &point.samples {
            let to = main.map(sample.x, sample.y);
            let moved = if axis == 0 { to.0 - from.0 } else { to.1 - from.1 };
            p.keys.edit(|list| keys::set(list, sample.frame, kept + moved));
        }
    }
    point.samples.len() as i32
}

/// stabilizeWithTrack: Anchor keys on the tracked layer that hold the point
/// where it is at `reference` (a frame of the Main).
pub fn stabilize_with_track(s: &mut Scene, tracked: usize, point: &TrackPoint, reference_frame: f64) -> i32 {
    if tracked >= s.layers.len() || point.samples.is_empty() || s.layers[tracked].three_d {
        return 0;
    }
    let pinned = {
        let frames = Frames::new(s);
        let video = &s.layers[tracked];
        let reference = clamp_to_track(point, reference_frame - video.start);
        let reference_comp = video.start + reference;
        in_parent_space(&frames, tracked, reference_comp, composition_point(&frames, video, tracked, reference_comp, point.at(reference)))
    };
    let video = std::sync::Arc::make_mut(&mut s.layers[tracked]);
    let main = if has_main_transform(video) { main_transform(video) } else { Transform::identity() };
    for p in [slot::POSITION_X, slot::POSITION_Y, slot::ANCHOR_X, slot::ANCHOR_Y] {
        video.p[p].keys.edit(|list| list.clear());
    }
    for sample in &point.samples {
        let anchor = main.map(sample.x, sample.y);
        video.p[slot::ANCHOR_X].keys.edit(|list| keys::set(list, sample.frame, anchor.0));
        video.p[slot::ANCHOR_Y].keys.edit(|list| keys::set(list, sample.frame, anchor.1));
    }
    video.p[slot::POSITION_X].base = pinned.0 - video.main_x;
    video.p[slot::POSITION_Y].base = pinned.1 - video.main_y;
    point.samples.len() as i32
}

#[cfg(test)]
mod tests {
    use super::*;
    use wavy_core::project::{Json, Layer};

    fn layer(kind: &str, duration: f64, start: f64) -> Layer {
        let mut l = Layer::new();
        l.kind = kind.into();
        l.duration = duration;
        l.start = start;
        l
    }

    fn set(l: &mut Layer, values: &[(usize, f64)]) {
        for &(p, v) in values {
            l.p[p].base = v;
        }
    }

    /// tracker_checks.cpp: with a second point the title rides on the pair as
    /// a card laid on them would, two-thirds of a turn without a jump back.
    #[test]
    fn a_second_point_turns_and_sizes_what_is_carried() {
        let mut video = layer("video", 120.0, 3.0);
        set(&mut video, &[(slot::POSITION_X, 900.0), (slot::POSITION_Y, 500.0), (slot::SCALE_X, 1.5), (slot::SCALE_Y, 1.5), (slot::ROTATION, 10.0)]);
        let mut title = layer("text", 120.0, 0.0);
        set(&mut title, &[(slot::POSITION_X, 1000.0), (slot::POSITION_Y, 400.0), (slot::SCALE_X, 0.8), (slot::SCALE_Y, 0.6), (slot::ROTATION, 5.0), (slot::ANCHOR_X, 12.0), (slot::ANCHOR_Y, -7.0)]);
        let mut scene = Scene::default();
        (scene.width, scene.height) = (1920, 1080);
        scene.layers = vec![Arc::new(title), Arc::new(video)];
        let (mut first, mut second) = (TrackPoint::default(), TrackPoint::default());
        for f in 0..=80 {
            let f = f64::from(f);
            let a = (-40.0 + 2.5 * f, 30.0 - 1.2 * f);
            let (angle, length) = (0.07 * f, 70.0 * (1.0 + 0.01 * f));
            first.samples.push(TrackSample { frame: f, x: a.0, y: a.1, confidence: 1.0 });
            second.samples.push(TrackSample { frame: f, x: a.0 + angle.cos() * length, y: a.1 + angle.sin() * length, confidence: 1.0 });
        }
        let on_screen = |s: &Scene, frame: f64, at: (f64, f64)| Frames::new(s).world_transform(1, s.layers[1].start + frame).map(at.0, at.1);
        let spot_at = |s: &Scene, comp: f64| Frames::new(s).world_transform(0, comp).map(30.0, -20.0);
        // Picked at Main frame 23, the footage's frame 20.
        let mut carried = scene.clone();
        let spot0 = spot_at(&carried, 23.0);
        assert_eq!(apply_track_to_pair(&mut carried, 1, &first, 0, 23.0, Some(&second), true, true), 81);
        let a0 = on_screen(&carried, 20.0, first.at(20.0));
        let b0 = on_screen(&carried, 20.0, second.at(20.0));
        let u0 = (b0.0 - a0.0, b0.1 - a0.1);
        let mut worst = 0.0f64;
        for sample in &first.samples {
            let f = sample.frame;
            let a = on_screen(&carried, f, first.at(f));
            let b = on_screen(&carried, f, second.at(f));
            let u = (b.0 - a.0, b.1 - a.1);
            let angle = (u0.0 * u.1 - u0.1 * u.0).atan2(u0.0 * u.0 + u0.1 * u.1);
            let k = u.0.hypot(u.1) / u0.0.hypot(u0.1);
            let d = (spot0.0 - a0.0, spot0.1 - a0.1);
            let expected = (a.0 + (d.0 * angle.cos() - d.1 * angle.sin()) * k, a.1 + (d.0 * angle.sin() + d.1 * angle.cos()) * k);
            let got = spot_at(&carried, 3.0 + f);
            worst = worst.max((got.0 - expected.0).hypot(got.1 - expected.1));
        }
        assert!(worst < 1e-6, "{worst}");
        let t = &carried.layers[0];
        let turned = t.p[slot::ROTATION].keyed_at(83.0) - 5.0;
        assert!((turned - 0.07 * 60.0 * 180.0 / std::f64::consts::PI).abs() < 1e-6, "{turned}");
        assert!((t.p[slot::ROTATION].keyed_at(23.0) - 5.0).abs() < 1e-9);
        assert!((t.p[slot::SCALE_X].keyed_at(83.0) - 0.8 * 1.8 / 1.2).abs() < 1e-9);
        assert!((t.p[slot::SCALE_Y].keyed_at(83.0) - 0.6 * 1.8 / 1.2).abs() < 1e-9);

        // Turn alone leaves Scale as it was; a pair on one spot carries Position only.
        let mut turning = scene.clone();
        apply_track_to_pair(&mut turning, 1, &first, 0, 23.0, Some(&second), true, false);
        assert!(!turning.layers[0].p[slot::ROTATION].keys.is_empty() && turning.layers[0].p[slot::SCALE_X].keys.is_empty());
        let mut on_one = scene.clone();
        apply_track_to_pair(&mut on_one, 1, &first, 0, 23.0, Some(&first), true, true);
        assert!(on_one.layers[0].p[slot::ROTATION].keys.is_empty() && on_one.layers[0].p[slot::SCALE_X].keys.is_empty());
        assert_eq!(on_one.layers[0].p[slot::POSITION_X].keys.len(), 81);
    }

    /// tracker_checks.cpp: Track Mask keys the offset so the mask stays where
    /// it was at the frame picked, and moves with the point.
    #[test]
    fn track_mask_keys_the_masks_offset() {
        let mut plate = layer("image", 60.0, 4.0);
        set(&mut plate, &[(slot::POSITION_X, 320.0), (slot::POSITION_Y, 180.0)]);
        plate.masks = vec![Json::Bool(true), Json::Bool(true)];
        let mut scene = Scene::default();
        scene.layers = vec![Arc::new(plate)];
        let mut point = TrackPoint::default();
        for f in 0..=30 {
            let f = f64::from(f);
            point.samples.push(TrackSample { frame: f, x: -30.0 + 5.0 * f, y: 10.0 + 2.0 * f, confidence: 1.0 });
        }
        let offset = |s: &Scene, mask: usize, frame: f64| {
            let l = &s.layers[0];
            let value = |axis: &str| l.find_extra(&Wtf8::from(format!("Mask/{mask}/offset{axis}").as_str())).map_or(0.0, |at| Frames::new(s).value(0, at as i32, frame));
            (value("X"), value("Y"))
        };
        assert_eq!(apply_track_to_mask(&mut scene, 0, &point, 1, 10.0), 31);
        assert!(offset(&scene, 1, 6.0).0.hypot(offset(&scene, 1, 6.0).1) < 1e-9);
        assert!((offset(&scene, 1, 16.0).0 - 50.0).abs() < 1e-9 && (offset(&scene, 1, 16.0).1 - 20.0).abs() < 1e-9);
        assert_eq!(offset(&scene, 0, 16.0), (0.0, 0.0));
        assert_eq!(apply_track_to_mask(&mut scene, 0, &point, 2, 10.0), 0);
        // A mask moved by hand first is kept where it was against the point.
        let at = scene.layers[0].find_extra(&Wtf8::from("Mask/1/offsetX")).unwrap();
        let x = Arc::make_mut(&mut scene.layers[0]).at_mut(at).unwrap();
        x.keys.edit(|list| list.clear());
        x.base = 7.0;
        apply_track_to_mask(&mut scene, 0, &point, 1, 10.0);
        assert!((offset(&scene, 1, 16.0).0 - 57.0).abs() < 1e-9 && (offset(&scene, 1, 16.0).1 - 20.0).abs() < 1e-9);
    }
}
