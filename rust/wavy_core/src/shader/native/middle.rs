//! The middle of a row, worked out by what its pixels have in common.
//!
//! What a shader works out for a pixel hangs on its column, on its row, or on
//! the pictures. What hangs on the row alone need be worked out but once a
//! row. What hangs on the column alone is, over long stretches of a row, the
//! same (whether the twelfth pixel to the left is inside the picture) or one
//! more from each column to the next (which pixel that is). Nothing of this is
//! read out of the shader: both are worked out for every column and every row
//! before anything is drawn, by instructions of their own, and looked at. The
//! stretches over which it goes as it did when the program was made are drawn
//! by a program in which it is settled:
//!
//! - what is read one pixel further in each column is read as it lies in the
//!   picture, `LANES` pixels at a time, and nothing is asked of edges: where a
//!   row goes past one, a copy of it with nothing beyond is read instead;
//! - what every pixel would work out of the same neighbours -- how much each of
//!   27 glows -- is worked out once for each and kept for the row (a window);
//! - what is done alike to all four channels is done to the pixels as they
//!   lie, not turned into channels and back;
//! - where each step waits for the one before -- a sum over 27 neighbours -- two
//!   lots of pixels are drawn at once, one going on while the other waits.
//!
//! What is left of a row is the ordinary program's.

use super::maker::{Has, Place};
use super::plan::weight;
use super::pool::{Number, Pool};
use super::values::{whole, Def, Homes, Piece, Writer, NONE, P, V};
use super::super::Program;
use std::collections::HashMap;

const COLUMN: u8 = 1;
const ROW: u8 = 2;
const PIXELS: u8 = 4;

/// Fewer pixels read one further in each column are not worth a middle.
const FEWEST_READS: usize = 3;
/// More that hang on the column or the row alone are not looked at.
const MOST_CUTS: usize = 1500;
/// Of what is worked out alike for its neighbours, so many are worth keeping it.
const FEWEST_ALIKE: usize = 3;

/// A program made whole, and where what hangs on the column alone, or on the
/// row alone, goes into the rest.
pub struct Cuts {
    defs: Vec<Def>,
    result: [V; 4],
    pub columns: Vec<V>,
    pub rows: Vec<V>,
    column_of: Vec<u32>,
    row_of: Vec<u32>,
    /// By value: every bit set or none.
    mask: Vec<bool>,
}

fn live(defs: &[Def], roots: &[V]) -> Vec<bool> {
    let mut used = vec![false; defs.len()];
    for &v in roots {
        used[v as usize] = true;
    }
    for v in (0..defs.len()).rev() {
        if used[v] {
            for i in defs[v].inputs() {
                used[i as usize] = true;
            }
        }
    }
    used
}

/// None where there is nothing in it to gain.
pub fn cuts(p: &Program, has: Has, pool: &mut Pool) -> Option<Cuts> {
    let (defs, result) = whole(p, has, pool)?;
    let used = live(&defs, &result);
    let n = defs.len();
    let mut hangs = vec![0u8; n];
    let mut mask = vec![false; n];
    for (v, d) in defs.iter().enumerate() {
        use P::*;
        let inputs = d.inputs().fold(0, |on, i| on | hangs[i as usize]);
        hangs[v] = match d.op {
            Pool if pool.all[d.imm as usize] == Number::Row => ROW,
            Home => COLUMN,
            Texel | Mask => PIXELS,
            _ => inputs,
        };
        mask[v] = match d.op {
            FEq | FGe | FGt | IEq | IGe | IGt | UGe | UGt => true,
            And | Or | Xor | AndNot | Not => d.inputs().all(|i| mask[i as usize]),
            Pool => matches!(pool.bits(d.imm), Some(0 | u32::MAX)),
            _ => false,
        };
    }
    let mut c = Cuts { result, columns: Vec::new(), rows: Vec::new(), column_of: vec![NONE; n], row_of: vec![NONE; n], mask, defs };
    let mut near = 0;
    let goes_in = |c: &mut Cuts, v: V, place: bool| {
        let (v, hangs) = (v as usize, hangs[v as usize]);
        if hangs == COLUMN && c.column_of[v] == NONE {
            c.column_of[v] = c.columns.len() as u32;
            c.columns.push(v as V);
        } else if hangs & !ROW == 0 && c.row_of[v] == NONE && (place || c.defs[v].op != P::Pool) {
            c.row_of[v] = c.rows.len() as u32;
            c.rows.push(v as V);
        }
    };
    for v in 0..n {
        if !used[v] || hangs[v] & PIXELS == 0 && hangs[v] != COLUMN | ROW {
            continue;
        }
        let d = c.defs[v];
        for i in d.inputs() {
            goes_in(&mut c, i, d.op == P::Texel);
        }
        if d.op == P::Texel && hangs[d.a[0] as usize] == COLUMN && hangs[d.a[1] as usize] & !ROW == 0 {
            near += 1;
        }
    }
    for v in result {
        goes_in(&mut c, v, false);
    }
    (near >= FEWEST_READS * 3 && c.columns.len() + c.rows.len() <= MOST_CUTS).then_some(c)
}

impl Cuts {
    /// What hangs on the column, worked out: into the homes after the column's.
    pub fn across(&self) -> Piece {
        Piece { defs: self.defs.clone(), outs: self.columns.iter().zip(1..).map(|(&v, k)| (Place::Home(k), v)).collect() }
    }
    pub fn down(&self) -> Piece {
        Piece { defs: self.defs.clone(), outs: self.rows.iter().zip(0..).map(|(&v, k)| (Place::Home(k), v)).collect() }
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind {
    /// It comes out so, or the program is not for there.
    Settled(u32),
    /// The same all along a stretch, or all along the row.
    Same,
    /// One more in each column.
    Steps,
    /// Where it is set nothing is read.
    Guards,
    /// Worked out for each pixel after all.
    Varies,
}

/// Pixels read one further in each column.
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub struct Read {
    pub picture: u32,
    /// Which of the columns' numbers says where across, and which of the rows' where down.
    pub x: u32,
    pub y: u32,
    /// Those of the rows' numbers that say nothing is read.
    pub unless: Vec<u32>,
}

/// A picture, the number that says where across it is read, and the masks.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Outside {
    pub picture: u32,
    pub x: u32,
    pub masks: Vec<u32>,
}

/// What is worked out once for all that read it.
pub struct Window {
    pub piece: Piece,
    /// The rows it reads (their `x` says nothing).
    pub reads: Vec<Read>,
    pub outs: usize,
    /// Which of the columns' numbers say where its readers read.
    pub xs: Vec<u32>,
}

/// A row a window made, read from.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct Kept {
    pub window: u32,
    pub out: u32,
    pub x: u32,
}

pub struct Middle {
    /// The columns' numbers that have to come out so, that are the same along
    /// a stretch, and that go up by one.
    pub settled: Vec<(u32, u32)>,
    pub same: Vec<u32>,
    pub steps: Vec<u32>,
    /// The rows' numbers that have to come out so.
    pub settled_rows: Vec<(u32, u32)>,
    /// Of the columns' numbers (the rows'), pairs that have to be the same.
    pub alike: Vec<(u32, u32)>,
    pub alike_rows: Vec<(u32, u32)>,
    /// Masks of the columns' that may be set only where what they keep from
    /// being read lies outside its picture, across.
    pub outside: Vec<Outside>,
    pub windows: Vec<Window>,
    /// What the body goes along: these pixels, the picture it draws, these rows.
    pub body: Piece,
    pub reads: Vec<Read>,
    pub kept: Vec<Kept>,
    /// The body asks which column it is at.
    pub asks_column: bool,
    /// How many times `LANES` pixels the body draws at once.
    pub wide: usize,
}

/// What the numbers of the columns and the rows were, by number.
pub struct Looked<'a> {
    pub columns: &'a [u32],
    pub width: usize,
    pub rows: &'a [u32],
    pub height: usize,
    /// Where across each picture begins, and how wide it is.
    pub lie: [(i32, i32); 2],
}

/// Whether a place across (down) is in a picture that begins at `first` and
/// is so wide (high).
pub fn inside(at: u32, first: i32, wide: i32) -> bool {
    at.wrapping_sub(first as u32) < wide.max(0) as u32
}

/// By number, the first that came out the same everywhere: a tap a shader puts
/// `along * i` from here reads in this row at any `i` when it goes across.
fn firsts<'a>(kinds: &[Kind], of: impl Fn(usize) -> &'a [u32], asked: impl Fn(Kind) -> bool) -> Vec<u32> {
    let mut known: HashMap<&[u32], u32> = HashMap::new();
    kinds.iter().enumerate().map(|(k, &kind)| if asked(kind) { *known.entry(of(k)).or_insert(k as u32) } else { k as u32 }).collect()
}

impl Cuts {
    /// How the columns' numbers go, where long stretches of them do.
    pub fn columns_go(&self, looked: &Looked) -> Option<Vec<Kind>> {
        let w = looked.width;
        let column = |k: usize| &looked.columns[k * w..][..w];
        let most = 6 + w / 64;
        let breaks = |k: usize, by: u32| column(k).windows(2).filter(|p| p[1] != p[0].wrapping_add(by)).count();
        let mut columns: Vec<Kind> = (0..self.columns.len())
            .map(|k| {
                if breaks(k, 0) <= most {
                    if self.mask[self.columns[k] as usize] { Kind::Settled(often(column(k))) } else { Kind::Same }
                } else if breaks(k, 1) <= most {
                    Kind::Steps
                } else {
                    Kind::Varies
                }
            })
            .collect();
        // Masks that keep what lies outside from being read, which is nothing
        // anyway, need not be asked.
        let guards = self.guards(|v| self.near(&columns, v));
        let mut asked = vec![false; columns.len()];
        let mut kept: Vec<(usize, Vec<u32>)> = Vec::new();
        for (v, d) in self.defs.iter().enumerate() {
            if d.op == P::AndNot && self.near(&columns, d.a[0]) {
                let mut masks = Vec::new();
                self.masks_of(d.a[1], &mut masks);
                masks.retain(|&k| self.mask[self.columns[k as usize] as usize]);
                kept.push((v, masks));
            }
        }
        for (v, masks) in kept {
            let texel = &self.defs[self.defs[v].a[0] as usize];
            let (left, wide) = looked.lie[(texel.imm / 4) as usize];
            let x = column(self.column_of[texel.a[0] as usize] as usize);
            let wrong = (0..w).filter(|&c| inside(x[c], left, wide) && masks.iter().any(|&k| column(k as usize)[c] != 0)).count();
            if wrong * 8 > w {
                masks.iter().for_each(|&k| asked[k as usize] = true);
            }
        }
        for (k, kind) in columns.iter_mut().enumerate() {
            if matches!(kind, Kind::Settled(_) | Kind::Varies) && !asked[k] && self.mask[self.columns[k] as usize] && guards[self.columns[k] as usize] {
                *kind = Kind::Guards;
            }
        }
        // What breaks a row most often is given up until long stretches are left.
        for _ in 0..8 {
            let mut cut = vec![false; w];
            let mut worst = (0, usize::MAX);
            for (k, kind) in columns.iter().enumerate() {
                let c = column(k);
                let mut count = 0;
                for x in 0..w {
                    let broken = match *kind {
                        Kind::Settled(so) => c[x] != so,
                        Kind::Same => x > 0 && c[x] != c[x - 1],
                        Kind::Steps => x > 0 && c[x] != c[x - 1].wrapping_add(1),
                        _ => false,
                    };
                    cut[x] |= broken;
                    count += usize::from(broken);
                }
                if count > worst.0 {
                    worst = (count, k);
                }
            }
            let good: usize = cut.split(|&c| c).map(<[bool]>::len).filter(|&n| n >= SHORTEST).sum();
            if good * 2 >= w {
                return Some(columns);
            }
            *columns.get_mut(worst.1)? = Kind::Varies;
        }
        None
    }
    /// Whether a value is read one pixel further in each column.
    fn near(&self, columns: &[Kind], v: V) -> bool {
        let d = &self.defs[v as usize];
        d.op == P::Texel && self.row_of[d.a[1] as usize] != NONE && self.column_of[d.a[0] as usize] != NONE && columns[self.column_of[d.a[0] as usize] as usize] == Kind::Steps
    }
    /// The columns' masks a mask consists of.
    fn masks_of(&self, m: V, of: &mut Vec<u32>) {
        let (column, d) = (self.column_of[m as usize], &self.defs[m as usize]);
        if column != NONE {
            of.push(column);
        } else if d.op == P::Or && self.row_of[m as usize] == NONE {
            self.masks_of(d.a[0], of);
            self.masks_of(d.a[1], of);
        }
    }
    /// Which masks only keep pixels from being read.
    fn guards(&self, near: impl Fn(V) -> bool) -> Vec<bool> {
        let used = live(&self.defs, &self.result);
        let mut guards = vec![true; self.defs.len()];
        for &v in &self.result {
            guards[v as usize] = false;
        }
        for v in (0..self.defs.len()).rev() {
            if !used[v] {
                continue;
            }
            let d = &self.defs[v];
            for i in d.inputs() {
                let only = match d.op {
                    P::Or => guards[v],
                    P::AndNot => i == d.a[1] && i != d.a[0] && near(d.a[0]),
                    _ => false,
                };
                guards[i as usize] &= only;
            }
        }
        guards
    }
    fn rows_go(&self, columns: &[Kind], looked: &Looked) -> Vec<Kind> {
        let guards = self.guards(|v| self.near(columns, v));
        let h = looked.height;
        (0..self.rows.len())
            .map(|k| {
                let v = self.rows[k] as usize;
                if !self.mask[v] || self.defs[v].op == P::Pool {
                    Kind::Same
                } else if guards[v] {
                    Kind::Guards
                } else {
                    Kind::Settled(often(&looked.rows[k * h..][..h]))
                }
            })
            .collect()
    }

    /// The program for stretches where what was looked at goes as it does there
    /// for the most part. None where it would be no lighter than `ordinary`.
    /// `registers`: how many a body has for what it works out.
    pub fn middle(&self, p: &Program, (has, registers): (Has, usize), pool: &mut Pool, columns: Vec<Kind>, looked: &Looked, ordinary: usize) -> Option<Middle> {
        let rows = self.rows_go(&columns, looked);
        let mut m = Making {
            cuts: self,
            first: firsts(&columns, |k| &looked.columns[k * looked.width..][..looked.width], |k| k == Kind::Steps),
            first_row: firsts(&rows, |k| &looked.rows[k * looked.height..][..looked.height], |k| matches!(k, Kind::Same | Kind::Guards)),
            columns,
            rows,
            reads: Vec::new(),
            known: HashMap::new(),
            settled: Vec::new(),
            same: Vec::new(),
            settled_rows: Vec::new(),
            alike: Vec::new(),
            alike_rows: Vec::new(),
            outside: Vec::new(),
        };
        let (defs, result) = m.settle(p, has, pool)?;
        let (defs, result, windows, kept) = windows(p, has, pool, defs, result, &m.reads);
        let (mut defs, outs, flat) = as_they_lie(p, has, pool, defs, result, &m.reads);
        let used = live(&defs, &outs);
        // Only the rows still gone along, numbered anew: the pixels, the
        // picture drawn, and what the windows keep.
        let (mut reads, mut rows) = (Vec::new(), Vec::new());
        let mut place: HashMap<(P, u32), u32> = HashMap::new();
        for (d, _) in defs.iter().zip(&used).filter(|(d, used)| **used && matches!(d.op, P::Near | P::Flat)) {
            place.entry((P::Near, d.imm >> 3)).or_insert_with(|| {
                reads.push(m.reads[(d.imm >> 3) as usize].clone());
                reads.len() as u32 - 1
            });
        }
        let target = reads.len() as u32;
        for (d, _) in defs.iter().zip(&used).filter(|(d, used)| **used && d.op == P::Plane) {
            place.entry((P::Plane, d.imm >> 1)).or_insert_with(|| {
                rows.push(kept[(d.imm >> 1) as usize]);
                target + rows.len() as u32
            });
        }
        let mut asks_column = false;
        let mut heavy = 0;
        for (d, _) in defs.iter_mut().zip(&used).filter(|(_, used)| **used) {
            match d.op {
                P::Near | P::Flat => d.imm = place[&(P::Near, d.imm >> 3)] * 8 + (d.imm & 7),
                P::Plane => d.imm = place[&(P::Plane, d.imm >> 1)] * 2,
                P::Home => asks_column = true,
                _ => {}
            }
            heavy += weight(d.op);
        }
        // (Those not read any more would have two of one number.)
        for (d, _) in defs.iter_mut().zip(&used).filter(|(_, used)| !**used) {
            *d = Def { op: P::Pool, a: [NONE; 4], imm: 0 };
        }
        let to = |k: u32| if flat { Place::Flat(target * 8 + k) } else { Place::Near(target * 8 + k) };
        let (defs, outs, wide) = match twice(p, has, pool, registers, &defs, &outs) {
            Some((defs, outs)) => (defs, outs, 2),
            None => (defs, outs.to_vec(), 1),
        };
        let body = Piece { defs, outs: outs.iter().zip(0..).map(|(&v, k)| (to(k), v)).collect() };
        heavy += windows.iter().map(|w| heavy_of(&w.piece)).sum::<usize>();
        if heavy * 5 > ordinary * 4 {
            return None;
        }
        let mut steps: Vec<u32> = reads.iter().map(|r| r.x).chain(windows.iter().flat_map(|w| w.xs.iter().copied())).collect();
        for all in [&mut m.alike, &mut m.alike_rows] {
            all.sort_unstable();
            all.dedup();
        }
        m.outside.sort_unstable();
        m.outside.dedup();
        steps.extend(m.outside.iter().map(|o| o.x));
        steps.sort_unstable();
        steps.dedup();
        Some(Middle { settled: m.settled, same: m.same, steps, settled_rows: m.settled_rows, alike: m.alike, alike_rows: m.alike_rows, outside: m.outside, windows, body, reads, kept: rows, asks_column, wide })
    }
}

/// A stretch shorter than this is the ordinary program's.
pub const SHORTEST: usize = 16;

fn often(all: &[u32]) -> u32 {
    if all.iter().filter(|&&v| v != 0).count() * 2 > all.len() { !0 } else { 0 }
}
pub fn heavy_of(piece: &Piece) -> usize {
    let roots: Vec<V> = piece.outs.iter().map(|o| o.1).collect();
    piece.defs.iter().zip(live(&piece.defs, &roots)).filter(|(_, used)| *used).map(|(d, _)| weight(d.op)).sum()
}

/// A value again, of what its numbers have become.
fn again(w: &mut Writer, d: &Def, a: [V; 4]) -> V {
    let [x, y, z, _] = a;
    match d.op {
        P::And => w.and(x, y),
        P::AndNot => w.and_not(x, y),
        P::Or => w.or(x, y),
        P::Xor => w.xor(x, y),
        P::Not => w.not(x),
        P::Select => w.select(x, y, z),
        P::Bool => w.truth(x),
        P::FAdd => w.fadd(x, y),
        P::FSub => w.fsub(x, y),
        P::FMul => w.fmul(x, y),
        P::FDiv => w.fdiv(x, y),
        P::Add => w.iadd(x, y),
        P::Sub => w.isub(x, y),
        P::Mul => w.imul(x, y),
        _ => w.put(d.op, a, d.imm),
    }
}
fn mapped(d: &Def, map: &[V]) -> [V; 4] {
    d.a.map(|i| if i == NONE { NONE } else { map[i as usize] })
}
fn near(w: &mut Writer, read: u32) -> [V; 4] {
    std::array::from_fn(|k| w.put(P::Near, [NONE; 4], read * 8 + k as u32))
}
/// The values that are the same for every pixel, and so for every channel of pixels.
fn same(defs: &[Def]) -> Vec<bool> {
    let mut same = vec![false; defs.len()];
    for (v, d) in defs.iter().enumerate() {
        same[v] = match d.op {
            P::Pool => true,
            P::Home | P::Mask | P::Near | P::Flat | P::Plane | P::Texel => false,
            _ => d.inputs().all(|i| same[i as usize]),
        };
    }
    same
}

struct Making<'a> {
    cuts: &'a Cuts,
    columns: Vec<Kind>,
    rows: Vec<Kind>,
    reads: Vec<Read>,
    known: HashMap<Read, u32>,
    settled: Vec<(u32, u32)>,
    same: Vec<u32>,
    settled_rows: Vec<(u32, u32)>,
    /// By number, the first that came out the same, and which of those were
    /// taken for the first.
    first: Vec<u32>,
    first_row: Vec<u32>,
    alike: Vec<(u32, u32)>,
    alike_rows: Vec<(u32, u32)>,
    outside: Vec<Outside>,
}
impl Making<'_> {
    /// Which pixels a value is read out of, one further in each column.
    fn read(&mut self, v: V, mut unless: Vec<u32>) -> Option<u32> {
        let c = self.cuts;
        let d = &c.defs[v as usize];
        if d.op != P::Texel {
            return None;
        }
        let (x, y) = (c.column_of[d.a[0] as usize], c.row_of[d.a[1] as usize]);
        if x == NONE || y == NONE || self.columns[x as usize] != Kind::Steps {
            return None;
        }
        let of = |first: &[u32], alike: &mut Vec<(u32, u32)>, k: u32| {
            let one = first[k as usize];
            if one != k {
                alike.push((one, k));
            }
            one
        };
        for k in &mut unless {
            *k = of(&self.first_row, &mut self.alike_rows, *k);
        }
        unless.sort_unstable();
        unless.dedup();
        let read = Read { picture: d.imm / 4, x: of(&self.first, &mut self.alike, x), y: of(&self.first_row, &mut self.alike_rows, y), unless };
        Some(*self.known.entry(read).or_insert_with_key(|r| {
            self.reads.push(r.clone());
            self.reads.len() as u32 - 1
        }))
    }
    /// The rows' masks a mask consists of, any of which sets it, and the columns'.
    fn guards(&self, m: V, of: &mut Vec<u32>, across: &mut Vec<u32>) -> bool {
        let c = self.cuts;
        let (column, row) = (c.column_of[m as usize], c.row_of[m as usize]);
        if column != NONE {
            if self.columns[column as usize] == Kind::Guards {
                across.push(column);
                return true;
            }
            return self.columns[column as usize] == Kind::Settled(0);
        }
        if row != NONE {
            if self.rows[row as usize] == Kind::Guards {
                of.push(row);
                return true;
            }
            return self.rows[row as usize] == Kind::Settled(0);
        }
        let d = &c.defs[m as usize];
        d.op == P::Or && self.guards(d.a[0], of, across) && self.guards(d.a[1], of, across)
    }
    fn settle(&mut self, p: &Program, has: Has, pool: &mut Pool) -> Option<(Vec<Def>, [V; 4])> {
        let c = self.cuts;
        let used = live(&c.defs, &c.result);
        let mut homes = Homes::default();
        let mut w = Writer::new(p, has, pool, &mut homes);
        w.through = true;
        let mut map = vec![NONE; c.defs.len()];
        for (v, d) in c.defs.iter().enumerate().filter(|(v, _)| used[*v]) {
            let (column, row) = (c.column_of[v], c.row_of[v]);
            let kind = if column != NONE {
                self.columns[column as usize]
            } else if row != NONE && d.op != P::Pool {
                self.rows[row as usize]
            } else {
                Kind::Varies
            };
            map[v] = match kind {
                Kind::Settled(so) => {
                    if column != NONE { self.settled.push((column, so)) } else { self.settled_rows.push((row, so)) }
                    w.bits(so)
                }
                Kind::Same if column != NONE => {
                    self.same.push(column);
                    w.from(Number::Stretch(column))
                }
                Kind::Same | Kind::Guards if row != NONE => w.from(Number::Line(row)),
                _ => match d.op {
                    P::Texel => match self.read(v as V, Vec::new()) {
                        Some(read) => {
                            let q = near(&mut w, read);
                            w.turned(q)[(d.imm & 3) as usize]
                        }
                        None => w.texel(d.imm / 4, map[d.a[0] as usize], map[d.a[1] as usize])[(d.imm & 3) as usize],
                    },
                    P::AndNot if c.defs[d.a[0] as usize].op == P::Texel => {
                        let (mut unless, mut masks) = (Vec::new(), Vec::new());
                        let only = self.guards(d.a[1], &mut unless, &mut masks);
                        match only.then(|| self.read(d.a[0], unless)).flatten() {
                            Some(read) => {
                                if !masks.is_empty() {
                                    masks.sort_unstable();
                                    masks.dedup();
                                    let r = &self.reads[read as usize];
                                    self.outside.push(Outside { picture: r.picture, x: r.x, masks });
                                }
                                let q = near(&mut w, read);
                                w.turned(q)[(c.defs[d.a[0] as usize].imm & 3) as usize]
                            }
                            None => again(&mut w, d, mapped(d, &map)),
                        }
                    }
                    _ => again(&mut w, d, mapped(d, &map)),
                },
            };
        }
        let result = c.result.map(|v| map[v as usize]);
        Some((w.defs, result))
    }
}

/// What several columns work out alike of the pixels they share is taken out
/// of the body, into pieces of its own.
fn windows(p: &Program, has: Has, pool: &mut Pool, defs: Vec<Def>, result: [V; 4], reads: &[Read]) -> (Vec<Def>, [V; 4], Vec<Window>, Vec<Kept>) {
    const ANY: i64 = -1;
    const NOT: i64 = -2;
    let used = live(&defs, &result);
    let n = defs.len();
    // Each value but for the column it reads at: the same number for those
    // that would be the same at the same column.
    let mut column = vec![NOT; n];
    let mut alike = vec![NONE; n];
    let mut numbered: HashMap<(P, [u32; 4], u32), u32> = HashMap::new();
    let mut rows: HashMap<(u32, u32, &[u32]), u32> = HashMap::new();
    let mut first: Vec<V> = Vec::new();
    let mut readers: Vec<Vec<u32>> = Vec::new();
    for v in (0..n).filter(|&v| used[v]) {
        let d = &defs[v];
        let (at, key) = match d.op {
            P::Pool => (ANY, (P::Pool, [NONE; 4], d.imm)),
            P::Home | P::Mask | P::Plane | P::Flat => continue,
            P::Near => {
                let r = &reads[(d.imm >> 3) as usize];
                let many = rows.len() as u32;
                let row = *rows.entry((r.picture, r.y, &r.unless)).or_insert(many);
                (i64::from(r.x), (P::Near, [NONE; 4], row * 8 + (d.imm & 7)))
            }
            _ => {
                let mut at = ANY;
                for i in d.inputs() {
                    let other = column[i as usize];
                    at = match (at, other) {
                        (a, ANY) => a,
                        (ANY, b) => b,
                        (a, b) if a == b => a,
                        _ => NOT,
                    };
                }
                if at == NOT {
                    continue;
                }
                let mut a = d.a.map(|i| if i == NONE { NONE } else { alike[i as usize] });
                if matches!(d.op, P::FAdd | P::FMul | P::Add | P::Mul | P::And | P::Or | P::Xor | P::FEq | P::IEq | P::SMin | P::SMax | P::UMin | P::UMax) && a[0] > a[1] {
                    a.swap(0, 1);
                }
                (at, (d.op, a, d.imm))
            }
        };
        column[v] = at;
        let k = *numbered.entry(key).or_insert_with(|| {
            first.push(v as V);
            readers.push(Vec::new());
            first.len() as u32 - 1
        });
        alike[v] = k;
        if at >= 0 && !readers[k as usize].contains(&(at as u32)) {
            readers[k as usize].push(at as u32);
        }
    }
    for r in &mut readers {
        r.sort_unstable();
    }
    // Pixels as they lie and pixels half turned into channels have no lane of
    // their own, and can only be read where they were made.
    let mut turned = vec![2u8; n];
    for v in 0..n {
        turned[v] = match defs[v].op {
            P::Near => 0,
            P::ZipLo | P::ZipHi => match turned[defs[v].a[0] as usize] {
                0 => 1,
                1 => 2,
                _ => 0,
            },
            _ => 2,
        };
    }
    let shared = |v: V| column[v as usize] >= 0 && turned[v as usize] == 2 && readers[alike[v as usize] as usize].len() >= FEWEST_ALIKE;
    // What is shared and read by what is not, by where it is read at.
    let mut made: Vec<(Vec<u32>, Vec<u32>)> = Vec::new();
    let mut goes_out = |v: V| {
        if shared(v) {
            let k = alike[v as usize];
            let xs = &readers[k as usize];
            let at = made.iter().position(|m| m.0 == *xs).unwrap_or_else(|| {
                made.push((xs.clone(), Vec::new()));
                made.len() - 1
            });
            if !made[at].1.contains(&k) {
                made[at].1.push(k);
            }
        }
    };
    for v in (0..n).filter(|&v| used[v] && !shared(v as V)) {
        defs[v].inputs().for_each(&mut goes_out);
    }
    result.into_iter().for_each(goes_out);
    let mut windows = Vec::new();
    let mut out_of: HashMap<u32, (u32, u32)> = HashMap::new();
    for (xs, outs) in made {
        let roots: Vec<V> = outs.iter().map(|&k| first[k as usize]).collect();
        let inside = live(&defs, &roots);
        let work: usize = (0..n).filter(|&v| inside[v] && !matches!(defs[v].op, P::Pool | P::Near | P::ZipLo | P::ZipHi)).map(|v| weight(defs[v].op)).sum();
        if work < 2 {
            continue;
        }
        let mut homes = Homes::default();
        let mut w = Writer::new(p, has, pool, &mut homes);
        let mut map = vec![NONE; n];
        let mut sources: Vec<Read> = Vec::new();
        for v in (0..n).filter(|&v| inside[v]) {
            let d = &defs[v];
            map[v] = match d.op {
                P::Near => {
                    let r = Read { x: 0, ..reads[(d.imm >> 3) as usize].clone() };
                    let k = sources.iter().position(|s| *s == r).unwrap_or_else(|| {
                        sources.push(r);
                        sources.len() - 1
                    });
                    w.put(P::Near, [NONE; 4], k as u32 * 8 + (d.imm & 7))
                }
                _ => again(&mut w, d, mapped(d, &map)),
            };
        }
        let rows = sources.len() as u32;
        let to = roots.iter().zip(rows..).map(|(&v, k)| (Place::Plane(k * 2), map[v as usize])).collect();
        for (&k, out) in outs.iter().zip(0..) {
            out_of.insert(k, (windows.len() as u32, out));
        }
        windows.push(Window { piece: Piece { defs: w.defs, outs: to }, reads: sources, outs: outs.len(), xs });
    }
    if windows.is_empty() {
        return (defs, result, windows, Vec::new());
    }
    let mut kept: Vec<Kept> = Vec::new();
    let mut known: HashMap<Kept, u32> = HashMap::new();
    let mut homes = Homes::default();
    let mut w = Writer::new(p, has, pool, &mut homes);
    let mut map = vec![NONE; n];
    for v in (0..n).filter(|&v| used[v]) {
        let d = &defs[v];
        let out = if shared(v as V) { out_of.get(&alike[v]) } else { None };
        map[v] = match out {
            Some(&(window, out)) => {
                let one = Kept { window, out, x: column[v] as u32 };
                let k = *known.entry(one).or_insert_with(|| {
                    kept.push(one);
                    kept.len() as u32 - 1
                });
                w.put(P::Plane, [NONE; 4], k * 2)
            }
            None => again(&mut w, d, mapped(d, &map)),
        };
    }
    let result = result.map(|v| map[v as usize]);
    (w.defs, result, windows, kept)
}

/// What is done alike to the four channels of pixels, done to the pixels as
/// they lie. The four pixels (times so many) that come out, and whether they
/// lie one after another (`P::Flat`).
fn as_they_lie(p: &Program, has: Has, pool: &mut Pool, defs: Vec<Def>, result: [V; 4], reads: &[Read]) -> (Vec<Def>, [V; 4], bool) {
    /// Pixels, as read or as something done to all of others.
    enum Lying {
        Read(u32),
        Done(P, [Of; 4], u32),
    }
    #[derive(Clone, Copy, PartialEq, Eq, Hash)]
    enum Of {
        Pixels(u32),
        Number(V),
        Nothing,
    }
    let mut homes = Homes::default();
    let mut w = Writer::new(p, has, pool, &mut homes);
    (w.defs, w.through) = (Vec::new(), false);
    // The values as they are, so that those turned out of pixels are found.
    let n = defs.len();
    let map: Vec<V> = {
        let mut map = vec![NONE; n];
        for v in 0..n {
            map[v] = w.put(defs[v].op, mapped(&defs[v], &map), defs[v].imm);
        }
        map
    };
    let defs_before = w.defs.len();
    let mut all: Vec<Lying> = Vec::new();
    let mut members: Vec<[V; 4]> = Vec::new();
    let mut of: HashMap<V, (u32, usize)> = HashMap::new();
    for r in 0..reads.len() as u32 {
        let q = near(&mut w, r);
        let c = w.turned(q);
        for (k, v) in c.into_iter().enumerate() {
            of.insert(v, (all.len() as u32, k));
        }
        members.push(c);
        all.push(Lying::Read(r));
    }
    let result = result.map(|v| map[v as usize]);
    let defs = std::mem::take(&mut w.defs);
    let used = live(&defs, &result);
    let same = same(&defs);
    let mut numbered: HashMap<(P, [Of; 4], u32), u32> = HashMap::new();
    for v in (0..defs_before).filter(|&v| used[v]) {
        use P::*;
        let d = &defs[v];
        if of.contains_key(&(v as V)) || !matches!(d.op, FAdd | FSub | FMul | FDiv | FMin | FMax | FSqrt | FAbs | FNeg | Floor | Ceil | Trunc | RoundEven | And | Or | Xor | AndNot | Not | Select | FEq | FGe | FGt | IntToFloat | Cut | Mix | Clamp | Smooth | Edge | Rest | Part | Sign | Through) {
            continue;
        }
        let mut channel = None;
        let mut one = true;
        let mut inputs = [Of::Nothing; 4];
        for (to, i) in inputs.iter_mut().zip(d.inputs()) {
            *to = match of.get(&i) {
                Some(&(q, c)) => {
                    one &= channel.map_or(true, |k| k == c);
                    channel = Some(c);
                    Of::Pixels(q)
                }
                None if same[i as usize] => Of::Number(i),
                None => {
                    one = false;
                    Of::Nothing
                }
            };
        }
        let (true, Some(channel)) = (one, channel) else { continue };
        // (Which comes first of two that may change places is not told alike
        // for every channel.)
        if matches!(d.op, FAdd | FMul | And | Or | Xor | FEq) {
            let order = |o: &Of| match *o {
                Of::Pixels(q) => (0, q),
                Of::Number(v) => (1, v),
                Of::Nothing => (2, 0),
            };
            if order(&inputs[0]) > order(&inputs[1]) {
                inputs.swap(0, 1);
            }
        }
        let k = *numbered.entry((d.op, inputs, d.imm)).or_insert_with(|| {
            all.push(Lying::Done(d.op, inputs, d.imm));
            members.push([NONE; 4]);
            all.len() as u32 - 1
        });
        members[k as usize][channel] = v as V;
        of.insert(v as V, (k, channel));
    }
    // Those of which every channel is worked out, of such alone.
    let mut complete: Vec<bool> = Vec::with_capacity(all.len());
    for (q, m) in all.iter().zip(&members) {
        complete.push(match q {
            Lying::Read(_) => true,
            Lying::Done(_, inputs, _) => !m.contains(&NONE) && inputs.iter().all(|i| if let Of::Pixels(q) = i { complete[*q as usize] } else { true }),
        });
    }
    let whole = |v: V| of.get(&v).copied().filter(|&(q, _)| complete[q as usize]);
    let drawn = match result.map(whole) {
        [Some((a, 0)), Some((b, 1)), Some((c, 2)), Some((d, 3))] if a == b && b == c && c == d => Some(a),
        _ => None,
    };
    // How often pixels are turned into channels: as they are read, and where
    // what lies beside each other ends.
    let mut read_apart = vec![false; all.len()];
    let mut read_at_all = vec![false; all.len()];
    for v in (0..defs_before).filter(|&v| used[v]) {
        let done = whole(v as V).is_some();
        for (q, _) in defs[v].inputs().filter_map(whole) {
            read_at_all[q as usize] = true;
            read_apart[q as usize] |= !done;
        }
    }
    for (q, _) in result.into_iter().filter_map(whole) {
        read_at_all[q as usize] = true;
        read_apart[q as usize] |= drawn.is_none();
    }
    let turns = |of: &[bool]| all.iter().zip(of).filter(|(q, of)| **of && matches!(q, Lying::Read(_))).count();
    let lying = read_apart.iter().filter(|a| **a).count() <= turns(&read_at_all) + usize::from(drawn.is_some());

    let mut homes = Homes::default();
    let mut w = Writer::new(p, has, pool, &mut homes);
    let mut map = vec![NONE; defs.len()];
    let mut pixels: Vec<Option<[V; 4]>> = vec![None; all.len()];
    for v in (0..defs_before).filter(|&v| used[v]) {
        match whole(v as V).filter(|_| lying) {
            Some((q, _)) => {
                if pixels[q as usize].is_some() {
                    continue;
                }
                pixels[q as usize] = Some(match &all[q as usize] {
                    Lying::Read(r) => std::array::from_fn(|k| w.put(P::Flat, [NONE; 4], *r * 8 + k as u32)),
                    Lying::Done(op, inputs, imm) => std::array::from_fn(|k| {
                        let a = inputs.map(|i| match i {
                            // (Read before: a channel of theirs came before this one.)
                            Of::Pixels(q) => pixels[q as usize].unwrap()[k],
                            Of::Number(v) => map[v as usize],
                            Of::Nothing => NONE,
                        });
                        w.put(*op, a, *imm)
                    }),
                });
            }
            None => {
                for i in defs[v].inputs() {
                    if let Some((q, k)) = whole(i).filter(|_| map[i as usize] == NONE) {
                        let c = w.turned_flat(pixels[q as usize].unwrap());
                        for (&v, c) in members[q as usize].iter().zip(c) {
                            map[v as usize] = c;
                        }
                        // (The same with its two the other way round is another value.)
                        map[i as usize] = c[k];
                    }
                }
                map[v] = w.put(defs[v].op, mapped(&defs[v], &map), defs[v].imm);
            }
        }
    }
    let drawn = drawn.filter(|_| lying);
    let outs = match drawn {
        Some(q) => pixels[q as usize].unwrap(),
        None => {
            let c = result.map(|v| {
                if map[v as usize] == NONE {
                    if let Some((q, k)) = whole(v) {
                        return w.turned_flat(pixels[q as usize].unwrap())[k];
                    }
                }
                map[v as usize]
            });
            w.turned(c)
        }
    };
    (w.defs, outs, drawn.is_some())
}

/// A body that draws two lots of pixels, each step of the one beside the same
/// of the other. None where little waits for what was just worked out -- the
/// processor finds enough to do at once by itself -- or where both would not
/// have room in the registers.
fn twice(p: &Program, has: Has, pool: &mut Pool, registers: usize, defs: &[Def], outs: &[V; 4]) -> Option<(Vec<Def>, Vec<V>)> {
    let (used, same) = (live(defs, outs), same(defs));
    let n = defs.len();
    // How long the longest way to a value is, who reads it, and how often.
    let mut deep = vec![0u32; n];
    let mut reader = vec![(NONE, 0u32); n];
    let mut work = 0;
    for v in (0..n).filter(|&v| used[v] && !same[v]) {
        for i in defs[v].inputs() {
            deep[v] = deep[v].max(deep[i as usize]);
            reader[i as usize] = (v as V, reader[i as usize].1 + 1);
        }
        if !matches!(defs[v].op, P::Home | P::Near | P::Flat | P::Plane) {
            deep[v] += 1;
            work += 1;
        }
    }
    for &v in outs {
        reader[v as usize].1 += 2;
    }
    if deep.iter().max()? * 8 < work {
        return None;
    }
    // What is read once is worked out just before, but for what is longest on
    // the way: that is what the other lot goes on beside.
    let sinks: Vec<bool> = (0..n)
        .map(|v| {
            let (r, times) = reader[v];
            times == 1 && !same[v] && (deep[r as usize] <= 3 || defs[r as usize].inputs().any(|i| deep[i as usize] > deep[v]))
        })
        .collect();
    let mut homes = Homes::default();
    let mut w = Writer::new(p, has, pool, &mut homes);
    (w.defs, w.through) = (Vec::new(), false);
    let mut map = [vec![NONE; n], vec![NONE; n]];
    fn put(w: &mut Writer, defs: &[Def], sinks: &[bool], map: &mut [V], v: usize, lot: u32) {
        let d = &defs[v];
        for i in d.inputs().filter(|&i| sinks[i as usize]) {
            if map[i as usize] == NONE {
                put(w, defs, sinks, map, i as usize, lot);
            }
        }
        let imm = match d.op {
            P::Near | P::Flat => d.imm + lot * 4,
            P::Plane | P::Home => d.imm + lot,
            _ => d.imm,
        };
        map[v] = w.put(d.op, mapped(d, map), imm);
    }
    for v in (0..n).filter(|&v| used[v] && !sinks[v]) {
        put(&mut w, defs, &sinks, &mut map[0], v, 0);
        if same[v] {
            map[1][v] = map[0][v];
        } else {
            put(&mut w, defs, &sinks, &mut map[1], v, 1);
        }
    }
    let outs: Vec<V> = map.iter().flat_map(|map| outs.iter().map(|&v| map[v as usize])).collect();
    // How many are waited for at once, at the most (what can be fetched again
    // is not held).
    let mut last = vec![0; w.defs.len()];
    for (v, d) in w.defs.iter().enumerate() {
        d.inputs().for_each(|i| last[i as usize] = v);
    }
    outs.iter().for_each(|&v| last[v as usize] = w.defs.len());
    let mut ends = vec![0usize; w.defs.len() + 1];
    let (mut held, mut most) = (0, 0);
    for (v, same) in self::same(&w.defs).into_iter().enumerate() {
        held -= ends[v];
        if !same && !matches!(w.defs[v].op, P::Home | P::Near | P::Flat | P::Plane) && last[v] > v {
            held += 1;
            ends[last[v]] += 1;
        }
        most = most.max(held);
    }
    (most < registers).then_some((w.defs, outs))
}
