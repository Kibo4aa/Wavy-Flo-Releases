//! What is unsafe about Android's own sound: the device that plays it (AAudio, there from
//! Android 8 on), and how hot the device says it is. How its pictures and movies are read
//! and written is in android_media.rs.

use std::ffi::{c_char, c_int, c_long, c_void, CStr};
use std::ptr::null_mut;
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Instant;

use crate::ring::{self, Ring};

/// `struct timespec`, on a 64-bit system.
#[repr(C)]
struct Moment {
    seconds: i64,
    nanoseconds: c_long,
}

const CLOCK_MONOTONIC: c_int = 1;

extern "C" {
    fn clock_gettime(clock: c_int, out: *mut Moment) -> c_int;
    fn gettid() -> c_int;
    fn setpriority(which: c_int, who: u32, priority: c_int) -> c_int;
    fn dlopen(name: *const c_char, how: c_int) -> *mut c_void;
    fn dlsym(library: *mut c_void, name: *const c_char) -> *mut c_void;
}

/// A function of a system library that only newer Androids have: null on an older one.
pub(crate) fn newer(library: &CStr, name: &CStr) -> *mut c_void {
    const RTLD_NOW: c_int = 2;
    // SAFETY: two names that end; the library stays open, as the system's own do.
    unsafe {
        let library = dlopen(library.as_ptr(), RTLD_NOW);
        if library.is_null() { null_mut() } else { dlsym(library, name.as_ptr()) }
    }
}

/// This thread is waited for by ears: it goes before the ones that draw.
pub fn hurry() {
    // ANDROID_PRIORITY_AUDIO, which a program may give its own threads.
    const AUDIO: c_int = -16;
    // SAFETY: a wish about this thread, which the system may leave.
    unsafe { setpriority(0, gettid() as u32, AUDIO) };
}

/// How hot the device has grown, as the system has it: 0 not at all, 1 a little, 2 so
/// that it is made to go slower, 3 so that it should be let rest. Android tells it from
/// 11 on.
pub fn heat() -> Option<u8> {
    type Begin = unsafe extern "C" fn() -> *mut c_void;
    type Now = unsafe extern "C" fn(*mut c_void) -> c_int;
    // The one who tells is asked for once, and kept.
    static ASKED: OnceLock<Option<(usize, usize)>> = OnceLock::new();
    let &(who, now) = ASKED
        .get_or_init(|| {
            let begin = newer(c"libandroid.so", c"AThermal_acquireManager");
            let now = newer(c"libandroid.so", c"AThermal_getCurrentThermalStatus");
            if begin.is_null() || now.is_null() {
                return None;
            }
            // SAFETY: the function of that name, which takes nothing.
            let who = unsafe { std::mem::transmute::<*mut c_void, Begin>(begin)() };
            (!who.is_null()).then_some((who as usize, now as usize))
        })
        .as_ref()?;
    // SAFETY: the function of that name, with the one it is to be asked of.
    let state = unsafe { std::mem::transmute::<usize, Now>(now)(who as *mut c_void) };
    // None, light, moderate; severe and worse are all the same here.
    u8::try_from(state).ok().map(|s| s.min(3))
}

// ---- Sound played ---------------------------------------------------------------

#[repr(C)]
struct AStream {
    _private: [u8; 0],
}

#[repr(C)]
struct ABuilder {
    _private: [u8; 0],
}

type Wanted = unsafe extern "C" fn(*mut AStream, *mut c_void, *mut c_void, i32) -> i32;
type Failed = unsafe extern "C" fn(*mut AStream, *mut c_void, i32);

#[link(name = "aaudio")]
extern "C" {
    fn AAudio_createStreamBuilder(out: *mut *mut ABuilder) -> i32;
    fn AAudio_convertResultToText(result: i32) -> *const c_char;
    fn AAudioStreamBuilder_setDirection(builder: *mut ABuilder, direction: i32);
    fn AAudioStreamBuilder_setSampleRate(builder: *mut ABuilder, rate: i32);
    fn AAudioStreamBuilder_setChannelCount(builder: *mut ABuilder, channels: i32);
    fn AAudioStreamBuilder_setFormat(builder: *mut ABuilder, format: i32);
    fn AAudioStreamBuilder_setPerformanceMode(builder: *mut ABuilder, mode: i32);
    fn AAudioStreamBuilder_setDataCallback(builder: *mut ABuilder, callback: Wanted, given: *mut c_void);
    fn AAudioStreamBuilder_setErrorCallback(builder: *mut ABuilder, callback: Failed, given: *mut c_void);
    fn AAudioStreamBuilder_openStream(builder: *mut ABuilder, out: *mut *mut AStream) -> i32;
    fn AAudioStreamBuilder_delete(builder: *mut ABuilder) -> i32;
    fn AAudioStream_requestStart(stream: *mut AStream) -> i32;
    fn AAudioStream_requestStop(stream: *mut AStream) -> i32;
    fn AAudioStream_close(stream: *mut AStream) -> i32;
    fn AAudioStream_getFramesPerBurst(stream: *mut AStream) -> i32;
    fn AAudioStream_setBufferSizeInFrames(stream: *mut AStream, frames: i32) -> i32;
    fn AAudioStream_getBufferSizeInFrames(stream: *mut AStream) -> i32;
    fn AAudioStream_getFramesWritten(stream: *mut AStream) -> i64;
    fn AAudioStream_getTimestamp(stream: *mut AStream, clock: c_int, frame: *mut i64, nanoseconds: *mut i64) -> i32;
}

/// The device's own clock in sample frames at 48 kHz, which is what its sound's times are
/// told in.
#[derive(Clone, Copy)]
struct Clock;

impl Clock {
    fn frames(nanoseconds: i64) -> i64 {
        nanoseconds / 1_000_000 * 48 + nanoseconds % 1_000_000 * 48 / 1_000_000
    }
}

impl ring::Clock for Clock {
    fn now(self) -> i64 {
        let mut now = Moment { seconds: 0, nanoseconds: 0 };
        // SAFETY: a place for the two numbers.
        unsafe { clock_gettime(CLOCK_MONOTONIC, &mut now) };
        Clock::frames(now.seconds * 1_000_000_000 + i64::from(now.nanoseconds))
    }
}

/// What a stream's callbacks read.
struct Given {
    ring: Arc<Ring<Clock>>,
    /// The device it plays to is there no longer (headphones taken off): another is to
    /// be opened.
    gone: AtomicBool,
    /// When its first frame was heard, or would have been, by what the device last said;
    /// NOWHEN before it has said anything.
    began: AtomicI64,
}

const NOWHEN: i64 = i64::MIN;

unsafe extern "C" fn sound_wanted(stream: *mut AStream, given: *mut c_void, out: *mut c_void, count: i32) -> i32 {
    // SAFETY: what the stream was given, alive until the stream is closed; `count` stereo
    // frames of 16 bits, as was asked for; what is asked of the stream here is among what
    // the system allows in this place.
    unsafe {
        let given = &*given.cast::<Given>();
        let next = AAudioStream_getFramesWritten(stream);
        let (mut frame, mut nanoseconds) = (0i64, 0i64);
        let mut began = given.began.load(Ordering::Relaxed);
        if AAudioStream_getTimestamp(stream, CLOCK_MONOTONIC, &mut frame, &mut nanoseconds) == 0 {
            // Each telling is a little off, one to this side and the next to that, and a
            // hair is no reason to leave sound out: taken together, unless it is far off.
            let told = Clock::frames(nanoseconds) - frame;
            began = if began == NOWHEN || (told - began).abs() > 480 { told } else { began + (told - began) / 8 };
            given.began.store(began, Ordering::Relaxed);
        } else if began == NOWHEN {
            // Nothing heard yet: what the device holds goes before.
            began = ring::Clock::now(Clock) + i64::from(AAudioStream_getBufferSizeInFrames(stream)) - next;
        }
        given.ring.hand(std::slice::from_raw_parts_mut(out.cast(), count.max(0) as usize), Some(began + next));
    }
    0
}

unsafe extern "C" fn sound_failed(_: *mut AStream, given: *mut c_void, _: i32) {
    // SAFETY: as above. The stream may not be closed from here: whoever feeds it does.
    unsafe { &*given.cast::<Given>() }.gone.store(true, Ordering::Release);
}

/// A way to the device, opened and not closed yet.
struct Stream {
    stream: *mut AStream,
    given: Arc<Given>,
}

// SAFETY: its functions may be called from any thread; it has one owner.
unsafe impl Send for Stream {}

impl Drop for Stream {
    fn drop(&mut self) {
        // SAFETY: opened by the builder, closed once. Older Androids may still be inside
        // the callback as a stream is closed: they are given a moment to come out.
        unsafe {
            AAudioStream_requestStop(self.stream);
            std::thread::sleep(std::time::Duration::from_millis(20));
            AAudioStream_close(self.stream);
        }
    }
}

fn check(result: i32) -> Result<(), String> {
    if result >= 0 {
        return Ok(());
    }
    // SAFETY: the system's own words, which stay.
    let words = unsafe { AAudio_convertResultToText(result) };
    let words = if words.is_null() { String::new() } else { unsafe { CStr::from_ptr(words) }.to_string_lossy().into_owned() };
    Err(format!("Play sound: {words} ({result})"))
}

impl Stream {
    fn open(ring: Arc<Ring<Clock>>) -> Result<Stream, String> {
        const OUTPUT: i32 = 0;
        const SIXTEEN_BITS: i32 = 1;
        const LOW_LATENCY: i32 = 12;
        let given = Arc::new(Given { ring, gone: AtomicBool::new(false), began: AtomicI64::new(NOWHEN) });
        // SAFETY: a builder made, told and put away here; what the callbacks are given is
        // kept beside the stream and goes after it.
        unsafe {
            let mut builder = null_mut();
            check(AAudio_createStreamBuilder(&mut builder))?;
            AAudioStreamBuilder_setDirection(builder, OUTPUT);
            AAudioStreamBuilder_setSampleRate(builder, 48000);
            AAudioStreamBuilder_setChannelCount(builder, 2);
            AAudioStreamBuilder_setFormat(builder, SIXTEEN_BITS);
            // Heard at once, for a hand on the playhead; that a processor busy with
            // pictures is not heard, the ring sees to.
            AAudioStreamBuilder_setPerformanceMode(builder, LOW_LATENCY);
            let to = Arc::as_ptr(&given).cast_mut().cast::<c_void>();
            AAudioStreamBuilder_setDataCallback(builder, sound_wanted, to);
            AAudioStreamBuilder_setErrorCallback(builder, sound_failed, to);
            let mut stream = null_mut();
            let opened = check(AAudioStreamBuilder_openStream(builder, &mut stream));
            AAudioStreamBuilder_delete(builder);
            opened?;
            // Four of what the device takes at a time: with one, any lateness clicks.
            let burst = AAudioStream_getFramesPerBurst(stream);
            if burst > 0 {
                AAudioStream_setBufferSizeInFrames(stream, burst * 4);
            }
            Ok(Stream { stream, given })
        }
    }

    fn start(&self) -> Result<(), String> {
        // SAFETY: an open stream.
        check(unsafe { AAudioStream_requestStart(self.stream) })
    }
}

/// The device's sound, playing stereo 16-bit sound at 48 kHz (Android converting to the
/// device's own), and through another when what it played to is taken away.
pub struct Speaker {
    playing: Mutex<Option<Stream>>,
    ring: Arc<Ring<Clock>>,
}

impl Speaker {
    /// Ready to play; `since`: in time with a clock that began then.
    pub fn new(since: Option<Instant>) -> Result<Speaker, String> {
        let since = since.map(|t| ring::Clock::now(Clock) - (t.elapsed().as_secs_f64() * 48000.0) as i64);
        let ring = Arc::new(Ring::new(Clock, since));
        Ok(Speaker { playing: Mutex::new(Some(Stream::open(ring.clone())?)), ring })
    }

    /// It plays what it is fed from now on.
    pub fn start(&self) -> Result<(), String> {
        self.playing.lock().unwrap_or_else(|e| e.into_inner()).as_ref().map_or(Ok(()), Stream::start)
    }

    /// Fed by `with` until it holds `ahead` frames more than it has played.
    pub fn feed(&self, ahead: u64, with: &mut dyn FnMut(&mut [i16])) {
        let mut playing = self.playing.lock().unwrap_or_else(|e| e.into_inner());
        if playing.as_ref().is_some_and(|s| s.given.gone.load(Ordering::Acquire)) {
            // What is not heard meanwhile is left out by the ring, where it keeps to a clock.
            drop(playing.take());
            if let Ok(stream) = Stream::open(self.ring.clone()) {
                if stream.start().is_ok() {
                    *playing = Some(stream);
                }
            }
        }
        self.ring.fill(ahead, with);
    }

    /// How many of the frames it was fed have been heard.
    pub fn heard(&self) -> u64 {
        self.ring.heard()
    }
}

impl Drop for Speaker {
    fn drop(&mut self) {
        // Silent from here, and put away beside: the window waits for this.
        if let Some(playing) = self.playing.get_mut().unwrap_or_else(|e| e.into_inner()).take() {
            self.ring.quiet.store(true, Ordering::Relaxed);
            let _ = std::thread::Builder::new().name("sound put away".into()).spawn(move || drop(playing));
        }
    }
}
