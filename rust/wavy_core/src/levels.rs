//! How loud a sound is over time: interleaved 16-bit stereo PCM at 48 kHz, as
//! it is decoded, reduced to a peak, an RMS level, a mean square and a bass
//! mean square for every five milliseconds -- what the timeline draws and what
//! beat detection reads.
//!
//! Moved from waveform.cpp (`AudioPeakSink::writeData` and `flush`) term for
//! term; `--precision-self-test` keeps the C++ it replaced and holds this to it.

/// Levels a second (AudioPeaks::perSecond).
pub const PER_SECOND: i32 = 200;
const FRAMES_PER_BUCKET: i32 = 48000 / PER_SECOND;

/// The levels so far, and what is left of a frame a write ended part way through.
#[derive(Default)]
pub struct LevelSink {
    pub peak: Vec<u8>,
    pub rms: Vec<u8>,
    pub energy: Vec<f32>,
    pub bass: Vec<f32>,
    carry: Vec<u8>,
    bucket_peak: f64,
    bucket_squares: f64,
    bucket_bass: f64,
    // Two one-pole low-pass stages, for the bass.
    low1: f64,
    low2: f64,
    bucket_frames: i32,
}

/// `std::lround` of a value already held to 0..255.
fn byte(v: f64) -> u8 {
    v.round() as u8
}

impl LevelSink {
    pub fn new() -> Self {
        Self::default()
    }

    fn flush(&mut self) {
        if self.bucket_frames == 0 {
            return;
        }
        let frames = f64::from(self.bucket_frames);
        let level = (self.bucket_squares / frames).sqrt();
        self.peak.push(byte(self.bucket_peak.clamp(0.0, 1.0) * 255.0));
        self.rms.push(byte(level.clamp(0.0, 1.0) * 255.0));
        self.energy.push((self.bucket_squares / frames) as f32);
        self.bass.push((self.bucket_bass / frames) as f32);
        self.bucket_peak = 0.0;
        self.bucket_squares = 0.0;
        self.bucket_bass = 0.0;
        self.bucket_frames = 0;
    }

    /// The next bytes of the sound, however they were cut.
    pub fn write(&mut self, data: &[u8]) {
        // A write can end part way through a stereo frame; that part waits for the next.
        let joined;
        let bytes: &[u8] = if self.carry.is_empty() {
            data
        } else {
            let mut both = std::mem::take(&mut self.carry);
            both.extend_from_slice(data);
            joined = both;
            &joined
        };
        let whole = bytes.len() / 4 * 4;
        for frame in bytes[..whole].chunks_exact(4) {
            let l = f64::from(i16::from_le_bytes([frame[0], frame[1]])) / 32768.0;
            let r = f64::from(i16::from_le_bytes([frame[2], frame[3]])) / 32768.0;
            // std::max({peak, |l|, |r|}): the first of the largest.
            let mut most = self.bucket_peak;
            if most < l.abs() {
                most = l.abs();
            }
            if most < r.abs() {
                most = r.abs();
            }
            self.bucket_peak = most;
            self.bucket_squares += (l * l + r * r) * 0.5;
            // About 150 Hz, twice over: the kick and the bass line, not the hats.
            const PULL: f64 = 0.0194;
            self.low1 += PULL * ((l + r) * 0.5 - self.low1);
            self.low2 += PULL * (self.low1 - self.low2);
            self.bucket_bass += self.low2 * self.low2;
            self.bucket_frames += 1;
            if self.bucket_frames == FRAMES_PER_BUCKET {
                self.flush();
            }
        }
        if whole < bytes.len() {
            self.carry = bytes[whole..].to_vec();
        }
    }

    /// The last part-filled level counted too.
    pub fn finish(&mut self) {
        self.flush();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(frames: usize, amplitude: f64) -> Vec<u8> {
        let mut bytes = Vec::with_capacity(frames * 4);
        for i in 0..frames {
            let v = (amplitude * 32767.0 * (i as f64 * 0.05).sin()) as i16;
            bytes.extend_from_slice(&v.to_le_bytes());
            bytes.extend_from_slice(&v.to_le_bytes());
        }
        bytes
    }

    #[test]
    fn a_second_is_two_hundred_levels() {
        let mut sink = LevelSink::new();
        sink.write(&tone(48000, 0.5));
        sink.finish();
        assert_eq!(sink.peak.len(), 200);
        assert!(sink.peak.iter().all(|&p| (125..=129).contains(&p)), "{:?}", &sink.peak[..4]);
    }

    #[test]
    fn however_the_bytes_are_cut_the_levels_are_the_same() {
        let bytes = tone(12345, 0.8);
        let mut whole = LevelSink::new();
        whole.write(&bytes);
        whole.finish();
        let mut cut = LevelSink::new();
        for piece in bytes.chunks(777) {
            cut.write(piece);
        }
        cut.finish();
        assert_eq!(whole.peak, cut.peak);
        assert_eq!(whole.energy, cut.energy);
        assert_eq!(whole.bass, cut.bass);
    }
}
