//! Animation > Keyframe Assistant > Follow Through (main.cpp's
//! followThroughCore and followThroughDialog): each selected layer worked out
//! over the Play Range as a weight on a spring, its Rotation and Position keyed
//! where the motion bends.

use crate::modal::ShowModal as _;
use std::collections::BTreeSet;
use std::sync::Arc;

use eframe::egui;
use wavy_core::keys::{self, Key};
use wavy_core::project::frame::Frames;
use wavy_core::project::transform::Transform;
use wavy_core::project::{slot, KeyList, Layer, Scene, PROPERTY_COUNT};

use crate::app::State;

/// What the dialog asks.
#[derive(Clone, Copy)]
pub struct Settings {
    /// 0 swings on its anchor point, 1 lags behind, 2 both.
    pub moves: i32,
    /// A swing keeps hanging the way it hangs at the start.
    pub hangs: bool,
    /// Percent: how hard what carries it throws it.
    pub strength: f64,
    /// Swings a second, left to itself.
    pub rate: f64,
    /// Percent: 100 comes to rest without swinging past.
    pub settle: f64,
    /// The furthest a swing goes, degrees.
    pub limit: f64,
}

impl Default for Settings {
    fn default() -> Settings {
        Settings { moves: 0, hangs: false, strength: 100.0, rate: 1.5, settle: 20.0, limit: 60.0 }
    }
}

#[derive(Clone, Copy, Default)]
pub struct Pose {
    pub x: f64,
    pub y: f64,
    pub angle: f64,
}

/// framesWorthKeys (layer_physics.cpp): the frames to key so straight lines
/// between them hold every frame within `pixels` and `radians`.
pub(crate) fn frames_worth_keys(path: &[Pose], pixels: f64, radians: f64) -> Vec<usize> {
    let count = path.len();
    if count == 0 {
        return Vec::new();
    }
    if count == 1 {
        return vec![0];
    }
    let (px, rad) = (f64::max(1e-6, pixels), f64::max(1e-9, radians));
    let mut keep = vec![false; count];
    keep[0] = true;
    keep[count - 1] = true;
    // Split a stretch at its worst frame until straight lines hold every frame.
    let mut stretches = vec![(0usize, count - 1)];
    while let Some((first, last)) = stretches.pop() {
        if last - first < 2 {
            continue;
        }
        let (a, b) = (path[first], path[last]);
        let mut worst = None;
        let mut worst_miss = 1.0;
        for f in first + 1..last {
            let t = (f - first) as f64 / (last - first) as f64;
            let p = path[f];
            let (mx, my) = (p.x - (a.x + (b.x - a.x) * t), p.y - (a.y + (b.y - a.y) * t));
            let miss = f64::max(mx.hypot(my) / px, (p.angle - (a.angle + (b.angle - a.angle) * t)).abs() / rad);
            if miss > worst_miss {
                worst_miss = miss;
                worst = Some(f);
            }
        }
        let Some(worst) = worst else { continue };
        keep[worst] = true;
        stretches.push((first, worst));
        stretches.push((worst, last));
    }
    (0..count).filter(|&f| keep[f]).collect()
}

/// std::remainder, for a difference of a few turns.
pub(crate) fn remainder(x: f64, y: f64) -> f64 {
    x - (x / y).round_ties_even() * y
}

/// bestPairedGraphProp: the axis of a pair whose curve shows the motion.
fn best_paired(l: &Layer, p: usize) -> usize {
    let axes = crate::keyassist::paired(l, p);
    if axes.len() <= 1 {
        return p;
    }
    let span = |axis: usize| {
        let Some(curve) = l.at(axis) else { return 0.0 };
        let ks = curve.keys.keys();
        if ks.len() < 2 {
            return 0.0;
        }
        let (mut lo, mut hi) = (ks[0].value, ks[0].value);
        for k in ks {
            lo = f64::min(lo, k.value);
            hi = f64::max(hi, k.value);
        }
        hi - lo
    };
    let primary = axes[0];
    if span(primary) > 1e-6 {
        return primary;
    }
    let mut best = primary;
    let mut best_span = span(primary);
    for &axis in &axes {
        if span(axis) > best_span + 1e-6 {
            best_span = span(axis);
            best = axis;
        }
    }
    if best_span <= 1e-6 {
        for &axis in &axes {
            if l.at(axis).is_some_and(|c| !c.keys.is_empty()) {
                return axis;
            }
        }
    }
    best
}

/// healAndSyncPairedCurves for a pair of axes: each keyed at the other's
/// frames, and a graph shape set on one carried to the other.
pub(crate) fn heal_and_sync(l: &mut Layer, prop: usize) {
    let axes = crate::keyassist::paired(l, prop);
    if axes.len() <= 1 {
        return;
    }
    let count = PROPERTY_COUNT + l.extra_curves.len();
    let keys_of = |l: &Layer, axis: usize| l.at(axis).map_or_else(Vec::new, |c| c.keys.keys().to_vec());
    for &src in &axes {
        if src >= count {
            continue;
        }
        let from = keys_of(l, src);
        if from.is_empty() {
            continue;
        }
        for &dst in &axes {
            if dst == src || dst >= count {
                continue;
            }
            let Some(curve) = l.at_mut(dst) else { continue };
            if curve.keys.is_empty() {
                continue;
            }
            for sk in &from {
                if !curve.keys.keys().iter().any(|dk| (dk.frame - sk.frame).abs() < 1e-6) {
                    let value = curve.keyed_at(sk.frame);
                    curve.keys.edit(|list| keys::set(list, sk.frame, value));
                }
            }
        }
    }
    let written = |l: &mut Layer, axis: usize, ks: &[Key]| {
        if let Some(curve) = l.at_mut(axis) {
            curve.keys = KeyList::from_keys(ks);
        }
    };
    for &axis in &axes {
        if axis >= count {
            continue;
        }
        let mut ks = keys_of(l, axis);
        for i in 0..ks.len().saturating_sub(1) {
            if ks[i].has_norm_curve {
                ks[i].norm_curve[0] = ks[i].norm_curve[0].clamp(-3.0, 3.0);
                ks[i].norm_curve[1] = ks[i].norm_curve[1].clamp(-3.0, 3.0);
            }
            if ks[i].custom && ks[i].absolute && !ks[i].has_norm_curve {
                let dv = ks[i + 1].value - ks[i].value;
                if dv.abs() > 1.0 && (ks[i].curve[1].abs() > 1e-6 || ks[i].curve[3].abs() > 1e-6) {
                    ks[i].norm_curve = [(ks[i].curve[1] / dv).clamp(-3.0, 3.0), (ks[i].curve[3] / dv).clamp(-3.0, 3.0)];
                    ks[i].has_norm_curve = true;
                }
            }
        }
        written(l, axis, &ks);
    }
    let canonical = best_paired(l, prop);
    let mut order = Vec::new();
    if canonical < count {
        order.push(canonical);
    }
    if prop != canonical && prop < count && axes.contains(&prop) {
        order.push(prop);
    }
    for &axis in &axes {
        if !order.contains(&axis) {
            order.push(axis);
        }
    }
    for &src in &order {
        if src >= count {
            continue;
        }
        let from = keys_of(l, src);
        for i in 0..from.len().saturating_sub(1) {
            let sk = from[i].clone();
            if !sk.custom || !sk.absolute || !sk.has_norm_curve {
                continue;
            }
            if sk.norm_curve[0].abs() <= 1e-6 && sk.norm_curve[1].abs() <= 1e-6 {
                continue;
            }
            for &dst in &axes {
                if dst == src || dst >= count {
                    continue;
                }
                let mut ks = keys_of(l, dst);
                for j in 0..ks.len().saturating_sub(1) {
                    if (ks[j].frame - sk.frame).abs() >= 1e-6 {
                        continue;
                    }
                    let dk = &mut ks[j];
                    let shaped = dk.has_norm_curve && (dk.norm_curve[0].abs() > 1e-6 || dk.norm_curve[1].abs() > 1e-6);
                    if !shaped || src == canonical {
                        dk.ease = sk.ease.clone();
                        dk.custom = sk.custom;
                        dk.absolute = sk.absolute;
                        dk.continuous = sk.continuous;
                        dk.curve[0] = sk.curve[0];
                        dk.curve[2] = sk.curve[2];
                        dk.norm_curve = [sk.norm_curve[0].clamp(-3.0, 3.0), sk.norm_curve[1].clamp(-3.0, 3.0)];
                        dk.has_norm_curve = true;
                    }
                    break;
                }
                written(l, dst, &ks);
            }
        }
    }
    for &axis in &axes {
        if axis >= count {
            continue;
        }
        let mut ks = keys_of(l, axis);
        for i in 0..ks.len().saturating_sub(1) {
            if ks[i].custom && ks[i].absolute && ks[i].has_norm_curve {
                let dv = ks[i + 1].value - ks[i].value;
                ks[i].curve[1] = ks[i].norm_curve[0].clamp(-3.0, 3.0) * dv;
                ks[i].curve[3] = ks[i].norm_curve[1].clamp(-3.0, 3.0) * dv;
            }
        }
        written(l, axis, &ks);
    }
}

fn switched(l: &Layer, key: &str) -> bool {
    l.extra.get(key).is_some_and(|v| v.to_bool(false))
}

/// What a run came to.
#[derive(Default, Debug)]
pub struct Followed {
    pub layers: usize,
    pub keys: usize,
    /// Layers that cannot follow through, left as they are.
    pub skipped: usize,
}

/// followThroughCore: one undo step; a parent goes before its children, so a
/// chain of them whips.
pub fn follow_through_core(s: &mut State, layers: &[usize], how: Settings) -> Followed {
    let mut said = Followed::default();
    let (swings, lags) = (how.moves != 1, how.moves != 0);
    let first = s.scene.play_first().max(0);
    let last = (s.scene.frames - 1).max(0).min(s.scene.play_last());
    let pi = 3.141592653589793;
    let degrees = 180.0 / pi;
    let fps = if s.scene.fps > 0 { f64::from(s.scene.fps) } else { 30.0 };
    let steps = ((240.0 / fps).ceil() as i64).max(1);
    let step = 1.0 / (fps * steps as f64);
    let omega = 2.0 * pi * how.rate.clamp(0.05, 20.0);
    let zeta = how.settle.clamp(0.0, 100.0) / 100.0;
    let throw = how.strength.clamp(0.0, 1000.0) / 100.0;
    let furthest = how.limit.clamp(0.1, 180.0) / degrees;
    let depth = |scene: &Scene, l: &Layer| {
        let mut levels = 0;
        let mut up = l.parent_id.clone();
        while !up.is_empty() && levels < 64 {
            levels += 1;
            up = scene.layers.iter().find(|o| o.id == up).map(|o| o.parent_id.clone()).unwrap_or_default();
        }
        levels
    };
    let mut order: Vec<(i32, usize)> = Vec::new();
    let chosen: BTreeSet<usize> = layers.iter().copied().collect();
    for index in chosen {
        let Some(l) = s.scene.layers.get(index) else { continue };
        let able = l.kind != "camera"
            && l.kind != "light"
            && l.kind != "audio"
            && !l.is_structure()
            && !l.locked
            && !l.three_d
            && l.group_id.is_empty()
            && !switched(l, "autoOrient")
            && !switched(l, "evenSpeed")
            && !(lags && (l.p[0].has_expression() || l.p[1].has_expression()))
            && !(swings && l.p[slot::ROTATION].has_expression());
        if !able {
            said.skipped += 1;
            continue;
        }
        order.push((depth(&s.scene, l), index));
    }
    if order.is_empty() || last <= first {
        return said;
    }
    order.sort_by_key(|e| e.0);
    let mut scene = s.scene.clone();
    let now_frame = s.scene.frame;
    for (_, li) in order {
        let l = scene.layers[li].clone();
        // The frames of the Play Range it is on show at.
        let (mut from, mut to) = (None, 0);
        for f in first..=last {
            let t = f64::from(f) - l.start;
            if t < 0.0 || t >= l.duration {
                continue;
            }
            from.get_or_insert(f);
            to = f;
        }
        let Some(from) = from else { continue };
        if to <= from {
            continue;
        }
        let rest_box = s.renderer_ready().selection_bounds(&scene, li, now_frame);
        let frames = Frames::new(&scene);
        // Where its anchor point is carried, how it is turned in the Main and
        // by its own Rotation: a step at a time, and a step either side.
        let count = i64::from(to - from) * steps + 1;
        let mut carried = Vec::with_capacity(count as usize + 2);
        let mut turned = Vec::with_capacity(count as usize + 2);
        let mut own = Vec::with_capacity(count as usize + 2);
        for k in -1..=count {
            let moment = f64::from(from) + k as f64 / steps as f64;
            let t = moment - l.start;
            let world: Transform = frames.world_transform(li, moment);
            let (ax, ay) = world.map(1.0, 0.0);
            let (ox, oy) = world.map(0.0, 0.0);
            carried.push(world.map(frames.value(li, slot::ANCHOR_X as i32, t), frames.value(li, slot::ANCHOR_Y as i32, t)));
            turned.push((ay - oy).atan2(ax - ox));
            own.push(frames.value(li, slot::ROTATION as i32, t) / degrees);
        }
        for k in 1..turned.len() {
            turned[k] = turned[k - 1] + remainder(turned[k] - turned[k - 1], 2.0 * pi);
        }
        // Which way the weight hangs from the anchor point, and how far.
        let start_t = f64::from(from) - l.start;
        let rest = frames.world_transform(li, f64::from(from));
        let pivot = rest.map(frames.value(li, slot::ANCHOR_X as i32, start_t), frames.value(li, slot::ANCHOR_Y as i32, start_t));
        let mut hang = (0.0, 1.0);
        let mut length = 100.0;
        if rest_box.w > 0.0 && rest_box.h > 0.0 {
            let centre = rest_box.center();
            let middle = rest.map(centre.0, centre.1);
            let to_middle = (middle.0 - pivot.0, middle.1 - pivot.1);
            let low = rest.map(rest_box.x, rest_box.bottom());
            let high = rest.map(rest_box.x, rest_box.y);
            let down = (low.0 - high.0, low.1 - high.1);
            let reach = to_middle.0.hypot(to_middle.1);
            if reach >= 2.0 {
                hang = (to_middle.0 / reach, to_middle.1 / reach);
                length = f64::max(8.0, reach * 4.0 / 3.0);
            } else {
                length = f64::max(16.0, 0.5 * down.0.hypot(down.1));
            }
        }
        // The weight on its spring, a step at a time; noted at each frame.
        let shown = (to - from + 1) as usize;
        let mut swing = vec![0.0; shown];
        let mut behind = vec![(0.0, 0.0); shown];
        let (mut theta, mut spin) = (0.0f64, 0.0f64);
        let (mut lag, mut lag_speed) = ((0.0, 0.0), (0.0, 0.0));
        let rest_turn = if how.hangs { &own } else { &turned };
        let sample = |list: &[f64], k: i64| list[(k + 1) as usize];
        let pull = |list: &[f64], k: i64| (sample(list, k + 1) - 2.0 * sample(list, k) + sample(list, k - 1)) / (step * step);
        let at = |list: &[(f64, f64)], k: i64| list[(k + 1) as usize];
        let pull_point = |k: i64| {
            let (a, b, c) = (at(&carried, k + 1), at(&carried, k), at(&carried, k - 1));
            ((a.0 - 2.0 * b.0 + c.0) / (step * step), (a.1 - 2.0 * b.1 + c.1) / (step * step))
        };
        for k in 0..count {
            if k % steps == 0 {
                swing[(k / steps) as usize] = theta;
                behind[(k / steps) as usize] = lag;
            }
            if k + 1 == count {
                break;
            }
            let carry = pull_point(k);
            let mut pivot_pull = carry;
            if lags {
                let lag_pull = (
                    -throw * carry.0 - omega * omega * lag.0 - 2.0 * zeta * omega * lag_speed.0,
                    -throw * carry.1 - omega * omega * lag.1 - 2.0 * zeta * omega * lag_speed.1,
                );
                lag_speed = (lag_speed.0 + step * lag_pull.0, lag_speed.1 + step * lag_pull.1);
                lag = (lag.0 + step * lag_speed.0, lag.1 + step * lag_speed.1);
                pivot_pull = (carry.0 + lag_pull.0, carry.1 + lag_pull.1);
            }
            if swings {
                // The way it hangs now: turned as what it follows turns it, and by its swing.
                let turn = sample(rest_turn, k) - sample(rest_turn, 0) + theta;
                let along = (hang.0 * turn.cos() - hang.1 * turn.sin(), hang.0 * turn.sin() + hang.1 * turn.cos());
                let swing_pull = -throw * (along.0 * pivot_pull.1 - along.1 * pivot_pull.0) / length
                    - throw * pull(rest_turn, k)
                    - omega * omega * theta
                    - 2.0 * zeta * omega * spin;
                spin += step * swing_pull;
                theta += step * spin;
                if theta.abs() > furthest {
                    // As far as it goes: it stops there.
                    theta = furthest.copysign(theta);
                    spin = 0.0;
                }
            }
        }
        // What each frame shows: the swing over its own Rotation (hanging, with
        // what turns its parent taken back off), the lag, through its parent,
        // over its Position.
        let mut at_frames = Vec::with_capacity(shown);
        let mut turns = Vec::with_capacity(shown);
        let mut places = Vec::with_capacity(shown);
        let mut change = 0.0f64;
        for f in from..=to {
            let j = (f - from) as usize;
            let k = j as i64 * steps;
            let t = f64::from(f) - l.start;
            let (mut turn_to, mut place_to) = (Pose::default(), Pose::default());
            if swings {
                let was = frames.value(li, slot::ROTATION as i32, t);
                let mut now = was + swing[j] * degrees;
                if how.hangs {
                    now -= ((sample(&turned, k) - sample(&own, k)) - (sample(&turned, 0) - sample(&own, 0))) * degrees;
                }
                turn_to.angle = now / degrees;
                change = f64::max(change, (now - was).abs() / 0.05);
            }
            if lags {
                let was_at = frames.local_position(li, t);
                let inverse = frames.parent_transform(li, f64::from(f)).inverted().unwrap_or_else(Transform::identity);
                let moved = inverse.map(behind[j].0, behind[j].1);
                let origin = inverse.map(0.0, 0.0);
                let now_at = (was_at.0 + (moved.0 - origin.0), was_at.1 + (moved.1 - origin.1));
                place_to.x = now_at.0;
                place_to.y = now_at.1;
                change = f64::max(change, (now_at.0 - was_at.0).hypot(now_at.1 - was_at.1) / 0.05);
            }
            at_frames.push(f);
            turns.push(turn_to);
            places.push(place_to);
        }
        drop(frames);
        // Nothing carried it anywhere (less than a twentieth of a pixel or of a
        // degree): it is left as it was.
        if change < 1.0 {
            continue;
        }
        // Its keys before and after the Play Range stay; those within give way.
        let span_from = f64::from(at_frames[0]) - l.start;
        let span_to = f64::from(at_frames[at_frames.len() - 1]) - l.start;
        let target = Arc::make_mut(&mut scene.layers[li]);
        let mut lay = |prop: usize, worth: &[usize], values: &[Pose], part: i32| {
            let start = target.start;
            let keyed = &mut target.p[prop];
            let mut merged: Vec<Key> = keyed.keys.keys().iter().filter(|key| key.frame < span_from - 1e-6 || key.frame > span_to + 1e-6).cloned().collect();
            for &i in worth {
                let value = values[i];
                merged.push(Key {
                    frame: f64::from(at_frames[i]) - start,
                    value: match part {
                        0 => value.x,
                        1 => value.y,
                        _ => value.angle * degrees,
                    },
                    ..Key::default()
                });
            }
            keys::msvc_sort(&mut merged, &|a: &Key, b: &Key| a.frame < b.frame);
            keyed.keys = KeyList::from_keys(&merged);
            worth.len()
        };
        // A key where the motion bends: straight lines between keys stay within
        // half a pixel and a quarter of a degree of every frame.
        if swings {
            said.keys += lay(slot::ROTATION, &frames_worth_keys(&turns, 0.5, 0.25 / degrees), &turns, 2);
        }
        if lags {
            let worth = frames_worth_keys(&places, 0.5, 0.25 / degrees);
            said.keys += lay(slot::POSITION_X, &worth, &places, 0);
            said.keys += lay(slot::POSITION_Y, &worth, &places, 1);
            heal_and_sync(target, slot::POSITION_X);
        }
        said.layers += 1;
    }
    if said.layers > 0 {
        s.history.checkpoint(&s.scene);
        s.scene = scene;
        s.mark();
        s.keys.clear();
    }
    said
}

pub fn follow_through(s: &mut State) {
    if !s.group.is_empty() {
        s.status = "Follow Through works on the Main's own layers: go back up to the Main first.".into();
        return;
    }
    if s.targets().is_empty() {
        s.status = "Select the layers to follow through: hair, a tail, an earring, a ribbon.".into();
        return;
    }
    s.dialogs.follow_through = Some(s.dialogs.follow_through_kept);
}

pub fn show(ctx: &egui::Context, s: &mut State) {
    let Some(mut d) = s.dialogs.follow_through.take() else { return };
    let mut open = true;
    let mut answer = None;
    egui::Window::new("Follow Through").collapsible(false).resizable(false).open(&mut open).show_modal(ctx, |ui| {
        ui.set_max_width(440.0);
        egui::Grid::new("follow through").num_columns(2).show(ui, |ui| {
            const MOVES: [&str; 3] = ["Swings on its anchor point", "Lags behind where it is taken", "Swings and lags"];
            ui.label("Moves");
            egui::ComboBox::from_id_salt("follow through moves").selected_text(MOVES[d.moves.clamp(0, 2) as usize]).show_ui(ui, |ui| {
                for (i, name) in MOVES.iter().enumerate() {
                    ui.selectable_value(&mut d.moves, i as i32, *name);
                }
            });
            ui.end_row();
            ui.label("");
            ui.add_enabled(d.moves != 1, egui::Checkbox::new(&mut d.hangs, "Keeps hanging down the Main, whatever turns its parent"));
            ui.end_row();
            ui.label("Strength");
            ui.add(crate::params::DialogNumber::new(&mut d.strength).range(0.0..=1000.0).fixed_decimals(0).suffix(" %")).on_hover_text("How hard a start, a stop or a turn throws it: 0 does nothing, 200 twice as hard.");
            ui.end_row();
            ui.label("Swings back");
            ui.add(crate::params::DialogNumber::new(&mut d.rate).range(0.05..=20.0).fixed_decimals(2).suffix(" a second"))
                .on_hover_text("How often it swings back and forth when left to itself: a long ribbon slowly, a short earring quickly.");
            ui.end_row();
            ui.label("Settles");
            ui.add(crate::params::DialogNumber::new(&mut d.settle).range(0.0..=100.0).fixed_decimals(0).suffix(" %")).on_hover_text("How soon it comes to rest: 0 swings on and on, 100 settles without swinging past.");
            ui.end_row();
            ui.label("Swings no further than");
            ui.add_enabled(d.moves != 1, crate::params::DialogNumber::new(&mut d.limit).range(0.1..=180.0).fixed_decimals(1).suffix("\u{B0}"));
            ui.end_row();
        });
        ui.label(egui::RichText::new("Each layer is worked out over the Play Range as a weight on a spring: when its parent or its own keys start, stop or turn it, it swings or falls behind, overshoots and settles. Put its anchor point where it hangs from. Its Rotation or Position is keyed where the motion bends, over what its keys already do; a parent goes before its children, so a chain of them whips. Layers in 3D, locked, turned to their path, at Even Speed or with an expression on what would be keyed stay as they are. One undo step takes it all back.").color(egui::Color32::from_rgb(0x8A, 0x8F, 0x9C)));
        if let Some(ok) = crate::modal::ok_cancel_plain(ui, "OK") {
            answer = Some(ok);
        }
    });
    match answer {
        Some(true) => apply(s, d),
        None if open => s.dialogs.follow_through = Some(d),
        _ => {}
    }
}

fn apply(s: &mut State, how: Settings) {
    s.dialogs.follow_through_kept = how;
    let targets = s.targets();
    let done = follow_through_core(s, &targets, how);
    let mut note = if done.layers > 0 {
        let layers = if done.layers == 1 { "1 layer".to_string() } else { format!("{} layers", done.layers) };
        format!("Followed through on {layers} as {} keys (Ctrl+Z takes it back).", done.keys)
    } else {
        "Nothing to follow through: nothing moves the selected layers within the Play Range. Move or turn their parent, or key them, first.".into()
    };
    if done.skipped > 0 {
        note += &format!(" {} stayed as they are (in 3D, locked, turned to their path, at Even Speed, with an expression on what would be keyed, or a camera, light or sound).", done.skipped);
    }
    s.status = note;
}

#[cfg(test)]
mod tests {
    //! The Qt program's own checks of Follow Through (main.cpp's
    //! checkFollowThrough), with its scenes and limits; the strip is a shape
    //! of the picture's size.
    use super::*;
    use wavy_core::edit;
    use wavy_core::project::Wtf8;

    fn scene(turns: bool) -> Vec<Layer> {
        let mut carrier = Layer::default();
        carrier.id = Wtf8::from("ft-carrier");
        carrier.name = Wtf8::from("ft-carrier");
        carrier.kind = Wtf8::from("empty");
        carrier.duration = 120.0;
        carrier.p[0].base = 400.0;
        carrier.p[1].base = 300.0;
        let key = |frame: f64, value: f64| Key { frame, value, ..Key::default() };
        if turns {
            carrier.p[slot::ROTATION].keys = KeyList::from_keys(&[key(0.0, 0.0), key(10.0, 45.0)]);
        } else {
            carrier.p[0].keys = KeyList::from_keys(&[key(0.0, 400.0), key(10.0, 600.0)]);
        }
        let mut strip = Layer::default();
        strip.id = Wtf8::from("ft-strip");
        strip.name = Wtf8::from("ft-strip");
        strip.kind = Wtf8::from("shape");
        strip.shape_kind = Wtf8::from("rect");
        strip.p[slot::SHAPE_WIDTH].base = 20.0;
        strip.p[slot::SHAPE_HEIGHT].base = 200.0;
        strip.stroke_width = 0.0;
        strip.duration = 120.0;
        strip.parent_id = carrier.id.clone();
        strip.p[0].base = if turns { 100.0 } else { 0.0 };
        strip.p[1].base = 0.0;
        strip.p[slot::ANCHOR_X].base = 0.0;
        strip.p[slot::ANCHOR_Y].base = -100.0;
        vec![carrier, strip]
    }

    fn start(layers: Vec<Layer>) -> State {
        let mut s = State::for_tests();
        s.scene.width = 1920;
        s.scene.height = 1080;
        s.scene.fps = 30;
        s.scene.frames = 120;
        s.scene.frame = 0.0;
        s.scene.layers = layers.into_iter().map(Arc::new).collect();
        s
    }

    fn rotation(s: &State, layer: usize, frame: i32) -> f64 {
        Frames::new(&s.scene).value(layer, slot::ROTATION as i32, f64::from(frame) - s.scene.layers[layer].start)
    }

    fn peak(s: &State, layer: usize) -> f64 {
        (0..120).map(|f| rotation(s, layer, f).abs()).fold(0.0, f64::max)
    }

    fn keys(s: &State, layer: usize, p: usize) -> Vec<(f64, f64)> {
        s.scene.layers[layer].p[p].keys.keys().iter().map(|k| (k.frame, k.value)).collect()
    }

    #[test]
    fn follow_through_as_the_cpp_checks_it() {
        let how = Settings::default();
        // Swinging: back as the carrier starts, forward as it stops, settled at the end.
        let mut s = start(scene(false));
        let done = follow_through_core(&mut s, &[1], how);
        assert!(done.layers == 1 && done.skipped == 0, "{done:?}");
        assert!(rotation(&s, 1, 4) > 1.0 && rotation(&s, 1, 13) < -1.0, "{} {}", rotation(&s, 1, 4), rotation(&s, 1, 13));
        assert!(rotation(&s, 1, 119).abs() < 0.5 && peak(&s, 1) <= 60.001, "{} {}", rotation(&s, 1, 119), peak(&s, 1));
        let n = keys(&s, 1, slot::ROTATION).len();
        assert!(keys(&s, 1, 0).is_empty() && keys(&s, 1, 1).is_empty() && n > 4 && n < 100 && done.keys == n, "{n} {done:?}");
        assert_eq!(s.history.steps().0, 1);
        s.undo();
        assert!(keys(&s, 1, slot::ROTATION).is_empty() && s.scene.layers[1].p[slot::ROTATION].base == 0.0);
        // Lagging.
        let mut s = start(scene(false));
        let lagged = follow_through_core(&mut s, &[1], Settings { moves: 1, ..how });
        let across = |s: &State, f: i32| Frames::new(&s.scene).local_position(1, f64::from(f)).0;
        assert!(lagged.layers == 1 && across(&s, 5) < -10.0 && across(&s, 13) > 10.0 && across(&s, 119).abs() < 0.5, "{} {} {}", across(&s, 5), across(&s, 13), across(&s, 119));
        assert!(keys(&s, 1, slot::ROTATION).is_empty() && !keys(&s, 1, 0).is_empty() && keys(&s, 1, 0).len() == keys(&s, 1, 1).len());
        // Hanging keeps down the Main; springing back turns with the carrier.
        let mut s = start(scene(true));
        follow_through_core(&mut s, &[1], Settings { hangs: true, ..how });
        let (hung_end, hung_middle) = (rotation(&s, 1, 119), rotation(&s, 1, 5));
        let mut s = start(scene(true));
        follow_through_core(&mut s, &[1], how);
        let (sprung_end, sprung_start) = (rotation(&s, 1, 119), rotation(&s, 1, 3));
        assert!((hung_end + 45.0).abs() < 1.0 && (hung_middle + 22.5).abs() < 20.0, "{hung_end} {hung_middle}");
        assert!(sprung_end.abs() < 0.5 && sprung_start < -0.5, "{sprung_end} {sprung_start}");
        // Settling at 100 never swings past; turned up, no further than asked.
        let mut s = start(scene(false));
        follow_through_core(&mut s, &[1], Settings { settle: 100.0, ..how });
        let after = (12..120).map(|f| rotation(&s, 1, f)).fold(f64::MIN, f64::max);
        let lowest = (12..120).map(|f| rotation(&s, 1, f)).fold(0.0, f64::min);
        let mut s = start(scene(false));
        follow_through_core(&mut s, &[1], Settings { strength: 500.0, limit: 10.0, ..how });
        let wild = peak(&s, 1);
        assert!(after < 0.05 && lowest < -1.0 && wild <= 10.001 && wild > 9.0, "{after} {lowest} {wild}");
        // A chain: the strip is worked out first whatever order they are given in.
        let chain = || {
            let mut layers = scene(false);
            let mut tip = layers[1].clone();
            tip.id = Wtf8::from("ft-tip");
            tip.name = Wtf8::from("ft-tip");
            tip.parent_id = Wtf8::from("ft-strip");
            tip.p[0].base = 0.0;
            tip.p[1].base = 100.0;
            layers.push(tip);
            layers
        };
        let mut s = start(chain());
        follow_through_core(&mut s, &[2], how);
        let alone = keys(&s, 2, slot::ROTATION);
        let mut s = start(chain());
        let both = follow_through_core(&mut s, &[2, 1], how);
        let after_strip = keys(&s, 2, slot::ROTATION);
        let strip_swung = !keys(&s, 1, slot::ROTATION).is_empty();
        let mut s = start(chain());
        follow_through_core(&mut s, &[1], how);
        follow_through_core(&mut s, &[2], how);
        let by_hand = keys(&s, 2, slot::ROTATION);
        let same = |a: &[(f64, f64)], b: &[(f64, f64)]| a.len() == b.len() && a.iter().zip(b).all(|(x, y)| (x.0 - y.0).abs() < 1e-9 && (x.1 - y.1).abs() < 1e-9);
        assert!(both.layers == 2 && strip_swung && !alone.is_empty() && !after_strip.is_empty() && !same(&alone, &after_strip) && same(&after_strip, &by_hand));
        // What cannot follow through stays; what nothing moves is left alone.
        let mut layers = scene(false);
        let mut deep = layers[1].clone();
        deep.id = Wtf8::from("ft-deep");
        deep.three_d = true;
        let mut scripted = layers[1].clone();
        scripted.id = Wtf8::from("ft-scripted");
        edit::set_expression_text(&mut scripted.p[slot::ROTATION], "value + 10");
        let mut still = layers[1].clone();
        still.id = Wtf8::from("ft-still");
        still.parent_id = Wtf8::new();
        still.p[0].base = 900.0;
        still.p[1].base = 500.0;
        layers.extend([deep, scripted, still]);
        let mut s = start(layers);
        let odd = follow_through_core(&mut s, &[2, 3, 4], how);
        assert!(odd.layers == 0 && odd.keys == 0 && odd.skipped == 2 && s.history.steps().0 == 0, "{odd:?}");
        for i in 2..5 {
            assert!(keys(&s, i, slot::ROTATION).is_empty());
        }
    }
}
