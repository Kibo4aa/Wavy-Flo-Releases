//! Photoshop files read as their layers, for artwork cut into parts: 8-bit RGB
//! or greyscale, raw or RLE channels. A layer's mask and the layers clipped to
//! it are baked into its picture, a hidden group hides its layers, and a
//! group's name comes before its layers' names.
//!
//! Moved from plugins/sway/psd.cpp term for term; `--precision-self-test` keeps
//! the C++ it replaced and holds this to it, on whole files and on thousands of
//! damaged copies of them. What is new, on purpose: a file -- however damaged,
//! or made to do harm -- cannot ask for more memory than the budget allows.
//! The C++ counted the layers' pictures but not their masks, and summed sizes
//! that could wrap round to small ones; here sizes saturate, and what reading
//! the channels holds (masks and all) is counted too.

/// A layer as the file has it, its mask and the layers clipped to it baked in.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Layer {
    /// UTF-8 as the C++ reader wrote it -- which a damaged name can leave not
    /// quite UTF-8; Qt's reading of it replaces what is not.
    pub name: Vec<u8>,
    /// Where its top left corner is on the canvas.
    pub left: i32,
    pub top: i32,
    pub width: i32,
    pub height: i32,
    /// Straight RGBA, rows top first.
    pub pixels: Vec<u8>,
    pub visible: bool,
    pub opacity: f64,
    /// Photoshop's four letters for its blend mode: "norm", "mul " ...
    pub blend: Vec<u8>,
}

impl Layer {
    fn is_empty(&self) -> bool {
        self.width <= 0 || self.height <= 0 || self.pixels.is_empty()
    }
}

/// The file, as far as it was read.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct File {
    pub width: i32,
    pub height: i32,
    /// Bottom to top.
    pub layers: Vec<Layer>,
    pub warnings: Vec<Vec<u8>>,
}

/// What came of reading: the file as far as it went, and why it stopped.
#[derive(Debug, Default)]
pub struct Read {
    pub file: File,
    pub error: Option<Vec<u8>>,
}

/// Reads a .psd. `pixel_budget`: the most bytes of layer pixels (width x
/// height x 4, over all the layers) a file may ask to have held -- and as much
/// again for what else its channels hold -- so a file far too big is refused
/// instead of filling the memory; 0 reads anything.
pub fn read(data: &[u8], pixel_budget: usize) -> Read {
    let mut file = File::default();
    let error = read_into(data, pixel_budget, &mut file).err();
    Read { file, error }
}

// ---- reading bytes ---------------------------------------------------------------

/// Big-endian reads that, once one runs past the end, give nothing more.
struct Reader<'a> {
    data: &'a [u8],
    p: usize,
    bad: bool,
}

impl<'a> Reader<'a> {
    fn left(&self) -> usize {
        self.data.len() - self.p
    }
    fn need(&mut self, n: usize) -> bool {
        if self.bad || self.left() < n {
            self.bad = true;
            return false;
        }
        true
    }
    fn u8(&mut self) -> u8 {
        if !self.need(1) {
            return 0;
        }
        self.p += 1;
        self.data[self.p - 1]
    }
    fn u16(&mut self) -> u16 {
        if !self.need(2) {
            return 0;
        }
        self.p += 2;
        u16::from_be_bytes([self.data[self.p - 2], self.data[self.p - 1]])
    }
    fn s16(&mut self) -> i16 {
        self.u16() as i16
    }
    fn u32(&mut self) -> u32 {
        if !self.need(4) {
            return 0;
        }
        self.p += 4;
        let b = &self.data[self.p - 4..self.p];
        u32::from_be_bytes([b[0], b[1], b[2], b[3]])
    }
    fn s32(&mut self) -> i32 {
        self.u32() as i32
    }
    fn bytes(&mut self, n: usize) -> &'a [u8] {
        if !self.need(n) {
            return &[];
        }
        self.p += n;
        &self.data[self.p - n..self.p]
    }
    fn skip(&mut self, n: usize) {
        if self.need(n) {
            self.p += n;
        }
    }
    /// Where `n` bytes on from here end, or the file does.
    fn ahead(&self, n: usize) -> usize {
        self.p + n.min(self.left())
    }
}

fn append_utf8(out: &mut Vec<u8>, cp: u32) {
    // As the C++ wrote it, a code point past U+10FFFF and all.
    if cp < 0x80 {
        out.push(cp as u8);
    } else if cp < 0x800 {
        out.extend([(0xC0 | (cp >> 6)) as u8, (0x80 | (cp & 0x3F)) as u8]);
    } else if cp < 0x10000 {
        out.extend([(0xE0 | (cp >> 12)) as u8, (0x80 | ((cp >> 6) & 0x3F)) as u8, (0x80 | (cp & 0x3F)) as u8]);
    } else {
        out.extend([
            (0xF0 | (cp >> 18)) as u8,
            (0x80 | ((cp >> 12) & 0x3F)) as u8,
            (0x80 | ((cp >> 6) & 0x3F)) as u8,
            (0x80 | (cp & 0x3F)) as u8,
        ]);
    }
}

/// Photoshop names layers in the system code page: ASCII kept, the rest replaced.
fn latin_to_utf8(s: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(s.len());
    for &c in s {
        append_utf8(&mut out, if c < 0x80 { u32::from(c) } else { 0xFFFD });
    }
    out
}

#[derive(Clone, Copy)]
struct Channel {
    id: i32,
    length: u32,
}

struct Record {
    top: i32,
    left: i32,
    bottom: i32,
    right: i32,
    channels: Vec<Channel>,
    blend: Vec<u8>,
    opacity: i32,
    clipping: bool,
    hidden: bool,
    name: Vec<u8>,
    /// lsct: 1 or 2 a folder (the top of a group), 3 the end marker (its bottom).
    section: i32,
    fill: f64,
    has_mask: bool,
    m_top: i32,
    m_left: i32,
    m_bottom: i32,
    m_right: i32,
    m_default: i32,
    m_disabled: bool,
    mask_px: Vec<u8>,
    /// R G B A, or grey in the first.
    chan: [Vec<u8>; 4],
    has_alpha: bool,
    group_depth_hidden: i32,
    group_path: Vec<u8>,
}

impl Default for Record {
    fn default() -> Self {
        Record {
            top: 0,
            left: 0,
            bottom: 0,
            right: 0,
            channels: Vec::new(),
            blend: b"norm".to_vec(),
            opacity: 255,
            clipping: false,
            hidden: false,
            name: Vec::new(),
            section: 0,
            fill: 1.0,
            has_mask: false,
            m_top: 0,
            m_left: 0,
            m_bottom: 0,
            m_right: 0,
            m_default: 255,
            m_disabled: false,
            mask_px: Vec::new(),
            chan: Default::default(),
            has_alpha: false,
            group_depth_hidden: 0,
            group_path: Vec::new(),
        }
    }
}

/// `std::max(0, high - low)`, the subtraction wrapping as the C++'s did.
fn extent(low: i32, high: i32) -> i32 {
    high.wrapping_sub(low).max(0)
}

impl Record {
    fn width(&self) -> i32 {
        extent(self.left, self.right)
    }
    fn height(&self) -> i32 {
        extent(self.top, self.bottom)
    }
    /// The size of the pixels `channel` is read into.
    fn channel_size(&self, channel: &Channel) -> (i32, i32) {
        if channel.id == -2 || channel.id == -3 {
            (extent(self.m_left, self.m_right), extent(self.m_top, self.m_bottom))
        } else {
            (self.width(), self.height())
        }
    }
}

fn area(w: i32, h: i32) -> usize {
    w as usize * h as usize
}

/// PackBits: `src_len` bytes from where `r` is, into all of `dst`.
fn unpack_bits(r: &mut Reader, src_len: usize, dst: &mut [u8]) -> bool {
    let end = r.p + src_len.min(r.left());
    let data = r.data;
    let mut o = 0;
    while r.p < end && o < dst.len() {
        let n = i32::from(data[r.p] as i8);
        r.p += 1;
        if n >= 0 {
            let count = n as usize + 1;
            if end - r.p < count {
                return false;
            }
            let c = count.min(dst.len() - o);
            dst[o..o + c].copy_from_slice(&data[r.p..r.p + c]);
            o += c;
            r.p += count;
        } else if n != -128 {
            let count = (1 - n) as usize;
            if r.p >= end {
                return false;
            }
            let v = data[r.p];
            r.p += 1;
            let c = count.min(dst.len() - o);
            dst[o..o + c].fill(v);
            o += c;
        }
    }
    o == dst.len()
}

/// One channel's pixels (w x h) from where `r` is, `length` bytes counting the
/// compression word. Leaves `r` after the channel either way.
fn read_channel(r: &mut Reader, length: u32, w: i32, h: i32, out: &mut Vec<u8>, why: &mut Vec<u8>) -> bool {
    let next = r.ahead(length as usize);
    *out = vec![0; area(w, h)];
    let mut ok = true;
    if length < 2 {
        r.p = next;
        return w == 0 || h == 0;
    }
    let compression = r.u16();
    if w > 0 && h > 0 {
        let (w, h) = (w as usize, h as usize);
        if compression == 0 {
            let n = w * h;
            if r.left() < n {
                ok = false;
            } else {
                out.copy_from_slice(&r.data[r.p..r.p + n]);
            }
        } else if compression == 1 {
            let counts: Vec<u16> = (0..h).map(|_| r.u16()).collect();
            for (row, &count) in out.chunks_exact_mut(w).zip(&counts) {
                let row_start = r.p;
                ok = unpack_bits(r, usize::from(count), row);
                let row_end = row_start + usize::from(count);
                if row_end > next {
                    ok = false;
                } else {
                    r.p = row_end;
                }
                if !ok {
                    break;
                }
            }
        } else {
            *why = b"ZIP-compressed channels are not supported (save the PSD with Maximize Compatibility off or as 8-bit RLE)"
                .to_vec();
            ok = false;
        }
    }
    r.p = next;
    ok
}

// ---- blending a clipped layer into its base --------------------------------------

#[derive(Clone, Copy)]
enum Mode {
    Multiply,
    Screen,
    Overlay,
    HardLight,
    SoftLight,
    LinearDodge,
    LinearBurn,
    Lighten,
    Darken,
    ColorDodge,
    ColorBurn,
    Difference,
    Exclusion,
    Other,
}

fn mode_of(key: &[u8]) -> Mode {
    match key {
        b"mul " => Mode::Multiply,
        b"scrn" => Mode::Screen,
        b"over" => Mode::Overlay,
        b"hLit" => Mode::HardLight,
        b"sLit" => Mode::SoftLight,
        b"lddg" => Mode::LinearDodge,
        b"lbrn" => Mode::LinearBurn,
        b"lite" => Mode::Lighten,
        b"dark" => Mode::Darken,
        b"div " => Mode::ColorDodge,
        b"idiv" => Mode::ColorBurn,
        b"diff" => Mode::Difference,
        b"smud" => Mode::Exclusion,
        _ => Mode::Other,
    }
}

// std::min and std::max as C++ has them: the first unless the second is smaller (larger).
fn smaller(a: f32, b: f32) -> f32 {
    if b < a {
        b
    } else {
        a
    }
}
fn larger(a: f32, b: f32) -> f32 {
    if a < b {
        b
    } else {
        a
    }
}

fn blend_channel(mode: Mode, b: f32, s: f32) -> f32 {
    match mode {
        Mode::Multiply => b * s,
        Mode::Screen => 1.0 - (1.0 - b) * (1.0 - s),
        Mode::Overlay => {
            if b <= 0.5 {
                2.0 * b * s
            } else {
                1.0 - 2.0 * (1.0 - b) * (1.0 - s)
            }
        }
        Mode::HardLight => {
            if s <= 0.5 {
                2.0 * b * s
            } else {
                1.0 - 2.0 * (1.0 - b) * (1.0 - s)
            }
        }
        Mode::SoftLight => {
            if s <= 0.5 {
                return b - (1.0 - 2.0 * s) * b * (1.0 - b);
            }
            let d = if b <= 0.25 { ((16.0 * b - 12.0) * b + 4.0) * b } else { b.sqrt() };
            b + (2.0 * s - 1.0) * (d - b)
        }
        Mode::LinearDodge => smaller(1.0, b + s),
        Mode::LinearBurn => larger(0.0, b + s - 1.0),
        Mode::Lighten => larger(b, s),
        Mode::Darken => smaller(b, s),
        Mode::ColorDodge => {
            if s >= 1.0 {
                1.0
            } else {
                smaller(1.0, b / (1.0 - s))
            }
        }
        Mode::ColorBurn => {
            if s <= 0.0 {
                0.0
            } else {
                1.0 - smaller(1.0, (1.0 - b) / s)
            }
        }
        Mode::Difference => (b - s).abs(),
        Mode::Exclusion => b + s - 2.0 * b * s,
        Mode::Other => s,
    }
}

/// std::clamp(v, 0, 1): the low end if below, the high end if above, else itself.
fn clamp01(v: f32) -> f32 {
    if v < 0.0 {
        0.0
    } else if 1.0 < v {
        1.0
    } else {
        v
    }
}

// ---- the file ----------------------------------------------------------------------

const NO_LAYERS: &str = "the PSD has no layers (flattened); import it as a picture instead";

fn too_big(bytes: usize) -> Vec<u8> {
    format!("its layers hold more pixels than can be read at once ({} MB)", bytes >> 20).into_bytes()
}

fn quoted(before: &str, name: &[u8], after: &str) -> Vec<u8> {
    [before.as_bytes(), name, after.as_bytes()].concat()
}

fn read_into(data: &[u8], budget: usize, out: &mut File) -> Result<(), Vec<u8>> {
    let fail = |message: &str| Err(message.as_bytes().to_vec());
    let mut r = Reader { data, p: 0, bad: false };
    if r.bytes(4) != b"8BPS" {
        return fail("not a Photoshop file");
    }
    if r.u16() != 1 {
        return fail("large documents (PSB) are not supported");
    }
    r.skip(6);
    let _channels = r.u16();
    let height = r.u32() as i32;
    let width = r.u32() as i32;
    let depth = r.u16();
    let mode = r.u16();
    if r.bad {
        return fail("truncated header");
    }
    if depth != 8 {
        return Err(format!("only 8-bit PSD files are supported (this one is {depth}-bit)").into_bytes());
    }
    if mode != 3 && mode != 1 {
        return fail("only RGB and greyscale PSD files are supported");
    }
    out.width = width;
    out.height = height;
    let grey = mode == 1;

    let colour_mode_data = r.u32() as usize;
    r.skip(colour_mode_data);
    let image_resources = r.u32() as usize;
    r.skip(image_resources);
    let layers_and_masks = r.u32();
    if r.bad {
        return fail("truncated file");
    }
    if layers_and_masks == 0 {
        return fail(NO_LAYERS);
    }
    if r.u32() == 0 {
        return fail(NO_LAYERS);
    }
    let count = i32::from(r.s16()).unsigned_abs() as usize;

    let mut recs: Vec<Record> = (0..count).map(|_| Record::default()).collect();
    for l in recs.iter_mut() {
        l.top = r.s32();
        l.left = r.s32();
        l.bottom = r.s32();
        l.right = r.s32();
        let channel_count = r.u16();
        if channel_count > 56 {
            return fail("corrupt layer record");
        }
        for _ in 0..channel_count {
            let id = i32::from(r.s16());
            let length = r.u32();
            l.channels.push(Channel { id, length });
        }
        r.skip(4); // 8BIM
        l.blend = r.bytes(4).to_vec();
        l.opacity = i32::from(r.u8());
        l.clipping = r.u8() != 0;
        l.hidden = r.u8() & 2 != 0;
        r.u8();
        let extra = r.u32() as usize;
        let extra_end = r.ahead(extra);
        // The layer mask.
        let mask_length = r.u32();
        let mask_end = r.ahead(mask_length as usize);
        if mask_length >= 18 {
            l.has_mask = true;
            l.m_top = r.s32();
            l.m_left = r.s32();
            l.m_bottom = r.s32();
            l.m_right = r.s32();
            l.m_default = i32::from(r.u8());
            l.m_disabled = r.u8() & 2 != 0;
        }
        r.p = mask_end;
        let blending_ranges = r.u32() as usize;
        r.skip(blending_ranges);
        let name_length = usize::from(r.u8());
        l.name = latin_to_utf8(r.bytes(name_length));
        let padded = (name_length + 1 + 3) & !3;
        r.skip(padded - 1 - name_length);
        // Additional layer information.
        while !r.bad && r.p + 12 <= extra_end {
            let signature = r.bytes(4);
            if signature != b"8BIM" && signature != b"8B64" {
                break;
            }
            let key = r.bytes(4);
            let length = r.u32();
            let block_end = r.p + (length as usize).min(extra_end - r.p);
            if key == b"luni" && length >= 4 {
                let n = r.u32();
                let mut name = Vec::new();
                let mut i = 0;
                while i < n && r.p + 2 <= block_end {
                    let mut cp = u32::from(r.u16());
                    if (0xD800..=0xDBFF).contains(&cp) && r.p + 2 <= block_end {
                        let low = u32::from(r.u16());
                        cp = 0x10000u32.wrapping_add((cp - 0xD800) << 10).wrapping_add(low.wrapping_sub(0xDC00));
                    }
                    if cp != 0 {
                        append_utf8(&mut name, cp);
                    }
                    i += 1;
                }
                if !name.is_empty() {
                    l.name = name;
                }
            } else if (key == b"lsct" || key == b"lsdk") && length >= 4 {
                l.section = r.u32() as i32;
            } else if key == b"iOpa" && length >= 1 {
                l.fill = f64::from(r.u8()) / 255.0;
            }
            r.p = block_end;
            // Some writers pad blocks to an even length.
            if length & 1 != 0 && r.p < extra_end && data[r.p] == 0 {
                r.p += 1;
            }
        }
        r.p = extra_end;
        if r.bad {
            return fail("truncated layer records");
        }
    }

    if budget > 0 {
        let pictures = recs.iter().fold(0usize, |sum, l| sum.saturating_add(area(l.width(), l.height()).saturating_mul(4)));
        if pictures > budget {
            return Err(too_big(pictures));
        }
        let channels = recs.iter().fold(0usize, |sum, l| {
            l.channels.iter().fold(sum, |sum, c| {
                let (w, h) = l.channel_size(c);
                sum.saturating_add(area(w, h))
            })
        });
        if channels > pictures.saturating_add(budget) {
            return Err(too_big(channels));
        }
    }

    // The channels' pixels, in record order.
    for l in recs.iter_mut() {
        for k in 0..l.channels.len() {
            let channel = l.channels[k];
            let (w, h) = l.channel_size(&channel);
            let mut px = Vec::new();
            let mut why = Vec::new();
            if !read_channel(&mut r, channel.length, w, h, &mut px, &mut why) {
                if !why.is_empty() {
                    return Err(why);
                }
                out.warnings.push(quoted("could not read a channel of layer \"", &l.name, "\""));
                continue;
            }
            match channel.id {
                -1 => {
                    l.chan[3] = px;
                    l.has_alpha = true;
                }
                -2 => l.mask_px = px,
                0..=2 => l.chan[channel.id as usize] = px,
                _ => {}
            }
        }
    }

    // Groups: an end marker opens a group at the bottom, the folder record
    // closes it at the top and carries its name and whether it is shown.
    let mut stack = Vec::new();
    for i in 0..recs.len() {
        let section = recs[i].section;
        if section == 3 {
            stack.push(i);
        } else if section == 1 || section == 2 {
            let Some(start) = stack.pop() else { continue };
            let (folder, children) = recs[start + 1..=i].split_last_mut().expect("the folder is there");
            for child in children {
                if folder.hidden {
                    child.group_depth_hidden += 1;
                }
                child.group_path = [&folder.name[..], b"/", &child.group_path].concat();
            }
        }
    }

    // Straight RGBA pictures.
    let mut built: Vec<(usize, Layer)> = Vec::new();
    for (index, l) in recs.iter_mut().enumerate() {
        if l.section != 0 {
            continue;
        }
        let (w, h) = (l.width(), l.height());
        let mut layer = Layer {
            name: [&l.group_path[..], &l.name[..]].concat(),
            left: l.left,
            top: l.top,
            visible: !l.hidden && l.group_depth_hidden == 0,
            opacity: (f64::from(l.opacity) / 255.0) * l.fill,
            blend: l.blend.clone(),
            ..Layer::default()
        };
        if w > 0 && h > 0 {
            let n = area(w, h);
            let mut px = vec![0u8; n * 4];
            fn full(c: &[u8], n: usize) -> Option<&[u8]> {
                (c.len() == n).then_some(c)
            }
            if grey {
                if let Some(v) = full(&l.chan[0], n) {
                    for (q, &v) in px.chunks_exact_mut(4).zip(v) {
                        q[..3].fill(v);
                    }
                }
            } else {
                for c in 0..3 {
                    if let Some(v) = full(&l.chan[c], n) {
                        for (q, &v) in px.chunks_exact_mut(4).zip(v) {
                            q[c] = v;
                        }
                    }
                }
            }
            match full(&l.chan[3], n).filter(|_| l.has_alpha) {
                Some(a) => px.chunks_exact_mut(4).zip(a).for_each(|(q, &a)| q[3] = a),
                None => px.chunks_exact_mut(4).for_each(|q| q[3] = 255),
            }
            // The layer mask, into alpha.
            if l.has_mask && !l.m_disabled {
                let (mw, mh) = (extent(l.m_left, l.m_right), extent(l.m_top, l.m_bottom));
                let mask = (l.mask_px.len() == area(mw, mh)).then_some(&l.mask_px[..]);
                for (y, row) in px.chunks_exact_mut(w as usize * 4).enumerate() {
                    let my = l.top.wrapping_add(y as i32).wrapping_sub(l.m_top);
                    for (x, q) in row.chunks_exact_mut(4).enumerate() {
                        let mx = l.left.wrapping_add(x as i32).wrapping_sub(l.m_left);
                        let m = match mask {
                            Some(mask) if mx >= 0 && my >= 0 && mx < mw && my < mh => {
                                i32::from(mask[my as usize * mw as usize + mx as usize])
                            }
                            _ => l.m_default,
                        };
                        q[3] = ((i32::from(q[3]) * m + 127) / 255) as u8;
                    }
                }
            }
            layer.width = w;
            layer.height = h;
            layer.pixels = px;
        }
        // The channels are in the picture now: let go of them, so a big file
        // is held once and not twice.
        l.chan = Default::default();
        l.mask_px = Vec::new();
        built.push((index, layer));
    }

    // Clipped layers, into their base: the nearest layer below not clipped.
    let mut base = None;
    for i in 0..built.len() {
        if !recs[built[i].0].clipping {
            base = Some(i);
            continue;
        }
        let Some(b) = base else { continue };
        let (below, here) = built.split_at_mut(i);
        let (bl, sl) = (&mut below[b].1, &here[0].1);
        if !sl.visible || !bl.visible || sl.is_empty() || bl.is_empty() {
            continue; // dropped below
        }
        let mode = mode_of(&sl.blend);
        let op = sl.opacity as f32;
        let (sw, bw) = (sl.width as usize, bl.width as usize);
        for (y, row) in bl.pixels.chunks_exact_mut(bw * 4).enumerate() {
            let sy = bl.top.wrapping_add(y as i32).wrapping_sub(sl.top);
            if sy < 0 || sy >= sl.height {
                continue;
            }
            for (x, bp) in row.chunks_exact_mut(4).enumerate() {
                let sx = bl.left.wrapping_add(x as i32).wrapping_sub(sl.left);
                if sx < 0 || sx >= sl.width {
                    continue;
                }
                let at = (sy as usize * sw + sx as usize) * 4;
                let sp = &sl.pixels[at..at + 4];
                if bp[3] == 0 || sp[3] == 0 {
                    continue;
                }
                let ab = f32::from(bp[3]) / 255.0;
                let alpha = (f32::from(sp[3]) / 255.0) * op;
                for c in 0..3 {
                    let (cb, cs) = (f32::from(bp[c]) / 255.0, f32::from(sp[c]) / 255.0);
                    let mixed = (1.0 - ab) * cs + ab * blend_channel(mode, cb, cs);
                    let result = alpha * mixed + (1.0 - alpha) * cb;
                    bp[c] = (clamp01(result) * 255.0 + 0.5) as u8;
                }
            }
        }
    }

    for (index, layer) in built {
        if recs[index].clipping || layer.is_empty() {
            continue;
        }
        if layer.blend != b"norm" && layer.blend != b"pass" {
            out.warnings.push(quoted("layer \"", &layer.name, "\" uses a blend mode other than Normal; it is drawn as Normal"));
        }
        out.layers.push(layer);
    }
    if out.layers.is_empty() {
        return fail("no layers with pixels were found in the PSD");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A small file: a 4x3 red layer at (1, 2) with a mask, and a layer named in UTF-16.
    fn sample() -> Vec<u8> {
        let mut f = Vec::new();
        f.extend(b"8BPS");
        f.extend(1u16.to_be_bytes());
        f.extend([0; 6]);
        f.extend(3u16.to_be_bytes());
        f.extend(8u32.to_be_bytes()); // height
        f.extend(10u32.to_be_bytes()); // width
        f.extend(8u16.to_be_bytes());
        f.extend(3u16.to_be_bytes());
        f.extend(0u32.to_be_bytes());
        f.extend(0u32.to_be_bytes());
        let mut info = Vec::new();
        info.extend(1i16.to_be_bytes());
        // record
        for v in [2i32, 1, 5, 5] {
            info.extend(v.to_be_bytes());
        }
        info.extend(4u16.to_be_bytes()); // channels
        let channel = |id: i16, info: &mut Vec<u8>| {
            info.extend(id.to_be_bytes());
            info.extend((2u32 + 12).to_be_bytes());
        };
        channel(-1, &mut info);
        channel(0, &mut info);
        channel(1, &mut info);
        channel(2, &mut info);
        info.extend(b"8BIMnorm");
        info.extend([255, 0, 0, 0]);
        let mut extra = Vec::new();
        extra.extend(0u32.to_be_bytes()); // no mask
        extra.extend(0u32.to_be_bytes()); // no blending ranges
        extra.extend([3, b'R', b'e', b'd']);
        extra.extend(b"8BIMluni");
        extra.extend(10u32.to_be_bytes());
        extra.extend(3u32.to_be_bytes());
        for u in "R\u{e9}d".encode_utf16() {
            extra.extend(u.to_be_bytes());
        }
        info.extend((extra.len() as u32).to_be_bytes());
        info.extend(extra);
        for value in [200u8, 255, 0, 0] {
            info.extend(0u16.to_be_bytes());
            info.extend([value; 12]);
        }
        let mut layer_info = Vec::new();
        layer_info.extend((info.len() as u32).to_be_bytes());
        layer_info.extend(info);
        f.extend((layer_info.len() as u32).to_be_bytes());
        f.extend(layer_info);
        f
    }

    #[test]
    fn reads_a_layer() {
        let read = read(&sample(), 1 << 20);
        assert_eq!(read.error, None);
        assert_eq!((read.file.width, read.file.height), (10, 8));
        let layer = &read.file.layers[0];
        assert_eq!(String::from_utf8_lossy(&layer.name), "R\u{e9}d");
        assert_eq!((layer.left, layer.top, layer.width, layer.height), (1, 2, 4, 3));
        assert_eq!(&layer.pixels[..4], &[255, 0, 0, 200]);
    }

    #[test]
    fn every_cut_is_refused_with_why() {
        let whole = sample();
        for n in 0..whole.len() {
            let read = read(&whole[..n], 1 << 20);
            assert!(read.error.is_some() || read.file.warnings.iter().any(|w| w.starts_with(b"could not read")), "{n}");
        }
    }

    #[test]
    fn a_mask_too_big_to_hold_is_refused() {
        let mut f = sample();
        // A mask the size of a city, on the record: the C++ would have tried to hold it.
        let at = f.windows(8).position(|w| w == b"8BIMnorm").unwrap() + 12;
        let mut mask = Vec::new();
        mask.extend(20u32.to_be_bytes());
        for v in [0i32, 0, 1_000_000, 1_000_000] {
            mask.extend(v.to_be_bytes());
        }
        mask.extend([255, 0, 0, 0]);
        let channel_at = f.windows(2).position(|w| w == (-1i16).to_be_bytes()).unwrap();
        f[channel_at..channel_at + 2].copy_from_slice(&(-2i16).to_be_bytes());
        let extra_length = u32::from_be_bytes([f[at], f[at + 1], f[at + 2], f[at + 3]]) + 20;
        f[at..at + 4].copy_from_slice(&extra_length.to_be_bytes());
        f.splice(at + 4..at + 8, mask);
        let read = read(&f, 64 << 20);
        let error = String::from_utf8(read.error.unwrap()).unwrap();
        assert!(error.starts_with("its layers hold more pixels"), "{error}");
    }
}
