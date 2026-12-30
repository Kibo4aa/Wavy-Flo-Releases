//! Slow cores beside fast ones.
//!
//! A Mac, a tablet, a phone and many a laptop have cores of two kinds, some of them fast
//! and the rest slow: on an M4 four, and six a quarter as fast. A frame is put together in a
//! hundred small pieces of work and more, each cut into parts, and each waited for until
//! the last of its parts is done. Handed to both kinds alike the slow ones held up nearly
//! every one of them: of 18 ms a frame took, 8 went by waiting, and the four fast cores
//! by themselves were done with it sooner than all ten.
//!
//! So those who share a frame that is waited for are as many as there are fast cores. The
//! slow ones are the reserve. It is called to a piece of work once its first parts have told
//! that it is a large one, and takes its parts from the end, the workers theirs from the
//! front; and one of it takes a part only while so many are left that it will be done
//! with it before the fast ones are with all the others. How much slower it is, is seen.
//!
//! Where all cores are alike there is no reserve: the workers take the parts one after
//! another, whoever is free the next.

use std::any::Any;
use std::cell::Cell;
use std::panic::{catch_unwind, resume_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Condvar, Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use rayon::prelude::*;

use crate::{machine, priority, share};

/// So long what is left has to take the fast ones for the reserve to be called: it takes a
/// good part of that to come.
const WORTH: Duration = Duration::from_micros(250);
/// How long it looks out for more, done with something, before it sleeps.
const LOOKS_OUT: Duration = Duration::from_micros(80);
/// How many sixteenths of a fast core's time a slow one is taken to need, until it is seen.
const SLOWER: u32 = 56;

thread_local! {
    /// Whether this thread's workers are the fast cores alone, the reserve behind them.
    static CALLS: Cell<bool> = const { Cell::new(false) };
}

/// The calling thread has joined workers as many as there are fast cores: to what it shares
/// with them the reserve may be called.
pub(crate) fn stands_behind() {
    CALLS.with(|calls| calls.set(machine::fast() < machine::cores()));
}

/// `part(k)` for each k of `parts`, on the workers and, where that is worth it, the
/// reserve. Done with all of them when it returns.
pub(crate) fn each(parts: usize, part: impl Fn(usize) + Sync) {
    each_with(parts, || (), |(), k| part(k));
}

/// The same, whoever is at it with something of its own, made once by `begin`: a place to
/// work in.
pub(crate) fn each_with<W>(parts: usize, begin: impl Fn() -> W + Sync, part: impl Fn(&mut W, usize) + Sync) {
    by_all(parts, false, &|next| {
        let mut own = None;
        while let Some(k) = next() {
            part(own.get_or_insert_with(&begin), k);
        }
    });
}

/// Whoever comes to a piece of work: does the parts it is told, one after another, until
/// there are none (or it is not to go on).
pub(crate) type Visit<'a> = dyn Fn(&mut dyn FnMut() -> Option<usize>) + Sync + 'a;

/// So many parts done by all who come, each of them one call of `visit`. `long`: each part
/// is known to take a while, and the reserve is not to wait for the first of them to tell.
pub(crate) fn by_all(parts: usize, long: bool, visit: &Visit) {
    let workers = rayon::current_num_threads().min(parts);
    if workers < 2 {
        let mut all = 0..parts;
        visit(&mut || all.next());
    } else if CALLS.with(Cell::get) && !priority::lowered() {
        static THERE: OnceLock<&'static Reserve> = OnceLock::new();
        let reserve = THERE.get_or_init(|| Reserve::of(machine::fast(), machine::cores() - machine::fast()));
        reserve.each(parts, long, visit);
    } else {
        let work = Work::of(parts, visit);
        (0..workers).into_par_iter().with_max_len(1).for_each(|_| visit(&mut || work.first()));
    }
}

/// A piece of work some workers are at.
struct Work<'a> {
    visit: &'a Visit<'a>,
    /// The parts nobody has taken: the first of them, and in the upper half their end.
    rest: AtomicU64,
    /// How many the workers have done, the reserve's not counted, and since when.
    done: AtomicUsize,
    began: Instant,
    called: AtomicBool,
    /// How many of the reserve are at it.
    inside: AtomicUsize,
    broken: Mutex<Option<Box<dyn Any + Send>>>,
}

/// The first of the parts left, and their end.
fn ends(rest: u64) -> (u32, u32) {
    (rest as u32, (rest >> 32) as u32)
}

impl Work<'_> {
    fn of<'a>(parts: usize, visit: &'a Visit<'a>) -> Work<'a> {
        let parts = u32::try_from(parts).expect("no job has as many parts");
        Work {
            visit,
            rest: AtomicU64::new(u64::from(parts) << 32),
            done: AtomicUsize::new(0),
            began: Instant::now(),
            called: AtomicBool::new(false),
            inside: AtomicUsize::new(0),
            broken: Mutex::new(None),
        }
    }

    /// The first part left, for who asks.
    fn first(&self) -> Option<usize> {
        // (Asked once too often by each worker, no more: it never comes near the upper half.)
        let (first, end) = ends(self.rest.fetch_add(1, Ordering::Relaxed));
        (first < end).then_some(first as usize)
    }

    /// The last one.
    fn last(&self) -> Option<usize> {
        let mut rest = self.rest.load(Ordering::Relaxed);
        loop {
            let (first, end) = ends(rest);
            if first >= end {
                return None;
            }
            match self.rest.compare_exchange_weak(rest, rest - (1 << 32), Ordering::Relaxed, Ordering::Relaxed) {
                Ok(_) => return Some(end as usize - 1),
                Err(now) => rest = now,
            }
        }
    }

    fn left(&self) -> usize {
        let (first, end) = ends(self.rest.load(Ordering::Relaxed));
        end.saturating_sub(first) as usize
    }
}

/// What is posted for the reserve to come to.
struct Post {
    work: Option<At>,
    /// How many were posted so far.
    number: u64,
}

#[derive(Clone, Copy, PartialEq)]
struct At(*const Work<'static>);
// SAFETY: only followed by who has entered it (`Reserve::stand`), which its owner waits for.
unsafe impl Send for At {}

struct Reserve {
    fast: usize,
    post: Mutex<Post>,
    bell: Condvar,
    /// `Post::number`, to be looked at without the lock.
    posted: AtomicU64,
    /// How many sixteenths of a fast one's time a part takes one of them.
    slower: AtomicU32,
}

impl Reserve {
    /// `slow` threads behind `fast` workers, for as long as the program runs.
    fn of(fast: usize, slow: usize) -> &'static Reserve {
        let reserve: &'static Reserve = Box::leak(Box::new(Reserve {
            fast: fast.max(1),
            post: Mutex::new(Post { work: None, number: 0 }),
            bell: Condvar::new(),
            posted: AtomicU64::new(0),
            slower: AtomicU32::new(SLOWER),
        }));
        for k in 0..slow {
            // (Fewer of them, where one cannot be had.)
            let _ = std::thread::Builder::new().name(format!("reserve {}", k + 1)).stack_size(share::STACK).spawn(move || reserve.stand());
        }
        reserve
    }

    fn each(&'static self, parts: usize, long: bool, visit: &Visit) {
        let work = Work::of(parts, visit);
        // (Too few parts for one of them to be a slow core's: it is not asked about again.)
        let few = !self.leaves_room(parts);
        if long && !few {
            work.called.store(true, Ordering::Relaxed);
            self.call(&work);
        }
        let done = catch_unwind(AssertUnwindSafe(|| {
            (0..self.fast.min(parts)).into_par_iter().with_max_len(1).for_each(|_| {
                let mut had = false;
                visit(&mut || {
                    if had && !few {
                        self.one_done(&work);
                    }
                    had = true;
                    work.first()
                });
            });
        }));
        // (Whatever came of it: they are still at what lies here.)
        self.leave(&work);
        if let Err(why) = done {
            resume_unwind(why);
        }
        let broken = work.broken.lock().unwrap_or_else(PoisonError::into_inner).take();
        if let Some(why) = broken {
            resume_unwind(why);
        }
    }

    /// Whether, of so many parts left, one is done by a slow core by the time the others are
    /// by the fast ones.
    fn leaves_room(&self, left: usize) -> bool {
        left * 16 >= self.fast * self.slower.load(Ordering::Relaxed) as usize
    }

    /// A worker is done with a part: what they took so far tells what the rest will.
    fn one_done(&self, work: &Work) {
        let done = work.done.fetch_add(1, Ordering::Relaxed) + 1;
        // (Asked a few times only: a small one is over before it is told.)
        if !done.is_power_of_two() || work.called.load(Ordering::Relaxed) {
            return;
        }
        let left = work.left();
        if self.leaves_room(left) && work.began.elapsed() * left as u32 >= WORTH * done.max(self.fast) as u32 && !work.called.swap(true, Ordering::Relaxed) {
            self.call(work);
        }
    }

    fn call(&self, work: &Work) {
        let mut post = self.post.lock().unwrap_or_else(PoisonError::into_inner);
        // (At another's: this one goes without.)
        if post.work.is_none() {
            post.work = Some(At(std::ptr::from_ref(work).cast()));
            post.number += 1;
            self.posted.store(post.number, Ordering::Release);
            drop(post);
            self.bell.notify_all();
        }
    }

    /// The workers are done: nobody comes to it any more, and who is at it is waited for.
    fn leave(&self, work: &Work) {
        if !work.called.load(Ordering::Relaxed) {
            return;
        }
        {
            let mut post = self.post.lock().unwrap_or_else(PoisonError::into_inner);
            if post.work == Some(At(std::ptr::from_ref(work).cast())) {
                post.work = None;
            }
        }
        let mut looked = 0u32;
        while work.inside.load(Ordering::Acquire) > 0 {
            looked += 1;
            if looked < 2000 {
                std::hint::spin_loop();
            } else {
                std::thread::yield_now();
            }
        }
    }

    /// One of the reserve: waits to be called, and helps.
    fn stand(&'static self) {
        // What it does, it does by itself.
        let _alone = share::join_workers(0.0);
        let mut seen = 0;
        loop {
            let since = Instant::now();
            while self.posted.load(Ordering::Acquire) == seen && since.elapsed() < LOOKS_OUT {
                std::hint::spin_loop();
            }
            let at = {
                let mut post = self.post.lock().unwrap_or_else(PoisonError::into_inner);
                while post.number == seen {
                    post = self.bell.wait(post).unwrap_or_else(PoisonError::into_inner);
                }
                seen = post.number;
                // SAFETY: still posted, so its owner has not left it; and does not before
                // `inside` is back at nought.
                post.work.inspect(|at| _ = unsafe { &*at.0 }.inside.fetch_add(1, Ordering::Relaxed))
            };
            if let Some(at) = at {
                // SAFETY: entered above.
                let work = unsafe { &*at.0 };
                self.help(work);
                // (The last it does with it: what it wrote is there for who waits.)
                work.inside.fetch_sub(1, Ordering::Release);
            }
        }
    }

    /// Parts of it taken from the end, as long as there is room for them.
    fn help(&self, work: &Work) {
        let mut since: Option<Instant> = None;
        let mut next = || {
            if let Some(began) = since {
                self.note(work, began.elapsed());
            }
            let k = if self.leaves_room(work.left()) { work.last() } else { None };
            since = k.map(|_| Instant::now());
            k
        };
        if let Err(why) = catch_unwind(AssertUnwindSafe(|| (work.visit)(&mut next))) {
            *work.broken.lock().unwrap_or_else(PoisonError::into_inner) = Some(why);
        }
    }

    /// One of them took so long for a part.
    fn note(&self, work: &Work, took: Duration) {
        let done = work.done.load(Ordering::Relaxed);
        if done > 0 {
            let fast = work.began.elapsed().as_nanos() as f64 * self.fast as f64 / done as f64;
            let slower = (16.0 * took.as_nanos() as f64 / fast.max(1.0)).clamp(16.0, 128.0) as u32;
            self.slower.store((7 * self.slower.load(Ordering::Relaxed) + slower + 4) / 8, Ordering::Relaxed);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn helps() -> bool {
        std::thread::current().name().is_some_and(|name| name.starts_with("reserve"))
    }

    /// Each part is done once, whoever does it, and all of them when it is told so: of
    /// small pieces of work and large ones, one after another and from several threads at once.
    #[test]
    fn each_part_once() {
        let pool = || rayon::ThreadPoolBuilder::new().num_threads(3).build().expect("threads");
        let reserve = Reserve::of(3, 4);
        let helped = AtomicUsize::new(0);
        let went = |seed: u32| {
            let mut state = seed;
            let mut any = |most: u32| {
                state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                (state >> 8) % most
            };
            for round in 0..if cfg!(debug_assertions) { 120 } else { 500 } {
                let parts = any(90) as usize;
                // (Some of no size, some of a millisecond and more.)
                let long = Duration::from_nanos([0, 300, 5_000, 40_000][any(4) as usize]);
                let mut done = vec![0u32; parts];
                let at = done.as_mut_ptr() as usize;
                reserve.each(parts, false, &|next| {
                    while let Some(k) = next() {
                        let began = Instant::now();
                        while began.elapsed() < long {
                            std::hint::spin_loop();
                        }
                        helped.fetch_add(usize::from(helps()), Ordering::Relaxed);
                        // SAFETY: part k's own, of as many as there are.
                        unsafe { *(at as *mut u32).add(k) += 1 + k as u32 };
                    }
                });
                assert!(done.iter().enumerate().all(|(k, &v)| v == k as u32 + 1), "round {round}: {done:?}");
            }
        };
        std::thread::scope(|scope| {
            for seed in 1..4 {
                scope.spawn(move || pool().install(|| went(seed)));
            }
        });
        assert!(helped.load(Ordering::Relaxed) > 0, "the reserve never came");
    }

    /// A part that breaks breaks the whole, once nobody is at it any more; and the next goes on.
    #[test]
    fn a_part_that_breaks_is_told() {
        let pool = rayon::ThreadPoolBuilder::new().num_threads(2).build().expect("threads");
        let reserve = Reserve::of(2, 3);
        for which in [0, 7, 39] {
            let at_it = AtomicUsize::new(0);
            let broke = pool.install(|| {
                catch_unwind(AssertUnwindSafe(|| {
                    reserve.each(40, false, &|next| {
                        while let Some(k) = next() {
                            at_it.fetch_add(1, Ordering::SeqCst);
                            std::thread::sleep(Duration::from_micros(100));
                            at_it.fetch_sub(1, Ordering::SeqCst);
                            assert!(k != which, "this one breaks");
                        }
                    });
                }))
            });
            assert!(broke.is_err() && at_it.load(Ordering::SeqCst) == 0, "part {which}");
            let sum = AtomicUsize::new(0);
            let add = |next: &mut dyn FnMut() -> Option<usize>| {
                while let Some(k) = next() {
                    sum.fetch_add(k, Ordering::Relaxed);
                }
            };
            pool.install(|| reserve.each(40, true, &add));
            assert_eq!(sum.load(Ordering::Relaxed), 780);
        }
    }

    /// Whoever comes makes its own place to work in once, and none where there is nothing to do.
    #[test]
    fn a_place_to_work_in_is_made_once() {
        for threads in [1, 3] {
            let pool = rayon::ThreadPoolBuilder::new().num_threads(threads).build().expect("threads");
            for parts in [0, 1, 2, 57] {
                let (begun, sum) = (AtomicUsize::new(0), AtomicUsize::new(0));
                pool.install(|| {
                    each_with(
                        parts,
                        || _ = begun.fetch_add(1, Ordering::Relaxed),
                        |(), k| _ = sum.fetch_add(k + 1, Ordering::Relaxed),
                    )
                });
                assert_eq!(sum.into_inner(), parts * (parts + 1) / 2);
                assert!(begun.into_inner() <= threads.min(parts));
            }
        }
    }

    /// It takes no part that would be waited for, and none twice.
    #[test]
    fn it_leaves_the_last_parts() {
        let reserve = Reserve::of(4, 0);
        assert!(reserve.leaves_room(40) && !reserve.leaves_room(13) && reserve.leaves_room(14));
        reserve.slower.store(32, Ordering::Relaxed);
        assert!(reserve.leaves_room(8) && !reserve.leaves_room(7));
        let nothing: &Visit = &|_| ();
        let work = Work::of(3, nothing);
        assert_eq!((work.first(), work.last(), work.left()), (Some(0), Some(2), 1));
        assert_eq!((work.last(), work.first(), work.last(), work.first(), work.left()), (Some(1), None, None, None, 0));
    }
}
