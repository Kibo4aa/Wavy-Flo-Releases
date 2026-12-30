//! Targa pictures, which neither Qt nor Windows reads: uncompressed or
//! run-length encoded, true colour (24 or 32 bit) or grey (8 bit), either row
//! order (image_files.cpp `readTga`, moved term for term; the self-test keeps
//! the C++ and holds this to it, on files drawn at random and damaged copies).

/// What was read: the pixels as the file keeps them, and how to lay them out.
#[derive(Debug)]
pub struct Tga {
    pub width: i32,
    pub height: i32,
    /// A 32-bit picture whose descriptor says it has alpha.
    pub alpha: bool,
    grey: bool,
    bits: i32,
    descriptor: u8,
    raw: Vec<u8>,
}

// The messages, with the NUL C++ reads them to.
pub const NOT_TARGA: &str = "not a Targa file\0";
pub const NOT_READ_KIND: &str = "a kind of Targa file that is not read\0";
pub const BAD_SIZE: &str = "a Targa picture of no or too great a size\0";
pub const NOT_READ_DEPTH: &str = "a Targa colour depth that is not read\0";
pub const CUT_SHORT: &str = "a Targa file cut short\0";
pub const DAMAGED: &str = "a damaged Targa file\0";

/// The picture in `data`, or why not; `most_pixels` is the most it may have.
pub fn decode(data: &[u8], most_pixels: i64) -> Result<Tga, &'static str> {
    if data.len() < 18 {
        return Err(NOT_TARGA);
    }
    let h = data;
    let (id_length, map_type, kind) = (usize::from(h[0]), h[1], h[2]);
    let width = i32::from(h[12]) | (i32::from(h[13]) << 8);
    let height = i32::from(h[14]) | (i32::from(h[15]) << 8);
    let (bits, descriptor) = (i32::from(h[16]), h[17]);
    let rle = kind == 10 || kind == 11;
    let grey = kind == 3 || kind == 11;
    if map_type != 0 || !(kind == 2 || kind == 3 || kind == 10 || kind == 11) {
        return Err(NOT_READ_KIND);
    }
    if width <= 0 || height <= 0 || i64::from(width) * i64::from(height) > most_pixels {
        return Err(BAD_SIZE);
    }
    let bytes = (bits / 8) as usize;
    if !(if grey { bits == 8 } else { bits == 24 || bits == 32 }) {
        return Err(NOT_READ_DEPTH);
    }
    let pixels = width as usize * height as usize;
    let mut raw = vec![0u8; pixels * bytes];
    let mut at = 18 + id_length;
    if !rle {
        if at + pixels * bytes > data.len() {
            return Err(CUT_SHORT);
        }
        raw.copy_from_slice(&data[at..at + pixels * bytes]);
    } else {
        let mut written = 0usize;
        while written < pixels {
            if at >= data.len() {
                return Err(CUT_SHORT);
            }
            let packet = data[at];
            at += 1;
            let count = usize::from(packet & 0x7f) + 1;
            if written + count > pixels {
                return Err(DAMAGED);
            }
            if packet & 0x80 != 0 {
                if at + bytes > data.len() {
                    return Err(CUT_SHORT);
                }
                let value = &data[at..at + bytes];
                for one in raw[written * bytes..(written + count) * bytes].chunks_exact_mut(bytes) {
                    one.copy_from_slice(value);
                }
                at += bytes;
            } else {
                if at + count * bytes > data.len() {
                    return Err(CUT_SHORT);
                }
                raw[written * bytes..(written + count) * bytes].copy_from_slice(&data[at..at + count * bytes]);
                at += count * bytes;
            }
            written += count;
        }
    }
    let alpha = bits == 32 && (descriptor & 0x0f) != 0;
    Ok(Tga { width, height, alpha, grey, bits, descriptor, raw })
}

impl Tga {
    /// The picture as QImage keeps ARGB32 (0xAARRGGBB a pixel): `height` rows
    /// of `stride` bytes at `out`, upright whichever way the file has them.
    pub fn write_argb32(&self, out: &mut [u8], stride: usize) {
        let (w, h) = (self.width as usize, self.height as usize);
        let bytes = (self.bits / 8) as usize;
        let top_first = self.descriptor & 0x20 != 0;
        let right_first = self.descriptor & 0x10 != 0;
        let with_alpha = self.bits == 32 && self.alpha;
        for y in 0..h {
            let row = if top_first { y } else { h - 1 - y };
            let line = &mut out[row * stride..row * stride + w * 4];
            for (x, p) in self.raw[y * w * bytes..(y + 1) * w * bytes].chunks_exact(bytes).enumerate() {
                let column = if right_first { w - 1 - x } else { x };
                let value: u32 = if self.grey {
                    0xff00_0000 | (u32::from(p[0]) << 16) | (u32::from(p[0]) << 8) | u32::from(p[0])
                } else {
                    let a = if with_alpha { u32::from(p[3]) } else { 255 };
                    (a << 24) | (u32::from(p[2]) << 16) | (u32::from(p[1]) << 8) | u32::from(p[0])
                };
                line[column * 4..column * 4 + 4].copy_from_slice(&value.to_ne_bytes());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_packed_grey_picture_is_read() {
        let mut f = vec![0u8; 18];
        f[2] = 11;
        f[12] = 3;
        f[14] = 2;
        f[16] = 8;
        f[17] = 0x20; // top row first
        f.extend([0x82, 200, 0x02, 10, 20, 30]); // three 200s, then 10 20 30
        let tga = decode(&f, 1 << 20).unwrap();
        let mut out = vec![0u8; 3 * 2 * 4];
        tga.write_argb32(&mut out, 12);
        let first = u32::from_ne_bytes([out[0], out[1], out[2], out[3]]);
        assert_eq!(first, 0xffc8c8c8);
        assert_eq!(decode(&f[..20], 1 << 20).unwrap_err(), CUT_SHORT);
        assert_eq!(decode(&f[..10], 1 << 20).unwrap_err(), NOT_TARGA);
    }
}
