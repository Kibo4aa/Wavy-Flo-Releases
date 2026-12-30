//! Memory the processor takes instructions from: written first, then closed
//! to writing and opened to running, never both.

use std::ffi::c_void;

pub struct Instructions {
    at: *mut c_void,
    length: usize,
    /// Which these are, for who holds a copy of them.
    #[cfg(test)]
    #[allow(dead_code)]
    pub number: usize,
}
// SAFETY: written before it is shared, and only read and run after.
unsafe impl Send for Instructions {}
unsafe impl Sync for Instructions {}

#[cfg(any(target_os = "macos", target_os = "android"))]
mod system {
    use std::ffi::c_void;
    extern "C" {
        fn mmap(at: *mut c_void, length: usize, may: i32, how: i32, file: i32, offset: i64) -> *mut c_void;
        fn mprotect(at: *mut c_void, length: usize, may: i32) -> i32;
        fn munmap(at: *mut c_void, length: usize) -> i32;
        #[cfg(target_os = "macos")]
        fn sys_icache_invalidate(at: *mut c_void, length: usize);
    }
    /// What was just written is what is read there to be run, by every core: out of where
    /// each keeps what it writes, then nothing older left where instructions are kept.
    /// (Android has this in no library of its own.)
    #[cfg(target_os = "android")]
    unsafe fn sys_icache_invalidate(at: *mut c_void, length: usize) {
        use std::arch::asm;
        let sizes: usize;
        asm!("mrs {}, ctr_el0", out(reg) sizes, options(nomem, nostack));
        let (from, to) = (at as usize, at as usize + length);
        let lines = |line: usize| (from & !(line - 1)..to).step_by(line);
        for line in lines(4 << (sizes >> 16 & 15)) {
            asm!("dc cvau, {}", in(reg) line, options(nostack));
        }
        asm!("dsb ish", options(nostack));
        for line in lines(4 << (sizes & 15)) {
            asm!("ic ivau, {}", in(reg) line, options(nostack));
        }
        asm!("dsb ish", "isb", options(nostack));
    }
    const READ: i32 = 1;
    const WRITE: i32 = 2;
    const RUN: i32 = 4;
    const PRIVATE_OF_NO_FILE: i32 = if cfg!(target_os = "android") { 0x22 } else { 0x1002 };

    pub unsafe fn made(bytes: &[u8]) -> Option<(*mut c_void, usize)> {
        let length = bytes.len().next_multiple_of(1 << 14);
        let at = mmap(std::ptr::null_mut(), length, READ | WRITE, PRIVATE_OF_NO_FILE, -1, 0);
        if at as isize == -1 {
            return None;
        }
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), at.cast(), bytes.len());
        if mprotect(at, length, READ | RUN) != 0 {
            munmap(at, length);
            return None;
        }
        sys_icache_invalidate(at, length);
        Some((at, length))
    }
    pub unsafe fn free(at: *mut c_void, length: usize) {
        munmap(at, length);
    }
}

#[cfg(windows)]
mod system {
    use std::ffi::c_void;
    #[link(name = "kernel32")]
    extern "system" {
        fn VirtualAlloc(at: *mut c_void, length: usize, what: u32, may: u32) -> *mut c_void;
        fn VirtualProtect(at: *mut c_void, length: usize, may: u32, before: *mut u32) -> i32;
        fn VirtualFree(at: *mut c_void, length: usize, what: u32) -> i32;
        fn GetCurrentProcess() -> *mut c_void;
        fn FlushInstructionCache(process: *mut c_void, at: *const c_void, length: usize) -> i32;
    }
    const RESERVED_AND_THERE: u32 = 0x3000;
    const READ_AND_WRITE: u32 = 0x04;
    const READ_AND_RUN: u32 = 0x20;
    const GIVEN_BACK: u32 = 0x8000;

    pub unsafe fn made(bytes: &[u8]) -> Option<(*mut c_void, usize)> {
        let length = bytes.len().next_multiple_of(1 << 12);
        let at = VirtualAlloc(std::ptr::null_mut(), length, RESERVED_AND_THERE, READ_AND_WRITE);
        if at.is_null() {
            return None;
        }
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), at.cast(), bytes.len());
        let mut before = 0;
        if VirtualProtect(at, length, READ_AND_RUN, &mut before) == 0 {
            free(at, length);
            return None;
        }
        FlushInstructionCache(GetCurrentProcess(), at, length);
        Some((at, length))
    }
    pub unsafe fn free(at: *mut c_void, _: usize) {
        VirtualFree(at, 0, GIVEN_BACK);
    }
}

/// Elsewhere a program makes none: `steps` does without.
#[cfg(not(any(windows, target_os = "macos", target_os = "android")))]
mod system {
    use std::ffi::c_void;
    pub unsafe fn made(_: &[u8]) -> Option<(*mut c_void, usize)> {
        None
    }
    pub unsafe fn free(_: *mut c_void, _: usize) {}
}

impl Instructions {
    /// Whether the system lets a program make its own. (Android does; whoever built the one
    /// on a device may have seen to it that it does not.)
    #[cfg(target_os = "android")]
    pub fn allowed() -> bool {
        static SAID: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        *SAID.get_or_init(|| Instructions::new(&[0; 4]).is_some())
    }

    /// None where the system does not let a program make its own.
    pub fn new(bytes: &[u8]) -> Option<Instructions> {
        if bytes.is_empty() {
            return None;
        }
        // SAFETY: fresh memory of its own, as long as the bytes and more.
        let (at, length) = unsafe { system::made(bytes) }?;
        #[cfg(test)]
        static MANY: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(1);
        Some(Instructions {
            at,
            length,
            #[cfg(test)]
            number: MANY.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
        })
    }
    #[cfg(test)]
    #[allow(dead_code)]
    pub fn all(&self) -> (*const c_void, usize) {
        (self.at, self.length)
    }
    /// The instruction so many bytes on.
    pub fn at(&self, byte: usize) -> *const c_void {
        assert!(byte < self.length);
        self.at.cast::<u8>().wrapping_add(byte) as *const c_void
    }
}
impl Drop for Instructions {
    fn drop(&mut self) {
        // SAFETY: what `new` was given, and nothing runs it any more: a run
        // holds the program it runs.
        unsafe { system::free(self.at, self.length) };
    }
}
