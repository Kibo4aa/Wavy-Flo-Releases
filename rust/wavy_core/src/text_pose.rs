//! A letter's pose in a Text Animation (character_animation.h): how far it has
//! come in and gone out, how much of the animation its Range lets reach it,
//! the move Random and ZigZag deal it, and its wiggle -- moved from C++ term
//! for term, in the same order of operations, so every pose comes out bit for
//! bit as it did (`--precision-self-test` holds it to the C++ kept in
//! src/rust_reference_text_pose.inl).
//!
//! The random numbers are Qt's own: `QRandomGenerator(seed)` is the standard
//! Mersenne Twister (std::mt19937) seeded through std::seed_seq, both defined
//! to the bit by the C++ standard, and its `generateDouble` takes the top 53
//! bits of two words. They are made here the same way.
//!
//! What reads the project -- an animator's settings out of its JSON, its In
//! and Out and the Range's keyed numbers at a frame -- stays with the C++,
//! which hands over plain numbers.

use std::cell::RefCell;
use std::collections::HashMap;

// ---- Qt's QRandomGenerator(seed) ---------------------------------------------

const N: usize = 624;
const M: usize = 397;

/// std::mt19937 as std::seed_seq seeded it from one number.
pub struct Twister {
    x: [u32; N],
    i: usize,
}

impl Twister {
    pub fn seeded(seed: u32) -> Twister {
        // std::seed_seq{seed}.generate(a, a + 624) ([rand.util.seedseq]).
        let n = N;
        let s = 1usize;
        let mut a = [0x8b8b_8b8bu32; N];
        let t = if n >= 623 {
            11
        } else if n >= 68 {
            7
        } else if n >= 39 {
            5
        } else if n >= 7 {
            3
        } else {
            (n - 1) / 2
        };
        let p = (n - t) / 2;
        let q = p + t;
        let m = (s + 1).max(n);
        let twist = |x: u32| x ^ (x >> 27);
        for k in 0..m {
            let r1 = 1_664_525u32.wrapping_mul(twist(a[k % n] ^ a[(k + p) % n] ^ a[(k + n - 1) % n]));
            let r2 = r1.wrapping_add(if k == 0 {
                s as u32
            } else if k <= s {
                ((k % n) as u32).wrapping_add(seed)
            } else {
                (k % n) as u32
            });
            a[(k + p) % n] = a[(k + p) % n].wrapping_add(r1);
            a[(k + q) % n] = a[(k + q) % n].wrapping_add(r2);
            a[k % n] = r2;
        }
        for k in m..m + n {
            let r3 = 1_566_083_941u32.wrapping_mul(twist(a[k % n].wrapping_add(a[(k + p) % n]).wrapping_add(a[(k + n - 1) % n])));
            let r4 = r3.wrapping_sub((k % n) as u32);
            a[(k + p) % n] ^= r3;
            a[(k + q) % n] ^= r4;
            a[k % n] = r4;
        }
        // mersenne_twister_engine::seed(seq): the words as they come, but never
        // all nought ([rand.eng.mers]).
        if a[0] & 0x8000_0000 == 0 && a[1..].iter().all(|&w| w == 0) {
            a[0] = 0x8000_0000;
        }
        Twister { x: a, i: N }
    }

    fn refill(&mut self) {
        for k in 0..N {
            let y = (self.x[k] & 0x8000_0000) | (self.x[(k + 1) % N] & 0x7fff_ffff);
            let mut v = self.x[(k + M) % N] ^ (y >> 1);
            if y & 1 != 0 {
                v ^= 0x9908_b0df;
            }
            self.x[k] = v;
        }
        self.i = 0;
    }

    fn word(&mut self) -> u32 {
        if self.i >= N {
            self.refill();
        }
        let mut y = self.x[self.i];
        self.i += 1;
        y ^= y >> 11;
        y ^= (y << 7) & 0x9d2c_5680;
        y ^= (y << 15) & 0xefc6_0000;
        y ^= y >> 18;
        y
    }

    /// QRandomGenerator::generateDouble: the top 53 bits of two words, the
    /// first the low half.
    pub fn double(&mut self) -> f64 {
        let low = u64::from(self.word());
        let high = u64::from(self.word());
        let x = (low | (high << 32)) >> 11;
        x as f64 / (1u64 << 53) as f64
    }
}

thread_local! {
    static DOUBLES: RefCell<HashMap<u32, [f64; 4]>> = RefCell::new(HashMap::new());
    static WORDS: RefCell<HashMap<u32, u32>> = RefCell::new(HashMap::new());
}

/// The first four doubles `QRandomGenerator(seed)` gives (`seededDoubles`),
/// remembered: seeding runs the whole set-up, and a letter's pose asks for a
/// dozen.
pub fn seeded_doubles(seed: u32) -> [f64; 4] {
    DOUBLES.with(|memo| {
        let mut memo = memo.borrow_mut();
        if let Some(&values) = memo.get(&seed) {
            return values;
        }
        if memo.len() >= 65536 {
            memo.clear();
        }
        let mut twister = Twister::seeded(seed);
        let values = [twister.double(), twister.double(), twister.double(), twister.double()];
        memo.insert(seed, values);
        values
    })
}

/// The first word `QRandomGenerator(seed)` gives (`seededWord`), remembered.
pub fn seeded_word(seed: u32) -> u32 {
    WORDS.with(|memo| {
        let mut memo = memo.borrow_mut();
        if let Some(&word) = memo.get(&seed) {
            return word;
        }
        if memo.len() >= 65536 {
            memo.clear();
        }
        let word = Twister::seeded(seed).word();
        memo.insert(seed, word);
        word
    })
}

// ---- MSVC's own answers where the standard leaves room ------------------------

fn max(a: f64, b: f64) -> f64 {
    if a < b {
        b
    } else {
        a
    }
}

fn min(a: f64, b: f64) -> f64 {
    if b < a {
        b
    } else {
        a
    }
}

/// std::clamp: the upper bound looked at first.
fn clamp(v: f64, lo: f64, hi: f64) -> f64 {
    if hi < v {
        hi
    } else if v < lo {
        lo
    } else {
        v
    }
}

/// int(x) and qint64(x) as MSVC makes them (cvttsd2si): the lowest value for
/// what does not fit, or is not a number.
fn int32(x: f64) -> i32 {
    #[cfg(target_arch = "x86_64")]
    {
        // SAFETY: SSE2 is part of x86_64.
        unsafe { std::arch::x86_64::_mm_cvttsd_si32(std::arch::x86_64::_mm_set_sd(x)) }
    }
    #[cfg(not(target_arch = "x86_64"))]
    {
        if x.is_nan() || x >= 2147483648.0 || x < -2147483648.0 {
            i32::MIN
        } else {
            x as i32
        }
    }
}

fn int64(x: f64) -> i64 {
    #[cfg(target_arch = "x86_64")]
    {
        // SAFETY: SSE2 is part of x86_64.
        unsafe { std::arch::x86_64::_mm_cvttsd_si64(std::arch::x86_64::_mm_set_sd(x)) }
    }
    #[cfg(not(target_arch = "x86_64"))]
    {
        if x.is_nan() || x >= 9223372036854775808.0 || x < -9223372036854775808.0 {
            i64::MIN
        } else {
            x as i64
        }
    }
}

extern "C" {
    // The C runtime's, as std::pow and std::cos call them in the C++.
    fn pow(x: f64, y: f64) -> f64;
    fn cos(x: f64) -> f64;
}

// ---- The pose ------------------------------------------------------------------

/// A value that drifts between random points, one point per wiggle, smoothed
/// (`wiggleAt`); Posterize samples the clock in steps.
pub fn wiggle_at(stream: u32, seconds: f64, speed: f64, posterize: f64) -> f64 {
    wiggle_phased(stream, seconds, speed, posterize, 0.0)
}

/// `wiggle_at` with the wander `cycles` wiggles further on (Phase). Nought
/// cycles is `wiggleAt` to the bit: adding nought changes no number.
pub fn wiggle_phased(stream: u32, seconds: f64, speed: f64, posterize: f64, cycles: f64) -> f64 {
    if speed <= 0.0 {
        return 0.0;
    }
    let mut seconds = seconds;
    if posterize > 0.0 {
        seconds = (seconds * posterize).floor() / posterize;
    }
    let position = seconds * speed + cycles;
    let step = position.floor();
    let pick = |at: f64| seeded_doubles(stream ^ (int64(at).wrapping_mul(2_654_435_761) as u32))[0] * 2.0 - 1.0;
    let from = pick(step);
    let to = pick(step + 1.0);
    let mut blend = position - step;
    blend = blend * blend * (3.0 - 2.0 * blend);
    from + (to - from) * blend
}

/// What the Wiggle has beyond the C++'s -- After Effects' Wiggly selector: how
/// much the letters wiggle as one, how far on in its wander each one is, which
/// wander it is, and the amounts it goes between. None of it asked for
/// ([`Wiggly::default`]) is the Wiggle the C++ draws, to the bit.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Wiggly {
    /// 0: each letter wanders on its own; 1: all of them as one.
    pub correlation: f64,
    /// Degrees every letter is put on in its wander: 360 is one whole wiggle.
    pub temporal_phase: f64,
    /// Degrees more for each rank along, as the animation's Direction ranks
    /// them: with Correlation at 1 a wave runs along the text.
    pub spatial_phase: f64,
    /// Position's X and Y wander as one, along the diagonal.
    pub lock: bool,
    /// Which wander it is, added to what the animation's own Seed makes of it.
    pub seed: i32,
    /// The least and most the wander reaches, in percent of the amounts.
    pub min: f64,
    pub max: f64,
}

impl Default for Wiggly {
    fn default() -> Wiggly {
        Wiggly { correlation: 0.0, temporal_phase: 0.0, spatial_phase: 0.0, lock: false, seed: 0, min: -100.0, max: 100.0 }
    }
}

impl Wiggly {
    /// How far the wander goes either way, as times the amounts: 1 between
    /// -100 and 100.
    pub fn swing(&self) -> f64 {
        self.min.abs().max(self.max.abs()) / 100.0
    }

    /// One channel of the wander of the letter of rank `rank` at `seconds`,
    /// from -1 to 1, or from Min to Max Amount.
    pub fn noise(&self, a: &PoseSettings, rank: i32, seconds: f64, channel: u32) -> f64 {
        let base = (a.seed as u32).wrapping_mul(2_166_136_261).wrapping_add((self.seed as u32).wrapping_mul(0x9e37_79b9));
        let cycles = (self.temporal_phase + f64::from(rank) * self.spatial_phase) / 360.0;
        let at = |stream: u32| wiggle_phased(stream.wrapping_add(channel.wrapping_mul(2749)), seconds, a.wiggle_speed, a.wiggle_posterize, cycles);
        let mut v = at(base.wrapping_add((rank as u32).wrapping_mul(16_777_619)));
        if self.correlation > 0.0 {
            // The wander all the letters share, a stream no rank has.
            let common = at(base.wrapping_add(0x68e3_1da4));
            v += (common - v) * self.correlation.min(1.0);
        }
        if self.min == -100.0 && self.max == 100.0 {
            v
        } else {
            (self.min + (v + 1.0) * 0.5 * (self.max - self.min)) / 100.0
        }
    }
}

/// How much of an animation reaches the part of the text from..to (0..1)
/// (`rangeWeight`), from the Range's Start, End and Offset in percent.
pub fn range_weight(shape: i32, start: f64, end: f64, offset: f64, from: f64, to: f64) -> f64 {
    let (mut start, mut end) = (start / 100.0, end / 100.0);
    let offset = offset / 100.0;
    if start > end {
        std::mem::swap(&mut start, &mut end);
    }
    start += offset;
    end += offset;
    if shape == 0 {
        // Square: how much of the letter's own part lies inside.
        let width = max(1e-9, to - from);
        return clamp((min(to, end) - max(from, start)) / width, 0.0, 1.0);
    }
    let middle = (from + to) / 2.0;
    if end - start < 1e-9 || middle < start || middle > end {
        return 0.0;
    }
    let x = (middle - start) / (end - start);
    match shape {
        1 => x,
        2 => 1.0 - x,
        3 => 1.0 - (2.0 * x - 1.0).abs(),
        // SAFETY: the C runtime's pow and cos take any double.
        4 => max(0.0, 1.0 - unsafe { pow(2.0 * x - 1.0, std::hint::black_box(2.0)) }).sqrt(),
        _ => 0.5 - 0.5 * unsafe { cos(2.0 * std::f64::consts::PI * x) },
    }
}

/// An animator's settings, read once from its JSON by the C++ (what
/// `animatorPose` asked of it with `toDouble`, `toInt`, `toBool`).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct PoseSettings {
    pub x: f64,
    pub y: f64,
    pub scale: f64,
    pub rotation: f64,
    pub opacity: f64,
    pub out_x: f64,
    pub out_y: f64,
    pub out_scale: f64,
    pub out_rotation: f64,
    pub out_opacity: f64,
    pub tracking: f64,
    pub out_tracking: f64,
    pub skew: f64,
    pub out_skew: f64,
    pub blur: f64,
    pub out_blur: f64,
    pub color_amount: f64,
    pub wiggle_speed: f64,
    pub wiggle_posterize: f64,
    pub wiggle_position: f64,
    pub wiggle_scale: f64,
    pub wiggle_rotation: f64,
    pub wiggle_opacity: f64,
    pub mode: i32,
    pub seed: i32,
    pub range_shape: i32,
    pub separate: u8,
    pub pop: u8,
}

/// What a pose is asked about: the letter, the frame, and what the C++ worked
/// out of the project for it.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct PoseQuestion {
    pub time: f64,
    pub rank: i32,
    pub count: i32,
    pub fps: i32,
    /// The part of the text the letter covers, 0..1.
    pub from: f64,
    pub to: f64,
    /// Letters from the middle of its line (none without a place).
    pub track: f64,
    /// In and Out, 0..1, at the letter's own time.
    pub t: f64,
    pub out: f64,
    /// The Range's Start, End and Offset at the frame, in percent.
    pub range_start: f64,
    pub range_end: f64,
    pub range_offset: f64,
}

/// The pose, but for what the C++ keeps of its own (the pivot, the tint's colour).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Pose {
    pub offset_x: f64,
    pub offset_y: f64,
    pub scale: f64,
    pub rotation: f64,
    pub opacity: f64,
    pub skew: f64,
    pub blur: f64,
    pub tint_amount: f64,
}

const _: () = {
    assert!(std::mem::size_of::<PoseSettings>() == 200);
    assert!(std::mem::offset_of!(PoseSettings, mode) == 184);
    assert!(std::mem::size_of::<PoseQuestion>() == 88);
    assert!(std::mem::offset_of!(PoseQuestion, from) == 24);
    assert!(std::mem::size_of::<Pose>() == 64);
};

/// One animator's pose of one letter (`animatorPose`).
pub fn animator_pose(a: &PoseSettings, q: &PoseQuestion) -> Pose {
    animator_pose_reached(a, q, range_weight(a.range_shape, q.range_start, q.range_end, q.range_offset, q.from, q.to))
}

/// The same with how much reaches the letter given: what a Range Amount makes
/// of the Range's own answer, 0 to 1.
pub fn animator_pose_reached(a: &PoseSettings, q: &PoseQuestion, reach: f64) -> Pose {
    animator_pose_wiggly(a, q, reach, &Wiggly::default())
}

/// The same with the Wiggle's Correlation, Phase, Seed, Lock Dimensions and Min
/// and Max Amount as well, which the C++ does not have.
pub fn animator_pose_wiggly(a: &PoseSettings, q: &PoseQuestion, reach: f64, w: &Wiggly) -> Pose {
    let (t, out) = (q.t, q.out);
    let (mut dx, mut dy) = (a.x, a.y);
    let mut scale = a.scale / 100.0;
    let mut rotation = a.rotation;
    let opacity = a.opacity / 100.0;
    let rank = q.rank;
    let moves = dx.abs() > 1e-9 || dy.abs() > 1e-9;
    let grows = (scale - 1.0).abs() > 1e-9;
    let other_way = |s: f64, way: f64| {
        if way > 0.0 {
            s
        } else if s >= 1.0 {
            1.0 / s
        } else {
            2.0 - s
        }
    };
    if a.mode == 2 {
        // ZigZag, by turns.
        let sign = if rank % 2 != 0 { -1.0 } else { 1.0 };
        if moves && grows {
            let way = if (rank / 2) % 2 != 0 { -1.0 } else { 1.0 };
            if rank % 2 == 0 {
                dx *= way;
                dy *= way;
                scale = 1.0;
            } else {
                scale = other_way(scale, way);
                dx = 0.0;
                dy = 0.0;
            }
        } else {
            dx *= sign;
            dy *= sign;
            scale = other_way(scale, sign);
        }
        rotation *= sign;
    } else if a.mode == 1 {
        // Random: each letter dealt one move from shuffled hands.
        let seed = a.seed;
        let random = seeded_doubles(seed.wrapping_add(rank.wrapping_mul(7193)) as u32);
        let signed_share = |r: f64| {
            let v = r * 2.0 - 1.0;
            (if v < 0.0 { -1.0 } else { 1.0 }) * (0.5 + 0.5 * v.abs())
        };
        #[derive(Clone, Copy)]
        enum Move {
            Up,
            Down,
            Side,
            Grow,
        }
        let mut hand = [Move::Up; 4];
        let mut kinds = 0usize;
        if moves {
            hand[0] = Move::Up;
            hand[1] = Move::Down;
            hand[2] = Move::Side;
            kinds = 3;
        }
        if grows {
            hand[kinds] = Move::Grow;
            kinds += 1;
        }
        let share = 0.5 + 0.5 * random[1];
        let vertical = if dy.abs() > 1e-9 { dy.abs() } else { dx.abs() };
        let sideways = if dx.abs() > 1e-9 { dx.abs() } else { dy.abs() };
        let grown = scale;
        dx = 0.0;
        dy = 0.0;
        scale = 1.0;
        if kinds > 0 {
            let k = kinds as i32;
            let shuffle = seeded_doubles(
                (seed as u32).wrapping_mul(2_654_435_761).wrapping_add(((rank / k) as u32).wrapping_mul(40503)).wrapping_add(977),
            );
            let mut i = k - 1;
            while i > 0 {
                let j = i.min(int32(shuffle[(i - 1) as usize] * f64::from(i + 1)));
                hand.swap(i as usize, j as usize);
                i -= 1;
            }
            match hand[(rank % k) as usize] {
                Move::Up => dy = -vertical * share,
                Move::Down => dy = vertical * share,
                Move::Side => dx = (if random[0] < 0.5 { -1.0 } else { 1.0 }) * sideways * share,
                Move::Grow => scale = 1.0 + (grown - 1.0) * share,
            }
        }
        // Rotation is a gacha: about half the letters turn, one always does.
        let always = (seeded_word((seed as u32) ^ 0x5bd1_e995) % (q.count.max(1) as u32)) as i32;
        rotation = if random[2] < 0.5 || rank == always { rotation * signed_share(random[3]) } else { 0.0 };
    }
    let separate = a.separate != 0;
    let ox = if separate { a.out_x } else { -dx };
    let oy = if separate { a.out_y } else { -dy };
    let os = if separate { a.out_scale / 100.0 } else { scale };
    let orr = if separate { a.out_rotation } else { -rotation };
    let oo = if separate { a.out_opacity / 100.0 } else { opacity };
    // How far out of place, in and out, where the Range lets it reach.
    let away = (1.0 - t) * reach;
    let gone = out * reach;
    let tracking = a.tracking;
    let out_tracking = if separate { a.out_tracking } else { tracking };
    let track = q.track;
    let mut pose = Pose {
        offset_x: dx * away + ox * gone + track * (tracking * away + out_tracking * gone),
        offset_y: dy * away + oy * gone,
        scale: (1.0 + (scale - 1.0) * away) * (1.0 + (os - 1.0) * gone),
        rotation: rotation * away + orr * gone,
        opacity: 1.0,
        skew: a.skew * away + (if separate { a.out_skew } else { -a.skew }) * gone,
        blur: max(0.0, a.blur * away + (if separate { a.out_blur } else { a.blur }) * gone),
        tint_amount: 0.0,
    };
    if a.color_amount > 0.0 {
        pose.tint_amount = clamp(a.color_amount / 100.0 * min(1.0, (1.0 - t) + out) * reach, 0.0, 1.0);
    }
    let pop = a.pop != 0;
    let in_opacity = if pop {
        if t <= 0.0001 && reach > 0.5 {
            0.0
        } else {
            1.0
        }
    } else {
        1.0 + (opacity - 1.0) * away
    };
    let out_opacity = if pop {
        if out >= 0.9999 && reach > 0.5 {
            0.0
        } else {
            1.0
        }
    } else {
        1.0 + (oo - 1.0) * gone
    };
    pose.opacity = clamp(in_opacity * out_opacity, 0.0, 1.0);
    // Wiggle rides on whatever the in and out transforms have settled on; every
    // letter and every channel draws from its own stream.
    let speed = a.wiggle_speed;
    if speed > 0.0 {
        let seconds = q.time / f64::from(q.fps.max(1));
        let noise = |channel: u32| w.noise(a, rank, seconds, channel);
        let moved = a.wiggle_position * reach;
        pose.offset_x += noise(0) * moved;
        // Locked, Y goes the way X does.
        pose.offset_y += noise(u32::from(!w.lock)) * moved;
        pose.scale *= 1.0 + noise(2) * a.wiggle_scale / 100.0 * reach;
        pose.rotation += noise(3) * a.wiggle_rotation * reach;
        pose.opacity = clamp(pose.opacity * (1.0 + noise(4) * a.wiggle_opacity / 100.0 * reach), 0.0, 1.0);
    }
    pose
}

/// Flip X, Flip Y, Scramble and Roll, read from an animator's settings: what
/// of `animatorPose` the C side's [`PoseSettings`] does not carry.
#[derive(Clone, Copy, Debug, Default)]
pub struct TurnSettings {
    pub flip_x: f64,
    pub flip_y: f64,
    pub out_flip_x: f64,
    pub out_flip_y: f64,
    pub scramble: bool,
    /// Changes a second, while scrambling.
    pub rate: f64,
    /// Which characters (ScrambleSet).
    pub set: i32,
    pub roll: bool,
    /// Places a rolling letter starts away.
    pub steps: f64,
    /// Position Z (After Effects' text animator's; the Qt program has none):
    /// how far in depth a letter is while out of place, and as it leaves --
    /// above nought away from the viewer.
    pub depth: f64,
    pub out_depth: f64,
}

/// How far the eye is from a letter in its place: Flip's distance
/// (kLetterFlipDistance), which Position Z is seen from too.
pub const LETTER_DISTANCE: f64 = 2000.0;

/// How large a letter `depth` away from its place looks, seen from
/// [`LETTER_DISTANCE`]: half as large twice as far. None where it has come
/// within 40 px of the eye, or gone past it, and is not seen.
pub fn depth_scale(depth: f64) -> Option<f64> {
    let far = LETTER_DISTANCE + depth;
    (far >= 40.0).then(|| LETTER_DISTANCE / far)
}

/// What a letter shows in place of itself: from set `set`, the character
/// number `pick`, or with `roll` not nought the one that many before its own.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Scramble {
    pub set: i32,
    pub pick: u32,
    pub roll: i64,
}

/// One animator's turning over of one letter, and what it shows.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Turns {
    /// Degrees the letter is turned over in depth, its top towards the
    /// viewer, and about its upright.
    pub flip_x: f64,
    pub flip_y: f64,
    pub scramble: Option<Scramble>,
    /// How far in depth (Position Z), above nought away from the viewer.
    pub depth: f64,
}

/// A well-stirred number from another, for Scramble's picks (scrambleHash).
pub fn scramble_hash(mut x: u32) -> u32 {
    x ^= x >> 16;
    x = x.wrapping_mul(0x7feb_352d);
    x ^= x >> 15;
    x = x.wrapping_mul(0x846c_a68b);
    x ^= x >> 16;
    x
}

/// The Flip, Scramble and Roll of animatorPose: `letter` the glyph's number
/// in its text, `reach` what its Range lets through.
pub fn animator_turns(s: &TurnSettings, a: &PoseSettings, q: &PoseQuestion, reach: f64, letter: u32) -> Turns {
    let (away, gone) = ((1.0 - q.t) * reach, q.out * reach);
    let separate = a.separate != 0;
    let mut turns = Turns {
        flip_x: s.flip_x * away + (if separate { s.out_flip_x } else { -s.flip_x }) * gone,
        flip_y: s.flip_y * away + (if separate { s.out_flip_y } else { -s.flip_y }) * gone,
        scramble: None,
        // Coming from far away, it goes on towards the eye, as a Position
        // leaves the other way.
        depth: s.depth * away + (if separate { s.out_depth } else { -s.depth }) * gone,
    };
    let set = s.set.clamp(0, 7);
    // Out of place, the letter shows other characters, a new one `rate` times
    // a second, each letter at moments of its own.
    if s.scramble && reach > 0.5 && (q.t < 1.0 - 1e-9 || q.out > 1e-9) {
        let rate = s.rate.clamp(0.01, 1000.0);
        let stream = scramble_hash((a.seed as u32).wrapping_mul(2_654_435_761).wrapping_add(letter.wrapping_mul(40503)).wrapping_add(0x5c3a));
        let phase = f64::from(stream >> 8) / 16_777_216.0;
        let step = (q.time / f64::from(q.fps.max(1)) * rate + phase).floor() as i64;
        turns.scramble = Some(Scramble { set, pick: scramble_hash(stream ^ (step as u64).wrapping_mul(2_246_822_519) as u32), roll: 0 });
    }
    // Rolling, the character `steps` places before it as far out of place as
    // it is, shown in place of Scramble where both are on.
    if s.roll {
        let rolled = s.steps.clamp(-100_000.0, 100_000.0) * (away - gone);
        let by = if rolled.is_finite() { rolled.clamp(-1e6, 1e6).round() as i64 } else { 0 };
        turns.scramble = (by != 0).then_some(Scramble { set, pick: 0, roll: by });
    }
    turns
}

pub mod ffi {
    use super::*;

    /// One animator's pose of one letter.
    #[no_mangle]
    pub unsafe extern "C" fn wavy_text_pose(settings: *const PoseSettings, question: *const PoseQuestion, pose: *mut Pose) {
        pose.write(animator_pose(&*settings, &*question));
    }

    /// The first four doubles QRandomGenerator(seed) gives, into `values`.
    #[no_mangle]
    pub unsafe extern "C" fn wavy_seeded_doubles(seed: u32, values: *mut f64) {
        let made = seeded_doubles(seed);
        std::ptr::copy_nonoverlapping(made.as_ptr(), values, 4);
    }

    /// The first word QRandomGenerator(seed) gives.
    #[no_mangle]
    pub extern "C" fn wavy_seeded_word(seed: u32) -> u32 {
        seeded_word(seed)
    }

    /// `wiggleAt`.
    #[no_mangle]
    pub extern "C" fn wavy_wiggle_at(stream: u32, seconds: f64, speed: f64, posterize: f64) -> f64 {
        wiggle_at(stream, seconds, speed, posterize)
    }

    /// `rangeWeight`, from the Range's numbers in percent.
    #[no_mangle]
    pub extern "C" fn wavy_range_weight(shape: i32, start: f64, end: f64, offset: f64, from: f64, to: f64) -> f64 {
        range_weight(shape, start, end, offset, from, to)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_standard_twister() {
        // std::mt19937 seeded with its default 5489 gives 3499211612 first; that
        // seeding is not seed_seq's, so the engine's own is checked alone here.
        let mut t = Twister { x: [0; N], i: N };
        t.x[0] = 5489;
        for i in 1..N {
            t.x[i] = 1_812_433_253u32.wrapping_mul(t.x[i - 1] ^ (t.x[i - 1] >> 30)).wrapping_add(i as u32);
        }
        assert_eq!(t.word(), 3_499_211_612);
        // The 10000th number, as the standard requires of mt19937.
        for _ in 1..9999 {
            t.word();
        }
        assert_eq!(t.word(), 4_123_659_995);
    }

    #[test]
    fn doubles_are_in_range_and_remembered() {
        for seed in [0u32, 1, 2, 7193, u32::MAX] {
            let d = seeded_doubles(seed);
            assert!(d.iter().all(|&v| (0.0..1.0).contains(&v)));
            assert_eq!(seeded_doubles(seed), d);
        }
    }

    /// Position Z: as far in depth as the letter is out of place, going on
    /// towards the eye as it leaves unless it leaves its own way; seen half
    /// as large twice as far, and not at all at the eye.
    #[test]
    fn a_letter_goes_in_depth_and_comes_on() {
        let s = TurnSettings { depth: 1000.0, out_depth: 500.0, ..TurnSettings::default() };
        let a = PoseSettings::default();
        let at = |t: f64, out: f64, separate: bool| {
            let a = PoseSettings { separate: u8::from(separate), ..a };
            animator_turns(&s, &a, &PoseQuestion { t, out, ..PoseQuestion::default() }, 1.0, 0).depth
        };
        assert_eq!((at(0.0, 0.0, false), at(0.5, 0.0, false), at(1.0, 0.0, false)), (1000.0, 500.0, 0.0));
        assert_eq!(at(1.0, 1.0, false), -1000.0, "on past its place, towards the eye");
        assert_eq!(at(1.0, 1.0, true), 500.0, "or where Out says");
        assert_eq!(depth_scale(0.0), Some(1.0));
        assert_eq!(depth_scale(LETTER_DISTANCE), Some(0.5));
        assert_eq!(depth_scale(-1000.0), Some(2.0));
        assert_eq!(depth_scale(-LETTER_DISTANCE), None, "at the eye");
        assert_eq!(depth_scale(-5000.0), None, "behind it");
    }

    #[test]
    fn whole_range_reaches_all() {
        assert_eq!(range_weight(0, 0.0, 100.0, 0.0, 0.25, 0.5), 1.0);
        assert_eq!(range_weight(1, 0.0, 100.0, 0.0, 0.0, 0.5), 0.25);
    }

    /// A letter that has arrived and wiggles: its pose is the wiggle alone.
    fn wiggling() -> (PoseSettings, PoseQuestion) {
        let a = PoseSettings {
            scale: 100.0,
            opacity: 100.0,
            out_scale: 100.0,
            out_opacity: 100.0,
            wiggle_speed: 2.0,
            wiggle_position: 40.0,
            wiggle_scale: 20.0,
            wiggle_rotation: 30.0,
            wiggle_opacity: 50.0,
            seed: 1,
            ..PoseSettings::default()
        };
        let q = PoseQuestion { time: 17.0, rank: 0, count: 8, fps: 30, from: 0.0, to: 0.125, t: 1.0, out: 0.0, range_end: 100.0, ..PoseQuestion::default() };
        (a, q)
    }

    fn at_rank(a: &PoseSettings, q: &PoseQuestion, w: &Wiggly, rank: i32, time: f64) -> Pose {
        animator_pose_wiggly(a, &PoseQuestion { rank, time, ..*q }, 1.0, w)
    }

    /// `wiggle_at` is what it was before there were phases: the same numbers to
    /// the bit, which is what the C++ makes.
    #[test]
    fn wiggle_at_is_what_the_cpp_has() {
        let old = |stream: u32, seconds: f64, speed: f64, posterize: f64| {
            if speed <= 0.0 {
                return 0.0;
            }
            let mut seconds = seconds;
            if posterize > 0.0 {
                seconds = (seconds * posterize).floor() / posterize;
            }
            let position = seconds * speed;
            let step = position.floor();
            let pick = |at: f64| seeded_doubles(stream ^ (int64(at).wrapping_mul(2_654_435_761) as u32))[0] * 2.0 - 1.0;
            let (from, to) = (pick(step), pick(step + 1.0));
            let mut blend = position - step;
            blend = blend * blend * (3.0 - 2.0 * blend);
            from + (to - from) * blend
        };
        for stream in [0u32, 1, 977, 123_456_789, u32::MAX] {
            for (seconds, speed, posterize) in [(0.0, 1.0, 0.0), (0.37, 2.5, 0.0), (12.9, 0.1, 12.0), (-3.2, 7.0, 0.0), (100.0, 60.0, 5.0), (5.5, 0.0, 0.0)] {
                assert_eq!(wiggle_at(stream, seconds, speed, posterize).to_bits(), old(stream, seconds, speed, posterize).to_bits(), "{stream} {seconds} {speed}");
            }
        }
    }

    /// With none of the extras asked for the wiggle is the C++'s to the bit: each
    /// letter and channel on a stream of its own.
    #[test]
    fn a_plain_wiggly_is_the_cpp_wiggle_to_the_bit() {
        let (a, q) = wiggling();
        for rank in 0..6 {
            for time in [0.0, 3.0, 17.0, 121.5, 900.25] {
                let pose = at_rank(&a, &q, &Wiggly::default(), rank, time);
                let stream = (a.seed as u32).wrapping_mul(2_166_136_261).wrapping_add((rank as u32).wrapping_mul(16_777_619));
                let noise = |channel: u32| wiggle_at(stream.wrapping_add(channel.wrapping_mul(2749)), time / 30.0, 2.0, 0.0);
                assert_eq!(pose.offset_x, noise(0) * 40.0, "rank {rank} at {time}");
                assert_eq!(pose.offset_y, noise(1) * 40.0);
                assert_eq!(pose.scale, 1.0 + noise(2) * 20.0 / 100.0);
                assert_eq!(pose.rotation, noise(3) * 30.0);
                assert_eq!(pose.opacity, clamp(1.0 + noise(4) * 50.0 / 100.0, 0.0, 1.0));
                // And asked for by the name the C++ has.
                assert_eq!(pose, animator_pose_reached(&a, &PoseQuestion { rank, time, ..q }, 1.0));
            }
        }
        assert_eq!(Wiggly::default().swing(), 1.0);
    }

    /// Correlation brings the letters together: at 1 they wiggle as one, at 0
    /// each on its own, and in between each is that share of the way to the
    /// wander they share.
    #[test]
    fn correlation_brings_the_letters_together() {
        let (a, q) = wiggling();
        let offsets = |c: f64| -> Vec<f64> { (0..5).map(|r| at_rank(&a, &q, &Wiggly { correlation: c, ..Wiggly::default() }, r, 17.0).offset_x).collect() };
        let (apart, half, together) = (offsets(0.0), offsets(0.5), offsets(1.0));
        assert!(together.windows(2).all(|w| (w[0] - w[1]).abs() < 1e-9), "{together:?}");
        assert!(apart.windows(2).all(|w| (w[0] - w[1]).abs() > 1e-3), "{apart:?}");
        for r in 0..5 {
            assert!((half[r] - (apart[r] + together[r]) / 2.0).abs() < 1e-9, "{r}: {half:?}");
        }
        // The shared wander is no letter's own: the first is not on it at half.
        assert!((half[0] - apart[0]).abs() > 1e-3);
    }

    /// Temporal Phase puts every letter on in its wander: 360 degrees is one
    /// wiggle, so a quarter of one at two a second is an eighth of a second.
    #[test]
    fn temporal_phase_puts_the_wander_on() {
        let (a, q) = wiggling();
        let phased = at_rank(&a, &q, &Wiggly { temporal_phase: 90.0, ..Wiggly::default() }, 3, 17.0);
        // 3.75 frames at thirty a second.
        let later = at_rank(&a, &q, &Wiggly::default(), 3, 17.0 + 3.75);
        assert!((phased.offset_x - later.offset_x).abs() < 1e-9 && (phased.rotation - later.rotation).abs() < 1e-9);
        let plain = at_rank(&a, &q, &Wiggly::default(), 3, 17.0);
        assert!((phased.offset_x - plain.offset_x).abs() > 1e-3);
        // A whole turn is a whole wiggle: half a second, fifteen frames.
        let whole = at_rank(&a, &q, &Wiggly { temporal_phase: 360.0, ..Wiggly::default() }, 3, 17.0);
        assert!((whole.offset_x - at_rank(&a, &q, &Wiggly::default(), 3, 32.0).offset_x).abs() < 1e-9);
        // Posterize keeps every letter stepping together, the phase on the pattern.
        let held = PoseSettings { wiggle_posterize: 4.0, ..a };
        let (x, y) = (at_rank(&held, &q, &Wiggly { temporal_phase: 90.0, ..Wiggly::default() }, 0, 17.0), at_rank(&held, &q, &Wiggly { temporal_phase: 90.0, ..Wiggly::default() }, 0, 18.0));
        assert_eq!(x.offset_x, y.offset_x, "the same step, 17 and 18 frames at four a second");
    }

    /// With Correlation at 1 and a Spatial Phase, a wave runs along the letters:
    /// each is the one before a share of a wiggle on.
    #[test]
    fn spatial_phase_runs_a_wave_along_the_letters() {
        let (a, q) = wiggling();
        let w = Wiggly { correlation: 1.0, spatial_phase: 90.0, ..Wiggly::default() };
        let first = at_rank(&a, &q, &w, 0, 17.0);
        for rank in 1..5 {
            let this = at_rank(&a, &q, &w, rank, 17.0);
            // A quarter of a wiggle, 3.75 frames, on from the one before.
            let same = at_rank(&a, &q, &w, 0, 17.0 + 3.75 * f64::from(rank));
            assert!((this.offset_x - same.offset_x).abs() < 1e-9 && (this.offset_y - same.offset_y).abs() < 1e-9 && (this.rotation - same.rotation).abs() < 1e-9, "rank {rank}");
        }
        assert!((at_rank(&a, &q, &w, 1, 17.0).offset_x - first.offset_x).abs() > 1e-3);
    }

    /// Locked, Position's X and Y wander as one, along the diagonal; nothing
    /// else changes.
    #[test]
    fn locked_dimensions_wander_along_the_diagonal() {
        let (a, q) = wiggling();
        let free = at_rank(&a, &q, &Wiggly::default(), 2, 17.0);
        let locked = at_rank(&a, &q, &Wiggly { lock: true, ..Wiggly::default() }, 2, 17.0);
        assert!((free.offset_x - free.offset_y).abs() > 1e-3);
        assert_eq!(locked.offset_x, locked.offset_y);
        assert_eq!(locked.offset_x, free.offset_x);
        assert_eq!((locked.scale, locked.rotation, locked.opacity), (free.scale, free.rotation, free.opacity));
    }

    /// Another seed is another wander; the same one is the same, and 0 is the
    /// wander there was before there were seeds.
    #[test]
    fn another_seed_is_another_wander() {
        let (a, q) = wiggling();
        let of = |seed: i32| at_rank(&a, &q, &Wiggly { seed, ..Wiggly::default() }, 1, 17.0).offset_x;
        assert_eq!(of(0), at_rank(&a, &q, &Wiggly::default(), 1, 17.0).offset_x);
        assert_eq!(of(5), of(5));
        assert!(of(5) != of(0) && of(5) != of(6));
        // The animation's own Seed still moves it.
        let other = PoseSettings { seed: 2, ..a };
        assert!(at_rank(&other, &q, &Wiggly::default(), 1, 17.0).offset_x != of(0));
    }

    /// Min and Max Amount say between what the wander goes: both at 50 hold it
    /// at half, 0 and 100 keep it to one side, and past 100 it goes further than
    /// the amounts.
    #[test]
    fn min_and_max_amount_bound_the_wander() {
        let (a, q) = wiggling();
        let sample = |min: f64, max: f64| -> Vec<f64> {
            (0..600).map(|i| at_rank(&a, &q, &Wiggly { min, max, ..Wiggly::default() }, i % 4, f64::from(i) * 1.7).offset_x / 40.0).collect()
        };
        assert!(sample(50.0, 50.0).iter().all(|v| (v - 0.5).abs() < 1e-12));
        let one_way = sample(0.0, 100.0);
        assert!(one_way.iter().all(|&v| (-1e-12..=1.0 + 1e-12).contains(&v)));
        assert!(one_way.iter().copied().fold(0.0, f64::max) > 0.6, "it gets near the top");
        let both = sample(-100.0, 100.0);
        assert!(both.iter().any(|&v| v < -0.5) && both.iter().any(|&v| v > 0.5));
        assert!(sample(-300.0, 300.0).iter().any(|&v| v.abs() > 1.5));
        assert_eq!(Wiggly { min: -300.0, max: 50.0, ..Wiggly::default() }.swing(), 3.0);
    }
}
