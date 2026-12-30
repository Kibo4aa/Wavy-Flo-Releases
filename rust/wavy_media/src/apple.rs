//! What the footage readers, the movie writer, the picture reader and the
//! sound device ask of macOS: AVFoundation's classes and the C interfaces of
//! CoreMedia, CoreVideo, VideoToolbox, ImageIO and AudioToolbox, declared by hand (no crate in the
//! lock file knows them) and wrapped here once, so that nothing outside this
//! file is unsafe.
//!
//! Why the wrapping holds:
//!
//! - What the system hands over with a reference of its own ("Create" or
//!   "copy" in the name) is kept in a `CFRetained` or a `Retained`, which
//!   gives the reference back once; what it only lends ("Get") is used on the
//!   spot or given a reference first.
//! - A thread of Rust's has no autorelease pool, and what AVFoundation makes
//!   on the way would pile up until the program ends: every call into it is
//!   made inside a pool of its own ([`pooled`]).
//! - AVFoundation throws at what it is not told properly, and an exception
//!   ends the program. So its settings here are constants it is known to take
//!   for that kind of track, an input or output is added only when it says it
//!   can be, a sample is appended only to an input that is ready, and nothing
//!   is asked of a writer that is not writing.
//! - The encoder and the sound device call back from threads of their own.
//!   What they are given to call with lives until they have been stopped for
//!   good (their `Drop`), and is shared through locks and atomics only.

use std::collections::VecDeque;
use std::ffi::c_void;
use std::ptr::{null, null_mut, NonNull};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use block2::RcBlock;
use objc2::encode::{Encode, Encoding, RefEncode};
use objc2::rc::{autoreleasepool, Retained};
use objc2::runtime::AnyObject;
use objc2::{class, msg_send};
use objc2_core_foundation::{CFBoolean, CFDictionary, CFNumber, CFRetained, CFString, CFType, CFURL};

use crate::ring::{Clock as _, Ring};

/// A failure of the C interfaces, in words.
pub fn failed(operation: &str, status: i32) -> String {
    format!("{operation} ({} error {status})", if cfg!(target_os = "macos") { "macOS" } else { "iOS" })
}

fn check(status: i32, operation: &str) -> Result<(), String> {
    if status == 0 {
        Ok(())
    } else {
        Err(failed(operation, status))
    }
}

/// Four letters as Apple's formats are named.
pub const fn code(name: &[u8; 4]) -> u32 {
    u32::from_be_bytes(*name)
}

/// Luma and chroma in two planes: 4:2:0 and 4:2:2, video's range and all of it.
pub const VIDEO_420: u32 = code(b"420v");
pub const FULL_420: u32 = code(b"420f");
pub const VIDEO_422: u32 = code(b"422v");
pub const FULL_422: u32 = code(b"422f");
/// Blue, green, red and alpha.
pub const BGRA: u32 = code(b"BGRA");

fn pooled<T>(work: impl FnOnce() -> T) -> T {
    autoreleasepool(|_| work())
}

// ---- Times ----------------------------------------------------------------------

/// CMTime: a whole number of parts of a second.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct Time {
    value: i64,
    scale: i32,
    flags: u32,
    epoch: i64,
}

/// CMTimeRange.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
struct TimeRange {
    start: Time,
    length: Time,
}

/// CMTimeMapping: a stretch of the samples' own time, and where on the
/// track's clock an edit list puts it.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
struct Edit {
    samples: TimeRange,
    track: TimeRange,
}

// SAFETY: the C structures' own layouts, as the Objective-C compiler names them.
unsafe impl Encode for Time {
    const ENCODING: Encoding = Encoding::Struct("?", &[i64::ENCODING, i32::ENCODING, u32::ENCODING, i64::ENCODING]);
}
// SAFETY: as above.
unsafe impl Encode for TimeRange {
    const ENCODING: Encoding = Encoding::Struct("?", &[Time::ENCODING, Time::ENCODING]);
}
// SAFETY: as above.
unsafe impl Encode for Edit {
    const ENCODING: Encoding = Encoding::Struct("?", &[TimeRange::ENCODING, TimeRange::ENCODING]);
}

impl Time {
    /// kCMTimePositiveInfinity, and a time that says nothing (kCMTimeInvalid).
    const FOREVER: Time = Time { value: 0, scale: 0, flags: 1 | 4, epoch: 0 };
    const NONE: Time = Time { value: 0, scale: 0, flags: 0, epoch: 0 };
    pub const ZERO: Time = Time::new(0, 1);

    /// `value` parts of a second cut in `scale`.
    pub const fn new(value: i64, scale: i32) -> Time {
        Time { value, scale, flags: 1, epoch: 0 }
    }

    /// Whether it is a moment: valid, and neither infinite nor unknown.
    fn is_moment(&self) -> bool {
        self.flags & 1 != 0 && self.flags & 0x1c == 0 && self.scale > 0
    }

    /// In whole steps of 100 ns, the part of one left over dropped: a picture
    /// is then never said to start after the time its frame is asked for at.
    pub fn ticks(&self) -> Option<i64> {
        self.is_moment().then(|| (i128::from(self.value) * 10_000_000).div_euclid(i128::from(self.scale)) as i64)
    }

    pub fn from_ticks(ticks: i64) -> Time {
        Time::new(ticks, 10_000_000)
    }

    /// The nearest whole sample at `rate` a second.
    fn samples(&self, rate: f64) -> Option<i64> {
        self.is_moment().then(|| (self.value as f64 * (rate / f64::from(self.scale))).round() as i64)
    }
}

// ---- The C interfaces -----------------------------------------------------------

/// CMSampleBuffer and CMFormatDescription, known by their pointers only.
#[repr(C)]
struct SampleBuffer([u8; 0]);
#[repr(C)]
struct FormatDescription([u8; 0]);

// SAFETY: the names the Objective-C compiler gives pointers to them.
unsafe impl RefEncode for SampleBuffer {
    const ENCODING_REF: Encoding = Encoding::Pointer(&Encoding::Struct("opaqueCMSampleBuffer", &[]));
}
// SAFETY: as above.
unsafe impl RefEncode for FormatDescription {
    const ENCODING_REF: Encoding = Encoding::Pointer(&Encoding::Struct("opaqueCMFormatDescription", &[]));
}

/// AudioStreamBasicDescription.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
struct SoundFormat {
    rate: f64,
    format: u32,
    flags: u32,
    bytes_per_packet: u32,
    frames_per_packet: u32,
    bytes_per_frame: u32,
    channels: u32,
    bits: u32,
    reserved: u32,
}

impl SoundFormat {
    /// Samples one after another, uncompressed: 16-bit whole numbers, or floats.
    fn plain(rate: f64, channels: u32, float: bool) -> SoundFormat {
        // kAudioFormatFlagIsFloat or IsSignedInteger, and IsPacked.
        let (bytes, flags) = if float { (4, 1 | 8) } else { (2, 4 | 8) };
        SoundFormat {
            rate,
            format: code(b"lpcm"),
            flags,
            bytes_per_packet: bytes * channels,
            frames_per_packet: 1,
            bytes_per_frame: bytes * channels,
            channels,
            bits: bytes * 8,
            reserved: 0,
        }
    }
}

/// AudioBufferList with its one buffer, which is all interleaved sound has.
#[repr(C)]
struct SoundBuffers {
    count: u32,
    first: SoundBuffer,
}

/// AudioBuffer.
#[repr(C)]
struct SoundBuffer {
    channels: u32,
    bytes: u32,
    data: *mut c_void,
}

impl SoundBuffers {
    /// Two channels one after the other in `bytes` bytes at `data`.
    fn stereo(data: *mut c_void, bytes: usize) -> SoundBuffers {
        SoundBuffers { count: 1, first: SoundBuffer { channels: 2, bytes: bytes as u32, data } }
    }
}

/// CGRect.
#[repr(C)]
struct Rect {
    x: f64,
    y: f64,
    width: f64,
    height: f64,
}

type Converter = *mut c_void;
type OutputCallback = extern "C" fn(*mut c_void, *mut c_void, i32, u32, *mut SampleBuffer);
type FeedCallback = extern "C" fn(Converter, *mut u32, *mut SoundBuffers, *mut c_void, *mut c_void) -> i32;

#[link(name = "CoreMedia", kind = "framework")]
extern "C" {
    static kCMFormatDescriptionExtension_YCbCrMatrix: &'static CFString;
    static kCMFormatDescriptionExtension_FullRangeVideo: &'static CFString;
    static kCMFormatDescriptionExtension_ChromaLocationTopField: &'static CFString;
    fn CMTimeMapTimeFromRangeToRange(time: Time, from: TimeRange, to: TimeRange) -> Time;
    fn CMTimeCompare(a: Time, b: Time) -> i32;
    fn CMSampleBufferGetImageBuffer(sample: *mut SampleBuffer) -> *mut c_void;
    fn CMSampleBufferGetDataBuffer(sample: *mut SampleBuffer) -> *mut c_void;
    fn CMSampleBufferGetFormatDescription(sample: *mut SampleBuffer) -> *mut FormatDescription;
    fn CMSampleBufferGetPresentationTimeStamp(sample: *mut SampleBuffer) -> Time;
    fn CMAudioSampleBufferCreateReadyWithPacketDescriptions(
        allocator: *const c_void,
        data: *mut c_void,
        format: *mut FormatDescription,
        count: isize,
        start: Time,
        packets: *const c_void,
        out: *mut *mut SampleBuffer,
    ) -> i32;
    fn CMBlockBufferCreateWithMemoryBlock(
        allocator: *const c_void,
        memory: *mut c_void,
        length: usize,
        block_allocator: *const c_void,
        source: *const c_void,
        offset: usize,
        data_length: usize,
        flags: u32,
        out: *mut *mut c_void,
    ) -> i32;
    fn CMBlockBufferReplaceDataBytes(from: *const c_void, block: *mut c_void, offset: usize, length: usize) -> i32;
    fn CMBlockBufferCopyDataBytes(block: *mut c_void, offset: usize, length: usize, to: *mut c_void) -> i32;
    fn CMBlockBufferGetDataLength(block: *mut c_void) -> usize;
    fn CMAudioFormatDescriptionCreate(
        allocator: *const c_void,
        format: *const SoundFormat,
        layout_size: usize,
        layout: *const c_void,
        cookie_size: usize,
        cookie: *const c_void,
        extensions: *const c_void,
        out: *mut *mut FormatDescription,
    ) -> i32;
    fn CMAudioFormatDescriptionGetStreamBasicDescription(format: *mut FormatDescription) -> *const SoundFormat;
    fn CMVideoFormatDescriptionGetCleanAperture(format: *mut FormatDescription, from_top: u8) -> Rect;
    fn CMVideoFormatDescriptionGetDimensions(format: *mut FormatDescription) -> Size;
    fn CMFormatDescriptionGetExtension(format: *mut FormatDescription, key: &CFString) -> *const CFType;
    fn CMFormatDescriptionGetMediaSubType(format: *mut FormatDescription) -> u32;
}

/// CMVideoDimensions.
#[repr(C)]
struct Size {
    width: i32,
    height: i32,
}

#[link(name = "CoreVideo", kind = "framework")]
extern "C" {
    static kCVPixelBufferPixelFormatTypeKey: &'static CFString;
    static kCVImageBufferColorPrimaries_ITU_R_709_2: &'static CFString;
    static kCVImageBufferTransferFunction_ITU_R_709_2: &'static CFString;
    static kCVImageBufferYCbCrMatrix_ITU_R_709_2: &'static CFString;
    static kCVImageBufferYCbCrMatrix_ITU_R_601_4: &'static CFString;
    static kCVImageBufferYCbCrMatrix_ITU_R_2020: &'static CFString;
    static kCVImageBufferChromaLocation_Left: &'static CFString;
    fn CVPixelBufferPoolCreatePixelBuffer(allocator: *const c_void, pool: *mut c_void, out: *mut *mut c_void) -> i32;
    fn CVPixelBufferLockBaseAddress(pixels: *mut c_void, flags: u64) -> i32;
    fn CVPixelBufferUnlockBaseAddress(pixels: *mut c_void, flags: u64) -> i32;
    fn CVPixelBufferGetPixelFormatType(pixels: *mut c_void) -> u32;
    fn CVPixelBufferGetPlaneCount(pixels: *mut c_void) -> usize;
    fn CVPixelBufferGetWidth(pixels: *mut c_void) -> usize;
    fn CVPixelBufferGetHeight(pixels: *mut c_void) -> usize;
    fn CVPixelBufferGetBaseAddress(pixels: *mut c_void) -> *mut u8;
    fn CVPixelBufferGetBytesPerRow(pixels: *mut c_void) -> usize;
    fn CVPixelBufferGetBaseAddressOfPlane(pixels: *mut c_void, plane: usize) -> *mut u8;
    fn CVPixelBufferGetBytesPerRowOfPlane(pixels: *mut c_void, plane: usize) -> usize;
    fn CVPixelBufferGetWidthOfPlane(pixels: *mut c_void, plane: usize) -> usize;
    fn CVPixelBufferGetHeightOfPlane(pixels: *mut c_void, plane: usize) -> usize;
}

#[link(name = "VideoToolbox", kind = "framework")]
extern "C" {
    #[cfg(target_os = "macos")]
    static kVTVideoEncoderSpecification_EnableHardwareAcceleratedVideoEncoder: &'static CFString;
    static kVTCompressionPropertyKey_ProfileLevel: &'static CFString;
    static kVTProfileLevel_H264_High_AutoLevel: &'static CFString;
    static kVTProfileLevel_HEVC_Main_AutoLevel: &'static CFString;
    static kVTCompressionPropertyKey_AverageBitRate: &'static CFString;
    static kVTCompressionPropertyKey_ExpectedFrameRate: &'static CFString;
    static kVTCompressionPropertyKey_RealTime: &'static CFString;
    static kVTCompressionPropertyKey_AllowFrameReordering: &'static CFString;
    static kVTCompressionPropertyKey_AllowOpenGOP: &'static CFString;
    static kVTCompressionPropertyKey_MaxKeyFrameInterval: &'static CFString;
    static kVTCompressionPropertyKey_ColorPrimaries: &'static CFString;
    static kVTCompressionPropertyKey_TransferFunction: &'static CFString;
    static kVTCompressionPropertyKey_YCbCrMatrix: &'static CFString;
    static kVTEncodeFrameOptionKey_ForceKeyFrame: &'static CFString;
    fn VTCompressionSessionCreate(
        allocator: *const c_void,
        width: i32,
        height: i32,
        codec: u32,
        encoder: *const c_void,
        source: *const c_void,
        data_allocator: *const c_void,
        callback: OutputCallback,
        given: *mut c_void,
        out: *mut *mut c_void,
    ) -> i32;
    fn VTSessionSetProperty(session: *mut c_void, key: &CFString, value: &CFType) -> i32;
    fn VTCompressionSessionPrepareToEncodeFrames(session: *mut c_void) -> i32;
    fn VTCompressionSessionGetPixelBufferPool(session: *mut c_void) -> *mut c_void;
    fn VTCompressionSessionEncodeFrame(
        session: *mut c_void,
        pixels: *mut c_void,
        start: Time,
        length: Time,
        properties: *const c_void,
        frame: *mut c_void,
        flags: *mut u32,
    ) -> i32;
    fn VTCompressionSessionCompleteFrames(session: *mut c_void, until: Time) -> i32;
    fn VTCompressionSessionInvalidate(session: *mut c_void);
    fn VTIsHardwareDecodeSupported(codec: u32) -> u8;
}

#[link(name = "AudioToolbox", kind = "framework")]
extern "C" {
    fn AudioConverterNew(from: *const SoundFormat, to: *const SoundFormat, out: *mut Converter) -> i32;
    fn AudioConverterDispose(converter: Converter) -> i32;
    fn AudioConverterSetProperty(converter: Converter, property: u32, size: u32, value: *const c_void) -> i32;
    fn AudioConverterFillComplexBuffer(
        converter: Converter,
        feed: FeedCallback,
        given: *mut c_void,
        packets: *mut u32,
        out: *mut SoundBuffers,
        descriptions: *mut c_void,
    ) -> i32;
}

// Strings of Objective-C's are CoreFoundation's own, seen from the other side.
#[link(name = "AVFoundation", kind = "framework")]
extern "C" {
    static AVMediaTypeVideo: &'static CFString;
    static AVMediaTypeAudio: &'static CFString;
    static AVFileTypeMPEG4: &'static CFString;
    static AVURLAssetPreferPreciseDurationAndTimingKey: &'static CFString;
    static AVFormatIDKey: &'static CFString;
    static AVSampleRateKey: &'static CFString;
    static AVNumberOfChannelsKey: &'static CFString;
    static AVEncoderBitRateKey: &'static CFString;
    static AVLinearPCMBitDepthKey: &'static CFString;
    static AVLinearPCMIsFloatKey: &'static CFString;
    static AVLinearPCMIsBigEndianKey: &'static CFString;
    static AVLinearPCMIsNonInterleaved: &'static CFString;
}

/// An object of CoreFoundation's kind that came with a reference for us.
///
/// # Safety
/// `raw` is null or such an object, its reference ours to give back.
unsafe fn owned<T>(raw: *mut T) -> Option<CFRetained<CFType>> {
    NonNull::new(raw.cast::<CFType>()).map(|p| CFRetained::from_raw(p))
}

/// The same, only lent: it gets a reference of its own.
///
/// # Safety
/// `raw` is null or an object alive now.
unsafe fn lent<T>(raw: *mut T) -> Option<CFRetained<CFType>> {
    NonNull::new(raw.cast::<CFType>()).map(|p| CFRetained::retain(p))
}

fn raw<T>(object: &CFRetained<CFType>) -> *mut T {
    CFRetained::as_ptr(object).as_ptr().cast()
}

type Settings = CFRetained<CFDictionary<CFString, CFType>>;

fn settings(pairs: &[(&CFString, &CFType)]) -> Settings {
    let (keys, values): (Vec<&CFString>, Vec<&CFType>) = pairs.iter().copied().unzip();
    CFDictionary::from_slices(&keys, &values)
}

fn dictionary(s: &Settings) -> *const c_void {
    CFRetained::as_ptr(s).as_ptr() as *const c_void
}

/// A CoreFoundation object as the Objective-C one it also is.
fn object<T: AsRef<AnyObject> + ?Sized>(of: &T) -> &AnyObject {
    of.as_ref()
}

/// An NSError in words: what it says, and its number for looking up.
///
/// # Safety
/// `error` is null or an NSError alive now.
unsafe fn said(error: *mut AnyObject) -> String {
    let Some(error) = error.as_ref() else { return "macOS does not say why".into() };
    let number: isize = msg_send![error, code];
    let words: *mut AnyObject = msg_send![error, localizedDescription];
    // An NSString is a CFString.
    let words = words.cast::<CFString>().as_ref().map(ToString::to_string).unwrap_or_default();
    format!("{words} (macOS error {number})")
}

// ---- Samples and pixels ---------------------------------------------------------

/// CMSampleBuffer: a picture or a stretch of sound, with its time.
pub struct Sample(CFRetained<CFType>);

// SAFETY: a sample buffer is not changed once made; its count of references
// is kept atomically. The encoder's thread hands it over, one thread uses it.
unsafe impl Send for Sample {}

impl Sample {
    /// Sound of ours, 16-bit stereo at 48 kHz, from sample `first` on.
    pub fn of_sound(pcm: &[u8], first: i64) -> Result<Sample, String> {
        let frames = pcm.len() / 4;
        let length = frames * 4;
        // SAFETY: the block is made `length` long with memory of its own
        // (kCMBlockBufferAssureMemoryNowFlag) and filled with as many bytes of
        // `pcm`; every object made is owned as soon as it is there.
        unsafe {
            let mut block = null_mut();
            check(CMBlockBufferCreateWithMemoryBlock(null(), null_mut(), length, null(), null(), 0, length, 1, &mut block), "Allocate media buffer")?;
            let block = owned(block).ok_or("Allocate media buffer")?;
            check(CMBlockBufferReplaceDataBytes(pcm.as_ptr().cast(), raw(&block), 0, length), "Fill media buffer")?;
            let mut format = null_mut();
            let plain = SoundFormat::plain(48000.0, 2, false);
            check(CMAudioFormatDescriptionCreate(null(), &plain, 0, null(), 0, null(), null(), &mut format), "Describe sound")?;
            let format = owned(format).ok_or("Describe sound")?;
            let mut sample = null_mut();
            let made = CMAudioSampleBufferCreateReadyWithPacketDescriptions(null(), raw(&block), raw(&format), frames as isize, Time::new(first, 48000), null(), &mut sample);
            check(made, "Create sample")?;
            owned(sample).map(Sample).ok_or_else(|| "Create sample".to_string())
        }
    }

    /// When it is shown or heard.
    pub fn start(&self) -> Time {
        // SAFETY: a sample buffer alive as long as `self`.
        unsafe { CMSampleBufferGetPresentationTimeStamp(raw(&self.0)) }
    }

    /// The first sample at `rate` a second.
    pub fn first(&self, rate: f64) -> Option<i64> {
        self.start().samples(rate)
    }

    /// Its picture, decoded.
    pub fn pixels(&self) -> Option<Pixels> {
        // SAFETY: the picture is lent, and retained here.
        unsafe { lent(CMSampleBufferGetImageBuffer(raw(&self.0))).map(Pixels) }
    }

    /// Its sound, asked for as floats: all of it, one channel's sample after
    /// the other's.
    pub fn sound(&self) -> Result<Vec<f32>, String> {
        // SAFETY: the bytes are copied into memory as long as they are; every
        // pattern of bits is a float.
        unsafe {
            let block = CMSampleBufferGetDataBuffer(raw(&self.0));
            if block.is_null() {
                return Ok(Vec::new());
            }
            let count = CMBlockBufferGetDataLength(block) / 4;
            let mut out = vec![0f32; count];
            check(CMBlockBufferCopyDataBytes(block, 0, count * 4, out.as_mut_ptr().cast()), "Read PCM buffer")?;
            Ok(out)
        }
    }
}

/// A plane of a picture: rows `stride` bytes apart.
pub struct Plane<'a> {
    pub bytes: &'a [u8],
    pub stride: usize,
}

/// CVPixelBuffer: a picture in the memory the decoder or the encoder keeps.
pub struct Pixels(CFRetained<CFType>);

impl Pixels {
    pub fn format(&self) -> u32 {
        // SAFETY: a pixel buffer alive as long as `self`.
        unsafe { CVPixelBufferGetPixelFormatType(raw(&self.0)) }
    }

    pub fn size(&self) -> (usize, usize) {
        // SAFETY: as above.
        unsafe { (CVPixelBufferGetWidth(raw(&self.0)), CVPixelBufferGetHeight(raw(&self.0))) }
    }

    /// Where each plane begins, its stride, and how many bytes from its first
    /// row's start to its last row's end.
    ///
    /// # Safety
    /// The buffer is locked, and stays so while the addresses are used.
    unsafe fn places(&self) -> Vec<(*mut u8, usize, usize)> {
        let p = raw(&self.0);
        let span = |stride: usize, width: usize, height: usize| if height == 0 { 0 } else { stride * (height - 1) + width };
        match CVPixelBufferGetPlaneCount(p) {
            0 => {
                let stride = CVPixelBufferGetBytesPerRow(p);
                vec![(CVPixelBufferGetBaseAddress(p), stride, span(stride, CVPixelBufferGetWidth(p) * 4, CVPixelBufferGetHeight(p)))]
            }
            planes => (0..planes)
                .map(|i| {
                    let stride = CVPixelBufferGetBytesPerRowOfPlane(p, i);
                    // Luma a byte a sample, blue and red chroma one each.
                    let width = CVPixelBufferGetWidthOfPlane(p, i) * if i == 0 { 1 } else { 2 };
                    (CVPixelBufferGetBaseAddressOfPlane(p, i), stride, span(stride, width, CVPixelBufferGetHeightOfPlane(p, i)))
                })
                .collect(),
        }
    }

    /// Its planes looked at. Only of the formats this file names: BGRA, or
    /// luma and chroma of 8 bits.
    pub fn look<R>(&self, with: impl FnOnce(&[Plane]) -> R) -> Result<R, String> {
        if ![VIDEO_420, FULL_420, VIDEO_422, FULL_422, BGRA].contains(&self.format()) {
            return Err(failed("Read video pixels", -12905));
        }
        // SAFETY: locked for reading while the slices live, and unlocked
        // after; each is as long as the plane's rows, no longer.
        unsafe {
            const READ_ONLY: u64 = 1;
            check(CVPixelBufferLockBaseAddress(raw(&self.0), READ_ONLY), "Lock video pixels")?;
            let places = self.places();
            let whole = places.iter().all(|p| !p.0.is_null());
            let result = whole.then(|| {
                let planes: Vec<Plane> = places.iter().map(|&(at, stride, span)| Plane { bytes: std::slice::from_raw_parts(at, span), stride }).collect();
                with(&planes)
            });
            CVPixelBufferUnlockBaseAddress(raw(&self.0), READ_ONLY);
            result.ok_or_else(|| "Lock video pixels".to_string())
        }
    }

    /// Filled with a picture of its size as [`crate::yuv::rec709_nv12`] makes
    /// one: luma's rows one after another, then chroma's.
    fn fill(&self, nv12: &[u8]) -> Result<(), String> {
        let (w, h) = self.size();
        if self.format() != VIDEO_420 || nv12.len() != w * h * 3 / 2 {
            return Err("Write video pixels: another size than the movie's".into());
        }
        // SAFETY: locked while it is written; rows of `w` bytes are copied to
        // the start of each of the plane's, which holds `h` of luma and half
        // as many of chroma. Nobody else has this buffer yet.
        unsafe {
            check(CVPixelBufferLockBaseAddress(raw(&self.0), 0), "Lock video pixels")?;
            let places = self.places();
            let (luma, chroma) = nv12.split_at(w * h);
            let mut done = places.len() == 2 && places.iter().all(|p| !p.0.is_null());
            for (&(to, stride, span), (from, rows)) in places.iter().zip([(luma, h), (chroma, h / 2)]) {
                done = done && rows > 0 && span >= stride * (rows - 1) + w;
                if done {
                    for (row, line) in from.chunks_exact(w).enumerate() {
                        std::ptr::copy_nonoverlapping(line.as_ptr(), to.add(row * stride), w);
                    }
                }
            }
            CVPixelBufferUnlockBaseAddress(raw(&self.0), 0);
            done.then_some(()).ok_or_else(|| "Lock video pixels".to_string())
        }
    }
}

// ---- Files read -----------------------------------------------------------------

#[derive(Clone, Copy, PartialEq)]
pub enum Kind {
    Picture,
    Sound,
}

/// AVURLAsset: a file of footage or sound.
pub struct Asset(Retained<AnyObject>);

impl Asset {
    /// The file, its times to be exact ones: an mp3 without a table of them is
    /// read through for that. None when there is no such file.
    pub fn open(path: &str) -> Option<Asset> {
        if !std::path::Path::new(path).is_file() {
            return None;
        }
        let url = CFURL::from_file_path(path)?;
        // SAFETY: a class method, with a URL and the one option it documents.
        pooled(|| unsafe {
            let options = settings(&[(AVURLAssetPreferPreciseDurationAndTimingKey, CFBoolean::new(true))]);
            let asset: Option<Retained<AnyObject>> = msg_send![class!(AVURLAsset), URLAssetWithURL: object(&*url), options: object(&*options)];
            asset.map(Asset)
        })
    }

    /// How long it runs, all its tracks together.
    pub fn length(&self) -> Time {
        // SAFETY: a property, read; it is loaded first if it has to be.
        pooled(|| unsafe { msg_send![&*self.0, duration] })
    }

    /// Whether macOS found anything in the file.
    pub fn has_tracks(&self) -> bool {
        // SAFETY: as above; the array lives in the pool.
        pooled(|| unsafe {
            let tracks: *mut AnyObject = msg_send![&*self.0, tracks];
            tracks.as_ref().is_some_and(|t| {
                let count: usize = msg_send![t, count];
                count > 0
            })
        })
    }

    /// Its first track of a kind.
    pub fn track(&self, kind: Kind) -> Option<Track> {
        // SAFETY: as above; the track gets a reference of its own.
        pooled(|| unsafe {
            let media = if kind == Kind::Picture { AVMediaTypeVideo } else { AVMediaTypeAudio };
            let tracks: *mut AnyObject = msg_send![&*self.0, tracksWithMediaType: object(media)];
            let first: Option<Retained<AnyObject>> = msg_send![tracks.as_ref()?, firstObject];
            first.map(|track| Track { track, asset: self.0.clone() })
        })
    }
}

/// How a track's pictures are coded and shown.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Coded {
    pub codec: u32,
    /// The part of the coded picture that is shown: x, y, width, height.
    pub shown: (usize, usize, usize, usize),
    /// The matrix the stream says: Rec. 709, Rec. 601 or Rec. 2020.
    pub matrix: Option<Matrix>,
    pub full_range: bool,
    /// Chroma stands beside the left pixel of its pair, or is not said to.
    pub chroma_left: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Matrix {
    Rec601,
    Rec709,
    Rec2020,
}

/// AVAssetTrack, and the asset it is of, which it does not keep alive itself.
pub struct Track {
    track: Retained<AnyObject>,
    asset: Retained<AnyObject>,
}

impl Track {
    /// Where it begins and ends on the file's clock.
    pub fn range(&self) -> (Time, Option<i64>) {
        // SAFETY: a property, read.
        let range: TimeRange = pooled(|| unsafe { msg_send![&*self.track, timeRange] });
        let end = range.start.ticks().zip(range.length.ticks()).map(|(from, length)| from + length);
        (range.start, end)
    }

    /// Pictures a second: exactly, where they are all as long, and on the
    /// whole where they are not.
    pub fn rate(&self) -> Option<f64> {
        // SAFETY: properties, read.
        let (mean, shortest): (f32, Time) = pooled(|| unsafe { (msg_send![&*self.track, nominalFrameRate], msg_send![&*self.track, minFrameDuration]) });
        let mean = f64::from(mean);
        let steady = shortest.is_moment().then(|| f64::from(shortest.scale) / shortest.value as f64).filter(|r| r.is_finite() && (r / mean - 1.0).abs() < 0.001);
        steady.or(Some(mean)).filter(|r| r.is_finite() && *r > 0.0)
    }

    /// What `with` makes of the first of its formats.
    fn format<R>(&self, with: impl FnOnce(*mut FormatDescription) -> R) -> Option<R> {
        // SAFETY: an array of format descriptions, its first used while the
        // array lives.
        pooled(|| unsafe {
            let formats: *mut AnyObject = msg_send![&*self.track, formatDescriptions];
            let first: *mut AnyObject = msg_send![formats.as_ref()?, firstObject];
            (!first.is_null()).then(|| with(first.cast()))
        })
    }

    pub fn coded(&self) -> Option<Coded> {
        self.format(|format| {
            // SAFETY: a format description alive during the call; what is asked
            // of it is only lent, and compared or read on the spot.
            unsafe {
                let Size { width, height } = CMVideoFormatDescriptionGetDimensions(format);
                let (w, h) = (width.max(0) as usize, height.max(0) as usize);
                let part = CMVideoFormatDescriptionGetCleanAperture(format, 1);
                let part = (part.x.round().max(0.0) as usize, part.y.round().max(0.0) as usize, part.width.round().max(0.0) as usize, part.height.round().max(0.0) as usize);
                let fits = part.2 > 0 && part.3 > 0 && part.0 + part.2 <= w && part.1 + part.3 <= h;
                let of = |key: &CFString| CMFormatDescriptionGetExtension(format, key).as_ref();
                let is = |value: Option<&CFType>, name: &CFString| value.and_then(|v| v.downcast_ref::<CFString>()).is_some_and(|v| v == name);
                let number = |value: Option<&CFType>| match value {
                    Some(v) => v.downcast_ref::<CFBoolean>().map(|b| i64::from(b.as_bool())).or_else(|| v.downcast_ref::<CFNumber>().and_then(|n| n.as_i64())).unwrap_or(0),
                    None => 0,
                };
                let matrix = of(kCMFormatDescriptionExtension_YCbCrMatrix);
                let place = of(kCMFormatDescriptionExtension_ChromaLocationTopField);
                Coded {
                    codec: CMFormatDescriptionGetMediaSubType(format),
                    shown: if fits { part } else { (0, 0, w, h) },
                    matrix: if is(matrix, kCVImageBufferYCbCrMatrix_ITU_R_709_2) {
                        Some(Matrix::Rec709)
                    } else if is(matrix, kCVImageBufferYCbCrMatrix_ITU_R_601_4) {
                        Some(Matrix::Rec601)
                    } else if is(matrix, kCVImageBufferYCbCrMatrix_ITU_R_2020) {
                        Some(Matrix::Rec2020)
                    } else {
                        None
                    },
                    full_range: number(of(kCMFormatDescriptionExtension_FullRangeVideo)) != 0,
                    chroma_left: place.is_none() || is(place, kCVImageBufferChromaLocation_Left),
                }
            }
        })
    }

    /// The samples a second its sound has, and how many channels.
    pub fn sound_rate(&self) -> Option<(f64, u32)> {
        // SAFETY: as above; the description is copied out.
        self.format(|format| unsafe { CMAudioFormatDescriptionGetStreamBasicDescription(format).as_ref().map(|f| (f.rate, f.channels)) })
            .flatten()
            .filter(|&(rate, channels)| rate > 0.0 && channels > 0)
    }

    /// The start of the picture on screen at `at`: the last that begins no
    /// later, or the first of all. None where the file has no table to look in,
    /// or no picture there.
    pub fn picture_start(&self, at: Time) -> Option<Time> {
        // SAFETY: asked for only where the track says it can; the cursor is
        // ours, its place read. The segment lives in the pool.
        pooled(|| unsafe {
            let can: bool = msg_send![&*self.track, canProvideSampleCursors];
            let segment: *mut AnyObject = msg_send![&*self.track, segmentForTrackTime: at];
            let segment = segment.as_ref().filter(|_| can)?;
            let empty: bool = msg_send![segment, isEmpty];
            if empty {
                return None;
            }
            // A cursor counts as the samples do, the edit list not heeded.
            let edit: Edit = msg_send![segment, timeMapping];
            let wanted = CMTimeMapTimeFromRangeToRange(at, edit.track, edit.samples);
            let cursor: Option<Retained<AnyObject>> = msg_send![&*self.track, makeSampleCursorWithPresentationTimeStamp: wanted];
            let found: Time = msg_send![&*cursor?, presentationTimeStamp];
            // Begun before the edit does, it is on screen from there.
            if CMTimeCompare(found, edit.samples.start) <= 0 {
                return Some(edit.track.start);
            }
            let start = CMTimeMapTimeFromRangeToRange(found, edit.samples, edit.track);
            start.is_moment().then_some(start)
        })
    }

    /// Its pictures from `from` on, decoded to `format`.
    pub fn pictures(&self, format: u32, from: Option<Time>) -> Result<Reading, String> {
        let wanted = CFNumber::new_i64(i64::from(format));
        // SAFETY: a constant's name.
        let how = settings(&[(unsafe { kCVPixelBufferPixelFormatTypeKey }, &wanted)]);
        self.read(&how, from)
    }

    /// Its sound as floats at its own rate, with two channels -- more of them
    /// mixed down as their places say, one given to both -- or with as many as
    /// it has.
    pub fn sound(&self, two: bool) -> Result<Reading, String> {
        let (format, bits, channels) = (CFNumber::new_i64(i64::from(code(b"lpcm"))), CFNumber::new_i32(32), CFNumber::new_i32(2));
        let (yes, no) = (CFBoolean::new(true), CFBoolean::new(false));
        // SAFETY: constants' names.
        let how = unsafe {
            let mut pairs: Vec<(&CFString, &CFType)> = vec![
                (AVFormatIDKey, &format),
                (AVLinearPCMBitDepthKey, &bits),
                (AVLinearPCMIsFloatKey, yes),
                (AVLinearPCMIsBigEndianKey, no),
                (AVLinearPCMIsNonInterleaved, no),
            ];
            if two {
                pairs.push((AVNumberOfChannelsKey, &channels));
            }
            settings(&pairs)
        };
        self.read(&how, None)
    }

    fn read(&self, how: &Settings, from: Option<Time>) -> Result<Reading, String> {
        // SAFETY: a reader of the track's own asset, its one output made with
        // settings for uncompressed samples and added if it can be; the range
        // is set before reading starts.
        pooled(|| unsafe {
            let mut error: *mut AnyObject = null_mut();
            let reader: Option<Retained<AnyObject>> = msg_send![class!(AVAssetReader), assetReaderWithAsset: &*self.asset, error: &mut error];
            let reader = reader.ok_or_else(|| format!("Open source media: {}", said(error)))?;
            let output: Option<Retained<AnyObject>> = msg_send![class!(AVAssetReaderTrackOutput), assetReaderTrackOutputWithTrack: &*self.track, outputSettings: object(&**how)];
            let output = output.ok_or("Decode source media")?;
            // The decoder's own buffers, not copies: they are only read.
            let _: () = msg_send![&*output, setAlwaysCopiesSampleData: false];
            let can: bool = msg_send![&*reader, canAddOutput: &*output];
            if !can {
                return Err("Decode source media".to_string());
            }
            let _: () = msg_send![&*reader, addOutput: &*output];
            if let Some(start) = from {
                let _: () = msg_send![&*reader, setTimeRange: TimeRange { start, length: Time::FOREVER }];
            }
            let started: bool = msg_send![&*reader, startReading];
            let reading = Reading { reader, output };
            if started {
                Ok(reading)
            } else {
                Err(format!("Decode source media: {}", reading.why()))
            }
        })
    }
}

/// AVAssetReader at work: a track's samples, one after another.
pub struct Reading {
    reader: Retained<AnyObject>,
    output: Retained<AnyObject>,
}

impl Reading {
    /// The next; none when there are no more.
    pub fn next(&self) -> Result<Option<Sample>, String> {
        // SAFETY: the output is added and its reader started; the sample
        // comes with a reference for us.
        pooled(|| unsafe {
            let sample: *mut SampleBuffer = msg_send![&*self.output, copyNextSampleBuffer];
            if let Some(sample) = owned(sample) {
                return Ok(Some(Sample(sample)));
            }
            const FAILED: isize = 3;
            let status: isize = msg_send![&*self.reader, status];
            if status == FAILED {
                Err(self.why())
            } else {
                Ok(None)
            }
        })
    }

    fn why(&self) -> String {
        // SAFETY: a property, read inside a pool that outlives it.
        pooled(|| unsafe { said(msg_send![&*self.reader, error]) })
    }
}

impl Drop for Reading {
    fn drop(&mut self) {
        // Its decoder stops at once instead of finishing what it began.
        // SAFETY: allowed whatever its state.
        pooled(|| unsafe {
            let _: () = msg_send![&*self.reader, cancelReading];
        });
    }
}

/// Whether the media engine decodes this codec, or the processor has to.
pub fn decoded_by_hardware(codec: u32) -> bool {
    // SAFETY: a question about a number.
    unsafe { VTIsHardwareDecodeSupported(codec) != 0 }
}

// ---- Pictures read --------------------------------------------------------------

#[link(name = "ImageIO", kind = "framework")]
extern "C" {
    static kCGImagePropertyOrientation: &'static CFString;
    static kCGImagePropertyPixelWidth: &'static CFString;
    static kCGImagePropertyPixelHeight: &'static CFString;
    fn CGImageSourceCreateWithURL(url: &CFURL, options: *const c_void) -> *mut c_void;
    fn CGImageSourceGetType(source: *mut c_void) -> *const CFString;
    fn CGImageSourceGetPrimaryImageIndex(source: *mut c_void) -> usize;
    fn CGImageSourceCopyPropertiesAtIndex(source: *mut c_void, index: usize, options: *const c_void) -> *mut c_void;
    fn CGImageSourceCreateImageAtIndex(source: *mut c_void, index: usize, options: *const c_void) -> *mut c_void;
}

#[link(name = "CoreGraphics", kind = "framework")]
extern "C" {
    static kCGColorSpaceSRGB: &'static CFString;
    fn CGColorSpaceCreateWithName(name: &CFString) -> *mut c_void;
    fn CGImageGetWidth(image: *mut c_void) -> usize;
    fn CGImageGetHeight(image: *mut c_void) -> usize;
    fn CGBitmapContextCreate(data: *mut c_void, width: usize, height: usize, bits: usize, row: usize, space: *mut c_void, info: u32) -> *mut c_void;
    fn CGContextSetBlendMode(context: *mut c_void, mode: i32);
    fn CGContextDrawImage(context: *mut c_void, place: Rect, image: *mut c_void);
}

/// CGImageSource: a picture file of any kind macOS reads (HEIC, AVIF, JPEG XL,
/// camera RAW, TIFF, ICNS ...).
pub struct PictureFile {
    source: CFRetained<CFType>,
    index: usize,
    /// As the file says, before it is turned upright.
    pub width: usize,
    pub height: usize,
    /// How it is meant to be seen: EXIF's 1 to 8.
    pub orientation: u16,
}

impl PictureFile {
    /// None when it is no picture macOS reads. (A page of a PDF counts as one
    /// to macOS; here it does not.)
    pub fn open(path: &str) -> Option<PictureFile> {
        if !std::path::Path::new(path).is_file() {
            return None;
        }
        let url = CFURL::from_file_path(path)?;
        // SAFETY: documented calls on objects owned here; the kind is only
        // lent, and read on the spot.
        pooled(|| unsafe {
            let source = owned(CGImageSourceCreateWithURL(&url, null()))?;
            let kind = CGImageSourceGetType(raw(&source)).as_ref()?;
            if kind.to_string() == "com.adobe.pdf" {
                return None;
            }
            let index = CGImageSourceGetPrimaryImageIndex(raw(&source));
            let told = owned(CGImageSourceCopyPropertiesAtIndex(raw(&source), index, null()))?.downcast::<CFDictionary>().ok()?;
            let told: CFRetained<CFDictionary<CFString, CFType>> = CFRetained::cast_unchecked(told);
            let number = |key: &CFString| told.get(key).and_then(|v| v.downcast_ref::<CFNumber>().and_then(CFNumber::as_i64)).unwrap_or(0);
            let (width, height) = (number(kCGImagePropertyPixelWidth), number(kCGImagePropertyPixelHeight));
            let orientation = number(kCGImagePropertyOrientation).clamp(0, 8) as u16;
            (width > 0 && height > 0).then_some(PictureFile { source, index, width: width as usize, height: height as usize, orientation })
        })
    }

    /// Its width and height, and rows of red, green, blue and alpha in sRGB,
    /// premultiplied, as they lie in the file: not turned yet.
    pub fn rgba(&self) -> Option<(usize, usize, Vec<u8>)> {
        // kCGImageAlphaPremultipliedLast: red, green, blue, alpha in memory.
        const RGBA: u32 = 1;
        // kCGBlendModeCopy.
        const COPY: i32 = 17;
        // SAFETY: the context writes into `out`, which is as long as it was
        // told, and is gone before `out` is handed on.
        pooled(|| unsafe {
            let image = owned(CGImageSourceCreateImageAtIndex(raw(&self.source), self.index, null()))?;
            let (width, height) = (CGImageGetWidth(raw(&image)), CGImageGetHeight(raw(&image)));
            if width == 0 || height == 0 || width.checked_mul(height)? as i64 > crate::images::MOST_PIXELS {
                return None;
            }
            let mut out = vec![0u8; width * height * 4];
            let space = owned(CGColorSpaceCreateWithName(kCGColorSpaceSRGB))?;
            let context = owned(CGBitmapContextCreate(out.as_mut_ptr().cast(), width, height, 8, width * 4, raw(&space), RGBA))?;
            CGContextSetBlendMode(raw(&context), COPY);
            CGContextDrawImage(raw(&context), Rect { x: 0.0, y: 0.0, width: width as f64, height: height as f64 }, raw(&image));
            drop(context);
            Some((width, height, out))
        })
    }
}

// ---- Pictures encoded -----------------------------------------------------------

/// What an encoder is asked for.
pub struct Wish {
    pub hevc: bool,
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    /// Bits a second, on the whole.
    pub bitrate: u32,
    /// A key picture at least every so many; 0 leaves it to the encoder.
    pub key_every: u32,
}

/// What comes out of the encoder, on its own threads.
#[derive(Default)]
struct Made {
    state: Mutex<MadeState>,
    changed: Condvar,
}

#[derive(Default)]
struct MadeState {
    samples: VecDeque<Sample>,
    /// Pictures given to it and not yet out.
    inside: u64,
    /// So many it was found to want before it gives any.
    wants: u64,
    failure: Option<i32>,
}

/// The most pictures let into an encoder that gives none before it has them.
const WANTED: u64 = 48;

impl Made {
    fn lock(&self) -> MutexGuard<'_, MadeState> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }
}

/// VTCompressionSession: pictures made H.264 or HEVC, by the media engine
/// where it can.
pub struct Encoder {
    session: CFRetained<CFType>,
    /// The session's callback holds this by its address: it is let go after
    /// the session is (Drop).
    made: Arc<Made>,
}

/// An encoded picture, or the word that there will be none.
extern "C" fn picture_made(given: *mut c_void, _frame: *mut c_void, status: i32, _flags: u32, sample: *mut SampleBuffer) {
    // SAFETY: the address the session was made with, alive until the session
    // is torn down; the sample is lent for the call, and retained.
    let (made, sample) = unsafe { (&*given.cast::<Made>(), lent(sample)) };
    let mut state = made.lock();
    state.inside = state.inside.saturating_sub(1);
    match sample {
        Some(sample) if status == 0 => state.samples.push_back(Sample(sample)),
        // No sample and no error: a picture left out, which a movie of ours
        // must not have.
        _ => {
            state.failure.get_or_insert(status);
        }
    }
    made.changed.notify_all();
}

impl Encoder {
    /// Err with the system's number where there is no encoder for it.
    pub fn new(wish: &Wish) -> Result<Encoder, i32> {
        let made = Arc::new(Made::default());
        // SAFETY: the callback gets the address of what `made` holds, which
        // the encoder keeps longer than the session; the session made is ours.
        let session = unsafe {
            // (An iPad's encoder is its hardware, asked for or not.)
            #[cfg(target_os = "macos")]
            let hardware = settings(&[(kVTVideoEncoderSpecification_EnableHardwareAcceleratedVideoEncoder, CFBoolean::new(true))]);
            #[cfg(not(target_os = "macos"))]
            let hardware = settings(&[]);
            let source_format = CFNumber::new_i64(i64::from(VIDEO_420));
            let source = settings(&[(kCVPixelBufferPixelFormatTypeKey, &source_format)]);
            let mut session = null_mut();
            let status = VTCompressionSessionCreate(
                null(),
                wish.width as i32,
                wish.height as i32,
                if wish.hevc { code(b"hvc1") } else { code(b"avc1") },
                dictionary(&hardware),
                dictionary(&source),
                null(),
                picture_made,
                Arc::as_ptr(&made).cast_mut().cast(),
                &mut session,
            );
            owned(session).ok_or(if status == 0 { -1 } else { status })?
        };
        let encoder = Encoder { session, made };
        encoder.set_up(wish)?;
        Ok(encoder)
    }

    fn set_up(&self, wish: &Wish) -> Result<(), i32> {
        // SAFETY: a session alive as long as `self`, and values of the types
        // each property documents.
        unsafe {
            let set = |key: &CFString, value: &CFType| match VTSessionSetProperty(raw(&self.session), key, value) {
                0 => Ok(()),
                status => Err(status),
            };
            set(kVTCompressionPropertyKey_ProfileLevel, if wish.hevc { kVTProfileLevel_HEVC_Main_AutoLevel } else { kVTProfileLevel_H264_High_AutoLevel })?;
            set(kVTCompressionPropertyKey_AverageBitRate, &CFNumber::new_i64(i64::from(wish.bitrate)))?;
            set(kVTCompressionPropertyKey_ColorPrimaries, kCVImageBufferColorPrimaries_ITU_R_709_2)?;
            set(kVTCompressionPropertyKey_TransferFunction, kCVImageBufferTransferFunction_ITU_R_709_2)?;
            set(kVTCompressionPropertyKey_YCbCrMatrix, kCVImageBufferYCbCrMatrix_ITU_R_709_2)?;
            // These an encoder may not know, and does without.
            let _ = set(kVTCompressionPropertyKey_ExpectedFrameRate, &CFNumber::new_i32(wish.fps as i32));
            // Not a camera's: it may take its time, for a better picture.
            let _ = set(kVTCompressionPropertyKey_RealTime, CFBoolean::new(false));
            // Every key picture one a player can start from.
            let _ = set(kVTCompressionPropertyKey_AllowOpenGOP, CFBoolean::new(false));
            if wish.key_every > 0 {
                let _ = set(kVTCompressionPropertyKey_MaxKeyFrameInterval, &CFNumber::new_i32(wish.key_every as i32));
                let _ = set(kVTCompressionPropertyKey_AllowFrameReordering, CFBoolean::new(false));
            }
            match VTCompressionSessionPrepareToEncodeFrames(raw(&self.session)) {
                0 => Ok(()),
                status => Err(status),
            }
        }
    }

    /// A picture ([`crate::yuv::rec709_nv12`]) from `start` for `length`, made
    /// a key picture when `key`. While more than `most` are inside, it waits
    /// for the encoder.
    pub fn encode(&self, nv12: &[u8], start: Time, length: Time, key: bool, most: u64) -> Result<(), String> {
        self.wait_until(most);
        // SAFETY: a buffer of the session's own pool, ours, filled before the
        // session gets it; the session takes the reference it needs.
        unsafe {
            let pool = VTCompressionSessionGetPixelBufferPool(raw(&self.session));
            if pool.is_null() {
                return Err("Encode video frame".into());
            }
            let mut pixels = null_mut();
            check(CVPixelBufferPoolCreatePixelBuffer(null(), pool, &mut pixels), "Allocate video pixels")?;
            let pixels = Pixels(owned(pixels).ok_or("Allocate video pixels")?);
            pixels.fill(nv12)?;
            let forced = key.then(|| settings(&[(kVTEncodeFrameOptionKey_ForceKeyFrame, CFBoolean::new(true))]));
            self.made.lock().inside += 1;
            let status = VTCompressionSessionEncodeFrame(raw(&self.session), raw(&pixels.0), start, length, forced.as_ref().map_or(null(), dictionary), null_mut(), null_mut());
            if status != 0 {
                // Not taken in: there will be no word of it.
                let mut state = self.made.lock();
                state.inside = state.inside.saturating_sub(1);
            }
            check(status, "Encode video frame")
        }
    }

    fn wait_until(&self, most: u64) {
        let mut state = self.made.lock();
        while state.inside > most.max(state.wants) && state.failure.is_none() {
            let before = state.inside;
            let (next, waited) = self.made.changed.wait_timeout(state, Duration::from_secs(1)).unwrap_or_else(|e| e.into_inner());
            state = next;
            // One that wants more pictures before it gives any: let it have them, from now
            // on. (The one in Apple's simulators holds back two dozen; asked anew at every
            // picture, a second long, a movie of three seconds was three minutes' work.)
            if waited.timed_out() && state.inside == before {
                state.wants = (before + most).min(WANTED);
                return;
            }
        }
    }

    /// The pictures done since the last asking, in the order a file has them.
    pub fn take(&self) -> Result<VecDeque<Sample>, String> {
        let mut state = self.made.lock();
        match state.failure {
            Some(status) => Err(failed("Encode video frame", status)),
            None => Ok(std::mem::take(&mut state.samples)),
        }
    }

    /// Waits for every picture given to it.
    pub fn finish(&self) -> Result<(), String> {
        // SAFETY: a session alive as long as `self`.
        check(unsafe { VTCompressionSessionCompleteFrames(raw(&self.session), Time::NONE) }, "Encode video frame")
    }
}

impl Drop for Encoder {
    fn drop(&mut self) {
        // SAFETY: once every picture is out and the session torn down, its
        // callback is not called again; `made` is let go after this.
        unsafe {
            VTCompressionSessionCompleteFrames(raw(&self.session), Time::NONE);
            VTCompressionSessionInvalidate(raw(&self.session));
        }
    }
}

// ---- Movies written -------------------------------------------------------------

/// AVAssetWriter: an MP4 put together from tracks.
pub struct Writer(Retained<AnyObject>);

const WRITING: isize = 1;

impl Writer {
    /// The file, in place of one already there; its clock cut in `scale` a
    /// second.
    pub fn new(path: &str, scale: i32) -> Result<Writer, String> {
        // The writer refuses a name that is taken.
        if std::path::Path::new(path).is_file() {
            std::fs::remove_file(path).map_err(|e| format!("Create MP4 writer: {e}"))?;
        }
        let url = CFURL::from_file_path(path).ok_or("Create MP4 writer")?;
        // SAFETY: a file type AVFoundation declares; the scale is set before
        // writing starts.
        pooled(|| unsafe {
            let mut error: *mut AnyObject = null_mut();
            let writer: Option<Retained<AnyObject>> = msg_send![class!(AVAssetWriter), assetWriterWithURL: object(&*url), fileType: object(AVFileTypeMPEG4), error: &mut error];
            let writer = writer.ok_or_else(|| format!("Create MP4 writer: {}", said(error)))?;
            let _: () = msg_send![&*writer, setMovieTimeScale: scale];
            Ok(Writer(writer))
        })
    }

    /// A track for pictures already encoded, like this one.
    pub fn pictures_like(&self, first: &Sample, scale: i32) -> Result<Input, String> {
        // SAFETY: no settings and the pictures' own format: they are passed
        // through as they are.
        pooled(|| unsafe {
            let format = CMSampleBufferGetFormatDescription(raw(&first.0));
            if format.is_null() {
                return Err("Add H.264 stream".to_string());
            }
            let input: Option<Retained<AnyObject>> =
                msg_send![class!(AVAssetWriterInput), assetWriterInputWithMediaType: object(AVMediaTypeVideo), outputSettings: null::<AnyObject>(), sourceFormatHint: format];
            let input = input.ok_or("Add H.264 stream")?;
            let _: () = msg_send![&*input, setMediaTimeScale: scale];
            self.add(input, "Add H.264 stream")
        })
    }

    /// A track of AAC, 48 kHz stereo at 320 kbit/s (the most the system's
    /// encoder makes of two channels: a song is often AAC already, and what
    /// it is written with a second time should take nothing more from it),
    /// made from sound as [`Sample::of_sound`] gives it.
    pub fn sound(&self) -> Result<Input, String> {
        // SAFETY: a full set of settings for AAC, asked about before the track
        // is made with them.
        pooled(|| unsafe {
            let (format, rate, channels, bits) = (CFNumber::new_i64(i64::from(code(b"aac "))), CFNumber::new_f64(48000.0), CFNumber::new_i32(2), CFNumber::new_i32(320_000));
            let how = settings(&[(AVFormatIDKey, &format), (AVSampleRateKey, &rate), (AVNumberOfChannelsKey, &channels), (AVEncoderBitRateKey, &bits)]);
            let can: bool = msg_send![&*self.0, canApplyOutputSettings: object(&*how), forMediaType: object(AVMediaTypeAudio)];
            if !can {
                return Err("Add AAC stream".to_string());
            }
            let input: Option<Retained<AnyObject>> = msg_send![class!(AVAssetWriterInput), assetWriterInputWithMediaType: object(AVMediaTypeAudio), outputSettings: object(&*how)];
            self.add(input.ok_or("Add AAC stream")?, "Add AAC stream")
        })
    }

    /// # Safety
    /// `input` is an AVAssetWriterInput of no writer yet.
    unsafe fn add(&self, input: Retained<AnyObject>, operation: &str) -> Result<Input, String> {
        let _: () = msg_send![&*input, setExpectsMediaDataInRealTime: false];
        let can: bool = msg_send![&*self.0, canAddInput: &*input];
        if !can || self.status() != 0 {
            return Err(operation.to_string());
        }
        let _: () = msg_send![&*self.0, addInput: &*input];
        Ok(Input { input, writer: self.0.clone() })
    }

    /// Ready for samples, its tracks all added.
    pub fn start(&self) -> Result<(), String> {
        // SAFETY: asked once, of a writer not begun; the session begins at the
        // movie's first instant.
        pooled(|| unsafe {
            let started: bool = self.status() == 0 && msg_send![&*self.0, startWriting];
            if !started {
                return Err(format!("Start native encoding: {}", self.why()));
            }
            let _: () = msg_send![&*self.0, startSessionAtSourceTime: Time::ZERO];
            Ok(())
        })
    }

    fn status(&self) -> isize {
        // SAFETY: a property, read.
        unsafe { msg_send![&*self.0, status] }
    }

    pub fn why(&self) -> String {
        // SAFETY: a property, read inside a pool that outlives it.
        pooled(|| unsafe { said(msg_send![&*self.0, error]) })
    }

    pub fn is_writing(&self) -> bool {
        self.status() == WRITING
    }

    /// The file closed: its tables written, and nothing left to do.
    pub fn finish(&self) -> Result<(), String> {
        if !self.is_writing() {
            return Err(format!("Finalize MP4: {}", self.why()));
        }
        let (tell, told) = std::sync::mpsc::channel::<()>();
        let done = RcBlock::new(move || {
            let _ = tell.send(());
        });
        // SAFETY: a writer that is writing; the block is copied by it and
        // called once, from a thread of its own.
        pooled(|| unsafe {
            let _: () = msg_send![&*self.0, finishWritingWithCompletionHandler: &*done];
        });
        drop(done);
        let _ = told.recv();
        const COMPLETED: isize = 2;
        if self.status() == COMPLETED {
            Ok(())
        } else {
            Err(format!("Finalize MP4: {}", self.why()))
        }
    }

    /// Given up: what was written of the file is taken away.
    pub fn cancel(&self) {
        if self.is_writing() {
            // SAFETY: a writer that is writing.
            pooled(|| unsafe {
                let _: () = msg_send![&*self.0, cancelWriting];
            });
        }
    }
}

/// AVAssetWriterInput: a track being written.
pub struct Input {
    input: Retained<AnyObject>,
    writer: Retained<AnyObject>,
}

impl Input {
    /// Whether it takes a sample now. It does not while it waits for the other
    /// track's of the same time, which the file has side by side.
    pub fn is_ready(&self) -> bool {
        // SAFETY: a property, read.
        unsafe { msg_send![&*self.input, isReadyForMoreMediaData] }
    }

    /// A sample added, to a track that is ready.
    pub fn append(&self, sample: &Sample) -> bool {
        // SAFETY: the input is of a writer that has begun, and ready.
        pooled(|| unsafe {
            let sample: *mut SampleBuffer = raw(&sample.0);
            self.is_ready() && msg_send![&*self.input, appendSampleBuffer: sample]
        })
    }

    /// No more of it: the other track need not wait for this one.
    pub fn end(&self) {
        // SAFETY: only of a writer that is writing.
        pooled(|| unsafe {
            let status: isize = msg_send![&*self.writer, status];
            if status == WRITING {
                let _: () = msg_send![&*self.input, markAsFinished];
            }
        });
    }
}

// ---- Sound made 48 kHz ----------------------------------------------------------

/// The sound going into a converter, kept while it reads it.
struct Feed<'a> {
    next: &'a mut dyn FnMut() -> Option<Vec<f32>>,
    held: Vec<f32>,
    ended: bool,
}

extern "C" fn feed_converter(_: Converter, packets: *mut u32, buffers: *mut SoundBuffers, _: *mut c_void, given: *mut c_void) -> i32 {
    // SAFETY: called only inside `to_48k`'s own call to the converter, with
    // the Feed it gave; the samples handed over stay where they are until the
    // next call here, as the converter wants.
    unsafe {
        let feed = &mut *given.cast::<Feed>();
        feed.held.clear();
        while feed.held.len() < 2 && !feed.ended {
            match (feed.next)() {
                Some(more) => feed.held = more,
                None => feed.ended = true,
            }
        }
        let frames = feed.held.len() / 2;
        *packets = frames as u32;
        *buffers = SoundBuffers::stereo(feed.held.as_mut_ptr().cast(), frames * 8);
    }
    0
}

/// Two channels of floats at `rate`, as `next` hands them over (none at the
/// end), made 16-bit at 48 kHz by the system's best converter and handed on
/// to `out`, which stops it by answering false. The first sample stays the
/// first, and it comes out as long as it went in.
pub fn to_48k(rate: f64, next: &mut dyn FnMut() -> Option<Vec<f32>>, out: &mut dyn FnMut(&[i16]) -> bool) -> Result<(), String> {
    struct Owned(Converter);
    impl Drop for Owned {
        fn drop(&mut self) {
            // SAFETY: made below, and disposed of once.
            unsafe { AudioConverterDispose(self.0) };
        }
    }
    // SAFETY: formats of the lengths they say; the converter calls back only
    // while it is asked for sound, with `feed` alive; it writes no more than
    // the bytes the buffer is said to have.
    unsafe {
        let mut converter = null_mut();
        check(AudioConverterNew(&SoundFormat::plain(rate, 2, true), &SoundFormat::plain(48000.0, 2, false), &mut converter), "Decode stereo PCM")?;
        let converter = Owned(converter);
        if rate != 48000.0 {
            // kAudioConverterQuality_Max, and "bats": mastering's.
            for (property, value) in [(code(b"srcq"), 0x7f), (code(b"srca"), code(b"bats"))] {
                AudioConverterSetProperty(converter.0, property, 4, (&value as *const u32).cast());
            }
        }
        let mut feed = Feed { next, held: Vec::new(), ended: false };
        let mut samples = vec![0i16; 8192 * 2];
        loop {
            let mut frames = 8192u32;
            let mut buffers = SoundBuffers::stereo(samples.as_mut_ptr().cast(), samples.len() * 2);
            let status = AudioConverterFillComplexBuffer(converter.0, feed_converter, (&mut feed as *mut Feed).cast(), &mut frames, &mut buffers, null_mut());
            check(status, "Decode stereo PCM")?;
            if frames == 0 || !out(&samples[..frames as usize * 2]) {
                return Ok(());
            }
        }
    }
}

// ---- Sound played ---------------------------------------------------------------

/// AudioComponentDescription.
#[repr(C)]
struct Component {
    kind: u32,
    subtype: u32,
    maker: u32,
    flags: u32,
    mask: u32,
}

/// AudioTimeStamp: when the first of the samples asked for reaches the device.
#[repr(C)]
struct Stamp {
    sample: f64,
    host: u64,
    rate: f64,
    word: u64,
    smpte: [u32; 6],
    flags: u32,
    reserved: u32,
}

/// AURenderCallbackStruct.
#[repr(C)]
struct Render {
    callback: extern "C" fn(*mut c_void, *mut u32, *const Stamp, u32, u32, *mut SoundBuffers) -> i32,
    given: *const c_void,
}

/// AudioObjectPropertyAddress.
#[cfg(target_os = "macos")]
#[repr(C)]
struct Property {
    selector: u32,
    scope: u32,
    element: u32,
}

/// mach_timebase_info.
#[repr(C)]
struct Timebase {
    numerator: u32,
    denominator: u32,
}

#[link(name = "AudioToolbox", kind = "framework")]
extern "C" {
    fn AudioComponentFindNext(after: *mut c_void, wanted: *const Component) -> *mut c_void;
    fn AudioComponentInstanceNew(component: *mut c_void, out: *mut *mut c_void) -> i32;
    fn AudioComponentInstanceDispose(unit: *mut c_void) -> i32;
    fn AudioUnitInitialize(unit: *mut c_void) -> i32;
    fn AudioUnitUninitialize(unit: *mut c_void) -> i32;
    fn AudioUnitSetProperty(unit: *mut c_void, property: u32, scope: u32, element: u32, value: *const c_void, size: u32) -> i32;
    fn AudioUnitGetProperty(unit: *mut c_void, property: u32, scope: u32, element: u32, value: *mut c_void, size: *mut u32) -> i32;
    fn AudioOutputUnitStart(unit: *mut c_void) -> i32;
    fn AudioOutputUnitStop(unit: *mut c_void) -> i32;
}

#[cfg(target_os = "macos")]
#[link(name = "CoreAudio", kind = "framework")]
extern "C" {
    fn AudioObjectGetPropertyData(object: u32, address: *const Property, qualifier_size: u32, qualifier: *const c_void, size: *mut u32, value: *mut c_void) -> i32;
}

extern "C" {
    fn mach_absolute_time() -> u64;
    fn mach_timebase_info(out: *mut Timebase) -> i32;
    fn pthread_set_qos_class_self_np(class: u32, relative: i32) -> i32;
}

/// This thread is waited for by ears: it goes before the ones that draw.
pub fn hurry() {
    const USER_INTERACTIVE: u32 = 0x21;
    // SAFETY: a wish about this thread, which the system may leave.
    unsafe { pthread_set_qos_class_self_np(USER_INTERACTIVE, 0) };
}

/// The computer's own clock in sample frames at 48 kHz, which is what the
/// device's times are told in.
#[derive(Clone, Copy)]
struct Clock {
    /// Its ticks a frame.
    ticks: f64,
}

impl Clock {
    fn new() -> Clock {
        let mut base = Timebase { numerator: 1, denominator: 1 };
        // SAFETY: a place for the two numbers.
        unsafe { mach_timebase_info(&mut base) };
        Clock { ticks: 1e9 / 48000.0 * f64::from(base.denominator) / f64::from(base.numerator.max(1)) }
    }

    fn frames(self, host: u64) -> i64 {
        (host as f64 / self.ticks) as i64
    }
}

impl crate::ring::Clock for Clock {
    fn now(self) -> i64 {
        // SAFETY: reads the clock.
        self.frames(unsafe { mach_absolute_time() })
    }
}

extern "C" fn sound_wanted(given: *mut c_void, _flags: *mut u32, at: *const Stamp, _bus: u32, count: u32, out: *mut SoundBuffers) -> i32 {
    // SAFETY: the ring the unit was given, alive until the unit is disposed
    // of; one buffer of stereo 16-bit frames, as long as it says.
    unsafe {
        let ring = &*given.cast::<Ring<Clock>>();
        let buffer = &(*out).first;
        if buffer.data.is_null() {
            return 0;
        }
        let frames = (count as usize).min(buffer.bytes as usize / 4);
        const HOST_TIME: u32 = 2;
        let heard = (*at).flags & HOST_TIME != 0;
        let heard = heard.then(|| ring.clock.frames((*at).host) + ring.latency.load(Ordering::Relaxed));
        ring.hand(std::slice::from_raw_parts_mut(buffer.data.cast(), frames), heard);
    }
    0
}

/// An output unit, made and not disposed of yet.
struct Unit(*mut c_void);

// SAFETY: its functions may be called from any thread; it has one owner.
unsafe impl Send for Unit {}

impl Drop for Unit {
    fn drop(&mut self) {
        // SAFETY: made by AudioComponentInstanceNew. Stopped, it calls back no
        // more; each of these is allowed whether or not it had come so far.
        unsafe {
            AudioOutputUnitStop(self.0);
            AudioUnitUninitialize(self.0);
            AudioComponentInstanceDispose(self.0);
        }
    }
}

/// The sound device chosen in System Settings, playing stereo 16-bit sound at
/// 48 kHz (macOS converting to the device's own), and another when another is
/// chosen.
pub struct Speaker {
    /// The unit, and what its callback reads: that goes after it.
    playing: Option<(Unit, Arc<Ring<Clock>>)>,
    ring: Arc<Ring<Clock>>,
}

impl Speaker {
    /// Ready to play; `since`: in time with a clock that began then.
    pub fn new(since: Option<Instant>) -> Result<Speaker, String> {
        let clock = Clock::new();
        let since = since.map(|t| clock.now() - (t.elapsed().as_secs_f64() * 48000.0) as i64);
        let ring = Arc::new(Ring::new(clock, since));
        // SAFETY: the system's own output unit; properties of the types it
        // documents; the ring given to the callback is kept beside the unit.
        unsafe {
            // A Mac's plays to the device chosen; an iPad has the one, for all it is given.
            let output = if cfg!(target_os = "macos") { code(b"def ") } else { code(b"rioc") };
            let wanted = Component { kind: code(b"auou"), subtype: output, maker: code(b"appl"), flags: 0, mask: 0 };
            let component = AudioComponentFindNext(null_mut(), &wanted);
            if component.is_null() {
                return Err("Play sound: there is no output".into());
            }
            let mut unit = null_mut();
            check(AudioComponentInstanceNew(component, &mut unit), "Play sound")?;
            let unit = Unit(unit);
            const INPUT: u32 = 1;
            const STREAM_FORMAT: u32 = 8;
            const RENDER_CALLBACK: u32 = 23;
            let format = SoundFormat::plain(48000.0, 2, false);
            check(AudioUnitSetProperty(unit.0, STREAM_FORMAT, INPUT, 0, (&format as *const SoundFormat).cast(), size_of::<SoundFormat>() as u32), "Play sound")?;
            let render = Render { callback: sound_wanted, given: Arc::as_ptr(&ring).cast() };
            check(AudioUnitSetProperty(unit.0, RENDER_CALLBACK, INPUT, 0, (&render as *const Render).cast(), size_of::<Render>() as u32), "Play sound")?;
            check(AudioUnitInitialize(unit.0), "Play sound")?;
            ring.latency.store((latency_of(&unit) * 48000.0) as i64, Ordering::Relaxed);
            Ok(Speaker { playing: Some((unit, ring.clone())), ring })
        }
    }

    /// It plays what it is fed from now on.
    pub fn start(&self) -> Result<(), String> {
        let Some((unit, ring)) = &self.playing else { return Ok(()) };
        // What an iPad plays through is known only once its sound is this program's.
        #[cfg(target_os = "ios")]
        {
            session::ours();
            ring.latency.store((latency_of(unit) * 48000.0) as i64, Ordering::Relaxed);
        }
        let _ = ring;
        // SAFETY: a unit made ready.
        check(unsafe { AudioOutputUnitStart(unit.0) }, "Play sound")
    }

    /// Fed by `with` until it holds `ahead` frames more than it has played.
    pub fn feed(&self, ahead: u64, with: &mut dyn FnMut(&mut [i16])) {
        self.ring.fill(ahead, with);
    }

    /// How many of the frames it was fed have been heard.
    pub fn heard(&self) -> u64 {
        self.ring.heard()
    }
}

impl Drop for Speaker {
    fn drop(&mut self) {
        // Silent from here. Then it is put away beside: the system takes a
        // twentieth of a second over it, and the window waits for this.
        if let Some(playing) = self.playing.take() {
            self.ring.quiet.store(true, Ordering::Relaxed);
            let _ = std::thread::Builder::new().name("sound put away".into()).spawn(move || drop(playing));
        }
    }
}

/// An iPad's sound, which all its programs share: whose it is, and what it is for.
#[cfg(target_os = "ios")]
mod session {
    use super::{msg_send, null_mut, pooled, AnyObject, CFString, Retained};
    use objc2::class;

    #[link(name = "AVFAudio", kind = "framework")]
    extern "C" {
        static AVAudioSessionCategoryPlayback: &'static CFString;
    }

    fn shared() -> Option<Retained<AnyObject>> {
        // SAFETY: the one there is.
        unsafe { msg_send![class!(AVAudioSession), sharedInstance] }
    }

    /// This program is what is listened to from now on: heard with the switch at its
    /// side on silent too, as any player of music is.
    pub fn ours() {
        pooled(|| {
            let Some(session) = shared() else { return };
            // SAFETY: documented calls; what they could not do they tell, and the sound
            // then plays as the system has it.
            unsafe {
                let _: bool = msg_send![&*session, setCategory: super::object(AVAudioSessionCategoryPlayback), error: null_mut::<*mut AnyObject>()];
                let _: bool = msg_send![&*session, setActive: true, error: null_mut::<*mut AnyObject>()];
            }
        });
    }

    /// Seconds from the unit to the ear.
    pub fn latency() -> f64 {
        pooled(|| shared().map_or(0.0, |session| unsafe { msg_send![&*session, outputLatency] }))
    }
}

/// How long sound takes from the time the device is given to the ear, in
/// seconds: a wireless one's is most of a quarter.
#[cfg(target_os = "ios")]
fn latency_of(unit: &Unit) -> f64 {
    const GLOBAL: u32 = 0;
    const LATENCY: u32 = 12;
    let (mut own, mut size) = (0f64, size_of::<f64>() as u32);
    // SAFETY: a place of the size said, for a double.
    unsafe { AudioUnitGetProperty(unit.0, LATENCY, GLOBAL, 0, (&mut own as *mut f64).cast(), &mut size) };
    let whole = own + session::latency();
    if whole.is_finite() { whole.clamp(0.0, 2.0) } else { 0.0 }
}

#[cfg(target_os = "macos")]
fn latency_of(unit: &Unit) -> f64 {
    const GLOBAL: u32 = 0;
    const LATENCY: u32 = 12;
    const CURRENT_DEVICE: u32 = 2000;
    let (everywhere, output) = (code(b"glob"), code(b"outp"));
    /// A property of a sound device's; the first of several.
    fn told<T: Copy>(object: u32, selector: u32, scope: u32, otherwise: T) -> T {
        let mut value = otherwise;
        let mut size = size_of::<T>() as u32;
        // SAFETY: a place as large as said, for numbers of any pattern of bits.
        let status = unsafe { AudioObjectGetPropertyData(object, &Property { selector, scope, element: 0 }, 0, null(), &mut size, (&mut value as *mut T).cast()) };
        if status == 0 && size as usize == size_of::<T>() { value } else { otherwise }
    }
    let (mut own, mut device) = (0f64, 0u32);
    // SAFETY: places of the sizes said, for a double and a device's number.
    unsafe {
        let mut size = size_of::<f64>() as u32;
        AudioUnitGetProperty(unit.0, LATENCY, GLOBAL, 0, (&mut own as *mut f64).cast(), &mut size);
        size = size_of::<u32>() as u32;
        AudioUnitGetProperty(unit.0, CURRENT_DEVICE, GLOBAL, 0, (&mut device as *mut u32).cast(), &mut size);
    }
    let rate = told(device, code(b"nsrt"), output, 48000f64);
    let stream = told(device, code(b"stm#"), output, 0u32);
    let frames = told(device, code(b"ltnc"), output, 0u32) + told(stream, code(b"ltnc"), everywhere, 0u32);
    let whole = own + f64::from(frames) / rate.max(8000.0);
    if whole.is_finite() { whole.clamp(0.0, 2.0) } else { 0.0 }
}

// ---- Long work ------------------------------------------------------------------

/// While it lives the computer does not fall asleep for want of a hand at it,
/// nor is the program slowed for being out of sight (App Nap): for a render,
/// which is what people walk away from.
pub struct Awake(Retained<AnyObject>);

impl Awake {
    /// `why` is what the system's list of what keeps it awake says.
    pub fn new(why: &str) -> Option<Awake> {
        // NSActivityUserInitiated: work asked for, sleep to wait for it.
        const USER_INITIATED: u64 = 0x00ff_ffff | 1 << 20;
        let why = CFString::from_str(why);
        // SAFETY: documented calls, with a number and a string; what comes back
        // is kept until it is ended.
        pooled(|| unsafe {
            let program: Retained<AnyObject> = msg_send![class!(NSProcessInfo), processInfo];
            let activity: Option<Retained<AnyObject>> = msg_send![&*program, beginActivityWithOptions: USER_INITIATED, reason: object(&*why)];
            activity.map(Awake)
        })
    }
}

impl Drop for Awake {
    fn drop(&mut self) {
        // SAFETY: an activity begun above, ended this once.
        pooled(|| unsafe {
            let program: Retained<AnyObject> = msg_send![class!(NSProcessInfo), processInfo];
            let _: () = msg_send![&*program, endActivity: &*self.0];
        });
    }
}

/// How hot the computer has grown, as the system has it: 0 not at all, 1 a little, 2 so
/// that it is made to go slower, 3 so that it should be let rest. A tablet, which has no
/// fan, comes to 2 within minutes of drawing with all it has: half as fast from then on.
pub fn heat() -> Option<u8> {
    // SAFETY: a documented call, which gives a number.
    let state: isize = pooled(|| unsafe {
        let program: Retained<AnyObject> = msg_send![class!(NSProcessInfo), processInfo];
        msg_send![&*program, thermalState]
    });
    u8::try_from(state).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ring::{HAIR, LATE, SEAM};

    #[test]
    fn long_work_keeps_the_computer_awake_and_no_longer() {
        let why = format!("Wavy-Flo's test {}", std::process::id());
        let listed = || {
            let told = std::process::Command::new("/usr/bin/pmset").args(["-g", "assertions"]).output().unwrap();
            let told = String::from_utf8_lossy(&told.stdout).into_owned();
            told.lines().any(|l| l.contains(&why) && l.contains("PreventUserIdleSystemSleep"))
        };
        let awake = Awake::new(&why).expect("an activity");
        assert!(listed(), "not kept awake");
        drop(awake);
        assert!(!listed(), "still kept awake");
    }

    /// A ring fed frames that say which they are, and what it hands on.
    struct Heard {
        ring: Ring<Clock>,
        next: i16,
    }

    impl Heard {
        fn new(since: Option<i64>) -> Heard {
            Heard { ring: Ring::new(Clock::new(), since), next: 1 }
        }

        fn feed(&mut self, ahead: u64) {
            let next = &mut self.next;
            self.ring.fill(ahead, &mut |out| {
                for frame in out.chunks_exact_mut(2) {
                    (frame[0], frame[1]) = (*next, -*next);
                    *next += 1;
                }
            });
        }

        /// Of the next 512 the one past a seam and the last, as they would be
        /// counted from the first on; silence is 0.
        fn at(&self, heard: i64) -> (i16, i16) {
            let mut out = [7u32; 512];
            self.ring.hand(&mut out, Some(heard));
            for frame in out {
                assert_eq!((frame >> 16) as u16 as i16, -(frame as u16 as i16), "left and right stay together");
            }
            let past = out[SEAM as usize] as u16 as i16;
            ((past - SEAM as i16).max(0), out[511] as u16 as i16)
        }
    }

    #[test]
    fn sound_keeps_to_the_clock_it_was_given() {
        // Heard a little after its time: whole, from its first frame.
        let mut h = Heard::new(Some(10_000));
        h.feed(9600);
        assert_eq!(h.at(10_000 + 1500), (1, 512));
        assert_eq!(h.at(10_000 + 2012), (513, 1024));
        // The computer too busy to mix: silence for want of any, and then not
        // from where it left off but from where it should be.
        h.ring.taken.store(h.ring.put.load(Ordering::Relaxed), Ordering::Relaxed);
        assert_eq!(h.at(10_000 + 12_000), (0, 0));
        h.feed(9600);
        assert_eq!(h.at(10_000 + 14_400), (14_400 - LATE as i16 + 1, 14_400 - LATE as i16 + 512));
        // Two clocks that go apart: nothing is left out for a hair, and then
        // it is crossed over to what is in time.
        assert_eq!(h.at(10_000 + 14_912 + HAIR), (14_912 - LATE as i16 + 1, 14_912 - LATE as i16 + 512));
        let mut out = [0u32; 512];
        h.ring.hand(&mut out, Some(10_000 + 15_424 + HAIR + 100));
        let (before, after) = (15_424 - LATE as i16 + 1, 15_424 - LATE as i16 + HAIR as i16 + 100 + 1);
        assert_eq!((out[0] as u16 as i16, out[SEAM as usize] as u16 as i16), (before, after + SEAM as i16));
        assert!(out[..SEAM as usize].windows(2).all(|w| (0..=5).contains(&(w[1] as u16 as i16 - w[0] as u16 as i16))), "a step in it");

        // A device that begins late (a wireless one): what is late is left out,
        // though more of it than was mixed so far.
        let mut h = Heard::new(Some(0));
        h.feed(4800);
        assert_eq!(h.at(12_000), (0, 0));
        h.feed(9600);
        assert_eq!(h.at(12_512), (12_512 - LATE as i16 + 1, 12_512 - LATE as i16 + 512));
    }

    #[test]
    fn sound_with_no_clock_is_heard_from_its_beginning() {
        let mut h = Heard::new(None);
        assert_eq!((h.at(50_000), h.ring.heard()), ((0, 0), 0), "nothing mixed yet");
        h.feed(1200);
        assert_eq!(h.at(99_000), (1, 512));
        assert_eq!(h.at(99_512), (513, 1024));
        // The end of what there is, then silence; and on from there.
        assert_eq!(h.at(100_024), (1025, 0));
        h.feed(100);
        // As much again as the device asks for at once, whatever was wished.
        assert_eq!(h.ring.put.load(Ordering::Relaxed), 1200 + 1024);
        assert_eq!(h.at(101_000), (1201, 1712));
        // Where the listener is: a sound handed on for later is not heard yet.
        let now = h.ring.clock.now();
        let taken = h.ring.taken.load(Ordering::Relaxed) as i64;
        h.at(now + 4800);
        let heard = h.ring.heard() as i64;
        assert!((taken - 4800..taken - 4300).contains(&heard) || heard == 0, "{heard} of {taken}");
        h.ring.quiet.store(true, Ordering::Relaxed);
        h.feed(9600);
        assert_eq!(h.at(now), (0, 0), "stopped");
    }
}
