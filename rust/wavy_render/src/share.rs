//! Rows of a picture shared out over the workers as the Qt program's
//! renderParallel shares them: at least 32 rows to a part, and all on this
//! thread where there is too little work to be worth waking others -- a Main
//! of hundreds of small layers spent nine tenths of its processor time waking
//! workers for a few rows each.

use rayon::prelude::*;
use wavy_lanes::at_best;

use crate::{machine, reserve};

/// At least so many rows to a part (renderParallel's count / 32).
pub const ROWS: usize = 32;
/// Pixels below which this thread does it all.
pub const WORK: usize = 64 * 1024;

/// A worker's stack: a Main drawn from one is painted as deep as its groups go.
pub(crate) const STACK: usize = 8 << 20;

/// Starts the program's workers with the calling thread one of them: a frame
/// it draws then joins its own parallel parts instead of handing each to
/// another thread and sleeping until that one is done -- a Main of hundreds of
/// layers drew half again as slowly that way. Once, before anything is drawn.
/// (As many as there are fast cores: reserve.rs.)
pub fn start() {
    let _ = rayon::ThreadPoolBuilder::new().num_threads(machine::fast()).use_current_thread().stack_size(STACK).build_global();
    reserve::stands_behind();
}

/// The same for another thread that draws frames: workers of its own, `share`
/// of the processor (one, all of it), to be held for as long as that thread
/// lives (None where it is already one).
#[must_use]
pub fn join_workers(share: f64) -> Option<rayon::ThreadPool> {
    workers(share, false)
}

/// The same, the thread and its workers behind the frame on screen: for what is
/// drawn ahead of it or beside it (main.cpp puts those below normal priority).
#[must_use]
pub fn join_workers_behind(share: f64) -> Option<rayon::ThreadPool> {
    crate::priority::lower();
    workers(share, true)
}

fn workers(share: f64, behind: bool) -> Option<rayon::ThreadPool> {
    if rayon::current_thread_index().is_some() {
        return None;
    }
    // (For a frame that is waited for as many as there are fast cores: reserve.rs.)
    let waited_for = !behind && share >= 1.0;
    let all = if waited_for { machine::fast() } else { machine::cores() };
    let threads = ((all as f64 * share).round() as usize).max(1);
    let mut builder = rayon::ThreadPoolBuilder::new().num_threads(threads).use_current_thread().stack_size(STACK);
    if behind {
        builder = builder.start_handler(|_| crate::priority::lower());
    }
    let pool = builder.build().ok();
    if waited_for && pool.is_some() {
        reserve::stands_behind();
    }
    pool
}

/// Rows from which a job is shared in finer parts, four to a worker.
pub const BIG: usize = 256;

/// The machine's processors. Work is cut by these, not by the workers at
/// hand, so that a frame comes out the same drawn on one thread (a frame
/// ahead, a frame of an export) as on all of them: a sum carried down rows
/// can differ a hair with the cut. (An outline and its colours do not:
/// crossings.rs.)
pub fn processors() -> usize {
    machine::cores()
}

/// How many parts `count` rows (or items) are shared into: at least 32 to a
/// part, as renderParallel has it; a job over a big picture in four parts a
/// processor, 8 rows at least, so that where a processor has fast cores and
/// slow ones the fast do not stand waiting for the slow to finish.
pub fn row_parts(count: usize) -> usize {
    let threads = processors();
    if count >= BIG && threads > 1 {
        (count / 8).min(threads * 4)
    } else {
        (count / ROWS).clamp(1, threads)
    }
}

/// How many parts `rows` rows of `width` pixels are shared into.
pub fn parts(rows: usize, width: usize) -> usize {
    if rows.saturating_mul(width) < WORK {
        return 1;
    }
    row_parts(rows)
}

/// Values cut into parts of so many, each part to one thread only.
struct Parts<T> {
    values: *mut T,
    count: usize,
    each: usize,
}

// SAFETY: a part's values are only reached through `of`, by whoever has that part.
unsafe impl<T: Send> Sync for Parts<T> {}

impl<T> Parts<T> {
    fn new(values: &mut [T], each: usize) -> Parts<T> {
        Parts { values: values.as_mut_ptr(), count: values.len(), each }
    }

    /// How many there are, the last one maybe shorter.
    fn many(&self) -> usize {
        self.count.div_ceil(self.each)
    }

    /// # Safety
    /// Part `k` is there, and nobody else has it.
    #[allow(clippy::mut_from_ref)]
    unsafe fn of(&self, k: usize) -> &mut [T] {
        let from = k * self.each;
        std::slice::from_raw_parts_mut(self.values.add(from), self.each.min(self.count - from))
    }
}

/// `f(k, part)` over `data` cut into parts of so many values each, the last maybe of fewer.
pub(crate) fn chunks<T: Send>(data: &mut [T], each: usize, f: impl Fn(usize, &mut [T]) + Sync) {
    chunks_with(data, each, || (), |(), k, part| f(k, part));
}

/// The same, whoever is at it with something of its own, made once by `begin`.
pub(crate) fn chunks_with<T: Send, W>(data: &mut [T], each: usize, begin: impl Fn() -> W + Sync, f: impl Fn(&mut W, usize, &mut [T]) + Sync) {
    let data = Parts::new(data, each.max(1));
    // SAFETY: each part is had once.
    reserve::each_with(data.many(), begin, |own, k| f(own, k, unsafe { data.of(k) }));
}

/// The same over two of them together.
pub(crate) fn chunks2_with<T: Send, U: Send, W>(a: &mut [T], each_a: usize, b: &mut [U], each_b: usize, begin: impl Fn() -> W + Sync, f: impl Fn(&mut W, usize, &mut [T], &mut [U]) + Sync) {
    let (a, b) = (Parts::new(a, each_a.max(1)), Parts::new(b, each_b.max(1)));
    // SAFETY: each part is had once.
    reserve::each_with(a.many().min(b.many()), begin, |own, k| f(own, k, unsafe { a.of(k) }, unsafe { b.of(k) }));
}

/// `f(y, row)` for each row of `data`, `row` values each and `width` pixels of work.
pub(crate) fn each_row<T: Send>(data: &mut [T], row: usize, width: usize, f: impl Fn(usize, &mut [T]) + Sync) {
    let row = row.max(1);
    rows(data, row, width, |first, part| part.chunks_mut(row).enumerate().for_each(|(k, line)| f(first + k, line)));
}

/// What `f` makes of each of `things`, in their order: for things that take a while each.
pub(crate) fn mapped<T: Sync, R: Send>(things: &[T], f: impl Fn(&T) -> R + Sync) -> Vec<R> {
    let mut made: Vec<Option<R>> = Vec::new();
    made.resize_with(things.len(), || None);
    chunks(&mut made, 1, |k, made| made[0] = Some(f(&things[k])));
    made.into_iter().flatten().collect()
}

/// `f(first_row, rows)` over the rows of `data`, `row` values each, `width`
/// pixels of work in each: in one piece, or in parts on the workers.
pub fn rows<T: Send>(data: &mut [T], row: usize, width: usize, f: impl Fn(usize, &mut [T]) + Sync) {
    let row = row.max(1);
    let count = data.len() / row;
    let parts = parts(count, width);
    // (One place that calls `f`: so it is put in place there, and made `at_best`.)
    let f = |first: usize, part: &mut [T]| at_best(#[inline(always)] || f(first, part));
    if parts <= 1 {
        f(0, data);
        return;
    }
    let per = count.div_ceil(parts);
    let data = Parts::new(data, per * row);
    // SAFETY: each part is had once.
    reserve::each(data.many(), |k| f(k * per, unsafe { data.of(k) }));
}

/// The same over the rows of two pictures together.
pub fn rows2<T: Send, U: Send>(a: &mut [T], row_a: usize, b: &mut [U], row_b: usize, width: usize, f: impl Fn(usize, &mut [T], &mut [U]) + Sync) {
    let (row_a, row_b) = (row_a.max(1), row_b.max(1));
    let count = (a.len() / row_a).min(b.len() / row_b);
    let parts = parts(count, width);
    let f = |first: usize, a: &mut [T], b: &mut [U]| at_best(#[inline(always)] || f(first, a, b));
    if parts <= 1 {
        f(0, a, b);
        return;
    }
    let per = count.div_ceil(parts);
    let (a, b) = (Parts::new(a, per * row_a), Parts::new(b, per * row_b));
    // SAFETY: each part is had once.
    reserve::each(a.many().min(b.many()), |k| f(k * per, unsafe { a.of(k) }, unsafe { b.of(k) }));
}

/// The same, the second only read.
pub fn rows_read<T: Send, U: Sync>(a: &mut [T], row_a: usize, b: &[U], row_b: usize, width: usize, f: impl Fn(usize, &mut [T], &[U]) + Sync) {
    let (row_a, row_b) = (row_a.max(1), row_b.max(1));
    let count = (a.len() / row_a).min(b.len() / row_b);
    let parts = parts(count, width);
    let f = |first: usize, a: &mut [T], b: &[U]| at_best(#[inline(always)] || f(first, a, b));
    if parts <= 1 {
        f(0, a, b);
        return;
    }
    let per = count.div_ceil(parts);
    let (a, read) = (Parts::new(a, per * row_a), per * row_b);
    reserve::each(a.many().min(b.len().div_ceil(read)), |k| {
        // SAFETY: each part is had once.
        f(k * per, unsafe { a.of(k) }, &b[k * read..((k + 1) * read).min(b.len())]);
    });
}

/// `look(first, rows)` over a picture's rows, the answers joined by `join`: in one
/// piece, or in parts on the workers.
pub fn fold_rows<T: Sync, R: Send>(data: &[T], row: usize, width: usize, look: impl Fn(usize, &[T]) -> Option<R> + Sync, join: impl Fn(R, R) -> R + Sync) -> Option<R> {
    let row = row.max(1);
    let count = data.len() / row;
    let parts = parts(count, width);
    let one = |first: usize, rows: &[T]| at_best(#[inline(always)] || look(first, rows));
    if parts <= 1 {
        return one(0, &data[..count * row]);
    }
    let per = count.div_ceil(parts);
    data[..count * row].par_chunks(per * row).enumerate().filter_map(|(k, rows)| one(k * per, rows)).reduce_with(&join)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn small_work_stays_on_one_thread() {
        assert_eq!(parts(20, 20), 1);
        assert_eq!(parts(1000, 40), 1);
        assert!(parts(1080, 1920) >= 1 && parts(1080, 1920) <= 1080 / 8);
        assert!(row_parts(63) == 1 && row_parts(200) <= 200 / ROWS);
    }

    #[test]
    fn every_row_once() {
        let mut data = vec![0u32; 1920 * 300];
        rows(&mut data, 1920, 1920, |first, chunk| {
            for (k, row) in chunk.chunks_exact_mut(1920).enumerate() {
                for v in row {
                    *v += (first + k) as u32 + 1;
                }
            }
        });
        assert!(data.chunks_exact(1920).enumerate().all(|(y, r)| r.iter().all(|&v| v == y as u32 + 1)));
        let look = |first: usize, rows: &[u32]| {
            let over = |k: &usize| rows[k * 1920] > 100;
            let count = rows.len() / 1920;
            Some((first + (0..count).find(over)?, first + (0..count).rfind(over)?))
        };
        let found = fold_rows(&data, 1920, 1920, look, |a, b| (a.0.min(b.0), a.1.max(b.1)));
        assert_eq!(found, Some((100, 299)));
    }
}
