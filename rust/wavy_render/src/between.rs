//! A picture read between its pixels, several of the frame's at a time: eight
//! with AVX2, four with NEON. What is read is laid on a frame, or added at once
//! to the sums a shutter's moments come to (places.rs) -- those of a picture
//! that moves are most of what it costs, and each was laid on a clear strip
//! first, gone over again to be added and once more to be cleared.
//!
//! The sums are the plain loop's (lay.rs's interpolate_256 and byte_mul), so the
//! same pixels come out.
//!
//! Every pair of neighbours is a read of its own, eight bytes. (A gather does
//! that in one instruction, but since the tenth generation's were mended in 2023
//! Intel's processors take many times as long over it.)

/// Where a row of the frame reads a picture through an affine transform: u and v
/// as x moves (step and start), x the middle of a pixel.
#[derive(Clone, Copy)]
pub(crate) struct Along {
    pub(crate) u: (f32, f32),
    pub(crate) v: (f32, f32),
}

impl Along {
    #[inline(always)]
    pub(crate) fn place(&self, x: usize) -> (f32, f32) {
        let t = x as f32 + 0.5;
        (self.u.0 * t + self.u.1, self.v.0 * t + self.v.1)
    }

    /// The pixels of `from..to` read between four that all lie in a picture whose
    /// last column and row are `last`: one stretch, since u and v each go one way.
    fn inner(&self, last: (i32, i32), from: usize, to: usize) -> (usize, usize) {
        let inside = |x: usize| {
            let (u, v) = self.place(x);
            let (u, v) = ((u - 0.5).floor(), (v - 0.5).floor());
            u >= 0.0 && u < last.0 as f32 && v >= 0.0 && v < last.1 as f32
        };
        // Nearly where; then to the pixel.
        let mut span = (from as f32, to as f32 + 1.0);
        for ((step, start), last) in [(self.u, last.0), (self.v, last.1)] {
            if step.abs() < 1e-12 {
                continue;
            }
            let (a, b) = ((0.5 - start) / step, (last as f32 + 0.5 - start) / step);
            span = (span.0.max(a.min(b)), span.1.min(a.max(b)));
        }
        let (mut a, mut b) = (((span.0 - 0.5).ceil().max(0.0) as usize).clamp(from, to), ((span.1 - 0.5).ceil().max(0.0) as usize).clamp(from, to));
        if a >= b {
            return (to, to);
        }
        while a < b && !inside(a) {
            a += 1;
        }
        while b > a && !inside(b - 1) {
            b -= 1;
        }
        (a, b)
    }
}

/// Where a row of the frame reads a picture through a projection: u, v and w as x
/// moves (step and start), and -- where a corner of the picture lies behind the
/// eye -- the forward projection's last row, to keep only points in front.
pub(crate) struct Through {
    pub(crate) u: (f64, f64),
    pub(crate) v: (f64, f64),
    pub(crate) w: (f64, f64),
    pub(crate) front: Option<(f64, f64, f64)>,
}

impl Through {
    /// w goes one way along the row: never nought between two of the same sign.
    fn one_side(&self, from: usize, to: usize) -> bool {
        let at = |x: usize| self.w.0 * (x as f64 + 0.5) + self.w.1;
        let (first, last) = (at(from), at(to));
        let far = |w: f64| w.abs() >= 1e-12 && w.is_finite();
        far(first) && far(last) && (first > 0.0) == (last > 0.0)
    }
}

/// The columns of a picture that is not turned, read alike by every row of the
/// frame: worked out once for them all.
pub(crate) struct Columns {
    /// The frame's first of them, and those read inside the picture.
    from: usize,
    inner: (usize, usize),
    at: Vec<u32>,
    weights: Vec<now::Weight>,
}

impl Columns {
    /// Those from `from` to `to`, for a picture `sw` pixels wide.
    pub(crate) fn of(u: (f32, f32), sw: usize, from: usize, to: usize) -> Columns {
        let along = Along { u, v: (0.0, 1.0) };
        let inner = along.inner((sw as i32 - 1, 8), from, to);
        let mut all = Columns { from, inner, at: Vec::with_capacity(to - from), weights: Vec::with_capacity(to - from) };
        for x in from..to {
            let fu = along.place(x).0 - 0.5;
            let iu = fu.floor();
            all.at.push(iu.max(0.0) as u32);
            all.weights.push(now::weight((((fu - iu) * 256.0) as u32).min(255)));
        }
        all
    }
}

/// What becomes of the pixels read.
pub(crate) trait End {
    /// Those of a row from pixel `x` on: `now::MANY` of them.
    ///
    /// # Safety
    /// The row has them, and the processor the instructions.
    unsafe fn take(&mut self, x: usize, read: now::Read);
}

/// Laid over what a row of the frame holds, at an opacity (0 to 255). A channel
/// brighter than its alpha stops at full where `HELD`, and runs over where not.
pub(crate) struct Laid<'a, const HELD: bool> {
    pub(crate) row: &'a mut [u32],
    pub(crate) opacity: u32,
}

impl<const HELD: bool> End for Laid<'_, HELD> {
    #[inline(always)]
    unsafe fn take(&mut self, x: usize, read: now::Read) {
        debug_assert!(x + now::MANY <= self.row.len());
        read.lay::<HELD>(self.row.as_mut_ptr().add(x), self.opacity);
    }
}

/// Added to a row's sums, at a fade (0 to 255).
pub(crate) struct Added<'a> {
    pub(crate) sums: &'a mut [u16],
    pub(crate) fade: u32,
}

impl End for Added<'_> {
    #[inline(always)]
    unsafe fn take(&mut self, x: usize, read: now::Read) {
        debug_assert!((x + now::MANY) * 4 <= self.sums.len());
        read.add(self.sums.as_mut_ptr().add(x * 4), self.fade);
    }
}

/// A picture's words, `sw` to a row, its last column and row.
#[derive(Clone, Copy)]
pub(crate) struct Words<'a> {
    pub(crate) src: &'a [u32],
    pub(crate) sw: usize,
    pub(crate) last: (i32, i32),
}

impl Words<'_> {
    /// Whether several can be read of it at a time on this processor.
    pub(crate) fn many(&self) -> bool {
        self.last.0 >= 1 && self.last.1 >= 1 && self.sw * (self.last.1 as usize + 1) < (1 << 31) && self.src.len() >= self.sw * (self.last.1 as usize + 1) && now::can()
    }

    /// The pixels `from..to` of a row read along `along` and given to `end`,
    /// MANY at a time as far as that goes; those it read. The rest, at the picture's
    /// edges and the row's end, are for the plain loop. `clear`: some of it may be
    /// clear, which is looked for.
    ///
    /// # Safety
    /// `many`, and the row `end` goes to has the pixels.
    pub(crate) unsafe fn along(&self, along: &Along, from: usize, to: usize, clear: bool, end: &mut impl End) -> (usize, usize) {
        let (a, b) = along.inner(self.last, from, to);
        let b = a + (b - a) / now::MANY * now::MANY;
        if a < b {
            now::along(self, along, a, b, clear, end);
        }
        (a, b)
    }

    /// The same through a projection, as far as they are all in front and read
    /// inside the picture. Where it stopped, and how many from there on are for the
    /// plain loop ahead of trying again.
    ///
    /// # Safety
    /// As `along`.
    pub(crate) unsafe fn through(&self, by: &Through, from: usize, to: usize, clear: bool, end: &mut impl End) -> (usize, usize) {
        if !by.one_side(from, to) {
            return (from, now::MANY.min(to - from));
        }
        now::through(self, by, from, to, clear, end)
    }

    /// The same as `along` for one that is not turned, its columns known; `v` is
    /// the row's.
    ///
    /// # Safety
    /// As `along`; the columns are this picture's.
    pub(crate) unsafe fn straight(&self, columns: &Columns, v: f32, from: usize, to: usize, clear: bool, end: &mut impl End) -> (usize, usize) {
        let fv = v - 0.5;
        let iv = fv.floor();
        let (a, b) = (from.clamp(columns.inner.0, columns.inner.1), to.clamp(columns.inner.0, columns.inner.1));
        if !(iv >= 0.0 && iv < self.last.1 as f32) || a >= b {
            return (to, to);
        }
        let b = a + (b - a) / now::MANY * now::MANY;
        if a < b {
            let row = &self.src[iv as usize * self.sw..][..self.sw * 2];
            let within = a - columns.from..b - columns.from;
            now::straight(row, self.sw, &columns.at[within.clone()], &columns.weights[within], ((fv - iv) * 256.0) as u32, a, clear, end);
        }
        (a, b)
    }
}

/// A row's bytes added to its sums at a fade (0 to 255).
pub(crate) fn add_row(sums: &mut [u16], bytes: &[u8], fade: u32) {
    if fade >= 255 {
        for (sum, &v) in sums.iter_mut().zip(bytes) {
            *sum += u16::from(v);
        }
    } else {
        let fade = fade as u16;
        for (sum, &v) in sums.iter_mut().zip(bytes) {
            let t = u16::from(v) * fade;
            *sum += (t + (t >> 8) + 0x80) >> 8;
        }
    }
}

/// Four at a time with NEON, which every ARM processor has.
#[cfg(target_arch = "aarch64")]
pub(crate) mod now {
    use std::arch::aarch64::*;

    use super::{Along, End, Through, Words};
    use crate::lay::four;

    pub(crate) const MANY: usize = 4;

    pub(crate) fn can() -> bool {
        true
    }

    /// How far between two pixels a point lies, of 256 (below that), in the four
    /// bytes of a word.
    pub(crate) type Weight = u32;

    pub(crate) fn weight(d: u32) -> Weight {
        d * 0x0101_0101
    }

    /// Four pixels, each channel 256 times over: two of them and two.
    #[derive(Clone, Copy)]
    pub(crate) struct Read(uint16x8_t, uint16x8_t);

    impl Read {
        /// x 256 + (y - x) b.
        #[inline(always)]
        unsafe fn between(x: uint8x16_t, y: uint8x16_t, b: uint8x16_t) -> Read {
            Read(
                vmlsl_u8(vmlal_u8(vshll_n_u8::<8>(vget_low_u8(x)), vget_low_u8(y), vget_low_u8(b)), vget_low_u8(x), vget_low_u8(b)),
                vmlsl_high_u8(vmlal_high_u8(vshll_high_n_u8::<8>(x), y, b), x, b),
            )
        }

        /// The pixels themselves: of each two bytes the upper, rounded.
        #[inline(always)]
        unsafe fn pixels(self) -> uint8x16_t {
            vrshrn_high_n_u16::<8>(vrshrn_n_u16::<8>(self.0), self.1)
        }

        /// Each read between the one `at` its place, the next and the two below
        /// them, `dx` and `dy` of 256 of the way. None where all are clear and
        /// that is looked for.
        ///
        /// # Safety
        /// All of those lie in the picture, `sw` to a row.
        #[inline(always)]
        pub(crate) unsafe fn at(src: *const u32, sw: usize, at: [usize; 4], dx: uint8x16_t, dy: uint8x16_t, clear: bool) -> Option<Read> {
            let p = at.map(|at| src.add(at));
            let pairs = |down: usize| {
                (vcombine_u32(vld1_u32(p[0].add(down)), vld1_u32(p[1].add(down))), vcombine_u32(vld1_u32(p[2].add(down)), vld1_u32(p[3].add(down))))
            };
            let ((a, b), (c, d)) = (pairs(0), pairs(sw));
            if clear && vmaxvq_u32(vorrq_u32(vorrq_u32(a, b), vorrq_u32(c, d))) == 0 {
                return None;
            }
            let bytes = |v: uint32x4_t| vreinterpretq_u8_u32(v);
            let top = Read::between(bytes(vuzp1q_u32(a, b)), bytes(vuzp2q_u32(a, b)), dx).pixels();
            let bottom = Read::between(bytes(vuzp1q_u32(c, d)), bytes(vuzp2q_u32(c, d)), dx).pixels();
            Some(Read::between(top, bottom, dy))
        }

        /// SourceOver: s + d (255 - sa) / 255.
        #[inline(always)]
        pub(crate) unsafe fn lay<const HELD: bool>(self, at: *mut u32, opacity: u32) {
            let mut s = self.pixels();
            if opacity < 255 {
                s = four::times(s, vdupq_n_u8(opacity as u8));
            }
            let under = four::times(vreinterpretq_u8_u32(vld1q_u32(at)), four::left(s));
            let laid = if HELD { vqaddq_u8(s, under) } else { vreinterpretq_u8_u32(vaddq_u32(vreinterpretq_u32_u8(s), vreinterpretq_u32_u8(under))) };
            vst1q_u32(at, vreinterpretq_u32_u8(laid));
        }

        #[inline(always)]
        pub(crate) unsafe fn add(self, sums: *mut u16, fade: u32) {
            let (a, b) = (vld1q_u16(sums), vld1q_u16(sums.add(8)));
            let (a, b) = if fade >= 255 {
                (vrsraq_n_u16::<8>(a, self.0), vrsraq_n_u16::<8>(b, self.1))
            } else {
                // byte_mul: t = v fade, t + t / 256, over 256 and rounded.
                let faded = |v: uint16x8_t| {
                    let t = vmulq_n_u16(vrshrq_n_u16::<8>(v), fade as u16);
                    vsraq_n_u16::<8>(t, t)
                };
                (vrsraq_n_u16::<8>(a, faded(self.0)), vrsraq_n_u16::<8>(b, faded(self.1)))
            };
            vst1q_u16(sums, a);
            vst1q_u16(sums.add(8), b);
        }
    }

    /// Each word's lowest byte in all of its bytes.
    const LOWEST: [u8; 16] = [0, 0, 0, 0, 4, 4, 4, 4, 8, 8, 8, 8, 12, 12, 12, 12];

    #[inline(always)]
    pub(crate) unsafe fn weights(d: uint32x4_t) -> uint8x16_t {
        vqtbl1q_u8(vreinterpretq_u8_u32(d), vld1q_u8(LOWEST.as_ptr()))
    }

    #[inline(always)]
    pub(crate) unsafe fn places(at: uint32x4_t) -> [usize; 4] {
        let two = vreinterpretq_u64_u32(at);
        let (one, other) = (vgetq_lane_u64::<0>(two), vgetq_lane_u64::<1>(two));
        [one as u32 as usize, (one >> 32) as usize, other as u32 as usize, (other >> 32) as usize]
    }

    pub(super) unsafe fn along(words: &Words, along: &Along, from: usize, to: usize, clear: bool, end: &mut impl End) {
        let lanes = vld1q_f32([0.0, 1.0, 2.0, 3.0].as_ptr());
        let (half, scale) = (vdupq_n_f32(0.5), vdupq_n_f32(256.0));
        let (su, bu, sv, bv) = (vdupq_n_f32(along.u.0), vdupq_n_f32(along.u.1), vdupq_n_f32(along.v.0), vdupq_n_f32(along.v.1));
        let width = vdupq_n_u32(words.sw as u32);
        let mut x = from;
        while x < to {
            // t = x + 0.5, u = su t + bu, v = sv t + bv: as the plain loop, no fused sums.
            let t = vaddq_f32(vaddq_f32(vdupq_n_f32(x as f32), lanes), half);
            let fu = vsubq_f32(vaddq_f32(vmulq_f32(su, t), bu), half);
            let fv = vsubq_f32(vaddq_f32(vmulq_f32(sv, t), bv), half);
            let (iu, iv) = (vrndmq_f32(fu), vrndmq_f32(fv));
            let at = vmlaq_u32(vcvtq_u32_f32(iu), vcvtq_u32_f32(iv), width);
            let dx = vcvtq_u32_f32(vmulq_f32(vsubq_f32(fu, iu), scale));
            let dy = vcvtq_u32_f32(vmulq_f32(vsubq_f32(fv, iv), scale));
            if let Some(read) = Read::at(words.src.as_ptr(), words.sw, places(at), weights(dx), weights(dy), clear) {
                end.take(x, read);
            }
            x += MANY;
        }
    }

    pub(super) unsafe fn through(words: &Words, by: &Through, from: usize, to: usize, clear: bool, end: &mut impl End) -> (usize, usize) {
        let pair = |(step, start): (f64, f64)| (vdupq_n_f64(step), vdupq_n_f64(start));
        let ((ua, ub), (va, vb), (wa, wb)) = (pair(by.u), pair(by.v), pair(by.w));
        let (half, one, scale) = (vdupq_n_f64(0.5), vdupq_n_f64(1.0), vdupq_n_f64(256.0));
        let (first_two, last_two) = (vld1q_f64([0.0, 1.0].as_ptr()), vld1q_f64([2.0, 3.0].as_ptr()));
        let (last_x, last_y) = (vdupq_n_u32(words.last.0 as u32), vdupq_n_u32(words.last.1 as u32));
        let width = vdupq_n_u32(words.sw as u32);
        // As the plain loop works them out, no fused sums.
        let place = |x: float64x2_t| {
            let fx = vaddq_f64(x, half);
            let back = vdivq_f64(one, vaddq_f64(vmulq_f64(wa, fx), wb));
            let u = vsubq_f64(vmulq_f64(vaddq_f64(vmulq_f64(ua, fx), ub), back), half);
            let v = vsubq_f64(vmulq_f64(vaddq_f64(vmulq_f64(va, fx), vb), back), half);
            (u, v)
        };
        // Whole numbers of two and two (all that do not fit are past every picture).
        let whole = |a: float64x2_t, b: float64x2_t| vreinterpretq_u32_s32(vqmovn_high_s64(vqmovn_s64(vcvtq_s64_f64(a)), vcvtq_s64_f64(b)));
        let mut x = from;
        while x + MANY <= to {
            let begins = vdupq_n_f64(x as f64);
            let ((u0, v0), (u1, v1)) = (place(vaddq_f64(begins, first_two)), place(vaddq_f64(begins, last_two)));
            let (fu0, fv0, fu1, fv1) = (vrndmq_f64(u0), vrndmq_f64(v0), vrndmq_f64(u1), vrndmq_f64(v1));
            let (iu, iv) = (whole(fu0, fu1), whole(fv0, fv1));
            // With the ones after them inside too (one below nought is very large).
            let mut inside = vandq_u32(vcltq_u32(iu, last_x), vcltq_u32(iv, last_y));
            if let Some((h0, h1, h2)) = by.front {
                let (h0, h1, h2) = (vdupq_n_f64(h0), vdupq_n_f64(h1), vdupq_n_f64(h2));
                let w = |u: float64x2_t, v: float64x2_t| vaddq_f64(vaddq_f64(vmulq_f64(h0, vaddq_f64(u, half)), vmulq_f64(h1, vaddq_f64(v, half))), h2);
                let front = |u, v| vcgtzq_f64(w(u, v));
                inside = vandq_u32(inside, vuzp1q_u32(vreinterpretq_u32_u64(front(u0, v0)), vreinterpretq_u32_u64(front(u1, v1))));
            }
            if vminvq_u32(inside) == 0 {
                let mut each = [0u32; MANY];
                vst1q_u32(each.as_mut_ptr(), inside);
                return (x, each.iter().rposition(|&inside| inside == 0).map_or(0, |k| k + 1));
            }
            let part = |a: float64x2_t, whole: float64x2_t| vmulq_f64(vsubq_f64(a, whole), scale);
            let dx = whole(part(u0, fu0), part(u1, fu1));
            let dy = whole(part(v0, fv0), part(v1, fv1));
            if let Some(read) = Read::at(words.src.as_ptr(), words.sw, places(vmlaq_u32(iu, iv, width)), weights(dx), weights(dy), clear) {
                end.take(x, read);
            }
            x += MANY;
        }
        (x, to - x)
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) unsafe fn straight(row: &[u32], sw: usize, at: &[u32], dx: &[Weight], dy: u32, from: usize, clear: bool, end: &mut impl End) {
        let dy = vdupq_n_u8(dy as u8);
        for (k, (at, dx)) in at.chunks_exact(MANY).zip(dx.chunks_exact(MANY)).enumerate() {
            let at = [at[0] as usize, at[1] as usize, at[2] as usize, at[3] as usize];
            let dx = vreinterpretq_u8_u32(vld1q_u32(dx.as_ptr()));
            if let Some(read) = Read::at(row.as_ptr(), sw, at, dx, dy, clear) {
                end.take(from + k * MANY, read);
            }
        }
    }
}

/// Eight at a time with AVX2.
#[cfg(target_arch = "x86_64")]
pub(crate) mod now {
    use std::arch::x86_64::*;

    use super::{Along, End, Through, Words};

    pub(crate) const MANY: usize = 8;

    pub(crate) fn can() -> bool {
        std::arch::is_x86_feature_detected!("avx2")
    }

    /// How far between two pixels a point lies, of 256 (below that): what is left
    /// of 255 and that, in bytes, for each of four channels.
    pub(crate) type Weight = u64;

    pub(crate) fn weight(d: u32) -> Weight {
        u64::from(255 * (d + 1)) * 0x0001_0001_0001_0001
    }

    /// Eight pixels, each channel 256 times over in sixteen bits: four and four.
    #[derive(Clone, Copy)]
    pub(crate) struct Read(__m256i, __m256i);

    /// Of pairs of bytes one after another, x below and y above in each sixteen
    /// bits, `weights` as Weight has them: x 256 + (y - x) d, and 128 for the upper
    /// byte to be the nearest. The bytes are taken for signed ones 128 less, which is
    /// made up for after; x once more, for what the first weight is short of 256.
    #[inline(always)]
    unsafe fn between(pairs: __m256i, weights: __m256i) -> __m256i {
        let sum = _mm256_maddubs_epi16(weights, _mm256_xor_si256(pairs, _mm256_set1_epi8(-128)));
        _mm256_add_epi16(_mm256_add_epi16(sum, _mm256_and_si256(pairs, _mm256_set1_epi16(0xff))), _mm256_set1_epi16((128u16 * 255 + 128) as i16))
    }

    /// Four pairs of pixels, each read by itself, x's channels beside y's.
    #[inline(always)]
    unsafe fn pairs(p: [*const u32; 4]) -> __m256i {
        let one = |p: *const u32| _mm256_set1_epi64x(p.cast::<i64>().read_unaligned());
        let ab = _mm256_blend_epi32::<0b1100_1100>(one(p[0]), one(p[1]));
        let cd = _mm256_blend_epi32::<0b1100_1100>(one(p[2]), one(p[3]));
        _mm256_blend_epi32::<0b1111_0000>(ab, cd)
    }

    /// Four pixels as `Read` has them.
    #[inline(always)]
    unsafe fn four(top: __m256i, bottom: __m256i, dx: __m256i, dy: __m256i) -> __m256i {
        let beside = _mm256_setr_epi8(0, 4, 1, 5, 2, 6, 3, 7, 8, 12, 9, 13, 10, 14, 11, 15, 0, 4, 1, 5, 2, 6, 3, 7, 8, 12, 9, 13, 10, 14, 11, 15);
        let (a, b) = (between(_mm256_shuffle_epi8(top, beside), dx), between(_mm256_shuffle_epi8(bottom, beside), dx));
        // The upper byte of each: the pixel read of the row above, and of the one below.
        between(_mm256_or_si256(_mm256_srli_epi16::<8>(a), _mm256_and_si256(b, _mm256_set1_epi16(0xff00u16 as i16))), dy)
    }

    /// BYTE_MUL on eight words, by a factor (0 to 255) in both halves of each.
    #[inline(always)]
    unsafe fn times(x: __m256i, a: __m256i) -> __m256i {
        let (low, half) = (_mm256_set1_epi16(0xff), _mm256_set1_epi16(0x80));
        let part = |v: __m256i| {
            let t = _mm256_mullo_epi16(v, a);
            _mm256_add_epi16(_mm256_add_epi16(t, _mm256_srli_epi16::<8>(t)), half)
        };
        let (even, odd) = (part(_mm256_and_si256(x, low)), part(_mm256_srli_epi16::<8>(x)));
        _mm256_or_si256(_mm256_srli_epi16::<8>(even), _mm256_andnot_si256(low, odd))
    }

    impl Read {
        /// Each read between the one `at` its place, the next and the two below
        /// them, by the weights `dx` and `dy` of the first four and the last. None
        /// where all are clear and that is looked for.
        ///
        /// # Safety
        /// All of those lie in the picture, `sw` to a row; the processor has AVX2.
        #[inline(always)]
        pub(crate) unsafe fn at(src: *const u32, sw: usize, at: [usize; 8], dx: [__m256i; 2], dy: [__m256i; 2], clear: bool) -> Option<Read> {
            let [a, b, c, d, e, f, g, h] = at.map(|at| src.add(at));
            let below = |p: [*const u32; 4]| p.map(|p| p.add(sw));
            let (top, bottom) = ((pairs([a, b, c, d]), pairs([e, f, g, h])), (pairs(below([a, b, c, d])), pairs(below([e, f, g, h]))));
            if clear {
                let any = _mm256_or_si256(_mm256_or_si256(top.0, top.1), _mm256_or_si256(bottom.0, bottom.1));
                if _mm256_testz_si256(any, any) != 0 {
                    return None;
                }
            }
            Some(Read(four(top.0, bottom.0, dx[0], dy[0]), four(top.1, bottom.1, dx[1], dy[1])))
        }

        /// SourceOver: s + d (255 - sa) / 255.
        #[inline(always)]
        pub(crate) unsafe fn lay<const HELD: bool>(self, at: *mut u32, opacity: u32) {
            let both = _mm256_packus_epi16(_mm256_srli_epi16::<8>(self.0), _mm256_srli_epi16::<8>(self.1));
            let mut s = _mm256_permute4x64_epi64::<0b11_01_10_00>(both);
            if opacity < 255 {
                s = times(s, _mm256_set1_epi16(opacity as i16));
            }
            let alpha = _mm256_setr_epi8(3, -1, 3, -1, 7, -1, 7, -1, 11, -1, 11, -1, 15, -1, 15, -1, 3, -1, 3, -1, 7, -1, 7, -1, 11, -1, 11, -1, 15, -1, 15, -1);
            let left = _mm256_sub_epi16(_mm256_set1_epi16(255), _mm256_shuffle_epi8(s, alpha));
            let at = at.cast::<__m256i>();
            let under = times(_mm256_loadu_si256(at), left);
            _mm256_storeu_si256(at, if HELD { _mm256_adds_epu8(s, under) } else { _mm256_add_epi32(s, under) });
        }

        #[inline(always)]
        pub(crate) unsafe fn add(self, sums: *mut u16, fade: u32) {
            for (k, v) in [self.0, self.1].into_iter().enumerate() {
                let mut v = _mm256_srli_epi16::<8>(v);
                if fade < 255 {
                    // byte_mul: t = v fade, t + t / 256, over 256 and rounded.
                    let t = _mm256_mullo_epi16(v, _mm256_set1_epi16(fade as i16));
                    v = _mm256_srli_epi16::<8>(_mm256_add_epi16(_mm256_add_epi16(t, _mm256_srli_epi16::<8>(t)), _mm256_set1_epi16(0x80)));
                }
                let at = sums.add(k * 16).cast::<__m256i>();
                _mm256_storeu_si256(at, _mm256_add_epi16(_mm256_loadu_si256(at), v));
            }
        }
    }

    /// Weights of eight, each in a word of its own (0 to 255).
    #[inline(always)]
    pub(crate) unsafe fn weights(d: __m256i) -> [__m256i; 2] {
        let one = _mm256_add_epi32(_mm256_slli_epi32::<8>(d), _mm256_sub_epi32(_mm256_set1_epi32(255), d));
        let two = _mm256_or_si256(one, _mm256_slli_epi32::<16>(one));
        [_mm256_permutevar8x32_epi32(two, _mm256_setr_epi32(0, 0, 1, 1, 2, 2, 3, 3)), _mm256_permutevar8x32_epi32(two, _mm256_setr_epi32(4, 4, 5, 5, 6, 6, 7, 7))]
    }

    #[inline(always)]
    pub(crate) unsafe fn places(at: __m256i) -> [usize; 8] {
        #[repr(align(32))]
        struct Line([u32; 8]);
        let mut words = Line([0; 8]);
        _mm256_store_si256(words.0.as_mut_ptr().cast(), at);
        words.0.map(|at| at as usize)
    }

    #[target_feature(enable = "avx2")]
    pub(super) unsafe fn along(words: &Words, along: &Along, from: usize, to: usize, clear: bool, end: &mut impl End) {
        let lanes = _mm256_setr_ps(0.0, 1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0);
        let (half, scale) = (_mm256_set1_ps(0.5), _mm256_set1_ps(256.0));
        let (su, bu, sv, bv) = (_mm256_set1_ps(along.u.0), _mm256_set1_ps(along.u.1), _mm256_set1_ps(along.v.0), _mm256_set1_ps(along.v.1));
        let width = _mm256_set1_epi32(words.sw as i32);
        let mut x = from;
        while x < to {
            // t = x + 0.5, u = su t + bu, v = sv t + bv: as the plain loop, no fused sums.
            let t = _mm256_add_ps(_mm256_add_ps(_mm256_set1_ps(x as f32), lanes), half);
            let fu = _mm256_sub_ps(_mm256_add_ps(_mm256_mul_ps(su, t), bu), half);
            let fv = _mm256_sub_ps(_mm256_add_ps(_mm256_mul_ps(sv, t), bv), half);
            let (iu, iv) = (_mm256_floor_ps(fu), _mm256_floor_ps(fv));
            let at = _mm256_add_epi32(_mm256_mullo_epi32(_mm256_cvttps_epi32(iv), width), _mm256_cvttps_epi32(iu));
            let dx = _mm256_cvttps_epi32(_mm256_mul_ps(_mm256_sub_ps(fu, iu), scale));
            let dy = _mm256_cvttps_epi32(_mm256_mul_ps(_mm256_sub_ps(fv, iv), scale));
            if let Some(read) = Read::at(words.src.as_ptr(), words.sw, places(at), weights(dx), weights(dy), clear) {
                end.take(x, read);
            }
            x += MANY;
        }
    }

    #[target_feature(enable = "avx2")]
    pub(super) unsafe fn through(words: &Words, by: &Through, from: usize, to: usize, clear: bool, end: &mut impl End) -> (usize, usize) {
        let pair = |(step, start): (f64, f64)| (_mm256_set1_pd(step), _mm256_set1_pd(start));
        let ((ua, ub), (va, vb), (wa, wb)) = (pair(by.u), pair(by.v), pair(by.w));
        let (half, one, scale) = (_mm256_set1_pd(0.5), _mm256_set1_pd(1.0), _mm256_set1_pd(256.0));
        let (first_four, last_four) = (_mm256_setr_pd(0.0, 1.0, 2.0, 3.0), _mm256_setr_pd(4.0, 5.0, 6.0, 7.0));
        let (last_x, last_y, before) = (_mm256_set1_epi32(words.last.0), _mm256_set1_epi32(words.last.1), _mm256_set1_epi32(-1));
        let width = _mm256_set1_epi32(words.sw as i32);
        // As the plain loop works them out, no fused sums.
        let place = |x: __m256d| {
            let fx = _mm256_add_pd(x, half);
            let back = _mm256_div_pd(one, _mm256_add_pd(_mm256_mul_pd(wa, fx), wb));
            let u = _mm256_sub_pd(_mm256_mul_pd(_mm256_add_pd(_mm256_mul_pd(ua, fx), ub), back), half);
            let v = _mm256_sub_pd(_mm256_mul_pd(_mm256_add_pd(_mm256_mul_pd(va, fx), vb), back), half);
            (u, v)
        };
        // Whole numbers of four and four (one that does not fit is the lowest there is).
        let whole = |a: __m256d, b: __m256d| _mm256_set_m128i(_mm256_cvttpd_epi32(b), _mm256_cvttpd_epi32(a));
        let mut x = from;
        while x + MANY <= to {
            let begins = _mm256_set1_pd(x as f64);
            let ((u0, v0), (u1, v1)) = (place(_mm256_add_pd(begins, first_four)), place(_mm256_add_pd(begins, last_four)));
            let (fu0, fv0, fu1, fv1) = (_mm256_floor_pd(u0), _mm256_floor_pd(v0), _mm256_floor_pd(u1), _mm256_floor_pd(v1));
            let (iu, iv) = (whole(fu0, fu1), whole(fv0, fv1));
            // With the ones after them inside too.
            let within = |i: __m256i, last: __m256i| _mm256_and_si256(_mm256_cmpgt_epi32(i, before), _mm256_cmpgt_epi32(last, i));
            let mut inside = _mm256_movemask_ps(_mm256_castsi256_ps(_mm256_and_si256(within(iu, last_x), within(iv, last_y)))) as u32;
            if let Some((h0, h1, h2)) = by.front {
                let (h0, h1, h2) = (_mm256_set1_pd(h0), _mm256_set1_pd(h1), _mm256_set1_pd(h2));
                let front = |u: __m256d, v: __m256d| {
                    let w = _mm256_add_pd(_mm256_add_pd(_mm256_mul_pd(h0, _mm256_add_pd(u, half)), _mm256_mul_pd(h1, _mm256_add_pd(v, half))), h2);
                    _mm256_movemask_pd(_mm256_cmp_pd::<_CMP_GT_OQ>(w, _mm256_setzero_pd())) as u32
                };
                inside &= front(u0, v0) | front(u1, v1) << 4;
            }
            if inside != 0xff {
                return (x, (u32::BITS - (!inside & 0xff).leading_zeros()) as usize);
            }
            let part = |a: __m256d, whole: __m256d| _mm256_mul_pd(_mm256_sub_pd(a, whole), scale);
            let dx = whole(part(u0, fu0), part(u1, fu1));
            let dy = whole(part(v0, fv0), part(v1, fv1));
            let at = _mm256_add_epi32(_mm256_mullo_epi32(iv, width), iu);
            if let Some(read) = Read::at(words.src.as_ptr(), words.sw, places(at), weights(dx), weights(dy), clear) {
                end.take(x, read);
            }
            x += MANY;
        }
        (x, to - x)
    }

    #[target_feature(enable = "avx2")]
    #[allow(clippy::too_many_arguments)]
    pub(super) unsafe fn straight(row: &[u32], sw: usize, at: &[u32], dx: &[Weight], dy: u32, from: usize, clear: bool, end: &mut impl End) {
        let dy = [_mm256_set1_epi64x(weight(dy) as i64); 2];
        for (k, (at, dx)) in at.chunks_exact(MANY).zip(dx.chunks_exact(MANY)).enumerate() {
            let at = [at[0], at[1], at[2], at[3], at[4], at[5], at[6], at[7]].map(|at| at as usize);
            let dx = [_mm256_loadu_si256(dx.as_ptr().cast()), _mm256_loadu_si256(dx.as_ptr().add(4).cast())];
            if let Some(read) = Read::at(row.as_ptr(), sw, at, dx, dy, clear) {
                end.take(from + k * MANY, read);
            }
        }
    }
}

/// Another processor: the plain loop alone.
#[cfg(not(any(target_arch = "aarch64", target_arch = "x86_64")))]
pub(crate) mod now {
    use super::{Along, End, Through, Words};

    pub(crate) const MANY: usize = 1;
    pub(crate) type Weight = u32;

    #[derive(Clone, Copy)]
    pub(crate) struct Read;

    impl Read {
        pub(crate) unsafe fn lay<const HELD: bool>(self, _: *mut u32, _: u32) {}
        pub(crate) unsafe fn add(self, _: *mut u16, _: u32) {}
    }

    pub(crate) fn can() -> bool {
        false
    }
    pub(crate) fn weight(d: u32) -> Weight {
        d
    }
    pub(super) unsafe fn along(_: &Words, _: &Along, _: usize, _: usize, _: bool, _: &mut impl End) {}
    pub(super) unsafe fn through(_: &Words, _: &Through, from: usize, to: usize, _: bool, _: &mut impl End) -> (usize, usize) {
        (from, to - from)
    }
    #[allow(clippy::too_many_arguments)]
    pub(super) unsafe fn straight(_: &[u32], _: usize, _: &[u32], _: &[Weight], _: u32, _: usize, _: bool, _: &mut impl End) {}
}

/// Sums of so many bytes made the bytes nearest their mean.
#[derive(Clone, Copy)]
pub(crate) struct Mean {
    count: u32,
    /// `x / count` is `(x * times) >> 16 >> down` for every sum of 2 to 128 bytes:
    /// sixteen bits a number, and so eight or sixteen of them at once.
    times: u16,
    down: u32,
}

impl Mean {
    pub(crate) fn of(count: u64) -> Mean {
        let count = count.clamp(1, 257) as u32;
        if !(2..=128).contains(&count) {
            return Mean { count, times: 0, down: 0 };
        }
        let down = (count - 1).ilog2();
        Mean { count, times: (1u32 << (16 + down)).div_ceil(count) as u16, down }
    }

    /// `sums` as bytes in `to`.
    #[inline(always)]
    pub(crate) fn read(self, sums: &[u16], to: &mut [u8]) {
        let half = (self.count / 2) as u16;
        if self.times != 0 {
            for (m, sum) in to.iter_mut().zip(sums) {
                *m = (((u32::from(sum.wrapping_add(half)) * u32::from(self.times)) >> 16) as u16 >> self.down) as u8;
            }
        } else if self.count == 1 {
            for (m, sum) in to.iter_mut().zip(sums) {
                *m = *sum as u8;
            }
        } else {
            for (m, sum) in to.iter_mut().zip(sums) {
                *m = ((u32::from(*sum) + u32::from(half)) / self.count) as u8;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use tiny_skia::{FilterQuality, Pixmap, Transform as Sk};
    use wavy_core::project::transform::Transform;

    use crate::filled::Filled;
    use crate::lay::{Image, With};
    use crate::raster::Projected;

    struct Rng(u64);
    impl Rng {
        fn next(&mut self) -> u64 {
            self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            self.0 >> 24
        }
        fn below(&mut self, n: u64) -> u64 {
            self.next() % n
        }
        fn between(&mut self, a: f64, b: f64) -> f64 {
            a + (b - a) * (self.next() & 0xffff_ffff) as f64 / 4294967296.0
        }
    }

    /// Full, half clear, blots on clear ground, or light with no alpha.
    fn picture(rng: &mut Rng, w: u32, h: u32) -> Pixmap {
        let mut p = Pixmap::new(w, h).unwrap();
        let kind = rng.below(4);
        let blots: Vec<(u64, u64, u64)> = (0..4).map(|_| (rng.below(u64::from(w)), rng.below(u64::from(h)), 3 + rng.below(20))).collect();
        for (k, px) in p.data_mut().chunks_exact_mut(4).enumerate() {
            let (x, y) = (k as u64 % u64::from(w), k as u64 / u64::from(w));
            let v = rng.next();
            let a = match kind {
                0 => 255,
                2 if !blots.iter().any(|&(bx, by, r)| x.abs_diff(bx) < r && y.abs_diff(by) < r) => 0,
                _ => (v >> 24) as u8,
            };
            let c = |shift: u32| (((v >> shift & 255) * u64::from(a) + 127) / 255) as u8;
            px.copy_from_slice(&[c(0), c(8), c(16), a]);
            if kind == 3 && v & 7 == 0 {
                px.copy_from_slice(&[v as u8, (v >> 8) as u8, 9, 0]);
            }
        }
        p
    }

    /// The sums of a picture drawn by itself on clear rows and added after, as they
    /// were made before.
    fn after(rows: &dyn Fn(&mut [u32]), w: usize, h: usize, fade: u32) -> Vec<u16> {
        let mut drawn = vec![0u32; w * h];
        rows(&mut drawn);
        let mut sums = vec![7u16; w * h * 4];
        for (sums, px) in sums.chunks_exact_mut(4).zip(&drawn) {
            for (sum, v) in sums.iter_mut().zip(crate::lay::byte_mul(*px, fade.min(255)).to_ne_bytes()) {
                *sum += u16::from(v);
            }
        }
        sums
    }

    #[test]
    fn added_as_drawn_and_added() {
        let mut rng = Rng(11);
        let (w, h) = (211usize, 97usize);
        let (mut many, mut turned, mut through) = (0, 0, 0);
        for round in 0..3000 {
            let (pw, ph) = if round % 9 == 0 { (1 + rng.below(3) as u32, 1 + rng.below(3) as u32) } else { (1 + rng.below(260) as u32, 1 + rng.below(180) as u32) };
            let p = picture(&mut rng, pw, ph);
            let filled = Filled::of(&p);
            let filled = filled.as_ref().filter(|_| round % 3 != 0);
            let fade = if round % 2 == 0 { 255 } else { rng.below(256) as u32 };
            let (sx, sy) = (rng.between(-3.0, 3.0), rng.between(-3.0, 3.0));
            let (kx, ky) = if round % 5 < 2 { (0.0, 0.0) } else { (rng.between(-1.5, 1.5), rng.between(-1.5, 1.5)) };
            let (tx, ty) = (rng.between(-150.0, 260.0), rng.between(-120.0, 160.0));
            let place = match round % 11 {
                0 => Sk::from_row(1.0, 0.0, 0.0, 1.0, tx as f32, ty as f32),
                1 => Sk::from_row(0.0, 1.0, -1.0, 0.0, tx as f32, ty as f32),
                2 => Sk::from_row(1.0, 0.0, 0.0, -1.0, tx.round() as f32, ty.round() as f32),
                _ => Sk::from_row(sx as f32, ky as f32, kx as f32, sy as f32, tx as f32, ty as f32),
            };
            let quality = if round % 13 == 0 { FilterQuality::Nearest } else { FilterQuality::Bilinear };
            if let (Some(wide), Some(plain)) = (Image::of((w as u32, h as u32), &p, place, 1.0, quality, true), Image::of((w as u32, h as u32), &p, place, 1.0, quality, false)) {
                let [_, y0, _, y1] = wide.covers;
                if y1 > y0 {
                    let tall = y1 - y0;
                    let was = after(&|rows| plain.rows(rows, w, y0, None, With::default()), w, tall, fade);
                    let mut sums = vec![7u16; w * tall * 4];
                    wide.add(&mut sums, w, y0, fade, filled);
                    assert!(sums == was, "{round}: {pw} x {ph} {place:?} {quality:?} at {fade}");
                    let mut sums = vec![7u16; w * tall * 4];
                    plain.add(&mut sums, w, y0, fade, None);
                    assert!(sums == was, "{round}, plain");
                    let ground: Vec<u32> = (0..w * tall).map(|k| (k as u32 * 77 % 256) * 0x0101_0101).collect();
                    let (mut a, mut b) = (ground.clone(), ground);
                    wide.rows(&mut a, w, y0, None, With { filled, dress: None });
                    plain.rows(&mut b, w, y0, None, With::default());
                    assert!(a == b, "{round}: laid");
                    many += 1;
                    turned += usize::from(kx != 0.0);
                }
            }
            let lean = |rng: &mut Rng| if round % 4 == 0 { rng.between(-0.02, 0.02) } else { rng.between(-0.002, 0.002) };
            let place = Transform::projective(sx, ky, lean(&mut rng), kx, sy, lean(&mut rng), tx, ty, 1.0);
            if let (Some(wide), Some(plain)) = (Projected::of((w as u32, h as u32), &p, &place, true), Projected::of((w as u32, h as u32), &p, &place, false)) {
                let [_, y0, _, y1] = wide.covers;
                if y1 > y0 {
                    let tall = y1 - y0;
                    let was = after(&|rows| plain.rows(rows, w, y0, With::default()), w, tall, fade);
                    let mut sums = vec![7u16; w * tall * 4];
                    wide.add(&mut sums, w, y0, fade, filled);
                    assert!(sums == was, "{round}: {pw} x {ph} {place:?} at {fade}");
                    let ground: Vec<u32> = (0..w * tall).map(|k| (k as u32 * 77 % 256) * 0x0101_0101).collect();
                    let (mut a, mut b) = (ground.clone(), ground);
                    wide.rows(&mut a, w, y0, With { filled, dress: None });
                    plain.rows(&mut b, w, y0, With::default());
                    assert!(a == b, "{round}: laid through");
                    through += 1;
                }
            }
        }
        println!("{many} placed, {turned} of them turned, {through} seen through a projection");
        assert!(many > 1000 && turned > 500 && through > 800);
    }

    /// Every sum there can be of up to 257 bytes, as it was divided before.
    #[test]
    fn means_are_exact() {
        for count in 1..=257u64 {
            let sums: Vec<u16> = (0..=(255 * count).min(65535) as u16).collect();
            let mut bytes = vec![0u8; sums.len()];
            super::Mean::of(count).read(&sums, &mut bytes);
            let (half, reciprocal) = (count / 2, ((1u64 << 32) + count - 1) / count);
            assert!(sums.iter().zip(&bytes).all(|(s, b)| (((u64::from(*s) + half) * reciprocal) >> 32) as u8 == *b), "of {count}");
        }
    }

    /// `cargo test -p wavy_render --release what_a_moment_costs -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn what_a_moment_costs() {
        let mut rng = Rng(5);
        let (w, h) = (840usize, 473usize);
        let mut p = picture(&mut rng, 1920, 1080);
        p.data_mut().chunks_exact_mut(4).for_each(|px| px[3] = 255);
        let took = |what: &str, work: &mut dyn FnMut()| {
            let mut best = f64::MAX;
            for _ in 0..40 {
                let began = std::time::Instant::now();
                work();
                best = best.min(began.elapsed().as_secs_f64() * 1e9);
            }
            println!("{what:34} {:6.2} ns a pixel", best / (w * h) as f64);
        };
        let ways = [("scaled", Sk::from_row(0.4375, 0.0, 0.0, 0.4375, 3.3, 1.7)), ("turned", Sk::from_row(0.43, 0.05, -0.05, 0.43, 23.0, -9.0))];
        let mut strip = vec![0u32; w * 16];
        let mut sums = vec![0u16; w * 16 * 4];
        for (name, place) in ways {
            let image = Image::of((w as u32, h as u32), &p, place, 1.0, FilterQuality::Bilinear, true).unwrap();
            took(&format!("{name}, drawn and then added"), &mut || {
                for top in (0..h - 16).step_by(16) {
                    image.rows(&mut strip, w, top, None, With::default());
                    crate::places::add_and_clear(&mut sums, bytemuck(&mut strip), 255);
                }
                sums.fill(0);
            });
            took(&format!("{name}, added"), &mut || {
                for top in (0..h - 16).step_by(16) {
                    image.add(&mut sums, w, top, 255, None);
                }
                sums.fill(0);
            });
        }
        let place = Transform::projective(0.43, 0.02, 0.00002, -0.03, 0.44, 0.00001, 20.0, 5.0, 1.0);
        let image = Projected::of((w as u32, h as u32), &p, &place, true).unwrap();
        took("in perspective, drawn and added", &mut || {
            for top in (16..h - 32).step_by(16) {
                image.rows(&mut strip, w, top, With::default());
                crate::places::add_and_clear(&mut sums, bytemuck(&mut strip), 255);
            }
            sums.fill(0);
        });
        took("in perspective, added", &mut || {
            for top in (16..h - 32).step_by(16) {
                image.add(&mut sums, w, top, 255, None);
            }
            sums.fill(0);
        });
    }

    fn bytemuck(words: &mut [u32]) -> &mut [u8] {
        // SAFETY: words seen as the bytes they are.
        unsafe { std::slice::from_raw_parts_mut(words.as_mut_ptr().cast(), words.len() * 4) }
    }
}
