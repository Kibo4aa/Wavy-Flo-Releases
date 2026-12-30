//! Lyric Motion (lyric_motion.cpp): sung lines laid out as moving type, in
//! time with the song. A lyrics file is read as it is (an .lrc with
//! [mm:ss.xx] times, or plain lines with none); plain lines are laid over the
//! song's playing bars. Each line becomes a handful of layers -- the words,
//! a large key character on a highlight, a rule drawn on beside them, a small
//! line number -- that arrive as it is sung and leave before the next. Quiet
//! lines are set small and written on; lines over the loud parts of the song
//! are set large and punch in, pulsing with the beat.

use std::sync::Arc;

use crate::beats::BeatAnalysis;
use crate::edit::{pulse_on_markers, PulseSettings};
use crate::keys;
use crate::project::{slot, Color, Json, Layer, Marker, Object, Property, TextStroke, Wtf8};
use crate::subtitles::{looks_like_ass, looks_like_subtitles, parse_ass_cues, parse_subtitle_cues, take_sung_times};
use crate::sung::{self, SungMark};

/// A line and when it is sung, in seconds into the song (-1 when untimed).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LyricCue {
    pub start: f64,
    pub end: f64,
    pub text: String,
    /// When each of its words is sung, in the order they come, when the file
    /// says: an enhanced .lrc's or a WebVTT's word times, an .ass's syllables.
    pub sung: Vec<SungMark>,
}

/// LyricMotionOptions.
#[derive(Clone, Debug)]
pub struct LyricMotionOptions {
    /// The words, and the large key character and loud lines.
    pub font: String,
    pub key_font: String,
    pub ink: Color,
    pub accent: Color,
    /// 0 by the music, 1 always written on, 2 always punched in.
    pub style: i32,
    /// Seconds, for pulses.
    pub beats: Vec<f64>,
    /// Spans of the song set large, in seconds.
    pub loud: Vec<(f64, f64)>,
    /// Where quiet lines may sit; empty for the thirds.
    pub places: Vec<(f64, f64)>,
    pub fps: f64,
    pub width: i32,
    pub height: i32,
    /// Where second 0 of the song sits on the timeline.
    pub song_start_frame: f64,
}

impl Default for LyricMotionOptions {
    fn default() -> LyricMotionOptions {
        LyricMotionOptions {
            font: "Yu Gothic".into(),
            key_font: "Yu Gothic".into(),
            ink: Color::from_str("#fff4f8"),
            accent: Color::from_str("#ff7fae"),
            style: 0,
            beats: Vec::new(),
            loud: Vec::new(),
            places: Vec::new(),
            fps: 30.0,
            width: 1920,
            height: 1080,
            song_start_frame: 0.0,
        }
    }
}

/// "m:ss" or "m:ss.xx" in seconds (\d+:\d+(?:[.:]\d+)? when `colon` lets a
/// ':' stand for the point, as an .lrc's stamps may).
fn stamp_seconds(body: &str, colon: bool) -> Option<f64> {
    let digits = |t: &str| !t.is_empty() && t.bytes().all(|b| b.is_ascii_digit());
    let (m, s) = body.split_once(':')?;
    let (whole, fraction) = match s.find(|c| c == '.' || (colon && c == ':')) {
        Some(at) => (&s[..at], Some(&s[at + 1..])),
        None => (s, None),
    };
    if !digits(m) || !digits(whole) || fraction.is_some_and(|f| !digits(f)) {
        return None;
    }
    let seconds = match fraction {
        Some(f) => format!("{whole}.{f}"),
        None => whole.to_string(),
    };
    Some(m.parse::<f64>().ok()? * 60.0 + seconds.parse::<f64>().ok()?)
}

/// The time stamps leading a line, "[mm:ss.xx]" each, and the rest of it.
fn leading_stamps(raw: &str) -> (Vec<f64>, &str) {
    let mut stamps = Vec::new();
    let mut rest = raw;
    while let Some(inner) = rest.strip_prefix('[') {
        let Some(close) = inner.find(']') else { break };
        let Some(seconds) = stamp_seconds(&inner[..close], true) else { break };
        stamps.push(seconds);
        rest = &inner[close + 1..];
    }
    (stamps, rest)
}

/// One trimmed line of a lyrics file, its byte-order mark taken off; None
/// for a blank line or a comment.
fn clean_line(raw: &str) -> Option<&str> {
    let raw = raw.trim();
    let raw = raw.strip_prefix('\u{FEFF}').unwrap_or(raw).trim();
    (!raw.is_empty() && !raw.starts_with('#')).then_some(raw)
}

/// A line sung again later is sung the same way, its word times that much
/// later.
fn later(times: &[SungMark], by: f64) -> Vec<SungMark> {
    times.iter().map(|m| SungMark { seconds: m.seconds + by, at: m.at }).collect()
}

/// parseLyricCues: a subtitle file's cues with their own starts and ends; an
/// .lrc (its times kept, "[ti:...]" tags dropped, word times kept apart) or
/// plain text, one line each. Whether it had times. A timed line ends at the
/// next one's start, at most ten seconds on.
pub fn parse_lyric_cues(content: &str) -> (Vec<LyricCue>, bool) {
    if looks_like_subtitles(content) {
        return (parse_subtitle_cues(content, " "), true);
    }
    let mut with_times: Vec<LyricCue> = Vec::new();
    let mut plain: Vec<LyricCue> = Vec::new();
    for raw in content.split('\n') {
        let Some(raw) = clean_line(raw) else { continue };
        let (stamps, rest) = leading_stamps(raw);
        let (text, times) = take_sung_times(rest);
        if stamps.is_empty() {
            if !raw.starts_with('[') {
                plain.push(LyricCue { start: -1.0, end: -1.0, text: raw.to_string(), sung: Vec::new() });
            }
            continue;
        }
        // An empty timed line is a pause: it ends the line before it.
        for &s in &stamps {
            with_times.push(LyricCue { start: s, end: -1.0, text: text.clone(), sung: later(&times, s - stamps[0]) });
        }
    }
    if with_times.is_empty() {
        return (plain, false);
    }
    with_times.sort_by(|a, b| a.start.total_cmp(&b.start));
    let mut out = Vec::new();
    for i in 0..with_times.len() {
        let mut c = with_times[i].clone();
        let next = with_times.get(i + 1).map_or(c.start + 5.0, |n| n.start);
        c.end = (next - 0.08).min(c.start + 10.0);
        if !c.text.is_empty() && c.end > c.start + 0.2 {
            out.push(c);
        }
    }
    (out, true)
}

/// parseLyricTimes: one time per line -- seconds, or [mm:ss.xx] -- "#" lines left out.
pub fn parse_lyric_times(content: &str) -> Vec<f64> {
    let mut times = Vec::new();
    for raw in content.split('\n') {
        let Some(raw) = clean_line(raw) else { continue };
        let bare = raw.strip_prefix('[').unwrap_or(raw);
        let bare = bare.strip_suffix(']').unwrap_or(bare);
        if let Some(seconds) = stamp_seconds(bare, false) {
            times.push(seconds);
        } else if let Ok(seconds) = raw.parse::<f64>() {
            times.push(seconds);
        }
    }
    times
}

/// applyLyricTimes: each line given its time, in order; a time beyond the
/// last line is where it ends. False when there are fewer times than lines.
pub fn apply_lyric_times(cues: &mut [LyricCue], times: &[f64]) -> bool {
    if cues.is_empty() || times.len() < cues.len() {
        return false;
    }
    let n = cues.len();
    for i in 0..n {
        cues[i].start = times[i];
        let next = times.get(i + 1).copied().unwrap_or(times[i] + 5.0);
        // The last line keeps all the time it is given; the others stop short of the next.
        cues[i].end = if i + 1 == n && i + 1 < times.len() { next } else { (next - 0.08).min(times[i] + 10.0) };
    }
    true
}

/// lyricCuesToLrc: mm:ss.xx stamps, the word times put back among the words
/// as an enhanced .lrc has them.
pub fn lyric_cues_to_lrc(cues: &[LyricCue]) -> String {
    let stamp = |seconds: f64| {
        let hundredths = (seconds.max(0.0) * 100.0).round() as i64;
        format!("{:02}:{:02}.{:02}", hundredths / 6000, (hundredths / 100) % 60, hundredths % 100)
    };
    let mut out = String::new();
    for c in cues {
        let mut words = c.text.clone();
        let mut marks = c.sung.clone();
        marks.sort_by_key(|m| m.at);
        for m in marks.iter().rev() {
            let mut at = m.at.min(words.len());
            while !words.is_char_boundary(at) {
                at -= 1;
            }
            words.insert_str(at, &format!("<{}>", stamp(m.seconds)));
        }
        out += &format!("[{}]{words}\n", stamp(c.start));
    }
    out
}

/// Loudness per second: the mean of the fine RMS levels (`per_second` a second).
fn loudness_per_second(rms: &[u8], per_second: usize) -> Vec<f64> {
    let per = per_second.max(1);
    (0..rms.len() / per).map(|s| rms[s * per..(s + 1) * per].iter().map(|&v| f64::from(v)).sum::<f64>() / per as f64).collect()
}

fn percentile(values: &[f64], p: f64) -> f64 {
    if values.is_empty() {
        return 0.0;
    }
    let mut sorted = values.to_vec();
    sorted.sort_by(f64::total_cmp);
    sorted[(p.clamp(0.0, 1.0) * (sorted.len() - 1) as f64) as usize]
}

/// The beats that begin bars: of the four ways of counting, the one whose
/// beats hit hardest.
fn downbeats(beat: &BeatAnalysis) -> Vec<f64> {
    if beat.beats.len() < 8 {
        return beat.beats.clone();
    }
    let (mut best, mut phase) = (-1.0, 0);
    for k in 0..4 {
        let picked: Vec<f64> = (k..beat.beats.len()).step_by(4).map(|i| beat.strengths.get(i).copied().unwrap_or(0.0)).collect();
        if !picked.is_empty() {
            let mean = picked.iter().sum::<f64>() / picked.len() as f64;
            if mean > best {
                best = mean;
                phase = k;
            }
        }
    }
    (phase..beat.beats.len()).step_by(4).map(|i| beat.beats[i]).collect()
}

/// loudSpans: the loud stretches of the song, in seconds.
pub fn loud_spans(rms: &[u8], per_second: usize) -> Vec<(f64, f64)> {
    let level = loudness_per_second(rms, per_second);
    let mut spans: Vec<(f64, f64)> = Vec::new();
    if level.len() < 8 {
        return spans;
    }
    // Smoothed over four seconds, against the loud end of the song.
    let smooth: Vec<f64> = (0..level.len())
        .map(|i| {
            let (a, b) = (i.saturating_sub(2), (i + 2).min(level.len() - 1));
            level[a..=b].iter().sum::<f64>() / (b - a + 1) as f64
        })
        .collect();
    let threshold = percentile(&smooth, 0.9) * 0.86;
    let mut from = -1.0;
    for i in 0..=smooth.len() {
        let loud = i < smooth.len() && smooth[i] >= threshold;
        if loud && from < 0.0 {
            from = i as f64;
        }
        if !loud && from >= 0.0 {
            if i as f64 - from >= 8.0 {
                match spans.last_mut() {
                    // Close to the last one: one span.
                    Some(last) if from - last.1 < 4.0 => last.1 = i as f64,
                    _ => spans.push((from, i as f64)),
                }
            }
            from = -1.0;
        }
    }
    spans
}

/// fitLyricCues: plain lines laid over the song, from where the singing is
/// likely to begin to where the music ends, one to every bar or two, on the
/// downbeats, the quiet stretches left empty. A first draft.
pub fn fit_lyric_cues(cues: &mut [LyricCue], rms: &[u8], per_second: usize, beat: &BeatAnalysis) {
    if cues.is_empty() {
        return;
    }
    let level = loudness_per_second(rms, per_second);
    let bars = downbeats(beat);
    let seconds = rms.len() as f64 / per_second.max(1) as f64;
    let n = cues.len() as f64;
    if bars.len() < 4 || level.is_empty() {
        for (i, c) in cues.iter_mut().enumerate() {
            c.start = 2.0 + (seconds - 4.0) * i as f64 / n;
            c.end = c.start + (seconds - 4.0) / n - 0.1;
        }
        return;
    }
    let on = percentile(&level, 0.9) * 0.3;
    let playing = |t: f64| level[(t as i64).clamp(0, level.len() as i64 - 1) as usize] >= on;
    // Singing starts after an intro of a few bars and stops before the tail.
    let mut first = 0;
    while first < bars.len() && !playing(bars[first] + 0.5) {
        first += 1;
    }
    let first = (bars.len() - 1).min(first + 4);
    let mut last = bars.len() - 1;
    while last > first && !playing(bars[last] - 0.5) {
        last -= 1;
    }
    let last = if last > first + 2 { last - 2 } else { last };
    let mut usable: Vec<f64> = (first..last).filter(|&b| playing(bars[b] + 1.0)).map(|b| bars[b]).collect();
    if usable.is_empty() {
        usable.push(bars[first]);
    }
    let bar_length = if bars.len() > 1 { (bars[bars.len() - 1] - bars[0]) / (bars.len() - 1) as f64 } else { 2.4 };
    let u = usable.len();
    for (i, c) in cues.iter_mut().enumerate() {
        let at = (u - 1).min((i as f64 * u as f64 / n) as usize);
        let next = (u - 1).min(((i + 1) as f64 * u as f64 / n) as usize);
        c.start = usable[at];
        let until = if next > at { usable[next] } else { usable[at] + 2.0 * bar_length };
        c.end = (until - 0.1).min(c.start + 3.0 * bar_length);
    }
}

fn ideograph(c: char) -> bool {
    matches!(c as u32, 0x4E00..=0x9FFF | 0x3400..=0x4DBF)
}

/// A key at layer frame `f` of `v`, eased: 0 linear, 1 in and out, 2 out,
/// 3 in, 4 hold, 6 a strong ease out.
fn key(p: &mut Property, f: f64, v: f64, kind: i32) {
    p.keys.edit(|list| {
        keys::set(list, f, v);
        for k in list.keys_mut().iter_mut().filter(|k| (k.frame - f).abs() < 1e-6) {
            k.custom = false;
            k.ease = keys::ease_by_name(match kind {
                0 => "linear",
                2 | 6 => "easeOut",
                3 => "easeIn",
                4 => "hold",
                _ => "easeInOut",
            });
            if kind == 6 {
                k.custom = true;
                k.curve = [0.16, 1.0, 0.3, 1.0];
            }
        }
    });
}

fn animation(pairs: &[(&str, Json)]) -> Object {
    let mut o = Object::new();
    for (k, v) in pairs {
        o.insert(k, v.clone());
    }
    o
}

/// lyricMotionLayers: the layers of every line, the first line's first;
/// each named "Lyric 07 ..." so they read in order in the timeline.
/// `measure(font, pixels, text)` is how wide a line is set.
pub fn lyric_motion_layers(cues: &[LyricCue], o: &LyricMotionOptions, measure: &mut dyn FnMut(&str, f64, &str) -> f64) -> Vec<Layer> {
    let mut out = Vec::new();
    let fps = o.fps.max(1.0);
    let (w, h) = (f64::from(o.width), f64::from(o.height));
    let places = if o.places.is_empty() { vec![(w * 0.35, h * 0.42), (w * 0.65, h * 0.44), (w * 0.5, h * 0.76), (w * 0.37, h * 0.3), (w * 0.63, h * 0.7)] } else { o.places.clone() };
    let frame = |seconds: f64| o.song_start_frame + seconds * fps;
    let is_loud = |c: &LyricCue| match o.style {
        1 => false,
        2 => true,
        _ => {
            let mid = (c.start + c.end) / 2.0;
            o.loud.iter().any(|&(a, b)| mid >= a && mid < b)
        }
    };
    let beat_markers: Vec<Marker> = o.beats.iter().map(|&t| Marker { frame: frame(t), label: Wtf8::new(), beat: true, ..Default::default() }).collect();
    let n = Json::Integer;
    let d = Json::Double;
    let yes = Json::Bool(true);
    let mut quiet_index = 0usize;
    // Word times: the words take the accent as they are sung, keyed on whole
    // frames of the layer's own.
    let sing = |l: &mut Layer, c: &LyricCue| {
        let mut keys = sung::shares(&c.text, c.sung.clone(), c.start, c.end);
        for k in &mut keys {
            k.0 = (frame(k.0) - l.start).round();
        }
        sung::add_sweep(l, &keys, &o.accent.name());
    };
    for (i, cue) in cues.iter().enumerate() {
        let number = format!("{:02}", i + 1);
        let tag = format!("Lyric {number}");
        // The line arrives a little before it is sung and is gone as the next begins.
        let from = (frame(cue.start) - 4.0).floor();
        let to = frame(cue.end.max(cue.start + 1.0)).ceil();
        let length = (to - from).max(20.0);
        let letters = cue.text.chars().filter(|c| !c.is_whitespace()).count().max(1);
        // Every piece of the line drifts the same way while it lasts.
        let side = if i % 2 == 1 { 1.0 } else { -1.0 };
        let drift = (side * 26.0, -18.0);
        let base = |l: &mut Layer, name: &str| {
            l.name = Wtf8::from(format!("{tag} {name}"));
            l.named_by_hand = true;
            l.start = from;
            l.duration = length;
        };
        let movement = |l: &mut Layer, at: (f64, f64), by: (f64, f64)| {
            l.p[slot::POSITION_X] = Property::default();
            l.p[slot::POSITION_Y] = Property::default();
            key(&mut l.p[slot::POSITION_X], 0.0, at.0, 0);
            key(&mut l.p[slot::POSITION_X], length, at.0 + by.0, 0);
            key(&mut l.p[slot::POSITION_Y], 0.0, at.1, 0);
            key(&mut l.p[slot::POSITION_Y], length, at.1 + by.1, 0);
        };
        let text_layer = |text: &str, font: &str, size: f64| {
            let mut l = Layer::new();
            l.kind = Wtf8::from("text");
            l.text = Wtf8::from(text);
            l.font = Wtf8::from(font);
            l.font_size = size;
            l.color = o.ink;
            l
        };
        if is_loud(cue) {
            // Loud: large, the letters punching in one after another, an
            // outline echo behind, the whole line pulsing with the beat.
            let size = match letters {
                0..=6 => 170.0,
                7..=11 => 124.0,
                12..=18 => 92.0,
                _ => 70.0,
            };
            let at = (w / 2.0, if i % 2 == 1 { h * 0.72 } else { h * 0.5 });
            let mut words = text_layer(&cue.text, &o.key_font, size);
            words.bold = true;
            words.tracking = size * 0.08;
            words.shadow = 8.0;
            words.applied_effects.insert("Drop Shadow", Json::Bool(true));
            base(&mut words, "(words)");
            movement(&mut words, at, (side * 14.0, 0.0));
            let delay = ((length * 0.3) / letters as f64).clamp(1.0, 4.0);
            words.character_animation = animation(&[
                ("enabled", yes.clone()),
                ("scale", n(240)),
                ("opacity", n(0)),
                ("y", n(0)),
                ("delay", d(delay)),
                ("separateOut", yes.clone()),
                ("outScale", n(60)),
                ("outOpacity", n(0)),
                ("outY", n(-30)),
                ("outDelay", n(1)),
                ("wiggleSpeed", n(5)),
                ("wigglePosition", n(3)),
            ]);
            words.p[slot::STRENGTH_IN] = Property::default();
            words.p[slot::STRENGTH_OUT] = Property::default();
            key(&mut words.p[slot::STRENGTH_IN], 0.0, 0.0, 6);
            key(&mut words.p[slot::STRENGTH_IN], 7.0, 100.0, 0);
            key(&mut words.p[slot::STRENGTH_OUT], length - 10.0, 0.0, 3);
            key(&mut words.p[slot::STRENGTH_OUT], length, 100.0, 0);
            let within: Vec<Marker> = beat_markers.iter().filter(|m| m.frame >= from + 8.0 && m.frame < from + length - 8.0).cloned().collect();
            let pulse = PulseSettings { move_kind: 0, strength: 0.05, settle: 6, every: 1, hand_markers: false };
            pulse_on_markers(&mut words, &within, &pulse);
            let mut echo = words.clone();
            // A layer of its own (C++ copied the id along).
            echo.id = crate::project::new_id();
            echo.character_animation = Object::new();
            echo.text_strokes = vec![TextStroke { width: 2.0, color: o.accent, mode: 1, join: 0 }];
            echo.sync_legacy_text_stroke();
            echo.text_stroke_only = true;
            echo.shadow = 0.0;
            echo.applied_effects.insert("Drop Shadow", Json::Bool(false));
            echo.color = o.accent;
            echo.name = Wtf8::from(format!("{tag} (echo)"));
            echo.p[slot::SCALE_X] = Property::default();
            key(&mut echo.p[slot::SCALE_X], 0.0, 1.35, 6);
            key(&mut echo.p[slot::SCALE_X], 10.0, 1.08, 1);
            key(&mut echo.p[slot::SCALE_X], length, 1.14, 0);
            echo.p[slot::SCALE_Y] = echo.p[slot::SCALE_X].clone();
            echo.p[slot::OPACITY] = Property::default();
            key(&mut echo.p[slot::OPACITY], 0.0, 0.0, 2);
            key(&mut echo.p[slot::OPACITY], 6.0, 0.7, 1);
            key(&mut echo.p[slot::OPACITY], length - 8.0, 0.45, 1);
            key(&mut echo.p[slot::OPACITY], length, 0.0, 0);
            pulse_on_markers(&mut echo, &within, &pulse);
            sing(&mut words, cue);
            out.push(echo);
            out.push(words);
            continue;
        }
        // Quiet: small words written on, upright when short, the line's
        // first ideograph set large on a highlight beside them, a hairline
        // drawn on and the line's number.
        let mut at = places[quiet_index % places.len()];
        quiet_index += 1;
        // Upright only when the column fits between the bars of a letterboxed frame.
        let upright = letters <= 10 && quiet_index % 3 != 0;
        if upright {
            at.1 = h * 0.5;
        }
        let key_char = cue.text.chars().find(|&c| ideograph(c)).or_else(|| cue.text.chars().find(|c| !c.is_whitespace())).map(String::from).unwrap_or_default();
        let size = if upright { 58.0f64.min(h * 0.6 / (letters as f64 * 1.18)) } else { (1500.0 / letters as f64).clamp(48.0, 74.0) };
        let shown = if upright { cue.text.chars().filter(|c| !c.is_whitespace()).map(String::from).collect::<Vec<_>>().join("\n") } else { cue.text.clone() };
        let tracking = if upright { 0.0 } else { size * 0.12 };
        let extent = if upright { letters as f64 * size * 1.18 } else { measure(&o.font, size.trunc(), &cue.text) + tracking * letters as f64 };
        let mut words = text_layer(&shown, &o.font, size);
        words.bold = false;
        words.tracking = tracking;
        words.leading = 1.18;
        // A soft shadow keeps small words readable over a bright picture.
        words.shadow = 6.0;
        words.applied_effects.insert("Drop Shadow", Json::Bool(true));
        base(&mut words, "(words)");
        movement(&mut words, at, drift);
        // Written on over the first part of the line, the way it is sung.
        let writing = (length * 0.55).clamp(12.0, 90.0);
        words.character_animation = animation(&[
            ("enabled", yes.clone()),
            ("write", yes.clone()),
            ("writeNib", n(120)),
            ("opacity", n(100)),
            ("y", n(0)),
            ("separateOut", yes.clone()),
            ("outY", n(-24)),
            ("outOpacity", n(0)),
            ("outDelay", n(1)),
        ]);
        words.p[slot::STRENGTH_IN] = Property::default();
        words.p[slot::STRENGTH_OUT] = Property::default();
        key(&mut words.p[slot::STRENGTH_IN], 0.0, 0.0, 0);
        key(&mut words.p[slot::STRENGTH_IN], writing, 100.0, 0);
        key(&mut words.p[slot::STRENGTH_OUT], length - 12.0, 0.0, 3);
        key(&mut words.p[slot::STRENGTH_OUT], length, 100.0, 0);
        sing(&mut words, cue);
        out.push(words);
        // The key character, large, on a highlight that wipes in.
        let key_size = if upright { 150.0 } else { 140.0 };
        let key_at = if upright { (at.0 + size * 0.9 + key_size * 0.55, at.1 - extent / 2.0 + key_size * 0.5) } else { (at.0 - extent / 2.0 + key_size * 0.45, at.1 - size * 0.6 - key_size * 0.55) };
        let mut mark = Layer::new();
        mark.kind = Wtf8::from("shape");
        mark.shape_kind = Wtf8::from("rect");
        mark.color = o.accent;
        base(&mut mark, "(highlight)");
        movement(&mut mark, key_at, drift);
        mark.p[slot::SHAPE_HEIGHT].base = key_size * 1.05;
        mark.p[slot::SHAPE_WIDTH] = Property::default();
        key(&mut mark.p[slot::SHAPE_WIDTH], 2.0, 0.0, 6);
        key(&mut mark.p[slot::SHAPE_WIDTH], 14.0, key_size * 1.05, 0);
        key(&mut mark.p[slot::SHAPE_WIDTH], length - 10.0, key_size * 1.05, 3);
        key(&mut mark.p[slot::SHAPE_WIDTH], length, 0.0, 0);
        mark.p[slot::OPACITY].base = 0.82;
        out.push(mark);
        let mut big = text_layer(&key_char, &o.key_font, key_size);
        big.bold = true;
        big.shadow = 5.0;
        big.applied_effects.insert("Drop Shadow", Json::Bool(true));
        base(&mut big, "(key)");
        movement(&mut big, key_at, drift);
        big.character_animation = animation(&[
            ("enabled", yes.clone()),
            ("scale", n(160)),
            ("opacity", n(0)),
            ("y", n(0)),
            ("separateOut", yes.clone()),
            ("outScale", n(80)),
            ("outOpacity", n(0)),
        ]);
        big.p[slot::STRENGTH_IN] = Property::default();
        big.p[slot::STRENGTH_OUT] = Property::default();
        key(&mut big.p[slot::STRENGTH_IN], 4.0, 0.0, 6);
        key(&mut big.p[slot::STRENGTH_IN], 14.0, 100.0, 0);
        key(&mut big.p[slot::STRENGTH_OUT], length - 10.0, 0.0, 3);
        key(&mut big.p[slot::STRENGTH_OUT], length, 100.0, 0);
        out.push(big);
        // A hairline drawn on beside the words.
        let mut rule = Layer::new();
        rule.kind = Wtf8::from("shape");
        rule.shape_kind = Wtf8::from("path");
        rule.shape_closed = false;
        rule.shape_fill = false;
        rule.stroke_width = 1.4;
        rule.stroke_color = o.ink;
        rule.color = o.ink;
        let reach = extent / 2.0 + 30.0;
        let point = |x: f64, y: f64| {
            let mut p = Object::new();
            p.insert("p", Json::Array(vec![d(x), d(y)]));
            Json::Object(p)
        };
        rule.shape_points = if upright { vec![point(0.0, -reach), point(0.0, reach)] } else { vec![point(-reach, 0.0), point(reach, 0.0)] };
        base(&mut rule, "(rule)");
        movement(&mut rule, if upright { (at.0 - size * 0.95, at.1) } else { (at.0, at.1 + size * 0.85) }, drift);
        rule.p[slot::SHAPE_TRIM_END] = Property::default();
        rule.p[slot::SHAPE_TRIM_START] = Property::default();
        key(&mut rule.p[slot::SHAPE_TRIM_END], 0.0, 0.0, 6);
        key(&mut rule.p[slot::SHAPE_TRIM_END], writing.min(30.0), 100.0, 0);
        key(&mut rule.p[slot::SHAPE_TRIM_START], length - 14.0, 0.0, 3);
        key(&mut rule.p[slot::SHAPE_TRIM_START], length, 100.0, 0);
        rule.p[slot::OPACITY].base = 0.65;
        out.push(rule);
        // The line's number, small, at the end of the rule.
        let mut label = text_layer(&format!("\u{2014} {number}"), "Helvetica Neue", 16.0);
        label.bold = false;
        label.tracking = 4.0;
        base(&mut label, "(number)");
        movement(&mut label, if upright { (at.0 - size * 0.95, at.1 + reach + 26.0) } else { (at.0 + reach - 30.0, at.1 + size * 0.85 + 22.0) }, drift);
        label.p[slot::OPACITY] = Property::default();
        key(&mut label.p[slot::OPACITY], 0.0, 0.0, 1);
        key(&mut label.p[slot::OPACITY], 12.0, 0.7, 1);
        key(&mut label.p[slot::OPACITY], length - 10.0, 0.7, 1);
        key(&mut label.p[slot::OPACITY], length, 0.0, 0);
        out.push(label);
    }
    out
}

/// Editor::parseLyrics (Layer > Import Lyrics): the lines, when each is
/// sung (seconds, -1 untimed) and when its words are, and whether there were
/// times. A subtitle cue keeps its own end and its lines as lines, an .ass
/// in the style asked for (empty: every style). An .lrc's lines are given no
/// end, and an empty timed line is left out.
pub fn parse_lyric_lines(content: &str, ass_style: &str) -> (Vec<LyricCue>, bool) {
    if looks_like_subtitles(content) {
        let cued = if looks_like_ass(content) { parse_ass_cues(content, "\n", ass_style) } else { parse_subtitle_cues(content, "\n") };
        let timed = !cued.is_empty();
        return (cued, timed);
    }
    let mut timed_lines: Vec<LyricCue> = Vec::new();
    let mut untimed: Vec<LyricCue> = Vec::new();
    for raw in content.split('\n') {
        let Some(raw) = clean_line(raw) else { continue };
        let (stamps, rest) = leading_stamps(raw);
        let (text, times) = take_sung_times(rest);
        if stamps.is_empty() {
            // "[ti:..]" style tags are dropped.
            if !raw.starts_with('[') {
                untimed.push(LyricCue { start: -1.0, end: -1.0, text: raw.to_string(), sung: Vec::new() });
            }
            continue;
        }
        if text.is_empty() {
            continue;
        }
        for &s in &stamps {
            timed_lines.push(LyricCue { start: s, end: -1.0, text: text.clone(), sung: later(&times, s - stamps[0]) });
        }
    }
    if timed_lines.is_empty() {
        return (untimed, false);
    }
    timed_lines.sort_by(|a, b| a.start.total_cmp(&b.start));
    (timed_lines, true)
}

/// createLyricLayers (Layer > Import Lyrics): one text layer per line, low in
/// the middle of the Main, starting where it is sung -- placed against the
/// first Audio layer (its start and its trim) when there is one, else from
/// the Main's start -- or spread evenly over the Main when the lines have
/// no times. A subtitle cue ends where it says, a timed lyric line when the
/// next begins, seven seconds on at most. Lines with word times colour their
/// words as they are sung (their Sung animation). The first line first, and
/// how many are sung.
pub fn import_lyric_layers(scene: &crate::project::Scene, lines: &[LyricCue], timed: bool) -> (Vec<Layer>, usize) {
    let fps_f = f64::from(scene.fps.max(1));
    let frames = f64::from(scene.frames);
    let song = scene.layers.iter().find(|l| l.kind == "audio").map(|l| (l.start, l.source_offset_ms));
    let mut starts: Vec<f64> = lines.iter().map(|c| c.start).collect();
    if !timed {
        let span = (frames / fps_f - 4.0).max(1.0);
        for (i, s) in starts.iter_mut().enumerate() {
            *s = 2.0 + span * i as f64 / lines.len() as f64;
        }
    }
    let frame_of = |seconds: f64| match song {
        Some((start, offset_ms)) => (seconds - offset_ms / 1000.0) * fps_f + start,
        None => seconds * fps_f,
    };
    let mut made = Vec::new();
    let mut sung_lines = 0;
    for (i, cue) in lines.iter().enumerate() {
        let start_frame = frame_of(starts[i]);
        let cued = cue.end > starts[i];
        let mut end_frame = if cued { frame_of(cue.end) } else { starts.get(i + 1).map_or(start_frame + 5.0 * fps_f, |&s| frame_of(s)) };
        if !cued {
            end_frame = end_frame.min(start_frame + 7.0 * fps_f);
        }
        if start_frame >= frames || end_frame <= 0.0 {
            continue;
        }
        let mut l = Layer::new();
        l.kind = Wtf8::from("text");
        l.text = Wtf8::from(cue.text.as_str());
        l.color = Color::from_str("white");
        l.font_size = (1500.0 / cue.text.encode_utf16().count().max(8) as f64).clamp(56.0, 120.0) * f64::from(scene.width) / 1920.0;
        l.p[slot::POSITION_X].base = f64::from(scene.width) / 2.0;
        l.p[slot::POSITION_Y].base = f64::from(scene.height) * 0.83;
        l.glow = 14.0;
        l.shadow = 8.0;
        l.start = start_frame.floor().max(0.0);
        l.duration = ((end_frame - start_frame).ceil() + if cued { 8.0 } else { 20.0 }).max(30.0);
        // Letters rise in over half a second and leave the same way, eased.
        l.character_animation = animation(&[("enabled", Json::Bool(true)), ("delay", Json::Integer(2)), ("outDelay", Json::Integer(1)), ("y", Json::Integer(40)), ("opacity", Json::Integer(0))]);
        let duration = l.duration;
        l.p[slot::STRENGTH_IN].keys.edit(|list| {
            keys::set(list, 0.0, 0.0);
            keys::set(list, 14.0, 100.0);
        });
        l.p[slot::STRENGTH_OUT].keys.edit(|list| {
            keys::set(list, duration - 14.0, 0.0);
            keys::set(list, duration, 100.0);
        });
        crate::project::ease_straight_stretches(&mut l.p[slot::STRENGTH_IN]);
        crate::project::ease_straight_stretches(&mut l.p[slot::STRENGTH_OUT]);
        crate::edit::follow_text_name(&mut l);
        // Word times: the words take a colour as they are sung (the Sung
        // animation, its Range End keyed on whole frames), by the line's end.
        if !cue.sung.is_empty() {
            let ends = if cued { cue.end } else { starts.get(i + 1).copied().unwrap_or(starts[i] + 5.0).min(starts[i] + 7.0) };
            let mut keys = sung::shares(&cue.text, cue.sung.clone(), starts[i], ends);
            for k in &mut keys {
                k.0 = (frame_of(k.0) - l.start).round();
            }
            if sung::add_sweep(&mut l, &keys, "#ff7fae").is_some() {
                sung_lines += 1;
            }
        }
        made.push(l);
    }
    (made, sung_lines)
}

/// The layers put on top of a Main's stack, in `group`, each over the one
/// before: the last of `layers` ends up on top -- within a line of Lyric
/// Motion, its key character over its highlight, its words over their echo.
pub fn place_on_top(scene: &mut crate::project::Scene, layers: Vec<Layer>, group: &Wtf8) -> usize {
    let n = layers.len();
    for mut l in layers {
        l.group_id = group.clone();
        scene.layers.insert(0, Arc::new(l));
    }
    n
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lrc_and_plain_lines_read() {
        let (cues, timed) = parse_lyric_cues("[ti:Song]\n[00:01.50]First <00:02.00>line\n\n# a note\n[00:04.00][00:20.00]Again\n[00:06.00]\n[00:08.00]Last");
        assert!(timed);
        let shown: Vec<(f64, f64, &str)> = cues.iter().map(|c| (c.start, (c.end * 100.0).round() / 100.0, c.text.as_str())).collect();
        assert_eq!(shown, vec![(1.5, 3.92, "First line"), (4.0, 5.92, "Again"), (8.0, 18.0, "Last"), (20.0, 24.92, "Again")]);
        // Stamps as the .lrc writes them, and nothing that only looks like one.
        assert_eq!(leading_stamps("[01:02:50][1:2.5]x").0, vec![62.5, 62.5]);
        assert_eq!(leading_stamps("[01:02.]x").0, Vec::<f64>::new());
        assert_eq!(take_sung_times("a<00:01.5>b<1:2:3:4>c").0, "ab<1:2:3:4>c");
        let (plain, timed) = parse_lyric_cues("\u{FEFF}one\ntwo\n");
        assert!(!timed && plain.len() == 2 && plain[0].text == "one");
        let times = parse_lyric_times("# taps\n1.25\n[00:03.50]\n00:07\n");
        assert_eq!(times, vec![1.25, 3.5, 7.0]);
        let mut cues = plain.clone();
        assert!(apply_lyric_times(&mut cues, &times));
        assert_eq!((cues[0].start, cues[1].start, cues[1].end), (1.25, 3.5, 7.0));
        assert_eq!(lyric_cues_to_lrc(&cues[..1]), "[00:01.25]one\n");
    }

    #[test]
    fn lines_become_layers() {
        let cues = vec![
            LyricCue { start: 1.0, end: 3.0, text: "\u{304D}\u{307F}\u{306E}\u{58F0}".into(), ..Default::default() },
            LyricCue { start: 3.0, end: 6.0, text: "LOUD LINE HERE".into(), ..Default::default() },
        ];
        let o = LyricMotionOptions { loud: vec![(4.0, 10.0)], beats: vec![3.5, 4.0, 4.5, 5.0], ..LyricMotionOptions::default() };
        let layers = lyric_motion_layers(&cues, &o, &mut |_, size, text| size * 0.6 * text.chars().count() as f64);
        assert_ne!(layers[5].id, layers[6].id);
        let names: Vec<String> = layers.iter().map(|l| l.name.to_string()).collect();
        assert_eq!(names, ["Lyric 01 (words)", "Lyric 01 (highlight)", "Lyric 01 (key)", "Lyric 01 (rule)", "Lyric 01 (number)", "Lyric 02 (echo)", "Lyric 02 (words)"]);
        // The key character is the line's first ideograph.
        assert_eq!(layers[2].text.to_string(), "\u{58F0}");
        // The loud line pulses on the beats inside it.
        assert!(layers[6].p[slot::SCALE_X].keys.len() > 2);
        // Import Lyrics: against the song layer, at 30 fps second 1.0 of a
        // song trimmed by half a second and starting at frame 15 is frame 30.
        let (lines, timed) = parse_lyric_lines("[00:01.00]First <00:01.50>word\n[00:03.00]\n[00:02.00]Second\n", "");
        assert!(timed);
        assert_eq!(lines.iter().map(|c| (c.start, c.text.as_str())).collect::<Vec<_>>(), vec![(1.0, "First word"), (2.0, "Second")]);
        let mut scene = crate::project::Scene::default();
        (scene.fps, scene.frames, scene.width, scene.height) = (30, 300, 1920, 1080);
        let mut song = Layer::new();
        song.kind = Wtf8::from("audio");
        (song.start, song.source_offset_ms) = (15.0, 500.0);
        scene.layers.push(Arc::new(song));
        let (made, sung) = import_lyric_layers(&scene, &lines, true);
        assert_eq!(sung, 1);
        assert_eq!(made.iter().map(|l| (l.start, l.duration, l.name.to_string())).collect::<Vec<_>>(), vec![(30.0, 50.0, "First word".into()), (60.0, 170.0, "Second".into())]);
        assert_eq!((made[0].p[slot::POSITION_X].base, made[0].p[slot::POSITION_Y].base), (960.0, 1080.0 * 0.83));
        // The first line ends up on top.
        let group = Wtf8::new();
        place_on_top(&mut scene, made.into_iter().rev().collect(), &group);
        assert_eq!(scene.layers[0].text.to_string(), "First word");
    }

    /// The C++ test's cases: subtitle cues start and end where they say, and
    /// an enhanced .lrc's words are coloured as they are sung.
    #[test]
    fn subtitle_cues_keep_their_ends_and_sung_words_take_a_colour() {
        let mut scene = crate::project::Scene::default();
        (scene.fps, scene.frames, scene.width, scene.height) = (30, 300, 640, 360);
        let srt = "1\r\n00:00:01,000 --> 00:00:02,500\r\n<i>Hello</i>\r\nworld\r\n\r\n2\r\n00:00:02,600 --> 00:00:03,000\r\n{\\an8}Again\r\n";
        let (lines, timed) = parse_lyric_lines(srt, "");
        let (made, sung) = import_lyric_layers(&scene, &lines, timed);
        assert_eq!(sung, 0);
        assert_eq!(made.iter().map(|l| (l.text.to_string(), l.start, l.duration)).collect::<Vec<_>>(), vec![("Hello\nworld".into(), 30.0, 53.0), ("Again".into(), 78.0, 30.0)]);

        let enhanced = "[ti:Sung]\n[00:01.00]<00:01.00>Hel<00:01.50>lo <00:02.00>world<00:03.00>\n[00:03.50]Plain line\n";
        let (lines, timed) = parse_lyric_lines(enhanced, "");
        assert_eq!(lines.iter().map(|c| c.sung.len()).collect::<Vec<_>>(), vec![4, 0]);
        // Written out again, the word times go back among the words.
        assert_eq!(lyric_cues_to_lrc(&lines[..1]), "[00:01.00]<00:01.00>Hel<00:01.50>lo <00:02.00>world<00:03.00>\n");
        let (made, sung) = import_lyric_layers(&scene, &lines, timed);
        assert_eq!((made.len(), sung), (2, 1));
        let animators = crate::edit::text_animator_list(&made[0], true);
        assert_eq!(animators.len(), 2);
        let (uid, _) = animators.iter().find(|(_, settings)| settings.text("name").to_string() == "Sung").expect("a Sung animation");
        let at = made[0].find_extra(&crate::project::text_animation_curve(uid, "Range End")).expect("a Range End");
        let keys: Vec<String> = made[0].at(at).unwrap().keys.keys().iter().map(|k| format!("{}:{}", k.frame, k.value)).collect();
        assert_eq!(keys.join(" "), "0:0 15:30 30:50 60:100");
        // The line's own In and Out stay, and it is the one being edited.
        assert_ne!(&crate::edit::text_animator_uid(&made[0].character_animation), uid);
    }
}
