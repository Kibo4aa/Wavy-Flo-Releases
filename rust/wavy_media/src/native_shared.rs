//! What native.rs gives on Windows, everywhere else: footage opened by its kind and its
//! pictures found by their time, a movie begun and written. How a file is read and one is
//! written is the system's (`own`): a Mac's and an iPad's in native_mac.rs, Android's in
//! native_android.rs.
//!
//! What is said of times in native.rs holds here: they are in 100 ns, from where the
//! footage's first picture is.

use std::cell::RefCell;

use crate::animated::{is_animated_image_name, AnimatedImageFootage};
use crate::ffmpeg::FFmpegFootage;
use crate::footage::{FrameSource, Shown};
use crate::own::{self, Footage, Movie, Time};
use crate::sequence::{is_image_sequence_name, ImageSequenceFootage};
pub use crate::own::{media_duration_ms, video_rate};
pub use crate::yuv::rec709_nv12;
use crate::{Error, Picture};

/// NativeMedia: footage read, sound decoded and movies written through the system's own
/// readers and writers.
pub struct Media {
    movie: Option<Movie>,
    video: Option<Footage>,
    video_path: String,
    // The picture last decoded and the one before it, on the reader's clock:
    // a request for either again needs no reading.
    last: Option<Held>,
    earlier: Option<Held>,
    decoding_on_card: bool,
    ffmpeg: Option<FFmpegFootage>,
    animated: Option<AnimatedImageFootage>,
    sequence: Option<ImageSequenceFootage>,
    shrink: u32,
    footage: (u32, u32),
}

/// A picture made, and when it is on screen.
struct Held {
    picture: Picture,
    start: i64,
    end: i64,
    /// The footage has none after it.
    final_one: bool,
}

impl Held {
    fn shows(&self, time: i64) -> bool {
        time >= self.start && time < self.end
    }

    fn give(&self, offset: i64) -> Shown {
        Shown { picture: self.picture.clone(), start: self.start - offset, length: 0i64.max(self.end - self.start) }
    }
}

impl Media {
    pub fn new() -> Result<Media, Error> {
        Ok(Media {
            movie: None,
            video: None,
            video_path: String::new(),
            last: None,
            earlier: None,
            decoding_on_card: false,
            ffmpeg: None,
            animated: None,
            sequence: None,
            shrink: 1,
            footage: (0, 0),
        })
    }

    fn forget_pictures(&mut self) {
        self.last = None;
        self.earlier = None;
    }

    /// videoFrame: the picture on screen in `path` at `time` (100 ns), and
    /// when it starts and how long it stays. A request for a time a little
    /// after the last reads on instead of seeking.
    pub fn video_frame(&mut self, path: &str, time: i64) -> Result<Shown, Error> {
        let time = time.max(0);
        if self.video_path != path {
            self.open_footage(path)?;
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
        match self.movie_frame(time) {
            Ok(shown) => Ok(shown),
            // The system's reader gives up for reasons that are not the
            // file's (the computer slept, its media service began again):
            // opened once more, it reads on.
            Err(_) => {
                self.video_path.clear();
                self.open_footage(path)?;
                self.movie_frame(time)
            }
        }
    }

    /// `path` in place of the footage open before.
    fn open_footage(&mut self, path: &str) -> Result<(), Error> {
        self.video = None;
        self.ffmpeg = None;
        self.animated = None;
        self.sequence = None;
        self.decoding_on_card = false;
        self.forget_pictures();
        self.video_path.clear();
        if is_image_sequence_name(path) {
            // A numbered run of pictures, by its rate.
            let mut footage = ImageSequenceFootage::open(path).ok_or("The pictures of the run cannot be read")?;
            footage.set_shrink(self.shrink);
            self.footage = footage.size();
            self.sequence = Some(footage);
        } else if is_animated_image_name(path) {
            // An animated picture, frame by frame at its own times.
            let mut footage = AnimatedImageFootage::new();
            if !footage.open(path) {
                return Err("The animated picture cannot be read".into());
            }
            footage.set_shrink(self.shrink);
            self.footage = footage.size();
            self.animated = Some(footage);
        } else {
            match Footage::open(path) {
                Ok(footage) => {
                    self.footage = footage.size();
                    self.decoding_on_card = footage.by_hardware();
                    self.video = Some(footage);
                }
                Err(error) => {
                    // No decoder of the system's own for it: FFmpeg's, when there is one.
                    let mut footage = FFmpegFootage::new();
                    if !footage.open(path) {
                        return Err(error);
                    }
                    footage.set_shrink(self.shrink);
                    self.footage = footage.size();
                    self.ffmpeg = Some(footage);
                }
            }
        }
        self.video_path = path.to_string();
        Ok(())
    }

    fn movie_frame(&mut self, time: i64) -> Result<Shown, Error> {
        let footage = self.video.as_mut().ok_or("Open source media")?;
        // On the reader's own clock from here.
        let offset = footage.offset();
        let time = (time + offset).max(footage.first);
        // The same picture again: a slowed or frozen stretch asks for it many times.
        for held in [&self.last, &self.earlier].into_iter().flatten() {
            if held.shows(time) {
                return Ok(held.give(offset));
            }
        }
        // Past the end the last picture stays.
        if let Some(last) = self.last.as_mut().filter(|l| l.final_one && time >= l.end) {
            last.end = time + 1;
            return Ok(last.give(offset));
        }
        // A little ahead of where the reader stands is read on to; seeking
        // goes back to a key frame and decodes forward from there.
        let onward = footage.stands().is_some_and(|start| time >= start && time - start < 20_000_000);
        if !onward {
            footage.seek(time.min(footage.end - 1))?;
            (self.last, self.earlier) = (None, None);
        }
        while let Some((pixels, start, end, final_one)) = self.video.as_mut().and_then(|f| f.next().transpose()).transpose()? {
            // Passed over on the way: not made RGB.
            if end <= time && !final_one {
                continue;
            }
            let picture = self.video.as_ref().ok_or("Open source media")?.picture(&pixels, self.shrink)?;
            let held = Held { picture, start, end: if final_one { end.max(time + 1) } else { end }, final_one };
            let shown = held.give(offset);
            self.earlier = self.last.replace(held);
            return Ok(shown);
        }
        Err("Video ended before requested frame".into())
    }

    /// Whether the last video opened decodes on the media engine.
    pub fn decodes_on_card(&self) -> bool {
        self.decoding_on_card
    }

    /// Pictures made 1/2 or 1/4 the footage's size, for a viewer that shows
    /// it no larger.
    pub fn set_shrink(&mut self, divisor: u32) {
        let divisor = divisor.clamp(1, 4);
        if divisor == self.shrink {
            return;
        }
        self.shrink = divisor;
        // Pictures already made are another size now.
        self.forget_pictures();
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
        Footage::open(path).is_ok() || FFmpegFootage::new().open(path)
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
        let Ok(mut source) = Footage::open(path) else {
            let mut footage = FFmpegFootage::new();
            if !footage.open(path) {
                return Ok(false);
            }
            return footage.read_on(from, picture);
        };
        let offset = source.offset();
        if from > 0 {
            source.seek((from + offset).min(source.end - 1))?;
        }
        while let Some((pixels, start, end, final_one)) = source.next()? {
            // Where the reading could begin only at a key picture before it.
            if end <= from + offset && !final_one {
                continue;
            }
            if !picture(start - offset, &source.picture(&pixels, self.shrink)?) {
                break;
            }
        }
        Ok(true)
    }

    /// decodeAudio: the footage's sound as interleaved stereo 16-bit PCM at
    /// 48 kHz into `pcm`, silence where it starts late. False when it has
    /// no sound.
    pub fn decode_audio(&mut self, path: &str, pcm: &mut dyn std::io::Write, cancel: &dyn Fn() -> bool) -> Result<bool, Error> {
        if is_animated_image_name(path) || is_image_sequence_name(path) {
            return Ok(false); // pictures only
        }
        let Some(sound) = own::sound(path)? else { return Ok(false) };
        decode_sound(sound, pcm, cancel).map(|()| true)
    }

    /// beginMovie: an MP4 at `path`, H.264 High at `bitrate`, tagged Rec. 709,
    /// and AAC sound when `audio`.
    pub fn begin_movie(&mut self, path: &str, w: u32, h: u32, fps: u32, bitrate: u32, audio: bool) -> Result<(), Error> {
        self.begin_movie_keyed(path, w, h, fps, bitrate, audio, 0)
    }

    /// The same with a key picture every `key_every` pictures (0 leaves it to
    /// the encoder), so a player seeks anywhere quickly.
    #[allow(clippy::too_many_arguments)]
    pub fn begin_movie_keyed(&mut self, path: &str, w: u32, h: u32, fps: u32, bitrate: u32, audio: bool, key_every: u32) -> Result<(), Error> {
        self.movie = None;
        self.movie = Some(Movie::begin(path, w, h, fps, bitrate, audio, key_every, false)?);
        Ok(())
    }

    /// The same in H.265 (HEVC Main).
    pub fn begin_hevc_movie(&mut self, path: &str, w: u32, h: u32, fps: u32, bitrate: u32, audio: bool) -> Result<(), Error> {
        self.movie = None;
        self.movie = Some(Movie::begin(path, w, h, fps, bitrate, audio, 0, true)?);
        Ok(())
    }

    /// writeFrame: picture `f` of the movie, BGRA (Qt's RGB32).
    pub fn write_frame(&mut self, bgra: &[u8], width: u32, height: u32, f: i64, fps: i64) -> Result<(), Error> {
        let movie = self.movie.as_mut().ok_or("Create MP4 writer")?;
        let scale = (fps * 1000) as i32;
        movie.picture(bgra, width, height, Time::new(f * 1000, scale), Time::new(1000, scale))
    }

    /// writeFrameAt: a picture from `start` for `length` (100 ns).
    pub fn write_frame_at(&mut self, bgra: &[u8], width: u32, height: u32, start: i64, length: i64) -> Result<(), Error> {
        let movie = self.movie.as_mut().ok_or("Create MP4 writer")?;
        movie.picture(bgra, width, height, Time::from_ticks(start), Time::from_ticks(length.max(1)))
    }

    /// writeAudio: interleaved stereo 16-bit PCM starting at sample
    /// `first_sample` of the movie.
    pub fn write_audio(&mut self, pcm: &[u8], first_sample: i64) -> Result<(), Error> {
        let movie = self.movie.as_mut().ok_or("Create MP4 writer")?;
        if pcm.len() < 4 {
            return Ok(());
        }
        movie.sound(pcm, first_sample)
    }

    pub fn finish_movie(&mut self) -> Result<(), Error> {
        self.movie.take().ok_or("Create MP4 writer")?.finish()
    }
}

/// A file's sound as the system reads it, two channels of it at its own rate.
pub(crate) trait Sounding {
    fn rate(&self) -> f64;
    /// The next stretch it has, with the place of its first frame in the file's time.
    fn stretch(&mut self) -> Result<Option<(i64, Vec<f32>)>, Error>;
}

/// A file's sound from the file's first instant on: silence where it starts late, nothing
/// said twice.
struct Whole<S> {
    sound: S,
    /// Sample frames given so far.
    at: i64,
    begun: bool,
    /// A stretch read and not yet given, with its place.
    held: Option<(i64, Vec<f32>)>,
}

impl<S: Sounding> Whole<S> {
    fn next(&mut self) -> Result<Option<Vec<f32>>, Error> {
        loop {
            let held = match self.held.take() {
                Some(held) => Some(held),
                None => self.sound.stretch()?,
            };
            let Some((first, mut sound)) = held else { return Ok(None) };
            // A file made in whole milliseconds gives each stretch a hair
            // early or late: that is no gap, and filling it would click. Where
            // the sound begins is held to exactly.
            let slack = if self.begun { (self.sound.rate() / 100.0) as i64 } else { 0 };
            if first > self.at + slack {
                let silence = (first - self.at).min(65536);
                self.held = Some((first, sound));
                self.at += silence;
                return Ok(Some(vec![0.0; silence as usize * 2]));
            }
            if first < self.at - slack {
                let twice = ((self.at - first) as usize * 2).min(sound.len());
                sound.drain(..twice);
            }
            if !sound.is_empty() {
                self.begun = true;
                self.at += sound.len() as i64 / 2;
                return Ok(Some(sound));
            }
        }
    }
}

/// `sound` as interleaved stereo 16-bit PCM at 48 kHz into `pcm`.
fn decode_sound(sound: impl Sounding, pcm: &mut dyn std::io::Write, cancel: &dyn Fn() -> bool) -> Result<(), Error> {
    let rate = sound.rate();
    let mut sound = Whole { sound, at: 0, begun: false, held: None };
    // What went wrong, told by whichever of the two ends finds it.
    let failure: RefCell<Option<Error>> = RefCell::new(None);
    let stopped = |why: Error| {
        failure.borrow_mut().get_or_insert(why);
    };
    own::to_48k(
        rate,
        &mut || {
            if cancel() {
                stopped("Canceled".into());
                return None;
            }
            sound.next().unwrap_or_else(|e| {
                stopped(format!("Read audio: {e}"));
                None
            })
        },
        &mut |samples| {
            let bytes: Vec<u8> = samples.iter().flat_map(|s| s.to_le_bytes()).collect();
            let wrote = failure.borrow().is_none() && pcm.write_all(&bytes).map_err(|_| stopped("Cannot write audio cache".into())).is_ok();
            wrote
        },
    )?;
    failure.into_inner().map_or(Ok(()), Err)
}

impl FrameSource for Media {
    fn video_frame(&mut self, path: &str, time: i64) -> Result<Shown, Error> {
        Media::video_frame(self, path, time)
    }
}

#[cfg(test)]
#[path = "native_mac_tests.rs"]
mod tests;
