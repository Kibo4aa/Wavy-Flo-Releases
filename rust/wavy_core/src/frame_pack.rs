//! The pre-render cache's own ways of keeping a frame (prerender.cpp), byte
//! for byte: runs of whole pixels row by row (packImage, unpackImage), each
//! row's channels as planes of differences from the left (packPlanes,
//! unpackPlanes, deflated by the host's zlib), and a light frame's coverage
//! as differences from the left beside the host's JPEG (packLight,
//! unpackLight). A frame comes back from memory or from a file on disk:
//! reading checks what it is handed against the picture it is to fill and
//! says no rather than read or write past either.
//!
//! Runs: a row is a sequence of tokens, each a little-endian u16 followed by
//! pixels. The top bit set means one pixel repeated `(header & 0x7fff) + 1`
//! times; clear, `header + 1` pixels written out as they are.

/// The most pixels one token holds.
const LONGEST: usize = 32768;

/// A pixel's bytes read as one value, for the pixel sizes Qt's formats have.
trait Pixel: Copy + PartialEq {
    /// # Safety
    /// `size_of::<Self>()` bytes can be read at `at`.
    unsafe fn read(at: *const u8) -> Self;
}
macro_rules! pixel {
    ($($t:ty),*) => {$(
        impl Pixel for $t {
            #[inline(always)]
            unsafe fn read(at: *const u8) -> Self {
                (at as *const $t).read_unaligned()
            }
        }
    )*};
}
pixel!(u8, u16, [u8; 3], u32, u64, u128);

#[inline(always)]
fn token(out: &mut Vec<u8>, header: u16) {
    out.extend_from_slice(&header.to_le_bytes());
}

/// The pixels `from..upto` written out as they are, in tokens of at most
/// LONGEST.
#[inline(always)]
fn literal(out: &mut Vec<u8>, row: &[u8], bpp: usize, mut from: usize, upto: usize) {
    while from < upto {
        let count = (upto - from).min(LONGEST);
        token(out, (count - 1) as u16);
        out.extend_from_slice(&row[from * bpp..(from + count) * bpp]);
        from += count;
    }
}

/// One row as runs, its pixels compared as `P` (whose size is `bpp`).
#[inline(always)]
fn pack_row_as<P: Pixel>(out: &mut Vec<u8>, row: &[u8], width: usize) {
    let bpp = std::mem::size_of::<P>();
    debug_assert!(row.len() >= width * bpp);
    // SAFETY: pixel x of the row, x < width.
    let at = |x: usize| unsafe { P::read(row.as_ptr().add(x * bpp)) };
    let (mut x, mut literal_from) = (0usize, 0usize);
    while x < width {
        let pixel = at(x);
        let mut run = 1usize;
        while x + run < width && run < LONGEST && at(x + run) == pixel {
            run += 1;
        }
        if run >= 2 {
            literal(out, row, bpp, literal_from, x);
            token(out, 0x8000 | (run - 1) as u16);
            out.extend_from_slice(&row[x * bpp..(x + 1) * bpp]);
            literal_from = x + run;
        }
        x += run;
    }
    literal(out, row, bpp, literal_from, width);
}

/// One row as runs for a pixel of any other size: its bytes compared.
fn pack_row_bytes(out: &mut Vec<u8>, row: &[u8], width: usize, bpp: usize) {
    let at = |x: usize| &row[x * bpp..(x + 1) * bpp];
    let (mut x, mut literal_from) = (0usize, 0usize);
    while x < width {
        let mut run = 1usize;
        while x + run < width && run < LONGEST && at(x + run) == at(x) {
            run += 1;
        }
        if run >= 2 {
            literal(out, row, bpp, literal_from, x);
            token(out, 0x8000 | (run - 1) as u16);
            out.extend_from_slice(at(x));
            literal_from = x + run;
        }
        x += run;
    }
    literal(out, row, bpp, literal_from, width);
}

/// A picture as runs (packImage): `height` rows of `stride` bytes, each
/// `width` pixels of `bpp` bytes.
///
/// # Safety
/// `pixels` holds the rows.
pub unsafe fn pack_runs(pixels: *const u8, stride: isize, width: usize, height: usize, bpp: usize) -> Vec<u8> {
    // As the C++ reserved: an eighth of the plain frame, and a little.
    let mut out = Vec::with_capacity(width * height * bpp / 8 + 1024);
    for y in 0..height {
        let row = std::slice::from_raw_parts(pixels.offset(stride * y as isize), width * bpp);
        match bpp {
            1 => pack_row_as::<u8>(&mut out, row, width),
            2 => pack_row_as::<u16>(&mut out, row, width),
            3 => pack_row_as::<[u8; 3]>(&mut out, row, width),
            4 => pack_row_as::<u32>(&mut out, row, width),
            8 => pack_row_as::<u64>(&mut out, row, width),
            16 => pack_row_as::<u128>(&mut out, row, width),
            _ => pack_row_bytes(&mut out, row, width, bpp),
        }
    }
    out
}

/// A pixel written `count` times from `x` on.
#[inline(always)]
fn repeat(row: &mut [u8], x: usize, count: usize, pixel: &[u8]) {
    let bpp = pixel.len();
    let span = &mut row[x * bpp..(x + count) * bpp];
    match bpp {
        4 => {
            let value = u32::from_ne_bytes([pixel[0], pixel[1], pixel[2], pixel[3]]);
            for to in span.chunks_exact_mut(4) {
                to.copy_from_slice(&value.to_ne_bytes());
            }
        }
        0 => {}
        _ => {
            for to in span.chunks_exact_mut(bpp) {
                to.copy_from_slice(pixel);
            }
        }
    }
}

/// Runs read back into a picture the host made (unpackImage): false when the
/// data is short, a token reaches past its row, or anything else that is not
/// runs of this picture -- whatever was written then is not to be used.
///
/// # Safety
/// `pixels` holds `height` rows of `stride` bytes, each `width` pixels of
/// `bpp` bytes, nobody else's.
pub unsafe fn unpack_runs(data: &[u8], pixels: *mut u8, stride: isize, width: usize, height: usize, bpp: usize) -> bool {
    let mut at = 0usize;
    for y in 0..height {
        let row = std::slice::from_raw_parts_mut(pixels.offset(stride * y as isize), width * bpp);
        let mut x = 0usize;
        while x < width {
            if data.len() - at < 2 {
                return false;
            }
            let header = u16::from_le_bytes([data[at], data[at + 1]]);
            at += 2;
            let count = usize::from(header & 0x7fff) + 1;
            if count > width - x {
                return false;
            }
            if header & 0x8000 != 0 {
                if data.len() - at < bpp {
                    return false;
                }
                repeat(row, x, count, &data[at..at + bpp]);
                at += bpp;
            } else {
                let bytes = count * bpp;
                if data.len() - at < bytes {
                    return false;
                }
                row[x * bpp..x * bpp + bytes].copy_from_slice(&data[at..at + bytes]);
                at += bytes;
            }
            x += count;
        }
    }
    true
}

/// One picture's rows as planes, its pixels `B` bytes: a pixel read whole and
/// its bytes' differences written to their planes, the channels side by side
/// (each a chain of its own) where the C++ went along each plane in turn.
///
/// # Safety
/// As `pack_planes`, `planes` holding width * height * B bytes.
#[inline(always)]
unsafe fn pack_planes_as<const B: usize>(pixels: *const u8, stride: isize, width: usize, height: usize, planes: *mut u8) {
    for y in 0..height {
        let row = pixels.offset(stride * y as isize);
        let out = planes.add(y * width * B);
        let mut previous = [0u8; B];
        for x in 0..width {
            let value = (row.add(x * B) as *const [u8; B]).read_unaligned();
            for c in 0..B {
                *out.add(c * width + x) = value[c].wrapping_sub(previous[c]);
            }
            previous = value;
        }
    }
}

/// Each row's channels as planes, each byte its difference from the one to
/// its left in the plane (packPlanes, before the deflating): `planes` holds
/// `width * height * bpp` bytes.
///
/// # Safety
/// `pixels` holds the rows.
pub unsafe fn pack_planes(pixels: *const u8, stride: isize, width: usize, height: usize, bpp: usize, planes: &mut [u8]) {
    if width == 0 || planes.len() < width * height * bpp {
        return;
    }
    let out = planes.as_mut_ptr();
    match bpp {
        1 => pack_planes_as::<1>(pixels, stride, width, height, out),
        2 => pack_planes_as::<2>(pixels, stride, width, height, out),
        3 => pack_planes_as::<3>(pixels, stride, width, height, out),
        4 => pack_planes_as::<4>(pixels, stride, width, height, out),
        8 => pack_planes_as::<8>(pixels, stride, width, height, out),
        16 => pack_planes_as::<16>(pixels, stride, width, height, out),
        _ => {
            // Any other size, as the C++ went: along each plane in turn.
            let mut write = out;
            for y in 0..height {
                let row = pixels.offset(stride * y as isize);
                for channel in 0..bpp {
                    let mut previous = 0u8;
                    for x in 0..width {
                        let value = *row.add(x * bpp + channel);
                        *write = value.wrapping_sub(previous);
                        write = write.add(1);
                        previous = value;
                    }
                }
            }
        }
    }
}

/// The planes read back into rows of `B`-byte pixels: each pixel's bytes
/// summed from their planes side by side and written whole.
///
/// # Safety
/// As `unpack_planes`, `planes` holding width * height * B bytes.
#[inline(always)]
unsafe fn unpack_planes_as<const B: usize>(planes: *const u8, pixels: *mut u8, stride: isize, width: usize, height: usize) {
    for y in 0..height {
        let row = pixels.offset(stride * y as isize);
        let from = planes.add(y * width * B);
        let mut value = [0u8; B];
        for x in 0..width {
            for c in 0..B {
                value[c] = value[c].wrapping_add(*from.add(c * width + x));
            }
            (row.add(x * B) as *mut [u8; B]).write_unaligned(value);
        }
    }
}

/// The planes, inflated, read back into a picture the host made
/// (unpackPlanes): false when there are not exactly the picture's bytes.
///
/// # Safety
/// As `unpack_runs`.
pub unsafe fn unpack_planes(planes: &[u8], pixels: *mut u8, stride: isize, width: usize, height: usize, bpp: usize) -> bool {
    if planes.len() != width * height * bpp {
        return false;
    }
    if width == 0 {
        return true;
    }
    let from = planes.as_ptr();
    match bpp {
        1 => unpack_planes_as::<1>(from, pixels, stride, width, height),
        2 => unpack_planes_as::<2>(from, pixels, stride, width, height),
        3 => unpack_planes_as::<3>(from, pixels, stride, width, height),
        4 => unpack_planes_as::<4>(from, pixels, stride, width, height),
        8 => unpack_planes_as::<8>(from, pixels, stride, width, height),
        16 => unpack_planes_as::<16>(from, pixels, stride, width, height),
        _ => {
            let mut read = from;
            for y in 0..height {
                let row = pixels.offset(stride * y as isize);
                for channel in 0..bpp {
                    let mut previous = 0u8;
                    for x in 0..width {
                        previous = previous.wrapping_add(*read);
                        read = read.add(1);
                        *row.add(x * bpp + channel) = previous;
                    }
                }
            }
        }
    }
    true
}

/// Whether every pixel of a straight ARGB32 picture is opaque (packLight).
///
/// # Safety
/// `pixels` holds `height` rows of `stride` bytes, `width` pixels each.
pub unsafe fn opaque(pixels: *const u8, stride: isize, width: usize, height: usize) -> bool {
    (0..height).all(|y| {
        let row = std::slice::from_raw_parts(pixels.offset(stride * y as isize) as *const [u8; 4], width);
        // ARGB32 in memory: B, G, R, A.
        row.iter().all(|p| p[3] == 255)
    })
}

/// A straight ARGB32 picture's coverage, each value its difference from the
/// one to its left (packLight, before the deflating): `plane` holds
/// `width * height` bytes.
///
/// # Safety
/// As `opaque`.
pub unsafe fn alpha_deltas(pixels: *const u8, stride: isize, width: usize, height: usize, plane: &mut [u8]) {
    for (y, to) in plane.chunks_exact_mut(width.max(1)).take(height).enumerate() {
        let row = std::slice::from_raw_parts(pixels.offset(stride * y as isize) as *const [u8; 4], width);
        let mut left = 0u8;
        for (d, p) in to.iter_mut().zip(row) {
            *d = p[3].wrapping_sub(left);
            left = p[3];
        }
    }
}

/// The coverage, inflated, laid into a straight ARGB32 picture's alpha
/// (unpackLight): false when there are not exactly the picture's values.
///
/// # Safety
/// `pixels` holds the picture, nobody else's.
pub unsafe fn alpha_restore(plane: &[u8], pixels: *mut u8, stride: isize, width: usize, height: usize) -> bool {
    if plane.len() != width * height {
        return false;
    }
    for (y, from) in plane.chunks_exact(width.max(1)).take(height).enumerate() {
        let row = std::slice::from_raw_parts_mut(pixels.offset(stride * y as isize) as *mut [u8; 4], width);
        let mut a = 0u8;
        for (p, d) in row.iter_mut().zip(from) {
            a = a.wrapping_add(*d);
            p[3] = a;
        }
    }
    true
}

pub mod ffi {
    use super::*;
    use std::ffi::c_void;

    /// Bytes handed to the host, whole, once.
    pub type TakeBytes = unsafe extern "C" fn(user: *mut c_void, bytes: *const u8, length: usize);

    fn size(width: i32, height: i32, bpp: i32) -> Option<(usize, usize, usize)> {
        (width >= 0 && height >= 0 && bpp >= 0).then_some((width as usize, height as usize, bpp as usize))
    }

    /// packImage: the picture as runs, handed to `take`. 1 when there is no
    /// picture to pack (no pixel size, no width) and nothing was handed.
    ///
    /// # Safety
    /// `pixels` holds the picture.
    #[no_mangle]
    pub unsafe extern "C" fn wavy_pack_runs(
        pixels: *const u8, stride: i64, width: i32, height: i32, bpp: i32, take: Option<TakeBytes>, user: *mut c_void,
    ) -> i32 {
        let (Some(take), Some((w, h, b))) = (take, size(width, height, bpp)) else { return 1 };
        if b == 0 || w == 0 || pixels.is_null() {
            return 1;
        }
        let out = pack_runs(pixels, stride as isize, w, h, b);
        take(user, out.as_ptr(), out.len());
        0
    }

    /// unpackImage: 1 when the runs filled the picture, 0 when they were not
    /// runs of it.
    ///
    /// # Safety
    /// `data` holds `length` bytes; `pixels` the picture.
    #[no_mangle]
    pub unsafe extern "C" fn wavy_unpack_runs(
        data: *const u8, length: usize, pixels: *mut u8, stride: i64, width: i32, height: i32, bpp: i32,
    ) -> i32 {
        let Some((w, h, b)) = size(width, height, bpp) else { return 0 };
        if pixels.is_null() && w * h * b > 0 {
            return 0;
        }
        let data = if data.is_null() { &[][..] } else { std::slice::from_raw_parts(data, length) };
        i32::from(unpack_runs(data, pixels, stride as isize, w, h, b))
    }

    /// packPlanes before the deflating: `planes` holds width * height * bpp.
    ///
    /// # Safety
    /// `pixels` holds the picture.
    #[no_mangle]
    pub unsafe extern "C" fn wavy_pack_planes(pixels: *const u8, stride: i64, width: i32, height: i32, bpp: i32, planes: *mut u8) {
        let Some((w, h, b)) = size(width, height, bpp) else { return };
        if pixels.is_null() || planes.is_null() {
            return;
        }
        pack_planes(pixels, stride as isize, w, h, b, std::slice::from_raw_parts_mut(planes, w * h * b));
    }

    /// unpackPlanes after the inflating: 1 when the planes filled the picture.
    ///
    /// # Safety
    /// `planes` holds `length` bytes; `pixels` the picture.
    #[no_mangle]
    pub unsafe extern "C" fn wavy_unpack_planes(
        planes: *const u8, length: usize, pixels: *mut u8, stride: i64, width: i32, height: i32, bpp: i32,
    ) -> i32 {
        let Some((w, h, b)) = size(width, height, bpp) else { return 0 };
        if pixels.is_null() && w * h * b > 0 {
            return 0;
        }
        let planes = if planes.is_null() { &[][..] } else { std::slice::from_raw_parts(planes, length) };
        i32::from(unpack_planes(planes, pixels, stride as isize, w, h, b))
    }

    /// packLight's look at the coverage: 1 when every pixel is opaque.
    ///
    /// # Safety
    /// `pixels` holds the straight ARGB32 picture.
    #[no_mangle]
    pub unsafe extern "C" fn wavy_alpha_opaque(pixels: *const u8, stride: i64, width: i32, height: i32) -> i32 {
        let Some((w, h, _)) = size(width, height, 4) else { return 1 };
        if pixels.is_null() {
            return 1;
        }
        i32::from(opaque(pixels, stride as isize, w, h))
    }

    /// packLight's coverage before the deflating: `plane` holds width * height.
    ///
    /// # Safety
    /// `pixels` holds the straight ARGB32 picture.
    #[no_mangle]
    pub unsafe extern "C" fn wavy_alpha_deltas(pixels: *const u8, stride: i64, width: i32, height: i32, plane: *mut u8) {
        let Some((w, h, _)) = size(width, height, 4) else { return };
        if pixels.is_null() || plane.is_null() {
            return;
        }
        alpha_deltas(pixels, stride as isize, w, h, std::slice::from_raw_parts_mut(plane, w * h));
    }

    /// unpackLight's coverage after the inflating: 1 when it filled the alpha.
    ///
    /// # Safety
    /// `plane` holds `length` bytes; `pixels` the straight ARGB32 picture.
    #[no_mangle]
    pub unsafe extern "C" fn wavy_alpha_restore(plane: *const u8, length: usize, pixels: *mut u8, stride: i64, width: i32, height: i32) -> i32 {
        let Some((w, h, _)) = size(width, height, 4) else { return 0 };
        if pixels.is_null() && w * h > 0 {
            return 0;
        }
        let plane = if plane.is_null() { &[][..] } else { std::slice::from_raw_parts(plane, length) };
        i32::from(alpha_restore(plane, pixels, stride as isize, w, h))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn picture(width: usize, height: usize, bpp: usize, seed: u64) -> Vec<u8> {
        let mut state = seed;
        let mut next = || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state
        };
        let mut out = vec![0u8; width * height * bpp];
        // Runs of a few pixels alike, and some alone.
        let mut x = 0;
        while x < width * height {
            let len = 1 + (next() % 7) as usize;
            let pixel: Vec<u8> = (0..bpp).map(|_| (next() % 3) as u8).collect();
            for p in x..(x + len).min(width * height) {
                out[p * bpp..(p + 1) * bpp].copy_from_slice(&pixel);
            }
            x += len;
        }
        out
    }

    #[test]
    fn runs_and_planes_come_back() {
        for bpp in [1usize, 2, 3, 4, 6, 8, 16] {
            for (width, height) in [(1usize, 1usize), (7, 3), (40000, 2), (33, 17)] {
                let px = picture(width, height, bpp, (bpp * 1000 + width) as u64);
                let stride = (width * bpp) as isize;
                let packed = unsafe { pack_runs(px.as_ptr(), stride, width, height, bpp) };
                let mut back = vec![0u8; px.len()];
                assert!(unsafe { unpack_runs(&packed, back.as_mut_ptr(), stride, width, height, bpp) });
                assert_eq!(back, px, "runs, {bpp} bytes, {width}x{height}");
                // Short by a byte: refused.
                if !packed.is_empty() {
                    assert!(!unsafe { unpack_runs(&packed[..packed.len() - 1], back.as_mut_ptr(), stride, width, height, bpp) });
                }
                let mut planes = vec![0u8; px.len()];
                unsafe { pack_planes(px.as_ptr(), stride, width, height, bpp, &mut planes) };
                let mut again = vec![0u8; px.len()];
                assert!(unsafe { unpack_planes(&planes, again.as_mut_ptr(), stride, width, height, bpp) });
                assert_eq!(again, px, "planes, {bpp} bytes, {width}x{height}");
            }
        }
    }

    #[test]
    fn a_run_past_its_row_is_refused() {
        // One row of two pixels: a run of three.
        let data = [0x02u8, 0x80, 1, 2, 3, 4];
        let mut px = [0u8; 8];
        assert!(!unsafe { unpack_runs(&data, px.as_mut_ptr(), 8, 2, 1, 4) });
    }

    #[test]
    fn coverage_comes_back() {
        let width = 5;
        let px: Vec<u8> = (0..width * 2 * 4).map(|i| (i * 37 % 256) as u8).collect();
        let mut plane = vec![0u8; width * 2];
        unsafe { alpha_deltas(px.as_ptr(), (width * 4) as isize, width, 2, &mut plane) };
        let mut back = px.clone();
        for p in back.chunks_exact_mut(4) {
            p[3] = 0;
        }
        assert!(unsafe { alpha_restore(&plane, back.as_mut_ptr(), (width * 4) as isize, width, 2) });
        assert_eq!(back, px);
        assert!(!unsafe { opaque(px.as_ptr(), (width * 4) as isize, width, 2) });
    }
}
