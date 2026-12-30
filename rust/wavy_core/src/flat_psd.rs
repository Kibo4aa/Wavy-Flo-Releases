//! A Photoshop file read as its one flattened picture (src/psd.h `decodePSD`,
//! moved term for term, its messages word for word): version 1, RGB or grey,
//! 8, 16 or 32 bits a channel, raw, RLE or ZIP without prediction. Inflating
//! ZIP stays with the host's zlib (Qt's), and the picture is the host's to
//! allocate: the core asks for both through calls, and writes the pixels.

// The messages, with the NUL C++ reads them to (the program's own, in Indonesian).
pub const CUT_SHORT: &str = "PSD terpotong\0";
pub const NOT_VERSION_1: &str = "Gunakan PSD versi 1\0";
pub const NOT_READ_KIND: &str = "Gunakan PSD RGB/grayscale 8/16/32-bit\0";
pub const TOO_BIG: &str = "PSD maksimum 32 megapixel\0";
pub const RLE_CUT_SHORT: &str = "PSD RLE terpotong\0";
pub const RLE_INVALID: &str = "PSD RLE tidak valid\0";
pub const RLE_INCOMPLETE: &str = "PSD RLE tidak lengkap\0";
pub const ZIP_TOO_BIG: &str = "PSD decoded ZIP exceeds 512 MB\0";
pub const ZIP_INVALID: &str = "PSD ZIP data invalid\0";
pub const PREDICTION: &str = "PSD ZIP prediction belum didukung; simpan dengan RAW/RLE/ZIP tanpa prediction\0";
pub const NO_MEMORY: &str = "Memori gambar tidak cukup\0";
pub const NOT_FINITE: &str = "PSD contains non-finite samples\0";

/// Big-endian reads that give up on the first one past the end.
struct Reader<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Result<usize, &'static str> {
        if n > self.data.len() - self.pos {
            return Err(CUT_SHORT);
        }
        self.pos += n;
        Ok(self.pos - n)
    }
    fn u8(&mut self) -> Result<u8, &'static str> {
        let p = self.take(1)?;
        Ok(self.data[p])
    }
    fn u16(&mut self) -> Result<u16, &'static str> {
        let p = self.take(2)?;
        Ok(u16::from_be_bytes([self.data[p], self.data[p + 1]]))
    }
    fn u32(&mut self) -> Result<u32, &'static str> {
        let p = self.take(4)?;
        Ok(u32::from_be_bytes([self.data[p], self.data[p + 1], self.data[p + 2], self.data[p + 3]]))
    }
}

/// What the picture is to be: for the host to make it.
#[derive(Clone, Copy, Debug)]
pub struct Shape {
    pub width: u32,
    pub height: u32,
    /// 8 (RGBA8888), 16 (RGBA64) or 32 (RGBA32FPx4).
    pub depth: i32,
}

/// Reads `data`; `inflate(zipped, out)` fills all of `out` from zlib data or
/// says it could not; `allocate(shape)` gives the picture's pixels (rows of
/// `stride` bytes) or none when there is no memory for them.
pub fn decode<'p>(
    data: &[u8], mut inflate: impl FnMut(&[u8], &mut [u8]) -> bool,
    allocate: impl FnOnce(Shape) -> Option<(&'p mut [u8], usize)>,
) -> Result<(), &'static str> {
    let mut r = Reader { data, pos: 0 };
    let signature = r.take(4)?;
    if &data[signature..signature + 4] != b"8BPS" || r.u16()? != 1 {
        return Err(NOT_VERSION_1);
    }
    r.take(6)?;
    let channels = i32::from(r.u16()?);
    let height = r.u32()?;
    let width = r.u32()?;
    let depth = i32::from(r.u16()?);
    let mode = i32::from(r.u16()?);
    if (depth != 8 && depth != 16 && depth != 32)
        || (mode != 1 && mode != 3)
        || channels < (if mode == 3 { 3 } else { 1 })
        || channels > 56
    {
        return Err(NOT_READ_KIND);
    }
    if width == 0 || height == 0 || u64::from(width) * u64::from(height) > 32_000_000 {
        return Err(TOO_BIG);
    }
    for _ in 0..3 {
        let n = r.u32()? as usize;
        r.take(n)?;
    }
    let compression = r.u16()?;
    let row_bytes = width as usize * (depth / 8) as usize;
    let count = row_bytes * height as usize;
    let (h, channels) = (height as usize, channels as usize);
    // The first three channels' planes: raw ones straight from the file.
    let mut owned: Vec<Vec<u8>> = Vec::new();
    let mut raw_at: Vec<usize> = Vec::new();
    if compression == 0 {
        for c in 0..channels {
            let p = r.take(count)?;
            if c < 3 {
                raw_at.push(p);
            }
        }
    } else if compression == 1 {
        let mut lengths = Vec::new();
        for _ in 0..channels * h {
            lengths.push(usize::from(r.u16()?));
        }
        for c in 0..channels {
            let mut plane = vec![0u8; if c < 3 { count } else { 0 }];
            for y in 0..h {
                let end = r.pos + lengths[c * h + y];
                if end > data.len() {
                    return Err(RLE_CUT_SHORT);
                }
                let mut x = 0usize;
                while r.pos < end {
                    let n = usize::from(r.u8()?);
                    if n == 128 {
                        continue;
                    }
                    let len = if n < 128 { n + 1 } else { 257 - n };
                    if x + len > row_bytes {
                        return Err(RLE_INVALID);
                    }
                    if n < 128 {
                        let p = r.take(len)?;
                        if r.pos > end {
                            return Err(RLE_INVALID);
                        }
                        if c < 3 {
                            plane[y * row_bytes + x..y * row_bytes + x + len].copy_from_slice(&data[p..p + len]);
                        }
                    } else {
                        let value = r.u8()?;
                        if r.pos > end {
                            return Err(RLE_INVALID);
                        }
                        if c < 3 {
                            plane[y * row_bytes + x..y * row_bytes + x + len].fill(value);
                        }
                    }
                    x += len;
                }
                if x != row_bytes {
                    return Err(RLE_INCOMPLETE);
                }
            }
            if c < 3 {
                owned.push(plane);
            }
        }
    } else if compression == 2 {
        let expected = count as u64 * channels as u64;
        if expected > 512 * 1024 * 1024 {
            return Err(ZIP_TOO_BIG);
        }
        let mut decoded = vec![0u8; expected as usize];
        if !inflate(&data[r.pos..], &mut decoded) {
            return Err(ZIP_INVALID);
        }
        for c in 0..channels.min(3) {
            owned.push(decoded[c * count..(c + 1) * count].to_vec());
        }
    } else {
        return Err(PREDICTION);
    }
    let plane = |c: usize| -> &[u8] {
        if compression == 0 {
            &data[raw_at[c]..raw_at[c] + count]
        } else {
            &owned[c]
        }
    };

    let Some((pixels, stride)) = allocate(Shape { width, height, depth }) else {
        return Err(NO_MEMORY);
    };
    let (w, bytes) = (width as usize, (depth / 8) as usize);
    let sources = if mode == 3 { [plane(0), plane(1), plane(2)] } else { [plane(0), plane(0), plane(0)] };
    for y in 0..h {
        let line = &mut pixels[y * stride..];
        for x in 0..w {
            let i = y * w + x;
            match depth {
                8 => {
                    let p = &mut line[x * 4..x * 4 + 4];
                    p[0] = sources[0][i];
                    p[1] = sources[1][i];
                    p[2] = sources[2][i];
                    p[3] = 255;
                }
                16 => {
                    let p = &mut line[x * 8..x * 8 + 8];
                    for c in 0..3 {
                        let s = &sources[c][i * bytes..i * bytes + 2];
                        p[c * 2..c * 2 + 2].copy_from_slice(&u16::from_be_bytes([s[0], s[1]]).to_ne_bytes());
                    }
                    p[6..8].copy_from_slice(&65535u16.to_ne_bytes());
                }
                _ => {
                    let mut values = [0f32; 3];
                    for c in 0..3 {
                        let s = &sources[c][i * bytes..i * bytes + 4];
                        values[c] = f32::from_bits(u32::from_be_bytes([s[0], s[1], s[2], s[3]]));
                        if !values[c].is_finite() {
                            return Err(NOT_FINITE);
                        }
                    }
                    let p = &mut line[x * 16..x * 16 + 16];
                    for c in 0..3 {
                        p[c * 4..c * 4 + 4].copy_from_slice(&values[c].to_ne_bytes());
                    }
                    p[12..16].copy_from_slice(&1f32.to_ne_bytes());
                }
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn flat(depth: u16, mode: u16, channels: u16, w: u32, h: u32, compression: u16, body: &[u8]) -> Vec<u8> {
        let mut f = b"8BPS".to_vec();
        f.extend(1u16.to_be_bytes());
        f.extend([0; 6]);
        f.extend(channels.to_be_bytes());
        f.extend(h.to_be_bytes());
        f.extend(w.to_be_bytes());
        f.extend(depth.to_be_bytes());
        f.extend(mode.to_be_bytes());
        f.extend([0; 12]);
        f.extend(compression.to_be_bytes());
        f.extend_from_slice(body);
        f
    }

    #[test]
    fn a_raw_grey_picture_is_written() {
        let f = flat(8, 1, 1, 2, 1, 0, &[10, 20]);
        let mut out = vec![0u8; 8];
        decode(&f, |_, _| false, |s| {
            assert_eq!((s.width, s.height, s.depth), (2, 1, 8));
            Some((&mut out[..], 8))
        })
        .unwrap();
        assert_eq!(out, [10, 10, 10, 255, 20, 20, 20, 255]);
        assert_eq!(decode(&f[..20], |_, _| false, |_| None).unwrap_err(), CUT_SHORT);
    }

    #[test]
    fn rle_that_runs_over_is_refused() {
        // One row of two: a run of three is one too many.
        let f = flat(8, 1, 1, 2, 1, 1, &[0, 2, 0xFE, 7]);
        assert_eq!(decode(&f, |_, _| false, |_| None).unwrap_err(), RLE_INVALID);
    }
}
