//! The preview's sound. Where the Qt program gave each sounding layer a
//! media player of its own and chased the playhead with seeks (and a
//! remapped one a sound of its own made along its curve, remap_audio.cpp),
//! every layer's sound here is decoded once, in the background, and the
//! whole Main's sound is mixed as it plays -- as an export mixes it, remapped
//! layers along their curves -- into the system's audio device (WASAPI,
//! shared, 48 kHz stereo 16-bit, Windows converting to the device's own; on
//! macOS its default output unit and on Android AAudio, the same way).

use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};

#[cfg(windows)]
use windows::core::GUID;
#[cfg(windows)]
use windows::Win32::Foundation::{CloseHandle, WAIT_OBJECT_0};
#[cfg(windows)]
use windows::Win32::Media::Audio::{
    eConsole, eRender, IAudioClient, IAudioRenderClient, IMMDeviceEnumerator, MMDeviceEnumerator, AUDCLNT_SHAREMODE_SHARED,
    AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM, AUDCLNT_STREAMFLAGS_EVENTCALLBACK, AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY, WAVEFORMATEX,
    WAVE_FORMAT_PCM,
};
#[cfg(windows)]
use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_ALL, COINIT_MULTITHREADED};
#[cfg(windows)]
use windows::Win32::System::Threading::{CreateEventW, WaitForSingleObject};
use wavy_core::project::frame::Frames;
use wavy_core::project::Scene;

use crate::audio::mix_samples;
use crate::native::Media;

/// A sound decoded: 16-bit stereo at 48 kHz, interleaved.
pub type Pcm = Arc<Vec<i16>>;

enum Entry {
    Pending,
    /// None: the file has no sound, or could not be read.
    Done(Option<Pcm>),
}

struct Shared {
    entries: Mutex<(HashMap<String, Entry>, VecDeque<String>, bool)>,
    wake: Condvar,
    ready: Box<dyn Fn() + Send + Sync>,
}

/// Every sound the Main plays, decoded in the background two at a time and
/// kept by its file.
pub struct Sounds {
    shared: Arc<Shared>,
    workers: Vec<std::thread::JoinHandle<()>>,
}

impl Sounds {
    /// `ready` is called (on a decoding thread) when a sound is done.
    pub fn new(ready: impl Fn() + Send + Sync + 'static) -> Sounds {
        let shared = Arc::new(Shared { entries: Mutex::new((HashMap::new(), VecDeque::new(), false)), wake: Condvar::new(), ready: Box::new(ready) });
        // macOS takes a tenth of a second to load what it plays sound with, the
        // first time: now, rather than as playing begins.
        #[cfg(target_vendor = "apple")]
        std::thread::spawn(|| drop(crate::device::Speaker::new(None)));
        let workers = (0..2)
            .map(|_| {
                let shared = shared.clone();
                std::thread::spawn(move || decode_queue(&shared))
            })
            .collect();
        Sounds { shared, workers }
    }

    /// The sound of `path`, once decoded; asked for the first time, its
    /// decoding is started.
    pub fn get(&self, path: &str) -> Option<Pcm> {
        if path.is_empty() {
            return None;
        }
        let mut guard = self.shared.entries.lock().unwrap_or_else(|e| e.into_inner());
        let (entries, queue, _) = &mut *guard;
        match entries.get(path) {
            Some(Entry::Done(pcm)) => pcm.clone(),
            Some(Entry::Pending) => None,
            None => {
                entries.insert(path.to_string(), Entry::Pending);
                queue.push_back(path.to_string());
                self.shared.wake.notify_one();
                None
            }
        }
    }

    /// Whether a file's sound is still being decoded.
    pub fn pending(&self, path: &str) -> bool {
        matches!(self.shared.entries.lock().unwrap_or_else(|e| e.into_inner()).0.get(path), Some(Entry::Pending))
    }
}

impl Drop for Sounds {
    fn drop(&mut self) {
        self.shared.entries.lock().unwrap_or_else(|e| e.into_inner()).2 = true;
        self.shared.wake.notify_all();
        ended(std::mem::take(&mut self.workers), std::time::Duration::from_secs(1));
    }
}

/// Waits for threads that were told to end, but no longer than that: one kept by a file (on a
/// disk that is asleep or away, or while macOS asks whether the program may read there) is
/// let go rather than held for.
fn ended(workers: Vec<std::thread::JoinHandle<()>>, patience: std::time::Duration) {
    let began = std::time::Instant::now();
    while began.elapsed() < patience && !workers.iter().all(|w| w.is_finished()) {
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    for w in workers.into_iter().filter(|w| w.is_finished()) {
        let _ = w.join();
    }
}

fn decode_queue(shared: &Arc<Shared>) {
    loop {
        let path = {
            let mut guard = shared.entries.lock().unwrap_or_else(|e| e.into_inner());
            loop {
                if guard.2 {
                    return;
                }
                if let Some(p) = guard.1.pop_front() {
                    break p;
                }
                guard = shared.wake.wait(guard).unwrap_or_else(|e| e.into_inner());
            }
        };
        let stopping = || shared.entries.lock().map(|g| g.2).unwrap_or(true);
        let mut bytes: Vec<u8> = Vec::new();
        let decoded = Media::new().and_then(|mut m| m.decode_audio(&path, &mut bytes, &stopping)).unwrap_or(false);
        let pcm = (decoded && !bytes.is_empty()).then(|| Arc::new(bytes.chunks_exact(2).map(|p| i16::from_le_bytes([p[0], p[1]])).collect::<Vec<i16>>()));
        shared.entries.lock().unwrap_or_else(|e| e.into_inner()).0.insert(path, Entry::Done(pcm));
        (shared.ready)();
    }
}

/// The layers of a Main that sound, by place, and their files: Audio layers
/// and video layers whose sound is on and whose eye is open.
fn that_sound(scene: &Scene) -> impl Iterator<Item = (usize, String)> + '_ {
    let sounds = |l: &wavy_core::project::Layer| (l.kind == "audio" || l.kind == "video") && l.audio_enabled && l.visible && !l.path.is_empty();
    scene.layers.iter().enumerate().filter(move |(_, l)| sounds(l)).map(|(i, l)| (i, l.path.to_string()))
}

/// The sounding layers of a Main, by place, with their sounds.
pub fn sounding(scene: &Scene, sounds: &Sounds) -> Vec<(usize, Pcm)> {
    that_sound(scene).filter_map(|(i, path)| sounds.get(&path).map(|pcm| (i, pcm))).collect()
}

/// Whether a sound of a Main's is still being decoded.
pub fn still_coming(scene: &Scene, sounds: &Sounds) -> bool {
    that_sound(scene).any(|(_, path)| sounds.pending(&path))
}

/// The Main's sound playing: from a frame on, round the Play Range the way
/// playback loops, until stopped.
pub struct Playback {
    stop: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Playback {
    /// Plays `scene`'s `tracks` from `frame` on, frames `first` to `last`
    /// round and round.
    pub fn start(scene: Arc<Scene>, tracks: Vec<(usize, Pcm)>, frame: f64, first: i32, last: i32) -> Playback {
        let stop = Arc::new(AtomicBool::new(false));
        let quit = stop.clone();
        // The picture's clock begins as this is called.
        #[cfg(any(target_vendor = "apple", target_os = "android"))]
        let since = std::time::Instant::now();
        let thread = std::thread::spawn(move || {
            let fps = i64::from(scene.fps.max(1));
            let first_sample = i64::from(first) * 48000 / fps;
            let end_sample = (i64::from(last) + 1) * 48000 / fps;
            let mut cursor = ((frame * 48000.0 / fps as f64) as i64).clamp(first_sample, (end_sample - 1).max(first_sample));
            let frames = Frames::new(&scene);
            let held: Vec<(usize, &[i16])> = tracks.iter().map(|(i, p)| (*i, p.as_slice())).collect();
            let mut effects = Vec::new();
            let fill = |out: &mut [i16]| {
                let mut done = 0;
                while done < out.len() {
                    let want = ((out.len() - done) / 2) as i64;
                    let take = want.min(end_sample - cursor).max(0);
                    if take == 0 {
                        cursor = first_sample;
                        if end_sample <= first_sample {
                            out[done..].fill(0);
                            return;
                        }
                        continue;
                    }
                    let mixed = mix_samples(&held, &mut effects, &scene, &frames, cursor, take, 48000 * 2);
                    out[done..done + mixed.len()].copy_from_slice(&mixed);
                    done += mixed.len();
                    cursor += take;
                }
            };
            #[cfg(windows)]
            told(play_out(fill, &quit));
            #[cfg(any(target_vendor = "apple", target_os = "android"))]
            told(play(fill, &quit, Some(since), &AtomicU64::new(0)));
        });
        Playback { stop, thread: Some(thread) }
    }

    pub fn stop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

impl Drop for Playback {
    fn drop(&mut self) {
        self.stop();
    }
}

/// One sound played from its start, on its own, until stopped (Lyric
/// Motion's Tap Timing): how far into it the listener is.
pub struct Song {
    stop: Arc<AtomicBool>,
    /// Sample frames handed to the device so far; on macOS and Android, heard.
    handed: Arc<AtomicU64>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Song {
    pub fn start(pcm: Pcm) -> Song {
        let stop = Arc::new(AtomicBool::new(false));
        let handed = Arc::new(AtomicU64::new(0));
        let (quit, count) = (stop.clone(), handed.clone());
        let thread = std::thread::spawn(move || {
            let mut cursor = 0usize;
            let fill = |out: &mut [i16]| {
                let take = out.len().min(pcm.len().saturating_sub(cursor));
                out[..take].copy_from_slice(&pcm[cursor..cursor + take]);
                out[take..].fill(0);
                // Time goes on past the end, in silence.
                cursor += out.len();
                #[cfg(windows)]
                count.store((cursor / 2) as u64, Ordering::Relaxed);
            };
            #[cfg(windows)]
            told(play_out(fill, &quit));
            #[cfg(any(target_vendor = "apple", target_os = "android"))]
            told(play(fill, &quit, None, &count));
        });
        Song { stop, handed, thread: Some(thread) }
    }

    /// Seconds into the sound heard now: what the device was handed, less
    /// the twentieth of a second it holds before it is heard. (macOS and Android
    /// say themselves when what they are handed is heard, on wireless headphones too.)
    pub fn position(&self) -> f64 {
        let held = if cfg!(windows) { 0.05 } else { 0.0 };
        (self.handed.load(Ordering::Relaxed) as f64 / 48000.0 - held).max(0.0)
    }

    pub fn stop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

impl Drop for Song {
    fn drop(&mut self) {
        self.stop();
    }
}

/// The picture plays on without its sound where there is nothing to play that on; why, is
/// told where the program's other words go.
#[cfg(any(windows, target_vendor = "apple", target_os = "android"))]
fn told(ended: Result<(), crate::Error>) {
    if let Err(why) = ended {
        eprintln!("{why}");
    }
}

/// Whether what is played is silence.
#[cfg(any(target_vendor = "apple", target_os = "android"))]
static UNHEARD: AtomicBool = AtomicBool::new(false);

/// From here on everything is mixed and played as ever, but as silence: for a
/// window nobody sits at, beside the work of the person who does.
#[cfg(any(target_vendor = "apple", target_os = "android"))]
pub fn unheard() {
    UNHEARD.store(true, Ordering::Relaxed);
}

#[cfg(any(target_vendor = "apple", target_os = "android"))]
pub fn is_unheard() -> bool {
    UNHEARD.load(Ordering::Relaxed)
}

/// The system's audio device fed by `fill` (interleaved stereo 16-bit at
/// 48 kHz) until `stop`.
#[cfg(any(target_vendor = "apple", target_os = "android"))]
pub(crate) fn play_out(fill: impl FnMut(&mut [i16]), stop: &AtomicBool) -> Result<(), crate::Error> {
    play(fill, stop, None, &AtomicU64::new(0))
}

/// The same, in time with a clock that began at `since`, if there is one;
/// `heard` told how many of the frames asked of `fill` have been heard.
#[cfg(any(target_vendor = "apple", target_os = "android"))]
fn play(mut fill: impl FnMut(&mut [i16]), stop: &AtomicBool, since: Option<std::time::Instant>, heard: &AtomicU64) -> Result<(), crate::Error> {
    // By a clock what comes is known, and is mixed a fifth of a second ahead:
    // that much of a busy computer is not heard. What a hand is at (a drag of
    // the playhead, a tap) is to be heard at once.
    let ahead = if since.is_some() { 9600 } else { 1200 };
    let mut fill = |out: &mut [i16]| {
        fill(out);
        if is_unheard() {
            out.fill(0);
        }
    };
    crate::device::hurry();
    let speaker = crate::device::Speaker::new(since)?;
    speaker.start()?;
    while !stop.load(Ordering::Relaxed) {
        speaker.feed(ahead, &mut fill);
        heard.store(speaker.heard(), Ordering::Relaxed);
        std::thread::sleep(std::time::Duration::from_millis(4));
    }
    Ok(())
}

/// The system's audio device fed by `fill` (interleaved stereo 16-bit at
/// 48 kHz) until `stop`.
#[cfg(windows)]
pub(crate) fn play_out(mut fill: impl FnMut(&mut [i16]), stop: &AtomicBool) -> Result<(), crate::Error> {
    unsafe {
        let com = CoInitializeEx(None, COINIT_MULTITHREADED).is_ok();
        let result = (|| -> windows::core::Result<()> {
            let enumerator: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
            let device = enumerator.GetDefaultAudioEndpoint(eRender, eConsole)?;
            let client: IAudioClient = device.Activate(CLSCTX_ALL, None)?;
            let format = WAVEFORMATEX {
                wFormatTag: WAVE_FORMAT_PCM as u16,
                nChannels: 2,
                nSamplesPerSec: 48000,
                nAvgBytesPerSec: 192000,
                nBlockAlign: 4,
                wBitsPerSample: 16,
                cbSize: 0,
            };
            // A twentieth of a second of buffer: as near the picture as the
            // device keeps up with.
            client.Initialize(
                AUDCLNT_SHAREMODE_SHARED,
                AUDCLNT_STREAMFLAGS_EVENTCALLBACK | AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY,
                500_000,
                0,
                &format,
                None::<*const GUID>,
            )?;
            let event = CreateEventW(None, false, false, windows::core::PCWSTR::null())?;
            client.SetEventHandle(event)?;
            let render: IAudioRenderClient = client.GetService()?;
            let size = client.GetBufferSize()?;
            // Silence first, so the device starts with a full buffer.
            let data = render.GetBuffer(size)?;
            std::slice::from_raw_parts_mut(data as *mut i16, size as usize * 2).fill(0);
            render.ReleaseBuffer(size, 0)?;
            client.Start()?;
            while !stop.load(Ordering::Relaxed) {
                if WaitForSingleObject(event, 200) != WAIT_OBJECT_0 {
                    continue;
                }
                let free = size - client.GetCurrentPadding()?;
                if free == 0 {
                    continue;
                }
                let data = render.GetBuffer(free)?;
                fill(std::slice::from_raw_parts_mut(data as *mut i16, free as usize * 2));
                render.ReleaseBuffer(free, 0)?;
            }
            let _ = client.Stop();
            let _ = CloseHandle(event);
            Ok(())
        })();
        if com {
            CoUninitialize();
        }
        result.map_err(|e| format!("Play sound (Windows error 0x{:08x})", e.code().0 as u32))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A reader that a file keeps does not keep the window from closing; one with nothing to
    /// do is gone at once.
    #[test]
    fn a_file_that_does_not_open_does_not_keep_the_window() {
        use std::time::{Duration, Instant};
        let (opened, waits) = std::sync::mpsc::channel::<()>();
        let kept = std::thread::spawn(move || drop(waits.recv()));
        let began = Instant::now();
        ended(vec![std::thread::spawn(|| {}), kept], Duration::from_millis(200));
        let took = began.elapsed();
        assert!(took >= Duration::from_millis(200) && took < Duration::from_millis(900), "{took:?}");
        drop(opened);
        let sounds = Sounds::new(|| {});
        let began = Instant::now();
        drop(sounds);
        assert!(began.elapsed() < Duration::from_millis(700), "{:?}", began.elapsed());
    }

    /// The audio device opened and fed half a second of silence (run by
    /// hand: `-- --ignored device_plays`).
    #[test]
    #[ignore]
    fn device_plays() {
        let stop = Arc::new(AtomicBool::new(false));
        let quit = stop.clone();
        let fed = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let count = fed.clone();
        let player = std::thread::spawn(move || {
            play_out(
                |out: &mut [i16]| {
                    out.fill(0);
                    count.fetch_add(out.len() / 2, Ordering::Relaxed);
                },
                &quit,
            )
        });
        std::thread::sleep(std::time::Duration::from_millis(500));
        stop.store(true, Ordering::Relaxed);
        let result = player.join().expect("the player thread");
        let frames = fed.load(Ordering::Relaxed);
        println!("played: {result:?}, {frames} frames fed in half a second");
        assert!(result.is_ok());
        assert!(frames > 12000, "{frames}");
    }

    /// Silence kept to a clock, and a silent song's place in time: what the
    /// device says is heard goes with the clock (run by hand, as above).
    #[test]
    #[ignore]
    #[cfg(target_vendor = "apple")]
    fn the_device_keeps_time() {
        use std::time::{Duration, Instant};
        for round in 0..3 {
            let since = Instant::now();
            let speaker = crate::apple::Speaker::new(Some(since)).unwrap();
            speaker.start().unwrap();
            let mut behind = Vec::new();
            while since.elapsed() < Duration::from_millis(900) {
                // Too busy to mix for a while, longer than what is ahead.
                if round == 2 && behind.len() == 60 {
                    std::thread::sleep(Duration::from_millis(400));
                }
                speaker.feed(9600, &mut |out| out.fill(0));
                behind.push((since.elapsed().as_secs_f64() - speaker.heard() as f64 / 48000.0) * 1000.0);
                std::thread::sleep(Duration::from_millis(4));
            }
            let last = &behind[behind.len() - 20..];
            println!("round {round}: {:.1} ms behind the clock at first, {:.1} to {:.1} at last", behind[40], last.iter().copied().fold(f64::MAX, f64::min), last.iter().copied().fold(0.0, f64::max));
            assert!(last.iter().all(|&ms| ms > -2.0 && ms < 70.0), "{last:?}");
            let began = Instant::now();
            drop(speaker);
            assert!(began.elapsed() < Duration::from_millis(10), "the window waits for it: {:?}", began.elapsed());
        }
        let song = Song::start(Arc::new(vec![0; 48000 * 2 * 2]));
        std::thread::sleep(Duration::from_millis(400));
        let (at, from) = (Instant::now(), song.position());
        std::thread::sleep(Duration::from_millis(500));
        let gone = song.position() - from;
        println!("a song at {from:.3} s after 0.4 s, {gone:.3} s on after {:.3}", at.elapsed().as_secs_f64());
        assert!(from > 0.2 && from < 0.4 && (gone - at.elapsed().as_secs_f64()).abs() < 0.012, "{from} {gone}");
    }
}
