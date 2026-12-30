//! The instructions of an Intel or AMD processor of 64 bits with AVX2 (every
//! one since 2013 to 2015 but the smallest), as bytes: eight pixels at a time.
//!
//! What each piece is given (in the registers of the System V convention, on
//! Windows too): rdi the homes of the first eight pixels, rsi the pool, rdx
//! which pixels run (kept in rbp), rcx what is asked beside, r8 how many times
//! eight pixels, r9 the slots. Its own: r10 and r11 the pictures, ebx whether
//! the groups have been worked out before (a bit for each lane), r13 where the
//! rows it goes along begin and r12 the one it is at, rax and rdx between two
//! instructions, ymm14 and ymm15 as well, and 64 bytes at rsp.
//!
//! No multiply-and-add in one, though every such processor has it: that rounds
//! once where the machine rounds twice, and the picture would not be the same.

use super::emit::emit;
use super::maker::{asked, Code, From, Given, Has, Instructs, Maker, Place};
use super::memory::Instructions;
use super::plan::Plan;
#[cfg(target_arch = "x86_64")]
use super::maker::{answer, Beside};
use super::values::{Piece, P};
use std::ffi::c_void;

pub struct X86 {
    bytes: Vec<u8>,
    /// Where in `bytes` a jump's distance waits for the place it goes to.
    skips: Vec<usize>,
    mends: Vec<Mend>,
    waiting: Vec<usize>,
    /// Where the way through the next pixels begins.
    top: usize,
    /// How far on their homes lie, in bytes.
    far: u32,
    /// The row r12 is at.
    near: Option<u32>,
    /// How many times eight pixels it goes through at once.
    wide: u32,
}

struct Mend {
    from: usize,
    back: usize,
    what: u32,
}

const AX: u8 = 0;
const DX: u8 = 2;
const BX: u8 = 3;
const SP: u8 = 4;
const BP: u8 = 5;
const SI: u8 = 6;
const DI: u8 = 7;
const R9: u8 = 9;
const R10: u8 = 10;
const R12: u8 = 12;
/// Between two instructions.
const T: u8 = 14;
const U: u8 = 15;

/// What an instruction reads last: a register, memory at a distance from one,
/// or at one and another times 1, 2, 4 or 8 (and a distance).
#[derive(Clone, Copy)]
enum Rm {
    R(u8),
    M(u8, i32),
    X(u8, u8, u8),
    Y(u8, u8, u8, i32),
}
use Rm::{M, R, X, Y};

/// An instruction by its table (1: 0F, 2: 0F38, 3: 0F3A), what stands before
/// it (0: nothing, 1: 66, 2: F3, 3: F2) and its number there.
type Coded = (u8, u8, u8);

const MOVE: Coded = (1, 0, 0x10);
const PUT_AWAY: Coded = (1, 0, 0x11);
const COPY: Coded = (1, 0, 0x28);
const AND: Coded = (1, 0, 0x54);
const COMPARE: Coded = (1, 0, 0xC2);
const EQUAL: Coded = (1, 1, 0x76);
const BITS_OF: Coded = (1, 0, 0x50);
const TAKE_HALF: Coded = (3, 1, 0x19);
const PUT_HALF: Coded = (3, 1, 0x18);
const HALVES: Coded = (3, 1, 0x06);
const TAKE_ONE: Coded = (3, 1, 0x16);
const TAKE_FIRST: Coded = (1, 1, 0x7E);
const PUT_ONE: Coded = (3, 1, 0x21);
const FETCH_ONE: Coded = (1, 2, 0x10);
const CUT: Coded = (1, 2, 0x5B);

#[cfg(target_arch = "x86_64")]
type PieceFn = unsafe extern "sysv64" fn(*mut u32, *const u32, *const u32, *const Beside, usize, *mut u32);

/// What the way to the library calls: the registers lie saved one after another.
#[cfg(target_arch = "x86_64")]
unsafe extern "sysv64" fn library(saved: *mut [f32; 8], what: u32) {
    answer(saved, what);
}

impl X86 {
    fn b(&mut self, bytes: &[u8]) {
        self.bytes.extend_from_slice(bytes);
    }
    fn four(&mut self, v: u32) {
        self.b(&v.to_le_bytes());
    }
    fn operand(&mut self, reg: u8, rm: Rm) {
        let reg = (reg & 7) << 3;
        match rm {
            R(r) => self.b(&[0xC0 | reg | (r & 7)]),
            M(base, far) => {
                let near = i8::try_from(far);
                // (Without a distance rbp and r13 would mean something else.)
                let mode = if far == 0 && base & 7 != BP { 0 } else if near.is_ok() { 0x40 } else { 0x80 };
                self.b(&[mode | reg | (base & 7)]);
                if base & 7 == SP {
                    self.b(&[0x24]);
                }
                match (mode, near) {
                    (0, _) => {}
                    (_, Ok(near)) => self.b(&near.to_le_bytes()),
                    _ => self.four(far as u32),
                }
            }
            X(base, index, times) => {
                debug_assert!(base & 7 != BP && index != SP);
                self.b(&[reg | 4, (times.trailing_zeros() as u8) << 6 | (index & 7) << 3 | (base & 7)]);
            }
            Y(base, index, times, far) => {
                debug_assert!(index != SP);
                let near = i8::try_from(far);
                self.b(&[if near.is_ok() { 0x40 } else { 0x80 } | reg | 4, (times.trailing_zeros() as u8) << 6 | (index & 7) << 3 | (base & 7)]);
                match near {
                    Ok(near) => self.b(&near.to_le_bytes()),
                    _ => self.four(far as u32),
                }
            }
        }
    }
    /// r12 is where the row begins that this is of.
    fn row(&mut self, p: Place) {
        let Some((row, _)) = p.along() else { return };
        if self.near != Some(row) {
            self.near = Some(row);
            self.b(&[0x4D, 0x8B, 0xA5]); // mov r12, [r13 + row * 8]
            self.four(row * 8);
        }
    }
    /// `d` out of `v` and `rm`, over all eight lanes or (`wide` false) four.
    fn i(&mut self, (table, before, number): Coded, wide: bool, d: u8, v: u8, rm: Rm) {
        let (x, b) = match rm {
            R(r) => (0, r >> 3),
            M(base, _) => (0, base >> 3),
            X(base, index, _) | Y(base, index, ..) => (index >> 3, base >> 3),
        };
        let last = (!v & 15) << 3 | u8::from(wide) << 2 | before;
        if table == 1 && x == 0 && b == 0 {
            self.b(&[0xC5, (d >> 3 ^ 1) << 7 | last]);
        } else {
            self.b(&[0xC4, (d >> 3 ^ 1) << 7 | (x ^ 1) << 6 | (b ^ 1) << 5 | table, last]);
        }
        self.b(&[number]);
        self.operand(d, rm);
    }
    /// The same with a number of its own.
    fn n(&mut self, code: Coded, wide: bool, d: u8, v: u8, rm: Rm, own: u8) {
        self.i(code, wide, d, v, rm);
        self.b(&[own]);
    }
    fn copy(&mut self, d: u8, s: u8) {
        if d != s {
            self.i(COPY, true, d, 0, R(s));
        }
    }
    /// A jump or call whose place is not known yet: where its distance goes.
    fn far(&mut self, code: &[u8]) -> usize {
        self.b(code);
        self.four(0);
        self.bytes.len() - 4
    }
    fn lands(&mut self, at: usize, to: usize) {
        let far = to as i64 - (at as i64 + 4);
        self.bytes[at..at + 4].copy_from_slice(&(far as i32).to_le_bytes());
    }
    /// The library, with every register as it was but the one it answers in.
    fn ask(&mut self, what: u32) {
        self.b(&[0xB8]); // mov eax, what
        self.four(what);
        let at = self.far(&[0xE8]); // call
        self.waiting.push(at);
    }
    /// One of the lower four lanes into eax.
    fn lane(&mut self, from: u8, k: u8) {
        if k == 0 {
            self.i(TAKE_FIRST, false, from, 0, R(AX));
        } else {
            self.n(TAKE_ONE, false, from, 0, R(AX), k);
        }
    }

    fn place(p: Place) -> Rm {
        match p {
            Place::Pool(k) => M(SI, k as i32 * 32),
            Place::Home(k) => M(DI, k as i32 * 32),
            Place::Mask => M(BP, 0),
            Place::Slot(k) => M(R9, k as i32 * 32),
            // (r12 made theirs before: `row`.)
            Place::Near(k) => Y(R12, BP, 4, (k & 3) as i32 * 16 + (k >> 2 & 1) as i32 * 128),
            Place::Flat(k) => Y(R12, BP, 4, (k & 7) as i32 * 32),
            Place::Plane(k) => Y(R12, BP, 1, (k & 1) as i32 * 32),
        }
    }
    fn rm(f: From) -> Rm {
        match f {
            From::Register(r) => R(r),
            From::At(p) => Self::place(p),
            From::Nothing => unreachable!("read from nowhere"),
        }
    }
    /// The way to the library, which every piece shares: saves what lies in
    /// the registers, and has them back after.
    fn library_too(&mut self) {
        let here = self.bytes.len();
        let waiting = std::mem::take(&mut self.waiting);
        if waiting.is_empty() {
            return;
        }
        for at in waiting {
            self.lands(at, here);
        }
        self.b(&[0x55, 0x48, 0x89, 0xE5]); // push rbp; mov rbp, rsp
        self.b(&[0x57, 0x56, 0x52, 0x51]); // push rdi, rsi, rdx, rcx
        self.b(&[0x41, 0x50, 0x41, 0x51, 0x41, 0x52, 0x41, 0x53]); // push r8 to r11
        self.b(&[0x48, 0x81, 0xEC]); // sub rsp, 512
        self.four(512);
        self.b(&[0x48, 0x83, 0xE4, 0xE0]); // and rsp, -32
        for r in 0..16 {
            self.i(PUT_AWAY, true, r, 0, M(SP, i32::from(r) * 32));
        }
        self.b(&[0x48, 0x89, 0xE7]); // mov rdi, rsp
        self.b(&[0x89, 0xC6]); // mov esi, eax
        self.b(&[0xC5, 0xF8, 0x77]); // vzeroupper
        self.b(&[0xFF, 0x51, 24]); // call [rcx + 24]
        for r in 0..16 {
            self.i(MOVE, true, r, 0, M(SP, i32::from(r) * 32));
        }
        self.b(&[0x48, 0x8D, 0x65, (-64i8) as u8]); // lea rsp, [rbp - 64]
        self.b(&[0x41, 0x5B, 0x41, 0x5A, 0x41, 0x59, 0x41, 0x58]); // pop r11 to r8
        self.b(&[0x59, 0x5A, 0x5E, 0x5F, 0x5D, 0xC3]); // pop rcx, rdx, rsi, rdi, rbp; ret
    }

    /// Whole numbers divided as doubles, which hold any two of 32 bits and
    /// what one is of the other well enough to be cut right. By 0: 0.
    fn divide(&mut self, signed: bool, d: u8, a: u8, b: u8, high: Rm) {
        const TO_DOUBLE: Coded = (1, 2, 0xE6);
        const DIVIDE: Coded = (1, 1, 0x5E);
        if signed {
            const CUT_DOUBLE: Coded = (1, 1, 0xE6);
            for half in 0..2u8 {
                for (t, from) in [(d, b), (U, a)] {
                    if half == 1 {
                        self.n(TAKE_HALF, true, from, 0, R(t), 1);
                    }
                    self.i(TO_DOUBLE, true, t, 0, R(if half == 1 { t } else { from }));
                }
                self.i(DIVIDE, true, U, U, R(d));
                self.i(CUT_DOUBLE, true, if half == 0 { T } else { U }, 0, R(U));
            }
            self.n(PUT_HALF, true, T, T, R(U), 1);
            self.i((1, 1, 0xEF), true, d, d, R(d)); // vpxor
            self.i(EQUAL, true, d, d, R(b));
            self.i((1, 1, 0xDF), true, d, d, R(T)); // vpandn
            return;
        }
        // 2^52 as a double: a whole number below 2^32 set into its lowest bits
        // is that number more, and the other way round.
        self.i(MOVE, true, d, 0, high);
        self.n((1, 1, 0x73), true, 6, d, R(d), 32); // vpsllq
        for half in 0..2u8 {
            for (t, from) in [(T, a), (U, b)] {
                if half == 1 {
                    self.n(TAKE_HALF, true, from, 0, R(t), 1);
                }
                self.i((2, 1, 0x35), true, t, 0, R(if half == 1 { t } else { from })); // vpmovzxdq
                self.i((1, 1, 0xEB), true, t, t, R(d)); // vpor
                self.i((1, 1, 0x5C), true, t, t, R(d)); // vsubpd
            }
            self.i(DIVIDE, true, T, T, R(U));
            self.n((3, 1, 0x09), true, T, 0, R(T), 11); // vroundpd, cut
            self.i((1, 1, 0x58), true, T, T, R(d)); // vaddpd
            self.i(PUT_AWAY, true, T, 0, M(SP, i32::from(half) * 32));
        }
        // (By 0 it was no number or beyond all: 0 in the lowest bits.)
        self.i(MOVE, true, T, 0, M(SP, 0));
        self.n((1, 0, 0xC6), true, T, T, M(SP, 32), 0x88); // vshufps
        self.b(&[0xC4, (d >> 3 ^ 1) << 7 | 0x40 | (T >> 3 ^ 1) << 5 | 3, 0xFD, 0x00, 0xC0 | (d & 7) << 3 | (T & 7), 0xD8]); // vpermq
    }
}

impl Maker for X86 {
    const LANES: usize = 8;
    const AT_HAND: usize = Self::REGISTERS - Self::STANDING;
    const HAS: Has = Has::X86;

    fn new() -> X86 {
        X86 { bytes: Vec::new(), skips: Vec::new(), mends: Vec::new(), waiting: Vec::new(), top: 0, far: 0, near: None, wide: 1 }
    }
    #[cfg(target_arch = "x86_64")]
    fn usable() -> bool {
        std::arch::is_x86_feature_detected!("avx2")
    }
    #[cfg(target_arch = "x86_64")]
    fn library() -> *const c_void {
        library as unsafe extern "sysv64" fn(*mut [f32; 8], u32) as *const c_void
    }
    #[cfg(target_arch = "x86_64")]
    unsafe fn go(code: &Code, at: usize, g: Given) {
        let piece: PieceFn = std::mem::transmute(code.own().at(at));
        piece(g.homes, g.pool, g.mask, g.beside, g.count, g.slots);
    }
    // (On a Mac's own processor: made and held to an assembler's, and run by
    // `tools/uji-x86` for the tests.)
    #[cfg(not(target_arch = "x86_64"))]
    fn usable() -> bool {
        super::tests::x86::there()
    }
    #[cfg(not(target_arch = "x86_64"))]
    fn library() -> *const c_void {
        std::ptr::null()
    }
    #[cfg(not(target_arch = "x86_64"))]
    unsafe fn go(code: &Code, at: usize, given: Given) {
        super::tests::x86::go(code.own(), at, given);
    }
    fn piece(&mut self, piece: &Piece, plan: &Plan, homes: u32, wide: u32) -> Option<(usize, u32)> {
        emit(self, piece, plan, homes, wide)
    }
    fn finish(mut self) -> Option<Code> {
        self.library_too();
        Instructions::new(&self.bytes).map(Code::Own)
    }
}

impl Instructs for X86 {
    /// ymm0 to ymm13.
    const REGISTERS: usize = 14;
    const STANDING: usize = 2;
    const ROOM: usize = 8;

    fn reaches(k: u32) -> bool {
        k < 1 << 24
    }
    fn load(&mut self, d: u8, p: Place) {
        self.row(p);
        match (p, Self::place(p)) {
            // A pixel, and with it the one four on.
            (Place::Near(_), Y(base, index, times, far)) => {
                self.i(MOVE, false, d, 0, Y(base, index, times, far));
                self.n(PUT_HALF, true, d, d, Y(base, index, times, far + 64), 1);
            }
            (_, at) => self.i(MOVE, true, d, 0, at),
        }
    }
    fn store(&mut self, s: u8, p: Place) {
        self.row(p);
        match (p, Self::place(p)) {
            (Place::Near(_), Y(base, index, times, far)) => {
                self.i(PUT_AWAY, false, s, 0, Y(base, index, times, far));
                self.n(TAKE_HALF, true, s, 0, Y(base, index, times, far + 64), 1);
            }
            (_, at) => self.i(PUT_AWAY, true, s, 0, at),
        }
    }

    fn begin(&mut self, homes: u32, wide: u32) -> usize {
        self.wide = wide;
        // (Pieces begin where the processor fetches from.)
        while self.bytes.len() % 32 != 0 {
            self.b(&[0xCC]);
        }
        let start = self.bytes.len();
        self.b(&[0x53, 0x55, 0x41, 0x54, 0x41, 0x55]); // push rbx, rbp, r12, r13
        self.b(&[0x48, 0x83, 0xEC, 72]); // sub rsp, 72
        self.b(&[0x48, 0x89, 0xD5]); // mov rbp, rdx
        self.b(&[0x4C, 0x8B, 0x11]); // mov r10, [rcx]
        self.b(&[0x4C, 0x8B, 0x59, 8]); // mov r11, [rcx + 8]
        self.b(&[0x4C, 0x8B, 0x69, 32]); // mov r13, [rcx + 32]
        self.b(&[0x31, 0xDB]); // xor ebx, ebx
        self.far = homes * 32;
        start
    }
    fn turn(&mut self) {
        self.top = self.bytes.len();
        self.near = None;
    }
    fn end(&mut self) -> bool {
        self.b(&[0x48, 0x81, 0xC7]); // add rdi, far
        self.four(self.far);
        self.b(&[0x48, 0x83, 0xC5, 32 * self.wide as u8]); // add rbp, 32 (or 64)
        self.b(&[0xBB, 0xFF, 0, 0, 0]); // mov ebx, 255
        self.b(&[0x49, 0x83, 0xE8, 1]); // sub r8, 1
        let back = self.far(&[0x0F, 0x85]); // jnz
        self.lands(back, self.top);
        self.b(&[0x48, 0x83, 0xC4, 72, 0x41, 0x5D, 0x41, 0x5C, 0x5D, 0x5B]); // add rsp, 72; pop r13, r12, rbp, rbx
        self.b(&[0xC5, 0xF8, 0x77, 0xC3]); // vzeroupper; ret
        for m in std::mem::take(&mut self.mends) {
            self.lands(m.from, self.bytes.len());
            self.ask(m.what);
            let back = self.far(&[0xE9]); // jmp
            self.lands(back, m.back);
        }
        self.bytes.len() < 1 << 30
    }
    fn compare(&mut self, first: bool, r: u8, slot: u32) {
        let t = if first { T } else { U };
        self.i(EQUAL, true, t, r, Self::place(Place::Slot(slot)));
        if !first {
            self.i(AND, true, T, T, R(U));
        }
    }
    fn group(&mut self, compared: bool) {
        let at = if compared {
            self.i(BITS_OF, true, AX, 0, R(T));
            self.b(&[0x21, 0xD8]); // and eax, ebx
            self.b(&[0x3D, 0xFF, 0, 0, 0]); // cmp eax, 255
            self.far(&[0x0F, 0x84]) // je
        } else {
            self.b(&[0x85, 0xC0 | BX << 3 | BX]); // test ebx, ebx
            self.far(&[0x0F, 0x85]) // jnz
        };
        self.skips.push(at);
        self.near = None;
    }
    fn done(&mut self) {
        self.near = None;
        if let Some(at) = self.skips.pop() {
            self.lands(at, self.bytes.len());
        }
    }

    fn apart(op: P) -> bool {
        matches!(op, P::Mend | P::Library | P::Value | P::DivS | P::DivU)
    }
    fn may_lie(op: P) -> u32 {
        use P::*;
        match op {
            FAdd | FMul | Add | Mul | And | Or | Xor | FEq | FGe | FGt | IEq | SMin | SMax | UMin | UMax | Not | FAbs | FNeg => 0b11,
            FSub | FDiv | Sub | FMin | FMax | IGt | LeftBy | RightBy | ArithmeticBy | ZipLo | ZipHi | Lower | Upper | Select => 0b10,
            AndNot | FSqrt | Floor | Ceil | Trunc | RoundEven | IntToFloat | Cut | Abs => 0b01,
            _ => 0,
        }
    }

    fn put(&mut self, op: P, d: u8, from: [From; 4], imm: u32) {
        let [a, b, c, y] = from;
        for f in from {
            if let From::At(p) = f {
                self.row(p);
            }
        }
        let one = |me: &mut Self, code: Coded| me.i(code, true, d, 0, Self::rm(a));
        let two = |me: &mut Self, code: Coded| me.i(code, true, d, a.register(), Self::rm(b));
        // Either may lie in memory: it goes last.
        let either = |me: &mut Self, code: Coded| match a {
            From::At(_) => me.i(code, true, d, b.register(), Self::rm(a)),
            _ => me.i(code, true, d, a.register(), Self::rm(b)),
        };
        // Held together, and told the other way round where they are.
        let held = |me: &mut Self, how: u8, round: u8| match a {
            From::At(_) => me.n(COMPARE, true, d, b.register(), Self::rm(a), round),
            _ => me.n(COMPARE, true, d, a.register(), Self::rm(b), how),
        };
        let by = |me: &mut Self, which: u8, by: u32| me.n((1, 1, 0x72), true, which, d, R(a.register()), by as u8);
        match op {
            P::FAdd => either(self, (1, 0, 0x58)),
            P::FMul => either(self, (1, 0, 0x59)),
            P::FSub => two(self, (1, 0, 0x5C)),
            P::FMin => two(self, (1, 0, 0x5D)),
            P::FDiv => two(self, (1, 0, 0x5E)),
            P::FMax => two(self, (1, 0, 0x5F)),
            P::FSqrt => one(self, (1, 0, 0x51)),
            P::And | P::FAbs => either(self, AND),
            P::Or => either(self, (1, 0, 0x56)),
            P::Xor | P::Not | P::FNeg => either(self, (1, 0, 0x57)),
            // (Of the first of an x86's two the bits are turned.)
            P::AndNot => self.i((1, 0, 0x55), true, d, b.register(), Self::rm(a)),
            P::Floor => self.n((3, 1, 0x08), true, d, 0, Self::rm(a), 9),
            P::Ceil => self.n((3, 1, 0x08), true, d, 0, Self::rm(a), 10),
            P::Trunc => self.n((3, 1, 0x08), true, d, 0, Self::rm(a), 11),
            P::RoundEven => self.n((3, 1, 0x08), true, d, 0, Self::rm(a), 8),
            P::FEq => held(self, 0x00, 0x00),
            P::FGe => held(self, 0x1D, 0x12),
            P::FGt => held(self, 0x1E, 0x11),
            P::IEq => either(self, EQUAL),
            P::IGt => two(self, (1, 1, 0x66)),
            P::Add => either(self, (1, 1, 0xFE)),
            P::Sub => two(self, (1, 1, 0xFA)),
            P::Mul => either(self, (2, 1, 0x40)),
            P::Abs => one(self, (2, 1, 0x1E)),
            P::SMin => either(self, (2, 1, 0x39)),
            P::UMin => either(self, (2, 1, 0x3B)),
            P::SMax => either(self, (2, 1, 0x3D)),
            P::UMax => either(self, (2, 1, 0x3F)),
            P::Shl => by(self, 6, imm),
            P::Shr => by(self, 2, imm),
            P::Sar => by(self, 4, imm),
            P::Bool => by(self, 2, 31),
            P::LeftBy => two(self, (2, 1, 0x47)),
            P::RightBy => two(self, (2, 1, 0x45)),
            P::ArithmeticBy => two(self, (2, 1, 0x46)),
            P::IntToFloat => one(self, (1, 0, 0x5B)),
            P::Cut => one(self, CUT),
            P::FloatToInt => {
                // Beyond the range and of no number it is the lowest of all:
                // one less is the highest, and no number is 0.
                let a = a.register();
                self.i(CUT, true, T, 0, R(a));
                self.n(COMPARE, true, U, a, Self::rm(b), 0x1D);
                self.i((1, 1, 0xFE), true, T, T, R(U));
                self.n(COMPARE, true, U, a, R(a), 0x00);
                self.i(AND, true, d, T, R(U));
            }
            P::Select => {
                // Where the mask's bits are set the second, else the third.
                self.n((3, 1, 0x4A), true, d, c.register(), Self::rm(b), a.register() << 4);
            }
            P::ZipLo => two(self, (1, 0, 0x14)),
            P::ZipHi => two(self, (1, 0, 0x15)),
            P::Lower => self.n(HALVES, true, d, a.register(), Self::rm(b), 0x20),
            P::Upper => self.n(HALVES, true, d, a.register(), Self::rm(b), 0x31),
            P::High => self.n(TAKE_HALF, true, a.register(), 0, R(d), 1),
            P::Pixels => {
                let (picture, k) = (R10 + (imm >> 2) as u8, (imm & 3) as u8);
                self.lane(a.register(), k);
                self.i(MOVE, false, T, 0, X(picture, AX, 1));
                self.lane(b.register(), k);
                self.n(PUT_HALF, true, d, T, X(picture, AX, 1), 1);
            }
            P::Value => {
                self.b(&[0x48, 0x8B, 0x51, 16]); // mov rdx, [rcx + 16]
                for (t, from) in [(T, a.register()), (U, d)] {
                    if t == U {
                        self.n(TAKE_HALF, true, a.register(), 0, R(d), 1);
                    }
                    for k in 0..4 {
                        self.lane(from, k);
                        if k == 0 {
                            self.i(FETCH_ONE, false, t, 0, X(DX, AX, 4));
                        } else {
                            self.n(PUT_ONE, false, t, t, X(DX, AX, 4), k << 4);
                        }
                    }
                }
                self.n(PUT_HALF, true, d, T, R(U), 1);
            }
            P::DivS => self.divide(true, d, a.register(), b.register(), R(0)),
            P::DivU => self.divide(false, d, a.register(), b.register(), Self::rm(c)),
            P::Mend => {
                // The fast one, the mask of the lanes to mend, x and y.
                self.copy(d, a.register());
                self.i(BITS_OF, true, AX, 0, R(b.register()));
                self.b(&[0x85, 0xC0]); // test eax, eax
                let at = self.far(&[0x0F, 0x85]); // jnz
                let x = c.register();
                let y = if let From::Register(y) = y { y } else { x };
                self.mends.push(Mend { from: at, back: at + 4, what: asked(d, x, y, b.register(), imm) });
            }
            P::Library => {
                let a = a.register();
                self.ask(asked(d, a, a, 31, imm));
            }
            P::Pool | P::Home | P::Mask | P::Near | P::Flat | P::Plane | P::Texel => unreachable!("fetched, not worked out"),
            P::Round | P::IGe | P::UGe | P::UGt | P::FloatToUint | P::UintToFloat | P::ShlBy | P::SarBy | P::WideLo | P::WideHi | P::AddWideLo | P::AddWideHi | P::Pixel => {
                unreachable!("an ARM's")
            }
            P::Texture | P::Mix | P::Clamp | P::Smooth | P::Edge | P::Rest | P::Part | P::Sign | P::Through => unreachable!("a step's"),
        }
    }
}
