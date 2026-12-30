//! The moments of a shutter blended once.
//!
//! What moves with a blend mode is blended with what lies beneath at every moment of the
//! shutter, and the frame shows the mean of that. Taken at its word that is eight to
//! forty-eight blends of every pixel it goes over: a third of all that some frames took went
//! into one Soft Light layer.
//!
//! But what most modes make of a picture goes with its colours as a straight line does,
//! whatever lies beneath: twice the light, twice the change. Then the mean of the blends *is*
//! the blend of the mean, and the moments are summed as those of any layer are, and blended
//! once, from the sums. Soft Light and Hard Light have a bend, where a colour is half of its
//! own alpha, and a straight line to either side of it: what each moment has past the bend is
//! summed by itself, and the one blend goes by both sums.
//!
//! It is nearer to the mean of the blends than blending each was: those were rounded one by
//! one, this is rounded once. Where all the moments are alike it is what the mode makes of
//! one that stands still. (Qt does not round Soft Light and Exclusion to the nearest, but
//! cuts them: for that to be so with these too, how many of the moments have anything there
//! is summed with them, and as much is cut.)
//!
//! The modes that are left (Darken and Lighten, Difference, the dodges and burns, and the
//! thirteen Qt has not) are blended moment by moment as before, but a few rows of the frame
//! at a time (places.rs), and so within the processor's own memory. Add needs no blend for
//! that: a byte rises by no more than what it is short of full.

use tiny_skia::BlendMode;
use wavy_core::composite;
use wavy_lanes::*;

use crate::blend::{self, Mode, NORMAL};
use crate::filled::nought;

/// Bytes looked at together for whether there is anything to add.
const STRETCH: usize = 64;
/// More moments than this, and what one has past the bend (up to twice a byte) would not fit
/// a sum of 16 bits.
const MOST: usize = 128;

/// What is summed of the moments of a layer that is laid in some mode.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Summed {
    /// Their pixels as they are.
    Plain,
    /// The same, and in a second row under each what they have past the bend; in place of its
    /// alpha, how many of them have anything there.
    Sides,
    /// What each changes of what lies beneath, a byte that fell as what it is short of 65536.
    Each,
}

impl Summed {
    pub(crate) fn of(mode: Mode, samples: usize) -> Summed {
        use BlendMode as Q;
        match mode {
            _ if mode == NORMAL => Summed::Plain,
            _ if samples < 2 => Summed::Each,
            Mode::Qt(Q::Multiply | Q::Screen | Q::Overlay | Q::SourceAtop | Q::DestinationOut) => Summed::Plain,
            Mode::Qt(Q::SoftLight | Q::HardLight | Q::Exclusion) if samples <= MOST => Summed::Sides,
            _ => Summed::Each,
        }
    }

    /// Rows of sums to a row of the frame.
    pub(crate) fn rows(self) -> usize {
        if self == Summed::Sides { 2 } else { 1 }
    }
}

/// Whether a picture that holds nothing leaves what lies beneath as it is. (Reveal Below keeps
/// only what the picture covers: all of the frame is its to change.)
pub(crate) fn leaves(mode: Mode) -> bool {
    mode != Mode::Qt(BlendMode::DestinationIn)
}

/// Each byte at `fade` of 255ths of it (lay.rs's fade_table).
#[inline(always)]
pub(crate) fn faded(bytes: &mut [u8], fade: u32) {
    let fade = fade.min(255) as u16;
    if fade < 255 {
        for v in bytes {
            let t = u16::from(*v) * fade;
            *v = ((t + (t >> 8) + 0x80) >> 8) as u8;
        }
    }
}

/// A row of a moment, `fade` of 255ths of it, added to its sums, what it has past the bend to
/// those in `past`, one where it has anything; and cleared.
#[inline(always)]
pub(crate) fn add_sides_and_clear(sums: &mut [u16], past: &mut [u16], bytes: &mut [u8], fade: u32) {
    // (Of a colour that is as it is; of an alpha, one or none.)
    const AT_MOST: [i16; 8] = [i16::MAX, i16::MAX, i16::MAX, 1, i16::MAX, i16::MAX, i16::MAX, 1];
    for ((sums, past), bytes) in sums.chunks_mut(STRETCH).zip(past.chunks_mut(STRETCH)).zip(bytes.chunks_mut(STRETCH)) {
        if nought(bytes) {
            continue;
        }
        faded(bytes, fade);
        let fours = bytes.len() / 16 * 16;
        for ((sums, past), four) in sums.chunks_exact_mut(16).zip(past.chunks_exact_mut(16)).zip(bytes.chunks_exact(16)) {
            // SAFETY: sixteen bytes and twice sixteen sums, read and written unaligned.
            unsafe {
                let (px, at_most) = (_mm_loadu_si128(four.as_ptr().cast()), _mm_loadu_si128(AT_MOST.as_ptr().cast()));
                let none = _mm_setzero_si128();
                let alpha = _mm_srli_epi32::<24>(px);
                let alpha = _mm_or_si128(alpha, _mm_slli_epi32::<16>(alpha));
                let add = |to: *mut u16, v: __m128i| _mm_storeu_si128(to.cast(), _mm_add_epi16(_mm_loadu_si128(to.cast()), v));
                for (at, v, alpha) in [(0, _mm_unpacklo_epi8(px, none), _mm_unpacklo_epi32(alpha, alpha)), (8, _mm_unpackhi_epi8(px, none), _mm_unpackhi_epi32(alpha, alpha))] {
                    add(sums.as_mut_ptr().add(at), v);
                    add(past.as_mut_ptr().add(at), _mm_min_epi16(_mm_subs_epu16(_mm_add_epi16(v, v), alpha), at_most));
                }
            }
        }
        for ((sums, past), px) in sums[fours..].chunks_exact_mut(4).zip(past[fours..].chunks_exact_mut(4)).zip(bytes[fours..].chunks_exact(4)) {
            let alpha = u16::from(px[3]);
            for ((sum, past), &v) in sums.iter_mut().zip(&mut *past).zip(&px[..3]) {
                *sum += u16::from(v);
                *past += (2 * u16::from(v)).saturating_sub(alpha);
            }
            sums[3] += alpha;
            past[3] += alpha.min(1);
        }
        bytes.fill(0);
    }
}

/// Rows of a moment, `fade` of 255ths of it, blended in `mode` with as many of what lies
/// beneath between two columns, what that changes added to their sums, and cleared. All of
/// them are `width` pixels to a row; `held` is room for as many, left as it falls.
#[allow(clippy::too_many_arguments)]
pub(crate) fn add_changes(sums: &mut [u16], under: &[u8], over: &mut [u8], held: &mut [u8], width: usize, (x0, x1): (usize, usize), fade: u32, mode: Mode) {
    let (row, own) = (width * 4, x0 * 4..x1 * 4);
    if fade < 255 {
        at_best(#[inline(always)] || over.chunks_exact_mut(row).for_each(|over| faded(&mut over[own.clone()], fade)));
    }
    if mode == Mode::Qt(BlendMode::Plus) {
        at_best(#[inline(always)] || {
            for ((sums, under), over) in sums.chunks_exact_mut(row).zip(under.chunks_exact(row)).zip(over.chunks_exact_mut(row)) {
                let stretches = sums[own.clone()].chunks_mut(STRETCH).zip(under[own.clone()].chunks(STRETCH)).zip(over[own.clone()].chunks_mut(STRETCH));
                for ((sums, under), over) in stretches.filter(|(_, over)| !nought(over)) {
                    for ((sum, d), v) in sums.iter_mut().zip(under).zip(&*over) {
                        *sum += u16::from((*v).min(255 - *d));
                    }
                    over.fill(0);
                }
            }
        });
        return;
    }
    for (held, under) in held.chunks_exact_mut(row).zip(under.chunks_exact(row)) {
        held[own.clone()].copy_from_slice(&under[own.clone()]);
    }
    let rows = under.len().min(held.len());
    blend::lay_rows(&mut held[..rows], over, width, (x0, x1), mode);
    at_best(#[inline(always)] || {
        for (((sums, under), held), over) in sums.chunks_exact_mut(row).zip(under.chunks_exact(row)).zip(held.chunks_exact(row)).zip(over.chunks_exact_mut(row)) {
            let stretches = sums[own.clone()].chunks_mut(STRETCH).zip(under[own.clone()].chunks(STRETCH)).zip(held[own.clone()].chunks(STRETCH));
            for ((sums, under), held) in stretches.filter(|((_, under), held)| under != held) {
                for ((sum, was), is) in sums.iter_mut().zip(under).zip(held) {
                    *sum = sum.wrapping_add(u16::from(*is)).wrapping_sub(u16::from(*was));
                }
            }
            over[own.clone()].fill(0);
        }
    });
}

/// How much a byte of the layer, its alpha, and what it has past the bend each add to what
/// lies beneath: `d` with the alpha `da`, all of 0 to 255.
///
/// (Written out, `op8` of composite.rs is `d + s * a + sa * b + past * c` with these.)
///
/// # Safety
/// None: the processor's own steps, which some compilers have as unsafe.
#[inline(always)]
unsafe fn slopes<const MODE: i32>(d: __m128, da: __m128) -> (__m128, __m128, __m128) {
    let all = |v: f32| _mm_set1_ps(v);
    let less = |a: __m128, b: __m128| _mm_sub_ps(a, b);
    let more = |a: __m128, b: __m128| _mm_add_ps(a, b);
    let times = |a: __m128, b: __m128| _mm_mul_ps(a, b);
    let either = |which: __m128, a: __m128, b: __m128| _mm_or_ps(_mm_and_ps(which, a), _mm_andnot_ps(which, b));
    let whole = |a: __m128| _mm_cvtepi32_ps(_mm_cvttps_epi32(a));
    let (full, none) = (all(255.0), all(0.0));
    let share = |a: __m128| _mm_mul_ps(a, _mm_set1_ps(1.0 / 255.0));
    // What a layer adds where nothing lies beneath.
    let bare = share(less(full, da));
    match MODE {
        composite::MULTIPLY => (more(bare, share(d)), less(none, share(d)), none),
        composite::SCREEN => (share(less(full, d)), none, none),
        composite::OVERLAY => {
            let k = share(either(_mm_cmplt_ps(more(d, d), da), d, less(da, d)));
            (more(bare, more(k, k)), less(none, k), none)
        }
        // (Qt's product is over 256; the alpha's is over 255 as it always is.)
        composite::EXCLUSION => (less(all(1.0), times(d, _mm_setr_ps(1.0 / 128.0, 1.0 / 128.0, 1.0 / 128.0, 1.0 / 255.0))), none, none),
        composite::HARD_LIGHT => {
            // (Its alpha has no bend, and nothing summed past it.)
            let twice = share(times(d, _mm_setr_ps(2.0, 2.0, 2.0, 1.0)));
            (more(bare, twice), less(none, share(d)), less(share(da), twice))
        }
        composite::SOFT_LIGHT => {
            // Qt's own steps, which are whole numbers.
            let own = whole(_mm_div_ps(times(d, full), _mm_max_ps(da, all(1.0))));
            let curve = more(times(less(times(own, all(16.0)), all(3060.0)), own), all(195_075.0));
            let curve = whole(times(times(curve, own), all(1.0 / 65025.0)));
            let root = less(whole(_mm_sqrt_ps(times(own, full))), own);
            let bright = share(share(times(da, either(_mm_cmple_ps(times(d, all(4.0)), da), curve, root))));
            let dark = share(share(times(d, less(full, own))));
            (more(bare, more(dark, dark)), less(none, dark), less(bright, dark))
        }
        ATOP => (share(da), less(none, share(d)), none),
        _ => (none, less(none, share(d)), none),
    }
}

/// Numbers of their own for the two of Qt's compositions composite.rs has none for: Clip to
/// Below and Cut Out Below.
const ATOP: i32 = -1;
const CUT_OUT: i32 = -2;

/// What the way Qt cuts a blend to a whole number makes of each that has anything there,
/// where that is not to the nearest; nothing where nothing lies beneath to blend with.
///
/// # Safety
/// None, as `slopes`.
#[inline(always)]
unsafe fn cut<const MODE: i32>(d: __m128, da: __m128) -> Option<__m128> {
    let by = |by: f32, beneath: __m128| Some(_mm_mul_ps(_mm_setr_ps(by, by, by, 0.0), _mm_min_ps(beneath, _mm_set1_ps(1.0))));
    match MODE {
        composite::SOFT_LIGHT => by(1.0 / 512.0 - 0.5, da),
        composite::EXCLUSION => by(0.494, d),
        _ => None,
    }
}

#[inline(always)]
fn row<const MODE: i32>(under: &mut [u8], sums: &mut [u16], mut past: Option<&mut [u16]>, samples: usize) {
    let share = 1.0 / samples as f32;
    for (k, (under, sums)) in under.chunks_mut(STRETCH / 2).zip(sums.chunks_mut(STRETCH / 2)).enumerate() {
        if clear(sums) {
            continue;
        }
        let from = k * STRETCH / 2;
        let mut past = past.as_deref_mut().map(|past| &mut past[from..from + sums.len()]);
        for (k, (under, sums)) in under.chunks_exact_mut(4).zip(sums.chunks_exact(4)).enumerate() {
            // SAFETY: four bytes and four sums each, read unaligned.
            unsafe {
                let none = _mm_setzero_si128();
                let word = |four: &[u16]| _mm_cvtepi32_ps(_mm_unpacklo_epi16(_mm_loadl_epi64(four.as_ptr().cast()), none));
                let d = i32::from_ne_bytes([under[0], under[1], under[2], under[3]]);
                let d = _mm_cvtepi32_ps(_mm_unpacklo_epi16(_mm_unpacklo_epi8(_mm_cvtsi32_si128(d), none), none));
                let s = word(sums);
                let (da, sa) = (_mm_shuffle_ps::<0xff>(d, d), _mm_shuffle_ps::<0xff>(s, s));
                let (a, b, c) = slopes::<MODE>(d, da);
                let mut goes = _mm_add_ps(_mm_mul_ps(s, a), _mm_mul_ps(sa, b));
                if let Some(past) = &past {
                    let past = word(&past[k * 4..k * 4 + 4]);
                    goes = _mm_add_ps(goes, _mm_mul_ps(past, c));
                    if let Some(cut) = cut::<MODE>(d, da) {
                        goes = _mm_add_ps(goes, _mm_mul_ps(_mm_shuffle_ps::<0xff>(past, past), cut));
                    }
                }
                let out = _mm_add_ps(_mm_add_ps(d, _mm_mul_ps(goes, _mm_set1_ps(share))), _mm_set1_ps(0.5));
                let out = _mm_cvttps_epi32(_mm_max_ps(_mm_min_ps(out, _mm_set1_ps(255.0)), _mm_setzero_ps()));
                let out = _mm_packs_epi32(out, out);
                under.copy_from_slice(&_mm_cvtsi128_si32(_mm_packus_epi16(out, out)).to_ne_bytes());
            }
        }
        sums.fill(0);
        if let Some(past) = &mut past {
            past.fill(0);
        }
    }
}

#[inline(always)]
fn clear(sums: &[u16]) -> bool {
    // SAFETY: sums seen as the bytes they are.
    nought(unsafe { std::slice::from_raw_parts(sums.as_ptr().cast(), std::mem::size_of_val(sums)) })
}

/// The mean of so many moments blended in `mode` with a row of what lies beneath, from their
/// sums, which are left clear: `past` those of `Summed::Sides`.
#[inline(always)]
pub(crate) fn lay(mode: Mode, under: &mut [u8], sums: &mut [u16], past: Option<&mut [u16]>, samples: usize) {
    use BlendMode as Q;
    let Mode::Qt(mode) = mode else { return };
    match mode {
        Q::Multiply => row::<{ composite::MULTIPLY }>(under, sums, past, samples),
        Q::Screen => row::<{ composite::SCREEN }>(under, sums, past, samples),
        Q::Overlay => row::<{ composite::OVERLAY }>(under, sums, past, samples),
        Q::Exclusion => row::<{ composite::EXCLUSION }>(under, sums, past, samples),
        Q::HardLight => row::<{ composite::HARD_LIGHT }>(under, sums, past, samples),
        Q::SoftLight => row::<{ composite::SOFT_LIGHT }>(under, sums, past, samples),
        Q::SourceAtop => row::<ATOP>(under, sums, past, samples),
        Q::DestinationOut => row::<CUT_OUT>(under, sums, past, samples),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::blend::Own;

    struct Rng(u64);
    impl Rng {
        fn below(&mut self, n: u32) -> u8 {
            self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            ((self.0 >> 33) % u64::from(n)) as u8
        }
        /// A pixel whose colours are within its alpha: clear, full or anything between.
        fn pixel(&mut self) -> [u8; 4] {
            let alpha = match self.below(4) {
                0 => 0,
                1 => 255,
                _ => self.below(256),
            };
            let mut colour = || self.below(u32::from(alpha) + 1);
            [colour(), colour(), colour(), alpha]
        }
    }

    const ONCE: [BlendMode; 8] = [
        BlendMode::Multiply,
        BlendMode::Screen,
        BlendMode::Overlay,
        BlendMode::Exclusion,
        BlendMode::HardLight,
        BlendMode::SoftLight,
        BlendMode::SourceAtop,
        BlendMode::DestinationOut,
    ];

    /// What a mode makes of a colour and an alpha, all of 0 to 1, by the book.
    fn book(mode: BlendMode, d: f64, da: f64, s: f64, sa: f64) -> f64 {
        use BlendMode as Q;
        let bare = s * (1.0 - da) + d * (1.0 - sa);
        let hard = |s: f64, sa: f64, d: f64, da: f64| if 2.0 * s < sa { 2.0 * s * d } else { sa * da - 2.0 * (da - d) * (sa - s) };
        match mode {
            Q::Multiply => bare + s * d,
            Q::Screen => s + d - s * d,
            Q::Overlay => bare + hard(d, da, s, sa),
            Q::Exclusion => s + d - 2.0 * s * d,
            Q::HardLight => bare + hard(s, sa, d, da),
            Q::SoftLight => {
                let own = if da > 0.0 { d / da } else { 0.0 };
                let far = if 4.0 * own <= 1.0 { ((16.0 * own - 12.0) * own + 3.0) * own } else { own.sqrt() - own };
                bare + d * sa + if 2.0 * s < sa { d * (2.0 * s - sa) * (1.0 - own) } else { da * (2.0 * s - sa) * far }
            }
            Q::SourceAtop => s * da + d * (1.0 - sa),
            Q::DestinationOut => d * (1.0 - sa),
            _ => unreachable!(),
        }
    }

    /// The alpha it leaves.
    fn covered(mode: BlendMode, da: f64, sa: f64) -> f64 {
        match mode {
            BlendMode::SourceAtop => da,
            BlendMode::DestinationOut => da * (1.0 - sa),
            _ => sa + da - sa * da,
        }
    }

    fn at_once(mode: Mode, under: &[u8], moments: &[Vec<u8>]) -> Vec<u8> {
        let (mut out, mut sums, mut past) = (under.to_vec(), vec![0u16; under.len()], vec![0u16; under.len()]);
        for moment in moments {
            let mut moment = moment.clone();
            add_sides_and_clear(&mut sums, &mut past, &mut moment, 255);
            assert!(nought(&moment));
        }
        let sides = Summed::of(mode, moments.len()) == Summed::Sides;
        lay(mode, &mut out, &mut sums, sides.then_some(&mut past[..]), moments.len());
        assert!(sums.iter().all(|&sum| sum == 0) && (!sides || past.iter().all(|&sum| sum == 0)));
        out
    }

    fn one_by_one(mode: Mode, under: &[u8], moments: &[Vec<u8>]) -> Vec<u8> {
        let mut sums = vec![0u32; under.len()];
        for moment in moments {
            let mut laid = under.to_vec();
            blend::lay_rows(&mut laid, moment, under.len() / 4, (0, under.len() / 4), mode);
            sums.iter_mut().zip(&laid).for_each(|(sum, &v)| *sum += u32::from(v));
        }
        let count = moments.len() as u32;
        sums.iter().map(|sum| ((sum + count / 2) / count) as u8).collect()
    }

    /// The one blend is the mean of the blends, by the book: rounded once, and so nearer to
    /// it than when each is rounded.
    #[test]
    fn it_is_the_mean_of_the_blends() {
        let mut rng = Rng(7);
        const PIXELS: usize = 6000;
        for mode in ONCE {
            for count in [2, 7, 16, 48] {
                let under: Vec<u8> = (0..PIXELS).flat_map(|_| rng.pixel()).collect();
                let moments: Vec<Vec<u8>> = (0..count).map(|_| (0..PIXELS).flat_map(|_| rng.pixel()).collect()).collect();
                let (once, each) = (at_once(Mode::Qt(mode), &under, &moments), one_by_one(Mode::Qt(mode), &under, &moments));
                let (mut far, mut far_each, mut apart) = (0.0f64, 0.0f64, 0);
                let (mut all, mut all_each) = (0.0, 0.0);
                for (k, (&once, &each)) in once.iter().zip(&each).enumerate() {
                    let of = |v: u8| f64::from(v) / 255.0;
                    let (d, da) = (of(under[k]), of(under[k | 3]));
                    let blended = |m: &Vec<u8>| if k % 4 == 3 { covered(mode, da, of(m[k])) } else { book(mode, d, da, of(m[k]), of(m[k | 3])) };
                    let mean = moments.iter().map(blended).sum::<f64>() * 255.0 / count as f64;
                    let (off, off_each) = ((f64::from(once) - mean).abs(), (f64::from(each) - mean).abs());
                    (far, far_each, apart) = (far.max(off), far_each.max(off_each), apart.max(once.abs_diff(each)));
                    (all, all_each) = (all + off, all_each + off_each);
                }
                // (Qt cuts these two in ways of its own, and a layer that goes is to look as
                // one that stands does.)
                let most = match mode {
                    BlendMode::SoftLight => 2.0,
                    BlendMode::Exclusion => 3.0,
                    _ => 0.502,
                };
                assert!(far <= most && apart <= 1, "{mode:?}, {count} moments: {far:.3} off, {far_each:.3} one by one, {apart} apart");
                // (Of two blends cut to whole ones the mean is a half as often as not, and
                // rounded up again.)
                let more = match (mode, count) {
                    (BlendMode::SoftLight, 2) => 1.3,
                    (BlendMode::SoftLight, _) => 1.05,
                    _ => 1.01,
                };
                assert!(all <= all_each * more, "{mode:?}, {count} moments: {:.4} off on the mean, {:.4} one by one", all / once.len() as f64, all_each / each.len() as f64);
            }
        }
    }

    /// Where every moment is the same it is what the mode makes of one.
    #[test]
    fn what_stands_still_is_as_one_blend_has_it() {
        let mut rng = Rng(11);
        for mode in ONCE {
            for count in [2, 9, 48] {
                let under: Vec<u8> = (0..20_000).flat_map(|_| rng.pixel()).collect();
                let moment: Vec<u8> = (0..20_000).flat_map(|_| rng.pixel()).collect();
                let mut one = under.clone();
                blend::lay_rows(&mut one, &moment, 20_000, (0, 20_000), Mode::Qt(mode));
                let once = at_once(Mode::Qt(mode), &under, &vec![moment.clone(); count]);
                let apart: Vec<u8> = once.iter().zip(&one).map(|(a, b)| a.abs_diff(*b)).collect();
                let differ = apart.iter().filter(|&&off| off > 0).count();
                // (Qt's way of dividing by 255 is not the nearest for every number, and where
                // Soft Light is cut to a whole one a hair may tell.)
                let few = apart.len() / if mode == BlendMode::SoftLight { 200 } else { 1000 };
                assert!(differ <= few && apart.iter().all(|&off| off <= 1), "{mode:?}: {differ} of {} differ", apart.len());
            }
        }
    }

    /// Sixteen bytes at a time and one by one are the same, however many there are.
    #[test]
    fn what_is_past_the_bend_is_summed_alike() {
        let mut rng = Rng(3);
        for width in (0..40).chain([63, 64, 65]) {
            for fade in [255, 254, 100, 1] {
                let mut bytes: Vec<u8> = (0..width).flat_map(|_| rng.pixel()).collect();
                let (mut sums, mut past) = (vec![3u16; width * 4], vec![5u16; width * 4]);
                let want: Vec<(u16, u16)> = (0..width * 4)
                    .map(|k| {
                        let faded = |v: u8| u16::from(((u32::from(v) * fade + ((u32::from(v) * fade) >> 8) + 0x80) >> 8) as u8);
                        let (v, alpha) = (faded(bytes[k]), faded(bytes[k | 3]));
                        (3 + v, 5 + if k % 4 == 3 { alpha.min(1) } else { (2 * v).saturating_sub(alpha) })
                    })
                    .collect();
                add_sides_and_clear(&mut sums, &mut past, &mut bytes, fade);
                assert_eq!(sums.into_iter().zip(past).collect::<Vec<_>>(), want, "{width} pixels at {fade}");
                assert!(nought(&bytes));
            }
        }
    }

    /// What each moment changes added up is the mean of the blends to the bit, in every mode.
    #[test]
    fn what_each_changes_is_added_up() {
        let mut rng = Rng(5);
        let modes = [BlendMode::Plus, BlendMode::Darken, BlendMode::Lighten, BlendMode::ColorDodge, BlendMode::ColorBurn, BlendMode::Difference, BlendMode::Screen].map(Mode::Qt);
        for mode in modes.into_iter().chain([Own::LinearBurn, Own::HardMix, Own::Hue].map(Mode::Own)) {
            let (width, tall, count) = (37, 5, 9);
            let under: Vec<u8> = (0..width * tall).flat_map(|_| rng.pixel()).collect();
            let (x0, x1) = (3, 31);
            let (mut sums, mut held) = (vec![0u16; under.len()], vec![0u8; under.len()]);
            let mut moments = Vec::new();
            for _ in 0..count {
                let within = |k: usize| (x0..x1).contains(&(k % width));
                let mut moment: Vec<u8> = (0..width * tall).flat_map(|k| if within(k) { rng.pixel() } else { [0; 4] }).collect();
                moments.push(moment.clone());
                add_changes(&mut sums, &under, &mut moment, &mut held, width, (x0, x1), 255, mode);
                assert!(nought(&moment));
            }
            let mean: Vec<u8> = sums.iter().zip(&under).map(|(sum, &d)| ((u32::from(sum.wrapping_add(u16::from(d) * count as u16)) + count / 2) / count) as u8).collect();
            assert!(mean == one_by_one(mode, &under, &moments), "{mode:?}");
        }
    }
}
