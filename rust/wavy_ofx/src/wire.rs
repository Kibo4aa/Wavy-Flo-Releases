//! What Wavy-Flo and its plug-in host process say to each other, as bytes
//! (ofx_worker.cpp packed it with QDataStream). Both ends are this same
//! program, so the format is this crate's own: numbers little-endian, text
//! as its length and its UTF-8, lists and maps as their length and their
//! items. A reader past the end of what it was given reads nothing and
//! defaults, as a QDataStream past its end did.

use std::collections::BTreeMap;

use crate::pixels::{Depth, Picture};
use crate::{Control, ControlKind, EffectEntry, EffectKind, TextMode};

#[derive(Default)]
pub(crate) struct Writer {
    pub bytes: Vec<u8>,
}

impl Writer {
    pub(crate) fn new() -> Writer {
        Writer::default()
    }
    pub(crate) fn u8(&mut self, v: u8) {
        self.bytes.push(v);
    }
    pub(crate) fn bool(&mut self, v: bool) {
        self.bytes.push(u8::from(v));
    }
    pub(crate) fn i32(&mut self, v: i32) {
        self.bytes.extend_from_slice(&v.to_le_bytes());
    }
    pub(crate) fn u32(&mut self, v: u32) {
        self.bytes.extend_from_slice(&v.to_le_bytes());
    }
    pub(crate) fn u64(&mut self, v: u64) {
        self.bytes.extend_from_slice(&v.to_le_bytes());
    }
    pub(crate) fn f32(&mut self, v: f32) {
        self.bytes.extend_from_slice(&v.to_le_bytes());
    }
    pub(crate) fn f64(&mut self, v: f64) {
        self.bytes.extend_from_slice(&v.to_le_bytes());
    }
    pub(crate) fn str(&mut self, v: &str) {
        self.u32(v.len() as u32);
        self.bytes.extend_from_slice(v.as_bytes());
    }
    pub(crate) fn blob(&mut self, v: &[u8]) {
        self.u64(v.len() as u64);
        self.bytes.extend_from_slice(v);
    }
    pub(crate) fn strs(&mut self, v: &[String]) {
        self.u32(v.len() as u32);
        for s in v {
            self.str(s);
        }
    }
    pub(crate) fn f32s(&mut self, v: &[f32]) {
        self.u32(v.len() as u32);
        for &x in v {
            self.f32(x);
        }
    }
    pub(crate) fn f64s(&mut self, v: &[f64]) {
        self.u32(v.len() as u32);
        for &x in v {
            self.f64(x);
        }
    }
    pub(crate) fn map(&mut self, v: &BTreeMap<String, String>) {
        self.u32(v.len() as u32);
        for (key, value) in v {
            self.str(key);
            self.str(value);
        }
    }
    /// A picture as its bytes: its size, depth and pixels.
    pub(crate) fn picture(&mut self, p: &Picture) {
        self.u64(p.width as u64);
        self.u64(p.height as u64);
        self.u8(p.depth().code());
        self.blob(p.as_bytes());
    }
}

pub(crate) struct Reader<'a> {
    data: &'a [u8],
    at: usize,
}

impl<'a> Reader<'a> {
    pub(crate) fn new(data: &'a [u8]) -> Reader<'a> {
        Reader { data, at: 0 }
    }
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let end = self.at.checked_add(n)?;
        let got = self.data.get(self.at..end)?;
        self.at = end;
        Some(got)
    }
    fn array<const N: usize>(&mut self) -> Option<[u8; N]> {
        self.take(N).and_then(|b| b.try_into().ok())
    }
    pub(crate) fn u8(&mut self) -> u8 {
        self.array::<1>().map_or(0, |b| b[0])
    }
    pub(crate) fn bool(&mut self) -> bool {
        self.u8() != 0
    }
    pub(crate) fn i32(&mut self) -> i32 {
        self.array().map_or(0, i32::from_le_bytes)
    }
    pub(crate) fn i32_or(&mut self, fallback: i32) -> i32 {
        self.array().map_or(fallback, i32::from_le_bytes)
    }
    pub(crate) fn u32(&mut self) -> u32 {
        self.array().map_or(0, u32::from_le_bytes)
    }
    pub(crate) fn u64(&mut self) -> u64 {
        self.array().map_or(0, u64::from_le_bytes)
    }
    pub(crate) fn f32(&mut self) -> f32 {
        self.array().map_or(0.0, f32::from_le_bytes)
    }
    pub(crate) fn f64(&mut self) -> f64 {
        self.array().map_or(0.0, f64::from_le_bytes)
    }
    pub(crate) fn f64_or(&mut self, fallback: f64) -> f64 {
        self.array().map_or(fallback, f64::from_le_bytes)
    }
    /// How many items a list says it has, no more than could be there.
    fn count(&mut self, item_bytes: usize) -> usize {
        let n = self.u32() as usize;
        n.min((self.data.len() - self.at.min(self.data.len())) / item_bytes.max(1))
    }
    pub(crate) fn str(&mut self) -> String {
        let n = self.u32() as usize;
        self.take(n).map(|b| String::from_utf8_lossy(b).into_owned()).unwrap_or_default()
    }
    pub(crate) fn blob(&mut self) -> &'a [u8] {
        let n = usize::try_from(self.u64()).unwrap_or(usize::MAX);
        self.take(n).unwrap_or(&[])
    }
    pub(crate) fn strs(&mut self) -> Vec<String> {
        let n = self.count(4);
        (0..n).map(|_| self.str()).collect()
    }
    pub(crate) fn f32s(&mut self) -> Vec<f32> {
        let n = self.count(4);
        (0..n).map(|_| self.f32()).collect()
    }
    pub(crate) fn f64s(&mut self) -> Vec<f64> {
        let n = self.count(8);
        (0..n).map(|_| self.f64()).collect()
    }
    pub(crate) fn map(&mut self) -> BTreeMap<String, String> {
        let n = self.count(8);
        (0..n).map(|_| (self.str(), self.str())).collect()
    }
    pub(crate) fn picture(&mut self) -> Option<Picture> {
        let width = usize::try_from(self.u64()).ok()?;
        let height = usize::try_from(self.u64()).ok()?;
        let depth = Depth::from_code(self.u8())?;
        let bytes = self.blob();
        let row = width.checked_mul(depth.pixel_bytes())?;
        Picture::from_bytes(width, height, depth, row, bytes)
    }
}

fn kind_code(kind: ControlKind) -> u8 {
    match kind {
        ControlKind::Number => 0,
        ControlKind::Toggle => 1,
        ControlKind::Choice => 2,
        ControlKind::Colour => 3,
        ControlKind::Text => 4,
        ControlKind::Button => 5,
        ControlKind::GroupBegin => 6,
        ControlKind::GroupEnd => 7,
        ControlKind::Input => 8,
    }
}

fn kind_of(code: u8) -> ControlKind {
    match code {
        1 => ControlKind::Toggle,
        2 => ControlKind::Choice,
        3 => ControlKind::Colour,
        4 => ControlKind::Text,
        5 => ControlKind::Button,
        6 => ControlKind::GroupBegin,
        7 => ControlKind::GroupEnd,
        8 => ControlKind::Input,
        _ => ControlKind::Number,
    }
}

fn mode_code(mode: TextMode) -> u8 {
    match mode {
        TextMode::SingleLine => 0,
        TextMode::MultiLine => 1,
        TextMode::FilePath => 2,
        TextMode::FolderPath => 3,
        TextMode::Label => 4,
    }
}

fn mode_of(code: u8) -> TextMode {
    match code {
        1 => TextMode::MultiLine,
        2 => TextMode::FilePath,
        3 => TextMode::FolderPath,
        4 => TextMode::Label,
        _ => TextMode::SingleLine,
    }
}

fn effect_kind_code(kind: EffectKind) -> u8 {
    match kind {
        EffectKind::Filter => 0,
        EffectKind::Transition => 1,
        EffectKind::Generator => 2,
        EffectKind::Retimer => 3,
    }
}

fn effect_kind_of(code: u8) -> EffectKind {
    match code {
        1 => EffectKind::Transition,
        2 => EffectKind::Generator,
        3 => EffectKind::Retimer,
        _ => EffectKind::Filter,
    }
}

/// An effect as the plug-in host describes it (writeEntry); its handle stays
/// behind.
pub(crate) fn write_entry(w: &mut Writer, e: &EffectEntry) {
    w.str(&e.name);
    w.str(&e.group);
    w.str(&e.identifier);
    w.str(&e.binary);
    w.bool(e.other_frames);
    w.u8(effect_kind_code(e.kind));
    w.i32(e.card);
    w.u32(e.controls.len() as u32);
    for c in &e.controls {
        w.u8(kind_code(c.kind));
        w.str(&c.id);
        w.str(&c.label);
        w.f64(c.minimum);
        w.f64(c.maximum);
        w.f64(c.initial);
        w.f64(c.step);
        w.strs(&c.choices);
        for v in c.colour {
            w.f64(v);
        }
        w.str(&c.text);
        w.u8(mode_code(c.text_mode));
        w.bool(c.open);
        w.bool(c.optional);
        w.bool(c.mask);
        w.str(&c.point);
        w.i32(c.axis);
        w.bool(c.normalised);
    }
    w.map(&e.hidden);
}

pub(crate) fn read_entry(r: &mut Reader) -> EffectEntry {
    let mut e = EffectEntry {
        name: r.str(),
        group: r.str(),
        identifier: r.str(),
        binary: r.str(),
        other_frames: r.bool(),
        kind: effect_kind_of(r.u8()),
        card: r.i32(),
        ..EffectEntry::default()
    };
    let count = r.count(1);
    for _ in 0..count {
        let mut c = Control { kind: kind_of(r.u8()), id: r.str(), label: r.str(), ..Control::default() };
        c.minimum = r.f64();
        c.maximum = r.f64();
        c.initial = r.f64();
        c.step = r.f64();
        c.choices = r.strs();
        for v in &mut c.colour {
            *v = r.f64();
        }
        c.text = r.str();
        c.text_mode = mode_of(r.u8());
        c.open = r.bool();
        c.optional = r.bool();
        c.mask = r.bool();
        c.point = r.str();
        c.axis = r.i32_or(-1);
        c.normalised = r.bool();
        e.controls.push(c);
    }
    e.hidden = r.map();
    e
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_entry_goes_across_as_it_was() {
        let mut e = EffectEntry { name: "Glow".into(), group: "Light".into(), kind: EffectKind::Transition, card: 1, ..Default::default() };
        e.controls.push(Control { kind: ControlKind::Colour, id: "tint".into(), colour: [0.1, 0.2, 0.3, 0.4], ..Default::default() });
        e.controls.push(Control {
            kind: ControlKind::Text,
            id: "note".into(),
            text: "hello".into(),
            text_mode: TextMode::Label,
            axis: 1,
            point: "centre".into(),
            ..Default::default()
        });
        e.hidden.insert("look".into(), "warm".into());
        let mut w = Writer::new();
        write_entry(&mut w, &e);
        let back = read_entry(&mut Reader::new(&w.bytes));
        assert_eq!(back.name, e.name);
        assert_eq!(back.kind, e.kind);
        assert_eq!(back.controls, e.controls);
        assert_eq!(back.hidden, e.hidden);
        // Cut short, it reads what is there and defaults the rest.
        let short = read_entry(&mut Reader::new(&w.bytes[..10]));
        assert!(short.controls.is_empty());
    }
}
