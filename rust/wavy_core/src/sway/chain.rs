//! Sway's Physics style: a strand as a chain of joints, root first, whose
//! joints are simulated -- the physics chains of Wavy-Puppet, brought into
//! Wavy-Flo (plugins/sway/chain.cpp).
//!
//! The root is carried by whatever carries the strand: the pins that hold it
//! (posed or not) and the rocking that Distance and Speed give it. Every other
//! joint is pulled back towards where the drawn shape puts it beside the joint
//! before it, by an angular spring (Stiffness), so a bend runs from root to
//! tip and the tip whips and settles (Bounce). Air drag makes it lag (Drag),
//! the tip is softer than the root (Softer Tip), and the Wind pushes every
//! joint, with gusts that come and go, a sideways flutter and a quicker one at
//! the tips.
//!
//! A simulation carries its state from one moment to the next, while Sway is
//! asked for any moment first, on any thread, and must give it the same every
//! time. So every moment is worked out on one grid of steps from fixed starting
//! points, and what has been worked out is kept: a moment comes out of the same
//! arithmetic however it was reached.
//!   - Without a loop the time is cut into stretches of a few seconds. Each is
//!     run from rest a while before it starts, long enough for where it started
//!     to have died away, and its last second is blended into the next one.
//!   - With a loop (and a root whose poses do not change) one round is run,
//!     after enough rounds before it to settle, and repeats.

use std::sync::Mutex;

use super::noise::{fbm1, noise1};
use super::vec::{clampd, length, lerp, perp, rotate, rotate_cs, wrap_angle, Vec2, PI};
use super::{clamp, larger};

/// The share of the whole drawn shape each joint is pulled to (keeps long
/// chains from drifting).
const GLOBAL_BLEND: f64 = 0.12;
/// Steps between the states kept.
const EVERY: i64 = 16;
/// Stretches kept for each chain.
const BLOCKS_KEPT: usize = 8;

/// How a strand moves under Physics; laid out as wavy_core.h's WavySwayPhysics.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct Physics {
    /// 0..100: how firmly it springs back to its drawn shape.
    pub stiffness: f64,
    /// 0..100: how much it overshoots before it settles.
    pub bounce: f64,
    /// 0..100: air drag, lag behind the root.
    pub drag: f64,
    /// 0..100: the tip softer than the root, so it whips.
    pub tip: f64,
    /// 0..100: lets segments stretch a little (jelly, ribbons).
    pub stretch: f64,
    /// 0..300 %: how much the wind moves it.
    pub wind_response: f64,
}

impl Default for Physics {
    fn default() -> Physics {
        Physics { stiffness: 45.0, bounce: 55.0, drag: 30.0, tip: 50.0, stretch: 0.0, wind_response: 100.0 }
    }
}

/// The wind blowing through the picture. Only Physics feels it.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct Wind {
    /// 0..100.
    pub strength: f64,
    /// Degrees in the picture: 0 blows to the right, 90 down.
    pub direction: f64,
    /// 0..100: an even breeze .. calm moments and sudden gusts.
    pub gusts: f64,
    /// 0..100: sideways flutter, strongest at the tips.
    pub turbulence: f64,
    /// How quickly gusts come and go, a second.
    pub speed: f64,
    /// 0..100 %: the share that blows all the time.
    pub steady: f64,
    /// Which gusts: the same on several layers blows through them together.
    pub seed: u32,
    pub reserved: u32,
    /// Seconds: the gusts reach this layer this much later.
    pub delay: f64,
}

impl Default for Wind {
    fn default() -> Wind {
        Wind { strength: 20.0, direction: 0.0, gusts: 50.0, turbulence: 35.0, speed: 0.6, steady: 30.0, seed: 7, reserved: 0, delay: 0.0 }
    }
}

/// Where a chain's root is at a moment, and how far it is turned from where it
/// was drawn (radians).
pub type ChainDrive = Box<dyn Fn(f64) -> (Vec2, f64) + Send + Sync>;
/// Which joints are held at a moment, and where: `held[k]` for joint k (> 0;
/// both lists as long as the chain, the root's entry unused). A held joint is
/// where it is held, and the chain is worked out around it -- here a pin posed
/// with the Pin tool.
pub type ChainHold = Box<dyn Fn(f64, &mut [bool], &mut [Vec2]) + Send + Sync>;

pub struct ChainSetup {
    /// The joints as drawn, root first.
    pub rest: Vec<Vec2>,
    pub physics: Physics,
    pub wind: Wind,
    /// This chain's own randomness: its flutter.
    pub seed: u32,
    /// Seconds; above 0 the wind repeats exactly that often.
    pub loop_seconds: f64,
}

/// With a loop, a frequency rounded so a whole number of cycles fits it; and
/// the noise's lattice wraps after as many cells.
fn loop_freq(f: f64, period: f64) -> (f64, i64) {
    if period > 0.0 {
        let n = larger(1.0, (f * period).round());
        (n / period, n as i64)
    } else {
        (f, 0)
    }
}

fn floor_div(a: i64, b: i64) -> i64 {
    let q = a / b;
    if a % b != 0 && ((a < 0) != (b < 0)) {
        q - 1
    } else {
        q
    }
}

/// The simulation itself.
#[derive(Default)]
pub struct ChainSim {
    pub x: Vec<Vec2>,
    pub v: Vec<Vec2>,
    seed: u32,
    wind_seed: u32,
    physics: Physics,
    wind: Wind,
    rest_vec: Vec<Vec2>,
    rest_rel: Vec<Vec2>,
    old: Vec<Vec2>,
    len: Vec<f64>,
    rest_ang: Vec<f64>,
    kappa: Vec<f64>,
    cs: Vec<f64>,
    dev: Vec<f64>,
    held: Vec<bool>,
    held_at: Vec<Vec2>,
    any_held: bool,
    c_air: f64,
    stretch_k: f64,
    wind_f: f64,
    flutter_f: f64,
    wind_cells: i64,
    flutter_cells: i64,
    wind_scale: f64,
    turb: f64,
    gust: f64,
    steady: f64,
    wind_dir: Vec2,
}

impl ChainSim {
    pub fn setup(&mut self, s: &ChainSetup) {
        self.physics = s.physics;
        self.wind = s.wind;
        self.seed = if s.seed != 0 { s.seed } else { 1 };
        self.wind_seed = if s.wind.seed != 0 { s.wind.seed } else { 7 };
        let period = if s.loop_seconds > 0.0 { s.loop_seconds } else { 0.0 };
        let rest = &s.rest;
        let n = rest.len();
        self.rest_vec = vec![Vec2::default(); n];
        self.rest_rel = vec![Vec2::default(); n];
        self.len = vec![0.0; n];
        self.rest_ang = vec![0.0; n];
        self.kappa = vec![0.0; n];
        self.cs = vec![0.0; n];
        self.dev = vec![0.0; n];
        self.held = vec![false; n];
        self.held_at = vec![Vec2::default(); n];
        self.any_held = false;
        self.x = rest.clone();
        self.v = vec![Vec2::default(); n];

        let mut total = 0.0;
        for k in 1..n {
            self.rest_vec[k] = rest[k] - rest[k - 1];
            self.len[k] = length(self.rest_vec[k]);
            self.rest_ang[k] = self.rest_vec[k].y.atan2(self.rest_vec[k].x);
            self.rest_rel[k] = rest[k] - rest[0];
            total += self.len[k];
        }
        let m = if n > 1 { n - 1 } else { 1 };
        let stiff = clampd(self.physics.stiffness, 0.0, 100.0) / 100.0;
        let freq = 0.15 + 3.85 * stiff.powf(1.6);
        let omega = 2.0 * PI * freq;
        let zeta = 0.03 + 0.9 * (1.0 - clampd(self.physics.bounce, 0.0, 100.0) / 100.0).powf(1.5);
        let loose = clampd(self.physics.tip, 0.0, 100.0) / 100.0;
        for k in 1..n {
            let u = k as f64 / m as f64;
            let kap = omega * omega * (1.0 - 0.8 * loose * u.powf(1.3));
            self.kappa[k] = kap;
            self.cs[k] = 2.0 * zeta * kap.sqrt();
        }
        self.c_air = clampd(self.physics.drag, 0.0, 100.0) / 100.0 * 6.0;
        self.stretch_k = clampd(self.physics.stretch, 0.0, 100.0) / 100.0 * 0.6;

        (self.wind_f, self.wind_cells) = loop_freq(larger(0.02, self.wind.speed), period);
        (self.flutter_f, self.flutter_cells) = loop_freq(6.0, period);

        // The wind as an acceleration that grows with the length of the
        // segments, so a picture twice the size sways the same.
        let seg_avg = total / m as f64;
        let k_ref = (2.0 * PI * 1.2f64).powf(2.0);
        self.wind_scale = clampd(self.wind.strength, 0.0, 100.0) / 100.0 * clampd(self.physics.wind_response, 0.0, 300.0) / 100.0 * seg_avg * k_ref * 0.3;
        self.turb = clampd(self.wind.turbulence, 0.0, 100.0) / 100.0;
        self.gust = clampd(self.wind.gusts, 0.0, 100.0) / 100.0;
        self.steady = clampd(self.wind.steady, 0.0, 100.0) / 100.0;
        let a = self.wind.direction * PI / 180.0;
        self.wind_dir = Vec2::new(a.cos(), a.sin());
    }

    fn wind_at(&self, k: usize, t: f64) -> Vec2 {
        if self.wind_scale <= 0.0 {
            return Vec2::default();
        }
        let n = self.x.len();
        let u = if n > 1 { k as f64 / (n - 1) as f64 } else { 1.0 };
        // A gust reaches the tip a little after the root, and this layer
        // `delay` after the wind's own time.
        let tw = (t - self.wind.delay - u * 0.25) * self.wind_f;
        let g = clampd(0.5 + 0.5 * fbm1(tw, self.wind_seed, self.wind_cells), 0.0, 1.0);
        let gust = g.powf(1.0 + 2.5 * self.gust) * (1.0 + 1.5 * self.gust);
        let along = self.steady + (1.0 - self.steady) * gust;
        let side = self.turb
            * (0.5 * fbm1(tw * 2.0 + 31.0, self.wind_seed ^ 0xA5A5A5A5, self.wind_cells.wrapping_mul(2))
                + 0.5 * fbm1(tw * 2.0 + 77.0, self.seed ^ 0x5EED5EED, self.wind_cells.wrapping_mul(2)));
        let flutter = self.turb * 0.35 * u * noise1((t - u * 0.12) * self.flutter_f, self.seed ^ (0x9E37u32.wrapping_add(k as u32)), self.flutter_cells);
        (self.wind_dir * along + perp(self.wind_dir) * (side + flutter)) * (self.wind_scale * (0.3 + 0.7 * u))
    }

    /// The drawn shape at the root, turned, at rest.
    pub fn reset(&mut self, root: Vec2, turn: f64) {
        let n = self.x.len();
        if n == 0 {
            return;
        }
        let (c, s) = (turn.cos(), turn.sin());
        self.x[0] = root;
        self.v[0] = Vec2::default();
        for k in 1..n {
            self.x[k] = root + rotate_cs(self.rest_rel[k], c, s);
            self.v[k] = Vec2::default();
        }
    }

    /// The joints held from now on (see ChainHold), until held again.
    pub fn hold(&mut self, held: &[bool], at: &[Vec2]) {
        self.any_held = false;
        for k in 0..self.held.len() {
            self.held[k] = k > 0 && k < held.len() && k < at.len() && held[k] && at[k].x.is_finite() && at[k].y.is_finite();
            self.held_at[k] = if self.held[k] { at[k] } else { Vec2::default() };
            self.any_held = self.any_held || self.held[k];
        }
    }

    /// The held joints put where they are held, the others brought as near
    /// their lengths as they go: after `reset`, so a chain starts as it is held.
    pub fn place_held(&mut self) {
        if !self.any_held {
            return;
        }
        for k in 1..self.x.len() {
            if self.held[k] {
                self.x[k] = self.held_at[k];
            }
        }
        self.relax();
    }

    /// Wavy-Puppet's: each segment pulled back to its length a few times over,
    /// a held joint (and the root) never moving, a free one taking all of the
    /// pull when its neighbour cannot.
    fn relax(&mut self) {
        let n = self.x.len();
        for _ in 0..12 {
            for k in 1..n {
                let wa = if k - 1 == 0 || self.held[k - 1] { 0.0 } else { 1.0 };
                let wb = if self.held[k] { 0.0 } else { 1.0 };
                if wa + wb == 0.0 {
                    continue;
                }
                let d = self.x[k] - self.x[k - 1];
                let l = length(d);
                if l < 1e-9 {
                    continue;
                }
                let corr = d * ((l - self.len[k]) / l / (wa + wb));
                self.x[k - 1] += corr * wa;
                self.x[k] -= corr * wb;
            }
        }
    }

    /// Seconds for a disturbance to die away.
    pub fn settle_seconds(&self) -> f64 {
        let mut worst = 0.0;
        for k in 1..self.cs.len() {
            let rate = 0.5 * self.cs[k] + 0.5 * self.c_air;
            if rate > 1e-6 {
                worst = larger(worst, 1.0 / rate);
            }
        }
        12.0 * worst
    }

    /// From t to t + h; root and turn are where the root is at t + h.
    pub fn step(&mut self, t: f64, h: f64, root: Vec2, turn: f64) {
        let n = self.x.len();
        if n == 0 || h <= 0.0 {
            return;
        }
        let root_vel = (root - self.x[0]) / h;
        let (c, s) = (turn.cos(), turn.sin());

        // How far each segment is turned from its drawn direction.
        for k in 1..n {
            let d = self.x[k] - self.x[k - 1];
            self.dev[k] = wrap_angle(d.y.atan2(d.x) - self.rest_ang[k]);
        }
        for k in 1..n {
            let parent_rot = if k == 1 { turn } else { self.dev[k - 1] };
            let base = if k == 1 { root } else { self.x[k - 1] };
            let y_local = base + rotate(self.rest_vec[k], parent_rot);
            let y_shape = root + rotate_cs(self.rest_rel[k], c, s);
            let target = lerp(y_local, y_shape, GLOBAL_BLEND);
            let parent_v = if k == 1 { root_vel } else { self.v[k - 1] };
            let acc = (target - self.x[k]) * self.kappa[k] - (self.v[k] - parent_v) * self.cs[k] - self.v[k] * self.c_air + self.wind_at(k, t + h);
            self.v[k] += acc * h;
        }

        self.old.clone_from(&self.x);
        self.x[0] = root;
        let mut prev = root;
        for k in 1..n {
            let mut p = self.x[k] + self.v[k] * h;
            if self.held[k] {
                p = self.held_at[k];
            } else {
                // Follow the leader: each segment keeps its length (or most of it).
                let d = p - prev;
                let l = length(d);
                let rest = self.len[k];
                p = if l > 1e-9 { prev + d * ((rest + (l - rest) * self.stretch_k) / l) } else { prev + self.rest_vec[k] };
            }
            self.x[k] = p;
            prev = p;
        }
        // A held joint: the segments before it pulled to their lengths too.
        if self.any_held {
            self.relax();
        }
        for k in 1..n {
            self.v[k] = (self.x[k] - self.old[k]) / h;
        }
        self.v[0] = root_vel;
    }
}

struct Block {
    /// Which stretch (the one round, with a loop).
    index: i64,
    /// Its first step: where it starts from rest.
    first: i64,
    /// Every `EVERY`th step from `first` on, as far as worked out: places and speeds.
    kept: Vec<(Vec<Vec2>, Vec<Vec2>)>,
    used: u64,
}

/// What running the simulation writes.
#[derive(Default)]
struct Worker {
    sim: ChainSim,
    held: Vec<bool>,
    held_at: Vec<Vec2>,
    steps_run: i64,
}

#[derive(Default)]
struct Inner {
    worker: Worker,
    blocks: Vec<Block>,
    clock: u64,
}

/// The moments of one chain, worked out as they are asked for and kept. Safe
/// to ask from several threads at once.
pub struct ChainTrack {
    setup: ChainSetup,
    drive: ChainDrive,
    hold: Option<ChainHold>,
    repeats: bool,
    h: f64,
    /// Without a loop, in steps.
    stretch: i64,
    lead: i64,
    blend: i64,
    /// With one.
    round: i64,
    rounds_before: i64,
    inner: Mutex<Inner>,
}

impl ChainTrack {
    /// `repeats`: the root's drive (and what is held) repeats every loop too,
    /// so the whole motion can be one round, repeated.
    pub fn new(setup: ChainSetup, drive: ChainDrive, repeats: bool, hold: Option<ChainHold>) -> ChainTrack {
        let mut inner = Inner::default();
        inner.worker.sim.setup(&setup);
        // A disturbance is gone after this long: as long as each stretch is run
        // before it starts. At least 2 s; at most 30 s without a loop (for a
        // chain that hardly settles, the blend between stretches hides the rest).
        let settle = inner.worker.sim.settle_seconds();
        let mut h = 1.0 / 240.0;
        let (mut stretch, mut lead, mut blend, mut round, mut rounds_before) = (0, 0, 0, 0, 0);
        if setup.loop_seconds > 0.0 {
            round = ((setup.loop_seconds * 240.0).round() as i64).max(1);
            h = setup.loop_seconds / round as f64;
        }
        let repeats = repeats && setup.loop_seconds > 0.0;
        if repeats {
            let before = clamp(settle, 2.0, 60.0);
            rounds_before = ((before / setup.loop_seconds - 1e-9).ceil() as i64).clamp(1, 60);
        } else {
            stretch = ((4.0 / h).round() as i64).max(1);
            lead = ((clamp(settle, 2.0, 30.0) / h).round() as i64).max(1);
            blend = ((1.0 / h).round() as i64).min(lead / 2).max(1);
        }
        ChainTrack { setup, drive, hold, repeats, h, stretch, lead, blend, round, rounds_before, inner: Mutex::new(inner) }
    }

    /// The size of one step, in seconds.
    pub fn step_seconds(&self) -> f64 {
        self.h
    }
    /// The size of the stretches it is worked out in, in seconds.
    pub fn stretch_seconds(&self) -> f64 {
        self.stretch as f64 * self.h
    }
    /// How many steps have been run so far, for checks.
    pub fn steps_run(&self) -> i64 {
        self.lock().worker.steps_run
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn root_at(&self, t: f64) -> (Vec2, f64) {
        let (root, turn) = (self.drive)(t);
        if !root.x.is_finite() || !root.y.is_finite() || !turn.is_finite() {
            (self.setup.rest.first().copied().unwrap_or_default(), 0.0)
        } else {
            (root, turn)
        }
    }

    fn hold_at(&self, w: &mut Worker, t: f64) -> bool {
        let Some(hold) = &self.hold else { return false };
        let n = self.setup.rest.len();
        w.held.clear();
        w.held.resize(n, false);
        w.held_at.clear();
        w.held_at.resize(n, Vec2::default());
        hold(t, &mut w.held, &mut w.held_at);
        w.sim.hold(&w.held, &w.held_at);
        true
    }

    /// The simulation from `step` to the one after it.
    fn run(&self, w: &mut Worker, step: i64) {
        let (root, turn) = self.root_at((step + 1) as f64 * self.h);
        // Held where they are at the end of this step.
        self.hold_at(w, (step + 1) as f64 * self.h);
        w.sim.step(step as f64 * self.h, self.h, root, turn);
        w.steps_run += 1;
    }

    /// The chain at rest as it is at `step`: the drawn shape where the root is
    /// then, turned as it is then, and held as it is then.
    fn start_at(&self, w: &mut Worker, step: i64) {
        let (root, turn) = self.root_at(step as f64 * self.h);
        w.sim.reset(root, turn);
        if self.hold_at(w, step as f64 * self.h) {
            w.sim.place_held();
        }
    }

    /// Where the block of stretch `index` is in `inner.blocks`, made if need be.
    fn block(&self, inner: &mut Inner, index: i64) -> usize {
        inner.clock += 1;
        if let Some(at) = inner.blocks.iter().position(|b| b.index == index) {
            inner.blocks[at].used = inner.clock;
            return at;
        }
        if inner.blocks.len() >= BLOCKS_KEPT {
            let oldest = (0..inner.blocks.len()).min_by_key(|&i| inner.blocks[i].used).unwrap_or(0);
            inner.blocks.remove(oldest);
        }
        let first = if self.repeats { -self.rounds_before * self.round } else { index * self.stretch - self.lead };
        self.start_at(&mut inner.worker, first);
        let kept = vec![(inner.worker.sim.x.clone(), inner.worker.sim.v.clone())];
        inner.blocks.push(Block { index, first, kept, used: inner.clock });
        inner.blocks.len() - 1
    }

    /// The joints at step k of the block of stretch `index` and at step k + 1.
    fn steps_at(&self, inner: &mut Inner, index: i64, k: i64) -> (Vec<Vec2>, Vec<Vec2>) {
        let at = self.block(inner, index);
        let Inner { worker: w, blocks, .. } = inner;
        let b = &mut blocks[at];
        let from = (k - b.first).max(0);
        let i = (from / EVERY) as usize;
        // The states kept, as far as the one at or before step k.
        while b.kept.len() <= i {
            if let Some((x, v)) = b.kept.last() {
                w.sim.x.clone_from(x);
                w.sim.v.clone_from(v);
            }
            let start = b.first + (b.kept.len() as i64 - 1) * EVERY;
            for s in 0..EVERY {
                self.run(w, start + s);
            }
            // A chain that went wrong starts again from rest rather than carrying it on.
            if !w.sim.x.iter().all(|p| p.x.is_finite() && p.y.is_finite()) {
                self.start_at(w, start + EVERY);
            }
            b.kept.push((w.sim.x.clone(), w.sim.v.clone()));
        }
        w.sim.x.clone_from(&b.kept[i].0);
        w.sim.v.clone_from(&b.kept[i].1);
        let here = b.first + i as i64 * EVERY;
        for s in here..b.first + from {
            self.run(w, s);
        }
        let now = w.sim.x.clone();
        self.run(w, b.first + from);
        (now, w.sim.x.clone())
    }

    /// Every joint at `seconds`.
    pub fn at(&self, seconds: f64, joints: &mut Vec<Vec2>) {
        let mut inner = self.lock();
        let seconds = if seconds.is_finite() { seconds } else { 0.0 };
        joints.clone_from(&self.setup.rest);
        if self.setup.rest.len() < 2 {
            return;
        }
        let mix = |a: &[Vec2], b: &[Vec2], t: f64, out: &mut Vec<Vec2>| {
            out.clear();
            out.extend(a.iter().zip(b).map(|(&a, &b)| lerp(a, b, t)));
        };
        if self.repeats {
            let period = self.round as f64 * self.h;
            let local = seconds - (seconds / period).floor() * period;
            let steps = local / self.h;
            let k = (steps.floor() as i64).clamp(0, self.round - 1);
            let frac = clamp(steps - k as f64, 0.0, 1.0);
            let (a, b) = self.steps_at(&mut inner, 0, k);
            mix(&a, &b, frac, joints);
            return;
        }
        let steps = seconds / self.h;
        // Far beyond any layer's time: held there rather than counted out.
        let clamped = clamp(steps, -9.0e15, 9.0e15);
        let k = clamped.floor() as i64;
        let frac = clamp(clamped - k as f64, 0.0, 1.0);
        let index = floor_div(k, self.stretch);
        let (a, b) = self.steps_at(&mut inner, index, k);
        mix(&a, &b, frac, joints);
        // The last second of a stretch blends into the next, which has been
        // running since a while before it: no jump where one hands over.
        let next = (index + 1) * self.stretch;
        if k >= next - self.blend {
            let (c, d) = self.steps_at(&mut inner, index + 1, k);
            let mut later = Vec::new();
            mix(&c, &d, frac, &mut later);
            let t = clamp((clamped - (next - self.blend) as f64) / self.blend as f64, 0.0, 1.0);
            let t = t * t * (3.0 - 2.0 * t);
            for (j, &l) in joints.iter_mut().zip(&later) {
                *j = lerp(*j, l, t);
            }
        }
    }
}
