//! The playhead moved by hand, over frames that are not drawn yet and take
//! longer to draw than it stays on them. Drawn where it is, each would be up long
//! after it went by. So what is drawn is where it will be once the frame is done:
//! by all the lanes the pre-render has, one begun after another at even
//! distances, each let finish; and what is up is the nearest of the frames there
//! are. None is drawn in vain: they are kept as any the pre-render draws, and a
//! hand looking for a moment comes back over them, where they lie closer each
//! time. The frame it rests on is drawn as it always was, before any other.
//!
//! A key held down that takes it from frame to frame is such a hand: each frame would
//! be given up for the next, a thirtieth of a second later, and none be seen until the
//! key is let go of.

use std::collections::VecDeque;
use std::ops::RangeInclusive;
use std::time::{Duration, Instant};

/// How far back its speed is told from.
const LOOKS_BACK: Duration = Duration::from_millis(100);
/// Not moved for so long, it rests.
const RESTS: Duration = Duration::from_millis(80);
/// The same of a key held down, which comes again as seldom as ten times a second: three
/// steps in so long are its own. (Pressed anew for each, a frame is to be looked at.)
const KEYS_LOOK_BACK: Duration = Duration::from_millis(250);
const KEYS_REST: Duration = Duration::from_millis(130);
/// And once no key is down.
const LET_GO: Duration = Duration::from_millis(40);
/// How far from where it will be a frame is drawn for it, those nearer being
/// there already.
const REACH: i32 = 12;

/// Where a hand had the playhead of late.
#[derive(Default)]
pub struct Hand {
    seen: VecDeque<(Instant, f64)>,
}

impl Hand {
    /// It is at `frame` now.
    pub fn is_at(&mut self, frame: f64, now: Instant) {
        self.was_at(frame, now, LOOKS_BACK);
    }

    fn was_at(&mut self, frame: f64, now: Instant, back: Duration) {
        if self.seen.back().is_none_or(|(_, last)| *last != frame) {
            self.seen.push_back((now, frame));
        }
        while self.seen.len() > 1 && now.duration_since(self.seen[0].0) > back {
            self.seen.pop_front();
        }
    }

    /// How fast it goes, in frames a millisecond, below nought backwards; None
    /// where it rests, goes from frame to frame, or has only jumped.
    pub fn speed(&self, now: Instant) -> Option<f64> {
        self.speed_until(now, RESTS)
    }

    fn speed_until(&self, now: Instant, rests: Duration) -> Option<f64> {
        let (&(began, from), &(at, to)) = (self.seen.front()?, self.seen.back()?);
        let ms = at.duration_since(began).as_secs_f64() * 1000.0;
        (self.seen.len() >= 3 && ms > 0.0 && now.duration_since(at) <= rests).then(|| (to - from) / ms)
    }
}

/// The playhead as a key held down takes it from frame to frame.
#[derive(Default)]
pub struct Key {
    hand: Hand,
    of: u64,
}

impl Key {
    /// It is at `frame` now, of the Main as `stamp` has it, any key being `down` or none: how
    /// fast it goes, where a key held down takes it there (`Hand::speed`).
    pub fn is_at(&mut self, frame: f64, stamp: u64, down: bool, now: Instant) -> Option<f64> {
        if self.of != stamp {
            *self = Key { hand: Hand::default(), of: stamp };
        }
        self.hand.was_at(frame, now, KEYS_LOOK_BACK);
        self.hand.speed_until(now, if down { KEYS_REST } else { LET_GO })
    }

    /// What it did until now is none of a key's.
    pub fn forget(&mut self) {
        self.hand.seen.clear();
    }
}

/// The frame to draw next for a playhead at `at` that goes `speed` frames a
/// millisecond, a frame taking `takes` of them and one begun every `every`: the
/// one it will be on then, or the nearest to that, of the frames `first` to
/// `last`. As far from those there are, or are being drawn (`there`, asked of a
/// stretch of frames), as the playhead goes between two of them, where there is
/// room for that -- else half as far, and so on: gone over once they lie evenly,
/// gone over again those between them are drawn.
pub fn aim(at: f64, speed: f64, (takes, every): (f64, f64), (first, last): (i32, i32), there: impl Fn(RangeInclusive<i32>) -> bool) -> Option<i32> {
    let then = (at + speed * takes).round().clamp(f64::from(first), f64::from(last.max(first))) as i32;
    let on = if speed < 0.0 { -1 } else { 1 };
    let mut apart = (speed.abs() * every).round().clamp(1.0, f64::from(REACH)) as i32;
    loop {
        let found = (0..=REACH).flat_map(|far| [then + far * on, then - far * on]).find(|f| (first..=last).contains(f) && !there(f - apart + 1..=f + apart - 1));
        if found.is_some() || apart == 1 {
            return found;
        }
        apart /= 2;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_hand_is_told_by_where_it_was_of_late() {
        let start = Instant::now();
        let at = |ms: u64| start + Duration::from_millis(ms);
        let mut hand = Hand::default();
        hand.is_at(10.0, at(0));
        hand.is_at(200.0, at(10));
        assert_eq!(hand.speed(at(12)), None, "a click elsewhere is no movement");
        // A frame every 10 ms, and what was longer ago makes no difference.
        for k in 0..30 {
            hand.is_at(200.0 + f64::from(k), at(200 + k as u64 * 10));
        }
        assert!((hand.speed(at(495)).unwrap() - 0.1).abs() < 1e-9);
        for k in 0..20 {
            hand.is_at(229.0 - f64::from(k) * 2.0, at(500 + k as u64 * 10));
        }
        assert!((hand.speed(at(695)).unwrap() + 0.2).abs() < 1e-9, "backwards");
        assert_eq!(hand.speed(at(800)), None, "it rests");
        // From frame to frame, each looked at.
        let mut slow = Hand::default();
        (0..10).for_each(|k| slow.is_at(f64::from(k), at(k as u64 * 90)));
        assert_eq!(slow.speed(at(815)), None);
    }

    #[test]
    fn a_key_held_down_is_a_hand_and_one_pressed_for_each_frame_is_none() {
        let start = Instant::now();
        let at = |ms: u64| start + Duration::from_millis(ms);
        // Again every 33 ms, and every 90 as a Mac has it at first: from the third on.
        for every in [33, 90] {
            let mut key = Key::default();
            let went: Vec<bool> = (0..6).map(|k| key.is_at(f64::from(k), 1, true, at(k as u64 * every)).is_some()).collect();
            assert_eq!(went, [false, false, true, true, true, true], "every {every} ms");
            let last = 5 * every;
            let speed = key.is_at(5.0, 1, true, at(last + 60)).unwrap();
            assert!((speed * every as f64 - 1.0).abs() < 1e-9, "{speed}");
            // Let go of, it rests at once; else once it ought to have come again.
            assert_eq!(key.is_at(5.0, 1, false, at(last + 60)), None);
            assert_eq!(key.is_at(5.0, 1, true, at(last + 140)), None);
        }
        // Pressed five times a second, each frame is looked at.
        let mut pressed = Key::default();
        assert!((0..9).all(|k| pressed.is_at(f64::from(k), 1, true, at(k as u64 * 200)).is_none()));
        // Nor is it one where the Main is another at every step.
        let mut edited = Key::default();
        assert!((0..9).all(|k| edited.is_at(f64::from(k), k as u64, true, at(k as u64 * 33)).is_none()));
    }

    #[test]
    fn what_is_drawn_is_where_the_playhead_will_be() {
        let none = |_: RangeInclusive<i32>| false;
        // (One begun every 5 ms: half a frame on.)
        let one = |ms: f64| (ms, 5.0);
        assert_eq!(aim(100.0, 0.1, one(300.0), (0, 500), none), Some(130));
        assert_eq!(aim(100.0, -0.1, one(300.0), (0, 500), none), Some(70));
        // Those there already are not drawn again: the nearest, further on first.
        let but = |drawn: RangeInclusive<i32>| move |asked: RangeInclusive<i32>| asked.into_iter().any(|f| drawn.contains(&f));
        assert_eq!(aim(100.0, 0.1, one(300.0), (0, 500), but(130..=130)), Some(131));
        assert_eq!(aim(100.0, -0.1, one(300.0), (0, 500), but(69..=71)), Some(68));
        assert_eq!(aim(100.0, 0.1, one(300.0), (0, 500), but(100..=200)), None, "all there");
        // Never past the ends of what plays.
        assert_eq!(aim(490.0, 0.1, one(300.0), (0, 500), none), Some(500));
        assert_eq!(aim(490.0, 0.1, one(300.0), (0, 500), but(496..=500)), Some(495));
        assert_eq!(aim(3.0, -0.5, one(300.0), (0, 500), none), Some(0));
    }

    #[test]
    fn they_lie_evenly_and_then_closer() {
        // One begun every 40 ms, the playhead four frames on by then: from one end
        // to the other and back, and there again.
        let mut drawn: Vec<i32> = Vec::new();
        let sweep = |back: bool, drawn: &mut Vec<i32>| {
            for k in 0..=25 {
                let (at, speed) = if back { (f64::from(100 - k * 4), -0.1) } else { (f64::from(k * 4), 0.1) };
                let there = |asked: RangeInclusive<i32>| drawn.iter().any(|f| asked.contains(f));
                let next = aim(at, speed, (200.0, 40.0), (0, 120), there);
                if let Some(f) = next {
                    assert!(!drawn.contains(&f));
                    drawn.push(f);
                }
            }
            let mut order = drawn.clone();
            order.sort_unstable();
            order.windows(2).filter(|w| w[1] - w[0] >= 4).count()
        };
        assert_eq!((sweep(false, &mut drawn), drawn.len()), (25, 26));
        let half = sweep(true, &mut drawn);
        assert!(half < 18, "{half} as far apart as before: {drawn:?}");
        let left = sweep(false, &mut drawn);
        assert!(left < 4, "{left} as far apart as before: {drawn:?}");
    }
}
