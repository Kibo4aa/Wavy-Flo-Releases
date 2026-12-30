//! Colour passes over whole pictures on the processor: a layer's Fill and
//! Gradient surface effects (surface_effects.cpp's fillPass and gradientPass)
//! and the Main's Exposure (engine.cpp's gradeCPU), each pixel worked out
//! term for term in the C++'s order of operations (`--precision-self-test`
//! holds them to the C++ they replaced, kept in src/rust_reference_grade.inl).
//! The C++ reads the settings, chooses between the card and the processor,
//! and keeps the pictures; the processor's pixels are worked out here, on the
//! host's workers.

use crate::pool::{share, Out};
use crate::tracker::Parallel;

extern "C" {
    // The C runtime's, as std::hypot calls it in the C++.
    #[cfg_attr(not(windows), link_name = "hypot")]
    fn _hypot(x: f64, y: f64) -> f64;
}

/// `std::clamp` as MSVC has it: the upper bound looked at first.
#[inline(always)]
fn clamp_f64(v: f64, lo: f64, hi: f64) -> f64 {
    if hi < v {
        hi
    } else if v < lo {
        lo
    } else {
        v
    }
}

// The eight-bit Exposure one colour at a time: the way off x86-64, and what
// the four-at-once way is held to in the tests.
#[cfg_attr(target_arch = "x86_64", allow(dead_code))]
#[inline(always)]
fn clamp_f32(v: f32, lo: f32, hi: f32) -> f32 {
    if hi < v {
        hi
    } else if v < lo {
        lo
    } else {
        v
    }
}

/// The Fill effect (fillPass) over premultiplied RGBA32F `pixels`: every
/// colour the fill's, every alpha times `opacity`.
///
/// # Safety
/// `pixels` holds the picture, rows `stride` floats long.
pub unsafe fn fill(pixels: *mut f32, stride: isize, width: i32, height: i32, rgb: [f32; 3], opacity: f64, rows: Parallel) {
    let px = Out(pixels);
    share(rows, height, &|begin, end| {
        for y in begin..end {
            // SAFETY: row y, this worker's, whole pixels of four floats.
            let row = unsafe { std::slice::from_raw_parts_mut(px.at().offset(y as isize * stride) as *mut [f32; 4], width as usize) };
            for p in row.iter_mut() {
                p[0] = rgb[0];
                p[1] = rgb[1];
                p[2] = rgb[2];
                p[3] = (p[3] as f64 * opacity) as f32;
            }
        }
    });
}

/// What the Gradient effect needs, the same for every pixel (gradientPass
/// reads it once).
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct Gradient {
    pub center_x: f64,
    pub center_y: f64,
    /// The direction's cosine and sine, and the span along it.
    pub dx: f64,
    pub dy: f64,
    pub span: f64,
    pub radius: f64,
    pub amount: f64,
    /// The colours at the start and at the end.
    pub start: [f64; 3],
    pub end: [f64; 3],
    pub radial: i32,
}

const _: () = assert!(std::mem::size_of::<Gradient>() == 112 && std::mem::offset_of!(Gradient, radial) == 104);

/// The Gradient effect (gradientPass's processor way) over RGBA32F `pixels`:
/// each colour moved `amount` of the way to the gradient's there.
///
/// # Safety
/// `pixels` holds the picture.
pub unsafe fn gradient(pixels: *mut f32, stride: isize, width: i32, height: i32, g: &Gradient, rows: Parallel) {
    let px = Out(pixels);
    let g = *g;
    // What a column gives: its distance across from the centre, and along the
    // direction (the same products the C++ made for each pixel).
    let across: Vec<(f64, f64)> = (0..width)
        .map(|x| {
            let vx = x as f64 + 0.5 - g.center_x;
            (vx, vx * g.dx)
        })
        .collect();
    let across = &across;
    share(rows, height, &|begin, end| {
        for y in begin..end {
            let vy = y as f64 + 0.5 - g.center_y;
            let down = vy * g.dy;
            // SAFETY: row y, this worker's.
            unsafe {
                let p = px.at().offset(y as isize * stride);
                for (x, &(vx, along)) in across.iter().enumerate() {
                    let t = if g.radial != 0 { _hypot(vx, vy) / g.radius } else { 0.5 + (along + down) / g.span };
                    let t = clamp_f64(t, 0.0, 1.0);
                    let rgb = [
                        g.start[0] * (1.0 - t) + g.end[0] * t,
                        g.start[1] * (1.0 - t) + g.end[1] * t,
                        g.start[2] * (1.0 - t) + g.end[2] * t,
                    ];
                    for c in 0..3 {
                        let q = p.add(x * 4 + c);
                        *q = (*q as f64 * (1.0 - g.amount) + rgb[c] * g.amount) as f32;
                    }
                }
            }
        }
    });
}

/// Exposure on straight RGBA32F `pixels` (gradeCPU past eight bits): each
/// colour times `gain`.
///
/// # Safety
/// `pixels` holds the picture.
pub unsafe fn expose_floats(pixels: *mut f32, stride: isize, width: i32, height: i32, gain: f32, rows: Parallel) {
    let px = Out(pixels);
    share(rows, height, &|begin, end| {
        for y in begin..end {
            // SAFETY: row y, this worker's.
            unsafe {
                let p = px.at().offset(y as isize * stride);
                for x in 0..width as usize {
                    for c in 0..3 {
                        *p.add(x * 4 + c) *= gain;
                    }
                }
            }
        }
    });
}

/// Exposure on 32-bit `pixels` (gradeCPU in eight bits): each of the first
/// three bytes of a pixel times `gain`, held to 0..255 and rounded.
///
/// # Safety
/// `pixels` holds the picture, rows `stride` bytes long.
pub unsafe fn expose_bytes(pixels: *mut u8, stride: isize, width: i32, height: i32, gain: f32, rows: Parallel) {
    let px = Out(pixels);
    share(rows, height, &|begin, end| {
        for y in begin..end {
            // SAFETY: row y, this worker's, whole pixels of four bytes.
            let row = unsafe { std::slice::from_raw_parts_mut(px.at().offset(y as isize * stride) as *mut [u8; 4], width as usize) };
            #[cfg(target_arch = "x86_64")]
            // SAFETY: SSE2 is part of every x86-64 processor.
            unsafe {
                expose_row_sse2(row, gain)
            };
            #[cfg(not(target_arch = "x86_64"))]
            for p in row.iter_mut() {
                for q in &mut p[..3] {
                    // MSVC turns the float into an int with cvttss2si and keeps
                    // its lowest byte: a value that is no number is nought.
                    *q = cut(clamp_f32(*q as f32 * gain, 0.0, 255.0) + 0.5f32) as u8;
                }
            }
        }
    });
}

/// A row of the eight-bit Exposure, a pixel's four bytes at once: lane for
/// lane the C++'s steps on each of its three colours -- the byte times the
/// gain, held to 0..255 (`std::clamp`: the upper bound first, a value that is
/// no number let through, as minps and maxps do with these operands), a half
/// added, cut toward nought as cvttss2si cuts (cvttps2dq is the same per
/// lane) and its lowest byte kept, which the two packs keep too, nought for
/// a value that is no number. The alpha is worked out with them and put back.
///
/// # Safety
/// Needs SSE2 (every x86-64 processor).
#[cfg(target_arch = "x86_64")]
#[inline(always)]
unsafe fn expose_row_sse2(row: &mut [[u8; 4]], gain: f32) {
    use std::arch::x86_64::*;
    let gains = _mm_set1_ps(gain);
    let top = _mm_set1_ps(255.0);
    let bottom = _mm_setzero_ps();
    let half = _mm_set1_ps(0.5);
    let zero = _mm_setzero_si128();
    for p in row.iter_mut() {
        let bytes = u32::from_le_bytes(*p);
        let wide = _mm_unpacklo_epi16(_mm_unpacklo_epi8(_mm_cvtsi32_si128(bytes as i32), zero), zero);
        let product = _mm_mul_ps(_mm_cvtepi32_ps(wide), gains);
        // (255 < v) ? 255 : v, then (0 > v) ? 0 : v.
        let held = _mm_max_ps(bottom, _mm_min_ps(top, product));
        let cut = _mm_cvttps_epi32(_mm_add_ps(held, half));
        let packed = _mm_packus_epi16(_mm_packs_epi32(cut, zero), zero);
        let out = _mm_cvtsi128_si32(packed) as u32;
        *p = ((out & 0x00FF_FFFF) | (bytes & 0xFF00_0000)).to_le_bytes();
    }
}

/// A float cut toward nought into an int as the processor's cvttss2si does
/// (MSVC's conversion): the lowest int for what is no number or past the
/// range -- the instruction itself.
#[cfg_attr(target_arch = "x86_64", allow(dead_code))]
#[inline(always)]
fn cut(v: f32) -> i32 {
    #[cfg(target_arch = "x86_64")]
    {
        // SAFETY: SSE is part of every x86-64 processor.
        unsafe { std::arch::x86_64::_mm_cvttss_si32(std::arch::x86_64::_mm_set_ss(v)) }
    }
    #[cfg(not(target_arch = "x86_64"))]
    {
        if v.is_nan() || v >= 2147483648.0 || v < -2147483648.0 {
            i32::MIN
        } else {
            v as i32
        }
    }
}

pub mod ffi {
    use super::*;
    use crate::tracker::RowsFn;
    use std::ffi::c_void;

    type Run = unsafe extern "C" fn(*mut c_void, i32, RowsFn, *mut c_void);

    /// `rgb`: the fill's colour, three floats.
    #[no_mangle]
    pub unsafe extern "C" fn wavy_fill(pixels: *mut f32, stride: i64, width: i32, height: i32, rgb: *const f32, opacity: f64, rows: Run, host: *mut c_void) {
        let c = std::slice::from_raw_parts(rgb, 3);
        fill(pixels, stride as isize, width, height, [c[0], c[1], c[2]], opacity, Parallel { run: rows, host });
    }

    #[no_mangle]
    pub unsafe extern "C" fn wavy_gradient(pixels: *mut f32, stride: i64, width: i32, height: i32, g: *const Gradient, rows: Run, host: *mut c_void) {
        if let Some(g) = g.as_ref() {
            gradient(pixels, stride as isize, width, height, g, Parallel { run: rows, host });
        }
    }

    #[no_mangle]
    pub unsafe extern "C" fn wavy_expose_floats(pixels: *mut f32, stride: i64, width: i32, height: i32, gain: f32, rows: Run, host: *mut c_void) {
        expose_floats(pixels, stride as isize, width, height, gain, Parallel { run: rows, host });
    }

    #[no_mangle]
    pub unsafe extern "C" fn wavy_expose_bytes(pixels: *mut u8, stride: i64, width: i32, height: i32, gain: f32, rows: Run, host: *mut c_void) {
        expose_bytes(pixels, stride as isize, width, height, gain, Parallel { run: rows, host });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pool::inline;

    fn here() -> Parallel {
        Parallel { run: inline, host: std::ptr::null_mut() }
    }

    #[test]
    fn exposure_in_bytes_rounds_and_holds() {
        let mut px = [10u8, 200, 255, 77, 0, 1, 2, 3];
        unsafe { expose_bytes(px.as_mut_ptr(), 8, 2, 1, 2.0, here()) };
        assert_eq!(px, [20, 255, 255, 77, 0, 2, 4, 3]);
        let mut odd = [10u8, 20, 30, 40];
        unsafe { expose_bytes(odd.as_mut_ptr(), 4, 1, 1, f32::NAN, here()) };
        assert_eq!(odd, [0, 0, 0, 40]);
    }

    /// The four-at-once way against the C++'s steps one colour at a time, for
    /// every byte and gains of every kind.
    #[cfg(target_arch = "x86_64")]
    #[test]
    fn exposure_four_at_once_is_one_at_a_time() {
        let gains = [0.0f32, 0.5, 1.0, 1.7, 2.0, 255.0, -1.0, 1e-30, f32::INFINITY, f32::NEG_INFINITY, f32::NAN, 0.003_921_569, 3.999];
        for &gain in &gains {
            let mut row: Vec<[u8; 4]> = (0..=255u8).map(|b| [b, b.wrapping_mul(7), b.wrapping_add(91), 255 - b]).collect();
            let want: Vec<[u8; 4]> = row
                .iter()
                .map(|p| {
                    let mut q = *p;
                    for c in q.iter_mut().take(3) {
                        *c = cut(clamp_f32(*c as f32 * gain, 0.0, 255.0) + 0.5f32) as u8;
                    }
                    q
                })
                .collect();
            unsafe { expose_row_sse2(&mut row, gain) };
            assert_eq!(row, want, "gain {gain}");
        }
    }

    #[test]
    fn gradient_runs_from_start_to_end() {
        let mut px = vec![0f32; 4 * 4];
        let g = Gradient { center_x: 2.0, center_y: 0.5, dx: 1.0, dy: 0.0, span: 4.0, radius: 2.0, amount: 1.0, start: [0.0; 3], end: [1.0; 3], radial: 0 };
        unsafe { gradient(px.as_mut_ptr(), 16, 4, 1, &g, here()) };
        assert!(px[0] < px[4] && px[4] < px[8] && px[8] < px[12]);
    }
}
