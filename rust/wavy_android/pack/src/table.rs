//! Android's own formats for what a program says of itself: the manifest and other XML in
//! binary, and the table (resources.arsc) by which a number is a color, or a file.

/// The numbers of the attributes used here, as android.R.attr has them: the system goes
/// by these alone. (Read out of its own table, framework-res.apk of Android 15; they are
/// the same in every version.)
const NAMES: &[(&str, u32)] = &[
    ("theme", 0x0101_0000),
    ("label", 0x0101_0001),
    ("icon", 0x0101_0002),
    ("name", 0x0101_0003),
    ("hasCode", 0x0101_000c),
    ("debuggable", 0x0101_000f),
    ("exported", 0x0101_0010),
    ("launchMode", 0x0101_001d),
    ("configChanges", 0x0101_001f),
    ("value", 0x0101_0024),
    ("mimeType", 0x0101_0026),
    ("drawable", 0x0101_0199),
    ("minSdkVersion", 0x0101_020c),
    ("versionCode", 0x0101_021b),
    ("versionName", 0x0101_021c),
    ("windowSoftInputMode", 0x0101_022b),
    ("targetSdkVersion", 0x0101_0270),
    ("allowBackup", 0x0101_0280),
    ("required", 0x0101_028e),
    ("supportsRtl", 0x0101_03af),
    ("extractNativeLibs", 0x0101_04ea),
    ("usesCleartextTraffic", 0x0101_04ec),
    ("resizeableActivity", 0x0101_04f6),
    ("compileSdkVersion", 0x0101_0572),
    ("compileSdkVersionCodename", 0x0101_0573),
    ("maxSdkVersion", 0x0101_0271),
];

#[derive(Clone, Debug)]
pub enum Value {
    Text(String),
    Number(u32),
    Flags(u32),
    Yes(bool),
    /// Something the table (or the system's) has under this number.
    Of(u32),
}

/// An element: its name, what it says of itself, what is in it.
#[derive(Clone, Debug)]
pub struct Tag {
    name: &'static str,
    says: Vec<(&'static str, Value)>,
    /// What it says without being one of Android's words.
    pub plain: Vec<(&'static str, String)>,
    holds: Vec<Tag>,
}

impl Tag {
    pub fn new(name: &'static str, says: &[(&'static str, Value)], holds: Vec<Tag>) -> Tag {
        Tag { name, says: says.to_vec(), plain: Vec::new(), holds }
    }

    fn all<'a>(&'a self, into: &mut Vec<&'a Tag>) {
        into.push(self);
        for tag in &self.holds {
            tag.all(into);
        }
    }
}

fn p8(out: &mut Vec<u8>, n: u8) {
    out.push(n);
}

fn p16(out: &mut Vec<u8>, n: usize) {
    out.extend_from_slice(&(n as u16).to_le_bytes());
}

fn p32(out: &mut Vec<u8>, n: u32) {
    out.extend_from_slice(&n.to_le_bytes());
}

const NOTHING: u32 = 0xffff_ffff;

/// A piece of such a file: its kind, how long what comes before its body is with these
/// eight bytes, how long all of it is.
fn piece(kind: usize, head: &[u8], body: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(8 + head.len() + body.len());
    p16(&mut out, kind);
    p16(&mut out, 8 + head.len());
    p32(&mut out, (8 + head.len() + body.len()) as u32);
    out.extend_from_slice(head);
    out.extend_from_slice(body);
    out
}

/// Texts, each found by its place.
fn texts(all: &[String]) -> Vec<u8> {
    let (mut places, mut body) = (Vec::new(), Vec::new());
    for text in all {
        p32(&mut places, body.len() as u32);
        p16(&mut body, text.encode_utf16().count());
        text.encode_utf16().chain([0]).for_each(|c| p16(&mut body, c.into()));
    }
    body.resize(body.len().next_multiple_of(4), 0);
    let mut head = Vec::new();
    for n in [all.len() as u32, 0, 0, 28 + places.len() as u32, 0] {
        p32(&mut head, n);
    }
    places.extend(body);
    piece(0x0001, &head, &places)
}

/// What a number, a text or a color is written as (Res_value).
fn value(out: &mut Vec<u8>, kind: u8, data: u32) {
    p16(out, 8);
    p8(out, 0);
    p8(out, kind);
    p32(out, data);
}

const REFERENCE: u8 = 0x01;
const TEXT: u8 = 0x03;
const NUMBER: u8 = 0x10;
const FLAGS: u8 = 0x11;
const YES: u8 = 0x12;
const COLOR: u8 = 0x1c;

/// The binary XML of an element and all in it.
pub fn xml(root: &Tag) -> Vec<u8> {
    const SPACE: &str = "http://schemas.android.com/apk/res/android";
    let mut tags = Vec::new();
    root.all(&mut tags);
    let number = |name: &str| NAMES.iter().find(|n| n.0 == name).unwrap_or_else(|| panic!("no number for {name}")).1;
    // First the names that have a number, in the order of those: the list of the numbers
    // is of as many.
    let mut names: Vec<&str> = tags.iter().flat_map(|t| t.says.iter().map(|s| s.0)).collect();
    names.sort_by_key(|n| number(n));
    names.dedup();
    let numbers: Vec<u32> = names.iter().map(|n| number(n)).collect();
    let mut all: Vec<String> = names.iter().map(|n| n.to_string()).collect();
    let mut place = |text: &str, among: std::ops::RangeFrom<usize>| -> u32 {
        let found = all.iter().skip(among.start).position(|t| t == text).map(|k| k + among.start);
        found.unwrap_or_else(|| {
            all.push(text.into());
            all.len() - 1
        }) as u32
    };
    let words = numbers.len();
    let (prefix, space) = (place("android", words..), place(SPACE, words..));
    let mut body = Vec::new();
    // (Each has a line of its source and a remark, of which there are none.)
    let mut line = Vec::new();
    p32(&mut line, 1);
    p32(&mut line, NOTHING);
    let mut both = Vec::new();
    p32(&mut both, prefix);
    p32(&mut both, space);
    body.extend(piece(0x0100, &line, &both));

    fn write(tag: &Tag, line: &[u8], space: u32, number: &dyn Fn(&str) -> u32, place: &mut dyn FnMut(&str, std::ops::RangeFrom<usize>) -> u32, words: usize, body: &mut Vec<u8>) {
        let mut says: Vec<_> = tag.says.iter().collect();
        says.sort_by_key(|s| number(s.0));
        let mut out = Vec::new();
        p32(&mut out, NOTHING);
        let name = place(tag.name, words..);
        p32(&mut out, name);
        for n in [20, 20, says.len() + tag.plain.len(), 0, 0, 0] {
            p16(&mut out, n);
        }
        for (name, what) in says {
            p32(&mut out, space);
            let at = place(name, 0..);
            p32(&mut out, at);
            let (raw, kind, data) = match what {
                Value::Text(text) => {
                    let at = place(text, words..);
                    (at, TEXT, at)
                }
                Value::Number(n) => (NOTHING, NUMBER, *n),
                Value::Flags(n) => (NOTHING, FLAGS, *n),
                Value::Yes(yes) => (NOTHING, YES, if *yes { NOTHING } else { 0 }),
                Value::Of(n) => (NOTHING, REFERENCE, *n),
            };
            p32(&mut out, raw);
            value(&mut out, kind, data);
        }
        for (name, text) in &tag.plain {
            p32(&mut out, NOTHING);
            let at = place(name, words..);
            p32(&mut out, at);
            let at = place(text, words..);
            p32(&mut out, at);
            value(&mut out, TEXT, at);
        }
        body.extend(piece(0x0102, line, &out));
        for tag in &tag.holds {
            write(tag, line, space, number, place, words, body);
        }
        let mut out = Vec::new();
        p32(&mut out, NOTHING);
        p32(&mut out, name);
        body.extend(piece(0x0103, line, &out));
    }
    write(root, &line, space, &number, &mut place, words, &mut body);
    body.extend(piece(0x0101, &line, &both));

    let mut list = Vec::new();
    numbers.iter().for_each(|n| p32(&mut list, *n));
    let mut whole = texts(&all);
    whole.extend(piece(0x0180, &[], &list));
    whole.extend(body);
    piece(0x0003, &[], &whole)
}

enum Thing {
    Color(u32),
    File(&'static str),
}

/// What is there by a number: each of a kind ("color", "drawable"), with a name.
#[derive(Default)]
pub struct Resources {
    kinds: Vec<(&'static str, Vec<(&'static str, Thing, u16)>)>,
}

impl Resources {
    fn add(&mut self, kind: &'static str, name: &'static str, thing: Thing, density: u16) -> u32 {
        let k = self.kinds.iter().position(|k| k.0 == kind).unwrap_or_else(|| {
            self.kinds.push((kind, Vec::new()));
            self.kinds.len() - 1
        });
        let all = &mut self.kinds[k].1;
        all.push((name, thing, density));
        0x7f00_0000 | (k as u32 + 1) << 16 | (all.len() as u32 - 1)
    }

    /// A color (alpha, red, green, blue from the highest byte down), and its number.
    pub fn color(&mut self, name: &'static str, argb: u32) -> u32 {
        self.add("color", name, Thing::Color(argb), 0)
    }

    /// A file of the package, drawn for screens of so many points an inch (0: for all).
    pub fn file(&mut self, kind: &'static str, name: &'static str, path: &'static str, density: u16) -> u32 {
        self.add(kind, name, Thing::File(path), density)
    }

    /// The table of all of them.
    pub fn table(&self, package: &str) -> Vec<u8> {
        let mut paths: Vec<String> = Vec::new();
        let mut names: Vec<String> = Vec::new();
        let mut kinds = Vec::new();
        for (k, (_, all)) in self.kinds.iter().enumerate() {
            let id = k as u8 + 1;
            // That there are so many, none of which goes by the screen, the language, ...
            let mut head = vec![id, 0, 0, 0];
            p32(&mut head, all.len() as u32);
            kinds.extend(piece(0x0202, &head, &vec![0; 4 * all.len()]));
            // And what they are (here all of a kind for the same screens).
            let (mut places, mut entries) = (Vec::new(), Vec::new());
            for (name, thing, _) in all {
                p32(&mut places, entries.len() as u32);
                p16(&mut entries, 8);
                p16(&mut entries, 0);
                p32(&mut entries, names.len() as u32);
                names.push(name.to_string());
                match thing {
                    Thing::Color(argb) => value(&mut entries, COLOR, *argb),
                    Thing::File(path) => {
                        value(&mut entries, TEXT, paths.len() as u32);
                        paths.push(path.to_string());
                    }
                }
            }
            const SCREEN: usize = 64;
            let mut screen = [0u8; SCREEN];
            screen[..4].copy_from_slice(&(SCREEN as u32).to_le_bytes());
            screen[14..16].copy_from_slice(&all.first().map_or(0, |a| a.2).to_le_bytes());
            let mut head = vec![id, 0, 0, 0];
            p32(&mut head, all.len() as u32);
            p32(&mut head, (8 + 12 + SCREEN + places.len()) as u32);
            head.extend_from_slice(&screen);
            places.extend(entries);
            kinds.extend(piece(0x0201, &head, &places));
        }
        let kind_names = texts(&self.kinds.iter().map(|k| k.0.to_string()).collect::<Vec<_>>());
        let names_count = names.len() as u32;
        let names = texts(&names);
        const HEAD: u32 = 288;
        let mut head = Vec::new();
        p32(&mut head, 0x7f);
        let mut name: Vec<u16> = package.encode_utf16().collect();
        name.resize(128, 0);
        name.iter().for_each(|&c| p16(&mut head, c.into()));
        for n in [HEAD, self.kinds.len() as u32, HEAD + kind_names.len() as u32, names_count, 0] {
            p32(&mut head, n);
        }
        let mut body = kind_names;
        body.extend(names);
        body.extend(kinds);
        let mut whole = texts(&paths);
        whole.extend(piece(0x0200, &head, &body));
        piece(0x0002, &1u32.to_le_bytes(), &whole)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Goes through a file piece by piece: they fill it to the last byte.
    fn pieces(d: &[u8]) -> Vec<(u16, usize)> {
        let (mut at, mut out) = (0, Vec::new());
        while at < d.len() {
            let kind = u16::from_le_bytes([d[at], d[at + 1]]);
            let size = u32::from_le_bytes(d[at + 4..at + 8].try_into().unwrap()) as usize;
            assert!(size >= 8 && size % 4 == 0 && at + size <= d.len(), "{kind:#x} at {at}: {size}");
            out.push((kind, size));
            at += size;
        }
        out
    }

    #[test]
    fn an_element_is_opened_and_closed() {
        let d = xml(&Tag::new("a", &[("name", Value::Text("b".into())), ("label", Value::Yes(true))], vec![Tag::new("c", &[], vec![])]));
        assert_eq!(pieces(&d).len(), 1);
        let kinds: Vec<u16> = pieces(&d[8..]).iter().map(|p| p.0).collect();
        assert_eq!(kinds, [0x0001, 0x0180, 0x0100, 0x0102, 0x0102, 0x0103, 0x0103, 0x0101]);
    }

    #[test]
    fn numbers_go_by_kind_and_place() {
        let mut r = Resources::default();
        assert_eq!(r.color("ground", 0xff00_1010), 0x7f01_0000);
        assert_eq!(r.file("drawable", "front", "res/front.png", 640), 0x7f02_0000);
        assert_eq!(r.color("other", 0), 0x7f01_0001);
        let d = r.table("a.b");
        assert_eq!(pieces(&d).len(), 1);
        assert_eq!(pieces(&d[12..]).iter().map(|p| p.0).collect::<Vec<_>>(), [0x0001, 0x0200]);
    }

    #[test]
    fn the_list_of_names_is_without_a_twin() {
        for (k, a) in NAMES.iter().enumerate() {
            assert!(NAMES[k + 1..].iter().all(|b| a.0 != b.0 && a.1 != b.1));
        }
    }
}
