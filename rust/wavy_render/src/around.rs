//! The lines round all that some outlines cover together. A wing is told as forty feathers
//! that lie over one another, and most of their edges are not to be seen: they lie within
//! another feather. Of each edge the stretches are kept that nothing else covers, which
//! are the outline of the whole: a third of what there was to draw. And how much of a
//! pixel lies within that is right however small it is drawn: added up feather by feather,
//! two that share a pixel cover more of it than there is.
//!
//! Every edge goes round what it bounds the same way, so what lies beside it is told by
//! one number: how many outlines a point is within. Followed along an outline, that changes
//! by one wherever another edge is crossed, up or down by which way that goes. So it is
//! worked out once for each outline, and an edge is seen where it is nought outside.
//!
//! Corners are whole numbers of steps too small to be seen, for which side of an edge a
//! point lies on to be told without any rounding. What comes out is a set of lines that
//! close with each other, and that is looked at in the end: were one missing, all that
//! lies right of it would be covered.

use std::ops::Range;

use wavy_lanes::*;

/// The box of the outlines is no more than so many steps wide: what is worked out of two
/// such numbers' products is a whole number still.
const STEPS: f64 = 4_194_304.0;
/// Outlines of more edges than this are left as they are.
const MOST: usize = 60_000;
/// So many edges after one another are looked at as one before any of them is by itself:
/// they are short, and most lie nowhere near most of the others.
const RUN: usize = 8;

type Corner = [i32; 2];
/// The left, the top, the right and the bottom of something.
type Bounds = [i32; 4];
const NOWHERE: Bounds = [i32::MAX, i32::MAX, i32::MIN, i32::MIN];

/// Lines, their corners one after another and where in those each of them ends: straight
/// from each corner to the next, and not from the last to the first.
#[derive(Debug, Default)]
pub(crate) struct Lines {
    pub(crate) corners: Vec<[f32; 2]>,
    pub(crate) ends: Vec<u32>,
}

/// Where two edges cross.
struct Crossing {
    at: [f64; 2],
    /// Which they are, and of which outlines.
    edges: [u32; 2],
    of: [u32; 2],
    /// How many of the lines kept come there, less those that leave.
    left: i32,
}

/// One edge crossed by another.
#[derive(Clone, Copy, Default)]
struct Crossed {
    /// Which edge, and how far along it, of 2^32.
    place: u64,
    /// By how much what lies beside it changes there.
    by: i32,
    /// Which of the crossings it is.
    which: u32,
}

impl Crossed {
    fn edge(&self) -> usize {
        (self.place >> 32) as usize
    }
}

/// How far `p` lies to the inner side of the way from `a` to `b`: that of what an outline
/// goes round.
#[inline(always)]
fn inward(a: Corner, b: Corner, p: Corner) -> i64 {
    let far = |k: usize| i64::from(b[k]) - i64::from(a[k]);
    far(0) * (i64::from(p[1]) - i64::from(a[1])) - far(1) * (i64::from(p[0]) - i64::from(a[0]))
}

fn both(a: Bounds, b: Bounds) -> Bounds {
    [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])]
}

/// Which bits of it are set, the least first.
#[inline(always)]
fn bits(mut of: u32) -> impl Iterator<Item = usize> {
    std::iter::from_fn(move || {
        let k = (of != 0).then(|| of.trailing_zeros() as usize)?;
        of &= of - 1;
        Some(k)
    })
}

/// The box of what goes from the one to the other.
#[inline(always)]
fn box_of(a: Corner, b: Corner) -> Bounds {
    [a[0].min(b[0]), a[1].min(b[1]), a[0].max(b[0]), a[1].max(b[1])]
}

/// The boxes of so many: the left sides of all, their tops, their right sides and their
/// bottoms.
type Boxes<const N: usize> = [[i32; N]; 4];

const fn nowhere<const N: usize>() -> Boxes<N> {
    [[NOWHERE[0]; N], [NOWHERE[1]; N], [NOWHERE[2]; N], [NOWHERE[3]; N]]
}

/// The `n`th of them.
#[inline(always)]
fn one_of<const N: usize>(boxes: &Boxes<N>, n: usize) -> Bounds {
    boxes.each_ref().map(|side| side[n])
}

/// What is told of one of so many put where those are told of.
#[inline(always)]
fn put<T: Copy, const N: usize, const M: usize>(into: &mut [[T; N]; M], n: usize, of: [T; M]) {
    into.iter_mut().zip(of).for_each(|(into, v)| into[n] = v);
}

/// One box, for four to be asked about it at once.
struct Asked([__m128i; 4]);

impl Asked {
    #[inline(always)]
    fn of(b: Bounds) -> Asked {
        // SAFETY: what every processor of its kind has (wavy_lanes).
        #[allow(unused_unsafe)]
        Asked(b.map(|v| unsafe { _mm_set1_epi32(v) }))
    }

    /// Which of these something in it may lie in: a bit to each.
    #[inline(always)]
    fn near<const N: usize>(&self, boxes: &Boxes<N>) -> u32 {
        const { assert!(N % 4 == 0 && N <= 32) };
        let mut near = 0;
        for k in (0..N).step_by(4) {
            // SAFETY: as above; and there are four of each side from `k` on.
            #[allow(unused_unsafe)]
            unsafe {
                let [left, top, right, bottom] = boxes.each_ref().map(|side| _mm_loadu_si128(side.as_ptr().add(k).cast()));
                let across = _mm_or_si128(_mm_cmpgt_epi32(left, self.0[2]), _mm_cmpgt_epi32(self.0[0], right));
                let down = _mm_or_si128(_mm_cmpgt_epi32(top, self.0[3]), _mm_cmpgt_epi32(self.0[1], bottom));
                near |= (!_mm_movemask_ps(_mm_castsi128_ps(_mm_or_si128(across, down))) as u32 & 15) << k;
            }
        }
        near
    }
}

/// So much more than what rounding may make of how far something lies from a line, in steps:
/// of numbers no larger than `STEPS`, told to 24 digits.
const ROUNDED: f32 = 8.0;
/// What is told of the straight way from a run's first corner to its last: both of them,
/// across and down; what lies a step to its side; how far to either side of it its corners
/// lie at the most, and how far at the most from all of it.
const WAY: usize = 9;

/// Four runs of edges of one outline: where there are too few of them the last lie nowhere,
/// and so do the last edges of one that has too few.
struct Runs {
    ways: [[f32; 4]; WAY],
    edges: [Boxes<RUN>; 4],
    /// The first edge of each.
    first: [usize; 4],
    /// Which ways its edges go: a bit to left, right, up and down.
    goes: [u8; 4],
}

impl Runs {
    /// The edges `own`, from each of the corners `at` to the next; and the runs' own boxes.
    #[inline(always)]
    fn of(at: &[Corner], own: Range<usize>) -> (Runs, Boxes<4>) {
        let mut runs = Runs { ways: [[0.0; 4]; WAY], edges: [nowhere(); 4], first: [own.start; 4], goes: [0; 4] };
        let mut boxes = nowhere();
        for (n, first) in own.clone().step_by(RUN).enumerate().take(4) {
            let at = &at[first..=own.end.min(first + RUN)];
            let (a, z) = (at[0], at[at.len() - 1]);
            let far = |p: Corner| [0, 1].map(|k| (p[k] - a[k]) as f32);
            let [wide, tall] = far(z);
            let long = (wide * wide + tall * tall).sqrt();
            let (u, v) = if long > 0.0 { (wide / long, tall / long) } else { (1.0, 0.0) };
            // How far any corner lies beside that way, and how far before it and past it.
            let (mut left, mut right, mut before, mut after) = (0.0f32, 0.0f32, 0.0f32, long);
            let (mut whole, mut goes) = (NOWHERE, 0);
            for (k, two) in at.windows(2).enumerate() {
                let (p, q) = (two[0], two[1]);
                let [x, y] = far(p);
                let (beside, along) = (y * u - x * v, x * u + y * v);
                (left, right) = (left.min(beside), right.max(beside));
                (before, after) = (before.min(along), after.max(along));
                let own = box_of(p, q);
                whole = both(whole, own);
                put(&mut runs.edges[n], k, own);
                goes |= u8::from(q[0] < p[0]) | (u8::from(q[0] > p[0]) << 1) | (u8::from(q[1] < p[1]) << 2) | (u8::from(q[1] > p[1]) << 3);
            }
            let off = right.max(-left) + (after - long).max(-before) + ROUNDED;
            put(&mut runs.ways, n, [a[0] as f32, a[1] as f32, z[0] as f32, z[1] as f32, -v, u, left - ROUNDED, right + ROUNDED, off]);
            put(&mut boxes, n, whole);
            (runs.first[n], runs.goes[n]) = (first, goes);
        }
        (runs, boxes)
    }

    /// Which of these that `among` has may cross the `n`th of the others: not those that lie
    /// to one side of all of it, nor those that it lies to one side of.
    #[inline(always)]
    fn across(&self, others: &Runs, n: usize, among: u32) -> u32 {
        // SAFETY: what every processor of its kind has (wavy_lanes); and four of each.
        #[allow(unused_unsafe)]
        unsafe {
            let own: [__m128; WAY] = std::array::from_fn(|k| _mm_loadu_ps(self.ways[k].as_ptr()));
            let one: [__m128; WAY] = std::array::from_fn(|k| _mm_set1_ps(others.ways[k][n]));
            // Whether both ends of the one lie further to a side of the other than any of
            // that does, and by more than the rest of it lies from between its ends.
            #[inline(always)]
            unsafe fn beside(line: &[__m128; WAY], of: &[__m128; WAY]) -> __m128 {
                let [ax, ay, _, _, across, down, low, high, _] = *line;
                let at = |x: __m128, y: __m128| _mm_add_ps(_mm_mul_ps(_mm_sub_ps(x, ax), across), _mm_mul_ps(_mm_sub_ps(y, ay), down));
                let (from, to) = (at(of[0], of[1]), at(of[2], of[3]));
                _mm_or_ps(_mm_cmpgt_ps(_mm_sub_ps(_mm_min_ps(from, to), of[8]), high), _mm_cmplt_ps(_mm_add_ps(_mm_max_ps(from, to), of[8]), low))
            }
            among & !(_mm_movemask_ps(_mm_or_ps(beside(&own, &one), beside(&one, &own))) as u32)
        }
    }
}

/// Every two of the edges whose boxes meet, and of which outlines they are, handed over once:
/// but some that cannot cross, and those that follow one another. The first of the two comes
/// before the other.
#[inline(always)]
fn meeting(at: &[Corner], outlines: &[Range<usize>], mut each: impl FnMut([usize; 2], [usize; 2])) {
    let room = outlines.iter().map(|own| own.len().div_ceil(4 * RUN)).sum();
    let (mut runs, mut boxes, mut of) = (Vec::with_capacity(room), Vec::with_capacity(room), Vec::with_capacity(outlines.len()));
    for own in outlines {
        let first = runs.len();
        for from in own.clone().step_by(4 * RUN) {
            let (four, theirs) = Runs::of(at, from..own.end.min(from + 4 * RUN));
            runs.push(four);
            boxes.push(theirs);
        }
        of.push(first..runs.len());
    }
    let whole: Vec<Bounds> = of.iter().map(|of| boxes[of.clone()].iter().flat_map(|four| (0..4).map(|n| one_of(four, n))).fold(NOWHERE, both)).collect();
    let wholes: Vec<Boxes<4>> = whole
        .chunks(4)
        .map(|some| {
            let mut four = nowhere();
            some.iter().enumerate().for_each(|(n, b)| put(&mut four, n, *b));
            four
        })
        .collect();
    for (k, own) in of.iter().enumerate() {
        let (mine, my_boxes) = (&runs[own.clone()], &boxes[own.clone()]);
        // An outline with itself: what goes no more than one way across, or down, does not
        // cross itself; nor do two runs that follow one another and go so together.
        const ACROSS: u8 = 3;
        const DOWN: u8 = 12;
        let turns = |goes: u8| goes & ACROSS == ACROSS && goes & DOWN == DOWN;
        let ends = (outlines[k].start, outlines[k].end - 1);
        for one in 0..mine.len() * 4 {
            let (four, n) = (&mine[one / 4], one % 4);
            let asked = Asked::of(one_of(&my_boxes[one / 4], n));
            for (other, (theirs, boxes)) in mine.iter().zip(my_boxes).enumerate().skip(one / 4) {
                for m in bits(asked.near(boxes)) {
                    let there = other * 4 + m;
                    if there < one || (there <= one + 1 && !turns(four.goes[n] | theirs.goes[m])) {
                        continue;
                    }
                    for e in bits(Asked::of(one_of(boxes, m)).near(&four.edges[n])) {
                        for f in bits(Asked::of(one_of(&four.edges[n], e)).near(&theirs.edges[m])) {
                            let (e, f) = (four.first[n] + e, theirs.first[m] + f);
                            if f > e + 1 && (e, f) != ends {
                                each([e, f], [k, k]);
                            }
                        }
                    }
                }
            }
        }
        // With those after it.
        let around = Asked::of(whole[k]);
        for (four, wholes) in wholes.iter().enumerate().skip((k + 1) / 4) {
            let after = if four == (k + 1) / 4 { 15 << ((k + 1) % 4) } else { 15 };
            for other in bits(around.near(wholes) & after).map(|n| four * 4 + n) {
                let within = Asked::of(whole[other]);
                let (theirs, their_boxes) = (&runs[of[other].clone()], &boxes[of[other].clone()]);
                for (four, own) in mine.iter().zip(my_boxes) {
                    for n in bits(within.near(own)) {
                        let asked = Asked::of(one_of(own, n));
                        for (others, boxes) in theirs.iter().zip(their_boxes) {
                            let near = asked.near(boxes);
                            if near == 0 {
                                continue;
                            }
                            for m in bits(others.across(four, n, near)) {
                                for e in bits(Asked::of(one_of(boxes, m)).near(&four.edges[n])) {
                                    for f in bits(Asked::of(one_of(&four.edges[n], e)).near(&others.edges[m])) {
                                        each([four.first[n] + e, others.first[m] + f], [k, other]);
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

/// The lines round all that these closed outlines cover, each of which goes the same way
/// round (its area is not less than nought); `step`: how far what is not to be seen is,
/// counted as the corners are. None where that did not come out, or there are too many.
pub(crate) fn around(corners: &[[f32; 2]], ends: &[u32], step: f64) -> Option<Lines> {
    if corners.len() > MOST || corners.is_empty() {
        return None;
    }
    let (mut least, mut most) = ([f32::INFINITY; 2], [f32::NEG_INFINITY; 2]);
    for c in corners {
        for k in 0..2 {
            (least[k], most[k]) = (least[k].min(c[k]), most[k].max(c[k]));
        }
    }
    let least = least.map(f64::from);
    let wide = (f64::from(most[0]) - least[0]).max(f64::from(most[1]) - least[1]);
    let step = step.max(wide / STEPS);
    if !(wide > 0.0 && wide.is_finite() && step > 0.0) {
        return None;
    }

    // The corners of each outline as it goes, the first once more at its end: from each of
    // them to the next goes an edge, known by which of them it comes from; and which of those
    // are each outline's. Each is moved by a step or two of its own: what lies exactly on one
    // another then does not, in all but a very few places.
    let by = 1.0 / step;
    const ASIDE: i32 = 8;
    let mut at: Vec<Corner> = Vec::with_capacity(corners.len() + ends.len());
    let mut outlines: Vec<Range<usize>> = Vec::with_capacity(ends.len());
    let mut from = 0;
    for (n, &end) in ends.iter().enumerate() {
        let aside = [(n * 5 % 13) as i32 % ASIDE, (n * 7 % 17) as i32 % ASIDE];
        let place = |c: &[f32; 2]| [0, 1].map(|k| ((f64::from(c[k]) - least[k]) * by + 0.5) as i32 + aside[k]);
        let own = &corners[from..end as usize];
        from = end as usize;
        let Some(first) = own.first().map(place) else { continue };
        let begin = at.len();
        at.push(first);
        let mut before = first;
        for corner in own[1..].iter().map(place).chain([first]) {
            if corner != before {
                at.push(corner);
                before = corner;
            }
        }
        if at.len() > begin + 1 {
            outlines.push(begin..at.len() - 1);
        } else {
            at.truncate(begin);
        }
    }

    // Where they cross.
    let mut crossings: Vec<Crossing> = Vec::new();
    let mut crossed: Vec<Crossed> = Vec::new();
    meeting(&at, &outlines, |[e, f], of| {
        let ((a, b), (c, d)) = ((at[e], at[e + 1]), (at[f], at[f + 1]));
        let (from, to, from_f, to_f) = (inward(c, d, a), inward(c, d, b), inward(a, b, c), inward(a, b, d));
        // (Both asked at once: most do not, and for which of the two is not foreseen.)
        if ((from >= 0) == (to >= 0)) | ((from_f >= 0) == (to_f >= 0)) {
            return;
        }
        let part = |from: i64, to: i64| from as f64 / (from as f64 - to as f64);
        let (t, u) = (part(from, to), part(from_f, to_f));
        let (p, q) = (box_of(a, b), box_of(c, d));
        let at = [0, 1].map(|k| {
            let v = f64::from(a[k]) + (f64::from(b[k]) - f64::from(a[k])) * t;
            v.max(f64::from(p[k].max(q[k]))).min(f64::from(p[k + 2].min(q[k + 2])))
        });
        let which = crossings.len() as u32;
        crossings.push(Crossing { at, edges: [e as u32, f as u32], of: of.map(|k| k as u32), left: 0 });
        let place = |edge: usize, t: f64| ((edge as u64) << 32) | (t.clamp(0.0, 1.0) * 4_294_967_295.0) as u64;
        let by = |to: i64| if to >= 0 { 1 } else { -1 };
        crossed.push(Crossed { place: place(e, t), by: by(to), which });
        crossed.push(Crossed { place: place(f, u), by: by(to_f), which });
    });
    // Those of each edge, as they come along it, one edge after another; and where the first
    // is of each edge or of one after it.
    let mut of_edge = vec![0u32; at.len() + 2];
    crossed.iter().for_each(|c| of_edge[c.edge() + 2] += 1);
    let mut all = 0;
    for many in &mut of_edge {
        all += *many;
        *many = all;
    }
    let mut along = vec![Crossed::default(); crossed.len()];
    for c in crossed {
        let to = &mut of_edge[c.edge() + 1];
        let mut k = *to as usize;
        *to += 1;
        while k > 0 && along[k - 1].place > c.place {
            along[k] = along[k - 1];
            k -= 1;
        }
        along[k] = c;
    }
    let (crossed, of_edge) = (along, of_edge);
    let crossed_of = |edge: usize| &crossed[of_edge[edge] as usize..of_edge[edge + 1] as usize];

    // Each of them gone round once, and what lies beside it told by what is crossed. How
    // that is where one begins is counted for the first of them only: the others that it
    // crosses are told there, and by those the rest.
    let mut lines = Lines::default();
    let put = |at: [f64; 2]| [0, 1].map(|k| (at[k] * step + least[k]) as f32);
    let mut met = vec![false; outlines.len()];
    let mut next_to: Vec<(usize, usize, i32)> = Vec::new();
    for first in 0..met.len() {
        if !std::mem::replace(&mut met[first], true) {
            let steepest = outlines[first].clone().max_by_key(|&k| (at[k + 1][1] - at[k][1]).abs())?;
            next_to.push((first, steepest, beside(&at, &outlines, steepest, crossed_of(steepest).iter().map(|c| (crossings[c.which as usize].edges, c.by)))));
        }
        while let Some((own, start, begin)) = next_to.pop() {
            let whole = outlines[own].clone();
            let seen = |within: i32| within == 0;
            let mut within = begin;
            if seen(within) {
                lines.corners.push(put(at[start].map(f64::from)));
            }
            for part in [start..whole.end, whole.start..start] {
                let mut edge = part.start;
                while edge < part.end {
                    // As far as nothing crosses it.
                    let next = crossed.get(of_edge[edge] as usize).map_or(part.end, |c| c.edge().min(part.end));
                    if seen(within) {
                        lines.corners.extend(at[edge + 1..next + 1].iter().map(|c| put(c.map(f64::from))));
                    }
                    if next == part.end {
                        break;
                    }
                    for c in crossed_of(next) {
                        let crossing = &mut crossings[c.which as usize];
                        let there = usize::from(crossing.edges[0] as usize == next);
                        let (other, which) = (crossing.edges[there] as usize, crossing.of[there] as usize);
                        if !std::mem::replace(&mut met[which], true) {
                            // Outside both there it is the less of the two that this one has
                            // on either side of the other; and that one, where it is beyond
                            // this, has one more.
                            let outside = within.min(within + c.by);
                            let mut there = 0;
                            for d in crossed_of(other) {
                                if d.which == c.which {
                                    there += outside + i32::from(d.by < 0);
                                    break;
                                }
                                there -= d.by;
                            }
                            next_to.push((which, other, there));
                        }
                        let (was, is) = (seen(within), seen(within + c.by));
                        crossing.left += i32::from(was) - i32::from(is);
                        within += c.by;
                        if was || is {
                            lines.corners.push(put(crossing.at));
                        }
                        if was && !is {
                            lines.ends.push(lines.corners.len() as u32);
                        }
                    }
                    if seen(within) {
                        lines.corners.push(put(at[next + 1].map(f64::from)));
                    }
                    edge = next + 1;
                }
            }
            if seen(within) {
                lines.ends.push(lines.corners.len() as u32);
            }
            if within != begin {
                return None;
            }
        }
    }

    // Do they close? As many are to come to every crossing as leave it. Where two lie so
    // near that it was not told which comes first, that is made up for by the other.
    let mut left: Vec<(f64, i32)> = crossings.iter().filter(|c| c.left != 0).map(|c| (c.at[1], c.left)).collect();
    left.sort_unstable_by(|a, b| a.0.total_cmp(&b.0));
    let (mut open, mut tall, mut before) = (0, 0.0, 0.0);
    for (y, of) in left {
        if open != 0 {
            tall += y - before;
        }
        open += of;
        before = y;
    }
    const OPEN: f64 = 40.0;
    (open == 0 && tall < OPEN).then_some(lines)
}

/// How many outlines what lies on the outer side of this edge is within, where the edge
/// begins; `crossed`: the edges that cross it, and by how much each changes that.
fn beside(at: &[Corner], outlines: &[Range<usize>], own: usize, crossed: impl Iterator<Item = ([u32; 2], i32)>) -> i32 {
    // At its middle that is told by the edges that lie right of it.
    let (a, b) = (at[own], at[own + 1]);
    let middle = [a[0] + b[0], a[1] + b[1]];
    let twice = |c: Corner| [c[0] * 2, c[1] * 2];
    let mut within = 0;
    for k in outlines.iter().flat_map(Range::clone) {
        let (c, d) = (at[k], at[k + 1]);
        let (above, beneath) = (c[1] * 2 <= middle[1], d[1] * 2 <= middle[1]);
        if above != beneath && c[0].max(d[0]) * 2 >= middle[0] && k != own {
            // (Right of the middle: that lies on the inner side of one that goes down the
            // frame, and on the outer side of one that goes up.)
            let side = inward(twice(c), twice(d), middle);
            if above && side >= 0 {
                within += 1;
            } else if beneath && side < 0 {
                within -= 1;
            }
        }
    }
    if b[1] < a[1] {
        within -= 1;
    }
    // And its beginning lies on the other side of those before the middle.
    for ([e, f], by) in crossed {
        let other = if e as usize == own { f } else { e } as usize;
        if (inward(twice(at[other]), twice(at[other + 1]), middle) >= 0) == (by > 0) {
            within -= by;
        }
    }
    within
}

#[cfg(test)]
mod tests {
    use std::f64::consts::TAU;

    use super::*;
    use crate::cutcheck::Dice;

    type Outline = Vec<[f32; 2]>;

    fn all(outlines: &[Outline]) -> (Vec<[f32; 2]>, Vec<u32>) {
        let ends = outlines.iter().scan(0, |at, own| { *at += own.len() as u32; Some(*at) }).collect();
        (outlines.concat(), ends)
    }

    /// How often lines that close with each other go round a point.
    fn round(lines: &[&[[f32; 2]]], (x, y): (f64, f64)) -> i32 {
        let mut times = 0;
        for pair in lines.iter().flat_map(|line| line.windows(2)) {
            let [a, b] = [pair[0], pair[1]].map(|c| c.map(f64::from));
            if (a[1] <= y) != (b[1] <= y) && a[0] + (b[0] - a[0]) * (y - a[1]) / (b[1] - a[1]) > x {
                times += if b[1] > a[1] { 1 } else { -1 };
            }
        }
        times
    }

    /// How near a point lies to any of the edges.
    fn beside_an_edge(outlines: &[Outline], (x, y): (f64, f64), near: f64) -> bool {
        outlines.iter().any(|own| {
            own.iter().zip(own.iter().cycle().skip(1)).any(|(a, b)| {
                let [[ax, ay], [bx, by]] = [a, b].map(|c| c.map(f64::from));
                let (wx, wy) = (bx - ax, by - ay);
                let t = (((x - ax) * wx + (y - ay) * wy) / (wx * wx + wy * wy).max(1e-30)).clamp(0.0, 1.0);
                (ax + wx * t - x).hypot(ay + wy * t - y) < near
            })
        })
    }

    /// The lines round them go once round whatever any of the outlines goes round, and
    /// round nothing else, and are no more than the outlines are.
    fn holds(outlines: &[Outline], dice: &mut Dice, what: &str) {
        let (corners, ends) = all(outlines);
        let step = 1.0 / 2048.0;
        let lines = around(&corners, &ends, step).unwrap_or_else(|| panic!("{what}: nothing came of it"));
        let mut from = 0;
        let each: Vec<&[[f32; 2]]> = lines.ends.iter().map(|&end| { let own = &lines.corners[from..end as usize]; from = end as usize; own }).collect();
        let closed: Vec<Outline> = outlines.iter().map(|own| own.iter().chain(own.first()).copied().collect()).collect();
        let mut seen = [0; 2];
        for _ in 0..600 {
            let at = (dice.roll() * 220.0 - 10.0, dice.roll() * 220.0 - 10.0);
            if beside_an_edge(outlines, at, 0.03) {
                continue;
            }
            let within = closed.iter().map(|own| round(&[own], at)).sum::<i32>() > 0;
            seen[usize::from(within)] += 1;
            assert_eq!(round(&each, at), i32::from(within), "{what}: at {at:?}");
        }
        assert!(seen[0] > 20 && seen[1] > 0, "{what}: {seen:?} looked at");
    }

    fn blade((x, y): (f64, f64), (long, wide): (f64, f64), turn: f64, many: usize) -> Outline {
        (0..many)
            .map(|k| {
                let a = TAU * k as f64 / many as f64;
                let (u, v) = (long * a.cos(), wide * a.sin());
                [(x + u * turn.cos() - v * turn.sin()) as f32, (y + u * turn.sin() + v * turn.cos()) as f32]
            })
            .collect()
    }

    #[test]
    fn the_lines_go_once_round_all_that_is_covered() {
        let mut dice = Dice(20_261_225);
        for n in 0..60 {
            let mut roll = |low: f64, high: f64| low + (high - low) * dice.roll();
            let many = 1 + n % 40;
            let outlines: Vec<Outline> = (0..many)
                .map(|_| {
                    let size = (roll(4.0, 70.0), roll(1.0, 30.0));
                    blade((roll(20.0, 180.0), roll(20.0, 180.0)), size, roll(0.0, TAU), 3 + roll(0.0, 60.0) as usize)
                })
                .collect();
            holds(&outlines, &mut dice, &format!("{many} blades, {n}"));
        }
    }

    #[test]
    fn what_lies_apart_within_and_on_one_another() {
        let mut dice = Dice(20_261_226);
        let square = |x: f32, y: f32, side: f32| vec![[x, y], [x + side, y], [x + side, y + side], [x, y + side]];
        let cases: [(&str, Vec<Outline>); 7] = [
            ("one", vec![square(20.0, 20.0, 120.0)]),
            ("two apart", vec![square(5.0, 5.0, 80.0), square(110.0, 110.0, 80.0)]),
            ("one within another", vec![square(10.0, 10.0, 180.0), square(60.0, 60.0, 40.0)]),
            ("the same three times", vec![square(30.0, 30.0, 100.0), square(30.0, 30.0, 100.0), square(30.0, 30.0, 100.0)]),
            ("side by side, one edge the same", vec![square(20.0, 20.0, 80.0), square(100.0, 20.0, 80.0)]),
            ("corner on corner", vec![square(20.0, 20.0, 80.0), square(60.0, 60.0, 80.0), square(100.0, 100.0, 80.0)]),
            // (A star drawn in one go crosses itself, and goes twice round its middle.)
            ("one that crosses itself", vec![(0..5).map(|k| { let a = TAU * f64::from(k) * 2.0 / 5.0; [(100.0 + 90.0 * a.cos()) as f32, (100.0 + 90.0 * a.sin()) as f32] }).collect()]),
        ];
        for (what, outlines) in cases {
            holds(&outlines, &mut dice, what);
        }
        assert!(around(&[], &[], 0.001).is_none());
        // (Nothing to go round: the caller takes them as they are.)
        assert!(around(&[[3.0, 3.0]; 4], &[4], 0.001).is_none());
    }

    /// Every two edges that cross are among those that are handed over, each once; asked of
    /// every two there are, one after another.
    #[test]
    fn none_that_cross_are_passed_over() {
        let mut dice = Dice(20_261_228);
        let mut found = [0; 2];
        for n in 0..150 {
            let mut roll = |low: f64, high: f64| low + (high - low) * dice.roll();
            let (many, wide) = (1 + n % 12, [60.0, 3_000.0, 900_000.0][n % 3]);
            let mut at: Vec<Corner> = Vec::new();
            let mut outlines = Vec::new();
            for _ in 0..many {
                // Some smooth, some that go to and fro, some long and as thin as a line; and
                // some of whose corners lie on whole numbers of a few, on those of others.
                let kind = roll(0.0, 4.0) as usize;
                let corners = 3 + roll(0.0, [90.0, 40.0, 70.0, 30.0][kind]) as usize;
                let size = (wide * roll(0.1, 0.5), wide * if kind == 2 { roll(0.0, 0.004) } else { roll(0.05, 0.4) });
                let own = blade((wide * roll(0.3, 0.7), wide * roll(0.3, 0.7)), size, roll(0.0, TAU), corners);
                let begin = at.len();
                for c in own {
                    let shake = if kind == 1 { wide * 0.2 } else { 0.0 };
                    let to = [0, 1].map(|k| (f64::from(c[k]) + shake * roll(-1.0, 1.0)).round() as i32);
                    let to = if kind == 3 { to.map(|v| v / 8 * 8) } else { to };
                    if at.len() == begin || at[at.len() - 1] != to {
                        at.push(to);
                    }
                }
                if at.len() > begin + 1 && at[at.len() - 1] == at[begin] {
                    at.pop();
                }
                if at.len() < begin + 3 {
                    at.truncate(begin);
                    continue;
                }
                at.push(at[begin]);
                outlines.push(begin..at.len() - 1);
            }
            let cross = |e: usize, f: usize| {
                let ((a, b), (c, d)) = ((at[e], at[e + 1]), (at[f], at[f + 1]));
                (inward(c, d, a) >= 0) != (inward(c, d, b) >= 0) && (inward(a, b, c) >= 0) != (inward(a, b, d) >= 0)
            };
            let mut some = Vec::new();
            meeting(&at, &outlines, |[e, f], of| {
                assert!(e < f && outlines[of[0]].contains(&e) && outlines[of[1]].contains(&f), "{n}: {e} and {f} of {of:?}");
                some.push((e, f));
            });
            let handed = some.len();
            some.sort_unstable();
            some.dedup();
            assert_eq!(some.len(), handed, "{n}: some of them more than once");
            some.retain(|&(e, f)| cross(e, f));
            let all: Vec<(usize, usize)> = outlines.iter().enumerate().flat_map(|(k, own)| own.clone().map(move |e| (k, e))).collect();
            let mut every = Vec::new();
            for (i, &(k, e)) in all.iter().enumerate() {
                for &(l, f) in &all[i + 1..] {
                    let neighbours = k == l && (f == e + 1 || (e == outlines[k].start && f == outlines[k].end - 1));
                    if !neighbours && cross(e, f) {
                        every.push((e, f));
                    }
                }
            }
            assert_eq!(some, every, "{n}: {many} outlines, {wide} wide");
            found[usize::from(many > 1)] += every.len();
        }
        assert!(found[0] > 100 && found[1] > 3_000, "{found:?} crossings looked for");
    }

    #[test]
    fn a_wing_of_feathers_is_a_third_of_the_edges() {
        let feathers: Vec<Outline> = (0..40).map(|k| blade((100.0 + f64::from(k), 60.0 + f64::from(k) * 1.5), (60.0, 7.0), 0.2 + f64::from(k) * 0.02, 48)).collect();
        let (corners, ends) = all(&feathers);
        let lines = around(&corners, &ends, 1.0 / 2048.0).expect("lines");
        assert!(lines.corners.len() * 3 < corners.len(), "{} of {}", lines.corners.len(), corners.len());
    }
}
