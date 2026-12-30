//! What there is to work with: how many processors, and how much memory. What
//! is kept and how many frames are drawn at once go by it.
//!
//! `as_if` has the program take the machine for a smaller one, to see on a
//! large one what it does there (`--as-if 4,8`: four processors, 8 GB;
//! `--as-if 8,8,4`: eight, four of them fast ones). That makes none of its
//! processors slower.
//!
//! What is kept to be found again also goes by how much memory nobody uses just
//! now (`Allowance`): beside a browser, 8 GB are full long before any budget is,
//! and a picture the system has put away on the drive costs a hundred times
//! what drawing it again does.

use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant};

/// Told by `as_if`; 0: as the machine is.
static CORES: AtomicUsize = AtomicUsize::new(0);
static FAST: AtomicUsize = AtomicUsize::new(0);

/// Takes this machine for one of so many processors, so many of them fast ones, and bytes
/// (0: as it is). Before anything is drawn: what has gone by the old ones stays.
pub fn as_if(cores: usize, fast: usize, memory: u64) {
    CORES.store(cores, Ordering::Relaxed);
    FAST.store(fast, Ordering::Relaxed);
    wavy_gpu::computer::as_if(memory);
}

/// How many threads it runs at once.
pub fn cores() -> usize {
    static THERE: OnceLock<usize> = OnceLock::new();
    match CORES.load(Ordering::Relaxed) {
        0 => *THERE.get_or_init(|| for_the_tests().unwrap_or_else(|| there_are().max(std::thread::available_parallelism().map_or(1, usize::from)))),
        told => told,
    }
}

/// This crate's tests, run as on a machine of so many processors: `WAVY_FLO_TEST_CORES=2
/// RAYON_NUM_THREADS=2 cargo test -p wavy_render`. What a small one does otherwise is then seen
/// on a large one.
#[cfg(test)]
fn for_the_tests() -> Option<usize> {
    std::env::var("WAVY_FLO_TEST_CORES").ok()?.parse().ok().filter(|&cores| cores > 0)
}

#[cfg(not(test))]
fn for_the_tests() -> Option<usize> {
    None
}

/// How many of them there are, whoever may have them just now. A phone keeps a program to
/// its fast ones for the moment it opens in, and gives it all of them after that: one who
/// asks then how many he may have goes on with half of them for good.
#[cfg(target_os = "android")]
fn there_are() -> usize {
    (0..).take_while(|k| std::path::Path::new(&format!("/sys/devices/system/cpu/cpu{k}")).exists()).count()
}

#[cfg(not(target_os = "android"))]
fn there_are() -> usize {
    0
}

/// How many of them are fast: all, but where the others are several times slower -- a Mac's
/// and an iPad's efficient cores, a phone's little ones (reserve.rs).
pub fn fast() -> usize {
    static THERE: OnceLock<usize> = OnceLock::new();
    let there = match FAST.load(Ordering::Relaxed) {
        0 => *THERE.get_or_init(|| fast_ones().unwrap_or(usize::MAX)),
        told => told,
    };
    there.clamp(1, cores())
}

/// What the system says of its first kind of cores, the fastest.
#[cfg(target_vendor = "apple")]
fn fast_ones() -> Option<usize> {
    extern "C" {
        fn sysctlbyname(name: *const std::ffi::c_char, old: *mut i32, size: *mut usize, new: *const std::ffi::c_void, new_size: usize) -> i32;
    }
    let told = |name: &std::ffi::CStr| {
        let (mut count, mut size) = (0i32, std::mem::size_of::<i32>());
        // SAFETY: a place for four bytes, which is what these names hold.
        let status = unsafe { sysctlbyname(name.as_ptr(), &mut count, &mut size, std::ptr::null(), 0) };
        (status == 0 && count > 0).then_some(count as usize)
    };
    told(c"hw.nperflevels").filter(|&kinds| kinds > 1)?;
    told(c"hw.perflevel0.logicalcpu")
}

/// The kernel gives each core of a phone what it is good for, of 1024: those with half of
/// what the best has, or more, are fast ones.
#[cfg(any(target_os = "android", target_os = "linux"))]
fn fast_ones() -> Option<usize> {
    let good_for = |k: usize| std::fs::read_to_string(format!("/sys/devices/system/cpu/cpu{k}/cpu_capacity")).ok()?.trim().parse().ok();
    let cores: Vec<u32> = (0..).map_while(good_for).collect();
    let best = *cores.iter().max()?;
    Some(cores.iter().filter(|&&c| 2 * c >= best).count())
}

/// (An Intel processor of two kinds: with two threads at each of its fast cores, one of
/// those is no faster than a slow core. All alike, then. `--as-if 12,16,4` tries it.)
#[cfg(not(any(target_vendor = "apple", target_os = "android", target_os = "linux")))]
fn fast_ones() -> Option<usize> {
    None
}

/// Its memory in bytes, 0 where nobody can say.
pub use wavy_gpu::computer::memory;

/// How many bytes of large pieces of memory may lie ready between two uses
/// (`wavy_sdk::memory::keep_at_most`): a few hundred MB at the most. An effect's picture
/// at full HD is 32 MB, and every lane has one or two of its own: with room for eight
/// where ten draw, two of three were the system's again at every frame. (A phone has less
/// than a computer, and is slower to clear a piece it hands out anew: a larger part of it.)
pub fn lying_ready() -> usize {
    let part = if cfg!(target_os = "android") { 16 } else { 32 };
    match memory() {
        0 => 128 << 20,
        memory => (memory / part).clamp(64 << 20, 1 << 30) as usize,
    }
}

/// Told by `as_if_unused`, for a test; `u64::MAX`: as it is.
static UNUSED: AtomicU64 = AtomicU64::new(u64::MAX);

/// From now on so much memory is taken to be nobody's (None: as it is).
pub fn as_if_unused(bytes: Option<u64>) {
    UNUSED.store(bytes.unwrap_or(u64::MAX), Ordering::Relaxed);
    *LAST.lock().unwrap_or_else(PoisonError::into_inner) = None;
}

/// What was seen last, how many times it was looked at before, and when.
static LAST: Mutex<Option<(u64, Option<u64>, Instant)>> = Mutex::new(None);

/// How often it is looked at: a busy film fills no more than some tens of
/// megabytes in between.
const LOOKED_AT: Duration = Duration::from_millis(250);

/// The memory nobody uses, and which look at it this was.
fn seen() -> (u64, Option<u64>) {
    static LOOKS: AtomicU64 = AtomicU64::new(1);
    let mut last = LAST.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some((look, bytes, at)) = *last {
        if at.elapsed() < LOOKED_AT {
            return (look, bytes);
        }
    }
    let bytes = match UNUSED.load(Ordering::Relaxed) {
        u64::MAX => wavy_gpu::computer::unused(),
        told => Some(told),
    };
    let look = LOOKS.fetch_add(1, Ordering::Relaxed);
    *last = Some((look, bytes, Instant::now()));
    (look, bytes)
}

/// What is left alone for the system and the other programs.
fn reserve() -> u64 {
    (memory() / 12).clamp(384 << 20, 1 << 30)
}

/// How much something kept to be found again may take while memory lasts.
#[derive(Default)]
pub struct Allowance {
    look: u64,
    most: usize,
}

impl Allowance {
    /// The bytes it may take now, of `budget` at the most, holding `held`: it
    /// grows by half of what is nobody's beyond the reserve at a time, and gives
    /// back by half of what is missing, down to an eighth of its budget.
    pub fn of(&mut self, budget: usize, held: usize) -> usize {
        let (look, unused) = seen();
        if look != self.look {
            self.look = look;
            self.most = unused.map_or(usize::MAX, |unused| {
                let beyond = (unused as i64 - reserve() as i64) / 2;
                (held as i64 + beyond).max(0) as usize
            });
        }
        self.most.clamp(budget / 8, budget)
    }
}

/// The bytes this program holds now, 0 where nobody can say: what it asked for
/// and did not give back. (A Mac's resident size counts what was given back and
/// not yet taken.)
#[cfg(target_vendor = "apple")]
pub fn held() -> u64 {
    #[repr(C)]
    #[derive(Default)]
    struct Statistics {
        blocks: u32,
        in_use: usize,
        most_in_use: usize,
        allocated: usize,
    }
    extern "C" {
        fn malloc_zone_statistics(zone: *mut std::ffi::c_void, into: *mut Statistics);
    }
    let mut told = Statistics::default();
    // SAFETY: a place for what is told; no zone: all of them.
    unsafe { malloc_zone_statistics(std::ptr::null_mut(), &mut told) };
    told.in_use as u64
}

#[cfg(windows)]
pub fn held() -> u64 {
    #[repr(C)]
    struct Counters {
        size: u32,
        faults: u32,
        sizes: [usize; 8],
    }
    #[link(name = "kernel32")]
    extern "system" {
        fn GetCurrentProcess() -> *mut std::ffi::c_void;
        fn K32GetProcessMemoryInfo(process: *mut std::ffi::c_void, into: *mut Counters, size: u32) -> i32;
    }
    let mut c = Counters { size: std::mem::size_of::<Counters>() as u32, faults: 0, sizes: [0; 8] };
    // SAFETY: the process's own handle, and counters of the size said.
    if unsafe { K32GetProcessMemoryInfo(GetCurrentProcess(), &mut c, c.size) } == 0 {
        return 0;
    }
    // (PagefileUsage: what is its own, in memory or not.)
    c.sizes[6] as u64
}

#[cfg(target_os = "android")]
pub fn held() -> u64 {
    /// mallinfo, whose eighth number is what is handed out.
    #[repr(C)]
    struct Told([usize; 10]);
    extern "C" {
        fn mallinfo() -> Told;
    }
    // SAFETY: tells ten numbers.
    (unsafe { mallinfo() }.0[7] + wavy_sdk::memory::beside_it()) as u64
}

#[cfg(not(any(windows, target_vendor = "apple", target_os = "android")))]
pub fn held() -> u64 {
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_kept_goes_by_what_is_nobodys() {
        let there = wavy_gpu::computer::unused();
        #[cfg(any(windows, target_vendor = "apple", target_os = "android"))]
        assert!(there.is_some_and(|b| b > 0 && b < memory()), "{there:?} of {}", memory());
        println!("{:?} MB of {} nobody's", there.map(|b| b >> 20), memory() >> 20);
        const MB: usize = 1 << 20;
        let left = reserve() as usize;
        // Enough of it: the whole budget.
        let mut of = Allowance { look: 0, most: 0 };
        let told = |unused: usize, held: usize, budget: usize| {
            let beyond = (unused as i64 - left as i64) / 2;
            ((held as i64 + beyond).max(0) as usize).clamp(budget / 8, budget)
        };
        as_if_unused(Some((left + 4000 * MB) as u64));
        assert_eq!(of.of(1000 * MB, 0), 1000 * MB);
        // Little of it: half of what is there; then none more, though it was filled.
        as_if_unused(Some((left + 600 * MB) as u64));
        assert_eq!(of.of(1000 * MB, 0), told(left + 600 * MB, 0, 1000 * MB));
        assert_eq!(of.of(1000 * MB, 250 * MB), 300 * MB, "the same look");
        // Too little: some given back at each look, never all.
        as_if_unused(Some((left - 200 * MB) as u64));
        assert_eq!(of.of(1000 * MB, 600 * MB), 500 * MB);
        assert_eq!(of.of(1000 * MB, 130 * MB), 500 * MB, "the same look");
        as_if_unused(Some(0));
        assert_eq!(of.of(1000 * MB, 130 * MB), 125 * MB);
        as_if_unused(None);
    }
}
