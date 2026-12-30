//! The timeline's keyframe maths: how a value travels from one key to the next.
//!
//! Moved from engine.cpp (`eased`, `segmentPoints` and the segment part of
//! `Property::keyedAt`) term for term, in the same order of operations, so
//! every animated value comes out bit for bit as it did. `--precision-self-test`
//! keeps the C++ it replaced and holds this to it.

/// How a key leaves for the next one. A name the editor does not know eases in
/// and out, as it always has.
pub const EASE_LINEAR: u32 = 0;
pub const EASE_HOLD: u32 = 1;
pub const EASE_IN: u32 = 2;
pub const EASE_OUT: u32 = 3;
pub const EASE_IN_OUT: u32 = 4;

/// One key, as C++ hands it over (`WavyKey` in wavy_core.h).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct WavyKey {
    pub frame: f64,
    pub value: f64,
    /// The handles of the segment that starts here: x out, y out, x in, y in.
    /// The x's are shares of the time to the next key; the y's are shares of
    /// the change in value, or with `absolute`, values added to this key's
    /// (y out) and the next key's (y in).
    pub curve: [f64; 4],
    pub ease: u32,
    /// The handles were set by hand (in the graph); otherwise `ease` says them.
    pub custom: u32,
    pub absolute: u32,
}

impl WavyKey {
    fn is_custom(&self) -> bool {
        self.custom != 0
    }
    fn is_absolute(&self) -> bool {
        self.absolute != 0
    }
}

/// The share of the way from a key to the next at `t`, the share of the time
/// between them: 0 before, 1 after, held at 0 for a hold key.
pub fn eased(t: f64, k: &WavyKey) -> f64 {
    if t <= 0.0 {
        return 0.0;
    }
    if t >= 1.0 {
        return 1.0;
    }
    if k.ease == EASE_HOLD {
        return 0.0;
    }
    if k.ease == EASE_LINEAR && !k.is_custom() {
        return t;
    }
    let p = if k.is_custom() {
        k.curve
    } else {
        match k.ease {
            EASE_IN => [0.42, 0.0, 1.0, 1.0],
            EASE_OUT => [0.0, 0.0, 0.58, 1.0],
            _ => [0.42, 0.0, 0.58, 1.0],
        }
    };
    // A cubic from (0, 0) to (1, 1) with these handles: where it is at `u`.
    let cubic = |a: f64, b: f64, u: f64| 3.0 * (1.0 - u) * (1.0 - u) * u * a + 3.0 * (1.0 - u) * u * u * b + u * u * u;
    // The `u` whose x is `t`, halved down to it in 24 steps, then its y.
    let u = halve(24, |u| cubic(p[0], p[2], u) < t, |lo, hi| (lo + hi) / 2.0);
    cubic(p[1], p[3], u)
}

/// Halving an interval `steps` times from 0..1: each step takes its middle
/// (`middle`), and keeps the upper half when `below` says so of it, the lower
/// otherwise. The last middle taken is returned.
///
/// Two steps a round: the next step's middle in either half is worked out
/// beside this step's, and this step's answer picks one. Every comparison is
/// the one a step at a time makes, on the same numbers, so the result is bit
/// for bit the same; but the next step no longer waits for this one to finish,
/// and the halving -- a chain of sums each needing the last -- takes about
/// half the time. (One step a round was half as fast as the C++ it replaced,
/// which leans on the processor guessing the comparison.)
#[inline(always)]
pub(crate) fn halve(steps: usize, below: impl Fn(f64) -> bool, middle: impl Fn(f64, f64) -> f64) -> f64 {
    let (mut lo, mut hi) = (0.0f64, 1.0f64);
    let mut last = 0.0f64;
    for _ in 0..steps / 2 {
        let mid = middle(lo, hi);
        let left = middle(lo, mid);
        let right = middle(mid, hi);
        let (here, if_lower, if_upper) = (below(mid), below(left), below(right));
        let (next_lo, next_hi, next, there) =
            if here { (mid, hi, right, if_upper) } else { (lo, mid, left, if_lower) };
        lo = if there { next } else { next_lo };
        hi = if there { next_hi } else { next };
        last = next;
    }
    if steps % 2 == 1 {
        let mid = middle(lo, hi);
        if below(mid) {
            lo = mid;
        } else {
            hi = mid;
        }
        last = mid;
    }
    let _ = (lo, hi);
    last
}

/// As `halve`, and the interval it ends with.
#[inline(always)]
fn halve_to(steps: usize, below: impl Fn(f64) -> bool, middle: impl Fn(f64, f64) -> f64) -> (f64, f64) {
    let (mut lo, mut hi) = (0.0f64, 1.0f64);
    for _ in 0..steps / 2 {
        let mid = middle(lo, hi);
        let left = middle(lo, mid);
        let right = middle(mid, hi);
        let (here, if_lower, if_upper) = (below(mid), below(left), below(right));
        let (next_lo, next_hi, next, there) =
            if here { (mid, hi, right, if_upper) } else { (lo, mid, left, if_lower) };
        lo = if there { next } else { next_lo };
        hi = if there { next_hi } else { next };
    }
    if steps % 2 == 1 {
        let mid = middle(lo, hi);
        if below(mid) {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    (lo, hi)
}

#[derive(Clone, Copy)]
pub struct Point {
    pub x: f64,
    pub y: f64,
}

pub(crate) fn lerp(a: Point, b: Point, t: f64) -> Point {
    Point { x: a.x + (b.x - a.x) * t, y: a.y + (b.y - a.y) * t }
}

/// The four points of a segment drawn with its handles where they are, in
/// frames and values (a curve set by hand with `absolute` y's).
fn absolute_points(a: &WavyKey, b: &WavyKey) -> [Point; 4] {
    let c = a.curve;
    let dt = b.frame - a.frame;
    [
        Point { x: a.frame, y: a.value },
        Point { x: a.frame + dt * c[0], y: a.value + c[1] },
        Point { x: a.frame + dt * c[2], y: b.value + c[3] },
        Point { x: b.frame, y: b.value },
    ]
}

pub(crate) fn on_curve(c: &[Point; 4], t: f64) -> Point {
    lerp(
        lerp(lerp(c[0], c[1], t), lerp(c[1], c[2], t), t),
        lerp(lerp(c[1], c[2], t), lerp(c[2], c[3], t), t),
        t,
    )
}

/// The value at `frame` between key `a` and the next key `b`.
pub fn segment_value(a: &WavyKey, b: &WavyKey, frame: f64) -> f64 {
    if a.is_custom() && a.is_absolute() && a.ease != EASE_HOLD {
        // The curve as drawn: the point on it at this frame, found by halving
        // 40 times, then the middle of what is left.
        let c = absolute_points(a, b);
        let (lo, hi) = halve_to(40, |t| on_curve(&c, t).x < frame, |lo, hi| (lo + hi) * 0.5);
        return on_curve(&c, (lo + hi) * 0.5).y;
    }
    a.value + (b.value - a.value) * eased((frame - a.frame) / (b.frame - a.frame), a)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(frame: f64, value: f64, ease: u32) -> WavyKey {
        WavyKey { frame, value, ease, ..WavyKey::default() }
    }

    #[test]
    fn the_layout_cpp_expects() {
        assert_eq!(std::mem::size_of::<WavyKey>(), 64);
        assert_eq!(std::mem::align_of::<WavyKey>(), 8);
    }

    #[test]
    fn ends_and_holds() {
        let linear = key(0.0, 0.0, EASE_LINEAR);
        assert_eq!(eased(-0.5, &linear), 0.0);
        assert_eq!(eased(1.5, &linear), 1.0);
        assert_eq!(eased(0.25, &linear), 0.25);
        assert_eq!(eased(0.75, &key(0.0, 0.0, EASE_HOLD)), 0.0);
    }

    #[test]
    fn easing_in_and_out_is_symmetric() {
        let both = key(0.0, 0.0, EASE_IN_OUT);
        assert!((eased(0.5, &both) - 0.5).abs() < 1e-6);
        assert!((eased(0.25, &both) + eased(0.75, &both) - 1.0).abs() < 1e-6);
        // In starts slow, out ends slow.
        assert!(eased(0.25, &key(0.0, 0.0, EASE_IN)) < 0.25);
        assert!(eased(0.25, &key(0.0, 0.0, EASE_OUT)) > 0.25);
    }

    #[test]
    fn a_straight_segment() {
        let a = key(0.0, 0.0, EASE_LINEAR);
        let b = key(10.0, 100.0, EASE_LINEAR);
        assert_eq!(segment_value(&a, &b, 5.0), 50.0);
        assert_eq!(segment_value(&a, &b, 0.0), 0.0);
    }

    #[test]
    fn a_curve_drawn_as_a_line_stays_a_line() {
        // Handles a third of the way along the straight line, as values.
        let a = WavyKey { frame: 0.0, value: 0.0, curve: [1.0 / 3.0, 100.0 / 3.0, 2.0 / 3.0, -100.0 / 3.0], ease: EASE_IN_OUT, custom: 1, absolute: 1 };
        let b = key(10.0, 100.0, EASE_LINEAR);
        for frame in [1.0, 2.5, 5.0, 7.5, 9.0] {
            assert!((segment_value(&a, &b, frame) - frame * 10.0).abs() < 1e-6, "frame {frame}");
        }
    }
}

#[cfg(test)]
mod speed {
    use super::*;
    // cargo test --release -- --ignored --nocapture
    #[test]
    #[ignore]
    fn two_million_values() {
        let keys: Vec<WavyKey> = (0..6)
            .map(|k| WavyKey {
                frame: k as f64 * 20.0,
                value: k as f64 * 7.5,
                ease: if k % 2 == 1 { EASE_IN_OUT } else { EASE_LINEAR },
                custom: (k == 3) as u32,
                absolute: (k == 3) as u32,
                ..WavyKey::default()
            })
            .collect();
        let clock = std::time::Instant::now();
        let mut sink = 0.0;
        for i in 0..2_000_000 {
            let frame = (i % 100) as f64 + 0.5;
            let s = ((frame / 20.0) as usize).min(4);
            sink += segment_value(&keys[s], &keys[s + 1], frame);
        }
        println!("rust alone: {:.1} ms ({sink})", clock.elapsed().as_secs_f64() * 1000.0);
    }
}

#[cfg(test)]
mod speed_cases {
    use super::*;
    #[test]
    #[ignore]
    fn each_kind() {
        let ease = WavyKey { frame: 0.0, value: 0.0, ease: EASE_IN_OUT, ..WavyKey::default() };
        let drawn = WavyKey { frame: 0.0, value: 0.0, curve: [0.42, 0.0, 0.58, 1.0], ease: EASE_IN_OUT, custom: 1, absolute: 1 };
        let end = WavyKey { frame: 20.0, value: 7.5, ..WavyKey::default() };
        for (name, a) in [("eased", ease), ("drawn", drawn)] {
            let clock = std::time::Instant::now();
            let mut sink = 0.0;
            for i in 0..2_000_000 {
                sink += segment_value(&a, &end, (i % 20) as f64 + 0.5);
            }
            println!("{name}: {:.1} ns a value ({sink})", clock.elapsed().as_secs_f64() * 1e9 / 2e6);
        }
    }
}
