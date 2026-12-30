//! Two things Qt does with a QString that what a project computes leans on:
//! `qHash` with no seed (a layer's own number for its expressions'
//! randomness), and `QString::compare(.., Qt::CaseInsensitive)` (an
//! Expression Control found by its name). Both taken from Qt 6.8.3 by
//! probing it (scratchpad probe2/qhash*.cpp, fold.cpp).

use super::fold_table;

/// MurmurHash64A of up to eight bytes, as Qt hashes a short key: its tail
/// put together first byte highest.
fn murmur(d: &[u8], seed: u64) -> u64 {
    const M: u64 = 0xc6a4_a793_5bd1_e995;
    const R: u32 = 47;
    let mut h = seed ^ (d.len() as u64).wrapping_mul(M);
    let full = d.len() - d.len() % 8;
    for chunk in d[..full].chunks_exact(8) {
        let mut k = u64::from_le_bytes(chunk.try_into().unwrap_or([0; 8]));
        k = k.wrapping_mul(M);
        k ^= k >> R;
        k = k.wrapping_mul(M);
        h ^= k;
        h = h.wrapping_mul(M);
    }
    let tail = &d[full..];
    if !tail.is_empty() {
        h ^= tail.iter().fold(0u64, |v, &b| (v << 8) | u64::from(b));
        h = h.wrapping_mul(M);
    }
    h ^= h >> R;
    h = h.wrapping_mul(M);
    h ^= h >> R;
    h
}

/// SipHash-1-2, as Qt hashes a longer key: the seed and the key's length
/// in bytes as its two keys.
fn siphash(d: &[u8], k0: u64, k1: u64) -> u64 {
    let mut v0 = 0x736f_6d65_7073_6575u64 ^ k0;
    let mut v1 = 0x646f_7261_6e64_6f6du64 ^ k1;
    let mut v2 = 0x6c79_6765_6e65_7261u64 ^ k0;
    let mut v3 = 0x7465_6462_7974_6573u64 ^ k1;
    let round = |v0: &mut u64, v1: &mut u64, v2: &mut u64, v3: &mut u64| {
        *v0 = v0.wrapping_add(*v1);
        *v1 = v1.rotate_left(13);
        *v1 ^= *v0;
        *v0 = v0.rotate_left(32);
        *v2 = v2.wrapping_add(*v3);
        *v3 = v3.rotate_left(16);
        *v3 ^= *v2;
        *v0 = v0.wrapping_add(*v3);
        *v3 = v3.rotate_left(21);
        *v3 ^= *v0;
        *v2 = v2.wrapping_add(*v1);
        *v1 = v1.rotate_left(17);
        *v1 ^= *v2;
        *v2 = v2.rotate_left(32);
    };
    let full = d.len() - d.len() % 8;
    for chunk in d[..full].chunks_exact(8) {
        let m = u64::from_le_bytes(chunk.try_into().unwrap_or([0; 8]));
        v3 ^= m;
        round(&mut v0, &mut v1, &mut v2, &mut v3);
        v0 ^= m;
    }
    let mut b = (d.len() as u64 & 0xff) << 56;
    for (i, &byte) in d[full..].iter().enumerate() {
        b |= u64::from(byte) << (8 * i);
    }
    v3 ^= b;
    round(&mut v0, &mut v1, &mut v2, &mut v3);
    v0 ^= b;
    v2 ^= 0xff;
    round(&mut v0, &mut v1, &mut v2, &mut v3);
    round(&mut v0, &mut v1, &mut v2, &mut v3);
    v0 ^ v1 ^ v2 ^ v3
}

/// `qHash(QString)`: the hash of its UTF-16 units' bytes, no seed.
pub fn qhash(units: &[u16]) -> u64 {
    let bytes: Vec<u8> = units.iter().flat_map(|u| u.to_le_bytes()).collect();
    if bytes.len() <= 8 {
        murmur(&bytes, 0)
    } else {
        siphash(&bytes, 0, bytes.len() as u64)
    }
}

/// `QChar::toCaseFolded` of a code point.
fn fold_code(c: u32) -> u32 {
    if c <= 0xffff {
        match fold_table::BMP.binary_search_by_key(&(c as u16), |&(from, _)| from) {
            Ok(at) => u32::from(fold_table::BMP[at].1),
            Err(_) => c,
        }
    } else {
        match fold_table::SUPPLEMENTARY.binary_search_by_key(&c, |&(from, _)| from) {
            Ok(at) => fold_table::SUPPLEMENTARY[at].1,
            Err(_) => c,
        }
    }
}

/// What Qt compares a unit as, folded (qstring.cpp's foldCase): a low
/// surrogate after a high one as their code point, folded; any other unit
/// as itself, folded.
fn folded(unit: u16, last: &mut u16) -> u32 {
    let low = (0xdc00..0xe000).contains(&unit);
    let high_before = (0xd800..0xdc00).contains(last);
    let c = if low && high_before { 0x10000 + ((u32::from(*last) - 0xd800) << 10) + (u32::from(unit) - 0xdc00) } else { u32::from(unit) };
    *last = unit;
    fold_code(c)
}

/// `a.compare(b, Qt::CaseInsensitive) == 0`.
pub fn equal_ignoring_case(a: &[u16], b: &[u16]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let (mut la, mut lb) = (0u16, 0u16);
    a.iter().zip(b).all(|(&x, &y)| folded(x, &mut la) == folded(y, &mut lb))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn h(t: &str) -> u64 {
        qhash(&t.encode_utf16().collect::<Vec<u16>>())
    }

    /// Qt 6.8.3's answers (scratchpad probe2/qhash.cpp).
    #[test]
    fn hashed_as_qt() {
        assert_eq!(h(""), 0);
        assert_eq!(h("a"), 0xdf827c8cf9938404);
        assert_eq!(h("ab"), 0x5cc77701a8efd603);
        assert_eq!(h("abc"), 0xb514b36f557986d6);
        assert_eq!(h("abcdefgh"), 0xe121e1c1b14ed4d9);
        assert_eq!(h("abcdefghi"), 0xdbd684909b6450a2);
        assert_eq!(h("Layer 1"), 0x02b1f456c0f42070);
        assert_eq!(h("3f2b8c1e-9a4d-4c6b-8e2f-1a2b3c4d5e6f"), 0x4486b871dc239445);
        assert_eq!(h("0123456789abcdef0123456789"), 0xacc0d198705a18f7);
        assert_eq!(h("\u{3053}\u{3068}\u{30ce}\u{30cf}"), 0x7fc64fb7c20aa4c9);
    }

    #[test]
    fn folded_as_qt() {
        let u = |t: &str| t.encode_utf16().collect::<Vec<u16>>();
        assert!(equal_ignoring_case(&u("Speed"), &u("sPEED")));
        assert!(equal_ignoring_case(&u("STRASSE"), &u("strasse")));
        assert!(!equal_ignoring_case(&u("Speed"), &u("Speeds")));
        assert!(equal_ignoring_case(&u("\u{10400}"), &u("\u{10428}")));
        assert!(equal_ignoring_case(&u("\u{212A}"), &u("k")));
    }
}
