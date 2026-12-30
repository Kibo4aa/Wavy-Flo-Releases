//! What a straight piece of a shader works out, as values: each made once by
//! one of the processor's instructions (`P`), the same one never made twice.
//! The shader's instructions are written out in these exactly as the machine
//! works them -- the same operations in the same order, so the same bits.

use super::super::ops::*;
use super::super::{Ins, Program, NT};
use super::maker::{Has, Place};
use super::pool::{Number, Pool};
use std::collections::{HashMap, HashSet};

/// One instruction of the processor over four pixels.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum P {
    // Fetched where they are first needed: a number of the pool, a register
    // kept between pieces, the pixels that are running.
    Pool,
    Home,
    Mask,
    /// One of the next pixels of a row of them (an x86's: and the fourth after
    /// it, as four are turned into channels): `imm` is which row * 8 + which.
    Near,
    /// As many of them as a register holds, one after another: `imm` is which
    /// row * 8 + which register of them.
    Flat,
    /// The next numbers of a row of them: `imm` is which row * 2 + which.
    Plane,
    FAdd,
    FSub,
    FMul,
    FDiv,
    FSqrt,
    FAbs,
    FNeg,
    Floor,
    Ceil,
    Trunc,
    Round,
    RoundEven,
    // Every bit set where so, none where not.
    FEq,
    FGe,
    FGt,
    IEq,
    IGe,
    IGt,
    UGe,
    UGt,
    Add,
    Sub,
    Mul,
    Abs,
    SMin,
    SMax,
    UMin,
    UMax,
    And,
    /// The first without the bits of the second.
    AndNot,
    Or,
    Xor,
    Not,
    // By the count in `imm`.
    Shl,
    Shr,
    Sar,
    /// By each lane's own count, to the right where it is below 0 (an ARM's).
    ShlBy,
    SarBy,
    /// By each lane's own count, any of 32 or more leaving nothing but the sign
    /// (an x86's).
    LeftBy,
    RightBy,
    ArithmeticBy,
    /// The first where it is the lesser (the greater), else the second (an x86's).
    FMin,
    FMax,
    IntToFloat,
    UintToFloat,
    /// Cut towards zero, held to the range, 0 where it is no number.
    FloatToInt,
    FloatToUint,
    /// As `FloatToInt`, of what is known to be within the range.
    Cut,
    /// 1 where every bit is set, 0 where none is.
    Bool,
    /// The second where the first has its bits set, the third elsewhere.
    Select,
    ZipLo,
    ZipHi,
    /// The lower half of each of two (the upper), an x86's.
    Lower,
    Upper,
    /// Two lanes multiplied into 64 bits each: the first two, the last two.
    WideLo,
    WideHi,
    /// 64-bit lanes and the first two, or the last two, 32-bit ones added.
    AddWideLo,
    AddWideHi,
    /// The pixel at a 64-bit lane's byte offset: `imm` is picture * 2 + lane.
    Pixel,
    /// A channel of the pixel at a place, nothing beyond the picture: `imm` is
    /// picture * 4 + channel. A step's; elsewhere only told of (`whole`).
    Texel,
    /// The same between the four nearest, held to the raster's edge (a step's).
    Texture,
    /// The last four of eight lanes, and two pixels: at the byte offset in a
    /// lane of the first and in the same lane of the second, four pixels on
    /// (an x86's); `imm` is picture * 4 + lane.
    High,
    Pixels,
    /// values[] at each lane's place.
    Value,
    /// Divided lane by lane, cut towards zero; by 0: 0.
    DivS,
    DivU,
    /// The first, and where the second has its bits set the library's own
    /// (`imm`) of the third (and the fourth).
    Mend,
    /// The library's own of every lane; of a step's also those there is a quick
    /// way to, mended.
    Library,
    // What only a step has in one, each worked as the machine does.
    Mix,
    /// The first held between the second and the third.
    Clamp,
    Smooth,
    /// 0 where the second is below the first, else 1.
    Edge,
    /// What is left of the first beyond so many whole times the second.
    Rest,
    /// What a number has beyond its floor.
    Part,
    Sign,
    /// 1 through the root.
    Through,
}

pub type V = u32;
pub const NONE: V = u32::MAX;

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct Def {
    pub op: P,
    pub a: [V; 4],
    pub imm: u32,
}

impl Def {
    pub fn inputs(&self) -> impl Iterator<Item = V> + '_ {
        self.a.iter().copied().take_while(|&v| v != NONE)
    }
}

/// The library's functions by the number a `Mend` or `Library` names them by.
pub const LIBRARY: [Function; 18] = [
    Function::One(crt::expf),
    Function::One(crt::logf),
    Function::Two(crt::powf),
    Function::One(crt::sinf),
    Function::One(crt::cosf),
    Function::One(crt::atanf),
    Function::Two(crt::atan2f),
    Function::One(crt::asinf),
    Function::One(crt::tanf),
    Function::One(crt::acosf),
    Function::One(crt::sinhf),
    Function::One(crt::coshf),
    Function::One(crt::tanhf),
    Function::One(crt::asinhf),
    Function::One(crt::acoshf),
    Function::One(crt::atanhf),
    Function::One(crt::exp2f),
    Function::One(crt::log2f),
];
#[derive(Clone, Copy)]
pub enum Function {
    One(unsafe extern "C" fn(f32) -> f32),
    Two(unsafe extern "C" fn(f32, f32) -> f32),
}
const EXP: u32 = 0;
const LOG: u32 = 1;
const POW: u32 = 2;
const SIN: u32 = 3;
const COS: u32 = 4;
const ATAN: u32 = 5;
const ATAN2: u32 = 6;
const ASIN: u32 = 7;

/// A power up to this of any number there is stays within what a number can be: the
/// logarithms go from -87.34 to 88.73, and `exp_fast` from -87.33 to 88.37.
const ROOT: f32 = 0.98;

/// One straight piece: what it works out, and what it leaves in which home.
pub struct Piece {
    pub defs: Vec<Def>,
    pub outs: Vec<(Place, V)>,
}

/// Registers kept between pieces, by a number of their own.
#[derive(Default)]
pub struct Homes {
    by_register: HashMap<i32, u32>,
    pub count: u32,
}
impl Homes {
    pub fn of(&mut self, r: i32) -> u32 {
        *self.by_register.entry(r).or_insert_with(|| {
            self.count += 1;
            self.count - 1
        })
    }
    pub fn known(&self, r: i32) -> Option<u32> {
        self.by_register.get(&r).copied()
    }
}

/// What a step does in one of what is written out for the processors' own
/// instructions, and which of the library's functions.
fn in_one(op: Op) -> Option<(P, u32)> {
    Some(match op {
        Op::FMIX => (P::Mix, 0),
        Op::FCLAMP => (P::Clamp, 0),
        Op::FSMOOTH => (P::Smooth, 0),
        Op::FSTEP => (P::Edge, 0),
        Op::FMOD => (P::Rest, 0),
        Op::FFRACT => (P::Part, 0),
        Op::FSIGN => (P::Sign, 0),
        Op::FINVSQRT => (P::Through, 0),
        Op::FEXP => (P::Library, EXP),
        Op::FLOG => (P::Library, LOG),
        Op::FPOW => (P::Library, POW),
        Op::FSIN => (P::Library, SIN),
        Op::FCOS => (P::Library, COS),
        Op::FATAN => (P::Library, ATAN),
        Op::FATAN2 => (P::Library, ATAN2),
        Op::FASIN => (P::Library, ASIN),
        _ => return None,
    })
}

/// Lists longer than this are not written out as choices.
const MOST_LISTED: i32 = 64;

pub(super) struct Writer<'a> {
    p: &'a Program,
    has: Has,
    pub(super) pool: &'a mut Pool,
    homes: &'a mut Homes,
    pub(super) defs: Vec<Def>,
    numbered: HashMap<Def, V>,
    now: HashMap<i32, V>,
    touched: Vec<i32>,
    seen: HashSet<i32>,
    /// The program is written out whole (`whole`): which pixels run is worked
    /// out here, and pictures are read by `Texel`.
    whole: bool,
    running: Option<V>,
    /// Choices between choices are looked through.
    pub(super) through: bool,
}

/// A straight piece of `p` as values; `live` says which registers are read
/// after it. None when it holds something there is no writing out for.
pub fn piece(p: &Program, code: &[Ins], has: Has, live: &dyn Fn(i32) -> bool, pool: &mut Pool, homes: &mut Homes) -> Option<Piece> {
    let mut w = Writer::new(p, has, pool, homes);
    for i in code {
        w.instruction(i)?;
    }
    let mut outs = Vec::new();
    let touched = std::mem::take(&mut w.touched);
    for r in touched {
        if live(r) {
            let v = w.read(r);
            let h = w.homes.of(r);
            // Its own home unchanged: nothing to do.
            if w.defs[v as usize] != (Def { op: P::Home, a: [NONE; 4], imm: h }) {
                outs.push((Place::Home(h), v));
            }
        }
    }
    Some(Piece { defs: w.defs, outs })
}

/// More than this is not written out whole.
const MOST_WHOLE: usize = 60_000;

/// The whole of a program as values of one pixel's own place (`Home` 0: its
/// place across), its ifs and calls as choices, and what the pixel becomes.
/// None where a loop is left in it, or pixels are thrown away.
pub fn whole(p: &Program, has: Has, pool: &mut Pool) -> Option<(Vec<Def>, [V; 4])> {
    let mut homes = Homes::default();
    let mut w = Writer::new(p, has, pool, &mut homes);
    (w.whole, w.through) = (true, true);
    let all = w.i(-1);
    w.running = Some(all);
    w.nodes(0)?;
    let result = p.result.map(|r| w.read(r));
    Some((w.defs, result))
}

impl<'a> Writer<'a> {
    pub(super) fn new(p: &'a Program, has: Has, pool: &'a mut Pool, homes: &'a mut Homes) -> Writer<'a> {
        Writer { p, has, pool, homes, defs: Vec::new(), numbered: HashMap::new(), now: HashMap::new(), touched: Vec::new(), seen: HashSet::new(), whole: false, running: None, through: false }
    }
}

impl Writer<'_> {
    /// Every pixel goes both ways of an if, and keeps what is of its own.
    fn nodes(&mut self, b: u32) -> Option<()> {
        let p = self.p;
        for n in &p.blocks[b as usize].nodes {
            if self.defs.len() > MOST_WHOLE {
                return None;
            }
            match n.t {
                NT::Code => {
                    for i in &n.code {
                        self.instruction(i)?;
                    }
                }
                NT::If => {
                    let c = self.read(n.cond);
                    let (m, before) = (self.mask(c), self.running()?);
                    let (yes, no) = (self.and(before, m), self.and_not(before, m));
                    self.running = Some(yes);
                    self.nodes(n.a)?;
                    let yes = self.running()?;
                    self.running = Some(no);
                    self.nodes(n.b)?;
                    let no = self.running()?;
                    self.running = Some(self.or(yes, no));
                }
                NT::Call => {
                    let before = self.running;
                    self.nodes(n.a)?;
                    self.running = before;
                }
                NT::Return => self.running = Some(self.i(0)),
                NT::Discard | NT::Loop | NT::Break | NT::Continue => return None,
            }
        }
        Some(())
    }
    fn running(&mut self) -> Option<V> {
        match self.whole {
            true => self.running,
            false => Some(self.put(P::Mask, [NONE; 4], 0)),
        }
    }
    pub(super) fn put(&mut self, op: P, a: [V; 4], imm: u32) -> V {
        let mut d = Def { op, a, imm };
        let either = matches!(op, P::FAdd | P::FMul | P::Add | P::Mul | P::And | P::Or | P::Xor | P::FEq | P::IEq | P::SMin | P::SMax | P::UMin | P::UMax);
        if either && d.a[0] > d.a[1] {
            d.a.swap(0, 1);
        }
        if let Some(&v) = self.numbered.get(&d) {
            return v;
        }
        let v = self.defs.len() as V;
        self.defs.push(d);
        self.numbered.insert(d, v);
        v
    }
    fn one(&mut self, op: P, a: V) -> V {
        if self.has == Has::X86 {
            // Those that take a number of the pool besides, and those that are
            // made of others.
            let beside = match op {
                P::FAbs => 0x7FFF_FFFF,
                P::FNeg => 0x8000_0000,
                P::Not => !0,
                P::FloatToInt => 2_147_483_648f32.to_bits(),
                P::Round => return self.round(a),
                P::UintToFloat => return self.uint_to_float(a),
                P::FloatToUint => return self.float_to_uint(a),
                _ => return self.put(op, [a, NONE, NONE, NONE], 0),
            };
            let beside = self.bits(beside);
            return self.put(op, [a, beside, NONE, NONE], 0);
        }
        self.put(op, [a, NONE, NONE, NONE], 0)
    }
    fn two(&mut self, op: P, a: V, b: V) -> V {
        if self.has == Has::X86 {
            match op {
                P::IGe => {
                    let less = self.two(P::IGt, b, a);
                    return self.not(less);
                }
                P::UGe => {
                    let most = self.two(P::UMax, a, b);
                    return self.two(P::IEq, most, a);
                }
                P::UGt => {
                    let less = self.two(P::UGe, b, a);
                    return self.not(less);
                }
                P::DivU => {
                    // 2^52 is made of this: `x86` divides them as doubles.
                    let high = self.bits(0x4330_0000);
                    return self.put(op, [a, b, high, NONE], 0);
                }
                _ => {}
            }
        }
        self.put(op, [a, b, NONE, NONE], 0)
    }

    // ---- what only an ARM has one instruction for ----
    /// Halves away from zero: the greatest number below a half is added.
    fn round(&mut self, a: V) -> V {
        let (sign, half) = (self.bits(0x8000_0000), self.bits(0x3EFF_FFFF));
        let s = self.and(a, sign);
        let half = self.or(half, s);
        let v = self.fadd(a, half);
        self.one(P::Trunc, v)
    }
    /// Its halves are exact each, and so is the higher times 65536: only
    /// their sum is rounded.
    fn uint_to_float(&mut self, a: V) -> V {
        let low = self.bits(0xFFFF);
        let (high, low) = (self.shift(P::Shr, a, 16), self.and(a, low));
        let (high, low) = (self.one(P::IntToFloat, high), self.one(P::IntToFloat, low));
        let high = self.times(high, 65536.0);
        self.fadd(high, low)
    }
    fn float_to_uint(&mut self, a: V) -> V {
        let above = self.more(a, 0.0);
        let a = self.and(above, a);
        let big = self.at_least(a, 2_147_483_648.0);
        let (half, top) = (self.f(2_147_483_648.0), self.bits(0x8000_0000));
        let (less, more) = (self.and(big, half), self.and(big, top));
        let rest = self.fsub(a, less);
        let rest = self.one(P::Cut, rest);
        let v = self.xor(rest, more);
        let over = self.at_least(a, 4_294_967_296.0);
        self.or(v, over)
    }
    /// (b < a) ? b : a.
    fn fmin(&mut self, a: V, b: V) -> V {
        if self.has != Has::Arm {
            return self.two(P::FMin, b, a);
        }
        let m = self.two(P::FGt, a, b);
        self.select(m, b, a)
    }
    /// (a < b) ? b : a.
    fn fmax(&mut self, a: V, b: V) -> V {
        if self.has != Has::Arm {
            return self.two(P::FMax, b, a);
        }
        let m = self.two(P::FGt, b, a);
        self.select(m, b, a)
    }
    pub(super) fn def(&self, v: V) -> Def {
        self.defs[v as usize]
    }
    pub(super) fn from(&mut self, from: Number) -> V {
        let k = self.pool.of(from);
        self.put(P::Pool, [NONE; 4], k)
    }
    pub(super) fn bits(&mut self, bits: u32) -> V {
        self.from(Number::Bits(bits))
    }
    fn f(&mut self, v: f32) -> V {
        self.bits(v.to_bits())
    }
    pub(super) fn i(&mut self, v: i32) -> V {
        self.bits(v as u32)
    }
    /// The bits of a value that is always the same.
    pub(super) fn constant(&self, v: V) -> Option<u32> {
        let d = self.def(v);
        if d.op != P::Pool {
            return None;
        }
        self.pool.bits(d.imm)
    }
    fn is(&self, v: V, bits: u32) -> bool {
        self.constant(v) == Some(bits)
    }

    // ---- registers ----
    fn read(&mut self, r: i32) -> V {
        if let Some(&v) = self.now.get(&r) {
            return v;
        }
        let v = match r {
            1 => self.from(Number::Row),
            2 => self.f(0.5),
            3 => self.f(1.0),
            _ => match self.pool.uniform(r) {
                Some(from) => self.from(from),
                // (Read before it is written: nobody's number.)
                None if self.whole && r != 0 => self.i(0),
                None => {
                    let h = self.homes.of(r);
                    self.put(P::Home, [NONE; 4], h)
                }
            },
        };
        self.now.insert(r, v);
        v
    }
    fn write(&mut self, r: i32, v: V) {
        self.now.insert(r, v);
        if self.seen.insert(r) {
            self.touched.push(r);
        }
    }

    // ---- what needs no working out ----
    // (A NaN's sign and payload are nobody's business: x * 1 is x.)
    pub(super) fn fadd(&mut self, a: V, b: V) -> V {
        let less = (-0f32).to_bits();
        match (self.is(a, less), self.is(b, less)) {
            (_, true) => a,
            (true, _) => b,
            _ => self.two(P::FAdd, a, b),
        }
    }
    pub(super) fn fsub(&mut self, a: V, b: V) -> V {
        if self.is(b, 0) {
            return a;
        }
        self.two(P::FSub, a, b)
    }
    pub(super) fn fmul(&mut self, a: V, b: V) -> V {
        let one = 1f32.to_bits();
        match (self.is(a, one), self.is(b, one)) {
            (_, true) => a,
            (true, _) => b,
            _ => self.two(P::FMul, a, b),
        }
    }
    pub(super) fn fdiv(&mut self, a: V, b: V) -> V {
        if self.is(b, 1f32.to_bits()) {
            return a;
        }
        self.two(P::FDiv, a, b)
    }
    pub(super) fn and(&mut self, a: V, b: V) -> V {
        if a == b || self.is(b, !0) || self.is(a, 0) {
            return a;
        }
        if self.is(a, !0) || self.is(b, 0) {
            return b;
        }
        if self.through {
            for (a, b) in [(a, b), (b, a)] {
                match self.side(a, b) {
                    Some((true, _)) => return a,
                    Some((false, _)) => return self.i(0),
                    None => {}
                }
            }
        }
        if self.def(b).op == P::Not {
            return self.and_not(a, self.def(b).a[0]);
        }
        if self.def(a).op == P::Not {
            return self.and_not(b, self.def(a).a[0]);
        }
        self.two(P::And, a, b)
    }
    pub(super) fn and_not(&mut self, a: V, b: V) -> V {
        if self.is(b, 0) || self.is(a, 0) {
            return a;
        }
        if self.through {
            if a == b || self.is(b, !0) {
                return self.i(0);
            }
            if self.is(a, !0) {
                return self.not(b);
            }
            match self.side(a, b) {
                Some((true, _)) => return self.i(0),
                Some((false, _)) => return a,
                None => {}
            }
            // What is left out of a pixel read is told once for its channels.
            let d = self.def(a);
            if d.op == P::AndNot {
                let both = self.or(d.a[1], b);
                return self.and_not(d.a[0], both);
            }
        }
        if self.def(b).op == P::Not {
            return self.and(a, self.def(b).a[0]);
        }
        self.two(P::AndNot, a, b)
    }
    /// Whether `a` is something only where the mask `m` is set (or only where
    /// it is not), and what it is there.
    fn side(&self, a: V, m: V) -> Option<(bool, V)> {
        let d = self.def(a);
        match d.op {
            P::And if d.a[0] == m => Some((true, d.a[1])),
            P::And if d.a[1] == m => Some((true, d.a[0])),
            P::AndNot if d.a[1] == m => Some((false, d.a[0])),
            _ => None,
        }
    }
    pub(super) fn or(&mut self, a: V, b: V) -> V {
        if a == b || self.is(b, 0) || self.is(a, !0) {
            return a;
        }
        if self.is(a, 0) || self.is(b, !0) {
            return b;
        }
        if self.through {
            let turned = |me: &Self, a: V, b: V| me.def(a).op == P::Not && me.def(a).a[0] == b;
            if turned(self, a, b) || turned(self, b, a) {
                return self.i(-1);
            }
            // The two sides of one choice between the same.
            for (a, b) in [(a, b), (b, a)] {
                let d = self.def(b);
                if d.op == P::AndNot && self.side(a, d.a[1]) == Some((true, d.a[0])) {
                    return d.a[0];
                }
            }
        }
        self.two(P::Or, a, b)
    }
    pub(super) fn xor(&mut self, a: V, b: V) -> V {
        match (self.is(a, 0), self.is(b, 0)) {
            (_, true) => a,
            (true, _) => b,
            _ => self.two(P::Xor, a, b),
        }
    }
    pub(super) fn not(&mut self, a: V) -> V {
        if self.def(a).op == P::Not {
            return self.def(a).a[0];
        }
        match self.constant(a) {
            Some(bits) => self.bits(!bits),
            None => self.one(P::Not, a),
        }
    }
    pub(super) fn select(&mut self, m: V, a: V, b: V) -> V {
        if a == b || self.is(m, !0) {
            return a;
        }
        if self.is(m, 0) {
            return b;
        }
        if self.def(m).op == P::Not {
            return self.select(self.def(m).a[0], b, a);
        }
        if self.through {
            // What was chosen by the same before is known.
            let known = |me: &mut Self, v: V, yes: bool| {
                let d = me.def(v);
                match (d.op, me.side(v, m)) {
                    (P::Select, _) if d.a[0] == m => Some(if yes { d.a[1] } else { d.a[2] }),
                    (_, Some((set, x))) => Some(if set == yes { x } else { me.i(0) }),
                    _ => None,
                }
            };
            if let Some(a) = known(self, a, true) {
                return self.select(m, a, b);
            }
            if let Some(b) = known(self, b, false) {
                return self.select(m, a, b);
            }
        }
        if self.is(b, 0) {
            return self.and(m, a);
        }
        if self.is(a, 0) {
            return self.and_not(b, m);
        }
        // Two sides that differ by their sign: the sign alone is chosen.
        let sign = 0x8000_0000;
        if self.def(b).op == P::FNeg && self.def(b).a[0] == a {
            let s = self.bits(sign);
            let s = self.and_not(s, m);
            return self.xor(a, s);
        }
        if self.def(a).op == P::FNeg && self.def(a).a[0] == b {
            let s = self.bits(sign);
            let s = self.and(s, m);
            return self.xor(b, s);
        }
        self.put(P::Select, [m, a, b, NONE], 0)
    }
    /// 0 or 1 out of a mask, and the mask out of a number: its bits set where
    /// it is not 0.
    pub(super) fn truth(&mut self, m: V) -> V {
        match self.constant(m) {
            Some(bits) => self.bits(u32::from(bits != 0)),
            None => self.one(P::Bool, m),
        }
    }
    fn mask(&mut self, v: V) -> V {
        if self.def(v).op == P::Bool {
            return self.def(v).a[0];
        }
        if let Some(bits) = self.constant(v) {
            return self.bits(if bits != 0 { !0 } else { 0 });
        }
        let zero = self.i(0);
        let none = self.two(P::IEq, v, zero);
        self.not(none)
    }
    fn is_truth(&self, v: V) -> bool {
        self.def(v).op == P::Bool || matches!(self.constant(v), Some(0 | 1))
    }
    fn shift(&mut self, op: P, a: V, by: u32) -> V {
        if by == 0 {
            return a;
        }
        self.put(op, [a, NONE, NONE, NONE], by)
    }

    // ---- the functions, as `machine::sse` has them ----
    fn polynomial(&mut self, x: V, c: &[f32]) -> V {
        let mut y = self.f(c[0]);
        for &k in &c[1..] {
            let k = self.f(k);
            let m = self.fmul(y, x);
            y = self.fadd(m, k);
        }
        y
    }
    fn times(&mut self, a: V, k: f32) -> V {
        let k = self.f(k);
        self.fmul(a, k)
    }
    fn mend(&mut self, fast: V, bad: V, x: V, y: V, function: u32) -> V {
        self.put(P::Mend, [fast, bad, x, y], function)
    }
    fn exp_fast(&mut self, x: V) -> V {
        let half = self.f(0.5);
        let n = self.times(x, 1.442_695_040_888_963_41);
        let n = self.fadd(n, half);
        let n = self.one(P::Floor, n);
        let t = self.times(n, 0.693_359_375);
        let r = self.fsub(x, t);
        let t = self.times(n, -2.121_944_40e-4);
        let r = self.fsub(r, t);
        let r2 = self.fmul(r, r);
        let y = self.polynomial(r, &[1.987_569_150_0e-4, 1.398_199_950_7e-3, 8.333_451_907_3e-3, 4.166_579_589_4e-2, 1.666_666_545_9e-1, 5.000_000_120_1e-1]);
        let y = self.fmul(y, r2);
        let y = self.fadd(y, r);
        let one = self.f(1.0);
        let y = self.fadd(y, one);
        let whole = self.one(P::Cut, n);
        let bias = self.i(127);
        let e = self.two(P::Add, whole, bias);
        let scale = self.shift(P::Shl, e, 23);
        self.fmul(y, scale)
    }
    fn less(&mut self, a: V, k: f32) -> V {
        let k = self.f(k);
        self.two(P::FGt, k, a)
    }
    fn more(&mut self, a: V, k: f32) -> V {
        let k = self.f(k);
        self.two(P::FGt, a, k)
    }
    fn at_least(&mut self, a: V, k: f32) -> V {
        let k = self.f(k);
        self.two(P::FGe, a, k)
    }
    fn at_most(&mut self, a: V, k: f32) -> V {
        let k = self.f(k);
        self.two(P::FGe, k, a)
    }
    fn exp(&mut self, x: V) -> V {
        let (low, high) = (self.at_least(x, -87.33), self.at_most(x, 88.37));
        let ok = self.and(low, high);
        let inside = self.and(ok, x);
        let fast = self.exp_fast(inside);
        let (none, all) = (self.less(x, -105.0), self.more(x, 89.0));
        let ends = self.or(none, all);
        let infinity = self.f(f32::INFINITY);
        let (kept, end) = (self.and_not(fast, ends), self.and(all, infinity));
        let fast = self.or(kept, end);
        let fine = self.or(ok, ends);
        let bad = self.not(fine);
        self.mend(fast, bad, x, NONE, EXP)
    }
    fn log_fast(&mut self, x: V) -> V {
        let e = self.shift(P::Shr, x, 23);
        let bias = self.i(126);
        let e = self.two(P::Sub, e, bias);
        let e = self.one(P::IntToFloat, e);
        let (low, half) = (self.i(0x007F_FFFF), self.i(0x3F00_0000));
        let m = self.and(x, low);
        let m = self.or(m, half);
        let small = self.less(m, 0.707_106_781_186_547_524);
        let one = self.f(1.0);
        let t = self.and(small, one);
        let e = self.fsub(e, t);
        let t = self.and(small, m);
        let m = self.fsub(m, one);
        let m = self.fadd(m, t);
        let z = self.fmul(m, m);
        let y = self.polynomial(
            m,
            &[
                7.037_683_629_2e-2,
                -1.151_461_031_0e-1,
                1.167_699_874_0e-1,
                -1.242_014_084_6e-1,
                1.424_932_278_7e-1,
                -1.666_805_766_5e-1,
                2.000_071_476_5e-1,
                -2.499_999_399_3e-1,
                3.333_333_117_4e-1,
            ],
        );
        let y = self.fmul(y, m);
        let y = self.fmul(y, z);
        let t = self.times(e, -2.121_944_40e-4);
        let y = self.fadd(y, t);
        let t = self.times(z, 0.5);
        let y = self.fsub(y, t);
        let t = self.times(e, 0.693_359_375);
        let y = self.fadd(m, y);
        self.fadd(y, t)
    }
    fn normal_positive(&mut self, x: V) -> V {
        let (low, high) = (self.at_least(x, 1.175_494_35e-38), self.less(x, 3.402_823_47e+38));
        self.and(low, high)
    }
    /// Where a number is 0 itself, bit for bit, and not the one below it. Most of a
    /// picture is often black, or clear, and the library is not asked about that.
    fn nought(&mut self, x: V) -> V {
        let zero = self.i(0);
        self.two(P::IEq, x, zero)
    }
    // (What the quick way makes of a number it is not for does no harm: it is mended.)
    fn log(&mut self, x: V) -> V {
        let (ok, none) = (self.normal_positive(x), self.nought(x));
        let fast = self.log_fast(x);
        let least = self.f(f32::NEG_INFINITY);
        let fast = self.select(none, least, fast);
        let fine = self.or(ok, none);
        let bad = self.not(fine);
        self.mend(fast, bad, x, NONE, LOG)
    }
    /// x^y. A power that is always the same is worth looking at: 1 leaves x as it is, 2
    /// is a product, and one above 0 and below 1 leads nowhere past the ends of what a
    /// number can be, whatever x is.
    fn pow(&mut self, x: V, y: V) -> V {
        let always = self.constant(y).map(f32::from_bits);
        if always == Some(1.0) {
            return x;
        }
        let mut none = self.nought(x);
        if always.map_or(true, |y| !(y > 0.0)) {
            let up = self.more(y, 0.0);
            none = self.and(none, up);
        }
        let ok0 = self.normal_positive(x);
        let log = self.log_fast(x);
        let power = self.fmul(y, log);
        let short = always.is_some_and(|y| y > 0.0 && y <= ROOT);
        let mut ok = ok0;
        if !short {
            let (low, high) = (self.at_least(power, -87.33), self.at_most(power, 88.37));
            let inside = self.and(low, high);
            ok = self.and(ok0, inside);
        }
        let mut fast = if always == Some(2.0) { self.fmul(x, x) } else { self.exp_fast(power) };
        if always.is_none() {
            let (one, two) = (self.f(1.0), self.f(2.0));
            let (once, twice) = (self.two(P::FEq, y, one), self.two(P::FEq, y, two));
            fast = self.select(once, x, fast);
            let square = self.fmul(x, x);
            fast = self.select(twice, square, fast);
        }
        let mut fine = self.or(ok, none);
        let mut gone = none;
        let mut end = None;
        if !short {
            let (under, all) = (self.less(power, -105.0), self.more(power, 89.0));
            let (under, all) = (self.and(ok0, under), self.and(ok0, all));
            let ends = self.or(under, all);
            fine = self.or(fine, ends);
            gone = self.or(gone, ends);
            end = Some(all);
        }
        fast = self.and_not(fast, gone);
        if let Some(all) = end {
            let infinity = self.f(f32::INFINITY);
            let all = self.and(all, infinity);
            fast = self.or(fast, all);
        }
        let bad = self.not(fine);
        self.mend(fast, bad, x, y, POW)
    }
    fn sin_cos(&mut self, x: V, cosine: bool) -> V {
        let sign = self.f(-0.0);
        let a = self.and_not(x, sign);
        let j = self.times(a, 1.273_239_544_735_16);
        let j = self.one(P::Cut, j);
        let (one, even, four, two) = (self.i(1), self.i(!1), self.i(4), self.i(2));
        let j = self.two(P::Add, j, one);
        let mut j = self.and(j, even);
        let n = self.one(P::IntToFloat, j);
        let flip = if cosine {
            j = self.two(P::Sub, j, two);
            let t = self.and_not(four, j);
            self.shift(P::Shl, t, 29)
        } else {
            let t = self.and(j, four);
            let t = self.shift(P::Shl, t, 29);
            let s = self.and(x, sign);
            self.xor(s, t)
        };
        let zero = self.i(0);
        let t = self.and(j, two);
        let sin_part = self.two(P::IEq, t, zero);
        let mut a = a;
        for k in [0.785_156_25, 2.418_756_484_985_351_562_5e-4, 3.774_894_977_445_941_08e-8] {
            let t = self.times(n, k);
            a = self.fsub(a, t);
        }
        let z = self.fmul(a, a);
        let c = self.polynomial(z, &[2.443_315_711_809_948e-5, -1.388_731_625_493_765e-3, 4.166_664_568_298_827e-2]);
        let c = self.fmul(c, z);
        let c = self.fmul(c, z);
        let t = self.times(z, 0.5);
        let c = self.fsub(c, t);
        let whole = self.f(1.0);
        let c = self.fadd(c, whole);
        let s = self.polynomial(z, &[-1.951_529_589_1e-4, 8.332_160_873_6e-3, -1.666_665_461_1e-1]);
        let s = self.fmul(s, z);
        let s = self.fmul(s, a);
        let s = self.fadd(s, a);
        let r = self.select(sin_part, s, c);
        self.xor(r, flip)
    }
    fn wave(&mut self, x: V, cosine: bool) -> V {
        let size = self.one(P::FAbs, x);
        let fine = self.at_most(size, 8192.0);
        let bad = self.not(fine);
        let inside = self.and_not(x, bad);
        let fast = self.sin_cos(inside, cosine);
        self.mend(fast, bad, x, NONE, if cosine { COS } else { SIN })
    }
    fn atan_fast(&mut self, x: V) -> V {
        let sign = self.f(-0.0);
        let a = self.and_not(x, sign);
        let far = self.more(a, 2.414_213_562_373_095);
        let mid = self.more(a, 0.414_213_562_373_095_0);
        let mid = self.and_not(mid, far);
        let (quarter, eighth) = (self.f(1.570_796_326_794_896_6), self.f(0.785_398_163_397_448_3));
        let (b0, b1) = (self.and(far, quarter), self.and(mid, eighth));
        let base = self.or(b0, b1);
        let (one, less) = (self.f(1.0), self.f(-1.0));
        let far_x = self.fdiv(less, a);
        let (down, up) = (self.fsub(a, one), self.fadd(a, one));
        let mid_x = self.fdiv(down, up);
        let near = self.or(far, mid);
        let (t0, t1, t2) = (self.and(far, far_x), self.and(mid, mid_x), self.and_not(a, near));
        let t = self.or(t1, t2);
        let a = self.or(t0, t);
        let z = self.fmul(a, a);
        let p = self.polynomial(z, &[8.053_744_495_38e-2, -1.387_768_560_32e-1, 1.997_771_064_78e-1, -3.333_294_915_39e-1]);
        let p = self.fmul(p, z);
        let p = self.fmul(p, a);
        let p = self.fadd(p, a);
        let r = self.fadd(base, p);
        let s = self.and(x, sign);
        self.or(r, s)
    }
    fn atan(&mut self, x: V) -> V {
        let size = self.one(P::FAbs, x);
        let fine = self.less(size, 3.402_823_47e+38);
        let bad = self.not(fine);
        let inside = self.and_not(x, bad);
        let fast = self.atan_fast(inside);
        self.mend(fast, bad, x, NONE, ATAN)
    }
    fn atan2(&mut self, y: V, x: V) -> V {
        let (ax, ay) = (self.one(P::FAbs, x), self.one(P::FAbs, y));
        let huge = 3.402_823_47e+38;
        let (lx, ly) = (self.at_most(ax, huge), self.at_most(ay, huge));
        let finite = self.and(lx, ly);
        let zero = self.f(0.0);
        let (nx, ny) = (self.two(P::FEq, x, zero), self.two(P::FEq, y, zero));
        let none = self.or(nx, ny);
        let ok = self.and_not(finite, none);
        let one = self.f(1.0);
        let sx = self.select(ok, x, one);
        let sy = self.and(ok, y);
        let q = self.fdiv(sy, sx);
        let r = self.atan_fast(q);
        let (sign, half) = (self.f(-0.0), self.f(3.141_592_653_589_79));
        let s = self.and(y, sign);
        let turn = self.or(half, s);
        let left = self.two(P::FGt, zero, x);
        let turn = self.and(left, turn);
        let r = self.fadd(r, turn);
        let bad = self.not(ok);
        self.mend(r, bad, y, x, ATAN2)
    }
    fn asin(&mut self, x: V) -> V {
        let sign = self.f(-0.0);
        let a = self.and_not(x, sign);
        let fine = self.at_most(a, 1.0);
        let bad = self.not(fine);
        let high = self.more(a, 0.5);
        let one = self.f(1.0);
        let t = self.fsub(one, a);
        let t = self.times(t, 0.5);
        let square = self.fmul(a, a);
        let z = self.select(high, t, square);
        // maxps with 0: 0 where z is no number.
        let zero = self.f(0.0);
        let above = self.two(P::FGt, z, zero);
        let v = self.and(above, z);
        let v = self.one(P::FSqrt, v);
        let v = self.select(high, v, a);
        let p = self.polynomial(z, &[4.216_319_904_8e-2, 2.418_131_104_9e-2, 4.547_002_599_8e-2, 7.495_300_268_6e-2, 1.666_675_242_2e-1]);
        let p = self.fmul(p, z);
        let p = self.fmul(p, v);
        let r = self.fadd(p, v);
        let twice = self.fadd(r, r);
        let quarter = self.f(1.570_796_326_794_896_6);
        let t = self.fsub(quarter, twice);
        let r = self.select(high, t, r);
        let s = self.and(x, sign);
        let r = self.or(r, s);
        self.mend(r, bad, x, NONE, ASIN)
    }

    // ---- pictures ----
    /// The four channels of the pixels at whole places; nothing beyond the picture.
    pub(super) fn texel(&mut self, picture: u32, x: V, y: V) -> [V; 4] {
        if self.whole || self.has == Has::Steps {
            return std::array::from_fn(|k| self.put(P::Texel, [x, y, NONE, NONE], picture * 4 + k as u32));
        }
        let place = |w: &mut Self, k: u32| w.from(Number::Picture(picture, k));
        let (left, top, wide, high, stride) = (place(self, 0), place(self, 1), place(self, 2), place(self, 3), place(self, 4));
        let (px, py) = (self.isub(x, left), self.isub(y, top));
        let (ox, oy) = (self.two(P::UGe, px, wide), self.two(P::UGe, py, high));
        let (px, py) = (self.and_not(px, ox), self.and_not(py, oy));
        let across = self.shift(P::Shl, px, 4);
        let mut q = [NONE; 4];
        if self.has == Has::Arm {
            let (lo, hi) = (self.two(P::WideLo, py, stride), self.two(P::WideHi, py, stride));
            let (lo, hi) = (self.two(P::AddWideLo, lo, across), self.two(P::AddWideHi, hi, across));
            for (k, q) in q.iter_mut().enumerate() {
                let from = if k < 2 { lo } else { hi };
                *q = self.put(P::Pixel, [from, NONE, NONE, NONE], picture * 2 + (k as u32 & 1));
            }
        } else {
            // (No picture that is run on has an offset beyond 32 bits.)
            let down = self.two(P::Mul, py, stride);
            let at = self.two(P::Add, down, across);
            let last = self.one(P::High, at);
            for (k, q) in q.iter_mut().enumerate() {
                *q = self.put(P::Pixels, [at, last, NONE, NONE], picture * 4 + k as u32);
            }
        }
        let out = self.turned(q);
        let outside = self.or(ox, oy);
        out.map(|v| self.and_not(v, outside))
    }
    /// Four pixels as four of each channel, and the other way round.
    pub(super) fn turned(&mut self, q: [V; 4]) -> [V; 4] {
        let (a, b) = (self.two(P::ZipLo, q[0], q[2]), self.two(P::ZipHi, q[0], q[2]));
        let (c, d) = (self.two(P::ZipLo, q[1], q[3]), self.two(P::ZipHi, q[1], q[3]));
        [self.two(P::ZipLo, a, c), self.two(P::ZipHi, a, c), self.two(P::ZipLo, b, d), self.two(P::ZipHi, b, d)]
    }
    /// The same of pixels as they lie in a row of them (`P::Flat`).
    pub(super) fn turned_flat(&mut self, q: [V; 4]) -> [V; 4] {
        if self.has != Has::X86 {
            return self.turned(q);
        }
        let [a, b, c, d] = q;
        let q = [self.two(P::Lower, a, c), self.two(P::Upper, a, c), self.two(P::Lower, b, d), self.two(P::Upper, b, d)];
        self.turned(q)
    }
    /// Between the four nearest, held to the raster's edge.
    fn texture(&mut self, picture: u32, x: V, y: V) -> [V; 4] {
        let (half, one, zero, less) = (self.f(0.5), self.f(1.0), self.i(0), self.f(-1.0));
        let mut wrong = zero;
        let (mut whole, mut part) = ([[NONE; 2]; 2], [NONE; 2]);
        for (k, at) in [x, y].into_iter().enumerate() {
            let (size, last) = (self.from(Number::Picture(picture, 5 + k as u32)), self.from(Number::Picture(picture, 7 + k as u32)));
            let v = self.fmul(at, size);
            let v = self.fsub(v, half);
            let number = self.two(P::FEq, v, v);
            let none = self.not(number);
            wrong = self.or(wrong, none);
            // (No number stays none, and is left out below.)
            let c = self.fmax(v, less);
            let c = self.fmin(c, size);
            let floor = self.one(P::Floor, c);
            part[k] = self.fsub(c, floor);
            let first = self.one(P::Cut, floor);
            let next = self.i(1);
            let second = self.two(P::Add, first, next);
            for (n, at) in [first, second].into_iter().enumerate() {
                let t = self.two(P::SMax, at, zero);
                whole[k][n] = self.two(P::SMin, t, last);
            }
        }
        let c = [
            self.texel(picture, whole[0][0], whole[1][0]),
            self.texel(picture, whole[0][1], whole[1][0]),
            self.texel(picture, whole[0][0], whole[1][1]),
            self.texel(picture, whole[0][1], whole[1][1]),
        ];
        let (rx, ry) = (self.fsub(one, part[0]), self.fsub(one, part[1]));
        let mut out = [NONE; 4];
        for (k, out) in out.iter_mut().enumerate() {
            let mut line = [NONE; 2];
            for (n, line) in line.iter_mut().enumerate() {
                let (a, b) = (self.fmul(c[n * 2][k], rx), self.fmul(c[n * 2 + 1][k], part[0]));
                *line = self.fadd(a, b);
            }
            let (a, b) = (self.fmul(line[0], ry), self.fmul(line[1], part[1]));
            let v = self.fadd(a, b);
            *out = self.and_not(v, wrong);
        }
        out
    }

    // ---- whole numbers ----
    pub(super) fn iadd(&mut self, a: V, b: V) -> V {
        match (self.is(a, 0), self.is(b, 0)) {
            (_, true) => a,
            (true, _) => b,
            _ => self.two(P::Add, a, b),
        }
    }
    pub(super) fn isub(&mut self, a: V, b: V) -> V {
        if self.is(b, 0) {
            return a;
        }
        self.two(P::Sub, a, b)
    }
    pub(super) fn imul(&mut self, a: V, b: V) -> V {
        match (self.is(a, 1), self.is(b, 1)) {
            (_, true) => a,
            (true, _) => b,
            _ => self.two(P::Mul, a, b),
        }
    }
    fn shifted(&mut self, op: Op, a: V, b: V) -> V {
        if let Some(by) = self.constant(b) {
            return match op {
                Op::ISHL if by < 32 => self.shift(P::Shl, a, by),
                Op::USHR if by < 32 => self.shift(P::Shr, a, by),
                Op::ISHR => self.shift(P::Sar, a, by.min(31)),
                _ => self.i(0),
            };
        }
        if self.has != Has::Arm {
            let op = match op {
                Op::ISHL => P::LeftBy,
                Op::ISHR => P::ArithmeticBy,
                _ => P::RightBy,
            };
            return self.two(op, a, b);
        }
        let most = self.i(32);
        let by = self.two(P::UMin, b, most);
        if op == Op::ISHL {
            return self.two(P::ShlBy, a, by);
        }
        let zero = self.i(0);
        let back = self.two(P::Sub, zero, by);
        self.two(if op == Op::ISHR { P::SarBy } else { P::ShlBy }, a, back)
    }

    fn clamp(&mut self, x: V, lo: V, hi: V) -> V {
        let v = self.fmax(x, lo);
        self.fmin(v, hi)
    }

    #[allow(clippy::too_many_lines)]
    fn instruction(&mut self, i: &Ins) -> Option<()> {
        let n = super::super::special::operands(i.op);
        match i.op {
            Op::UVALUE | Op::HOST => return None, // the prologue's
            Op::GATHER => {
                if i.c > MOST_LISTED {
                    return None;
                }
                let at = self.read(i.a);
                let p = self.p;
                let list = &p.lists[i.e as usize..(i.e + i.c) as usize];
                let mut v = self.read(list[0]);
                for (k, &r) in list.iter().enumerate().skip(1) {
                    let (k, x) = (self.i(k as i32), self.read(r));
                    let from = self.two(P::IGe, at, k);
                    v = self.select(from, x, v);
                }
                self.write(i.d, v);
                return Some(());
            }
            Op::SCATTER => {
                if i.c > MOST_LISTED {
                    return None;
                }
                let (at, v) = (self.read(i.a), self.read(i.b));
                let running = self.running()?;
                let p = self.p;
                let list = &p.lists[i.e as usize..(i.e + i.c) as usize];
                let last = list.len() - 1;
                for (k, &r) in list.iter().enumerate() {
                    let old = self.read(r);
                    let here = self.i(k as i32);
                    let hit = match (k == 0, k == last) {
                        (true, true) => running,
                        (true, false) => self.two(P::IGe, here, at),
                        (false, true) => self.two(P::IGe, at, here),
                        _ => self.two(P::IEq, at, here),
                    };
                    let hit = self.and(running, hit);
                    let new = self.select(hit, v, old);
                    self.write(r, new);
                }
                return Some(());
            }
            Op::TEXEL | Op::TEXTURE => {
                let (x, y) = (self.read(i.a), self.read(i.b));
                let out = match i.op {
                    Op::TEXEL => self.texel(i.c as u32, x, y),
                    // (Written out where it may turn out to read one pixel after another.)
                    _ if self.has == Has::Steps && !self.whole => std::array::from_fn(|k| self.put(P::Texture, [x, y, NONE, NONE], i.c as u32 * 4 + k as u32)),
                    _ => self.texture(i.c as u32, x, y),
                };
                for k in 0..4 {
                    self.write(self.p.lists[i.e as usize + k], out[k]);
                }
                return Some(());
            }
            Op::STORE => {
                let (new, old) = (self.read(i.a), self.read(i.d));
                let running = self.running()?;
                let v = self.select(running, new, old);
                self.write(i.d, v);
                return Some(());
            }
            _ => {}
        }
        let a = self.read(i.a);
        let b = if n > 1 { self.read(i.b) } else { NONE };
        let c = if n > 2 { self.read(i.c) } else { NONE };
        if let Some((op, which)) = in_one(i.op).filter(|_| self.has == Has::Steps) {
            let v = self.put(op, [a, b, c, NONE], which);
            self.write(i.d, v);
            return Some(());
        }
        let v = match i.op {
            Op::MOV => a,
            Op::SEL => {
                let m = self.mask(a);
                self.select(m, b, c)
            }
            Op::FADD => self.fadd(a, b),
            Op::FSUB => self.fsub(a, b),
            Op::FMUL => self.fmul(a, b),
            Op::FDIV => self.fdiv(a, b),
            Op::FNEG => self.one(P::FNeg, a),
            Op::FMIN => self.fmin(a, b),
            Op::FMAX => self.fmax(a, b),
            Op::FABS => self.one(P::FAbs, a),
            Op::FSIGN => {
                let (zero, one, less) = (self.i(0), self.f(1.0), self.f(-1.0));
                let (up, down) = (self.two(P::FGt, a, zero), self.two(P::FGt, zero, a));
                let (up, down) = (self.and(up, one), self.and(down, less));
                self.or(up, down)
            }
            Op::FFLOOR => self.one(P::Floor, a),
            Op::FCEIL => self.one(P::Ceil, a),
            Op::FFRACT => {
                let f = self.one(P::Floor, a);
                self.fsub(a, f)
            }
            Op::FTRUNC => self.one(P::Trunc, a),
            Op::FROUND => self.one(P::Round, a),
            Op::FROUNDEVEN => self.one(P::RoundEven, a),
            Op::FSQRT => self.one(P::FSqrt, a),
            Op::FINVSQRT => {
                let (one, r) = (self.f(1.0), self.one(P::FSqrt, a));
                self.fdiv(one, r)
            }
            Op::FSIN => self.wave(a, false),
            Op::FCOS => self.wave(a, true),
            Op::FATAN => self.atan(a),
            Op::FATAN2 => self.atan2(a, b),
            Op::FASIN => self.asin(a),
            Op::FEXP => self.exp(a),
            Op::FLOG => self.log(a),
            Op::FPOW => self.pow(a, b),
            Op::FTAN | Op::FACOS | Op::FSINH | Op::FCOSH | Op::FTANH | Op::FASINH | Op::FACOSH | Op::FATANH | Op::FEXP2 | Op::FLOG2 => {
                let which = match i.op {
                    Op::FTAN => 8,
                    Op::FACOS => 9,
                    Op::FSINH => 10,
                    Op::FCOSH => 11,
                    Op::FTANH => 12,
                    Op::FASINH => 13,
                    Op::FACOSH => 14,
                    Op::FATANH => 15,
                    Op::FEXP2 => 16,
                    _ => 17,
                };
                self.put(P::Library, [a, NONE, NONE, NONE], which)
            }
            Op::FMOD => {
                let q = self.fdiv(a, b);
                let q = self.one(P::Floor, q);
                let t = self.fmul(b, q);
                self.fsub(a, t)
            }
            Op::FSTEP => {
                let (one, under) = (self.f(1.0), self.two(P::FGt, a, b));
                self.and_not(one, under)
            }
            Op::FMIX => {
                let one = self.f(1.0);
                let rest = self.fsub(one, c);
                let (x, y) = (self.fmul(a, rest), self.fmul(b, c));
                self.fadd(x, y)
            }
            Op::FCLAMP => self.clamp(a, b, c),
            Op::FSMOOTH => {
                let (zero, one, two, three) = (self.f(0.0), self.f(1.0), self.f(2.0), self.f(3.0));
                let (up, wide) = (self.fsub(c, a), self.fsub(b, a));
                let t = self.fdiv(up, wide);
                let t = self.clamp(t, zero, one);
                let square = self.fmul(t, t);
                let twice = self.fmul(two, t);
                let rest = self.fsub(three, twice);
                self.fmul(square, rest)
            }
            Op::FISNAN => {
                let m = self.two(P::FEq, a, a);
                let m = self.not(m);
                self.truth(m)
            }
            Op::FISINF => {
                let (size, infinity) = (self.one(P::FAbs, a), self.f(f32::INFINITY));
                let m = self.two(P::FEq, size, infinity);
                self.truth(m)
            }
            Op::FLT => self.compared(P::FGt, b, a),
            Op::FLE => self.compared(P::FGe, b, a),
            Op::FGT => self.compared(P::FGt, a, b),
            Op::FGE => self.compared(P::FGe, a, b),
            Op::FEQ => self.compared(P::FEq, a, b),
            Op::FNE => {
                let m = self.two(P::FEq, a, b);
                let m = self.not(m);
                self.truth(m)
            }
            Op::IADD => self.iadd(a, b),
            Op::ISUB => self.isub(a, b),
            Op::IMUL => self.imul(a, b),
            Op::IDIV | Op::UDIV => {
                let zero = self.i(0);
                let none = self.two(P::IEq, b, zero);
                if i.op == Op::UDIV {
                    let (all, q) = (self.i(-1), self.two(P::DivU, a, b));
                    self.select(none, all, q)
                } else {
                    let (low, high) = (self.i(i32::MIN), self.i(i32::MAX));
                    let under = self.two(P::IGt, zero, a);
                    let end = self.select(under, low, high);
                    let q = self.two(P::DivS, a, b);
                    self.select(none, end, q)
                }
            }
            // By 0 the quotient is 0 here: what is left is a, as it should be.
            Op::IMOD | Op::UMOD => {
                let q = self.two(if i.op == Op::IMOD { P::DivS } else { P::DivU }, a, b);
                let t = self.two(P::Mul, q, b);
                self.two(P::Sub, a, t)
            }
            Op::INEG => {
                let zero = self.i(0);
                self.two(P::Sub, zero, a)
            }
            Op::IABS => self.one(P::Abs, a),
            Op::ISIGN => {
                let zero = self.i(0);
                let (up, down) = (self.two(P::IGt, a, zero), self.shift(P::Sar, a, 31));
                let up = self.truth(up);
                self.or(up, down)
            }
            Op::IMIN => self.two(P::SMin, a, b),
            Op::IMAX => self.two(P::SMax, a, b),
            Op::ICLAMP => {
                let m = self.two(P::SMax, a, b);
                self.two(P::SMin, m, c)
            }
            Op::UMIN => self.two(P::UMin, a, b),
            Op::UMAX => self.two(P::UMax, a, b),
            Op::UCLAMP => {
                let m = self.two(P::UMax, a, b);
                self.two(P::UMin, m, c)
            }
            Op::IAND | Op::IOR | Op::IXOR => {
                let truths = self.is_truth(a) && self.is_truth(b);
                let (x, y) = if truths { (self.mask(a), self.mask(b)) } else { (a, b) };
                let v = match i.op {
                    Op::IAND => self.and(x, y),
                    Op::IOR => self.or(x, y),
                    _ => self.xor(x, y),
                };
                if truths { self.truth(v) } else { v }
            }
            Op::INOT => self.not(a),
            Op::ISHL | Op::ISHR | Op::USHR => self.shifted(i.op, a, b),
            Op::ILT => self.compared(P::IGt, b, a),
            Op::ILE => self.compared(P::IGe, b, a),
            Op::IGT => self.compared(P::IGt, a, b),
            Op::IGE => self.compared(P::IGe, a, b),
            Op::IEQ => self.compared(P::IEq, a, b),
            Op::INE => {
                let m = self.two(P::IEq, a, b);
                let m = self.not(m);
                self.truth(m)
            }
            Op::ULT => self.compared(P::UGt, b, a),
            Op::ULE => self.compared(P::UGe, b, a),
            Op::UGT => self.compared(P::UGt, a, b),
            Op::UGE => self.compared(P::UGe, a, b),
            Op::BNOT => {
                let m = self.mask(a);
                let m = self.not(m);
                self.truth(m)
            }
            Op::I2F => {
                if self.def(a).op == P::Bool {
                    let (m, one) = (self.def(a).a[0], self.f(1.0));
                    self.and(m, one)
                } else {
                    self.one(P::IntToFloat, a)
                }
            }
            Op::U2F => self.one(P::UintToFloat, a),
            Op::F2I => self.one(P::FloatToInt, a),
            Op::F2U => self.one(P::FloatToUint, a),
            Op::F2B => {
                let zero = self.f(0.0);
                let m = self.two(P::FEq, a, zero);
                let m = self.not(m);
                self.truth(m)
            }
            Op::I2B => {
                let m = self.mask(a);
                self.truth(m)
            }
            Op::UGATHER => {
                let most = self.from(Number::Most(i.b));
                let inside = self.two(P::UGt, most, a);
                let at = self.and(a, inside);
                let v = self.one(P::Value, at);
                self.and(v, inside)
            }
            Op::STORE | Op::GATHER | Op::SCATTER | Op::UVALUE | Op::HOST | Op::TEXEL | Op::TEXTURE => return None,
        };
        self.write(i.d, v);
        Some(())
    }
    fn compared(&mut self, op: P, a: V, b: V) -> V {
        let m = self.two(op, a, b);
        self.truth(m)
    }
}
