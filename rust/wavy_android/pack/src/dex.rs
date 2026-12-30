//! The classes Android wants to make itself (classes.dex, format 035).
//!
//! What the system makes or calls by itself has to be a class of Java's: the window's
//! activity, one who hears a dialog's buttons, a view an input method types into. There is
//! not a line of Java in the program: these classes say of each call that it is answered
//! by the program (`native`; wavy_window's android/mod.rs, `answer`), and the one thing
//! each does itself is to have its parent made.

use std::collections::{BTreeMap, BTreeSet};

struct Class {
    name: &'static str,
    parent: &'static str,
    /// What else it can be taken for.
    speaks: &'static [&'static str],
    /// What it is made with, as its parent is.
    made_with: &'static [&'static str],
    /// A number each one has.
    number: Option<&'static str>,
    /// What it is asked: name, with what, what it gives.
    calls: &'static [(&'static str, &'static [&'static str], &'static str)],
}

const CLASSES: [Class; 4] = [
    Class {
        name: "Lcom/wavyflo/Heard;",
        parent: "Ljava/lang/Object;",
        speaks: &["Landroid/content/DialogInterface$OnCancelListener;", "Landroid/content/DialogInterface$OnClickListener;", "Landroid/view/View$OnApplyWindowInsetsListener;"],
        made_with: &[],
        number: Some("id"),
        calls: &[
            ("onClick", &["Landroid/content/DialogInterface;", "I"], "V"),
            ("onCancel", &["Landroid/content/DialogInterface;"], "V"),
            ("onApplyWindowInsets", &["Landroid/view/View;", "Landroid/view/WindowInsets;"], "Landroid/view/WindowInsets;"),
        ],
    },
    Class {
        name: "Lcom/wavyflo/Typing;",
        parent: "Landroid/view/View;",
        speaks: &[],
        made_with: &["Landroid/content/Context;"],
        number: None,
        calls: &[("onCheckIsTextEditor", &[], "Z"), ("onCreateInputConnection", &["Landroid/view/inputmethod/EditorInfo;"], "Landroid/view/inputmethod/InputConnection;")],
    },
    Class {
        name: "Lcom/wavyflo/Window;",
        parent: "Landroid/app/NativeActivity;",
        speaks: &[],
        made_with: &[],
        number: None,
        calls: &[("onActivityResult", &["I", "I", "Landroid/content/Intent;"], "V"), ("onNewIntent", &["Landroid/content/Intent;"], "V")],
    },
    Class {
        name: "Lcom/wavyflo/Words;",
        parent: "Landroid/view/inputmethod/BaseInputConnection;",
        speaks: &[],
        made_with: &["Landroid/view/View;", "Z"],
        number: None,
        calls: &[
            ("setComposingText", &["Ljava/lang/CharSequence;", "I"], "Z"),
            ("commitText", &["Ljava/lang/CharSequence;", "I"], "Z"),
            ("finishComposingText", &[], "Z"),
            ("deleteSurroundingText", &["I", "I"], "Z"),
            ("performEditorAction", &["I"], "Z"),
            ("sendKeyEvent", &["Landroid/view/KeyEvent;"], "Z"),
        ],
    },
];

/// What is taken and given, by the types' names: what a call is told apart by besides its
/// own name.
type Proto = (&'static str, Vec<&'static str>);

fn shorty(proto: &Proto) -> String {
    std::iter::once(&proto.0).chain(&proto.1).map(|t| if t.len() > 1 { 'L' } else { t.chars().next().unwrap_or('V') }).collect()
}

/// A number in as few bytes as it needs (ULEB128).
fn short(out: &mut Vec<u8>, mut n: u32) {
    while n >= 0x80 {
        out.push(n as u8 | 0x80);
        n >>= 7;
    }
    out.push(n as u8);
}

fn at_border(out: &mut Vec<u8>, border: usize) {
    out.resize(out.len().next_multiple_of(border), 0);
}

fn p16(out: &mut Vec<u8>, n: usize) {
    out.extend_from_slice(&(n as u16).to_le_bytes());
}

fn p32(out: &mut Vec<u8>, n: usize) {
    out.extend_from_slice(&(n as u32).to_le_bytes());
}

/// The file with all of them.
pub fn classes() -> Vec<u8> {
    build(&CLASSES)
}

fn build(classes: &[Class]) -> Vec<u8> {
    const INIT: &str = "<init>";
    // Every table is in the order of what is in it: names by their letters, the others by
    // the places of what they are made of.
    let mut protos: BTreeSet<Proto> = BTreeSet::new();
    // (class, name, proto), and (class, name) for the numbers.
    let mut methods: BTreeSet<(&str, &str, Proto)> = BTreeSet::new();
    let mut types: BTreeSet<&str> = BTreeSet::from(["V", "I"]);
    for c in classes {
        let made: Proto = ("V", c.made_with.to_vec());
        methods.insert((c.name, INIT, made.clone()));
        methods.insert((c.parent, INIT, made.clone()));
        protos.insert(made);
        for (name, with, gives) in c.calls {
            let proto: Proto = (gives, with.to_vec());
            methods.insert((c.name, name, proto.clone()));
            protos.insert(proto);
        }
        types.extend([c.name, c.parent].into_iter().chain(c.speaks.iter().copied()));
    }
    for (gives, with) in &protos {
        types.insert(gives);
        types.extend(with);
    }
    let mut strings: BTreeSet<String> = types.iter().map(|t| t.to_string()).collect();
    strings.extend(protos.iter().map(shorty));
    strings.extend(methods.iter().map(|m| m.1.to_string()));
    strings.extend(classes.iter().filter_map(|c| c.number).map(str::to_string));

    let string: BTreeMap<&str, usize> = strings.iter().enumerate().map(|(k, s)| (s.as_str(), k)).collect();
    // (By the names' places, which is by their letters.)
    let type_at: BTreeMap<&str, usize> = types.iter().enumerate().map(|(k, t)| (*t, k)).collect();
    let mut protos: Vec<Proto> = protos.into_iter().collect();
    protos.sort_by_key(|p| (type_at[p.0], p.1.iter().map(|t| type_at[t]).collect::<Vec<_>>()));
    let proto_at: BTreeMap<&Proto, usize> = protos.iter().enumerate().map(|(k, p)| (p, k)).collect();
    let mut methods: Vec<_> = methods.into_iter().collect();
    methods.sort_by_key(|m| (type_at[m.0], string[m.1], proto_at[&m.2]));
    let method_at = |class: &str, name: &str, proto: &Proto| methods.iter().position(|m| m.0 == class && m.1 == name && m.2 == *proto).expect("put in above");
    let fields: Vec<(&str, &str)> = {
        let mut all: Vec<_> = classes.iter().filter_map(|c| c.number.map(|n| (c.name, n))).collect();
        all.sort_by_key(|f| (type_at[f.0], string[f.1]));
        all
    };

    const HEADER: usize = 0x70;
    let strings_from = HEADER;
    let types_from = strings_from + 4 * strings.len();
    let protos_from = types_from + 4 * types.len();
    let fields_from = protos_from + 12 * protos.len();
    let methods_from = fields_from + 8 * fields.len();
    let classes_from = methods_from + 8 * methods.len();
    let data_from = classes_from + 32 * classes.len();

    // What the tables point at, one kind after the other.
    let mut data: Vec<u8> = Vec::new();
    let here = |data: &Vec<u8>| data_from + data.len();
    let mut lists: BTreeMap<Vec<&str>, usize> = BTreeMap::new();
    let all_lists = protos.iter().map(|p| p.1.clone()).chain(classes.iter().map(|c| c.speaks.to_vec())).filter(|l| !l.is_empty()).collect::<BTreeSet<_>>();
    let lists_from = here(&data);
    for list in all_lists {
        at_border(&mut data, 4);
        lists.insert(list.clone(), here(&data));
        p32(&mut data, list.len());
        for t in &list {
            p16(&mut data, type_at[t]);
        }
    }
    at_border(&mut data, 4);
    // How each is made: its parent is, with the same (invoke-direct, return-void).
    let codes_from = here(&data);
    let mut codes = Vec::new();
    for c in classes {
        at_border(&mut data, 4);
        codes.push(here(&data));
        let count = 1 + c.made_with.len();
        for n in [count, count, count, 0] {
            p16(&mut data, n);
        }
        p32(&mut data, 0);
        p32(&mut data, 4);
        let order = (0..count).fold(0, |all, k| all | k << (4 * k));
        for n in [0x70 | count << 12, method_at(c.parent, INIT, &("V", c.made_with.to_vec())), order, 0x0e] {
            p16(&mut data, n);
        }
    }
    let texts_from = here(&data);
    let mut texts = Vec::new();
    for s in &strings {
        texts.push(here(&data));
        short(&mut data, s.len() as u32);
        data.extend_from_slice(s.as_bytes());
        data.push(0);
    }
    const PUBLIC: u32 = 0x1;
    const NATIVE: u32 = 0x100;
    const MAKER: u32 = 0x1_0000;
    let bodies_from = here(&data);
    let mut bodies = Vec::new();
    for (c, &code) in classes.iter().zip(&codes) {
        bodies.push(here(&data));
        for n in [0, c.number.iter().count(), 1, c.calls.len()] {
            short(&mut data, n as u32);
        }
        if let Some(name) = c.number {
            let at = fields.iter().position(|f| *f == (c.name, name)).expect("put in above");
            short(&mut data, at as u32);
            short(&mut data, PUBLIC);
        }
        short(&mut data, method_at(c.name, INIT, &("V", c.made_with.to_vec())) as u32);
        short(&mut data, PUBLIC | MAKER);
        short(&mut data, code as u32);
        let mut calls: Vec<usize> = c.calls.iter().map(|(name, with, gives)| method_at(c.name, name, &(gives, with.to_vec()))).collect();
        calls.sort_unstable();
        let mut before = 0;
        for at in calls {
            short(&mut data, (at - before) as u32);
            before = at;
            short(&mut data, PUBLIC | NATIVE);
            short(&mut data, 0);
        }
    }
    at_border(&mut data, 4);
    let map_from = here(&data);
    let map = [
        (0x0000, 1, 0),
        (0x0001, strings.len(), strings_from),
        (0x0002, types.len(), types_from),
        (0x0003, protos.len(), protos_from),
        (0x0004, fields.len(), fields_from),
        (0x0005, methods.len(), methods_from),
        (0x0006, classes.len(), classes_from),
        (0x1001, lists.len(), lists_from),
        (0x2001, classes.len(), codes_from),
        (0x2002, strings.len(), texts_from),
        (0x2000, classes.len(), bodies_from),
        (0x1000, 1, map_from),
    ];
    let map: Vec<_> = map.into_iter().filter(|m| m.1 > 0).collect();
    p32(&mut data, map.len());
    for (kind, count, from) in map {
        p16(&mut data, kind);
        p16(&mut data, 0);
        p32(&mut data, count);
        p32(&mut data, from);
    }

    let mut out = b"dex\n035\0".to_vec();
    out.resize(32, 0);
    let from = |count: usize, from: usize| if count == 0 { 0 } else { from };
    for n in [data_from + data.len(), HEADER, 0x1234_5678, 0, 0, map_from] {
        p32(&mut out, n);
    }
    for (count, at) in [(strings.len(), strings_from), (types.len(), types_from), (protos.len(), protos_from), (fields.len(), fields_from), (methods.len(), methods_from), (classes.len(), classes_from), (data.len(), data_from)] {
        p32(&mut out, count);
        p32(&mut out, from(count, at));
    }
    debug_assert_eq!(out.len(), HEADER);
    for at in texts {
        p32(&mut out, at);
    }
    for t in &types {
        p32(&mut out, string[t]);
    }
    for p in &protos {
        p32(&mut out, string[shorty(p).as_str()]);
        p32(&mut out, type_at[p.0]);
        p32(&mut out, lists.get(&p.1).copied().unwrap_or(0));
    }
    for f in &fields {
        p16(&mut out, type_at[f.0]);
        p16(&mut out, type_at["I"]);
        p32(&mut out, string[f.1]);
    }
    for m in &methods {
        p16(&mut out, type_at[m.0]);
        p16(&mut out, proto_at[&m.2]);
        p32(&mut out, string[m.1]);
    }
    for (c, body) in classes.iter().zip(bodies) {
        let speaks = lists.get(&c.speaks.to_vec()).copied().unwrap_or(0);
        const NONE: usize = 0xffff_ffff;
        for n in [type_at[c.name], PUBLIC as usize, type_at[c.parent], speaks, NONE, 0, body, 0] {
            p32(&mut out, n);
        }
    }
    out.extend(data);
    let mark = sha1(&out[32..]);
    out[12..32].copy_from_slice(&mark);
    let sum = adler32(&out[12..]);
    out[8..12].copy_from_slice(&sum.to_le_bytes());
    out
}

fn adler32(data: &[u8]) -> u32 {
    let (mut a, mut b) = (1u32, 0u32);
    for &byte in data {
        a = (a + u32::from(byte)) % 65521;
        b = (b + a) % 65521;
    }
    b << 16 | a
}

/// SHA-1, which the format marks the file with.
fn sha1(data: &[u8]) -> [u8; 20] {
    let mut h: [u32; 5] = [0x6745_2301, 0xEFCD_AB89, 0x98BA_DCFE, 0x1032_5476, 0xC3D2_E1F0];
    let mut message = data.to_vec();
    message.push(0x80);
    while message.len() % 64 != 56 {
        message.push(0);
    }
    message.extend_from_slice(&((data.len() as u64) * 8).to_be_bytes());
    for block in message.chunks(64) {
        let mut w = [0u32; 80];
        for (i, word) in block.chunks(4).enumerate() {
            w[i] = u32::from_be_bytes([word[0], word[1], word[2], word[3]]);
        }
        for i in 16..80 {
            w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1);
        }
        let [mut a, mut b, mut c, mut d, mut e] = h;
        for (i, &word) in w.iter().enumerate() {
            let (f, k) = match i {
                0..=19 => ((b & c) | (!b & d), 0x5A82_7999),
                20..=39 => (b ^ c ^ d, 0x6ED9_EBA1),
                40..=59 => ((b & c) | (b & d) | (c & d), 0x8F1B_BCDC),
                _ => (b ^ c ^ d, 0xCA62_C1D6),
            };
            let t = a.rotate_left(5).wrapping_add(f).wrapping_add(e).wrapping_add(k).wrapping_add(word);
            e = d;
            d = c;
            c = b.rotate_left(30);
            b = a;
            a = t;
        }
        for (s, v) in h.iter_mut().zip([a, b, c, d, e]) {
            *s = s.wrapping_add(v);
        }
    }
    let mut out = [0u8; 20];
    for (chunk, word) in out.chunks_mut(4).zip(h) {
        chunk.copy_from_slice(&word.to_be_bytes());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn u32_at(d: &[u8], at: usize) -> usize {
        u32::from_le_bytes(d[at..at + 4].try_into().unwrap()) as usize
    }

    #[test]
    fn sums_are_the_known_ones() {
        assert_eq!(adler32(b"Wikipedia"), 0x11E6_0398);
        let hex: String = sha1(b"abc").iter().map(|b| format!("{b:02x}")).collect();
        assert_eq!(hex, "a9993e364706816aba3e25717850c26c9cd0d89d");
    }

    /// The names are in order, each once, and every table lies where the header says.
    #[test]
    fn the_file_is_in_order() {
        let d = classes();
        assert_eq!(u32_at(&d, 32), d.len());
        assert_eq!(&d[..8], b"dex\n035\0");
        let (count, from) = (u32_at(&d, 56), u32_at(&d, 60));
        let names: Vec<String> = (0..count)
            .map(|k| {
                let at = u32_at(&d, from + 4 * k);
                String::from_utf8(d[at + 1..at + 1 + usize::from(d[at])].to_vec()).unwrap()
            })
            .collect();
        assert!(names.windows(2).all(|w| w[0] < w[1]), "{names:?}");
        assert!(names.iter().any(|n| n == "Lcom/wavyflo/Window;"));
        // Every section of the map begins where the one before it is over.
        let map = u32_at(&d, 52);
        let froms: Vec<usize> = (0..u32_at(&d, map)).map(|k| u32_at(&d, map + 4 + 12 * k + 8)).collect();
        assert!(froms.windows(2).all(|w| w[0] < w[1]), "{froms:?}");
        assert_eq!(map + 4 + 12 * froms.len(), d.len());
    }
}
