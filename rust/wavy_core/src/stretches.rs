//! A row of a picture by the stretches of it that hold anything. What a layer draws
//! is most often a small part of the box round it -- a slanting shape, a thin line,
//! letters -- and a loop over all the pixels of the box spends its time finding out,
//! one by one, that there is nothing there. Here sixteen are asked at once.

/// Pixels asked together.
pub const LOT: usize = 16;

/// Whether not one bit of these bytes is set.
#[inline(always)]
pub fn nought(bytes: &[u8]) -> bool {
    bytes.iter().fold(0, |all, b| all | b) == 0
}

/// `each(from, to)` for every stretch of a row (`BYTES` to a pixel) that holds
/// anything, from the left: whole lots of sixteen pixels counted from the row's
/// start, the last as short as the row has it. What lies between is all noughts.
#[inline(always)]
pub fn each<const BYTES: usize>(row: &[u8], mut each: impl FnMut(usize, usize)) {
    let count = row.len() / BYTES;
    let mut begun = None;
    for (k, lot) in row[..count * BYTES].chunks(LOT * BYTES).enumerate() {
        match (nought(lot), begun) {
            (false, None) => begun = Some(k * LOT),
            (true, Some(from)) => {
                begun = None;
                each(from, k * LOT);
            }
            _ => {}
        }
    }
    if let Some(from) = begun {
        each(from, count);
    }
}

#[cfg(test)]
mod tests {
    /// Every pixel that holds anything is in one stretch, and no stretch has a lot at
    /// either end that holds nothing.
    #[test]
    fn nothing_that_shows_is_left_out() {
        let mut any = 0x1234_5678u32;
        let mut next = || {
            any ^= any << 13;
            any ^= any >> 17;
            any ^= any << 5;
            any
        };
        for wide in [0usize, 1, 5, 15, 16, 17, 31, 32, 33, 64, 100, 257] {
            for much in [0u32, 1, 8, 60, 100] {
                let row: Vec<u8> = (0..wide * 4).map(|_| if next() % 400 < much * 4 { next() as u8 } else { 0 }).collect();
                let mut within = vec![false; wide];
                let mut last = 0;
                super::each::<4>(&row, |from, to| {
                    assert!(from >= last && to > from && to <= wide, "{from}..{to} after {last} of {wide}");
                    last = to;
                    within[from..to].fill(true);
                    assert!(!super::nought(&row[from * 4..(from + super::LOT).min(to) * 4]));
                    assert!(!super::nought(&row[(to - 1) / super::LOT * super::LOT * 4..to * 4]));
                });
                for (x, pixel) in row.chunks_exact(4).enumerate() {
                    assert!(within[x] || super::nought(pixel), "pixel {x} of {wide} left out");
                }
            }
        }
    }
}
