//! Tokens and the preprocessor: shader_cpu.cpp's `tokenizeLine` and
//! `Preprocessor`, term for term. Bytes are classified as the C library's "C"
//! locale classifies them (the program never sets another): ASCII only.

use super::{fail, R};
use std::collections::{BTreeMap, BTreeSet};

/// How deep macros may expand inside one another, and how deep an #if may
/// nest: past these the C++ ran out of stack. Different on purpose.
const MOST_DEPTH: u32 = 256;
/// How many tokens macros may make in all: a macro doubling its argument,
/// nested, made more than memory holds. Different on purpose.
const MOST_TOKENS: usize = 1_000_000;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tok {
    Ident,
    Int,
    UInt,
    Float,
    Punct,
}

#[derive(Clone, Debug)]
pub struct Token {
    pub kind: Tok,
    /// ASCII: names, numbers and punctuation are nothing else.
    pub text: String,
    pub f: f64,
    pub i: u64,
    pub line: i32,
}

impl Default for Token {
    fn default() -> Self {
        Token { kind: Tok::Punct, text: String::new(), f: 0.0, i: 0, line: 0 }
    }
}

impl Token {
    pub fn is(&self, p: &str) -> bool {
        self.kind == Tok::Punct && self.text == p
    }
}

/// `std::isspace` in the "C" locale.
pub fn space(c: u8) -> bool {
    matches!(c, b' ' | b'\t' | b'\n' | 0x0b | 0x0c | b'\r')
}
fn ident_start(c: u8) -> bool {
    c.is_ascii_alphabetic() || c == b'_'
}
fn ident_char(c: u8) -> bool {
    c.is_ascii_alphanumeric() || c == b'_'
}
fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}
fn find(hay: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.len() > hay.len() {
        return None;
    }
    (0..=hay.len() - needle.len()).find(|&i| &hay[i..i + needle.len()] == needle)
}
fn joined(parts: &[&[u8]]) -> Vec<u8> {
    parts.concat()
}

/// `std::stoull(digits, nullptr, base)` for digits that are all decimal: the
/// longest prefix of the base's digits (at least the first), None past 2^64.
fn stoull(digits: &[u8], base: u64) -> Option<u64> {
    let mut v: u64 = 0;
    for &c in digits {
        let d = match c {
            b'0'..=b'9' => u64::from(c - b'0'),
            b'a'..=b'f' => u64::from(c - b'a' + 10),
            b'A'..=b'F' => u64::from(c - b'A' + 10),
            _ => break,
        };
        if d >= base {
            break;
        }
        v = v.checked_mul(base)?.checked_add(d)?;
    }
    Some(v)
}

/// `std::strtod` of digits the tokenizer took: always a whole number to read.
fn strtod(digits: &[u8]) -> f64 {
    std::str::from_utf8(digits).ok().and_then(|s| s.parse::<f64>().ok()).unwrap_or(0.0)
}

pub fn tokenize_line(s: &[u8], line: i32, out: &mut Vec<Token>) -> R<()> {
    let n = s.len();
    let mut i = 0;
    while i < n {
        let c = s[i];
        if space(c) {
            i += 1;
            continue;
        }
        if ident_start(c) {
            let mut j = i + 1;
            while j < n && ident_char(s[j]) {
                j += 1;
            }
            out.push(Token { kind: Tok::Ident, text: text(&s[i..j]), line, ..Token::default() });
            i = j;
            continue;
        }
        if c.is_ascii_digit() || (c == b'.' && i + 1 < n && s[i + 1].is_ascii_digit()) {
            let mut j = i;
            let mut t = Token { line, ..Token::default() };
            if c == b'0' && j + 1 < n && (s[j + 1] == b'x' || s[j + 1] == b'X') {
                j += 2;
                let start = j;
                while j < n && s[j].is_ascii_hexdigit() {
                    j += 1;
                }
                if j == start {
                    return fail(line, "a hexadecimal number without digits");
                }
                if j - start > 8 {
                    return fail(line, "a hexadecimal number too large for 32 bits");
                }
                t.i = stoull(&s[start..j], 16).unwrap_or(0);
                t.kind = Tok::Int;
                if j < n && (s[j] == b'u' || s[j] == b'U') {
                    t.kind = Tok::UInt;
                    j += 1;
                }
                t.text = text(&s[i..j]);
                out.push(t);
                i = j;
                continue;
            }
            let mut is_float = false;
            while j < n && s[j].is_ascii_digit() {
                j += 1;
            }
            if j < n && s[j] == b'.' {
                is_float = true;
                j += 1;
                while j < n && s[j].is_ascii_digit() {
                    j += 1;
                }
            }
            if j < n && (s[j] == b'e' || s[j] == b'E') {
                let mut k = j + 1;
                if k < n && (s[k] == b'+' || s[k] == b'-') {
                    k += 1;
                }
                if k < n && s[k].is_ascii_digit() {
                    is_float = true;
                    j = k;
                    while j < n && s[j].is_ascii_digit() {
                        j += 1;
                    }
                }
            }
            let digits = &s[i..j];
            if is_float || (j < n && (s[j] == b'f' || s[j] == b'F')) {
                t.kind = Tok::Float;
                t.f = strtod(digits);
                if j < n && (s[j] == b'f' || s[j] == b'F') {
                    j += 1;
                } else if j + 1 < n && (s[j] == b'l' || s[j] == b'L') && (s[j + 1] == b'f' || s[j + 1] == b'F') {
                    j += 2;
                }
            } else {
                t.kind = Tok::Int;
                let parsed = if digits.len() > 1 && digits[0] == b'0' { stoull(digits, 8) } else { stoull(digits, 10) };
                let Some(v) = parsed else {
                    return fail(line, joined(&[b"the number ", digits, b" is too large"]));
                };
                t.i = v;
                if t.i > 0xffff_ffff {
                    return fail(line, joined(&[b"the number ", digits, b" is too large for 32 bits"]));
                }
                if j < n && (s[j] == b'u' || s[j] == b'U') {
                    t.kind = Tok::UInt;
                    j += 1;
                }
            }
            if j < n && ident_char(s[j]) {
                return fail(line, joined(&[b"a number running into a name: ", &s[i..j + 1]]));
            }
            t.text = text(&s[i..j]);
            out.push(t);
            i = j;
            continue;
        }
        const THREE: [&str; 2] = ["<<=", ">>="];
        const TWO: [&str; 20] =
            ["++", "--", "<<", ">>", "<=", ">=", "==", "!=", "&&", "||", "^^", "+=", "-=", "*=", "/=", "%=", "&=", "^=", "|=", "##"];
        let mut t = Token { kind: Tok::Punct, line, ..Token::default() };
        let rest = &s[i..];
        if let Some(p) = THREE.iter().find(|p| rest.starts_with(p.as_bytes())) {
            t.text = (*p).to_string();
            i += 3;
        } else if let Some(p) = TWO.iter().find(|p| rest.starts_with(p.as_bytes())) {
            t.text = (*p).to_string();
            i += 2;
        } else {
            // std::strchr finds the terminating NUL too: a NUL byte is let through.
            if !b"+-*/%<>=!~&|^?:;,.()[]{}#\0".contains(&c) {
                return fail(line, joined(&[b"an unexpected character '", &[c], b"'"]));
            }
            t.text = text(&[c]);
            i += 1;
        }
        out.push(t);
    }
    Ok(())
}

#[derive(Clone, Default)]
struct Macro {
    function: bool,
    params: Vec<String>,
    body: Vec<Token>,
}

struct Cond {
    parent: bool,
    active: bool,
    taken: bool,
    saw_else: bool,
}

#[derive(Default)]
pub struct Preprocessor {
    macros: BTreeMap<String, Macro>,
    depth: u32,
    made: usize,
}

impl Preprocessor {
    pub fn run(&mut self, source: &[u8]) -> R<Vec<Token>> {
        let lines = logical_lines(&strip_comments(source));
        let mut out = Vec::new();
        let mut chunk = Vec::new();
        let mut conds: Vec<Cond> = Vec::new();
        let mut shift: i32 = 0; // what #line moved the numbering by
        for (physical, text) in &lines {
            let physical = *physical;
            let line = physical.wrapping_add(shift);
            let mut k = 0;
            while k < text.len() && space(text[k]) {
                k += 1;
            }
            if k < text.len() && text[k] == b'#' {
                self.flush(&mut chunk, &mut out)?;
                let mut tokens = Vec::new();
                tokenize_line(&text[k + 1..], line, &mut tokens)?;
                if tokens.is_empty() {
                    continue; // a lone '#'
                }
                let directive = tokens[0].text.clone();
                let rest = &tokens[1..];
                let active = conds.last().map_or(true, |c| c.active);
                match directive.as_str() {
                    "if" | "ifdef" | "ifndef" => {
                        let parent = active;
                        let mut value = false;
                        if parent {
                            if directive == "if" {
                                value = self.evaluate_if(rest, line)? != 0;
                            } else {
                                if rest.is_empty() || rest[0].kind != Tok::Ident {
                                    return fail(line, format!("#{directive} without a name"));
                                }
                                value = self.macros.contains_key(&rest[0].text) == (directive == "ifdef");
                            }
                        }
                        conds.push(Cond { parent, active: parent && value, taken: parent && value, saw_else: false });
                    }
                    "elif" => {
                        let Some(c) = conds.last() else { return fail(line, "#elif without #if") };
                        if c.saw_else {
                            return fail(line, "#elif without #if");
                        }
                        let (parent, taken) = (c.parent, c.taken);
                        let value = parent && !taken && self.evaluate_if(rest, line)? != 0;
                        if let Some(c) = conds.last_mut() {
                            c.active = value;
                            c.taken = c.taken || value;
                        }
                    }
                    "else" => {
                        let Some(c) = conds.last_mut() else { return fail(line, "#else without #if") };
                        if c.saw_else {
                            return fail(line, "#else without #if");
                        }
                        c.active = c.parent && !c.taken;
                        c.taken = true;
                        c.saw_else = true;
                    }
                    "endif" => {
                        if conds.pop().is_none() {
                            return fail(line, "#endif without #if");
                        }
                    }
                    _ if !active => {
                        // Inside a part that is left out: nothing else counts.
                    }
                    "define" => self.define(&text[k + 1..], rest, line)?,
                    "undef" => {
                        if rest.is_empty() || rest[0].kind != Tok::Ident {
                            return fail(line, "#undef without a name");
                        }
                        self.macros.remove(&rest[0].text);
                    }
                    "error" => {
                        let at = find(text, b"error").map_or(text.len(), |p| p + 5).min(text.len());
                        return fail(line, joined(&[b"#error ", &text[at..]]));
                    }
                    "line" => {
                        // The next line is numbered as given: a host's wrapper can
                        // make an effect's own lines read from 1.
                        if rest.is_empty() || rest[0].kind != Tok::Int {
                            return fail(line, "#line without a number");
                        }
                        shift = (rest[0].i as i32).wrapping_sub(physical.wrapping_add(1));
                    }
                    "version" | "extension" | "pragma" => {
                        // The card's matter.
                    }
                    _ => return fail(line, format!("an unknown directive #{directive}")),
                }
                continue;
            }
            if !conds.last().map_or(true, |c| c.active) {
                continue;
            }
            tokenize_line(text, line, &mut chunk)?;
        }
        self.flush(&mut chunk, &mut out)?;
        if !conds.is_empty() {
            return fail(lines.last().map_or(1, |l| l.0), "an #if without its #endif");
        }
        Ok(out)
    }

    fn flush(&mut self, chunk: &mut Vec<Token>, out: &mut Vec<Token>) -> R<()> {
        if chunk.is_empty() {
            return Ok(());
        }
        let mut busy = BTreeSet::new();
        self.expand(chunk, out, &mut busy)?;
        chunk.clear();
        Ok(())
    }

    fn define(&mut self, text: &[u8], rest: &[Token], line: i32) -> R<()> {
        if rest.is_empty() || rest[0].kind != Tok::Ident {
            return fail(line, "#define without a name");
        }
        let mut m = Macro::default();
        let name = rest[0].text.clone();
        if name.starts_with("GL_") || name == "defined" {
            return fail(line, format!("#define of a reserved name {name}"));
        }
        let mut body_start = 1;
        // A function-like macro has its '(' right against its name.
        let mut at = find(text, b"define").map_or(5, |p| p + 6).min(text.len());
        while at < text.len() && space(text[at]) {
            at += 1;
        }
        if rest.len() > 1
            && rest[1].is("(")
            && text[at..].starts_with(name.as_bytes())
            && text.len() > at + name.len()
            && text[at + name.len()] == b'('
        {
            m.function = true;
            let mut k = 2;
            if k < rest.len() && rest[k].is(")") {
                k += 1;
            } else {
                loop {
                    if k >= rest.len() || rest[k].kind != Tok::Ident {
                        return fail(line, format!("a bad parameter list in #define {name}"));
                    }
                    m.params.push(rest[k].text.clone());
                    k += 1;
                    if k < rest.len() && rest[k].is(",") {
                        k += 1;
                        continue;
                    }
                    if k < rest.len() && rest[k].is(")") {
                        k += 1;
                        break;
                    }
                    return fail(line, format!("a bad parameter list in #define {name}"));
                }
            }
            body_start = k;
        }
        m.body = rest[body_start.min(rest.len())..].to_vec();
        if m.body.iter().any(|t| t.is("##") || t.is("#")) {
            return fail(line, "# and ## are not supported in #define");
        }
        self.macros.insert(name, m);
        Ok(())
    }

    fn push(&mut self, out: &mut Vec<Token>, t: Token) -> R<()> {
        self.made += 1;
        if self.made > MOST_TOKENS {
            return fail(t.line, "macros that make more than a million tokens");
        }
        out.push(t);
        Ok(())
    }

    fn expand(&mut self, input: &[Token], out: &mut Vec<Token>, busy: &mut BTreeSet<String>) -> R<()> {
        self.depth += 1;
        let result = self.expand_in(input, out, busy);
        self.depth -= 1;
        result
    }

    fn expand_in(&mut self, input: &[Token], out: &mut Vec<Token>, busy: &mut BTreeSet<String>) -> R<()> {
        if self.depth > MOST_DEPTH {
            let line = input.first().map_or(1, |t| t.line);
            return fail(line, "macros nested more than 256 deep");
        }
        let mut i = 0;
        while i < input.len() {
            let t = &input[i];
            let found = if t.kind == Tok::Ident && !busy.contains(&t.text) { self.macros.get(&t.text).cloned() } else { None };
            let Some(m) = found else {
                self.push(out, t.clone())?;
                i += 1;
                continue;
            };
            if !m.function {
                let mut body = m.body.clone();
                for b in &mut body {
                    b.line = t.line;
                }
                busy.insert(t.text.clone());
                self.expand(&body, out, busy)?;
                busy.remove(&t.text);
                i += 1;
                continue;
            }
            if i + 1 >= input.len() || !input[i + 1].is("(") {
                self.push(out, t.clone())?; // the name alone, not a call: left as it is
                i += 1;
                continue;
            }
            let mut args: Vec<Vec<Token>> = vec![Vec::new()];
            let mut depth = 0;
            let mut j = i + 2;
            while j < input.len() {
                let a = &input[j];
                if a.is("(") {
                    depth += 1;
                }
                if a.is(")") {
                    if depth == 0 {
                        break;
                    }
                    depth -= 1;
                }
                if a.is(",") && depth == 0 {
                    args.push(Vec::new());
                    j += 1;
                    continue;
                }
                if let Some(last) = args.last_mut() {
                    last.push(a.clone());
                }
                j += 1;
            }
            if j >= input.len() {
                return fail(t.line, format!("the arguments of {} are never closed", t.text));
            }
            if args.len() == 1 && args[0].is_empty() && m.params.is_empty() {
                args.clear();
            }
            if args.len() != m.params.len() {
                return fail(t.line, format!("{} takes {} argument(s), given {}", t.text, m.params.len(), args.len()));
            }
            let mut expanded: Vec<Vec<Token>> = vec![Vec::new(); args.len()];
            for (k, arg) in args.iter().enumerate() {
                self.expand(arg, &mut expanded[k], busy)?;
            }
            let mut body = Vec::new();
            for b in &m.body {
                if b.kind == Tok::Ident {
                    if let Some(p) = m.params.iter().position(|p| *p == b.text) {
                        for a in &expanded[p] {
                            let mut a = a.clone();
                            a.line = t.line;
                            body.push(a);
                        }
                        continue;
                    }
                }
                let mut c = b.clone();
                c.line = t.line;
                body.push(c);
            }
            busy.insert(t.text.clone());
            self.expand(&body, out, busy)?;
            busy.remove(&t.text);
            i = j + 1;
        }
        Ok(())
    }

    fn evaluate_if(&mut self, tokens: &[Token], line: i32) -> R<i64> {
        let mut resolved = Vec::new();
        let mut i = 0;
        while i < tokens.len() {
            if tokens[i].kind == Tok::Ident && tokens[i].text == "defined" {
                let name;
                if i + 1 < tokens.len() && tokens[i + 1].kind == Tok::Ident {
                    i += 1;
                    name = tokens[i].text.clone();
                } else if i + 3 < tokens.len() && tokens[i + 1].is("(") && tokens[i + 2].kind == Tok::Ident && tokens[i + 3].is(")") {
                    name = tokens[i + 2].text.clone();
                    i += 3;
                } else {
                    return fail(line, "a bad defined() in #if");
                }
                let i_value = u64::from(self.macros.contains_key(&name));
                resolved.push(Token { kind: Tok::Int, i: i_value, line, ..Token::default() });
                i += 1;
                continue;
            }
            resolved.push(tokens[i].clone());
            i += 1;
        }
        let mut expanded = Vec::new();
        let mut busy = BTreeSet::new();
        self.expand(&resolved, &mut expanded, &mut busy)?;
        let mut at = 0;
        let value = if_expression(&expanded, &mut at, 0, line, 0)?;
        if at != expanded.len() {
            return fail(line, "something left over in #if");
        }
        Ok(value)
    }
}

fn strip_comments(s: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(s.len());
    let mut i = 0;
    while i < s.len() {
        if s[i..].starts_with(b"//") {
            while i < s.len() && s[i] != b'\n' {
                i += 1;
            }
        } else if s[i..].starts_with(b"/*") {
            i += 2;
            out.push(b' ');
            while i < s.len() && !s[i..].starts_with(b"*/") {
                if s[i] == b'\n' {
                    out.push(b'\n');
                }
                i += 1;
            }
            i = (i + 2).min(s.len());
        } else {
            out.push(s[i]);
            i += 1;
        }
    }
    out
}

/// Lines with their numbers, a backslash at the end joining the next one on.
fn logical_lines(s: &[u8]) -> Vec<(i32, Vec<u8>)> {
    let mut lines = Vec::new();
    let mut number: i32 = 1;
    let mut current: Vec<u8> = Vec::new();
    let mut start: i32 = 1;
    let mut i = 0;
    while i <= s.len() {
        let end = s[i..].iter().position(|&c| c == b'\n').map(|p| i + p);
        let mut physical = match end {
            Some(e) => s[i..e].to_vec(),
            None => s[i..].to_vec(),
        };
        if physical.last() == Some(&b'\r') {
            physical.pop();
        }
        if current.is_empty() {
            start = number;
        }
        if physical.last() == Some(&b'\\') {
            physical.pop();
            current.extend_from_slice(&physical);
            current.push(b' ');
        } else {
            current.extend_from_slice(&physical);
            lines.push((start, std::mem::take(&mut current)));
        }
        number = number.wrapping_add(1);
        match end {
            Some(e) => i = e + 1,
            None => break,
        }
    }
    if !current.is_empty() {
        lines.push((start, current));
    }
    lines
}

fn if_primary(t: &[Token], at: &mut usize, line: i32, depth: u32) -> R<i64> {
    if depth > MOST_DEPTH {
        return fail(line, "an #if nested more than 256 deep");
    }
    if *at >= t.len() {
        return fail(line, "an #if that ends too soon");
    }
    let k = &t[*at];
    *at += 1;
    if k.is("(") {
        let v = if_expression(t, at, 0, line, depth + 1)?;
        if *at >= t.len() || !t[*at].is(")") {
            return fail(line, "a ( without its ) in #if");
        }
        *at += 1;
        return Ok(v);
    }
    if k.is("!") {
        return Ok(i64::from(if_primary(t, at, line, depth + 1)? == 0));
    }
    if k.is("~") {
        return Ok(!if_primary(t, at, line, depth + 1)?);
    }
    if k.is("-") {
        return Ok(if_primary(t, at, line, depth + 1)?.wrapping_neg());
    }
    if k.is("+") {
        return if_primary(t, at, line, depth + 1);
    }
    if k.kind == Tok::Int || k.kind == Tok::UInt {
        return Ok(k.i as i64);
    }
    if k.kind == Tok::Ident {
        return Ok(0); // not defined: 0, as in C
    }
    fail(line, "an #if that is not a whole-number expression")
}

fn if_precedence(op: &str) -> i32 {
    match op {
        "||" => 1,
        "&&" => 2,
        "|" => 3,
        "^" => 4,
        "&" => 5,
        "==" | "!=" => 6,
        "<" | ">" | "<=" | ">=" => 7,
        "<<" | ">>" => 8,
        "+" | "-" => 9,
        "*" | "/" | "%" => 10,
        _ => -1,
    }
}

fn if_expression(t: &[Token], at: &mut usize, minimum: i32, line: i32, depth: u32) -> R<i64> {
    let mut left = if_primary(t, at, line, depth + 1)?;
    loop {
        if *at >= t.len() || t[*at].kind != Tok::Punct {
            break;
        }
        if t[*at].is("?") {
            if minimum > 0 {
                break;
            }
            *at += 1;
            let a = if_expression(t, at, 0, line, depth + 1)?;
            if *at >= t.len() || !t[*at].is(":") {
                return fail(line, "a ? without its : in #if");
            }
            *at += 1;
            let b = if_expression(t, at, 0, line, depth + 1)?;
            left = if left != 0 { a } else { b };
            continue;
        }
        let p = if_precedence(&t[*at].text);
        if p < 0 || p < minimum {
            break;
        }
        let op = t[*at].text.clone();
        *at += 1;
        let right = if_expression(t, at, p + 1, line, depth + 1)?;
        if (op == "/" || op == "%") && right == 0 {
            return fail(line, "a division by zero in #if");
        }
        left = match op.as_str() {
            "||" => i64::from(left != 0 || right != 0),
            "&&" => i64::from(left != 0 && right != 0),
            "|" => left | right,
            "^" => left ^ right,
            "&" => left & right,
            "==" => i64::from(left == right),
            "!=" => i64::from(left != right),
            "<" => i64::from(left < right),
            ">" => i64::from(left > right),
            "<=" => i64::from(left <= right),
            ">=" => i64::from(left >= right),
            "<<" => left.wrapping_shl((right & 63) as u32),
            ">>" => left >> (right & 63),
            "+" => left.wrapping_add(right),
            "-" => left.wrapping_sub(right),
            "*" => left.wrapping_mul(right),
            // The smallest number over -1 trapped the processor. Different on purpose.
            "/" => left.wrapping_div(right),
            "%" => left.wrapping_rem(right),
            _ => left,
        };
    }
    Ok(left)
}
