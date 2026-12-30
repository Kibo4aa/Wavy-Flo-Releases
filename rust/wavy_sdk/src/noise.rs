//! Smooth noise for many places at a time.
//!
//! Clouds, smoke, fog and fire ask a noise for its value dozens of times a
//! pixel. Asked for one place at a time, the processor works out one number
//! after another; asked for a run of places it works out four or eight at once,
//! and only the numbers at the corners are fetched one by one. Every number
//! comes out as it does alone, to the bit.

/// How many places are worked out at a time.
pub const RUN: usize = 32;
/// A number for each.
pub type Run = [f32; RUN];

/// `f` of each place of a run.
#[inline(always)]
pub fn run(f: impl Fn(usize) -> f32) -> Run {
    let mut out = [0.0f32; RUN];
    for (k, o) in out.iter_mut().enumerate() {
        *o = f(k);
    }
    out
}
/// Whether any of them is.
#[inline(always)]
pub fn any(f: impl Fn(usize) -> bool) -> bool {
    let mut so = false;
    for k in 0..RUN {
        so |= f(k);
    }
    so
}
/// A whole number held in a float, as an i32: past what one holds, the last it does.
#[inline(always)]
pub fn whole(v: f32) -> i32 {
    let v = if v > -2147483648.0 { v } else { -2147483648.0 };
    let v = if v < 2147483520.0 { v } else { 2147483520.0 };
    // SAFETY: an i32 holds it, and what is no number became the lowest above.
    unsafe { v.to_int_unchecked::<i32>() }
}

/// How many cells there are across and down before they come again.
const CELLS: usize = 128;
/// One more of each, the first again: a cell's right and lower corners are always
/// the next number and the ones a row on.
const LINE: usize = CELLS + 1;
/// A noise whose numbers at the corners of its cells are kept, the same again
/// every 128 cells.
pub struct Corners {
    all: Vec<f32>,
}
impl Corners {
    /// `corner` gives the number at column `i` and row `j`, each 0 to 127.
    pub fn new(corner: impl Fn(i32, i32) -> f32) -> Corners {
        let mut all = vec![0.0f32; LINE * LINE];
        for j in 0..CELLS {
            for i in 0..CELLS {
                all[j * LINE + i] = corner(i as i32, j as i32);
            }
            all[j * LINE + CELLS] = all[j * LINE];
        }
        let (rows, last) = all.split_at_mut(CELLS * LINE);
        last.copy_from_slice(&rows[..LINE]);
        Corners { all }
    }
    /// The noise at each place, eased between its cell's corners.
    #[inline(always)]
    pub fn smooth(&self, x: &Run, y: &Run) -> Run {
        let (mut at, mut across, mut down) = ([0u32; RUN], [0.0f32; RUN], [0.0f32; RUN]);
        for k in 0..RUN {
            let (left, top) = (x[k].floor(), y[k].floor());
            at[k] = ((whole(top) & (CELLS as i32 - 1)) * LINE as i32 + (whole(left) & (CELLS as i32 - 1))) as u32;
            let (u, w) = (x[k] - left, y[k] - top);
            across[k] = u * u * (3.0 - 2.0 * u);
            down[k] = w * w * (3.0 - 2.0 * w);
        }
        let (mut upper, mut lower) = ([[0.0f32; 2]; RUN], [[0.0f32; 2]; RUN]);
        for k in 0..RUN {
            // SAFETY: a cell's column and row are 0 to 127, and there are 129 of each.
            unsafe {
                let corner = self.all.as_ptr().add(at[k] as usize);
                upper[k] = corner.cast::<[f32; 2]>().read();
                lower[k] = corner.add(LINE).cast::<[f32; 2]>().read();
            }
        }
        let mut out = [0.0f32; RUN];
        for k in 0..RUN {
            let top = upper[k][0] + (upper[k][1] - upper[k][0]) * across[k];
            let bottom = lower[k][0] + (lower[k][1] - lower[k][0]) * across[k];
            out[k] = top + (bottom - top) * down[k];
        }
        out
    }
    /// Octaves of it, each finer, fainter and turned a little; 0 to 1.
    #[inline(always)]
    pub fn layered(&self, x: &Run, y: &Run, octaves: i32) -> Run {
        let (mut x, mut y, mut sum) = (*x, *y, [0.0f32; RUN]);
        let (mut strength, mut total) = (1.0f32, 0.0f32);
        for _ in 0..octaves {
            let one = self.smooth(&x, &y);
            for k in 0..RUN {
                sum[k] += strength * one[k];
                let turned = 1.6 * x[k] - 1.2 * y[k] + 17.31;
                y[k] = 1.2 * x[k] + 1.6 * y[k] + 9.73;
                x[k] = turned;
            }
            total += strength;
            strength *= 0.5;
        }
        for v in &mut sum {
            *v /= total;
        }
        sum
    }
}
/// A noise whose numbers at the corners of its cells come from a hash, so that it
/// never comes again: `corner` makes one from a column and a row.
#[inline(always)]
pub fn hashed(x: &Run, y: &Run, corner: impl Fn(i32, i32) -> f32) -> Run {
    let mut out = [0.0f32; RUN];
    for k in 0..RUN {
        let (left, top) = (x[k].floor(), y[k].floor());
        let (i, j) = (whole(left), whole(top));
        let (u, w) = (x[k] - left, y[k] - top);
        let (across, down) = (u * u * (3.0 - 2.0 * u), w * w * (3.0 - 2.0 * w));
        let (a, b) = (corner(i, j), corner(i.wrapping_add(1), j));
        let (c, d) = (corner(i, j.wrapping_add(1)), corner(i.wrapping_add(1), j.wrapping_add(1)));
        let (upper, lower) = (a + (b - a) * across, c + (d - c) * across);
        out[k] = upper + (lower - upper) * down;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn number(i: i32, j: i32) -> f32 {
        let h = (i as u32).wrapping_mul(0x9E3779B1) ^ (j as u32).wrapping_mul(0x85EBCA6B);
        ((h ^ (h >> 15)).wrapping_mul(0x846ca68b) >> 8) as f32 / 16777216.0
    }
    /// The same as asked for one place at a time, wherever the places are.
    #[test]
    fn a_run_is_its_places_one_by_one() {
        let corners = Corners::new(number);
        let one = |x: f32, y: f32, wrap: bool| {
            let (fx, fy) = (x.floor(), y.floor());
            let (u, w) = (x - fx, y - fy);
            let at = |i: i32, j: i32| if wrap { number(i & 127, j & 127) } else { number(i, j) };
            let (i, j) = (fx as i32, fy as i32);
            let (su, sw) = (u * u * (3.0 - 2.0 * u), w * w * (3.0 - 2.0 * w));
            let top = at(i, j) + (at(i + 1, j) - at(i, j)) * su;
            let bottom = at(i, j + 1) + (at(i + 1, j + 1) - at(i, j + 1)) * su;
            top + (bottom - top) * sw
        };
        for (step, from) in [(0.03f32, -1.7f32), (0.9, 120.0), (3.3, -400.0), (17.0, 30000.0)] {
            let (x, y) = (run(|k| from + k as f32 * step), run(|k| from * 0.7 - k as f32 * step * 0.3));
            let (kept, made) = (corners.smooth(&x, &y), hashed(&x, &y, number));
            for k in 0..RUN {
                assert_eq!(kept[k].to_bits(), one(x[k], y[k], true).to_bits(), "{} {}", x[k], y[k]);
                assert_eq!(made[k].to_bits(), one(x[k], y[k], false).to_bits(), "{} {}", x[k], y[k]);
            }
            let layered = corners.layered(&x, &y, 3);
            for k in 0..RUN {
                let (mut x, mut y, mut sum, mut strength, mut total) = (x[k], y[k], 0.0f32, 1.0f32, 0.0f32);
                for _ in 0..3 {
                    sum += strength * one(x, y, true);
                    total += strength;
                    (x, y) = (1.6 * x - 1.2 * y + 17.31, 1.2 * x + 1.6 * y + 9.73);
                    strength *= 0.5;
                }
                assert_eq!(layered[k].to_bits(), (sum / total).to_bits());
            }
        }
        // Places no picture has: a number all the same.
        assert!(corners.smooth(&[f32::MAX; RUN], &[-1e30; RUN]).iter().all(|v| v.is_finite()));
    }
}
