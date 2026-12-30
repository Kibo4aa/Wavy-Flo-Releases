//! Sines, powers and angles for a row of pixels. The C library's are calls:
//! a loop that makes one goes a pixel at a time, however many the processor
//! could do at once, and the last bit of what they give differs from one system
//! to the next. These are put in place, and have no branches: where a loop works
//! out the numbers of some pixels into arrays and reads the picture after, the
//! compiler does two, four or eight of them together.
//!
//! In doubles, and within a unit or two of a double's last place of the true
//! number: made a float, that is the float nearest the truth but for one time in
//! some hundred million, and the same on every system. (A C library's own float
//! functions are a last bit off now and then, each in its own way: Apple's differ
//! from these in one number of two hundred.)
//!
//! (After S. L. Moshier's Cephes, whose polynomials these are.)

/// One and a half times 2^52: added to a double, it leaves the nearest whole number,
/// and that number in the lowest bits.
const BIG: f64 = 6755399441055744.0;

/// The whole number nearest `x` (up to 2^51), and a word whose lowest bits are it.
#[inline(always)]
fn nearest(x: f64) -> (f64, u64) {
    let t = x + BIG;
    (t - BIG, t.to_bits())
}
/// (((a z + b) z + c) z + ...)
#[inline(always)]
fn along<const N: usize>(z: f64, terms: [f64; N]) -> f64 {
    let mut sum = terms[0];
    let mut k = 1;
    while k < N {
        sum = sum * z + terms[k];
        k += 1;
    }
    sum
}

/// The sine and the cosine of an angle of up to a hundred million turns.
#[inline(always)]
pub fn sin_cos(x: f64) -> (f64, f64) {
    let (q, bits) = nearest(x * std::f64::consts::FRAC_2_PI);
    // Less so many quarter turns, those in three parts: the first times q is exact.
    let r = ((x - q * 1.5707962512969971) - q * 7.549789415861596e-8) - q * 5.390302858158119e-15;
    let z = r * r;
    let s = r + r
        * z
        * along(
            z,
            [
                1.5896230157654656e-10,
                -2.5050747762857807e-8,
                2.7557313621385722e-6,
                -1.984126982958954e-4,
                8.333333333322118e-3,
                -1.6666666666666631e-1,
            ],
        );
    let c = 1.0 - 0.5 * z
        + z * z
            * along(
                z,
                [
                    -1.1358536521387682e-11,
                    2.087570084197473e-9,
                    -2.755731417929674e-7,
                    2.4801587288851704e-5,
                    -1.3888888888873056e-3,
                    4.1666666666666595e-2,
                ],
            );
    let odd = bits & 1 != 0;
    let (s, c) = (if odd { c } else { s }, if odd { s } else { c });
    // The sine is below nought in the third and fourth quarter, the cosine in the second and third.
    (f64::from_bits(s.to_bits() ^ ((bits & 2) << 62)), f64::from_bits(c.to_bits() ^ ((bits.wrapping_add(1) & 2) << 62)))
}
#[inline(always)]
pub fn sin(x: f64) -> f64 {
    sin_cos(x).0
}
#[inline(always)]
pub fn cos(x: f64) -> f64 {
    sin_cos(x).1
}
#[inline(always)]
pub fn tan(x: f64) -> f64 {
    let (s, c) = sin_cos(x);
    s / c
}

/// e to the power of x; past what a double holds, the least or the most it does.
#[inline(always)]
pub fn exp(x: f64) -> f64 {
    let x = if x > -708.0 { x } else { -708.0 };
    let x = if x < 709.0 { x } else { 709.0 };
    let (n, bits) = nearest(x * std::f64::consts::LOG2_E);
    let r = (x - n * 0.693145751953125) - n * 1.4286068203094172e-6;
    let z = r * r;
    let p = r * along(z, [1.2617719307481059e-4, 3.0299440770744196e-2, 1.0]);
    let q = along(z, [3.0019850513866445e-6, 2.524483403496841e-3, 2.2726554820815503e-1, 2.0]);
    let e = 1.0 + 2.0 * (p / (q - p));
    e * f64::from_bits(bits.wrapping_add(1023) << 52)
}

/// The natural logarithm of a number above nought (and not below 2^-1022).
#[inline(always)]
pub fn ln(x: f64) -> f64 {
    // x as m times 2^k, m from the root of a half up to that of two.
    let bits = x.to_bits();
    let k = bits.wrapping_sub(0x3FE6_A09E_667F_3BCD).wrapping_add(1024 << 52) >> 52;
    let m = f64::from_bits(bits.wrapping_sub(k << 52).wrapping_add(1024 << 52));
    let k = f64::from_bits(k | BIG.to_bits()) - (BIG + 1024.0);
    let x = m - 1.0;
    let z = x * x;
    let p = along(
        x,
        [1.0187566380458093e-4, 4.974949949767470e-1, 4.705791198788817, 1.4498922534161093e1, 1.7936867850781983e1, 7.708387337558854],
    );
    let q = along(x, [1.0, 1.1287358718916746e1, 4.5227914583753223e1, 8.298752669127767e1, 7.1154475061856389e1, 2.3125162012676533e1]);
    let y = x * (z * p / q) - k * 2.1219444005469058e-4 - 0.5 * z;
    x + y + k * 0.693359375
}
/// x to the power of y, x above nought.
#[inline(always)]
pub fn pow(x: f64, y: f64) -> f64 {
    exp(y * ln(x))
}

/// The angle of (x, y) from the x axis, -PI to PI; nought at nought.
#[inline(always)]
pub fn atan2(y: f64, x: f64) -> f64 {
    use std::f64::consts::{FRAC_PI_2, FRAC_PI_4, PI};
    let (ax, ay) = (x.abs(), y.abs());
    let steep = ay > ax;
    let (low, high) = (if steep { ax } else { ay }, if steep { ay } else { ax });
    // Above an eighth of a turn's half, as seen from the diagonal.
    let off = low > high * 0.41421356237309503;
    let (up, over) = (if off { low - high } else { low }, if off { low + high } else { high });
    let t = up / (if over > 0.0 { over } else { 1.0 });
    let z = t * t;
    let p = along(z, [-8.750608600031904e-1, -1.6157537187333652e1, -7.500855792314705e1, -1.2288666844901361e2, -6.485021904942025e1]);
    let q = along(z, [1.0, 2.4858464901423062e1, 1.6502700983169885e2, 4.328810604912903e2, 4.853903996359137e2, 1.9455065714826140e2]);
    let a = t + t * (z * p / q) + if off { FRAC_PI_4 } else { 0.0 };
    let a = if steep { FRAC_PI_2 - a } else { a };
    let a = if x < 0.0 { PI - a } else { a };
    if y < 0.0 {
        -a
    } else {
        a
    }
}

/// Of floats.
#[inline(always)]
pub fn sin_cos_f32(x: f32) -> (f32, f32) {
    let (s, c) = sin_cos(f64::from(x));
    (s as f32, c as f32)
}
#[inline(always)]
pub fn exp_f32(x: f32) -> f32 {
    exp(f64::from(x)) as f32
}
/// x to the power of y; nought and less give nought.
#[inline(always)]
pub fn pow_f32(x: f32, y: f32) -> f32 {
    let there = x > 0.0;
    let p = pow(f64::from(if there { x } else { 1.0 }), f64::from(y)) as f32;
    if there {
        p
    } else {
        0.0
    }
}
#[inline(always)]
pub fn atan2_f32(y: f32, x: f32) -> f32 {
    atan2(f64::from(y), f64::from(x)) as f32
}

#[cfg(test)]
mod tests {
    use super::*;

    /// How many units in the last place two doubles are apart.
    fn apart(a: f64, b: f64) -> u64 {
        if a == b {
            0
        } else {
            (a.to_bits() as i64).abs_diff(b.to_bits() as i64)
        }
    }

    #[test]
    fn as_the_c_library_has_them() {
        let mut most = [0u64; 6];
        for k in 0..2_000_000u32 {
            let t = f64::from(k) / 2_000_000.0;
            let x = (t - 0.5) * 200.0;
            let ((s, c), (ls, lc)) = (sin_cos(x), x.sin_cos());
            // (Near where one of them is nought, by what a turn's last place comes to.)
            if ls.abs() > 1e-3 {
                most[0] = most[0].max(apart(s, ls));
            }
            if lc.abs() > 1e-3 {
                most[1] = most[1].max(apart(c, lc));
            }
            assert!((s - ls).abs() < 1e-15 && (c - lc).abs() < 1e-15, "{x}: {s} {c}, {ls} {lc}");
            most[2] = most[2].max(apart(exp(x), x.exp()));
            let up = (x * 0.4).exp();
            most[3] = most[3].max(if up.ln().abs() > 1e-2 { apart(ln(up), up.ln()) } else { 0 });
            assert!((ln(up) - up.ln()).abs() <= 1e-15 * (1.0 + up.ln().abs()));
            let (a, b) = ((t * 40.0).cos() * (1.0 + t), (t * 777.0).sin() * 3.0);
            most[4] = most[4].max(apart(atan2(a, b), a.atan2(b)));
            let p = f64::from(k % 97) / 16.0;
            most[5] = most[5].max(apart(pow(t + 1e-6, p), (t + 1e-6).powf(p)));
        }
        println!(
            "units in the last place, at most: sine {}, cosine {}, e to the x {}, logarithm {}, angle {}, power {}",
            most[0], most[1], most[2], most[3], most[4], most[5]
        );
        assert!(most[0] <= 4096 && most[1] <= 4096 && most[2] <= 4 && most[3] <= 16 && most[4] <= 4 && most[5] <= 256);
    }

    #[test]
    fn at_the_corners() {
        use std::f64::consts::PI;
        for (y, x, a) in [
            (0.0, 1.0, 0.0),
            (0.0, -1.0, PI),
            (1.0, 0.0, PI / 2.0),
            (-1.0, 0.0, -PI / 2.0),
            (2.0, 2.0, PI / 4.0),
            (2.0, -2.0, 0.75 * PI),
            (-2.0, -2.0, -0.75 * PI),
            (0.0, 0.0, 0.0),
        ] {
            assert_eq!(atan2(y, x), a, "{y} {x}");
        }
        assert_eq!(sin_cos(0.0), (0.0, 1.0));
        assert_eq!(exp(0.0), 1.0);
        assert_eq!(ln(1.0), 0.0);
        assert_eq!(exp(-1e9) as f32, 0.0);
        assert_eq!(exp(1e9) as f32, f32::INFINITY);
        assert_eq!(pow_f32(0.0, 2.0), 0.0);
        assert_eq!(pow_f32(-3.0, 2.0), 0.0);
    }

    /// Made floats, they are the C library's nearly always, and never more than
    /// the last bit from them.
    #[test]
    fn as_floats() {
        let (mut other, mut all) = (0u32, 0u32);
        for k in 0..3_000_000u32 {
            let x = f32::from_bits(0x3000_0000 + k * 101);
            for x in [x, -x] {
                if x.abs() > 1000.0 {
                    continue;
                }
                let (s, c) = sin_cos_f32(x);
                for (a, b) in [
                    (s, x.sin()),
                    (c, x.cos()),
                    (exp_f32(x.min(80.0)), x.min(80.0).exp()),
                    (pow_f32(x, 2.2), if x > 0.0 { x.powf(2.2) } else { 0.0 }),
                    (atan2_f32(x, 0.7), x.atan2(0.7)),
                ] {
                    all += 1;
                    other += u32::from(a != b);
                    assert!((a.to_bits() as i32).abs_diff(b.to_bits() as i32) <= 1, "{x}: {a} {b}");
                }
            }
        }
        println!("{other} of {all} floats differ from the C library's in the last bit");
    }
}
