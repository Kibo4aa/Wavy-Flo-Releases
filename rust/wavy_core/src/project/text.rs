//! Text as a QString holds it: UTF-16 that may hold a lone surrogate (which
//! a `\u` escape in a project file can make), kept as WTF-8 -- the way
//! json.rs keeps its strings -- so that a project read and written again
//! keeps every unit of it.

use std::borrow::Cow;
use std::fmt;
use std::sync::Arc;

use crate::json;
use crate::qchar;

/// The bytes a text keeps in place, without a heap allocation of its own:
/// a key, a name, a short value -- most of what a project holds.
const SMALL: usize = 22;

#[derive(Clone)]
enum Repr {
    Small { len: u8, bytes: [u8; SMALL] },
    /// (Shared by whatever is copied from it: a layer copied, its picture
    /// written out in the project among its texts, copies no picture.)
    Large(Arc<[u8]>),
}

/// A QString's text, as WTF-8.
#[derive(Clone)]
pub struct Wtf8(Repr);

impl Default for Wtf8 {
    fn default() -> Wtf8 {
        Wtf8::new()
    }
}

impl PartialEq for Wtf8 {
    fn eq(&self, other: &Wtf8) -> bool {
        self.as_bytes() == other.as_bytes()
    }
}

impl Eq for Wtf8 {}

impl std::hash::Hash for Wtf8 {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.as_bytes().hash(state)
    }
}

impl Wtf8 {
    pub const fn new() -> Wtf8 {
        Wtf8(Repr::Small { len: 0, bytes: [0; SMALL] })
    }

    /// From bytes that are WTF-8 already: a JSON document's strings.
    pub fn from_wtf8(bytes: &[u8]) -> Wtf8 {
        if bytes.len() <= SMALL {
            let mut small = [0u8; SMALL];
            small[..bytes.len()].copy_from_slice(bytes);
            Wtf8(Repr::Small { len: bytes.len() as u8, bytes: small })
        } else {
            Wtf8(Repr::Large(bytes.into()))
        }
    }

    fn from_vec(v: Vec<u8>) -> Wtf8 {
        if v.len() <= SMALL {
            Wtf8::from_wtf8(&v)
        } else {
            Wtf8(Repr::Large(v.into()))
        }
    }

    pub fn from_utf16(units: &[u16]) -> Wtf8 {
        let mut v = Vec::with_capacity(units.len());
        json::utf16_to_wtf8(units, &mut v);
        Wtf8::from_vec(v)
    }

    pub fn as_bytes(&self) -> &[u8] {
        match &self.0 {
            Repr::Small { len, bytes } => &bytes[..*len as usize],
            Repr::Large(b) => b,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.as_bytes().is_empty()
    }

    pub fn is_ascii(&self) -> bool {
        self.as_bytes().is_ascii()
    }

    /// The text in UTF-16, as the QString held it.
    pub fn utf16(&self) -> Vec<u16> {
        let mut v = Vec::with_capacity(self.as_bytes().len());
        json::wtf8_to_utf16(self.as_bytes(), &mut v);
        v
    }

    /// Whether it is these UTF-16 units: `utf16() == units`, with nothing made for it.
    pub fn is_utf16(&self, units: &[u16]) -> bool {
        json::wtf8_is_utf16(self.as_bytes(), units)
    }

    /// How many UTF-16 units it is: `QString::size()`.
    pub fn len16(&self) -> usize {
        self.as_bytes().iter().map(|&b| if b < 0x80 || (0xC0..0xF0).contains(&b) { 1 } else if b >= 0xF0 { 2 } else { 0 }).sum()
    }

    /// The text for showing: a lone surrogate shown as U+FFFD.
    pub fn to_str(&self) -> Cow<'_, str> {
        match std::str::from_utf8(self.as_bytes()) {
            Ok(s) => Cow::Borrowed(s),
            Err(_) => Cow::Owned(String::from_utf16_lossy(&self.utf16())),
        }
    }

    /// `QString::left(n)`: the first `n` UTF-16 units (a pair cut in two
    /// leaves its first half, as Qt leaves it).
    pub fn left16(&self, n: usize) -> Wtf8 {
        let units = self.utf16();
        if units.len() <= n {
            self.clone()
        } else {
            Wtf8::from_utf16(&units[..n])
        }
    }

    /// `QString::trimmed().isEmpty()`: nothing but what QChar calls space.
    pub fn is_blank(&self) -> bool {
        self.utf16().iter().all(|&u| qchar::is_space(u))
    }
}

impl From<&str> for Wtf8 {
    fn from(s: &str) -> Wtf8 {
        Wtf8::from_wtf8(s.as_bytes())
    }
}

impl From<String> for Wtf8 {
    fn from(s: String) -> Wtf8 {
        Wtf8::from_vec(s.into_bytes())
    }
}

impl PartialEq<str> for Wtf8 {
    fn eq(&self, other: &str) -> bool {
        self.as_bytes() == other.as_bytes()
    }
}

impl PartialEq<&str> for Wtf8 {
    fn eq(&self, other: &&str) -> bool {
        self.as_bytes() == other.as_bytes()
    }
}

impl fmt::Debug for Wtf8 {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:?}", self.to_str())
    }
}

impl fmt::Display for Wtf8 {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.to_str())
    }
}

/// `QString::simplified()` of UTF-16: what QChar calls space taken off both
/// ends, and every run of it inside made one space.
pub fn simplified16(units: &[u16]) -> Vec<u16> {
    let mut out = Vec::with_capacity(units.len());
    let mut at = 0;
    loop {
        while at < units.len() && qchar::is_space(units[at]) {
            at += 1;
        }
        while at < units.len() && !qchar::is_space(units[at]) {
            out.push(units[at]);
            at += 1;
        }
        if at == units.len() {
            break;
        }
        out.push(0x20);
    }
    if out.last() == Some(&0x20) {
        out.pop();
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn units_kept() {
        let units = [0x61, 0xD800, 0x62, 0xD83D, 0xDE00, 0xDC00];
        let t = Wtf8::from_utf16(&units);
        assert_eq!(t.utf16(), units);
        assert_eq!(t.len16(), 6);
        assert_eq!(t.left16(4).utf16(), [0x61, 0xD800, 0x62, 0xD83D]);
        assert_eq!(t.to_str(), "a\u{FFFD}b\u{1F600}\u{FFFD}");
    }

    /// A text is told to be some units just where it would be made into them.
    #[test]
    fn units_told_without_making_them() {
        let all: [&[u16]; 12] = [
            &[],
            &[0x61],
            &[0x62],
            &[0x61, 0x62],
            &[0x61, 0x62, 0x63],
            &[0xE9],
            &[0x3042, 0x61],
            &[0x3042],
            &[0xD83D, 0xDE00],
            &[0xD83D],
            &[0xDE00, 0xD83D],
            &[0x61, 0xD83D, 0xDE00, 0x3042, 0xE9],
        ];
        for a in all {
            let text = Wtf8::from_utf16(a);
            for b in all {
                assert_eq!(text.is_utf16(b), text.utf16() == b, "{a:x?} and {b:x?}");
            }
        }
    }

    #[test]
    fn simplified_as_qt() {
        let s: Vec<u16> = "  a \t\r b\u{3000}c  ".encode_utf16().collect();
        assert_eq!(String::from_utf16(&simplified16(&s)).unwrap(), "a b c");
        assert!(simplified16(&[0x20, 0x09]).is_empty());
    }
}
