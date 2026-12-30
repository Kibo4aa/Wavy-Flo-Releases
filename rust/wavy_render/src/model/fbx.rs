//! FBX models (binary FBX 7.x, as Blender, Maya, 3ds Max, Cinema 4D, Unreal,
//! Unity and the model stores export them): their meshes, the tree of models
//! they hang in, each model's materials and their pictures -- beside the
//! file, or carried inside it -- their skins (the bones each point hangs on,
//! by weight, as bound), their blend shapes, and their takes, made over into
//! glTF in memory, as a .pmx is, so the one reader (gltf.rs) takes it.
//!
//! A take is sampled at its keys and at every frame between them, each key
//! going on as it says -- held, straight, or a cubic with the slopes it was
//! given (or smooth ones where it leaves them to the reader) -- and every
//! model it moves is given its whole FBX place at each sample as glTF's
//! translation, rotation and scale. Blend shapes' in-betweens are left out
//! (each channel is its last shape).
//!
//! A model's place is FBX's own sum: its translation, rotation offset and
//! pivot, pre-rotation, rotation in its order, post-rotation undone, the pivot
//! undone, scaling offset and pivot, scale; its geometry moved by its own
//! geometric transform. The file's up axis and unit made glTF's (y up, metres).

use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;
use std::path::Path;

use super::Mesh;

type Read<T> = Result<T, String>;

/// A property of a node.
#[derive(Clone, Debug)]
enum Prop {
    Int(i64),
    Float(f64),
    Text(String),
    Raw(Vec<u8>),
    Ints(Vec<i64>),
    Floats(Vec<f64>),
}

impl Prop {
    fn int(&self) -> i64 {
        match self {
            Prop::Int(v) => *v,
            Prop::Float(v) => *v as i64,
            _ => 0,
        }
    }
    fn float(&self) -> f64 {
        match self {
            Prop::Int(v) => *v as f64,
            Prop::Float(v) => *v,
            _ => 0.0,
        }
    }
    fn text(&self) -> &str {
        match self {
            Prop::Text(s) => s,
            _ => "",
        }
    }
    fn floats(&self) -> Vec<f64> {
        match self {
            Prop::Floats(v) => v.clone(),
            Prop::Ints(v) => v.iter().map(|&x| x as f64).collect(),
            _ => Vec::new(),
        }
    }
    fn ints(&self) -> Vec<i64> {
        match self {
            Prop::Ints(v) => v.clone(),
            Prop::Floats(v) => v.iter().map(|&x| x as i64).collect(),
            _ => Vec::new(),
        }
    }
}

#[derive(Clone, Debug, Default)]
struct Node {
    name: String,
    props: Vec<Prop>,
    children: Vec<Node>,
}

impl Node {
    fn child(&self, name: &str) -> Option<&Node> {
        self.children.iter().find(|c| c.name == name)
    }
    fn all<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a Node> + 'a {
        self.children.iter().filter(move |c| c.name == name)
    }
    fn prop(&self, k: usize) -> Option<&Prop> {
        self.props.get(k)
    }
    /// Its Properties70 entry `name`: the values after the four words.
    fn p70(&self, name: &str) -> Option<&[Prop]> {
        self.child("Properties70")?.all("P").find(|p| p.prop(0).is_some_and(|n| n.text() == name)).map(|p| p.props.get(4..).unwrap_or(&[]))
    }
    fn p70_v3(&self, name: &str, or: [f64; 3]) -> [f64; 3] {
        match self.p70(name) {
            Some(v) if v.len() >= 3 => [v[0].float(), v[1].float(), v[2].float()],
            _ => or,
        }
    }
    fn p70_f(&self, name: &str, or: f64) -> f64 {
        self.p70(name).and_then(|v| v.first()).map_or(or, Prop::float)
    }
    /// An object's id, and its name without its class ("Name\0\x01Class").
    fn id(&self) -> i64 {
        self.prop(0).map_or(0, Prop::int)
    }
    fn object_name(&self) -> String {
        let full = self.prop(1).map_or("", Prop::text);
        if let Some((name, _)) = full.split_once("\u{0}\u{1}") {
            return name.to_string();
        }
        // Written as text: "Class::Name".
        full.split_once("::").map_or(full, |(_, name)| name).to_string()
    }
}

struct Reader<'a> {
    data: &'a [u8],
    at: usize,
    wide: bool,
}

impl Reader<'_> {
    fn take(&mut self, n: usize) -> Read<&[u8]> {
        let end = self.at.checked_add(n).filter(|&e| e <= self.data.len()).ok_or("the file ends too soon")?;
        let piece = &self.data[self.at..end];
        self.at = end;
        Ok(piece)
    }
    fn u32(&mut self) -> Read<u32> {
        let b = self.take(4)?;
        Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }
    fn word(&mut self) -> Read<u64> {
        if self.wide {
            let b = self.take(8)?;
            Ok(u64::from_le_bytes(b.try_into().unwrap_or([0; 8])))
        } else {
            Ok(u64::from(self.u32()?))
        }
    }
    fn array(&mut self, size: usize) -> Read<Vec<u8>> {
        let (count, encoding, length) = (self.u32()? as usize, self.u32()?, self.u32()? as usize);
        let packed = self.take(length)?;
        let bytes = if encoding == 1 {
            miniz_oxide::inflate::decompress_to_vec_zlib(packed).map_err(|_| "a packed array does not unpack".to_string())?
        } else {
            packed.to_vec()
        };
        if bytes.len() < count.saturating_mul(size) {
            return Err("an array is shorter than it says".into());
        }
        Ok(bytes[..count * size].to_vec())
    }
    fn prop(&mut self) -> Read<Prop> {
        let kind = self.take(1)?[0];
        let le = |b: &[u8]| -> [u8; 8] {
            let mut out = [0u8; 8];
            out[..b.len()].copy_from_slice(b);
            out
        };
        Ok(match kind {
            b'Y' => Prop::Int(i64::from(i16::from_le_bytes(self.take(2)?.try_into().unwrap_or([0; 2])))),
            b'C' => Prop::Int(i64::from(self.take(1)?[0])),
            b'I' => Prop::Int(i64::from(i32::from_le_bytes(self.take(4)?.try_into().unwrap_or([0; 4])))),
            b'L' => Prop::Int(i64::from_le_bytes(le(self.take(8)?))),
            b'F' => Prop::Float(f64::from(f32::from_le_bytes(self.take(4)?.try_into().unwrap_or([0; 4])))),
            b'D' => Prop::Float(f64::from_le_bytes(le(self.take(8)?))),
            b'S' | b'R' => {
                let n = self.u32()? as usize;
                let bytes = self.take(n)?.to_vec();
                if kind == b'S' {
                    Prop::Text(String::from_utf8_lossy(&bytes).into_owned())
                } else {
                    Prop::Raw(bytes)
                }
            }
            b'f' => Prop::Floats(self.array(4)?.chunks_exact(4).map(|c| f64::from(f32::from_le_bytes([c[0], c[1], c[2], c[3]]))).collect()),
            b'd' => Prop::Floats(self.array(8)?.chunks_exact(8).map(|c| f64::from_le_bytes(le(c))).collect()),
            b'l' => Prop::Ints(self.array(8)?.chunks_exact(8).map(|c| i64::from_le_bytes(le(c))).collect()),
            b'i' => Prop::Ints(self.array(4)?.chunks_exact(4).map(|c| i64::from(i32::from_le_bytes([c[0], c[1], c[2], c[3]]))).collect()),
            b'b' => Prop::Ints(self.array(1)?.iter().map(|&b| i64::from(b)).collect()),
            _ => return Err(format!("a property of a kind FBX has not ({})", kind as char)),
        })
    }
    /// A node and what is under it; None at the empty record ending a list.
    fn node(&mut self, depth: u32) -> Read<Option<Node>> {
        if depth > 64 {
            return Err("its nodes are nested too deeply".into());
        }
        let end = self.word()? as usize;
        let count = self.word()? as usize;
        let _length = self.word()?;
        let name_length = usize::from(self.take(1)?[0]);
        if end == 0 {
            return Ok(None);
        }
        if end > self.data.len() || end < self.at {
            return Err("a node reaches past the end of the file".into());
        }
        let name = String::from_utf8_lossy(self.take(name_length)?).into_owned();
        let mut node = Node { name, ..Node::default() };
        for _ in 0..count.min(1 << 20) {
            node.props.push(self.prop()?);
        }
        while self.at < end {
            match self.node(depth + 1)? {
                Some(child) => node.children.push(child),
                None => break,
            }
        }
        self.at = end;
        Ok(Some(node))
    }
}

/// FBX 6 and before keep their objects by name, not number.
const TOO_OLD: &str = "it is an FBX 6 file (from before 2011): export it again as FBX 2011 or later";

/// The file's nodes at its top: binary, or written as text.
fn parse(data: &[u8]) -> Read<Vec<Node>> {
    if !data.starts_with(b"Kaydara FBX Binary  \0") {
        if data.starts_with(b"; FBX") || data.windows(13).take(4096).any(|w| w == b"FBXHeaderExte") {
            return parse_text(data);
        }
        return Err("it is not an FBX model".into());
    }
    let mut r = Reader { data, at: 23, wide: false };
    let version = r.u32()?;
    if version < 7000 {
        return Err(TOO_OLD.into());
    }
    r.wide = version >= 7500;
    let mut top = Vec::new();
    while r.at < data.len() {
        match r.node(0) {
            Ok(Some(n)) => top.push(n),
            Ok(None) => break,
            Err(why) if top.iter().any(|n| n.name == "Objects") && top.iter().any(|n| n.name == "Connections") => {
                let _ = why;
                break;
            }
            Err(why) => return Err(why),
        }
    }
    Ok(top)
}

// ---- FBX written as text ---------------------------------------------------------------

/// An FBX written as text (FBX 7's ASCII): "Name: value, value { ... }",
/// comments after ';', arrays as "*count { a: n,n,n... }" over as many lines
/// as they take -- read to the nodes the binary has.
struct Text<'a> {
    b: &'a [u8],
    at: usize,
}

impl Text<'_> {
    fn blank(&mut self) {
        loop {
            while self.b.get(self.at).is_some_and(u8::is_ascii_whitespace) {
                self.at += 1;
            }
            if self.b.get(self.at) != Some(&b';') {
                break;
            }
            while self.b.get(self.at).is_some_and(|&c| c != b'\n') {
                self.at += 1;
            }
        }
    }

    fn peek(&mut self) -> Option<u8> {
        self.blank();
        self.b.get(self.at).copied()
    }

    /// A bare word or a number, up to what ends it.
    fn word(&mut self) -> &[u8] {
        self.blank();
        let from = self.at;
        while self.b.get(self.at).is_some_and(|&c| !c.is_ascii_whitespace() && !matches!(c, b':' | b',' | b'{' | b'}' | b'"' | b';' | b'*')) {
            self.at += 1;
        }
        &self.b[from..self.at]
    }

    fn quoted(&mut self) -> String {
        self.at += 1;
        let from = self.at;
        while self.b.get(self.at).is_some_and(|&c| c != b'"') {
            self.at += 1;
        }
        let text = String::from_utf8_lossy(&self.b[from..self.at.min(self.b.len())]).replace("&quot;", "\"");
        self.at += 1;
        text
    }

    fn number(word: &[u8]) -> Prop {
        let text = std::str::from_utf8(word).unwrap_or("0");
        if !text.contains(['.', 'e', 'E']) {
            if let Ok(v) = text.parse::<i64>() {
                return Prop::Int(v);
            }
        }
        Prop::Float(text.parse::<f64>().unwrap_or(0.0))
    }

    /// An array's numbers ("a: n,n,n..."), to the end of its block: whole
    /// numbers while they all are.
    fn numbers(&mut self) -> Read<Prop> {
        let (mut ints, mut floats): (Vec<i64>, Option<Vec<f64>>) = (Vec::new(), None);
        if self.peek() != Some(b'}') {
            if self.word() != b"a" || self.peek() != Some(b':') {
                return Err("an array in the file is not written as FBX writes them".into());
            }
            self.at += 1;
            loop {
                let word = self.word();
                if word.is_empty() {
                    break;
                }
                match Self::number(word) {
                    Prop::Int(v) => match &mut floats {
                        Some(f) => f.push(v as f64),
                        None => ints.push(v),
                    },
                    Prop::Float(v) => floats.get_or_insert_with(|| ints.drain(..).map(|i| i as f64).collect()).push(v),
                    _ => {}
                }
                if self.peek() != Some(b',') {
                    break;
                }
                self.at += 1;
            }
        }
        if self.peek() != Some(b'}') {
            return Err("an array in the file does not end".into());
        }
        self.at += 1;
        Ok(floats.map_or(Prop::Ints(ints), Prop::Floats))
    }

    /// A node and what is under it; None at the end of its parent's block.
    fn node(&mut self, depth: u32) -> Read<Option<Node>> {
        if depth > 64 {
            return Err("its nodes are nested too deeply".into());
        }
        if matches!(self.peek(), None | Some(b'}')) {
            return Ok(None);
        }
        let name = String::from_utf8_lossy(self.word()).into_owned();
        if name.is_empty() || self.peek() != Some(b':') {
            return Err(format!("a line of it cannot be read (near \"{}\")", name.chars().take(40).collect::<String>()));
        }
        self.at += 1;
        let mut node = Node { name, ..Node::default() };
        let mut array = false;
        // Its values, apart by commas: a bare word followed by ':' is the
        // next node's name, not a value.
        loop {
            match self.peek() {
                None | Some(b'{' | b'}') => break,
                // An empty value, as before a picture carried inside the file
                // ("Content: , "iVBOR...", ...").
                Some(b',') => {}
                Some(b'"') => {
                    let text = self.quoted();
                    node.props.push(Prop::Text(text));
                }
                Some(b'*') => {
                    self.at += 1;
                    let _count = self.word();
                    array = true;
                }
                Some(_) => {
                    let before = self.at;
                    let word = self.word().to_vec();
                    if word.is_empty() {
                        return Err("a value in it cannot be read".into());
                    }
                    if self.peek() == Some(b':') {
                        self.at = before;
                        break;
                    }
                    let numeric = word[0].is_ascii_digit() || matches!(word[0], b'-' | b'+' | b'.');
                    node.props.push(if numeric { Self::number(&word) } else { Prop::Text(String::from_utf8_lossy(&word).into_owned()) });
                }
            }
            if self.peek() != Some(b',') {
                break;
            }
            self.at += 1;
        }
        if self.peek() == Some(b'{') {
            self.at += 1;
            if array {
                let mut values = self.numbers()?;
                // Text keeps a key's slopes and weights as their floats' bits.
                if node.name == "KeyAttrDataFloat" {
                    if let Prop::Ints(v) = &values {
                        values = Prop::Floats(v.iter().map(|&x| f64::from(f32::from_bits(x as u32))).collect());
                    }
                }
                node.props.push(values);
            } else {
                while let Some(child) = self.node(depth + 1)? {
                    node.children.push(child);
                }
                if self.peek() != Some(b'}') {
                    return Err("a block in it does not end".into());
                }
                self.at += 1;
            }
        }
        // A picture carried inside the file: its lines of base64 as the
        // bytes the binary keeps.
        if node.name == "Content" && node.props.iter().all(|p| matches!(p, Prop::Text(_))) && !node.props.is_empty() {
            let joined: String = node.props.iter().map(Prop::text).collect();
            node.props = vec![Prop::Raw(unbase64(&joined))];
        }
        Ok(Some(node))
    }
}

/// Base64 back to bytes; what is not of it passed over.
fn unbase64(text: &str) -> Vec<u8> {
    let value = |c: u8| match c {
        b'A'..=b'Z' => Some(c - b'A'),
        b'a'..=b'z' => Some(c - b'a' + 26),
        b'0'..=b'9' => Some(c - b'0' + 52),
        b'+' => Some(62),
        b'/' => Some(63),
        _ => None,
    };
    let mut out = Vec::with_capacity(text.len() * 3 / 4);
    let (mut bits, mut count) = (0u32, 0);
    for c in text.bytes() {
        if c == b'=' {
            break;
        }
        let Some(v) = value(c) else { continue };
        bits = (bits << 6) | u32::from(v);
        count += 6;
        if count >= 8 {
            count -= 8;
            out.push((bits >> count) as u8);
            bits &= (1 << count) - 1;
        }
    }
    out
}

fn parse_text(data: &[u8]) -> Read<Vec<Node>> {
    let mut r = Text { b: data, at: 0 };
    let mut top = Vec::new();
    while r.peek().is_some() {
        match r.node(0)? {
            Some(n) => top.push(n),
            None => r.at += 1,
        }
    }
    let version = top.iter().find(|n| n.name == "FBXHeaderExtension").and_then(|h| h.child("FBXVersion")).and_then(|v| v.prop(0)).map_or(0, Prop::int);
    if version > 0 && version < 7000 {
        return Err(TOO_OLD.into());
    }
    Ok(top)
}

// ---- Matrices, column by column (glTF's order) ------------------------------------------

type M4 = [f64; 16];
const IDENTITY: M4 = [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0];

fn mul(a: &M4, b: &M4) -> M4 {
    let mut out = [0.0; 16];
    for c in 0..4 {
        for r in 0..4 {
            out[c * 4 + r] = (0..4).map(|k| a[k * 4 + r] * b[c * 4 + k]).sum();
        }
    }
    out
}

fn translation(t: [f64; 3]) -> M4 {
    let mut m = IDENTITY;
    m[12..15].copy_from_slice(&t);
    m
}

fn scaling(s: [f64; 3]) -> M4 {
    let mut m = IDENTITY;
    (m[0], m[5], m[10]) = (s[0], s[1], s[2]);
    m
}

fn about(axis: usize, degrees: f64) -> M4 {
    let (s, c) = degrees.to_radians().sin_cos();
    let mut m = IDENTITY;
    let (a, b) = match axis {
        0 => (1, 2),
        1 => (2, 0),
        _ => (0, 1),
    };
    m[a * 4 + a] = c;
    m[a * 4 + b] = s;
    m[b * 4 + a] = -s;
    m[b * 4 + b] = c;
    m
}

/// An FBX rotation, degrees about x, y and z, in its order (eEulerXYZ is x
/// first: Rz Ry Rx).
fn rotation(r: [f64; 3], order: i64) -> M4 {
    let (x, y, z) = (about(0, r[0]), about(1, r[1]), about(2, r[2]));
    let o: [&M4; 3] = match order {
        1 => [&x, &z, &y], // XZY: x first, then z, then y
        2 => [&y, &z, &x],
        3 => [&y, &x, &z],
        4 => [&z, &x, &y],
        5 => [&z, &y, &x],
        _ => [&x, &y, &z],
    };
    mul(&mul(o[2], o[1]), o[0])
}

fn transposed(m: &M4) -> M4 {
    let mut out = [0.0; 16];
    for c in 0..4 {
        for r in 0..4 {
            out[c * 4 + r] = m[r * 4 + c];
        }
    }
    out
}

fn apply(m: &M4, p: [f64; 3]) -> [f64; 3] {
    [0, 1, 2].map(|r| m[r] * p[0] + m[4 + r] * p[1] + m[8 + r] * p[2] + m[12 + r])
}

fn turn(m: &M4, n: [f64; 3]) -> [f64; 3] {
    [0, 1, 2].map(|r| m[r] * n[0] + m[4 + r] * n[1] + m[8 + r] * n[2])
}

/// The inverse of a matrix that turns, sizes and moves (its last row 0 0 0
/// 1, as FBX's are); one that flattens everything gives the identity.
fn inverse(m: &M4) -> M4 {
    let a = |r: usize, c: usize| m[c * 4 + r];
    let det = a(0, 0) * (a(1, 1) * a(2, 2) - a(1, 2) * a(2, 1)) - a(0, 1) * (a(1, 0) * a(2, 2) - a(1, 2) * a(2, 0))
        + a(0, 2) * (a(1, 0) * a(2, 1) - a(1, 1) * a(2, 0));
    if !(det.abs() > 1e-300 && det.is_finite()) {
        return IDENTITY;
    }
    let mut out = IDENTITY;
    let mut set = |r: usize, c: usize, v: f64| out[c * 4 + r] = v / det;
    set(0, 0, a(1, 1) * a(2, 2) - a(1, 2) * a(2, 1));
    set(0, 1, a(0, 2) * a(2, 1) - a(0, 1) * a(2, 2));
    set(0, 2, a(0, 1) * a(1, 2) - a(0, 2) * a(1, 1));
    set(1, 0, a(1, 2) * a(2, 0) - a(1, 0) * a(2, 2));
    set(1, 1, a(0, 0) * a(2, 2) - a(0, 2) * a(2, 0));
    set(1, 2, a(0, 2) * a(1, 0) - a(0, 0) * a(1, 2));
    set(2, 0, a(1, 0) * a(2, 1) - a(1, 1) * a(2, 0));
    set(2, 1, a(0, 1) * a(2, 0) - a(0, 0) * a(2, 1));
    set(2, 2, a(0, 0) * a(1, 1) - a(0, 1) * a(1, 0));
    let t = [m[12], m[13], m[14]];
    for r in 0..3 {
        out[12 + r] = -(out[r] * t[0] + out[4 + r] * t[1] + out[8 + r] * t[2]);
    }
    out
}

/// The matrix of a turn given as x, y, z, w.
fn quaternion(q: [f64; 4]) -> M4 {
    let [x, y, z, w] = q;
    let mut m = IDENTITY;
    m[0] = 1.0 - 2.0 * (y * y + z * z);
    m[1] = 2.0 * (x * y + z * w);
    m[2] = 2.0 * (x * z - y * w);
    m[4] = 2.0 * (x * y - z * w);
    m[5] = 1.0 - 2.0 * (x * x + z * z);
    m[6] = 2.0 * (y * z + x * w);
    m[8] = 2.0 * (x * z + y * w);
    m[9] = 2.0 * (y * z - x * w);
    m[10] = 1.0 - 2.0 * (x * x + y * y);
    m
}

/// A matrix as glTF's translation, rotation (x, y, z, w) and scale, and
/// whether those make it again (they do not when it shears).
#[derive(Clone, Copy, Debug, PartialEq)]
struct Trs {
    t: [f64; 3],
    r: [f64; 4],
    s: [f64; 3],
    exact: bool,
}

fn trs(m: &M4) -> Trs {
    let t = [m[12], m[13], m[14]];
    let column = |c: usize| [m[c * 4], m[c * 4 + 1], m[c * 4 + 2]];
    let length = |v: [f64; 3]| (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    let (x, y, z) = (column(0), column(1), column(2));
    let mut s = [length(x), length(y), length(z)];
    let mut r = [0.0, 0.0, 0.0, 1.0];
    if s.iter().all(|v| *v > 1e-12 && v.is_finite()) {
        let det = x[0] * (y[1] * z[2] - y[2] * z[1]) - y[0] * (x[1] * z[2] - x[2] * z[1]) + z[0] * (x[1] * y[2] - x[2] * y[1]);
        if det < 0.0 {
            s[0] = -s[0];
        }
        let columns = [x.map(|v| v / s[0]), y.map(|v| v / s[1]), z.map(|v| v / s[2])];
        let e = |i: usize, j: usize| columns[j][i];
        let trace = e(0, 0) + e(1, 1) + e(2, 2);
        let q = if trace > 0.0 {
            let k = (trace + 1.0).sqrt() * 2.0;
            [(e(2, 1) - e(1, 2)) / k, (e(0, 2) - e(2, 0)) / k, (e(1, 0) - e(0, 1)) / k, 0.25 * k]
        } else if e(0, 0) > e(1, 1) && e(0, 0) > e(2, 2) {
            let k = (1.0 + e(0, 0) - e(1, 1) - e(2, 2)).sqrt() * 2.0;
            [0.25 * k, (e(0, 1) + e(1, 0)) / k, (e(0, 2) + e(2, 0)) / k, (e(2, 1) - e(1, 2)) / k]
        } else if e(1, 1) > e(2, 2) {
            let k = (1.0 + e(1, 1) - e(0, 0) - e(2, 2)).sqrt() * 2.0;
            [(e(0, 1) + e(1, 0)) / k, 0.25 * k, (e(1, 2) + e(2, 1)) / k, (e(0, 2) - e(2, 0)) / k]
        } else {
            let k = (1.0 + e(2, 2) - e(0, 0) - e(1, 1)).sqrt() * 2.0;
            [(e(0, 2) + e(2, 0)) / k, (e(1, 2) + e(2, 1)) / k, 0.25 * k, (e(1, 0) - e(0, 1)) / k]
        };
        let n = q.iter().map(|v| v * v).sum::<f64>().sqrt();
        if n > 0.0 && n.is_finite() {
            r = q.map(|v| v / n);
        }
    }
    let again = mul(&mul(&translation(t), &quaternion(r)), &scaling(s));
    let size = m.iter().fold(1.0f64, |a, v| a.max(v.abs()));
    let exact = m.iter().zip(&again).all(|(a, b)| (a - b).abs() <= 1e-6 * size);
    Trs { t, r, s, exact }
}

/// A model's translation, rotation and scaling as it stands.
fn lcl(model: &Node) -> [[f64; 3]; 3] {
    [model.p70_v3("Lcl Translation", [0.0; 3]), model.p70_v3("Lcl Rotation", [0.0; 3]), model.p70_v3("Lcl Scaling", [1.0; 3])]
}

/// A model's place in its parent's with these translation, rotation and
/// scaling: FBX's whole sum.
fn local_with(model: &Node, [lt, lr, ls]: [[f64; 3]; 3]) -> M4 {
    let order = model.p70("RotationOrder").and_then(|v| v.first()).map_or(0, Prop::int);
    let v = |name: &str, or: f64| model.p70_v3(name, [or; 3]);
    let t = translation(lt);
    let roff = translation(v("RotationOffset", 0.0));
    let rp = v("RotationPivot", 0.0);
    let pre = rotation(v("PreRotation", 0.0), 0);
    let r = rotation(lr, order);
    let post = transposed(&rotation(v("PostRotation", 0.0), 0));
    let soff = translation(v("ScalingOffset", 0.0));
    let sp = v("ScalingPivot", 0.0);
    let s = scaling(ls);
    let mut m = mul(&t, &roff);
    m = mul(&m, &translation(rp));
    m = mul(&m, &pre);
    m = mul(&m, &r);
    m = mul(&m, &post);
    m = mul(&m, &translation(rp.map(|x| -x)));
    m = mul(&m, &soff);
    m = mul(&m, &translation(sp));
    m = mul(&m, &s);
    mul(&m, &translation(sp.map(|x| -x)))
}

/// A model's place in its parent's: FBX's whole sum.
fn local(model: &Node) -> M4 {
    local_with(model, lcl(model))
}

/// What moves a model's geometry alone, not what hangs from it.
fn geometric(model: &Node) -> M4 {
    let t = translation(model.p70_v3("GeometricTranslation", [0.0; 3]));
    let r = rotation(model.p70_v3("GeometricRotation", [0.0; 3]), 0);
    let s = scaling(model.p70_v3("GeometricScaling", [1.0; 3]));
    mul(&mul(&t, &r), &s)
}

// ---- The objects and how they hang together -------------------------------------------

/// The file's objects by id, and its connections both ways, in its order.
struct Graph<'a> {
    by_id: HashMap<i64, &'a Node>,
    /// (child, property) by parent; (parent, property) by child.
    down: HashMap<i64, Vec<(i64, String)>>,
    up: HashMap<i64, Vec<(i64, String)>>,
}

impl<'a> Graph<'a> {
    fn new(objects: &'a Node, connections: Option<&'a Node>) -> Graph<'a> {
        let by_id = objects.children.iter().map(|n| (n.id(), n)).collect();
        let mut down: HashMap<i64, Vec<(i64, String)>> = HashMap::new();
        let mut up: HashMap<i64, Vec<(i64, String)>> = HashMap::new();
        for c in connections.map(|c| c.all("C").collect::<Vec<_>>()).unwrap_or_default() {
            let (Some(child), Some(parent)) = (c.prop(1), c.prop(2)) else { continue };
            let property = c.prop(3).map_or("", Prop::text).to_string();
            down.entry(parent.int()).or_default().push((child.int(), property.clone()));
            up.entry(child.int()).or_default().push((parent.int(), property));
        }
        Graph { by_id, down, up }
    }
    fn node(&self, id: i64) -> Option<&'a Node> {
        self.by_id.get(&id).copied()
    }
    fn kind(&self, id: i64) -> &'a str {
        self.node(id).map_or("", |n| n.name.as_str())
    }
    /// Its subclass: "Mesh", "LimbNode", "Skin", "Cluster", "Shape"...
    fn class(&self, id: i64) -> &'a str {
        self.node(id).and_then(|n| n.prop(2)).map_or("", Prop::text)
    }
    fn linked<'g>(&'g self, list: Option<&'g Vec<(i64, String)>>, kind: &str, class: &str) -> Vec<(i64, &'g str)> {
        list.map(|l| {
            l.iter()
                .filter(|(id, _)| (kind.is_empty() || self.kind(*id) == kind) && (class.is_empty() || self.class(*id) == class))
                .map(|(id, p)| (*id, p.as_str()))
                .collect()
        })
        .unwrap_or_default()
    }
    /// What hangs from `parent`, of `kind` and `class` ("": any), and the
    /// property it hangs on.
    fn below(&self, parent: i64, kind: &str, class: &str) -> Vec<(i64, &str)> {
        self.linked(self.down.get(&parent), kind, class)
    }
    /// What `child` hangs from.
    fn above(&self, child: i64, kind: &str, class: &str) -> Vec<(i64, &str)> {
        self.linked(self.up.get(&child), kind, class)
    }
    /// The model `child` hangs under in the tree: by a link of no property
    /// (one by a property -- a camera's LookAtProperty -- is not a parent).
    fn parent_model(&self, child: i64) -> Option<i64> {
        self.above(child, "Model", "").into_iter().find(|(_, p)| p.is_empty()).map(|l| l.0)
    }
    /// The models hanging under `parent` in the tree (0: the scene's root).
    fn child_models(&self, parent: i64) -> Vec<i64> {
        self.below(parent, "Model", "").into_iter().filter(|(_, p)| p.is_empty()).map(|l| l.0).collect()
    }
}

/// FBX time: this many to a second.
const TICKS: f64 = 46_186_158_000.0;

/// Frames a second, as the file's time mode says.
fn frame_rate(settings: Option<&Node>) -> f64 {
    let mode = settings.and_then(|s| s.p70("TimeMode")).and_then(|v| v.first()).map_or(0, Prop::int);
    let rate = match mode {
        1 => 120.0,
        2 => 100.0,
        3 => 60.0,
        4 => 50.0,
        5 => 48.0,
        8 | 9 => 30_000.0 / 1001.0,
        10 => 25.0,
        11 => 24.0,
        12 => 1000.0,
        13 => 24_000.0 / 1001.0,
        14 => settings.map_or(30.0, |s| s.p70_f("CustomFrameRate", 30.0)),
        15 => 96.0,
        16 => 72.0,
        17 => 60_000.0 / 1001.0,
        18 => 120_000.0 / 1001.0,
        _ => 30.0,
    };
    if rate.is_finite() && rate > 0.0 {
        rate
    } else {
        30.0
    }
}

// ---- Curves ----------------------------------------------------------------------------

/// One animated value (AnimationCurve): its keys, and how it goes from each
/// to the next.
#[derive(Clone, Debug, Default)]
struct Curve {
    times: Vec<i64>,
    values: Vec<f64>,
    /// 0: held (at the next key's value straight away when `next`), 1:
    /// straight, 2: a cubic leaving with `out` and arriving with `into`
    /// (value a second).
    how: Vec<u8>,
    next: Vec<bool>,
    out: Vec<f64>,
    into: Vec<f64>,
}

impl Curve {
    fn read(node: &Node) -> Option<Curve> {
        let ints = |name: &str| node.child(name).and_then(|n| n.prop(0)).map(Prop::ints).unwrap_or_default();
        let floats = |name: &str| node.child(name).and_then(|n| n.prop(0)).map(Prop::floats).unwrap_or_default();
        let (times, mut values) = (ints("KeyTime"), floats("KeyValueFloat"));
        let n = times.len().min(values.len());
        if n == 0 {
            return None;
        }
        values.truncate(n);
        let times = times[..n].to_vec();
        let (flags, data, counts) = (ints("KeyAttrFlags"), floats("KeyAttrDataFloat"), ints("KeyAttrRefCount"));
        // Each key's attributes: a count says how many keys in a row share one.
        let mut attribute = Vec::with_capacity(n);
        for (a, &count) in counts.iter().enumerate() {
            for _ in 0..count.clamp(0, n as i64) {
                if attribute.len() < n {
                    attribute.push(a);
                }
            }
        }
        while attribute.len() < n {
            attribute.push(attribute.last().copied().unwrap_or(0));
        }
        let mut c = Curve { times, values, ..Curve::default() };
        let seconds = |a: i64, b: i64| (b - a) as f64 / TICKS;
        let secant = |c: &Curve, a: usize, b: usize| {
            let dt = seconds(c.times[a], c.times[b]);
            if dt > 0.0 {
                (c.values[b] - c.values[a]) / dt
            } else {
                0.0
            }
        };
        // A slope the file leaves to us (auto, TCB): smooth through the keys
        // beside it, flat at the ends and where the curve turns, never past a
        // key (as FBX clamps them).
        let auto = |c: &Curve, k: usize| {
            if k == 0 || k + 1 >= n {
                return 0.0;
            }
            let (before, after) = (secant(c, k - 1, k), secant(c, k, k + 1));
            if before * after <= 0.0 {
                return 0.0;
            }
            let limit = 3.0 * before.abs().min(after.abs());
            secant(c, k - 1, k + 1).clamp(-limit, limit)
        };
        let flag = |k: usize| flags.get(attribute[k]).copied().unwrap_or(0x4);
        let given = |k: usize| flag(k) & (0x400 | 0x800) != 0;
        for k in 0..n {
            let f = flag(k);
            let how = if f & 0x2 != 0 {
                0
            } else if f & 0x8 != 0 {
                2
            } else {
                1
            };
            c.how.push(how);
            c.next.push(how == 0 && f & 0x100 != 0);
            let datum = |i: usize| data.get(attribute[k] * 4 + i).copied().filter(|v| v.is_finite()).unwrap_or(0.0);
            let out = if given(k) { datum(0) } else { auto(&c, k) };
            let into = if given(k) {
                datum(1)
            } else if k + 1 < n {
                auto(&c, k + 1)
            } else {
                0.0
            };
            c.out.push(out);
            c.into.push(into);
        }
        Some(c)
    }

    fn at(&self, t: i64) -> f64 {
        let n = self.times.len();
        if t <= self.times[0] {
            return self.values[0];
        }
        if t >= self.times[n - 1] {
            return self.values[n - 1];
        }
        let k = self.times.partition_point(|&x| x <= t) - 1;
        let (t0, t1, v0, v1) = (self.times[k], self.times[k + 1], self.values[k], self.values[k + 1]);
        if t1 <= t0 {
            return v1;
        }
        let s = (t - t0) as f64 / (t1 - t0) as f64;
        match self.how[k] {
            0 => {
                if self.next[k] {
                    v1
                } else {
                    v0
                }
            }
            1 => v0 + (v1 - v0) * s,
            _ => {
                let span = (t1 - t0) as f64 / TICKS;
                let (m0, m1) = (self.out[k] * span, self.into[k] * span);
                let (s2, s3) = (s * s, s * s * s);
                (2.0 * s3 - 3.0 * s2 + 1.0) * v0 + (s3 - 2.0 * s2 + s) * m0 + (-2.0 * s3 + 3.0 * s2) * v1 + (s3 - s2) * m1
            }
        }
    }
}

/// A property a take moves (an AnimationCurveNode): each of its parts a curve,
/// or the value the node gives it.
#[derive(Clone, Debug, Default)]
struct Track {
    parts: Vec<(Option<Curve>, Option<f64>)>,
}

impl Track {
    fn read(g: &Graph, id: i64, names: &[&str]) -> Track {
        let node = g.node(id);
        let curves = g.below(id, "AnimationCurve", "");
        let parts = names
            .iter()
            .map(|name| {
                let key = format!("d|{name}");
                let curve = curves.iter().find(|(_, p)| *p == key).and_then(|(c, _)| g.node(*c)).and_then(Curve::read);
                let fixed = node.and_then(|n| n.p70(&key)).and_then(|v| v.first()).map(Prop::float);
                (curve, fixed)
            })
            .collect();
        Track { parts }
    }
    /// Part `k` at `t`: its curve, the node's value, or `or`.
    fn at(&self, k: usize, t: i64, or: f64) -> f64 {
        match self.parts.get(k) {
            Some((Some(curve), _)) => curve.at(t),
            Some((None, Some(v))) => *v,
            _ => or,
        }
    }
    fn keys(&self) -> impl Iterator<Item = i64> + '_ {
        self.parts.iter().filter_map(|(c, _)| c.as_ref()).flat_map(|c| c.times.iter().copied())
    }
}

// ---- Skins -----------------------------------------------------------------------------

/// A geometry's skin: the bones its points hang on (models), each one's bind
/// (a point of the mesh, its geometric shape already given, into the bone's
/// space as bound), and each point's four strongest pulls by weight, adding
/// to 1 -- a point no bone pulls rides on the mesh itself (`loose`).
///
/// A cluster's Transform is that bind as the file stores it (in the bone's
/// space, whatever FBX's own reader turns it into: TransformLink times it is
/// the mesh's place as bound); without it, the bone's place as bound
/// (TransformLink, or as it stands) undone over the mesh's as it stands.
struct Skin {
    bones: Vec<i64>,
    binds: Vec<M4>,
    pulls: Vec<Vec<(u16, f32)>>,
    loose: bool,
}

fn skin_of(g: &Graph, geometry: i64, mesh: i64, points: usize, global: &dyn Fn(i64) -> M4) -> Option<Skin> {
    let skin = g.below(geometry, "Deformer", "Skin").first().map(|l| l.0)?;
    let mut s = Skin { bones: Vec::new(), binds: Vec::new(), pulls: vec![Vec::new(); points], loose: false };
    for (cluster, _) in g.below(skin, "Deformer", "Cluster") {
        let (Some(node), Some(bone)) = (g.node(cluster), g.below(cluster, "Model", "").first().map(|l| l.0)) else { continue };
        if s.bones.len() >= usize::from(u16::MAX) {
            break;
        }
        let list = |name: &str, ints: bool| node.child(name).and_then(|n| n.prop(0)).map(|p| if ints { p.ints().iter().map(|&i| i as f64).collect() } else { p.floats() }).unwrap_or_default();
        let matrix = |name: &str| -> Option<M4> { list(name, false).try_into().ok() };
        let bind = matrix("Transform").unwrap_or_else(|| mul(&inverse(&matrix("TransformLink").unwrap_or_else(|| global(bone))), &global(mesh)));
        let joint = s.bones.len() as u16;
        s.bones.push(bone);
        s.binds.push(bind);
        let (indexes, weights) = (list("Indexes", true), list("Weights", false));
        for (i, &p) in indexes.iter().enumerate() {
            let w = weights.get(i).copied().unwrap_or(0.0) as f32;
            if p >= 0.0 && (p as usize) < points && w > 0.0 && w.is_finite() {
                s.pulls[p as usize].push((joint, w));
            }
        }
    }
    if s.bones.is_empty() {
        return None;
    }
    for pulls in &mut s.pulls {
        pulls.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
        pulls.truncate(4);
        let sum: f32 = pulls.iter().map(|p| p.1).sum();
        if sum > 0.0 {
            pulls.iter_mut().for_each(|p| p.1 /= sum);
        } else {
            s.loose = true;
        }
    }
    Some(s)
}

// ---- glTF ----------------------------------------------------------------------------

fn quoted(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            c if (c as u32) < 0x20 => {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn numbers(v: &[f64]) -> String {
    let parts: Vec<String> = v.iter().map(|x| if x.is_finite() { format!("{}", *x as f32) } else { "0".into() }).collect();
    format!("[{}]", parts.join(","))
}

#[derive(Default)]
struct Built {
    bin: Vec<u8>,
    views: Vec<String>,
    accessors: Vec<String>,
}

impl Built {
    fn view(&mut self, bytes: &[u8]) -> usize {
        while !self.bin.len().is_multiple_of(4) {
            self.bin.push(0);
        }
        let at = self.bin.len();
        self.bin.extend_from_slice(bytes);
        self.views.push(format!(r#"{{"buffer":0,"byteOffset":{at},"byteLength":{}}}"#, bytes.len()));
        self.views.len() - 1
    }
    fn floats(&mut self, v: &[f32], kind: &str, count: usize, bounds: bool) -> usize {
        let bytes: Vec<u8> = v.iter().flat_map(|x| x.to_le_bytes()).collect();
        let view = self.view(&bytes);
        let mut bound = String::new();
        if bounds && count > 0 {
            let width = match kind {
                "SCALAR" => 1,
                "VEC2" => 2,
                "VEC4" => 4,
                _ => 3,
            };
            let (mut lo, mut hi) = (vec![f32::MAX; width], vec![f32::MIN; width]);
            for p in v.chunks_exact(width) {
                for k in 0..width {
                    lo[k] = lo[k].min(p[k]);
                    hi[k] = hi[k].max(p[k]);
                }
            }
            let wide = |v: &[f32]| v.iter().map(|&x| f64::from(x)).collect::<Vec<_>>();
            bound = format!(r#","min":{},"max":{}"#, numbers(&wide(&lo)), numbers(&wide(&hi)));
        }
        self.accessors.push(format!(r#"{{"bufferView":{view},"componentType":5126,"count":{count},"type":"{kind}"{bound}}}"#));
        self.accessors.len() - 1
    }
    fn whole(&mut self, v: &[u32]) -> usize {
        let bytes: Vec<u8> = v.iter().flat_map(|x| x.to_le_bytes()).collect();
        let view = self.view(&bytes);
        self.accessors.push(format!(r#"{{"bufferView":{view},"componentType":5125,"count":{},"type":"SCALAR"}}"#, v.len()));
        self.accessors.len() - 1
    }
    fn joints(&mut self, v: &[u16]) -> usize {
        let bytes: Vec<u8> = v.iter().flat_map(|x| x.to_le_bytes()).collect();
        let view = self.view(&bytes);
        self.accessors.push(format!(r#"{{"bufferView":{view},"componentType":5123,"count":{},"type":"VEC4"}}"#, v.len() / 4));
        self.accessors.len() - 1
    }
}

/// How a layer element's values are found for a polygon, its corner and its
/// point: by corner, by point, by polygon or for all, directly or through its
/// own indices -- read once for all its corners.
struct Element {
    /// 0 by corner, 1 by point, 2 by polygon, 3 one for all.
    by: u8,
    indices: Option<Vec<i64>>,
}

impl Element {
    fn of(element: &Node, indices_name: &str) -> Element {
        let said = |name: &str, or: &'static str| element.child(name).and_then(|n| n.prop(0)).map_or(or, Prop::text).to_string();
        let by = match said("MappingInformationType", "ByPolygonVertex").as_str() {
            "ByVertice" | "ByVertex" | "ByControlPoint" => 1,
            "ByPolygon" => 2,
            "AllSame" => 3,
            _ => 0,
        };
        let indexed = matches!(said("ReferenceInformationType", "Direct").as_str(), "IndexToDirect" | "Index");
        Element { by, indices: indexed.then(|| element.child(indices_name).and_then(|n| n.prop(0)).map(Prop::ints).unwrap_or_default()) }
    }

    /// Where the value of polygon `p`, its corner `pv` and point `v` is.
    fn index(&self, p: usize, pv: usize, v: usize) -> Option<usize> {
        let at = match self.by {
            1 => v,
            2 => p,
            3 => 0,
            _ => pv,
        };
        match &self.indices {
            Some(list) => list.get(at).and_then(|&i| usize::try_from(i).ok()),
            None => Some(at),
        }
    }
}

/// One mesh model's shapes: the blend shape channels on its geometry, by id,
/// in the order of its glTF targets.
type ShapeChannels = HashMap<i64, Vec<i64>>;

/// The file's axes and unit made glTF's (y up, metres).
fn root_of(settings: Option<&Node>) -> M4 {
    let unit = settings.map_or(1.0, |s| s.p70_f("UnitScaleFactor", 1.0));
    let unit = if unit > 0.0 && unit.is_finite() { unit / 100.0 } else { 0.01 };
    let up = settings.map_or(1, |s| s.p70("UpAxis").and_then(|v| v.first()).map_or(1, Prop::int));
    let up_sign = settings.map_or(1, |s| s.p70("UpAxisSign").and_then(|v| v.first()).map_or(1, Prop::int));
    let mut root = scaling([unit; 3]);
    if up == 2 {
        // Z up: turned a quarter about x, so z is y.
        root = mul(&about(0, -90.0), &root);
    } else if up == 0 {
        root = mul(&about(2, 90.0), &root);
    }
    if up_sign < 0 {
        root = mul(&about(2, 180.0), &root);
    }
    root
}

/// What a take moves -- a model's translation, rotation or scaling, a
/// shape's weight, a camera's lens -- by the first of its layers that moves
/// it; its keys; and its time, as it says or from its first key to its last.
struct Take {
    tracks: HashMap<(i64, String), Track>,
    keys: Vec<i64>,
    start: i64,
    stop: i64,
}

impl Take {
    fn of(g: &Graph, stack: &Node) -> Option<Take> {
        let mut tracks: HashMap<(i64, String), Track> = HashMap::new();
        for (layer, _) in g.below(stack.id(), "AnimationLayer", "") {
            for (curve_node, _) in g.below(layer, "AnimationCurveNode", "") {
                for (target, property) in g.above(curve_node, "", "") {
                    let names: &[&str] = match property {
                        "Lcl Translation" | "Lcl Rotation" | "Lcl Scaling" => &["X", "Y", "Z"],
                        "DeformPercent" => &["DeformPercent"],
                        "FocalLength" => &["FocalLength"],
                        "FieldOfView" => &["FieldOfView"],
                        _ => continue,
                    };
                    tracks.entry((target, property.to_string())).or_insert_with(|| Track::read(g, curve_node, names));
                }
            }
        }
        if tracks.is_empty() {
            return None;
        }
        let keys: Vec<i64> = tracks.values().flat_map(Track::keys).collect();
        let (first_key, last_key) = (keys.iter().copied().min().unwrap_or(0), keys.iter().copied().max().unwrap_or(0));
        let said = |name: &str| stack.p70(name).and_then(|v| v.first()).map(Prop::int);
        let (start, stop) = match (said("LocalStart"), said("LocalStop")) {
            (start, Some(stop)) if stop > start.unwrap_or(0) => (start.unwrap_or(0), stop),
            _ => match (said("ReferenceStart"), said("ReferenceStop")) {
                (start, Some(stop)) if stop > start.unwrap_or(0) => (start.unwrap_or(0), stop),
                _ => (first_key, last_key),
            },
        };
        Some(Take { tracks, keys, start, stop })
    }

    fn track(&self, id: i64, property: &str) -> Option<&Track> {
        self.tracks.get(&(id, property.to_string()))
    }

    /// A model's translation, rotation and scaling at `t`: as the take moves
    /// them, else as it stands.
    fn lcl_at(take: Option<&Take>, model: &Node, t: i64) -> [[f64; 3]; 3] {
        let rest = lcl(model);
        let names = ["Lcl Translation", "Lcl Rotation", "Lcl Scaling"];
        std::array::from_fn(|which| {
            let track = take.and_then(|k| k.track(model.id(), names[which]));
            std::array::from_fn(|i| track.map_or(rest[which][i], |tr| tr.at(i, t, rest[which][i])))
        })
    }
}

/// A model's level of detail by its name, as Unreal reads them: "LOD1_Rock",
/// "Rock_LOD1".
fn lod_number(name: &str) -> Option<u32> {
    let upper = name.to_ascii_uppercase();
    if let Some(rest) = upper.strip_prefix("LOD") {
        let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
        if !digits.is_empty() && rest[digits.len()..].chars().next().is_none_or(|c| c == '_' || c == ' ') {
            return digits.parse().ok();
        }
    }
    let rest = &upper[upper.rfind("_LOD")? + 4..];
    (!rest.is_empty() && rest.chars().all(|c| c.is_ascii_digit())).then(|| rest.parse().ok()).flatten()
}

/// An FBX file's models as glTF -- meshes, the tree they hang in, skins,
/// shapes and takes -- the pictures read from beside it (`folder`). For a
/// motion (`humanoid`: a node's name as a humanoid bone's id, or empty), its
/// tree and takes alone, its bones named as VRM Animation names them.
fn as_gltf(top: &[Node], folder: &Path, humanoid: Option<&dyn Fn(&[String]) -> Vec<String>>) -> Read<(String, Vec<u8>)> {
    let objects = top.iter().find(|n| n.name == "Objects").ok_or("it has no objects")?;
    let connections = top.iter().find(|n| n.name == "Connections");
    let settings = top.iter().find(|n| n.name == "GlobalSettings");
    let g = Graph::new(objects, connections);
    let models: Vec<&Node> = objects.all("Model").collect();
    let model_index: HashMap<i64, usize> = models.iter().enumerate().map(|(k, m)| (m.id(), k)).collect();
    let parent_of = |id: i64| g.parent_model(id);
    // Each model's node: after the root (0), in the file's order.
    let node_of = |id: i64| model_index.get(&id).map(|&k| k + 1);
    // Every model's place as it stands: in its parent's, and in the file's world.
    let locals: Vec<M4> = models.iter().map(|m| local(m)).collect();
    let global = |id: i64| -> M4 {
        let Some(&k) = model_index.get(&id) else { return IDENTITY };
        let mut m = locals[k];
        let (mut up, mut steps) = (parent_of(id), 0);
        while let Some(p) = up.and_then(|p| model_index.get(&p).copied()) {
            if steps > models.len() {
                break;
            }
            m = mul(&locals[p], &m);
            up = parent_of(models[p].id());
            steps += 1;
        }
        m
    };

    let mut b = Built::default();
    // Materials, each made once; their pictures by the textures linked to them.
    let mut images: Vec<String> = Vec::new();
    let mut materials: Vec<String> = Vec::new();
    let mut material_index: HashMap<i64, usize> = HashMap::new();
    let picture_of = |material: i64, images: &mut Vec<String>| -> Option<usize> {
        let texture = g
            .below(material, "Texture", "")
            .into_iter()
            .min_by_key(|(_, prop)| !(prop.contains("Diffuse") || prop.contains("BaseColor") || prop.contains("base_color") || prop.is_empty()))
            .map(|l| l.0)?;
        let node = g.node(texture)?;
        // Carried inside the file: its video's content.
        let video = g.below(texture, "Video", "").first().and_then(|l| g.node(l.0));
        if let Some(Prop::Raw(content)) = video.and_then(|v| v.child("Content")).and_then(|c| c.prop(0)) {
            if content.len() > 16 {
                images.push(format!("data:application/octet-stream;base64,{}", base64(content)));
                return Some(images.len() - 1);
            }
        }
        let text = |name: &str| node.child(name).and_then(|n| n.prop(0)).map(|p| p.text().replace('\\', "/")).unwrap_or_default();
        let (relative, absolute) = (text("RelativeFilename"), text("FileName"));
        let file_name = absolute.rsplit('/').next().unwrap_or("").to_string();
        let chosen = [relative.clone(), file_name.clone(), absolute.clone()].into_iter().find(|p| !p.is_empty() && folder.join(p).is_file())?;
        images.push(chosen);
        Some(images.len() - 1)
    };
    let linear = |c: f64| if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) };
    let mut material_for = |id: i64, materials: &mut Vec<String>, images: &mut Vec<String>| -> Option<usize> {
        if let Some(&k) = material_index.get(&id) {
            return Some(k);
        }
        let node = g.node(id)?;
        let diffuse = node.p70_v3("DiffuseColor", [0.8; 3]);
        let factor = node.p70_f("DiffuseFactor", 1.0);
        let opacity = match node.p70("Opacity") {
            Some(v) if !v.is_empty() => v[0].float(),
            _ => 1.0 - node.p70_f("TransparencyFactor", 0.0),
        }
        .clamp(0.0, 1.0);
        let opacity = if opacity <= 0.0 { 1.0 } else { opacity };
        let colour = [linear((diffuse[0] * factor).clamp(0.0, 1.0)), linear((diffuse[1] * factor).clamp(0.0, 1.0)), linear((diffuse[2] * factor).clamp(0.0, 1.0)), opacity];
        let picture = picture_of(id, images);
        let texture = picture.map_or_else(String::new, |t| format!(r#","baseColorTexture":{{"index":{t}}}"#));
        let colour = if picture.is_some() { [1.0, 1.0, 1.0, opacity] } else { colour };
        let mode = if opacity < 0.999 { r#""alphaMode":"BLEND""# } else if picture.is_some() { r#""alphaMode":"MASK","alphaCutoff":0.5"# } else { r#""alphaMode":"OPAQUE""# };
        let emissive = node.p70_v3("EmissiveColor", [0.0; 3]);
        let glow = node.p70_f("EmissiveFactor", 0.0);
        let emissive = emissive.map(|c| linear((c * glow).clamp(0.0, 1.0)));
        materials.push(format!(
            r#"{{"name":{},"pbrMetallicRoughness":{{"baseColorFactor":{},"metallicFactor":0,"roughnessFactor":0.8{texture}}},"emissiveFactor":{},{mode},"doubleSided":true}}"#,
            quoted(&node.object_name()),
            numbers(&colour),
            numbers(&emissive)
        ));
        material_index.insert(id, materials.len() - 1);
        Some(materials.len() - 1)
    };

    // Levels of detail: only the first is drawn -- a LodGroup's first model,
    // or the lowest of models beside one another named for their levels.
    let level_of = |id: i64| g.node(id).and_then(|n| lod_number(&n.object_name()));
    let another_level = |id: i64| -> bool {
        let (mut child, mut steps) = (id, 0);
        loop {
            let parent = parent_of(child);
            let beside = g.child_models(parent.unwrap_or(0));
            if parent.is_some_and(|p| g.class(p) == "LodGroup") {
                if beside.first() != Some(&child) {
                    return true;
                }
            } else if let Some(n) = level_of(child) {
                if beside.iter().any(|&other| level_of(other).is_some_and(|m| m < n)) {
                    return true;
                }
            }
            match parent {
                Some(p) if steps <= models.len() => (child, steps) = (p, steps + 1),
                _ => return false,
            }
        }
    };

    // Each model's mesh: its geometry's polygons cut into triangles, a corner
    // a point of its own (normals and corners of pictures are by corner), one
    // primitive a material; the bones its points hang on, and its shapes.
    let mut meshes: Vec<String> = Vec::new();
    let mut mesh_of: HashMap<i64, usize> = HashMap::new();
    let mut skins: Vec<String> = Vec::new();
    let mut skin_of_model: HashMap<i64, usize> = HashMap::new();
    let mut shape_channels: ShapeChannels = HashMap::new();
    for model in models.iter().filter(|m| humanoid.is_none() && !another_level(m.id())) {
        let Some(geometry) = g.below(model.id(), "Geometry", "").into_iter().find(|(id, _)| g.class(*id) != "Shape").and_then(|l| g.node(l.0)) else { continue };
        let points = geometry.child("Vertices").and_then(|n| n.prop(0)).map(Prop::floats).unwrap_or_default();
        let order = geometry.child("PolygonVertexIndex").and_then(|n| n.prop(0)).map(Prop::ints).unwrap_or_default();
        if points.len() < 9 || order.len() < 3 {
            continue;
        }
        let own: Vec<i64> = g.below(model.id(), "Material", "").iter().map(|l| l.0).collect();
        let normals_element = geometry.child("LayerElementNormal");
        let normal_values = normals_element.and_then(|e| e.child("Normals")).and_then(|n| n.prop(0)).map(Prop::floats).unwrap_or_default();
        let uv_element = geometry.child("LayerElementUV");
        let uv_values = uv_element.and_then(|e| e.child("UV")).and_then(|n| n.prop(0)).map(Prop::floats).unwrap_or_default();
        let material_element = geometry.child("LayerElementMaterial");
        let material_values = material_element.and_then(|e| e.child("Materials")).and_then(|n| n.prop(0)).map(Prop::ints).unwrap_or_default();
        let shape = geometric(model);
        let normal_at = Element::of(normals_element.unwrap_or(geometry), "NormalsIndex");
        let uv_at = Element::of(uv_element.unwrap_or(geometry), "UVIndex");
        let by_polygon = material_element.and_then(|e| e.child("MappingInformationType")).and_then(|n| n.prop(0)).is_some_and(|p| p.text() == "ByPolygon");
        let (mut positions, mut normals, mut uvs) = (Vec::<f32>::new(), Vec::<f32>::new(), Vec::<f32>::new());
        // Each corner's point, for what is given by point: bones and shapes.
        let mut corners_point: Vec<usize> = Vec::new();
        let mut by_material: HashMap<usize, Vec<u32>> = HashMap::new();
        let (mut polygon, mut corner, mut start) = (0usize, 0usize, 0usize);
        let has_normals = normals_element.is_some() && !normal_values.is_empty();
        let has_uvs = uv_element.is_some() && !uv_values.is_empty();
        for (k, &raw) in order.iter().enumerate() {
            let last = raw < 0;
            let v = if last { (!raw) as usize } else { raw as usize };
            if v * 3 + 2 >= points.len() {
                return Err("a polygon names a point the file does not have".into());
            }
            let p = apply(&shape, [points[v * 3], points[v * 3 + 1], points[v * 3 + 2]]);
            positions.extend(p.map(|x| x as f32));
            corners_point.push(v);
            if has_normals {
                let n = normal_at
                    .index(polygon, k, v)
                    .filter(|&i| i * 3 + 2 < normal_values.len())
                    .map_or([0.0, 1.0, 0.0], |i| [normal_values[i * 3], normal_values[i * 3 + 1], normal_values[i * 3 + 2]]);
                normals.extend(turn(&shape, n).map(|x| x as f32));
            }
            if has_uvs {
                let uv = uv_at
                    .index(polygon, k, v)
                    .filter(|&i| i * 2 + 1 < uv_values.len())
                    .map_or([0.0, 0.0], |i| [uv_values[i * 2], uv_values[i * 2 + 1]]);
                uvs.extend_from_slice(&[uv[0] as f32, (1.0 - uv[1]) as f32]);
            }
            corner += 1;
            if last {
                // A polygon's material: its own number in the list, whatever
                // the element says of its reference (FBX writes them directly).
                let material = (if by_polygon { material_values.get(polygon) } else { material_values.first() }).and_then(|&m| usize::try_from(m).ok()).unwrap_or(0);
                let fan = by_material.entry(material).or_default();
                for c in start + 1..corner.saturating_sub(1) {
                    fan.extend_from_slice(&[start as u32, c as u32, c as u32 + 1]);
                }
                start = corner;
                polygon += 1;
            }
        }
        let count = positions.len() / 3;
        let position = b.floats(&positions, "VEC3", count, true);
        let normal = has_normals.then(|| b.floats(&normals, "VEC3", count, false));
        let uv = has_uvs.then(|| b.floats(&uvs, "VEC2", count, false));
        // Its skin: each corner hangs on its point's bones; points no bone
        // pulls ride on the mesh's own node, the skin's last joint.
        let mut skinning = String::new();
        if let Some(skin) = skin_of(&g, geometry.id(), model.id(), points.len() / 3, &global) {
            let mut joints: Vec<String> = skin.bones.iter().map(|&bone| node_of(bone).unwrap_or(0).to_string()).collect();
            let mut binds: Vec<f32> = skin.binds.iter().flat_map(|m| m.map(|x| x as f32)).collect();
            let own_joint = joints.len() as u16;
            if skin.loose {
                joints.push(node_of(model.id()).unwrap_or(0).to_string());
                binds.extend(IDENTITY.map(|x| x as f32));
            }
            let (mut hang, mut pull) = (Vec::with_capacity(count * 4), Vec::with_capacity(count * 4));
            for &p in &corners_point {
                let pulls = &skin.pulls[p];
                for k in 0..4 {
                    match pulls.get(k) {
                        Some(&(joint, weight)) => {
                            hang.push(joint);
                            pull.push(weight);
                        }
                        None if k == 0 => {
                            hang.push(own_joint);
                            pull.push(1.0);
                        }
                        None => {
                            hang.push(0);
                            pull.push(0.0);
                        }
                    }
                }
            }
            let joints_at = b.joints(&hang);
            let weights_at = b.floats(&pull, "VEC4", count, false);
            let binds_at = b.floats(&binds, "MAT4", binds.len() / 16, false);
            skins.push(format!(r#"{{"joints":[{}],"inverseBindMatrices":{binds_at}}}"#, joints.join(",")));
            skin_of_model.insert(model.id(), skins.len() - 1);
            skinning = format!(r#","JOINTS_0":{joints_at},"WEIGHTS_0":{weights_at}"#);
        }
        // Its shapes: each channel of the blend shapes on its geometry, named
        // as the channel is, at its last shape (FBX's in-betweens are left
        // out), moving the points its shape lists.
        let (mut targets, mut target_names, mut target_weights, mut channels) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
        for (blend, _) in g.below(geometry.id(), "Deformer", "BlendShape") {
            let blend_name = g.node(blend).map(Node::object_name).unwrap_or_default();
            for (channel, _) in g.below(blend, "Deformer", "BlendShapeChannel") {
                let Some(shape_node) = g.below(channel, "Geometry", "Shape").last().and_then(|l| g.node(l.0)) else { continue };
                let indexes = shape_node.child("Indexes").and_then(|n| n.prop(0)).map(Prop::ints).unwrap_or_default();
                let deltas = shape_node.child("Vertices").and_then(|n| n.prop(0)).map(Prop::floats).unwrap_or_default();
                let mut by_point = vec![[0.0f64; 3]; points.len() / 3];
                for (i, &p) in indexes.iter().enumerate() {
                    if let Some(slot) = usize::try_from(p).ok().and_then(|p| by_point.get_mut(p)) {
                        if i * 3 + 2 < deltas.len() {
                            *slot = [deltas[i * 3], deltas[i * 3 + 1], deltas[i * 3 + 2]];
                        }
                    }
                }
                let moves: Vec<f32> = corners_point.iter().flat_map(|&p| turn(&shape, by_point[p]).map(|x| x as f32)).collect();
                targets.push(format!(r#"{{"POSITION":{}}}"#, b.floats(&moves, "VEC3", count, true)));
                let mut name = g.node(channel).map(Node::object_name).unwrap_or_default();
                if let Some(rest) = name.strip_prefix(&format!("{blend_name}.")).filter(|r| !r.is_empty() && !blend_name.is_empty()) {
                    name = rest.to_string();
                }
                target_names.push(quoted(&name));
                target_weights.push(g.node(channel).map_or(0.0, |n| n.p70_f("DeformPercent", 0.0)) / 100.0);
                channels.push(channel);
            }
        }
        let targets = if targets.is_empty() { String::new() } else { format!(r#","targets":[{}]"#, targets.join(",")) };
        let mut keys: Vec<usize> = by_material.keys().copied().collect();
        keys.sort_unstable();
        let mut primitives = Vec::new();
        for key in keys {
            let faces = &by_material[&key];
            if faces.is_empty() {
                continue;
            }
            let indices = b.whole(faces);
            let mut attributes = format!(r#""POSITION":{position}"#);
            if let Some(n) = normal {
                let _ = write!(attributes, r#","NORMAL":{n}"#);
            }
            if let Some(t) = uv {
                let _ = write!(attributes, r#","TEXCOORD_0":{t}"#);
            }
            attributes += &skinning;
            let material = own.get(key).or(own.first()).and_then(|&id| material_for(id, &mut materials, &mut images));
            let material = material.map_or_else(String::new, |m| format!(r#","material":{m}"#));
            primitives.push(format!(r#"{{"attributes":{{{attributes}}},"indices":{indices}{material}{targets}}}"#));
        }
        if primitives.is_empty() {
            continue;
        }
        let shapes = if channels.is_empty() {
            String::new()
        } else {
            format!(r#","weights":{},"extras":{{"targetNames":[{}]}}"#, numbers(&target_weights), target_names.join(","))
        };
        meshes.push(format!(r#"{{"name":{},"primitives":[{}]{shapes}}}"#, quoted(&model.object_name()), primitives.join(",")));
        mesh_of.insert(model.id(), meshes.len() - 1);
        if !channels.is_empty() {
            shape_channels.insert(model.id(), channels);
        }
    }
    if meshes.is_empty() && humanoid.is_none() {
        return Err("there is no mesh in it".into());
    }

    // Each model's place as glTF's translation, rotation and scale; a matrix
    // where those cannot make it -- unless a take moves it.
    let statics: Vec<Trs> = locals.iter().map(trs).collect();
    let (animations, moved) = takes(objects, &g, &models, &statics, &shape_channels, frame_rate(settings), &mut b);

    // The tree: a root turning the file's axes and unit into glTF's, the
    // models under it as they hang.
    let root = root_of(settings);
    let mut nodes = vec![String::new(); models.len() + 1];
    let mut children_of: Vec<Vec<usize>> = vec![Vec::new(); models.len() + 1];
    for model in &models {
        let me = node_of(model.id()).unwrap_or(0);
        let parent = parent_of(model.id()).and_then(node_of).filter(|&p| p != me).unwrap_or(0);
        children_of[parent].push(me);
    }
    // A node that would hang under itself hangs from the root instead.
    for (k, model) in models.iter().enumerate() {
        let me = k + 1;
        let mut up = parent_of(model.id());
        let mut steps = 0;
        while let Some(p) = up {
            if p == model.id() || steps > models.len() {
                children_of.iter_mut().for_each(|c| c.retain(|&x| x != me));
                children_of[0].push(me);
                break;
            }
            up = parent_of(p).filter(|q| model_index.contains_key(q));
            steps += 1;
        }
    }
    let kids = |list: &[usize]| if list.is_empty() { String::new() } else { format!(r#","children":[{}]"#, list.iter().map(usize::to_string).collect::<Vec<_>>().join(",")) };
    nodes[0] = format!(r#"{{"name":"FBX","matrix":{}{}}}"#, numbers(&root), kids(&children_of[0]));
    for (k, model) in models.iter().enumerate() {
        let me = k + 1;
        let mesh = mesh_of.get(&model.id()).map_or_else(String::new, |m| format!(r#","mesh":{m}"#));
        let skin = skin_of_model.get(&model.id()).map_or_else(String::new, |s| format!(r#","skin":{s}"#));
        let place = &statics[k];
        let placed = if place.exact || moved.contains(&model.id()) {
            format!(r#""translation":{},"rotation":{},"scale":{}"#, numbers(&place.t), numbers(&place.r), numbers(&place.s))
        } else {
            format!(r#""matrix":{}"#, numbers(&locals[k]))
        };
        nodes[me] = format!(r#"{{"name":{},{placed}{mesh}{skin}{}}}"#, quoted(&model.object_name()), kids(&children_of[me]));
    }
    let images_json: Vec<String> = images.iter().map(|i| format!(r#"{{"uri":{}}}"#, quoted(&if i.starts_with("data:") { i.clone() } else { i.replace('%', "%25") }))).collect();
    let textures: Vec<String> = (0..images.len()).map(|i| format!(r#"{{"source":{i},"sampler":0}}"#)).collect();
    let skins = if skins.is_empty() { String::new() } else { format!(r#","skins":[{}]"#, skins.join(",")) };
    let animations = if animations.is_empty() { String::new() } else { format!(r#","animations":[{}]"#, animations.join(",")) };
    // A motion's bones: the first of each humanoid bone's name among the
    // models that are not meshes, lights or cameras.
    let mut extensions = String::new();
    if let Some(bone_of) = humanoid {
        let mut seen = HashSet::new();
        let mut bones = Vec::new();
        let joints: Vec<usize> = (0..models.len()).filter(|&k| !matches!(g.class(models[k].id()), "Mesh" | "Light" | "Camera" | "NurbsCurve" | "Line")).collect();
        let ids = bone_of(&joints.iter().map(|&k| models[k].object_name()).collect::<Vec<_>>());
        for (&k, id) in joints.iter().zip(ids) {
            if !id.is_empty() && seen.insert(id.clone()) {
                bones.push(format!(r#"{}:{{"node":{}}}"#, quoted(&id), k + 1));
            }
        }
        if bones.is_empty() {
            return Err("none of its bones is named as a humanoid's (as Mixamo, Unreal, VRoid or MMD name them)".into());
        }
        extensions = format!(
            r#","extensionsUsed":["VRMC_vrm_animation"],"extensions":{{"VRMC_vrm_animation":{{"specVersion":"1.0","humanoid":{{"humanBones":{{{}}}}}}}}}"#,
            bones.join(",")
        );
    }
    let json = format!(
        r#"{{"asset":{{"version":"2.0","generator":"Wavy-Flo FBX"}},"scene":0,"scenes":[{{"nodes":[0]}}],"nodes":[{}],"meshes":[{}],"materials":[{}],"textures":[{}],"images":[{}],"samplers":[{{}}]{skins}{animations}{extensions},"accessors":[{}],"bufferViews":[{}],"buffers":[{{"byteLength":{}}}]}}"#,
        nodes.join(","),
        meshes.join(","),
        materials.join(","),
        textures.join(","),
        images_json.join(","),
        b.accessors.join(","),
        b.views.join(","),
        b.bin.len()
    );
    Ok((json, b.bin))
}

/// The file's takes (AnimationStacks) as glTF animations: every model a take
/// moves, its place sampled at the take's keys and at each frame between, as
/// translation, rotation and scale; its meshes' shapes' weights the same way.
/// Also which models move, whose nodes must be given by those three.
fn takes(objects: &Node, g: &Graph, models: &[&Node], statics: &[Trs], shapes: &ShapeChannels, fps: f64, b: &mut Built) -> (Vec<String>, HashSet<i64>) {
    let mut animations = Vec::new();
    let mut moved = HashSet::new();
    let step = (TICKS / fps.clamp(10.0, 60.0)).max(1.0);
    for stack in objects.all("AnimationStack") {
        let Some(take) = Take::of(g, stack) else { continue };
        let (tracks, start, stop) = (&take.tracks, take.start, take.stop);
        let mut times: Vec<i64> = take.keys.iter().copied().filter(|&t| t >= start && t <= stop).collect();
        let frames = ((stop - start) as f64 / step).floor().clamp(0.0, 1e6) as i64;
        times.extend((0..=frames).map(|k| start + (k as f64 * step).round() as i64));
        times.push(stop);
        times.sort_unstable();
        times.dedup();
        times.retain(|&t| t >= start && t <= stop);
        let seconds: Vec<f32> = times.iter().map(|&t| ((t - start) as f64 / TICKS) as f32).collect();
        let mut input = None;
        let (mut samplers, mut channels) = (Vec::new(), Vec::new());
        let mut add = |b: &mut Built, node: usize, path: &str, values: Vec<f32>, kind: &str| {
            let at = *input.get_or_insert_with(|| b.floats(&seconds, "SCALAR", seconds.len(), true));
            let count = seconds.len();
            let output = b.floats(&values, kind, if path == "weights" { values.len() } else { count }, false);
            samplers.push(format!(r#"{{"input":{at},"output":{output},"interpolation":"LINEAR"}}"#));
            channels.push(format!(r#"{{"sampler":{},"target":{{"node":{node},"path":"{path}"}}}}"#, samplers.len() - 1));
        };
        for (k, model) in models.iter().enumerate() {
            let id = model.id();
            if ["Lcl Translation", "Lcl Rotation", "Lcl Scaling"].iter().all(|p| take.track(id, p).is_none()) {
                continue;
            }
            let still = statics[k];
            let mut sampled: Vec<Trs> = Vec::with_capacity(times.len());
            for &at in &times {
                let mut place = trs(&local_with(model, Take::lcl_at(Some(&take), model, at)));
                // The turn kept on the side of the last, so it goes the short way.
                if let Some(last) = sampled.last() {
                    if place.r.iter().zip(&last.r).map(|(a, b)| a * b).sum::<f64>() < 0.0 {
                        place.r = place.r.map(|v| -v);
                    }
                }
                sampled.push(place);
            }
            let near = |a: &[f64], b: &[f64]| a.iter().zip(b).all(|(x, y)| (x - y).abs() <= 1e-6 * x.abs().max(y.abs()).max(1.0));
            let mut any = false;
            if !sampled.iter().all(|p| near(&p.t, &still.t)) {
                add(b, k + 1, "translation", sampled.iter().flat_map(|p| p.t.map(|v| v as f32)).collect(), "VEC3");
                any = true;
            }
            if !sampled.iter().all(|p| near(&p.r, &still.r) || near(&p.r.map(|v| -v), &still.r)) {
                add(b, k + 1, "rotation", sampled.iter().flat_map(|p| p.r.map(|v| v as f32)).collect(), "VEC4");
                any = true;
            }
            if !sampled.iter().all(|p| near(&p.s, &still.s)) {
                add(b, k + 1, "scale", sampled.iter().flat_map(|p| p.s.map(|v| v as f32)).collect(), "VEC3");
                any = true;
            }
            if any {
                moved.insert(id);
            }
        }
        // Shapes' weights: every shape of a mesh a key, as glTF has them.
        for (k, model) in models.iter().enumerate() {
            let Some(list) = shapes.get(&model.id()) else { continue };
            let weight = |channel: i64| tracks.get(&(channel, "DeformPercent".to_string()));
            if !list.iter().any(|&c| weight(c).is_some()) {
                continue;
            }
            let rest: Vec<f64> = list.iter().map(|&c| g.node(c).map_or(0.0, |n| n.p70_f("DeformPercent", 0.0))).collect();
            let values: Vec<f32> = times
                .iter()
                .flat_map(|&at| list.iter().zip(&rest).map(move |(&c, &or)| (weight(c).map_or(or, |tr| tr.at(0, at, or)) / 100.0) as f32).collect::<Vec<_>>())
                .collect();
            add(b, k + 1, "weights", values, "SCALAR");
        }
        if !channels.is_empty() {
            animations.push(format!(r#"{{"name":{},"samplers":[{}],"channels":[{}]}}"#, quoted(&stack.object_name()), samplers.join(","), channels.join(",")));
        }
    }
    (animations, moved)
}

fn base64(bytes: &[u8]) -> String {
    const LETTERS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let n = (u32::from(chunk[0]) << 16) | (u32::from(*chunk.get(1).unwrap_or(&0)) << 8) | u32::from(*chunk.get(2).unwrap_or(&0));
        out.push(LETTERS[(n >> 18) as usize & 63] as char);
        out.push(LETTERS[(n >> 12) as usize & 63] as char);
        out.push(if chunk.len() > 1 { LETTERS[(n >> 6) as usize & 63] as char } else { '=' });
        out.push(if chunk.len() > 2 { LETTERS[n as usize & 63] as char } else { '=' });
    }
    out
}

fn glb(json: &str, bin: &[u8]) -> Vec<u8> {
    let mut text = json.as_bytes().to_vec();
    while !text.len().is_multiple_of(4) {
        text.push(b' ');
    }
    let mut data = bin.to_vec();
    while !data.len().is_multiple_of(4) {
        data.push(0);
    }
    let total = 12 + 8 + text.len() + 8 + data.len();
    let mut out = Vec::with_capacity(total);
    out.extend_from_slice(b"glTF");
    out.extend_from_slice(&2u32.to_le_bytes());
    out.extend_from_slice(&(total as u32).to_le_bytes());
    out.extend_from_slice(&(text.len() as u32).to_le_bytes());
    out.extend_from_slice(b"JSON");
    out.extend_from_slice(&text);
    out.extend_from_slice(&(data.len() as u32).to_le_bytes());
    out.extend_from_slice(b"BIN\0");
    out.extend_from_slice(&data);
    out
}

/// An FBX model's mesh, its pictures read from beside it (`folder`) or from
/// inside it; one that cannot be read gives a mesh with no faces and why.
pub fn read_fbx(data: &[u8], folder: &Path) -> Mesh {
    match parse(data).and_then(|top| as_gltf(&top, folder, None)) {
        Ok((json, bin)) => super::gltf::read_gltf(&glb(&json, &bin), folder),
        Err(why) => Mesh { error: why, ..Mesh::default() },
    }
}

/// An FBX file's first camera as a camera motion (.chan) for Layer > Camera >
/// Import Camera Motion: a line a frame at `fps` through its first take (one
/// line when nothing moves it) -- the frame, its place in metres with Y up,
/// its turns about X, Y and Z made in that order for a camera that looks along
/// its own -Z with its +Y up (FBX's look along their +X), and its vertical
/// field of view -- and the camera's name. Its place is all that moves it:
/// what it hangs from, and the point it looks at when it has one.
pub fn camera_chan(data: &[u8], fps: f64) -> Result<(String, String), String> {
    let top = parse(data)?;
    let objects = top.iter().find(|n| n.name == "Objects").ok_or("it has no objects")?;
    let g = Graph::new(objects, top.iter().find(|n| n.name == "Connections"));
    let camera = objects.all("Model").find(|m| g.class(m.id()) == "Camera").ok_or("it has no camera")?;
    let take = objects.all("AnimationStack").find_map(|stack| Take::of(&g, stack));
    let root = root_of(top.iter().find(|n| n.name == "GlobalSettings"));
    // A model's place in the file's world at `t`, as the take moves it and
    // what it hangs from.
    let world_at = |id: i64, t: i64| -> M4 {
        let (mut m, mut at, mut steps) = (IDENTITY, Some(id), 0);
        while let Some(model) = at.and_then(|i| g.node(i)).filter(|n| n.name == "Model") {
            m = mul(&local_with(model, Take::lcl_at(take.as_ref(), model, t)), &m);
            at = g.parent_model(model.id());
            steps += 1;
            if steps > objects.children.len() {
                break;
            }
        }
        mul(&root, &m)
    };
    let target = g.below(camera.id(), "Model", "").into_iter().find(|(_, p)| *p == "LookAtProperty").map(|l| l.0);
    // Its lens: the vertical field of view as the camera stands, and as the
    // take changes its focal length or field of view.
    let lens = g.below(camera.id(), "NodeAttribute", "").first().and_then(|l| g.node(l.0));
    let p = |name: &str| lens.and_then(|n| n.p70(name)).and_then(|v| v.first()).map(Prop::float).filter(|v| v.is_finite() && *v > 0.0);
    let half = |degrees: f64| (degrees.to_radians() / 2.0).tan();
    let whole = |tan: f64| (tan.atan() * 2.0).to_degrees();
    let aspect = match (p("FilmWidth"), p("FilmHeight")) {
        (Some(w), Some(h)) => w / h,
        _ => p("AspectWidth").zip(p("AspectHeight")).map_or(16.0 / 9.0, |(w, h)| w / h),
    };
    let mode = lens.and_then(|n| n.p70("ApertureMode")).and_then(|v| v.first()).map_or(-1, Prop::int);
    let horizontal = p("FieldOfView").filter(|_| mode != 2).or(p("FieldOfViewX"));
    let view = p("FieldOfViewY")
        .or(p("FieldOfView").filter(|_| mode == 2))
        .or(p("FocalLength").zip(p("FilmHeight")).map(|(f, h)| whole(h * 25.4 / 2.0 / f)))
        .or(horizontal.map(|h| whole(half(h) / aspect)));
    let lens_id = lens.map_or(0, Node::id);
    let view_at = |t: i64| -> Option<f64> {
        let view = view?;
        let track = |name: &str| take.as_ref().and_then(|k| k.track(lens_id, name));
        if let (Some(track), Some(focal)) = (track("FocalLength"), p("FocalLength")) {
            return Some(whole(half(view) * focal / track.at(0, t, focal).max(1e-3)));
        }
        if let (Some(track), Some(field)) = (track("FieldOfView"), p("FieldOfView")) {
            let now = track.at(0, t, field).clamp(1e-3, 179.0);
            return Some(if mode == 2 { now } else { whole(half(view) * half(now) / half(field)) });
        }
        Some(view)
    };
    let (start, stop) = take.as_ref().map_or((0, 0), |k| (k.start, k.stop));
    let frames = (((stop - start) as f64 / TICKS) * fps.max(1.0) + 1e-6).floor().clamp(0.0, 99_999.0) as usize + 1;
    let mut text = format!("# {} from FBX: a line a frame at {fps} a second; metres, Y up; turns XYZ; the vertical field of view\n", camera.object_name());
    let mut turns = [0.0; 3];
    for n in 0..frames {
        let t = start + (n as f64 / fps.max(1.0) * TICKS).round() as i64;
        let w = world_at(camera.id(), t);
        let column = |c: usize| {
            let v = [w[c * 4], w[c * 4 + 1], w[c * 4 + 2]];
            let l = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
            if l > 0.0 { v.map(|x| x / l) } else { v }
        };
        let eye = [w[12], w[13], w[14]];
        let cross = |a: [f64; 3], b: [f64; 3]| [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]];
        let unit = |v: [f64; 3]| {
            let l = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
            if l > 1e-12 { v.map(|x| x / l) } else { v }
        };
        // Ahead its +X, up its +Y -- or ahead at the point it looks at.
        let (mut ahead, mut up) = (column(0), column(1));
        if let Some(target) = target {
            let at = world_at(target, t);
            let to = unit([at[12] - eye[0], at[13] - eye[1], at[14] - eye[2]]);
            if to.iter().any(|v| v.abs() > 1e-9) {
                let right = unit(cross(to, up));
                ahead = to;
                up = cross(right, ahead);
            }
        }
        let right = unit(cross(ahead, up));
        let up = cross(right, ahead);
        // Its own right, up and back, by rows.
        let rows: [[f64; 3]; 3] = std::array::from_fn(|r| [right[r], up[r], -ahead[r]]);
        turns = wavy_core::chan::turns_in_order(rows, "XYZ", turns).unwrap_or(turns);
        let _ = write!(text, "{n} {} {} {} {} {} {}", eye[0], eye[1], eye[2], turns[0], turns[1], turns[2]);
        if let Some(v) = view_at(t).filter(|v| *v > 0.0 && *v < 180.0) {
            let _ = write!(text, " {v}");
        }
        text.push('\n');
    }
    Ok((text, camera.object_name()))
}

/// An FBX file's takes as a VRM Animation (.vrma) in memory, for a model's
/// Motion: its tree and takes, its bones named by `bone_of` (a node's name as
/// a humanoid bone's id, or empty).
pub fn as_vrma(data: &[u8], folder: &Path, bone_of: &dyn Fn(&[String]) -> Vec<String>) -> Result<Vec<u8>, String> {
    let top = parse(data)?;
    let (json, bin) = as_gltf(&top, folder, Some(bone_of))?;
    Ok(glb(&json, &bin))
}

#[cfg(test)]
pub(crate) mod written {
    //! FBX files written for tests: their nodes made, and the file as binary
    //! FBX 7.4 writes it.
    use super::{Node, Prop, TICKS};

    pub(super) fn node(name: &str, props: Vec<Prop>, children: Vec<Node>) -> Node {
        Node { name: name.into(), props, children }
    }

    pub(super) fn object(kind: &str, id: i64, name: &str, class: &str, children: Vec<Node>) -> Node {
        node(kind, vec![Prop::Int(id), Prop::Text(format!("{name}\u{0}\u{1}{kind}")), Prop::Text(class.into())], children)
    }

    pub(super) fn properties(list: &[(&str, &[f64])]) -> Node {
        let p = |(name, values): &(&str, &[f64])| {
            let mut props = vec![Prop::Text((*name).into()), Prop::Text(String::new()), Prop::Text(String::new()), Prop::Text("A".into())];
            props.extend(values.iter().map(|&v| Prop::Float(v)));
            node("P", props, Vec::new())
        };
        node("Properties70", Vec::new(), list.iter().map(p).collect())
    }

    pub(super) fn array(name: &str, values: Prop) -> Node {
        node(name, vec![values], Vec::new())
    }

    pub(super) fn link(child: i64, parent: i64, property: &str) -> Node {
        let mut props = vec![Prop::Text("OO".into()), Prop::Int(child), Prop::Int(parent)];
        if !property.is_empty() {
            props[0] = Prop::Text("OP".into());
            props.push(Prop::Text(property.into()));
        }
        node("C", props, Vec::new())
    }

    pub(super) fn keys(id: i64, values: [f64; 2]) -> Node {
        object(
            "AnimationCurve",
            id,
            "",
            "",
            vec![
                array("KeyTime", Prop::Ints(vec![0, TICKS as i64])),
                array("KeyValueFloat", Prop::Floats(values.to_vec())),
                array("KeyAttrFlags", Prop::Ints(vec![0x4])),
                array("KeyAttrDataFloat", Prop::Floats(vec![0.0; 4])),
                array("KeyAttrRefCount", Prop::Ints(vec![2])),
            ],
        )
    }

    fn put(out: &mut Vec<u8>, p: &Prop) {
        let list = |out: &mut Vec<u8>, kind: u8, count: usize, bytes: Vec<u8>| {
            out.push(kind);
            out.extend((count as u32).to_le_bytes());
            out.extend(0u32.to_le_bytes());
            out.extend((bytes.len() as u32).to_le_bytes());
            out.extend(bytes);
        };
        match p {
            Prop::Int(v) => {
                out.push(b'L');
                out.extend(v.to_le_bytes());
            }
            Prop::Float(v) => {
                out.push(b'D');
                out.extend(v.to_le_bytes());
            }
            Prop::Text(s) => {
                out.push(b'S');
                out.extend((s.len() as u32).to_le_bytes());
                out.extend(s.as_bytes());
            }
            Prop::Raw(bytes) => {
                out.push(b'R');
                out.extend((bytes.len() as u32).to_le_bytes());
                out.extend(bytes);
            }
            Prop::Ints(v) => list(out, b'l', v.len(), v.iter().flat_map(|x| x.to_le_bytes()).collect()),
            Prop::Floats(v) => list(out, b'd', v.len(), v.iter().flat_map(|x| x.to_le_bytes()).collect()),
        }
    }

    fn put_node(out: &mut Vec<u8>, n: &Node) {
        let start = out.len();
        out.extend([0u8; 12]);
        out.push(n.name.len() as u8);
        out.extend(n.name.as_bytes());
        let props = out.len();
        for p in &n.props {
            put(out, p);
        }
        let length = out.len() - props;
        if !n.children.is_empty() {
            for c in &n.children {
                put_node(out, c);
            }
            out.extend([0u8; 13]);
        }
        let end = out.len() as u32;
        out[start..start + 4].copy_from_slice(&end.to_le_bytes());
        out[start + 4..start + 8].copy_from_slice(&(n.props.len() as u32).to_le_bytes());
        out[start + 8..start + 12].copy_from_slice(&(length as u32).to_le_bytes());
    }

    /// Binary FBX 7.4 of these top nodes.
    pub(super) fn file(top: &[Node]) -> Vec<u8> {
        let mut out = b"Kaydara FBX Binary  \0\x1a\0".to_vec();
        out.extend(7400u32.to_le_bytes());
        for n in top {
            put_node(&mut out, n);
        }
        out.extend([0u8; 13]);
        out
    }

    /// A skeleton -- each joint its name, the joint it hangs from (-1: none)
    /// and where it stands in that one, in centimetres -- and a take of a
    /// second, each move a joint's translation ("T") or rotation ("R", degrees)
    /// straight from one value to another: as an FBX file.
    pub(crate) fn skeleton(joints: &[(&str, i32, [f64; 3])], moves: &[(usize, &str, [f64; 3], [f64; 3])]) -> Vec<u8> {
        let (mut objects, mut links) = (Vec::new(), Vec::new());
        for (k, (name, parent, at)) in joints.iter().enumerate() {
            objects.push(object("Model", 1000 + k as i64, name, "LimbNode", vec![properties(&[("Lcl Translation", at)])]));
            links.push(link(1000 + k as i64, if *parent < 0 { 0 } else { 1000 + i64::from(*parent) }, ""));
        }
        objects.push(object("AnimationStack", 1, "Take 001", "", vec![properties(&[("LocalStart", &[0.0]), ("LocalStop", &[TICKS])])]));
        objects.push(object("AnimationLayer", 2, "BaseLayer", "", Vec::new()));
        links.push(link(2, 1, ""));
        for (m, (joint, what, from, to)) in moves.iter().enumerate() {
            let curve_node = 3000 + m as i64;
            let property = if *what == "T" { "Lcl Translation" } else { "Lcl Rotation" };
            objects.push(object("AnimationCurveNode", curve_node, what, "", vec![properties(&[("d|X", &[from[0]]), ("d|Y", &[from[1]]), ("d|Z", &[from[2]])])]));
            links.push(link(curve_node, 2, ""));
            links.push(link(curve_node, 1000 + *joint as i64, property));
            for (axis, name) in ["d|X", "d|Y", "d|Z"].iter().enumerate() {
                let curve = 4000 + 3 * m as i64 + axis as i64;
                objects.push(keys(curve, [from[axis], to[axis]]));
                links.push(link(curve, curve_node, name));
            }
        }
        file(&[node("Objects", Vec::new(), objects), node("Connections", Vec::new(), links)])
    }
}

#[cfg(test)]
mod tests {
    use super::written::*;
    use super::*;

    /// Matrices as FBX sums them: a quarter turn about z takes x to y; XYZ
    /// order is x first; a node's sum with a pivot turns about it.
    #[test]
    fn transforms_sum_as_fbx_sums_them() {
        let near = |a: [f64; 3], b: [f64; 3]| a.iter().zip(&b).all(|(x, y)| (x - y).abs() < 1e-9);
        assert!(near(apply(&rotation([0.0, 0.0, 90.0], 0), [1.0, 0.0, 0.0]), [0.0, 1.0, 0.0]));
        // x first then y: (0, 1, 0) about x by 90 is (0, 0, 1); about y by 90 that is (1, 0, 0).
        assert!(near(apply(&rotation([90.0, 90.0, 0.0], 0), [0.0, 1.0, 0.0]), [1.0, 0.0, 0.0]));
        let mut model = Node { name: "Model".into(), ..Node::default() };
        let p = |name: &str, v: [f64; 3]| Node {
            name: "P".into(),
            props: vec![Prop::Text(name.into()), Prop::Text(String::new()), Prop::Text(String::new()), Prop::Text("A".into()), Prop::Float(v[0]), Prop::Float(v[1]), Prop::Float(v[2])],
            children: Vec::new(),
        };
        model.children.push(Node { name: "Properties70".into(), props: Vec::new(), children: vec![p("Lcl Rotation", [0.0, 0.0, 90.0]), p("RotationPivot", [1.0, 0.0, 0.0]), p("Lcl Translation", [10.0, 0.0, 0.0])] });
        // The pivot itself stays put by the turn, then moves with the translation.
        assert!(near(apply(&local(&model), [1.0, 0.0, 0.0]), [11.0, 0.0, 0.0]));
        assert!(near(apply(&local(&model), [2.0, 0.0, 0.0]), [11.0, 1.0, 0.0]));
        assert_eq!(base64(b"Man"), "TWFu");
        assert_eq!(base64(b"Ma"), "TWE=");
        assert_eq!(read_fbx(b"not an fbx", Path::new(".")).error, "it is not an FBX model");
    }

    /// A matrix taken apart into translation, rotation and scale makes it
    /// again; a sheared one says it cannot; an inverse undoes.
    #[test]
    fn matrices_come_apart_and_undo() {
        let m = mul(&mul(&translation([1.0, -2.0, 3.0]), &rotation([30.0, -45.0, 70.0], 0)), &scaling([2.0, 0.5, 3.0]));
        let p = trs(&m);
        assert!(p.exact);
        let again = mul(&mul(&translation(p.t), &quaternion(p.r)), &scaling(p.s));
        assert!(m.iter().zip(&again).all(|(a, b)| (a - b).abs() < 1e-9));
        let mirrored = trs(&scaling([-1.0, 1.0, 1.0]));
        assert!(mirrored.exact && mirrored.s[0] < 0.0);
        let mut sheared = IDENTITY;
        sheared[4] = 0.5;
        assert!(!trs(&sheared).exact);
        let undone = mul(&inverse(&m), &m);
        assert!(undone.iter().zip(&IDENTITY).all(|(a, b)| (a - b).abs() < 1e-9));
    }

    fn curve(times: &[f64], values: &[f64], flags: i64, data: &[f64]) -> Curve {
        let n = |name: &str, p: Prop| Node { name: name.into(), props: vec![p], children: Vec::new() };
        let node = Node {
            name: "AnimationCurve".into(),
            props: Vec::new(),
            children: vec![
                n("KeyTime", Prop::Ints(times.iter().map(|t| (t * TICKS) as i64).collect())),
                n("KeyValueFloat", Prop::Floats(values.to_vec())),
                n("KeyAttrFlags", Prop::Ints(vec![flags])),
                n("KeyAttrDataFloat", Prop::Floats(data.to_vec())),
                n("KeyAttrRefCount", Prop::Ints(vec![times.len() as i64])),
            ],
        };
        Curve::read(&node).unwrap()
    }

    /// Keys held, straight and cubic: a cubic with the slopes it was given
    /// leaves and arrives with them (value a second); flat slopes ease; the
    /// ends hold.
    #[test]
    fn curves_go_between_keys_as_their_keys_say() {
        let at = |c: &Curve, s: f64| c.at((s * TICKS) as i64);
        let held = curve(&[0.0, 1.0], &[2.0, 6.0], 0x2, &[0.0; 4]);
        assert_eq!((at(&held, -1.0), at(&held, 0.5), at(&held, 1.0), at(&held, 2.0)), (2.0, 2.0, 6.0, 6.0));
        let next = curve(&[0.0, 1.0], &[2.0, 6.0], 0x2 | 0x100, &[0.0; 4]);
        assert_eq!(at(&next, 0.5), 6.0);
        let straight = curve(&[0.0, 1.0], &[2.0, 6.0], 0x4, &[0.0; 4]);
        assert!((at(&straight, 0.25) - 3.0).abs() < 1e-9);
        // Given slopes the straight line's own: the cubic is the line.
        let given = curve(&[0.0, 2.0], &[0.0, 8.0], 0x8 | 0x400, &[4.0, 4.0, 0.0, 0.0]);
        assert!((at(&given, 0.5) - 2.0).abs() < 1e-9 && (at(&given, 1.5) - 6.0).abs() < 1e-9);
        // Flat: eased, half way at the middle, slower near the keys.
        let flat = curve(&[0.0, 1.0], &[0.0, 10.0], 0x8 | 0x400, &[0.0; 4]);
        assert!((at(&flat, 0.5) - 5.0).abs() < 1e-9 && at(&flat, 0.1) < 1.0);
        // Auto: smooth through a middle key that rises on, flat at a peak.
        let auto = curve(&[0.0, 1.0, 2.0], &[0.0, 5.0, 10.0], 0x8 | 0x100, &[0.0; 4]);
        assert!((at(&auto, 1.0) - 5.0).abs() < 1e-9 && (auto.out[1] - 5.0).abs() < 1e-9);
        let peak = curve(&[0.0, 1.0, 2.0], &[0.0, 5.0, 0.0], 0x8 | 0x100, &[0.0; 4]);
        assert_eq!(peak.out[1], 0.0);
        assert!(at(&peak, 0.9) <= 5.0 && at(&peak, 1.1) <= 5.0);
    }

    /// A triangle bound to a bone that turns a quarter about z in its take's
    /// one second, and a shape that lifts a corner, weighed up over it: the
    /// glTF made of it plays both, the corners going round with the bone.
    #[test]
    fn a_skin_shapes_and_a_take_play() {
        let objects = node(
            "Objects",
            Vec::new(),
            vec![
                object("Model", 10, "Body", "Mesh", Vec::new()),
                object(
                    "Geometry",
                    20,
                    "Body",
                    "Mesh",
                    vec![
                        array("Vertices", Prop::Floats(vec![0.0, 0.0, 0.0, 10.0, 0.0, 0.0, 0.0, 10.0, 0.0])),
                        array("PolygonVertexIndex", Prop::Ints(vec![0, 1, -3])),
                    ],
                ),
                object("Model", 30, "Bone", "LimbNode", Vec::new()),
                object("Deformer", 40, "Skin", "Skin", Vec::new()),
                object(
                    "Deformer",
                    50,
                    "Cluster",
                    "Cluster",
                    vec![
                        array("Indexes", Prop::Ints(vec![0, 1, 2])),
                        array("Weights", Prop::Floats(vec![1.0, 1.0, 1.0])),
                        array("Transform", Prop::Floats(IDENTITY.to_vec())),
                        array("TransformLink", Prop::Floats(IDENTITY.to_vec())),
                    ],
                ),
                object("Deformer", 100, "Faces", "BlendShape", Vec::new()),
                object("Deformer", 110, "Faces.Lift", "BlendShapeChannel", vec![properties(&[("DeformPercent", &[0.0])])]),
                object("Geometry", 120, "Lift", "Shape", vec![array("Indexes", Prop::Ints(vec![2])), array("Vertices", Prop::Floats(vec![0.0, 0.0, 5.0]))]),
                object("AnimationStack", 60, "Take", "", vec![properties(&[("LocalStart", &[0.0]), ("LocalStop", &[TICKS])])]),
                object("AnimationLayer", 70, "Base", "", Vec::new()),
                object("AnimationCurveNode", 80, "R", "", vec![properties(&[("d|X", &[0.0]), ("d|Y", &[0.0]), ("d|Z", &[0.0])])]),
                keys(90, [0.0, 90.0]),
                object("AnimationCurveNode", 130, "DeformPercent", "", vec![properties(&[("d|DeformPercent", &[0.0])])]),
                keys(140, [0.0, 100.0]),
            ],
        );
        let connections = node(
            "Connections",
            Vec::new(),
            vec![
                link(10, 0, ""),
                link(20, 10, ""),
                link(30, 0, ""),
                link(40, 20, ""),
                link(50, 40, ""),
                link(30, 50, ""),
                link(100, 20, ""),
                link(110, 100, ""),
                link(120, 110, ""),
                link(70, 60, ""),
                link(80, 70, ""),
                link(80, 30, "Lcl Rotation"),
                link(90, 80, "d|Z"),
                link(130, 70, ""),
                link(130, 110, "DeformPercent"),
                link(140, 130, "d|DeformPercent"),
            ],
        );
        // Written as a binary FBX and read back, the whole way.
        let mesh = read_fbx(&file(&[objects, connections]), Path::new("."));
        assert!(mesh.error.is_empty(), "{}", mesh.error);
        let rig = &mesh.rig;
        assert_eq!(rig.clips.len(), 1);
        let clip = &rig.clips[0];
        assert_eq!(clip.name, "Take");
        assert!((clip.last - clip.first - 1.0).abs() < 1e-6);
        assert_eq!(rig.shapes.len(), 1);
        assert_eq!(rig.shapes[0].name, "Lift");
        // Where each corner is `seconds` in, in metres (FBX's centimetres).
        let corners = |seconds: f64| -> Vec<super::super::V3> {
            let worlds = super::super::rig::worlds(rig, Some(clip), seconds, None);
            let weights = super::super::rig::shape_weights(rig, Some(clip), seconds);
            (0..rig.local.len())
                .map(|i| {
                    let mut local = rig.local[i];
                    for (k, shape) in rig.shapes.iter().enumerate() {
                        if let Some(j) = shape.points.iter().position(|&p| p as usize == i) {
                            local += weights[k] * shape.moves[j];
                        }
                    }
                    let mut at = super::super::V3::ZERO;
                    for k in 0..4 {
                        let (hook, weight) = (rig.hangs[i][k], rig.weights[i][k]);
                        if hook >= 0 && weight > 0.0 {
                            let slot = rig.hooks[hook as usize];
                            at += weight * worlds[slot.node as usize].mul(&slot.inverse_bind).map(local);
                        }
                    }
                    at
                })
                .collect()
        };
        let near = |a: super::super::V3, b: [f32; 3]| (a.x - b[0]).abs() < 1e-4 && (a.y - b[1]).abs() < 1e-4 && (a.z - b[2]).abs() < 1e-4;
        let start = corners(0.0);
        assert!(near(start[1], [0.1, 0.0, 0.0]) && near(start[2], [0.0, 0.1, 0.0]), "{start:?}");
        // A second in: the bone a quarter round, x gone to y; the shape whole.
        let end = corners(1.0);
        assert!(near(end[1], [0.0, 0.1, 0.0]) && near(end[2], [-0.1, 0.0, 0.05]), "{end:?}");
    }

    /// An FBX camera as a camera motion: a line a frame, its place in metres,
    /// turned so it looks along -Z as a .chan camera does, its lens as a
    /// vertical field of view; one looking at a point turns to it.
    #[test]
    fn an_fbx_camera_reads_as_a_camera_motion() {
        let lens = object("NodeAttribute", 11, "Cam", "Camera", vec![properties(&[("FocalLength", &[35.0]), ("FilmHeight", &[0.945])])]);
        let camera = object("Model", 10, "Shot Cam", "Camera", vec![properties(&[("Lcl Translation", &[0.0, 0.0, 1000.0]), ("Lcl Rotation", &[0.0, 90.0, 0.0])])]);
        let objects = node(
            "Objects",
            Vec::new(),
            vec![
                camera,
                lens,
                object("AnimationStack", 60, "Take", "", vec![properties(&[("LocalStart", &[0.0]), ("LocalStop", &[TICKS])])]),
                object("AnimationLayer", 70, "Base", "", Vec::new()),
                object("AnimationCurveNode", 80, "T", "", vec![properties(&[("d|X", &[0.0]), ("d|Y", &[0.0]), ("d|Z", &[1000.0])])]),
                keys(90, [0.0, 500.0]),
            ],
        );
        let connections = node("Connections", Vec::new(), vec![link(10, 0, ""), link(11, 10, ""), link(70, 60, ""), link(80, 70, ""), link(80, 10, "Lcl Translation"), link(90, 80, "d|X")]);
        let (text, name) = camera_chan(&file(&[objects, connections]), 30.0).unwrap();
        assert_eq!(name, "Shot Cam");
        let lines = wavy_core::chan::lines_of(&text).unwrap();
        assert_eq!(lines.len(), 31);
        let near = |a: [f64; 3], b: [f64; 3]| a.iter().zip(&b).all(|(x, y)| (x - y).abs() < 1e-6);
        assert!(near(lines[0].place, [0.0, 0.0, 10.0]) && near(lines[0].turns, [0.0; 3]), "{:?}", lines[0]);
        assert!(near(lines[30].place, [5.0, 0.0, 10.0]), "{:?}", lines[30]);
        // A film gate 0.945 inches high behind a 35 mm lens.
        assert!((lines[0].view - (0.945f64 * 25.4 / 2.0 / 35.0).atan().to_degrees() * 2.0).abs() < 1e-6, "{}", lines[0].view);
        // Standing on +X looking at a point at the middle: turned a quarter about Y.
        let objects = node(
            "Objects",
            Vec::new(),
            vec![
                object("Model", 10, "Cam", "Camera", vec![properties(&[("Lcl Translation", &[1000.0, 0.0, 0.0])])]),
                object("Model", 20, "Cam.Target", "Null", Vec::new()),
            ],
        );
        let connections = node("Connections", Vec::new(), vec![link(10, 0, ""), link(20, 0, ""), link(20, 10, "LookAtProperty")]);
        let (text, name) = camera_chan(&file(&[objects, connections]), 30.0).unwrap();
        let lines = wavy_core::chan::lines_of(&text).unwrap();
        assert_eq!((lines.len(), name.as_str()), (1, "Cam"));
        assert!(near(lines[0].place, [10.0, 0.0, 0.0]) && near(lines[0].turns, [0.0, 90.0, 0.0]), "{:?}", lines[0]);
        assert_eq!(lines[0].view, 0.0, "no lens: none said");
        assert!(camera_chan(&file(&[node("Objects", Vec::new(), Vec::new())]), 30.0).unwrap_err().contains("no camera"));
    }

    #[test]
    fn levels_of_detail_by_name() {
        for (name, level) in [("LOD0_Sphere", Some(0)), ("lod12 rock", Some(12)), ("Rock_LOD3", Some(3)), ("Lodestone", None), ("LOD", None), ("Rock_LODx", None), ("Body", None)] {
            assert_eq!(lod_number(name), level, "{name}");
        }
    }

    /// An FBX written as text reads to the nodes the binary has: comments,
    /// bare words, arrays over lines, slopes kept as their floats' bits; a
    /// file of FBX 6 is said to be too old.
    #[test]
    fn an_fbx_written_as_text_reads() {
        let text = b"; FBX 7.5.0 project file\n; ----\nFBXHeaderExtension:  {\n\tFBXVersion: 7500\n}\n\
Objects:  {\n\tModel: 10, \"Model::Square\", \"Mesh\" {\n\t\tShading: T\n\t\tProperties70:  {\n\
\t\t\tP: \"Lcl Translation\", \"Lcl Translation\", \"\", \"A\",1.5,-2,0\n\t\t}\n\t}\n\
\tGeometry: 20, \"Geometry::Square\", \"Mesh\" {\n\t\tVertices: *12 {\n\t\t\ta: 0,0,0,10,0,0,\n10,10,0,0,10,0\n\t\t} \n\
\t\tPolygonVertexIndex: *4 {\n\t\t\ta: 0,1,2,-4\n\t\t} ; a comment\n\t}\n\
\tAnimationCurve: 30, \"AnimCurve::\", \"\" {\n\t\tKeyAttrDataFloat: *4 {\n\t\t\ta: 1126748864,0,218434821,0\n\t\t}\n\t}\n}\n\
Connections:  {\n\t;Model::Square, Model::RootNode\n\tC: \"OO\",10,0\n\tC: \"OO\",20,10\n}\n";
        let top = parse(text).unwrap();
        let objects = top.iter().find(|n| n.name == "Objects").unwrap();
        let model = objects.child("Model").unwrap();
        assert_eq!((model.id(), model.object_name().as_str()), (10, "Square"));
        assert_eq!(model.child("Shading").and_then(|n| n.prop(0)).map(Prop::text), Some("T"));
        assert_eq!(model.p70_v3("Lcl Translation", [0.0; 3]), [1.5, -2.0, 0.0]);
        let points = objects.child("Geometry").and_then(|g| g.child("Vertices")).and_then(|v| v.prop(0)).map(Prop::floats).unwrap();
        assert_eq!(points.len(), 12);
        let slopes = objects.child("AnimationCurve").and_then(|c| c.child("KeyAttrDataFloat")).and_then(|v| v.prop(0)).map(Prop::floats).unwrap();
        assert!((slopes[0] - 168.823).abs() < 1e-3 && slopes[1] == 0.0, "{slopes:?}");
        let mesh = read_fbx(text, Path::new("."));
        assert!(mesh.error.is_empty() && mesh.triangles.len() == 2, "{}", mesh.error);
        // A picture carried inside: an empty value first, then its lines.
        let carried = b"; FBX 7.4.0 project file\nObjects:  {\n\tVideo: 5, \"Video::Skin\", \"Clip\" {\n\t\tContent: , \n\t\t\"TWFu\",\"TWE=\"\n\t}\n}\n";
        let top = parse(carried).unwrap();
        let content = top[0].child("Video").and_then(|v| v.child("Content")).and_then(|c| c.prop(0)).cloned();
        assert!(matches!(content, Some(Prop::Raw(ref bytes)) if bytes.as_slice() == b"ManMa"), "{content:?}");
        assert_eq!(unbase64(&base64(b"any carnal pleasure.")), b"any carnal pleasure.");
        let old = b"; FBX 6.1.0 project file\nFBXHeaderExtension:  {\n\tFBXVersion: 6100\n}\n";
        assert_eq!(read_fbx(old, Path::new(".")).error, TOO_OLD);
    }

    /// The FBX files on this machine where there are some (WAVY_TEST_FBX, a
    /// folder): each read to triangles, or said why not.
    #[test]
    fn fbx_files_read() {
        let Some(folder) = std::env::var_os("WAVY_TEST_FBX") else { return };
        let mut files = Vec::new();
        let mut walk = vec![std::path::PathBuf::from(folder)];
        while let Some(dir) = walk.pop() {
            for entry in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
                let path = entry.path();
                if path.is_dir() {
                    walk.push(path);
                } else if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("fbx")) {
                    files.push(path);
                }
            }
        }
        files.sort();
        for file in files {
            let data = std::fs::read(&file).unwrap();
            let mesh = read_fbx(&data, file.parent().unwrap());
            let clips: Vec<String> = mesh.rig.clips.iter().map(|c| format!("{} {:.3} s, {} channels", c.name, c.last - c.first, c.channels.len())).collect();
            eprintln!(
                "{}: {} triangles, {} materials, {} pictures, {} hooks, {} shapes, clips [{}]{}",
                file.display(),
                mesh.triangles.len(),
                mesh.materials.len(),
                mesh.materials.iter().filter(|m| m.picture.is_some()).count(),
                mesh.rig.hooks.len(),
                mesh.rig.shapes.len(),
                clips.join("; "),
                if mesh.error.is_empty() { String::new() } else { format!(" ({})", mesh.error) }
            );
            assert!(!mesh.triangles.is_empty() || !mesh.error.is_empty());
        }
    }
}
