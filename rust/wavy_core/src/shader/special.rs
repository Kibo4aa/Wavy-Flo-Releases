//! A shader made for the choices of one run.
//!
//! What the inputs alone decide -- which kind of noise, how many octaves, how
//! often a loop turns -- is the same for every pixel, yet the program asks it
//! again for each group of them. Here it is asked once: the program is walked
//! with the run's inputs, every branch and loop they decide is taken there and
//! then, and what is left is a program of the work itself, mostly one straight
//! line. It holds for every run that decides the same; `decisions` says which
//! numbers have to come out how, so that a slider that moves needs no new one
//! until it changes the way taken.
//!
//! The numbers are the machine's own: what is worked out here goes through its
//! instructions, and stays an instruction of the new program's prologue.

use super::machine::Single;
use super::ops::*;
use super::{Block, Ins, Node, Program, NT};
use std::collections::HashMap;

/// The most a program may grow by, in instructions, before it is left as it was.
const MOST: usize = 40_000;
/// The most one loop may be written out to; one longer stays a loop.
const MOST_LOOP: usize = 12_000;
const MOST_TURNS: i32 = 512;

/// How many registers an instruction reads through a, b and c.
pub(super) fn operands(op: Op) -> usize {
    use Op::*;
    match op {
        UVALUE | HOST => 0,
        SEL | FMIX | FCLAMP | FSMOOTH | ICLAMP | UCLAMP => 3,
        FADD | FSUB | FMUL | FDIV | FMIN | FMAX | FATAN2 | FPOW | FMOD | FSTEP | FLT | FLE | FGT | FGE | FEQ | FNE | IADD | ISUB | IMUL | IDIV
        | IMOD | IMIN | IMAX | UDIV | UMOD | UMIN | UMAX | IAND | IOR | IXOR | ISHL | ISHR | USHR | ILT | ILE | IGT | IGE | IEQ | INE | ULT | ULE
        | UGT | UGE | SCATTER | TEXEL | TEXTURE => 2,
        _ => 1,
    }
}

/// Every register an instruction writes.
pub(super) fn written(p: &Program, i: &Ins, mut to: impl FnMut(i32)) {
    match i.op {
        Op::SCATTER => p.lists[i.e as usize..(i.e + i.c) as usize].iter().for_each(|&r| to(r)),
        Op::TEXEL | Op::TEXTURE => p.lists[i.e as usize..i.e as usize + 4].iter().for_each(|&r| to(r)),
        _ => to(i.d),
    }
}

pub struct Special {
    pub program: Program,
    /// Registers of its prologue, and whether each is something or 0 when the
    /// program is the right one.
    pub decisions: Vec<(i32, bool)>,
}

enum Stop {
    /// This loop has to stay one.
    Loop(i32),
    /// Too much of it: the program stays as it was.
    Big,
}

enum End {
    Falls,
    /// No pixel goes on from here.
    Gone,
    Return,
    Break(i32),
    Continue(i32),
}

struct OpenCall {
    body: u32,
    splits: usize,
    /// Some pixels returned before others: it stays a call.
    kept: bool,
}

struct OpenLoop {
    number: i32,
    splits: usize,
    /// The loop's node when it stays a loop.
    kept: Option<[u32; 3]>,
}

struct Maker<'a> {
    p: &'a Program,
    single: Single,
    /// By register of `p`: the register that holds its number, the same for
    /// every pixel, or -1.
    known: Vec<i32>,
    /// Known, and not yet in the register itself -- of every pixel there is.
    stale: Vec<bool>,
    /// Those that were put in it, one after another.
    settled: Vec<i32>,
    /// By register of the new program: its number, where known.
    bits: Vec<u32>,
    /// ... and whether it is that in every run, made of constants alone.
    fixed: Vec<bool>,
    constants: Vec<(i32, u32)>,
    slice: Vec<Ins>,
    numbered: HashMap<(Op, i32, i32, i32), i32>,
    out: Vec<Block>,
    at: u32,
    decisions: Vec<(i32, bool)>,
    writes: Vec<Option<Vec<i32>>>,
    calls: Vec<OpenCall>,
    loops: Vec<OpenLoop>,
    /// How many ifs and loops that not every pixel goes through alike the walk is inside.
    splits: usize,
    /// Nodes written by which some pixels leave.
    leaves: usize,
    size: usize,
    steps: usize,
}

type Way<T> = Result<T, Stop>;

/// `bits` are the numbers of `p`'s constants and of what its prologue writes,
/// at this run's inputs; `single` works at the same inputs.
pub fn make(p: &Program, numbers: &[(i32, u32)], single: Single) -> Option<Special> {
    let regs = p.regs as usize;
    let mut m = Maker {
        p,
        single,
        known: vec![-1; regs],
        stale: vec![false; regs],
        settled: Vec::new(),
        bits: vec![0; regs],
        fixed: vec![false; regs],
        constants: p.constants.clone(),
        slice: Vec::new(),
        numbered: HashMap::new(),
        out: vec![Block::default()],
        at: 0,
        decisions: Vec::new(),
        writes: vec![None; p.blocks.len()],
        calls: vec![OpenCall { body: 0, splits: 0, kept: false }],
        loops: Vec::new(),
        splits: 0,
        leaves: 0,
        size: 0,
        steps: 0,
    };
    for &(r, bits) in numbers {
        m.known[r as usize] = r;
        m.bits[r as usize] = bits;
    }
    for &(r, _) in &p.constants {
        m.fixed[r as usize] = true;
    }
    for i in &p.prologue {
        if !matches!(i.op, Op::UVALUE | Op::HOST | Op::UGATHER | Op::GATHER | Op::SCATTER | Op::TEXEL | Op::TEXTURE) {
            m.fixed[i.d as usize] = [i.a, i.b, i.c][..operands(i.op)].iter().all(|&r| m.fixed[r as usize]);
        }
    }
    let mut partial = false;
    m.walk(0, &mut partial).ok()?;
    if m.calls[0].kept {
        return None; // a return outside any function
    }
    m.settle(&p.result, false).ok()?;
    for block in &mut m.out {
        join_code(block);
    }
    let mut prologue = p.prologue.clone();
    prologue.append(&mut m.slice);
    // What constants alone make is one too: whoever writes the instructions may look at it.
    for i in &prologue {
        if m.fixed[i.d as usize] && !matches!(i.op, Op::GATHER | Op::SCATTER | Op::TEXEL | Op::TEXTURE) {
            m.constants.push((i.d, m.bits[i.d as usize]));
        }
    }
    let program = Program {
        serial: super::next_serial(),
        regs: m.bits.len() as i32,
        constants: m.constants,
        prologue,
        blocks: m.out,
        lists: p.lists.clone(),
        loops: p.loops,
        is_main: true,
        result: p.result,
        value: -1,
        value_kind: K::Float,
        instructions: m.size as i32,
        ..Program::default()
    };
    Some(Special { program, decisions: m.decisions })
}

/// Straight pieces that follow each other become one.
fn join_code(block: &mut Block) {
    let mut nodes: Vec<Node> = Vec::with_capacity(block.nodes.len());
    for mut n in std::mem::take(&mut block.nodes) {
        if n.t == NT::Code {
            if n.code.is_empty() {
                continue;
            }
            if let Some(last) = nodes.last_mut().filter(|l| l.t == NT::Code) {
                last.code.append(&mut n.code);
                continue;
            }
        }
        nodes.push(n);
    }
    block.nodes = nodes;
}

impl Maker<'_> {
    fn node(&mut self, n: Node) {
        self.out[self.at as usize].nodes.push(n);
    }
    fn block(&mut self, nodes: Vec<Node>) -> u32 {
        self.out.push(Block { nodes });
        self.out.len() as u32 - 1
    }
    /// A new straight piece begins: the place to cut at, or to go back to.
    fn mark(&mut self) -> usize {
        self.node(Node::new(NT::Code));
        self.out[self.at as usize].nodes.len() - 1
    }
    fn emit(&mut self, i: Ins) -> Way<()> {
        self.size += 1;
        if self.size > MOST {
            return Err(Stop::Big);
        }
        let nodes = &mut self.out[self.at as usize].nodes;
        if nodes.last().map_or(true, |n| n.t != NT::Code) {
            nodes.push(Node::new(NT::Code));
        }
        if let Some(n) = nodes.last_mut() {
            n.code.push(i);
        }
        Ok(())
    }
    fn copy(&mut self, d: i32, a: i32, partial: bool) -> Way<()> {
        self.emit(Ins { op: if partial { Op::STORE } else { Op::MOV }, d, a, ..Ins::default() })
    }
    /// The registers named hold what is known of them, for the pixels here.
    fn settle(&mut self, regs: &[i32], partial: bool) -> Way<()> {
        for &r in regs {
            let k = self.known[r as usize];
            if k >= 0 && self.stale[r as usize] {
                self.copy(r, k, partial)?;
                self.stale[r as usize] = false;
                self.settled.push(r);
            }
        }
        Ok(())
    }
    fn forget(&mut self, regs: &[i32]) {
        for &r in regs {
            self.known[r as usize] = -1;
            self.stale[r as usize] = false;
        }
    }
    fn is(&mut self, r: i32, k: i32) {
        self.known[r as usize] = k;
        self.stale[r as usize] = k >= 0;
    }
    fn decide(&mut self, k: i32) -> bool {
        let yes = self.bits[k as usize] != 0;
        if !self.fixed[k as usize] && !self.decisions.contains(&(k, yes)) {
            self.decisions.push((k, yes));
        }
        yes
    }

    /// Every register written in a block or beneath it.
    fn writes_of(&mut self, b: u32) -> Vec<i32> {
        if let Some(w) = &self.writes[b as usize] {
            return w.clone();
        }
        let mut all = Vec::new();
        let p = self.p;
        for n in &p.blocks[b as usize].nodes {
            for i in &n.code {
                written(p, i, |r| all.push(r));
            }
            for child in [n.a, n.b, n.c] {
                if child != Node::NONE {
                    all.extend(self.writes_of(child));
                }
            }
        }
        all.sort_unstable();
        all.dedup();
        self.writes[b as usize] = Some(all.clone());
        all
    }
    fn writes_of_all(&mut self, blocks: &[u32]) -> Vec<i32> {
        let mut all: Vec<i32> = blocks.iter().flat_map(|&b| self.writes_of(b)).collect();
        all.sort_unstable();
        all.dedup();
        all
    }

    fn walk(&mut self, b: u32, partial: &mut bool) -> Way<End> {
        let p = self.p;
        for node in &p.blocks[b as usize].nodes {
            self.steps += 1 + node.code.len();
            if self.steps > 3_000_000 {
                return Err(Stop::Big);
            }
            let end = match node.t {
                NT::Code => {
                    for i in &node.code {
                        self.instruction(i, *partial)?;
                    }
                    End::Falls
                }
                NT::If => {
                    let k = self.known[node.cond as usize];
                    if k >= 0 {
                        let yes = self.decide(k);
                        self.walk(if yes { node.a } else { node.b }, partial)?
                    } else {
                        self.both(node, partial)?
                    }
                }
                NT::Loop => self.turns(node, partial)?,
                NT::Call => self.call(node, partial)?,
                NT::Return => {
                    let call = self.calls.last().map_or((0, 0, false), |c| (c.body, c.splits, c.kept));
                    if self.splits > call.1 {
                        let w = self.writes_of(call.0);
                        self.settle(&w, true)?;
                        self.leave(Node::new(NT::Return));
                        if let Some(c) = self.calls.last_mut() {
                            c.kept = true;
                        }
                        End::Gone
                    } else {
                        if call.2 {
                            let w = self.writes_of(call.0);
                            self.settle(&w, true)?;
                        }
                        End::Return
                    }
                }
                NT::Break | NT::Continue => {
                    let Some(l) = self.loops.iter().find(|l| l.number == node.loop_) else { return Err(Stop::Big) };
                    match (l.kept, self.splits > l.splits) {
                        (Some(blocks), _) => {
                            let w = self.writes_of_all(&blocks);
                            self.settle(&w, true)?;
                            let mut n = Node::new(node.t);
                            n.loop_ = node.loop_;
                            self.leave(n);
                            End::Gone
                        }
                        (None, true) => return Err(Stop::Loop(node.loop_)),
                        (None, false) if node.t == NT::Break => End::Break(node.loop_),
                        _ => End::Continue(node.loop_),
                    }
                }
                NT::Discard => {
                    self.node(Node::new(NT::Discard));
                    End::Gone
                }
            };
            if !matches!(end, End::Falls) {
                return Ok(end);
            }
        }
        Ok(End::Falls)
    }
    fn leave(&mut self, n: Node) {
        self.leaves += 1;
        self.node(n);
    }

    /// An if some pixels take one way and some the other.
    fn both(&mut self, node: &Node, partial: &mut bool) -> Way<End> {
        let w = self.writes_of_all(&[node.a, node.b]);
        let (known, stale) = (self.known.clone(), self.stale.clone());
        let (outer, leaves) = (self.at, self.leaves);
        let (then, other) = (self.block(Vec::new()), self.block(Vec::new()));
        let mut n = Node::new(NT::If);
        (n.cond, n.a, n.b) = (node.cond, then, other);
        self.node(n);
        self.splits += 1;
        self.at = then;
        let mut inside = true;
        let first = matches!(self.walk(node.a, &mut inside)?, End::Falls);
        let after = (std::mem::replace(&mut self.known, known), std::mem::replace(&mut self.stale, stale));
        self.at = other;
        let mut inside = true;
        let second = matches!(self.walk(node.b, &mut inside)?, End::Falls);
        self.splits -= 1;
        match (first, second) {
            (true, true) => {
                // Both go on: what either wrote is in its register again.
                self.settle(&w, true)?;
                let here = (std::mem::replace(&mut self.known, after.0), std::mem::replace(&mut self.stale, after.1));
                self.at = then;
                self.settle(&w, true)?;
                for &r in &w {
                    let r = r as usize;
                    if self.known[r] != here.0[r] {
                        self.known[r] = -1;
                    }
                }
                // (Put in its register for the pixels of one side is not for all.)
                for (stale, beside) in self.stale.iter_mut().zip(&here.1) {
                    *stale |= beside;
                }
            }
            (true, false) => (self.known, self.stale) = after,
            _ => {}
        }
        self.at = outer;
        *partial |= self.leaves != leaves;
        Ok(if first || second { End::Falls } else { End::Gone })
    }

    fn call(&mut self, node: &Node, partial: &mut bool) -> Way<End> {
        let (start, settled) = (self.mark(), self.settled.len());
        self.calls.push(OpenCall { body: node.a, splits: self.splits, kept: false });
        let before = *partial;
        let end = self.walk(node.a, partial)?;
        let kept = self.calls.pop().is_some_and(|c| c.kept);
        if kept {
            let w = self.writes_of(node.a);
            if matches!(end, End::Falls) {
                self.settle(&w, true)?;
            }
            let nodes = self.out[self.at as usize].nodes.split_off(start);
            let mut n = Node::new(NT::Call);
            n.a = self.block(nodes);
            self.node(n);
            // What was put in a register once some pixels had returned is not
            // there for those.
            for &r in &self.settled[settled..] {
                self.stale[r as usize] = self.known[r as usize] >= 0;
            }
            self.forget(&w);
        } else if matches!(end, End::Gone) {
            return Ok(End::Gone); // every pixel discarded
        }
        *partial = before;
        Ok(End::Falls)
    }

    /// A loop: written out turn by turn while the inputs alone decide how it
    /// goes, else kept.
    fn turns(&mut self, node: &Node, partial: &mut bool) -> Way<End> {
        let start = self.mark();
        let (known, stale, was) = (self.known.clone(), self.stale.clone(), *partial);
        let marks = (self.out.len(), self.decisions.len(), self.calls.len(), self.loops.len(), self.splits, self.leaves, self.size, self.at);
        let kept = self.calls.last().is_some_and(|c| c.kept);
        match self.unrolled(node, partial) {
            Err(Stop::Loop(number)) if number == node.loop_ => {}
            done => return done,
        }
        // Back to where it began, and as a loop after all.
        (self.known, self.stale, *partial) = (known, stale, was);
        self.out.truncate(marks.0);
        self.decisions.truncate(marks.1);
        self.calls.truncate(marks.2);
        self.loops.truncate(marks.3);
        (self.splits, self.leaves, self.size, self.at) = (marks.4, marks.5, marks.6, marks.7);
        if let Some(c) = self.calls.last_mut() {
            c.kept = kept;
        }
        self.out[self.at as usize].nodes.truncate(start + 1);
        self.out[self.at as usize].nodes[start].code.clear();
        self.looped(node, partial)
    }

    fn unrolled(&mut self, node: &Node, partial: &mut bool) -> Way<End> {
        let number = node.loop_;
        self.loops.push(OpenLoop { number, splits: self.splits, kept: None });
        let size = self.size;
        let mut turns = 0;
        loop {
            if (node.cond_first || turns > 0) && !self.goes_on(node, partial)? {
                break;
            }
            match self.walk(node.b, partial)? {
                End::Falls => {}
                End::Continue(l) if l == number => {}
                End::Break(l) if l == number => break,
                end => {
                    self.loops.pop();
                    return Ok(end);
                }
            }
            self.walk(node.c, partial)?;
            turns += 1;
            if turns > MOST_TURNS || self.size - size > MOST_LOOP {
                return Err(Stop::Loop(number));
            }
        }
        self.loops.pop();
        Ok(End::Falls)
    }
    fn goes_on(&mut self, node: &Node, partial: &mut bool) -> Way<bool> {
        self.walk(node.a, partial)?;
        if node.cond_reg < 0 {
            return Ok(true);
        }
        match self.known[node.cond_reg as usize] {
            k if k >= 0 => Ok(self.decide(k)),
            _ => Err(Stop::Loop(node.loop_)),
        }
    }

    fn looped(&mut self, node: &Node, partial: &mut bool) -> Way<End> {
        let blocks = [node.a, node.b, node.c];
        let w = self.writes_of_all(&blocks);
        self.settle(&w, *partial)?;
        self.forget(&w);
        let (known, stale) = (self.known.clone(), self.stale.clone());
        let (outer, leaves) = (self.at, self.leaves);
        let made = [self.block(Vec::new()), self.block(Vec::new()), self.block(Vec::new())];
        let mut n = Node::new(NT::Loop);
        (n.a, n.b, n.c) = (made[0], made[1], made[2]);
        (n.cond_reg, n.cond_first, n.loop_) = (node.cond_reg, node.cond_first, node.loop_);
        self.node(n);
        self.loops.push(OpenLoop { number: node.loop_, splits: self.splits, kept: Some(blocks) });
        self.splits += 1;
        for (from, to) in blocks.into_iter().zip(made) {
            (self.known, self.stale) = (known.clone(), stale.clone());
            self.at = to;
            let mut inside = true;
            let falls = matches!(self.walk(from, &mut inside)?, End::Falls);
            if from == node.a && node.cond_reg >= 0 {
                self.settle(&[node.cond_reg], true)?;
            }
            if falls {
                self.settle(&w, true)?;
            }
        }
        self.splits -= 1;
        self.loops.pop();
        self.at = outer;
        (self.known, self.stale) = (known, stale);
        *partial |= self.leaves != leaves;
        Ok(End::Falls)
    }

    fn instruction(&mut self, i: &Ins, partial: bool) -> Way<()> {
        let p = self.p;
        let named = |r: i32, known: &[i32]| if known[r as usize] >= 0 { known[r as usize] } else { r };
        match i.op {
            Op::MOV | Op::STORE => {
                let k = self.known[i.a as usize];
                if k >= 0 {
                    self.is(i.d, k);
                } else if i.d != i.a {
                    self.copy(i.d, i.a, partial && i.op == Op::STORE)?;
                    self.is(i.d, -1);
                }
            }
            Op::GATHER => {
                let list = &p.lists[i.e as usize..(i.e + i.c) as usize];
                let k = self.known[i.a as usize];
                if k >= 0 {
                    let from = list[(self.bits[k as usize] as i32).clamp(0, i.c - 1) as usize];
                    // Which one it is holds for this run: asked of every other.
                    self.exactly(k);
                    return self.instruction(&Ins { op: Op::MOV, d: i.d, a: from, ..Ins::default() }, partial);
                }
                self.settle(list, partial)?;
                self.emit(*i)?;
                self.is(i.d, -1);
            }
            Op::SCATTER => {
                let list = &p.lists[i.e as usize..(i.e + i.c) as usize];
                let k = self.known[i.a as usize];
                if k >= 0 {
                    let to = list[(self.bits[k as usize] as i32).clamp(0, i.c - 1) as usize];
                    self.exactly(k);
                    return self.instruction(&Ins { op: Op::STORE, d: to, a: i.b, ..Ins::default() }, partial);
                }
                self.settle(list, partial)?;
                self.emit(Ins { b: named(i.b, &self.known), ..*i })?;
                self.forget(list);
            }
            Op::TEXEL | Op::TEXTURE => {
                let list = &p.lists[i.e as usize..i.e as usize + 4];
                self.emit(Ins { a: named(i.a, &self.known), b: named(i.b, &self.known), ..*i })?;
                self.forget(list);
            }
            // To the power of 1, as a gradient's colours are mixed that meet in the
            // middle: the number itself. (Of all the program works out nothing costs as
            // much; that is worth a program that holds for this power alone.)
            Op::FPOW if self.power_of_one(i) => {
                return self.instruction(&Ins { op: Op::MOV, d: i.d, a: i.a, ..Ins::default() }, partial);
            }
            op => {
                let n = operands(op);
                let mut o = [i.a, i.b, i.c];
                let mut all = true;
                for r in &mut o[..n] {
                    let k = self.known[*r as usize];
                    all &= k >= 0;
                    *r = if k >= 0 { k } else { *r };
                }
                if !all {
                    self.emit(Ins { a: o[0], b: o[1], c: o[2], ..*i })?;
                    self.is(i.d, -1);
                    return Ok(());
                }
                let key = (op, o[0], o[1], o[2]);
                let k = match self.numbered.get(&key) {
                    Some(&k) => k,
                    None => {
                        let bit = |r: i32| self.bits.get(r as usize).copied().unwrap_or(0);
                        let v = match n {
                            0 => self.single.work(op, 0, 0, 0, i),
                            1 => self.single.work(op, bit(o[0]), 0, 0, i),
                            2 => self.single.work(op, bit(o[0]), bit(o[1]), 0, i),
                            _ => self.single.work(op, bit(o[0]), bit(o[1]), bit(o[2]), i),
                        };
                        let k = self.bits.len() as i32;
                        self.bits.push(v);
                        let fixed = !matches!(op, Op::UVALUE | Op::HOST | Op::UGATHER) && o[..n].iter().all(|&r| self.fixed[r as usize]);
                        self.fixed.push(fixed);
                        if self.slice.len() > MOST {
                            return Err(Stop::Big);
                        }
                        self.slice.push(Ins { d: k, a: o[0], b: o[1], c: o[2], ..*i });
                        self.numbered.insert(key, k);
                        k
                    }
                };
                self.is(i.d, k);
            }
        }
        Ok(())
    }

    /// Whether a number is raised to the power of 1, and it is not one that all pixels
    /// share. Asked either way: a program made for another power is not this one's.
    fn power_of_one(&mut self, i: &Ins) -> bool {
        let k = self.known[i.b as usize];
        if k < 0 || self.known[i.a as usize] >= 0 {
            return false;
        }
        let one = 1f32.to_bits();
        if self.fixed[k as usize] {
            return self.bits[k as usize] == one;
        }
        let same = self.compared(k, one);
        self.decide(same)
    }

    /// The program holds only where this number is the one it is now: asked
    /// as a comparison with it, a constant.
    fn exactly(&mut self, k: i32) {
        if self.fixed[k as usize] {
            return;
        }
        let d = self.compared(k, self.bits[k as usize]);
        self.decide(d);
    }

    /// The register that says whether a number is the constant of these bits.
    fn compared(&mut self, k: i32, bits: u32) -> i32 {
        let key = (Op::IEQ, k, -1, bits as i32);
        if let Some(&d) = self.numbered.get(&key) {
            return d;
        }
        let c = self.bits.len() as i32;
        self.bits.extend([bits, u32::from(self.bits[k as usize] == bits)]);
        self.fixed.extend([true, false]);
        self.constants.push((c, bits));
        self.slice.push(Ins { op: Op::IEQ, d: c + 1, a: k, b: c, ..Ins::default() });
        self.numbered.insert(key, c + 1);
        c + 1
    }
}
