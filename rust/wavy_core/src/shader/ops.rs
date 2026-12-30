//! Types, instructions and the one-lane arithmetic constant folding uses:
//! shader_cpu.cpp's `Type`, `Op`, `Ins` and `foldLane`, term for term.

use super::{fail, R};

/// The C library's functions MSVC calls for the C++'s `std::sin(float)` and
/// the like -- called by name here too, so both land on the same code, bit
/// for bit. (Rust's own asinh, acosh and atanh are not the library's.)
pub mod crt {
    extern "C" {
        pub fn sinf(x: f32) -> f32;
        pub fn cosf(x: f32) -> f32;
        pub fn tanf(x: f32) -> f32;
        pub fn asinf(x: f32) -> f32;
        pub fn acosf(x: f32) -> f32;
        pub fn atanf(x: f32) -> f32;
        pub fn atan2f(y: f32, x: f32) -> f32;
        pub fn sinhf(x: f32) -> f32;
        pub fn coshf(x: f32) -> f32;
        pub fn tanhf(x: f32) -> f32;
        pub fn asinhf(x: f32) -> f32;
        pub fn acoshf(x: f32) -> f32;
        pub fn atanhf(x: f32) -> f32;
        pub fn expf(x: f32) -> f32;
        pub fn logf(x: f32) -> f32;
        pub fn exp2f(x: f32) -> f32;
        pub fn log2f(x: f32) -> f32;
        pub fn powf(x: f32, y: f32) -> f32;
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
#[repr(u8)]
pub enum K {
    #[default]
    Void,
    Bool,
    Int,
    UInt,
    Float,
    Sampler,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Type {
    pub k: K,
    /// A vector has rows 2..4; a matrix cols 2..4 of `rows` each.
    pub rows: i32,
    pub cols: i32,
    /// 0: not an array.
    pub array: i32,
}

impl Default for Type {
    fn default() -> Self {
        Type { k: K::Void, rows: 1, cols: 1, array: 0 }
    }
}

impl Type {
    pub fn element(&self) -> i32 {
        self.rows * self.cols
    }
    pub fn cells(&self) -> i32 {
        if self.k == K::Void {
            0
        } else {
            self.element() * self.array.max(1)
        }
    }
    pub fn scalar(&self) -> bool {
        self.rows == 1 && self.cols == 1 && self.array == 0 && self.k != K::Void && self.k != K::Sampler
    }
    pub fn vector(&self) -> bool {
        self.rows > 1 && self.cols == 1 && self.array == 0
    }
    pub fn matrix(&self) -> bool {
        self.cols > 1 && self.array == 0
    }
    pub fn numeric(&self) -> bool {
        matches!(self.k, K::Int | K::UInt | K::Float)
    }
    pub fn integer(&self) -> bool {
        matches!(self.k, K::Int | K::UInt)
    }
    pub fn element_type(&self) -> Type {
        Type { array: 0, ..*self }
    }
    pub fn with_kind(&self, k: K) -> Type {
        Type { k, ..*self }
    }
    pub fn column(&self) -> Type {
        Type { cols: 1, array: 0, ..*self }
    }
    pub fn scalar_type(&self) -> Type {
        Type { k: self.k, rows: 1, cols: 1, array: 0 }
    }
    pub fn name(&self) -> String {
        if self.k == K::Void {
            return "void".to_string();
        }
        if self.k == K::Sampler {
            return "sampler2D".to_string();
        }
        let mut base = if self.cols > 1 {
            format!("mat{}", self.cols)
        } else if self.rows == 1 {
            match self.k {
                K::Bool => "bool",
                K::Int => "int",
                K::UInt => "uint",
                _ => "float",
            }
            .to_string()
        } else {
            let stem = match self.k {
                K::Bool => "bvec",
                K::Int => "ivec",
                K::UInt => "uvec",
                _ => "vec",
            };
            format!("{}{}", stem, self.rows)
        };
        if self.array != 0 {
            base += &format!("[{}]", self.array);
        }
        base
    }
}

pub fn scalar_of(k: K) -> Type {
    Type { k, rows: 1, cols: 1, array: 0 }
}
pub fn vector_of(k: K, n: i32) -> Type {
    Type { k, rows: n, cols: 1, array: 0 }
}
pub const K_FLOAT: Type = Type { k: K::Float, rows: 1, cols: 1, array: 0 };
pub const K_INT: Type = Type { k: K::Int, rows: 1, cols: 1, array: 0 };
pub const K_UINT: Type = Type { k: K::UInt, rows: 1, cols: 1, array: 0 };
pub const K_BOOL: Type = Type { k: K::Bool, rows: 1, cols: 1, array: 0 };
pub const K_VOID: Type = Type { k: K::Void, rows: 1, cols: 1, array: 0 };

pub fn type_from_name(n: &str, line: i32) -> R<Type> {
    match n {
        "void" => return Ok(K_VOID),
        "bool" => return Ok(K_BOOL),
        "int" => return Ok(K_INT),
        "uint" => return Ok(K_UINT),
        "float" => return Ok(K_FLOAT),
        "sampler2D" => return Ok(Type { k: K::Sampler, rows: 1, cols: 1, array: 0 }),
        _ => {}
    }
    let tail = |at: usize| i32::from(n.as_bytes().get(at).copied().unwrap_or(0)) - i32::from(b'0');
    if n.starts_with("vec") {
        return Ok(vector_of(K::Float, tail(3)));
    }
    if n.starts_with("ivec") {
        return Ok(vector_of(K::Int, tail(4)));
    }
    if n.starts_with("uvec") {
        return Ok(vector_of(K::UInt, tail(4)));
    }
    if n.starts_with("bvec") {
        return Ok(vector_of(K::Bool, tail(4)));
    }
    if n.starts_with("mat") {
        return Ok(Type { k: K::Float, rows: tail(3), cols: tail(3), array: 0 });
    }
    fail(line, format!("unknown type {n}"))
}

#[inline]
pub fn fbits(f: f32) -> u32 {
    f.to_bits()
}
#[inline]
pub fn bitsf(u: u32) -> f32 {
    f32::from_bits(u)
}

#[allow(clippy::upper_case_acronyms)]
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
#[repr(u16)]
pub enum Op {
    #[default]
    MOV,
    STORE,
    SEL,
    FADD,
    FSUB,
    FMUL,
    FDIV,
    FNEG,
    FMIN,
    FMAX,
    FABS,
    FSIGN,
    FFLOOR,
    FCEIL,
    FFRACT,
    FTRUNC,
    FROUND,
    FROUNDEVEN,
    FSQRT,
    FINVSQRT,
    FSIN,
    FCOS,
    FTAN,
    FASIN,
    FACOS,
    FATAN,
    FATAN2,
    FSINH,
    FCOSH,
    FTANH,
    FASINH,
    FACOSH,
    FATANH,
    FEXP,
    FLOG,
    FEXP2,
    FLOG2,
    FPOW,
    FMOD,
    FSTEP,
    FMIX,
    FCLAMP,
    FSMOOTH,
    FISNAN,
    FISINF,
    FLT,
    FLE,
    FGT,
    FGE,
    FEQ,
    FNE,
    IADD,
    ISUB,
    IMUL,
    IDIV,
    IMOD,
    INEG,
    IABS,
    ISIGN,
    IMIN,
    IMAX,
    ICLAMP,
    UDIV,
    UMOD,
    UMIN,
    UMAX,
    UCLAMP,
    IAND,
    IOR,
    IXOR,
    INOT,
    ISHL,
    ISHR,
    USHR,
    ILT,
    ILE,
    IGT,
    IGE,
    IEQ,
    INE,
    ULT,
    ULE,
    UGT,
    UGE,
    BNOT,
    I2F,
    U2F,
    F2I,
    F2U,
    F2B,
    I2B,
    GATHER,
    SCATTER,
    UVALUE,
    UGATHER,
    HOST,
    TEXEL,
    TEXTURE,
}

// What HOST reads.
pub const H_SECONDS: i32 = 0;
pub const H_FRAME: i32 = 1;
pub const H_SCALE: i32 = 2;
pub const H_BOX0: i32 = 3;
pub const H_BOX1: i32 = 4;
pub const H_BOX2: i32 = 5;
pub const H_BOX3: i32 = 6;
pub const H_DEPTH: i32 = 7;
pub const H_PASS: i32 = 8;
pub const H_PASSES: i32 = 9;
pub const H_SOURCE_W: i32 = 10;
pub const H_SOURCE_H: i32 = 11;
pub const H_ORIGINAL_W: i32 = 12;
pub const H_ORIGINAL_H: i32 = 13;
pub const H_COUNT: usize = 14;

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub struct Ins {
    pub op: Op,
    pub d: i32,
    pub a: i32,
    pub b: i32,
    pub c: i32,
    pub e: i32,
}

// ---- the arithmetic, one lane at a time; shared by the machine and by constant folding ----
//
// Which NaN comes out where two meet in an addition or a product -- its sign
// and payload -- is the compiler's to choose, here as in the C++ (where MSVC's
// register allocator chose it group of lanes by group of lanes). Every other
// bit is the C++'s.

/// `std::min(a, b)`: (b < a) ? b : a.
#[inline]
pub fn min_f(a: f32, b: f32) -> f32 {
    if b < a {
        b
    } else {
        a
    }
}
/// `std::max(a, b)`: (a < b) ? b : a.
#[inline]
pub fn max_f(a: f32, b: f32) -> f32 {
    if a < b {
        b
    } else {
        a
    }
}
#[inline]
pub fn glsl_mod(x: f32, y: f32) -> f32 {
    x - y * (x / y).floor()
}
#[inline]
pub fn glsl_sign(x: f32) -> f32 {
    if x > 0.0 {
        1.0
    } else if x < 0.0 {
        -1.0
    } else {
        0.0
    }
}
#[inline]
pub fn glsl_fract(x: f32) -> f32 {
    x - x.floor()
}
#[inline]
pub fn glsl_inv_sqrt(x: f32) -> f32 {
    1.0 / x.sqrt()
}
#[inline]
pub fn glsl_mix(a: f32, b: f32, t: f32) -> f32 {
    a * (1.0 - t) + b * t
}
#[inline]
pub fn glsl_clamp(x: f32, lo: f32, hi: f32) -> f32 {
    min_f(max_f(x, lo), hi)
}
#[inline]
pub fn glsl_smooth(e0: f32, e1: f32, x: f32) -> f32 {
    let t = glsl_clamp((x - e0) / (e1 - e0), 0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}
#[inline]
pub fn glsl_step(edge: f32, x: f32) -> f32 {
    if x < edge {
        0.0
    } else {
        1.0
    }
}
/// The card turns a float into a whole number by cutting towards zero,
/// holding it to the range and making NaN 0.
#[inline]
pub fn float_to_int(f: f32) -> i32 {
    if f.is_nan() {
        return 0;
    }
    if f >= 2_147_483_647.0 {
        return i32::MAX;
    }
    if f <= -2_147_483_648.0 {
        return i32::MIN;
    }
    f as i32
}
#[inline]
pub fn float_to_uint(f: f32) -> u32 {
    if f.is_nan() || f <= 0.0 {
        return 0;
    }
    if f >= 4_294_967_295.0 {
        return u32::MAX;
    }
    f as u32
}
#[inline]
pub fn idiv(a: i32, b: i32) -> i32 {
    if b == 0 {
        return if a < 0 { i32::MIN } else { i32::MAX };
    }
    if a == i32::MIN && b == -1 {
        return a;
    }
    a / b
}
#[inline]
pub fn imod(a: i32, b: i32) -> i32 {
    if b == 0 {
        return a;
    }
    if a == i32::MIN && b == -1 {
        return 0;
    }
    a % b
}
#[inline]
pub fn udiv(a: u32, b: u32) -> u32 {
    if b == 0 {
        u32::MAX
    } else {
        a / b
    }
}
#[inline]
pub fn umod(a: u32, b: u32) -> u32 {
    if b == 0 {
        a
    } else {
        a % b
    }
}
#[inline]
pub fn ishl(a: i32, b: i32) -> i32 {
    let s = b as u32;
    if s >= 32 {
        0
    } else {
        ((a as u32) << s) as i32
    }
}
#[inline]
pub fn ishr(a: i32, b: i32) -> i32 {
    let s = b as u32;
    if s >= 32 {
        if a < 0 {
            -1
        } else {
            0
        }
    } else {
        a >> s
    }
}
#[inline]
pub fn ushr(a: u32, b: u32) -> u32 {
    if b >= 32 {
        0
    } else {
        a >> b
    }
}

/// One lane of an instruction on 32-bit cells: what constant folding uses.
pub fn fold_lane(op: Op, a: u32, b: u32, c: u32) -> u32 {
    let (fa, fb, fc) = (bitsf(a), bitsf(b), bitsf(c));
    let (ia, ib, ic) = (a as i32, b as i32, c as i32);
    let f = fbits;
    let i = |v: i32| v as u32;
    let t = |v: bool| u32::from(v);
    // SAFETY: the C library's functions, called with numbers.
    unsafe {
        match op {
            Op::MOV => a,
            Op::SEL => {
                if a != 0 {
                    b
                } else {
                    c
                }
            }
            Op::FADD => f(fa + fb),
            Op::FSUB => f(fa - fb),
            Op::FMUL => f(fa * fb),
            Op::FDIV => f(fa / fb),
            Op::FNEG => f(-fa),
            Op::FMIN => f(min_f(fa, fb)),
            Op::FMAX => f(max_f(fa, fb)),
            Op::FABS => f(fa.abs()),
            Op::FSIGN => f(glsl_sign(fa)),
            Op::FFLOOR => f(fa.floor()),
            Op::FCEIL => f(fa.ceil()),
            Op::FFRACT => f(glsl_fract(fa)),
            Op::FTRUNC => f(fa.trunc()),
            Op::FROUND => f(fa.round()),
            Op::FROUNDEVEN => f(fa.round_ties_even()),
            Op::FSQRT => f(fa.sqrt()),
            Op::FINVSQRT => f(glsl_inv_sqrt(fa)),
            Op::FSIN => f(crt::sinf(fa)),
            Op::FCOS => f(crt::cosf(fa)),
            Op::FTAN => f(crt::tanf(fa)),
            Op::FASIN => f(crt::asinf(fa)),
            Op::FACOS => f(crt::acosf(fa)),
            Op::FATAN => f(crt::atanf(fa)),
            Op::FATAN2 => f(crt::atan2f(fa, fb)),
            Op::FSINH => f(crt::sinhf(fa)),
            Op::FCOSH => f(crt::coshf(fa)),
            Op::FTANH => f(crt::tanhf(fa)),
            Op::FASINH => f(crt::asinhf(fa)),
            Op::FACOSH => f(crt::acoshf(fa)),
            Op::FATANH => f(crt::atanhf(fa)),
            Op::FEXP => f(crt::expf(fa)),
            Op::FLOG => f(crt::logf(fa)),
            Op::FEXP2 => f(crt::exp2f(fa)),
            Op::FLOG2 => f(crt::log2f(fa)),
            Op::FPOW => f(crt::powf(fa, fb)),
            Op::FMOD => f(glsl_mod(fa, fb)),
            Op::FSTEP => f(glsl_step(fa, fb)),
            Op::FMIX => f(glsl_mix(fa, fb, fc)),
            Op::FCLAMP => f(glsl_clamp(fa, fb, fc)),
            Op::FSMOOTH => f(glsl_smooth(fa, fb, fc)),
            Op::FISNAN => t(fa.is_nan()),
            Op::FISINF => t(fa.is_infinite()),
            Op::FLT => t(fa < fb),
            Op::FLE => t(fa <= fb),
            Op::FGT => t(fa > fb),
            Op::FGE => t(fa >= fb),
            Op::FEQ => t(fa == fb),
            Op::FNE => t(fa != fb),
            Op::IADD => a.wrapping_add(b),
            Op::ISUB => a.wrapping_sub(b),
            Op::IMUL => a.wrapping_mul(b),
            Op::IDIV => i(idiv(ia, ib)),
            Op::IMOD => i(imod(ia, ib)),
            Op::INEG => 0u32.wrapping_sub(a),
            Op::IABS => {
                if ia < 0 {
                    0u32.wrapping_sub(a)
                } else {
                    a
                }
            }
            Op::ISIGN => i(ia.signum()),
            Op::IMIN => i(if ib < ia { ib } else { ia }),
            Op::IMAX => i(if ia < ib { ib } else { ia }),
            Op::ICLAMP => {
                let m = if ia < ib { ib } else { ia };
                i(if ic < m { ic } else { m })
            }
            Op::UDIV => udiv(a, b),
            Op::UMOD => umod(a, b),
            Op::UMIN => a.min(b),
            Op::UMAX => a.max(b),
            Op::UCLAMP => a.max(b).min(c),
            Op::IAND => a & b,
            Op::IOR => a | b,
            Op::IXOR => a ^ b,
            Op::INOT => !a,
            Op::ISHL => i(ishl(ia, ib)),
            Op::ISHR => i(ishr(ia, ib)),
            Op::USHR => ushr(a, b),
            Op::ILT => t(ia < ib),
            Op::ILE => t(ia <= ib),
            Op::IGT => t(ia > ib),
            Op::IGE => t(ia >= ib),
            Op::IEQ => t(a == b),
            Op::INE => t(a != b),
            Op::ULT => t(a < b),
            Op::ULE => t(a <= b),
            Op::UGT => t(a > b),
            Op::UGE => t(a >= b),
            Op::BNOT => t(a == 0),
            Op::I2F => f(ia as f32),
            Op::U2F => f(a as f32),
            Op::F2I => i(float_to_int(fa)),
            Op::F2U => float_to_uint(fa),
            Op::F2B => t(fa != 0.0),
            Op::I2B => t(a != 0),
            _ => {
                let _ = (fc, ic);
                0
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn whole_numbers_as_the_card_makes_them() {
        assert_eq!(float_to_int(f32::NAN), 0);
        assert_eq!(float_to_int(3e9), i32::MAX);
        assert_eq!(float_to_int(-3e9), i32::MIN);
        assert_eq!(float_to_int(-2.7), -2);
        assert_eq!(float_to_uint(-1.0), 0);
        assert_eq!(float_to_uint(5e9), u32::MAX);
        assert_eq!(idiv(i32::MIN, -1), i32::MIN);
        assert_eq!(idiv(-5, 0), i32::MIN);
        assert_eq!(imod(7, 0), 7);
        assert_eq!(ishl(1, 40), 0);
        assert_eq!(ishr(-8, 40), -1);
        assert_eq!(fold_lane(Op::FMIN, fbits(f32::NAN), fbits(1.0), 0), fbits(f32::NAN));
        assert_eq!(fold_lane(Op::FMIN, fbits(1.0), fbits(f32::NAN), 0), fbits(1.0));
    }
}
