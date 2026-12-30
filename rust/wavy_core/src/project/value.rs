//! The parts of a project kept as Qt's own JSON (a QJsonObject or QJsonArray
//! in engine.h: a layer's effects, its masks, its particles, the assets...):
//! values as Qt holds them, taken from a document json.rs read and made into
//! one again, so that a project read and written keeps them to the byte.
//!
//! An object keeps its members in the order Qt holds them, each key with the
//! way Qt keeps it (ASCII, UTF-8 or UTF-16), and is written in that order:
//! Qt does not sort a QJsonObject again when it writes it. A member looked up
//! or put in is found as QJsonObject finds it -- `std::lower_bound` over that
//! order with Qt's comparison of keys.

use crate::json::{self, Doc};

use super::text::Wtf8;

/// A QJsonValue as a project holds one.
#[derive(Clone, Debug, PartialEq)]
pub enum Json {
    Null,
    Bool(bool),
    /// A number Qt keeps as an integer: one written whole that fits 64 bits.
    Integer(i64),
    /// Any other number.
    Double(f64),
    String(Wtf8),
    Array(Vec<Json>),
    Object(Object),
}

/// A QJsonObject's member.
#[derive(Clone, Debug, PartialEq)]
pub struct Member {
    pub key: Wtf8,
    /// How Qt keeps the key (json::KEPT_ASCII, KEPT_UTF8 or KEPT_UTF16).
    pub kept: u8,
    pub value: Json,
}

/// A QJsonObject.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Object {
    members: Vec<Member>,
}

impl Json {
    /// The value at `at` of a document read.
    pub fn read(doc: &Doc, at: u32) -> Json {
        let n = doc.node(at);
        match n.kind {
            json::FALSE => Json::Bool(false),
            json::TRUE => Json::Bool(true),
            json::INTEGER => Json::Integer(n.data as i64),
            json::DOUBLE => Json::Double(f64::from_bits(n.data)),
            json::STRING => Json::String(Wtf8::from_wtf8(doc.bytes(at))),
            json::ARRAY => Json::Array(read_array(doc, at)),
            json::OBJECT => Json::Object(Object::read(doc, at)),
            _ => Json::Null,
        }
    }

    /// The value made in `doc`, as Qt's JSON writes it.
    pub fn make(&self, doc: &mut Doc) -> u32 {
        match self {
            Json::Null => doc.make_null(),
            Json::Bool(b) => doc.make_bool(*b),
            Json::Integer(v) => doc.make_integer(*v),
            Json::Double(d) => doc.make_double(*d),
            Json::String(s) => make_text(doc, s),
            Json::Array(items) => make_array(doc, items),
            Json::Object(o) => o.make(doc),
        }
    }

    pub fn as_object(&self) -> Option<&Object> {
        match self {
            Json::Object(o) => Some(o),
            _ => None,
        }
    }

    pub fn as_array(&self) -> Option<&[Json]> {
        match self {
            Json::Array(a) => Some(a),
            _ => None,
        }
    }

    /// `QJsonValue::toBool(default)`.
    pub fn to_bool(&self, default: bool) -> bool {
        match self {
            Json::Bool(b) => *b,
            _ => default,
        }
    }

    /// `QJsonValue::toDouble(default)`.
    pub fn to_double(&self, default: f64) -> f64 {
        match self {
            Json::Integer(v) => *v as f64,
            Json::Double(d) => *d,
            _ => default,
        }
    }

    /// `QJsonValue::toString()`: the text of a string, nothing otherwise.
    pub fn to_text(&self) -> Wtf8 {
        match self {
            Json::String(s) => s.clone(),
            _ => Wtf8::new(),
        }
    }
}

/// An array read.
pub fn read_array(doc: &Doc, at: u32) -> Vec<Json> {
    (0..doc.count(at) as usize).map(|i| Json::read(doc, doc.item(at, i))).collect()
}

/// An array made.
pub fn make_array(doc: &mut Doc, items: &[Json]) -> u32 {
    let made: Vec<u32> = items.iter().map(|v| v.make(doc)).collect();
    doc.make_array(&made)
}

/// A string made, kept as Qt keeps a QString it is handed.
pub fn make_text(doc: &mut Doc, s: &Wtf8) -> u32 {
    doc.make_string_kept(s.as_bytes(), if s.is_ascii() { json::KEPT_ASCII } else { json::KEPT_UTF16 })
}

// ---- Written straight to text ------------------------------------------------------
//
// What `QJsonDocument(part).toJson()` writes for an object or array alone --
// the same bytes json.rs's Doc::write gives for it as a document's root --
// for a made document to take as a part already written (Doc::make_raw), as
// engine.cpp's JsonOut takes a QJsonObject member. Written here in one pass,
// without the part being made into nodes first.

/// An object alone, as its document's text (indented: ending in a newline).
pub fn write_object_text(o: &Object, compact: bool, out: &mut Vec<u8>) {
    out.extend_from_slice(if compact { b"{" } else { b"{\n" });
    object_text(o, out, if compact { 0 } else { 1 }, compact);
    out.extend_from_slice(if compact { b"}" } else { b"}\n" });
}

/// An array alone, as its document's text.
pub fn write_array_text(items: &[Json], compact: bool, out: &mut Vec<u8>) {
    out.extend_from_slice(if compact { b"[" } else { b"[\n" });
    array_text(items, out, if compact { 0 } else { 1 }, compact);
    out.extend_from_slice(if compact { b"]" } else { b"]\n" });
}

fn value_text(v: &Json, out: &mut Vec<u8>, indent: usize, compact: bool) {
    match v {
        Json::Null => out.extend_from_slice(b"null"),
        Json::Bool(true) => out.extend_from_slice(b"true"),
        Json::Bool(false) => out.extend_from_slice(b"false"),
        Json::Integer(i) => json::write_integer(out, *i),
        Json::Double(d) => json::write_double(out, *d),
        Json::String(s) => {
            out.push(b'"');
            json::write_escaped(out, s.as_bytes());
            out.push(b'"');
        }
        Json::Array(items) => {
            out.extend_from_slice(if compact { b"[" } else { b"[\n" });
            array_text(items, out, indent + usize::from(!compact), compact);
            json::spaces(out, 4 * indent);
            out.push(b']');
        }
        Json::Object(o) => {
            out.extend_from_slice(if compact { b"{" } else { b"{\n" });
            object_text(o, out, indent + usize::from(!compact), compact);
            json::spaces(out, 4 * indent);
            out.push(b'}');
        }
    }
}

fn array_text(items: &[Json], out: &mut Vec<u8>, indent: usize, compact: bool) {
    for (i, item) in items.iter().enumerate() {
        json::spaces(out, 4 * indent);
        value_text(item, out, indent, compact);
        if i + 1 == items.len() {
            if !compact {
                out.push(b'\n');
            }
        } else {
            out.extend_from_slice(if compact { b"," } else { b",\n" });
        }
    }
}

fn object_text(o: &Object, out: &mut Vec<u8>, indent: usize, compact: bool) {
    let count = o.members.len();
    for (i, m) in o.members.iter().enumerate() {
        json::spaces(out, 4 * indent);
        out.push(b'"');
        json::write_escaped(out, m.key.as_bytes());
        out.extend_from_slice(if compact { b"\":" } else { b"\": " });
        value_text(&m.value, out, indent, compact);
        if i + 1 == count {
            if !compact {
                out.push(b'\n');
            }
        } else {
            out.extend_from_slice(if compact { b"," } else { b",\n" });
        }
    }
}

impl Object {
    pub fn new() -> Object {
        Object::default()
    }

    /// The object at `at` of a document read (its members in Qt's order).
    pub fn read(doc: &Doc, at: u32) -> Object {
        let members = (0..doc.count(at) as usize)
            .map(|i| {
                let (k, v) = doc.entry(at, i);
                Member { key: Wtf8::from_wtf8(doc.bytes(k)), kept: doc.kept(k), value: Json::read(doc, v) }
            })
            .collect();
        Object { members }
    }

    /// The object made in `doc`, its members in the order it holds them.
    pub fn make(&self, doc: &mut Doc) -> u32 {
        let entries: Vec<(u32, u32)> =
            self.members.iter().map(|m| (doc.make_string_kept(m.key.as_bytes(), m.kept), m.value.make(doc))).collect();
        doc.make_object_kept(&entries)
    }

    pub fn len(&self) -> usize {
        self.members.len()
    }

    pub fn is_empty(&self) -> bool {
        self.members.is_empty()
    }

    pub fn members(&self) -> &[Member] {
        &self.members
    }

    /// Where `key` (kept as `kept`) is or would go, and whether it is there:
    /// QJsonObject's indexOf.
    fn index_of(&self, key: &[u8], kept: u8) -> (usize, bool) {
        let at = self.members.partition_point(|m| json::compare_keys(m.key.as_bytes(), m.kept, key, kept) < 0);
        let there = at < self.members.len() && json::compare_keys(self.members[at].key.as_bytes(), self.members[at].kept, key, kept) == 0;
        (at, there)
    }

    fn kept_for(key: &str) -> u8 {
        if key.is_ascii() {
            json::KEPT_ASCII
        } else {
            json::KEPT_UTF16
        }
    }

    /// `QJsonObject::value(key)`.
    pub fn get(&self, key: &str) -> Option<&Json> {
        match self.index_of(key.as_bytes(), Object::kept_for(key)) {
            (at, true) => Some(&self.members[at].value),
            _ => None,
        }
    }

    pub fn get_mut(&mut self, key: &str) -> Option<&mut Json> {
        match self.index_of(key.as_bytes(), Object::kept_for(key)) {
            (at, true) => Some(&mut self.members[at].value),
            _ => None,
        }
    }

    /// `QJsonObject::value(key)` of any key: one past ASCII looked up as
    /// the UTF-16 a QString holds.
    pub fn get_text(&self, key: &Wtf8) -> Option<&Json> {
        let kept = if key.is_ascii() { json::KEPT_ASCII } else { json::KEPT_UTF16 };
        match self.index_of(key.as_bytes(), kept) {
            (at, true) => Some(&self.members[at].value),
            _ => None,
        }
    }

    /// `QJsonObject::contains(key)`.
    pub fn contains(&self, key: &str) -> bool {
        self.index_of(key.as_bytes(), Object::kept_for(key)).1
    }

    /// `QJsonObject::insert(key, value)`: the value of a key already there
    /// replaced (the key kept as it was), a new key put where Qt puts it.
    pub fn insert(&mut self, key: &str, value: Json) {
        let kept = Object::kept_for(key);
        match self.index_of(key.as_bytes(), kept) {
            (at, true) => self.members[at].value = value,
            (at, false) => self.members.insert(at, Member { key: key.into(), kept, value }),
        }
    }

    /// `QJsonObject::remove(key)`; whether it was there.
    pub fn remove(&mut self, key: &str) -> bool {
        match self.index_of(key.as_bytes(), Object::kept_for(key)) {
            (at, true) => {
                self.members.remove(at);
                true
            }
            _ => false,
        }
    }

    pub fn bool_or(&self, key: &str, default: bool) -> bool {
        self.get(key).map_or(default, |v| v.to_bool(default))
    }

    pub fn double_or(&self, key: &str, default: f64) -> f64 {
        self.get(key).map_or(default, |v| v.to_double(default))
    }

    pub fn text(&self, key: &str) -> Wtf8 {
        self.get(key).map_or_else(Wtf8::new, Json::to_text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn round(text: &str) -> String {
        let doc = json::parse(text.as_bytes());
        let v = Json::read(&doc, doc.root());
        let mut out = Doc::new();
        let root = v.make(&mut out);
        String::from_utf8(out.write(root, true).to_vec()).unwrap()
    }

    #[test]
    fn kept_as_read() {
        assert_eq!(round(r#"{"b":1,"a":[true,null,"x\u00e9",2.5,-0]}"#), r#"{"a":[true,null,"xé",2.5,0],"b":1}"#);
        // Written plain and with an escape, the two keys are kept apart and in
        // the order Qt reads them into.
        let text = "{\"\u{e9}\":1,\"\\u00e9a\":2}";
        let doc = json::parse(text.as_bytes());
        let mut out = Doc::new();
        let root = Json::read(&doc, doc.root()).make(&mut out);
        let ours = out.write(root, true).to_vec();
        let mut again = json::parse(text.as_bytes());
        let theirs = again.write(again.root(), true).to_vec();
        assert_eq!(ours, theirs);
    }

    /// Written straight to text, a part reads as the same bytes json.rs
    /// writes for it made into nodes.
    #[test]
    fn text_written_straight_is_the_nodes_text() {
        for text in [
            r#"{"b":1,"a":[true,null,"xé\ud800",2.5,-0,[],{}],"c":{"d":[[1],{"e":"\n"}],"f":{}}}"#,
            "{}",
            r#"{"z":[{"y":[]}]}"#,
        ] {
            let doc = json::parse(text.as_bytes());
            let o = Object::read(&doc, doc.root());
            for compact in [false, true] {
                let mut straight = Vec::new();
                write_object_text(&o, compact, &mut straight);
                let mut made = Doc::new();
                let root = o.make(&mut made);
                assert_eq!(String::from_utf8_lossy(&straight), String::from_utf8_lossy(made.write(root, compact)));
            }
            let items = vec![Json::Object(o.clone()), Json::Integer(3), Json::Array(Vec::new())];
            for compact in [false, true] {
                let mut straight = Vec::new();
                write_array_text(&items, compact, &mut straight);
                let mut made = Doc::new();
                let root = make_array(&mut made, &items);
                assert_eq!(String::from_utf8_lossy(&straight), String::from_utf8_lossy(made.write(root, compact)));
            }
        }
    }

    #[test]
    fn members_found_and_put_in_order() {
        let mut o = Object::new();
        o.insert("b", Json::Integer(1));
        o.insert("a", Json::Bool(true));
        o.insert("b", Json::Integer(2));
        assert_eq!(o.members().iter().map(|m| m.key.to_string()).collect::<Vec<_>>(), ["a", "b"]);
        assert_eq!(o.get("b"), Some(&Json::Integer(2)));
        assert!(o.remove("a") && !o.contains("a"));
    }
}
