//! Pictures to video's colours and back: BGRA made the Rec. 709 4:2:0 a
//! movie is written in, and a decoder's planes -- luma, and chroma a sample
//! to every two pixels or four -- made BGRA by the matrix and range the
//! footage is coded with.

use rayon::prelude::*;

/// A picture (BGRA, Qt's RGB32) as Rec. 709 video: 4:2:0, luma 16-235,
/// chroma 16-240, the way every player reads a movie tagged Rec. 709. Each
/// 2x2 block shares one chroma sample, from the mean of its four pixels.
pub fn rec709_nv12(bgra: &[u8], width: u32, height: u32) -> Vec<u8> {
    let (w, h) = ((width & !1) as usize, (height & !1) as usize);
    let stride = width as usize * 4;
    let mut bytes = vec![0u8; w * h * 3 / 2];
    let (luma, chroma) = bytes.split_at_mut(w * h);
    // Kr .2126, Kb .0722, scaled for 8-bit video range and by 2^16.
    const YR: i32 = 11966;
    const YG: i32 = 40254;
    const YB: i32 = 4064;
    const UR: i32 = -6596;
    const UG: i32 = -22189;
    const UB: i32 = 28784;
    const VR: i32 = 28784;
    const VG: i32 = -26145;
    const VB: i32 = -2639;
    if w == 0 || h == 0 {
        return bytes;
    }
    luma.par_chunks_mut(2 * w).zip(chroma.par_chunks_mut(w)).enumerate().for_each(|(pair, (ys, uv))| {
        let top = &bgra[pair * 2 * stride..];
        let bottom = &bgra[(pair * 2 + 1) * stride..];
        let (y_top, y_bottom) = ys.split_at_mut(w);
        let px = |row: &[u8], x: usize| (i32::from(row[x * 4 + 2]), i32::from(row[x * 4 + 1]), i32::from(row[x * 4]));
        let y = |p: (i32, i32, i32)| (16 + ((YR * p.0 + YG * p.1 + YB * p.2 + 32768) >> 16)) as u8;
        for x in (0..w).step_by(2) {
            let (mut r, mut g, mut b) = (0, 0, 0);
            for p in [px(top, x), px(top, x + 1), px(bottom, x), px(bottom, x + 1)] {
                r += p.0;
                g += p.1;
                b += p.2;
            }
            y_top[x] = y(px(top, x));
            y_top[x + 1] = y(px(top, x + 1));
            y_bottom[x] = y(px(bottom, x));
            y_bottom[x + 1] = y(px(bottom, x + 1));
            // Offset first, so the shift never meets a negative number.
            uv[x] = (((128 << 18) + (1 << 17) + UR * r + UG * g + UB * b).clamp(16 << 18, 240 << 18) >> 18) as u8;
            uv[x + 1] = (((128 << 18) + (1 << 17) + VR * r + VG * g + VB * b).clamp(16 << 18, 240 << 18) >> 18) as u8;
        }
    });
    bytes
}

/// How a footage's colours are coded.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Coding {
    /// The matrix, by the weight of red and of blue in luma.
    pub red: f64,
    pub blue: f64,
    /// Luma 0-255 rather than 16-235.
    pub full_range: bool,
    /// A chroma sample stands beside the left one of the two pixels it
    /// covers, as H.264 has it unless it says otherwise; else between them.
    pub left: bool,
}

impl Coding {
    pub const REC601: (f64, f64) = (0.299, 0.114);
    pub const REC709: (f64, f64) = (0.2126, 0.0722);
    pub const REC2020: (f64, f64) = (0.2627, 0.0593);

    pub fn new((red, blue): (f64, f64), full_range: bool) -> Coding {
        Coding { red, blue, full_range, left: true }
    }
}

/// A decoder's picture: luma, and chroma with blue first, each in a plane of
/// its own.
#[derive(Clone, Copy)]
pub struct Planes<'a> {
    pub luma: &'a [u8],
    pub luma_stride: usize,
    pub chroma: &'a [u8],
    pub chroma_stride: usize,
    /// How many pixels a chroma sample covers across and down: 2 and 2 in
    /// 4:2:0, 2 and 1 in 4:2:2, 1 and 1 in 4:4:4.
    pub across: usize,
    pub down: usize,
}

/// The matrix in 65536ths, chroma counted in sixteenths of a step.
struct Matrix {
    black: i32,
    y: i32,
    red: i32,
    green_blue: i32,
    green_red: i32,
    blue: i32,
}

impl Matrix {
    fn of(c: &Coding) -> Matrix {
        let (luma, chroma): (f64, f64) = if c.full_range { (1.0, 1.0) } else { (255.0 / 219.0, 255.0 / 224.0) };
        let green = 1.0 - c.red - c.blue;
        let part = |v: f64| (v * chroma * 4096.0).round() as i32;
        Matrix {
            black: if c.full_range { 0 } else { 16 },
            y: (luma * 65536.0).round() as i32,
            red: part(2.0 * (1.0 - c.red)),
            green_blue: part(-2.0 * c.blue * (1.0 - c.blue) / green),
            green_red: part(-2.0 * c.red * (1.0 - c.red) / green),
            blue: part(2.0 * (1.0 - c.blue)),
        }
    }

    /// A row of pixels from its luma (in sixteenths too) and its chroma,
    /// taken from the middle.
    fn row(&self, out: &mut [u8], luma: &[i32], blue: &[i32], red: &[i32]) {
        let y = self.y / 16;
        for (((px, &l), &u), &v) in out.chunks_exact_mut(4).zip(luma).zip(blue).zip(red) {
            let l = y * (l - self.black * 16) + 32768;
            let b = (l + self.blue * u) >> 16;
            let g = (l + self.green_blue * u + self.green_red * v) >> 16;
            let r = (l + self.red * v) >> 16;
            px[0] = b.clamp(0, 255) as u8;
            px[1] = g.clamp(0, 255) as u8;
            px[2] = r.clamp(0, 255) as u8;
            px[3] = 255;
        }
    }
}

/// Rows a core makes at a time.
const ROWS: usize = 16;

/// The part of a decoder's picture that is `shown` (x, y, width, height) as
/// BGRA, opaque, `out` in size: chroma read between its samples at the
/// footage's own size, the mean of the pixels each one covers when smaller.
pub fn bgra_from(p: &Planes, coding: &Coding, shown: (usize, usize, usize, usize), out: (usize, usize)) -> Vec<u8> {
    let (width, height) = out;
    let mut data = vec![0u8; width * height * 4];
    if width == 0 || height == 0 || shown.2 == 0 || shown.3 == 0 {
        return data;
    }
    let matrix = Matrix::of(coding);
    let shrink = (shown.2 / width).min(shown.3 / height).max(1);
    data.par_chunks_mut(width * 4 * ROWS).enumerate().for_each_init(
        || Rows::new(p, shown, width),
        |rows, (chunk, bytes)| {
            for (i, row) in bytes.chunks_exact_mut(width * 4).enumerate() {
                let y = chunk * ROWS + i;
                if shrink == 1 {
                    rows.whole(p, coding, shown, y * shown.3 / height, width);
                } else {
                    rows.smaller(p, shown, y * shown.3 / height, width, shrink);
                }
                matrix.row(row, &rows.luma, &rows.blue, &rows.red);
            }
        },
    );
    data
}

/// The part of a BGRA picture that is `shown`, its rows `stride` bytes apart,
/// opaque and `out` in size: its own pixels, or the mean of those each covers.
pub fn opaque_bgra(bytes: &[u8], stride: usize, shown: (usize, usize, usize, usize), out: (usize, usize)) -> Vec<u8> {
    let (width, height) = out;
    let mut data = vec![0u8; width * height * 4];
    if width == 0 || height == 0 || shown.2 == 0 || shown.3 == 0 {
        return data;
    }
    let shrink = (shown.2 / width).min(shown.3 / height).max(1);
    let area = (shrink * shrink) as u32;
    data.par_chunks_mut(width * 4 * ROWS).enumerate().for_each(|(chunk, rows)| {
        for (i, row) in rows.chunks_exact_mut(width * 4).enumerate() {
            let y = shown.1 + (chunk * ROWS + i) * shown.3 / height;
            for (x, px) in row.chunks_exact_mut(4).enumerate() {
                let from = y * stride + (shown.0 + x * shown.2 / width) * 4;
                let mut sum = [0u32; 3];
                for line in 0..shrink {
                    for at in bytes[from + line * stride..][..shrink * 4].chunks_exact(4) {
                        for (s, &v) in sum.iter_mut().zip(at) {
                            *s += u32::from(v);
                        }
                    }
                }
                for (o, s) in px.iter_mut().zip(sum) {
                    *o = ((s + area / 2) / area) as u8;
                }
                px[3] = 255;
            }
        }
    });
    data
}

/// One row on its way, in sixteenths of a step.
struct Rows {
    luma: Vec<i32>,
    blue: Vec<i32>,
    red: Vec<i32>,
    /// Chroma samples of the row, between the two rows it lies between.
    near_blue: Vec<i32>,
    near_red: Vec<i32>,
    /// Pixels and samples added up down a block's rows.
    sum: Vec<i32>,
    sum_blue: Vec<i32>,
    sum_red: Vec<i32>,
}

impl Rows {
    fn new(p: &Planes, shown: (usize, usize, usize, usize), width: usize) -> Rows {
        let samples = (shown.0 + shown.2).div_ceil(p.across);
        Rows {
            luma: vec![0; width],
            blue: vec![0; width],
            red: vec![0; width],
            near_blue: vec![0; samples],
            near_red: vec![0; samples],
            sum: vec![0; shown.2],
            sum_blue: vec![0; samples],
            sum_red: vec![0; samples],
        }
    }

    /// Row `y` of what is shown, pixel for pixel.
    fn whole(&mut self, p: &Planes, coding: &Coding, shown: (usize, usize, usize, usize), y: usize, width: usize) {
        let line = shown.1 + y;
        let from = line * p.luma_stride + shown.0;
        for (o, &l) in self.luma.iter_mut().zip(&p.luma[from..from + width]) {
            *o = i32::from(l) * 16;
        }
        // Down: a sample stands midway between the two rows it covers, so a
        // row lies a quarter of the way to the next sample's.
        let samples = self.near_blue.len();
        let last = (shown.1 + shown.3).div_ceil(p.down) - 1;
        let near = line / p.down;
        let far = if p.down == 1 { near } else if line % 2 == 1 { (near + 1).min(last) } else { near.saturating_sub(1) };
        let (a, b) = (&p.chroma[near * p.chroma_stride..][..samples * 2], &p.chroma[far * p.chroma_stride..][..samples * 2]);
        for (((u, v), a), b) in self.near_blue.iter_mut().zip(&mut self.near_red).zip(a.chunks_exact(2)).zip(b.chunks_exact(2)) {
            *u = 3 * i32::from(a[0]) + i32::from(b[0]) - 512;
            *v = 3 * i32::from(a[1]) + i32::from(b[1]) - 512;
        }
        for (out, near) in [(&mut self.blue, &self.near_blue), (&mut self.red, &self.near_red)] {
            across(out, near, p.across, shown.0, coding.left);
        }
    }

    /// Row `y` of what is shown and the `shrink - 1` under it as one, each
    /// pixel the mean of the block it covers.
    fn smaller(&mut self, p: &Planes, shown: (usize, usize, usize, usize), y: usize, width: usize, shrink: usize) {
        self.sum.fill(0);
        self.sum_blue.fill(0);
        self.sum_red.fill(0);
        let samples = self.sum_blue.len();
        for line in shown.1 + y..shown.1 + y + shrink {
            let from = line * p.luma_stride + shown.0;
            for (o, &l) in self.sum.iter_mut().zip(&p.luma[from..from + shown.2]) {
                *o += i32::from(l);
            }
            let row = &p.chroma[(line / p.down) * p.chroma_stride..][..samples * 2];
            for ((u, v), c) in self.sum_blue.iter_mut().zip(&mut self.sum_red).zip(row.chunks_exact(2)) {
                *u += i32::from(c[0]) - 128;
                *v += i32::from(c[1]) - 128;
            }
        }
        if self.blocks(p, shown, width, shrink) {
            return;
        }
        let area = (shrink * shrink) as i32;
        for x in 0..width {
            let from = x * shown.2 / width;
            let (mut l, mut u, mut v) = (0, 0, 0);
            for k in from..from + shrink {
                l += self.sum[k];
                let at = (shown.0 + k) / p.across;
                u += self.sum_blue[at];
                v += self.sum_red[at];
            }
            self.luma[x] = (l * 16 + area / 2) / area;
            self.blue[x] = (u * 16).div_euclid(area);
            self.red[x] = (v * 16).div_euclid(area);
        }
    }
}

impl Rows {
    /// The means `smaller` takes, where the blocks lie side by side, two or four
    /// pixels wide, and a chroma sample is one's or is shared by two of theirs:
    /// sums and shifts, and no pixel asks where it lies. False where not so.
    fn blocks(&mut self, p: &Planes, shown: (usize, usize, usize, usize), width: usize, shrink: usize) -> bool {
        if shown.2 != width * shrink || shown.0 % p.across != 0 || !matches!((shrink, p.across), (2 | 4, 1 | 2)) {
            return false;
        }
        let first = shown.0 / p.across;
        let sides = [(&mut self.blue, &self.sum_blue[first..]), (&mut self.red, &self.sum_red[first..])];
        // Sixteenths of the mean: sixteen times the sum over four, or sixteen.
        // (A luma's is rounded, and over four or sixteen comes out whole.)
        if shrink == 2 {
            for (l, sum) in self.luma.iter_mut().zip(self.sum.chunks_exact(2)) {
                *l = (sum[0] + sum[1]) * 4;
            }
            for (out, sums) in sides {
                if p.across == 2 {
                    out.iter_mut().zip(sums).for_each(|(o, &s)| *o = s * 8);
                } else {
                    out.iter_mut().zip(sums.chunks_exact(2)).for_each(|(o, s)| *o = (s[0] + s[1]) * 4);
                }
            }
        } else {
            for (l, sum) in self.luma.iter_mut().zip(self.sum.chunks_exact(4)) {
                *l = sum[0] + sum[1] + sum[2] + sum[3];
            }
            for (out, sums) in sides {
                if p.across == 2 {
                    out.iter_mut().zip(sums.chunks_exact(2)).for_each(|(o, s)| *o = (s[0] + s[1]) * 2);
                } else {
                    out.iter_mut().zip(sums.chunks_exact(4)).for_each(|(o, s)| *o = s[0] + s[1] + s[2] + s[3]);
                }
            }
        }
        true
    }
}

/// A row's chroma at every pixel from its samples (in quarters of a step),
/// read between them; the row begins at pixel `x`.
fn across(out: &mut [i32], samples: &[i32], step: usize, x: usize, left: bool) {
    if step == 1 {
        for (o, &s) in out.iter_mut().zip(&samples[x..]) {
            *o = s * 4;
        }
        return;
    }
    let last = samples.len() - 1;
    let at = |pixel: usize| {
        let k = pixel / 2;
        let odd = pixel % 2 == 1;
        match (left, odd) {
            (true, false) => samples[k] * 4,
            (true, true) => (samples[k] + samples[(k + 1).min(last)]) * 2,
            (false, false) => samples[k] * 3 + samples[k.saturating_sub(1)],
            (false, true) => samples[k] * 3 + samples[(k + 1).min(last)],
        }
    };
    // Pixel by pixel to the first even one and at the row's end; two at a
    // time between, where both neighbours are there.
    let head = x % 2;
    for (i, o) in out.iter_mut().enumerate().take(head) {
        *o = at(x + i);
    }
    let first = (x + head) / 2;
    let pairs = ((out.len() - head) / 2).min(last.saturating_sub(first));
    let body = &mut out[head..head + pairs * 2];
    let (here, next) = (&samples[first..], &samples[first + 1..]);
    if left {
        for ((o, &a), &b) in body.chunks_exact_mut(2).zip(here).zip(next) {
            o[0] = a * 4;
            o[1] = (a + b) * 2;
        }
    } else {
        for (i, o) in body.chunks_exact_mut(2).enumerate() {
            o[0] = here[i] * 3 + samples[(first + i).saturating_sub(1)];
            o[1] = here[i] * 3 + next[i];
        }
    }
    for i in head + pairs * 2..out.len() {
        out[i] = at(x + i);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn planes(nv12: &[u8], w: usize, h: usize) -> Planes<'_> {
        Planes { luma: &nv12[..w * h], luma_stride: w, chroma: &nv12[w * h..], chroma_stride: w, across: 2, down: 2 }
    }

    fn flat(w: usize, h: usize, rgb: [u8; 3]) -> Vec<u8> {
        [rgb[2], rgb[1], rgb[0], 255].repeat(w * h)
    }

    /// Any colour made video and back is itself again, at every size it is
    /// made at.
    #[test]
    fn colours_come_back() {
        let coding = Coding::new(Coding::REC709, false);
        let (w, h) = (24usize, 16usize);
        let mut worst = 0;
        for r in (0..=255).step_by(15) {
            for g in (0..=255).step_by(17) {
                for b in (0..=255).step_by(51) {
                    let rgb = [r as u8, g as u8, b as u8];
                    let video = rec709_nv12(&flat(w, h, rgb), w as u32, h as u32);
                    for out in [(24, 16), (12, 8), (8, 4), (6, 4)] {
                        let back = bgra_from(&planes(&video, w, h), &coding, (0, 0, w, h), out);
                        assert_eq!(back.len(), out.0 * out.1 * 4);
                        for px in back.chunks_exact(4) {
                            for (c, wanted) in [(2, rgb[0]), (1, rgb[1]), (0, rgb[2])] {
                                worst = worst.max((i32::from(px[c]) - i32::from(wanted)).abs());
                            }
                            assert_eq!(px[3], 255);
                        }
                    }
                }
            }
        }
        // Video's 219 steps of luma and 224 of chroma cannot hold every colour.
        assert!(worst <= 3, "{worst}");
    }

    /// The matrices and ranges against the standards' own colour bars: pure
    /// red, green and blue as each codes them.
    #[test]
    fn each_matrix_and_range_reads_its_own_colours() {
        for (weights, full) in [(Coding::REC601, false), (Coding::REC601, true), (Coding::REC709, false), (Coding::REC709, true), (Coding::REC2020, false)] {
            let coding = Coding::new(weights, full);
            for rgb in [[255.0, 0.0, 0.0], [0.0, 255.0, 0.0], [0.0, 0.0, 255.0], [180.0, 180.0, 180.0], [191.0, 64.0, 128.0]] {
                let y = weights.0 * rgb[0] + (1.0 - weights.0 - weights.1) * rgb[1] + weights.1 * rgb[2];
                let (cb, cr) = ((rgb[2] - y) / (2.0 * (1.0 - weights.1)), (rgb[0] - y) / (2.0 * (1.0 - weights.0)));
                let (l, c, black) = if full { (1.0, 1.0, 0.0) } else { (219.0 / 255.0, 224.0 / 255.0, 16.0) };
                let luma = [(black + y * l).round() as u8; 16];
                let chroma: Vec<u8> = [(128.0 + cb * c).round().min(255.0) as u8, (128.0 + cr * c).round().min(255.0) as u8].repeat(4);
                let p = Planes { luma: &luma, luma_stride: 4, chroma: &chroma, chroma_stride: 4, across: 2, down: 2 };
                let back = bgra_from(&p, &coding, (0, 0, 4, 4), (4, 4));
                for (c, wanted) in [(2, rgb[0]), (1, rgb[1]), (0, rgb[2])] {
                    assert!((f64::from(back[c]) - wanted).abs() <= 2.0, "{weights:?} full {full}: {rgb:?} came back {:?}", &back[..3]);
                }
            }
        }
    }

    /// Chroma is read between its samples, whichever pixel it stands by, and
    /// a picture's part that starts at an odd pixel is the same pixels.
    #[test]
    fn chroma_between_its_samples_and_a_part_shown() {
        let (w, h) = (32usize, 16usize);
        let luma = vec![126u8; w * h];
        // Red growing to the right, a step a pixel of luma.
        let chroma: Vec<u8> = (0..h / 2).flat_map(|_| (0..w / 2).flat_map(|x| [128u8, (100 + x * 2) as u8])).collect();
        for (across, down, left) in [(2, 2, true), (2, 2, false)] {
            let p = Planes { luma: &luma, luma_stride: w, chroma: &chroma, chroma_stride: w, across, down };
            let coding = Coding { left, ..Coding::new(Coding::REC709, false) };
            let whole = bgra_from(&p, &coding, (0, 0, w, h), (w, h));
            let red: Vec<i32> = (0..w).map(|x| i32::from(whole[x * 4 + 2])).collect();
            // A step of 1 in a pixel of chroma is 1.79 of red: no pair of
            // pixels alike, as samples only repeated would be.
            for pair in red[1..w - 2].windows(2) {
                assert!((1..=2).contains(&(pair[1] - pair[0])), "left {left}: {red:?}");
            }
            // But for its last column and row: what lies past them may be
            // padding, and is not looked at.
            for x in [1usize, 2, 5] {
                let part = bgra_from(&p, &coding, (x, 3, 9, 8), (9, 8));
                for (row, got) in part.chunks_exact(9 * 4).enumerate().take(7) {
                    let from = ((row + 3) * w + x) * 4;
                    assert_eq!(got[..8 * 4], whole[from..from + 8 * 4], "from {x}, row {row}");
                }
            }
        }
    }

    #[test]
    fn a_bgra_picture_whole_and_smaller() {
        // Eight by four with two pixels of padding to a row, see-through.
        let bytes: Vec<u8> = (0..4u32).flat_map(|y| (0..10u32).flat_map(move |x| [(x * 10) as u8, (y * 20) as u8, 200, 7])).collect();
        let whole = opaque_bgra(&bytes, 40, (1, 1, 6, 2), (6, 2));
        assert_eq!(&whole[..8], &[10, 20, 200, 255, 20, 20, 200, 255]);
        assert_eq!(&whole[6 * 4..][..4], &[10, 40, 200, 255]);
        let half = opaque_bgra(&bytes, 40, (0, 0, 8, 4), (4, 2));
        assert_eq!(&half[..8], &[5, 10, 200, 255, 25, 10, 200, 255]);
        assert_eq!(&half[4 * 4..][..4], &[5, 50, 200, 255]);
    }

    /// 4:2:2 and 4:4:4 planes read as finely as they are.
    #[test]
    fn finer_chroma() {
        let (w, h) = (8usize, 6usize);
        let luma = vec![126u8; w * h];
        for (across, down) in [(2usize, 1usize), (1, 1)] {
            // Chroma of its own on every row.
            let chroma: Vec<u8> = (0..h / down).flat_map(|y| (0..w / across).flat_map(move |_| [128u8, (110 + y * 6) as u8])).collect();
            let p = Planes { luma: &luma, luma_stride: w, chroma: &chroma, chroma_stride: w / across * 2, across, down };
            let back = bgra_from(&p, &Coding::new(Coding::REC709, false), (0, 0, w, h), (w, h));
            for y in 0..h {
                let wanted = (126.0 - 16.0) * 255.0 / 219.0 + (110.0 + y as f64 * 6.0 - 128.0) * 1.5748 * 255.0 / 224.0;
                assert!((f64::from(back[y * w * 4 + 2]) - wanted).abs() <= 1.0, "{across}x{down} row {y}: {} for {wanted}", back[y * w * 4 + 2]);
            }
        }
    }

    /// Made smaller, a row's sixteenths are the same whether its blocks are summed
    /// side by side or each pixel asks which ones it covers: every part shown, from
    /// an odd pixel or an even one, two, three or four to a pixel, coarse chroma and
    /// fine.
    #[test]
    fn smaller_by_blocks_as_pixel_by_pixel() {
        let mut state = 20_261_226u32;
        let mut dice = move |below: usize| {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (state >> 8) as usize % below
        };
        let mut side_by_side = 0;
        for n in 0..400 {
            let (across, down) = [(2, 2), (2, 1), (1, 1)][n % 3];
            let shrink = 2 + dice(3);
            let (width, height) = (1 + dice(40), 1 + dice(4));
            let shown = (dice(5), dice(5), width * shrink + if n % 5 == 0 { dice(shrink) } else { 0 }, height * shrink);
            let (w, h) = ((shown.0 + shown.2).div_ceil(2) * 2, (shown.1 + shown.3).div_ceil(2) * 2);
            let luma: Vec<u8> = (0..w * h).map(|_| dice(256) as u8).collect();
            let chroma: Vec<u8> = (0..w / across * 2 * (h / down)).map(|_| dice(256) as u8).collect();
            let p = Planes { luma: &luma, luma_stride: w, chroma: &chroma, chroma_stride: w / across * 2, across, down };
            let mut rows = Rows::new(&p, shown, width);
            for y in (0..height).map(|y| y * shrink) {
                rows.smaller(&p, shown, y, width, shrink);
                side_by_side += usize::from(rows.blocks(&p, shown, width, shrink));
                let area = (shrink * shrink) as i32;
                for x in 0..width {
                    let (mut l, mut u, mut v) = (0, 0, 0);
                    for line in shown.1 + y..shown.1 + y + shrink {
                        for at in (0..shrink).map(|k| shown.0 + x * shown.2 / width + k) {
                            l += i32::from(luma[line * w + at]);
                            let c = line / down * p.chroma_stride + at / across * 2;
                            u += i32::from(chroma[c]) - 128;
                            v += i32::from(chroma[c + 1]) - 128;
                        }
                    }
                    let wanted = ((l * 16 + area / 2) / area, (u * 16).div_euclid(area), (v * 16).div_euclid(area));
                    assert_eq!((rows.luma[x], rows.blue[x], rows.red[x]), wanted, "{n}: {shown:?} by {shrink}, {across}x{down}, at {x}, {y}");
                }
            }
        }
        assert!(side_by_side > 150, "{side_by_side}");
    }

    /// `cargo test -p wavy_media --release what_a_picture_costs -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn what_a_picture_costs() {
        let (w, h) = (1920usize, 1080usize);
        let video: Vec<u8> = (0..w * h * 3 / 2).map(|k| (k * 7 % 251) as u8).collect();
        let coding = Coding::new(Coding::REC709, false);
        let one = rayon::ThreadPoolBuilder::new().num_threads(1).build().unwrap();
        for out in [(w, h), (w / 2, h / 2), (w / 4, h / 4), (w / 2 - 1, h / 2)] {
            let mut least = f64::MAX;
            for _ in 0..40 {
                let began = std::time::Instant::now();
                let made = one.install(|| bgra_from(&planes(&video, w, h), &coding, (0, 0, w, h), out));
                least = least.min(began.elapsed().as_secs_f64() * 1000.0);
                assert_eq!(made.len(), out.0 * out.1 * 4);
            }
            println!("{} x {}: {least:.2} ms", out.0, out.1);
        }
    }
}
