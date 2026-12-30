//! Subtitle files (lyric_motion.cpp): SubRip, WebVTT and Advanced SubStation
//! Alpha read into cues, with the word times their karaoke markup gives, and
//! the word times of an enhanced .lrc (takeSungTimes).

use std::collections::HashSet;

use crate::lyrics::LyricCue;
use crate::sung::SungMark;

/// The white space a pattern's \s stands for in the C++ (ASCII only).
fn space(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\n' | '\x0B' | '\x0C' | '\r')
}

/// Up to `most` digits at the start of `s`, at least one: their value and
/// what follows.
fn digits(s: &str, most: usize) -> Option<(f64, &str)> {
    let count = s.bytes().take(most).take_while(u8::is_ascii_digit).count();
    (count > 0).then(|| (s[..count].parse().unwrap_or(f64::MAX), &s[count..]))
}

/// One to three digits of a second's fraction, after its point.
fn fraction(s: &str) -> Option<(f64, &str)> {
    let count = s.bytes().take(3).take_while(u8::is_ascii_digit).count();
    let value: f64 = s[..count].parse().ok()?;
    Some((value / 10f64.powi(count as i32), &s[count..]))
}

/// "mm:ss.fff" of a cue's timing line: seconds, and what follows.
fn minutes(s: &str) -> Option<(f64, &str)> {
    let (m, rest) = digits(s, 2)?;
    let (sec, rest) = digits(rest.strip_prefix(':')?, 2)?;
    let (part, rest) = fraction(rest.strip_prefix([',', '.'])?)?;
    Some((m * 60.0 + sec + part, rest))
}

/// "h:mm:ss.fff", or with the hours left out.
fn cue_time(s: &str) -> Option<(f64, &str)> {
    if let Some((hours, rest)) = digits(s, usize::MAX) {
        if let Some((seconds, rest)) = rest.strip_prefix(':').and_then(minutes) {
            return Some((hours * 3600.0 + seconds, rest));
        }
    }
    minutes(s)
}

/// A cue's timing line -- "00:00:12,345 --> 00:00:15,000" in SubRip,
/// "00:12.345 --> 00:15.000 align:start" in WebVTT: its two times in seconds.
pub fn subtitle_timing(line: &str) -> Option<(f64, f64)> {
    let (start, rest) = cue_time(line.trim_start_matches(space))?;
    let rest = rest.trim_start_matches(space).strip_prefix("-->")?;
    let (end, _) = cue_time(rest.trim_start_matches(space))?;
    Some((start, end))
}

/// A word time written at byte `at` of `text`, "<...>" or "[...]": what is
/// inside it and where it ends.
fn time_stamp(text: &str, at: usize) -> Option<(&str, usize)> {
    let bytes = text.as_bytes();
    let run = |from: usize, of: fn(u8) -> bool| bytes[from..].iter().take_while(|&&b| of(b)).count();
    match bytes[at] {
        b'<' => {
            let n = run(at + 1, |b| b.is_ascii_digit() || b == b':' || b == b'.');
            (n > 0 && bytes.get(at + 1 + n) == Some(&b'>')).then(|| (&text[at + 1..at + 1 + n], at + 2 + n))
        }
        b'[' => {
            let digit: fn(u8) -> bool = |b| b.is_ascii_digit();
            let mut end = at + 1;
            let n = run(end, digit);
            if n == 0 || bytes.get(end + n) != Some(&b':') {
                return None;
            }
            end += n + 1;
            let n = run(end, digit);
            if n == 0 {
                return None;
            }
            end += n;
            if matches!(bytes.get(end), Some(b'.' | b':')) {
                let n = run(end + 1, digit);
                if n > 0 {
                    end += n + 1;
                }
            }
            (bytes.get(end) == Some(&b']')).then(|| (&text[at + 1..end], end + 1))
        }
        _ => None,
    }
}

/// The seconds a word time says: "mm:ss.xx", "hh:mm:ss.ttt", or "mm:ss:xx".
fn stamp_value(inside: &str) -> Option<f64> {
    let parts: Vec<&str> = inside.split(':').collect();
    let number = |t: &str| t.parse::<f64>().ok().filter(|v| *v >= 0.0);
    let seconds = match parts.as_slice() {
        [m, s] => number(m)? * 60.0 + number(s)?,
        [h, m, s] if s.contains('.') => number(h)? * 3600.0 + number(m)? * 60.0 + number(s)?,
        // The hundredths after a second colon.
        [m, s, x] => number(m)? * 60.0 + number(s)? + number(x)? / 10f64.powi(x.len() as i32),
        _ => return None,
    };
    seconds.is_finite().then_some(seconds)
}

/// takeSungTimes: the word times among a line's words -- "<mm:ss.xx>" or
/// "[mm:ss.xx]" -- taken out and kept as when the words after each are sung.
/// The words trimmed, and the marks at their byte places in them.
pub fn take_sung_times(text: &str) -> (String, Vec<SungMark>) {
    let mut words = String::new();
    let mut found: Vec<SungMark> = Vec::new();
    let (mut from, mut at) = (0, 0);
    while at < text.len() {
        let Some((inside, end)) = time_stamp(text, at) else {
            at += 1;
            continue;
        };
        // Not a time: left in the words.
        if let Some(seconds) = stamp_value(inside) {
            words += &text[from..at];
            from = end;
            found.push(SungMark { seconds, at: words.len() });
        }
        at = end;
    }
    words += &text[from..];
    let lead = words.len() - words.trim_start().len();
    let words = words.trim().to_string();
    for mark in &mut found {
        mark.at = mark.at.saturating_sub(lead).min(words.len());
    }
    (words, found)
}

/// A file's text with its line ends made "\n" and its byte-order mark taken off.
fn unix_lines(content: &str) -> String {
    let text = content.replace("\r\n", "\n").replace('\r', "\n");
    text.strip_prefix('\u{FEFF}').map(str::to_string).unwrap_or(text)
}

// ---- Advanced SubStation Alpha (.ass, .ssa) --------------------------------

/// "H:MM:SS.cc": the fraction in hundredths, or in as many digits as written.
fn ass_seconds(written: &str) -> Option<f64> {
    let s = written.trim_matches(space);
    let (h, rest) = digits(s, usize::MAX)?;
    let (m, rest) = digits(rest.strip_prefix(':')?, 2)?;
    let (sec, rest) = digits(rest.strip_prefix(':')?, 2)?;
    let (part, rest) = match rest.strip_prefix(['.', ',']) {
        Some(r) => fraction(r)?,
        None => (0.0, rest),
    };
    rest.is_empty().then_some(h * 3600.0 + m * 60.0 + sec + part)
}

struct AssEvent {
    comment: bool,
    start: f64,
    end: f64,
    style: String,
    effect: String,
    words: String,
}

/// The lines of a file's [Events], in the order they come.
fn ass_events(content: &str) -> Vec<AssEvent> {
    let text = unix_lines(content);
    // Aegisub's order, unless the section's Format line gives another.
    let mut fields: Vec<String> = ["layer", "start", "end", "style", "name", "marginl", "marginr", "marginv", "effect", "text"].map(String::from).to_vec();
    let mut in_events = false;
    let mut events = Vec::new();
    for raw in text.split('\n') {
        let line = raw.trim();
        if line.starts_with('[') {
            in_events = line.eq_ignore_ascii_case("[Events]");
            continue;
        }
        let Some((kind, rest)) = line.split_once(':') else { continue };
        if !in_events {
            continue;
        }
        let kind = kind.trim().to_lowercase();
        if kind == "format" {
            fields = rest.split(',').map(|heading| heading.trim().to_lowercase()).collect();
            continue;
        }
        if (kind != "dialogue" && kind != "comment") || fields.len() < 2 {
            continue;
        }
        // Every field but the last ends at a comma; the last, the words, runs on.
        let values: Vec<&str> = rest.splitn(fields.len(), ',').collect();
        if values.len() != fields.len() {
            continue;
        }
        let value_of = |wanted: &str| match fields.iter().position(|f| f == wanted) {
            Some(i) if i + 1 < values.len() => values[i].trim(),
            Some(i) => values[i],
            None => "",
        };
        let (Some(start), Some(end)) = (ass_seconds(value_of("start")), ass_seconds(value_of("end"))) else { continue };
        let words = if fields.last().is_some_and(|f| f == "text") { values[values.len() - 1] } else { value_of("text") };
        events.push(AssEvent {
            comment: kind == "comment",
            start,
            end,
            style: value_of("style").trim().to_string(),
            effect: value_of("effect").trim().to_string(),
            words: words.to_string(),
        });
    }
    events
}

/// The lines that are the lyrics: Aegisub's karaoke lines where the file has
/// them, otherwise the Dialogue lines that are not a template's effect lines.
fn ass_lyric_events(content: &str) -> Vec<AssEvent> {
    let mut events = ass_events(content);
    let karaoke = |e: &AssEvent| e.effect.eq_ignore_ascii_case("karaoke");
    if events.iter().any(karaoke) {
        events.retain(karaoke);
    } else {
        events.retain(|e| !e.comment && !e.effect.eq_ignore_ascii_case("fx"));
    }
    events
}

/// Digits with an optional fraction at the start of `s`: value and length.
fn decimal(s: &str) -> Option<(f64, usize)> {
    let count = |from: usize| s.bytes().skip(from).take_while(u8::is_ascii_digit).count();
    let mut n = count(0);
    if n == 0 {
        return None;
    }
    if s.as_bytes().get(n) == Some(&b'.') && count(n + 1) > 0 {
        n += 1 + count(n + 1);
    }
    Some((s[..n].parse().ok()?, n))
}

/// The \k, \K, \kf and \ko times in `block`, in hundredths of a second.
fn syllable_times(block: &str) -> Vec<f64> {
    let b = block.as_bytes();
    let mut times = Vec::new();
    let mut i = 0;
    while i + 1 < b.len() {
        if b[i] == b'\\' && (b[i + 1] == b'k' || b[i + 1] == b'K') {
            let mut j = i + 2;
            if b[i + 1] == b'k' && matches!(b.get(j), Some(b'f' | b'o')) {
                j += 1;
            }
            if let Some((value, n)) = decimal(&block[j..]) {
                times.push(value);
                i = j + n;
                continue;
            }
        }
        i += 1;
    }
    times
}

/// Whether a block turns drawing on or off (\p1, \p0): what its last \p says.
fn drawing_in(block: &str) -> Option<bool> {
    let mut on = None;
    let mut rest = block;
    while let Some(at) = rest.find("\\p") {
        rest = &rest[at + 2..];
        if let Some((value, _)) = digits(rest, usize::MAX) {
            on = Some(value > 0.0);
        }
    }
    on
}

/// The words of a line and when each of its syllables is sung: override
/// blocks left out, \k times kept, \N a line break (`joiner`).
fn ass_words(written: &str, start: f64, joiner: &str) -> (String, Vec<SungMark>) {
    let karaoke = !syllable_times(written).is_empty();
    let mut out = String::new();
    let mut marks: Vec<SungMark> = Vec::new();
    let (mut tick, mut syllable_start) = (start, start);
    let (mut mark_next, mut reading, mut drawing) = (false, false, false);
    let mut i = 0;
    while let Some(c) = written[i..].chars().next() {
        if c == '{' {
            if let Some(length) = written[i + 1..].find('}') {
                let block = &written[i + 1..i + 1 + length];
                for hundredths in syllable_times(block) {
                    syllable_start = tick;
                    mark_next = true;
                    tick += hundredths / 100.0;
                }
                drawing = drawing_in(block).unwrap_or(drawing);
                reading = false;
                i += length + 2;
                continue;
            }
        }
        if c == '\\' {
            if let Some(next @ ('N' | 'n' | 'h')) = written[i + 1..].chars().next() {
                if !drawing {
                    out += if next == 'N' { joiner } else { " " };
                }
                reading = false;
                i += 2;
                continue;
            }
        }
        i += c.len_utf8();
        if drawing || reading {
            continue;
        }
        // Aegisub's furigana: a syllable's reading after a bar, left out.
        if karaoke && (c == '|' || c == '\u{FF5C}') {
            reading = true;
            continue;
        }
        if mark_next {
            marks.push(SungMark { seconds: syllable_start, at: out.len() });
            mark_next = false;
        }
        out.push(c);
    }
    // Trimmed, the times' places moved with the words.
    let lead = out.len() - out.trim_start().len();
    let words = out.trim().to_string();
    for mark in &mut marks {
        mark.at = mark.at.saturating_sub(lead).min(words.len());
    }
    (words, marks)
}

pub fn looks_like_ass(content: &str) -> bool {
    let starts = |line: &str, head: &str| line.get(..head.len()).is_some_and(|s| s.eq_ignore_ascii_case(head));
    let mut events = false;
    for raw in content.split('\n') {
        let line = raw.trim();
        if line.eq_ignore_ascii_case("[Events]") {
            events = true;
        } else if events && (starts(line, "Dialogue:") || starts(line, "Comment:")) {
            return true;
        }
    }
    false
}

/// The styles an .ass file's lyric lines are set in, as they first come.
pub fn ass_lyric_styles(content: &str) -> Vec<String> {
    let mut styles: Vec<String> = Vec::new();
    for event in ass_lyric_events(content) {
        if !styles.contains(&event.style) {
            styles.push(event.style);
        }
    }
    styles
}

/// parseAssCues: the lyric lines of an .ass, in one `style` or (empty) all.
pub fn parse_ass_cues(content: &str, joiner: &str, style: &str) -> Vec<LyricCue> {
    let mut cues: Vec<LyricCue> = Vec::new();
    let mut seen = HashSet::new();
    for event in ass_lyric_events(content) {
        if !style.is_empty() && event.style != style {
            continue;
        }
        let (text, sung) = ass_words(&event.words, event.start, joiner);
        if text.is_empty() || !(event.end > event.start) {
            continue;
        }
        // The same words at the same times on another layer -- a glow or a
        // shadow under them -- come once.
        if !seen.insert(format!("{:.3}|{:.3}|{text}", event.start, event.end)) {
            continue;
        }
        cues.push(LyricCue { start: event.start, end: event.end, text, sung });
    }
    cues.sort_by(|a, b| a.start.total_cmp(&b.start));
    cues
}

pub fn looks_like_subtitles(content: &str) -> bool {
    looks_like_ass(content) || content.split('\n').any(|line| subtitle_timing(line).is_some())
}

/// Markup kept out of a cue's words: <i>, <font color=...>, <c.yellow>,
/// <v Name> and the {\an8} overrides. Karaoke times <00:00:01.000> stay, for
/// `take_sung_times`.
fn without_tags(line: &str) -> String {
    let b = line.as_bytes();
    let mut out = String::new();
    let (mut from, mut i) = (0, 0);
    while i < b.len() {
        let end = match b[i] {
            b'<' => {
                let time = b[i + 1..].iter().take_while(|c| c.is_ascii_digit() || **c == b':' || **c == b'.').count();
                if time > 0 && b.get(i + 1 + time) == Some(&b'>') {
                    None
                } else {
                    line[i + 1..].find('>').map(|k| i + k + 2)
                }
            }
            b'{' if b.get(i + 1) == Some(&b'\\') => line[i + 2..].find('}').map(|k| i + k + 3),
            _ => None,
        };
        match end {
            Some(end) => {
                out += &line[from..i];
                from = end;
                i = end;
            }
            None => i += 1,
        }
    }
    out += &line[from..];
    out
}

/// parseSubtitleCues: an .srt's or .vtt's cues with their own starts and
/// ends, each cue's lines joined with `joiner`; an .ass is read by its
/// sections.
pub fn parse_subtitle_cues(content: &str, joiner: &str) -> Vec<LyricCue> {
    if looks_like_ass(content) {
        return parse_ass_cues(content, joiner, "");
    }
    let text = unix_lines(content);
    let lines: Vec<&str> = text.split('\n').collect();
    let mut cues: Vec<LyricCue> = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        let Some((start, end)) = subtitle_timing(lines[i]) else {
            i += 1;
            continue;
        };
        let mut words: Vec<(String, Vec<SungMark>)> = Vec::new();
        // The cue's text runs to the next blank line, or to the next timing
        // line when a file leaves the blank line out.
        let mut j = i + 1;
        while j < lines.len() && !lines[j].trim().is_empty() && subtitle_timing(lines[j]).is_none() {
            let (line, times) = take_sung_times(&without_tags(lines[j]));
            if !line.is_empty() {
                words.push((line, times));
            }
            j += 1;
        }
        // A cue number left on the line before the next timing line is not words.
        if j < lines.len() && subtitle_timing(lines[j]).is_some() && words.last().is_some_and(|(w, _)| w.bytes().all(|b| b.is_ascii_digit())) {
            words.pop();
        }
        i = j;
        // Its word times, placed in the joined lines.
        let mut cue = LyricCue { start, end, ..LyricCue::default() };
        let mut offset = 0;
        for (line, times) in &words {
            cue.sung.extend(times.iter().map(|m| SungMark { seconds: m.seconds, at: m.at + offset }));
            offset += line.len() + joiner.len();
        }
        cue.text = words.iter().map(|(w, _)| w.as_str()).collect::<Vec<_>>().join(joiner);
        if !cue.text.is_empty() && cue.end > cue.start {
            cues.push(cue);
        }
    }
    cues.sort_by(|a, b| a.start.total_cmp(&b.start));
    cues
}

#[cfg(test)]
mod tests {
    use super::*;

    fn marks(cue: &LyricCue) -> Vec<(f64, usize)> {
        cue.sung.iter().map(|m| (m.seconds, m.at)).collect()
    }

    #[test]
    fn a_timing_line_reads_with_or_without_hours() {
        assert_eq!(subtitle_timing("00:00:12,345 --> 00:00:15,000"), Some((12.345, 15.0)));
        assert_eq!(subtitle_timing("00:12.5 --> 01:00:15.000 align:start"), Some((12.5, 3615.0)));
        assert_eq!(subtitle_timing("123:45.000 --> 00:15.000"), None);
        assert_eq!(subtitle_timing("00:12 --> 00:15"), None);
    }

    /// The C++ test's cases: tags left out, cue names and notes passed over,
    /// karaoke times read across a cue's lines.
    #[test]
    fn srt_and_vtt_cues_keep_their_own_ends() {
        let srt = "1\r\n00:00:01,000 --> 00:00:02,500\r\n<i>Hello</i>\r\nworld\r\n\r\n2\r\n00:00:02,600 --> 00:00:03,000\r\n{\\an8}Again\r\n";
        let cues = parse_subtitle_cues(srt, "\n");
        assert_eq!(cues.iter().map(|c| (c.start, c.end, c.text.as_str())).collect::<Vec<_>>(), vec![(1.0, 2.5, "Hello\nworld"), (2.6, 3.0, "Again")]);
        let vtt = "WEBVTT\n\nNOTE made by hand\n\nintro\n00:01.000 --> 00:02.500 align:start\n<v Singer>Hello <c.yellow>world</c>\n\n00:02.600 --> 00:03.000\nAgain\n";
        let cues = parse_subtitle_cues(vtt, " ");
        assert_eq!(cues.iter().map(|c| (c.start, c.end, c.text.as_str())).collect::<Vec<_>>(), vec![(1.0, 2.5, "Hello world"), (2.6, 3.0, "Again")]);
        // A cue number on the line before the next timing line is not words.
        let cues = parse_subtitle_cues("00:00:01,000 --> 00:00:02,000\none\n2\n00:00:03,000 --> 00:00:04,000\ntwo\n", " ");
        assert_eq!(cues.iter().map(|c| c.text.as_str()).collect::<Vec<_>>(), vec!["one", "two"]);
        let karaoke = "WEBVTT\n\n00:01.000 --> 00:03.000\n<00:00:01.000>Hel<00:00:01.500>lo <c.big><00:00:02.000>world</c>\nagain<00:00:02.800>\n";
        let cues = parse_subtitle_cues(karaoke, "\n");
        assert_eq!(cues[0].text, "Hello world\nagain");
        assert_eq!(marks(&cues[0]), vec![(1.0, 0), (1.5, 3), (2.0, 6), (2.8, 17)]);
    }

    #[test]
    fn word_times_come_out_of_a_line_and_other_brackets_stay() {
        let (words, found) = take_sung_times(" <00:01.00>Hel<00:01.50>lo [00:02:00]world<b> [1] ");
        assert_eq!(words, "Hello world<b> [1]");
        assert_eq!(found.iter().map(|m| (m.seconds, m.at)).collect::<Vec<_>>(), vec![(1.0, 0), (1.5, 3), (2.0, 6)]);
    }

    #[test]
    fn an_ass_gives_its_lyric_lines_syllable_by_syllable() {
        let ass = "[Script Info]\nTitle: Song\n\n[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
                   Dialogue: 0,0:00:01.00,0:00:02.50,Default,,0,0,0,,{\\k50}Hel{\\k100}lo, there\\Nfriend\n\
                   Dialogue: 1,0:00:01.00,0:00:02.50,Default,,0,0,0,,{\\k50}Hel{\\k100}lo, there\\Nfriend\n\
                   Dialogue: 0,0:00:03.00,0:00:04.00,Romaji,,0,0,0,,{\\p1}m 0 0 l 1 1{\\p0}{\\kf20}ki|\u{541b}{\\ko30}mi\n\
                   Dialogue: 0,0:00:05.00,0:00:06.00,Default,,0,0,0,fx,not a lyric\n\
                   Comment: 0,0:00:07.00,0:00:08.00,Default,,0,0,0,,a note\n";
        assert!(looks_like_ass(ass) && looks_like_subtitles(ass));
        assert_eq!(ass_lyric_styles(ass), vec!["Default", "Romaji"]);
        let cues = parse_ass_cues(ass, " ", "");
        assert_eq!(cues.iter().map(|c| (c.start, c.end, c.text.as_str())).collect::<Vec<_>>(), vec![(1.0, 2.5, "Hello, there friend"), (3.0, 4.0, "kimi")]);
        assert_eq!(marks(&cues[0]), vec![(1.0, 0), (1.5, 3)]);
        assert_eq!(marks(&cues[1]), vec![(3.0, 0), (3.2, 2)]);
        assert_eq!(parse_ass_cues(ass, "\n", "Romaji").len(), 1);
        // Aegisub's karaoke lines, where a file has them, are the lyrics.
        let karaoke = "[Events]\nComment: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,karaoke,{\\k10}la\nDialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,fx,x\n";
        assert_eq!(parse_ass_cues(karaoke, " ", "").iter().map(|c| c.text.as_str()).collect::<Vec<_>>(), vec!["la"]);
    }
}
