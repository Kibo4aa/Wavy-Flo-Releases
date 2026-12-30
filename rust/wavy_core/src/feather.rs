//! Mask feathering: engine.cpp's fastMaskBlurFeather, term for term -- the
//! masks' alpha, eight bits, blurred by boxes three times over (once while a
//! mask is being dragged), each box a running sum along the rows and then down
//! the columns, divided in 24-bit fixed point; a picture that is all inside or
//! all outside is filled at once.

use crate::pool::{share, In, Out};
use crate::tracker::Parallel;
use wavy_lanes::{_mm_cvttsd_si32, _mm_set_sd};

/// Columns a slice of the pass down the columns.
const SLICE: usize = 64;

/// `int(x)` as MSVC makes it: cut towards zero, the lowest int for anything
/// out of range or no number.
fn cut(x: f64) -> i32 {
    // SAFETY: SSE2 is every x86-64 processor's.
    unsafe { _mm_cvttsd_si32(_mm_set_sd(x)) }
}

/// A gray pixel of `a`, ARGB32 premultiplied.
fn gray(a: i32) -> u32 {
    let a = a as u32;
    (a << 24) | (a << 16) | (a << 8) | a
}

/// a / window, the window's inverse in 24-bit fixed point, rounded.
#[inline(always)]
fn divided(sum: i32, inverse: u32) -> u8 {
    (((sum as u64).wrapping_mul(u64::from(inverse))).wrapping_add(1 << 23) >> 24) as u8
}

/// The feathered matte of `src`'s alpha (32-bit pixels, rows of `src_stride`
/// bytes) into `out` (ARGB32 premultiplied gray, rows of `out_stride` bytes).
///
/// # Safety
/// Both pictures are `width` by `height` 32-bit pixels at their strides.
#[allow(clippy::too_many_arguments)]
pub unsafe fn mask_feather(
    src: *const u8, src_stride: isize, width: i32, height: i32, feather: f64, inverted: bool, scrubbing: bool, out: *mut u8,
    out_stride: isize, rows: Parallel,
) {
    let (w, h) = (width.max(0) as usize, height.max(0) as usize);
    if w == 0 || h == 0 {
        return;
    }
    let (source, target) = (In(src), Out(out));
    let alpha = |x: usize, y: usize| -> i32 {
        // SAFETY: a pixel of the picture.
        let pixel = unsafe { (source.at().offset(src_stride * y as isize) as *const u32).add(x).read_unaligned() };
        (pixel >> 24) as i32
    };
    let put = |x: usize, y: usize, a: i32| {
        // SAFETY: a pixel of the matte, this worker's row.
        unsafe { (target.at().offset(out_stride * y as isize) as *mut u32).add(x).write_unaligned(gray(a)) };
    };
    if feather <= 0.25 {
        share(rows, height, &|begin, end| {
            for y in begin as usize..end as usize {
                for x in 0..w {
                    let a = alpha(x, y);
                    put(x, y, if inverted { 255 - a } else { a });
                }
            }
        });
        return;
    }
    let mut buf_a = vec![0u8; w * h];
    let mut buf_b = vec![0u8; w * h];
    let (inside, outside) = (std::sync::atomic::AtomicBool::new(false), std::sync::atomic::AtomicBool::new(false));
    {
        let a_out = Out(buf_a.as_mut_ptr());
        share(rows, height, &|begin, end| {
            let (mut found_in, mut found_out) = (false, false);
            for y in begin as usize..end as usize {
                for x in 0..w {
                    let a = alpha(x, y);
                    // SAFETY: this worker's row.
                    unsafe { *a_out.at().add(y * w + x) = a as u8 };
                    if a >= 128 {
                        found_in = true;
                    } else {
                        found_out = true;
                    }
                }
            }
            if found_in {
                inside.store(true, std::sync::atomic::Ordering::Relaxed);
            }
            if found_out {
                outside.store(true, std::sync::atomic::Ordering::Relaxed);
            }
        });
    }
    let fill = |all: u32| {
        share(rows, height, &|begin, end| {
            for y in begin as usize..end as usize {
                for x in 0..w {
                    // SAFETY: a pixel of the matte, this worker's row.
                    unsafe { (target.at().offset(out_stride * y as isize) as *mut u32).add(x).write_unaligned(all) };
                }
            }
        });
    };
    // Qt::white and Qt::transparent, as QImage::fill writes them.
    if !inside.into_inner() {
        fill(if inverted { 0xFFFF_FFFF } else { 0 });
        return;
    }
    if !outside.into_inner() {
        fill(if inverted { 0 } else { 0xFFFF_FFFF });
        return;
    }
    let passes = if scrubbing { 1 } else { 3 };
    let radius = if scrubbing { cut(feather * 0.75 + 0.5).max(1) } else { cut(feather * 0.45 + 0.5).max(1) };
    let r = radius as usize;
    let window = radius.wrapping_mul(2).wrapping_add(1);
    let inverse = ((1u64 << 24) / (window as i64 as u64)) as u32;
    let (wi, hi) = (width, height);
    for _ in 0..passes {
        // Along the rows: bufA into bufB.
        {
            let (input, output) = (In(buf_a.as_ptr()), Out(buf_b.as_mut_ptr()));
            share(rows, height, &|begin, end| {
                for y in begin as usize..end as usize {
                    // SAFETY: this worker's rows of the two buffers.
                    unsafe {
                        let src_row = input.at().add(y * w);
                        let dst_row = output.at().add(y * w);
                        let at = |x: i32| i32::from(*src_row.add(x as usize));
                        let mut sum = at(0).wrapping_mul(radius.wrapping_add(1));
                        for x in 1..=radius {
                            sum = sum.wrapping_add(at(x.min(wi - 1)));
                        }
                        for x in 0..wi {
                            *dst_row.add(x as usize) = divided(sum, inverse);
                            let enter = (wi - 1).min(x.wrapping_add(radius).wrapping_add(1));
                            let leave = 0.max(x.wrapping_sub(radius));
                            sum = sum.wrapping_add(at(enter).wrapping_sub(at(leave)));
                        }
                    }
                }
            });
        }
        // Down the columns, a slice of 64 at a time: bufB into bufA.
        {
            let (input, output) = (In(buf_b.as_ptr()), Out(buf_a.as_mut_ptr()));
            let slices = w.div_ceil(SLICE) as i32;
            share(rows, slices, &|first, last| {
                let mut column_sum = [0i32; SLICE];
                for s in first as usize..last as usize {
                    let x0 = s * SLICE;
                    let count = SLICE.min(w - x0);
                    // SAFETY: rows of the whole buffer read, this slice's columns written.
                    unsafe {
                        let row = |y: i32| input.at().add(y as usize * w + x0);
                        for (x, c) in column_sum.iter_mut().enumerate().take(count) {
                            *c = i32::from(*row(0).add(x)).wrapping_mul(radius.wrapping_add(1));
                        }
                        for y in 1..=radius {
                            let from = row(y.min(hi - 1));
                            for (x, c) in column_sum.iter_mut().enumerate().take(count) {
                                *c = c.wrapping_add(i32::from(*from.add(x)));
                            }
                        }
                        for y in 0..hi {
                            let dst_row = output.at().add(y as usize * w + x0);
                            for (x, c) in column_sum.iter().enumerate().take(count) {
                                *dst_row.add(x) = divided(*c, inverse);
                            }
                            let enter = row((hi - 1).min(y.wrapping_add(radius).wrapping_add(1)));
                            let leave = row(0.max(y.wrapping_sub(radius)));
                            for (x, c) in column_sum.iter_mut().enumerate().take(count) {
                                *c = c.wrapping_add(i32::from(*enter.add(x)) - i32::from(*leave.add(x)));
                            }
                        }
                    }
                }
            });
        }
    }
    let _ = r;
    let matte = In(buf_a.as_ptr());
    share(rows, height, &|begin, end| {
        for y in begin as usize..end as usize {
            for x in 0..w {
                // SAFETY: a pixel of the blurred alpha.
                let a = i32::from(unsafe { *matte.at().add(y * w + x) });
                put(x, y, if inverted { 255 - a } else { a });
            }
        }
    });
    drop(buf_b);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pool::inline;

    #[test]
    fn a_hard_edge_softens_symmetrically() {
        let (w, h) = (40usize, 3usize);
        let mut src = vec![0u32; w * h];
        for y in 0..h {
            for x in 0..w / 2 {
                src[y * w + x] = 0xFF00_0000;
            }
        }
        let mut out = vec![0u32; w * h];
        let p = Parallel { run: inline, host: std::ptr::null_mut() };
        unsafe {
            mask_feather(src.as_ptr() as *const u8, (w * 4) as isize, w as i32, h as i32, 8.0, false, false, out.as_mut_ptr() as *mut u8, (w * 4) as isize, p)
        };
        let a = |x: usize| out[w + x] >> 24;
        assert_eq!(a(0), 255);
        assert_eq!(a(w - 1), 0);
        assert!(a(w / 2 - 1) > 128 && a(w / 2) < 128);
        assert_eq!(a(w / 2 - 1) + a(w / 2), 255);
    }
}
