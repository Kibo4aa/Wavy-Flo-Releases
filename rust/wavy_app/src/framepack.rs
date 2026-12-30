//! How a pre-rendered frame is kept small: in bit planes (bitplanes.rs), which
//! give back the very pixels rendered; "light" frames as a JPEG with their
//! coverage beside it; and the plain rows where nothing else is smaller.

use image::codecs::jpeg::JpegEncoder;
use tiny_skia::{IntSize, Pixmap};

use crate::bitplanes;

/// How a frame's bytes are to be read.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Coding {
    Bits,
    Light,
    Rows,
}

/// A JPEG's quality in light frames (packLight's).
const LIGHT_QUALITY: u8 = 90;

/// The frame's bytes, as small as they are quick to make: lighter (not quite
/// exact) where `light` asks and it is not small as it is.
pub fn pack(picture: &Pixmap, light: bool) -> (Coding, Vec<u8>) {
    let (w, h, data) = (picture.width() as usize, picture.height() as usize, picture.data());
    let exact = bitplanes::pack(data, w);
    if light && exact.len() * 16 > data.len() {
        if let Some(lighter) = lighten(data, w, h).filter(|l| l.len() < exact.len()) {
            return (Coding::Light, lighter);
        }
    }
    if exact.len() >= data.len() {
        return (Coding::Rows, data.to_vec());
    }
    (Coding::Bits, exact)
}

/// The picture packed bytes hold; none where they are not a whole one.
pub fn unpack(coding: Coding, bytes: &[u8], width: u32, height: u32) -> Option<Pixmap> {
    let (w, h) = (width as usize, height as usize);
    let plain = w.checked_mul(h)?.checked_mul(4)?;
    let data = match coding {
        Coding::Rows => (bytes.len() == plain).then(|| bytes.to_vec())?,
        Coding::Bits => bitplanes::unpack(bytes, w, h)?,
        Coding::Light => unlighten(bytes, w, h)?,
    };
    Pixmap::from_vec(data, IntSize::from_wh(width, height)?)
}

/// Straight colour in a JPEG; the coverage, where not whole, exact and on its
/// own. Two little-endian 32-bit lengths lead.
fn lighten(data: &[u8], w: usize, h: usize) -> Option<Vec<u8>> {
    let (width, height) = (u32::try_from(w).ok()?, u32::try_from(h).ok()?);
    let mut colour = Vec::with_capacity(w * h * 3);
    let mut opaque = true;
    for p in data.chunks_exact(4) {
        let a = u32::from(p[3]);
        opaque &= a == 255;
        for c in &p[..3] {
            colour.push(if a == 0 { 0 } else { ((u32::from(*c) * 255 + a / 2) / a).min(255) as u8 });
        }
    }
    let mut jpeg = Vec::new();
    JpegEncoder::new_with_quality(&mut jpeg, LIGHT_QUALITY).encode(&colour, width, height, image::ExtendedColorType::Rgb8).ok()?;
    let mut alpha = Vec::new();
    if !opaque {
        let cover: Vec<u8> = data.chunks_exact(4).flat_map(|p| [0, 0, 0, p[3]]).collect();
        alpha = bitplanes::pack(&cover, w);
    }
    let mut out = Vec::with_capacity(8 + jpeg.len() + alpha.len());
    out.extend_from_slice(&u32::try_from(jpeg.len()).ok()?.to_le_bytes());
    out.extend_from_slice(&u32::try_from(alpha.len()).ok()?.to_le_bytes());
    out.extend_from_slice(&jpeg);
    out.extend_from_slice(&alpha);
    Some(out)
}

fn unlighten(bytes: &[u8], w: usize, h: usize) -> Option<Vec<u8>> {
    let length = |at: usize| bytes.get(at..at + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as usize);
    let (jpeg_len, alpha_len) = (length(0)?, length(4)?);
    if bytes.len() != 8usize.checked_add(jpeg_len)?.checked_add(alpha_len)? {
        return None;
    }
    let colour = image::load_from_memory_with_format(&bytes[8..8 + jpeg_len], image::ImageFormat::Jpeg).ok()?.into_rgb8();
    if colour.dimensions() != (w as u32, h as u32) {
        return None;
    }
    let alpha = if alpha_len > 0 { Some(bitplanes::unpack(&bytes[8 + jpeg_len..], w, h)?) } else { None };
    let mut out = Vec::with_capacity(w * h * 4);
    for (i, c) in colour.as_raw().chunks_exact(3).enumerate() {
        let a = alpha.as_ref().map_or(255, |p| p[i * 4 + 3]);
        for v in c {
            out.push(((u32::from(*v) * u32::from(a) + 127) / 255) as u8);
        }
        out.push(a);
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A picture with a flat half, a ramp, and coverage that fades.
    fn picture(w: u32, h: u32) -> Pixmap {
        let mut p = Pixmap::new(w, h).unwrap();
        for (i, px) in p.data_mut().chunks_exact_mut(4).enumerate() {
            let (x, y) = (i as u32 % w, i as u32 / w);
            let a = if y < h / 2 { 255 } else { (255 - (x * 255 / w)) as u8 };
            let value = if x < w / 2 { 40 } else { ((x * 7 + y * 3) % 256) as u8 };
            let v = (u32::from(value) * u32::from(a) / 255) as u8;
            px.copy_from_slice(&[v, v / 2, v / 3, a]);
        }
        p
    }

    /// Exact codings give back every byte; noise is never stored larger than
    /// its own pixels.
    #[test]
    fn exact_frames_come_back_as_they_were() {
        let p = picture(321, 57);
        let data = p.data();
        let (coding, packed) = pack(&p, false);
        assert!(coding == Coding::Bits && packed.len() < data.len());
        assert_eq!(unpack(coding, &packed, 321, 57).unwrap().data(), data);
        let mut noise = Pixmap::new(64, 64).unwrap();
        let mut seed = 12345u32;
        for px in noise.data_mut().chunks_exact_mut(4) {
            seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12345);
            let [a, b, c, _] = seed.to_le_bytes();
            px.copy_from_slice(&[a, b, c, 255]);
        }
        let (coding, packed) = pack(&noise, false);
        assert!(packed.len() <= noise.data().len());
        assert_eq!(unpack(coding, &packed, 64, 64).unwrap().data(), noise.data());
        assert!(unpack(Coding::Bits, &packed[..packed.len() / 2], 64, 64).is_none());
    }

    /// Light frames are smaller and near: coverage exact, colour within a few
    /// levels.
    #[test]
    fn light_frames_are_close_and_small() {
        let p = picture(320, 180);
        let bytes = lighten(p.data(), 320, 180).unwrap();
        assert!(bytes.len() * 4 < p.data().len(), "{}", bytes.len());
        let back = unlighten(&bytes, 320, 180).unwrap();
        let (mut worst, mut total) = (0u32, 0u64);
        for (a, b) in p.data().chunks_exact(4).zip(back.chunks_exact(4)) {
            assert_eq!(a[3], b[3], "coverage is exact");
            for c in 0..3 {
                let d = u32::from(a[c].abs_diff(b[c]));
                worst = worst.max(d);
                total += u64::from(d);
            }
        }
        let mean = total as f64 / (320.0 * 180.0 * 3.0);
        assert!(mean < 3.0, "mean {mean}, worst {worst}");
    }
}
