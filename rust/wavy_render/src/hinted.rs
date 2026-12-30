//! The advance widths DirectWrite gives a hinted glyph, asked as Qt's font
//! engine asks them (QWindowsFontEngineDirectWrite::recalcAdvances): the
//! widths GDI would lay the letter out with, the natural kind above sixteen
//! pixels. A font's own hinting can make a letter a pixel wider or narrower
//! than its outline says, and the Qt program sets its text by those.

use std::path::Path;

/// For each of `glyphs` of the face `index` in `file` at `pixel`: its hinted
/// advance in sixty-fourths of a pixel, and its design advance in font units.
/// `weight`: a variable face's weight, asked of that instance of it. None
/// where DirectWrite cannot be asked.
#[cfg(windows)]
pub(crate) fn advances(file: &Path, index: u32, weight: Option<u16>, pixel: f64, glyphs: &[u16]) -> Option<Vec<(i64, i64)>> {
    use std::cell::RefCell;
    use std::collections::HashMap;
    use std::os::windows::ffi::OsStrExt;
    use std::path::PathBuf;
    use windows::core::{Interface, BOOL, PCWSTR};
    use windows::Win32::Graphics::DirectWrite::*;

    type Faces = HashMap<(PathBuf, u32, Option<u16>), Option<(IDWriteFontFace, f64)>>;
    thread_local! {
        static FACES: RefCell<Faces> = RefCell::new(HashMap::new());
    }

    fn open(file: &Path, index: u32, weight: Option<u16>) -> Option<(IDWriteFontFace, f64)> {
        let wide: Vec<u16> = file.as_os_str().encode_wide().chain([0]).collect();
        unsafe {
            let factory: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED).ok()?;
            let reference = factory.CreateFontFileReference(PCWSTR(wide.as_ptr()), None).ok()?;
            let mut supported = BOOL(0);
            let mut file_type = DWRITE_FONT_FILE_TYPE_UNKNOWN;
            let mut face_type = DWRITE_FONT_FACE_TYPE_UNKNOWN;
            let mut faces = 0u32;
            reference.Analyze(&mut supported, &mut file_type, Some(&mut face_type), &mut faces).ok()?;
            if !supported.as_bool() || index >= faces {
                return None;
            }
            let face = match weight {
                None => factory.CreateFontFace(face_type, &[Some(reference)], index, DWRITE_FONT_SIMULATIONS_NONE).ok()?,
                Some(weight) => {
                    let resource = factory.cast::<IDWriteFactory6>().ok()?.CreateFontResource(&reference, index).ok()?;
                    let axes = [DWRITE_FONT_AXIS_VALUE { axisTag: DWRITE_FONT_AXIS_TAG_WEIGHT, value: f32::from(weight) }];
                    resource.CreateFontFace(DWRITE_FONT_SIMULATIONS_NONE, &axes).ok()?.cast::<IDWriteFontFace>().ok()?
                }
            };
            let mut metrics = DWRITE_FONT_METRICS::default();
            face.GetMetrics(&mut metrics);
            Some((face, f64::from(metrics.designUnitsPerEm.max(1))))
        }
    }

    if glyphs.is_empty() {
        return Some(Vec::new());
    }
    FACES.with(|faces| {
        let mut faces = faces.borrow_mut();
        let (face, upem) = faces.entry((file.to_path_buf(), index, weight)).or_insert_with(|| open(file, index, weight)).as_ref()?;
        let count = u32::try_from(glyphs.len()).ok()?;
        let mut hinted = vec![DWRITE_GLYPH_METRICS::default(); glyphs.len()];
        let mut design = vec![DWRITE_GLYPH_METRICS::default(); glyphs.len()];
        unsafe {
            face.GetGdiCompatibleGlyphMetrics(pixel as f32, 1.0, None, pixel > 16.0, glyphs.as_ptr(), count, hinted.as_mut_ptr(), false).ok()?;
            face.GetDesignGlyphMetrics(glyphs.as_ptr(), count, design.as_mut_ptr(), false).ok()?;
        }
        // DESIGN_TO_LOGICAL into a QFixed: toward nought, in sixty-fourths.
        Some(hinted.iter().zip(&design).map(|(h, d)| ((f64::from(h.advanceWidth) * pixel / upem * 64.0) as i64, i64::from(d.advanceWidth))).collect())
    })
}

#[cfg(not(windows))]
pub(crate) fn advances(_file: &Path, _index: u32, _weight: Option<u16>, _pixel: f64, _glyphs: &[u16]) -> Option<Vec<(i64, i64)>> {
    None
}
