//! What of a layer's picture is looked at, and what each of its effects has to make of it
//! for that.
//!
//! A floor in perspective is a picture of two and a half million pixels of which the frame
//! shows a sixth: the rest lies beside it, or behind the camera. Where nothing in it moves
//! it is made once, all of it, and kept. Where an effect moves it is another picture at
//! every frame, and five effects working on all of it are most of what the frame takes.
//!
//! So the squares of it that show are marked, sixteen pixels a side, and it is gone back
//! through the effects from the last: what one of them must make tells what the one before
//! it must (`packs::made_from`). Each then makes that much. The picture keeps its size and
//! its place all the same, and every pixel that shows is worked out from the very numbers it
//! is in the whole of it.

use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::sync::{Arc, Mutex};

use wavy_lanes::squares::{Squares, SQUARE};

use crate::over::Over;

const SIDE: f64 = SQUARE as f64;

/// The squares of a picture that are asked for.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Wanted {
    on: Vec<u8>,
    across: usize,
    down: usize,
    /// Of how many pixels the box they lie in has whole ones to the left of it and above
    /// (`bounds`).
    grain: i32,
}

impl Wanted {
    /// None of the squares of a picture this large.
    pub fn none((width, height): (i32, i32)) -> Wanted {
        let of = |pixels: i32| (pixels.max(1) as usize).div_ceil(SQUARE);
        let (across, down) = (of(width), of(height));
        Wanted { on: vec![0; across * down], across, down, grain: 1 }
    }

    /// The same for one that goes over the picture so many pixels at a time, from its corner
    /// on: the box they lie in begins between two of those.
    pub fn in_grains_of(self: Arc<Wanted>, pixels: i32) -> Arc<Wanted> {
        if pixels.max(1) == self.grain { self } else { Arc::new(Wanted { grain: pixels.max(1), ..Arc::unwrap_or_clone(self) }) }
    }

    /// All of them.
    pub fn whole(&self) -> Wanted {
        Wanted { on: vec![1; self.on.len()], ..*self }
    }

    pub fn squares(&self) -> Squares<'_> {
        Squares::new(&self.on, self.across)
    }

    /// As an effect of a pack is told of them (`Context::wanted`).
    pub fn told(&self) -> (*const u8, i32, i32) {
        (self.on.as_ptr(), self.across as i32, self.down as i32)
    }

    /// Whether the pixel in this column and row is asked for.
    pub fn on(&self, x: usize, y: usize) -> bool {
        self.on[y / SQUARE * self.across + x / SQUARE] != 0
    }

    /// How much of the picture that is, of 1.
    pub fn share(&self) -> f64 {
        self.on.iter().map(|&on| usize::from(on)).sum::<usize>() as f64 / self.on.len() as f64
    }

    /// Whether all are among them that are among the other.
    pub fn holds(&self, other: &Wanted) -> bool {
        self.on.len() == other.on.len() && self.on.iter().zip(&other.on).all(|(&mine, &theirs)| mine >= theirs)
    }

    /// Those of the other besides.
    pub fn join(&mut self, other: &Wanted) {
        self.on.iter_mut().zip(&other.on).for_each(|(mine, &theirs)| *mine |= theirs);
    }

    /// Told apart from any others by.
    pub fn key(&self) -> u64 {
        let mut h = std::collections::hash_map::DefaultHasher::new();
        (&self.on, self.across).hash(&mut h);
        h.finish()
    }

    /// Those that lie from one pixel to another along a side of `count` squares; of what
    /// lies past the picture's edge the outermost, which stands in for it.
    fn along(from: f64, to: f64, count: usize) -> std::ops::Range<usize> {
        // (What is no number may be anywhere.)
        if from.is_nan() || to.is_nan() {
            return 0..count;
        }
        let last = count as f64 - 1.0;
        let first = (from / SIDE).floor().clamp(0.0, last);
        first as usize..((to / SIDE).ceil() - 1.0).clamp(first, last) as usize + 1
    }

    /// The box of the picture's pixels, `size` large in all, that they lie in: no smaller
    /// than a square, though none is asked for.
    pub fn bounds(&self, (width, height): (i32, i32)) -> wavy_gpu::Part {
        let (mut left, mut top, mut right, mut bottom) = (self.across, self.down, 0, 0);
        for (k, _) in self.on.iter().enumerate().filter(|(_, &on)| on != 0) {
            let (x, y) = (k % self.across, k / self.across);
            (left, top, right, bottom) = (left.min(x), top.min(y), right.max(x + 1), bottom.max(y + 1));
        }
        if right == 0 {
            (left, top, right, bottom) = (0, 0, 1, 1);
        }
        let at = |k: usize, most: i32| ((k * SQUARE) as i32).min(most);
        let whole = |pixels: i32| pixels - pixels % self.grain;
        let (x, y) = (whole(at(left, width)), whole(at(top, height)));
        wavy_gpu::Part { at: (x, y), size: (at(right, width) - x, at(bottom, height) - y) }
    }

    /// The rows of that box they lie in, for the card to draw no others: each as far across
    /// as its squares lie apart, those next to one another together where that adds little.
    /// None of them where they are as good as all of it.
    pub fn rows(&self, size: (i32, i32)) -> wavy_gpu::Rows {
        /// The most lots of rows, and how much of the box is as good as all of it.
        const MANY: usize = 64;
        const ALL: f64 = 0.96;
        /// Squares from one to another, across and down.
        #[derive(Clone, Copy)]
        struct Lot {
            across: (usize, usize),
            down: (usize, usize),
        }
        impl Lot {
            fn squares(self) -> usize {
                (self.across.1 - self.across.0) * (self.down.1 - self.down.0)
            }
            fn with(self, next: Lot) -> Lot {
                Lot { across: (self.across.0.min(next.across.0), self.across.1.max(next.across.1)), down: (self.down.0, next.down.1) }
            }
        }
        let mut lots: Vec<Lot> = Vec::with_capacity(self.down);
        for (y, row) in self.on.chunks_exact(self.across).enumerate() {
            let on = |&on: &u8| on != 0;
            if let (Some(left), Some(right)) = (row.iter().position(on), row.iter().rposition(on)) {
                lots.push(Lot { across: (left, right + 1), down: (y, y + 1) });
            }
        }
        let mut adds = 0;
        loop {
            let mut fewer: Vec<Lot> = Vec::with_capacity(lots.len());
            for lot in &lots {
                match fewer.last_mut() {
                    Some(last) if last.with(*lot).squares() <= last.squares() + lot.squares() + adds => *last = last.with(*lot),
                    _ => fewer.push(*lot),
                }
            }
            lots = fewer;
            if lots.len() <= MANY {
                break;
            }
            adds = 2 * adds + 1;
        }
        let at = |k: usize, most: i32| ((k * SQUARE) as i32).min(most);
        let rows: Vec<wavy_gpu::Part> = lots
            .iter()
            .map(|lot| {
                let (x, y) = (at(lot.across.0, size.0), at(lot.down.0, size.1));
                wavy_gpu::Part { at: (x, y), size: (at(lot.across.1, size.0) - x, at(lot.down.1, size.1) - y) }
            })
            .collect();
        let pixels = |part: &wavy_gpu::Part| f64::from(part.size.0) * f64::from(part.size.1);
        if rows.iter().map(pixels).sum::<f64>() >= pixels(&self.bounds(size)) * ALL { wavy_gpu::Rows::default() } else { rows.into() }
    }

    /// How much of the picture the card draws for them, of 1.
    pub fn drawn(&self, size: (i32, i32)) -> f64 {
        let (made, rows) = (self.bounds(size), self.rows(size));
        let within = wavy_gpu::Within { made_rows: rows, ..wavy_gpu::Within::boxes(made, made) };
        within.pixels().1 / (f64::from(size.0) * f64::from(size.1))
    }

    /// Every square a box of the picture's pixels goes into: its left, top, right and bottom.
    pub fn mark(&mut self, [left, top, right, bottom]: [f64; 4]) {
        let columns = Wanted::along(left, right, self.across);
        for row in Wanted::along(top, bottom, self.down) {
            self.on[row * self.across..][columns.clone()].fill(1);
        }
    }

    /// Every square within so many pixels of a shape without a dent, told by its corners in
    /// turn.
    pub fn mark_shape(&mut self, corners: &[(f64, f64)], room: f64) {
        let (top, bottom) = corners.iter().fold((f64::MAX, f64::MIN), |(top, bottom), p| (top.min(p.1), bottom.max(p.1)));
        if corners.is_empty() || bottom + room < 0.0 || top - room > self.down as f64 * SIDE {
            return;
        }
        for row in Wanted::along(top - room, bottom + room, self.down) {
            let (above, below) = (row as f64 * SIDE - room, (row + 1) as f64 * SIDE + room);
            let (mut left, mut right) = (f64::MAX, f64::MIN);
            for (k, &p) in corners.iter().enumerate() {
                let q = corners[(k + 1) % corners.len()];
                let (from, to) = if p.1 <= q.1 { (p, q) } else { (q, p) };
                if to.1 < above || from.1 > below {
                    continue;
                }
                // As far as it goes between those two heights.
                let at = |y: f64| from.0 + (to.0 - from.0) * ((y - from.1) / (to.1 - from.1)).clamp(0.0, 1.0);
                let ends = if to.1 > from.1 { [at(above), at(below)] } else { [from.0, to.0] };
                (left, right) = ends.into_iter().fold((left, right), |(left, right), x| (left.min(x), right.max(x)));
            }
            if left <= right && right + room >= 0.0 && left - room <= self.across as f64 * SIDE {
                self.on[row * self.across..][Wanted::along(left - room, right + room, self.across)].fill(1);
            }
        }
    }

    /// With all that lies within so many pixels of them, across and down.
    pub fn grown(&self, by: f64) -> Wanted {
        if !(by < SIDE * self.across.max(self.down) as f64) {
            return self.whole();
        }
        let by = (by.max(0.0) / SIDE).ceil() as usize;
        let mut wide = self.clone();
        for (from, to) in self.on.chunks_exact(self.across).zip(wide.on.chunks_exact_mut(self.across)) {
            let mut at = 0;
            while let Some(first) = from[at..].iter().position(|&on| on != 0).map(|k| at + k) {
                let end = from[first..].iter().position(|&on| on == 0).map_or(self.across, |k| first + k);
                to[first.saturating_sub(by)..(end + by).min(self.across)].fill(1);
                at = end;
            }
        }
        let mut all = wide.clone();
        for (row, into) in all.on.chunks_exact_mut(self.across).enumerate() {
            for near in row.saturating_sub(by)..(row + by + 1).min(self.down) {
                into.iter_mut().zip(&wide.on[near * self.across..]).for_each(|(into, &on)| *into |= on);
            }
        }
        all
    }

    /// What they are made from, `from` telling of each square where all of it comes from
    /// (its left, top, right and bottom), and as many pixels round that as `room`. None
    /// where it cannot tell of one. (Asked of `many` squares a side at a time: so much the
    /// sooner told, and a little more than it need be.)
    pub fn made_from(&self, room: f64, many: usize, mut from: impl FnMut([f64; 4]) -> Option<[f64; 4]>) -> Option<Wanted> {
        let mut all = Wanted { on: vec![0; self.on.len()], ..*self };
        let side = SIDE * many as f64;
        for (down, rows) in self.on.chunks(self.across * many).enumerate() {
            for across in 0..self.across.div_ceil(many) {
                let columns = across * many..((across + 1) * many).min(self.across);
                if rows.chunks_exact(self.across).any(|row| row[columns.clone()].iter().any(|&on| on != 0)) {
                    let (x, y) = (across as f64 * side, down as f64 * side);
                    let b = from([x, y, x + side, y + side])?;
                    all.mark([b[0] - room, b[1] - room, b[2] + room, b[3] + room]);
                }
            }
        }
        Some(all)
    }
}

/// The moments of a frame's shutter. A layer's picture is made once for all of them, and
/// laid at each where the layer is then: of what shows at any of them.
#[derive(Default)]
pub(crate) struct Moments {
    /// None: not known, as within a group drawn at each of another shutter's.
    pub at: Vec<f64>,
    /// What shows of each picture, found by the first moment that is drawn (the lanes
    /// that draw them share it), with its key.
    shown: Mutex<HashMap<u64, (Arc<Wanted>, u64)>>,
    /// How each layer lies at them, in the view told apart by this (over.rs); None for one
    /// that is another picture at each of them.
    over: Mutex<HashMap<(usize, u64), Option<Arc<Over>>>>,
}

impl Moments {
    pub fn new(at: Vec<f64>) -> Moments {
        Moments { at, ..Moments::default() }
    }

    /// How layer `li` lies at them, `lies` telling that of all of them.
    pub fn over(&self, li: usize, view: u64, lies: impl FnOnce(&[f64]) -> Option<Over>) -> Option<Arc<Over>> {
        if self.at.len() < 2 {
            return None;
        }
        let mut over = self.over.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        over.entry((li, view)).or_insert_with(|| lies(&self.at).map(Arc::new)).clone()
    }

    /// What shows of the picture told apart by `picture`, `at` marking what does at one
    /// of them. None where they are not known.
    pub fn shown(&self, picture: u64, size: (i32, i32), mut at: impl FnMut(f64, &mut Wanted)) -> Option<(Arc<Wanted>, u64)> {
        if self.at.is_empty() {
            return None;
        }
        let mut shown = self.shown.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let found = shown.entry(picture).or_insert_with(|| {
            let mut all = Wanted::none(size);
            self.at.iter().for_each(|&moment| at(moment, &mut all));
            let key = all.key();
            (Arc::new(all), key)
        });
        Some(found.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rows(wanted: &Wanted) -> Vec<String> {
        wanted.on.chunks_exact(wanted.across).map(|row| row.iter().map(|&on| if on != 0 { '#' } else { '.' }).collect()).collect()
    }

    #[test]
    fn boxes_and_shapes_are_marked_where_they_lie() {
        let mut some = Wanted::none((100, 60));
        assert_eq!((some.across, some.down), (7, 4));
        some.mark([16.0, 0.0, 32.0, 16.0]);
        some.mark([40.0, 33.0, 90.0, 34.0]);
        assert_eq!(rows(&some), [".#.....", ".......", "..####.", "......."]);
        // What lies past an edge is stood in for by what lies along it.
        let mut past = Wanted::none((100, 60));
        past.mark([-400.0, 20.0, -300.0, 30.0]);
        past.mark([500.0, 900.0, 600.0, 901.0]);
        assert_eq!(rows(&past), [".......", "#......", ".......", "......#"]);
        past.mark([f64::NAN, 0.0, 1.0, 1.0]);
        assert_eq!(rows(&past)[0], "#######");
        // A wedge: narrow above, wide below. One beside the picture marks nothing.
        let mut wedge = Wanted::none((160, 64));
        wedge.mark_shape(&[(80.0, 0.0), (159.0, 63.0), (1.0, 63.0)], 0.0);
        assert_eq!(rows(&wedge), ["...####...", "..######..", ".########.", "##########"]);
        let before = wedge.clone();
        wedge.mark_shape(&[(200.0, 0.0), (300.0, 10.0), (200.0, 60.0)], 3.0);
        wedge.mark_shape(&[(0.0, 90.0), (300.0, 100.0), (20.0, 99.0)], 3.0);
        assert_eq!(wedge, before);
    }

    /// Every pixel of a shape lies in a square that is marked, wherever it is.
    #[test]
    fn a_shape_is_marked_whole() {
        let mut dice = 7u64;
        let mut next = |most: f64| {
            dice = dice.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            (dice >> 40) as f64 / (1u64 << 24) as f64 * most
        };
        for _ in 0..300 {
            let corners: Vec<(f64, f64)> = {
                // Corners of a turned box, some of it outside.
                let (cx, cy, w, h, turn) = (next(300.0) - 50.0, next(200.0) - 50.0, next(150.0) + 1.0, next(90.0) + 1.0, next(6.3));
                [(-w, -h), (w, -h), (w, h), (-w, h)].map(|(x, y)| (cx + x * turn.cos() - y * turn.sin(), cy + x * turn.sin() + y * turn.cos())).to_vec()
            };
            let mut some = Wanted::none((200, 120));
            some.mark_shape(&corners, 0.0);
            for _ in 0..60 {
                let weights = [next(1.0), next(1.0), next(1.0), next(1.0)];
                let sum: f64 = weights.iter().sum();
                let (x, y) = corners.iter().zip(weights).fold((0.0, 0.0), |(x, y), (p, w)| (x + p.0 * w / sum, y + p.1 * w / sum));
                if (0.0..200.0).contains(&x) && (0.0..120.0).contains(&y) {
                    assert!(some.on(x as usize, y as usize), "{x} {y} of {corners:?}");
                }
            }
        }
    }

    #[test]
    fn grown_and_taken_from_elsewhere() {
        let mut some = Wanted::none((160, 96));
        some.mark([64.0, 32.0, 80.0, 48.0]);
        assert_eq!(some.grown(0.0), some);
        assert_eq!(rows(&some.grown(1.0)), ["..........", "...###....", "...###....", "...###....", "..........", ".........."]);
        assert_eq!(some.grown(16.0), some.grown(1.0));
        assert_eq!(some.grown(17.0).share(), 25.0 / 60.0);
        assert_eq!(some.grown(f64::INFINITY).share(), 1.0);
        assert_eq!(some.grown(f64::NAN).share(), 1.0);
        let from = some.made_from(1.0, 1, |b| Some([b[0] + 48.0, b[1], b[2] + 48.0, b[3]])).unwrap();
        assert_eq!(rows(&from), ["..........", "......###.", "......###.", "......###.", "..........", ".........."]);
        assert!(some.made_from(0.0, 1, |_| None).is_none() && !some.holds(&from) && from.whole().holds(&from));
        some.join(&from);
        assert!(some.holds(&from) && some.key() != from.key());
    }

    /// What the card is told to draw holds every square that is asked for, no pixel of it
    /// twice, and little besides.
    #[test]
    fn rows_hold_every_square() {
        let mut seed = 7u64;
        let mut dice = |most: f64| {
            seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            (seed >> 33) as f64 / (1u64 << 31) as f64 * most
        };
        let (mut askew, mut whole) = (0, 0);
        for round in 0..60 {
            let size = [(3859, 3859), (2294, 1100), (301, 777)][round % 3];
            let (w, h) = (f64::from(size.0), f64::from(size.1));
            let mut some = Wanted::none(size);
            // A frame's four corners as a layer that is turned and tilted sees them.
            let (turn, about) = (dice(6.3), (dice(w), dice(h)));
            let reach = [dice(w), dice(w), dice(w), dice(w)];
            let corners: Vec<(f64, f64)> = reach.iter().enumerate().map(|(k, r)| (about.0 + r * (turn + k as f64 * 1.57).cos(), about.1 + r * (turn + k as f64 * 1.57).sin())).collect();
            some.mark_shape(&corners, 4.0);
            if round % 10 == 9 {
                some.mark([0.0, 0.0, 20.0, 20.0]);
            }
            let (rows, all) = (some.rows(size), some.bounds(size));
            if rows.is_empty() {
                whole += 1;
                continue;
            }
            askew += 1;
            assert!(rows.len() <= 64, "{} lots of rows", rows.len());
            assert!(rows.windows(2).all(|two| two[0].at.1 + two[0].size.1 <= two[1].at.1), "one over another");
            let holds = |x: usize, y: usize| rows.iter().any(|r| (r.at.0..r.at.0 + r.size.0).contains(&(x as i32)) && (r.at.1..r.at.1 + r.size.1).contains(&(y as i32)));
            for y in (0..size.1 as usize).step_by(SQUARE) {
                for x in (0..size.0 as usize).step_by(SQUARE) {
                    let last = ((x + SQUARE).min(size.0 as usize) - 1, (y + SQUARE).min(size.1 as usize) - 1);
                    assert!(!some.on(x, y) || holds(x, y) && holds(last.0, last.1), "{x}, {y} of {size:?}");
                }
            }
            assert!(rows.iter().all(|r| r.at.0 >= all.at.0 && r.at.1 >= all.at.1 && r.at.0 + r.size.0 <= all.at.0 + all.size.0 && r.at.1 + r.size.1 <= all.at.1 + all.size.1));
            if round % 10 != 9 {
                assert!(some.drawn(size) <= some.share() * 1.08 + 0.004, "{} for {}", some.drawn(size), some.share());
            }
        }
        assert!(askew > 30, "{askew} askew, {whole} whole");
        assert!(Wanted::none((640, 360)).whole().rows((640, 360)).is_empty());
    }
}
