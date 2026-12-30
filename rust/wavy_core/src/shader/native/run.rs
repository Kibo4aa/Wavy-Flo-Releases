//! The programs made of a shader, kept with it, and a run of one.

use super::super::machine::{numbers, Picture, RunJob, Single};
use super::super::ops::Op;
use super::super::special::{self, operands, written, Special};
use super::super::{Block, Ins, Node, Program, B, NT};
#[cfg(all(target_arch = "aarch64", any(target_os = "macos", target_os = "android")))]
use super::arm::Arm as Own;
use super::maker::{Beside, Code, Given, Has, Maker, Memory};
use super::middle::heavy_of;
use super::plan;
use super::pool::{Number, Pool};
use super::steps::Steps;
#[cfg(not(any(all(target_arch = "aarch64", any(target_os = "macos", target_os = "android")), all(target_arch = "x86_64", any(windows, target_os = "macos")))))]
use super::steps::Steps as Own;
use super::stretch::{remember, Drawings, Judge, Middles, Room};
use super::values::{piece, Homes, Piece};
#[cfg(all(target_arch = "x86_64", any(windows, target_os = "macos")))]
use super::x86::X86 as Own;
use crate::tracker::Parallel;
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::ffi::c_void;
use std::marker::PhantomData;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use wavy_lanes::*;

/// As many as a shader's settings may go back and forth between.
const MOST_HELD: usize = 12;

/// What a shader's program holds of its own making: instructions of this
/// processor's, or steps where there can be none.
#[derive(Default)]
pub struct Held(Mutex<Made<Own>>, Mutex<Made<Steps>>);
struct Made<M> {
    /// It cannot be made: not tried again.
    refused: bool,
    all: Vec<Arc<Native<M>>>,
}
impl<M> Default for Made<M> {
    fn default() -> Made<M> {
        Made { refused: false, all: Vec::new() }
    }
}
impl std::fmt::Debug for Held {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Held")
    }
}

enum Step {
    /// A straight piece, by its first instruction; whether it asks which pixels run.
    Piece(usize, bool),
    If { home: u32, then: usize, other: usize },
    Loop { test: usize, body: usize, step: usize, home: Option<u32>, first: bool, number: usize },
    Call(usize),
    Break(usize),
    Continue(usize),
    Return,
    Discard,
}

pub(super) struct Native<M> {
    /// What works out a run's own numbers: only a prologue.
    uniform: Program,
    decisions: Vec<(i32, bool)>,
    /// Where each number of the pool comes from; registers are `uniform`'s.
    pool: Vec<Number>,
    /// The number that is the row's.
    row: Option<usize>,
    blocks: Vec<Vec<Step>>,
    homes: usize,
    across: Option<usize>,
    result: [usize; 4],
    slots: usize,
    loops: usize,
    code: Code,
    /// What looks for the middles of the rows, and what draws them.
    judge: Option<Judge>,
    drawings: Mutex<Drawings>,
    maker: PhantomData<fn() -> M>,
}

// ---- making one ----

/// Registers as bits.
#[derive(Clone, PartialEq)]
struct Set(Vec<u64>);
impl Set {
    fn new(p: &Program) -> Set {
        Set(vec![0; p.regs as usize / 64 + 1])
    }
    fn add(&mut self, r: i32) {
        self.0[r as usize / 64] |= 1 << (r % 64);
    }
    fn take(&mut self, r: i32) {
        self.0[r as usize / 64] &= !(1 << (r % 64));
    }
    fn has(&self, r: i32) -> bool {
        self.0[r as usize / 64] >> (r % 64) & 1 != 0
    }
    /// Whether that added any.
    fn join(&mut self, o: &Set) -> bool {
        let mut more = false;
        for (a, b) in self.0.iter_mut().zip(&o.0) {
            more |= *b & !*a != 0;
            *a |= b;
        }
        more
    }
}

/// Which registers are still read after each straight piece.
struct Live<'a> {
    p: &'a Program,
    after: HashMap<(u32, usize), Set>,
    returns: Vec<Set>,
    breaks: HashMap<i32, Set>,
    continues: HashMap<i32, Set>,
}
impl Live<'_> {
    fn block(&mut self, b: u32, out: &Set) -> Set {
        let p = self.p;
        let none = Set::new(p);
        let mut live = out.clone();
        for (at, n) in p.blocks[b as usize].nodes.iter().enumerate().rev() {
            match n.t {
                NT::Code => {
                    self.after.insert((b, at), live.clone());
                    for i in n.code.iter().rev() {
                        if i.op != Op::SCATTER {
                            written(p, i, |r| live.take(r));
                        }
                        [i.a, i.b, i.c][..operands(i.op)].iter().for_each(|&r| live.add(r));
                        if i.op == Op::GATHER {
                            p.lists[i.e as usize..(i.e + i.c) as usize].iter().for_each(|&r| live.add(r));
                        }
                    }
                }
                NT::If => {
                    let mut x = self.block(n.a, &live);
                    x.join(&self.block(n.b, &live));
                    x.add(n.cond);
                    live = x;
                }
                NT::Call => {
                    self.returns.push(live.clone());
                    live = self.block(n.a, &live);
                    self.returns.pop();
                }
                NT::Return => live = self.returns.last().cloned().unwrap_or_else(|| none.clone()),
                NT::Break => live = self.breaks.get(&n.loop_).cloned().unwrap_or_else(|| none.clone()),
                NT::Continue => live = self.continues.get(&n.loop_).cloned().unwrap_or_else(|| none.clone()),
                NT::Discard => live = none.clone(),
                NT::Loop => live = self.turns(n, &live),
            }
        }
        live
    }
    /// Round and round, until a turn reads nothing the turns before did not.
    fn turns(&mut self, n: &Node, after: &Set) -> Set {
        let mut head = Set::new(self.p);
        loop {
            let test = |me: &mut Self, body: &Set| {
                let mut out = body.clone();
                out.join(after);
                if n.cond_reg >= 0 {
                    out.add(n.cond_reg);
                }
                me.block(n.a, &out)
            };
            let from_step = if n.cond_first { head.clone() } else { test(self, &head) };
            let step = self.block(n.c, &from_step);
            self.breaks.insert(n.loop_, after.clone());
            self.continues.insert(n.loop_, step.clone());
            let body = self.block(n.b, &step);
            let new = if n.cond_first { test(self, &body) } else { body };
            if !head.join(&new) {
                return head;
            }
        }
    }
}

/// Only what works out the registers wanted, numbered anew, and where they went.
fn condensed(p: &Program, wanted: &[i32]) -> (Program, HashMap<i32, i32>) {
    let mut need: HashSet<i32> = wanted.iter().copied().collect();
    let mut kept = Vec::new();
    for i in p.prologue.iter().rev() {
        let mut any = false;
        written(p, i, |r| any |= need.contains(&r));
        if any {
            need.extend(&[i.a, i.b, i.c][..operands(i.op)]);
            if i.op == Op::GATHER {
                need.extend(&p.lists[i.e as usize..(i.e + i.c) as usize]);
            }
            kept.push(*i);
        }
    }
    kept.reverse();
    let mut names: HashMap<i32, i32> = HashMap::new();
    let mut lists = Vec::new();
    // Register 0 is where a field that names none points.
    let mut name = |r: i32| {
        let next = names.len() as i32 + 4;
        *names.entry(r).or_insert(next)
    };
    let constants = p.constants.iter().filter(|(r, _)| need.contains(r)).map(|&(r, bits)| (name(r), bits)).collect();
    let mut prologue = Vec::with_capacity(kept.len());
    for i in kept {
        let n = operands(i.op);
        let mut j: Ins = i;
        if n > 0 {
            j.a = name(i.a);
        }
        if n > 1 {
            j.b = name(i.b);
        }
        if n > 2 {
            j.c = name(i.c);
        }
        let listed = match i.op {
            Op::GATHER | Op::SCATTER => i.c,
            Op::TEXEL | Op::TEXTURE => 4,
            _ => 0,
        };
        if listed > 0 {
            j.e = lists.len() as i32;
            for &r in &p.lists[i.e as usize..(i.e + listed) as usize] {
                let r = name(r);
                lists.push(r);
            }
        }
        if !matches!(i.op, Op::SCATTER | Op::TEXEL | Op::TEXTURE) {
            j.d = name(i.d);
        }
        prologue.push(j);
    }
    for &r in wanted {
        name(r);
    }
    let regs = names.len() as i32 + 4;
    let made = Program { serial: super::super::next_serial(), regs, constants, prologue, blocks: vec![Block::default()], lists, is_main: true, result: [0; 4], ..Program::default() };
    (made, names)
}

pub(super) fn make<M: Maker>(special: Special) -> Option<Native<M>> {
    if !M::usable() {
        return None;
    }
    let p = &special.program;
    let mut live = Live { p, after: HashMap::new(), returns: Vec::new(), breaks: HashMap::new(), continues: HashMap::new() };
    let mut out = Set::new(p);
    p.result.iter().for_each(|&r| out.add(r));
    live.block(0, &out);
    let after = live.after;
    let mut pool = Pool::new(p);
    let mut homes = Homes::default();
    let mut pieces: Vec<((u32, usize), Piece)> = Vec::new();
    for b in 0..p.blocks.len() as u32 {
        for (at, n) in p.blocks[b as usize].nodes.iter().enumerate() {
            if n.t == NT::Code {
                // A block nothing leads to is not made.
                let Some(after) = after.get(&(b, at)) else { continue };
                pieces.push(((b, at), piece(p, &n.code, M::HAS, &|r| after.has(r), &mut pool, &mut homes)?));
            }
        }
    }
    let result = p.result.map(|r| homes.of(r) as usize);
    let across = homes.known(0);
    let mut blocks = Vec::with_capacity(p.blocks.len());
    for block in &p.blocks {
        let mut steps = Vec::with_capacity(block.nodes.len());
        for (at, n) in block.nodes.iter().enumerate() {
            let number = n.loop_.max(0) as usize;
            steps.push(match n.t {
                // Filled in below, by its place.
                NT::Code => Step::Piece(at, false),
                NT::If => Step::If { home: homes.of(n.cond), then: n.a as usize, other: n.b as usize },
                NT::Loop => Step::Loop {
                    test: n.a as usize,
                    body: n.b as usize,
                    step: n.c as usize,
                    home: (n.cond_reg >= 0).then(|| homes.of(n.cond_reg)),
                    first: n.cond_first,
                    number,
                },
                NT::Call => Step::Call(n.a as usize),
                NT::Break => Step::Break(number),
                NT::Continue => Step::Continue(number),
                NT::Return => Step::Return,
                NT::Discard => Step::Discard,
            });
        }
        blocks.push(steps);
    }
    let every: Vec<&Piece> = pieces.iter().map(|(_, p)| p).collect();
    let moving = plan::moving_homes(&every, homes.count as usize, across);
    let mut m = M::new();
    m.paces(&|| plan::paces_of_homes(&every, homes.count as usize, pool.paces()));
    let mut slots = 0;
    for ((b, at), piece) in &pieces {
        let plan = plan::plan(piece, &moving);
        let (start, more) = m.piece(piece, &plan, homes.count, 1)?;
        slots = slots.max(more);
        let masked = piece.defs.iter().any(|d| d.op == super::values::P::Mask);
        blocks[*b as usize][*at] = Step::Piece(start, masked);
    }
    let code = m.finish()?;
    let judge = Judge::new::<M>(p, &mut pool);
    let ordinary = pieces.iter().map(|(_, p)| heavy_of(p)).sum();
    // The run's numbers, out of a program of only their own.
    let mut wanted: Vec<i32> = pool.all.iter().filter_map(|n| if let Number::Register(r) = n { Some(*r) } else { None }).collect();
    wanted.extend(special.decisions.iter().map(|d| d.0));
    let (uniform, names) = condensed(p, &wanted);
    let numbers: Vec<Number> = pool.all.iter().map(|&n| if let Number::Register(r) = n { Number::Register(names[&r]) } else { n }).collect();
    Some(Native {
        uniform,
        decisions: special.decisions.iter().map(|&(r, yes)| (names[&r], yes)).collect(),
        row: numbers.iter().position(|n| *n == Number::Row),
        pool: numbers,
        blocks,
        homes: homes.count.max(1) as usize,
        across: across.map(|h| h as usize),
        result,
        slots: slots as usize,
        loops: p.loops.max(1) as usize,
        code,
        judge,
        drawings: Mutex::new(Drawings::new(pool, ordinary)),
        maker: PhantomData,
    })
}

// ---- a run ----

/// The numbers of the pool for this run, or none where the run decides otherwise.
pub(super) unsafe fn pool_for<M>(native: &Native<M>, job: &RunJob) -> Option<Vec<u32>> {
    numbers(&native.uniform, job, |read| {
        if native.decisions.iter().any(|&(r, yes)| (read(r) != 0) != yes) {
            return None;
        }
        Some(native.pool.iter().map(|n| worked_out(n, job, read)).collect())
    })
}
pub(super) fn worked_out(n: &Number, job: &RunJob, read: &dyn Fn(i32) -> u32) -> u32 {
    match *n {
        Number::Bits(b) => b,
        Number::Register(r) => read(r),
        // (Set where they are known.)
        Number::Row | Number::Stretch(_) | Number::Line(_) => 0,
        Number::Most(m) => m.min(if job.inputs.values.is_null() { 0 } else { job.inputs.value_count }).max(0) as u32,
        Number::Picture(which, what) => {
            let pic = job.picture(which as usize);
            let empty = pic.pixels.is_null() || pic.width <= 0 || pic.height <= 0;
            match what {
                0 => pic.origin_x as u32,
                1 => pic.origin_y as u32,
                2 if !empty => pic.width as u32,
                3 if !empty => pic.height as u32,
                2 | 3 => 0,
                4 => (pic.stride * 4) as u32,
                5 => (pic.raster_width.max(1) as f32).to_bits(),
                6 => (pic.raster_height.max(1) as f32).to_bits(),
                7 => (pic.raster_width.max(1) - 1) as u32,
                _ => (pic.raster_height.max(1) - 1) as u32,
            }
        }
    }
}

pub(super) struct NativeJob<'a, M> {
    native: &'a Native<M>,
    job: &'a RunJob<'a>,
    pool: &'a [u32],
    middles: Option<Middles<'a>>,
}

/// Whether pictures as large as this run's can be read by what is made.
pub(super) fn reaches(job: &RunJob) -> bool {
    // A row in bytes has to be a number of 32 bits above 0, and so has the
    // way to the last pixel.
    (0..2).all(|k| {
        let p = job.picture(k);
        (0..1 << 29).contains(&p.stride) && p.stride as i64 * 4 * i64::from(p.height.max(0)) <= 1 << 32
    })
}

/// Which rows are drawn one after another by one thread: no two such runs of
/// rows have the same number.
static TURN: AtomicU64 = AtomicU64::new(1);

/// Set: no shader becomes instructions of the processor's.
static LEFT: AtomicBool = AtomicBool::new(false);

/// Every shader as steps, as where no instructions can be made: to see and
/// measure here what those have.
pub fn without_instructions(yes: bool) {
    LEFT.store(yes, Ordering::Relaxed);
}

/// Whether the program ran as something made of it.
///
/// # Safety
/// As `machine::run`.
pub unsafe fn run(p: &Program, job: &RunJob, parallel: Parallel) -> bool {
    if !reaches(job) {
        return false;
    }
    if LEFT.load(Ordering::Relaxed) || !Own::usable() {
        return run_by(&p.native.1, p, job, parallel);
    }
    run_by(&p.native.0, p, job, parallel)
}
unsafe fn run_by<M: Maker>(held: &Mutex<Made<M>>, p: &Program, job: &RunJob, parallel: Parallel) -> bool {
    let Some((native, pool)) = ready(held, p, job) else { return false };
    NativeJob::new(&*native, job, &pool).go(parallel);
    true
}

/// The program made for what this run decides, if one can be.
pub(super) unsafe fn made_for<M: Maker>(p: &Program, job: &RunJob) -> Option<Native<M>> {
    let mut all = Vec::new();
    numbers(p, job, |read| {
        for i in &p.prologue {
            written(p, i, |r| all.push((r, read(r))));
        }
    });
    all.extend(&p.constants);
    special::make(p, &all, Single::new(job)).and_then(make::<M>)
}

/// The program for this run and its numbers, made where none of those held
/// is the one.
unsafe fn ready<M: Maker>(held: &Mutex<Made<M>>, p: &Program, job: &RunJob) -> Option<(Arc<Native<M>>, Vec<u32>)> {
    let lock = || held.lock().unwrap_or_else(PoisonError::into_inner);
    let held = {
        let made = lock();
        if made.refused {
            return None;
        }
        made.all.clone()
    };
    let among = |all: &[Arc<Native<M>>]| all.iter().rev().find_map(|n| Some((n.clone(), pool_for(n, job)?)));
    if let Some(found) = among(&held) {
        return Some(found);
    }
    // One is made at a time: another asking for the same waits and has it.
    let mut made = lock();
    if made.refused {
        return None;
    }
    let new: Vec<Arc<Native<M>>> = made.all.iter().filter(|n| !held.iter().any(|h| Arc::ptr_eq(h, n))).cloned().collect();
    if let Some(found) = among(&new) {
        return Some(found);
    }
    let Some(native) = made_for::<M>(p, job).map(Arc::new) else {
        made.refused = true;
        return None;
    };
    let pool = pool_for(&native, job)?;
    if made.all.len() >= MOST_HELD {
        made.all.remove(0);
    }
    made.all.push(native.clone());
    Some((native, pool))
}

/// Eight numbers where the processor fetches them at once.
#[derive(Clone, Copy)]
#[repr(C, align(32))]
pub(super) struct Eight(pub [u32; 8]);
pub(super) const ZEROS: Eight = Eight([0; 8]);

/// A thread's own: homes, slots and masks, for one program after another.
struct Work {
    homes: Vec<Eight>,
    slots: Vec<Eight>,
    pool: Vec<Eight>,
    mask: [Eight; B / 8],
    /// Which pixels `mask` says.
    masked: u64,
    epoch: u32,
    /// What steps remember from row to row (`Memory`), and how many groups the
    /// pixels being gone through had so far.
    memory: Vec<u128>,
    before: usize,
    broken: Vec<u64>,
    continued: Vec<u64>,
    discarded: u64,
    /// For the middles of the rows.
    room: Room,
}
impl Work {
    const fn new() -> Work {
        Work { homes: Vec::new(), slots: Vec::new(), pool: Vec::new(), mask: [ZEROS; B / 8], masked: 0, epoch: 0, memory: Vec::new(), before: 0, broken: Vec::new(), continued: Vec::new(), discarded: 0, room: Room::new() }
    }
}
thread_local! {
    static WORK: RefCell<Work> = const { RefCell::new(Work::new()) };
}

/// A pixel to stand in for those of a picture that is not there.
static NOTHING: [f32; 4] = [0.0; 4];

/// What pieces ask beside their numbers; `near`: the rows they go along.
pub(super) fn beside<M: Maker>(job: &RunJob, near: *const *mut u8, rows: [usize; 2]) -> Beside {
    let start = |k: usize| {
        let p = job.picture(k);
        if p.pixels.is_null() || p.width <= 0 || p.height <= 0 { NOTHING.as_ptr() } else { p.pixels }
    };
    let lies = |k: usize| {
        let p = job.picture(k);
        let empty = p.pixels.is_null() || p.width <= 0 || p.height <= 0;
        Picture { width: if empty { 0 } else { p.width }, height: if empty { 0 } else { p.height }, ..p }
    };
    let empty = job.inputs.values.is_null() || job.inputs.value_count <= 0;
    Beside {
        lies: [lies(0), lies(1)], pictures: [start(0), start(1)], values: if empty { NOTHING.as_ptr() } else { job.inputs.values }, library: M::library(), near, rows }
}

unsafe extern "C" fn rows<M: Maker>(job: *mut c_void, begin: i32, end: i32) {
    // SAFETY: `job` is the NativeJob go() handed the host, alive until it returns.
    let n = &*(job as *const NativeJob<M>);
    WORK.with(|w| match w.try_borrow_mut() {
        Ok(mut w) => n.rows(&mut w, begin, end),
        // (A run within a run on one thread has room of its own.)
        Err(_) => n.rows(&mut Work::new(), begin, end),
    });
}

/// What of a run of columns lies between these two.
pub(super) fn within((first, end): (usize, usize), from: i32, to: i32) -> Option<(i32, i32)> {
    let (first, end) = ((first as i32).max(from), (end as i32).min(to));
    (first < end).then_some((first, end))
}

/// One group of pixels gone through.
struct Going<'a, M> {
    n: &'a Native<M>,
    w: &'a mut Work,
    beside: &'a Beside,
    count: usize,
    memory: Memory,
}

impl<'a, M: Maker> NativeJob<'a, M> {
    pub(super) unsafe fn new(native: &'a Native<M>, job: &'a RunJob<'a>, pool: &'a [u32]) -> NativeJob<'a, M> {
        let middles = native.judge.as_ref().and_then(|judge| Middles::of::<M>(judge, &native.uniform, &native.drawings, job, pool, native.row));
        NativeJob { native, job, pool, middles }
    }
    pub(super) unsafe fn go(&self, parallel: Parallel) {
        (parallel.run)(parallel.host, self.job.pics.height, rows::<M>, self as *const NativeJob<M> as *mut c_void);
    }

    unsafe fn rows(&self, w: &mut Work, begin: i32, end: i32) {
        let lanes = M::LANES;
        let (n, job, pics) = (self.native, self.job, &self.job.pics);
        w.homes.clear();
        w.homes.resize(n.homes * (B / 8), ZEROS);
        w.slots.resize((n.slots.max(1) * lanes).div_ceil(8).max(w.slots.len()), ZEROS);
        if M::HAS == Has::Steps {
            // (What another program left there would be taken for its own.)
            w.slots[..(n.slots * lanes).div_ceil(8)].fill(ZEROS);
        }
        w.epoch = 0;
        let these = TURN.fetch_add(1, Ordering::Relaxed);
        remember(&mut w.memory, M::remembers(&n.code) * (pics.width as usize).div_ceil(B));
        w.pool.clear();
        w.pool.resize((self.pool.len() * lanes).div_ceil(8), ZEROS);
        let pool = std::slice::from_raw_parts_mut(w.pool.as_mut_ptr().cast::<u32>(), self.pool.len() * lanes);
        for (all, &number) in pool.chunks_exact_mut(lanes).zip(self.pool) {
            all.fill(number);
        }
        w.broken.clear();
        w.broken.resize(n.loops, 0);
        w.continued.clear();
        w.continued.resize(n.loops, 0);
        w.masked = 0;
        w.mask = [ZEROS; B / 8];
        let beside = beside::<M>(job, std::ptr::null(), [0; 2]);
        if let Some(m) = &self.middles {
            m.begin::<M>(&mut w.room, these);
        }
        let high = self.middles.as_ref().map_or(1, |m| m.high());
        for (turn, y) in (begin..end).enumerate() {
            let row = pics.target.offset(pics.target_stride as isize * y as isize);
            if turn == 0 || n.row.is_some() {
                w.epoch += 1;
            }
            if let Some(k) = n.row {
                let at = (job.origin.1.wrapping_add(y) as f32 + 0.5).to_bits();
                std::slice::from_raw_parts_mut(w.pool.as_mut_ptr().cast::<u32>().add(k * lanes), lanes).fill(at);
            }
            match &self.middles {
                Some(m) => {
                    let mut room = std::mem::replace(&mut w.room, Room::new());
                    if job.runs(y).next().is_some() {
                        m.row::<M>(&mut room, job, y, turn % high, row, &mut |from, to| {
                            for (first, end) in job.runs(y).filter_map(|run| within(run, from, to)) {
                                self.columns(w, &beside, these, row, first, end);
                            }
                        });
                    }
                    if high > 1 && ((turn + 1) % high == 0 || y + 1 == end) {
                        m.together::<M>(&mut room, job);
                    }
                    w.room = room;
                }
                None => job.runs(y).for_each(|(from, to)| self.columns(w, &beside, these, row, from as i32, to as i32)),
            }
        }
    }

    /// The columns of a row from one to before another, by the ordinary program.
    unsafe fn columns(&self, w: &mut Work, beside: &Beside, turn: u64, row: *mut f32, from: i32, to: i32) {
        let lanes = M::LANES;
        let (n, job) = (self.native, self.job);
        let homes = w.homes.as_mut_ptr().cast::<u32>();
        let each = M::remembers(&n.code);
        let memory = if each == 0 { Memory::NONE } else { Memory { at: w.memory.as_mut_ptr().cast(), turn, before: &raw mut w.before } };
        {
            let (mut x0, width) = (from, to);
            while x0 < width {
                let valid = (width - x0).min(B as i32) as usize;
                let count = valid.div_ceil(lanes);
                if let Some(h) = n.across {
                    for g in 0..count {
                        let lane = homes.add(M::home(n.homes, g, h) * lanes);
                        for l in 0..lanes {
                            *lane.add(l) = (job.origin.0.wrapping_add(x0).wrapping_add((g * lanes + l) as i32) as f32 + 0.5).to_bits();
                        }
                    }
                }
                let full = if valid == B { !0 } else { (1u64 << valid) - 1 };
                w.discarded = 0;
                w.before = 0;
                Going { n, w, beside, count, memory: memory.on(x0 as usize / B, each) }.block(0, full);
                for first in (0..valid).step_by(4) {
                    let mut c = n.result.map(|h| _mm_loadu_ps(homes.add(n.home(first, lanes, h)).cast()));
                    let [r, g, b, a] = &mut c;
                    _MM_TRANSPOSE4_PS(r, g, b, a);
                    let gone = w.discarded >> first & 15;
                    let left = valid - first;
                    let to = row.add((x0 as usize + first) * 4);
                    if gone == 0 && left >= 4 {
                        for (k, c) in c.into_iter().enumerate() {
                            _mm_storeu_ps(to.add(k * 4), c);
                        }
                        continue;
                    }
                    for (k, c) in c.into_iter().enumerate().take(left) {
                        _mm_storeu_ps(to.add(k * 4), if gone >> k & 1 != 0 { _mm_setzero_ps() } else { c });
                    }
                }
                x0 += B as i32;
            }
        }
    }
}

impl<M: Maker> Native<M> {
    /// Where the numbers of four pixels from `first` on lie of a home.
    #[inline(always)]
    fn home(&self, first: usize, lanes: usize, home: usize) -> usize {
        M::home(self.homes, first / lanes, home) * lanes + first % lanes
    }
}

impl<M: Maker> Going<'_, M> {
    /// The pixels whose number in a home is not 0.
    unsafe fn bits_of(&self, home: u32) -> u64 {
        let zero = _mm_setzero_si128();
        let homes = self.w.homes.as_ptr().cast::<u32>();
        let mut m = 0;
        for first in (0..self.count * M::LANES).step_by(4) {
            let v = _mm_loadu_si128(homes.add(self.n.home(first, M::LANES, home as usize)).cast());
            let zeros = _mm_movemask_ps(_mm_castsi128_ps(_mm_cmpeq_epi32(v, zero)));
            m |= ((!zeros & 15) as u64) << first;
        }
        m
    }
    fn mask_for(&mut self, cur: u64) {
        if self.w.masked != cur {
            self.w.masked = cur;
            for (l, m) in self.w.mask.iter_mut().flat_map(|m| &mut m.0).enumerate() {
                *m = 0u32.wrapping_sub((cur >> l & 1) as u32);
            }
        }
    }

    /// As `Machine::block`: the pixels still going after it.
    unsafe fn block(&mut self, b: usize, mut cur: u64) -> u64 {
        let n = self.n;
        for step in &n.blocks[b] {
            if cur == 0 {
                break;
            }
            match *step {
                Step::Piece(at, masked) => {
                    if masked {
                        self.mask_for(cur);
                    }
                    let w = &mut *self.w;
                    let sizes = [n.pool.len(), n.homes, n.slots.max(1)].map(|k| k * M::LANES);
                    M::go(
                        &n.code,
                        at,
                        Given { homes: w.homes.as_mut_ptr().cast(), pool: w.pool.as_ptr().cast(), mask: w.mask.as_ptr().cast(), beside: self.beside, count: self.count, slots: w.slots.as_mut_ptr().cast(), sizes, wide: 1, epoch: w.epoch, memory: self.memory },
                    );
                }
                Step::If { home, then, other } => {
                    let c = self.bits_of(home);
                    let (yes, no) = (cur & c, cur & !c);
                    let mut out = 0;
                    if yes != 0 {
                        out |= self.block(then, yes);
                    }
                    if no != 0 {
                        out |= self.block(other, no);
                    }
                    cur = out;
                }
                Step::Loop { test, body, step, home, first, number } => {
                    let (mut active, mut exited) = (cur, 0);
                    self.w.broken[number] = 0;
                    let mut turns = 0;
                    loop {
                        if first {
                            self.test(test, home, &mut active, &mut exited);
                        }
                        if active == 0 {
                            break;
                        }
                        self.w.continued[number] = 0;
                        active = self.block(body, active) | self.w.continued[number];
                        if active == 0 {
                            break;
                        }
                        self.block(step, active);
                        if !first {
                            self.test(test, home, &mut active, &mut exited);
                        }
                        if active == 0 {
                            break;
                        }
                        turns += 1;
                        if turns >= super::super::machine::MOST_TURNS {
                            exited |= active;
                            break;
                        }
                    }
                    cur &= (exited | self.w.broken[number]) & !self.w.discarded;
                }
                Step::Call(body) => {
                    self.block(body, cur);
                    cur &= !self.w.discarded;
                }
                Step::Break(l) => {
                    self.w.broken[l] |= cur;
                    cur = 0;
                }
                Step::Continue(l) => {
                    self.w.continued[l] |= cur;
                    cur = 0;
                }
                Step::Return => cur = 0,
                Step::Discard => {
                    self.w.discarded |= cur;
                    cur = 0;
                }
            }
        }
        cur
    }
    unsafe fn test(&mut self, b: usize, home: Option<u32>, active: &mut u64, exited: &mut u64) {
        self.block(b, *active);
        let Some(h) = home else { return };
        let go = *active & self.bits_of(h);
        *exited |= *active & !go;
        *active = go;
    }
}
