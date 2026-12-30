//! A premultiplied picture laid over another as Qt's raster engine lays it
//! (QPainter::drawImage at a whole-pixel place, unturned, at full opacity),
//! in each of its three pipelines: eight-bit pixels worked as ARGB32 words
//! (`qt_div_255`), sixteen-bit ones as QRgba64 (`qt_div_65535`), float ones
//! as QRgbaFloat32 -- SourceOver, Source, Plus and the twelve blend modes
//! (Multiply, Screen, Overlay, Darken, Lighten, Color Dodge, Color Burn, Hard
//! Light, Soft Light, Difference, Exclusion). Qt 6.8's arithmetic was asked
//! of Qt itself, picture against picture, for every pair of kinds the engine
//! lays and every mode, wild floats included, and these are its terms:
//! Exclusion takes its product by a shift; sixteen-bit Difference and
//! Exclusion are worked in 32 bits, overflow and all; float Darken and
//! Difference take Qt's qMin (`a < b ? a : b`); float Screen is
//! `1 - (1 - d)(1 - s)`; float Plus leaves colours past one and holds alpha
//! to nought and one, a NaN to one. Also the cut a track matte makes in the
//! layer it shapes. `--precision-self-test` holds this to QPainter itself.

use crate::pool::{share, In, Out};
use crate::tracker::Parallel;

/// The kinds of picture laid here, all premultiplied.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    /// QImage::Format_ARGB32_Premultiplied: a 32-bit word, A R G B.
    Argb32,
    /// QImage::Format_RGBA8888_Premultiplied: bytes R G B A.
    Rgba8888,
    /// QImage::Format_RGBA64_Premultiplied: four 16-bit values, R G B A.
    Rgba64,
    /// QImage::Format_RGBA32FPx4_Premultiplied: four floats, R G B A.
    Rgba32f,
}

impl Kind {
    pub fn from_code(code: i32) -> Option<Kind> {
        Some(match code {
            0 => Kind::Argb32,
            1 => Kind::Rgba8888,
            2 => Kind::Rgba64,
            3 => Kind::Rgba32f,
            _ => return None,
        })
    }
    fn bytes(self) -> usize {
        match self {
            Kind::Argb32 | Kind::Rgba8888 => 4,
            Kind::Rgba64 => 8,
            Kind::Rgba32f => 16,
        }
    }
}

// QPainter::CompositionMode.
pub const SOURCE_OVER: i32 = 0;
pub const SOURCE: i32 = 3;
pub const PLUS: i32 = 12;
pub const MULTIPLY: i32 = 13;
pub const SCREEN: i32 = 14;
pub const OVERLAY: i32 = 15;
pub const DARKEN: i32 = 16;
pub const LIGHTEN: i32 = 17;
pub const COLOR_DODGE: i32 = 18;
pub const COLOR_BURN: i32 = 19;
pub const HARD_LIGHT: i32 = 20;
pub const SOFT_LIGHT: i32 = 21;
pub const DIFFERENCE: i32 = 22;
pub const EXCLUSION: i32 = 23;

fn known_mode(mode: i32) -> bool {
    mode == SOURCE_OVER || mode == SOURCE || (PLUS..=EXCLUSION).contains(&mode)
}

// ---- eight bits: ARGB32 words ---------------------------------------------------------

#[inline(always)]
fn div255(x: i32) -> i32 {
    (x.wrapping_add(x >> 8).wrapping_add(0x80)) >> 8
}

#[inline(always)]
fn mix_alpha(da: i32, sa: i32) -> i32 {
    255 - div255((255 - sa).wrapping_mul(255 - da))
}

/// One colour of a blend mode, eight bits.
#[inline(always)]
fn op8<const MODE: i32>(d: i32, s: i32, da: i32, sa: i32) -> i32 {
    let m = |a: i32, b: i32| a.wrapping_mul(b);
    match MODE {
        MULTIPLY => div255(m(s, d) + m(s, 255 - da) + m(d, 255 - sa)),
        SCREEN => 255 - div255(m(255 - d, 255 - s)),
        OVERLAY => {
            let temp = m(s, 255 - da) + m(d, 255 - sa);
            if 2 * d < da {
                div255(m(2 * s, d) + temp)
            } else {
                div255(m(sa, da) - m(2 * (da - d), sa - s) + temp)
            }
        }
        DARKEN => div255(m(s, da).min(m(d, sa)) + m(s, 255 - da) + m(d, 255 - sa)),
        LIGHTEN => div255(m(s, da).max(m(d, sa)) + m(s, 255 - da) + m(d, 255 - sa)),
        COLOR_DODGE => {
            let (sa_da, dst_sa, src_da) = (m(sa, da), m(d, sa), m(s, da));
            let temp = m(s, 255 - da) + m(d, 255 - sa);
            if src_da + dst_sa > sa_da {
                div255(sa_da + temp)
            } else if s == sa || sa == 0 {
                div255(temp)
            } else {
                let under = 255 - m(255, s) / sa;
                // Only a picture that is not premultiplied gets here with
                // nothing under the line (Qt would divide by nought).
                if under == 0 {
                    div255(sa_da + temp)
                } else {
                    div255(m(255, dst_sa) / under + temp)
                }
            }
        }
        COLOR_BURN => {
            let (src_da, dst_sa, sa_da) = (m(s, da), m(d, sa), m(sa, da));
            let temp = m(s, 255 - da) + m(d, 255 - sa);
            if src_da + dst_sa < sa_da {
                div255(temp)
            } else if s == 0 {
                div255(dst_sa + temp)
            } else {
                div255(m(sa, src_da + dst_sa - sa_da) / s + temp)
            }
        }
        HARD_LIGHT => {
            let temp = m(s, 255 - da) + m(d, 255 - sa);
            if 2 * s < sa {
                div255(m(2 * s, d) + temp)
            } else {
                div255(m(sa, da) - m(2 * (da - d), sa - s) + temp)
            }
        }
        SOFT_LIGHT => {
            let src2 = s << 1;
            let dst_np = if da != 0 { m(255, d) / da } else { 0 };
            let temp = m(m(s, 255 - da) + m(d, 255 - sa), 255);
            if src2 < sa {
                (m(d, m(sa, 255) + m(src2 - sa, 255 - dst_np)) + temp) / 65025
            } else if 4 * d <= da {
                let curve = m(m(m(16, dst_np) - 12 * 255, dst_np) + 3 * 65025, dst_np) / 65025;
                (m(m(d, sa), 255) + m(m(da, src2 - sa), curve) + temp) / 65025
            } else {
                let root = (f64::from(m(dst_np, 255))).sqrt() as i32;
                (m(m(d, sa), 255) + m(m(da, src2 - sa), root - dst_np) + temp) / 65025
            }
        }
        DIFFERENCE => s + d - div255(2 * m(s, da).min(m(d, sa))),
        EXCLUSION => s + d - (m(2 * s, d) >> 8),
        _ => d,
    }
}

#[inline(always)]
fn qrgba(r: i32, g: i32, b: i32, a: i32) -> u32 {
    ((a as u32 & 0xff) << 24) | ((r as u32 & 0xff) << 16) | ((g as u32 & 0xff) << 8) | (b as u32 & 0xff)
}

// ---- sixteen bits: QRgba64 ------------------------------------------------------------

/// qt_div_65535, whose argument is a uint: Qt's 64-bit sums are cut to 32
/// bits on the way in (only pixels that are not premultiplied reach that
/// far), and its own sum wraps.
#[inline(always)]
fn div65535(x: i64) -> i64 {
    let x = x as u32;
    i64::from(x.wrapping_add(x >> 16).wrapping_add(0x8000) >> 16)
}

#[inline(always)]
fn mix_alpha64(da: i64, sa: i64) -> i64 {
    65535 - div65535((65535 - sa) * (65535 - da))
}

#[inline(always)]
fn op16<const MODE: i32>(d: i64, s: i64, da: i64, sa: i64) -> i64 {
    match MODE {
        MULTIPLY => div65535(s * d + s * (65535 - da) + d * (65535 - sa)),
        SCREEN => 65535 - div65535((65535 - d) * (65535 - s)),
        OVERLAY => {
            let temp = s * (65535 - da) + d * (65535 - sa);
            if 2 * d < da {
                div65535(2 * s * d + temp)
            } else {
                div65535(sa * da - 2 * (da - d) * (sa - s) + temp)
            }
        }
        DARKEN => div65535((s * da).min(d * sa) + s * (65535 - da) + d * (65535 - sa)),
        LIGHTEN => div65535((s * da).max(d * sa) + s * (65535 - da) + d * (65535 - sa)),
        COLOR_DODGE => {
            let (sa_da, dst_sa, src_da) = (sa * da, d * sa, s * da);
            let temp = s * (65535 - da) + d * (65535 - sa);
            if src_da + dst_sa > sa_da {
                div65535(sa_da + temp)
            } else if s == sa || sa == 0 {
                div65535(temp)
            } else {
                let under = 65535 - 65535 * s / sa;
                if under == 0 {
                    div65535(sa_da + temp)
                } else {
                    div65535(65535 * dst_sa / under + temp)
                }
            }
        }
        COLOR_BURN => {
            let (src_da, dst_sa, sa_da) = (s * da, d * sa, sa * da);
            let temp = s * (65535 - da) + d * (65535 - sa);
            if src_da + dst_sa < sa_da {
                div65535(temp)
            } else if s == 0 {
                div65535(dst_sa + temp)
            } else {
                div65535(sa * (src_da + dst_sa - sa_da) / s + temp)
            }
        }
        HARD_LIGHT => {
            let temp = s * (65535 - da) + d * (65535 - sa);
            if 2 * s < sa {
                div65535(2 * s * d + temp)
            } else {
                div65535(sa * da - 2 * (da - d) * (sa - s) + temp)
            }
        }
        SOFT_LIGHT => {
            let src2 = s << 1;
            let dst_np = if da != 0 { (65535 * d) / da } else { 0 };
            let temp = (s * (65535 - da) + d * (65535 - sa)) * 65535;
            let factor: i64 = 65535 * 65535;
            if src2 < sa {
                (d * (sa * 65535 + (src2 - sa) * (65535 - dst_np)) + temp) / factor
            } else if 4 * d <= da {
                let curve = (((16 * dst_np - 12 * 65535) * dst_np + 3 * factor) * dst_np) / factor;
                (d * sa * 65535 + da * (src2 - sa) * curve + temp) / factor
            } else {
                let root = i64::from(((dst_np * 65535) as f64).sqrt() as i32);
                (d * sa * 65535 + da * (src2 - sa) * (root - dst_np) + temp) / factor
            }
        }
        // In 32 bits, as Qt works them: their products overflow and wrap.
        DIFFERENCE => {
            let (s, d, sa, da) = (s as u32, d as u32, sa as u32, da as u32);
            let x = 2u32.wrapping_mul(s.wrapping_mul(da).min(d.wrapping_mul(sa)));
            let divided = x.wrapping_add(x >> 16).wrapping_add(0x8000) >> 16;
            i64::from(s.wrapping_add(d).wrapping_sub(divided) & 0xffff)
        }
        EXCLUSION => {
            let (s, d) = (s as u32, d as u32);
            let x = 2u32.wrapping_mul(s).wrapping_mul(d);
            i64::from(s.wrapping_add(d).wrapping_sub(x >> 16) & 0xffff)
        }
        _ => d,
    }
}

/// A pixel laid over another, QRgba64 (R, G, B, A).
#[inline(always)]
fn blend16<const MODE: i32>(d: [u16; 4], s: [u16; 4]) -> [u16; 4] {
    let (da, sa) = (i64::from(d[3]), i64::from(s[3]));
    match MODE {
        SOURCE => s,
        SOURCE_OVER => {
            let ia = 65535 - sa;
            let c = |k: usize| (i64::from(s[k]) + div65535(i64::from(d[k]) * ia)).min(65535) as u16;
            [c(0), c(1), c(2), c(3)]
        }
        PLUS => {
            let c = |k: usize| (i64::from(s[k]) + i64::from(d[k])).min(65535) as u16;
            [c(0), c(1), c(2), c(3)]
        }
        _ => {
            let c = |k: usize| op16::<MODE>(i64::from(d[k]), i64::from(s[k]), da, sa) as u16;
            [c(0), c(1), c(2), mix_alpha64(da, sa) as u16]
        }
    }
}

/// ARGB32's word as QRgba64: each byte times 257.
#[inline(always)]
fn argb_to_rgba64(x: u32) -> [u16; 4] {
    let c = |shift: u32| ((x >> shift) & 0xff) as u16 * 257;
    [c(16), c(8), c(0), c(24)]
}

// ---- floats: QRgbaFloat32 ---------------------------------------------------------------

/// Qt's qMin: the first unless it is not less than the second.
#[inline(always)]
fn qmin(a: f32, b: f32) -> f32 {
    if a < b {
        a
    } else {
        b
    }
}

/// Qt's qMax (and std::max): the second when the first is less.
#[inline(always)]
fn qmax(a: f32, b: f32) -> f32 {
    if a < b {
        b
    } else {
        a
    }
}

#[inline(always)]
fn opf<const MODE: i32>(d: f32, s: f32, da: f32, sa: f32) -> f32 {
    match MODE {
        MULTIPLY => s * d + s * (1.0 - da) + d * (1.0 - sa),
        SCREEN => 1.0 - (1.0 - d) * (1.0 - s),
        OVERLAY => {
            let temp = s * (1.0 - da) + d * (1.0 - sa);
            if 2.0 * d < da {
                2.0 * s * d + temp
            } else {
                sa * da - 2.0 * (da - d) * (sa - s) + temp
            }
        }
        DARKEN => qmin(s * da, d * sa) + s * (1.0 - da) + d * (1.0 - sa),
        LIGHTEN => qmax(s * da, d * sa) + s * (1.0 - da) + d * (1.0 - sa),
        COLOR_DODGE => {
            let (sa_da, dst_sa, src_da) = (sa * da, d * sa, s * da);
            let temp = s * (1.0 - da) + d * (1.0 - sa);
            if src_da + dst_sa > sa_da {
                sa_da + temp
            } else if s == sa || sa == 0.0 {
                temp
            } else {
                dst_sa / (1.0 - s / sa) + temp
            }
        }
        COLOR_BURN => {
            let (src_da, dst_sa, sa_da) = (s * da, d * sa, sa * da);
            let temp = s * (1.0 - da) + d * (1.0 - sa);
            if src_da + dst_sa < sa_da {
                temp
            } else if s == 0.0 {
                dst_sa + temp
            } else {
                sa * (src_da + dst_sa - sa_da) / s + temp
            }
        }
        HARD_LIGHT => {
            let temp = s * (1.0 - da) + d * (1.0 - sa);
            if 2.0 * s < sa {
                2.0 * s * d + temp
            } else {
                sa * da - 2.0 * (da - d) * (sa - s) + temp
            }
        }
        SOFT_LIGHT => {
            let src2 = s * 2.0;
            let dst_np = if da != 0.0 { d / da } else { 0.0 };
            let temp = s * (1.0 - da) + d * (1.0 - sa);
            if src2 < sa {
                d * (sa + (src2 - sa) * (1.0 - dst_np)) + temp
            } else if 4.0 * d <= da {
                d * sa + da * (src2 - sa) * (((16.0 * dst_np - 12.0) * dst_np + 3.0) * dst_np) + temp
            } else {
                // A double from here on, as qSqrt(qreal(...)) makes it.
                let root = f64::from(dst_np).sqrt() - f64::from(dst_np);
                (f64::from(d * sa) + f64::from(da * (src2 - sa)) * root + f64::from(temp)) as f32
            }
        }
        DIFFERENCE => s + d - 2.0 * qmin(s * da, d * sa),
        EXCLUSION => s + d - 2.0 * s * d,
        _ => d,
    }
}

/// ARGB32's word as floats: each byte times 1/255, as QRgbaFloat32::fromArgb32.
#[inline(always)]
fn argb_to_floats(x: u32) -> [f32; 4] {
    let c = |shift: u32| ((x >> shift) & 0xff) as f32 * (1.0f32 / 255.0f32);
    [c(16), c(8), c(0), c(24)]
}

// ---- the rows ---------------------------------------------------------------------------

/// Where a lay reaches: the destination's columns x0..x1 and rows y0..y1,
/// and the source's pixel under (x0, y0).
#[derive(Clone, Copy)]
struct Reach {
    x0: i32,
    x1: i32,
    y0: i32,
    y1: i32,
    sx: i32,
    sy: i32,
}

/// A colour of a pixel laid over another, eight bits, any mode.
#[inline(always)]
fn colour8<const MODE: i32>(d: i32, s: i32, da: i32, sa: i32) -> i32 {
    match MODE {
        SOURCE => s,
        // Qt's s + BYTE_MUL(d, 255 - sa), byte by byte: a clear source
        // leaves the pixel, a whole one replaces it. Colour past its alpha is
        // light added, as effects that shed it leave it, and stops at full
        // instead of coming round to dark.
        SOURCE_OVER => (s + div255(d * (255 - sa))).min(255),
        PLUS => (s + d).min(255),
        _ => op8::<MODE>(d, s, da, sa),
    }
}

/// The alpha of a pixel laid over another, eight bits.
#[inline(always)]
fn alpha8<const MODE: i32>(da: i32, sa: i32) -> i32 {
    match MODE {
        SOURCE => sa,
        SOURCE_OVER => sa + div255(da * (255 - sa)),
        PLUS => (sa + da).min(255),
        _ => mix_alpha(da, sa),
    }
}

/// A pixel laid over another, eight bits, both words with their channels in
/// the same places (alpha the top byte, as in both kinds).
#[inline(always)]
fn pixel8<const MODE: i32>(d: u32, s: u32) -> u32 {
    let ch = |x: u32, shift: u32| ((x >> shift) & 0xff) as i32;
    let (da, sa) = (ch(d, 24), ch(s, 24));
    let c = |shift: u32| (colour8::<MODE>(ch(d, shift), ch(s, shift), da, sa) as u32 & 0xff) << shift;
    ((alpha8::<MODE>(da, sa) as u32 & 0xff) << 24) | c(16) | c(8) | c(0)
}

/// RGBA8888's word with red and blue where ARGB32's are, and back.
#[inline(always)]
fn swap_red_blue(x: u32) -> u32 {
    (x & 0xff00_ff00) | ((x & 0xff) << 16) | ((x >> 16) & 0xff)
}

/// A colour of a pixel laid over another, floats, any mode.
#[inline(always)]
fn colourf<const MODE: i32>(d: f32, s: f32, da: f32, sa: f32) -> f32 {
    match MODE {
        SOURCE => s,
        SOURCE_OVER => s + d * (1.0 - sa),
        PLUS => s + d,
        _ => opf::<MODE>(d, s, da, sa),
    }
}

/// The alpha of a pixel laid over another, floats.
#[inline(always)]
fn alphaf<const MODE: i32>(da: f32, sa: f32) -> f32 {
    match MODE {
        SOURCE => sa,
        SOURCE_OVER => sa + da * (1.0 - sa),
        PLUS => qmax(0.0, qmin(sa + da, 1.0)),
        SCREEN => 1.0 - (1.0 - da) * (1.0 - sa),
        _ => 1.0 - (1.0 - sa) * (1.0 - da),
    }
}

/// A pixel laid over another, floats (R, G, B, A).
#[inline(always)]
fn pixelf<const MODE: i32>(d: [f32; 4], s: [f32; 4]) -> [f32; 4] {
    let (da, sa) = (d[3], s[3]);
    [
        colourf::<MODE>(d[0], s[0], da, sa),
        colourf::<MODE>(d[1], s[1], da, sa),
        colourf::<MODE>(d[2], s[2], da, sa),
        alphaf::<MODE>(da, sa),
    ]
}

/// The modes that divide, and Soft Light's square root: Qt takes them a
/// pixel at a time, each down only the branch it needs; the wide way works
/// every branch in exact doubles and keeps the one Qt took.
const fn branchy(mode: i32) -> bool {
    mode == COLOR_DODGE || mode == COLOR_BURN || mode == SOFT_LIGHT
}

/// The modes whose sums stay in eight-bit pixels' sixteen-bit lanes only for
/// premultiplied pixels (no colour past its alpha): a group with such a pixel
/// has its sums made in 32 bits (Multiply always has).
const fn needs_premultiplied(mode: i32) -> bool {
    mode == MULTIPLY || mode == OVERLAY || mode == HARD_LIGHT || mode == DARKEN || mode == LIGHTEN
}

/// Eight pixels at once (sixteen-bit lanes for eight-bit pixels, 32-bit
/// lanes for sixteen-bit ones, floats eight at once), AVX2: every lane the
/// same arithmetic as a pixel at a time.
#[cfg(target_arch = "x86_64")]
mod wide {
    use super::*;
    use core::arch::x86_64::*;

    /// Lanes of whole numbers, each pixel's channels side by side.
    pub(super) trait Lanes: Copy {
        const FULL: i32;
        unsafe fn splat(v: i32) -> Self;
        unsafe fn add(self, o: Self) -> Self;
        unsafe fn sub(self, o: Self) -> Self;
        /// The low bits of the product.
        unsafe fn mul(self, o: Self) -> Self;
        unsafe fn umin(self, o: Self) -> Self;
        unsafe fn umax(self, o: Self) -> Self;
        /// self < o, for values well inside the signed range.
        unsafe fn lt(self, o: Self) -> Self;
        /// m ? a : b, lane by lane.
        unsafe fn select(m: Self, a: Self, b: Self) -> Self;
        /// Shifted right, zeros in.
        unsafe fn shr(self, n: i32) -> Self;
        /// qt_div_255 / qt_div_65535.
        unsafe fn div_full(self) -> Self;
        /// Each pixel's alpha in all of its lanes.
        unsafe fn alpha(self) -> Self;
        /// Self with each pixel's alpha lane from `a`.
        unsafe fn with_alpha(self, a: Self) -> Self;
        /// Each value cut to its channel's bits (qRgba's & 0xff, quint16's wrap).
        unsafe fn cut(self) -> Self;
    }

    /// Sixteen 16-bit lanes: four pixels of eight bits.
    #[derive(Clone, Copy)]
    pub(super) struct U16(pub(super) __m256i);
    impl Lanes for U16 {
        const FULL: i32 = 255;
        #[inline(always)]
        unsafe fn splat(v: i32) -> Self {
            U16(_mm256_set1_epi16(v as i16))
        }
        #[inline(always)]
        unsafe fn add(self, o: Self) -> Self {
            U16(_mm256_add_epi16(self.0, o.0))
        }
        #[inline(always)]
        unsafe fn sub(self, o: Self) -> Self {
            U16(_mm256_sub_epi16(self.0, o.0))
        }
        #[inline(always)]
        unsafe fn mul(self, o: Self) -> Self {
            U16(_mm256_mullo_epi16(self.0, o.0))
        }
        #[inline(always)]
        unsafe fn umin(self, o: Self) -> Self {
            U16(_mm256_min_epu16(self.0, o.0))
        }
        #[inline(always)]
        unsafe fn umax(self, o: Self) -> Self {
            U16(_mm256_max_epu16(self.0, o.0))
        }
        #[inline(always)]
        unsafe fn lt(self, o: Self) -> Self {
            U16(_mm256_cmpgt_epi16(o.0, self.0))
        }
        #[inline(always)]
        unsafe fn select(m: Self, a: Self, b: Self) -> Self {
            U16(_mm256_blendv_epi8(b.0, a.0, m.0))
        }
        #[inline(always)]
        unsafe fn shr(self, n: i32) -> Self {
            U16(_mm256_srl_epi16(self.0, _mm_cvtsi32_si128(n)))
        }
        #[inline(always)]
        unsafe fn div_full(self) -> Self {
            self.add(self.shr(8)).add(Self::splat(0x80)).shr(8)
        }
        #[inline(always)]
        unsafe fn alpha(self) -> Self {
            U16(_mm256_shufflehi_epi16(_mm256_shufflelo_epi16(self.0, 0xFF), 0xFF))
        }
        #[inline(always)]
        unsafe fn with_alpha(self, a: Self) -> Self {
            U16(_mm256_blend_epi16(self.0, a.0, 0x88))
        }
        #[inline(always)]
        unsafe fn cut(self) -> Self {
            U16(_mm256_and_si256(self.0, _mm256_set1_epi16(0xff)))
        }
    }

    /// Eight 32-bit lanes: two pixels of sixteen bits.
    #[derive(Clone, Copy)]
    pub(super) struct U32(pub(super) __m256i);
    impl Lanes for U32 {
        const FULL: i32 = 65535;
        #[inline(always)]
        unsafe fn splat(v: i32) -> Self {
            U32(_mm256_set1_epi32(v))
        }
        #[inline(always)]
        unsafe fn add(self, o: Self) -> Self {
            U32(_mm256_add_epi32(self.0, o.0))
        }
        #[inline(always)]
        unsafe fn sub(self, o: Self) -> Self {
            U32(_mm256_sub_epi32(self.0, o.0))
        }
        #[inline(always)]
        unsafe fn mul(self, o: Self) -> Self {
            U32(_mm256_mullo_epi32(self.0, o.0))
        }
        #[inline(always)]
        unsafe fn umin(self, o: Self) -> Self {
            U32(_mm256_min_epu32(self.0, o.0))
        }
        #[inline(always)]
        unsafe fn umax(self, o: Self) -> Self {
            U32(_mm256_max_epu32(self.0, o.0))
        }
        #[inline(always)]
        unsafe fn lt(self, o: Self) -> Self {
            U32(_mm256_cmpgt_epi32(o.0, self.0))
        }
        #[inline(always)]
        unsafe fn select(m: Self, a: Self, b: Self) -> Self {
            U32(_mm256_blendv_epi8(b.0, a.0, m.0))
        }
        #[inline(always)]
        unsafe fn shr(self, n: i32) -> Self {
            U32(_mm256_srl_epi32(self.0, _mm_cvtsi32_si128(n)))
        }
        #[inline(always)]
        unsafe fn div_full(self) -> Self {
            self.add(self.shr(16)).add(Self::splat(0x8000)).shr(16)
        }
        #[inline(always)]
        unsafe fn alpha(self) -> Self {
            U32(_mm256_shuffle_epi32(self.0, 0xFF))
        }
        #[inline(always)]
        unsafe fn with_alpha(self, a: Self) -> Self {
            U32(_mm256_blend_epi32(self.0, a.0, 0x88))
        }
        #[inline(always)]
        unsafe fn cut(self) -> Self {
            U32(_mm256_and_si256(self.0, _mm256_set1_epi32(0xffff)))
        }
    }

    /// One mode over lanes of whole numbers: `deep` for sixteen-bit pixels,
    /// whose Difference and Exclusion Qt works in 32 bits, wrapping.
    #[inline(always)]
    pub(super) unsafe fn lay<L: Lanes, const MODE: i32, const DEEP: bool>(d: L, s: L) -> L {
        let full = L::splat(L::FULL);
        let (da, sa) = (d.alpha(), s.alpha());
        let mix = || full.sub(full.sub(sa).mul(full.sub(da)).div_full());
        match MODE {
            SOURCE => s,
            SOURCE_OVER => s.add(d.mul(full.sub(sa)).div_full()),
            PLUS => s.add(d).umin(full),
            SCREEN => full.sub(full.sub(d).mul(full.sub(s)).div_full()),
            MULTIPLY => s.mul(d).add(s.mul(full.sub(da))).add(d.mul(full.sub(sa))).div_full().with_alpha(mix()),
            OVERLAY | HARD_LIGHT => {
                let temp = s.mul(full.sub(da)).add(d.mul(full.sub(sa)));
                let low_side = if MODE == OVERLAY { d.add(d).lt(da) } else { s.add(s).lt(sa) };
                let low = s.add(s).mul(d).add(temp).div_full();
                let twice = da.sub(d).add(da.sub(d));
                let high = sa.mul(da).sub(twice.mul(sa.sub(s))).add(temp).div_full();
                L::select(low_side, low, high).with_alpha(mix())
            }
            DARKEN | LIGHTEN => {
                let (a, b) = (s.mul(da), d.mul(sa));
                let pick = if MODE == DARKEN { a.umin(b) } else { a.umax(b) };
                pick.add(s.mul(full.sub(da))).add(d.mul(full.sub(sa))).div_full().with_alpha(mix())
            }
            DIFFERENCE => {
                let m = s.mul(da).umin(d.mul(sa));
                let taken = if DEEP {
                    // Qt's: in 32 bits, the doubled product wrapping.
                    let x = m.add(m);
                    x.add(x.shr(16)).add(L::splat(0x8000)).shr(16)
                } else {
                    // qt_div_255(2m) without leaving sixteen bits:
                    // (2m + c) >> 8 == (m + (c >> 1)) >> 7 for whole c.
                    m.add(m.shr(7).add(L::splat(128)).shr(1)).shr(7)
                };
                s.add(d).sub(taken).with_alpha(mix())
            }
            EXCLUSION => {
                let taken = if DEEP { s.add(s).mul(d).shr(16) } else { s.mul(d).shr(7) };
                s.add(d).sub(taken).with_alpha(mix())
            }
            _ => d,
        }
    }

    /// Bytes of each pixel's red and blue the other way round (pshufb).
    #[inline(always)]
    unsafe fn swapped(v: __m256i) -> __m256i {
        let order = _mm256_setr_epi8(2, 1, 0, 3, 6, 5, 4, 7, 10, 9, 8, 11, 14, 13, 12, 15, 2, 1, 0, 3, 6, 5, 4, 7, 10, 9, 8, 11, 14, 13, 12, 15);
        _mm256_shuffle_epi8(v, order)
    }

    /// a b + c e over sixteen-bit lanes taken as i16, summed in 32 bits
    /// (pmaddwd): lanes 0-3 and 4-7 of each 128-bit half apart.
    #[inline(always)]
    unsafe fn madd2(a: __m256i, b: __m256i, c: __m256i, e: __m256i) -> (__m256i, __m256i) {
        (
            _mm256_madd_epi16(_mm256_unpacklo_epi16(a, c), _mm256_unpacklo_epi16(b, e)),
            _mm256_madd_epi16(_mm256_unpackhi_epi16(a, c), _mm256_unpackhi_epi16(b, e)),
        )
    }

    /// qt_div_255 of int sums, its shifts keeping the sign.
    #[inline(always)]
    unsafe fn div255_32(x: __m256i) -> __m256i {
        _mm256_srai_epi32(_mm256_add_epi32(_mm256_add_epi32(x, _mm256_srai_epi32(x, 8)), _mm256_set1_epi32(0x80)), 8)
    }

    /// Multiply, Overlay, Hard Light, Darken and Lighten over four eight-bit
    /// pixels in sixteen-bit lanes (as `lay` takes them) when one is not
    /// premultiplied: each product still fits sixteen bits, Qt's int sums of
    /// them do not, so they are summed in 32 and brought back to sixteen
    /// after qt_div_255.
    #[inline(always)]
    unsafe fn loose<const MODE: i32>(d: U16, s: U16) -> U16 {
        let full = U16::splat(255);
        let (da, sa) = (d.alpha(), s.alpha());
        let (left_d, left_s) = (full.sub(da).0, full.sub(sa).0);
        let (dv, sv) = (d.0, s.0);
        let (lo, hi) = match MODE {
            // s d + s (255 - da) + d (255 - sa)
            MULTIPLY => madd2(sv, _mm256_add_epi16(dv, left_d), dv, left_s),
            DARKEN | LIGHTEN => {
                let (a, b) = (_mm256_mullo_epi16(sv, da.0), _mm256_mullo_epi16(dv, sa.0));
                let pick = if MODE == DARKEN { _mm256_min_epu16(a, b) } else { _mm256_max_epu16(a, b) };
                let zero = _mm256_setzero_si256();
                let (tlo, thi) = madd2(sv, left_d, dv, left_s);
                (_mm256_add_epi32(tlo, _mm256_unpacklo_epi16(pick, zero)), _mm256_add_epi32(thi, _mm256_unpackhi_epi16(pick, zero)))
            }
            _ => {
                // Overlay and Hard Light: 2 s d + temp below the line, sa da -
                // 2 (da - d) (sa - s) + temp above it.
                let low_side = if MODE == OVERLAY { d.add(d).lt(da) } else { s.add(s).lt(sa) };
                let (llo, lhi) = madd2(sv, _mm256_add_epi16(_mm256_add_epi16(dv, dv), left_d), dv, left_s);
                let twice = _mm256_sub_epi16(_mm256_setzero_si256(), _mm256_slli_epi16(_mm256_sub_epi16(da.0, dv), 1));
                let (alo, ahi) = madd2(sa.0, da.0, twice, _mm256_sub_epi16(sa.0, sv));
                let (tlo, thi) = madd2(sv, left_d, dv, left_s);
                let (mlo, mhi) = (_mm256_unpacklo_epi16(low_side.0, low_side.0), _mm256_unpackhi_epi16(low_side.0, low_side.0));
                (
                    _mm256_blendv_epi8(_mm256_add_epi32(alo, tlo), llo, mlo),
                    _mm256_blendv_epi8(_mm256_add_epi32(ahi, thi), lhi, mhi),
                )
            }
        };
        let colour = U16(_mm256_packs_epi32(div255_32(lo), div255_32(hi)));
        colour.with_alpha(full.sub(full.sub(sa).mul(full.sub(da)).div_full()))
    }

    /// Eight eight-bit pixels laid in sixteen-bit lanes, a group with a
    /// pixel not premultiplied with its sums in 32 bits.
    #[inline(always)]
    pub(super) unsafe fn eight8<const MODE: i32>(d: *mut u32, s: *const u32, swap: bool) {
        let dv = _mm256_loadu_si256(d as *const __m256i);
        let mut sv = _mm256_loadu_si256(s as *const __m256i);
        if swap {
            sv = swapped(sv);
        }
        let out = match MODE {
            SOURCE => sv,
            PLUS => _mm256_adds_epu8(dv, sv),
            _ => {
                let zero = _mm256_setzero_si256();
                let (dl, dh) = (U16(_mm256_unpacklo_epi8(dv, zero)), U16(_mm256_unpackhi_epi8(dv, zero)));
                let (sl, sh) = (U16(_mm256_unpacklo_epi8(sv, zero)), U16(_mm256_unpackhi_epi8(sv, zero)));
                if MODE == MULTIPLY {
                    // Summed in 32 bits whatever the pixels: as quick as the
                    // check it saves.
                    let (rl, rh) = (loose::<MODE>(dl, sl).cut(), loose::<MODE>(dh, sh).cut());
                    _mm256_storeu_si256(d as *mut __m256i, _mm256_packus_epi16(rl.0, rh.0));
                    return;
                }
                if needs_premultiplied(MODE) {
                    let past = |x: U16| _mm256_cmpgt_epi16(x.0, x.alpha().0);
                    let any = _mm256_or_si256(_mm256_or_si256(past(dl), past(dh)), _mm256_or_si256(past(sl), past(sh)));
                    if _mm256_movemask_epi8(any) != 0 {
                        let (rl, rh) = (loose::<MODE>(dl, sl).cut(), loose::<MODE>(dh, sh).cut());
                        _mm256_storeu_si256(d as *mut __m256i, _mm256_packus_epi16(rl.0, rh.0));
                        return;
                    }
                }
                let (rl, rh) = (lay::<U16, MODE, false>(dl, sl).cut(), lay::<U16, MODE, false>(dh, sh).cut());
                _mm256_packus_epi16(rl.0, rh.0)
            }
        };
        _mm256_storeu_si256(d as *mut __m256i, out);
    }

    /// Two ARGB32 words as sixteen-bit lanes R G B A, each byte times 257
    /// (a byte's x | x << 8).
    #[inline(always)]
    unsafe fn argb_pair(s: *const u32) -> U32 {
        let bytes = _mm256_cvtepu8_epi32(_mm_loadl_epi64(s as *const __m128i));
        let rgba = _mm256_shuffle_epi32(bytes, 0xC6);
        U32(_mm256_or_si256(rgba, _mm256_slli_epi32(rgba, 8)))
    }

    /// Four sixteen-bit pixels laid, premultiplied or not: Qt's sums for
    /// them are cut to 32 bits on their way into qt_div_65535 (a uint),
    /// and these lanes are 32 bits.
    #[inline(always)]
    pub(super) unsafe fn four16<const MODE: i32>(d: *mut [u16; 4], s: *const u8, argb: bool) {
        let dv = _mm256_loadu_si256(d as *const __m256i);
        let (dl, dh) = (U32(_mm256_cvtepu16_epi32(_mm256_castsi256_si128(dv))), U32(_mm256_cvtepu16_epi32(_mm256_extracti128_si256(dv, 1))));
        let (sl, sh) = if argb {
            (argb_pair(s as *const u32), argb_pair((s as *const u32).add(2)))
        } else {
            let sv = _mm256_loadu_si256(s as *const __m256i);
            (U32(_mm256_cvtepu16_epi32(_mm256_castsi256_si128(sv))), U32(_mm256_cvtepu16_epi32(_mm256_extracti128_si256(sv, 1))))
        };
        let (rl, rh) = (lay::<U32, MODE, true>(dl, sl).cut(), lay::<U32, MODE, true>(dh, sh).cut());
        // packus orders the pixels 0, 2 | 1, 3: put them back in a row.
        let packed = _mm256_permute4x64_epi64(_mm256_packus_epi32(rl.0, rh.0), 0xD8);
        _mm256_storeu_si256(d as *mut __m256i, packed);
    }

    /// How many pixels to lay one at a time before the destination reaches
    /// a 32-byte boundary, where the groups begin (all of them if it never
    /// does): Qt's AVX2 groups begin there too.
    #[inline(always)]
    pub(super) fn lead_in(at: usize, bytes: usize, n: usize) -> usize {
        let off = at & 31;
        if off == 0 {
            0
        } else if (32 - off) % bytes != 0 {
            n
        } else {
            ((32 - off) / bytes).min(n)
        }
    }

    /// Each eight-bit pixel's alpha in the low byte of both its 16-bit lanes.
    #[inline(always)]
    unsafe fn alpha_words8(v: __m256i) -> __m256i {
        let order = _mm256_setr_epi8(
            3, -1, 3, -1, 7, -1, 7, -1, 11, -1, 11, -1, 15, -1, 15, -1, 3, -1, 3, -1, 7, -1, 7, -1, 11, -1, 11, -1, 15, -1, 15, -1,
        );
        _mm256_shuffle_epi8(v, order)
    }

    /// SourceOver along a row of eight-bit pixels from `i`, eight at a time
    /// as Qt's AVX2 lays them (BLEND_SOURCE_OVER_ARGB32_AVX2), but that light
    /// with no alpha is laid wherever the group begins (where it does hangs on
    /// where in memory the picture is: the same frame came out otherwise from
    /// one time to the next): a group all nought is left, one whose alphas are
    /// all full is copied, the rest are s + d (255 - sa) / 255 byte by byte, red and
    /// blue in one set of lanes and alpha and green in another. `SWAP`: the
    /// source's red and blue the other way round. Returns where it stopped,
    /// fewer than eight from the end. A function of its own, its constants
    /// held in registers through the loop.
    #[target_feature(enable = "avx2")]
    #[inline(never)]
    pub(super) unsafe fn over8<const SWAP: bool>(d: *mut u32, s: *const u32, mut i: usize, n: usize) -> usize {
        let colours = _mm256_set1_epi32(0x00ff_00ff);
        let alphas = _mm256_set1_epi32(0xff00_0000u32 as i32);
        let half = _mm256_set1_epi16(0x80);
        let full = _mm256_set1_epi16(0xff);
        while i + 8 <= n {
            let mut sv = _mm256_loadu_si256(s.add(i) as *const __m256i);
            if SWAP {
                sv = swapped(sv);
            }
            // One test for both: some alphas full and some not, or all one way.
            if _mm256_testnzc_si256(sv, alphas) != 0 {
                let left = _mm256_sub_epi16(full, alpha_words8(sv));
                let dv = _mm256_loadu_si256(d.add(i) as *const __m256i);
                let ag = _mm256_mullo_epi16(_mm256_srli_epi16(dv, 8), left);
                let rb = _mm256_mullo_epi16(_mm256_and_si256(dv, colours), left);
                let ag = _mm256_add_epi16(_mm256_add_epi16(ag, _mm256_srli_epi16(ag, 8)), half);
                let rb = _mm256_add_epi16(_mm256_add_epi16(rb, _mm256_srli_epi16(rb, 8)), half);
                let kept = _mm256_or_si256(_mm256_andnot_si256(colours, ag), _mm256_srli_epi16(rb, 8));
                _mm256_storeu_si256(d.add(i) as *mut __m256i, _mm256_adds_epu8(kept, sv));
            } else if _mm256_testz_si256(sv, alphas) == 0 {
                _mm256_storeu_si256(d.add(i) as *mut __m256i, sv);
            } else if _mm256_testz_si256(sv, sv) == 0 {
                let dv = _mm256_loadu_si256(d.add(i) as *const __m256i);
                _mm256_storeu_si256(d.add(i) as *mut __m256i, _mm256_adds_epu8(dv, sv));
            }
            i += 8;
        }
        i
    }

    /// Four ARGB32 words as RGBA64 pixels: R G B A, each byte times 257.
    #[inline(always)]
    unsafe fn argb_four(words: __m128i) -> __m256i {
        let wide = _mm256_shufflehi_epi16(_mm256_shufflelo_epi16(_mm256_cvtepu8_epi16(words), 0xC6), 0xC6);
        _mm256_or_si256(wide, _mm256_slli_epi16(wide, 8))
    }

    /// SourceOver along a row of sixteen-bit pixels from `i`, four at a time
    /// as Qt's comp_func_SourceOver_rgb64_avx2: groups all clear are left,
    /// all whole copied, the rest s + d (65535 - sa) / 65535 channel by
    /// channel. The source is RGBA64 or, `ARGB`, ARGB32 words made sixteen
    /// bits. Returns where it stopped.
    #[target_feature(enable = "avx2")]
    #[inline(never)]
    pub(super) unsafe fn over16<const ARGB: bool>(d: *mut [u16; 4], s: *const u8, mut i: usize, n: usize) -> usize {
        let colours = _mm256_set1_epi32(0xffff);
        let alphas = _mm256_set1_epi64x(0xffff_0000_0000_0000u64 as i64);
        let half = _mm256_set1_epi32(0x8000);
        let full = _mm256_set1_epi32(0xffff);
        let order = _mm256_setr_epi8(
            6, 7, -1, -1, 6, 7, -1, -1, 14, 15, -1, -1, 14, 15, -1, -1, 6, 7, -1, -1, 6, 7, -1, -1, 14, 15, -1, -1, 14, 15, -1, -1,
        );
        while i + 4 <= n {
            let sv = if ARGB {
                argb_four(_mm_loadu_si128((s as *const u32).add(i) as *const __m128i))
            } else {
                _mm256_loadu_si256((s as *const [u16; 4]).add(i) as *const __m256i)
            };
            if _mm256_testnzc_si256(sv, alphas) != 0 {
                let left = _mm256_sub_epi32(full, _mm256_shuffle_epi8(sv, order));
                let dv = _mm256_loadu_si256(d.add(i) as *const __m256i);
                let ag = _mm256_mullo_epi32(_mm256_srli_epi32(dv, 16), left);
                let rb = _mm256_mullo_epi32(_mm256_and_si256(dv, colours), left);
                let ag = _mm256_add_epi32(_mm256_add_epi32(ag, _mm256_srli_epi32(ag, 16)), half);
                let rb = _mm256_add_epi32(_mm256_add_epi32(rb, _mm256_srli_epi32(rb, 16)), half);
                let kept = _mm256_or_si256(_mm256_andnot_si256(colours, ag), _mm256_srli_epi32(rb, 16));
                _mm256_storeu_si256(d.add(i) as *mut __m256i, _mm256_adds_epu16(kept, sv));
            } else if _mm256_testz_si256(sv, alphas) == 0 {
                _mm256_storeu_si256(d.add(i) as *mut __m256i, sv);
            } else if _mm256_testz_si256(sv, sv) == 0 {
                let dv = _mm256_loadu_si256(d.add(i) as *const __m256i);
                _mm256_storeu_si256(d.add(i) as *mut __m256i, _mm256_adds_epu16(dv, sv));
            }
            i += 4;
        }
        i
    }

    /// Doubles for the modes that divide (Color Dodge, Color Burn, Soft
    /// Light) over whole-number pixels, four pixels a register, a register a
    /// channel: every number Qt's integer arithmetic makes from
    /// premultiplied pixels stays whole and under 2^53, so every sum and
    /// product here is exact and every quotient truncated is its integer
    /// division.
    #[derive(Clone, Copy)]
    struct Exact {
        full: __m256d,
        squared: __m256d,
        per_squared: __m256d,
        shift: __m256d,
        half: __m256d,
        /// Sixteen bits: qt_div_65535 takes a uint, so its argument is
        /// first cut to 32 bits.
        sixteen: bool,
    }

    impl Exact {
        /// For channels up to `full`: 255 or 65535.
        #[inline(always)]
        unsafe fn new(full: f64) -> Exact {
            let base = full + 1.0;
            Exact {
                full: _mm256_set1_pd(full),
                squared: _mm256_set1_pd(full * full),
                per_squared: _mm256_set1_pd(1.0 / (full * full)),
                shift: _mm256_set1_pd(1.0 / base),
                half: _mm256_set1_pd(base / 2.0),
                sixteen: full > 255.0,
            }
        }

        /// qt_div_255 / qt_div_65535: (x + (x >> b) + half) >> b, the shifts
        /// keeping the sign (qt_div_255's int), or the argument first cut to
        /// 32 bits (qt_div_65535's uint; its own sum's wrap lies above the
        /// sixteen bits kept).
        #[inline(always)]
        unsafe fn div_full(&self, x: __m256d) -> __m256d {
            let x = if self.sixteen {
                let round = _mm256_set1_pd(4294967296.0);
                _mm256_sub_pd(x, _mm256_mul_pd(_mm256_floor_pd(_mm256_mul_pd(x, _mm256_set1_pd(1.0 / 4294967296.0))), round))
            } else {
                x
            };
            let inner = _mm256_add_pd(_mm256_add_pd(x, _mm256_floor_pd(_mm256_mul_pd(x, self.shift))), self.half);
            _mm256_floor_pd(_mm256_mul_pd(inner, self.shift))
        }

        /// int(qSqrt(x)) for a whole x >= 0 below 2^32: the float square
        /// root lies within one of it and the squares put it right; for
        /// eight bits (x up to 65025) the float root truncated is it
        /// already. Cheaper than a double square root on the small cores.
        #[inline(always)]
        unsafe fn isqrt(&self, x: __m256d) -> __m256d {
            let r = _mm256_round_pd::<{ _MM_FROUND_TO_ZERO | _MM_FROUND_NO_EXC }>(_mm256_cvtps_pd(_mm_sqrt_ps(_mm256_cvtpd_ps(x))));
            if !self.sixteen {
                return r;
            }
            let one = _mm256_set1_pd(1.0);
            let over = _mm256_and_pd(_mm256_cmp_pd::<_CMP_GT_OQ>(_mm256_mul_pd(r, r), x), one);
            let up = _mm256_add_pd(r, one);
            let short = _mm256_and_pd(_mm256_cmp_pd::<_CMP_LE_OQ>(_mm256_mul_pd(up, up), x), one);
            _mm256_sub_pd(_mm256_add_pd(r, short), over)
        }

        /// x / y truncated for whole x >= 0 and y > 0 whose quotient is
        /// under 2^16 (Soft Light's, premultiplied): from `per_y` = 1/y,
        /// whose product is within 2^-35 of it while a quotient that is
        /// not whole is at least 1/y >= 2^-32 short of the next whole one,
        /// so a nudge of 2^-34 before the floor lands it right.
        #[inline(always)]
        unsafe fn small_quotient(&self, x: __m256d, per_y: __m256d) -> __m256d {
            _mm256_floor_pd(_mm256_add_pd(_mm256_mul_pd(x, per_y), _mm256_set1_pd(1.0 / 17179869184.0)))
        }

        /// x / y truncated, for whole x >= 0 and y > 0 under 2^53, from
        /// `per_y` = 1/y: the product is within one of the quotient, and the
        /// remainder, exact, says which way.
        #[inline(always)]
        unsafe fn quotient(&self, x: __m256d, y: __m256d, per_y: __m256d) -> __m256d {
            let one = _mm256_set1_pd(1.0);
            let q = _mm256_floor_pd(_mm256_mul_pd(x, per_y));
            let rest = _mm256_sub_pd(x, _mm256_mul_pd(q, y));
            let up = _mm256_and_pd(_mm256_cmp_pd::<_CMP_GE_OQ>(rest, y), one);
            let down = _mm256_and_pd(_mm256_cmp_pd::<_CMP_LT_OQ>(rest, _mm256_setzero_pd()), one);
            _mm256_sub_pd(_mm256_add_pd(q, up), down)
        }
    }

    #[inline(always)]
    unsafe fn trunc(x: __m256d) -> __m256d {
        _mm256_round_pd::<{ _MM_FROUND_TO_ZERO | _MM_FROUND_NO_EXC }>(x)
    }

    /// Four pixels of a dividing mode, a register a channel (the three
    /// colours, then alpha): every branch Qt takes worked, the one it takes
    /// chosen.
    #[inline(always)]
    unsafe fn divided<const MODE: i32>(d: [__m256d; 4], s: [__m256d; 4], e: &Exact) -> [__m256d; 4] {
        let f = e.full;
        let zero = _mm256_setzero_pd();
        let one = _mm256_set1_pd(1.0);
        let (add, sub, mul, div) = (
            |a: __m256d, b: __m256d| _mm256_add_pd(a, b),
            |a: __m256d, b: __m256d| _mm256_sub_pd(a, b),
            |a: __m256d, b: __m256d| _mm256_mul_pd(a, b),
            |a: __m256d, b: __m256d| _mm256_div_pd(a, b),
        );
        // m ? a : b, lane by lane.
        let pick = |m: __m256d, a: __m256d, b: __m256d| _mm256_blendv_pd(b, a, m);
        let (da, sa) = (d[3], s[3]);
        let (left_d, left_s) = (sub(f, da), sub(f, sa));
        let mut out = [zero; 4];
        match MODE {
            COLOR_DODGE => {
                let sa_da = mul(sa, da);
                let per_sa = div(one, sa);
                let clear_sa = _mm256_cmp_pd::<_CMP_EQ_OQ>(sa, zero);
                for k in 0..3 {
                    let (dc, sc) = (d[k], s[k]);
                    let (dst_sa, src_da) = (mul(dc, sa), mul(sc, da));
                    let temp = add(mul(sc, left_d), mul(dc, left_s));
                    let under = sub(f, e.quotient(mul(f, sc), sa, per_sa));
                    let third = pick(_mm256_cmp_pd::<_CMP_EQ_OQ>(under, zero), add(sa_da, temp), add(trunc(div(mul(f, dst_sa), under)), temp));
                    let clear = _mm256_or_pd(_mm256_cmp_pd::<_CMP_EQ_OQ>(sc, sa), clear_sa);
                    let x = pick(_mm256_cmp_pd::<_CMP_GT_OQ>(add(src_da, dst_sa), sa_da), add(sa_da, temp), pick(clear, temp, third));
                    out[k] = e.div_full(x);
                }
            }
            COLOR_BURN => {
                let sa_da = mul(sa, da);
                for k in 0..3 {
                    let (dc, sc) = (d[k], s[k]);
                    let (src_da, dst_sa) = (mul(sc, da), mul(dc, sa));
                    let temp = add(mul(sc, left_d), mul(dc, left_s));
                    let third = add(trunc(div(mul(sa, sub(add(src_da, dst_sa), sa_da)), sc)), temp);
                    let x = pick(
                        _mm256_cmp_pd::<_CMP_LT_OQ>(add(src_da, dst_sa), sa_da),
                        temp,
                        pick(_mm256_cmp_pd::<_CMP_EQ_OQ>(sc, zero), add(dst_sa, temp), third),
                    );
                    out[k] = e.div_full(x);
                }
            }
            _ => {
                // Soft Light: its quotient is the colour, no qt_div_255.
                let per_sq = e.per_squared;
                let clear_da = _mm256_cmp_pd::<_CMP_EQ_OQ>(da, zero);
                let per_da = div(one, da);
                let twelve_f = mul(_mm256_set1_pd(12.0), f);
                let three_sq = mul(_mm256_set1_pd(3.0), e.squared);
                for k in 0..3 {
                    let (dc, sc) = (d[k], s[k]);
                    let src2 = add(sc, sc);
                    let dst_np = pick(clear_da, zero, e.small_quotient(mul(f, dc), per_da));
                    let temp = mul(add(mul(sc, left_d), mul(dc, left_s)), f);
                    let low = add(mul(dc, add(mul(sa, f), mul(sub(src2, sa), sub(f, dst_np)))), temp);
                    let bend = sub(mul(_mm256_set1_pd(16.0), dst_np), twelve_f);
                    let curve = e.small_quotient(mul(add(mul(bend, dst_np), three_sq), dst_np), per_sq);
                    let root = sub(e.isqrt(mul(dst_np, f)), dst_np);
                    let rise = pick(_mm256_cmp_pd::<_CMP_LE_OQ>(mul(_mm256_set1_pd(4.0), dc), da), curve, root);
                    let high = add(add(mul(mul(dc, sa), f), mul(mul(da, sub(src2, sa)), rise)), temp);
                    out[k] = e.small_quotient(pick(_mm256_cmp_pd::<_CMP_LT_OQ>(src2, sa), low, high), per_sq);
                }
            }
        }
        out[3] = sub(f, e.div_full(mul(left_s, left_d)));
        out
    }

    /// Lanes all set where four eight-bit pixels have no colour past alpha.
    #[inline(always)]
    unsafe fn under_alpha8(v: __m128i) -> __m128i {
        let a = _mm_shuffle_epi8(v, _mm_setr_epi8(3, 3, 3, 3, 7, 7, 7, 7, 11, 11, 11, 11, 15, 15, 15, 15));
        _mm_cmpeq_epi8(_mm_max_epu8(v, a), a)
    }

    /// The same for four sixteen-bit pixels.
    #[inline(always)]
    unsafe fn under_alpha16(v: __m256i) -> __m256i {
        let a = _mm256_shufflehi_epi16(_mm256_shufflelo_epi16(v, 0xFF), 0xFF);
        _mm256_cmpeq_epi16(_mm256_max_epu16(v, a), a)
    }

    /// Four ARGB32-order words' bytes as whole numbers, a register a byte
    /// (in the word's byte order: blue, green, red, alpha for ARGB32).
    #[inline(always)]
    unsafe fn bytes_of(v: __m128i) -> [__m128i; 4] {
        let low = _mm_set1_epi32(0xff);
        [
            _mm_and_si128(v, low),
            _mm_and_si128(_mm_srli_epi32(v, 8), low),
            _mm_and_si128(_mm_srli_epi32(v, 16), low),
            _mm_srli_epi32(v, 24),
        ]
    }

    #[inline(always)]
    unsafe fn doubles(c: [__m128i; 4]) -> [__m256d; 4] {
        [_mm256_cvtepi32_pd(c[0]), _mm256_cvtepi32_pd(c[1]), _mm256_cvtepi32_pd(c[2]), _mm256_cvtepi32_pd(c[3])]
    }

    /// Whole numbers back from doubles, each cut to `mask`'s bits.
    #[inline(always)]
    unsafe fn wholes(c: [__m256d; 4], mask: i32) -> [__m128i; 4] {
        let m = _mm_set1_epi32(mask);
        let cut = |v: __m256d| _mm_and_si128(_mm256_cvttpd_epi32(v), m);
        [cut(c[0]), cut(c[1]), cut(c[2]), cut(c[3])]
    }

    /// Four eight-bit pixels in a dividing mode; false, nothing written, for
    /// Soft Light when one is not premultiplied (Qt's integer arithmetic then
    /// wraps where these doubles would not). Color Dodge and Color Burn hold
    /// Qt's for any pixels.
    #[inline(always)]
    unsafe fn divided8<const MODE: i32, const SWAP: bool>(d: *mut u32, s: *const u32, e: &Exact) -> bool {
        let dv = _mm_loadu_si128(d as *const __m128i);
        let sv = _mm_loadu_si128(s as *const __m128i);
        if MODE == SOFT_LIGHT && _mm_movemask_epi8(_mm_and_si128(under_alpha8(dv), under_alpha8(sv))) != 0xffff {
            return false;
        }
        let sb = bytes_of(sv);
        let sb = if SWAP { [sb[2], sb[1], sb[0], sb[3]] } else { sb };
        let r = wholes(divided::<MODE>(doubles(bytes_of(dv)), doubles(sb), e), 0xff);
        let word = _mm_or_si128(
            _mm_or_si128(r[0], _mm_slli_epi32(r[1], 8)),
            _mm_or_si128(_mm_slli_epi32(r[2], 16), _mm_slli_epi32(r[3], 24)),
        );
        _mm_storeu_si128(d as *mut __m128i, word);
        true
    }

    /// A dividing mode along a row of eight-bit pixels from `i`, four at a
    /// time, a group not premultiplied a pixel at a time. Returns where it
    /// stopped.
    #[target_feature(enable = "avx2")]
    #[inline(never)]
    pub(super) unsafe fn divided_row8<const MODE: i32, const SWAP: bool>(d: *mut u32, s: *const u32, mut i: usize, n: usize) -> usize {
        let e = Exact::new(255.0);
        while i + 4 <= n {
            if !divided8::<MODE, SWAP>(d.add(i), s.add(i), &e) {
                for k in i..i + 4 {
                    let sv = s.add(k).read_unaligned();
                    d.add(k).write_unaligned(pixel8::<MODE>(d.add(k).read_unaligned(), if SWAP { swap_red_blue(sv) } else { sv }));
                }
            }
            i += 4;
        }
        i
    }

    /// Four RGBA64 pixels as whole numbers, a register a channel: R G B A.
    #[inline(always)]
    unsafe fn channels16(v: __m256i) -> [__m128i; 4] {
        let (lo, hi) = (_mm256_castsi256_si128(v), _mm256_extracti128_si256(v, 1));
        let (t0, t1) = (_mm_unpacklo_epi16(lo, hi), _mm_unpackhi_epi16(lo, hi));
        let (rg, ba) = (_mm_unpacklo_epi16(t0, t1), _mm_unpackhi_epi16(t0, t1));
        [_mm_cvtepu16_epi32(rg), _mm_cvtepu16_epi32(_mm_srli_si128(rg, 8)), _mm_cvtepu16_epi32(ba), _mm_cvtepu16_epi32(_mm_srli_si128(ba, 8))]
    }

    /// Four sixteen-bit pixels in a dividing mode; false as divided8. The
    /// source is RGBA64 or, `ARGB`, ARGB32 words made sixteen bits.
    #[inline(always)]
    unsafe fn divided16<const MODE: i32, const ARGB: bool>(d: *mut [u16; 4], s: *const u8, e: &Exact) -> bool {
        let dv = _mm256_loadu_si256(d as *const __m256i);
        let fine_d = under_alpha16(dv);
        let sc = if ARGB {
            let sv = _mm_loadu_si128(s as *const __m128i);
            if MODE == SOFT_LIGHT && (_mm256_movemask_epi8(fine_d) != -1) | (_mm_movemask_epi8(under_alpha8(sv)) != 0xffff) {
                return false;
            }
            let b = bytes_of(sv);
            let x257 = |x: __m128i| _mm_or_si128(x, _mm_slli_epi32(x, 8));
            [x257(b[2]), x257(b[1]), x257(b[0]), x257(b[3])]
        } else {
            let sv = _mm256_loadu_si256(s as *const __m256i);
            if MODE == SOFT_LIGHT && _mm256_movemask_epi8(_mm256_and_si256(fine_d, under_alpha16(sv))) != -1 {
                return false;
            }
            channels16(sv)
        };
        let r = wholes(divided::<MODE>(doubles(channels16(dv)), doubles(sc), e), 0xffff);
        let (rg, ba) = (_mm_packus_epi32(r[0], r[1]), _mm_packus_epi32(r[2], r[3]));
        let (t0, t1) = (_mm_unpacklo_epi16(rg, ba), _mm_unpackhi_epi16(rg, ba));
        _mm_storeu_si128(d as *mut __m128i, _mm_unpacklo_epi16(t0, t1));
        _mm_storeu_si128((d as *mut __m128i).add(1), _mm_unpackhi_epi16(t0, t1));
        true
    }

    /// A dividing mode along a row of sixteen-bit pixels from `i`, as
    /// divided_row8.
    #[target_feature(enable = "avx2")]
    #[inline(never)]
    pub(super) unsafe fn divided_row16<const MODE: i32, const ARGB: bool>(d: *mut [u16; 4], s: *const u8, mut i: usize, n: usize) -> usize {
        let e = Exact::new(65535.0);
        let step = if ARGB { 4 } else { 8 };
        while i + 4 <= n {
            if !divided16::<MODE, ARGB>(d.add(i), s.add(i * step), &e) {
                for k in i..i + 4 {
                    let sv = if ARGB { argb_to_rgba64((s as *const u32).add(k).read_unaligned()) } else { (s as *const [u16; 4]).add(k).read_unaligned() };
                    d.add(k).write_unaligned(blend16::<MODE>(d.add(k).read_unaligned(), sv));
                }
            }
            i += 4;
        }
        i
    }

    /// Two ARGB32 words as floats R G B A, each byte times 1/255.
    #[inline(always)]
    unsafe fn argb_floats(s: *const u32) -> __m256 {
        let bytes = _mm256_cvtepu8_epi32(_mm_loadl_epi64(s as *const __m128i));
        _mm256_mul_ps(_mm256_cvtepi32_ps(_mm256_shuffle_epi32(bytes, 0xC6)), _mm256_set1_ps(1.0 / 255.0))
    }

    /// One mode over two float pixels.
    #[inline(always)]
    unsafe fn layf<const MODE: i32>(d: __m256, s: __m256) -> __m256 {
        let one = _mm256_set1_ps(1.0);
        let two = _mm256_set1_ps(2.0);
        let zero = _mm256_setzero_ps();
        let da = _mm256_permute_ps(d, 0xFF);
        let sa = _mm256_permute_ps(s, 0xFF);
        let (add, sub, mul, div) = (
            |a: __m256, b: __m256| _mm256_add_ps(a, b),
            |a: __m256, b: __m256| _mm256_sub_ps(a, b),
            |a: __m256, b: __m256| _mm256_mul_ps(a, b),
            |a: __m256, b: __m256| _mm256_div_ps(a, b),
        );
        let mix = || sub(one, mul(sub(one, sa), sub(one, da)));
        let with_alpha = |c: __m256, a: __m256| _mm256_blend_ps(c, a, 0x88);
        let temp = || add(mul(s, sub(one, da)), mul(d, sub(one, sa)));
        match MODE {
            SOURCE => s,
            SOURCE_OVER => add(s, mul(d, sub(one, sa))),
            // qMax(0, qMin(a, 1)): minps and maxps take Qt's NaNs and noughts.
            PLUS => {
                let sum = add(s, d);
                with_alpha(sum, _mm256_max_ps(_mm256_min_ps(sum, one), zero))
            }
            SCREEN => sub(one, mul(sub(one, d), sub(one, s))),
            MULTIPLY => with_alpha(add(add(mul(s, d), mul(s, sub(one, da))), mul(d, sub(one, sa))), mix()),
            OVERLAY | HARD_LIGHT => {
                let t = temp();
                let low_side = if MODE == OVERLAY { _mm256_cmp_ps(mul(two, d), da, _CMP_LT_OQ) } else { _mm256_cmp_ps(mul(two, s), sa, _CMP_LT_OQ) };
                let low = add(mul(mul(two, s), d), t);
                let high = add(sub(mul(sa, da), mul(mul(two, sub(da, d)), sub(sa, s))), t);
                with_alpha(_mm256_blendv_ps(high, low, low_side), mix())
            }
            // qMin(a, b) is minps(a, b); qMax(a, b) is maxps(b, a).
            DARKEN => with_alpha(add(add(_mm256_min_ps(mul(s, da), mul(d, sa)), mul(s, sub(one, da))), mul(d, sub(one, sa))), mix()),
            LIGHTEN => with_alpha(add(add(_mm256_max_ps(mul(d, sa), mul(s, da)), mul(s, sub(one, da))), mul(d, sub(one, sa))), mix()),
            COLOR_DODGE => {
                let (sa_da, dst_sa, src_da) = (mul(sa, da), mul(d, sa), mul(s, da));
                let t = temp();
                let first = _mm256_cmp_ps(add(src_da, dst_sa), sa_da, _CMP_GT_OQ);
                let second = _mm256_or_ps(_mm256_cmp_ps(s, sa, _CMP_EQ_OQ), _mm256_cmp_ps(sa, zero, _CMP_EQ_OQ));
                let last = add(div(dst_sa, sub(one, div(s, sa))), t);
                with_alpha(_mm256_blendv_ps(_mm256_blendv_ps(last, t, second), add(sa_da, t), first), mix())
            }
            COLOR_BURN => {
                let (src_da, dst_sa, sa_da) = (mul(s, da), mul(d, sa), mul(sa, da));
                let t = temp();
                let first = _mm256_cmp_ps(add(src_da, dst_sa), sa_da, _CMP_LT_OQ);
                let second = _mm256_cmp_ps(s, zero, _CMP_EQ_OQ);
                let last = add(div(mul(sa, sub(add(src_da, dst_sa), sa_da)), s), t);
                with_alpha(_mm256_blendv_ps(_mm256_blendv_ps(last, add(dst_sa, t), second), t, first), mix())
            }
            // Qt's soft_light_op_rgbafp, its last branch in doubles as
            // qSqrt(qreal(...)) makes it; every branch worked, Qt's kept.
            SOFT_LIGHT => {
                let src2 = mul(s, two);
                let dst_np = _mm256_and_ps(div(d, da), _mm256_cmp_ps(da, zero, _CMP_NEQ_UQ));
                let t = temp();
                let low = add(mul(d, add(sa, mul(sub(src2, sa), sub(one, dst_np)))), t);
                let curve = mul(add(mul(sub(mul(_mm256_set1_ps(16.0), dst_np), _mm256_set1_ps(12.0)), dst_np), _mm256_set1_ps(3.0)), dst_np);
                let rise = mul(da, sub(src2, sa));
                let dst_sa = mul(d, sa);
                let mid = add(add(dst_sa, mul(rise, curve)), t);
                let lo = |x: __m256| _mm256_cvtps_pd(_mm256_castps256_ps128(x));
                let hi = |x: __m256| _mm256_cvtps_pd(_mm256_extractf128_ps(x, 1));
                let high_of = |np: __m256d, dsa: __m256d, r: __m256d, tt: __m256d| {
                    let root = _mm256_sub_pd(_mm256_sqrt_pd(np), np);
                    _mm256_cvtpd_ps(_mm256_add_pd(_mm256_add_pd(dsa, _mm256_mul_pd(r, root)), tt))
                };
                let high = _mm256_set_m128(high_of(hi(dst_np), hi(dst_sa), hi(rise), hi(t)), high_of(lo(dst_np), lo(dst_sa), lo(rise), lo(t)));
                let first = _mm256_cmp_ps(src2, sa, _CMP_LT_OQ);
                let second = _mm256_cmp_ps(mul(_mm256_set1_ps(4.0), d), da, _CMP_LE_OQ);
                with_alpha(_mm256_blendv_ps(_mm256_blendv_ps(high, mid, second), low, first), mix())
            }
            DIFFERENCE => with_alpha(sub(add(s, d), mul(two, _mm256_min_ps(mul(s, da), mul(d, sa)))), mix()),
            EXCLUSION => with_alpha(sub(add(s, d), mul(mul(two, s), d)), mix()),
            _ => d,
        }
    }

    /// Two float pixels laid.
    #[inline(always)]
    pub(super) unsafe fn two_f<const MODE: i32>(d: *mut [f32; 4], s: *const u8, argb: bool) {
        let dv = _mm256_loadu_ps(d as *const f32);
        let sv = if argb { argb_floats(s as *const u32) } else { _mm256_loadu_ps(s as *const f32) };
        _mm256_storeu_ps(d as *mut f32, layf::<MODE>(dv, sv));
    }
}

/// Sixteen eight-bit pixels laid over sixteen, their channels in the same places:
/// what `pixel8` makes of each, byte by byte -- alpha too, whose sum never passes
/// full. Where all are solid they are copied.
#[inline(always)]
fn over_lot(d: &mut [u32; 16], s: &[u32; 16]) {
    if s.iter().fold(u32::MAX, |all, s| all & s) >> 24 == 255 {
        *d = *s;
        return;
    }
    // What each leaves of what is under it, in all four bytes.
    let left = s.map(|s| {
        let left = !s >> 24;
        let left = left | left << 8;
        left | left << 16
    });
    // SAFETY: sixteen words are sixty-four bytes, and any bytes are words.
    let (d, s, left) = unsafe { (&mut *(d as *mut [u32; 16] as *mut [u8; 64]), &*(s as *const [u32; 16] as *const [u8; 64]), &*(&left as *const [u32; 16] as *const [u8; 64])) };
    for ((d, s), left) in d.iter_mut().zip(s).zip(left) {
        let under = u16::from(*d) * u16::from(*left);
        *d = s.saturating_add(((under + (under >> 8) + 0x80) >> 8) as u8);
    }
}

/// A stretch of a row of eight-bit pixels laid over another, as `row` lays it.
///
/// # Safety
/// As `row`.
#[inline(always)]
unsafe fn stretch8<const MODE: i32, const WIDE: bool>(d: *mut u32, s: *const u32, n: usize, swap: bool) {
    let one = |k: usize| {
        let sv = s.add(k).read_unaligned();
        d.add(k).write_unaligned(pixel8::<MODE>(d.add(k).read_unaligned(), if swap { swap_red_blue(sv) } else { sv }));
    };
    let mut i = 0usize;
    #[cfg(target_arch = "x86_64")]
    if WIDE {
        let lead = wide::lead_in(d as usize, 4, n);
        while i < lead {
            one(i);
            i += 1;
        }
        if MODE == SOURCE_OVER {
            i = if swap { wide::over8::<true>(d, s, i, n) } else { wide::over8::<false>(d, s, i, n) };
        } else if branchy(MODE) {
            i = if swap { wide::divided_row8::<MODE, true>(d, s, i, n) } else { wide::divided_row8::<MODE, false>(d, s, i, n) };
        } else {
            while i + 8 <= n {
                wide::eight8::<MODE>(d.add(i), s.add(i), swap);
                i += 8;
            }
        }
    }
    if MODE == SOURCE_OVER && !WIDE && !swap {
        while i + 16 <= n {
            let (mut under, over) = ((d.add(i) as *const [u32; 16]).read_unaligned(), (s.add(i) as *const [u32; 16]).read_unaligned());
            over_lot(&mut under, &over);
            (d.add(i) as *mut [u32; 16]).write_unaligned(under);
            i += 16;
        }
    }
    while i < n {
        one(i);
        i += 1;
    }
}

/// One row of the lay, every pixel of it, for the pair of kinds and the mode;
/// `WIDE` with AVX2 where the mode allows: from where the destination is
/// 32-byte aligned, SourceOver as Qt's own AVX2 lays it, the modes that
/// divide in doubles, the rest in whole-number lanes, any group that is not
/// premultiplied (where the lanes would not hold Qt's sums) a pixel at a
/// time.
///
/// # Safety
/// `d` holds `n` destination pixels, `s` `n` source pixels; WIDE only where
/// the processor has AVX2.
#[inline(always)]
unsafe fn row<const MODE: i32, const WIDE: bool>(d: *mut u8, s: *const u8, n: usize, dk: Kind, sk: Kind) {
    if MODE == SOURCE && dk == sk {
        std::ptr::copy_nonoverlapping(s, d, n * dk.bytes());
        return;
    }
    match (dk, sk) {
        (Kind::Argb32 | Kind::Rgba8888, Kind::Argb32 | Kind::Rgba8888) => {
            let (d, s, swap) = (d as *mut u32, s as *const u32, dk != sk);
            if MODE == SOURCE {
                return stretch8::<MODE, WIDE>(d, s, n, swap);
            }
            // Where there is nothing of the picture, any blend leaves what is under it.
            crate::stretches::each::<4>(
                std::slice::from_raw_parts(s as *const u8, n * 4),
                #[inline(always)]
                |from, to| stretch8::<MODE, WIDE>(d.add(from), s.add(from), to - from, swap),
            );
        }
        (Kind::Rgba64, _) => {
            let (d, argb) = (d as *mut [u16; 4], sk != Kind::Rgba64);
            let step = if argb { 4 } else { 8 };
            let source = |k: usize| {
                if argb {
                    argb_to_rgba64((s as *const u32).add(k).read_unaligned())
                } else {
                    (s as *const [u16; 4]).add(k).read_unaligned()
                }
            };
            let one = |k: usize| d.add(k).write_unaligned(blend16::<MODE>(d.add(k).read_unaligned(), source(k)));
            let mut i = 0usize;
            #[cfg(target_arch = "x86_64")]
            if WIDE {
                let lead = wide::lead_in(d as usize, 8, n);
                while i < lead {
                    one(i);
                    i += 1;
                }
                if MODE == SOURCE_OVER {
                    i = if argb { wide::over16::<true>(d, s, i, n) } else { wide::over16::<false>(d, s, i, n) };
                } else if branchy(MODE) {
                    i = if argb { wide::divided_row16::<MODE, true>(d, s, i, n) } else { wide::divided_row16::<MODE, false>(d, s, i, n) };
                } else {
                    while i + 4 <= n {
                        wide::four16::<MODE>(d.add(i), s.add(i * step), argb);
                        i += 4;
                    }
                }
            }
            let _ = step;
            while i < n {
                one(i);
                i += 1;
            }
        }
        (Kind::Rgba32f, _) => {
            let (d, argb) = (d as *mut [f32; 4], sk != Kind::Rgba32f);
            let source = |k: usize| {
                if argb {
                    argb_to_floats((s as *const u32).add(k).read_unaligned())
                } else {
                    (s as *const [f32; 4]).add(k).read_unaligned()
                }
            };
            let one = |k: usize| d.add(k).write_unaligned(pixelf::<MODE>(d.add(k).read_unaligned(), source(k)));
            let mut i = 0usize;
            #[cfg(target_arch = "x86_64")]
            if WIDE {
                let lead = wide::lead_in(d as usize, 16, n);
                while i < lead {
                    one(i);
                    i += 1;
                }
                while i + 2 <= n {
                    wide::two_f::<MODE>(d.add(i), s.add(i * if argb { 4 } else { 16 }), argb);
                    i += 2;
                }
            }
            while i < n {
                one(i);
                i += 1;
            }
        }
        _ => {}
    }
}

/// The rows a worker lays.
#[allow(clippy::too_many_arguments)]
#[inline(always)]
unsafe fn rows_body<const MODE: i32, const WIDE: bool>(
    dst: *mut u8, dst_stride: isize, dk: Kind, src: *const u8, src_stride: isize, sk: Kind, reach: Reach, begin: i32, end: i32,
) {
    let n = (reach.x1 - reach.x0) as usize;
    if MODE == SOURCE && dk == sk && dst_stride > 0 && dst_stride == src_stride && n * dk.bytes() == dst_stride as usize {
        // Whole rows, one after another in both pictures: one copy.
        let d = dst.offset((reach.y0 + begin) as isize * dst_stride);
        let s = src.offset((reach.sy + begin) as isize * src_stride);
        std::ptr::copy_nonoverlapping(s, d, (end - begin) as usize * n * dk.bytes());
        return;
    }
    for k in begin..end {
        let (y, sy) = ((reach.y0 + k) as isize, (reach.sy + k) as isize);
        let d = dst.offset(y * dst_stride + reach.x0 as isize * dk.bytes() as isize);
        let s = src.offset(sy * src_stride + reach.sx as isize * sk.bytes() as isize);
        row::<MODE, WIDE>(d, s, n, dk, sk);
    }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
#[allow(clippy::too_many_arguments)]
unsafe fn rows_avx2<const MODE: i32>(
    dst: *mut u8, dst_stride: isize, dk: Kind, src: *const u8, src_stride: isize, sk: Kind, reach: Reach, begin: i32, end: i32,
) {
    rows_body::<MODE, true>(dst, dst_stride, dk, src, src_stride, sk, reach, begin, end);
}

#[allow(clippy::too_many_arguments)]
unsafe fn rows_plain<const MODE: i32>(
    dst: *mut u8, dst_stride: isize, dk: Kind, src: *const u8, src_stride: isize, sk: Kind, reach: Reach, begin: i32, end: i32,
) {
    rows_body::<MODE, false>(dst, dst_stride, dk, src, src_stride, sk, reach, begin, end);
}

/// Every row of the lay, on the host's workers.
///
/// # Safety
/// As `composite`.
#[allow(clippy::too_many_arguments)]
unsafe fn rows_of<const MODE: i32>(
    dst: Out<u8>, dst_stride: isize, dk: Kind, src: In<u8>, src_stride: isize, sk: Kind, reach: Reach, parallel: Parallel,
) {
    #[cfg(target_arch = "x86_64")]
    let wide = std::arch::is_x86_feature_detected!("avx2");
    #[cfg(not(target_arch = "x86_64"))]
    let wide = false;
    share(parallel, reach.y1 - reach.y0, &|begin, end| {
        // SAFETY: rows begin..end of the lay, this worker's.
        unsafe {
            #[cfg(target_arch = "x86_64")]
            if wide {
                rows_avx2::<MODE>(dst.at(), dst_stride, dk, src.at(), src_stride, sk, reach, begin, end);
                return;
            }
            let _ = wide;
            rows_plain::<MODE>(dst.at(), dst_stride, dk, src.at(), src_stride, sk, reach, begin, end);
        }
    });
}

/// Whether the core lays a picture of kind `sk` over one of kind `dk`: the
/// pairs whose terms were asked of Qt.
pub fn lays(dk: Kind, sk: Kind) -> bool {
    match dk {
        Kind::Argb32 => sk == Kind::Argb32,
        Kind::Rgba8888 => sk == Kind::Argb32 || sk == Kind::Rgba8888,
        Kind::Rgba64 => sk == Kind::Argb32 || sk == Kind::Rgba64,
        Kind::Rgba32f => sk == Kind::Argb32 || sk == Kind::Rgba32f,
    }
}

/// The source laid over the destination, its top left at (at_x, at_y),
/// within the clip (columns clip_left..clip_right, rows clip_top..
/// clip_bottom). False, with nothing written, for a pair of kinds or a mode
/// the core does not lay.
///
/// # Safety
/// Both pictures hold what they say at their strides; the destination is no
/// one else's while the call lasts, and the source is not the destination.
#[allow(clippy::too_many_arguments)]
pub unsafe fn composite(
    dst: *mut u8, dst_stride: isize, dk: Kind, dst_width: i32, dst_height: i32, src: *const u8, src_stride: isize, sk: Kind,
    src_width: i32, src_height: i32, at_x: i32, at_y: i32, clip: [i32; 4], mode: i32, parallel: Parallel,
) -> bool {
    if !lays(dk, sk) || !known_mode(mode) {
        return false;
    }
    let x0 = at_x.max(clip[0]).max(0);
    let y0 = at_y.max(clip[1]).max(0);
    let x1 = at_x.saturating_add(src_width).min(clip[2]).min(dst_width);
    let y1 = at_y.saturating_add(src_height).min(clip[3]).min(dst_height);
    if x1 <= x0 || y1 <= y0 {
        return true;
    }
    let reach = Reach { x0, x1, y0, y1, sx: x0 - at_x, sy: y0 - at_y };
    let (d, s) = (Out(dst), In(src));
    macro_rules! go {
        ($($m:ident),*) => {
            match mode {
                $( $m => rows_of::<$m>(d, dst_stride, dk, s, src_stride, sk, reach, parallel), )*
                _ => return false,
            }
        };
    }
    go!(SOURCE_OVER, SOURCE, PLUS, MULTIPLY, SCREEN, OVERLAY, DARKEN, LIGHTEN, COLOR_DODGE, COLOR_BURN, HARD_LIGHT, SOFT_LIGHT, DIFFERENCE, EXCLUSION);
    true
}

/// A track matte's cut in the layer it shapes (engine.cpp's matte loop):
/// every ARGB32 premultiplied pixel of `owner` times the matte's alpha (or
/// what is left of it, `inverted`) over 255, cut down; a whole matte leaves
/// the pixel, none clears it.
///
/// # Safety
/// Both pictures are `width` by `height` ARGB32 pixels at their strides;
/// `owner` is no one else's.
pub unsafe fn matte_cut(
    owner: *mut u8, owner_stride: isize, matte: *const u8, matte_stride: isize, width: i32, height: i32, inverted: bool,
    parallel: Parallel,
) {
    if width <= 0 || height <= 0 {
        return;
    }
    let (o, m) = (Out(owner), In(matte));
    let w = width as usize;
    share(parallel, height, &|begin, end| {
        for y in begin..end {
            // SAFETY: row y of each, this worker's in the owner.
            let (orow, mrow) = unsafe {
                (
                    std::slice::from_raw_parts_mut(o.at().offset(y as isize * owner_stride) as *mut u32, w),
                    std::slice::from_raw_parts(m.at().offset(y as isize * matte_stride) as *const u32, w),
                )
            };
            for (p, &mp) in orow.iter_mut().zip(mrow) {
                let mut weight = (mp >> 24) as i32;
                if inverted {
                    weight = 255 - weight;
                }
                if weight == 255 {
                    continue;
                }
                if weight == 0 {
                    *p = 0;
                    continue;
                }
                let c = |shift: u32| ((*p >> shift) & 0xff) as i32 * weight / 255;
                *p = qrgba(c(16), c(8), c(0), c(24));
            }
        }
    });
}

pub mod ffi {
    use super::*;
    use crate::tracker::ParallelFor;
    use std::ffi::c_void;

    /// composite: 0 when laid, 1 when the pair of kinds (0 ARGB32, 1
    /// RGBA8888, 2 RGBA64, 3 RGBA32F, all premultiplied) or the mode (Qt's
    /// CompositionMode) is not one the core lays -- nothing written.
    ///
    /// # Safety
    /// As composite.
    #[no_mangle]
    pub unsafe extern "C" fn wavy_composite(
        dst: *mut u8, dst_stride: i64, dst_kind: i32, dst_width: i32, dst_height: i32, src: *const u8, src_stride: i64, src_kind: i32,
        src_width: i32, src_height: i32, at_x: i32, at_y: i32, clip_left: i32, clip_top: i32, clip_right: i32, clip_bottom: i32, mode: i32,
        rows: Option<ParallelFor>, host: *mut c_void,
    ) -> i32 {
        let (Some(dk), Some(sk), Some(rows)) = (Kind::from_code(dst_kind), Kind::from_code(src_kind), rows) else { return 1 };
        if dst.is_null() || src.is_null() {
            return 1;
        }
        let laid = composite(
            dst,
            dst_stride as isize,
            dk,
            dst_width,
            dst_height,
            src,
            src_stride as isize,
            sk,
            src_width,
            src_height,
            at_x,
            at_y,
            [clip_left, clip_top, clip_right, clip_bottom],
            mode,
            Parallel { run: rows, host },
        );
        i32::from(!laid)
    }

    /// matte_cut.
    ///
    /// # Safety
    /// As matte_cut.
    #[no_mangle]
    pub unsafe extern "C" fn wavy_matte_cut(
        owner: *mut u8, owner_stride: i64, matte: *const u8, matte_stride: i64, width: i32, height: i32, inverted: i32,
        rows: Option<ParallelFor>, host: *mut c_void,
    ) {
        let Some(rows) = rows else { return };
        if owner.is_null() || matte.is_null() {
            return;
        }
        matte_cut(owner, owner_stride as isize, matte, matte_stride as isize, width, height, inverted != 0, Parallel { run: rows, host });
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
    fn source_over_and_multiply_in_eight_bits() {
        // Half-clear red over opaque blue.
        let mut d = [0xff00_00ffu32];
        let s = [0x8080_0000u32];
        unsafe {
            assert!(composite(d.as_mut_ptr() as *mut u8, 4, Kind::Argb32, 1, 1, s.as_ptr() as *const u8, 4, Kind::Argb32, 1, 1, 0, 0, [0, 0, 1, 1], SOURCE_OVER, here()))
        };
        assert_eq!(d[0], 0xff80_007f);
        let mut d = [0xff80_8080u32];
        let s = [0xffff_0000u32];
        unsafe {
            composite(d.as_mut_ptr() as *mut u8, 4, Kind::Argb32, 1, 1, s.as_ptr() as *const u8, 4, Kind::Argb32, 1, 1, 0, 0, [0, 0, 1, 1], MULTIPLY, here())
        };
        assert_eq!(d[0], 0xff80_0000);
    }

    /// A clear picture leaves what is under it in every blend, whatever that is: the
    /// stretches of it that hold nothing need not be laid. And sixteen pixels at once
    /// are what one at a time gives, colour past its alpha too.
    #[test]
    fn sixteen_at_once_and_none_where_nothing_is() {
        for da in 0..=255u32 {
            for v in 0..=255u32 {
                let d = da << 24 | v << 16 | (255 - v) << 8 | v.min(da);
                macro_rules! left {
                    ($($m:ident),*) => { $( assert_eq!(pixel8::<$m>(d, 0), d, "{} of {d:08x}", stringify!($m)); )* };
                }
                // (Soft Light asks for the colour over its alpha: no more of it than that.)
                if v <= da && 255 - v <= da {
                    left!(SOFT_LIGHT);
                }
                left!(SOURCE_OVER, PLUS, MULTIPLY, SCREEN, OVERLAY, DARKEN, LIGHTEN, COLOR_DODGE, COLOR_BURN, HARD_LIGHT, DIFFERENCE, EXCLUSION);
            }
        }
        let mut any = 0x9e37_79b9u32;
        let mut next = || {
            any ^= any << 13;
            any ^= any >> 17;
            any ^= any << 5;
            any
        };
        for round in 0..20_000 {
            let solid = round % 3 == 0;
            let mut d: [u32; 16] = std::array::from_fn(|_| next());
            let s: [u32; 16] = std::array::from_fn(|_| match next() % 5 {
                0 => 0,
                1 => next() | 0xff00_0000,
                2 => next() & 0x00ff_ffff,
                _ => next(),
            } | if solid { 0xff00_0000 } else { 0 });
            let plain: [u32; 16] = std::array::from_fn(|k| pixel8::<SOURCE_OVER>(d[k], s[k]));
            over_lot(&mut d, &s);
            assert_eq!(d, plain);
        }
    }

    #[test]
    fn only_where_it_reaches() {
        let mut d = [0u32; 9];
        let s = [0xffff_ffffu32; 4];
        unsafe {
            composite(d.as_mut_ptr() as *mut u8, 12, Kind::Argb32, 3, 3, s.as_ptr() as *const u8, 8, Kind::Argb32, 2, 2, 2, 2, [0, 0, 3, 3], SOURCE, here())
        };
        assert_eq!(d, [0, 0, 0, 0, 0, 0, 0, 0, 0xffff_ffff]);
    }

    #[test]
    fn plus_holds_float_alpha_as_qt_does() {
        let mut d = [0.5f32, 0.5, 0.5, f32::NAN];
        let s = [0.9f32, 0.1, 0.0, 0.2];
        unsafe {
            composite(d.as_mut_ptr() as *mut u8, 16, Kind::Rgba32f, 1, 1, s.as_ptr() as *const u8, 16, Kind::Rgba32f, 1, 1, 0, 0, [0, 0, 1, 1], PLUS, here())
        };
        assert_eq!(d[3], 1.0);
        assert!((d[0] - 1.4).abs() < 1e-6);
    }

    /// Eight pixels at once are what one at a time gives: premultiplied, in
    /// sixteen-bit lanes, and with a colour past its alpha, its sums in 32
    /// bits (Overlay's leave sixteen there).
    #[cfg(target_arch = "x86_64")]
    #[test]
    fn eight_pixels_at_once() {
        if !std::arch::is_x86_feature_detected!("avx2") {
            return;
        }
        #[target_feature(enable = "avx2")]
        unsafe fn eight(d: &mut [u32; 8], s: &[u32; 8]) {
            wide::eight8::<OVERLAY>(d.as_mut_ptr(), s.as_ptr(), false)
        }
        let s = [0x8080_8080u32, 0xffff_0000, 0x4020_1000, 0, 0x1010_1010, 0xff00_ff00, 0x0101_0101, 0xfe00_00fe];
        for d in [
            [0xff80_4020u32, 0x8040_2010, 0, 0xffff_ffff, 0x7f7f_0000, 0x0100_0001, 0xc0c0_c0c0, 0x2010_0800],
            [0xff80_4020u32, 0x10ff_ffff, 0, 0xffff_ffff, 0x7f7f_0000, 0x0100_0001, 0xc0c0_c0c0, 0x2010_0800],
        ] {
            let mut laid = d;
            let mut want = d;
            for (w, &x) in want.iter_mut().zip(&s) {
                *w = pixel8::<OVERLAY>(*w, x);
            }
            unsafe { eight(&mut laid, &s) };
            assert_eq!(laid, want);
        }
    }

    /// The wide rows lay every pixel as the plain ones do: every mode, every
    /// pair of kinds, from every place in a 32-byte line, premultiplied
    /// pixels and, for whole numbers, colours past their alpha.
    #[cfg(target_arch = "x86_64")]
    #[test]
    fn wide_rows_are_the_plain_ones() {
        if !std::arch::is_x86_feature_detected!("avx2") {
            return;
        }
        unsafe fn lay(wide: bool, mode: i32, d: *mut u8, dk: Kind, s: *const u8, sk: Kind, n: i32) {
            let reach = Reach { x0: 0, x1: n, y0: 0, y1: 1, sx: 0, sy: 0 };
            macro_rules! go {
                ($($m:ident),*) => {
                    match mode {
                        $( $m => if wide { rows_avx2::<$m>(d, 0, dk, s, 0, sk, reach, 0, 1) } else { rows_plain::<$m>(d, 0, dk, s, 0, sk, reach, 0, 1) }, )*
                        _ => unreachable!(),
                    }
                };
            }
            go!(SOURCE_OVER, SOURCE, PLUS, MULTIPLY, SCREEN, OVERLAY, DARKEN, LIGHTEN, COLOR_DODGE, COLOR_BURN, HARD_LIGHT, SOFT_LIGHT, DIFFERENCE, EXCLUSION);
        }
        let mut seed = 7u64;
        let mut next = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        let n = 301usize;
        let mut picture = |kind: Kind, wild: bool| -> Vec<u8> {
            let mut out = Vec::new();
            for _ in 0..n + 8 {
                let past = wild && next() % 6 == 0;
                match kind {
                    Kind::Argb32 | Kind::Rgba8888 => {
                        let a = match next() % 6 {
                            0 => 255,
                            1 => 0,
                            _ => next() % 256,
                        } as u32;
                        let c = |r: u64| if past { (r % 256) as u32 } else if a == 0 { 0 } else { (r % u64::from(a + 1)) as u32 };
                        let w = (a << 24) | (c(next()) << 16) | (c(next()) << 8) | c(next());
                        out.extend_from_slice(&w.to_le_bytes());
                    }
                    Kind::Rgba64 => {
                        let a = match next() % 6 {
                            0 => 65535,
                            1 => 0,
                            _ => next() % 65536,
                        } as u16;
                        let c = |r: u64| if past { (r % 65536) as u16 } else if a == 0 { 0 } else { (r % (u64::from(a) + 1)) as u16 };
                        for v in [c(next()), c(next()), c(next()), a] {
                            out.extend_from_slice(&v.to_le_bytes());
                        }
                    }
                    Kind::Rgba32f => {
                        let a = match next() % 6 {
                            0 => 1.0,
                            1 => 0.0,
                            _ => (next() % (1 << 20)) as f32 / (1 << 20) as f32,
                        };
                        let c = |r: u64| a * (r % (1 << 20)) as f32 / (1 << 20) as f32;
                        for v in [c(next()), c(next()), c(next()), a] {
                            out.extend_from_slice(&v.to_le_bytes());
                        }
                    }
                }
            }
            out
        };
        let modes = [SOURCE_OVER, SOURCE, PLUS, MULTIPLY, SCREEN, OVERLAY, DARKEN, LIGHTEN, COLOR_DODGE, COLOR_BURN, HARD_LIGHT, SOFT_LIGHT, DIFFERENCE, EXCLUSION];
        let pairs = [
            (Kind::Argb32, Kind::Argb32),
            (Kind::Rgba8888, Kind::Argb32),
            (Kind::Rgba8888, Kind::Rgba8888),
            (Kind::Rgba64, Kind::Argb32),
            (Kind::Rgba64, Kind::Rgba64),
            (Kind::Rgba32f, Kind::Argb32),
            (Kind::Rgba32f, Kind::Rgba32f),
        ];
        let mut unlike = Vec::new();
        let mut rows = 0;
        for &(dk, sk) in &pairs {
            for &mode in &modes {
                for start in 0..8usize {
                    for wild in [false, true] {
                        if wild && dk == Kind::Rgba32f {
                            continue;
                        }
                        for _ in 0..12 {
                            let base = picture(dk, wild);
                            let over = picture(sk, wild);
                            let (mut wide, mut plain) = (base.clone(), base.clone());
                            let m = (n - start) as i32;
                            unsafe {
                                let s = over.as_ptr().add(start * sk.bytes());
                                lay(true, mode, wide.as_mut_ptr().add(start * dk.bytes()), dk, s, sk, m);
                                lay(false, mode, plain.as_mut_ptr().add(start * dk.bytes()), dk, s, sk, m);
                            }
                            rows += 1;
                            if wide != plain {
                                let at = wide.iter().zip(&plain).position(|(a, b)| a != b).unwrap();
                                let px = at / dk.bytes();
                                unlike.push(format!(
                                    "{dk:?} <- {sk:?} mode {mode} start {start}{} pixel {px}: wide {:?} plain {:?} under {:?} over {:?}",
                                    if wild { " wild" } else { "" },
                                    &wide[px * dk.bytes()..(px + 1) * dk.bytes()],
                                    &plain[px * dk.bytes()..(px + 1) * dk.bytes()],
                                    &base[px * dk.bytes()..(px + 1) * dk.bytes()],
                                    &over[px * sk.bytes()..(px + 1) * sk.bytes()],
                                ));
                            }
                        }
                    }
                }
            }
        }
        assert!(unlike.is_empty(), "{} of {rows} rows unlike, first: {:#?}", unlike.len(), &unlike[..unlike.len().min(6)]);
    }

    /// Light with no alpha, as effects shed it, is laid the same wherever in
    /// memory a row begins, and stops at full.
    #[test]
    fn light_without_alpha_is_laid_wherever_it_is() {
        #[cfg(target_arch = "x86_64")]
        if !std::arch::is_x86_feature_detected!("avx2") {
            return;
        }
        let light = [0x0003_0201u32; 40];
        for under in [0xff32_2846u32, 0xffff_ffff, 0] {
            for start in 0..8usize {
                let mut row = [under; 48];
                // SAFETY: forty pixels from `start`, within the row of 48.
                let laid = unsafe {
                    composite(
                        row.as_mut_ptr().add(start) as *mut u8,
                        160,
                        Kind::Argb32,
                        40,
                        1,
                        light.as_ptr() as *const u8,
                        160,
                        Kind::Argb32,
                        40,
                        1,
                        0,
                        0,
                        [0, 0, 40, 1],
                        SOURCE_OVER,
                        here(),
                    )
                };
                assert!(laid);
                let sum = u32::from_le_bytes([0, 1, 2, 3].map(|k| under.to_le_bytes()[k].saturating_add(light[0].to_le_bytes()[k])));
                assert!(row[start..start + 40].iter().all(|&p| p == sum), "from pixel {start}: {:x?}", row);
            }
        }
    }

    /// Not a check: how long a full-HD lay takes each mode, one core
    /// (--nocapture), over eight, sixteen and 32-bit pixels.
    #[test]
    #[ignore]
    fn speed_of_the_modes() {
        let n = 1920 * 1080;
        let mut seed = 1u64;
        let mut next = || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        let mut picture = || -> Vec<u32> {
            (0..n)
                .map(|_| {
                    let a = match next() % 5 {
                        0 => 255,
                        _ => (next() % 256) as u32,
                    };
                    let mut c = || if a == 0 { 0 } else { (next() % u64::from(a + 1)) as u32 };
                    (a << 24) | (c() << 16) | (c() << 8) | c()
                })
                .collect()
        };
        let (base, over) = (picture(), picture());
        let base16: Vec<[u16; 4]> = base.iter().map(|&w| argb_to_rgba64(w)).collect();
        let over16: Vec<[u16; 4]> = over.iter().map(|&w| argb_to_rgba64(w)).collect();
        let base_f: Vec<[f32; 4]> = base.iter().map(|&w| argb_to_floats(w)).collect();
        let over_f: Vec<[f32; 4]> = over.iter().map(|&w| argb_to_floats(w)).collect();
        let modes = [SOURCE_OVER, SOURCE, PLUS, MULTIPLY, SCREEN, OVERLAY, DARKEN, LIGHTEN, COLOR_DODGE, COLOR_BURN, HARD_LIGHT, SOFT_LIGHT, DIFFERENCE, EXCLUSION];
        let time = |what: &str, dk: Kind, sk: Kind, d0: *const u8, s: *const u8| {
            let mut line = format!("{what}:");
            for mode in modes {
                let mut best = f64::MAX;
                for _ in 0..5 {
                    let mut d = unsafe { std::slice::from_raw_parts(d0, n * dk.bytes()) }.to_vec();
                    let t = std::time::Instant::now();
                    unsafe {
                        composite(
                            d.as_mut_ptr(), 1920 * dk.bytes() as isize, dk, 1920, 1080, s, 1920 * sk.bytes() as isize, sk, 1920, 1080, 0, 0,
                            [0, 0, 1920, 1080], mode, here(),
                        )
                    };
                    best = best.min(t.elapsed().as_secs_f64() * 1e3);
                }
                line += &format!(" {mode}:{best:.2}");
            }
            println!("{line}");
        };
        time("8 <- 8", Kind::Argb32, Kind::Argb32, base.as_ptr() as *const u8, over.as_ptr() as *const u8);
        time("16 <- 8", Kind::Rgba64, Kind::Argb32, base16.as_ptr() as *const u8, over.as_ptr() as *const u8);
        time("16 <- 16", Kind::Rgba64, Kind::Rgba64, base16.as_ptr() as *const u8, over16.as_ptr() as *const u8);
        time("32 <- 32", Kind::Rgba32f, Kind::Rgba32f, base_f.as_ptr() as *const u8, over_f.as_ptr() as *const u8);
    }

    #[test]
    fn a_matte_cuts() {
        let mut o = [0xff80_4020u32, 0xffff_ffff, 0x8040_2010];
        let m = [0x8000_0000u32, 0x0000_0000, 0xff00_0000];
        unsafe { matte_cut(o.as_mut_ptr() as *mut u8, 12, m.as_ptr() as *const u8, 12, 3, 1, false, here()) };
        assert_eq!(o, [0x8040_2010, 0, 0x8040_2010]);
    }
}
