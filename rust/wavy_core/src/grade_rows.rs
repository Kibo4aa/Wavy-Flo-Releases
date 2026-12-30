//! A run of colour grades over eight-bit premultiplied pixels
//! (effect_packs.cpp's gradeLeadingEightBit), its rows term for term: each
//! row widened into straight floats in a buffer of the worker's own (colour
//! over alpha by a table of 1/alpha, clear pixels nought), every grade's
//! span over it in turn, and narrowed straight back -- alpha left as it came,
//! each colour times it, held to 0..255 and rounded. The grades are the
//! packs' own spans (sdk/wavy_effect.h), called through the C interface; the
//! C++ prepares and releases them. `--precision-self-test` holds this to the
//! C++ it replaced (src/rust_reference_grade_rows.inl).

use crate::pool::{share, Out};
use crate::tracker::Parallel;
use std::ffi::c_void;

/// A grade's span and what its prepare made (WavyGradeSpan).
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct GradeSpan {
    pub span: Option<unsafe extern "C" fn(rgba: *mut f32, pixels: i32, prepared: *const c_void)>,
    pub state: *const c_void,
}
// SAFETY: a span may run on several threads at once (the SDK says so); its
// state is the grade's, read only.
unsafe impl Sync for GradeSpan {}

/// 1 / alpha for every alpha, as the C++'s table: `1.f / float(a)`, nought
/// for nought.
const INVERSE: [f32; 256] = {
    let mut t = [0f32; 256];
    let mut a = 1;
    while a < 256 {
        t[a] = 1.0 / a as f32;
        a += 1;
    }
    t
};

/// `int(x)` as MSVC makes it.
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

/// `std::clamp(v, 0, 255)` as MSVC has it: a value that is no number stays.
#[inline(always)]
fn clamp255(v: f32) -> f32 {
    if 255.0 < v {
        255.0
    } else if v < 0.0 {
        0.0
    } else {
        v
    }
}

/// The run of grades over the picture's rows: ARGB32 premultiplied (`argb`,
/// little-endian: blue, green, red, alpha) or RGBA8888 premultiplied.
///
/// # Safety
/// `pixels` holds `height` rows of `stride` bytes, `width` pixels each, no
/// one else's; every span is callable with its state.
pub unsafe fn eight_bit(pixels: *mut u8, stride: isize, width: i32, height: i32, argb: bool, chain: &[GradeSpan], rows: Parallel) {
    if width <= 0 || height <= 0 {
        return;
    }
    let (ri, gi, bi, ai) = if argb { (2usize, 1usize, 0usize, 3usize) } else { (0, 1, 2, 3) };
    let w = width as usize;
    let base = Out(pixels);
    share(rows, height, &|begin, end| {
        let mut row = vec![0f32; w * 4];
        for y in begin..end {
            // SAFETY: row y, this worker's.
            let line = unsafe { std::slice::from_raw_parts_mut(base.at().offset(y as isize * stride), w * 4) };
            let mut any = false;
            for (c, p) in line.chunks_exact(4).zip(row.chunks_exact_mut(4)) {
                let a = usize::from(c[ai]);
                if a == 0 {
                    p.copy_from_slice(&[0.0; 4]);
                    continue;
                }
                any = true;
                let s = INVERSE[a];
                p[0] = f32::from(c[ri]) * s;
                p[1] = f32::from(c[gi]) * s;
                p[2] = f32::from(c[bi]) * s;
                p[3] = a as f32 * (1.0f32 / 255.0f32);
            }
            if !any {
                continue;
            }
            for link in chain {
                if let Some(span) = link.span {
                    // SAFETY: the grade's span over this worker's row.
                    unsafe { span(row.as_mut_ptr(), width, link.state) };
                }
            }
            for (c, p) in line.chunks_exact_mut(4).zip(row.chunks_exact(4)) {
                let a = c[ai];
                if a == 0 {
                    continue;
                }
                // Grades leave alpha alone, so the byte that came in goes back
                // out, and colour is clamped after the alpha as the float
                // conversion does.
                let alpha = f32::from(a);
                c[ri] = cut(clamp255(p[0] * alpha) + 0.5) as u8;
                c[gi] = cut(clamp255(p[1] * alpha) + 0.5) as u8;
                c[bi] = cut(clamp255(p[2] * alpha) + 0.5) as u8;
            }
        }
    });
}

pub mod ffi {
    use super::*;
    use crate::tracker::ParallelFor;

    /// gradeLeadingEightBit's rows: `argb` 1 for ARGB32, 0 for RGBA8888,
    /// premultiplied.
    ///
    /// # Safety
    /// The picture holds what it says; `chain` holds `count` spans.
    #[no_mangle]
    pub unsafe extern "C" fn wavy_grade_rows_eight_bit(
        pixels: *mut u8, stride: i64, width: i32, height: i32, argb: i32, chain: *const GradeSpan, count: usize, rows: Option<ParallelFor>,
        host: *mut c_void,
    ) {
        let Some(rows) = rows else { return };
        if pixels.is_null() {
            return;
        }
        let chain = if chain.is_null() || count == 0 { &[][..] } else { std::slice::from_raw_parts(chain, count) };
        eight_bit(pixels, stride as isize, width, height, argb != 0, chain, Parallel { run: rows, host });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pool::inline;

    unsafe extern "C" fn halve(rgba: *mut f32, pixels: i32, _: *const c_void) {
        for v in std::slice::from_raw_parts_mut(rgba, pixels as usize * 4).chunks_exact_mut(4) {
            v[0] *= 0.5;
            v[1] *= 0.5;
            v[2] *= 0.5;
        }
    }

    #[test]
    fn a_grade_over_bytes_and_back() {
        // RGBA8888: 200,100,50 at alpha 255; a clear pixel; half alpha.
        let mut px = [200u8, 100, 50, 255, 0, 0, 0, 0, 100, 50, 26, 128];
        let chain = [GradeSpan { span: Some(halve), state: std::ptr::null() }];
        unsafe { eight_bit(px.as_mut_ptr(), 12, 3, 1, false, &chain, Parallel { run: inline, host: std::ptr::null_mut() }) };
        assert_eq!(&px[..8], &[100, 50, 25, 255, 0, 0, 0, 0]);
        assert_eq!(px[11], 128);
        assert_eq!(px[8], 50);
    }
}
