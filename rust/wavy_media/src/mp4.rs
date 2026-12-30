//! MP4 files by our own hand, where the system's own reader and writer of them are not
//! exact: Android's count in whole microseconds, and there 60 pictures a second are not
//! quite 60, nor does a song in one of them begin where it was put.
//!
//! - [`Writer`]: a movie out of what an encoder gives: every picture at its exact time,
//!   the sound from its first real sample to its last (an edit list leaves out what the
//!   encoder puts before and after), Rec. 709 said aloud.
//! - [`look`]: when each picture of a movie is on screen, how long it is, and which part
//!   of its sound is meant, out of its own tables.

use std::fs::File;
use std::io::{BufWriter, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

/// Steps of 100 ns a second.
const TICK: i128 = 10_000_000;

fn boxed(kind: &[u8; 4], inside: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(inside.len() + 8);
    out.extend_from_slice(&(inside.len() as u32 + 8).to_be_bytes());
    out.extend_from_slice(kind);
    out.extend_from_slice(inside);
    out
}

/// Bytes put one after the other, numbers with their highest byte first.
#[derive(Default)]
struct Bytes(Vec<u8>);

impl Bytes {
    fn one(mut self, v: u8) -> Self {
        self.0.push(v);
        self
    }
    fn two(mut self, v: u16) -> Self {
        self.0.extend_from_slice(&v.to_be_bytes());
        self
    }
    fn four(mut self, v: u32) -> Self {
        self.0.extend_from_slice(&v.to_be_bytes());
        self
    }
    fn eight(mut self, v: u64) -> Self {
        self.0.extend_from_slice(&v.to_be_bytes());
        self
    }
    fn all(mut self, v: &[u8]) -> Self {
        self.0.extend_from_slice(v);
        self
    }
    fn none(mut self, count: usize) -> Self {
        self.0.resize(self.0.len() + count, 0);
        self
    }
    /// Four bytes or eight, as the box's version says.
    fn wide(self, long: bool, v: u64) -> Self {
        if long { self.eight(v) } else { self.four(v as u32) }
    }
}

// ---- Written --------------------------------------------------------------------

/// The parts an encoder's bytes are made of (Annex B): each between two start codes.
fn parts(bytes: &[u8]) -> Vec<&[u8]> {
    let mut out = Vec::new();
    let mut from = None;
    let mut i = 0;
    while i + 3 <= bytes.len() {
        if bytes[i] == 0 && bytes[i + 1] == 0 && bytes[i + 2] == 1 {
            if let Some(from) = from {
                out.push(&bytes[from..i]);
            }
            from = Some(i + 3);
            i += 3;
        } else {
            i += 1;
        }
    }
    if let Some(from) = from {
        out.push(&bytes[from..]);
    }
    // A part never ends in a zero: those belong to the next one's start code.
    out.iter().map(|p| &p[..p.iter().rposition(|&b| b != 0).map_or(0, |at| at + 1)]).filter(|p| !p.is_empty()).collect()
}

/// What kind of part it is, by its first byte.
fn kind_of(part: &[u8], hevc: bool) -> u8 {
    if hevc { part[0] >> 1 & 0x3f } else { part[0] & 0x1f }
}

/// Whether a part says how the pictures are coded, or that one begins: told once, before
/// all of them.
fn is_told_once(kind: u8, hevc: bool) -> bool {
    if hevc { (32..=35).contains(&kind) } else { matches!(kind, 7..=9) }
}

struct Sample {
    at: u64,
    size: u32,
    /// In parts of the track's second: when it is on screen, and for how long.
    start: i64,
    length: i64,
    key: bool,
}

/// How the pictures are coded, by the encoder.
struct Pictures {
    hevc: bool,
    size: (u32, u32),
    sets: Vec<Vec<u8>>,
    samples: Vec<Sample>,
}

struct Sound {
    config: Vec<u8>,
    /// What the encoder puts before the first real sample, in frames.
    before: u32,
    /// Frames that are meant.
    frames: i64,
    samples: Vec<Sample>,
}

/// Sample frames in a packet of AAC.
pub const PACKET: i64 = 1024;
const RATE: u32 = 48000;

/// A movie being written. Dropped before it is finished, it leaves no file.
pub struct Writer {
    file: Option<BufWriter<File>>,
    path: PathBuf,
    at: u64,
    /// Parts of a second its pictures' times are counted in.
    scale: u32,
    pictures: Option<Pictures>,
    sound: Option<Sound>,
}

/// The bytes before the pictures and the sound: what kind of file it is, and the head of
/// the one box that holds them, its length told at the end.
const HEAD: usize = 32 + 16;

impl Writer {
    pub fn new(path: &str, scale: u32) -> Result<Writer, String> {
        let file = File::create(path).map_err(|e| format!("Create MP4 writer: {e}"))?;
        let mut writer = Writer { file: Some(BufWriter::with_capacity(1 << 20, file)), path: PathBuf::from(path), at: 0, scale: scale.max(1), pictures: None, sound: None };
        let kinds = boxed(b"ftyp", &Bytes::default().all(b"isom").four(0x200).all(b"isomiso2avc1mp41").0);
        writer.put(&kinds)?;
        writer.put(&Bytes::default().four(1).all(b"mdat").eight(16).0)?;
        debug_assert_eq!(writer.at, HEAD as u64);
        Ok(writer)
    }

    fn put(&mut self, bytes: &[u8]) -> Result<(), String> {
        let file = self.file.as_mut().ok_or("Write MP4: it is finished")?;
        file.write_all(bytes).map_err(|e| format!("Write MP4: {e}"))?;
        self.at += bytes.len() as u64;
        Ok(())
    }

    /// Its pictures' size, and how they are coded, as the encoder tells it (Annex B).
    pub fn pictures(&mut self, hevc: bool, size: (u32, u32), told: &[u8]) -> Result<(), String> {
        let sets: Vec<Vec<u8>> = parts(told).into_iter().filter(|p| is_told_once(kind_of(p, hevc), hevc)).map(<[u8]>::to_vec).collect();
        let wanted: &[u8] = if hevc { &[32, 33, 34] } else { &[7, 8] };
        if !wanted.iter().all(|k| sets.iter().any(|s| kind_of(s, hevc) == *k)) || sets.iter().any(|s| s.len() < 4 && kind_of(s, hevc) == wanted[wanted.len() - 2]) {
            return Err("Write MP4: the encoder does not say how its pictures are coded".into());
        }
        self.pictures = Some(Pictures { hevc, size, sets, samples: Vec::new() });
        Ok(())
    }

    /// Whether it was told how its pictures are coded.
    pub fn has_pictures(&self) -> bool {
        self.pictures.is_some()
    }

    /// A track of AAC at 48 kHz, by the encoder's two bytes or more of what it is;
    /// `before`: the frames it puts before the first real one.
    pub fn sound(&mut self, config: &[u8], before: u32) {
        self.sound = Some(Sound { config: config.to_vec(), before, frames: 0, samples: Vec::new() });
    }

    /// The next picture in the order they are decoded (Annex B), on screen from `start`
    /// for `length`, in parts of the movie's second.
    pub fn picture(&mut self, bytes: &[u8], start: i64, length: i64) -> Result<(), String> {
        let hevc = self.pictures.as_ref().ok_or("Write MP4: it has no pictures")?.hevc;
        let at = self.at;
        let mut key = false;
        for part in parts(bytes) {
            let kind = kind_of(part, hevc);
            // One that refers to no other.
            key |= if hevc { (16..=21).contains(&kind) } else { kind == 5 };
            if !is_told_once(kind, hevc) {
                self.put(&(part.len() as u32).to_be_bytes())?;
                self.put(part)?;
            }
        }
        let size = (self.at - at) as u32;
        if let Some(pictures) = self.pictures.as_mut().filter(|_| size > 0) {
            pictures.samples.push(Sample { at, size, start, length: length.max(1), key });
        }
        Ok(())
    }

    /// The next packet of the sound.
    pub fn packet(&mut self, bytes: &[u8]) -> Result<(), String> {
        let at = self.at;
        self.put(bytes)?;
        let sound = self.sound.as_mut().ok_or("Write MP4: it has no sound")?;
        let start = sound.samples.len() as i64 * PACKET;
        sound.samples.push(Sample { at, size: bytes.len() as u32, start, length: PACKET, key: true });
        Ok(())
    }

    /// How many frames of its sound are meant: none is said of what comes after.
    pub fn sound_frames(&mut self, frames: i64) {
        if let Some(sound) = &mut self.sound {
            sound.frames = frames;
        }
    }

    /// The tables written, and the file closed: from here on it stays.
    pub fn finish(&mut self) -> Result<(), String> {
        if self.pictures.as_ref().is_none_or(|p| p.samples.is_empty()) {
            return Err("Finalize MP4: it has no pictures".into());
        }
        let tables = self.tables();
        let length = self.at - 32;
        self.put(&tables)?;
        let failed = |e: std::io::Error| format!("Finalize MP4: {e}");
        let mut file = self.file.take().ok_or("Finalize MP4: it is finished")?.into_inner().map_err(|e| failed(e.into_error()))?;
        let closed = (|| {
            file.seek(SeekFrom::Start(32 + 8))?;
            file.write_all(&length.to_be_bytes())?;
            file.sync_all()
        })();
        closed.map_err(|e| {
            let _ = std::fs::remove_file(&self.path);
            failed(e)
        })
    }

    fn tables(&self) -> Vec<u8> {
        // The movie's own clock: one both its pictures and its sound fall on, where that
        // is not too fine.
        let (mut a, mut b) = (u64::from(self.scale), u64::from(RATE));
        while b > 0 {
            (a, b) = (b, a % b);
        }
        let both = u64::from(self.scale) / a * u64::from(RATE);
        let clock = if both <= 100_000_000 { both } else { u64::from(self.scale) };
        let on_clock = |parts: i64, scale: u32| ((i128::from(parts) * i128::from(clock) + i128::from(scale / 2)) / i128::from(scale)) as u64;

        let mut tracks = Vec::new();
        let mut whole = 0;
        if let Some(p) = &self.pictures {
            let (first, end) = p.samples.iter().fold((i64::MAX, 0), |(f, e), s| (f.min(s.start), e.max(s.start + s.length)));
            // Pictures that refer to later ones are decoded before they are shown: the
            // clock they are decoded by begins as much earlier as that takes.
            let mut decoded: Vec<i64> = p.samples.iter().map(|s| s.start).collect();
            decoded.sort_unstable();
            let ahead = decoded.iter().zip(&p.samples).map(|(d, s)| d - s.start).max().unwrap_or(0).max(0);
            let mut edits = Vec::new();
            if first > 0 {
                edits.push((on_clock(first, self.scale), -1));
            }
            if first > 0 || ahead > 0 {
                edits.push((on_clock(end - first, self.scale), ahead));
            }
            let lengths = decoded.windows(2).map(|w| w[1] - w[0]).chain(std::iter::once(end - decoded[decoded.len() - 1]));
            let late = (ahead > 0 || decoded.iter().zip(&p.samples).any(|(d, s)| *d != s.start)).then(|| decoded.iter().zip(&p.samples).map(|(d, s)| s.start - d + ahead).collect::<Vec<_>>());
            let table = table(&p.samples, &stsd_pictures(p), lengths, late, self.at);
            whole = whole.max(on_clock(end, self.scale));
            tracks.push(track(1, clock, on_clock(end, self.scale), &edits, self.scale, (end - first) as u64, Some(p.size), &table));
        }
        if let Some(s) = self.sound.as_ref().filter(|s| !s.samples.is_empty() && s.frames > 0) {
            let long = on_clock(s.frames, RATE);
            let mut table = table(&s.samples, &stsd_sound(s), std::iter::repeat_n(PACKET, s.samples.len()), None, self.at);
            // Decoding may begin at any packet if the one before it is decoded too.
            let roll = Bytes::default().one(1).none(3).all(b"roll").four(2).four(1).two(-1i16 as u16);
            table.extend(boxed(b"sgpd", &roll.0));
            table.extend(boxed(b"sbgp", &Bytes::default().none(4).all(b"roll").four(1).four(s.samples.len() as u32).four(1).0));
            whole = whole.max(long);
            tracks.push(track(2, clock, long, &[(long, i64::from(s.before))], RATE, s.samples.len() as u64 * PACKET as u64, None, &table));
        }

        let long = whole > u64::from(u32::MAX);
        let head = Bytes::default().one(u8::from(long)).none(3).wide(long, 0).wide(long, 0).four(clock as u32).wide(long, whole);
        let head = head.four(0x10000).two(0x100).none(10).all(&UPRIGHT).none(24).four(tracks.len() as u32 + 1);
        boxed(b"moov", &[boxed(b"mvhd", &head.0), tracks.concat()].concat())
    }
}

impl Drop for Writer {
    fn drop(&mut self) {
        // Given up half way: nothing left behind.
        if self.file.take().is_some() {
            let _ = std::fs::remove_file(&self.path);
        }
    }
}

/// The matrix that turns nothing.
const UPRIGHT: [u8; 36] = {
    let mut m = [0u8; 36];
    m[1] = 1;
    m[17] = 1;
    m[32] = 0x40;
    m
};

#[allow(clippy::too_many_arguments)]
fn track(id: u32, clock: u64, long: u64, edits: &[(u64, i64)], scale: u32, own: u64, size: Option<(u32, u32)>, table: &[u8]) -> Vec<u8> {
    debug_assert!(clock > 0);
    let wide = long > u64::from(u32::MAX);
    let head = Bytes::default().one(u8::from(wide)).none(2).one(3).wide(wide, 0).wide(wide, 0).four(id).none(4).wide(wide, long);
    let (across, down) = size.unwrap_or((0, 0));
    let head = head.none(12).two(if size.is_some() { 0 } else { 0x100 }).none(2).all(&UPRIGHT).four(across << 16).four(down << 16);
    let mut out = boxed(b"tkhd", &head.0);
    if !edits.is_empty() {
        let mut list = Bytes::default().one(u8::from(wide)).none(3).four(edits.len() as u32);
        for &(length, from) in edits {
            list = list.wide(wide, length);
            list = if wide { list.eight(from as u64) } else { list.four(from as i32 as u32) };
            list = list.two(1).two(0);
        }
        out.extend(boxed(b"edts", &boxed(b"elst", &list.0)));
    }
    let wide = own > u64::from(u32::MAX);
    let media = Bytes::default().one(u8::from(wide)).none(3).wide(wide, 0).wide(wide, 0).four(scale).wide(wide, own).two(0x55c4).none(2);
    let (kind, name): (&[u8; 4], &[u8]) = if size.is_some() { (b"vide", b"Pictures\0") } else { (b"soun", b"Sound\0") };
    let handler = Bytes::default().none(8).all(kind).none(12).all(name);
    let look = if size.is_some() { boxed(b"vmhd", &Bytes::default().none(3).one(1).none(8).0) } else { boxed(b"smhd", &[0; 8]) };
    let here = boxed(b"dinf", &boxed(b"dref", &Bytes::default().none(4).four(1).all(&boxed(b"url ", &[0, 0, 0, 1])).0));
    let inside = [look, here, boxed(b"stbl", table)].concat();
    out.extend(boxed(b"mdia", &[boxed(b"mdhd", &media.0), boxed(b"hdlr", &handler.0), boxed(b"minf", &inside)].concat()));
    boxed(b"trak", &out)
}

/// The same number so many times over, told once.
fn runs(values: impl Iterator<Item = i64>) -> Vec<(u32, i64)> {
    let mut out: Vec<(u32, i64)> = Vec::new();
    for v in values {
        match out.last_mut() {
            Some((count, last)) if *last == v => *count += 1,
            _ => out.push((1, v)),
        }
    }
    out
}

fn table(samples: &[Sample], what: &[u8], lengths: impl Iterator<Item = i64>, late: Option<Vec<i64>>, end: u64) -> Vec<u8> {
    let mut out = boxed(b"stsd", &Bytes::default().none(4).four(1).all(what).0);
    let run = |kind: &[u8; 4], runs: Vec<(u32, i64)>| {
        let mut b = Bytes::default().none(4).four(runs.len() as u32);
        for (count, v) in runs {
            b = b.four(count).four(v as u32);
        }
        boxed(kind, &b.0)
    };
    out.extend(run(b"stts", runs(lengths)));
    if let Some(late) = late {
        out.extend(run(b"ctts", runs(late.into_iter())));
    }
    if samples.iter().any(|s| !s.key) {
        let keys: Vec<u32> = (1u32..).zip(samples).filter(|(_, s)| s.key).map(|(n, _)| n).collect();
        out.extend(boxed(b"stss", &keys.iter().fold(Bytes::default().none(4).four(keys.len() as u32), |b, &k| b.four(k)).0));
    }
    // What lies one after the other in the file is a chunk, up to 64 at a time.
    let mut chunks: Vec<(u64, u32)> = Vec::new();
    let mut next = u64::MAX;
    for s in samples {
        match chunks.last_mut() {
            Some((_, count)) if s.at == next && *count < 64 => *count += 1,
            _ => chunks.push((s.at, 1)),
        }
        next = s.at + u64::from(s.size);
    }
    let mut many = Vec::new();
    for (i, &(_, count)) in (1u32..).zip(&chunks) {
        if many.last().is_none_or(|&(_, last)| last != count) {
            many.push((i, count));
        }
    }
    out.extend(boxed(b"stsc", &many.iter().fold(Bytes::default().none(4).four(many.len() as u32), |b, &(first, count)| b.four(first).four(count).four(1)).0));
    out.extend(boxed(b"stsz", &samples.iter().fold(Bytes::default().none(8).four(samples.len() as u32), |b, s| b.four(s.size)).0));
    let wide = end > u64::from(u32::MAX);
    let places = chunks.iter().fold(Bytes::default().none(4).four(chunks.len() as u32), |b, &(at, _)| b.wide(wide, at));
    out.extend(boxed(if wide { b"co64" } else { b"stco" }, &places.0));
    out
}

fn stsd_pictures(p: &Pictures) -> Vec<u8> {
    let head = Bytes::default().none(6).two(1).none(16).two(p.size.0 as u16).two(p.size.1 as u16).four(0x48_0000).four(0x48_0000).none(4).two(1).none(32).two(0x18).two(0xffff);
    let of = |kind: u8| p.sets.iter().filter(move |s| kind_of(s, p.hevc) == kind);
    let how = if p.hevc {
        // The first bytes of the sequence's own words, what keeps start codes out of them
        // taken out: how it is coded is told again, for a player that looks here alone.
        let mut plain: Vec<u8> = Vec::new();
        let mut zeros = 0;
        for &b in of(33).next().map_or(&[][..], |s| &s[2..]).iter().take(24) {
            if zeros >= 2 && b == 3 {
                zeros = 0;
                continue;
            }
            zeros = if b == 0 { zeros + 1 } else { 0 };
            plain.push(b);
        }
        plain.resize(24, 0);
        // Ten bits a channel is the one other way there is here ("Main 10").
        let deeper = u8::from(plain[1] & 0x1f == 2) * 2;
        let layers = (plain[0] >> 1 & 7) + 1;
        let mut b = Bytes::default().one(1).all(&plain[1..13]).two(0xf000).one(0xfc).one(0xfc | 1).one(0xf8 | deeper).one(0xf8 | deeper).two(0).one(layers << 3 | (plain[0] & 1) << 2 | 3);
        b = b.one(3);
        for kind in [32u8, 33, 34] {
            b = b.one(0x80 | kind).two(of(kind).count() as u16);
            for set in of(kind) {
                b = b.two(set.len() as u16).all(set);
            }
        }
        boxed(b"hvcC", &b.0)
    } else {
        let first = of(7).next().map_or(&[0u8; 4][..], |s| s);
        let mut b = Bytes::default().one(1).all(&first[1..4]).one(0xff).one(0xe0 | of(7).count() as u8);
        for set in of(7) {
            b = b.two(set.len() as u16).all(set);
        }
        b = b.one(of(8).count() as u8);
        for set in of(8) {
            b = b.two(set.len() as u16).all(set);
        }
        // High and what is above it: 4:2:0 of eight bits, said once more.
        if matches!(first[1], 100 | 110 | 122 | 144) {
            b = b.one(0xfd).one(0xf8).one(0xf8).one(0);
        }
        boxed(b"avcC", &b.0)
    };
    // Rec. 709 three times over -- primaries, transfer and matrix -- and not the full range.
    let colour = boxed(b"colr", &Bytes::default().all(b"nclx").two(1).two(1).two(1).one(0).0);
    let square = boxed(b"pasp", &Bytes::default().four(1).four(1).0);
    boxed(if p.hevc { b"hvc1" } else { b"avc1" }, &[head.0, how, colour, square].concat())
}

fn stsd_sound(s: &Sound) -> Vec<u8> {
    let bytes: u64 = s.samples.iter().map(|p| u64::from(p.size)).sum();
    let mean = (bytes * 8 * u64::from(RATE) / (s.samples.len().max(1) as u64 * PACKET as u64)) as u32;
    let most = s.samples.iter().map(|p| p.size).max().unwrap_or(0);
    // A descriptor in another: its kind, its length, and what is in it.
    let told = |kind: u8, inside: Vec<u8>| Bytes::default().one(kind).one(inside.len() as u8).all(&inside).0;
    let config = told(5, s.config.clone());
    let decoder = told(4, Bytes::default().one(0x40).one(0x15).all(&most.to_be_bytes()[1..]).four((most * 8).saturating_mul(RATE / PACKET as u32)).four(mean).all(&config).0);
    let stream = told(3, [vec![0, 2, 0], decoder, told(6, vec![2])].concat());
    let head = Bytes::default().none(6).two(1).none(8).two(2).two(16).none(4).four(RATE << 16);
    boxed(b"mp4a", &[head.0, boxed(b"esds", &[vec![0; 4], stream].concat())].concat())
}

// ---- Looked into ----------------------------------------------------------------

/// What a movie's own tables say.
#[derive(Debug, Default, PartialEq)]
pub struct Looked {
    /// How long it is, in 100 ns.
    pub length: i64,
    pub pictures: Option<Shown>,
    pub sound: Option<Meant>,
}

#[derive(Debug, Default, PartialEq)]
pub struct Shown {
    /// When each picture comes on screen, in 100 ns, in the order they are shown.
    pub starts: Vec<i64>,
    /// When the last one goes.
    pub end: i64,
    /// Pictures a second: exactly, where they are all as long, and on the whole where not.
    pub rate: f64,
}

/// The part of a track's sound that is meant, in 100 ns of what its packets decode to.
#[derive(Debug, Default, PartialEq)]
pub struct Meant {
    /// Silence before it.
    pub wait: i64,
    pub from: i64,
    /// None: to its end.
    pub length: Option<i64>,
}

struct Boxes<'a>(&'a [u8]);

impl<'a> Iterator for Boxes<'a> {
    type Item = ([u8; 4], &'a [u8]);
    fn next(&mut self) -> Option<Self::Item> {
        let b = self.0;
        let kind: [u8; 4] = b.get(4..8)?.try_into().ok()?;
        let (head, long) = match u32::from_be_bytes(b[..4].try_into().ok()?) {
            0 => (8, b.len()),
            1 => (16, usize::try_from(u64::from_be_bytes(b.get(8..16)?.try_into().ok()?)).ok()?),
            n => (8, n as usize),
        };
        let inside = b.get(head..long)?;
        self.0 = &b[long..];
        Some((kind, inside))
    }
}

fn find<'a>(inside: &'a [u8], path: &[&[u8; 4]]) -> Option<&'a [u8]> {
    path.iter().try_fold(inside, |b, kind| Boxes(b).find(|(k, _)| k == *kind).map(|(_, inside)| inside))
}

fn four(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes(b.get(at..at + 4)?.try_into().ok()?))
}

fn wide(b: &[u8], at: usize, long: bool) -> Option<u64> {
    if long { Some(u64::from_be_bytes(b.get(at..at + 8)?.try_into().ok()?)) } else { four(b, at).map(u64::from) }
}

/// A clock and how long something is by it, out of an `mvhd` or `mdhd`.
fn clock(b: &[u8]) -> Option<(u32, u64)> {
    let long = *b.first()? == 1;
    let at = if long { 20 } else { 12 };
    Some((four(b, at)?, wide(b, at + 4, long)?)).filter(|c| c.0 > 0)
}

/// Pairs of a count and a number, out of an `stts` or `ctts`.
fn pairs(b: &[u8]) -> Option<Vec<(u32, u32)>> {
    let count = four(b, 4)? as usize;
    let all = b.get(8..8 + count.checked_mul(8)?)?;
    Some(all.chunks_exact(8).map(|e| (u32::from_be_bytes([e[0], e[1], e[2], e[3]]), u32::from_be_bytes([e[4], e[5], e[6], e[7]]))).collect())
}

/// An edit list that puts one stretch of a track after a wait, as nearly all are: the
/// wait (on the movie's clock), where the stretch begins (on the track's own) and how long
/// it is (on the movie's).
fn edits(trak: &[u8]) -> Option<(u64, i64, Option<u64>)> {
    let Some(b) = find(trak, &[b"edts", b"elst"]) else { return Some((0, 0, None)) };
    let long = *b.first()? == 1;
    let step = if long { 20 } else { 12 };
    let mut wait = 0;
    let mut found = None;
    for i in 0..four(b, 4)? as usize {
        let e = b.get(8 + i * step..8 + (i + 1) * step)?;
        let length = wide(e, 0, long)?;
        let from = if long { wide(e, 8, true)? as i64 } else { i64::from(four(e, 4)? as i32) };
        match (from, &found) {
            (-1, None) => wait += length,
            (0.., None) => found = Some((from, (length > 0).then_some(length))),
            _ => return None,
        }
    }
    let (from, length) = found.unwrap_or((0, None));
    Some((wait, from, length))
}

/// The tables of the movie in `path`; None where it is none of these files, or one cut
/// into fragments, whose tables lie elsewhere.
pub fn look(path: &Path) -> Option<Looked> {
    let mut file = File::open(path).ok()?;
    let size = file.metadata().ok()?.len();
    let mut at = 0u64;
    let moov = loop {
        let mut head = [0u8; 16];
        file.seek(SeekFrom::Start(at)).ok()?;
        file.read_exact(&mut head[..8]).ok()?;
        if at == 0 && ![&b"ftyp"[..], b"moov", b"mdat", b"wide", b"free", b"skip"].contains(&&head[4..8]) {
            return None;
        }
        let long = match u32::from_be_bytes(head[..4].try_into().ok()?) {
            0 => size - at,
            1 => {
                file.read_exact(&mut head[8..]).ok()?;
                u64::from_be_bytes(head[8..].try_into().ok()?)
            }
            n => u64::from(n),
        };
        if long < 8 || long > size - at {
            return None;
        }
        if &head[4..8] == b"moov" {
            // The tables of a day of film are a hundredth of this.
            let mut all = vec![0u8; usize::try_from(long).ok().filter(|&l| l < 1 << 29)?];
            file.seek(SeekFrom::Start(at)).ok()?;
            file.read_exact(&mut all).ok()?;
            break all;
        }
        at += long;
    };
    looked(find(&moov, &[b"moov"])?)
}

fn looked(moov: &[u8]) -> Option<Looked> {
    if find(moov, &[b"mvex"]).is_some() {
        return None;
    }
    let (scale, length) = clock(find(moov, &[b"mvhd"])?)?;
    let ticks = |parts: i128, scale: u32| (parts * TICK).div_euclid(i128::from(scale)) as i64;
    let mut out = Looked { length: ticks(i128::from(length), scale), ..Looked::default() };
    for (_, trak) in Boxes(moov).filter(|(kind, _)| kind == b"trak") {
        let Some(kind) = find(trak, &[b"mdia", b"hdlr"]).and_then(|b| b.get(8..12)) else { continue };
        let Some((own, _)) = find(trak, &[b"mdia", b"mdhd"]).and_then(clock) else { continue };
        let Some((wait, from, stretch)) = edits(trak) else { continue };
        if kind == b"soun" && out.sound.is_none() {
            out.sound = Some(Meant { wait: ticks(i128::from(wait), scale), from: ticks(i128::from(from), own), length: stretch.map(|s| ticks(i128::from(s), scale)) });
        } else if kind == b"vide" && out.pictures.is_none() {
            out.pictures = shown(trak, own, (wait, scale), from, stretch.map(|s| (s * u64::from(own)).div_ceil(u64::from(scale)) as i64));
        }
    }
    Some(out)
}

/// When a track's pictures are on screen: `wait` (so many parts of a second cut so fine)
/// before the first, `from` cut off them.
fn shown(trak: &[u8], scale: u32, wait: (u64, u32), from: i64, stretch: Option<i64>) -> Option<Shown> {
    let stbl = find(trak, &[b"mdia", b"minf", b"stbl"])?;
    let count = four(find(stbl, &[b"stsz"])?, 8)? as usize;
    let lengths = pairs(find(stbl, &[b"stts"])?)?;
    if count == 0 || lengths.iter().map(|p| p.0 as usize).sum::<usize>() < count || count > 1 << 24 {
        return None;
    }
    let mut times: Vec<i64> = Vec::with_capacity(count);
    let mut now = 0i64;
    for &(many, length) in &lengths {
        for _ in 0..many.min((count - times.len()) as u32) {
            times.push(now);
            now += i64::from(length);
        }
    }
    let mut end = now;
    if let Some(late) = find(stbl, &[b"ctts"]).and_then(pairs) {
        let late = late.iter().flat_map(|&(many, late)| std::iter::repeat_n(i64::from(late as i32), many as usize));
        for (t, late) in times.iter_mut().zip(late) {
            *t += late;
        }
        let last = lengths.last().map_or(0, |l| i64::from(l.1));
        times.sort_unstable();
        end = times[times.len() - 1] + last;
    }
    // Begun before the edit does, a picture is on screen from there; gone before, never.
    let first = times.partition_point(|&t| t <= from).saturating_sub(1);
    times.drain(..first);
    let end = stretch.map_or(end, |s| end.min(from + s));
    times.truncate(times.partition_point(|&t| t < end).max(1));
    let steady = times.windows(2).skip(1).map(|w| w[1] - w[0]).min();
    let mean = times.len() as f64 * f64::from(scale) / (end - times[0].max(from)).max(1) as f64;
    let rate = steady.map(|s| f64::from(scale) / s.max(1) as f64).filter(|r| (r / mean - 1.0).abs() < 0.001).unwrap_or(mean);
    let ticks = |t: i64| {
        let parts = i128::from(t.max(from) - from) * i128::from(wait.1) + i128::from(wait.0) * i128::from(scale);
        (parts * TICK).div_euclid(i128::from(scale) * i128::from(wait.1)) as i64
    };
    Some(Shown { starts: times.iter().map(|&t| ticks(t)).collect(), end: ticks(end), rate })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A movie of made-up bytes: what matters here is where they are said to be.
    fn made(name: &str, scale: u32, order: &[(i64, bool)], sound: Option<(u32, i64)>) -> (PathBuf, Looked) {
        let path = std::env::temp_dir().join(format!("wavy-mp4-{name}-{}.mp4", std::process::id()));
        let mut w = Writer::new(&path.to_string_lossy(), scale).unwrap();
        w.pictures(false, (64, 32), &[0, 0, 0, 1, 0x67, 100, 0, 30, 9, 0, 0, 0, 1, 0x68, 5, 6]).unwrap();
        if let Some((before, frames)) = sound {
            w.sound(&[0x11, 0x90], before);
            for i in 0..(frames + i64::from(before) + PACKET - 1) / PACKET {
                w.packet(&[i as u8; 7]).unwrap();
            }
            w.sound_frames(frames);
        }
        for &(at, key) in order {
            w.picture(&[0, 0, 0, 1, 9, 0x10, 0, 0, 1, if key { 0x65 } else { 0x41 }, at as u8, 1, 0, 0], at * 1000, 1000).unwrap();
        }
        w.finish().unwrap();
        drop(w);
        let looked = look(&path).expect("tables");
        (path, looked)
    }

    #[test]
    fn times_come_back_as_they_were_written() {
        for (name, scale, count) in [("24", 24_000u32, 40i64), ("60", 60_000, 200), ("23", 23_976, 5), ("odd", 7_000_000, 12)] {
            let order: Vec<(i64, bool)> = (0..count).map(|i| (i, i % 8 == 0)).collect();
            let (path, l) = made(name, scale, &order, Some((2048, 100_000)));
            let p = l.pictures.unwrap();
            let at = |f: i64| ((f as i128 * 1000 * TICK) / i128::from(scale)) as i64;
            assert_eq!(p.starts, (0..count).map(at).collect::<Vec<_>>(), "{name}");
            assert_eq!(p.end, at(count));
            assert_eq!(p.rate, f64::from(scale) / 1000.0);
            assert_eq!(l.length, at(count).max((100_000 * TICK / 48000) as i64), "{name}: as long as the longer of the two");
            let sound = l.sound.unwrap();
            assert_eq!((sound.wait, sound.from), (0, (2048 * TICK / 48000) as i64));
            let frames = (sound.length.unwrap() as i128 * 48000 + TICK / 2) / TICK;
            assert_eq!(frames, 100_000, "to the sample");
            std::fs::remove_file(path).unwrap();
        }
    }

    #[test]
    fn pictures_decoded_out_of_their_order_are_shown_in_it() {
        // 0 3 1 2 6 4 5, as they are decoded, and a wait before the first.
        let order: Vec<(i64, bool)> = [2, 5, 3, 4, 8, 6, 7].map(|i| (i, i == 2)).to_vec();
        let (path, l) = made("order", 30_000, &order, None);
        let p = l.pictures.unwrap();
        assert_eq!(p.starts, (2..9).map(|f| f * 10_000_000 / 30).collect::<Vec<_>>());
        assert_eq!((p.end, l.length, l.sound), (3_000_000, 3_000_000, None));
        assert!((p.rate - 30.0).abs() < 1e-9);
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn what_an_encoder_gives_is_taken_apart() {
        assert_eq!(parts(&[0, 0, 0, 1, 7, 8, 0, 0, 1, 9, 0, 0, 3, 1, 0, 0, 0, 0, 1, 5]), [&[7u8, 8][..], &[9, 0, 0, 3, 1], &[5]]);
        assert!(parts(&[1, 2, 3]).is_empty() && parts(&[]).is_empty());
        let path = std::env::temp_dir().join(format!("wavy-mp4-gone-{}.mp4", std::process::id()));
        let mut w = Writer::new(&path.to_string_lossy(), 30_000).unwrap();
        assert!(w.pictures(false, (64, 32), &[0, 0, 1, 0x67, 1, 2, 3]).is_err(), "one of the two is not said");
        assert!(w.finish().is_err(), "no pictures");
        drop(w);
        assert!(!path.exists() && look(&path).is_none(), "nothing left behind");
    }
}
