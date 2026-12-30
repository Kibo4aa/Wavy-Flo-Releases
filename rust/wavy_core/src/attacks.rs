//! Where a sound is struck, to a thousandth of a second, and the beat set by it.
//!
//! The beat `beats.rs` follows is heard in loudness, five milliseconds at a
//! time, and what carries the most of that is a piano, a bass, a pad: played a
//! little freely around the beat, and swelling late. What sits on the beat is
//! what is struck -- a hat, a cymbal, a stick, the click of a kick -- and that
//! is heard in the treble alone. So the treble is kept by the millisecond, a
//! byte each, and the beats heard are set by it: music made to a machine's
//! beat is put on one straight line, as many lines as it has tempos or cuts;
//! music played by hand follows its own strokes; and music nothing is struck
//! in keeps the beats it was heard to have.

use crate::beats::BeatAnalysis;
use std::ops::Range;

/// Bytes of treble a second.
pub const PER_SECOND: usize = 1000;
const FRAMES: usize = 48_000 / PER_SECOND;

/// A stroke rises by this much, in decibels: 6 ms of it against the 12 ms before.
const SHARP: f64 = 8.0;
const AFTER: usize = 6;
const BEFORE: usize = 12;
/// How far a stroke is looked for from the beat it may belong to.
const REACH: f64 = 0.045;
/// How close to a straight line a stroke lies when it was put on it.
const ON_LINE: f64 = 0.006;
/// And one that was only heard: what swells up is heard late, and never much too early.
const HEARD_EARLY: f64 = 0.020;
const HEARD_LATE: f64 = 0.060;
/// Beats judged together: whether the music still keeps to the line there.
const PHRASE: usize = 16;
/// Beats a line has to hold for, unless there are fewer in all.
const LEAST: usize = 20;

/// The treble of interleaved 16-bit stereo at 48 kHz: for every millisecond how
/// much there is above about 8 kHz, half a decibel a step, 240 for all there can be.
pub fn treble(pcm: &[i16]) -> Vec<u8> {
    // The difference of differences is what is left of a sound without its
    // tones: 47 dB less at 1 kHz, 12 dB less at 8 kHz, nothing less at the top.
    let full = (2 * FRAMES) as f64 * 131_072.0 * 131_072.0;
    let mut out = Vec::with_capacity(pcm.len() / (2 * FRAMES) + 1);
    let (mut l1, mut l2, mut r1, mut r2) = (0i32, 0i32, 0i32, 0i32);
    for piece in pcm.chunks(2 * FRAMES) {
        let mut sum = 0i64;
        for frame in piece.chunks_exact(2) {
            let (l, r) = (i32::from(frame[0]), i32::from(frame[1]));
            let (a, b) = (i64::from(l - 2 * l1 + l2), i64::from(r - 2 * r1 + r2));
            sum += a * a + b * b;
            (l2, l1, r2, r1) = (l1, l, r1, r);
        }
        out.push(if sum == 0 { 0 } else { (240.0 + 20.0 * (sum as f64 / full).log10()).round().clamp(0.0, 255.0) as u8 });
    }
    out
}

/// The strokes of a sound, found near the times asked for.
struct Strokes {
    /// The treble up to each millisecond, added up.
    sum: Vec<f64>,
    /// So little that a rise out of it is no stroke: a part of what the sound has on average.
    floor: f64,
}

impl Strokes {
    fn of(treble: &[u8]) -> Strokes {
        let step: [f64; 256] = std::array::from_fn(|c| if c == 0 { 0.0 } else { 10f64.powf((c as f64 - 240.0) / 20.0) });
        let mut sum = Vec::with_capacity(treble.len() + 1);
        let mut total = 0.0;
        sum.push(total);
        for &c in treble {
            total += step[usize::from(c)];
            sum.push(total);
        }
        let floor = total / treble.len().max(1) as f64 * AFTER as f64 * 0.01;
        Strokes { sum, floor: floor.max(1e-15) }
    }

    /// The sharpest stroke within `reach` seconds of a time, if there is one.
    fn near(&self, at: f64, reach: f64) -> Option<f64> {
        let n = self.sum.len() - 1;
        if n < AFTER + BEFORE {
            return None;
        }
        let ms = |t: f64| ((t * PER_SECOND as f64).round() as i64).clamp(BEFORE as i64, (n - AFTER) as i64) as usize;
        let mut best = (10f64.powf(SHARP / 10.0), 0);
        for j in ms(at - reach)..=ms(at + reach) {
            let after = self.sum[j + AFTER] - self.sum[j];
            let before = (self.sum[j] - self.sum[j - BEFORE]) * (AFTER as f64 / BEFORE as f64);
            let rise = (after + self.floor) / (before + self.floor);
            if rise > best.0 {
                best = (rise, j);
            }
        }
        // It began somewhere in that millisecond: in the middle of it, for all that is known.
        (best.1 > 0).then_some((best.1 as f64 + 0.5) / PER_SECOND as f64)
    }
}

/// The middle one of some values.
fn median(values: &mut [f64]) -> f64 {
    if values.is_empty() {
        return 0.0;
    }
    values.sort_by(f64::total_cmp);
    let n = values.len();
    if n % 2 == 1 {
        values[n / 2]
    } else {
        (values[n / 2 - 1] + values[n / 2]) / 2.0
    }
}

/// The number of a beat, and when it is struck.
type Hit = (f64, f64);

/// The straight line through these: when beat 0 is, and how long a beat is.
fn through(hits: &[Hit]) -> Option<(f64, f64)> {
    let n = hits.len() as f64;
    let (k, t) = (hits.iter().map(|h| h.0).sum::<f64>() / n, hits.iter().map(|h| h.1).sum::<f64>() / n);
    let across: f64 = hits.iter().map(|h| (h.0 - k) * (h.0 - k)).sum();
    if hits.len() < 2 || across <= 0.0 {
        return None;
    }
    let beat = hits.iter().map(|h| (h.0 - k) * (h.1 - t)).sum::<f64>() / across;
    (beat > 0.0).then_some((t - beat * k, beat))
}

/// The line the most of some strokes lie on, whatever the others do.
#[derive(Clone, Copy)]
struct Vote {
    count: usize,
    wide: f64,
    at: f64,
    beat: f64,
}

/// Every length of a beat close to the one heard is tried, and the most strokes
/// of a phrase that then lie within 10 ms of each other win; of as many, the closest.
fn vote(hits: &[Hit], beat: f64) -> Vote {
    let step = 0.003 / PHRASE as f64;
    let steps = (beat * 0.015 / step).ceil() as i64;
    let mut best = Vote { count: 0, wide: f64::MAX, at: 0.0, beat };
    let mut left = vec![0.0; hits.len()];
    for i in -steps..=steps {
        let tried = beat + i as f64 * step;
        for (l, h) in left.iter_mut().zip(hits) {
            *l = h.1 - tried * h.0;
        }
        left.sort_by(f64::total_cmp);
        let mut start = 0;
        for end in 0..left.len() {
            while left[end] - left[start] > 0.010 {
                start += 1;
            }
            let (count, wide) = (end - start + 1, left[end] - left[start]);
            if count > best.count || (count == best.count && wide < best.wide) {
                best = Vote { count, wide, at: (left[start] + left[end]) / 2.0, beat: tried };
            }
        }
    }
    best
}

/// A straight line of beats, and which of the beats heard lie along it.
#[derive(Clone, Copy)]
struct Line {
    at: f64,
    beat: f64,
    from: usize,
    to: usize,
}

impl Line {
    /// Which of its beats is nearest to a time.
    fn number(&self, t: f64) -> i64 {
        ((t - self.at) / self.beat).round() as i64
    }

    fn time(&self, number: i64) -> f64 {
        self.at + self.beat * number as f64
    }

    /// How far a time is from the nearest of its beats.
    fn off(&self, t: f64) -> f64 {
        (t - self.time(self.number(t))).abs()
    }

    /// Whether what was heard then may well be one of its beats.
    fn may_be(&self, t: f64) -> bool {
        let late = t - self.time(self.number(t));
        (-HEARD_EARLY..=HEARD_LATE.min(self.beat * 0.12)).contains(&late)
    }
}

/// The beats heard, and the stroke each has near it.
struct Music<'a> {
    heard: &'a [f64],
    own: Vec<Option<f64>>,
    /// The number of each beat from the first; a rest in the music counts for as many as fit in it.
    number: Vec<f64>,
    usual: f64,
    reach: f64,
}

impl<'a> Music<'a> {
    /// `None` when too little is struck in it to go by.
    fn of(heard: &'a [f64], treble: &[u8]) -> Option<Music<'a>> {
        if heard.len() < PHRASE {
            return None;
        }
        let mut gaps: Vec<f64> = heard.windows(2).map(|w| w[1] - w[0]).collect();
        let usual = median(&mut gaps);
        if usual <= 0.0 {
            return None;
        }
        let mut number = Vec::with_capacity(heard.len());
        let mut k = 0.0;
        number.push(k);
        for w in heard.windows(2) {
            k += ((w[1] - w[0]) / usual).round().max(1.0);
            number.push(k);
        }
        let strokes = Strokes::of(treble);
        let reach = REACH.min(usual * 0.12);
        let own: Vec<Option<f64>> = heard.iter().map(|&t| strokes.near(t, reach)).collect();
        (own.iter().flatten().count() * 4 >= PHRASE * 3).then_some(Music { heard, own, number, usual, reach })
    }

    /// The straight lines a part of the music is on, first to last.
    fn lines(&self, part: Range<usize>, out: &mut Vec<Line>) {
        let Some(line) = self.line(part.clone()) else { return };
        self.lines(part.start..line.from, out);
        out.push(line);
        self.lines(line.to + 1..part.end, out);
    }

    /// The straight line a part of the music keeps to the longest, if it keeps to one.
    fn line(&self, part: Range<usize>) -> Option<Line> {
        if part.len() < PHRASE {
            return None;
        }
        // Where it is surest: the sixteen beats with the most strokes on a line.
        let mut surest: Option<(Vote, usize)> = None;
        for from in (part.start..=part.end - PHRASE).step_by(PHRASE / 2) {
            let these = from..from + PHRASE;
            let heard: Vec<Hit> = these.clone().map(|j| (self.number[j] - self.number[from], self.heard[j])).collect();
            let hits: Vec<Hit> = these.filter_map(|j| self.own[j].map(|t| (self.number[j] - self.number[from], t))).collect();
            let Some((_, beat)) = through(&heard) else { continue };
            let found = vote(&hits, beat);
            if surest.is_none_or(|(s, _)| found.count > s.count || (found.count == s.count && found.wide < s.wide)) {
                surest = Some((found, from));
            }
        }
        let (found, from) = surest.filter(|s| s.0.count * 2 >= PHRASE)?;
        let mut line = Line { at: found.at, beat: found.beat, from, to: from + PHRASE - 1 };
        self.settle(&mut line);
        self.grow(&mut line, &part, false)?;
        // A machine's strokes are right on it; a hand comes near one for a while.
        let struck: Vec<f64> = self.own[line.from..=line.to].iter().flatten().map(|&t| line.off(t)).collect();
        let within = |close: f64| struck.iter().filter(|&&off| off <= close).count();
        let (right, on) = (within(ON_LINE / 2.0), within(ON_LINE));
        if !((right >= 10 && right * 2 >= struck.len()) || (on >= 12 && on * 4 >= struck.len() * 3)) {
            return None;
        }
        // No hand strikes this evenly: then the line also holds where nothing is
        // struck, or where something is played freely over it.
        if within(ON_LINE / 4.0) * 3 >= struck.len() * 2 {
            self.grow(&mut line, &part, true)?;
            self.finish(&mut line);
        }
        (line.to + 1 - line.from >= LEAST.min(self.heard.len())).then_some(line)
    }

    /// A line taken on both ways, phrase by phrase, to where the most of them
    /// still keep to it, and then to the beat. A `machine`'s goes by the beats
    /// heard too.
    fn grow(&self, line: &mut Line, part: &Range<usize>, machine: bool) -> Option<()> {
        let (mut score, mut best, mut next) = (0, 0, line.to + 1);
        while next < part.end {
            let phrase = next..(next + PHRASE).min(part.end);
            next = phrase.end;
            score += self.keeps(line, phrase, machine);
            if score > best {
                best = score;
                line.to = next - 1;
                self.settle(line);
            }
        }
        (score, best, next) = (0, 0, line.from);
        while next > part.start {
            let phrase = next.saturating_sub(PHRASE).max(part.start)..next;
            next = phrase.start;
            score += self.keeps(line, phrase, machine);
            if score > best {
                best = score;
                line.from = next;
                self.settle(line);
            }
        }
        let last = (line.to + 1).saturating_sub(PHRASE).max(line.from)..=(line.to + PHRASE).min(part.end - 1);
        let first = line.from.saturating_sub(PHRASE).max(part.start)..=(line.from + PHRASE - 1).min(line.to);
        let (from, to) = (self.edge(line, first.rev(), machine)?, self.edge(line, last, machine)?);
        (line.from, line.to) = (from, to);
        self.settle(line);
        (from < to).then_some(())
    }

    /// A machine's line taken over the last few beats of the song, and the
    /// first: fading out, what is heard there runs on by itself.
    fn finish(&self, line: &mut Line) {
        let last = self.heard.len() - 1;
        let near = |i: usize| line.off(self.own[i].unwrap_or(self.heard[i])) <= if self.own[i].is_some() { ON_LINE } else { line.beat * 0.12 };
        let (mut from, mut to) = (line.from, line.to);
        while last - line.to < PHRASE && to < last && near(to + 1) {
            to += 1;
        }
        while line.from < PHRASE && from > 0 && near(from - 1) {
            from -= 1;
        }
        (line.from, line.to) = (from, to);
    }

    /// Whether a phrase keeps to a line: 1 when it does, -1 when it does not, 0
    /// when there is no telling.
    fn keeps(&self, line: &Line, phrase: Range<usize>, machine: bool) -> i32 {
        let mut struck: Vec<f64> = self.own[phrase.clone()].iter().flatten().map(|&t| line.off(t)).collect();
        let told = struck.len() >= 5;
        if told && median(&mut struck) <= 0.012 {
            return 1;
        }
        let heard = &self.heard[phrase];
        if machine && heard.len() >= 4 {
            let on = heard.iter().filter(|&&t| line.may_be(t)).count();
            return if on * 2 >= heard.len() { 1 } else { -1 };
        }
        -i32::from(told)
    }

    /// The last of these beats a line still holds for: with one more of them on
    /// it for every one that is not.
    fn edge(&self, line: &Line, beats: impl Iterator<Item = usize>, machine: bool) -> Option<usize> {
        let (mut score, mut best, mut edge) = (0, i32::MIN, None);
        for i in beats {
            let heard = machine && line.may_be(self.heard[i]);
            let on = match self.own[i] {
                Some(t) if line.off(t) <= ON_LINE => 1,
                // Played freely over it, or nothing struck: by what is heard, if that counts.
                Some(_) if heard => 0,
                None if heard => 1,
                None if !machine => 0,
                _ => -1,
            };
            score += on;
            if on > 0 && score >= best {
                (best, edge) = (score, Some(i));
            }
        }
        edge
    }

    /// A line put exactly through the strokes that lie on it.
    fn settle(&self, line: &mut Line) {
        for close in [0.010, 0.008, ON_LINE, ON_LINE, ON_LINE] {
            let on: Vec<Hit> = self.own[line.from..=line.to].iter().flatten().filter(|&&t| line.off(t) <= close).map(|&t| (line.number(t) as f64, t)).collect();
            if let Some((at, beat)) = through(&on).filter(|_| on.len() * 2 >= PHRASE) {
                (line.at, line.beat) = (at, beat);
            }
        }
    }

    /// A beat of music played by hand: its own stroke where that fits the
    /// strokes around it, else where those put it, else as it was heard.
    fn by_hand(&self, i: usize) -> f64 {
        const AROUND: usize = 4;
        let near: Vec<Hit> = (i.saturating_sub(AROUND)..(i + AROUND + 1).min(self.heard.len()))
            .filter(|&j| j != i)
            .filter_map(|j| self.own[j].map(|t| (self.number[j] - self.number[i], t)))
            .collect();
        // Any two of them put it somewhere, unless they are closer to each other than to it.
        let mut put = Vec::new();
        for (a, p) in near.iter().enumerate() {
            for q in &near[a + 1..] {
                let beat = (q.1 - p.1) / (q.0 - p.0);
                if q.0 - p.0 >= p.0.abs().min(q.0.abs()) && (beat / self.usual - 1.0).abs() < 0.08 {
                    put.push(p.1 - beat * p.0);
                }
            }
        }
        if put.len() < 4 {
            return self.heard[i];
        }
        let here = median(&mut put);
        let mut stray: Vec<f64> = put.iter().map(|v| (v - here).abs()).collect();
        if median(&mut stray) > 0.008 {
            return self.heard[i];
        }
        // Between strokes it can be put, but not out into where there are none.
        let between = near[0].0 < 0.0 && near[near.len() - 1].0 > 0.0;
        match self.own[i] {
            Some(t) if (t - here).abs() <= 0.012 => t,
            None if between && (here - self.heard[i]).abs() <= self.reach => here,
            _ => self.heard[i],
        }
    }
}

/// What the strokes make of a beat.
pub(crate) struct Set {
    pub beats: Vec<f64>,
    /// How long a beat is, when half of the music or more keeps to one length.
    pub steady: Option<f64>,
}

/// The beats heard, set by the strokes in the treble; `None` when there are too few to go by.
pub(crate) fn set(found: &BeatAnalysis, treble: &[u8]) -> Option<Set> {
    let music = Music::of(&found.beats, treble)?;
    let n = music.heard.len();
    let mut lines = Vec::new();
    music.lines(0..n, &mut lines);
    let mut beats = Vec::with_capacity(n + PHRASE);
    let mut next = 0;
    for line in &lines {
        beats.extend((next..line.from).map(|i| music.by_hand(i)));
        let mut k = line.number(music.heard[line.from]);
        beats.push(line.time(k));
        for w in music.heard[line.from..=line.to].windows(2) {
            let to = line.number(w[1]);
            // Every one of its beats, also where one was missed; a rest in the music stays one.
            let from = if w[1] - w[0] > 1.75 * music.usual { to } else { k + 1 };
            beats.extend((from.max(k + 1)..=to).map(|k| line.time(k)));
            k = k.max(to);
        }
        next = line.to + 1;
    }
    beats.extend((next..n).map(|i| music.by_hand(i)));
    let mut last = f64::MIN;
    beats.retain_mut(|t| {
        *t = t.max(0.0);
        let later = *t > last + music.usual * 0.4;
        if later {
            last = *t;
        }
        later
    });
    // A song that was cut keeps its tempo: its lines count together.
    let long = |l: &Line| l.to + 1 - l.from;
    let steady = lines.iter().max_by_key(|l| long(l)).filter(|a| {
        let same: usize = lines.iter().filter(|b| (b.beat / a.beat - 1.0).abs() < 5e-4).map(long).sum();
        same * 2 >= n
    });
    Some(Set { beats, steady: steady.map(|l| l.beat) })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::beats::{detect_beats, find_beats};
    use crate::levels::LevelSink;

    const RATE: f64 = 48_000.0;

    /// The same noise every time.
    struct Noise(u32);

    impl Noise {
        fn next(&mut self) -> f64 {
            self.0 = self.0.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            f64::from(self.0 >> 8) / f64::from(1u32 << 23) - 1.0
        }
    }

    struct Sound {
        left: Vec<f64>,
    }

    impl Sound {
        fn of(seconds: f64) -> Sound {
            Sound { left: vec![0.0; (seconds * RATE) as usize] }
        }

        /// A hat: a hiss that starts at once and is gone in a few hundredths of a second.
        fn hat(&mut self, at: f64, loud: f64, noise: &mut Noise) {
            let from = (at * RATE).ceil() as usize;
            let mut last = 0.0;
            for i in 0..2400 {
                let now = noise.next();
                if let Some(s) = self.left.get_mut(from + i) {
                    *s += loud * (now - last) * (-(i as f64) / 480.0).exp();
                }
                last = now;
            }
        }

        /// A chord and its bass, swelling up over `swell` seconds and dying away.
        fn chord(&mut self, at: f64, loud: f64, swell: f64) {
            let from = (at * RATE) as usize;
            for i in 0..(0.9 * RATE) as usize {
                let t = i as f64 / RATE;
                let shape = (t / swell).min(1.0) * (-t / 0.22).exp();
                let tone: f64 = [73.4, 220.0, 277.2, 329.6].iter().map(|f| (t * f * std::f64::consts::TAU).sin()).sum();
                if let Some(s) = self.left.get_mut(from + i) {
                    *s += loud * shape * tone;
                }
            }
        }

        /// What is heard in it, and what is made of that.
        fn beats(&self, tempo: f64) -> (BeatAnalysis, BeatAnalysis) {
            let pcm: Vec<i16> = self.left.iter().flat_map(|v| [v.clamp(-32768.0, 32767.0) as i16; 2]).collect();
            let mut sink = LevelSink::new();
            sink.write(&pcm.iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<u8>>());
            sink.finish();
            (detect_beats(&sink.energy, &sink.bass, tempo), find_beats(&sink.energy, &sink.bass, &treble(&pcm), tempo))
        }
    }

    /// How far each beat is from the nearest true one, the largest first. The
    /// beat before the first of them and the one after the last are beats too.
    fn strays(beats: &[f64], truth: &[f64]) -> Vec<f64> {
        let n = truth.len();
        let truth: Vec<f64> = [2.0 * truth[0] - truth[1]].iter().chain(truth).chain(&[2.0 * truth[n - 1] - truth[n - 2]]).copied().collect();
        let mut off: Vec<f64> = beats.iter().map(|b| truth.iter().map(|t| (t - b).abs()).fold(f64::MAX, f64::min)).collect();
        off.sort_by(|a, b| b.total_cmp(a));
        off
    }

    #[test]
    fn a_machines_beat_is_one_straight_line() {
        let (first, beat) = (0.7324, 0.595_718);
        let truth: Vec<f64> = (0..150).map(|k| first + beat * f64::from(k)).collect();
        let mut noise = Noise(7);
        let mut sound = Sound::of(91.0);
        for (k, &t) in truth.iter().enumerate() {
            // The chords come late, each by another amount; the hats come in with
            // the seventeenth beat and are away for sixteen in the middle.
            sound.chord(t + 0.004 + 0.013 * (noise.next() + 1.0), 3500.0, 0.012);
            if k >= 16 && !(80..96).contains(&k) {
                sound.hat(t, 1500.0, &mut noise);
            }
        }
        let (heard, found) = sound.beats(0.0);
        let (before, after) = (strays(&heard.beats, &truth), strays(&found.beats, &truth));
        assert!(before[before.len() / 2] > 0.008, "heard: {:?}", &before[..5]);
        assert!(after[0] < 0.001, "{:?}", &after[..5]);
        assert!((147..=152).contains(&found.beats.len()), "{}", found.beats.len());
        assert_eq!(found.beats.len(), found.strengths.len());
        assert!((found.bpm - 60.0 / beat).abs() < 0.003, "{}", found.bpm);
        assert_eq!(found.tempos.iter().filter(|t| t.0 == found.bpm).count(), 1);
        // Asked for by its tempo, it is the same.
        let (_, asked) = sound.beats(found.bpm);
        assert!((asked.bpm - found.bpm).abs() < 0.001 && strays(&asked.beats, &truth)[0] < 0.001);
    }

    #[test]
    fn a_hand_played_beat_follows_its_strokes() {
        let mut noise = Noise(11);
        let mut truth = vec![0.6];
        for k in 1..170 {
            truth.push(truth[k - 1] + 0.5 * (1.0 + 0.025 * (k as f64 / 9.0).sin()) + 0.004 * noise.next());
        }
        let mut sound = Sound::of(truth[169] + 1.0);
        for (k, &t) in truth.iter().enumerate() {
            sound.chord(t + 0.004 + 0.013 * (noise.next() + 1.0), 3500.0, 0.012);
            if !(80..96).contains(&k) {
                sound.hat(t, 1500.0, &mut noise);
            }
        }
        let (heard, found) = sound.beats(0.0);
        let (before, after) = (strays(&heard.beats, &truth), strays(&found.beats, &truth));
        // All but the sixteen nothing is struck in, and those no worse than they were heard.
        assert!(after[20] < 0.001 && after[0] < before[0] + 0.001, "{:?} from {:?}", &after[..24], &before[..24]);
        assert_eq!(found.bpm, heard.bpm);
    }

    #[test]
    fn a_cut_song_is_two_lines_of_one_tempo() {
        let beat = 60.0 / 128.0;
        let mut truth: Vec<f64> = (0..90).map(|k| 0.31 + beat * f64::from(k)).collect();
        let again = truth[89] + beat * 1.37;
        truth.extend((0..90).map(|k| again + beat * f64::from(k)));
        let mut noise = Noise(3);
        let mut sound = Sound::of(truth[179] + 1.0);
        for &t in &truth {
            sound.chord(t + 0.004 + 0.013 * (noise.next() + 1.0), 3500.0, 0.012);
            sound.hat(t, 1500.0, &mut noise);
        }
        let (_, found) = sound.beats(0.0);
        let after = strays(&found.beats, &truth);
        // At the cut the beat may be lost for a few.
        assert!(after[6] < 0.001, "{:?}", &after[..12]);
        assert!((found.bpm - 128.0).abs() < 0.005, "{}", found.bpm);
    }

    #[test]
    fn a_change_of_tempo_ends_a_line() {
        let mut truth: Vec<f64> = (0..100).map(|k| 0.4 + 0.5 * f64::from(k)).collect();
        for _ in 0..70 {
            truth.push(truth[truth.len() - 1] + 60.0 / 123.0);
        }
        let mut noise = Noise(5);
        let mut sound = Sound::of(truth[169] + 1.0);
        for &t in &truth {
            sound.chord(t + 0.004 + 0.013 * (noise.next() + 1.0), 3500.0, 0.012);
            sound.hat(t, 1500.0, &mut noise);
        }
        let (_, found) = sound.beats(0.0);
        let after = strays(&found.beats, &truth);
        assert!(after[3] < 0.0015, "{:?}", &after[..12]);
        assert!((found.bpm - 120.0).abs() < 0.01, "{}", found.bpm);
    }

    #[test]
    fn what_nothing_is_struck_in_keeps_its_beats() {
        let mut sound = Sound::of(60.0);
        for k in 0..110 {
            sound.chord(0.5 + 0.53 * f64::from(k), 3500.0, 0.120);
        }
        let (heard, found) = sound.beats(0.0);
        assert!(heard.beats.len() > 90);
        assert!(heard == found);
        assert_eq!(find_beats(&[0.0; 6000], &[0.0; 6000], &[0; 30_000], 0.0), BeatAnalysis::default());
        assert!(treble(&[]).is_empty() && treble(&[0; 96]) == [0] && treble(&[5, 5, 900]).len() == 1);
    }

    #[test]
    fn treble_is_counted_in_half_decibels() {
        // The loudest there can be, and the same ten times less loud.
        let square: Vec<i16> = (0..9600).map(|i| if (i / 2) % 2 == 0 { 32767 } else { -32768 }).collect();
        assert_eq!(treble(&square)[50], 240);
        let less: Vec<i16> = square.iter().map(|v| v / 10).collect();
        assert_eq!(treble(&less)[50], 200);
        // A tone at 1 kHz is 47 dB less than its loudness, 3 dB under the square's.
        let tone: Vec<i16> = (0..9600).map(|i| ((f64::from(i / 2) / 48.0 * std::f64::consts::TAU).sin() * 32767.0) as i16).collect();
        assert_eq!(treble(&tone)[50], 139);
    }
}
