//! What is unsafe about Android's own readers and writers of footage and sound: the one
//! that takes a file apart (AMediaExtractor), those that decode and encode (AMediaCodec),
//! and the one a decoder's pictures are handed over in (AImageReader). What is made of
//! them is in native_android.rs.
//!
//! - All of it is had by pointers that are ours alone, given back once (`Drop`), and used
//!   by one thread at a time.
//! - What a function writes to is as long as it is told; what it gives to be read is read
//!   while it is ours.

use std::ffi::{c_char, c_int, c_void, CStr, CString};
use std::os::fd::AsRawFd;
use std::ptr::{null, null_mut, NonNull};
use std::time::{Duration, Instant};

macro_rules! opaque {
    ($($name:ident)*) => { $(#[repr(C)] struct $name { _private: [u8; 0] })* };
}
opaque!(AFormat AExtractor ACodec AReader AImage AWindow);

/// AMediaCodecBufferInfo.
#[repr(C)]
#[derive(Clone, Copy, Default, Debug)]
pub struct Info {
    offset: i32,
    size: i32,
    /// When it is on screen, or heard, in microseconds.
    pub time: i64,
    flags: u32,
}

/// AImageCropRect.
#[repr(C)]
#[derive(Default)]
struct Crop {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
}

#[link(name = "mediandk")]
extern "C" {
    fn AMediaFormat_new() -> *mut AFormat;
    fn AMediaFormat_delete(format: *mut AFormat) -> i32;
    fn AMediaFormat_getInt32(format: *mut AFormat, name: *const c_char, out: *mut i32) -> bool;
    fn AMediaFormat_getInt64(format: *mut AFormat, name: *const c_char, out: *mut i64) -> bool;
    fn AMediaFormat_getFloat(format: *mut AFormat, name: *const c_char, out: *mut f32) -> bool;
    fn AMediaFormat_getString(format: *mut AFormat, name: *const c_char, out: *mut *const c_char) -> bool;
    fn AMediaFormat_getBuffer(format: *mut AFormat, name: *const c_char, out: *mut *mut c_void, size: *mut usize) -> bool;
    fn AMediaFormat_setInt32(format: *mut AFormat, name: *const c_char, value: i32);
    fn AMediaFormat_setFloat(format: *mut AFormat, name: *const c_char, value: f32);
    fn AMediaFormat_setBuffer(format: *mut AFormat, name: *const c_char, value: *const c_void, size: usize);
    fn AMediaFormat_setString(format: *mut AFormat, name: *const c_char, value: *const c_char);

    fn AMediaExtractor_new() -> *mut AExtractor;
    fn AMediaExtractor_delete(extractor: *mut AExtractor) -> i32;
    fn AMediaExtractor_setDataSourceFd(extractor: *mut AExtractor, file: c_int, offset: i64, length: i64) -> i32;
    fn AMediaExtractor_getTrackCount(extractor: *mut AExtractor) -> usize;
    fn AMediaExtractor_getTrackFormat(extractor: *mut AExtractor, track: usize) -> *mut AFormat;
    fn AMediaExtractor_selectTrack(extractor: *mut AExtractor, track: usize) -> i32;
    fn AMediaExtractor_readSampleData(extractor: *mut AExtractor, out: *mut u8, size: usize) -> isize;
    fn AMediaExtractor_getSampleTrackIndex(extractor: *mut AExtractor) -> c_int;
    fn AMediaExtractor_getSampleTime(extractor: *mut AExtractor) -> i64;
    fn AMediaExtractor_advance(extractor: *mut AExtractor) -> bool;
    fn AMediaExtractor_seekTo(extractor: *mut AExtractor, time: i64, how: i32) -> i32;

    fn AMediaCodec_createCodecByName(name: *const c_char) -> *mut ACodec;
    fn AMediaCodec_createDecoderByType(kind: *const c_char) -> *mut ACodec;
    fn AMediaCodec_createEncoderByType(kind: *const c_char) -> *mut ACodec;
    fn AMediaCodec_delete(codec: *mut ACodec) -> i32;
    fn AMediaCodec_configure(codec: *mut ACodec, format: *const AFormat, window: *mut AWindow, crypto: *mut c_void, flags: u32) -> i32;
    fn AMediaCodec_start(codec: *mut ACodec) -> i32;
    fn AMediaCodec_stop(codec: *mut ACodec) -> i32;
    fn AMediaCodec_flush(codec: *mut ACodec) -> i32;
    fn AMediaCodec_getInputBuffer(codec: *mut ACodec, index: usize, size: *mut usize) -> *mut u8;
    fn AMediaCodec_getOutputBuffer(codec: *mut ACodec, index: usize, size: *mut usize) -> *mut u8;
    fn AMediaCodec_dequeueInputBuffer(codec: *mut ACodec, wait: i64) -> isize;
    fn AMediaCodec_queueInputBuffer(codec: *mut ACodec, index: usize, offset: i64, size: usize, time: u64, flags: u32) -> i32;
    fn AMediaCodec_dequeueOutputBuffer(codec: *mut ACodec, info: *mut Info, wait: i64) -> isize;
    fn AMediaCodec_getOutputFormat(codec: *mut ACodec) -> *mut AFormat;
    fn AMediaCodec_releaseOutputBuffer(codec: *mut ACodec, index: usize, render: bool) -> i32;
    fn AMediaCodec_setParameters(codec: *mut ACodec, format: *const AFormat) -> i32;

    fn AImageReader_new(width: i32, height: i32, format: i32, most: i32, out: *mut *mut AReader) -> i32;
    fn AImageReader_delete(reader: *mut AReader);
    fn AImageReader_getWindow(reader: *mut AReader, out: *mut *mut AWindow) -> i32;
    fn AImageReader_acquireNextImage(reader: *mut AReader, out: *mut *mut AImage) -> i32;
    fn AImage_delete(image: *mut AImage);
    fn AImage_getTimestamp(image: *const AImage, out: *mut i64) -> i32;
    fn AImage_getCropRect(image: *const AImage, out: *mut Crop) -> i32;
    fn AImage_getPlanePixelStride(image: *const AImage, plane: c_int, out: *mut i32) -> i32;
    fn AImage_getPlaneRowStride(image: *const AImage, plane: c_int, out: *mut i32) -> i32;
    fn AImage_getPlaneData(image: *const AImage, plane: c_int, out: *mut *mut u8, size: *mut c_int) -> i32;
}

/// A failure of these interfaces, in words.
pub fn failed(operation: &str, status: i32) -> String {
    format!("{operation} (Android error {status})")
}

fn check(status: i32, operation: &str) -> Result<(), String> {
    if status == 0 { Ok(()) } else { Err(failed(operation, status)) }
}

/// AMediaFormat: what a track, a decoder's pictures or an encoder's work is like, by name.
pub struct Format(NonNull<AFormat>);

// SAFETY: its functions may be called from any thread, by one at a time.
unsafe impl Send for Format {}

impl Drop for Format {
    fn drop(&mut self) {
        // SAFETY: ours, given back once.
        unsafe { AMediaFormat_delete(self.0.as_ptr()) };
    }
}

impl Format {
    fn empty() -> Format {
        // SAFETY: made here; it runs out of memory or gives one.
        Format(NonNull::new(unsafe { AMediaFormat_new() }).expect("memory for a format"))
    }

    pub fn new(kind: &CStr) -> Format {
        Format::empty().text(c"mime", kind)
    }

    pub fn whole(&self, name: &CStr) -> Option<i64> {
        let (mut short, mut long) = (0i32, 0i64);
        // SAFETY: a name that ends, and places of the sizes said.
        unsafe {
            if AMediaFormat_getInt32(self.0.as_ptr(), name.as_ptr(), &mut short) {
                return Some(i64::from(short));
            }
            AMediaFormat_getInt64(self.0.as_ptr(), name.as_ptr(), &mut long).then_some(long)
        }
    }

    /// A number however it is kept.
    pub fn number(&self, name: &CStr) -> Option<f64> {
        let mut out = 0f32;
        // SAFETY: as above.
        unsafe { AMediaFormat_getFloat(self.0.as_ptr(), name.as_ptr(), &mut out) }.then_some(f64::from(out)).or_else(|| self.whole(name).map(|v| v as f64))
    }

    pub fn kind(&self) -> String {
        let mut out = null();
        // SAFETY: as above; the words are the format's, copied while it is here.
        unsafe {
            if AMediaFormat_getString(self.0.as_ptr(), c"mime".as_ptr(), &mut out) && !out.is_null() { CStr::from_ptr(out).to_string_lossy().into_owned() } else { String::new() }
        }
    }

    /// The part of a decoder's picture that is seen: left, top, right and bottom, the last
    /// two within it. Told from Android 9 on.
    pub fn seen(&self) -> Option<[i32; 4]> {
        type Rect = unsafe extern "C" fn(*mut AFormat, *const c_char, *mut i32, *mut i32, *mut i32, *mut i32) -> bool;
        let ask = crate::android::newer(c"libmediandk.so", c"AMediaFormat_getRect");
        if ask.is_null() {
            return None;
        }
        let mut r = [0i32; 4];
        let at = r.as_mut_ptr();
        // SAFETY: the function of that name, a name that ends and four places.
        unsafe { std::mem::transmute::<*mut c_void, Rect>(ask)(self.0.as_ptr(), c"crop".as_ptr(), at, at.add(1), at.add(2), at.add(3)) }.then_some(r)
    }

    pub fn bytes(&self, name: &CStr) -> Option<Vec<u8>> {
        let (mut out, mut size) = (null_mut(), 0usize);
        // SAFETY: as above; so many bytes, copied while it is here.
        unsafe { (AMediaFormat_getBuffer(self.0.as_ptr(), name.as_ptr(), &mut out, &mut size) && !out.is_null()).then(|| std::slice::from_raw_parts(out.cast::<u8>(), size).to_vec()) }
    }

    pub fn with(self, name: &CStr, value: i32) -> Format {
        // SAFETY: a name that ends.
        unsafe { AMediaFormat_setInt32(self.0.as_ptr(), name.as_ptr(), value) };
        self
    }

    pub fn with_part(self, name: &CStr, value: f32) -> Format {
        // SAFETY: as above.
        unsafe { AMediaFormat_setFloat(self.0.as_ptr(), name.as_ptr(), value) };
        self
    }

    pub fn with_bytes(self, name: &CStr, value: &[u8]) -> Format {
        // SAFETY: as above; so many bytes, copied.
        unsafe { AMediaFormat_setBuffer(self.0.as_ptr(), name.as_ptr(), value.as_ptr().cast(), value.len()) };
        self
    }

    fn text(self, name: &CStr, value: &CStr) -> Format {
        // SAFETY: as above; the words are copied.
        unsafe { AMediaFormat_setString(self.0.as_ptr(), name.as_ptr(), value.as_ptr()) };
        self
    }
}

/// AMediaExtractor: a file taken apart into what its tracks are made of.
pub struct Parts {
    extractor: NonNull<AExtractor>,
    _file: std::fs::File,
}

// SAFETY: as for a format.
unsafe impl Send for Parts {}

impl Drop for Parts {
    fn drop(&mut self) {
        // SAFETY: ours, given back once.
        unsafe { AMediaExtractor_delete(self.extractor.as_ptr()) };
    }
}

impl Parts {
    pub fn open(path: &str) -> Option<Parts> {
        let file = std::fs::File::open(path).ok()?;
        let length = i64::try_from(file.metadata().ok()?.len()).ok()?;
        // SAFETY: made here; the file stays open beside it.
        unsafe {
            let parts = Parts { extractor: NonNull::new(AMediaExtractor_new())?, _file: file };
            let opened = AMediaExtractor_setDataSourceFd(parts.extractor.as_ptr(), parts._file.as_raw_fd(), 0, length);
            (opened == 0 && AMediaExtractor_getTrackCount(parts.extractor.as_ptr()) > 0).then_some(parts)
        }
    }

    /// Its tracks, by their place.
    pub fn tracks(&self) -> Vec<(usize, Format)> {
        // SAFETY: as many as it says; each format is ours.
        unsafe { (0..AMediaExtractor_getTrackCount(self.extractor.as_ptr())).filter_map(|i| Some((i, Format(NonNull::new(AMediaExtractor_getTrackFormat(self.extractor.as_ptr(), i))?)))).collect() }
    }

    /// The first track whose kind begins so.
    pub fn track(&self, kind: &str) -> Option<(usize, Format)> {
        self.tracks().into_iter().find(|(_, f)| f.kind().starts_with(kind))
    }

    pub fn choose(&self, track: usize) -> Result<(), String> {
        // SAFETY: a track it said it has.
        check(unsafe { AMediaExtractor_selectTrack(self.extractor.as_ptr(), track) }, "Open source media")
    }

    /// On to the last key picture no later than `time` (microseconds).
    pub fn seek(&mut self, time: i64) -> Result<(), String> {
        const BEFORE: i32 = 0;
        // SAFETY: a call.
        check(unsafe { AMediaExtractor_seekTo(self.extractor.as_ptr(), time.max(0), BEFORE) }, "Seek video")
    }

    /// The next piece put into `out`, with its time; None at the end.
    pub fn next(&mut self, out: &mut [u8]) -> Result<Option<(usize, i64)>, String> {
        // SAFETY: no more than `out` holds is written to it.
        unsafe {
            // Before the file's own beginning a time is less than nothing.
            let time = AMediaExtractor_getSampleTime(self.extractor.as_ptr());
            let size = AMediaExtractor_readSampleData(self.extractor.as_ptr(), out.as_mut_ptr(), out.len());
            if size < 0 {
                return if AMediaExtractor_getSampleTrackIndex(self.extractor.as_ptr()) < 0 { Ok(None) } else { Err(failed("Read source media", size as i32)) };
            }
            AMediaExtractor_advance(self.extractor.as_ptr());
            Ok(Some((size as usize, time)))
        }
    }

    /// The times of the pieces from here on, none of them read.
    pub fn times(&mut self, most: usize) -> Vec<i64> {
        let mut out = Vec::new();
        // SAFETY: calls.
        while out.len() < most && unsafe { AMediaExtractor_getSampleTrackIndex(self.extractor.as_ptr()) } >= 0 {
            // SAFETY: as above.
            unsafe {
                out.push(AMediaExtractor_getSampleTime(self.extractor.as_ptr()));
                AMediaExtractor_advance(self.extractor.as_ptr());
            }
        }
        out
    }
}

/// What a codec gives.
pub enum Given {
    /// A piece, by its place: to be given back.
    Piece(usize, Info),
    /// The last was given.
    Ended,
    /// None yet.
    Nothing,
}

/// AMediaCodec: a decoder or an encoder.
pub struct Codec {
    codec: NonNull<ACodec>,
    pub name: String,
}

// SAFETY: its functions may be called from any thread. Each of them is safe beside the
// others by itself: the codec keeps a lock of its own.
unsafe impl Send for Codec {}
unsafe impl Sync for Codec {}

impl Drop for Codec {
    fn drop(&mut self) {
        // SAFETY: ours, given back once.
        unsafe {
            AMediaCodec_stop(self.codec.as_ptr());
            AMediaCodec_delete(self.codec.as_ptr());
        }
    }
}

const END: u32 = 4;
const KEY: u32 = 1;
const CONFIG: u32 = 2;

impl Codec {
    fn of(codec: *mut ACodec) -> Option<Codec> {
        type Name = unsafe extern "C" fn(*mut ACodec, *mut *mut c_char) -> i32;
        type Release = unsafe extern "C" fn(*mut ACodec, *mut c_char);
        let codec = NonNull::new(codec)?;
        let (tell, release) = (crate::android::newer(c"libmediandk.so", c"AMediaCodec_getName"), crate::android::newer(c"libmediandk.so", c"AMediaCodec_releaseName"));
        let mut name = String::new();
        if !tell.is_null() && !release.is_null() {
            let mut words = null_mut();
            // SAFETY: the functions of those names; the words are copied and given back.
            unsafe {
                if std::mem::transmute::<*mut c_void, Name>(tell)(codec.as_ptr(), &mut words) == 0 && !words.is_null() {
                    name = CStr::from_ptr(words).to_string_lossy().into_owned();
                    std::mem::transmute::<*mut c_void, Release>(release)(codec.as_ptr(), words);
                }
            }
        }
        Some(Codec { codec, name })
    }

    /// The device's own for this kind of footage or sound; None where it has none.
    pub fn decoder(kind: &str) -> Option<Codec> {
        let kind = CString::new(kind).ok()?;
        // SAFETY: words that end.
        Codec::of(unsafe { AMediaCodec_createDecoderByType(kind.as_ptr()) })
    }

    pub fn encoder(kind: &CStr) -> Option<Codec> {
        // SAFETY: as above.
        Codec::of(unsafe { AMediaCodec_createEncoderByType(kind.as_ptr()) })
    }

    pub fn named(name: &str) -> Option<Codec> {
        let name = CString::new(name).ok()?;
        // SAFETY: as above.
        Codec::of(unsafe { AMediaCodec_createCodecByName(name.as_ptr()) })
    }

    /// Whether it works on the processor: one of those Android itself brings.
    pub fn is_software(&self) -> bool {
        self.name.starts_with("c2.android.") || self.name.starts_with("OMX.google.")
    }

    /// Made ready and begun: its pictures given to `screen`, or everything to be read here.
    pub fn begin(&self, format: &Format, screen: Option<&Screen>, encodes: bool) -> Result<(), String> {
        let window = screen.map_or(null_mut(), |s| s.window);
        // SAFETY: a format; a window that outlives what is given to it (native_android.rs
        // keeps the two together, the codec put away first).
        unsafe {
            check(AMediaCodec_configure(self.codec.as_ptr(), format.0.as_ptr(), window, null_mut(), u32::from(encodes)), "Set up the codec")?;
            check(AMediaCodec_start(self.codec.as_ptr()), "Start the codec")
        }
    }

    /// Everything on its way through it forgotten.
    pub fn flush(&self) -> Result<(), String> {
        // SAFETY: a call.
        check(unsafe { AMediaCodec_flush(self.codec.as_ptr()) }, "Seek video")
    }

    /// The next picture is to be a key.
    pub fn key_next(&self) {
        let wish = Format::empty().with(c"request-sync", 0);
        // SAFETY: a format.
        unsafe { AMediaCodec_setParameters(self.codec.as_ptr(), wish.0.as_ptr()) };
    }

    /// Room for a piece, if there is any within `wait`: `fill` puts it in and says how long
    /// it is and its time, or None when there are no more. False without room.
    pub fn put(&self, wait: Duration, fill: &mut dyn FnMut(&mut [u8]) -> Result<Option<(usize, i64)>, String>) -> Result<bool, String> {
        // SAFETY: a buffer the codec gave by its place, as long as it says, ours until it
        // is given back; no more of it is said to be filled than there is.
        unsafe {
            let index = AMediaCodec_dequeueInputBuffer(self.codec.as_ptr(), wait.as_micros() as i64);
            if index < 0 {
                return if index == -1 { Ok(false) } else { Err(failed("Feed the codec", index as i32)) };
            }
            let mut size = 0usize;
            let buffer = AMediaCodec_getInputBuffer(self.codec.as_ptr(), index as usize, &mut size);
            if buffer.is_null() {
                return Err("Feed the codec: it gave no room".into());
            }
            let filled = fill(std::slice::from_raw_parts_mut(buffer, size));
            let (length, time, flags) = match &filled {
                Ok(Some((length, time))) => ((*length).min(size), *time, 0),
                _ => (0, 0, END),
            };
            let queued = AMediaCodec_queueInputBuffer(self.codec.as_ptr(), index as usize, 0, length, time as u64, flags);
            filled?;
            check(queued, "Feed the codec")?;
            Ok(true)
        }
    }

    /// What it has ready within `wait`.
    pub fn take(&self, wait: Duration) -> Result<Given, String> {
        let until = Instant::now() + wait;
        loop {
            let mut info = Info::default();
            let left = until.saturating_duration_since(Instant::now());
            // SAFETY: a place for what is told of the piece.
            let index = unsafe { AMediaCodec_dequeueOutputBuffer(self.codec.as_ptr(), &mut info, left.as_micros() as i64) };
            match index {
                0.. if info.flags & END != 0 && info.size == 0 => {
                    self.release(index as usize, false);
                    return Ok(Given::Ended);
                }
                0.. => return Ok(Given::Piece(index as usize, info)),
                // Its format or its buffers are others: asked for where they are needed.
                -3 | -2 => {}
                -1 => return Ok(Given::Nothing),
                _ => return Err(failed("Read from the codec", index as i32)),
            }
        }
    }

    /// Given back: shown on the screen it was begun with, or not at all.
    pub fn release(&self, index: usize, show: bool) -> bool {
        // SAFETY: a place it gave.
        unsafe { AMediaCodec_releaseOutputBuffer(self.codec.as_ptr(), index, show) == 0 }
    }

    /// What `with` makes of a piece's bytes.
    pub fn look<R>(&self, index: usize, info: &Info, with: impl FnOnce(&[u8]) -> R) -> Option<R> {
        let mut size = 0usize;
        // SAFETY: a buffer it gave by its place, as long as it says, ours until given back.
        unsafe {
            let buffer = AMediaCodec_getOutputBuffer(self.codec.as_ptr(), index, &mut size);
            let (from, length) = (usize::try_from(info.offset).ok()?, usize::try_from(info.size).ok()?);
            // A decoder's buffer is said to begin where the piece does already.
            let from = if from + length <= size { from } else { 0 };
            (!buffer.is_null() && from + length <= size).then(|| with(std::slice::from_raw_parts(buffer.add(from), length)))
        }
    }

    /// What it takes is to be like this. Told from Android 9 on.
    pub fn takes(&self) -> Option<Format> {
        type Ask = unsafe extern "C" fn(*mut ACodec) -> *mut AFormat;
        let ask = crate::android::newer(c"libmediandk.so", c"AMediaCodec_getInputFormat");
        // SAFETY: the function of that name; the format is ours.
        (!ask.is_null()).then(|| NonNull::new(unsafe { std::mem::transmute::<*mut c_void, Ask>(ask)(self.codec.as_ptr()) }).map(Format))?
    }

    /// What it gives is like this.
    pub fn format(&self) -> Option<Format> {
        // SAFETY: the format is ours.
        NonNull::new(unsafe { AMediaCodec_getOutputFormat(self.codec.as_ptr()) }).map(Format)
    }
}

impl Info {
    pub fn is_key(&self) -> bool {
        self.flags & KEY != 0
    }
    /// Not a picture, but how they are coded.
    pub fn is_config(&self) -> bool {
        self.flags & CONFIG != 0
    }
    /// None comes after it.
    pub fn is_last(&self) -> bool {
        self.flags & END != 0
    }
}

/// AImageReader: where a decoder's pictures are looked at.
pub struct Screen {
    reader: NonNull<AReader>,
    window: *mut AWindow,
}

// SAFETY: its functions may be called from any thread, by one at a time.
unsafe impl Send for Screen {}

impl Drop for Screen {
    fn drop(&mut self) {
        // SAFETY: ours, given back once; its window goes with it.
        unsafe { AImageReader_delete(self.reader.as_ptr()) };
    }
}

/// A plane of a picture: its bytes from its first sample on, how far apart its rows are,
/// and its samples in a row.
pub struct Plane<'a> {
    pub bytes: &'a [u8],
    pub stride: usize,
    pub step: usize,
}

/// Blue's samples and red's by turns, blue first, where they lie so.
pub fn by_turns<'a>(blue: &Plane<'a>, red: &Plane<'a>) -> Option<&'a [u8]> {
    let beside = std::ptr::eq(blue.bytes.as_ptr().wrapping_add(1), red.bytes.as_ptr());
    // SAFETY: each byte of it is in one of the two, which are parts of one picture's memory.
    (beside && blue.step == 2 && red.step == 2 && blue.stride == red.stride).then(|| unsafe { std::slice::from_raw_parts(blue.bytes.as_ptr(), blue.bytes.len().max(red.bytes.len() + 1)) })
}

impl Screen {
    /// For pictures so large, in planes of eight bits, a chroma sample to two pixels by two.
    pub fn new(width: u32, height: u32) -> Result<Screen, String> {
        const YUV_420_888: i32 = 0x23;
        let (mut reader, mut window) = (null_mut(), null_mut());
        // SAFETY: places for the two; the window is the reader's.
        unsafe {
            check(AImageReader_new(width as i32, height as i32, YUV_420_888, 3, &mut reader), "Read video pixels")?;
            let mut screen = Screen { reader: NonNull::new(reader).ok_or("Read video pixels")?, window: null_mut() };
            check(AImageReader_getWindow(screen.reader.as_ptr(), &mut window), "Read video pixels")?;
            screen.window = window;
            Ok(screen)
        }
    }

    /// What `with` makes of the picture shown for `time` (microseconds), once it has come:
    /// its planes -- luma, blue, red -- and which part of them is seen (x, y, width,
    /// height).
    pub fn look<R>(&self, time: i64, with: impl FnOnce([Plane; 3], (usize, usize, usize, usize)) -> R) -> Result<R, String> {
        const NONE_YET: i32 = -30001;
        struct Owned(*mut AImage);
        impl Drop for Owned {
            fn drop(&mut self) {
                // SAFETY: had below, given back once.
                unsafe { AImage_delete(self.0) };
            }
        }
        let since = Instant::now();
        loop {
            let mut image = null_mut();
            // SAFETY: a place for the picture, which is ours then.
            let status = unsafe { AImageReader_acquireNextImage(self.reader.as_ptr(), &mut image) };
            if status == NONE_YET || (status == 0 && image.is_null()) {
                let waited = since.elapsed();
                if waited > Duration::from_secs(3) {
                    return Err("Read video pixels: none came".into());
                }
                std::thread::sleep(if waited < Duration::from_millis(5) { Duration::from_micros(150) } else { Duration::from_millis(1) });
                continue;
            }
            check(status, "Read video pixels")?;
            let image = Owned(image);
            let mut shown = 0i64;
            // SAFETY: places for a number; planes the picture says it has, their bytes read
            // while it is ours.
            unsafe {
                // One left over from before a seek.
                if AImage_getTimestamp(image.0, &mut shown) == 0 && shown < time * 1000 {
                    continue;
                }
                let mut crop = Crop::default();
                check(AImage_getCropRect(image.0, &mut crop), "Read video pixels")?;
                let part = |v: i32| usize::try_from(v).unwrap_or(0);
                let seen = (part(crop.left), part(crop.top), part(crop.right - crop.left), part(crop.bottom - crop.top));
                let plane = |i: c_int| -> Result<Plane, String> {
                    let (mut bytes, mut size, mut stride, mut step) = (null_mut(), 0, 0, 0);
                    check(AImage_getPlaneData(image.0, i, &mut bytes, &mut size), "Read video pixels")?;
                    check(AImage_getPlaneRowStride(image.0, i, &mut stride), "Read video pixels")?;
                    check(AImage_getPlanePixelStride(image.0, i, &mut step), "Read video pixels")?;
                    if bytes.is_null() || size <= 0 || stride <= 0 || step <= 0 {
                        return Err("Read video pixels: a plane without any".into());
                    }
                    Ok(Plane { bytes: std::slice::from_raw_parts(bytes, size as usize), stride: stride as usize, step: step as usize })
                };
                return Ok(with([plane(0)?, plane(1)?, plane(2)?], seen));
            }
        }
    }
}

/// A picture file through Android's own decoder, which knows HEIC and AVIF beside others:
/// its size and its pixels (red first, colours premultiplied), upright, in sRGB; or, not
/// `drawn`, the size alone, with no more read than tells that. Android has it for a library
/// from 11 on; None before, or where it cannot read the file.
pub fn picture_file(path: &str, most: i64, drawn: bool) -> Option<(u32, u32, Vec<u8>)> {
    let file = std::fs::File::open(path).ok()?;
    let library = c"libjnigraphics.so";
    macro_rules! had {
        ($name:literal, $kind:ty) => {{
            let f = crate::android::newer(library, $name);
            if f.is_null() {
                return None;
            }
            // SAFETY: the function of that name, as the system's headers have it.
            unsafe { std::mem::transmute::<*mut c_void, $kind>(f) }
        }};
    }
    type Made = unsafe extern "C" fn(c_int, *mut *mut c_void) -> c_int;
    type Told = unsafe extern "C" fn(*mut c_void, i32) -> c_int;
    type Head = unsafe extern "C" fn(*const c_void) -> *const c_void;
    type Size = unsafe extern "C" fn(*const c_void) -> i32;
    type Stride = unsafe extern "C" fn(*mut c_void) -> usize;
    type Decode = unsafe extern "C" fn(*mut c_void, *mut c_void, usize, usize) -> c_int;
    let make = had!(c"AImageDecoder_createFromFd", Made);
    let delete = had!(c"AImageDecoder_delete", unsafe extern "C" fn(*mut c_void));
    let as_format = had!(c"AImageDecoder_setAndroidBitmapFormat", Told);
    let in_space = had!(c"AImageDecoder_setDataSpace", Told);
    let head = had!(c"AImageDecoder_getHeaderInfo", Head);
    let width = had!(c"AImageDecoderHeaderInfo_getWidth", Size);
    let height = had!(c"AImageDecoderHeaderInfo_getHeight", Size);
    let stride = had!(c"AImageDecoder_getMinimumStride", Stride);
    let decode = had!(c"AImageDecoder_decodeImage", Decode);
    const RGBA_8888: i32 = 1;
    const SRGB: i32 = 142_671_872;
    // SAFETY: a decoder made here and given back; the pixels go where there is room for as
    // many rows of as many bytes as it says.
    unsafe {
        let mut decoder = null_mut();
        if make(file.as_raw_fd(), &mut decoder) != 0 || decoder.is_null() {
            return None;
        }
        let made = (|| {
            if as_format(decoder, RGBA_8888) != 0 {
                return None;
            }
            in_space(decoder, SRGB);
            let info = head(decoder);
            let (w, h) = (u32::try_from(width(info)).ok()?, u32::try_from(height(info)).ok()?);
            if w == 0 || h == 0 || i64::from(w) * i64::from(h) > most {
                return None;
            }
            if !drawn {
                return Some((w, h, Vec::new()));
            }
            let row = stride(decoder);
            let mut rows = vec![0u8; row * h as usize];
            if decode(decoder, rows.as_mut_ptr().cast(), row, rows.len()) != 0 {
                return None;
            }
            let own = w as usize * 4;
            if row != own {
                rows = rows.chunks_exact(row).flat_map(|r| &r[..own]).copied().collect();
            }
            Some((w, h, rows))
        })();
        delete(decoder);
        made
    }
}

/// A program of the tests is no app: that the codecs, which live in a process of the
/// system's, may call back into this one, it has to say itself.
#[cfg(test)]
pub fn answered() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        let begin = crate::android::newer(c"libbinder_ndk.so", c"ABinderProcess_startThreadPool");
        if !begin.is_null() {
            // SAFETY: the function of that name, which takes nothing.
            unsafe { std::mem::transmute::<*mut c_void, unsafe extern "C" fn()>(begin)() };
        }
    });
}
