//! How loud a sound is over time (waveform.cpp's AudioPeaks), for drawing it
//! on the timeline: a peak and an RMS level for every five milliseconds,
//! worked out by wavy_core's levels from the sound as it is decoded, and
//! coarse ones for a timeline zoomed far out; the mean squares beat
//! detection reads.

use wavy_core::attacks::treble;
use wavy_core::beats::{find_beats, BeatAnalysis};
use wavy_core::levels::LevelSink;

/// Fine levels a second: one per 5 ms.
pub const PER_SECOND: usize = 200;
/// For a timeline zoomed far out.
pub const COARSE_PER_SECOND: usize = 10;

#[derive(Default, Clone)]
pub struct AudioPeaks {
    /// 0..255 = 0..full scale.
    pub peak: Vec<u8>,
    pub rms: Vec<u8>,
    pub coarse_peak: Vec<u8>,
    pub coarse_rms: Vec<u8>,
    /// Mean square per level, whole band and below about 150 Hz.
    pub energy: Vec<f32>,
    pub bass: Vec<f32>,
    /// The treble, a byte for every millisecond: where the sound is struck.
    pub treble: Vec<u8>,
}

impl AudioPeaks {
    /// The levels of interleaved 16-bit stereo at 48 kHz.
    pub fn of_pcm(pcm: &[i16]) -> AudioPeaks {
        let mut sink = LevelSink::new();
        let mut bytes = Vec::with_capacity(1 << 16);
        for chunk in pcm.chunks(1 << 15) {
            bytes.clear();
            for v in chunk {
                bytes.extend_from_slice(&v.to_le_bytes());
            }
            sink.write(&bytes);
        }
        sink.finish();
        let mut peaks = AudioPeaks {
            peak: std::mem::take(&mut sink.peak),
            rms: std::mem::take(&mut sink.rms),
            energy: std::mem::take(&mut sink.energy),
            bass: std::mem::take(&mut sink.bass),
            treble: treble(pcm),
            ..AudioPeaks::default()
        };
        peaks.summarise();
        peaks
    }

    pub fn seconds(&self) -> f64 {
        self.peak.len() as f64 / PER_SECOND as f64
    }

    /// The loudest peak and RMS between two times in the file, each 0..1.
    pub fn range(&self, from: f64, to: f64) -> (f64, f64) {
        if self.peak.is_empty() || to <= 0.0 || from >= self.seconds() {
            return (0.0, 0.0);
        }
        // The coarse levels once a pixel covers more than a few of them: the
        // same answer (the loudest in the span) for a twentieth of the reading.
        let coarse = (to - from) * PER_SECOND as f64 > 60.0 && !self.coarse_peak.is_empty();
        let (peaks, levels, rate) =
            if coarse { (&self.coarse_peak, &self.coarse_rms, COARSE_PER_SECOND) } else { (&self.peak, &self.rms, PER_SECOND) };
        let count = peaks.len() as i64;
        let a = ((from * rate as f64).floor() as i64).clamp(0, count - 1);
        let b = ((to * rate as f64).ceil() as i64).clamp(a + 1, count);
        let (mut p, mut r) = (0u8, 0u8);
        for i in a as usize..b as usize {
            p = p.max(peaks[i]);
            r = r.max(levels[i]);
        }
        (f64::from(p) / 255.0, f64::from(r) / 255.0)
    }

    /// The coarse levels from the fine ones.
    pub fn summarise(&mut self) {
        let step = PER_SECOND / COARSE_PER_SECOND;
        self.coarse_peak.clear();
        self.coarse_rms.clear();
        for i in (0..self.peak.len()).step_by(step) {
            let end = self.peak.len().min(i + step);
            self.coarse_peak.push(self.peak[i..end].iter().copied().max().unwrap_or(0));
            self.coarse_rms.push(self.rms[i..end].iter().copied().max().unwrap_or(0));
        }
    }

    /// The beat of a piece of music: the tempo and a time for every beat, set
    /// by what is struck in it; with a tempo given, only tempos near it.
    pub fn beats(&self, tempo_hint: f64) -> BeatAnalysis {
        let count = self.energy.len().min(self.bass.len());
        find_beats(&self.energy[..count], &self.bass[..count], &self.treble, tempo_hint)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_second_of_tone() {
        let pcm: Vec<i16> = (0..48000).flat_map(|i| {
            let v = (16000.0 * (i as f64 * 0.05).sin()) as i16;
            [v, v]
        }).collect();
        let peaks = AudioPeaks::of_pcm(&pcm);
        assert_eq!(peaks.peak.len(), 200);
        assert_eq!(peaks.coarse_peak.len(), 10);
        let (p, r) = peaks.range(0.2, 0.4);
        assert!(p > 0.45 && p < 0.5 && r > 0.3 && r < 0.36, "{p} {r}");
    }
}
