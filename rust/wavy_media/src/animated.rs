//! An animated picture (GIF, WebP) as footage (image_files.cpp's
//! AnimatedImageFootage): its frames by their own times, played over and
//! over. A frame given no time, or under 20 ms, shows for 100 ms, as
//! browsers do. Frames are kept once decoded, up to a budget; past it they
//! are decoded again from the start when the time goes back.

use std::fs::File;
use std::io::BufReader;
use std::path::Path;

use image::{AnimationDecoder, Frames};

use crate::footage::Shown;
use crate::Picture;

/// Whether a video layer's file is an animated picture, by its name alone.
pub fn is_animated_image_name(path: &str) -> bool {
    let suffix = Path::new(path).extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    suffix == "gif" || suffix == "webp"
}

/// frameDelayMs.
fn frame_delay_ms(delay: u32) -> i64 {
    if delay < 20 {
        100
    } else {
        i64::from(delay)
    }
}

/// The frames of an animated picture, decoded in order.
fn frames_of(path: &str) -> Option<Frames<'static>> {
    let file = BufReader::new(File::open(path).ok()?);
    let suffix = Path::new(path).extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    if suffix == "gif" {
        return Some(image::codecs::gif::GifDecoder::new(file).ok()?.into_frames());
    }
    if suffix == "webp" {
        let decoder = image::codecs::webp::WebPDecoder::new(file).ok()?;
        return decoder.has_animation().then(|| decoder.into_frames());
    }
    None
}

/// qPremultiply, byte by byte: RGBA straight to BGRA premultiplied (Qt's
/// ARGB32_Premultiplied).
pub(crate) fn premultiplied(rgba: &[u8]) -> Vec<u8> {
    let mut out = vec![0u8; rgba.len()];
    for (o, i) in out.chunks_exact_mut(4).zip(rgba.chunks_exact(4)) {
        let a = u32::from(i[3]);
        let p = |c: u8| {
            let v = u32::from(c) * a;
            ((v + (v >> 8) + 0x80) >> 8) as u8
        };
        o[0] = p(i[2]);
        o[1] = p(i[1]);
        o[2] = p(i[0]);
        o[3] = i[3];
    }
    out
}

/// What animatedImageInfo says of a picture: how many frames, one pass
/// through them all (ms), its size. Frames <= 1 for a still one.
pub struct AnimatedInfo {
    pub frames: usize,
    pub duration_ms: i64,
    pub size: (u32, u32),
}

pub fn animated_image_info(path: &str) -> AnimatedInfo {
    let mut info = AnimatedInfo { frames: 0, duration_ms: 0, size: (0, 0) };
    if !is_animated_image_name(path) {
        return info;
    }
    let Some(frames) = frames_of(path) else { return info };
    let mut total = 0;
    for frame in frames {
        let Ok(frame) = frame else { break };
        if info.frames == 0 {
            info.size = frame.buffer().dimensions();
        }
        let (n, d) = frame.delay().numer_denom_ms();
        total += frame_delay_ms(n / d.max(1));
        info.frames += 1;
        if info.frames > 100_000 {
            break;
        }
    }
    info.duration_ms = if info.frames > 1 { total } else { 0 };
    info
}

const BUDGET: usize = 512 * 1024 * 1024;

pub struct AnimatedImageFootage {
    path: String,
    size: (u32, u32),
    shrink: u32,
    starts: Vec<i64>,
    ends: Vec<i64>,
    kept: Vec<Option<Picture>>,
    kept_bytes: usize,
    reader: Option<Frames<'static>>,
    reader_at: usize,
    shrunk: Option<(usize, u32, Picture)>,
}

impl Default for AnimatedImageFootage {
    fn default() -> AnimatedImageFootage {
        AnimatedImageFootage::new()
    }
}

impl AnimatedImageFootage {
    pub fn new() -> AnimatedImageFootage {
        AnimatedImageFootage { path: String::new(), size: (0, 0), shrink: 1, starts: Vec::new(), ends: Vec::new(), kept: Vec::new(), kept_bytes: 0, reader: None, reader_at: 0, shrunk: None }
    }

    fn keep(&mut self, index: usize, picture: &Picture) {
        if index >= self.kept.len() || self.kept[index].is_some() || self.kept_bytes + picture.bytes() > BUDGET {
            return;
        }
        self.kept_bytes += picture.bytes();
        self.kept[index] = Some(picture.clone());
    }

    pub fn open(&mut self, path: &str) -> bool {
        if self.path == path && !self.starts.is_empty() {
            return true;
        }
        *self = AnimatedImageFootage::new();
        self.path = path.to_string();
        if !is_animated_image_name(path) {
            return false;
        }
        let Some(frames) = frames_of(path) else { return false };
        let mut time = 0i64;
        for frame in frames {
            let Ok(frame) = frame else { break };
            let (n, d) = frame.delay().numer_denom_ms();
            let buffer = frame.into_buffer();
            let (w, h) = buffer.dimensions();
            if self.starts.is_empty() {
                self.size = (w, h);
            }
            let picture = Picture::new(w, h, premultiplied(buffer.as_raw()), true);
            let length = frame_delay_ms(n / d.max(1)) * 10_000;
            self.starts.push(time);
            self.ends.push(time + length);
            self.kept.push(None);
            let index = self.kept.len() - 1;
            self.keep(index, &picture);
            time += length;
            if self.starts.len() > 100_000 {
                break;
            }
        }
        if self.starts.len() < 2 {
            *self = AnimatedImageFootage::new();
            return false;
        }
        true
    }

    pub fn size(&self) -> (u32, u32) {
        self.size
    }

    pub fn set_shrink(&mut self, divisor: u32) {
        self.shrink = divisor.clamp(1, 4);
    }

    fn whole(&mut self, index: usize) -> Option<Picture> {
        if let Some(p) = &self.kept[index] {
            return Some(p.clone());
        }
        if self.reader.is_none() || self.reader_at > index {
            self.reader = frames_of(&self.path);
            self.reader_at = 0;
        }
        let mut picture = None;
        while self.reader_at <= index {
            let frame = self.reader.as_mut()?.next()?.ok()?;
            let buffer = frame.into_buffer();
            let (w, h) = buffer.dimensions();
            let p = Picture::new(w, h, premultiplied(buffer.as_raw()), true);
            self.keep(self.reader_at, &p);
            self.reader_at += 1;
            picture = Some(p);
        }
        picture
    }

    fn at(&mut self, index: usize) -> Picture {
        let Some(image) = self.whole(index) else { return Picture::new(0, 0, Vec::new(), true) };
        if self.shrink <= 1 {
            return image;
        }
        if let Some((i, by, p)) = &self.shrunk {
            if *i == index && *by == self.shrink {
                return p.clone();
            }
        }
        let small = crate::footage::resized_picture(&image, 1.max(image.width / self.shrink), 1.max(image.height / self.shrink));
        self.shrunk = Some((index, self.shrink, small.clone()));
        small
    }

    fn index_at(&self, time: i64) -> usize {
        let after = self.starts.partition_point(|&s| s <= time);
        (after as i64 - 1).clamp(0, self.starts.len() as i64 - 1) as usize
    }

    /// The frame on screen at `time`, and when it starts and how long it
    /// lasts. It plays over and over: a time past the end is a later pass.
    pub fn frame(&mut self, time: i64) -> Shown {
        if self.starts.is_empty() {
            return Shown { picture: Picture::new(0, 0, Vec::new(), true), start: 0, length: 0 };
        }
        let pass = *self.ends.last().unwrap_or(&1);
        let at = time.max(0);
        let lap = at / pass * pass;
        let index = self.index_at(at - lap);
        let (start, length) = (lap + self.starts[index], self.ends[index] - self.starts[index]);
        Shown { picture: self.at(index), start, length }
    }

    /// Every frame from `from` on, in order, pass after pass; `picture`
    /// returning false stops.
    pub fn read_on(&mut self, from: i64, picture: &mut dyn FnMut(i64, &Picture) -> bool) -> bool {
        if self.starts.is_empty() {
            return false;
        }
        let pass = *self.ends.last().unwrap_or(&1);
        let at = from.max(0);
        // Round and round until `picture` has seen enough -- or a day of it.
        const DAY: i64 = 24 * 3600 * 10_000_000;
        let mut lap = at / pass * pass;
        while lap < DAY {
            let first = if lap <= at { self.index_at(at - lap) } else { 0 };
            for index in first..self.starts.len() {
                let image = self.at(index);
                if !picture(lap + self.starts[index], &image) {
                    return true;
                }
            }
            lap += pass;
        }
        true
    }
}
