//! Scramble and Roll (scrambleChoices, scrambleGlyphs): what a letter out of
//! place may show in place of itself.

use std::collections::HashSet;

use unicode_script::{Script, UnicodeScript};
use unicode_segmentation::UnicodeSegmentation;

const UPPER: &str = "ABCDEFGHIJKLMNOPQRSTUVWXYZ";
const LOWER: &str = "abcdefghijklmnopqrstuvwxyz";
const DIGITS: &str = "0123456789";
const SYMBOLS: &str = "!#$%&*+-=?@^~<>/|{}[]";

/// The characters of `text` as written (a letter with its marks is one), each
/// once, spaces left out (scrambleCharactersOf).
pub(crate) fn characters_of(text: &str) -> Vec<String> {
    let mut seen = HashSet::new();
    text.graphemes(true).filter(|g| !g.trim().is_empty() && seen.insert(*g)).map(str::to_owned).collect()
}

/// QChar::isDigit, for the digits lyrics are written in.
fn digit(c: char) -> bool {
    matches!(c, '0'..='9' | '\u{660}'..='\u{669}' | '\u{6F0}'..='\u{6F9}' | '\u{966}'..='\u{96F}' | '\u{E50}'..='\u{E59}' | '\u{FF10}'..='\u{FF19}')
}

/// What set `set` gives a letter written `letter`: Same Kind (0) keeps to its
/// own kind -- a capital for a capital, a digit for a digit, and the text's
/// own letters of its script for Japanese and others. `text` is the text's
/// own characters, `custom` the Custom set's.
pub(crate) fn choices(set: i32, letter: &str, custom: &str, text: &[String]) -> Vec<String> {
    match set {
        1 => characters_of(&format!("{UPPER}{LOWER}")),
        2 => characters_of(&format!("{UPPER}{LOWER}{DIGITS}")),
        3 => characters_of(DIGITS),
        4 => characters_of("01"),
        5 => characters_of(SYMBOLS),
        6 => text.to_vec(),
        7 => {
            let own = characters_of(custom);
            if own.is_empty() {
                characters_of(UPPER)
            } else {
                own
            }
        }
        _ => {
            // A character past the BMP is half a pair to the Qt program:
            // neither letter nor digit.
            let c = letter.chars().next().filter(|&c| u32::from(c) <= 0xFFFF);
            match c {
                Some(c) if digit(c) => characters_of(DIGITS),
                Some(c) if c.is_alphabetic() && c.script() == Script::Latin => characters_of(if c.is_uppercase() { UPPER } else { LOWER }),
                Some(c) if c.is_alphabetic() => {
                    let same: Vec<String> = text.iter().filter(|o| o.chars().next().is_some_and(|o| o.script() == c.script())).cloned().collect();
                    if same.len() > 1 {
                        same
                    } else {
                        text.to_vec()
                    }
                }
                _ => characters_of(SYMBOLS),
            }
        }
    }
}

/// Which of `choices` a letter written `own` shows: the one `pick` names --
/// never itself while there is anything else -- or, rolling, the one `roll`
/// places before its own, round the end. None: it stays itself (a rolling
/// letter its set has not).
pub(crate) fn picked(choices: &[String], own: &str, pick: u32, roll: i64) -> Option<usize> {
    if choices.is_empty() {
        return None;
    }
    let kinds = choices.len() as i64;
    if roll != 0 {
        let at = choices.iter().position(|c| c == own)? as i64;
        let to = (((at - roll) % kinds + kinds) % kinds) as usize;
        return (choices[to] != own).then_some(to);
    }
    let mut to = (pick % kinds as u32) as usize;
    if choices.len() > 1 && choices[to] == own {
        to = (to + 1) % choices.len();
    }
    Some(to)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn letters_show_their_own_kind_and_roll_in_turn() {
        let text: Vec<String> = ["a", "B", "7", "\u{3042}", "\u{3044}"].map(String::from).to_vec();
        assert_eq!(choices(0, "a", "", &text)[..3], ["a", "b", "c"].map(String::from));
        assert_eq!(choices(0, "B", "", &text).len(), 26);
        assert_eq!(choices(0, "7", "", &text).len(), 10);
        // Japanese keeps to the text's own kana.
        assert_eq!(choices(0, "\u{3042}", "", &text), ["\u{3042}", "\u{3044}"].map(String::from));
        assert_eq!(choices(7, "a", "xyx z", &text), ["x", "y", "z"].map(String::from));
        let abc = characters_of("ABC");
        // Three places before A, round the end, is A itself: it stays.
        assert_eq!(picked(&abc, "A", 0, 1), Some(2));
        assert_eq!(picked(&abc, "A", 0, -1), Some(1));
        assert_eq!(picked(&abc, "A", 0, 3), None);
        assert_eq!(picked(&abc, "Z", 0, 1), None);
        // Scrambled, never itself.
        assert_eq!(picked(&abc, "A", 3, 0), Some(1));
    }
}
