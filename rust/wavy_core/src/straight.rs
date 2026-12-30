//! A premultiplied eight-bit frame made straight where it lies: engine.cpp's
//! straightFrame, step for step. One row in eight is looked at first, four
//! pixels at a time, to tell a frame that is mostly half-clear -- soft tiles,
//! a glow over nothing, which Qt's own conversion does quicker whole -- from
//! one that is mostly opaque or clear; in that one every pixel that is
//! neither is looked up in Qt's own table, four at a time past the ones with
//! nothing to change. The table is Qt's (engine.cpp's unpremultiplyTable,
//! Qt's conversion of every value at every alpha), the picture the host's.
//! RGBA in memory: alpha is the top byte of each pixel's word.

/// Qt's straight value of each premultiplied value at each alpha:
/// `[alpha][premultiplied value]`.
pub type Table = [[u8; 256]; 256];

/// One pixel made straight; an opaque or a clear one is the same either way.
#[inline(always)]
fn convert(pixel: &mut u32, table: &Table) {
    let p = *pixel;
    let a = p >> 24;
    if a == 255 || p == 0 {
        return;
    }
    let to = &table[a as usize];
    *pixel = (a << 24)
        | (u32::from(to[((p >> 16) & 0xff) as usize]) << 16)
        | (u32::from(to[((p >> 8) & 0xff) as usize]) << 8)
        | u32::from(to[(p & 0xff) as usize]);
}

#[cfg(target_arch = "x86_64")]
mod four {
    use core::arch::x86_64::*;

    /// Whether all four pixels at `at` are opaque or clear (nothing to change).
    ///
    /// # Safety
    /// Four pixels can be read at `at`.
    #[inline(always)]
    pub(super) unsafe fn unchanged(at: *const u32) -> bool {
        let alpha = _mm_set1_epi32(0xff00_0000u32 as i32);
        let clear = _mm_setzero_si128();
        let four = _mm_loadu_si128(at as *const __m128i);
        let same = _mm_or_si128(_mm_cmpeq_epi32(_mm_and_si128(four, alpha), alpha), _mm_cmpeq_epi32(four, clear));
        _mm_movemask_epi8(same) == 0xffff
    }
}

/// Whether Qt's own conversion of the whole frame is the quicker: more than
/// one group of four pixels in five, along every eighth row, has something to
/// change. (Off x86-64 the C++ never looked, and nor does this.)
///
/// # Safety
/// `pixels` holds `height` rows of `stride` bytes, each `width` 32-bit pixels.
pub unsafe fn mostly_busy(pixels: *const u8, stride: isize, width: i32, height: i32) -> bool {
    #[cfg(target_arch = "x86_64")]
    {
        let (mut groups, mut busy) = (0i64, 0i64);
        let mut y = 0i32;
        while y < height {
            let row = pixels.offset(stride * y as isize) as *const u32;
            let mut x = 0i32;
            while x + 4 <= width {
                if !four::unchanged(row.add(x as usize)) {
                    busy += 1;
                }
                x += 4;
                groups += 1;
            }
            y += 8;
        }
        busy * 5 > groups
    }
    #[cfg(not(target_arch = "x86_64"))]
    {
        let _ = (pixels, stride, width, height);
        false
    }
}

/// The frame made straight where it lies, through Qt's `table`.
///
/// # Safety
/// `pixels` holds `height` rows of `stride` bytes, each `width` 32-bit pixels,
/// and nobody else is reading or writing them.
pub unsafe fn convert_frame(pixels: *mut u8, stride: isize, width: i32, height: i32, table: &Table) {
    if width <= 0 || height <= 0 {
        return;
    }
    let width = width as usize;
    for y in 0..height {
        let row = std::slice::from_raw_parts_mut(pixels.offset(stride * y as isize) as *mut u32, width);
        let mut x = 0usize;
        #[cfg(target_arch = "x86_64")]
        {
            // Four at a time past the ones with nothing to change: one at a
            // time, the passing over alone took a millisecond of an HD frame.
            while x + 4 <= width {
                if !four::unchanged(row.as_ptr().add(x)) {
                    for pixel in &mut row[x..x + 4] {
                        convert(pixel, table);
                    }
                }
                x += 4;
            }
        }
        for pixel in &mut row[x..] {
            convert(pixel, table);
        }
    }
}

pub mod ffi {
    use super::*;

    /// engine.cpp's straightFrame, the part after the format is known: 1 when
    /// the frame is mostly half-clear and Qt's own conversion should make it
    /// whole (nothing written), else 0 with every pixel made straight in
    /// place through `table` (256 x 256 bytes, `[alpha][value]`).
    ///
    /// # Safety
    /// `pixels` holds the frame; `table` the 65,536 values.
    #[no_mangle]
    pub unsafe extern "C" fn wavy_straight_frame(pixels: *mut u8, stride: i64, width: i32, height: i32, table: *const u8) -> i32 {
        if pixels.is_null() || table.is_null() || width <= 0 || height <= 0 {
            return 0;
        }
        if mostly_busy(pixels, stride as isize, width, height) {
            return 1;
        }
        convert_frame(pixels, stride as isize, width, height, &*(table as *const Table));
        0
    }

    /// Only the look at every eighth row: 1 when Qt's own conversion is the
    /// quicker for this frame. (Read through a pointer to const, so the host
    /// need not make a shared picture its own to ask.)
    ///
    /// # Safety
    /// `pixels` holds the frame.
    #[no_mangle]
    pub unsafe extern "C" fn wavy_straight_frame_busy(pixels: *const u8, stride: i64, width: i32, height: i32) -> i32 {
        if pixels.is_null() || width <= 0 || height <= 0 {
            return 0;
        }
        i32::from(mostly_busy(pixels, stride as isize, width, height))
    }

    /// The conversion alone, whatever the look would say.
    ///
    /// # Safety
    /// As wavy_straight_frame.
    #[no_mangle]
    pub unsafe extern "C" fn wavy_straight_frame_convert(pixels: *mut u8, stride: i64, width: i32, height: i32, table: *const u8) {
        if pixels.is_null() || table.is_null() {
            return;
        }
        convert_frame(pixels, stride as isize, width, height, &*(table as *const Table));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A table like Qt's: value * 255 / alpha, rounded (the tests only need
    /// one that is not the identity).
    fn table() -> Box<Table> {
        let mut t = Box::new([[0u8; 256]; 256]);
        for a in 0..256usize {
            for v in 0..256usize {
                let v = v.min(a);
                t[a][v] = if a == 0 { 0 } else { ((v * 255 + a / 2) / a).min(255) as u8 };
            }
        }
        for a in 0..256usize {
            for v in a + 1..256 {
                t[a][v] = t[a][a];
            }
        }
        t
    }

    #[test]
    fn opaque_and_clear_pass_and_the_rest_are_looked_up() {
        let t = table();
        let mut px: Vec<u32> = vec![0xff10_2030, 0, 0x8040_2010, 0x0101_0101, 0x80ff_ffff, 0xff00_0000, 0x4020_1008];
        let want: Vec<u32> = px
            .iter()
            .map(|&p| {
                let mut q = p;
                convert(&mut q, &t);
                q
            })
            .collect();
        unsafe { convert_frame(px.as_mut_ptr() as *mut u8, (px.len() * 4) as isize, px.len() as i32, 1, &t) };
        assert_eq!(px, want);
        assert_eq!(px[0], 0xff10_2030);
        assert_eq!(px[1], 0);
        assert_eq!(px[2] >> 24, 0x80);
        assert_eq!((px[2] >> 16) & 0xff, u32::from(t[0x80][0x40]));
    }

    #[cfg(target_arch = "x86_64")]
    #[test]
    fn a_half_clear_frame_is_left_to_qt() {
        let soft = vec![0x8040_4040u32; 64 * 16];
        let opaque = vec![0xff40_4040u32; 64 * 16];
        unsafe {
            assert!(mostly_busy(soft.as_ptr() as *const u8, 256, 64, 16));
            assert!(!mostly_busy(opaque.as_ptr() as *const u8, 256, 64, 16));
        }
    }
}
