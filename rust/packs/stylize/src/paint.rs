//! Paint Strokes: its strokes laid on the picture.
//!
//! A stroke takes a dozen sums and a root for every pixel it may touch, and at the density it
//! comes with four strokes lie over one another everywhere. So the strokes are first gone
//! through from the topmost down, with a bit for every pixel, to find which of their rows are
//! seen at all and from where to where: nothing is seen of what lies under a pixel that is
//! covered whole. What is seen is then laid in its order, four pixels at a time and without
//! asking anything of any one of them. The sums that are left are the ones there always were,
//! in the order they always had, so the picture is the same to the bit.

use wavy_lanes::*;
use wavy_sdk::{max, min, trunc_i32, Pixels};

/// How many rows are painted at a time.
const BAND: i32 = 16;

#[derive(Clone, Copy, Default)]
pub(crate) struct Stroke {
    pub(crate) x: f32,
    pub(crate) y: f32,
    pub(crate) dx: f32,
    pub(crate) dy: f32,
    pub(crate) half: f32,
    pub(crate) radius: f32,
    pub(crate) colour: [f32; 4],
    pub(crate) hairs: [f32; 6], // how light each bristle's streak is, across the stroke
    pub(crate) top: i32,
    pub(crate) bottom: i32, // the rows it may touch
    // Where a row `oy` below its middle crosses its box, turned with it: along within the half
    // length and its round end, across within the radius. Either is so far about a place that
    // moves so much with every row.
    along: (f32, f32),
    across: (f32, f32),
    // Its middle, half as wide as this about the same two places and in no row farther from
    // its own than that, is covered whole: nothing under it is seen.
    middle: (f32, f32, f32),
}
impl Stroke {
    /// What follows from its place, way and size.
    pub(crate) fn measure(&mut self) {
        // The way and the half width, along a row, of the band round a line: where |offset *
        // oy + slope * ox| is no more than `limit`. (A row that such a band runs along is all
        // within it: the stroke's own rows are the limit there.)
        let band = |slope: f32, offset: f32, limit: f32| {
            if slope.abs() < 1e-6 {
                (0.0, f32::MAX)
            } else {
                (-offset / slope, limit / slope.abs())
            }
        };
        // Half a pixel past its outline is where it ends; a little more, for rounding.
        let reach = self.radius + 0.51;
        self.along = band(self.dx, self.dy, self.half + reach);
        self.across = band(-self.dy, self.dx, reach);
        // Between its ends, and as broad as it is there, where it is narrowest: that much is
        // covered whole. A little less, for rounding.
        let (along, across) = (self.half - 0.01, self.radius * 0.75 - 0.51);
        self.middle = if along <= 0.0 || across <= 0.0 {
            (0.0, 0.0, -1.0)
        } else {
            // One that runs along the rows, or straight down, is bounded by its rows.
            let (level, upright) = (self.dy.abs() < 1e-6, self.dx.abs() < 1e-6);
            (
                if upright { f32::MAX } else { along / self.dx.abs() },
                if level { f32::MAX } else { across / self.dy.abs() },
                if level {
                    across
                } else if upright {
                    along
                } else {
                    f32::MAX
                },
            )
        };
    }
}

/// Each band of rows' strokes, in the order they are laid.
pub(crate) struct Bands {
    strokes: Vec<u32>,
    start: Vec<usize>,
}
impl Bands {
    pub(crate) fn new(made: &[Stroke], order: &[u32], height: i32) -> Bands {
        // Counted, then filled.
        let bands = ((height + BAND - 1) / BAND) as usize;
        let mut start = vec![0usize; bands + 1];
        for &q in order {
            let s = &made[q as usize];
            for b in s.top / BAND..=s.bottom / BAND {
                start[b as usize + 1] += 1;
            }
        }
        for b in 1..=bands {
            start[b] += start[b - 1];
        }
        let mut strokes = vec![0u32; start[bands]];
        let mut next: Vec<usize> = start[..bands].to_vec();
        for &q in order {
            let s = &made[q as usize];
            for b in s.top / BAND..=s.bottom / BAND {
                strokes[next[b as usize]] = q;
                next[b as usize] += 1;
            }
        }
        Bands { strokes, start }
    }
    fn of(&self, b: i32) -> &[u32] {
        &self.strokes[self.start[b as usize]..self.start[b as usize + 1]]
    }
}

/// A row of a stroke that is seen, from one pixel to another.
#[derive(Clone, Copy)]
struct Seen {
    stroke: u32,
    y: i32,
    from: i32,
    to: i32,
}

/// The pixels of a row, a bit each: set, nothing laid under what is there is seen. Read and set
/// through eight bytes from the one the first of them is in, so there are eight bytes more than
/// the row needs.
struct Shut<'a>(&'a mut [u8]);
impl Shut<'_> {
    /// How many pixels eight bytes hold wherever the first of them is.
    const RUN: i32 = 56;
    #[inline(always)]
    fn bytes(&mut self, x: i32) -> &mut [u8; 8] {
        (&mut self.0[x as usize >> 3..][..8]).try_into().unwrap()
    }
    /// The first and the last pixel from `x0` to `x1` that is not.
    #[inline(always)]
    fn open(&mut self, x0: i32, x1: i32) -> Option<(i32, i32)> {
        let (mut first, mut last) = (i32::MAX, 0);
        let mut x = x0;
        while x <= x1 {
            let n = min(x1 - x + 1, Self::RUN);
            let open = !(u64::from_le_bytes(*self.bytes(x)) >> (x & 7)) & ((1 << n) - 1);
            if open != 0 {
                first = min(first, x + open.trailing_zeros() as i32);
                last = x + 63 - open.leading_zeros() as i32;
            }
            x += n;
        }
        (first != i32::MAX).then_some((first, last))
    }
    #[inline(always)]
    fn shut(&mut self, x0: i32, x1: i32) {
        let mut x = x0;
        while x <= x1 {
            let n = min(x1 - x + 1, Self::RUN);
            let bytes = self.bytes(x);
            *bytes = (u64::from_le_bytes(*bytes) | (((1u64 << n) - 1) << (x & 7))).to_le_bytes();
            x += n;
        }
    }
}

/// The strokes laid on rows `begin..end` of a picture `width` pixels wide.
///
/// # Safety
/// Those rows are there and this worker's alone.
#[inline(always)]
pub(crate) unsafe fn lay(rows: Pixels, width: i32, begin: i32, end: i32, bristles: f32, made: &[Stroke], bands: &Bands) {
    let wide = width as usize / 8 + 9;
    let mut shut = vec![0u8; BAND as usize * wide];
    let mut seen: Vec<Seen> = Vec::new();
    for b in begin / BAND..=(end - 1) / BAND {
        let rows_from = max(begin, b * BAND);
        let rows_to = min(end, (b + 1) * BAND);
        shut.fill(0);
        seen.clear();
        for &q in bands.of(b).iter().rev() {
            let s = &made[q as usize];
            for y in max(rows_from, s.top)..=min(rows_to - 1, s.bottom) {
                let oy = y as f32 + 0.5 - s.y;
                let (along, across) = (oy * s.along.0, oy * s.across.0);
                // The first and the last pixel no farther than that from the two places.
                // (Neither is let go farther past the row than it takes to be past it.)
                let (left, right) = (-s.x - 1.0, width as f32 - s.x + 1.0);
                let within = {
                    #[inline(always)]
                    |half_along: f32, half_across: f32| {
                        let lo = min(max(max(along - half_along, across - half_across), left), right);
                        let hi = max(min(min(along + half_along, across + half_across), right), left);
                        (max(0, trunc_i32((s.x + lo - 0.5).ceil())), min(width - 1, trunc_i32((s.x + hi - 0.5).floor())))
                    }
                };
                let (x0, x1) = within(s.along.1, s.across.1);
                let mut row = Shut(&mut shut[(y - rows_from) as usize * wide..][..wide]);
                let Some((from, to)) = row.open(x0, x1) else { continue };
                seen.push(Seen { stroke: q, y, from, to });
                if oy.abs() <= s.middle.2 {
                    let (x0, x1) = within(s.middle.0, s.middle.1);
                    row.shut(x0, x1);
                }
            }
        }
        for &Seen { stroke, y, from, to } in seen.iter().rev() {
            let s = &made[stroke as usize];
            let oy = y as f32 + 0.5 - s.y;
            let o = rows.floats(y, width as usize * 4);
            for x in (from..=to).step_by(4) {
                let o = &mut o[x as usize * 4..];
                // Four pixels; at the end of a row, a copy of those there are.
                if o.len() >= 16 {
                    four(s, bristles, oy, x, o.as_mut_ptr());
                } else {
                    let mut few = [0.0f32; 16];
                    few[..o.len()].copy_from_slice(o);
                    four(s, bristles, oy, x, few.as_mut_ptr());
                    o.copy_from_slice(&few[..o.len()]);
                }
            }
        }
    }
}

/// A stroke laid on four pixels of a row, from `x` on, `oy` below its middle. Nothing is asked
/// of any one of them: one that it does not cover is laid with none of it.
///
/// # Safety
/// The processor has SSE, as every one of x86-64 does, and `d` holds four pixels.
#[inline(always)]
unsafe fn four(s: &Stroke, bristles: f32, oy: f32, x: i32, d: *mut f32) {
    let one = _mm_set1_ps(1.0);
    let nought = _mm_setzero_ps();
    let half = _mm_set1_ps(0.5);
    let places = _mm_cvtepi32_ps(_mm_add_epi32(_mm_set1_epi32(x), _mm_setr_epi32(0, 1, 2, 3)));
    let ox = _mm_sub_ps(_mm_add_ps(places, half), _mm_set1_ps(s.x));
    let t = _mm_add_ps(_mm_mul_ps(ox, _mm_set1_ps(s.dx)), _mm_set1_ps(oy * s.dy));
    let side = _mm_sub_ps(_mm_set1_ps(oy * s.dx), _mm_mul_ps(ox, _mm_set1_ps(s.dy)));
    let tc = _mm_min_ps(_mm_max_ps(t, _mm_set1_ps(-s.half)), _mm_set1_ps(s.half));
    let u = if s.half > 0.0 { _mm_div_ps(tc, _mm_set1_ps(s.half)) } else { nought };
    let along = _mm_sub_ps(t, tc);
    // A little narrower towards its ends, as a brush lifts.
    let radius = _mm_mul_ps(_mm_set1_ps(s.radius), _mm_sub_ps(one, _mm_mul_ps(_mm_mul_ps(_mm_set1_ps(0.25), u), u)));
    let far = _mm_add_ps(_mm_mul_ps(along, along), _mm_mul_ps(side, side));
    let outer = _mm_add_ps(radius, half);
    let touched = _mm_cmplt_ps(far, _mm_mul_ps(outer, outer));
    let inner = _mm_sub_ps(radius, half);
    let whole = _mm_and_ps(_mm_cmpgt_ps(inner, nought), _mm_cmple_ps(far, _mm_mul_ps(inner, inner)));
    let edge = _mm_min_ps(_mm_max_ps(_mm_sub_ps(outer, _mm_sqrt_ps(far)), nought), one);
    let cover = _mm_and_ps(touched, _mm_or_ps(_mm_and_ps(whole, one), _mm_andnot_ps(whole, edge)));
    let mut shade = one;
    if bristles > 0.0 {
        let place = _mm_div_ps(side, _mm_set1_ps(max(0.5f32, s.radius)));
        let place = _mm_mul_ps(_mm_add_ps(_mm_min_ps(_mm_max_ps(place, _mm_set1_ps(-1.0)), one), one), _mm_set1_ps(2.5));
        let hair = _mm_cvttps_epi32(_mm_min_ps(place, _mm_set1_ps(4.0)));
        let f = _mm_sub_ps(place, _mm_cvtepi32_ps(hair));
        let hair: [i32; 4] = std::mem::transmute(hair);
        let light = |i: usize, next: usize| s.hairs[(hair[i] as usize + next).min(5)];
        let low = _mm_setr_ps(light(0, 0), light(1, 0), light(2, 0), light(3, 0));
        let high = _mm_setr_ps(light(0, 1), light(1, 1), light(2, 1), light(3, 1));
        let light = _mm_sub_ps(_mm_add_ps(low, _mm_mul_ps(_mm_sub_ps(high, low), f)), half);
        shade = _mm_add_ps(one, _mm_mul_ps(_mm_set1_ps(bristles * 0.7), light));
    }
    let colour = _mm_loadu_ps(s.colour.as_ptr());
    let alpha = _mm_set1_ps(s.colour[3]);
    let (cover, shade): ([f32; 4], [f32; 4]) = (std::mem::transmute(cover), std::mem::transmute(shade));
    for i in 0..4 {
        let (cover, shade, d) = (cover[i], shade[i], d.add(i * 4));
        // (The alpha takes no shade.)
        let lit = _mm_min_ps(_mm_mul_ps(colour, _mm_setr_ps(shade, shade, shade, 1.0)), alpha);
        let under = _mm_mul_ps(_mm_loadu_ps(d), _mm_set1_ps(1.0 - cover));
        _mm_storeu_ps(d, _mm_add_ps(_mm_mul_ps(lit, _mm_set1_ps(cover)), under));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use wavy_sdk::clamp;

    /// One stroke on one pixel, as it is meant.
    fn one(s: &Stroke, bristles: f32, x: i32, y: i32, d: &mut [f32]) {
        let (ox, oy) = (x as f32 + 0.5 - s.x, y as f32 + 0.5 - s.y);
        let (t, side) = (ox * s.dx + oy * s.dy, oy * s.dx - ox * s.dy);
        let tc = clamp(t, -s.half, s.half);
        let u = if s.half > 0.0 { tc / s.half } else { 0.0 };
        let along = t - tc;
        let radius = s.radius * (1.0 - 0.25 * u * u);
        let far = along * along + side * side;
        let (outer, inner) = (radius + 0.5, radius - 0.5);
        if far >= outer * outer {
            return;
        }
        let cover = if inner > 0.0 && far <= inner * inner { 1.0 } else { clamp(outer - far.sqrt(), 0.0, 1.0) };
        let mut shade = 1.0;
        if bristles > 0.0 {
            let place = (clamp(side / max(0.5f32, s.radius), -1.0, 1.0) + 1.0) * 2.5;
            let hair = min(4, trunc_i32(place)) as usize;
            shade = 1.0 + bristles * 0.7 * (s.hairs[hair] + (s.hairs[hair + 1] - s.hairs[hair]) * (place - hair as f32) - 0.5);
        }
        for c in 0..4 {
            let lit = if c < 3 { min(s.colour[3], s.colour[c] * shade) } else { s.colour[3] };
            d[c] = lit * cover + d[c] * (1.0 - cover);
        }
    }

    /// What is seen of the strokes, laid four pixels at a time, is what laying every one of
    /// them on every pixel makes, whatever their sizes and ways and however the rows are dealt
    /// out: those that run along the rows or straight down, those too thin to hide anything,
    /// and those longer than the bits are read at a time.
    #[test]
    fn what_is_seen_is_what_laying_them_all_makes() {
        let mut seed = 11u32;
        let mut roll = move |n: i32| {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            ((seed >> 8) % n as u32) as i32
        };
        for n in 0..400 {
            let (w, h) = [(1, 1), (3, 5), (16, 9), (57, 40), (131, 70), (200, 33)][n % 6];
            let (length, breadth) = ([2, 9, 40, 150][roll(4) as usize], [1, 3, 8, 30][roll(4) as usize]);
            let bristles = [0.0, 0.3, 1.0][roll(3) as usize];
            let made: Vec<Stroke> = (0..1 + roll(120))
                .map(|_| {
                    let turn = [0.0, 0.25, 0.5, roll(1000) as f64 / 1000.0][roll(4) as usize] * std::f64::consts::TAU;
                    let mut s = Stroke {
                        x: roll(w * 64) as f32 / 64.0,
                        y: roll(h * 64) as f32 / 64.0,
                        dx: turn.cos() as f32,
                        dy: turn.sin() as f32,
                        half: length as f32 * (0.4 + roll(100) as f32 / 500.0),
                        radius: breadth as f32 * 0.5,
                        ..Stroke::default()
                    };
                    let alpha = [1.0, roll(100) as f32 / 100.0][roll(2) as usize];
                    s.colour = [roll(100) as f32 / 100.0 * alpha, roll(300) as f32 / 100.0 * alpha, 0.0, alpha];
                    s.hairs = std::array::from_fn(|_| roll(1000) as f32 / 1000.0);
                    let reach = s.dy.abs() * s.half + s.radius + 1.0;
                    s.top = max(0, (s.y - reach).floor() as i32);
                    s.bottom = min(h - 1, (s.y + reach).ceil() as i32);
                    s.measure();
                    s
                })
                .collect();
            let order: Vec<u32> = (0..made.len() as u32).collect();
            let under: Vec<f32> = (0..w * h * 4).map(|_| roll(1000) as f32 / 1000.0).collect();
            let mut wanted = under.clone();
            for s in &made {
                for (at, d) in wanted.chunks_exact_mut(4).enumerate() {
                    one(s, bristles, at as i32 % w, at as i32 / w, d);
                }
            }
            let mut got = under;
            let bands = Bands::new(&made, &order, h);
            let cut = roll(h);
            for (begin, end) in [(0, cut), (cut, h)] {
                if begin < end {
                    unsafe { lay(Pixels::new(got.as_mut_ptr().cast(), w * 16), w, begin, end, bristles, &made, &bands) };
                }
            }
            for (at, (got, wanted)) in got.iter().zip(&wanted).enumerate() {
                let (x, y) = (at as i32 / 4 % w, at as i32 / 4 / w);
                assert!(got == wanted, "{n}: {got} for {wanted} at {x}, {y} of {w}x{h}, strokes {length} by {breadth}");
            }
        }
    }
}
