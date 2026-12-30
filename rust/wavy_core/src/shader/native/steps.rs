//! A maker that writes no instructions, for where no program may (an iPad) and
//! for processors nobody writes them for here (a PC's without AVX2). What it
//! makes is a list of steps: each a function that is part of the program, and
//! gone through for up to 64 pixels before the next one, so that finding out
//! what comes next is paid for once and not for every four.
//!
//! All that `plan` and `middle` spare the processor is spared here too, and
//! what a group of values has in common for more: pixels beside each other
//! that would be worked out of the same numbers are worked out as one. Of 64
//! pixels in two cells of a noise two are hashed, not 16 times four. And what
//! came out is remembered until the next row, which lies in the same cells
//! more often than not: then nothing is hashed at all.

use super::super::machine::{sse, Picture};
use super::super::B;
use super::four::{any, bits, f, greater, lesser, not, of_all, of_floats, own, Four};
use super::maker::{Beside, Code, Given, Has, Maker, Pace, Paces, Place};
use super::plan::{self, Item, Plan};
use super::values::{Def, Function, Piece, LIBRARY, NONE, P, V};
use std::collections::{HashMap, HashSet};
use std::ffi::c_void;
use std::mem::MaybeUninit;
use wavy_lanes::*;

/// So many times four pixels go through a step at once.
const LOT: usize = B / 4;

/// Where numbers lie: from which beginning (`Frame::base`), and how many times
/// four on from there.
const SHIFT: u32 = 20;
/// 64 pixels' numbers each, one lot's after another's.
const CELLS: u32 = 0;
/// What a piece has of its own: numbers that are the same for every pixel.
const OWN: u32 = 1;
const POOL: u32 = 2;
const HOMES: u32 = 3;
const MASK: u32 = 4;
/// From here on the rows a piece goes along.
const ROWS: u32 = 5;

type Run = unsafe fn(&Step, &mut Frame, usize) -> usize;

/// One step: what it does, where the answer goes and what it is made of. What
/// comes back from it is how many times four pixels the next is for, and
/// (times 256) how many are to be passed over before that.
struct Step {
    run: Run,
    to: u32,
    from: [u32; 3],
    imm: u32,
    /// Where in `Laid::more` it finds what else it reads and writes.
    more: u32,
}

/// What steps are given while they are gone through.
struct Frame {
    base: *const *mut Four,
    more: *const u32,
    beside: *const Beside,
    /// How many times four pixels there are, where only those that differ are
    /// being worked out; and how many those are, and the first pixel of each.
    /// (0: all of them, each for itself.)
    whole: usize,
    runs: usize,
    starts: *mut u8,
    /// Which of those each pixel is of, as `pour` asks for it: an ARM's.
    #[cfg_attr(not(target_arch = "aarch64"), allow(dead_code))]
    from: *mut Four,
    /// What is remembered of these 64 pixels from the row before: for each of
    /// so many groups so much, and which is the next.
    memory: *mut Four,
    most: usize,
    each: usize,
    next: usize,
    turn: u64,
    /// The group's, from its numbers on, and what is to be done with it.
    group: *mut Four,
    known: Known,
}
/// What there is of what a group makes.
#[derive(Clone, Copy, PartialEq)]
enum Known {
    /// Not to be remembered.
    Nothing,
    /// To be, once it is worked out.
    Now,
    /// It is what it was.
    Before,
}
impl Frame {
    #[inline(always)]
    unsafe fn at(&self, place: u32) -> *mut Four {
        (*self.base.add((place >> SHIFT) as usize)).add((place & ((1 << SHIFT) - 1)) as usize)
    }
    /// What else a step reads, and what it writes: how many, and where they are named.
    #[inline(always)]
    unsafe fn more(&self, s: &Step) -> (usize, usize, *const u32) {
        let more = self.more.add(s.more as usize);
        (*more as usize, *more.add(1) as usize, more.add(2))
    }
}

#[inline(always)]
unsafe fn get(p: *const Four) -> Four {
    _mm_loadu_si128(p)
}
#[inline(always)]
unsafe fn put(p: *mut Four, v: Four) {
    _mm_storeu_si128(p, v);
}

// ---- steps ----

trait One {
    unsafe fn of(a: Four, imm: u32) -> Four;
}
trait Two {
    unsafe fn of(a: Four, b: Four) -> Four;
}
trait Three {
    unsafe fn of(a: Four, b: Four, c: Four) -> Four;
}

/// `A`: how many times four numbers further on the next is. 0: the same for all.
unsafe fn one<O: One, const A: usize>(s: &Step, f: &mut Frame, n: usize) -> usize {
    let (to, a, imm) = (f.at(s.to), f.at(s.from[0]), s.imm);
    for k in 0..n {
        put(to.add(k), O::of(get(a.add(k * A)), imm));
    }
    n
}
unsafe fn two<O: Two, const A: usize, const C: usize>(s: &Step, f: &mut Frame, n: usize) -> usize {
    let (to, a, b) = (f.at(s.to), f.at(s.from[0]), f.at(s.from[1]));
    let (a0, b0) = (get(a), get(b));
    for k in 0..n {
        let x = if A == 0 { a0 } else { get(a.add(k * A)) };
        let y = if C == 0 { b0 } else { get(b.add(k * C)) };
        put(to.add(k), O::of(x, y));
    }
    n
}
unsafe fn three<O: Three, const A: usize, const C: usize, const D: usize>(s: &Step, f: &mut Frame, n: usize) -> usize {
    let (to, a, b, c) = (f.at(s.to), f.at(s.from[0]), f.at(s.from[1]), f.at(s.from[2]));
    let (a0, b0, c0) = (get(a), get(b), get(c));
    for k in 0..n {
        let x = if A == 0 { a0 } else { get(a.add(k * A)) };
        let y = if C == 0 { b0 } else { get(b.add(k * C)) };
        let z = if D == 0 { c0 } else { get(c.add(k * D)) };
        put(to.add(k), O::of(x, y, z));
    }
    n
}

macro_rules! ones {
    ($($name:ident($a:ident, $imm:ident) $e:expr;)*) => {$(
        struct $name;
        impl One for $name {
            #[inline(always)]
            unsafe fn of($a: Four, $imm: u32) -> Four { $e }
        }
    )*};
}
macro_rules! twos {
    ($($name:ident($a:ident, $b:ident) $e:expr;)*) => {$(
        struct $name;
        impl Two for $name {
            #[inline(always)]
            unsafe fn of($a: Four, $b: Four) -> Four { $e }
        }
    )*};
}
macro_rules! threes {
    ($($name:ident($a:ident, $b:ident, $c:ident) $e:expr;)*) => {$(
        struct $name;
        impl Three for $name {
            #[inline(always)]
            unsafe fn of($a: Four, $b: Four, $c: Four) -> Four { $e }
        }
    )*};
}

/// Each of four by itself.
#[inline(always)]
unsafe fn each(a: Four, b: Four, go: impl Fn(u32, u32) -> u32) -> Four {
    let (mut x, mut y) = ([0u32; 4], [0u32; 4]);
    put(x.as_mut_ptr().cast(), a);
    put(y.as_mut_ptr().cast(), b);
    for (x, y) in x.iter_mut().zip(y) {
        *x = go(*x, y);
    }
    get(x.as_ptr().cast())
}

ones! {
    Is(a, _i) a;
    Root(a, _i) bits(_mm_sqrt_ps(f(a)));
    Size(a, _i) _mm_andnot_si128(of_all(0x8000_0000), a);
    Turned(a, _i) _mm_xor_si128(a, of_all(0x8000_0000));
    Floor(a, _i) own::floor(a);
    Ceil(a, _i) own::ceil(a);
    Trunc(a, _i) own::trunc(a);
    Round(a, _i) own::round(a);
    RoundEven(a, _i) own::round_even(a);
    Abs(a, _i) own::abs(a);
    Not(a, _i) not(a);
    IntToFloat(a, _i) bits(_mm_cvtepi32_ps(a));
    UintToFloat(a, _i) own::from_uint(a);
    FloatToInt(a, _i) own::to_int(a);
    FloatToUint(a, _i) own::to_uint(a);
    Cut(a, _i) own::cut(a);
    Bool(a, _i) _mm_srli_epi32::<31>(a);
    Left(a, by) own::left(a, by);
    Right(a, by) own::right(a, by);
    RightSigned(a, by) own::right_signed(a, by);
    Part(a, _i) bits(_mm_sub_ps(f(a), f(own::floor(a))));
    Sign(a, _i) {
        let (up, down) = (_mm_cmpgt_ps(f(a), _mm_setzero_ps()), _mm_cmplt_ps(f(a), _mm_setzero_ps()));
        bits(_mm_or_ps(_mm_and_ps(up, of_floats(1.0)), _mm_and_ps(down, of_floats(-1.0))))
    };
    Through(a, _i) bits(_mm_div_ps(of_floats(1.0), _mm_sqrt_ps(f(a))));
    Exp(a, _i) bits(sse::exp(f(a)));
    Log(a, _i) bits(sse::log(f(a)));
    Sin(a, _i) bits(sse::sin(f(a)));
    Cos(a, _i) bits(sse::cos(f(a)));
    Atan(a, _i) bits(sse::atan(f(a)));
    Asin(a, _i) bits(sse::asin(f(a)));
    Library(a, which) match LIBRARY[which as usize] {
        Function::One(of) => each(a, a, |x, _| of(f32::from_bits(x)).to_bits()),
        Function::Two(_) => a,
    };
}
twos! {
    FAdd(a, b) bits(_mm_add_ps(f(a), f(b)));
    FSub(a, b) bits(_mm_sub_ps(f(a), f(b)));
    FMul(a, b) bits(_mm_mul_ps(f(a), f(b)));
    FDiv(a, b) bits(_mm_div_ps(f(a), f(b)));
    FMin(a, b) lesser(a, b);
    FMax(a, b) greater(a, b);
    FEq(a, b) bits(_mm_cmpeq_ps(f(a), f(b)));
    FGe(a, b) bits(_mm_cmpge_ps(f(a), f(b)));
    FGt(a, b) bits(_mm_cmpgt_ps(f(a), f(b)));
    IEq(a, b) _mm_cmpeq_epi32(a, b);
    IGe(a, b) own::ige(a, b);
    IGt(a, b) _mm_cmpgt_epi32(a, b);
    UGe(a, b) own::uge(a, b);
    UGt(a, b) own::ugt(a, b);
    Add(a, b) _mm_add_epi32(a, b);
    Sub(a, b) _mm_sub_epi32(a, b);
    Mul(a, b) own::mul(a, b);
    SMin(a, b) own::imin(a, b);
    SMax(a, b) own::imax(a, b);
    UMin(a, b) own::umin(a, b);
    UMax(a, b) own::umax(a, b);
    And(a, b) _mm_and_si128(a, b);
    AndNot(a, b) _mm_andnot_si128(b, a);
    Or(a, b) _mm_or_si128(a, b);
    Xor(a, b) _mm_xor_si128(a, b);
    LeftBy(a, b) own::left_by(a, b);
    RightBy(a, b) own::right_by(a, b);
    RightSignedBy(a, b) own::right_signed_by(a, b);
    DivS(a, b) each(a, b, |x, y| if y == 0 { 0 } else { (x as i32).wrapping_div(y as i32) as u32 });
    DivU(a, b) each(a, b, |x, y| if y == 0 { 0 } else { x / y });
    Edge(a, b) bits(_mm_andnot_ps(_mm_cmplt_ps(f(b), f(a)), of_floats(1.0)));
    Rest(a, b) bits(_mm_sub_ps(f(a), _mm_mul_ps(f(b), f(own::floor(bits(_mm_div_ps(f(a), f(b))))))));
    Pow(a, b) bits(sse::pow(f(a), f(b)));
    Atan2(a, b) bits(sse::atan2(f(a), f(b)));
}
threes! {
    Select(m, a, b) own::pick(m, a, b);
    Mix(a, b, t) bits(_mm_add_ps(_mm_mul_ps(f(a), _mm_sub_ps(of_floats(1.0), f(t))), _mm_mul_ps(f(b), f(t))));
    Clamp(x, low, high) lesser(high, greater(low, x));
    Smooth(a, b, x) {
        let t = bits(_mm_div_ps(_mm_sub_ps(f(x), f(a)), _mm_sub_ps(f(b), f(a))));
        let t = f(lesser(of_all(0x3F80_0000), greater(of_all(0), t)));
        bits(_mm_mul_ps(_mm_mul_ps(t, t), _mm_sub_ps(of_floats(3.0), _mm_mul_ps(of_floats(2.0), t))))
    };
}

/// To every fourth place: pixels, one of each four at a time.
unsafe fn strew<const A: usize>(s: &Step, f: &mut Frame, n: usize) -> usize {
    let (to, a) = (f.at(s.to), f.at(s.from[0]));
    for k in 0..n {
        put(to.add(k * 4), get(a.add(k * A)));
    }
    n
}
/// Pixels as they lie in a row, turned into channels.
unsafe fn split(s: &Step, f: &mut Frame, n: usize) -> usize {
    let (_, _, to) = f.more(s);
    let (a, to) = (f.at(s.from[0]).cast_const(), [0, 1, 2, 3].map(|c| f.at(*to.add(c))));
    for k in 0..n {
        let mut q = [0, 1, 2, 3].map(|c| self::f(get(a.add(k * 4 + c))));
        let [x, y, z, w] = &mut q;
        _MM_TRANSPOSE4_PS(x, y, z, w);
        for (to, q) in to.into_iter().zip(q) {
            put(to.add(k), bits(q));
        }
    }
    n
}
/// Four of each channel into four pixels, or the other way round.
unsafe fn turn(s: &Step, f: &mut Frame, n: usize) -> usize {
    let (_, _, all) = f.more(s);
    let (a, to) = ([0, 1, 2, 3].map(|c| f.at(*all.add(c)).cast_const()), [4, 5, 6, 7].map(|c| f.at(*all.add(c))));
    for k in 0..n {
        let mut q = a.map(|a| self::f(get(a.add(k))));
        let [x, y, z, w] = &mut q;
        _MM_TRANSPOSE4_PS(x, y, z, w);
        for (to, q) in to.into_iter().zip(q) {
            put(to.add(k), bits(q));
        }
    }
    n
}
/// Four of each channel into the pixels of a row. (`imm`: which of the four
/// are not the same for all, a bit each.)
unsafe fn weave(s: &Step, f: &mut Frame, n: usize) -> usize {
    let (_, _, all) = f.more(s);
    let (to, a) = (f.at(s.to), [0, 1, 2, 3].map(|c| f.at(*all.add(c)).cast_const()));
    let by = [0, 1, 2, 3].map(|c| (s.imm >> c & 1) as usize);
    for k in 0..n {
        let mut q = [0, 1, 2, 3].map(|c| self::f(get(a[c].add(k * by[c]))));
        let [x, y, z, w] = &mut q;
        _MM_TRANSPOSE4_PS(x, y, z, w);
        for (c, q) in q.into_iter().enumerate() {
            put(to.add(k * 4 + c), bits(q));
        }
    }
    n
}

/// A picture as steps read it.
struct Seen {
    pixels: *const f32,
    stride: isize,
    left: Four,
    top: Four,
    wide: Four,
    high: Four,
}
impl Seen {
    #[inline(always)]
    unsafe fn of(p: &Picture) -> Seen {
        Seen { pixels: p.pixels, stride: p.stride, left: of_all(p.origin_x as u32), top: of_all(p.origin_y as u32), wide: of_all(p.width as u32), high: of_all(p.height as u32) }
    }
    /// The pixels at four places; nothing beyond the picture.
    #[inline(always)]
    unsafe fn at(&self, x: Four, y: Four) -> [__m128; 4] {
        let (x, y) = (_mm_sub_epi32(x, self.left), _mm_sub_epi32(y, self.top));
        let outside = _mm_or_si128(own::uge(x, self.wide), own::uge(y, self.high));
        let (mut xs, mut ys) = ([0i32; 4], [0i32; 4]);
        put(xs.as_mut_ptr().cast(), x);
        put(ys.as_mut_ptr().cast(), y);
        let pixel = |l: usize| _mm_loadu_ps(self.pixels.offset(self.stride * ys[l] as isize + xs[l] as isize * 4));
        if is_nought(f(outside)) {
            return [pixel(0), pixel(1), pixel(2), pixel(3)];
        }
        let mut out = [0u32; 4];
        put(out.as_mut_ptr().cast(), outside);
        [0, 1, 2, 3].map(|l| if out[l] == 0 { pixel(l) } else { _mm_setzero_ps() })
    }
}
/// (`imm`: picture * 4, and whether the place across and down is the same for
/// all in the two bits below.)
unsafe fn texel(s: &Step, f: &mut Frame, n: usize) -> usize {
    let (_, _, to) = f.more(s);
    let (x, y, to) = (f.at(s.from[0]).cast_const(), f.at(s.from[1]).cast_const(), [0, 1, 2, 3].map(|c| f.at(*to.add(c))));
    let (sx, sy) = ((s.imm & 1) as usize, (s.imm >> 1 & 1) as usize);
    let seen = Seen::of(&(*f.beside).lies[(s.imm >> 2) as usize]);
    for k in 0..n {
        let mut q = seen.at(get(x.add(k * sx)), get(y.add(k * sy)));
        let [a, b, c, d] = &mut q;
        _MM_TRANSPOSE4_PS(a, b, c, d);
        for (to, q) in to.into_iter().zip(q) {
            put(to.add(k), bits(q));
        }
    }
    n
}
/// Between the four nearest, held to the raster's edge.
unsafe fn texture(s: &Step, f: &mut Frame, n: usize) -> usize {
    let (_, _, to) = f.more(s);
    let (x, y, to) = (f.at(s.from[0]).cast_const(), f.at(s.from[1]).cast_const(), [0, 1, 2, 3].map(|c| f.at(*to.add(c))));
    let (sx, sy) = ((s.imm & 1) as usize, (s.imm >> 1 & 1) as usize);
    let p = &(*f.beside).lies[(s.imm >> 2) as usize];
    let seen = Seen::of(p);
    let sizes = [p.raster_width.max(1), p.raster_height.max(1)];
    let place = |at: Four, size: i32| {
        let v = _mm_sub_ps(_mm_mul_ps(self::f(at), of_floats(size as f32)), of_floats(0.5));
        let c = lesser(bits(of_floats(size as f32)), greater(bits(of_floats(-1.0)), bits(v)));
        let floor = own::floor(c);
        let part = _mm_sub_ps(self::f(c), self::f(floor));
        let first = own::cut(floor);
        let held = |at: Four| own::imin(own::imax(at, of_all(0)), of_all(size as u32 - 1));
        (held(first), held(_mm_add_epi32(first, of_all(1))), part, _mm_cmpeq_ps(v, v))
    };
    for k in 0..n {
        let (x0, x1, tx, fine) = place(get(x.add(k * sx)), sizes[0]);
        let (y0, y1, ty, also) = place(get(y.add(k * sy)), sizes[1]);
        let [a, b, c, d] = [seen.at(x0, y0), seen.at(x1, y0), seen.at(x0, y1), seen.at(x1, y1)];
        let mut parts = [[0f32; 4]; 4];
        for (to, v) in parts.iter_mut().zip([_mm_sub_ps(of_floats(1.0), tx), tx, _mm_sub_ps(of_floats(1.0), ty), ty]) {
            _mm_storeu_ps(to.as_mut_ptr(), v);
        }
        let mut q = [0, 1, 2, 3].map(|l| {
            let [rx, tx, ry, ty] = [0, 1, 2, 3].map(|p: usize| of_floats(parts[p][l]));
            let top = _mm_add_ps(_mm_mul_ps(a[l], rx), _mm_mul_ps(b[l], tx));
            let low = _mm_add_ps(_mm_mul_ps(c[l], rx), _mm_mul_ps(d[l], tx));
            _mm_add_ps(_mm_mul_ps(top, ry), _mm_mul_ps(low, ty))
        });
        {
            let [a, b, c, d] = &mut q;
            _MM_TRANSPOSE4_PS(a, b, c, d);
        }
        let fine = _mm_and_ps(fine, also);
        for (to, q) in to.into_iter().zip(q) {
            put(to.add(k), bits(_mm_and_ps(fine, q)));
        }
    }
    n
}
/// `values[]` at each place, which lies inside.
unsafe fn value(s: &Step, f: &mut Frame, n: usize) -> usize {
    let (to, a, values) = (f.at(s.to), f.at(s.from[0]), (*f.beside).values);
    for k in 0..n {
        put(to.add(k), each(get(a.add(k)), of_all(0), |at, _| (*values.add(at as usize)).to_bits()));
    }
    n
}

/// How often a group was what it was in the row before.
#[cfg(test)]
pub static AGAIN: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// More than so many of four pixels beside each other unlike, and each is
/// worked out for itself: `pack` and `spread` would take longer.
const MANY: usize = 3;

/// A group begins: which pixels would be worked out of other numbers than the
/// one before them, and only those numbers.
unsafe fn pack(s: &Step, f: &mut Frame, n: usize) -> usize {
    let (many, _, all) = f.more(s);
    let mut differs = [_mm_setzero_si128(); LOT];
    for k in 0..many {
        let a = f.at(*all.add(k)).cast_const();
        // (The first has none before it.)
        let first: [u32; 4] = a.cast::<[u32; 4]>().read_unaligned();
        let before = [first[0], first[0], first[1], first[2]];
        differs[0] = _mm_or_si128(differs[0], _mm_xor_si128(get(a), get(before.as_ptr().cast())));
        for (g, differs) in differs.iter_mut().enumerate().take(n).skip(1) {
            let (v, before) = (get(a.add(g)), get(a.cast::<u32>().add(g * 4 - 1).cast()));
            *differs = _mm_or_si128(*differs, _mm_xor_si128(v, before));
        }
    }
    let mut set = 1u64;
    for (k, four) in differs.chunks_exact(4).enumerate() {
        set |= u64::from(any([four[0], four[1], four[2], four[3]])) << (16 * k);
    }
    let runs = set.count_ones() as usize;
    f.whole = n;
    if runs > n * MANY {
        f.runs = 0;
        for k in 0..many {
            let (a, to) = (f.at(*all.add(k)).cast_const(), f.at(*all.add(many + k)));
            for g in 0..n {
                put(to.add(g), get(a.add(g)));
            }
        }
        return n;
    }
    f.runs = runs;
    for k in 0..runs {
        *f.starts.add(k) = set.trailing_zeros() as u8;
        set &= set - 1;
    }
    *f.starts.add(runs) = (n * 4) as u8;
    let fours = runs.div_ceil(4);
    for k in 0..many {
        let (a, to) = (f.at(*all.add(k)).cast::<u32>().cast_const(), f.at(*all.add(many + k)).cast::<u32>());
        for r in 0..runs {
            *to.add(r) = *a.add(*f.starts.add(r) as usize);
        }
        let last = *to.add(runs - 1);
        for r in runs..fours * 4 {
            *to.add(r) = last;
        }
    }
    fours
}
/// What of a group follows up to `recall` is passed over where it is made of what it
/// was made of in the row before.
///
/// (`imm`: how many steps that are. It reads what goes into them; after that: the
/// group's number, for how many times four pixels at most it is remembered, how many
/// numbers go into it that are the same for all pixels but not for all rows, and where
/// these are.)
unsafe fn again(s: &Step, f: &mut Frame, n: usize) -> usize {
    let mine = f.next;
    f.next += 1;
    f.known = Known::Nothing;
    let (held, _, all) = f.more(s);
    let more = all.add(held);
    let (number, most, rows) = (*more, *more.add(1) as usize, *more.add(2) as usize);
    if mine >= f.most || n > most {
        return n;
    }
    let more = more.add(3);
    let mut at = f.memory.add(mine * f.each);
    let mut other = _mm_setzero_si128();
    let mut hold = |now: Four| {
        other = _mm_or_si128(other, _mm_xor_si128(now, get(at)));
        put(at, now);
        at = at.add(1);
    };
    hold(get([f.turn as u32, (f.turn >> 32) as u32, number, n as u32].as_ptr().cast()));
    for k in (0..rows).step_by(4) {
        let now: [u32; 4] = std::array::from_fn(|l| if k + l < rows { *f.at(*more.add(k + l)).cast::<u32>() } else { 0 });
        hold(get(now.as_ptr().cast()));
    }
    for k in 0..held {
        let a = f.at(*all.add(k)).cast_const();
        for g in 0..n {
            hold(get(a.add(g)));
        }
    }
    f.group = at;
    if is_nought(self::f(other)) {
        f.known = Known::Before;
        #[cfg(test)]
        AGAIN.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        return n | (s.imm as usize) << 8;
    }
    f.known = Known::Now;
    n
}
/// What that part of a group came to: put by for the next row, or what it
/// was in the one before.
unsafe fn recall(s: &Step, f: &mut Frame, n: usize) -> usize {
    if f.known == Known::Nothing {
        return n;
    }
    let (many, _, all) = f.more(s);
    for k in 0..many {
        let (now, kept) = (f.at(*all.add(k)), f.group.add(k * n));
        let (from, to) = if f.known == Known::Before { (kept, now) } else { (now, kept) };
        for g in 0..n {
            put(to.add(g), get(from.add(g)));
        }
    }
    n
}
/// A group ends: what came out, to every pixel it is for.
unsafe fn spread(s: &Step, f: &mut Frame, _: usize) -> usize {
    let (many, _, all) = f.more(s);
    let n = f.whole;
    if f.runs == 0 {
        for k in 0..many {
            let (a, to) = (f.at(*all.add(k)).cast_const(), f.at(*all.add(many + k)));
            for g in 0..n {
                put(to.add(g), get(a.add(g)));
            }
        }
        return n;
    }
    #[cfg(target_arch = "aarch64")]
    if f.runs <= 16 {
        let fours = f.runs.div_ceil(4);
        pours(f, n);
        for k in 0..many {
            pour(f.at(*all.add(k)), f.at(*all.add(many + k)), f.from, n, fours);
        }
        return n;
    }
    let end = n * 4;
    for k in 0..many {
        let (a, to) = (f.at(*all.add(k)).cast::<u32>(), f.at(*all.add(many + k)).cast::<u32>());
        for r in 0..f.runs {
            let v = of_all(*a.add(r));
            let (mut at, to_here) = (*f.starts.add(r) as usize, *f.starts.add(r + 1) as usize);
            // (What goes past the next one's beginning is written over by it.)
            while at < to_here && at + 4 <= end {
                put(to.add(at).cast(), v);
                at += 4;
            }
            while at < to_here {
                *to.add(at) = *a.add(r);
                at += 1;
            }
        }
    }
    n
}
/// Which of up to 16 numbers each pixel has, as the bytes to look up.
#[cfg(target_arch = "aarch64")]
unsafe fn pours(f: &mut Frame, n: usize) {
    use core::arch::aarch64::*;
    let mut of = [0u8; B + 16];
    for r in 0..f.runs {
        let v = vdupq_n_u8(r as u8 * 4);
        let (mut at, end) = (*f.starts.add(r) as usize, *f.starts.add(r + 1) as usize);
        while at < end {
            vst1q_u8(of.as_mut_ptr().add(at), v);
            at += 16;
        }
    }
    const EACH: [u8; 16] = [0, 1, 2, 3, 0, 1, 2, 3, 0, 1, 2, 3, 0, 1, 2, 3];
    let each = vld1q_u8(EACH.as_ptr());
    for g in (0..n).step_by(4) {
        let v = vld1q_u8(of.as_ptr().add(g * 4));
        let (a, b) = (vzip1q_u8(v, v), vzip2q_u8(v, v));
        for (k, v) in [vzip1q_u8(a, a), vzip2q_u8(a, a), vzip1q_u8(b, b), vzip2q_u8(b, b)].into_iter().enumerate() {
            put(f.from.add(g + k), vreinterpretq_s32_u8(vorrq_u8(v, each)));
        }
    }
}
#[cfg(target_arch = "aarch64")]
#[inline(always)]
unsafe fn pour(a: *const Four, to: *mut Four, from: *const Four, n: usize, fours: usize) {
    use core::arch::aarch64::*;
    let v = |k: usize| vreinterpretq_u8_s32(get(a.add(if k < fours { k } else { 0 })));
    let at = |g: usize| vreinterpretq_u8_s32(get(from.add(g)));
    let write = |g: usize, v: uint8x16_t| put(to.add(g), vreinterpretq_s32_u8(v));
    if fours == 1 {
        let a = v(0);
        (0..n).for_each(|g| write(g, vqtbl1q_u8(a, at(g))));
    } else if fours == 2 {
        let a = uint8x16x2_t(v(0), v(1));
        (0..n).for_each(|g| write(g, vqtbl2q_u8(a, at(g))));
    } else {
        let a = uint8x16x4_t(v(0), v(1), v(2), v(3));
        (0..n).for_each(|g| write(g, vqtbl4q_u8(a, at(g))));
    }
}

/// As many links as go into one chain.
const LINKS: usize = 48;
/// A chain of sums, each number times another and to what there is: a blur's. What there
/// is stays in the processor's registers all along. `W` of them: four that differ only in
/// which of four registers of pixels they read go together, and what they read is read
/// once and not four times.
///
/// (It reads the sums so far, as many as `imm` says; then each link as `Link` has it. It is
/// told how far apart the numbers of each lie.)
unsafe fn chain<const W: usize>(s: &Step, f: &mut Frame, n: usize) -> usize {
    #[derive(Clone, Copy)]
    struct Each {
        a: *const Four,
        by: usize,
        times: Option<__m128>,
        /// The other number, and how much of that one and of the first.
        between: Option<(*const Four, usize, __m128, __m128)>,
    }
    impl Each {
        #[inline(always)]
        unsafe fn some<const N: usize>(&self, g: usize) -> [__m128; N] {
            let mut v: [__m128; N] = std::array::from_fn(|k| self::f(get(self.a.add((g + k) * self.by))));
            if let Some((b, by, part, rest)) = self.between {
                for (k, v) in v.iter_mut().enumerate() {
                    *v = _mm_add_ps(_mm_mul_ps(*v, rest), _mm_mul_ps(self::f(get(b.add((g + k) * by))), part));
                }
            }
            if let Some(times) = self.times {
                v.iter_mut().for_each(|v| *v = _mm_mul_ps(*v, times));
            }
            v
        }
    }
    let (many, _, all) = f.more(s);
    let begun = s.imm as usize;
    let so_far: [*const Four; W] = std::array::from_fn(|k| if begun == 0 { std::ptr::null() } else { f.at(*all.add(k)).cast_const() });
    let to: [*mut Four; W] = std::array::from_fn(|k| f.at(*all.add(many + k)));
    let mut links = [const { MaybeUninit::<Each>::uninit() }; LINKS];
    let (count, by) = ((many - begun) / LINK, all.add(many + W));
    for (k, l) in links.iter_mut().enumerate().take(count) {
        let of = all.add(begun + k * LINK);
        let number = |k: usize| (*of.add(k) != NONE).then(|| self::f(get(f.at(*of.add(k)))));
        let one = number(4).is_some_and(|only| _mm_movemask_ps(only) != 0);
        let between = number(3).filter(|_| !one).map(|part| (f.at(*of.add(2)).cast_const(), *by.add(k * 2 + 1) as usize, part, _mm_sub_ps(of_floats(1.0), part)));
        l.write(Each { a: f.at(*of), by: *by.add(k * 2) as usize, times: number(1), between });
    }
    let links = std::slice::from_raw_parts(links.as_ptr().cast::<Each>(), count);
    #[inline(always)]
    unsafe fn some<const N: usize, const W: usize>(links: &[Each], g: usize, so_far: &[*const Four; W], to: &[*mut Four; W]) {
        let (mut sum, links) = match links {
            [l, more @ ..] if so_far[0].is_null() => (l.some::<N>(g), more),
            _ => (std::array::from_fn(|k| self::f(get(so_far[(g + k) % W].add((g + k) / W)))), links),
        };
        for l in links {
            for (sum, v) in sum.iter_mut().zip(l.some::<N>(g)) {
                *sum = _mm_add_ps(*sum, v);
            }
        }
        for (k, sum) in sum.into_iter().enumerate() {
            put(to[(g + k) % W].add((g + k) / W), bits(sum));
        }
    }
    let mut g = 0;
    while g + 8 <= n * W {
        some::<8, W>(links, g, &so_far, &to);
        g += 8;
    }
    // (All of them at once: where one goes another's sum so far may lie.)
    while g < n * W {
        some::<W, W>(links, g, &so_far, &to);
        g += W;
    }
    n
}

macro_rules! by_one {
    ($o:ty, $a:expr) => {
        match $a {
            4 => one::<$o, 4>,
            _ => one::<$o, 1>,
        }
    };
}
macro_rules! by_two {
    ($o:ty, $k:expr) => {
        match $k {
            [1, 0] => two::<$o, 1, 0>,
            [0, 1] => two::<$o, 0, 1>,
            _ => two::<$o, 1, 1>,
        }
    };
}
macro_rules! by_three {
    ($o:ty, $k:expr) => {
        match $k {
            [0, 1, 1] => three::<$o, 0, 1, 1>,
            [1, 0, 1] => three::<$o, 1, 0, 1>,
            [1, 1, 0] => three::<$o, 1, 1, 0>,
            [0, 0, 1] => three::<$o, 0, 0, 1>,
            [0, 1, 0] => three::<$o, 0, 1, 0>,
            [1, 0, 0] => three::<$o, 1, 0, 0>,
            _ => three::<$o, 1, 1, 1>,
        }
    };
}

/// The step for an operation, its numbers lying so far apart; how many it takes.
fn step_for(op: P, imm: u32, by: [usize; 3]) -> Option<(Run, usize)> {
    let [a, b, c] = by;
    let one: Run = match op {
        P::FSqrt => by_one!(Root, a),
        P::FAbs => by_one!(Size, a),
        P::FNeg => by_one!(Turned, a),
        P::Floor => by_one!(Floor, a),
        P::Ceil => by_one!(Ceil, a),
        P::Trunc => by_one!(Trunc, a),
        P::Round => by_one!(Round, a),
        P::RoundEven => by_one!(RoundEven, a),
        P::Abs => by_one!(Abs, a),
        P::Not => by_one!(Not, a),
        P::IntToFloat => by_one!(IntToFloat, a),
        P::UintToFloat => by_one!(UintToFloat, a),
        P::FloatToInt => by_one!(FloatToInt, a),
        P::FloatToUint => by_one!(FloatToUint, a),
        P::Cut => by_one!(Cut, a),
        P::Bool => by_one!(Bool, a),
        P::Shl => by_one!(Left, a),
        P::Shr => by_one!(Right, a),
        P::Sar => by_one!(RightSigned, a),
        P::Part => by_one!(Part, a),
        P::Sign => by_one!(Sign, a),
        P::Through => by_one!(Through, a),
        P::Value => value,
        P::Library => match (imm, LIBRARY[imm as usize]) {
            (0, _) => by_one!(Exp, a),
            (1, _) => by_one!(Log, a),
            (3, _) => by_one!(Sin, a),
            (4, _) => by_one!(Cos, a),
            (5, _) => by_one!(Atan, a),
            (7, _) => by_one!(Asin, a),
            (2, _) => return Some((by_two!(Pow, [a, b]), 2)),
            (6, _) => return Some((by_two!(Atan2, [a, b]), 2)),
            (_, Function::One(_)) => by_one!(Library, a),
            _ => return None,
        },
        _ => {
            let k = [a, b];
            let two: Run = match op {
                P::FAdd => by_two!(FAdd, k),
                P::FSub => by_two!(FSub, k),
                P::FMul => by_two!(FMul, k),
                P::FDiv => by_two!(FDiv, k),
                P::FMin => by_two!(FMin, k),
                P::FMax => by_two!(FMax, k),
                P::FEq => by_two!(FEq, k),
                P::FGe => by_two!(FGe, k),
                P::FGt => by_two!(FGt, k),
                P::IEq => by_two!(IEq, k),
                P::IGe => by_two!(IGe, k),
                P::IGt => by_two!(IGt, k),
                P::UGe => by_two!(UGe, k),
                P::UGt => by_two!(UGt, k),
                P::Add => by_two!(Add, k),
                P::Sub => by_two!(Sub, k),
                P::Mul => by_two!(Mul, k),
                P::SMin => by_two!(SMin, k),
                P::SMax => by_two!(SMax, k),
                P::UMin => by_two!(UMin, k),
                P::UMax => by_two!(UMax, k),
                P::And => by_two!(And, k),
                P::AndNot => by_two!(AndNot, k),
                P::Or => by_two!(Or, k),
                P::Xor => by_two!(Xor, k),
                P::LeftBy => by_two!(LeftBy, k),
                P::RightBy => by_two!(RightBy, k),
                P::ArithmeticBy => by_two!(RightSignedBy, k),
                P::DivS => by_two!(DivS, k),
                P::DivU => by_two!(DivU, k),
                P::Edge => by_two!(Edge, k),
                P::Rest => by_two!(Rest, k),
                _ => {
                    let three: Run = match op {
                        P::Select => by_three!(Select, [a, b, c]),
                        P::Mix => by_three!(Mix, [a, b, c]),
                        P::Clamp => by_three!(Clamp, [a, b, c]),
                        P::Smooth => by_three!(Smooth, [a, b, c]),
                        _ => return None,
                    };
                    return Some((three, 3));
                }
            };
            return Some((two, 2));
        }
    };
    Some((one, 1))
}

// ---- making the list ----

/// Where a step finds a number, before the cells are given out.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum At {
    /// There, and so many times four numbers on the next.
    Place(u32, usize),
    Cell(u32),
    /// The same for every pixel: a number of the piece's own.
    Same(u32),
}
impl At {
    fn by(self) -> usize {
        match self {
            At::Place(_, by) => by,
            At::Cell(_) => 1,
            At::Same(_) => 0,
        }
    }
}

/// A step, before the cells are given out.
struct Todo {
    run: Run,
    to: Option<At>,
    from: Vec<At>,
    imm: u32,
    reads: Vec<At>,
    writes: Vec<At>,
    /// Pixel by pixel in order: the answer may lie where a number did.
    over: bool,
    /// What else it is told, and after that where numbers lie that are the same
    /// for every pixel.
    told: Vec<u32>,
    rows: Vec<At>,
}
impl Todo {
    fn new(run: Run, imm: u32) -> Todo {
        Todo { run, to: None, from: Vec::new(), imm, reads: Vec::new(), writes: Vec::new(), over: false, told: Vec::new(), rows: Vec::new() }
    }
}

/// A piece as steps.
struct Laid {
    /// How many groups the pieces before it have.
    before: usize,
    /// What is the same for every pixel, worked out before the others.
    first: Vec<Step>,
    steps: Vec<Step>,
    more: Vec<u32>,
    /// Where in the slots what it has of its own begins, and in that the table
    /// of where everything lies.
    own: usize,
    table: usize,
    rows: usize,
}

/// Pieces as steps.
pub struct Listed {
    pieces: Vec<Laid>,
    /// Where in the slots the cells begin.
    cells: usize,
    /// Of how many groups of 64 pixels something is remembered, and how much of each.
    most: usize,
    each: usize,
}

#[derive(Default)]
pub struct Steps {
    pieces: Vec<Laid>,
    own: usize,
    cells: usize,
    /// How fast what the pieces read changes.
    paces: Paces,
    groups: usize,
    each: usize,
}

struct Making<'a> {
    defs: &'a [Def],
    /// The same for every pixel.
    same: Vec<bool>,
    /// How often a value is another than in the row before, as far as can be told.
    pace: Vec<Pace>,
    /// Sums that are gone through in one step (`chain`), by the last of each: what is
    /// added, the first first. And all that is worked out on the way there.
    chains: HashMap<V, Vec<Link>>,
    within: Vec<bool>,
    /// Four of these that are gone through together, by each of them.
    fours: HashMap<V, [V; 4]>,
    /// Four that are turned into channels (or back), and which of those come out are read.
    turns: HashMap<[V; 4], [V; 4]>,
    turned: Vec<Option<[V; 4]>>,
    used: Vec<bool>,
    at: Vec<Option<At>>,
    /// Pixels read out of rows, once they are in cells.
    fetched: HashMap<V, At>,
    /// In a group: where its values and what goes into it lie packed.
    packed: Option<HashMap<V, At>>,
    first: Vec<Todo>,
    todo: Vec<Todo>,
    cells: u32,
    own: u32,
    rows: u32,
    /// How many groups there are, and the most that is to be remembered of one.
    groups: usize,
    each: usize,
}

/// A group is remembered from so many steps on: fewer are gone through again as
/// quickly. And for so many times four pixels -- more differ where there is little to
/// be found again -- while it is no more than so many times four numbers.
const WORTH: usize = 4;
const REMEMBERED: usize = 4;
const LARGEST: usize = 256;

/// What a chain of sums adds: a number, and what it is taken times. And where that
/// number is one between two (`mix`: a blur's that reads between pixels), by a part
/// that is the same for all pixels: the other of them, the part, and what says that it
/// is the first alone. `NONE`: that is not so.
#[derive(Clone, Copy)]
struct Link {
    a: V,
    times: V,
    b: V,
    part: V,
    only: V,
}
/// How many numbers that is.
const LINK: usize = 5;

/// The sums there are over the pixels' numbers: `Making::chains`. Of those alone
/// that go through no group, and what is read by nothing else but the next of them.
fn sums(defs: &[Def], used: &[bool], same: &[bool], grouped: &[bool], readers: &[u32]) -> (HashMap<V, Vec<Link>>, Vec<bool>) {
    let mut chains = HashMap::new();
    let mut within = vec![false; defs.len()];
    let alone = |v: V, op: P| {
        let k = v as usize;
        defs[k].op == op && readers[k] == 1 && !same[k] && !grouped[k]
    };
    for v in (0..defs.len()).rev() {
        if defs[v].op != P::FAdd || !used[v] || same[v] || grouped[v] || within[v] {
            continue;
        }
        let (mut links, mut inner) = (Vec::new(), Vec::new());
        let link = |v: V, inner: &mut Vec<V>| {
            let mut l = Link { a: v, times: NONE, b: NONE, part: NONE, only: NONE };
            let d = &defs[v as usize];
            if alone(v, P::FMul) {
                if let Some((a, times)) = [(d.a[0], d.a[1]), (d.a[1], d.a[0])].into_iter().find(|p| same[p.1 as usize]) {
                    inner.push(v);
                    (l.a, l.times) = (a, times);
                }
            }
            let chosen = &defs[l.a as usize];
            let (only, mixed) = if alone(l.a, P::Select) && same[chosen.a[0] as usize] { (chosen.a[0], chosen.a[2]) } else { (NONE, l.a) };
            let [a, b, part, _] = defs[mixed as usize].a;
            if alone(mixed, P::Mix) && same[part as usize] && (only == NONE || chosen.a[1] == a) {
                if only != NONE {
                    inner.push(l.a);
                }
                inner.push(mixed);
                l = Link { a, b, part, only, ..l };
            }
            l
        };
        let mut at = v;
        loop {
            let [a, b] = [defs[at].a[0], defs[at].a[1]];
            let (next, other) = if alone(a, P::FAdd) {
                (a, b)
            } else if alone(b, P::FAdd) {
                (b, a)
            } else {
                links.push(link(b, &mut inner));
                links.push(link(a, &mut inner));
                break;
            };
            links.push(link(other, &mut inner));
            inner.push(next);
            at = next as usize;
        }
        // (One and what is taken times something: as quick by themselves.)
        if inner.len() < 2 {
            continue;
        }
        inner.into_iter().for_each(|v| within[v as usize] = true);
        links.reverse();
        chains.insert(v as V, links);
    }
    (chains, within)
}

/// Which four of them are the same sum, but for which of four registers of pixels each
/// reads: `Making::fours`.
fn alike(defs: &[Def], same: &[bool], chains: &HashMap<V, Vec<Link>>) -> HashMap<V, [V; 4]> {
    let mut every: Vec<(&V, &Vec<Link>)> = chains.iter().collect();
    every.sort_unstable_by_key(|c| c.0);
    let mut all: HashMap<Vec<u32>, [V; 4]> = HashMap::new();
    'chains: for (&v, links) in every {
        let mut which = None;
        let mut key = Vec::with_capacity(links.len() * LINK);
        for l in links {
            key.extend([l.times, l.part, l.only]);
            for a in [l.a, l.b] {
                if a == NONE || same[a as usize] {
                    key.push(a);
                    continue;
                }
                let d = &defs[a as usize];
                let k = d.imm & 7;
                if !matches!(d.op, P::Near | P::Flat) || k > 3 || *which.get_or_insert(k) != k {
                    continue 'chains;
                }
                key.push(1 << 31 | (d.imm - k));
            }
        }
        if let Some(k) = which {
            all.entry(key).or_insert([NONE; 4])[k as usize] = v;
        }
    }
    all.into_values().filter(|four| !four.contains(&NONE)).flat_map(|four| four.map(|v| (v, four))).collect()
}

/// Which four, and which channel of them, a value turned out of them is.
fn turned(defs: &[Def], v: V) -> Option<([V; 4], usize)> {
    let of = |v: V| Some(&defs[v as usize]).filter(|d| matches!(d.op, P::ZipLo | P::ZipHi));
    let d = of(v)?;
    let (x, y) = (of(d.a[0])?, of(d.a[1])?);
    (x.op == y.op).then_some(([x.a[0], y.a[0], x.a[1], y.a[1]], usize::from(x.op == P::ZipHi) * 2 + usize::from(d.op == P::ZipHi)))
}

impl Making<'_> {
    fn cell(&mut self) -> At {
        self.cells += 1;
        At::Cell(self.cells - 1)
    }
    fn row(&mut self, row: u32) -> u32 {
        self.rows = self.rows.max(row + 1);
        ROWS + row
    }
    fn placed(&mut self, place: Place) -> At {
        let on = |base: u32, k: u32| base << SHIFT | k;
        match place {
            Place::Pool(k) => At::Place(on(POOL, k), 0),
            Place::Home(h) => At::Place(on(HOMES, h * LOT as u32), 1),
            Place::Mask => At::Place(on(MASK, 0), 1),
            Place::Near(k) | Place::Flat(k) => At::Place(on(self.row(k >> 3), k & 7), 4),
            Place::Plane(k) => At::Place(on(self.row(k >> 1), k & 1), 1),
            Place::Slot(_) => unreachable!("a register's"),
        }
    }
    /// Where a value lies as it is.
    fn whole(&mut self, v: V) -> Option<At> {
        let d = self.defs[v as usize];
        Some(match d.op {
            P::Pool => self.placed(Place::Pool(d.imm)),
            P::Home => self.placed(Place::Home(d.imm)),
            P::Mask => self.placed(Place::Mask),
            P::Near | P::Flat => self.placed(Place::Near(d.imm)),
            P::Plane => self.placed(Place::Plane(d.imm)),
            _ => self.at[v as usize]?,
        })
    }
    /// Where a value lies for the steps that are being made.
    fn read(&mut self, v: V) -> Option<At> {
        if let Some(at) = self.packed.as_ref().and_then(|p| p.get(&v)) {
            return Some(*at);
        }
        self.whole(v)
    }
    /// The same, one right after the other (or the same for all).
    fn read_on(&mut self, v: V) -> Option<At> {
        let at = self.read(v)?;
        if at.by() < 4 {
            return Some(at);
        }
        if let Some(&at) = self.fetched.get(&v) {
            return Some(at);
        }
        let to = self.cell();
        self.push(one::<Is, 4>, Some(to), vec![at], 0);
        self.fetched.insert(v, to);
        Some(to)
    }
    fn push(&mut self, run: Run, to: Option<At>, from: Vec<At>, imm: u32) {
        self.todo.push(Todo { to, from, over: true, ..Todo::new(run, imm) });
    }

    /// A value worked out, where nothing else did already.
    fn make(&mut self, v: V) -> Option<()> {
        let d = self.defs[v as usize];
        if !self.used[v as usize] || self.at[v as usize].is_some() || self.packed.as_ref().is_some_and(|p| p.contains_key(&v)) {
            return Some(());
        }
        if self.same[v as usize] {
            return self.make_same(v, &d);
        }
        if self.within[v as usize] {
            return Some(());
        }
        if self.chains.contains_key(&v) {
            let of = self.fours.get(&v).map_or(vec![v], |four| four.to_vec());
            let links = self.chains.remove(&of[0])?;
            return self.chain(&of, &links);
        }
        match d.op {
            P::ZipLo | P::ZipHi => {
                let q = self.turned[v as usize]?;
                self.turn(q)
            }
            P::Texel | P::Texture => {
                // All its channels at once.
                let mine = |o: &Def| o.op == d.op && o.a == d.a && o.imm >> 2 == d.imm >> 2;
                let all: Vec<V> = (0..self.defs.len()).filter(|&o| self.used[o] && mine(&self.defs[o])).map(|o| o as V).collect();
                let (x, y) = (self.read_on(d.a[0])?, self.read_on(d.a[1])?);
                let writes: [At; 4] = std::array::from_fn(|_| self.cell());
                for o in all {
                    let at = writes[(self.defs[o as usize].imm & 3) as usize];
                    self.set(o, at);
                }
                let imm = (d.imm >> 2) << 2 | x.by().min(1) as u32 | (y.by().min(1) as u32) << 1;
                let run: Run = if d.op == P::Texel { texel } else { texture };
                self.todo.push(Todo { from: vec![x, y], writes: writes.to_vec(), ..Todo::new(run, imm) });
                Some(())
            }
            _ => {
                let mut from = Vec::with_capacity(3);
                for i in d.inputs() {
                    from.push(self.read_on(i)?);
                }
                let by: [usize; 3] = std::array::from_fn(|k| from.get(k).map_or(0, |a| a.by()));
                let (run, takes) = step_for(d.op, d.imm, by)?;
                from.truncate(takes);
                let to = self.cell();
                self.set(v, to);
                self.push(run, Some(to), from, d.imm);
                Some(())
            }
        }
    }
    /// A sum of many, or four of them, so many at a time.
    fn chain(&mut self, of: &[V], links: &[Link]) -> Option<()> {
        let run: Run = if of.len() == 4 { chain::<4> } else { chain::<1> };
        let mut sums: Vec<At> = Vec::new();
        for links in links.chunks(LINKS) {
            let (imm, mut reads) = (sums.len() as u32, sums);
            let mut told = Vec::with_capacity(links.len() * 2);
            for l in links {
                for (k, v) in [l.a, l.times, l.b, l.part, l.only].into_iter().enumerate() {
                    let at = if v == NONE { At::Place(NONE, 0) } else { self.whole(v)? };
                    if k == 0 || k == 2 {
                        told.push((at.by() / of.len()) as u32);
                    }
                    reads.push(at);
                }
            }
            let writes: Vec<At> = of.iter().map(|_| self.cell()).collect();
            sums = writes.clone();
            self.todo.push(Todo { reads, writes, told, over: true, ..Todo::new(run, imm) });
        }
        for (&v, at) in of.iter().zip(sums) {
            self.at[v as usize] = Some(at);
        }
        Some(())
    }
    fn set(&mut self, v: V, at: At) {
        match &mut self.packed {
            Some(p) => {
                p.insert(v, at);
            }
            None => self.at[v as usize] = Some(at),
        }
    }
    /// One that is the same for every pixel: worked out once, ahead of the rest.
    fn make_same(&mut self, v: V, d: &Def) -> Option<()> {
        let mut from = Vec::with_capacity(3);
        for i in d.inputs() {
            // (`plan` may put it before what it is made of, where that too is the same.)
            if self.defs[i as usize].op != P::Pool && self.at[i as usize].is_none() {
                let inner = self.defs[i as usize];
                self.make_same(i, &inner)?;
            }
            from.push(self.whole(i)?);
        }
        if matches!(d.op, P::Texel | P::Texture) {
            let all: Vec<V> = (0..self.defs.len()).filter(|&o| self.used[o] && self.defs[o].op == d.op && self.defs[o].a == d.a && self.defs[o].imm >> 2 == d.imm >> 2).map(|o| o as V).collect();
            self.own += 4;
            let writes: Vec<At> = (0..4).map(|c| At::Same(self.own - 4 + c)).collect();
            for o in all {
                self.at[o as usize] = Some(writes[(self.defs[o as usize].imm & 3) as usize]);
            }
            let run: Run = if d.op == P::Texel { texel } else { texture };
            self.first.push(Todo { from, writes, ..Todo::new(run, (d.imm >> 2) << 2) });
            return Some(());
        }
        let (run, takes) = step_for(d.op, d.imm, [1; 3])?;
        from.truncate(takes);
        self.own += 1;
        let to = At::Same(self.own - 1);
        self.at[v as usize] = Some(to);
        self.first.push(Todo { to: Some(to), from, over: true, ..Todo::new(run, d.imm) });
        Some(())
    }
    /// Four turned into channels, all of those that are read at once.
    fn turn(&mut self, q: [V; 4]) -> Option<()> {
        let out = *self.turns.get(&q)?;
        let mut writes = Vec::with_capacity(4);
        for v in out {
            let to = self.cell();
            if v != NONE {
                self.at[v as usize] = Some(to);
            }
            writes.push(to);
        }
        // Out of a row as it lies, or out of cells.
        let ds = q.map(|v| self.defs[v as usize]);
        let near = |d: &Def| matches!(d.op, P::Near | P::Flat);
        if near(&ds[0]) && (0..4).all(|k| near(&ds[k]) && ds[k].imm == ds[0].imm + k as u32) {
            let from = self.whole(q[0])?;
            self.todo.push(Todo { from: vec![from], writes, ..Todo::new(split, 0) });
            return Some(());
        }
        let mut reads = Vec::with_capacity(4);
        for v in q {
            reads.push(self.beside(v)?);
        }
        self.todo.push(Todo { reads, writes, ..Todo::new(turn, 0) });
        Some(())
    }
    /// A value in a cell or a home, each pixel's beside the next's, also where all are the same.
    fn beside(&mut self, v: V) -> Option<At> {
        let at = self.read_on(v)?;
        if at.by() == 1 {
            return Some(at);
        }
        let to = self.cell();
        self.push(one::<Is, 0>, Some(to), vec![at], 0);
        Some(to)
    }

    /// Values that hang on a few numbers alone, worked out for those pixels
    /// where one of these changes -- and, but for those made of what is another
    /// in every row, only where they were not worked out for the row before.
    fn group(&mut self, members: &[V], kept: &[bool]) -> Option<()> {
        let defs = self.defs;
        for &v in members {
            if self.same[v as usize] {
                self.make(v)?;
            }
        }
        // In three parts: what hangs on numbers that are others in every row, and on
        // nothing of the next part -- in which of its cells a row lies; what is made of
        // numbers that often stay what they were, and can be remembered; and what needs both.
        const REMEMBERED_PART: usize = 1;
        let (mut parts, mut part) = ([Vec::new(), Vec::new(), Vec::new()], HashMap::new());
        for &v in members.iter().filter(|&&v| !self.same[v as usize]) {
            let of = |i: V| part.get(&i).copied();
            let changes = defs[v as usize].inputs().any(|i| self.pace[i as usize] == Pace::Fast || of(i) == Some(2));
            let here = match changes {
                false => REMEMBERED_PART,
                true if defs[v as usize].inputs().all(|i| matches!(of(i), None | Some(0))) => 0,
                true => 2,
            };
            part.insert(v, here);
            parts[here].push(v);
        }
        let all: Vec<V> = parts.iter().flatten().copied().collect();
        let mut inputs = Vec::new();
        for i in all.iter().flat_map(|&v| defs[v as usize].inputs()) {
            if !self.same[i as usize] && !part.contains_key(&i) && !inputs.contains(&i) {
                inputs.push(i);
            }
        }
        if inputs.is_empty() {
            return members.iter().try_for_each(|&v| self.make(v));
        }
        let mut reads = Vec::new();
        for &i in &inputs {
            reads.push(self.beside(i)?);
        }
        let writes: Vec<At> = inputs.iter().map(|_| self.cell()).collect();
        self.packed = Some(inputs.iter().copied().zip(writes.iter().copied()).collect());
        self.todo.push(Todo { reads, writes, ..Todo::new(pack, 0) });
        let [early, first, late] = &parts;
        for &v in early {
            self.make(v)?;
        }
        let begins = self.todo.len();
        for &v in first {
            self.make(v)?;
        }
        let steps = self.todo.len() - begins;
        // What goes into the second part, and what of it is read after it.
        let (mut held, mut rows) = (Vec::new(), Vec::new());
        for i in first.iter().flat_map(|&v| defs[v as usize].inputs()) {
            let to = if self.same[i as usize] { &mut rows } else { &mut held };
            let counts = if self.same[i as usize] { self.pace[i as usize] > Pace::Still } else { part.get(&i) != Some(&REMEMBERED_PART) };
            if counts && !to.contains(&i) {
                to.push(i);
            }
        }
        let read_late: HashSet<V> = late.iter().flat_map(|&v| defs[v as usize].inputs()).collect();
        let out: Vec<V> = first.iter().copied().filter(|v| kept[*v as usize] || read_late.contains(v)).collect();
        let (head, each) = (1 + rows.len().div_ceil(4), held.len() + out.len());
        let fours = (LARGEST.saturating_sub(head) / each.max(1)).min(REMEMBERED);
        if steps >= WORTH && fours > 0 {
            let reads = held.iter().map(|&v| self.read(v)).collect::<Option<Vec<At>>>()?;
            let places = rows.iter().map(|&v| self.whole(v)).collect::<Option<Vec<At>>>()?;
            let told = vec![self.groups as u32, fours as u32, rows.len() as u32];
            self.todo.insert(begins, Todo { reads, told, rows: places, ..Todo::new(again, steps as u32) });
            let reads = out.iter().map(|&v| self.read(v)).collect::<Option<Vec<At>>>()?;
            self.todo.push(Todo { reads, ..Todo::new(recall, 0) });
            self.groups += 1;
            self.each = self.each.max(head + each * fours);
        }
        for &v in late {
            self.make(v)?;
        }
        let packed = self.packed.take()?;
        let (mut reads, mut writes) = (Vec::new(), Vec::new());
        for v in all {
            if !kept[v as usize] {
                continue;
            }
            reads.push(*packed.get(&v)?);
            let to = self.cell();
            self.at[v as usize] = Some(to);
            writes.push(to);
        }
        self.todo.push(Todo { reads, writes, ..Todo::new(spread, 0) });
        Some(())
    }
}

/// Whether an operation works out each pixel's number of that pixel's alone.
fn by_itself(op: P) -> bool {
    !matches!(op, P::ZipLo | P::ZipHi | P::Lower | P::Upper | P::WideLo | P::WideHi | P::AddWideLo | P::AddWideHi | P::Pixel | P::Pixels | P::High)
}

impl Steps {
    fn lay(&mut self, piece: &Piece, plan: &Plan) -> Option<Laid> {
        let defs = &piece.defs;
        let n = defs.len();
        let mut same = vec![false; n];
        for (v, d) in defs.iter().enumerate() {
            same[v] = match d.op {
                P::Pool => true,
                P::Home | P::Mask | P::Near | P::Flat | P::Plane => false,
                op => by_itself(op) && d.inputs().all(|i| same[i as usize]),
            };
        }
        let pace = plan::paces(defs, &self.paces);
        // Channels woven into the pixels of the picture that is drawn.
        let woven = match piece.outs[..] {
            [(Place::Near(k), a), (_, b), (_, c), (_, d)] => {
                let all = [a, b, c, d].map(|v| turned(defs, v));
                match all {
                    [Some((q, 0)), Some((r, 1)), Some((s, 2)), Some((t, 3))] if q == r && r == s && s == t => Some((k, q)),
                    _ => None,
                }
            }
            _ => None,
        };
        // What is read, from the end: which two after one another turn four
        // into channels is told by who reads them.
        let mut used = vec![false; n];
        let (mut turns, mut turned_of) = (HashMap::new(), vec![None; n]);
        match &woven {
            Some((_, q)) => q.iter().for_each(|&v| used[v as usize] = true),
            None => piece.outs.iter().for_each(|o| used[o.1 as usize] = true),
        }
        for v in (0..n).rev() {
            if !used[v] {
                continue;
            }
            if matches!(defs[v].op, P::ZipLo | P::ZipHi) {
                let (q, channel) = turned(defs, v as V)?;
                turns.entry(q).or_insert([NONE; 4])[channel] = v as V;
                turned_of[v] = Some(q);
                q.iter().for_each(|&i| used[i as usize] = true);
            } else {
                defs[v].inputs().for_each(|i| used[i as usize] = true);
            }
        }
        let mut grouped = vec![false; n];
        let mut inside = false;
        for i in &plan.items {
            match i {
                Item::Group(_) => inside = true,
                Item::Done => inside = false,
                Item::Do(v) => grouped[*v as usize] = inside,
                Item::Out(..) => {}
            }
        }
        let mut readers = vec![0u32; n];
        (0..n).filter(|&v| used[v]).flat_map(|v| defs[v].inputs()).for_each(|i| readers[i as usize] += 1);
        piece.outs.iter().map(|o| o.1).chain(turns.keys().chain(woven.iter().map(|w| &w.1)).flatten().copied()).for_each(|v| readers[v as usize] += 1);
        let (chains, within) = sums(defs, &used, &same, &grouped, &readers);
        let fours = alike(defs, &same, &chains);
        let mut m = Making {
            defs,
            same,
            pace,
            chains,
            within,
            fours,
            turns,
            turned: turned_of,
            used,
            at: vec![None; n],
            fetched: HashMap::new(),
            packed: None,
            first: Vec::new(),
            todo: Vec::new(),
            cells: 0,
            own: 0,
            rows: 0,
            groups: self.groups,
            each: self.each,
        };
        // A register that goes to another whose own is written too is had before that.
        let written: Vec<Place> = piece.outs.iter().map(|o| o.0).collect();
        let mut moved: HashMap<V, At> = HashMap::new();
        for &(to, v) in &piece.outs {
            let d = &defs[v as usize];
            if d.op == P::Home && written.contains(&Place::Home(d.imm)) && to != Place::Home(d.imm) && !moved.contains_key(&v) {
                let (from, cell) = (m.whole(v)?, m.cell());
                m.push(one::<Is, 1>, Some(cell), vec![from], 0);
                moved.insert(v, cell);
            }
        }
        let mut at = 0;
        while at < plan.items.len() {
            match &plan.items[at] {
                Item::Do(v) => m.make(*v)?,
                Item::Group(_) => {
                    let end = at + plan.items[at..].iter().position(|i| matches!(i, Item::Done))?;
                    let members: Vec<V> = plan.items[at..end].iter().filter_map(|i| if let Item::Do(v) = i { Some(*v) } else { None }).filter(|&v| m.used[v as usize]).collect();
                    m.group(&members, &plan.kept)?;
                    at = end;
                }
                Item::Done | Item::Out(..) => {}
            }
            at += 1;
        }
        match woven {
            Some((k, q)) => {
                let mut reads = Vec::with_capacity(4);
                let mut by = 0;
                for (c, v) in q.into_iter().enumerate() {
                    let at = m.read_on(v)?;
                    by |= (at.by() as u32) << c;
                    reads.push(at);
                }
                let to = m.placed(Place::Near(k));
                m.todo.push(Todo { to: Some(to), reads, ..Todo::new(weave, by) });
            }
            None => {
                for &(to, v) in &piece.outs {
                    let from = match moved.get(&v) {
                        Some(&at) => at,
                        None => m.whole(v)?,
                    };
                    let to = m.placed(to);
                    let run: Run = match (to.by(), from.by()) {
                        (4, 0) => strew::<0>,
                        (4, 1) => strew::<1>,
                        (4, _) => strew::<4>,
                        (_, 0) => one::<Is, 0>,
                        (_, 1) => one::<Is, 1>,
                        _ => one::<Is, 4>,
                    };
                    m.push(run, Some(to), vec![from], 0);
                }
            }
        }
        self.given_out(m)
    }

    /// Where everything lies: the answers that go to a home or a row straight
    /// there, the others in cells that are used again as soon as they can be.
    fn given_out(&mut self, m: Making) -> Option<Laid> {
        let Making { first, mut todo, cells, own, rows, groups, each, .. } = m;
        let mut place: Vec<Option<u32>> = vec![None; cells as usize];
        let everything = |t: &Todo| t.from.iter().chain(&t.reads).copied().collect::<Vec<At>>();
        let answers = |t: &Todo| t.to.iter().chain(&t.writes).copied().collect::<Vec<At>>();
        // By cell: the step it is the answer of.
        let mut made = vec![usize::MAX; cells as usize];
        // By place: the last step that reads what was there before.
        let mut read: HashMap<u32, usize> = HashMap::new();
        for (k, t) in todo.iter().enumerate() {
            for a in answers(t) {
                if let At::Cell(c) = a {
                    made[c as usize] = k;
                }
            }
            for a in everything(t) {
                if let At::Place(p, 1) = a {
                    read.insert(p, k);
                }
            }
        }
        let mut gone = vec![false; todo.len()];
        for k in 0..todo.len() {
            let t = &todo[k];
            let (Some(At::Place(to, 1)), [At::Cell(c)], true) = (t.to, &t.from[..], t.reads.is_empty() && t.run as usize == one::<Is, 1> as Run as usize) else { continue };
            let from = made[*c as usize];
            if from == usize::MAX || place[*c as usize].is_some() {
                continue;
            }
            let clear = match read.get(&to) {
                None => true,
                Some(&last) => last < from || last == from && todo[from].over,
            };
            if clear {
                place[*c as usize] = Some(to);
                gone[k] = true;
            }
        }
        let mut gone = gone.into_iter();
        todo.retain(|_| !gone.next().unwrap_or(false));
        // Cells for the others.
        let mut last = vec![0; cells as usize];
        for (k, t) in todo.iter().enumerate() {
            for a in everything(t) {
                if let At::Cell(c) = a {
                    last[c as usize] = k;
                }
            }
        }
        let (mut free, mut most): (Vec<u32>, u32) = (Vec::new(), 0);
        let mut more = Vec::new();
        let mut finish = |todo: Vec<Todo>, place: &mut Vec<Option<u32>>, most: &mut u32| -> Option<Vec<Step>> {
            let mut steps = Vec::with_capacity(todo.len());
            for (k, t) in todo.into_iter().enumerate() {
                let mut ends: Vec<u32> = Vec::new();
                for a in t.from.iter().chain(&t.reads) {
                    if let At::Cell(c) = a {
                        if last[*c as usize] == k && !ends.contains(c) {
                            ends.push(*c);
                        }
                    }
                }
                let read = |a: &At, place: &[Option<u32>]| match *a {
                    At::Place(p, _) => p,
                    At::Cell(c) => place[c as usize].unwrap_or(0),
                    At::Same(s) => OWN << SHIFT | (1 + s),
                };
                let from: [u32; 3] = std::array::from_fn(|k| t.from.get(k).map_or(0, |a| read(a, place)));
                let reads: Vec<u32> = t.reads.iter().map(|a| read(a, place)).collect();
                let mut give_back = |place: &[Option<u32>], free: &mut Vec<u32>| {
                    for c in std::mem::take(&mut ends) {
                        if let Some(p) = place[c as usize].filter(|p| p >> SHIFT == CELLS) {
                            free.push(p);
                        }
                    }
                };
                if t.over {
                    give_back(place, &mut free);
                }
                let mut unread = Vec::new();
                for a in t.to.iter().chain(&t.writes) {
                    if let At::Cell(c) = *a {
                        if place[c as usize].is_none() {
                            let p = free.pop().unwrap_or_else(|| {
                                *most += 1;
                                (*most - 1) * LOT as u32
                            });
                            place[c as usize] = Some(p);
                            if last[c as usize] <= k {
                                unread.push(p);
                            }
                        }
                    }
                }
                give_back(place, &mut free);
                free.extend(unread);
                let to = t.to.as_ref().map_or(0, |a| read(a, place));
                let at = more.len() as u32;
                if !t.reads.is_empty() || !t.writes.is_empty() {
                    more.extend([t.reads.len() as u32, t.writes.len() as u32]);
                    more.extend(reads);
                    more.extend(t.writes.iter().map(|a| read(a, place)));
                    more.extend(&t.told);
                    more.extend(t.rows.iter().map(|a| read(a, place)));
                }
                steps.push(Step { run: t.run, to, from, imm: t.imm, more: at });
            }
            Some(steps)
        };
        let steps = finish(todo, &mut place, &mut most)?;
        let first = finish(first, &mut place, &mut most)?;
        if most as usize * LOT >= 1 << SHIFT || ROWS + rows >= 1 << (32 - SHIFT) || own >= 1 << (SHIFT - 1) {
            return None;
        }
        self.cells = self.cells.max(most as usize * LOT);
        let table = 1 + own as usize;
        let laid = Laid { before: self.groups, first, steps, more, own: self.own, table, rows: rows as usize };
        (self.groups, self.each) = (groups, each);
        self.own += table + (ROWS as usize + rows as usize).div_ceil(2);
        Some(laid)
    }
}

/// All the steps for so many times four pixels.
#[inline(always)]
unsafe fn through(steps: &[Step], f: &mut Frame, mut n: usize) {
    let (mut s, end) = (steps.as_ptr(), steps.as_ptr().add(steps.len()));
    while s < end {
        n = ((*s).run)(&*s, f, n);
        s = s.add(1 + (n >> 8));
        n &= 0xFF;
    }
}

impl Maker for Steps {
    const LANES: usize = 4;
    /// (Drawing twice as many pixels in one piece is nothing to a step.)
    const AT_HAND: usize = 0;
    const HAS: Has = Has::Steps;

    fn new() -> Steps {
        Steps::default()
    }
    fn paces(&mut self, of: &dyn Fn() -> Paces) {
        self.paces = of();
    }
    fn remembers(code: &Code) -> usize {
        if let Code::Steps(s) = code { s.most * s.each } else { 0 }
    }
    fn usable() -> bool {
        true
    }
    fn library() -> *const c_void {
        std::ptr::null()
    }
    /// Each home by itself, as steps have their cells.
    #[inline(always)]
    fn home(_: usize, g: usize, home: usize) -> usize {
        home * LOT + g
    }
    fn piece(&mut self, piece: &Piece, plan: &Plan, homes: u32, wide: u32) -> Option<(usize, u32)> {
        if wide != 1 || homes as usize * LOT >= 1 << SHIFT || piece.defs.iter().any(|d| d.op == P::Pool && d.imm >= 1 << SHIFT) {
            return None;
        }
        let laid = self.lay(piece, plan)?;
        self.pieces.push(laid);
        Some((self.pieces.len() - 1, (self.own + self.cells) as u32))
    }
    fn finish(self) -> Option<Code> {
        // (A piece in a loop is gone through more than once.)
        let most = if self.groups == 0 { 0 } else { self.groups.max(24) };
        Some(Code::Steps(Listed { pieces: self.pieces, cells: self.own, most, each: self.each }))
    }
    unsafe fn go(code: &Code, at: usize, g: Given) {
        let Code::Steps(listed) = code else { unreachable!("another maker's") };
        let piece = &listed.pieces[at];
        let slots = g.slots.cast::<Four>();
        let own = slots.add(piece.own);
        let base = own.add(piece.table).cast::<*mut Four>();
        for (k, p) in [slots.add(listed.cells), own, g.pool.cast_mut().cast(), g.homes.cast(), g.mask.cast_mut().cast()].into_iter().enumerate() {
            *base.add(k) = p;
        }
        let (mut starts, mut from) = ([const { MaybeUninit::<u8>::uninit() }; B + 1], [const { MaybeUninit::<Four>::uninit() }; LOT]);
        let there = !g.memory.at.is_null();
        let mut f = Frame {
            base,
            more: piece.more.as_ptr(),
            beside: g.beside,
            whole: 0,
            runs: 0,
            starts: starts.as_mut_ptr().cast(),
            from: from.as_mut_ptr().cast(),
            memory: g.memory.at,
            most: if there { listed.most } else { 0 },
            each: listed.each,
            next: if g.memory.before.is_null() { piece.before } else { *g.memory.before },
            turn: g.memory.turn,
            group: std::ptr::null_mut(),
            known: Known::Nothing,
        };
        let known = own.cast::<u32>();
        if g.epoch == 0 || *known != g.epoch {
            *known = g.epoch;
            for s in &piece.first {
                (s.run)(s, &mut f, 1);
            }
        }
        let rows = (*g.beside).near;
        if rows.is_null() {
            debug_assert!(g.count <= LOT);
            through(&piece.steps, &mut f, g.count);
            if !g.memory.before.is_null() {
                *g.memory.before = f.next;
            }
            return;
        }
        let pixels = (*g.beside).rows[0];
        for done in (0..g.count).step_by(LOT) {
            let on = g.mask as usize + done * 16;
            for k in 0..piece.rows {
                *base.add(ROWS as usize + k) = (*rows.add(k)).wrapping_add(if k < pixels { on * 4 } else { on }).cast();
            }
            *base.add(HOMES as usize) = g.homes.cast::<Four>().wrapping_add(done);
            (f.memory, f.next) = (g.memory.on(done / LOT, listed.most * listed.each).at, piece.before);
            through(&piece.steps, &mut f, (g.count - done).min(LOT));
        }
    }
}
