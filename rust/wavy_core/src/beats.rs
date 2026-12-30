//! The beat of a piece of music, from its loudness levels: the tempo, and a
//! time for every beat, following the music where it drifts.
//!
//! Moved from waveform.cpp (`onsetSignals`, `tempoPeriod`, `trackBeats`,
//! `beatFit`, `detectBeats`) term for term, `std::max`'s and `std::lround`'s
//! ways included, so the beats come out as they did; `--precision-self-test`
//! keeps the C++ it replaced and holds this to it. The levels are AudioPeaks'
//! `energy` and `bass`: a mean square every 5 ms, the whole band and below
//! about 150 Hz.

/// Levels a second (AudioPeaks::perSecond).
pub const RATE: i32 = 200;

/// What was found. Empty, with a bpm of 0, for anything too short or with no
/// steady pulse.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct BeatAnalysis {
    pub bpm: f64,
    /// Seconds into the sound.
    pub beats: Vec<f64>,
    /// How sharp the sound is on each beat, in spreads of its onset.
    pub strengths: Vec<f64>,
    /// The tempos considered, best fit first, with how well each fits (0..1).
    pub tempos: Vec<(f64, f64)>,
}

/// `std::max` on doubles: the first unless the second is larger.
fn larger(a: f64, b: f64) -> f64 {
    if a < b {
        b
    } else {
        a
    }
}

/// `std::lround`: halves away from zero.
fn round_to_int(v: f64) -> i32 {
    v.round() as i32
}

struct OnsetSignals<'a> {
    n: i32,
    /// What beats are tracked on: the rise in loudness, whole band and bass.
    onset: Vec<f64>,
    /// How sharp the sound is, from the whole band alone.
    sharpness: Vec<f64>,
    energy: &'a [f32],
    mean_energy: f64,
}

fn onset_signals<'a>(energy: &'a [f32], bass: &[f32]) -> Option<OnsetSignals<'a>> {
    let rate = RATE;
    let n = energy.len().min(bass.len()) as i32;
    if n < rate * 4 {
        return None;
    }
    let (mut mean_energy, mut mean_bass) = (0.0f64, 0.0f64);
    for i in 0..n as usize {
        mean_energy += energy[i] as f64;
        mean_bass += bass[i] as f64;
    }
    mean_energy /= n as f64;
    mean_bass /= n as f64;
    if mean_energy <= 1e-9 {
        return None;
    }
    let floor_energy = mean_energy * 1e-3 + 1e-12;
    let floor_bass = mean_bass * 1e-3 + 1e-12;
    let smoothed = |v: &[f32], i: i32| -> f64 {
        let a = 0.max(i - 1);
        let b = (n - 1).min(i + 1);
        let mut sum = 0.0f64;
        for k in a..=b {
            sum += v[k as usize] as f64;
        }
        sum / (b - a + 1) as f64
    };
    let mut whole = vec![0.0f64; n as usize];
    let mut low = vec![0.0f64; n as usize];
    for i in 0..n {
        whole[i as usize] = (floor_energy + smoothed(energy, i)).ln();
        low[i as usize] = (floor_bass + smoothed(bass, i)).ln();
    }
    let mut onset = vec![0.0f64; n as usize];
    let mut sharpness = vec![0.0f64; n as usize];
    for i in 2..n as usize {
        sharpness[i] = larger(0.0, whole[i] - whole[i - 2]);
        onset[i] = sharpness[i] + larger(0.0, low[i] - low[i - 2]);
    }
    // Less its local average, so a loud chorus and a quiet verse count alike,
    // and in units of its own spread.
    let normalise = |signal: &mut Vec<f64>| -> bool {
        let mut prefix = vec![0.0f64; n as usize + 1];
        for i in 0..n as usize {
            prefix[i + 1] = prefix[i] + signal[i];
        }
        let mut local = vec![0.0f64; n as usize];
        for i in 0..n {
            let a = 0.max(i - rate / 2);
            let b = n.min(i + rate / 2 + 1);
            local[i as usize] = signal[i as usize] - (prefix[b as usize] - prefix[a as usize]) / (b - a) as f64;
        }
        let mut spread = 0.0f64;
        for v in &local {
            spread += v * v;
        }
        spread = (spread / n as f64).sqrt();
        if spread <= 1e-12 {
            return false;
        }
        for i in 0..n as usize {
            signal[i] = local[i] / spread;
        }
        true
    };
    if !normalise(&mut onset) || !normalise(&mut sharpness) {
        return None;
    }
    Some(OnsetSignals { n, onset, sharpness, energy, mean_energy })
}

/// The beat period, in levels, between two tempos: the lag at which the onsets
/// line up with themselves best, leaning towards 120 BPM when `lean` is set.
fn tempo_period(s: &OnsetSignals, fastest: f64, slowest: f64, lean: bool) -> f64 {
    let rate = RATE;
    let shortest = 3.max((f64::from(rate * 60) / fastest).floor() as i32);
    let longest = (f64::from(rate * 60) / slowest).ceil() as i32;
    if longest + 2 >= s.n || shortest >= longest {
        return 0.0;
    }
    let mut score = vec![0.0f64; longest as usize + 2];
    for lag in shortest - 1..=longest + 1 {
        let mut sum = 0.0f64;
        for i in lag..s.n {
            sum += s.onset[i as usize] * s.onset[(i - lag) as usize];
        }
        let octaves = (f64::from(lag) / (f64::from(rate) * 0.5)).log2();
        let lean_by = if lean { (-0.5 * (octaves / 1.4) * (octaves / 1.4)).exp() } else { 1.0 };
        score[lag as usize] = sum / f64::from(s.n - lag) * lean_by;
    }
    let mut best = shortest;
    for lag in shortest..=longest {
        if score[lag as usize] > score[best as usize] {
            best = lag;
        }
    }
    if score[best as usize] <= 0.0 {
        return 0.0;
    }
    // Between two lags, from the shape of the peak.
    let (a, b, c) = (score[best as usize - 1], score[best as usize], score[best as usize + 1]);
    let bend = a - 2.0 * b + c;
    if bend < 0.0 {
        f64::from(best) + (0.5 * (a - c) / bend).clamp(-0.5, 0.5)
    } else {
        f64::from(best)
    }
}

/// The beats at a period: each one's score is its onset plus the best earlier
/// beat's score, less a cost for straying from the period.
fn track_beats(s: &OnsetSignals, period: f64) -> BeatAnalysis {
    let mut result = BeatAnalysis::default();
    let (rate, n) = (RATE, s.n);
    if period <= 2.0 {
        return result;
    }
    let tightness = 400.0f64;
    let mut total = vec![0.0f64; n as usize];
    let mut previous = vec![-1i32; n as usize];
    let reach_back = round_to_int(2.0 * period);
    let reach_near = 1.max(round_to_int(period / 2.0));
    for t in 0..n {
        let mut chosen = -1e300f64;
        let mut from = -1i32;
        let mut p = 0.max(t - reach_back);
        while p <= t - reach_near {
            let stray = (f64::from(t - p) / period).ln();
            let v = total[p as usize] - tightness * stray * stray;
            if v > chosen {
                chosen = v;
                from = p;
            }
            p += 1;
        }
        total[t as usize] = s.onset[t as usize] + if from >= 0 { chosen } else { 0.0 };
        previous[t as usize] = from;
    }
    let mut last = n - 1;
    for t in 0.max(n - period as i32)..n {
        if total[t as usize] > total[last as usize] {
            last = t;
        }
    }
    let mut found = Vec::new();
    let mut t = last;
    while t >= 0 {
        found.push(t);
        t = previous[t as usize];
    }
    found.reverse();
    // Not in silence: an intro before the music starts has no beat in it.
    let quiet = s.mean_energy * 0.01;
    for &t in &found {
        let a = 0.max(t - rate / 4);
        let b = n.min(t + rate / 4);
        let mut level = 0.0f64;
        for i in a..b {
            level = larger(level, s.energy[i as usize] as f64);
        }
        if level > quiet {
            result.beats.push(f64::from(t) / f64::from(rate));
            result.strengths.push(s.sharpness[t as usize]);
        }
    }
    if result.beats.len() < 4 {
        return BeatAnalysis::default();
    }
    result.bpm = 60.0 * f64::from(rate) / period;
    result
}

/// How well a set of beats fits the music, 0..1: how many of them land on a
/// sharp sound, and how many of the sharpest sounds have a beat on them.
fn beat_fit(s: &OnsetSignals, beats: &BeatAnalysis) -> f64 {
    if beats.beats.is_empty() {
        return 0.0;
    }
    let rate = RATE;
    let around = |t: i32, reach: i32| -> f64 {
        let mut most = -1e9f64;
        for i in 0.max(t - reach)..=(s.n - 1).min(t + reach) {
            most = larger(most, s.sharpness[i as usize]);
        }
        most
    };
    let mut strong = Vec::new();
    let mut heights = Vec::new();
    for i in 1..s.n - 1 {
        if s.sharpness[i as usize] > 1.0 && around(i, 10) == s.sharpness[i as usize] {
            strong.push(i);
            heights.push(s.sharpness[i as usize]);
        }
    }
    if strong.len() < 8 {
        return 0.0;
    }
    let mut sorted = heights.clone();
    sorted.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let bar = larger(1.5, 0.5 * sorted[sorted.len() * 9 / 10]);
    let positions: Vec<i32> = beats.beats.iter().map(|&b| round_to_int(b * f64::from(rate))).collect();
    let mut landed = 0i32;
    for &t in &positions {
        landed += (around(t, 2) >= 1.0) as i32;
    }
    let (mut covered, mut counted) = (0i32, 0i32);
    for k in 0..strong.len() {
        if heights[k] < bar {
            continue;
        }
        counted += 1;
        let near = positions.partition_point(|&p| p < strong[k] - 7);
        covered += (near < positions.len() && positions[near] <= strong[k] + 7) as i32;
    }
    if counted == 0 {
        return 0.0;
    }
    let precision = f64::from(landed) / positions.len() as f64;
    let recall = f64::from(covered) / f64::from(counted);
    if precision + recall > 0.0 {
        2.0 * precision * recall / (precision + recall)
    } else {
        0.0
    }
}

/// The beat of the levels. With a tempo given (30..300), only tempos within a
/// few percent of it are considered.
pub fn detect_beats(energy: &[f32], bass: &[f32], tempo_hint: f64) -> BeatAnalysis {
    onset_signals(energy, bass).map_or_else(BeatAnalysis::default, |s| heard(&s, tempo_hint))
}

/// The beat of a sound: what `detect_beats` hears in its levels, set by what is
/// struck in its treble (`attacks::treble`), a thousandth of a second at a time.
pub fn find_beats(energy: &[f32], bass: &[f32], treble: &[u8], tempo_hint: f64) -> BeatAnalysis {
    let Some(s) = onset_signals(energy, bass) else { return BeatAnalysis::default() };
    let mut found = heard(&s, tempo_hint);
    let Some(set) = crate::attacks::set(&found, treble) else { return found };
    let rate = f64::from(RATE);
    found.strengths = set
        .beats
        .iter()
        .map(|t| {
            // As sharp as what swells up from there: up to 60 ms later.
            let at = round_to_int(t * rate);
            (0.max(at - 2)..=(s.n - 1).min(at + 12)).map(|i| s.sharpness[i as usize]).fold(f64::MIN, larger).max(-10.0)
        })
        .collect();
    found.beats = set.beats;
    if let Some(beat) = set.steady {
        let bpm = 60.0 / beat;
        for tempo in &mut found.tempos {
            if tempo.0 == found.bpm {
                tempo.0 = bpm;
            }
        }
        found.bpm = bpm;
    }
    found
}

fn heard(s: &OnsetSignals, tempo_hint: f64) -> BeatAnalysis {
    if (30.0..=300.0).contains(&tempo_hint) {
        // Asked for, a tempo is followed even where the music does not repeat
        // at it very clearly.
        let mut period = tempo_period(s, tempo_hint * 1.06, tempo_hint * 0.94, false);
        if period <= 0.0 {
            period = 60.0 * f64::from(RATE) / tempo_hint;
        }
        let mut result = track_beats(s, period);
        if !result.beats.is_empty() {
            result.tempos = vec![(result.bpm, beat_fit(s, &result))];
        }
        return result;
    }
    let period = tempo_period(s, 200.0, 60.0, true);
    if period <= 0.0 {
        return BeatAnalysis::default();
    }
    // The strongest repetition is not always the beat: each tempo it could be
    // related to is tracked and judged by how well its beats fit, leaning
    // towards the tempos music is usually written in.
    let found = 60.0 * f64::from(RATE) / period;
    let mut best = BeatAnalysis::default();
    let mut best_score = -1.0f64;
    let mut tempos = Vec::new();
    for ratio in [1.0, 2.0, 0.5, 1.5, 2.0 / 3.0] {
        let bpm = found * ratio;
        if ratio != 1.0 && (bpm < 60.0 || bpm > 180.0) {
            continue;
        }
        let candidate = if ratio == 1.0 {
            track_beats(s, period)
        } else {
            track_beats(s, tempo_period(s, bpm * 1.06, bpm * 0.94, false))
        };
        if candidate.beats.is_empty() {
            continue;
        }
        let octaves = (candidate.bpm / 110.0).log2();
        let score = beat_fit(s, &candidate) * (-0.5 * octaves * octaves).exp();
        tempos.push((candidate.bpm, score));
        if score > best_score {
            best_score = score;
            best = candidate;
        }
    }
    // Best fit first; ties keep their order (std::sort did, on so few).
    tempos.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
    best.tempos = tempos;
    best
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Levels with a kick every `period` seconds over a quiet bed.
    fn clicks(seconds: f64, bpm: f64) -> (Vec<f32>, Vec<f32>) {
        let n = (seconds * f64::from(RATE)) as usize;
        let (mut energy, mut bass) = (vec![0.001f32; n], vec![0.0005f32; n]);
        let every = 60.0 / bpm * f64::from(RATE);
        let mut at = 10.0;
        while (at as usize) + 3 < n {
            for k in 0..3 {
                energy[at as usize + k] = 0.5 / (k as f32 + 1.0);
                bass[at as usize + k] = 0.4 / (k as f32 + 1.0);
            }
            at += every;
        }
        (energy, bass)
    }

    #[test]
    fn a_steady_kick_has_its_tempo() {
        let (energy, bass) = clicks(30.0, 120.0);
        let found = detect_beats(&energy, &bass, 0.0);
        assert!((found.bpm - 120.0).abs() < 1.0, "bpm {}", found.bpm);
        assert!(found.beats.len() > 50);
    }

    #[test]
    fn silence_and_short_sounds_have_none() {
        assert_eq!(detect_beats(&vec![0.0; 6000], &vec![0.0; 6000], 0.0), BeatAnalysis::default());
        let (energy, bass) = clicks(2.0, 120.0);
        assert_eq!(detect_beats(&energy, &bass, 0.0), BeatAnalysis::default());
    }

    #[test]
    fn a_tempo_asked_for_is_followed() {
        let (energy, bass) = clicks(30.0, 100.0);
        let found = detect_beats(&energy, &bass, 100.0);
        assert!((found.bpm - 100.0).abs() < 2.0, "bpm {}", found.bpm);
        assert_eq!(found.tempos.len(), 1);
    }
}
