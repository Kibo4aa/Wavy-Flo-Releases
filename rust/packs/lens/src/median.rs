//! The middle value over the round patch of radius 2, the 21 pixels Median and Dust
//! Removal come with, without counting them into bins one by one.
//!
//! What is found is what the counting finds: of the 256 bins the values fall in, the one
//! the middle value is in, and the mean of those of the 21 that fall in it. A bin is a
//! byte, so sixteen channels go at once, thirty-two on AVX2. Every column of the picture
//! is put in order once, the five it has on these rows and the three in the middle of
//! them, and the five patches it is in share that; the middle of the five columns of a
//! patch is then found with as many steps whatever they hold (`MERGED`).

use crate::{Hold, Pixels};
use wavy_sdk::{for_rows, Context};

/// How far the patch goes either side, and the rows it has.
const REACH: usize = 2;
const ROWS: usize = 2 * REACH + 1;
/// How far each of its rows does: x^2 + y^2 <= 6.
const ACROSS: [usize; ROWS] = [1, 2, 2, 2, 1];
/// So many channels at a time. (Of a loop over fewer the compiler makes single steps, one
/// after another, before it comes to laying them side by side: that is three times slower.)
const LANES: usize = 64;

/// Puts two of `v` in order, for each pair named, one pair after another.
macro_rules! in_order {
    ($v:ident: $(($i:literal, $j:literal)),*) => {
        $(($v[$i], $v[$j]) = ($v[$i].min($v[$j]), $v[$i].max($v[$j]));)*
    };
}

/// The middle one of 21 that lie in five columns: `a`, `b` and `c` of five and `d` and `e`
/// of three, each from low to high.
#[inline(always)]
fn middle_of_columns(a: [u8; 5], b: [u8; 5], c: [u8; 5], d: [u8; 3], e: [u8; 3]) -> u8 {
    // The three long ones merged, a with b and then with c (Batcher's way, whose pairs are
    // the same whatever the values), and the two short ones.
    let mut l = [a[0], a[1], a[2], a[3], a[4], b[0], b[1], b[2], b[3], b[4], c[0], c[1], c[2], c[3], c[4]];
    in_order!(l: (0, 5), (4, 9), (4, 5), (2, 7), (2, 4), (7, 5), (1, 6), (3, 8), (3, 6), (1, 2), (3, 4), (6, 7), (8, 5));
    in_order!(l: (0, 10), (5, 10), (4, 14), (4, 5), (14, 10), (2, 12), (7, 12), (2, 4), (7, 5), (12, 14), (1, 11), (9, 11));
    in_order!(l: (6, 9), (3, 13), (8, 13), (3, 6), (8, 9), (13, 11), (1, 2), (3, 4), (6, 7), (8, 5), (9, 12), (13, 14), (11, 10));
    let mut s = [d[0], d[1], d[2], e[0], e[1], e[2]];
    in_order!(s: (0, 3), (2, 5), (2, 3), (1, 4), (1, 2), (4, 3));
    // Where they lie now, from low to high: l at 0 1 2 3 4 6 7 8 5 9 12 13 14 11 10, s at
    // 0 1 2 4 3 5. The eleventh of all is the least of "the higher of the j-th of the
    // short and the (11 - j)-th of the long ones".
    let mut middle = l[12];
    for (short, long) in [(s[0], l[9]), (s[1], l[5]), (s[2], l[8]), (s[4], l[7]), (s[3], l[6]), (s[5], l[4])] {
        middle = middle.min(short.max(long));
    }
    middle
}

/// A row of the picture as the patches read it: the bin of every value and how far past
/// its bin's start it is (exactly), with the pixels it is held at out past its ends.
struct Row {
    of: i32,
    bins: Vec<u8>,
    past: Vec<f32>,
}

impl Row {
    #[inline(always)]
    fn take(&mut self, y: i32, row: &[f32], hold: Hold) {
        if self.of == y {
            return;
        }
        self.of = y;
        let (left, right) = (hold.left as usize * 4, hold.right as usize * 4);
        let start = REACH * 4 + left;
        let end = start + right - left;
        for ((bin, past), &v) in self.bins[start..end].iter_mut().zip(&mut self.past[start..end]).zip(&row[left..right]) {
            // (To a whole number of 32 bits first: that is one instruction, to a byte many.)
            let b = if v > 0.0 { (v.min(1.0) * 255.99) as i32 } else { 0 };
            *bin = b as u8;
            *past = v - b as f32 * (1.0 / 256.0);
        }
        for (first, held) in [(0..start, start), (end..self.bins.len(), end - 4)] {
            for i in first {
                self.bins[i] = self.bins[held + i % 4];
                self.past[i] = self.past[held + i % 4];
            }
        }
    }
}

/// The middle values of `source` over a patch of radius 2 round every pixel, read inside
/// `hold`, written into the layer.
pub(crate) fn of_21(source: &[f32], rows: Pixels, width: i32, height: i32, context: &Context, hold: Hold) {
    let line = width as usize * 4;
    // A row with the patch's reach on both sides, and full runs of `LANES` to its end.
    let full = line.next_multiple_of(LANES) + 2 * REACH * 4;
    for_rows(
        context,
        height,
        #[inline(always)]
        |begin, end| {
            let mut read: [Row; ROWS] = std::array::from_fn(|_| Row { of: -1, bins: vec![0; full], past: vec![0.0; full] });
            let mut tall: [Vec<u8>; 5] = std::array::from_fn(|_| vec![0; full]);
            let mut short: [Vec<u8>; 3] = std::array::from_fn(|_| vec![0; full]);
            for y in begin..end {
                let at: [usize; ROWS] = std::array::from_fn(|k| {
                    let y = (y + k as i32 - REACH as i32).clamp(hold.top, hold.bottom - 1);
                    read[y as usize % ROWS].take(y, &source[y as usize * line..][..line], hold);
                    y as usize % ROWS
                });
                let bins: [&[u8]; ROWS] = std::array::from_fn(|k| &read[at[k]].bins[..full]);
                let past: [&[f32]; ROWS] = std::array::from_fn(|k| &read[at[k]].past[..full]);
                columns(&bins, &mut tall, &mut short);
                // SAFETY: row y of the host's picture, this worker's alone.
                let out = unsafe { rows.floats(y, line) };
                for (n, out) in out.chunks_mut(LANES).enumerate() {
                    let middle = middles(&tall, &short, n * LANES);
                    out.copy_from_slice(&means(&bins, &past, &middle, n * LANES)[..out.len()]);
                }
            }
        },
    );
}

/// `LANES` channels of a row from `from` on.
#[inline(always)]
fn run<T>(row: &[T], from: usize) -> &[T; LANES] {
    row[from..from + LANES].try_into().unwrap()
}

/// Every column's five values from low to high, and the three in the middle of it.
#[inline(always)]
fn columns(bins: &[&[u8]; ROWS], tall: &mut [Vec<u8>; 5], short: &mut [Vec<u8>; 3]) {
    let full = bins[0].len();
    let mut from = 0;
    while from < full {
        // (The last run ends where the row does, over some of the one before it.)
        from = from.min(full - LANES);
        let r = [run(bins[0], from), run(bins[1], from), run(bins[2], from), run(bins[3], from), run(bins[4], from)];
        // Into arrays of its own: those lie apart from what is read, and the compiler knows it.
        let (mut t, mut s) = ([[0u8; LANES]; 5], [[0u8; LANES]; 3]);
        for i in 0..LANES {
            let mut v = [r[0][i], r[4][i], r[1][i], r[2][i], r[3][i]];
            in_order!(v: (0, 1), (3, 4), (2, 4), (2, 3));
            (s[0][i], s[1][i], s[2][i]) = (v[2], v[3], v[4]);
            in_order!(v: (1, 4), (0, 3), (0, 2), (1, 3), (1, 2));
            (t[0][i], t[1][i], t[2][i], t[3][i], t[4][i]) = (v[0], v[1], v[2], v[3], v[4]);
        }
        for k in 0..5 {
            tall[k][from..from + LANES].copy_from_slice(&t[k]);
        }
        for k in 0..3 {
            short[k][from..from + LANES].copy_from_slice(&s[k]);
        }
        from += LANES;
    }
}

/// The bin the middle value of each patch is in, for `LANES` channels from `from` on.
#[inline(always)]
fn middles(tall: &[Vec<u8>; 5], short: &[Vec<u8>; 3], from: usize) -> [u8; LANES] {
    let long = |dx: usize| {
        let from = from + dx * 4;
        [run(&tall[0], from), run(&tall[1], from), run(&tall[2], from), run(&tall[3], from), run(&tall[4], from)]
    };
    let brief = |dx: usize| {
        let from = from + dx * 4;
        [run(&short[0], from), run(&short[1], from), run(&short[2], from)]
    };
    let (a, b, c, d, e) = (long(1), long(2), long(3), brief(0), brief(4));
    let mut found = [0u8; LANES];
    for i in 0..LANES {
        found[i] = middle_of_columns(
            [a[0][i], a[1][i], a[2][i], a[3][i], a[4][i]],
            [b[0][i], b[1][i], b[2][i], b[3][i], b[4][i]],
            [c[0][i], c[1][i], c[2][i], c[3][i], c[4][i]],
            [d[0][i], d[1][i], d[2][i]],
            [e[0][i], e[1][i], e[2][i]],
        );
    }
    found
}

/// The means of those of each patch's values that fall in its middle bin, for the `LANES`
/// channels from `from` on.
#[inline(always)]
fn means(bins: &[&[u8]; ROWS], past: &[&[f32]; ROWS], middle: &[u8; LANES], from: usize) -> [f32; LANES] {
    let (mut sum, mut count) = ([0.0f32; LANES], [0u8; LANES]);
    for ((bins, past), across) in bins.iter().zip(past).zip(ACROSS) {
        for dx in REACH - across..=REACH + across {
            add(run(bins, from + dx * 4), run(past, from + dx * 4), middle, &mut sum, &mut count);
        }
    }
    std::array::from_fn(|i| f32::from(middle[i]) * (1.0 / 256.0) + sum[i] / f32::from(count[i]))
}

/// One of the patch's pixels, for `LANES` channels: added where its bin is the middle one.
#[inline(always)]
fn add(bin: &[u8; LANES], past: &[f32; LANES], middle: &[u8; LANES], sum: &mut [f32; LANES], count: &mut [u8; LANES]) {
    // (Two loops, each over lanes of one size.)
    for i in 0..LANES {
        count[i] += u8::from(bin[i] == middle[i]);
    }
    for i in 0..LANES {
        // All ones where it is, or none: no branch, and no lane apart.
        let here = -i32::from(bin[i] == middle[i]);
        sum[i] += f32::from_bits(past[i].to_bits() & here as u32);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What is found is what putting the 21 in order finds, one place at a time: at the
    /// edges, in pictures smaller than the patch, inside a layer's box, and of values under
    /// nought and over one.
    #[test]
    fn it_is_what_putting_them_in_order_finds() {
        // SAFETY: nought and none all through is a context of a host that does nothing.
        let mut context: Context = unsafe { std::mem::zeroed() };
        (context.struct_size, context.depth, context.scale) = (std::mem::size_of::<Context>() as u32, 32, 1.0);
        let mut seed = 7u32;
        let mut roll = |n: u32| {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (seed >> 8) % n
        };
        for (n, (w, h)) in
            [(1, 1), (2, 3), (3, 2), (1, 9), (7, 1), (5, 5), (13, 4), (16, 7), (17, 11), (31, 6), (47, 9)].into_iter().enumerate()
        {
            for kind in 0..4 {
                // Any value, few values (many the same), those of 8 bits, and wide ones.
                let source: Vec<f32> = (0..w * h * 4)
                    .map(|_| match kind {
                        0 => roll(1 << 20) as f32 / (1 << 20) as f32,
                        1 => 0.3 + roll(40) as f32 / 4000.0,
                        2 => roll(256) as f32 / 255.0,
                        _ => roll(3000) as f32 / 1000.0 - 1.0,
                    })
                    .collect();
                let whole = Hold { left: 0, top: 0, right: w, bottom: h };
                let (left, top) = (roll(w as u32) as i32, roll(h as u32) as i32);
                let part =
                    Hold { left, top, right: left + 1 + roll((w - left) as u32) as i32, bottom: top + 1 + roll((h - top) as u32) as i32 };
                // (From nought to one: to the last bit of a half. Past those the sum is rounded.)
                let near = if kind == 3 { 1e-6 } else { 6e-8 };
                for hold in [whole, part] {
                    let mut out = source.clone();
                    of_21(&source, Pixels::new(out.as_mut_ptr().cast(), w * 16), w, h, &context, hold);
                    for (at, &got) in out.iter().enumerate() {
                        let (x, y, c) = ((at / 4) as i32 % w, (at / 4) as i32 / w, at % 4);
                        let mut patch = Vec::new();
                        for dy in -2..=2i32 {
                            for dx in (-2..=2i32).filter(|dx| dx * dx + dy * dy <= 6) {
                                let (x, y) = ((x + dx).clamp(hold.left, hold.right - 1), (y + dy).clamp(hold.top, hold.bottom - 1));
                                patch.push(source[(y * w + x) as usize * 4 + c]);
                            }
                        }
                        assert_eq!(patch.len(), 21);
                        let bin = |v: f32| if v > 0.0 { (v.min(1.0) * 255.99) as i32 } else { 0 };
                        patch.sort_by(f32::total_cmp);
                        let same: Vec<f64> = patch.iter().filter(|&&v| bin(v) == bin(patch[10])).map(|&v| f64::from(v)).collect();
                        let wanted = (same.iter().sum::<f64>() / same.len() as f64) as f32;
                        assert!((got - wanted).abs() <= near, "{n} {kind}: {got} for {wanted} at {x}, {y} of {w}x{h}");
                    }
                }
            }
        }
    }
}
