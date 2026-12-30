//! A layer's blur, glow and drop shadow on the processor (precision.cpp): the
//! three box passes over premultiplied float pixels that stand in for a
//! Gaussian, their sums kept in double and each result rounded to float where
//! the C++ rounded it; the picture made smaller for a wide one and drawn back
//! up between its pixels; a halo tinted and laid behind the layer, in place or
//! shifted; and pixels taken into linear light and back by sRGB's curve,
//! looked up in 4,096 steps between black and white and worked out past them.
//!
//! Moved from precision.cpp term for term, in the same order of operations
//! (`--precision-self-test` holds it to the C++ it replaced, kept in
//! src/rust_reference_precision.inl). The C++ keeps the pictures, which of
//! the card and the processor is the quicker for a blur, and the card's own
//! path; the processor's pixels are worked out here, on the host's workers.
//!
//! The C++ summed four channels at a time in SSE2's doubles: the same IEEE
//! additions, subtractions and products as one channel at a time, so the
//! numbers here are those of either.

use std::cell::RefCell;
use std::sync::OnceLock;

use wavy_lanes::squares::{Squares, SQUARE};

use crate::pool::{share, In, Out};
use crate::tracker::Parallel;

extern "C" {
    // The C runtime's, as std::pow(float, float) calls it in the C++.
    fn powf(x: f32, y: f32) -> f32;
}

/// `std::clamp` as MSVC has it: the upper bound looked at first.
#[inline(always)]
fn clamp_f64(v: f64, lo: f64, hi: f64) -> f64 {
    if hi < v {
        hi
    } else if v < lo {
        lo
    } else {
        v
    }
}

#[inline(always)]
fn clamp_f32(v: f32, lo: f32, hi: f32) -> f32 {
    if hi < v {
        hi
    } else if v < lo {
        lo
    } else {
        v
    }
}

#[inline(always)]
fn clamp_i32(v: i32, lo: i32, hi: i32) -> i32 {
    if hi < v {
        hi
    } else if v < lo {
        lo
    } else {
        v
    }
}

/// MSVC's `std::floor` of a double, as an int the C++ took it as (`int(...)`).
#[inline(always)]
fn floor_int(v: f64) -> i32 {
    v.floor() as i32
}

// ---- Box passes ------------------------------------------------------------------

/// One box pass along a line of `length` pixels, four floats each and `stride`
/// floats apart (precision.cpp's boxLine): the window [n-r, n+r] clipped to
/// the ends and always divided by 2r+1.
///
/// # Safety
/// `input` and `out` hold `length` pixels at their strides; they may be the
/// same line only if nothing is read after it is written (never, here).
#[inline(always)]
unsafe fn box_line(input: *const f32, in_stride: isize, out: *mut f32, out_stride: isize, length: i32, r: i32, inverse: f64) {
    box_lines::<4, false>(input, in_stride, out, out_stride, length, r, inverse);
}

/// box_line over `N` floats a step at once -- several pixels' channels side
/// by side, each summed, taken away and divided in the very order box_line
/// works one pixel's: the same numbers, `N` running sums in flight rather
/// than four, so the processor is not left waiting on one sum's last addition.
/// `EDGE`: past the ends the line goes on as its last pixel there, rather than
/// empty.
///
/// # Safety
/// As box_line's, with `N` floats a step.
#[inline(always)]
unsafe fn box_lines<const N: usize, const EDGE: bool>(input: *const f32, in_stride: isize, out: *mut f32, out_stride: isize, length: i32, r: i32, inverse: f64) {
    let first = r.min(length - 1);
    let mut sum = [0f64; N];
    if EDGE {
        let last = input.offset((length - 1) as isize * in_stride);
        for c in 0..N {
            sum[c] = *input.add(c) as f64 * r as f64 + *last.add(c) as f64 * (r - first) as f64;
        }
    }
    let mut n = 0;
    while n <= first {
        let p = input.offset(n as isize * in_stride);
        for c in 0..N {
            sum[c] += *p.add(c) as f64;
        }
        n += 1;
    }
    for n in 0..length {
        let o = out.offset(n as isize * out_stride);
        for c in 0..N {
            *o.add(c) = (sum[c] * inverse) as f32;
        }
        if EDGE || n - r >= 0 {
            let p = input.offset((n - r).max(0) as isize * in_stride);
            for c in 0..N {
                sum[c] -= *p.add(c) as f64;
            }
        }
        if EDGE || n + r + 1 < length {
            let p = input.offset((n + r + 1).min(length - 1) as isize * in_stride);
            for c in 0..N {
                sum[c] += *p.add(c) as f64;
            }
        }
    }
}

/// box_line along `K` rows at once, each its own four sums worked in
/// box_line's order: `input[k]` into `out[k]`, pixels four floats apart.
///
/// # Safety
/// Each row holds `length` pixels; an output is none of the inputs.
#[inline(always)]
unsafe fn box_rows<const K: usize, const EDGE: bool>(input: [*const f32; K], out: [*mut f32; K], length: i32, r: i32, inverse: f64) {
    let first = r.min(length - 1);
    let mut sum = [[0f64; 4]; K];
    if EDGE {
        for k in 0..K {
            let last = input[k].add((length - 1) as usize * 4);
            for c in 0..4 {
                sum[k][c] = *input[k].add(c) as f64 * r as f64 + *last.add(c) as f64 * (r - first) as f64;
            }
        }
    }
    let mut n = 0;
    while n <= first {
        for k in 0..K {
            let p = input[k].add(n as usize * 4);
            for c in 0..4 {
                sum[k][c] += *p.add(c) as f64;
            }
        }
        n += 1;
    }
    for n in 0..length {
        for k in 0..K {
            let o = out[k].add(n as usize * 4);
            for c in 0..4 {
                *o.add(c) = (sum[k][c] * inverse) as f32;
            }
        }
        if EDGE || n - r >= 0 {
            for k in 0..K {
                let p = input[k].add((n - r).max(0) as usize * 4);
                for c in 0..4 {
                    sum[k][c] -= *p.add(c) as f64;
                }
            }
        }
        if EDGE || n + r + 1 < length {
            for k in 0..K {
                let p = input[k].add((n + r + 1).min(length - 1) as usize * 4);
                for c in 0..4 {
                    sum[k][c] += *p.add(c) as f64;
                }
            }
        }
    }
}

thread_local! {
    static LINES: RefCell<(Vec<f32>, Vec<f32>, Vec<f32>)> = const { RefCell::new((Vec::new(), Vec::new(), Vec::new())) };
}

/// The three box passes of one axis in a single sweep, then the three of the
/// other (precision.cpp's softenFusedInto): `input` into `out`, both
/// `width` by `height`, rows `in_stride` and `out_stride` floats long. The
/// rows on `rows`, the bands of eight columns one at a time on `each`.
///
/// # Safety
/// `input` and `out` hold the pictures; `out` is not `input`.
#[allow(clippy::too_many_arguments)]
pub unsafe fn soften_fused(input: *const f32, in_stride: isize, width: i32, height: i32, r: i32, out: *mut f32, out_stride: isize, rows: Parallel, each: Parallel) {
    if width <= 0 || height <= 0 {
        return;
    }
    fused_across::<false>(input, in_stride, width, height, r, out, out_stride, rows);
    fused_down::<false>(width, height, r, out, out_stride, each);
}

/// Which way a picture is blurred, and what lies past its edges: nothing, or its
/// outermost pixels carried on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Way {
    pub across: bool,
    pub down: bool,
    pub edges: bool,
}

/// soften_fused along the axes `way` says, past the edges what it says.
///
/// # Safety
/// As soften_fused's.
#[allow(clippy::too_many_arguments)]
pub unsafe fn soften_along(input: *const f32, in_stride: isize, width: i32, height: i32, r: i32, way: Way, out: *mut f32, out_stride: isize, rows: Parallel, each: Parallel) {
    if width <= 0 || height <= 0 {
        return;
    }
    match (way.across, way.edges) {
        (true, false) => fused_across::<false>(input, in_stride, width, height, r, out, out_stride, rows),
        (true, true) => fused_across::<true>(input, in_stride, width, height, r, out, out_stride, rows),
        (false, _) => {
            let (src, dst) = (In(input), Out(out));
            share(rows, height, &|begin, end| {
                for y in begin..end {
                    // SAFETY: row y of each picture.
                    unsafe { std::ptr::copy_nonoverlapping(src.at().offset(y as isize * in_stride), dst.at().offset(y as isize * out_stride), width as usize * 4) };
                }
            });
        }
    }
    match (way.down, way.edges) {
        (true, false) => fused_down::<false>(width, height, r, out, out_stride, each),
        (true, true) => fused_down::<true>(width, height, r, out, out_stride, each),
        (false, _) => {}
    }
}

/// soften_fused's rows: `input` swept across into `out`.
#[allow(clippy::too_many_arguments)]
unsafe fn fused_across<const EDGE: bool>(input: *const f32, in_stride: isize, width: i32, height: i32, r: i32, out: *mut f32, out_stride: isize, rows: Parallel) {
    let inverse = 1.0 / (2 * r + 1) as f64;
    let (src, dst) = (In(input), Out(out));
    // Four rows at a time, each as box_line would sweep it alone.
    const ROWS: usize = 4;
    share(rows, height, &|begin, end| {
        LINES.with(|lines| {
            let lines = &mut *lines.borrow_mut();
            let line = width as usize * 4;
            lines.0.resize(line * ROWS, 0.0);
            lines.1.resize(line * ROWS, 0.0);
            // (Here, for it is not put in place where `share` makes it `at_best`.)
            wavy_lanes::at_best(#[inline(always)] || {
                let mut y = begin;
                while y + ROWS as i32 <= end {
                    // SAFETY: rows y.. y+3 of each picture; the lines are this worker's.
                    unsafe {
                        let source: [*const f32; ROWS] = std::array::from_fn(|k| src.at().offset((y + k as i32) as isize * in_stride) as *const f32);
                        let dest: [*mut f32; ROWS] = std::array::from_fn(|k| dst.at().offset((y + k as i32) as isize * out_stride));
                        let a: [*mut f32; ROWS] = std::array::from_fn(|k| lines.0.as_mut_ptr().add(k * line));
                        let b: [*mut f32; ROWS] = std::array::from_fn(|k| lines.1.as_mut_ptr().add(k * line));
                        box_rows::<ROWS, EDGE>(source, a, width, r, inverse);
                        box_rows::<ROWS, EDGE>(a.map(|p| p as *const f32), b, width, r, inverse);
                        box_rows::<ROWS, EDGE>(b.map(|p| p as *const f32), dest, width, r, inverse);
                    }
                    y += ROWS as i32;
                }
                while y < end {
                    // SAFETY: row y of each picture; the lines are this worker's.
                    unsafe {
                        let source = src.at().offset(y as isize * in_stride);
                        let dest = dst.at().offset(y as isize * out_stride);
                        box_lines::<4, EDGE>(source, 4, lines.0.as_mut_ptr(), 4, width, r, inverse);
                        box_lines::<4, EDGE>(lines.0.as_ptr(), 4, lines.1.as_mut_ptr(), 4, width, r, inverse);
                        box_lines::<4, EDGE>(lines.1.as_ptr(), 4, dest, 4, width, r, inverse);
                    }
                    y += 1;
                }
            });
        })
    });
}

/// soften_fused's columns: `out` swept down where it lies.
unsafe fn fused_down<const EDGE: bool>(width: i32, height: i32, r: i32, out: *mut f32, out_stride: isize, each: Parallel) {
    let inverse = 1.0 / (2 * r + 1) as f64;
    let dst = Out(out);
    // A band of columns at a time, copied out whole rows at a time, swept,
    // and written back where it was.
    const BAND: i32 = 8;
    share(each, (width + BAND - 1) / BAND, &|begin, end| {
        LINES.with(|lines| {
            let lines = &mut *lines.borrow_mut();
            lines.0.resize(BAND as usize * height as usize * 4, 0.0);
            lines.1.resize(BAND as usize * height as usize * 4, 0.0);
            lines.2.resize(BAND as usize * height as usize * 4, 0.0);
            wavy_lanes::at_best(#[inline(always)] || {
                for block in begin..end {
                    let x0 = block * BAND;
                    let count = BAND.min(width - x0);
                    if count <= 0 {
                        continue;
                    }
                    let floats = count as usize * 4;
                    // SAFETY: the band's columns of every row, this worker's alone.
                    unsafe {
                        let columns = lines.2.as_mut_ptr();
                        for y in 0..height {
                            std::ptr::copy_nonoverlapping(
                                dst.at().offset(y as isize * out_stride).add(x0 as usize * 4),
                                columns.add(y as usize * BAND as usize * 4),
                                floats,
                            );
                        }
                        if count == BAND {
                            // The band's eight columns side by side, at once.
                            const WIDE: usize = BAND as usize * 4;
                            box_lines::<WIDE, EDGE>(columns, WIDE as isize, lines.0.as_mut_ptr(), WIDE as isize, height, r, inverse);
                            box_lines::<WIDE, EDGE>(lines.0.as_ptr(), WIDE as isize, lines.1.as_mut_ptr(), WIDE as isize, height, r, inverse);
                            box_lines::<WIDE, EDGE>(lines.1.as_ptr(), WIDE as isize, columns, WIDE as isize, height, r, inverse);
                        } else {
                            for c in 0..count {
                                let column = columns.add(c as usize * 4);
                                box_lines::<4, EDGE>(column, (BAND * 4) as isize, lines.0.as_mut_ptr(), 4, height, r, inverse);
                                box_lines::<4, EDGE>(lines.0.as_ptr(), 4, lines.1.as_mut_ptr(), 4, height, r, inverse);
                                box_lines::<4, EDGE>(lines.1.as_ptr(), 4, column, (BAND * 4) as isize, height, r, inverse);
                            }
                        }
                        for y in 0..height {
                            std::ptr::copy_nonoverlapping(
                                columns.add(y as usize * BAND as usize * 4),
                                dst.at().offset(y as isize * out_stride).add(x0 as usize * 4),
                                floats,
                            );
                        }
                    }
                }
            });
        })
    });
}

/// How many pixels off the three passes of `r` look.
pub fn reaches(r: i32) -> usize {
    3 * r.max(0) as usize
}

/// soften_fused where only the squares `wanted` of the result are looked at: `input`
/// need hold no more than the squares that lie within three times `r` of those, across
/// and down (`reaches`), and no more than them is written to `out` that means anything.
///
/// Each stretch of a row, and of a column, is swept by itself, from as far ahead of it
/// as the three passes look: what lies further off is in none of its sums. (And a sum
/// is the same wherever it was begun: a double holds what is added to it and taken away
/// again whole.)
///
/// # Safety
/// As soften_fused's, `wanted` the squares of a picture that size.
#[allow(clippy::too_many_arguments)]
pub unsafe fn soften_wanted(input: *const f32, in_stride: isize, width: i32, height: i32, r: i32, out: *mut f32, out_stride: isize, wanted: Squares, rows: Parallel, each: Parallel) {
    if width <= 0 || height <= 0 {
        return;
    }
    let inverse = 1.0 / (2 * r + 1) as f64;
    let reach = reaches(r);
    let (wide, high) = (width as usize, height as usize);
    let (src, dst) = (In(input), Out(out));
    // The columns' passes read the rows' that far above and below.
    let around = (high.div_ceil(SQUARE), reach.div_ceil(SQUARE));
    const ROWS: usize = 4;
    const STEP: usize = SQUARE / ROWS;
    share(rows, around.0 as i32, &|begin, end| {
        LINES.with(|lines| {
            let lines = &mut *lines.borrow_mut();
            let line = wide * 4;
            lines.0.resize(line * ROWS, 0.0);
            lines.1.resize(line * ROWS, 0.0);
            let mut on = vec![0u8; wide.div_ceil(SQUARE)];
            for row in begin as usize..end as usize {
                on.fill(0);
                for near in row.saturating_sub(around.1)..(row + around.1 + 1).min(around.0) {
                    for (on, &wanted) in on.iter_mut().zip(wanted.row(near * SQUARE)) {
                        *on |= wanted;
                    }
                }
                let across = Squares::new(&on, on.len());
                wavy_lanes::at_best(#[inline(always)] || {
                    for (from, to) in across.runs(0, wide) {
                        let (lo, hi) = (from.saturating_sub(reach), (to + reach).min(wide));
                        let length = (hi - lo) as i32;
                        for step in 0..STEP {
                            let y = row * SQUARE + step * ROWS;
                            // SAFETY: rows of each picture, from pixel lo to before hi; the
                            // lines are this worker's.
                            unsafe {
                                let source = |k: usize| (src.at() as *const f32).offset((y + k) as isize * in_stride).add(lo * 4);
                                let dest = |k: usize| dst.at().offset((y + k) as isize * out_stride).add(from * 4);
                                if y + ROWS <= high {
                                    let a: [*mut f32; ROWS] = std::array::from_fn(|k| lines.0.as_mut_ptr().add(k * line));
                                    let b: [*mut f32; ROWS] = std::array::from_fn(|k| lines.1.as_mut_ptr().add(k * line));
                                    box_rows::<ROWS, false>(std::array::from_fn(source), a, length, r, inverse);
                                    box_rows::<ROWS, false>(a.map(|p| p as *const f32), b, length, r, inverse);
                                    box_rows::<ROWS, false>(b.map(|p| p as *const f32), a, length, r, inverse);
                                    for k in 0..ROWS {
                                        std::ptr::copy_nonoverlapping(a[k].add((from - lo) * 4), dest(k), (to - from) * 4);
                                    }
                                    continue;
                                }
                                for k in 0..high.saturating_sub(y) {
                                    let (a, b) = (lines.0.as_mut_ptr(), lines.1.as_mut_ptr());
                                    box_lines::<4, false>(source(k), 4, a, 4, length, r, inverse);
                                    box_lines::<4, false>(a, 4, b, 4, length, r, inverse);
                                    box_lines::<4, false>(b, 4, a, 4, length, r, inverse);
                                    std::ptr::copy_nonoverlapping(a.add((from - lo) * 4), dest(k), (to - from) * 4);
                                }
                            }
                        }
                    }
                });
            }
        })
    });
    // Down, a band of columns at a time as fused_down has them: two to a square.
    const BAND: usize = 8;
    share(each, wide.div_ceil(BAND) as i32, &|begin, end| {
        LINES.with(|lines| {
            let lines = &mut *lines.borrow_mut();
            for band in [&mut lines.0, &mut lines.1, &mut lines.2] {
                band.resize(BAND * high * 4, 0.0);
            }
            let mut on = vec![0u8; around.0];
            for band in begin as usize..end as usize {
                let x0 = band * BAND;
                let floats = BAND.min(wide - x0) * 4;
                for (row, on) in on.iter_mut().enumerate() {
                    *on = wanted.row(row * SQUARE)[x0 / SQUARE];
                }
                let down = Squares::new(&on, on.len());
                wavy_lanes::at_best(#[inline(always)] || {
                    let part = |(from, to): (usize, usize)| (from.saturating_sub(reach), (to + reach).min(high));
                    let columns = lines.2.as_mut_ptr();
                    // (All taken out before any is put back: one stretch may read what
                    // another writes.)
                    for run in down.runs(0, high) {
                        let (lo, hi) = part(run);
                        for y in lo..hi {
                            // SAFETY: the band's columns of a row; no other worker's.
                            unsafe { std::ptr::copy_nonoverlapping(dst.at().offset(y as isize * out_stride).add(x0 * 4), columns.add(y * BAND * 4), floats) };
                        }
                    }
                    for run in down.runs(0, high) {
                        let (lo, hi) = part(run);
                        let length = (hi - lo) as i32;
                        let (a, b) = (lines.0.as_mut_ptr(), lines.1.as_mut_ptr());
                        const WIDE: usize = BAND * 4;
                        // SAFETY: as above; the lines are this worker's.
                        unsafe {
                            let from = columns.add(lo * WIDE) as *const f32;
                            if floats == WIDE {
                                box_lines::<WIDE, false>(from, WIDE as isize, a, WIDE as isize, length, r, inverse);
                                box_lines::<WIDE, false>(a, WIDE as isize, b, WIDE as isize, length, r, inverse);
                                box_lines::<WIDE, false>(b, WIDE as isize, a, WIDE as isize, length, r, inverse);
                            } else {
                                for c in (0..floats).step_by(4) {
                                    box_lines::<4, false>(from.add(c), WIDE as isize, a.add(c), WIDE as isize, length, r, inverse);
                                    box_lines::<4, false>(a.add(c), WIDE as isize, b.add(c), WIDE as isize, length, r, inverse);
                                    box_lines::<4, false>(b.add(c), WIDE as isize, a.add(c), WIDE as isize, length, r, inverse);
                                }
                            }
                            for y in run.0..run.1 {
                                std::ptr::copy_nonoverlapping(a.add((y - lo) * WIDE), dst.at().offset(y as isize * out_stride).add(x0 * 4), floats);
                            }
                        }
                    }
                });
            }
        })
    });
}

/// The three box passes interleaved, across then down three times over, each
/// sweep from one picture into the other (precision.cpp's softenInterleaved,
/// for pictures too large for the fused sweep's lines): the result ends in
/// `a`, `b` the scratch picture of the same size; both `stride` floats a row.
///
/// # Safety
/// `a` and `b` hold the pictures, apart.
pub unsafe fn soften_interleaved(a: *mut f32, a_stride: isize, b: *mut f32, b_stride: isize, width: i32, height: i32, r: i32, rows: Parallel) {
    if width <= 0 || height <= 0 {
        return;
    }
    let inverse = 1.0 / (2 * r + 1) as f64;
    let (mut from, mut to) = ((Out(a), a_stride), (Out(b), b_stride));
    for _pass in 0..3 {
        for axis in 0..2 {
            let ((src, src_stride), (dst, dst_stride)) = ((In(from.0.at() as *const f32), from.1), to);
            if axis == 1 {
                // Down the columns, 32 at a time in each worker's share.
                share(rows, width, &|begin, end| {
                    let mut x0 = begin;
                    while x0 < end {
                        let channels = (32.min(end - x0) * 4) as usize;
                        let mut sum = [0f64; 128];
                        // SAFETY: the columns of this worker's share, every row.
                        unsafe {
                            let row = |y: i32| src.at().offset(y as isize * src_stride).add(x0 as usize * 4);
                            let mut y = 0;
                            while y <= r.min(height - 1) {
                                let p = row(y);
                                for c in 0..channels {
                                    sum[c] += *p.add(c) as f64;
                                }
                                y += 1;
                            }
                            for y in 0..height {
                                let d = dst.at().offset(y as isize * dst_stride).add(x0 as usize * 4);
                                for c in 0..channels {
                                    *d.add(c) = (sum[c] * inverse) as f32;
                                }
                                if y - r >= 0 {
                                    let p = row(y - r);
                                    for c in 0..channels {
                                        sum[c] -= *p.add(c) as f64;
                                    }
                                }
                                if y + r + 1 < height {
                                    let p = row(y + r + 1);
                                    for c in 0..channels {
                                        sum[c] += *p.add(c) as f64;
                                    }
                                }
                            }
                        }
                        x0 += 32;
                    }
                });
            } else {
                share(rows, height, &|begin, end| {
                    for line in begin..end {
                        // SAFETY: row `line` of each picture.
                        unsafe {
                            box_line(
                                src.at().offset(line as isize * src_stride),
                                4,
                                dst.at().offset(line as isize * dst_stride),
                                4,
                                width,
                                r,
                                inverse,
                            );
                        }
                    }
                });
            }
            std::mem::swap(&mut from, &mut to);
        }
    }
}

/// The picture `k` times smaller, each pixel the mean of the pixels it covers
/// (precision.cpp's boxDownsample): `src` is `sw` by `sh`, `out` `w` by `h`.
///
/// # Safety
/// Both hold their pictures.
#[allow(clippy::too_many_arguments)]
pub unsafe fn box_downsample(src: *const f32, src_stride: isize, sw: i32, sh: i32, out: *mut f32, out_stride: isize, w: i32, h: i32, rows: Parallel) {
    let (src, dst) = (In(src), Out(out));
    share(rows, h, &|begin, end| {
        for y in begin..end {
            // SAFETY: row y of the smaller picture, the rows it covers of the other.
            unsafe {
                let dest = dst.at().offset(y as isize * out_stride);
                let y0 = (y as i64 * sh as i64 / h as i64) as i32;
                let y1 = ((y + 1) as i64 * sh as i64 / h as i64) as i32;
                for x in 0..w {
                    let x0 = (x as i64 * sw as i64 / w as i64) as i32;
                    let x1 = ((x + 1) as i64 * sw as i64 / w as i64) as i32;
                    let mut sum = [0f64; 4];
                    for sy in y0..y1 {
                        let p = src.at().offset(sy as isize * src_stride);
                        for sx in x0..x1 {
                            for c in 0..4 {
                                sum[c] += *p.add(sx as usize * 4 + c) as f64;
                            }
                        }
                    }
                    let count = 1.max((y1 - y0) * (x1 - x0)) as f64;
                    for c in 0..4 {
                        *dest.add(x as usize * 4 + c) = (sum[c] / count) as f32;
                    }
                }
            }
        }
    });
}

/// The picture drawn up to `w` by `h` between its pixels (precision.cpp's
/// bilinearUpsample).
///
/// # Safety
/// Both hold their pictures; `src` at least one pixel.
#[allow(clippy::too_many_arguments)]
pub unsafe fn bilinear_upsample(src: *const f32, src_stride: isize, sw: i32, sh: i32, out: *mut f32, out_stride: isize, w: i32, h: i32, rows: Parallel) {
    let (src, dst) = (In(src), Out(out));
    let step_x = sw as f64 / w as f64;
    let step_y = sh as f64 / h as f64;
    // Where each column reads does not depend on the row: worked out once,
    // the same numbers.
    let columns: Vec<(usize, usize, f64)> = (0..w)
        .map(|x| {
            let fx = (x as f64 + 0.5) * step_x - 0.5;
            let x0 = clamp_i32(floor_int(fx), 0, sw - 1) as usize;
            let x1 = clamp_i32(floor_int(fx) + 1, 0, sw - 1) as usize;
            (x0, x1, clamp_f64(fx - fx.floor(), 0.0, 1.0))
        })
        .collect();
    let columns = &columns;
    share(rows, h, &|begin, end| {
        for y in begin..end {
            let fy = (y as f64 + 0.5) * step_y - 0.5;
            let y0 = clamp_i32(floor_int(fy), 0, sh - 1);
            let y1 = clamp_i32(floor_int(fy) + 1, 0, sh - 1);
            let ty = clamp_f64(fy - fy.floor(), 0.0, 1.0);
            // SAFETY: row y of the larger picture, rows y0 and y1 of the other.
            unsafe {
                let row_a = src.at().offset(y0 as isize * src_stride);
                let row_b = src.at().offset(y1 as isize * src_stride);
                let dest = dst.at().offset(y as isize * out_stride);
                for (x, &(x0, x1, tx)) in columns.iter().enumerate() {
                    for c in 0..4 {
                        let top = *row_a.add(x0 * 4 + c) as f64 * (1.0 - tx) + *row_a.add(x1 * 4 + c) as f64 * tx;
                        let bottom = *row_b.add(x0 * 4 + c) as f64 * (1.0 - tx) + *row_b.add(x1 * 4 + c) as f64 * tx;
                        *dest.add(x as usize * 4 + c) = (top * (1.0 - ty) + bottom * ty) as f32;
                    }
                }
            }
        }
    });
}

// ---- Linear light ------------------------------------------------------------------

fn encoded_to_linear(c: f32) -> f32 {
    let m = c.abs();
    // SAFETY: the C runtime's powf, as std::pow(float, float) calls it.
    let v = if m <= 0.04045f32 { m / 12.92f32 } else { unsafe { powf((m + 0.055f32) / 1.055f32, 2.4f32) } };
    if c < 0.0 {
        -v
    } else {
        v
    }
}

fn linear_to_encoded(c: f32) -> f32 {
    let m = c.abs();
    let v = if m <= 0.0031308f32 {
        m * 12.92f32
    } else {
        // SAFETY: as above.
        1.055f32 * unsafe { powf(m, 1.0f32 / 2.4f32) } - 0.055f32
    };
    if c < 0.0 {
        -v
    } else {
        v
    }
}

/// sRGB's curve looked up in 4,096 steps between black and white, and worked
/// out exactly past them (precision.cpp's Curve).
struct Curve {
    table: [f32; 4097],
    exact: fn(f32) -> f32,
}

impl Curve {
    fn new(exact: fn(f32) -> f32) -> Curve {
        let mut table = [0f32; 4097];
        for (i, t) in table.iter_mut().enumerate() {
            *t = exact(i as f32 / 4096.0f32);
        }
        Curve { table, exact }
    }

    #[inline(always)]
    fn at(&self, c: f32) -> f32 {
        if !(c >= 0.0) || c > 1.0 {
            return (self.exact)(c);
        }
        let at = c * 4096.0f32;
        // SAFETY: c is in 0..=1, so `at` is in 0..=4096: a whole number cut
        // toward nought as the C++'s int() cuts it (no saturating needed),
        // and with the step below it inside the table.
        unsafe {
            // An int, as the C++'s: from it to a float is one instruction,
            // from a usize several.
            let i = at.to_int_unchecked::<i32>().min(4095);
            let low = *self.table.get_unchecked(i as usize);
            low + (*self.table.get_unchecked(i as usize + 1) - low) * (at - i as f32)
        }
    }
}

fn linear_curve() -> &'static Curve {
    static CURVE: OnceLock<Curve> = OnceLock::new();
    CURVE.get_or_init(|| Curve::new(encoded_to_linear))
}

fn encoded_curve() -> &'static Curve {
    static CURVE: OnceLock<Curve> = OnceLock::new();
    CURVE.get_or_init(|| Curve::new(linear_to_encoded))
}

/// Premultiplied colour taken apart by its alpha, re-curved, and put back
/// (precision.cpp's recode): into linear light, or out of it.
///
/// # Safety
/// `pixels` holds the picture.
pub unsafe fn recode(pixels: *mut f32, stride: isize, width: i32, height: i32, to_linear: bool, rows: Parallel) {
    let curve = if to_linear { linear_curve() } else { encoded_curve() };
    let px = Out(pixels);
    share(rows, height, &|begin, end| {
        for y in begin..end {
            // SAFETY: row y, this worker's.
            unsafe {
                let mut p = px.at().offset(y as isize * stride);
                for _ in 0..width {
                    let a = *p.add(3);
                    if !(a <= 0.0) {
                        for c in 0..3 {
                            *p.add(c) = curve.at(*p.add(c) / a) * a;
                        }
                    }
                    p = p.add(4);
                }
            }
        }
    });
}

/// Out of linear light as light (precision.cpp's fromLinearLightAsLight):
/// over black the encoded light itself, its coverage encoded the same way.
///
/// # Safety
/// `pixels` holds the picture.
pub unsafe fn from_linear_as_light(pixels: *mut f32, stride: isize, width: i32, height: i32, rows: Parallel) {
    let curve = encoded_curve();
    let px = Out(pixels);
    share(rows, height, &|begin, end| {
        for y in begin..end {
            // SAFETY: row y, this worker's.
            unsafe {
                let mut p = px.at().offset(y as isize * stride);
                for _ in 0..width {
                    let a = *p.add(3);
                    if !(a <= 0.0) {
                        if a >= 1.0 {
                            for c in 0..3 {
                                *p.add(c) = curve.at(*p.add(c) / a) * a;
                            }
                        } else {
                            let coverage = curve.at(a);
                            for c in 0..3 {
                                // std::min as MSVC has it: the second when it is less.
                                let v = curve.at(*p.add(c));
                                *p.add(c) = if coverage < v { coverage } else { v };
                            }
                            *p.add(3) = coverage;
                        }
                    }
                    p = p.add(4);
                }
            }
        }
    });
}

// ---- Halos ---------------------------------------------------------------------------

/// A halo given one colour: its alpha, clamped, times the colour's
/// (renderHaloOnly's and haloBehind's tint). `color` is straight RGBA.
///
/// # Safety
/// `pixels` holds the picture.
pub unsafe fn tint(pixels: *mut f32, stride: isize, width: i32, height: i32, color: [f32; 4], rows: Parallel) {
    let px = Out(pixels);
    share(rows, height, &|begin, end| {
        for y in begin..end {
            // SAFETY: row y, this worker's.
            unsafe {
                let p = px.at().offset(y as isize * stride);
                for x in 0..width as usize {
                    let a = clamp_f32(*p.add(x * 4 + 3), 0.0, 1.0) * color[3];
                    *p.add(x * 4) = color[0] * a;
                    *p.add(x * 4 + 1) = color[1] * a;
                    *p.add(x * 4 + 2) = color[2] * a;
                    *p.add(x * 4 + 3) = a;
                }
            }
        }
    });
}

/// The halo laid behind the layer where it lies, the same size (haloBehind's
/// aligned way): tinted on the way when `color` is given (straight RGBA),
/// else its own colour.
///
/// # Safety
/// Both hold their pictures, `width` by `height`.
#[allow(clippy::too_many_arguments)]
pub unsafe fn halo_behind(layer: *mut f32, stride: isize, halo: *const f32, halo_stride: isize, width: i32, height: i32, color: Option<[f32; 4]>, rows: Parallel) {
    let (dst, src) = (Out(layer), In(halo));
    share(rows, height, &|begin, end| {
        for y in begin..end {
            // SAFETY: row y of each, this worker's.
            unsafe {
                let mut d = dst.at().offset(y as isize * stride);
                let mut s = src.at().offset(y as isize * halo_stride);
                // The choice made once a row, not once a pixel.
                match color {
                    Some([cr, cg, cb, ca]) => {
                        for _ in 0..width {
                            let clear = 1.0f32 - clamp_f32(*d.add(3), 0.0, 1.0);
                            let a = clamp_f32(*s.add(3), 0.0, 1.0) * ca * clear;
                            *d += cr * a;
                            *d.add(1) += cg * a;
                            *d.add(2) += cb * a;
                            *d.add(3) += a;
                            d = d.add(4);
                            s = s.add(4);
                        }
                    }
                    None => {
                        for _ in 0..width {
                            let clear = 1.0f32 - clamp_f32(*d.add(3), 0.0, 1.0);
                            for c in 0..4 {
                                *d.add(c) += *s.add(c) * clear;
                            }
                            d = d.add(4);
                            s = s.add(4);
                        }
                    }
                }
            }
        }
    });
}

/// haloBehind over a halo worked out smaller, read between its pixels as
/// bilinearUpsample draws it back up -- each value the same, rounded to float
/// where that rounds it -- rather than drawn back up into a picture of the
/// layer's size first: `small` is `sw` x `sh`, the layer `width` x `height`.
///
/// # Safety
/// `layer` holds `width` x `height` pixels at `stride` floats a row, `small`
/// its `sw` x `sh` at `small_stride`; neither is empty.
#[allow(clippy::too_many_arguments)]
pub unsafe fn halo_behind_upsampled(layer: *mut f32, stride: isize, width: i32, height: i32, small: *const f32, small_stride: isize, sw: i32, sh: i32, color: Option<[f32; 4]>, rows: Parallel) {
    let (dst, src) = (Out(layer), In(small));
    let step_x = sw as f64 / width as f64;
    let step_y = sh as f64 / height as f64;
    // As bilinear_upsample works them out.
    let columns: Vec<(usize, usize, f64)> = (0..width)
        .map(|x| {
            let fx = (x as f64 + 0.5) * step_x - 0.5;
            let x0 = clamp_i32(floor_int(fx), 0, sw - 1) as usize;
            let x1 = clamp_i32(floor_int(fx) + 1, 0, sw - 1) as usize;
            (x0, x1, clamp_f64(fx - fx.floor(), 0.0, 1.0))
        })
        .collect();
    let columns = &columns;
    share(rows, height, &|begin, end| {
        for y in begin..end {
            let fy = (y as f64 + 0.5) * step_y - 0.5;
            let y0 = clamp_i32(floor_int(fy), 0, sh - 1);
            let y1 = clamp_i32(floor_int(fy) + 1, 0, sh - 1);
            let ty = clamp_f64(fy - fy.floor(), 0.0, 1.0);
            // SAFETY: row y of the layer, rows y0 and y1 of the small halo.
            unsafe {
                let row_a = src.at().offset(y0 as isize * small_stride);
                let row_b = src.at().offset(y1 as isize * small_stride);
                let d = dst.at().offset(y as isize * stride);
                // The halo's value of channel c at a column, drawn back up.
                let up = |x0: usize, x1: usize, tx: f64, c: usize| -> f32 {
                    let top = *row_a.add(x0 * 4 + c) as f64 * (1.0 - tx) + *row_a.add(x1 * 4 + c) as f64 * tx;
                    let bottom = *row_b.add(x0 * 4 + c) as f64 * (1.0 - tx) + *row_b.add(x1 * 4 + c) as f64 * tx;
                    (top * (1.0 - ty) + bottom * ty) as f32
                };
                match color {
                    Some([cr, cg, cb, ca]) => {
                        for (x, &(x0, x1, tx)) in columns.iter().enumerate() {
                            let p = d.add(x * 4);
                            let clear = 1.0f32 - clamp_f32(*p.add(3), 0.0, 1.0);
                            let a = clamp_f32(up(x0, x1, tx, 3), 0.0, 1.0) * ca * clear;
                            *p += cr * a;
                            *p.add(1) += cg * a;
                            *p.add(2) += cb * a;
                            *p.add(3) += a;
                        }
                    }
                    None => {
                        for (x, &(x0, x1, tx)) in columns.iter().enumerate() {
                            let p = d.add(x * 4);
                            let clear = 1.0f32 - clamp_f32(*p.add(3), 0.0, 1.0);
                            for c in 0..4 {
                                *p.add(c) += up(x0, x1, tx, c) * clear;
                            }
                        }
                    }
                }
            }
        }
    });
}

/// Where a column of the layer samples a shifted halo.
struct Column {
    x0: usize,
    x1: usize,
    tx: f32,
    inside: bool,
}

/// One row of the layer over the halo's rows `row_a` and `row_b`.
///
/// # Safety
/// `p` is the layer's row, as wide as `columns`; the halo's rows hold every
/// pixel a column samples.
#[inline(always)]
unsafe fn lay_row<const SKIP_EMPTY: bool>(p: *mut f32, row_a: *const f32, row_b: *const f32, columns: &[Column], ty: f32) {
    for (x, column) in columns.iter().enumerate() {
        if !column.inside {
            continue;
        }
        let a0 = row_a.add(column.x0 * 4);
        let a1 = row_a.add(column.x1 * 4);
        let b0 = row_b.add(column.x0 * 4);
        let b1 = row_b.add(column.x1 * 4);
        if SKIP_EMPTY && *a0.add(3) == 0.0 && *a1.add(3) == 0.0 && *b0.add(3) == 0.0 && *b1.add(3) == 0.0 {
            continue;
        }
        let tx = column.tx;
        let mut behind = [0f32; 4];
        for c in 0..4 {
            let top = *a0.add(c) * (1.0 - tx) + *a1.add(c) * tx;
            let bottom = *b0.add(c) * (1.0 - tx) + *b1.add(c) * tx;
            behind[c] = top * (1.0 - ty) + bottom * ty;
        }
        let q = p.add(x * 4);
        let clear = 1.0f32 - clamp_f32(*q.add(3), 0.0, 1.0);
        for c in 0..4 {
            *q.add(c) += behind[c] * clear;
        }
    }
}

/// The halo (already in its colour) laid behind the layer, shifted by
/// `offset` and read between its pixels where its size is not the layer's
/// (haloBehind's other way). A tinted halo with four clear neighbours lays
/// nothing down (`skip_empty`).
///
/// # Safety
/// Both hold their pictures.
#[allow(clippy::too_many_arguments)]
pub unsafe fn halo_behind_shifted(
    layer: *mut f32,
    stride: isize,
    width: i32,
    height: i32,
    halo: *const f32,
    halo_stride: isize,
    hw: i32,
    hh: i32,
    offset_x: f64,
    offset_y: f64,
    skip_empty: bool,
    rows: Parallel,
) {
    let step_x = hw as f64 / width as f64;
    let step_y = hh as f64 / height as f64;
    // Where each column samples the halo, worked out once.
    let columns: Vec<Column> = (0..width)
        .map(|x| {
            let fx = (x as f64 - offset_x + 0.5) * step_x - 0.5;
            let inside = fx > -1.0 && fx < hw as f64;
            if !inside {
                return Column { x0: 0, x1: 0, tx: 0.0, inside };
            }
            Column {
                x0: clamp_i32(floor_int(fx), 0, hw - 1) as usize,
                x1: clamp_i32(floor_int(fx) + 1, 0, hw - 1) as usize,
                tx: clamp_f64(fx - fx.floor(), 0.0, 1.0) as f32,
                inside,
            }
        })
        .collect();
    let (dst, src) = (Out(layer), In(halo));
    let columns = &columns;
    share(rows, height, &|begin, end| {
        for y in begin..end {
            let fy = (y as f64 - offset_y + 0.5) * step_y - 0.5;
            if !(fy > -1.0 && fy < hh as f64) {
                continue;
            }
            let y0 = clamp_i32(floor_int(fy), 0, hh - 1);
            let y1 = clamp_i32(floor_int(fy) + 1, 0, hh - 1);
            let ty = clamp_f64(fy - fy.floor(), 0.0, 1.0) as f32;
            // SAFETY: row y of the layer, rows y0 and y1 of the halo.
            unsafe {
                let p = dst.at().offset(y as isize * stride);
                let row_a = src.at().offset(y0 as isize * halo_stride);
                let row_b = src.at().offset(y1 as isize * halo_stride);
                // Whether clear neighbours are passed over, chosen once a row.
                if skip_empty {
                    lay_row::<true>(p, row_a, row_b, columns, ty);
                } else {
                    lay_row::<false>(p, row_a, row_b, columns, ty);
                }
            }
        }
    });
}

// ---- For C++ ----------------------------------------------------------------------------

pub mod ffi {
    use super::*;
    use crate::tracker::RowsFn;
    use std::ffi::c_void;

    fn parallel(run: unsafe extern "C" fn(*mut c_void, i32, RowsFn, *mut c_void), host: *mut c_void) -> Parallel {
        Parallel { run, host }
    }

    type Run = unsafe extern "C" fn(*mut c_void, i32, RowsFn, *mut c_void);

    /// precision.cpp's softenFusedInto: `input` into `out` (strides in floats).
    #[no_mangle]
    pub unsafe extern "C" fn wavy_soften_fused(
        input: *const f32,
        in_stride: i64,
        width: i32,
        height: i32,
        r: i32,
        out: *mut f32,
        out_stride: i64,
        rows: Run,
        each: Run,
        host: *mut c_void,
    ) {
        soften_fused(input, in_stride as isize, width, height, r, out, out_stride as isize, parallel(rows, host), parallel(each, host));
    }

    /// precision.cpp's softenInterleaved: the result in `a`, `b` the scratch.
    #[no_mangle]
    pub unsafe extern "C" fn wavy_soften_interleaved(
        a: *mut f32,
        a_stride: i64,
        b: *mut f32,
        b_stride: i64,
        width: i32,
        height: i32,
        r: i32,
        rows: Run,
        host: *mut c_void,
    ) {
        soften_interleaved(a, a_stride as isize, b, b_stride as isize, width, height, r, parallel(rows, host));
    }

    #[no_mangle]
    pub unsafe extern "C" fn wavy_box_downsample(
        src: *const f32,
        src_stride: i64,
        sw: i32,
        sh: i32,
        out: *mut f32,
        out_stride: i64,
        w: i32,
        h: i32,
        rows: Run,
        host: *mut c_void,
    ) {
        box_downsample(src, src_stride as isize, sw, sh, out, out_stride as isize, w, h, parallel(rows, host));
    }

    #[no_mangle]
    pub unsafe extern "C" fn wavy_bilinear_upsample(
        src: *const f32,
        src_stride: i64,
        sw: i32,
        sh: i32,
        out: *mut f32,
        out_stride: i64,
        w: i32,
        h: i32,
        rows: Run,
        host: *mut c_void,
    ) {
        bilinear_upsample(src, src_stride as isize, sw, sh, out, out_stride as isize, w, h, parallel(rows, host));
    }

    /// Into linear light (`to_linear`), or out of it.
    #[no_mangle]
    pub unsafe extern "C" fn wavy_recode(pixels: *mut f32, stride: i64, width: i32, height: i32, to_linear: i32, rows: Run, host: *mut c_void) {
        recode(pixels, stride as isize, width, height, to_linear != 0, parallel(rows, host));
    }

    #[no_mangle]
    pub unsafe extern "C" fn wavy_from_linear_as_light(pixels: *mut f32, stride: i64, width: i32, height: i32, rows: Run, host: *mut c_void) {
        from_linear_as_light(pixels, stride as isize, width, height, parallel(rows, host));
    }

    /// `color`: straight RGBA, four floats.
    #[no_mangle]
    pub unsafe extern "C" fn wavy_halo_tint(pixels: *mut f32, stride: i64, width: i32, height: i32, color: *const f32, rows: Run, host: *mut c_void) {
        let c = std::slice::from_raw_parts(color, 4);
        tint(pixels, stride as isize, width, height, [c[0], c[1], c[2], c[3]], parallel(rows, host));
    }

    /// `color` null for the halo's own colour.
    #[no_mangle]
    pub unsafe extern "C" fn wavy_halo_behind(
        layer: *mut f32,
        stride: i64,
        halo: *const f32,
        halo_stride: i64,
        width: i32,
        height: i32,
        color: *const f32,
        rows: Run,
        host: *mut c_void,
    ) {
        let color = if color.is_null() {
            None
        } else {
            let c = std::slice::from_raw_parts(color, 4);
            Some([c[0], c[1], c[2], c[3]])
        };
        halo_behind(layer, stride as isize, halo, halo_stride as isize, width, height, color, parallel(rows, host));
    }

    #[no_mangle]
    pub unsafe extern "C" fn wavy_halo_behind_shifted(
        layer: *mut f32,
        stride: i64,
        width: i32,
        height: i32,
        halo: *const f32,
        halo_stride: i64,
        hw: i32,
        hh: i32,
        offset_x: f64,
        offset_y: f64,
        skip_empty: i32,
        rows: Run,
        host: *mut c_void,
    ) {
        halo_behind_shifted(
            layer,
            stride as isize,
            width,
            height,
            halo,
            halo_stride as isize,
            hw,
            hh,
            offset_x,
            offset_y,
            skip_empty != 0,
            parallel(rows, host),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pool::inline;
    use std::ptr::null_mut;

    fn here() -> Parallel {
        Parallel { run: inline, host: null_mut() }
    }

    #[test]
    fn fused_and_interleaved_blur_a_dot_alike_in_shape() {
        let (w, h) = (9, 7);
        let mut img = vec![0f32; w * h * 4];
        let at = (3 * w + 4) * 4;
        img[at..at + 4].copy_from_slice(&[1.0, 1.0, 1.0, 1.0]);
        let mut fused = vec![0f32; w * h * 4];
        unsafe { soften_fused(img.as_ptr(), (w * 4) as isize, w as i32, h as i32, 1, fused.as_mut_ptr(), (w * 4) as isize, here(), here()) };
        let mut a = img.clone();
        let mut b = vec![0f32; w * h * 4];
        unsafe { soften_interleaved(a.as_mut_ptr(), (w * 4) as isize, b.as_mut_ptr(), (w * 4) as isize, w as i32, h as i32, 1, here()) };
        let total_fused: f32 = fused.iter().step_by(4).sum();
        let total_inter: f32 = a.iter().step_by(4).sum();
        assert!((total_fused - 1.0).abs() < 1e-5 && (total_inter - 1.0).abs() < 1e-5, "{total_fused} {total_inter}");
    }

    /// Where only some of its squares are looked at, those come out as in all of it, and
    /// what lies further from them than the blur reaches is not looked at: no number there.
    #[test]
    fn blurred_where_it_is_seen() {
        for (w, h, r) in [(75usize, 66usize, 1), (131, 90, 4), (96, 64, 9), (40, 200, 21)] {
            let img: Vec<f32> = (0..w * h * 4).map(|i| ((i * 37 + i / 7) % 256) as f32 / 255.0).collect();
            let (across, down) = (w.div_ceil(SQUARE), h.div_ceil(SQUARE));
            let line = (w * 4) as isize;
            let mut whole = vec![0f32; w * h * 4];
            unsafe { soften_fused(img.as_ptr(), line, w as i32, h as i32, r, whole.as_mut_ptr(), line, here(), here()) };
            for turn in 0..8usize {
                let on: Vec<u8> = (0..across * down).map(|k| u8::from((k * k + turn * 5 + k / across) % (2 + turn) == 0)).collect();
                let wanted = Squares::new(&on, across);
                let near = |x: usize, y: usize| {
                    let far = reaches(r).div_ceil(SQUARE);
                    let of = |at: usize, count: usize| (at / SQUARE).saturating_sub(far)..=(at / SQUARE + far).min(count - 1);
                    of(y, down).any(|j| of(x, across).any(|i| on[j * across + i] != 0))
                };
                let some: Vec<f32> = img.iter().enumerate().map(|(k, &v)| if near(k / 4 % w, k / 4 / w) { v } else { f32::NAN }).collect();
                let mut out = vec![-7f32; w * h * 4];
                unsafe { soften_wanted(some.as_ptr(), line, w as i32, h as i32, r, out.as_mut_ptr(), line, wanted, here(), here()) };
                for y in 0..h {
                    for (from, to) in wanted.runs(y, w) {
                        let part = (y * w + from) * 4..(y * w + to) * 4;
                        assert!(out[part.clone()] == whole[part], "{w} x {h}, {r}, turn {turn}, row {y}");
                    }
                }
            }
        }
    }

    /// Blurred one way only, or with its outermost pixels carried on: each pass
    /// as worked out the plain way, and a flat picture stays flat to its edge.
    #[test]
    fn blurred_along_one_way_and_to_the_edge() {
        let (w, h) = (21usize, 13usize);
        let img: Vec<f32> = (0..w * h * 4).map(|i| ((i * 37 + i / 7) % 101) as f32 / 100.0).collect();
        let plain = |across: bool, down: bool, edges: bool, r: i32| -> Vec<f32> {
            let mut now: Vec<f64> = img.iter().map(|&v| f64::from(v)).collect();
            for (on, step, length, lines) in [(across, 1, w, h), (down, w, h, w)] {
                for _ in 0..if on { 3 } else { 0 } {
                    let from = now.clone();
                    for line in 0..lines {
                        let first = if step == 1 { line * w } else { line };
                        for n in 0..length {
                            for c in 0..4 {
                                let mut sum = 0.0;
                                for k in -r..=r {
                                    let at = n as i32 + k;
                                    if (0..length as i32).contains(&at) || edges {
                                        sum += from[(first + at.clamp(0, length as i32 - 1) as usize * step) * 4 + c];
                                    }
                                }
                                now[(first + n * step) * 4 + c] = sum / f64::from(2 * r + 1);
                            }
                        }
                    }
                }
            }
            now.into_iter().map(|v| v as f32).collect()
        };
        for r in [1, 3, 30] {
            for (across, down) in [(true, true), (true, false), (false, true)] {
                for edges in [false, true] {
                    let mut out = vec![0f32; img.len()];
                    let stride = (w * 4) as isize;
                    unsafe { soften_along(img.as_ptr(), stride, w as i32, h as i32, r, Way { across, down, edges }, out.as_mut_ptr(), stride, here(), here()) };
                    let want = plain(across, down, edges, r);
                    let worst = out.iter().zip(&want).map(|(a, b)| (a - b).abs()).fold(0f32, f32::max);
                    assert!(worst < 1e-5, "{across} {down} {edges} {r}: {worst}");
                }
            }
        }
        let flat = vec![0.5f32; img.len()];
        let mut out = vec![0f32; img.len()];
        unsafe { soften_along(flat.as_ptr(), (w * 4) as isize, w as i32, h as i32, 9, Way { across: true, down: true, edges: true }, out.as_mut_ptr(), (w * 4) as isize, here(), here()) };
        assert!(out.iter().all(|v| (v - 0.5).abs() < 1e-6));
    }

    /// soften_fused as it was: one row, then one column, at a time.
    unsafe fn fused_one_at_a_time(input: &[f32], w: i32, h: i32, r: i32) -> Vec<f32> {
        let inverse = 1.0 / (2 * r + 1) as f64;
        let mut out = vec![0f32; input.len()];
        let mut a = vec![0f32; (w.max(h) * 4) as usize];
        let mut b = a.clone();
        for y in 0..h {
            let row = (y * w * 4) as usize;
            box_line(input.as_ptr().add(row), 4, a.as_mut_ptr(), 4, w, r, inverse);
            box_line(a.as_ptr(), 4, b.as_mut_ptr(), 4, w, r, inverse);
            box_line(b.as_ptr(), 4, out.as_mut_ptr().add(row), 4, w, r, inverse);
        }
        let stride = (w * 4) as isize;
        for x in 0..w {
            let column = out.as_mut_ptr().add((x * 4) as usize);
            box_line(column, stride, a.as_mut_ptr(), 4, h, r, inverse);
            box_line(a.as_ptr(), 4, b.as_mut_ptr(), 4, h, r, inverse);
            box_line(b.as_ptr(), 4, column, stride, h, r, inverse);
        }
        out
    }

    /// Rows four at a time and columns eight at a time give the very numbers
    /// one row and one column at a time do, whatever the size and the radius.
    #[test]
    fn many_lines_at_once_are_each_line_alone() {
        let mut seed = 0x9e37_79b9_7f4a_7c15u64;
        let mut next = || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed >> 40) as f32 / (1u64 << 24) as f32 * 1.3 - 0.1
        };
        for (w, h) in [(37, 23), (64, 9), (8, 70), (1, 5), (13, 1), (16, 16), (21, 4), (3, 3)] {
            let input: Vec<f32> = (0..w * h * 4).map(|_| next()).collect();
            for r in [1, 3, 7, 40] {
                let mut out = vec![0f32; input.len()];
                // SAFETY: both w x h, four floats a pixel.
                let wide = unsafe {
                    soften_fused(input.as_ptr(), (w * 4) as isize, w, h, r, out.as_mut_ptr(), (w * 4) as isize, here(), here());
                    out
                };
                // SAFETY: as above.
                let alone = unsafe { fused_one_at_a_time(&input, w, h, r) };
                assert!(wide.iter().zip(&alone).all(|(a, b)| a.to_bits() == b.to_bits()), "{w} x {h}, radius {r}");
            }
        }
    }

    /// A halo read between the pixels of its smaller copy lays the very
    /// numbers behind the layer that one drawn back up first does.
    #[test]
    fn a_halo_read_from_its_small_copy_is_the_one_drawn_back_up() {
        let (sw, sh, w, h) = (13usize, 9usize, 61usize, 44usize);
        // Numbers of all sorts, the same every run.
        let mut seed = 0x2545_f491_4f6c_dd1du64;
        let mut next = || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed >> 40) as f32 / (1u64 << 24) as f32 * 1.4 - 0.2
        };
        let small: Vec<f32> = (0..sw * sh * 4).map(|_| next()).collect();
        let layer: Vec<f32> = (0..w * h * 4).map(|_| next()).collect();
        for color in [None, Some([0.25, 0.5, 0.75, 0.9])] {
            let mut up = vec![0f32; w * h * 4];
            let mut drawn_up = layer.clone();
            let mut read_between = layer.clone();
            // SAFETY: each buffer as large as the sizes given.
            unsafe {
                bilinear_upsample(small.as_ptr(), (sw * 4) as isize, sw as i32, sh as i32, up.as_mut_ptr(), (w * 4) as isize, w as i32, h as i32, here());
                halo_behind(drawn_up.as_mut_ptr(), (w * 4) as isize, up.as_ptr(), (w * 4) as isize, w as i32, h as i32, color, here());
                halo_behind_upsampled(read_between.as_mut_ptr(), (w * 4) as isize, w as i32, h as i32, small.as_ptr(), (sw * 4) as isize, sw as i32, sh as i32, color, here());
            }
            let same = drawn_up.iter().zip(&read_between).all(|(a, b)| a.to_bits() == b.to_bits());
            assert!(same, "tinted: {}", color.is_some());
        }
    }

    #[test]
    fn curves_round_trip_near_enough() {
        for i in 0..=100 {
            let c = i as f32 / 100.0;
            let back = encoded_curve().at(linear_curve().at(c));
            assert!((back - c).abs() < 2e-3, "{c} {back}");
        }
    }
}
