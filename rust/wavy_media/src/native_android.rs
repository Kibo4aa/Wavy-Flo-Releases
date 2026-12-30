//! Android's own readers and writers, behind native_shared.rs: footage taken apart by its
//! extractor, decoded by the device's media engine where it knows the codec and made RGB
//! here; a footage's sound as 16-bit stereo PCM at 48 kHz; and an MP4 (H.264 or HEVC, and
//! AAC), its pictures made Rec. 709 video here, encoded by the device and put in the file
//! by our own hand (mp4.rs), which also tells when exactly each picture of one is shown:
//! Android itself counts in whole microseconds.
//!
//! What is said of times in native.rs holds here: they are in 100 ns, from where the
//! footage's first picture is.

use std::borrow::Cow;
use std::cell::Cell;
use std::collections::BTreeMap;
use std::ffi::CStr;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use rayon::prelude::*;

use crate::android_media::{by_turns, Codec, Format, Given, Parts, Plane, Screen};
use crate::mp4;
use crate::native::Sounding;
pub use crate::resample::to_48k;
use crate::yuv::{bgra_from, rec709_nv12, Coding, Planes};
use crate::{Error, Picture};

/// A whole number of parts of a second.
#[derive(Clone, Copy, Debug)]
pub struct Time {
    value: i64,
    scale: i32,
}

impl Time {
    /// `value` parts of a second cut in `scale`.
    pub fn new(value: i64, scale: i32) -> Time {
        Time { value, scale: scale.max(1) }
    }

    pub fn from_ticks(ticks: i64) -> Time {
        Time::new(ticks, 10_000_000)
    }

    /// The nearest part of a second cut in `scale`.
    fn parts(self, scale: u32) -> i64 {
        let own = i128::from(self.scale);
        ((i128::from(self.value) * i128::from(scale) * 2 + own) / (own * 2)) as i64
    }
}

/// How long a codec may be silent before it is taken to have stopped for good.
const SILENT: Duration = Duration::from_secs(8);

/// Those Android itself brings, which work on the processor: asked when the device's own
/// does not take what it is given (too large, or too many at once).
fn by_the_processor(kind: &str, encodes: bool) -> [String; 2] {
    let name = match kind {
        "video/avc" => "avc",
        "video/hevc" => "hevc",
        "video/x-vnd.on2.vp8" => "vp8",
        "video/x-vnd.on2.vp9" => "vp9",
        "video/av01" => "av1",
        "video/mp4v-es" => "mpeg4",
        "video/3gpp" => "h263",
        _ => "raw",
    };
    let work = if encodes { "encoder" } else { "decoder" };
    [format!("c2.android.{name}.{work}"), format!("OMX.google.{}.{work}", if name == "avc" { "h264" } else { name })]
}

// ---- Footage --------------------------------------------------------------------

/// A movie file being read: its pictures, and where the reading stands.
pub struct Footage {
    /// The next picture and its start. A picture lasts until the next, which is all that
    /// is known of its length: so one is always read ahead.
    ahead: Option<(Pixels, i64)>,
    codec: Arc<Codec>,
    /// Goes after the decoder that shows its pictures on it.
    screen: Screen,
    parts: Parts,
    size: (u32, u32),
    coding: Coding,
    /// When its first picture starts and its last one ends.
    pub first: i64,
    pub end: i64,
    /// When each picture starts, by the file's own tables, where it has such.
    starts: Vec<i64>,
    /// Counts the seeks: what was decoded before one is no longer to be had.
    round: Arc<AtomicU64>,
    fed_all: bool,
    given_all: bool,
}

/// A picture in the decoder's hands, to be shown and looked at, or passed over.
pub struct Pixels {
    codec: Arc<Codec>,
    index: usize,
    /// In microseconds, as the decoder counts.
    time: i64,
    round: u64,
    now: Arc<AtomicU64>,
    shown: Cell<bool>,
}

impl Drop for Pixels {
    fn drop(&mut self) {
        if !self.shown.get() && self.round == self.now.load(Ordering::Relaxed) {
            self.codec.release(self.index, false);
        }
    }
}

impl Footage {
    pub fn open(path: &str) -> Result<Footage, Error> {
        let parts = Parts::open(path).ok_or("Open source media")?;
        let (track, format) = parts.track("video/").ok_or("Open source media: it has no pictures Android reads")?;
        let side = |name: &CStr| format.whole(name).and_then(|v| u32::try_from(v).ok()).unwrap_or(0);
        let (w, h) = (side(c"width"), side(c"height"));
        if w == 0 || h == 0 || u64::from(w) * u64::from(h) > 100_000_000 {
            return Err("Unsupported video dimensions".into());
        }
        parts.choose(track)?;
        let kind = format.kind();
        let begin = |codec: Option<Codec>| -> Result<(Screen, Codec), Error> {
            let screen = Screen::new(w, h)?;
            let codec = codec.ok_or_else(|| format!("Open source media: this device has no decoder for {kind}"))?;
            codec.begin(&format, Some(&screen), false)?;
            Ok((screen, codec))
        };
        // The emulator's own hands pictures over in the order they are decoded, not shown.
        let own = Codec::decoder(&kind).filter(|c| !c.name.starts_with("c2.goldfish."));
        let (screen, codec) = begin(own).or_else(|e| by_the_processor(&kind, false).iter().find_map(|name| begin(Codec::named(name)).ok()).ok_or(e))?;
        let told = mp4::look(Path::new(path)).and_then(|l| l.pictures);
        let (starts, end) = told.map_or((Vec::new(), None), |p| (p.starts, Some(p.end)));
        let end = end.or_else(|| Some(format.whole(c"durationUs")? * 10)).unwrap_or(0);
        let mut footage = Footage {
            ahead: None,
            codec: Arc::new(codec),
            screen,
            parts,
            size: (w, h),
            coding: Coding::new(Coding::REC709, false),
            first: 0,
            end,
            starts,
            round: Arc::default(),
            fed_all: false,
            given_all: false,
        };
        footage.ahead = footage.next_picture()?;
        footage.first = footage.ahead.as_ref().ok_or("Video ended before requested frame")?.1;
        footage.end = end.max(footage.first + 1);
        // By now the decoder has read how the pictures are coded.
        let given = footage.codec.format();
        if let Some([left, top, right, bottom]) = given.as_ref().and_then(Format::seen) {
            if let (Ok(w), Ok(h)) = (u32::try_from(right - left + 1), u32::try_from(bottom - top + 1)) {
                footage.size = if w > 0 && h > 0 { (w, h) } else { footage.size };
            }
        }
        let told = |name: &CStr| given.as_ref().and_then(|g| g.whole(name)).filter(|&v| v > 0).or_else(|| format.whole(name)).filter(|&v| v > 0);
        let weights = match told(c"color-standard") {
            Some(1) => Coding::REC709,
            Some(2 | 4) => Coding::REC601,
            Some(6) => Coding::REC2020,
            // As native.rs has it where the stream does not say.
            _ if footage.size.1 >= 720 => Coding::REC709,
            _ => Coding::REC601,
        };
        footage.coding = Coding::new(weights, told(c"color-range") == Some(1));
        Ok(footage)
    }

    /// Its size as shown.
    pub fn size(&self) -> (u32, u32) {
        self.size
    }

    /// Whether the media engine decodes it.
    pub fn by_hardware(&self) -> bool {
        !self.codec.is_software()
    }

    /// When the picture starts that `next` gives.
    pub fn stands(&self) -> Option<i64> {
        self.ahead.as_ref().map(|a| a.1)
    }

    /// Where the footage's own start is on the reader's clock: at its first picture,
    /// unless that is so late that the wait is meant.
    pub fn offset(&self) -> i64 {
        if self.first > 0 && self.first < 20_000_000 { self.first } else { 0 }
    }

    /// The reading begun again at the picture on screen at `time`: at the key picture
    /// before it, those between passed over by whoever asks.
    pub fn seek(&mut self, time: i64) -> Result<(), Error> {
        self.ahead = None;
        self.round.fetch_add(1, Ordering::Relaxed);
        self.codec.flush()?;
        self.parts.seek(time / 10)?;
        (self.fed_all, self.given_all) = (false, false);
        self.ahead = self.next_picture()?;
        Ok(())
    }

    /// The next picture, its start and its end; none after the last. `last` says there is
    /// none after it.
    pub fn next(&mut self) -> Result<Option<(Pixels, i64, i64, bool)>, Error> {
        let Some((pixels, start)) = self.ahead.take() else { return Ok(None) };
        self.ahead = self.next_picture()?;
        let end = self.ahead.as_ref().map_or(self.end, |a| a.1).max(start + 1);
        Ok(Some((pixels, start, end, self.ahead.is_none())))
    }

    fn next_picture(&mut self) -> Result<Option<(Pixels, i64)>, Error> {
        let begun = Instant::now();
        loop {
            feed(&self.codec, &mut self.parts, &mut self.fed_all)?;
            if self.given_all {
                return Ok(None);
            }
            match self.codec.take(Duration::from_millis(10)).map_err(|e| format!("Read video frame: {e}"))? {
                Given::Piece(index, info) => {
                    self.given_all = info.is_last();
                    let round = self.round.load(Ordering::Relaxed);
                    let pixels = Pixels { codec: self.codec.clone(), index, time: info.time, round, now: self.round.clone(), shown: Cell::new(false) };
                    return Ok(Some((pixels, self.start_of(info.time))));
                }
                Given::Ended => {
                    self.given_all = true;
                    return Ok(None);
                }
                Given::Nothing if begun.elapsed() > SILENT => return Err("Read video frame: the decoder gives none".into()),
                Given::Nothing => {}
            }
        }
    }

    /// When a picture starts that Android says does at so many microseconds: what it left
    /// of the last one is in the file.
    fn start_of(&self, time: i64) -> i64 {
        let about = time * 10;
        let near = self.starts.partition_point(|&s| s < about - 5);
        self.starts.get(near).copied().filter(|&s| s < about + 15).unwrap_or(about)
    }

    /// A decoder's picture as RGB, at 1/shrink of the footage's size.
    pub fn picture(&self, pixels: &Pixels, shrink: u32) -> Result<Picture, Error> {
        if pixels.round != self.round.load(Ordering::Relaxed) || pixels.shown.replace(true) || !self.codec.release(pixels.index, true) {
            return Err("Read video pixels".into());
        }
        self.screen.look(pixels.time, |planes, seen| picture_of(planes, seen, self.size, &self.coding, shrink))?
    }
}

/// All a decoder takes of what there is still to read.
fn feed(codec: &Codec, parts: &mut Parts, fed_all: &mut bool) -> Result<(), Error> {
    while !*fed_all {
        let mut last = false;
        let took = codec.put(Duration::ZERO, &mut |room| {
            let piece = parts.next(room)?;
            last = piece.is_none();
            Ok(piece)
        })?;
        if !took {
            break;
        }
        *fed_all = last;
    }
    Ok(())
}

fn picture_of([luma, blue, red]: [Plane; 3], seen: (usize, usize, usize, usize), size: (u32, u32), coding: &Coding, shrink: u32) -> Result<Picture, Error> {
    let shown = (seen.0, seen.1, seen.2.min(size.0 as usize), seen.3.min(size.1 as usize));
    if shown.2 == 0 || shown.3 == 0 || luma.step != 1 {
        return Err("Unsupported video dimensions".into());
    }
    let (across, down) = ((shown.0 + shown.2).div_ceil(2), (shown.1 + shown.3).div_ceil(2));
    // Blue and red by turns, blue first: as most decoders give them, or put so.
    let (chroma, stride) = match by_turns(&blue, &red) {
        Some(both) => (Cow::Borrowed(both), blue.stride),
        None => {
            let mut both = vec![0u8; across * 2 * down];
            both.par_chunks_mut(across * 2 * 32).enumerate().for_each(|(part, rows)| {
                for (i, row) in rows.chunks_exact_mut(across * 2).enumerate() {
                    let y = part * 32 + i;
                    let (blue, red) = (blue.bytes[y * blue.stride..].iter().step_by(blue.step), red.bytes[y * red.stride..].iter().step_by(red.step));
                    for ((out, &u), &v) in row.chunks_exact_mut(2).zip(blue).zip(red) {
                        out.copy_from_slice(&[u, v]);
                    }
                }
            });
            (Cow::Owned(both), across * 2)
        }
    };
    if chroma.len() < stride * (down - 1) + across * 2 || luma.bytes.len() < luma.stride * (shown.1 + shown.3 - 1) + shown.0 + shown.2 {
        return Err("Read video pixels: a plane too short".into());
    }
    let shrink = shrink as usize;
    let out = if shrink > 1 { (2.max((shown.2 / shrink) & !1), 2.max((shown.3 / shrink) & !1)) } else { (shown.2, shown.3) };
    let planes = Planes { luma: luma.bytes, luma_stride: luma.stride, chroma: &chroma, chroma_stride: stride, across: 2, down: 2 };
    Ok(Picture::new(out.0 as u32, out.1 as u32, bgra_from(&planes, coding, shown, out), false))
}

// ---- Movies ---------------------------------------------------------------------

/// How an encoder wants its pictures laid.
struct Laid {
    /// Blue and red each in a plane of its own, rather than by turns.
    apart: bool,
    stride: usize,
    rows: usize,
}

/// A movie being written.
pub struct Movie {
    size: (u32, u32),
    hevc: bool,
    encoder: Codec,
    laid: Laid,
    /// A second cut fine enough that every frame starts on a whole part.
    scale: u32,
    file: mp4::Writer,
    sound: Option<SoundWritten>,
    /// Pictures inside the encoder: when they are shown and how long, by the microsecond
    /// they were given it with.
    inside: BTreeMap<i64, (i64, i64)>,
    key_every: u32,
    written: u64,
}

impl Movie {
    #[allow(clippy::too_many_arguments)]
    pub fn begin(path: &str, w: u32, h: u32, fps: u32, bitrate: u32, audio: bool, key_every: u32, hevc: bool) -> Result<Movie, Error> {
        // 4:2:0 has a chroma sample to every two pixels: an odd one left over is dropped,
        // as rec709_nv12 drops it.
        let (w, h) = (w & !1, h & !1);
        let fps = fps.clamp(1, 2_000_000);
        let (encoder, laid) = encoder(hevc, w, h, fps, bitrate, key_every).map_err(|e| {
            if hevc {
                format!("This device has no H.265 encoder for this size ({e}): render as H.264 instead.")
            } else {
                format!("Add H.264 stream: this device does not encode {w}x{h} ({e})")
            }
        })?;
        let sound = if audio { Some(SoundWritten::begin()?) } else { None };
        let file = mp4::Writer::new(path, fps * 1000)?;
        Ok(Movie { size: (w, h), hevc, encoder, laid, scale: fps * 1000, file, sound, inside: BTreeMap::new(), key_every, written: 0 })
    }

    pub fn picture(&mut self, bgra: &[u8], width: u32, height: u32, start: Time, length: Time) -> Result<(), Error> {
        if (width & !1, height & !1) != self.size || bgra.len() < width as usize * height as usize * 4 {
            return Err(format!("Encode video frame: a picture of {width}x{height} in a movie of {}x{}", self.size.0, self.size.1));
        }
        let video = rec709_nv12(bgra, width, height);
        // Each has a microsecond of its own, whatever the rate.
        let mut time = Time::parts(start, 1_000_000);
        while self.inside.contains_key(&time) {
            time += 1;
        }
        if self.key_every > 0 && self.written % u64::from(self.key_every) == 0 {
            self.encoder.key_next();
        }
        let (size, laid) = (self.size, &self.laid);
        let begun = Instant::now();
        loop {
            let put = self.encoder.put(Duration::from_millis(4), &mut |room| lay(&video, size, laid, room).map(|length| Some((length, time))));
            if put.map_err(|e| format!("Encode video frame: {e}"))? {
                break;
            }
            take_pictures(&self.encoder, &mut self.file, &mut self.inside, self.hevc, self.size, Duration::ZERO)?;
            if begun.elapsed() > SILENT {
                return Err("Encode video frame: the encoder takes no more".into());
            }
        }
        self.inside.insert(time, (start.parts(self.scale), length.parts(self.scale).max(1)));
        self.written += 1;
        take_pictures(&self.encoder, &mut self.file, &mut self.inside, self.hevc, self.size, Duration::ZERO).map(|_| ())
    }

    /// Interleaved stereo 16-bit sound from sample `first` on, in a movie that has any.
    pub fn sound(&mut self, pcm: &[u8], first: i64) -> Result<(), Error> {
        match &mut self.sound {
            Some(sound) => sound.write(pcm, first, &mut self.file),
            None => Ok(()),
        }
    }

    pub fn finish(&mut self) -> Result<(), Error> {
        if self.written == 0 {
            return Err("Finalize MP4: it has no pictures".into());
        }
        let mut begun = Instant::now();
        while !self.encoder.put(Duration::from_millis(4), &mut |_| Ok(None))? {
            take_pictures(&self.encoder, &mut self.file, &mut self.inside, self.hevc, self.size, Duration::ZERO)?;
            if begun.elapsed() > SILENT {
                return Err("Finalize MP4: the encoder takes no more".into());
            }
        }
        loop {
            let before = self.inside.len();
            if take_pictures(&self.encoder, &mut self.file, &mut self.inside, self.hevc, self.size, Duration::from_millis(20))? {
                break;
            }
            if self.inside.len() < before {
                begun = Instant::now();
            } else if begun.elapsed() > SILENT {
                return Err("Finalize MP4: the encoder does not come to an end".into());
            }
        }
        if let Some(sound) = self.sound.take() {
            sound.finish(&mut self.file)?;
        }
        self.file.finish()
    }
}

/// What the encoder has ready within `wait` put into the file; whether that was the last.
fn take_pictures(encoder: &Codec, file: &mut mp4::Writer, inside: &mut BTreeMap<i64, (i64, i64)>, hevc: bool, size: (u32, u32), wait: Duration) -> Result<bool, Error> {
    loop {
        let (index, info) = match encoder.take(wait).map_err(|e| format!("Encode video frame: {e}"))? {
            Given::Piece(index, info) => (index, info),
            Given::Ended => return Ok(true),
            Given::Nothing => return Ok(false),
        };
        let bytes = encoder.look(index, &info, <[u8]>::to_vec).ok_or("Encode video frame: the encoder gave no bytes")?;
        encoder.release(index, false);
        if info.is_config() {
            file.pictures(hevc, size, &bytes)?;
        } else {
            if !file.has_pictures() {
                // Told by the format, or by the first picture itself.
                let told = encoder.format().map(|f| [c"csd-0", c"csd-1", c"csd-2"].into_iter().filter_map(|n| f.bytes(n)).flatten().collect::<Vec<u8>>()).unwrap_or_default();
                file.pictures(hevc, size, &told).or_else(|_| file.pictures(hevc, size, &bytes))?;
            }
            // The one it was given with that microsecond, or the first of those inside.
            let time = if inside.contains_key(&info.time) { Some(info.time) } else { inside.keys().next().copied() };
            let (start, length) = time.and_then(|t| inside.remove(&t)).ok_or("Encode video frame: a picture too many")?;
            file.picture(&bytes, start, length)?;
        }
        if info.is_last() {
            return Ok(true);
        }
    }
}

/// The device's encoder for such a movie, ready for its pictures.
fn encoder(hevc: bool, w: u32, h: u32, fps: u32, bitrate: u32, key_every: u32) -> Result<(Codec, Laid), Error> {
    const BY_TURNS: i32 = 21;
    const APART: i32 = 19;
    let kind = if hevc { c"video/hevc" } else { c"video/avc" };
    if w == 0 || h == 0 {
        return Err("a movie of no size".into());
    }
    let begin = |codec: Option<Codec>, colours: i32, asked: bool| -> Result<(Codec, Laid), Error> {
        let codec = codec.ok_or("there is none")?;
        let mut wish = Format::new(kind)
            .with(c"width", w as i32)
            .with(c"height", h as i32)
            .with(c"color-format", colours)
            .with(c"bitrate", bitrate.min(i32::MAX as u32) as i32)
            .with(c"bitrate-mode", 1) // as few bits as a picture needs, so many on the whole
            .with(c"frame-rate", fps as i32)
            // Rec. 709, its transfer, 16 to 235.
            .with(c"color-standard", 1)
            .with(c"color-transfer", 3)
            .with(c"color-range", 2);
        wish = if key_every > 0 { wish.with_part(c"i-frame-interval", key_every as f32 / fps as f32) } else { wish.with(c"i-frame-interval", 2) };
        if asked {
            // High: the best H.264 every player knows. Android's own, on the processor, has
            // Main, and falls back on the poorest when asked for more; H.265's is Main too.
            const HIGH: i32 = 8;
            const MAIN: i32 = 2;
            const MAIN_265: i32 = 1;
            wish = wish.with(c"profile", if hevc { MAIN_265 } else if codec.is_software() { MAIN } else { HIGH });
        }
        codec.begin(&wish, None, true)?;
        let takes = codec.takes();
        let told = |name: &CStr, least: u32| takes.as_ref().and_then(|t| t.whole(name)).and_then(|v| usize::try_from(v).ok()).filter(|&v| v >= least as usize).unwrap_or(least as usize);
        let apart = takes.as_ref().and_then(|t| t.whole(c"color-format")).filter(|&c| c == i64::from(APART) || c == i64::from(BY_TURNS)).unwrap_or(i64::from(colours)) == i64::from(APART);
        let laid = Laid { apart, stride: told(c"stride", w), rows: told(c"slice-height", h) };
        Ok((codec, laid))
    };
    let mut first = None;
    let names = by_the_processor(&kind.to_string_lossy(), true);
    let makers: [&dyn Fn() -> Option<Codec>; 3] = [&|| Codec::encoder(kind), &|| Codec::named(&names[0]), &|| Codec::named(&names[1])];
    for make in makers {
        for (colours, asked) in [(BY_TURNS, true), (BY_TURNS, false), (APART, true), (APART, false)] {
            match begin(make(), colours, asked) {
                Ok(made) => return Ok(made),
                Err(e) => first = first.or(Some(e)),
            }
        }
    }
    Err(first.unwrap_or_default())
}

/// A picture (luma, then blue and red by turns) laid as the encoder wants it.
fn lay(video: &[u8], (w, h): (u32, u32), laid: &Laid, room: &mut [u8]) -> Result<usize, String> {
    let (w, h) = (w as usize, h as usize);
    let (luma, chroma) = video.split_at(w * h);
    let whole = laid.stride * laid.rows;
    let length = whole + if laid.apart { laid.stride / 2 * (h / 2) + laid.stride / 2 * (laid.rows / 2) } else { laid.stride * (h / 2) };
    if room.len() < length {
        return Err(format!("the encoder has room for {} bytes of {length}", room.len()));
    }
    let (above, below) = room.split_at_mut(whole);
    for (to, from) in above.chunks_mut(laid.stride).zip(luma.chunks_exact(w)) {
        to[..w].copy_from_slice(from);
    }
    if laid.apart {
        let (blue, red) = below.split_at_mut(laid.stride / 2 * (laid.rows / 2));
        for ((blue, red), from) in blue.chunks_mut(laid.stride / 2).zip(red.chunks_mut(laid.stride / 2)).zip(chroma.chunks_exact(w)) {
            for ((u, v), from) in blue.iter_mut().zip(red).zip(from.chunks_exact(2)) {
                (*u, *v) = (from[0], from[1]);
            }
        }
    } else {
        for (to, from) in below.chunks_mut(laid.stride).zip(chroma.chunks_exact(w)) {
            to[..w].copy_from_slice(from);
        }
    }
    Ok(length)
}

/// A movie's sound on its way through the AAC encoder.
struct SoundWritten {
    encoder: Codec,
    /// Not yet with the encoder.
    waiting: Vec<u8>,
    /// Frames it was given, and how many of all of them are meant.
    fed: i64,
    meant: i64,
    told: bool,
    before: u32,
}

fn sound_encoder() -> Result<Codec, Error> {
    // 320 kbit/s: the most AAC is made with for two channels.
    let wish = Format::new(c"audio/mp4a-latm").with(c"sample-rate", 48000).with(c"channel-count", 2).with(c"bitrate", 320_000).with(c"aac-profile", 2);
    let codec = Codec::encoder(c"audio/mp4a-latm").ok_or("Add AAC stream: this device has no encoder for it")?;
    codec.begin(&wish, None, true).map_err(|e| format!("Add AAC stream: {e}"))?;
    Ok(codec)
}

/// What comes before the first real sample in what the device's AAC encoder makes, in
/// frames: no one says it, and so it is listened for once -- a sound sent through it and
/// back, and found again.
fn before() -> u32 {
    static HEARD: OnceLock<u32> = OnceLock::new();
    *HEARD.get_or_init(|| listened().unwrap_or(2048))
}

fn listened() -> Option<u32> {
    // A few tones together, swelling and fading: like itself in one place only.
    const LONG: usize = 2048;
    let sound: Vec<f64> = (0..LONG)
        .map(|i| {
            let t = i as f64 / 48000.0;
            let swell = (std::f64::consts::PI * i as f64 / LONG as f64).sin().powi(2);
            [430.0, 1170.0, 2310.0, 4190.0].iter().map(|hz| (std::f64::consts::TAU * hz * t).sin()).sum::<f64>() * swell * 0.2
        })
        .collect();
    let encoder = sound_encoder().ok()?;
    let mut packets: Vec<Vec<u8>> = Vec::new();
    let mut config = Vec::new();
    let mut take = |wait| -> Option<bool> {
        loop {
            match encoder.take(wait).ok()? {
                Given::Piece(index, info) => {
                    let bytes = encoder.look(index, &info, <[u8]>::to_vec)?;
                    encoder.release(index, false);
                    if info.is_config() { config = bytes } else if !bytes.is_empty() { packets.push(bytes) }
                    if info.is_last() {
                        return Some(true);
                    }
                }
                Given::Ended => return Some(true),
                Given::Nothing => return Some(false),
            }
        }
    };
    let quiet = 8 * 1024 - LONG;
    let pcm: Vec<u8> = sound.iter().copied().chain(std::iter::repeat_n(0.0, quiet)).flat_map(|v| [((v * 32767.0) as i16).to_le_bytes(); 2].concat()).collect();
    let mut rest = pcm.chunks(4096);
    let mut next = rest.next();
    let mut at = 0i64;
    let begun = Instant::now();
    loop {
        let put = encoder.put(Duration::from_millis(5), &mut |room| {
            Ok(next.map(|piece| {
                room[..piece.len()].copy_from_slice(piece);
                (piece.len(), at * 1_000_000 / 48000)
            }))
        });
        if put.ok()? {
            if next.is_none() {
                break;
            }
            at += 1024;
            next = rest.next();
        }
        take(Duration::ZERO)?;
        if begun.elapsed() > SILENT {
            return None;
        }
    }
    while !take(Duration::from_millis(20))? {
        if begun.elapsed() > SILENT {
            return None;
        }
    }
    if config.is_empty() {
        config = encoder.format()?.bytes(c"csd-0")?;
    }
    drop(encoder);

    let format = Format::new(c"audio/mp4a-latm").with(c"sample-rate", 48000).with(c"channel-count", 2).with_bytes(c"csd-0", &config);
    let decoder = Codec::decoder("audio/mp4a-latm")?;
    decoder.begin(&format, None, false).ok()?;
    let mut heard: Vec<i16> = Vec::new();
    let mut packets = packets.iter().enumerate();
    let mut fed_all = false;
    loop {
        if !fed_all {
            let mut last = false;
            decoder
                .put(Duration::from_millis(5), &mut |room| {
                    let next = packets.next();
                    last = next.is_none();
                    Ok(next.map(|(i, p)| {
                        room[..p.len()].copy_from_slice(p);
                        (p.len(), i as i64 * 1024 * 1_000_000 / 48000)
                    }))
                })
                .ok()?;
            fed_all = last;
        }
        match decoder.take(Duration::from_millis(5)).ok()? {
            Given::Piece(index, info) => {
                decoder.look(index, &info, |b| heard.extend(b.chunks_exact(4).map(|f| i16::from_le_bytes([f[0], f[1]]))))?;
                decoder.release(index, false);
                if info.is_last() {
                    break;
                }
            }
            Given::Ended => break,
            Given::Nothing => {}
        }
        if begun.elapsed() > SILENT {
            return None;
        }
    }
    let alike = |late: usize| -> f64 { sound.iter().zip(heard.get(late..).unwrap_or(&[])).map(|(a, &b)| a * f64::from(b)).sum() };
    let best = (0..5000usize).max_by(|&a, &b| alike(a).total_cmp(&alike(b)))?;
    (alike(best) > 0.0).then_some(best as u32)
}

impl SoundWritten {
    fn begin() -> Result<SoundWritten, Error> {
        Ok(SoundWritten { encoder: sound_encoder()?, waiting: Vec::new(), fed: 0, meant: 0, told: false, before: before() })
    }

    fn write(&mut self, pcm: &[u8], first: i64, file: &mut mp4::Writer) -> Result<(), Error> {
        // Silence where it leaves some out; nothing said twice.
        let mut pcm = &pcm[..pcm.len() / 4 * 4];
        if first > self.meant {
            self.waiting.resize(self.waiting.len() + (first - self.meant) as usize * 4, 0);
            self.meant = first;
        } else {
            pcm = &pcm[((self.meant - first) as usize * 4).min(pcm.len())..];
        }
        self.waiting.extend_from_slice(pcm);
        self.meant += pcm.len() as i64 / 4;
        self.pass_on(false, file)
    }

    /// What waits given to the encoder, and what it made of it to the file. `all`: the
    /// part of a packet left over too.
    fn pass_on(&mut self, all: bool, file: &mut mp4::Writer) -> Result<(), Error> {
        let begun = Instant::now();
        let mut from = 0;
        while self.waiting.len() - from >= 4096 || (all && from < self.waiting.len()) {
            let piece = &self.waiting[from..self.waiting.len().min(from + 4096)];
            let time = self.fed * 1_000_000 / 48000;
            let put = self.encoder.put(Duration::from_millis(4), &mut |room| {
                let length = piece.len().min(room.len() / 4 * 4);
                room[..length].copy_from_slice(&piece[..length]);
                Ok(Some((length, time)))
            });
            if put.map_err(|e| format!("Encode audio: {e}"))? {
                self.fed += piece.len() as i64 / 4;
                from += piece.len();
            } else if begun.elapsed() > SILENT {
                return Err("Encode audio: the encoder takes no more".into());
            }
            self.take(Duration::ZERO, file)?;
        }
        self.waiting.drain(..from);
        Ok(())
    }

    fn take(&mut self, wait: Duration, file: &mut mp4::Writer) -> Result<bool, Error> {
        loop {
            let (index, info) = match self.encoder.take(wait).map_err(|e| format!("Encode audio: {e}"))? {
                Given::Piece(index, info) => (index, info),
                Given::Ended => return Ok(true),
                Given::Nothing => return Ok(false),
            };
            let bytes = self.encoder.look(index, &info, <[u8]>::to_vec).ok_or("Encode audio: the encoder gave no bytes")?;
            self.encoder.release(index, false);
            if !self.told {
                let config = if info.is_config() { Some(bytes.clone()) } else { self.encoder.format().and_then(|f| f.bytes(c"csd-0")) };
                file.sound(&config.ok_or("Encode audio: the encoder does not say how it is coded")?, self.before);
                self.told = true;
            }
            if !info.is_config() && !bytes.is_empty() {
                file.packet(&bytes)?;
            }
            if info.is_last() {
                return Ok(true);
            }
        }
    }

    fn finish(mut self, file: &mut mp4::Writer) -> Result<(), Error> {
        if self.meant == 0 {
            return Ok(());
        }
        // Silence after it until the last real sample is out of the encoder.
        let whole = (self.meant + i64::from(self.before) + 2 * mp4::PACKET - 1) / mp4::PACKET * mp4::PACKET;
        self.waiting.resize(self.waiting.len() + (whole - self.meant) as usize * 4, 0);
        self.pass_on(true, file)?;
        let begun = Instant::now();
        while !self.encoder.put(Duration::from_millis(4), &mut |_| Ok(None))? {
            self.take(Duration::ZERO, file)?;
            if begun.elapsed() > SILENT {
                return Err("Finalize MP4: the sound's encoder takes no more".into());
            }
        }
        while !self.take(Duration::from_millis(20), file)? {
            if begun.elapsed() > SILENT {
                return Err("Finalize MP4: the sound's encoder does not come to an end".into());
            }
        }
        file.sound_frames(self.meant);
        Ok(())
    }
}

// ---- Sound ----------------------------------------------------------------------

/// A file's sound at its own rate, stretch by stretch.
pub struct SoundRead {
    parts: Parts,
    /// None: it is not coded at all.
    codec: Option<Codec>,
    rate: f64,
    channels: usize,
    /// How its samples are kept (android.media.AudioFormat's ENCODING_...).
    kept: i64,
    turned: bool,
    /// Where its first sample is in the file's own time, in frames; and its end.
    shift: i64,
    end: Option<i64>,
    /// The time Android gives its first piece, where the file's own tables say the rest.
    zero: Option<i64>,
    first: Option<(i64, Vec<f32>)>,
    room: Vec<u8>,
    fed_all: bool,
    given_all: bool,
}

/// The sound of the file in `path`; None where it has none.
pub fn sound(path: &str) -> Result<Option<SoundRead>, Error> {
    let parts = Parts::open(path).ok_or("Open source media")?;
    let Some((track, mut format)) = parts.track("audio/") else { return Ok(None) };
    parts.choose(track)?;
    let meant = mp4::look(Path::new(path)).and_then(|l| l.sound);
    let kind = format.kind();
    let raw = kind == "audio/raw";
    if meant.is_some() {
        // What comes before and after is cut off here, not by the decoder too.
        format = format.with(c"encoder-delay", 0).with(c"encoder-padding", 0);
    }
    let codec = if raw {
        None
    } else {
        let codec = Codec::decoder(&kind).ok_or_else(|| format!("Inspect audio stream: this device has no decoder for {kind}"))?;
        codec.begin(&format, None, false).map_err(|e| format!("Inspect audio stream: {e}"))?;
        Some(codec)
    };
    let mut read = SoundRead {
        parts,
        codec,
        rate: format.number(c"sample-rate").unwrap_or(0.0),
        channels: format.whole(c"channel-count").and_then(|c| usize::try_from(c).ok()).unwrap_or(0),
        kept: format.whole(c"pcm-encoding").unwrap_or(2),
        turned: format.whole(c"pcm-big-endian") == Some(1),
        shift: 0,
        end: None,
        zero: None,
        first: None,
        room: if raw { vec![0; format.whole(c"max-input-size").unwrap_or(0).clamp(1 << 16, 1 << 24) as usize] } else { Vec::new() },
        fed_all: false,
        given_all: false,
    };
    // The first stretch tells what the decoder makes of it: another rate than the file
    // says, at times.
    let first = read.piece()?;
    if read.rate <= 0.0 || read.channels == 0 {
        return Err("Inspect audio stream".into());
    }
    if let Some(meant) = meant {
        let frames = |ticks: i64| (ticks as f64 * read.rate / 1e7).round() as i64;
        read.shift = frames(meant.wait) - frames(meant.from);
        read.end = meant.length.map(|l| frames(meant.wait) + frames(l));
        read.zero = Some(first.as_ref().map_or(0, |f| f.0));
    }
    read.first = first.map(|(time, sound)| (read.place(time), sound));
    Ok(Some(read))
}

impl SoundRead {
    /// Where a piece is that Android gives this time.
    fn place(&self, time: i64) -> i64 {
        ((time - self.zero.unwrap_or(0)) as f64 * self.rate / 1e6).round() as i64 + self.shift
    }

    /// The next piece as two channels, and its time in microseconds.
    fn piece(&mut self) -> Result<Option<(i64, Vec<f32>)>, Error> {
        let Some(codec) = &self.codec else {
            return Ok(self.parts.next(&mut self.room)?.map(|(length, time)| (time, stereo(&self.room[..length], self.kept, self.turned, self.channels))));
        };
        let begun = Instant::now();
        loop {
            feed(codec, &mut self.parts, &mut self.fed_all)?;
            if self.given_all {
                return Ok(None);
            }
            match codec.take(Duration::from_millis(10))? {
                Given::Piece(index, info) => {
                    self.given_all = info.is_last();
                    let format = codec.format();
                    let told = |name: &CStr| format.as_ref().and_then(|f| f.whole(name));
                    if let Some(rate) = told(c"sample-rate").filter(|&r| r > 0) {
                        self.rate = rate as f64;
                    }
                    if let Some(channels) = told(c"channel-count").filter(|&c| c > 0) {
                        self.channels = channels as usize;
                    }
                    self.kept = told(c"pcm-encoding").unwrap_or(2);
                    let (kept, channels) = (self.kept, self.channels);
                    let sound = codec.look(index, &info, |bytes| stereo(bytes, kept, false, channels));
                    codec.release(index, false);
                    let sound = sound.ok_or("Read audio: the decoder gave no bytes")?;
                    if !sound.is_empty() {
                        return Ok(Some((info.time, sound)));
                    }
                }
                Given::Ended => {
                    self.given_all = true;
                    return Ok(None);
                }
                Given::Nothing if begun.elapsed() > SILENT => return Err("Read audio: the decoder gives none".into()),
                Given::Nothing => {}
            }
        }
    }
}

impl Sounding for SoundRead {
    fn rate(&self) -> f64 {
        self.rate
    }

    fn stretch(&mut self) -> Result<Option<(i64, Vec<f32>)>, Error> {
        let next = match self.first.take() {
            Some(first) => Some(first),
            None => self.piece()?.map(|(time, sound)| (self.place(time), sound)),
        };
        let Some((first, mut sound)) = next else { return Ok(None) };
        if let Some(end) = self.end {
            if first >= end {
                return Ok(None);
            }
            sound.truncate((end - first) as usize * 2);
        }
        Ok(Some((first, sound)))
    }
}

/// Samples however they are kept as two channels of floats: one given to both, six mixed
/// down by their places (left, right, middle, low, and two behind), of others the first two.
fn stereo(bytes: &[u8], kept: i64, turned: bool, channels: usize) -> Vec<f32> {
    let wide = match kept {
        3 => 1,
        21 => 3,
        4 | 22 => 4,
        _ => 2,
    };
    let channels = channels.max(1);
    let sample = |b: &[u8]| -> f32 {
        let mut b = [b.first().copied().unwrap_or(0), b.get(1).copied().unwrap_or(0), b.get(2).copied().unwrap_or(0), b.get(3).copied().unwrap_or(0)];
        if turned {
            b[..wide].reverse();
        }
        match kept {
            3 => (f32::from(b[0]) - 128.0) / 128.0,
            4 => f32::from_le_bytes(b),
            21 => i32::from_le_bytes([0, b[0], b[1], b[2]]) as f32 / 2_147_483_648.0,
            22 => i32::from_le_bytes(b) as f32 / 2_147_483_648.0,
            _ => f32::from(i16::from_le_bytes([b[0], b[1]])) / 32768.0,
        }
    };
    let of = |frame: &[u8], channel: usize| sample(&frame[channel * wide..(channel + 1) * wide]);
    bytes
        .chunks_exact(wide * channels)
        .flat_map(|f| match channels {
            1 => [of(f, 0); 2],
            6 => {
                // As loud as it can be without ever being too loud.
                const SIDE: f32 = std::f32::consts::FRAC_1_SQRT_2;
                let all = 1.0 + 2.0 * SIDE;
                let middle = of(f, 2) * SIDE;
                [(of(f, 0) + middle + of(f, 4) * SIDE) / all, (of(f, 1) + middle + of(f, 5) * SIDE) / all]
            }
            _ => [of(f, 0), of(f, 1)],
        })
        .collect()
}

// ---- What a file is like ------------------------------------------------------

/// How long a file's footage or sound runs (ms), as it says itself; None when Android
/// cannot open it or it does not say.
pub fn media_duration_ms(path: &str) -> Option<i64> {
    let parts = Parts::open(path)?;
    let told = mp4::look(Path::new(path)).map(|l| l.length / 10_000).filter(|&l| l > 0);
    let longest = || parts.tracks().iter().filter_map(|(_, f)| f.whole(c"durationUs")).max().map(|t| t / 1000);
    told.or_else(longest).filter(|&t| t > 0)
}

/// A footage's frames a second; None when Android cannot open it or it does not say.
pub fn video_rate(path: &str) -> Option<f64> {
    let mut parts = Parts::open(path)?;
    let (track, format) = parts.track("video/")?;
    if let Some(pictures) = mp4::look(Path::new(path)).and_then(|l| l.pictures) {
        return Some(pictures.rate).filter(|r| r.is_finite() && *r > 0.0);
    }
    if let Some(rate) = format.number(c"frame-rate").filter(|r| *r > 0.0) {
        return Some(rate);
    }
    // Neither says: by how its first pictures follow each other.
    parts.choose(track).ok()?;
    let mut times = parts.times(240);
    times.sort_unstable();
    let (first, last) = (*times.first()?, *times.last()?);
    (last > first).then(|| {
        let rate = (times.len() - 1) as f64 * 1e6 / (last - first) as f64;
        // Counted in thousandths of a second, as in a WebM file, it is a hair off.
        let whole = rate.round();
        if (rate / whole - 1.0).abs() < 0.0005 { whole } else { rate }
    })
}
