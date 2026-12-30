//! A picture's bytes made few and quickly, and the very same ones made of them again:
//! at 1920x1080 a few milliseconds one way and fewer the other, where deflating them
//! took ten to twenty times as long and left more.
//!
//! What a row is besides what the row above says of it, 64 pixels at a time. Rows of
//! one picture are much alike: what is left are small numbers, up or down, and red and
//! blue mostly go the way green goes, so they are told by how they differ from it.
//! Small numbers have few bits. Eight of them turned on their side are eight bytes, the
//! first of the lowest bits of all eight, and those of the bits nobody has are left out.
//! Nowhere does one pixel wait for the one before it, as it does in a deflated row: all
//! 64 are worked on together, by whatever the processor has for that.

use wavy_lanes::at_best;

/// So many pixels at a time.
const GROUP: usize = 64;
const BYTES: usize = GROUP * 4;
/// Two pixels more of the row above on either side.
const EDGE: usize = 8;
const ABOVE: usize = EDGE + BYTES + EDGE;
/// The most a group takes: which eights there are, how many bits those have, and all
/// the bits; and the most that is read or written past its end.
const ROOM: usize = 1 + 16 + BYTES + 8;
/// Every so many rows each way to guess is tried, and the best is that of the next ones.
const TRIED: usize = 8;
const WAYS: usize = 3;

/// What a mark says of a group: that it is the row above, that there is more, and that
/// there is of its coverage too. The two bits above are the way it is guessed.
const SAME: u8 = 0;
const COLOUR: u8 = 1;
const COVER: u8 = 2;

/// The bits of each eight bytes turned on their side: the first byte is of the lowest
/// bits, and turned again it is as it was.
#[inline(always)]
fn turn(eights: &mut [u64; 32]) {
    for x in eights {
        let t = (*x ^ (*x >> 7)) & 0x00AA_00AA_00AA_00AA;
        let y = *x ^ t ^ (t << 7);
        let t = (y ^ (y >> 14)) & 0x0000_CCCC_0000_CCCC;
        let y = y ^ t ^ (t << 14);
        let t = (y ^ (y >> 28)) & 0x0000_0000_F0F0_F0F0;
        *x = y ^ t ^ (t << 28);
    }
}

/// What the row above says of the group: the pixel there; that and those beside it, as
/// grain is best guessed; or five of them.
#[inline(always)]
fn guess(way: usize, above: &[u8; ABOVE]) -> [u8; BYTES] {
    let mean = |a: u8, b: u8| ((u16::from(a) + u16::from(b) + 1) >> 1) as u8;
    let mut out = [0; BYTES];
    match way {
        0 => out.copy_from_slice(&above[EDGE..EDGE + BYTES]),
        1 => {
            for (i, v) in out.iter_mut().enumerate() {
                *v = mean(above[i + 8], mean(above[i + 4], above[i + 12]));
            }
        }
        _ => {
            for (i, v) in out.iter_mut().enumerate() {
                *v = mean(mean(above[i + 8], mean(above[i + 4], above[i + 12])), mean(above[i], above[i + 16]));
            }
        }
    }
    out
}

/// What the group is besides that, the eights of each channel after one another.
#[inline(always)]
fn left_over(way: usize, row: &[u8; BYTES], above: &[u8; ABOVE]) -> [u64; 32] {
    let guess = guess(way, above);
    let mut channels = [[0u8; GROUP]; 4];
    for i in 0..GROUP {
        let more = |c: usize| row[i * 4 + c].wrapping_sub(guess[i * 4 + c]);
        // (Up or down: 0, -1, 1, -2, 2 ... are 0, 1, 2, 3, 4.)
        let fold = |v: u8| (v << 1) ^ (((v as i8) >> 7) as u8);
        let green = more(1);
        channels[0][i] = fold(more(0).wrapping_sub(green));
        channels[1][i] = fold(green);
        channels[2][i] = fold(more(2).wrapping_sub(green));
        channels[3][i] = fold(more(3));
    }
    let mut eights = [0; 32];
    for (eights, channel) in eights.chunks_exact_mut(8).zip(&channels) {
        for (eight, bytes) in eights.iter_mut().zip(channel.chunks_exact(8)) {
            *eight = u64::from_le_bytes(bytes.try_into().unwrap_or_default());
        }
    }
    turn(&mut eights);
    eights
}

/// How many bits the largest of an eight has.
#[inline(always)]
fn bits(eight: u64) -> usize {
    8 - (eight.leading_zeros() / 8) as usize
}

/// The group written, its mark and how long it is. `way` is how it is guessed, looked for
/// anew where it is to be `tried`.
#[inline(always)]
fn put(way: &mut usize, tried: bool, row: &[u8; BYTES], above: &[u8; ABOVE], out: &mut [u8; ROOM]) -> (u8, usize) {
    let mut other = 0;
    for (a, b) in row.iter().zip(&above[EDGE..EDGE + BYTES]) {
        other |= a ^ b;
    }
    if other == 0 {
        return (SAME, 0);
    }
    if tried {
        let long = |way| left_over(way, row, above).into_iter().map(bits).sum::<usize>();
        *way = (0..WAYS).min_by_key(|&w| long(w)).unwrap_or(0);
    }
    let eights = match *way {
        0 => left_over(0, row, above),
        1 => left_over(1, row, above),
        _ => left_over(2, row, above),
    };
    let covers = eights[24..].iter().fold(0, |a, b| a | b) != 0;
    let channels = if covers { 4 } else { 3 };
    let mut there = 0;
    for k in 0..8 {
        there |= u8::from(eights[k] | eights[8 + k] | eights[16 + k] | eights[24 + k] != 0) << k;
    }
    let (mut widths, mut told) = (0u128, 0);
    let mut at = 1 + (there.count_ones() as usize * channels).div_ceil(2);
    let heads = at;
    for k in (0..8).filter(|k| there >> k & 1 != 0) {
        for channel in eights.chunks_exact(8).take(channels) {
            let bits = bits(channel[k]);
            widths |= (bits as u128) << told;
            told += 4;
            // (All eight, and the next begins where the empty ones do.)
            out[at..at + 8].copy_from_slice(&channel[k].to_le_bytes());
            at += bits;
        }
    }
    out[0] = there;
    out[1..heads].copy_from_slice(&widths.to_le_bytes()[..heads - 1]);
    (if covers { COVER } else { COLOUR } | (*way as u8) << 2, at)
}

/// By how many bits an eight has: that, and which of eight bytes read are its own.
const OWN: [(usize, u64); 16] = {
    let mut own = [(8, u64::MAX); 16];
    let mut bits = 0;
    while bits < 8 {
        own[bits] = (bits, (1 << (8 * bits)) - 1);
        bits += 1;
    }
    own
};

/// The group made again, and how long it was.
#[inline(always)]
fn take(mark: u8, from: &[u8; ROOM], above: &[u8; ABOVE], row: &mut [u8; BYTES]) -> usize {
    let channels = if mark & 3 == COVER { 4 } else { 3 };
    let there = from[0];
    let mut widths = u128::from_le_bytes(from[1..17].try_into().unwrap_or_default());
    let mut at = 1 + (there.count_ones() as usize * channels).div_ceil(2);
    let mut eights = [0; 32];
    for k in (0..8).filter(|k| there >> k & 1 != 0) {
        for channel in eights.chunks_exact_mut(8).take(channels) {
            let (bits, own) = OWN[widths as usize & 15];
            widths >>= 4;
            channel[k] = u64::from_le_bytes(from[at..at + 8].try_into().unwrap_or_default()) & own;
            at += bits;
        }
    }
    turn(&mut eights);
    let mut folded = [[0u8; GROUP]; 4];
    for (eights, channel) in eights.chunks_exact(8).zip(&mut folded) {
        for (eight, bytes) in eights.iter().zip(channel.chunks_exact_mut(8)) {
            bytes.copy_from_slice(&eight.to_le_bytes());
        }
    }
    let guess = match mark >> 2 {
        0 => guess(0, above),
        1 => guess(1, above),
        _ => guess(2, above),
    };
    for i in 0..GROUP {
        let more = |c: usize| (folded[c][i] >> 1) ^ (folded[c][i] & 1).wrapping_neg();
        let green = more(1);
        row[i * 4] = guess[i * 4].wrapping_add(more(0).wrapping_add(green));
        row[i * 4 + 1] = guess[i * 4 + 1].wrapping_add(green);
        row[i * 4 + 2] = guess[i * 4 + 2].wrapping_add(more(2).wrapping_add(green));
        row[i * 4 + 3] = guess[i * 4 + 3].wrapping_add(more(3));
    }
    at
}

/// The row above from two pixels before a group to two after it, those at its ends
/// repeated beyond them: where it lies, or made in `room`.
#[inline(always)]
fn above_of<'a>(above: &'a [u8], from: usize, room: &'a mut [u8; ABOVE]) -> &'a [u8; ABOVE] {
    if let Some(there) = from.checked_sub(EDGE).and_then(|a| above.get(a..a + ABOVE)).and_then(|a| a.try_into().ok()) {
        return there;
    }
    let last = (above.len() / 4).saturating_sub(1);
    for (i, pixel) in room.chunks_exact_mut(4).enumerate() {
        let x = (from / 4 + i).saturating_sub(EDGE / 4).min(last);
        pixel.copy_from_slice(&above[x * 4..x * 4 + 4]);
    }
    room
}

/// The bytes of a picture of four channels, `width` pixels in a row, made few.
pub fn pack(picture: &[u8], width: usize) -> Vec<u8> {
    at_best(
        #[inline(always)]
        || {
            let mut out = Vec::with_capacity(picture.len() / 4);
            if width == 0 {
                return out;
            }
            let long = width * 4;
            let groups = width.div_ceil(GROUP);
            let marks = groups.div_ceil(2);
            // A row at a time: its groups' marks, two in a byte, and the groups.
            let mut packed = vec![0; marks + groups * ROOM];
            let (nothing, mut ways) = (vec![0; long], vec![0; groups]);
            let mut above = &nothing[..];
            for (y, row) in picture.chunks_exact(long).enumerate() {
                packed[..marks].fill(0);
                let mut at = marks;
                for (g, way) in ways.iter_mut().enumerate() {
                    let (from, mut room, mut whole) = (g * BYTES, [0; ABOVE], [0; BYTES]);
                    let above = above_of(above, from, &mut room);
                    let group = match row.get(from..from + BYTES).and_then(|r| r.try_into().ok()) {
                        Some(group) => group,
                        None => {
                            // Beyond the row's end nothing else than above it.
                            whole.copy_from_slice(&above[EDGE..EDGE + BYTES]);
                            whole[..long - from].copy_from_slice(&row[from..]);
                            &whole
                        }
                    };
                    let Some(out) = packed[at..].first_chunk_mut() else { break };
                    let (mark, took) = put(way, y % TRIED == 0, group, above, out);
                    packed[g / 2] |= mark << (g % 2 * 4);
                    at += took;
                }
                out.extend_from_slice(&packed[..at]);
                above = row;
            }
            // (The last group is read as if it were the longest.)
            out.resize(out.len() + ROOM, 0);
            out.shrink_to_fit();
            out
        },
    )
}

/// The picture's bytes again; none where these are not of one of that size.
pub fn unpack(packed: &[u8], width: usize, height: usize) -> Option<Vec<u8>> {
    if width == 0 || height == 0 {
        return packed.is_empty().then(Vec::new);
    }
    at_best(
        #[inline(always)]
        || {
            let long = width * 4;
            let groups = width.div_ceil(GROUP);
            let mut out = vec![0; long * height];
            let nothing = vec![0; long];
            let mut at = 0;
            for y in 0..height {
                let (done, rest) = out.split_at_mut(y * long);
                let above = if y > 0 { &done[(y - 1) * long..] } else { &nothing };
                let marks = packed.get(at..at + groups.div_ceil(2))?;
                at += marks.len();
                for (g, row) in rest[..long].chunks_mut(BYTES).enumerate() {
                    let (from, mark) = (g * BYTES, marks[g / 2] >> (g % 2 * 4) & 15);
                    if mark == SAME {
                        row.copy_from_slice(&above[from..from + row.len()]);
                        continue;
                    }
                    let mut room = [0; ABOVE];
                    let above = above_of(above, from, &mut room);
                    let group = packed.get(at..)?.first_chunk()?;
                    at += match row.try_into() {
                        Ok(row) => take(mark, group, above, row),
                        Err(_) => {
                            let mut whole = [0; BYTES];
                            let took = take(mark, group, above, &mut whole);
                            row.copy_from_slice(&whole[..row.len()]);
                            took
                        }
                    };
                }
            }
            (at + ROOM == packed.len()).then_some(out)
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn next(seed: &mut u32) -> u32 {
        *seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        *seed >> 8
    }

    /// What pictures are made of, by turns: nothing, one colour, a slope with a little grain
    /// in it, noise in every bit, and coverage that fades.
    fn picture(w: usize, h: usize, seed: &mut u32) -> Vec<u8> {
        let kinds: Vec<u32> = (0..4).map(|_| next(seed) % 5).collect();
        let mut out = Vec::with_capacity(w * h * 4);
        for y in 0..h {
            for x in 0..w {
                let kind = kinds[usize::from(x > w / 2) + 2 * usize::from(y > h / 2)];
                let r = next(seed);
                out.extend_from_slice(&match kind {
                    0 => [0; 4],
                    1 => [200, 30, 9, 255],
                    2 => {
                        let v = (x / 3 + y) as u8;
                        [v.wrapping_add((r & 3) as u8), v, v.wrapping_sub((r >> 2 & 1) as u8), 255]
                    }
                    3 => r.wrapping_mul(0x9E37_79B1).to_le_bytes(),
                    _ => [(y * 5) as u8, 0, 0, (x * 7) as u8],
                });
            }
        }
        out
    }

    /// Every size round those of a group, of whatever is in it, comes back as it was.
    #[test]
    fn every_byte_comes_back() {
        let mut seed = 7;
        for w in [1, 2, 3, 5, 31, 62, 63, 64, 65, 66, 67, 127, 128, 129, 130, 194, 321] {
            for h in [1, 2, 7, 8, 9, 40] {
                for _ in 0..4 {
                    let picture = picture(w, h, &mut seed);
                    let packed = pack(&picture, w);
                    assert!(packed.len() <= h * w.div_ceil(GROUP) * (ROOM - 7) + ROOM, "{w} x {h}: {}", packed.len());
                    assert!(unpack(&packed, w, h).as_ref() == Some(&picture), "{w} x {h}");
                }
            }
        }
        assert_eq!(unpack(&pack(&[], 0), 0, 5), Some(Vec::new()));
    }

    /// One colour takes next to nothing, a slope with grain in it less than half.
    #[test]
    fn what_is_alike_takes_little() {
        let (w, h, mut seed) = (640, 360, 3);
        let flat = [90, 80, 70, 255].repeat(w * h);
        assert!(pack(&flat, w).len() < flat.len() / 200, "{}", pack(&flat, w).len());
        let slope: Vec<u8> = (0..w * h)
            .flat_map(|i| {
                let v = (i % w / 5 + i / w / 3) as u8 / 2 + (next(&mut seed) % 6) as u8;
                [v, v, v, 255]
            })
            .collect();
        assert!(pack(&slope, w).len() < slope.len() / 4, "{}", pack(&slope, w).len());
    }

    /// Bytes cut short, of another size or of nothing at all are no picture, and nothing worse.
    #[test]
    fn what_is_no_picture_is_none() {
        let mut seed = 11;
        let (w, h) = (150, 20);
        let packed = pack(&picture(w, h, &mut seed), w);
        for cut in [0, 1, 2, 100, packed.len() / 2, packed.len() - ROOM, packed.len() - 1] {
            assert_eq!(unpack(&packed[..cut], w, h), None, "{cut}");
        }
        assert_eq!(unpack(&packed, w, h + 1), None);
        assert_eq!(unpack(&packed, w, h - 1), None);
        for _ in 0..200 {
            let bytes: Vec<u8> = (0..5000).map(|_| next(&mut seed) as u8).collect();
            let _ = unpack(&bytes, w, h);
        }
    }
}
