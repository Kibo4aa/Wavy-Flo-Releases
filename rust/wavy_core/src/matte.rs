//! A layer's masks laid over it: the pixel steps of engine.cpp's
//! applyFeatheredMasks, term for term -- a hard mask's matte turned inside
//! out, a mask's opacity, and the matte laid over the layer's premultiplied
//! pixels, eight bits (Qt's divide by 255, exactly) or floats. The masks'
//! shapes are drawn by Qt and feathered by feather.rs; which masks there are,
//! where they reach and the matte's cache stay in the C++, and the pictures
//! are the host's. Mattes are ARGB32 premultiplied grays: their alpha is what
//! counts.

use crate::pool::{share, In, Out};
use crate::tracker::Parallel;

/// A gray of `a`, ARGB32 premultiplied (`a` as the C++'s quint32 of an int).
#[inline(always)]
fn gray(a: i32) -> u32 {
    let a = a as u32;
    (a << 24) | (a << 16) | (a << 8) | a
}

/// `int(x)` as MSVC makes it: cut towards zero, the lowest int for anything
/// out of range or no number.
#[inline(always)]
fn cut(x: f32) -> i32 {
    #[cfg(target_arch = "x86_64")]
    {
        use core::arch::x86_64::{_mm_cvttss_si32, _mm_set_ss};
        // SAFETY: SSE is every x86-64 processor's.
        unsafe { _mm_cvttss_si32(_mm_set_ss(x)) }
    }
    #[cfg(not(target_arch = "x86_64"))]
    {
        if x.is_nan() || x >= 2147483648.0 || x < -2147483648.0 {
            i32::MIN
        } else {
            x as i32
        }
    }
}

/// A hard mask turned inside out where it lies: each pixel the gray of 255
/// less its alpha.
///
/// # Safety
/// `pixels` holds `height` rows of `stride` bytes, each `width` 32-bit pixels.
pub unsafe fn invert(pixels: *mut u8, stride: isize, width: i32, height: i32) {
    if width <= 0 {
        return;
    }
    for y in 0..height.max(0) {
        let row = std::slice::from_raw_parts_mut(pixels.offset(stride * y as isize) as *mut u32, width as usize);
        for p in row.iter_mut() {
            *p = gray(255 - (*p >> 24) as i32);
        }
    }
}

/// A mask's opacity (0 to 1) laid on its matte where it lies: each pixel the
/// gray of its alpha times `opacity`, rounded as the C++ rounded it
/// (`int(float(a) * opacity + 0.5f)`).
///
/// # Safety
/// As `invert`.
pub unsafe fn fade(pixels: *mut u8, stride: isize, width: i32, height: i32, opacity: f32) {
    if width <= 0 {
        return;
    }
    for y in 0..height.max(0) {
        let row = std::slice::from_raw_parts_mut(pixels.offset(stride * y as isize) as *mut u32, width as usize);
        for p in row.iter_mut() {
            *p = gray(cut((*p >> 24) as f32 * opacity + 0.5f32));
        }
    }
}

/// `x * a / 255` as Qt's premultiplying rounds it, exactly, for bytes.
#[inline(always)]
fn times(x: u32, a: u32) -> u32 {
    let t = x * a + 128;
    (t + (t >> 8)) >> 8
}

/// Four pixels' four bytes each times their matte's alpha (`times`), in
/// sixteen-bit lanes: no product passes 65,535, so the lanes give the same
/// numbers as the C++'s 32-bit ones.
#[cfg(target_arch = "x86_64")]
#[inline(always)]
unsafe fn times_four(src: *const u32, matte: *const u32, dst: *mut u32) {
    use core::arch::x86_64::*;
    let zero = _mm_setzero_si128();
    let s = _mm_loadu_si128(src as *const __m128i);
    let a = _mm_srli_epi32(_mm_loadu_si128(matte as *const __m128i), 24);
    // Each pixel's alpha in each of its four sixteen-bit lanes.
    let a2 = _mm_or_si128(a, _mm_slli_epi32(a, 16));
    let (a_lo, a_hi) = (_mm_unpacklo_epi32(a2, a2), _mm_unpackhi_epi32(a2, a2));
    let half = _mm_set1_epi16(128);
    let product = |x: __m128i, a: __m128i| {
        let t = _mm_add_epi16(_mm_mullo_epi16(x, a), half);
        _mm_srli_epi16(_mm_add_epi16(t, _mm_srli_epi16(t, 8)), 8)
    };
    let lo = product(_mm_unpacklo_epi8(s, zero), a_lo);
    let hi = product(_mm_unpackhi_epi8(s, zero), a_hi);
    _mm_storeu_si128(dst as *mut __m128i, _mm_packus_epi16(lo, hi));
}

/// Whether the four mattes at `matte` are all of alpha `alpha`.
#[cfg(target_arch = "x86_64")]
#[inline(always)]
unsafe fn all_of(matte: *const u32, alpha: i32) -> bool {
    use core::arch::x86_64::*;
    let a = _mm_srli_epi32(_mm_loadu_si128(matte as *const __m128i), 24);
    _mm_movemask_epi8(_mm_cmpeq_epi32(a, _mm_set1_epi32(alpha))) == 0xffff
}

/// The matte laid over eight-bit premultiplied pixels (ARGB32 premultiplied)
/// in the columns `left..right` of the rows `top..bottom`: each byte of `src`
/// times its matte's alpha into `dst`. Where the matte is whole, a `dst`
/// that is already `src` (`outside_opaque`: the layer as it was outside the
/// masks) is left, and else the pixel is copied; where it is nothing, the
/// pixel is clear -- as the product would make them anyway.
///
/// # Safety
/// The three pictures hold the rows and columns asked for at their strides;
/// `dst` is no other's.
#[allow(clippy::too_many_arguments)]
pub unsafe fn lay_bytes(
    src: *const u8, src_stride: isize, dst: *mut u8, dst_stride: isize, matte: *const u8, matte_stride: isize, left: i32, top: i32,
    right: i32, bottom: i32, outside_opaque: bool, rows: Parallel,
) {
    if right <= left || bottom <= top {
        return;
    }
    let (src, dst, matte) = (In(src), Out(dst), In(matte));
    let (l, r) = (left as usize, right as usize);
    share(rows, bottom - top, &|y0, y1| {
        for y in top + y0..top + y1 {
            let y = y as isize;
            // SAFETY: row y of each picture; this worker's in `dst`.
            let s = unsafe { src.at().offset(src_stride * y) as *const u32 };
            let d = unsafe { dst.at().offset(dst_stride * y) as *mut u32 };
            let m = unsafe { matte.at().offset(matte_stride * y) as *const u32 };
            let mut x = l;
            #[cfg(target_arch = "x86_64")]
            while x + 4 <= r {
                // SAFETY: four pixels of the row, inside the columns asked for.
                unsafe {
                    if all_of(m.add(x), 255) {
                        if !outside_opaque {
                            std::ptr::copy_nonoverlapping(s.add(x), d.add(x), 4);
                        }
                    } else {
                        times_four(s.add(x), m.add(x), d.add(x));
                    }
                }
                x += 4;
            }
            while x < r {
                // SAFETY: a pixel of the row.
                unsafe {
                    let ma = *m.add(x) >> 24;
                    if ma == 255 {
                        if !outside_opaque {
                            *d.add(x) = *s.add(x);
                        }
                    } else if ma == 0 {
                        *d.add(x) = 0;
                    } else {
                        let p = *s.add(x);
                        *d.add(x) = (times(p >> 24, ma) << 24)
                            | (times((p >> 16) & 0xff, ma) << 16)
                            | (times((p >> 8) & 0xff, ma) << 8)
                            | times(p & 0xff, ma);
                    }
                }
                x += 1;
            }
        }
    });
}

/// The matte laid over float premultiplied pixels (RGBA32FPx4 premultiplied)
/// as `lay_bytes` lays it over bytes: each float times the matte's alpha over
/// 255; a whole matte copies the pixel bit for bit (unless `dst` is `src`
/// already), none clears it to zeros -- not numbers, infinities and signs
/// whatever they were.
///
/// # Safety
/// As `lay_bytes`, `src_stride` and `dst_stride` in bytes.
#[allow(clippy::too_many_arguments)]
pub unsafe fn lay_floats(
    src: *const u8, src_stride: isize, dst: *mut u8, dst_stride: isize, matte: *const u8, matte_stride: isize, left: i32, top: i32,
    right: i32, bottom: i32, outside_opaque: bool, rows: Parallel,
) {
    if right <= left || bottom <= top {
        return;
    }
    let (src, dst, matte) = (In(src), Out(dst), In(matte));
    let (l, r) = (left as usize, right as usize);
    share(rows, bottom - top, &|y0, y1| {
        for y in top + y0..top + y1 {
            let y = y as isize;
            // SAFETY: row y of each picture; this worker's in `dst`.
            let s = unsafe { src.at().offset(src_stride * y) as *const [f32; 4] };
            let d = unsafe { dst.at().offset(dst_stride * y) as *mut [f32; 4] };
            let m = unsafe { matte.at().offset(matte_stride * y) as *const u32 };
            for x in l..r {
                // SAFETY: a pixel of the row.
                unsafe {
                    let ma = *m.add(x) >> 24;
                    if ma == 255 {
                        if !outside_opaque {
                            *d.add(x) = *s.add(x);
                        }
                    } else if ma == 0 {
                        *d.add(x) = [0.0; 4];
                    } else {
                        let a = ma as f32 * (1.0f32 / 255.0f32);
                        let p = *s.add(x);
                        *d.add(x) = [p[0] * a, p[1] * a, p[2] * a, p[3] * a];
                    }
                }
            }
        }
    });
}

pub mod ffi {
    use super::*;
    use crate::tracker::ParallelFor;
    use std::ffi::c_void;

    /// A hard mask's matte turned inside out (matte.rs `invert`).
    ///
    /// # Safety
    /// `pixels` holds the matte.
    #[no_mangle]
    pub unsafe extern "C" fn wavy_matte_invert(pixels: *mut u8, stride: i64, width: i32, height: i32) {
        if !pixels.is_null() {
            invert(pixels, stride as isize, width, height);
        }
    }

    /// A mask's opacity, 0 to 1, laid on its matte (matte.rs `fade`).
    ///
    /// # Safety
    /// `pixels` holds the matte.
    #[no_mangle]
    pub unsafe extern "C" fn wavy_matte_fade(pixels: *mut u8, stride: i64, width: i32, height: i32, opacity: f32) {
        if !pixels.is_null() {
            fade(pixels, stride as isize, width, height, opacity);
        }
    }

    /// The matte laid over the layer's pixels in `left..right` x
    /// `top..bottom`: eight-bit (`floats` 0) or float (`floats` 1)
    /// premultiplied, strides in bytes; rows shared out by `rows`.
    ///
    /// # Safety
    /// The pictures hold what they say.
    #[no_mangle]
    pub unsafe extern "C" fn wavy_matte_lay(
        src: *const u8, src_stride: i64, dst: *mut u8, dst_stride: i64, matte: *const u8, matte_stride: i64, left: i32, top: i32,
        right: i32, bottom: i32, outside_opaque: i32, floats: i32, rows: Option<ParallelFor>, host: *mut c_void,
    ) {
        let Some(rows) = rows else { return };
        if src.is_null() || dst.is_null() || matte.is_null() {
            return;
        }
        let rows = Parallel { run: rows, host };
        let lay = if floats != 0 { lay_floats } else { lay_bytes };
        lay(
            src,
            src_stride as isize,
            dst,
            dst_stride as isize,
            matte,
            matte_stride as isize,
            left,
            top,
            right,
            bottom,
            outside_opaque != 0,
            rows,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pool::inline;

    fn here() -> Parallel {
        Parallel { run: inline, host: std::ptr::null_mut() }
    }

    /// Four at a time against one at a time, every byte against every alpha.
    #[test]
    fn four_at_once_is_one_at_a_time() {
        let width = 256usize;
        for a in 0..=255u32 {
            let src: Vec<u32> = (0..width as u32).map(|v| (v << 24) | (v.wrapping_mul(7) & 0xff) << 16 | (255 - v) << 8 | (v ^ 0x5a)).collect();
            let matte = vec![a << 24 | a << 16 | a << 8 | a; width];
            for outside_opaque in [false, true] {
                let mut dst = if outside_opaque { src.clone() } else { vec![0u32; width] };
                unsafe {
                    lay_bytes(
                        src.as_ptr() as *const u8,
                        0,
                        dst.as_mut_ptr() as *mut u8,
                        0,
                        matte.as_ptr() as *const u8,
                        0,
                        0,
                        0,
                        width as i32,
                        1,
                        outside_opaque,
                        here(),
                    )
                };
                for (x, (&got, &p)) in dst.iter().zip(&src).enumerate() {
                    let want = if a == 255 {
                        p
                    } else if a == 0 {
                        0
                    } else {
                        (times(p >> 24, a) << 24) | (times((p >> 16) & 0xff, a) << 16) | (times((p >> 8) & 0xff, a) << 8) | times(p & 0xff, a)
                    };
                    assert_eq!(got, want, "alpha {a} pixel {x}");
                }
            }
        }
    }

    #[test]
    fn qt_rounding_of_the_product() {
        for x in 0..=255u32 {
            assert_eq!(times(x, 255), x);
            assert_eq!(times(x, 0), 0);
        }
        assert_eq!(times(128, 128), 64);
    }

    #[test]
    fn inverted_and_faded() {
        let mut m = [0xff00_0000u32, 0, 0x8012_3456];
        unsafe { invert(m.as_mut_ptr() as *mut u8, 12, 3, 1) };
        assert_eq!(m, [0, 0xffff_ffff, 0x7f7f_7f7f]);
        unsafe { fade(m.as_mut_ptr() as *mut u8, 12, 3, 1, 0.5) };
        assert_eq!(m, [0, 0x8080_8080, 0x4040_4040]);
    }
}
