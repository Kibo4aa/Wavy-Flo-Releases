//! What a maker offers the parts that are the same for all of them: `arm` and
//! `x86` write a processor's own instructions, `steps` lists some of ours.

use super::super::machine::Picture;
use super::four::Four;
use super::memory::Instructions;
use super::plan::Plan;
use super::steps::Listed;
use super::values::{Piece, P};
use std::ffi::c_void;

/// What a maker made of its pieces.
pub enum Code {
    /// Instructions of the processor's.
    Own(Instructions),
    Steps(Listed),
}
impl Code {
    /// The instructions, for the maker of such.
    pub fn own(&self) -> &Instructions {
        match self {
            Code::Own(made) => made,
            Code::Steps(_) => unreachable!("another maker's"),
        }
    }
}

/// Where a value is fetched from or put.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Place {
    Pool(u32),
    Home(u32),
    Mask,
    Slot(u32),
    /// Of the next pixels in a row of them (which * 8) one (`P::Near`), or as
    /// many as a register holds (`P::Flat`).
    Near(u32),
    Flat(u32),
    /// The next numbers in a row of them (which * 2).
    Plane(u32),
}
impl Place {
    /// Which row of those a piece goes along, and which of its next pixels or
    /// numbers.
    pub fn along(self) -> Option<(u32, u32)> {
        match self {
            Place::Near(k) | Place::Flat(k) => Some((k >> 3, k & 7)),
            Place::Plane(k) => Some((k >> 1, k & 1)),
            _ => None,
        }
    }
}

/// Where an instruction takes a number from (an ARM's: always a register).
#[cfg_attr(not(any(test, target_arch = "x86_64")), allow(dead_code))]
#[derive(Clone, Copy, Debug)]
pub enum From {
    Register(u8),
    /// Straight out of memory, where the instruction can.
    At(Place),
    Nothing,
}
impl From {
    /// The register, where it can be nothing else.
    #[cfg_attr(not(any(test, target_arch = "x86_64")), allow(dead_code))]
    pub fn register(self) -> u8 {
        match self {
            From::Register(r) => r,
            _ => unreachable!("in no register"),
        }
    }
}

/// What a piece asks beside its numbers: read by the instructions themselves,
/// so laid out as they read it.
#[repr(C)]
pub struct Beside {
    pub pictures: [*const f32; 2],
    pub values: *const f32,
    pub library: *const c_void,
    /// Where the rows of pixels, and after them those of numbers, begin that a
    /// piece goes along (`Place::Near`, `Place::Plane`); how many of each.
    pub near: *const *mut u8,
    pub rows: [usize; 2],
    /// Where the pictures lie, for steps. (One that is not there has no pixels
    /// across or down.)
    pub lies: [Picture; 2],
}

/// What a piece is given.
pub struct Given {
    /// The homes of its first pixels.
    pub homes: *mut u32,
    pub pool: *const u32,
    /// Which pixels run. A piece that goes along rows is given none here: it
    /// counts by this how far it is.
    pub mask: *const u32,
    pub beside: *const Beside,
    /// How many times `LANES` pixels (or twice as many: `begin`).
    pub count: usize,
    pub slots: *mut u32,
    /// How many numbers the pool, the homes of `LANES` pixels and the slots
    /// are, for who runs a piece elsewhere (`tests`).
    #[allow(dead_code)]
    pub sizes: [usize; 3],
    /// How many times `LANES` pixels it draws at once.
    #[allow(dead_code)]
    pub wide: usize,
    /// While it is the same as the last time -- the slots left as they were --
    /// so is the pool. 0: nothing is known.
    pub epoch: u32,
    pub memory: Memory,
}

/// Room to remember in, from one row to the next, what was worked out for
/// some pixels (`steps`; an instruction remembers nothing).
#[derive(Clone, Copy)]
pub struct Memory {
    /// That of the first 64 pixels, the next ones' after it, each as large as
    /// `Maker::remembers` says. Null: there is none.
    pub at: *mut Four,
    /// The same for rows that are drawn one after another, and no others'.
    pub turn: u64,
    /// How many groups these pixels went through in this row before the piece,
    /// where a piece may be gone through more than once. Null: it is not.
    pub before: *mut usize,
}
impl Memory {
    pub const NONE: Memory = Memory { at: std::ptr::null_mut(), turn: 0, before: std::ptr::null_mut() };
    /// That of pixels so many times 64 further on.
    pub fn on(self, lots: usize, each: usize) -> Memory {
        Memory { at: self.at.wrapping_add(lots * each), ..self }
    }
}

/// How often a number is another than in the row before.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum Pace {
    /// Not while a picture is drawn.
    Still,
    /// Now and then, or nobody knows.
    Slow,
    /// In every row.
    Fast,
}
/// The same of the numbers of a pool, and of what the homes hold.
#[derive(Default)]
pub struct Paces {
    pub numbers: Vec<Pace>,
    pub homes: Vec<Pace>,
}

/// Which operations a maker has, where not all have the same.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Has {
    /// Those `values` names as one of an ARM's instructions.
    Arm,
    /// An x86's with AVX2: some that an ARM has are written out in others.
    X86,
    /// Steps over many pixels (`steps`): as much in one as goes into it.
    Steps,
}

pub trait Maker: Sized {
    /// Pixels a register holds the number of.
    const LANES: usize;
    /// How many values that differ from pixel to pixel lie at hand at once.
    const AT_HAND: usize;
    /// Which of `P` it has.
    const HAS: Has;

    fn new() -> Self;
    /// How fast what the pieces read changes, before the first of them: for makers
    /// that ask.
    fn paces(&mut self, _: &dyn Fn() -> Paces) {}
    /// How large the memory of 64 pixels is.
    fn remembers(_: &Code) -> usize {
        0
    }
    /// Whether what is made can be run here.
    fn usable() -> bool;
    /// What answers a piece that asks the library.
    fn library() -> *const c_void;
    /// Where the numbers of the `g`th `LANES` pixels lie of a home, in as many
    /// numbers, where the pixels have so many homes.
    #[inline(always)]
    fn home(homes: usize, g: usize, home: usize) -> usize {
        g * homes + home
    }
    /// Runs a piece.
    ///
    /// # Safety
    /// `at` is where in `code` a piece of this maker's begins, and what it is
    /// given as large as the plan it was made of says.
    unsafe fn go(code: &Code, at: usize, given: Given);
    /// One more piece: where it begins, and how many slots it takes. `homes`: how many
    /// the pixels have that it draws at once, `wide` times `LANES` of them. None where
    /// it cannot be made.
    fn piece(&mut self, piece: &Piece, plan: &Plan, homes: u32, wide: u32) -> Option<(usize, u32)>;
    /// After the last piece: all of them.
    fn finish(self) -> Option<Code>;
}

/// What a maker of instructions offers `emit`, which says what lies in which register.
pub trait Instructs {
    /// Registers a value may lie in, by the numbers 0 to one less.
    const REGISTERS: usize;
    /// Registers for numbers of the pool a piece reads again and again,
    /// fetched once before its first pixels.
    const STANDING: usize;
    /// Registers a group has to work in, at the least.
    const ROOM: usize;

    /// Whether a place can be reached by one instruction.
    fn reaches(k: u32) -> bool;
    fn load(&mut self, d: u8, p: Place);
    fn store(&mut self, s: u8, p: Place);
    /// Where the piece begins, in bytes.
    fn begin(&mut self, homes: u32, wide: u32) -> usize;
    /// What follows is gone through for every so many pixels.
    fn turn(&mut self);
    /// The next pixels, or the end. False where the piece is too long to be
    /// jumped through.
    fn end(&mut self) -> bool;

    /// Holds a value against its slot, together with those before it.
    fn compare(&mut self, first: bool, r: u8, slot: u32);
    /// Skips the group where all were the same; without any, after the first time.
    fn group(&mut self, compared: bool);
    fn done(&mut self);

    /// Whether the answer may lie in no register it reads.
    fn apart(op: P) -> bool;
    /// Which of an operation's numbers may be taken straight out of memory (a
    /// bit each): one of them at a time.
    fn may_lie(op: P) -> u32;
    fn put(&mut self, op: P, d: u8, from: [From; 4], imm: u32);
}

/// What the library is asked: into which register, of which two, for the
/// lanes of which mask (31: every lane), and which function.
pub fn asked(d: u8, x: u8, y: u8, lanes: u8, function: u32) -> u32 {
    u32::from(d) | u32::from(x) << 5 | u32::from(y) << 10 | u32::from(lanes) << 15 | function << 20
}

/// Answers `asked` among registers of `N` numbers as they lie saved.
///
/// # Safety
/// `saved` is where a piece saved as many registers as `asked` names.
pub unsafe fn answer<const N: usize>(saved: *mut [f32; N], what: u32) {
    use super::values::{Function, LIBRARY};
    let field = |k: u32| ((what >> (5 * k)) & 31) as usize;
    let (d, x, y, lanes) = (field(0), *saved.add(field(1)), *saved.add(field(2)), field(3));
    let every = [f32::from_bits(!0); N];
    let mask = if lanes == 31 { every } else { *saved.add(lanes) };
    for k in 0..N {
        if mask[k].to_bits() != 0 {
            (*saved.add(d))[k] = match LIBRARY[(what >> 20) as usize] {
                Function::One(f) => f(x[k]),
                Function::Two(f) => f(x[k], y[k]),
            };
        }
    }
}
