//! Lip sync from a voice and Auto Blink: a PNG-tuber's face (lip_sync.cpp and
//! the parts of main.cpp that key them).
//!
//! The mouth shape each frame of a song or a line of speech calls for --
//! closed, or the vowel being sung or said, A, I, U, E or O -- for a character
//! drawn with one picture per mouth. Each frame's sound is read the way
//! phoneticians read a vowel: by where the voice resonates, its first two
//! formants, found by linear prediction. A voice's size is taken out by its own
//! average, so a deep voice and a high one land on the same vowels. Quiet
//! stretches close the mouth. It reads a voice on its own best (a vocal stem);
//! over a whole mix it follows whatever sings loudest.

use std::f64::consts::PI;
use std::sync::Arc;

use crate::keys::{self, Ease};
use crate::project::{slot, Scene};
use crate::text_pose::Twister;

pub const CLOSED: usize = 0;
pub const A: usize = 1;
pub const I: usize = 2;
pub const U: usize = 3;
pub const E: usize = 4;
pub const O: usize = 5;
/// How many mouth shapes there are.
pub const SHAPES: usize = 6;

/// "Closed", "A", "I", "U", "E", "O".
pub fn shape_name(shape: usize) -> &'static str {
    ["Closed", "A", "I", "U", "E", "O"].get(shape).copied().unwrap_or("")
}

/// Linear prediction order: six resonances under 6 kHz.
const ORDER: usize = 12;
/// Samples read round each frame, at about 12 kHz: ~43 ms.
const WINDOW: usize = 512;

/// The vowels of one reference voice, Hz: where this reading finds its first
/// two formants. Those are the textbook ones -- A 750/1200, I 300/2200, U
/// 350/1350, E 480/1900, O 500/850 -- moved where linear prediction lands: a
/// low first formant reads high (a voice's spectrum rises into it, and between
/// harmonics the stronger one above pulls it up), I's by about 15 %, U's by
/// 8 %. Any voice is compared with them in log Hz, each less its own average,
/// so a deep voice and a high one read alike.
const REFERENCE: [(usize, f64, f64); 5] = [(A, 735.0, 1204.0), (I, 345.0, 2185.0), (U, 380.0, 1347.0), (E, 499.0, 1890.0), (O, 505.0, 864.0)];
/// The third formant of the open and the rounded back vowels, where it shows
/// in place of a second one that has merged with the first.
const THIRD_FORMANT: f64 = 2500.0;

fn reference_average() -> f64 {
    let sum: f64 = REFERENCE.iter().map(|r| r.1.ln() + r.2.ln()).sum();
    sum / (2 * REFERENCE.len()) as f64
}

/// What one frame was heard as: its loudness (RMS, 0..1) and its first two
/// formants in Hz (0 where none were found), and the shape before the
/// shortest-shape and lead rules.
#[derive(Clone, Copy, Debug, Default)]
pub struct Heard {
    pub heard: usize,
    pub level: f64,
    pub f1: f64,
    pub f2: f64,
}

#[derive(Clone, Copy, Debug)]
pub struct Settings {
    pub fps: f64,
    /// The mouth closes where the voice is this many dB under its loud parts.
    pub close_below_db: f64,
    /// A shape is held at least this many frames: shorter ones join a neighbour.
    pub shortest_frames: i32,
    /// The mouth moves this many frames before the sound, the way animators
    /// time it so the eye reads it in sync.
    pub lead_frames: i32,
}

impl Default for Settings {
    fn default() -> Settings {
        Settings { fps: 30.0, close_below_db: 24.0, shortest_frames: 2, lead_frames: 0 }
    }
}

/// The sound brought down to about 12 kHz -- formants lie under 4 kHz -- after
/// a windowed-sinc low-pass, so nothing above folds into what is read.
fn decimated(voice: &[f32], sample_rate: f64) -> (Vec<f64>, usize) {
    let factor = ((sample_rate / 12000.0).round() as i64).max(1) as usize;
    if factor == 1 {
        return (voice.iter().map(|&v| f64::from(v)).collect(), 1);
    }
    let half = 6 * factor;
    let taps = 2 * half + 1;
    let cutoff = 0.4 / factor as f64; // of the input rate: 0.8 of the new Nyquist
    let mut h = vec![0.0f64; taps];
    let mut sum = 0.0;
    for (n, v) in h.iter_mut().enumerate() {
        let x = n as f64 - half as f64;
        let sinc = if x == 0.0 { 2.0 * cutoff } else { (2.0 * PI * cutoff * x).sin() / (PI * x) };
        let blackman = 0.42 - 0.5 * (2.0 * PI * n as f64 / (taps - 1) as f64).cos() + 0.08 * (4.0 * PI * n as f64 / (taps - 1) as f64).cos();
        *v = sinc * blackman;
        sum += *v;
    }
    h.iter_mut().for_each(|v| *v /= sum);
    let size = voice.len() as i64;
    let count = size / factor as i64;
    let mut out = vec![0.0f64; count as usize];
    for (m, o) in out.iter_mut().enumerate() {
        let centre = (m * factor) as i64;
        let mut acc = 0.0;
        for (n, tap) in h.iter().enumerate() {
            let at = centre + n as i64 - half as i64;
            if at >= 0 && at < size {
                acc += tap * f64::from(voice[at as usize]);
            }
        }
        *o = acc;
    }
    (out, factor)
}

/// What lies under 150 Hz taken away -- a bass line, a kick, the hum of a
/// room -- twice over (a 4th-order Butterworth high-pass): no vowel's first
/// formant lies so low, and a mix's bass would hold the mouth open.
fn high_pass(x: &mut [f64], rate: f64) {
    let w0 = 2.0 * PI * 150.0 / rate;
    let alpha = w0.sin() / (2.0 * 0.5f64.sqrt());
    let c = w0.cos();
    let a0 = 1.0 + alpha;
    let (b0, b1, b2) = ((1.0 + c) / 2.0 / a0, -(1.0 + c) / a0, (1.0 + c) / 2.0 / a0);
    let (a1, a2) = (-2.0 * c / a0, (1.0 - alpha) / a0);
    for _ in 0..2 {
        let (mut x1, mut x2, mut y1, mut y2) = (0.0, 0.0, 0.0, 0.0);
        for v in x.iter_mut() {
            let y = b0 * *v + b1 * x1 + b2 * x2 - a1 * y1 - a2 * y2;
            x2 = x1;
            x1 = *v;
            y2 = y1;
            y1 = y;
            *v = y;
        }
    }
}

/// A complex number, enough for finding roots.
#[derive(Clone, Copy, Debug)]
struct C {
    re: f64,
    im: f64,
}

impl C {
    fn new(re: f64, im: f64) -> C {
        C { re, im }
    }
    fn polar(r: f64, theta: f64) -> C {
        C::new(r * theta.cos(), r * theta.sin())
    }
    fn abs(self) -> f64 {
        self.re.hypot(self.im)
    }
    fn arg(self) -> f64 {
        self.im.atan2(self.re)
    }
    fn mul(self, o: C) -> C {
        C::new(self.re * o.re - self.im * o.im, self.re * o.im + self.im * o.re)
    }
    fn sub(self, o: C) -> C {
        C::new(self.re - o.re, self.im - o.im)
    }
    fn add_real(self, r: f64) -> C {
        C::new(self.re + r, self.im)
    }
    fn div(self, o: C) -> C {
        let d = o.re * o.re + o.im * o.im;
        C::new((self.re * o.re + self.im * o.im) / d, (self.im * o.re - self.re * o.im) / d)
    }
}

/// The roots of z^p + a[1] z^(p-1) + ... + a[p], by Durand-Kerner: every root
/// at once, each moved by its own Newton-like step against the others.
fn polynomial_roots(a: &[f64; ORDER + 1]) -> Vec<C> {
    let mut z: Vec<C> = (0..ORDER).map(|k| C::polar(0.9, 2.0 * PI * k as f64 / ORDER as f64 + 0.4)).collect();
    for _ in 0..400 {
        let mut moved = 0.0f64;
        for i in 0..ORDER {
            let mut value = C::new(1.0, 0.0);
            let mut below = C::new(1.0, 0.0);
            for &coefficient in a.iter().skip(1) {
                value = value.mul(z[i]).add_real(coefficient);
            }
            for j in 0..ORDER {
                if j != i {
                    below = below.mul(z[i].sub(z[j]));
                }
            }
            if below.abs() < 1e-300 {
                below = C::new(1e-12, 0.0);
            }
            let step = value.div(below);
            z[i] = z[i].sub(step);
            moved = moved.max(step.abs());
        }
        if moved < 1e-11 {
            break;
        }
    }
    z
}

/// One frame's first two formants, Hz, from `w` (WINDOW samples at `rate`):
/// none where the voice has none to find.
fn formants(w: &[f64], rate: f64) -> Option<(f64, f64)> {
    let mut e = [0.0f64; WINDOW];
    for n in 0..WINDOW {
        let emphasised = w[n] - if n > 0 { 0.94 * w[n - 1] } else { 0.0 };
        e[n] = emphasised * (0.54 - 0.46 * (2.0 * PI * n as f64 / (WINDOW - 1) as f64).cos());
    }
    let mut r = [0.0f64; ORDER + 1];
    for (k, rk) in r.iter_mut().enumerate() {
        let mut acc = 0.0;
        for n in 0..WINDOW - k {
            acc += e[n] * e[n + k];
        }
        // A lag window widens each resonance a little, so a high voice's few
        // harmonics are not taken for resonances of their own.
        let lag = 2.0 * PI * 90.0 * k as f64 / rate;
        *rk = acc * (-0.5 * lag * lag).exp();
    }
    if r[0] <= 1e-12 {
        return None;
    }
    // A noise floor 20 dB under the voice: a clean, steady voice's harmonics
    // are not fitted as resonances of their own.
    r[0] *= 1.01;
    // Levinson-Durbin.
    let mut a = [0.0f64; ORDER + 1];
    a[0] = 1.0;
    let mut error = r[0];
    for i in 1..=ORDER {
        let mut acc = r[i];
        for j in 1..i {
            acc += a[j] * r[i - j];
        }
        let k = -acc / error;
        let before = a;
        for j in 1..i {
            a[j] = before[j] + k * before[i - j];
        }
        a[i] = k;
        error *= 1.0 - k * k;
        if error <= 0.0 {
            return None;
        }
    }
    let mut found: Vec<(f64, f64)> = Vec::new(); // frequency, bandwidth
    for z in polynomial_roots(&a) {
        if z.im <= 1e-9 {
            continue;
        }
        let frequency = z.arg() * rate / (2.0 * PI);
        let bandwidth = -z.abs().max(1e-9).ln() * rate / PI;
        if frequency > 180.0 && frequency < rate / 2.0 - 300.0 && bandwidth < 700.0 {
            found.push((frequency, bandwidth));
        }
    }
    found.sort_by(|x, y| x.partial_cmp(y).unwrap_or(std::cmp::Ordering::Equal));
    let (mut f1, mut f2) = (0.0, 0.0);
    for candidate in &found {
        if f1 == 0.0 {
            if (200.0..=1300.0).contains(&candidate.0) {
                f1 = candidate.0;
            }
        } else if candidate.0 >= f1 + 180.0 && candidate.0 <= 3600.0 {
            f2 = candidate.0;
            break;
        }
    }
    (f1 > 0.0 && f2 > 0.0).then_some((f1, f2))
}

/// Which shape's picture shows a shape, given which shapes have one (`has`):
/// the shape itself, else the vowel nearest it -- I and E, U and O stand in for
/// each other, A for any -- else any open mouth there is. None when nothing can
/// (the closed mouth with no picture: the face's own shows).
pub fn mouth_stand_in(shape: i32, has: &[bool; SHAPES]) -> Option<usize> {
    if shape < 0 || shape as usize >= SHAPES {
        return None;
    }
    let shape = shape as usize;
    if has[shape] {
        return Some(shape);
    }
    if shape == CLOSED {
        return None;
    }
    let order: [[usize; 4]; SHAPES] = [[0, 0, 0, 0], [O, E, U, I], [E, A, U, O], [O, A, I, E], [I, A, O, U], [U, A, E, I]];
    order[shape].into_iter().find(|&other| has[other])
}

/// One shape a frame for `frames` frames. `voice` is mono, -1..1, at
/// `sample_rate`; sample 0 is the start of frame 0. The detail of each frame
/// too, for a look at what was heard.
pub fn shapes(voice: &[f32], sample_rate: f64, frames: i32, settings: &Settings) -> (Vec<usize>, Vec<Heard>) {
    let frames = frames.max(0) as usize;
    let mut out = vec![CLOSED; frames];
    if frames == 0 || sample_rate <= 0.0 || settings.fps <= 0.0 {
        return (out, Vec::new());
    }
    let (mut low, factor) = decimated(voice, sample_rate);
    let rate = sample_rate / factor as f64;
    high_pass(&mut low, rate);
    let mut heard = vec![Heard::default(); frames];
    let mut found = vec![false; frames];
    let mut window = [0.0f64; WINDOW];
    for f in 0..frames {
        let first = ((f as f64 + 0.5) / settings.fps * rate).round() as i64 - (WINDOW / 2) as i64;
        let mut energy = 0.0;
        for (n, w) in window.iter_mut().enumerate() {
            let at = first + n as i64;
            *w = if at >= 0 && (at as usize) < low.len() { low[at as usize] } else { 0.0 };
            energy += *w * *w;
        }
        let frame = &mut heard[f];
        frame.level = (energy / WINDOW as f64).sqrt();
        if frame.level > 1e-4 {
            if let Some((f1, f2)) = formants(&window, rate) {
                frame.f1 = f1;
                frame.f2 = f2;
                found[f] = true;
            }
        }
    }
    // Closed where the voice is far under its loud parts.
    let mut levels: Vec<f64> = heard.iter().map(|h| h.level).filter(|&l| l > 1e-4).collect();
    let mut loud = 0.0;
    if !levels.is_empty() {
        levels.sort_by(|x, y| x.partial_cmp(y).unwrap_or(std::cmp::Ordering::Equal));
        loud = levels[((levels.len() - 1) as f64 * 0.95) as usize];
    }
    let gate = (loud * 10f64.powf(-settings.close_below_db.max(0.0) / 20.0)).max(1e-4);
    // The voice's own average, over the frames it sounds in: the middle 80 %.
    let mut averages: Vec<f64> = (0..frames).filter(|&f| found[f] && heard[f].level >= gate).map(|f| (heard[f].f1.ln() + heard[f].f2.ln()) / 2.0).collect();
    let mut average = reference_average();
    if !averages.is_empty() {
        averages.sort_by(|x, y| x.partial_cmp(y).unwrap_or(std::cmp::Ordering::Equal));
        let cut = averages.len() / 10;
        let middle = &averages[cut..averages.len() - cut];
        average = middle.iter().sum::<f64>() / (averages.len() - 2 * cut) as f64;
    }
    let reference = reference_average();
    // -1: open, but no vowel to read: a neighbour's.
    let mut raw = vec![CLOSED as i32; frames];
    for f in 0..frames {
        let frame = heard[f];
        if frame.level < gate {
            continue;
        }
        if !found[f] {
            raw[f] = -1;
            continue;
        }
        let x = frame.f1.ln() - average;
        let y = frame.f2.ln() - average;
        let mut best = 1e300;
        for &(shape, rf1, rf2) in &REFERENCE {
            let dx = x - (rf1.ln() - reference);
            let dy = y - (rf2.ln() - reference);
            let mut distance = dx * dx + dy * dy;
            // A vowel whose two formants lie close (A, O) may show them as one,
            // half-way between in log Hz, when a high voice has no harmonic to
            // tell them apart; its next resonance is then the third, far above.
            if rf2 < 2.0 * rf1 && frame.f2 > 2.2 * frame.f1 {
                let merged = x - (0.5 * (rf1.ln() + rf2.ln()) - reference);
                let third = y - (THIRD_FORMANT.ln() - reference);
                distance = distance.min(merged * merged + third * third + 0.03);
            }
            if distance < best {
                best = distance;
                raw[f] = shape as i32;
            }
        }
    }
    // An open frame with no vowel takes the nearest frame's that has one, A
    // when none is near.
    for f in 0..frames {
        if raw[f] != -1 {
            continue;
        }
        let mut pick = A as i32;
        for reach in 1..=4usize {
            if f >= reach && raw[f - reach] > CLOSED as i32 {
                pick = raw[f - reach];
                break;
            }
            if f + reach < frames && raw[f + reach] > CLOSED as i32 {
                pick = raw[f + reach];
                break;
            }
        }
        raw[f] = pick;
    }
    for f in 0..frames {
        heard[f].heard = raw[f] as usize;
    }
    // A lone frame between two the same is read as they are.
    let mut steady = raw.clone();
    for f in 1..frames.saturating_sub(1) {
        if raw[f - 1] == raw[f + 1] && raw[f] != raw[f - 1] {
            steady[f] = raw[f - 1];
        }
    }
    // Shapes shorter than the shortest join the longer neighbour, the shortest first.
    struct Run {
        shape: i32,
        start: usize,
        length: usize,
    }
    let mut runs: Vec<Run> = Vec::new();
    for (f, &shape) in steady.iter().enumerate() {
        match runs.last_mut() {
            Some(last) if last.shape == shape => last.length += 1,
            _ => runs.push(Run { shape, start: f, length: 1 }),
        }
    }
    let shortest = settings.shortest_frames.max(1) as usize;
    while runs.len() > 1 {
        let mut pick = runs.len();
        for i in 0..runs.len() {
            if runs[i].length < shortest && (pick == runs.len() || runs[i].length < runs[pick].length) {
                pick = i;
            }
        }
        if pick == runs.len() {
            break;
        }
        let into = if pick == 0 {
            1
        } else if pick + 1 == runs.len() {
            pick - 1
        } else if runs[pick - 1].length >= runs[pick + 1].length {
            pick - 1
        } else {
            pick + 1
        };
        let start = runs[pick].start.min(runs[into].start);
        runs[into].length += runs[pick].length;
        runs[into].start = start;
        runs.remove(pick);
        // Neighbours that now show the same shape are one.
        let mut i = 1;
        while i < runs.len() {
            if runs[i].shape == runs[i - 1].shape {
                runs[i - 1].length += runs[i].length;
                runs.remove(i);
            } else {
                i += 1;
            }
        }
    }
    let mut settled = vec![CLOSED; frames];
    for run in &runs {
        for f in run.start..(run.start + run.length).min(frames) {
            settled[f] = run.shape.max(0) as usize;
        }
    }
    let lead = settings.lead_frames.max(0) as usize;
    for f in 0..frames {
        out[f] = settled[(f + lead).min(frames - 1)];
    }
    (out, heard)
}

/// Of `among`, the layer whose name says it is the mouth for `shape` -- "Mouth
/// A", "mouth_closed", "MouthO", "O" -- one that says "mouth" as well before
/// one that does not, the first of those that tie. None when no name says so.
pub fn mouth_layer_guess(scene: &Scene, shape: usize, among: &[usize]) -> Option<usize> {
    const WORDS: [&[&str]; SHAPES] = [
        &["closed", "close", "shut", "rest", "neutral", "idle", "mm", "m", "x", "tutup"],
        &["a", "ah", "aa", "open", "buka"],
        &["i", "ee", "ii"],
        &["u", "oo", "uu"],
        &["e", "eh"],
        &["o", "oh"],
    ];
    const MOUTH_WORDS: [&str; 8] = ["mouth", "mouths", "mulut", "kuchi", "lip", "lips", "mund", "boca"];
    if shape >= SHAPES {
        return None;
    }
    let mut best = None;
    let mut best_score = 0;
    for &index in among {
        let Some(l) = scene.layers.get(index) else { continue };
        // "MouthA" is "Mouth A": a capital after a small letter starts a word.
        let name = l.name.to_string();
        let mut spaced = String::new();
        let mut before: Option<char> = None;
        for c in name.chars() {
            if c.is_ascii_uppercase() && before.is_some_and(|b| b.is_ascii_lowercase()) {
                spaced.push(' ');
            }
            spaced.push(c);
            before = Some(c);
        }
        let (mut named, mut mouth) = (false, false);
        for word in spaced.to_lowercase().split(|c: char| !(c.is_ascii_lowercase() || c.is_ascii_digit())).filter(|w| !w.is_empty()) {
            named = named || WORDS[shape].contains(&word);
            mouth = mouth || MOUTH_WORDS.contains(&word);
        }
        let score = if named { if mouth { 2 } else { 1 } } else { 0 };
        if score > best_score {
            best = Some(index);
            best_score = score;
        }
    }
    best
}

/// How loud each of `frames` frames is, as the loudness way hears it: the root
/// of the mean square over each frame's own span, from `sound` (mono, 48 kHz,
/// from the sample the first frame starts at), `heard` saying which frames had
/// any sound. The loud parts read as 1, whatever the level of the file.
pub fn loudness_states(loud: &[f64], count: usize, sensitivity: f64, hold: i32, lead: i32) -> Vec<usize> {
    let mut sorted = loud.to_vec();
    sorted.sort_by(|x, y| x.partial_cmp(y).unwrap_or(std::cmp::Ordering::Equal));
    let reference = if sorted.is_empty() { 1e-6 } else { sorted[((sorted.len() - 1) as f64 * 0.95) as usize].max(1e-6) };
    let quiet = 0.15; // below this the mouth is shut
    let mut states = vec![0usize; loud.len()];
    let (mut shown, mut since) = (0usize, hold);
    for (i, &l) in loud.iter().enumerate() {
        let x = (l / reference * sensitivity).clamp(0.0, 1.0);
        let wanted = if x < quiet { 0 } else { (count - 1).min(1 + ((x - quiet) / (1.0 - quiet) * (count - 1) as f64) as usize) };
        // A mouth stays for `hold` frames before the next may take its place.
        if wanted != shown && since >= hold.max(1) {
            shown = wanted;
            since = 0;
        }
        since += 1;
        states[i] = shown;
    }
    // Ahead of the sound by `lead` frames: what the eye reads as in time with it.
    if lead > 0 {
        let len = states.len();
        let copy = states.clone();
        for i in 0..len {
            states[i] = copy[(len - 1).min(i + lead as usize)];
        }
    }
    states
}

/// Each of `layers` (None: none) shown -- Opacity 100% -- on the frames whose
/// state is its place in the list, and hidden on the others, from Main frame
/// `first` on: a held keyframe wherever it changes, the layer's own Opacity
/// keyframes gone. How many changes of state there are.
pub fn key_shown_states(scene: &mut Scene, layers: &[Option<usize>], states: &[i32], first: i32) -> usize {
    let changes = states.windows(2).filter(|w| w[0] != w[1]).count();
    for (place, layer) in layers.iter().enumerate() {
        let Some(index) = layer.filter(|&i| i < scene.layers.len()) else { continue };
        let l = Arc::make_mut(&mut scene.layers[index]);
        let start = l.start;
        l.p[slot::OPACITY].keys.edit(|list| {
            list.clear();
            let mut was = -1;
            for (i, &state) in states.iter().enumerate() {
                let shown = i32::from(state == place as i32);
                if shown == was {
                    continue;
                }
                let t = f64::from(first) + i as f64 - start;
                keys::set(list, t, f64::from(shown));
                for k in list.keys_mut() {
                    if (k.frame - t).abs() < 1e-9 {
                        k.ease = Ease { kind: keys::KIND_HOLD, name: 0 };
                        k.custom = false;
                    }
                }
                was = shown;
            }
        });
    }
    changes
}

/// When eyes blink, frame by frame from Main frame `first` to `last`: 0 open, 1
/// shut, 2 half shut -- a blink every `every_from` to `every_to` seconds, never
/// on a steady beat, shut for `shut_frames` frames (half shut a frame either
/// side, with `rims`), and now and then a blink twice. The same seed, the same
/// blinks; the second is how many.
pub fn blink_states(first: i32, last: i32, fps: i32, every_from: f64, every_to: f64, shut_frames: i32, rims: bool, seed: u32) -> (Vec<i32>, usize) {
    let every_from = every_from.max(0.2);
    let every_to = every_to.max(every_from);
    let shut_frames = shut_frames.max(1);
    let mut random = Twister::seeded(seed);
    let wait = |random: &mut Twister| ((every_from + (every_to - every_from) * random.double()) * f64::from(fps)).round() as i32;
    let mut states = vec![0i32; (last - first + 1).max(0) as usize];
    let edge = i32::from(rims);
    let mut blinks = 0;
    let span = edge * 2 + shut_frames;
    let mut at = first + wait(&mut random) / 2 + 1;
    while at + span <= last {
        let mut twice = if random.double() < 0.15 { 2 } else { 1 };
        let mut b = at;
        while twice > 0 && b + span <= last {
            twice -= 1;
            for k in 0..span {
                let rim = edge != 0 && (k == 0 || k == span - 1);
                states[(b + k - first) as usize] = if rim { 2 } else { 1 };
            }
            blinks += 1;
            b += span + 2.max(fps / 10);
        }
        at = b + wait(&mut random);
    }
    (states, blinks)
}

/// Layer > Auto Blink: a blink every few seconds, never on a steady beat -- the
/// shut eyes shown for `shut_frames` frames (with a half-shut picture, if there
/// is one, a frame either side), the open eyes hidden meanwhile, and now and
/// then a blink twice. `open` and `half` may be none. Over the shut eyes' time;
/// held Opacity keyframes replace the layers' own. The same seed, the same
/// blinks. How many blinks.
pub fn auto_blink(scene: &mut Scene, shut: usize, open: Option<usize>, half: Option<usize>, every_from: f64, every_to: f64, shut_frames: i32, seed: u32) -> usize {
    let Some(eyes) = scene.layers.get(shut) else { return 0 };
    let fps = scene.fps.max(1);
    let first = eyes.start.floor().max(0.0) as i32;
    let last = (f64::from(scene.frames)).min((eyes.start + eyes.duration).ceil()) as i32 - 1;
    if last < first {
        return 0;
    }
    let (states, blinks) = blink_states(first, last, fps, every_from, every_to, shut_frames, half.is_some(), seed);
    key_shown_states(scene, &[open, Some(shut), half], &states, first);
    blinks
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::project::Layer;

    /// A voice: a pulse train at `pitch` Hz through a resonator at each of
    /// `formants` (their bandwidth 90 Hz), for `seconds`, at 48 kHz.
    fn voice(pitch: f64, formants: &[f64], seconds: f64, level: f64) -> Vec<f32> {
        let rate = 48000.0;
        let count = (seconds * rate) as usize;
        let mut x = vec![0.0f64; count];
        let period = (rate / pitch) as usize;
        for n in (0..count).step_by(period) {
            x[n] = 1.0;
        }
        for &f in formants {
            let r = (-PI * 90.0 / rate).exp();
            let (a1, a2) = (-2.0 * r * (2.0 * PI * f / rate).cos(), r * r);
            let (mut y1, mut y2) = (0.0, 0.0);
            for v in x.iter_mut() {
                let y = *v - a1 * y1 - a2 * y2;
                y2 = y1;
                y1 = y;
                *v = y;
            }
        }
        let peak = x.iter().fold(0.0f64, |m, v| m.max(v.abs())).max(1e-9);
        x.into_iter().map(|v| (v / peak * level) as f32).collect()
    }

    #[test]
    fn a_silent_voice_keeps_the_mouth_shut() {
        let (shapes, _) = shapes(&vec![0.0; 48000], 48000.0, 30, &Settings::default());
        assert_eq!(shapes, vec![CLOSED; 30]);
        let (none, _) = shapes_of_nothing();
        assert!(none.is_empty());
    }

    fn shapes_of_nothing() -> (Vec<usize>, Vec<Heard>) {
        shapes(&[], 48000.0, 0, &Settings::default())
    }

    #[test]
    fn a_voice_is_read_as_the_vowel_it_sings() {
        // A voice is read against its own average, so it takes a run of vowels,
        // as speech has: each sung for 0.4 s (12 frames).
        let vowels = [(A, 750.0, 1200.0), (I, 300.0, 2200.0), (U, 350.0, 1350.0), (E, 480.0, 1900.0), (O, 500.0, 850.0)];
        let mut sound = Vec::new();
        for &(_, f1, f2) in &vowels {
            sound.extend(voice(120.0, &[f1, f2, 3200.0], 0.4, 0.5));
        }
        let (read, _) = shapes(&sound, 48000.0, 60, &Settings::default());
        for (n, &(shape, _, _)) in vowels.iter().enumerate() {
            let right = read[n * 12 + 2..n * 12 + 10].iter().filter(|&&s| s == shape).count();
            assert!(right >= 6, "{}: only {right} of 8 frames read {read:?}", shape_name(shape));
        }
    }

    #[test]
    fn a_quiet_stretch_closes_the_mouth_and_a_short_shape_joins_a_neighbour() {
        let mut sound = voice(120.0, &[750.0, 1200.0, 3200.0], 0.5, 0.5);
        sound.extend(vec![0.0f32; 24000]);
        let (read, detail) = shapes(&sound, 48000.0, 30, &Settings::default());
        assert!(read[2..12].iter().all(|&s| s == A), "{read:?}");
        assert!(read[17..].iter().all(|&s| s == CLOSED), "{read:?}");
        assert!(detail[5].level > detail[25].level);
        // The mouth moves ahead of the sound by the lead.
        let lead = Settings { lead_frames: 3, ..Settings::default() };
        let (early, _) = shapes(&sound, 48000.0, 30, &lead);
        let end = read.iter().rposition(|&s| s == A).unwrap();
        let end_early = early.iter().rposition(|&s| s == A).unwrap();
        assert_eq!(end_early + 3, end, "{read:?} / {early:?}");
    }

    #[test]
    fn a_shape_with_no_picture_borrows_the_nearest() {
        let mut has = [false; SHAPES];
        has[CLOSED] = true;
        has[A] = true;
        has[O] = true;
        assert_eq!(mouth_stand_in(U as i32, &has), Some(O));
        assert_eq!(mouth_stand_in(I as i32, &has), Some(A));
        assert_eq!(mouth_stand_in(E as i32, &has), Some(A));
        assert_eq!(mouth_stand_in(A as i32, &has), Some(A));
        has[CLOSED] = false;
        assert_eq!(mouth_stand_in(CLOSED as i32, &has), None);
        assert_eq!(mouth_stand_in(-1, &has), None);
    }

    #[test]
    fn mouths_are_guessed_from_their_names() {
        let mut s = Scene::default();
        for name in ["Face", "Mouth A", "mouth_closed", "MouthO", "O", "mouth i"] {
            let mut l = Layer::new();
            l.name = name.into();
            s.layers.push(Arc::new(l));
        }
        let all: Vec<usize> = (0..s.layers.len()).collect();
        assert_eq!(mouth_layer_guess(&s, A, &all), Some(1));
        assert_eq!(mouth_layer_guess(&s, CLOSED, &all), Some(2));
        // "MouthO" and "O" both say O; the one that says mouth too wins.
        assert_eq!(mouth_layer_guess(&s, O, &all), Some(3));
        assert_eq!(mouth_layer_guess(&s, I, &all), Some(5));
        assert_eq!(mouth_layer_guess(&s, U, &all), None);
        assert_eq!(mouth_layer_guess(&s, E, &all), None);
    }

    #[test]
    fn the_loudness_way_opens_wider_with_the_voice_and_holds_each_mouth() {
        let loud = [0.0, 0.0, 0.2, 0.4, 0.6, 1.0, 1.0, 0.0, 0.0];
        let states = loudness_states(&loud, 3, 1.0, 1, 0);
        assert_eq!(states[0], 0);
        assert_eq!(states[5], 2);
        assert_eq!(states[8], 0);
        assert!(states[3] >= 1);
        // Held two frames at least: a mouth that has just changed stays.
        let held = loudness_states(&[0.0, 1.0, 0.0, 1.0, 0.0, 0.0], 2, 1.0, 2, 0);
        assert_eq!(held, vec![0, 1, 1, 1, 0, 0]);
        // Ahead by one frame.
        let ahead = loudness_states(&[0.0, 0.0, 1.0, 1.0, 0.0], 2, 1.0, 1, 1);
        assert_eq!(ahead, vec![0, 1, 1, 0, 0]);
    }

    fn two_layers() -> Scene {
        let mut s = Scene { fps: 30, frames: 600, ..Scene::default() };
        for name in ["Shut", "Open", "Half"] {
            let mut l = Layer::new();
            l.name = name.into();
            l.duration = 600.0;
            s.layers.push(Arc::new(l));
        }
        s
    }

    #[test]
    fn blinks_come_by_the_seed_and_never_on_a_steady_beat() {
        let (a, blinks_a) = blink_states(0, 599, 30, 2.0, 5.0, 3, true, 7);
        let (b, blinks_b) = blink_states(0, 599, 30, 2.0, 5.0, 3, true, 7);
        assert_eq!((&a, blinks_a), (&b, blinks_b), "the same seed, the same blinks");
        let (c, _) = blink_states(0, 599, 30, 2.0, 5.0, 3, true, 8);
        assert_ne!(a, c);
        assert!(blinks_a >= 3 && blinks_a <= 12, "{blinks_a}");
        // A blink is half, shut x3, half.
        let first = a.iter().position(|&s| s != 0).unwrap();
        assert_eq!(&a[first..first + 5], &[2, 1, 1, 1, 2]);
        // Without a half-shut picture there are no rims.
        let (plain, _) = blink_states(0, 599, 30, 2.0, 5.0, 3, false, 7);
        assert!(!plain.contains(&2));
        assert!(plain.iter().filter(|&&s| s == 1).count() >= 9);
        // Between blinks at least `every_from` seconds pass, a double blink apart.
        let mut starts = Vec::new();
        for i in 1..a.len() {
            if a[i] == 2 && a[i - 1] == 0 {
                starts.push(i);
            }
        }
        assert!(starts.windows(2).all(|w| w[1] - w[0] >= 8), "{starts:?}");
    }

    #[test]
    fn auto_blink_keys_held_opacity_that_swaps_the_pictures() {
        let mut s = two_layers();
        let blinks = auto_blink(&mut s, 0, Some(1), Some(2), 2.0, 5.0, 3, 11);
        assert!(blinks >= 3, "{blinks}");
        let value = |li: usize, t: f64| s.layers[li].p[slot::OPACITY].keyed_at(t);
        let (states, _) = blink_states(0, 599, 30, 2.0, 5.0, 3, true, 11);
        for (f, &state) in states.iter().enumerate() {
            let want = |place: i32| f64::from(i32::from(state == place));
            // open 0, shut 1, half 2.
            assert_eq!(value(1, f as f64), want(0), "open at {f}");
            assert_eq!(value(0, f as f64), want(1), "shut at {f}");
            assert_eq!(value(2, f as f64), want(2), "half at {f}");
        }
        // Held keys, one where each changes.
        let keys = s.layers[0].p[slot::OPACITY].keys.keys();
        assert!(keys.iter().all(|k| k.ease.kind == keys::KIND_HOLD));
        assert_eq!(keys.len(), 1 + states.windows(2).filter(|w| (w[0] == 1) != (w[1] == 1)).count());
    }

    #[test]
    fn a_blink_that_does_not_fit_in_the_eyes_time_is_not_made() {
        let mut s = two_layers();
        Arc::make_mut(&mut s.layers[0]).duration = 5.0;
        assert_eq!(auto_blink(&mut s, 0, None, None, 2.0, 5.0, 3, 1), 0);
        assert_eq!(auto_blink(&mut s, 9, None, None, 2.0, 5.0, 3, 1), 0);
    }
}
