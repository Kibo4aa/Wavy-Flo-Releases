//! macOS' own readers and writers, and an iPad's, behind native_shared.rs: footage
//! through AVFoundation, decoded by the media engine where it knows the codec and made
//! RGB here; a footage's sound as 16-bit stereo PCM at 48 kHz; and an MP4 (H.264 or HEVC,
//! and AAC), its pictures made Rec. 709 video here and encoded by VideoToolbox. Footage
//! macOS has no decoder for goes to FFmpeg, an animated picture to [`crate::animated`].
//!
//! What is said of times in native.rs holds here: they are in 100 ns, from where the
//! footage's first picture is. AVFoundation itself heeds an MP4's edit list, so that
//! picture is at 0 nearly always.

use std::collections::VecDeque;

pub use crate::apple::{to_48k, Time};
use crate::apple::{self, Asset, Coded, Encoder, Input, Kind, Matrix, Pixels, Reading, Sample, Track, Wish, Writer};
use crate::native::Sounding;
use crate::yuv::{bgra_from, opaque_bgra, rec709_nv12, Coding, Planes};
use crate::{Error, Picture};

/// A movie file being read: its pictures, and where the reading stands.
pub struct Footage {
    track: Track,
    coded: Coded,
    /// The format its pictures are asked for in.
    format: u32,
    /// When its first picture starts and its last one ends, by the reader.
    pub first: i64,
    pub end: i64,
    reading: Reading,
    /// The next picture and its start. A picture lasts until the next, which
    /// is all that is known of its length: so one is always read ahead.
    ahead: Option<(Pixels, i64)>,
}

/// Which planes a codec's pictures come in without losing any of them.
fn format_for(c: &Coded) -> u32 {
    const HALF: [&[u8; 4]; 6] = [b"apcn", b"apch", b"apcs", b"apco", b"jpeg", b"mjpg"];
    const QUARTER: [&[u8; 4]; 14] =
        [b"avc1", b"avc2", b"avc3", b"avc4", b"hvc1", b"hev1", b"dvh1", b"dvhe", b"av01", b"vp09", b"mp4v", b"s263", b"h263", b"mp2v"];
    let any = |list: &[&[u8; 4]]| list.iter().any(|name| apple::code(name) == c.codec);
    match (any(&QUARTER), any(&HALF), c.full_range) {
        (true, _, false) => apple::VIDEO_420,
        (true, _, true) => apple::FULL_420,
        (_, true, false) => apple::VIDEO_422,
        (_, true, true) => apple::FULL_422,
        // The rest as macOS itself makes them RGB: 4:4:4, and what is RGB.
        _ => apple::BGRA,
    }
}

impl Footage {
    pub fn open(path: &str) -> Result<Footage, Error> {
        let asset = Asset::open(path).ok_or("Open source media")?;
        let track = asset.track(Kind::Picture).ok_or("Open source media: it has no pictures macOS reads")?;
        let coded = track.coded().ok_or("Read decoded video format")?;
        let (w, h) = (coded.shown.2, coded.shown.3);
        if w == 0 || h == 0 || w * h > 100_000_000 {
            return Err("Unsupported video dimensions".into());
        }
        let format = format_for(&coded);
        let reading = track.pictures(format, None)?;
        let ahead = next_picture(&reading)?;
        let first = ahead.as_ref().ok_or("Video ended before requested frame")?.1;
        let end = track.range().1.unwrap_or(first + 1).max(first + 1);
        Ok(Footage { track, coded, format, first, end, reading, ahead })
    }

    /// Its size as shown.
    pub fn size(&self) -> (u32, u32) {
        (self.coded.shown.2 as u32, self.coded.shown.3 as u32)
    }

    /// Whether the media engine decodes it.
    pub fn by_hardware(&self) -> bool {
        apple::decoded_by_hardware(self.coded.codec)
    }

    /// When the picture starts that `next` gives.
    pub fn stands(&self) -> Option<i64> {
        self.ahead.as_ref().map(|a| a.1)
    }

    /// Where the footage's own start is on the reader's clock: at its first
    /// picture, unless that is so late that the wait is meant.
    pub fn offset(&self) -> i64 {
        if self.first > 0 && self.first < 20_000_000 {
            self.first
        } else {
            0
        }
    }

    /// The reading begun again at the picture on screen at `time`.
    pub fn seek(&mut self, time: i64) -> Result<(), Error> {
        self.ahead = None;
        // From that picture's own start: begun inside it, the reader would
        // say it starts there.
        let begun = self.track.picture_start(Time::from_ticks(time));
        // No table to find it in: read from a little before.
        let start = begun.unwrap_or_else(|| Time::from_ticks((time - 10_000_000).max(0)));
        self.reading = self.track.pictures(self.format, Some(start))?;
        self.ahead = next_picture(&self.reading)?;
        Ok(())
    }

    /// The next picture, its start and its end; none after the last. `last`
    /// says there is none after it.
    pub fn next(&mut self) -> Result<Option<(Pixels, i64, i64, bool)>, Error> {
        let Some((pixels, start)) = self.ahead.take() else { return Ok(None) };
        self.ahead = next_picture(&self.reading)?;
        let end = self.ahead.as_ref().map_or(self.end, |a| a.1).max(start + 1);
        Ok(Some((pixels, start, end, self.ahead.is_none())))
    }

    /// A decoder's picture as RGB, at 1/shrink of the footage's size.
    pub fn picture(&self, pixels: &Pixels, shrink: u32) -> Result<Picture, Error> {
        picture_of(pixels, &self.coded, shrink)
    }
}

fn next_picture(reading: &Reading) -> Result<Option<(Pixels, i64)>, Error> {
    while let Some(sample) = reading.next().map_err(|e| format!("Read video frame: {e}"))? {
        if let Some((pixels, start)) = sample.pixels().zip(sample.start().ticks()) {
            return Ok(Some((pixels, start)));
        }
    }
    Ok(None)
}

/// How a footage's colours are coded, as native.rs reads them: the stream's
/// matrix when it says, else Rec. 709 for a picture 720 high or more and Rec.
/// 601 below.
fn coding_of(c: &Coded) -> Coding {
    let weights = match c.matrix {
        Some(Matrix::Rec709) => Coding::REC709,
        Some(Matrix::Rec601) => Coding::REC601,
        Some(Matrix::Rec2020) => Coding::REC2020,
        None if c.shown.3 >= 720 => Coding::REC709,
        None => Coding::REC601,
    };
    Coding { left: c.chroma_left, ..Coding::new(weights, c.full_range) }
}

fn picture_of(pixels: &Pixels, coded: &Coded, shrink: u32) -> Result<Picture, Error> {
    let (x, y, w, h) = coded.shown;
    let (width, height) = pixels.size();
    if x + w > width || y + h > height {
        return Err("Unsupported video dimensions".into());
    }
    let shrink = shrink as usize;
    let out = if shrink > 1 { (2.max((w / shrink) & !1), 2.max((h / shrink) & !1)) } else { (w, h) };
    let format = pixels.format();
    let data = pixels.look(|planes| match planes {
        [luma, chroma] => {
            let down = if format == apple::VIDEO_422 || format == apple::FULL_422 { 1 } else { 2 };
            let planes = Planes { luma: luma.bytes, luma_stride: luma.stride, chroma: chroma.bytes, chroma_stride: chroma.stride, across: 2, down };
            Some(bgra_from(&planes, &coding_of(coded), coded.shown, out))
        }
        [whole] => Some(opaque_bgra(whole.bytes, whole.stride, coded.shown, out)),
        _ => None,
    })?;
    Ok(Picture::new(out.0 as u32, out.1 as u32, data.ok_or("Read video pixels")?, false))
}

/// A file's sound at its own rate, two channels of it.
pub struct SoundRead {
    reading: Reading,
    rate: f64,
    /// Channels its samples come with.
    channels: usize,
    /// Where the next stretch begins, if it does not say.
    at: i64,
    /// The first stretch, read to see whether it can be read at all.
    first: Option<(i64, Vec<f32>)>,
}

impl SoundRead {
    fn begin(track: &Track) -> Result<SoundRead, Error> {
        let (rate, channels) = track.sound_rate().ok_or("Inspect audio stream")?;
        let open = |two: bool| -> Result<SoundRead, Error> {
            let reading = track.sound(two)?;
            let mut read = SoundRead { reading, rate, channels: if two { 2 } else { channels as usize }, at: 0, first: None };
            // The first stretch tells whether it can be read so at all.
            read.first = read.stretch()?;
            Ok(read)
        };
        // More than two channels mixed down by their places; where macOS does
        // not know them, as they are, and the first two taken.
        open(true).or_else(|e| open(false).map_err(|_| e))
    }
}

impl Sounding for SoundRead {
    fn rate(&self) -> f64 {
        self.rate
    }

    /// The next stretch the reader has, as two channels.
    fn stretch(&mut self) -> Result<Option<(i64, Vec<f32>)>, Error> {
        if let Some(first) = self.first.take() {
            return Ok(Some(first));
        }
        while let Some(sample) = self.reading.next()? {
            let sound = sample.sound()?;
            if sound.len() < self.channels {
                continue;
            }
            let first = sample.first(self.rate).unwrap_or(self.at);
            let sound: Vec<f32> = if self.channels == 2 { sound } else { sound.chunks_exact(self.channels).flat_map(|f| [f[0], *f.get(1).unwrap_or(&f[0])]).collect() };
            self.at = first + sound.len() as i64 / 2;
            return Ok(Some((first, sound)));
        }
        Ok(None)
    }
}

/// A movie being written.
///
/// The encoder hands its pictures back in its own time, and the file takes
/// pictures and sound side by side: it refuses more of the one until it has
/// the other of the same time. So both wait here, compressed pictures and
/// sound, and are passed on as far as the file takes them; drawing the next
/// picture never waits for the file, only for the encoder when it falls
/// behind.
pub struct Movie {
    size: (u32, u32),
    encoder: Encoder,
    /// A second cut fine enough that every frame starts on a whole part.
    scale: i32,
    writer: Writer,
    /// The file's tracks. There from the first encoded picture on, whose
    /// format the file is told as it begins.
    pictures: Option<Input>,
    sounds: Option<Input>,
    waiting_pictures: VecDeque<Sample>,
    waiting_sound: VecDeque<Sample>,
    key_every: u32,
    written: u64,
}

/// Pictures inside the encoder at most: it works on several at once, and
/// holds a few back to choose what refers to what.
const INSIDE: u64 = 12;

impl Movie {
    #[allow(clippy::too_many_arguments)]
    pub fn begin(path: &str, w: u32, h: u32, fps: u32, bitrate: u32, audio: bool, key_every: u32, hevc: bool) -> Result<Movie, Error> {
        // 4:2:0 has a chroma sample to every two pixels: an odd one left over
        // is dropped, as rec709_nv12 drops it.
        let (w, h) = (w & !1, h & !1);
        let encoder = Encoder::new(&Wish { hevc, width: w, height: h, fps, bitrate, key_every }).map_err(|status| {
            if hevc {
                format!("This computer has no H.265 encoder for this size (macOS error {status}): render as H.264 instead.")
            } else {
                apple::failed("Add H.264 stream", status)
            }
        })?;
        let scale = fps.clamp(1, 2_000_000) as i32 * 1000;
        let writer = Writer::new(path, scale)?;
        let sound = if audio { Some(writer.sound()?) } else { None };
        Ok(Movie {
            size: (w, h),
            encoder,
            scale,
            writer,
            pictures: None,
            sounds: sound,
            waiting_pictures: VecDeque::new(),
            waiting_sound: VecDeque::new(),
            key_every,
            written: 0,
        })
    }

    pub fn picture(&mut self, bgra: &[u8], width: u32, height: u32, start: Time, length: Time) -> Result<(), Error> {
        if (width & !1, height & !1) != self.size || bgra.len() < width as usize * height as usize * 4 {
            return Err(format!("Encode video frame: a picture of {width}x{height} in a movie of {}x{}", self.size.0, self.size.1));
        }
        let key = self.key_every > 0 && self.written % u64::from(self.key_every) == 0;
        self.encoder.encode(&rec709_nv12(bgra, width, height), start, length, key, INSIDE)?;
        self.written += 1;
        self.pass_on()
    }

    /// Interleaved stereo 16-bit sound from sample `first` on, in a movie that has any.
    pub fn sound(&mut self, pcm: &[u8], first: i64) -> Result<(), Error> {
        if self.sounds.is_none() {
            return Ok(());
        }
        self.waiting_sound.push_back(Sample::of_sound(pcm, first)?);
        self.pass_on()
    }

    /// What waits given to the file, as far as it takes it.
    fn pass_on(&mut self) -> Result<(), Error> {
        self.waiting_pictures.append(&mut self.encoder.take()?);
        if self.pictures.is_none() {
            let Some(first) = self.waiting_pictures.front() else { return Ok(()) };
            self.pictures = Some(self.writer.pictures_like(first, self.scale)?);
            self.writer.start()?;
        }
        for (track, waiting, operation) in [(&self.pictures, &mut self.waiting_pictures, "Encode video frame"), (&self.sounds, &mut self.waiting_sound, "Encode audio")] {
            let Some(track) = track else { continue };
            while track.is_ready() {
                let Some(sample) = waiting.pop_front() else { break };
                if !track.append(&sample) {
                    return Err(format!("{operation}: {}", self.writer.why()));
                }
            }
        }
        if self.writer.is_writing() {
            Ok(())
        } else {
            Err(format!("Write MP4: {}", self.writer.why()))
        }
    }

    pub fn finish(&mut self) -> Result<(), Error> {
        self.encoder.finish()?;
        self.pass_on()?;
        if self.pictures.is_none() {
            return Err("Finalize MP4: it has no pictures".into());
        }
        // A track that has all of its own is ended, so the file asks the
        // other's of it no longer.
        let (mut pictures, mut sound) = (self.pictures.take(), self.sounds.take());
        let mut still = 0u32;
        while pictures.is_some() || sound.is_some() {
            let before = self.waiting_pictures.len() + self.waiting_sound.len();
            for (track, waiting) in [(&mut pictures, &mut self.waiting_pictures), (&mut sound, &mut self.waiting_sound)] {
                let Some(open) = track else { continue };
                while open.is_ready() {
                    let Some(sample) = waiting.pop_front() else { break };
                    if !open.append(&sample) {
                        return Err(format!("Finalize MP4: {}", self.writer.why()));
                    }
                }
                if waiting.is_empty() {
                    open.end();
                    *track = None;
                }
            }
            if !self.writer.is_writing() {
                return Err(format!("Finalize MP4: {}", self.writer.why()));
            }
            // The file writes on a thread of its own: given a moment when it
            // takes nothing, and given up after a minute of that.
            if before > 0 && before == self.waiting_pictures.len() + self.waiting_sound.len() {
                still += 1;
                if still > 60_000 {
                    return Err("Finalize MP4: the file takes no more".into());
                }
                std::thread::sleep(std::time::Duration::from_millis(1));
            } else {
                still = 0;
            }
        }
        self.writer.finish()
    }
}

impl Drop for Movie {
    fn drop(&mut self) {
        // Stopped half way: nothing left of it. One finished is left alone.
        self.writer.cancel();
    }
}

/// The sound of the file in `path`; None where it has none.
pub fn sound(path: &str) -> Result<Option<SoundRead>, Error> {
    let asset = Asset::open(path).ok_or("Open source media")?;
    match asset.track(Kind::Sound) {
        Some(track) => SoundRead::begin(&track).map(Some),
        None if asset.has_tracks() => Ok(None),
        None => Err("Open source media".into()),
    }
}

/// How long a file's footage or sound runs (ms), as macOS says; None when it
/// cannot open it or does not say.
pub fn media_duration_ms(path: &str) -> Option<i64> {
    let asset = Asset::open(path)?;
    asset.has_tracks().then(|| asset.length().ticks()).flatten().filter(|&t| t > 0).map(|t| t / 10_000)
}

/// A footage's frames a second; None when macOS cannot open it or does not
/// say.
pub fn video_rate(path: &str) -> Option<f64> {
    Asset::open(path)?.track(Kind::Picture)?.rate()
}
