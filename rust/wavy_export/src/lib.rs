//! Render Main (render_export.cpp's renderToFile): a Main's frames to an
//! MP4 through the system's writer (Windows' or macOS'), a PNG sequence
//! with its WAV, or a MOV or
//! GIF through FFmpeg fed down a pipe -- each frame drawn as an export draws
//! it (motion blur on, the footage of every video layer read on from frame
//! to frame, the Main's exposure), laid on the Main's background unless its
//! transparency is kept, the sound mixed from every sounding layer.
//!
//! Still to come: frames past 8 bits a channel (they are drawn in 8 and
//! widened), and drawing several frames at once.

#![cfg(any(windows, target_vendor = "apple", target_os = "android"))]

use std::collections::HashMap;
use std::fs::{File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

use wavy_core::project::frame::Frames;
use wavy_core::project::{Scene, Wtf8};
use wavy_media::audio::{mix, wav_header, Track};
use wavy_media::ffmpeg::{check_export_ffmpeg, FFmpegMovie, FFmpegPipe};
use wavy_media::footage::{footage_read, layer_footage_time, video_timing};
use wavy_media::native::Media;
use wavy_render::Renderer;
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, sync_channel, Receiver, Sender};
use std::sync::{Mutex, PoisonError};

/// The footage readers kept by the caller, one for each video layer.
pub type Readers = HashMap<String, Media>;

/// The footage of every video layer showing at frame `at` handed to the
/// renderer before it draws that frame, as an export reads it (Time Remap
/// and Frame Mix included); a layer's reader reads on from one frame to the
/// next rather than seeking for each.
pub fn set_footage(renderer: &mut Renderer, scene: &Scene, frames: &Frames, at: f64, readers: &mut Readers) -> Result<(), String> {
    renderer.footage = made(&films_at(scene, frames, at, &renderer.packs().clone(), readers)?);
    Ok(())
}

/// Each video layer's footage as it was read, to be made pictures by the thread that
/// draws the frame.
type Films = HashMap<Wtf8, wavy_render::film::Film>;

fn made(films: &Films) -> HashMap<Wtf8, wavy_render::Footage> {
    films.iter().filter_map(|(id, film)| Some((id.clone(), film.made()?))).collect()
}

/// What each video layer shows at the frame, read.
fn films_at(scene: &Scene, frames: &Frames, at: f64, packs: &wavy_render::packs::Packs, readers: &mut Readers) -> Result<Films, String> {
    let mut shown = HashMap::new();
    // From the top down: what one of them hides is not read.
    let mut hidden = false;
    for (li, l) in scene.layers.iter().enumerate() {
        if l.kind != "video" || !video_timing(l, frames, li, at, scene.fps).1 {
            continue;
        }
        if hidden && wavy_render::cover::read_by_none(scene, packs, li) {
            continue;
        }
        let id = l.id.to_string();
        if !readers.contains_key(&id) {
            readers.insert(id.clone(), Media::new()?);
        }
        let Some(reader) = readers.get_mut(&id) else { continue };
        let time = layer_footage_time(l, frames, li, at - l.start, scene.fps);
        if let Ok((read, _, _)) = footage_read(reader, &wavy_render::footage_source(l), time, l.frame_blend) {
            if let Some(film) = wavy_render::film::Film::new(read) {
                hidden = hidden || wavy_render::cover::Over::of_film(scene, packs, li, &film).is_some_and(|over| over.hides_all(scene, packs, frames, at));
                shown.insert(l.id.clone(), film);
            }
        }
    }
    Ok(shown)
}

/// What a render makes: the editor's render settings (RenderSettings).
#[derive(Clone, Debug)]
pub struct RenderSettings {
    /// MP4, PNG sequence, MOV Animation, MOV PNG, MOV ProRes 4444, GIF, WebM,
    /// WebP, APNG.
    pub format: i32,
    /// 8, 16 or 32 bits a channel; 0 the project's own.
    pub processing_depth: i32,
    pub bitrate_mbps: i32,
    pub include_audio: bool,
    pub preserve_transparency: bool,
    pub ffmpeg_path: String,
    /// The frames rendered, both included; -1 is the Main's last.
    pub first_frame: i32,
    pub last_frame: i32,
}

impl Default for RenderSettings {
    fn default() -> RenderSettings {
        RenderSettings {
            format: 0,
            processing_depth: 0,
            bitrate_mbps: 50,
            include_audio: true,
            preserve_transparency: false,
            ffmpeg_path: String::new(),
            first_frame: 0,
            last_frame: -1,
        }
    }
}

/// The formats as the Render dialog names them: the MP4s by the system that
/// makes them.
pub fn render_format_names() -> [&'static str; 13] {
    [
        if cfg!(windows) { "MP4 \u{2014} H.264 / AAC (Windows)" } else { "MP4 \u{2014} H.264 / AAC (macOS)" },
        "PNG Sequence",
        "MOV \u{2014} Animation (FFmpeg)",
        "MOV \u{2014} PNG (FFmpeg)",
        "MOV \u{2014} ProRes 4444 (FFmpeg)",
        "GIF \u{2014} Animated, no sound (FFmpeg)",
        "WebM \u{2014} VP9, keeps transparency (FFmpeg)",
        "WebP \u{2014} Animated, no sound (FFmpeg)",
        "APNG \u{2014} Animated PNG, no sound (FFmpeg)",
        // Past the C++'s list.
        if cfg!(windows) { "MP4 \u{2014} H.265 / HEVC / AAC (Windows)" } else { "MP4 \u{2014} H.265 / HEVC / AAC (macOS)" },
        "MP4 \u{2014} AV1 / AAC (FFmpeg)",
        "MOV \u{2014} ProRes 422 HQ (FFmpeg)",
        "MOV \u{2014} DNxHR HQ (FFmpeg)",
    ]
}

/// The last format of the list.
pub const RENDER_FORMAT_LAST: i32 = 12;

/// A render preset (as Media Encoder names them, by where the movie goes):
/// what it sets, and the Main it is made for.
#[derive(Clone, Copy, Debug)]
pub struct RenderPreset {
    pub name: &'static str,
    pub format: i32,
    pub bitrate_mbps: i32,
    pub include_audio: bool,
    pub preserve_transparency: bool,
    /// The Main's size it is made for; (0, 0) for any.
    pub size: (i32, i32),
    pub tip: &'static str,
}

const fn preset(name: &'static str, format: i32, bitrate_mbps: i32, include_audio: bool, preserve_transparency: bool, size: (i32, i32), tip: &'static str) -> RenderPreset {
    RenderPreset { name, format, bitrate_mbps, include_audio, preserve_transparency, size, tip }
}

/// What the 4K preset needs: Windows has no HEVC of its own, macOS has.
const HEVC_TIP: &str = if cfg!(windows) { "3840 \u{00d7} 2160 in H.265: needs Windows' HEVC Video Extensions" } else { "3840 \u{00d7} 2160 in H.265" };

/// The presets the Render dialog and the Render Queue offer.
pub const RENDER_PRESETS: [RenderPreset; 11] = [
    preset("YouTube HD \u{2014} H.264, 16 Mbps", 0, 16, true, false, (1920, 1080), "1920 \u{00d7} 1080 at 16 Mbps: above what YouTube asks of a 1080p upload, so its own encode starts from more"),
    preset("YouTube 4K \u{2014} H.265, 45 Mbps", RENDER_FORMAT_HEVC, 45, true, false, (3840, 2160), HEVC_TIP),
    preset("TikTok / Reels / Shorts \u{2014} H.264, 12 Mbps", 0, 12, true, false, (1080, 1920), "Upright 1080 \u{00d7} 1920 (9:16)"),
    preset("Instagram Feed \u{2014} H.264, 10 Mbps", 0, 10, true, false, (1080, 1350), "Upright 1080 \u{00d7} 1350 (4:5), the tallest a feed post shows whole"),
    preset("X (Twitter) \u{2014} H.264, 12 Mbps", 0, 12, true, false, (1920, 1080), "1920 \u{00d7} 1080 at 12 Mbps"),
    preset("Master \u{2014} ProRes 422 HQ", 11, 0, true, false, (0, 0), "10-bit for editing elsewhere or keeping; large files"),
    preset("Master \u{2014} DNxHR HQ", 12, 0, true, false, (0, 0), "For editors that prefer Avid's codec; large files"),
    preset("Overlay with Transparency \u{2014} ProRes 4444", 4, 0, true, true, (0, 0), "Keeps transparency for putting over footage in an editor"),
    preset("OBS Overlay / Stream Alert \u{2014} WebM VP9", 6, 0, true, true, (0, 0), "Keeps transparency, as OBS and browsers play it"),
    preset("Sticker / Emote \u{2014} Animated WebP", 7, 0, false, true, (0, 0), "Loops, keeps transparency, no sound"),
    preset("Small Web Movie \u{2014} AV1", 10, 0, true, false, (0, 0), "The smallest file for its quality; slower to make"),
];

/// The preset `settings` are, where they are one ("Custom" otherwise):
/// among presets that set the same, the one made for a Main of the shape
/// `width` by `height` is.
pub fn render_preset_of(settings: &RenderSettings, width: i32, height: i32) -> Option<usize> {
    let same: Vec<usize> = (0..RENDER_PRESETS.len())
        .filter(|&k| {
            let p = &RENDER_PRESETS[k];
            p.format == settings.format
                && p.include_audio == settings.include_audio
                && p.preserve_transparency == settings.preserve_transparency
                && (p.bitrate_mbps == 0 || p.bitrate_mbps == settings.bitrate_mbps)
        })
        .collect();
    let shaped = |k: usize| {
        let (w, h) = RENDER_PRESETS[k].size;
        w > 0 && h > 0 && (i64::from(width) * i64::from(h) - i64::from(height) * i64::from(w)).abs() <= i64::from(w.max(h))
    };
    same.iter().copied().find(|&k| shaped(k)).or_else(|| same.first().copied())
}

/// The preset's settings put into `settings` (its frames and depth kept).
pub fn apply_render_preset(settings: &mut RenderSettings, k: usize) {
    let Some(p) = RENDER_PRESETS.get(k) else { return };
    settings.format = p.format;
    if p.bitrate_mbps > 0 {
        settings.bitrate_mbps = p.bitrate_mbps;
    }
    settings.include_audio = p.include_audio && render_format_has_sound(p.format);
    settings.preserve_transparency = p.preserve_transparency && render_format_keeps_alpha(p.format);
}

/// What to say where the Main is not the shape a preset is made for, or
/// smaller; None where it fits (or the preset takes any).
pub fn render_preset_size_note(k: usize, width: i32, height: i32) -> Option<String> {
    let p = RENDER_PRESETS.get(k)?;
    let (w, h) = p.size;
    if w <= 0 || h <= 0 || width <= 0 || height <= 0 {
        return None;
    }
    let same_shape = (i64::from(width) * i64::from(h) - i64::from(height) * i64::from(w)).abs() <= i64::from(w.max(h));
    if same_shape && width >= w {
        return None;
    }
    let size = format!("{w} \u{00d7} {h}");
    Some(if same_shape {
        format!("Made for {size}; this Main is {width} \u{00d7} {height} and renders at its own size (Main > Main Settings changes it).")
    } else {
        format!("Made for {size}; this Main is {width} \u{00d7} {height}, another shape: Main > Main Settings changes it, or start a Main from a 9:16 or 4:5 preset.")
    })
}

/// The H.265 MP4, made by the system as the H.264 one is.
pub const RENDER_FORMAT_HEVC: i32 = 9;

/// The ending of a format's movie ("" for a PNG sequence).
pub fn render_format_extension(format: i32) -> &'static str {
    [".mp4", "", ".mov", ".mov", ".mov", ".gif", ".webm", ".webp", ".png", ".mp4", ".mp4", ".mov", ".mov"][format.clamp(0, RENDER_FORMAT_LAST) as usize]
}

/// Whether a format can keep the picture's transparency: not H.264, H.265,
/// AV1, ProRes 422 or DNxHR.
pub fn render_format_keeps_alpha(format: i32) -> bool {
    !matches!(format, 0 | 9..=12)
}

/// The save dialog's filter for a format: its name and the endings it takes.
pub fn render_format_filter(format: i32) -> (&'static str, &'static [&'static str]) {
    match format {
        1 => ("", &[]),
        2..=4 | 11 | 12 => ("MOV", &["mov"]),
        5 => ("GIF", &["gif"]),
        6 => ("WebM", &["webm"]),
        7 => ("WebP", &["webp"]),
        8 => ("APNG", &["png", "apng"]),
        _ => ("MP4", &["mp4"]),
    }
}

/// A GIF, a WebP and an APNG have no sound; a PNG sequence writes its WAV
/// beside the frames.
pub fn render_format_has_sound(format: i32) -> bool {
    !matches!(format, 5 | 7 | 8)
}

/// The smallest picture a format takes: DNxHR nothing under 256 by 120.
pub fn render_format_smallest(format: i32) -> Option<(i32, i32)> {
    (format == 12).then_some((256, 120))
}

/// H.264, VP9, H.265, AV1, ProRes 422 and DNxHR need an even width and height.
pub fn render_format_needs_even_size(format: i32) -> bool {
    matches!(format, 0 | 6 | 9..=12)
}

/// BYTE_MUL, one channel: x * a / 255 as Qt's raster engine has it.
#[inline]
fn byte_mul(x: u8, a: u32) -> u32 {
    let t = u32::from(x) * a;
    ((t + (t >> 8) + 0x80) >> 8) & 0xff
}

/// A frame (premultiplied RGBA) laid on a colour, as an export's
/// QPainter::drawImage onto a picture filled with the background does
/// (SourceOver in 8 bits: the frame plus what it leaves of the colour).
fn over_background(frame: &mut [u8], background: u32) {
    let a = background >> 24;
    let premultiply = |c: u32| {
        let t = c * a;
        (t + (t >> 8) + 0x80) >> 8
    };
    let under = [premultiply((background >> 16) & 0xff) as u8, premultiply((background >> 8) & 0xff) as u8, premultiply(background & 0xff) as u8, a as u8];
    for px in frame.chunks_exact_mut(4) {
        let sa = px[3];
        if sa == 255 {
            continue;
        }
        let keep = 255 - u32::from(sa);
        for c in 0..4 {
            px[c] = (u32::from(px[c]) + byte_mul(under[c], keep)) as u8;
        }
    }
}

/// Premultiplied RGBA made straight, as Qt converts (qUnpremultiply_sse4).
fn straight(frame: &[u8]) -> Vec<u8> {
    let mut out = frame.to_vec();
    for px in out.chunks_exact_mut(4) {
        wavy_render::pixels::unpremultiply8(px);
    }
    out
}

/// Straight 8-bit RGBA widened to 16 bits a channel, little end first.
fn widened(rgba: &[u8], big_endian: bool) -> Vec<u8> {
    let mut out = Vec::with_capacity(rgba.len() * 2);
    for &c in rgba {
        let v = u16::from(c) * 257;
        out.extend_from_slice(&if big_endian { v.to_be_bytes() } else { v.to_le_bytes() });
    }
    out
}

/// A frame as a PNG file's bytes, tagged sRGB, 8 or 16 bits a channel.
fn png_bytes(rgba: &[u8], width: u32, height: u32, sixteen: bool) -> Result<Vec<u8>, String> {
    let mut bytes = Vec::new();
    {
        let mut encoder = ::png::Encoder::new(&mut bytes, width, height);
        encoder.set_color(::png::ColorType::Rgba);
        encoder.set_depth(if sixteen { ::png::BitDepth::Sixteen } else { ::png::BitDepth::Eight });
        encoder.set_source_srgb(::png::SrgbRenderingIntent::Perceptual);
        let mut writer = encoder.write_header().map_err(|_| "Cannot pack PNG frame".to_string())?;
        let data = if sixteen { widened(rgba, true) } else { rgba.to_vec() };
        writer.write_image_data(&data).map_err(|_| "Cannot pack PNG frame".to_string())?;
    }
    Ok(bytes)
}

/// A folder of its own beside `target`, gone when dropped.
struct Staging(PathBuf);

impl Staging {
    fn beside(target: &Path) -> Result<Staging, String> {
        let parent = target.parent().filter(|p| !p.as_os_str().is_empty()).map(Path::to_path_buf).unwrap_or_else(|| PathBuf::from("."));
        let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
        for k in 0..100u32 {
            let path = parent.join(format!(".wavy-render-{:06x}", (stamp as u32).wrapping_add(k.wrapping_mul(7919)) & 0xff_ffff));
            if std::fs::create_dir(&path).is_ok() {
                return Ok(Staging(path));
            }
        }
        Err("Cannot create staging folder.".into())
    }
}

impl Drop for Staging {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The frames an export draws at once: half the cores. They keep their layers'
/// pictures together, so what one has made the others find.
fn lanes(count: i32) -> usize {
    (wavy_render::machine::cores() / 2).clamp(1, 8).min(count.max(1) as usize)
}

/// What every frame of an export is drawn from and made into.
struct Drawing<'a> {
    scene: &'a Scene,
    width: u32,
    height: u32,
    gain: Option<f32>,
    background: u32,
    /// Laid on the Main's background; an MP4; through FFmpeg.
    under: bool,
    movie: bool,
    external: bool,
}

impl Drawing<'_> {
    /// The frame at `at` as the output takes it: an MP4's BGRA, FFmpeg's raw
    /// frame, or a PNG file (packed beside the drawing: one by one as they are
    /// written, the packing was the whole cost of a sequence).
    fn frame(&self, renderer: &mut Renderer, at: i32) -> Result<Vec<u8>, String> {
        let mut image = renderer.render(self.scene, f64::from(at), self.width, self.height);
        if let Some(gain) = self.gain {
            let stride = image.width() as isize * 4;
            let (w, h) = (image.width() as i32, image.height() as i32);
            // SAFETY: the frame's own pixels, rows of `stride` bytes.
            unsafe { wavy_core::grade::expose_bytes(image.data_mut().as_mut_ptr(), stride, w, h, gain, wavy_render::effects::rows()) };
        }
        let mut pixels = image.take();
        if self.under {
            over_background(&mut pixels, self.background);
        }
        let deep = self.scene.processing_depth > 8;
        if self.movie {
            for px in pixels.chunks_exact_mut(4) {
                px.swap(0, 2);
            }
            Ok(pixels)
        } else if self.external {
            let rgba = straight(&pixels);
            Ok(if deep { widened(&rgba, false) } else { rgba })
        } else {
            png_bytes(&straight(&pixels), self.width, self.height, deep)
        }
    }
}

/// A frame asked of a lane: its place in the output, the Main's frame, and
/// the footage showing there.
struct Job {
    f: i32,
    at: i32,
    films: Films,
}

/// One lane: a renderer and workers of its own, drawing what it is handed.
fn lane(
    drawing: &Drawing<'_>,
    packs: std::sync::Arc<wavy_render::packs::Packs>,
    pictures: &wavy_render::Pictures,
    share: usize,
    behind: bool,
    jobs: &Mutex<Receiver<Job>>,
    done: &Sender<(i32, Result<Vec<u8>, String>)>,
    stop: &AtomicBool,
) {
    let portion = 1.0 / share as f64;
    let _workers = if behind { wavy_render::share::join_workers_behind(portion) } else { wavy_render::share::join_workers(portion) };
    let mut renderer = Renderer::new();
    renderer.set_packs(packs);
    renderer.set_motion_blur(true);
    renderer.share_pictures(pictures);
    // Frames drawn side by side take the threads a frame's moments would.
    renderer.set_sample_lanes(share == 1);
    loop {
        // One lane waits at the channel at a time, the others at the lock.
        let next = jobs.lock().unwrap_or_else(PoisonError::into_inner).recv();
        let Ok(job) = next else { return };
        if stop.load(Ordering::Relaxed) {
            continue;
        }
        renderer.footage = made(&job.films);
        drop(job.films);
        // Where a panic unwinds (the tests) it ends the render instead of
        // leaving the writer waiting; released, it ends the program as ever.
        let drawn = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| drawing.frame(&mut renderer, job.at)));
        let lost = drawn.is_err();
        let out = drawn.unwrap_or_else(|_| Err("A frame could not be drawn.".into()));
        renderer.footage.clear();
        if done.send((job.f, out)).is_err() || lost {
            return;
        }
    }
}

/// renderToFile: the render itself, with no dialogs. `progress(done, total,
/// label)` hears how far it has got and returns false to stop. Err says why
/// it failed ("Canceled" when stopped). `target` is the movie's path, or the
/// folder a PNG sequence becomes.
pub fn render_to_file(
    scene: &Scene,
    settings: &RenderSettings,
    target: &Path,
    renderer: &mut Renderer,
    progress: &mut dyn FnMut(i32, i32, &str) -> bool,
    check_ffmpeg: bool,
) -> Result<(), String> {
    // Not put to sleep half way, nor slowed while something else is in front.
    #[cfg(target_vendor = "apple")]
    let _awake = wavy_media::Awake::new("Rendering a movie");
    let mut scene = scene.clone();
    // Every render leaves out the Reference Layers, whoever asked for it.
    wavy_core::project::leave_out_reference_layers(&mut scene);
    // Every instance with its template's layers: their footage read and
    // their sound heard as any layer's (Essential Graphics).
    let made = match wavy_render::instances::expand(&scene) {
        std::borrow::Cow::Owned(made) => Some(made),
        std::borrow::Cow::Borrowed(_) => None,
    };
    if let Some(made) = made {
        scene = made;
    }
    let format = settings.format.clamp(0, RENDER_FORMAT_LAST);
    // Another depth than the project's only when the render asks for one.
    if matches!(settings.processing_depth, 8 | 16 | 32) {
        scene.processing_depth = settings.processing_depth;
    }
    let (movie, external) = (format == 0 || format == RENDER_FORMAT_HEVC, format >= 2 && format != RENDER_FORMAT_HEVC);
    let codec = FFmpegMovie::of_format(format);
    let sound = settings.include_audio && render_format_has_sound(format); // a GIF, WebP or APNG has none
    let ffmpeg = PathBuf::from(settings.ffmpeg_path.trim());
    let ffmpeg = if ffmpeg.as_os_str().is_empty() { ffmpeg } else { std::path::absolute(&ffmpeg).unwrap_or(ffmpeg) };
    if scene.width <= 0 || scene.height <= 0 || scene.fps <= 0 || scene.frames <= 0 || i64::from(scene.width) * i64::from(scene.height) > 33_000_000 {
        return Err("Invalid Main size or duration.".into());
    }
    let first_frame = settings.first_frame.clamp(0, scene.frames - 1);
    let last_frame = if settings.last_frame < 0 { scene.frames - 1 } else { settings.last_frame.clamp(first_frame, scene.frames - 1) };
    let count = last_frame - first_frame + 1;
    let fps = scene.fps;
    let first_sample = i64::from(first_frame) * 48000 / i64::from(fps);
    let (width, height) = (scene.width as u32, scene.height as u32);
    let mut done = 0;
    let mut label = String::from("Preparing render\u{2026}");
    // Each check-in says how far it has got and whether to go on.
    let canceled_now = |progress: &mut dyn FnMut(i32, i32, &str) -> bool, done: i32, label: &str| !progress(done, count + 1, label);
    if render_format_needs_even_size(format) && (scene.width % 2 != 0 || scene.height % 2 != 0) {
        let codec = match format {
            0 => "H.264",
            6 => "VP9 (WebM)",
            9 => "H.265",
            10 => "AV1",
            _ => "ProRes 422 and DNxHR",
        };
        return Err(format!("{codec} requires even width and height."));
    }
    if let Some((w, h)) = render_format_smallest(format).filter(|&(w, h)| scene.width < w || scene.height < h) {
        return Err(format!("DNxHR needs a Main at least {w} by {h}."));
    }
    if target.as_os_str().is_empty() {
        return Err("No output was chosen.".into());
    }
    if canceled_now(progress, done, &label) {
        return Err("Canceled".into());
    }
    if external && check_ffmpeg {
        label = "Checking FFmpeg LGPL build\u{2026}".into();
        if canceled_now(progress, done, &label) {
            return Err("Canceled".into());
        }
        check_export_ffmpeg(&ffmpeg, codec, sound, &|| false)?;
    }
    let staging = Staging::beside(target)?;
    let mut media = Media::new()?;
    let frames_of = Frames::new(&scene);
    let mut tracks: Vec<Track> = Vec::new();
    if sound {
        let mut index = 0;
        for (li, l) in scene.layers.iter().enumerate() {
            if (l.kind != "video" && l.kind != "audio") || !l.audio_enabled || !l.visible || l.start > f64::from(last_frame) || l.start + l.duration <= f64::from(first_frame) {
                continue;
            }
            label = format!("Decoding audio: {}", l.name);
            if canceled_now(progress, done, &label) {
                return Err("Canceled".into());
            }
            let path = staging.0.join(format!("track-{index}.pcm"));
            index += 1;
            let mut file = OpenOptions::new().read(true).write(true).create(true).truncate(true).open(&path).map_err(|_| "Cannot create audio cache".to_string())?;
            let decoded = {
                let mut writer = std::io::BufWriter::new(&mut file);
                let decoded = media.decode_audio(&l.path.to_string(), &mut writer, &|| false)?;
                writer.flush().map_err(|_| "Cannot write audio cache".to_string())?;
                decoded
            };
            if decoded {
                let whole = if l.time_remap {
                    let mut bytes = Vec::new();
                    file.seek(SeekFrom::Start(0)).and_then(|_| file.read_to_end(&mut bytes)).map_err(|_| "Cannot read audio cache".to_string())?;
                    Some(bytes.chunks_exact(2).map(|p| i16::from_le_bytes([p[0], p[1]])).collect())
                } else {
                    None
                };
                tracks.push(Track { li, pcm: file, whole, effects: Default::default() });
            }
        }
    }
    let total_samples = i64::from(last_frame + 1) * 48000 / i64::from(fps) - first_sample;
    let result_dir = staging.0.join("sequence");
    let encoded = staging.0.join(format!("output{}", render_format_extension(format)));
    let mut wav: Option<File> = None;
    if movie {
        let bitrate = settings.bitrate_mbps.clamp(1, 2000) as u32 * 1_000_000;
        if format == RENDER_FORMAT_HEVC {
            media.begin_hevc_movie(&encoded.to_string_lossy(), width, height, fps as u32, bitrate, !tracks.is_empty())?;
        } else {
            media.begin_movie(&encoded.to_string_lossy(), width, height, fps as u32, bitrate, !tracks.is_empty())?;
        }
    } else {
        std::fs::create_dir(&result_dir).map_err(|_| "Cannot create sequence staging folder".to_string())?;
        if !tracks.is_empty() {
            if total_samples * 4 > 0xffff_ffff - 36 {
                return Err("WAV exceeds 4 GB; render a shorter Main".into());
            }
            let mut file = File::create(result_dir.join("audio.wav")).map_err(|_| "Cannot create WAV".to_string())?;
            wav_header(&mut file, (total_samples * 4) as u32)?;
            wav = Some(file);
        }
    }
    let samples = |f: i32| (i64::from(first_frame + f) * 48000 / i64::from(fps), i64::from(first_frame + f + 1) * 48000 / i64::from(fps));
    let mut pipe = None;
    if external {
        // The whole soundtrack first, so FFmpeg can read it from the start
        // while the frames come down the pipe.
        if let Some(mut file) = wav.take() {
            label = "Mixing audio\u{2026}".into();
            for f in 0..count {
                if canceled_now(progress, done, &label) {
                    return Err("Canceled".into());
                }
                let (first, end) = samples(f);
                let pcm = mix(&mut tracks, &scene, &frames_of, first, end - first)?;
                file.write_all(&pcm).map_err(|_| "Cannot write WAV samples".to_string())?;
            }
            file.flush().map_err(|_| "Cannot flush WAV output".to_string())?;
        }
        let audio = if tracks.is_empty() { String::new() } else { result_dir.join("audio.wav").to_string_lossy().into_owned() };
        pipe = Some(FFmpegPipe::new(&ffmpeg, codec, &audio, &encoded, width, height, fps, count, settings.preserve_transparency, scene.processing_depth)?);
    }
    let sequence = !movie && !external;
    let background = scene.background.rgba();
    let gain = (scene.exposure != 0.0).then(|| (scene.exposure as f32).exp2());
    renderer.set_motion_blur(true);
    let packs = renderer.packs().clone();
    let drawing = Drawing { scene: &scene, width, height, gain, background, under: movie || !settings.preserve_transparency || !render_format_keeps_alpha(format), movie, external };
    let (lanes, behind) = (lanes(count), wavy_render::priority::lowered());
    // Each lane kept its own before, an eighth of the room: a frame of many
    // effects did not fit in it, and every lane worked out every one of them
    // again for every frame.
    let pictures = wavy_render::Pictures::new();
    let stop = AtomicBool::new(false);
    // Frames are handed out in order and written in order, a few more under
    // way than there are lanes.
    let window = lanes as i32 + 2;
    let (jobs, asked) = sync_channel::<Job>(window as usize);
    let asked = Mutex::new(asked);
    std::thread::scope(|scope| {
        let (done_one, drawn) = channel::<(i32, Result<Vec<u8>, String>)>();
        for _ in 0..lanes {
            let (drawing, packs, pictures, done_one, stop, asked) = (&drawing, packs.clone(), &pictures, done_one.clone(), &stop, &asked);
            std::thread::Builder::new()
                .name("export".into())
                .stack_size(8 << 20)
                .spawn_scoped(scope, move || lane(drawing, packs, pictures, lanes, behind, asked, &done_one, stop))
                .map_err(|_| "Cannot start the render".to_string())?;
        }
        drop(done_one);
        let mut write = || -> Result<(), String> {
            let mut readers = Readers::new();
            let mut ready: BTreeMap<i32, Vec<u8>> = BTreeMap::new();
            let mut next = 0;
            // f counts the output's frames; the Main's frame is first_frame on from it.
            for f in 0..count {
                done = f;
                label = format!("Rendering frame {} / {}", f + 1, count);
                if canceled_now(progress, done, &label) {
                    return Err("Canceled".into());
                }
                while next < count && next - f < window {
                    let at = first_frame + next;
                    let films = films_at(&scene, &frames_of, f64::from(at), &packs, &mut readers)?;
                    jobs.send(Job { f: next, at, films }).map_err(|_| "The render stopped".to_string())?;
                    next += 1;
                }
                let out = loop {
                    if let Some(out) = ready.remove(&f) {
                        break out;
                    }
                    let (n, out) = drawn.recv().map_err(|_| "The render stopped".to_string())?;
                    ready.insert(n, out?);
                };
                if movie {
                    media.write_frame(&out, width, height, i64::from(f), i64::from(fps))?;
                } else if let Some(pipe) = pipe.as_mut() {
                    pipe.write(&out, &|| false)?;
                } else if sequence {
                    std::fs::write(result_dir.join(format!("frame-{f:06}.png")), out).map_err(|_| "Cannot write PNG frame".to_string())?;
                }
                if !tracks.is_empty() && pipe.is_none() {
                    let (first, end) = samples(f);
                    let pcm = mix(&mut tracks, &scene, &frames_of, first, end - first)?;
                    if movie {
                        media.write_audio(&pcm, first - first_sample)?;
                    } else if let Some(file) = wav.as_mut() {
                        file.write_all(&pcm).map_err(|_| "Cannot write WAV samples".to_string())?;
                    }
                }
            }
            Ok(())
        };
        let written = write();
        // Whatever is still asked is passed over, and the lanes end.
        stop.store(true, Ordering::Relaxed);
        drop(jobs);
        written
    })?;
    done = count;
    label = "Finalizing output\u{2026}".into();
    if canceled_now(progress, done, &label) {
        return Err("Canceled".into());
    }
    if let Some(mut file) = wav.take() {
        file.flush().map_err(|_| "Cannot flush WAV output".to_string())?;
    }
    if let Some(pipe) = pipe.take() {
        label = "Finishing with FFmpeg\u{2026}".into();
        let _ = progress(done, count + 1, &label);
        pipe.finish(&|| false)?;
    }
    drop(tracks);
    if movie || external {
        if movie {
            media.finish_movie()?;
        }
        // The staging folder is beside the target, so the finished movie is
        // moved into place, not written a second time.
        if std::fs::rename(&encoded, target).is_err() {
            std::fs::copy(&encoded, target).map_err(|_| "Cannot write final output".to_string())?;
        }
    } else {
        std::fs::rename(&result_dir, target).map_err(|_| "Cannot publish PNG sequence".to_string())?;
    }
    let _ = progress(count + 1, count + 1, &label);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn laid_on_the_background_as_qt_lays_it() {
        // Half-clear red over opaque blue: 128 + BYTE_MUL(0, 127), ...
        let mut px = vec![128, 0, 0, 128];
        over_background(&mut px, 0xff00_00ff);
        assert_eq!(px, vec![128, 0, byte_mul(255, 127) as u8, 255]);
        let mut clear = vec![0, 0, 0, 0];
        over_background(&mut clear, 0xff10_2030);
        assert_eq!(clear, vec![0x10, 0x20, 0x30, 255]);
    }
}

#[cfg(test)]
mod reference_layers {
    use super::*;

    /// Each preset sets what its name says and is known again by it, on a
    /// Main of the shape it is made for; one made for another shape says so.
    #[test]
    fn presets_set_what_their_names_say() {
        let mut s = RenderSettings::default();
        assert_eq!(render_preset_of(&s, 1920, 1080), None, "50 Mbps H.264 is no preset");
        for k in 0..RENDER_PRESETS.len() {
            apply_render_preset(&mut s, k);
            let (w, h) = match RENDER_PRESETS[k].size {
                (0, 0) => (1920, 1080),
                size => size,
            };
            assert_eq!(render_preset_of(&s, w, h), Some(k), "{}", RENDER_PRESETS[k].name);
            // Only what the format has: no sound for a WebP, transparency only where kept.
            assert!(!s.include_audio || render_format_has_sound(s.format));
            assert!(!s.preserve_transparency || render_format_keeps_alpha(s.format));
        }
        let tiktok = RENDER_PRESETS.iter().position(|p| p.name.starts_with("TikTok")).unwrap();
        assert!(render_preset_size_note(tiktok, 1920, 1080).is_some_and(|n| n.contains("another shape")));
        assert!(render_preset_size_note(tiktok, 1080, 1920).is_none());
        assert!(render_preset_size_note(tiktok, 720, 1280).is_some_and(|n| n.contains("its own size")));
        assert!(render_preset_size_note(5, 640, 480).is_none(), "a master takes any Main");
    }

    /// A Reference Layer is seen in the viewer and left out of a render.
    #[test]
    fn the_formats_past_the_cpp() {
        let names = render_format_names();
        assert_eq!(names.len() as i32, RENDER_FORMAT_LAST + 1);
        assert!(names[9].contains("H.265") && names[10].contains("AV1") && names[11].contains("ProRes 422") && names[12].contains("DNxHR"));
        assert_eq!([9, 10, 11, 12].map(render_format_extension), [".mp4", ".mp4", ".mov", ".mov"]);
        assert_eq!([9, 10, 11, 12].map(|f| render_format_filter(f).0), ["MP4", "MP4", "MOV", "MOV"]);
        assert!((9..=12).all(|f| render_format_has_sound(f) && render_format_needs_even_size(f) && !render_format_keeps_alpha(f)));
        assert!(render_format_keeps_alpha(6) && !render_format_keeps_alpha(0));
        assert_eq!((render_format_smallest(12), render_format_smallest(11)), (Some((256, 120)), None));
    }

    #[test]
    fn left_out_of_a_render() {
        let mut scene = Scene::default();
        let mut pad = wavy_core::project::Layer::new();
        pad.extra.insert("reference", wavy_core::project::Json::Bool(true));
        scene.layers.push(std::sync::Arc::new(pad));
        scene.layers.push(std::sync::Arc::new(wavy_core::project::Layer::new()));
        wavy_core::project::leave_out_reference_layers(&mut scene);
        assert_eq!(scene.layers.iter().map(|l| l.visible).collect::<Vec<_>>(), [false, true]);
    }
}
