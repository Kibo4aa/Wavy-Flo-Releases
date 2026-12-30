//! Four numbers at once. On x86-64 this is the processor's own instructions
//! (`core::arch::x86_64`), nothing added. On ARM (a Mac's processor) it is the
//! ones the core and the effect packs use, made of NEON under the same names,
//! with the same results: which of the two `min` and `max` give for no number
//! or for zeros of unlike sign, and the lowest int for what an int cannot hold.
//! (Only the sign and payload of a NaN that arithmetic makes are ARM's own.)
//!
//! An amount to shift or shuffle by is written `::<23>(x)`, which both take.
//!
//! And `at_best`, for a loop on a PC whose processor does eight at once; and `squares`,
//! which parts of a picture there are to be worked out at all.

pub mod squares;

#[cfg(target_arch = "x86_64")]
pub use core::arch::x86_64::*;

#[cfg(target_arch = "aarch64")]
pub use arm::*;

/// `f`, made a second time for the processors of a PC that work on eight numbers
/// at once (AVX2: nearly every one since 2015) and run that way on those: a loop
/// in it goes up to twice as fast, `floor` and `round` are an instruction and not
/// a call, and every number comes out the same to the last bit. (Nothing is
/// multiplied and added in one go: that rounds once where the others round twice.)
///
/// Write `f` in the call with `#[inline(always)]` before it, and the same before
/// the small functions its loop calls: `at_best(#[inline(always)] || { ... })`. As
/// `f` is called from two places the compiler otherwise leaves a long one where it
/// is, made once, the slower way -- the second one is then no more than a call to it.
#[inline(always)]
pub fn at_best<R>(f: impl FnOnce() -> R) -> R {
    #[cfg(target_arch = "x86_64")]
    {
        #[target_feature(enable = "avx2,bmi1,bmi2,lzcnt,popcnt,f16c,movbe")]
        unsafe fn wide<R>(f: impl FnOnce() -> R) -> R {
            f()
        }
        if eight_at_once() {
            // SAFETY: the processor has what it is made for.
            return unsafe { wide(f) };
        }
    }
    f()
}

/// The sum of the four numbers of each of these, one after another.
#[inline(always)]
pub fn sums_of(a: __m128, b: __m128, c: __m128, d: __m128) -> __m128 {
    #[cfg(target_arch = "aarch64")]
    // SAFETY: NEON is every aarch64 processor's.
    unsafe {
        use core::arch::aarch64::vpaddq_f32;
        vpaddq_f32(vpaddq_f32(a, b), vpaddq_f32(c, d))
    }
    #[cfg(target_arch = "x86_64")]
    // SAFETY: SSE2 is every x86-64 processor's.
    unsafe {
        // (Neighbours first, as NEON has it: in another order they round otherwise.)
        let ab = _mm_add_ps(_mm_shuffle_ps::<0x88>(a, b), _mm_shuffle_ps::<0xDD>(a, b));
        let cd = _mm_add_ps(_mm_shuffle_ps::<0x88>(c, d), _mm_shuffle_ps::<0xDD>(c, d));
        _mm_add_ps(_mm_shuffle_ps::<0x88>(ab, cd), _mm_shuffle_ps::<0xDD>(ab, cd))
    }
}

/// The whole part of numbers that an int can hold (none so large that it could not, and
/// all of them numbers): `_mm_cvttps_epi32` has to see to those besides, which on ARM
/// takes it six instructions more.
#[inline(always)]
pub fn whole_of(a: __m128) -> __m128i {
    #[cfg(target_arch = "aarch64")]
    // SAFETY: NEON is every aarch64 processor's.
    unsafe {
        core::arch::aarch64::vcvtq_s32_f32(a)
    }
    #[cfg(target_arch = "x86_64")]
    // SAFETY: SSE2 is every x86-64 processor's.
    unsafe {
        _mm_cvttps_epi32(a)
    }
}

/// The lesser of each two and the greater. (All of them numbers; and of two noughts of
/// unlike sign, either.)
#[inline(always)]
pub fn in_order(a: __m128, b: __m128) -> (__m128, __m128) {
    #[cfg(target_arch = "aarch64")]
    // SAFETY: as above.
    unsafe {
        use core::arch::aarch64::{vmaxq_f32, vminq_f32};
        (vminq_f32(a, b), vmaxq_f32(a, b))
    }
    #[cfg(target_arch = "x86_64")]
    // SAFETY: as above.
    unsafe {
        (_mm_min_ps(a, b), _mm_max_ps(a, b))
    }
}

/// Whether no bit of it is set.
#[inline(always)]
pub fn is_nought(a: __m128) -> bool {
    #[cfg(target_arch = "aarch64")]
    // SAFETY: as above.
    unsafe {
        use core::arch::aarch64::{vmaxvq_u32, vreinterpretq_u32_f32};
        vmaxvq_u32(vreinterpretq_u32_f32(a)) == 0
    }
    #[cfg(target_arch = "x86_64")]
    // SAFETY: as above.
    unsafe {
        _mm_movemask_epi8(_mm_cmpeq_epi32(_mm_castps_si128(a), _mm_setzero_si128())) == 0xffff
    }
}

/// Whether the processor has what `at_best` makes things a second time for.
#[cfg(target_arch = "x86_64")]
#[inline(always)]
pub fn eight_at_once() -> bool {
    use std::sync::atomic::{AtomicU8, Ordering::Relaxed};
    static KNOWN: AtomicU8 = AtomicU8::new(0);
    #[cold]
    fn look() -> bool {
        let there = std::arch::is_x86_feature_detected!("avx2")
            && std::arch::is_x86_feature_detected!("bmi1")
            && std::arch::is_x86_feature_detected!("bmi2")
            && std::arch::is_x86_feature_detected!("lzcnt")
            && std::arch::is_x86_feature_detected!("popcnt")
            && std::arch::is_x86_feature_detected!("f16c")
            && std::arch::is_x86_feature_detected!("movbe")
            && std::env::var_os("WAVY_FLO_PLAIN").is_none();
        KNOWN.store(1 + u8::from(there), Relaxed);
        there
    }
    match KNOWN.load(Relaxed) {
        0 => look(),
        known => known == 2,
    }
}

#[cfg(target_arch = "aarch64")]
#[allow(non_camel_case_types, non_snake_case, clippy::missing_safety_doc)]
mod arm {
    use core::arch::aarch64::*;

    pub type __m128 = float32x4_t;
    pub type __m128d = float64x2_t;
    pub type __m128i = int32x4_t;

    // NEON is every aarch64 processor's: the blocks below need nothing more.
    // Those that take a pointer are the caller's to answer for.

    #[inline(always)]
    fn bits(a: __m128) -> uint32x4_t {
        unsafe { vreinterpretq_u32_f32(a) }
    }
    #[inline(always)]
    fn floats(a: uint32x4_t) -> __m128 {
        unsafe { vreinterpretq_f32_u32(a) }
    }
    #[inline(always)]
    fn unsigned(a: __m128i) -> uint32x4_t {
        unsafe { vreinterpretq_u32_s32(a) }
    }
    #[inline(always)]
    fn signed(a: uint32x4_t) -> __m128i {
        unsafe { vreinterpretq_s32_u32(a) }
    }

    // ---- floats: made, read, written ----
    #[inline(always)]
    pub fn _mm_set1_ps(a: f32) -> __m128 {
        unsafe { vdupq_n_f32(a) }
    }
    #[inline(always)]
    pub fn _mm_setzero_ps() -> __m128 {
        _mm_set1_ps(0.0)
    }
    #[inline(always)]
    pub fn _mm_setr_ps(a: f32, b: f32, c: f32, d: f32) -> __m128 {
        unsafe { vld1q_f32([a, b, c, d].as_ptr()) }
    }
    #[inline(always)]
    pub fn _mm_set_ss(a: f32) -> __m128 {
        _mm_setr_ps(a, 0.0, 0.0, 0.0)
    }
    #[inline(always)]
    pub fn _mm_set_sd(a: f64) -> __m128d {
        unsafe { vld1q_f64([a, 0.0].as_ptr()) }
    }
    #[inline(always)]
    pub fn _mm_setr_pd(a: f64, b: f64) -> __m128d {
        unsafe { vld1q_f64([a, b].as_ptr()) }
    }
    #[inline(always)]
    pub fn _mm_set1_pd(a: f64) -> __m128d {
        unsafe { vdupq_n_f64(a) }
    }
    #[inline(always)]
    pub fn _mm_add_pd(a: __m128d, b: __m128d) -> __m128d {
        unsafe { vaddq_f64(a, b) }
    }
    #[inline(always)]
    pub fn _mm_sub_pd(a: __m128d, b: __m128d) -> __m128d {
        unsafe { vsubq_f64(a, b) }
    }
    #[inline(always)]
    pub unsafe fn _mm_storeu_pd(p: *mut f64, a: __m128d) {
        vst1q_f64(p, a)
    }
    #[inline(always)]
    pub unsafe fn _mm_loadu_ps(p: *const f32) -> __m128 {
        vld1q_f32(p)
    }
    #[inline(always)]
    pub unsafe fn _mm_storeu_ps(p: *mut f32, a: __m128) {
        vst1q_f32(p, a)
    }
    #[inline(always)]
    pub fn _mm_cvtss_f32(a: __m128) -> f32 {
        unsafe { vgetq_lane_f32::<0>(a) }
    }

    // ---- floats: sums ----
    #[inline(always)]
    pub fn _mm_add_ps(a: __m128, b: __m128) -> __m128 {
        unsafe { vaddq_f32(a, b) }
    }
    #[inline(always)]
    pub fn _mm_sub_ps(a: __m128, b: __m128) -> __m128 {
        unsafe { vsubq_f32(a, b) }
    }
    #[inline(always)]
    pub fn _mm_mul_ps(a: __m128, b: __m128) -> __m128 {
        unsafe { vmulq_f32(a, b) }
    }
    #[inline(always)]
    pub fn _mm_div_ps(a: __m128, b: __m128) -> __m128 {
        unsafe { vdivq_f32(a, b) }
    }
    #[inline(always)]
    pub fn _mm_sqrt_ps(a: __m128) -> __m128 {
        unsafe { vsqrtq_f32(a) }
    }
    /// a < b ? a : b, so the second where either is no number.
    #[inline(always)]
    pub fn _mm_min_ps(a: __m128, b: __m128) -> __m128 {
        unsafe { vbslq_f32(vcltq_f32(a, b), a, b) }
    }
    /// a > b ? a : b, so the second where either is no number.
    #[inline(always)]
    pub fn _mm_max_ps(a: __m128, b: __m128) -> __m128 {
        unsafe { vbslq_f32(vcgtq_f32(a, b), a, b) }
    }
    /// The first lane of `b`, the rest of `a`.
    #[inline(always)]
    fn first_of(a: __m128, b: __m128) -> __m128 {
        unsafe { vcopyq_laneq_f32::<0, 0>(a, b) }
    }
    #[inline(always)]
    pub fn _mm_add_ss(a: __m128, b: __m128) -> __m128 {
        first_of(a, _mm_add_ps(a, b))
    }
    #[inline(always)]
    pub fn _mm_min_ss(a: __m128, b: __m128) -> __m128 {
        first_of(a, _mm_min_ps(a, b))
    }

    // ---- floats: compared, and their bits ----
    #[inline(always)]
    fn not(a: uint32x4_t) -> uint32x4_t {
        unsafe { vmvnq_u32(a) }
    }
    #[inline(always)]
    pub fn _mm_cmpeq_ps(a: __m128, b: __m128) -> __m128 {
        unsafe { floats(vceqq_f32(a, b)) }
    }
    #[inline(always)]
    pub fn _mm_cmpneq_ps(a: __m128, b: __m128) -> __m128 {
        unsafe { floats(not(vceqq_f32(a, b))) }
    }
    #[inline(always)]
    pub fn _mm_cmplt_ps(a: __m128, b: __m128) -> __m128 {
        unsafe { floats(vcltq_f32(a, b)) }
    }
    #[inline(always)]
    pub fn _mm_cmple_ps(a: __m128, b: __m128) -> __m128 {
        unsafe { floats(vcleq_f32(a, b)) }
    }
    #[inline(always)]
    pub fn _mm_cmpgt_ps(a: __m128, b: __m128) -> __m128 {
        unsafe { floats(vcgtq_f32(a, b)) }
    }
    #[inline(always)]
    pub fn _mm_cmpge_ps(a: __m128, b: __m128) -> __m128 {
        unsafe { floats(vcgeq_f32(a, b)) }
    }
    #[inline(always)]
    pub fn _mm_cmpnlt_ps(a: __m128, b: __m128) -> __m128 {
        unsafe { floats(not(vcltq_f32(a, b))) }
    }
    #[inline(always)]
    pub fn _mm_cmpnle_ps(a: __m128, b: __m128) -> __m128 {
        unsafe { floats(not(vcleq_f32(a, b))) }
    }
    #[inline(always)]
    pub fn _mm_cmpunord_ps(a: __m128, b: __m128) -> __m128 {
        unsafe { floats(not(vandq_u32(vceqq_f32(a, a), vceqq_f32(b, b)))) }
    }
    #[inline(always)]
    pub fn _mm_and_ps(a: __m128, b: __m128) -> __m128 {
        unsafe { floats(vandq_u32(bits(a), bits(b))) }
    }
    /// Not a, and b.
    #[inline(always)]
    pub fn _mm_andnot_ps(a: __m128, b: __m128) -> __m128 {
        unsafe { floats(vbicq_u32(bits(b), bits(a))) }
    }
    #[inline(always)]
    pub fn _mm_or_ps(a: __m128, b: __m128) -> __m128 {
        unsafe { floats(vorrq_u32(bits(a), bits(b))) }
    }
    #[inline(always)]
    pub fn _mm_xor_ps(a: __m128, b: __m128) -> __m128 {
        unsafe { floats(veorq_u32(bits(a), bits(b))) }
    }
    #[inline(always)]
    pub fn _mm_movemask_ps(a: __m128) -> i32 {
        unsafe {
            let place = vld1q_s32([0, 1, 2, 3].as_ptr());
            vaddvq_u32(vshlq_u32(vshrq_n_u32::<31>(bits(a)), place)) as i32
        }
    }
    #[inline(always)]
    pub fn _mm_shuffle_ps<const HOW: i32>(a: __m128, b: __m128) -> __m128 {
        let (mut x, mut y) = ([0f32; 4], [0f32; 4]);
        unsafe {
            vst1q_f32(x.as_mut_ptr(), a);
            vst1q_f32(y.as_mut_ptr(), b);
        }
        let at = |k: i32| ((HOW >> (2 * k)) & 3) as usize;
        _mm_setr_ps(x[at(0)], x[at(1)], y[at(2)], y[at(3)])
    }
    #[inline(always)]
    pub fn _MM_TRANSPOSE4_PS(r0: &mut __m128, r1: &mut __m128, r2: &mut __m128, r3: &mut __m128) {
        unsafe {
            let (a, b) = (vzip1q_f32(*r0, *r2), vzip2q_f32(*r0, *r2));
            let (c, d) = (vzip1q_f32(*r1, *r3), vzip2q_f32(*r1, *r3));
            (*r0, *r1) = (vzip1q_f32(a, c), vzip2q_f32(a, c));
            (*r2, *r3) = (vzip1q_f32(b, d), vzip2q_f32(b, d));
        }
    }

    // ---- between floats and ints ----
    #[inline(always)]
    pub fn _mm_castps_si128(a: __m128) -> __m128i {
        unsafe { vreinterpretq_s32_f32(a) }
    }
    #[inline(always)]
    pub fn _mm_castsi128_ps(a: __m128i) -> __m128 {
        unsafe { vreinterpretq_f32_s32(a) }
    }
    #[inline(always)]
    pub fn _mm_cvtepi32_ps(a: __m128i) -> __m128 {
        unsafe { vcvtq_f32_s32(a) }
    }
    /// `whole` where an int holds `a`, the lowest int elsewhere.
    #[inline(always)]
    fn held(a: __m128, whole: __m128i) -> __m128i {
        unsafe {
            let inside = vandq_u32(vcgeq_f32(a, vdupq_n_f32(-2_147_483_648.0)), vcltq_f32(a, vdupq_n_f32(2_147_483_648.0)));
            vbslq_s32(inside, whole, vdupq_n_s32(i32::MIN))
        }
    }
    /// Cut towards zero.
    #[inline(always)]
    pub fn _mm_cvttps_epi32(a: __m128) -> __m128i {
        unsafe { held(a, vcvtq_s32_f32(a)) }
    }
    /// To the nearest, halves to the even one.
    #[inline(always)]
    pub fn _mm_cvtps_epi32(a: __m128) -> __m128i {
        unsafe { held(a, vcvtnq_s32_f32(a)) }
    }
    #[inline(always)]
    pub fn _mm_cvttss_si32(a: __m128) -> i32 {
        _mm_cvtsi128_si32(_mm_cvttps_epi32(a))
    }
    #[inline(always)]
    pub fn _mm_cvttsd_si32(a: __m128d) -> i32 {
        let v = unsafe { vgetq_lane_f64::<0>(a) };
        if v > -2_147_483_649.0 && v < 2_147_483_648.0 { v as i32 } else { i32::MIN }
    }
    #[inline(always)]
    pub fn _mm_cvttsd_si64(a: __m128d) -> i64 {
        let v = unsafe { vgetq_lane_f64::<0>(a) };
        if v >= -9_223_372_036_854_775_808.0 && v < 9_223_372_036_854_775_808.0 { v as i64 } else { i64::MIN }
    }

    // ---- ints ----
    #[inline(always)]
    pub fn _mm_set1_epi32(a: i32) -> __m128i {
        unsafe { vdupq_n_s32(a) }
    }
    #[inline(always)]
    pub fn _mm_setzero_si128() -> __m128i {
        _mm_set1_epi32(0)
    }
    #[inline(always)]
    pub fn _mm_setr_epi32(a: i32, b: i32, c: i32, d: i32) -> __m128i {
        unsafe { vld1q_s32([a, b, c, d].as_ptr()) }
    }
    #[inline(always)]
    pub fn _mm_cvtsi32_si128(a: i32) -> __m128i {
        _mm_setr_epi32(a, 0, 0, 0)
    }
    #[inline(always)]
    pub fn _mm_cvtsi128_si32(a: __m128i) -> i32 {
        unsafe { vgetq_lane_s32::<0>(a) }
    }
    #[inline(always)]
    pub unsafe fn _mm_loadu_si128(p: *const __m128i) -> __m128i {
        vreinterpretq_s32_u8(vld1q_u8(p.cast()))
    }
    /// Eight bytes, and noughts after them.
    #[inline(always)]
    pub unsafe fn _mm_loadl_epi64(p: *const __m128i) -> __m128i {
        vreinterpretq_s32_u8(vcombine_u8(vld1_u8(p.cast()), vdup_n_u8(0)))
    }
    #[inline(always)]
    pub unsafe fn _mm_storeu_si128(p: *mut __m128i, a: __m128i) {
        vst1q_u8(p.cast(), vreinterpretq_u8_s32(a))
    }
    #[inline(always)]
    pub fn _mm_add_epi32(a: __m128i, b: __m128i) -> __m128i {
        unsafe { vaddq_s32(a, b) }
    }
    #[inline(always)]
    pub fn _mm_sub_epi32(a: __m128i, b: __m128i) -> __m128i {
        unsafe { vsubq_s32(a, b) }
    }
    /// Eight sums of 16 bits, each coming round where it does not fit.
    #[inline(always)]
    pub fn _mm_add_epi16(a: __m128i, b: __m128i) -> __m128i {
        unsafe { vreinterpretq_s32_u16(vaddq_u16(vreinterpretq_u16_s32(a), vreinterpretq_u16_s32(b))) }
    }
    /// The smaller of each two of eight numbers of 16 bits with a sign.
    #[inline(always)]
    pub fn _mm_min_epi16(a: __m128i, b: __m128i) -> __m128i {
        unsafe { vreinterpretq_s32_s16(vminq_s16(vreinterpretq_s16_s32(a), vreinterpretq_s16_s32(b))) }
    }
    /// Eight differences of 16 bits without a sign, none below nought.
    #[inline(always)]
    pub fn _mm_subs_epu16(a: __m128i, b: __m128i) -> __m128i {
        unsafe { vreinterpretq_s32_u16(vqsubq_u16(vreinterpretq_u16_s32(a), vreinterpretq_u16_s32(b))) }
    }
    /// The first and third ints multiplied, 64 bits each.
    #[inline(always)]
    pub fn _mm_mul_epu32(a: __m128i, b: __m128i) -> __m128i {
        unsafe {
            let low = |x: __m128i| vmovn_u64(vreinterpretq_u64_s32(x));
            vreinterpretq_s32_u64(vmull_u32(low(a), low(b)))
        }
    }
    #[inline(always)]
    pub fn _mm_and_si128(a: __m128i, b: __m128i) -> __m128i {
        unsafe { vandq_s32(a, b) }
    }
    /// Not a, and b.
    #[inline(always)]
    pub fn _mm_andnot_si128(a: __m128i, b: __m128i) -> __m128i {
        unsafe { vbicq_s32(b, a) }
    }
    #[inline(always)]
    pub fn _mm_or_si128(a: __m128i, b: __m128i) -> __m128i {
        unsafe { vorrq_s32(a, b) }
    }
    #[inline(always)]
    pub fn _mm_xor_si128(a: __m128i, b: __m128i) -> __m128i {
        unsafe { veorq_s32(a, b) }
    }
    #[inline(always)]
    pub fn _mm_cmpeq_epi32(a: __m128i, b: __m128i) -> __m128i {
        unsafe { signed(vceqq_s32(a, b)) }
    }
    #[inline(always)]
    pub fn _mm_cmpgt_epi32(a: __m128i, b: __m128i) -> __m128i {
        unsafe { signed(vcgtq_s32(a, b)) }
    }
    #[inline(always)]
    pub fn _mm_cmplt_epi32(a: __m128i, b: __m128i) -> __m128i {
        unsafe { signed(vcltq_s32(a, b)) }
    }
    #[inline(always)]
    pub fn _mm_slli_epi32<const BY: i32>(a: __m128i) -> __m128i {
        if BY as u32 > 31 { _mm_setzero_si128() } else { unsafe { vshlq_s32(a, vdupq_n_s32(BY)) } }
    }
    #[inline(always)]
    pub fn _mm_srli_epi32<const BY: i32>(a: __m128i) -> __m128i {
        if BY as u32 > 31 { _mm_setzero_si128() } else { unsafe { signed(vshlq_u32(unsigned(a), vdupq_n_s32(-BY))) } }
    }
    #[inline(always)]
    pub fn _mm_srli_epi64<const BY: i32>(a: __m128i) -> __m128i {
        if BY as u32 > 63 {
            return _mm_setzero_si128();
        }
        unsafe { vreinterpretq_s32_u64(vshlq_u64(vreinterpretq_u64_s32(a), vdupq_n_s64(-i64::from(BY)))) }
    }
    /// How far a register says to shift: its first 64 bits.
    #[inline(always)]
    fn amount(by: __m128i) -> u64 {
        unsafe { vgetq_lane_u64::<0>(vreinterpretq_u64_s32(by)) }
    }
    #[inline(always)]
    pub fn _mm_sll_epi32(a: __m128i, by: __m128i) -> __m128i {
        let by = amount(by);
        if by > 31 { _mm_setzero_si128() } else { unsafe { vshlq_s32(a, vdupq_n_s32(by as i32)) } }
    }
    #[inline(always)]
    pub fn _mm_srl_epi32(a: __m128i, by: __m128i) -> __m128i {
        let by = amount(by);
        if by > 31 { _mm_setzero_si128() } else { unsafe { signed(vshlq_u32(unsigned(a), vdupq_n_s32(-(by as i32)))) } }
    }
    #[inline(always)]
    pub fn _mm_sra_epi32(a: __m128i, by: __m128i) -> __m128i {
        let by = amount(by).min(31);
        unsafe { vshlq_s32(a, vdupq_n_s32(-(by as i32))) }
    }
    #[inline(always)]
    pub fn _mm_shuffle_epi32<const HOW: i32>(a: __m128i) -> __m128i {
        let mut x = [0i32; 4];
        unsafe { vst1q_s32(x.as_mut_ptr(), a) };
        let at = |k: i32| x[((HOW >> (2 * k)) & 3) as usize];
        _mm_setr_epi32(at(0), at(1), at(2), at(3))
    }
    #[inline(always)]
    pub fn _mm_unpacklo_epi32(a: __m128i, b: __m128i) -> __m128i {
        unsafe { vzip1q_s32(a, b) }
    }
    #[inline(always)]
    pub fn _mm_unpackhi_epi32(a: __m128i, b: __m128i) -> __m128i {
        unsafe { vzip2q_s32(a, b) }
    }
    /// The first eight bytes of each, one of `a`'s and one of `b`'s by turns.
    #[inline(always)]
    pub fn _mm_unpacklo_epi8(a: __m128i, b: __m128i) -> __m128i {
        unsafe { vreinterpretq_s32_u8(vzip1q_u8(vreinterpretq_u8_s32(a), vreinterpretq_u8_s32(b))) }
    }
    /// The last eight.
    #[inline(always)]
    pub fn _mm_unpackhi_epi8(a: __m128i, b: __m128i) -> __m128i {
        unsafe { vreinterpretq_s32_u8(vzip2q_u8(vreinterpretq_u8_s32(a), vreinterpretq_u8_s32(b))) }
    }
    /// The first four pairs of bytes of each, by turns.
    #[inline(always)]
    pub fn _mm_unpacklo_epi16(a: __m128i, b: __m128i) -> __m128i {
        unsafe { vreinterpretq_s32_u16(vzip1q_u16(vreinterpretq_u16_s32(a), vreinterpretq_u16_s32(b))) }
    }
    /// The last four.
    #[inline(always)]
    pub fn _mm_unpackhi_epi16(a: __m128i, b: __m128i) -> __m128i {
        unsafe { vreinterpretq_s32_u16(vzip2q_u16(vreinterpretq_u16_s32(a), vreinterpretq_u16_s32(b))) }
    }
    /// `a`'s ints and then `b`'s in 16 bits, the nearest there is of one that does not fit.
    #[inline(always)]
    pub fn _mm_packs_epi32(a: __m128i, b: __m128i) -> __m128i {
        unsafe { vreinterpretq_s32_s16(vcombine_s16(vqmovn_s32(a), vqmovn_s32(b))) }
    }
    /// The same from 16 bits to bytes, none below nought.
    #[inline(always)]
    pub fn _mm_packus_epi16(a: __m128i, b: __m128i) -> __m128i {
        unsafe { vreinterpretq_s32_u8(vcombine_u8(vqmovun_s16(vreinterpretq_s16_s32(a)), vqmovun_s16(vreinterpretq_s16_s32(b)))) }
    }
    #[inline(always)]
    pub fn _mm_movemask_epi8(a: __m128i) -> i32 {
        unsafe {
            let place = vld1q_s8([0, 1, 2, 3, 4, 5, 6, 7, 0, 1, 2, 3, 4, 5, 6, 7].as_ptr());
            let set = vshlq_u8(vshrq_n_u8::<7>(vreinterpretq_u8_s32(a)), place);
            i32::from(vaddv_u8(vget_low_u8(set))) | (i32::from(vaddv_u8(vget_high_u8(set))) << 8)
        }
    }
}

/// The same answers whichever processor this is run on.
#[cfg(test)]
#[allow(unused_unsafe)]
mod tests {
    use super::*;

    const N: f32 = f32::NAN;
    const I: f32 = f32::INFINITY;

    fn f(v: [f32; 4]) -> __m128 {
        unsafe { _mm_loadu_ps(v.as_ptr()) }
    }
    fn i(v: [i32; 4]) -> __m128i {
        unsafe { _mm_loadu_si128(v.as_ptr().cast()) }
    }
    fn fo(a: __m128) -> [u32; 4] {
        let mut v = [0f32; 4];
        unsafe { _mm_storeu_ps(v.as_mut_ptr(), a) };
        v.map(f32::to_bits)
    }
    fn io(a: __m128i) -> [i32; 4] {
        let mut v = [0i32; 4];
        unsafe { _mm_storeu_si128(v.as_mut_ptr().cast(), a) };
        v
    }
    fn b(v: [f32; 4]) -> [u32; 4] {
        v.map(f32::to_bits)
    }

    #[test]
    fn sums_of_four_and_whether_anything_is_there() {
        let sums = sums_of(f([1.0, 2.0, 4.0, 8.0]), f([0.5, 0.25, 0.0, -1.0]), f([-3.0, 3.0, -7.0, 7.0]), f([1e6, 1.0, 2.0, 3.0]));
        assert_eq!(fo(sums), b([15.0, -0.25, 0.0, 1_000_006.0]));
        // Neighbours first, on every processor: (1e8 - 1e8) + (1 + 1), and not (1e8 + 1)
        // + (1 - 1e8), which has lost both ones.
        let one = f([1e8, -1e8, 1.0, 1.0]);
        assert_eq!(fo(sums_of(one, one, one, one)), b([2.0; 4]));
        assert!(is_nought(f([0.0; 4])));
        for k in 0..4 {
            // (The least there is, and a nought that has a sign: a bit is set.)
            for one in [f32::from_bits(1), -0.0, 1.0, N] {
                let mut v = [0.0; 4];
                v[k] = one;
                assert!(!is_nought(f(v)), "{one} at {k}");
            }
        }
    }

    #[test]
    fn whole_parts_and_two_in_order() {
        assert_eq!(io(whole_of(f([1.9, -1.9, 0.0, 2_147_483_520.0]))), [1, -1, 0, 2_147_483_520]);
        let (least, most) = in_order(f([1.0, 5.0, -I, 3.0]), f([2.0, -4.0, I, 3.0]));
        assert_eq!((fo(least), fo(most)), (b([1.0, -4.0, -I, 3.0]), b([2.0, 5.0, I, 3.0])));
    }

    #[test]
    fn min_and_max_give_the_second_for_no_number_and_equal_zeros() {
        unsafe {
            let (x, y) = (f([N, 1.0, 0.0, -0.0]), f([2.0, N, -0.0, 0.0]));
            for out in [fo(_mm_min_ps(x, y)), fo(_mm_max_ps(x, y))] {
                assert_eq!((out[0], out[2], out[3]), (2f32.to_bits(), (-0f32).to_bits(), 0));
                assert!(f32::from_bits(out[1]).is_nan());
            }
            assert_eq!(fo(_mm_min_ps(f([1.0, 5.0, -I, I]), f([2.0, 3.0, 0.0, 0.0]))), b([1.0, 3.0, -I, 0.0]));
            assert_eq!(fo(_mm_max_ps(f([1.0, 5.0, -I, I]), f([2.0, 3.0, 0.0, 0.0]))), b([2.0, 5.0, 0.0, I]));
            assert_eq!(fo(_mm_min_ss(f([4.0, 5.0, 6.0, 7.0]), f([1.0; 4]))), b([1.0, 5.0, 6.0, 7.0]));
            assert_eq!(fo(_mm_add_ss(f([4.0, 5.0, 6.0, 7.0]), f([1.0; 4]))), b([5.0, 5.0, 6.0, 7.0]));
        }
    }

    #[test]
    fn what_an_int_cannot_hold_is_the_lowest() {
        unsafe {
            assert_eq!(io(_mm_cvttps_epi32(f([N, I, -I, 2_147_483_648.0]))), [i32::MIN; 4]);
            assert_eq!(io(_mm_cvttps_epi32(f([1.9, -1.9, 2_147_483_520.0, -2_147_483_648.0]))), [1, -1, 2_147_483_520, i32::MIN]);
            assert_eq!(io(_mm_cvtps_epi32(f([0.5, 1.5, 2.5, -2.5]))), [0, 2, 2, -2]);
            assert_eq!(io(_mm_cvtps_epi32(f([N, 3e9, -3e9, -0.6]))), [i32::MIN, i32::MIN, i32::MIN, -1]);
            for (v, whole) in [(2147483647.9, i32::MAX), (2147483648.0, i32::MIN), (-2147483648.9, i32::MIN), (f64::NAN, i32::MIN), (-7.9, -7)] {
                assert_eq!(_mm_cvttsd_si32(_mm_set_sd(v)), whole, "{v}");
            }
            for (v, whole) in [(1e19, i64::MIN), (-1e19, i64::MIN), (f64::NAN, i64::MIN), (-7.9, -7), (4e15, 4_000_000_000_000_000)] {
                assert_eq!(_mm_cvttsd_si64(_mm_set_sd(v)), whole, "{v}");
            }
            assert_eq!(_mm_cvttss_si32(_mm_set_ss(-3.7)), -3);
        }
    }

    #[test]
    fn compared_with_no_number() {
        unsafe {
            let (x, y) = (f([N, 1.0, 2.0, 3.0]), f([1.0, 1.0, 3.0, 2.0]));
            let m = |a| _mm_movemask_ps(a);
            assert_eq!(m(_mm_cmpeq_ps(x, y)), 0b0010);
            assert_eq!(m(_mm_cmpneq_ps(x, y)), 0b1101);
            assert_eq!(m(_mm_cmplt_ps(x, y)), 0b0100);
            assert_eq!(m(_mm_cmple_ps(x, y)), 0b0110);
            assert_eq!(m(_mm_cmpgt_ps(x, y)), 0b1000);
            assert_eq!(m(_mm_cmpge_ps(x, y)), 0b1010);
            assert_eq!(m(_mm_cmpnlt_ps(x, y)), 0b1011);
            assert_eq!(m(_mm_cmpnle_ps(x, y)), 0b1001);
            assert_eq!(m(_mm_cmpunord_ps(x, y)), 0b0001);
            assert_eq!(m(_mm_cmpunord_ps(y, x)), 0b0001);
        }
    }

    #[test]
    fn bits_shifts_and_places() {
        unsafe {
            let (x, y) = (i([1, -2, 0x7fff_ffff, i32::MIN]), i([3, -2, 5, -1]));
            assert_eq!(io(_mm_andnot_si128(x, y)), [2, 0, 5 & !0x7fff_ffff, 0x7fff_ffff]);
            assert_eq!(fo(_mm_andnot_ps(_mm_set1_ps(-0.0), f([-1.0, 2.0, -0.0, -I]))), b([1.0, 2.0, 0.0, I]));
            assert_eq!(io(_mm_xor_si128(x, y)), [2, 0, 0x7fff_fffa, 0x7fff_ffff]);
            assert_eq!(io(_mm_slli_epi32::<4>(x)), [16, -32, -16, 0]);
            assert_eq!(io(_mm_srli_epi32::<28>(x)), [0, 15, 7, 8]);
            assert_eq!(io(_mm_slli_epi32::<32>(x)), [0; 4]);
            assert_eq!(io(_mm_srli_epi64::<32>(x)), [-2, 0, i32::MIN, 0]);
            let by = |n| _mm_cvtsi32_si128(n);
            assert_eq!(io(_mm_sra_epi32(x, by(1))), [0, -1, 0x3fff_ffff, -0x4000_0000]);
            assert_eq!(io(_mm_sra_epi32(x, by(40))), [0, -1, 0, -1]);
            assert_eq!(io(_mm_srl_epi32(x, by(31))), [0, 1, 0, 1]);
            assert_eq!(io(_mm_srl_epi32(x, by(32))), [0; 4]);
            assert_eq!(io(_mm_sll_epi32(x, by(31))), [i32::MIN, 0, i32::MIN, 0]);
            assert_eq!(io(_mm_mul_epu32(i([-1, 9, 3, 9]), i([-1, 9, 5, 9]))), [1, -2, 15, 0]);
            assert_eq!(io(_mm_shuffle_epi32::<0b00_01_10_11>(i([0, 1, 2, 3]))), [3, 2, 1, 0]);
            assert_eq!(io(_mm_shuffle_epi32::<8>(i([0, 1, 2, 3]))), [0, 2, 0, 0]);
            assert_eq!(fo(_mm_shuffle_ps::<0xB1>(f([0.0, 1.0, 2.0, 3.0]), f([4.0, 5.0, 6.0, 7.0]))), b([1.0, 0.0, 7.0, 6.0]));
            assert_eq!(io(_mm_unpacklo_epi32(i([0, 1, 2, 3]), i([4, 5, 6, 7]))), [0, 4, 1, 5]);
            assert_eq!(_mm_movemask_epi8(i([0x80, 0x8000_0000u32 as i32, 0, -1])), 0b1111_0000_1000_0001);
            let (x, y) = (i([0x0403_0201, 0x0807_0605, 0x0c0b_0a09, 0x100f_0e0d]), i([0x2423_2221, 0x2827_2625, 0x2c2b_2a29, 0x302f_2e2d]));
            assert_eq!(io(_mm_unpacklo_epi8(x, y)), [0x2202_2101, 0x2404_2303, 0x2606_2505, 0x2808_2707]);
            assert_eq!(io(_mm_unpackhi_epi8(x, y)), [0x2a0a_2909, 0x2c0c_2b0b, 0x2e0e_2d0d, 0x3010_2f0f]);
            assert_eq!(io(_mm_unpacklo_epi16(x, y)), [0x2221_0201, 0x2423_0403, 0x2625_0605, 0x2827_0807]);
            assert_eq!(io(_mm_unpackhi_epi16(x, y)), [0x2a29_0a09, 0x2c2b_0c0b, 0x2e2d_0e0d, 0x302f_100f]);
            assert_eq!(io(_mm_loadl_epi64([7i32, 8, 9, 10].as_ptr().cast())), [7, 8, 0, 0]);
            // What does not fit is the nearest that does.
            assert_eq!(io(_mm_add_epi16(i([0x0001_ffff, 0, 0x7fff_8000, 5]), i([0x0002_0001, 7, 0x0001_8001, -1]))), [0x0003_0000, 7, 0x8000_0001u32 as i32, 0xffff_0004u32 as i32]);
            assert_eq!(io(_mm_subs_epu16(i([0x0001_ffff, 0, 0x7fff_8000, 5]), i([0x0002_0001, 7, 0x0001_8001, 4]))), [0xfffe, 0, 0x7ffe_0000, 1]);
            assert_eq!(io(_mm_min_epi16(i([0x0001_ffff, 0, 0x7fff_8000u32 as i32, 5]), i([0x0002_0001, 7, 0x0001_8001u32 as i32, -1]))), [0x0001_ffff, 0, 0x0001_8000, -1]);
            assert_eq!(io(_mm_unpackhi_epi32(i([1, 2, 3, 4]), i([5, 6, 7, 8]))), [3, 7, 4, 8]);
            let sixteen = _mm_packs_epi32(i([1, -1, 70_000, -70_000]), i([32_767, -32_768, 256, 255]));
            assert_eq!(io(sixteen), [0xffff_0001u32 as i32, 0x8000_7fffu32 as i32, 0x8000_7fffu32 as i32, 0x00ff_0100]);
            assert_eq!(io(_mm_packus_epi16(sixteen, i([0x0002_0003, 0, 0, 0]))), [0x00ff_0001, 0xffff_00ffu32 as i32, 0x0000_0203, 0]);
            let mut r = [[0.0, 1.0, 2.0, 3.0], [4.0, 5.0, 6.0, 7.0], [8.0, 9.0, 10.0, 11.0], [12.0, 13.0, 14.0, 15.0]].map(f);
            let [r0, r1, r2, r3] = &mut r;
            _MM_TRANSPOSE4_PS(r0, r1, r2, r3);
            assert_eq!(r.map(fo), [[0.0, 4.0, 8.0, 12.0], [1.0, 5.0, 9.0, 13.0], [2.0, 6.0, 10.0, 14.0], [3.0, 7.0, 11.0, 15.0]].map(b));
        }
    }
}
