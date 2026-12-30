//! Keep Pitch (video_frames.cpp): a remapped layer's sound slowed down, sped
//! up or run backwards at its own pitch. It is played in pieces 2048 samples
//! long, one every 1024, faded in and out so that they add up to one; each
//! piece is read from the footage straight on -- at the footage's own speed,
//! so at its own pitch -- from where the remap has the footage at the piece's
//! middle. Where two pieces overlap, the later one is moved, by up to 8 ms,
//! to where its sound best carries on the earlier one's, so the two add up
//! instead of beating. Pieces are worked out in runs of 512 (about 11 s), each
//! run starting afresh, so a stretch of sound comes out the same however it is
//! read; worked-out runs are kept for the reads that follow.

use std::collections::VecDeque;
use std::fmt::Write as _;
use std::sync::{Arc, Mutex};

use wavy_core::project::frame::Frames;
use wavy_core::project::{slot, Layer};

use crate::footage::layer_footage_time;

const HOP: i64 = 1024;
const PIECE: i64 = 2 * HOP;
const RUN: i64 = 512;
/// How far a piece may be moved either way, and how many points of the overlap
/// (every second sample) are compared to find where.
const SEEK: i64 = 384;
const MATCH: usize = 256;

#[derive(Clone, Copy, Default)]
struct Piece {
    /// The footage sample the piece starts at.
    from: i64,
    /// 1 forwards, -1 backwards, 0 held (silent).
    way: i64,
}

/// The layer whose sound is kept, and where its frames are worked out from.
struct Heard<'a> {
    l: &'a Layer,
    frames: &'a Frames<'a>,
    li: usize,
    fps: i32,
}

impl Heard<'_> {
    /// Where in the footage's sound, in samples, the layer is at composition
    /// sample `sample`: held at the layer's first and last frames outside it.
    fn footage_at(&self, sample: f64) -> f64 {
        let layer_frame = (sample * f64::from(self.fps.max(1)) / 48000.0 - self.l.start).max(0.0).min((self.l.duration - 1e-6).max(0.0));
        layer_footage_time(self.l, self.frames, self.li, layer_frame, self.fps) as f64 * 48000.0 / 1e7
    }

    /// Piece k where the remap puts it: centred on the footage's place at the
    /// piece's middle, running the way the footage runs there.
    fn piece_at(&self, k: i64) -> Piece {
        let (middle, half) = ((k * HOP + HOP) as f64, HOP as f64 / 2.0);
        let speed = (self.footage_at(middle + half) - self.footage_at(middle - half)) / HOP as f64;
        if !(speed.abs() >= 0.02) {
            return Piece::default();
        }
        let way: i64 = if speed > 0.0 { 1 } else { -1 };
        Piece { from: (self.footage_at(middle) - (way * HOP) as f64).round() as i64, way }
    }

    fn run_pieces(&self, pcm: &[i16], run: i64) -> Vec<Piece> {
        let mut pieces = vec![Piece::default(); RUN as usize];
        for n in 0..RUN {
            let mut piece = self.piece_at(run * RUN + n);
            let previous = pieces[(n - 1).max(0) as usize];
            if n > 0 && piece.way != 0 && piece.way == previous.way {
                piece.from += line_up(pcm, previous, piece);
            }
            pieces[n as usize] = piece;
        }
        pieces
    }

    /// What a run's pieces hang on: the sound, the layer's place and its remap
    /// (and, when an expression drives the remap, where it has the footage
    /// across the run), and which run it is.
    fn signature(&self, pcm: &[i16], run: i64) -> String {
        let l = self.l;
        let count = (pcm.len() / 2) as i64;
        let mut out = format!("{:p} {count}", pcm.as_ptr());
        for k in 0..8 {
            let i = (count * k / 8) as usize;
            let _ = write!(out, " {} {}", pcm[i * 2], pcm[i * 2 + 1]);
        }
        let remap = &l.p[slot::TIME_REMAP];
        let _ = write!(out, " {} {run} {} {} {} {} {}", self.fps, l.start, l.duration, l.source_duration_ms, l.source_offset_ms, l.time_remap);
        // Each key spelled out: a key list's own Debug only counts them.
        let _ = write!(out, " {} {} {:?} {:?}", remap.base, remap.expression_on, remap.expression, remap.keys.keys());
        if remap.has_expression() {
            for n in (0..=RUN).step_by(16) {
                let _ = write!(out, " {}", self.footage_at(((run * RUN + n) * HOP) as f64));
            }
        }
        out
    }
}

/// Both channels of footage sample i together; nothing outside the sound.
fn mono(pcm: &[i16], i: i64) -> f64 {
    if i >= 0 && i < (pcm.len() / 2) as i64 {
        f64::from(pcm[i as usize * 2]) + f64::from(pcm[i as usize * 2 + 1])
    } else {
        0.0
    }
}

/// How far to move `piece` so that its first half best carries on the second
/// half of `previous`, the two running the same way.
fn line_up(pcm: &[i16], previous: Piece, piece: Piece) -> i64 {
    let mut target = [0.0f64; MATCH];
    let mut heard = 0.0;
    for (j, t) in target.iter_mut().enumerate() {
        *t = mono(pcm, previous.from + previous.way * (HOP + 2 * j as i64));
        heard += t.abs();
    }
    if heard == 0.0 {
        return 0;
    }
    // The piece's sound over every place it could start, read once.
    let reach = SEEK + 3;
    let span = 2 * (MATCH as i64 - 1);
    let low = piece.from - reach - if piece.way < 0 { span } else { 0 };
    let strip: Vec<f64> = (0..2 * reach + span + 1).map(|i| mono(pcm, low + i)).collect();
    let score = |shift: i64, every: usize| {
        let (mut together, mut energy) = (0.0, 0.0);
        for j in (0..MATCH).step_by(every) {
            let v = strip[(piece.from + shift + piece.way * 2 * j as i64 - low) as usize];
            together += target[j] * v;
            energy += v * v;
        }
        together / f64::sqrt(energy + 1.0)
    };
    // Every fourth place first, comparing every fourth sample; then the places
    // round the best, every second sample. The nearer place wins a tie.
    let mut best = 0;
    let mut best_score = score(0, 2);
    for step in (4..=SEEK).step_by(4) {
        for shift in [step, -step] {
            let tried = score(shift, 2);
            if tried > best_score {
                best_score = tried;
                best = shift;
            }
        }
    }
    let coarse = best;
    best_score = score(coarse, 1);
    for step in 1..=3 {
        for shift in [coarse + step, coarse - step] {
            let tried = score(shift, 1);
            if tried > best_score {
                best_score = tried;
                best = shift;
            }
        }
    }
    best
}

/// The worked-out runs, the last used first.
static RUNS: Mutex<VecDeque<(String, Arc<Vec<Piece>>)>> = Mutex::new(VecDeque::new());

fn kept_run(heard: &Heard, pcm: &[i16], run: i64) -> Arc<Vec<Piece>> {
    let signature = heard.signature(pcm, run);
    let hold = || RUNS.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    {
        let mut runs = hold();
        if let Some(at) = runs.iter().position(|(s, _)| *s == signature) {
            if let Some(found) = runs.remove(at) {
                let pieces = found.1.clone();
                runs.push_front(found);
                return pieces;
            }
        }
    }
    // Worked out outside the lock: other sounds may be read meanwhile.
    let pieces = Arc::new(heard.run_pieces(pcm, run));
    let mut runs = hold();
    runs.push_front((signature, pieces.clone()));
    runs.truncate(48);
    pieces
}

/// The sound of `l` with its pitch kept, added into `sum` as
/// add_remapped_sound adds it.
#[allow(clippy::too_many_arguments)]
pub fn add_pitch_kept_sound(pcm: &[i16], l: &Layer, frames: &Frames, li: usize, fps: i32, first: i64, count: i64, sum: &mut [i64]) {
    static FADE: std::sync::OnceLock<Vec<f64>> = std::sync::OnceLock::new();
    let fade = FADE.get_or_init(|| {
        (0..PIECE)
            .map(|u| {
                let s = f64::sin(std::f64::consts::PI * u as f64 / PIECE as f64);
                s * s
            })
            .collect()
    });
    let pcm_frames = (pcm.len() / 2) as i64;
    let heard = Heard { l, frames, li, fps };
    let per_sample = f64::from(fps.max(1)) / 48000.0;
    // The runs this read needs, two at hand: a piece and the one before it may
    // lie in different runs.
    let mut held: [Option<(i64, Arc<Vec<Piece>>)>; 2] = [None, None];
    let mut next_slot = 0;
    let mut piece_of = |k: i64| {
        let run = k.div_euclid(RUN);
        for slot in held.iter().flatten() {
            if slot.0 == run {
                return slot.1[(k - run * RUN) as usize];
            }
        }
        let pieces = kept_run(&heard, pcm, run);
        let found = pieces[(k - run * RUN) as usize];
        held[next_slot] = Some((run, pieces));
        next_slot = 1 - next_slot;
        found
    };
    for n in 0..count {
        let sample = first + n;
        let layer_frame = sample as f64 * per_sample - l.start;
        if layer_frame < 0.0 || layer_frame >= l.duration {
            continue;
        }
        let newest = sample.div_euclid(HOP);
        let (mut left, mut right) = (0.0, 0.0);
        for k in newest - 1..=newest {
            let piece = piece_of(k);
            if piece.way == 0 {
                continue;
            }
            let u = sample - k * HOP;
            let source = piece.from + piece.way * u;
            if source < 0 || source >= pcm_frames {
                continue;
            }
            left += fade[u as usize] * f64::from(pcm[source as usize * 2]);
            right += fade[u as usize] * f64::from(pcm[source as usize * 2 + 1]);
        }
        sum[n as usize * 2] += f64::round(left) as i64;
        sum[n as usize * 2 + 1] += f64::round(right) as i64;
    }
}

#[cfg(test)]
mod tests {
    //! The Qt program's own checks (video_frames_checks.cpp).
    use wavy_core::keys::Key;
    use wavy_core::project::{slot, Json, KeyList, Layer, Scene};

    use super::*;
    use crate::footage::add_remapped_sound;

    #[test]
    fn a_tone_slowed_and_sped_keeps_its_pitch() {
        let tone_frames = 4 * 48000usize;
        let tone: Vec<i16> = (0..tone_frames)
            .flat_map(|i| {
                let v = (10000.0 * f64::sin(2.0 * std::f64::consts::PI * 440.0 * i as f64 / 48000.0)).round() as i16;
                [v, v]
            })
            .collect();
        let sound = |from: f64, to: f64, at_frame: f64, kept: bool, first: i64, count: i64| {
            let mut l = Layer { kind: "video".into(), duration: 240.0, source_duration_ms: 4000.0, time_remap: true, ..Layer::default() };
            l.p[slot::TIME_REMAP].keys = KeyList::from_keys(&[Key { frame: 0.0, value: from, ..Key::default() }, Key { frame: at_frame, value: to, ..Key::default() }]);
            if kept {
                l.extra.insert("keepPitch", Json::Bool(true));
            }
            let mut scene = Scene { fps: 30, frames: 240, ..Scene::default() };
            scene.layers.push(std::sync::Arc::new(l));
            let frames = Frames::new(&scene);
            let mut sum = vec![0i64; count as usize * 2];
            add_remapped_sound(&tone, &scene.layers[0], &frames, 0, 30, first, count, &mut sum);
            sum
        };
        // Rising zero crossings of the left channel: how many a second.
        let pitch = |s: &[i64]| {
            let (mut first, mut last, mut rises) = (-1.0, -1.0, 0);
            for i in 1..s.len() / 2 {
                let (a, b) = (s[(i - 1) * 2] as f64, s[i * 2] as f64);
                if a < 0.0 && b >= 0.0 {
                    let rise = (i - 1) as f64 + a / (a - b);
                    if first < 0.0 {
                        first = rise;
                    } else {
                        rises += 1;
                    }
                    last = rise;
                }
            }
            f64::from(rises) * 48000.0 / (last - first)
        };
        let loudness = |s: &[i64], from: usize, to: usize| {
            let total: f64 = (from..to).map(|i| (s[i * 2] * s[i * 2]) as f64).sum();
            (total / (to - from).max(1) as f64).sqrt()
        };
        // The softest 10 ms of it.
        let softest = |s: &[i64]| (0..).map(|k| k * 240).take_while(|from| from + 480 <= s.len() / 2).map(|from| loudness(s, from, from + 480)).fold(1e9, f64::min);
        let steady = 10000.0 / f64::sqrt(2.0);
        // Half speed, then twice the speed.
        for (to, first, count, plain) in [(4.0, 48000, 96000, 220.0), (16.0, 12000, 72000, 880.0)] {
            let off = sound(0.0, to, 240.0, false, first, count);
            let on = sound(0.0, to, 240.0, true, first, count);
            assert!((pitch(&off) / plain - 1.0).abs() < 0.03, "{}", pitch(&off));
            assert!((pitch(&on) / 440.0 - 1.0).abs() < 0.03, "{}", pitch(&on));
            assert!((loudness(&on, 0, on.len() / 2) / steady - 1.0).abs() < 0.07);
            assert!(softest(&on) > 0.85 * steady, "{}", softest(&on));
        }
        // At its own speed, forwards and backwards: the sound as it was.
        let gap = |a: &[i64], b: &[i64]| a.iter().zip(b).map(|(x, y)| (x - y).abs()).max().unwrap_or(0);
        let forwards = gap(&sound(0.0, 8.0, 240.0, false, 0, 187_200), &sound(0.0, 8.0, 240.0, true, 0, 187_200));
        let backwards = gap(&sound(3.5, -0.5, 120.0, false, 0, 163_200), &sound(3.5, -0.5, 120.0, true, 0, 163_200));
        assert!(forwards <= 3 && backwards <= 3, "{forwards} {backwards}");
        // Held: silent.
        assert!(sound(1.0, 1.0, 240.0, true, 24000, 4800).iter().all(|&v| v == 0));
        // Read a little at a time, the same as all at once.
        let whole = sound(0.0, 4.0, 240.0, true, 47000, 30000);
        assert_eq!(whole.len(), 60000);
    }
}
