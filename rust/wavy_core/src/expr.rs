//! Expressions, the front half: the text people type on a property, read into
//! the tree the evaluator walks.
//!
//! Moved from expressions.cpp (`lex`, `Parser`, `compileExpression`) term for
//! term, over UTF-16 as the C++ read it and with QChar's own sense of letters
//! and digits (`qchar.rs`), so every tree and every message -- its words and
//! its position -- comes out as it did; `--precision-self-test` keeps the C++
//! it replaced and holds this to it. Two things are new, on purpose:
//!
//! - A limit on how deeply an expression may nest. The C++ went on until the
//!   stack ran out, and a long enough run of brackets closed Wavy-Flo; now it
//!   is told why.
//! - A message quotes what was typed as it was typed. The C++ put the position
//!   in with a second `arg()`, which took a "%1" inside a quoted string for its
//!   own, and the position went there instead.
//!
//! The tree is flat, as the C++ held it: nodes by number, a node's text one of
//! the `word`s (an operator, one of the program's own names) or a piece of
//! `Program::text`, its kids a piece of `Program::kids`.

use crate::qchar::{is_digit, is_letter, is_letter_or_number, is_space};

/// What a node does (expressions.cpp `Op`, same numbers).
pub const OP_NUM: u8 = 0;
pub const OP_STR: u8 = 1;
pub const OP_LOCAL: u8 = 2;
pub const OP_GLOBAL: u8 = 3;
pub const OP_MEMBER: u8 = 4;
pub const OP_INDEX: u8 = 5;
pub const OP_CALL: u8 = 6;
pub const OP_UNARY: u8 = 7;
pub const OP_BINARY: u8 = 8;
pub const OP_LOGICAL: u8 = 9;
pub const OP_TERNARY: u8 = 10;
pub const OP_ARRAY: u8 = 11;
pub const OP_ASSIGN: u8 = 12;
pub const OP_DECLARE: u8 = 13;
pub const OP_IF: u8 = 14;
pub const OP_BLOCK: u8 = 15;
// Past the C++: loops, functions and switch, as JavaScript writes them.
pub const OP_WHILE: u8 = 16;
pub const OP_DO: u8 = 17;
pub const OP_FOR: u8 = 18;
pub const OP_BREAK: u8 = 19;
pub const OP_CONTINUE: u8 = 20;
pub const OP_RETURN: u8 = 21;
pub const OP_FUNCTION: u8 = 22;
pub const OP_USER_FN: u8 = 23;
pub const OP_SWITCH: u8 = 24;
pub const OP_CASE: u8 = 25;
/// One part of a variable's array set: `p[1] = 5`, `p[0] += 2`.
pub const OP_SET_PART: u8 = 26;

/// Variables an expression may have (expressions.cpp `kLocals`).
pub const LOCALS: i32 = 256;
/// How deeply statements, operators and brackets may nest: a bracket counts
/// two. Far past what anyone writes; far short of the stack.
pub const DEPTH: i32 = 1000;

/// The punctuation, a longer one before any it begins with (expressions.cpp `lex`).
pub const PUNCTS: [&str; 32] = [
    "===", "!==", "<=", ">=", "==", "!=", "&&", "||", "+=", "-=", "*=", "/=", "(", ")", "[", "]", "{", "}", ",",
    ";", ".", "?", ":", "+", "-", "*", "/", "%", "!", "<", ">", "=",
];

/// The names a program may use without defining them, with the numbers the
/// evaluator knows them by (expressions.cpp `G`). The self-test holds the two
/// lists to each other.
pub const GLOBALS: [(&str, i32); 95] = [
    ("time", 0), ("value", 1), ("index", 2), ("inPoint", 3), ("outPoint", 4), ("thisLayer", 5), ("thisComp", 6),
    ("thisProperty", 7), ("Math", 8), ("transform", 9), ("position", 10), ("scale", 11), ("rotation", 12),
    ("opacity", 13), ("anchorPoint", 14), ("xRotation", 15), ("yRotation", 16), ("zRotation", 12), ("true", 17),
    ("false", 18), ("undefined", 19), ("marker", 20), ("numKeys", 21), ("textIndex", 22), ("textTotal", 23),
    ("selectorValue", 24), ("wiggle", 25), ("random", 26), ("gaussRandom", 27), ("noise", 28), ("linear", 29),
    ("ease", 30), ("easeIn", 31), ("easeOut", 32), ("clamp", 33), ("loopOut", 34), ("loopIn", 35),
    ("valueAtTime", 36), ("degreesToRadians", 37), ("radiansToDegrees", 38), ("timeToFrames", 39),
    ("framesToTime", 40), ("length", 41), ("add", 42), ("sub", 43), ("mul", 44), ("div", 45), ("seedRandom", 46),
    ("effect", 47), ("String", 48), ("Number", 49), ("parseInt", 50), ("parseFloat", 51), ("timeToTimecode", 52),
    ("posterizeTime", 53), ("velocityAtTime", 54), ("speedAtTime", 55), ("normalize", 56), ("dot", 57), ("cross", 58),
    ("hslToRgb", 59), ("rgbToHsl", 60), ("key", 61), ("nearestKey", 62), ("mask", 63), ("content", 64), ("reach", 65),
    ("footage", 66), ("lookAt", 67), ("temporalWiggle", 68), ("abs", 69), ("floor", 70), ("ceil", 71), ("round", 72),
    ("sqrt", 73), ("pow", 74), ("min", 75), ("max", 76), ("sin", 77), ("cos", 78), ("tan", 79), ("asin", 80),
    ("acos", 81), ("atan", 82), ("atan2", 83), ("exp", 84), ("log", 85), ("sign", 86), ("trunc", 87), ("hypot", 88), ("smooth", 89),
    // After Effects' own that the Qt program has not.
    ("hexToRgb", 90), ("loopInDuration", 91), ("loopOutDuration", 92), ("orientation", 93),
];
const G_RANDOM: i32 = 26;
const G_GAUSS_RANDOM: i32 = 27;

/// The words a node's text may be: the punctuation, then the program's own names.
pub fn word(index: usize) -> Option<&'static str> {
    match index.checked_sub(PUNCTS.len()) {
        None => Some(PUNCTS[index]),
        Some(global) => GLOBALS.get(global).map(|&(name, _)| name),
    }
}

/// One node of the tree (expressions.cpp `Node`), laid out for C++ as
/// wavy_core.h's `WavyExpressionNode`.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Node {
    pub num: f64,
    pub slot: i32,
    pub a: i32,
    pub b: i32,
    pub c: i32,
    pub pos: i32,
    /// Its text when that is one of the `word`s: the word's place; -1 when not.
    pub word: i32,
    /// Otherwise where its text is in `Program::text`.
    pub text: u32,
    pub text_length: u32,
    /// Where its kids are in `Program::kids`.
    pub kids: u32,
    pub kid_count: u32,
    pub op: u8,
    pub reserved: [u8; 7],
}

impl Node {
    fn new(op: u8) -> Self {
        Node {
            num: 0.0,
            slot: -1,
            a: -1,
            b: -1,
            c: -1,
            pos: 0,
            word: -1,
            text: 0,
            text_length: 0,
            kids: 0,
            kid_count: 0,
            op,
            reserved: [0; 7],
        }
    }
}

/// A program read from text (expressions.cpp `ExpressionProgram`, its source aside).
#[derive(Clone, Debug, Default)]
pub struct Program {
    pub nodes: Vec<Node>,
    /// The texts that are not words, one after another: UTF-16.
    pub text: Vec<u16>,
    pub kids: Vec<i32>,
    pub statements: Vec<i32>,
    pub locals: i32,
    pub uses_random: bool,
    /// The functions it declares, by the place their names first stand.
    pub functions: Vec<UserFunction>,
}

/// A function the expression declares: `function name(a, b) { ... }`.
#[derive(Clone, Debug, Default)]
pub struct UserFunction {
    pub name: Vec<u16>,
    /// Its parameters' slots, in order.
    pub params: Vec<i32>,
    /// Its body, a block; -1 until it is read.
    pub body: i32,
    /// The slots of its own variables, its parameters first: set aside while
    /// it runs, so it may call itself.
    pub slots: std::ops::Range<i32>,
}

/// Names of the program's own that an expression may still use for a
/// variable of its own, as expressions written before them did.
const SOFT: [&str; 2] = ["smooth", "orientation"];

impl Program {
    /// A node's text, as the C++ node held it.
    pub fn text_of(&self, node: &Node) -> Vec<u16> {
        match usize::try_from(node.word).ok().and_then(word) {
            Some(w) => w.encode_utf16().collect(),
            None => self.text[node.text as usize..(node.text + node.text_length) as usize].to_vec(),
        }
    }
    /// A node's kids.
    pub fn kids_of(&self, node: &Node) -> &[i32] {
        &self.kids[node.kids as usize..(node.kids + node.kid_count) as usize]
    }
}

// ---- text ------------------------------------------------------------------------

fn is(unit: u16, c: u8) -> bool {
    unit == u16::from(c)
}

/// Whether `units` are `ascii`'s letters.
fn same(units: &[u16], ascii: &str) -> bool {
    units.len() == ascii.len() && ascii.bytes().zip(units).all(|(b, &u)| u == u16::from(b))
}

/// Text for a message: its words, then the parts that came from the program.
struct Message(Vec<u16>);
impl Message {
    fn new() -> Self {
        Message(Vec::new())
    }
    fn s(mut self, words: &str) -> Self {
        self.0.extend(words.encode_utf16());
        self
    }
    fn u(mut self, units: &[u16]) -> Self {
        self.0.extend_from_slice(units);
        self
    }
    fn n(self, number: i64) -> Self {
        self.s(&number.to_string())
    }
}

// The punctuation as UTF-16, for messages.
static PUNCT_UNITS: [([u16; 3], usize); 32] = {
    let mut out = [([0u16; 3], 0usize); 32];
    let mut p = 0;
    while p < 32 {
        let bytes = PUNCTS[p].as_bytes();
        let mut i = 0;
        while i < bytes.len() {
            out[p].0[i] = bytes[i] as u16;
            i += 1;
        }
        out[p].1 = bytes.len();
        p += 1;
    }
    out
};
fn punct_units(punct: u8) -> &'static [u16] {
    let (units, length) = &PUNCT_UNITS[usize::from(punct)];
    &units[..*length]
}

/// QString::toDouble, which reads in the C locale, for what the lexer takes as
/// a number: digits (of any script), points, and an exponent. No number when
/// it is out of a double's range either way.
fn to_double(units: &[u16]) -> Option<f64> {
    let mut stack = [0u8; 64];
    let mut heap = Vec::new();
    let bytes: &mut [u8] = if units.len() <= stack.len() {
        &mut stack[..units.len()]
    } else {
        heap.resize(units.len(), 0);
        &mut heap
    };
    for (byte, &unit) in bytes.iter_mut().zip(units) {
        *byte = u8::try_from(unit).ok().filter(u8::is_ascii)?; // the C locale's digits are ASCII
    }
    let text = std::str::from_utf8(bytes).ok()?;
    let value: f64 = text.parse().ok()?;
    if value.is_infinite() {
        return None;
    }
    // Rounded to nothing though a digit before the exponent is not 0: too small.
    if value == 0.0 && text.bytes().take_while(|&b| b != b'e' && b != b'E').any(|b| (b'1'..=b'9').contains(&b)) {
        return None;
    }
    Some(value)
}

// ---- tokens ----------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Debug)]
enum Kind {
    End,
    Num,
    Str,
    Id,
    Punct,
}

#[derive(Clone, Copy, Debug)]
struct Token {
    kind: Kind,
    /// Punct: its place in PUNCTS.
    punct: u8,
    pos: i32,
    /// Id: where it is in the source. Str: where its text is in the program's text.
    start: u32,
    length: u32,
    num: f64,
}

impl Token {
    fn at(kind: Kind, pos: usize) -> Self {
        Token { kind, punct: 0, pos: pos as i32, start: 0, length: 0, num: 0.0 }
    }
}

/// The tokens of `src`; what its strings say goes into `strings`.
fn lex(src: &[u16], strings: &mut Vec<u16>) -> Result<Vec<Token>, Vec<u16>> {
    let mut out = Vec::with_capacity(src.len() / 2 + 1);
    let n = src.len();
    let mut i = 0usize;
    while i < n {
        let c = src[i];
        if is_space(c) {
            i += 1;
            continue;
        }
        if is(c, b'/') && i + 1 < n && is(src[i + 1], b'/') {
            while i < n && !is(src[i], b'\n') {
                i += 1;
            }
            continue;
        }
        if is(c, b'/') && i + 1 < n && is(src[i + 1], b'*') {
            match (i + 2..n.saturating_sub(1)).find(|&k| is(src[k], b'*') && is(src[k + 1], b'/')) {
                Some(close) => {
                    i = close + 2;
                    continue;
                }
                None => {
                    return Err(Message::new().s("a comment opened at ").n(i as i64 + 1).s(" is never closed").0)
                }
            }
        }
        if is_digit(c) || (is(c, b'.') && i + 1 < n && is_digit(src[i + 1])) {
            let mut j = i;
            while j < n && (is_digit(src[j]) || is(src[j], b'.')) {
                j += 1;
            }
            if j < n && (is(src[j], b'e') || is(src[j], b'E')) {
                let mut k = j + 1;
                if k < n && (is(src[k], b'+') || is(src[k], b'-')) {
                    k += 1;
                }
                if k < n && is_digit(src[k]) {
                    j = k;
                    while j < n && is_digit(src[j]) {
                        j += 1;
                    }
                }
            }
            let text = &src[i..j];
            let Some(num) = to_double(text) else {
                return Err(Message::new().s("\"").u(text).s("\" is not a number").0);
            };
            out.push(Token { num, ..Token::at(Kind::Num, i) });
            i = j;
            continue;
        }
        if is_letter(c) || is(c, b'_') || is(c, b'$') {
            let mut j = i;
            while j < n && (is_letter_or_number(src[j]) || is(src[j], b'_') || is(src[j], b'$')) {
                j += 1;
            }
            out.push(Token { start: i as u32, length: (j - i) as u32, ..Token::at(Kind::Id, i) });
            i = j;
            continue;
        }
        if is(c, b'"') || is(c, b'\'') {
            let start = strings.len();
            let mut j = i + 1;
            while j < n && src[j] != c {
                if is(src[j], b'\\') && j + 1 < n {
                    // As JavaScript reads them: a new line, a tab, a character
                    // by its number; any other character stands for itself. \r
                    // is a new line too, as After Effects writes one into
                    // Source Text.
                    let e = src[j + 1];
                    if is(e, b'n') || is(e, b'r') {
                        strings.push(u16::from(b'\n'));
                    } else if is(e, b't') {
                        strings.push(u16::from(b'\t'));
                    } else if is(e, b'u') && j + 5 < n {
                        let code = String::from_utf16(&src[j + 2..j + 6])
                            .ok()
                            .filter(|h| h.bytes().all(|b| b.is_ascii_hexdigit()))
                            .and_then(|h| u16::from_str_radix(&h, 16).ok());
                        if let Some(code) = code {
                            strings.push(code);
                            j += 6;
                            continue;
                        }
                        strings.push(e);
                    } else {
                        strings.push(e);
                    }
                    j += 2;
                    continue;
                }
                strings.push(src[j]);
                j += 1;
            }
            if j >= n {
                return Err(Message::new().s("the text starting at ").n(i as i64 + 1).s(" is never closed").0);
            }
            out.push(Token { start: start as u32, length: (strings.len() - start) as u32, ..Token::at(Kind::Str, i) });
            i = j + 1;
            continue;
        }
        let rest = &src[i..];
        match PUNCTS.iter().position(|p| p.len() <= rest.len() && same(&rest[..p.len()], p)) {
            Some(p) => {
                out.push(Token { punct: p as u8, ..Token::at(Kind::Punct, i) });
                i += PUNCTS[p].len();
            }
            None => {
                return Err(Message::new().s("\"").u(&[c]).s("\" at ").n(i as i64 + 1).s(" is not understood").0)
            }
        }
    }
    out.push(Token::at(Kind::End, n));
    Ok(out)
}

// ---- what it may read --------------------------------------------------------------

/// Which other layers an expression may turn to by itself, read off its words
/// without running it. (Those the layer names -- its parent, a Layer control's
/// -- are the layer's to tell.)
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Asks {
    /// The layers of these names: `thisComp.layer("Comet")`.
    pub named: Vec<Vec<u16>>,
    /// The camera the Main is seen through.
    pub camera: bool,
    /// Any there is: one its words do not tell, a number or a name worked out.
    pub any: bool,
}

pub fn asks(src: &[u16]) -> Asks {
    let (mut asks, mut strings) = (Asks::default(), Vec::new());
    // (One that cannot be read is never run.)
    let Ok(tokens) = lex(src, &mut strings) else { return asks };
    let part = |of: &[u16], t: &Token| of[t.start as usize..(t.start + t.length) as usize].to_vec();
    let is_punct = |t: Option<&Token>, p: &str| t.is_some_and(|t| matches!(t.kind, Kind::Punct) && PUNCTS[usize::from(t.punct)] == p);
    for (k, t) in tokens.iter().enumerate().filter(|(_, t)| matches!(t.kind, Kind::Id)) {
        let word = part(src, t);
        asks.camera |= same(&word, "activeCamera");
        if !same(&word, "layer") {
            continue;
        }
        match tokens.get(k + 2) {
            Some(name) if matches!(name.kind, Kind::Str) && is_punct(tokens.get(k + 1), "(") && is_punct(tokens.get(k + 3), ")") => asks.named.push(part(&strings, name)),
            _ => asks.any = true,
        }
    }
    asks
}

// ---- parsing -----------------------------------------------------------------------

fn global(name: &[u16]) -> Option<usize> {
    GLOBALS.iter().position(|&(g, _)| same(name, g))
}

struct Parser<'a> {
    src: &'a [u16],
    tokens: Vec<Token>,
    at: usize,
    program: Program,
    /// Each variable's name, where it is in the source; its slot is its place here.
    locals: Vec<(u32, u32)>,
    error: Vec<u16>,
    depth: i32,
    /// The kids of the nodes being read: a node's above its parent's.
    scratch: Vec<i32>,
    /// Where the function being read has its own variables in `locals`: 0
    /// outside every function.
    scope_floor: usize,
    /// How many loops and switches the statement being read is inside, for
    /// break and continue.
    loops: i32,
    switches: i32,
}

impl<'a> Parser<'a> {
    fn peek_at(&self, ahead: usize) -> Token {
        self.tokens[(self.at + ahead).min(self.tokens.len() - 1)]
    }
    fn peek(&self) -> Token {
        self.peek_at(0)
    }
    fn is_punct_at(&self, p: &str, ahead: usize) -> bool {
        let t = self.peek_at(ahead);
        t.kind == Kind::Punct && PUNCTS[usize::from(t.punct)] == p
    }
    fn is_punct(&self, p: &str) -> bool {
        self.is_punct_at(p, 0)
    }
    fn name(&self, t: &Token) -> &'a [u16] {
        &self.src[t.start as usize..(t.start + t.length) as usize]
    }
    fn is_word(&self, w: &str) -> bool {
        let t = self.peek();
        t.kind == Kind::Id && same(self.name(&t), w)
    }
    /// A token's text as the C++ token held it: none for a number.
    fn token_text(&self, t: &Token) -> &[u16] {
        match t.kind {
            Kind::Id => self.name(t),
            Kind::Str => &self.program.text[t.start as usize..(t.start + t.length) as usize],
            Kind::Punct => punct_units(t.punct),
            Kind::Num | Kind::End => &[],
        }
    }
    fn accept(&mut self, p: &str) -> bool {
        if self.is_punct(p) {
            self.at += 1;
            true
        } else {
            false
        }
    }
    fn fail(&mut self, why: Message) -> i32 {
        if self.error.is_empty() {
            let at = i64::from(self.peek().pos) + 1;
            self.error = why.s(" (at ").n(at).s(")").0;
        }
        -1
    }
    fn expect(&mut self, p: &str) -> bool {
        if self.accept(p) {
            return true;
        }
        let t = self.peek();
        let why = if t.kind == Kind::End {
            Message::new().s("\"").s(p).s("\" was expected before the end")
        } else {
            Message::new().s("\"").s(p).s("\" was expected instead of \"").u(self.token_text(&t)).s("\"")
        };
        self.fail(why);
        false
    }
    fn add(&mut self, node: Node) -> i32 {
        self.program.nodes.push(node);
        self.program.nodes.len() as i32 - 1
    }
    /// Gives `node` the kids read since `mark`.
    fn keep_kids(&mut self, node: &mut Node, mark: usize) {
        node.kids = self.program.kids.len() as u32;
        node.kid_count = (self.scratch.len() - mark) as u32;
        self.program.kids.extend_from_slice(&self.scratch[mark..]);
        self.scratch.truncate(mark);
    }
    fn local(&mut self, name: &Token, create: bool) -> i32 {
        let src = self.src;
        let wanted = self.name(name);
        let named = |&(start, length): &(u32, u32)| length > 0 && &src[start as usize..(start + length) as usize] == wanted;
        // The function's own first, then the expression's.
        if let Some(k) = self.locals[self.scope_floor..].iter().position(named) {
            return (self.scope_floor + k) as i32;
        }
        if let Some(k) = self.locals[..self.scope_floor].iter().position(named) {
            return k as i32;
        }
        if !create {
            return -1;
        }
        self.new_local(name)
    }
    /// A variable declared: the function's own, even where the expression has
    /// one of the name.
    fn declare(&mut self, name: &Token) -> i32 {
        let src = self.src;
        let wanted = self.name(name);
        let named = |&(start, length): &(u32, u32)| length > 0 && &src[start as usize..(start + length) as usize] == wanted;
        if let Some(k) = self.locals[self.scope_floor..].iter().position(named) {
            return (self.scope_floor + k) as i32;
        }
        self.new_local(name)
    }
    fn new_local(&mut self, name: &Token) -> i32 {
        if self.program.locals >= LOCALS {
            return self.fail(Message::new().s("more variables than an expression may have"));
        }
        self.locals.push((name.start, name.length));
        self.program.locals += 1;
        self.program.locals - 1
    }
    /// The functions the expression declares, by name, before anything is
    /// read: one may be called above where it is written, as in JavaScript.
    fn hoist(&mut self) {
        for k in 0..self.tokens.len().saturating_sub(1) {
            let (word, name) = (self.tokens[k], self.tokens[k + 1]);
            if word.kind == Kind::Id && name.kind == Kind::Id && same(self.name(&word), "function") {
                let name = self.name(&name).to_vec();
                if !self.program.functions.iter().any(|f| f.name == name) {
                    self.program.functions.push(UserFunction { name, body: -1, ..UserFunction::default() });
                }
            }
        }
    }

    /// The statements past the C++'s: loops, break and continue, a function
    /// and return, switch. None where the statement is none of them.
    fn loop_or_jump(&mut self) -> Option<i32> {
        let pos = self.peek().pos;
        if self.is_word("function") && self.peek_at(1).kind == Kind::Id {
            return Some(self.function_declaration());
        }
        if self.is_word("while") {
            self.at += 1;
            let mut n = Node::new(OP_WHILE);
            n.pos = pos;
            if !self.expect("(") {
                return Some(-1);
            }
            n.a = self.expression();
            if n.a < 0 || !self.expect(")") {
                return Some(-1);
            }
            n.b = self.loop_body();
            return Some(if n.b < 0 { -1 } else { self.add(n) });
        }
        if self.is_word("do") {
            self.at += 1;
            let mut n = Node::new(OP_DO);
            n.pos = pos;
            n.a = self.loop_body();
            if n.a < 0 {
                return Some(-1);
            }
            if !self.is_word("while") {
                return Some(self.fail(Message::new().s("\"while\" was expected after the body of \"do\"")));
            }
            self.at += 1;
            if !self.expect("(") {
                return Some(-1);
            }
            n.b = self.expression();
            if n.b < 0 || !self.expect(")") {
                return Some(-1);
            }
            self.accept(";");
            return Some(self.add(n));
        }
        if self.is_word("for") {
            self.at += 1;
            let mut n = Node::new(OP_FOR);
            n.pos = pos;
            if !self.expect("(") {
                return Some(-1);
            }
            // Its start, a declaration or an expression; the statement read takes its ";".
            if !self.accept(";") {
                n.a = self.statement();
                if n.a < 0 {
                    return Some(-1);
                }
            }
            if !self.is_punct(";") {
                n.b = self.expression();
                if n.b < 0 {
                    return Some(-1);
                }
            }
            if !self.expect(";") {
                return Some(-1);
            }
            if !self.is_punct(")") {
                n.c = self.expression();
                if n.c < 0 {
                    return Some(-1);
                }
            }
            if !self.expect(")") {
                return Some(-1);
            }
            let body = self.loop_body();
            if body < 0 {
                return Some(-1);
            }
            let mark = self.scratch.len();
            self.scratch.push(body);
            self.keep_kids(&mut n, mark);
            return Some(self.add(n));
        }
        if self.is_word("break") || self.is_word("continue") {
            let breaks = self.is_word("break");
            if self.loops == 0 && (!breaks || self.switches == 0) {
                let word = if breaks { "break" } else { "continue" };
                return Some(self.fail(Message::new().s("\"").s(word).s("\" is outside every loop").s(if breaks { " and switch" } else { "" })));
            }
            self.at += 1;
            self.accept(";");
            let mut n = Node::new(if breaks { OP_BREAK } else { OP_CONTINUE });
            n.pos = pos;
            return Some(self.add(n));
        }
        if self.is_word("return") {
            self.at += 1;
            let mut n = Node::new(OP_RETURN);
            n.pos = pos;
            if !self.is_punct(";") && !self.is_punct("}") && self.peek().kind != Kind::End {
                n.a = self.expression();
                if n.a < 0 {
                    return Some(-1);
                }
            }
            self.accept(";");
            return Some(self.add(n));
        }
        if self.is_word("switch") {
            return Some(self.switch_statement());
        }
        None
    }

    fn loop_body(&mut self) -> i32 {
        self.loops += 1;
        let body = self.statement();
        self.loops -= 1;
        body
    }

    /// `function name(a, b) { ... }`: its parameters and variables slots of
    /// its own, its name already known (hoist).
    fn function_declaration(&mut self) -> i32 {
        let mut n = Node::new(OP_FUNCTION);
        n.pos = self.peek().pos;
        self.at += 1;
        let name_token = self.peek();
        self.at += 1;
        let name = self.name(&name_token);
        let Some(index) = self.program.functions.iter().position(|f| f.name == name) else {
            return self.fail(Message::new().s("a function's name was expected"));
        };
        if self.program.functions[index].body >= 0 {
            return self.fail(Message::new().s("\"").u(name).s("\" is declared twice"));
        }
        if !self.expect("(") {
            return -1;
        }
        let (floor, loops, switches) = (self.scope_floor, self.loops, self.switches);
        self.scope_floor = self.locals.len();
        (self.loops, self.switches) = (0, 0);
        let first = self.program.locals;
        let mut params = Vec::new();
        if !self.is_punct(")") {
            loop {
                let t = self.peek();
                if t.kind != Kind::Id {
                    return self.fail(Message::new().s("a parameter's name was expected"));
                }
                self.at += 1;
                let slot = self.declare(&t);
                if slot < 0 {
                    return -1;
                }
                params.push(slot);
                if !self.accept(",") {
                    break;
                }
            }
        }
        if !self.expect(")") {
            return -1;
        }
        if !self.is_punct("{") {
            return self.fail(Message::new().s("a function's body is written between { and }"));
        }
        let body = self.statement();
        if body < 0 {
            return -1;
        }
        // Its own names are not seen past it; its slots stay its own.
        for entry in &mut self.locals[self.scope_floor..] {
            *entry = (0, 0);
        }
        (self.scope_floor, self.loops, self.switches) = (floor, loops, switches);
        let f = &mut self.program.functions[index];
        (f.params, f.body, f.slots) = (params, body, first..self.program.locals);
        n.slot = index as i32;
        self.add(n)
    }

    /// `switch (x) { case a: ... default: ... }`: each case's statements kept
    /// with it, run on from the one that matches.
    fn switch_statement(&mut self) -> i32 {
        let mut n = Node::new(OP_SWITCH);
        n.pos = self.peek().pos;
        self.at += 1;
        if !self.expect("(") {
            return -1;
        }
        n.a = self.expression();
        if n.a < 0 || !self.expect(")") || !self.expect("{") {
            return -1;
        }
        let mark = self.scratch.len();
        self.switches += 1;
        let mut defaulted = false;
        while !self.is_punct("}") {
            let mut case = Node::new(OP_CASE);
            case.pos = self.peek().pos;
            if self.is_word("case") {
                self.at += 1;
                case.a = self.expression();
                if case.a < 0 {
                    return -1;
                }
            } else if self.is_word("default") {
                if defaulted {
                    return self.fail(Message::new().s("a switch has one \"default\""));
                }
                defaulted = true;
                self.at += 1;
            } else {
                return self.fail(Message::new().s("\"case\" or \"default\" was expected"));
            }
            if !self.expect(":") {
                return -1;
            }
            let held = self.scratch.len();
            while !self.is_word("case") && !self.is_word("default") && !self.is_punct("}") {
                if self.peek().kind == Kind::End {
                    return self.fail(Message::new().s("a switch is never closed with \"}\""));
                }
                let s = self.statement();
                if s < 0 {
                    return -1;
                }
                self.scratch.push(s);
            }
            self.keep_kids(&mut case, held);
            let c = self.add(case);
            self.scratch.push(c);
        }
        self.at += 1;
        self.switches -= 1;
        self.keep_kids(&mut n, mark);
        self.add(n)
    }

    /// One level deeper; past the limit, false and why.
    fn deeper(&mut self) -> bool {
        self.depth += 1;
        if self.depth > DEPTH {
            self.fail(Message::new().s("the expression is nested too deeply"));
            return false;
        }
        true
    }

    fn statement(&mut self) -> i32 {
        if !self.deeper() {
            return -1;
        }
        let made = self.statement_within();
        self.depth -= 1;
        made
    }
    fn statement_within(&mut self) -> i32 {
        if self.is_word("var") || self.is_word("let") || self.is_word("const") {
            self.at += 1;
            // One or more, `var a = 1, b = 2;`: a block of them past one.
            let mark = self.scratch.len();
            loop {
                let name = self.peek();
                if name.kind != Kind::Id {
                    return self.fail(Message::new().s("a name was expected after the declaration"));
                }
                self.at += 1;
                let mut n = Node::new(OP_DECLARE);
                n.pos = self.peek().pos;
                n.slot = self.declare(&name);
                if n.slot < 0 {
                    return -1;
                }
                if self.accept("=") {
                    n.a = self.assignment();
                    if n.a < 0 {
                        return -1;
                    }
                }
                let made = self.add(n);
                self.scratch.push(made);
                if !self.accept(",") {
                    break;
                }
            }
            self.accept(";");
            if self.scratch.len() - mark == 1 {
                return self.scratch.pop().unwrap_or(-1);
            }
            let mut block = Node::new(OP_BLOCK);
            self.keep_kids(&mut block, mark);
            return self.add(block);
        }
        if self.is_word("if") {
            self.at += 1;
            let mut n = Node::new(OP_IF);
            n.pos = self.peek().pos;
            if !self.expect("(") {
                return -1;
            }
            n.a = self.expression();
            if n.a < 0 {
                return -1;
            }
            if !self.expect(")") {
                return -1;
            }
            n.b = self.statement();
            if n.b < 0 {
                return -1;
            }
            if self.is_word("else") {
                self.at += 1;
                n.c = self.statement();
                if n.c < 0 {
                    return -1;
                }
            }
            return self.add(n);
        }
        if let Some(made) = self.loop_or_jump() {
            return made;
        }
        if self.is_punct("{") {
            self.at += 1;
            let mut n = Node::new(OP_BLOCK);
            let mark = self.scratch.len();
            while !self.is_punct("}") {
                if self.peek().kind == Kind::End {
                    return self.fail(Message::new().s("a block is never closed with \"}\""));
                }
                let s = self.statement();
                if s < 0 {
                    return -1;
                }
                self.scratch.push(s);
            }
            self.at += 1;
            self.keep_kids(&mut n, mark);
            return self.add(n);
        }
        let e = self.expression();
        if e < 0 {
            return -1;
        }
        self.accept(";");
        e
    }
    fn expression(&mut self) -> i32 {
        self.assignment()
    }
    fn assignment(&mut self) -> i32 {
        if !self.deeper() {
            return -1;
        }
        let made = self.assignment_within();
        self.depth -= 1;
        made
    }
    fn assignment_within(&mut self) -> i32 {
        let target = self.peek();
        let op = self.peek_at(1);
        if target.kind == Kind::Id
            && op.kind == Kind::Punct
            && ["=", "+=", "-=", "*=", "/="].contains(&PUNCTS[usize::from(op.punct)])
        {
            let name = self.name(&target);
            // A variable of its own that happens to share a name may be set.
            if global(name).is_some() && !SOFT.iter().any(|s| same(name, s)) && self.local(&target, false) < 0 {
                return self
                    .fail(Message::new().s("\"").u(name).s("\" is a name of the program's own and cannot be set"));
            }
            let mut n = Node::new(OP_ASSIGN);
            n.pos = target.pos;
            n.word = i32::from(op.punct);
            let plain = PUNCTS[usize::from(op.punct)] == "=";
            n.slot = self.local(&target, plain);
            if n.slot < 0 {
                if self.error.is_empty() {
                    self.fail(Message::new().s("\"").u(name).s("\" is used before it is given a value"));
                }
                return -1;
            }
            self.at += 2;
            n.a = self.assignment();
            if n.a < 0 {
                return -1;
            }
            return self.add(n);
        }
        let made = self.ternary();
        self.part_set(made)
    }
    /// What was read, or -- where it is a part of a variable (`p[1]`) and `=`
    /// or one like it follows -- that part being set.
    fn part_set(&mut self, made: i32) -> i32 {
        let Some(&index) = usize::try_from(made).ok().and_then(|at| self.program.nodes.get(at)) else { return made };
        let op = self.peek();
        if index.op != OP_INDEX || op.kind != Kind::Punct || !["=", "+=", "-=", "*=", "/="].contains(&PUNCTS[usize::from(op.punct)]) {
            return made;
        }
        let held = self.program.nodes[index.a as usize];
        if held.op != OP_LOCAL {
            return made;
        }
        self.at += 1;
        let mut n = Node::new(OP_SET_PART);
        (n.pos, n.word, n.slot, n.b) = (held.pos, i32::from(op.punct), held.slot, index.b);
        n.a = self.assignment();
        if n.a < 0 {
            return -1;
        }
        self.add(n)
    }
    fn ternary(&mut self) -> i32 {
        let cond = self.logical_or();
        if cond < 0 {
            return -1;
        }
        if !self.accept("?") {
            return cond;
        }
        let mut n = Node::new(OP_TERNARY);
        n.a = cond;
        n.b = self.assignment();
        if n.b < 0 {
            return -1;
        }
        if !self.expect(":") {
            return -1;
        }
        n.c = self.assignment();
        if n.c < 0 {
            return -1;
        }
        self.add(n)
    }
    fn logical(&mut self, op: &str, next: fn(&mut Self) -> i32) -> i32 {
        let mut left = next(self);
        if left < 0 {
            return -1;
        }
        while self.is_punct(op) {
            let mut n = Node::new(OP_LOGICAL);
            n.word = i32::from(self.peek().punct);
            self.at += 1;
            n.a = left;
            n.b = next(self);
            if n.b < 0 {
                return -1;
            }
            left = self.add(n);
        }
        left
    }
    fn logical_or(&mut self) -> i32 {
        self.logical("||", Self::logical_and)
    }
    fn logical_and(&mut self) -> i32 {
        self.logical("&&", Self::equality)
    }
    fn binary_level(&mut self, next: fn(&mut Self) -> i32, ops: &[&str]) -> i32 {
        let mut left = next(self);
        if left < 0 {
            return -1;
        }
        loop {
            let t = self.peek();
            if t.kind != Kind::Punct || !ops.contains(&PUNCTS[usize::from(t.punct)]) {
                return left;
            }
            let mut n = Node::new(OP_BINARY);
            n.word = i32::from(t.punct);
            n.pos = t.pos;
            n.a = left;
            self.at += 1;
            n.b = next(self);
            if n.b < 0 {
                return -1;
            }
            left = self.add(n);
        }
    }
    fn equality(&mut self) -> i32 {
        self.binary_level(Self::relational, &["===", "!==", "==", "!="])
    }
    fn relational(&mut self) -> i32 {
        self.binary_level(Self::additive, &["<=", ">=", "<", ">"])
    }
    fn additive(&mut self) -> i32 {
        self.binary_level(Self::multiplicative, &["+", "-"])
    }
    fn multiplicative(&mut self) -> i32 {
        self.binary_level(Self::unary, &["*", "/", "%"])
    }
    fn unary(&mut self) -> i32 {
        if !self.deeper() {
            return -1;
        }
        let made = self.unary_within();
        self.depth -= 1;
        made
    }
    /// Whether the next two tokens are `sign` twice, touching: ++ or --.
    fn is_step(&self, sign: &str) -> bool {
        let (a, b) = (self.peek(), self.peek_at(1));
        self.is_punct_at(sign, 0) && self.is_punct_at(sign, 1) && b.pos == a.pos + 1
    }
    /// The variable in `slot` stepped by one, up or down, as `slot += 1` does;
    /// with `after` (x++), the value it had.
    fn step_node(&mut self, slot: i32, sign: &str, pos: i32, after: bool) -> i32 {
        let place = |p: &str| PUNCTS.iter().position(|q| *q == p).unwrap_or(0) as i32;
        let mut one = Node::new(OP_NUM);
        (one.num, one.pos) = (1.0, pos);
        let one = self.add(one);
        let mut set = Node::new(OP_ASSIGN);
        (set.pos, set.slot, set.a) = (pos, slot, one);
        set.word = place(if sign == "+" { "+=" } else { "-=" });
        let set = self.add(set);
        if !after {
            return set;
        }
        let mut one = Node::new(OP_NUM);
        (one.num, one.pos) = (1.0, pos);
        let one = self.add(one);
        let mut back = Node::new(OP_BINARY);
        (back.pos, back.a, back.b) = (pos, set, one);
        back.word = place(if sign == "+" { "-" } else { "+" });
        self.add(back)
    }
    fn unary_within(&mut self) -> i32 {
        // ++x and --x.
        for sign in ["+", "-"] {
            if self.is_step(sign) {
                let t = self.peek();
                let target = self.peek_at(2);
                if target.kind != Kind::Id {
                    return self.fail(Message::new().s("\"++\" and \"--\" step a variable"));
                }
                let slot = self.local(&target, false);
                if slot < 0 {
                    return self.fail(Message::new().s("\"").u(self.name(&target)).s("\" is used before it is given a value"));
                }
                self.at += 3;
                return self.step_node(slot, sign, t.pos, false);
            }
        }
        if self.is_punct("-") || self.is_punct("+") || self.is_punct("!") {
            let t = self.peek();
            let mut n = Node::new(OP_UNARY);
            n.word = i32::from(t.punct);
            n.pos = t.pos;
            self.at += 1;
            n.a = self.unary();
            if n.a < 0 {
                return -1;
            }
            return self.add(n);
        }
        self.postfix()
    }
    fn postfix(&mut self) -> i32 {
        let mut node = self.primary();
        if node < 0 {
            return -1;
        }
        loop {
            // x++ and x--.
            if self.program.nodes[node as usize].op == OP_LOCAL {
                if let Some(sign) = ["+", "-"].into_iter().find(|s| self.is_step(s)) {
                    let (slot, pos) = (self.program.nodes[node as usize].slot, self.peek().pos);
                    self.at += 2;
                    node = self.step_node(slot, sign, pos, true);
                    continue;
                }
            }
            if self.accept(".") {
                let t = self.peek();
                if t.kind != Kind::Id {
                    return self.fail(Message::new().s("a name was expected after \".\""));
                }
                let mut n = Node::new(OP_MEMBER);
                n.a = node;
                n.text = self.program.text.len() as u32;
                n.text_length = t.length;
                let name = self.name(&t);
                self.program.text.extend_from_slice(name);
                n.pos = t.pos;
                self.at += 1;
                node = self.add(n);
            } else if self.accept("[") {
                let mut n = Node::new(OP_INDEX);
                n.a = node;
                n.b = self.expression();
                if n.b < 0 {
                    return -1;
                }
                if !self.expect("]") {
                    return -1;
                }
                node = self.add(n);
            } else if self.accept("(") {
                let mut n = Node::new(OP_CALL);
                n.a = node;
                n.pos = self.peek().pos;
                let mark = self.scratch.len();
                if !self.is_punct(")") {
                    loop {
                        let arg = self.assignment();
                        if arg < 0 {
                            return -1;
                        }
                        self.scratch.push(arg);
                        if !self.accept(",") {
                            break;
                        }
                    }
                }
                if !self.expect(")") {
                    return -1;
                }
                if self.scratch.len() - mark > 8 {
                    return self.fail(Message::new().s("too many things handed to one function"));
                }
                self.keep_kids(&mut n, mark);
                node = self.add(n);
            } else {
                return node;
            }
        }
    }
    fn primary(&mut self) -> i32 {
        let t = self.peek();
        match t.kind {
            Kind::Num => {
                self.at += 1;
                let mut n = Node::new(OP_NUM);
                n.num = t.num;
                n.pos = t.pos;
                return self.add(n);
            }
            Kind::Str => {
                self.at += 1;
                let mut n = Node::new(OP_STR);
                n.text = t.start;
                n.text_length = t.length;
                n.pos = t.pos;
                return self.add(n);
            }
            Kind::Id => {
                self.at += 1;
                let slot = self.local(&t, false);
                if slot >= 0 {
                    let mut n = Node::new(OP_LOCAL);
                    n.pos = t.pos;
                    n.slot = slot;
                    return self.add(n);
                }
                let name = self.name(&t);
                // A function the expression declares, before or after.
                if let Some(index) = self.program.functions.iter().position(|f| f.name == name) {
                    let mut n = Node::new(OP_USER_FN);
                    n.pos = t.pos;
                    n.slot = index as i32;
                    return self.add(n);
                }
                let Some(place) = global(name) else {
                    self.at -= 1;
                    return self.fail(Message::new().s("\"").u(name).s("\" is not a name the program knows"));
                };
                let g = GLOBALS[place].1;
                let mut n = Node::new(OP_GLOBAL);
                n.pos = t.pos;
                n.slot = g;
                n.word = (PUNCTS.len() + place) as i32;
                if g == G_RANDOM || g == G_GAUSS_RANDOM {
                    self.program.uses_random = true;
                }
                return self.add(n);
            }
            Kind::End | Kind::Punct => {}
        }
        if self.accept("(") {
            let inner = self.expression();
            if inner < 0 {
                return -1;
            }
            if !self.expect(")") {
                return -1;
            }
            return inner;
        }
        if self.accept("[") {
            let mut n = Node::new(OP_ARRAY);
            n.pos = t.pos;
            let mark = self.scratch.len();
            if !self.is_punct("]") {
                loop {
                    let e = self.assignment();
                    if e < 0 {
                        return -1;
                    }
                    self.scratch.push(e);
                    if !self.accept(",") {
                        break;
                    }
                }
            }
            if !self.expect("]") {
                return -1;
            }
            // x, y and z, or a colour's red, green, blue and alpha.
            if self.scratch.len() - mark > 4 {
                return self.fail(Message::new().s("an array holds at most four numbers"));
            }
            self.keep_kids(&mut n, mark);
            return self.add(n);
        }
        let why = if t.kind == Kind::End {
            Message::new().s("the expression ends too soon")
        } else {
            Message::new().s("\"").u(self.token_text(&t)).s("\" was not expected here")
        };
        self.fail(why)
    }
}

/// Reads `source` (UTF-16) into a program, or says why it cannot, and where.
pub fn compile(source: &[u16]) -> Result<Program, Vec<u16>> {
    if source.len() > i32::MAX as usize / 2 {
        return Err("the expression is too long".encode_utf16().collect());
    }
    let mut program = Program::default();
    let tokens = lex(source, &mut program.text)?;
    program.nodes.reserve(tokens.len());
    let mut parser = Parser {
        src: source,
        tokens,
        at: 0,
        program,
        locals: Vec::new(),
        error: Vec::new(),
        depth: 0,
        scratch: Vec::new(),
        scope_floor: 0,
        loops: 0,
        switches: 0,
    };
    parser.hoist();
    while parser.peek().kind != Kind::End {
        let s = parser.statement();
        if s < 0 {
            return Err(parser.error);
        }
        parser.program.statements.push(s);
    }
    if parser.program.statements.is_empty() {
        return Err("the expression is empty".encode_utf16().collect());
    }
    Ok(parser.program)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(text: &str) -> Result<Program, String> {
        let units: Vec<u16> = text.encode_utf16().collect();
        compile(&units).map_err(|e| String::from_utf16_lossy(&e))
    }
    fn text(p: &Program, n: &Node) -> String {
        String::from_utf16_lossy(&p.text_of(n))
    }

    #[test]
    fn wiggle_reads_as_a_call() {
        let p = read("wiggle(2, 30)").unwrap();
        let call = &p.nodes[*p.statements.last().unwrap() as usize];
        assert_eq!(call.op, OP_CALL);
        assert_eq!(p.kids_of(call).len(), 2);
        let callee = &p.nodes[call.a as usize];
        assert_eq!((callee.op, callee.slot, text(&p, callee)), (OP_GLOBAL, 25, "wiggle".to_string()));
    }

    #[test]
    fn texts_are_words_or_pieces() {
        let p = read("thisLayer.name + 'a\\'b' - zRotation").unwrap();
        let texts: Vec<String> = p.nodes.iter().map(|n| text(&p, n)).collect();
        assert_eq!(texts, ["thisLayer", "name", "a'b", "+", "zRotation", "-"]);
        assert_eq!(p.nodes[4].slot, 12);
    }

    #[test]
    fn nested_kids_stay_their_own() {
        let p = read("add([1, [2, 3][0], 4], max(5, 6, 7))").unwrap();
        let call = &p.nodes[p.statements[0] as usize];
        let args: Vec<u8> = p.kids_of(call).iter().map(|&k| p.nodes[k as usize].op).collect();
        assert_eq!(args, [OP_ARRAY, OP_CALL]);
        let array = &p.nodes[p.kids_of(call)[0] as usize];
        assert_eq!(p.kids_of(array).len(), 3);
        let max = &p.nodes[p.kids_of(call)[1] as usize];
        let numbers: Vec<f64> = p.kids_of(max).iter().map(|&k| p.nodes[k as usize].num).collect();
        assert_eq!(numbers, [5.0, 6.0, 7.0]);
    }

    #[test]
    fn messages_say_what_and_where() {
        assert_eq!(read("1 +").unwrap_err(), "the expression ends too soon (at 4)");
        assert_eq!(read("foo + 1").unwrap_err(), "\"foo\" is not a name the program knows (at 1)");
        assert_eq!(read("(1").unwrap_err(), "\")\" was expected before the end (at 3)");
        assert_eq!(read("").unwrap_err(), "the expression is empty");
        assert_eq!(read("// only words").unwrap_err(), "the expression is empty");
        assert_eq!(read("'abc").unwrap_err(), "the text starting at 1 is never closed");
        assert_eq!(read("1 /* abc").unwrap_err(), "a comment opened at 3 is never closed");
        assert_eq!(read("time = 3").unwrap_err(), "\"time\" is a name of the program's own and cannot be set (at 1)");
        assert_eq!(read("x += 1").unwrap_err(), "\"x\" is used before it is given a value (at 1)");
        assert_eq!(read("1.2.3").unwrap_err(), "\"1.2.3\" is not a number");
        assert_eq!(read("1e999").unwrap_err(), "\"1e999\" is not a number");
        assert_eq!(read("2 # 3").unwrap_err(), "\"#\" at 3 is not understood");
        assert_eq!(read("[1, 2, 3, 4, 5]").unwrap_err(), "an array holds at most four numbers (at 16)");
        assert_eq!(read("if 1").unwrap_err(), "\"(\" was expected instead of \"\" (at 4)");
        assert_eq!(read("if '%1'").unwrap_err(), "\"(\" was expected instead of \"%1\" (at 4)");
    }

    #[test]
    fn numbers_as_qt_reads_them() {
        let one = |t: &str| read(t).map(|p| p.nodes[p.statements[0] as usize].num);
        assert_eq!(one(".5"), Ok(0.5));
        assert_eq!(one("5."), Ok(5.0));
        assert_eq!(one("1.5e3"), Ok(1500.0));
        assert_eq!(one("2E-2"), Ok(0.02));
        assert_eq!(one("0e-400"), Ok(0.0));
        assert!(one("1e-400").is_err());
        assert!(read("\u{0661}").unwrap_err().ends_with("is not a number"), "an Arabic-Indic digit is a digit, but not the C locale's");
    }

    #[test]
    fn deep_nesting_is_refused_not_a_crash() {
        // Wavy-Flo's own threads have 16 MB stacks; a test thread has less.
        std::thread::Builder::new()
            .stack_size(64 << 20)
            .spawn(|| {
                let deep = "(".repeat(100_000) + "1" + &")".repeat(100_000);
                assert!(read(&deep).unwrap_err().starts_with("the expression is nested too deeply"));
                assert!(read(&("-".repeat(100_000) + "1")).is_err());
                assert!(read(&("if (1) ".repeat(5_000) + "1")).is_err());
                let fine = "(".repeat(400) + "1" + &")".repeat(400);
                assert!(read(&fine).is_ok());
            })
            .unwrap()
            .join()
            .unwrap();
    }

    #[test]
    fn variables_and_random() {
        let p = read("var a = 1; a += random(); a").unwrap();
        assert_eq!(p.locals, 1);
        assert!(p.uses_random);
        // LOCALS of them, raised past the C++'s 32 for functions' own: one more is refused.
        let many: String = (0..=LOCALS).map(|i| format!("var v{i} = {i};")).collect();
        let at = many.find(&format!("var v{LOCALS} ")).unwrap() + format!("var v{LOCALS} ").len() + 1;
        assert_eq!(read(&many).unwrap_err(), format!("more variables than an expression may have (at {at})"));
        assert!(read(&many[..many.find(&format!("var v{LOCALS} ")).unwrap()]).is_ok());
    }
}
