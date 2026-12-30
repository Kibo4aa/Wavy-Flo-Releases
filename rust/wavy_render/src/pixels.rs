//! A layer's raster in the formats the effect chain passes it through, and
//! the conversions between them, as QImage::convertToFormat makes them on
//! this machine (found by probing Qt 6.8, scratchpad probes convs*.cpp):
//!
//! - 8-bit premultiplied (the raster as drawn, RGBA8888_Premultiplied),
//! - 8-bit straight (RGBA8888, for an effect that takes only 8 bits),
//! - float straight (RGBA32FPx4) and float premultiplied
//!   (RGBA32FPx4_Premultiplied), where the effects work.
//!
//! A byte goes to float as `v * (1/255)`, a float to a byte as
//! `qRound(clamp01(v) * 255)`. Qt's SSE4 paths take colour apart from its
//! alpha by an approximate reciprocal refined once (rcpps and a Newton
//! step), the same instructions here; an 8-bit straight picture widened to
//! float premultiplied goes through 16 bits, four pixels at a time.

#[cfg(target_arch = "x86_64")]
use std::arch::x86_64::*;

use std::mem::MaybeUninit;

use tiny_skia::Pixmap;
use wavy_lanes::at_best;
use wavy_lanes::squares::Squares;

use crate::{reserve, share};

/// Pixels to a worker's run: a picture this size or smaller is converted in
/// one piece (sharing it out would cost more than it saves). Each pixel is
/// converted by itself, so the runs give the same bytes as one piece.
const RUN: usize = 16 * 1024;

/// `f` on every pixel of `data` (four values each), shared out over the
/// workers where there is enough of it.
pub(crate) fn each_pixel<T: Send>(data: &mut [T], f: impl Fn(&mut [T]) + Sync + Send) {
    let run = |run: &mut [T]| at_best(#[inline(always)] || run.chunks_exact_mut(4).for_each(&f));
    if data.len() <= RUN * 4 {
        run(data);
    } else {
        share::chunks(data, RUN * 4, |_, part| run(part));
    }
}

/// A drawn raster written into memory of someone else's -- an effect's own
/// buffer -- in `format`, `stride` bytes from row to row: the pixels
/// `Image::from_pixmap(from).into_format(format)` has, each read once and
/// written once, with no picture made on the way.
///
/// # Safety
/// `out` is writable, aligned for `format`'s values, for `from`'s rows
/// `stride` bytes apart, and `stride` no less than a row takes.
pub(crate) unsafe fn hand_out(from: &Pixmap, format: Format, out: *mut u8, stride: usize) {
    struct Place(*mut u8);
    // SAFETY: each run of rows below is one worker's alone.
    unsafe impl Send for Place {}
    unsafe impl Sync for Place {}
    let place = Place(out);
    let place = &place;
    let across = from.width() as usize * 4;
    let rows = (RUN * 4).div_ceil(across.max(1));
    let run = |(first, run): (usize, &[u8])| {
        for (k, row) in run.chunks_exact(across).enumerate() {
            // SAFETY: row `y` of the caller's memory, held to above.
            let at = unsafe { place.0.add((first * rows + k) * stride) };
            if format.is_float() {
                // SAFETY: as above, `across` floats.
                let into = unsafe { std::slice::from_raw_parts_mut(at.cast::<MaybeUninit<f32>>(), across) };
                if format == Format::F32 {
                    apart(row, into);
                } else {
                    into_runs(row, into, each_value(|&v| f32::from(v) * K255));
                }
            } else {
                // SAFETY: as above, `across` bytes.
                let into = unsafe { std::slice::from_raw_parts_mut(at, across) };
                into.copy_from_slice(row);
                if format == Format::Straight8 {
                    into.chunks_exact_mut(4).for_each(unpremultiply8);
                }
            }
        }
    };
    if from.data().len() <= RUN * 4 {
        from.data().chunks(rows * across).enumerate().for_each(run);
    } else {
        let each = rows * across;
        reserve::each(from.data().len().div_ceil(each), |k| run((k, &from.data()[k * each..((k + 1) * each).min(from.data().len())])));
    }
}

/// Every value of `from` put through `f` into a picture of its own, likewise.
pub(crate) fn mapped<S: Sync, D: Send + Copy>(from: &[S], f: impl Fn(&S) -> D + Sync + Send) -> Vec<D> {
    in_runs(from, each_value(f))
}

/// As many values as `from` has, made of it by `run`, a run of them at a time: it
/// writes every one.
fn in_runs<S: Sync, D: Send + Copy>(from: &[S], run: impl Fn(&[S], &mut [MaybeUninit<D>]) + Sync + Send) -> Vec<D> {
    made(from, |from, into| into_runs(from, into, run))
}

/// A picture as large as `from`, every value of which `write` writes. (Its memory is
/// not cleared first: that would be as much to write again.)
fn made<S, D: Copy>(from: &[S], write: impl FnOnce(&[S], &mut [MaybeUninit<D>])) -> Vec<D> {
    let all = from.len() / 4 * 4;
    let mut into: Vec<D> = Vec::with_capacity(all);
    write(&from[..all], &mut into.spare_capacity_mut()[..all]);
    // SAFETY: each was written, by whole pixels.
    unsafe { into.set_len(all) };
    into
}

/// The same into a place there is for them.
fn into_runs<S: Sync, D: Send>(from: &[S], place: &mut [MaybeUninit<D>], run: impl Fn(&[S], &mut [MaybeUninit<D>]) + Sync + Send) {
    let run = |from: &[S], place: &mut [MaybeUninit<D>]| at_best(#[inline(always)] || run(from, place));
    if from.len() <= RUN * 4 {
        run(from, place);
    } else {
        share::chunks(place, RUN * 4, |k, d| run(&from[k * RUN * 4..][..d.len()], d));
    }
}

fn each_value<S, D>(f: impl Fn(&S) -> D) -> impl Fn(&[S], &mut [MaybeUninit<D>]) {
    move |from, into| {
        for (s, d) in from.iter().zip(into) {
            d.write(f(s));
        }
    }
}

fn each_four<S, D>(f: impl Fn(&[S]) -> [D; 4]) -> impl Fn(&[S], &mut [MaybeUninit<D>]) {
    move |from, into| {
        for (s, d) in from.chunks_exact(4).zip(into.chunks_exact_mut(4)) {
            for (d, v) in d.iter_mut().zip(f(s)) {
                d.write(v);
            }
        }
    }
}

fn copied<T: Copy>(from: &[T], place: &mut [MaybeUninit<T>]) {
    assert_eq!(from.len(), place.len());
    for (s, d) in from.iter().zip(place) {
        d.write(*s);
    }
}

/// A float straight pixel as 8-bit premultiplied.
#[inline(always)]
fn premultiplied8(p: &[f32]) -> [u8; 4] {
    let a = p[3];
    [round8(p[0] * a), round8(p[1] * a), round8(p[2] * a), round8(a)]
}

/// The same of a run of them. (Every effect that works in floats ends in this. Left
/// to the compiler, a PC took the four lanes of each number apart for it: 69
/// instructions a pixel where these are 10.)
#[inline(always)]
fn premultiplied(from: &[f32], into: &mut [MaybeUninit<u8>]) {
    #[allow(unused_mut)]
    let mut done = 0;
    #[cfg(target_arch = "x86_64")]
    for (p, d) in from.chunks_exact(16).zip(into.chunks_exact_mut(16)) {
        // SAFETY: SSE2 is part of x86-64; four pixels are read, and four written.
        unsafe {
            let (colours, whole) = (_mm_castsi128_ps(_mm_setr_epi32(-1, -1, -1, 0)), _mm_setr_ps(0.0, 0.0, 0.0, 1.0));
            let pixel = |k: usize| {
                let p = _mm_loadu_ps(p.as_ptr().add(k * 4));
                let by = _mm_or_ps(_mm_and_ps(_mm_shuffle_ps::<0xFF>(p, p), colours), whole);
                // (The second where either is no number: that comes out as the
                // lowest there is, and so 0, as does what is below it.)
                let held = _mm_min_ps(_mm_set1_ps(1.0), _mm_mul_ps(p, by));
                _mm_cvttps_epi32(_mm_add_ps(_mm_mul_ps(held, _mm_set1_ps(255.0)), _mm_set1_ps(0.5)))
            };
            let bytes = _mm_packus_epi16(_mm_packs_epi32(pixel(0), pixel(1)), _mm_packs_epi32(pixel(2), pixel(3)));
            _mm_storeu_si128(d.as_mut_ptr().cast(), bytes);
        }
        done += 16;
    }
    each_four(premultiplied8)(&from[done..], &mut into[done..]);
}

/// What the three colours of an 8-bit premultiplied pixel, as floats, are multiplied
/// by to be told apart from its alpha, for each alpha (`unpremultiply_exact`).
static BY_ALPHA: [[f32; 4]; 256] = {
    let mut by = [[0.0f32; 4]; 256];
    let mut alpha = 1;
    while alpha < 256 {
        let a = alpha as f32 * K255;
        let ia = if a < 1.0 { 1.0f32 / a } else { 1.0 };
        by[alpha] = [ia, ia, ia, 1.0];
        alpha += 1;
    }
    by
};

/// 8-bit premultiplied pixels as straight floats: every effect that works in floats
/// begins with this. The quotient is looked up, but where eight of them are worked
/// out at once.
fn apart(from: &[u8], into: &mut [MaybeUninit<f32>]) {
    #[cfg(target_arch = "x86_64")]
    if wavy_lanes::eight_at_once() {
        return into_runs(
            from,
            into,
            each_four(|s: &[u8]| {
                let mut d = [s[0], s[1], s[2], s[3]].map(|v| f32::from(v) * K255);
                unpremultiply_exact(&mut d);
                d
            }),
        );
    }
    into_runs(
        from,
        into,
        each_four(|s: &[u8]| {
            let by = &BY_ALPHA[usize::from(s[3])];
            std::array::from_fn(|k| f32::from(s[k]) * K255 * by[k])
        }),
    );
}

/// `n` values as `write` puts them there, from the pointer on, in memory that is
/// not cleared first.
///
/// # Safety
/// It writes them all, and reads none it has not written.
pub(crate) unsafe fn written<T: Copy>(n: usize, write: impl FnOnce(*mut T)) -> Vec<T> {
    let mut all = Vec::with_capacity(n);
    write(all.as_mut_ptr());
    all.set_len(n);
    all
}

/// `n` numbers in memory as it was left, for a picture of which only parts are made: what
/// is not made of it is never looked at. (Clearing 40 MB of it would take as long as the
/// parts do.)
pub(crate) fn as_left(n: usize) -> Vec<f32> {
    let mut all = Vec::<f32>::with_capacity(n);
    // (Not to be thought of as memory nobody ever wrote to.)
    let left = std::hint::black_box(all.as_mut_ptr());
    debug_assert_eq!(left, all.as_mut_ptr());
    // SAFETY: there is room for `n`, and every pattern of bits is a float.
    unsafe { all.set_len(n) };
    all
}

/// `f` with what of each row of the picture `to`, and of `from` of the same size, lies in
/// these squares.
fn parts_of<S: Sync, D: Send>(from: &[S], to: &mut [D], width: i32, squares: Squares, f: impl Fn(&[S], &mut [D]) + Sync) {
    let across = width.max(1) as usize;
    crate::share::rows(to, across * 4, across, |first, rows| {
        for (y, row) in (first..).zip(rows.chunks_exact_mut(across * 4)) {
            for (a, b) in squares.runs(y, across) {
                f(&from[(y * across + a) * 4..(y * across + b) * 4], &mut row[a * 4..b * 4]);
            }
        }
    });
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Pm8,
    Straight8,
    F32,
    F32Pm,
}

impl Format {
    pub fn is_float(self) -> bool {
        matches!(self, Format::F32 | Format::F32Pm)
    }
}

#[derive(Clone)]
pub enum Store {
    Bytes(Vec<u8>),
    Floats(Vec<f32>),
}

/// A picture, four channels a pixel (red, green, blue, alpha), rows one
/// after another with no gap.
#[derive(Clone)]
pub struct Image {
    pub width: i32,
    pub height: i32,
    pub format: Format,
    pub store: Store,
}

const K255: f32 = 1.0 / 255.0;
const K65535: f32 = 1.0 / 65535.0;

/// QRgbaFloat32::red8(): qRound(clamp01(v) * 255.f), and 0 for what is no number:
/// int(NaN) is INT_MIN in the C++, whose low byte is 0. In the words each kind of
/// processor has the fewest instructions for, since loops over whole pictures run it.
#[inline(always)]
pub fn round8(v: f32) -> u8 {
    #[cfg(target_arch = "aarch64")]
    {
        // (What a cast to a byte cannot hold is 0 or 255 by itself.)
        (v * 255.0f32 + 0.5f32) as u8
    }
    #[cfg(not(target_arch = "aarch64"))]
    {
        // (max() and min() ask for each what no number is, and a cast looks out
        // for what an i32 cannot hold: five times the instructions.)
        let c = if v > 0.0 { v } else { 0.0 };
        let c = if c < 1.0 { c } else { 1.0 };
        // SAFETY: from 0.5 to 255.5.
        unsafe { (c * 255.0f32 + 0.5f32).to_int_unchecked::<i32>() as u8 }
    }
}

/// 1/a as Qt's SSE4 code has it: rcpps, refined by one Newton step.
#[inline]
pub fn refined_reciprocal(a: f32) -> f32 {
    #[cfg(target_arch = "x86_64")]
    {
        // SAFETY: SSE is part of x86_64.
        unsafe {
            let va = _mm_set1_ps(a);
            let r = _mm_rcp_ps(va);
            let r = _mm_sub_ps(_mm_add_ps(r, r), _mm_mul_ps(r, _mm_mul_ps(r, va)));
            _mm_cvtss_f32(r)
        }
    }
    #[cfg(not(target_arch = "x86_64"))]
    {
        1.0 / a
    }
}

/// Round to nearest, ties to even: cvtps2dq.
#[inline]
fn round_even(v: f32) -> i32 {
    #[cfg(target_arch = "x86_64")]
    {
        // SAFETY: SSE2 is part of x86_64.
        unsafe { _mm_cvtss_si32(_mm_set_ss(v)) }
    }
    #[cfg(not(target_arch = "x86_64"))]
    {
        v.round_ties_even() as i32
    }
}

/// storeRGBA32FFromRGBA32F_sse4: premultiplied float to straight.
#[inline]
fn unpremultiply_float(p: &mut [f32]) {
    let a = p[3];
    if a == 1.0 {
    } else if a == 0.0 {
        p[..4].copy_from_slice(&[0.0; 4]);
    } else {
        let r = refined_reciprocal(a);
        p[0] *= r;
        p[1] *= r;
        p[2] *= r;
    }
}

/// QRgbaFloat32::unpremultiplied (an 8-bit premultiplied pixel read as
/// float straight goes this way).
#[inline]
fn unpremultiply_exact(p: &mut [f32]) {
    let a = p[3];
    if a <= 0.0 {
        p[..4].copy_from_slice(&[0.0; 4]);
    } else if a < 1.0 {
        let ia = 1.0f32 / a;
        p[0] *= ia;
        p[1] *= ia;
        p[2] *= ia;
    }
}

/// qUnpremultiply_sse4: 8-bit premultiplied to straight.
#[inline]
pub fn unpremultiply8(p: &mut [u8]) {
    debug_assert_eq!(p.len(), 4, "one pixel: a whole picture goes through unpremultiply_all");
    let a = p[3];
    if a == 255 {
        return;
    }
    if a == 0 {
        p[..4].copy_from_slice(&[0; 4]);
        return;
    }
    let ia = refined_reciprocal(f32::from(a)) * 255.0;
    for c in &mut p[..3] {
        *c = round_even(f32::from(*c) * ia).clamp(0, 255) as u8;
    }
}

/// The same for every pixel of a picture.
pub fn unpremultiply_all(picture: &mut [u8]) {
    each_pixel(picture, unpremultiply8);
}

/// qPremultiply: 8-bit straight to premultiplied.
#[inline]
pub fn premultiply8(p: &mut [u8]) {
    let a = u32::from(p[3]);
    for c in &mut p[..3] {
        let t = u32::from(*c) * a;
        *c = ((t + (t >> 8) + 0x80) >> 8) as u8;
    }
}

/// An 8-bit straight row widened to float premultiplied through 16 bits:
/// in runs of 2048 pixels, blocks of four premultiplied by mulhi (nought
/// where all four are clear, kept where all are opaque), the pixels after
/// the last whole block exactly (QRgba64::premultiplied).
fn straight8_row_to_f32pm(row: &[u8], out: &mut [f32]) {
    let width = row.len() / 4;
    let put = |out: &mut [f32], x: usize, w: [u16; 4]| {
        for k in 0..4 {
            out[x * 4 + k] = f32::from(w[k]) * K65535;
        }
    };
    let mut seg = 0;
    while seg < width {
        let count = (width - seg).min(2048);
        let mut i = 0usize;
        while i + 3 < count {
            let block = &row[(seg + i) * 4..(seg + i + 4) * 4];
            let any = (0..4).any(|k| block[k * 4 + 3] != 0);
            let all = (0..4).all(|k| block[k * 4 + 3] == 255);
            for k in 0..4 {
                let p = &block[k * 4..k * 4 + 4];
                let w = if !any {
                    [0; 4]
                } else if all {
                    [u16::from(p[0]) * 257, u16::from(p[1]) * 257, u16::from(p[2]) * 257, u16::from(p[3]) * 257]
                } else {
                    let a16 = u32::from(p[3]) * 257;
                    let mul = |c: u8| {
                        let v = ((u32::from(c) * 257) * a16) >> 16;
                        (v + (v >> 15)) as u16
                    };
                    [mul(p[0]), mul(p[1]), mul(p[2]), a16 as u16]
                };
                put(out, seg + i + k, w);
            }
            i += 4;
        }
        while i < count {
            let p = &row[(seg + i) * 4..(seg + i + 1) * 4];
            let a = u32::from(p[3]) * 257;
            let exact = |c: u8| {
                let x = u32::from(c) * 257 * a;
                ((x + (x >> 16) + 0x8000) >> 16) as u16
            };
            put(out, seg + i, [exact(p[0]), exact(p[1]), exact(p[2]), a as u16]);
            i += 1;
        }
        seg += count;
    }
}

impl Image {
    pub fn new(width: i32, height: i32, format: Format) -> Image {
        let n = width.max(0) as usize * height.max(0) as usize * 4;
        let store = if format.is_float() { Store::Floats(vec![0.0; n]) } else { Store::Bytes(vec![0; n]) };
        Image { width, height, format, store }
    }

    /// A drawn raster: tiny-skia's premultiplied RGBA bytes.
    pub fn from_pixmap(p: &Pixmap) -> Image {
        Image { width: p.width() as i32, height: p.height() as i32, format: Format::Pm8, store: Store::Bytes(p.data().to_vec()) }
    }

    /// The same raster, moved.
    pub fn owning(p: Pixmap) -> Image {
        Image { width: p.width() as i32, height: p.height() as i32, format: Format::Pm8, store: Store::Bytes(p.take()) }
    }

    /// As a raster to draw: 8-bit premultiplied.
    pub fn to_pixmap(self) -> Option<Pixmap> {
        let Image { width, height, store, .. } = self.into_format(Format::Pm8);
        let Store::Bytes(bytes) = store else { return None };
        let size = tiny_skia::IntSize::from_wh(width.max(1) as u32, height.max(1) as u32)?;
        Pixmap::from_vec(bytes, size)
    }

    pub fn floats(&self) -> &[f32] {
        match &self.store {
            Store::Floats(f) => f,
            Store::Bytes(_) => &[],
        }
    }

    pub fn floats_mut(&mut self) -> &mut Vec<f32> {
        match &mut self.store {
            Store::Floats(f) => f,
            Store::Bytes(_) => panic!("an 8-bit picture has no floats"),
        }
    }

    pub fn bytes_mut(&mut self) -> &mut Vec<u8> {
        match &mut self.store {
            Store::Bytes(b) => b,
            Store::Floats(_) => panic!("a float picture has no bytes"),
        }
    }

    /// Where the pixels start, and how many bytes a row takes.
    pub fn raw(&mut self) -> (*mut std::ffi::c_void, i32) {
        match &mut self.store {
            Store::Bytes(b) => (b.as_mut_ptr().cast(), self.width * 4),
            Store::Floats(f) => (f.as_mut_ptr().cast(), self.width * 16),
        }
    }

    /// A part of the picture, which lies within it, by itself.
    pub(crate) fn part(&self, part: wavy_gpu::Part) -> Image {
        fn cut<T: Copy + Send + Sync>(from: &[T], width: i32, wavy_gpu::Part { at: (x, y), size: (w, h) }: wavy_gpu::Part) -> Vec<T> {
            let row = w as usize * 4;
            let all = row * h as usize;
            // (Not cleared before it is filled: that would take longer than filling it.)
            let mut into = Vec::with_capacity(all);
            crate::share::rows(&mut into.spare_capacity_mut()[..all], row, w as usize, |first, rows| {
                for (k, into) in rows.chunks_exact_mut(row).enumerate() {
                    let from = &from[((y as usize + first + k) * width as usize + x as usize) * 4..][..row];
                    into.iter_mut().zip(from).for_each(|(into, &from)| {
                        into.write(from);
                    });
                }
            });
            // SAFETY: each of its `h` rows of `row` values was written above.
            unsafe { into.set_len(all) };
            into
        }
        let store = match &self.store {
            Store::Bytes(b) => Store::Bytes(cut(b, self.width, part)),
            Store::Floats(f) => Store::Floats(cut(f, self.width, part)),
        };
        Image { width: part.size.0, height: part.size.1, format: self.format, store }
    }

    /// What was made of a part of it, from the pixel `at` on, put in its place; the
    /// picture is then in that one's format.
    pub(crate) fn put(&mut self, made: &Image, at: (i32, i32)) {
        fn lay<T: Copy + Send + Sync>(into: &mut [T], width: i32, from: &[T], made: i32, (x, y): (i32, i32)) {
            let (across, row) = (width as usize * 4, made as usize * 4);
            let into = &mut into[y as usize * across..][..from.len() / row * across];
            crate::share::rows(into, across, made as usize, |first, rows| {
                for (into, from) in rows.chunks_exact_mut(across).zip(from[first * row..].chunks_exact(row)) {
                    into[x as usize * 4..][..row].copy_from_slice(from);
                }
            });
        }
        if self.format != made.format {
            let taken = std::mem::replace(self, Image::new(0, 0, Format::Pm8));
            *self = taken.into_format(made.format);
        }
        match (&mut self.store, &made.store) {
            (Store::Bytes(into), Store::Bytes(from)) => lay(into, self.width, from, made.width, at),
            (Store::Floats(into), Store::Floats(from)) => lay(into, self.width, from, made.width, at),
            _ => unreachable!("of one format"),
        }
    }

    /// The picture in `to`, converted as QImage converts.
    pub fn into_format(self, to: Format) -> Image {
        if self.format == to {
            return self;
        }
        if let Some(store) = self.read_across(to) {
            return Image { width: self.width, height: self.height, format: to, store };
        }
        // Bytes to bytes or floats to floats: each pixel changed where it is.
        let (width, height, from) = (self.width, self.height, self.format);
        let mut store = self.store;
        change(&mut store, from, to);
        Image { width, height, format: to, store }
    }

    /// A picture of its own in `to`, this one left as it was: the pixels
    /// into_format gives, each read from here and written once (no copy
    /// made first to be converted).
    pub fn converted(&self, to: Format) -> Image {
        if let Some(store) = (self.format != to).then(|| self.read_across(to)).flatten() {
            return Image { width: self.width, height: self.height, format: to, store };
        }
        let store = changed(&self.store, self.format, to);
        Image { width: self.width, height: self.height, format: to, store }
    }

    /// A copy of what lies in these squares of it, the rest of which is anything.
    pub(crate) fn copied_in(&self, squares: Squares) -> Image {
        let store = match &self.store {
            Store::Bytes(b) => Store::Bytes(b.clone()),
            Store::Floats(f) => {
                let mut into = as_left(f.len());
                parts_of(f, &mut into, self.width, squares, |from, into| into.copy_from_slice(from));
                Store::Floats(into)
            }
        };
        Image { store, ..*self }
    }

    /// into_format of what lies in these squares of it, and no more: the rest of the picture
    /// is then anything where it is in floats, and clear where it is in bytes. (From and to
    /// 8-bit straight pixels all of it.)
    pub(crate) fn part_into_format(self, to: Format, squares: Squares) -> Image {
        let Image { width, height, format: from, store } = self;
        let store = match (store, from, to) {
            (store, from, to) if from == to => store,
            (Store::Bytes(b), Format::Pm8, Format::F32 | Format::F32Pm) => {
                let mut f = as_left(b.len());
                parts_of(&b, &mut f, width, squares, |b, f| {
                    // SAFETY: as many floats, to be written.
                    let f = unsafe { std::slice::from_raw_parts_mut(f.as_mut_ptr().cast::<MaybeUninit<f32>>(), f.len()) };
                    if to == Format::F32 { apart(b, f) } else { each_value(|&v| f32::from(v) * K255)(b, f) }
                });
                Store::Floats(f)
            }
            (Store::Floats(mut f), Format::F32 | Format::F32Pm, Format::F32 | Format::F32Pm) => {
                let across = width.max(1) as usize;
                crate::share::rows(&mut f, across * 4, across, |first, rows| {
                    for (y, row) in (first..).zip(rows.chunks_exact_mut(across * 4)) {
                        for (a, b) in squares.runs(y, across) {
                            let part = row[a * 4..b * 4].chunks_exact_mut(4);
                            if to == Format::F32Pm { part.for_each(premultiply_float) } else { part.for_each(unpremultiply_float) }
                        }
                    }
                });
                Store::Floats(f)
            }
            (Store::Floats(f), Format::F32 | Format::F32Pm, Format::Pm8) => {
                let mut b = vec![0u8; f.len()];
                parts_of(&f, &mut b, width, squares, |f, b| {
                    // SAFETY: as many bytes, to be written.
                    let b = unsafe { std::slice::from_raw_parts_mut(b.as_mut_ptr().cast::<MaybeUninit<u8>>(), b.len()) };
                    if from == Format::F32 { premultiplied(f, b) } else { each_value(|&v| round8(v))(f, b) }
                });
                Store::Bytes(b)
            }
            (store, from, _) => return Image { width, height, format: from, store }.into_format(to),
        };
        Image { width, height, format: to, store }
    }

    /// The store in `to` where it changes kind (bytes to floats or back),
    /// read from this one; None where it stays bytes or floats.
    fn read_across(&self, to: Format) -> Option<Store> {
        self.rows_across(0..self.values(), to)
    }

    fn values(&self) -> usize {
        match &self.store {
            Store::Bytes(b) => b.len(),
            Store::Floats(f) => f.len(),
        }
    }

    /// The same of whole rows of it, from one value to another.
    fn rows_across(&self, part: std::ops::Range<usize>, to: Format) -> Option<Store> {
        match &self.store {
            Store::Bytes(b) => bytes_across(&b[part], self.width, self.format, to).map(Store::Floats),
            Store::Floats(f) => floats_across(&f[part], self.format, to).map(Store::Bytes),
        }
    }

    /// Rows `top` to `top + rows` of it as a picture of their own in `to`.
    pub(crate) fn strip(&self, top: i32, rows: i32, to: Format) -> Image {
        let row = self.width.max(0) as usize * 4;
        let part = top as usize * row..(top + rows) as usize * row;
        let of = |format, store| Image { width: self.width, height: rows, format, store };
        if let Some(store) = (self.format != to).then(|| self.rows_across(part.clone(), to)).flatten() {
            return of(to, store);
        }
        let store = match &self.store {
            Store::Bytes(b) => Store::Bytes(b[part].to_vec()),
            Store::Floats(f) => Store::Floats(f[part].to_vec()),
        };
        of(self.format, store).into_format(to)
    }

    /// Its values in `to`, which is 8-bit, written in `place`, which has room for
    /// just them.
    pub(crate) fn into_bytes(self, to: Format, place: &mut [MaybeUninit<u8>]) {
        match (&self.store, self.format, to) {
            (Store::Floats(f), Format::F32, Format::Pm8) => into_runs(f, place, premultiplied),
            (Store::Floats(f), Format::F32Pm, Format::Pm8) | (Store::Floats(f), Format::F32, Format::Straight8) => into_runs(f, place, each_value(|&v| round8(v))),
            _ => match self.into_format(to).store {
                Store::Bytes(b) => copied(&b, place),
                Store::Floats(_) => unreachable!("an 8-bit format"),
            },
        }
    }

    /// The same for one in floats.
    pub(crate) fn into_floats(self, to: Format, place: &mut [MaybeUninit<f32>]) {
        match self.into_format(to).store {
            Store::Floats(f) => copied(&f, place),
            Store::Bytes(_) => unreachable!("a float format"),
        }
    }
}

/// 8-bit rows of a picture `width` across, as floats.
fn bytes_across(b: &[u8], width: i32, from: Format, to: Format) -> Option<Vec<f32>> {
    Some(match (from, to) {
        (Format::Pm8, Format::F32Pm) => mapped(b, |&v| f32::from(v) * K255),
        (Format::Pm8, Format::F32) => made(b, apart),
        (Format::Straight8, Format::F32Pm) | (Format::Straight8, Format::F32) => {
            let mut f = vec![0f32; b.len()];
            let row = width.max(0) as usize * 4;
            if row > 0 {
                // Each row's blocks of four by themselves: the rows may go to
                // any worker.
                let rows = (RUN * 4 / row).max(1);
                share::chunks(&mut f, row * rows, |k, dst| {
                    let src = &b[k * row * rows..][..dst.len()];
                    at_best(#[inline(always)] || {
                        for (src, dst) in src.chunks_exact(row).zip(dst.chunks_exact_mut(row)) {
                            straight8_row_to_f32pm(src, dst);
                        }
                    });
                });
            }
            if to == Format::F32 {
                // Not confirmed against Qt: back to straight as the float
                // store unpremultiplies.
                each_pixel(&mut f, unpremultiply_float);
            }
            f
        }
        _ => return None,
    })
}

/// Float pixels in 8 bits.
fn floats_across(f: &[f32], from: Format, to: Format) -> Option<Vec<u8>> {
    Some(match (from, to) {
        (Format::F32Pm, Format::Pm8) | (Format::F32, Format::Straight8) => mapped(f, |&v| round8(v)),
        (Format::F32, Format::Pm8) => in_runs(f, premultiplied),
        (Format::F32Pm, Format::Straight8) => {
            // Not confirmed against Qt: through 8-bit premultiplied, as its
            // generic conversion goes.
            let mut b = mapped(f, |&v| round8(v));
            each_pixel(&mut b, unpremultiply8);
            b
        }
        _ => return None,
    })
}

/// A straight float pixel premultiplied.
#[inline(always)]
fn premultiply_float(p: &mut [f32]) {
    let a = p[3];
    p[0] *= a;
    p[1] *= a;
    p[2] *= a;
}

/// Every pixel from `from` to `to`, both in bytes or both in floats, where it is.
/// (Each way has a loop of its own, here and in `changed`: a call for every pixel
/// would take longer than what it does.)
fn change(store: &mut Store, from: Format, to: Format) {
    match (store, from, to) {
        (Store::Bytes(b), Format::Pm8, Format::Straight8) => each_pixel(b, unpremultiply8),
        (Store::Bytes(b), Format::Straight8, Format::Pm8) => each_pixel(b, premultiply8),
        (Store::Floats(f), Format::F32, Format::F32Pm) => each_pixel(f, premultiply_float),
        (Store::Floats(f), Format::F32Pm, Format::F32) => each_pixel(f, unpremultiply_float),
        _ => {}
    }
}

/// The same into a store of its own.
fn changed(store: &Store, from: Format, to: Format) -> Store {
    fn by<T: Copy + Send + Sync>(from: &[T], change: impl Fn(&mut [T]) + Sync + Send) -> Vec<T> {
        in_runs(
            from,
            each_four(|s: &[T]| {
                let mut d = [s[0], s[1], s[2], s[3]];
                change(&mut d);
                d
            }),
        )
    }
    match (store, from, to) {
        (Store::Bytes(b), Format::Pm8, Format::Straight8) => Store::Bytes(by(b, unpremultiply8)),
        (Store::Bytes(b), Format::Straight8, Format::Pm8) => Store::Bytes(by(b, premultiply8)),
        (Store::Floats(f), Format::F32, Format::F32Pm) => Store::Floats(by(f, premultiply_float)),
        (Store::Floats(f), Format::F32Pm, Format::F32) => Store::Floats(by(f, unpremultiply_float)),
        _ => store.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bytes_round_as_qt_rounds() {
        assert_eq!(round8(0.5 / 255.0), 1);
        assert_eq!(round8(-0.1), 0);
        assert_eq!(round8(1.7), 255);
        assert_eq!(round8(f32::NAN), 0);
        for v in 0..=255u8 {
            assert_eq!(round8(f32::from(v) * K255), v);
        }
    }

    /// However a run is gone through, a pixel comes out as it does by itself: every
    /// byte beside every alpha, and floats of every kind, no numbers among them.
    #[test]
    fn a_run_of_pixels_is_what_each_is_by_itself() {
        let bytes: Vec<u8> = (0..=255u8).flat_map(|a| (0..=255u8).flat_map(move |c| [c, c.wrapping_mul(7), 255 - c, a])).collect();
        let mut floats = vec![MaybeUninit::uninit(); bytes.len()];
        apart(&bytes, &mut floats);
        for (s, d) in bytes.chunks_exact(4).zip(floats.chunks_exact(4)) {
            let mut one = [s[0], s[1], s[2], s[3]].map(|v| f32::from(v) * K255);
            unpremultiply_exact(&mut one);
            // SAFETY: written just above.
            let d = [0, 1, 2, 3].map(|k| unsafe { d[k].assume_init() });
            assert_eq!(d.map(f32::to_bits), one.map(f32::to_bits), "{s:?}");
        }
        let plain = |v: f32| (v.max(0.0).min(1.0) * 255.0f32 + 0.5f32) as i32 as u8;
        let mut dice = 1u32;
        let mut values: Vec<f32> = [0.0, -0.0, 1.0, 0.5, 0.5 / 255.0, 1.5 / 255.0, 254.5 / 255.0, 1.0 + f32::EPSILON, 1.0 - f32::EPSILON / 2.0, 1e-40, -1e-40, 3e9, -3e9, 1e38, f32::MAX, f32::MIN, f32::INFINITY, f32::NEG_INFINITY, f32::NAN, -f32::NAN].to_vec();
        values.extend((0..=510).map(|k| k as f32 / 510.0));
        while values.len() < 200_003 {
            dice = dice.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            values.push(match dice >> 30 {
                0 => f32::from_bits(dice.rotate_left(13)),
                1 => (dice >> 8 & 0xffff) as f32 / 65535.0,
                2 => ((dice >> 8 & 0xff) as f32 + 0.5) / 255.0,
                _ => (dice >> 8 & 0xffff) as f32 / 16384.0 - 1.0,
            });
        }
        for &v in &values {
            assert_eq!(round8(v), plain(v), "{v:?}");
        }
        let whole = &values[..values.len() / 4 * 4];
        let mut out = vec![MaybeUninit::uninit(); whole.len()];
        into_runs(whole, &mut out, premultiplied);
        for (p, d) in whole.chunks_exact(4).zip(out.chunks_exact(4)) {
            // SAFETY: written just above.
            let d = [0, 1, 2, 3].map(|k| unsafe { d[k].assume_init() });
            assert_eq!(d, [plain(p[0] * p[3]), plain(p[1] * p[3]), plain(p[2] * p[3]), plain(p[3])], "{p:?}");
        }
    }

    /// Handed to an effect, a picture is what converting it gives, in every
    /// format, whatever lies between the effect's rows left alone.
    #[test]
    fn a_picture_handed_out_is_what_converting_gives() {
        for (w, h) in [(7u32, 5u32), (300, 200)] {
            let mut picture = Pixmap::new(w, h).unwrap();
            for (n, p) in picture.data_mut().chunks_exact_mut(4).enumerate() {
                let a = (n * 37 % 256) as u32;
                p.copy_from_slice(&[(n as u32 * 11 % (a + 1)) as u8, (n as u32 * 7 % (a + 1)) as u8, (a / 2) as u8, a as u8]);
            }
            for format in [Format::Pm8, Format::Straight8, Format::F32, Format::F32Pm] {
                let mut made = Image::from_pixmap(&picture).into_format(format);
                let (from, row) = made.raw();
                let row = row as usize;
                let gap = 32;
                let mut out = vec![-3.0f32; (row + gap) / 4 * h as usize];
                // SAFETY: `h` rows of a row and a gap, floats.
                unsafe { hand_out(&picture, format, out.as_mut_ptr().cast(), row + gap) };
                for y in 0..h as usize {
                    // SAFETY: both hold `h` rows of `row` bytes.
                    let (want, got) = unsafe { (std::slice::from_raw_parts(from.cast::<u8>().add(y * row), row), std::slice::from_raw_parts(out.as_ptr().cast::<u8>().add(y * (row + gap)), row)) };
                    assert_eq!(want, got, "{format:?} {w}x{h} row {y}");
                    assert!(out[(y * (row + gap) + row) / 4..(y + 1) * (row + gap) / 4].iter().all(|v| *v == -3.0));
                }
            }
        }
    }

    #[test]
    fn a_converted_copy_is_what_converting_gives() {
        let mut px = Vec::new();
        for a in (0..=255u8).step_by(3) {
            for c in (0..=a).step_by(11) {
                px.extend_from_slice(&[c, a - c, c / 3, a]);
            }
        }
        let n = (px.len() / 4) as i32;
        let formats = [Format::Pm8, Format::Straight8, Format::F32, Format::F32Pm];
        for from in formats {
            let start = Image { width: n, height: 1, format: Format::Pm8, store: Store::Bytes(px.clone()) }.into_format(from);
            for to in formats {
                let by_copy = start.converted(to);
                let by_taking = start.clone().into_format(to);
                assert_eq!(by_copy.format, by_taking.format);
                match (&by_copy.store, &by_taking.store) {
                    (Store::Bytes(a), Store::Bytes(b)) => assert_eq!(a, b, "{from:?} to {to:?}"),
                    (Store::Floats(a), Store::Floats(b)) => assert!(a.iter().zip(b).all(|(x, y)| x.to_bits() == y.to_bits()), "{from:?} to {to:?}"),
                    _ => panic!("{from:?} to {to:?}: a different store"),
                }
            }
        }
    }

    #[test]
    fn a_part_converted_is_that_part_of_all_of_it() {
        let (w, h) = (75usize, 40usize);
        let px: Vec<u8> = (0..w * h).flat_map(|k| {
            let a = (k * 37 % 256) as u32;
            [(k as u32 * 11 % (a + 1)) as u8, (k as u32 * 7 % (a + 1)) as u8, (a / 2) as u8, a as u8]
        }).collect();
        let on: Vec<u8> = (0..15).map(|k| u8::from(k % 4 != 1)).collect();
        let squares = Squares::new(&on, 5);
        let formats = [Format::Pm8, Format::F32, Format::F32Pm, Format::Straight8];
        for from in formats {
            let start = Image { width: w as i32, height: h as i32, format: Format::Pm8, store: Store::Bytes(px.clone()) }.into_format(from);
            for to in formats {
                let (part, all) = (start.clone().part_into_format(to, squares), start.clone().into_format(to));
                assert!(part.format == to && part.width == all.width && part.height == all.height);
                for y in 0..h {
                    for (a, b) in squares.runs(y, w) {
                        let at = (y * w + a) * 4..(y * w + b) * 4;
                        match (&part.store, &all.store) {
                            (Store::Bytes(part), Store::Bytes(all)) => assert_eq!(part[at.clone()], all[at], "{from:?} to {to:?}, row {y}"),
                            (Store::Floats(part), Store::Floats(all)) => assert_eq!(part[at.clone()], all[at], "{from:?} to {to:?}, row {y}"),
                            _ => panic!("{from:?} to {to:?}: a different store"),
                        }
                    }
                }
                if let (Store::Bytes(part), true) = (&part.store, from.is_float() && to == Format::Pm8) {
                    let outside = (0..h).flat_map(|y| (0..w).map(move |x| (x, y))).filter(|(x, y)| on[y / 16 * 5 + x / 16] == 0);
                    assert!(outside.into_iter().all(|(x, y)| part[(y * w + x) * 4..][..4] == [0; 4]));
                }
            }
        }
    }

    #[test]
    fn premultiplied_bytes_come_back() {
        let mut px = Vec::new();
        for a in 0..=255u8 {
            for c in (0..=a).step_by(7) {
                px.extend_from_slice(&[c, a - c, c / 2, a]);
            }
        }
        let n = (px.len() / 4) as i32;
        let image = Image { width: n, height: 1, format: Format::Pm8, store: Store::Bytes(px.clone()) };
        let back = image.into_format(Format::F32Pm).into_format(Format::Pm8);
        let Store::Bytes(b) = back.store else { panic!() };
        assert_eq!(b, px);
    }

    #[test]
    fn opaque_floats_unpremultiply_to_themselves() {
        let mut p = [0.25f32, 0.5, 0.75, 1.0];
        unpremultiply_float(&mut p);
        assert_eq!(p, [0.25, 0.5, 0.75, 1.0]);
        let mut q = [0.2f32, 0.1, 0.0, 0.4];
        unpremultiply_float(&mut q);
        assert!((q[0] - 0.5).abs() < 1e-6 && (q[1] - 0.25).abs() < 1e-6);
    }
}
