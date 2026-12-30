//! Pictures in and out of a render (ofx_host.cpp's "Pictures in and out of a
//! render"). The rest of Wavy-Flo hands an effect a `Picture`: four channels
//! a pixel (red, green, blue, alpha), premultiplied, rows from the top, at 8
//! or 16 bits or in floats. OpenFX counts rows from the bottom, and a
//! plug-in takes the depths it says it takes: each picture goes in turned
//! upside down at the plug-in's depth, and the answer comes back the right
//! way up at the picture's own -- in one pass a row at a time, over the
//! cores, into memory kept from one render to the next (memory new from the
//! system is handed over a page at a time as it is first touched, which cost
//! as much again as the converting).

use std::alloc::{alloc, dealloc, Layout};
use std::ptr::NonNull;
use std::sync::Mutex;

use crate::ffi::{kOfxBitDepthByte, kOfxBitDepthFloat, kOfxBitDepthShort};
use crate::lock;

/// How each channel of a picture is kept.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Depth {
    /// 8 bits, 0 to 255.
    Byte,
    /// 16 bits, 0 to 65535.
    Short,
    /// 32-bit floats, 0 to 1 (and beyond, for a plug-in that goes there).
    Float,
}

impl Depth {
    /// The bytes one channel takes.
    pub fn channel_bytes(self) -> usize {
        match self {
            Depth::Byte => 1,
            Depth::Short => 2,
            Depth::Float => 4,
        }
    }
    /// The bytes one pixel takes.
    pub fn pixel_bytes(self) -> usize {
        4 * self.channel_bytes()
    }
    /// OpenFX's name for it (kOfxBitDepth...).
    pub(crate) fn ofx(self) -> &'static str {
        match self {
            Depth::Byte => kOfxBitDepthByte,
            Depth::Short => kOfxBitDepthShort,
            Depth::Float => kOfxBitDepthFloat,
        }
    }
    pub(crate) fn code(self) -> u8 {
        match self {
            Depth::Byte => 1,
            Depth::Short => 2,
            Depth::Float => 3,
        }
    }
    pub(crate) fn from_code(code: u8) -> Option<Depth> {
        match code {
            1 => Some(Depth::Byte),
            2 => Some(Depth::Short),
            3 => Some(Depth::Float),
            _ => None,
        }
    }
}

/// A picture's channels, red, green, blue, alpha a pixel, row after row from
/// the top with nothing between them.
#[derive(Clone, Debug, PartialEq)]
pub enum Pixels {
    Byte(Vec<u8>),
    Short(Vec<u16>),
    Float(Vec<f32>),
}

/// A picture as it goes into an effect and comes back: premultiplied RGBA,
/// rows from the top.
#[derive(Clone, Debug, PartialEq)]
pub struct Picture {
    pub width: usize,
    pub height: usize,
    pub pixels: Pixels,
}

impl Default for Picture {
    fn default() -> Picture {
        Picture { width: 0, height: 0, pixels: Pixels::Byte(Vec::new()) }
    }
}

impl Picture {
    /// A transparent picture.
    pub fn new(width: usize, height: usize, depth: Depth) -> Picture {
        let n = width * height * 4;
        let pixels = match depth {
            Depth::Byte => Pixels::Byte(vec![0; n]),
            Depth::Short => Pixels::Short(vec![0; n]),
            Depth::Float => Pixels::Float(vec![0.0; n]),
        };
        Picture { width, height, pixels }
    }

    /// A picture of one colour, given premultiplied from 0 to 1.
    pub fn filled(width: usize, height: usize, depth: Depth, rgba: [f32; 4]) -> Picture {
        let mut picture = Picture::new(width, height, depth);
        for y in 0..height {
            for x in 0..width {
                picture.set(x, y, rgba);
            }
        }
        picture
    }

    pub fn depth(&self) -> Depth {
        match self.pixels {
            Pixels::Byte(_) => Depth::Byte,
            Pixels::Short(_) => Depth::Short,
            Pixels::Float(_) => Depth::Float,
        }
    }

    /// No pixels to it.
    pub fn is_empty(&self) -> bool {
        self.width == 0 || self.height == 0
    }

    /// Whether its pixels are as many as its size says.
    pub fn fits(&self) -> bool {
        let n = self.width * self.height * 4;
        match &self.pixels {
            Pixels::Byte(v) => v.len() == n,
            Pixels::Short(v) => v.len() == n,
            Pixels::Float(v) => v.len() == n,
        }
    }

    /// The bytes a row takes.
    pub fn row_bytes(&self) -> usize {
        self.width * self.depth().pixel_bytes()
    }

    /// Its pixels as bytes, as they are in memory.
    pub fn as_bytes(&self) -> &[u8] {
        // SAFETY: plain numbers seen as their bytes.
        unsafe {
            match &self.pixels {
                Pixels::Byte(v) => v,
                Pixels::Short(v) => std::slice::from_raw_parts(v.as_ptr().cast(), v.len() * 2),
                Pixels::Float(v) => std::slice::from_raw_parts(v.as_ptr().cast(), v.len() * 4),
            }
        }
    }

    pub fn as_bytes_mut(&mut self) -> &mut [u8] {
        // SAFETY: any bytes are a valid u16 or f32.
        unsafe {
            match &mut self.pixels {
                Pixels::Byte(v) => v,
                Pixels::Short(v) => std::slice::from_raw_parts_mut(v.as_mut_ptr().cast(), v.len() * 2),
                Pixels::Float(v) => std::slice::from_raw_parts_mut(v.as_mut_ptr().cast(), v.len() * 4),
            }
        }
    }

    /// A picture from its bytes, rows from the top with `row_bytes` from one
    /// to the next; none when there are too few.
    pub fn from_bytes(width: usize, height: usize, depth: Depth, row_bytes: usize, bytes: &[u8]) -> Option<Picture> {
        let row = width * depth.pixel_bytes();
        if row_bytes < row || (height > 0 && bytes.len() < row_bytes * (height - 1) + row) {
            return None;
        }
        let mut picture = Picture::new(width, height, depth);
        let out = picture.as_bytes_mut();
        for y in 0..height {
            out[y * row..(y + 1) * row].copy_from_slice(&bytes[y * row_bytes..y * row_bytes + row]);
        }
        Some(picture)
    }

    /// The same picture at another depth.
    pub fn to_depth(&self, depth: Depth) -> Picture {
        if depth == self.depth() {
            return self.clone();
        }
        let mut out = Picture::new(self.width, self.height, depth);
        if self.fits() {
            let from = Raster::of_ref(self);
            let to = Raster::of(&mut out);
            // SAFETY: both pictures are the size they say.
            unsafe {
                for y in 0..self.height {
                    convert_row(from.depth, from.row(y), to.depth, to.row(y), self.width, false);
                }
            }
        }
        out
    }

    /// One pixel, each channel from 0 to 1 (as stored: premultiplied).
    pub fn get(&self, x: usize, y: usize) -> [f32; 4] {
        let at = (y * self.width + x) * 4;
        let mut out = [0.0; 4];
        for (k, o) in out.iter_mut().enumerate() {
            *o = match &self.pixels {
                Pixels::Byte(v) => f32::from(v[at + k]) / 255.0,
                Pixels::Short(v) => f32::from(v[at + k]) / 65535.0,
                Pixels::Float(v) => v[at + k],
            };
        }
        out
    }

    /// One pixel set, each channel from 0 to 1 (premultiplied).
    pub fn set(&mut self, x: usize, y: usize, rgba: [f32; 4]) {
        let at = (y * self.width + x) * 4;
        for (k, &c) in rgba.iter().enumerate() {
            match &mut self.pixels {
                Pixels::Byte(v) => v[at + k] = float_to_byte(c),
                Pixels::Short(v) => v[at + k] = float_to_short(c),
                Pixels::Float(v) => v[at + k] = c,
            }
        }
    }

    /// Every pixel transparent.
    pub fn clear(&mut self) {
        self.as_bytes_mut().fill(0);
    }
}

/// A picture somewhere in memory: a `Picture`'s pixels, a buffer of the
/// plug-in's, or the plug-in host's shared memory. Rows `row_bytes` apart.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Raster {
    pub width: usize,
    pub height: usize,
    pub depth: Depth,
    pub row_bytes: usize,
    pub data: *mut u8,
}

// SAFETY: a raster is an address and a shape; who writes where is up to the
// render that holds it.
unsafe impl Send for Raster {}
unsafe impl Sync for Raster {}

impl Raster {
    pub(crate) fn of(picture: &mut Picture) -> Raster {
        Raster {
            width: picture.width,
            height: picture.height,
            depth: picture.depth(),
            row_bytes: picture.row_bytes(),
            data: picture.as_bytes_mut().as_mut_ptr(),
        }
    }
    /// A raster to read from only.
    pub(crate) fn of_ref(picture: &Picture) -> Raster {
        Raster {
            width: picture.width,
            height: picture.height,
            depth: picture.depth(),
            row_bytes: picture.row_bytes(),
            data: picture.as_bytes().as_ptr() as *mut u8,
        }
    }
    /// Row `y`, counted from the start of memory.
    ///
    /// # Safety
    /// `y` is below `height`.
    pub(crate) unsafe fn row(&self, y: usize) -> *mut u8 {
        self.data.add(y * self.row_bytes)
    }
    pub(crate) fn same_size(&self, other: &Raster) -> bool {
        self.width == other.width && self.height == other.height
    }
    /// Every pixel transparent: every byte 0, at any depth.
    ///
    /// # Safety
    /// The raster's memory is there and writable.
    pub(crate) unsafe fn clear(&self) {
        let row = self.width * self.depth.pixel_bytes();
        let raster = *self;
        over_rows(self.height, self.width, &|first, last| {
            for y in first..last {
                std::ptr::write_bytes(raster.row(y), 0, row);
            }
        });
    }
}

// --- Memory kept from one render to the next -------------------------------------

const ALIGN: usize = 64;

/// Memory for a picture the plug-in reads or writes, aligned for any pixel
/// and kept for the next render when it is let go of (spareImage, Lent).
pub(crate) struct Buffer {
    ptr: NonNull<u8>,
    len: usize,
}

// SAFETY: plain memory owned by the buffer.
unsafe impl Send for Buffer {}
unsafe impl Sync for Buffer {}

static SPARES: Mutex<Vec<(usize, usize)>> = Mutex::new(Vec::new());

impl Buffer {
    /// `len` bytes, as they were left (none when there is no memory).
    pub(crate) fn new(len: usize) -> Option<Buffer> {
        let len = len.max(1);
        {
            let mut spares = lock(&SPARES);
            if let Some(at) = spares.iter().position(|&(_, l)| l == len) {
                let (ptr, len) = spares.remove(at);
                return Some(Buffer { ptr: NonNull::new(ptr as *mut u8)?, len });
            }
        }
        let layout = Layout::from_size_align(len, ALIGN).ok()?;
        // SAFETY: a layout of non-zero size.
        let ptr = NonNull::new(unsafe { alloc(layout) })?;
        Some(Buffer { ptr, len })
    }

    /// Memory for a picture the size of `width` x `height` at `depth`, rows
    /// with nothing between them.
    pub(crate) fn for_picture(width: usize, height: usize, depth: Depth) -> Option<(Buffer, Raster)> {
        let buffer = Buffer::new(width.checked_mul(height)?.checked_mul(depth.pixel_bytes())?)?;
        let raster = Raster { width, height, depth, row_bytes: width * depth.pixel_bytes(), data: buffer.ptr() };
        Some((buffer, raster))
    }

    pub(crate) fn ptr(&self) -> *mut u8 {
        self.ptr.as_ptr()
    }
}

impl Drop for Buffer {
    fn drop(&mut self) {
        let mut spares = lock(&SPARES);
        spares.push((self.ptr.as_ptr() as usize, self.len));
        // A handful, and no more than half a gigabyte between them.
        let mut bytes: usize = spares.iter().map(|&(_, l)| l).sum();
        while spares.len() > 8 || (spares.len() > 1 && bytes > 512 << 20) {
            let (ptr, len) = spares.remove(0);
            bytes -= len;
            // SAFETY: allocated by Buffer::new with this layout.
            unsafe { dealloc(ptr as *mut u8, Layout::from_size_align_unchecked(len, ALIGN)) };
        }
    }
}

// --- Converting ---------------------------------------------------------------------

/// A float into a byte as Wavy-Flo has always made it: past the ends the
/// nearest that can be, nonsense (NaN) nothing.
#[inline]
pub(crate) fn float_to_byte(v: f32) -> u8 {
    if v > 0.0 {
        if v < 1.0 {
            (v * 255.0 + 0.5) as u8
        } else {
            255
        }
    } else {
        0
    }
}

#[inline]
pub(crate) fn float_to_short(v: f32) -> u16 {
    if v > 0.0 {
        if v < 1.0 {
            (v * 65535.0 + 0.5) as u16
        } else {
            65535
        }
    } else {
        0
    }
}

/// 16 bits to 8, rounded (Qt's qt_div_257).
#[inline]
fn short_to_byte(v: u16) -> u8 {
    let x = u32::from(v);
    ((x - (x >> 8) + 0x80) >> 8) as u8
}

fn byte_to_float() -> &'static [f32; 256] {
    static TABLE: std::sync::OnceLock<[f32; 256]> = std::sync::OnceLock::new();
    TABLE.get_or_init(|| {
        let mut t = [0.0f32; 256];
        for (i, v) in t.iter_mut().enumerate() {
            // Times a 255th, as Qt has it.
            *v = i as f32 * (1.0 / 255.0);
        }
        t
    })
}

/// One row of `width` pixels from `from` at `src` into `to` at `dst`;
/// `premultiply` when the row coming in is straight (unpremultiplied).
///
/// # Safety
/// Both rows hold `width` pixels at their depth, aligned for it.
pub(crate) unsafe fn convert_row(from: Depth, src: *const u8, to: Depth, dst: *mut u8, width: usize, premultiply: bool) {
    let n = width * 4;
    if premultiply {
        // Rare -- a plug-in that hands back straight colour -- and done
        // through floats.
        for p in 0..width {
            let mut c = [0.0f32; 4];
            for (k, v) in c.iter_mut().enumerate() {
                *v = read_channel(from, src, p * 4 + k);
            }
            let a = c[3];
            c[0] *= a;
            c[1] *= a;
            c[2] *= a;
            for (k, &v) in c.iter().enumerate() {
                write_channel(to, dst, p * 4 + k, v);
            }
        }
        return;
    }
    match (from, to) {
        (a, b) if a == b => std::ptr::copy_nonoverlapping(src, dst, n * a.channel_bytes()),
        (Depth::Byte, Depth::Float) => {
            let table = byte_to_float();
            let s = std::slice::from_raw_parts(src, n);
            let d = std::slice::from_raw_parts_mut(dst as *mut f32, n);
            for (o, &i) in d.iter_mut().zip(s) {
                *o = table[usize::from(i)];
            }
        }
        (Depth::Float, Depth::Byte) => {
            let s = std::slice::from_raw_parts(src as *const f32, n);
            let d = std::slice::from_raw_parts_mut(dst, n);
            for (o, &i) in d.iter_mut().zip(s) {
                *o = float_to_byte(i);
            }
        }
        (Depth::Byte, Depth::Short) => {
            let s = std::slice::from_raw_parts(src, n);
            let d = std::slice::from_raw_parts_mut(dst as *mut u16, n);
            for (o, &i) in d.iter_mut().zip(s) {
                *o = u16::from(i) * 257;
            }
        }
        (Depth::Short, Depth::Byte) => {
            let s = std::slice::from_raw_parts(src as *const u16, n);
            let d = std::slice::from_raw_parts_mut(dst, n);
            for (o, &i) in d.iter_mut().zip(s) {
                *o = short_to_byte(i);
            }
        }
        (Depth::Short, Depth::Float) => {
            let s = std::slice::from_raw_parts(src as *const u16, n);
            let d = std::slice::from_raw_parts_mut(dst as *mut f32, n);
            for (o, &i) in d.iter_mut().zip(s) {
                *o = f32::from(i) * (1.0 / 65535.0);
            }
        }
        (Depth::Float, Depth::Short) => {
            let s = std::slice::from_raw_parts(src as *const f32, n);
            let d = std::slice::from_raw_parts_mut(dst as *mut u16, n);
            for (o, &i) in d.iter_mut().zip(s) {
                *o = float_to_short(i);
            }
        }
        _ => {}
    }
}

unsafe fn read_channel(depth: Depth, row: *const u8, k: usize) -> f32 {
    match depth {
        Depth::Byte => byte_to_float()[usize::from(*row.add(k))],
        Depth::Short => f32::from(*(row as *const u16).add(k)) * (1.0 / 65535.0),
        Depth::Float => *(row as *const f32).add(k),
    }
}

unsafe fn write_channel(depth: Depth, row: *mut u8, k: usize, v: f32) {
    match depth {
        Depth::Byte => *row.add(k) = float_to_byte(v),
        Depth::Short => *(row as *mut u16).add(k) = float_to_short(v),
        Depth::Float => *(row as *mut f32).add(k) = v,
    }
}

/// `from` into `to`, the same size, upside down and converted on the way,
/// over the cores (flipInto). `straight` when `from` is not premultiplied.
///
/// # Safety
/// Both rasters' memory is there, `to`'s writable, and they do not overlap.
pub(crate) unsafe fn flip_into(from: &Raster, to: &Raster, straight: bool) {
    if !from.same_size(to) {
        return;
    }
    let (from, to) = (*from, *to);
    let h = from.height;
    over_rows(h, from.width, &|first, last| {
        for y in first..last {
            convert_row(from.depth, from.row(y), to.depth, to.row(h - 1 - y), from.width, straight);
        }
    });
}

/// `work(first, last)` for bands of rows, over the cores: the calling thread
/// takes a band as well. A small picture is done on the calling thread alone.
pub(crate) fn over_rows(rows: usize, width: usize, work: &(dyn Fn(usize, usize) + Sync)) {
    let cores = std::thread::available_parallelism().map_or(1, |n| n.get());
    let bands = (rows / 32).clamp(1, cores.max(1));
    if bands == 1 || rows * width < 256 * 256 {
        work(0, rows);
        return;
    }
    std::thread::scope(|s| {
        let mut inline = Vec::new();
        for k in 1..bands {
            let (first, last) = (rows * k / bands, rows * (k + 1) / bands);
            let spawned = std::thread::Builder::new().spawn_scoped(s, move || work(first, last));
            if spawned.is_err() {
                inline.push((first, last));
            }
        }
        work(0, rows / bands);
        for (first, last) in inline {
            work(first, last);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Frames into a render and back give what they gave in Qt
    /// (pictureConversionProblems): every pair of depths, flipped, and floats
    /// past the ends into bytes as the nearest that can be.
    #[test]
    fn pictures_in_and_out() {
        let (w, h) = (37, 203);
        let mut made = Picture::new(w, h, Depth::Float);
        for y in 0..h {
            for x in 0..w {
                let a = ((x * 7 + y * 3) % 256) as f32 / 255.0 * if y % 5 == 0 { 0.37 } else { 1.0 };
                made.set(
                    x,
                    y,
                    [
                        a * ((x * 13 + y) % 101) as f32 / 100.0,
                        a * ((y * 11) % 97) as f32 / 96.0,
                        a * ((x + y * 5) % 89) as f32 / 88.0,
                        a,
                    ],
                );
            }
        }
        for from in [Depth::Byte, Depth::Short, Depth::Float] {
            let picture = made.to_depth(from);
            for to in [Depth::Byte, Depth::Short, Depth::Float] {
                let expected = picture.to_depth(to);
                let mut got = Picture::filled(w, h, to, [1.0, 0.0, 0.0, 1.0]);
                unsafe { flip_into(&Raster::of_ref(&picture), &Raster::of(&mut got), false) };
                for y in 0..h {
                    for x in 0..w {
                        assert_eq!(got.get(x, h - 1 - y), expected.get(x, y), "{from:?} into {to:?} at {x},{y}");
                    }
                }
            }
        }
        // Bytes to 16 bits and back are exact.
        let bytes = made.to_depth(Depth::Byte);
        assert_eq!(bytes.to_depth(Depth::Short).to_depth(Depth::Byte), bytes);
        let mut wild = Picture::new(3, 1, Depth::Float);
        if let Pixels::Float(v) = &mut wild.pixels {
            v.copy_from_slice(&[1.7, -0.2, f32::NAN, 1.0, 0.5, 0.5, 0.5, f32::INFINITY, f32::NEG_INFINITY, 0.0, 1e30, 2.0]);
        }
        let mut out = Picture::new(3, 1, Depth::Byte);
        unsafe { flip_into(&Raster::of_ref(&wild), &Raster::of(&mut out), false) };
        assert_eq!(out.pixels, Pixels::Byte(vec![255, 0, 0, 255, 128, 128, 128, 255, 0, 0, 255, 255]));
    }

    #[test]
    fn straight_comes_back_premultiplied() {
        let mut straight = Picture::new(1, 1, Depth::Float);
        straight.set(0, 0, [1.0, 0.5, 0.0, 0.5]);
        let mut out = Picture::new(1, 1, Depth::Byte);
        unsafe { flip_into(&Raster::of_ref(&straight), &Raster::of(&mut out), true) };
        assert_eq!(out.pixels, Pixels::Byte(vec![128, 64, 0, 128]));
    }
}
