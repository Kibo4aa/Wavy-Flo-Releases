//! The project's JSON, read and written the way Qt reads and writes it
//! (PROJECT-STATE.md, stage 4).
//!
//! A project file is what `QJsonDocument::toJson` wrote, read back by
//! `QJsonDocument::fromJson`. Both are here, term for term with Wavy-Flo's
//! build of Qt (6.8: qjsonparser.cpp, qjsonwriter.cpp and what they lean on
//! in QCborValue, QLocale and QUtf8); `--precision-self-test` asks Qt itself
//! again on every run.
//!
//! Reading takes the texts Qt takes and refuses the others with Qt's error at
//! Qt's offset. It keeps each number as Qt keeps it -- a whole number that
//! fits 64 bits as an integer, anything else as a double -- and an object's
//! members in Qt's order: Qt keeps a key written with an escape in UTF-16 and
//! any other in UTF-8, compares the two kinds differently, sorts the members
//! with MSVC's `std::stable_sort` and keeps the last of a key written twice.
//! Writing gives Qt's bytes, indented and compact: a number in the shortest
//! form that reads back the same, laid out as `QByteArray::number` lays it
//! out, and strings escaped as Qt escapes them.
//!
//! A document is an arena of nodes. One that was read keeps its text, and
//! each of its arrays and objects knows the bytes it was read from, so a part
//! the C++ keeps as Qt's own JSON (a layer's effects, its masks) is handed to
//! Qt as it was written. One that is made is built a value at a time by the
//! C++ that writes a project; a part the C++ keeps as Qt's JSON goes in as
//! the text Qt writes for it.
//!
//! Strings are kept as WTF-8: UTF-8, with a lone surrogate (which a `\u`
//! escape can make, and a QString can hold) in the three bytes UTF-8 would
//! give it.

use crate::keys::{self, Ease, Key};

// ---- Nodes ------------------------------------------------------------------------

/// What a node is.
pub const UNDEFINED: u8 = 0;
pub const NULL: u8 = 1;
pub const FALSE: u8 = 2;
pub const TRUE: u8 = 3;
pub const INTEGER: u8 = 4;
pub const DOUBLE: u8 = 5;
pub const STRING: u8 = 6;
pub const ARRAY: u8 = 7;
pub const OBJECT: u8 = 8;
/// Made documents only: a part the C++ keeps as Qt's JSON, as Qt wrote it.
pub const RAW: u8 = 9;

/// How Qt keeps a string (the low two bits of `flags`): it decides how an
/// object's keys are ordered.
pub const KEPT_ASCII: u8 = 0;
pub const KEPT_UTF8: u8 = 1;
pub const KEPT_UTF16: u8 = 2;
const KEPT: u8 = 3;
/// The string holds a lone surrogate.
pub const FLAG_SURROGATES: u8 = 4;
/// The string's bytes are in the document's pool, not in the text read.
const FLAG_POOL: u8 = 8;

/// One value. Integers and doubles hold their bits in `data`; a string the
/// place of its bytes and `len` of them; an array its first item's node and
/// `len` items, an object its first member's key node and `len` members
/// (a key node and its value's, side by side) -- the high half of `data` is
/// then where its bytes are noted, for one that was read.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Node {
    pub data: u64,
    pub len: u32,
    pub kind: u8,
    pub flags: u8,
    pub pad: u16,
}

const _: () = assert!(std::mem::size_of::<Node>() == 16);

/// No node: a member not there, an item past the end.
pub const NONE: u32 = u32::MAX;
const NO_SPAN: u32 = u32::MAX;

/// QJsonParseError::ParseError.
pub const NO_ERROR: i32 = 0;
pub const UNTERMINATED_OBJECT: i32 = 1;
pub const MISSING_NAME_SEPARATOR: i32 = 2;
pub const UNTERMINATED_ARRAY: i32 = 3;
pub const MISSING_VALUE_SEPARATOR: i32 = 4;
pub const ILLEGAL_VALUE: i32 = 5;
pub const TERMINATION_BY_NUMBER: i32 = 6;
pub const ILLEGAL_NUMBER: i32 = 7;
pub const ILLEGAL_ESCAPE_SEQUENCE: i32 = 8;
pub const ILLEGAL_UTF8_STRING: i32 = 9;
pub const UNTERMINATED_STRING: i32 = 10;
pub const MISSING_OBJECT: i32 = 11;
pub const DEEP_NESTING: i32 = 12;
pub const DOCUMENT_TOO_LARGE: i32 = 13;
pub const GARBAGE_AT_END: i32 = 14;

/// Qt's nesting limit (qjsonparser.cpp's `nestingLimit`).
const NESTING_LIMIT: u32 = 1024;

/// A document: read from a text, or made.
#[derive(Default)]
pub struct Doc {
    text: Vec<u8>,
    pool: Vec<u8>,
    nodes: Vec<Node>,
    spans: Vec<(u32, u32)>,
    root: u32,
    error: i32,
    offset: i64,
    written: Vec<u8>,
    scratch: Vec<(Node, Node)>,
}

impl Doc {
    /// An empty document to make values in.
    pub fn new() -> Doc {
        Doc { root: NONE, ..Doc::default() }
    }

    pub fn root(&self) -> u32 {
        self.root
    }

    /// Qt's error for the text read (NO_ERROR when it read) and where.
    pub fn error(&self) -> (i32, i64) {
        (self.error, self.offset)
    }

    /// A node; an UNDEFINED one for NONE or a node not in the document.
    pub fn node(&self, at: u32) -> Node {
        self.nodes.get(at as usize).copied().unwrap_or_default()
    }

    pub fn kind(&self, at: u32) -> u8 {
        self.node(at).kind
    }

    /// The bytes of a string node (WTF-8), the text of a raw one, the bytes
    /// an array or object was read from; nothing for anything else.
    pub fn bytes(&self, at: u32) -> &[u8] {
        let n = self.node(at);
        match n.kind {
            STRING | RAW => self.string_bytes(&n),
            ARRAY | OBJECT => {
                let span = (n.data >> 32) as u32;
                match self.spans.get(span as usize) {
                    Some(&(from, to)) => &self.text[from as usize..to as usize],
                    None => &[],
                }
            }
            _ => &[],
        }
    }

    fn string_bytes(&self, n: &Node) -> &[u8] {
        let from = (n.data & 0xFFFF_FFFF) as usize;
        let to = from + n.len as usize;
        if n.flags & FLAG_POOL != 0 {
            &self.pool[from..to]
        } else {
            &self.text[from..to]
        }
    }

    /// How many items an array has, members an object; 0 for anything else.
    pub fn count(&self, at: u32) -> u32 {
        let n = self.node(at);
        match n.kind {
            ARRAY | OBJECT => n.len,
            _ => 0,
        }
    }

    fn first(&self, n: &Node) -> u32 {
        (n.data & 0xFFFF_FFFF) as u32
    }

    /// An array's `i`th item.
    pub fn item(&self, at: u32, i: usize) -> u32 {
        let n = self.node(at);
        if n.kind != ARRAY || i >= n.len as usize {
            return NONE;
        }
        self.first(&n) + i as u32
    }

    /// An object's `i`th member: its key's node and its value's.
    pub fn entry(&self, at: u32, i: usize) -> (u32, u32) {
        let n = self.node(at);
        if n.kind != OBJECT || i >= n.len as usize {
            return (NONE, NONE);
        }
        let key = self.first(&n) + 2 * i as u32;
        (key, key + 1)
    }

    /// The value of an object's member named `key` (ASCII), as
    /// `QJsonObject::value` finds it: MSVC's `std::lower_bound` over the
    /// members in their order, then the key compared for equality. NONE when
    /// there is none, or `at` is no object.
    pub fn member(&self, at: u32, key: &[u8]) -> u32 {
        let n = self.node(at);
        if n.kind != OBJECT {
            return NONE;
        }
        let first = self.first(&n) as usize;
        let mut lo = 0usize;
        let mut count = n.len as usize;
        while count > 0 {
            let half = count / 2;
            let mid = lo + half;
            let k = self.nodes[first + 2 * mid];
            // An ASCII key orders against any other the same way whichever
            // way Qt keeps the other: byte for byte.
            if self.string_bytes(&k) < key {
                lo = mid + 1;
                count -= half + 1;
            } else {
                count = half;
            }
        }
        if lo < n.len as usize {
            let k = self.nodes[first + 2 * lo];
            if self.string_bytes(&k) == key {
                return (first + 2 * lo + 1) as u32;
            }
        }
        NONE
    }

    /// `QJsonValue::toDouble(default)`.
    pub fn to_double(&self, at: u32, default: f64) -> f64 {
        let n = self.node(at);
        match n.kind {
            INTEGER => n.data as i64 as f64,
            DOUBLE => f64::from_bits(n.data),
            _ => default,
        }
    }

    /// `QJsonValue::toBool(default)`.
    pub fn to_bool(&self, at: u32, default: bool) -> bool {
        match self.kind(at) {
            TRUE => true,
            FALSE => false,
            _ => default,
        }
    }

    /// `QJsonValue::toInt(default)`: an integer that fits an int, or a double
    /// that is one exactly.
    pub fn to_int(&self, at: u32, default: i32) -> i32 {
        let n = self.node(at);
        match n.kind {
            INTEGER => {
                let v = n.data as i64;
                if v as i32 as i64 == v {
                    v as i32
                } else {
                    default
                }
            }
            DOUBLE => {
                let d = f64::from_bits(n.data);
                // convertDoubleTo<int>: in range and whole.
                if d >= -2147483648.0 && d < 2147483648.0 && (d as i32) as f64 == d {
                    d as i32
                } else {
                    default
                }
            }
            _ => default,
        }
    }

    /// A string node in UTF-16, as QString holds it (`out` cleared first).
    pub fn utf16(&self, at: u32, out: &mut Vec<u16>) {
        out.clear();
        let n = self.node(at);
        if n.kind == STRING {
            wtf8_to_utf16(self.string_bytes(&n), out);
        }
    }

    // ---- Made documents ---------------------------------------------------------

    fn push(&mut self, n: Node) -> u32 {
        self.nodes.push(n);
        (self.nodes.len() - 1) as u32
    }

    pub fn make_null(&mut self) -> u32 {
        self.push(Node { kind: NULL, ..Node::default() })
    }

    pub fn make_bool(&mut self, b: bool) -> u32 {
        self.push(Node { kind: if b { TRUE } else { FALSE }, ..Node::default() })
    }

    pub fn make_integer(&mut self, v: i64) -> u32 {
        self.push(Node { kind: INTEGER, data: v as u64, ..Node::default() })
    }

    /// `QJsonValue(double)`: a whole number within 2^53 either way is kept as
    /// an integer, anything else as a double.
    pub fn make_number(&mut self, d: f64) -> u32 {
        match number_as_integer(d) {
            Some(v) => self.make_integer(v),
            None => self.push(Node { kind: DOUBLE, data: d.to_bits(), ..Node::default() }),
        }
    }

    /// A string from UTF-16, kept as Qt keeps a QString it is handed: ASCII,
    /// or UTF-16.
    pub fn make_string_utf16(&mut self, units: &[u16]) -> u32 {
        let from = self.pool.len();
        let surrogates = utf16_to_wtf8(units, &mut self.pool);
        let ascii = units.iter().all(|&u| u < 0x80);
        let flags = FLAG_POOL | if ascii { KEPT_ASCII } else { KEPT_UTF16 } | if surrogates { FLAG_SURROGATES } else { 0 };
        let len = (self.pool.len() - from) as u32;
        self.push(Node { kind: STRING, data: from as u64, len, flags, pad: 0 })
    }

    /// A string from Latin-1 (a C++ literal).
    pub fn make_string_latin1(&mut self, bytes: &[u8]) -> u32 {
        let from = self.pool.len();
        let mut ascii = true;
        for &b in bytes {
            if b < 0x80 {
                self.pool.push(b);
            } else {
                ascii = false;
                self.pool.push(0xC0 | (b >> 6));
                self.pool.push(0x80 | (b & 0x3F));
            }
        }
        let flags = FLAG_POOL | if ascii { KEPT_ASCII } else { KEPT_UTF16 };
        let len = (self.pool.len() - from) as u32;
        self.push(Node { kind: STRING, data: from as u64, len, flags, pad: 0 })
    }

    /// A string from WTF-8, kept the way `kept` says (KEPT_ASCII, KEPT_UTF8
    /// or KEPT_UTF16): a key keeps the way Qt kept it when it was read.
    pub fn make_string_kept(&mut self, bytes: &[u8], kept: u8) -> u32 {
        let from = self.pool.len();
        self.pool.extend_from_slice(bytes);
        let lone = bytes.windows(2).any(|w| w[0] == 0xED && w[1] >= 0xA0);
        let flags = FLAG_POOL | (kept & KEPT) | if lone { FLAG_SURROGATES } else { 0 };
        self.push(Node { kind: STRING, data: from as u64, len: bytes.len() as u32, flags, pad: 0 })
    }

    /// A double kept as a double, whole or not: what Qt holds for a number
    /// it read that does not fit 64 bits whole.
    pub fn make_double(&mut self, d: f64) -> u32 {
        self.push(Node { kind: DOUBLE, data: d.to_bits(), ..Node::default() })
    }

    /// An object of (key, value) nodes in the order given, as a QJsonObject
    /// already holds them: written in that order, nothing sorted or dropped.
    pub fn make_object_kept(&mut self, entries: &[(u32, u32)]) -> u32 {
        let first = self.nodes.len();
        for &(k, v) in entries {
            let (k, v) = (self.node(k), self.node(v));
            self.nodes.push(k);
            self.nodes.push(v);
        }
        self.push(Node { kind: OBJECT, data: first as u64 | (NO_SPAN as u64) << 32, len: entries.len() as u32, ..Node::default() })
    }

    /// How Qt keeps a string node (KEPT_ASCII, KEPT_UTF8 or KEPT_UTF16).
    pub fn kept(&self, at: u32) -> u8 {
        self.node(at).flags & KEPT
    }

    /// A part kept as Qt's JSON, its text written by `write` straight into
    /// the document (as make_raw takes it, without a copy on the way).
    pub fn make_raw_with(&mut self, write: impl FnOnce(&mut Vec<u8>)) -> u32 {
        let from = self.pool.len();
        write(&mut self.pool);
        let len = (self.pool.len() - from) as u32;
        self.push(Node { kind: RAW, data: from as u64, len, flags: FLAG_POOL, pad: 0 })
    }

    /// The document at `root` written (as `write`), its bytes handed over.
    pub fn written(mut self, root: u32, compact: bool) -> Vec<u8> {
        self.write(root, compact);
        std::mem::take(&mut self.written)
    }

    /// A part kept as Qt's JSON, the text Qt wrote for it: compact for a
    /// compact document, indented (Qt's `toJson()` of the part alone) for an
    /// indented one.
    pub fn make_raw(&mut self, text: &[u8]) -> u32 {
        let from = self.pool.len();
        self.pool.extend_from_slice(text);
        self.push(Node { kind: RAW, data: from as u64, len: text.len() as u32, flags: FLAG_POOL, pad: 0 })
    }

    /// An array of the values made at `items`, in that order.
    pub fn make_array(&mut self, items: &[u32]) -> u32 {
        let first = self.nodes.len();
        for &i in items {
            let n = self.node(i);
            self.nodes.push(n);
        }
        self.push(Node { kind: ARRAY, data: first as u64 | (NO_SPAN as u64) << 32, len: items.len() as u32, ..Node::default() })
    }

    /// An object of (key, value) nodes made, as a QJsonObject is made by
    /// inserting them in this order: ordered as Qt orders its keys, a key
    /// given twice keeping its last value.
    pub fn make_object(&mut self, entries: &[(u32, u32)]) -> u32 {
        let mut pairs = std::mem::take(&mut self.scratch);
        pairs.clear();
        pairs.extend(entries.iter().map(|&(k, v)| (self.node(k), self.node(v))));
        let kept = order_members(&KeyView { text: &self.text, pool: &self.pool }, &mut pairs);
        let first = self.nodes.len();
        for &(k, v) in &pairs[kept..] {
            self.nodes.push(k);
            self.nodes.push(v);
        }
        let count = (pairs.len() - kept) as u32;
        self.scratch = pairs;
        self.push(Node { kind: OBJECT, data: first as u64 | (NO_SPAN as u64) << 32, len: count, ..Node::default() })
    }

    // ---- Writing ---------------------------------------------------------------

    /// The document at `root` (an array or object) as `QJsonDocument::toJson`
    /// writes it.
    pub fn write(&mut self, root: u32, compact: bool) -> &[u8] {
        let mut out = std::mem::take(&mut self.written);
        out.clear();
        let n = self.node(root);
        match n.kind {
            ARRAY => {
                out.extend_from_slice(if compact { b"[" } else { b"[\n" });
                self.array_content(&mut out, &n, if compact { 0 } else { 1 }, compact);
                out.extend_from_slice(if compact { b"]" } else { b"]\n" });
            }
            OBJECT => {
                out.extend_from_slice(if compact { b"{" } else { b"{\n" });
                self.object_content(&mut out, &n, if compact { 0 } else { 1 }, compact);
                out.extend_from_slice(if compact { b"}" } else { b"}\n" });
            }
            _ => {}
        }
        self.written = out;
        &self.written
    }

    fn value(&self, out: &mut Vec<u8>, n: &Node, indent: usize, compact: bool) {
        match n.kind {
            TRUE => out.extend_from_slice(b"true"),
            FALSE => out.extend_from_slice(b"false"),
            INTEGER => write_integer(out, n.data as i64),
            DOUBLE => write_double(out, f64::from_bits(n.data)),
            STRING => {
                out.push(b'"');
                write_escaped(out, self.string_bytes(n));
                out.push(b'"');
            }
            ARRAY => {
                out.extend_from_slice(if compact { b"[" } else { b"[\n" });
                self.array_content(out, n, indent + if compact { 0 } else { 1 }, compact);
                spaces(out, 4 * indent);
                out.push(b']');
            }
            OBJECT => {
                out.extend_from_slice(if compact { b"{" } else { b"{\n" });
                self.object_content(out, n, indent + if compact { 0 } else { 1 }, compact);
                spaces(out, 4 * indent);
                out.push(b'}');
            }
            RAW => {
                let text = self.string_bytes(n);
                if compact {
                    out.extend_from_slice(text);
                } else {
                    // Qt's indented text of the part alone, moved in to where
                    // it stands: every line after the first indented as far
                    // again, the document's last line break left off.
                    let text = text.strip_suffix(b"\n").unwrap_or(text);
                    for (i, line) in text.split(|&c| c == b'\n').enumerate() {
                        if i > 0 {
                            out.push(b'\n');
                            spaces(out, 4 * indent);
                        }
                        out.extend_from_slice(line);
                    }
                }
            }
            _ => out.extend_from_slice(b"null"),
        }
    }

    fn array_content(&self, out: &mut Vec<u8>, n: &Node, indent: usize, compact: bool) {
        let count = n.len as usize;
        if count == 0 {
            return;
        }
        let first = self.first(n) as usize;
        for i in 0..count {
            spaces(out, 4 * indent);
            let item = self.nodes[first + i];
            self.value(out, &item, indent, compact);
            if i + 1 == count {
                if !compact {
                    out.push(b'\n');
                }
            } else {
                out.extend_from_slice(if compact { b"," } else { b",\n" });
            }
        }
    }

    fn object_content(&self, out: &mut Vec<u8>, n: &Node, indent: usize, compact: bool) {
        let count = n.len as usize;
        if count == 0 {
            return;
        }
        let first = self.first(n) as usize;
        for i in 0..count {
            spaces(out, 4 * indent);
            let key = self.nodes[first + 2 * i];
            let value = self.nodes[first + 2 * i + 1];
            out.push(b'"');
            write_escaped(out, self.string_bytes(&key));
            out.extend_from_slice(if compact { b"\":" } else { b"\": " });
            self.value(out, &value, indent, compact);
            if i + 1 == count {
                if !compact {
                    out.push(b'\n');
                }
            } else {
                out.extend_from_slice(if compact { b"," } else { b",\n" });
            }
        }
    }
}

pub(crate) fn spaces(out: &mut Vec<u8>, n: usize) {
    out.resize(out.len() + n, b' ');
}

/// `QJsonValue(double)`'s choice (convertDoubleTo without widening): whole
/// and within 2^53 either way -- minus nought included -- is an integer.
pub fn number_as_integer(d: f64) -> Option<i64> {
    if d <= 9007199254740992.0 && d >= -9007199254740992.0 && d.trunc() == d {
        Some(d as i64)
    } else {
        None
    }
}

/// convertDoubleTo<qint64>: whole and within a 64-bit integer.
fn double_as_i64(d: f64) -> Option<i64> {
    if d >= -9223372036854775808.0 && d < 9223372036854775808.0 && (d as i64) as f64 == d {
        Some(d as i64)
    } else {
        None
    }
}

// ---- Strings --------------------------------------------------------------------

/// Qt's comparison of two keys, each WTF-8 with the way Qt keeps it
/// (KEPT_ASCII, KEPT_UTF8 or KEPT_UTF16): what orders a QJsonObject's
/// members, and what `QJsonObject::insert` and `value` look a key up by.
pub fn compare_keys(a: &[u8], a_kept: u8, b: &[u8], b_kept: u8) -> i32 {
    let a16 = a_kept & KEPT == KEPT_UTF16;
    let b16 = b_kept & KEPT == KEPT_UTF16;
    match (a16, b16) {
        (true, true) => compare_utf16(a, b),
        (true, false) => -compare_utf8_utf16(b, a),
        (false, true) => compare_utf8_utf16(a, b),
        (false, false) => compare_bytes(a, b),
    }
}

/// UTF-16 into WTF-8; true when a lone surrogate was among the units.
pub(crate) fn utf16_to_wtf8(units: &[u16], out: &mut Vec<u8>) -> bool {
    let mut lone = false;
    let mut i = 0;
    while i < units.len() {
        let u = units[i] as u32;
        i += 1;
        let c = if (0xD800..0xDC00).contains(&u) && i < units.len() && (0xDC00..0xE000).contains(&(units[i] as u32)) {
            let low = units[i] as u32;
            i += 1;
            0x10000 + ((u - 0xD800) << 10) + (low - 0xDC00)
        } else {
            if (0xD800..0xE000).contains(&u) {
                lone = true;
            }
            u
        };
        push_wtf8(out, c);
    }
    lone
}

fn push_wtf8(out: &mut Vec<u8>, c: u32) {
    if c < 0x80 {
        out.push(c as u8);
    } else if c < 0x800 {
        out.push(0xC0 | (c >> 6) as u8);
        out.push(0x80 | (c & 0x3F) as u8);
    } else if c < 0x10000 {
        out.push(0xE0 | (c >> 12) as u8);
        out.push(0x80 | ((c >> 6) & 0x3F) as u8);
        out.push(0x80 | (c & 0x3F) as u8);
    } else {
        out.push(0xF0 | (c >> 18) as u8);
        out.push(0x80 | ((c >> 12) & 0x3F) as u8);
        out.push(0x80 | ((c >> 6) & 0x3F) as u8);
        out.push(0x80 | (c & 0x3F) as u8);
    }
}

/// The next code point of WTF-8 at `at` and its length. The bytes are this
/// module's own (checked UTF-8, or made from UTF-16), so they are whole.
fn wtf8_next(b: &[u8], at: usize) -> (u32, usize) {
    let c = b[at] as u32;
    if c < 0x80 {
        (c, 1)
    } else if c < 0xE0 {
        (((c & 0x1F) << 6) | (b[at + 1] as u32 & 0x3F), 2)
    } else if c < 0xF0 {
        (((c & 0x0F) << 12) | ((b[at + 1] as u32 & 0x3F) << 6) | (b[at + 2] as u32 & 0x3F), 3)
    } else {
        (
            ((c & 0x07) << 18) | ((b[at + 1] as u32 & 0x3F) << 12) | ((b[at + 2] as u32 & 0x3F) << 6) | (b[at + 3] as u32 & 0x3F),
            4,
        )
    }
}

pub fn wtf8_to_utf16(b: &[u8], out: &mut Vec<u16>) {
    let mut at = 0;
    while at < b.len() {
        let (c, n) = wtf8_next(b, at);
        at += n;
        if c >= 0x10000 {
            let c = c - 0x10000;
            out.push(0xD800 + (c >> 10) as u16);
            out.push(0xDC00 + (c & 0x3FF) as u16);
        } else {
            out.push(c as u16);
        }
    }
}

/// Whether WTF-8 says just these UTF-16 units, without making them of it: a layer is looked
/// for by its name among all the layers there are, at every frame of an expression.
pub fn wtf8_is_utf16(b: &[u8], units: &[u16]) -> bool {
    // (Each unit is said by one byte at the least and three at the most.)
    if b.len() < units.len() || b.len() > units.len() * 3 {
        return false;
    }
    let mut left = units.iter();
    Units::new(b).all(|unit| left.next() == Some(&unit)) && left.next().is_none()
}

/// UTF-16 units of WTF-8, one at a time.
struct Units<'a> {
    b: &'a [u8],
    at: usize,
    low: Option<u16>,
}

impl<'a> Units<'a> {
    fn new(b: &'a [u8]) -> Self {
        Units { b, at: 0, low: None }
    }
}

impl Iterator for Units<'_> {
    type Item = u16;
    fn next(&mut self) -> Option<u16> {
        if let Some(low) = self.low.take() {
            return Some(low);
        }
        if self.at >= self.b.len() {
            return None;
        }
        let (c, n) = wtf8_next(self.b, self.at);
        self.at += n;
        if c >= 0x10000 {
            let c = c - 0x10000;
            self.low = Some(0xDC00 + (c & 0x3FF) as u16);
            Some(0xD800 + (c >> 10) as u16)
        } else {
            Some(c as u16)
        }
    }
}

/// `QtPrivate::compareStrings` of two QStringViews: unit for unit, the
/// shorter first.
fn compare_utf16(a: &[u8], b: &[u8]) -> i32 {
    let mut ua = Units::new(a);
    let mut ub = Units::new(b);
    loop {
        match (ua.next(), ub.next()) {
            (Some(x), Some(y)) => {
                if x != y {
                    return x as i32 - y as i32;
                }
            }
            (None, None) => return 0,
            (None, Some(_)) => return -1,
            (Some(_), None) => return 1,
        }
    }
}

/// Two UTF-8 strings: byte for byte, the shorter first.
fn compare_bytes(a: &[u8], b: &[u8]) -> i32 {
    match a.cmp(b) {
        std::cmp::Ordering::Less => -1,
        std::cmp::Ordering::Equal => 0,
        std::cmp::Ordering::Greater => 1,
    }
}

/// `QUtf8::compareUtf8(utf8, utf16)`: code point by code point -- a high
/// surrogate followed by a low one taken as their code point, any other
/// surrogate as itself -- the shorter first. (WTF-8 holds a pair as its code
/// point already, so both sides are read the same way.)
fn compare_utf8_utf16(utf8: &[u8], utf16: &[u8]) -> i32 {
    let (mut a, mut b) = (0usize, 0usize);
    loop {
        match (a < utf8.len(), b < utf16.len()) {
            (true, true) => {
                let (x, n) = wtf8_next(utf8, a);
                let (y, m) = wtf8_next(utf16, b);
                if x != y {
                    return x as i32 - y as i32;
                }
                a += n;
                b += m;
            }
            (false, false) => return 0,
            (false, true) => return -1,
            (true, false) => return 1,
        }
    }
}

/// The bytes Qt writes for a string (escapedString): `"` and `\` escaped,
/// the controls as \b \f \n \r \t or \u00xx, a lone surrogate as \uxxxx, the
/// rest as it is.
pub(crate) fn write_escaped(out: &mut Vec<u8>, b: &[u8]) {
    let mut run = 0;
    let mut at = 0;
    while at < b.len() {
        let c = b[at];
        if c < 0x80 {
            if c < 0x20 || c == b'"' || c == b'\\' {
                out.extend_from_slice(&b[run..at]);
                out.push(b'\\');
                match c {
                    b'"' => out.push(b'"'),
                    b'\\' => out.push(b'\\'),
                    0x08 => out.push(b'b'),
                    0x0C => out.push(b'f'),
                    0x0A => out.push(b'n'),
                    0x0D => out.push(b'r'),
                    0x09 => out.push(b't'),
                    _ => {
                        out.extend_from_slice(b"u00");
                        out.push(hex_digit(c >> 4));
                        out.push(hex_digit(c & 0xF));
                    }
                }
                at += 1;
                run = at;
            } else {
                at += 1;
            }
        } else if c == 0xED && at + 1 < b.len() && b[at + 1] >= 0xA0 {
            // A lone surrogate.
            let (u, n) = wtf8_next(b, at);
            out.extend_from_slice(&b[run..at]);
            out.extend_from_slice(b"\\u");
            for shift in [12u32, 8, 4, 0] {
                out.push(hex_digit(((u >> shift) & 0xF) as u8));
            }
            at += n;
            run = at;
        } else {
            at += wtf8_next(b, at).1;
        }
    }
    out.extend_from_slice(&b[run..]);
}

fn hex_digit(v: u8) -> u8 {
    if v < 10 {
        b'0' + v
    } else {
        b'a' + v - 10
    }
}

// ---- Numbers ---------------------------------------------------------------------

pub(crate) fn write_integer(out: &mut Vec<u8>, v: i64) {
    let mut buf = [0u8; 20];
    let mut at = buf.len();
    let mut m = v.unsigned_abs();
    loop {
        at -= 1;
        buf[at] = b'0' + (m % 10) as u8;
        m /= 10;
        if m == 0 {
            break;
        }
    }
    if v < 0 {
        out.push(b'-');
    }
    out.extend_from_slice(&buf[at..]);
}

/// A double as Qt writes it in JSON: `QByteArray::number(d, 'g',
/// QLocale::FloatingPointShortest)` -- the shortest digits that read back as
/// `d`, laid out as decimal or with an exponent, whichever is shorter (the
/// decimal when they are as long) -- and "null" for what is not finite.
pub fn write_double(out: &mut Vec<u8>, d: f64) {
    if !d.is_finite() {
        out.extend_from_slice(b"null");
        return;
    }
    let (digits, n, decpt) = shortest(d.abs());
    let digits = &digits[..n];
    if d.is_sign_negative() {
        out.push(b'-');
    }
    let n = n as i32;
    let more = (n > 1) as i32;
    let decimal = if decpt <= 0 {
        -decpt <= 2 + more
    } else if decpt <= n {
        true
    } else {
        decpt <= n + more + 4
    };
    if decimal {
        if decpt <= 0 {
            out.extend_from_slice(b"0.");
            out.resize(out.len() + (-decpt) as usize, b'0');
            out.extend_from_slice(digits);
        } else if decpt < n {
            out.extend_from_slice(&digits[..decpt as usize]);
            out.push(b'.');
            out.extend_from_slice(&digits[decpt as usize..]);
        } else {
            out.extend_from_slice(digits);
            out.resize(out.len() + (decpt - n) as usize, b'0');
        }
    } else {
        out.push(digits[0]);
        if n > 1 {
            out.push(b'.');
            out.extend_from_slice(&digits[1..]);
        }
        out.push(b'e');
        let exp = decpt - 1;
        out.push(if exp < 0 { b'-' } else { b'+' });
        let exp = exp.unsigned_abs();
        if exp < 10 {
            out.push(b'0');
        }
        write_integer(out, exp as i64);
    }
}

/// The shortest digits that read back as `d` (not negative), how many, and
/// where the point goes (the digits times ten to `decpt - n`) -- of two as
/// short and as near, the one ending in an even digit, as double-conversion
/// (Qt's) chooses.
fn shortest(d: f64) -> ([u8; 24], usize, i32) {
    let (digits, n, decpt) = rust_shortest(d);
    match tie_to_even(d, n) {
        Some(chosen) => chosen,
        None => (digits, n, decpt),
    }
}

/// Rust's shortest digits. They are double-conversion's but where two are
/// as near as each other: Rust takes the greater.
fn rust_shortest(d: f64) -> ([u8; 24], usize, i32) {
    use std::io::Write;
    let mut text = [0u8; 40];
    let len = {
        let mut cursor: &mut [u8] = &mut text[..];
        // Rust's exponent form is the shortest that reads back, as
        // double-conversion's (Qt's) shortest mode gives it.
        let _ = write!(cursor, "{:e}", d);
        40 - cursor.len()
    };
    let text = &text[..len];
    let e = text.iter().position(|&c| c == b'e').unwrap_or(len);
    let mut digits = [0u8; 24];
    let mut n = 0;
    for &c in &text[..e] {
        if c.is_ascii_digit() && n < digits.len() {
            digits[n] = c;
            n += 1;
        }
    }
    let mut exp: i32 = 0;
    let mut negative = false;
    for &c in &text[(e + 1).min(len)..] {
        if c == b'-' {
            negative = true;
        } else if c.is_ascii_digit() {
            exp = exp * 10 + (c - b'0') as i32;
        }
    }
    if negative {
        exp = -exp;
    }
    (digits, n, exp + 1)
}

/// Digits of a whole number, and how many.
fn decimal_digits(mut v: u128) -> ([u8; 40], usize) {
    let mut buf = [0u8; 40];
    let mut at = buf.len();
    loop {
        at -= 1;
        buf[at] = b'0' + (v % 10) as u8;
        v /= 10;
        if v == 0 {
            break;
        }
    }
    let n = buf.len() - at;
    let mut out = [0u8; 40];
    out[..n].copy_from_slice(&buf[at..]);
    (out, n)
}

/// Where two shortest forms are as near: the digits double-conversion gives
/// (BignumDtoa's GenerateShortestDigits). Two can only be as near when `d`
/// is exactly a decimal of one digit more than the shortest -- a fraction
/// over a power of two, of at most 18 digits in all -- so only such a `d`
/// is looked at again: the first length at which the digits cut short, or
/// the next above them, read back as `d`; the nearer of the two when both do,
/// and of two as near the one ending in an even digit. None when Rust's
/// digits are double-conversion's already.
fn tie_to_even(d: f64, rust_n: usize) -> Option<([u8; 24], usize, i32)> {
    let bits = d.to_bits();
    let exponent = ((bits >> 52) & 0x7FF) as i32;
    let fraction = bits & ((1u64 << 52) - 1);
    let (mut m, mut e) = if exponent == 0 { (fraction, -1074) } else { (fraction | 1u64 << 52, exponent - 1075) };
    if m == 0 {
        return None;
    }
    let zeros = m.trailing_zeros();
    m >>= zeros;
    e += zeros as i32;
    // A whole number has no tie of this size (see above); a fraction over
    // more than 2^26 has more than 18 digits.
    if e >= 0 || e < -26 {
        return None;
    }
    let k = (-e) as u32;
    let exact = m as u128 * 5u128.pow(k);
    if exact >= 1_000_000_000_000_000_000 {
        return None;
    }
    // d = exact / 10^k: `l` digits, the point `decpt` along.
    let (_, l) = decimal_digits(exact);
    if l <= rust_n {
        return None;
    }
    let decpt = l as i32 - k as i32;
    let reads_back = |value: u128, places: i32| -> bool {
        let text = format!("{value}e{places}");
        text.parse::<f64>().map(|x| x == d).unwrap_or(false)
    };
    for length in 1..l {
        let scale = 10u128.pow((l - length) as u32);
        let down = exact / scale;
        let rest = exact % scale;
        let up = down + 1;
        let places = decpt - length as i32;
        let down_ok = reads_back(down, places);
        let up_ok = reads_back(up, places);
        if !down_ok && !up_ok {
            continue;
        }
        let half = scale / 2;
        let chosen = if down_ok && up_ok {
            if rest < half {
                down
            } else if rest > half {
                up
            } else if down % 2 == 0 {
                down
            } else {
                up
            }
        } else if down_ok {
            down
        } else {
            up
        };
        // The chosen digits, their last noughts left off; where the point is
        // goes by the value (one more digit when rounding up carried).
        let (all, count) = decimal_digits(chosen);
        let point = places + count as i32;
        let mut kept = count;
        while kept > 1 && all[kept - 1] == b'0' {
            kept -= 1;
        }
        let mut out = [0u8; 24];
        out[..kept].copy_from_slice(&all[..kept]);
        return Some((out, kept, point));
    }
    None
}

/// `QByteArray::toLongLong` of the digits Qt's reader took as a number:
/// all of it a whole number in 64 bits, or nothing.
fn to_long_long(number: &[u8]) -> Option<i64> {
    let (negative, digits) = match number.first() {
        Some(b'-') => (true, &number[1..]),
        _ => (false, number),
    };
    if digits.is_empty() || !digits.iter().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let mut v: i128 = 0;
    for &c in digits {
        v = v * 10 + (c - b'0') as i128;
        if v > 1i128 << 63 {
            return None;
        }
    }
    let v = if negative { -v } else { v };
    if v < i64::MIN as i128 || v > i64::MAX as i128 {
        None
    } else {
        Some(v as i64)
    }
}

/// `QByteArray::toDouble` (qt_asciiToDouble) of the same: correctly rounded;
/// refused when it does not read, when it is too large for a double, and when
/// digits that are not all nought before the exponent come out as nought.
fn to_double(number: &[u8]) -> Option<f64> {
    let text = std::str::from_utf8(number).ok()?;
    let d: f64 = text.parse().ok()?;
    if !d.is_finite() {
        return None;
    }
    if d == 0.0 {
        for &c in number {
            if (b'1'..=b'9').contains(&c) {
                return None;
            }
            if c == b'e' || c == b'E' {
                break;
            }
        }
    }
    Some(d)
}

// ---- Reading ------------------------------------------------------------------------

struct Parser<'a> {
    json: &'a [u8],
    pos: usize,
    nesting: u32,
    error: i32,
    nodes: Vec<Node>,
    pool: Vec<u8>,
    spans: Vec<(u32, u32)>,
    stack: Vec<Node>,
    units: Vec<u16>,
    pairs: Vec<(Node, Node)>,
}

/// Reads `text` as `QJsonDocument::fromJson` does. The document keeps a copy
/// of the text; its root is NONE when the text did not read (`error` says
/// why, `offset` where, as Qt says them).
pub fn parse(text: &[u8]) -> Doc {
    let mut doc = Doc::new();
    doc.text = text.to_vec();
    // Texts over 2 GB do not fit Qt's sizes; a project is held to 250 MB
    // before it gets here.
    if doc.text.len() >= u32::MAX as usize {
        doc.error = DOCUMENT_TOO_LARGE;
        return doc;
    }
    let mut p = Parser {
        json: &doc.text,
        pos: 0,
        nesting: 0,
        error: NO_ERROR,
        nodes: Vec::new(),
        pool: Vec::new(),
        spans: Vec::new(),
        stack: Vec::new(),
        units: Vec::new(),
        pairs: Vec::new(),
    };
    let ok = p.document();
    let (pos, error) = (p.pos, p.error);
    let root = if ok { p.stack.pop() } else { None };
    let (mut nodes, pool, spans) = (std::mem::take(&mut p.nodes), std::mem::take(&mut p.pool), std::mem::take(&mut p.spans));
    drop(p);
    match root {
        Some(r) => {
            nodes.push(r);
            doc.root = (nodes.len() - 1) as u32;
            doc.nodes = nodes;
            doc.pool = pool;
            doc.spans = spans;
        }
        None => {
            doc.error = error;
            doc.offset = pos as i64;
        }
    }
    doc
}

impl Parser<'_> {
    fn end(&self) -> usize {
        self.json.len()
    }

    fn fail(&mut self, error: i32) -> bool {
        self.error = error;
        false
    }

    /// eatSpace: past spaces, tabs and line breaks; true when there is more.
    fn eat_space(&mut self) -> bool {
        while self.pos < self.end() {
            match self.json[self.pos] {
                b' ' | b'\t' | b'\n' | b'\r' => self.pos += 1,
                _ => break,
            }
        }
        self.pos < self.end()
    }

    /// nextToken: the next character past the spaces, taken, if it is one of
    /// JSON's own; 0 for any other (taken all the same) or for the end.
    fn next_token(&mut self) -> u8 {
        if !self.eat_space() {
            return 0;
        }
        let token = self.json[self.pos];
        self.pos += 1;
        match token {
            b'[' | b'{' | b':' | b',' | b']' | b'}' | b'"' => token,
            _ => 0,
        }
    }

    fn document(&mut self) -> bool {
        // The UTF-8 byte order mark, when more follows it.
        if self.end() > 3 && self.json[..3] == [0xEF, 0xBB, 0xBF] {
            self.pos = 3;
        }
        let token = self.next_token();
        let start = self.pos.saturating_sub(1);
        let ok = match token {
            b'[' => self.parse_array(start),
            b'{' => self.parse_object(start),
            _ => self.fail(ILLEGAL_VALUE),
        };
        if !ok {
            return false;
        }
        self.eat_space();
        if self.pos < self.end() {
            return self.fail(GARBAGE_AT_END);
        }
        true
    }

    fn container(&mut self, kind: u8, start: usize, mark: usize) {
        let first = self.nodes.len();
        let count;
        if kind == ARRAY {
            count = self.stack.len() - mark;
            self.nodes.extend_from_slice(&self.stack[mark..]);
        } else {
            let mut pairs = std::mem::take(&mut self.pairs);
            pairs.clear();
            let mut i = mark;
            while i + 1 < self.stack.len() {
                pairs.push((self.stack[i], self.stack[i + 1]));
                i += 2;
            }
            let kept = order_members(&KeyView { text: self.json, pool: &self.pool }, &mut pairs);
            for &(k, v) in &pairs[kept..] {
                self.nodes.push(k);
                self.nodes.push(v);
            }
            count = pairs.len() - kept;
            self.pairs = pairs;
        }
        self.stack.truncate(mark);
        let span = self.spans.len() as u64;
        self.spans.push((start as u32, self.pos as u32));
        self.stack.push(Node { kind, data: first as u64 | span << 32, len: count as u32, ..Node::default() });
    }

    /// parseArray, the `[` taken (it was at `start`).
    fn parse_array(&mut self, start: usize) -> bool {
        self.nesting += 1;
        if self.nesting > NESTING_LIMIT {
            return self.fail(DEEP_NESTING);
        }
        let mark = self.stack.len();
        if !self.eat_space() {
            return self.fail(UNTERMINATED_ARRAY);
        }
        if self.json[self.pos] == b']' {
            self.next_token();
        } else {
            loop {
                if !self.eat_space() {
                    return self.fail(UNTERMINATED_ARRAY);
                }
                if !self.parse_value() {
                    return false;
                }
                let token = self.next_token();
                if token == b']' {
                    break;
                } else if token != b',' {
                    let error = if !self.eat_space() { UNTERMINATED_ARRAY } else { MISSING_VALUE_SEPARATOR };
                    return self.fail(error);
                }
            }
        }
        self.nesting -= 1;
        self.container(ARRAY, start, mark);
        true
    }

    /// parseObject, the `{` taken.
    fn parse_object(&mut self, start: usize) -> bool {
        self.nesting += 1;
        if self.nesting > NESTING_LIMIT {
            return self.fail(DEEP_NESTING);
        }
        let mark = self.stack.len();
        let mut token = self.next_token();
        while token == b'"' {
            if !self.parse_member() {
                return false;
            }
            token = self.next_token();
            if token != b',' {
                break;
            }
            token = self.next_token();
            if token == b'}' {
                return self.fail(MISSING_OBJECT);
            }
        }
        if token != b'}' {
            return self.fail(UNTERMINATED_OBJECT);
        }
        self.nesting -= 1;
        self.container(OBJECT, start, mark);
        true
    }

    fn parse_member(&mut self) -> bool {
        if !self.parse_string() {
            return false;
        }
        if self.next_token() != b':' {
            return self.fail(MISSING_NAME_SEPARATOR);
        }
        if !self.eat_space() {
            return self.fail(UNTERMINATED_OBJECT);
        }
        self.parse_value()
    }

    /// A character taken, and whether it was `c`.
    fn take(&mut self, c: u8) -> bool {
        let got = self.json[self.pos];
        self.pos += 1;
        got == c
    }

    /// parseValue; there is at least one character.
    fn parse_value(&mut self) -> bool {
        let start = self.pos;
        let c = self.json[self.pos];
        self.pos += 1;
        match c {
            b'n' => {
                if self.end() - self.pos < 4 {
                    return self.fail(ILLEGAL_VALUE);
                }
                if self.take(b'u') && self.take(b'l') && self.take(b'l') {
                    self.stack.push(Node { kind: NULL, ..Node::default() });
                    return true;
                }
                self.fail(ILLEGAL_VALUE)
            }
            b't' => {
                if self.end() - self.pos < 4 {
                    return self.fail(ILLEGAL_VALUE);
                }
                if self.take(b'r') && self.take(b'u') && self.take(b'e') {
                    self.stack.push(Node { kind: TRUE, ..Node::default() });
                    return true;
                }
                self.fail(ILLEGAL_VALUE)
            }
            b'f' => {
                if self.end() - self.pos < 5 {
                    return self.fail(ILLEGAL_VALUE);
                }
                if self.take(b'a') && self.take(b'l') && self.take(b's') && self.take(b'e') {
                    self.stack.push(Node { kind: FALSE, ..Node::default() });
                    return true;
                }
                self.fail(ILLEGAL_VALUE)
            }
            b'"' => self.parse_string(),
            b'[' => self.parse_array(start),
            b'{' => self.parse_object(start),
            b',' => self.fail(ILLEGAL_VALUE),
            b'}' | b']' => self.fail(MISSING_OBJECT),
            _ => {
                self.pos -= 1;
                self.parse_number()
            }
        }
    }

    fn parse_number(&mut self) -> bool {
        let j = self.json;
        let end = self.end();
        let start = self.pos;
        let mut is_int = true;
        if self.pos < end && j[self.pos] == b'-' {
            self.pos += 1;
        }
        if self.pos < end && j[self.pos] == b'0' {
            self.pos += 1;
        } else {
            while self.pos < end && j[self.pos].is_ascii_digit() {
                self.pos += 1;
            }
        }
        if self.pos < end && j[self.pos] == b'.' {
            self.pos += 1;
            while self.pos < end && j[self.pos].is_ascii_digit() {
                is_int = is_int && j[self.pos] == b'0';
                self.pos += 1;
            }
        }
        if self.pos < end && (j[self.pos] == b'e' || j[self.pos] == b'E') {
            is_int = false;
            self.pos += 1;
            if self.pos < end && (j[self.pos] == b'-' || j[self.pos] == b'+') {
                self.pos += 1;
            }
            while self.pos < end && j[self.pos].is_ascii_digit() {
                self.pos += 1;
            }
        }
        if self.pos >= end {
            return self.fail(TERMINATION_BY_NUMBER);
        }
        let number = &j[start..self.pos];
        if is_int {
            if let Some(v) = to_long_long(number) {
                self.stack.push(Node { kind: INTEGER, data: v as u64, ..Node::default() });
                return true;
            }
        }
        let Some(d) = to_double(number) else {
            return self.fail(ILLEGAL_NUMBER);
        };
        let node = match double_as_i64(d) {
            Some(v) => Node { kind: INTEGER, data: v as u64, ..Node::default() },
            None => Node { kind: DOUBLE, data: d.to_bits(), ..Node::default() },
        };
        self.stack.push(node);
        true
    }

    /// parseString, the opening quote taken: a string without escapes is kept
    /// as its bytes (Qt keeps it as UTF-8), one with an escape in UTF-16.
    fn parse_string(&mut self) -> bool {
        let j = self.json;
        let end = self.end();
        let start = self.pos;
        let mut is_utf8 = true;
        let mut is_ascii = true;
        while self.pos < end {
            let c = j[self.pos];
            if c == b'"' {
                break;
            }
            if c == b'\\' {
                is_ascii = false;
                is_utf8 = false;
                break;
            }
            if c < 0x80 {
                self.pos += 1;
            } else {
                match utf8_char(j, self.pos) {
                    Some((_, n)) => self.pos += n,
                    None => return self.fail(ILLEGAL_UTF8_STRING),
                }
                is_ascii = false;
            }
        }
        self.pos += 1;
        if self.pos >= end {
            return self.fail(UNTERMINATED_STRING);
        }
        if is_utf8 {
            let len = (self.pos - 1 - start) as u32;
            let flags = if is_ascii { KEPT_ASCII } else { KEPT_UTF8 };
            self.stack.push(Node { kind: STRING, data: start as u64, len, flags, pad: 0 });
            return true;
        }
        self.pos = start;
        let mut units = std::mem::take(&mut self.units);
        units.clear();
        while self.pos < end {
            let c = j[self.pos];
            if c == b'"' {
                break;
            }
            let ch = if c == b'\\' {
                match self.scan_escape() {
                    Some(ch) => ch,
                    None => {
                        self.units = units;
                        return self.fail(ILLEGAL_ESCAPE_SEQUENCE);
                    }
                }
            } else {
                match utf8_char(j, self.pos) {
                    Some((ch, n)) => {
                        self.pos += n;
                        ch
                    }
                    None => {
                        self.units = units;
                        return self.fail(ILLEGAL_UTF8_STRING);
                    }
                }
            };
            // QChar::fromUcs4: two units past the first plane.
            if ch >= 0x10000 {
                let c = ch - 0x10000;
                units.push(0xD800 + (c >> 10) as u16);
                units.push(0xDC00 + (c & 0x3FF) as u16);
            } else {
                units.push(ch as u16);
            }
        }
        self.pos += 1;
        if self.pos >= end {
            self.units = units;
            return self.fail(UNTERMINATED_STRING);
        }
        let from = self.pool.len();
        let lone = utf16_to_wtf8(&units, &mut self.pool);
        self.units = units;
        let len = (self.pool.len() - from) as u32;
        let flags = KEPT_UTF16 | FLAG_POOL | if lone { FLAG_SURROGATES } else { 0 };
        self.stack.push(Node { kind: STRING, data: from as u64, len, flags, pad: 0 });
        true
    }

    /// scanEscapeSequence, at the backslash: what it stands for, or None
    /// (left where Qt leaves it).
    fn scan_escape(&mut self) -> Option<u32> {
        self.pos += 1;
        if self.pos >= self.end() {
            return None;
        }
        let escaped = self.json[self.pos];
        self.pos += 1;
        Some(match escaped {
            b'"' => 0x22,
            b'\\' => 0x5C,
            b'/' => 0x2F,
            b'b' => 0x08,
            b'f' => 0x0C,
            b'n' => 0x0A,
            b'r' => 0x0D,
            b't' => 0x09,
            b'u' => {
                if self.pos + 4 > self.end() {
                    return None;
                }
                let mut ch = 0u32;
                for _ in 0..4 {
                    ch <<= 4;
                    let d = match self.json[self.pos] {
                        c @ b'0'..=b'9' => c - b'0',
                        c @ b'a'..=b'f' => c - b'a' + 10,
                        c @ b'A'..=b'F' => c - b'A' + 10,
                        _ => return None,
                    };
                    ch |= d as u32;
                    self.pos += 1;
                }
                ch
            }
            // Not as strict as it could be: Qt takes any other as itself.
            other => other as u32,
        })
    }
}

/// One character of UTF-8 at `at`, checked as Qt's decoder checks it (no
/// overlong forms, no surrogates, nothing past U+10FFFF, nothing cut off):
/// the code point and how many bytes it took.
fn utf8_char(b: &[u8], at: usize) -> Option<(u32, usize)> {
    let c = b[at];
    let cont = |i: usize, lo: u8, hi: u8| -> Option<u32> {
        let x = *b.get(at + i)?;
        if x >= lo && x <= hi {
            Some((x & 0x3F) as u32)
        } else {
            None
        }
    };
    match c {
        0x00..=0x7F => Some((c as u32, 1)),
        0xC2..=0xDF => Some((((c & 0x1F) as u32) << 6 | cont(1, 0x80, 0xBF)?, 2)),
        0xE0 => Some((((c & 0x0F) as u32) << 12 | cont(1, 0xA0, 0xBF)? << 6 | cont(2, 0x80, 0xBF)?, 3)),
        0xE1..=0xEC | 0xEE..=0xEF => Some((((c & 0x0F) as u32) << 12 | cont(1, 0x80, 0xBF)? << 6 | cont(2, 0x80, 0xBF)?, 3)),
        0xED => Some((((c & 0x0F) as u32) << 12 | cont(1, 0x80, 0x9F)? << 6 | cont(2, 0x80, 0xBF)?, 3)),
        0xF0 => Some((
            ((c & 0x07) as u32) << 18 | cont(1, 0x90, 0xBF)? << 12 | cont(2, 0x80, 0xBF)? << 6 | cont(3, 0x80, 0xBF)?,
            4,
        )),
        0xF1..=0xF3 => Some((
            ((c & 0x07) as u32) << 18 | cont(1, 0x80, 0xBF)? << 12 | cont(2, 0x80, 0xBF)? << 6 | cont(3, 0x80, 0xBF)?,
            4,
        )),
        0xF4 => Some((
            ((c & 0x07) as u32) << 18 | cont(1, 0x80, 0x8F)? << 12 | cont(2, 0x80, 0xBF)? << 6 | cont(3, 0x80, 0xBF)?,
            4,
        )),
        _ => None,
    }
}

/// An object's members put in Qt's order (sortContainer): MSVC's
/// `std::stable_sort` by Qt's comparison of their keys, then `std::unique`
/// run backwards, so that of a key given twice the last stays. What stays is
/// `pairs[returned..]`.
fn order_members(view: &KeyView, pairs: &mut [(Node, Node)]) -> usize {
    if pairs.len() < 2 {
        return 0;
    }
    msvc_stable_sort(pairs, &|a: &(Node, Node), b: &(Node, Node)| view.compare(&a.0, &b.0) < 0);
    // std::unique over the reversed range: each one compared with the last
    // kept, the kept moved towards the end. Reversed place r is n - 1 - r.
    let n = pairs.len();
    let at = |r: usize| n - 1 - r;
    let mut first = 0usize;
    loop {
        let firstb = first;
        first += 1;
        if first == n {
            return 0;
        }
        if view.compare(&pairs[at(firstb)].0, &pairs[at(first)].0) == 0 {
            let mut kept = firstb;
            loop {
                first += 1;
                if first == n {
                    break;
                }
                if view.compare(&pairs[at(kept)].0, &pairs[at(first)].0) != 0 {
                    kept += 1;
                    pairs[at(kept)] = pairs[at(first)];
                }
            }
            // Reversed [0, kept] stays: forward, [n - (kept + 1), n).
            return n - (kept + 1);
        }
    }
}

/// Where an object's keys' bytes are.
struct KeyView<'a> {
    text: &'a [u8],
    pool: &'a [u8],
}

impl KeyView<'_> {
    fn bytes(&self, n: &Node) -> &[u8] {
        let from = (n.data & 0xFFFF_FFFF) as usize;
        let to = from + n.len as usize;
        if n.flags & FLAG_POOL != 0 {
            &self.pool[from..to]
        } else {
            &self.text[from..to]
        }
    }

    /// Qt's comparison of two keys (sortContainer's `compare`): two kept in
    /// UTF-16 by their UTF-16 units, two kept in UTF-8 by their bytes, one of
    /// each by `QUtf8::compareUtf8`.
    fn compare(&self, a: &Node, b: &Node) -> i32 {
        let (ab, bb) = (self.bytes(a), self.bytes(b));
        let a16 = a.flags & KEPT == KEPT_UTF16;
        let b16 = b.flags & KEPT == KEPT_UTF16;
        match (a16, b16) {
            (true, true) => compare_utf16(ab, bb),
            (true, false) => -compare_utf8_utf16(bb, ab),
            (false, true) => compare_utf8_utf16(ab, bb),
            (false, false) => compare_bytes(ab, bb),
        }
    }
}

// ---- MSVC's std::stable_sort, step for step ---------------------------------------

const ISORT_MAX: usize = 32;

/// MSVC's `std::stable_sort` (VC/Tools/MSVC/14.44.35207/include/algorithm,
/// `_Stable_sort_unchecked` with a buffer of half the elements, as
/// `_Optimistic_temporary_buffer` gets when there is memory): which of two
/// keys Qt calls neither less nor more than the other comes first is its to
/// say, and for keys kept in different ways Qt's comparison need not be a
/// consistent order.
pub fn msvc_stable_sort<T: Copy>(v: &mut [T], less: &impl Fn(&T, &T) -> bool) {
    let n = v.len();
    if n <= ISORT_MAX {
        insertion_sort(v, 0, n, less);
        return;
    }
    let mut temp: Vec<T> = Vec::with_capacity(n - n / 2);
    let capacity = n - n / 2;
    stable_sort_unchecked(v, 0, n, &mut temp, capacity, less);
}

fn insertion_sort<T: Copy>(v: &mut [T], first: usize, last: usize, less: &impl Fn(&T, &T) -> bool) {
    if first == last {
        return;
    }
    let mut mid = first;
    loop {
        mid += 1;
        if mid == last {
            return;
        }
        let val = v[mid];
        if less(&val, &v[first]) {
            v.copy_within(first..mid, first + 1);
            v[first] = val;
        } else {
            let mut hole = mid;
            let mut prev = hole;
            loop {
                prev -= 1;
                if !less(&val, &v[prev]) {
                    break;
                }
                v[hole] = v[prev];
                hole = prev;
            }
            v[hole] = val;
        }
    }
}

fn stable_sort_unchecked<T: Copy>(v: &mut [T], first: usize, last: usize, temp: &mut Vec<T>, capacity: usize, less: &impl Fn(&T, &T) -> bool) {
    let count = last - first;
    if count <= ISORT_MAX {
        insertion_sort(v, first, last, less);
    } else {
        let half = count >> 1;
        let half_ceil = count - half;
        let mid = first + half_ceil;
        if half_ceil <= capacity {
            buffered_merge_sort(v, first, mid, temp, less);
            buffered_merge_sort(v, mid, last, temp, less);
        } else {
            stable_sort_unchecked(v, first, mid, temp, capacity, less);
            stable_sort_unchecked(v, mid, last, temp, capacity, less);
        }
        buffered_inplace_merge(v, first, mid, last, half_ceil, half, temp, capacity, less);
    }
}

fn insertion_sort_chunks<T: Copy>(v: &mut [T], mut first: usize, last: usize, mut count: usize, less: &impl Fn(&T, &T) -> bool) {
    while ISORT_MAX < count {
        insertion_sort(v, first, first + ISORT_MAX, less);
        first += ISORT_MAX;
        count -= ISORT_MAX;
    }
    insertion_sort(v, first, last, less);
}

/// `_Merge_move_unchecked` / `_Uninitialized_merge_move`: [first, mid) and
/// [mid, last) of `src` merged into `dst` from `d`; the right one taken only
/// when it is less.
fn merge_move<T: Copy>(src: &[T], mut first: usize, mid: usize, last: usize, dst: &mut Vec<T>, less: &impl Fn(&T, &T) -> bool) {
    let mut next = mid;
    loop {
        if less(&src[next], &src[first]) {
            dst.push(src[next]);
            next += 1;
            if next == last {
                dst.extend_from_slice(&src[first..mid]);
                return;
            }
        } else {
            dst.push(src[first]);
            first += 1;
            if first == mid {
                dst.extend_from_slice(&src[next..last]);
                return;
            }
        }
    }
}

/// `_Chunked_merge_unchecked`: adjacent chunks of `chunk` merged from `src`
/// into `dst` (cleared first), a partial last chunk copied.
fn chunked_merge<T: Copy>(src: &[T], dst: &mut Vec<T>, chunk: usize, less: &impl Fn(&T, &T) -> bool) {
    dst.clear();
    let mut first = 0;
    let mut count = src.len();
    while chunk < count {
        count -= chunk;
        let mid1 = first + chunk;
        let chunk2 = chunk.min(count);
        count -= chunk2;
        let mid2 = mid1 + chunk2;
        merge_move(src, first, mid1, mid2, dst, less);
        first = mid2;
    }
    dst.extend_from_slice(&src[first..]);
}

/// `_Buffered_merge_sort_unchecked` of v[first..last).
fn buffered_merge_sort<T: Copy>(v: &mut [T], first: usize, last: usize, temp: &mut Vec<T>, less: &impl Fn(&T, &T) -> bool) {
    let count = last - first;
    insertion_sort_chunks(v, first, last, count, less);
    if count <= ISORT_MAX {
        return;
    }
    // The first merge into the buffer: chunks of ISORT_MAX.
    chunked_merge(&v[first..last], temp, ISORT_MAX, less);
    let mut chunk = ISORT_MAX;
    loop {
        chunk <<= 1;
        let mut back = Vec::with_capacity(count);
        chunked_merge(temp, &mut back, chunk, less);
        v[first..last].copy_from_slice(&back);
        if (count - 1) / 2 < chunk {
            return;
        }
        chunk <<= 1;
        chunked_merge(&v[first..last], temp, chunk, less);
    }
}

/// `_Buffered_inplace_merge_unchecked`: sorted [first, mid) and [mid, last)
/// merged in place.
#[allow(clippy::too_many_arguments)]
fn buffered_inplace_merge<T: Copy>(
    v: &mut [T],
    mut first: usize,
    mid: usize,
    mut last: usize,
    mut count1: usize,
    mut count2: usize,
    temp: &mut Vec<T>,
    capacity: usize,
    less: &impl Fn(&T, &T) -> bool,
) {
    if mid == last {
        return;
    }
    loop {
        if first == mid {
            return;
        }
        if less(&v[mid], &v[first]) {
            break;
        }
        first += 1;
        count1 -= 1;
    }
    let highest = mid - 1;
    loop {
        last -= 1;
        count2 -= 1;
        if mid == last {
            // _Rotate_one_right(first, mid, last + 1)
            let t = v[mid];
            v.copy_within(first..mid, first + 1);
            v[first] = t;
            return;
        }
        if less(&v[last], &v[highest]) {
            break;
        }
    }
    last += 1;
    count2 += 1;
    if count1 == 1 {
        // _Rotate_one_left(first, mid, last)
        let t = v[first];
        v.copy_within(mid..last, first);
        v[first + (last - mid)] = t;
        return;
    }
    if count1 <= count2 && count1 <= capacity {
        merge_buffer_left(v, first, mid, last, temp, less);
    } else if count2 <= capacity {
        merge_buffer_right(v, first, mid, last, temp, less);
    } else {
        // The buffer holds half the elements, so one of the two fits: MSVC's
        // divide-and-conquer never runs here. Merged with the right half
        // buffered a part at a time would differ; this cannot be reached.
        merge_buffer_left(v, first, mid, last, temp, less);
    }
}

/// `_Inplace_merge_buffer_left`.
fn merge_buffer_left<T: Copy>(v: &mut [T], mut first: usize, mut mid: usize, last: usize, temp: &mut Vec<T>, less: &impl Fn(&T, &T) -> bool) {
    temp.clear();
    temp.extend_from_slice(&v[first..mid]);
    let left_last = temp.len() - 1;
    let mut left_first = 0usize;
    v[first] = v[mid];
    first += 1;
    mid += 1;
    loop {
        if less(&v[mid], &temp[left_first]) {
            v[first] = v[mid];
            first += 1;
            mid += 1;
            if mid == last {
                let tail = &temp[left_first..];
                v[first..first + tail.len()].copy_from_slice(tail);
                return;
            }
        } else {
            v[first] = temp[left_first];
            first += 1;
            left_first += 1;
            if left_first == left_last {
                let moved = last - mid;
                v.copy_within(mid..last, first);
                v[first + moved] = temp[left_last];
                return;
            }
        }
    }
}

/// `_Inplace_merge_buffer_right`.
fn merge_buffer_right<T: Copy>(v: &mut [T], first: usize, mut mid: usize, mut last: usize, temp: &mut Vec<T>, less: &impl Fn(&T, &T) -> bool) {
    temp.clear();
    temp.extend_from_slice(&v[mid..last]);
    last -= 1;
    mid -= 1;
    v[last] = v[mid];
    let right_first = 0usize;
    let mut right_last = temp.len() - 1;
    // The left has at least two elements (one alone is rotated instead), so
    // there is one before the highest.
    mid -= 1;
    loop {
        if less(&temp[right_last], &v[mid]) {
            last -= 1;
            v[last] = v[mid];
            if first == mid {
                last -= 1;
                v[last] = temp[right_last];
                // _Move_backward_unchecked(right_first, right_last, last)
                let head = &temp[right_first..right_last];
                v[last - head.len()..last].copy_from_slice(head);
                return;
            }
            mid -= 1;
        } else {
            last -= 1;
            v[last] = temp[right_last];
            right_last -= 1;
            if right_first == right_last {
                last -= 1;
                v[last] = v[mid];
                // _Move_backward_unchecked(first, mid, last)
                let moved = mid - first;
                v.copy_within(first..mid, last - moved);
                v[first] = temp[right_first];
                return;
            }
        }
    }
}

// ---- A property's keys --------------------------------------------------------------

/// What `wavy_json_read_keys` says.
pub const KEYS_READ: i32 = 0;
pub const KEYS_TOO_MANY: i32 = 1;
pub const KEYS_INVALID_TIME: i32 = 2;

/// The most keys a property is read with: a key on every frame of the longest
/// Main (sound turned into keys, a track, an expression baked), many times over.
const MOST_KEYS: usize = 1 << 20;

/// A key's ease from its name, as `Ease(QString)` takes it.
fn ease_named(doc: &Doc, at: u32) -> Ease {
    let n = doc.node(at);
    if n.kind != STRING {
        return Ease::LINEAR;
    }
    let name = doc.string_bytes(&n);
    let kind = match name {
        b"hold" => Some(keys::KIND_HOLD),
        b"linear" => Some(keys::KIND_LINEAR),
        b"easeIn" => Some(keys::KIND_EASE_IN),
        b"custom" => Some(keys::KIND_CUSTOM),
        b"easeOut" => Some(keys::KIND_EASE_OUT),
        b"easeInOut" => Some(keys::KIND_EASE_IN_OUT),
        _ => None,
    };
    match kind {
        Some(kind) => Ease { kind, name: 0 },
        None => {
            let mut units = Vec::new();
            wtf8_to_utf16(name, &mut units);
            Ease { kind: keys::KIND_NAMED, name: keys::intern(&units) }
        }
    }
}

/// An array's two numbers, when it is an array of two.
fn pair(doc: &Doc, at: u32) -> Option<[f64; 2]> {
    if doc.kind(at) != ARRAY || doc.count(at) != 2 {
        return None;
    }
    Some([doc.to_double(doc.item(at, 0), 0.0), doc.to_double(doc.item(at, 1), 0.0)])
}

/// A property's keys from its "keyframes" (`array`), added to the keys in
/// How many label colours a key can take (engine.h's keyLabelCount).
const KEY_LABELS: u8 = 16;

/// `list`, sorted on their frames. A key may stand before its layer starts
/// (time below nought): Trim In and Split Layer leave the keys they pass
/// there, as After Effects does. Of two on one frame the one written last is
/// kept: a project that was saved opens again, whatever made it.
pub fn read_keys(doc: &Doc, array: u32, list: &mut keys::List) -> i32 {
    let count = doc.count(array) as usize;
    let count = if doc.kind(array) == ARRAY { count } else { 0 };
    if count > MOST_KEYS {
        return KEYS_TOO_MANY;
    }
    for i in 0..count {
        let item = doc.item(array, i);
        let k = if doc.kind(item) == OBJECT { item } else { NONE };
        let mut key = Key::default();
        key.frame = doc.to_double(doc.member(k, b"time"), f64::NAN);
        key.value = doc.to_double(doc.member(k, b"value"), 0.0);
        key.ease = ease_named(doc, doc.member(k, b"easing"));
        key.absolute = doc.to_bool(doc.member(k, b"absoluteHandles"), false);
        key.continuous = doc.to_bool(doc.member(k, b"continuous"), true);
        key.has_spatial = doc.to_bool(doc.member(k, b"hasSpatial"), false);
        if key.has_spatial {
            if let Some(out) = pair(doc, doc.member(k, b"spatialOut")) {
                key.spatial_out = out;
            }
            if let Some(inn) = pair(doc, doc.member(k, b"spatialIn")) {
                key.spatial_in = inn;
            }
        }
        if let Some(nc) = pair(doc, doc.member(k, b"normCurve")) {
            key.norm_curve = nc;
            key.has_norm_curve = true;
        }
        key.timing = doc.to_bool(doc.member(k, b"timing"), false);
        // QJsonValue::toInt: a number that is no whole number reads as none.
        let label = doc.to_double(doc.member(k, b"label"), 0.0);
        key.label = if label == label.trunc() { label.clamp(0.0, f64::from(KEY_LABELS)) as u8 } else { 0 };
        if !key.frame.is_finite() || key.frame.abs() > 1e9 {
            return KEYS_INVALID_TIME;
        }
        let curve = doc.member(k, b"bezier");
        if doc.kind(curve) == ARRAY && doc.count(curve) == 4 {
            key.custom = true;
            for n in 0..4 {
                key.curve[n] = doc.to_double(doc.item(curve, n), 0.0);
            }
        }
        list.push(key);
    }
    list.keys_mut().sort_by(|a, b| a.frame.total_cmp(&b.frame));
    let mut n = 1;
    while n < list.len() {
        if list.keys()[n].frame == list.keys()[n - 1].frame {
            list.erase(n - 1, n);
        } else {
            n += 1;
        }
    }
    KEYS_READ
}

/// A property's keys as Scene::json writes them: its "keyframes" array.
pub fn make_keys(doc: &mut Doc, list: &[Key]) -> u32 {
    let mut items = Vec::with_capacity(list.len());
    let mut entries: Vec<(u32, u32)> = Vec::with_capacity(12);
    let mut names: Vec<u16> = Vec::new();
    for k in list {
        entries.clear();
        let key = |doc: &mut Doc, name: &str| doc.make_string_latin1(name.as_bytes());
        let (n, v) = (key(doc, "time"), doc.make_number(k.frame));
        entries.push((n, v));
        let (n, v) = (key(doc, "value"), doc.make_number(k.value));
        entries.push((n, v));
        let name = key(doc, "easing");
        let ease = ease_text(k.ease, &mut names);
        let v = doc.make_string_utf16(ease);
        entries.push((name, v));
        if k.custom {
            let c: Vec<u32> = k.curve.iter().map(|&c| doc.make_number(c)).collect();
            let (n, v) = (key(doc, "bezier"), doc.make_array(&c));
            entries.push((n, v));
        }
        if k.has_norm_curve {
            let c: Vec<u32> = k.norm_curve.iter().map(|&c| doc.make_number(c)).collect();
            let (n, v) = (key(doc, "normCurve"), doc.make_array(&c));
            entries.push((n, v));
        }
        if k.has_spatial {
            let (n, v) = (key(doc, "hasSpatial"), doc.make_bool(true));
            entries.push((n, v));
            let c: Vec<u32> = k.spatial_out.iter().map(|&c| doc.make_number(c)).collect();
            let (n, v) = (key(doc, "spatialOut"), doc.make_array(&c));
            entries.push((n, v));
            let c: Vec<u32> = k.spatial_in.iter().map(|&c| doc.make_number(c)).collect();
            let (n, v) = (key(doc, "spatialIn"), doc.make_array(&c));
            entries.push((n, v));
        }
        if k.timing {
            let (n, v) = (key(doc, "timing"), doc.make_bool(true));
            entries.push((n, v));
        }
        if k.label > 0 {
            let (n, v) = (key(doc, "label"), doc.make_number(f64::from(k.label)));
            entries.push((n, v));
        }
        let (n, v) = (key(doc, "absoluteHandles"), doc.make_bool(k.absolute));
        entries.push((n, v));
        let (n, v) = (key(doc, "continuous"), doc.make_bool(k.continuous));
        entries.push((n, v));
        let object = doc.make_object(&entries);
        items.push(object);
    }
    doc.make_array(&items)
}

/// `QString(ease)`.
fn ease_text(ease: Ease, buffer: &mut Vec<u16>) -> &[u16] {
    let known: &str = match ease.kind {
        keys::KIND_LINEAR => "linear",
        keys::KIND_HOLD => "hold",
        keys::KIND_EASE_IN => "easeIn",
        keys::KIND_EASE_OUT => "easeOut",
        keys::KIND_EASE_IN_OUT => "easeInOut",
        keys::KIND_CUSTOM => "custom",
        _ => {
            let (name, length) = keys::name_of(ease.name);
            buffer.clear();
            if !name.is_null() {
                // SAFETY: a name's place stays valid while the program runs.
                buffer.extend_from_slice(unsafe { std::slice::from_raw_parts(name, length) });
            }
            return buffer;
        }
    };
    buffer.clear();
    buffer.extend(known.encode_utf16());
    buffer
}

// ---- For C++ ---------------------------------------------------------------------------

pub mod ffi {
    use super::*;

    /// A member of an object being made: its key (Latin-1 bytes when
    /// `latin1`, UTF-16 units otherwise) and the value made for it.
    #[repr(C)]
    pub struct Entry {
        pub key: *const std::ffi::c_void,
        pub length: usize,
        pub latin1: u32,
        pub value: u32,
    }

    unsafe fn slice<'a, T>(p: *const T, n: usize) -> &'a [T] {
        if p.is_null() || n == 0 {
            &[]
        } else {
            std::slice::from_raw_parts(p, n)
        }
    }

    /// `length` bytes of `text` read; never null. `wavy_json_error` says
    /// whether it read.
    #[no_mangle]
    pub unsafe extern "C" fn wavy_json_parse(text: *const u8, length: usize) -> *mut Doc {
        Box::into_raw(Box::new(parse(slice(text, length))))
    }

    /// A document to make values in.
    #[no_mangle]
    pub extern "C" fn wavy_json_new() -> *mut Doc {
        Box::into_raw(Box::new(Doc::new()))
    }

    #[no_mangle]
    pub unsafe extern "C" fn wavy_json_free(doc: *mut Doc) {
        if !doc.is_null() {
            drop(Box::from_raw(doc));
        }
    }

    /// Qt's error for the text read (0 when it read), and its offset.
    #[no_mangle]
    pub unsafe extern "C" fn wavy_json_error(doc: *const Doc, offset: *mut i64) -> i32 {
        let Some(doc) = doc.as_ref() else { return NO_ERROR };
        let (error, at) = doc.error();
        if !offset.is_null() {
            offset.write(at);
        }
        error
    }

    #[no_mangle]
    pub unsafe extern "C" fn wavy_json_root(doc: *const Doc) -> u32 {
        doc.as_ref().map_or(NONE, |d| d.root())
    }

    #[no_mangle]
    pub unsafe extern "C" fn wavy_json_node(doc: *const Doc, at: u32) -> Node {
        doc.as_ref().map_or(Node::default(), |d| d.node(at))
    }

    #[no_mangle]
    pub unsafe extern "C" fn wavy_json_count(doc: *const Doc, at: u32) -> u32 {
        doc.as_ref().map_or(0, |d| d.count(at))
    }

    #[no_mangle]
    pub unsafe extern "C" fn wavy_json_item(doc: *const Doc, at: u32, i: usize) -> u32 {
        doc.as_ref().map_or(NONE, |d| d.item(at, i))
    }

    /// An object's `i`th member: its value's node, its key's in `*key`.
    #[no_mangle]
    pub unsafe extern "C" fn wavy_json_entry(doc: *const Doc, at: u32, i: usize, key: *mut u32) -> u32 {
        let (k, v) = doc.as_ref().map_or((NONE, NONE), |d| d.entry(at, i));
        if !key.is_null() {
            key.write(k);
        }
        v
    }

    /// The value of the member called `key` (`length` ASCII bytes).
    #[no_mangle]
    pub unsafe extern "C" fn wavy_json_member(doc: *const Doc, at: u32, key: *const u8, length: usize) -> u32 {
        doc.as_ref().map_or(NONE, |d| d.member(at, slice(key, length)))
    }

    /// A string's bytes (WTF-8), or the bytes an array or object was read
    /// from: valid while the document is.
    #[no_mangle]
    pub unsafe extern "C" fn wavy_json_bytes(doc: *const Doc, at: u32, length: *mut usize) -> *const u8 {
        let bytes: &[u8] = doc.as_ref().map_or(&[], |d| d.bytes(at));
        if !length.is_null() {
            length.write(bytes.len());
        }
        bytes.as_ptr()
    }

    /// A string in UTF-16: how many units it is, written to `out` when there
    /// is `room` for them all.
    #[no_mangle]
    pub unsafe extern "C" fn wavy_json_utf16(doc: *const Doc, at: u32, out: *mut u16, room: usize) -> usize {
        let Some(doc) = doc.as_ref() else { return 0 };
        let mut units = Vec::new();
        doc.utf16(at, &mut units);
        if !out.is_null() && room >= units.len() {
            std::ptr::copy_nonoverlapping(units.as_ptr(), out, units.len());
        }
        units.len()
    }

    #[no_mangle]
    pub unsafe extern "C" fn wavy_json_make_null(doc: *mut Doc) -> u32 {
        doc.as_mut().map_or(NONE, |d| d.make_null())
    }

    #[no_mangle]
    pub unsafe extern "C" fn wavy_json_make_bool(doc: *mut Doc, b: u8) -> u32 {
        doc.as_mut().map_or(NONE, |d| d.make_bool(b != 0))
    }

    #[no_mangle]
    pub unsafe extern "C" fn wavy_json_make_integer(doc: *mut Doc, v: i64) -> u32 {
        doc.as_mut().map_or(NONE, |d| d.make_integer(v))
    }

    /// `QJsonValue(double)`.
    #[no_mangle]
    pub unsafe extern "C" fn wavy_json_make_number(doc: *mut Doc, v: f64) -> u32 {
        doc.as_mut().map_or(NONE, |d| d.make_number(v))
    }

    #[no_mangle]
    pub unsafe extern "C" fn wavy_json_make_string(doc: *mut Doc, units: *const u16, length: usize) -> u32 {
        doc.as_mut().map_or(NONE, |d| d.make_string_utf16(slice(units, length)))
    }

    #[no_mangle]
    pub unsafe extern "C" fn wavy_json_make_latin1(doc: *mut Doc, bytes: *const u8, length: usize) -> u32 {
        doc.as_mut().map_or(NONE, |d| d.make_string_latin1(slice(bytes, length)))
    }

    /// A part kept as Qt's JSON: the text Qt wrote for it.
    #[no_mangle]
    pub unsafe extern "C" fn wavy_json_make_raw(doc: *mut Doc, text: *const u8, length: usize) -> u32 {
        doc.as_mut().map_or(NONE, |d| d.make_raw(slice(text, length)))
    }

    #[no_mangle]
    pub unsafe extern "C" fn wavy_json_make_array(doc: *mut Doc, items: *const u32, count: usize) -> u32 {
        doc.as_mut().map_or(NONE, |d| d.make_array(slice(items, count)))
    }

    #[no_mangle]
    pub unsafe extern "C" fn wavy_json_make_object(doc: *mut Doc, entries: *const Entry, count: usize) -> u32 {
        let Some(d) = doc.as_mut() else { return NONE };
        let mut pairs = Vec::with_capacity(count);
        for e in slice(entries, count) {
            let key = if e.latin1 != 0 {
                d.make_string_latin1(slice(e.key as *const u8, e.length))
            } else {
                d.make_string_utf16(slice(e.key as *const u16, e.length))
            };
            pairs.push((key, e.value));
        }
        d.make_object(&pairs)
    }

    /// A property's keys (`block`, the C++ handle's) as their "keyframes".
    #[no_mangle]
    pub unsafe extern "C" fn wavy_json_make_keys(doc: *mut Doc, block: *const keys::Block) -> u32 {
        let Some(d) = doc.as_mut() else { return NONE };
        make_keys(d, keys::slice(block))
    }

    /// The keys of a "keyframes" array added to the C++ handle at `slot`
    /// (KEYS_READ, or why not).
    #[no_mangle]
    pub unsafe extern "C" fn wavy_json_read_keys(doc: *const Doc, array: u32, slot: *mut *mut keys::Block) -> i32 {
        let Some(d) = doc.as_ref() else { return KEYS_READ };
        if slot.is_null() {
            return KEYS_READ;
        }
        let mut list = keys::List::new(slot);
        read_keys(d, array, &mut list)
    }

    /// The document at `root` written as `QJsonDocument::toJson` writes it:
    /// valid until the next write or the document is freed.
    #[no_mangle]
    pub unsafe extern "C" fn wavy_json_write(doc: *mut Doc, root: u32, compact: u8, length: *mut usize) -> *const u8 {
        let Some(d) = doc.as_mut() else {
            if !length.is_null() {
                length.write(0);
            }
            return std::ptr::null();
        };
        let written = d.write(root, compact != 0);
        if !length.is_null() {
            length.write(written.len());
        }
        written.as_ptr()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn round(text: &str, compact: bool) -> String {
        let mut doc = parse(text.as_bytes());
        assert_eq!(doc.error().0, NO_ERROR, "{text}");
        let root = doc.root();
        String::from_utf8_lossy(doc.write(root, compact)).into_owned()
    }

    #[test]
    fn numbers_as_qt_writes_them() {
        let cases: &[(f64, &str)] = &[
            (1e16, "1e+16"),
            (0.0001, "1e-04"),
            (0.001, "0.001"),
            (0.1, "0.1"),
            (1.0 / 3.0, "0.3333333333333333"),
            (2.5e-5, "2.5e-05"),
            (1.5e300, "1.5e+300"),
            (5e-324, "5e-324"),
            (1.7976931348623157e308, "1.7976931348623157e+308"),
            (9223372036854775808.0, "9223372036854776000"),
            (1.2345678901234568e29, "1.2345678901234568e+29"),
            (0.00012, "0.00012"),
            (1.2e-5, "1.2e-05"),
            (1200000.0, "1200000"),
            (12000000.0, "1.2e+07"),
            (100000.0, "1e+05"),
            (10000.0, "10000"),
            // Two as near: the even one, as double-conversion.
            (691156050884908.25, "691156050884908.2"),
            (-200357516879566.125, "-200357516879566.12"),
            (2.98023223876953125e-08, "2.9802322387695312e-08"),
            (842531790817165.25, "842531790817165.2"),
        ];
        for &(d, want) in cases {
            let mut out = Vec::new();
            write_double(&mut out, d);
            assert_eq!(String::from_utf8(out).unwrap(), want, "{d:e}");
        }
    }

    #[test]
    fn reads_and_writes_as_qt() {
        assert_eq!(round("[1.0, -0, 1e2, 1.5, 9223372036854775808, 10000000000000000]", true), "[1,0,100,1.5,9223372036854776000,10000000000000000]");
        assert_eq!(round(r#"{"b":1,"a":2,"b":3}"#, true), r#"{"a":2,"b":3}"#);
        assert_eq!(round(r#"{"e":[],"o":{},"n":[1,[2],{"k":3}]}"#, false), "{\n    \"e\": [\n    ],\n    \"n\": [\n        1,\n        [\n            2\n        ],\n        {\n            \"k\": 3\n        }\n    ],\n    \"o\": {\n    }\n}\n");
        assert_eq!(round(r#"["a\ud800b", "\u0001", "\/", "\x"]"#, true), r#"["a\ud800b","\u0001","/","x"]"#);
        assert_eq!(round("{\"\u{e9}\":1,\"z\":2,\"\u{fffd}\":3,\"\u{1f600}\":4}", true), "{\"z\":2,\"\u{e9}\":1,\"\u{fffd}\":3,\"\u{1f600}\":4}");
    }

    #[test]
    fn errors_as_qt_gives_them() {
        let cases: &[(&[u8], i32, i64)] = &[
            (b"[01]", MISSING_VALUE_SEPARATOR, 3),
            (b"[1E400]", ILLEGAL_NUMBER, 6),
            (b"[-]", ILLEGAL_NUMBER, 2),
            (b"[+1]", ILLEGAL_NUMBER, 1),
            (b"[\"\xff\"]", ILLEGAL_UTF8_STRING, 2),
            (b"[1] x", GARBAGE_AT_END, 4),
            (b"1", ILLEGAL_VALUE, 1),
            (b"", ILLEGAL_VALUE, 0),
            (b"[1,]", MISSING_OBJECT, 4),
            (b"{\"a\":1,}", MISSING_OBJECT, 8),
            (b"[tru]", ILLEGAL_VALUE, 2),
            (b"[nulll]", MISSING_VALUE_SEPARATOR, 6),
            (b"[\"abc", UNTERMINATED_STRING, 6),
            (b"[\"a\\u1234", UNTERMINATED_STRING, 10),
            (b"[\"\\u12g4\"]", ILLEGAL_ESCAPE_SEQUENCE, 6),
            (b"{\"a\":", UNTERMINATED_OBJECT, 5),
            (b"[1", TERMINATION_BY_NUMBER, 2),
            (b"[1e-99999999999999]", ILLEGAL_NUMBER, 18),
        ];
        for &(text, error, offset) in cases {
            let doc = parse(text);
            assert_eq!(doc.error(), (error, offset), "{}", String::from_utf8_lossy(text));
        }
        let deep = |n: usize| [vec![b'['; n], vec![b']'; n]].concat();
        assert_eq!(parse(&deep(1024)).error().0, NO_ERROR);
        assert_eq!(parse(&deep(1025)).error(), (DEEP_NESTING, 1025));
    }

    #[test]
    fn stable_sort_is_stable() {
        let mut v: Vec<(u32, u32)> = (0..1000u32).map(|i| ((i * 7919) % 13, i)).collect();
        msvc_stable_sort(&mut v, &|a: &(u32, u32), b: &(u32, u32)| a.0 < b.0);
        for w in v.windows(2) {
            assert!(w[0].0 < w[1].0 || (w[0].0 == w[1].0 && w[0].1 < w[1].1));
        }
    }
}
