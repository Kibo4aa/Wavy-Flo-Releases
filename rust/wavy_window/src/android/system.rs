//! Android's own calls, as its headers declare them (NDK, android/*.h): the activity and
//! its window, what touches it, the screen's refreshes, the loop a thread waits in, and
//! what came packed with the program.

use std::ffi::{c_char, c_int, c_long, c_void};

/// ANativeActivity: what the system calls the program by.
#[repr(C)]
pub struct Activity {
    pub callbacks: *mut Callbacks,
    pub vm: *mut c_void,
    pub env: *mut c_void,
    /// The activity as Java has it.
    pub object: *mut c_void,
    pub inner: *const c_char,
    pub outer: *const c_char,
    pub version: i32,
    pub instance: *mut c_void,
    pub assets: *mut c_void,
    pub obb: *const c_char,
}

type Tells = Option<unsafe extern "C" fn(*mut Activity)>;
type TellsWith = Option<unsafe extern "C" fn(*mut Activity, *mut c_void)>;

/// ANativeActivityCallbacks, all of them called on the system's thread.
#[repr(C)]
pub struct Callbacks {
    pub start: Tells,
    pub resume: Tells,
    pub save: Option<unsafe extern "C" fn(*mut Activity, *mut usize) -> *mut c_void>,
    pub pause: Tells,
    pub stop: Tells,
    pub destroy: Tells,
    pub focus: Option<unsafe extern "C" fn(*mut Activity, c_int)>,
    pub window: TellsWith,
    pub window_resized: TellsWith,
    pub window_redraw: TellsWith,
    pub window_gone: TellsWith,
    pub queue: TellsWith,
    pub queue_gone: TellsWith,
    pub content: TellsWith,
    pub configuration: Tells,
    pub low_memory: Tells,
}

/// ARect.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Area {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

/// ANativeWindow_Buffer.
#[repr(C)]
pub struct Pixels {
    pub width: i32,
    pub height: i32,
    /// Pixels from a row to the next.
    pub stride: i32,
    pub format: i32,
    pub bits: *mut c_void,
    reserved: [u32; 6],
}

impl Default for Pixels {
    fn default() -> Pixels {
        Pixels { width: 0, height: 0, stride: 0, format: 0, bits: std::ptr::null_mut(), reserved: [0; 6] }
    }
}

/// A byte each of red, green, blue, and one that means nothing.
pub const RGBX: i32 = 2;

pub const KEY: i32 = 1;
pub const MOTION: i32 = 2;

/// AMotionEvent's actions.
pub mod action {
    pub const DOWN: i32 = 0;
    pub const UP: i32 = 1;
    pub const MOVE: i32 = 2;
    pub const CANCEL: i32 = 3;
    pub const POINTER_DOWN: i32 = 5;
    pub const POINTER_UP: i32 = 6;
    pub const HOVER_MOVE: i32 = 7;
    pub const SCROLL: i32 = 8;
    pub const HOVER_ENTER: i32 = 9;
    pub const HOVER_EXIT: i32 = 10;
    pub const BUTTON_PRESS: i32 = 11;
    pub const BUTTON_RELEASE: i32 = 12;
}

pub const MOUSE: i32 = 0x2000 | 2;
/// The kinds of what touches that are no finger: a pen, a mouse, a pen's other end.
pub const PENS: std::ops::RangeInclusive<i32> = 2..=4;
pub const ACROSS: i32 = 10;
pub const DOWNWARD: i32 = 9;

pub const PREPARE_WITH_IDENTS: c_int = 1;
pub const TO_BE_READ: c_int = 1;
/// AASSET_MODE_BUFFER.
pub const ALL_AT_ONCE: c_int = 3;
/// WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON.
pub const KEEP_SCREEN_ON: u32 = 0x80;

pub type Hears = extern "C" fn(c_int, c_int, *mut c_void) -> c_int;

#[link(name = "android")]
extern "C" {
    pub fn ANativeActivity_setWindowFlags(activity: *mut Activity, add: u32, remove: u32);

    pub fn ANativeWindow_acquire(window: *mut c_void);
    pub fn ANativeWindow_release(window: *mut c_void);
    pub fn ANativeWindow_getWidth(window: *mut c_void) -> i32;
    pub fn ANativeWindow_getHeight(window: *mut c_void) -> i32;
    pub fn ANativeWindow_setBuffersGeometry(window: *mut c_void, width: i32, height: i32, format: i32) -> i32;
    pub fn ANativeWindow_lock(window: *mut c_void, into: *mut Pixels, dirty: *mut Area) -> i32;
    pub fn ANativeWindow_unlockAndPost(window: *mut c_void) -> i32;

    pub fn ALooper_forThread() -> *mut c_void;
    pub fn ALooper_prepare(how: c_int) -> *mut c_void;
    pub fn ALooper_acquire(looper: *mut c_void);
    pub fn ALooper_wake(looper: *mut c_void);
    pub fn ALooper_pollOnce(milliseconds: c_int, fd: *mut c_int, events: *mut c_int, data: *mut *mut c_void) -> c_int;
    pub fn ALooper_addFd(looper: *mut c_void, fd: c_int, ident: c_int, events: c_int, hears: Option<Hears>, data: *mut c_void) -> c_int;

    pub fn AInputQueue_attachLooper(queue: *mut c_void, looper: *mut c_void, ident: c_int, hears: Option<Hears>, data: *mut c_void);
    pub fn AInputQueue_detachLooper(queue: *mut c_void);
    pub fn AInputQueue_getEvent(queue: *mut c_void, event: *mut *mut c_void) -> i32;
    pub fn AInputQueue_preDispatchEvent(queue: *mut c_void, event: *mut c_void) -> i32;
    pub fn AInputQueue_finishEvent(queue: *mut c_void, event: *mut c_void, handled: c_int);

    pub fn AInputEvent_getType(event: *const c_void) -> i32;
    pub fn AInputEvent_getDeviceId(event: *const c_void) -> i32;
    pub fn AInputEvent_getSource(event: *const c_void) -> i32;
    pub fn AKeyEvent_getAction(event: *const c_void) -> i32;
    pub fn AKeyEvent_getKeyCode(event: *const c_void) -> i32;
    pub fn AKeyEvent_getMetaState(event: *const c_void) -> i32;
    pub fn AKeyEvent_getRepeatCount(event: *const c_void) -> i32;
    pub fn AMotionEvent_getAction(event: *const c_void) -> i32;
    pub fn AMotionEvent_getMetaState(event: *const c_void) -> i32;
    pub fn AMotionEvent_getButtonState(event: *const c_void) -> i32;
    pub fn AMotionEvent_getPointerCount(event: *const c_void) -> usize;
    pub fn AMotionEvent_getPointerId(event: *const c_void, index: usize) -> i32;
    pub fn AMotionEvent_getX(event: *const c_void, index: usize) -> f32;
    pub fn AMotionEvent_getY(event: *const c_void, index: usize) -> f32;
    pub fn AMotionEvent_getPressure(event: *const c_void, index: usize) -> f32;
    pub fn AMotionEvent_getToolType(event: *const c_void, index: usize) -> i32;
    pub fn AMotionEvent_getAxisValue(event: *const c_void, axis: i32, index: usize) -> f32;

    pub fn AChoreographer_getInstance() -> *mut c_void;
    /// (The time in nanoseconds: a `long`, whole where a pointer has 64 bits.)
    pub fn AChoreographer_postFrameCallback(clock: *mut c_void, call: extern "C" fn(c_long, *mut c_void), data: *mut c_void);

    pub fn AAssetManager_open(assets: *mut c_void, name: *const c_char, mode: c_int) -> *mut c_void;
    pub fn AAsset_getBuffer(asset: *mut c_void) -> *const c_void;
    pub fn AAsset_getLength64(asset: *mut c_void) -> i64;
    pub fn AAsset_close(asset: *mut c_void);
}

#[link(name = "log")]
extern "C" {
    fn __android_log_write(level: c_int, from: *const c_char, text: *const c_char) -> c_int;
}

extern "C" {
    pub fn pipe(ends: *mut c_int) -> c_int;
    pub fn read(fd: c_int, into: *mut c_void, most: usize) -> isize;
    pub fn write(fd: c_int, from: *const c_void, count: usize) -> isize;
    fn dup2(from: c_int, to: c_int) -> c_int;
    fn clock_gettime(which: c_int, into: *mut [i64; 2]) -> c_int;
}

/// A line into the system's log (`adb logcat -s Wavy-Flo`).
pub fn log(line: &str) {
    const INFO: c_int = 4;
    if let Ok(line) = std::ffi::CString::new(line.replace('\0', " ")) {
        // SAFETY: two texts that end in a zero.
        unsafe { __android_log_write(INFO, c"Wavy-Flo".as_ptr(), line.as_ptr()) };
    }
}

/// What the program prints goes to the system's log: nobody else reads it there.
pub fn print_to_log() {
    let mut ends = [0; 2];
    // SAFETY: a pipe of our own in the place of the program's two outputs.
    unsafe {
        if pipe(ends.as_mut_ptr()) != 0 || dup2(ends[1], 1) < 0 || dup2(ends[1], 2) < 0 {
            return;
        }
    }
    let _ = std::thread::Builder::new().name("log".into()).spawn(move || {
        use std::io::BufRead;
        use std::os::fd::FromRawFd;
        // SAFETY: the end nobody else has.
        let read = unsafe { std::fs::File::from_raw_fd(ends[0]) };
        for line in std::io::BufReader::new(read).split(b'\n').map_while(Result::ok) {
            log(&String::from_utf8_lossy(&line));
        }
    });
}

/// The clock the screen's refreshes are told by (and `Instant`), in nanoseconds.
pub fn nanoseconds() -> i64 {
    const MONOTONIC: c_int = 1;
    let mut time = [0i64; 2];
    // SAFETY: two numbers of 64 bits, as a system of that size has them.
    unsafe { clock_gettime(MONOTONIC, &mut time) };
    time[0] * 1_000_000_000 + time[1]
}

/// The program ends here and now. (Not by `exit`, which first takes apart what the
/// system's own threads in it still use.)
pub fn end(code: c_int) -> ! {
    extern "C" {
        fn _exit(code: c_int) -> !;
    }
    // What was said last is still on its way to the log.
    std::thread::sleep(std::time::Duration::from_millis(60));
    // SAFETY: nothing of the program's is needed after it.
    unsafe { _exit(code) }
}
