//! Pictures from files (image_files.cpp's readImageFile): Targa through
//! wavy_core's reader; what the image crate reads, turned upright by its
//! orientation tag as Qt's reader turns it; then whatever the system itself
//! reads: Windows through WIC (TIFF, ICO, DDS, JPEG XR out of the box; HEIC,
//! AVIF and camera RAW where their extensions are installed), a Mac through
//! ImageIO (HEIC, AVIF, JPEG XL and camera RAW among them, their colours
//! brought into sRGB).
//!
//! Still to come: a picture tagged with another colour space than sRGB is
//! taken as sRGB (imageInWorkingSpace converted it).

use std::path::Path;

/// A picture larger than this many pixels is refused rather than allocated.
pub const MOST_PIXELS: i64 = 400 * 1000 * 1000;

/// A picture read: rows of RGBA, straight or premultiplied as it says.
pub struct Read {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
    pub premultiplied: bool,
}

fn suffix(path: &str) -> String {
    Path::new(path).extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default()
}

/// A Targa picture from its bytes.
pub fn read_targa_bytes(data: &[u8]) -> Result<Read, String> {
    let tga = wavy_core::tga::decode(data, MOST_PIXELS).map_err(|e| e.trim_end_matches('\0').to_string())?;
    let (w, h) = (tga.width as usize, tga.height as usize);
    let mut argb = vec![0u8; w * h * 4];
    tga.write_argb32(&mut argb, w * 4);
    // QImage's ARGB32 in memory is blue, green, red, alpha; opaque unless it has alpha.
    let mut rgba = vec![0u8; w * h * 4];
    for (o, i) in rgba.chunks_exact_mut(4).zip(argb.chunks_exact(4)) {
        o[0] = i[2];
        o[1] = i[1];
        o[2] = i[0];
        o[3] = if tga.alpha { i[3] } else { 255 };
    }
    Ok(Read { width: w as u32, height: h as u32, rgba, premultiplied: false })
}

/// Through the image crate, upright by the file's orientation tag.
fn read_with_crate(path: &str) -> Result<Read, String> {
    let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
    read_image_bytes(&bytes, true)
}

/// A picture file's bytes through the image crate -- `upright`, turned as
/// its orientation tag says -- its colours brought into sRGB from the space
/// the file says they are in (imageInWorkingSpace).
pub fn read_image_bytes(bytes: &[u8], upright: bool) -> Result<Read, String> {
    use image::ImageDecoder;
    let reader = image::ImageReader::new(std::io::Cursor::new(bytes)).with_guessed_format().map_err(|e| e.to_string())?;
    // The colour spaces the Qt program's own readers take: PNG's and JPEG's
    // (its WebP and TIFF come through Windows, their colours as stored).
    let spaced = matches!(reader.format(), Some(image::ImageFormat::Png | image::ImageFormat::Jpeg));
    let mut decoder = reader.into_decoder().map_err(|e| e.to_string())?;
    let orientation = decoder.orientation().unwrap_or(image::metadata::Orientation::NoTransforms);
    let icc = decoder.icc_profile().ok().flatten();
    let (w, h) = decoder.dimensions();
    if i64::from(w) * i64::from(h) > MOST_PIXELS || w == 0 || h == 0 {
        return Err("a picture of no or too great a size".into());
    }
    let mut picture = image::DynamicImage::from_decoder(decoder).map_err(|e| e.to_string())?;
    if upright {
        picture.apply_orientation(orientation);
    }
    let mut rgba = picture.to_rgba8();
    if let Some(space) = spaced.then(|| crate::icc::space_of(bytes, icc.as_deref())).flatten() {
        crate::icc::to_srgb(&space, &mut rgba);
    }
    Ok(Read { width: rgba.width(), height: rgba.height(), rgba: rgba.into_raw(), premultiplied: false })
}

/// A Photoshop file's flattened picture (psd.h's decodePSD, the reading
/// wavy_core's), its channels brought to 8 bits.
pub fn read_flat_psd_bytes(data: &[u8]) -> Result<Read, String> {
    let mut pixels: Vec<u8> = Vec::new();
    let mut shape = None;
    let inflate = |zipped: &[u8], out: &mut [u8]| match miniz_oxide::inflate::decompress_to_vec_zlib(zipped) {
        Ok(v) if v.len() == out.len() => {
            out.copy_from_slice(&v);
            true
        }
        _ => false,
    };
    let (pixel_slot, shape_slot) = (&mut pixels, &mut shape);
    let result = wavy_core::flat_psd::decode(data, inflate, move |s| {
        let bytes = (s.depth / 8) as usize * 4;
        *pixel_slot = vec![0u8; s.width as usize * s.height as usize * bytes];
        *shape_slot = Some(s);
        let stride = s.width as usize * bytes;
        Some((pixel_slot.as_mut_slice(), stride))
    });
    result.map_err(|e| e.trim_end_matches('\0').to_string())?;
    let s = shape.ok_or("the picture cannot be read")?;
    let rgba: Vec<u8> = match s.depth {
        16 => pixels.chunks_exact(2).map(|c| (u16::from_ne_bytes([c[0], c[1]]) >> 8) as u8).collect(),
        32 => pixels.chunks_exact(4).map(|c| (f32::from_ne_bytes([c[0], c[1], c[2], c[3]]).clamp(0.0, 1.0) * 255.0).round() as u8).collect(),
        _ => pixels,
    };
    Ok(Read { width: s.width, height: s.height, rgba, premultiplied: false })
}

/// The picture in `path`, upright; or why it cannot be read.
pub fn read_image_file(path: &str) -> Result<Read, String> {
    let kind = suffix(path);
    if kind == "tga" || kind == "targa" {
        let data = std::fs::read(path).map_err(|e| e.to_string())?;
        return read_targa_bytes(&data);
    }
    if kind == "psd" {
        let data = std::fs::read(path).map_err(|e| e.to_string())?;
        return read_flat_psd_bytes(&data);
    }
    if kind == "svg" {
        let data = std::fs::read(path).map_err(|e| e.to_string())?;
        let (width, height, rgba) = crate::svg::draw(&data)?;
        return Ok(Read { width, height, rgba, premultiplied: true });
    }
    match read_with_crate(path) {
        Ok(read) => Ok(read),
        Err(said) => {
            #[cfg(windows)]
            {
                // Windows is asked last, so what it said is the nearer reason.
                match wic::read(path) {
                    Ok(read) => Ok(read),
                    Err(windows_said) => Err(if windows_said.is_empty() { said } else { windows_said }),
                }
            }
            #[cfg(target_vendor = "apple")]
            {
                match crate::apple::PictureFile::open(path) {
                    Some(file) if file.width as i64 * file.height as i64 > MOST_PIXELS => Err("a picture of no or too great a size".into()),
                    Some(file) => {
                        let (width, height, rgba) = file.rgba().ok_or("macOS could not decode it")?;
                        Ok(upright(Read { width: width as u32, height: height as u32, rgba, premultiplied: true }, file.orientation))
                    }
                    None => Err(said),
                }
            }
            #[cfg(target_os = "android")]
            {
                match crate::android_media::picture_file(path, MOST_PIXELS, true) {
                    Some((width, height, rgba)) => Ok(Read { width, height, rgba, premultiplied: true }),
                    None => Err(said),
                }
            }
            #[cfg(not(any(windows, target_vendor = "apple", target_os = "android")))]
            Err(said)
        }
    }
}

/// Upright, as an orientation tag (EXIF 1..8) says the picture is meant to be
/// seen: the systems' own readers do not turn it themselves.
#[cfg(any(windows, target_vendor = "apple", target_os = "android"))]
fn upright(read: Read, orientation: u16) -> Read {
    use rayon::prelude::*;
    if !(2..=8).contains(&orientation) {
        return read;
    }
    let (w, h) = (read.width as usize, read.height as usize);
    let (ow, oh) = if orientation >= 5 { (h, w) } else { (w, h) };
    let mut out = vec![0u8; read.rgba.len()];
    out.par_chunks_exact_mut(ow * 4).enumerate().for_each(|(y, row)| {
        for (x, pixel) in row.chunks_exact_mut(4).enumerate() {
            // Where this pixel of the upright picture is in the file's.
            let (sx, sy) = match orientation {
                2 => (w - 1 - x, y),
                3 => (w - 1 - x, h - 1 - y),
                4 => (x, h - 1 - y),
                5 => (y, x),
                6 => (y, h - 1 - x),
                7 => (w - 1 - y, h - 1 - x),
                _ => (w - 1 - y, x),
            };
            let at = (sy * w + sx) * 4;
            pixel.copy_from_slice(&read.rgba[at..at + 4]);
        }
    });
    Read { width: ow as u32, height: oh as u32, rgba: out, premultiplied: read.premultiplied }
}

/// Whether `path` can be read, without decoding all of it.
pub fn can_read_image_file(path: &str) -> bool {
    let kind = suffix(path);
    if kind == "svg" {
        return std::fs::read(path).is_ok_and(|data| crate::svg::size(&data).is_some());
    }
    if kind == "tga" || kind == "targa" {
        return std::fs::read(path).is_ok_and(|head| head.len() >= 18 && head[1] == 0 && [2, 3, 10, 11].contains(&head[2]));
    }
    if image::ImageReader::open(path).and_then(|r| r.with_guessed_format()).is_ok_and(|r| r.format().is_some()) {
        return true;
    }
    #[cfg(windows)]
    {
        wic::reads(path)
    }
    #[cfg(target_vendor = "apple")]
    {
        crate::apple::PictureFile::open(path).is_some()
    }
    #[cfg(target_os = "android")]
    {
        crate::android_media::picture_file(path, MOST_PIXELS, false).is_some()
    }
    #[cfg(not(any(windows, target_vendor = "apple", target_os = "android")))]
    false
}

/// The extensions offered as pictures in Import (lower case, no dot).
pub fn import_image_suffixes() -> Vec<&'static str> {
    vec![
        "png", "jpg", "jpeg", "jpe", "jfif", "bmp", "dib", "gif", "svg", "ico", "tif", "tiff", "webp", "heic", "heif", "hif", "avif", "jxl", "jxr",
        "wdp", "hdp", "dds", "tga", "targa", // camera RAW, read through Windows' Raw Image Extension
        "dng", "cr2", "cr3", "nef", "arw", "orf", "rw2", "raf", "srw", "pef", "pbm", "pgm", "ppm", "xbm", "xpm", "cur", "icns", "wbmp",
    ]
}

/// And as footage, and as sound: what Windows' readers or FFmpeg open.
pub fn import_video_suffixes() -> Vec<&'static str> {
    vec!["mp4", "m4v", "mov", "qt", "mkv", "webm", "avi", "wmv", "asf", "mpg", "mpeg", "m2v", "mpe", "ts", "mts", "m2ts", "3gp", "3g2", "flv", "f4v", "ogv", "mxf", "vob", "dv"]
}

pub fn import_audio_suffixes() -> Vec<&'static str> {
    vec!["mp3", "wav", "wave", "ogg", "oga", "flac", "m4a", "m4b", "aac", "opus", "wma", "aif", "aiff", "aifc", "caf", "ac3", "amr"]
}

/// Why a picture of this kind cannot be read here, for the person.
pub fn unreadable_picture_reason(suffix: &str) -> String {
    if !cfg!(windows) {
        return "the picture cannot be read (the file may be damaged, or of a kind this computer has no reader for).".into();
    }
    let kind = suffix.to_lowercase();
    let store = |what: &str, name: &str| {
        format!("Windows reads {what} pictures only with Microsoft's \"{name}\" (free in the Microsoft Store). Install it and import again.")
    };
    match kind.as_str() {
        "heic" | "heif" | "hif" => store("HEIC", "HEIF Image Extensions"),
        "avif" => store("AVIF", "AV1 Video Extension"),
        "jxl" => store("JPEG XL", "JPEG XL Image Extension"),
        "webp" => store("WebP", "Webp Image Extensions"),
        "dng" | "cr2" | "cr3" | "nef" | "arw" | "orf" | "rw2" | "raf" | "srw" | "pef" => store("camera RAW", "Raw Image Extension"),
        _ => "the picture cannot be read (the file may be damaged, or of a kind Windows has no reader for).".into(),
    }
}

#[cfg(windows)]
mod wic {
    use windows::core::{HSTRING, PCWSTR};
    use windows::Win32::Foundation::GENERIC_READ;
    use windows::Win32::Graphics::Imaging::*;
    use windows::Win32::System::Com::StructuredStorage::PROPVARIANT;
    use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED};
    use windows::Win32::System::Variant::VT_UI2;

    use super::{upright, Read, MOST_PIXELS};

    /// COM on this thread for as long as it is needed, whatever the thread had.
    struct ComScope(bool);

    impl ComScope {
        fn new() -> ComScope {
            ComScope(unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).is_ok() })
        }
    }

    impl Drop for ComScope {
        fn drop(&mut self) {
            if self.0 {
                unsafe { CoUninitialize() };
            }
        }
    }

    unsafe fn frame(path: &str) -> Option<(IWICImagingFactory, IWICBitmapFrameDecode)> {
        let factory: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).ok()?;
        let name = std::path::absolute(path).ok()?;
        let decoder = factory.CreateDecoderFromFilename(&HSTRING::from(name.to_string_lossy().as_ref()), None, GENERIC_READ, WICDecodeMetadataCacheOnDemand).ok()?;
        let frame = decoder.GetFrame(0).ok()?;
        Some((factory, frame))
    }

    pub fn reads(path: &str) -> bool {
        let _com = ComScope::new();
        unsafe { frame(path).is_some() }
    }

    pub fn read(path: &str) -> Result<Read, String> {
        let _com = ComScope::new();
        unsafe {
            let Some((factory, frame)) = frame(path) else { return Err("Windows has no decoder for it".into()) };
            let (mut w, mut h) = (0u32, 0u32);
            if frame.GetSize(&mut w, &mut h).is_err() || w == 0 || h == 0 || i64::from(w) * i64::from(h) > MOST_PIXELS {
                return Err("a picture of no or too great a size".into());
            }
            let converter = factory.CreateFormatConverter().map_err(|_| "Windows cannot turn it into colours".to_string())?;
            converter
                .Initialize(&frame, &GUID_WICPixelFormat32bppPBGRA, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeMedianCut)
                .map_err(|_| "Windows cannot turn it into colours".to_string())?;
            let mut bgra = vec![0u8; w as usize * h as usize * 4];
            converter.CopyPixels(std::ptr::null(), w * 4, &mut bgra).map_err(|_| "Windows could not decode it".to_string())?;
            for px in bgra.chunks_exact_mut(4) {
                px.swap(0, 2);
            }
            let mut orientation = 1u16;
            if let Ok(metadata) = frame.GetMetadataQueryReader() {
                let mut value = PROPVARIANT::default();
                let name = HSTRING::from("System.Photo.Orientation");
                if metadata.GetMetadataByName(PCWSTR(name.as_ptr()), &mut value).is_ok() && value.Anonymous.Anonymous.vt == VT_UI2 {
                    orientation = value.Anonymous.Anonymous.Anonymous.uiVal;
                }
            }
            Ok(upright(Read { width: w, height: h, rgba: bgra, premultiplied: true }, orientation))
        }
    }
}

#[cfg(test)]
#[cfg(any(windows, target_vendor = "apple", target_os = "android"))]
mod tests {
    use super::*;

    /// Every orientation tag, turned as the image crate turns it.
    #[test]
    fn turned_upright() {
        let (w, h) = (5u32, 3u32);
        let rgba: Vec<u8> = (0..w * h).flat_map(|i| [i as u8, (i * 7) as u8, (i * 13) as u8, 255 - i as u8]).collect();
        for tag in 0..=9u16 {
            let mine = upright(Read { width: w, height: h, rgba: rgba.clone(), premultiplied: true }, tag);
            let mut theirs = image::DynamicImage::ImageRgba8(image::RgbaImage::from_raw(w, h, rgba.clone()).unwrap());
            theirs.apply_orientation(image::metadata::Orientation::from_exif(tag as u8).unwrap_or(image::metadata::Orientation::NoTransforms));
            assert_eq!((mine.width, mine.height), (theirs.width(), theirs.height()), "tag {tag}");
            assert_eq!(mine.rgba, theirs.into_rgba8().into_raw(), "tag {tag}");
        }
    }

    /// A picture as an iPhone keeps one: HEIC, lying on its side with a tag
    /// that says so, its colours those of a P3 screen. Read upright, and as
    /// the same picture is read from a JPEG.
    #[test]
    #[cfg(target_vendor = "apple")]
    fn an_iphones_picture() {
        use image::ImageEncoder;
        let folder = std::env::temp_dir().join(format!("wavy-heic-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let (w, h) = (320u32, 200u32);
        let picture = image::RgbImage::from_fn(w, h, |x, y| {
            let corner = x < 60 && y < 40;
            image::Rgb(if corner { [230, 60, 50] } else { [(x * 200 / w) as u8 + 20, (y * 200 / h) as u8 + 20, 90] })
        });
        // EXIF with the one tag: Orientation = 6, to be turned a quarter clockwise.
        let tag = [b"II*\0".as_slice(), &8u32.to_le_bytes(), &1u16.to_le_bytes(), &0x0112u16.to_le_bytes(), &3u16.to_le_bytes(), &1u32.to_le_bytes(), &6u32.to_le_bytes(), &0u32.to_le_bytes()].concat();
        let at = |name: &str| folder.join(name).to_string_lossy().into_owned();
        let mut file = std::fs::File::create(at("a.jpg")).unwrap();
        let mut encoder = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut file, 98);
        encoder.set_exif_metadata(tag).unwrap();
        encoder.write_image(&picture, w, h, image::ExtendedColorType::Rgb8).unwrap();
        drop(file);
        let sips = |arguments: &[&str]| assert!(std::process::Command::new("/usr/bin/sips").args(arguments).output().unwrap().status.success(), "sips {arguments:?}");
        sips(&["-m", "/System/Library/ColorSync/Profiles/Display P3.icc", &at("a.jpg"), "--out", &at("p3.jpg")]);
        sips(&["-s", "format", "heic", &at("p3.jpg"), "--out", &at("p3.heic")]);
        assert!(can_read_image_file(&at("p3.heic")) && read_with_crate(&at("p3.heic")).is_err());
        let jpeg = read_image_file(&at("a.jpg")).unwrap();
        let heic = read_image_file(&at("p3.heic")).unwrap();
        assert_eq!((jpeg.width, jpeg.height, heic.width, heic.height), (h, w, h, w));
        let far = jpeg.rgba.iter().zip(&heic.rgba).map(|(a, b)| a.abs_diff(*b)).fold((0u64, 0u8), |(sum, most), d| (sum + u64::from(d), most.max(d)));
        assert!(far.0 < 2 * jpeg.rgba.len() as u64, "far from the JPEG: {far:?}");
        // The red corner has come to the top right.
        let pixel = |r: &Read, x: u32, y: u32| r.rgba[((y * r.width + x) * 4) as usize..][..4].to_vec();
        assert!(pixel(&heic, h - 10, 10).iter().zip([230, 60, 50, 255]).all(|(a, b)| a.abs_diff(b) < 12), "{:?}", pixel(&heic, h - 10, 10));
        // What is no picture is not taken for one.
        std::fs::write(at("words.heic"), "not a picture").unwrap();
        assert!(!can_read_image_file(&at("words.heic")) && read_image_file(&at("words.heic")).is_err());
        assert!(!can_read_image_file(&at("not there.heic")) && !can_read_image_file(&folder.to_string_lossy()));
        std::fs::remove_dir_all(&folder).unwrap();
    }
}
