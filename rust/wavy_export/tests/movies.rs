//! Mains rendered to files on macOS and read back with the system's own
//! readers: every picture, the sound of the audio layers, the frames asked
//! for. Every file is made here, and nothing is played.
#![cfg(target_os = "macos")]

use std::path::{Path, PathBuf};
use std::sync::Arc;

use wavy_core::keys::Key;
use wavy_core::project::{slot, Color, KeyList, Layer, Scene, Wtf8};
use wavy_export::{render_to_file, RenderSettings, RENDER_FORMAT_HEVC};
use wavy_media::native::{media_duration_ms, video_rate, Media};
use wavy_media::Picture;
use wavy_render::Renderer;

struct Folder(PathBuf);

impl Folder {
    fn new(name: &str) -> Folder {
        let folder = std::env::temp_dir().join(format!("wavy-export-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();
        Folder(folder)
    }

    /// A song of one tone, `seconds` long, as a 44.1 kHz stereo WAV.
    fn song(&self, name: &str, hz: f64, seconds: f64) -> String {
        let samples: Vec<u8> = (0..(44100.0 * seconds) as i64)
            .flat_map(|i| {
                let v = ((std::f64::consts::TAU * hz * i as f64 / 44100.0).sin() * 9000.0) as i16;
                [v.to_le_bytes(), v.to_le_bytes()].concat()
            })
            .collect();
        let mut out = b"RIFF".to_vec();
        out.extend_from_slice(&(36 + samples.len() as u32).to_le_bytes());
        out.extend_from_slice(b"WAVEfmt \x10\0\0\0\x01\0\x02\0");
        out.extend_from_slice(&44100u32.to_le_bytes());
        out.extend_from_slice(&(44100u32 * 4).to_le_bytes());
        out.extend_from_slice(b"\x04\0\x10\0data");
        out.extend_from_slice(&(samples.len() as u32).to_le_bytes());
        out.extend(samples);
        let path = self.0.join(name);
        std::fs::write(&path, out).unwrap();
        path.to_string_lossy().into_owned()
    }

    fn files(&self) -> usize {
        std::fs::read_dir(&self.0).unwrap().count()
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A Main with a grey sheet sliding right, four pixels a frame, off a dark
/// ground: where its edge is says which frame it is.
fn sliding(width: i32, height: i32, fps: i32, frames: i32) -> Scene {
    let mut scene = Scene { width, height, fps, frames, background: Color::rgba8(20, 20, 20, 255), motion_blur: false, ..Scene::default() };
    wavy_core::edit::add_layer(&mut scene, "fill", &Wtf8::new());
    let sheet = Arc::make_mut(&mut scene.layers[0]);
    let middle = f64::from(width) / 2.0;
    let far = f64::from(frames);
    sheet.p[slot::POSITION_X].keys = KeyList::from_keys(&[Key { frame: 0.0, value: middle, ..Default::default() }, Key { frame: far, value: middle + far * 4.0, ..Default::default() }]);
    scene
}

fn audio(scene: &mut Scene, path: &str, start: f64, duration: f64) {
    let mut l = Layer::new();
    l.kind = "audio".into();
    l.path = path.into();
    l.start = start;
    l.duration = duration;
    scene.layers.push(Arc::new(l));
}

/// Which frame of `sliding` a picture is, by where its sheet begins half way down.
fn frame_in(p: &Picture) -> i32 {
    let row = (p.height / 2 * p.width * 4) as usize;
    let edge = (0..p.width as usize).find(|x| p.data[row + x * 4 + 1] > 70).unwrap_or(p.width as usize);
    (edge as f64 / 4.0).round() as i32
}

fn pictures(path: &Path) -> Vec<(i64, i32)> {
    let mut seen = Vec::new();
    let read = Media::new().unwrap().read_video(&path.to_string_lossy(), 0, &mut |at, p| {
        seen.push((at, frame_in(p)));
        true
    });
    assert_eq!(read, Ok(true));
    seen
}

fn sound(path: &Path) -> Vec<i16> {
    let mut bytes = Vec::new();
    assert_eq!(Media::new().unwrap().decode_audio(&path.to_string_lossy(), &mut bytes, &|| false), Ok(true));
    bytes.chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]])).collect()
}

/// How loud `hz` is in the left channel over `count` samples from `from`, and
/// how many samples late it is for a sine that began on a whole second.
fn heard(pcm: &[i16], hz: f64, from: usize, count: usize) -> (f64, f64) {
    let (mut s, mut c) = (0.0, 0.0);
    for i in from..from + count {
        let (sin, cos) = (std::f64::consts::TAU * hz * i as f64 / 48000.0).sin_cos();
        s += f64::from(pcm[i * 2]) * sin;
        c += f64::from(pcm[i * 2]) * cos;
    }
    ((s * s + c * c).sqrt() * 2.0 / count as f64, -c.atan2(s) / std::f64::consts::TAU * 48000.0 / hz)
}

fn loud(pcm: &[i16], hz: f64, from: usize, count: usize) -> f64 {
    heard(pcm, hz, from, count).0
}

fn render(scene: &Scene, settings: &RenderSettings, target: &Path) -> Result<(), String> {
    render_to_file(scene, settings, target, &mut Renderer::new(), &mut |_, _, _| true, true)
}

/// Two songs, one from the start and one coming in later at half its loudness,
/// under pictures that say which they are: H.264 and H.265.
#[test]
fn a_main_with_its_songs_becomes_an_mp4() {
    let folder = Folder::new("songs");
    let (first, second) = (folder.song("first.wav", 440.0, 5.0), folder.song("second.wav", 1000.0, 5.0));
    let mut scene = sliding(640, 360, 60, 120);
    audio(&mut scene, &first, 0.0, 120.0);
    audio(&mut scene, &second, 60.0, 60.0);
    Arc::make_mut(&mut scene.layers[2]).p[slot::AUDIO_LEVELS].base = -20.0 * 2f64.log10();
    for format in [0, RENDER_FORMAT_HEVC] {
        let target = folder.0.join(format!("main-{format}.mp4"));
        render(&scene, &RenderSettings { format, bitrate_mbps: 12, ..RenderSettings::default() }, &target).unwrap();
        let path = target.to_string_lossy().into_owned();
        assert_eq!((video_rate(&path), media_duration_ms(&path)), (Some(60.0), Some(2000)), "format {format}");
        assert_eq!(pictures(&target), (0..120).map(|f| (i64::from(f) * 10_000_000 / 60, f)).collect::<Vec<_>>(), "format {format}");
        let pcm = sound(&target);
        assert_eq!(pcm.len() / 2, 96000, "as long as the pictures");
        // The first alone, then both, the second at half.
        assert!((loud(&pcm, 440.0, 2400, 42000) / 9000.0 - 1.0).abs() < 0.03, "{}", loud(&pcm, 440.0, 2400, 42000));
        assert!(loud(&pcm, 1000.0, 2400, 42000) < 60.0, "{}", loud(&pcm, 1000.0, 2400, 42000));
        assert!((loud(&pcm, 440.0, 50000, 42000) / 9000.0 - 1.0).abs() < 0.03);
        assert!((loud(&pcm, 1000.0, 50000, 42000) / 4500.0 - 1.0).abs() < 0.03, "{}", loud(&pcm, 1000.0, 50000, 42000));
        // Each in its place to the sample, and the second not before its time
        // (AAC blurs where a sound begins over a few milliseconds).
        for (hz, from) in [(440.0, 2400), (440.0, 50000), (1000.0, 50000)] {
            let late = heard(&pcm, hz, from, 42000).1;
            assert!(late.abs() < 0.2, "{hz} Hz is {late} samples late");
        }
        let near = |from: usize| loud(&pcm, 1000.0, from, 480);
        assert!(near(48000 - 600) < 700.0 && near(48000 + 200) > 3800.0, "{} then {}", near(48000 - 600), near(48000 + 200));
        // Nothing left beside it but what was put there.
        assert_eq!(folder.files(), if format == 0 { 3 } else { 4 });
    }
}

/// Only some of its frames: the sound begins with them.
#[test]
fn a_stretch_of_a_main() {
    let folder = Folder::new("stretch");
    let song = folder.song("song.wav", 700.0, 3.0);
    let mut scene = sliding(320, 180, 30, 60);
    audio(&mut scene, &song, 30.0, 30.0);
    let target = folder.0.join("part.mp4");
    let settings = RenderSettings { bitrate_mbps: 8, first_frame: 15, last_frame: 44, ..RenderSettings::default() };
    render(&scene, &settings, &target).unwrap();
    assert_eq!(pictures(&target), (0..30).map(|f| (i64::from(f) * 10_000_000 / 30, f + 15)).collect::<Vec<_>>());
    let pcm = sound(&target);
    assert_eq!(pcm.len() / 2, 48000);
    // Frame 30 of the Main is half a second into the movie.
    assert!(loud(&pcm, 700.0, 0, 23000) < 60.0 && loud(&pcm, 700.0, 24200, 23000) > 8700.0, "{} {}", loud(&pcm, 700.0, 0, 23000), loud(&pcm, 700.0, 24200, 23000));
    // And none where it is not wanted; the file there before is replaced.
    render(&scene, &RenderSettings { include_audio: false, ..settings }, &target).unwrap();
    let path = target.to_string_lossy();
    assert_eq!(Media::new().unwrap().decode_audio(&path, &mut Vec::new(), &|| false), Ok(false));
    assert_eq!(media_duration_ms(&path), Some(1000));
}

#[test]
fn a_png_sequence_and_its_wav() {
    let folder = Folder::new("sequence");
    let song = folder.song("song.wav", 440.0, 1.0);
    let mut scene = sliding(202, 98, 25, 10);
    audio(&mut scene, &song, 0.0, 10.0);
    let target = folder.0.join("sequence");
    render(&scene, &RenderSettings { format: 1, ..RenderSettings::default() }, &target).unwrap();
    let mut names: Vec<String> = std::fs::read_dir(&target).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    names.sort();
    let wanted: Vec<String> = std::iter::once("audio.wav".to_string()).chain((0..10).map(|f| format!("frame-{f:06}.png"))).collect();
    assert_eq!(names, wanted);
    let pcm = sound(&target.join("audio.wav"));
    assert_eq!(pcm.len() / 2, 19200, "ten frames of 1920 samples");
    assert!((loud(&pcm, 440.0, 1000, 18000) / 9000.0 - 1.0).abs() < 0.01, "{}", loud(&pcm, 440.0, 1000, 18000));
    // Read as footage, the run is the Main's pictures again.
    let (run, count) = wavy_media::sequence::image_sequence_of(&target.join("frame-000000.png").to_string_lossy()).unwrap();
    assert_eq!(count, 10);
    let mut media = Media::new().unwrap();
    for f in 0..10i64 {
        let shown = media.video_frame(&format!("{run}|25"), f * 400_000 + 10).unwrap();
        assert_eq!(i64::from(frame_in(&shown.picture)), f);
    }
}

/// Stopped part way, or refused: nothing is left, and it says why.
#[test]
fn stopped_and_refused() {
    let folder = Folder::new("stopped");
    let scene = sliding(320, 180, 30, 60);
    let target = folder.0.join("stopped.mp4");
    let stopped = render_to_file(&scene, &RenderSettings::default(), &target, &mut Renderer::new(), &mut |done, _, _| done < 20, true);
    assert_eq!(stopped, Err("Canceled".to_string()));
    let odd = sliding(321, 180, 30, 5);
    assert_eq!(render(&odd, &RenderSettings::default(), &target), Err("H.264 requires even width and height.".to_string()));
    let mut lost = sliding(320, 180, 30, 5);
    audio(&mut lost, &folder.0.join("no such song.wav").to_string_lossy(), 0.0, 5.0);
    assert!(render(&lost, &RenderSettings::default(), &target).is_err());
    assert_eq!(folder.files(), 0);
}
