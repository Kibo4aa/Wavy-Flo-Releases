//! Work shared out over the host's workers (Wavy-Flo's render pool), for the
//! parts that read and write pictures the host owns: a job's rows go out
//! through the host's parallel-for, and the pointers the workers read and
//! write through are marked as safe to share -- each worker its own elements.

use crate::tracker::{Parallel, RowsFn};
use std::ffi::c_void;

/// A pointer the workers write through, each its own elements.
#[derive(Clone, Copy)]
pub(crate) struct Out<T>(pub(crate) *mut T);
// SAFETY: every worker writes elements no other worker touches.
unsafe impl<T> Send for Out<T> {}
unsafe impl<T> Sync for Out<T> {}
impl<T> Out<T> {
    /// The pointer (a method, so a closure takes the whole wrapper).
    pub(crate) fn at(self) -> *mut T {
        self.0
    }
}

/// A pointer the workers read through.
#[derive(Clone, Copy)]
pub(crate) struct In<T>(pub(crate) *const T);
// SAFETY: read only, while the call lasts.
unsafe impl<T> Send for In<T> {}
unsafe impl<T> Sync for In<T> {}
impl<T> In<T> {
    pub(crate) fn at(self) -> *const T {
        self.0
    }
}

unsafe extern "C" fn job_rows<F: Fn(i32, i32) + Sync>(work: *mut c_void, begin: i32, end: i32) {
    // SAFETY: the `work` `share` handed the host, alive until it returns.
    let work = unsafe { &*(work as *const F) };
    wavy_lanes::at_best(#[inline(always)] || work(begin, end));
}

/// `work(begin, end)` over 0..count on the host's workers; returns when all
/// of it has run. (Made `at_best`: what it does to the pixels of a row is too, as
/// far as it is put in place there.)
pub(crate) fn share<F: Fn(i32, i32) + Sync>(parallel: Parallel, count: i32, work: &F) {
    if count <= 0 {
        return;
    }
    let rows: RowsFn = job_rows::<F>;
    // SAFETY: the host's parallel-for, with its own `host` and our job.
    unsafe { (parallel.run)(parallel.host, count, rows, work as *const F as *mut c_void) };
}

/// A parallel-for that runs everything on the caller's thread: for tests.
#[cfg(test)]
pub(crate) unsafe extern "C" fn inline(_host: *mut c_void, count: i32, rows: RowsFn, job: *mut c_void) {
    rows(job, 0, count);
}
