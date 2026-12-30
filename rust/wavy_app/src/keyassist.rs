//! Animation > Keyframe Assistant and the keyframe dialogs, as the Qt program
//! has them: Amplify, Repeat, Stagger, Even Speed, Exponential Scale, Steady
//! Zoom, Keyframe Interpolation, Keyframe Speed and the Ease Curves.

use crate::modal::ShowModal as _;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use eframe::egui::{self, Pos2, Stroke, Vec2};
use wavy_core::keys::{self, Ease, Key};
use wavy_core::keyframes::Point;
use wavy_core::project::frame::Frames;
use wavy_core::project::{slot, AdditionalTransform, Json, Layer, Object, Scene, PROPERTY_COUNT};

use crate::app::State;
use crate::theme;

type Pick = (usize, usize, usize);

fn plural(n: usize) -> &'static str {
    if n == 1 {
        ""
    } else {
        "s"
    }
}

fn property_count(l: &Layer) -> usize {
    PROPERTY_COUNT + l.extra_curves.len()
}

// ---- Properties keyed as one -------------------------------------------------------

fn transform_group(p: usize) -> usize {
    match p {
        slot::POSITION_X | slot::POSITION_Y | slot::POSITION_Z => slot::POSITION_X,
        slot::SCALE_X | slot::SCALE_Y | slot::SCALE_Z => slot::SCALE_X,
        slot::ROTATION | slot::ROTATION_X | slot::ROTATION_Y => slot::ROTATION,
        slot::ANCHOR_X | slot::ANCHOR_Y | slot::ANCHOR_Z => slot::ANCHOR_X,
        _ => p,
    }
}

/// The slot of an Additional Transform's part ("PositionX"), if it has it.
fn part_slot(l: &Layer, at: &AdditionalTransform, part: &str) -> Option<usize> {
    l.find_extra(&wavy_core::project::transform_curve(&at.id, part))
}

/// lockedScaleAxes: the scale axes locked together with `p`, else `p` alone.
pub(crate) fn locked_axes(l: &Layer, p: usize) -> Vec<usize> {
    for at in &l.additional_transforms {
        let [x, y, z] = ["ScaleX", "ScaleY", "ScaleZ"].map(|part| part_slot(l, at, part));
        if !at.separate_scale && at.lock_scale && (x == Some(p) || y == Some(p) || (l.three_d && z == Some(p))) {
            return [x, y, z.filter(|_| l.three_d)].into_iter().flatten().collect();
        }
    }
    if !l.separate_scale && l.lock_scale {
        if l.three_d && matches!(p, slot::SCALE_X | slot::SCALE_Y | slot::SCALE_Z) {
            return vec![slot::SCALE_X, slot::SCALE_Y, slot::SCALE_Z];
        }
        if !l.three_d && matches!(p, slot::SCALE_X | slot::SCALE_Y) {
            return vec![slot::SCALE_X, slot::SCALE_Y];
        }
    }
    vec![p]
}

/// The axes of an Additional Transform keyed with `p`, if it is one of its.
fn stacked_axes(l: &Layer, p: usize) -> Option<Vec<usize>> {
    for at in &l.additional_transforms {
        let three = l.three_d;
        let group = |names: [&str; 3]| -> Option<[Option<usize>; 3]> {
            let found = names.map(|n| part_slot(l, at, n));
            (found[0] == Some(p) || found[1] == Some(p) || (three && found[2] == Some(p))).then_some(found)
        };
        let axes = if let Some(a) = group(["AnchorX", "AnchorY", "AnchorZ"]) {
            (!at.separate_anchor).then_some([a[0], a[1], a[2].filter(|_| three)])
        } else if let Some(a) = group(["PositionX", "PositionY", "PositionZ"]) {
            (!at.separate_position).then_some([a[0], a[1], a[2].filter(|_| three)])
        } else if let Some(a) = group(["ScaleX", "ScaleY", "ScaleZ"]) {
            (!at.separate_scale).then_some([a[0], a[1], a[2].filter(|_| three)])
        } else {
            let turn = ["RotationX", "RotationY", "Rotation"].map(|n| part_slot(l, at, n));
            (three && turn.contains(&Some(p)) && !at.separate_rotation).then_some(turn)
        };
        let axes: Vec<usize> = axes.into_iter().flatten().flatten().collect();
        if !axes.is_empty() {
            return Some(axes);
        }
    }
    None
}

/// A keyed point's axes, a keyed colour's channels: one control, keyed together.
fn point_axes(l: &Layer, p: usize) -> Option<Vec<usize>> {
    wavy_core::project::parts::of(l, p).map(|parts| parts.curves().to_vec())
}

/// pairedDimensionAxes: the properties edited together with `p`.
pub fn paired(l: &Layer, p: usize) -> Vec<usize> {
    let locked = locked_axes(l, p);
    if locked.len() > 1 {
        return locked;
    }
    if p >= PROPERTY_COUNT {
        if let Some(axes) = point_axes(l, p).or_else(|| stacked_axes(l, p)) {
            return axes;
        }
    }
    let (separate, axes): (bool, Vec<usize>) = match transform_group(p) {
        slot::POSITION_X => (l.separate_position, if l.three_d { vec![slot::POSITION_X, slot::POSITION_Y, slot::POSITION_Z] } else { vec![slot::POSITION_X, slot::POSITION_Y] }),
        slot::SCALE_X => (l.separate_scale, if l.three_d { vec![slot::SCALE_X, slot::SCALE_Y, slot::SCALE_Z] } else { vec![slot::SCALE_X, slot::SCALE_Y] }),
        slot::ROTATION => (l.separate_rotation, if l.three_d { vec![slot::ROTATION_X, slot::ROTATION_Y, slot::ROTATION] } else { vec![slot::ROTATION] }),
        slot::ANCHOR_X => (l.separate_anchor, if l.three_d { vec![slot::ANCHOR_X, slot::ANCHOR_Y, slot::ANCHOR_Z] } else { vec![slot::ANCHOR_X, slot::ANCHOR_Y] }),
        _ => (true, vec![p]),
    };
    if separate || !axes.contains(&p) {
        vec![p]
    } else {
        axes
    }
}

pub(crate) fn key_at(l: &Layer, p: usize, frame: f64) -> Option<usize> {
    l.at(p)?.keys.keys().iter().position(|k| (k.frame - frame).abs() < 1e-6)
}

/// The picks with their paired axes' keys at the same frames.
pub fn expand_paired(scene: &Scene, picks: &BTreeSet<Pick>) -> BTreeSet<Pick> {
    let mut out = BTreeSet::new();
    for &(li, p, k) in picks {
        let Some(l) = scene.layers.get(li) else { continue };
        let Some(key) = l.at(p).and_then(|c| c.keys.keys().get(k)) else { continue };
        out.insert((li, p, k));
        for axis in paired(l, p) {
            if let Some(at) = key_at(l, axis, key.frame) {
                out.insert((li, axis, at));
            }
        }
    }
    out
}

fn by_curve(picks: &BTreeSet<Pick>) -> BTreeMap<(usize, usize), Vec<usize>> {
    let mut out: BTreeMap<(usize, usize), Vec<usize>> = BTreeMap::new();
    for &(li, p, k) in picks {
        out.entry((li, p)).or_default().push(k);
    }
    out
}

/// Each picked curve's first and last picked key's frame.
fn spans(scene: &Scene, picks: &BTreeSet<Pick>) -> BTreeMap<(usize, usize), (f64, f64)> {
    let mut spans: BTreeMap<(usize, usize), (f64, f64)> = BTreeMap::new();
    for &(li, p, k) in picks {
        let Some(key) = scene.layers.get(li).and_then(|l| l.at(p)).and_then(|c| c.keys.keys().get(k)) else { continue };
        let f = key.frame;
        spans.entry((li, p)).and_modify(|s| *s = (s.0.min(f), s.1.max(f))).or_insert((f, f));
    }
    spans
}

/// A property's keys written, kept in time order.
fn edit_keys(scene: &mut Scene, li: usize, p: usize, f: impl FnOnce(&mut keys::List)) {
    let Some(l) = scene.layers.get_mut(li) else { return };
    let Some(curve) = Arc::make_mut(l).at_mut(p) else { return };
    curve.keys.edit(|list| {
        f(list);
        keys::msvc_sort(list.keys_mut(), &|a: &Key, b: &Key| a.frame < b.frame);
    });
}

fn replace_keys(list: &mut keys::List, made: &[Key]) {
    list.clear();
    for k in made {
        list.push(*k);
    }
}

/// A finished change put in as one undo step.
fn commit(s: &mut State, next: Scene, keys: BTreeSet<Pick>) {
    s.history.checkpoint(&s.scene);
    s.scene = next;
    s.keys = keys;
    s.mark();
}

/// The keys at these frames, picked again where they are now.
fn repick(scene: &Scene, at: &[(usize, usize, f64)]) -> BTreeSet<Pick> {
    let mut out = BTreeSet::new();
    for &(li, p, frame) in at {
        if let Some(k) = scene.layers.get(li).and_then(|l| key_at(l, p, frame)) {
            out.insert((li, p, k));
        }
    }
    out
}

// ---- The assistants -------------------------------------------------------------------

/// Amplify Keyframes: the picked values spread from a still point by
/// `percent`. `around`: 0 the first picked key, 1 the middle of the picked
/// values, 2 the last, 3 zero.
pub fn amplify(s: &mut State, percent: f64, around: usize) {
    let picks = expand_paired(&s.scene, &s.keys);
    if picks.is_empty() {
        s.status = "Pick the keyframes to amplify.".into();
        return;
    }
    let gain = percent / 100.0;
    if (gain - 1.0).abs() < 1e-12 {
        s.status = "At 100% the keyframes stay as they are.".into();
        return;
    }
    let mut next = s.scene.clone();
    let mut amplified = 0;
    for ((li, p), picked) in by_curve(&picks) {
        edit_keys(&mut next, li, p, |list| {
            let keys = list.keys_mut();
            let picked: Vec<usize> = picked.iter().copied().filter(|&i| i < keys.len()).collect();
            let (Some(&first), Some(&last)) = (picked.first(), picked.last()) else { return };
            let low = picked.iter().map(|&i| keys[i].value).fold(f64::MAX, f64::min);
            let high = picked.iter().map(|&i| keys[i].value).fold(f64::MIN, f64::max);
            let pivot = match around {
                1 => (low + high) / 2.0,
                2 => keys[last].value,
                3 => 0.0,
                _ => keys[first].value,
            };
            for &i in &picked {
                let k = &mut keys[i];
                k.value = pivot + (k.value - pivot) * gain;
                if k.custom && k.absolute {
                    k.curve[1] *= gain;
                }
                if k.has_spatial {
                    k.spatial_out = [k.spatial_out[0] * gain, k.spatial_out[1] * gain];
                    k.spatial_in = [k.spatial_in[0] * gain, k.spatial_in[1] * gain];
                }
                if i > 0 && keys[i - 1].custom && keys[i - 1].absolute {
                    keys[i - 1].curve[3] *= gain;
                }
                amplified += 1;
            }
            for i in 0..keys.len().saturating_sub(1) {
                if !keys[i].has_norm_curve || !(picked.contains(&i) || picked.contains(&(i + 1))) {
                    continue;
                }
                let dv = keys[i + 1].value - keys[i].value;
                if dv.abs() > 1e-3 {
                    keys[i].norm_curve = [(keys[i].curve[1] / dv).clamp(-3.0, 3.0), (keys[i].curve[3] / dv).clamp(-3.0, 3.0)];
                } else {
                    keys[i].has_norm_curve = false;
                }
            }
        });
    }
    commit(s, next, picks);
    s.status = format!("{amplified} keyframe{} amplified to {percent}%.", plural(amplified));
}

/// Repeat Keyframes: the picked span again `times` more, `mode` 0 Loop, 1
/// Back and Forth, 2 Carry On, `gap` frames between.
pub fn repeat(s: &mut State, times: i32, mode: i32, gap: f64) {
    let picks = expand_paired(&s.scene, &s.keys);
    if picks.is_empty() || times < 1 {
        s.status = "Pick the keyframes to repeat: the first and last of a move, or all of it.".into();
        return;
    }
    let spans = spans(&s.scene, &picks);
    let first = spans.values().map(|s| s.0).fold(f64::MAX, f64::min);
    let last = spans.values().map(|s| s.1).fold(f64::MIN, f64::max);
    if spans.is_empty() || !(last - first > 1e-6) {
        s.status = "Pick keyframes at two times or more: what happens between them is what repeats.".into();
        return;
    }
    let mode = mode.clamp(0, 2);
    let period = last - first + gap.max(0.0);
    // As many repeats as fit before the next keyframe after the picked ones.
    let mut room = times;
    let mut blocked_at = 0.0;
    for (&(li, p), &(a, b)) in &spans {
        let l = &s.scene.layers[li];
        let next_key = l.at(p).map(|c| c.keys.keys().iter().filter(|k| k.frame > b + 1e-6).map(|k| k.frame).fold(f64::MAX, f64::min)).unwrap_or(f64::MAX);
        if next_key == f64::MAX {
            continue;
        }
        let mut fits = 0;
        while fits < room {
            let n = fits + 1;
            let reach = if mode == 1 && n % 2 == 1 { first + last - a } else { b } + f64::from(n) * period;
            if reach > next_key - 1e-6 {
                break;
            }
            fits += 1;
        }
        if fits < room {
            room = fits;
            blocked_at = next_key + l.start;
        }
    }
    if room < 1 {
        s.status = format!("No room to repeat: a keyframe at frame {blocked_at} comes right after the picked ones.");
        return;
    }
    let mut next = s.scene.clone();
    for (&(li, p), &(a, b)) in &spans {
        edit_keys(&mut next, li, p, |list| {
            let keys: Vec<Key> = list.keys().to_vec();
            let inside: Vec<usize> = (0..keys.len()).filter(|&i| keys[i].frame >= a - 1e-6 && keys[i].frame <= b + 1e-6).collect();
            let (Some(&from), Some(&to)) = (inside.first(), inside.last()) else { return };
            let forward: Vec<Key> = keys[from..=to].to_vec();
            // Backwards: turned round in time, mirrored across the picked keys
            // of every property together.
            let mut turned = wavy_core::project::KeyList::from_keys(&forward);
            turned.edit(|l| {
                keys::reverse(l, 0, forward.len() as i32 - 1);
            });
            let mirror = first + last - (forward[0].frame + forward[forward.len() - 1].frame);
            let turned: Vec<Key> = turned.keys().iter().map(|k| Key { frame: k.frame + mirror, ..*k }).collect();
            let rise = forward[forward.len() - 1].value - forward[0].value;
            let mut made: Vec<Key> = keys[..=to].to_vec();
            for n in 1..=room {
                let mut again: Vec<Key> = if mode == 1 && n % 2 == 1 { turned.clone() } else { forward.clone() };
                for k in &mut again {
                    k.frame += f64::from(n) * period;
                    if mode == 2 {
                        k.value += f64::from(n) * rise;
                    }
                }
                let end = made.len() - 1;
                let begins = again[0];
                let level = (begins.value - made[end].value).abs() <= 1e-9 * 1.0f64.max(begins.value.abs()).max(made[end].value.abs());
                let mut skip = 0;
                if (begins.frame - made[end].frame).abs() < 1e-6 {
                    if level {
                        let ended = &mut made[end];
                        ended.ease = begins.ease;
                        ended.curve = begins.curve;
                        ended.custom = begins.custom;
                        ended.absolute = begins.absolute;
                        ended.has_norm_curve = begins.has_norm_curve;
                        ended.norm_curve = begins.norm_curve;
                        ended.spatial_out = begins.spatial_out;
                        ended.has_spatial = ended.has_spatial || begins.has_spatial;
                        skip = 1;
                    } else {
                        made[end].ease = keys::ease_by_name("hold");
                        made[end].custom = false;
                        if again.len() > 1 && again[1].frame > begins.frame + 1.0 + 1e-6 {
                            again[0].frame += 1.0;
                        } else {
                            skip = 1;
                        }
                    }
                } else {
                    made[end].ease = if level { Ease::LINEAR } else { keys::ease_by_name("hold") };
                    made[end].custom = false;
                    made[end].spatial_out = [0.0, 0.0];
                    again[0].spatial_in = [0.0, 0.0];
                }
                made.extend_from_slice(&again[skip.min(again.len())..]);
            }
            made.extend_from_slice(&keys[to + 1..]);
            replace_keys(list, &made);
        });
    }
    commit(s, next, BTreeSet::new());
    let mut note = format!("The picked keyframes repeat {room} more time{}.", if room == 1 { "" } else { "s" });
    if room < times {
        note += &format!(" A keyframe at frame {blocked_at} leaves room for no more.");
    }
    s.status = note;
}

/// Stagger Keyframes: each selected layer's keys `step` frames after the one
/// before. `order`: 0 top first, 1 bottom first, 2 from the middle, 3 shuffled.
pub fn stagger(s: &mut State, step: f64, order: usize) {
    let mut layers: Vec<usize> = s
        .targets()
        .into_iter()
        .filter(|&i| s.scene.layers.get(i).is_some_and(|l| (0..property_count(l)).any(|p| l.at(p).is_some_and(|c| !c.keys.is_empty()))))
        .collect();
    layers.sort_unstable();
    if layers.len() < 2 || step.abs() < 1e-9 {
        s.status = "Select two or more layers with keyframes to stagger.".into();
        return;
    }
    let n = layers.len();
    let mut rank: Vec<f64> = (0..n)
        .map(|i| match order {
            1 => (n - 1 - i) as f64,
            2 => (i as f64 - (n - 1) as f64 / 2.0).abs(),
            _ => i as f64,
        })
        .collect();
    if order == 3 {
        let mut seed = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(1, |d| d.as_nanos() as u64) | 1;
        let mut places: Vec<usize> = (0..n).collect();
        for i in (1..n).rev() {
            seed ^= seed >> 12;
            seed ^= seed << 25;
            seed ^= seed >> 27;
            places.swap(i, (seed.wrapping_mul(0x2545_F491_4F6C_DD1D) % (i as u64 + 1)) as usize);
        }
        rank = places.into_iter().map(|p| p as f64).collect();
    }
    let least = rank.iter().copied().fold(f64::MAX, f64::min) * step;
    let most = rank.iter().copied().fold(f64::MIN, f64::max) * step;
    let base = if step < 0.0 { -most } else { -least };
    let mut next = s.scene.clone();
    for (i, &li) in layers.iter().enumerate() {
        let by = rank[i] * step + base;
        if by.abs() < 1e-9 {
            continue;
        }
        let count = property_count(&next.layers[li]);
        for p in 0..count {
            if next.layers[li].at(p).is_some_and(|c| !c.keys.is_empty()) {
                edit_keys(&mut next, li, p, |list| list.keys_mut().iter_mut().for_each(|k| k.frame += by));
            }
        }
    }
    commit(s, next, BTreeSet::new());
    s.status = format!("{n} layers' keyframes staggered {} frame{} apart.", step.abs(), if (step.abs() - 1.0).abs() < 1e-9 { "" } else { "s" });
}

/// Even Speed: the picked keys between the first and last moved in time so
/// as much ground is covered in every frame between them.
pub fn even_speed(s: &mut State) {
    let mut picked: BTreeMap<(usize, usize), Vec<f64>> = BTreeMap::new();
    for &(li, p, k) in &s.keys {
        let Some(key) = s.scene.layers.get(li).and_then(|l| l.at(p)).and_then(|c| c.keys.keys().get(k)) else { continue };
        let group = if transform_group(p) == slot::POSITION_X { slot::POSITION_X } else { p };
        picked.entry((li, group)).or_default().push(key.frame);
    }
    let mut moves: Vec<(usize, Vec<usize>, Vec<f64>, Vec<f64>)> = Vec::new();
    let mut blocked = false;
    {
        let frames_of = Frames::new(&s.scene);
        for (&(li, group), frames) in &mut picked {
            frames.sort_by(f64::total_cmp);
            frames.dedup_by(|a, b| (*a - *b).abs() < 1e-3);
            if frames.len() < 3 {
                continue;
            }
            let l = &s.scene.layers[li];
            let axes = if group == slot::POSITION_X {
                if l.three_d {
                    vec![slot::POSITION_X, slot::POSITION_Y, slot::POSITION_Z]
                } else {
                    vec![slot::POSITION_X, slot::POSITION_Y]
                }
            } else {
                vec![group]
            };
            let (first, last) = (frames[0], frames[frames.len() - 1]);
            // Every keyframe between must be one of them, none only timing.
            let clear = axes.iter().all(|&a| {
                l.at(a).is_none_or(|c| {
                    c.keys.keys().iter().all(|k| k.frame <= first + 1e-3 || k.frame >= last - 1e-3 || (!k.timing && frames.iter().any(|f| (k.frame - f).abs() < 1e-3)))
                })
            });
            if !clear {
                blocked = true;
                continue;
            }
            let where_at = |f: f64| -> [f64; 3] {
                if group == slot::POSITION_X {
                    let (x, y) = frames_of.local_position(li, f);
                    [x, y, if l.three_d { frames_of.value(li, slot::POSITION_Z as i32, f) } else { 0.0 }]
                } else {
                    [frames_of.value(li, group as i32, f), 0.0, 0.0]
                }
            };
            let mut reach = vec![0.0];
            for i in 0..frames.len() - 1 {
                let mut length = 0.0;
                let mut was = where_at(frames[i]);
                for step in 1..=64 {
                    let now = where_at(frames[i] + (frames[i + 1] - frames[i]) * f64::from(step) / 64.0);
                    length += ((now[0] - was[0]).powi(2) + (now[1] - was[1]).powi(2) + (now[2] - was[2]).powi(2)).sqrt();
                    was = now;
                }
                reach.push(reach[i] + length);
            }
            let total = reach[reach.len() - 1];
            if total < 1e-9 {
                continue;
            }
            let mut to: Vec<f64> = reach.iter().map(|r| first + (last - first) * r / total).collect();
            *to.last_mut().expect("three or more") = last;
            if !to.windows(2).all(|w| w[1] > w[0] + 1e-3) {
                blocked = true;
                continue;
            }
            if to.iter().zip(frames.iter()).any(|(a, b)| (a - b).abs() > 1e-6) {
                moves.push((li, axes, frames.clone(), to));
            }
        }
    }
    if moves.is_empty() {
        s.status = if blocked {
            "Even Speed needs every keyframe between the first and the last picked, and some ground covered between each.".into()
        } else {
            "Pick three or more keyframes on a property to even out its speed.".into()
        };
        return;
    }
    let mut next = s.scene.clone();
    let mut moved = 0;
    let mut kept = Vec::new();
    for (li, axes, from, to) in moves {
        for &axis in &axes {
            edit_keys(&mut next, li, axis, |list| {
                for k in list.keys_mut() {
                    if let Some(i) = from.iter().position(|f| (k.frame - f).abs() < 1e-3) {
                        if (to[i] - k.frame).abs() > 1e-6 {
                            moved += 1;
                        }
                        k.frame = to[i];
                        kept.push((li, axis, to[i]));
                    }
                }
            });
        }
    }
    let keys = repick(&next, &kept);
    commit(s, next, keys);
    s.status = format!("{moved} keyframe time{} evened out.", plural(moved));
}

/// Exponential Scale: between picked Scale keys, a key on every frame so the
/// layer grows by the same factor each one.
pub fn exponential_scale(s: &mut State) {
    let mut groups: BTreeMap<(usize, usize), (Vec<usize>, Vec<f64>)> = BTreeMap::new();
    for &(li, p, k) in &s.keys {
        if transform_group(p) != slot::SCALE_X {
            continue;
        }
        let Some(l) = s.scene.layers.get(li) else { continue };
        let Some(key) = l.at(p).and_then(|c| c.keys.keys().get(k)) else { continue };
        let axes = paired(l, p);
        let group = groups.entry((li, *axes.iter().min().unwrap_or(&p))).or_insert_with(|| (axes.clone(), Vec::new()));
        group.1.push(key.frame);
    }
    let mut plans: Vec<(usize, usize, Vec<Key>, Vec<f64>)> = Vec::new();
    let mut added = 0;
    let mut blocked = false;
    for (&(li, _), (axes, frames)) in &mut groups {
        frames.sort_by(f64::total_cmp);
        frames.dedup_by(|a, b| (*a - *b).abs() < 1e-6);
        if frames.len() < 2 {
            continue;
        }
        let l = &s.scene.layers[li];
        for &axis in axes.iter() {
            let Some(c) = l.at(axis) else { continue };
            let keys = c.keys.keys();
            let (mut made, mut straight) = (Vec::new(), Vec::new());
            for pair in frames.windows(2) {
                let (from, to) = (pair[0], pair[1]);
                let (Some(a), Some(b)) = (keys.iter().find(|k| (k.frame - from).abs() < 1e-6), keys.iter().find(|k| (k.frame - to).abs() < 1e-6)) else { continue };
                let between = keys.iter().any(|k| k.frame > from + 1e-6 && k.frame < to - 1e-6);
                let (va, vb) = (a.value, b.value);
                if between || va * vb <= 0.0 {
                    blocked = true;
                    continue;
                }
                if (va - vb).abs() < 1e-6 {
                    continue;
                }
                let mut any = false;
                let mut f = from.floor() + 1.0;
                while f < to - 1e-6 {
                    if f > from + 1e-6 {
                        made.push(Key { frame: f, value: va * (vb / va).powf((f - from) / (to - from)), ease: Ease::LINEAR, ..Key::default() });
                        any = true;
                    }
                    f += 1.0;
                }
                if any {
                    straight.push(from);
                }
            }
            if !made.is_empty() {
                added += made.len();
                plans.push((li, axis, made, straight));
            }
        }
    }
    if plans.is_empty() {
        s.status = if blocked {
            "Exponential Scale needs two picked Scale keyframes with none between, both larger than zero (or both smaller).".into()
        } else {
            "Pick two or more Scale keyframes, a frame or more apart, to scale between them exponentially.".into()
        };
        return;
    }
    let mut next = s.scene.clone();
    for (li, axis, made, straight) in plans {
        edit_keys(&mut next, li, axis, |list| {
            for k in list.keys_mut() {
                if straight.iter().any(|f| (k.frame - f).abs() < 1e-6) {
                    k.ease = Ease::LINEAR;
                    k.custom = false;
                }
            }
            for k in &made {
                list.push(*k);
            }
        });
    }
    let kept: Vec<(usize, usize, f64)> = groups.iter().flat_map(|(&(li, _), (axes, frames))| axes.iter().flat_map(move |&a| frames.iter().map(move |&f| (li, a, f)))).collect();
    let keys = repick(&next, &kept);
    commit(s, next, keys);
    s.status = format!("Exponential Scale added {added} keyframe{}.", plural(added));
}

/// Steady Zoom: between the first and last picked key of a size, the value
/// changes by the same factor every frame, as a few Bezier keys.
pub fn steady_zoom(s: &mut State) {
    let picks = expand_paired(&s.scene, &s.keys);
    if picks.is_empty() {
        s.status = "Pick two keyframes of a Scale, Zoom or depth for Steady Zoom.".into();
        return;
    }
    let mut zooms = Vec::new();
    let (mut planar, mut crossing, mut flat) = (false, false, false);
    for ((li, p), (a, b)) in spans(&s.scene, &picks) {
        if p == slot::POSITION_X || p == slot::POSITION_Y {
            planar = true;
            continue;
        }
        if b - a < 2.0 {
            continue;
        }
        let Some(c) = s.scene.layers[li].at(p) else { continue };
        let (from, to) = (c.keyed_at(a), c.keyed_at(b));
        if !(from * to > 0.0) {
            crossing = true;
            continue;
        }
        if (to / from).ln().abs() < 1e-9 {
            flat = true;
            continue;
        }
        zooms.push((li, p, a, b, from, to));
    }
    if zooms.is_empty() {
        s.status = if planar {
            "Steady Zoom evens out sizes and depths, not a path across the frame.".into()
        } else if crossing {
            "Steady Zoom needs both ends on the same side of zero: a zoom can't pass through 0.".into()
        } else if flat {
            "Both picked keyframes hold the same value: there is no zoom to even out.".into()
        } else {
            "Pick two keyframes of a Scale, Zoom or depth, at least two frames apart.".into()
        };
        return;
    }
    let mut next = s.scene.clone();
    let mut total = 0;
    for &(li, p, first, last, from, to) in &zooms {
        let length = last - first;
        let growth = (to / from).ln();
        let value = |f: f64| from * (growth * (f - first) / length).exp();
        let slope = |f: f64| value(f) * growth / length;
        let pieces = ((growth.abs() / 0.2489).ceil() as i64).clamp(1, (length.floor() as i64).max(1));
        let mut frames = vec![first];
        for i in 1..pieces {
            frames.push((first + length * i as f64 / pieces as f64).round());
        }
        frames.push(last);
        frames.dedup();
        edit_keys(&mut next, li, p, |list| {
            let mut made: Vec<Key> = list.keys().iter().copied().filter(|k| !(k.frame > first + 1e-6 && k.frame < last - 1e-6)).collect();
            for &f in &frames[1..frames.len() - 1] {
                made.push(Key { frame: f, value: value(f), ..Key::default() });
            }
            made.sort_by(|a, b| a.frame.total_cmp(&b.frame));
            for pair in frames.windows(2) {
                let Some(a) = made.iter_mut().find(|k| (k.frame - pair[0]).abs() < 1e-6) else { continue };
                let dt = pair[1] - pair[0];
                a.ease = Ease::CUSTOM;
                a.custom = true;
                a.absolute = true;
                a.has_norm_curve = false;
                a.curve = [1.0 / 3.0, slope(pair[0]) * dt / 3.0, 2.0 / 3.0, -slope(pair[1]) * dt / 3.0];
            }
            replace_keys(list, &made);
        });
        total += frames.len();
        sync_locked(&mut next, li, p);
    }
    let n = zooms.len();
    commit(s, next, BTreeSet::new());
    s.status = format!("Steady Zoom: {n} curve{} now grow{} by the same factor every frame ({total} keys).", plural(n), if n == 1 { "s" } else { "" });
}

/// The other axes of a locked scale keyed as `p` is, each in proportion.
fn sync_locked(scene: &mut Scene, li: usize, p: usize) {
    let l = &scene.layers[li];
    let axes = locked_axes(l, p);
    let Some(source) = l.at(p).map(|c| (c.keys.keys().to_vec(), c.base)) else { return };
    if axes.len() <= 1 || source.0.is_empty() {
        return;
    }
    for dst in axes.into_iter().filter(|&a| a != p) {
        let ratio = wavy_core::edit::locked_scale_ratio(&scene.layers[li], p, dst);
        edit_keys(scene, li, dst, |list| {
            let made: Vec<Key> = source
                .0
                .iter()
                .map(|k| {
                    let mut k = *k;
                    k.value *= ratio;
                    if k.custom && k.absolute {
                        k.curve[1] *= ratio;
                        k.curve[3] *= ratio;
                    }
                    k
                })
                .collect();
            replace_keys(list, &made);
        });
    }
}

// ---- The Ease Curves -------------------------------------------------------------------

/// Name, leaving curve, both-ends curve.
const CURVES: [(&str, &str, &str, [f64; 4], [f64; 4]); 8] = [
    ("Gentle (sine)", "Gentle (sine)", "Gentle (sine)", [0.133, 0.0, 0.39, 0.0], [0.364, 0.0, 0.636, 1.0]),
    ("Soft (quad)", "Soft (quad)", "Soft (quad)", [0.11, 0.0, 0.503, 0.0], [0.449, 0.0, 0.551, 1.0]),
    ("Medium (cubic)", "Medium (cubic)", "Medium (cubic)", [0.325, 0.0, 0.67, 0.0], [0.66, 0.0, 0.34, 1.0]),
    ("Strong (quart)", "Strong (quart)", "Strong (quart)", [0.501, 0.0, 0.748, 0.0], [0.775, 0.0, 0.225, 1.0]),
    ("Stronger (quint)", "Stronger (quint)", "Stronger (quint)", [0.658, 0.0, 0.78, 0.0], [0.843, 0.0, 0.157, 1.0]),
    ("Sharpest (expo)", "Sharpest (expo)", "Sharpest (expo)", [0.718, 0.0, 0.84, 0.0], [0.895, 0.0, 0.105, 1.0]),
    ("Round (circ)", "Round (circ)", "Round (circ)", [0.553, 0.0, 1.0, 0.45], [0.863, 0.033, 0.137, 0.967]),
    ("Wind Up (back)", "Overshoot (back)", "Wind Up and Overshoot (back)", [0.365, 0.0, 0.66, -0.56], [0.72, -0.334, 0.28, 1.334]),
];

/// Ease Curves > On the Beat: the four moves the film Lifelike (karya/lifelike)
/// is animated with -- the name, what it is for, and its curve over a stretch
/// of so many seconds. None is as slow to leave as to arrive: such a curve is
/// fastest halfway between two beats, where nothing is heard.
type BeatMove = (&'static str, &'static str, fn(f64) -> [f64; 4]);
const BEAT_MOVES: [BeatMove; 4] = [
    (
        "Throw",
        "Fast from its first frame, then a glide that is still going when the next key throws it on. For keys on every beat.",
        |_| [0.09, 0.40, 0.28, 0.87],
    ),
    (
        "Camera Push",
        "Lets go softly for a few frames, however long the move is, then goes most of the way in its first third and glides. For a camera on the beat.",
        camera_push,
    ),
    ("Long Landing", "Quickly there, then a long, soft stop. For what comes to rest.", |_| [0.16, 0.0, 0.06, 1.0]),
    ("Rush to the Cut", "Faster and faster to its last key. Put that key on the cut.", |_| [0.70, 0.0, 0.96, 0.50]),
];

/// Camera Push lets go in the same time however long it goes on: its leaving
/// handle is 0.038 seconds. As a share of the stretch, a long push would
/// answer its beat late.
fn camera_push(seconds: f64) -> [f64; 4] {
    let n = seconds.max(1e-3);
    [(0.038 / n).clamp(0.012, 1.0 / 3.0), 0.0, 0.10 + 0.07 * (0.6 / n).min(1.0), 0.90]
}

fn arriving(c: [f64; 4]) -> [f64; 4] {
    [1.0 - c[2], 1.0 - c[3], 1.0 - c[0], 1.0 - c[1]]
}

/// The stretches the picked keys mark, each as its first key.
fn stretches(scene: &Scene, picks: &BTreeSet<Pick>) -> Vec<Pick> {
    let mut out = Vec::new();
    for &(li, p, k) in picks {
        let Some(n) = scene.layers.get(li).and_then(|l| l.at(p)).map(|c| c.keys.len()) else { continue };
        if n < 2 || k >= n {
            continue;
        }
        let before = k > 0 && picks.contains(&(li, p, k - 1));
        let after = k + 1 < n && picks.contains(&(li, p, k + 1));
        if after {
            out.push((li, p, k));
        } else if !before {
            out.push(if k + 1 < n { (li, p, k) } else { (li, p, k - 1) });
        }
    }
    out
}

/// How many of these keys the person sees: X and Y keyed as one are one.
fn seen(scene: &Scene, keys: impl Iterator<Item = (usize, usize, f64)>) -> usize {
    keys.map(|(li, p, frame)| (li, paired(&scene.layers[li], p).into_iter().min(), frame.to_bits())).collect::<BTreeSet<_>>().len()
}

/// How the stretch from `from` to `next` plays, as a curve from 0 to 1.
fn stretch_curve(from: &Key, next: &Key) -> [f64; 4] {
    if !from.custom {
        return match from.ease.kind {
            keys::KIND_LINEAR => [0.0, 0.0, 1.0, 1.0],
            keys::KIND_EASE_IN => [0.42, 0.0, 1.0, 1.0],
            keys::KIND_EASE_OUT => [0.0, 0.0, 0.58, 1.0],
            _ => [0.42, 0.0, 0.58, 1.0],
        };
    }
    if !from.absolute {
        return from.curve;
    }
    let change = next.value - from.value;
    if change.abs() > 1e-9 {
        return [from.curve[0], from.curve[1] / change, from.curve[2], 1.0 + from.curve[3] / change];
    }
    if from.has_norm_curve {
        return [from.curve[0], from.norm_curve[0], from.curve[2], 1.0 + from.norm_curve[1]];
    }
    [from.curve[0], 0.0, from.curve[2], 1.0]
}

/// The first picked stretch's curve and whether it holds.
fn picked_curve(s: &State) -> Option<([f64; 4], bool)> {
    let list = stretches(&s.scene, &s.keys);
    let pair = |&(li, p, k): &Pick| -> Option<(Key, Key)> {
        let keys = s.scene.layers.get(li)?.at(p)?.keys.keys();
        Some((*keys.get(k)?, *keys.get(k + 1)?))
    };
    let chosen = list
        .iter()
        .find(|x| pair(x).is_some_and(|(a, b)| !a.custom || !a.absolute || a.has_norm_curve || (b.value - a.value).abs() > 1e-9))
        .or_else(|| list.first())?;
    let (a, b) = pair(chosen)?;
    Some((stretch_curve(&a, &b), a.ease.kind == keys::KIND_HOLD))
}

pub fn set_curve(s: &mut State, curve: [f64; 4], hold: bool) {
    shape_stretches(s, "Ease Curve", hold, |_| curve);
}

/// Each picked stretch takes the curve `curve` gives for its length in seconds.
fn shape_stretches(s: &mut State, what: &str, hold: bool, curve: impl Fn(f64) -> [f64; 4]) {
    let picks = expand_paired(&s.scene, &s.keys);
    let list = stretches(&s.scene, &picks);
    if list.is_empty() {
        s.status = "Pick the keyframes whose stretch takes the curve.".into();
        return;
    }
    let mut next = s.scene.clone();
    let fps = f64::from(s.scene.fps.max(1));
    let count = seen(&s.scene, list.iter().filter_map(|&(li, p, k)| Some((li, p, s.scene.layers[li].at(p)?.keys.keys().get(k)?.frame))));
    for (li, p, k) in list {
        edit_keys(&mut next, li, p, |keys| {
            let frames = keys.keys().get(k + 1).map_or(0.0, |b| b.frame - keys.keys()[k].frame);
            if let Some(key) = keys.keys_mut().get_mut(k) {
                key.ease = if hold { keys::ease_by_name("hold") } else { Ease::CUSTOM };
                key.custom = !hold;
                key.absolute = false;
                if !hold {
                    key.curve = curve(frames / fps);
                }
                key.has_norm_curve = false;
                key.norm_curve = [0.0, 0.0];
            }
        });
        sync_locked(&mut next, li, p);
    }
    commit(s, next, picks);
    s.status = format!("{what} set on {count} stretch{}.", if count == 1 { "" } else { "es" });
}

/// The curves kept with Keep Curve..., from the settings.
fn kept_curves() -> Vec<(String, [f64; 4])> {
    let text = match wavy_script::settings::app_get("keyframes", "keptCurves") {
        wavy_script::V::Str(t) => t.to_string(),
        _ => return Vec::new(),
    };
    let doc = wavy_core::json::parse(text.as_bytes());
    let Json::Array(list) = Json::read(&doc, doc.root()) else { return Vec::new() };
    list.iter()
        .filter_map(|v| {
            let o = v.as_object()?;
            let name = o.text("name").to_string().split_whitespace().collect::<Vec<_>>().join(" ");
            let Some(Json::Array(n)) = o.get("curve") else { return None };
            if name.is_empty() || n.len() != 4 {
                return None;
            }
            let at = |i: usize| match &n[i] {
                Json::Double(d) => *d,
                Json::Integer(i) => *i as f64,
                _ => 0.0,
            };
            Some((name, [at(0), at(1), at(2), at(3)]))
        })
        .collect()
}

fn store_curves(curves: &[(String, [f64; 4])]) {
    let list: Vec<Json> = curves
        .iter()
        .map(|(name, c)| {
            let mut o = Object::new();
            o.insert("name", Json::String(name.as_str().into()));
            o.insert("curve", Json::Array(c.iter().map(|&v| Json::Double(v)).collect()));
            Json::Object(o)
        })
        .collect();
    let mut text = Vec::new();
    wavy_core::project::value::write_array_text(&list, true, &mut text);
    wavy_script::settings::app_set("keyframes", "keptCurves", &wavy_script::V::from(String::from_utf8_lossy(&text).into_owned()));
}

/// A curve from 0 to 1 as the line its entry shows.
fn curve_line(curve: [f64; 4]) -> Vec<(f64, f64)> {
    (0..=32)
        .map(|k| {
            let t = f64::from(k) / 32.0;
            let r = 1.0 - t;
            let along = |a: f64, b: f64| 3.0 * r * r * t * a + 3.0 * r * t * t * b + t * t * t;
            (along(curve[0], curve[2]), along(curve[1], curve[3]))
        })
        .collect()
}

/// An entry of the curves' menus, picked anywhere along its row like any other:
/// how it moves drawn small, then its name. `tip`: what it is for, said when
/// the pointer rests on it ("": nothing).
fn drawn_entry(ui: &mut egui::Ui, line: &[(f64, f64)], name: &str, tip: &str, enabled: bool) -> bool {
    let picture = egui::Atom::paint(Vec2::splat(18.0), |ui, args| {
        let low = line.iter().map(|p| p.1).fold(0.0f64, f64::min);
        let high = line.iter().map(|p| p.1).fold(1.0f64, f64::max);
        let (left, bottom) = (args.rect.left() + 2.0, args.rect.bottom() - 2.0);
        let points = line.iter().map(|&(x, y)| Pos2::new(left + 14.0 * x as f32, bottom - 14.0 * ((y - low) / (high - low)) as f32)).collect();
        ui.painter().add(egui::Shape::line(points, Stroke::new(1.5, theme::hex(0x8C92A6))));
    });
    let entry = ui.add_enabled(enabled, egui::Button::new((picture, name)));
    if !tip.is_empty() {
        // Beside the menu: under the entry it would lie over the next ones.
        let mut said = if enabled { egui::Tooltip::for_enabled(&entry) } else { egui::Tooltip::for_disabled(&entry) };
        said.popup = said.popup.align(egui::RectAlign::RIGHT_START).gap(10.0);
        said.show(|ui| {
            ui.set_max_width(ui.spacing().tooltip_width);
            ui.label(tip);
        });
    }
    entry.clicked()
}

/// Animation > Keyframe Assistant > Ease Curves.
pub fn ease_menu(ui: &mut egui::Ui, s: &mut State) {
    let picked = picked_curve(s);
    for (way, family) in ["Slow at Both Ends", "Slow to Arrive", "Slow to Leave"].into_iter().enumerate() {
        ui.menu_button(family, |ui| {
            for (leave, arrive, both, out, ends) in CURVES {
                let (shaped, name) = match way {
                    0 => (ends, both),
                    1 => (arriving(out), arrive),
                    _ => (out, leave),
                };
                if drawn_entry(ui, &curve_line(shaped), name, "", picked.is_some()) {
                    set_curve(s, shaped, false);
                    ui.close();
                }
            }
        });
    }
    ui.menu_button("Spring and Bounce", |ui| {
        for (name, how) in SETTLES {
            if drawn_entry(ui, &settle_line(how), name, "", picked.is_some()) {
                set_settle(s, how, name);
                ui.close();
            }
        }
    });
    ui.menu_button("On the Beat", |ui| {
        for (name, tip, curve) in BEAT_MOVES {
            // Drawn as it goes over a beat of 100 a minute.
            if drawn_entry(ui, &curve_line(curve(0.6)), name, tip, picked.is_some()) {
                shape_stretches(s, name, false, curve);
                ui.close();
            }
        }
    });
    ui.separator();
    if ui.add_enabled(picked.is_some(), egui::Button::new("Copy Curve")).clicked() {
        s.copied_curve = picked;
        s.status = "Curve copied.".into();
        ui.close();
    }
    if ui.add_enabled(picked.is_some() && s.copied_curve.is_some(), egui::Button::new("Paste Curve")).clicked() {
        if let Some((curve, hold)) = s.copied_curve {
            set_curve(s, curve, hold);
        }
        ui.close();
    }
    if ui.add_enabled(picked.is_some_and(|p| !p.1), egui::Button::new("Keep Curve\u{2026}")).clicked() {
        let n = kept_curves().len() + 1;
        s.keyassist = Some(Window::Keep(format!("Curve {n}"), picked.expect("enabled").0));
        ui.close();
    }
    let kept = kept_curves();
    if kept.is_empty() {
        return;
    }
    ui.separator();
    for (name, curve) in &kept {
        if drawn_entry(ui, &curve_line(*curve), name, "", picked.is_some()) {
            set_curve(s, *curve, false);
            ui.close();
        }
    }
    ui.menu_button("Forget a Kept Curve", |ui| {
        for (name, _) in &kept {
            if ui.button(name).clicked() {
                let left: Vec<_> = kept.iter().filter(|(n, _)| !n.eq_ignore_ascii_case(name)).cloned().collect();
                store_curves(&left);
                ui.close();
            }
        }
    });
}

// ---- Spring and Bounce ------------------------------------------------------------

/// How a stretch arrives at its last key when it springs or bounces there
/// (the Elastic and Bounce eases of After Effects' motion designers; the Qt
/// program has none): past the key and back, a little less each time; or
/// dropping onto it and hopping off it, lower each time.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Settle {
    /// The share of the way gone, 1 - 2^(-decay t) cos(swing t), at t of the stretch.
    Elastic { decay: f64, swing: f64 },
    /// A fall onto the last key, then `bounces` hops, each leaving `give` as
    /// fast as the one before.
    Bounce { give: f64, bounces: u32 },
}

/// Ease Curves > Spring and Bounce. "Elastic" is easeOutElastic, "Bounce"
/// easeOutBounce, as motion designers know them.
pub const SETTLES: [(&str, Settle); 4] = [
    ("Elastic", Settle::Elastic { decay: 10.0, swing: 20.0 * std::f64::consts::PI / 3.0 }),
    ("Elastic, Gentle", Settle::Elastic { decay: 12.0, swing: 4.0 * std::f64::consts::PI }),
    ("Bounce", Settle::Bounce { give: 0.5, bounces: 3 }),
    ("Bounce, Light", Settle::Bounce { give: 0.35, bounces: 2 }),
];

/// A bounce's fall (the share of the stretch it takes) and its impacts, the
/// first at the fall's end and the last the stretch's own end.
fn bounce_impacts(give: f64, bounces: u32) -> (f64, Vec<f64>) {
    let total = 1.0 + (1..=bounces).map(|i| 2.0 * give.powi(i as i32)).sum::<f64>();
    let fall = 1.0 / total;
    let mut impacts = vec![fall];
    let mut at = fall;
    for i in 1..=bounces {
        at += 2.0 * give.powi(i as i32) * fall;
        impacts.push(at);
    }
    if let Some(last) = impacts.last_mut() {
        *last = 1.0;
    }
    (fall, impacts)
}

impl Settle {
    /// The share of the way gone at `t` of the stretch, as it would be with
    /// its turns anywhere in time (the menu's pictures; keys go on frames).
    pub fn at(self, t: f64) -> f64 {
        let t = t.clamp(0.0, 1.0);
        match self {
            Settle::Elastic { decay, swing } => {
                if t >= 1.0 {
                    1.0
                } else {
                    1.0 - (-decay * t).exp2() * (swing * t).cos()
                }
            }
            Settle::Bounce { give, bounces } => {
                let (fall, impacts) = bounce_impacts(give, bounces);
                if t <= fall {
                    let s = t / fall;
                    return s * s;
                }
                for pair in impacts.windows(2) {
                    if t <= pair[1] {
                        let d = pair[1] - pair[0];
                        let s = (t - pair[0]) / d;
                        let height = (d / (2.0 * fall)).powi(2);
                        return 1.0 - 4.0 * height * s * (1.0 - s);
                    }
                }
                1.0
            }
        }
    }
}

/// A key Spring and Bounce puts down: its frame, the share of the way gone
/// there, and how fast that share changes as it arrives and as it leaves (a
/// share a frame) -- different only where a bounce hits.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Beat {
    frame: f64,
    share: f64,
    arriving: f64,
    leaving: f64,
}

/// The keys a stretch from frame `fa` to `fb` springs or bounces through, its
/// two ends included, on whole frames: a spring's turns, a bounce's impacts
/// and the tops of its hops. Each one where the motion really is then, with
/// its real speed, so the curves between follow it (a bounce's exactly: each
/// piece is a parabola).
fn beats(how: Settle, fa: f64, fb: f64) -> Vec<Beat> {
    let span = fb - fa;
    let mut out = vec![Beat { frame: fa, share: 0.0, arriving: 0.0, leaving: 0.0 }];
    let room = |out: &Vec<Beat>, frame: f64| frame > out.last().map_or(fa, |b| b.frame) + 0.5 && frame < fb - 0.5;
    match how {
        Settle::Elastic { decay, swing } => {
            let ln2 = std::f64::consts::LN_2;
            let speed = |t: f64| (-decay * t).exp2() * (decay * ln2 * (swing * t).cos() + swing * (swing * t).sin()) / span;
            out[0].leaving = speed(0.0);
            // Where it stops and turns: past the last key, short of it, past...
            let mut t = (std::f64::consts::PI - (decay * ln2 / swing).atan()) / swing;
            while t < 0.98 && (-decay * t).exp2() > 0.002 {
                let frame = (fa + t * span).round();
                if room(&out, frame) {
                    let at = (frame - fa) / span;
                    let v = speed(at);
                    out.push(Beat { frame, share: how.at(at), arriving: v, leaving: v });
                }
                t += std::f64::consts::PI / swing;
            }
            out.push(Beat { frame: fb, share: 1.0, arriving: 0.0, leaving: 0.0 });
        }
        Settle::Bounce { give, bounces } => {
            let (_, impacts) = bounce_impacts(give, bounces);
            let mut hits: Vec<f64> = Vec::new();
            for &t in &impacts[..impacts.len() - 1] {
                let frame = (fa + t * span).round();
                if frame > hits.last().copied().unwrap_or(fa) + 0.5 && frame < fb - 0.5 {
                    hits.push(frame);
                }
            }
            hits.push(fb);
            // The fall, share ((f - fa) / drop)^2; each hop as high as the
            // bounce makes it (give squared, then to the fourth...), however
            // the frames round its length.
            let drop = hits[0] - fa;
            let mut arriving = 2.0 / drop;
            for (i, &hit) in hits.iter().enumerate() {
                let Some(&next) = hits.get(i + 1) else {
                    out.push(Beat { frame: hit, share: 1.0, arriving, leaving: 0.0 });
                    break;
                };
                let d = next - hit;
                if d < 2.0 {
                    // No frame for a hop's top: it rests from here.
                    out.push(Beat { frame: hit, share: 1.0, arriving, leaving: 0.0 });
                    arriving = 0.0;
                    continue;
                }
                let height = give.powi(2 * (i as i32 + 1)).min(0.95);
                let hop = |f: f64| {
                    let s = (f - hit) / d;
                    (1.0 - 4.0 * height * s * (1.0 - s), -4.0 * height * (1.0 - 2.0 * s) / d)
                };
                out.push(Beat { frame: hit, share: 1.0, arriving, leaving: hop(hit).1 });
                let top = (hit + d / 2.0).round();
                if top > hit + 0.5 && top < next - 0.5 {
                    let (share, v) = hop(top);
                    out.push(Beat { frame: top, share, arriving: v, leaving: v });
                }
                arriving = hop(next).1;
            }
        }
    }
    out
}

/// How far a segment's handles reach -- a share of its time, leaving and
/// arriving, what After Effects calls influence -- for it to keep closest to
/// `truth`, its slopes as they are: `from` and `to` are a frame, a value and
/// a slope (value a frame).
fn fitted_reach(from: (f64, f64, f64), to: (f64, f64, f64), truth: &dyn Fn(f64) -> f64) -> (f64, f64) {
    let ((f0, v0, m0), (f1, v1, m1)) = (from, to);
    let dt = f1 - f0;
    let strays = |a: f64, b: f64| {
        let xs = [f0, f0 + a * dt, f1 - b * dt, f1];
        let ys = [v0, v0 + m0 * a * dt, v1 - m1 * b * dt, v1];
        let on = |c: &[f64; 4], u: f64| {
            let r = 1.0 - u;
            r * r * r * c[0] + 3.0 * r * r * u * c[1] + 3.0 * r * u * u * c[2] + u * u * u * c[3]
        };
        let mut worst = 0.0f64;
        for k in 1..16 {
            let t = f0 + dt * f64::from(k) / 16.0;
            let (mut lo, mut hi) = (0.0, 1.0);
            for _ in 0..30 {
                let mid = 0.5 * (lo + hi);
                if on(&xs, mid) < t {
                    lo = mid;
                } else {
                    hi = mid;
                }
            }
            worst = worst.max((on(&ys, 0.5 * (lo + hi)) - truth(t)).abs());
        }
        worst
    };
    // Coarsely, then finely about the best.
    let mut best = (1.0 / 3.0, 1.0 / 3.0);
    let mut least = strays(best.0, best.1);
    let mut look = |a: f64, b: f64, best: &mut (f64, f64)| {
        let (a, b) = (a.clamp(0.01, 1.0), b.clamp(0.01, 1.0));
        let e = strays(a, b);
        if e < least {
            least = e;
            *best = (a, b);
        }
    };
    for i in 1..=20 {
        for j in 1..=20 {
            look(f64::from(i) / 20.0, f64::from(j) / 20.0, &mut best);
        }
    }
    let centre = best;
    for i in -5..=5 {
        for j in -5..=5 {
            look(centre.0 + f64::from(i) / 100.0, centre.1 + f64::from(j) / 100.0, &mut best);
        }
    }
    best
}

/// The keys of a stretch from `a` to `b` that springs or bounces: `a` with its
/// new curve, then those put in between, each with the curve that leaves it.
/// A bounce's pieces are parabolas, drawn exactly with handles a third long;
/// a spring's handles reach as far as keeps them closest to it.
fn settled(how: Settle, a: &Key, b: &Key) -> Vec<Key> {
    let beats = beats(how, a.frame, b.frame);
    let change = b.value - a.value;
    let span = b.frame - a.frame;
    let value = |beat: &Beat| if beat.share == 1.0 { b.value } else { a.value + change * beat.share };
    let truth = |f: f64| a.value + change * how.at((f - a.frame) / span);
    let fit = matches!(how, Settle::Elastic { .. }) && change.abs() > 1e-9;
    let mut made: Vec<Key> = Vec::with_capacity(beats.len().saturating_sub(1));
    for (i, beat) in beats[..beats.len() - 1].iter().enumerate() {
        let mut key = if i == 0 {
            let mut k = *a;
            // Straight along its path to the first of the new keys.
            if k.has_spatial {
                k.spatial_out = [0.0, 0.0];
            }
            k
        } else {
            Key { frame: beat.frame, value: value(beat), continuous: (beat.arriving - beat.leaving).abs() < 1e-12, ..Key::default() }
        };
        let to = &beats[i + 1];
        let dt = to.frame - beat.frame;
        let (from_value, to_value) = (value(beat), value(to));
        let (m0, m1) = (beat.leaving * change, to.arriving * change);
        let (reach_out, reach_in) = if fit { fitted_reach((beat.frame, from_value, m0), (to.frame, to_value, m1), &truth) } else { (1.0 / 3.0, 1.0 / 3.0) };
        let out = Point { x: beat.frame + dt * reach_out, y: from_value + m0 * dt * reach_out };
        let inn = Point { x: to.frame - dt * reach_in, y: to_value - m1 * dt * reach_in };
        keys::set_segment(&mut key, to.frame, to_value, out, inn);
        made.push(key);
    }
    made
}

/// Ease Curves > Spring and Bounce: each picked stretch made to arrive with a
/// spring or a bounce, as keys on its turns eased to follow it -- one undo
/// step. Position's paired dimension is keyed with it, still or not, so its
/// path keeps every key.
pub fn set_settle(s: &mut State, how: Settle, name: &str) {
    let picks = expand_paired(&s.scene, &s.keys);
    let mut ends: Vec<(usize, usize, f64, f64)> = Vec::new();
    for (li, p, k) in stretches(&s.scene, &picks) {
        let Some(l) = s.scene.layers.get(li) else { continue };
        let Some(list) = l.at(p).map(|c| c.keys.keys()) else { continue };
        let (Some(a), Some(b)) = (list.get(k), list.get(k + 1)) else { continue };
        if a.ease.kind == keys::KIND_HOLD || b.frame - a.frame < 4.0 {
            continue;
        }
        if (b.value - a.value).abs() < 1e-9 && paired(l, p).len() < 2 {
            continue;
        }
        ends.push((li, p, a.frame, b.frame));
    }
    if ends.is_empty() {
        s.status = format!("{name}: pick keyframes 4 frames or more apart whose values differ (not a Hold).");
        return;
    }
    let mut next = s.scene.clone();
    let mut added = Vec::new();
    for &(li, p, fa, fb) in &ends {
        let Some(list) = next.layers.get(li).and_then(|l| l.at(p)).map(|c| c.keys.keys()) else { continue };
        let Some(ia) = list.iter().position(|k| (k.frame - fa).abs() < 1e-6) else { continue };
        // A locked axis already keyed in step with its partner is left as it is.
        let Some(b) = list.get(ia + 1).copied().filter(|b| (b.frame - fb).abs() < 1e-6) else { continue };
        let made = settled(how, &list[ia], &b);
        added.extend(made[1..].iter().map(|k| (li, p, k.frame)));
        edit_keys(&mut next, li, p, |keys| {
            for k in keys.keys_mut() {
                if (k.frame - fa).abs() < 1e-6 {
                    *k = made[0];
                } else if (k.frame - fb).abs() < 1e-6 && k.has_spatial {
                    k.spatial_in = [0.0, 0.0];
                }
            }
            for k in &made[1..] {
                keys.push(*k);
            }
        });
        sync_locked(&mut next, li, p);
    }
    let kept: Vec<(usize, usize, f64)> = ends.iter().flat_map(|&(li, p, fa, fb)| [(li, p, fa), (li, p, fb)]).collect();
    let picked = repick(&next, &kept);
    let count = seen(&next, ends.iter().map(|&(li, p, fa, _)| (li, p, fa)));
    let added = seen(&next, added.into_iter());
    commit(s, next, picked);
    s.status = format!("{name}: {added} keyframe{} put in on {count} stretch{}.", plural(added), if count == 1 { "" } else { "es" });
}

/// A spring or a bounce as the line its entry shows.
fn settle_line(how: Settle) -> Vec<(f64, f64)> {
    (0..=48).map(|k| f64::from(k) / 48.0).map(|t| (t, how.at(t))).collect()
}

// ---- Keyframe Speed ----------------------------------------------------------------

/// A keyframe as Keyframe Speed reads and sets it.
#[derive(Clone)]
pub struct Target {
    pub(crate) layer: usize,
    pub(crate) axes: Vec<usize>,
    pub(crate) frame: f64,
    /// Its speed is along its path.
    pub(crate) place: bool,
    /// A scale kept in proportion.
    pub(crate) locked: bool,
}

#[derive(Clone, Copy, Default)]
pub(crate) struct Side {
    pub(crate) there: bool,
    pub(crate) speed: f64,
    pub(crate) influence: f64,
    /// Whether the move has a handle on this side at all: a linear move, or
    /// an ease with none here, leaves with its speed but no influence to drag.
    pub(crate) drawn: bool,
}

pub(crate) fn percent(p: usize) -> bool {
    matches!(p, slot::SCALE_X | slot::SCALE_Y | slot::SCALE_Z | slot::OPACITY)
}

pub(crate) fn is_place(p: usize) -> bool {
    matches!(transform_group(p), slot::POSITION_X | slot::ANCHOR_X)
}

pub(crate) fn targets(scene: &Scene, picks: &BTreeSet<Pick>) -> Vec<Target> {
    let mut seen = BTreeSet::new();
    let mut out = Vec::new();
    for &(li, p, k) in picks {
        let Some(l) = scene.layers.get(li) else { continue };
        let Some(frame) = l.at(p).and_then(|c| c.keys.keys().get(k)).map(|k| k.frame) else { continue };
        let mut axes = paired(l, p);
        let beside = |axis: usize| -> Option<(f64, f64)> {
            let keys = l.at(axis)?.keys.keys();
            let k = key_at(l, axis, frame)?;
            Some((if k > 0 { keys[k - 1].frame } else { -1e300 }, if k + 1 < keys.len() { keys[k + 1].frame } else { 1e300 }))
        };
        let own = beside(p);
        let together = axes.len() > 1 && axes.iter().all(|&a| matches!((beside(a), own), (Some((x, y)), Some((u, v))) if (x - u).abs() < 1e-6 && (y - v).abs() < 1e-6));
        if !together {
            axes = vec![p];
        }
        let locked = together && locked_axes(l, p).len() > 1;
        let place = together && !locked && is_place(p);
        if seen.insert((li, *axes.iter().min().unwrap_or(&p), (frame * 1e6).round() as i64)) {
            out.push(Target { layer: li, axes, frame, place, locked });
        }
    }
    out.sort_by(|a, b| (a.layer, a.frame, a.axes[0]).partial_cmp(&(b.layer, b.frame, b.axes[0])).unwrap_or(std::cmp::Ordering::Equal));
    out
}

/// The segment on one side of a target: its first key on each axis.
fn segment(l: &Layer, t: &Target, out: bool) -> Option<Vec<usize>> {
    t.axes
        .iter()
        .map(|&axis| {
            let keys = l.at(axis)?.keys.keys();
            let k = key_at(l, axis, t.frame)?;
            let a = if out { k as isize } else { k as isize - 1 };
            (a >= 0 && (a as usize) + 1 < keys.len() && keys[a as usize].ease.kind != keys::KIND_HOLD).then_some(a as usize)
        })
        .collect()
}

fn key_of(l: &Layer, axis: usize, i: usize) -> Key {
    l.at(axis).map_or_else(Key::default, |c| c.keys.keys()[i])
}

fn reference(l: &Layer, t: &Target, first: &[usize]) -> usize {
    let mut best = 0;
    let mut most = -1.0;
    for (i, &axis) in t.axes.iter().enumerate() {
        let moved = (key_of(l, axis, first[i] + 1).value - key_of(l, axis, first[i]).value).abs();
        if moved > most {
            most = moved;
            best = i;
        }
    }
    best
}

/// How far along a place's path a segment's progress carries it.
fn path_reach(l: &Layer, t: &Target, first: &[usize], out: bool) -> f64 {
    let (mut chord, mut depth) = (0.0, 0.0);
    let (mut ix, mut iy) = (None, None);
    for (i, &axis) in t.axes.iter().enumerate() {
        let moved = key_of(l, axis, first[i] + 1).value - key_of(l, axis, first[i]).value;
        chord += moved * moved;
        if axis == slot::POSITION_X {
            ix = Some(i);
        } else if axis == slot::POSITION_Y {
            iy = Some(i);
        } else {
            depth += moved * moved;
        }
    }
    let chord = chord.sqrt();
    let (Some(ix), Some(iy)) = (ix, iy) else { return chord };
    let step = usize::from(!out);
    let x = key_of(l, slot::POSITION_X, first[ix] + step);
    let y = key_of(l, slot::POSITION_Y, first[iy] + step);
    let drawn = if x.has_spatial {
        x
    } else if y.has_spatial {
        y
    } else {
        return chord;
    };
    let h = if out { drawn.spatial_out } else { drawn.spatial_in };
    let reach = (9.0 * (h[0] * h[0] + h[1] * h[1]) + depth).sqrt();
    if reach > 1e-6 {
        reach
    } else {
        chord
    }
}

/// segmentSlope: the speed at one end and how far its handle reaches.
fn slope(a: &Key, b: &Key, out: bool) -> (f64, f64) {
    let dt = b.frame - a.frame;
    if !(dt > 0.0) {
        return (0.0, 0.0);
    }
    let c = keys::segment_points(a, b);
    let from = if out { c[0] } else { c[3] };
    let towards = if out { [c[1], c[2], c[3]] } else { [c[2], c[1], c[0]] };
    let reach = ((towards[0].x - from.x).abs() / dt).min(1.0);
    for point in towards {
        let run = point.x - from.x;
        if run.abs() > 1e-9 * dt {
            return ((point.y - from.y) / run, reach);
        }
    }
    (0.0, reach)
}

/// setSegmentSlope: one side set to leave (or reach) at `slope`.
fn set_slope(a: &mut Key, b: &Key, out: bool, speed: f64, reach: f64) {
    let dt = b.frame - a.frame;
    if !(dt > 0.0) {
        return;
    }
    let c = keys::segment_points(a, b);
    let (other_slope, other_reach) = slope(a, b, !out);
    let mut other = if out { c[2] } else { c[1] };
    if other_reach < 1e-6 {
        other = if out { Point { x: b.frame - dt / 6.0, y: b.value - other_slope * dt / 6.0 } } else { Point { x: a.frame + dt / 6.0, y: a.value + other_slope * dt / 6.0 } };
    }
    let r = dt * reach.clamp(0.001, 1.0);
    if out {
        let at = Point { x: a.frame + r, y: a.value + speed * r };
        keys::set_segment(a, b.frame, b.value, at, other);
    } else {
        let at = Point { x: b.frame - r, y: b.value - speed * r };
        keys::set_segment(a, b.frame, b.value, other, at);
    }
}

pub(crate) fn read_side(l: &Layer, t: &Target, out: bool, fps: f64) -> Side {
    let Some(first) = segment(l, t, out) else { return Side::default() };
    let r = reference(l, t, &first);
    let a = key_of(l, t.axes[r], first[r]);
    let b = key_of(l, t.axes[r], first[r] + 1);
    let (speed, mut influence) = slope(&a, &b, out);
    let drawn = influence >= 1e-6;
    if !drawn {
        influence = 1.0 / 6.0;
    }
    let shown = if percent(t.axes[0]) { 100.0 } else { 1.0 };
    let moved = b.value - a.value;
    let speed = if !t.place {
        speed * fps * shown
    } else if moved.abs() > 1e-9 {
        speed / moved * path_reach(l, t, &first, out) * fps
    } else {
        0.0
    };
    Side { there: true, speed, influence, drawn }
}

/// writeVelocity: false where the timing went past what a path's curves hold.
pub(crate) fn write_side(scene: &mut Scene, t: &Target, out: bool, fps: f64, mut speed: f64, influence: f64) -> bool {
    let li = t.layer;
    let Some(first) = segment(&scene.layers[li], t, out) else { return true };
    if !t.place && percent(t.axes[0]) {
        speed /= 100.0;
    }
    let l = &scene.layers[li];
    let r = reference(l, t, &first);
    let a = key_of(l, t.axes[r], first[r]);
    let b = key_of(l, t.axes[r], first[r] + 1);
    let moved = b.value - a.value;
    let set = |scene: &mut Scene, axis: usize, i: usize, speed: f64| {
        let next = key_of(&scene.layers[li], axis, i + 1);
        edit_keys(scene, li, axis, |list| set_slope(&mut list.keys_mut()[i], &next, out, speed, influence));
    };
    if t.axes.len() == 1 {
        set(scene, t.axes[0], first[0], speed / fps);
        return true;
    }
    if moved.abs() < 1e-9 {
        for (i, &axis) in t.axes.iter().enumerate() {
            set(scene, axis, first[i], 0.0);
        }
        return true;
    }
    let slope_wanted = if t.place { speed / fps / path_reach(l, t, &first, out) * moved } else { speed / fps };
    set(scene, t.axes[r], first[r], slope_wanted);
    if t.locked {
        sync_locked(scene, li, t.axes[r]);
        return true;
    }
    let shape = key_of(&scene.layers[li], t.axes[r], first[r]);
    let mut norm = [shape.curve[1] / moved, shape.curve[3] / moved];
    let mut within = true;
    for v in &mut norm {
        if v.abs() > 3.0 {
            *v = v.clamp(-3.0, 3.0);
            within = false;
        }
    }
    for (i, &axis) in t.axes.iter().enumerate() {
        let l = &scene.layers[li];
        let axis_move = key_of(l, axis, first[i] + 1).value - key_of(l, axis, first[i]).value;
        let at = first[i];
        edit_keys(scene, li, axis, |list| {
            let k = &mut list.keys_mut()[at];
            k.ease = Ease::CUSTOM;
            k.custom = true;
            k.absolute = true;
            k.curve = [shape.curve[0], norm[0] * axis_move, shape.curve[2], norm[1] * axis_move];
            k.has_norm_curve = true;
            k.norm_curve = norm;
        });
    }
    within
}

/// What the Keyframe Speed dialog changes: only what was typed.
#[derive(Default)]
pub struct Change {
    in_speed: Option<f64>,
    in_influence: Option<f64>,
    out_speed: Option<f64>,
    out_influence: Option<f64>,
    continuous: Option<bool>,
}

pub fn set_velocity(s: &mut State, change: &Change) {
    let picks = expand_paired(&s.scene, &s.keys);
    let fps = f64::from(s.scene.fps.max(1));
    let plans: Vec<(Target, Side, Side)> = targets(&s.scene, &picks)
        .into_iter()
        .map(|t| {
            let l = &s.scene.layers[t.layer];
            let (i, o) = (read_side(l, &t, false, fps), read_side(l, &t, true, fps));
            (t, i, o)
        })
        .collect();
    let mirror = change.continuous.unwrap_or(false);
    let mut next = s.scene.clone();
    let (mut count, mut within) = (0, true);
    for (target, in_side, out_side) in &plans {
        let mut changed = false;
        let in_speed = change.in_speed.unwrap_or(in_side.speed);
        if in_side.there && (change.in_speed.is_some() || change.in_influence.is_some()) {
            within &= write_side(&mut next, target, false, fps, in_speed, change.in_influence.unwrap_or(in_side.influence));
            changed = true;
        }
        if out_side.there && (change.out_speed.is_some() || change.out_influence.is_some() || (mirror && in_side.there)) {
            let out_speed = if mirror && in_side.there { in_speed } else { change.out_speed.unwrap_or(out_side.speed) };
            within &= write_side(&mut next, target, true, fps, out_speed, change.out_influence.unwrap_or(out_side.influence));
            changed = true;
        }
        if let Some(c) = change.continuous {
            for &axis in &target.axes {
                if let Some(k) = key_at(&next.layers[target.layer], axis, target.frame) {
                    edit_keys(&mut next, target.layer, axis, |list| list.keys_mut()[k].continuous = c);
                }
            }
            changed = true;
        }
        count += usize::from(changed);
    }
    if count == 0 {
        return;
    }
    commit(s, next, picks);
    s.status = format!("Keyframe Speed set on {count} keyframe{}{}", plural(count), if within { "." } else { "; a path's timing was kept to the most its curve holds." });
}

// ---- The dialogs ---------------------------------------------------------------------

/// A dialog of this module, shown until answered.
pub enum Window {
    Amplify(f64, usize),
    Repeat(i32, i32, f64),
    Stagger(f64, usize),
    Interpolation(usize),
    Speed(SpeedDraft),
    Keep(String, [f64; 4]),
}

pub struct SpeedDraft {
    unit: &'static str,
    in_there: bool,
    out_there: bool,
    both: bool,
    values: [f64; 4],
    was: [f64; 4],
    continuous: bool,
    continuous_was: bool,
}

const KINDS: [(&str, &str); 5] = [("Linear", "linear"), ("Easy Ease (Bezier)", "easeInOut"), ("Ease In", "easeIn"), ("Ease Out", "easeOut"), ("Hold", "hold")];

fn setting(key: &str, default: f64) -> f64 {
    let (group, name) = key.split_once('/').unwrap_or(("", key));
    match wavy_script::settings::app_get(group, name) {
        wavy_script::V::Int(i) => f64::from(i),
        wavy_script::V::Num(n) => n,
        wavy_script::V::Str(t) => t.to_string().trim().parse().unwrap_or(default),
        _ => default,
    }
}

pub fn open_amplify(s: &mut State) {
    s.keyassist = Some(Window::Amplify(setting("amplifyKeys/amount", 150.0), setting("amplifyKeys/around", 0.0) as usize));
}

pub fn open_repeat(s: &mut State) {
    s.keyassist = Some(Window::Repeat(setting("repeatKeys/times", 3.0).clamp(1.0, 500.0) as i32, setting("repeatKeys/mode", 0.0) as i32, setting("repeatKeys/gap", 0.0)));
}

pub fn open_stagger(s: &mut State) {
    s.keyassist = Some(Window::Stagger(setting("stagger/step", 3.0), setting("stagger/order", 0.0) as usize));
}

pub fn open_interpolation(s: &mut State) {
    if s.keys.is_empty() {
        s.status = "Pick keyframes in the timeline to set how they ease.".into();
        return;
    }
    let now = s
        .keys
        .iter()
        .next()
        .and_then(|&(li, p, k)| s.scene.layers.get(li)?.at(p)?.keys.keys().get(k).map(|k| keys::ease_name(k.ease)))
        .and_then(|name| KINDS.iter().position(|(_, kind)| *kind == name))
        .unwrap_or(0);
    s.keyassist = Some(Window::Interpolation(now));
}

/// What a property's speed is counted in.
pub(crate) fn speed_unit(property: usize, place: bool) -> &'static str {
    let turn = property < PROPERTY_COUNT && transform_group(property) == slot::ROTATION;
    if place || is_place(property) {
        " px/s"
    } else if percent(property) {
        " %/s"
    } else if turn {
        "\u{00b0}/s"
    } else {
        " a second"
    }
}

pub fn open_speed(s: &mut State) {
    let picks = expand_paired(&s.scene, &s.keys);
    let list = targets(&s.scene, &picks);
    if list.is_empty() {
        s.status = "Select keyframes first: Keyframe Speed sets how fast they are reached and left.".into();
        return;
    }
    let fps = f64::from(s.scene.fps.max(1));
    let (mut in_side, mut out_side) = (Side::default(), Side::default());
    let (mut both, mut continuous) = (false, false);
    for t in &list {
        let l = &s.scene.layers[t.layer];
        let (i, o) = (read_side(l, t, false, fps), read_side(l, t, true, fps));
        if !in_side.there {
            in_side = i;
        }
        if !out_side.there {
            out_side = o;
        }
        if !both && i.there && o.there {
            both = true;
            continuous = (i.speed - o.speed).abs() <= 1e-6 * 1.0f64.max(i.speed.abs()).max(o.speed.abs());
        }
    }
    if !in_side.there && !out_side.there {
        s.status = "The selected keyframes hold, or have no keyframe beside them: there is no speed to set.".into();
        return;
    }
    let first = &list[0];
    let unit = speed_unit(first.axes[0], first.place);
    let values = [in_side.speed, in_side.influence * 100.0, out_side.speed, out_side.influence * 100.0];
    s.keyassist = Some(Window::Speed(SpeedDraft { unit, in_there: in_side.there, out_there: out_side.there, both, values, was: values, continuous, continuous_was: continuous }));
}

fn buttons(ui: &mut egui::Ui) -> Option<bool> {
    ui.add_space(4.0);
    crate::modal::ok_cancel(ui, "OK")
}

fn row(ui: &mut egui::Ui, name: &str, add: impl FnOnce(&mut egui::Ui)) {
    ui.horizontal(|ui| {
        ui.add_sized([110.0, 20.0], egui::Label::new(name).halign(egui::Align::Min));
        add(ui);
    });
}

fn combo(ui: &mut egui::Ui, id: &str, at: &mut usize, names: &[&str]) {
    egui::ComboBox::from_id_salt(id).width(190.0).selected_text(names[(*at).min(names.len() - 1)]).show_ui(ui, |ui| {
        for (i, name) in names.iter().enumerate() {
            ui.selectable_value(at, i, *name);
        }
    });
}

/// The dialog open, if one is.
pub fn windows(ctx: &egui::Context, s: &mut State) {
    let Some(mut window) = s.keyassist.take() else { return };
    let title = match window {
        Window::Amplify(..) => "Amplify Keyframes",
        Window::Repeat(..) => "Repeat Keyframes",
        Window::Stagger(..) => "Stagger Keyframes",
        Window::Interpolation(..) => "Keyframe Interpolation",
        Window::Speed(..) => "Keyframe Speed",
        Window::Keep(..) => "Keep Curve",
    };
    let mut answer = None;
    egui::Window::new(title).collapsible(false).resizable(false).show_modal(ctx, |ui| {
        ui.set_min_width(320.0);
        match &mut window {
            Window::Amplify(amount, around) => {
                row(ui, "Amount", |ui| {
                    ui.add(crate::params::DialogNumber::new(amount).range(-1000.0..=1000.0).suffix("%").max_decimals(1)).on_hover_text("150% makes the move bigger, 50% calmer, -100% turns it over.");
                });
                row(ui, "Around", |ui| combo(ui, "amplify around", around, &["The first picked key", "The middle of the picked values", "The last picked key", "Zero"]));
            }
            Window::Repeat(times, mode, gap) => {
                row(ui, "Repeats", |ui| {
                    ui.add(crate::params::DialogNumber::new(times).range(1..=500).suffix(" more"));
                });
                let mut at = (*mode).max(0) as usize;
                row(ui, "Each time", |ui| combo(ui, "repeat mode", &mut at, &["Loop", "Back and Forth", "Carry On"]));
                *mode = at as i32;
                row(ui, "Wait between", |ui| {
                    ui.add(crate::params::DialogNumber::new(gap).range(0.0..=100000.0).suffix(" frames").max_decimals(0));
                });
            }
            Window::Stagger(step, order) => {
                row(ui, "Between layers", |ui| {
                    ui.add(crate::params::DialogNumber::new(step).range(1.0..=600.0).suffix(" frames").max_decimals(0));
                });
                row(ui, "Order", |ui| combo(ui, "stagger order", order, &["Top layer first", "Bottom layer first", "From the middle out", "Shuffled"]));
            }
            Window::Interpolation(kind) => {
                let names: Vec<&str> = KINDS.iter().map(|k| k.0).collect();
                row(ui, "Between keyframes", |ui| combo(ui, "interpolation", kind, &names));
                ui.label("How each picked keyframe's value moves on to the next one: evenly, eased, or held until the next keyframe.");
            }
            Window::Speed(d) => {
                let unit = d.unit;
                let number = |ui: &mut egui::Ui, value: &mut f64, on: bool, low: f64, high: f64, suffix: &str| {
                    ui.add_enabled(on, crate::params::DialogNumber::new(value).range(low..=high).max_decimals(2).suffix(suffix));
                };
                ui.strong("Incoming");
                row(ui, "Speed", |ui| number(ui, &mut d.values[0], d.in_there, -1e6, 1e6, unit));
                row(ui, "Handle", |ui| number(ui, &mut d.values[1], d.in_there, 0.1, 100.0, "%"));
                ui.strong("Outgoing");
                let tied = d.continuous && d.both;
                if tied {
                    d.values[2] = d.values[0];
                }
                row(ui, "Speed", |ui| number(ui, &mut d.values[2], d.out_there && !tied, -1e6, 1e6, unit));
                row(ui, "Handle", |ui| number(ui, &mut d.values[3], d.out_there, 0.1, 100.0, "%"));
                ui.add_enabled(d.both, egui::Checkbox::new(&mut d.continuous, "Continuous: leaves at the speed it comes in"));
                ui.label("Speeds are a second, a place's along its path. Handle is how far the handle reaches towards the keyframe beside it, as a share of the time between them. What is left as it is stays each keyframe's own.");
            }
            Window::Keep(name, _) => {
                ui.label("Keep the picked stretch's curve under the name:");
                ui.text_edit_singleline(name).request_focus();
            }
        }
        answer = buttons(ui);
    });
    let set = |key: &str, value: f64| {
        let (group, name) = key.split_once('/').unwrap_or(("", key));
        wavy_script::settings::app_set(group, name, &wavy_script::V::Num(value));
    };
    match answer {
        None => s.keyassist = Some(window),
        Some(false) => {}
        Some(true) => match window {
            Window::Amplify(amount, around) => {
                set("amplifyKeys/amount", amount);
                set("amplifyKeys/around", around as f64);
                amplify(s, amount, around);
            }
            Window::Repeat(times, mode, gap) => {
                set("repeatKeys/times", f64::from(times));
                set("repeatKeys/mode", f64::from(mode));
                set("repeatKeys/gap", gap);
                repeat(s, times, mode, gap);
            }
            Window::Stagger(step, order) => {
                set("stagger/step", step);
                set("stagger/order", order as f64);
                stagger(s, step, order);
            }
            Window::Interpolation(kind) => s.ease(keys::ease_by_name(KINDS[kind.min(4)].1).kind),
            Window::Speed(d) => {
                let mut change = Change::default();
                if d.in_there && d.values[0] != d.was[0] {
                    change.in_speed = Some(d.values[0]);
                }
                if d.in_there && d.values[1] != d.was[1] {
                    change.in_influence = Some(d.values[1] / 100.0);
                }
                if !(d.continuous && d.both) && d.out_there && d.values[2] != d.was[2] {
                    change.out_speed = Some(d.values[2]);
                }
                if d.out_there && d.values[3] != d.was[3] {
                    change.out_influence = Some(d.values[3] / 100.0);
                }
                if d.both && (d.continuous != d.continuous_was || (d.continuous && change.in_speed.is_some())) {
                    change.continuous = Some(d.continuous);
                }
                set_velocity(s, &change);
            }
            Window::Keep(name, curve) => {
                let name = name.split_whitespace().collect::<Vec<_>>().join(" ");
                if !name.is_empty() {
                    let mut curves = kept_curves();
                    match curves.iter_mut().find(|(n, _)| n.eq_ignore_ascii_case(&name)) {
                        Some(there) => *there = (name, curve),
                        None => curves.push((name, curve)),
                    }
                    store_curves(&curves);
                }
            }
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scene_with(values: &[(f64, f64)]) -> Scene {
        let mut scene = Scene::default();
        let mut l = Layer::new();
        l.p[slot::OPACITY].keys = wavy_core::project::KeyList::from_keys(&values.iter().map(|&(frame, value)| Key { frame, value, ..Key::default() }).collect::<Vec<_>>());
        scene.layers.push(Arc::new(l));
        scene
    }

    #[test]
    fn stretches_follow_the_picks() {
        let scene = scene_with(&[(0.0, 0.0), (10.0, 1.0), (20.0, 0.0)]);
        let picks: BTreeSet<Pick> = [(0, slot::OPACITY, 2)].into();
        assert_eq!(stretches(&scene, &picks), vec![(0, slot::OPACITY, 1)]);
        let picks: BTreeSet<Pick> = [(0, slot::OPACITY, 0), (0, slot::OPACITY, 1)].into();
        assert_eq!(stretches(&scene, &picks), vec![(0, slot::OPACITY, 0)]);
    }

    /// A property keyed with these keys, read at `frame`.
    fn keyed(keys: &[Key], frame: f64) -> f64 {
        let mut l = Layer::new();
        l.p[slot::OPACITY].keys = wavy_core::project::KeyList::from_keys(keys);
        l.p[slot::OPACITY].keyed_at(frame)
    }

    /// easeOutBounce as motion designers know it.
    fn ease_out_bounce(x: f64) -> f64 {
        let (n1, d1) = (7.5625, 2.75);
        if x < 1.0 / d1 {
            n1 * x * x
        } else if x < 2.0 / d1 {
            let x = x - 1.5 / d1;
            n1 * x * x + 0.75
        } else if x < 2.5 / d1 {
            let x = x - 2.25 / d1;
            n1 * x * x + 0.9375
        } else {
            let x = x - 2.625 / d1;
            n1 * x * x + 0.984375
        }
    }

    /// Spring and Bounce's keys move as the motion they stand for: a bounce
    /// over 44 frames (its impacts and tops all on frames) is easeOutBounce
    /// itself, between frames too; a spring stays close to easeOutElastic.
    #[test]
    fn springs_and_bounces_are_keyed_as_they_move() {
        let a = Key { frame: 0.0, value: 0.0, ..Key::default() };
        let b = Key { frame: 44.0, value: 100.0, ..Key::default() };
        let (_, bounce) = SETTLES[2];
        let made = settled(bounce, &a, &b);
        let frames: Vec<f64> = made.iter().map(|k| k.frame).collect();
        assert_eq!(frames, vec![0.0, 16.0, 24.0, 32.0, 36.0, 40.0, 42.0], "impacts and the tops of the hops");
        let mut all = made.clone();
        all.push(b);
        for tenth in 0..=440 {
            let f = f64::from(tenth) / 10.0;
            let (got, want) = (keyed(&all, f), 100.0 * ease_out_bounce(f / 44.0));
            assert!((got - want).abs() < 1e-3, "bounce at {f}: {got}, not {want}");
            assert!((bounce.at(f / 44.0) * 100.0 - want).abs() < 1e-9, "the picture's bounce at {f}");
        }
        // A spring past the key and back, keyed on frames, close to the ideal one.
        let b = Key { frame: 30.0, value: 100.0, ..Key::default() };
        let (_, elastic) = SETTLES[0];
        let made = settled(elastic, &a, &b);
        assert!(made.len() >= 4, "{} keys", made.len());
        assert!(made.iter().all(|k| k.frame.fract() == 0.0), "keys on whole frames");
        let mut all = made.clone();
        all.push(b);
        let mut worst: f64 = 0.0;
        let mut highest: f64 = 0.0;
        for tenth in 0..=300 {
            let f = f64::from(tenth) / 10.0;
            let got = keyed(&all, f);
            worst = worst.max((got - 100.0 * elastic.at(f / 30.0)).abs());
            highest = highest.max(got);
        }
        assert!(worst < 2.0, "the spring strays {worst} from easeOutElastic");
        assert!(highest > 130.0, "it goes past the key: {highest}");
        assert!((keyed(&all, 30.0) - 100.0).abs() < 1e-9 && (keyed(&all, 40.0) - 100.0).abs() < 1e-9, "and rests there");
    }

    fn beat_move(name: &str) -> fn(f64) -> [f64; 4] {
        BEAT_MOVES.iter().find(|m| m.0 == name).expect("a move").2
    }

    /// On the Beat's curves are the film's own: what its project holds for
    /// moves of so many frames at 60 a second, its times rounded to frames.
    #[test]
    fn the_moves_of_a_beat_are_the_films() {
        let film = [
            ("Throw", 36.0, [0.09, 0.40, 0.28, 0.87]),
            ("Camera Push", 50.0, [0.0456, 0.0, 0.1504, 0.90]),
            ("Camera Push", 72.0, [0.0319, 0.0, 0.1352, 0.90]),
            ("Camera Push", 143.0, [0.0159, 0.0, 0.1176, 0.90]),
            ("Camera Push", 286.0, [0.012, 0.0, 0.1088, 0.90]),
            ("Long Landing", 71.0, [0.16, 0.0, 0.06, 1.0]),
            ("Rush to the Cut", 36.0, [0.70, 0.0, 0.96, 0.50]),
        ];
        for (name, frames, want) in film {
            let got = beat_move(name)(frames / 60.0);
            assert!(got.iter().zip(want).all(|(a, b)| (a - b).abs() < 3e-4), "{name} over {frames} frames: {got:?}, not {want:?}");
        }
    }

    /// Set on stretches of different lengths, each move goes on from key to
    /// key and never past one or back; it is quick or slow where it says; and
    /// a push lets go in as many frames over a long stretch as over a short.
    #[test]
    fn a_beat_throws_the_picked_stretches() {
        let mut s = State::for_tests();
        let begin = |s: &mut State| {
            s.scene = scene_with(&[(0.0, 0.0), (36.0, 1.0), (180.0, 0.25)]);
            s.scene.fps = 60;
            s.keys = (0..3).map(|k| (0, slot::OPACITY, k)).collect();
        };
        let list = |s: &State| s.scene.layers[0].p[slot::OPACITY].keys.keys().to_vec();
        for (name, _, curve) in BEAT_MOVES {
            begin(&mut s);
            let steps = s.history.steps().0;
            shape_stretches(&mut s, name, false, curve);
            assert_eq!(s.status, format!("{name} set on 2 stretches."));
            assert_eq!(s.history.steps().0, steps + 1, "one step to undo");
            let keys = list(&s);
            assert_eq!(keys.iter().map(|k| (k.frame, k.value)).collect::<Vec<_>>(), [(0.0, 0.0), (36.0, 1.0), (180.0, 0.25)], "the keys stay");
            for pair in keys.windows(2) {
                let (a, b) = (pair[0], pair[1]);
                let gone = |f: f64| (keyed(&keys, f) - a.value) / (b.value - a.value);
                let mut before = 0.0;
                for tenth in 0..=((b.frame - a.frame) * 10.0) as u32 {
                    let now = gone(a.frame + f64::from(tenth) / 10.0);
                    assert!(now > before - 1e-9 && now < 1.0 + 1e-9, "{name}: {now} after {before}");
                    before = now;
                }
                assert!((before - 1.0).abs() < 1e-9, "{name} arrives");
                let third = gone(a.frame + (b.frame - a.frame) / 3.0);
                assert!(if name == "Rush to the Cut" { third < 0.05 } else { third > 0.6 }, "{name}: {third} of the way by its first third");
            }
            s.undo();
            assert!(list(&s).iter().all(|k| !k.custom), "{name} undone");
        }
        begin(&mut s);
        shape_stretches(&mut s, "Camera Push", false, camera_push);
        let keys = list(&s);
        let (short, long) = (keys[0].curve[0] * 36.0, keys[1].curve[0] * 144.0);
        assert!((short - 2.28).abs() < 1e-9 && (long - 2.28).abs() < 1e-9, "frames to let go in: {short} and {long}");
        // Two frames are too few to let go in and still glide.
        assert!(camera_push(2.0 / 60.0)[0] < 0.34);
        // X and Y keyed as one: one stretch is said, not two, and as many new
        // keys as show on the row.
        for bounces in [false, true] {
            s.scene = scene_with(&[]);
            let l = Arc::make_mut(&mut s.scene.layers[0]);
            for (p, far) in [(slot::POSITION_X, 300.0), (slot::POSITION_Y, 80.0)] {
                l.p[p].keys = wavy_core::project::KeyList::from_keys(&[(0.0, 0.0), (44.0, far)].map(|(frame, value)| Key { frame, value, ..Key::default() }));
            }
            s.keys = [(0, slot::POSITION_X, 0)].into();
            if bounces {
                set_settle(&mut s, SETTLES[2].1, "Bounce");
                assert_eq!(s.status, "Bounce: 6 keyframes put in on 1 stretch.");
            } else {
                shape_stretches(&mut s, "Throw", false, beat_move("Throw"));
                assert_eq!(s.status, "Throw set on 1 stretch.");
            }
            let [x, y] = [slot::POSITION_X, slot::POSITION_Y].map(|p| s.scene.layers[0].p[p].keys.keys().iter().map(|k| k.frame).collect::<Vec<_>>());
            assert_eq!(x, y, "the path keeps every key");
        }
    }

    /// The four moves in the menu say what they are for, and are picked by a
    /// click at the far end of their row, however short their name; with no key
    /// picked they say it too, and do nothing.
    #[test]
    fn the_moves_of_a_beat_are_in_the_menu() {
        fn words(shape: &egui::Shape, into: &mut Vec<(String, egui::Rect)>) {
            match shape {
                egui::Shape::Text(t) => into.push((t.galley.text().to_string(), t.visual_bounding_rect())),
                egui::Shape::Vec(all) => all.iter().for_each(|s| words(s, into)),
                _ => {}
            }
        }
        for (name, tip, curve) in BEAT_MOVES {
            for picked in [true, false] {
                let mut s = State::for_tests();
                s.scene = scene_with(&[(0.0, 0.0), (36.0, 1.0)]);
                s.scene.fps = 60;
                if picked {
                    s.keys = [(0, slot::OPACITY, 0), (0, slot::OPACITY, 1)].into();
                }
                let (ctx, mut time) = (egui::Context::default(), 0.0);
                let mut frame = |s: &mut State, events: Vec<egui::Event>| {
                    time += 0.25;
                    let screen = egui::Rect::from_min_size(Pos2::ZERO, Vec2::new(900.0, 700.0));
                    let mut out = ctx.run_ui(egui::RawInput { screen_rect: Some(screen), time: Some(time), events, ..Default::default() }, |ui| ease_menu(ui, s));
                    out.textures_delta.clear();
                    let mut all = Vec::new();
                    out.shapes.iter().for_each(|s| words(&s.shape, &mut all));
                    all
                };
                let mut press = |s: &mut State, what: &str| {
                    let mut shown = Vec::new();
                    for _ in 0..4 {
                        shown = frame(s, Vec::new());
                    }
                    let of = |what: &str| shown.iter().find(|w| w.0 == what).map(|w| w.1);
                    let row = of(what).unwrap_or_else(|| panic!("{what} in the menu"));
                    let pos = Pos2::new(of("Rush to the Cut").map_or(row.center().x, |longest| longest.right() - 1.0), row.center().y);
                    let button = |pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
                    let mut said = Vec::new();
                    frame(s, vec![egui::Event::PointerMoved(pos)]);
                    for _ in 0..6 {
                        said = frame(s, Vec::new());
                    }
                    frame(s, vec![button(true)]);
                    frame(s, vec![button(false)]);
                    said
                };
                press(&mut s, "On the Beat");
                let said = press(&mut s, name);
                assert!(said.iter().any(|w| w.0 == tip), "{name} says what it is for");
                let key = s.scene.layers[0].p[slot::OPACITY].keys.keys()[0];
                assert_eq!(key.custom, picked, "{name}, a key picked: {picked}");
                assert!(!picked || key.curve == curve(0.6), "{name}: {:?}", key.curve);
            }
        }
    }

    /// Position's two dimensions keyed together keep their path's every key:
    /// the bounce shows on the path, the still dimension staying still.
    #[test]
    fn a_bounce_shows_on_a_motion_path() {
        let (_, bounce) = SETTLES[2];
        let x = settled(bounce, &Key { frame: 0.0, value: 0.0, ..Key::default() }, &Key { frame: 44.0, value: 100.0, ..Key::default() });
        let y = settled(bounce, &Key { frame: 0.0, value: 50.0, ..Key::default() }, &Key { frame: 44.0, value: 50.0, ..Key::default() });
        let (mut xs, mut ys) = (x, y);
        xs.push(Key { frame: 44.0, value: 100.0, ..Key::default() });
        ys.push(Key { frame: 44.0, value: 50.0, ..Key::default() });
        for f in [8.0, 16.0, 20.0, 24.0, 30.0, 36.0, 42.0] {
            let (px, py) = wavy_core::motion_path::position(&xs, 0.0, &ys, 50.0, f);
            assert!((px - 100.0 * ease_out_bounce(f / 44.0)).abs() < 1e-3, "x at {f}: {px}");
            assert!((py - 50.0).abs() < 1e-9, "y at {f}: {py}");
        }
    }

    #[test]
    fn a_speed_read_back_is_the_one_written() {
        let mut scene = scene_with(&[(0.0, 0.0), (10.0, 1.0)]);
        let t = targets(&scene, &[(0, slot::OPACITY, 0)].into()).remove(0);
        write_side(&mut scene, &t, true, 30.0, 60.0, 0.5);
        let side = read_side(&scene.layers[0], &t, true, 30.0);
        assert!((side.speed - 60.0).abs() < 1e-6, "{}", side.speed);
        assert!((side.influence - 0.5).abs() < 1e-6);
    }
}
