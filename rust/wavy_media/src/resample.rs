//! A sound at any rate made one at 48 kHz, where the system has no converter of its own for
//! it (Android's makes sound only as it is played).
//!
//! Between the samples a sound is what its frequencies make of it, and those are had back
//! with a sinc under Kaiser's window: 128 samples of the lower rate wide, everything up to
//! a tenth below its half as it was, what lies past it a hundred decibels down. A sample's
//! place is counted in whole numbers, so that no drift comes of it in any length.

/// Half the window, in samples of the lower rate.
const HALF: f64 = 64.0;
/// Kaiser's beta: some 105 dB.
const BETA: f64 = 10.5;
/// Places between two samples a kernel is made for at most; between them, on a line.
const PLACES: u64 = 2048;

fn bessel(x: f64) -> f64 {
    let (mut sum, mut term) = (1.0, 1.0);
    for k in 1..60 {
        term *= (x / 2.0 / f64::from(k)).powi(2);
        sum += term;
        if term < sum * 1e-17 {
            break;
        }
    }
    sum
}

struct Kernels {
    /// One after the other, each `taps` long.
    all: Vec<f32>,
    taps: usize,
    /// The first sample of a kernel's, by the one its place follows.
    before: i64,
}

impl Kernels {
    /// `places` between two samples, and one past the last; `wide`: how much wider than the
    /// lower rate's the samples lie (1, or the rate by 48 kHz).
    fn new(places: u64, wide: f64) -> Kernels {
        let half = HALF * wide;
        let before = half.ceil() as i64 - 1;
        let taps = (2 * (before + 1)) as usize;
        // The middle of what falls away lies at the lower rate's half.
        let pass = 1.0 / wide;
        let mut all = Vec::with_capacity(taps * (places as usize + 1));
        for place in 0..=places {
            let at = place as f64 / places as f64;
            let from = all.len();
            for tap in 0..taps {
                let x = tap as f64 - before as f64 - at;
                let window = 1.0 - (x / half).powi(2);
                let window = if window > 0.0 { bessel(BETA * window.sqrt()) / bessel(BETA) } else { 0.0 };
                let sinc = if x == 0.0 { 1.0 } else { (std::f64::consts::PI * x * pass).sin() / (std::f64::consts::PI * x * pass) };
                all.push(sinc * window * pass);
            }
            // A level stays the level it is.
            let sum: f64 = all[from..].iter().sum();
            all[from..].iter_mut().for_each(|v| *v /= sum);
        }
        Kernels { all: all.into_iter().map(|v| v as f32).collect(), taps, before }
    }
}

/// Two channels at `rate`, as `next` hands them over (none at the end), made 16-bit at 48 kHz
/// and handed on to `out`, which stops it by answering false. The first sample stays the
/// first, and it comes out as long as it went in; what is at 48 kHz already is only copied.
pub fn to_48k(rate: f64, next: &mut dyn FnMut() -> Option<Vec<f32>>, out: &mut dyn FnMut(&[i16]) -> bool) -> Result<(), String> {
    let whole = |v: f32| (v * 32768.0).round_ties_even().clamp(-32768.0, 32767.0) as i16;
    let rate = rate.round() as u64;
    if rate == 0 || rate > 3_072_000 {
        return Err(format!("Decode stereo PCM: a sound of {rate} samples a second"));
    }
    if rate == 48000 {
        while let Some(piece) = next() {
            let piece: Vec<i16> = piece.iter().map(|&v| whole(v)).collect();
            if !out(&piece) {
                return Ok(());
            }
        }
        return Ok(());
    }
    // The next sample out is `down` of `up` parts of a sample further on in what comes in.
    let (mut a, mut b) = (rate, 48000u64);
    while b > 0 {
        (a, b) = (b, a % b);
    }
    let (up, down) = (48000 / a, rate / a);
    let kernels = Kernels::new(up.min(PLACES), (rate as f64 / 48000.0).max(1.0));
    let mut held = vec![0f32; kernels.before as usize * 2];
    // The place in `held` of the sample the next one out follows, and how far past it.
    let (mut at, mut part) = (0usize, 0u64);
    let (mut came, mut gone) = (0u64, 0u64);
    let mut ended = false;
    let mut made: Vec<i16> = Vec::new();
    while !ended {
        match next() {
            Some(piece) => {
                came += piece.len() as u64 / 2;
                held.extend_from_slice(&piece);
            }
            None => {
                ended = true;
                held.resize(held.len() + kernels.taps * 2 + 2, 0.0);
            }
        }
        let wanted = if ended { (came * up + down / 2) / down } else { u64::MAX };
        made.clear();
        while gone < wanted && (at + kernels.taps + 1) * 2 <= held.len() {
            let samples = &held[at * 2..(at + kernels.taps) * 2];
            let kernel = |place: usize| &kernels.all[place * kernels.taps..][..kernels.taps];
            let sum = |kernel: &[f32]| {
                let mut lanes = [[0f32; 2]; 8];
                for (s, k) in samples.chunks_exact(16).zip(kernel.chunks_exact(8)) {
                    for (lane, (s, k)) in lanes.iter_mut().zip(s.chunks_exact(2).zip(k)) {
                        lane[0] += s[0] * k;
                        lane[1] += s[1] * k;
                    }
                }
                let done = kernel.len() / 8 * 8;
                for (s, k) in samples[done * 2..].chunks_exact(2).zip(&kernel[done..]) {
                    lanes[0][0] += s[0] * k;
                    lanes[0][1] += s[1] * k;
                }
                lanes.iter().fold([0f32; 2], |sum, l| [sum[0] + l[0], sum[1] + l[1]])
            };
            let frame = if up <= PLACES {
                sum(kernel(part as usize))
            } else {
                let place = part as f64 * PLACES as f64 / up as f64;
                let (near, far) = (sum(kernel(place as usize)), sum(kernel(place as usize + 1)));
                let by = place.fract() as f32;
                [near[0] + (far[0] - near[0]) * by, near[1] + (far[1] - near[1]) * by]
            };
            made.extend(frame.map(whole));
            gone += 1;
            part += down;
            at += (part / up) as usize;
            part %= up;
        }
        if !made.is_empty() && !out(&made) {
            return Ok(());
        }
        let past = at.min(held.len() / 2);
        held.drain(..past * 2);
        at -= past;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn through(rate: u32, piece: usize, sound: &[f32]) -> Vec<i16> {
        let mut pieces = sound.chunks(piece * 2);
        let mut out = Vec::new();
        to_48k(f64::from(rate), &mut || pieces.next().map(<[f32]>::to_vec), &mut |s| {
            out.extend_from_slice(s);
            true
        })
        .unwrap();
        out
    }

    /// How far a tone in it is from the one it should be, and what is left when that is
    /// taken out, both in parts of the tone.
    fn off(pcm: &[i16], hz: f64, loud: f64) -> (f64, f64) {
        let turn = std::f64::consts::TAU * hz / 48000.0;
        let (from, count) = (2000usize, pcm.len() / 2 - 4000);
        let (mut own, mut rest, mut power) = (0f64, 0f64, 0f64);
        for i in from..from + count {
            let wanted = (turn * i as f64).sin() * loud;
            let is = f64::from(pcm[i * 2]);
            own += wanted * is;
            power += wanted * wanted;
            rest += (is - wanted).powi(2);
        }
        (own / power - 1.0, (rest / power).sqrt())
    }

    #[test]
    fn a_tone_stays_the_tone_it_is() {
        for (rate, hz) in [(44100u32, 440.0f64), (44100, 15000.0), (22050, 1000.0), (96000, 12000.0), (32000, 300.0), (8000, 440.0), (47999, 6000.0), (192_000, 100.0)] {
            let sound: Vec<f32> = (0..rate).flat_map(|i| [(std::f64::consts::TAU * hz * f64::from(i) / f64::from(rate)).sin() as f32 * 0.5; 2]).collect();
            let pcm = through(rate, 1000, &sound);
            assert_eq!(pcm.len(), 96000, "{rate}: as long as it was");
            let (level, rest) = off(&pcm, hz, 16384.0);
            // Half a step of 16 bits is some 2 in 100,000 of it.
            assert!(level.abs() < 1e-4 && rest < 6e-5, "{hz} Hz at {rate}: {level} off, {rest} left");
            assert_eq!(pcm, through(rate, 77, &sound), "{rate}: the same however it comes");
        }
    }

    #[test]
    fn what_no_48_khz_can_hold_is_left_out() {
        let sound: Vec<f32> = (0..96000).flat_map(|i| [(std::f64::consts::TAU * 30000.0 * f64::from(i) / 96000.0).sin() as f32 * 0.9; 2]).collect();
        let pcm = through(96000, 500, &sound);
        assert!(pcm[2000..90000].iter().all(|s| s.abs() <= 1), "{:?}", pcm[2000..90000].iter().max());
    }

    #[test]
    fn at_its_own_rate_every_sample_is_itself() {
        let sound: Vec<i16> = [i16::MIN, i16::MAX, 1, -1].into_iter().chain((0..20000).map(|i| (i * 7919 % 65536 - 32768) as i16)).collect();
        assert_eq!(through(48000, 333, &sound.iter().map(|&s| f32::from(s) / 32768.0).collect::<Vec<_>>()), sound);
        assert!(through(44100, 10, &[]).is_empty());
        assert!(to_48k(0.0, &mut || None, &mut |_| true).is_err());
    }
}
