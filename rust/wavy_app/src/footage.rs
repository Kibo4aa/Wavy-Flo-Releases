//! The preview's footage and sound (main.cpp's syncServedVideo,
//! footageShrinkFor, syncAudio): every video layer's picture from the frame
//! server, made as small as the viewer shows it and asked for ahead while
//! playing; the Main's sound played while it plays; the levels the
//! timeline draws of every sounding layer.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Instant;

use eframe::egui;
use wavy_core::project::frame::Frames;
use wavy_core::project::{Scene, Wtf8};
use wavy_media::footage::{footage_shrink, layer_footage_time, video_timing};
use wavy_media::server::{FrameServer, Want};
use wavy_media::audio::mix_samples;
use wavy_media::scrub::Scrubber;
use wavy_media::sound::{sounding, still_coming, Playback, Sounds};
use wavy_media::waveform::AudioPeaks;
use wavy_render::{cover, Footage, Renderer};

/// Whether the Main's sounds are decoded from when it stands open, and one
/// that is not decoded yet as playing begins comes in once it is. Without
/// that, a song whose row is out of sight in the Timeline is not heard the
/// first time it is played. (So it still is on Windows, until it is tried
/// there.)
const SOUNDS_READY: bool = cfg!(any(target_vendor = "apple", target_os = "android"));

/// How many frames before a hidden video shows again its picture is asked for:
/// its file has to be gone to anew.
const COMES_BACK: i32 = 90;

pub struct Media {
    server: Option<FrameServer>,
    sounds: Option<Sounds>,
    playback: Option<Playback>,
    /// What playback was started from, so a new start is told from one going on.
    playing_from: Option<f64>,
    /// A sound was still being decoded as playing began.
    awaited: bool,
    peaks: HashMap<String, Option<Arc<AudioPeaks>>>,
    /// Each layer's picture as last made into a pixmap, by the picture it
    /// was made from.
    shown: HashMap<Wtf8, (usize, Footage)>,
    /// Pictures that never shrink while playing (footageShrinkFor).
    play_shrink: HashMap<Wtf8, u32>,
    /// Counts what has arrived in the background, so the frame is drawn again.
    pub arrived: Arc<AtomicU64>,
    /// The Audio panel's Mute: quietens playback here; renders keep their
    /// sound.
    pub muted: bool,
    /// View > Playback > Use Proxies, remembered.
    pub use_proxies: bool,
    /// Main > Hear Sound While Scrubbing, remembered.
    pub scrub_sound: bool,
    scrubber: Option<Scrubber>,
    /// The frame last heard while scrubbing.
    scrub_heard: Option<f64>,
}

impl Default for Media {
    fn default() -> Media {
        Media::new()
    }
}

impl Media {
    pub fn new() -> Media {
        Media {
            server: None,
            sounds: None,
            playback: None,
            playing_from: None,
            awaited: false,
            peaks: HashMap::new(),
            shown: HashMap::new(),
            play_shrink: HashMap::new(),
            use_proxies: true,
            arrived: Arc::new(AtomicU64::new(0)),
            muted: false,
            scrub_sound: wavy_script::settings::app_bool("preview", "scrubSound").unwrap_or(true),
            scrubber: None,
            scrub_heard: None,
        }
    }

    pub fn set_scrub_sound(&mut self, on: bool) {
        self.scrub_sound = on;
        wavy_script::settings::app_set("preview", "scrubSound", &wavy_script::V::from(on));
    }

    /// A drag of the playhead begins: every song not decoded yet starts
    /// decoding, and the frame pressed on is heard.
    pub fn begin_scrub(&mut self, ctx: &egui::Context, scene: &Scene) {
        let expanded = wavy_render::instances::expand(scene);
        let scene: &Scene = &expanded;
        self.scrub_heard = None;
        let _ = sounding(scene, self.sounds(ctx));
    }

    /// The sound at the frame the playhead is dragged to (Ctrl hears it with
    /// Hear Sound While Scrubbing off).
    pub fn hear_scrub(&mut self, ctx: &egui::Context, scene: &Scene, ctrl: bool) {
        if self.muted || self.playing_from.is_some() || !(self.scrub_sound || ctrl) || self.scrub_heard == Some(scene.frame) {
            return;
        }
        self.scrub_heard = Some(scene.frame);
        // What an instance's copies of its template's sounds play, too.
        let expanded = wavy_render::instances::expand(scene);
        let scene: &Scene = &expanded;
        let tracks = sounding(scene, self.sounds(ctx));
        if tracks.is_empty() {
            return;
        }
        // A frame's own stretch of sound, but never less than 60 ms: a single
        // frame of it alone is heard as a click.
        let fps = f64::from(scene.fps.max(1));
        let frame_samples = ((48000.0 / fps).round() as i64).max(1);
        let slice = frame_samples.max(2880);
        let first = (scene.frame * 48000.0 / fps).round() as i64;
        let held: Vec<(usize, &[i16])> = tracks.iter().map(|(i, p)| (*i, p.as_slice())).collect();
        let frames = Frames::new(scene);
        let mix = |from: i64, count: i64| mix_samples(&held, &mut Vec::new(), scene, &frames, from, count, 24000);
        let scrubber = self.scrubber.get_or_insert_with(Scrubber::new);
        let (heard, until) = scrubber.with(|q| (q.heard_at(), q.queued_until()));
        match heard {
            // About where the sound has got to: it plays straight on, as far as
            // this frame's stretch -- dragged at the Main's own speed, one
            // unbroken sound.
            Some(at) if (first - at).abs() <= frame_samples => {
                if first + slice > until {
                    let pcm = mix(until, first + slice - until);
                    scrubber.with(|q| q.extend(until, pcm));
                }
            }
            _ => {
                let pcm = mix(first, slice);
                scrubber.with(|q| q.jump(first, pcm));
            }
        }
    }

    /// The device scrubbing was heard on let go of once it has been quiet.
    pub fn rest_scrub(&mut self) -> bool {
        if self.scrubber.as_ref().is_some_and(Scrubber::quiet) {
            self.scrubber = None;
        }
        self.scrubber.is_some()
    }

    /// Each side's loudest sample of what is heard over the frame shown, 0..1.
    pub fn meters(&mut self, ctx: &egui::Context, scene: &Scene) -> [f32; 2] {
        let expanded = wavy_render::instances::expand(scene);
        let scene: &Scene = &expanded;
        let mut peaks = [0.0f32; 2];
        let tracks = sounding(scene, self.sounds(ctx));
        if tracks.is_empty() {
            return peaks;
        }
        let fps = i64::from(scene.fps.max(1));
        let first = (scene.frame * 48000.0 / fps as f64).round() as i64;
        let held: Vec<(usize, &[i16])> = tracks.iter().map(|(i, p)| (*i, p.as_slice())).collect();
        let pcm = mix_samples(&held, &mut Vec::new(), scene, &Frames::new(scene), first, (48000 / fps).max(1), 24000);
        for pair in pcm.chunks_exact(2) {
            for side in 0..2 {
                peaks[side] = peaks[side].max((f64::from(pair[side].unsigned_abs()) / 32768.0) as f32);
            }
        }
        peaks
    }

    /// Clear Cache: the footage pictures kept, let go -- each is made again
    /// from the footage when next shown. How many there were, and their bytes.
    pub fn clear_cache(&mut self) -> (usize, usize) {
        let frames = self.shown.len();
        let bytes: usize = self.shown.values().map(|(_, f)| f.picture.data().len()).sum();
        self.shown.clear();
        self.play_shrink.clear();
        let (made, made_bytes) = self.server.as_ref().map_or((0, 0), FrameServer::let_go);
        (frames + made, bytes + made_bytes)
    }

    /// Footage files read again: the pictures kept let go, and the readers
    /// that hold the files open with them.
    pub fn forget_files(&mut self) {
        self.clear_cache();
        self.server = None;
    }

    fn told(&self, ctx: &egui::Context) -> impl Fn() + Send + Sync + 'static {
        let (ctx, arrived) = (ctx.clone(), self.arrived.clone());
        move || {
            arrived.fetch_add(1, Ordering::Relaxed);
            ctx.request_repaint();
        }
    }

    fn sounds(&mut self, ctx: &egui::Context) -> &Sounds {
        if self.sounds.is_none() {
            self.sounds = Some(Sounds::new(self.told(ctx)));
        }
        self.sounds.as_ref().expect("made above")
    }

    /// Every video layer's picture for the frame shown, from the frame
    /// server, into `renderer`; while playing, the next pictures asked for
    /// ahead. `view` is how many viewer pixels a pixel of the Main covers.
    pub fn footage_for(&mut self, ctx: &egui::Context, scene: &Scene, frame: f64, view: f64, playing: bool, renderer: &mut Renderer) {
        renderer.footage.clear();
        // An instance's copies of its template's videos are shown as their own.
        let expanded = wavy_render::instances::expand(scene);
        let scene: &Scene = &expanded;
        if !scene.layers.iter().any(|l| l.kind == "video" && !l.path.is_empty()) {
            return;
        }
        if self.server.is_none() {
            let server = FrameServer::new(self.told(ctx));
            // (All it is made with from 6 GB on.)
            server.set_budget(match wavy_render::machine::memory() {
                0 => server.budget_bytes(),
                memory => server.budget_bytes().min((memory / 8) as i64),
            });
            self.server = Some(server);
        }
        let frames = Frames::new(scene);
        // As far ahead as the decoded pictures fit in the server's memory.
        let budget = self.server.as_ref().map_or(768 << 20, |s| s.budget_bytes());
        let frame_bytes: i64 = scene
            .layers
            .iter()
            .enumerate()
            .filter(|(li, l)| l.kind == "video" && !l.path.is_empty() && video_timing(l, &frames, *li, frame, scene.fps).1)
            .map(|(_, l)| self.shown.get(&l.id).map_or(1920 * 1080 * 4, |(_, f)| i64::from(f.picture.width()) * i64::from(f.picture.height()) * 4))
            .sum();
        let reach = (budget * 7 / 10 / frame_bytes.max(1)).clamp(3, 15) as i32;
        if !playing {
            self.play_shrink.clear();
        }
        let mut footage: Vec<Vec<Want>> = Vec::new();
        // While playing, what lies under a video that hides all beneath it is
        // not read; only its first pictures, before it shows again.
        let packs = renderer.packs().clone();
        let mut covers: Vec<cover::Over> = Vec::new();
        let mut back = Vec::new();
        for (li, l) in scene.layers.iter().enumerate() {
            if l.kind != "video" || l.path.is_empty() {
                continue;
            }
            // The footage, or its proxy where View > Playback > Use Proxies has one.
            let source = wavy_render::footage_source(l);
            let proxy = if self.use_proxies { crate::proxies::proxy_of(&source) } else { None };
            let lead = if proxy.is_some() { crate::proxies::PROXY_LEAD } else { 0 };
            let divisor = proxy.as_ref().map_or(1, crate::proxies::ProxyInfo::divisor);
            let own = proxy.as_ref().map(|p| p.footage);
            let path = proxy.map_or(source, |p| p.path);
            let local = frame - l.start;
            // As small as the viewer shows it: whole where depth decides what
            // it covers, or its size is not known yet; never smaller while
            // playing than it already was.
            let mut shrink = 1;
            if !l.three_d && self.shown.contains_key(&l.id) {
                let m = frames.world_transform(li, frame);
                let scale = m.m11().hypot(m.m12()).max(m.m21().hypot(m.m22()));
                shrink = footage_shrink(scale * view);
                if playing {
                    if let Some(&was) = self.play_shrink.get(&l.id) {
                        shrink = shrink.min(was);
                    }
                    self.play_shrink.insert(l.id.clone(), shrink);
                }
            }
            let want_at = |at: f64| Want {
                path: path.clone(),
                time: layer_footage_time(l, &frames, li, at, scene.fps) + lead,
                blend: l.frame_blend,
                stream: l.id.to_string(),
                // A proxy is smaller already.
                shrink: (shrink / divisor).max(1),
            };
            if !video_timing(l, &frames, li, frame, scene.fps).1 {
                // About to start: its first pictures made before it does.
                if playing && local < 0.0 && -local <= f64::from(reach) {
                    footage.push((0..reach).filter(|&a| f64::from(a) < l.duration).map(|a| want_at(f64::from(a))).collect());
                }
                continue;
            }
            let beneath = playing && !covers.is_empty() && cover::read_by_none(scene, &packs, li);
            let hidden = |ahead: i32| beneath && covers.iter().any(|over| over.hides_all(scene, &packs, &frames, frame + f64::from(ahead)));
            let next = |hidden: &dyn Fn(i32) -> bool| -> Vec<Want> { (1..=reach).filter(|&a| local + f64::from(a) < l.duration && !hidden(a)).map(|a| want_at(local + f64::from(a))).collect() };
            if hidden(0) {
                let soon = next(&hidden);
                if soon.is_empty() {
                    let shows = (reach + 1..=COMES_BACK).find(|&a| !hidden(a)).filter(|&a| local + f64::from(a) < l.duration);
                    back.extend(shows.map(|a| want_at(local + f64::from(a))));
                }
                footage.push(soon);
                continue;
            }
            // Playing: the next pictures, so they are there when wanted.
            if playing {
                footage.push(next(&hidden));
            }
            let Some(server) = &self.server else { return };
            let served = server.frame(&want_at(local));
            if let Some(picture) = served.picture {
                let key = Arc::as_ptr(&picture.data) as usize;
                let made = match self.shown.get(&l.id) {
                    Some((k, f)) if *k == key => Some(f.clone()),
                    _ => Footage::read(&picture, own.or(Some(served.footage).filter(|size| size.0 > 0 && size.1 > 0))),
                };
                if let Some(f) = made {
                    if playing {
                        covers.extend(cover::Over::of(scene, &packs, li, &f));
                    }
                    self.shown.insert(l.id.clone(), (key, f.clone()));
                    renderer.footage.insert(l.id.clone(), f);
                }
            }
        }
        // Soonest first across the layers: every layer's next picture before
        // any layer's one after, since the furthest are the first let go.
        let mut soon = Vec::new();
        for ahead in 0.. {
            let mut more = false;
            for wants in &footage {
                if let Some(w) = wants.get(ahead) {
                    soon.push(w.clone());
                    more = true;
                }
            }
            if !more {
                break;
            }
        }
        soon.extend(back);
        if let Some(server) = &self.server {
            server.ahead(soon);
        }
    }

    /// The Main's sound playing while it plays (`playing`: when and at which
    /// frame playback began), stopped when it stops.
    pub fn sync_sound(&mut self, ctx: &egui::Context, scene: &Scene, playing: Option<(Instant, f64)>) {
        if self.muted {
            self.playback = None;
        }
        let from = playing.map(|(_, from)| from);
        let goes_on = from == self.playing_from;
        let at_rest = SOUNDS_READY && from.is_none() && scene.layers.iter().any(|l| l.kind == "audio" || l.kind == "video" || l.kind == "group");
        if goes_on && !self.awaited && !at_rest {
            return;
        }
        let expanded = wavy_render::instances::expand(scene);
        let scene: &Scene = &expanded;
        let come = self.awaited && !still_coming(scene, self.sounds(ctx));
        if goes_on && !come {
            if at_rest {
                let _ = sounding(scene, self.sounds(ctx));
            }
            return;
        }
        if let Some(mut p) = self.playback.take() {
            p.stop();
        }
        self.playing_from = from;
        self.awaited = false;
        let Some((began, mut from)) = playing else { return };
        self.scrubber = None;
        if self.muted {
            return;
        }
        let tracks = sounding(scene, self.sounds(ctx));
        self.awaited = SOUNDS_READY && still_coming(scene, self.sounds(ctx));
        if tracks.is_empty() {
            return;
        }
        let (first, last) = (scene.play_first(), scene.play_last());
        if come {
            // Where the picture has got to since, round the Play Range as it goes.
            let gone = began.elapsed().as_secs_f64() * f64::from(scene.fps.max(1));
            from = f64::from(first) + (from - f64::from(first) + gone).rem_euclid(f64::from((last - first + 1).max(1)));
        }
        self.playback = Some(Playback::start(Arc::new(scene.clone()), tracks, from, first, last));
    }

    /// A sound's samples (16-bit stereo at 48 kHz), once decoded; asked for
    /// the first time, its decoding is started.
    pub fn pcm(&mut self, ctx: &egui::Context, path: &str) -> Option<wavy_media::sound::Pcm> {
        self.sounds(ctx).get(path)
    }

    /// Whether a sound asked for is decoded and came to nothing.
    pub fn pcm_failed(&mut self, ctx: &egui::Context, path: &str) -> bool {
        let sounds = self.sounds(ctx);
        !sounds.pending(path) && sounds.get(path).is_none()
    }

    /// Whether a sound was decoded and found to have none (or could not be read).
    pub fn soundless(&self, path: &str) -> bool {
        matches!(self.peaks.get(path), Some(None))
    }

    /// The levels of a sound, once it is decoded.
    pub fn peaks(&mut self, ctx: &egui::Context, path: &str) -> Option<Arc<AudioPeaks>> {
        if let Some(found) = self.peaks.get(path) {
            return found.clone();
        }
        let sounds = self.sounds(ctx);
        match sounds.get(path) {
            Some(pcm) => {
                let peaks = Arc::new(AudioPeaks::of_pcm(&pcm));
                self.peaks.insert(path.to_string(), Some(peaks.clone()));
                Some(peaks)
            }
            None => {
                // Decoded and found to have no sound: nothing to draw, and
                // not asked again.
                if !sounds.pending(path) {
                    self.peaks.insert(path.to_string(), None);
                }
                None
            }
        }
    }
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::*;
    use std::time::Duration;

    /// A Main of two seconds with one song (of silence: the device is played).
    fn a_song(name: &str) -> (Scene, std::path::PathBuf) {
        let file = std::env::temp_dir().join(format!("wavy-{name}-{}.wav", std::process::id()));
        let samples = 48000 * 2 * 2 * 2u32;
        let mut wav = Vec::new();
        for (tag, number) in [(b"RIFF", 36 + samples), (b"WAVE", 0x2074_6d66), (&16u32.to_le_bytes(), 0x0002_0001), (&48000u32.to_le_bytes(), 192_000), (&0x0010_0004u32.to_le_bytes(), u32::from_le_bytes(*b"data"))] {
            wav.extend_from_slice(tag);
            wav.extend_from_slice(&number.to_le_bytes());
        }
        wav.extend_from_slice(&samples.to_le_bytes());
        wav.resize(wav.len() + samples as usize, 0);
        std::fs::write(&file, wav).unwrap();
        let mut scene = Scene { frames: 60, fps: 30, ..Default::default() };
        let at = wavy_core::edit::add_layer(&mut scene, "audio", &Wtf8::new()).expect("a layer");
        Arc::make_mut(&mut scene.layers[at]).path = file.to_string_lossy().as_ref().into();
        (scene, file)
    }

    fn until(what: &str, mut done: impl FnMut() -> bool) {
        let began = Instant::now();
        while !done() {
            assert!(began.elapsed() < Duration::from_secs(20), "{what}");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn a_song_nothing_asked_for_is_heard_the_first_time_it_is_played() {
        wavy_media::sound::unheard();
        let ctx = egui::Context::default();
        let (scene, file) = a_song("late-song");
        let mut media = Media::new();
        // Played at once: it comes in when it is decoded, and goes on so.
        let began = Some((Instant::now(), 0.0));
        media.sync_sound(&ctx, &scene, began);
        until("it never came in", || {
            media.sync_sound(&ctx, &scene, began);
            media.playback.is_some() && !media.awaited
        });
        media.sync_sound(&ctx, &scene, None);
        assert!(media.playback.is_none());

        // At rest it is decoded by itself: there as playing begins.
        let mut media = Media::new();
        until("it was not asked for", || {
            media.sync_sound(&ctx, &scene, None);
            !still_coming(&scene, media.sounds(&ctx))
        });
        media.sync_sound(&ctx, &scene, Some((Instant::now(), 0.0)));
        assert!(media.playback.is_some() && !media.awaited);
        // Muted, it stops; and one that cannot be read is not waited for.
        media.muted = true;
        media.sync_sound(&ctx, &scene, Some((Instant::now(), 0.0)));
        assert!(media.playback.is_none());
        std::fs::write(&file, b"no sound").unwrap();
        let mut media = Media::new();
        media.sync_sound(&ctx, &scene, began);
        until("it is waited for", || {
            media.sync_sound(&ctx, &scene, began);
            !media.awaited
        });
        assert!(media.playback.is_none());
        let _ = std::fs::remove_file(&file);
    }

    #[test]
    fn a_main_with_no_sound_starts_nothing() {
        let mut media = Media::new();
        media.sync_sound(&egui::Context::default(), &Scene::default(), None);
        assert!(media.sounds.is_none());
    }
}
