//! The motion tracker's matcher: where a patch of one frame is found in the
//! next, to a hundredth of a pixel.
//!
//! Moved from tracker.cpp (`sampleLuma`, `parabolaPeak`, `matchPatch`) term
//! for term -- the single-precision sum along each row of the patch, the
//! double sums across rows, `std::clamp`'s and `std::max`'s ways -- so every
//! track comes out as it did; `--precision-self-test` keeps the C++ it
//! replaced and holds this to it. Indexing is checked: a patch or a search
//! area at the edge of the frame can no longer read outside it.

use std::ffi::c_void;

/// A frame in grey: one byte a pixel, rows `width` long.
#[derive(Clone, Copy)]
pub struct Luma<'a> {
    pub width: i32,
    pub height: i32,
    pub pixels: &'a [u8],
}

impl Luma<'_> {
    fn is_null(&self) -> bool {
        self.width <= 0 || self.height <= 0 || self.pixels.len() < self.width as usize * self.height as usize
    }
}

/// What was found: where (pixel coordinates, corner at 0, 0), how well
/// (normalised correlation, 1 a perfect match), and whether anything was.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PatchMatch {
    pub x: f64,
    pub y: f64,
    pub score: f64,
    pub found: u32,
}

/// What runs a part of a job: rows `begin..end` of it.
pub type RowsFn = unsafe extern "C" fn(job: *mut c_void, begin: i32, end: i32);
/// The host's way to share rows out over its cores (Wavy-Flo's render pool):
/// runs `rows(job, ..)` over every row in 0..count, in parallel, and returns
/// when all have run. The same pattern as the effect SDK's `parallelFor`.
pub type ParallelFor = unsafe extern "C" fn(host: *mut c_void, count: i32, rows: RowsFn, job: *mut c_void);

/// A host's `ParallelFor` and what it needs passed back to it.
#[derive(Clone, Copy)]
pub struct Parallel {
    pub run: ParallelFor,
    pub host: *mut c_void,
}

/// A search's rows of windows, as a job the host runs in parts.
struct RowJob<'a> {
    score_row: &'a (dyn Fn(i32, &mut [f64]) + Sync),
    scores: *mut f64,
    columns: usize,
}

unsafe extern "C" fn rows_of(job: *mut c_void, begin: i32, end: i32) {
    // SAFETY: `job` is the RowJob match_patch handed over; each row is its own
    // `columns` scores, written by this call alone.
    let job = unsafe { &*(job as *const RowJob) };
    for r in begin..end {
        let out = unsafe { std::slice::from_raw_parts_mut(job.scores.add(r as usize * job.columns), job.columns) };
        (job.score_row)(r, out);
    }
}

/// Windows scored side by side in one pass.
const LANES: i32 = 4;

/// Pixel (i, j) covers [i, i+1) x [j, j+1); its value sits at its centre.
fn sample(l: &Luma, x: f64, y: f64) -> f64 {
    let u = (x - 0.5).clamp(0.0, f64::from(l.width) - 1.0);
    let v = (y - 0.5).clamp(0.0, f64::from(l.height) - 1.0);
    let (x0, y0) = (u as i32, v as i32);
    let x1 = (x0 + 1).min(l.width - 1);
    let y1 = (y0 + 1).min(l.height - 1);
    let fx = u - f64::from(x0);
    let fy = v - f64::from(y0);
    let row0 = &l.pixels[y0 as usize * l.width as usize..];
    let row1 = &l.pixels[y1 as usize * l.width as usize..];
    let at = |row: &[u8], i: i32| i32::from(row[i as usize]);
    let top = f64::from(at(row0, x0)) + f64::from(at(row0, x1) - at(row0, x0)) * fx;
    let bottom = f64::from(at(row1, x0)) + f64::from(at(row1, x1) - at(row1, x0)) * fx;
    top + (bottom - top) * fy
}

/// The vertex of the parabola through three scores, as an offset from the middle.
fn parabola_peak(left: f64, middle: f64, right: f64) -> f64 {
    let curve = left - 2.0 * middle + right;
    if curve >= -1e-12 {
        return 0.0;
    }
    ((left - right) / (2.0 * curve)).clamp(-0.5, 0.5)
}

/// Where the patch of `reference` centred on `from` is found in `next`, looked
/// for within `search` around `guess`. Sub-pixel.
pub fn match_patch(
    reference: &Luma, from: (f64, f64), feature: i32, next: &Luma, guess: (f64, f64), search: i32, parallel: Option<Parallel>,
) -> PatchMatch {
    let mut result = PatchMatch::default();
    if reference.is_null() || next.is_null() {
        return result;
    }
    let half = 2.max(feature / 2);
    let side = 2 * half + 1;
    let n = side * side;
    // The patch, taken at exactly where the point is, its mean taken off so
    // brightness changes between frames do not count.
    let mut cells = vec![0.0f32; n as usize];
    let mut mean = 0.0f64;
    for j in 0..side {
        for i in 0..side {
            let v = sample(reference, from.0 + f64::from(i - half), from.1 + f64::from(j - half));
            cells[(j * side + i) as usize] = v as f32;
            mean += v;
        }
    }
    mean /= f64::from(n);
    let mut energy = 0.0f64;
    for v in cells.iter_mut() {
        *v = (f64::from(*v) - mean) as f32;
        energy += f64::from(*v) * f64::from(*v);
    }
    // A flat patch matches everything equally: nothing to follow.
    if energy < f64::from(n) * 4.0 {
        return result;
    }
    // Where its centre may be: whole pixels around the guess, the window kept
    // inside the frame.
    let reach = 2.max((search - side) / 2 + 1);
    let (gx, gy) = (guess.0.floor() as i32, guess.1.floor() as i32);
    let left = half.max(gx - reach);
    let right = (next.width - 1 - half).min(gx + reach);
    let top = half.max(gy - reach);
    let bottom = (next.height - 1 - half).min(gy + reach);
    if left > right || top > bottom {
        return result;
    }
    let (columns, rows) = (right - left + 1, bottom - top + 1);
    // Sums of the frame and of its square over the searched area, so each
    // window's mean and spread cost four look-ups.
    let (ax, ay) = (left - half, top - half);
    let (aw, ah) = (columns + side - 1, rows + side - 1);
    let stride = aw as usize + 1;
    let mut sum = vec![0.0f64; stride * (ah as usize + 1)];
    let mut square = vec![0.0f64; sum.len()];
    for y in 0..ah as usize {
        let row = &next.pixels[(ay as usize + y) * next.width as usize + ax as usize..];
        let (mut run_sum, mut run_square) = (0.0f64, 0.0f64);
        for x in 0..aw as usize {
            let v = f64::from(row[x]);
            run_sum += v;
            run_square += v * v;
            let at = (y + 1) * stride + x + 1;
            let above = y * stride + x + 1;
            sum[at] = sum[above] + run_sum;
            square[at] = square[above] + run_square;
        }
    }
    let box_sum = |table: &[f64], x: i32, y: i32| -> f64 {
        let (x, y, s) = (x as usize, y as usize, side as usize);
        table[(y + s) * stride + x + s] - table[y * stride + x + s] - table[(y + s) * stride + x] + table[y * stride + x]
    };
    // Every window's correlation, rows shared out over the cores. A row of
    // windows depends on nothing but the frames, so the answer is the same
    // however it is shared.
    let mut scores = vec![-1.0f64; columns as usize * rows as usize];
    let finish = |cross: f64, wx: i32, wy: i32| {
        let s = box_sum(&sum, wx, wy);
        let s2 = box_sum(&square, wx, wy);
        let spread = s2 - s * s / f64::from(n);
        if spread > 1e-6 {
            cross / (energy * spread).sqrt()
        } else {
            0.0
        }
    };
    let width = next.width as usize;
    let score_row = |r: i32, out: &mut [f64]| {
        // Four windows side by side at once: each its own sums, in the order
        // the C++ summed one window's, but four chains of additions in step
        // instead of one waiting on itself -- the same numbers, sooner.
        let mut c = 0;
        while c + LANES <= columns {
            let mut cross = [0.0f64; LANES as usize];
            for j in 0..side {
                let start = (ay + r + j) as usize * width + (ax + c) as usize;
                let row = &next.pixels[start..start + side as usize + LANES as usize - 1];
                let p = &cells[(j * side) as usize..((j + 1) * side) as usize];
                let mut line = [0.0f32; LANES as usize];
                for (&cell, pixels) in p.iter().zip(row.windows(LANES as usize)) {
                    for (sum, &pixel) in line.iter_mut().zip(pixels) {
                        *sum += cell * f32::from(pixel);
                    }
                }
                for (sum, line) in cross.iter_mut().zip(line) {
                    *sum += f64::from(line);
                }
            }
            for (k, &cross) in cross.iter().enumerate() {
                out[(c + k as i32) as usize] = finish(cross, c + k as i32, r);
            }
            c += LANES;
        }
        // The last few, one at a time.
        for c in c..columns {
            let mut cross = 0.0f64;
            for j in 0..side {
                // The window's row and the patch's, both `side` long: zipped, so
                // nothing is bounds-checked in the loop.
                let start = (ay + r + j) as usize * width + (ax + c) as usize;
                let row = &next.pixels[start..start + side as usize];
                let p = &cells[(j * side) as usize..((j + 1) * side) as usize];
                let mut line = 0.0f32;
                for (&cell, &pixel) in p.iter().zip(row) {
                    line += cell * f32::from(pixel);
                }
                cross += f64::from(line);
            }
            out[c as usize] = finish(cross, c, r);
        }
    };
    match parallel {
        // Over the host's own workers (Wavy-Flo's render pool), a row a part.
        Some(host) => {
            let job = RowJob { score_row: &score_row, scores: scores.as_mut_ptr(), columns: columns as usize };
            // SAFETY: the host runs `rows_of` for every row in 0..rows and returns
            // when all have run; each row writes only its own part of `scores`,
            // and `job` outlives the call.
            unsafe { (host.run)(host.host, rows, rows_of, &job as *const RowJob as *mut c_void) };
        }
        None => {
            for (r, out) in scores.chunks_mut(columns as usize).enumerate() {
                score_row(r as i32, out);
            }
        }
    }
    let mut best = 0usize;
    for i in 1..scores.len() {
        if scores[i] > scores[best] {
            best = i;
        }
    }
    let (bc, br) = ((best % columns as usize) as i32, (best / columns as usize) as i32);
    let score = |c: i32, r: i32| scores[r as usize * columns as usize + c as usize];
    let peak = scores[best];
    let dx = if bc > 0 && bc + 1 < columns { parabola_peak(score(bc - 1, br), peak, score(bc + 1, br)) } else { 0.0 };
    let dy = if br > 0 && br + 1 < rows { parabola_peak(score(bc, br - 1), peak, score(bc, br + 1)) } else { 0.0 };
    result.x = f64::from(left + bc) + 0.5 + dx;
    result.y = f64::from(top + br) + 0.5 + dy;
    result.score = peak.clamp(-1.0, 1.0);
    result.found = 1;
    // From the correlation's peak, slide the patch down the gradient of the
    // difference (Lucas-Kanade), its contrast matched at each step so a change
    // of light does not pull it: a few steps settle it to a few hundredths of
    // a pixel on any texture.
    let patch_spread = (energy / f64::from(n)).sqrt();
    let mut seen = vec![0.0f64; n as usize];
    let mut slope_x = vec![0.0f64; n as usize];
    let mut slope_y = vec![0.0f64; n as usize];
    let mut refined = (result.x, result.y);
    for _ in 0..8 {
        let mut mean = 0.0f64;
        let mut k = 0usize;
        for j in 0..side {
            for i in 0..side {
                let x = refined.0 + f64::from(i - half);
                let y = refined.1 + f64::from(j - half);
                seen[k] = sample(next, x, y);
                slope_x[k] = sample(next, x + 0.5, y) - sample(next, x - 0.5, y);
                slope_y[k] = sample(next, x, y + 0.5) - sample(next, x, y - 0.5);
                mean += seen[k];
                k += 1;
            }
        }
        mean /= f64::from(n);
        let mut spread = 0.0f64;
        for &v in &seen {
            spread += (v - mean) * (v - mean);
        }
        spread = (spread / f64::from(n)).sqrt();
        if spread < 1e-6 {
            break;
        }
        let gain = patch_spread / spread;
        let (mut h11, mut h12, mut h22, mut b1, mut b2) = (0.0f64, 0.0f64, 0.0f64, 0.0f64, 0.0f64);
        for k in 0..n as usize {
            let ex = gain * slope_x[k];
            let ey = gain * slope_y[k];
            let error = gain * (seen[k] - mean) - f64::from(cells[k]);
            h11 += ex * ex;
            h12 += ex * ey;
            h22 += ey * ey;
            b1 += ex * error;
            b2 += ey * error;
        }
        let det = h11 * h22 - h12 * h12;
        if det <= 1e-9 * (h11 + h22) * (h11 + h22) || det <= 0.0 {
            break;
        }
        let step = (-(h22 * b1 - h12 * b2) / det, -(h11 * b2 - h12 * b1) / det);
        refined = (refined.0 + step.0, refined.1 + step.1);
        if step.0.hypot(step.1) < 0.002 {
            break;
        }
    }
    // Kept only when it stayed near the peak it started from: a step that ran
    // off along an edge is not a better answer.
    if (result.x - refined.0).hypot(result.y - refined.1) < 1.0 {
        result.x = refined.0;
        result.y = refined.1;
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    fn texture(width: i32, height: i32, shift: (f64, f64)) -> Vec<u8> {
        let mut pixels = vec![0u8; (width * height) as usize];
        for y in 0..height {
            for x in 0..width {
                let (u, v) = (f64::from(x) - shift.0, f64::from(y) - shift.1);
                let value = 128.0 + 60.0 * (u * 0.21).sin() * (v * 0.17).cos() + 40.0 * ((u + v) * 0.09).sin();
                pixels[(y * width + x) as usize] = value.clamp(0.0, 255.0) as u8;
            }
        }
        pixels
    }

    #[test]
    fn a_shifted_texture_is_found_where_it_went() {
        let a = texture(160, 120, (0.0, 0.0));
        let b = texture(160, 120, (3.0, -2.0));
        let (ra, rb) = (Luma { width: 160, height: 120, pixels: &a }, Luma { width: 160, height: 120, pixels: &b });
        let found = match_patch(&ra, (80.0, 60.0), 21, &rb, (80.0, 60.0), 41, None);
        assert_eq!(found.found, 1);
        assert!((found.x - 83.0).abs() < 0.2 && (found.y - 58.0).abs() < 0.2, "{found:?}");
        assert!(found.score > 0.9);
    }

    #[test]
    fn a_flat_patch_and_a_frame_too_small_find_nothing() {
        let flat = vec![100u8; 64 * 64];
        let l = Luma { width: 64, height: 64, pixels: &flat };
        assert_eq!(match_patch(&l, (32.0, 32.0), 11, &l, (32.0, 32.0), 31, None).found, 0);
        let tiny = vec![0u8; 4];
        let t = Luma { width: 2, height: 2, pixels: &tiny };
        assert_eq!(match_patch(&t, (1.0, 1.0), 11, &t, (1.0, 1.0), 31, None).found, 0);
    }
}
