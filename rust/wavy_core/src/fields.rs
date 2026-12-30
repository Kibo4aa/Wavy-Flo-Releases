//! Exact distance fields on the processor: surface_effects.cpp's lower
//! envelopes (the squared Euclidean distance transform of Felzenszwalb and
//! Huttenlocher), term for term -- the Stroke effect's field, the letter
//! nearest each pixel, and a part's field with the pixel each value measured
//! to. Rows first, then the columns a band of sixteen at a time, copied out and
//! back along the rows so a large field is read a cache line at a time.

use crate::pool::{share, In, Out};
use crate::tracker::Parallel;

/// What stands for "no letter here" in a field before it is measured.
const FAR: f32 = 1e12;
/// Columns a band: one column alone jumps a whole row between reads.
const BAND: usize = 16;

/// The lower envelope of the parabolas rooted at `f`: `out` the squared
/// distance at each of the `n` places, and with SITES `site` the root each
/// came from. The scratch is sized by the caller: `v` n, `z` 2n + 1.
#[inline(always)]
fn envelope<const SITES: bool>(n: usize, f: &[f32], v: &mut [i32], z: &mut [f32], out: &mut [f32], site: &mut [i32]) {
    if n == 0 || f.len() < n || v.len() < n || z.len() < 2 * n + 1 || out.len() < n || (SITES && site.len() < n) {
        return;
    }
    // SAFETY: k never passes q (< n) in the first sweep, and the envelope's
    // last boundary is 1e20, which stops the second at its last parabola;
    // every slice is at least as long as checked above.
    unsafe {
        let (f, v, z, out, site) = (f.as_ptr(), v.as_mut_ptr(), z.as_mut_ptr(), out.as_mut_ptr(), site.as_mut_ptr());
        let mut k = 0usize;
        // f[r] + r * r of each root on the envelope, kept beside the boundaries.
        let g = z.add(n + 1);
        *v = 0;
        *g = *f + 0f32 * 0f32;
        *z = -1e20;
        *z.add(1) = 1e20;
        for q in 1..n {
            // f[q] + q * q, the same each time round: worked out once.
            let at_q = *f.add(q) + q as f32 * q as f32;
            let mut s;
            loop {
                let r = *v.add(k) as usize;
                s = (at_q - *g.add(k)) / (2.0 * (q as i32 - r as i32) as f32);
                if s > *z.add(k) || k == 0 {
                    break;
                }
                k -= 1;
            }
            k += 1;
            *v.add(k) = q as i32;
            *g.add(k) = at_q;
            *z.add(k) = s;
            *z.add(k + 1) = 1e20;
        }
        k = 0;
        for q in 0..n {
            while *z.add(k + 1) < q as f32 {
                k += 1;
            }
            let root = *v.add(k);
            let d = (q as i32 - root) as f32;
            *out.add(q) = d * d + *f.add(root as usize);
            if SITES {
                *site.add(q) = root;
            }
        }
    }
}

/// A picture's alpha as the field counts it: covered at least half.
///
/// # Safety
/// `rgba` holds `height` rows of `stride` floats, four a pixel, `width` pixels.
unsafe fn covered(rgba: *const f32, stride: isize, x: usize, y: usize) -> bool {
    *rgba.offset(stride * y as isize + x as isize * 4 + 3) >= 0.5
}

/// surface_effects.cpp's distanceField, the processor's part: the distance
/// from each pixel's centre to the nearest pixel that is `inside` (covered,
/// or not), into `out` (width * height).
///
/// # Safety
/// `rgba` as for `covered`; `out` holds width * height floats.
pub unsafe fn distance_field(
    rgba: *const f32, stride: isize, width: i32, height: i32, inside: bool, out: *mut f32, rows: Parallel, each: Parallel,
) {
    let (w, h) = (width.max(0) as usize, height.max(0) as usize);
    if w == 0 || h == 0 {
        return;
    }
    let nmax = w.max(h);
    let (source, d) = (In(rgba), Out(out));
    share(rows, height, &|begin, end| {
        let (mut f, mut o, mut z, mut v) = (vec![0f32; nmax], vec![0f32; nmax], vec![0f32; 2 * nmax + 1], vec![0i32; nmax]);
        for y in begin as usize..end as usize {
            // SAFETY: a row of the picture: its alphas, every fourth float.
            let alpha = unsafe { std::slice::from_raw_parts(source.at().offset(stride * y as isize), w * 4) };
            for (fx, pixel) in f.iter_mut().zip(alpha.chunks_exact(4)) {
                *fx = if (pixel[3] >= 0.5) == inside { 0.0 } else { FAR };
            }
            envelope::<false>(w, &f, &mut v, &mut z, &mut o, &mut []);
            // SAFETY: this worker's own row of the field.
            unsafe { std::ptr::copy_nonoverlapping(o.as_ptr(), d.at().add(y * w), w) };
        }
    });
    // A band is a lot of work, so they are handed out one at a time rather
    // than in equal shares, which left most of the cores idle.
    let bands = w.div_ceil(BAND) as i32;
    share(each, bands, &|first, last| {
        let (mut f, mut o, mut z, mut v) = (vec![0f32; nmax], vec![0f32; nmax], vec![0f32; 2 * nmax + 1], vec![0i32; nmax]);
        let mut strip = vec![0f32; BAND * h];
        for n in first as usize..last as usize {
            let x0 = n * BAND;
            let count = BAND.min(w - x0);
            for y in 0..h {
                // SAFETY: this band's columns, read after every row was written.
                unsafe { std::ptr::copy_nonoverlapping(d.at().add(y * w + x0), strip.as_mut_ptr().add(y * BAND), count) };
            }
            for c in 0..count {
                for y in 0..h {
                    f[y] = strip[y * BAND + c];
                }
                envelope::<false>(h, &f, &mut v, &mut z, &mut o, &mut []);
                for y in 0..h {
                    strip[y * BAND + c] = o[y].sqrt();
                }
            }
            for y in 0..h {
                // SAFETY: this band's columns of the field.
                unsafe { std::ptr::copy_nonoverlapping(strip.as_ptr().add(y * BAND), d.at().add(y * w + x0), count) };
            }
        }
    });
}

/// surface_effects.cpp's nearestLetterLabels, the processor's part: for each
/// pixel the label (from `labels`, 0 for none) of the nearest pixel that is a
/// letter -- covered at least half and labelled -- into `nearest`; 0 where
/// there are no letters.
///
/// # Safety
/// `rgba` as for `covered`; `labels` and `nearest` hold width * height ints.
pub unsafe fn nearest_labels(rgba: *const f32, stride: isize, width: i32, height: i32, labels: *const i32, nearest: *mut i32, rows: Parallel) {
    let (w, h) = (width.max(0) as usize, height.max(0) as usize);
    if w == 0 || h == 0 {
        return;
    }
    let mut row_distance = vec![0f32; w * h];
    let mut row_site = vec![0i32; w * h];
    std::ptr::write_bytes(nearest, 0, w * h);
    let (source, labels) = (In(rgba), In(labels));
    let (across, sites, found) = (Out(row_distance.as_mut_ptr()), Out(row_site.as_mut_ptr()), Out(nearest));
    share(rows, height, &|begin, end| {
        let (mut f, mut o, mut z, mut v, mut s) = (vec![0f32; w], vec![0f32; w], vec![0f32; 2 * w + 1], vec![0i32; w], vec![0i32; w]);
        for y in begin as usize..end as usize {
            for (x, fx) in f.iter_mut().enumerate() {
                // SAFETY: a pixel of the picture and its label.
                let letter = unsafe { covered(source.at(), stride, x, y) && *labels.at().add(y * w + x) > 0 };
                *fx = if letter { 0.0 } else { FAR };
            }
            envelope::<true>(w, &f, &mut v, &mut z, &mut o, &mut s);
            // SAFETY: this worker's own rows.
            unsafe {
                std::ptr::copy_nonoverlapping(o.as_ptr(), across.at().add(y * w), w);
                std::ptr::copy_nonoverlapping(s.as_ptr(), sites.at().add(y * w), w);
            }
        }
    });
    share(rows, width, &|begin, end| {
        let (mut f, mut o, mut z, mut v, mut s) = (vec![0f32; h], vec![0f32; h], vec![0f32; 2 * h + 1], vec![0i32; h], vec![0i32; h]);
        for x in begin as usize..end as usize {
            for (y, fy) in f.iter_mut().enumerate() {
                // SAFETY: every row was written before the columns start.
                *fy = unsafe { *across.at().add(y * w + x) };
            }
            envelope::<true>(h, &f, &mut v, &mut z, &mut o, &mut s);
            for y in 0..h {
                if o[y] >= FAR / 10.0 {
                    continue;
                }
                let from = s[y] as usize * w;
                // SAFETY: the row site is a column of the row `from` names; this
                // worker's own column of the result.
                unsafe {
                    let column = *sites.at().add(from + x) as usize;
                    *found.at().add(y * w + x) = *labels.at().add(from + column);
                }
            }
        }
    });
}

/// surface_effects.cpp's siteField: the distance (1e6 where there is nothing
/// to measure to) from each pixel of the part (left, top, part_width,
/// part_height, within the image) to the nearest pixel that is a letter
/// (`towards`) or is not, `inside` one byte a pixel; and, when `site` is not
/// null, the pixel each measured to (y * width + x, or -1).
///
/// # Safety
/// `inside` holds width * height bytes; `distance` (and `site`, if not null)
/// part_width * part_height; the part lies within the image.
#[allow(clippy::too_many_arguments)]
pub unsafe fn site_field(
    inside: *const u8, width: i32, height: i32, towards: bool, left: i32, top: i32, part_width: i32, part_height: i32, distance: *mut f32,
    site: *mut i32, rows: Parallel, each: Parallel,
) {
    let (w, h) = (width.max(0) as usize, height.max(0) as usize);
    let (left, top, pw, ph) = (left.max(0) as usize, top.max(0) as usize, part_width.max(0) as usize, part_height.max(0) as usize);
    if w == 0 || h == 0 || pw == 0 || ph == 0 || left + pw > w || top + ph > h {
        return;
    }
    let sites = !site.is_null();
    // Along every row, the part's columns kept: a letter above or below the
    // part is reached down its column.
    let whole = left == 0 && top == 0 && pw == w && ph == h;
    let mut store = if whole { Vec::new() } else { vec![0f32; pw * h] };
    let across = Out(if whole { distance } else { store.as_mut_ptr() });
    let mut row_site_store = if sites { vec![0i32; pw * h] } else { Vec::new() };
    let row_site = Out(row_site_store.as_mut_ptr());
    let (letters, field, found) = (In(inside), Out(distance), Out(site));
    share(rows, height, &|begin, end| {
        let (mut f, mut o, mut z, mut v, mut s) = (vec![0f32; w], vec![0f32; w], vec![0f32; 2 * w + 1], vec![0i32; w], vec![0i32; w]);
        for y in begin as usize..end as usize {
            for (x, fx) in f.iter_mut().enumerate() {
                // SAFETY: a byte of the picture.
                let letter = unsafe { *letters.at().add(y * w + x) } != 0;
                *fx = if letter == towards { 0.0 } else { FAR };
            }
            envelope::<true>(w, &f, &mut v, &mut z, &mut o, &mut s);
            // SAFETY: this worker's own rows.
            unsafe {
                std::ptr::copy_nonoverlapping(o.as_ptr().add(left), across.at().add(y * pw), pw);
                if sites {
                    let kept = row_site.at().add(y * pw);
                    for x in 0..pw {
                        *kept.add(x) = s[left + x];
                    }
                }
            }
        }
    });
    // Down the part's columns, a band at a time, copied out and back along
    // the rows; the part's rows kept.
    share(each, pw.div_ceil(BAND) as i32, &|first, last| {
        let mut strip = vec![0f32; BAND * h];
        let mut kept_sites = vec![0i32; if sites { BAND * ph } else { 0 }];
        let (mut f, mut o, mut z, mut v, mut s) = (vec![0f32; h], vec![0f32; h], vec![0f32; 2 * h + 1], vec![0i32; h], vec![0i32; h]);
        for n in first as usize..last as usize {
            let x0 = n * BAND;
            let count = BAND.min(pw - x0);
            for y in 0..h {
                // SAFETY: this band's columns, every row written before.
                unsafe { std::ptr::copy_nonoverlapping(across.at().add(y * pw + x0), strip.as_mut_ptr().add(y * BAND), count) };
            }
            for c in 0..count {
                for y in 0..h {
                    f[y] = strip[y * BAND + c];
                }
                envelope::<true>(h, &f, &mut v, &mut z, &mut o, &mut s);
                for y in top..top + ph {
                    let (at, kept) = (y * BAND + c, (y - top) * BAND + c);
                    if o[y] >= FAR / 10.0 {
                        strip[at] = 1e6;
                        if sites {
                            kept_sites[kept] = -1;
                        }
                        continue;
                    }
                    strip[at] = o[y].sqrt();
                    if sites {
                        let from = s[y] as usize;
                        // SAFETY: a row site written in the first pass.
                        let column = unsafe { *row_site.at().add(from * pw + x0 + c) } as usize;
                        kept_sites[kept] = (from * w + column) as i32;
                    }
                }
            }
            for y in top..top + ph {
                // SAFETY: this band's columns of the part.
                unsafe {
                    std::ptr::copy_nonoverlapping(strip.as_ptr().add(y * BAND), field.at().add((y - top) * pw + x0), count);
                    if sites {
                        std::ptr::copy_nonoverlapping(kept_sites.as_ptr().add((y - top) * BAND), found.at().add((y - top) * pw + x0), count);
                    }
                }
            }
        }
    });
    drop(store);
    drop(row_site_store);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pool::inline;

    #[test]
    fn a_dot_measures_out_in_circles() {
        let (w, h) = (9usize, 7usize);
        let mut rgba = vec![0f32; w * h * 4];
        rgba[(3 * w + 4) * 4 + 3] = 1.0;
        let mut out = vec![0f32; w * h];
        let p = Parallel { run: inline, host: std::ptr::null_mut() };
        unsafe { distance_field(rgba.as_ptr(), (w * 4) as isize, w as i32, h as i32, true, out.as_mut_ptr(), p, p) };
        for y in 0..h {
            for x in 0..w {
                let want = ((x as f32 - 4.0).powi(2) + (y as f32 - 3.0).powi(2)).sqrt();
                assert_eq!(out[y * w + x], want, "{x},{y}");
            }
        }
    }
}
