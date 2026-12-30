//! The Graph Editor's Speed Graph (After Effects' Edit Speed Graph): in place
//! of a property's value over time, how fast it changes -- the slope of the
//! value graph, in units a second, counted as Keyframe Speed counts it (a
//! Position's along its path, a percentage in percent). Each move has a handle
//! at either end: how high it stands is the speed there, how far into the move
//! it reaches is its influence. Dragging one is typing those two numbers into
//! Keyframe Speed (`keyassist::write_side`); a key moves in time as in the value
//! graph, and up and down for the speed on both its sides.

use std::collections::BTreeSet;
use std::sync::Arc;

use eframe::egui::{Color32, Painter, Pos2, Rect, Shape, Stroke};
use wavy_core::keys::{self, Key};
use wavy_core::motion_path;
use wavy_core::project::{slot, Layer, Scene};

use crate::app::State;
use crate::graph::Mapping;
use crate::keyassist::{self, Side, Target};
use crate::theme;

/// The points a move's speed is drawn through, at most; fewer where there are
/// many keys (a tracked path has one for each frame), to keep the graph quick.
const STEPS: usize = 48;
/// The most points drawn in all, about.
const POINTS: usize = 4000;
/// The frames either side of a point its speed is measured across.
const SPAN: f64 = 0.02;

/// A key as the Speed Graph sees it: what Keyframe Speed reads at it.
#[derive(Clone)]
pub struct KeySpeed {
    pub target: Option<Target>,
    pub inn: Side,
    pub out: Side,
}

/// One end of a move: the key it belongs to, which side of it, and where it
/// stands -- the frame in the layer and the speed.
#[derive(Clone, Copy, Debug)]
pub struct Handle {
    pub key: usize,
    pub out: bool,
    pub frame: f64,
    pub speed: f64,
}

/// A property's speed as the graph draws it.
pub struct Model {
    pub keys: Vec<KeySpeed>,
    /// Each move's speed through its steps: a frame in the layer, and the speed.
    pub curves: Vec<Vec<(f64, f64)>>,
    pub unit: &'static str,
}

impl Model {
    pub fn new(scene: &Scene, li: usize, p: usize) -> Model {
        let Some(l) = scene.layers.get(li) else { return Model { keys: Vec::new(), curves: Vec::new(), unit: "" } };
        let list = l.at(p).map_or(&[][..], |c| c.keys.keys());
        let fps = f64::from(scene.fps.max(1));
        let keys: Vec<KeySpeed> = (0..list.len())
            .map(|k| match keyassist::targets(scene, &BTreeSet::from([(li, p, k)])).into_iter().next() {
                Some(t) => KeySpeed { inn: keyassist::read_side(l, &t, false, fps), out: keyassist::read_side(l, &t, true, fps), target: Some(t) },
                None => KeySpeed { target: None, inn: Side::default(), out: Side::default() },
            })
            .collect();
        let steps = (POINTS / list.len().max(1)).clamp(4, STEPS);
        // Which properties have their keys in order (not so while one is dragged past another).
        let ordered: Vec<bool> = l.p.iter().map(|c| c.keys.keys().windows(2).all(|w| w[0].frame <= w[1].frame)).collect();
        let curves = list.windows(2).zip(&keys).map(|(pair, key)| move_speed(l, p, fps, &pair[0], &pair[1], key.target.as_ref(), steps, &ordered)).collect();
        let place = keys.iter().filter_map(|k| k.target.as_ref()).any(|t| t.place);
        Model { keys, curves, unit: keyassist::speed_unit(p, place) }
    }

    /// Where the key's mark stands: the speed it leaves at, or the speed it
    /// arrives at when nothing follows it.
    pub fn marker(&self, i: usize) -> f64 {
        match self.keys.get(i) {
            Some(k) if k.out.there => k.out.speed,
            Some(k) if k.inn.there => k.inn.speed,
            _ => 0.0,
        }
    }

    /// The speed it arrives at, where it leaves at another: the key has a mark at
    /// each.
    pub fn arrival(&self, i: usize) -> Option<f64> {
        let k = self.keys.get(i).filter(|k| k.inn.there && k.out.there)?;
        let (a, b) = (k.inn.speed, k.out.speed);
        ((a - b).abs() > 1e-6 * a.abs().max(b.abs()).max(1.0)).then_some(a)
    }

    /// The handles there are to drag: a side whose move has none (a linear
    /// one) shows the speed but no handle.
    pub fn handles(&self, list: &[Key]) -> Vec<Handle> {
        let mut out = Vec::new();
        for (i, key) in self.keys.iter().enumerate().take(list.len()) {
            if key.out.there && key.out.drawn && i + 1 < list.len() {
                out.push(Handle { key: i, out: true, frame: list[i].frame + key.out.influence * (list[i + 1].frame - list[i].frame), speed: key.out.speed });
            }
            if key.inn.there && key.inn.drawn && i > 0 {
                out.push(Handle { key: i, out: false, frame: list[i].frame - key.inn.influence * (list[i].frame - list[i - 1].frame), speed: key.inn.speed });
            }
        }
        out
    }

    /// The speeds the graph's height holds unzoomed: zero and everything drawn,
    /// with a margin.
    pub fn bounds(&self) -> (f64, f64) {
        let (mut low, mut high) = (0.0f64, 0.0f64);
        for &(_, v) in self.curves.iter().flatten() {
            low = low.min(v);
            high = high.max(v);
        }
        for side in self.keys.iter().flat_map(|k| [k.inn, k.out]).filter(|s| s.there) {
            low = low.min(side.speed);
            high = high.max(side.speed);
        }
        let span = high - low;
        let pad = if span > 1e-9 { span * 0.15 } else { 1.0 };
        (low - pad, high + pad)
    }
}

/// How a move's speed is followed: the property's own, or the axes of a place
/// together along its path.
struct Measure<'a> {
    l: &'a Layer,
    axes: Vec<usize>,
    together: bool,
    scale: f64,
    /// The two keys of the move, which a property on its own is read from.
    ends: [Key; 2],
    /// What each axis of a place has at the move's two ends, where every one is
    /// keyed at both with nothing between: the move reads the same from these as
    /// from all the keys, and a path with a key to every frame (a track) is not
    /// searched through for each point drawn -- the search is the whole path.
    near: Option<Vec<[Key; 2]>>,
    /// Where the whole move goes, to tell forward from back.
    chord: Vec<f64>,
}

impl<'a> Measure<'a> {
    fn new(l: &'a Layer, p: usize, target: Option<&Target>, a: &Key, b: &Key, ordered: &[bool]) -> Measure<'a> {
        let ends = [*a, *b];
        let mut m = match target.filter(|t| t.place && t.axes.len() > 1) {
            Some(t) => Measure { l, axes: t.axes.clone(), together: true, scale: 1.0, ends, near: near(l, &t.axes, ordered, a.frame, b.frame), chord: Vec::new() },
            None => Measure { l, axes: vec![p], together: false, scale: if keyassist::percent(p) { 100.0 } else { 1.0 }, ends, near: None, chord: Vec::new() },
        };
        let (from, to) = (m.at(a.frame), m.at(b.frame));
        m.chord = from.iter().zip(&to).map(|(a, b)| b - a).collect();
        m
    }

    /// The values the property (or the axes) have at a frame of the layer.
    fn at(&self, t: f64) -> Vec<f64> {
        if !self.together {
            // Within the move, from its two keys alone.
            return vec![keys::value(&self.ends, 0.0, t)];
        }
        let value = |i: usize| match &self.near {
            Some(near) => keys::value(&near[i], 0.0, t),
            None => self.l.at(self.axes[i]).map_or(0.0, |c| keys::value(c.keys.keys(), c.base, t)),
        };
        let find = |axis: usize| self.axes.iter().position(|&a| a == axis);
        if let (Some(ix), Some(iy)) = (find(slot::POSITION_X), find(slot::POSITION_Y)) {
            let (px, py) = match &self.near {
                Some(near) => motion_path::position(&near[ix], 0.0, &near[iy], 0.0, t),
                None => {
                    let (x, y) = (&self.l.p[slot::POSITION_X], &self.l.p[slot::POSITION_Y]);
                    motion_path::position(x.keys.keys(), x.base, y.keys.keys(), y.base, t)
                }
            };
            return (0..self.axes.len()).map(|i| if i == ix { px } else if i == iy { py } else { value(i) }).collect();
        }
        (0..self.axes.len()).map(value).collect()
    }

    /// The speed a second at frame `t` of a move that runs from `from` to `to`:
    /// measured within it, so at an end it is the speed the move has there.
    fn speed(&self, t: f64, from: f64, to: f64, fps: f64) -> f64 {
        let (lo, hi) = ((t - SPAN).max(from), (t + SPAN).min(to));
        if hi - lo < 1e-9 {
            return 0.0;
        }
        let (a, b) = (self.at(lo), self.at(hi));
        let run = hi - lo;
        if !self.together {
            return (b[0] - a[0]) / run * fps * self.scale;
        }
        let step: Vec<f64> = a.iter().zip(&b).map(|(a, b)| b - a).collect();
        let length = step.iter().map(|d| d * d).sum::<f64>().sqrt();
        let forward: f64 = step.iter().zip(&self.chord).map(|(d, c)| d * c).sum();
        (if forward < 0.0 { -length } else { length }) / run * fps
    }
}

/// The keys each axis has at the ends of a move (frames `from` and `to`), if it
/// is keyed at both, one after the other, and neither times a path; `ordered`
/// says which of the layer's properties have their keys in order of frame,
/// which finding them by halving needs.
fn near(l: &Layer, axes: &[usize], ordered: &[bool], from: f64, to: f64) -> Option<Vec<[Key; 2]>> {
    axes.iter()
        .map(|&axis| {
            let list = l.at(axis)?.keys.keys();
            if !ordered.get(axis).copied().unwrap_or(false) {
                return None;
            }
            let at = |f: f64| {
                let i = list.partition_point(|k| k.frame < f - 1e-3);
                list.get(i).filter(|k| (k.frame - f).abs() < 1e-3).map(|_| i)
            };
            let (i, j) = (at(from)?, at(to)?);
            (j == i + 1 && !list[i].timing && !list[j].timing).then(|| [list[i], list[j]])
        })
        .collect()
}

/// A move's speed through its steps; a hold stands still.
#[allow(clippy::too_many_arguments)]
fn move_speed(l: &Layer, p: usize, fps: f64, a: &Key, b: &Key, target: Option<&Target>, steps: usize, ordered: &[bool]) -> Vec<(f64, f64)> {
    let dt = b.frame - a.frame;
    if !(dt > 0.0) {
        return Vec::new();
    }
    if a.ease.kind == keys::KIND_HOLD {
        return vec![(a.frame, 0.0), (b.frame, 0.0)];
    }
    let measure = Measure::new(l, p, target, a, b, ordered);
    (0..=steps)
        .map(|j| {
            let frame = a.frame + dt * j as f64 / steps as f64;
            (frame, measure.speed(frame, a.frame, b.frame, fps))
        })
        .collect()
}

/// How speeds sit on the graph: Graph::mapping for speed, in the units a
/// second as they are.
pub fn mapping(s: &State, plot: Rect, model: &Model) -> Mapping {
    // A handle being dragged keeps the height it was taken at.
    let (low, high) = crate::graph::held(s).unwrap_or_else(|| model.bounds());
    Mapping { bottom: plot.bottom() + s.timeline.graph_pan.y, height: plot.height() * crate::graph::zoom(s).1 as f32, low, high, units: 1.0 }
}

/// Where each key's mark stands, for picking them.
pub fn key_points(s: &State, li: usize, p: usize, map: &Mapping, x_of: &dyn Fn(f64) -> f32) -> Vec<(crate::graphedit::Pick, Pos2)> {
    let Some(l) = s.scene.layers.get(li) else { return Vec::new() };
    let model = Model::new(&s.scene, li, p);
    let list = l.at(p).map_or(&[][..], |c| c.keys.keys());
    list.iter()
        .enumerate()
        .flat_map(|(k, key)| [Some(model.marker(k)), model.arrival(k)].into_iter().flatten().map(move |speed| ((li, p, k), Pos2::new(x_of(l.start + key.frame), map.y_of(speed)))))
        .collect()
}

/// The curve, its jumps, the handles and the keys.
#[allow(clippy::too_many_arguments)]
pub fn draw(inside: &Painter, s: &State, li: usize, p: usize, map: &Mapping, model: &Model, x_of: &dyn Fn(f64) -> f32, accent: Color32) {
    let l = &s.scene.layers[li];
    let list = l.at(p).map_or(&[][..], |c| c.keys.keys());
    let screen = |frame: f64, speed: f64| Pos2::new(x_of(l.start + frame), map.y_of(speed));
    let clip = inside.clip_rect();
    let zero = map.y_of(0.0);
    inside.line_segment([Pos2::new(clip.left(), zero), Pos2::new(clip.right(), zero)], Stroke::new(1.0, theme::hex(0x474B5C)));
    let curve = Stroke::new(1.6, accent);
    for points in model.curves.iter().filter(|c| c.len() >= 2) {
        inside.add(Shape::line(points.iter().map(|&(f, v)| screen(f, v)).collect(), curve));
    }
    // Where it arrives at one speed and leaves at another, the line joins them.
    for (i, key) in list.iter().enumerate() {
        if let Some(arrival) = model.arrival(i) {
            inside.line_segment([screen(key.frame, arrival), screen(key.frame, model.marker(i))], curve);
        }
    }
    // Before its first key and after its last the property stands still.
    if let Some((first, last)) = crate::graph::ends(list) {
        for (i, way) in [(first, -1.0), (last, 1.0)] {
            let (mark, still) = (screen(list[i].frame, model.marker(i)), screen(list[i].frame, 0.0));
            // (No further than is seen, however deep the zoom.)
            let seen = |q: Pos2| Pos2::new(q.x, q.y.clamp(clip.top() - 10.0, clip.bottom() + 10.0));
            if clip.x_range().contains(mark.x) {
                inside.extend(Shape::dashed_line(&[seen(still), seen(mark)], curve, 5.0, 4.0));
            }
            crate::graph::dashes(inside, still, way, curve);
        }
    }
    let handle = theme::hex(0xFFB84D);
    for h in model.handles(list) {
        let (from, to) = (screen(list[h.key].frame, h.speed), screen(h.frame, h.speed));
        inside.line_segment([from, to], Stroke::new(1.0, handle));
        inside.circle_filled(to, 4.0, handle);
    }
    for (i, key) in list.iter().enumerate() {
        let picked = s.keys.contains(&(li, p, i));
        for speed in [model.arrival(i), Some(model.marker(i))].into_iter().flatten() {
            crate::timeline::key_mark(inside, screen(key.frame, speed), picked, crate::timeline::key_look(list, i));
        }
    }
}

/// A side of key `k` set to leave (or arrive) at `speed` a second with
/// `influence` of its move, as typed into Keyframe Speed. False where a path's
/// timing was kept to what its curves hold.
pub fn write_side(scene: &mut Scene, li: usize, p: usize, k: usize, out: bool, speed: f64, influence: f64) -> bool {
    let Some(t) = keyassist::targets(scene, &BTreeSet::from([(li, p, k)])).into_iter().next() else { return true };
    keyassist::write_side(scene, &t, out, f64::from(scene.fps.max(1)), speed, influence)
}

/// Key `k` made continuous (both sides at one speed) or not, on every axis it
/// is keyed with.
pub fn set_continuous(scene: &mut Scene, li: usize, p: usize, k: usize, on: bool) {
    let Some(t) = keyassist::targets(scene, &BTreeSet::from([(li, p, k)])).into_iter().next() else { return };
    for axis in t.axes {
        let Some(at) = scene.layers.get(li).and_then(|l| keyassist::key_at(l, axis, t.frame)) else { continue };
        if let Some(curve) = Arc::make_mut(&mut scene.layers[li]).at_mut(axis) {
            curve.keys.edit(|list| list.keys_mut()[at].continuous = on);
        }
    }
}

/// The speed written as the graph says it.
pub fn say(speed: f64, unit: &str, influence: f64) -> String {
    format!("Speed {}{} \u{b7} Influence {}%", crate::params::written(speed, 1), unit, crate::params::written(influence * 100.0, 1))
}

/// What the Graph Editor shows: kept with the settings (Edit Value Graph, Edit
/// Speed Graph).
pub fn kept() -> bool {
    match wavy_script::settings::app_get("graph", "speed") {
        wavy_script::V::Bool(b) => b,
        wavy_script::V::Str(t) => t.to_string() == "true",
        wavy_script::V::Int(i) => i != 0,
        _ => false,
    }
}

/// Edit Value Graph or Edit Speed Graph: the curve shown changes, so its own
/// zoom and pan up the graph start over.
pub fn set(s: &mut State, speed: bool) {
    if s.timeline.graph_speed == speed {
        return;
    }
    s.timeline.graph_speed = speed;
    s.timeline.graph_zoom.y = 1.0;
    s.timeline.graph_pan.y = 0.0;
    wavy_script::settings::app_set("graph", "speed", &wavy_script::V::from(speed));
    s.status = if speed {
        "Speed Graph: how fast the property changes. Drag a key or its handle up or down for the speed there, a handle along for its influence; Shift keeps to one; Alt breaks a key's two sides apart.".into()
    } else {
        "Value Graph: the property's value over time.".into()
    };
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A layer with each property keyed at the frames and values given, at 30
    /// frames a second, every key easing as `ease` says.
    pub(crate) fn state(keyed: &[(usize, &[(f64, f64)])], ease: &str) -> State {
        let mut s = State::for_tests();
        s.scene.fps = 30;
        let mut l = Layer::new();
        l.kind = "shape".into();
        l.duration = 100.0;
        for &(p, at) in keyed {
            l.p[p].keys.edit(|list| {
                for &(frame, value) in at {
                    keys::set(list, frame, value);
                }
                for k in list.keys_mut() {
                    k.ease = keys::ease_by_name(ease);
                }
            });
        }
        s.scene.layers = vec![Arc::new(l)];
        s.keys.clear();
        s
    }

    /// The speed drawn over a move, summed over its frames: the distance it covers.
    fn area(points: &[(f64, f64)], fps: f64) -> f64 {
        points.windows(2).map(|w| (w[0].1 + w[1].1) / 2.0 * (w[1].0 - w[0].0) / fps).sum()
    }

    /// A linear move goes at one speed (its distance over its seconds) and has
    /// no handle to drag.
    #[test]
    fn a_linear_move_has_one_speed_and_no_handle() {
        let s = state(&[(slot::ROTATION, &[(0.0, 0.0), (30.0, 90.0)])], "linear");
        let model = Model::new(&s.scene, 0, slot::ROTATION);
        assert_eq!(model.curves.len(), 1);
        assert!(model.curves[0].iter().all(|&(_, v)| (v - 90.0).abs() < 1e-3), "{:?}", model.curves[0]);
        assert!(model.handles(s.scene.layers[0].p[slot::ROTATION].keys.keys()).is_empty());
        assert_eq!((model.marker(0), model.marker(1)), (90.0, 90.0));
        assert_eq!(model.unit.trim(), "\u{b0}/s");
    }

    /// Easy Ease sets off and comes in at rest, runs faster than the plain
    /// average between, covers the same distance, and has a handle at either
    /// end that reaches as far as the ease says.
    #[test]
    fn an_easy_ease_starts_and_ends_at_rest_and_covers_the_distance() {
        let s = state(&[(slot::ROTATION, &[(0.0, 0.0), (30.0, 90.0)])], "easeInOut");
        let model = Model::new(&s.scene, 0, slot::ROTATION);
        let curve = &model.curves[0];
        assert!(curve[0].1.abs() < 0.5 && curve[curve.len() - 1].1.abs() < 0.5, "{} {}", curve[0].1, curve[curve.len() - 1].1);
        assert!(curve.iter().any(|&(_, v)| v > 120.0), "faster than the 90 a second average");
        assert!((area(curve, 30.0) - 90.0).abs() < 0.5, "{}", area(curve, 30.0));
        let handles = model.handles(s.scene.layers[0].p[slot::ROTATION].keys.keys());
        assert_eq!(handles.len(), 2);
        assert!(handles[0].out && handles[0].key == 0 && (handles[0].frame - 12.6).abs() < 1e-9 && handles[0].speed.abs() < 1e-9);
        assert!(!handles[1].out && handles[1].key == 1 && (handles[1].frame - 17.4).abs() < 1e-9 && handles[1].speed.abs() < 1e-9);
    }

    /// A hold stands still, and has nothing to drag.
    #[test]
    fn a_hold_stands_still() {
        let s = state(&[(slot::ROTATION, &[(0.0, 0.0), (30.0, 90.0)])], "hold");
        let model = Model::new(&s.scene, 0, slot::ROTATION);
        assert_eq!(model.curves[0], [(0.0, 0.0), (30.0, 0.0)]);
        assert!(model.handles(s.scene.layers[0].p[slot::ROTATION].keys.keys()).is_empty());
    }

    /// A position's speed is along its path, as Keyframe Speed says it: 300 and
    /// 400 pixels in a second go at 500 a second, and Position Y's graph is
    /// that of Position X.
    #[test]
    fn a_place_goes_at_its_speed_along_the_path() {
        let s = state(&[(slot::POSITION_X, &[(0.0, 0.0), (30.0, 300.0)]), (slot::POSITION_Y, &[(0.0, 0.0), (30.0, 400.0)])], "linear");
        for p in [slot::POSITION_X, slot::POSITION_Y] {
            let model = Model::new(&s.scene, 0, p);
            assert!(model.curves[0].iter().all(|&(_, v)| (v - 500.0).abs() < 1e-2), "{:?}", model.curves[0]);
            assert_eq!(model.unit.trim(), "px/s");
            assert!((model.marker(0) - 500.0).abs() < 1e-6);
        }
        // One dimension on its own goes at its own pace.
        let mut s = s;
        Arc::make_mut(&mut s.scene.layers[0]).separate_position = true;
        let model = Model::new(&s.scene, 0, slot::POSITION_X);
        assert!(model.curves[0].iter().all(|&(_, v)| (v - 300.0).abs() < 1e-2), "{:?}", model.curves[0]);
    }

    /// Reading a move from its two keys gives what reading it from the whole
    /// path does: eased, with curves drawn by hand, with handles on the path, and
    /// with keys of the other dimension about it.
    #[test]
    fn a_move_read_from_its_two_keys_is_as_read_from_the_whole_path() {
        let xs = [(0.0, 0.0), (20.0, 300.0), (50.0, 120.0), (80.0, 500.0), (110.0, -40.0)];
        let ys = [(0.0, 50.0), (20.0, -200.0), (50.0, 90.0), (80.0, 10.0), (110.0, 400.0)];
        let mut s = state(&[(slot::POSITION_X, &xs), (slot::POSITION_Y, &ys)], "easeInOut");
        {
            let l = Arc::make_mut(&mut s.scene.layers[0]);
            for (i, p) in [slot::POSITION_X, slot::POSITION_Y].into_iter().enumerate() {
                l.p[p].keys.edit(|list| {
                    let keys = list.keys_mut();
                    keys[1].ease = keys::ease_by_name("linear");
                    keys[2].ease = keys::ease_by_name("easeOut");
                    keys[3].has_spatial = true;
                    keys[3].spatial_out = [60.0 + 30.0 * i as f64, -80.0];
                    keys[4].has_spatial = true;
                    keys[4].spatial_in = [-90.0, 40.0 * (i as f64 + 1.0)];
                    keys[0].has_spatial = true;
                    keys[0].spatial_out = [40.0, 70.0 - 100.0 * i as f64];
                });
            }
        }
        let l = &s.scene.layers[0];
        let list = l.p[slot::POSITION_X].keys.keys();
        let ordered = vec![true; l.p.len()];
        let none = vec![false; l.p.len()];
        let targets = keyassist::targets(&s.scene, &BTreeSet::from([(0, slot::POSITION_X, 0)]));
        for (i, pair) in list.windows(2).enumerate() {
            let target = keyassist::targets(&s.scene, &BTreeSet::from([(0, slot::POSITION_X, i)])).into_iter().next();
            assert!(target.as_ref().is_some_and(|t| t.place && t.axes.len() == 2), "{i}: a place");
            let (fast, whole) = (Measure::new(l, slot::POSITION_X, target.as_ref(), &pair[0], &pair[1], &ordered), Measure::new(l, slot::POSITION_X, target.as_ref(), &pair[0], &pair[1], &none));
            assert!(fast.near.is_some() && whole.near.is_none(), "{i}: read from two keys");
            for j in 0..=40 {
                let t = pair[0].frame + (pair[1].frame - pair[0].frame) * f64::from(j) / 40.0;
                let (a, b) = (fast.at(t), whole.at(t));
                assert!(a.iter().zip(&b).all(|(a, b)| (a - b).abs() < 1e-9), "{i} at {t}: {a:?} {b:?}");
                let (a, b) = (fast.speed(t, pair[0].frame, pair[1].frame, 30.0), whole.speed(t, pair[0].frame, pair[1].frame, 30.0));
                assert!((a - b).abs() < 1e-6 * a.abs().max(1.0), "{i} at {t}: {a} {b}");
            }
        }
        assert_eq!(targets.len(), 1);
        // A key of the other dimension inside a move: read from the whole path.
        let mut s = s;
        Arc::make_mut(&mut s.scene.layers[0]).p[slot::POSITION_Y].keys.edit(|list| keys::set(list, 35.0, 77.0));
        let l = &s.scene.layers[0];
        let target = keyassist::targets(&s.scene, &BTreeSet::from([(0, slot::POSITION_X, 1)])).into_iter().next();
        let pair = &l.p[slot::POSITION_X].keys.keys()[1..3];
        let measure = Measure::new(l, slot::POSITION_X, target.as_ref(), &pair[0], &pair[1], &ordered);
        assert!(measure.near.is_none(), "the whole path: Y has a key of its own between");
    }

    /// A path with a key for every frame (a track) is drawn with fewer points a
    /// move, so the graph stays quick, and still reads the same speed.
    #[test]
    fn a_long_key_list_is_drawn_with_fewer_points_to_a_move() {
        let at: Vec<(f64, f64)> = (0..2000).map(|i| (f64::from(i), f64::from(i) * 3.0)).collect();
        let s = state(&[(slot::ROTATION, &at)], "linear");
        let model = Model::new(&s.scene, 0, slot::ROTATION);
        assert_eq!(model.curves.len(), 1999);
        let points: usize = model.curves.iter().map(Vec::len).sum();
        assert!(points < 2 * POINTS + 2000, "{points}");
        // Three degrees a frame, ninety a second.
        assert!(model.curves.iter().flatten().all(|&(_, v)| (v - 90.0).abs() < 1e-3));
    }

    /// A percentage is counted in percent: a fade of 0 to 1 in a second is 100
    /// a second.
    #[test]
    fn a_percentage_is_counted_in_percent() {
        let s = state(&[(slot::OPACITY, &[(0.0, 0.0), (30.0, 1.0)])], "linear");
        let model = Model::new(&s.scene, 0, slot::OPACITY);
        assert!(model.curves[0].iter().all(|&(_, v)| (v - 100.0).abs() < 1e-3));
        assert_eq!(model.unit.trim(), "%/s");
    }
}
