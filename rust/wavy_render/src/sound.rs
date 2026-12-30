//! The Main's sound for effects that draw it (sound_analysis.cpp: the Audio
//! Visualizer, Pulse Rings, Card Wave and the rest flagged WFX_HEARS_SOUND).
//! Each file's sound is decoded once -- 16-bit stereo at 48 kHz, what a render
//! decodes -- and kept; the layers are mixed the way this program's render
//! mixes them (audio and video layers that are switched on and heard, Time
//! Remap followed) and measured at any moment: how loud each pitch is, the
//! shape of the sound itself, how loud it is altogether.
//!
//! Each layer's Audio Levels and Sound Effects are on the sound measured, as
//! the render puts them on.

use std::cell::Cell;
use std::collections::hash_map::DefaultHasher;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::SystemTime;

use wavy_core::project::frame::Frames;
use wavy_core::project::{slot, Layer, Scene};
use wavy_media::soundfx;
use wavy_sdk::{clamp, max, Context, SoundRequest, WFX_SOUND_LEVEL, WFX_SOUND_SPECTRUM, WFX_SOUND_WAVE};

const RATE: i64 = 48000;
/// One spectrum's window: 85 ms, 11.7 Hz between its bins.
const WINDOW: usize = 4096;
const PI: f64 = 3.14159265358979323846;
/// Spectra kept (kSpectraKept): a peak falling away reads the frames before
/// it, which the frames before had worked out.
const SPECTRA_KEPT: usize = 768;

/// What drawing on this thread is drawing: the Main, and the moment.
/// `paint` sets it for the outermost Main it draws; a pass inside it that
/// draws the same Main at another moment -- a motion blur sample, a Time
/// Trails copy -- moves the moment; a group's own layers, drawn as a Main of
/// their own, keep the one round them, where the songs are.
#[derive(Clone, Copy)]
pub struct SoundMoment {
    scene: *const Scene,
    pub frame: f64,
}

// SAFETY: the Main a moment points at outlives the draw that made it (the
// renderer borrows it for the whole of `render`), and is only read.
unsafe impl Send for SoundMoment {}
unsafe impl Sync for SoundMoment {}

impl SoundMoment {
    pub const NONE: SoundMoment = SoundMoment { scene: std::ptr::null(), frame: 0.0 };

    /// The Main being drawn, if any.
    ///
    /// # Safety
    /// The moment was made by a draw still going on.
    pub unsafe fn scene<'a>(&self) -> Option<&'a Scene> {
        self.scene.as_ref()
    }
}

thread_local! {
    static MOMENT: Cell<SoundMoment> = const { Cell::new(SoundMoment::NONE) };
}

/// SoundMomentScope.
pub struct SoundMomentScope {
    previous: SoundMoment,
    set: bool,
}

impl SoundMomentScope {
    pub fn new(s: &Scene, frame: f64) -> SoundMomentScope {
        let previous = MOMENT.with(|m| m.get());
        if !previous.scene.is_null() && !std::ptr::eq(previous.scene, s) {
            return SoundMomentScope { previous, set: false };
        }
        MOMENT.with(|m| m.set(SoundMoment { scene: s, frame }));
        SoundMomentScope { previous, set: true }
    }

    /// The moment heard so many frames before: a layer's that is drawn so much
    /// later than it lies, as it was then (repeat.rs).
    pub fn before(frames: f64) -> SoundMomentScope {
        let previous = current_moment();
        let set = !previous.scene.is_null();
        if set {
            MOMENT.with(|m| m.set(SoundMoment { frame: previous.frame - frames, ..previous }));
        }
        SoundMomentScope { previous, set }
    }
}

impl Drop for SoundMomentScope {
    fn drop(&mut self) {
        if self.set {
            MOMENT.with(|m| m.set(self.previous));
        }
    }
}

/// currentSoundMoment.
pub fn current_moment() -> SoundMoment {
    MOMENT.with(|m| m.get())
}

// ---- Each file's sound, decoded once ----------------------------------------------------

/// A sound: 16-bit stereo, interleaved.
type Pcm = Arc<Vec<i16>>;

struct Decoded {
    once: OnceLock<Pcm>,
    modified: Option<SystemTime>,
    bytes: u64,
    /// Handed in by a check, never read from the file.
    given: bool,
    used: AtomicU64,
}

#[derive(Default)]
struct Kept {
    files: HashMap<String, Arc<Decoded>>,
    clock: u64,
}

fn kept() -> &'static Mutex<Kept> {
    static KEPT: OnceLock<Mutex<Kept>> = OnceLock::new();
    KEPT.get_or_init(|| Mutex::new(Kept::default()))
}

fn spectra() -> &'static Mutex<Spectra> {
    static SPECTRA: OnceLock<Mutex<Spectra>> = OnceLock::new();
    SPECTRA.get_or_init(|| Mutex::new(Spectra::default()))
}

/// Lets go of the sound used longest ago while more than a gigabyte is kept (or an
/// eighth of the computer's memory, where that is less), never of one being read.
fn trim_decoded(kept: &mut Kept) {
    let most = match crate::machine::memory() {
        0 => 1 << 30,
        memory => (memory / 8).min(1 << 30) as usize,
    };
    let size = |d: &Decoded| d.once.get().map_or(0, |p| p.len() * 2);
    let mut total: usize = kept.files.values().map(|d| size(d)).sum();
    while total > most {
        let oldest = kept
            .files
            .iter()
            .filter(|(_, d)| !d.given && Arc::strong_count(d) == 1)
            .min_by_key(|(_, d)| d.used.load(Ordering::Relaxed))
            .map(|(k, _)| k.clone());
        let Some(oldest) = oldest else { break };
        if let Some(gone) = kept.files.remove(&oldest) {
            total -= size(&gone);
        }
    }
}

/// The file's sound, decoded the first time it is asked for. Another thread
/// asking while it decodes waits for it rather than decoding it again. None
/// for no sound, or none that can be read.
pub(crate) fn decoded_sound(path: &str) -> Option<Pcm> {
    if path.is_empty() {
        return None;
    }
    let info = std::fs::metadata(path).ok();
    let (modified, bytes) = (info.as_ref().and_then(|i| i.modified().ok()), info.as_ref().map_or(0, |i| i.len()));
    let entry = {
        let mut guard = kept().lock().unwrap_or_else(|e| e.into_inner());
        guard.clock += 1;
        let clock = guard.clock;
        // A file written again since is read again, and what was measured of it
        // before is forgotten.
        if guard.files.get(path).is_some_and(|d| !d.given && (d.modified != modified || d.bytes != bytes)) {
            guard.files.remove(path);
            spectra().lock().unwrap_or_else(|e| e.into_inner()).clear();
        }
        let slot = guard
            .files
            .entry(path.to_string())
            .or_insert_with(|| Arc::new(Decoded { once: OnceLock::new(), modified, bytes, given: false, used: AtomicU64::new(0) }));
        slot.used.store(clock, Ordering::Relaxed);
        slot.clone()
    };
    let pcm = entry.once.get_or_init(|| {
        #[cfg_attr(not(any(windows, target_vendor = "apple", target_os = "android")), allow(unused_mut))]
        let mut bytes: Vec<u8> = Vec::new();
        #[cfg(not(any(windows, target_vendor = "apple", target_os = "android")))]
        let decoded = false;
        #[cfg(any(windows, target_vendor = "apple", target_os = "android"))]
        let decoded = wavy_media::native::Media::new().and_then(|mut m| m.decode_audio(path, &mut bytes, &|| false)).unwrap_or(false);
        let pcm: Vec<i16> =
            if decoded { bytes.chunks_exact(2).map(|p| i16::from_le_bytes([p[0], p[1]])).collect() } else { Vec::new() };
        let mut guard = kept().lock().unwrap_or_else(|e| e.into_inner());
        trim_decoded(&mut guard);
        Arc::new(pcm)
    });
    Some(pcm.clone())
}

/// For checks: a file's sound as though decoded from it (16-bit stereo, 48
/// kHz).
pub fn set_decoded_sound(path: &str, stereo: Vec<i16>) {
    let entry = Arc::new(Decoded { once: OnceLock::new(), modified: None, bytes: 0, given: true, used: AtomicU64::new(0) });
    let _ = entry.once.set(Arc::new(stereo));
    let mut guard = kept().lock().unwrap_or_else(|e| e.into_inner());
    guard.clock += 1;
    entry.used.store(guard.clock, Ordering::Relaxed);
    guard.files.insert(path.to_string(), entry);
    spectra().lock().unwrap_or_else(|e| e.into_inner()).clear();
}

/// For checks: a sound handed in, forgotten again.
pub fn forget_decoded_sound(path: &str) {
    kept().lock().unwrap_or_else(|e| e.into_inner()).files.remove(path);
    spectra().lock().unwrap_or_else(|e| e.into_inner()).clear();
}

/// qRound64.
pub(crate) fn round64(d: f64) -> i64 {
    if d >= 0.0 {
        (d + 0.5) as i64
    } else {
        (d - 0.5) as i64
    }
}

/// The layers' sound summed the way this program's render sums it, both
/// sides, into `sum`: `count` samples from sample `first`. `layer` alone when
/// it is one, heard or not and as it was recorded; otherwise every layer that
/// is heard. Whether any sounded there.
pub(crate) fn mix_sound(s: &Scene, frames: &Frames, layer: i32, first: i64, count: i64, sum: &mut [i64]) -> bool {
    let fps = s.fps;
    let mut any = false;
    let mut own = Vec::new();
    for (i, l) in s.layers.iter().enumerate() {
        if layer >= 0 && i as i32 != layer {
            continue;
        }
        if l.kind != "video" && l.kind != "audio" {
            continue;
        }
        // Every layer that is heard, as a render mixes them. A layer picked by
        // itself is read whether it is heard or not: a drum stem kept silent
        // can still drive a picture.
        if layer < 0 && (!l.audio_enabled || !l.visible || l.is_reference()) {
            continue;
        }
        let Some(pcm) = decoded_sound(&l.path.to_string()) else { continue };
        if pcm.len() < 4 {
            continue;
        }
        let frames_in = (pcm.len() / 2) as i64;
        // Heard, each at its Audio Levels: a song faded out stills what hears it.
        // A layer picked by itself is taken as it was recorded.
        let gains = if layer < 0 { wavy_media::audio::layer_gains(s, frames, i, first, count) } else { None };
        if gains.is_some() {
            own.clear();
            own.resize(sum.len(), 0i64);
        }
        let into: &mut [i64] = if gains.is_some() { &mut own } else { &mut *sum };
        let sounded;
        if layer < 0 && soundfx::has_sound_effects(l) {
            // Heard through its Sound Effects, as a render hears it: started
            // afresh here, with up to half a second of what came before, so an
            // echo or a room already sounding is heard.
            let mut dry = |from: i64, n: i64, buffer: &mut [i64]| {
                if l.time_remap {
                    wavy_media::footage::add_remapped_sound(&pcm, l, frames, i, fps, from, n, buffer);
                } else {
                    soundfx::add_straight_sound(&pcm, l, fps, from, n, buffer);
                }
            };
            soundfx::SoundEffectsRun::default().add(l, fps, first, count, &mut dry, into, RATE / 2);
            let start = round64(l.start * RATE as f64 / f64::from(fps));
            let stop = round64((l.start + l.duration) * RATE as f64 / f64::from(fps));
            sounded = first.max(start) < (first + count).min(stop);
        } else if l.time_remap {
            wavy_media::footage::add_remapped_sound(&pcm, l, frames, i, fps, first, count, into);
            sounded = true;
        } else {
            let start = round64(l.start * RATE as f64 / f64::from(fps));
            let stop = round64((l.start + l.duration) * RATE as f64 / f64::from(fps));
            let (begin, end) = (first.max(start), (first + count).min(stop));
            if begin >= end {
                continue;
            }
            let offset = round64(l.source_offset_ms * 48.0) + (begin - start);
            let from = (-offset).max(0);
            let to = (end - begin).min(frames_in - offset);
            for n in from..to {
                let out = ((begin - first + n) * 2) as usize;
                let at = ((offset + n) * 2) as usize;
                into[out] += i64::from(pcm[at]);
                into[out + 1] += i64::from(pcm[at + 1]);
            }
            sounded = from < to;
        }
        if !sounded {
            continue;
        }
        any = true;
        if let Some(gains) = gains {
            wavy_media::audio::add_at_gains(&own, &gains, sum);
        }
    }
    any
}

// ---- Spectra ------------------------------------------------------------------------------

/// One window's spectrum: how strong each bin is, 0 .. WINDOW / 2, a sine at
/// full scale reading 1.
struct Spectrum {
    magnitude: Vec<f32>,
    heard: bool,
}

#[derive(Default)]
struct Spectra {
    kept: HashMap<(u64, i64, u64), (Arc<Spectrum>, u64)>,
    clock: u64,
}

impl Spectra {
    fn clear(&mut self) {
        self.kept.clear();
    }
}

/// The window's turns and its Hann shape, worked out once.
struct WindowTables {
    /// e^(-2 pi i k / WINDOW), k < WINDOW / 2.
    turns: Vec<(f64, f64)>,
    hann: Vec<f64>,
}

fn window_tables() -> &'static WindowTables {
    static TABLES: OnceLock<WindowTables> = OnceLock::new();
    TABLES.get_or_init(|| {
        let turns = (0..WINDOW / 2)
            .map(|k| {
                let a = -2.0 * PI * k as f64 / WINDOW as f64;
                (a.cos(), a.sin())
            })
            .collect();
        let hann = (0..WINDOW).map(|i| 0.5 - 0.5 * (2.0 * PI * i as f64 / WINDOW as f64).cos()).collect();
        WindowTables { turns, hann }
    })
}

/// In place, WINDOW long.
fn fft(a: &mut [(f64, f64)]) {
    let n = a.len();
    let turns = &window_tables().turns;
    let mut j = 0usize;
    for i in 1..n {
        let mut bit = n >> 1;
        while j & bit != 0 {
            j ^= bit;
            bit >>= 1;
        }
        j ^= bit;
        if i < j {
            a.swap(i, j);
        }
    }
    let mut length = 2;
    while length <= n {
        let stride = n / length;
        let mut i = 0;
        while i < n {
            for k in 0..length / 2 {
                let u = a[i + k];
                let w = a[i + k + length / 2];
                let t = turns[k * stride];
                // std::complex<double>'s product.
                let v = (w.0 * t.0 - w.1 * t.1, w.0 * t.1 + w.1 * t.0);
                a[i + k] = (u.0 + v.0, u.1 + v.1);
                a[i + k + length / 2] = (u.0 - v.0, u.1 - v.1);
            }
            i += length;
        }
        length <<= 1;
    }
}

/// Which layers sound, and where they lie: what a window's spectrum depends on
/// besides its moment.
fn sources_hash(s: &Scene, layer: i32) -> u64 {
    let mut h = DefaultHasher::new();
    (layer, s.fps).hash(&mut h);
    for (i, l) in s.layers.iter().enumerate() {
        if layer >= 0 && i as i32 != layer {
            continue;
        }
        if l.kind != "video" && l.kind != "audio" {
            continue;
        }
        i.hash(&mut h);
        l.path.to_string().hash(&mut h);
        for v in [l.start, l.duration, l.source_offset_ms] {
            v.to_bits().hash(&mut h);
        }
        (l.audio_enabled, l.visible, l.is_reference(), l.time_remap).hash(&mut h);
        // Heard, each at its Audio Levels and through its Sound Effects.
        if layer < 0 {
            levels_into(&mut h, l);
            soundfx::hash_effects(l, &mut h);
        }
    }
    h.finish()
}

/// A layer's Audio Levels, all of what they make of its sound but an
/// expression's answer: the value, the keys and their easing, the expression.
fn levels_into(h: &mut DefaultHasher, l: &Layer) {
    let levels = &l.p[slot::AUDIO_LEVELS];
    levels.base.to_bits().hash(h);
    (levels.expression.text(), levels.has_expression(), levels.keys.len()).hash(h);
    for k in levels.keys.keys() {
        for v in [k.frame, k.value, k.curve[0], k.curve[1], k.curve[2], k.curve[3]] {
            v.to_bits().hash(h);
        }
        (format!("{:?}", k.ease), k.custom, k.absolute).hash(h);
    }
}

/// A remapped layer reads its footage along its curve: where that curve has it
/// at the window's start, middle and end.
fn remap_times_hash(s: &Scene, frames: &Frames, layer: i32, centre: i64) -> u64 {
    let mut h = DefaultHasher::new();
    for (i, l) in s.layers.iter().enumerate() {
        if layer >= 0 && i as i32 != layer {
            continue;
        }
        if (l.kind != "video" && l.kind != "audio") || s.fps <= 0 {
            continue;
        }
        if l.time_remap {
            for at in [centre - WINDOW as i64 / 2, centre, centre + WINDOW as i64 / 2] {
                wavy_media::footage::layer_footage_time(l, frames, i, at as f64 * f64::from(s.fps) / RATE as f64 - l.start, s.fps).hash(&mut h);
            }
        }
    }
    h.finish()
}

fn spectrum_at(s: &Scene, frames: &Frames, layer: i32, sources: u64, centre: i64) -> Arc<Spectrum> {
    let key = (sources, centre, remap_times_hash(s, frames, layer, centre));
    {
        let mut guard = spectra().lock().unwrap_or_else(|e| e.into_inner());
        guard.clock += 1;
        let clock = guard.clock;
        if let Some((spectrum, used)) = guard.kept.get_mut(&key) {
            *used = clock;
            return spectrum.clone();
        }
    }
    let (samples, heard) = main_sound(s, frames, layer, centre - WINDOW as i64 / 2, WINDOW as i64);
    let mut magnitude = vec![0.0f32; WINDOW / 2 + 1];
    if heard {
        let hann = &window_tables().hann;
        let mut bins: Vec<(f64, f64)> = (0..WINDOW).map(|i| (f64::from(samples[i]) * hann[i], 0.0)).collect();
        fft(&mut bins);
        // A sine at full scale through the Hann window: half its height in each of
        // its two mirrored bins, times the window's sum.
        let reference = WINDOW as f64 / 4.0;
        for (k, m) in magnitude.iter_mut().enumerate() {
            *m = (bins[k].0.hypot(bins[k].1) / reference) as f32;
        }
    }
    let spectrum = Arc::new(Spectrum { magnitude, heard });
    let mut guard = spectra().lock().unwrap_or_else(|e| e.into_inner());
    if guard.kept.len() >= SPECTRA_KEPT {
        // The quarter used longest ago goes.
        let mut ages: Vec<u64> = guard.kept.values().map(|k| k.1).collect();
        let at = ages.len() / 4;
        let cut = *ages.select_nth_unstable(at).1;
        guard.kept.retain(|_, k| k.1 > cut);
    }
    guard.clock += 1;
    let clock = guard.clock;
    guard.kept.insert(key, (spectrum.clone(), clock));
    spectrum
}

/// The bands' loudness, 0..1, from one spectrum.
fn bands_of(spectrum: &Spectrum, r: &SoundRequest, out: &mut [f32]) {
    let count = out.len();
    let nyquist = RATE as f64 / 2.0;
    let mut low = clamp(if r.low_hz.is_finite() { f64::from(r.low_hz) } else { 40.0 }, 1.0, nyquist);
    let mut high = clamp(if r.high_hz.is_finite() { f64::from(r.high_hz) } else { 12000.0 }, 1.0, nyquist);
    if high < low {
        std::mem::swap(&mut low, &mut high);
    }
    if high < low * 1.0001 {
        high = low * 1.0001;
    }
    let range = clamp(if r.range.is_finite() { f64::from(r.range) } else { 54.0 }, 1.0, 200.0);
    let tilt = clamp(if r.tilt.is_finite() { f64::from(r.tilt) } else { 0.0 }, -24.0, 24.0);
    let bin_hz = RATE as f64 / WINDOW as f64;
    let last = (WINDOW / 2) as i32;
    let magnitude = |k: i32| f64::from(spectrum.magnitude[clamp(k, 0, last) as usize]);
    for (b, slot) in out.iter_mut().enumerate() {
        let lo = low * (high / low).powf(b as f64 / count as f64);
        let hi = low * (high / low).powf((b + 1) as f64 / count as f64);
        let centre = (lo * hi).sqrt();
        // The loudest bin in the band; a band narrower than the bins reads between them.
        let at = centre / bin_hz;
        let below = at.floor() as i32;
        let part = at - f64::from(below);
        let mut peak = magnitude(below) * (1.0 - part) + magnitude(below + 1) * part;
        let mut k = (lo / bin_hz).ceil() as i32;
        while k <= last && f64::from(k) * bin_hz < hi {
            peak = max(peak, magnitude(k));
            k += 1;
        }
        let decibels = 20.0 * max(peak, 1e-9).log10() + tilt * (centre / 1000.0).log2();
        *slot = clamp((decibels + range) / range, 0.0, 1.0) as f32;
    }
}

/// How loud, 0..1, over `span` seconds round sample `centre`.
fn level_at(s: &Scene, frames: &Frames, layer: i32, centre: i64, span: f64, range: f64) -> (f32, bool) {
    let total = max(1, (span * RATE as f64).round() as i64);
    let (samples, heard) = main_sound(s, frames, layer, centre - total / 2, total);
    let mut power = 0.0f64;
    for v in &samples {
        power += f64::from(*v) * f64::from(*v);
    }
    let rms = (power / total as f64).sqrt();
    // A sine at full scale reads 0 dB.
    let decibels = 20.0 * max(rms * 2.0f64.sqrt(), 1e-9).log10();
    (clamp((decibels + range) / range, 0.0, 1.0) as f32, heard)
}

/// The Main's sound, mono, -1..1, at 48 kHz: `count` samples from sample
/// `first` (the Main's frame 0 starts at sample 0). `layer` is that layer
/// alone, heard or not; -1 every layer that is heard. Whether any layer
/// sounded there.
pub fn main_sound(s: &Scene, frames: &Frames, layer: i32, first: i64, count: i64) -> (Vec<f32>, bool) {
    let mut mono = vec![0.0f32; count.max(0) as usize];
    if count <= 0 || s.fps <= 0 {
        return (mono, false);
    }
    let mut sum = vec![0i64; count as usize * 2];
    let any = mix_sound(s, frames, layer, first, count, &mut sum);
    if !any {
        return (mono, false);
    }
    for (n, out) in mono.iter_mut().enumerate() {
        // Each side as a render writes it, then the two together.
        let left = sum[n * 2].clamp(-32768, 32767) as f64;
        let right = sum[n * 2 + 1].clamp(-32768, 32767) as f64;
        *out = ((left + right) / 65536.0) as f32;
    }
    (mono, true)
}

/// measureSound: the Main's sound at a frame (a fraction for a sample between
/// frames), as `r` asks, into `out`; how many values it measured, 0 with `out`
/// cleared where there is nothing to hear.
pub fn measure_sound(s: &Scene, frame: f64, r: &SoundRequest, out: &mut [f32]) -> i32 {
    let count = out.len().min(4096);
    let out = &mut out[..count];
    out.fill(0.0);
    if count == 0 || s.fps <= 0 || !frame.is_finite() {
        return 0;
    }
    if r.layer < -1 || r.layer >= s.layers.len() as i32 {
        return 0;
    }
    let frames = Frames::new(s);
    let layer = r.layer;
    let offset = if r.offset.is_finite() { clamp(r.offset, -3600.0, 3600.0) } else { 0.0 };
    let fps = f64::from(s.fps);
    let sample_at = |at: f64| -> i64 { ((at / fps + offset) * RATE as f64).round() as i64 };
    let fall = if r.fall.is_finite() { clamp(f64::from(r.fall), 0.0, 10.0) } else { 0.0 };
    // The frames before this one a falling peak can still show from: whole
    // frames, so the next frame finds their spectra already worked out.
    let back = if fall > 0.0 { ((fall * fps).ceil().min(2.0 * fps)) as i32 } else { 0 };
    let first_past = (frame - 1e-9).ceil();
    let weight = |age: f64| (-3.0 * age / (fall * fps)).exp();
    let count_i = count as i64;
    if r.kind == WFX_SOUND_SPECTRUM {
        let sources = sources_hash(s, layer);
        let now = spectrum_at(s, &frames, layer, sources, sample_at(frame));
        bands_of(&now, r, out);
        let mut heard = now.heard;
        let mut past = vec![0.0f32; count];
        for k in 1..=back {
            let at = first_past - f64::from(k);
            let w = weight(frame - at);
            if w < 0.02 {
                break;
            }
            let then = spectrum_at(s, &frames, layer, sources, sample_at(at));
            if !then.heard {
                continue;
            }
            heard = true;
            bands_of(&then, r, &mut past);
            for b in 0..count {
                out[b] = max(out[b], (f64::from(past[b]) * w) as f32);
            }
        }
        return if heard { count as i32 } else { 0 };
    }
    if r.kind == WFX_SOUND_WAVE {
        let span = if r.span.is_finite() { clamp(r.span, 1e-3, 10.0) } else { 0.04 };
        let total = max(count_i, (span * RATE as f64).round() as i64);
        let (samples, heard) = main_sound(s, &frames, layer, sample_at(frame) - total / 2, total);
        if !heard {
            return 0;
        }
        for (i, slot) in out.iter_mut().enumerate() {
            // Each value the mean of its slice of the span.
            let a = i as i64 * total / count_i;
            let b = max(a + 1, (i as i64 + 1) * total / count_i);
            let mut sum = 0.0f64;
            for n in a..b {
                sum += f64::from(samples[n as usize]);
            }
            *slot = clamp(sum / (b - a) as f64, -1.0, 1.0) as f32;
        }
        return count as i32;
    }
    if r.kind == WFX_SOUND_LEVEL {
        let span = if r.span.is_finite() { clamp(r.span, 1e-3, 2.0) } else { 0.05 };
        let range = if r.range.is_finite() { clamp(f64::from(r.range), 1.0, 200.0) } else { 54.0 };
        let (mut level, mut heard) = level_at(s, &frames, layer, sample_at(frame), span, range);
        for k in 1..=back {
            let at = first_past - f64::from(k);
            let w = weight(frame - at);
            if w < 0.02 {
                break;
            }
            let (past, then) = level_at(s, &frames, layer, sample_at(at), span, range);
            heard |= then;
            level = max(level, (f64::from(past) * w) as f32);
        }
        if !heard {
            return 0;
        }
        out.fill(level);
        return 1;
    }
    0
}

/// WfxContext::sound. The context's `sound_host` is a SoundMoment.
///
/// # Safety
/// `context` is the host's own, `request` a request of the SDK's size and
/// `out` has room for `count` floats.
pub unsafe extern "C" fn host_sound(context: *const Context, request: *const SoundRequest, out: *mut f32, count: i32) -> i32 {
    if out.is_null() || count <= 0 {
        return 0;
    }
    // SAFETY: the effect's buffer, `count` floats.
    let out = unsafe { std::slice::from_raw_parts_mut(out, count as usize) };
    out.fill(0.0);
    if context.is_null() || request.is_null() {
        return 0;
    }
    // SAFETY: a request the effect made, of the size it says.
    let request = unsafe { &*request };
    if (request.struct_size as usize) < std::mem::size_of::<SoundRequest>() {
        return 0;
    }
    // SAFETY: the host's own context; its sound_host is the moment `context_for` set, alive for the call.
    let host = unsafe { (*context).sound_host };
    if host.is_null() {
        return 0;
    }
    let moment = unsafe { *(host as *const SoundMoment) };
    // SAFETY: the Main the draw borrows, drawn for as long as the effect runs.
    let Some(scene) = (unsafe { moment.scene() }) else { return 0 };
    measure_sound(scene, moment.frame, request, out)
}

/// What the Main sounds like at the moment this thread draws -- or at `frame`
/// of `s` where it draws none: part of the raster key of a layer that hears it.
pub fn sound_identity(s: &Scene, frame: f64) -> u64 {
    let moment = current_moment();
    // SAFETY: a moment this thread's draw set, still going on.
    let main = unsafe { moment.scene() }.unwrap_or(s);
    let at = if moment.scene.is_null() { frame } else { moment.frame };
    let frames = Frames::new(main);
    let mut h = DefaultHasher::new();
    sources_hash(main, -1).hash(&mut h);
    at.to_bits().hash(&mut h);
    for (i, l) in main.layers.iter().enumerate() {
        if (l.kind == "video" || l.kind == "audio") && l.time_remap && main.fps > 0 {
            wavy_media::footage::layer_footage_time(l, &frames, i, at - l.start, main.fps).hash(&mut h);
        }
    }
    h.finish()
}

#[cfg(test)]
mod tests {
    use super::*;


    /// A scene of 30 frames a second with one audio layer, its sound `pcm`.
    fn scene_with(path: &str, pcm: Vec<i16>) -> Scene {
        set_decoded_sound(path, pcm);
        let mut s = Scene::default();
        s.fps = 30;
        let mut l = Layer::new();
        l.kind = "audio".into();
        l.path = path.into();
        l.start = 0.0;
        l.duration = 300.0;
        s.layers.push(Arc::new(l));
        s
    }

    /// A sine at `hz` and `amplitude` (1 is full scale), `seconds` of it, both sides alike.
    fn sine(hz: f64, amplitude: f64, seconds: f64) -> Vec<i16> {
        let n = (seconds * RATE as f64) as usize;
        let mut pcm = Vec::with_capacity(n * 2);
        for i in 0..n {
            let v = (amplitude * 32767.0 * (2.0 * PI * hz * i as f64 / RATE as f64).sin()).round() as i16;
            pcm.push(v);
            pcm.push(v);
        }
        pcm
    }

    fn request(kind: i32) -> SoundRequest {
        SoundRequest {
            struct_size: std::mem::size_of::<SoundRequest>() as u32,
            kind,
            layer: -1,
            reserved: 0,
            offset: 0.0,
            span: 0.0,
            low_hz: 40.0,
            high_hz: 12000.0,
            range: 54.0,
            tilt: 0.0,
            fall: 0.0,
        }
    }

    #[test]
    fn a_sine_lights_the_band_it_lies_in() {
        let s = scene_with("check://sine-1k", sine(1000.0, 0.5, 4.0));
        let mut bands = [0.0f32; 24];
        let heard = measure_sound(&s, 30.0, &request(WFX_SOUND_SPECTRUM), &mut bands);
        assert_eq!(heard, 24);
        let loudest = bands.iter().enumerate().max_by(|a, b| a.1.partial_cmp(b.1).unwrap()).unwrap().0;
        // 24 bands spaced evenly in pitch from 40 Hz to 12 kHz: 1 kHz is at 0.4 of the way.
        let expected = (24.0 * (1000.0f64 / 40.0).ln() / (12000.0f64 / 40.0).ln()) as usize;
        assert_eq!(loudest, expected, "{bands:?}");
        // Half of full scale is -6 dB, over 54 dB of range: (54 - 6) / 54.
        assert!((bands[loudest] - 0.89).abs() < 0.03, "{}", bands[loudest]);
        assert!(bands[0] < 0.05 && bands[23] < 0.05, "{bands:?}");
        forget_decoded_sound("check://sine-1k");
    }

    #[test]
    fn the_wave_is_the_sound_and_the_level_is_how_loud() {
        let s = scene_with("check://sine-100", sine(100.0, 0.5, 2.0));
        let mut wave = [0.0f32; 64];
        let mut r = request(WFX_SOUND_WAVE);
        r.span = 0.01;
        assert_eq!(measure_sound(&s, 15.0, &r, &mut wave), 64);
        assert!(wave.iter().cloned().fold(0.0f32, |a, v| a.max(v.abs())) > 0.4);
        assert!(wave.iter().all(|v| v.abs() <= 0.5 + 1e-3), "{wave:?}");
        let mut level = [0.0f32; 1];
        let mut r = request(WFX_SOUND_LEVEL);
        r.span = 0.1;
        assert_eq!(measure_sound(&s, 15.0, &r, &mut level), 1);
        // A sine at half scale: -6 dB, (54 - 6) / 54.
        assert!((level[0] - 0.889).abs() < 0.02, "{}", level[0]);
        forget_decoded_sound("check://sine-100");
    }

    #[test]
    fn silence_where_nothing_sounds() {
        let s = scene_with("check://short", sine(440.0, 0.5, 1.0));
        let mut bands = [1.0f32; 8];
        // The sound is a second long; frame 120 is four seconds in.
        assert_eq!(measure_sound(&s, 120.0, &request(WFX_SOUND_SPECTRUM), &mut bands), 0);
        assert!(bands.iter().all(|&b| b == 0.0));
        // A layer that does not exist hears nothing.
        let mut r = request(WFX_SOUND_LEVEL);
        r.layer = 5;
        let mut one = [1.0f32; 1];
        assert_eq!(measure_sound(&s, 10.0, &r, &mut one), 0);
        assert_eq!(one[0], 0.0);
        forget_decoded_sound("check://short");
    }

    #[test]
    fn a_falling_peak_is_still_heard_after_the_sound_stops() {
        // A second of tone, then a second of nothing.
        let mut pcm = sine(1000.0, 0.8, 1.0);
        pcm.extend(std::iter::repeat(0i16).take(RATE as usize * 2));
        let s = scene_with("check://fall", pcm);
        let mut bare = [0.0f32; 16];
        let mut falling = [0.0f32; 16];
        let mut r = request(WFX_SOUND_SPECTRUM);
        // Frame 38 is 1.27 s in: well after the tone ends.
        measure_sound(&s, 38.0, &r, &mut bare);
        r.fall = 0.5;
        measure_sound(&s, 38.0, &r, &mut falling);
        let (a, b): (f32, f32) = (bare.iter().sum(), falling.iter().sum());
        assert!(b > a, "{a} {b}");
        forget_decoded_sound("check://fall");
    }

    #[test]
    fn a_moment_is_kept_by_the_outermost_scope() {
        let a = Scene::default();
        let b = Scene::default();
        assert!(current_moment().scene.is_null());
        {
            let _outer = SoundMomentScope::new(&a, 12.0);
            assert_eq!(current_moment().frame, 12.0);
            {
                // The same Main at another moment moves it.
                let _again = SoundMomentScope::new(&a, 13.5);
                assert_eq!(current_moment().frame, 13.5);
            }
            assert_eq!(current_moment().frame, 12.0);
            {
                // Another Main (a group's own) keeps the one round it.
                let _group = SoundMomentScope::new(&b, 99.0);
                assert_eq!(current_moment().frame, 12.0);
                assert!(std::ptr::eq(current_moment().scene, &a));
            }
        }
        assert!(current_moment().scene.is_null());
    }

    /// The real effects that draw the Main's sound, in the real renderer, over
    /// a song handed in: each draws what it hears -- something while the tone
    /// sounds, what it draws with nothing to hear after it and the fall of its
    /// peak -- at every frame through the raster cache, and a louder tone is
    /// another picture. Needs the packs (sh build.sh).
    #[test]
    #[ignore]
    fn the_effects_that_hear_draw_what_the_main_sounds_like() {
        use wavy_core::project::{slot, Json, Object};
        let folder = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../target/release/effects");
        let packs = Arc::new(crate::packs::Packs::load(&folder));
        // What each is set to, to listen: Pulse Rings' strength follows every audio
        // layer, Constellation pulses with the sound.
        let settings_of = |effect: &str| -> Object {
            let mut o = Object::new();
            match effect {
                "Pulse Rings" => o.insert("follow", Json::Integer(1)),
                "constellation" => o.insert("pulse", Json::Integer(300)),
                _ => {}
            }
            o
        };
        let scene_of = |effect: &str, tone: Option<(&str, f64)>| {
            let mut s = Scene::default();
            s.width = 256;
            s.height = 256;
            s.frames = 300;
            s.fps = 30;
            if let Some((path, amplitude)) = tone {
                // A second of 1 kHz, then a second of nothing.
                let mut pcm = sine(1000.0, amplitude, 1.0);
                pcm.extend(std::iter::repeat(0i16).take(RATE as usize * 2));
                set_decoded_sound(path, pcm);
                let mut a = Layer::new();
                a.kind = "audio".into();
                a.path = path.into();
                a.start = 0.0;
                a.duration = 300.0;
                s.layers.push(Arc::new(a));
            }
            let li = wavy_core::edit::add_layer(&mut s, "rect", &Default::default()).expect("a layer");
            let l = Arc::make_mut(&mut s.layers[li]);
            l.p[slot::SHAPE_WIDTH].base = 240.0;
            l.p[slot::SHAPE_HEIGHT].base = 240.0;
            l.applied_effects.insert(effect, Json::Bool(true));
            l.surface_effects.insert(effect, Json::Object(settings_of(effect)));
            s
        };
        // With WAVY_SHOTS set, the pictures are saved there too.
        let picture = |renderer: &mut crate::Renderer, effect: &str, s: &Scene, frame: f64| {
            let drawn = renderer.render(s, frame, 256, 256);
            if let Ok(folder) = std::env::var("WAVY_SHOTS") {
                let _ = drawn.save_png(std::path::Path::new(&folder).join(format!("{effect}-{}-{frame}.png", s.layers.len())));
            }
            drawn.data().to_vec()
        };
        for effect in ["Audio Visualizer", "Pulse Rings", "constellation"] {
            let e = packs.effect(effect).unwrap_or_else(|| panic!("{effect} is not in the packs at {folder:?}"));
            assert!(e.api.flags & wavy_sdk::WFX_HEARS_SOUND != 0, "{effect} does not say it hears");
            let mut renderer = crate::Renderer::new();
            renderer.set_packs(packs.clone());
            let deaf = scene_of(effect, None);
            let loud = scene_of(effect, Some(("check://hear-loud", 0.8)));
            let quiet = scene_of(effect, Some(("check://hear-quiet", 0.1)));
            let silence = picture(&mut renderer, effect, &deaf, 15.0);
            let loud_now = picture(&mut renderer, effect, &loud, 15.0);
            let quiet_now = picture(&mut renderer, effect, &quiet, 15.0);
            assert_ne!(loud_now, silence, "{effect}: the tone drew nothing");
            assert_ne!(loud_now, quiet_now, "{effect}: a quiet tone drew as a loud one");
            // Past the tone and the fall of its peak: what hearing nothing draws
            // at that moment, through a renderer that kept the picture it drew
            // while the tone sounded.
            let after = picture(&mut renderer, effect, &loud, 60.0);
            let mut fresh = crate::Renderer::new();
            fresh.set_packs(packs.clone());
            let nothing_then = picture(&mut fresh, effect, &deaf, 60.0);
            assert_eq!(after, nothing_then, "{effect}: the sound stopped but the picture went on");
            assert_eq!(picture(&mut renderer, effect, &loud, 15.0), loud_now, "{effect}: the first frame came back different");
            forget_decoded_sound("check://hear-loud");
            forget_decoded_sound("check://hear-quiet");
        }
    }

    #[test]
    fn the_sound_identity_follows_the_moment_and_the_songs() {
        let s = scene_with("check://identity", sine(220.0, 0.3, 1.0));
        let at_ten = sound_identity(&s, 10.0);
        assert_eq!(at_ten, sound_identity(&s, 10.0));
        assert_ne!(at_ten, sound_identity(&s, 11.0));
        let mut other = scene_with("check://identity", sine(220.0, 0.3, 1.0));
        Arc::make_mut(&mut other.layers[0]).audio_enabled = false;
        assert_ne!(at_ten, sound_identity(&other, 10.0));
        // Drawing a Main puts its moment in the place of the frame asked about.
        let _scope = SoundMomentScope::new(&s, 10.0);
        assert_eq!(at_ten, sound_identity(&s, 77.0));
        forget_decoded_sound("check://identity");
    }
}
