//! The machine: shader_cpu.cpp's `Machine`, `machineFor`, `run` and
//! `evaluate`, term for term. Every instruction works on B lanes at once;
//! only stores into variables heed the mask. The four-lane forms of the
//! functions a shader spends its time in are the C++'s Cephes forms, the same
//! SSE instructions in the same order; past their ranges a lane is the C
//! library's, as there.

use super::ops::*;
use super::{Program, B, NT};
use crate::tracker::Parallel;
use wavy_lanes::squares::{runs, Runs, Squares};
use wavy_lanes::*;
use std::cell::{Cell, RefCell};
use std::ffi::c_void;
use std::sync::atomic::{AtomicU64, Ordering};

type Mask = u64;

/// A loop that never ends would hang the card; here it is cut off.
pub(super) const MOST_TURNS: i32 = 1 << 18;

/// What a program reads besides its pixels: the host's uniforms, laid out as
/// cpu_shader::Inputs.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct Inputs {
    /// uniform float values[256]; missing entries read 0.
    pub values: *const f32,
    pub value_count: i32,
    pub seconds: f32,
    pub frame: f32,
    pub scale: f32,
    pub box_: [f32; 4],
    pub depth: i32,
    pub pass: i32,
    pub passes: i32,
    pub raster_width: i32,
    pub raster_height: i32,
}

/// The pictures of one run: RGBA32F, four floats a pixel, strides in floats.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct Pictures {
    pub source: *const f32,
    pub source_stride: i64,
    pub width: i32,
    pub height: i32,
    pub original: *const f32,
    pub original_stride: i64,
    pub original_width: i32,
    pub original_height: i32,
    pub target: *mut f32,
    pub target_stride: i64,
}

#[derive(Clone, Copy)]
pub(super) struct Picture {
    pub pixels: *const f32,
    pub stride: isize,
    pub width: i32,
    pub height: i32,
    pub origin_x: i32,
    pub origin_y: i32,
    pub raster_width: i32,
    pub raster_height: i32,
}

impl Default for Picture {
    fn default() -> Self {
        Picture { pixels: std::ptr::null(), stride: 0, width: 0, height: 0, origin_x: 0, origin_y: 0, raster_width: 0, raster_height: 0 }
    }
}

#[inline(always)]
fn reg(base: *mut f32, r: i32) -> *mut f32 {
    // SAFETY (callers'): `r` is one of the program's registers (checked once
    // when it was compiled) and `base` the start of a file of them all.
    unsafe { base.add(r as usize * B) }
}

/// The lanes whose number is not zero, as a mask.
#[inline(always)]
unsafe fn bits_of(c: *const i32) -> Mask {
    let zero = _mm_setzero_si128();
    let mut m: Mask = 0;
    for g in 0..B / 4 {
        let v = _mm_loadu_si128(c.add(g * 4) as *const __m128i);
        let zeros = _mm_movemask_ps(_mm_castsi128_ps(_mm_cmpeq_epi32(v, zero)));
        m |= (((!zeros) & 15) as Mask) << (g * 4);
    }
    m
}

/// Four lanes at a time, with the same results bit for bit as the one-lane
/// functions: NaN, signed zeros and the ends of the integer range included.
pub(super) mod sse {
    use super::super::ops::crt;
    use wavy_lanes::*;

    #[inline(always)]
    pub unsafe fn pick(m: __m128i, a: __m128i, b: __m128i) -> __m128i {
        _mm_or_si128(_mm_and_si128(m, a), _mm_andnot_si128(m, b))
    }
    /// std::min and std::max of int32: (b < a) ? b : a, and (a < b) ? b : a.
    #[inline(always)]
    pub unsafe fn imin(a: __m128i, b: __m128i) -> __m128i {
        pick(_mm_cmpgt_epi32(a, b), b, a)
    }
    #[inline(always)]
    pub unsafe fn imax(a: __m128i, b: __m128i) -> __m128i {
        pick(_mm_cmpgt_epi32(b, a), b, a)
    }
    /// float_to_int: cut towards zero, held to the range, NaN 0.
    #[inline(always)]
    pub unsafe fn to_int(x: __m128) -> __m128i {
        let mut t = _mm_cvttps_epi32(x); // INT_MIN for NaN and anything out of range
        t = _mm_add_epi32(t, _mm_castps_si128(_mm_cmpge_ps(x, _mm_set1_ps(2_147_483_648.0)))); // INT_MIN - 1: INT_MAX
        _mm_andnot_si128(_mm_castps_si128(_mm_cmpunord_ps(x, x)), t)
    }
    /// std::floor: whole numbers from 2^23 up, the infinities and NaN as they
    /// are; below that cut towards zero and one down where that went up.
    #[inline(always)]
    pub unsafe fn floor(x: __m128) -> __m128 {
        let sign = _mm_set1_ps(-0.0);
        let keep = _mm_cmpnlt_ps(_mm_andnot_ps(sign, x), _mm_set1_ps(8_388_608.0));
        let mut t = _mm_cvtepi32_ps(_mm_cvttps_epi32(x));
        t = _mm_sub_ps(t, _mm_and_ps(_mm_cmpgt_ps(t, x), _mm_set1_ps(1.0)));
        t = _mm_or_ps(t, _mm_and_ps(x, sign));
        _mm_or_ps(_mm_and_ps(keep, x), _mm_andnot_ps(keep, t))
    }
    #[inline(always)]
    unsafe fn polynomial(x: __m128, c: &[f32]) -> __m128 {
        let mut y = _mm_set1_ps(c[0]);
        for &k in &c[1..] {
            y = _mm_add_ps(_mm_mul_ps(y, x), _mm_set1_ps(k));
        }
        y
    }
    /// The lanes of `fast` worked out here; the rest by the library.
    #[inline(always)]
    unsafe fn mend(fast: __m128, bad: __m128, x: __m128, scalar: unsafe extern "C" fn(f32) -> f32) -> __m128 {
        let lanes = _mm_movemask_ps(bad);
        if lanes == 0 {
            return fast;
        }
        mend_cold(fast, lanes, x, scalar)
    }
    #[cold]
    #[inline(never)]
    unsafe fn mend_cold(fast: __m128, lanes: i32, x: __m128, scalar: unsafe extern "C" fn(f32) -> f32) -> __m128 {
        let mut out = [0f32; 4];
        let mut input = [0f32; 4];
        _mm_storeu_ps(out.as_mut_ptr(), fast);
        _mm_storeu_ps(input.as_mut_ptr(), x);
        for k in 0..4 {
            if (lanes >> k) & 1 != 0 {
                out[k] = scalar(input[k]);
            }
        }
        _mm_loadu_ps(out.as_ptr())
    }
    /// e^x for x where the result is a normal float.
    #[inline(always)]
    unsafe fn exp_fast(x: __m128) -> __m128 {
        let n = floor(_mm_add_ps(_mm_mul_ps(x, _mm_set1_ps(1.442_695_040_888_963_41)), _mm_set1_ps(0.5)));
        let mut r = _mm_sub_ps(x, _mm_mul_ps(n, _mm_set1_ps(0.693_359_375)));
        r = _mm_sub_ps(r, _mm_mul_ps(n, _mm_set1_ps(-2.121_944_40e-4)));
        let r2 = _mm_mul_ps(r, r);
        let mut y = polynomial(r, &[1.987_569_150_0e-4, 1.398_199_950_7e-3, 8.333_451_907_3e-3, 4.166_579_589_4e-2, 1.666_666_545_9e-1, 5.000_000_120_1e-1]);
        y = _mm_add_ps(_mm_add_ps(_mm_mul_ps(y, r2), r), _mm_set1_ps(1.0));
        let scale = _mm_slli_epi32::<23>(_mm_add_epi32(_mm_cvttps_epi32(n), _mm_set1_epi32(127)));
        _mm_mul_ps(y, _mm_castsi128_ps(scale))
    }
    #[inline(always)]
    unsafe fn exp_ends(x: __m128, fast: __m128) -> __m128 {
        let none = _mm_cmplt_ps(x, _mm_set1_ps(-105.0));
        let all = _mm_cmpgt_ps(x, _mm_set1_ps(89.0));
        _mm_or_ps(_mm_andnot_ps(_mm_or_ps(none, all), fast), _mm_and_ps(all, _mm_set1_ps(f32::INFINITY)))
    }
    #[inline(always)]
    unsafe fn exp_bad(x: __m128, ok: __m128) -> __m128 {
        let ends = _mm_or_ps(_mm_cmplt_ps(x, _mm_set1_ps(-105.0)), _mm_cmpgt_ps(x, _mm_set1_ps(89.0)));
        _mm_andnot_ps(_mm_or_ps(ok, ends), _mm_castsi128_ps(_mm_set1_epi32(-1)))
    }
    #[inline(always)]
    pub unsafe fn exp(x: __m128) -> __m128 {
        let ok = _mm_and_ps(_mm_cmpge_ps(x, _mm_set1_ps(-87.33)), _mm_cmple_ps(x, _mm_set1_ps(88.37)));
        let fast = exp_ends(x, exp_fast(_mm_and_ps(ok, x)));
        mend(fast, exp_bad(x, ok), x, crt::expf)
    }
    /// ln x for x a normal positive float.
    #[inline(always)]
    unsafe fn log_fast(x: __m128) -> __m128 {
        let bits = _mm_castps_si128(x);
        let mut e = _mm_cvtepi32_ps(_mm_sub_epi32(_mm_srli_epi32::<23>(bits), _mm_set1_epi32(126)));
        // The mantissa in [0.5, 1), then in [sqrt(1/2), sqrt(2)) less one.
        let mut m = _mm_castsi128_ps(_mm_or_si128(_mm_and_si128(bits, _mm_set1_epi32(0x007F_FFFF)), _mm_set1_epi32(0x3F00_0000)));
        let small = _mm_cmplt_ps(m, _mm_set1_ps(0.707_106_781_186_547_524));
        e = _mm_sub_ps(e, _mm_and_ps(small, _mm_set1_ps(1.0)));
        m = _mm_add_ps(_mm_sub_ps(m, _mm_set1_ps(1.0)), _mm_and_ps(small, m));
        let z = _mm_mul_ps(m, m);
        let mut y = polynomial(
            m,
            &[
                7.037_683_629_2e-2,
                -1.151_461_031_0e-1,
                1.167_699_874_0e-1,
                -1.242_014_084_6e-1,
                1.424_932_278_7e-1,
                -1.666_805_766_5e-1,
                2.000_071_476_5e-1,
                -2.499_999_399_3e-1,
                3.333_333_117_4e-1,
            ],
        );
        y = _mm_mul_ps(_mm_mul_ps(y, m), z);
        y = _mm_add_ps(y, _mm_mul_ps(e, _mm_set1_ps(-2.121_944_40e-4)));
        y = _mm_sub_ps(y, _mm_mul_ps(z, _mm_set1_ps(0.5)));
        _mm_add_ps(_mm_add_ps(m, y), _mm_mul_ps(e, _mm_set1_ps(0.693_359_375)))
    }
    #[inline(always)]
    unsafe fn normal_positive(x: __m128) -> __m128 {
        _mm_and_ps(_mm_cmpge_ps(x, _mm_set1_ps(1.175_494_35e-38)), _mm_cmplt_ps(x, _mm_set1_ps(3.402_823_47e+38)))
    }
    #[inline(always)]
    pub unsafe fn log(x: __m128) -> __m128 {
        let (ok, none) = (normal_positive(x), nought(x));
        let fast = log_fast(_mm_or_ps(_mm_and_ps(ok, x), _mm_andnot_ps(ok, _mm_set1_ps(1.0))));
        let fast = _mm_or_ps(_mm_and_ps(none, _mm_set1_ps(f32::NEG_INFINITY)), _mm_andnot_ps(none, fast));
        mend(fast, _mm_cmpeq_ps(_mm_or_ps(ok, none), _mm_setzero_ps()), x, crt::logf)
    }
    /// Where a number is 0 itself, and not the one below it: most of a picture is often
    /// black, or clear.
    #[inline(always)]
    unsafe fn nought(x: __m128) -> __m128 {
        _mm_castsi128_ps(_mm_cmpeq_epi32(_mm_castps_si128(x), _mm_setzero_si128()))
    }
    /// x^y as e^(y ln x), for x a normal positive float and a result in range, and 0 for
    /// 0 to a power above it; anything else -- x below 0, the infinities, NaN -- the
    /// library's pow.
    #[inline(always)]
    pub unsafe fn pow(x: __m128, y: __m128) -> __m128 {
        let ok0 = normal_positive(x);
        let power = _mm_mul_ps(y, log_fast(_mm_or_ps(_mm_and_ps(ok0, x), _mm_andnot_ps(ok0, _mm_set1_ps(1.0)))));
        let ok = _mm_and_ps(ok0, _mm_and_ps(_mm_cmpge_ps(power, _mm_set1_ps(-87.33)), _mm_cmple_ps(power, _mm_set1_ps(88.37))));
        let mut fast = exp_fast(_mm_and_ps(ok, power));
        // x^1 and x^2 as exactly as the library has them: a gamma of 1 changes nothing.
        let once = _mm_cmpeq_ps(y, _mm_set1_ps(1.0));
        let twice = _mm_cmpeq_ps(y, _mm_set1_ps(2.0));
        fast = _mm_or_ps(_mm_and_ps(once, x), _mm_andnot_ps(once, fast));
        fast = _mm_or_ps(_mm_and_ps(twice, _mm_mul_ps(x, x)), _mm_andnot_ps(twice, fast));
        // Past either end, 0 or the infinity, as for e^x.
        let none = _mm_and_ps(ok0, _mm_cmplt_ps(power, _mm_set1_ps(-105.0)));
        let all = _mm_and_ps(ok0, _mm_cmpgt_ps(power, _mm_set1_ps(89.0)));
        let none = _mm_or_ps(none, _mm_and_ps(nought(x), _mm_cmpgt_ps(y, _mm_setzero_ps())));
        fast = _mm_or_ps(_mm_andnot_ps(_mm_or_ps(none, all), fast), _mm_and_ps(all, _mm_set1_ps(f32::INFINITY)));
        let lanes = _mm_movemask_ps(_mm_cmpeq_ps(_mm_or_ps(ok, _mm_or_ps(none, all)), _mm_setzero_ps()));
        if lanes == 0 {
            return fast;
        }
        pow_cold(fast, lanes, x, y)
    }
    #[cold]
    #[inline(never)]
    unsafe fn pow_cold(fast: __m128, lanes: i32, x: __m128, y: __m128) -> __m128 {
        let (mut out, mut a, mut b) = ([0f32; 4], [0f32; 4], [0f32; 4]);
        _mm_storeu_ps(out.as_mut_ptr(), fast);
        _mm_storeu_ps(a.as_mut_ptr(), x);
        _mm_storeu_ps(b.as_mut_ptr(), y);
        for k in 0..4 {
            if (lanes >> k) & 1 != 0 {
                out[k] = crt::powf(a[k], b[k]);
            }
        }
        _mm_loadu_ps(out.as_ptr())
    }
    /// sin x and cos x for |x| up to 8192: x reduced by quarter turns, in three
    /// parts so the reduction itself loses nothing there.
    #[inline(always)]
    unsafe fn sin_cos(x: __m128, cosine: bool) -> __m128 {
        let sign = _mm_set1_ps(-0.0);
        let mut a = _mm_andnot_ps(sign, x);
        let mut j = _mm_cvttps_epi32(_mm_mul_ps(a, _mm_set1_ps(1.273_239_544_735_16))); // 4 / pi
        j = _mm_and_si128(_mm_add_epi32(j, _mm_set1_epi32(1)), _mm_set1_epi32(!1));
        let n = _mm_cvtepi32_ps(j);
        let flip = if cosine {
            j = _mm_sub_epi32(j, _mm_set1_epi32(2));
            _mm_castsi128_ps(_mm_slli_epi32::<29>(_mm_andnot_si128(j, _mm_set1_epi32(4))))
        } else {
            _mm_xor_ps(_mm_and_ps(x, sign), _mm_castsi128_ps(_mm_slli_epi32::<29>(_mm_and_si128(j, _mm_set1_epi32(4)))))
        };
        let sin_part = _mm_castsi128_ps(_mm_cmpeq_epi32(_mm_and_si128(j, _mm_set1_epi32(2)), _mm_setzero_si128()));
        a = _mm_sub_ps(a, _mm_mul_ps(n, _mm_set1_ps(0.785_156_25)));
        a = _mm_sub_ps(a, _mm_mul_ps(n, _mm_set1_ps(2.418_756_484_985_351_562_5e-4)));
        a = _mm_sub_ps(a, _mm_mul_ps(n, _mm_set1_ps(3.774_894_977_445_941_08e-8)));
        let z = _mm_mul_ps(a, a);
        let mut c = polynomial(z, &[2.443_315_711_809_948e-5, -1.388_731_625_493_765e-3, 4.166_664_568_298_827e-2]);
        c = _mm_add_ps(_mm_sub_ps(_mm_mul_ps(_mm_mul_ps(c, z), z), _mm_mul_ps(z, _mm_set1_ps(0.5))), _mm_set1_ps(1.0));
        let mut s = polynomial(z, &[-1.951_529_589_1e-4, 8.332_160_873_6e-3, -1.666_665_461_1e-1]);
        s = _mm_add_ps(_mm_mul_ps(_mm_mul_ps(s, z), a), a);
        let r = _mm_or_ps(_mm_and_ps(sin_part, s), _mm_andnot_ps(sin_part, c));
        _mm_xor_ps(r, flip)
    }
    #[inline(always)]
    pub unsafe fn sin(x: __m128) -> __m128 {
        let bad = _mm_cmpnle_ps(_mm_andnot_ps(_mm_set1_ps(-0.0), x), _mm_set1_ps(8192.0)); // NaN too
        mend(sin_cos(_mm_andnot_ps(bad, x), false), bad, x, crt::sinf)
    }
    #[inline(always)]
    pub unsafe fn cos(x: __m128) -> __m128 {
        let bad = _mm_cmpnle_ps(_mm_andnot_ps(_mm_set1_ps(-0.0), x), _mm_set1_ps(8192.0));
        mend(sin_cos(_mm_andnot_ps(bad, x), true), bad, x, crt::cosf)
    }
    /// atan x for finite x: by eighths of a turn, then a short polynomial.
    #[inline(always)]
    unsafe fn atan_fast(x: __m128) -> __m128 {
        let sign = _mm_set1_ps(-0.0);
        let mut a = _mm_andnot_ps(sign, x);
        let far = _mm_cmpgt_ps(a, _mm_set1_ps(2.414_213_562_373_095));
        let mid = _mm_andnot_ps(far, _mm_cmpgt_ps(a, _mm_set1_ps(0.414_213_562_373_095_0)));
        let base = _mm_or_ps(_mm_and_ps(far, _mm_set1_ps(1.570_796_326_794_896_6)), _mm_and_ps(mid, _mm_set1_ps(0.785_398_163_397_448_3)));
        let far_x = _mm_div_ps(_mm_set1_ps(-1.0), a);
        let mid_x = _mm_div_ps(_mm_sub_ps(a, _mm_set1_ps(1.0)), _mm_add_ps(a, _mm_set1_ps(1.0)));
        a = _mm_or_ps(_mm_and_ps(far, far_x), _mm_or_ps(_mm_and_ps(mid, mid_x), _mm_andnot_ps(_mm_or_ps(far, mid), a)));
        let z = _mm_mul_ps(a, a);
        let p = polynomial(z, &[8.053_744_495_38e-2, -1.387_768_560_32e-1, 1.997_771_064_78e-1, -3.333_294_915_39e-1]);
        let r = _mm_add_ps(base, _mm_add_ps(_mm_mul_ps(_mm_mul_ps(p, z), a), a));
        _mm_or_ps(r, _mm_and_ps(x, sign))
    }
    #[inline(always)]
    pub unsafe fn atan(x: __m128) -> __m128 {
        let bad = _mm_cmpnlt_ps(_mm_andnot_ps(_mm_set1_ps(-0.0), x), _mm_set1_ps(3.402_823_47e+38)); // inf, NaN
        mend(atan_fast(_mm_andnot_ps(bad, x)), bad, x, crt::atanf)
    }
    /// atan2(y, x) for both finite and neither 0; the rest by the library.
    #[inline(always)]
    pub unsafe fn atan2(y: __m128, x: __m128) -> __m128 {
        let sign = _mm_set1_ps(-0.0);
        let huge = _mm_set1_ps(3.402_823_47e+38);
        let zero = _mm_setzero_ps();
        let ok = _mm_and_ps(
            _mm_and_ps(_mm_cmple_ps(_mm_andnot_ps(sign, x), huge), _mm_cmple_ps(_mm_andnot_ps(sign, y), huge)),
            _mm_and_ps(_mm_cmpneq_ps(x, zero), _mm_cmpneq_ps(y, zero)),
        );
        let sx = _mm_or_ps(_mm_and_ps(ok, x), _mm_andnot_ps(ok, _mm_set1_ps(1.0)));
        let mut r = atan_fast(_mm_div_ps(_mm_and_ps(ok, y), sx));
        // Left of the y axis: half a turn on, towards y's side.
        let turn = _mm_or_ps(_mm_set1_ps(3.141_592_653_589_79), _mm_and_ps(y, sign));
        r = _mm_add_ps(r, _mm_and_ps(_mm_cmplt_ps(x, zero), turn));
        let lanes = _mm_movemask_ps(_mm_cmpeq_ps(ok, zero));
        if lanes == 0 {
            return r;
        }
        atan2_cold(r, lanes, y, x)
    }
    #[cold]
    #[inline(never)]
    unsafe fn atan2_cold(r: __m128, lanes: i32, y: __m128, x: __m128) -> __m128 {
        let (mut out, mut a, mut b) = ([0f32; 4], [0f32; 4], [0f32; 4]);
        _mm_storeu_ps(out.as_mut_ptr(), r);
        _mm_storeu_ps(a.as_mut_ptr(), y);
        _mm_storeu_ps(b.as_mut_ptr(), x);
        for k in 0..4 {
            if (lanes >> k) & 1 != 0 {
                out[k] = crt::atan2f(a[k], b[k]);
            }
        }
        _mm_loadu_ps(out.as_ptr())
    }
    /// asin x for |x| up to 1.
    #[inline(always)]
    pub unsafe fn asin(x: __m128) -> __m128 {
        let sign = _mm_set1_ps(-0.0);
        let a = _mm_andnot_ps(sign, x);
        let bad = _mm_cmpnle_ps(a, _mm_set1_ps(1.0)); // NaN too
        let high = _mm_cmpgt_ps(a, _mm_set1_ps(0.5));
        let z = _mm_or_ps(
            _mm_and_ps(high, _mm_mul_ps(_mm_set1_ps(0.5), _mm_sub_ps(_mm_set1_ps(1.0), a))),
            _mm_andnot_ps(high, _mm_mul_ps(a, a)),
        );
        let v = _mm_or_ps(_mm_and_ps(high, _mm_sqrt_ps(_mm_max_ps(z, _mm_setzero_ps()))), _mm_andnot_ps(high, a));
        let p = polynomial(z, &[4.216_319_904_8e-2, 2.418_131_104_9e-2, 4.547_002_599_8e-2, 7.495_300_268_6e-2, 1.666_675_242_2e-1]);
        let mut r = _mm_add_ps(_mm_mul_ps(_mm_mul_ps(p, z), v), v);
        r = _mm_or_ps(_mm_and_ps(high, _mm_sub_ps(_mm_set1_ps(1.570_796_326_794_896_6), _mm_add_ps(r, r))), _mm_andnot_ps(high, r));
        r = _mm_or_ps(r, _mm_and_ps(x, sign));
        mend(r, bad, x, crt::asinf)
    }
    /// Whether every lane holds the same number: a shift by a constant, mostly.
    #[inline(always)]
    pub unsafe fn uniform(v: *const i32) -> bool {
        let first = _mm_set1_epi32(*v);
        let mut same = _mm_set1_epi32(-1);
        let mut l = 0;
        while l < super::B {
            same = _mm_and_si128(same, _mm_cmpeq_epi32(_mm_loadu_si128(v.add(l) as *const __m128i), first));
            l += 4;
        }
        _mm_movemask_epi8(same) == 0xFFFF
    }
}

/// One of the four-lane functions, for the checks that hold them to the
/// library: 0 exp, 1 log, 2 sin, 3 cos, 4 atan, 5 asin, 6 pow(x, y),
/// 7 atan2(x, y) (x the y coordinate, as atan2 takes them).
pub fn lanes(which: i32, x: [f32; 4], y: [f32; 4]) -> [f32; 4] {
    let mut out = [0f32; 4];
    // SAFETY: SSE2 is every x86-64 processor's; the arrays hold four floats.
    unsafe {
        let a = _mm_loadu_ps(x.as_ptr());
        let b = _mm_loadu_ps(y.as_ptr());
        let r = match which {
            0 => sse::exp(a),
            1 => sse::log(a),
            2 => sse::sin(a),
            3 => sse::cos(a),
            4 => sse::atan(a),
            5 => sse::asin(a),
            6 => sse::pow(a, b),
            7 => sse::atan2(a, b),
            _ => _mm_set1_ps(f32::NAN),
        };
        _mm_storeu_ps(out.as_mut_ptr(), r);
    }
    out
}

pub struct Machine {
    /// Registers, B floats each.
    file: Vec<f32>,
    loop_broken: Vec<Mask>,
    loop_continued: Vec<Mask>,
    discarded: Mask,
    /// The lanes holding pixels; the rest are worked on and thrown away.
    full: Mask,
    run: u64,
    values: *const f32,
    value_count: i32,
    host: [f32; H_COUNT],
    pictures: [Picture; 2],
}

macro_rules! f2 {
    ($base:ident, $ins:ident, |$a:ident, $b:ident| $e:expr) => {{
        let d = reg($base, $ins.d);
        let pa = reg($base, $ins.a) as *const f32;
        let pb = reg($base, $ins.b) as *const f32;
        let mut l = 0;
        while l < B {
            let $a = _mm_loadu_ps(pa.add(l));
            let $b = _mm_loadu_ps(pb.add(l));
            _mm_storeu_ps(d.add(l), $e);
            l += 4;
        }
    }};
}
macro_rules! f1 {
    ($base:ident, $ins:ident, |$a:ident| $e:expr) => {{
        let d = reg($base, $ins.d);
        let pa = reg($base, $ins.a) as *const f32;
        let mut l = 0;
        while l < B {
            let $a = _mm_loadu_ps(pa.add(l));
            _mm_storeu_ps(d.add(l), $e);
            l += 4;
        }
    }};
}
macro_rules! i2 {
    ($base:ident, $ins:ident, |$a:ident, $b:ident| $e:expr) => {{
        let d = reg($base, $ins.d) as *mut __m128i;
        let pa = reg($base, $ins.a) as *const __m128i;
        let pb = reg($base, $ins.b) as *const __m128i;
        for g in 0..B / 4 {
            let $a = _mm_loadu_si128(pa.add(g));
            let $b = _mm_loadu_si128(pb.add(g));
            _mm_storeu_si128(d.add(g), $e);
        }
    }};
}
/// One lane at a time, as the C++'s loops: d[l] = expr of a[l] (and b[l], c[l]).
macro_rules! lanes1 {
    ($base:ident, $ins:ident, $t:ty, $u:ty, |$a:ident| $e:expr) => {{
        let d = reg($base, $ins.d) as *mut $t;
        let pa = reg($base, $ins.a) as *const $u;
        for l in 0..B {
            let $a = *pa.add(l);
            *d.add(l) = $e;
        }
    }};
}
macro_rules! lanes2 {
    ($base:ident, $ins:ident, $t:ty, $u:ty, |$a:ident, $b:ident| $e:expr) => {{
        let d = reg($base, $ins.d) as *mut $t;
        let pa = reg($base, $ins.a) as *const $u;
        let pb = reg($base, $ins.b) as *const $u;
        for l in 0..B {
            let ($a, $b) = (*pa.add(l), *pb.add(l));
            *d.add(l) = $e;
        }
    }};
}
macro_rules! lanes3 {
    ($base:ident, $ins:ident, $t:ty, $u:ty, |$a:ident, $b:ident, $c:ident| $e:expr) => {{
        let d = reg($base, $ins.d) as *mut $t;
        let pa = reg($base, $ins.a) as *const $u;
        let pb = reg($base, $ins.b) as *const $u;
        let pc = reg($base, $ins.c) as *const $u;
        for l in 0..B {
            let ($a, $b, $c) = (*pa.add(l), *pb.add(l), *pc.add(l));
            *d.add(l) = $e;
        }
    }};
}

impl Machine {
    fn new() -> Machine {
        Machine {
            file: Vec::new(),
            loop_broken: Vec::new(),
            loop_continued: Vec::new(),
            discarded: 0,
            full: !0,
            run: u64::MAX,
            values: std::ptr::null(),
            value_count: 0,
            host: [0.0; H_COUNT],
            pictures: [Picture::default(); 2],
        }
    }

    fn take(&mut self, p: &Program) {
        self.file.clear();
        self.file.resize(p.regs as usize * B + 16, 0.0);
        let base = self.file.as_mut_ptr();
        for &(r, bits) in &p.constants {
            let value = bitsf(bits);
            let at = reg(base, r);
            for l in 0..B {
                // SAFETY: a register of the program, in the file just made for it.
                unsafe { *at.add(l) = value };
            }
        }
        let loops = p.loops.max(1) as usize;
        self.loop_broken = vec![0; loops];
        self.loop_continued = vec![0; loops];
        self.run = u64::MAX;
    }

    fn set_host(&mut self, inputs: &Inputs) {
        self.values = inputs.values;
        self.value_count = inputs.value_count;
        self.host[H_SECONDS as usize] = inputs.seconds;
        self.host[H_FRAME as usize] = inputs.frame;
        self.host[H_SCALE as usize] = inputs.scale;
        for k in 0..4 {
            self.host[H_BOX0 as usize + k] = inputs.box_[k];
        }
        self.host[H_DEPTH as usize] = inputs.depth as f32;
        self.host[H_PASS as usize] = inputs.pass as f32;
        self.host[H_PASSES as usize] = inputs.passes as f32;
        self.host[H_SOURCE_W as usize] = inputs.raster_width as f32;
        self.host[H_ORIGINAL_W as usize] = inputs.raster_width as f32;
        self.host[H_SOURCE_H as usize] = inputs.raster_height as f32;
        self.host[H_ORIGINAL_H as usize] = inputs.raster_height as f32;
    }

    unsafe fn prologue(&mut self, p: &Program, base: *mut f32) {
        let was = self.full;
        self.full = !0;
        self.execute(p, &p.prologue, !0, base);
        self.full = was;
    }

    /// Runs one block for the lanes in `mask`; returns the lanes still going
    /// after it (not returned, broken, continued or discarded).
    unsafe fn block(&mut self, p: &Program, b: u32, mut cur: Mask, base: *mut f32) -> Mask {
        for node in &p.blocks[b as usize].nodes {
            if cur == 0 {
                break;
            }
            match node.t {
                NT::Code => self.execute(p, &node.code, cur, base),
                NT::If => {
                    let c = bits_of(reg(base, node.cond) as *const i32);
                    let (then, otherwise) = (cur & c, cur & !c);
                    let mut out = 0;
                    if then != 0 {
                        out |= self.block(p, node.a, then, base);
                    }
                    if otherwise != 0 {
                        out |= self.block(p, node.b, otherwise, base);
                    }
                    cur = out;
                }
                NT::Loop => cur = self.run_loop(p, node, cur, base),
                NT::Call => {
                    // Lanes that returned come back after the body; discarded ones do not.
                    self.block(p, node.a, cur, base);
                    cur &= !self.discarded;
                }
                NT::Break => {
                    self.loop_broken[node.loop_ as usize] |= cur;
                    cur = 0;
                }
                NT::Continue => {
                    self.loop_continued[node.loop_ as usize] |= cur;
                    cur = 0;
                }
                NT::Return => cur = 0,
                NT::Discard => {
                    self.discarded |= cur;
                    cur = 0;
                }
            }
        }
        cur
    }

    unsafe fn run_loop(&mut self, p: &Program, node: &super::Node, cur: Mask, base: *mut f32) -> Mask {
        let (mut active, mut exited): (Mask, Mask) = (cur, 0);
        let number = node.loop_ as usize;
        self.loop_broken[number] = 0;
        let mut turns = 0;
        loop {
            if node.cond_first {
                self.test(p, node, &mut active, &mut exited, base);
            }
            if active == 0 {
                break;
            }
            self.loop_continued[number] = 0;
            active = self.block(p, node.b, active, base) | self.loop_continued[number];
            if active == 0 {
                break;
            }
            self.block(p, node.c, active, base);
            if !node.cond_first {
                self.test(p, node, &mut active, &mut exited, base);
            }
            if active == 0 {
                break;
            }
            turns += 1;
            if turns >= MOST_TURNS {
                exited |= active;
                break;
            }
        }
        cur & (exited | self.loop_broken[number]) & !self.discarded
    }

    unsafe fn test(&mut self, p: &Program, node: &super::Node, active: &mut Mask, exited: &mut Mask, base: *mut f32) {
        self.block(p, node.a, *active, base);
        if node.cond_reg < 0 {
            return;
        }
        let go = *active & bits_of(reg(base, node.cond_reg) as *const i32);
        *exited |= *active & !go;
        *active = go;
    }

    /// Every instruction works on all the lanes; only stores into variables
    /// heed the mask, and a store to every lane holding a pixel is a copy.
    unsafe fn execute(&mut self, p: &Program, list: &[super::Ins], mask: Mask, base: *mut f32) {
        let whole = (mask & self.full) == self.full;
        for ins in list {
            self.step(p, ins, mask, whole, base);
        }
    }

    #[allow(clippy::too_many_lines)]
    unsafe fn step(&mut self, p: &Program, ins: &super::Ins, mask: Mask, whole: bool, base: *mut f32) {
        let one = _mm_set1_ps(1.0);
        let ones = _mm_set1_epi32(1);
        match ins.op {
            Op::MOV => {
                if ins.d != ins.a {
                    std::ptr::copy_nonoverlapping(reg(base, ins.a), reg(base, ins.d), B);
                }
            }
            Op::STORE => {
                if ins.d == ins.a {
                    return;
                }
                if whole {
                    std::ptr::copy_nonoverlapping(reg(base, ins.a), reg(base, ins.d), B);
                    return;
                }
                // Four lanes at a time, each group copied whole, left, or blended.
                let d = reg(base, ins.d);
                let a = reg(base, ins.a) as *const f32;
                let bit = _mm_setr_epi32(1, 2, 4, 8);
                for g in 0..B / 4 {
                    let bits = ((mask >> (g * 4)) & 15) as i32;
                    if bits == 0 {
                        continue;
                    }
                    let value = _mm_loadu_ps(a.add(g * 4));
                    if bits == 15 {
                        _mm_storeu_ps(d.add(g * 4), value);
                        continue;
                    }
                    let keep = _mm_castsi128_ps(_mm_cmpeq_epi32(_mm_and_si128(_mm_set1_epi32(bits), bit), bit));
                    _mm_storeu_ps(d.add(g * 4), _mm_or_ps(_mm_and_ps(keep, value), _mm_andnot_ps(keep, _mm_loadu_ps(d.add(g * 4)))));
                }
            }
            Op::SEL => {
                let d = reg(base, ins.d) as *mut __m128i;
                let c = reg(base, ins.a) as *const __m128i;
                let x = reg(base, ins.b) as *const __m128i;
                let y = reg(base, ins.c) as *const __m128i;
                let zero = _mm_setzero_si128();
                for g in 0..B / 4 {
                    let v = sse::pick(_mm_cmpeq_epi32(_mm_loadu_si128(c.add(g)), zero), _mm_loadu_si128(y.add(g)), _mm_loadu_si128(x.add(g)));
                    _mm_storeu_si128(d.add(g), v);
                }
            }
            Op::FADD => f2!(base, ins, |a, b| _mm_add_ps(a, b)),
            Op::FSUB => f2!(base, ins, |a, b| _mm_sub_ps(a, b)),
            Op::FMUL => f2!(base, ins, |a, b| _mm_mul_ps(a, b)),
            Op::FDIV => f2!(base, ins, |a, b| _mm_div_ps(a, b)),
            Op::FNEG => f1!(base, ins, |a| _mm_xor_ps(a, _mm_set1_ps(-0.0))),
            // std::min(a, b) is (b < a) ? b : a, which is minps with b first --
            // NaN and signed zero alike; std::max(a, b) is (a < b) ? b : a, maxps so.
            Op::FMIN => f2!(base, ins, |a, b| _mm_min_ps(b, a)),
            Op::FMAX => f2!(base, ins, |a, b| _mm_max_ps(b, a)),
            Op::FABS => f1!(base, ins, |a| _mm_andnot_ps(_mm_set1_ps(-0.0), a)),
            Op::FSIGN => f1!(base, ins, |a| _mm_or_ps(
                _mm_and_ps(_mm_cmpgt_ps(a, _mm_setzero_ps()), one),
                _mm_and_ps(_mm_cmplt_ps(a, _mm_setzero_ps()), _mm_set1_ps(-1.0))
            )),
            Op::FFLOOR => f1!(base, ins, |a| sse::floor(a)),
            Op::FCEIL => lanes1!(base, ins, f32, f32, |a| a.ceil()),
            Op::FFRACT => f1!(base, ins, |a| _mm_sub_ps(a, sse::floor(a))),
            Op::FTRUNC => lanes1!(base, ins, f32, f32, |a| a.trunc()),
            Op::FROUND => lanes1!(base, ins, f32, f32, |a| a.round()),
            Op::FROUNDEVEN => lanes1!(base, ins, f32, f32, |a| a.round_ties_even()),
            Op::FSQRT => f1!(base, ins, |a| _mm_sqrt_ps(a)),
            Op::FINVSQRT => f1!(base, ins, |a| _mm_div_ps(one, _mm_sqrt_ps(a))),
            Op::FSIN => f1!(base, ins, |a| sse::sin(a)),
            Op::FCOS => f1!(base, ins, |a| sse::cos(a)),
            Op::FTAN => lanes1!(base, ins, f32, f32, |a| crt::tanf(a)),
            Op::FASIN => f1!(base, ins, |a| sse::asin(a)),
            Op::FACOS => lanes1!(base, ins, f32, f32, |a| crt::acosf(a)),
            Op::FATAN => f1!(base, ins, |a| sse::atan(a)),
            Op::FATAN2 => f2!(base, ins, |a, b| sse::atan2(a, b)),
            Op::FSINH => lanes1!(base, ins, f32, f32, |a| crt::sinhf(a)),
            Op::FCOSH => lanes1!(base, ins, f32, f32, |a| crt::coshf(a)),
            Op::FTANH => lanes1!(base, ins, f32, f32, |a| crt::tanhf(a)),
            Op::FASINH => lanes1!(base, ins, f32, f32, |a| crt::asinhf(a)),
            Op::FACOSH => lanes1!(base, ins, f32, f32, |a| crt::acoshf(a)),
            Op::FATANH => lanes1!(base, ins, f32, f32, |a| crt::atanhf(a)),
            Op::FEXP => f1!(base, ins, |a| sse::exp(a)),
            Op::FLOG => f1!(base, ins, |a| sse::log(a)),
            Op::FEXP2 => lanes1!(base, ins, f32, f32, |a| crt::exp2f(a)),
            Op::FLOG2 => lanes1!(base, ins, f32, f32, |a| crt::log2f(a)),
            Op::FPOW => f2!(base, ins, |a, b| sse::pow(a, b)),
            // x - y * floor(x / y)
            Op::FMOD => f2!(base, ins, |a, b| _mm_sub_ps(a, _mm_mul_ps(b, sse::floor(_mm_div_ps(a, b))))),
            // x < edge ? 0 : 1
            Op::FSTEP => f2!(base, ins, |a, b| _mm_andnot_ps(_mm_cmplt_ps(b, a), one)),
            Op::FMIX => {
                let d = reg(base, ins.d);
                let (pa, pb, pc) = (reg(base, ins.a) as *const f32, reg(base, ins.b) as *const f32, reg(base, ins.c) as *const f32);
                let mut l = 0;
                while l < B {
                    let (a, b, t) = (_mm_loadu_ps(pa.add(l)), _mm_loadu_ps(pb.add(l)), _mm_loadu_ps(pc.add(l)));
                    _mm_storeu_ps(d.add(l), _mm_add_ps(_mm_mul_ps(a, _mm_sub_ps(one, t)), _mm_mul_ps(b, t)));
                    l += 4;
                }
            }
            Op::FCLAMP => {
                // std::min(std::max(x, lo), hi), as above.
                let d = reg(base, ins.d);
                let (pa, pb, pc) = (reg(base, ins.a) as *const f32, reg(base, ins.b) as *const f32, reg(base, ins.c) as *const f32);
                let mut l = 0;
                while l < B {
                    let v = _mm_min_ps(_mm_loadu_ps(pc.add(l)), _mm_max_ps(_mm_loadu_ps(pb.add(l)), _mm_loadu_ps(pa.add(l))));
                    _mm_storeu_ps(d.add(l), v);
                    l += 4;
                }
            }
            Op::FSMOOTH => lanes3!(base, ins, f32, f32, |a, b, c| glsl_smooth(a, b, c)),
            Op::FISNAN => lanes1!(base, ins, i32, f32, |a| i32::from(a.is_nan())),
            Op::FISINF => lanes1!(base, ins, i32, f32, |a| i32::from(a.is_infinite())),
            Op::FLT => f2!(base, ins, |a, b| _mm_and_ps(_mm_cmplt_ps(a, b), _mm_castsi128_ps(ones))),
            Op::FLE => f2!(base, ins, |a, b| _mm_and_ps(_mm_cmple_ps(a, b), _mm_castsi128_ps(ones))),
            Op::FGT => f2!(base, ins, |a, b| _mm_and_ps(_mm_cmpgt_ps(a, b), _mm_castsi128_ps(ones))),
            Op::FGE => f2!(base, ins, |a, b| _mm_and_ps(_mm_cmpge_ps(a, b), _mm_castsi128_ps(ones))),
            Op::FEQ => f2!(base, ins, |a, b| _mm_and_ps(_mm_cmpeq_ps(a, b), _mm_castsi128_ps(ones))),
            Op::FNE => f2!(base, ins, |a, b| _mm_and_ps(_mm_cmpneq_ps(a, b), _mm_castsi128_ps(ones))),
            Op::IADD => i2!(base, ins, |a, b| _mm_add_epi32(a, b)),
            Op::ISUB => i2!(base, ins, |a, b| _mm_sub_epi32(a, b)),
            Op::IMUL => lanes2!(base, ins, u32, u32, |a, b| a.wrapping_mul(b)),
            Op::IDIV => lanes2!(base, ins, i32, i32, |a, b| idiv(a, b)),
            Op::IMOD => lanes2!(base, ins, i32, i32, |a, b| imod(a, b)),
            Op::INEG => {
                let d = reg(base, ins.d) as *mut __m128i;
                let pa = reg(base, ins.a) as *const __m128i;
                for g in 0..B / 4 {
                    _mm_storeu_si128(d.add(g), _mm_sub_epi32(_mm_setzero_si128(), _mm_loadu_si128(pa.add(g))));
                }
            }
            Op::IABS => lanes1!(base, ins, u32, i32, |a| if a < 0 { 0u32.wrapping_sub(a as u32) } else { a as u32 }),
            Op::ISIGN => lanes1!(base, ins, i32, i32, |a| a.signum()),
            Op::IMIN => i2!(base, ins, |a, b| sse::imin(a, b)),
            Op::IMAX => i2!(base, ins, |a, b| sse::imax(a, b)),
            Op::ICLAMP => {
                let d = reg(base, ins.d) as *mut __m128i;
                let (pa, pb, pc) =
                    (reg(base, ins.a) as *const __m128i, reg(base, ins.b) as *const __m128i, reg(base, ins.c) as *const __m128i);
                for g in 0..B / 4 {
                    let v = sse::imin(sse::imax(_mm_loadu_si128(pa.add(g)), _mm_loadu_si128(pb.add(g))), _mm_loadu_si128(pc.add(g)));
                    _mm_storeu_si128(d.add(g), v);
                }
            }
            Op::UDIV => lanes2!(base, ins, u32, u32, |a, b| udiv(a, b)),
            Op::UMOD => lanes2!(base, ins, u32, u32, |a, b| umod(a, b)),
            Op::UMIN => lanes2!(base, ins, u32, u32, |a, b| if b < a { b } else { a }),
            Op::UMAX => lanes2!(base, ins, u32, u32, |a, b| if a < b { b } else { a }),
            Op::UCLAMP => lanes3!(base, ins, u32, u32, |a, b, c| {
                let m = if a < b { b } else { a };
                if c < m {
                    c
                } else {
                    m
                }
            }),
            Op::IAND => i2!(base, ins, |a, b| _mm_and_si128(a, b)),
            Op::IOR => i2!(base, ins, |a, b| _mm_or_si128(a, b)),
            Op::IXOR => i2!(base, ins, |a, b| _mm_xor_si128(a, b)),
            Op::INOT => {
                let d = reg(base, ins.d) as *mut __m128i;
                let pa = reg(base, ins.a) as *const __m128i;
                for g in 0..B / 4 {
                    _mm_storeu_si128(d.add(g), _mm_xor_si128(_mm_loadu_si128(pa.add(g)), _mm_set1_epi32(-1)));
                }
            }
            // By the same count in every lane -- a constant, mostly -- the vector
            // shifts, which give 0 (and the sign, shifted right) from 32 up, as these do.
            Op::ISHL | Op::ISHR | Op::USHR => {
                let counts = reg(base, ins.b) as *const i32;
                if sse::uniform(counts) {
                    let count = _mm_cvtsi32_si128(*counts);
                    let d = reg(base, ins.d) as *mut __m128i;
                    let pa = reg(base, ins.a) as *const __m128i;
                    for g in 0..B / 4 {
                        let a = _mm_loadu_si128(pa.add(g));
                        let v = match ins.op {
                            Op::ISHL => _mm_sll_epi32(a, count),
                            Op::ISHR => _mm_sra_epi32(a, count),
                            _ => _mm_srl_epi32(a, count),
                        };
                        _mm_storeu_si128(d.add(g), v);
                    }
                } else {
                    match ins.op {
                        Op::ISHL => lanes2!(base, ins, i32, i32, |a, b| ishl(a, b)),
                        Op::ISHR => lanes2!(base, ins, i32, i32, |a, b| ishr(a, b)),
                        _ => lanes2!(base, ins, u32, u32, |a, b| ushr(a, b)),
                    }
                }
            }
            Op::ILT => i2!(base, ins, |a, b| _mm_and_si128(_mm_cmplt_epi32(a, b), ones)),
            Op::ILE => i2!(base, ins, |a, b| _mm_andnot_si128(_mm_cmpgt_epi32(a, b), ones)),
            Op::IGT => i2!(base, ins, |a, b| _mm_and_si128(_mm_cmpgt_epi32(a, b), ones)),
            Op::IGE => i2!(base, ins, |a, b| _mm_andnot_si128(_mm_cmplt_epi32(a, b), ones)),
            Op::IEQ => i2!(base, ins, |a, b| _mm_and_si128(_mm_cmpeq_epi32(a, b), ones)),
            Op::INE => i2!(base, ins, |a, b| _mm_andnot_si128(_mm_cmpeq_epi32(a, b), ones)),
            Op::ULT => lanes2!(base, ins, u32, u32, |a, b| u32::from(a < b)),
            Op::ULE => lanes2!(base, ins, u32, u32, |a, b| u32::from(a <= b)),
            Op::UGT => lanes2!(base, ins, u32, u32, |a, b| u32::from(a > b)),
            Op::UGE => lanes2!(base, ins, u32, u32, |a, b| u32::from(a >= b)),
            Op::BNOT => {
                let d = reg(base, ins.d) as *mut __m128i;
                let pa = reg(base, ins.a) as *const __m128i;
                for g in 0..B / 4 {
                    _mm_storeu_si128(d.add(g), _mm_and_si128(_mm_cmpeq_epi32(_mm_loadu_si128(pa.add(g)), _mm_setzero_si128()), ones));
                }
            }
            Op::I2F => {
                let d = reg(base, ins.d);
                let pa = reg(base, ins.a) as *const __m128i;
                for g in 0..B / 4 {
                    _mm_storeu_ps(d.add(g * 4), _mm_cvtepi32_ps(_mm_loadu_si128(pa.add(g))));
                }
            }
            Op::U2F => lanes1!(base, ins, f32, u32, |a| a as f32),
            Op::F2I => {
                let d = reg(base, ins.d) as *mut __m128i;
                let pa = reg(base, ins.a) as *const f32;
                for g in 0..B / 4 {
                    _mm_storeu_si128(d.add(g), sse::to_int(_mm_loadu_ps(pa.add(g * 4))));
                }
            }
            Op::F2U => lanes1!(base, ins, u32, f32, |a| float_to_uint(a)),
            Op::F2B => f1!(base, ins, |a| _mm_and_ps(_mm_cmpneq_ps(a, _mm_setzero_ps()), _mm_castsi128_ps(ones))),
            Op::I2B => {
                let d = reg(base, ins.d) as *mut __m128i;
                let pa = reg(base, ins.a) as *const __m128i;
                for g in 0..B / 4 {
                    _mm_storeu_si128(d.add(g), _mm_andnot_si128(_mm_cmpeq_epi32(_mm_loadu_si128(pa.add(g)), _mm_setzero_si128()), ones));
                }
            }
            Op::GATHER => {
                let d = reg(base, ins.d) as *mut u32;
                let idx = reg(base, ins.a) as *const i32;
                let list = p.lists.as_ptr().add(ins.e as usize);
                let count = ins.c;
                for l in 0..B {
                    let k = (*idx.add(l)).clamp(0, count - 1) as usize;
                    *d.add(l) = *(reg(base, *list.add(k)) as *const u32).add(l);
                }
            }
            Op::SCATTER => {
                let idx = reg(base, ins.a) as *const i32;
                let v = reg(base, ins.b) as *const u32;
                let list = p.lists.as_ptr().add(ins.e as usize);
                let count = ins.c;
                let mut left = mask;
                while left != 0 {
                    let l = left.trailing_zeros() as usize;
                    let k = (*idx.add(l)).clamp(0, count - 1) as usize;
                    *(reg(base, *list.add(k)) as *mut u32).add(l) = *v.add(l);
                    left &= left - 1;
                }
            }
            Op::UVALUE => {
                let d = reg(base, ins.d);
                let value = if ins.a < self.value_count && !self.values.is_null() { *self.values.add(ins.a as usize) } else { 0.0 };
                for l in 0..B {
                    *d.add(l) = value;
                }
            }
            Op::UGATHER => {
                let d = reg(base, ins.d);
                let idx = reg(base, ins.a) as *const i32;
                let count = ins.b.min(if self.values.is_null() { 0 } else { self.value_count });
                for l in 0..B {
                    let i = *idx.add(l);
                    *d.add(l) = if i >= 0 && i < count { *self.values.add(i as usize) } else { 0.0 };
                }
            }
            Op::HOST => {
                let d = reg(base, ins.d);
                let value = self.host[ins.a as usize];
                if ins.a == H_DEPTH || ins.a == H_PASS || ins.a == H_PASSES {
                    let di = d as *mut i32;
                    for l in 0..B {
                        *di.add(l) = value as i32;
                    }
                } else {
                    for l in 0..B {
                        *d.add(l) = value;
                    }
                }
            }
            Op::TEXEL => {
                let pic = self.pictures[ins.c as usize];
                let x = reg(base, ins.a) as *const i32;
                let y = reg(base, ins.b) as *const i32;
                let list = p.lists.as_ptr().add(ins.e as usize);
                let (r, g, bl, al) = (reg(base, *list), reg(base, *list.add(1)), reg(base, *list.add(2)), reg(base, *list.add(3)));
                if !pic.pixels.is_null() {
                    // Four pixels at a time, each read whole and turned into the
                    // four channels' registers.
                    let mut l = 0;
                    while l < B {
                        let mut q = [_mm_setzero_ps(); 4];
                        for (k, qk) in q.iter_mut().enumerate() {
                            let px = (*x.add(l + k)).wrapping_sub(pic.origin_x);
                            let py = (*y.add(l + k)).wrapping_sub(pic.origin_y);
                            if (px as u32) < (pic.width as u32) && (py as u32) < (pic.height as u32) {
                                *qk = _mm_loadu_ps(pic.pixels.offset(pic.stride * py as isize + px as isize * 4));
                            }
                        }
                        let [mut q0, mut q1, mut q2, mut q3] = q;
                        _MM_TRANSPOSE4_PS(&mut q0, &mut q1, &mut q2, &mut q3);
                        _mm_storeu_ps(r.add(l), q0);
                        _mm_storeu_ps(g.add(l), q1);
                        _mm_storeu_ps(bl.add(l), q2);
                        _mm_storeu_ps(al.add(l), q3);
                        l += 4;
                    }
                } else {
                    for l in 0..B {
                        *r.add(l) = 0.0;
                        *g.add(l) = 0.0;
                        *bl.add(l) = 0.0;
                        *al.add(l) = 0.0;
                    }
                }
            }
            Op::TEXTURE => {
                // Normalized coordinates over the whole raster, filtered between the
                // four nearest texels and held to the edge -- GL_LINEAR, GL_CLAMP_TO_EDGE.
                let pic = self.pictures[ins.c as usize];
                let x = reg(base, ins.a) as *const f32;
                let y = reg(base, ins.b) as *const f32;
                let list = p.lists.as_ptr().add(ins.e as usize);
                let out = [reg(base, *list), reg(base, *list.add(1)), reg(base, *list.add(2)), reg(base, *list.add(3))];
                let w = pic.raster_width.max(1);
                let h = pic.raster_height.max(1);
                let fetch = |px: i32, py: i32, k: usize| -> f32 {
                    let px = px.clamp(0, w - 1) - pic.origin_x;
                    let py = py.clamp(0, h - 1) - pic.origin_y;
                    if px < 0 || py < 0 || px >= pic.width || py >= pic.height || pic.pixels.is_null() {
                        return 0.0;
                    }
                    *pic.pixels.offset(pic.stride * py as isize + px as isize * 4 + k as isize)
                };
                let clamp = |v: f32, lo: f32, hi: f32| if hi < v { hi } else if v < lo { lo } else { v };
                for l in 0..B {
                    let fx = *x.add(l) * w as f32 - 0.5;
                    let fy = *y.add(l) * h as f32 - 0.5;
                    if fx.is_nan() || fy.is_nan() {
                        for o in &out {
                            *o.add(l) = 0.0;
                        }
                        continue;
                    }
                    let cx = clamp(fx, -1.0, w as f32);
                    let cy = clamp(fy, -1.0, h as f32);
                    let (x0f, y0f) = (cx.floor(), cy.floor());
                    let (x0, y0) = (x0f as i32, y0f as i32);
                    let (tx, ty) = (cx - x0f, cy - y0f);
                    for (k, o) in out.iter().enumerate() {
                        let top = fetch(x0, y0, k) * (1.0 - tx) + fetch(x0 + 1, y0, k) * tx;
                        let bottom = fetch(x0, y0 + 1, k) * (1.0 - tx) + fetch(x0 + 1, y0 + 1, k) * tx;
                        *o.add(l) = top * (1.0 - ty) + bottom * ty;
                    }
                }
            }
        }
    }
}

thread_local! {
    /// A few programs' machines per thread: a chain of effects alternates
    /// programs strip by strip, and setting a machine up costs its constants.
    static HELD: RefCell<[(u64, Option<Box<Machine>>, u64); 4]> = const { RefCell::new([(0, None, 0), (0, None, 0), (0, None, 0), (0, None, 0)]) };
    static CLOCK: Cell<u64> = const { Cell::new(0) };
}

fn with_machine<T>(p: &Program, work: impl FnOnce(&mut Machine) -> T) -> T {
    HELD.with(|held| {
        let mut held = held.borrow_mut();
        let clock = CLOCK.get() + 1;
        CLOCK.set(clock);
        let found = held.iter().position(|h| h.1.is_some() && h.0 == p.serial);
        let at = match found {
            Some(at) => {
                held[at].2 = clock;
                at
            }
            None => {
                let mut oldest = 0;
                for k in 0..held.len() {
                    if held[k].2 < held[oldest].2 {
                        oldest = k;
                    }
                }
                let slot = &mut held[oldest];
                slot.0 = p.serial;
                slot.2 = clock;
                slot.1.get_or_insert_with(|| Box::new(Machine::new())).take(p);
                oldest
            }
        };
        match held[at].1.as_deref_mut() {
            Some(machine) => work(machine),
            None => unreachable!("a machine was just put there"),
        }
    })
}

static RUNS: AtomicU64 = AtomicU64::new(0);

pub(super) struct RunJob<'a> {
    p: &'a Program,
    pub pics: Pictures,
    pub inputs: Inputs,
    pub origin: (i32, i32),
    raster: (i32, i32),
    this_run: u64,
    same: bool,
    original_origin: (i32, i32),
    /// The squares of the target that are looked at, where not all are.
    pub asked: Option<Squares<'a>>,
}

impl RunJob<'_> {
    /// The columns of a row of the target that are to be worked out, run by run.
    pub fn runs(&self, y: i32) -> Runs<'_> {
        runs(self.asked, y as usize, self.pics.width.max(0) as usize)
    }

    /// The source (0) and the original (1), where they lie in their rasters.
    pub fn picture(&self, which: usize) -> Picture {
        let pics = &self.pics;
        if which == 0 {
            return Picture {
                pixels: pics.source,
                stride: pics.source_stride as isize,
                width: pics.width,
                height: pics.height,
                origin_x: self.origin.0,
                origin_y: self.origin.1,
                raster_width: self.raster.0,
                raster_height: self.raster.1,
            };
        }
        Picture {
            pixels: pics.original,
            stride: pics.original_stride as isize,
            width: pics.original_width,
            height: pics.original_height,
            origin_x: self.original_origin.0,
            origin_y: self.original_origin.1,
            raster_width: if self.same { self.raster.0 } else { pics.original_width },
            raster_height: if self.same { self.raster.1 } else { pics.original_height },
        }
    }
}

/// What a program's prologue makes of a run's inputs, as `read` tells it by
/// register: the same in every lane, so one is read.
pub(super) unsafe fn numbers<T>(p: &Program, job: &RunJob, work: impl FnOnce(&dyn Fn(i32) -> u32) -> T) -> T {
    with_machine(p, |m| {
        m.take_in(job);
        let base = m.file.as_mut_ptr();
        m.prologue(p, base);
        // (Another run's prologue, if this program is run by the machine.)
        m.run = u64::MAX;
        work(&|r| {
            assert!(r >= 0 && r < p.regs);
            // SAFETY: a register of the program.
            unsafe { *(reg(base, r) as *const u32) }
        })
    })
}

/// The machine at one number: what an instruction gives for operands that are
/// the same in every lane, at a run's inputs.
pub(super) struct Single {
    m: Machine,
    p: Program,
}
impl Single {
    pub unsafe fn new(job: &RunJob) -> Single {
        let p = Program { regs: 4, ..Program::default() };
        let mut m = Machine::new();
        m.take(&p);
        m.take_in(job);
        Single { m, p }
    }
    pub fn work(&mut self, op: Op, a: u32, b: u32, c: u32, i: &super::Ins) -> u32 {
        let base = self.m.file.as_mut_ptr();
        let ins = match op {
            Op::UVALUE | Op::HOST => super::Ins { d: 0, ..*i },
            Op::UGATHER => super::Ins { d: 0, a: 1, ..*i },
            _ => super::Ins { op, d: 0, a: 1, b: 2, c: 3, e: 0 },
        };
        // SAFETY: the four registers of its own file, and an instruction of them.
        unsafe {
            for (r, bits) in [(1, a), (2, b), (3, c)] {
                std::slice::from_raw_parts_mut(reg(base, r) as *mut u32, B).fill(bits);
            }
            self.m.step(&self.p, &ins, !0, true, base);
            *(reg(base, 0) as *const u32)
        }
    }
}

unsafe extern "C" fn run_rows(job: *mut c_void, begin: i32, end: i32) {
    // SAFETY: `job` is the RunJob run() handed the host, alive until it returns.
    let job = &*(job as *const RunJob);
    with_machine(job.p, |m| m.rows(job, begin, end));
}

impl Machine {
    /// The run's inputs and pictures.
    fn take_in(&mut self, job: &RunJob) {
        let pics = &job.pics;
        self.set_host(&job.inputs);
        self.host[H_SOURCE_W as usize] = job.raster.0 as f32;
        self.host[H_SOURCE_H as usize] = job.raster.1 as f32;
        self.host[H_ORIGINAL_W as usize] = (if job.same { job.raster.0 } else { pics.original_width }) as f32;
        self.host[H_ORIGINAL_H as usize] = (if job.same { job.raster.1 } else { pics.original_height }) as f32;
        self.pictures = [job.picture(0), job.picture(1)];
    }

    unsafe fn rows(&mut self, job: &RunJob, begin: i32, end: i32) {
        let (p, pics) = (job.p, &job.pics);
        self.take_in(job);
        let base = self.file.as_mut_ptr();
        if self.run != job.this_run {
            self.prologue(p, base);
            self.run = job.this_run;
        }
        let (fx, fy, fz, fw) = (reg(base, 0), reg(base, 1), reg(base, 2), reg(base, 3));
        for l in 0..B {
            *fz.add(l) = 0.5;
            *fw.add(l) = 1.0;
        }
        let result = [reg(base, p.result[0]), reg(base, p.result[1]), reg(base, p.result[2]), reg(base, p.result[3])];
        for (y, (from, width)) in (begin..end).flat_map(|y| job.runs(y).map(move |run| (y, run))) {
            let row = pics.target.offset(pics.target_stride as isize * y as isize);
            let (mut x0, width) = (from as i32, width as i32);
            while x0 < width {
                let valid = (width - x0).min(B as i32);
                for l in 0..B {
                    *fx.add(l) = job.origin.0.wrapping_add(x0).wrapping_add(l as i32) as f32 + 0.5;
                    *fy.add(l) = job.origin.1.wrapping_add(y) as f32 + 0.5;
                }
                self.full = if valid == B as i32 { !0 } else { (1u64 << valid) - 1 };
                self.discarded = 0;
                self.block(p, 0, self.full, base);
                for l in 0..valid as usize {
                    let px = row.add((x0 as usize + l) * 4);
                    if (self.discarded >> l) & 1 != 0 {
                        for k in 0..4 {
                            *px.add(k) = 0.0;
                        }
                        continue;
                    }
                    for k in 0..4 {
                        *px.add(k) = *result[k].add(l);
                    }
                }
                x0 += B as i32;
            }
        }
    }
}

/// One pass of a `main` program over the pictures, rows spread over the
/// host's workers. False when the program has no main.
///
/// # Safety
/// The pictures hold what they say, for as long as this runs, and the target
/// is no other picture.
pub unsafe fn run(p: &Program, pics: &Pictures, inputs: &Inputs, origin: (i32, i32), raster: (i32, i32), parallel: Parallel) -> bool {
    run_where(p, pics, inputs, origin, raster, None, parallel)
}

/// The same where only these squares of the target are looked at: what lies in the others
/// is left as it was there, or is anything.
///
/// # Safety
/// As `run`, the squares those of a picture the target's size.
pub unsafe fn run_where(p: &Program, pics: &Pictures, inputs: &Inputs, origin: (i32, i32), raster: (i32, i32), asked: Option<Squares>, parallel: Parallel) -> bool {
    p.is_main && {
        let job = RunJob { asked, ..job_of(p, pics, inputs, origin, raster) };
        super::native::run(p, &job, parallel) || by_the_machine(&job, parallel)
    }
}

/// As `run`, by the machine alone: what the processor's own instructions are
/// held to.
///
/// # Safety
/// As `run`.
pub unsafe fn interpret(p: &Program, pics: &Pictures, inputs: &Inputs, origin: (i32, i32), raster: (i32, i32), parallel: Parallel) -> bool {
    p.is_main && by_the_machine(&job_of(p, pics, inputs, origin, raster), parallel)
}

unsafe fn by_the_machine(job: &RunJob, parallel: Parallel) -> bool {
    (parallel.run)(parallel.host, job.pics.height, run_rows, job as *const RunJob as *mut c_void);
    true
}

pub(super) fn job_of<'a>(p: &'a Program, pics: &Pictures, inputs: &Inputs, origin: (i32, i32), raster: (i32, i32)) -> RunJob<'a> {
    let this_run = RUNS.fetch_add(1, Ordering::Relaxed) + 1;
    // The original covers the raster the same way the input does when it is
    // the same size; one of another size (a whole raster beside a strip) starts at 0.
    let same = pics.original_width == pics.width && pics.original_height == pics.height;
    RunJob { p, pics: *pics, inputs: *inputs, origin, raster, this_run, same, original_origin: if same { origin } else { (0, 0) }, asked: None }
}

/// The value of a program compiled with a value-returning entry, at these
/// inputs. NaN when it has no such entry.
///
/// # Safety
/// `inputs.values` holds `inputs.value_count` floats, or is null.
pub unsafe fn evaluate(p: &Program, inputs: &Inputs) -> f64 {
    if p.is_main || p.value < 0 {
        return f64::NAN;
    }
    with_machine(p, |m| {
        m.set_host(inputs);
        // No picture is read here: none left from a strip another program ran.
        // (The C++ kept that one's pointers.) Different on purpose.
        m.pictures = [Picture::default(); 2];
        m.run = 0; // this call's prologue, not any run's
        let base = m.file.as_mut_ptr();
        m.prologue(p, base);
        m.full = 1;
        m.discarded = 0;
        m.block(p, 0, 1, base);
        let v = reg(base, p.value);
        match p.value_kind {
            K::Float => f64::from(*v),
            K::Int => f64::from(*(v as *const i32)),
            K::UInt => f64::from(*(v as *const u32)),
            K::Bool => {
                if *(v as *const i32) != 0 {
                    1.0
                } else {
                    0.0
                }
            }
            _ => f64::NAN,
        }
    })
}
