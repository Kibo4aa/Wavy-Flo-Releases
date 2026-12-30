//! The computer's own memory. What is kept to be found again goes by how much
//! of it nobody uses (`wavy_render::machine`); so does what a card is asked to
//! hold that has none of its own and draws in the computer's.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::OnceLock;

/// Told by `as_if`; 0: as it is.
static MEMORY: AtomicU64 = AtomicU64::new(0);

/// Takes this computer for one of so many bytes (0: as it is). Before anything
/// is drawn: what has gone by the old figure stays.
pub fn as_if(memory: u64) {
    MEMORY.store(memory, Ordering::Relaxed);
}

/// Its memory in bytes, 0 where nobody can say. On an iPad and a phone: as much of it as
/// one program may have.
pub fn memory() -> u64 {
    static THERE: OnceLock<u64> = OnceLock::new();
    match MEMORY.load(Ordering::Relaxed) {
        0 => *THERE.get_or_init(fitted),
        told => told,
    }
}

/// The bytes of it nobody uses just now, None where nobody can say: what the
/// system can hand out without taking it from a program.
pub fn unused() -> Option<u64> {
    let there = left()?;
    Some(match MEMORY.load(Ordering::Relaxed) {
        0 => there,
        told => there.min(told.saturating_sub(ours() + OTHERS)),
    })
}

/// What the system and a browser take of a smaller computer. (Of what an iPad lets one
/// program have, nobody else has any.)
const OTHERS: u64 = if cfg!(any(target_os = "ios", target_os = "android")) { 0 } else { 3 << 30 };

/// MEMORYSTATUSEX, as the system fills it in.
#[cfg(windows)]
#[repr(C)]
struct MemoryStatusEx {
    length: u32,
    memory_load: u32,
    total_phys: u64,
    avail_phys: u64,
    total_page_file: u64,
    avail_page_file: u64,
    rest: [u64; 3],
}
#[cfg(windows)]
fn status() -> Option<MemoryStatusEx> {
    #[link(name = "kernel32")]
    extern "system" {
        fn GlobalMemoryStatusEx(buffer: *mut MemoryStatusEx) -> i32;
    }
    let mut m = MemoryStatusEx { length: std::mem::size_of::<MemoryStatusEx>() as u32, memory_load: 0, total_phys: 0, avail_phys: 0, total_page_file: 0, avail_page_file: 0, rest: [0; 3] };
    // SAFETY: a buffer of the size it says.
    (unsafe { GlobalMemoryStatusEx(&mut m) } != 0).then_some(m)
}
#[cfg(windows)]
fn fitted() -> u64 {
    status().map_or(0, |m| m.total_phys)
}

#[cfg(target_vendor = "apple")]
fn fitted() -> u64 {
    #[cfg(target_os = "ios")]
    if let Some(more) = still_to_have() {
        return ours() + more;
    }
    built_in()
}

/// What an iPad would still let this program have; it ends the one that takes more. None in
/// the simulator, where no program is ended for it.
#[cfg(target_os = "ios")]
fn still_to_have() -> Option<u64> {
    extern "C" {
        fn os_proc_available_memory() -> usize;
    }
    // SAFETY: tells a number.
    Some(unsafe { os_proc_available_memory() } as u64).filter(|&more| more > 0)
}

/// The memory there is in it.
#[cfg(target_vendor = "apple")]
fn built_in() -> u64 {
    extern "C" {
        fn sysctlbyname(name: *const std::ffi::c_char, old: *mut u64, size: *mut usize, new: *const std::ffi::c_void, new_size: usize) -> i32;
    }
    let (mut bytes, mut size) = (0u64, std::mem::size_of::<u64>());
    // SAFETY: a place for eight bytes, which is what this name holds.
    let status = unsafe { sysctlbyname(c"hw.memsize".as_ptr(), &mut bytes, &mut size, std::ptr::null(), 0) };
    if status == 0 { bytes } else { 0 }
}

/// What the kernel says of the memory: a line for each thing, in kilobytes.
#[cfg(any(target_os = "android", target_os = "linux"))]
fn told(what: &str) -> Option<u64> {
    let all = std::fs::read_to_string("/proc/meminfo").ok()?;
    let line = all.lines().find_map(|l| l.strip_prefix(what)?.strip_prefix(':'))?;
    Some(line.split_whitespace().next()?.parse::<u64>().ok()? << 10)
}

/// (Android itself and what runs behind keep a good third of a phone's. A program that
/// takes more is not told so: the system ends the ones behind it, then it.)
#[cfg(any(target_os = "android", target_os = "linux"))]
fn fitted() -> u64 {
    let all = told("MemTotal").unwrap_or(0);
    if cfg!(target_os = "android") { all / 8 * 5 } else { all }
}

#[cfg(not(any(windows, target_vendor = "apple", target_os = "android", target_os = "linux")))]
fn fitted() -> u64 {
    0
}

#[cfg(windows)]
fn left() -> Option<u64> {
    // (What may still be asked for is less than what is there where the page file is
    // small: past it nothing is handed out at all.)
    status().map(|m| m.avail_phys.min(m.avail_page_file))
}

#[cfg(target_vendor = "apple")]
fn left() -> Option<u64> {
    // (Not what nobody has on it: an iPad keeps the programs one has left where they are
    // for as long as nobody needs their room, and then takes it from them.)
    #[cfg(target_os = "ios")]
    if let Some(more) = still_to_have() {
        return Some(more);
    }
    /// vm_statistics64.
    #[repr(C)]
    #[derive(Default)]
    struct Statistics {
        free: u32,
        active: u32,
        inactive: u32,
        wired: u32,
        counted: [u64; 9],
        purgeable: u32,
        speculative: u32,
        compressed: [u64; 4],
        compressor: u32,
        throttled: u32,
        external: u32,
        internal: u32,
        in_compressor: u64,
    }
    const HOST_VM_INFO64: i32 = 4;
    extern "C" {
        fn mach_host_self() -> u32;
        fn host_statistics64(host: u32, flavor: i32, into: *mut Statistics, count: *mut u32) -> i32;
        static vm_kernel_page_size: usize;
    }
    static HOST: OnceLock<u32> = OnceLock::new();
    let mut s = Statistics::default();
    let mut count = (std::mem::size_of::<Statistics>() / 4) as u32;
    // SAFETY: the host's own port, asked for once, and a place of the size said.
    let (told, page) = unsafe { (host_statistics64(*HOST.get_or_init(|| mach_host_self()), HOST_VM_INFO64, &mut s, &mut count), vm_kernel_page_size as u64) };
    // What Activity Monitor calls used: the programs' own, the system's and what is
    // kept pressed together.
    let used = u64::from(s.internal.saturating_sub(s.purgeable)) + u64::from(s.wired) + u64::from(s.compressor);
    (told == 0).then(|| built_in().saturating_sub(used * page))
}

#[cfg(any(target_os = "android", target_os = "linux"))]
fn left() -> Option<u64> {
    let nobodys = told("MemAvailable")?;
    // (On Android no more than is left of what one program may have.)
    Some(if cfg!(target_os = "android") { nobodys.min(fitted().saturating_sub(ours())) } else { nobodys })
}

#[cfg(not(any(windows, target_vendor = "apple", target_os = "android", target_os = "linux")))]
fn left() -> Option<u64> {
    None
}

/// What this program takes of it, 0 where nobody can say.
#[cfg(target_vendor = "apple")]
pub fn ours() -> u64 {
    /// task_vm_info, as far as its second form went.
    #[repr(C)]
    #[derive(Default)]
    struct Taken {
        address_space: u64,
        regions: i32,
        page_size: i32,
        parts: [u64; 16],
        /// As Activity Monitor has it, what the card holds for it as well; and what an
        /// iPad ends a program by.
        footprint: u64,
    }
    const TASK_VM_INFO: u32 = 22;
    extern "C" {
        static mach_task_self_: u32;
        fn task_info(task: u32, flavor: u32, into: *mut Taken, count: *mut u32) -> i32;
    }
    let mut taken = Taken::default();
    let mut count = (std::mem::size_of::<Taken>() / 4) as u32;
    // SAFETY: this program's own port, and a place of the size said.
    if unsafe { task_info(mach_task_self_, TASK_VM_INFO, &mut taken, &mut count) } == 0 { taken.footprint } else { 0 }
}

#[cfg(windows)]
pub fn ours() -> u64 {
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
    let told = unsafe { K32GetProcessMemoryInfo(GetCurrentProcess(), &mut c, c.size) };
    // (PagefileUsage: what is its own, in memory or not.)
    if told == 0 { 0 } else { c.sizes[6] as u64 }
}

/// (What it has in memory without what it shares with others: the third and the second
/// number of its line, in pages.)
#[cfg(any(target_os = "android", target_os = "linux"))]
pub fn ours() -> u64 {
    extern "C" {
        fn getpagesize() -> i32;
    }
    let line = std::fs::read_to_string("/proc/self/statm").unwrap_or_default();
    let pages: Vec<u64> = line.split_whitespace().filter_map(|n| n.parse().ok()).collect();
    let own = pages.get(1).copied().unwrap_or(0).saturating_sub(pages.get(2).copied().unwrap_or(0));
    // SAFETY: tells a number.
    own * unsafe { getpagesize() } as u64
}

#[cfg(not(any(windows, target_vendor = "apple", target_os = "android", target_os = "linux")))]
pub fn ours() -> u64 {
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[cfg(any(windows, target_vendor = "apple", target_os = "android", target_os = "linux"))]
    fn there_is_more_of_it_than_is_left() {
        let (all, free, own) = (memory(), unused().unwrap(), ours());
        println!("{} MB, {} of them nobody's, {} this program's", all >> 20, free >> 20, own >> 20);
        assert!(free > 0 && free < all && own > 0 && own < all);
        // What the program takes is no longer nobody's (more or less: others come and go).
        let much = vec![1u8; 512 << 20];
        let taken = ours();
        assert!(taken >= own + (500 << 20), "{} after, {} before", taken >> 20, own >> 20);
        assert_eq!(std::hint::black_box(&much)[4096], 1);
    }
}
