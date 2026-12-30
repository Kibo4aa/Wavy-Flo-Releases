//! What Windows and Android are asked about the program's threads: which of them come
//! first, and that none be slowed to save power.

/// Linux's own, under Android: a number for each thread by its own name, the lower the
/// sooner it runs. (Set straight, not by Android's `Process`: that puts one that is behind
/// among those of programs nobody sees, on the slow cores and a tenth of them.)
#[cfg(target_os = "android")]
mod kernel {
    pub const BEHIND: i32 = 9;
    pub const NORMAL: i32 = 0;
    /// As Android's own threads that put pictures up.
    pub const AHEAD: i32 = -8;
    const ONE_THREAD: i32 = 0;

    extern "C" {
        fn gettid() -> i32;
        fn getpriority(which: i32, who: u32) -> i32;
        fn setpriority(which: i32, who: u32, number: i32) -> i32;
        fn sched_setscheduler(thread: i32, how: i32, first: *const i32) -> i32;
    }

    /// What the calling thread starts is not ahead because it is: Linux gives each new
    /// thread the number of the one that made it, unless told otherwise.
    pub fn ahead_alone() {
        const AS_ANY_OTHER: i32 = 0;
        const STARTS_THEM_AT_NORMAL: i32 = 0x4000_0000;
        // SAFETY: the calling thread, and a structure of the one number there is.
        unsafe { sched_setscheduler(0, AS_ANY_OTHER | STARTS_THEM_AT_NORMAL, &0) };
    }

    pub fn me() -> u32 {
        // SAFETY: tells a number.
        unsafe { gettid() as u32 }
    }

    pub fn set(thread: u32, number: i32) {
        // SAFETY: one of this program's; refused, nothing changes.
        unsafe { setpriority(ONE_THREAD, thread, number) };
    }

    pub fn now() -> i32 {
        // SAFETY: the calling thread's own.
        unsafe { getpriority(ONE_THREAD, me()) }
    }
}

#[cfg(windows)]
mod win {
    use core::ffi::c_void;

    #[repr(C)]
    pub struct PowerThrottling {
        pub version: u32,
        pub control_mask: u32,
        pub state_mask: u32,
    }

    /// ProcessPowerThrottling, and its one switch.
    pub const POWER_THROTTLING: i32 = 4;
    pub const EXECUTION_SPEED: u32 = 1;
    pub const BELOW_NORMAL: i32 = -1;
    pub const NORMAL: i32 = 0;
    pub const ABOVE_NORMAL: i32 = 1;

    #[link(name = "kernel32")]
    extern "system" {
        pub fn GetCurrentProcess() -> *mut c_void;
        pub fn GetCurrentThread() -> *mut c_void;
        pub fn SetProcessInformation(process: *mut c_void, class: i32, information: *const c_void, size: u32) -> i32;
        pub fn GetCurrentThreadId() -> u32;
        pub fn OpenThread(access: u32, inherit: i32, id: u32) -> *mut c_void;
        pub fn CloseHandle(handle: *mut c_void) -> i32;
        pub fn GetThreadPriority(thread: *mut c_void) -> i32;
        pub fn SetThreadPriority(thread: *mut c_void, priority: i32) -> i32;
    }
}

/// The program never slowed to save power. Windows otherwise may keep a program
/// it takes to be in the background -- with the power mode at "Best power
/// efficiency", nearly anything -- on a processor's slow cores alone, and a
/// frame then takes two to three times as long. It costs power only while the
/// program is working.
pub fn full_speed() {
    #[cfg(windows)]
    {
        let state = win::PowerThrottling { version: 1, control_mask: win::EXECUTION_SPEED, state_mask: 0 };
        let size = std::mem::size_of_val(&state) as u32;
        // SAFETY: this process, and a structure of the size named. An older
        // Windows refuses it, and nothing changes.
        unsafe { win::SetProcessInformation(win::GetCurrentProcess(), win::POWER_THROTTLING, std::ptr::from_ref(&state).cast(), size) };
    }
}

#[cfg(windows)]
fn set(priority: i32) {
    // SAFETY: the calling thread's own priority.
    unsafe { win::SetThreadPriority(win::GetCurrentThread(), priority) };
}

#[cfg(target_os = "android")]
fn set(number: i32) {
    kernel::set(kernel::me(), number);
}

/// The calling thread ahead of the workers (main.cpp puts the interface thread
/// at HighPriority, so a finished frame is put up at once).
pub fn ahead() {
    #[cfg(windows)]
    set(win::ABOVE_NORMAL);
    #[cfg(target_os = "android")]
    {
        kernel::ahead_alone();
        set(kernel::AHEAD);
    }
}

/// The calling thread behind the frame on screen, for as long as it lives.
pub fn lower() {
    #[cfg(windows)]
    set(win::BELOW_NORMAL);
    #[cfg(target_os = "android")]
    set(kernel::BEHIND);
}

/// A thread and the workers it draws with, to be put behind the frame on
/// screen, or beside it again, by any other while they draw: a long effect
/// under way gives way the moment something is dragged.
pub struct Crew {
    ids: Vec<u32>,
    behind: std::sync::atomic::AtomicBool,
}

impl Crew {
    /// The calling thread's, `workers` the pool it has joined.
    pub fn mine(workers: Option<&rayon::ThreadPool>) -> Crew {
        #[cfg(windows)]
        // SAFETY: the calling threads' own names.
        let id = || unsafe { win::GetCurrentThreadId() };
        #[cfg(target_os = "android")]
        let id = kernel::me;
        #[cfg(not(any(windows, target_os = "android")))]
        let id = || 0u32;
        let ids = workers.map_or_else(|| vec![id()], |all| all.broadcast(|_| id()));
        Crew { ids, behind: Default::default() }
    }

    pub fn put_behind(&self, behind: bool) {
        if self.behind.swap(behind, std::sync::atomic::Ordering::Relaxed) == behind {
            return;
        }
        #[cfg(windows)]
        for &id in &self.ids {
            const SET_LIMITED_INFORMATION: u32 = 0x0400;
            // SAFETY: a thread of this program's by its name; one gone has no
            // handle, and nothing is done.
            unsafe {
                let thread = win::OpenThread(SET_LIMITED_INFORMATION, 0, id);
                if !thread.is_null() {
                    win::SetThreadPriority(thread, if behind { win::BELOW_NORMAL } else { win::NORMAL });
                    win::CloseHandle(thread);
                }
            }
        }
        #[cfg(target_os = "android")]
        for &id in &self.ids {
            kernel::set(id, if behind { kernel::BEHIND } else { kernel::NORMAL });
        }
        #[cfg(not(any(windows, target_os = "android")))]
        let _ = &self.ids;
    }
}

/// Whether the calling thread is behind: what it starts is to be too.
pub fn lowered() -> bool {
    #[cfg(windows)]
    {
        // SAFETY: the calling thread's own priority.
        unsafe { win::GetThreadPriority(win::GetCurrentThread()) < 0 }
    }
    #[cfg(target_os = "android")]
    {
        kernel::now() > 0
    }
    #[cfg(not(any(windows, target_os = "android")))]
    false
}

/// The same for as long as what is returned is held
/// (render_queue.cpp's BelowNormalPriority).
#[must_use]
pub fn behind() -> Behind {
    #[cfg(windows)]
    {
        // SAFETY: the calling thread's own priority.
        let previous = unsafe { win::GetThreadPriority(win::GetCurrentThread()) };
        lower();
        Behind(previous)
    }
    #[cfg(target_os = "android")]
    {
        let previous = kernel::now();
        lower();
        Behind(previous)
    }
    #[cfg(not(any(windows, target_os = "android")))]
    Behind(0)
}

pub struct Behind(i32);

impl Drop for Behind {
    fn drop(&mut self) {
        #[cfg(any(windows, target_os = "android"))]
        set(self.0);
    }
}

#[cfg(all(test, any(windows, target_os = "android")))]
mod tests {
    use super::*;
    #[cfg(target_os = "android")]
    use kernel::{now, AHEAD as ABOVE_NORMAL, BEHIND as BELOW_NORMAL, NORMAL};
    #[cfg(windows)]
    use win::{ABOVE_NORMAL, BELOW_NORMAL, NORMAL};

    #[cfg(windows)]
    fn now() -> i32 {
        // SAFETY: the calling thread's own priority.
        unsafe { win::GetThreadPriority(win::GetCurrentThread()) }
    }

    #[test]
    fn a_crew_is_put_behind_while_it_works() {
        let pool = rayon::ThreadPoolBuilder::new().num_threads(3).build().unwrap();
        let crew = Crew::mine(Some(&pool));
        assert_eq!(crew.ids.len(), 3);
        crew.put_behind(true);
        assert_eq!(pool.broadcast(|_| now()), [BELOW_NORMAL; 3]);
        crew.put_behind(false);
        assert_eq!(pool.broadcast(|_| now()), [NORMAL; 3]);
    }

    #[test]
    fn behind_for_as_long_as_held() {
        std::thread::spawn(|| {
            let before = now();
            {
                let _behind = behind();
                assert_eq!(now(), BELOW_NORMAL);
            }
            assert_eq!(now(), before);
            ahead();
            assert_eq!(now(), ABOVE_NORMAL);
            assert_eq!(std::thread::spawn(now).join().unwrap(), NORMAL);
        })
        .join()
        .unwrap();
    }
}
