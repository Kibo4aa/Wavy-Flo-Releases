//! Furigana from Readings: the readings written into a text, read the ways
//! Japanese text has them written (main.cpp's readingMarkupOf). Offsets are
//! UTF-16 units, as the Qt program counts a text.
//!
//! `{base|reading}`; `|base<<reading>>` with a bar (half or full width) where
//! the base starts; `base<<reading>>` after a run of kanji, the run its base;
//! and `kanji(reading)` or kanji with the reading in full-width brackets, when
//! the reading is all kana -- so "(Yeah)" stays as it is. Nothing spans a line.

/// A reading and the letters it is read over: `from`, `to` in the text as it
/// reads once the readings are taken out.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Reading {
    pub from: usize,
    pub to: usize,
    pub reading: String,
}

/// A text with its readings written in, read: the text without them, what was
/// taken out (in the text as written, in order) and where each reading goes.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Markup {
    pub text: Vec<u16>,
    pub cuts: Vec<(usize, usize)>,
    pub readings: Vec<Reading>,
}

impl Markup {
    /// The text without the readings, as a string.
    pub fn clean(&self) -> String {
        String::from_utf16_lossy(&self.text)
    }
}

/// A kanji, or a mark that belongs in a kanji word: the iteration marks, the
/// closing mark, the kanji zero, the small ka and ke.
fn kanji_like(c: u32) -> bool {
    (0x4E00..=0x9FFF).contains(&c)
        || (0x3400..=0x4DBF).contains(&c)
        || (0xF900..=0xFAFF).contains(&c)
        || (0x20000..=0x2FA1F).contains(&c)
        || matches!(c, 0x3005 | 0x3006 | 0x3007 | 0x303B | 0x30F5 | 0x30F6)
}

/// Nothing but kana: hiragana, katakana with its long vowel mark, half-width katakana.
fn kana_only(text: &str) -> bool {
    !text.is_empty() && text.encode_utf16().all(|u| (0x3041..=0x309F).contains(&u) || (0x30A0..=0x30FF).contains(&u) || (0xFF66..=0xFF9F).contains(&u))
}

fn is_bar(u: u16) -> bool {
    u == u16::from(b'|') || u == 0xFF5C
}

/// readingMarkupOf.
pub fn reading_markup_of(written: &[u16]) -> Markup {
    let mut out = Markup::default();
    let n = written.len();
    // Where `closing` stands from `from` on, on the same line.
    let on_line = |from: usize, closing: u16| -> Option<usize> {
        for (k, &u) in written.iter().enumerate().skip(from) {
            if u == u16::from(b'\n') || u == 0x2029 || u == 0x2028 {
                return None;
            }
            if u == closing {
                return Some(k);
            }
        }
        None
    };
    let trimmed = |from: usize, to: usize| String::from_utf16_lossy(&written[from..to]).trim().to_string();
    // UTF-16 units of kanji just written into out.text.
    let mut kanji_run = 0usize;
    let mut i = 0usize;
    while i < n {
        let u = written[i];
        if u == u16::from(b'{') {
            let close_at = on_line(i + 1, u16::from(b'}'));
            let bar_at = close_at.and_then(|c| (i + 1..c).find(|&k| is_bar(written[k])));
            if let (Some(close), Some(bar)) = (close_at, bar_at) {
                let reading = if bar > i + 1 && close > bar + 1 { trimmed(bar + 1, close) } else { String::new() };
                if !reading.is_empty() && !written[i + 1..bar].contains(&u16::from(b'{')) {
                    let starts_at = out.text.len();
                    out.text.extend_from_slice(&written[i + 1..bar]);
                    out.readings.push(Reading { from: starts_at, to: out.text.len(), reading });
                    out.cuts.push((i, i + 1));
                    out.cuts.push((bar, close + 1));
                    kanji_run = 0;
                    i = close + 1;
                    continue;
                }
            }
        }
        if is_bar(u) {
            let open_at = on_line(i + 1, 0x300A);
            let close_at = open_at.filter(|&o| o > i + 1).and_then(|o| on_line(o + 1, 0x300B));
            if let (Some(open), Some(close)) = (open_at, close_at) {
                let reading = if close > open + 1 { trimmed(open + 1, close) } else { String::new() };
                if !reading.is_empty() {
                    let starts_at = out.text.len();
                    out.text.extend_from_slice(&written[i + 1..open]);
                    out.readings.push(Reading { from: starts_at, to: out.text.len(), reading });
                    out.cuts.push((i, i + 1));
                    out.cuts.push((open, close + 1));
                    kanji_run = 0;
                    i = close + 1;
                    continue;
                }
            }
        }
        if kanji_run > 0 && (u == 0x300A || u == u16::from(b'(') || u == 0xFF08) {
            let closing = if u == 0x300A {
                0x300B
            } else if u == u16::from(b'(') {
                u16::from(b')')
            } else {
                0xFF09
            };
            if let Some(close) = on_line(i + 1, closing).filter(|&c| c > i + 1) {
                let reading = trimmed(i + 1, close);
                if !reading.is_empty() && (u == 0x300A || kana_only(&reading)) {
                    let to = out.text.len();
                    out.readings.push(Reading { from: to - kanji_run, to, reading });
                    out.cuts.push((i, close + 1));
                    kanji_run = 0;
                    i = close + 1;
                    continue;
                }
            }
        }
        // One letter as it is, both halves of a pair together.
        let pair = (0xD800..0xDC00).contains(&u) && i + 1 < n && (0xDC00..0xE000).contains(&written[i + 1]);
        let point = if pair { 0x10000 + ((u32::from(u) - 0xD800) << 10) + (u32::from(written[i + 1]) - 0xDC00) } else { u32::from(u) };
        let units = if pair { 2 } else { 1 };
        out.text.extend_from_slice(&written[i..i + units]);
        kanji_run = if kanji_like(point) { kanji_run + units } else { 0 };
        i += units;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A text and its readings as the program's own check writes them out.
    fn parsed(written: &str) -> String {
        let units: Vec<u16> = written.encode_utf16().collect();
        let m = reading_markup_of(&units);
        let mut out = vec![m.clean()];
        out.extend(m.readings.iter().map(|r| format!("{}-{}:{}", r.from, r.to, r.reading)));
        out.join(" ")
    }

    #[test]
    fn readings_are_read_the_ways_japanese_text_writes_them() {
        assert_eq!(parsed("漢字《かんじ》を読む"), "漢字を読む 0-2:かんじ");
        assert_eq!(parsed("{今日|きょう}は"), "今日は 0-2:きょう");
        assert_eq!(parsed("｜明日《あした》"), "明日 0-2:あした");
        assert_eq!(parsed("心(こころ)"), "心 0-1:こころ");
        assert_eq!(parsed("心（こころ）"), "心 0-1:こころ");
        // The base is the kanji run, not the kana before it.
        assert_eq!(parsed("お茶《ちゃ》"), "お茶 1-2:ちゃ");
        // Not all kana, so it is just a bracket; and an unclosed one stays.
        assert_eq!(parsed("心(Yeah)"), "心(Yeah)");
        assert_eq!(parsed("漢字《かんじ"), "漢字《かんじ");
    }

    #[test]
    fn the_cuts_name_what_was_taken_out_and_nothing_spans_a_line() {
        let units: Vec<u16> = "{今日|きょう}は".encode_utf16().collect();
        let m = reading_markup_of(&units);
        assert_eq!(m.cuts, vec![(0, 1), (3, 8)]);
        assert_eq!(parsed("心(こころ\n)"), "心(こころ\n)");
        assert_eq!(parsed("{今日|きょう\n}"), "{今日|きょう\n}");
    }
}
