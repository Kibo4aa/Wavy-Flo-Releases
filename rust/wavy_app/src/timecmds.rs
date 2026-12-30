//! Layer > Time > Move Cut to Playhead, Move Cut 1 Frame Earlier and Later
//! (main.cpp's Editor::moveCutCore, moveCutToPlayhead, moveCutInTime, with
//! cutNearest, cutRoom and rollCut).
//!
//! A cut is the frame where one layer ends and another starts. Moving it
//! shortens the layers ending there and trims the opening of those starting
//! there, as Trim In to Playhead does, so what the layers show stays where
//! it was.

use std::sync::Arc;

use wavy_core::edit::drop_opening;
use wavy_core::keys::{self, Ease};
use wavy_core::project::{slot, Expression, Layer, Property};

use crate::app::State;

/// A cut: frame `when`, the layers that end there and the ones that start
/// there. A cut with none on a side is no cut.
#[derive(Clone, Default)]
pub(crate) struct LayerCut {
    pub(crate) when: f64,
    ending: Vec<usize>,
    starting: Vec<usize>,
}

impl LayerCut {
    pub(crate) fn real(&self) -> bool {
        !self.ending.is_empty() && !self.starting.is_empty()
    }
}

/// A frame as the messages write it: whole when it is whole.
fn frame_text(frame: f64) -> String {
    if frame == frame.trunc() && frame.abs() < 1e15 {
        format!("{}", frame as i64)
    } else {
        format!("{frame}")
    }
}

fn name_of(s: &State, index: usize) -> String {
    s.scene.layers[index].name.to_str().to_string()
}

fn names(s: &State, side: &[usize]) -> String {
    side.iter().map(|&i| name_of(s, i)).collect::<Vec<_>>().join(", ")
}

/// timingTargets: the selection less a Layer Struktur, which has no time of its own.
fn timing_targets(s: &State) -> Vec<usize> {
    s.targets().into_iter().filter(|&i| !s.scene.layers[i].is_structure()).collect()
}

/// The Sampling the chosen layer shows, for a picture or video.
pub fn sampling_shown(s: &State) -> Option<i64> {
    let l = s.chosen.and_then(|i| s.scene.layers.get(i))?;
    (l.kind == "image" || l.kind == "video").then(|| i64::from(l.extra.get("sampling").is_some_and(|v| v.to_double(0.0) >= 1.0)))
}

/// Layer > Sampling (setLayerSampling): how a picture or video is read between
/// its pixels -- smooth, or each pixel a hard square.
pub fn set_sampling(s: &mut State, mode: i64) {
    let name = if mode == 0 { "Smooth" } else { "Pixel Art" };
    let chosen: Vec<usize> = timing_targets(s)
        .into_iter()
        .filter(|&i| {
            let l = &s.scene.layers[i];
            (l.kind == "image" || l.kind == "video") && i64::from(l.extra.get("sampling").is_some_and(|v| v.to_double(0.0) >= 1.0)) != mode
        })
        .collect();
    if chosen.is_empty() {
        s.status = format!("Select the picture or video layers to make {name}.");
        return;
    }
    let n = chosen.len();
    s.change(|scene| {
        for i in chosen {
            let l = std::sync::Arc::make_mut(&mut scene.layers[i]);
            if mode == 0 {
                l.extra.remove("sampling");
            } else {
                l.extra.insert("sampling", wavy_core::project::Json::Integer(1));
            }
        }
    });
    s.status = format!("{name}: {n} layer{}.", if n == 1 { "" } else { "s" });
}

pub(crate) fn keeps_pitch(l: &wavy_core::project::Layer) -> bool {
    matches!(l.kind.as_bytes(), b"video" | b"audio") && l.extra.get("keepPitch").is_some_and(|v| v.to_bool(false))
}

/// Whether the chosen layer's sound keeps its pitch (the menu's tick).
pub fn pitch_kept_shown(s: &State) -> bool {
    s.chosen.and_then(|i| s.scene.layers.get(i)).is_some_and(|l| keeps_pitch(l))
}

/// setKeepPitchCore: whether the sound of each of the video or sound `layers`
/// keeps its pitch when Time Remap slows it down or speeds it up. One undo
/// step; how many changed.
pub fn set_keep_pitch(s: &mut State, layers: &[usize], on: bool) -> usize {
    let mut chosen: Vec<usize> = layers
        .iter()
        .copied()
        .filter(|&i| i < s.scene.layers.len() && is_footage(s, i) && !s.scene.layers[i].locked && keeps_pitch(&s.scene.layers[i]) != on)
        .collect();
    chosen.sort_unstable();
    chosen.dedup();
    let changed = chosen.len();
    if changed > 0 {
        s.change(|scene| {
            for i in chosen {
                let l = std::sync::Arc::make_mut(&mut scene.layers[i]);
                if on {
                    l.extra.insert("keepPitch", wavy_core::project::Json::Bool(true));
                } else {
                    l.extra.remove("keepPitch");
                }
            }
        });
    }
    changed
}

/// Layer > Time > Keep Pitch: slowed down or sped up, the
/// sound keeps its pitch -- or, without it, goes lower and higher with the
/// speed, as a tape does. On for them all, unless every one has it already.
pub fn keep_pitch(s: &mut State) {
    let sounding: Vec<usize> = timing_targets(s).into_iter().filter(|&i| is_footage(s, i)).collect();
    if sounding.is_empty() {
        s.status = "Select the video or sound layers whose pitch to keep.".into();
        return;
    }
    let all_kept = sounding.iter().all(|&i| keeps_pitch(&s.scene.layers[i]));
    let changed = set_keep_pitch(s, &sounding, !all_kept);
    let how_many = format!("{changed} layer{}", if changed == 1 { "" } else { "s" });
    s.status = if changed == 0 {
        "Nothing changed: the selected layers are locked.".into()
    } else if all_kept {
        format!("Keep Pitch off: {how_many}. Slowed down, the sound goes lower; sped up, higher.")
    } else {
        format!("Keep Pitch: {how_many}. Slowed down or sped up, the sound keeps its pitch.")
    };
}

fn is_footage(s: &State, index: usize) -> bool {
    matches!(s.scene.layers[index].kind.as_bytes(), b"video" | b"audio")
}

/// cutNearest: the cut of `layers` nearest the moment `around`.
pub(crate) fn cut_nearest(s: &State, layers: &[usize], around: f64) -> LayerCut {
    let mut best = LayerCut::default();
    let mut distance = f64::INFINITY;
    let alone = layers.len() == 1;
    let meets = |index: usize, moment: f64, ending: bool| {
        let l = &s.scene.layers[index];
        ((if ending { l.start + l.duration } else { l.start }) - moment).abs() < 1e-6
    };
    for &index in layers {
        if index >= s.scene.layers.len() {
            continue;
        }
        let own = &s.scene.layers[index];
        for at_end in [false, true] {
            let mut cut = LayerCut { when: if at_end { own.start + own.duration } else { own.start }, ..Default::default() };
            if alone {
                // The layer on its side of the cut; on the other, whatever meets it there.
                if at_end { &mut cut.ending } else { &mut cut.starting }.push(index);
                for other in 0..s.scene.layers.len() {
                    let l = &s.scene.layers[other];
                    if other == index || l.locked || l.is_structure() || l.group_id != s.group {
                        continue;
                    }
                    if meets(other, cut.when, !at_end) {
                        if at_end { &mut cut.starting } else { &mut cut.ending }.push(other);
                    }
                }
            } else {
                for &chosen in layers {
                    if chosen >= s.scene.layers.len() {
                        continue;
                    }
                    if meets(chosen, cut.when, true) {
                        cut.ending.push(chosen);
                    } else if meets(chosen, cut.when, false) {
                        cut.starting.push(chosen);
                    }
                }
            }
            if !cut.real() {
                continue;
            }
            let away = (cut.when - around).abs();
            if away < distance - 1e-9 || ((away - distance).abs() < 1e-9 && cut.when < best.when) {
                best = cut;
                distance = away;
            }
        }
    }
    best
}

/// How far a cut may go: every layer ending at it keeping a frame and
/// showing no further than its footage's end; every one starting at it
/// keeping a frame and showing no earlier than its footage's first frame.
/// (earliest, latest, why it can go no earlier, why it can go no later.)
pub(crate) fn cut_room(s: &State, cut: &LayerCut) -> (f64, f64, String, String) {
    let cut_fps = f64::from(s.scene.fps.max(1));
    let mut earliest = f64::NEG_INFINITY;
    let mut latest = f64::INFINITY;
    let (mut early, mut late) = (String::new(), String::new());
    // Footage of a known length, read straight through: it has ends to keep to.
    let bounded = |index: usize| {
        let l = &s.scene.layers[index];
        matches!(l.kind.as_bytes(), b"video" | b"audio" | b"group") && l.source_duration_ms > 0.0 && !l.time_remap
    };
    let mut later = |bound: f64, why: String| {
        if bound < latest {
            latest = bound;
            late = why;
        }
    };
    for &index in &cut.ending {
        let l = &s.scene.layers[index];
        if bounded(index) {
            later(
                l.start + f64::max(1.0, ((l.source_duration_ms - l.source_offset_ms) * cut_fps / 1000.0 - 1e-6).ceil()),
                format!("the footage of {} ends there", name_of(s, index)),
            );
        }
    }
    for &index in &cut.starting {
        let l = &s.scene.layers[index];
        later(l.start + l.duration - 1.0, format!("{} would keep no frame", name_of(s, index)));
    }
    let mut sooner = |bound: f64, why: String| {
        if bound > earliest {
            earliest = bound;
            early = why;
        }
    };
    for &index in &cut.ending {
        sooner(s.scene.layers[index].start + 1.0, format!("{} would keep no frame", name_of(s, index)));
    }
    for &index in &cut.starting {
        let l = &s.scene.layers[index];
        if bounded(index) {
            sooner((l.start - l.source_offset_ms * cut_fps / 1000.0 - 1e-6).ceil(), format!("the footage of {} starts there", name_of(s, index)));
        }
    }
    // A layer already past its footage's end is not made to give way the other way.
    earliest = earliest.min(cut.when);
    latest = latest.max(cut.when);
    (earliest, latest, early, late)
}

/// rollCut: the cut moved to frame `to`.
pub(crate) fn roll_cut(s: &mut State, cut: &LayerCut, to: f64) {
    let by = to - cut.when;
    if !(by.abs() > 0.0) {
        return;
    }
    let fps = s.scene.fps;
    for &index in &cut.ending {
        let footage = is_footage(s, index);
        let l = Arc::make_mut(&mut s.scene.layers[index]);
        l.duration = f64::max(1.0, to - l.start);
        if footage {
            l.pending_video_duration = false;
        }
    }
    // As Trim In to Playhead does: its keys, and what it shows, stay where they were.
    for &index in &cut.starting {
        let footage = is_footage(s, index);
        let l = Arc::make_mut(&mut s.scene.layers[index]);
        drop_opening(l, by, fps);
        if footage {
            l.pending_video_duration = false;
        }
    }
}

/// moveCutCore: the cut of `layers` nearest `around` moved toward frame `to`,
/// as far as the layers allow. Whether it moved (how many layers), what to
/// say, and the frame the cut is at.
fn move_cut_core(s: &mut State, layers: &[usize], around: f64, to: f64, held: bool) -> (usize, String, f64) {
    let mut chosen: Vec<usize> = Vec::new();
    let mut why = String::from("Select a layer that meets another -- one ending where the other starts -- to move the cut between them.");
    for &index in layers {
        if index >= s.scene.layers.len() || s.scene.layers[index].is_structure() {
            continue;
        }
        if s.scene.layers[index].locked {
            why = format!("{} is locked.", name_of(s, index));
            continue;
        }
        if !chosen.contains(&index) {
            chosen.push(index);
        }
    }
    let cut = if chosen.is_empty() { LayerCut::default() } else { cut_nearest(s, &chosen, around) };
    if !cut.real() {
        if !chosen.is_empty() {
            why = if chosen.len() == 1 {
                format!("No cut to move: nothing ends where {} starts, or starts where it ends.", name_of(s, chosen[0]))
            } else {
                "No cut to move: none of the selected layers ends where another of them starts.".into()
            };
        }
        return (0, why, around);
    }
    let (earliest, latest, early_why, late_why) = cut_room(s, &cut);
    let asked = to.round();
    // std::clamp.
    let goes = if asked < earliest {
        earliest
    } else if latest < asked {
        latest
    } else {
        asked
    };
    let between = format!("{} and {}", names(s, &cut.ending), names(s, &cut.starting));
    if (goes - cut.when).abs() < 1e-9 {
        let reason = if asked > cut.when {
            late_why
        } else if asked < cut.when {
            early_why
        } else {
            "it is there already".into()
        };
        return (0, format!("The cut between {between} stays at frame {}: {reason}.", frame_text(cut.when)), cut.when);
    }
    if held {
        s.nudge_step();
    } else {
        s.history.checkpoint(&s.scene);
    }
    roll_cut(s, &cut, goes);
    s.mark();
    let mut text = format!("Moved the cut between {between} from frame {} to {}.", frame_text(cut.when), frame_text(goes));
    if (goes - asked).abs() > 1e-9 {
        text += &format!(" It goes no further: {}.", if asked > goes { late_why } else { early_why });
    }
    (cut.ending.len() + cut.starting.len(), text, goes)
}

/// Move Cut to Playhead.
pub fn move_cut_to_playhead(s: &mut State) {
    let playhead = s.scene.frame.round();
    let targets = timing_targets(s);
    let (_, said, _) = move_cut_core(s, &targets, playhead, playhead, false);
    s.status = said;
}

/// Move Cut 1 Frame Earlier / Later: the nearest cut `frames` along, the
/// playhead going to the first frame after it to see where it now cuts to.
pub fn move_cut_in_time(s: &mut State, frames: i32) {
    if frames == 0 {
        return;
    }
    let chosen = timing_targets(s);
    let frame = s.scene.frame;
    let cut = cut_nearest(s, &chosen, frame);
    let (around, to) = if cut.real() { (cut.when, cut.when + f64::from(frames)) } else { (frame, frame) };
    let (moved, said, landed) = move_cut_core(s, &chosen, around, to, true);
    if moved > 0 {
        s.go_to(landed);
    }
    s.status = said;
}

// ---- Layer > Time > Slip Footage, and a drag of the footage beyond a layer's ends ------------------

/// Whether a layer's footage can be moved under it.
pub(crate) fn can_slip(l: &Layer) -> bool {
    l.kind == "video" || l.kind == "audio"
}

/// slipLayerFootage: what the layer shows moved `frames` later in its footage,
/// no further than its ends. How far it went.
pub(crate) fn slip_layer_footage(l: &mut Layer, frames: f64, fps: i32) -> f64 {
    if !can_slip(l) || !(frames.abs() > 0.0) {
        return 0.0;
    }
    let fps = f64::from(fps.max(1));
    // How long the footage runs, in seconds; not known yet, no end to keep to.
    let footage = if l.source_duration_ms > 0.0 { l.source_duration_ms / 1000.0 } else { f64::INFINITY };
    if !l.time_remap {
        let from = l.source_offset_ms / 1000.0;
        let latest = (footage - l.duration / fps).max(0.0);
        let mut to = from + frames / fps;
        to = if frames > 0.0 { to.min(from.max(latest)) } else { to.max(from.min(0.0)) };
        l.source_offset_ms = to * 1000.0;
        return (to - from) * fps;
    }
    // Remapped: every time it reads, keyed or not, moves by as much.
    let remap = &mut l.p[slot::TIME_REMAP];
    let values: Vec<f64> = remap.keys.keys().iter().map(|k| k.value).collect();
    let (least, most) = if values.is_empty() {
        (remap.base, remap.base)
    } else {
        (values.iter().copied().fold(f64::INFINITY, f64::min), values.iter().copied().fold(f64::NEG_INFINITY, f64::max))
    };
    let by = frames / fps;
    let by = if by > 0.0 { by.min((footage - 1.0 / fps - most).max(0.0)) } else { by.max(-least.max(0.0)) };
    if !(by.abs() > 0.0) {
        return 0.0;
    }
    remap.base += by;
    remap.keys.edit(|list| list.keys_mut().iter_mut().for_each(|key| key.value += by));
    by * fps
}

/// slipSaying: the footage the layer shows now, and how far it moved.
pub(crate) fn slip_saying(l: &Layer, slipped: f64, fps: i32) -> String {
    let fps = f64::from(fps.max(1));
    let last = (l.duration.ceil() - 1.0).max(0.0);
    let from = if l.time_remap { l.p[slot::TIME_REMAP].keyed_at(0.0) } else { l.source_offset_ms / 1000.0 };
    let to = if l.time_remap { l.p[slot::TIME_REMAP].keyed_at(last) } else { from + last / fps };
    let frames = slipped.abs();
    let whole = (frames - frames.round()).abs() < 1e-6;
    let moved = if frames < 1e-9 {
        "where it was".to_string()
    } else {
        let count = if whole { format!("{frames:.0}") } else { format!("{frames:.2}") };
        let s = if whole && frames.round() == 1.0 { "" } else { "s" };
        format!("{count} frame{s} {}", if slipped > 0.0 { "forward" } else { "back" })
    };
    format!("{} shows its footage from {from:.2} s to {to:.2} s ({moved}).", l.name)
}

/// Slip Footage (slipFootageCore, held as a key press is).
pub fn slip_in_time(s: &mut State, frames: f64) {
    let targets = timing_targets(s);
    let mut chosen: Vec<usize> = Vec::new();
    let mut why = "Select a video or sound layer to slip its footage.".to_string();
    for i in targets {
        let l = &s.scene.layers[i];
        if !can_slip(l) {
            continue;
        }
        if l.locked {
            why = format!("{} is locked.", l.name);
            continue;
        }
        if !chosen.contains(&i) {
            chosen.push(i);
        }
    }
    let fps = s.scene.fps;
    // How far each would go, before anything changes: none at all, no step.
    let going: Vec<f64> = chosen
        .iter()
        .map(|&i| {
            let mut trial = (*s.scene.layers[i]).clone();
            slip_layer_footage(&mut trial, frames, fps)
        })
        .collect();
    if going.iter().all(|g| !(g.abs() > 0.0)) {
        s.status = match chosen.as_slice() {
            [] => why,
            [one] => format!("{} shows {} already.", s.scene.layers[*one].name, if frames > 0.0 { "the end of its footage" } else { "its footage from the first frame" }),
            _ => format!("The selected layers show {} already.", if frames > 0.0 { "the end of their footage" } else { "their footage from the first frame" }),
        };
        return;
    }
    s.nudge_step();
    let (mut moved, mut last, mut went) = (0usize, 0usize, 0.0);
    for (&i, &reach) in chosen.iter().zip(&going) {
        if reach.abs() > 0.0 {
            went = slip_layer_footage(Arc::make_mut(&mut s.scene.layers[i]), frames, fps);
            last = i;
            moved += 1;
        }
    }
    s.mark();
    s.status = if moved == 1 {
        slip_saying(&s.scene.layers[last], went, fps)
    } else {
        let n = frames.abs();
        format!("Slipped the footage of {moved} layers {n} frame{} {}.", if n == 1.0 { "" } else { "s" }, if frames > 0.0 { "forward" } else { "back" })
    };
}

// ---- Layer > Time > Loop Footage ------------------------------------------------------------------

/// How far before the picture after the last a looping layer's second Time
/// Remap keyframe sits: loopOut("cycle") gives the last keyframe's own value
/// on its frame, so a keyframe on the frame after the last picture would
/// show the footage's next picture there once. A hair before it, that frame
/// is already the next time round -- the first picture -- and the drift,
/// 2^-20 of a frame a time round, stays far below a frame for a million
/// loops.
const LOOP_NUDGE: f64 = 1.0 / 1048576.0;
const CYCLE: &str = "loopOut(\"cycle\")";

/// Whether a layer's Time Remap only plays its footage straight on, as Enable
/// Time Remapping sets it: two plain keyframes, a second of footage a second
/// apart.
fn remap_is_straight(l: &Layer, fps: i32) -> bool {
    let keys = l.p[slot::TIME_REMAP].keys.keys();
    if keys.len() != 2 || keys[0].ease != Ease::LINEAR || keys[0].custom || keys[0].frame.abs() > 1e-6 {
        return false;
    }
    let frames = keys[1].frame - keys[0].frame;
    frames > 0.0 && ((keys[1].value - keys[0].value) * f64::from(fps.max(1)) - frames).abs() < 1e-6
}

/// What looping a video layer makes of it: its Time Remap, its duration
/// (to the end of the Main), and whether it is that already.
fn loop_plan(l: &Layer, fps: i32, main_frames: i32) -> (Property, f64, bool) {
    let fps = fps.max(1);
    let cycle: Vec<u16> = CYCLE.encode_utf16().collect();
    let was = &l.p[slot::TIME_REMAP];
    let mut remap = was.clone();
    let looping = l.time_remap && was.keys.len() >= 2 && String::from_utf16_lossy(was.expression.text()).trim() == CYCLE;
    let by_hand = l.time_remap && was.keys.len() >= 2 && !was.has_expression() && !remap_is_straight(l, fps);
    if !looping && !by_hand {
        // The pictures the layer shows now, from its first on.
        let from = if l.time_remap && !was.keys.is_empty() { was.keyed_at(0.0) } else { l.source_offset_ms / 1000.0 };
        let mut shown = (l.duration - 1e-9).ceil();
        if l.source_duration_ms > 0.0 {
            shown = shown.min(((l.source_duration_ms / 1000.0 - from) * f64::from(fps)).round());
        }
        shown = shown.max(2.0);
        let last = shown - LOOP_NUDGE;
        remap.keys.edit(|list| {
            list.clear();
            keys::set(list, 0.0, from);
            keys::set(list, last, from + last / f64::from(fps));
        });
    }
    remap.expression = Expression::read(&cycle);
    remap.expression_on = true;
    let duration = l.duration.max(f64::from(main_frames) - l.start);
    let mut same = l.time_remap
        && (duration - l.duration).abs() < 1e-9
        && was.expression.text() == cycle.as_slice()
        && was.expression_on
        && was.keys.len() == remap.keys.len();
    if same {
        same = was.keys.keys().iter().zip(remap.keys.keys()).all(|(a, b)| a.frame == b.frame && a.value == b.value);
    }
    (remap, duration, same)
}

/// The part of the footage each selected video layer shows, played over and
/// over to the end of the Main -- a background clip, a dance, a flicker under
/// a whole song. Time Remap carries it: a keyframe on the first picture and
/// one on the picture after the last, and loopOut("cycle") past them, so a
/// layer made longer later keeps looping. A Time Remap set by hand (a speed
/// ramp, a reverse) loops as it is. One undo step.
pub fn loop_footage(s: &mut State) {
    let video: Vec<usize> = timing_targets(s).into_iter().filter(|&i| s.scene.layers[i].kind.as_bytes() == b"video").collect();
    if video.is_empty() {
        s.status = "Select a video layer to loop its footage.".into();
        return;
    }
    let (fps, main_frames) = (s.scene.fps, s.scene.frames);
    let mut plans: Vec<(usize, Property, f64)> = Vec::new();
    let mut period = 0.0;
    for &i in &video {
        let (remap, duration, same) = loop_plan(&s.scene.layers[i], fps, main_frames);
        if remap.keys.len() >= 2 {
            let keys = remap.keys.keys();
            period = keys[keys.len() - 1].frame - keys[0].frame;
        }
        if !same {
            plans.push((i, remap, duration));
        }
    }
    if plans.is_empty() {
        s.status = "The footage loops to the end of the Main already.".into();
        return;
    }
    s.history.checkpoint(&s.scene);
    for (index, remap, duration) in plans {
        let l = Arc::make_mut(&mut s.scene.layers[index]);
        l.p[slot::TIME_REMAP] = remap;
        l.time_remap = true;
        l.expanded = true;
        l.duration = duration;
    }
    s.mark();
    s.status = if video.len() == 1 {
        format!("The footage loops every {} frames to the end of the Main.", frame_text(period.round()))
    } else {
        format!("{} layers loop their footage to the end of the Main.", video.len())
    };
}

#[cfg(test)]
mod slip_tests {
    use super::*;

    /// The footage moved under the layer, never past its ends; a remapped
    /// layer's times moved with it (slipLayerFootage, slipSaying).
    #[test]
    fn footage_slipped() {
        let mut l = Layer::new();
        l.kind = "video".into();
        l.duration = 30.0;
        l.source_duration_ms = 2000.0;
        assert_eq!(slip_layer_footage(&mut l, -5.0, 30), 0.0);
        assert!((slip_layer_footage(&mut l, 45.0, 30) - 30.0).abs() < 1e-9);
        assert!((l.source_offset_ms - 1000.0).abs() < 1e-9);
        assert_eq!(slip_saying(&l, 30.0, 30), format!("{} shows its footage from 1.00 s to 1.97 s (30 frames forward).", l.name));
        l.time_remap = true;
        l.source_duration_ms = 2000.0;
        l.p[slot::TIME_REMAP].base = 0.5;
        assert!((slip_layer_footage(&mut l, -30.0, 30) + 15.0).abs() < 1e-9);
        assert_eq!(l.p[slot::TIME_REMAP].base, 0.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Two layers of 30 frames, the second starting where the first ends.
    fn two_layers() -> State {
        let mut s = State::for_tests();
        s.scene.fps = 30;
        s.scene.frames = 200;
        for (name, start) in [("A", 0.0), ("B", 30.0)] {
            let mut l = Layer::new();
            l.name = name.into();
            l.start = start;
            l.duration = 30.0;
            s.scene.layers.push(Arc::new(l));
        }
        s.picked = [0, 1].into_iter().collect();
        s.chosen = Some(0);
        s
    }

    #[test]
    fn the_cut_goes_to_the_playhead_and_undoes() {
        let mut s = two_layers();
        s.scene.frame = 40.0;
        move_cut_to_playhead(&mut s);
        assert_eq!((s.scene.layers[0].start, s.scene.layers[0].duration), (0.0, 40.0), "{}", s.status);
        assert_eq!((s.scene.layers[1].start, s.scene.layers[1].duration), (40.0, 20.0));
        assert_eq!(s.status, "Moved the cut between A and B from frame 30 to 40.");
        s.undo();
        assert_eq!((s.scene.layers[0].duration, s.scene.layers[1].start), (30.0, 30.0));
    }

    #[test]
    fn the_cut_keeps_a_frame_in_each_layer() {
        let mut s = two_layers();
        // Past the end of the second layer: it goes as far as it can, and says why.
        s.scene.frame = 90.0;
        move_cut_to_playhead(&mut s);
        assert_eq!(s.scene.layers[0].duration, 59.0, "{}", s.status);
        assert_eq!(s.scene.layers[1].start, 59.0);
        assert!(s.status.ends_with("It goes no further: B would keep no frame."), "{}", s.status);
        // Where there is no room at all the cut stays and the message says why.
        let mut s = two_layers();
        s.scene.frame = 30.0;
        move_cut_to_playhead(&mut s);
        assert_eq!(s.status, "The cut between A and B stays at frame 30: it is there already.");
    }

    #[test]
    fn the_cut_moves_one_frame_and_the_playhead_follows() {
        let mut s = two_layers();
        s.scene.frame = 10.0;
        move_cut_in_time(&mut s, 1);
        assert_eq!(s.scene.layers[1].start, 31.0, "{}", s.status);
        assert_eq!(s.scene.frame, 31.0);
        move_cut_in_time(&mut s, -1);
        move_cut_in_time(&mut s, -1);
        assert_eq!((s.scene.layers[0].duration, s.scene.layers[1].start), (29.0, 29.0), "{}", s.status);
    }

    #[test]
    fn a_layer_alone_finds_the_one_it_meets() {
        let mut s = two_layers();
        s.picked.clear();
        s.chosen = Some(1);
        s.scene.frame = 35.0;
        move_cut_to_playhead(&mut s);
        assert_eq!(s.scene.layers[0].duration, 35.0, "{}", s.status);
        // With nothing meeting the chosen layer there is no cut.
        let mut s = two_layers();
        s.picked.clear();
        Arc::make_mut(&mut s.scene.layers[1]).start = 50.0;
        s.chosen = Some(1);
        move_cut_to_playhead(&mut s);
        assert_eq!(s.status, "No cut to move: nothing ends where B starts, or starts where it ends.");
    }

    #[test]
    fn footage_loops_to_the_end_of_the_main() {
        let mut s = State::for_tests();
        s.scene.fps = 30;
        s.scene.frames = 200;
        let mut l = Layer::new();
        l.kind = "video".into();
        l.duration = 30.0;
        l.source_duration_ms = 2000.0;
        s.scene.layers.push(Arc::new(l));
        s.chosen = Some(0);
        loop_footage(&mut s);
        assert_eq!(s.status, "The footage loops every 30 frames to the end of the Main.");
        let l = &s.scene.layers[0];
        assert!(l.time_remap);
        assert_eq!(l.duration, 200.0);
        let keys = l.p[slot::TIME_REMAP].keys.keys();
        assert_eq!(keys.len(), 2);
        assert_eq!((keys[0].frame, keys[0].value), (0.0, 0.0));
        assert!((keys[1].frame - (30.0 - LOOP_NUDGE)).abs() < 1e-12);
        assert_eq!(String::from_utf16_lossy(l.p[slot::TIME_REMAP].expression.text()), CYCLE);
        // Played over and over: frame 35 shows what frame 5 did, and frame 65 what 5 did again.
        let frames = wavy_core::project::frame::Frames::new(&s.scene);
        let at = |frame: f64| wavy_media::footage::layer_footage_time(&s.scene.layers[0], &frames, 0, frame, 30);
        assert_eq!(at(35.0), at(5.0));
        assert_eq!(at(65.0), at(5.0));
        assert_ne!(at(5.0), at(6.0));
        // Looped already: nothing changes and no undo step is taken.
        let steps = s.scene.clone();
        loop_footage(&mut s);
        assert_eq!(s.status, "The footage loops to the end of the Main already.");
        assert_eq!(s.scene.layers[0].duration, steps.layers[0].duration);
        // Undo gives the layer back as it was.
        s.undo();
        assert!(!s.scene.layers[0].time_remap);
        assert_eq!(s.scene.layers[0].duration, 30.0);
        // A layer that is not video says so.
        s.scene.layers[0] = Arc::new(Layer::new());
        loop_footage(&mut s);
        assert_eq!(s.status, "Select a video layer to loop its footage.");
    }
}
