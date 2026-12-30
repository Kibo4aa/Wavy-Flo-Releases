//! What Layer > Audio's commands measure of the layers' sound
//! (sound_analysis.cpp): how loud it is, where voices are heard, how two
//! recordings line up, and steady noise under a voice turned down.

use std::io::Write;

use wavy_core::project::frame::Frames;
use wavy_core::project::{Layer, Scene};
use wavy_media::audio::layer_gains;

use crate::sound::{decoded_sound, mix_sound, round64};

const RATE: i64 = 48000;
const PI: f64 = std::f64::consts::PI;

fn heard_kind(l: &Layer) -> bool {
    (l.kind == "audio" || l.kind == "video") && !l.path.to_string().is_empty()
}

/// A layer's sound as a render mixes it: its loudest sample (1 is full scale)
/// and its loudness in LUFS (ITU-R BS.1770, gated), -inf when too quiet.
#[derive(Clone, Copy, Debug)]
pub struct SoundMeasure {
    pub peak: f64,
    pub loudness: f64,
}

#[derive(Clone, Copy)]
struct Biquad {
    b0: f64,
    b1: f64,
    b2: f64,
    a1: f64,
    a2: f64,
    z1: f64,
    z2: f64,
}

impl Biquad {
    fn run(&mut self, x: f64) -> f64 {
        let y = self.b0 * x + self.z1;
        self.z1 = self.b1 * x - self.a1 * y + self.z2;
        self.z2 = self.b2 * x - self.a2 * y;
        y
    }
}

/// Measured over the stretch of the Main it plays, at its Audio Levels;
/// None when it has no sound there.
pub fn measure_layer_sound(s: &Scene, frames: &Frames, layer: usize) -> Option<SoundMeasure> {
    let l = s.layers.get(layer)?;
    if s.fps <= 0 || !heard_kind(l) || !(l.duration > 0.0) {
        return None;
    }
    let fps = f64::from(s.fps);
    let begin = round64(l.start.max(0.0) * RATE as f64 / fps);
    let end = round64((l.start + l.duration) * RATE as f64 / fps);
    if end <= begin {
        return None;
    }
    // K-weighting at 48 kHz: the head's high shelf, then a high pass.
    let mut shelf_left = Biquad { b0: 1.53512485958697, b1: -2.69169618940638, b2: 1.19839281085285, a1: -1.69065929318241, a2: 0.73248077421585, z1: 0.0, z2: 0.0 };
    let mut pass_left = Biquad { b0: 1.0, b1: -2.0, b2: 1.0, a1: -1.99004745483398, a2: 0.99007225036621, z1: 0.0, z2: 0.0 };
    let (mut shelf_right, mut pass_right) = (shelf_left, pass_left);
    let step = RATE / 10;
    let mut steps: Vec<f64> = Vec::new();
    let (mut peak, mut in_step, mut counted, mut sounded) = (0.0f64, 0.0f64, 0i64, false);
    let mut sum: Vec<i64> = Vec::new();
    let mut at = begin;
    while at < end {
        let count = RATE.min(end - at);
        sum.clear();
        sum.resize(count as usize * 2, 0);
        sounded = mix_sound(s, frames, layer as i32, at, count, &mut sum) || sounded;
        let gains = layer_gains(s, frames, layer, at, count);
        for n in 0..count as usize {
            let gain = gains.as_ref().map_or(1.0, |g| g[n]);
            let left = sum[n * 2] as f64 * gain / 32768.0;
            let right = sum[n * 2 + 1] as f64 * gain / 32768.0;
            peak = peak.max(left.abs()).max(right.abs());
            let weighted_left = pass_left.run(shelf_left.run(left));
            let weighted_right = pass_right.run(shelf_right.run(right));
            in_step += weighted_left * weighted_left + weighted_right * weighted_right;
            counted += 1;
            if counted == step {
                steps.push(in_step / step as f64);
                in_step = 0.0;
                counted = 0;
            }
        }
        at += RATE;
    }
    if !sounded || peak <= 0.0 {
        return None;
    }
    if counted > 0 || steps.is_empty() {
        steps.push(in_step / counted.max(1) as f64);
    }
    let loudness_of = |mean_square: f64| -0.691 + 10.0 * mean_square.max(1e-30).log10();
    // 400 ms blocks, one every 100 ms.
    let mut blocks: Vec<f64> = steps.windows(4).map(|w| (w[0] + w[1] + w[2] + w[3]) / 4.0).collect();
    if blocks.is_empty() {
        let mut all = 0.0;
        for v in &steps {
            all += v;
        }
        blocks.push(all / steps.len() as f64);
    }
    let gated = |above: f64| {
        let (mut total, mut kept) = (0.0, 0);
        for &z in &blocks {
            if loudness_of(z) > above {
                total += z;
                kept += 1;
            }
        }
        if kept > 0 {
            total / f64::from(kept)
        } else {
            -1.0
        }
    };
    let mut measured = SoundMeasure { peak, loudness: f64::NEG_INFINITY };
    let loud = gated(-70.0);
    if loud > 0.0 {
        let relative = gated((loudness_of(loud) - 10.0).max(-70.0));
        measured.loudness = loudness_of(if relative > 0.0 { relative } else { loud });
    }
    Some(measured)
}

/// Where `voices` are heard louder than `threshold_db`, in frames of the Main:
/// gaps under `bridge_seconds` closed, anything under 60 ms left out.
pub fn voice_stretches(s: &Scene, frames: &Frames, voices: &[usize], threshold_db: f64, bridge_seconds: f64) -> Vec<(f64, f64)> {
    let mut found = Vec::new();
    if s.fps <= 0 {
        return found;
    }
    let fps = f64::from(s.fps);
    let step = RATE / 50; // 20 ms
    let least = 10f64.powf(threshold_db.clamp(-120.0, 0.0) / 10.0);
    let mut heard: Vec<bool> = Vec::new();
    let mut sum: Vec<i64> = Vec::new();
    for &voice in voices {
        let Some(l) = s.layers.get(voice) else { continue };
        if !heard_kind(l) || !(l.duration > 0.0) {
            continue;
        }
        let begin = round64(l.start.max(0.0) * RATE as f64 / fps) / step * step;
        let end = round64((l.start + l.duration) * RATE as f64 / fps);
        let mut second = begin;
        while second < end {
            let count = RATE.min(end - second);
            sum.clear();
            sum.resize(count as usize * 2, 0);
            if mix_sound(s, frames, voice as i32, second, count, &mut sum) {
                let gains = layer_gains(s, frames, voice, second, count);
                let mut from = 0;
                while from < count {
                    let until = count.min(from + step);
                    let mut power = 0.0;
                    for n in from..until {
                        let n = n as usize;
                        let gain = gains.as_ref().map_or(1.0, |g| g[n]);
                        let mono = (sum[n * 2] + sum[n * 2 + 1]) as f64 * 0.5 * gain / 32768.0;
                        power += mono * mono;
                    }
                    if power / step as f64 >= least {
                        let which = ((second + from) / step) as usize;
                        if heard.len() <= which {
                            heard.resize(which + 1, false);
                        }
                        heard[which] = true;
                    }
                    from += step;
                }
            }
            second += RATE;
        }
    }
    let bridge = (bridge_seconds.clamp(0.0, 60.0) * 50.0).round() as i64;
    let mut runs: Vec<(i64, i64)> = Vec::new();
    let mut i = 0;
    while i < heard.len() {
        if !heard[i] {
            i += 1;
            continue;
        }
        let mut j = i;
        while j < heard.len() && heard[j] {
            j += 1;
        }
        match runs.last_mut() {
            Some(last) if i as i64 - last.1 < bridge => last.1 = j as i64,
            _ => runs.push((i as i64, j as i64)),
        }
        i = j;
    }
    for (from, to) in runs {
        if to - from >= 3 {
            found.push(((from * step) as f64 * fps / RATE as f64, (to * step) as f64 * fps / RATE as f64));
        }
    }
    found
}

#[derive(Clone, Copy, Default)]
struct C {
    re: f64,
    im: f64,
}

impl C {
    fn new(re: f64, im: f64) -> C {
        C { re, im }
    }
    fn mul(self, o: C) -> C {
        C::new(self.re * o.re - self.im * o.im, self.re * o.im + self.im * o.re)
    }
    fn add(self, o: C) -> C {
        C::new(self.re + o.re, self.im + o.im)
    }
    fn sub(self, o: C) -> C {
        C::new(self.re - o.re, self.im - o.im)
    }
    fn scale(self, by: f64) -> C {
        C::new(self.re * by, self.im * by)
    }
    fn conj(self) -> C {
        C::new(self.re, -self.im)
    }
    fn norm(self) -> f64 {
        self.re * self.re + self.im * self.im
    }
}

/// In place, a power-of-two length; `inverse` divides by the length too.
fn transform(a: &mut [C], inverse: bool) {
    let n = a.len();
    let mut j = 0;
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
        let turn = (if inverse { 2.0 } else { -2.0 }) * PI / length as f64;
        let step = C::new(turn.cos(), turn.sin());
        let mut i = 0;
        while i < n {
            let mut w = C::new(1.0, 0.0);
            for k in 0..length / 2 {
                let u = a[i + k];
                let v = a[i + k + length / 2].mul(w);
                a[i + k] = u.add(v);
                a[i + k + length / 2] = u.sub(v);
                w = w.mul(step);
            }
            i += length;
        }
        length <<= 1;
    }
    if inverse {
        for value in a.iter_mut() {
            *value = C::new(value.re / n as f64, value.im / n as f64);
        }
    }
}

/// A layer's sound alone, as recorded, both sides together.
fn alone(s: &Scene, frames: &Frames, layer: usize, first: i64, count: i64) -> Vec<f64> {
    let mut mono = vec![0.0; count.max(0) as usize];
    if count <= 0 {
        return mono;
    }
    let mut sum = vec![0i64; count as usize * 2];
    if !mix_sound(s, frames, layer as i32, first, count, &mut sum) {
        return mono;
    }
    for (n, m) in mono.iter_mut().enumerate() {
        *m = (sum[n * 2] + sum[n * 2 + 1]) as f64 * 0.5;
    }
    mono
}

const HOP: i64 = RATE / 100; // 10 ms

/// How much each 10 ms of loudness rose over the one before, less the mean
/// rise; and the loudness (log) itself into `loudness`.
fn rises(s: &Scene, frames: &Frames, layer: usize, first: i64, last: i64, loudness: &mut Vec<f64>) -> Vec<f64> {
    loudness.clear();
    let mut second = first;
    while second + HOP <= last {
        let count = RATE.min((last - second) / HOP * HOP);
        let mono = alone(s, frames, layer, second, count);
        let mut hop = 0;
        while hop + HOP <= count {
            let mut power = 0.0;
            for n in hop..hop + HOP {
                power += mono[n as usize] * mono[n as usize];
            }
            loudness.push((1e-4 + (power / HOP as f64).sqrt() / 32768.0).ln());
            hop += HOP;
        }
        second += RATE;
    }
    let mut out = vec![0.0; loudness.len()];
    let mut mean = 0.0;
    for i in 1..loudness.len() {
        out[i] = f64::max(0.0, loudness[i] - loudness[i - 1]);
        mean += out[i];
    }
    if !out.is_empty() {
        mean /= out.len() as f64;
    }
    for rise in &mut out {
        *rise -= mean;
    }
    out
}

/// How much later `other`'s sound comes than `reference`'s, in samples; None
/// when either is silent or no place stands out.
pub fn sound_offset(s: &Scene, frames: &Frames, reference: usize, other: usize) -> Option<i64> {
    if s.fps <= 0 || reference == other {
        return None;
    }
    for index in [reference, other] {
        let l = s.layers.get(index)?;
        if !heard_kind(l) || !(l.duration > 0.0) {
            return None;
        }
    }
    let longest = RATE * 60 * 20;
    let fps = f64::from(s.fps);
    let span = |l: &Layer| (round64(l.start * RATE as f64 / fps).max(0), round64((l.start + l.duration) * RATE as f64 / fps));
    let (a_span, b_span) = (span(&s.layers[reference]), span(&s.layers[other]));
    let (mut loud_a, mut loud_b) = (Vec::new(), Vec::new());
    let rises_a = rises(s, frames, reference, a_span.0, a_span.1.min(a_span.0 + longest), &mut loud_a);
    let rises_b = rises(s, frames, other, b_span.0, b_span.1.min(b_span.0 + longest), &mut loud_b);
    if rises_a.len() < 10 || rises_b.len() < 10 {
        return None;
    }
    let mut size = 1;
    while size < rises_a.len() + rises_b.len() {
        size <<= 1;
    }
    let mut a = vec![C::default(); size];
    let mut b = vec![C::default(); size];
    for (i, &v) in rises_a.iter().enumerate() {
        a[i] = C::new(v, 0.0);
    }
    for (i, &v) in rises_b.iter().enumerate() {
        b[i] = C::new(v, 0.0);
    }
    transform(&mut a, false);
    transform(&mut b, false);
    for i in 0..size {
        b[i] = b[i].mul(a[i].conj());
    }
    transform(&mut b, true);
    let lowest = 1 - rises_a.len() as i64;
    let highest = rises_b.len() as i64 - 1;
    let wrap = size as i64;
    let (mut best_k, mut best, mut usual) = (0i64, f64::NEG_INFINITY, 0.0);
    for k in lowest..=highest {
        let c = b[((k % wrap + wrap) % wrap) as usize].re;
        usual += c.abs();
        if c > best {
            best = c;
            best_k = k;
        }
    }
    usual /= (highest - lowest + 1) as f64;
    if !(best > 0.0) || best < 8.0 * usual {
        return None;
    }
    let mut lag = b_span.0 - a_span.0 + best_k * HOP;
    // To the sample: the reference's half second that changes most.
    let (piece_len, reach) = (RATE / 2, 2 * HOP);
    let hops = (piece_len / HOP) as usize;
    let mut best_at = -1i64;
    let mut liveliest = f64::NEG_INFINITY;
    let mut i = 1usize;
    while i + hops <= loud_a.len() {
        let start = a_span.0 + i as i64 * HOP;
        if start + lag - reach >= b_span.0 && start + piece_len + lag + reach <= b_span.1 {
            let mut total = 0.0;
            for h in i..i + hops {
                total += (loud_a[h] - loud_a[h - 1]).abs();
            }
            if total > liveliest {
                liveliest = total;
                best_at = start;
            }
        }
        i += 5;
    }
    if best_at >= 0 {
        let piece = alone(s, frames, reference, best_at, piece_len);
        let nearby = alone(s, frames, other, best_at + lag - reach, piece_len + 2 * reach);
        let (mut best_shift, mut best_score) = (0i64, f64::NEG_INFINITY);
        // Nearest the rough place first: of two as good, the nearer stays.
        for step in 0..=2 * reach {
            let shift = if step % 2 == 0 { step / 2 } else { -(step + 1) / 2 };
            let (mut together, mut energy) = (0.0, 0.0);
            for n in 0..piece_len {
                let heard = nearby[(n + shift + reach) as usize];
                together += piece[n as usize] * heard;
                energy += heard * heard;
            }
            let score = together / (energy + 1.0).sqrt();
            if score > best_score {
                best_score = score;
                best_shift = shift;
            }
        }
        lag += best_shift;
    }
    Some(lag)
}

/// A layer's file's sound as decoded (16-bit stereo, 48 kHz), empty for none.
pub fn recorded_sound(l: &Layer) -> Vec<i16> {
    decoded_sound(&l.path.to_string()).map(|p| p.to_vec()).unwrap_or_default()
}

/// Steady noise under a recording turned down wherever the voice does not
/// cover it (the quietest tenth is learnt as the noise). The cleaned samples
/// and how loud the noise is, dB below full scale; None with no noise to
/// learn: under a second, or silent all through.
pub fn clean_up_sound(stereo: &[i16], reduce_db: f64, strength: f64) -> Option<(Vec<i16>, f64)> {
    const SIZE: usize = 2048;
    const HOP_W: i64 = 512;
    const BINS: usize = SIZE / 2 + 1;
    let frames = (stereo.len() / 2) as i64;
    if frames < RATE || !reduce_db.is_finite() || !strength.is_finite() {
        return None;
    }
    let windows = (frames - 1) / HOP_W + 4;
    let start_of = |w: i64| (w - 3) * HOP_W;
    let shape: Vec<f64> = (0..SIZE).map(|i| 0.5 - 0.5 * (2.0 * PI * i as f64 / SIZE as f64).cos()).collect();
    let mut bins = vec![C::default(); SIZE];
    let load = |bins: &mut [C], w: i64| {
        let first = start_of(w);
        for i in 0..SIZE {
            let n = first + i as i64;
            bins[i] = if n >= 0 && n < frames {
                let n = n as usize;
                C::new(f64::from(stereo[n * 2]) * shape[i], f64::from(stereo[n * 2 + 1]) * shape[i])
            } else {
                C::new(0.0, 0.0)
            };
        }
        transform(bins, false);
    };
    // Half of each side at bin k, taken apart from the shared transform.
    let middle = |bins: &[C], k: usize| {
        let a = bins[k];
        let b = bins[(SIZE - k) % SIZE].conj();
        let left = a.add(b).scale(0.5);
        let right = a.sub(b).mul(C::new(0.0, -0.5));
        left.add(right).scale(0.5)
    };
    let mut energy = vec![0.0f64; windows as usize];
    for w in 0..windows {
        let first = start_of(w);
        let mut total = 0.0;
        for i in 0..SIZE {
            let n = first + i as i64;
            if n < 0 || n >= frames {
                continue;
            }
            let n = n as usize;
            let left = f64::from(stereo[n * 2]) * shape[i];
            let right = f64::from(stereo[n * 2 + 1]) * shape[i];
            total += left * left + right * right;
        }
        energy[w as usize] = total;
    }
    let mut quietest: Vec<i64> = (0..windows).filter(|&w| energy[w as usize] > 1e-6 * SIZE as f64).collect();
    if quietest.len() < 8 {
        return None;
    }
    quietest.sort_by(|&a, &b| energy[a as usize].total_cmp(&energy[b as usize]));
    quietest.truncate((quietest.len() / 10).max(8));
    let mut noise = vec![0.0f64; BINS];
    let mut noise_energy = 0.0;
    for &w in &quietest {
        load(&mut bins, w);
        for (k, n) in noise.iter_mut().enumerate() {
            *n += middle(&bins, k).norm();
        }
        noise_energy += energy[w as usize];
    }
    for power in &mut noise {
        *power /= quietest.len() as f64;
    }
    let mut shaped = 0.0;
    for v in &shape {
        shaped += v * v;
    }
    let noise_db = 10.0 * f64::max(noise_energy / (quietest.len() as f64 * shaped * 2.0) / (32768.0 * 32768.0), 1e-12).log10();
    let lowest = 10f64.powf(-reduce_db.clamp(0.0, 60.0) / 20.0);
    let over = 1.0 + 3.0 * strength.clamp(0.0, 100.0) / 100.0;
    let mut power = vec![0.0f64; BINS];
    let mut steady = vec![0.0f64; BINS];
    let mut kept = vec![1.0f64; BINS];
    let mut even = vec![1.0f64; BINS];
    let mut sum_left = vec![0.0f64; SIZE + HOP_W as usize];
    let mut sum_right = vec![0.0f64; SIZE + HOP_W as usize];
    let mut cleaned = vec![0i16; stereo.len()];
    for w in 0..windows {
        load(&mut bins, w);
        for (k, p) in power.iter_mut().enumerate() {
            *p = middle(&bins, k).norm();
        }
        for k in 0..BINS {
            let spread = 0.25 * power[k.saturating_sub(1)] + 0.5 * power[k] + 0.25 * power[(k + 1).min(BINS - 1)];
            steady[k] = if w == 0 { spread } else { 0.7 * steady[k] + 0.3 * spread };
            let heard = steady[k];
            let keep = if heard > 1e-12 { f64::max(0.0, 1.0 - over * noise[k] / heard).sqrt() } else { 0.0 };
            kept[k] = keep.clamp(lowest, 1.0);
        }
        for k in 0..BINS {
            even[k] = 0.25 * kept[k.saturating_sub(1)] + 0.5 * kept[k] + 0.25 * kept[(k + 1).min(BINS - 1)];
        }
        for (k, bin) in bins.iter_mut().enumerate() {
            *bin = bin.scale(even[if k <= SIZE / 2 { k } else { SIZE - k }]);
        }
        transform(&mut bins, true);
        for i in 0..SIZE {
            sum_left[i] += bins[i].re * shape[i];
            sum_right[i] += bins[i].im * shape[i];
        }
        let first = start_of(w);
        for i in 0..HOP_W as usize {
            let n = first + i as i64;
            if n < 0 || n >= frames {
                continue;
            }
            let n = n as usize;
            cleaned[n * 2] = ((sum_left[i] / 1.5).round() as i64).clamp(-32768, 32767) as i16;
            cleaned[n * 2 + 1] = ((sum_right[i] / 1.5).round() as i64).clamp(-32768, 32767) as i16;
        }
        for sum in [&mut sum_left, &mut sum_right] {
            sum.copy_within(HOP_W as usize.., 0);
            let len = sum.len();
            sum[len - HOP_W as usize..].fill(0.0);
        }
    }
    Some((cleaned, noise_db))
}

/// 48 kHz 16-bit stereo written as a .wav file, whole or not at all.
pub fn write_sound_file(path: &std::path::Path, stereo: &[i16]) -> Result<(), String> {
    let bytes = stereo.len() as u64 * 2;
    if bytes > 0xFFFF_FFFF - 36 {
        return Err("the sound is too long for a .wav file".to_string());
    }
    let part = path.with_extension("wav.part");
    let written = (|| -> std::io::Result<()> {
        let mut file = std::io::BufWriter::new(std::fs::File::create(&part)?);
        wavy_media::audio::wav_header(&mut file, bytes as u32).map_err(|_| std::io::Error::other("Cannot write WAV header"))?;
        for sample in stereo {
            file.write_all(&sample.to_le_bytes())?;
        }
        file.flush()?;
        drop(file);
        std::fs::rename(&part, path)
    })();
    written.map_err(|e| {
        let _ = std::fs::remove_file(&part);
        e.to_string()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// main.cpp's checkCleanUpVoice: a voice over a steady hiss, each side its own.
    #[test]
    fn clean_up_voice_as_the_cpp_checks_it() {
        const TURN: f64 = 6.283185307179586;
        let span: i64 = 4 * 48000;
        let mut recorded = vec![0i16; span as usize * 2];
        let mut seed: u32 = 12345;
        for n in 0..span {
            let seconds = n as f64 / 48000.0;
            let mut voice = 0.0;
            if (48000..120000).contains(&n) {
                let fade = 1f64.min((n - 48000) as f64 / 480.0).min((120000 - n) as f64 / 480.0);
                voice = fade * (6000.0 * (TURN * 300.0 * seconds).sin() + 3000.0 * (TURN * 600.0 * seconds).sin() + 1500.0 * (TURN * 900.0 * seconds).sin());
            }
            for side in 0..2 {
                seed = seed.wrapping_mul(1103515245).wrapping_add(12345) & 0x7fff_ffff;
                let hiss = f64::from(seed) / f64::from(0x7fff_ffffu32) * 2.0 - 1.0;
                recorded[n as usize * 2 + side] = (voice + 1000.0 * hiss).round() as i16;
            }
        }
        let rms = |sound: &[i16], side: usize, from: usize, until: usize| {
            let mut power = 0.0;
            for n in from..until {
                let v = f64::from(sound[n * 2 + side]);
                power += v * v;
            }
            (power / (until - from) as f64).sqrt()
        };
        let amount = |sound: &[i16], side: usize, from: usize, until: usize, hertz: f64| {
            let (mut along, mut across) = (0.0, 0.0);
            for n in from..until {
                let v = f64::from(sound[n * 2 + side]);
                along += v * (TURN * hertz * n as f64 / 48000.0).cos();
                across += v * (TURN * hertz * n as f64 / 48000.0).sin();
            }
            2.0 * (along * along + across * across).sqrt() / (until - from) as f64
        };
        let (cleaned, noise_db) = clean_up_sound(&recorded, 20.0, 50.0).expect("noise learnt");
        assert_eq!(cleaned.len(), recorded.len());
        for side in 0..2 {
            let before = rms(&cleaned, side, 9600, 43200) / rms(&recorded, side, 9600, 43200);
            let after = rms(&cleaned, side, 144000, 182400) / rms(&recorded, side, 144000, 182400);
            let low = amount(&cleaned, side, 62400, 105600, 300.0) / amount(&recorded, side, 62400, 105600, 300.0);
            let middle = amount(&cleaned, side, 62400, 105600, 600.0) / amount(&recorded, side, 62400, 105600, 600.0);
            assert!(before < 0.2 && after < 0.2, "side {side}: {before} {after}");
            assert!(low > 0.97 && low < 1.05 && middle > 0.97 && middle < 1.05, "side {side}: {low} {middle}");
        }
        assert!(noise_db > -38.0 && noise_db < -32.0, "{noise_db}");
        let (untouched, _) = clean_up_sound(&recorded, 0.0, 50.0).expect("0 dB");
        assert!(untouched == recorded);
        assert!(clean_up_sound(&vec![0; span as usize * 2], 20.0, 50.0).is_none());
        assert!(clean_up_sound(&recorded[..48000], 20.0, 50.0).is_none());
    }
}
