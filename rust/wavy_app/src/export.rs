//! Render Main: wavy_export (moved there so scripts render movies the same
//! way the Render dialog does), and the dialog's settings as the C++ keeps
//! them (QSettings "render/...").

pub use wavy_export::*;

use wavy_script::settings::{app_bool, app_get, app_int, app_set};
use wavy_script::V;

/// findExportFFmpeg: the one last used, else the program's own, else one on
/// the PATH.
pub fn export_ffmpeg() -> String {
    let kept = app_get("render", "ffmpegPath");
    let saved = if kept.is_undef() { None } else { Some(std::path::PathBuf::from(kept.string())) };
    let own = saved.filter(|p| p.is_file()).or_else(wavy_media::ffmpeg::footage_ffmpeg);
    own.map(|p| p.to_string_lossy().into_owned()).unwrap_or_default()
}

/// As the Render dialog was last set.
pub fn last_settings() -> RenderSettings {
    let plain = RenderSettings::default();
    let number = |name: &str, otherwise: i32| app_int("render", name).map_or(otherwise, |n| n.clamp(-100_000, 100_000) as i32);
    let depth = number("depth", 0);
    RenderSettings {
        format: number("format", 0).clamp(0, RENDER_FORMAT_LAST),
        processing_depth: if matches!(depth, 8 | 16 | 32) { depth } else { 0 },
        bitrate_mbps: number("mp4BitrateMbps", plain.bitrate_mbps).clamp(1, 2000),
        include_audio: app_bool("render", "includeAudio").unwrap_or(plain.include_audio),
        preserve_transparency: app_bool("render", "preserveTransparency").unwrap_or(false),
        ..plain
    }
}

/// The dialog's choices, kept for next time.
pub fn keep_settings(settings: &RenderSettings) {
    app_set("render", "format", &V::Int(settings.format));
    app_set("render", "depth", &V::Int(settings.processing_depth));
    app_set("render", "mp4BitrateMbps", &V::Int(settings.bitrate_mbps));
    app_set("render", "includeAudio", &V::Bool(settings.include_audio));
    app_set("render", "preserveTransparency", &V::Bool(settings.preserve_transparency));
    app_set("render", "ffmpegPath", &V::from(settings.ffmpeg_path.clone()));
    tell_chosen_ffmpeg();
}

/// The FFmpeg chosen in Render, told to footage too: what Windows cannot
/// read itself (ProRes, HEVC without its extension) goes through it, as the
/// C++'s footageFFmpeg goes through findExportFFmpeg.
pub fn tell_chosen_ffmpeg() {
    let kept = app_get("render", "ffmpegPath");
    wavy_media::ffmpeg::choose_ffmpeg(if kept.is_undef() { None } else { Some(std::path::PathBuf::from(kept.string().trim())) });
}
