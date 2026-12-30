//! LUT Look (plugins/pack_color.cpp, moved term for term).
//!
//! A look from a .cube file -- the lookup tables that grading tools, cameras
//! and colourists hand round -- laid over the layer. Load .cube File reads one
//! into the project itself, so the look travels with it; Strength mixes it in.
//! A 3D table is read between its points by tetrahedra (as colourists' tools
//! do: a straight run between two colours stays straight), a 1D one channel by
//! channel; colours outside the table's domain are held to its edge.
//!
//! What is kept (WFX_DATA "lut"): "WLUT", version 1, the kind (1 or 3), the
//! points along a side, the domain's low and high corners, the name's length
//! and bytes (padded to 4), then the table: red, green and blue for every
//! point, red changing fastest, as a .cube file lists them.

use std::ffi::{c_char, c_void, CStr};

use wavy_sdk::{
    clamp, divided, each_row, min, number, trunc_i32, value, values, Context, Data, Effect, Parameter, Pixels, Press, Shared,
    WFX_BUTTON, WFX_DATA, WFX_PARAM_STILL, WFX_PER_PIXEL,
};

use crate::lutfile;

const LUT_ID: &CStr = c"lut";
const MOST_3D: u32 = 65;
const MOST_1D: u32 = 65536;

#[derive(Clone)]
struct LutTable {
    kind: i32,
    size: i32,
    low: [f32; 3],
    high: [f32; 3],
    name: Vec<u8>,
    /// parsed, or copied for a prepared state
    table: Vec<f32>,
    /// or read where the project's bytes lie, for one call (null for none)
    kept: *const f32,
    kept_count: usize,
}
impl Default for LutTable {
    fn default() -> LutTable {
        LutTable {
            kind: 0,
            size: 0,
            low: [0.0; 3],
            high: [1.0; 3],
            name: Vec::new(),
            table: Vec::new(),
            kept: std::ptr::null(),
            kept_count: 0,
        }
    }
}
impl LutTable {
    fn values(&self) -> &[f32] {
        if self.kept.is_null() {
            &self.table
        } else {
            // SAFETY: `kept` points at `kept_count` floats of the project's bytes,
            // which stay where they are for the call that read them in place.
            unsafe { std::slice::from_raw_parts(self.kept, self.kept_count) }
        }
    }
}

fn word(out: &mut Vec<u8>, v: u32) {
    for i in 0..4 {
        out.push((v >> (8 * i)) as u8);
    }
}
fn float(out: &mut Vec<u8>, f: f32) {
    word(out, f.to_bits());
}
fn encode(t: &LutTable) -> Vec<u8> {
    let mut out = vec![b'W', b'L', b'U', b'T'];
    word(&mut out, 1);
    word(&mut out, t.kind as u32);
    word(&mut out, t.size as u32);
    for &f in &t.low {
        float(&mut out, f);
    }
    for &f in &t.high {
        float(&mut out, f);
    }
    word(&mut out, t.name.len() as u32);
    out.extend_from_slice(&t.name);
    while out.len() % 4 != 0 {
        out.push(0);
    }
    out.reserve(t.table.len() * 4);
    for &f in &t.table {
        float(&mut out, f);
    }
    out
}

/// How much of what is kept to read: what it is, or the table too -- pointed
/// at where it lies (for one call, while the bytes are there) or copied.
#[derive(Clone, Copy, PartialEq)]
enum Read {
    About,
    InPlace,
    Copy,
}
fn decode(bytes: &[u8], t: &mut LutTable, read: Read) -> bool {
    if bytes.len() < 44 || &bytes[..4] != b"WLUT" {
        return false;
    }
    let mut at = 4usize;
    let end = bytes.len();
    let mut word = |v: &mut u32| {
        if at + 4 > end {
            return false;
        }
        *v = u32::from(bytes[at]) | u32::from(bytes[at + 1]) << 8 | u32::from(bytes[at + 2]) << 16 | u32::from(bytes[at + 3]) << 24;
        at += 4;
        true
    };
    let real = |f: &mut f32, word: &mut dyn FnMut(&mut u32) -> bool| {
        let mut v = 0u32;
        if !word(&mut v) {
            return false;
        }
        *f = f32::from_bits(v);
        f.is_finite()
    };
    let (mut version, mut kind, mut points, mut length) = (0u32, 0u32, 0u32, 0u32);
    if !word(&mut version) || version != 1 || !word(&mut kind) || (kind != 1 && kind != 3) || !word(&mut points) {
        return false;
    }
    if points < 2 || points > if kind == 3 { MOST_3D } else { MOST_1D } {
        return false;
    }
    for f in t.low.iter_mut() {
        if !real(f, &mut word) {
            return false;
        }
    }
    for f in t.high.iter_mut() {
        if !real(f, &mut word) {
            return false;
        }
    }
    for c in 0..3 {
        if !(t.high[c] > t.low[c]) {
            return false;
        }
    }
    if !word(&mut length) {
        return false;
    }
    drop(word);
    if length > 4096 || at + length as usize > end {
        return false;
    }
    t.name = bytes[at..at + length as usize].to_vec();
    at += length as usize;
    at = (at + 3) & !3usize;
    let count = if kind == 3 { points as usize * points as usize * points as usize } else { points as usize };
    if at > end || end - at != count * 12 {
        return false;
    }
    t.kind = kind as i32;
    t.size = points as i32;
    if read == Read::About {
        return true;
    }
    let floats = &bytes[at..];
    if read == Read::InPlace && (floats.as_ptr() as usize) % std::mem::align_of::<f32>() == 0 {
        t.kept = floats.as_ptr() as *const f32;
        t.kept_count = count * 3;
        return true;
    }
    t.table = floats[..count * 12].chunks_exact(4).map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]])).collect();
    true
}

/// A number at the start of `text`, as `std::from_chars` takes one (no
/// leading plus, no spaces): its value and how many bytes it used. None for
/// what is no number, what is not finite (inf, nan) and what is out of range
/// -- too big, or so small it rounds to nought -- as the caller turns all of
/// those away alike.
fn from_chars(text: &[u8]) -> Option<(f32, usize)> {
    let mut at = 0;
    if text.first() == Some(&b'-') {
        at += 1;
    }
    let mut digits = 0;
    let mut nonzero = false;
    while at < text.len() && text[at].is_ascii_digit() {
        nonzero |= text[at] != b'0';
        digits += 1;
        at += 1;
    }
    if at < text.len() && text[at] == b'.' {
        at += 1;
        while at < text.len() && text[at].is_ascii_digit() {
            nonzero |= text[at] != b'0';
            digits += 1;
            at += 1;
        }
    }
    if digits == 0 {
        return None;
    }
    // An exponent counts only with a digit in it.
    if at < text.len() && (text[at] == b'e' || text[at] == b'E') {
        let mut e = at + 1;
        if e < text.len() && (text[e] == b'+' || text[e] == b'-') {
            e += 1;
        }
        if e < text.len() && text[e].is_ascii_digit() {
            while e < text.len() && text[e].is_ascii_digit() {
                e += 1;
            }
            at = e;
        }
    }
    let number = std::str::from_utf8(&text[..at]).ok()?;
    let f: f32 = number.parse().ok()?;
    if !f.is_finite() || (f == 0.0 && nonzero) {
        return None;
    }
    Some((f, at))
}

/// The numbers at the start of `text`, as many as `out` holds, with nothing
/// after them but spaces or a comment. Read the same whatever the system's
/// language writes numbers with.
fn numbers(text: &[u8], out: &mut [f32]) -> bool {
    let mut from = 0;
    for slot in out.iter_mut() {
        while from < text.len() && (text[from] == b' ' || text[from] == b'\t') {
            from += 1;
        }
        if from < text.len() && text[from] == b'+' {
            from += 1;
        }
        let Some((f, used)) = from_chars(&text[from..]) else { return false };
        *slot = f;
        from += used;
    }
    while from < text.len() && (text[from] == b' ' || text[from] == b'\t') {
        from += 1;
    }
    from == text.len() || text[from] == b'#'
}

/// A .cube file's text read into a table; Err with why.
fn parse(text: &[u8], t: &mut LutTable) -> Result<(), String> {
    let (mut size1, mut size3) = (0i32, 0i32);
    let mut low = [0.0f32; 3];
    let mut high = [1.0f32; 3];
    let mut values: Vec<f32> = Vec::new();
    let (mut pos, mut line) = (0usize, 0usize);
    if text.len() >= 3 && text[0] == 0xEF && text[1] == 0xBB && text[2] == 0xBF {
        pos = 3; // a byte-order mark
    }
    while pos < text.len() {
        let stop = text[pos..].iter().position(|&c| c == b'\r' || c == b'\n').map_or(text.len(), |i| pos + i);
        let mut from = pos;
        let end = stop;
        pos = stop + if stop + 1 < text.len() && text[stop] == b'\r' && text[stop + 1] == b'\n' { 2 } else { 1 };
        line += 1;
        while from < end && (text[from] == b' ' || text[from] == b'\t') {
            from += 1;
        }
        if from == end || text[from] == b'#' {
            continue;
        }
        if text[from].is_ascii_alphabetic() {
            let mut space = from;
            while space < end && text[space] != b' ' && text[space] != b'\t' {
                space += 1;
            }
            let key = &text[from..space];
            let name = String::from_utf8_lossy(key).into_owned();
            let mut f = [0.0f32; 3];
            if key == b"LUT_3D_SIZE" || key == b"LUT_1D_SIZE" {
                if !numbers(&text[space..end], &mut f[..1]) || f[0] != f[0].floor() {
                    return Err(format!("{name} is not a whole number"));
                }
                // int(std::clamp(f, -1.f, 1e6f)), as the processor cuts it.
                let whole = trunc_i32(clamp(f[0], -1.0, 1e6));
                if key == b"LUT_3D_SIZE" {
                    size3 = whole;
                } else {
                    size1 = whole;
                }
            } else if key == b"DOMAIN_MIN" || key == b"DOMAIN_MAX" {
                if !numbers(&text[space..end], &mut f) {
                    return Err(format!("{name} is not three numbers"));
                }
                if key == b"DOMAIN_MIN" {
                    low = f;
                } else {
                    high = f;
                }
            } else if key == b"LUT_3D_INPUT_RANGE" || key == b"LUT_1D_INPUT_RANGE" {
                if !numbers(&text[space..end], &mut f[..2]) {
                    return Err(format!("{name} is not two numbers"));
                }
                low = [f[0]; 3];
                high = [f[1]; 3];
            }
            // TITLE and the rest (video range marks and such) say nothing the table needs.
            continue;
        }
        let mut f = [0.0f32; 3];
        if !numbers(&text[from..end], &mut f) {
            return Err(format!("line {line} is not three numbers"));
        }
        values.extend_from_slice(&f);
    }
    if size1 > 0 && size3 > 0 {
        return Err("a 1D and a 3D table in one file".to_string());
    }
    if size3 != 0 && (size3 < 2 || size3 > MOST_3D as i32) {
        return Err(format!("a 3D size of {size3} (2 to {MOST_3D} can be used)"));
    }
    if size1 != 0 && (size1 < 2 || size1 > MOST_1D as i32) {
        return Err(format!("a 1D size of {size1} (2 to {MOST_1D} can be used)"));
    }
    if size1 == 0 && size3 == 0 {
        return Err("no LUT_3D_SIZE or LUT_1D_SIZE".to_string());
    }
    let expected = if size3 > 0 { size3 as usize * size3 as usize * size3 as usize } else { size1 as usize };
    if values.len() != expected * 3 {
        return Err(format!("{} colours where {} were expected", values.len() / 3, expected));
    }
    for c in 0..3 {
        if !(high[c] > low[c]) {
            return Err("a domain whose top is not above its bottom".to_string());
        }
    }
    t.kind = if size3 > 0 { 3 } else { 1 };
    t.size = if size3 > 0 { size3 } else { size1 };
    t.low = low;
    t.high = high;
    t.table = values;
    t.kept = std::ptr::null();
    t.kept_count = 0;
    Ok(())
}

/// The project's LUT, as its bytes: None when the host sent no data, or none
/// of this id.
fn lut_data<'a>(context: &'a Context) -> Option<&'a [u8]> {
    if (context.struct_size as usize) < std::mem::offset_of!(Context, data) + std::mem::size_of::<*const Data>() || context.data.is_null() {
        return None;
    }
    for i in 0..context.data_count.max(0) as usize {
        // SAFETY: the host's `data_count` entries, valid for the call.
        let entry = unsafe { &*context.data.add(i) };
        if !entry.id.is_null() && unsafe { CStr::from_ptr(entry.id) } == LUT_ID {
            if entry.bytes.is_null() || entry.size < 0 {
                return Some(&[]);
            }
            // SAFETY: the host's bytes, `size` of them, valid for the call.
            return Some(unsafe { std::slice::from_raw_parts(entry.bytes, entry.size as usize) });
        }
    }
    None
}

struct LutState {
    lut: LutTable,
    strength: f32,
    step: [f32; 3],
}
// SAFETY: a state is read only once made, and what it keeps in place lies in
// the project's bytes, which stay put for the call that made it.
unsafe impl Sync for LutState {}
unsafe impl Send for LutState {}
impl LutState {
    #[inline(always)]
    fn apply(&self, p: &mut [f32]) {
        let lut = &self.lut;
        if lut.kind == 0 || self.strength <= 0.0 {
            return;
        }
        let n = lut.size as usize;
        let last = lut.size - 1;
        let t = lut.values();
        for q in p.chunks_exact_mut(4) {
            if q[3] <= 0.0 {
                continue;
            }
            let mut at = [0.0f32; 3];
            // Held to the table's edge; a NaN reads as its bottom, never as an index.
            for c in 0..3 {
                let u = (q[c] - lut.low[c]) * self.step[c];
                at[c] = (if u > 0.0 { if u < 1.0 { u } else { 1.0 } } else { 0.0 }) * last as f32;
            }
            let mut out = [0.0f32; 3];
            if lut.kind == 1 {
                for c in 0..3 {
                    let i = min(at[c] as i32, last - 1) as usize;
                    let f = at[c] - i as f32;
                    out[c] = t[i * 3 + c] + (t[(i + 1) * 3 + c] - t[i * 3 + c]) * f;
                }
            } else {
                let r = min(at[0] as i32, last - 1) as usize;
                let g = min(at[1] as i32, last - 1) as usize;
                let b = min(at[2] as i32, last - 1) as usize;
                let fr = at[0] - r as f32;
                let fg = at[1] - g as f32;
                let fb = at[2] - b as f32;
                let (sr, sg, sb) = (3usize, n * 3, n * n * 3);
                let c000 = r * sr + g * sg + b * sb;
                let c111 = c000 + sr + sg + sb;
                // The tetrahedron the colour lies in: from the corner below it to the
                // one above, through the two between along its largest steps first.
                let (c1, c2, w0, w1, w2, w3);
                if fr > fg {
                    if fg > fb {
                        (c1, c2, w0, w1, w2, w3) = (c000 + sr, c000 + sr + sg, 1.0 - fr, fr - fg, fg - fb, fb);
                    } else if fr > fb {
                        (c1, c2, w0, w1, w2, w3) = (c000 + sr, c000 + sr + sb, 1.0 - fr, fr - fb, fb - fg, fg);
                    } else {
                        (c1, c2, w0, w1, w2, w3) = (c000 + sb, c000 + sr + sb, 1.0 - fb, fb - fr, fr - fg, fg);
                    }
                } else if fb > fg {
                    (c1, c2, w0, w1, w2, w3) = (c000 + sb, c000 + sg + sb, 1.0 - fb, fb - fg, fg - fr, fr);
                } else if fb > fr {
                    (c1, c2, w0, w1, w2, w3) = (c000 + sg, c000 + sg + sb, 1.0 - fg, fg - fb, fb - fr, fr);
                } else {
                    (c1, c2, w0, w1, w2, w3) = (c000 + sg, c000 + sr + sg, 1.0 - fg, fg - fr, fr - fb, fb);
                }
                for c in 0..3 {
                    out[c] = t[c000 + c] * w0 + t[c1 + c] * w1 + t[c2 + c] * w2 + t[c111 + c] * w3;
                }
            }
            for c in 0..3 {
                q[c] += (out[c] - q[c]) * self.strength;
            }
        }
    }
}
fn state_from(v: &[f32], context: Option<&Context>, read: Read) -> LutState {
    let mut s = LutState { lut: LutTable::default(), strength: 1.0, step: [1.0; 3] };
    s.strength = clamp(divided(v, 0, 100.0, 100.0), 0.0, 1.0);
    if let Some(bytes) = context.and_then(lut_data) {
        if !decode(bytes, &mut s.lut, read) {
            s.lut = LutTable::default();
        }
    }
    for c in 0..3 {
        s.step[c] = 1.0 / (s.lut.high[c] - s.lut.low[c]);
    }
    s
}

fn is_inert(v: &[f32]) -> bool {
    !(f64::from(value(v, 0, 100.0)) > 0.0)
}
unsafe extern "C" fn lut_inert(v: *const f32, n: i32) -> i32 {
    i32::from(is_inert(values(v, n)))
}
/// A prepared state outlives the call that made it, and so the bytes it was
/// handed: it keeps a copy of the table. process() reads the table in place.
unsafe extern "C" fn lut_prepare(v: *const f32, n: i32, context: *const Context) -> *mut c_void {
    let context = Context::read(context);
    Box::into_raw(Box::new(state_from(values(v, n), context.as_ref(), Read::Copy))) as *mut c_void
}
unsafe extern "C" fn lut_span(p: *mut f32, count: i32, state: *const c_void) {
    if p.is_null() || count <= 0 || state.is_null() {
        return;
    }
    (*(state as *const LutState)).apply(std::slice::from_raw_parts_mut(p, count as usize * 4));
}
unsafe extern "C" fn lut_release(state: *mut c_void) {
    if !state.is_null() {
        drop(Box::from_raw(state as *mut LutState));
    }
}
unsafe extern "C" fn lut_process(
    pixels: *mut c_void,
    width: i32,
    height: i32,
    stride: i32,
    v: *const f32,
    n: i32,
    context: *const Context,
) -> i32 {
    let Some(context) = Context::read(context) else { return 1 };
    if context.depth != 32 {
        return 1;
    }
    let v = values(v, n);
    if is_inert(v) {
        return 0;
    }
    let state = state_from(v, Some(&context), Read::InPlace);
    if state.lut.kind == 0 {
        return 0;
    }
    let state = &state;
    each_row(Pixels::new(pixels, stride), width, height, &context, #[inline(always)] |_, row| state.apply(row));
    0
}

fn about(t: &LutTable) -> String {
    if t.kind == 3 {
        format!("{}-point 3D LUT", t.size)
    } else {
        format!("{}-entry 1D LUT", t.size)
    }
}
unsafe extern "C" fn lut_describe(context: *const Context, text: *mut c_char, capacity: i32) -> i32 {
    if text.is_null() || capacity <= 0 {
        return 0;
    }
    let context = Context::read(context);
    let mut t = LutTable::default();
    let line: Vec<u8> = match context.as_ref().and_then(lut_data) {
        Some(bytes) if decode(bytes, &mut t, Read::About) => {
            let mut line = if t.name.is_empty() { b"LUT".to_vec() } else { t.name.clone() };
            line.extend_from_slice(b", ");
            line.extend_from_slice(about(&t).as_bytes());
            line
        }
        _ => b"No LUT yet: press Load .cube File".to_vec(),
    };
    let length = line.len().min(capacity as usize - 1);
    std::ptr::copy_nonoverlapping(line.as_ptr(), text as *mut u8, length);
    *text.add(length) = 0;
    length as i32
}

/// Load .cube File asks for one and keeps it in the project; Remove LUT lets
/// the layer show as it was.
unsafe extern "C" fn lut_pressed(button: *const c_char, press: *const Press) -> i32 {
    if button.is_null() || press.is_null() {
        return 1;
    }
    let press = &*press;
    let Some(set_data) = press.set_data else { return 1 };
    // The text as a C string, cut where a NUL would cut it.
    let say = |text: &[u8]| {
        if let Some(message) = press.message {
            let mut line = text.to_vec();
            if let Some(nul) = line.iter().position(|&c| c == 0) {
                line.truncate(nul);
            }
            line.push(0);
            message(press.host, line.as_ptr() as *const c_char);
        }
    };
    let button = CStr::from_ptr(button);
    if button == c"remove" {
        set_data(press.host, LUT_ID.as_ptr(), std::ptr::null(), 0);
        say(b"LUT removed: the layer shows as it was.");
        return 0;
    }
    if button != c"load" {
        return 1;
    }
    let Some(path) = lutfile::choose() else { return 1 };
    let name = match path.rfind(['/', '\\']) {
        Some(slash) => path[slash + 1..].to_string(),
        None => path.clone(),
    };
    let Some(text) = lutfile::read(&path, 64usize << 20) else {
        say(format!("LUT Look: {name} could not be read.").as_bytes());
        return 1;
    };
    let mut t = LutTable::default();
    if let Err(why) = parse(&text, &mut t) {
        say(format!("LUT Look: {name} is not a .cube LUT that can be used ({why}).").as_bytes());
        return 1;
    }
    t.name = name.clone().into_bytes();
    let bytes = encode(&t);
    set_data(press.host, LUT_ID.as_ptr(), bytes.as_ptr(), bytes.len() as i32);
    say(format!("Loaded {name}, a {}. It is kept in the project.", about(&t)).as_bytes());
    0
}

/// What the layer keeps for the effect, set by its buttons: no value, no unit.
const fn data(id: &'static CStr, label: &'static CStr) -> Parameter {
    let mut p = number(id, label, 0.0, 0.0, 0.0, 0.0, None, None);
    p.kind = WFX_DATA;
    p.flags = WFX_PARAM_STILL;
    p
}
const fn button(id: &'static CStr, label: &'static CStr) -> Parameter {
    let mut p = data(id, label);
    p.kind = WFX_BUTTON;
    p
}
static PARAMETERS: Shared<[Parameter; 4]> = Shared([
    data(LUT_ID, c"LUT"),
    button(c"load", c"Load .cube File\u{2026}"),
    button(c"remove", c"Remove LUT"),
    number(c"strength", c"Strength", 0.0, 100.0, 100.0, 1.0, Some(c" %"), None),
]);
static HELP: Shared<[*const c_char; 4]> = Shared([
    c"The LUT, kept in the project".as_ptr(),
    c"Choose a .cube LUT; it is copied into the project, so the look goes where the project goes".as_ptr(),
    c"Take the LUT off again".as_ptr(),
    c"How much of the look is laid over the layer".as_ptr(),
]);

/// Per pixel, but no shader: its table lives in the project, not in values.
pub const fn effect() -> Effect {
    Effect {
        process: Some(lut_process),
        inert: Some(lut_inert),
        prepare: Some(lut_prepare),
        span: Some(lut_span),
        release: Some(lut_release),
        pressed: Some(lut_pressed),
        describe: Some(lut_describe),
        help: HELP.0.as_ptr(),
        ..Effect::new(c"LUT Look", c"LUT Look", c"Color Correction", 4, WFX_PER_PIXEL, &PARAMETERS.0).at_any_size()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CUBE: &str = "TITLE \"a\"\n# a comment\nLUT_3D_SIZE 2\nDOMAIN_MIN 0 0 0\nDOMAIN_MAX 1 1 1\n\
        0 0 0\n1 0 0\n0 1 0\n1 1 0\n0 0 1\n1 0 1\n0 1 1\n1 1 1\n";

    #[test]
    fn a_cube_file_is_read_kept_and_read_back() {
        let mut t = LutTable::default();
        parse(CUBE.as_bytes(), &mut t).unwrap();
        assert_eq!((t.kind, t.size, t.table.len()), (3, 2, 24));
        t.name = b"look.cube".to_vec();
        let bytes = encode(&t);
        let mut back = LutTable::default();
        assert!(decode(&bytes, &mut back, Read::Copy));
        assert_eq!(back.table, t.table);
        assert_eq!(back.name, t.name);
        assert_eq!(about(&back), "2-point 3D LUT");
    }

    #[test]
    fn an_identity_table_leaves_a_colour_as_it_is() {
        let mut t = LutTable::default();
        parse(CUBE.as_bytes(), &mut t).unwrap();
        let state = LutState { lut: t, strength: 1.0, step: [1.0; 3] };
        let mut p = [0.2f32, 0.6, 0.9, 1.0];
        state.apply(&mut p);
        assert!((p[0] - 0.2).abs() < 1e-6 && (p[1] - 0.6).abs() < 1e-6 && (p[2] - 0.9).abs() < 1e-6);
    }

    #[test]
    fn what_is_not_a_table_says_why() {
        let mut t = LutTable::default();
        assert_eq!(parse(b"LUT_3D_SIZE 2\n1 2\n", &mut t).unwrap_err(), "line 2 is not three numbers");
        assert_eq!(parse(b"1 2 3\n", &mut t).unwrap_err(), "no LUT_3D_SIZE or LUT_1D_SIZE");
        assert_eq!(parse(b"LUT_3D_SIZE 2.5\n", &mut t).unwrap_err(), "LUT_3D_SIZE is not a whole number");
    }

    #[test]
    fn numbers_as_from_chars_takes_them() {
        assert_eq!(from_chars(b"1.5e2 x"), Some((150.0, 5)));
        assert_eq!(from_chars(b"1e"), Some((1.0, 1)));
        assert_eq!(from_chars(b".5"), Some((0.5, 2)));
        assert_eq!(from_chars(b"inf"), None);
        assert_eq!(from_chars(b"1e999"), None);
        assert_eq!(from_chars(b"-0").map(|(f, _)| f.to_bits()), Some(0x8000_0000));
    }
}
