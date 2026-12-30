// ---- Cover -----------------------------------------------------------------------------
// How much of each pixel a shape covers, and the shadow made of it. The edges are summed
// into the rows they cross, each telling how much of the pixels to its right it adds, and
// a row added up from its left is the cover: no pixel is asked about any edge, whatever
// the number of feathers. A shadow's edge is as soft as it is far from what throws it, so
// the cover is blurred a few times over, each time from the last, and every pixel reads
// between the two that lie nearest the softness it should have.
use super::*;
use outline::{Edge, Shape};
use wavy_lanes::*;

/// The cover of a part of the picture: `width` by `height` from (x, y).
pub(crate) struct Cover {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
    pub amount: Scratch,
    /// From where to where each row has anything at all in it; there is nothing past that.
    pub spans: Vec<[i32; 2]>,
}

/// So many rows are added up together: what they are worked out in then lies in the nearest
/// of the processor's memories, however large the picture is.
pub(crate) const HIGH: usize = 8;
/// A row is told by blocks of so many pixels: those an edge goes through, and the others,
/// all along which it is covered as much as at their left side.
const BLOCK: usize = 16;

/// The edges of a shape by the rows they go through, `HIGH` of them at a time, each lot in
/// the order they came in.
pub(crate) struct ByRows {
    /// Which lot of the picture's rows is the first.
    first: i32,
    /// Where in `edges` those of each lot begin.
    begin: Vec<u32>,
    pub(crate) edges: Vec<Edge>,
}
impl ByRows {
    /// Those that go through the rows from `top` as far as `bottom`.
    pub(crate) fn of(shape: &Shape, top: i32, bottom: i32) -> ByRows {
        let high = HIGH as i32;
        let (first, last) = (top.div_euclid(high), (bottom.max(top + 1) - 1).div_euclid(high));
        let lots = |e: &Edge| {
            let (from, to) = ((e.y0 / HIGH as f32).floor() as i32, (e.y1 / HIGH as f32).ceil() as i32);
            (from.clamp(first, last + 1) - first) as usize..(to.clamp(first, last + 1) - first) as usize
        };
        let mut begin = vec![0u32; (last - first) as usize + 2];
        for e in &shape.edges {
            for lot in lots(e) {
                begin[lot + 1] += 1;
            }
        }
        for k in 1..begin.len() {
            begin[k] += begin[k - 1];
        }
        let mut next = begin.clone();
        let mut edges = vec![Edge { x0: 0.0, y0: 0.0, x1: 0.0, y1: 0.0, way: 0.0 }; begin[begin.len() - 1] as usize];
        for e in &shape.edges {
            for lot in lots(e) {
                edges[next[lot] as usize] = *e;
                next[lot] += 1;
            }
        }
        ByRows { first, begin, edges }
    }
    /// Whether it tells of all the rows from `top` as far as `bottom`.
    fn holds(&self, top: i32, bottom: i32) -> bool {
        let high = HIGH as i32;
        top.div_euclid(high) >= self.first && (bottom - 1).div_euclid(high) < self.first + self.begin.len() as i32 - 1
    }
    /// The lot of them that goes through these rows of the picture.
    #[inline(always)]
    pub(crate) fn lot(&self, which: i32) -> &[Edge] {
        let at = (which - self.first) as usize;
        &self.edges[self.begin[at] as usize..self.begin[at + 1] as usize]
    }
}

/// What the edges add to the pixels of a lot of rows, and to those right of them.
///
/// A row is added up from its left, each pixel waiting for the one before it. But no row
/// waits for another: a column's pixels lie side by side here, and all the rows go along
/// together.
pub(crate) struct Sums {
    /// Pixels of a row; there is room for whole blocks of columns, two more than these at
    /// the least.
    wide: usize,
    columns: usize,
    cells: Scratch,
    /// By block, a bit each: whether anything is added in it. All the others are clear.
    pub(crate) marks: Vec<u64>,
    /// From where to where each row has anything at all in it: whole numbers.
    begins: [f32; HIGH],
    ends: [f32; HIGH],
}
impl Sums {
    pub(crate) fn new(wide: usize) -> Sums {
        let blocks = (wide + 2).div_ceil(BLOCK);
        let columns = blocks * BLOCK;
        let mut cells = Scratch::new(columns * HIGH);
        // SAFETY: so many floats, its own.
        unsafe { cells.as_mut_ptr().write_bytes(0, columns * HIGH) };
        Sums { wide, columns, cells, marks: vec![0; blocks.div_ceil(64)], begins: [0.0; HIGH], ends: [0.0; HIGH] }
    }

    /// The columns from one to another, each with its pixel of every row.
    #[inline(always)]
    fn columns(&mut self, from: usize, to: usize) -> &mut [[f32; HIGH]] {
        assert!(from <= to && to <= self.columns);
        // SAFETY: there are so many, `HIGH` floats each, written in `new`, and nobody else
        // has them.
        unsafe { std::slice::from_raw_parts_mut(self.cells.as_mut_ptr().cast::<[f32; HIGH]>().add(from), to - from) }
    }

    /// `rows` rows from `top` on, of which these are the edges, their pixels counted from
    /// column `left`.
    #[inline(always)]
    pub(crate) fn add(&mut self, edges: &[Edge], left: i32, (top, rows): (i32, usize)) {
        (self.begins, self.ends) = ([self.wide as f32; HIGH], [0.0; HIGH]);
        let rows = rows.min(HIGH);
        let mut tops = [0.0f32; HIGH];
        for (k, y) in tops.iter_mut().enumerate() {
            *y = (top + k as i32) as f32;
        }
        let (top, bottom) = (top as f32, (top + rows as i32) as f32);
        let (left, wide) = (left as f32, self.wide as f32);
        for e in edges {
            if e.y1 <= top || e.y0 >= bottom {
                continue;
            }
            let slope = (e.x1 - e.x0) / (e.y1 - e.y0);
            let (begin, end) = (e.y0.max(top), e.y1.min(bottom));
            let first = (begin - top) as usize;
            // Well within the picture, and no more than a pixel across to a row.
            let (from, to) = if e.x0 <= e.x1 { (e.x0 - left, e.x1 - left) } else { (e.x1 - left, e.x0 - left) };
            if from >= 1.0 && to <= wide - 4.0 && slope.abs() <= 1.0 && first < rows && self.steep(e, slope, left, &tops, (begin, end), first) {
                continue;
            }
            let at = |y: f32| e.x0 + (y - e.y0) * slope - left;
            let (mut y, mut x) = (begin, at(begin));
            let mut row = first;
            while y < end && row < rows {
                let next = (top + (row + 1) as f32).min(end);
                let to = at(next);
                self.cross(row, x, to, (next - y) * e.way);
                (y, x) = (next, to);
                row += 1;
            }
        }
    }

    /// `cross` for all the rows such an edge goes through, the first of them `first`: the very
    /// same numbers, by the same steps. False, and nothing done, where it is not one for this.
    ///
    /// Four rows at a time, and all of them alike, whether it goes through them or not (of
    /// those it does not it adds nothing): a shape that moves is another at every frame, and
    /// what a processor has to guess of it, it guesses wrong.
    #[inline(always)]
    fn steep(&mut self, e: &Edge, slope: f32, left: f32, tops: &[f32; HIGH], (begin, end): (f32, f32), first: usize) -> bool {
        let at = |y: f32| e.x0 + (y - e.y0) * slope - left;
        let (p, q) = (at(begin), at(end));
        let (low, high) = if p <= q { (p, q) } else { (q, p) };
        // (Both may be rounded past where its ends lie, and so may a row's number, which is
        // told by a difference.)
        if low < 0.0 || high as usize + 3 >= self.wide || begin < tops[first] || begin >= tops[first] + 1.0 {
            return false;
        }
        let (low, high) = (low as usize, high as usize + 3);
        // (No more columns than a block has, and so no more than two of these.)
        for block in [low / BLOCK, high / BLOCK] {
            self.marks[block / 64] |= 1 << (block % 64);
        }
        // SAFETY: what every processor of its kind has (wavy_lanes); each is given room for
        // the four numbers it reads or writes.
        #[allow(unused_unsafe)]
        unsafe {
            let all = |v: f32| _mm_set1_ps(v);
            let (one, half, nought) = (all(1.0), all(0.5), _mm_setzero_ps());
            let (x0, y0, by_row, aside) = (all(e.x0), all(e.y0), all(slope), all(left));
            let (from_y, to_y) = (all(begin), all(end));
            for four in first / 4..HIGH / 4 {
                if four > 0 && tops[four * 4] >= end {
                    break;
                }
                let top = _mm_loadu_ps(tops[four * 4..four * 4 + 4].as_ptr());
                let below = _mm_add_ps(top, one);
                let here = _mm_and_ps(_mm_cmplt_ps(from_y, below), _mm_cmplt_ps(top, to_y));
                // (Of a row it does not go through, one of its ends, twice.)
                let y = _mm_min_ps(_mm_max_ps(top, from_y), to_y);
                let next = _mm_max_ps(_mm_min_ps(below, to_y), from_y);
                let at = |y: __m128| _mm_sub_ps(_mm_add_ps(x0, _mm_mul_ps(_mm_sub_ps(y, y0), by_row)), aside);
                let (p, q) = (at(y), at(next));
                let (a, b) = (_mm_min_ps(p, q), _mm_max_ps(p, q));
                let over = _mm_mul_ps(_mm_sub_ps(next, y), all(e.way));
                let cell = _mm_cvttps_epi32(a);
                let from = _mm_cvtepi32_ps(cell);
                let to = _mm_add_ps(from, one);
                // Within one pixel.
                let mean = _mm_mul_ps(half, _mm_add_ps(_mm_sub_ps(a, from), _mm_sub_ps(b, from)));
                let mut adds = [_mm_mul_ps(over, _mm_sub_ps(one, mean)), _mm_mul_ps(over, mean), nought];
                let within = _mm_cmple_ps(b, to);
                let some_beyond = _mm_movemask_ps(within) != 0xf;
                if some_beyond {
                    // Or two of them, or three: as much of its way as lies left of each one's
                    // right side, on average over it.
                    let second = _mm_add_ps(from, all(2.0));
                    if _mm_movemask_ps(_mm_cmple_ps(b, second)) != 0xf {
                        // (By a rounding alone: it goes no more than a pixel across to a row.)
                        for row in four * 4..four * 4 + 4 {
                            let (y, next) = (tops[row].max(begin), (tops[row] + 1.0).min(end));
                            if y < next {
                                let at = |y: f32| e.x0 + (y - e.y0) * slope - left;
                                self.cross(row, at(y), at(next), (next - y) * e.way);
                            }
                        }
                        continue;
                    }
                    let by = _mm_div_ps(one, _mm_sub_ps(b, a));
                    let area = |x: __m128| {
                        let (t, past) = (_mm_max_ps(_mm_sub_ps(x, a), nought), _mm_max_ps(_mm_sub_ps(x, b), nought));
                        _mm_mul_ps(_mm_mul_ps(half, _mm_sub_ps(_mm_mul_ps(t, t), _mm_mul_ps(past, past))), by)
                    };
                    let (upto, upto2, upto3) = (area(to), area(second), area(_mm_add_ps(from, all(3.0))));
                    let (in_two, in_three) = (_mm_sub_ps(upto2, upto), _mm_sub_ps(upto3, upto2));
                    let either = |one: __m128, other: __m128| _mm_or_ps(_mm_and_ps(within, one), _mm_andnot_ps(within, other));
                    adds = [
                        either(adds[0], _mm_mul_ps(over, upto)),
                        either(adds[1], _mm_mul_ps(over, _mm_sub_ps(in_two, upto))),
                        either(nought, _mm_mul_ps(over, _mm_sub_ps(in_three, in_two))),
                    ];
                }
                // (One past the last pixel it goes to: its end rounded up, and one.)
                let whole = _mm_cvtepi32_ps(_mm_cvttps_epi32(b));
                let past = _mm_add_ps(_mm_add_ps(whole, _mm_and_ps(_mm_cmpgt_ps(b, whole), one)), one);
                let (begins, ends) = (&mut self.begins[four * 4..four * 4 + 4], &mut self.ends[four * 4..four * 4 + 4]);
                let least = _mm_or_ps(_mm_and_ps(here, from), _mm_andnot_ps(here, all(1e9)));
                _mm_storeu_ps(begins.as_mut_ptr(), _mm_min_ps(_mm_loadu_ps(begins.as_ptr()), least));
                _mm_storeu_ps(ends.as_mut_ptr(), _mm_max_ps(_mm_loadu_ps(ends.as_ptr()), _mm_and_ps(here, past)));
                let (mut cells, mut each) = ([0i32; 4], [[0.0f32; 4]; 3]);
                _mm_storeu_si128(cells.as_mut_ptr().cast(), cell);
                for (to, adds) in each.iter_mut().zip(adds) {
                    _mm_storeu_ps(to.as_mut_ptr(), adds);
                }
                let columns = self.cells.as_mut_ptr();
                for k in 0..4 {
                    debug_assert!(cells[k] as usize >= low && cells[k] as usize + 3 <= high);
                    // (Within the columns marked above, as its ends are.)
                    let at = columns.add(cells[k] as usize * HIGH + four * 4 + k);
                    *at += each[0][k];
                    *at.add(HIGH) += each[1][k];
                }
                if some_beyond {
                    for k in 0..4 {
                        *columns.add((cells[k] as usize + 2) * HIGH + four * 4 + k) += each[2][k];
                    }
                }
            }
        }
        true
    }

    /// The columns `from` to `to` are added to.
    #[inline(always)]
    fn marked(&mut self, from: usize, to: usize) {
        for block in from / BLOCK..=to / BLOCK {
            self.marks[block / 64] |= 1 << (block % 64);
        }
    }

    /// An edge's way through one row: it comes in at `x0` and leaves at `x1`, `over` of the
    /// row's height lies along it. What lies to its right in the pixel it is in, and the rest.
    #[inline(always)]
    fn cross(&mut self, row: usize, x0: f32, x1: f32, over: f32) {
        let (begins, ends) = (&mut self.begins[row], &mut self.ends[row]);
        let (mut a, mut b, mut over) = if x0 <= x1 { (x0, x1, over) } else { (x1, x0, over) };
        let most = self.wide;
        let wide = most as f32;
        if a >= wide {
            // What lies left of it goes on to the row's end.
            *ends = wide;
            return;
        }
        *begins = begins.min(a.max(0.0) as i32 as f32);
        *ends = ends.max((b.min(wide).max(0.0).ceil() + 1.0).min(wide));
        if b <= 0.0 {
            self.marked(0, 0);
            self.columns(0, 1)[0][row] += over;
            return;
        }
        if a < 0.0 {
            let past = -a / (b - a);
            self.marked(0, 0);
            self.columns(0, 1)[0][row] += over * past;
            over *= 1.0 - past;
            a = 0.0;
        }
        if b > wide {
            over *= (wide - a) / (b - a);
            b = wide;
        }
        let first = a as usize;
        let from = a - first as f32;
        let last = b.ceil() as usize;
        self.marked(first, last.max(first + 1));
        if last <= first + 1 {
            // Within one pixel.
            let mean = 0.5 * (from + (b - first as f32));
            let cells = self.columns(first, first + 2);
            cells[0][row] += over * (1.0 - mean);
            cells[1][row] += over * mean;
            return;
        }
        // Each pixel it passes has its share of the way, and of the part to the right of it.
        let slope = 1.0 / (b - a);
        // (How much of the way lies left of a place, on average over what is left of that.)
        let area = |x: f32| {
            let t = (x - a).max(0.0);
            let past = (x - b).max(0.0);
            0.5 * (t * t - past * past) * slope
        };
        let mut before = 0.0f32;
        let mut left = area(first as f32);
        for (k, cells) in self.columns(first, last + 1).iter_mut().enumerate() {
            let right = area((first + k + 1) as f32);
            let so_far = right - left;
            cells[row] += over * (so_far - before);
            (before, left) = (so_far, right);
        }
    }

    /// From where to where a row has anything in it.
    #[inline(always)]
    fn span(&self, row: usize) -> (usize, usize) {
        let (first, last) = (self.begins[row], self.ends[row]);
        if first < last { (first as usize, last as usize) } else { (0, 0) }
    }

    /// How much of the rows' pixels is covered, each row `pace` after the one before it:
    /// right within its span, and nothing is said of what lies past that. Clear again after.
    #[inline(always)]
    pub(crate) fn told(&mut self, rows: usize, into: &mut [f32], pace: usize) {
        let spans = (0..rows).map(|row| self.span(row)).filter(|s| s.0 < s.1);
        let (first, last) = spans.fold((usize::MAX, 0), |all, s| (all.0.min(s.0), all.1.max(s.1)));
        if first >= last {
            // (Then nothing is added anywhere.)
            return;
        }
        // (What is left of edges that cancel out is not to show.)
        let shown = |sum: f32| if sum > 0.0008 { sum.min(1.0) } else { 0.0 };
        let mut sums = [0.0f32; HIGH];
        // (From a block's first column on: nothing is added before the first of a span.)
        let mut at = first / BLOCK * BLOCK;
        // Between two of the blocks edges go through a row is covered as much all along.
        let even = |into: &mut [f32], sums: &[f32; HIGH], from: usize, to: usize| {
            if from < to {
                for (row, sum) in into.chunks_mut(pace).zip(sums).take(rows) {
                    row[from..to].fill(shown(*sum));
                }
            }
        };
        for word in 0..self.marks.len() {
            let mut marks = std::mem::take(&mut self.marks[word]);
            while marks != 0 {
                let block = (word * 64 + marks.trailing_zeros() as usize) * BLOCK;
                marks &= marks - 1;
                if block >= last {
                    self.columns(block, block + BLOCK).fill([0.0; HIGH]);
                    continue;
                }
                even(into, &sums, at, block);
                at = block + BLOCK;
                let to = at.min(last);
                let mut across = [[0.0f32; BLOCK]; HIGH];
                // Straight into the rows, where there is room for all of it.
                let straight = rows == HIGH && to == at && pace >= at && into.len() >= HIGH * pace;
                let (base, step) = if straight { (into[block..].as_mut_ptr(), pace) } else { (across.as_flattened_mut().as_mut_ptr(), BLOCK) };
                let columns = self.columns(block, block + BLOCK).as_flattened().as_ptr();
                // SAFETY: as in `steep`; `HIGH` rows, `step` apart, of `BLOCK` pixels each.
                #[allow(unused_unsafe)]
                unsafe {
                    let (least, most) = (_mm_set1_ps(0.0008), _mm_set1_ps(1.0));
                    for half in 0..HIGH / 4 {
                        let mut sum = _mm_loadu_ps(sums[half * 4..half * 4 + 4].as_ptr());
                        for four in 0..BLOCK / 4 {
                            let mut told = [least; 4];
                            for (k, told) in told.iter_mut().enumerate() {
                                sum = _mm_add_ps(sum, _mm_loadu_ps(columns.add((four * 4 + k) * HIGH + half * 4)));
                                *told = _mm_and_ps(_mm_cmpgt_ps(sum, least), _mm_min_ps(sum, most));
                            }
                            let [a, b, c, d] = &mut told;
                            _MM_TRANSPOSE4_PS(a, b, c, d);
                            for (k, told) in told.into_iter().enumerate() {
                                _mm_storeu_ps(base.add((half * 4 + k) * step + four * 4), told);
                            }
                        }
                        _mm_storeu_ps(sums[half * 4..half * 4 + 4].as_mut_ptr(), sum);
                    }
                }
                self.columns(block, block + BLOCK).fill([0.0; HIGH]);
                if !straight {
                    for (row, across) in into.chunks_mut(pace).zip(&across).take(rows) {
                        row[block..to].copy_from_slice(&across[..to - block]);
                    }
                }
            }
        }
        even(into, &sums, at, last);
    }
}

/// Room for how much of a lot of rows is covered: whatever was left there, but for what
/// `Sums::told` writes.
struct Lot {
    amount: Scratch,
    count: usize,
}
impl Lot {
    fn new(wide: usize) -> Lot {
        Lot { amount: Scratch::new(wide * HIGH), count: wide * HIGH }
    }
    fn rows(&mut self) -> &mut [f32] {
        // SAFETY: so many floats, and nobody else has them; of a row no more is read than
        // from where to where it has anything, all of which was written.
        unsafe { std::slice::from_raw_parts_mut(self.amount.as_mut_ptr(), self.count) }
    }
}

/// Where a shape's cover lies.
#[derive(Clone, Copy)]
struct Place {
    x0: i32,
    y0: i32,
    x1: i32,
    y1: i32,
}
impl Place {
    /// `shape` and `room` pixels round it, as far as that lies within `window` (its left,
    /// top, right and bottom); none where nothing of it does.
    fn of(shape: &Shape, window: [i32; 4], room: i32) -> Option<Place> {
        let b = shape.bounds?;
        let whole = |v: f64| trunc_f64_i32(clamp(v, -1e8, 1e8));
        let (x0, y0) = (max(whole(b[0].floor()) - room, window[0]), max(whole(b[1].floor()) - room, window[1]));
        let (x1, y1) = (min(whole(b[2].ceil()) + room, window[2]), min(whole(b[3].ceil()) + room, window[3]));
        (x1 > x0 && y1 > y0).then_some(Place { x0, y0, x1, y1 })
    }
    fn wide(&self) -> usize {
        (self.x1 - self.x0) as usize
    }
    /// Which lots of the picture's rows it goes through: the first, and how many.
    fn lots(&self) -> (i32, i32) {
        let first = self.y0.div_euclid(HIGH as i32);
        (first, (self.y1 - 1).div_euclid(HIGH as i32) - first + 1)
    }
    /// The rows of it in one of these: from which, and how many.
    #[inline(always)]
    fn rows(&self, lot: i32) -> (i32, usize) {
        let from = max(lot * HIGH as i32, self.y0);
        (from, max(min((lot + 1) * HIGH as i32, self.y1) - from, 0) as usize)
    }
}

/// The box, of which three make a Gaussian `sigma` pixels wide: how far it goes either way
/// from its middle pixel, and how many of those pixels it takes whole. Of the last on
/// either side as much as makes the three exactly as wide as that, a third of its
/// variance each: a softness of half a pixel is no wider than one, and one blur after
/// another is as wide as both.
fn box_of_blur(sigma: f64) -> (f64, usize) {
    let wide = sigma * sigma;
    let whole = (((4.0 * wide + 1.0).sqrt() - 1.0) / 2.0).floor().max(0.0);
    let last = (2.0 * whole + 1.0) * (wide - whole * (whole + 1.0)) / (6.0 * (whole + 1.0) * (whole + 1.0) - 2.0 * wide);
    (whole + clamp(last, 0.0, 1.0), trunc_f64_i32(whole) as usize)
}
/// How far from a pixel a blur so wide reads.
fn read_by_blur(sigma: f64) -> i32 {
    3 * (box_of_blur(sigma).1 as i32 + 1)
}

impl Cover {
    /// `shape` and `room` pixels round it, as far as that lies within `window` (its left,
    /// top, right and bottom); none where nothing of it does.
    pub(crate) fn of(shape: &Shape, window: [i32; 4], room: i32, context: &Context) -> Option<Cover> {
        let place = Place::of(shape, window, room)?;
        let by = ByRows::of(shape, place.y0, place.y1);
        Some(Cover::made(&by, place, context))
    }
    fn made(by: &ByRows, place: Place, context: &Context) -> Cover {
        let (wide, height) = (place.wide(), place.y1 - place.y0);
        let mut amount = Scratch::new(wide * height as usize);
        let out = Shared32(amount.as_mut_ptr());
        let mut spans = vec![[0, 0]; height as usize];
        let into_spans = SharedSpans(spans.as_mut_ptr());
        let (first_lot, lots) = place.lots();
        for_rows(context, lots, #[inline(always)] |from, to| {
            let mut sums = Sums::new(wide);
            for lot in first_lot + from..first_lot + to {
                let (top, rows) = place.rows(lot);
                sums.add(by.lot(lot), place.x0, (top, rows));
                let at = (top - place.y0) as usize;
                // SAFETY: the rows of this lot and their spans, one worker's.
                let (into, spans) = unsafe { (std::slice::from_raw_parts_mut(out.at(at * wide), rows * wide), into_spans.of(at, rows)) };
                sums.told(rows, into, wide);
                for (row, (into, span)) in into.chunks_exact_mut(wide).zip(spans).enumerate() {
                    let (first, last) = sums.span(row);
                    into[..first].fill(0.0);
                    into[last..].fill(0.0);
                    *span = [first as i32, last as i32];
                }
            }
        });
        Cover { x: place.x0, y: place.y0, width: wide as i32, height, amount, spans }
    }

    /// The same without what `holes` covers.
    pub(crate) fn without(&mut self, holes: &Shape, context: &Context) {
        let window = [self.x, self.y, self.x + self.width, self.y + self.height];
        let Some(cut) = Cover::of(holes, window, 0, context) else { return };
        let (from, to) = (Shared32(self.amount.as_mut_ptr()), cut.amount.as_slice());
        for y in 0..cut.height {
            let row = cut.y + y - self.y;
            let [first, last] = cut.spans[y as usize];
            for x in first..last {
                let column = cut.x + x - self.x;
                // SAFETY: a pixel of this cover, within which the cut's lies.
                unsafe { *from.at(row as usize * self.width as usize + column as usize) *= 1.0 - to[y as usize * cut.width as usize + x as usize] };
            }
        }
    }

    /// The same blurred, as soft as a Gaussian `sigma` pixels wide makes it: three boxes
    /// along the rows, three down the columns, their width no whole number, so that a
    /// softness that is keyed goes smoothly. Several rows go together, and several dozen
    /// columns, each step of theirs one move; where there is nothing, nothing is done.
    pub(crate) fn blurred(&self, sigma: f64, context: &Context) -> Cover {
        /// As many rows as go together, and as many columns.
        const ROWS: usize = 8;
        const COLUMNS: usize = 32;
        let (wide, tall) = (self.width as usize, self.height as usize);
        let mut out = Scratch::new(wide * tall);
        let into = Shared32(out.as_mut_ptr());
        let from = self.amount.as_slice();
        let (reach, cells) = box_of_blur(sigma);
        let shape = Box3 { cells, edge: (reach - cells as f64) as f32, share: (1.0 / (2.0 * reach + 1.0)) as f32 };
        let read = read_by_blur(sigma);
        // Along the rows: as far as they have anything, and as far past that as it is taken.
        let wider = |[a, b]: [i32; 2]| if a < b { [(a - read).max(0), (b + read).min(self.width)] } else { [0, 0] };
        for_rows(context, tall.div_ceil(ROWS) as i32, #[inline(always)] |begin, end| {
            let mut lanes = Lanes::<ROWS>::default();
            for group in begin as usize..end as usize {
                let rows = group * ROWS..((group + 1) * ROWS).min(tall);
                let [a, b] = rows.clone().map(|y| wider(self.spans[y])).filter(|s| s[0] < s[1]).reduce(|p, q| [p[0].min(q[0]), p[1].max(q[1])]).unwrap_or([0, 0]);
                let (a, b) = (a as usize, b as usize);
                if a < b {
                    lanes.clear(b - a, &shape);
                    for (k, y) in rows.clone().enumerate() {
                        lanes.take(k, &from[y * wide + a..y * wide + b]);
                    }
                    lanes.blur(&shape);
                }
                for (k, y) in rows.enumerate() {
                    // SAFETY: row y, this worker's.
                    let row = unsafe { std::slice::from_raw_parts_mut(into.at(y * wide), wide) };
                    row[..a].fill(0.0);
                    row[b..].fill(0.0);
                    if a < b {
                        lanes.give(k, &mut row[a..b]);
                    }
                }
            }
        });
        // Down the columns.
        for_rows(context, wide.div_ceil(COLUMNS) as i32, #[inline(always)] |begin, end| {
            let mut lanes = Lanes::<COLUMNS>::default();
            for block in begin as usize..end as usize {
                let left = block * COLUMNS;
                let across = COLUMNS.min(wide - left);
                let holds = |y: &usize| {
                    let [a, b] = wider(self.spans[*y]);
                    (a as usize) < left + across && b as usize > left
                };
                let Some(first) = (0..tall).find(holds) else { continue };
                let last = (first..tall).rev().find(holds).unwrap_or(first) + 1;
                let (first, last) = (first.saturating_sub(read as usize), (last + read as usize).min(tall));
                lanes.clear(last - first, &shape);
                for y in first..last {
                    // SAFETY: this block's part of row y; the workers' blocks lie apart.
                    let row = unsafe { std::slice::from_raw_parts(into.at(y * wide + left) as *const f32, across) };
                    lanes.line(y - first)[..across].copy_from_slice(row);
                }
                lanes.blur(&shape);
                for y in first..last {
                    // SAFETY: as above.
                    let row = unsafe { std::slice::from_raw_parts_mut(into.at(y * wide + left), across) };
                    row.copy_from_slice(&lanes.line(y - first)[..across]);
                }
            }
        });
        // What each row may have in it now: what the rows so near it had, wider; those
        // looked at sixteen at a time.
        const TOLD: usize = 16;
        let both = |p: [i32; 2], q: [i32; 2]| if p[0] >= p[1] { q } else if q[0] >= q[1] { p } else { [p[0].min(q[0]), p[1].max(q[1])] };
        let told: Vec<[i32; 2]> = self.spans.chunks(TOLD).map(|rows| rows.iter().map(|&s| wider(s)).fold([0, 0], both)).collect();
        let far = read as usize;
        let spans = (0..tall).map(|y| told[y.saturating_sub(far) / TOLD..=(y + far).min(tall - 1) / TOLD].iter().copied().fold([0, 0], both)).collect();
        Cover { x: self.x, y: self.y, width: self.width, height: self.height, amount: out, spans }
    }
}

/// The spans of a cover's rows, for its workers to write each its own.
struct SharedSpans(*mut [i32; 2]);
// SAFETY: each worker writes the rows it was given.
unsafe impl Sync for SharedSpans {}
impl SharedSpans {
    /// # Safety
    /// The rows are the caller's alone, and within the cover.
    #[allow(clippy::mut_from_ref)]
    unsafe fn of(&self, from: usize, rows: usize) -> &mut [[i32; 2]] {
        std::slice::from_raw_parts_mut(self.0.add(from), rows)
    }
}

/// One of the three boxes a blur is made of.
struct Box3 {
    cells: usize,
    edge: f32,
    share: f32,
}

/// `N` lines of pixels side by side, blurred along their length all at once.
struct Lanes<const N: usize> {
    one: Vec<[f32; N]>,
    other: Vec<[f32; N]>,
    long: usize,
    pad: usize,
}
impl<const N: usize> Default for Lanes<N> {
    fn default() -> Self {
        Lanes { one: Vec::new(), other: Vec::new(), long: 0, pad: 0 }
    }
}
impl<const N: usize> Lanes<N> {
    /// Room for lines `long` pixels long, all clear, and as much clear past both ends as
    /// one box takes.
    #[inline(always)]
    fn clear(&mut self, long: usize, shape: &Box3) {
        (self.long, self.pad) = (long, shape.cells + 1);
        for lines in [&mut self.one, &mut self.other] {
            lines.clear();
            lines.resize(long + 2 * self.pad, [0.0; N]);
        }
    }
    #[inline(always)]
    fn line(&mut self, at: usize) -> &mut [f32; N] {
        &mut self.one[self.pad + at]
    }
    #[inline(always)]
    fn take(&mut self, which: usize, from: &[f32]) {
        for (to, from) in self.one[self.pad..].iter_mut().zip(from) {
            to[which] = *from;
        }
    }
    #[inline(always)]
    fn give(&self, which: usize, to: &mut [f32]) {
        for (to, from) in to.iter_mut().zip(&self.one[self.pad..]) {
            *to = from[which];
        }
    }
    #[inline(always)]
    fn blur(&mut self, shape: &Box3) {
        let (cells, edge, share, pad, long) = (shape.cells, shape.edge, shape.share, self.pad, self.long);
        for pass in 0..4 {
            if pass == 3 {
                // (Three passes leave it in the other.)
                std::mem::swap(&mut self.one, &mut self.other);
                break;
            }
            let (a, b) = if pass % 2 == 0 { (&self.one[..], &mut self.other[..]) } else { (&self.other[..], &mut self.one[..]) };
            let mut sum = [0.0f32; N];
            for line in &a[pad - cells..=(pad + cells).min(a.len() - 1)] {
                for (s, v) in sum.iter_mut().zip(line) {
                    *s += v;
                }
            }
            let (a, b) = (&a[..long + 2 * pad], &mut b[pad..pad + long]);
            for (y, into) in b.iter_mut().enumerate() {
                // The box about the line at y + pad: what is cut of it at either end, what
                // comes into it next and what goes.
                let (above, below) = (&a[y], &a[y + 2 * pad]);
                let gone = &a[y + 1];
                for k in 0..N {
                    into[k] = (sum[k] + edge * (above[k] + below[k])) * share;
                    sum[k] += below[k] - gone[k];
                }
            }
        }
    }
}

/// What the cast is painted with: from what it stands on (Near) to its farthest end (Far)
/// it goes from one colour to the other and from one softness to the other.
pub(crate) struct Look {
    near: [f32; 2],
    far: [f32; 2],
    near_colour: [f32; 4],
    far_colour: [f32; 4],
    /// Pixels of the picture, as a Gaussian's sigma.
    soft: [f64; 2],
    /// The faint shade round it that a lamp with some breadth leaves: how strong, how soft.
    halo: (f32, f64),
    opacity: f32,
    show: i32,
}
const SHOW_ALONE: i32 = 0;
const SHOW_OVER: i32 = 1;
const SHOW_CUT: i32 = 2;

/// The values a look takes, from its first on, and the most it draws past the shape.
pub(crate) const LOOK_VALUES: usize = 18;
pub(crate) fn look_room(v: &[f32], from: usize) -> f64 {
    let soft = |k: usize, fallback: f32| clamp(f64::from(value(v, from + 12 + k, fallback)), 0.0, 1000.0) * 0.5;
    let halo = if value(v, from + 14, 0.0) > 0.0 { soft(3, 40.0) } else { 0.0 };
    3.0 * soft(0, 1.0).max(soft(1, 6.0)).max(halo) + 2.0
}

impl Look {
    /// Whether nothing of what it paints shows, and the layer stays as it is.
    pub(crate) fn nothing(v: &[f32], from: usize) -> bool {
        clamp(whole(v, from + 17, SHOW_ALONE), 0, 2) == SHOW_OVER && value(v, from + 16, 100.0) <= 0.0
    }
    pub(crate) fn of(v: &[f32], from: usize, area: &Rect, scale: f64) -> Look {
        let colour = |at: usize, fallback: [f32; 4]| [0, 1, 2, 3].map(|k| clamp(value(v, from + at + k, fallback[k]), 0.0, 1.0));
        let place = |at: usize, fallback: [f32; 2]| {
            let q = [value(v, from + at, fallback[0]), value(v, from + at + 1, fallback[1])];
            [(area.x + f64::from(q[0]) / 100.0 * area.w) as f32, (area.y + f64::from(q[1]) / 100.0 * area.h) as f32]
        };
        let soft = |k: usize, fallback: f32| clamp(f64::from(value(v, from + 12 + k, fallback)), 0.0, 1000.0) * scale * 0.5;
        Look {
            near_colour: colour(0, NEAR),
            far_colour: colour(4, FAR),
            near: place(8, [50.0, 100.0]),
            far: place(10, [50.0, 0.0]),
            soft: [soft(0, 1.0), soft(1, 6.0)],
            halo: (clamp(value(v, from + 14, 0.0), 0.0, 100.0) / 100.0, soft(3, 40.0)),
            opacity: clamp(value(v, from + 16, 100.0), 0.0, 100.0) / 100.0,
            show: clamp(whole(v, from + 17, SHOW_ALONE), 0, 2),
        }
    }

    /// The shape, less its holes, laid on the picture.
    pub(crate) fn paint(&self, pixels: Pixels, size: (i32, i32), shape: &Shape, holes: Option<&Shape>, context: &Context) {
        let wide = size.0.max(0) as usize;
        let colour = [0, 1, 2, 3].map(|k| if k < 3 { [self.near_colour[k], self.far_colour[k] - self.near_colour[k]] } else { [1.0, 0.0] });
        let strength = self.strength();
        self.rows((0, 0), size, shape, holes, None, true, context, #[inline(always)] |y, first, covered, way| {
            // SAFETY: row y, this worker's.
            let row = unsafe { pixels.floats(y, wide * 4) };
            let last = first + covered.len();
            if self.show != SHOW_OVER {
                row[..first * 4].fill(0.0);
                row[last * 4..].fill(0.0);
            }
            let told = row[first * 4..last * 4].as_chunks_mut::<4>().0.iter_mut().zip(covered.iter().zip(way));
            match self.show {
                SHOW_CUT => {
                    for (p, (covered, t)) in told {
                        let a = covered * (strength[0] + strength[1] * t);
                        for c in p.iter_mut() {
                            *c *= a;
                        }
                    }
                }
                SHOW_ALONE => {
                    for (p, (covered, t)) in told {
                        let a = covered * (strength[0] + strength[1] * t);
                        for (c, [near, more]) in p.iter_mut().zip(colour) {
                            *c = (near + more * t) * a;
                        }
                    }
                }
                _ => {
                    for (p, (covered, t)) in told {
                        let a = covered * (strength[0] + strength[1] * t);
                        for (c, [near, more]) in p.iter_mut().zip(colour) {
                            *c = (near + more * t) * a + *c * (1.0 - a);
                        }
                    }
                }
            }
        });
    }

    /// How far past the shape anything of it is drawn, in pixels.
    fn room(&self) -> i32 {
        let [near, far] = self.soft;
        let round = if self.halo.0 > 0.0 { self.halo.1 } else { 0.0 };
        trunc_f64_i32((3.0 * near.max(far).max(round) + 2.0).ceil())
    }

    /// Where all lies that it leaves of the shape (`Effect::lies`).
    pub(crate) fn lies(&self, shape: &Shape) -> Option<([f64; 4], i32)> {
        let how = match self.show {
            SHOW_ALONE => LIES_BY_ITSELF,
            SHOW_CUT => LIES_AS_CUT,
            _ => return None,
        };
        let room = f64::from(self.room());
        Some((shape.bounds.map_or([0.0; 4], |b| [b[0] - room, b[1] - room, b[2] + room, b[3] + room]), how))
    }

    /// The same told to the program (`Effect::draws`): not of one laid over the layer, or
    /// cutting it, which goes by the layer's picture.
    pub(crate) fn told(&self, drawing: &mut Drawing) -> bool {
        let colour = |of: [f32; 4]| [of[0], of[1], of[2], of[3] * self.opacity];
        (drawing.near, drawing.far) = (self.near.map(f64::from), self.far.map(f64::from));
        (drawing.near_colour, drawing.far_colour) = (colour(self.near_colour), colour(self.far_colour));
        [drawing.near_softness, drawing.far_softness] = self.soft;
        (drawing.halo, drawing.halo_softness) = (f64::from(self.halo.0), self.halo.1);
        self.show == SHOW_ALONE
    }

    /// How strongly it shows at Near, and how much more at Far.
    fn strength(&self) -> [f32; 2] {
        [self.near_colour[3] * self.opacity, (self.far_colour[3] - self.near_colour[3]) * self.opacity]
    }

    /// The blurs from the sharpest it is anywhere to the softest, each at most twice as wide
    /// as the one before, and what each adds to it.
    fn blurs(&self) -> Blurs {
        let [near, far] = self.soft;
        let (least, most) = (near.min(far), near.max(far));
        let round = if self.halo.0 > 0.0 { self.halo.1 } else { 0.0 };
        let steps = if most - least < 0.05 { 0 } else { trunc_f64_i32(((most + 0.6) / (least + 0.6)).log2().ceil()).max(1) as usize };
        let sigmas: Vec<f64> = (0..=steps).map(|k| if steps == 0 { least } else { (least + 0.6) * ((most + 0.6) / (least + 0.6)).powf(k as f64 / steps as f64) - 0.6 }).collect();
        let mut there = 0.0f64;
        let mut adds: Vec<f64> = Vec::with_capacity(sigmas.len());
        for &sigma in &sigmas {
            let more = (sigma * sigma - there * there).max(0.0).sqrt();
            adds.push(if more > 0.05 { more } else { 0.0 });
            there = if more > 0.05 { sigma } else { there };
        }
        // The faint shade is the softest of them blurred on (or that itself, where it is
        // softer than the shade was to be).
        let faint = (self.halo.0 > 0.0).then(|| (round * round - there * there).max(0.01).sqrt());
        // Past the picture's edges lies what the blurs bring into it: as much of that as
        // they read, so that a part of the layer has in it what the whole of it has.
        let read = adds.iter().filter(|&&more| more > 0.0).chain(&faint).map(|&more| read_by_blur(more)).sum::<i32>();
        Blurs { sigmas, adds, faint, read }
    }

    /// Row by row how much of a part of the picture, `width` by `height` from (`left`,
    /// `top`) on, the shape covers less its holes, as soft as it is there. `each` is told
    /// the row, the first pixel of it that has anything, how much of that one and of each
    /// after it is covered, and how far each is on the way from Near to Far (nothing of
    /// that, where it is not `asked`); nothing of a row, where nothing is. `known`: their
    /// edges by rows, where there are such already.
    #[inline(always)]
    #[allow(clippy::too_many_arguments)]
    fn rows(&self, (left, top): (i32, i32), (width, height): (i32, i32), shape: &Shape, holes: Option<&Shape>, known: Option<&Known>, asked: bool, context: &Context, each: impl Fn(i32, usize, &[f32], &[f32]) + Sync) {
        let [near, far] = self.soft;
        let room = self.room();
        let Blurs { sigmas, adds, faint, read } = self.blurs();
        let steps = sigmas.len() - 1;
        let window = [left - read, top - read, left + width + read, top + height + read];
        let known = known.filter(|known| known.shape.holds(window[1], window[3]));
        let place = Place::of(shape, window, room).filter(|c| c.x0 < left + width && c.y0 < top + height && c.x1 > left && c.y1 > top);
        let axis = [self.far[0] - self.near[0], self.far[1] - self.near[1]];
        let long = axis[0] * axis[0] + axis[1] * axis[1];
        let along = if long > 1e-6 { [axis[0] / long, axis[1] / long] } else { [0.0; 2] };
        // How far on the way from Near to Far the pixels of row `y` are, from `first` on.
        let on_the_way = {
            #[inline(always)]
            |y: i32, first: usize, way: &mut [f32]| {
                let start = ((first as i32 + left) as f32 + 0.5 - self.near[0]) * along[0] + ((y + top) as f32 + 0.5 - self.near[1]) * along[1];
                for (x, way) in way.iter_mut().enumerate() {
                    *way = clamp(start + x as f32 * along[0], 0.0, 1.0);
                }
            }
        };
        let wide = width as usize;
        let Some(place) = place else {
            return for_rows(context, height, #[inline(always)] |from, to| (from..to).for_each(|y| each(y, 0, &[], &[])));
        };
        let made;
        let by = match known {
            Some(known) => &known.shape,
            None => {
                made = ByRows::of(shape, place.y0, place.y1);
                &made
            }
        };
        if steps == 0 && adds[0] == 0.0 && faint.is_none() {
            // As sharp as it is cut: told row by row as it is worked out, and no picture of
            // it made. (There is none past the part asked for: it is not blurred.)
            let hole = holes.and_then(|holes| Some((holes, Place::of(holes, [place.x0, place.y0, place.x1, place.y1], 0)?)));
            let made;
            let cuts = match (hole, known.and_then(|known| known.holes.as_ref())) {
                (Some((_, at)), Some(by)) => Some((at, by)),
                (Some((holes, at)), None) => {
                    made = ByRows::of(holes, at.y0, at.y1);
                    Some((at, &made))
                }
                (None, _) => None,
            };
            let (first_lot, lots) = (top.div_euclid(HIGH as i32), (top + height - 1).div_euclid(HIGH as i32) - top.div_euclid(HIGH as i32) + 1);
            return for_rows(context, lots, #[inline(always)] |from, to| {
                let across = place.wide();
                let (mut sums, mut amount) = (Sums::new(across), Lot::new(across));
                let amount = amount.rows();
                let mut cut = cuts.map(|(at, _)| (Sums::new(at.wide()), Lot::new(at.wide())));
                let mut way = vec![0.0f32; if asked { across } else { 0 }];
                for lot in first_lot + from..first_lot + to {
                    let all = max(lot * HIGH as i32, top)..min((lot + 1) * HIGH as i32, top + height);
                    let (begin, rows) = place.rows(lot);
                    if rows == 0 {
                        all.for_each(|y| each(y - top, 0, &[], &[]));
                        continue;
                    }
                    sums.add(by.lot(lot), place.x0, (begin, rows));
                    sums.told(rows, amount, across);
                    if let (Some((at, by)), Some((holes, cut))) = (cuts, &mut cut) {
                        let cut = cut.rows();
                        let (cut_from, cut_rows) = at.rows(lot);
                        if cut_rows > 0 {
                            holes.add(by.lot(lot), at.x0, (cut_from, cut_rows));
                            holes.told(cut_rows, cut, at.wide());
                        }
                        let aside = (at.x0 - place.x0) as usize;
                        for (k, cut) in cut.chunks_exact(at.wide()).enumerate().take(cut_rows) {
                            let row = k + (cut_from - begin) as usize;
                            // (Nothing of the row past what the shape has of it.)
                            let ((first, last), (from, to)) = (sums.span(row), holes.span(k));
                            let (from, to) = (from.max(first.saturating_sub(aside)), to.min(last.saturating_sub(aside)));
                            if from < to {
                                for (amount, cut) in amount[row * across + aside..][from..to].iter_mut().zip(&cut[from..to]) {
                                    *amount *= 1.0 - cut;
                                }
                            }
                        }
                    }
                    for y in all {
                        let row = y - begin;
                        let (first, last) = if row >= 0 && row < rows as i32 { sums.span(row as usize) } else { (0, 0) };
                        if first >= last {
                            each(y - top, 0, &[], &[]);
                            continue;
                        }
                        let amount = &amount[row as usize * across..][first..last];
                        let place_in_it = (first as i32 + place.x0 - left) as usize;
                        if asked {
                            on_the_way(y - top, place_in_it, &mut way[..last - first]);
                        }
                        each(y - top, place_in_it, amount, &way[..if asked { last - first } else { 0 }]);
                    }
                }
            });
        }
        let mut cover = Cover::made(by, place, context);
        if let Some(holes) = holes {
            cover.without(holes, context);
        }
        let mut soft: Vec<Cover> = Vec::with_capacity(steps + 1);
        for (k, &more) in adds.iter().enumerate() {
            let last = soft.last().unwrap_or(&cover);
            // (All of one softness, and that none: the cover as it is.)
            if more > 0.0 {
                soft.push(last.blurred(more, context));
            } else if k > 0 || steps > 0 {
                soft.push(Cover { amount: copied(&last.amount), spans: last.spans.clone(), ..*last });
            }
        }
        let faint = faint.map(|more| soft.last().unwrap_or(&cover).blurred(more, context));
        // (The last of them has something wherever any of them has.)
        let widest = faint.as_ref().or(soft.last()).unwrap_or(&cover);
        let faint = faint.as_ref().map(|f| f.amount.as_slice());
        let levels: Vec<&[f32]> = if soft.is_empty() { vec![cover.amount.as_slice()] } else { soft.iter().map(|c| c.amount.as_slice()).collect() };
        let squares: Vec<f32> = sigmas.iter().map(|s| (s * s) as f32).collect();
        let (from_soft, to_soft) = (near as f32, far as f32);
        let pace = cover.width as usize;
        let halo = self.halo.0;
        for_rows(context, height, #[inline(always)] |from, to| {
            // Of a row: how far each pixel is on the way from Near to Far, how soft that
            // is (squared), and how much of it is covered.
            let (mut way, mut square, mut covered) = (vec![0.0f32; wide], vec![0.0f32; wide], vec![0.0f32; wide]);
            for y in from..to {
                let line = y + top - cover.y;
                let span = if line < 0 || line >= cover.height { [0, 0] } else { widest.spans[line as usize] };
                let (first, last) = ((span[0] + cover.x - left).clamp(0, width) as usize, (span[1] + cover.x - left).clamp(0, width) as usize);
                if first >= last {
                    each(y, 0, &[], &[]);
                    continue;
                }
                let across = last - first;
                let at = line as usize * pace + (first as i32 + left - cover.x) as usize;
                let (way, square, covered) = (&mut way[..across], &mut square[..across], &mut covered[..across]);
                if asked || levels.len() > 1 {
                    on_the_way(y, first, way);
                }
                if levels.len() == 1 {
                    covered.copy_from_slice(&levels[0][at..at + across]);
                } else {
                    for (square, way) in square.iter_mut().zip(&*way) {
                        let here = from_soft + (to_soft - from_soft) * way;
                        *square = here * here;
                    }
                    // Between which two of the blurs each pixel lies: along a row that only
                    // grows or only falls, so each two have one stretch of it.
                    let grows = square[across - 1] >= square[0];
                    let past = |limit: f32| if grows { square.partition_point(|&s| s <= limit) } else { square.partition_point(|&s| s > limit) };
                    let mut there = if grows { 0 } else { across };
                    for k in 0..levels.len() - 1 {
                        let end = if k + 2 < levels.len() { past(squares[k + 1]) } else if grows { across } else { 0 };
                        let of = if grows { there..end.max(there) } else { end.min(there)..there };
                        there = end;
                        if of.is_empty() {
                            continue;
                        }
                        let (low, by) = (squares[k], 1.0 / (squares[k + 1] - squares[k]).max(1e-9));
                        let (a, b) = (&levels[k][at + of.start..at + of.end], &levels[k + 1][at + of.start..at + of.end]);
                        for ((covered, square), (a, b)) in covered[of.clone()].iter_mut().zip(&square[of]).zip(a.iter().zip(b)) {
                            *covered = a + (b - a) * clamp((square - low) * by, 0.0, 1.0);
                        }
                    }
                }
                if let Some(faint) = faint {
                    for (covered, faint) in covered.iter_mut().zip(&faint[at..at + across]) {
                        *covered = 1.0 - (1.0 - *covered) * (1.0 - halo * faint);
                    }
                }
                each(y, first, covered, if asked { way } else { &[] });
            }
        });
    }
}

/// How soft a look is, from its sharpest place to its softest.
struct Blurs {
    /// As a Gaussian's sigma, and by how much each blurs the one before it.
    sigmas: Vec<f64>,
    adds: Vec<f64>,
    /// How much more the faint shade round it is.
    faint: Option<f64>,
    /// How far past the picture's edges all of that reads.
    read: i32,
}

/// The edges of a shape and of its holes by the rows they go through.
struct Known {
    shape: ByRows,
    holes: Option<ByRows>,
}

/// One of the cast ready to be told how much it covers, part by part (`Effect::covers`).
pub(crate) struct Ready {
    shape: Shape,
    holes: Option<Shape>,
    look: Look,
    /// Their edges by rows, found when the first part is asked for.
    known: std::sync::OnceLock<Known>,
}
impl Ready {
    /// For the program to hold; null where it goes by the layer's own picture.
    pub(crate) fn held(shape: Shape, holes: Option<Shape>, look: Look) -> *mut c_void {
        if look.show == SHOW_ALONE { Box::into_raw(Box::new(Ready { shape, holes, look, known: std::sync::OnceLock::new() })).cast() } else { std::ptr::null_mut() }
    }
}
pub(crate) unsafe extern "C" fn ready_covers(amount: *mut f32, width: i32, height: i32, stride: i32, ready: *const c_void, context: *const Context) -> i32 {
    // SAFETY: what one of the cast's `prepare` held.
    let Some((context, ready)) = Context::read(context).zip(ready.cast::<Ready>().as_ref()) else { return 1 };
    if width <= 0 || height <= 0 {
        return 0;
    }
    let place = raster_place(&context, width, height);
    let known = ready.known.get_or_init(|| {
        let read = ready.look.blurs().read;
        let by = |shape: &Shape| ByRows::of(shape, -read, place.height + read);
        Known { shape: by(&ready.shape), holes: ready.holes.as_ref().map(by) }
    });
    let out = Shared32(amount);
    let (wide, pace) = (width as usize, stride as usize / size_of::<f32>());
    let strength = ready.look.strength();
    // (As strong at Far as it is at Near: nobody asks how far it is on the way.)
    let goes = strength[1] != 0.0;
    ready.look.rows((place.x, place.y), (width, height), &ready.shape, ready.holes.as_ref(), Some(known), goes, &context, #[inline(always)] |y, first, covered, way| {
        // SAFETY: row y, this worker's.
        let row = unsafe { std::slice::from_raw_parts_mut(out.at(y as usize * pace), wide) };
        row[..first].fill(0.0);
        row[first + covered.len()..].fill(0.0);
        let row = &mut row[first..first + covered.len()];
        if goes {
            for (a, (covered, t)) in row.iter_mut().zip(covered.iter().zip(way)) {
                *a = covered * (strength[0] + strength[1] * t);
            }
        } else {
            for (a, covered) in row.iter_mut().zip(covered) {
                *a = covered * strength[0];
            }
        }
    });
    0
}
pub(crate) unsafe extern "C" fn ready_release(ready: *mut c_void) {
    if !ready.is_null() {
        // SAFETY: held by `Ready::held`, and given back once.
        drop(Box::from_raw(ready.cast::<Ready>()));
    }
}

fn copied(from: &Scratch) -> Scratch {
    let from = from.as_slice();
    let mut to = Scratch::new(from.len());
    // SAFETY: as many floats, written before they are read.
    unsafe { std::ptr::copy_nonoverlapping(from.as_ptr(), to.as_mut_ptr(), from.len()) };
    to
}

/// An emerald shade, and the lighter green it turns to: what the cast is until it is given
/// colours of its own.
pub(crate) const NEAR: [f32; 4] = [0.02, 0.22, 0.165, 1.0];
pub(crate) const FAR: [f32; 4] = [0.055, 0.49, 0.345, 1.0];
