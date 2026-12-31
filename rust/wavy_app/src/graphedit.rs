//! Keys and Bezier handles worked with the pointer, in the Graph Editor and
//! on the property rows (the Qt Timeline's "keys", "handle" and "box"
//! gestures, and the graph's Alt and Ctrl presses).

use std::collections::BTreeSet;
use std::sync::Arc;

use eframe::egui::{Modifiers, PointerButton, Pos2, Rect};
use wavy_core::keyframes::Point;
use wavy_core::keys::{self, Key};
use wavy_core::orientation;
use wavy_core::project::{slot, Layer, Scene, PROPERTY_COUNT};

use crate::app::State;
use crate::graph::Mapping;
use crate::keyassist::{expand_paired, locked_axes, paired};

/// A key: layer, property, index.
pub type Pick = (usize, usize, usize);

/// How near a key or a handle is taken.
pub const REACH: f32 = 13.0;

/// What the gestures are made on.
pub struct Screen<'a> {
    pub graph: bool,
    /// The graph drawn is the speed graph (`curve`'s scale is then in speeds).
    pub speed: bool,
    /// Every key that can be picked, where it is drawn.
    pub points: Vec<(Pick, Pos2)>,
    /// The curve the Graph Editor shows: layer, property and its scale.
    pub curve: Option<(usize, usize, Mapping)>,
    pub x_of: &'a dyn Fn(f64) -> f32,
    pub frame_of: &'a dyn Fn(f32) -> f64,
    /// Where Shift catches a frame of the Main (marks, keys, the playhead).
    pub snap: &'a dyn Fn(&Scene, f64, &BTreeSet<Pick>) -> f64,
}

/// A gesture going on. `before` is the Main as the press found it (the step
/// undo goes back to), `start` as the press left it.
pub enum Gesture {
    Keys {
        before: Scene,
        start: Scene,
        /// Each picked key, its frame and value as the drag began.
        initial: Vec<(Pick, f64, f64)>,
        origin: Pos2,
        /// The curve dragged on (the graph's).
        curve: Option<(usize, usize)>,
        value_per_pixel: f64,
        axis: u8,
        /// Alt on the first or last of them: stretched about the other end.
        stretch: bool,
        pivot: f64,
        handle: f64,
        /// In the speed graph: the speed a pixel up is worth.
        speed_per_pixel: f64,
        /// In the speed graph: whether it goes along in time and up in speed,
        /// each once the pointer has gone far enough that way.
        along_up: [bool; 2],
        /// The speeds the graph's height held when it was taken, kept until it
        /// is let go; the value graph follows its keys.
        range: Option<(f64, f64)>,
    },
    Handle {
        before: Scene,
        start: Scene,
        li: usize,
        p: usize,
        /// The key its segment starts at, and which end (0 out, 1 in).
        k: usize,
        h: u8,
        /// How long the opposite handle was drawn.
        radius: f32,
        axis: u8,
        /// The values the graph's height held when it was taken, kept until it
        /// is let go (Timeline::bounds does not move under a handle).
        range: (f64, f64),
    },
    /// A handle of the speed graph: the side of key `k` (`out`: the one leaving
    /// it) with the speed and influence it had, and where it was taken.
    Speed {
        before: Scene,
        start: Scene,
        li: usize,
        p: usize,
        k: usize,
        out: bool,
        origin: Pos2,
        speed: f64,
        influence: f64,
        /// The influence of the key's other side, where it has a handle to move.
        other: Option<f64>,
        continuous: bool,
        unit: &'static str,
        /// The speeds the graph's height held when it was taken: kept until it
        /// is let go, or the graph would follow the handle and run away from
        /// the pointer.
        range: (f64, f64),
        axis: u8,
    },
    /// `kept`: the keys picked as it began (Ctrl on the rows keeps them).
    Box { origin: Pos2, to: Pos2, kept: BTreeSet<Pick> },
}

/// What a press came to.
pub enum Pressed {
    /// Neither a key nor the graph's: the Timeline goes on.
    Nothing,
    /// Done at once (a key levelled, made or removed).
    Done,
    /// The playhead's line taken.
    Playhead,
    Pan,
    Drag(Gesture),
}

fn curve_keys(scene: &Scene, li: usize, p: usize) -> &[Key] {
    scene.layers.get(li).and_then(|l| l.at(p)).map_or(&[], |c| c.keys.keys())
}

fn percent(l: &Layer, p: usize) -> bool {
    crate::timelinerows::percent(l, p)
}

/// A curve's keys written, their order kept.
fn edit_curve(scene: &mut Scene, li: usize, p: usize, f: impl FnOnce(&mut keys::List)) {
    let Some(l) = scene.layers.get_mut(li) else { return };
    let Some(curve) = Arc::make_mut(l).at_mut(p) else { return };
    curve.keys.edit(f);
}

fn write_keys(scene: &mut Scene, li: usize, p: usize, made: &[Key]) {
    edit_curve(scene, li, p, |list| {
        if list.len() == made.len() {
            list.keys_mut().copy_from_slice(made);
        } else {
            list.clear();
            for k in made {
                list.push(*k);
            }
        }
    });
}

/// Whether any curve's keys differ (all these gestures change).
fn changed(a: &Scene, b: &Scene) -> bool {
    a.layers.len() != b.layers.len()
        || a.layers.iter().zip(&b.layers).any(|(a, b)| {
            !Arc::ptr_eq(a, b) && (0..PROPERTY_COUNT + a.extra_curve_ids.len().max(b.extra_curve_ids.len())).any(|p| a.at(p).map(|c| c.keys.keys()) != b.at(p).map(|c| c.keys.keys()))
        })
}

/// The point at `t` of a segment's curve.
fn bezier(c: &[Point; 4], t: f64) -> Point {
    let u = 1.0 - t;
    let w = [u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t];
    Point { x: c.iter().zip(w).map(|(p, w)| p.x * w).sum(), y: c.iter().zip(w).map(|(p, w)| p.y * w).sum() }
}

/// The step taken, when the Main changed.
fn finished(s: &mut State, before: &Scene) {
    if changed(before, &s.scene) {
        s.history.checkpoint(before);
        s.mark();
    }
}

/// lockedScaleRatio: how many times `dst` is `src` while their scale is locked.
fn locked_ratio(l: &Layer, src: usize, dst: usize) -> f64 {
    wavy_core::edit::locked_scale_ratio(l, src, dst)
}

/// syncLockedScaleFrom: the locked axes keyed as `src` is, each in its
/// proportion.
fn sync_locked(scene: &mut Scene, li: usize, src: usize, create: bool) {
    let Some(l) = scene.layers.get(li) else { return };
    let axes = locked_axes(l, src);
    let from: Vec<Key> = curve_keys(scene, li, src).to_vec();
    if axes.len() <= 1 || from.is_empty() {
        return;
    }
    for dst in axes.into_iter().filter(|&d| d != src) {
        let l = &scene.layers[li];
        if l.at(dst).is_none() || (curve_keys(scene, li, dst).is_empty() && !create) {
            continue;
        }
        let ratio = locked_ratio(l, src, dst);
        let made: Vec<Key> = from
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
        write_keys(scene, li, dst, &made);
    }
}

fn clamp3(v: f64) -> f64 {
    v.clamp(-3.0, 3.0)
}

/// syncPairedCurveFrom: the axes keyed with `src` given its keys' frames and
/// its moves' shape; made for those without keys where `create`.
pub fn sync_paired(scene: &mut Scene, li: usize, src: usize, create: bool) {
    let Some(l) = scene.layers.get(li) else { return };
    if locked_axes(l, src).len() > 1 {
        sync_locked(scene, li, src, create);
        return;
    }
    let axes = paired(l, src);
    let mut from: Vec<Key> = curve_keys(scene, li, src).to_vec();
    if axes.len() <= 1 || from.is_empty() {
        return;
    }
    let min_src = if percent(l, src) { 1e-3 } else { 1.0 };
    let mut from_changed = false;
    for dst in axes.into_iter().filter(|&d| d != src) {
        let Some(curve) = scene.layers[li].at(dst) else { continue };
        if curve.keys.keys().is_empty() && !create {
            continue;
        }
        let base = curve.base;
        let min_dst = if percent(&scene.layers[li], dst) { 1e-3 } else { 1.0 };
        // Keys at the source's frames first, with what shows there.
        for sk in &from {
            if !curve_keys(scene, li, dst).iter().any(|k| (k.frame - sk.frame).abs() < 1e-6) {
                let value = keys::value(curve_keys(scene, li, dst), base, sk.frame);
                edit_curve(scene, li, dst, |list| keys::set(list, sk.frame, value));
            }
        }
        let mut to: Vec<Key> = curve_keys(scene, li, dst).to_vec();
        for i in 0..from.len() {
            let Some(j) = to.iter().position(|k| (k.frame - from[i].frame).abs() < 1e-6) else { continue };
            let next_src = from.get(i + 1).map(|k| k.value);
            let next_dst = to.get(j + 1).map(|k| k.value);
            let sk = &mut from[i];
            let dk = &mut to[j];
            dk.ease = sk.ease;
            dk.custom = sk.custom;
            dk.absolute = sk.absolute;
            dk.continuous = sk.continuous;
            dk.curve[0] = sk.curve[0];
            dk.curve[2] = sk.curve[2];
            match (sk.custom && sk.absolute, next_src, next_dst) {
                (true, Some(ns), Some(nd)) => {
                    let dv_src = ns - sk.value;
                    let dv_dst = nd - dk.value;
                    let drawn = sk.curve[1].abs() > 1e-6 || sk.curve[3].abs() > 1e-6;
                    let norm = if dv_src.abs() > min_src {
                        Some([clamp3(sk.curve[1] / dv_src), clamp3(sk.curve[3] / dv_src)])
                    } else if sk.has_norm_curve {
                        Some([clamp3(sk.norm_curve[0]), clamp3(sk.norm_curve[1])])
                    } else if dv_dst.abs() > min_dst && drawn {
                        Some([clamp3(sk.curve[1] / dv_dst.abs()), clamp3(sk.curve[3] / dv_dst.abs())])
                    } else if dv_src.abs() > 1e-6 && drawn {
                        Some([clamp3(sk.curve[1] / dv_src), clamp3(sk.curve[3] / dv_src)])
                    } else {
                        None
                    };
                    if let Some(norm) = norm {
                        sk.norm_curve = norm;
                        sk.has_norm_curve = true;
                        from_changed = true;
                        dk.norm_curve = norm;
                        dk.has_norm_curve = true;
                        dk.curve[1] = norm[0] * dv_dst;
                        dk.curve[3] = norm[1] * dv_dst;
                    } else {
                        dk.has_norm_curve = false;
                        dk.norm_curve = [0.0, 0.0];
                        dk.curve[1] = 0.0;
                        dk.curve[3] = 0.0;
                    }
                }
                _ => {
                    dk.curve[1] = sk.curve[1];
                    dk.curve[3] = sk.curve[3];
                    dk.has_norm_curve = sk.has_norm_curve;
                    dk.norm_curve = [clamp3(sk.norm_curve[0]), clamp3(sk.norm_curve[1])];
                }
            }
            dk.has_spatial = sk.has_spatial;
            dk.spatial_out = sk.spatial_out;
            dk.spatial_in = sk.spatial_in;
        }
        write_keys(scene, li, dst, &to);
    }
    if from_changed {
        write_keys(scene, li, src, &from);
    }
}

/// The picks' keys by frame, to find them again after keys move about.
fn by_frame(scene: &Scene, picks: &BTreeSet<Pick>) -> Vec<(usize, usize, f64)> {
    picks.iter().filter_map(|&(li, p, k)| curve_keys(scene, li, p).get(k).map(|key| (li, p, key.frame))).collect()
}

fn at_frames(scene: &Scene, at: &[(usize, usize, f64)]) -> BTreeSet<Pick> {
    at.iter().filter_map(|&(li, p, f)| curve_keys(scene, li, p).iter().position(|k| (k.frame - f).abs() < 1e-9).map(|k| (li, p, k))).collect()
}

/// The handles of a curve's moves: the segment's key, the end, where drawn.
fn handles(keys: &[Key]) -> impl Iterator<Item = (usize, u8, Point)> + '_ {
    (0..keys.len().saturating_sub(1)).filter(|&i| keys[i].ease.kind != keys::KIND_HOLD).flat_map(|i| {
        let c = keys::segment_points(&keys[i], &keys[i + 1]);
        [(i, 0, c[1]), (i, 1, c[2])]
    })
}

/// A press at `at` below the ruler, on the bars' side.
pub fn press(s: &mut State, sc: &Screen, at: Pos2, m: Modifiers, button: PointerButton) -> Pressed {
    let primary = button == PointerButton::Primary;
    let near = |q: Pos2| q.distance(at) < REACH;
    let mut over_key = sc.points.iter().map(|(p, q)| (*p, q.distance(at))).filter(|(_, d)| *d < REACH).min_by(|a, b| a.1.total_cmp(&b.1));
    if sc.speed {
        return press_speed(s, sc, at, m, button, over_key);
    }
    let mut over_handle = None;
    if let Some((li, p, map)) = sc.curve {
        let start = s.scene.layers[li].start;
        let screen = |f: f64, v: f64| Pos2::new((sc.x_of)(start + f), map.y_of(v));
        // A short handle ends beside its key: the nearer of the two is taken.
        let handle = handles(curve_keys(&s.scene, li, p)).map(|(k, h, pt)| (k, h, screen(pt.x, pt.y).distance(at))).filter(|h| h.2 < REACH).min_by(|a, b| a.2.total_cmp(&b.2));
        over_handle = handle.filter(|h| over_key.is_none_or(|(_, d)| h.2 < d)).map(|(k, h, _)| (k, h));
        if over_handle.is_some() {
            over_key = None;
        }
        // Alt on a key: its handles levelled.
        if primary && m.alt && over_handle.is_none() {
            if let Some(k) = curve_keys(&s.scene, li, p).iter().position(|key| near(screen(key.frame, key.value))) {
                level(s, li, p, k);
                return Pressed::Done;
            }
        }
    }
    if sc.graph && (button == PointerButton::Middle || (m.alt && primary && over_key.is_none() && over_handle.is_none())) {
        return Pressed::Pan;
    }
    if !primary {
        return Pressed::Nothing;
    }
    // Ctrl: a key taken out, or one put on the curve.
    if let Some((li, p, map)) = sc.curve.filter(|_| over_handle.is_none() && m.command && !m.alt) {
        let start = s.scene.layers[li].start;
        let screen = |f: f64, v: f64| Pos2::new((sc.x_of)(start + f), map.y_of(v));
        let list = curve_keys(&s.scene, li, p);
        if let Some(k) = list.iter().position(|key| near(screen(key.frame, key.value))) {
            remove(s, li, p, k);
            return Pressed::Done;
        }
        let mut nearest = (15.0f32, None);
        for i in 0..list.len().saturating_sub(1) {
            let c = keys::segment_points(&list[i], &list[i + 1]);
            for n in 1..200 {
                let q = bezier(&c, f64::from(n) / 200.0);
                let d = screen(q.x, q.y).distance(at);
                if d < nearest.0 {
                    nearest = (d, Some((i, q.x)));
                }
            }
        }
        if let (_, Some((k, frame))) = nearest {
            insert(s, li, p, k, frame);
            return Pressed::Done;
        }
    }
    if over_key.is_none() && over_handle.is_none() && (at.x - (sc.x_of)(s.scene.frame)).abs() < 5.0 {
        return Pressed::Playhead;
    }
    if let Some((pick, _)) = over_key {
        return Pressed::Drag(take_keys(s, sc, at, pick, m));
    }
    if let (Some((li, p, map)), Some((k, h))) = (sc.curve, over_handle) {
        return Pressed::Drag(take_handle(s, sc, li, p, map, k, h));
    }
    if sc.graph {
        if !m.command {
            s.keys.clear();
        }
        return Pressed::Drag(Gesture::Box { origin: at, to: at, kept: s.keys.clone() });
    }
    Pressed::Nothing
}

/// The speed graph's handle under `at`: its key, side and where it is drawn.
fn speed_handle_at(s: &State, sc: &Screen, at: Pos2) -> Option<(usize, bool, Pos2)> {
    let (li, p, map) = sc.curve?;
    let start = s.scene.layers.get(li)?.start;
    let model = crate::speedgraph::Model::new(&s.scene, li, p);
    model
        .handles(curve_keys(&s.scene, li, p))
        .into_iter()
        .map(|h| (h.key, h.out, Pos2::new((sc.x_of)(start + h.frame), map.y_of(h.speed))))
        .filter(|(_, _, q)| q.distance(at) < REACH)
        .min_by(|a, b| a.2.distance(at).total_cmp(&b.2.distance(at)))
}

/// A press in the speed graph: a key for its time and speed, a handle for its
/// speed and influence; the nearer of the two, as a short handle ends beside
/// its key. `over_key` is the nearest key and how far it is.
fn press_speed(s: &mut State, sc: &Screen, at: Pos2, m: Modifiers, button: PointerButton, over_key: Option<(Pick, f32)>) -> Pressed {
    let primary = button == PointerButton::Primary;
    let over_handle = speed_handle_at(s, sc, at).filter(|(_, _, q)| over_key.is_none_or(|(_, d)| q.distance(at) < d));
    let over_key = over_key.filter(|_| over_handle.is_none()).map(|(pick, _)| pick);
    if button == PointerButton::Middle || (m.alt && primary && over_key.is_none() && over_handle.is_none()) {
        return Pressed::Pan;
    }
    if !primary {
        return Pressed::Nothing;
    }
    if m.command && !m.alt && over_handle.is_none() {
        if let Some((li, p, k)) = over_key {
            remove(s, li, p, k);
            return Pressed::Done;
        }
    }
    if over_key.is_none() && over_handle.is_none() && (at.x - (sc.x_of)(s.scene.frame)).abs() < 5.0 {
        return Pressed::Playhead;
    }
    if let Some(pick) = over_key {
        return Pressed::Drag(take_keys(s, sc, at, pick, m));
    }
    if let (Some((li, p, map)), Some((k, out, q))) = (sc.curve, over_handle) {
        return Pressed::Drag(take_speed(s, li, p, map, k, out, q));
    }
    if !m.command {
        s.keys.clear();
    }
    Pressed::Drag(Gesture::Box { origin: at, to: at, kept: s.keys.clone() })
}

/// A speed handle pressed: what it is now, and the key's other side.
fn take_speed(s: &mut State, li: usize, p: usize, map: Mapping, k: usize, out: bool, origin: Pos2) -> Gesture {
    let model = crate::speedgraph::Model::new(&s.scene, li, p);
    let key = &model.keys[k];
    let (side, other) = if out { (key.out, key.inn) } else { (key.inn, key.out) };
    let continuous = curve_keys(&s.scene, li, p).get(k).is_some_and(|key| key.continuous);
    s.chosen = Some(li);
    s.timeline.graph_prop = Some((li, p));
    Gesture::Speed {
        before: s.scene.clone(),
        start: s.scene.clone(),
        li,
        p,
        k,
        out,
        origin,
        speed: side.speed,
        influence: side.influence,
        other: (other.there && other.drawn).then_some(other.influence),
        continuous,
        unit: model.unit,
        range: (map.low, map.high),
        axis: 0,
    }
}

/// A key pressed: picked (Shift in the graph, Ctrl on the rows, adds or
/// takes away), and the picked dragged together from here.
fn take_keys(s: &mut State, sc: &Screen, at: Pos2, pick: Pick, m: Modifiers) -> Gesture {
    let before = s.scene.clone();
    let (li, p, k) = pick;
    let toggle = if sc.graph { m.shift } else { m.command };
    if toggle {
        if s.keys.contains(&pick) {
            if let Some(frame) = curve_keys(&s.scene, li, p).get(k).map(|key| key.frame) {
                for axis in paired(&s.scene.layers[li], p) {
                    if let Some(j) = curve_keys(&s.scene, li, axis).iter().position(|key| (key.frame - frame).abs() < 1e-6) {
                        s.keys.remove(&(li, axis, j));
                    }
                }
            }
            s.keys.remove(&pick);
        } else {
            s.keys.insert(pick);
        }
    } else if !s.keys.contains(&pick) {
        s.keys = [pick].into_iter().collect();
    }
    // On the rows, the axes drawn as one diamond go with it.
    if !sc.graph && s.keys.contains(&pick) {
        if let Some(here) = sc.points.iter().find(|(q, _)| *q == pick).map(|(_, q)| *q) {
            s.keys.extend(sc.points.iter().filter(|(q, at)| q.0 == li && at.distance(here) < 1.0).map(|(q, _)| *q));
        }
    }
    s.chosen = Some(li);
    s.timeline.graph_prop = Some((li, p));
    if sc.graph && paired(&s.scene.layers[li], p).len() > 1 {
        let kept = by_frame(&s.scene, &s.keys);
        sync_paired(&mut s.scene, li, p, true);
        s.keys = at_frames(&s.scene, &kept);
        s.changes += 1;
    }
    if s.keys.iter().any(|&(a, b, c)| (a, b) == (li, p) && curve_keys(&s.scene, a, b).get(c).is_some()) {
        s.keys = expand_paired(&s.scene, &s.keys);
    }
    let initial: Vec<(Pick, f64, f64)> = s.keys.iter().filter_map(|&q| curve_keys(&s.scene, q.0, q.1).get(q.2).map(|k| (q, k.frame, k.value))).collect();
    let (mut stretch, mut pivot, mut handle) = (false, 0.0, 0.0);
    if s.keys.len() >= 2 {
        let frames: Vec<f64> = initial.iter().map(|&((a, _, _), f, _)| f + s.scene.layers[a].start).collect();
        let (first, last) = frames.iter().fold((f64::MAX, f64::MIN), |(a, b), &f| (a.min(f), b.max(f)));
        if last > first {
            if let Some(clicked) = curve_keys(&s.scene, li, p).iter().find(|_| true).and_then(|_| curve_keys(&s.scene, li, p).get(k)).map(|key| key.frame + s.scene.layers[li].start) {
                if (clicked - first).abs() < 0.5 {
                    (handle, pivot, stretch) = (first, last, m.alt);
                } else if (clicked - last).abs() < 0.5 {
                    (handle, pivot, stretch) = (last, first, m.alt);
                }
            }
        }
    }
    // Up is a value in the value graph, a speed in the speed graph.
    let per_pixel = sc.curve.map_or(0.0, |(_, _, map)| map.per_pixel());
    let (value_per_pixel, speed_per_pixel) = if sc.speed { (0.0, per_pixel) } else { (per_pixel, 0.0) };
    let range = sc.curve.filter(|_| sc.speed).map(|(_, _, map)| (map.low, map.high));
    let curve = sc.curve.map(|(a, b, _)| (a, b));
    Gesture::Keys { before, start: s.scene.clone(), initial, origin: at, curve, value_per_pixel, axis: 0, stretch, pivot, handle, speed_per_pixel, along_up: [false; 2], range }
}

/// A handle pressed: its move made a drawn one, its partner remembered.
#[allow(clippy::too_many_arguments)]
fn take_handle(s: &mut State, sc: &Screen, li: usize, p: usize, map: Mapping, k: usize, h: u8) -> Gesture {
    let before = s.scene.clone();
    let list = curve_keys(&s.scene, li, p);
    let c = keys::segment_points(&list[k], &list[k + 1]);
    let (b_frame, b_value) = (list[k + 1].frame, list[k + 1].value);
    edit_curve(&mut s.scene, li, p, |l| keys::set_segment(&mut l.keys_mut()[k], b_frame, b_value, c[1], c[2]));
    sync_paired(&mut s.scene, li, p, true);
    s.changes += 1;
    let list = curve_keys(&s.scene, li, p);
    let node = if h == 0 { k } else { k + 1 };
    let mut radius = 0.0;
    if node > 0 && node + 1 < list.len() {
        let other = if h == 0 { k - 1 } else { k + 1 };
        let opposite = keys::segment_points(&list[other], &list[other + 1]);
        let point = opposite[if h == 0 { 2 } else { 1 }];
        let start = s.scene.layers[li].start;
        let screen = |f: f64, v: f64| Pos2::new((sc.x_of)(start + f), map.y_of(v));
        radius = screen(list[node].frame, list[node].value).distance(screen(point.x, point.y));
    }
    Gesture::Handle { before, start: s.scene.clone(), li, p, k, h, radius, axis: 0, range: (map.low, map.high) }
}

/// The gesture as the pointer goes.
pub fn moved(s: &mut State, sc: &Screen, g: &mut Gesture, at: Pos2, m: Modifiers) {
    match g {
        Gesture::Box { origin, to, kept } => {
            *to = at;
            // The keys inside picked as it is drawn: in the graph alone (as
            // the C++ does), on the rows with those picked before (Ctrl), as
            // After Effects shows them -- not only once it is let go.
            let area = Rect::from_two_pos(*origin, at);
            let inside = sc.points.iter().filter(|(_, q)| area.contains(*q)).map(|(p, _)| *p);
            s.keys = if sc.graph { inside.collect() } else { kept.iter().copied().chain(inside).collect() };
            s.keys = expand_paired(&s.scene, &s.keys);
        }
        Gesture::Keys { start, initial, origin, curve, value_per_pixel, axis, stretch, pivot, handle, speed_per_pixel, along_up, .. } => {
            if initial.is_empty() {
                return;
            }
            let along = (sc.frame_of)(at.x) - (sc.frame_of)(origin.x);
            if (*stretch || m.alt) && *pivot != *handle {
                if let Some(scene) = stretched(start, initial, *pivot, *handle, along, m.shift && !sc.graph, sc) {
                    s.live(scene);
                }
                return;
            }
            let mut dt = along.round();
            if m.shift && !sc.graph {
                let ((li, _, _), f, _) = initial[0];
                let f = f + start.layers[li].start;
                dt = ((sc.snap)(start, f + dt, &s.keys) - f).round();
            }
            let mut dv = if sc.graph { f64::from(origin.y - at.y) * *value_per_pixel } else { 0.0 };
            let mut faster = f64::from(origin.y - at.y) * *speed_per_pixel;
            if sc.graph && m.shift {
                let d = at - *origin;
                if *axis == 0 && d.x.abs().max(d.y.abs()) >= 3.0 {
                    *axis = if d.x.abs() >= d.y.abs() { 1 } else { 2 };
                }
                match *axis {
                    1 => (dv, faster) = (0.0, 0.0),
                    2 => dt = 0.0,
                    _ => (dt, dv, faster) = (0.0, 0.0, 0.0),
                }
            } else {
                *axis = 0;
                if sc.speed {
                    // Slid along, a key keeps its speed, and pulled up its
                    // time, until the pointer clearly goes both ways. (The way
                    // it went further is asked first: a quick pull comes far
                    // in both at once.)
                    let far = [(at.x - origin.x).abs(), (at.y - origin.y).abs()];
                    let main = usize::from(far[1] > far[0]);
                    for i in [main, 1 - main] {
                        along_up[i] |= far[i] >= if along_up[1 - i] { 12.0 } else { 4.0 };
                    }
                    if !along_up[0] {
                        dt = 0.0;
                    }
                    if !along_up[1] {
                        faster = 0.0;
                    }
                }
            }
            // Never onto a key that stays.
            let picked: BTreeSet<Pick> = initial.iter().map(|e| e.0).collect();
            for &((li, p, _), f, _) in initial.iter() {
                if curve_keys(start, li, p).iter().enumerate().any(|(j, k)| !picked.contains(&(li, p, j)) && k.frame == f + dt) {
                    return;
                }
            }
            let mut scene = start.clone();
            for &((li, p, k), f, v) in initial.iter() {
                let l = &start.layers[li];
                let mut prop_dv = dv;
                if let Some((_, prop)) = curve.filter(|&(_, prop)| sc.graph && p != prop) {
                    if locked_axes(l, prop).contains(&p) {
                        prop_dv = dv * locked_ratio(l, prop, p);
                    } else {
                        prop_dv = 0.0;
                        let (src, dst) = (curve_keys(start, li, prop), curve_keys(start, li, p));
                        if paired(l, prop).contains(&p) && k > 0 && k + 1 < dst.len() && src.len() >= 2 {
                            let src_span = src[src.len() - 1].value - src[0].value;
                            let dst_span = dst[dst.len() - 1].value - dst[0].value;
                            if src_span.abs() > if percent(l, prop) { 1e-3 } else { 1.0 } {
                                prop_dv = dv * (dst_span / src_span);
                            }
                        }
                    }
                }
                let mut value = v + prop_dv;
                if p == slot::OPACITY {
                    value = value.clamp(0.0, 1.0);
                }
                let timing = sc.graph && dv.abs() > 1e-9 && (p == slot::POSITION_X || p == slot::POSITION_Y) && !l.separate_position && k > 0 && k + 1 < curve_keys(start, li, p).len();
                edit_curve(&mut scene, li, p, |list| {
                    if let Some(key) = list.keys_mut().get_mut(k) {
                        key.frame = f + dt;
                        key.value = value;
                        // Dragged past the path's ends: the move timed along it.
                        if timing && !key.has_spatial {
                            key.timing = true;
                        }
                    }
                });
            }
            if let Some((li, prop)) = curve.filter(|_| sc.graph && dv.abs() > 1e-9) {
                let l = &scene.layers[li];
                let is_paired = paired(l, prop).len() > 1 && locked_axes(l, prop).len() <= 1;
                let least = if percent(l, prop) { 1e-3 } else { 1.0 };
                if is_paired {
                    let mut list = curve_keys(&scene, li, prop).to_vec();
                    for i in 0..list.len().saturating_sub(1) {
                        if list[i].custom && list[i].absolute {
                            let dv = list[i + 1].value - list[i].value;
                            let k = &mut list[i];
                            if dv.abs() > least {
                                k.norm_curve = [clamp3(k.curve[1] / dv), clamp3(k.curve[3] / dv)];
                                k.has_norm_curve = true;
                            } else if k.has_norm_curve {
                                k.norm_curve = [clamp3(k.norm_curve[0]), clamp3(k.norm_curve[1])];
                            }
                        }
                    }
                    write_keys(&mut scene, li, prop, &list);
                }
                if paired(&scene.layers[li], prop).len() > 1 {
                    sync_paired(&mut scene, li, prop, false);
                }
            }
            // In the speed graph, up: both sides of each key that much faster.
            if let Some((li, prop)) = curve.filter(|_| faster != 0.0) {
                let model = crate::speedgraph::Model::new(&scene, li, prop);
                for &(_, _, k) in picked.iter().filter(|q| (q.0, q.1) == (li, prop)) {
                    let Some(key) = model.keys.get(k) else { continue };
                    for (out, side) in [(false, key.inn), (true, key.out)] {
                        if side.there {
                            crate::speedgraph::write_side(&mut scene, li, prop, k, out, side.speed + faster, side.influence);
                        }
                    }
                    s.status = format!("Speed {}{}", crate::params::written(model.marker(k) + faster, 1), model.unit);
                }
            }
            s.live(scene);
        }
        Gesture::Speed { start, li, p, k, out, origin, speed, influence, other, continuous, unit, axis, .. } => {
            let Some((_, _, map)) = sc.curve else { return };
            let (li, p, k, out) = (*li, *p, *k, *out);
            let list = curve_keys(start, li, p);
            let (from, to) = if out { (k, k + 1) } else { (k.wrapping_sub(1), k) };
            let (Some(a), Some(b)) = (list.get(from), list.get(to)) else { return };
            let dt = b.frame - a.frame;
            if !(dt > 0.0) {
                return;
            }
            // How far into the move the pointer is from the key, and how high.
            let frame = (sc.frame_of)(at.x) - start.layers[li].start;
            let along = if out { frame - list[k].frame } else { list[k].frame - frame };
            let (mut reach, mut rate) = (along / dt, map.value_at(at.y));
            if m.shift {
                if *axis == 0 {
                    let d = at - *origin;
                    if d.x.abs().max(d.y.abs()) >= 3.0 {
                        *axis = if d.x.abs() >= d.y.abs() { 1 } else { 2 };
                    }
                }
                match *axis {
                    1 => rate = *speed,
                    2 => reach = *influence,
                    _ => (rate, reach) = (*speed, *influence),
                }
            } else {
                *axis = 0;
            }
            let reach = reach.clamp(0.001, 1.0);
            let mut scene = start.clone();
            crate::speedgraph::write_side(&mut scene, li, p, k, out, rate, reach);
            if m.alt {
                // Alt: the key's two sides break apart.
                crate::speedgraph::set_continuous(&mut scene, li, p, k, false);
            } else if let Some(other) = other.filter(|_| *continuous) {
                // A continuous key leaves at the speed it arrives at.
                crate::speedgraph::write_side(&mut scene, li, p, k, !out, rate, other);
            }
            s.status = crate::speedgraph::say(rate, unit, reach);
            s.live(scene);
        }
        Gesture::Handle { start, li, p, k, h, radius, axis, .. } => {
            let Some((_, _, map)) = sc.curve else { return };
            let (li, p, k, h) = (*li, *p, *k, *h);
            let mut scene = start.clone();
            let layer_start = start.layers[li].start;
            let mut list = curve_keys(start, li, p).to_vec();
            if k + 1 >= list.len() {
                return;
            }
            let (a, b) = (list[k], list[k + 1]);
            let mut points = keys::segment_points(&a, &b);
            let index = usize::from(h) + 1;
            let mut target = Point { x: ((sc.frame_of)(at.x) - layer_start).clamp(a.frame, b.frame.max(a.frame)), y: map.value_at(at.y) };
            let key_index = if h == 0 { k } else { k + 1 };
            let anchor = if h == 0 { points[0] } else { points[3] };
            let screen = |f: f64, v: f64| Pos2::new((sc.x_of)(layer_start + f), map.y_of(v));
            if m.shift {
                if *axis == 0 {
                    let q = screen(anchor.x, anchor.y);
                    *axis = if (at.x - q.x).abs() >= (at.y - q.y).abs() { 1 } else { 2 };
                }
                if *axis == 1 {
                    target.y = anchor.y;
                } else {
                    target.x = anchor.x;
                }
            } else {
                *axis = 0;
            }
            points[index] = target;
            keys::set_segment(&mut list[k], b.frame, b.value, points[1], points[2]);
            let n = list.len();
            let segment = |list: &[Key], i: usize| keys::segment_points(&list[i], &list[i + 1]);
            if m.command && m.alt {
                // Mirrored: the other side of the key, round the ends of a loop.
                let mut other = if h == 0 { k.checked_sub(1) } else { Some(k + 1) };
                let mut oh = if h == 0 { 2 } else { 1 };
                if key_index == 0 {
                    other = n.checked_sub(2);
                    oh = 2;
                } else if key_index == n - 1 {
                    other = Some(0);
                    oh = 1;
                }
                if let Some(other) = other.filter(|&o| o + 1 < n) {
                    let mut opposite = segment(&list, other);
                    let from = if oh == 1 { opposite[0] } else { opposite[3] };
                    opposite[oh] = Point { x: from.x - (target.x - anchor.x), y: from.y - (target.y - anchor.y) };
                    let (bf, bv) = (list[other + 1].frame, list[other + 1].value);
                    keys::set_segment(&mut list[other], bf, bv, opposite[1], opposite[2]);
                }
            } else if m.alt {
                list[key_index].continuous = false;
            } else if list[key_index].continuous && key_index > 0 && key_index + 1 < n {
                let other = if h == 0 { k - 1 } else { k + 1 };
                let mut opposite = segment(&list, other);
                let oh = if h == 0 { 2 } else { 1 };
                let centre = screen(anchor.x, anchor.y);
                let vector = screen(target.x, target.y) - centre;
                let mut length = vector.length();
                if length > 1e-6 {
                    let direction = vector / length;
                    let boundary = (sc.x_of)(layer_start + if h == 0 { list[key_index - 1].frame } else { list[key_index + 1].frame });
                    let room = (boundary - centre.x).abs();
                    // The other turns with it, shortened rather than tilted
                    // where it would pass the next key.
                    let mut opposite_length = *radius;
                    if direction.x.abs() > 1e-6 {
                        opposite_length = opposite_length.min(room / direction.x.abs());
                    }
                    let active = (sc.x_of)(layer_start + if h == 0 { list[key_index + 1].frame } else { list[key_index - 1].frame });
                    if direction.x.abs() > 1e-6 {
                        length = length.min((active - centre.x).abs() / direction.x.abs());
                    }
                    let here = centre + direction * length;
                    let there = centre - direction * opposite_length;
                    points[index] = Point { x: (sc.frame_of)(here.x) - layer_start, y: map.value_at(here.y) };
                    opposite[oh] = Point { x: (sc.frame_of)(there.x) - layer_start, y: map.value_at(there.y) };
                    keys::set_segment(&mut list[k], b.frame, b.value, points[1], points[2]);
                }
                let (bf, bv) = (list[other + 1].frame, list[other + 1].value);
                keys::set_segment(&mut list[other], bf, bv, opposite[1], opposite[2]);
            }
            write_keys(&mut scene, li, p, &list);
            sync_paired(&mut scene, li, p, true);
            s.live(scene);
        }
    }
}

/// The picked stretched about `pivot` so that the key taken from `handle`
/// goes `along`; none where two would meet.
fn stretched(start: &Scene, initial: &[(Pick, f64, f64)], pivot: f64, handle: f64, along: f64, snapping: bool, sc: &Screen) -> Option<Scene> {
    let picks: BTreeSet<Pick> = initial.iter().map(|e| e.0).collect();
    let mut target = handle + along;
    if snapping {
        target = (sc.snap)(start, target, &picks);
    }
    let original = handle - pivot;
    let mut span = target.round() - pivot;
    let mut curves: std::collections::BTreeMap<(usize, usize), Vec<(usize, f64)>> = Default::default();
    for &((li, p, k), f, _) in initial {
        curves.entry((li, p)).or_default().push((k, f));
    }
    let least = curves.values().map(Vec::len).max().unwrap_or(1).saturating_sub(1).max(1) as f64;
    if original > 0.0 && span < least {
        span = least;
    } else if original < 0.0 && span > -least {
        span = -least;
    }
    let scale = span / original;
    for (&(li, p), entries) in &curves {
        let begin = start.layers[li].start;
        for &(_, f) in entries {
            let to = (pivot + (f + begin - pivot) * scale).round() - begin;
            if curve_keys(start, li, p).iter().enumerate().any(|(j, k)| !picks.contains(&(li, p, j)) && k.frame == to) {
                return None;
            }
        }
    }
    let mut scene = start.clone();
    for (&(li, p), entries) in &mut curves {
        let begin = start.layers[li].start;
        entries.sort_by(|a, b| a.1.total_cmp(&b.1));
        let mut targets: Vec<f64> = entries.iter().map(|&(_, f)| (pivot + (f + begin - pivot) * scale).round()).collect();
        if scale >= 0.0 {
            for i in 1..targets.len() {
                if targets[i] <= targets[i - 1] {
                    targets[i] = targets[i - 1] + 1.0;
                }
            }
        }
        for (&(k, _), to) in entries.iter().zip(targets) {
            edit_curve(&mut scene, li, p, |list| {
                if let Some(key) = list.keys_mut().get_mut(k) {
                    key.frame = to - begin;
                }
            });
        }
    }
    Some(scene)
}

/// The button up.
pub fn released(s: &mut State, sc: &Screen, g: Gesture) {
    match g {
        Gesture::Box { origin, to, .. } => {
            let area = Rect::from_two_pos(origin, to);
            s.keys.extend(sc.points.iter().filter(|(_, q)| area.contains(*q)).map(|(p, _)| *p));
            s.keys = expand_paired(&s.scene, &s.keys);
        }
        Gesture::Keys { before, curve, .. } => {
            // In time order again, the picked found where they went.
            let kept = by_frame(&s.scene, &s.keys);
            let curves: BTreeSet<(usize, usize)> = kept.iter().map(|&(li, p, _)| (li, p)).collect();
            for (li, p) in curves {
                if curve_keys(&s.scene, li, p).windows(2).any(|w| w[1].frame < w[0].frame) {
                    edit_curve(&mut s.scene, li, p, |list| keys::msvc_sort(list.keys_mut(), &|a: &Key, b: &Key| a.frame < b.frame));
                }
            }
            s.keys = at_frames(&s.scene, &kept);
            if let Some((li, p)) = curve.filter(|&(li, p)| sc.graph && s.scene.layers.get(li).is_some_and(|l| paired(l, p).len() > 1)) {
                if changed(&before, &s.scene) {
                    sync_paired(&mut s.scene, li, p, true);
                }
            }
            s.keys = expand_paired(&s.scene, &s.keys);
            finished(s, &before);
        }
        Gesture::Handle { before, .. } | Gesture::Speed { before, .. } => finished(s, &before),
    }
}

/// Alt on a key of the graph: its handles levelled and kept in line.
fn level(s: &mut State, li: usize, p: usize, k: usize) {
    let before = s.scene.clone();
    let mut list = curve_keys(&s.scene, li, p).to_vec();
    if k >= list.len() {
        return;
    }
    let value = list[k].value;
    if k > 0 {
        let mut c = keys::segment_points(&list[k - 1], &list[k]);
        c[2].y = value;
        let (bf, bv) = (list[k].frame, list[k].value);
        keys::set_segment(&mut list[k - 1], bf, bv, c[1], c[2]);
    }
    if k + 1 < list.len() {
        let mut c = keys::segment_points(&list[k], &list[k + 1]);
        c[1].y = value;
        let (bf, bv) = (list[k + 1].frame, list[k + 1].value);
        keys::set_segment(&mut list[k], bf, bv, c[1], c[2]);
    }
    list[k].continuous = true;
    write_keys(&mut s.scene, li, p, &list);
    sync_paired(&mut s.scene, li, p, true);
    finished(s, &before);
}

/// Ctrl on a key inside the curve: taken out, the move across it keeping the
/// outer handles' slopes.
fn remove(s: &mut State, li: usize, p: usize, k: usize) {
    let n = curve_keys(&s.scene, li, p).len();
    if k == 0 || k + 1 >= n {
        return;
    }
    let before = s.scene.clone();
    let taken = curve_keys(&s.scene, li, p)[k].frame;
    let drop_from = |scene: &mut Scene, axis: usize, at: usize| {
        let list = curve_keys(scene, li, axis).to_vec();
        let (before_key, key, after) = (list[at - 1], list[at], list[at + 1]);
        let left = keys::segment_points(&before_key, &key);
        let right = keys::segment_points(&key, &after);
        let total = after.frame - before_key.frame;
        let grow = |from: Point, to: Point, by: f64| Point { x: from.x + (to.x - from.x) * by, y: from.y + (to.y - from.y) * by };
        let out = grow(left[0], left[1], total / (key.frame - before_key.frame));
        let inn = grow(right[3], right[2], total / (after.frame - key.frame));
        edit_curve(scene, li, axis, |l| {
            keys::set_segment(&mut l.keys_mut()[at - 1], after.frame, after.value, out, inn);
            l.erase(at, at + 1);
        });
    };
    drop_from(&mut s.scene, p, k);
    sync_locked(&mut s.scene, li, p, true);
    if locked_axes(&s.scene.layers[li], p).len() <= 1 {
        for axis in paired(&s.scene.layers[li], p).into_iter().filter(|&a| a != p) {
            let at = curve_keys(&s.scene, li, axis).iter().position(|k| (k.frame - taken).abs() < 1e-6);
            if let Some(at) = at.filter(|&at| at > 0 && at + 1 < curve_keys(&s.scene, li, axis).len()) {
                drop_from(&mut s.scene, axis, at);
            }
        }
    }
    s.keys.clear();
    finished(s, &before);
}

/// Ctrl on the curve: a key put on it, the move's shape kept.
fn insert(s: &mut State, li: usize, p: usize, segment: usize, frame: f64) {
    let before = s.scene.clone();
    let mut added = -1;
    // (An Orientation's three are one turn: where it is there is not on each of them.)
    if orientation::is_angle(&s.scene.layers[li], p) && orientation::split(Arc::make_mut(&mut s.scene.layers[li]), p, frame) {
        s.keys = expand_paired(&s.scene, &[(li, p, segment + 1)].into_iter().collect());
        finished(s, &before);
        return;
    }
    edit_curve(&mut s.scene, li, p, |list| added = keys::split_segment(list, segment as i32, frame));
    if added < 0 {
        s.scene = before;
        return;
    }
    if locked_axes(&s.scene.layers[li], p).len() > 1 {
        sync_locked(&mut s.scene, li, p, true);
    } else {
        for axis in paired(&s.scene.layers[li], p).into_iter().filter(|&a| a != p) {
            let at = curve_keys(&s.scene, li, axis).windows(2).position(|w| w[0].frame < frame && frame < w[1].frame);
            if let Some(at) = at {
                edit_curve(&mut s.scene, li, axis, |list| {
                    keys::split_segment(list, at as i32, frame);
                });
            }
        }
        sync_paired(&mut s.scene, li, p, true);
    }
    s.keys = [(li, p, added as usize)].into_iter().collect();
    s.keys = expand_paired(&s.scene, &s.keys);
    finished(s, &before);
}

#[cfg(test)]
mod tests {
    use super::*;
    use wavy_core::project::slot;

    /// Ctrl on the curve of one angle of an Orientation keys all three where the layer is turned
    /// then, and it turns as it did.
    #[test]
    fn a_key_put_on_an_orientations_curve_is_on_all_three() {
        let mut s = State::for_tests();
        let mut l = Layer::new();
        l.three_d = true;
        for (p, to) in orientation::SLOTS.into_iter().zip([40.0, -100.0, 60.0]) {
            l.p[p].keys.edit(|list| {
                keys::set(list, 0.0, 0.0);
                keys::set(list, 40.0, to);
            });
        }
        s.scene.layers = vec![Arc::new(l)];
        let turned = |s: &State| [0.0, 8.0, 15.0, 27.0, 40.0].map(|t| orientation::SLOTS.map(|p| s.scene.layers[0].keyed_at(p, t)));
        let was = turned(&s);
        insert(&mut s, 0, slot::ORIENTATION_X, 0, 15.0);
        assert_eq!(s.keys, orientation::SLOTS.map(|p| (0, p, 1)).into());
        assert!(orientation::SLOTS.iter().all(|&p| curve_keys(&s.scene, 0, p).iter().map(|k| k.frame).eq([0.0, 15.0, 40.0])));
        assert!(turned(&s).iter().zip(&was).all(|(a, b)| orientation::apart(*a, *b) < 0.02), "{:?}, not {was:?}", turned(&s));
        assert_eq!(s.history.steps().0, 1);
    }

    fn state() -> State {
        let mut s = State::for_tests();
        let mut l = Layer::new();
        l.kind = "shape".into();
        l.duration = 100.0;
        for (p, a, b) in [(slot::POSITION_X, 100.0, 400.0), (slot::POSITION_Y, 50.0, 50.0)] {
            l.p[p].keys.edit(|list| {
                keys::set(list, 0.0, a);
                keys::set(list, 20.0, b);
                keys::set(list, 40.0, a);
            });
        }
        s.scene.layers = vec![Arc::new(l)];
        s.keys.clear();
        s
    }

    /// Ten pixels a frame; one pixel a value, 500 at the bottom.
    fn screen<'a>(s: &State, graph: bool, x_of: &'a dyn Fn(f64) -> f32, frame_of: &'a dyn Fn(f32) -> f64, snap: &'a dyn Fn(&Scene, f64, &BTreeSet<Pick>) -> f64) -> Screen<'a> {
        let map = Mapping { bottom: 500.0, height: 500.0, low: 0.0, high: 500.0, units: 1.0 };
        let points = curve_keys(&s.scene, 0, slot::POSITION_X).iter().enumerate().map(|(k, key)| ((0, slot::POSITION_X, k), Pos2::new(x_of(key.frame), map.y_of(key.value)))).collect();
        Screen { graph, speed: false, points, curve: graph.then_some((0, slot::POSITION_X, map)), x_of, frame_of, snap }
    }

    fn frames(s: &State, p: usize) -> Vec<(f64, f64)> {
        curve_keys(&s.scene, 0, p).iter().map(|k| (k.frame, k.value)).collect()
    }

    /// A key pressed and dragged takes its paired axis with it in time.
    #[test]
    fn keys_dragged_in_the_graph_with_their_pair() {
        let x_of = |f: f64| (f * 10.0) as f32;
        let frame_of = |x: f32| f64::from(x) / 10.0;
        let snap = |_: &Scene, f: f64, _: &BTreeSet<Pick>| f;
        let mut s = state();
        let sc = screen(&s, true, &x_of, &frame_of, &snap);
        let at = Pos2::new(200.0, 100.0);
        let Pressed::Drag(mut g) = press(&mut s, &sc, at, Modifiers::NONE, PointerButton::Primary) else { panic!("the key") };
        assert!(s.keys.contains(&(0, slot::POSITION_X, 1)) && s.keys.contains(&(0, slot::POSITION_Y, 1)));
        moved(&mut s, &sc, &mut g, at + eframe::egui::vec2(50.0, -20.0), Modifiers::NONE);
        released(&mut s, &sc, g);
        assert_eq!(frames(&s, slot::POSITION_X)[1], (25.0, 420.0));
        // Its pair moved in time; in value only as far as its own span asks.
        assert_eq!(frames(&s, slot::POSITION_Y)[1], (25.0, 50.0));
        assert!(s.history.top().is_some(), "a step to undo");
    }

    /// Shift keeps the drag to one way; a box picks what it holds; Ctrl adds
    /// and removes keys; Alt levels handles.
    #[test]
    fn the_graph_presses() {
        let x_of = |f: f64| (f * 10.0) as f32;
        let frame_of = |x: f32| f64::from(x) / 10.0;
        let snap = |_: &Scene, f: f64, _: &BTreeSet<Pick>| f;
        let mut s = state();
        let sc = screen(&s, true, &x_of, &frame_of, &snap);
        let at = Pos2::new(200.0, 100.0);
        let Pressed::Drag(mut g) = press(&mut s, &sc, at, Modifiers::NONE, PointerButton::Primary) else { panic!() };
        moved(&mut s, &sc, &mut g, at + eframe::egui::vec2(3.0, -80.0), Modifiers::SHIFT);
        released(&mut s, &sc, g);
        assert_eq!(frames(&s, slot::POSITION_X)[1], (20.0, 480.0), "only up");
        let sc = screen(&s, true, &x_of, &frame_of, &snap);
        let Pressed::Drag(mut g) = press(&mut s, &sc, Pos2::new(150.0, 0.0), Modifiers::NONE, PointerButton::Primary) else { panic!("a box") };
        assert!(s.keys.is_empty());
        moved(&mut s, &sc, &mut g, Pos2::new(450.0, 450.0), Modifiers::NONE);
        released(&mut s, &sc, g);
        assert_eq!(s.keys.iter().filter(|k| k.1 == slot::POSITION_X).count(), 2);
        // Ctrl on the curve: a key made on it, on both axes.
        let sc = screen(&s, true, &x_of, &frame_of, &snap);
        let list = curve_keys(&s.scene, 0, slot::POSITION_X).to_vec();
        let q = bezier(&keys::segment_points(&list[0], &list[1]), 0.5);
        let on_curve = Pos2::new(x_of(q.x), 500.0 - q.y as f32);
        assert!(matches!(press(&mut s, &sc, on_curve, Modifiers::COMMAND, PointerButton::Primary), Pressed::Done));
        assert_eq!((curve_keys(&s.scene, 0, slot::POSITION_X).len(), curve_keys(&s.scene, 0, slot::POSITION_Y).len()), (4, 4));
        // And on it again: gone.
        let sc = screen(&s, true, &x_of, &frame_of, &snap);
        let key = curve_keys(&s.scene, 0, slot::POSITION_X)[1];
        assert!(matches!(press(&mut s, &sc, Pos2::new(x_of(key.frame), 500.0 - key.value as f32), Modifiers::COMMAND, PointerButton::Primary), Pressed::Done));
        assert_eq!((curve_keys(&s.scene, 0, slot::POSITION_X).len(), curve_keys(&s.scene, 0, slot::POSITION_Y).len()), (3, 3));
        // Alt on the middle key: level handles.
        let sc = screen(&s, true, &x_of, &frame_of, &snap);
        assert!(matches!(press(&mut s, &sc, Pos2::new(200.0, 20.0), Modifiers::ALT, PointerButton::Primary), Pressed::Done));
        let list = curve_keys(&s.scene, 0, slot::POSITION_X).to_vec();
        let (into, out) = (keys::segment_points(&list[0], &list[1])[2], keys::segment_points(&list[1], &list[2])[1]);
        assert!((into.y - 480.0).abs() < 1e-9 && (out.y - 480.0).abs() < 1e-9, "{} {}", into.y, out.y);
    }

    /// A rotation keyed 0, 90, 0 degrees a second apart, every ease Easy Ease.
    fn speed_state() -> State {
        crate::speedgraph::tests::state(&[(slot::ROTATION, &[(0.0, 0.0), (30.0, 90.0), (60.0, 0.0)])], "easeInOut")
    }

    /// Ten pixels a frame; a speed a pixel up from 400 down.
    fn speed_screen<'a>(s: &State, x_of: &'a dyn Fn(f64) -> f32, frame_of: &'a dyn Fn(f32) -> f64, snap: &'a dyn Fn(&Scene, f64, &BTreeSet<Pick>) -> f64) -> Screen<'a> {
        let map = Mapping { bottom: 500.0, height: 500.0, low: -100.0, high: 400.0, units: 1.0 };
        let points = crate::speedgraph::key_points(s, 0, slot::ROTATION, &map, x_of);
        Screen { graph: true, speed: true, points, curve: Some((0, slot::ROTATION, map)), x_of, frame_of, snap }
    }

    fn sides(s: &State) -> Vec<crate::speedgraph::KeySpeed> {
        crate::speedgraph::Model::new(&s.scene, 0, slot::ROTATION).keys
    }

    /// A handle of the speed graph is set by the pointer: its speed by how high
    /// it is taken, its influence by how far along; a continuous key's other side
    /// follows in speed alone; the step is one.
    #[test]
    fn a_speed_handle_sets_the_speed_and_influence_of_its_side() {
        let x_of = |f: f64| (f * 10.0) as f32;
        let frame_of = |x: f32| f64::from(x) / 10.0;
        let snap = |_: &Scene, f: f64, _: &BTreeSet<Pick>| f;
        let mut s = speed_state();
        let sc = speed_screen(&s, &x_of, &frame_of, &snap);
        // Key 1's handle leaving it: 0.42 of the 30 frames on, at rest.
        let at = Pos2::new(x_of(30.0 + 12.6), 400.0);
        let Pressed::Drag(mut g) = press(&mut s, &sc, at, Modifiers::NONE, PointerButton::Primary) else { panic!("its handle") };
        assert!(matches!(g, Gesture::Speed { k: 1, out: true, .. }));
        // Half-way along, 120 a second.
        moved(&mut s, &sc, &mut g, Pos2::new(x_of(45.0), 280.0), Modifiers::NONE);
        released(&mut s, &sc, g);
        let key = &sides(&s)[1];
        assert!((key.out.speed - 120.0).abs() < 1e-3 && (key.out.influence - 0.5).abs() < 1e-6, "{} {}", key.out.speed, key.out.influence);
        assert!((key.inn.speed - 120.0).abs() < 1e-3 && (key.inn.influence - 0.42).abs() < 1e-6, "{} {}", key.inn.speed, key.inn.influence);
        assert!(s.history.top().is_some(), "a step to undo");
        s.undo();
        assert!(sides(&s)[1].out.speed.abs() < 1e-6);
    }

    /// Alt breaks a key's two sides apart, Shift keeps to one way, and a handle
    /// cannot be taken past the next key.
    #[test]
    fn a_speed_handle_with_alt_breaks_the_key_and_with_shift_keeps_one_way() {
        let x_of = |f: f64| (f * 10.0) as f32;
        let frame_of = |x: f32| f64::from(x) / 10.0;
        let snap = |_: &Scene, f: f64, _: &BTreeSet<Pick>| f;
        let at = Pos2::new(x_of(30.0 + 12.6), 400.0);
        let mut s = speed_state();
        let sc = speed_screen(&s, &x_of, &frame_of, &snap);
        let Pressed::Drag(mut g) = press(&mut s, &sc, at, Modifiers::NONE, PointerButton::Primary) else { panic!() };
        moved(&mut s, &sc, &mut g, Pos2::new(x_of(45.0), 280.0), Modifiers::ALT);
        released(&mut s, &sc, g);
        let key = &sides(&s)[1];
        assert!((key.out.speed - 120.0).abs() < 1e-3);
        assert!(key.inn.speed.abs() < 1e-6, "the other side stays: {}", key.inn.speed);
        assert!(!curve_keys(&s.scene, 0, slot::ROTATION)[1].continuous);
        // Shift: mostly up, so only the speed changes.
        let mut s = speed_state();
        let sc = speed_screen(&s, &x_of, &frame_of, &snap);
        let Pressed::Drag(mut g) = press(&mut s, &sc, at, Modifiers::NONE, PointerButton::Primary) else { panic!() };
        moved(&mut s, &sc, &mut g, Pos2::new(x_of(45.0), 280.0), Modifiers::SHIFT);
        released(&mut s, &sc, g);
        let key = &sides(&s)[1];
        assert!((key.out.speed - 120.0).abs() < 1e-3 && (key.out.influence - 0.42).abs() < 1e-6, "{} {}", key.out.speed, key.out.influence);
        // Taken past the next key and below nothing: its influence is the whole move.
        let mut s = speed_state();
        let sc = speed_screen(&s, &x_of, &frame_of, &snap);
        let Pressed::Drag(mut g) = press(&mut s, &sc, at, Modifiers::NONE, PointerButton::Primary) else { panic!() };
        moved(&mut s, &sc, &mut g, Pos2::new(x_of(90.0), 400.0), Modifiers::NONE);
        released(&mut s, &sc, g);
        assert!((sides(&s)[1].out.influence - 1.0).abs() < 1e-9);
    }

    /// A key of the speed graph slid along moves in time and keeps its speed,
    /// pulled up it goes faster on both sides and keeps its time, and does both
    /// where the pointer clearly goes both ways; Ctrl takes it out.
    #[test]
    fn a_key_in_the_speed_graph_moves_in_time_and_up_in_speed() {
        let x_of = |f: f64| (f * 10.0) as f32;
        let frame_of = |x: f32| f64::from(x) / 10.0;
        let snap = |_: &Scene, f: f64, _: &BTreeSet<Pick>| f;
        let mut s = speed_state();
        let sc = speed_screen(&s, &x_of, &frame_of, &snap);
        let at = sc.points[1].1;
        let Pressed::Drag(mut g) = press(&mut s, &sc, at, Modifiers::NONE, PointerButton::Primary) else { panic!("the key") };
        // Along, the hand not quite steady.
        moved(&mut s, &sc, &mut g, at + eframe::egui::vec2(50.0, -7.0), Modifiers::NONE);
        assert_eq!(frames(&s, slot::ROTATION)[1], (35.0, 90.0));
        assert!(sides(&s)[1].out.speed.abs() < 1e-6 && sides(&s)[1].inn.speed.abs() < 1e-6);
        // And up as well: a speed a pixel, its influences as they were.
        moved(&mut s, &sc, &mut g, at + eframe::egui::vec2(50.0, -120.0), Modifiers::NONE);
        released(&mut s, &sc, g);
        assert_eq!(frames(&s, slot::ROTATION)[1], (35.0, 90.0));
        let key = &sides(&s)[1];
        assert!((key.out.speed - 120.0).abs() < 1e-3 && (key.inn.speed - 120.0).abs() < 1e-3, "{} {}", key.inn.speed, key.out.speed);
        assert!((key.out.influence - 0.42).abs() < 1e-6 && (key.inn.influence - 0.42).abs() < 1e-6);
        s.undo();
        // Straight up: in time where it was.
        let Pressed::Drag(mut g) = press(&mut s, &sc, at, Modifiers::NONE, PointerButton::Primary) else { panic!("the key") };
        moved(&mut s, &sc, &mut g, at + eframe::egui::vec2(9.0, -80.0), Modifiers::NONE);
        released(&mut s, &sc, g);
        assert_eq!(frames(&s, slot::ROTATION)[1], (30.0, 90.0));
        assert!((sides(&s)[1].out.speed - 80.0).abs() < 1e-3);
        let sc = speed_screen(&s, &x_of, &frame_of, &snap);
        assert!(matches!(press(&mut s, &sc, sc.points[1].1, Modifiers::COMMAND, PointerButton::Primary), Pressed::Done));
        assert_eq!(frames(&s, slot::ROTATION).len(), 2);
    }

    /// A handle that ends beside its key is taken by its end, the key by itself:
    /// the nearer of them, in the speed graph and in the value graph.
    #[test]
    fn a_short_handle_is_taken_beside_its_key() {
        let x_of = |f: f64| (f * 10.0) as f32;
        let frame_of = |x: f32| f64::from(x) / 10.0;
        let snap = |_: &Scene, f: f64, _: &BTreeSet<Pick>| f;
        let mut s = speed_state();
        crate::speedgraph::write_side(&mut s.scene, 0, slot::ROTATION, 0, true, 0.0, 1.0 / 30.0);
        for speed in [true, false] {
            let mut sc = speed_screen(&s, &x_of, &frame_of, &snap);
            if !speed {
                sc.speed = false;
                sc.points = vec![((0, slot::ROTATION, 0), Pos2::new(0.0, 400.0)), ((0, slot::ROTATION, 1), Pos2::new(300.0, 310.0))];
            }
            // Its end, 10 pixels from the key.
            let Pressed::Drag(g) = press(&mut s, &sc, Pos2::new(9.0, 402.0), Modifiers::NONE, PointerButton::Primary) else { panic!("taken") };
            assert!(matches!(g, Gesture::Speed { k: 0, out: true, .. } | Gesture::Handle { k: 0, h: 0, .. }), "its handle, speed {speed}");
            let Pressed::Drag(g) = press(&mut s, &sc, Pos2::new(3.0, 402.0), Modifiers::NONE, PointerButton::Primary) else { panic!("taken") };
            assert!(matches!(g, Gesture::Keys { .. }), "the key, speed {speed}");
        }
    }

    /// A place's handle sets its speed along the path: the same on both axes.
    #[test]
    fn a_place_handle_sets_the_speed_along_its_path_on_both_axes() {
        let x_of = |f: f64| (f * 10.0) as f32;
        let frame_of = |x: f32| f64::from(x) / 10.0;
        let snap = |_: &Scene, f: f64, _: &BTreeSet<Pick>| f;
        let mut s = crate::speedgraph::tests::state(
            &[(slot::POSITION_X, &[(0.0, 0.0), (30.0, 300.0), (60.0, 600.0)]), (slot::POSITION_Y, &[(0.0, 0.0), (30.0, 400.0), (60.0, 800.0)])],
            "easeInOut",
        );
        // 800 - speed a pixel down.
        let map = Mapping { bottom: 1000.0, height: 1000.0, low: -200.0, high: 800.0, units: 1.0 };
        let points = crate::speedgraph::key_points(&s, 0, slot::POSITION_X, &map, &x_of);
        let sc = Screen { graph: true, speed: true, points, curve: Some((0, slot::POSITION_X, map)), x_of: &x_of, frame_of: &frame_of, snap: &snap };
        let Pressed::Drag(mut g) = press(&mut s, &sc, Pos2::new(x_of(30.0 + 12.6), 800.0), Modifiers::NONE, PointerButton::Primary) else { panic!("its handle") };
        moved(&mut s, &sc, &mut g, Pos2::new(x_of(45.0), 300.0), Modifiers::NONE);
        released(&mut s, &sc, g);
        for p in [slot::POSITION_X, slot::POSITION_Y] {
            let key = crate::speedgraph::Model::new(&s.scene, 0, p).keys.remove(1);
            assert!((key.out.speed - 500.0).abs() < 0.01 && (key.out.influence - 0.5).abs() < 1e-6, "{p}: {} {}", key.out.speed, key.out.influence);
        }
        // Each axis kept its own distance: the two of them cover the path.
        let l = &s.scene.layers[0];
        let (x, y) = (l.p[slot::POSITION_X].keys.keys()[1].curve[1], l.p[slot::POSITION_Y].keys.keys()[1].curve[1]);
        assert!((x / y - 0.75).abs() < 1e-6, "{x} {y}");
    }

    /// On the rows: a press on a key picks it (Ctrl adds), Alt on the last
    /// stretches the picked about the first.
    #[test]
    fn keys_stretched_on_the_rows() {
        let x_of = |f: f64| (f * 10.0) as f32;
        let frame_of = |x: f32| f64::from(x) / 10.0;
        let snap = |_: &Scene, f: f64, _: &BTreeSet<Pick>| f;
        let mut s = state();
        let mut sc = screen(&s, false, &x_of, &frame_of, &snap);
        for (_, q) in &mut sc.points {
            q.y = 10.0;
        }
        for k in 0..3 {
            s.keys.insert((0, slot::POSITION_X, k));
        }
        let Pressed::Drag(mut g) = press(&mut s, &sc, Pos2::new(400.0, 12.0), Modifiers::ALT, PointerButton::Primary) else { panic!() };
        moved(&mut s, &sc, &mut g, Pos2::new(600.0, 12.0), Modifiers::ALT);
        released(&mut s, &sc, g);
        assert_eq!(frames(&s, slot::POSITION_X).iter().map(|k| k.0).collect::<Vec<_>>(), [0.0, 30.0, 60.0]);
    }
}
