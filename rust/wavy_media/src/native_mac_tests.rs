//! Movies of known pictures and known tones written and read back. Every
//! file is made here, and nothing is played.

use super::*;
use std::path::{Path, PathBuf};

/// A folder of its own for each test, gone after it.
struct Folder(PathBuf);

impl Folder {
    fn new(name: &str) -> Folder {
        #[cfg(target_os = "android")]
        crate::android_media::answered();
        let folder = std::env::temp_dir().join(format!("wavy-mac-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();
        Folder(folder)
    }

    fn file(&self, name: &str) -> String {
        self.0.join(name).to_string_lossy().into_owned()
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Red, green, blue: what the lower half of every picture holds, side by side.
const PATCHES: [[u8; 3]; 6] = [[200, 40, 30], [30, 160, 60], [40, 70, 210], [240, 240, 240], [16, 16, 16], [220, 180, 40]];

/// A picture that says which it is: ten blocks along the top half, white
/// where `number` has a 1, and patches of colour under them.
fn numbered(w: u32, h: u32, number: u32) -> Vec<u8> {
    let mut bgra = vec![255u8; (w * h * 4) as usize];
    for y in 0..h {
        for x in 0..w {
            let rgb = if y < h / 2 { [if number & (1 << (x * 10 / w)) != 0 { 235u8 } else { 20 }; 3] } else { PATCHES[(x * 6 / w) as usize] };
            let at = ((y * w + x) * 4) as usize;
            bgra[at..at + 3].copy_from_slice(&[rgb[2], rgb[1], rgb[0]]);
        }
    }
    bgra
}

/// The mean colour of a part of a picture, in tenths and a block to a part.
fn mean(p: &Picture, block: u32, blocks: u32, lower: bool) -> [f64; 3] {
    let (from, to) = (p.width * (block * 10 + 3) / (blocks * 10), p.width * (block * 10 + 7) / (blocks * 10));
    let (top, bottom) = if lower { (p.height * 6 / 10, p.height * 9 / 10) } else { (p.height / 10, p.height * 4 / 10) };
    let (mut sum, mut count) = ([0u64; 3], 0u64);
    for y in top..bottom.max(top + 1) {
        for x in from..to.max(from + 1) {
            let at = ((y * p.width + x) * 4) as usize;
            for (s, &v) in sum.iter_mut().zip(&p.data[at..at + 3]) {
                *s += u64::from(v);
            }
            count += 1;
        }
    }
    let mean = sum.map(|s| s as f64 / count as f64);
    [mean[2], mean[1], mean[0]]
}

fn number_in(p: &Picture) -> u32 {
    (0..10).filter(|&bit| mean(p, bit, 10, false)[1] > 128.0).map(|bit| 1 << bit).sum()
}

/// How far the patches of colour are from what they were, at most.
fn colours_off(p: &Picture) -> f64 {
    (0..6).flat_map(|i| mean(p, i, 6, true).into_iter().zip(PATCHES[i as usize]).map(|(got, was)| (got - f64::from(was)).abs())).fold(0.0, f64::max)
}

/// A tone in both channels, the right one half as loud, from sample `first`.
fn tone(hz: f64, first: i64, count: usize) -> Vec<u8> {
    (0..count as i64)
        .flat_map(|i| {
            let v = (std::f64::consts::TAU * hz * (first + i) as f64 / 48000.0).sin() * 12000.0;
            [(v as i16).to_le_bytes(), ((v / 2.0) as i16).to_le_bytes()].concat()
        })
        .collect()
}

fn samples(bytes: &[u8]) -> Vec<i16> {
    bytes.chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]])).collect()
}

/// How loud `hz` is in a channel over a stretch of sound, and by how many
/// samples a sine that began at the sound's start is late there.
fn hears(pcm: &[i16], channel: usize, hz: f64, from: usize, count: usize) -> (f64, f64) {
    let (mut s, mut c) = (0.0, 0.0);
    for i in from..from + count {
        let (sin, cos) = (std::f64::consts::TAU * hz * i as f64 / 48000.0).sin_cos();
        let v = f64::from(pcm[i * 2 + channel]);
        s += v * sin;
        c += v * cos;
    }
    let scale = 2.0 / count as f64;
    ((s * s + c * c).sqrt() * scale, -c.atan2(s) / std::f64::consts::TAU * 48000.0 / hz)
}

/// The first sample louder than a whisper.
fn begins(pcm: &[i16]) -> usize {
    pcm.chunks_exact(2).position(|f| f[0].unsigned_abs() > 600).unwrap_or(usize::MAX)
}

fn sound_of(path: &str) -> (bool, Vec<i16>) {
    let mut bytes = Vec::new();
    let has = Media::new().unwrap().decode_audio(path, &mut bytes, &|| false).unwrap();
    (has, samples(&bytes))
}

/// The contents of every box of this kind in an MP4, wherever it is.
fn boxes(data: &[u8], kind: &[u8; 4], out: &mut Vec<Vec<u8>>) {
    let mut at = 0;
    while at + 8 <= data.len() {
        let mut size = u32::from_be_bytes(data[at..at + 4].try_into().unwrap()) as usize;
        let name: [u8; 4] = data[at + 4..at + 8].try_into().unwrap();
        let mut head = 8;
        if size == 1 && at + 16 <= data.len() {
            size = u64::from_be_bytes(data[at + 8..at + 16].try_into().unwrap()) as usize;
            head = 16;
        }
        if size < head || at + size > data.len() {
            return;
        }
        let inside = &data[at + head..at + size];
        if &name == kind {
            out.push(inside.to_vec());
        }
        match &name {
            b"moov" | b"trak" | b"mdia" | b"minf" | b"stbl" | b"edts" => boxes(inside, kind, out),
            // Its version and count first; then each entry, a picture's with 78
            // bytes of its own before its boxes.
            b"stsd" if inside.len() > 8 => boxes(&inside[8..], kind, out),
            b"avc1" | b"hvc1" if inside.len() > 78 => boxes(&inside[78..], kind, out),
            b"mp4a" if inside.len() > 28 => boxes(&inside[28..], kind, out),
            _ => {}
        }
        at += size;
    }
}

fn boxes_of(path: &str, kind: &[u8; 4]) -> Vec<Vec<u8>> {
    let mut out = Vec::new();
    boxes(&std::fs::read(path).unwrap(), kind, &mut out);
    out
}

fn number(bytes: &[u8], at: usize) -> u32 {
    u32::from_be_bytes(bytes[at..at + 4].try_into().unwrap())
}

const TICK: i64 = 10_000_000;

/// A movie of 90 pictures that say which they are, and a tone with them.
const WHOLE: (u32, u32, i64, i64) = (1280, 720, 60, 90);

#[test]
fn a_movie_comes_back_picture_for_picture_and_in_tune() {
    let folder = Folder::new("whole");
    let path = folder.file("movie.mp4");
    // Written over: what was there before does not matter.
    std::fs::write(&path, b"not a movie").unwrap();
    write_whole(&path);
    whole_comes_back(&path);
}

/// For a movie written on one system and read on another, both named by WAVY_MOVIE.
#[test]
#[ignore = "leaves a movie"]
fn a_movie_is_left() {
    let _ = Folder::new("left");
    write_whole(&std::env::var("WAVY_MOVIE").expect("WAVY_MOVIE"));
}

#[test]
#[ignore = "reads the movie another system left"]
fn a_movie_left_comes_back() {
    let _ = Folder::new("found");
    whole_comes_back(&std::env::var("WAVY_MOVIE").expect("WAVY_MOVIE"));
}

fn write_whole(path: &str) {
    let (w, h, fps, count) = WHOLE;
    let mut media = Media::new().unwrap();
    media.begin_movie(path, w, h, fps as u32, 12_000_000, true).unwrap();
    for f in 0..count {
        media.write_frame(&numbered(w, h, f as u32 + 1), w, h, f, fps).unwrap();
        media.write_audio(&tone(440.0, f * 800, 800), f * 800).unwrap();
    }
    media.finish_movie().unwrap();
}

fn whole_comes_back(path: &str) {
    let (w, h, fps, count) = WHOLE;
    assert_eq!(media_duration_ms(path), Some(1500));
    assert_eq!(video_rate(path), Some(60.0));
    let mut reader = Media::new().unwrap();
    assert!(reader.opens_video(path));
    for f in 0..count {
        let shown = reader.video_frame(path, (f as f64 * TICK as f64 / fps as f64).round() as i64).unwrap();
        assert_eq!((shown.picture.width, shown.picture.height, shown.picture.alpha), (w, h, false));
        assert_eq!(number_in(&shown.picture), f as u32 + 1, "picture {f}");
        assert_eq!((shown.start, shown.start + shown.length), (f * TICK / fps, (f + 1) * TICK / fps), "picture {f}");
        let off = colours_off(&shown.picture);
        assert!(off <= 4.0, "picture {f}: colours {off} off");
    }
    assert!((reader.decodes_on_card() || cfg!(target_os = "android")) && !reader.decodes_through_ffmpeg());
    assert_eq!(reader.footage_size(), (w, h));
    // Past its end, the last picture stays.
    let past = reader.video_frame(path, 5 * TICK).unwrap();
    assert_eq!(number_in(&past.picture), count as u32);
    assert!(past.start + past.length > 5 * TICK);

    let (has, pcm) = sound_of(path);
    assert!(has);
    assert_eq!(pcm.len() / 2, 72000, "as long as the movie, to the sample");
    for (channel, loud) in [(0, 12000.0), (1, 6000.0)] {
        let (heard, late) = hears(&pcm, channel, 440.0, 4800, 60000);
        assert!((heard / loud - 1.0).abs() < 0.03, "channel {channel}: {heard}");
        assert!(late.abs() < 0.5, "channel {channel}: {late} samples late");
    }
    // There from the first instant to the last.
    assert!(begins(&pcm) < 100, "{}", begins(&pcm));
    assert!(hears(&pcm, 0, 440.0, 72000 - 2400, 2400).0 > 11000.0);
}

/// The sound of a movie is written at 320 kbit/s, and what is asked of it is
/// what it takes: noise, which no encoder makes small, comes to that much.
#[test]
fn a_movies_sound_has_all_the_room_the_encoder_gives_it() {
    let folder = Folder::new("room");
    let path = folder.file("noise.mp4");
    let mut media = Media::new().unwrap();
    media.begin_movie(&path, 320, 192, 30, 1_000_000, true).unwrap();
    let mut seed = 7u32;
    for f in 0..240i64 {
        media.write_frame(&numbered(320, 192, 1), 320, 192, f, 30).unwrap();
        let noise: Vec<i16> = (0..3200)
            .map(|_| {
                seed ^= seed << 13;
                seed ^= seed >> 17;
                seed ^= seed << 5;
                (seed >> 18) as i16 - 8192
            })
            .collect();
        media.write_audio(&noise.iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<u8>>(), f * 1600).unwrap();
    }
    media.finish_movie().unwrap();
    // The bytes of each packet of the one track that is sound: `stsz` holds a
    // size for every sample when they are not all the same.
    let sizes = boxes_of(&path, b"stsz");
    let sound = boxes_of(&path, b"trak").iter().position(|t| {
        let mut found = Vec::new();
        boxes(t, b"mp4a", &mut found);
        !found.is_empty()
    });
    let table = &sizes[sound.expect("a track of sound")];
    let bytes: u64 = (0..number(table, 8) as usize).map(|i| u64::from(if number(table, 4) > 0 { number(table, 4) } else { number(table, 12 + i * 4) })).sum();
    let rate = bytes as f64 * 8.0 / (240.0 / 30.0);
    assert!((290_000.0..335_000.0).contains(&rate), "{rate} bits a second");
}

#[test]
fn it_says_it_is_rec_709_and_how_it_is_coded() {
    let folder = Folder::new("tags");
    for (name, hevc) in [("h264.mp4", false), ("hevc.mp4", true)] {
        let path = folder.file(name);
        let mut media = Media::new().unwrap();
        // Lower than 720: a player that guesses would take Rec. 601.
        if hevc {
            media.begin_hevc_movie(&path, 640, 360, 30, 4_000_000, false).unwrap();
        } else {
            media.begin_movie(&path, 640, 360, 30, 4_000_000, false).unwrap();
        }
        for f in 0..20 {
            media.write_frame(&numbered(640, 360, f as u32), 640, 360, f, 30).unwrap();
        }
        media.finish_movie().unwrap();
        // colr: "nclx", then primaries, transfer and matrix, all 1 (Rec. 709),
        // and not the full range.
        let colour = boxes_of(&path, b"colr");
        assert_eq!(colour.len(), 1, "{name}");
        assert_eq!((&colour[0][..4], &colour[0][4..10], colour[0].get(10).map(|b| b & 0x80)), (&b"nclx"[..], &[0u8, 1, 0, 1, 0, 1][..], Some(0)), "{name}: {:?}", colour[0]);
        if hevc {
            assert_eq!(boxes_of(&path, b"hvcC").len(), 1);
        } else {
            // avcC: version 1, then the profile: High, or Main where the processor encodes.
            let profile = boxes_of(&path, b"avcC")[0][1];
            assert!(profile == 100 || (cfg!(target_os = "android") && profile == 77), "{profile}");
        }
        #[cfg(target_vendor = "apple")]
        {
            use crate::apple::{Asset, Kind, Matrix};
            let coded = Asset::open(&path).unwrap().track(Kind::Picture).unwrap().coded().unwrap();
            assert_eq!((coded.matrix, coded.full_range, coded.shown), (Some(Matrix::Rec709), false, (0, 0, 640, 360)));
        }
        let mut reader = Media::new().unwrap();
        for f in [0i64, 7, 19] {
            let shown = reader.video_frame(&path, f * TICK / 30 + 1).unwrap();
            assert_eq!(number_in(&shown.picture), f as u32, "{name}");
            assert!(colours_off(&shown.picture) <= 5.0, "{name}: {}", colours_off(&shown.picture));
        }
    }
}

#[test]
fn every_rate_has_its_exact_length() {
    let folder = Folder::new("rates");
    for (fps, count) in [(1i64, 3i64), (12, 13), (24, 25), (25, 26), (30, 31), (50, 51), (60, 61), (90, 91), (120, 121), (144, 145)] {
        let path = folder.file(&format!("{fps}.mp4"));
        let mut media = Media::new().unwrap();
        media.begin_movie(&path, 320, 180, fps as u32, 3_000_000, false).unwrap();
        for f in 0..count {
            media.write_frame(&numbered(320, 180, f as u32), 320, 180, f, fps).unwrap();
        }
        media.finish_movie().unwrap();
        assert_eq!(video_rate(&path), Some(fps as f64));
        assert_eq!(media_duration_ms(&path), Some(count * 1000 / fps), "{count} pictures at {fps}");
        let mut seen = Vec::new();
        assert!(Media::new().unwrap().read_video(&path, 0, &mut |at, picture| { seen.push((at, number_in(picture))); true }).unwrap());
        assert_eq!(seen, (0..count).map(|f| (f * TICK / fps, f as u32)).collect::<Vec<_>>(), "at {fps}");
    }
}

#[test]
fn any_size() {
    let folder = Folder::new("sizes");
    // Odd ones lose their last column and row; small, tall and large ones.
    for (w, h) in [(641u32, 361u32), (639, 480), (1080, 1920), (202, 98), (64, 64), (3840, 2160)] {
        let path = folder.file(&format!("{w}x{h}.mp4"));
        let mut media = Media::new().unwrap();
        let begun = media.begin_movie(&path, w, h, 30, 8_000_000, false);
        if cfg!(target_os = "android") && w > 2048 && begun.is_err() {
            continue; // the emulator's encoder is the processor's, which goes no further
        }
        begun.unwrap_or_else(|e| panic!("{w}x{h}: {e}"));
        for f in 0..5 {
            media.write_frame(&numbered(w, h, 5 + f as u32), w, h, f, 30).unwrap();
        }
        // Another size than the movie's is refused, not written askew.
        assert!(media.write_frame(&numbered(w + 2, h, 1), w + 2, h, 5, 30).is_err());
        media.finish_movie().unwrap();
        let mut reader = Media::new().unwrap();
        let shown = reader.video_frame(&path, 4 * TICK / 30 + 10).unwrap();
        assert_eq!((shown.picture.width, shown.picture.height, reader.footage_size()), (w & !1, h & !1, (w & !1, h & !1)));
        assert_eq!(number_in(&shown.picture), 9, "{w}x{h}");
        if h > 90 {
            assert!(colours_off(&shown.picture) <= 6.0, "{w}x{h}: {}", colours_off(&shown.picture));
        }
        for shrink in [2u32, 4] {
            reader.set_shrink(shrink);
            let small = reader.video_frame(&path, 4 * TICK / 30 + 10).unwrap().picture;
            assert_eq!((small.width, small.height), (2.max(((w & !1) / shrink) & !1), 2.max(((h & !1) / shrink) & !1)));
            assert_eq!(number_in(&small), 9, "{w}x{h} at 1/{shrink}");
        }
    }
}

/// Sound shorter than the pictures, longer, late in coming, not there at all:
/// the file waits for neither.
#[test]
fn sound_and_pictures_of_other_lengths() {
    let folder = Folder::new("lengths");
    let (w, h) = (320u32, 180u32);
    // Pictures at 30 a second; how much sound with each, and how much of it
    // only once all of them are written.
    for (name, along, after) in [("shorter", 30i64, 0i64), ("longer", 240, 240), ("late", 0, 240), ("none", 0, 0)] {
        let path = folder.file(&format!("{name}.mp4"));
        let mut media = Media::new().unwrap();
        media.begin_movie(&path, w, h, 30, 2_000_000, true).unwrap();
        for f in 0..240 {
            media.write_frame(&numbered(w, h, f as u32), w, h, f, 30).unwrap();
            if f < along {
                media.write_audio(&tone(1000.0, f * 1600, 1600), f * 1600).unwrap();
            }
        }
        for f in along..along + after {
            media.write_audio(&tone(1000.0, f * 1600, 1600), f * 1600).unwrap();
        }
        media.finish_movie().unwrap_or_else(|e| panic!("{name}: {e}"));
        let sound = (along + after) * 1600;
        assert_eq!(media_duration_ms(&path), Some(8000.max(sound / 48)), "{name}");
        let mut pictures = 0;
        assert!(Media::new().unwrap().read_video(&path, 0, &mut |_, p| { assert_eq!(number_in(p), pictures); pictures += 1; true }).unwrap());
        assert_eq!(pictures, 240, "{name}");
        let mut bytes = Vec::new();
        let has = Media::new().unwrap().decode_audio(&path, &mut bytes, &|| false);
        if sound > 0 {
            assert_eq!(has, Ok(true), "{name}");
            let pcm = samples(&bytes);
            assert_eq!(pcm.len() as i64 / 2, sound, "{name}");
            assert!(hears(&pcm, 0, 1000.0, 2400, 40000).0 > 11600.0, "{name}");
        } else {
            assert!(bytes.is_empty(), "{name}: {has:?}, {} bytes", bytes.len());
        }
    }
    // And a movie asked for without sound takes none.
    let path = folder.file("silent.mp4");
    let mut media = Media::new().unwrap();
    media.begin_movie(&path, w, h, 30, 2_000_000, false).unwrap();
    media.write_frame(&numbered(w, h, 1), w, h, 0, 30).unwrap();
    media.write_audio(&tone(1000.0, 0, 1600), 0).unwrap();
    media.finish_movie().unwrap();
    assert!(!sound_of(&path).0);
    assert_eq!(media_duration_ms(&path), Some(33));
}

/// Stripes that move, with a little grain: what an encoder is made for.
fn stripes(w: u32, h: u32, f: i64) -> Vec<u8> {
    let mut bgra = vec![255u8; (w * h * 4) as usize];
    let mut state = f as u32 * 7919 + 1;
    for y in 0..h {
        for x in 0..w {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let grain = (state >> 28) as u8;
            let v = (((i64::from(x) + f * 7 + i64::from(y) / 3) / 40 % 2) * 120 + 60) as u8;
            let at = ((y * w + x) * 4) as usize;
            bgra[at..at + 3].copy_from_slice(&[v + grain, v / 2 + grain, 200 - v / 2 + grain]);
        }
    }
    bgra
}

/// The bitrate is the movie's on the whole, not a cap: a short clip's first
/// key picture may take more than its share.
#[test]
fn the_bitrate_asked_for() {
    let folder = Folder::new("bitrate");
    let (w, h, fps, count) = (640u32, 360u32, 30i64, 300i64);
    let pictures: Vec<Vec<u8>> = (0..30).map(|f| stripes(w, h, f)).collect();
    for (wanted, hevc) in [(2_000_000u32, false), (8_000_000, false), (4_000_000, true)] {
        let path = folder.file(&format!("{wanted}-{hevc}.mp4"));
        let mut media = Media::new().unwrap();
        if hevc {
            media.begin_hevc_movie(&path, w, h, fps as u32, wanted, false).unwrap();
        } else {
            media.begin_movie(&path, w, h, fps as u32, wanted, false).unwrap();
        }
        for f in 0..count {
            media.write_frame(&pictures[(f % 30) as usize], w, h, f, fps).unwrap();
        }
        media.finish_movie().unwrap();
        let bits = std::fs::metadata(&path).unwrap().len() as f64 * 8.0 / (count as f64 / fps as f64);
        assert!((bits / f64::from(wanted) - 1.0).abs() < 0.15, "asked for {wanted}, came to {bits:.0} (hevc {hevc})");
    }
}

/// Encode and decode speed at 1080p.
#[test]
#[ignore = "a measurement"]
fn speed_at_1080p() {
    let folder = Folder::new("speed");
    let (w, h, fps, count) = (1920u32, 1080u32, 60i64, 600i64);
    let pictures: Vec<Vec<u8>> = (0..60).map(|f| stripes(w, h, f)).collect();
    for hevc in [false, true] {
        let path = folder.file(&format!("speed-{hevc}.mp4"));
        let mut media = Media::new().unwrap();
        if hevc {
            media.begin_hevc_movie(&path, w, h, fps as u32, 20_000_000, false).unwrap();
        } else {
            media.begin_movie(&path, w, h, fps as u32, 20_000_000, false).unwrap();
        }
        let started = std::time::Instant::now();
        for f in 0..count {
            media.write_frame(&pictures[(f % 60) as usize], w, h, f, fps).unwrap();
        }
        media.finish_movie().unwrap();
        println!("speed: hevc {hevc}, 1080p60 written at {:.0} fps", count as f64 / started.elapsed().as_secs_f64());
        let mut reader = Media::new().unwrap();
        let started = std::time::Instant::now();
        let mut pictures = 0;
        reader.read_video(&path, 0, &mut |_, _| { pictures += 1; true }).unwrap();
        assert_eq!(pictures, count);
        println!("speed: hevc {hevc}, 1080p60 read back as RGB at {:.0} fps", count as f64 / started.elapsed().as_secs_f64());
        let started = std::time::Instant::now();
        for f in 0..count {
            reader.video_frame(&path, f * TICK / fps + 1).unwrap();
        }
        println!("speed: hevc {hevc}, 1080p60 asked frame by frame at {:.0} fps", count as f64 / started.elapsed().as_secs_f64());
        let started = std::time::Instant::now();
        for f in (0..count).rev().step_by(37) {
            reader.video_frame(&path, f * TICK / fps + 1).unwrap();
        }
        println!("speed: hevc {hevc}, 1080p60 sought backwards at {:.1} ms a picture", started.elapsed().as_secs_f64() * 1000.0 / (count as f64 / 37.0));
    }
}

#[test]
fn a_key_picture_as_often_as_asked() {
    let folder = Folder::new("keys");
    let path = folder.file("keyed.mp4");
    let mut media = Media::new().unwrap();
    media.begin_movie_keyed(&path, 640, 360, 30, 4_000_000, false, 8).unwrap();
    for f in 0..50i64 {
        // At times of its own, as a proxy's pictures are.
        media.write_frame_at(&numbered(640, 360, f as u32), 640, 360, f * TICK / 30, (f + 1) * TICK / 30 - f * TICK / 30).unwrap();
    }
    media.finish_movie().unwrap();
    let keys = &boxes_of(&path, b"stss")[0];
    let at: Vec<u32> = (0..number(keys, 4) as usize).map(|i| number(keys, 8 + i * 4) - 1).collect();
    assert_eq!(at, [0, 8, 16, 24, 32, 40, 48]);
    // No pictures out of their order: none needs a time of its own to be shown at.
    assert!(boxes_of(&path, b"ctts").is_empty());
    assert_eq!((video_rate(&path), media_duration_ms(&path)), (Some(30.0), Some(1666)));
    let mut reader = Media::new().unwrap();
    for f in [49i64, 1, 25, 24, 23, 40] {
        // A millisecond in, as the viewer asks a proxy.
        assert_eq!(i64::from(number_in(&reader.video_frame(&path, f * TICK / 30 + 10_000).unwrap().picture)), f);
    }
}

#[test]
fn any_time_in_any_order() {
    let folder = Folder::new("seeks");
    let path = folder.file("long.mp4");
    let (fps, count) = (24i64, 200i64);
    let mut media = Media::new().unwrap();
    media.begin_movie(&path, 640, 360, fps as u32, 4_000_000, false).unwrap();
    for f in 0..count {
        media.write_frame(&numbered(640, 360, f as u32), 640, 360, f, fps).unwrap();
    }
    media.finish_movie().unwrap();
    let mut reader = Media::new().unwrap();
    // On a picture's start, in its middle, a hair before the next one.
    for f in [150i64, 3, 0, 199, 100, 101, 99, 100, 160, 30, 29, 28, 27, 198, 199, 0] {
        let (from, until) = (f * TICK / fps, (f + 1) * TICK / fps);
        for time in [from, (from + until) / 2, until - 1] {
            let shown = reader.video_frame(&path, time).unwrap();
            assert_eq!((number_in(&shown.picture), shown.start, shown.start + shown.length), (f as u32, from, until), "picture {f} at {time}");
        }
    }
    // Frame Mix asks for a picture and the next by turns, all along.
    for f in 40..60i64 {
        let (from, until) = (f * TICK / fps, (f + 1) * TICK / fps);
        assert_eq!(number_in(&reader.video_frame(&path, from + 1000).unwrap().picture), f as u32);
        assert_eq!(number_in(&reader.video_frame(&path, until + 10_000).unwrap().picture), f as u32 + 1);
    }
    // From the middle on, the first given the one on screen then.
    let mut seen = Vec::new();
    Media::new().unwrap().read_video(&path, 77 * TICK / fps + 5, &mut |at, p| { seen.push((at, number_in(p))); seen.len() < 4 }).unwrap();
    assert_eq!(seen, (77..81).map(|f| (f * TICK / fps, f as u32)).collect::<Vec<_>>());
}

/// A WAV file of 16-bit samples, channels one after the other.
fn wav(path: &str, rate: u32, channels: u16, samples: &[i16]) {
    let bytes = samples.len() as u32 * 2;
    let mut out = Vec::new();
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + bytes).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&channels.to_le_bytes());
    out.extend_from_slice(&rate.to_le_bytes());
    out.extend_from_slice(&(rate * u32::from(channels) * 2).to_le_bytes());
    out.extend_from_slice(&(channels * 2).to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&bytes.to_le_bytes());
    out.extend(samples.iter().flat_map(|s| s.to_le_bytes()));
    std::fs::write(path, out).unwrap();
}

#[test]
fn a_songs_samples_are_its_own() {
    let folder = Folder::new("sound");
    // 48 kHz stereo is only copied: every sample itself, the loudest too.
    let path = folder.file("plain.wav");
    let mut state = 7u32;
    let mut noise: Vec<i16> = (0..200_000)
        .map(|_| {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (state >> 16) as i16
        })
        .collect();
    noise[..4].copy_from_slice(&[i16::MIN, i16::MAX, 1, -1]);
    wav(&path, 48000, 2, &noise);
    let (has, pcm) = sound_of(&path);
    assert!(has && pcm == noise, "{} samples for {}", pcm.len(), noise.len());
    assert_eq!(media_duration_ms(&path), Some(2083));
    assert_eq!(video_rate(&path), None);

    // Other rates, one channel or two: the tone stays in tune, in its place,
    // and as long as it was.
    for (rate, channels, hz) in [(44100u32, 2u16, 440.0f64), (44100, 1, 5000.0), (22050, 1, 1000.0), (96000, 2, 12000.0), (32000, 2, 300.0)] {
        let path = folder.file("rate.wav");
        let sine: Vec<i16> = (0..rate * 2).flat_map(|i| vec![((std::f64::consts::TAU * hz * f64::from(i) / f64::from(rate)).sin() * 16000.0).round() as i16; channels as usize]).collect();
        wav(&path, rate, channels, &sine);
        let (has, pcm) = sound_of(&path);
        assert!(has);
        assert_eq!(pcm.len() / 2, 96000, "{rate} Hz");
        for channel in 0..2 {
            let (heard, late) = hears(&pcm, channel, hz, 9600, 72000);
            assert!((heard / 16000.0 - 1.0).abs() < 0.002 && late.abs() < 0.02, "{rate} Hz, {channels} channels, {hz} Hz: {heard}, {late} late");
        }
    }

    // Four channels nobody named: the first two.
    let path = folder.file("four.wav");
    let four: Vec<i16> = (0..48000).flat_map(|i| [500.0f64, 700.0, 900.0, 1100.0].map(|hz| ((std::f64::consts::TAU * hz * f64::from(i) / 48000.0).sin() * 8000.0) as i16)).collect();
    wav(&path, 48000, 4, &four);
    let (has, pcm) = sound_of(&path);
    assert!(has);
    assert_eq!(pcm.len() / 2, 48000);
    assert!(hears(&pcm, 0, 500.0, 4800, 38400).0 > 4000.0 && hears(&pcm, 1, 700.0, 4800, 38400).0 > 4000.0, "{:?}", hears(&pcm, 0, 500.0, 4800, 38400));
}

#[test]
fn what_cannot_be_read_or_written_says_so() {
    let folder = Folder::new("refused");
    let mut media = Media::new().unwrap();
    let gone = folder.file("gone.mp4");
    let text = folder.file("text.mp4");
    std::fs::write(&text, b"this is no movie at all, only words in a file").unwrap();
    for path in [&gone, &text] {
        assert!(media.video_frame(path, 0).is_err() && !media.opens_video(path));
        assert_eq!(media.read_video(path, 0, &mut |_, _| true), Ok(false));
        assert!(media.decode_audio(path, &mut Vec::new(), &|| false).is_err());
        assert_eq!((media_duration_ms(path), video_rate(path)), (None, None));
    }
    // Sound without a picture.
    let song = folder.file("song.wav");
    wav(&song, 48000, 2, &[100; 96000]);
    assert!(!media.opens_video(&song) && media.video_frame(&song, 0).is_err());
    // Stopped while it decodes.
    assert_eq!(media.decode_audio(&song, &mut Vec::new(), &|| true), Err("Canceled".into()));
    // Nowhere to write to; nothing begun; no pictures.
    assert!(media.begin_movie(&folder.file("none/there.mp4"), 320, 180, 30, 1_000_000, false).and_then(|()| media.write_frame(&numbered(320, 180, 0), 320, 180, 0, 30)).and_then(|()| media.finish_movie()).is_err());
    assert!(media.finish_movie().is_err() && media.write_frame(&[], 0, 0, 0, 30).is_err() && media.write_audio(&[0; 8], 0).is_err());
    let empty = folder.file("empty.mp4");
    media.begin_movie(&empty, 320, 180, 30, 1_000_000, true).unwrap();
    assert!(media.finish_movie().is_err());
    // Given up half way: nothing left behind.
    let half = folder.file("half.mp4");
    media.begin_movie(&half, 320, 180, 30, 1_000_000, false).unwrap();
    for f in 0..40 {
        media.write_frame(&numbered(320, 180, f as u32), 320, 180, f, 30).unwrap();
    }
    drop(media);
    assert!(!Path::new(&half).exists() && !Path::new(&empty).exists());
}
