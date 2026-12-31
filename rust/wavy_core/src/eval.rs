//! Expressions, the back half: the tree `expr.rs` read, walked to a value.
//!
//! Moved from expressions.cpp (`evaluate`, `callFunction`, `member`,
//! `callMethod`, the arithmetic, the noise and the randomness, and the end of
//! `evaluateExpression`) term for term, its messages word for word. What a
//! program asks of the project -- a property's value at a moment, a layer by
//! name, what a layer or the composition has, an effect's setting, a loop
//! over a property's keys -- the host answers through `Host`: the project is
//! the C++ editor's. `--precision-self-test` keeps the C++ evaluator and holds
//! this to it, result for result and message for message.
//!
//! Nothing is allocated for what the program itself holds: an operator is
//! known by its word, a string or a name is a piece of the program's text,
//! and the words of a message are put together only when there is one.

use std::rc::Rc;

use crate::expr::{Node, Program, OP_ARRAY, OP_ASSIGN, OP_BINARY, OP_BLOCK, OP_BREAK, OP_CALL, OP_CASE, OP_CONTINUE, OP_DECLARE, OP_DO,
    OP_FOR, OP_FUNCTION, OP_GLOBAL, OP_IF, OP_INDEX, OP_LOCAL, OP_LOGICAL, OP_MEMBER, OP_NUM, OP_RETURN, OP_SET_PART, OP_STR, OP_SWITCH, OP_TERNARY,
    OP_UNARY, OP_USER_FN, OP_WHILE, PUNCTS};

/// How many rounds of loops and calls one run of an expression may take:
/// far past what an expression does each frame, far short of a frame that
/// never comes.
const STEPS: u64 = 2_000_000;
/// How deeply its functions may call one another: each call is a few of
/// the evaluator's own on the stack of whatever thread draws the frame.
const CALLS: u32 = 50;

/// Where a run is in its statements: going on, or leaving a loop, a round of
/// one, or a function.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Flow {
    On,
    Break,
    Continue,
    Return,
}

const PI: f64 = 3.14159265358979323846;

// What a value is (expressions.cpp XValue::Kind, same numbers).
pub const UNDEFINED: i32 = 0;
pub const NUMBER: i32 = 1;
pub const ARRAY: i32 = 2;
pub const TEXT: i32 = 3;
pub const LAYER_REF: i32 = 4;
pub const COMP: i32 = 5;
pub const MATH: i32 = 6;
pub const TRANSFORM_REF: i32 = 7;
pub const PROP_REF: i32 = 8;
pub const SELF_PROP: i32 = 9;
pub const EFFECT_REF: i32 = 10;
/// The Main's markers (`layer` -3) or a layer's own.
pub const MARKERS: i32 = 11;
/// One marker: its time in seconds in `n`, its name in `text`, its number (from
/// 1) in `slot_count`, a[0] 1 for a beat and a[1] how long it lasts.
pub const MARKER_KEY: i32 = 12;
/// sourceRectAtTime(): left, top, width, height in `a`.
pub const RECT: i32 = 13;
/// A property's key: time in `n`, its value in `a` (`size` parts; `parts[0]` 1
/// for a lone number), its number (from 1) in `slot_count`.
pub const PROP_KEY: i32 = 14;
/// One of a layer's masks, its number from 0 in `slot_count`.
pub const MASK_REF: i32 = 15;
/// An outline: that mask's, or with `slot_count` -1 a shape layer's own.
pub const PATH_REF: i32 = 16;
/// The outline's points, or the handles going in or out of them (`size` 0, 1,
/// 2), as they are at the Main's frame `n`.
pub const PATH_LIST: i32 = 17;
/// A shape layer's contents, whose path is its outline.
pub const CONTENT_REF: i32 = 18;
/// An item of the Project panel: its file's path, U+001E, its name.
pub const FOOTAGE: i32 = 19;
/// A list or a record of a data file: the file's path, then each step to it,
/// apart by U+001F.
pub const DATA: i32 = 20;

// The program's own names (expressions.cpp G), as numbers: expr.rs's GLOBALS.
pub mod g {
    pub const TIME: i32 = 0;
    pub const VALUE: i32 = 1;
    pub const INDEX: i32 = 2;
    pub const IN_POINT: i32 = 3;
    pub const OUT_POINT: i32 = 4;
    pub const THIS_LAYER: i32 = 5;
    pub const THIS_COMP: i32 = 6;
    pub const THIS_PROPERTY: i32 = 7;
    pub const MATH_OBJ: i32 = 8;
    pub const TRANSFORM: i32 = 9;
    pub const POSITION: i32 = 10;
    pub const Y_ROTATION: i32 = 16;
    pub const TRUE: i32 = 17;
    pub const FALSE: i32 = 18;
    pub const UNDEFINED: i32 = 19;
    pub const MARKER: i32 = 20;
    pub const NUM_KEYS: i32 = 21;
    pub const TEXT_INDEX: i32 = 22;
    pub const TEXT_TOTAL: i32 = 23;
    pub const SELECTOR_VALUE: i32 = 24;
    pub const WIGGLE: i32 = 25;
    pub const RANDOM: i32 = 26;
    pub const GAUSS_RANDOM: i32 = 27;
    pub const NOISE: i32 = 28;
    pub const LINEAR: i32 = 29;
    pub const EASE: i32 = 30;
    pub const EASE_IN: i32 = 31;
    pub const EASE_OUT: i32 = 32;
    pub const CLAMP: i32 = 33;
    pub const LOOP_OUT: i32 = 34;
    pub const LOOP_IN: i32 = 35;
    pub const VALUE_AT_TIME: i32 = 36;
    pub const DEG_TO_RAD: i32 = 37;
    pub const RAD_TO_DEG: i32 = 38;
    pub const TIME_TO_FRAMES: i32 = 39;
    pub const FRAMES_TO_TIME: i32 = 40;
    pub const LENGTH: i32 = 41;
    pub const ADD: i32 = 42;
    pub const SUB: i32 = 43;
    pub const MUL: i32 = 44;
    pub const DIV: i32 = 45;
    pub const SEED_RANDOM: i32 = 46;
    pub const EFFECT: i32 = 47;
    pub const TO_TEXT: i32 = 48;
    pub const TO_NUMBER: i32 = 49;
    pub const PARSE_INT: i32 = 50;
    pub const PARSE_FLOAT: i32 = 51;
    pub const TIME_TO_TIMECODE: i32 = 52;
    pub const POSTERIZE_TIME: i32 = 53;
    pub const VELOCITY_AT_TIME: i32 = 54;
    pub const SPEED_AT_TIME: i32 = 55;
    pub const NORMALIZE: i32 = 56;
    pub const DOT: i32 = 57;
    pub const CROSS: i32 = 58;
    pub const HSL_TO_RGB: i32 = 59;
    pub const RGB_TO_HSL: i32 = 60;
    pub const KEY: i32 = 61;
    pub const NEAREST_KEY: i32 = 62;
    pub const MASK: i32 = 63;
    pub const CONTENT: i32 = 64;
    pub const REACH: i32 = 65;
    pub const FOOTAGE: i32 = 66;
    pub const LOOK_AT: i32 = 67;
    pub const TEMPORAL_WIGGLE: i32 = 68;
    pub const ABS: i32 = 69;
    pub const FLOOR: i32 = 70;
    pub const CEIL: i32 = 71;
    pub const ROUND: i32 = 72;
    pub const SQRT: i32 = 73;
    pub const POW: i32 = 74;
    pub const MIN: i32 = 75;
    pub const MAX: i32 = 76;
    pub const SIN: i32 = 77;
    pub const COS: i32 = 78;
    pub const TAN: i32 = 79;
    pub const ASIN: i32 = 80;
    pub const ACOS: i32 = 81;
    pub const ATAN: i32 = 82;
    pub const ATAN2: i32 = 83;
    pub const EXP: i32 = 84;
    pub const LOG: i32 = 85;
    pub const SIGN: i32 = 86;
    pub const TRUNC: i32 = 87;
    pub const HYPOT: i32 = 88;
    pub const SMOOTH: i32 = 89;
    pub const HEX_TO_RGB: i32 = 90;
    pub const LOOP_IN_DURATION: i32 = 91;
    pub const LOOP_OUT_DURATION: i32 = 92;
    pub const ORIENTATION: i32 = 93;
}

/// A value's text: none, a piece of the program's own text, or text of its own.
#[derive(Clone, Debug, Default)]
pub enum Str {
    #[default]
    Empty,
    Program(u32, u32),
    Owned(Rc<[u16]>),
}

/// A value as the evaluator passes it round (expressions.cpp XValue).
#[derive(Clone, Debug)]
pub struct Value {
    pub kind: i32,
    pub n: f64,
    /// Up to four parts: a colour's.
    pub a: [f64; 4],
    pub size: i32,
    pub text: Str,
    /// An index in the scene; -2 for the layer the expression is on.
    pub layer: i32,
    pub parts: [i32; 4],
    pub slot_count: i32,
}

impl Default for Value {
    fn default() -> Self {
        Value { kind: UNDEFINED, n: 0.0, a: [0.0; 4], size: 0, text: Str::Empty, layer: -1, parts: [-1; 4], slot_count: 0 }
    }
}

impl Value {
    pub fn number(v: f64) -> Value {
        Value { kind: NUMBER, n: v, ..Value::default() }
    }
    pub fn of(kind: i32, layer: i32) -> Value {
        Value { kind, layer, ..Value::default() }
    }
    /// What a statement that has no value of its own leaves.
    fn none() -> Value {
        Value { layer: -99, ..Value::default() }
    }
    fn is_none(&self) -> bool {
        self.kind == UNDEFINED && self.layer == -99
    }
    pub fn array(parts: &[f64]) -> Value {
        let mut v = Value { kind: ARRAY, ..Value::default() };
        for &e in parts.iter().take(4) {
            v.a[v.size as usize] = e;
            v.size += 1;
        }
        v
    }
    pub fn text_of(units: &[u16]) -> Value {
        Value { kind: TEXT, text: Str::Owned(Rc::from(units)), ..Value::default() }
    }
    /// Its text, a piece of `program`'s or its own.
    pub fn text<'v>(&'v self, program: &'v Program) -> &'v [u16] {
        match &self.text {
            Str::Empty => &[],
            Str::Program(start, length) => &program.text[*start as usize..(*start + *length) as usize],
            Str::Owned(text) => text,
        }
    }
}

/// What the project answers. Messages are UTF-16.
pub trait Host {
    /// This property's own value at a layer frame: a number, or the whole
    /// position (scale, anchor) it is one part of.
    fn own_value(&mut self, frame: f64) -> Value;
    /// The property `reference` names, read at a composition frame.
    fn read_property(&mut self, reference: &Value, comp_frame: f64) -> Value;
    /// `object.name` for the composition and its layers: a value, nothing
    /// when it is not one of theirs, or why not.
    fn member(&mut self, object: &Value, name: &[u16]) -> Result<Option<Value>, Vec<u16>>;
    /// thisComp.layer(...).
    fn comp_layer(&mut self, args: &[Value]) -> Result<Value, Vec<u16>>;
    /// effect("Name")("Parameter").
    fn effect_parameter(&mut self, effect: &Value, args: &[Value]) -> Result<Value, Vec<u16>>;
    /// loopOut / loopIn over this property's keys, as the timeline shows it.
    fn loop_value(&mut self, kind: &[u16], count: i32, out: bool) -> f64;
    /// loopOutDuration / loopInDuration (After Effects'): the keys looped over
    /// `frames` back from the last key (on from the first), or from where the
    /// layer begins (to where it ends) when `frames` is nought. A host that
    /// cannot say loops every key.
    fn loop_value_over(&mut self, kind: &[u16], _frames: f64, out: bool) -> f64 {
        self.loop_value(kind, 0, out)
    }
    /// The same of another property's keys (`reference`, a PROP_REF): so many
    /// of them (`count`), or `over` so many frames. None from a host that
    /// cannot say.
    fn loop_reference(&mut self, _reference: &Value, _kind: &[u16], _count: i32, _over: Option<f64>, _out: bool) -> Option<Value> {
        None
    }
    /// The owning layer's own number for its randomness (qHash of its id); 0 without one.
    fn owner_seed(&mut self) -> u32;
    /// reach(): the turn the owning layer takes at a composition frame to reach
    /// for its Reach Chain's target; None where it is in no chain.
    fn reach_turn(&mut self, _comp_frame: f64) -> Option<f64> {
        None
    }
    /// `object.name(args)` where only the project knows the answer; None when
    /// it is not one of the project's.
    fn method(&mut self, _object: &Value, _name: &[u16], _args: &[Value]) -> Option<Result<Value, Vec<u16>>> {
        None
    }
    /// The functions only the project answers: mask, footage, key, nearestKey.
    fn function(&mut self, _g: i32, _args: &[Value]) -> Option<Result<Value, Vec<u16>>> {
        None
    }
    /// `object[which]` of a data file's list or record, or of a path's points.
    fn index(&mut self, _object: &Value, _which: &Value) -> Option<Result<Value, Vec<u16>>> {
        None
    }
    /// What a list or a record of a data file reads as joined into text.
    fn data_text(&mut self, _value: &Value) -> Option<Vec<u16>> {
        None
    }
    /// How many keyed frames a property has (a PROP_REF or SELF_PROP).
    fn key_count(&mut self, _reference: &Value) -> usize {
        0
    }
    /// posterizeTime: from here on the run stands at these frames.
    fn moved_to(&mut self, _frame: f64, _comp_frame: f64) {}
}

/// What an expression is worked out for.
#[derive(Clone, Copy, Debug)]
pub enum Mode<'a> {
    /// A property's value: a number.
    Property,
    /// A text layer's Source Text, `value` the text as typed.
    Text(&'a [u16]),
    /// A Text Animation's Range Amount for one letter, word or line: which
    /// (from 1), of how many, and what the Range gives it -- its `value`.
    Selector { index: f64, total: f64, value: f64 },
}

/// The run's facts, from the host (laid out as wavy_core.h's WavyExpressionContext).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct Facts {
    pub frame: f64,
    pub comp_frame: f64,
    pub fps: f64,
    pub owner_start: f64,
    pub owner_duration: f64,
    pub dimension: i32,
    /// The first slot of the group the property is a part of.
    pub group0: i32,
    pub owner_index: i32,
    pub self_slot: i32,
    pub reserved: u32,
    pub has_owner: u32,
}

// ---- numbers as the C++ had them ----------------------------------------------

fn words(text: &str) -> Vec<u16> {
    text.encode_utf16().collect()
}
fn quoted(before: &str, name: &[u16], after: &str) -> Vec<u16> {
    [&words(before)[..], name, &words(after)[..]].concat()
}
fn same(units: &[u16], ascii: &str) -> bool {
    units.len() == ascii.len() && ascii.bytes().zip(units).all(|(b, &u)| u == u16::from(b))
}

/// A double to an integer as MSVC's conversion does: past the range, or NaN,
/// the lowest value (asked of the compiler itself, not guessed).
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
/// std::lround to a 32-bit long, as the Windows C library has it: halves away
/// from zero, and 0 for what has no such long -- NaN, the infinities, and
/// whatever rounds past the range (asked of the library itself, not guessed).
fn lround(v: f64) -> i32 {
    let r = v.round();
    if r.is_nan() || r < -2147483648.0 || r > 2147483647.0 {
        0
    } else {
        r as i32
    }
}
// std::min, std::max, std::clamp: the first unless the second wins.
fn smaller(a: f64, b: f64) -> f64 {
    if b < a {
        b
    } else {
        a
    }
}
fn larger(a: f64, b: f64) -> f64 {
    if a < b {
        b
    } else {
        a
    }
}
fn clamp(v: f64, lo: f64, hi: f64) -> f64 {
    if v < lo {
        lo
    } else if hi < v {
        hi
    } else {
        v
    }
}

fn mix(mut h: u32, v: u32) -> u32 {
    h ^= v.wrapping_add(0x9e3779b9).wrapping_add(h << 6).wrapping_add(h >> 2);
    h
}
fn finalise(mut h: u32) -> u32 {
    h ^= h >> 16;
    h = h.wrapping_mul(0x7feb352d);
    h ^= h >> 15;
    h = h.wrapping_mul(0x846ca68b);
    h ^= h >> 16;
    h
}
fn unit_of(h: u32) -> f64 {
    f64::from(finalise(h) & 0xffffff) / 16777216.0
}
/// Smooth noise in -1..1: a random height at every whole step, eased between.
fn smooth_noise(stream: u32, x: f64) -> f64 {
    let floor = x.floor();
    let i = trunc_i64(floor);
    let f = x - floor;
    let v0 = unit_of(mix(stream, i as u32)) * 2.0 - 1.0;
    let v1 = unit_of(mix(stream, i.wrapping_add(1) as u32)) * 2.0 - 1.0;
    let s = f * f * (3.0 - 2.0 * f);
    v0 + (v1 - v0) * s
}

/// A number as JavaScript writes it into text: the fewest digits that read
/// back as the same number, written out from a millionth up to 1e21 and with
/// an exponent outside that.
pub fn number_text(v: f64) -> String {
    if v.is_nan() {
        return "NaN".to_string();
    }
    if v.is_infinite() {
        return if v > 0.0 { "Infinity" } else { "-Infinity" }.to_string();
    }
    if v == 0.0 {
        return "0".to_string();
    }
    let size = v.abs();
    if size >= 1e21 || size < 1e-6 {
        let e = format!("{v:e}");
        return match e.split_once('e') {
            Some((digits, power)) if !power.starts_with('-') => format!("{digits}e+{power}"),
            _ => e,
        };
    }
    format!("{v}")
}

/// QString::number(v, 'f', digits): from the exact binary value, halves up.
pub fn fixed_text(v: f64, digits: usize) -> String {
    let exact = format!("{:.*}", 1100, v.abs());
    let point = exact.find('.').unwrap_or(exact.len());
    let mut kept: Vec<u8> = exact.bytes().take(point + 1 + digits).collect();
    if exact.as_bytes().get(point + 1 + digits).is_some_and(|&d| d >= b'5') {
        let mut i = kept.len();
        loop {
            if i == 0 {
                kept.insert(0, b'1');
                break;
            }
            i -= 1;
            match kept[i] {
                b'.' => {}
                b'9' => kept[i] = b'0',
                _ => {
                    kept[i] += 1;
                    break;
                }
            }
        }
    }
    if digits == 0 {
        kept.pop();
    }
    let text = String::from_utf8(kept).unwrap_or_default();
    if v < 0.0 {
        format!("-{text}")
    } else {
        text
    }
}

fn radix_text(v: i64, radix: u32) -> String {
    let mut left = v.unsigned_abs();
    let mut digits = Vec::new();
    loop {
        digits.push(std::char::from_digit((left % u64::from(radix)) as u32, radix).unwrap_or('0'));
        left /= u64::from(radix);
        if left == 0 {
            break;
        }
    }
    if v < 0 {
        digits.push('-');
    }
    digits.iter().rev().collect()
}

/// A number with its digits grouped as a place writes them: "en-US" (the
/// default) 1,234,567.891, "id-ID" 1.234.567,891. `decimals` places exactly,
/// or (below 0) up to three and no trailing zero.
pub fn locale_number(v: f64, tag: &str, decimals: i32) -> String {
    if !v.is_finite() {
        return number_text(v);
    }
    let tag = tag.trim().replace('-', "_").to_lowercase();
    let (language, region) = tag.split_once('_').unwrap_or((tag.as_str(), ""));
    // (between the groups, before the decimals)
    let (group, point) = match (language, region) {
        ("de", "ch") => ("\u{2019}", "."),
        ("de" | "id" | "es" | "it" | "nl" | "pt" | "da" | "tr" | "el" | "ro" | "sl" | "hr" | "ca" | "is" | "vi", _) => (".", ","),
        ("fr", "ch") => ("\u{202f}", ","),
        ("fr", _) => ("\u{202f}", ","),
        ("ru" | "cs" | "sk" | "pl" | "sv" | "nb" | "no" | "nn" | "fi" | "uk" | "et" | "lv" | "lt" | "hu" | "bg", _) => ("\u{a0}", ","),
        _ => (",", "."),
    };
    let places = if decimals >= 0 { decimals.min(20) as usize } else { 3 };
    let text = fixed_text(v.abs(), places);
    let (whole, part) = text.split_once('.').unwrap_or((text.as_str(), ""));
    let indian = region == "in" && matches!(language, "en" | "hi" | "bn" | "ta" | "te" | "mr" | "gu" | "kn" | "ml");
    // Grouping begins at five digits where the place says so (es, pl).
    let least = if matches!(language, "es" | "pl") { 5 } else { 4 };
    let mut grouped = String::new();
    let n = whole.len();
    for (i, c) in whole.chars().enumerate() {
        let left = n - i;
        let at_break = if indian { left == 3 || (left > 3 && (left - 3) % 2 == 0) } else { left % 3 == 0 };
        if i > 0 && at_break && n >= least {
            grouped.push_str(group);
        }
        grouped.push(c);
    }
    let mut part = part.to_string();
    if decimals < 0 {
        while part.ends_with('0') {
            part.pop();
        }
    }
    let negative = v < 0.0 && text.bytes().any(|b| (b'1'..=b'9').contains(&b));
    let sign = if negative { "-" } else { "" };
    if part.is_empty() {
        format!("{sign}{grouped}")
    } else {
        format!("{sign}{grouped}{point}{part}")
    }
}

fn trimmed(s: &[u16]) -> &[u16] {
    let from = s.iter().position(|&u| !crate::qchar::is_space(u)).unwrap_or(s.len());
    let to = s.iter().rposition(|&u| !crate::qchar::is_space(u)).map_or(from, |i| i + 1);
    &s[from..to]
}

/// The number a piece of text stands for, as Number() reads it: all of it, or NaN.
pub fn number_of_text(text: &[u16]) -> f64 {
    let t = String::from_utf16_lossy(trimmed(text));
    if t.is_empty() {
        return 0.0;
    }
    match t.as_str() {
        "Infinity" | "+Infinity" => return f64::INFINITY,
        "-Infinity" => return f64::NEG_INFINITY,
        _ => {}
    }
    match t.parse::<f64>() {
        // Too large for a double: it does not read.
        Ok(v) if v.is_infinite() && t.bytes().any(|b| b.is_ascii_digit()) => f64::NAN,
        Ok(v) => v,
        Err(_) => f64::NAN,
    }
}

/// The number a piece of text starts with, as parseFloat() and parseInt() read it.
fn leading_number(text: &[u16], whole: bool) -> f64 {
    let t: Vec<u8> = text.iter().map(|&u| if u < 128 { u as u8 } else { 0x80 }).collect();
    let digit = |i: usize| t.get(i).is_some_and(u8::is_ascii_digit);
    let digits = |mut i: usize| {
        while digit(i) {
            i += 1;
        }
        i
    };
    let mut start = 0;
    while t.get(start).is_some_and(|b| matches!(b, 9..=13 | 32)) {
        start += 1;
    }
    let mut at = start;
    if matches!(t.get(at), Some(b'+' | b'-')) {
        at += 1;
    }
    let end = if digit(at) {
        let mut end = digits(at);
        if !whole {
            if t.get(end) == Some(&b'.') {
                end = digits(end + 1);
            }
            end = exponent(&t, end);
        }
        end
    } else if !whole && t.get(at) == Some(&b'.') && digit(at + 1) {
        exponent(&t, digits(at + 1))
    } else if !whole && t[at.min(t.len())..].starts_with(b"Infinity") {
        at + 8
    } else {
        return f64::NAN;
    };
    number_of_text(&text[start..end])
}

/// The end of an exponent standing at `at`, or `at` when none does.
fn exponent(t: &[u8], at: usize) -> usize {
    if !matches!(t.get(at), Some(b'e' | b'E')) {
        return at;
    }
    let mut k = at + 1;
    if matches!(t.get(k), Some(b'+' | b'-')) {
        k += 1;
    }
    if !t.get(k).is_some_and(u8::is_ascii_digit) {
        return at;
    }
    while t.get(k).is_some_and(u8::is_ascii_digit) {
        k += 1;
    }
    k
}

/// A colour from HSL to RGB, or back, each part 0..1.
fn hsl_colour(v: [f64; 3], to_rgb: bool) -> [f64; 3] {
    if to_rgb {
        let (h, s, l) = (v[0] - v[0].floor(), clamp(v[1], 0.0, 1.0), clamp(v[2], 0.0, 1.0));
        let q = if l < 0.5 { l * (1.0 + s) } else { l + s - l * s };
        let p = 2.0 * l - q;
        let part = |t: f64| {
            let t = t - t.floor();
            if t < 1.0 / 6.0 {
                p + (q - p) * 6.0 * t
            } else if t < 0.5 {
                q
            } else if t < 2.0 / 3.0 {
                p + (q - p) * (2.0 / 3.0 - t) * 6.0
            } else {
                p
            }
        };
        return [part(h + 1.0 / 3.0), part(h), part(h - 1.0 / 3.0)];
    }
    let (red, green, blue) = (v[0], v[1], v[2]);
    let hi = larger(larger(red, green), blue);
    let lo = smaller(smaller(red, green), blue);
    let l = (hi + lo) / 2.0;
    let (mut h, mut s) = (0.0, 0.0);
    if hi > lo {
        let d = hi - lo;
        s = if l > 0.5 { d / (2.0 - hi - lo) } else { d / (hi + lo) };
        h = if hi == red {
            (green - blue) / d + if green < blue { 6.0 } else { 0.0 }
        } else if hi == green {
            (blue - red) / d + 2.0
        } else {
            (red - green) / d + 4.0
        };
        h /= 6.0;
    }
    [h, s, l]
}

/// hexToRgb (After Effects'): "#RRGGBB" as [red, green, blue, 1], each 0..1,
/// "#RRGGBBAA" with its alpha; "0x" in place of "#", or neither, and the short
/// "#RGB" and "#RGBA" read too. None for anything else.
fn hex_colour(written: &[u16]) -> Option<[f64; 4]> {
    let text = String::from_utf16(written).ok()?;
    let text = text.trim();
    let digits = text.strip_prefix('#').or_else(|| text.strip_prefix("0x")).or_else(|| text.strip_prefix("0X")).unwrap_or(text);
    if !digits.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let value = |pair: &str| u8::from_str_radix(pair, 16).ok().map(|v| f64::from(v) / 255.0);
    let doubled = |c: char| value(&format!("{c}{c}"));
    let mut rgba = [0.0, 0.0, 0.0, 1.0];
    match digits.len() {
        6 | 8 => {
            for (i, part) in rgba.iter_mut().enumerate().take(digits.len() / 2) {
                *part = value(&digits[i * 2..i * 2 + 2])?;
            }
        }
        3 | 4 => {
            for (part, c) in rgba.iter_mut().zip(digits.chars()) {
                *part = doubled(c)?;
            }
        }
        _ => return None,
    }
    Some(rgba)
}

/// Whether a value names a property, and is what that reads as only when asked.
fn refers(v: &Value) -> bool {
    v.kind == PROP_REF || v.kind == SELF_PROP
}

/// What a reference held by a variable read as when it was last asked: kept
/// in the reference itself, `size` its parts, -1 a lone number, 0 not asked.
fn read_before(v: &Value) -> Option<Value> {
    match v.size {
        0 => None,
        -1 => Some(Value::number(v.n)),
        size => Some(Value { kind: ARRAY, size, a: v.a, ..Value::default() }),
    }
}

/// The ways keys are looped, by what they are called.
const LOOPS: [(&str, i32); 4] =
    [("loopOut", g::LOOP_OUT), ("loopIn", g::LOOP_IN), ("loopOutDuration", g::LOOP_OUT_DURATION), ("loopInDuration", g::LOOP_IN_DURATION)];

fn as_number(v: &Value) -> Option<f64> {
    if v.kind == NUMBER {
        return Some(v.n);
    }
    if v.kind == ARRAY && v.size > 0 {
        return Some(v.a[0]);
    }
    None
}

/// A name for a message, put into words only when there is one.
#[derive(Clone, Copy)]
enum Name {
    /// A word: an operator, or one of the program's own names.
    Word(i32),
    /// A piece of the program's text.
    Text(u32, u32),
    /// "Math." and a piece of the program's text.
    Math(u32, u32),
    Fixed(&'static str),
}

/// An ASCII word as UTF-16 in a buffer of the caller's: no allocation.
fn ascii<'b>(word: &str, buffer: &'b mut [u16; 32]) -> &'b [u16] {
    for (to, from) in buffer.iter_mut().zip(word.bytes()) {
        *to = u16::from(from);
    }
    &buffer[..word.len().min(32)]
}

// ---- the walk ------------------------------------------------------------------------

struct Run<'a> {
    program: &'a Program,
    facts: Facts,
    mode: Mode<'a>,
    host: &'a mut dyn Host,
    locals: Vec<Value>,
    seed: u32,
    timeless: bool,
    random_calls: i32,
    owner_seed: Option<u32>,
    failed: bool,
    error: Vec<u16>,
    flow: Flow,
    /// What a function's return gave, until its call takes it.
    returned: Value,
    steps: u64,
    calls: u32,
    /// How many times posterizeTime has moved the run.
    moves: u32,
}

/// Walks the statements and gives the last value one of them left, or why not.
fn walk<'a>(program: &'a Program, facts: Facts, mode: Mode<'a>, host: &'a mut dyn Host) -> (Run<'a>, Value) {
    let seed = match mode {
        // Each letter draws random numbers of its own, until seedRandom() says otherwise.
        Mode::Selector { index, .. } => (trunc_i64(index) as u32).wrapping_mul(2654435761).wrapping_add(0x7e1ec7),
        _ => 0,
    };
    let mut c = Run {
        program,
        facts,
        mode,
        host,
        locals: vec![Value::default(); program.locals.max(0) as usize],
        seed,
        timeless: false,
        random_calls: 0,
        owner_seed: None,
        failed: false,
        error: Vec::new(),
        flow: Flow::On,
        returned: Value::default(),
        steps: 0,
        calls: 0,
        moves: 0,
    };
    let mut last = Value::none();
    for &s in &program.statements {
        let v = c.evaluate(s);
        if c.failed {
            break;
        }
        if !v.is_none() {
            last = v;
        }
        // A return outside every function ends the expression with its value.
        if c.flow == Flow::Return {
            last = std::mem::take(&mut c.returned);
            break;
        }
        c.flow = Flow::On;
    }
    let last = if c.failed { Value::default() } else { c.realise(last) };
    (c, last)
}

/// The outcome: the number the expression ends in (not yet in the property's
/// own units), or why there is none.
pub fn run(program: &Program, facts: Facts, host: &mut dyn Host) -> Result<f64, Vec<u16>> {
    let (c, last) = walk(program, facts, Mode::Property, host);
    if c.failed {
        return Err(c.error);
    }
    let mut got = None;
    if last.kind == NUMBER {
        got = Some(last.n);
    } else if last.kind == ARRAY && last.size > 0 {
        let d = if c.facts.dimension >= 0 && c.facts.dimension < last.size { c.facts.dimension } else { 0 };
        got = Some(last.a[d as usize]);
    }
    match got {
        Some(v) if v.is_finite() => Ok(v),
        Some(_) => Err(words("the result is not a finite number")),
        None => Err(words("the expression does not end in a number")),
    }
}

/// A Source Text expression: the text it ends in, or why there is none.
pub fn run_text(program: &Program, facts: Facts, own: &[u16], host: &mut dyn Host) -> Result<Vec<u16>, Vec<u16>> {
    let facts = Facts { dimension: -1, group0: -1, self_slot: 977, ..facts };
    let (mut c, last) = walk(program, facts, Mode::Text(own), host);
    if c.failed {
        return Err(c.error);
    }
    match (last.kind != UNDEFINED).then(|| c.as_text(&last)).flatten() {
        Some(text) => Ok(text),
        None => Err(words("the expression does not end in text or a number")),
    }
}

/// A Text Animation's Range Amount for one letter, word or line.
pub fn run_selector(program: &Program, facts: Facts, index: f64, total: f64, value: f64, host: &mut dyn Host) -> Result<f64, Vec<u16>> {
    let facts = Facts { dimension: -1, group0: -1, self_slot: 977, ..facts };
    let (c, last) = walk(program, facts, Mode::Selector { index, total, value }, host);
    if c.failed {
        return Err(c.error);
    }
    let got = if last.kind == NUMBER {
        Some(last.n)
    } else if last.kind == ARRAY && last.size > 0 {
        Some(last.a[0])
    } else {
        None
    };
    match got {
        Some(v) if v.is_finite() => Ok(v),
        Some(_) => Err(words("the result is not a finite number")),
        None => Err(words("the Amount does not end in a number")),
    }
}

impl<'a> Run<'a> {
    fn fail(&mut self, why: Vec<u16>) -> Value {
        if !self.failed {
            self.failed = true;
            self.error = why;
        }
        Value::default()
    }
    fn fail_with(&mut self, why: &str) -> Value {
        if self.failed {
            return Value::default();
        }
        self.fail(words(why))
    }
    /// Fails with `before`, the name, `after` -- the words made only when they are kept.
    fn fail_named(&mut self, before: &str, name: Name, after: &str) -> Value {
        if self.failed {
            return Value::default();
        }
        let name = self.name_text(name);
        self.fail(quoted(before, &name, after))
    }
    fn name_text(&self, name: Name) -> Vec<u16> {
        match name {
            Name::Word(w) => crate::expr::word(w as usize).map(words).unwrap_or_default(),
            Name::Text(start, length) => self.program.text[start as usize..(start + length) as usize].to_vec(),
            Name::Math(start, length) => {
                [&words("Math.")[..], &self.program.text[start as usize..(start + length) as usize]].concat()
            }
            Name::Fixed(text) => words(text),
        }
    }
    /// A node's name for messages and calls.
    fn name_of(n: &Node) -> Name {
        if n.word >= 0 {
            Name::Word(n.word)
        } else {
            Name::Text(n.text, n.text_length)
        }
    }
    fn piece(&self, n: &Node) -> &'a [u16] {
        &self.program.text[n.text as usize..(n.text + n.text_length) as usize]
    }
    fn truthy(&self, v: &Value) -> bool {
        match v.kind {
            NUMBER => v.n != 0.0 && !v.n.is_nan(),
            TEXT => !v.text(self.program).is_empty(),
            UNDEFINED => false,
            _ => true,
        }
    }
    fn seed_of_owner(&mut self) -> u32 {
        match self.owner_seed {
            Some(seed) => seed,
            None => {
                let seed = self.host.owner_seed();
                self.owner_seed = Some(seed);
                seed
            }
        }
    }
    /// One more round of a loop or one more call: past what an expression may
    /// take, it stops and says why.
    fn tick(&mut self) -> bool {
        self.steps += 1;
        if self.steps > STEPS {
            self.fail_with("a loop or a function runs too long: is there one that never ends?");
            return false;
        }
        true
    }

    /// A while, a do while or a for, run until its condition fails, a break,
    /// a return or the most rounds an expression may take; its value the last
    /// its body left.
    fn run_loop(&mut self, n: &Node) -> Value {
        let program = self.program;
        let (body, condition, step, first_asks) = match n.op {
            OP_WHILE => (n.b, n.a, -1, true),
            OP_DO => (n.a, n.b, -1, false),
            _ => {
                // A for: its start once, first.
                if n.a >= 0 {
                    let _ = self.evaluate(n.a);
                    if self.failed {
                        return Value::default();
                    }
                }
                (program.kids_of(n).first().copied().unwrap_or(-1), n.b, n.c, true)
            }
        };
        let mut last = Value::none();
        let mut asks = first_asks;
        loop {
            if !self.tick() {
                return Value::default();
            }
            if asks && condition >= 0 {
                let c = self.evaluate_real(condition);
                if self.failed {
                    return Value::default();
                }
                if !self.truthy(&c) {
                    break;
                }
            }
            asks = true;
            let v = self.evaluate(body);
            if self.failed {
                return Value::default();
            }
            if !v.is_none() {
                last = v;
            }
            match self.flow {
                Flow::Break => {
                    self.flow = Flow::On;
                    break;
                }
                Flow::Return => return Value::none(),
                Flow::Continue => self.flow = Flow::On,
                Flow::On => {}
            }
            if step >= 0 {
                let _ = self.evaluate(step);
                if self.failed {
                    return Value::default();
                }
            }
        }
        last
    }

    /// A switch: from the case whose value is the one switched on (or else
    /// the default) on through the cases after it, until a break.
    fn run_switch(&mut self, n: &Node) -> Value {
        let program = self.program;
        let on = self.evaluate_real(n.a);
        if self.failed {
            return Value::default();
        }
        let cases = program.kids_of(n);
        let mut from = None;
        for (k, &c) in cases.iter().enumerate() {
            let case = program.nodes[c as usize];
            if case.a < 0 {
                continue;
            }
            let v = self.evaluate_real(case.a);
            if self.failed {
                return Value::default();
            }
            if self.alike(&on, &v) {
                from = Some(k);
                break;
            }
        }
        let from = from.or_else(|| cases.iter().position(|&c| program.nodes[c as usize].a < 0));
        let mut last = Value::none();
        if let Some(from) = from {
            'cases: for &c in &cases[from..] {
                for &s in program.kids_of(&program.nodes[c as usize]) {
                    let v = self.evaluate(s);
                    if self.failed {
                        return Value::default();
                    }
                    if !v.is_none() {
                        last = v;
                    }
                    match self.flow {
                        Flow::On => {}
                        Flow::Break => {
                            self.flow = Flow::On;
                            break 'cases;
                        }
                        _ => break 'cases,
                    }
                }
            }
        }
        last
    }

    /// Whether two values are the same, as a switch's case asks: texts by
    /// their letters, numbers by their value.
    fn alike(&self, a: &Value, b: &Value) -> bool {
        let program = self.program;
        match (a.kind, b.kind) {
            (TEXT, TEXT) => a.text(program) == b.text(program),
            (NUMBER, NUMBER) => a.n == b.n,
            _ => false,
        }
    }

    /// A function the expression declares, called: its parameters set from
    /// what it is handed (undefined past them), its own variables fresh and
    /// those of the call it is inside kept aside; its value what it returns.
    fn call_user(&mut self, index: usize, args: &[Value]) -> Value {
        let program = self.program;
        let Some(f) = program.functions.get(index) else {
            return self.fail_with("that function is not there");
        };
        if f.body < 0 {
            return self.fail(quoted("\"", &f.name, "\" is never written out"));
        }
        if self.calls >= CALLS {
            return self.fail_with("functions call one another too deeply");
        }
        if !self.tick() {
            return Value::default();
        }
        let slots = (f.slots.start.max(0) as usize).min(self.locals.len())..(f.slots.end.max(0) as usize).min(self.locals.len());
        let kept: Vec<Value> = self.locals[slots.clone()].to_vec();
        for slot in slots.clone() {
            self.locals[slot] = Value::default();
        }
        for (k, &p) in f.params.iter().enumerate() {
            if let Some(slot) = self.locals.get_mut(p as usize) {
                *slot = args.get(k).cloned().unwrap_or_default();
            }
        }
        self.calls += 1;
        let moves = self.moves;
        let _ = self.evaluate(f.body);
        self.calls -= 1;
        let result = if self.flow == Flow::Return { std::mem::take(&mut self.returned) } else { Value::default() };
        self.flow = Flow::On;
        self.locals[slots].clone_from_slice(&kept);
        if self.moves != moves {
            self.read_again();
        }
        if self.failed {
            return Value::default();
        }
        result
    }

    /// smooth(width, samples, t): the value averaged over `samples` moments
    /// spread evenly across `width` seconds about `t`, a box filter -- each
    /// moment read by `at`, in seconds.
    fn smoothed(&mut self, args: &[Value], seconds: f64, name: Name, at: &mut dyn FnMut(&mut Self, f64) -> Value) -> Value {
        let num = |i: usize, fallback: f64| args.get(i).and_then(as_number).unwrap_or(fallback);
        let width = num(0, 0.2).max(0.0);
        let samples = num(1, 5.0).round().clamp(1.0, 256.0) as i32;
        let middle = num(2, seconds);
        let mut total: Option<Value> = None;
        for k in 0..samples {
            let when = if samples == 1 { middle } else { middle - width / 2.0 + width * f64::from(k) / f64::from(samples - 1) };
            let v = at(self, when);
            if self.failed {
                return Value::default();
            }
            total = Some(match total {
                None => v,
                Some(t) => self.combine(&t, &v, |a, b| a + b, name),
            });
        }
        let total = total.unwrap_or_default();
        self.each(&total, |x| x / f64::from(samples), name)
    }

    fn realise(&mut self, v: Value) -> Value {
        if refers(&v) {
            if let Some(read) = read_before(&v) {
                return read;
            }
        }
        match v.kind {
            PROP_REF => self.host.read_property(&v, self.facts.comp_frame),
            SELF_PROP => self.own_value(self.facts.frame),
            _ => v,
        }
    }
    /// What a variable reads as. One that holds a property keeps what it read
    /// for the next time: a layer that follows another, which follows another,
    /// would otherwise ask twice as often at every step.
    fn local(&mut self, slot: usize) -> Value {
        let held = self.locals[slot].clone();
        if !refers(&held) {
            return held;
        }
        let read = self.realise(held);
        let kept = &mut self.locals[slot];
        match read.kind {
            NUMBER => (kept.n, kept.size) = (read.n, -1),
            ARRAY => (kept.a, kept.size) = (read.a, read.size),
            _ => {}
        }
        read
    }
    /// The run stands at another moment: what properties read as is asked anew.
    fn read_again(&mut self) {
        for v in self.locals.iter_mut().filter(|v| refers(v)) {
            v.size = 0;
        }
    }
    /// This property's own value at a layer frame, before the expression.
    fn own_value(&mut self, frame: f64) -> Value {
        match self.mode {
            Mode::Selector { value, .. } => Value::number(value),
            Mode::Text(own) => Value::text_of(own),
            Mode::Property => self.host.own_value(frame),
        }
    }
    /// Whether the run has a property of its own, with keys and a number.
    fn has_property(&self) -> bool {
        matches!(self.mode, Mode::Property)
    }
    /// What a value reads as when it is joined into text, as JavaScript joins it.
    fn as_text(&mut self, v: &Value) -> Option<Vec<u16>> {
        match v.kind {
            TEXT => Some(v.text(self.program).to_vec()),
            NUMBER => Some(words(&number_text(v.n))),
            ARRAY => Some(words(&v.a[..v.size as usize].iter().map(|&x| number_text(x)).collect::<Vec<_>>().join(","))),
            UNDEFINED => Some(words("undefined")),
            DATA => self.host.data_text(v),
            _ => None,
        }
    }
    /// "+" and "+=": text joined when either side is text, numbers added otherwise.
    fn plus(&mut self, x: &Value, y: &Value, op: Name) -> Value {
        if x.kind == TEXT || y.kind == TEXT {
            let (a, b) = (self.as_text(x), self.as_text(y));
            let (Some(mut a), Some(b)) = (a, b) else {
                return self.fail_named("\"", op, "\" joins text to text, numbers and arrays");
            };
            a.extend(b);
            return Value::text_of(&a);
        }
        self.combine(x, y, |a, b| a + b, op)
    }
    fn answered(&mut self, got: Result<Value, Vec<u16>>) -> Value {
        match got {
            Ok(v) => v,
            Err(why) => self.fail(why),
        }
    }
    /// How long an array is, or how big a number.
    fn magnitude(&mut self, v: &Value, what: Name) -> Value {
        if v.kind == NUMBER {
            return Value::number(v.n.abs());
        }
        if v.kind != ARRAY {
            return self.fail_named("", what, " needs numbers or an array");
        }
        let mut s = 0.0;
        for d in 0..v.size as usize {
            s += v.a[d] * v.a[d];
        }
        Value::number(s.sqrt())
    }

    fn evaluate_real(&mut self, index: i32) -> Value {
        let node = &self.program.nodes[index as usize];
        if node.op == OP_LOCAL {
            return self.local(node.slot as usize);
        }
        let v = self.evaluate(index);
        self.realise(v)
    }

    /// Arithmetic on numbers and arrays alike: an array with a number takes
    /// the number to every part, two arrays go part by part.
    fn combine(&mut self, x: &Value, y: &Value, mut f: impl FnMut(f64, f64) -> f64, op: Name) -> Value {
        if x.kind == NUMBER && y.kind == NUMBER {
            return Value::number(f(x.n, y.n));
        }
        if (x.kind == ARRAY || x.kind == NUMBER) && (y.kind == ARRAY || y.kind == NUMBER) {
            let size = (if x.kind == ARRAY { x.size } else { 0 }).max(if y.kind == ARRAY { y.size } else { 0 });
            let mut r = Value { kind: ARRAY, size, ..Value::default() };
            for d in 0..size as usize {
                let a = if x.kind == NUMBER { x.n } else if (d as i32) < x.size { x.a[d] } else { 0.0 };
                let b = if y.kind == NUMBER { y.n } else if (d as i32) < y.size { y.a[d] } else { 0.0 };
                r.a[d] = f(a, b);
            }
            return r;
        }
        self.fail_named("\"", op, "\" needs numbers or arrays on both sides")
    }
    fn each(&mut self, x: &Value, f: impl Fn(f64) -> f64, what: Name) -> Value {
        if x.kind == NUMBER {
            return Value::number(f(x.n));
        }
        if x.kind == ARRAY {
            let mut r = x.clone();
            for d in 0..r.size as usize {
                r.a[d] = f(r.a[d]);
            }
            return r;
        }
        self.fail_named("", what, " needs a number")
    }

    fn evaluate(&mut self, index: i32) -> Value {
        if self.failed || index < 0 {
            return Value::default();
        }
        let program = self.program;
        let n = program.nodes[index as usize];
        match n.op {
            OP_NUM => Value::number(n.num),
            OP_STR => Value { kind: TEXT, text: Str::Program(n.text, n.text_length), ..Value::default() },
            OP_LOCAL => self.locals[n.slot as usize].clone(),
            OP_GLOBAL => match n.slot {
                g::TIME => Value::number(self.facts.comp_frame / self.facts.fps),
                g::VALUE => self.own_value(self.facts.frame),
                g::INDEX => Value::number(f64::from(self.facts.owner_index + 1)),
                g::IN_POINT => {
                    Value::number((if self.facts.has_owner != 0 { self.facts.owner_start } else { 0.0 }) / self.facts.fps)
                }
                g::OUT_POINT => Value::number(
                    (if self.facts.has_owner != 0 { self.facts.owner_start + self.facts.owner_duration } else { 0.0 })
                        / self.facts.fps,
                ),
                g::THIS_LAYER => Value::of(LAYER_REF, -2),
                g::TRANSFORM => Value::of(TRANSFORM_REF, -2),
                g::THIS_COMP => Value::of(COMP, -1),
                g::THIS_PROPERTY => Value::of(SELF_PROP, -1),
                g::MATH_OBJ => Value::of(MATH, -1),
                g::TRUE => Value::number(1.0),
                g::FALSE => Value::number(0.0),
                g::UNDEFINED => Value::default(),
                g::MARKER => Value::of(MARKERS, -2),
                g::NUM_KEYS => Value::number(self.host.key_count(&Value::of(SELF_PROP, -1)) as f64),
                g::TEXT_INDEX | g::TEXT_TOTAL | g::SELECTOR_VALUE => {
                    let Mode::Selector { index, total, value } = self.mode else {
                        return self.fail_named("", Name::Word(n.word), " is known only in a Text Animation's Range Amount");
                    };
                    Value::number(match n.slot {
                        g::TEXT_INDEX => index,
                        g::TEXT_TOTAL => total,
                        _ => value,
                    })
                }
                g::POSITION..=g::Y_ROTATION | g::ORIENTATION => {
                    let word = crate::expr::word(n.word as usize).unwrap_or("");
                    let mut buffer = [0u16; 32];
                    let name = ascii(if word == "zRotation" { "rotation" } else { word }, &mut buffer);
                    self.member(&Value::of(LAYER_REF, -2), name)
                }
                _ => self.fail_named("\"", Name::Word(n.word), "\" is a function: it needs ( ) after it"),
            },
            OP_MEMBER => {
                let object = self.evaluate(n.a);
                if self.failed {
                    return Value::default();
                }
                let name = self.piece(&n);
                self.member(&object, name)
            }
            OP_INDEX => {
                let object = self.evaluate_real(n.a);
                // A data file's list by a number, its record by a name.
                if object.kind == DATA {
                    let which = self.evaluate_real(n.b);
                    if self.failed {
                        return Value::default();
                    }
                    if which.kind != TEXT && as_number(&which).is_none() {
                        return self.fail_with("data is indexed by a number or a name");
                    }
                    return match self.host.index(&object, &which) {
                        Some(got) => self.answered(got),
                        None => self.fail_with("only an array or text can be indexed"),
                    };
                }
                let at = self.evaluate_real(n.b);
                let Some(at) = as_number(&at) else {
                    return self.fail_with("an index has to be a number");
                };
                if self.failed {
                    return Value::default();
                }
                let i = lround(at);
                if object.kind == PROP_KEY || object.kind == ARRAY {
                    if i < 0 || i >= object.size {
                        return Value::number(0.0);
                    }
                    return Value::number(object.a[i as usize]);
                }
                if object.kind == NUMBER {
                    return object; // a lone number stands for every part
                }
                if object.kind == TEXT {
                    let text = object.text(program);
                    if i < 0 || i as usize >= text.len() {
                        return Value::default();
                    }
                    let one = [text[i as usize]];
                    return Value::text_of(&one);
                }
                // A path's points() -- or its handles -- one by one: [x, y].
                if object.kind == PATH_LIST {
                    if let Some(got) = self.host.index(&object, &Value::number(f64::from(i))) {
                        return self.answered(got);
                    }
                }
                self.fail_with("only an array or text can be indexed")
            }
            OP_CALL => {
                let kids = program.kids_of(&n);
                let callee = program.nodes[n.a as usize];
                let mut args = Vec::with_capacity(kids.len());
                for &k in kids {
                    // Text and layers stay as they are; a property is read now,
                    // but for the expression's own functions, which may ask it
                    // for more than its value.
                    args.push(if callee.op == OP_USER_FN { self.evaluate(k) } else { self.evaluate_real(k) });
                }
                if self.failed {
                    return Value::default();
                }
                if callee.op == OP_USER_FN {
                    return self.call_user(callee.slot as usize, &args);
                }
                if callee.op == OP_GLOBAL {
                    if callee.slot < g::WIGGLE {
                        return self.fail_named("\"", Name::Word(callee.word), "\" is not a function");
                    }
                    return self.call_function(callee.slot, &args, Name::Word(callee.word));
                }
                if callee.op == OP_MEMBER {
                    let object = self.evaluate(callee.a);
                    if self.failed {
                        return Value::default();
                    }
                    return self.call_method(&object, &callee, &args);
                }
                // effect("Name")("Slider"): what effect() gave, asked for one of its values.
                let called = self.evaluate(n.a);
                if self.failed {
                    return Value::default();
                }
                if called.kind == EFFECT_REF {
                    return self.effect_parameter(&called, &args);
                }
                self.fail_with("only a function can be called")
            }
            OP_UNARY => {
                let v = self.evaluate_real(n.a);
                if self.failed {
                    return Value::default();
                }
                match PUNCTS[n.word as usize] {
                    "!" => Value::number(if self.truthy(&v) { 0.0 } else { 1.0 }),
                    "+" => self.each(&v, |x| x, Name::Word(n.word)),
                    _ => self.each(&v, |x| -x, Name::Word(n.word)),
                }
            }
            OP_BINARY => {
                let x = self.evaluate_real(n.a);
                let y = self.evaluate_real(n.b);
                if self.failed {
                    return Value::default();
                }
                let op = PUNCTS[n.word as usize];
                let name = Name::Word(n.word);
                match op {
                    "+" => return self.plus(&x, &y, name),
                    "-" => return self.combine(&x, &y, |a, b| a - b, name),
                    "*" => return self.combine(&x, &y, |a, b| a * b, name),
                    "/" => return self.combine(&x, &y, |a, b| a / b, name),
                    "%" => return self.combine(&x, &y, |a, b| a % b, name),
                    _ => {}
                }
                let equal = op == "==" || op == "===";
                let unequal = op == "!=" || op == "!==";
                if x.kind == TEXT && y.kind == TEXT {
                    let alike = x.text(program) == y.text(program);
                    if equal {
                        return Value::number(if alike { 1.0 } else { 0.0 });
                    }
                    if unequal {
                        return Value::number(if alike { 0.0 } else { 1.0 });
                    }
                }
                let (Some(a), Some(b)) = (as_number(&x), as_number(&y)) else {
                    return self.fail_named("\"", name, "\" compares numbers");
                };
                let yes = match op {
                    "<" => a < b,
                    ">" => a > b,
                    "<=" => a <= b,
                    ">=" => a >= b,
                    _ if equal => a == b,
                    _ if unequal => a != b,
                    _ => return self.fail_named("\"", name, "\" is not understood"),
                };
                Value::number(if yes { 1.0 } else { 0.0 })
            }
            OP_LOGICAL => {
                let x = self.evaluate_real(n.a);
                if self.failed {
                    return Value::default();
                }
                if PUNCTS[n.word as usize] == "&&" {
                    if self.truthy(&x) {
                        self.evaluate_real(n.b)
                    } else {
                        x
                    }
                } else if self.truthy(&x) {
                    x
                } else {
                    self.evaluate_real(n.b)
                }
            }
            OP_TERNARY => {
                let cond = self.evaluate_real(n.a);
                if self.truthy(&cond) {
                    self.evaluate(n.b)
                } else {
                    self.evaluate(n.c)
                }
            }
            OP_ARRAY => {
                let kids = program.kids_of(&n);
                if kids.len() > 4 {
                    return self.fail_with("an array holds at most four numbers");
                }
                let mut r = Value { kind: ARRAY, size: kids.len() as i32, ..Value::default() };
                for (k, &kid) in kids.iter().enumerate() {
                    let v = self.evaluate_real(kid);
                    let Some(v) = as_number(&v) else {
                        return self.fail_with("an array holds numbers");
                    };
                    r.a[k] = v;
                }
                r
            }
            // A variable given a property holds the property, as JavaScript's
            // does: p.valueAtTime(...) may be asked of it, and p[0] too.
            OP_ASSIGN if PUNCTS[n.word as usize] == "=" => {
                let v = self.evaluate(n.a);
                if self.failed {
                    return Value::default();
                }
                self.locals[n.slot as usize] = v.clone();
                v
            }
            OP_ASSIGN => {
                let v = self.evaluate_real(n.a);
                if self.failed {
                    return Value::default();
                }
                let slot = self.local(n.slot as usize);
                let name = Name::Word(n.word);
                let v = match PUNCTS[n.word as usize] {
                    "+=" => self.plus(&slot, &v, name),
                    "-=" => self.combine(&slot, &v, |a, b| a - b, name),
                    "*=" => self.combine(&slot, &v, |a, b| a * b, name),
                    _ => self.combine(&slot, &v, |a, b| a / b, name),
                };
                self.locals[n.slot as usize] = v.clone();
                v
            }
            OP_SET_PART => {
                let at = self.evaluate_real(n.b);
                let v = self.evaluate_real(n.a);
                if self.failed {
                    return Value::default();
                }
                let (Some(at), Some(v)) = (as_number(&at), as_number(&v)) else {
                    return self.fail_with("a part of an array is set to a number, by its number");
                };
                let mut held = self.local(n.slot as usize);
                if held.kind != ARRAY {
                    return self.fail_with("only an array's parts can be set");
                }
                let i = lround(at);
                if i < 0 || i > held.size || i > 3 {
                    return self.fail_with("an array holds at most four numbers, one after another");
                }
                let part = &mut held.a[i as usize];
                let was = if i < held.size { *part } else { 0.0 };
                *part = match PUNCTS[n.word as usize] {
                    "+=" => was + v,
                    "-=" => was - v,
                    "*=" => was * v,
                    "/=" => was / v,
                    _ => v,
                };
                let now = Value::number(*part);
                held.size = held.size.max(i + 1);
                self.locals[n.slot as usize] = held;
                now
            }
            OP_DECLARE => {
                let v = if n.a >= 0 { self.evaluate(n.a) } else { Value::default() };
                self.locals[n.slot as usize] = v;
                Value::none()
            }
            OP_IF => {
                let cond = self.evaluate_real(n.a);
                if self.truthy(&cond) {
                    return self.evaluate(n.b);
                }
                if n.c >= 0 {
                    return self.evaluate(n.c);
                }
                Value::none()
            }
            OP_BLOCK => {
                let mut last = Value::none();
                for &k in program.kids_of(&n) {
                    let v = self.evaluate(k);
                    if self.failed {
                        return Value::default();
                    }
                    if !v.is_none() {
                        last = v;
                    }
                    if self.flow != Flow::On {
                        break;
                    }
                }
                last
            }
            OP_WHILE | OP_DO | OP_FOR => self.run_loop(&n),
            OP_BREAK => {
                self.flow = Flow::Break;
                Value::none()
            }
            OP_CONTINUE => {
                self.flow = Flow::Continue;
                Value::none()
            }
            OP_RETURN => {
                let v = if n.a >= 0 { self.evaluate(n.a) } else { Value::default() };
                if self.failed {
                    return Value::default();
                }
                self.returned = v;
                self.flow = Flow::Return;
                Value::none()
            }
            OP_FUNCTION => Value::none(),
            OP_USER_FN => {
                let name = program.functions.get(n.slot as usize).map(|f| f.name.clone()).unwrap_or_default();
                self.fail(quoted("\"", &name, "\" is a function: call it, name(...)"))
            }
            OP_SWITCH => self.run_switch(&n),
            OP_CASE => Value::none(),
            _ => self.fail_with("that could not be worked out"),
        }
    }

    fn member(&mut self, object: &Value, name: &[u16]) -> Value {
        let program = self.program;
        match object.kind {
            MATH => {
                if same(name, "PI") {
                    return Value::number(PI);
                }
                if same(name, "E") {
                    return Value::number(1f64.exp());
                }
                if same(name, "SQRT2") {
                    return Value::number(2f64.sqrt());
                }
                if same(name, "LN2") {
                    return Value::number(2f64.ln());
                }
                if same(name, "LN10") {
                    return Value::number(10f64.ln());
                }
            }
            MARKER_KEY => {
                if same(name, "time") {
                    return Value::number(object.n);
                }
                if same(name, "comment") || same(name, "name") || same(name, "label") {
                    return Value::text_of(object.text(program));
                }
                if same(name, "index") {
                    return Value::number(f64::from(object.slot_count));
                }
                if same(name, "duration") {
                    return Value::number(object.a[1]);
                }
                if same(name, "beat") {
                    return Value::number(object.a[0]);
                }
            }
            RECT => {
                for (k, part) in ["left", "top", "width", "height"].iter().enumerate() {
                    if same(name, part) {
                        return Value::number(object.a[k]);
                    }
                }
            }
            PROP_KEY => {
                if same(name, "time") {
                    return Value::number(object.n);
                }
                if same(name, "index") {
                    return Value::number(f64::from(object.slot_count));
                }
                if same(name, "value") {
                    if object.parts[0] == 1 {
                        return Value::number(object.a[0]);
                    }
                    return Value { kind: ARRAY, size: object.size, a: object.a, ..Value::default() };
                }
            }
            PROP_REF | SELF_PROP => {
                if same(name, "value") {
                    return self.realise(object.clone());
                }
                if same(name, "numKeys") {
                    return Value::number(self.host.key_count(object) as f64);
                }
                if same(name, "length") {
                    let read = self.realise(object.clone());
                    if !refers(&read) {
                        return self.member(&read, name);
                    }
                }
            }
            TEXT => {
                if same(name, "length") {
                    return Value::number(object.text(program).len() as f64);
                }
                if same(name, "sourceText") || same(name, "value") {
                    return object.clone();
                }
            }
            ARRAY => {
                if same(name, "length") {
                    return Value::number(f64::from(object.size));
                }
            }
            CONTENT_REF => {
                if same(name, "path") {
                    let mut p = object.clone();
                    p.kind = PATH_REF;
                    p.slot_count = -1;
                    return p;
                }
            }
            _ => match self.host.member(object, name) {
                Ok(Some(v)) => return v,
                Ok(None) => {}
                Err(why) => return self.fail(why),
            },
        }
        if self.failed {
            return Value::default();
        }
        self.fail(quoted("\"", name, "\" is not something that can be asked for here"))
    }

    fn call_method(&mut self, object: &Value, callee: &Node, args: &[Value]) -> Value {
        let name = self.piece(callee);
        let named = Run::name_of(callee);
        // A number's or a piece of text's own methods: toFixed, toUpperCase, padStart...
        const NOT_TEXT: [&str; 11] =
            ["valueAtTime", "loopOut", "loopIn", "loopOutDuration", "loopInDuration", "wiggle", "velocityAtTime", "speedAtTime", "sourceRectAtTime", "key", "nearestKey"];
        if !NOT_TEXT.iter().any(|w| same(name, w)) {
            let own = if refers(object) { self.realise(object.clone()) } else { object.clone() };
            if own.kind == NUMBER || own.kind == TEXT {
                if let Some(result) = self.text_method(&own, name, args) {
                    return result;
                }
            }
        }
        if object.kind == MATH {
            if let Some(&(_, g)) = crate::expr::GLOBALS.iter().find(|(w, _)| same(name, w)) {
                if g >= g::ABS && g < g::HEX_TO_RGB {
                    return self.call_function(g, args, Name::Math(callee.text, callee.text_length));
                }
            }
            return self.fail_named("Math has no \"", named, "\"");
        }
        if object.kind == COMP && same(name, "layer") {
            let got = self.host.comp_layer(args);
            return self.answered(got);
        }
        if object.kind == LAYER_REF && same(name, "effect") {
            if args.is_empty() || args[0].kind != TEXT {
                return self.fail_with("effect() needs the name of an effect or a control");
            }
            return Value { kind: EFFECT_REF, layer: object.layer, text: args[0].text.clone(), ..Value::default() };
        }
        if object.kind == EFFECT_REF && same(name, "param") {
            return self.effect_parameter(object, args);
        }
        let property = refers(object);
        // A property's rate of change, per second, at a time.
        if property && (same(name, "velocityAtTime") || same(name, "speedAtTime")) {
            let speed = same(name, "speedAtTime");
            if object.kind == SELF_PROP {
                return self.call_function(if speed { g::SPEED_AT_TIME } else { g::VELOCITY_AT_TIME }, args, named);
            }
            let fps = self.facts.fps;
            let seconds = args.first().and_then(as_number).unwrap_or(self.facts.comp_frame / fps);
            let h = 1.0 / 16.0;
            let after = self.host.read_property(object, seconds * fps + h);
            let before = self.host.read_property(object, seconds * fps - h);
            let rate = self.combine(&after, &before, |a, b| (a - b) * fps / (2.0 * h), named);
            return if speed { self.magnitude(&rate, named) } else { rate };
        }
        if object.kind == PROP_REF && same(name, "valueAtTime") {
            let seconds = args.first().and_then(as_number).unwrap_or(self.facts.comp_frame / self.facts.fps);
            return self.host.read_property(object, seconds * self.facts.fps);
        }
        if object.kind == SELF_PROP && same(name, "valueAtTime") {
            return self.call_function(g::VALUE_AT_TIME, args, named);
        }
        if object.kind == SELF_PROP && same(name, "smooth") {
            return self.call_function(g::SMOOTH, args, named);
        }
        if object.kind == PROP_REF && same(name, "smooth") {
            let fps = self.facts.fps;
            let seconds = self.facts.comp_frame / fps;
            let reference = object.clone();
            return self.smoothed(args, seconds, named, &mut |me, at| me.host.read_property(&reference, at * fps));
        }
        if let Some(&(_, g)) = LOOPS.iter().find(|(w, _)| property && same(name, w)) {
            if object.kind == SELF_PROP {
                return self.call_function(g, args, named);
            }
            let Some(kind) = self.loop_kind(args, named) else { return Value::default() };
            let amount = args.get(1).and_then(as_number).unwrap_or(0.0);
            let over = (g == g::LOOP_OUT_DURATION || g == g::LOOP_IN_DURATION).then_some(amount.max(0.0) * self.facts.fps);
            let out = g == g::LOOP_OUT || g == g::LOOP_OUT_DURATION;
            if let Some(looped) = self.host.loop_reference(object, &kind, trunc_i32(amount), over, out) {
                return looped;
            }
        }
        if property && same(name, "wiggle") {
            if object.kind == SELF_PROP {
                return self.call_function(g::WIGGLE, args, named);
            }
            let base = self.realise(object.clone());
            return self.wiggled(base, args);
        }
        if (object.kind == LAYER_REF || object.kind == CONTENT_REF) && same(name, "content") {
            return Value { kind: CONTENT_REF, layer: object.layer, ..Value::default() };
        }
        if let Some(got) = self.host.method(object, name, args) {
            return self.answered(got);
        }
        self.fail_named("\"", named, "\" cannot be called here")
    }

    /// The way asked for that keys are looped, "cycle" when none is; none and
    /// a failure for one there is not.
    fn loop_kind(&mut self, args: &[Value], name: Name) -> Option<Vec<u16>> {
        let program = self.program;
        let cycle = [99u16, 121, 99, 108, 101];
        let kind: &[u16] = match args.first() {
            Some(first) if first.kind == TEXT => first.text(program),
            _ => &cycle,
        };
        if same(kind, "cycle") || same(kind, "pingpong") || same(kind, "offset") || same(kind, "continue") {
            return Some(kind.to_vec());
        }
        if !self.failed {
            let why =
                [&self.name_text(name)[..], &words(" knows cycle, pingpong, offset and continue, not \"")[..], kind, &words("\"")[..]].concat();
            self.fail(why);
        }
        None
    }

    /// `base` with wiggle()'s wandering added to each of its parts.
    fn wiggled(&mut self, base: Value, args: &[Value]) -> Value {
        let num = |i: usize, fallback: f64| args.get(i).and_then(as_number).unwrap_or(fallback);
        let seconds = self.facts.comp_frame / self.facts.fps;
        let (freq, amp, amp_mult, t) = (num(0, 1.0), num(1, 0.0), num(3, 0.5), num(4, seconds));
        let octaves = trunc_i32(num(2, 1.0)).clamp(1, 10);
        // Each letter of a Range Amount wanders a way of its own.
        let letter = match self.mode {
            Mode::Selector { index, .. } => Some((trunc_i64(index) as u32).wrapping_add(0x51ec7)),
            _ => None,
        };
        let (seed, group0) = (self.seed_of_owner(), self.facts.group0);
        let wig = |dimension: i32| {
            let (mut sum, mut a, mut f) = (0.0, amp, freq);
            for o in 0..octaves {
                let mut stream = mix(mix(mix(seed, group0.wrapping_add(7) as u32), dimension as u32), o as u32);
                if let Some(letter) = letter {
                    stream = mix(stream, letter);
                }
                sum += smooth_noise(stream, t * f) * a;
                a *= amp_mult;
                f *= 2.0;
            }
            sum
        };
        if base.kind == ARRAY {
            let mut r = base;
            for d in 0..r.size {
                r.a[d as usize] += wig(d);
            }
            return r;
        }
        Value::number(base.n + wig(0))
    }

    /// What JavaScript's own methods do with a number or a piece of text; None
    /// when `name` is none of them.
    fn text_method(&mut self, own: &Value, name: &[u16], args: &[Value]) -> Option<Value> {
        let program = self.program;
        let num = |i: usize, fallback: f64| args.get(i).and_then(as_number).unwrap_or(fallback);
        let mut texts: Vec<Option<Vec<u16>>> = Vec::with_capacity(args.len());
        for v in args {
            texts.push(self.as_text(v));
        }
        let text = |i: usize, fallback: &str| texts.get(i).cloned().flatten().unwrap_or_else(|| words(fallback));
        let is = |word: &str| same(name, word);
        if own.kind == NUMBER {
            let v = own.n;
            if is("toFixed") {
                let digits = trunc_i32(num(0, 0.0)).clamp(0, 100) as usize;
                let made = if !v.is_finite() || v.abs() >= 1e21 { number_text(v) } else { fixed_text(v, digits) };
                return Some(Value::text_of(&words(&made)));
            }
            if is("toString") {
                let radix = trunc_i32(num(0, 10.0));
                let made = if radix != 10 && (2..=36).contains(&radix) && v.is_finite() && v == v.trunc() && v.abs() < 9e15 {
                    radix_text(v as i64, radix as u32)
                } else {
                    number_text(v)
                };
                return Some(Value::text_of(&words(&made)));
            }
            if is("toLocaleString") {
                let tag = String::from_utf16_lossy(&text(0, ""));
                let decimals = if args.len() > 1 { trunc_i32(num(1, -1.0)) } else { -1 };
                return Some(Value::text_of(&words(&locale_number(v, &tag, decimals))));
            }
            if is("valueOf") {
                return Some(own.clone());
            }
            return None;
        }
        let s: Vec<u16> = own.text(program).to_vec();
        let n = s.len() as i64;
        let made = |units: &[u16]| Some(Value::text_of(units));
        // Where slice() and substr() start: counted from the end when below 0.
        let from = |at: f64| -> usize {
            let i = if at.is_finite() { at.trunc() } else if at > 0.0 { n as f64 } else { 0.0 };
            clamp(if i < 0.0 { n as f64 + i } else { i }, 0.0, n as f64) as usize
        };
        let whole = |v: f64| -> usize {
            if v.is_nan() { 0 } else { clamp(v.trunc(), 0.0, n as f64) as usize }
        };
        let find = |needle: &[u16], start: usize| -> Option<usize> {
            if needle.is_empty() {
                return (start <= s.len()).then_some(start);
            }
            (start..=s.len().saturating_sub(needle.len())).find(|&i| s[i..].starts_with(needle))
        };
        let cased = |upper: bool| {
            let t = String::from_utf16_lossy(&s);
            words(&if upper { t.to_uppercase() } else { t.to_lowercase() })
        };
        if is("toUpperCase") || is("toLocaleUpperCase") {
            return made(&cased(true));
        }
        if is("toLowerCase") || is("toLocaleLowerCase") {
            return made(&cased(false));
        }
        if is("trim") {
            return made(trimmed(&s));
        }
        if is("toString") || is("valueOf") {
            return Some(own.clone());
        }
        if is("slice") {
            let a = from(num(0, 0.0));
            let b = if args.len() > 1 { from(num(1, n as f64)) } else { s.len() };
            return made(if b > a { &s[a..b] } else { &[] });
        }
        if is("substring") {
            let mut a = whole(num(0, 0.0));
            let mut b = if args.len() > 1 { whole(num(1, n as f64)) } else { s.len() };
            if a > b {
                std::mem::swap(&mut a, &mut b);
            }
            return made(&s[a..b]);
        }
        if is("substr") {
            let a = from(num(0, 0.0));
            let length = if args.len() > 1 { whole(num(1, n as f64)) } else { s.len() - a };
            return made(&s[a..(a + length).min(s.len())]);
        }
        if is("charAt") {
            let i = num(0, 0.0).trunc();
            return made(if i >= 0.0 && i < n as f64 { &s[i as usize..i as usize + 1] } else { &[] });
        }
        if is("indexOf") {
            let start = whole(num(1, 0.0));
            let at = find(&text(0, "undefined"), start).map_or(-1.0, |i| i as f64);
            return Some(Value::number(at));
        }
        let truth = |yes: bool| Some(Value::number(if yes { 1.0 } else { 0.0 }));
        if is("includes") {
            return truth(find(&text(0, "undefined"), 0).is_some());
        }
        if is("startsWith") {
            return truth(s.starts_with(&text(0, "undefined")));
        }
        if is("endsWith") {
            return truth(s.ends_with(&text(0, "undefined")));
        }
        if is("padStart") || is("padEnd") {
            let wanted = clamp(num(0, 0.0), 0.0, 10000.0) as usize;
            let fill = text(1, " ");
            if wanted <= s.len() || fill.is_empty() {
                return Some(own.clone());
            }
            let mut pad = Vec::new();
            while pad.len() < wanted - s.len() {
                pad.extend_from_slice(&fill);
            }
            pad.truncate(wanted - s.len());
            let joined = if is("padStart") { [&pad[..], &s[..]].concat() } else { [&s[..], &pad[..]].concat() };
            return made(&joined);
        }
        if is("repeat") {
            let times = clamp(num(0, 0.0), 0.0, 10000.0 / (s.len().max(1)) as f64) as usize;
            return made(&s.repeat(times));
        }
        if is("replace") || is("replaceAll") {
            let (needle, with) = (text(0, "undefined"), text(1, "undefined"));
            if is("replaceAll") {
                if needle.is_empty() {
                    return made(&s);
                }
                let mut out = Vec::new();
                let mut i = 0;
                while i < s.len() {
                    if s[i..].starts_with(&needle) {
                        out.extend_from_slice(&with);
                        i += needle.len();
                    } else {
                        out.push(s[i]);
                        i += 1;
                    }
                }
                return made(&out);
            }
            return match find(&needle, 0) {
                None => made(&s),
                Some(at) => made(&[&s[..at], &with[..], &s[at + needle.len()..]].concat()),
            };
        }
        if is("concat") {
            let mut joined = s.clone();
            for i in 0..args.len() {
                joined.extend(text(i, ""));
            }
            return made(&joined);
        }
        None
    }

    fn effect_parameter(&mut self, effect: &Value, args: &[Value]) -> Value {
        match self.host.effect_parameter(effect, args) {
            Ok(v) => v,
            Err(why) => self.fail(why),
        }
    }

    fn draw(&mut self, gauss: bool) -> f64 {
        let owner = self.seed_of_owner();
        let mut h = mix(mix(owner, self.facts.self_slot.wrapping_add(101) as u32), self.seed);
        if !self.timeless {
            h = mix(h, trunc_i64(self.facts.comp_frame.floor()) as u32);
        }
        h = mix(h, self.random_calls as u32);
        self.random_calls = self.random_calls.wrapping_add(1);
        if !gauss {
            return unit_of(h);
        }
        // A Gaussian with most of its draws inside 0..1, as After Effects has it.
        let u1 = larger(1e-9, unit_of(h));
        let u2 = unit_of(mix(h, 0x5bd1e995));
        0.5 + (-2.0 * u1.ln()).sqrt() * (2.0 * PI * u2).cos() / 6.0
    }

    fn call_function(&mut self, g: i32, args: &[Value], name: Name) -> Value {
        let num = |i: usize, fallback: f64| args.get(i).and_then(as_number).unwrap_or(fallback);
        let arg = |i: usize| args.get(i).cloned().unwrap_or_default();
        let seconds = self.facts.comp_frame / self.facts.fps;
        let owner_start = if self.facts.has_owner != 0 { self.facts.owner_start } else { 0.0 };
        match g {
            g::TO_TEXT => {
                let text = match args.first() {
                    Some(first) => self.as_text(first),
                    None => Some(Vec::new()),
                };
                match text {
                    Some(t) => Value::text_of(&t),
                    None => self.fail_with("String() writes text, numbers and arrays"),
                }
            }
            g::TO_NUMBER => {
                let Some(first) = args.first() else { return Value::number(0.0) };
                if first.kind == TEXT {
                    return Value::number(number_of_text(first.text(self.program)));
                }
                Value::number(as_number(first).unwrap_or(f64::NAN))
            }
            g::PARSE_FLOAT | g::PARSE_INT => {
                let text = args.first().and_then(|v| self.as_text(v));
                Value::number(text.map_or(f64::NAN, |t| leading_number(&t, g == g::PARSE_INT)))
            }
            // After Effects' timecode at a frame rate of its own, "0:00:02:15".
            g::TIME_TO_TIMECODE => {
                let t = num(0, seconds);
                if !t.is_finite() {
                    return self.fail_with("timeToTimecode() needs a time");
                }
                let base = i64::from(lround(num(1, 30.0)).clamp(1, 1000));
                let mut frames = trunc_i64((t.abs() * base as f64 + 1e-6).floor());
                let ff = frames % base;
                frames /= base;
                let (ss, mm, hh) = (frames % 60, frames / 60 % 60, frames / 3600);
                let sign = if t < 0.0 { "-" } else { "" };
                let width = if base > 100 { 3 } else { 2 };
                Value::text_of(&words(&format!("{sign}{hh}:{mm:02}:{ss:02}:{ff:0width$}")))
            }
            // From here on the expression is worked out at that many frames a
            // second: time, value, wiggle and random all step.
            g::POSTERIZE_TIME => {
                let rate = num(0, self.facts.fps);
                if !(rate > 0.0) || !rate.is_finite() {
                    return self.fail_with("posterizeTime() needs a frame rate above 0");
                }
                let stepped = (self.facts.comp_frame / self.facts.fps * rate + 1e-6).floor() / rate * self.facts.fps;
                self.facts.frame += stepped - self.facts.comp_frame;
                self.facts.comp_frame = stepped;
                self.host.moved_to(self.facts.frame, self.facts.comp_frame);
                self.moves = self.moves.wrapping_add(1);
                self.read_again();
                Value::none()
            }
            g::VELOCITY_AT_TIME | g::SPEED_AT_TIME => {
                if !self.has_property() {
                    return self.fail_named("", name, " measures a number, and Source Text is text");
                }
                let fps = self.facts.fps;
                let at = num(0, seconds) * fps - owner_start;
                let h = 1.0 / 16.0;
                let after = self.own_value(at + h);
                let before = self.own_value(at - h);
                let rate = self.combine(&after, &before, |a, b| (a - b) * fps / (2.0 * h), name);
                if g == g::SPEED_AT_TIME {
                    self.magnitude(&rate, name)
                } else {
                    rate
                }
            }
            g::NORMALIZE => {
                let size = self.magnitude(&arg(0), name);
                if self.failed {
                    return Value::default();
                }
                self.each(&arg(0), |v| if size.n > 0.0 { v / size.n } else { 0.0 }, name)
            }
            g::DOT => {
                let (a, b) = (arg(0), arg(1));
                if a.kind != ARRAY || b.kind != ARRAY {
                    return self.fail_with("dot needs two arrays");
                }
                let mut s = 0.0;
                for d in 0..a.size.min(b.size) as usize {
                    s += a.a[d] * b.a[d];
                }
                Value::number(s)
            }
            g::CROSS => {
                let (a, b) = (arg(0), arg(1));
                if a.kind != ARRAY || b.kind != ARRAY || a.size < 2 || b.size < 2 {
                    return self.fail_with("cross needs two arrays");
                }
                let (ax, ay, az) = (a.a[0], a.a[1], if a.size > 2 { a.a[2] } else { 0.0 });
                let (bx, by, bz) = (b.a[0], b.a[1], if b.size > 2 { b.a[2] } else { 0.0 });
                Value::array(&[ay * bz - az * by, az * bx - ax * bz, ax * by - ay * bx])
            }
            g::HSL_TO_RGB | g::RGB_TO_HSL => {
                let v = arg(0);
                if v.kind != ARRAY || v.size < 3 {
                    return self.fail_named("", name, " needs [a, b, c] or [a, b, c, alpha]");
                }
                let mut r = v.clone();
                let turned = hsl_colour([v.a[0], v.a[1], v.a[2]], g == g::HSL_TO_RGB);
                r.a[..3].copy_from_slice(&turned);
                r
            }
            g::LOOK_AT => {
                if args.len() < 2 || args[0].kind != ARRAY || args[1].kind != ARRAY {
                    return self.fail_with("lookAt() needs two points: lookAt(fromPoint, atPoint)");
                }
                let part = |which: usize, axis: usize| if (axis as i32) < args[which].size { args[which].a[axis] } else { 0.0 };
                let (dx, dy, dz) = (part(1, 0) - part(0, 0), part(1, 1) - part(0, 1), part(1, 2) - part(0, 2));
                let span = (dx * dx + dy * dy + dz * dz).sqrt();
                if !(span > 1e-12) {
                    return self.fail_with("lookAt() needs two points apart");
                }
                Value::array(&[-clamp(dy / span, -1.0, 1.0).asin() * 180.0 / PI, dx.atan2(dz) * 180.0 / PI, 0.0])
            }
            // The property as it is at a moment that wanders either side of now.
            g::TEMPORAL_WIGGLE => {
                if !self.has_property() {
                    return self.fail_with("temporalWiggle() reads a property at other moments, and this is no property");
                }
                let (freq, amp, amp_mult, t) = (num(0, 1.0), num(1, 0.0), num(3, 0.5), num(4, seconds));
                let octaves = trunc_i32(num(2, 1.0)).clamp(1, 10);
                let (seed, group0) = (self.seed_of_owner(), self.facts.group0);
                let (mut shift, mut reach, mut rate) = (0.0, amp, freq);
                for o in 0..octaves {
                    shift += smooth_noise(mix(mix(seed, group0.wrapping_add(4099) as u32), o as u32), t * rate) * reach;
                    reach *= amp_mult;
                    rate *= 2.0;
                }
                let at = (t + shift) * self.facts.fps - owner_start;
                self.own_value(at)
            }
            g::CONTENT => Value::of(CONTENT_REF, -2),
            g::MASK | g::FOOTAGE | g::KEY | g::NEAREST_KEY => match self.host.function(g, args) {
                Some(got) => self.answered(got),
                None => self.fail_named("\"", name, "\" cannot be called"),
            },
            g::WIGGLE => {
                if let Mode::Text(_) = self.mode {
                    return self.fail_with("wiggle() moves a number, and Source Text is text");
                }
                let base = self.own_value(self.facts.frame);
                self.wiggled(base, args)
            }
            g::REACH => {
                if self.facts.has_owner == 0 {
                    return self.fail_with("reach() turns a layer of a Reach Chain");
                }
                match self.host.reach_turn(self.facts.comp_frame) {
                    Some(turn) => Value::number(turn),
                    None => self.fail_with("this layer is in no Reach Chain (Layer > Reach Chain > Make Reach Chain)"),
                }
            }
            g::SEED_RANDOM => {
                self.seed = trunc_i64(num(0, 0.0)) as u32;
                self.timeless = args.len() > 1 && self.truthy(&args[1]);
                self.random_calls = 0;
                Value::number(0.0)
            }
            g::RANDOM | g::GAUSS_RANDOM => {
                let gauss = g == g::GAUSS_RANDOM;
                if args.is_empty() {
                    return Value::number(self.draw(gauss));
                }
                if args.len() == 1 {
                    let m = &args[0];
                    if m.kind == ARRAY {
                        let mut r = m.clone();
                        for d in 0..r.size as usize {
                            r.a[d] *= self.draw(gauss);
                        }
                        return r;
                    }
                    let scale = num(0, 1.0);
                    return Value::number(scale * self.draw(gauss));
                }
                let (lo, hi) = (&args[0], &args[1]);
                if lo.kind == ARRAY || hi.kind == ARRAY {
                    // A draw for each part, in the order combine goes through them.
                    let mut draws = [0.0; 4];
                    if (lo.kind == ARRAY || lo.kind == NUMBER) && (hi.kind == ARRAY || hi.kind == NUMBER) {
                        let size = (if lo.kind == ARRAY { lo.size } else { 0 }).max(if hi.kind == ARRAY { hi.size } else { 0 });
                        for d in draws.iter_mut().take(size as usize) {
                            *d = self.draw(gauss);
                        }
                    }
                    let mut k = 0;
                    return self.combine(
                        lo,
                        hi,
                        |a, b| {
                            let d = draws[k];
                            k += 1;
                            a + (b - a) * d
                        },
                        Name::Fixed("random"),
                    );
                }
                let (a, b) = (num(0, 0.0), num(1, 1.0));
                Value::number(a + (b - a) * self.draw(gauss))
            }
            g::NOISE => Value::number(smooth_noise(0x2545f491, num(0, 0.0))),
            g::EFFECT => {
                if args.is_empty() || args[0].kind != TEXT {
                    return self.fail_with("effect() needs the name of an effect or a control");
                }
                Value { kind: EFFECT_REF, layer: -2, text: args[0].text.clone(), ..Value::default() }
            }
            g::LINEAR | g::EASE | g::EASE_IN | g::EASE_OUT => {
                let t = num(0, 0.0);
                let (mut t_min, mut t_max) = (0.0, 1.0);
                let (v1, v2) = if args.len() >= 5 {
                    t_min = num(1, 0.0);
                    t_max = num(2, 1.0);
                    (&args[3], &args[4])
                } else if args.len() >= 3 {
                    (&args[1], &args[2])
                } else {
                    return self.fail_named("", name, " needs a time and two values");
                };
                let mut u = if t_max == t_min {
                    if t >= t_max {
                        1.0
                    } else {
                        0.0
                    }
                } else {
                    (t - t_min) / (t_max - t_min)
                };
                u = clamp(u, 0.0, 1.0);
                if g == g::EASE {
                    u = u * u * (3.0 - 2.0 * u);
                } else if g == g::EASE_IN {
                    u = u * u;
                } else if g == g::EASE_OUT {
                    u = 1.0 - (1.0 - u) * (1.0 - u);
                }
                self.combine(v1, v2, |a, b| a + (b - a) * u, name)
            }
            g::CLAMP => {
                let (lo, hi) = (num(1, -1e300), num(2, 1e300));
                let (low, high) = (smaller(lo, hi), larger(lo, hi));
                self.each(&arg(0), |v| clamp(v, low, high), Name::Fixed("clamp"))
            }
            g::LOOP_OUT | g::LOOP_IN | g::LOOP_OUT_DURATION | g::LOOP_IN_DURATION => {
                if !self.has_property() {
                    return self.fail_named("", name, " loops keyframes, and Source Text has none");
                }
                let Some(kind) = self.loop_kind(args, name) else { return Value::default() };
                if g == g::LOOP_OUT_DURATION || g == g::LOOP_IN_DURATION {
                    // A length of time in seconds, After Effects' loopOutDuration.
                    let frames = num(1, 0.0).max(0.0) * self.facts.fps;
                    return Value::number(self.host.loop_value_over(&kind, frames, g == g::LOOP_OUT_DURATION));
                }
                let count = trunc_i32(num(1, 0.0));
                Value::number(self.host.loop_value(&kind, count, g == g::LOOP_OUT))
            }
            g::HEX_TO_RGB => {
                let Some(written) = args.first().filter(|v| v.kind == TEXT).map(|v| v.text(self.program).to_vec()) else {
                    return self.fail_with("hexToRgb needs a colour written in hexadecimal, as \"#FF8800\"");
                };
                match hex_colour(&written) {
                    Some(rgba) => Value::array(&rgba),
                    None => self.fail([&words("hexToRgb cannot read \"")[..], &written[..], &words("\" as a colour: write #RRGGBB or #RRGGBBAA")[..]].concat()),
                }
            }
            g::VALUE_AT_TIME => {
                let at = num(0, seconds) * self.facts.fps - owner_start;
                self.own_value(at)
            }
            g::SMOOTH => {
                let fps = self.facts.fps;
                self.smoothed(args, seconds, name, &mut |me, at| me.own_value(at * fps - owner_start))
            }
            g::DEG_TO_RAD => self.each(&arg(0), |v| v * PI / 180.0, name),
            g::RAD_TO_DEG => self.each(&arg(0), |v| v * 180.0 / PI, name),
            g::TIME_TO_FRAMES => Value::number(num(0, seconds) * num(1, self.facts.fps)),
            g::FRAMES_TO_TIME => Value::number(num(0, self.facts.comp_frame) / num(1, self.facts.fps)),
            g::LENGTH => {
                let mut a = arg(0);
                if args.len() > 1 {
                    a = self.combine(&args[0], &args[1], |x, y| x - y, Name::Fixed("length"));
                }
                if a.kind == NUMBER {
                    return Value::number(a.n.abs());
                }
                if a.kind != ARRAY {
                    return self.fail_with("length needs an array");
                }
                let mut s = 0.0;
                for d in 0..a.size as usize {
                    s += a.a[d] * a.a[d];
                }
                Value::number(s.sqrt())
            }
            g::ADD => self.combine(&arg(0), &arg(1), |a, b| a + b, name),
            g::SUB => self.combine(&arg(0), &arg(1), |a, b| a - b, name),
            g::MUL => self.combine(&arg(0), &arg(1), |a, b| a * b, name),
            g::DIV => self.combine(&arg(0), &arg(1), |a, b| a / b, name),
            g::ABS => self.each(&arg(0), f64::abs, name),
            g::FLOOR => self.each(&arg(0), f64::floor, name),
            g::CEIL => self.each(&arg(0), f64::ceil, name),
            g::ROUND => self.each(&arg(0), |v| (v + 0.5).floor(), name),
            g::TRUNC => self.each(&arg(0), f64::trunc, name),
            g::SQRT => self.each(&arg(0), f64::sqrt, name),
            g::SIN => self.each(&arg(0), f64::sin, name),
            g::COS => self.each(&arg(0), f64::cos, name),
            g::TAN => self.each(&arg(0), f64::tan, name),
            g::ASIN => self.each(&arg(0), f64::asin, name),
            g::ACOS => self.each(&arg(0), f64::acos, name),
            g::ATAN => self.each(&arg(0), f64::atan, name),
            g::EXP => self.each(&arg(0), f64::exp, name),
            g::LOG => self.each(&arg(0), f64::ln, name),
            g::SIGN => self.each(&arg(0), |v| f64::from(i32::from(v > 0.0) - i32::from(v < 0.0)), name),
            g::POW => Value::number(num(0, 0.0).powf(num(1, 1.0))),
            g::ATAN2 => Value::number(num(0, 0.0).atan2(num(1, 1.0))),
            g::HYPOT => {
                let mut s = 0.0;
                for i in 0..args.len() {
                    let v = num(i, 0.0);
                    s += v * v;
                }
                Value::number(s.sqrt())
            }
            g::MIN | g::MAX => {
                if args.is_empty() {
                    return self.fail_named("", name, " needs at least one number");
                }
                let mut r = num(0, 0.0);
                for i in 1..args.len() {
                    r = if g == g::MIN { smaller(r, num(i, r)) } else { larger(r, num(i, r)) };
                }
                Value::number(r)
            }
            _ => self.fail_named("\"", name, "\" cannot be called"),
        }
    }
}
