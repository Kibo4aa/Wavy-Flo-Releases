//! Smooth noise that is the same on every run and every machine, so a render
//! repeats frame for frame (plugins/sway/noise.h).

pub fn hash32(mut x: u32) -> u32 {
    x ^= x >> 16;
    x = x.wrapping_mul(0x7feb352d);
    x ^= x >> 15;
    x = x.wrapping_mul(0x846ca68b);
    x ^= x >> 16;
    x
}

/// A value in -1..1 for lattice point `i`.
pub fn hash_signed(seed: u32, i: i64) -> f64 {
    let lo = i as u64 as u32;
    let hi = ((i as u64) >> 32) as u32;
    let h = hash32(seed ^ hash32(lo ^ hash32(hi.wrapping_add(0x9e3779b9))));
    (f64::from(h) / 4294967295.0) * 2.0 - 1.0
}

/// Catmull-Rom through random values on the integers; with `period` above 0
/// the lattice wraps, so the noise repeats every `period` units.
pub fn noise1(u: f64, seed: u32, period: i64) -> f64 {
    let floor = u.floor();
    let i = floor as i64;
    let f = u - floor;
    let at = |mut k: i64| {
        if period > 0 {
            k %= period;
            if k < 0 {
                k += period;
            }
        }
        hash_signed(seed, k)
    };
    let (p0, p1, p2, p3) = (at(i.wrapping_sub(1)), at(i), at(i.wrapping_add(1)), at(i.wrapping_add(2)));
    0.5 * (2.0 * p1
        + (-p0 + p2) * f
        + (2.0 * p0 - 5.0 * p1 + 4.0 * p2 - p3) * f * f
        + (-p0 + 3.0 * p1 - 3.0 * p2 + p3) * f * f * f)
}

/// Two octaves, still periodic when `period` is (the second doubles both).
pub fn fbm1(u: f64, seed: u32, period: i64) -> f64 {
    (noise1(u, seed, period) + 0.5 * noise1(u * 2.0 + 17.0, seed ^ 0x5bd1e995, period.wrapping_mul(2))) / 1.25
}
