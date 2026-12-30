//! Layer > Record Motion: armed, a Select drag of a layer plays the Main from
//! the playhead -- its sound too, to draw to the beat -- and the layer goes
//! where the pointer takes it on the screen, its parent's own moves taken out.
//! Let go (or the Play Range's end reached) and its X and Y are keyed frame by
//! frame where each frame showed it, thinned to the keys the path needs; one
//! undo. A press that never moves records nothing.

use std::sync::Arc;
use std::time::Instant;

use wavy_core::keys::Key;
use wavy_core::project::frame::Frames;
use wavy_core::project::{slot, Property, Scene, Wtf8};

use crate::app::State;
use crate::preview::{in_parent, Tool};

type Point = (f64, f64);

/// A drawing under way (MotionRecording).
pub struct Recording {
    id: Wtf8,
    /// Its X and Y as they were, keys and all.
    x: Property,
    y: Property,
    /// Where playing began.
    first_frame: f64,
    began: Instant,
    /// From the pointer to the layer's place on the screen.
    grab: Point,
    /// Where the pointer is, in the Main.
    pointer: Point,
    /// The pointer has gone past the drag distance.
    moved: bool,
    /// (the Main's time in frames, X and Y).
    samples: Vec<(f64, Point)>,
}

/// Layer > Record Motion: armed, or put away.
pub fn toggle(s: &mut State) {
    s.record_motion = !s.record_motion;
    if s.record_motion {
        // Drawn with the Select tool's drag.
        crate::preview::set_tool(s, Tool::Select);
        s.status = "Record Motion: drag a layer in the viewer. The Main plays from the playhead while you draw, and the layer is keyed where you take it. Let go to stop.".into();
    } else {
        s.status = "Record Motion off.".into();
    }
}

/// Where the layer's Position (`x`, `y`, with no keys or expression) puts its
/// anchor on the screen at the frame on show.
fn place(scene: &Scene, li: usize, x: f64, y: f64) -> Point {
    let bare = crate::preview::with_position(scene, li, x, y);
    let frames = Frames::new(&bare);
    let l = &bare.layers[li];
    let t = bare.frame - l.start;
    let anchor = (frames.value(li, slot::ANCHOR_X as i32, t), frames.value(li, slot::ANCHOR_X as i32 + 1, t));
    if l.three_d && l.kind != "camera" {
        frames.project_layer(li, bare.frame).map(anchor.0, anchor.1)
    } else {
        frames.world_transform(li, bare.frame).map(anchor.0, anchor.1)
    }
}

fn play_range(scene: &Scene) -> (f64, f64) {
    (f64::from(scene.play_first()), f64::from(scene.play_last()))
}

/// A drag of layer `li` begun at `pointer` (in the Main). Whether recording
/// began.
pub fn start(s: &mut State, li: usize, pointer: Point) -> bool {
    if s.scene.layers.get(li).is_none_or(|l| l.locked) {
        s.status = "Record Motion: the layer is locked.".into();
        return false;
    }
    // From the playhead; outside the Play Range, from its start, where playing
    // would begin.
    let (first, last) = play_range(&s.scene);
    if s.scene.frame < first || s.scene.frame > last {
        s.scene.frame = first;
    }
    s.scene.frame = s.scene.frame.floor();
    let frame = s.scene.frame;
    let frames = Frames::new(&s.scene);
    let l = &s.scene.layers[li];
    let t = frame - l.start;
    let at = (frames.value(li, slot::POSITION_X as i32, t), frames.value(li, slot::POSITION_Y as i32, t));
    let (id, x, y) = (l.id.clone(), l.p[slot::POSITION_X].clone(), l.p[slot::POSITION_Y].clone());
    // Unkeyed while it is drawn: where the pointer puts it is its value.
    let layer = Arc::make_mut(&mut s.scene.layers[li]);
    for (i, value) in [(slot::POSITION_X, at.0), (slot::POSITION_Y, at.1)] {
        layer.p[i].keys.edit(|k| k.clear());
        layer.p[i].base = value;
    }
    let shown = place(&s.scene, li, at.0, at.1);
    let began = Instant::now();
    s.recording = Some(Recording { id, x, y, first_frame: frame, began, grab: (shown.0 - pointer.0, shown.1 - pointer.1), pointer, moved: false, samples: vec![(frame, at)] });
    // Playing, as Space plays it.
    s.viewer.audio_only = false;
    s.playing = Some((began, frame));
    s.changes += 1;
    s.status = "Recording motion: the Main plays while you draw. Let go to stop.".into();
    true
}

/// The pointer now over `pointer` (in the Main).
pub fn drag_to(s: &mut State, pointer: Point) {
    if let Some(r) = &mut s.recording {
        r.pointer = pointer;
        r.moved = true;
    }
}

/// The layer put where the pointer wants it at the frame on show, and noted at
/// `time` (the playing clock, in frames).
fn sample(s: &mut State, time: f64) {
    let Some(mut r) = s.recording.take() else { return };
    let Some(li) = s.scene.layers.iter().position(|l| l.id == r.id) else { return };
    let frame = s.scene.frame;
    // On the screen where the pointer has it, at the frame on show: a parent's
    // moves since are taken out. Twice, for a layer in depth, whose first step
    // lands near and whose second lands on it.
    let want = (r.pointer.0 + r.grab.0, r.pointer.1 + r.grab.1);
    let (mut x, mut y) = (s.scene.layers[li].p[slot::POSITION_X].base, s.scene.layers[li].p[slot::POSITION_Y].base);
    let before = (x, y);
    for _ in 0..2 {
        let bare = crate::preview::with_position(&s.scene, li, x, y);
        let shown = place(&s.scene, li, x, y);
        let frames = Frames::new(&bare);
        let shift = in_parent(&frames, &bare, li, want.0 - shown.0, want.1 - shown.1);
        if !(shift.0.is_finite() && shift.1.is_finite()) {
            break;
        }
        x += shift.0;
        y += shift.1;
    }
    let layer = Arc::make_mut(&mut s.scene.layers[li]);
    layer.p[slot::POSITION_X].base = x;
    layer.p[slot::POSITION_Y].base = y;
    // Noted for the frame on show, whatever the clock has gone on to.
    r.samples.push((time.clamp(frame, frame + 0.999), (x, y)));
    if (before.0 - x).hypot(before.1 - y) > 1e-9 {
        s.changes += 1;
    }
    s.recording = Some(r);
}

fn clock(r: &Recording, fps: i32) -> f64 {
    r.first_frame + r.began.elapsed().as_secs_f64() * f64::from(fps.max(1))
}

/// Every pass over the window while recording: the layer kept under the
/// pointer, and the drawing ended at the Play Range's end.
pub fn tick(s: &mut State) {
    let Some(r) = &s.recording else { return };
    let (first, last) = play_range(&s.scene);
    let time = clock(r, s.scene.fps);
    // Record Motion draws to the end of the Play Range, not round it again.
    if time >= first + (last - first + 1.0).max(1.0) || s.playing.is_none() {
        finish(s);
        return;
    }
    sample(s, time);
}

/// The frames of a drawn path worth a key: the first, the last, and whichever
/// the straight line between kept neighbours misses by more than `tolerance`
/// (Ramer-Douglas-Peucker, measured at each frame's own time, so the timing is
/// kept as well as the shape).
fn keys_along(points: &[(f64, Point)], tolerance: f64) -> Vec<usize> {
    if points.is_empty() {
        return Vec::new();
    }
    let mut keep = vec![false; points.len()];
    keep[0] = true;
    keep[points.len() - 1] = true;
    let mut spans = vec![(0, points.len() - 1)];
    while let Some((a, b)) = spans.pop() {
        if b <= a + 1 {
            continue;
        }
        let span = points[b].0 - points[a].0;
        let (mut worst, mut at) = (-1.0, a);
        for k in a + 1..b {
            let u = if span > 0.0 { (points[k].0 - points[a].0) / span } else { 0.0 };
            let (from, to) = (points[a].1, points[b].1);
            let off = (from.0 + (to.0 - from.0) * u - points[k].1 .0).hypot(from.1 + (to.1 - from.1) * u - points[k].1 .1);
            if off > worst {
                worst = off;
                at = k;
            }
        }
        if worst > tolerance {
            keep[at] = true;
            spans.push((a, at));
            spans.push((at, b));
        }
    }
    (0..points.len()).filter(|&i| keep[i]).collect()
}

/// The pointer let go (or the end reached): the drawing keyed.
pub fn finish(s: &mut State) {
    let Some(r) = &s.recording else { return };
    // Where it stands as the drawing ends.
    let time = if s.playing.is_some() { clock(r, s.scene.fps) } else { s.scene.frame };
    sample(s, time);
    let Some(mut r) = s.recording.take() else { return };
    s.playing = None;
    s.scene.frame = r.first_frame;
    s.changes += 1;
    let Some(li) = s.scene.layers.iter().position(|l| l.id == r.id) else { return };
    // Back as it stood, so that the undo step holds it so.
    {
        let l = Arc::make_mut(&mut s.scene.layers[li]);
        l.p[slot::POSITION_X] = r.x.clone();
        l.p[slot::POSITION_Y] = r.y.clone();
    }
    let (mut frames, mut keys) = (0, 0);
    if r.moved {
        r.samples.sort_by(|a, b| a.0.total_cmp(&b.0));
        let last_frame = r.samples.last().map_or(r.first_frame, |x| x.0.floor()).min(play_range(&s.scene).1);
        // Each frame where it last showed the layer, in the layer's own time.
        let (start, duration) = (s.scene.layers[li].start, s.scene.layers[li].duration);
        let mut per_frame: Vec<(f64, Point)> = Vec::new();
        let mut next = 0;
        let mut held = r.samples[0].1;
        let mut f = r.first_frame;
        while f <= last_frame + 1e-9 {
            while next < r.samples.len() && r.samples[next].0 < f + 1.0 {
                held = r.samples[next].1;
                next += 1;
            }
            let t = f - start;
            if t >= 0.0 && t < duration {
                per_frame.push((t, held));
            }
            f += 1.0;
        }
        frames = per_frame.len();
        if !per_frame.is_empty() {
            let kept = keys_along(&per_frame, 0.5);
            keys = kept.len();
            // Its keys before and after the drawing stay; those within it give
            // way.
            let (from, to) = (per_frame[0].0, per_frame[per_frame.len() - 1].0);
            s.change(|scene| {
                let l = Arc::make_mut(&mut scene.layers[li]);
                for (axis, slot) in [slot::POSITION_X, slot::POSITION_Y].into_iter().enumerate() {
                    let mut merged: Vec<Key> = l.p[slot].keys.keys().iter().filter(|k| k.frame < from - 1e-6 || k.frame > to + 1e-6).copied().collect();
                    merged.extend(kept.iter().map(|&i| Key { frame: per_frame[i].0, value: if axis == 0 { per_frame[i].1 .0 } else { per_frame[i].1 .1 }, ..Key::default() }));
                    merged.sort_by(|a, b| a.frame.total_cmp(&b.frame));
                    l.p[slot].keys.edit(|list| {
                        list.clear();
                        for key in &merged {
                            list.push(*key);
                        }
                    });
                }
                crate::followthrough::heal_and_sync(l, slot::POSITION_X);
            });
            // Kept: Record Motion is put away until it is asked for again.
            s.record_motion = false;
        }
    }
    s.status = if keys > 0 {
        format!("Recorded {frames} frame{} of motion as {keys} key{} (Ctrl+Z takes it back).", if frames == 1 { "" } else { "s" }, if keys == 1 { "" } else { "s" })
    } else {
        "Nothing recorded: drag the layer while the Main plays. Record Motion is still on.".into()
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_straight_path_keeps_its_ends() {
        let line: Vec<(f64, Point)> = (0..20).map(|f| (f64::from(f), (f64::from(f) * 3.0, 10.0))).collect();
        assert_eq!(keys_along(&line, 0.5), vec![0, 19]);
        let mut corner = line.clone();
        for (i, p) in corner.iter_mut().enumerate().skip(10) {
            p.1 = (30.0, 10.0 + (i - 10) as f64 * 3.0);
        }
        assert_eq!(keys_along(&corner, 0.5), vec![0, 10, 19]);
    }

    #[test]
    fn a_drag_recorded_as_keys_under_the_pointer() {
        let mut s = State::for_tests();
        s.change(|scene| {
            scene.width = 200;
            scene.height = 100;
            scene.fps = 30;
            scene.frames = 90;
            scene.layers.clear();
        });
        s.change(|scene| {
            wavy_core::edit::add_layer(scene, "rect", &Wtf8::new());
        });
        s.change(|scene| {
            let l = Arc::make_mut(&mut scene.layers[0]);
            l.start = 0.0;
            l.duration = 90.0;
            l.p[slot::POSITION_X].base = 100.0;
            l.p[slot::POSITION_Y].base = 50.0;
        });
        s.scene.frame = 4.0;
        let steps = s.history.steps().0;
        s.record_motion = true;
        assert!(start(&mut s, 0, (100.0, 50.0)));
        // Frame after frame, the pointer moving right and then down, as the
        // clock would have them.
        for k in 0..12 {
            s.scene.frame = 4.0 + f64::from(k);
            let at = if k < 6 { (100.0 + f64::from(k) * 10.0, 50.0) } else { (150.0, 50.0 + f64::from(k - 5) * 5.0) };
            drag_to(&mut s, at);
            sample(&mut s, 4.0 + f64::from(k));
        }
        s.playing = None;
        finish(&mut s);
        assert_eq!(s.history.steps().0, steps + 1);
        assert_eq!(s.scene.frame, 4.0);
        assert!(!s.record_motion && s.status.starts_with("Recorded 12 frames of motion as 3 keys"), "{}", s.status);
        let l = &s.scene.layers[0];
        let x: Vec<(f64, f64)> = l.p[slot::POSITION_X].keys.keys().iter().map(|k| (k.frame, k.value)).collect();
        let y: Vec<(f64, f64)> = l.p[slot::POSITION_Y].keys.keys().iter().map(|k| (k.frame, k.value)).collect();
        assert_eq!(x, vec![(4.0, 100.0), (9.0, 150.0), (15.0, 150.0)]);
        assert_eq!(y, vec![(4.0, 50.0), (9.0, 50.0), (15.0, 80.0)]);
        s.undo();
        assert!(s.scene.layers[0].p[slot::POSITION_X].keys.keys().is_empty());
        // A press that never moves records nothing.
        s.record_motion = true;
        assert!(start(&mut s, 0, (100.0, 50.0)));
        s.playing = None;
        finish(&mut s);
        assert!(s.record_motion && s.scene.layers[0].p[slot::POSITION_X].keys.keys().is_empty());
    }
}
