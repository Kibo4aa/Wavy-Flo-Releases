//! Sway's pins and how they move, worked out from where the pins are alone
//! (plugins/sway/strands.cpp).
//!
//! Pins that hold (strand 0) keep the picture where it is. Pins that share a
//! strand number sway together, root first, in the order they were placed.
//! A strand turns about its root: the middle of the holding pins right at its
//! start, or with none there its own first pin, which then stays put. Each
//! next pin starts its swing `pin_delay` seconds after the one before, and the
//! pin farthest from the root goes the whole distance, nearer ones less. A pin
//! swaying alone turns about the nearest holding pin. Everything is a function
//! of the time asked for. Physics (chain.rs) is the one style that carries a
//! simulation from moment to moment: it keeps what it has worked out with
//! these strands, and works out any moment the same way however it is reached.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use super::chain::{ChainDrive, ChainHold, ChainSetup, ChainTrack, Physics, Wind};
use super::noise::{fbm1, hash32};
use super::vec::{clampd, cross, dot, length, lerp, perp, rotate, Vec2, PI};
use super::{larger, smaller};

pub const STYLE_SWING: i32 = 0;
pub const STYLE_SLIDE: i32 = 1;
pub const STYLE_FLOAT: i32 = 2;
/// A chain, its root rocked as Swing does, every other joint simulated.
pub const STYLE_PHYSICS: i32 = 3;

/// How the pins move (sway::Motion); laid out as wavy_core.h's WavySwayMotion.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct Motion {
    /// How far the farthest pin of a strand goes each way, in the pins' units.
    pub distance: f64,
    /// Swings a second.
    pub speed: f64,
    /// Seconds each next pin of a strand starts after the one before.
    pub pin_delay: f64,
    /// STYLE_SWING an arc round the root, STYLE_SLIDE back and forth, STYLE_FLOAT a figure of eight,
    /// STYLE_PHYSICS a simulated chain.
    pub style: i32,
    pub reserved: i32,
    /// Degrees, for Slide and Float: 0 left and right, 90 up and down.
    pub direction: f64,
    /// 0..100: springy follow-through, lag and overshoot.
    pub follow: f64,
    /// 0..100: irregular instead of an even swing.
    pub random: f64,
    /// 0..100: how far apart in time strands (and layers) start.
    pub vary: f64,
    /// Seconds: shifts the whole motion.
    pub offset: f64,
    /// Seconds; above 0 the motion repeats exactly that often.
    pub loop_seconds: f64,
    pub seed: u32,
    pub reserved2: u32,
    /// Physics only.
    pub physics: Physics,
    /// Physics only.
    pub wind: Wind,
}

impl Default for Motion {
    fn default() -> Self {
        Motion {
            distance: 30.0,
            speed: 0.5,
            pin_delay: 0.12,
            style: STYLE_SWING,
            reserved: 0,
            direction: 0.0,
            follow: 30.0,
            random: 30.0,
            vary: 35.0,
            offset: 0.0,
            loop_seconds: 0.0,
            seed: 0,
            reserved2: 0,
            physics: Physics::default(),
            wind: Wind::default(),
        }
    }
}

/// A pin: where it is, and its strand (0 holds); laid out as WavySwayPin.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct Pin {
    pub at: Vec2,
    pub strand: i32,
    pub reserved: i32,
}

/// One strand's timing: an even swing mixed with smooth noise. With a loop the
/// speed is rounded to a whole number of swings in it, and the noise wraps.
struct Osc {
    f: f64,
    random: f64,
    phase: f64,
    cells: i64,
    seed: u32,
}

impl Osc {
    fn new(m: &Motion, strand: i32) -> Self {
        let mut seed = hash32(m.seed.wrapping_mul(7919).wrapping_add((strand as u32).wrapping_mul(104729)).wrapping_add(0x9E3779B9));
        if seed == 0 {
            seed = 1;
        }
        let mut f = larger(0.01, m.speed);
        let mut cells = 0;
        if m.loop_seconds > 0.0 {
            let n = larger(1.0, (f * m.loop_seconds).round());
            f = n / m.loop_seconds;
            cells = n as i64;
        }
        let random = clampd(m.random, 0.0, 100.0) / 100.0;
        // Where in its swing the strand starts: the same for all at vary 0, anywhere at 100.
        let phase = 2.0 * PI * (clampd(m.vary, 0.0, 100.0) / 100.0) * (f64::from(hash32(seed ^ 0x51ED270B)) / 4294967296.0);
        Osc { f, random, phase, cells, seed }
    }
    fn primary(&self, t: f64) -> f64 {
        let base = (2.0 * PI * self.f * t + self.phase).sin();
        if self.random <= 0.0 {
            return base;
        }
        let noise = fbm1(t * self.f * 2.0 + 3.0 + self.phase, self.seed, self.cells.wrapping_mul(2)) * 1.35;
        (1.0 - self.random) * base + self.random * noise
    }
    /// Float's second axis: twice as fast, a figure of eight.
    fn secondary(&self, t: f64) -> f64 {
        let base = (2.0 * (2.0 * PI * self.f * t + self.phase)).sin();
        if self.random <= 0.0 {
            return base;
        }
        let noise = fbm1(t * self.f * 2.0 + 41.0 + self.phase, self.seed ^ 0x9E3779B9, self.cells.wrapping_mul(2)) * 1.35;
        (1.0 - self.random) * base + self.random * noise
    }
}

/// Follow-through: a point going after its target on a spring, late and past it.
struct Spring {
    omega: f64,
    zeta: f64,
}

impl Spring {
    fn new(follow: f64) -> Self {
        let a = clampd(follow, 0.0, 100.0) / 100.0;
        if a <= 0.0 {
            return Spring { omega: 0.0, zeta: 1.0 };
        }
        // 6 Hz (barely late) down to 0.7 Hz (floaty); more follow, more overshoot.
        Spring { omega: 2.0 * PI * 6.0 * 0.12f64.powf(a), zeta: 0.9 - 0.65 * a }
    }
    fn active(&self) -> bool {
        self.omega > 0.0
    }
    fn settle(&self) -> f64 {
        if self.active() {
            8.0 / (self.zeta * self.omega)
        } else {
            0.0
        }
    }
}

/// How long before the time asked for the follow-through is run from.
pub fn follow_settle_seconds(follow: f64) -> f64 {
    Spring::new(follow).settle()
}

/// What a pin's target needs that is the same at every step: its strand's
/// timing (it hangs on the motion and the strand alone), the direction, and
/// how far behind its strand's first pin it starts.
struct Aim {
    osc: Osc,
    dir: Vec2,
    lag: f64,
}

impl Aim {
    fn new(m: &Motion, d: &Dot) -> Self {
        let a = m.direction * PI / 180.0;
        Aim { osc: Osc::new(m, d.strand), dir: Vec2::new(a.cos(), a.sin()), lag: f64::from(d.order) * larger(0.0, m.pin_delay) }
    }
}

/// A pin of a strand.
#[derive(Clone, Copy, Debug, Default)]
struct Dot {
    pin: usize,
    /// About a root; otherwise it moves about its own place.
    turns: bool,
    pivot: Vec2,
    rel: Vec2,
    /// Its share of the distance: 1 for the pin farthest from the root.
    reach: f64,
    radius: f64,
    /// How many pins of its strand come before it.
    order: i32,
    /// The strand's own first pin standing in for a holding pin: stays put.
    root: bool,
    strand: i32,
}

/// A strand as Physics moves it: joint 0 is its root, where the holding pins
/// at its start have their middle (or its own first pin, or for a pin alone
/// the holding pin it turns about); the strand's pins are the rest.
#[derive(Clone, Debug, Default)]
struct Chain {
    strand: i32,
    /// Where the root rests.
    root: Vec2,
    /// The pins whose poses carry it (their middle).
    root_pins: Vec<usize>,
    /// The pins of joints 1.., root to tip.
    joints: Vec<usize>,
    /// How far the farthest of them is from the root.
    radius: f64,
}

/// A pose key of a pin (the Pin tool as a Puppet Pin tool): an offset from
/// where it rests, in the pins' units.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PoseKey {
    pub seconds: f64,
    pub offset: Vec2,
    pub hold: bool,
}

/// Where the pins are posed over time: a list for each pin, in time order; may
/// be shorter than the pins. Physics carries a strand's root with the poses of
/// the pins that hold it, turned as they turn, and holds a posed pin of the
/// strand itself where its pose puts it.
#[derive(Clone, Debug, Default)]
pub struct Poses {
    pub pins: Vec<Vec<PoseKey>>,
}

impl Poses {
    pub fn at(&self, pin: usize, seconds: f64) -> Vec2 {
        self.pins.get(pin).map_or(Vec2::default(), |k| pose_at(k, seconds))
    }
    /// Keyed to more than one place: it moves.
    pub fn moves(&self, pin: usize) -> bool {
        self.pins.get(pin).is_some_and(|k| k.iter().skip(1).any(|p| p.offset != k[0].offset))
    }
}

/// Held before the first key and after the last, straight on between two (or
/// held, for a key that holds).
fn pose_at(k: &[PoseKey], seconds: f64) -> Vec2 {
    let (Some(first), Some(last)) = (k.first(), k.last()) else { return Vec2::default() };
    if seconds <= first.seconds {
        return first.offset;
    }
    if seconds >= last.seconds {
        return last.offset;
    }
    for i in 1..k.len() {
        if seconds >= k[i].seconds {
            continue;
        }
        let (a, b) = (k[i - 1], k[i]);
        if a.hold {
            return a.offset;
        }
        let t = (seconds - a.seconds) / larger(1e-9, b.seconds - a.seconds);
        return a.offset + (b.offset - a.offset) * t;
    }
    last.offset
}

/// A holding pin as it turns a chain's root: where it rests, its poses, and how
/// much it counts -- the nearer the root, the more.
struct TurnPin {
    rest: Vec2,
    keys: Vec<PoseKey>,
    weight: f64,
}

/// How far the holding pins, posed, are turned from where they rest: the turn
/// that best carries them there, the nearer ones counting more.
fn turn_of(pins: &[TurnPin], seconds: f64) -> f64 {
    if pins.len() < 2 {
        return 0.0;
    }
    let mut total = 0.0;
    let (mut rest_middle, mut now_middle) = (Vec2::default(), Vec2::default());
    for p in pins {
        total += p.weight;
        rest_middle += p.rest * p.weight;
        now_middle += (p.rest + pose_at(&p.keys, seconds)) * p.weight;
    }
    if !(total > 0.0) {
        return 0.0;
    }
    rest_middle = rest_middle / total;
    now_middle = now_middle / total;
    let (mut across, mut along) = (0.0, 0.0);
    for p in pins {
        let (a, b) = (p.rest - rest_middle, p.rest + pose_at(&p.keys, seconds) - now_middle);
        across += p.weight * cross(a, b);
        along += p.weight * dot(a, b);
    }
    if across.abs() + along.abs() < 1e-12 {
        return 0.0;
    }
    across.atan2(along)
}

fn mix_number(h: u64, value: f64) -> u64 {
    value.to_le_bytes().iter().fold(h, |h, &b| (h ^ u64::from(b)).wrapping_mul(1099511628211))
}
fn mix_keys(h: u64, keys: &[PoseKey]) -> u64 {
    let h = (keys.len() as u64).to_le_bytes().iter().fold(h, |h, &b| (h ^ u64::from(b)).wrapping_mul(1099511628211));
    keys.iter().fold(h, |h, k| {
        let h = mix_number(mix_number(mix_number(h, k.seconds), k.offset.x), k.offset.y);
        mix_number(h, if k.hold { 1.0 } else { 0.0 })
    })
}

/// The chains' simulations, kept for the last few settings they were run
/// with: a slider dragged back to where it was, or a pose put back, finds its
/// motion worked out already.
#[derive(Default)]
struct Kept {
    /// The settings' key, when last used, a track for each chain.
    entries: Vec<(u64, u64, Vec<Arc<ChainTrack>>)>,
    clock: u64,
}
impl std::fmt::Debug for Kept {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Kept({})", self.entries.len())
    }
}

#[derive(Clone, Debug, Default)]
pub struct Strands {
    rest: Vec<Vec2>,
    dots: Vec<Dot>,
    stays: Vec<bool>,
    chains: Vec<Chain>,
    /// The pins that hold.
    holding: Vec<usize>,
    kept: Arc<Mutex<Kept>>,
}

impl Strands {
    pub fn build(pins: &[Pin]) -> Self {
        let rest: Vec<Vec2> = pins.iter().map(|p| p.at).collect();
        let mut stays = vec![true; pins.len()];
        let mut dots = Vec::new();
        // The strands, in the order their pins came, and the pins that hold.
        let mut strands: BTreeMap<i32, Vec<usize>> = BTreeMap::new();
        let mut holding = Vec::new();
        for (i, p) in pins.iter().enumerate() {
            if p.strand > 0 {
                strands.entry(p.strand).or_default().push(i);
            } else {
                holding.push(i);
            }
        }
        let mut chains = Vec::new();
        for (&strand, members) in &strands {
            let first = rest[members[0]];
            let mut pivot = Vec2::default();
            let (mut turns, mut first_is_root) = (false, false);
            // The pins the root is the middle of.
            let mut root_pins = Vec::new();
            if members.len() >= 2 {
                // The root: the middle of the holding pins right at the start of
                // the strand, within a segment and a bit of its first pin.
                let near = 1.6 * length(rest[members[1]] - first);
                let mut sum = Vec2::default();
                let mut count = 0;
                for &h in &holding {
                    if length(rest[h] - first) <= near {
                        sum += rest[h];
                        count += 1;
                        root_pins.push(h);
                    }
                }
                turns = true;
                if count > 0 {
                    pivot = sum / f64::from(count);
                } else {
                    pivot = first;
                    first_is_root = true;
                    root_pins = vec![members[0]];
                }
            } else if !holding.is_empty() {
                // A pin alone turns about the nearest holding pin.
                let mut best = 1e300;
                for &h in &holding {
                    let d = length(rest[h] - first);
                    if d < best {
                        best = d;
                        pivot = rest[h];
                        root_pins = vec![h];
                    }
                }
                turns = true;
            }
            let mut radius = 0.0;
            if turns {
                for &i in members {
                    radius = larger(radius, length(rest[i] - pivot));
                }
            }
            // As Physics moves it: a chain from the root through the strand's
            // pins (one that holds nothing at all moves about its own place).
            if turns {
                let joints: Vec<usize> = members[usize::from(first_is_root)..].to_vec();
                if !joints.is_empty() {
                    chains.push(Chain { strand, root: pivot, root_pins, joints, radius });
                }
            }
            for (k, &pin) in members.iter().enumerate() {
                let mut d = Dot { pin, turns, pivot, strand, order: k as i32, radius, reach: 1.0, ..Dot::default() };
                if turns {
                    d.rel = rest[pin] - pivot;
                    d.reach = if radius > 1e-6 { clampd(length(d.rel) / radius, 0.0, 1.0) } else { 0.0 };
                }
                if first_is_root && k == 0 {
                    d.root = true;
                    d.reach = 0.0;
                }
                stays[pin] = d.root;
                dots.push(d);
            }
        }
        Strands { rest, dots, stays, chains, holding, kept: Arc::default() }
    }

    pub fn pin_count(&self) -> usize {
        self.rest.len()
    }
    /// How many pins move at all.
    pub fn swaying(&self) -> usize {
        self.dots.iter().filter(|d| !d.root).count()
    }
    /// Whether a pin stays where it is: it holds, or it is its strand's root.
    pub fn stays(&self, pin: i32) -> bool {
        pin < 0 || pin as usize >= self.stays.len() || self.stays[pin as usize]
    }
    pub fn rest(&self) -> &[Vec2] {
        &self.rest
    }
    /// How many strands Physics simulates as chains.
    pub fn chain_count(&self) -> usize {
        self.chains.len()
    }
    /// How far the farthest moving pin of any strand is from the root it turns
    /// about, in the pins' units (0 when no strand turns).
    pub fn longest(&self) -> f64 {
        self.dots.iter().filter(|d| d.turns && !d.root).fold(0.0, |most, d| larger(most, d.radius))
    }

    /// Where the pin is headed at `seconds`, before any follow-through.
    fn target(&self, m: &Motion, d: &Dot, aim: &Aim, seconds: f64) -> Vec2 {
        let own = self.rest[d.pin];
        if d.root {
            return own;
        }
        let (osc, dir) = (&aim.osc, aim.dir);
        let t = seconds - m.offset - aim.lag;
        let w = osc.primary(t);
        if d.turns {
            if m.style == STYLE_SWING {
                let most = if d.radius > 1e-6 { smaller(1.4, m.distance / d.radius) } else { 0.0 };
                return d.pivot + rotate(d.rel, most * w);
            }
            let amount = m.distance * d.reach;
            if m.style == STYLE_SLIDE {
                return d.pivot + d.rel + dir * (amount * w);
            }
            return d.pivot + d.rel + (dir * w + perp(dir) * (0.6 * osc.secondary(t))) * amount;
        }
        // Nothing holds this layer: the pin moves about its own place.
        if m.style == STYLE_FLOAT {
            return own + (dir * w + perp(dir) * (0.6 * osc.secondary(t))) * m.distance;
        }
        own + dir * (m.distance * w)
    }

    /// Physics: every chain's joints at `seconds`.
    fn chains_at(&self, m: &Motion, seconds: f64, out: &mut [Vec2], poses: Option<&Poses>) {
        // A pin alone with nothing holding the layer has no root to hang from:
        // it moves about its own place, as it does in the other styles.
        for d in self.dots.iter().filter(|d| !d.root && !d.turns) {
            out[d.pin] = self.target(m, d, &Aim::new(m, d), seconds);
        }
        if self.chains.is_empty() {
            return;
        }
        let poses = poses.filter(|p| !p.pins.is_empty());
        let keys_of = |pin: usize| -> Option<&Vec<PoseKey>> { poses.and_then(|p| p.pins.get(pin)) };

        // What the simulation depends on: the settings, and the poses of the
        // pins that carry or turn a root, and of the strands' own pins.
        let mut key = 0xCBF29CE484222325u64;
        for value in [
            m.distance, m.speed, m.random, m.vary, m.offset, m.loop_seconds, f64::from(m.seed), m.physics.stiffness, m.physics.bounce,
            m.physics.drag, m.physics.tip, m.physics.stretch, m.physics.wind_response, m.wind.strength, m.wind.direction, m.wind.gusts,
            m.wind.turbulence, m.wind.speed, m.wind.steady, f64::from(m.wind.seed), m.wind.delay,
        ] {
            key = mix_number(key, value);
        }
        if poses.is_some() {
            let pins = self.holding.iter().chain(self.chains.iter().flat_map(|c| c.root_pins.iter().chain(&c.joints)));
            for keys in pins.filter_map(|&p| keys_of(p)) {
                key = mix_keys(key, keys);
            }
        }

        let tracks = {
            let mut kept = self.kept.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            kept.clock += 1;
            let clock = kept.clock;
            if let Some(entry) = kept.entries.iter_mut().find(|e| e.0 == key) {
                entry.1 = clock;
                entry.2.clone()
            } else {
                let tracks: Vec<Arc<ChainTrack>> = self.chains.iter().map(|c| Arc::new(self.track(m, c, poses))).collect();
                if kept.entries.len() >= 4 {
                    if let Some(oldest) = (0..kept.entries.len()).min_by_key(|&i| kept.entries[i].1) {
                        kept.entries.remove(oldest);
                    }
                }
                kept.entries.push((key, clock, tracks.clone()));
                tracks
            }
        };
        let mut joints = Vec::new();
        for (c, track) in self.chains.iter().zip(&tracks) {
            track.at(seconds, &mut joints);
            for (&pin, &joint) in c.joints.iter().zip(joints.iter().skip(1)) {
                // A held pin is where its pose puts it; what is given back is
                // before its own pose, which the caller adds to every pin.
                out[pin] = if keys_of(pin).is_some_and(|k| !k.is_empty()) { self.rest[pin] } else { joint };
            }
        }
    }

    /// One chain's simulation at these settings and poses.
    fn track(&self, m: &Motion, c: &Chain, poses: Option<&Poses>) -> ChainTrack {
        let keys_of = |pin: usize| -> Option<&Vec<PoseKey>> { poses.and_then(|p| p.pins.get(pin)) };
        let posed_moves = |pin: usize| poses.is_some_and(|p| p.moves(pin));
        let setup = ChainSetup {
            rest: std::iter::once(c.root).chain(c.joints.iter().map(|&p| self.rest[p])).collect(),
            physics: m.physics,
            wind: m.wind,
            seed: hash32(m.seed.wrapping_mul(7919).wrapping_add((c.strand as u32).wrapping_mul(104729)).wrapping_add(0x2545F491)) | 1,
            loop_seconds: m.loop_seconds,
        };
        // The root rocks as Swing turns the root of this strand: the same
        // timing, as far as Distance takes the farthest pin.
        let osc = Osc::new(m, c.strand);
        let most = if c.radius > 1e-6 { smaller(1.4, m.distance / c.radius) } else { 0.0 };
        // Carried by the poses of the pins it is the middle of, and turned as
        // the holding pins are turned, the nearer the root the more.
        let mut moves = false;
        let root_keys: Vec<Vec<PoseKey>> = c
            .root_pins
            .iter()
            .map(|&p| {
                moves = moves || (keys_of(p).is_some() && posed_moves(p));
                keys_of(p).cloned().unwrap_or_default()
            })
            .collect();
        let mut turning = Vec::new();
        if self.holding.iter().any(|&h| keys_of(h).is_some_and(|k| !k.is_empty())) {
            for &h in &self.holding {
                let near = length(self.rest[h] - c.root) / larger(1e-6, c.radius);
                moves = moves || (keys_of(h).is_some() && posed_moves(h));
                turning.push(TurnPin { rest: self.rest[h], keys: keys_of(h).cloned().unwrap_or_default(), weight: 1.0 / (1.0 + near * near) });
            }
        }
        let (root, offset) = (c.root, m.offset);
        let drive: ChainDrive = Box::new(move |t| {
            let mut shift = Vec2::default();
            if !root_keys.is_empty() {
                for keys in &root_keys {
                    shift += pose_at(keys, t);
                }
                shift = shift / root_keys.len() as f64;
            }
            let rock = if most > 0.0 { most * osc.primary(t - offset) } else { 0.0 };
            (root + shift, rock + turn_of(&turning, t))
        });
        // A pin of the strand posed with the Pin tool is held where its pose
        // puts it, as Wavy-Puppet holds a joint: the joints before it bend to
        // reach it, the ones after it swing from it.
        let mut holds = Vec::new();
        for (j, &pin) in c.joints.iter().enumerate() {
            if let Some(keys) = keys_of(pin).filter(|k| !k.is_empty()) {
                holds.push((j + 1, self.rest[pin], keys.clone()));
                moves = moves || posed_moves(pin);
            }
        }
        let hold: Option<ChainHold> = (!holds.is_empty()).then(|| {
            Box::new(move |t: f64, held: &mut [bool], at: &mut [Vec2]| {
                for (joint, rest, keys) in &holds {
                    if *joint < held.len() && *joint < at.len() {
                        held[*joint] = true;
                        at[*joint] = *rest + pose_at(keys, t);
                    }
                }
            }) as ChainHold
        });
        // A loop repeats the whole motion when what carries the root, and what
        // is held, does not change; a posed root goes on as its poses go.
        ChainTrack::new(setup, drive, m.loop_seconds > 0.0 && !moves, hold)
    }

    /// Where every pin is at `seconds`, before any pin's own pose is added.
    pub fn pins_at(&self, m: &Motion, seconds: f64, out: &mut Vec<Vec2>) {
        self.pins_posed(m, seconds, out, None);
    }

    /// The same; Physics also takes the poses, which carry the strands' roots.
    pub fn pins_posed(&self, m: &Motion, seconds: f64, out: &mut Vec<Vec2>, poses: Option<&Poses>) {
        out.clear();
        out.extend_from_slice(&self.rest);
        if m.style == STYLE_PHYSICS {
            self.chains_at(m, seconds, out, poses);
            return;
        }
        let spring = Spring::new(m.follow);
        for d in &self.dots {
            if d.root {
                continue;
            }
            let aim = Aim::new(m, d);
            if !spring.active() {
                out[d.pin] = self.target(m, d, &aim, seconds);
                continue;
            }
            // The spring, run from far enough back that where it started no
            // longer shows, in steps on the same moments whatever frame is asked
            // for -- and, in a loop, on the same moments of every round.
            let mut h = 1.0 / 240.0;
            if m.loop_seconds > 0.0 {
                h = m.loop_seconds / larger(1.0, (m.loop_seconds * 240.0).round());
            }
            let steps = (spring.settle() / h).ceil() as i64;
            let at = seconds / h;
            let last = at.floor() as i64;
            let start = (last - steps) as f64 * h;
            let mut x = self.target(m, d, &aim, start);
            let mut v = Vec2::default();
            let step = |when: f64, x: &mut Vec2, v: &mut Vec2| {
                let goal = self.target(m, d, &aim, when);
                let pull = (goal - *x) * (spring.omega * spring.omega) - *v * (2.0 * spring.zeta * spring.omega);
                *v += pull * h;
                *x += *v * h;
            };
            for k in 1..=steps {
                step(start + k as f64 * h, &mut x, &mut v);
            }
            let before = x;
            step((last + 1) as f64 * h, &mut x, &mut v);
            out[d.pin] = lerp(before, x, at - last as f64);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sway::chain::{ChainSim, ChainTrack};

    /// A strand hanging 392 px from the pin that holds it, in pixels.
    fn hanging() -> Vec<Pin> {
        [(60.0, 8.0, 0), (60.0, 40.0, 1), (60.0, 140.0, 1), (60.0, 250.0, 1), (60.0, 400.0, 1)]
            .into_iter()
            .map(|(x, y, strand)| Pin { at: Vec2::new(x, y), strand, reserved: 0 })
            .collect()
    }
    fn pins_of(s: &Strands, m: &Motion, t: f64, poses: Option<&Poses>) -> Vec<Vec2> {
        let mut out = Vec::new();
        s.pins_posed(m, t, &mut out, poses);
        out
    }
    fn calm() -> Motion {
        let mut m = Motion { style: STYLE_PHYSICS, distance: 0.0, ..Motion::default() };
        m.wind.strength = 0.0;
        m
    }
    fn pose(seconds: f64, x: f64, y: f64) -> PoseKey {
        PoseKey { seconds, offset: Vec2::new(x, y), hold: false }
    }

    /// Nothing rocks it and no wind blows: it stays as drawn. A steady wind
    /// bends it downwind, the tip most, and holds it there.
    #[test]
    fn physics_in_the_wind() {
        let (pins, rest) = (hanging(), hanging());
        let s = Strands::build(&pins);
        assert_eq!(s.chain_count(), 1);
        assert!((s.longest() - 392.0).abs() < 1e-9);
        for t in [-3.0, 0.0, 2.5, 7.25, 30.0] {
            let now = pins_of(&s, &calm(), t, None);
            assert!(now.iter().zip(&rest).all(|(n, r)| length(*n - r.at) < 1e-6), "{t}");
        }
        let mut breeze = calm();
        (breeze.wind.strength, breeze.wind.steady, breeze.wind.gusts, breeze.wind.turbulence) = (70.0, 100.0, 0.0, 0.0);
        let s = Strands::build(&pins);
        let (right, later) = (pins_of(&s, &breeze, 8.0, None), pins_of(&s, &breeze, 9.0, None));
        let mut from_right = breeze;
        from_right.wind.direction = 180.0;
        let left = pins_of(&s, &from_right, 8.0, None);
        let (tip, near, back) = (right[4].x - 60.0, right[1].x - 60.0, left[4].x - 60.0);
        assert!(tip > 20.0 && near > 0.0 && near < tip && back < -20.0 && (back + tip).abs() < 1.0, "{tip} {near} {back}");
        assert!(length(later[4] - right[4]) < 0.5);
        for t in [0.4, 1.3, 3.9, 4.6, 8.0] {
            let now = pins_of(&s, &breeze, t, None);
            for i in 1..now.len() {
                let off = (length(now[i] - now[i - 1]) - length(rest[i].at - rest[i - 1].at)).abs();
                assert!(off < 0.5, "{t} {i} {off}");
            }
        }
    }

    /// Any moment comes out the same however it is reached: in order,
    /// backwards, and from four threads at once.
    #[test]
    fn physics_the_same_however_reached() {
        let pins = hanging();
        let mut gusty = calm();
        (gusty.distance, gusty.speed, gusty.seed) = (25.0, 0.6, 1234);
        (gusty.wind.strength, gusty.wind.gusts, gusty.wind.turbulence) = (60.0, 70.0, 50.0);
        let times: Vec<f64> = (-4..60).map(|i| f64::from(i) * 0.2037).collect();
        let (in_order, backwards, shared) = (Strands::build(&pins), Strands::build(&pins), Strands::build(&pins));
        let forward: Vec<Vec<Vec2>> = times.iter().map(|&t| pins_of(&in_order, &gusty, t, None)).collect();
        let mut backward: Vec<Vec<Vec2>> = times.iter().rev().map(|&t| pins_of(&backwards, &gusty, t, None)).collect();
        backward.reverse();
        assert!(forward == backward);
        std::thread::scope(|scope| {
            for part in 0..4 {
                let (shared, times, forward, gusty) = (&shared, &times, &forward, &gusty);
                scope.spawn(move || {
                    for i in (part..times.len()).step_by(4) {
                        assert!(pins_of(shared, gusty, times[i], None) == forward[i], "{i}");
                    }
                });
            }
        });
        let moved = forward.iter().fold(0.0, |m, now| larger(m, length(now[4] - pins[4].at)));
        assert!(moved > 20.0, "{moved}");
    }

    /// Carried by the pin that holds it: the tip trails, whips past and settles
    /// where the pose has taken it. A posed pin of the strand is held there.
    #[test]
    fn physics_posed() {
        let pins = hanging();
        let s = Strands::build(&pins);
        let mut carried = Poses { pins: vec![Vec::new(); pins.len()] };
        carried.pins[0] = vec![pose(1.0, 0.0, 0.0), pose(1.5, 100.0, 0.0)];
        let at = |t: f64| pins_of(&s, &calm(), t, Some(&carried));
        let (before, arrived, settled, later) = (at(1.0), at(1.5), at(6.5), at(9.0));
        let mut past = 0.0;
        let mut t = 1.5;
        while t < 4.0 {
            past = larger(past, at(t)[4].x - 60.0);
            t += 1.0 / 60.0;
        }
        let (lag, first) = (arrived[4].x - 60.0, arrived[1].x - 60.0);
        let mut off = 0.0;
        for i in 1..pins.len() {
            let there = pins[i].at + Vec2::new(100.0, 0.0);
            off = larger(off, larger(length(settled[i] - there), length(later[i] - there)));
        }
        assert!(length(before[4] - pins[4].at) < 1e-6 && lag < 85.0 && first > lag && past > 101.0 && off < 1.0, "{first} {lag} {past} {off}");

        let (s, again) = (Strands::build(&pins), Strands::build(&pins));
        let mut posed = Poses { pins: vec![Vec::new(); pins.len()] };
        posed.pins[2] = vec![pose(1.0, 0.0, 0.0), pose(1.5, 60.0, -40.0)];
        let held_at = pins[2].at + Vec2::new(60.0, -40.0);
        let lengths_off = |now: &[Vec2]| {
            let mut p = now.to_vec();
            p[2] = held_at;
            (1..p.len()).fold(0.0, |off, i| larger(off, (length(p[i] - p[i - 1]) - length(pins[i].at - pins[i - 1].at)).abs()))
        };
        let (settled, later) = (pins_of(&s, &calm(), 9.0, Some(&posed)), pins_of(&s, &calm(), 10.0, Some(&posed)));
        let (mut stretched, mut swing, mut rest_off) = (0.0, 0.0, 0.0);
        let mut t = 1.5;
        while t < 4.0 {
            let now = pins_of(&s, &calm(), t, Some(&posed));
            rest_off = larger(rest_off, length(now[2] - pins[2].at));
            stretched = larger(stretched, lengths_off(&now));
            swing = larger(swing, length(now[4] - settled[4]));
            t += 0.05;
        }
        let before = pins_of(&s, &calm(), 0.5, Some(&posed));
        for t in [9.0, 3.2, 1.7, 0.5] {
            assert!(pins_of(&again, &calm(), t, Some(&posed)) == pins_of(&s, &calm(), t, Some(&posed)), "{t}");
        }
        assert!(rest_off < 1e-9 && length(before[4] - pins[4].at) < 1e-6 && stretched < 1.0 && lengths_off(&settled) < 0.5, "{stretched}");
        assert!(swing > 10.0 && length(later[4] - settled[4]) < 0.5, "{swing}");
    }

    /// Gust Delay: the same gusts half a second later. A loop repeats exactly.
    #[test]
    fn physics_delayed_and_looped() {
        let pins = hanging();
        let mut now = calm();
        (now.wind.strength, now.wind.gusts, now.wind.steady, now.wind.turbulence) = (60.0, 70.0, 30.0, 0.0);
        let mut later = now;
        later.wind.delay = 0.5;
        let (a, b) = (Strands::build(&pins), Strands::build(&pins));
        let (mut apart, mut moved) = (0.0, 0.0);
        let mut t = 3.0;
        while t < 12.0 {
            let (late, early) = (pins_of(&b, &later, t, None), pins_of(&a, &now, t - 0.5, None));
            apart = larger(apart, length(late[4] - early[4]));
            moved = larger(moved, length(pins_of(&a, &now, t, None)[4] - late[4]));
            t += 0.37;
        }
        assert!(apart < 0.5 && moved > 5.0, "{apart} {moved}");

        let s = Strands::build(&pins);
        let mut looped = calm();
        (looped.distance, looped.speed, looped.seed, looped.loop_seconds) = (25.0, 0.6, 1234, 2.0);
        (looped.wind.strength, looped.wind.gusts, looped.wind.turbulence) = (60.0, 70.0, 50.0);
        let mut apart = 0.0;
        for t in [0.25, 0.9, 1.6] {
            let (a, b, c) = (pins_of(&s, &looped, t, None), pins_of(&s, &looped, t + 2.0, None), pins_of(&s, &looped, t + 6.0, None));
            for i in 0..a.len() {
                apart = larger(apart, larger(length(a[i] - b[i]), length(a[i] - c[i])));
            }
        }
        let (end, start) = (pins_of(&s, &looped, 2.0 - 1e-7, None), pins_of(&s, &looped, 2.0, None));
        let seam = (0..end.len()).fold(0.0, |m, i| larger(m, length(end[i] - start[i])));
        let mut swing = 0.0;
        let mut t = 0.0;
        while t < 2.0 {
            swing = larger(swing, length(pins_of(&s, &looped, t, None)[4] - pins[4].at));
            t += 0.05;
        }
        assert!(apart < 1e-6 && seam < 0.5 && swing > 10.0, "{apart} {seam} {swing}");
    }

    /// Worked out in stretches, each run from rest a while before it: the same
    /// as one run without a break.
    #[test]
    fn chain_in_stretches() {
        let setup = |()| {
            let mut wind = Wind::default();
            (wind.strength, wind.gusts, wind.turbulence) = (50.0, 70.0, 50.0);
            ChainSetup { rest: (0..5).map(|k| Vec2::new(0.0, 100.0 * f64::from(k))).collect(), physics: Physics::default(), wind, seed: 99, loop_seconds: 0.0 }
        };
        let drive = |t: f64| (Vec2::new(20.0 * (1.3 * t).sin(), 0.0), 0.3 * (2.0 * PI * 0.7 * t).sin());
        let track = ChainTrack::new(setup(()), Box::new(drive), false, None);
        let mut reference = ChainSim::default();
        reference.setup(&setup(()));
        let h = track.step_seconds();
        let (from, to) = (-((40.0 / h).round() as i64), (13.0 / h).round() as i64);
        let (root, turn) = drive(from as f64 * h);
        reference.reset(root, turn);
        let (mut worst, mut most) = (0.0, 0.0);
        let mut joints = Vec::new();
        let rest = setup(()).rest;
        for k in from..=to {
            if k >= 0 && k % 5 == 0 {
                track.at(k as f64 * h, &mut joints);
                for j in 0..joints.len().min(reference.x.len()) {
                    worst = larger(worst, length(joints[j] - reference.x[j]));
                    most = larger(most, length(joints[j] - rest[j]));
                }
            }
            let (root, turn) = drive((k + 1) as f64 * h);
            reference.step(k as f64 * h, h, root, turn);
        }
        assert!(worst < 0.5 && most > 20.0 && track.stretch_seconds() > 3.9, "{worst} {most}");
    }
}
