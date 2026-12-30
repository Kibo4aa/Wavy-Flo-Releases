//! JSXBIN: the form Adobe's ExtendScript tools save a script in, read back
//! into JavaScript that does what the script does (jsxbin.cpp `Reader`,
//! `Writer`, `decodeJsxbin`, `isJsxbin`, moved term for term, its messages
//! word for word). A compiled script comes from outside -- a panel downloaded,
//! an eval("@JSXBIN@...") inside one -- so whatever its letters are, they are
//! read safely here.
//!
//! What is new, on purpose: a run of zeros is counted without recursion (the
//! C++ recursed once for every link of the run, and a long enough one ran the
//! stack out), a function may not claim more arguments than 65,536 (the
//! C++ made a name for every one it claimed, a hundred million if it said so),
//! and a script is read on a thread of its own with room for the deepest
//! nesting the reader lets through (`decode`).
//! `--precision-self-test` keeps the C++ and holds this to it.

use std::collections::BTreeMap;

use crate::qchar::{is_digit, is_letter, is_letter_or_number, is_space};

const MAX_DEPTH: i32 = 3000; // nested deeper than any script is written
const MOST_ARGUMENTS: i32 = 1 << 16;

fn words(text: &str) -> Vec<u16> {
    text.encode_utf16().collect()
}
fn same(units: &[u16], ascii: &str) -> bool {
    units.len() == ascii.len() && ascii.bytes().zip(units).all(|(b, &u)| u == u16::from(b))
}
fn join(items: &[Vec<u16>], with: &str) -> Vec<u16> {
    let mut out = Vec::new();
    for (i, item) in items.iter().enumerate() {
        if i > 0 {
            out.extend(with.encode_utf16());
        }
        out.extend_from_slice(item);
    }
    out
}
/// A double to an int as MSVC converts one: past the range, or NaN, the lowest.
fn trunc_i32(v: f64) -> i32 {
    if v.is_nan() || v <= -2147483649.0 || v >= 2147483648.0 {
        i32::MIN
    } else {
        v as i32
    }
}
fn trunc_i64(v: f64) -> i64 {
    if v.is_nan() || v < -9223372036854775808.0 || v >= 9223372036854775808.0 {
        i64::MIN
    } else {
        v as i64
    }
}

/// printf's %.17g, which is what QString::number(v, 'g', 17) gives (asked of
/// Qt itself): 17 significant digits, trailing zeros dropped, the exponent
/// written when it is below -4 or 17 and over, with two digits at least.
fn g17(v: f64) -> String {
    let e = format!("{v:.16e}");
    let (mantissa, exponent) = e.split_once('e').unwrap_or((&e, "0"));
    let exponent: i32 = exponent.parse().unwrap_or(0);
    let sign = if mantissa.starts_with('-') { "-" } else { "" };
    let digits: Vec<u8> = mantissa.bytes().filter(u8::is_ascii_digit).collect();
    let trim = |s: &mut String| {
        if s.contains('.') {
            while s.ends_with('0') {
                s.pop();
            }
            if s.ends_with('.') {
                s.pop();
            }
        }
    };
    if !(-4..17).contains(&exponent) {
        let mut m = String::from(digits[0] as char);
        m.push('.');
        m.extend(digits[1..].iter().map(|&d| d as char));
        trim(&mut m);
        return format!("{sign}{m}e{}{:02}", if exponent < 0 { '-' } else { '+' }, exponent.abs());
    }
    let mut s = String::new();
    if exponent >= 0 {
        let point = exponent as usize + 1;
        s.extend(digits[..point].iter().map(|&d| d as char));
        s.push('.');
        s.extend(digits[point..].iter().map(|&d| d as char));
    } else {
        s.push_str("0.");
        s.extend(std::iter::repeat('0').take((-exponent - 1) as usize));
        s.extend(digits.iter().map(|&d| d as char));
    }
    trim(&mut s);
    format!("{sign}{s}")
}

fn number_text(v: f64) -> Vec<u16> {
    if v.is_nan() {
        return words("NaN");
    }
    if v.is_infinite() {
        return words(if v > 0.0 { "Infinity" } else { "(-Infinity)" });
    }
    if v == 0.0 {
        return words(if v.is_sign_negative() { "(-0)" } else { "0" });
    }
    let s = if v == v.floor() && v.abs() < 9007199254740992.0 { (v as i64).to_string() } else { g17(v) };
    words(&if v < 0.0 { format!("({s})") } else { s })
}

pub fn string_literal(text: &[u16]) -> Vec<u16> {
    let mut out = Vec::with_capacity(text.len() + 2);
    out.push(u16::from(b'"'));
    for &u in text {
        match u {
            0x22 => out.extend(words("\\\"")),
            0x5C => out.extend(words("\\\\")),
            0x0A => out.extend(words("\\n")),
            0x0D => out.extend(words("\\r")),
            0x09 => out.extend(words("\\t")),
            0x08 => out.extend(words("\\b")),
            0x0C => out.extend(words("\\f")),
            0x0B => out.extend(words("\\v")),
            _ if u < 0x20 || u >= 0x7f => out.extend(words(&format!("\\u{u:04x}"))),
            _ => out.push(u),
        }
    }
    out.push(u16::from(b'"'));
    out
}

fn identifier_name(name: &[u16]) -> bool {
    if name.is_empty() {
        return false;
    }
    name.iter().enumerate().all(|(i, &c)| {
        c == u16::from(b'_')
            || c == u16::from(b'$')
            || if c < 0x80 { is_letter(c) || (i > 0 && is_digit(c)) } else { is_letter_or_number(c) }
    })
}

fn reserved(name: &[u16]) -> bool {
    const WORDS: [&str; 36] = [
        "break", "case", "catch", "class", "const", "continue", "debugger", "default", "delete", "do", "else", "enum",
        "export", "extends", "false", "finally", "for", "function", "if", "import", "in", "instanceof", "new", "null",
        "return", "super", "switch", "this", "throw", "true", "try", "typeof", "var", "void", "while", "with",
    ];
    WORDS.iter().any(|w| same(name, w))
}

/// A name as a variable: itself, or one made from it when JavaScript would not
/// read it as one (names a compiler or an obfuscator left behind).
fn ident(name: &[u16]) -> Vec<u16> {
    if identifier_name(name) && !reserved(name) {
        return name.to_vec();
    }
    let mut made = words("__wf$");
    for &c in name {
        made.extend(words(&format!("{c:x}_")));
    }
    made
}

// ---- reading -------------------------------------------------------------------

#[derive(Default)]
struct Node {
    kind: u8,
    /// A statement's line in the original script.
    line: i32,
    labels: Vec<Vec<u16>>,
    /// A name, an operator, a member; a regular expression's pattern and flags.
    name: Vec<u16>,
    op: Vec<u16>,
    /// Literal values, as JavaScript (empty when there is none).
    lit1: Vec<u16>,
    lit2: Vec<u16>,
    /// A string constant's own text, when it is one.
    raw: Vec<u16>,
    is_string: bool,
    f1: bool,
    f2: bool,
    n1: f64,
    n2: f64,
    a: Option<Box<Node>>,
    b: Option<Box<Node>>,
    c: Option<Box<Node>>,
    d: Option<Box<Node>>,
    list: Vec<Option<Box<Node>>>,
    list2: Vec<Option<Box<Node>>>,
    names: Vec<Vec<u16>>,
    /// A function: its arguments, its own variables, whether it is the script itself.
    params: Vec<Vec<u16>>,
    locals: Vec<Vec<u16>>,
    closure: bool,
}

type P = Option<Box<Node>>;

struct Reader {
    /// 0, 1, 2: versions 1.0, 2.0, 2.1.
    version: usize,
    error: Vec<u16>,
    data: Vec<u16>,
    pos: usize,
    /// Left of a run of zeros.
    zeros: i32,
    depth: i32,
    symbols: BTreeMap<i64, Vec<u16>>,
}

impl Reader {
    fn new(text: &[u16]) -> Reader {
        let data = text
            .iter()
            .copied()
            .filter(|&u| !(u == 0x20 || u == 0x09 || u == 0x0D || u == 0x0A || u == 0x5C || u == 0xFEFF))
            .collect();
        Reader { version: 1, error: Vec::new(), data, pos: 0, zeros: 0, depth: 0, symbols: BTreeMap::new() }
    }
    fn signature(&mut self) -> bool {
        const KNOWN: [&str; 3] = ["@JSXBIN@ES@1.0@", "@JSXBIN@ES@2.0@", "@JSXBIN@ES@2.1@"];
        for (v, known) in KNOWN.iter().enumerate() {
            if self.data.len() >= 15 && same(&self.data[..15], known) {
                self.version = v;
                self.pos = 15;
                return true;
            }
        }
        self.fail("not a compiled script of a version Wavy-Flo knows (1.0, 2.0, 2.1)");
        false
    }
    fn failed(&self) -> bool {
        !self.error.is_empty()
    }
    fn fail_units(&mut self, why: Vec<u16>) {
        if self.error.is_empty() {
            let mut error = why;
            error.extend(words(&format!(" (at {} of {})", self.pos, self.data.len())));
            self.error = error;
        }
    }
    fn fail(&mut self, why: &str) {
        if self.error.is_empty() {
            self.fail_units(words(why));
        }
    }
    fn program(&mut self) -> P {
        let root = self.node();
        if !self.failed() && root.is_none() {
            self.fail("the script is empty");
        }
        root
    }

    fn next(&mut self) -> u16 {
        if self.pos < self.data.len() {
            self.pos += 1;
            return self.data[self.pos - 1];
        }
        self.pos += 1;
        self.fail("the script ends early");
        0
    }
    fn peek(&self) -> u16 {
        self.data.get(self.pos).copied().unwrap_or(0)
    }
    fn back(&mut self) {
        self.pos -= 1;
    }

    /// How many zeros a run that began with "0" counts: its links summed,
    /// one after another rather than one inside another.
    fn run(&mut self) -> i32 {
        let mut total = 0i32;
        loop {
            let levels = i32::from(self.next()) - 0x3f;
            if levels <= 0 {
                self.fail("a broken run of zeros");
                return total.wrapping_add(1);
            }
            if levels > 0x1b {
                if self.peek() == u16::from(b'A') {
                    self.pos += 1;
                    return total.wrapping_add(levels + 1);
                }
                if self.peek() == u16::from(b'0') {
                    self.pos += 1;
                    total = total.wrapping_add(levels);
                    continue;
                }
            }
            return total.wrapping_add(levels);
        }
    }
    fn byte(&mut self) -> i32 {
        if self.zeros > 0 {
            self.zeros -= 1;
            return 0;
        }
        let m = self.next();
        if m == u16::from(b'0') {
            self.zeros = self.run() - 1;
            return 0;
        }
        if (u16::from(b'A')..=u16::from(b'Z')).contains(&m) {
            return i32::from(m - u16::from(b'A'));
        }
        if m > u16::from(b'Z') && m <= u16::from(b'n') {
            let z = i32::from(self.next());
            let low = if z > 0x5A { if z <= 0x66 { z - 0x47 } else { -1 } } else { z - 0x41 };
            if low < 0 {
                self.fail("a broken number");
                return 0;
            }
            return (low | ((i32::from(m) + 1) * 32)) & 0xff;
        }
        self.fail("a broken number");
        0
    }
    fn number(&mut self) -> f64 {
        if self.zeros > 0 {
            self.zeros -= 1;
            return 0.0;
        }
        let mut t = self.next();
        let mut sign = 1.0;
        if t == u16::from(b'y') {
            sign = -1.0;
            t = self.next();
        }
        if t == u16::from(b'2') || t == u16::from(b'4') || t == u16::from(b'8') {
            let n = i32::from(t - u16::from(b'0'));
            let mut bits = 0u64;
            for i in 0..n {
                bits |= (self.byte() as u64) << (8 * i);
            }
            if n == 8 {
                return sign * f64::from_bits(bits);
            }
            return sign * bits as f64;
        }
        self.back();
        sign * f64::from(self.byte())
    }
    /// A count, a length, a kind: written without its sign.
    fn count(&mut self) -> i32 {
        let n = self.number().abs();
        if n > 1e8 {
            self.fail("a broken count");
            return 0;
        }
        trunc_i32(n)
    }
    fn boolean(&mut self) -> bool {
        let t = self.next();
        if t == u16::from(b't') {
            return true;
        }
        if t != u16::from(b'f') {
            self.fail("a broken yes/no");
        }
        false
    }
    fn string(&mut self) -> Vec<u16> {
        let length = self.count();
        let mut s = Vec::new();
        let mut i = 0;
        while i < length && !self.failed() {
            // ushort(double) as MSVC makes it: through an int, its low sixteen bits.
            s.push(trunc_i32(self.number()) as u16);
            i += 1;
        }
        s
    }
    fn symbol(&mut self) -> Vec<u16> {
        if self.next() == u16::from(b'z') {
            let name = self.string();
            let id = trunc_i64(self.number());
            self.symbols.insert(id, name.clone());
            return name;
        }
        self.back();
        let id = trunc_i64(self.number());
        self.symbols.get(&id).cloned().unwrap_or_default()
    }
    /// A name, and (from 2.0) a yes/no that goes with it.
    fn reference(&mut self) -> Vec<u16> {
        let name = self.symbol();
        if self.version != 0 {
            self.boolean();
        }
        name
    }
    /// A literal value as JavaScript; empty when there is none.
    fn value(&mut self, into: Option<&mut Node>) -> Vec<u16> {
        let t = self.next();
        match t {
            0x6E => Vec::new(),                   // n
            0x61 | 0x62 => words("null"),         // a, b
            0x63 => words(if self.boolean() { "true" } else { "false" }), // c
            0x64 => {
                let v = self.number();
                number_text(v)
            } // d
            0x65 => {
                // e
                let s = self.string();
                let literal = string_literal(&s);
                if let Some(node) = into {
                    node.raw = s;
                    node.is_string = true;
                }
                literal
            }
            _ => {
                self.fail("a broken value");
                Vec::new()
            }
        }
    }
    /// Where a statement is: its line, its body (for those that have one), its labels.
    fn place(&mut self, n: &mut Node) {
        n.line = 0.max(trunc_i32(self.number()));
        if n.line > 10_000_000 {
            n.line = 0;
        }
        n.a = self.node();
        let labels = self.count();
        let mut i = 0;
        while i < labels && !self.failed() {
            let label = self.symbol();
            n.labels.push(label);
            i += 1;
        }
    }
    fn nodes(&mut self) -> Vec<P> {
        let mut out = Vec::new();
        let n = self.count();
        let mut i = 0;
        while i < n && !self.failed() {
            out.push(self.node());
            i += 1;
        }
        out
    }
    fn signature_of(&mut self, n: &mut Node) {
        let mut named: BTreeMap<i64, Vec<u16>> = BTreeMap::new();
        let count = self.count();
        let mut i = 0;
        while i < count && !self.failed() {
            let name = self.symbol();
            let key = trunc_i64(self.number());
            named.insert(key, name);
            i += 1;
        }
        let arguments = self.count();
        self.count(); // its variables
        self.count(); // its constants
        n.name = self.symbol();
        n.closure = (trunc_i64(self.number()) & 1) != 0;
        if arguments > MOST_ARGUMENTS {
            self.fail("a broken count");
            return;
        }
        for i in 0..arguments.max(0) {
            let found = named.get(&(0x20000000i64 + i64::from(i)));
            n.params.push(match found {
                Some(name) if !name.is_empty() => ident(name),
                _ => words(&format!("__wf_arg{i}")),
            });
        }
        for (&key, name) in &named {
            let range = key >> 29;
            if (range == 2 || range == 3) && !name.is_empty() && !same(name, "arguments") {
                let made = ident(name);
                if !n.params.contains(&made) && !n.locals.contains(&made) {
                    n.locals.push(made);
                }
            }
        }
    }

    fn node(&mut self) -> P {
        if self.failed() {
            return None;
        }
        let marker = self.next();
        if marker == u16::from(b'n') || self.failed() {
            return None;
        }
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            self.fail("nested too deeply");
            return None;
        }
        let mut n = Box::new(Node { kind: marker as u8, ..Node::default() });
        let v2 = self.version != 0;
        match marker {
            0x41 => n.a = self.node(), // A: [ ... ]
            0x42 => {
                // B: x.y = ...
                n.a = self.node();
                n.b = self.node();
                n.lit1 = self.value(None);
                n.f1 = self.boolean();
            }
            0x43 | 0x55 => {
                // C: a op b; U: a && b
                n.op = self.symbol();
                n.a = self.node();
                n.b = self.node();
                n.lit1 = self.value(None);
                n.lit2 = self.value(None);
            }
            0x44 => {
                // D: break / continue
                self.place(&mut n);
                n.name = self.symbol();
                n.f1 = self.boolean();
            }
            0x45 => {
                // E: call, new
                n.a = self.node();
                n.b = self.node();
                n.f1 = self.boolean();
            }
            0x46 => {
                // F: constant
                let mut lit = Node::default();
                let literal = self.value(Some(&mut lit));
                n.lit1 = literal;
                n.raw = lit.raw;
                n.is_string = lit.is_string;
            }
            0x47 => {
                // G: const x = ...
                n.name = self.symbol();
                self.count();
                n.b = self.node();
                n.lit1 = self.value(None);
                self.boolean();
                self.boolean();
            }
            0x48 => self.place(&mut n), // H: debugger
            0x49 | 0x4A | 0x4E | 0x5A => {
                // I: do ... while; J: expression; N: function expression; Z: return
                self.place(&mut n);
                n.b = self.node();
            }
            0x4B => {
                // K: for (;;)
                self.place(&mut n);
                n.b = self.node();
                n.c = self.node();
                n.d = self.node();
            }
            0x4C => {
                // L: for (x in o), for each
                self.place(&mut n);
                n.b = self.node();
                n.c = self.node();
                self.count();
                self.symbol();
                if v2 {
                    n.f1 = self.boolean();
                }
            }
            0x4D => {
                // M: function
                self.place(&mut n);
                self.signature_of(&mut n);
                self.count();
            }
            0x4F => {
                // O: if
                self.place(&mut n);
                n.b = self.node();
                n.c = self.node();
            }
            0x50 => {
                // P: x.y++
                n.a = self.node();
                n.n1 = self.number();
                n.f1 = self.boolean();
            }
            0x51 => {
                // Q: a[b]
                self.reference();
                n.a = self.node();
                n.b = self.node();
            }
            0x52 => {
                // R: a, b
                n.list = self.nodes();
                n.f1 = self.boolean();
            }
            0x53 => {
                // S: local = ...
                let name = self.symbol();
                n.name = ident(&name);
                self.count();
                n.b = self.node();
                n.lit1 = self.value(None);
                n.f1 = self.boolean();
                n.f2 = self.boolean();
            }
            0x54 => {
                // T: local++
                let name = self.symbol();
                n.name = ident(&name);
                self.count();
                n.n1 = self.number();
                n.f1 = self.boolean();
            }
            0x56 => {
                // V: a local
                let name = self.reference();
                n.name = ident(&name);
                self.count();
            }
            0x57 => {
                // W: { ... }
                self.symbol();
                let fields = self.count();
                let mut i = 0;
                while i < fields && !self.failed() {
                    let name = self.symbol();
                    n.names.push(name);
                    let value = self.node();
                    n.list.push(value);
                    i += 1;
                }
            }
            0x58 => {
                // X: a.b
                n.name = self.reference();
                n.a = self.node();
            }
            0x59 => {
                // Y: /re/flags
                n.name = self.string();
                n.op = self.string();
            }
            0x61 => {
                // a: for (i = a; i < b; i += c)
                self.place(&mut n);
                n.b = self.node();
                n.n1 = self.number();
                n.c = self.node();
                n.n2 = self.number();
                self.count();
                n.op = self.symbol();
            }
            0x62 => {
                // b: statements
                self.place(&mut n);
                n.list = self.nodes();
                let more = self.nodes();
                n.list.extend(more);
            }
            0x63 => {
                // c: switch
                self.place(&mut n);
                n.b = self.node();
                n.list = self.nodes();
                n.list2 = self.nodes();
            }
            0x64 => {
                // d: a ? b : c
                n.a = self.node();
                n.b = self.node();
                n.c = self.node();
            }
            0x65 => {
                // e: this
                self.reference();
            }
            0x66 | 0x6C | 0x6D => {
                // f: throw; l: while; m: with
                self.place(&mut n);
                n.b = self.node();
            }
            0x67 => {
                // g: try
                self.place(&mut n);
                let catches = self.count();
                n.b = self.node();
                let mut i = 0;
                while i < catches && !self.failed() {
                    let name = self.symbol();
                    n.names.push(ident(&name));
                    let test = self.node();
                    n.list.push(test);
                    let body = self.node();
                    n.list2.push(body);
                    i += 1;
                }
            }
            0x68 | 0x69 => {
                // h: -a, !a; i: typeof a, delete a
                n.op = self.symbol();
                n.a = self.node();
            }
            0x6A => {
                // j: a name
                let name = self.symbol();
                n.name = ident(&name);
                if v2 {
                    self.boolean();
                }
            }
            0x6B => n.a = self.node(), // k: default xml namespace
            // E4X (XML in the language itself), which no JavaScript engine of
            // today reads: kept apart, and turned into an error where it would run.
            0x6F => {
                let parts = self.count();
                let mut i = 0;
                while i < parts && !self.failed() {
                    let part = self.node();
                    n.list.push(part);
                    self.count();
                    i += 1;
                }
            }
            0x70 => {
                self.reference();
                n.a = self.node();
                self.node();
                self.node();
                self.symbol();
            }
            0x71 => {
                self.reference();
                n.a = self.node();
                self.node();
                self.node();
            }
            0x72 => {
                self.reference();
                n.a = self.node();
                n.b = self.node();
            }
            0x73 => {
                self.symbol();
                n.a = self.node();
            }
            _ => {
                let mut why = words("an unknown part '");
                why.push(marker);
                why.push(u16::from(b'\''));
                self.fail_units(why);
            }
        }
        self.depth -= 1;
        if self.failed() {
            None
        } else {
            Some(n)
        }
    }
}

// ---- writing JavaScript ------------------------------------------------------------

/// Text and, for each line break in it, the original line the next line belongs to.
#[derive(Default, Clone)]
struct Code {
    s: Vec<u16>,
    breaks: Vec<i32>,
}

trait Piece {
    fn put(self, c: &mut Code);
}
impl Piece for &str {
    fn put(self, c: &mut Code) {
        c.s.extend(self.encode_utf16());
    }
}
impl Piece for &Vec<u16> {
    fn put(self, c: &mut Code) {
        c.s.extend_from_slice(self);
    }
}
impl Piece for Vec<u16> {
    fn put(self, c: &mut Code) {
        c.s.extend(self);
    }
}
impl Piece for Code {
    fn put(self, c: &mut Code) {
        c.s.extend(self.s);
        c.breaks.extend(self.breaks);
    }
}
impl Piece for &Code {
    fn put(self, c: &mut Code) {
        c.s.extend_from_slice(&self.s);
        c.breaks.extend_from_slice(&self.breaks);
    }
}

macro_rules! code {
    ($($piece:expr),* $(,)?) => {{
        let mut made = Code::default();
        $( Piece::put($piece, &mut made); )*
        made
    }};
}

impl Code {
    fn add(&mut self, piece: impl Piece) {
        piece.put(self);
    }
    fn line(&mut self, origin: i32) {
        self.s.push(u16::from(b'\n'));
        self.breaks.push(origin);
    }
    fn starts_with(&self, ascii: &str) -> bool {
        self.s.len() >= ascii.len() && same(&self.s[..ascii.len()], ascii)
    }
}

/// Writes the tree as JavaScript. Where the C++ put two parts into one chain
/// of `+`, MSVC worked the chain out from its right end (a small program built
/// with the same compiler showed it), and writing a part can number a
/// temporary (`__wfo`, `__wfk`, `__wfe`): the parts are written here in that
/// order, the right one first, and put together in the order they read.
struct Writer {
    temporaries: i32,
}

fn deref(n: &P) -> Option<&Node> {
    n.as_deref()
}

impl Writer {
    fn script(&mut self, root: &Node) -> Code {
        if root.kind == b'M' && root.closure {
            let c = if root.locals.is_empty() { Code::default() } else { code!("var ", join(&root.locals, ", "), ";") };
            return code!(c, self.body(deref(&root.a)));
        }
        self.statement(Some(root))
    }

    fn primary_kind(n: Option<&Node>) -> bool {
        match n {
            None => false,
            Some(n) => match n.kind {
                b'j' | b'V' | b'X' | b'Q' | b'e' | b'A' => true,
                b'E' => !n.f1,
                _ => false,
            },
        }
    }
    fn primary(&mut self, n: Option<&Node>) -> Code {
        let e = self.expression(n);
        if Writer::primary_kind(n) {
            e
        } else {
            code!("(", e, ")")
        }
    }
    fn target(&mut self, n: Option<&Node>) -> Code {
        if let Some(node) = n {
            if matches!(node.kind, b'j' | b'V' | b'X' | b'Q') {
                return self.expression(n);
            }
        }
        code!("(", self.expression(n), ")")
    }
    fn side(&mut self, n: Option<&Node>, literal: &Vec<u16>) -> Code {
        if n.is_some() {
            return self.expression(n);
        }
        if literal.is_empty() {
            Code::default()
        } else {
            code!(literal)
        }
    }
    fn arguments(&mut self, list: Option<&Node>) -> Code {
        let mut c = Code::default();
        let Some(list) = list else { return c };
        if list.kind != b'R' {
            return self.expression(Some(list));
        }
        for (i, item) in list.list.iter().enumerate() {
            if i > 0 {
                c.add(", ");
            }
            if item.is_some() {
                let e = self.expression(deref(item));
                c.add(e);
            } else {
                c.add("undefined");
            }
        }
        c
    }
    /// x op= y: the operand of the operation the assignment carries.
    fn compound(&mut self, into: &Code, n: &Node) -> Code {
        let operation = deref(&n.b);
        let Some(op) = operation.filter(|o| o.kind == b'C' || o.kind == b'U') else {
            return code!("(", into, " = ", self.side(operation, &n.lit1), ")");
        };
        let mut value = if n.lit1.is_empty() { self.side(deref(&op.b), &op.lit2) } else { code!(&n.lit1) };
        if value.s.is_empty() {
            value = self.side(deref(&op.a), &op.lit1);
        }
        code!("(", into, " ", &op.op, "= ", value, ")")
    }

    fn function(&mut self, m: &Node) -> Code {
        let name = if m.name.is_empty() { Vec::new() } else { ident(&m.name) };
        let mut c = code!("function ", name, "(", join(&m.params, ", "), ") {");
        if !m.locals.is_empty() {
            c.add(code!(" var ", join(&m.locals, ", "), ";"));
        }
        let body = self.body(deref(&m.a));
        c.add(body);
        c.line(m.line);
        code!(c, "}")
    }

    fn expression(&mut self, n: Option<&Node>) -> Code {
        let Some(n) = n else { return code!("undefined") };
        match n.kind {
            b'j' | b'V' => code!(&n.name),
            b'e' => code!("this"),
            b'F' => {
                if n.lit1.is_empty() {
                    code!("undefined")
                } else {
                    code!(&n.lit1)
                }
            }
            b'A' => {
                let mut c = code!("[");
                match deref(&n.a) {
                    Some(a) if a.kind == b'R' => {
                        for (i, item) in a.list.iter().enumerate() {
                            if i > 0 {
                                c.add(", ");
                            }
                            if item.is_some() {
                                let e = self.expression(deref(item));
                                c.add(e);
                            }
                        }
                        if matches!(a.list.last(), Some(None)) {
                            c.add(",");
                        }
                    }
                    Some(a) => {
                        let e = self.expression(Some(a));
                        c.add(e);
                    }
                    None => {}
                }
                code!(c, "]")
            }
            b'R' => {
                if n.list.len() == 1 {
                    return self.expression(deref(&n.list[0]));
                }
                if n.list.is_empty() {
                    return code!("undefined");
                }
                let mut c = code!("(");
                for (i, item) in n.list.iter().enumerate() {
                    if i > 0 {
                        c.add(", ");
                    }
                    let e = self.expression(deref(item));
                    c.add(e);
                }
                code!(c, ")")
            }
            b'W' => {
                let mut c = code!("({");
                for (i, name) in n.names.iter().enumerate() {
                    if i > 0 {
                        c.add(", ");
                    }
                    c.add(string_literal(name));
                    c.add(": ");
                    let e = self.expression(n.list.get(i).and_then(deref));
                    c.add(e);
                }
                code!(c, "})")
            }
            b'X' => {
                let object = if n.a.is_some() { self.primary(deref(&n.a)) } else { code!("this") };
                if identifier_name(&n.name) {
                    return code!(object, ".", &n.name);
                }
                code!(object, "[", string_literal(&n.name), "]")
            }
            b'Q' => {
                let at = self.expression(deref(&n.b));
                let object = self.primary(deref(&n.a));
                code!(object, "[", at, "]")
            }
            b'E' => {
                let callee = deref(&n.a);
                if !n.f1 {
                    if let (Some(callee), Some(args)) = (callee, deref(&n.b)) {
                        if callee.kind == b'j' && same(&callee.name, "eval") && args.kind == b'R' && args.list.len() == 1 {
                            if let Some(only) = deref(&args.list[0]) {
                                if only.kind == b'F' && only.is_string && is_jsxbin(&only.raw) {
                                    // A compiled script inside: run as what it says, in the same place.
                                    let inner = decode(&only.raw);
                                    if inner.error.is_empty() {
                                        return code!("eval(", string_literal(&inner.code), ")");
                                    }
                                }
                            }
                        }
                    }
                }
                let args = self.arguments(deref(&n.b));
                let callee = self.primary(callee);
                if n.f1 {
                    return code!("(new ", callee, "(", args, "))");
                }
                code!(callee, "(", args, ")")
            }
            b'N' => match deref(&n.b) {
                Some(b) if b.kind == b'M' => code!("(", self.function(b), ")"),
                b => self.expression(b),
            },
            b'M' => code!("(", self.function(n), ")"),
            b'B' => {
                let into = self.target(deref(&n.a));
                if n.f1 {
                    return self.compound(&into, n);
                }
                code!("(", into, " = ", self.side(deref(&n.b), &n.lit1), ")")
            }
            b'S' => {
                if n.f1 {
                    return self.compound(&code!(&n.name), n);
                }
                code!("(", &n.name, " = ", self.side(deref(&n.b), &n.lit1), ")")
            }
            b'G' => code!("(", ident(&n.name), " = ", self.side(deref(&n.b), &n.lit1), ")"),
            b'C' | b'U' => {
                let left = self.side(deref(&n.a), &n.lit1);
                let right = self.side(deref(&n.b), &n.lit2);
                if left.s.is_empty() {
                    return right;
                }
                if right.s.is_empty() {
                    return left;
                }
                code!("(", left, " ", &n.op, " ", right, ")")
            }
            b'd' => {
                let c = self.expression(deref(&n.c));
                let b = self.expression(deref(&n.b));
                let a = self.expression(deref(&n.a));
                code!("(", a, " ? ", b, " : ", c, ")")
            }
            b'h' | b'i' => {
                let word = n.op.first().is_some_and(|&c| is_letter(c));
                let a = self.expression(deref(&n.a));
                code!("(", &n.op, if word { " " } else { "" }, "(", a, "))")
            }
            b'k' => self.expression(deref(&n.a)),
            b'P' => {
                let op = if n.n1 == 1.0 { "++" } else { "--" };
                let into = self.target(deref(&n.a));
                if n.f1 {
                    code!("(", into, op, ")")
                } else {
                    code!("(", op, into, ")")
                }
            }
            b'T' => {
                let op = if n.n1 == 1.0 { "++" } else { "--" };
                if n.f1 {
                    code!("(", &n.name, op, ")")
                } else {
                    code!("(", op, &n.name, ")")
                }
            }
            b'Y' => code!("(new RegExp(", string_literal(&n.name), ", ", string_literal(&n.op), "))"),
            b'o' | b'p' | b'q' | b'r' | b's' => code!("__wfNoE4X()"),
            _ => {
                // A statement where a value was asked for: run it, as a function.
                let mut wrapped = code!("(function () {", self.statement(Some(n)));
                wrapped.line(n.line);
                code!(wrapped, "})()")
            }
        }
    }

    /// The statements of a body, each on a line of its own.
    fn body(&mut self, n: Option<&Node>) -> Code {
        let Some(n) = n else { return Code::default() };
        if n.kind == b'b' && n.labels.is_empty() {
            let mut c = Code::default();
            if n.a.is_some() {
                let s = self.statement(deref(&n.a));
                c.add(s);
            }
            for s in &n.list {
                let s = self.statement(deref(s));
                c.add(s);
            }
            return c;
        }
        self.statement(Some(n))
    }

    fn block(&mut self, b: Option<&Node>, line: i32) -> Code {
        let mut inner = code!("{", self.body(b));
        inner.line(line);
        code!(inner, "}")
    }

    fn statement(&mut self, n: Option<&Node>) -> Code {
        let Some(n) = n else { return Code::default() };
        let mut c = Code::default();
        c.line(n.line);
        let mut labels = Vec::new();
        for label in &n.labels {
            labels.extend(ident(label));
            labels.extend(words(": "));
        }
        match n.kind {
            b'b' => {
                c.add(&labels);
                let mut inner = code!("{");
                if n.a.is_some() {
                    let s = self.statement(deref(&n.a));
                    inner.add(s);
                }
                for s in &n.list {
                    let s = self.statement(deref(s));
                    inner.add(s);
                }
                inner.line(n.line);
                code!(c, inner, "}")
            }
            b'J' => {
                let mut e = self.expression(deref(&n.b));
                if e.starts_with("{") || e.starts_with("function") {
                    e = code!("(", e, ")");
                }
                code!(c, &labels, e, ";")
            }
            b'O' => {
                let then = self.block(deref(&n.a), n.line);
                let test = self.expression(deref(&n.b));
                c.add(code!(&labels, "if (", test, ") ", then));
                if n.c.is_some() {
                    let otherwise = self.block(deref(&n.c), n.line);
                    c.add(code!(" else ", otherwise));
                }
                c
            }
            b'K' => {
                let block = self.block(deref(&n.a), n.line);
                let d = if n.d.is_some() { self.expression(deref(&n.d)) } else { Code::default() };
                let cc = if n.c.is_some() { self.expression(deref(&n.c)) } else { Code::default() };
                let b = if n.b.is_some() { self.expression(deref(&n.b)) } else { Code::default() };
                code!(c, &labels, "for (", b, "; ", cc, "; ", d, ") ", block)
            }
            b'a' => {
                let v = self.target(deref(&n.b));
                let block = self.block(deref(&n.a), n.line);
                let limit = self.expression(deref(&n.c));
                code!(
                    c,
                    &labels,
                    "for (",
                    &v,
                    " = ",
                    number_text(n.n1),
                    "; ",
                    &v,
                    " ",
                    &n.op,
                    " ",
                    limit,
                    "; ",
                    &v,
                    " += ",
                    number_text(n.n2),
                    ") ",
                    block
                )
            }
            b'L' => {
                if !n.f1 {
                    let block = self.block(deref(&n.a), n.line);
                    let object = self.expression(deref(&n.c));
                    let target = self.target(deref(&n.b));
                    return code!(c, &labels, "for (", target, " in ", object, ") ", block);
                }
                // for each (x in o): the values, not the names.
                self.temporaries += 1;
                let object = words(&format!("__wfo{}", self.temporaries));
                let key = words(&format!("__wfk{}", self.temporaries));
                let body = self.body(deref(&n.a));
                let target = self.target(deref(&n.b));
                let mut inner = code!("{", target, " = ", &object, "[", &key, "];", body);
                inner.line(n.line);
                let over = self.expression(deref(&n.c));
                code!(c, "var ", &object, " = ", over, "; ", &labels, "for (var ", &key, " in ", &object, ") ", inner, "}")
            }
            b'I' => {
                let test = self.expression(deref(&n.b));
                let block = self.block(deref(&n.a), n.line);
                code!(c, &labels, "do ", block, " while (", test, ");")
            }
            b'l' => {
                let block = self.block(deref(&n.a), n.line);
                let test = if n.b.is_some() { self.expression(deref(&n.b)) } else { code!("true") };
                code!(c, &labels, "while (", test, ") ", block)
            }
            b'm' => {
                let block = self.block(deref(&n.a), n.line);
                let object = self.expression(deref(&n.b));
                code!(c, &labels, "with (", object, ") ", block)
            }
            b'c' => {
                let on = self.expression(deref(&n.b));
                c.add(code!(&labels, "switch (", on, ") {"));
                for (i, cases) in n.list.iter().enumerate() {
                    let cases = deref(cases);
                    let mut heads = Code::default();
                    match cases {
                        Some(cases) if cases.kind == b'R' && !cases.list.is_empty() => {
                            for value in &cases.list {
                                heads.line(n.line);
                                let e = self.expression(deref(value));
                                heads.add(code!("case ", e, ":"));
                            }
                        }
                        Some(cases) if cases.kind != b'R' => {
                            heads.line(n.line);
                            let e = self.expression(Some(cases));
                            heads.add(code!("case ", e, ":"));
                        }
                        _ => {
                            heads.line(n.line);
                            heads.add("default:");
                        }
                    }
                    c.add(heads);
                    if i < n.list2.len() {
                        let body = self.body(deref(&n.list2[i]));
                        c.add(body);
                    }
                }
                c.line(n.line);
                code!(c, "}")
            }
            b'D' => {
                let name = if n.name.is_empty() { Vec::new() } else { [&words(" ")[..], &ident(&n.name)[..]].concat() };
                code!(c, &labels, if n.f1 { "break" } else { "continue" }, name, ";")
            }
            b'Z' => {
                let value = if n.b.is_some() { code!(" ", self.expression(deref(&n.b))) } else { Code::default() };
                code!(c, &labels, "return", value, ";")
            }
            b'f' => {
                let thrown = self.expression(deref(&n.b));
                code!(c, &labels, "throw ", thrown, ";")
            }
            b'g' => {
                let tried = self.block(deref(&n.a), n.line);
                c.add(code!(&labels, "try ", tried));
                let catches = n.names.len();
                let filtered = n.list.iter().any(Option::is_some);
                if catches == 1 && !filtered {
                    let caught = self.block(n.list2.first().and_then(deref), n.line);
                    c.add(code!(" catch (", &n.names[0], ") ", caught));
                } else if catches > 0 {
                    // catch (e if ...): one catch, the first whose test passes.
                    self.temporaries += 1;
                    let thrown = words(&format!("__wfe{}", self.temporaries));
                    let mut inner = code!("{");
                    for i in 0..catches {
                        inner.add(code!(" var ", &n.names[i], " = ", &thrown, ";"));
                        let caught = self.block(n.list2.get(i).and_then(deref), n.line);
                        let test = if n.list[i].is_some() { self.expression(deref(&n.list[i])) } else { code!("true") };
                        inner.add(code!(if i > 0 { " else " } else { " " }, "if (", test, ") ", caught));
                    }
                    inner.add(code!(" else throw ", &thrown, ";"));
                    inner.line(n.line);
                    c.add(code!(" catch (", &thrown, ") ", inner, "}"));
                }
                if n.b.is_some() || catches == 0 {
                    let finally = self.block(deref(&n.b), n.line);
                    c.add(code!(" finally ", finally));
                }
                c
            }
            b'H' => code!(c, &labels, "debugger;"),
            b'M' => {
                if n.closure {
                    let body = self.body(deref(&n.a));
                    return code!(c, &labels, body);
                }
                if n.name.is_empty() {
                    let f = self.function(n);
                    return code!(c, &labels, "(", f, ");");
                }
                let f = self.function(n);
                code!(c, &labels, f)
            }
            b'N' => {
                let e = self.expression(Some(n));
                code!(c, &labels, "(", e, ");")
            }
            _ => {
                let e = self.expression(Some(n));
                code!(c, &labels, e, ";")
            }
        }
    }
}

/// A compiled script read back: the JavaScript, for each of its lines the
/// original line it comes from (0: none), or why it could not be read.
#[derive(Debug, Default)]
pub struct Script {
    pub code: Vec<u16>,
    pub lines: Vec<i32>,
    pub error: Vec<u16>,
}

/// Whether `text` is a compiled script (spaces and a byte-order mark before it allowed).
pub fn is_jsxbin(text: &[u16]) -> bool {
    let start = text.iter().position(|&u| !(is_space(u) || u == 0xFEFF)).unwrap_or(text.len());
    let rest = &text[start..];
    rest.len() >= 8 && same(&rest[..8], "@JSXBIN@")
}

/// Room for the deepest script the reader lets through: reading and writing
/// go a few calls deeper for each of up to MAX_DEPTH levels of nesting.
const STACK: usize = 64 << 20;

pub fn decode(text: &[u16]) -> Script {
    // On a thread of its own with room for any nesting the reader lets
    // through -- and a compiled script inside one on a thread of its own
    // again -- no script, however it nests, runs out the stack of the thread
    // that asked (the C++ ran on the caller's, and nested evals added up).
    let read = std::thread::scope(|s| {
        std::thread::Builder::new()
            .stack_size(STACK)
            .spawn_scoped(s, || decode_here(text))
            .ok()
            .and_then(|reading| reading.join().ok())
    });
    read.unwrap_or_else(|| decode_here(text))
}

fn decode_here(text: &[u16]) -> Script {
    let mut reader = Reader::new(text);
    if !reader.signature() {
        return Script { error: reader.error, ..Script::default() };
    }
    let root = reader.program();
    if reader.failed() {
        return Script { error: reader.error, ..Script::default() };
    }
    let Some(root) = root else { return Script::default() };
    let mut writer = Writer { temporaries: 0 };
    let code = writer.script(&root);
    // The first line: before any statement's own.
    let mut last = code.breaks.iter().copied().find(|&b| b > 0).unwrap_or(0);
    let mut lines = vec![last];
    for &b in &code.breaks {
        if b > 0 {
            last = b;
        }
        lines.push(last);
    }
    Script { code: code.s, lines, error: Vec::new() }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(s: &str) -> Vec<u16> {
        s.encode_utf16().collect()
    }

    #[test]
    fn numbers_as_qt_writes_them() {
        assert_eq!(g17(0.1), "0.10000000000000001");
        assert_eq!(g17(1.5), "1.5");
        assert_eq!(g17(1e20), "1e+20");
        assert_eq!(g17(1e-5), "1.0000000000000001e-05");
        assert_eq!(g17(0.0001), "0.0001");
        assert_eq!(g17(1e16), "10000000000000000");
        assert_eq!(g17(1e17), "1e+17");
        assert_eq!(g17(5e-324), "4.9406564584124654e-324");
        assert_eq!(g17(1e15 + 0.5), "1000000000000000.5");
        assert_eq!(String::from_utf16_lossy(&number_text(-2.0)), "(-2)");
        assert_eq!(String::from_utf16_lossy(&number_text(-0.0)), "(-0)");
    }

    #[test]
    fn a_broken_script_says_where() {
        let read = decode(&text("@JSXBIN@ES@2.0@MyBbyBn0AB"));
        assert!(!read.error.is_empty());
        assert!(decode(&text("not one")).error.starts_with(&text("not a compiled script")));
        assert!(is_jsxbin(&text("  \u{feff}@JSXBIN@ES@2.0@")));
    }

    fn byte(out: &mut String, b: u32) {
        if b < 26 {
            out.push(char::from(b'A' + b as u8));
            return;
        }
        out.push(char::from(0x67 + (b >> 5) as u8));
        let low = (b & 31) as u8;
        out.push(char::from(if low < 26 { b'A' + low } else { low + 0x47 }));
    }
    fn number(out: &mut String, v: u32) {
        if v < 256 {
            byte(out, v);
            return;
        }
        out.push('4');
        for i in 0..4 {
            byte(out, (v >> (8 * i)) & 0xff);
        }
    }
    fn string(out: &mut String, s: &str) {
        let units: Vec<u16> = s.encode_utf16().collect();
        number(out, units.len() as u32);
        for u in units {
            number(out, u32::from(u));
        }
    }
    /// eval() of a compiled script, as a compiled script.
    fn eval_of(inner: &str) -> String {
        let mut s = String::from("@JSXBIN@ES@2.0@Ejz");
        string(&mut s, "eval");
        s.push_str("BfRBFe");
        string(&mut s, inner);
        s.push_str("ff");
        s
    }

    #[test]
    fn the_deepest_scripts_are_no_crash() {
        // Nested as deeply as the reader lets through, in the ways that cost
        // the writer most calls a level; and compiled scripts inside
        // compiled scripts, each as deep.
        let depth = MAX_DEPTH as usize;
        let arrays = format!("@JSXBIN@ES@2.0@{}n", "A".repeat(depth));
        let ifs = format!("@JSXBIN@ES@2.0@{}n{}", "OB".repeat(depth), "Ann".repeat(depth));
        let statements = format!("@JSXBIN@ES@2.0@{}n", "JBnA".repeat(depth));
        for script in [&arrays, &ifs, &statements] {
            let read = decode(&text(script));
            assert!(read.error.is_empty(), "{}", String::from_utf16_lossy(&read.error));
        }
        let mut nested = arrays.clone();
        for _ in 0..5 {
            nested = eval_of(&nested);
        }
        let read = decode(&text(&nested));
        assert!(read.error.is_empty());
        assert!(read.code.starts_with(&text("\neval(\"")));
        let too_deep = format!("@JSXBIN@ES@2.0@{}n", "A".repeat(depth + 1));
        assert!(decode(&text(&too_deep)).error.starts_with(&text("nested too deeply")));
    }

    #[test]
    fn a_long_run_of_zeros_is_no_crash() {
        let mut s = String::from("@JSXBIN@ES@2.0@");
        for _ in 0..200_000 {
            s.push_str("0z0");
        }
        let _ = decode(&text(&s));
    }
}
