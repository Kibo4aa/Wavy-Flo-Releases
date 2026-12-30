//! The instructions of an ARM processor of 64 bits (a Mac's, a phone's), as words: only
//! such as the first of them already had.
//!
//! What each piece is given: x0 the homes of the first four pixels, x1 the
//! pool, x2 which pixels run, x3 what is asked beside (`Beside`), x4 how many
//! times four pixels, x5 the slots. Its own: x6 and x7 the pictures, x8
//! values[], x11 whether the groups have been worked out before, x12 how far
//! the homes of the next four lie, x19 where the rows it goes along begin and
//! x20 the one it is at; x9, x10 and x13 to x17 between two instructions, and
//! v30 and v31. (x18 is the system's.)

use super::emit::emit;
use super::maker::{answer, asked, Beside, Code, From, Given, Has, Instructs, Maker, Place};
use super::memory::Instructions;
use super::plan::Plan;
use super::values::{Piece, P};
use std::ffi::c_void;

pub struct Arm {
    words: Vec<u32>,
    /// Where in `words` a jump waits for the place it goes to.
    skips: Vec<usize>,
    mends: Vec<Mend>,
    /// Where the way to the library begins, for the pieces after it.
    library: Option<usize>,
    waiting: Vec<usize>,
    top: usize,
    /// The row x20 is at.
    near: Option<u32>,
    /// How many times four pixels it goes through at once.
    wide: u32,
}

struct Mend {
    from: usize,
    back: usize,
    what: u32,
}

const X_HOMES: u32 = 0;
const X_POOL: u32 = 1;
const X_MASK: u32 = 2;
const X_BESIDE: u32 = 3;
const X_COUNT: u32 = 4;
const X_SLOTS: u32 = 5;
const X_PICTURES: u32 = 6;
const X_VALUES: u32 = 8;
const X_BEFORE: u32 = 11;
const X_STRIDE: u32 = 12;
const X_ROWS: u32 = 19;
const X_NEAR: u32 = 20;
const LINK: u32 = 30;

type PieceFn = unsafe extern "C" fn(*mut u32, *const u32, *const u32, *const Beside, usize, *mut u32);

/// What `finish` calls: the registers lie saved one after another.
unsafe extern "C" fn library(saved: *mut [f32; 4], what: u32) {
    answer(saved, what);
}

const fn three(base: u32, d: u8, a: u8, b: u8) -> u32 {
    base | (b as u32) << 16 | (a as u32) << 5 | d as u32
}
const fn two(base: u32, d: u8, a: u8) -> u32 {
    base | (a as u32) << 5 | d as u32
}

impl Arm {
    fn w(&mut self, word: u32) {
        self.words.push(word);
    }

    fn at(p: Place) -> (u32, u32) {
        match p {
            Place::Pool(k) => (X_POOL, k),
            Place::Home(k) => (X_HOMES, k),
            Place::Mask => (X_MASK, 0),
            Place::Slot(k) => (X_SLOTS, k),
            Place::Near(k) | Place::Flat(k) => (X_NEAR, k & 7),
            Place::Plane(k) => (X_NEAR, k & 1),
        }
    }
    /// x20 is where the next pixels or numbers of a row lie; for `LANES`
    /// numbers alone where the row begins, whether these are such.
    fn row(&mut self, p: Place) -> bool {
        let Some((row, _)) = p.along() else { return false };
        let (plane, alone) = (matches!(p, Place::Plane(_)), self.wide == 1);
        if self.near != Some(row) {
            self.near = Some(row);
            self.w(0xF940_0000 | row << 10 | X_ROWS << 5 | X_NEAR); // ldr x20, [x19, row * 8]
            if !(plane && alone) {
                // add x20, x20, x2, lsl #2 (of numbers: x2)
                self.w(0x8B00_0000 | X_MASK << 16 | if plane { 0 } else { 2 << 10 } | X_NEAR << 5 | X_NEAR);
            }
        }
        plane && alone
    }
    fn copy(&mut self, d: u8, s: u8) {
        if d != s {
            self.w(three(0x4EA0_1C00, d, s, s));
        }
    }
    fn number(&mut self, x: u32, v: u32) {
        self.w(0x5280_0000 | (v & 0xFFFF) << 5 | x);
        if v >> 16 != 0 {
            self.w(0x72A0_0000 | (v >> 16) << 5 | x);
        }
    }
    /// The library, with every register as it was but the one it answers in.
    fn ask(&mut self, what: u32) {
        self.number(9, what);
        self.waiting.push(self.words.len());
        self.w(0x9400_0000); // bl
    }
}

impl Maker for Arm {
    const LANES: usize = 4;
    const AT_HAND: usize = Self::REGISTERS - Self::STANDING;
    const HAS: Has = Has::Arm;

    fn new() -> Arm {
        Arm { words: Vec::new(), skips: Vec::new(), mends: Vec::new(), library: None, waiting: Vec::new(), top: 0, near: None, wide: 1 }
    }
    fn usable() -> bool {
        #[cfg(target_os = "android")]
        return Instructions::allowed();
        #[cfg(not(target_os = "android"))]
        true
    }
    fn library() -> *const c_void {
        library as unsafe extern "C" fn(*mut [f32; 4], u32) as *const c_void
    }
    unsafe fn go(code: &Code, at: usize, g: Given) {
        let piece: PieceFn = std::mem::transmute(code.own().at(at));
        piece(g.homes, g.pool, g.mask, g.beside, g.count, g.slots);
    }
    fn piece(&mut self, piece: &Piece, plan: &Plan, homes: u32, wide: u32) -> Option<(usize, u32)> {
        emit(self, piece, plan, homes, wide)
    }
    fn finish(mut self) -> Option<Code> {
        self.library_too();
        let bytes: Vec<u8> = self.words.iter().flat_map(|w| w.to_le_bytes()).collect();
        Instructions::new(&bytes).map(Code::Own)
    }
}

impl Instructs for Arm {
    /// v0 to v29.
    const REGISTERS: usize = 30;
    const STANDING: usize = 7;
    const ROOM: usize = 14;

    fn reaches(k: u32) -> bool {
        k < 4096
    }
    fn load(&mut self, d: u8, p: Place) {
        if self.row(p) {
            self.w(0x3CE0_6800 | X_MASK << 16 | X_NEAR << 5 | u32::from(d)); // ldr q, [x20, x2]
            return;
        }
        let (x, k) = Self::at(p);
        self.w(0x3DC0_0000 | k << 10 | x << 5 | u32::from(d));
    }
    fn store(&mut self, s: u8, p: Place) {
        if self.row(p) {
            self.w(0x3CA0_6800 | X_MASK << 16 | X_NEAR << 5 | u32::from(s)); // str q, [x20, x2]
            return;
        }
        let (x, k) = Self::at(p);
        self.w(0x3D80_0000 | k << 10 | x << 5 | u32::from(s));
    }

    fn begin(&mut self, homes: u32, wide: u32) -> usize {
        let start = self.words.len();
        self.wide = wide;
        // stp x29, x30, [sp, #-96]!; the low halves of v8 to v15 are the caller's.
        self.w(0xA9BA_7BFD);
        self.w(0xA905_0000 | X_NEAR << 10 | 31 << 5 | X_ROWS); // stp x19, x20, [sp, #80]
        for (k, r) in [(1u32, 8u32), (2, 10), (3, 12), (4, 14)] {
            self.w(0x6D00_0000 | (k * 2) << 15 | (r + 1) << 10 | 31 << 5 | r);
        }
        self.w(0xA940_0000 | (X_PICTURES + 1) << 10 | X_BESIDE << 5 | X_PICTURES); // ldp x6, x7, [x3]
        self.w(0xF940_0000 | 2 << 10 | X_BESIDE << 5 | X_VALUES); // ldr x8, [x3, #16]
        self.w(0xF940_0000 | 4 << 10 | X_BESIDE << 5 | X_ROWS); // ldr x19, [x3, #32]
        self.number(X_STRIDE, homes * 16);
        self.w(0x5280_0000 | X_BEFORE); // mov w11, #0
        start * 4
    }
    fn turn(&mut self) {
        self.top = self.words.len();
        self.near = None;
    }
    fn end(&mut self) -> bool {
        // (The jumps within a piece reach 2^18 instructions.)
        if self.words.len() - self.top > 1 << 17 {
            return false;
        }
        self.w(0x8B00_0000 | X_STRIDE << 16 | X_HOMES << 5 | X_HOMES);
        self.w(0x9100_0000 | (16 * self.wide) << 10 | X_MASK << 5 | X_MASK);
        self.w(0x1280_0000 | X_BEFORE); // mov w11, #-1
        self.w(0xF100_0000 | 1 << 10 | X_COUNT << 5 | X_COUNT); // subs x4, x4, #1
        let back = self.top as i64 - self.words.len() as i64;
        self.w(0x5400_0000 | ((back as u32) & 0x7FFFF) << 5 | 1); // b.ne
        for (k, r) in [(1u32, 8u32), (2, 10), (3, 12), (4, 14)] {
            self.w(0x6D40_0000 | (k * 2) << 15 | (r + 1) << 10 | 31 << 5 | r);
        }
        self.w(0xA945_0000 | X_NEAR << 10 | 31 << 5 | X_ROWS); // ldp x19, x20, [sp, #80]
        self.w(0xA8C6_7BFD); // ldp x29, x30, [sp], #96
        self.w(0xD65F_03C0); // ret
        for m in std::mem::take(&mut self.mends) {
            let here = self.words.len();
            self.words[m.from] |= (((here - m.from) as u32) & 0x7FFFF) << 5;
            self.ask(m.what);
            let back = m.back as i64 - self.words.len() as i64;
            self.w(0x1400_0000 | (back as u32) & 0x3FF_FFFF);
        }
        true
    }
    fn compare(&mut self, first: bool, r: u8, slot: u32) {
        let t = if first { 30 } else { 31 };
        self.load(t, Place::Slot(slot));
        self.w(three(0x6EA0_8C00, t, t, r)); // cmeq
        if !first {
            self.w(three(0x4E20_1C00, 30, 30, 31)); // and
        }
    }
    fn group(&mut self, compared: bool) {
        if compared {
            self.w(two(0x6EB1_A800, 30, 30)); // uminv s30, v30.4s
            self.w(0x1E26_0000 | 30 << 5 | 9); // fmov w9, s30
            self.w(0x0A00_0000 | X_BEFORE << 16 | 9 << 5 | 9); // and w9, w9, w11
        }
        self.skips.push(self.words.len());
        self.w(0x3500_0000 | if compared { 9 } else { X_BEFORE }); // cbnz
        self.near = None;
    }
    fn done(&mut self) {
        self.near = None;
        if let Some(from) = self.skips.pop() {
            let to = self.words.len();
            self.words[from] |= (((to - from) as u32) & 0x7FFFF) << 5;
        }
    }

    fn apart(op: P) -> bool {
        matches!(op, P::Mend | P::Library)
    }
    fn may_lie(_: P) -> u32 {
        0
    }
    fn put(&mut self, op: P, d: u8, from: [From; 4], imm: u32) {
        let [a, b, c, y] = from.map(|f| if let From::Register(r) = f { r } else { 99 });
        let t = |base: u32| three(base, d, a, b);
        let o = |base: u32| two(base, d, a);
        let word = match op {
            P::FAdd => t(0x4E20_D400),
            P::FSub => t(0x4EA0_D400),
            P::FMul => t(0x6E20_DC00),
            P::FDiv => t(0x6E20_FC00),
            P::FSqrt => o(0x6EA1_F800),
            P::FAbs => o(0x4EA0_F800),
            P::FNeg => o(0x6EA0_F800),
            P::Floor => o(0x4E21_9800),
            P::Ceil => o(0x4EA1_8800),
            P::Trunc => o(0x4EA1_9800),
            P::Round => o(0x6E21_8800),
            P::RoundEven => o(0x4E21_8800),
            P::FEq => t(0x4E20_E400),
            P::FGe => t(0x6E20_E400),
            P::FGt => t(0x6EA0_E400),
            P::IEq => t(0x6EA0_8C00),
            P::IGe => t(0x4EA0_3C00),
            P::IGt => t(0x4EA0_3400),
            P::UGe => t(0x6EA0_3C00),
            P::UGt => t(0x6EA0_3400),
            P::Add => t(0x4EA0_8400),
            P::Sub => t(0x6EA0_8400),
            P::Mul => t(0x4EA0_9C00),
            P::Abs => o(0x4EA0_B800),
            P::SMin => t(0x4EA0_6C00),
            P::SMax => t(0x4EA0_6400),
            P::UMin => t(0x6EA0_6C00),
            P::UMax => t(0x6EA0_6400),
            P::And => t(0x4E20_1C00),
            P::AndNot => t(0x4E60_1C00),
            P::Or => t(0x4EA0_1C00),
            P::Xor => t(0x6E20_1C00),
            P::Not => o(0x6E20_5800),
            P::Shl => o(0x4F00_5400 | (32 + imm) << 16),
            P::Shr => o(0x6F00_0400 | (64 - imm) << 16),
            P::Sar => o(0x4F00_0400 | (64 - imm) << 16),
            P::ShlBy => t(0x6EA0_4400),
            P::SarBy => t(0x4EA0_4400),
            P::IntToFloat => o(0x4E21_D800),
            P::UintToFloat => o(0x6E21_D800),
            P::FloatToInt | P::Cut => o(0x4EA1_B800),
            P::FloatToUint => o(0x6EA1_B800),
            P::Bool => o(0x6F00_0400 | (64 - 31) << 16),
            P::ZipLo => t(0x4E80_3800),
            P::ZipHi => t(0x4E80_7800),
            P::WideLo => t(0x2EA0_C000),
            P::WideHi => t(0x6EA0_C000),
            P::AddWideLo => t(0x2EA0_1000),
            P::AddWideHi => t(0x6EA0_1000),
            P::Select => {
                // a = the mask, b where set, c where not: whichever of the
                // three the answer may take the place of.
                if d == a {
                    three(0x6E60_1C00, d, b, c) // bsl
                } else if d == c {
                    three(0x6EA0_1C00, d, b, a) // bit
                } else if d == b {
                    three(0x6EE0_1C00, d, c, a) // bif
                } else {
                    self.copy(d, a);
                    three(0x6E60_1C00, d, b, c)
                }
            }
            P::Pixel => {
                let lane = imm & 1;
                self.w(0x4E08_3C00 | lane << 20 | u32::from(a) << 5 | 9); // umov x9, a.d[lane]
                0x3CE0_6800 | 9 << 16 | (X_PICTURES + (imm >> 1)) << 5 | u32::from(d) // ldr q, [picture, x9]
            }
            P::Value => {
                for (lane, x) in [9u32, 10, 13, 14].into_iter().enumerate() {
                    self.w(0x0E04_3C00 | (lane as u32) << 19 | u32::from(a) << 5 | x); // umov w, a.s[lane]
                    self.w(0x8B20_4800 | x << 16 | X_VALUES << 5 | x); // add x, x8, w, uxtw #2
                }
                self.w(0xBD40_0000 | 9 << 5 | u32::from(d)); // ldr s, [x9]
                self.w(0x0D40_9000 | 10 << 5 | u32::from(d)); // ld1 {d.s}[1], [x10]
                self.w(0x4D40_8000 | 13 << 5 | u32::from(d)); // ... [2]
                0x4D40_9000 | 14 << 5 | u32::from(d) // ... [3]
            }
            P::DivS | P::DivU => {
                let (xs, ys) = ([9u32, 10, 13, 14], [15u32, 16, 17]);
                let div = if op == P::DivS { 0x1AC0_0C00 } else { 0x1AC0_0800 };
                // The four of a, then b's one after the other: four of each
                // is a register more than there is.
                for (lane, x) in xs.into_iter().enumerate() {
                    self.w(0x0E04_3C00 | (lane as u32) << 19 | u32::from(a) << 5 | x);
                }
                for (lane, x) in xs.into_iter().enumerate() {
                    self.w(0x0E04_3C00 | (lane as u32) << 19 | u32::from(b) << 5 | ys[0]);
                    self.w(div | ys[0] << 16 | x << 5 | x);
                }
                self.w(0x4E04_0C00 | xs[0] << 5 | u32::from(d)); // dup d.4s, w
                for (lane, x) in xs.into_iter().enumerate().skip(1) {
                    self.w(0x4E04_1C00 | (lane as u32) << 19 | x << 5 | u32::from(d)); // ins d.s[lane], w
                }
                return;
            }
            P::Mend => {
                // r: the fast one, the mask of the lanes to mend, x and y.
                self.copy(d, a);
                self.w(two(0x6EB0_A800, 31, b)); // umaxv s31, b.4s
                self.w(0x1E26_0000 | 31 << 5 | 9); // fmov w9, s31
                let from = self.words.len();
                self.w(0x3500_0000 | 9); // cbnz
                let what = asked(d, c, if y > 31 { c } else { y }, b, imm);
                self.mends.push(Mend { from, back: from + 1, what });
                return;
            }
            P::Library => {
                self.ask(asked(d, a, a, 31, imm));
                return;
            }
            P::Pool | P::Home | P::Mask | P::Near | P::Flat | P::Plane | P::Texel => unreachable!("fetched, not worked out"),
            P::LeftBy | P::RightBy | P::ArithmeticBy | P::FMin | P::FMax | P::High | P::Pixels | P::Lower | P::Upper => unreachable!("an x86's"),
            P::Texture | P::Mix | P::Clamp | P::Smooth | P::Edge | P::Rest | P::Part | P::Sign | P::Through => unreachable!("a step's"),
        };
        self.w(word);
    }
}

impl Arm {
    /// The way to the library, which every piece shares.
    fn library_too(&mut self) {
        if self.waiting.is_empty() {
            return;
        }
        let here = *self.library.insert(self.words.len());
        for at in std::mem::take(&mut self.waiting) {
            self.words[at] |= ((here - at) as u32) & 0x3FF_FFFF;
        }
        const ROOM: u32 = 112 + 512;
        self.w(0xD100_0000 | ROOM << 10 | 31 << 5 | 31); // sub sp, sp, #room
        let kept = [(0u32, 1u32), (2, 3), (4, 5), (6, 7), (8, 11), (12, LINK)];
        for (k, (a, b)) in kept.iter().enumerate() {
            self.w(0xA900_0000 | (k as u32 * 2) << 15 | b << 10 | 31 << 5 | a);
        }
        for k in 0..16u32 {
            self.w(0xAD00_0000 | (7 + 2 * k) << 15 | (2 * k + 1) << 10 | 31 << 5 | (2 * k));
        }
        self.w(0x9100_0000 | 112 << 10 | 31 << 5); // add x0, sp, #112
        self.w(0x2A00_03E0 | 9 << 16 | 1); // mov w1, w9
        self.w(0xF940_0000 | 3 << 10 | X_BESIDE << 5 | 9); // ldr x9, [x3, #24]
        self.w(0xD63F_0000 | 9 << 5); // blr x9
        for k in 0..16u32 {
            self.w(0xAD40_0000 | (7 + 2 * k) << 15 | (2 * k + 1) << 10 | 31 << 5 | (2 * k));
        }
        for (k, (a, b)) in kept.iter().enumerate() {
            self.w(0xA940_0000 | (k as u32 * 2) << 15 | b << 10 | 31 << 5 | a);
        }
        self.w(0x9100_0000 | ROOM << 10 | 31 << 5 | 31);
        self.w(0xD65F_03C0);
    }
}
