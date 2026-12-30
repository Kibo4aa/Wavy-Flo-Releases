//! Windows' own readers and writers (native_media.cpp): footage through
//! Media Foundation's source reader -- decoded on the graphics card and made
//! RGB there by D3D11's video processor driven here, or on the processor by
//! Windows' converter -- a footage's sound as 16-bit stereo PCM at 48 kHz,
//! and an MP4 (H.264 and AAC) through its sink writer, the pictures made
//! Rec. 709 video here. Footage Windows has no decoder for goes to FFmpeg,
//! an animated picture to [`crate::animated`].

use std::mem::{size_of, ManuallyDrop};

use rayon::prelude::*;
use windows::core::{Interface, GUID, HSTRING};
use windows::Win32::Foundation::{HMODULE, RECT, RPC_E_CHANGED_MODE};
use windows::Win32::Graphics::Direct3D::{D3D_DRIVER_TYPE_HARDWARE, D3D_FEATURE_LEVEL_10_0, D3D_FEATURE_LEVEL_10_1, D3D_FEATURE_LEVEL_11_0, D3D_FEATURE_LEVEL_11_1};
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC};
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::StructuredStorage::PROPVARIANT;
use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED};
use windows::Win32::System::Variant::{VARIANT, VT_I8, VT_UI4, VT_UI8};

use crate::animated::{is_animated_image_name, AnimatedImageFootage};
use crate::sequence::{is_image_sequence_name, ImageSequenceFootage};
use crate::ffmpeg::FFmpegFootage;
use crate::footage::{FrameSource, Shown};
pub use crate::yuv::rec709_nv12;
use crate::{Error, Picture};

fn check<T>(r: windows::core::Result<T>, operation: &str) -> Result<T, Error> {
    r.map_err(|e| format!("{operation} (Windows error 0x{:08x})", e.code().0 as u32))
}

const FIRST_VIDEO: u32 = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;
const FIRST_AUDIO: u32 = MF_SOURCE_READER_FIRST_AUDIO_STREAM.0 as u32;
const END_OF_STREAM: u32 = MF_SOURCE_READERF_ENDOFSTREAM.0 as u32;

unsafe fn media_type(major: &GUID, subtype: &GUID) -> Result<IMFMediaType, Error> {
    let t = check(MFCreateMediaType(), "Create media type")?;
    check(t.SetGUID(&MF_MT_MAJOR_TYPE, major), "Set major type")?;
    check(t.SetGUID(&MF_MT_SUBTYPE, subtype), "Set subtype")?;
    Ok(t)
}

unsafe fn sample(bytes: &[u8], time: i64, duration: i64) -> Result<IMFSample, Error> {
    let buffer = check(MFCreateMemoryBuffer(bytes.len() as u32), "Allocate media buffer")?;
    let mut data = std::ptr::null_mut();
    check(buffer.Lock(&mut data, None, None), "Lock media buffer")?;
    std::ptr::copy_nonoverlapping(bytes.as_ptr(), data, bytes.len());
    let _ = buffer.Unlock();
    check(buffer.SetCurrentLength(bytes.len() as u32), "Set buffer length")?;
    let result = check(MFCreateSample(), "Create sample")?;
    check(result.AddBuffer(&buffer), "Add media buffer")?;
    check(result.SetSampleTime(time), "Set sample time")?;
    check(result.SetSampleDuration(duration), "Set sample duration")?;
    Ok(result)
}

/// The graphics card's video decoder, for a reader to decode on.
struct VideoCard {
    device: ID3D11Device,
    manager: IMFDXGIDeviceManager,
}

/// WAVY_VIDEO_DECODE=software keeps every reader on the processor.
fn software_decode_wanted() -> bool {
    std::env::var("WAVY_VIDEO_DECODE").is_ok_and(|v| v == "software")
}

unsafe fn make_video_card() -> Option<VideoCard> {
    let levels = [D3D_FEATURE_LEVEL_11_1, D3D_FEATURE_LEVEL_11_0, D3D_FEATURE_LEVEL_10_1, D3D_FEATURE_LEVEL_10_0];
    let mut device = None;
    D3D11CreateDevice(
        None,
        D3D_DRIVER_TYPE_HARDWARE,
        HMODULE::default(),
        D3D11_CREATE_DEVICE_VIDEO_SUPPORT | D3D11_CREATE_DEVICE_BGRA_SUPPORT,
        Some(&levels),
        D3D11_SDK_VERSION,
        Some(&mut device),
        None,
        None,
    )
    .ok()?;
    let device: ID3D11Device = device?;
    // The decoder and the converter after it use the device from threads of
    // their own.
    if let Ok(threads) = device.cast::<ID3D11Multithread>() {
        let _ = threads.SetMultithreadProtected(true);
    }
    let mut token = 0u32;
    let mut manager = None;
    MFCreateDXGIDeviceManager(&mut token, &mut manager).ok()?;
    let manager = manager?;
    manager.ResetDevice(&device, token).ok()?;
    Some(VideoCard { device, manager })
}

unsafe fn frame_size(t: &IMFMediaType) -> Option<(u32, u32)> {
    let v = t.GetUINT64(&MF_MT_FRAME_SIZE).ok()?;
    Some(((v >> 32) as u32, v as u32))
}

unsafe fn aperture(t: Option<&IMFMediaType>) -> Option<MFVideoArea> {
    let t = t?;
    let mut area = MFVideoArea::default();
    let bytes = std::slice::from_raw_parts_mut(&mut area as *mut MFVideoArea as *mut u8, size_of::<MFVideoArea>());
    let mut size = 0u32;
    t.GetBlob(&MF_MT_MINIMUM_DISPLAY_APERTURE, bytes, Some(&mut size)).ok()?;
    (size as usize == size_of::<MFVideoArea>()).then_some(area)
}

/// The footage's size as shown: the decoded format's display aperture, or
/// the stream's own, or else the whole decoded frame.
unsafe fn display_size(source: &IMFSourceReader) -> (u32, u32) {
    let Ok(t) = source.GetCurrentMediaType(FIRST_VIDEO) else { return (0, 0) };
    let Some((w, h)) = frame_size(&t).filter(|&(w, h)| w > 0 && h > 0) else { return (0, 0) };
    let fits = |a: &MFVideoArea| a.Area.cx > 0 && a.Area.cy > 0 && a.Area.cx <= w as i32 && a.Area.cy <= h as i32;
    if let Some(a) = aperture(Some(&t)).filter(fits) {
        return (a.Area.cx as u32, a.Area.cy as u32);
    }
    if let Some(a) = aperture(source.GetNativeMediaType(FIRST_VIDEO, 0).ok().as_ref()).filter(fits) {
        return (a.Area.cx as u32, a.Area.cy as u32);
    }
    (w, h)
}

fn position(time: i64) -> PROPVARIANT {
    let mut pv = PROPVARIANT::default();
    unsafe {
        let inner = &mut *pv.Anonymous.Anonymous;
        inner.vt = VT_I8;
        inner.Anonymous.hVal = time;
    }
    pv
}

/// When a reader's first picture says it starts. An MP4 with B-frames
/// carries its pictures' times shifted by the reordering delay and an edit
/// list that takes the shift away; Windows does not apply the list. The
/// footage's own start is where its first picture is.
unsafe fn first_picture_time(source: &IMFSourceReader) -> i64 {
    let mut frame: Option<IMFSample> = None;
    let mut timestamp = 0i64;
    for _ in 0..8 {
        if frame.is_some() {
            break;
        }
        let mut flags = 0u32;
        if source.ReadSample(FIRST_VIDEO, 0, None, Some(&mut flags), Some(&mut timestamp), Some(&mut frame)).is_err() || flags & END_OF_STREAM != 0 {
            break;
        }
    }
    let _ = source.SetCurrentPosition(&GUID::zeroed(), &position(0));
    if frame.is_some() && timestamp > 0 && timestamp < 20_000_000 {
        timestamp
    } else {
        0
    }
}

unsafe fn reader(path: &str, video: bool, card: Option<&IMFDXGIDeviceManager>) -> Result<IMFSourceReader, Error> {
    let mut attrs = None;
    check(MFCreateAttributes(&mut attrs, 4), "Reader attributes")?;
    let attrs = attrs.ok_or("Reader attributes")?;
    if video {
        if let Some(card) = card {
            // Decoded and turned into RGB on the card; the picture is read back once.
            check(attrs.SetUnknown(&MF_SOURCE_READER_D3D_MANAGER, card), "Use the graphics card")?;
            check(attrs.SetUINT32(&MF_SOURCE_READER_ENABLE_ADVANCED_VIDEO_PROCESSING, 1), "Enable video conversion on the card")?;
            check(attrs.SetUINT32(&MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, 1), "Enable hardware decoders")?;
        } else {
            check(attrs.SetUINT32(&MF_SOURCE_READER_ENABLE_VIDEO_PROCESSING, 1), "Enable video conversion")?;
        }
    }
    let result = check(MFCreateSourceReaderFromURL(&HSTRING::from(path), &attrs), "Open source media")?;
    check(result.SetStreamSelection(MF_SOURCE_READER_ALL_STREAMS.0 as u32, false), "Deselect source streams")?;
    Ok(result)
}

unsafe fn audio_format(t: &IMFMediaType, aac: bool) -> Result<(), Error> {
    check(t.SetUINT32(&MF_MT_AUDIO_NUM_CHANNELS, 2), "Audio channels")?;
    check(t.SetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND, 48000), "Audio sample rate")?;
    check(t.SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, 16), "Audio bit depth")?;
    check(t.SetUINT32(&MF_MT_AUDIO_AVG_BYTES_PER_SECOND, if aac { 24000 } else { 192000 }), "Audio rate")?;
    if !aac {
        check(t.SetUINT32(&MF_MT_AUDIO_BLOCK_ALIGNMENT, 4), "Audio alignment")?;
    }
    Ok(())
}

/// Rows of BGRA copied across the cores from `top` (rows `stride` apart),
/// the fourth byte -- RGB32's padding, not decoded alpha -- made opaque.
fn opaque_rows(top: &[u8], stride: usize, x: usize, y: usize, width: usize, height: usize) -> Picture {
    let mut data = vec![0u8; width * height * 4];
    data.par_chunks_mut(width * 4).enumerate().for_each(|(row, out)| {
        let from = (row + y) * stride + x * 4;
        out.copy_from_slice(&top[from..from + width * 4]);
        for px in out.chunks_exact_mut(4) {
            px[3] = 255;
        }
    });
    Picture::new(width as u32, height as u32, data, false)
}

/// decodedPicture: a decoded RGB32 sample as a picture, the part of it the
/// display aperture shows.
unsafe fn decoded_picture(video: &IMFSourceReader, frame: &IMFSample) -> Result<Picture, Error> {
    let t = check(video.GetCurrentMediaType(FIRST_VIDEO), "Read decoded video format")?;
    let (w, h) = frame_size(&t).ok_or("Read video dimensions")?;
    if w == 0 || h == 0 || u64::from(w) * u64::from(h) > 100_000_000 {
        return Err("Unsupported video dimensions".into());
    }
    // A movie is coded in whole 16-pixel blocks, so one 1080 high comes out
    // of the decoder 1088 high: the rows below the picture are padding.
    let (mut crop_x, mut crop_y, mut cw, mut ch) = (0usize, 0usize, w as usize, h as usize);
    let fits = |a: &MFVideoArea| {
        let (x, y, aw, ah) = (i32::from(a.OffsetX.value), i32::from(a.OffsetY.value), a.Area.cx, a.Area.cy);
        aw > 0 && ah > 0 && x >= 0 && y >= 0 && x + aw <= w as i32 && y + ah <= h as i32
    };
    let area = aperture(Some(&t)).filter(fits).or_else(|| aperture(video.GetNativeMediaType(FIRST_VIDEO, 0).ok().as_ref()).filter(fits));
    if let Some(a) = area {
        (crop_x, crop_y, cw, ch) = (a.OffsetX.value as usize, a.OffsetY.value as usize, a.Area.cx as usize, a.Area.cy as usize);
    }
    let buffer = check(frame.ConvertToContiguousBuffer(), "Read video pixels")?;
    if let Ok(two_d) = buffer.cast::<IMF2DBuffer>() {
        let mut data = std::ptr::null_mut();
        let mut pitch = 0i32;
        check(two_d.Lock2D(&mut data, &mut pitch), "Lock video surface")?;
        let picture = if pitch > 0 {
            let rows = std::slice::from_raw_parts(data, pitch as usize * (crop_y + ch));
            Ok(opaque_rows(rows, pitch as usize, crop_x, crop_y, cw, ch))
        } else {
            Err("Invalid decoded video stride".to_string())
        };
        let _ = two_d.Unlock2D();
        return picture;
    }
    let mut data = std::ptr::null_mut();
    let mut length = 0u32;
    check(buffer.Lock(&mut data, None, Some(&mut length)), "Lock video pixels")?;
    let stride = t.GetUINT32(&MF_MT_DEFAULT_STRIDE).map(|s| s as i32).unwrap_or(-((w * 4) as i32));
    let size = i64::from(stride).unsigned_abs();
    if size < u64::from(w) * 4 || size * u64::from(h) > u64::from(length) {
        let _ = buffer.Unlock();
        return Err("Invalid decoded video stride".into());
    }
    let all = std::slice::from_raw_parts(data, length as usize);
    let picture = if stride > 0 {
        opaque_rows(all, size as usize, crop_x, crop_y, cw, ch)
    } else {
        // Bottom up: the first row shown is the last in memory.
        let mut data = vec![0u8; cw * ch * 4];
        data.par_chunks_mut(cw * 4).enumerate().for_each(|(row, out)| {
            let from = (h as usize - 1 - (row + crop_y)) * size as usize + crop_x * 4;
            out.copy_from_slice(&all[from..from + cw * 4]);
            for px in out.chunks_exact_mut(4) {
                px[3] = 255;
            }
        });
        Picture::new(cw as u32, ch as u32, data, false)
    };
    let _ = buffer.Unlock();
    Ok(picture)
}

/// CardConverter: the decoder's pictures turned into BGRA and made the size
/// wanted on the card itself, then read back through a staging texture of
/// our own.
struct CardConverter {
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    video: ID3D11VideoDevice,
    video_context: ID3D11VideoContext,
    made: Option<Converter>,
}

struct Converter {
    enumerator: ID3D11VideoProcessorEnumerator,
    processor: ID3D11VideoProcessor,
    target: ID3D11Texture2D,
    staging: ID3D11Texture2D,
    output_view: ID3D11VideoProcessorOutputView,
    sizes: (u32, u32, u32, u32),
}

impl CardConverter {
    unsafe fn new(device: &ID3D11Device) -> Result<CardConverter, Error> {
        let context = check(device.GetImmediateContext(), "No video processor on this card")?;
        let video = device.cast::<ID3D11VideoDevice>().map_err(|_| "No video processor on this card".to_string())?;
        let video_context = context.cast::<ID3D11VideoContext>().map_err(|_| "No video processor on this card".to_string())?;
        Ok(CardConverter { device: device.clone(), context, video, video_context, made: None })
    }

    unsafe fn prepare(&mut self, in_w: u32, in_h: u32, out_w: u32, out_h: u32) -> Result<(), Error> {
        if self.made.as_ref().is_some_and(|m| m.sizes == (in_w, in_h, out_w, out_h)) {
            return Ok(());
        }
        self.made = None;
        let desc = D3D11_VIDEO_PROCESSOR_CONTENT_DESC {
            InputFrameFormat: D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE,
            InputWidth: in_w,
            InputHeight: in_h,
            OutputWidth: out_w,
            OutputHeight: out_h,
            Usage: D3D11_VIDEO_USAGE_OPTIMAL_SPEED,
            ..Default::default()
        };
        let enumerator = check(self.video.CreateVideoProcessorEnumerator(&desc), "Set up the card's video converter")?;
        let processor = check(self.video.CreateVideoProcessor(&enumerator, 0), "Make the card's video converter")?;
        let mut texture = D3D11_TEXTURE2D_DESC {
            Width: out_w,
            Height: out_h,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: D3D11_BIND_RENDER_TARGET.0 as u32,
            CPUAccessFlags: 0,
            MiscFlags: 0,
        };
        let mut target = None;
        check(self.device.CreateTexture2D(&texture, None, Some(&mut target)), "Make the converted picture")?;
        let target = target.ok_or("Make the converted picture")?;
        texture.Usage = D3D11_USAGE_STAGING;
        texture.BindFlags = 0;
        texture.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0 as u32;
        let mut staging = None;
        check(self.device.CreateTexture2D(&texture, None, Some(&mut staging)), "Make the picture to read back")?;
        let staging = staging.ok_or("Make the picture to read back")?;
        let view_desc = D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC {
            ViewDimension: D3D11_VPOV_DIMENSION_TEXTURE2D,
            Anonymous: D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC_0 { Texture2D: D3D11_TEX2D_VPOV { MipSlice: 0 } },
        };
        let mut output_view = None;
        check(
            self.video.CreateVideoProcessorOutputView(&target, &enumerator, &view_desc, Some(&mut output_view)),
            "Point the converter at its picture",
        )?;
        let output_view = output_view.ok_or("Point the converter at its picture")?;
        self.made = Some(Converter { enumerator, processor, target, staging, output_view, sizes: (in_w, in_h, out_w, out_h) });
        Ok(())
    }

    /// One decoded picture (a slice of the decoder's texture array), the
    /// part of it that is shown, at `out`, its colours read as `matrix709`
    /// and `full_range` say.
    #[allow(clippy::too_many_arguments)]
    unsafe fn convert(&mut self, texture: &ID3D11Texture2D, slice: u32, shown: (i32, i32, i32, i32), out: (u32, u32), matrix709: bool, full_range: bool) -> Result<Picture, Error> {
        let mut input = D3D11_TEXTURE2D_DESC::default();
        texture.GetDesc(&mut input);
        self.prepare(input.Width, input.Height, out.0, out.1)?;
        let m = self.made.as_ref().ok_or("Make the card's video converter")?;
        let view_desc = D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC {
            FourCC: 0,
            ViewDimension: D3D11_VPIV_DIMENSION_TEXTURE2D,
            Anonymous: D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC_0 { Texture2D: D3D11_TEX2D_VPIV { MipSlice: 0, ArraySlice: slice } },
        };
        let mut view = None;
        check(self.video.CreateVideoProcessorInputView(texture, &m.enumerator, &view_desc, Some(&mut view)), "Read the decoded picture on the card")?;
        let (x, y, w, h) = shown;
        let source = RECT { left: x, top: y, right: x + w, bottom: y + h };
        let target = RECT { left: 0, top: 0, right: out.0 as i32, bottom: out.1 as i32 };
        let vc = &self.video_context;
        vc.VideoProcessorSetStreamFrameFormat(&m.processor, 0, D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE);
        vc.VideoProcessorSetStreamSourceRect(&m.processor, 0, true, Some(&source));
        vc.VideoProcessorSetStreamDestRect(&m.processor, 0, true, Some(&target));
        vc.VideoProcessorSetOutputTargetRect(&m.processor, true, Some(&target));
        // D3D11_VIDEO_PROCESSOR_COLOR_SPACE: Usage 1 bit, RGB_Range 1,
        // YCbCr_Matrix 1, YCbCr_xvYCC 1, Nominal_Range 2.
        let range = if full_range { D3D11_VIDEO_PROCESSOR_NOMINAL_RANGE_0_255 } else { D3D11_VIDEO_PROCESSOR_NOMINAL_RANGE_16_235 };
        let in_space = D3D11_VIDEO_PROCESSOR_COLOR_SPACE { _bitfield: (u32::from(matrix709) << 2) | ((range.0 as u32) << 4) };
        vc.VideoProcessorSetStreamColorSpace(&m.processor, 0, &in_space);
        // Full-range RGB.
        let out_space = D3D11_VIDEO_PROCESSOR_COLOR_SPACE { _bitfield: 0 };
        vc.VideoProcessorSetOutputColorSpace(&m.processor, &out_space);
        let stream = D3D11_VIDEO_PROCESSOR_STREAM { Enable: true.into(), pInputSurface: ManuallyDrop::new(view), ..Default::default() };
        let streams = [stream];
        let blt = vc.VideoProcessorBlt(&m.processor, &m.output_view, 0, &streams);
        let [stream] = streams;
        drop(ManuallyDrop::into_inner(stream.pInputSurface));
        check(blt, "Convert the picture on the card")?;
        self.context.CopyResource(&m.staging, &m.target);
        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        check(self.context.Map(&m.staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped)), "Read the picture back")?;
        let pitch = mapped.RowPitch as usize;
        let rows = std::slice::from_raw_parts(mapped.pData as *const u8, pitch * out.1 as usize);
        let picture = opaque_rows(rows, pitch, 0, 0, out.0 as usize, out.1 as usize);
        self.context.Unmap(&m.staging, 0);
        Ok(picture)
    }
}

/// codedPicture: the decoder's picture, where it shows, and how its
/// colours are coded -- as Windows' own converter reads them: the stream's
/// matrix and range when it says, else Rec. 709 for a picture 720 high or
/// more and Rec. 601 below.
unsafe fn coded_picture(source: &IMFSourceReader) -> ((i32, i32, i32, i32), bool, bool) {
    let t = source.GetCurrentMediaType(FIRST_VIDEO).ok();
    let native = source.GetNativeMediaType(FIRST_VIDEO, 0).ok();
    let (w, h) = t.as_ref().and_then(|t| frame_size(t)).unwrap_or((0, 0));
    let mut shown = (0, 0, w as i32, h as i32);
    for from in [t.as_ref(), native.as_ref()] {
        if let Some(a) = aperture(from) {
            if a.Area.cx > 0 && a.Area.cy > 0 && i32::from(a.OffsetX.value) + a.Area.cx <= w as i32 && i32::from(a.OffsetY.value) + a.Area.cy <= h as i32 {
                shown = (i32::from(a.OffsetX.value), i32::from(a.OffsetY.value), a.Area.cx, a.Area.cy);
                break;
            }
        }
    }
    let matrix = native.as_ref().and_then(|n| n.GetUINT32(&MF_MT_YUV_MATRIX).ok()).unwrap_or(0) as i32;
    let matrix709 = matrix == MFVideoTransferMatrix_BT709.0 || (matrix != MFVideoTransferMatrix_BT601.0 && shown.3 >= 720);
    let full_range = native.as_ref().and_then(|n| n.GetUINT32(&MF_MT_VIDEO_NOMINAL_RANGE).ok()).is_some_and(|r| r as i32 == MFNominalRange_0_255.0);
    (shown, matrix709, full_range)
}

/// NativeMedia: footage read, sound decoded and movies written through
/// Windows' own readers and writers. One per thread (Media Foundation's
/// objects stay on the thread that made them).
pub struct Media {
    com: bool,
    mf: bool,
    writer: Option<IMFSinkWriter>,
    video: Option<IMFSourceReader>,
    video_path: String,
    // The picture the reader last decoded and the one before it, and where
    // the reader stands: a request for either again, or for one a little
    // later, needs no seek.
    last: Option<Picture>,
    earlier: Option<Picture>,
    last_start: i64,
    last_end: i64,
    earlier_start: i64,
    earlier_end: i64,
    ended: bool,
    video_stream: u32,
    audio_stream: u32,
    /// The encoder's own controls, a key picture forced every so many; and
    /// how many pictures it has had.
    codec: Option<ICodecAPI>,
    key_every: u32,
    written: u64,
    with_audio: bool,
    card: Option<VideoCard>,
    card_tried: bool,
    decoding_on_card: bool,
    // The reader hands over the decoder's own NV12 pictures for our
    // converter; false where Windows' converter does it.
    nv12: bool,
    converter_broken: bool,
    converter: Option<CardConverter>,
    ffmpeg: Option<FFmpegFootage>,
    animated: Option<AnimatedImageFootage>,
    sequence: Option<ImageSequenceFootage>,
    shrink: u32,
    footage: (u32, u32),
    // Where the reader's first picture stands (first_picture_time).
    time_offset: i64,
    // How long the footage runs on the reader's clock; 0 when it does not say.
    duration: i64,
}

impl Media {
    pub fn new() -> Result<Media, Error> {
        unsafe {
            let hr = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            let com = hr.is_ok();
            if !com && hr != RPC_E_CHANGED_MODE {
                return Err(format!("Initialize COM (Windows error 0x{:08x})", hr.0 as u32));
            }
            if let Err(e) = MFStartup(MF_VERSION, MFSTARTUP_FULL) {
                if com {
                    CoUninitialize();
                }
                return Err(format!("Start Media Foundation (Windows error 0x{:08x})", e.code().0 as u32));
            }
            Ok(Media {
                com,
                mf: true,
                writer: None,
                video: None,
                video_path: String::new(),
                last: None,
                earlier: None,
                last_start: -1,
                last_end: -1,
                earlier_start: -1,
                earlier_end: -1,
                ended: false,
                video_stream: 0,
                codec: None,
                key_every: 0,
                written: 0,
                audio_stream: 0,
                with_audio: false,
                card: None,
                card_tried: false,
                decoding_on_card: false,
                nv12: false,
                converter_broken: std::env::var("WAVY_VIDEO_CONVERTER").is_ok_and(|v| v == "windows"),
                converter: None,
                ffmpeg: None,
                animated: None,
                sequence: None,
                shrink: 1,
                footage: (0, 0),
                time_offset: 0,
                duration: 0,
            })
        }
    }

    fn forget_pictures(&mut self) {
        self.last = None;
        self.earlier = None;
        (self.last_start, self.last_end, self.earlier_start, self.earlier_end) = (-1, -1, -1, -1);
        self.ended = false;
    }

    /// A reader of the footage's pictures, on the card when there is one:
    /// the decoder's NV12 for our converter, or Windows' RGB32. Whether it
    /// is on the card and gives the decoder's own pictures.
    unsafe fn open_video(&mut self, path: &str) -> Result<(IMFSourceReader, bool, bool), Error> {
        if !self.card_tried {
            self.card_tried = true;
            if !software_decode_wanted() {
                self.card = make_video_card();
            }
        }
        let open = |manager: Option<&IMFDXGIDeviceManager>, format: &GUID| -> Result<IMFSourceReader, Error> {
            let source = reader(path, true, manager)?;
            let t = media_type(&MFMediaType_Video, format)?;
            check(source.SetCurrentMediaType(FIRST_VIDEO, None, &t), "Decode RGB32 video")?;
            check(source.SetStreamSelection(FIRST_VIDEO, true), "Select video stream")?;
            Ok(source)
        };
        if let Some(card) = &self.card {
            let (device, manager) = (card.device.clone(), card.manager.clone());
            if !self.converter_broken {
                let converter = match self.converter.take() {
                    Some(c) => Ok(c),
                    None => CardConverter::new(&device),
                };
                if let Ok(c) = converter {
                    self.converter = Some(c);
                    if let Ok(source) = open(Some(&manager), &MFVideoFormat_NV12) {
                        return Ok((source, true, true));
                    }
                }
            }
            if let Ok(source) = open(Some(&manager), &MFVideoFormat_RGB32) {
                return Ok((source, true, false));
            }
        }
        Ok((open(None, &MFVideoFormat_RGB32)?, false, false))
    }

    /// A sample as a picture: through our converter when it is the
    /// decoder's own, at 1/shrink of the footage's size; Windows' RGB32 as
    /// it comes.
    unsafe fn picture(&mut self, source: &IMFSourceReader, sample: &IMFSample, decoder_pictures: bool) -> Result<Picture, Error> {
        if !decoder_pictures {
            return decoded_picture(source, sample);
        }
        let buffer = check(sample.GetBufferByIndex(0), "Read video pixels")?;
        let on_card = buffer.cast::<IMFDXGIBuffer>().map_err(|_| "Read the decoded picture on the card".to_string())?;
        let mut raw = std::ptr::null_mut();
        check(on_card.GetResource(&ID3D11Texture2D::IID, &mut raw), "Read the decoded picture on the card")?;
        let texture = ID3D11Texture2D::from_raw(raw);
        let slice = check(on_card.GetSubresourceIndex(), "Read the decoded picture on the card")?;
        let (shown, matrix709, full_range) = coded_picture(source);
        let shrink = self.shrink as i32;
        let out = if shrink > 1 { (2.max((shown.2 / shrink) & !1) as u32, 2.max((shown.3 / shrink) & !1) as u32) } else { (shown.2 as u32, shown.3 as u32) };
        let converter = self.converter.as_mut().ok_or("No video processor on this card")?;
        converter.convert(&texture, slice, shown, out, matrix709, full_range)
    }

    /// videoFrame: the picture on screen in `path` at `time` (100 ns), and
    /// when it starts and how long it stays. A request for a time a little
    /// after the last reads on instead of seeking.
    pub fn video_frame(&mut self, path: &str, time: i64) -> Result<Shown, Error> {
        match self.video_frame_at(path, time) {
            Ok(shown) => Ok(shown),
            Err(error) => {
                // Our converter failing: Windows' on the same card.
                if self.nv12 && !self.converter_broken {
                    self.converter_broken = true;
                    self.video_path.clear();
                    if let Ok(shown) = self.video_frame_at(path, time) {
                        return Ok(shown);
                    }
                }
                // A card that cannot decode this footage after all: the
                // processor can.
                if !self.decoding_on_card {
                    return Err(error);
                }
                self.card = None;
                self.video_path.clear();
                self.video_frame_at(path, time)
            }
        }
    }

    fn video_frame_at(&mut self, path: &str, time: i64) -> Result<Shown, Error> {
        let mut time = time.max(0);
        if self.video_path != path {
            self.video = None;
            self.ffmpeg = None;
            self.animated = None;
            self.sequence = None;
            // A numbered run of pictures, by its rate.
            if is_image_sequence_name(path) {
                let mut footage = ImageSequenceFootage::open(path).ok_or("The pictures of the run cannot be read")?;
                footage.set_shrink(self.shrink);
                self.footage = footage.size();
                self.decoding_on_card = false;
                self.video_path = path.to_string();
                self.forget_pictures();
                return Ok(self.sequence.insert(footage).frame(time));
            }
            // An animated picture, frame by frame at its own times: Windows'
            // readers take a GIF for a still.
            if is_animated_image_name(path) {
                let mut footage = AnimatedImageFootage::new();
                if !footage.open(path) {
                    return Err("The animated picture cannot be read".into());
                }
                footage.set_shrink(self.shrink);
                self.footage = footage.size();
                self.animated = Some(footage);
                self.decoding_on_card = false;
                self.video_path = path.to_string();
                self.forget_pictures();
                return self.animated.as_mut().map(|a| a.frame(time)).ok_or_else(|| "The animated picture cannot be read".to_string());
            }
            let opened = unsafe { self.open_video(path) };
            match opened {
                Ok((source, on_card, nv12)) => unsafe {
                    self.decoding_on_card = on_card;
                    self.nv12 = nv12;
                    self.footage = display_size(&source);
                    self.time_offset = first_picture_time(&source);
                    self.duration = match source.GetPresentationAttribute(MF_SOURCE_READER_MEDIASOURCE.0 as u32, &MF_PD_DURATION) {
                        Ok(length) if length.Anonymous.Anonymous.vt == VT_UI8 => length.Anonymous.Anonymous.Anonymous.uhVal as i64,
                        _ => 0,
                    };
                    self.video = Some(source);
                },
                Err(error) => {
                    self.decoding_on_card = false;
                    self.nv12 = false;
                    // No decoder of Windows' own for it: FFmpeg's, when there is one.
                    let mut footage = FFmpegFootage::new();
                    if !footage.open(path) {
                        return Err(error);
                    }
                    footage.set_shrink(self.shrink);
                    self.footage = footage.size();
                    self.ffmpeg = Some(footage);
                }
            }
            self.video_path = path.to_string();
            self.forget_pictures();
        }
        if let Some(a) = self.animated.as_mut() {
            return Ok(a.frame(time));
        }
        if let Some(q) = self.sequence.as_mut() {
            return Ok(q.frame(time));
        }
        if let Some(f) = self.ffmpeg.as_mut() {
            return f.frame(time);
        }
        let source = self.video.clone().ok_or("Open source media")?;
        // On the reader's own clock from here.
        time += self.time_offset;
        let offset = self.time_offset;
        let give = |picture: &Picture, from: i64, until: i64| Shown { picture: picture.clone(), start: from - offset, length: 0i64.max(until - from) };
        // The same picture again: a slowed or frozen stretch asks for it many times.
        if let Some(last) = &self.last {
            if time >= self.last_start && time < self.last_end {
                return Ok(give(last, self.last_start, self.last_end));
            }
        }
        if let Some(earlier) = &self.earlier {
            if time >= self.earlier_start && time < self.earlier_end {
                return Ok(give(earlier, self.earlier_start, self.earlier_end));
            }
        }
        // A little ahead of where the reader stands is read on to; seeking
        // goes back to a key frame and decodes forward from there.
        let onward = self.last.is_some() && !self.ended && time >= self.last_end && time - self.last_end < 20_000_000;
        let mut previous: Option<(Picture, i64, i64)> = None;
        if onward {
            previous = self.last.clone().map(|p| (p, self.last_start, self.last_end));
        } else {
            // Past the end, from inside it: Windows refuses a seek beyond the
            // footage, and the time asked for there is its last picture.
            let at = if self.duration > 0 { time.min(0i64.max(self.duration - 1)) } else { time };
            unsafe { check(source.SetCurrentPosition(&GUID::zeroed(), &position(at)), "Seek video")? };
            self.forget_pictures();
        }
        // The last picture passed over on the way: a time after the
        // footage's end is given it.
        let mut passed: Option<(IMFSample, i64, i64)> = None;
        for _ in 0..10000 {
            let mut frame: Option<IMFSample> = None;
            let (mut flags, mut timestamp) = (0u32, 0i64);
            unsafe {
                check(source.ReadSample(FIRST_VIDEO, 0, None, Some(&mut flags), Some(&mut timestamp), Some(&mut frame)), "Read video frame")?;
            }
            if flags & END_OF_STREAM != 0 {
                self.ended = true;
                if let Some((picture, from, until)) = &previous {
                    return Ok(give(picture, *from, (*until).max(time + 1)));
                }
                if let Some((sample, from, until)) = passed {
                    let last = unsafe { self.picture(&source, &sample, self.nv12)? };
                    self.last = Some(last.clone());
                    self.last_start = from;
                    self.last_end = until.max(time + 1);
                    return Ok(give(&last, from, self.last_end));
                }
                return Err("Video ended before requested frame".into());
            }
            let Some(frame) = frame else { continue };
            let duration = unsafe { frame.GetSampleDuration().unwrap_or(0) };
            if duration > 0 && timestamp + duration <= time {
                passed = Some((frame, timestamp, timestamp + duration));
                continue;
            }
            let image = unsafe { self.picture(&source, &frame, self.nv12)? };
            let end = if duration > 0 { timestamp + duration } else { timestamp + 1 };
            self.earlier = self.last.take();
            (self.earlier_start, self.earlier_end) = (self.last_start, self.last_end);
            self.last = Some(image.clone());
            (self.last_start, self.last_end) = (timestamp, end);
            if timestamp > time {
                if let Some((picture, from, _)) = &previous {
                    return Ok(give(picture, *from, timestamp));
                }
            }
            if timestamp >= time || (duration > 0 && end > time) {
                return Ok(give(&image, timestamp, end));
            }
            previous = Some((image, timestamp, end));
        }
        Err("Video seek exceeded decode limit".into())
    }

    /// Whether the last video opened decodes on the graphics card.
    pub fn decodes_on_card(&self) -> bool {
        self.decoding_on_card
    }

    /// Pictures made 1/2 or 1/4 the footage's size, for a viewer that shows
    /// it no larger. Where only the processor decodes, whole.
    pub fn set_shrink(&mut self, divisor: u32) {
        let divisor = divisor.clamp(1, 4);
        if divisor == self.shrink {
            return;
        }
        self.shrink = divisor;
        // Pictures already made are another size now.
        self.last = None;
        self.earlier = None;
        (self.last_start, self.last_end, self.earlier_start, self.earlier_end) = (-1, -1, -1, -1);
        if let Some(f) = self.ffmpeg.as_mut() {
            f.set_shrink(divisor);
        }
        if let Some(a) = self.animated.as_mut() {
            a.set_shrink(divisor);
        }
        if let Some(q) = self.sequence.as_mut() {
            q.set_shrink(divisor);
        }
    }

    /// The footage's own size as shown, whatever size the pictures are made
    /// at; (0, 0) before any is open.
    pub fn footage_size(&self) -> (u32, u32) {
        self.footage
    }

    /// Whether this system's decoders can turn `path` into pictures at all.
    pub fn opens_video(&mut self, path: &str) -> bool {
        if is_image_sequence_name(path) {
            return ImageSequenceFootage::open(path).is_some();
        }
        if is_animated_image_name(path) {
            return AnimatedImageFootage::new().open(path);
        }
        match unsafe { self.open_video(path) } {
            Ok(_) => true,
            Err(_) => FFmpegFootage::new().open(path),
        }
    }

    /// Whether the last video opened is read through FFmpeg.
    pub fn decodes_through_ffmpeg(&self) -> bool {
        self.ffmpeg.is_some()
    }

    /// readVideo: every picture from `from` on, in order, seeking once;
    /// `picture` gets each with its start time (100 ns) and returning false
    /// stops. False if the file has no video the readers can turn into RGB.
    pub fn read_video(&mut self, path: &str, from: i64, picture: &mut dyn FnMut(i64, &Picture) -> bool) -> Result<bool, Error> {
        if is_image_sequence_name(path) {
            return Ok(ImageSequenceFootage::open(path).is_some_and(|mut q| q.read_on(from, picture)));
        }
        if is_animated_image_name(path) {
            let mut footage = AnimatedImageFootage::new();
            return Ok(footage.open(path) && footage.read_on(from, picture));
        }
        // A reader of its own, so this never disturbs the one video_frame keeps.
        let (source, _, decoder_pictures) = match unsafe { self.open_video(path) } {
            Ok(opened) => opened,
            Err(_) => {
                let mut footage = FFmpegFootage::new();
                if !footage.open(path) {
                    return Ok(false);
                }
                return footage.read_on(from, picture);
            }
        };
        unsafe {
            let offset = first_picture_time(&source);
            if from > 0 {
                check(source.SetCurrentPosition(&GUID::zeroed(), &position(from + offset)), "Seek video")?;
            }
            loop {
                let mut frame: Option<IMFSample> = None;
                let (mut flags, mut timestamp) = (0u32, 0i64);
                check(source.ReadSample(FIRST_VIDEO, 0, None, Some(&mut flags), Some(&mut timestamp), Some(&mut frame)), "Read video frame")?;
                if flags & END_OF_STREAM != 0 {
                    return Ok(true);
                }
                let Some(frame) = frame else { continue };
                let image = self.picture(&source, &frame, decoder_pictures)?;
                if !picture(timestamp - offset, &image) {
                    return Ok(true);
                }
            }
        }
    }

    /// decodeAudio: the footage's sound as interleaved stereo 16-bit PCM at
    /// 48 kHz into `pcm`, silence where it starts late. False when it has
    /// no sound.
    pub fn decode_audio(&mut self, path: &str, pcm: &mut dyn std::io::Write, cancel: &dyn Fn() -> bool) -> Result<bool, Error> {
        if is_animated_image_name(path) {
            return Ok(false); // an animated picture has no sound
        }
        if is_image_sequence_name(path) {
            return Ok(false); // nor has a run of pictures
        }
        unsafe {
            let source = reader(path, false, None)?;
            match source.GetNativeMediaType(FIRST_AUDIO, 0) {
                Err(e) if e.code() == MF_E_INVALIDSTREAMNUMBER => return Ok(false),
                Err(e) => return Err(format!("Inspect audio stream (Windows error 0x{:08x})", e.code().0 as u32)),
                Ok(_) => {}
            }
            let t = media_type(&MFMediaType_Audio, &MFAudioFormat_PCM)?;
            audio_format(&t, false)?;
            check(source.SetCurrentMediaType(FIRST_AUDIO, None, &t), "Decode stereo PCM")?;
            check(source.SetStreamSelection(FIRST_AUDIO, true), "Select audio stream")?;
            let mut written: i64 = 0;
            let cannot = |_| "Cannot write audio cache".to_string();
            loop {
                if cancel() {
                    return Err("Canceled".into());
                }
                let mut audio: Option<IMFSample> = None;
                let (mut flags, mut timestamp) = (0u32, 0i64);
                check(source.ReadSample(FIRST_AUDIO, 0, None, Some(&mut flags), Some(&mut timestamp), Some(&mut audio)), "Read audio")?;
                if let Some(audio) = audio {
                    let buffer = check(audio.ConvertToContiguousBuffer(), "Read PCM buffer")?;
                    let mut data = std::ptr::null_mut();
                    let mut bytes = 0u32;
                    check(buffer.Lock(&mut data, None, Some(&mut bytes)), "Lock PCM buffer")?;
                    let copy = std::slice::from_raw_parts(data, bytes as usize).to_vec();
                    let _ = buffer.Unlock();
                    let target = 0i64.max(timestamp * 48000 / 10_000_000) * 4;
                    while written < target {
                        let silence = vec![0u8; (target - written).min(65536) as usize];
                        pcm.write_all(&silence).map_err(cannot)?;
                        written += silence.len() as i64;
                        if cancel() {
                            return Err("Canceled".into());
                        }
                    }
                    let skip = (written - target).clamp(0, copy.len() as i64) as usize;
                    pcm.write_all(&copy[skip..]).map_err(cannot)?;
                    written += (copy.len() - skip) as i64;
                }
                if flags & END_OF_STREAM != 0 {
                    break;
                }
            }
            Ok(true)
        }
    }

    /// beginMovie: an MP4 at `path`, H.264 High at `bitrate`, tagged Rec. 709
    /// (said out loud: untagged, Windows made HD video with the Rec. 601
    /// matrix while every player reads it as Rec. 709), and AAC sound when
    /// `audio`.
    pub fn begin_movie(&mut self, path: &str, w: u32, h: u32, fps: u32, bitrate: u32, audio: bool) -> Result<(), Error> {
        self.begin_movie_keyed(path, w, h, fps, bitrate, audio, 0)
    }

    /// The same with a key picture every `key_every` pictures (0 leaves it to
    /// the encoder), so a player seeks anywhere quickly.
    #[allow(clippy::too_many_arguments)]
    pub fn begin_movie_keyed(&mut self, path: &str, w: u32, h: u32, fps: u32, bitrate: u32, audio: bool, key_every: u32) -> Result<(), Error> {
        self.begin_movie_coded(path, w, h, fps, bitrate, audio, key_every, false)
    }

    /// The same in H.265 (HEVC Main): by the graphics card's encoder where it
    /// has one, else Windows' own (the HEVC Video Extensions).
    pub fn begin_hevc_movie(&mut self, path: &str, w: u32, h: u32, fps: u32, bitrate: u32, audio: bool) -> Result<(), Error> {
        self.begin_movie_coded(path, w, h, fps, bitrate, audio, 0, true)
    }

    #[allow(clippy::too_many_arguments)]
    fn begin_movie_coded(&mut self, path: &str, w: u32, h: u32, fps: u32, bitrate: u32, audio: bool, key_every: u32, hevc: bool) -> Result<(), Error> {
        unsafe {
            let mut attrs = None;
            check(MFCreateAttributes(&mut attrs, 2), "Writer attributes")?;
            let attrs = attrs.ok_or("Writer attributes")?;
            check(attrs.SetUINT32(&MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, 1), "Enable hardware encoders")?;
            let writer = check(MFCreateSinkWriterFromURL(&HSTRING::from(path), None, &attrs), "Create MP4 writer")?;
            let size = (u64::from(w) << 32) | u64::from(h);
            let rate = (u64::from(fps) << 32) | 1;
            let square = (1u64 << 32) | 1;
            let output = media_type(&MFMediaType_Video, if hevc { &MFVideoFormat_HEVC } else { &MFVideoFormat_H264 })?;
            check(output.SetUINT32(&MF_MT_AVG_BITRATE, bitrate), "Set H.264 bitrate")?;
            // H.264 High; H.265 Main (eAVEncH265VProfile_Main_420_8).
            check(output.SetUINT32(&MF_MT_MPEG2_PROFILE, if hevc { 1 } else { 100 }), "Set H.264 High profile")?;
            check(output.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32), "Set progressive video")?;
            check(output.SetUINT64(&MF_MT_FRAME_SIZE, size), "Set output size")?;
            check(output.SetUINT64(&MF_MT_FRAME_RATE, rate), "Set frame rate")?;
            check(output.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, square), "Set aspect ratio")?;
            check(output.SetUINT32(&MF_MT_YUV_MATRIX, MFVideoTransferMatrix_BT709.0 as u32), "Set Rec. 709 matrix")?;
            check(output.SetUINT32(&MF_MT_VIDEO_PRIMARIES, MFVideoPrimaries_BT709.0 as u32), "Set Rec. 709 primaries")?;
            check(output.SetUINT32(&MF_MT_TRANSFER_FUNCTION, MFVideoTransFunc_709.0 as u32), "Set Rec. 709 transfer")?;
            check(output.SetUINT32(&MF_MT_VIDEO_NOMINAL_RANGE, MFNominalRange_16_235.0 as u32), "Set video range")?;
            if key_every > 0 {
                let _ = output.SetUINT32(&MF_MT_MAX_KEYFRAME_SPACING, key_every);
            }
            self.video_stream = match writer.AddStream(&output) {
                Ok(stream) => stream,
                Err(_) if hevc => return Err("This computer has no H.265 encoder: install the HEVC Video Extensions from the Microsoft Store, or use a graphics card that encodes H.265.".into()),
                Err(e) => return Err(format!("Add H.264 stream (Windows error 0x{:08x})", e.code().0 as u32)),
            };
            // The encoder is handed video already made (rec709_nv12), so
            // nothing between here and the file converts colour on its own.
            let input = media_type(&MFMediaType_Video, &MFVideoFormat_NV12)?;
            check(input.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32), "Set NV12 interlace")?;
            check(input.SetUINT64(&MF_MT_FRAME_SIZE, size), "Set NV12 size")?;
            check(input.SetUINT64(&MF_MT_FRAME_RATE, rate), "Set NV12 rate")?;
            check(input.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, square), "Set NV12 aspect")?;
            check(input.SetUINT32(&MF_MT_DEFAULT_STRIDE, w), "Set NV12 stride")?;
            check(input.SetUINT32(&MF_MT_YUV_MATRIX, MFVideoTransferMatrix_BT709.0 as u32), "Set NV12 matrix")?;
            check(input.SetUINT32(&MF_MT_VIDEO_PRIMARIES, MFVideoPrimaries_BT709.0 as u32), "Set NV12 primaries")?;
            check(input.SetUINT32(&MF_MT_TRANSFER_FUNCTION, MFVideoTransFunc_709.0 as u32), "Set NV12 transfer")?;
            check(input.SetUINT32(&MF_MT_VIDEO_NOMINAL_RANGE, MFNominalRange_16_235.0 as u32), "Set NV12 range")?;
            // A key picture every key_every pictures: asked of the encoder as it
            // is made, said to it again once it is there, and then forced picture
            // by picture, since some encoders pass over the asking.
            let mut encoding = None;
            if key_every > 0 && MFCreateAttributes(&mut encoding, 2).is_ok() {
                if let Some(e) = &encoding {
                    let _ = e.SetUINT32(&CODECAPI_AVEncMPVGOPSize, key_every);
                    let _ = e.SetUINT32(&CODECAPI_AVEncMPVDefaultBPictureCount, 0);
                }
            }
            let mut configured = writer.SetInputMediaType(self.video_stream, &input, encoding.as_ref());
            if configured.is_err() && encoding.is_some() {
                configured = writer.SetInputMediaType(self.video_stream, &input, None);
            }
            if configured.is_err() && hevc {
                return Err("This computer has no H.265 encoder for this size: install the HEVC Video Extensions from the Microsoft Store, or use a graphics card that encodes H.265.".into());
            }
            check(configured, "Configure H.264 input")?;
            self.codec = None;
            self.key_every = key_every;
            self.written = 0;
            if key_every > 0 {
                let mut service: *mut core::ffi::c_void = std::ptr::null_mut();
                if writer.GetServiceForStream(self.video_stream, &GUID::zeroed(), &ICodecAPI::IID, &mut service).is_ok() && !service.is_null() {
                    let codec = ICodecAPI::from_raw(service);
                    let _ = codec.SetValue(&CODECAPI_AVEncMPVGOPSize, &unsigned(key_every));
                    self.codec = Some(codec);
                }
            }
            self.with_audio = audio;
            if audio {
                let out = media_type(&MFMediaType_Audio, &MFAudioFormat_AAC)?;
                audio_format(&out, true)?;
                check(out.SetUINT32(&MF_MT_AAC_PAYLOAD_TYPE, 0), "Set AAC payload")?;
                check(out.SetUINT32(&MF_MT_AAC_AUDIO_PROFILE_LEVEL_INDICATION, 0x29), "Set AAC profile")?;
                self.audio_stream = check(writer.AddStream(&out), "Add AAC stream")?;
                let input = media_type(&MFMediaType_Audio, &MFAudioFormat_PCM)?;
                audio_format(&input, false)?;
                check(writer.SetInputMediaType(self.audio_stream, &input, None), "Configure AAC input")?;
            }
            check(writer.BeginWriting(), "Start native encoding")?;
            self.writer = Some(writer);
            Ok(())
        }
    }

    /// writeFrame: picture `f` of the movie, BGRA (Qt's RGB32).
    pub fn write_frame(&mut self, bgra: &[u8], width: u32, height: u32, f: i64, fps: i64) -> Result<(), Error> {
        let writer = self.writer.as_ref().ok_or("Create MP4 writer")?;
        let bytes = rec709_nv12(bgra, width, height);
        let (begin, end) = (f * 10_000_000 / fps, (f + 1) * 10_000_000 / fps);
        unsafe {
            let frame = sample(&bytes, begin, end - begin)?;
            check(writer.WriteSample(self.video_stream, &frame), "Encode video frame")
        }
    }

    /// writeFrameAt: a picture from `start` for `length` (100 ns).
    pub fn write_frame_at(&mut self, bgra: &[u8], width: u32, height: u32, start: i64, length: i64) -> Result<(), Error> {
        let writer = self.writer.as_ref().ok_or("Create MP4 writer")?;
        let bytes = rec709_nv12(bgra, width, height);
        unsafe {
            if let Some(codec) = &self.codec {
                if self.key_every > 0 && self.written > 0 && self.written % u64::from(self.key_every) == 0 {
                    let _ = codec.SetValue(&CODECAPI_AVEncVideoForceKeyFrame, &unsigned(1));
                }
            }
            self.written += 1;
            let frame = sample(&bytes, start, length.max(1))?;
            check(writer.WriteSample(self.video_stream, &frame), "Encode video frame")
        }
    }

    /// writeAudio: interleaved stereo 16-bit PCM starting at sample
    /// `first_sample` of the movie.
    pub fn write_audio(&mut self, pcm: &[u8], first_sample: i64) -> Result<(), Error> {
        if pcm.is_empty() || !self.with_audio {
            return Ok(());
        }
        let writer = self.writer.as_ref().ok_or("Create MP4 writer")?;
        let begin = first_sample * 10_000_000 / 48000;
        let end = (first_sample + pcm.len() as i64 / 4) * 10_000_000 / 48000;
        unsafe {
            let audio = sample(pcm, begin, end - begin)?;
            check(writer.WriteSample(self.audio_stream, &audio), "Encode audio")
        }
    }

    pub fn finish_movie(&mut self) -> Result<(), Error> {
        self.codec = None;
        let writer = self.writer.take().ok_or("Create MP4 writer")?;
        unsafe { check(writer.Finalize(), "Finalize MP4") }
    }
}

/// A VARIANT of one unsigned number.
fn unsigned(n: u32) -> VARIANT {
    let mut value = VARIANT::default();
    // SAFETY: a number holds nothing to free.
    unsafe {
        let v = &mut *value.Anonymous.Anonymous;
        v.vt = VT_UI4;
        v.Anonymous.ulVal = n;
    }
    value
}

/// How long a file's footage or sound runs (ms), as Windows' reader says
/// (MF_PD_DURATION); None when it cannot open it or does not say.
pub fn media_duration_ms(path: &str) -> Option<i64> {
    let _media = Media::new().ok()?;
    unsafe {
        let source = reader(path, false, None).ok()?;
        let length = source.GetPresentationAttribute(MF_SOURCE_READER_MEDIASOURCE.0 as u32, &MF_PD_DURATION).ok()?;
        (length.Anonymous.Anonymous.vt == VT_UI8).then(|| (length.Anonymous.Anonymous.Anonymous.uhVal / 10_000) as i64)
    }
}

/// A footage's frames a second, as Windows' reader says; None when it cannot
/// open it or does not say.
pub fn video_rate(path: &str) -> Option<f64> {
    let _media = Media::new().ok()?;
    unsafe {
        let source = reader(path, true, None).ok()?;
        let kind = source.GetNativeMediaType(FIRST_VIDEO, 0).ok()?;
        let rate = kind.GetUINT64(&MF_MT_FRAME_RATE).ok()?;
        let (n, d) = ((rate >> 32) as u32, rate as u32);
        (n > 0 && d > 0).then(|| f64::from(n) / f64::from(d))
    }
}

impl FrameSource for Media {
    fn video_frame(&mut self, path: &str, time: i64) -> Result<Shown, Error> {
        Media::video_frame(self, path, time)
    }
}

impl Drop for Media {
    fn drop(&mut self) {
        self.codec = None;
        self.writer = None;
        self.video = None;
        self.converter = None;
        self.card = None;
        unsafe {
            if self.mf {
                let _ = MFShutdown();
            }
            if self.com {
                CoUninitialize();
            }
        }
    }
}
