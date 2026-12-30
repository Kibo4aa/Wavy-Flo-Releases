//! What `steps` works with: the operations of `P` over four numbers. Most are
//! one of the processor's under either name (`wavy_lanes`). Those that are not
//! are here twice, with the same results: as one of an ARM's instructions, and
//! as a few of those every PC has (`plain`), which the tests hold to each other.

use super::super::machine::sse;
use wavy_lanes::*;

/// Four numbers of whatever kind: which, the operation knows.
pub type Four = __m128i;

#[inline(always)]
pub unsafe fn f(a: Four) -> __m128 {
    _mm_castsi128_ps(a)
}
#[inline(always)]
pub unsafe fn bits(a: __m128) -> Four {
    _mm_castps_si128(a)
}
#[inline(always)]
pub unsafe fn of_all(k: u32) -> Four {
    _mm_set1_epi32(k as i32)
}
#[inline(always)]
pub unsafe fn of_floats(k: f32) -> __m128 {
    _mm_set1_ps(k)
}
#[inline(always)]
pub unsafe fn not(a: Four) -> Four {
    _mm_xor_si128(a, of_all(!0))
}
/// The first where it is the lesser, else the second.
#[inline(always)]
pub unsafe fn lesser(a: Four, b: Four) -> Four {
    bits(_mm_min_ps(f(a), f(b)))
}
#[inline(always)]
pub unsafe fn greater(a: Four, b: Four) -> Four {
    bits(_mm_max_ps(f(a), f(b)))
}

/// Of each number whether any bit is set, as a bit each: 16 of them.
#[inline(always)]
pub unsafe fn any(v: [Four; 4]) -> u32 {
    let zero = _mm_setzero_si128();
    let [a, b, c, d] = v.map(|v| _mm_cmpeq_epi32(v, zero));
    !own::bits_of([a, b, c, d]) & 0xFFFF
}

/// With what every PC has.
#[cfg_attr(target_arch = "aarch64", allow(dead_code))]
pub mod plain {
    use super::*;

    #[inline(always)]
    unsafe fn sign() -> Four {
        of_all(0x8000_0000)
    }
    #[inline(always)]
    pub unsafe fn pick(m: Four, a: Four, b: Four) -> Four {
        sse::pick(m, a, b)
    }
    #[inline(always)]
    pub unsafe fn bits_of(v: [Four; 4]) -> u32 {
        let [a, b, c, d] = v.map(|v| _mm_movemask_ps(f(v)) as u32);
        a | b << 4 | c << 8 | d << 12
    }
    #[inline(always)]
    pub unsafe fn floor(a: Four) -> Four {
        bits(sse::floor(f(a)))
    }
    #[inline(always)]
    pub unsafe fn ceil(a: Four) -> Four {
        _mm_xor_si128(floor(_mm_xor_si128(a, sign())), sign())
    }
    #[inline(always)]
    pub unsafe fn trunc(a: Four) -> Four {
        let size = _mm_andnot_si128(sign(), a);
        let keep = bits(_mm_cmpnlt_ps(f(size), of_floats(8_388_608.0)));
        let cut = bits(_mm_cvtepi32_ps(_mm_cvttps_epi32(f(a))));
        pick(keep, a, _mm_or_si128(cut, _mm_and_si128(a, sign())))
    }
    /// Halves away from zero: the greatest number below a half is added.
    #[inline(always)]
    pub unsafe fn round(a: Four) -> Four {
        let half = _mm_or_si128(of_all(0x3EFF_FFFF), _mm_and_si128(a, sign()));
        trunc(bits(_mm_add_ps(f(a), f(half))))
    }
    /// What is below 2^23 has no room for its part beside that.
    #[inline(always)]
    pub unsafe fn round_even(a: Four) -> Four {
        let (s, size) = (_mm_and_si128(a, sign()), _mm_andnot_si128(sign(), a));
        let big = of_floats(8_388_608.0);
        let keep = bits(_mm_cmpnlt_ps(f(size), big));
        let whole = _mm_sub_ps(_mm_add_ps(f(size), big), big);
        pick(keep, a, _mm_or_si128(bits(whole), s))
    }
    #[inline(always)]
    pub unsafe fn to_int(a: Four) -> Four {
        sse::to_int(f(a))
    }
    /// Of what an int can hold.
    #[inline(always)]
    pub unsafe fn cut(a: Four) -> Four {
        _mm_cvttps_epi32(f(a))
    }
    #[inline(always)]
    pub unsafe fn to_uint(a: Four) -> Four {
        let a = _mm_and_ps(_mm_cmpgt_ps(f(a), _mm_setzero_ps()), f(a));
        let half = of_floats(2_147_483_648.0);
        let big = _mm_cmpge_ps(a, half);
        let rest = _mm_cvttps_epi32(_mm_sub_ps(a, _mm_and_ps(big, half)));
        let v = _mm_xor_si128(rest, _mm_and_si128(bits(big), sign()));
        _mm_or_si128(v, bits(_mm_cmpge_ps(a, of_floats(4_294_967_296.0))))
    }
    /// Its halves are exact each, and so is the higher times 65536: only their
    /// sum is rounded.
    #[inline(always)]
    pub unsafe fn from_uint(a: Four) -> Four {
        let high = _mm_cvtepi32_ps(_mm_srli_epi32::<16>(a));
        let low = _mm_cvtepi32_ps(_mm_and_si128(a, of_all(0xFFFF)));
        bits(_mm_add_ps(_mm_mul_ps(high, of_floats(65536.0)), low))
    }
    #[inline(always)]
    pub unsafe fn mul(a: Four, b: Four) -> Four {
        let even = _mm_mul_epu32(a, b);
        let odd = _mm_mul_epu32(_mm_srli_epi64::<32>(a), _mm_srli_epi64::<32>(b));
        _mm_unpacklo_epi32(_mm_shuffle_epi32::<0x08>(even), _mm_shuffle_epi32::<0x08>(odd))
    }
    #[inline(always)]
    pub unsafe fn abs(a: Four) -> Four {
        let s = _mm_cmpgt_epi32(_mm_setzero_si128(), a);
        _mm_sub_epi32(_mm_xor_si128(a, s), s)
    }
    #[inline(always)]
    pub unsafe fn imin(a: Four, b: Four) -> Four {
        sse::imin(a, b)
    }
    #[inline(always)]
    pub unsafe fn imax(a: Four, b: Four) -> Four {
        sse::imax(a, b)
    }
    #[inline(always)]
    pub unsafe fn ugt(a: Four, b: Four) -> Four {
        _mm_cmpgt_epi32(_mm_xor_si128(a, sign()), _mm_xor_si128(b, sign()))
    }
    #[inline(always)]
    pub unsafe fn uge(a: Four, b: Four) -> Four {
        not(ugt(b, a))
    }
    #[inline(always)]
    pub unsafe fn ige(a: Four, b: Four) -> Four {
        not(_mm_cmpgt_epi32(b, a))
    }
    #[inline(always)]
    pub unsafe fn umin(a: Four, b: Four) -> Four {
        pick(ugt(a, b), b, a)
    }
    #[inline(always)]
    pub unsafe fn umax(a: Four, b: Four) -> Four {
        pick(ugt(b, a), b, a)
    }
    /// By a count that is the same for all, below 32.
    #[inline(always)]
    pub unsafe fn left(a: Four, by: u32) -> Four {
        _mm_sll_epi32(a, _mm_cvtsi32_si128(by as i32))
    }
    #[inline(always)]
    pub unsafe fn right(a: Four, by: u32) -> Four {
        _mm_srl_epi32(a, _mm_cvtsi32_si128(by as i32))
    }
    #[inline(always)]
    pub unsafe fn right_signed(a: Four, by: u32) -> Four {
        _mm_sra_epi32(a, _mm_cvtsi32_si128(by as i32))
    }
    /// By each one's own count: any of 32 or more leaves nothing but the sign.
    #[inline(always)]
    unsafe fn each(a: Four, by: Four, go: impl Fn(u32, u32) -> u32) -> Four {
        let (mut x, mut n) = ([0u32; 4], [0u32; 4]);
        _mm_storeu_si128(x.as_mut_ptr().cast(), a);
        _mm_storeu_si128(n.as_mut_ptr().cast(), by);
        for (x, n) in x.iter_mut().zip(n) {
            *x = go(*x, n);
        }
        _mm_loadu_si128(x.as_ptr().cast())
    }
    #[inline(always)]
    pub unsafe fn left_by(a: Four, by: Four) -> Four {
        each(a, by, |x, n| if n < 32 { x << n } else { 0 })
    }
    #[inline(always)]
    pub unsafe fn right_by(a: Four, by: Four) -> Four {
        each(a, by, |x, n| if n < 32 { x >> n } else { 0 })
    }
    #[inline(always)]
    pub unsafe fn right_signed_by(a: Four, by: Four) -> Four {
        each(a, by, |x, n| (x as i32 >> n.min(31)) as u32)
    }
}

#[cfg(target_arch = "aarch64")]
pub mod arm {
    use super::Four;
    use core::arch::aarch64::*;

    #[inline(always)]
    unsafe fn u(a: Four) -> uint32x4_t {
        vreinterpretq_u32_s32(a)
    }
    #[inline(always)]
    unsafe fn s(a: uint32x4_t) -> Four {
        vreinterpretq_s32_u32(a)
    }
    #[inline(always)]
    unsafe fn f(a: Four) -> float32x4_t {
        vreinterpretq_f32_s32(a)
    }
    #[inline(always)]
    unsafe fn b(a: float32x4_t) -> Four {
        vreinterpretq_s32_f32(a)
    }

    #[inline(always)]
    pub unsafe fn pick(m: Four, x: Four, y: Four) -> Four {
        vbslq_s32(u(m), x, y)
    }
    #[inline(always)]
    pub unsafe fn bits_of(v: [Four; 4]) -> u32 {
        let [a, b, c, d] = v.map(|v| vreinterpretq_u16_s32(v));
        let v = vuzp1q_u8(vreinterpretq_u8_u16(vuzp1q_u16(a, b)), vreinterpretq_u8_u16(vuzp1q_u16(c, d)));
        const EACH: [u8; 16] = [1, 2, 4, 8, 16, 32, 64, 128, 1, 2, 4, 8, 16, 32, 64, 128];
        let v = vandq_u8(v, vld1q_u8(EACH.as_ptr()));
        u32::from(vaddv_u8(vget_low_u8(v))) | u32::from(vaddv_u8(vget_high_u8(v))) << 8
    }
    #[inline(always)]
    pub unsafe fn floor(a: Four) -> Four {
        b(vrndmq_f32(f(a)))
    }
    #[inline(always)]
    pub unsafe fn ceil(a: Four) -> Four {
        b(vrndpq_f32(f(a)))
    }
    #[inline(always)]
    pub unsafe fn trunc(a: Four) -> Four {
        b(vrndq_f32(f(a)))
    }
    #[inline(always)]
    pub unsafe fn round(a: Four) -> Four {
        b(vrndaq_f32(f(a)))
    }
    #[inline(always)]
    pub unsafe fn round_even(a: Four) -> Four {
        b(vrndnq_f32(f(a)))
    }
    #[inline(always)]
    pub unsafe fn to_int(a: Four) -> Four {
        vcvtq_s32_f32(f(a))
    }
    #[inline(always)]
    pub unsafe fn cut(a: Four) -> Four {
        vcvtq_s32_f32(f(a))
    }
    #[inline(always)]
    pub unsafe fn to_uint(a: Four) -> Four {
        s(vcvtq_u32_f32(f(a)))
    }
    #[inline(always)]
    pub unsafe fn from_uint(a: Four) -> Four {
        b(vcvtq_f32_u32(u(a)))
    }
    #[inline(always)]
    pub unsafe fn mul(a: Four, c: Four) -> Four {
        vmulq_s32(a, c)
    }
    #[inline(always)]
    pub unsafe fn abs(a: Four) -> Four {
        vabsq_s32(a)
    }
    #[inline(always)]
    pub unsafe fn imin(a: Four, c: Four) -> Four {
        vminq_s32(a, c)
    }
    #[inline(always)]
    pub unsafe fn imax(a: Four, c: Four) -> Four {
        vmaxq_s32(a, c)
    }
    #[inline(always)]
    pub unsafe fn ugt(a: Four, c: Four) -> Four {
        s(vcgtq_u32(u(a), u(c)))
    }
    #[inline(always)]
    pub unsafe fn uge(a: Four, c: Four) -> Four {
        s(vcgeq_u32(u(a), u(c)))
    }
    #[inline(always)]
    pub unsafe fn ige(a: Four, c: Four) -> Four {
        s(vcgeq_s32(a, c))
    }
    #[inline(always)]
    pub unsafe fn umin(a: Four, c: Four) -> Four {
        s(vminq_u32(u(a), u(c)))
    }
    #[inline(always)]
    pub unsafe fn umax(a: Four, c: Four) -> Four {
        s(vmaxq_u32(u(a), u(c)))
    }
    #[inline(always)]
    pub unsafe fn left(a: Four, by: u32) -> Four {
        vshlq_s32(a, vdupq_n_s32(by as i32))
    }
    #[inline(always)]
    pub unsafe fn right(a: Four, by: u32) -> Four {
        s(vshlq_u32(u(a), vdupq_n_s32(-(by as i32))))
    }
    #[inline(always)]
    pub unsafe fn right_signed(a: Four, by: u32) -> Four {
        vshlq_s32(a, vdupq_n_s32(-(by as i32)))
    }
    #[inline(always)]
    unsafe fn count(by: Four) -> Four {
        s(vminq_u32(u(by), vdupq_n_u32(32)))
    }
    #[inline(always)]
    pub unsafe fn left_by(a: Four, by: Four) -> Four {
        s(vshlq_u32(u(a), count(by)))
    }
    #[inline(always)]
    pub unsafe fn right_by(a: Four, by: Four) -> Four {
        s(vshlq_u32(u(a), vnegq_s32(count(by))))
    }
    #[inline(always)]
    pub unsafe fn right_signed_by(a: Four, by: Four) -> Four {
        vshlq_s32(a, vnegq_s32(count(by)))
    }
}

#[cfg(target_arch = "aarch64")]
pub use arm as own;
#[cfg(not(target_arch = "aarch64"))]
pub use plain as own;

#[cfg(all(test, target_arch = "aarch64"))]
mod tests {
    use super::*;

    /// What a PC takes several instructions for comes out as an ARM's one does.
    #[test]
    fn both_ways_come_out_the_same() {
        let mut dice = 0x9E37_79B9_7F4A_7C15u64;
        let mut roll = || {
            dice ^= dice << 13;
            dice ^= dice >> 7;
            dice ^= dice << 17;
            dice
        };
        let odd = [
            0u32, 1, 2, 31, 32, 33, 0x7FFF_FFFF, 0x8000_0000, 0x8000_0001, !0, 0x3EFF_FFFF, 0x3F00_0000, 0xBF00_0000, 0x3F7F_FFFF, 0x3F80_0000, 0x4B00_0000, 0x4AFF_FFFF, 0xCB00_0000, 0x4F00_0000,
            0x4EFF_FFFF, 0xCF00_0000, 0xCF00_0001, 0x4F80_0000, 0x4F7F_FFFF, 0x7F80_0000, 0xFF80_0000, 0x7FC0_0000, 0x4020_0000, 0x4060_0000, 0xC020_0000, 0x0000_FFFF, 0xFFFF_0000, 0x00FF_FFFF, 0x0100_0001,
        ];
        let mut number = |k: usize| match k % 3 {
            0 => odd[roll() as usize % odd.len()],
            1 => ((roll() % 2_000_001) as f32 / 1000.0 - 1000.0).to_bits(),
            _ => roll() as u32,
        };
        // SAFETY: NEON is every aarch64 processor's.
        unsafe {
            let store = |v: Four| {
                let mut out = [0u32; 4];
                _mm_storeu_si128(out.as_mut_ptr().cast(), v);
                out
            };
            for k in 0..200_000usize {
                let (x, y): ([u32; 4], [u32; 4]) = (std::array::from_fn(|l| number(k + l)), std::array::from_fn(|l| number(k / 3 + l)));
                let (a, b) = (_mm_loadu_si128(x.as_ptr().cast()), _mm_loadu_si128(y.as_ptr().cast()));
                let by = y[0] % 32;
                macro_rules! same {
                    ($($name:ident($($arg:expr),*) $float:expr;)*) => {$(
                        let (one, other) = (store(arm::$name($($arg),*)), store(plain::$name($($arg),*)));
                        for l in 0..4 {
                            let none = |v: u32| $float && f32::from_bits(v).is_nan();
                            assert!(one[l] == other[l] || none(one[l]) && none(other[l]), "{} of {:x?} and {:x?}: {:x?}, {:x?}", stringify!($name), x, y, one, other);
                        }
                    )*};
                }
                same! {
                    pick(a, b, _mm_add_epi32(a, b)) false;
                    floor(a) true; ceil(a) true; trunc(a) true; round(a) true; round_even(a) true;
                    to_int(a) false; to_uint(a) false; from_uint(a) true;
                    mul(a, b) false; abs(a) false; imin(a, b) false; imax(a, b) false;
                    ugt(a, b) false; uge(a, b) false; ige(a, b) false; umin(a, b) false; umax(a, b) false;
                    left(a, by) false; right(a, by) false; right_signed(a, by) false;
                    left_by(a, b) false; right_by(a, b) false; right_signed_by(a, b) false;
                }
                let small = bits(_mm_and_ps(_mm_cmplt_ps(_mm_andnot_ps(of_floats(-0.0), f(a)), of_floats(2e9)), f(a)));
                assert_eq!(store(arm::cut(small)), store(plain::cut(small)));
                let masks = [a, b, _mm_xor_si128(a, b), _mm_and_si128(a, b)].map(|v| _mm_cmpgt_epi32(v, _mm_setzero_si128()));
                assert_eq!(arm::bits_of(masks), plain::bits_of(masks));
            }
        }
    }
}
