//! A run in which the middles of the rows are drawn by a program of their own
//! (`middle`): the columns are looked at once before it begins, each row as
//! its turn comes.

use super::super::machine::RunJob;
use super::super::{Program, B};
use super::maker::{Beside, Code, Given, Maker, Memory, Paces};
use super::middle::{self, inside, Cuts, Kind, Looked, Middle, SHORTEST};
use super::plan;
use super::pool::{Number, Pool};
use super::run::{beside, within, worked_out, Eight, ZEROS};
use super::values::Piece;
use std::sync::{Arc, Mutex, PoisonError};

/// How many pixels were drawn so.
#[cfg(test)]
pub static DRAWN: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
/// And of these how many in strips.
#[cfg(test)]
pub static TOGETHER: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
/// The ordinary programs draw everything, to see what is gained.
#[cfg(test)]
pub static LEFT_OUT: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// A picture narrower than this has no middle.
const NARROWEST: i32 = 32;

/// Rows that go together, where each reads at least so many others and all of
/// what it reads is more than the nearest of a processor's memories holds; how
/// far apart two of them may be that follow each other.
const HIGH: usize = 32;
const MANY: usize = 8;
const NEAR_BY: usize = 64 << 10;
const FURTHEST: u32 = 8;

/// How many rows go together and how many times as many columns as are drawn
/// at once, whatever is read; none by the rule. (Packed: 0, or 1 and both.)
#[cfg(test)]
pub static FORCED: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
#[cfg(test)]
fn forced() -> Option<(usize, usize)> {
    let f = FORCED.load(std::sync::atomic::Ordering::Relaxed);
    (f != 0).then_some((f >> 16, f & 0xFFFF))
}

/// What looks at the columns and the rows.
pub struct Judge {
    cuts: Cuts,
    code: Code,
    across: usize,
    down: usize,
    slots: usize,
}

/// The middles made of a program. One that settled what a later run decides
/// otherwise -- blurred across, now down -- has others beside it.
pub struct Drawings {
    drawn: Vec<Arc<Drawn>>,
    /// How many more may be tried.
    left: u32,
    pool: Pool,
    /// How heavy the ordinary program is.
    ordinary: usize,
}
impl Drawings {
    pub fn new(pool: Pool, ordinary: usize) -> Drawings {
        Drawings { drawn: Vec::new(), left: 4, pool, ordinary }
    }
}

/// A middle as it is made, with what a run has to know of it.
pub struct Drawn {
    middle: Middle,
    code: Code,
    body: usize,
    windows: Vec<usize>,
    slots: usize,
    /// The numbers it asks for beyond the program's own.
    more: Vec<Number>,
    /// Which numbers are a column's (a row's), and which.
    stretch: Vec<(usize, u32)>,
    line: Vec<(usize, u32)>,
    /// Which columns' numbers are places in which picture.
    seen: Vec<(u32, u32)>,
    /// The rows the body reads, and which of them each of its reads is in.
    rows: Vec<Source>,
    row_of: Vec<usize>,
}

/// A row that is read: in which picture, which of the rows' numbers says where
/// down, and which of them that nothing is.
#[derive(Clone, PartialEq)]
struct Source {
    picture: u32,
    y: u32,
    unless: Vec<u32>,
}

/// So many columns of a row, from this one on: those that lie in the picture.
#[derive(Clone, Copy)]
struct Along {
    first: u32,
    count: usize,
    begin: usize,
    end: usize,
}
impl Along {
    fn of(first: u32, count: usize, p: &Lies) -> Along {
        let at = |x: i32| (i64::from(x) - i64::from(first as i32)).clamp(0, count as i64) as usize;
        let (begin, end) = (at(p.left), at(p.left.wrapping_add(p.wide)));
        if begin < end { Along { first, count, begin, end } } else { Along { first, count, begin: 0, end: 0 } }
    }
    /// Read of a copy with nothing beyond the picture.
    fn copied(&self) -> bool {
        self.end != 0 && self.end - self.begin != self.count
    }
}

struct Stretch {
    from: i32,
    to: i32,
    /// The columns' numbers at its first.
    columns: Vec<u32>,
    /// By window: the columns it is worked out for, of each row it reads.
    windows: Vec<(u32, usize, Vec<Along>)>,
    /// By row the body reads: the columns that are.
    rows: Vec<Along>,
    /// The column of each pixel, and of the last few again.
    across: Vec<Eight>,
    last: [Eight; 2],
}

/// How a run lies in its picture.
pub struct Laid {
    stretches: Vec<Stretch>,
    numbers: Vec<u32>,
}

/// A thread's own.
pub struct Room {
    pool: Vec<Eight>,
    homes: Vec<Eight>,
    slots: Vec<Eight>,
    kept: Vec<f32>,
    nothing: Vec<f32>,
    /// What waits for the other rows of its strip (`Strip`), and the tables of
    /// the rows each of them goes along.
    ready: Vec<Ready>,
    tables: Vec<*mut u8>,
    /// What steps remember from row to row (`Memory`), and which rows these are.
    memory: Vec<u128>,
    turn: u64,
}
impl Room {
    pub const fn new() -> Room {
        Room { pool: Vec::new(), homes: Vec::new(), slots: Vec::new(), kept: Vec::new(), nothing: Vec::new(), ready: Vec::new(), tables: Vec::new(), memory: Vec::new(), turn: 0 }
    }
}

/// A stretch of a row that only has to be drawn: which, of which row of its
/// strip, with which numbers, and where its table begins.
struct Ready {
    stretch: usize,
    turn: usize,
    pool: *const u32,
    table: usize,
}

/// Rows that read many others (a picture blurred down) are drawn some at a
/// time, a few columns of all of them after a few: what one of them reads the
/// next reads too, one row on, and so few columns of it stay beside the
/// processor where whole rows would have to come from further off each time.
#[derive(Clone, Copy)]
struct Strip {
    high: usize,
    broad: usize,
    /// After a row the one so many further on, which reads the most of what it
    /// read; the rows between them later.
    step: usize,
}

/// Pieces as a maker makes them, each with how many homes it has and how many times
/// `LANES` pixels it draws at once: where they begin, and the most slots one
/// of them takes.
fn written<M: Maker>(pieces: &[(&Piece, usize, usize)], pool: &Pool) -> Option<(Code, Vec<usize>, usize)> {
    let mut m = M::new();
    m.paces(&|| Paces { numbers: pool.paces(), homes: Vec::new() });
    let (mut starts, mut slots) = (Vec::new(), 0);
    for &(piece, homes, wide) in pieces {
        let mut moving = vec![false; homes.max(wide)];
        moving[..wide].fill(true);
        let plan = plan::plan(piece, &moving);
        let (start, more) = m.piece(piece, &plan, homes as u32, wide as u32)?;
        starts.push(start);
        slots = slots.max(more);
    }
    Some((m.finish()?, starts, slots as usize))
}

fn room(v: &mut Vec<Eight>, numbers: usize) -> *mut u32 {
    let n = numbers.div_ceil(8).max(1);
    if v.len() < n {
        v.resize(n, ZEROS);
    }
    v.as_mut_ptr().cast()
}
/// Room for so much to be remembered: as it comes, for what is not of the turn is
/// taken for nothing.
pub(super) fn remember(v: &mut Vec<u128>, fours: usize) {
    if v.len() < fours {
        *v = vec![0; fours];
    }
}
/// A number of the pool, over every lane.
unsafe fn set(pool: *mut u32, lanes: usize, k: usize, v: u32) {
    for l in 0..lanes {
        *pool.add(k * lanes + l) = v;
    }
}

impl Judge {
    pub fn new<M: Maker>(p: &Program, pool: &mut Pool) -> Option<Judge> {
        let cuts = middle::cuts(p, M::HAS, pool)?;
        let (code, starts, slots) = written::<M>(&[(&cuts.across(), 1 + cuts.columns.len(), 1), (&cuts.down(), cuts.rows.len(), 1)], pool)?;
        Some(Judge { cuts, code, across: starts[0], down: starts[1], slots })
    }

    /// The columns' numbers, one after another for every column.
    unsafe fn columns<M: Maker>(&self, job: &RunJob, numbers: &[u32], r: &mut Room) -> Vec<u32> {
        let (lanes, width, many) = (M::LANES, job.pics.width as usize, self.cuts.columns.len());
        let homes_each = 1 + many;
        const AT_ONCE: usize = 64;
        let pool = room(&mut r.pool, numbers.len() * lanes);
        for (k, &v) in numbers.iter().enumerate() {
            set(pool, lanes, k, v);
        }
        let homes = room(&mut r.homes, homes_each * AT_ONCE);
        let slots = room(&mut r.slots, self.slots.max(1) * lanes);
        let beside = beside::<M>(job, std::ptr::null(), [0; 2]);
        let mut out = vec![0u32; many * width];
        for x0 in (0..width).step_by(AT_ONCE) {
            let count = (width - x0).min(AT_ONCE).div_ceil(lanes);
            for x in 0..count * lanes {
                *homes.add(M::home(homes_each, x / lanes, 0) * lanes + x % lanes) = column(job, x0 + x);
            }
            let sizes = [numbers.len(), homes_each, self.slots.max(1)].map(|n| n * lanes);
            M::go(&self.code, self.across, Given { homes, pool, mask: std::ptr::null(), beside: &beside, count, slots, sizes, wide: 1, epoch: 0, memory: Memory::NONE });
            for x in 0..(width - x0).min(AT_ONCE) {
                for k in 0..many {
                    *out.get_unchecked_mut(k * width + x0 + x) = *homes.add(M::home(homes_each, x / lanes, 1 + k) * lanes + x % lanes);
                }
            }
        }
        out
    }
    /// The rows' numbers, one after another for every row of these.
    unsafe fn rows<M: Maker>(&self, job: &RunJob, numbers: &[u32], row_number: Option<usize>, of: std::ops::Range<i32>, r: &mut Room) -> Vec<u32> {
        let (lanes, many, height) = (M::LANES, self.cuts.rows.len(), of.len());
        let pool = room(&mut r.pool, numbers.len() * lanes);
        for (k, &v) in numbers.iter().enumerate() {
            set(pool, lanes, k, v);
        }
        let slots = room(&mut r.slots, self.slots.max(1) * lanes);
        let beside = beside::<M>(job, std::ptr::null(), [0; 2]);
        let mut out = vec![0; many * height];
        for (at, y) in of.enumerate() {
            if let Some(k) = row_number {
                set(pool, lanes, k, row(job, y));
            }
            let homes = self.row::<M>(pool, numbers.len(), &beside, &mut r.homes, slots);
            for k in 0..many {
                *out.get_unchecked_mut(k * height + at) = *homes.add(M::home(many.max(1), 0, k) * lanes);
            }
        }
        out
    }
    /// The row's numbers: the first of every `LANES` where this says.
    unsafe fn row<M: Maker>(&self, pool: *const u32, many: usize, beside: &Beside, r: &mut Vec<Eight>, slots: *mut u32) -> *const u32 {
        let (lanes, homes_each) = (M::LANES, self.cuts.rows.len().max(1));
        let homes = room(r, homes_each * B);
        let sizes = [many, homes_each, self.slots.max(1)].map(|n| n * lanes);
        M::go(&self.code, self.down, Given { homes, pool, mask: std::ptr::null(), beside, count: 1, slots, sizes, wide: 1, epoch: 0, memory: Memory::NONE });
        homes
    }
}

/// What a piece that goes along rows is given for a mask: how far on it
/// begins, in the bytes of so many numbers.
fn columns_on(from: usize) -> *const u32 {
    std::ptr::without_provenance(from * 4)
}

fn column(job: &RunJob, x: usize) -> u32 {
    (job.origin.0.wrapping_add(x as i32) as f32 + 0.5).to_bits()
}
fn row(job: &RunJob, y: i32) -> u32 {
    (job.origin.1.wrapping_add(y) as f32 + 0.5).to_bits()
}
/// A picture's first pixel, where it begins, its size, and its rows in floats.
struct Lies {
    pixels: *const f32,
    left: i32,
    top: i32,
    wide: i32,
    high: i32,
    stride: isize,
}
fn lies(job: &RunJob, which: u32) -> Lies {
    let p = job.picture(which as usize);
    let empty = p.pixels.is_null() || p.width <= 0 || p.height <= 0;
    let (wide, high) = if empty { (0, 0) } else { (p.width, p.height) };
    Lies { pixels: p.pixels, left: p.origin_x, top: p.origin_y, wide, high, stride: p.stride }
}

impl Drawn {
    /// Drawings for how this run goes for the most part.
    fn new<M: Maker>(judge: &Judge, p: &Program, mut pool: Pool, columns: Vec<Kind>, looked: &Looked, ordinary: usize) -> Option<Drawn> {
        let own = pool.all.len();
        let mut middle = judge.cuts.middle(p, (M::HAS, M::AT_HAND), &mut pool, columns, looked, ordinary)?;
        let mut pieces: Vec<(&Piece, usize, usize)> = vec![(&middle.body, middle.wide, middle.wide)];
        pieces.extend(middle.windows.iter().map(|w| (&w.piece, 1, 1)));
        let (code, starts, slots) = written::<M>(&pieces, &pool)?;
        #[cfg(test)]
        if std::env::var_os("WAVY_MIDDLES").is_some() {
            eprintln!("  middle: {} reads, {} rows kept, body {} ({} instructions), ordinary {ordinary}", middle.reads.len(), middle.kept.len(), middle::heavy_of(&middle.body), middle.body.defs.len());
            for w in &middle.windows {
                eprintln!("    window: {} rows read, {} kept, {} readers, {}", w.reads.len(), w.outs, w.xs.len(), middle::heavy_of(&w.piece));
            }
            let mut ops: std::collections::BTreeMap<String, usize> = Default::default();
            for d in &middle.body.defs {
                *ops.entry(format!("{:?}", d.op)).or_default() += 1;
            }
            eprintln!("    body: {ops:?}");
        }
        // (What they were made of is not needed any more.)
        middle.body.defs = Vec::new();
        middle.windows.iter_mut().for_each(|w| w.piece.defs = Vec::new());
        let of = |what: fn(&Number) -> Option<u32>| pool.all.iter().enumerate().filter_map(|(k, n)| Some((k, what(n)?))).collect();
        let mut seen: Vec<(u32, u32)> = middle.reads.iter().map(|r| (r.picture, r.x)).collect();
        for w in &middle.windows {
            seen.extend(w.reads.iter().flat_map(|r| w.xs.iter().map(|&x| (r.picture, x))));
        }
        seen.sort_unstable();
        seen.dedup();
        let mut rows: Vec<Source> = Vec::new();
        let row_of = middle.reads.iter().map(|r| {
            let row = Source { picture: r.picture, y: r.y, unless: r.unless.clone() };
            rows.iter().position(|other| *other == row).unwrap_or_else(|| {
                rows.push(row);
                rows.len() - 1
            })
        });
        let row_of = row_of.collect();
        Some(Drawn {
            rows,
            row_of,
            code,
            body: starts[0],
            windows: starts[1..].to_vec(),
            slots,
            stretch: of(|n| if let Number::Stretch(k) = n { Some(*k) } else { None }),
            line: of(|n| if let Number::Line(k) = n { Some(*k) } else { None }),
            more: pool.all[own..].to_vec(),
            seen,
            middle,
        })
    }

    /// Whether a row goes as it did when this was made.
    fn goes(&self, down: impl Fn(u32) -> u32) -> bool {
        self.middle.settled_rows.iter().all(|&(k, so)| down(k) == so) && self.middle.alike_rows.iter().all(|&(a, b)| down(a) == down(b))
    }

    /// How its rows go together, where they had better: `halfway` the numbers
    /// of the row halfway down.
    fn strip<M: Maker>(&self, laid: &Laid, halfway: &[u32]) -> Option<Strip> {
        // (What is worked out for one row, or copied for it, the next writes over.)
        if !self.middle.windows.is_empty() || laid.stretches.iter().any(|s| s.rows.iter().any(Along::copied)) {
            return None;
        }
        let lot = M::LANES * self.middle.wide;
        let mut read: Vec<(u32, u32)> = self.rows.iter().map(|r| (r.picture, halfway[r.y as usize])).collect();
        read.sort_unstable();
        read.dedup();
        let shared = |on: u32| read.iter().filter(|&&(picture, y)| read.binary_search(&(picture, y.wrapping_add(on))).is_ok()).count();
        let step = (1..=FURTHEST).max_by_key(|&on| (shared(on), std::cmp::Reverse(on)))? as usize;
        #[cfg(test)]
        if let Some((high, lots)) = forced() {
            return (high > 1).then_some(Strip { high, broad: lots * lot, step });
        }
        const PIXEL: usize = 16;
        let widest = laid.stretches.iter().map(|s| (s.to - s.from) as usize).max()?;
        if read.len() < MANY || read.len() * widest * PIXEL <= NEAR_BY {
            return None;
        }
        let broad = (NEAR_BY / PIXEL / read.len()).max(NARROWEST as usize);
        Some(Strip { high: HIGH, broad: broad.div_ceil(lot) * lot, step })
    }

    /// The stretches of this run's rows it can draw, if there are any.
    fn lay<M: Maker>(&self, job: &RunJob, numbers: &[u32], columns: &[u32]) -> Option<Laid> {
        let w = job.pics.width as usize;
        let of = |k: u32| &columns[k as usize * w..][..w];
        let mut cut = vec![false; w];
        let m = &self.middle;
        for k in m.settled.iter().map(|s| s.0).chain(m.same.iter().copied()) {
            for (cut, p) in cut[1..].iter_mut().zip(of(k).windows(2)) {
                *cut |= p[0] != p[1];
            }
        }
        for &k in &m.steps {
            for (cut, p) in cut[1..].iter_mut().zip(of(k).windows(2)) {
                *cut |= p[0].wrapping_add(1) != p[1];
            }
        }
        for &(a, b) in &m.alike {
            for ((cut, a), b) in cut[1..].iter_mut().zip(of(a).windows(2)).zip(of(b).windows(2)) {
                *cut |= (a[0] == b[0]) != (a[1] == b[1]);
            }
        }
        let pictures = [lies(job, 0), lies(job, 1)];
        // Where a mask keeps from being read what would be.
        let mut wrong = vec![false; w];
        for o in &m.outside {
            let p = &pictures[o.picture as usize];
            for &k in &o.masks {
                for ((wrong, &x), &mask) in wrong.iter_mut().zip(of(o.x)).zip(of(k)) {
                    *wrong |= mask != 0 && inside(x, p.left, p.wide);
                }
            }
        }
        for (cut, p) in cut[1..].iter_mut().zip(wrong.windows(2)) {
            *cut |= p[0] != p[1];
        }
        // Where something begins to lie in its picture, or ends to.
        let mut turns = vec![false; w];
        for &(picture, k) in &self.seen {
            let p = &pictures[picture as usize];
            for (turn, x) in turns[1..].iter_mut().zip(of(k).windows(2)) {
                *turn |= inside(x[0], p.left, p.wide) != inside(x[1], p.left, p.wide);
            }
        }
        let mut parts = Vec::new();
        let mut from = 0;
        for to in 1..=w {
            if to < w && !cut[to] {
                continue;
            }
            let at = std::mem::replace(&mut from, to);
            if to - at < SHORTEST || wrong[at] || m.settled.iter().any(|&(k, so)| of(k)[at] != so) || m.alike.iter().any(|&(a, b)| of(a)[at] != of(b)[at]) {
                continue;
            }
            parted(&turns, at, to, &mut parts);
        }
        let mut stretches = Vec::new();
        for (at, to) in parts {
            let n = to - at;
            let spread = |xs: &mut dyn Iterator<Item = u32>| {
                let (first, last) = xs.map(|x| of(x)[at] as i32).fold((i32::MAX, i32::MIN), |(a, b), x| (a.min(x), b.max(x)));
                (first as u32, last.wrapping_sub(first) as usize + n)
            };
            let windows = m.windows.iter().map(|w| {
                let (first, count) = spread(&mut w.xs.iter().copied());
                (first, count, w.reads.iter().map(|r| Along::of(first, count, &pictures[r.picture as usize])).collect())
            });
            let rows = self.rows.iter().enumerate().map(|(k, row)| {
                let (first, count) = spread(&mut m.reads.iter().zip(&self.row_of).filter(|r| *r.1 == k).map(|r| r.0.x));
                Along::of(first, count, &pictures[row.picture as usize])
            });
            let rows = rows.collect();
            let mut across = Vec::new();
            let mut last = [ZEROS; 2];
            if m.asks_column {
                room(&mut across, n);
                for x in 0..n {
                    across[x / 8].0[x % 8] = column(job, at + x);
                }
                let lot = M::LANES * m.wide;
                for l in 0..lot {
                    last[l / 8].0[l % 8] = column(job, to - lot + l);
                }
            }
            stretches.push(Stretch { from: at as i32, to: to as i32, columns: (0..columns.len() / w).map(|k| columns[k * w + at]).collect(), windows: windows.collect(), rows, across, last });
        }
        // (One made for another run may go here and there.)
        if stretches.iter().map(|s| s.to - s.from).sum::<i32>() * 3 < job.pics.width {
            return None;
        }
        let mut numbers = numbers.to_vec();
        numbers.extend(self.more.iter().map(|n| worked_out(n, job, &|_| 0)));
        Some(Laid { stretches, numbers })
    }
}

/// A stretch cut where a longer part ends in which nothing turns: what lies
/// between those goes together, and none is shorter than `SHORTEST`.
fn parted(turns: &[bool], from: usize, to: usize, parts: &mut Vec<(usize, usize)>) {
    let begun = parts.len();
    let mut at = from;
    let mut last_long = true;
    for x in from + 1..=to {
        if x < to && !turns[x] {
            continue;
        }
        let long = x - at >= 3 * SHORTEST;
        match parts[begun..].last_mut() {
            Some(part) if !long && !last_long => part.1 = x,
            _ => parts.push((at, x)),
        }
        (at, last_long) = (x, long);
    }
    // One too short takes of the longer one beside it.
    for k in begun..parts.len() {
        let short = SHORTEST.saturating_sub(parts[k].1 - parts[k].0);
        if short > 0 && k > begun {
            parts[k].0 -= short;
            parts[k - 1].1 -= short;
        } else if short > 0 && k + 1 < parts.len() {
            parts[k].1 += short;
            parts[k + 1].0 += short;
        }
    }
}

/// The middles of a run's rows, where there are any.
pub struct Middles<'a> {
    judge: &'a Judge,
    drawn: Arc<Drawn>,
    laid: Laid,
    pictures: [Lies; 2],
    row_number: Option<usize>,
    strip: Option<Strip>,
}

impl<'a> Middles<'a> {
    pub unsafe fn of<M: Maker>(judge: &'a Judge, p: &Program, made: &Mutex<Drawings>, job: &RunJob, numbers: &[u32], row_number: Option<usize>) -> Option<Middles<'a>> {
        if job.pics.width < NARROWEST || job.pics.height < 1 {
            return None;
        }
        #[cfg(test)]
        if LEFT_OUT.load(std::sync::atomic::Ordering::Relaxed) {
            return None;
        }
        let there = {
            let made = made.lock().unwrap_or_else(PoisonError::into_inner);
            if made.drawn.is_empty() && made.left == 0 {
                return None;
            }
            made.drawn.clone()
        };
        let mut room = Room::new();
        let columns = judge.columns::<M>(job, numbers, &mut room);
        let done = |drawn: Arc<Drawn>, laid, halfway: &[u32]| {
            let strip = drawn.strip::<M>(&laid, halfway);
            Middles { judge, drawn, laid, pictures: [lies(job, 0), lies(job, 1)], row_number, strip }
        };
        // One that goes as the row halfway down does.
        let (width, height) = (job.pics.width as usize, job.pics.height as usize);
        let halfway = judge.rows::<M>(job, numbers, row_number, height as i32 / 2..height as i32 / 2 + 1, &mut room);
        for drawn in there {
            if drawn.goes(|k| halfway[k as usize]) {
                if let Some(laid) = drawn.lay::<M>(job, numbers, &columns) {
                    return Some(done(drawn, laid, &halfway));
                }
            }
        }
        let mut made = made.lock().unwrap_or_else(PoisonError::into_inner);
        if made.left == 0 {
            return None;
        }
        let lie = [0, 1].map(|k| lies(job, k)).map(|p| (p.left, p.wide));
        let kinds = judge.cuts.columns_go(&Looked { columns: &columns, width, rows: &[], height: 0, lie })?;
        made.left -= 1;
        let rows = judge.rows::<M>(job, numbers, row_number, 0..height as i32, &mut room);
        let looked = Looked { columns: &columns, width, rows: &rows, height, lie };
        let drawn = Arc::new(Drawn::new::<M>(judge, p, made.pool.clone(), kinds, &looked, made.ordinary)?);
        made.drawn.push(drawn.clone());
        drop(made);
        let laid = drawn.lay::<M>(job, numbers, &columns)?;
        Some(done(drawn, laid, &halfway))
    }

    /// How many rows are drawn together: `together` follows that many of `row`.
    pub fn high(&self) -> usize {
        self.strip.map_or(1, |s| s.high)
    }
    /// How many rows of a strip have numbers of their own.
    fn pools(&self) -> usize {
        if self.row_number.is_some() || !self.drawn.line.is_empty() { self.high() } else { 1 }
    }

    /// What is remembered of the pixels from this column on; of the last few that are
    /// drawn over again, beside that of all others.
    fn memory<M: Maker>(&self, r: &mut Room) -> impl Fn(usize, bool) -> Memory + Copy {
        let (each, lots) = (M::remembers(&self.drawn.code), self.lots());
        let all = if each == 0 { Memory::NONE } else { Memory { at: r.memory.as_mut_ptr().cast(), turn: r.turn, before: std::ptr::null_mut() } };
        move |x, again| all.on(if again { lots } else { x / B }, each)
    }
    fn lots(&self) -> usize {
        self.laid.stretches.last().map_or(0, |s| s.to as usize).div_ceil(B)
    }

    /// Before the first row of several.
    pub unsafe fn begin<M: Maker>(&self, r: &mut Room, turn: u64) {
        let (lanes, numbers) = (M::LANES, &self.laid.numbers);
        let many = self.laid.stretches.len();
        let pool = room(&mut r.pool, numbers.len() * lanes * many * self.pools());
        for (s, stretch) in (0..self.pools()).flat_map(|turn| self.laid.stretches.iter().enumerate().map(move |(s, stretch)| (turn * many + s, stretch))) {
            let pool = pool.add(s * numbers.len() * lanes);
            for (k, &v) in numbers.iter().enumerate() {
                set(pool, lanes, k, v);
            }
            for &(k, which) in &self.drawn.stretch {
                set(pool, lanes, k, stretch.columns[which as usize]);
            }
        }
        let slots = self.drawn.slots.max(self.judge.slots).max(1);
        room(&mut r.slots, slots * lanes);
        r.turn = turn;
        // (One more: for the last few columns, which are drawn over again.)
        remember(&mut r.memory, M::remembers(&self.drawn.code) * (self.lots() + 1));
        let (mut kept, mut nothing) = (0, 0);
        for s in &self.laid.stretches {
            let rows = || s.rows.iter().chain(s.windows.iter().flat_map(|w| &w.2));
            let copied: usize = rows().filter(|a| a.copied()).map(|a| a.count * 4).sum();
            kept = kept.max(copied + s.windows.iter().zip(&self.drawn.middle.windows).map(|((_, n, _), w)| w.outs * n).sum::<usize>());
            nothing = nothing.max(rows().map(|a| a.count).max().unwrap_or(0));
        }
        if r.kept.len() < kept + 8 {
            r.kept.resize(kept + 8, 0.0);
        }
        if r.nothing.len() < nothing * 4 + 32 {
            r.nothing.resize(nothing * 4 + 32, 0.0);
        }
    }

    /// Draws of a row what can be, and leaves `rest` the columns that cannot.
    /// `turn`: which it is of the rows that are drawn together, if any are.
    pub unsafe fn row<M: Maker>(&self, r: &mut Room, job: &RunJob, y: i32, turn: usize, to: *mut f32, rest: &mut dyn FnMut(i32, i32)) {
        let lanes = M::LANES;
        let (d, numbers) = (&*self.drawn, self.laid.numbers.len());
        let pool = r.pool.as_mut_ptr().cast::<u32>().add(turn % self.pools() * self.laid.stretches.len() * numbers * lanes);
        let pool_of = |s: usize| pool.add(s * numbers * lanes);
        if let Some(k) = self.row_number {
            for s in 0..self.laid.stretches.len() {
                set(pool_of(s), lanes, k, row(job, y));
            }
        }
        let slots = r.slots.as_mut_ptr().cast::<u32>();
        let mut table: Vec<*mut u8> = Vec::with_capacity(d.middle.reads.len() + d.middle.kept.len() + 1);
        let mut starts: Vec<*mut f32> = Vec::with_capacity(d.rows.len());
        let plain = beside::<M>(job, std::ptr::null(), [0; 2]);
        let homes = self.judge.row::<M>(pool, numbers, &plain, &mut r.homes, slots);
        let down = |k: u32| *homes.add(M::home(self.judge.cuts.rows.len().max(1), 0, k as usize) * lanes);
        if !d.goes(down) {
            return rest(0, job.pics.width);
        }
        let nothing = r.nothing.as_ptr();
        let kept = r.kept.as_mut_ptr();
        // Where the first of these columns of a row lies.
        let pixels = |picture: u32, y: u32, unless: &[u32], a: &Along, free: &mut *mut f32| -> *mut f32 {
            let (p, y) = (&self.pictures[picture as usize], down(y));
            if a.end == 0 || !inside(y, p.top, p.high) || unless.iter().any(|&k| down(k) != 0) {
                return nothing.cast_mut();
            }
            let row = p.pixels.offset(y.wrapping_sub(p.top as u32) as isize * p.stride).cast_mut();
            let row = row.wrapping_offset((a.first as i32 as isize - p.left as isize) * 4);
            if !a.copied() {
                return row;
            }
            let copy = *free;
            *free = copy.add(a.count * 4);
            std::ptr::write_bytes(copy, 0, a.begin * 4);
            std::ptr::copy_nonoverlapping(row.wrapping_add(a.begin * 4), copy.add(a.begin * 4), (a.end - a.begin) * 4);
            std::ptr::write_bytes(copy.add(a.end * 4), 0, (a.count - a.end) * 4);
            copy
        };
        let memory = self.memory::<M>(r);
        // A piece along so many columns: by so many at once, and the last over
        // again with those before them where they do not come out even.
        // Of `count` columns those from one to before another: what lies beside them of
        // the last that are gone over at once is drawn along with them.
        // `at_x`: which column of the picture the first is, if what is worked out may be
        // remembered for the next row.
        let along = |at: usize, wide: usize, table: &[*mut u8], pixels: usize, at_x: Option<usize>, count: usize, (first, end): (usize, usize), pool: *const u32, across: *const u32, last: *const u32| {
            let sizes = [numbers, if across.is_null() { 0 } else { wide }, d.slots.max(1)].map(|n| n * lanes);
            let lanes = lanes * wide;
            let beside = beside::<M>(job, table.as_ptr(), [pixels, table.len() - pixels]);
            let go = |from: usize, count: usize, homes: *const u32, last: bool| {
                let memory = at_x.map_or(Memory::NONE, |x| memory(x + from, last));
                M::go(&d.code, at, Given { homes: homes.cast_mut(), pool, mask: columns_on(from), beside: &beside, count, slots, sizes, wide, epoch: 0, memory });
            };
            let even = count - count % lanes;
            let (first, whole) = (first / lanes * lanes, end.next_multiple_of(lanes).min(even));
            if first < whole {
                go(first, (whole - first) / lanes, if across.is_null() { across } else { across.add(first) }, false);
            }
            if end > even {
                go(count - lanes, 1, last, true);
            }
        };
        let mut x = 0;
        for (s, stretch) in self.laid.stretches.iter().enumerate() {
            if stretch.from > x {
                rest(x, stretch.from);
            }
            x = stretch.to;
            let pool = pool_of(s);
            for &(k, which) in &d.line {
                set(pool, lanes, k, down(which));
            }
            let none = std::ptr::null();
            let mut free = kept;
            let mut rows_of = [std::ptr::null_mut::<f32>(); 32];
            let mut more = Vec::new();
            for (k, (w, (_, count, rows))) in d.middle.windows.iter().zip(&stretch.windows).enumerate() {
                let made = free;
                free = free.add(w.outs * count);
                table.clear();
                table.extend(w.reads.iter().zip(rows).map(|(r, a)| pixels(r.picture, r.y, &r.unless, a, &mut free).cast::<u8>()));
                table.extend((0..w.outs).map(|o| made.add(o * count).cast::<u8>()));
                along(d.windows[k], 1, &table, w.reads.len(), None, *count, (0, *count), pool, none, none);
                if k < rows_of.len() { rows_of[k] = made } else { more.push(made) }
            }
            starts.clear();
            starts.extend(d.rows.iter().zip(&stretch.rows).map(|(r, a)| pixels(r.picture, r.y, &r.unless, a, &mut free)));
            table.clear();
            table.extend(d.middle.reads.iter().zip(&d.row_of).map(|(r, &k)| {
                starts[k].wrapping_add(stretch.columns[r.x as usize].wrapping_sub(stretch.rows[k].first) as usize * 4).cast::<u8>()
            }));
            table.push(to.add(stretch.from as usize * 4).cast());
            table.extend(d.middle.kept.iter().map(|k| {
                let w = k.window as usize;
                let (first, count, _) = stretch.windows[w];
                let base = if w < rows_of.len() { rows_of[w] } else { more[w - rows_of.len()] };
                base.add(k.out as usize * count + stretch.columns[k.x as usize].wrapping_sub(first) as usize).cast::<u8>()
            }));
            if self.strip.is_some() {
                r.ready.push(Ready { stretch: s, turn, pool, table: r.tables.len() });
                r.tables.extend(&table);
            } else {
                let (across, last) = if d.middle.asks_column { (stretch.across.as_ptr().cast(), stretch.last.as_ptr().cast()) } else { (none, none) };
                for (first, end) in job.runs(y).filter_map(|run| within(run, stretch.from, stretch.to)) {
                    let part = ((first - stretch.from) as usize, (end - stretch.from) as usize);
                    along(d.body, d.middle.wide, &table, d.middle.reads.len() + 1, Some(stretch.from as usize), (stretch.to - stretch.from) as usize, part, pool, across, last);
                }
            }
            #[cfg(test)]
            DRAWN.fetch_add((stretch.to - stretch.from) as usize, std::sync::atomic::Ordering::Relaxed);
        }
        if x < job.pics.width {
            rest(x, job.pics.width);
        }
    }
    /// Draws what waits of the rows that go together.
    pub unsafe fn together<M: Maker>(&self, r: &mut Room, job: &RunJob) {
        let Some(strip) = self.strip else { return };
        let (d, numbers) = (&*self.drawn, self.laid.numbers.len());
        let (wide, homes) = (d.middle.wide, if d.middle.asks_column { d.middle.wide } else { 0 });
        let lot = M::LANES * wide;
        let sizes = [numbers, homes, d.slots.max(1)].map(|n| n * M::LANES);
        let slots = r.slots.as_mut_ptr().cast::<u32>();
        let mut beside = beside::<M>(job, std::ptr::null(), [d.middle.reads.len() + 1, d.middle.kept.len()]);
        let memory = self.memory::<M>(r);
        r.ready.sort_unstable_by_key(|one| (one.stretch, one.turn % strip.step, one.turn));
        for rows in r.ready.chunk_by(|a, b| a.stretch == b.stretch) {
            let stretch = &self.laid.stretches[rows[0].stretch];
            let mut go = |from: usize, count: usize, homes: *const u32, last: bool| {
                for one in rows {
                    beside.near = r.tables.as_ptr().add(one.table);
                    M::go(&d.code, d.body, Given { homes: homes.cast_mut(), pool: one.pool, mask: columns_on(from), beside: &beside, count, slots, sizes, wide, epoch: 0, memory: memory(stretch.from as usize + from, last) });
                }
            };
            let count = (stretch.to - stretch.from) as usize;
            #[cfg(test)]
            TOGETHER.fetch_add(count * rows.len(), std::sync::atomic::Ordering::Relaxed);
            let even = count - count % lot;
            for from in (0..even).step_by(strip.broad) {
                let homes = if d.middle.asks_column { stretch.across.as_ptr().cast::<u32>().add(from) } else { std::ptr::null() };
                go(from, strip.broad.min(even - from) / lot, homes, false);
            }
            if even < count {
                go(count - lot, 1, if d.middle.asks_column { stretch.last.as_ptr().cast() } else { std::ptr::null() }, true);
            }
        }
        r.ready.clear();
        r.tables.clear();
    }
}
