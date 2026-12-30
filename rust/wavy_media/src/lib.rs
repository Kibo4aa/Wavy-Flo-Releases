//! Footage, sound and movies (ALL-RUST.md, stage 5): what native_media.cpp,
//! video_frames.cpp, image_files.cpp's animated pictures and
//! ffmpeg_export.cpp did.
//!
//! - [`native`]: Windows' own readers and writers (Media Foundation), the
//!   footage decoded on the graphics card and turned into RGB there by a
//!   converter of our own (D3D11's video processor), or on the processor;
//!   a footage's sound as 16-bit stereo at 48 kHz; an MP4 written with
//!   H.264 and AAC from pictures made Rec. 709 video here. On a Mac the same
//!   through macOS' own (native_mac.rs: AVFoundation, VideoToolbox), what is
//!   unsafe about them in apple.rs; on Android through its own (native_android.rs:
//!   AMediaCodec), what is unsafe about them in android_media.rs and android.rs, a
//!   movie put in its file by our own hand (mp4.rs). What the two have in common is
//!   in native_shared.rs.
//! - [`ffmpeg`]: footage the system has no decoder for, read through FFmpeg;
//!   the FFmpeg export looks for.
//! - [`animated`]: an animated picture (GIF, WebP) served by time like
//!   footage.
//! - [`footage`]: a layer's footage time (Time Remap, the in-point), a
//!   picture with Frame Mix, a remapped layer's sound.
//!
//! Pictures are [`Picture`]s: Qt's `Format_RGB32` (or, for an animated
//! picture, `Format_ARGB32_Premultiplied`) byte for byte.

#[cfg(target_os = "android")]
mod android;
#[cfg(target_os = "android")]
mod android_media;
#[cfg(target_os = "android")]
pub use android::heat;
#[cfg(target_os = "android")]
use android as device;
pub mod animated;
#[cfg(target_vendor = "apple")]
mod apple;
#[cfg(target_vendor = "apple")]
pub use apple::{heat, Awake};
#[cfg(target_vendor = "apple")]
use apple as device;

/// How hot the computer has grown (apple.rs, android.rs): here nobody says.
#[cfg(not(any(target_vendor = "apple", target_os = "android")))]
pub fn heat() -> Option<u8> {
    None
}

pub mod audio;
pub mod cuts;
pub mod ffmpeg;
pub mod footage;
pub mod icc;
pub mod images;
mod keptpitch;
#[cfg(any(target_os = "android", test))]
mod mp4;
#[cfg(windows)]
pub mod native;
#[cfg(any(target_vendor = "apple", target_os = "android"))]
#[path = "native_shared.rs"]
pub mod native;
#[cfg(target_vendor = "apple")]
#[path = "native_mac.rs"]
mod own;
#[cfg(target_os = "android")]
#[path = "native_android.rs"]
mod own;
#[cfg(any(windows, target_vendor = "apple", target_os = "android"))]
pub mod server;
#[cfg(any(windows, target_vendor = "apple", target_os = "android"))]
pub mod sound;
pub mod svg;
pub mod soundfx;
pub mod pixelmotion;
#[cfg(any(target_os = "android", test))]
mod resample;
#[cfg(any(target_vendor = "apple", target_os = "android"))]
mod ring;
#[cfg(any(windows, target_vendor = "apple", target_os = "android"))]
pub mod scrub;
pub mod sequence;
pub mod waveform;
pub mod yuv;

use std::sync::Arc;

use rayon::prelude::*;

/// A picture as QImage holds one in `Format_RGB32` or
/// `Format_ARGB32_Premultiplied`: rows of four bytes a pixel -- blue, green,
/// red and the fourth, opaque in footage, the alpha (colours premultiplied
/// by it) in an animated picture's frames.
#[derive(Clone)]
pub struct Picture {
    pub width: u32,
    pub height: u32,
    pub data: Arc<Vec<u8>>,
    /// Whether the fourth byte is alpha; else every pixel is opaque.
    pub alpha: bool,
}

impl Picture {
    pub fn new(width: u32, height: u32, data: Vec<u8>, alpha: bool) -> Picture {
        Picture { width, height, data: Arc::new(data), alpha }
    }

    pub fn is_null(&self) -> bool {
        self.width == 0 || self.height == 0
    }

    pub fn bytes(&self) -> usize {
        self.data.len()
    }

    /// The pixels as premultiplied RGBA (tiny-skia's order), footage opaque.
    pub fn to_rgba(&self) -> Vec<u8> {
        /// What a core turns at a time; a picture of a few of them is not worth
        /// waking others for.
        const PART: usize = 4 << 20;
        let mut out = vec![0u8; self.data.len()];
        let full = if self.alpha { 0 } else { 255 };
        // (Byte by byte is what compiles best, and an "or" better than a choice.)
        let turn = |(out, data): (&mut [u8], &[u8])| {
            wavy_lanes::at_best(#[inline(always)] || {
                for (o, i) in out.chunks_exact_mut(4).zip(data.chunks_exact(4)) {
                    o[0] = i[2];
                    o[1] = i[1];
                    o[2] = i[0];
                    o[3] = i[3] | full;
                }
            })
        };
        if out.len() <= PART * 3 {
            turn((&mut out, &self.data));
        } else {
            out.par_chunks_mut(PART).zip(self.data.par_chunks(PART)).for_each(turn);
        }
        out
    }

    /// The pixel at (x, y) as QRgb (0xAARRGGBB).
    pub fn pixel(&self, x: u32, y: u32) -> u32 {
        let at = ((y * self.width + x) * 4) as usize;
        let d = &self.data[at..at + 4];
        u32::from_le_bytes([d[0], d[1], d[2], d[3]])
    }
}

/// A failure, said as the C++ said it.
pub type Error = String;

#[cfg(test)]
mod tests {
    use super::Picture;

    /// Red and blue in each other's place, alpha kept, or full where the picture has
    /// none: small ones and ones turned by several cores.
    #[test]
    fn turned_to_red_first() {
        for (w, h) in [(1, 1), (7, 3), (901, 603), (2561, 1441)] {
            let mut state = 7u32;
            let data: Vec<u8> = (0..w * h * 4)
                .map(|_| {
                    state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                    (state >> 16) as u8
                })
                .collect();
            for alpha in [false, true] {
                let turned = Picture::new(w, h, data.clone(), alpha).to_rgba();
                assert_eq!(turned.len(), data.len());
                let right = turned.chunks_exact(4).zip(data.chunks_exact(4)).all(|(o, i)| o == [i[2], i[1], i[0], if alpha { i[3] } else { 255 }]);
                assert!(right, "{w} x {h}, {alpha}");
            }
        }
    }
}
