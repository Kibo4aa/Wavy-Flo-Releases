//! A video layer's footage at a frame (video_timing.h, video_frames.cpp):
//! the footage's own time from the in-point or the Time Remap curve, the
//! picture shown then -- mixed with the next one under Frame Mix -- and a
//! remapped layer's sound, played along its curve.

use crate::pixelmotion::Between;
use rayon::prelude::*;
use wavy_core::project::frame::Frames;
use wavy_core::project::slot;
use wavy_core::project::Layer;

use crate::{Error, Picture};

/// videoSourceSeconds: the footage's own time, in seconds, at a layer
/// frame -- straight on from the in-point, or wherever Time Remap says.
pub fn video_source_seconds(l: &Layer, frames: &Frames, li: usize, layer_frame: f64, fps: i32) -> f64 {
    if l.time_remap {
        return frames.value(li, slot::TIME_REMAP as i32, layer_frame);
    }
    l.source_offset_ms / 1000.0 + layer_frame / f64::from(fps.max(1))
}

/// videoTiming: where in the footage (ms) a Main frame falls for the layer,
/// and whether the layer shows footage then.
pub fn video_timing(l: &Layer, frames: &Frames, li: usize, frame: f64, fps: i32) -> (i64, bool) {
    let local = frame - l.start;
    if l.time_remap {
        // Remapped time before the footage begins or after it ends holds the
        // first or last picture: a freeze, not a hole in the layer.
        let in_layer = l.visible && local >= 0.0 && local < l.duration;
        let wanted = video_source_seconds(l, frames, li, local, fps) * 1000.0;
        let last = if l.source_duration_ms > 0.0 { l.source_duration_ms - 1.0 } else { wanted.max(0.0) };
        return (wanted.clamp(0.0, last.max(0.0)) as i64, in_layer);
    }
    let source = l.source_offset_ms + local * 1000.0 / f64::from(fps.max(1));
    let active = l.visible
        && local >= 0.0
        && local < l.duration
        && source >= 0.0
        && (l.source_duration_ms <= 0.0 || source < l.source_duration_ms);
    let limit = if l.source_duration_ms > 0.0 { l.source_duration_ms - 1.0 } else { source };
    (0f64.max(source.min(limit)) as i64, active)
}

/// layerFootageTime: a time in the footage, in 100 ns, for a layer at a
/// layer frame: Time Remap or straight on from the in-point, held inside
/// the footage when it is remapped.
pub fn layer_footage_time(l: &Layer, frames: &Frames, li: usize, layer_frame: f64, fps: i32) -> i64 {
    let mut seconds = video_source_seconds(l, frames, li, layer_frame, fps);
    if l.time_remap {
        // Held inside the footage: before it, its first picture; after it, its last.
        let last = if l.source_duration_ms > 0.0 { (l.source_duration_ms - 1.0) / 1000.0 } else { seconds };
        seconds = seconds.clamp(0.0, last.max(0.0));
    }
    (seconds.max(0.0) * 1e7).round() as i64
}

/// A picture of footage and the stretch of footage time it stands for
/// (100 ns): when it starts and how long it stays on screen.
pub struct Shown {
    pub picture: Picture,
    pub start: i64,
    pub length: i64,
}

/// What gives footage pictures by time: NativeMedia's videoFrame.
pub trait FrameSource {
    fn video_frame(&mut self, path: &str, time: i64) -> Result<Shown, Error>;
}

/// footageShrink: a viewer's pictures 1, 2 or 4 times smaller than the
/// footage, as small as they can be and still be drawn no smaller than
/// they show. `on_screen` is how many viewer pixels one of footage covers.
pub fn footage_shrink(on_screen: f64) -> u32 {
    if !(on_screen > 0.0) {
        return 1;
    }
    let mut shrink = 1;
    while shrink < 4 && on_screen * f64::from(shrink) * 2.0 <= 1.0001 {
        shrink *= 2;
    }
    shrink
}

/// What footage shows at a time, read but not yet made where it has to be: a
/// reader gives its pictures one after another, and what is between two of them is
/// work that any thread can do -- the one that draws the frame does.
#[derive(Clone)]
pub enum Read {
    /// One of footage's own.
    Whole(Picture),
    /// The two mixed, so much of the second and less than all of it (Frame Mix).
    Mixed(Picture, Picture, f64),
    /// Carried part of the way from one to the next (Pixel Motion).
    Carried(Between),
}

impl Read {
    /// How large the picture is.
    pub fn size(&self) -> (u32, u32) {
        match self {
            Read::Whole(p) | Read::Mixed(p, ..) => (p.width, p.height),
            Read::Carried(between) => between.size(),
        }
    }

    /// Whether every pixel of it is opaque, as far as that is known without a look at
    /// them.
    pub fn known_opaque(&self) -> bool {
        match self {
            Read::Whole(p) => !p.alpha,
            Read::Mixed(..) => true,
            Read::Carried(between) => !between.alpha(),
        }
    }

    pub fn made(&self) -> Picture {
        match self {
            Read::Whole(p) => p.clone(),
            Read::Mixed(first, second, amount) => mix_frames(first, second, *amount),
            Read::Carried(between) => between.made(),
        }
    }
}

/// footageFrame: the picture on screen in `path` at `time` (100 ns); with
/// `blend`, mixed with the next picture by how far between the two the time
/// falls. Also the stretch of footage time the picture stands for: the
/// decoded picture's own, or just `time` when mixed.
pub fn footage_frame(media: &mut dyn FrameSource, path: &str, time: i64, blend: i32) -> Result<(Picture, i64, i64), Error> {
    footage_read(media, path, time, blend).map(|(read, from, until)| (read.made(), from, until))
}

/// The same, the footage read and nothing made yet.
pub fn footage_read(media: &mut dyn FrameSource, path: &str, time: i64, blend: i32) -> Result<(Read, i64, i64), Error> {
    let Shown { picture, start, length } = media.video_frame(path, time)?;
    let (mut from, mut until) = (time, time + 1);
    if blend == 0 && length > 0 && start <= time && time < start + length {
        (from, until) = (start, start + length);
    }
    if blend == 0 || picture.is_null() || length <= 0 {
        return Ok((Read::Whole(picture), from, until));
    }
    let amount = (time - start) as f64 / length as f64;
    // On a picture's own start there is nothing to mix.
    if amount < 0.002 {
        return Ok((Read::Whole(picture), from, until));
    }
    // A little into the next picture, not on its edge: timestamps are whole
    // 100 ns steps, so at 30 fps every third picture starts one step after
    // the last one's start plus its length.
    let into = start + length + 1i64.max((length / 4).min(10000));
    let Ok(next) = media.video_frame(path, into) else { return Ok((Read::Whole(picture), from, until)) };
    // The last picture of the footage has no next one to go towards.
    if next.picture.is_null() || next.start <= start {
        return Ok((Read::Whole(picture), from, until));
    }
    let amount = amount.clamp(0.0, 1.0);
    let read = if blend == 2 {
        // Frame Blending's Pixel Motion (pixelMotionFrame).
        Between::new(&picture, &next.picture, amount).map_or_else(Read::Whole, Read::Carried)
    } else if amount < 1.0 {
        Read::Mixed(picture, next.picture, amount)
    } else {
        Read::Whole(next.picture)
    };
    Ok((read, from, until))
}

/// The picture as Format_RGB32: an animated picture's premultiplied pixels
/// unpremultiplied and made opaque.
fn opaque(p: &Picture) -> Picture {
    if !p.alpha {
        return p.clone();
    }
    let mut data = p.data.as_ref().clone();
    for px in data.chunks_exact_mut(4) {
        let a = u32::from(px[3]);
        if a == 0 {
            px[..3].fill(0);
        } else if a < 255 {
            for c in &mut px[..3] {
                *c = ((u32::from(*c) * 255 + a / 2) / a).min(255) as u8;
            }
        }
        px[3] = 255;
    }
    Picture::new(p.width, p.height, data, false)
}

/// A picture drawn at another size, read between its pixels.
pub fn resized_picture(p: &Picture, width: u32, height: u32) -> Picture {
    let mut data = vec![0u8; (width * height * 4) as usize];
    let (sx, sy) = (f64::from(p.width) / f64::from(width), f64::from(p.height) / f64::from(height));
    data.par_chunks_mut((width * 4) as usize).enumerate().for_each(|(y, row)| {
        let fy = ((y as f64 + 0.5) * sy - 0.5).clamp(0.0, f64::from(p.height - 1));
        let (y0, ty) = (fy.floor() as u32, fy - fy.floor());
        let y1 = (y0 + 1).min(p.height - 1);
        for x in 0..width {
            let fx = ((f64::from(x) + 0.5) * sx - 0.5).clamp(0.0, f64::from(p.width - 1));
            let (x0, tx) = (fx.floor() as u32, fx - fx.floor());
            let x1 = (x0 + 1).min(p.width - 1);
            for c in 0..4 {
                let at = |xx: u32, yy: u32| f64::from(p.data[((yy * p.width + xx) * 4) as usize + c]);
                let top = at(x0, y0) * (1.0 - tx) + at(x1, y0) * tx;
                let bottom = at(x0, y1) * (1.0 - tx) + at(x1, y1) * tx;
                row[(x * 4) as usize + c] = (top * (1.0 - ty) + bottom * ty).round() as u8;
            }
        }
    });
    Picture::new(width, height, data, p.alpha)
}

/// mixFrames: (1 - amount) of `first` with amount of `second`, byte by
/// byte, in 256ths.
pub fn mix_frames(first: &Picture, second: &Picture, amount: f64) -> Picture {
    if second.is_null() || amount <= 0.0 {
        return first.clone();
    }
    if first.is_null() || amount >= 1.0 {
        return second.clone();
    }
    let a = opaque(first);
    let mut b = opaque(second);
    if (b.width, b.height) != (a.width, a.height) {
        b = resized_picture(&b, a.width, a.height);
    }
    // (No more than 256 of 255: in 16 bits.)
    let w = (amount * 256.0).round() as u16;
    let keep = 256 - w;
    let mut out = vec![0u8; a.data.len()];
    // What a core mixes at a time.
    const PART: usize = 1 << 20;
    out.par_chunks_mut(PART).zip(a.data.par_chunks(PART)).zip(b.data.par_chunks(PART)).for_each(|((o, pa), pb)| {
        wavy_lanes::at_best(
            #[inline(always)]
            || {
                for ((o, &a), &b) in o.iter_mut().zip(pa).zip(pb) {
                    *o = ((u16::from(a) * keep + u16::from(b) * w + 128) >> 8) as u8;
                }
            },
        );
    });
    Picture::new(a.width, a.height, out, false)
}

/// addRemappedSound: a remapped layer's sound as its picture goes, samples
/// [first, first + count) of the Main at 48 kHz added into `sum` (stereo,
/// interleaved). `pcm` is the footage's whole sound, 16-bit stereo at
/// 48 kHz. Slowed, it plays slower and lower; backwards, backwards; held,
/// silent.
#[allow(clippy::too_many_arguments)]
pub fn add_remapped_sound(pcm: &[i16], l: &Layer, frames: &Frames, li: usize, fps: i32, first: i64, count: i64, sum: &mut [i64]) {
    let pcm_frames = (pcm.len() / 2) as i64;
    if pcm_frames < 2 || count <= 0 {
        return;
    }
    if l.extra.get("keepPitch").is_some_and(|v| v.to_bool(false)) {
        crate::keptpitch::add_pitch_kept_sound(pcm, l, frames, li, fps, first, count, sum);
        return;
    }
    // Main frames a sample lasts.
    let per_sample = f64::from(fps.max(1)) / 48000.0;
    for n in 0..count {
        let layer_frame = (first + n) as f64 * per_sample - l.start;
        if layer_frame < 0.0 || layer_frame >= l.duration {
            continue;
        }
        // Where in the footage's sound this sample falls, and where the next
        // one does: how fast the footage is running here.
        let at = layer_footage_time(l, frames, li, layer_frame, fps) as f64 * 48000.0 / 1e7;
        let next = layer_footage_time(l, frames, li, layer_frame + per_sample, fps) as f64 * 48000.0 / 1e7;
        // Held (or run past the footage's end): the picture stands still, and
        // so does the sound -- silence, not one sample repeated into a buzz.
        if (next - at).abs() < 0.02 {
            continue;
        }
        let i = at.floor() as i64;
        if i < 0 || i + 1 >= pcm_frames {
            continue;
        }
        let f = at - i as f64;
        for c in 0..2usize {
            let (a, b) = (f64::from(pcm[i as usize * 2 + c]), f64::from(pcm[(i as usize + 1) * 2 + c]));
            sum[n as usize * 2 + c] += (a * (1.0 - f) + b * f).round() as i64;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Footage of two pictures, each 100 units long: a bright square on a
    /// textured ground, 8 pixels further right in the second.
    struct Two;
    impl FrameSource for Two {
        fn video_frame(&mut self, _: &str, time: i64) -> Result<Shown, Error> {
            let at = (time / 100).min(1);
            let left = 70.0 + 8.0 * at as f64;
            let (w, h) = (160u32, 96u32);
            let mut data = vec![255u8; (w * h * 4) as usize];
            for y in 0..h {
                for x in 0..w {
                    let ground = 90.0 + 30.0 * ((f64::from(x) * 0.37).sin() * (f64::from(y) * 0.29).cos());
                    let inside = (f64::from(x) + 0.5 - left).abs() < 14.0 && (f64::from(y) - 48.0).abs() < 14.0;
                    let v = if inside { 220.0 + 15.0 * ((f64::from(x) - left) * 0.9).sin() } else { ground };
                    let o = ((y * w + x) * 4) as usize;
                    data[o..o + 3].fill(v as u8);
                }
            }
            Ok(Shown { picture: Picture::new(w, h, data, false), start: at * 100, length: 100 })
        }
    }

    #[test]
    fn frame_blending_holds_mixes_or_carries_the_pixels() {
        // Halfway: held, the first picture; mixed, two faint edges; carried,
        // one solid square half the way along.
        let at = |p: &Picture, x: u32| p.data[((48 * p.width + x) * 4) as usize];
        let (held, from, until) = footage_frame(&mut Two, "x", 50, 0).unwrap();
        assert_eq!((from, until), (0, 100));
        let (mixed, ..) = footage_frame(&mut Two, "x", 50, 1).unwrap();
        let (moved, from, until) = footage_frame(&mut Two, "x", 50, 2).unwrap();
        assert_eq!((from, until), (50, 51));
        // Just inside the square's right edge at the halfway place.
        assert!(at(&held, 86) < 130, "held {}", at(&held, 86));
        assert!((130..190).contains(&at(&mixed, 86)), "mixed {}", at(&mixed, 86));
        assert!(at(&moved, 86) > 190, "moved {}", at(&moved, 86));
    }

    #[test]
    fn shrink_as_the_viewer_shows() {
        assert_eq!(footage_shrink(1.0), 1);
        assert_eq!(footage_shrink(0.5), 2);
        assert_eq!(footage_shrink(0.3), 2);
        assert_eq!(footage_shrink(0.25), 4);
        assert_eq!(footage_shrink(0.01), 4);
        assert_eq!(footage_shrink(0.0), 1);
    }

    #[test]
    fn mixed_in_256ths() {
        let a = Picture::new(1, 1, vec![0, 100, 200, 255], false);
        let b = Picture::new(1, 1, vec![255, 0, 100, 255], false);
        let m = mix_frames(&a, &b, 0.25);
        // keep 192, w 64: (0*192 + 255*64 + 128) >> 8 = 64
        assert_eq!(m.data.as_slice(), &[64, 75, 175, 255]);
    }
}
