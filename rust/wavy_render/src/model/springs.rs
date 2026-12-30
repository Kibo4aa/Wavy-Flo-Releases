//! A VRM avatar's springs (hair, clothes): swung as its body has moved up to
//! now, step by step from a while before, worked in stretches kept and blended
//! one into the next (as Sway's Physics is), with the wind where it blows.

use std::collections::hash_map::DefaultHasher;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::sync::{Arc, LazyLock, Mutex, PoisonError};

use wavy_core::project::frame::Frames;
use wavy_core::project::Layer;
use wavy_core::sway::noise::{fbm1, hash32, noise1};

use super::math::{v3, Mat4, Quat, V3};
use super::pose::{self, BoneDriver, Idle};
use super::{motion, rig as tree, setting, Clip, Mesh, Node, Rig};

/// Where the springs' tips are, now and a step before, in the file's axes.
#[derive(Clone, Default)]
struct State {
    tips: Vec<V3>,
    before: Vec<V3>,
}

/// The wind on a model's springs, as Sway's Physics feels it: gusts that come
/// and go, a sideways flutter and a quicker one at the tips, the tips moved
/// most. A push a second, as their gravity is, in the file's axes.
#[derive(Default)]
struct Wind {
    /// At full strength: Wind 100 pushes as a gravity of 2.
    push: f32,
    way: V3,
    side: V3,
    gusts: f64,
    turbulence: f64,
    steady: f64,
    speed: f64,
    delay: f64,
    seed: u32,
}

fn wind_of(l: &Layer, rig: &Rig) -> Wind {
    let strength = setting(l, "wind").clamp(0.0, 100.0);
    if !(strength > 0.0) {
        return Wind::default();
    }
    // In the layer x runs right and y down; the file's axes are turned from it
    // as the model is. Sideways is a quarter turn on, in the layer.
    let towards = setting(l, "windDirection").to_radians();
    let (s, c) = (towards.sin() as f32, towards.cos() as f32);
    let percent = |name: &str| setting(l, name).clamp(0.0, 100.0) / 100.0;
    Wind {
        push: (strength / 50.0) as f32,
        way: if rig.turned_round { v3(-c, -s, 0.0) } else { v3(c, -s, 0.0) },
        side: if rig.turned_round { v3(s, -c, 0.0) } else { v3(-s, -c, 0.0) },
        gusts: percent("gusts"),
        turbulence: percent("turbulence"),
        steady: percent("steady"),
        speed: setting(l, "gustSpeed").clamp(0.02, 10.0),
        delay: setting(l, "windDelay").clamp(-60.0, 60.0),
        seed: setting(l, "windSeed").round().clamp(0.0, 99999.0) as u32,
    }
}

/// The wind on every joint `seconds` into the layer. False when none blows.
fn wind_on(rig: &Rig, w: &Wind, seconds: f64, out: &mut Vec<V3>) -> bool {
    if !(w.push > 0.0) {
        return false;
    }
    out.clear();
    out.extend(rig.spring_joints.iter().map(|joint| {
        let u = f64::from(joint.along);
        // Each spring flutters on its own.
        let own = hash32((joint.spring as u32).wrapping_mul(0x9E37_79B9).wrapping_add(0x51));
        // A gust reaches a tip a little after its root.
        let tw = (seconds - w.delay - u * 0.25) * w.speed;
        let g = (0.5 + 0.5 * fbm1(tw, w.seed, 0)).clamp(0.0, 1.0);
        let gust = g.powf(1.0 + 2.5 * w.gusts) * (1.0 + 1.5 * w.gusts);
        let along = w.steady + (1.0 - w.steady) * gust;
        let side = w.turbulence * (0.5 * fbm1(tw * 2.0 + 31.0, w.seed ^ 0xA5A5_A5A5, 0) + 0.5 * fbm1(tw * 2.0 + 77.0, own ^ 0x5EED_5EED, 0));
        let flutter = w.turbulence * 0.35 * u * noise1((seconds - u * 0.12) * 6.0, own ^ 0x9E37u32.wrapping_add(joint.place as u32), 0);
        (w.way * along as f32 + w.side * (side + flutter) as f32) * (w.push * (0.3 + 0.7 * u) as f32)
    }));
    true
}

/// The springs `dt` seconds on (0: only placed where they are; below 0: set
/// where they stand), the body as `now` and `own` have it, its colliders where
/// `body` puts them: `world` becomes every node's place with them.
#[allow(clippy::too_many_arguments)]
fn swing(
    rig: &Rig,
    now: &[Node],
    own: &[Mat4],
    body: &[Mat4],
    dt: f32,
    state: &mut State,
    world: &mut Vec<Mat4>,
    only: Option<&[bool]>,
    wind: Option<&[V3]>,
) {
    world.clear();
    world.resize(now.len(), Mat4::IDENTITY);
    for &i in &rig.order {
        let i = i as usize;
        if only.is_some_and(|o| !o.get(i).copied().unwrap_or(false)) {
            continue;
        }
        let n = &now[i];
        let above = if n.parent >= 0 { world[n.parent as usize] } else { Mat4::IDENTITY };
        let j = rig.spring_of.get(i).copied().unwrap_or(-1);
        if j < 0 || j as usize >= state.tips.len() {
            world[i] = above.mul(&own[i]);
            continue;
        }
        let j = j as usize;
        let joint = &rig.spring_joints[j];
        let placed = above.mul(&Mat4::translation(n.translation));
        let at = placed.map(V3::ZERO);
        // How it stands, carried by what it hangs on; the way its tip points so.
        let standing = tree::world_turn(&above) * rig.nodes[i].rotation;
        let axis = joint.tail_at.normalized();
        let rest_way = standing.rotate(axis);
        let kept_long = |v: V3| {
            let d = v - at;
            let l = d.length();
            if l > 1e-9 && l.is_finite() {
                at + d * (joint.length / l)
            } else {
                at + rest_way * joint.length
            }
        };
        if dt < 0.0 {
            state.tips[j] = at + rest_way * joint.length;
            state.before[j] = state.tips[j];
        } else if dt > 0.0 {
            // Carried on as it was going, less its drag; back toward how it
            // stands; down by its gravity; its length kept.
            let tip = state.tips[j];
            let mut next = tip + (tip - state.before[j]) * (1.0 - joint.drag) + rest_way * (joint.stiffness * dt)
                + joint.gravity_dir * (joint.gravity * dt);
            if let Some(push) = wind.and_then(|w| w.get(j)) {
                next += *push * dt;
            }
            next = kept_long(next);
            let column = |m: &Mat4| v3(m.m[0][0], m.m[1][0], m.m[2][0]).length();
            let scale = column(&placed);
            for &c in &rig.springs[joint.spring as usize].colliders {
                let collider = &rig.colliders[c as usize];
                let Some(on) = usize::try_from(collider.node).ok().and_then(|n| body.get(n)) else { continue };
                let middle = on.map(collider.offset);
                let mut nearest = middle;
                if collider.capsule {
                    let along = on.map(collider.tail) - middle;
                    let span = along.dot(along);
                    if span > 1e-12 {
                        nearest = middle + along * ((next - middle).dot(along) / span).clamp(0.0, 1.0);
                    }
                }
                let reach = collider.radius * column(on) + joint.hit_radius * scale;
                let away = next - nearest;
                let distance = away.length();
                if distance < reach && distance > 1e-9 {
                    next = kept_long(nearest + away * (reach / distance));
                }
            }
            state.before[j] = tip;
            state.tips[j] = next;
        }
        // Turned so that its tip points where its tail is.
        let mut turn = rig.nodes[i].rotation;
        let toward = standing.conjugated().rotate(state.tips[j] - at);
        if toward.length_squared() > 1e-18 && axis.length_squared() > 0.0 {
            turn = turn * Quat::rotation_to(axis, toward.normalized());
        }
        world[i] = above.mul(&Mat4::trs(n.translation, turn, n.scale));
    }
}

/// How long a disturbance takes to die away in the slowest of a model's
/// springs (seconds), at `dt` a step. Very long for one that never settles.
fn settle_seconds(rig: &Rig, dt: f64) -> f64 {
    let mut worst: f64 = 0.0;
    for joint in &rig.spring_joints {
        let d = f64::from(joint.drag).clamp(0.0, 1.0);
        let k = (f64::from(joint.stiffness) + f64::from(joint.gravity)) * dt / f64::from(joint.length).max(1e-4);
        // A turn away from where it hangs, step by step: a' = a + (a - before)
        // (1 - d) - k a. Its two roots' sizes say how fast it dies away.
        let b = 2.0 - d - k;
        let disc = b * b - 4.0 * (1.0 - d);
        let size = if disc < 0.0 { (1.0 - d).sqrt() } else { (b + disc.sqrt()).abs().max((b - disc.sqrt()).abs()) / 2.0 };
        if !(size < 1.0 - 1e-9) {
            return 1e9;
        }
        worst = worst.max(12.0 / -size.max(1e-12).ln());
    }
    worst * dt
}

/// A stretch of the springs, run from rest a while before it starts: every
/// 30th step from there kept, as far as worked out, and the latest.
struct Block {
    index: i64,
    first: i64,
    kept: Vec<State>,
    last: State,
    last_step: i64,
    used: u64,
}

const KEPT_EVERY: i64 = 30;
const BLOCKS_KEPT: usize = 6;

/// A model layer's springs as worked out so far, and the places last shown.
#[derive(Default)]
struct Track {
    signature: u64,
    /// In steps.
    stretch: i64,
    lead: i64,
    blend: i64,
    blocks: Vec<Block>,
    clock: u64,
    shown_signature: u64,
    shown_at: f64,
    shown_worlds: Vec<Mat4>,
}

type Tracks = HashMap<String, (u64, Arc<Mutex<Track>>)>;
static TRACKS: LazyLock<Mutex<(Tracks, u64)>> = LazyLock::new(|| Mutex::new((HashMap::new(), 0)));

/// Every layer's springs let go.
pub fn forget() {
    TRACKS.lock().unwrap_or_else(PoisonError::into_inner).0.clear();
}

fn hash_drivers(f: &Frames, li: usize, drivers: &[BoneDriver], h: &mut DefaultHasher) {
    let l = &f.scene.layers[li];
    for driver in drivers {
        (driver.bone, driver.axis).hash(h);
        let Some(p) = l.at(driver.curve) else { continue };
        p.base.to_bits().hash(h);
        p.expression.text().hash(h);
        p.expression_on.hash(h);
        format!("{:?}", p.keys.keys()).hash(h);
    }
}

/// What a run of steps works with.
struct Swinger<'a, 'f> {
    f: &'a Frames<'f>,
    li: usize,
    rig: &'a Rig,
    played: Option<&'a Clip>,
    wind: Wind,
    idle: Idle,
    per_frame: i64,
    per_second: i64,
    dt: f32,
    step_drivers: Vec<BoneDriver>,
    now: Vec<Node>,
    own: Vec<Mat4>,
    body: Vec<Mat4>,
    between: Vec<Mat4>,
    blowing: Vec<V3>,
}

impl Swinger<'_, '_> {
    /// The body at a moment (frames): every node's own matrix and its place,
    /// `only` those it marks.
    fn body_at(&mut self, at: f64, drivers: &[BoneDriver], only: bool, more: Option<&[Quat]>) {
        let bones = self.rig.bones.len();
        let mut turns = pose::turns_from(self.f, self.li, drivers, bones, at);
        pose::add_idle_turns(&self.idle, at, bones, &mut turns);
        if let Some(more) = more.filter(|m| !m.is_empty()) {
            if turns.is_empty() {
                turns = vec![Quat::IDENTITY; bones];
            }
            for (turn, extra) in turns.iter_mut().zip(more) {
                *turn = *extra * *turn;
            }
        }
        let l = &self.f.scene.layers[self.li];
        let seconds = self.played.map_or(0.0, |c| pose::played_seconds(l, c, at, self.f.scene.fps.clamp(1, 1000)));
        let only = only.then_some(self.rig.spring_needs.as_slice());
        tree::locals(self.rig, self.played, seconds, (!turns.is_empty()).then_some(&turns), &mut self.now, &mut self.own, only);
        tree::compose_worlds(self.rig, &self.now, &self.own, &mut self.body, only);
    }

    /// From rest at `step`: where they stand, the body as it is then.
    fn start_at(&mut self, step: i64) -> State {
        let drivers = self.step_drivers.clone();
        self.body_at(step as f64 / self.per_frame as f64, &drivers, true, None);
        let joints = self.rig.spring_joints.len();
        let mut state = State { tips: vec![V3::ZERO; joints], before: vec![V3::ZERO; joints] };
        swing(self.rig, &self.now, &self.own, &self.body, -1.0, &mut state, &mut self.between, Some(&self.rig.spring_needs), None);
        state
    }

    /// From `step` to the one after it, in the wind as it blows then.
    fn run(&mut self, step: i64, state: &mut State) {
        let drivers = std::mem::take(&mut self.step_drivers);
        self.body_at((step + 1) as f64 / self.per_frame as f64, &drivers, true, None);
        self.step_drivers = drivers;
        let blows = wind_on(self.rig, &self.wind, (step + 1) as f64 / self.per_second as f64, &mut self.blowing);
        swing(
            self.rig,
            &self.now,
            &self.own,
            &self.body,
            self.dt,
            state,
            &mut self.between,
            Some(&self.rig.spring_needs),
            blows.then_some(&self.blowing),
        );
    }
}

impl Track {
    fn block(&mut self, index: i64, s: &mut Swinger) -> usize {
        self.clock += 1;
        if let Some(at) = self.blocks.iter().position(|b| b.index == index) {
            self.blocks[at].used = self.clock;
            return at;
        }
        if self.blocks.len() >= BLOCKS_KEPT {
            if let Some(oldest) = (0..self.blocks.len()).min_by_key(|&i| self.blocks[i].used) {
                self.blocks.remove(oldest);
            }
        }
        let first = index * self.stretch - self.lead;
        let start = s.start_at(first);
        self.blocks.push(Block { index, first, kept: vec![start], last: State::default(), last_step: i64::MIN / 2, used: self.clock });
        self.blocks.len() - 1
    }

    /// The springs at step `at` of a stretch, and a step on: from the latest
    /// worked out at or before it, every 30th step kept on the way.
    fn steps_at(&mut self, block: usize, at: i64, s: &mut Swinger) -> (State, State) {
        let b = &mut self.blocks[block];
        let to = at.max(b.first);
        let i = (((to - b.first) / KEPT_EVERY) as usize).min(b.kept.len() - 1);
        let mut reached = b.first + i as i64 * KEPT_EVERY;
        let mut here = if b.last_step >= reached && b.last_step <= to {
            reached = b.last_step;
            b.last.clone()
        } else {
            b.kept[i].clone()
        };
        while reached < to {
            s.run(reached, &mut here);
            let into = reached + 1 - b.first;
            if into % KEPT_EVERY == 0 && into / KEPT_EVERY == b.kept.len() as i64 {
                b.kept.push(here.clone());
            }
            reached += 1;
        }
        b.last = here.clone();
        b.last_step = to;
        let mut on = here.clone();
        s.run(to, &mut on);
        (here, on)
    }
}

fn mix(a: &State, b: &State, by: f64) -> State {
    let tips: Vec<V3> = a.tips.iter().zip(&b.tips).map(|(&x, &y)| x * (1.0 - by) as f32 + y * by as f32).collect();
    State { before: tips.clone(), tips }
}

/// Every node's place with the springs swung at the layer's frame `t`, the
/// bones `more` turns turned on top; None when it has no springs on.
pub fn worlds(f: &Frames, li: usize, mesh: &Mesh, t: f64, more: Option<&[Quat]>) -> Option<Vec<Mat4>> {
    let l = &f.scene.layers[li];
    let rig = &mesh.rig;
    if rig.spring_joints.is_empty()
        || rig.spring_of.len() != rig.nodes.len()
        || rig.spring_needs.len() != rig.nodes.len()
        || setting(l, "springs") < 0.5
        || !t.is_finite()
    {
        return None;
    }
    let fps = f.scene.fps.clamp(1, 1000);
    // At least 60 steps a second, a whole number of them a frame.
    let per_frame = ((60.0 / f64::from(fps) - 1e-9).ceil() as i64).max(1);
    let per_second = i64::from(fps) * per_frame;
    let dt = (1.0 / per_second as f64) as f32;
    // Between two steps (motion blur's moments): as far between as the moment.
    let steps = t.clamp(-1e6, 1e6) * per_frame as f64;
    let k = steps.floor() as i64;
    let part = (steps - k as f64).clamp(0.0, 1.0);
    let playing = motion::playing(l, mesh);
    let played = playing.clip();
    // The pose controls: those on bones above no spring and no collider are
    // not needed until the end.
    let drivers = pose::bone_drivers(l, rig);
    let (step_drivers, other_drivers): (Vec<BoneDriver>, Vec<BoneDriver>) = drivers.iter().copied().partition(|d| {
        let node = rig.bones[d.bone].node;
        node >= 0 && rig.spring_needs.get(node as usize).copied().unwrap_or(false)
    });
    // What the springs follow.
    let mut h = DefaultHasher::new();
    (mesh as *const Mesh as usize, rig.nodes.len(), rig.spring_joints.len(), fps, playing.serial).hash(&mut h);
    for name in [
        "animation", "animationSpeed", "animationStart", "animationLoop", "wind", "windDirection", "gusts", "turbulence", "gustSpeed",
        "steady", "windSeed", "windDelay", "breathing", "breathRate", "idleSway", "idleSeed",
    ] {
        setting(l, name).to_bits().hash(&mut h);
    }
    hash_drivers(f, li, &step_drivers, &mut h);
    let step_signature = h.finish();
    hash_drivers(f, li, &other_drivers, &mut h);
    if let Some(more) = more.filter(|m| !m.is_empty()) {
        for q in more {
            [q.w, q.x, q.y, q.z].map(f32::to_bits).hash(&mut h);
        }
    }
    let shown_signature = h.finish();
    let track = {
        let mut held = TRACKS.lock().unwrap_or_else(PoisonError::into_inner);
        held.1 += 1;
        let clock = held.1;
        let tracks = &mut held.0;
        let key = format!("{}|{}", l.id.to_str(), l.path.to_str());
        if !tracks.contains_key(&key) && tracks.len() >= 32 {
            if let Some(oldest) = tracks.iter().min_by_key(|(_, v)| v.0).map(|(k, _)| k.clone()) {
                tracks.remove(&oldest);
            }
        }
        let entry = tracks.entry(key).or_insert_with(|| (clock, Arc::new(Mutex::new(Track { stretch: 1, lead: 1, blend: 1, ..Track::default() }))));
        entry.0 = clock;
        entry.1.clone()
    };
    let mut track = track.lock().unwrap_or_else(PoisonError::into_inner);
    if track.signature != step_signature {
        // Cut into stretches of 4 seconds, each run from rest long enough
        // before it for where it started to have died away (2 to 30 s), its
        // last second blended into the next.
        track.signature = step_signature;
        track.blocks.clear();
        track.shown_worlds.clear();
        let settle = settle_seconds(rig, f64::from(dt));
        track.stretch = 4 * per_second;
        track.lead = ((settle.clamp(2.0, 30.0) * per_second as f64).round() as i64).max(1);
        track.blend = per_second.min(track.lead / 2).max(1);
    }
    if track.shown_signature == shown_signature && track.shown_at == t && track.shown_worlds.len() == rig.nodes.len() {
        return Some(track.shown_worlds.clone());
    }
    let mut s = Swinger {
        f,
        li,
        rig,
        played,
        wind: wind_of(l, rig),
        idle: pose::idle_of(l, rig, fps),
        per_frame,
        per_second,
        dt,
        step_drivers,
        now: Vec::new(),
        own: Vec::new(),
        body: Vec::new(),
        between: Vec::new(),
        blowing: Vec::new(),
    };
    let index = k.div_euclid(track.stretch);
    let block = track.block(index, &mut s);
    let (here, on) = track.steps_at(block, k, &mut s);
    let mut shown = mix(&here, &on, part);
    // The last second of a stretch blends into the next, which has been running
    // since a while before it: no jump where one hands over.
    let next = (index + 1) * track.stretch;
    if k >= next - track.blend {
        let block = track.block(index + 1, &mut s);
        let (here, on) = track.steps_at(block, k, &mut s);
        let after = mix(&here, &on, part);
        let w = ((steps - (next - track.blend) as f64) / track.blend as f64).clamp(0.0, 1.0);
        shown = mix(&shown, &after, w * w * (3.0 - 2.0 * w));
    }
    // Every node placed, the springs where they are, the bones `more` turns
    // turned on top.
    s.body_at(t, &drivers, false, more);
    let mut worlds = Vec::new();
    swing(rig, &s.now, &s.own, &s.body, 0.0, &mut shown, &mut worlds, None, None);
    track.shown_signature = shown_signature;
    track.shown_at = t;
    track.shown_worlds = worlds.clone();
    Some(worlds)
}
