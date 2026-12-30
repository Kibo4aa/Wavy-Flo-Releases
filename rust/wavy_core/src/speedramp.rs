//! Layer > Time > Speed Ramp (main.cpp's `rampTimeRemap`, `speedRampCore` and
//! the helpers they stand on).
//!
//! The footage slows down or speeds up about a frame -- the playhead, each
//! of the Main's markers or each of the layer's own -- and back again, by
//! changing the keys of Time Remap: a hold at the speed asked for, a ramp
//! to it and a ramp away from it, the picture at each mark kept where it is.

use std::sync::Arc;

use crate::keyframes::Point;
use crate::keys::{self, Ease, Key};
use crate::project::{slot, Json, Property, Scene};

/// A speed that changes in straight lines: (layer frame, footage seconds a
/// frame) points in frame order -- two at one frame a sudden change -- level
/// before the first and after the last.
#[derive(Clone, Copy, Debug)]
struct RampPoint {
    frame: f64,
    speed: f64,
}

/// The speed at `t`: as it arrives there, or (`leaving`) as it goes on.
fn ramp_speed_at(points: &[RampPoint], t: f64, leaving: bool) -> f64 {
    let mut j = 0;
    if leaving {
        j = points.len();
        while j > 0 && points[j - 1].frame > t {
            j -= 1;
        }
    } else {
        while j < points.len() && points[j].frame < t {
            j += 1;
        }
    }
    if j == 0 {
        return points[0].speed;
    }
    if j == points.len() {
        return points[points.len() - 1].speed;
    }
    let (a, b) = (points[j - 1], points[j]);
    a.speed + (b.speed - a.speed) * (t - a.frame) / (b.frame - a.frame)
}

/// The footage gone by from layer frame `from` to `to`, exactly: the speed is
/// straight between the points.
fn ramp_travel(points: &[RampPoint], from: f64, to: f64) -> f64 {
    if to < from {
        return -ramp_travel(points, to, from);
    }
    let mut cuts = vec![from];
    cuts.extend(points.iter().map(|p| p.frame).filter(|&f| f > from && f < to));
    cuts.push(to);
    let mut travel = 0.0;
    for i in 1..cuts.len() {
        travel += (ramp_speed_at(points, cuts[i - 1], true) + ramp_speed_at(points, cuts[i], false)) * 0.5 * (cuts[i] - cuts[i - 1]);
    }
    travel
}

/// A key at `frame` on the curve as it plays, the curve's shape either side
/// of it kept.
fn key_on_curve(p: &mut Property, frame: f64) {
    if p.keys.keys().iter().any(|k| (k.frame - frame).abs() < 0.001) {
        return;
    }
    let value = p.keyed_at(frame);
    p.keys.edit(|list| {
        for i in 0..list.len().saturating_sub(1) {
            let (a, b) = (list.keys()[i], list.keys()[i + 1]);
            if frame > a.frame && frame < b.frame {
                // A curve is split where it is; a straight line or a hold is two of the same.
                let straight = a.ease.kind == keys::KIND_LINEAR && !a.custom;
                if a.ease.kind != keys::KIND_HOLD && !straight && keys::split_segment(list, i as i32, frame) >= 0 {
                    return;
                }
                list.insert(i + 1, Key { frame, value, ease: a.ease, ..Key::default() });
                return;
            }
        }
        // Before the first key or after the last, where the curve is level.
        let key = Key { frame, value, ..Key::default() };
        if list.is_empty() || frame < list.keys()[0].frame {
            list.insert(0, key);
            return;
        }
        let last = list.len() - 1;
        let held = &mut list.keys_mut()[last];
        held.ease = Ease::LINEAR;
        held.custom = false;
        held.absolute = false;
        list.push(key);
    });
}

/// Time Remap's keys changed so the footage plays at `speed` (footage seconds
/// a frame) about each of the layer frames `marks` -- held `hold` frames
/// there, reached and left over `ramp` frames -- the picture at each kept
/// where it is. Between two marks the footage speeds up or slows down to keep
/// up; before the first and after the last it plays as it did, earlier or
/// later. With `to_end` (one mark) the speed is reached at the mark and kept
/// to `last`, the layer's last frame. False when nothing would change.
pub fn ramp_time_remap(remap: &mut Property, last: f64, mut marks: Vec<f64>, speed: f64, ramp: i32, hold: i32, to_end: bool) -> bool {
    marks.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    marks.dedup();
    marks.retain(|&m| m >= 0.0 && m <= last);
    if marks.is_empty() || remap.keys.is_empty() || (to_end && marks.len() != 1) {
        return false;
    }
    let ramp = f64::from(ramp.max(0));
    let hold = if to_end { 0.0 } else { f64::from(hold.max(0)) };
    remap.keys.edit(|list| {
        list.keys_mut().sort_by(|a, b| a.frame.partial_cmp(&b.frame).unwrap_or(std::cmp::Ordering::Equal));
    });
    // The hold before each mark and after it.
    let hold_before = (hold / 2.0).floor();
    let hold_after = hold - hold_before;
    let reached = marks[0] - hold_before;
    let begin = reached - ramp;
    let finish = if to_end { last } else { marks[marks.len() - 1] + hold_after + ramp };
    let (lo, hi) = (begin.max(0.0), finish.min(last));
    if hi - lo < 0.5 {
        return false;
    }
    // How fast the footage plays now where the change begins and where it
    // ends: from just that side of it, exact for a curve of a speed changing
    // evenly.
    let slope_at = |remap: &Property, t: f64, from_left: bool| {
        let h = if from_left { -0.25 } else { 0.25 };
        let u = t + if from_left { -1e-9 } else { 1e-9 };
        (4.0 * remap.keyed_at(u + h) - 3.0 * remap.keyed_at(u) - remap.keyed_at(u + 2.0 * h)) / (2.0 * h)
    };
    let into = slope_at(remap, lo, lo > 0.0);
    let onward = slope_at(remap, hi, hi >= last);
    let kept: Vec<f64> = marks.iter().map(|&m| remap.keyed_at(m)).collect();
    let mut points = vec![RampPoint { frame: begin, speed: into }, RampPoint { frame: reached, speed }];
    for i in 0..marks.len() - 1 {
        // Between two marks: the hold, a ramp to the speed that keeps up, that
        // speed, a ramp back and the next hold -- squeezed where they are close.
        let gap = marks[i + 1] - marks[i];
        let (mut after, mut before, mut rise) = (hold_after, hold_before, ramp);
        if after + before + 2.0 * rise > gap {
            let fit = gap / (after + before + 2.0 * rise);
            after = (after * fit).floor();
            before = (before * fit).floor();
            rise = (rise * fit).floor();
        }
        let mut middle = gap - after - before - 2.0 * rise;
        if rise + middle <= 0.0 {
            after = 0.0;
            before = 0.0;
            middle = gap;
        }
        let pace = (kept[i + 1] - kept[i] - speed * (after + before + rise)) / (rise + middle);
        points.push(RampPoint { frame: marks[i] + after, speed });
        points.push(RampPoint { frame: marks[i] + after + rise, speed: pace });
        points.push(RampPoint { frame: marks[i + 1] - before - rise, speed: pace });
        points.push(RampPoint { frame: marks[i + 1] - before, speed });
    }
    if !to_end {
        points.push(RampPoint { frame: marks[marks.len() - 1] + hold_after, speed });
        points.push(RampPoint { frame: finish, speed: onward });
    }
    let (anchor, from) = (kept[0], marks[0]);
    let ramp_shown = |t: f64| anchor + ramp_travel(&points, from, t);
    let shift_before = ramp_shown(lo) - remap.keyed_at(lo);
    let shift_after = ramp_shown(hi) - remap.keyed_at(hi);
    // Keys where the change begins and ends, on the curve as it is: what was
    // between them goes, and what is either side moves with them.
    key_on_curve(remap, hi);
    key_on_curve(remap, lo);
    remap.keys.edit(|list| {
        let inside: Vec<usize> = (0..list.len()).filter(|&i| list.keys()[i].frame > lo + 0.001 && list.keys()[i].frame < hi - 0.001).collect();
        // Out from the back, so the places still to go do not move.
        for &i in inside.iter().rev() {
            list.erase(i, i + 1);
        }
        for k in list.keys_mut() {
            k.value += if k.frame < lo + 0.001 { shift_before } else { shift_after };
        }
        for p in &points {
            if p.frame <= lo + 0.001 || p.frame >= hi - 0.001 {
                continue;
            }
            if list.keys().iter().any(|k| (k.frame - p.frame).abs() < 0.001) {
                continue;
            }
            let at = list.keys().iter().position(|k| k.frame > p.frame).unwrap_or(list.len());
            list.insert(at, Key { frame: p.frame, value: ramp_shown(p.frame), ..Key::default() });
        }
        // Straight where the speed holds; where it changes, the curve of a
        // speed changing evenly -- its handles a third of the way along, so exact.
        for i in 0..list.len().saturating_sub(1) {
            let (mut a, b) = (list.keys()[i], list.keys()[i + 1]);
            if a.frame < lo - 0.001 || b.frame > hi + 0.001 {
                continue;
            }
            let leave = ramp_speed_at(&points, a.frame, true);
            let arrive = ramp_speed_at(&points, b.frame, false);
            a.has_norm_curve = false;
            if (leave - arrive).abs() < 1e-12 {
                a.ease = Ease::LINEAR;
                a.custom = false;
                a.absolute = false;
            } else {
                let third = (b.frame - a.frame) / 3.0;
                let (out, inn) = (Point { x: a.frame + third, y: a.value + leave * third }, Point { x: b.frame - third, y: b.value - arrive * third });
                keys::set_segment(&mut a, b.frame, b.value, out, inn);
            }
            list.keys_mut()[i] = a;
        }
    });
    true
}

/// How the ramp is placed: at the playhead, at each of the Main's markers, or
/// at each of the layer's own.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RampWhere {
    Playhead,
    MainMarkers,
    LayerMarkers,
}

/// What Speed Ramp is asked for.
#[derive(Clone, Copy, Debug)]
pub struct RampOptions {
    /// The speed at the marks, in percent of the footage's own.
    pub percent: f64,
    pub ramp_frames: i32,
    pub hold_frames: i32,
    pub place: RampWhere,
    /// With the playhead: the speed kept to the layer's end.
    pub to_end: bool,
    /// Pixel Motion between the pictures.
    pub blend: bool,
}

/// speedRampCore: the unlocked video layers of `layers` ramped. How many were.
pub fn speed_ramp(scene: &mut Scene, layers: &[usize], o: &RampOptions) -> usize {
    let fps = scene.fps.max(1);
    let to_end = o.to_end && o.place == RampWhere::Playhead;
    if !to_end && o.ramp_frames.max(0) + o.hold_frames.max(0) <= 0 {
        return 0;
    }
    let mut plans: Vec<(usize, Property)> = Vec::new();
    for &index in layers {
        let Some(l) = scene.layers.get(index) else { continue };
        if l.kind != "video" || l.locked || plans.iter().any(|(i, _)| *i == index) {
            continue;
        }
        let last = (l.duration.ceil() - 1.0).max(1.0);
        // Where it ramps, in its own frames.
        let mut marks: Vec<f64> = Vec::new();
        match o.place {
            RampWhere::Playhead => marks.push((scene.frame.round() - l.start).round()),
            RampWhere::MainMarkers => marks.extend(scene.markers.iter().map(|m| (m.frame - l.start).round())),
            RampWhere::LayerMarkers => {
                let source_start = l.start - l.source_offset_ms * f64::from(fps) / 1000.0;
                if let Some(Json::Array(list)) = l.extra.get("markers") {
                    for m in list {
                        if let Some(frame) = m.as_object().and_then(|o| o.get("frame")).map(|f| f.to_double(0.0)) {
                            marks.push((source_start + frame - l.start).round());
                        }
                    }
                }
            }
        }
        // The time it plays now, as keys.
        let mut remap = l.p[slot::TIME_REMAP].clone();
        remap.expression = crate::project::Expression::none();
        if !l.time_remap {
            let offset = l.source_offset_ms / 1000.0;
            remap.keys.edit(|list| {
                list.clear();
                keys::set(list, 0.0, offset);
                keys::set(list, last, offset + last / f64::from(fps));
            });
        }
        if ramp_time_remap(&mut remap, last, marks, o.percent / 100.0 / f64::from(fps), o.ramp_frames, o.hold_frames, to_end) {
            plans.push((index, remap));
        }
    }
    let count = plans.len();
    for (index, remap) in plans {
        let l = Arc::make_mut(&mut scene.layers[index]);
        l.p[slot::TIME_REMAP] = remap;
        l.time_remap = true;
        l.expanded = true;
        if o.blend {
            l.frame_blend = 2;
        }
    }
    count
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::project::Layer;

    fn straight(duration: f64, fps: i32) -> Layer {
        let mut l = Layer::new();
        l.kind = "video".into();
        l.start = 0.0;
        l.duration = duration;
        let _ = fps;
        l
    }

    /// The footage second shown at a layer frame, once ramped.
    fn shown(l: &Layer, frame: f64) -> f64 {
        l.p[slot::TIME_REMAP].keyed_at(frame)
    }

    #[test]
    fn a_ramp_at_the_playhead_keeps_the_picture_there_and_slows_what_is_around_it() {
        let mut s = Scene::default();
        s.fps = 10;
        s.frames = 100;
        s.frame = 50.0;
        s.layers.push(Arc::new(straight(100.0, 10)));
        let o = RampOptions { percent: 25.0, ramp_frames: 5, hold_frames: 10, place: RampWhere::Playhead, to_end: false, blend: true };
        assert_eq!(speed_ramp(&mut s, &[0], &o), 1);
        let l = &s.layers[0];
        assert!(l.time_remap && l.frame_blend == 2);
        // The picture at the playhead stays what it was: second 5.
        assert!((shown(l, 50.0) - 5.0).abs() < 1e-9, "{}", shown(l, 50.0));
        // At a quarter of its speed through the hold (45..55): a tenth of a second a frame is .1; a quarter is .025.
        let through = shown(l, 55.0) - shown(l, 45.0);
        assert!((through - 0.25).abs() < 1e-9, "{through}");
        // Before the ramp, and after, it plays as it did: a tenth of a second a frame.
        let before = shown(l, 30.0) - shown(l, 20.0);
        assert!((before - 1.0).abs() < 1e-6, "{before}");
        // Slowing about the playhead uses less footage than playing straight,
        // so what is before it plays from a little later and what is after it
        // ends a little earlier: by the same, 0.5625 s (ramp 5 down from a
        // tenth to a fortieth, then the rest of the hold at a fortieth).
        assert!((shown(l, 0.0) - 0.5625).abs() < 1e-9, "{}", shown(l, 0.0));
        assert!((shown(l, 99.0) - (9.9 - 0.5625)).abs() < 1e-9, "{}", shown(l, 99.0));
        // Not asked for anything: no change.
        let mut s2 = s.clone();
        s2.layers[0] = Arc::new(straight(100.0, 10));
        let none = RampOptions { ramp_frames: 0, hold_frames: 0, ..o };
        assert_eq!(speed_ramp(&mut s2, &[0], &none), 0);
        // A layer that is not video, or locked, is left alone.
        let mut text = Layer::new();
        text.kind = "text".into();
        s2.layers.push(Arc::new(text));
        assert_eq!(speed_ramp(&mut s2, &[1], &o), 0);
    }

    #[test]
    fn a_ramp_to_the_end_keeps_the_speed_to_the_last_frame() {
        let mut s = Scene::default();
        s.fps = 10;
        s.frames = 100;
        s.frame = 40.0;
        s.layers.push(Arc::new(straight(100.0, 10)));
        let o = RampOptions { percent: 50.0, ramp_frames: 10, hold_frames: 0, place: RampWhere::Playhead, to_end: true, blend: false };
        assert_eq!(speed_ramp(&mut s, &[0], &o), 1);
        let l = &s.layers[0];
        assert!((shown(l, 40.0) - 4.0).abs() < 1e-9);
        // From the playhead on, half speed: a twentieth of a second a frame.
        let late = shown(l, 90.0) - shown(l, 60.0);
        assert!((late - 30.0 * 0.05).abs() < 1e-9, "{late}");
        assert_eq!(l.frame_blend, 0, "Pixel Motion only when asked for");
    }

    #[test]
    fn markers_keep_their_pictures_and_the_footage_keeps_up_between_them() {
        let mut s = Scene::default();
        s.fps = 10;
        s.frames = 100;
        for frame in [30.0, 70.0] {
            s.markers.push(crate::project::Marker { frame, ..crate::project::Marker::default() });
        }
        s.layers.push(Arc::new(straight(100.0, 10)));
        let o = RampOptions { percent: 20.0, ramp_frames: 4, hold_frames: 6, place: RampWhere::MainMarkers, to_end: false, blend: false };
        assert_eq!(speed_ramp(&mut s, &[0], &o), 1);
        let l = &s.layers[0];
        // Each marked picture is where it was.
        assert!((shown(l, 30.0) - 3.0).abs() < 1e-9 && (shown(l, 70.0) - 7.0).abs() < 1e-9);
        // Slow about each mark, so faster than usual between them.
        let slow = shown(l, 33.0) - shown(l, 27.0);
        assert!((slow - 6.0 * 0.02).abs() < 1e-9, "{slow}");
        let between = shown(l, 60.0) - shown(l, 40.0);
        assert!(between > 2.0, "{between}");
        // No marker over the layer: nothing to do.
        let mut other = Scene::default();
        other.fps = 10;
        other.frames = 100;
        other.layers.push(Arc::new(straight(100.0, 10)));
        assert_eq!(speed_ramp(&mut other, &[0], &o), 0);
    }
}
