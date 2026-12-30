//! What an effect tells as outlines (wavy_render's sketch.rs), drawn on the card: a
//! flock of birds, each at every moment the shutter is open, all of them in one go. It
//! is what the processor makes of the same, worked out in the same steps.
//!
//! An edge adds to each pixel it goes through how much of it lies right of the edge, less
//! what does in the pixel before; added up along a row, that is what is covered. There
//! are two million edges in such a frame, two pixels long, and what a card is slow at is
//! the corners of so many boxes, not what it is asked at a pixel. So four edges that
//! follow one another are drawn as one box, each of its pixels asking all four: that takes
//! a third of the time. (Eight ask too much of each pixel, two leave too many boxes.) Their
//! corners are handed over as two halves of a number each, which is what a card carries
//! from corners to pixels most quickly; edges that lie too far apart for that, or left of
//! what is worked on, go the long way.
//!
//! All else is done with every pixel of the drawings at once -- added up, sixteen at a
//! time; softened; the same in blocks, by how it goes in time, for the faint shade; and
//! painted -- and costs next to nothing. The drawings lie side by side on sheets, with
//! as much clear room round each as is read past its sides, and what comes out is one
//! picture that stays on the card, each drawing a part of it.

use std::collections::HashMap;
use std::ops::Range;
use std::sync::Arc;

use crate::stage::{Table, Target};
use crate::still::{Pictures, Still};
use crate::{Able, Gl, Named};

/// So many edges are drawn as one: as many as go into a small box.
const EACH: [usize; KINDS] = [16, 8, 4];
const KINDS: usize = 3;
/// How many pixels a box of so many edges may be across and down, for them to be drawn so.
const WITHIN: [f32; KINDS] = [10.0, 12.0, CLOSE];
/// The most ways in which it is told how something goes in time: four to a picture.
pub const WAYS: usize = 16;
/// The most levels of softness a drawing may have.
pub const LEVELS: usize = 8;
/// How many pixels across and down the edges drawn as one may take up, for their corners
/// to be handed over in halves of a number.
const CLOSE: f32 = 60.0;
/// So many cells are added up at a time.
const RUN: i32 = 16;
/// About so many pixels are worked on at once: what more there is comes after them, in the
/// same memory.
const AT_ONCE: usize = 4 << 20;

/// The lines round all that something covers, no place within two of them: as the card
/// reads them.
#[derive(Debug)]
pub struct Lines {
    /// Two corners to a row. A line begins with a row of its own, and ends with one that has
    /// its last corner twice.
    rows: Vec<[f32; 4]>,
    lines: Vec<Line>,
    edges: usize,
}

/// One of them: the row it begins with, how many rows further its last is, and how far across
/// and down its edges go at the most that are drawn as one, by how many those are (`EACH`).
#[derive(Clone, Copy, Debug)]
struct Line {
    first: u32,
    rows: u32,
    far: [[f32; 2]; KINDS],
}

impl Lines {
    /// Of lines whose corners come one after another, each ending where `ends` says.
    pub fn of(corners: &[[f32; 2]], ends: &[u32]) -> Lines {
        let mut lines = Lines { rows: Vec::with_capacity(corners.len() / 2 + ends.len() * 2), lines: Vec::with_capacity(ends.len()), edges: 0 };
        let mut from = 0;
        for &end in ends {
            let own = &corners[from..end as usize];
            from = end as usize;
            let [_, .., last] = own else { continue };
            let many = own.len() - 1;
            let far = EACH.map(|each| {
                let mut far = [0.0f32; 2];
                for from in (0..many).step_by(each) {
                    let some = &own[from..=(from + each).min(many)];
                    for (way, far) in far.iter_mut().enumerate() {
                        let (low, high) = some.iter().fold((f32::INFINITY, f32::NEG_INFINITY), |(low, high), p| (low.min(p[way]), high.max(p[way])));
                        *far = far.max(high - low);
                    }
                }
                far
            });
            lines.edges += many;
            lines.lines.push(Line { first: lines.rows.len() as u32, rows: many.div_ceil(2) as u32, far });
            // (What is past its end is where it ends: an edge to there is none.)
            lines.rows.extend(own[..many].chunks(2).map(|two| [two[0][0], two[0][1], two.get(1).unwrap_or(last)[0], two.get(1).unwrap_or(last)[1]]));
            lines.rows.push([last[0], last[1], last[0], last[1]]);
        }
        lines
    }

    pub fn edges(&self) -> usize {
        self.edges
    }

    pub fn bytes(&self) -> usize {
        self.rows.len() * 16 + self.lines.len() * std::mem::size_of::<Line>()
    }
}

/// What a drawing covers at one of its moments.
#[derive(Clone, Debug)]
pub struct Moment {
    pub lines: Arc<Lines>,
    /// What takes their corners to the pixels worked on: rows of a 3 x 3, the last how deep
    /// they lie.
    pub place: [f32; 9],
    /// How much of what is so then goes into each of the ways it is told in how that goes
    /// in time: of what lies right of an edge that goes down.
    pub ways: [f32; WAYS],
    /// How many pixels across, and how many down, a step goes at the most along their own x,
    /// and along their y.
    pub stretch: [[f32; 2]; 2],
    /// None of them comes from left of what is worked on.
    pub within: bool,
}

/// A spread of each point over those on a line through it: how much stays, how much goes
/// so many steps either way.
#[derive(Clone, Debug)]
pub struct Spread {
    /// Places across and down one step goes.
    pub step: (isize, isize),
    /// The same all over, or for so many rows (`ROWS`) after one another each its own.
    pub taps: Vec<Vec<f32>>,
}

/// So many rows are spread alike, where what is lower lies nearer or farther.
pub const ROWS: usize = 8;

impl Spread {
    /// How far it goes at the most.
    pub fn reach(&self) -> usize {
        self.taps.iter().map(|taps| taps.len().saturating_sub(1)).max().unwrap_or(0)
    }
}

/// How soft something is where what tells that (`Piece::soft`; of the faint shade, how
/// near it lies) comes to so much.
#[derive(Clone, Debug)]
pub struct Level {
    pub at: f64,
    pub by: Vec<Spread>,
}

/// Something that goes evenly across and down: what it is at a corner, how much more a
/// step across, and a step down.
pub type Even = [f32; 3];

/// A drawing at some of its moments, painted as it lies in the middle of them.
#[derive(Clone, Debug)]
pub struct Piece {
    /// Where its part of the picture begins, and how large that is.
    pub at: (u32, u32),
    pub size: (u32, u32),
    /// The pixels worked on; how many of them, each way, are one of the picture's; and how
    /// many come before the picture's first.
    pub part: (u32, u32),
    pub fine: (u32, u32),
    pub skip: (u32, u32),
    pub moments: Vec<Moment>,
    /// The ways its moments are told in: 1, 4, 8 or 16; none where it has no shade.
    pub many: usize,
    /// The blocks the shade is worked out in: so many times two pixels, and how many blocks.
    pub block: [u32; 2],
    pub blocks: (u32, u32),
    /// How soft its edges are, and the faint shade, in blocks: between those of either it is
    /// read, wherever it is as soft as neither. No shade, and there are none of that.
    pub edges: Vec<Level>,
    pub shades: Vec<Level>,
    /// How near it lies, by blocks from the first's middle, and by pixels from the
    /// picture's first.
    pub near_blocks: Even,
    pub near: Even,
    /// What tells how soft its edges are at a pixel: so many times how near it lies there,
    /// and so many times that again as far as it is on the way from the one colour to the
    /// other.
    pub soft: [f32; 2],
    /// How strong the shade is; and one over all its moments come to.
    pub halo: f32,
    pub over: f32,
    /// The colours it goes from and to, straight, and how far on the way that is at a pixel
    /// of the picture: the one over the other, which is how near it lies.
    pub colours: [[f32; 4]; 2],
    pub way: Even,
    pub under: Even,
}

/// One drawing: its pieces added up in a picture so large.
#[derive(Clone, Debug)]
pub struct Drawing {
    pub size: (u32, u32),
    pub pieces: Vec<Piece>,
}

impl Drawing {
    /// The pixels worked on for it.
    pub fn pixels(&self) -> usize {
        self.pieces.iter().map(|p| p.part.0 as usize * p.part.1 as usize * p.edges.len()).sum()
    }

    /// The edges drawn for it.
    pub fn edges(&self) -> usize {
        self.pieces.iter().flat_map(|p| &p.moments).map(|m| m.lines.edges()).sum()
    }

    /// Whether every one of its pieces is something the card can do, `limit` the most
    /// pixels a side of a picture on it.
    pub fn can_be_drawn(&self, limit: i32) -> bool {
        let within = |v: (i32, i32)| v.0 <= limit && v.1 <= limit;
        let some = |levels: &[Level]| (1..=LEVELS).contains(&levels.len());
        within((self.size.0 as i32, self.size.1 as i32)) && self.pieces.iter().all(|p| some(&p.edges) && (p.many == 0 || some(&p.shades)) && p.many <= WAYS && within(p.cells().size) && within(p.low().size))
    }
}

/// How something lies on its sheet: the box it is given; from which place on in it its
/// first copy lies, and how far down from each to the next.
#[derive(Clone, Copy, Debug, Default)]
struct Tile {
    size: (i32, i32),
    from: (i32, i32),
    pace: i32,
}

impl Tile {
    /// `many` copies one below the other, each with `reach` places of room round it, their
    /// left side at a whole run of cells.
    fn of((wide, tall): (u32, u32), reach: usize, many: usize) -> Tile {
        let (wide, tall, reach) = (wide as i32, tall as i32, reach as i32);
        let up = |v: i32| (v + RUN - 1) / RUN * RUN;
        let pace = tall + 2 * reach;
        Tile { size: (up(up(reach) + up(wide) + reach), pace * many as i32), from: (up(reach), reach), pace }
    }

    fn at(&self, (x, y): (i32, i32), copy: usize) -> (i32, i32) {
        (x + self.from.0, y + self.from.1 + self.pace * copy as i32)
    }
}

/// How far any of them reads.
fn reach(levels: &[Level]) -> usize {
    levels.iter().flat_map(|level| level.by.iter().map(Spread::reach)).max().unwrap_or(0)
}

impl Piece {
    /// Its pixels, once for each level.
    fn cells(&self) -> Tile {
        Tile::of(self.part, reach(&self.edges), self.edges.len())
    }

    /// The pictures its ways take.
    fn groups(&self) -> usize {
        self.many.div_ceil(4)
    }

    /// Its blocks, once for each picture of the ways and each level.
    fn low(&self) -> Tile {
        if self.many == 0 { Tile::default() } else { Tile::of(self.blocks, reach(&self.shades), self.shades.len() * self.groups()) }
    }
}

/// Boxes side by side on a sheet, the tallest first, each as high up as it goes: where they
/// are, and how large the sheet is. (A chip that draws by tiles goes over all of it in every
/// round, whether there is anything or not.)
fn put_together(boxes: &[(i32, i32)], limit: i32) -> (Vec<(i32, i32)>, (i32, i32)) {
    let all: f64 = boxes.iter().map(|b| f64::from(b.0) * f64::from(b.1)).sum::<f64>() * 1.1;
    let most = |of: &dyn Fn(&(i32, i32)) -> i32| boxes.iter().map(of).max().unwrap_or(0);
    let widest = most(&|b| b.0);
    // (About as tall as it is wide, or as the tallest of them; and one frame's as wide as the
    // next one's.)
    let tall = all.sqrt().max(f64::from(most(&|b| b.1))).max(1.0);
    let wide = ((all / tall / 256.0).ceil() as i32 * 256).clamp(widest.max(1), limit.max(widest).max(1));
    let mut order: Vec<usize> = (0..boxes.len()).filter(|&k| boxes[k].0 > 0 && boxes[k].1 > 0).collect();
    order.sort_by_key(|&k| std::cmp::Reverse(boxes[k].1));
    let mut places = vec![(0, 0); boxes.len()];
    let mut size = (0, 0);
    // How far down it is taken: from where on across, up to where the next begins.
    let mut taken: Vec<(i32, i32)> = vec![(0, 0)];
    for k in order {
        let (w, h) = boxes[k];
        let under = |from: usize| taken[from..].iter().take_while(|t| t.0 < taken[from].0 + w).map(|t| t.1).max().unwrap_or(0);
        let from = (0..taken.len()).filter(|&n| taken[n].0 + w <= wide).min_by_key(|&n| under(n)).unwrap_or(0);
        let (x, y) = (taken[from].0, under(from));
        places[k] = (x, y);
        size = (size.0.max(x + w), size.1.max(y + h));
        let to = from + taken[from..].iter().take_while(|t| t.0 < x + w).count();
        let after = taken.get(to).map_or(wide, |t| t.0);
        let rest = (after > x + w).then_some((x + w, taken[to - 1].1));
        taken.splice(from..to, [(x, y + h)].into_iter().chain(rest));
    }
    (places, size)
}

/// What became of some drawings: drawn in so many milliseconds, or with nobody looking at a
/// clock; not asked of the card, for the program was out of sight; or not drawn, for the
/// card could not.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Drew {
    In(f64),
    Untimed,
    Unasked,
    Not,
}

/// Whoever is to be told that, once the card has drawn them.
pub type Told = Box<dyn FnOnce(Drew) + Send>;

/// Some of the rows of numbers, a few to each of what one pass draws.
type Rows = (usize, usize);

/// Drawings as the card is told of them.
#[derive(Debug, Default)]
pub(crate) struct Flock {
    /// Each once, in the order they lie in one table.
    lines: Vec<Arc<Lines>>,
    corners: usize,
    /// Of all that is drawn as one, the row it begins with -- and in the topmost bits how
    /// many further its line ends, as far as that matters --, and the row of its moment.
    spots: Vec<[u32; 2]>,
    /// Those of so many edges (`EACH`), and those that go the long way: of what has a shade
    /// first and then of the others.
    runs: [[Range<usize>; 2]; KINDS + 1],
    /// How many pictures the ways of any of them take.
    groups: usize,
    numbers: Vec<[f32; 4]>,
    cells: (i32, i32),
    low: (i32, i32),
    shone: (i32, i32),
    pub(crate) picture: (i32, i32),
    /// What each pass draws: from which row on, and how many.
    added: Rows,
    added_low: Rows,
    edge: Vec<Rows>,
    shade: Vec<Rows>,
    shines: Rows,
    paints: Rows,
}

/// So many rows of numbers each of what a pass draws has.
const OF_A_SPREAD: usize = 3;
const OF_A_SHINE: usize = 7;
const OF_A_PAINT: usize = 12;

fn row(v: [i32; 4]) -> [f32; 4] {
    v.map(|v| v as f32)
}

/// Where each of the levels is, in two rows.
fn places(levels: &[Level]) -> [[f32; 4]; 2] {
    let of = |k: usize| levels.get(k).map_or(0.0, |level| level.at as f32);
    [std::array::from_fn(of), std::array::from_fn(|k| of(k + 4))]
}

/// Something spread: where it goes, what of the sheet it is read from, and by what.
struct Spreading<'a> {
    to: (i32, i32),
    size: (u32, u32),
    /// Rows further up.
    from: i32,
    by: Option<&'a Spread>,
}

/// The rows of numbers of what is spread in one pass.
fn spreading(numbers: &mut Vec<[f32; 4]>, all: &[Spreading]) -> Rows {
    let as_it_is = numbers.len();
    numbers.push([1.0, 0.0, 0.0, 0.0]);
    let told: Vec<[f32; 4]> = all
        .iter()
        .map(|one| {
            let Some(by) = one.by else { return row([0, as_it_is as i32, 0, 1]) };
            let (first, reach) = (numbers.len(), by.reach());
            for taps in &by.taps {
                let of = |k: usize| taps.get(k).copied().unwrap_or(0.0);
                numbers.extend((0..=reach).step_by(4).map(|k| std::array::from_fn(|n| of(k + n))));
            }
            row([reach as i32, first as i32, reach as i32 / 4 + 1, by.taps.len() as i32])
        })
        .collect();
    let from = numbers.len();
    for (one, told) in all.iter().zip(told) {
        let step = one.by.map_or((0, 0), |by| by.step);
        numbers.extend([row([one.to.0, one.to.1, one.size.0 as i32, one.size.1 as i32]), row([0, -one.from, step.0 as i32, step.1 as i32]), told]);
    }
    (from, all.len())
}

/// Where in a spot's first number it is told how many rows further its line ends.
const LEFT: u32 = 28;

impl Moment {
    /// How a line of it is drawn: as which of `EACH`, or (past them) the long way.
    fn kind(&self, line: &Line) -> usize {
        if !self.within {
            return KINDS;
        }
        let goes = |far: [f32; 2]| self.stretch.iter().map(|by| far[0] * by[0] + far[1] * by[1]).fold(0.0, f32::max);
        (0..KINDS).find(|&kind| goes(line.far[kind]) < WITHIN[kind]).unwrap_or(KINDS)
    }
}

impl Flock {
    /// Those drawings side by side; and where each lies in the picture that comes out.
    pub(crate) fn of(drawings: &[Drawing], limit: i32) -> (Flock, Vec<(u32, u32)>) {
        let mut flock = Flock::default();
        let (places, picture) = put_together(&drawings.iter().map(|d| (d.size.0 as i32, d.size.1 as i32)).collect::<Vec<_>>(), limit);
        flock.picture = picture;
        let pieces: Vec<(&Piece, (i32, i32))> = drawings.iter().zip(&places).flat_map(|(d, at)| d.pieces.iter().map(|p| (p, (at.0 + p.at.0 as i32, at.1 + p.at.1 as i32)))).collect();
        let cells: Vec<Tile> = pieces.iter().map(|(p, _)| p.cells()).collect();
        let low: Vec<Tile> = pieces.iter().map(|(p, _)| p.low()).collect();
        let sizes = |tiles: &[Tile]| tiles.iter().map(|t| t.size).collect::<Vec<_>>();
        let (at_cells, at_low, at_shone);
        (at_cells, flock.cells) = put_together(&sizes(&cells), limit);
        (at_low, flock.low) = put_together(&sizes(&low), limit);
        (at_shone, flock.shone) = put_together(&pieces.iter().map(|(p, _)| if p.many > 0 { (p.blocks.0 as i32, p.blocks.1 as i32) } else { (0, 0) }).collect::<Vec<_>>(), limit);
        flock.groups = pieces.iter().map(|(p, _)| p.groups()).max().unwrap_or(0);

        // The lines of every moment.
        let mut spots: [[Vec<[u32; 2]>; 2]; KINDS + 1] = Default::default();
        let mut known: HashMap<*const Lines, usize> = HashMap::new();
        for (k, (p, _)) in pieces.iter().enumerate() {
            let cell = cells[k].at(at_cells[k], 0);
            let blocks = low[k].at(at_low[k], 0);
            let by = p.block.map(|b| 1.0 / (1u32 << b) as f32);
            for m in &p.moments {
                let first = *known.entry(Arc::as_ptr(&m.lines)).or_insert_with(|| {
                    let first = flock.corners;
                    flock.lines.push(m.lines.clone());
                    flock.corners += m.lines.rows.len();
                    first
                }) as u32;
                let told = flock.numbers.len() as u32;
                for line in &m.lines.lines {
                    let kind = m.kind(line);
                    let rows = EACH[kind.min(KINDS - 1)] as u32 / 2;
                    let on = &mut spots[kind][usize::from(p.many == 0)];
                    on.extend((0..line.rows).step_by(rows as usize).map(|k| [(first + line.first + k) | ((line.rows - k).min(rows) << LEFT), told]));
                }
                let [a, b, c] = [0, 3, 6].map(|k| [m.place[k], m.place[k + 1], m.place[k + 2], 0.0]);
                flock.numbers.extend([a, b, c]);
                flock.numbers.push(row([cell.0, cell.1, p.part.0 as i32, p.part.1 as i32]));
                flock.numbers.push([blocks.0 as f32, blocks.1 as f32, by[0], by[1]]);
                flock.numbers.push(row([p.blocks.0 as i32, p.blocks.1 as i32, p.groups() as i32, low[k].pace]));
                flock.numbers.extend(m.ways.chunks_exact(4).map(|four| [four[0], four[1], four[2], four[3]]));
            }
        }
        for (runs, spots) in flock.runs.iter_mut().zip(&spots) {
            for (run, spots) in runs.iter_mut().zip(spots) {
                let from = flock.spots.len();
                flock.spots.extend_from_slice(spots);
                *run = from..flock.spots.len();
            }
        }

        // What is added up: the cells of each, and the blocks of each by its ways.
        flock.added = (flock.numbers.len(), pieces.len());
        for (k, (p, _)) in pieces.iter().enumerate() {
            let at = cells[k].at(at_cells[k], 0);
            flock.numbers.push(row([at.0, at.1, p.part.0 as i32, p.part.1 as i32]));
        }
        let from = flock.numbers.len();
        for (k, (p, _)) in pieces.iter().enumerate() {
            for group in 0..p.groups() {
                let at = low[k].at(at_low[k], group);
                flock.numbers.push(row([at.0, at.1, p.blocks.0 as i32, p.blocks.1 as i32]));
            }
        }
        flock.added_low = (from, flock.numbers.len() - from);

        // Softened along one line after another: as often as any of them is, and as they are
        // where one is not. (Each level is made of the same in the first of them.)
        let edges = || pieces.iter().enumerate().flat_map(|(k, (p, _))| p.edges.iter().enumerate().map(move |(n, level)| (k, *p, n, level)));
        let apart = |many: usize, of: usize| many.max(usize::from(of > 1));
        let times = edges().map(|(_, p, _, level)| apart(level.by.len(), p.edges.len())).max().unwrap_or(0);
        for time in 0..times {
            let all: Vec<Spreading> = edges()
                .map(|(k, p, n, level)| Spreading { to: cells[k].at(at_cells[k], n), size: p.part, from: if time == 0 { n as i32 * cells[k].pace } else { 0 }, by: level.by.get(time) })
                .collect();
            flock.edge.push(spreading(&mut flock.numbers, &all));
        }
        let shades = || pieces.iter().enumerate().filter(|(_, (p, _))| p.many > 0).flat_map(|(k, (p, _))| p.shades.iter().enumerate().map(move |(n, level)| (k, *p, n, level)));
        let times = shades().map(|(_, p, _, level)| apart(level.by.len(), p.shades.len())).max().unwrap_or(0);
        for time in 0..times {
            let mut all = Vec::new();
            for (k, p, n, level) in shades() {
                for group in 0..p.groups() {
                    let copy = n * p.groups() + group;
                    let from = if time == 0 { (n * p.groups()) as i32 * low[k].pace } else { 0 };
                    all.push(Spreading { to: low[k].at(at_low[k], copy), size: p.blocks, from, by: level.by.get(time) });
                }
            }
            flock.shade.push(spreading(&mut flock.numbers, &all));
        }

        // The faint shade of each block, and the pictures.
        let from = flock.numbers.len();
        for (k, (p, _)) in pieces.iter().enumerate().filter(|(_, (p, _))| p.many > 0) {
            let (at, blocks, soft) = (at_shone[k], low[k].at(at_low[k], 0), cells[k].at(at_cells[k], p.edges.len() / 2));
            flock.numbers.push(row([at.0, at.1, p.blocks.0 as i32, p.blocks.1 as i32]));
            flock.numbers.push(row([blocks.0, blocks.1, low[k].pace, p.groups() as i32]));
            flock.numbers.push([p.shades.len() as f32, (1u32 << p.block[0]) as f32, (1u32 << p.block[1]) as f32, p.over]);
            flock.numbers.push([p.near_blocks[0], p.near_blocks[1], p.near_blocks[2], if p.many > 1 { 1.0 } else { 0.0 }]);
            flock.numbers.push(row([soft.0, soft.1, 0, 0]));
            flock.numbers.extend(self::places(&p.shades));
        }
        flock.shines = (from, (flock.numbers.len() - from) / OF_A_SHINE);
        flock.paints = (flock.numbers.len(), pieces.len());
        for (k, (p, at)) in pieces.iter().enumerate() {
            let soft = cells[k].at(at_cells[k], 0);
            flock.numbers.push(row([at.0, at.1, p.size.0 as i32, p.size.1 as i32]));
            flock.numbers.push(row([soft.0 + p.skip.0 as i32, soft.1 + p.skip.1 as i32, cells[k].pace, p.edges.len() as i32]));
            flock.numbers.push(row([at_shone[k].0, at_shone[k].1, p.blocks.0 as i32, p.blocks.1 as i32]));
            flock.numbers.push(row([p.block[0] as i32, p.block[1] as i32, p.fine.0 as i32, p.fine.1 as i32]));
            flock.numbers.push([p.skip.0 as f32, p.skip.1 as f32, if p.many > 0 { p.halo } else { 0.0 }, p.over]);
            flock.numbers.push([p.near[0], p.near[1], p.near[2], p.soft[0]]);
            flock.numbers.extend(p.colours);
            flock.numbers.extend([(p.way, p.soft[1]), (p.under, 0.0)].map(|(v, more)| [v[0], v[1], v[2], more]));
            flock.numbers.extend(self::places(&p.edges));
        }
        (flock, places.into_iter().map(|(x, y)| (x as u32, y as u32)).collect())
    }

    /// Whether the card can hold what is told of them, `rows` the most a table has, `limit`
    /// the most pixels a side.
    pub(crate) fn fits(&self, rows: usize, limit: i32) -> bool {
        let sheets = [self.cells, self.low, self.shone, self.picture];
        self.corners.max(self.spots.len()).max(self.numbers.len()) <= rows.min(1 << LEFT) && sheets.iter().all(|s| s.0 <= limit && s.1 <= limit)
    }

    /// What it holds, in bytes.
    pub(crate) fn bytes(&self) -> usize {
        self.corners * 16 + self.spots.len() * 8 + self.numbers.len() * 16
    }
}

/// The drawings in as many parts as it takes for no more of them to be worked on at once
/// than there is to be memory for: each takes the card some time however little there is in
/// it, so what would be left over goes with the last of them.
pub fn parted(drawings: Vec<Drawing>) -> Vec<Vec<Drawing>> {
    let mut parts: Vec<(Vec<Drawing>, usize)> = Vec::new();
    for drawing in drawings {
        let own = drawing.pixels();
        match parts.last_mut().filter(|(_, held)| held + own <= AT_ONCE) {
            Some((part, held)) => {
                part.push(drawing);
                *held += own;
            }
            None => parts.push((vec![drawing], own)),
        }
    }
    if let [.., (last, held), (rest, over)] = &mut parts[..] {
        if *held + *over <= AT_ONCE + AT_ONCE / 2 {
            last.append(rest);
            parts.pop();
        }
    }
    parts.into_iter().map(|(part, _)| part).collect()
}

/// So many edges as one box. `low`: in blocks, by the ways it goes in time; `close`: their
/// corners in halves of a number.
fn edges_drawn(many: usize, close: bool, low: bool) -> (String, String) {
    let each = |of: &dyn Fn(usize) -> String| (0..many).map(of).collect::<String>();
    let varying = |way: &str| {
        let lines: String = if close { (0..=many).map(|n| format!("flat {way} uint l{n};\n")).collect() } else { each(&|n| format!("flat {way} vec4 l{n};\n")) };
        format!("{lines}flat {way} {} from;\nflat {way} vec4 how;\n", if close { "uint" } else { "vec4" })
    };
    let fetched: String = (0..many / 2 + 1)
        .map(|r| {
            let rest = if r < many / 2 { format!(" at[{}] = put(ends.zw, a, b, c);", r * 2 + 1) } else { String::new() };
            format!("  {{ vec4 ends = texelFetch(corners, from_row + min({r}, left)); at[{}] = put(ends.xy, a, b, c);{rest} }}\n", r * 2)
        })
        .collect();
    let told = if close {
        format!("{}  uvec2 begins = uvec2(first + box.xy + 64.0);\n  from = begins.x | (begins.y << 16u);\n", (0..=many).map(|n| format!("  l{n} = told(at[{n}] - first);\n")).collect::<String>())
    } else {
        format!("{}  from = vec4(low + box.xy, at[{many}].y - low.y, least.x < 0.0 ? 1.0 : 0.0);\n", each(&|n| format!("  l{n} = told(at[{n}] - low, at[{}] - low);\n", n + 1)))
    };
    // (What lies left of them all is right of there in the first.)
    let past = if close { "" } else { "  if (least.x < 0.0) high.x = min(max(high.x, 1.0), box.z);\n" };
    let telling = if close {
        "// A place in 1024ths of a pixel, one half of a number across, one down.
uint told(vec2 p) { uvec2 w = uvec2(p * 1024.0 + 0.5); return w.x | (w.y << 16u); }"
    } else {
        "// Where an edge begins, how much it goes across for each row, and the other way round:
// nought where it hardly goes across at all.
vec4 told(vec2 p, vec2 q) {
  vec2 way = q - p;
  if (way.y == 0.0) return vec4(p, 0.0, 0.0);
  float lean = way.x / way.y;
  return vec4(p, lean, abs(lean) < 2e-3 ? 0.0 : way.y / way.x);
}"
    };
    let place = if low {
        "vec4 by = texelFetch(numbers, m + 4), blocks = texelFetch(numbers, m + 5);
  vec4 box = vec4(by.x, by.y + float(group) * blocks.w, blocks.xy);
  if (float(group) >= blocks.z) box.zw = vec2(0.0);
  how = texelFetch(numbers, m + 6 + group);
  a *= by.z; b *= by.w;"
    } else {
        "vec4 box = texelFetch(numbers, m + 3);
  how = texelFetch(numbers, m + 6);"
    };
    let vertex = format!(
        "#version 330 core
uniform samplerBuffer corners;
uniform samplerBuffer numbers;
uniform usamplerBuffer spots;
uniform int start;
uniform int group;
uniform vec2 size;
{}vec2 put(vec2 p, vec4 a, vec4 b, vec4 c) {{ vec3 v = vec3(p, 1.0); return vec2(dot(a.xyz, v), dot(b.xyz, v)) / dot(c.xyz, v); }}
{telling}
void main() {{
  uvec2 spot = texelFetch(spots, start + gl_InstanceID).xy;
  int m = int(spot.y), from_row = int(spot.x & 0xFFFFFFFu), left = int(spot.x >> 28u);
  vec4 a = texelFetch(numbers, m), b = texelFetch(numbers, m + 1), c = texelFetch(numbers, m + 2);
  {place}
  vec2 at[{}];
{fetched}  vec2 least = at[0], most = at[0];
  for (int n = 1; n <= {many}; ++n) {{ least = min(least, at[n]); most = max(most, at[n]); }}
  // The pixels any of them goes through, and one more on the right: no more than there are.
  vec2 first = floor(least);
  vec2 low = max(first, vec2(0.0)), high = min(vec2(floor(most.x) + 2.0, ceil(most.y)), box.zw);
{past}  high = max(high, low);
{told}  vec2 corner = vec2(float(gl_VertexID & 1), float((gl_VertexID >> 1) & 1));
  gl_Position = vec4((mix(low, high, corner) + box.xy) / size * 2.0 - 1.0, 0.0, 1.0);
}}",
        varying("out"),
        many + 1,
    );
    let head = format!(
        "#version 330 core
{}out vec4 result;
// All of a tent one pixel wide to either side, as far as `x`.
float tent(float x) {{ float u = clamp(x, -1.0, 1.0); return u - 0.5 * u * abs(u); }}
",
        varying("in")
    );
    let fragment = if close {
        format!(
            "{head}vec2 here(uint w) {{ return vec2(float(w & 65535u), float(w >> 16u)) * (1.0 / 1024.0); }}
float adds(vec2 p, vec2 q, vec2 pixel) {{
  vec2 way = q - p;
  float ya = clamp(p.y - pixel.y, 0.0, 1.0), yb = clamp(q.y - pixel.y, 0.0, 1.0);
  float lean = way.x / (way.y == 0.0 ? 1.0 : way.y);
  float x = p.x + (pixel.y - p.y) * lean - pixel.x;
  float xa = x + ya * lean, xb = x + yb * lean, wide = xb - xa;
  return (yb - ya) * (abs(wide) > 2e-3 ? (tent(xb) - tent(xa)) / wide : max(1.0 - abs(0.5 * (xa + xb)), 0.0));
}}
void main() {{
  vec2 pixel = floor(gl_FragCoord.xy) + 64.0 - vec2(float(from & 65535u), float(from >> 16u));
  float sum = 0.0;
  vec2 p = here(l0), q;
{}  result = sum * how;
}}",
            each(&|n| format!("  q = here(l{}); sum += adds(p, q, pixel); p = q;\n", n + 1))
        )
    } else {
        format!(
            "{head}float adds(vec4 l, float to, vec2 pixel) {{
  float ya = clamp(l.y - pixel.y, 0.0, 1.0), yb = clamp(to - pixel.y, 0.0, 1.0);
  float x = l.x + (pixel.y - l.y) * l.z - pixel.x;
  float xa = x + ya * l.z, xb = x + yb * l.z;
  return l.w == 0.0 ? (yb - ya) * max(1.0 - abs(0.5 * (xa + xb)), 0.0) : (tent(xb) - tent(xa)) * l.w;
}}
// The same in the first pixel of a row, which has all that lies left of it too.
float first(vec4 l, float to, vec2 pixel) {{
  float ya = clamp(l.y - pixel.y, 0.0, 1.0), yb = clamp(to - pixel.y, 0.0, 1.0);
  float x = l.x + (pixel.y - l.y) * l.z - pixel.x;
  float xa = x + ya * l.z, xb = x + yb * l.z, wide = xb - xa;
  if (abs(wide) < 2e-3) return (yb - ya) * clamp(1.0 - 0.5 * (xa + xb), 0.0, 1.0);
  float left = clamp(-xa / wide, 0.0, 1.0), right = clamp((1.0 - xa) / wide, 0.0, 1.0);
  float past = wide > 0.0 ? left : 1.0 - left;
  return (yb - ya) * (past + abs(right - left) * (1.0 - 0.5 * (clamp(xa, 0.0, 1.0) + clamp(xb, 0.0, 1.0))));
}}
void main() {{
  vec2 pixel = floor(gl_FragCoord.xy) - from.xy;
  float sum = 0.0;
  if (from.w > 0.5 && pixel.x < 0.5) {{
{}  }} else {{
{}  }}
  result = sum * how;
}}",
            each(&|n| format!("    sum += first(l{n}, {}, pixel);\n", if n + 1 < many { format!("l{}.y", n + 1) } else { "from.z".into() })),
            each(&|n| format!("    sum += adds(l{n}, {}, pixel);\n", if n + 1 < many { format!("l{}.y", n + 1) } else { "from.z".into() })),
        )
    };
    let only = |text: String| if low { text } else { text.replace("result = sum * how;", "result = vec4(sum * how.x);") };
    (vertex, only(fragment))
}

/// A box of a sheet, and the rows of numbers that go with it: handed over with their first
/// letters, `b` the box.
fn boxes(rows: usize, across: &str) -> String {
    let names: Vec<String> = (0..rows).map(|n| format!("r{n}")).collect();
    let outs: String = names.iter().map(|n| format!("flat out vec4 {n};\n")).collect();
    let give: String = names.iter().enumerate().map(|(k, n)| format!("  {n} = texelFetch(numbers, k + {k});\n")).collect();
    format!(
        "#version 330 core
uniform samplerBuffer numbers;
uniform int start;
uniform vec2 size;
{outs}void main() {{
  int k = start + gl_InstanceID * {rows};
{give}  vec4 box = r0;
  {across}
  vec2 corner = vec2(float(gl_VertexID & 1), float((gl_VertexID >> 1) & 1));
  gl_Position = vec4((box.xy + box.zw * corner) / size * 2.0 - 1.0, 0.0, 1.0);
}}"
    )
}

fn boxed(rows: usize, more: &str, body: &str) -> String {
    let ins: String = (0..rows).map(|n| format!("flat in vec4 r{n};\n")).collect();
    format!("#version 330 core\n{ins}{more}out vec4 result;\n{body}")
}

/// By runs of sixteen: a run is one place of what is drawn.
const BY_RUNS: &str = "box.x /= 16.0; box.z = ceil(box.z / 16.0);";

/// All of a run.
const OF_A_RUN: &str = "void main() {
  ivec2 at = ivec2(gl_FragCoord.xy);
  vec4 sum = vec4(0.0);
  for (int n = 0; n < 16; ++n) sum += texelFetch(cells, ivec2(at.x * 16 + n, at.y), 0);
  result = sum;
}";

/// All the runs before one.
const BEFORE: &str = "void main() {
  ivec2 at = ivec2(gl_FragCoord.xy);
  vec4 sum = vec4(0.0);
  for (int x = int(r0.x) / 16; x < at.x; ++x) sum += texelFetch(cells, ivec2(x, at.y), 0);
  result = sum;
}";

/// All the cells as far as one, itself among them.
const AS_FAR: &str = "void main() {
  ivec2 at = ivec2(gl_FragCoord.xy);
  vec4 sum = texelFetch(before, ivec2(at.x >> 4, at.y), 0);
  for (int x = at.x & ~15; x <= at.x; ++x) sum += texelFetch(cells, ivec2(x, at.y), 0);
  result = sum;
}";

/// Every point spread along a line.
const SPREAD: &str = "void main() {
  ivec2 at = ivec2(gl_FragCoord.xy);
  ivec2 from = at + ivec2(r1.xy), way = ivec2(r1.zw);
  int reach = int(r2.x);
  int k = int(r2.y) + min((at.y - int(r0.y)) / 8, int(r2.w) - 1) * int(r2.z);
  vec4 taps = texelFetch(numbers, k);
  vec4 sum = taps.x * texelFetch(cells, from, 0);
  for (int n = 1; n <= reach; ++n) {
    int part = n & 3;
    if (part == 0) taps = texelFetch(numbers, k + (n >> 2));
    float tap = part == 0 ? taps.x : (part == 1 ? taps.y : (part == 2 ? taps.z : taps.w));
    ivec2 far = way * n;
    sum += tap * (texelFetch(cells, from - far, 0) + texelFetch(cells, from + far, 0));
  }
  result = sum;
}";

/// Which of the levels something is between that comes to so much, and how far on the way:
/// of the two rows of where they are.
const BETWEEN: &str = "float level(int k, vec4 a, vec4 b) {
  vec4 four = k < 4 ? a : b;
  int part = k & 3;
  return part == 0 ? four.x : (part == 1 ? four.y : (part == 2 ? four.z : four.w));
}
float between(float at, int levels, vec4 a, vec4 b, out int k) {
  k = levels - 2;
  for (int n = levels - 2; n >= 1; --n) if (at < level(n, a, b)) k = n - 1;
  float low = level(k, a, b), high = level(k + 1, a, b);
  return clamp((at * at - low * low) / (high * high - low * low), 0.0, 1.0);
}
";

/// Of a block, how much of the faint shade there is on the mean of the moments; how much
/// less of it shows for the drawing going with it; and how much of the block the drawing
/// covers at some of them only.
const SHINE: &str = "void main() {
  ivec2 at = ivec2(gl_FragCoord.xy) - ivec2(r0.xy);
  ivec2 from = ivec2(r1.xy) + at;
  int pace = int(r1.z), groups = int(r1.w), levels = int(r2.x), k = 0;
  float t = levels > 1 ? between(dot(r3.xyz, vec3(1.0, vec2(at))), levels, r5, r6, k) : 0.0;
  float mean = 0.0, less = 0.0, some = 1.0;
  for (int g = 0; g < groups; ++g) {
    vec4 own = texelFetch(low, from + ivec2(0, g * pace), 0);
    vec4 shaded = texelFetch(shade, from + ivec2(0, (k * groups + g) * pace), 0);
    if (levels > 1) shaded = mix(shaded, texelFetch(shade, from + ivec2(0, ((k + 1) * groups + g) * pace), 0), t);
    if (g == 0) { mean = shaded.x; own.x = 0.0; }
    less += dot(own, shaded);
  }
  if (r3.w > 0.5) {
    ivec2 side = ivec2(r2.yz), first = ivec2(r4.xy) + at * side;
    some = 0.0;
    for (int y = 0; y < side.y; ++y) for (int x = 0; x < side.x; ++x) {
      float covered = texelFetch(soft, first + ivec2(x, y), 0).x;
      some += covered * max(1.0 - covered * r2.w, 0.0);
    }
    some /= float(side.x * side.y);
  } else less = 0.0;
  result = vec4(mean, less, some, 0.0);
}";

/// The picture: what is covered of each of its pixels, shaded, in its colours.
const PAINTED: &str = "vec3 three(float t) { return vec3(0.5 * (1.0 - t) * (1.0 - t), 0.5 + t * (1.0 - t), 0.5 * t * t); }
void main() {
  ivec2 pixel = ivec2(gl_FragCoord.xy) - ivec2(r0.xy);
  ivec2 fine = ivec2(r3.zw), twos = ivec2(r3.xy), side = ivec2(1 << twos.x, 1 << twos.y);
  int levels = int(r1.w);
  float halo = r4.z, over = r4.w, all = 0.0;
  for (int j = 0; j < fine.y; ++j) for (int i = 0; i < fine.x; ++i) {
    ivec2 p = ivec2(pixel.x * fine.x + i, pixel.y * fine.y + j);
    ivec2 from = ivec2(r1.xy) + p;
    float c;
    if (levels < 2) c = texelFetch(soft, from, 0).x;
    else {
      // (How far on the way it is: told for the middles of the picture's pixels.)
      float near = dot(r5.xyz, vec3(1.0, vec2(p))), at = r5.w * near;
      if (r8.w != 0.0) at += r8.w * max(min(dot(r8.xyz, vec3(1.0, (vec2(p) + 0.5) / vec2(fine) - 0.5)), near), 0.0);
      int k;
      float t = between(at, levels, r10, r11, k);
      from.y += k * int(r1.z);
      c = mix(texelFetch(soft, from, 0).x, texelFetch(soft, from + ivec2(0, int(r1.z)), 0).x, t);
    }
    if (halo > 0.0) {
      // Read between the middles of the blocks: half of each before and after at its edges.
      ivec2 q = p + ivec2(r4.xy), block = ivec2(q.x >> twos.x, q.y >> twos.y), last = ivec2(r2.zw) - 1;
      vec3 across = three((float(q.x - block.x * side.x) + 0.5) / float(side.x));
      vec3 down = three((float(q.y - block.y * side.y) + 0.5) / float(side.y));
      if (twos.x == 0) across = vec3(0.0, 1.0, 0.0);
      if (twos.y == 0) down = vec3(0.0, 1.0, 0.0);
      int far_x = twos.x == 0 ? 0 : 1, far_y = twos.y == 0 ? 0 : 1;
      vec3 faint = vec3(0.0);
      for (int y = -far_y; y <= far_y; ++y) for (int x = -far_x; x <= far_x; ++x) {
        ivec2 b = clamp(block + ivec2(x, y), ivec2(0), last);
        float a = x < 0 ? across.x : (x == 0 ? across.y : across.z), d = y < 0 ? down.x : (y == 0 ? down.y : down.z);
        faint += texelFetch(shone, ivec2(r2.xy) + b, 0).xyz * (a * d);
      }
      float here = c * max(1.0 - c * over, 0.0);
      c += halo * max(faint.x * (1.0 - c * over) - faint.y * here / max(faint.z, 1e-4), 0.0);
    }
    all += c;
  }
  vec3 at = vec3(1.0, vec2(pixel));
  float t = clamp(dot(r8.xyz, at) / dot(r9.xyz, at), 0.0, 1.0);
  vec4 colour = mix(r6, r7, t);
  float c = clamp(all / float(fine.x * fine.y), 0.0, 1.0) * colour.a * 255.0;
  result = floor(vec4(colour.rgb * c, c) + 0.5) / 255.0;
}";

/// The units their tables and pictures are read from.
const UNITS: [(&str, i32); 9] = [("corners", 1), ("numbers", 2), ("spots", 3), ("cells", 4), ("before", 5), ("low", 4), ("shade", 5), ("soft", 6), ("shone", 5)];

/// What it is all drawn by.
pub(crate) struct Programs {
    /// Edges by how many are one, and those that go the long way: as they are, and in blocks.
    edges: [[Named; 2]; KINDS + 1],
    of_a_run: Named,
    before: Named,
    as_far: Named,
    spread: Named,
    shine: Named,
    painted: Named,
}

impl Programs {
    /// # Safety
    /// `gl` is current on this thread.
    pub(crate) unsafe fn new(gl: &Gl) -> Result<Programs, String> {
        // (The edges of an outline are added up in floats, a cell at a time.)
        if !gl.adds_floats() {
            return Err("it does not add what it draws to floats".into());
        }
        let made = |vertex: &str, fragment: &str| unsafe {
            let names = UNITS.map(|(name, _)| name);
            let all: Vec<&'static str> = names.into_iter().chain(["start", "group", "size"]).collect();
            let named = Named::new(gl, &[(glow::VERTEX_SHADER, vertex), (glow::FRAGMENT_SHADER, fragment)], &all)?;
            gl.use_program(Some(named.program));
            for (name, unit) in UNITS {
                if named.at.contains_key(name) {
                    named.int(gl, name, unit);
                }
            }
            Ok::<Named, String>(named)
        };
        let edges = |kind: usize| {
            let of = |low: bool| {
                let (vertex, fragment) = edges_drawn(EACH[kind.min(KINDS - 1)], kind < KINDS, low);
                made(&vertex, &fragment)
            };
            Ok::<_, String>([of(false)?, of(true)?])
        };
        const CELLS: &str = "uniform sampler2D cells;\n";
        Ok(Programs {
            edges: [edges(0)?, edges(1)?, edges(2)?, edges(3)?],
            of_a_run: made(&boxes(1, BY_RUNS), &boxed(1, CELLS, OF_A_RUN))?,
            before: made(&boxes(1, BY_RUNS), &boxed(1, CELLS, BEFORE))?,
            as_far: made(&boxes(1, ""), &boxed(1, &[CELLS, "uniform sampler2D before;\n"].concat(), AS_FAR))?,
            spread: made(&boxes(OF_A_SPREAD, ""), &boxed(OF_A_SPREAD, &[CELLS, "uniform samplerBuffer numbers;\n"].concat(), SPREAD))?,
            shine: made(&boxes(OF_A_SHINE, ""), &boxed(OF_A_SHINE, "uniform sampler2D low;\nuniform sampler2D shade;\nuniform sampler2D soft;\n", &[BETWEEN, SHINE].concat()))?,
            painted: made(&boxes(OF_A_PAINT, ""), &boxed(OF_A_PAINT, "uniform sampler2D soft;\nuniform sampler2D shone;\n", &[BETWEEN, PAINTED].concat()))?,
        })
    }
}

pub(crate) struct Sketches {
    programs: Arc<Programs>,
    vao: glow::VertexArray,
    corners: Table,
    spots: Table,
    numbers: Table,
    /// The cells, added up and softened, back and forth between the two; and their runs.
    cells: [Target; 2],
    runs: [Target; 2],
    /// The same in blocks: one more, for what is covered of them is needed to the end.
    low: [Target; 3],
    low_runs: [Target; 2],
    shone: Target,
    /// What the picture is drawn through.
    out: glow::Framebuffer,
    limit: i32,
    table: usize,
}

/// Which of a kind of targets something is in.
type Which = usize;
/// The one of its sheets that something is added up in.
const SUMMED: Which = 1;
/// So many steps that takes.
const ADDING: usize = 3;

/// One of the two that are worked out step by step: the pixels, and the same in blocks.
struct Side<'a> {
    sheets: &'a [Target],
    runs: &'a [Target; 2],
    size: (i32, i32),
    added: Rows,
    spreads: &'a [Rows],
    /// What it is before it is spread is needed after that too.
    stays: bool,
}

impl Side<'_> {
    fn steps(&self) -> usize {
        ADDING + self.spreads.len()
    }
}

impl Sketches {
    /// # Safety
    /// `gl` is current on this thread, here and in what follows.
    pub(crate) unsafe fn new(gl: &Gl, programs: Arc<Programs>) -> Result<Sketches, String> {
        unsafe {
            let target = |inner: u32| Target::new(gl, inner);
            Ok(Sketches {
                programs,
                vao: gl.create_vertex_array()?,
                corners: Table::new(gl, glow::RGBA32F)?,
                spots: Table::new(gl, glow::RG32UI)?,
                numbers: Table::new(gl, glow::RGBA32F)?,
                cells: [target(glow::R32F)?, target(glow::R32F)?],
                runs: [target(glow::R32F)?, target(glow::R32F)?],
                low: [target(glow::RGBA32F)?, target(glow::RGBA16F)?, target(glow::RGBA16F)?],
                low_runs: [target(glow::RGBA32F)?, target(glow::RGBA32F)?],
                shone: target(glow::RGBA16F)?,
                out: gl.create_framebuffer()?,
                limit: gl.get_parameter_i32(glow::MAX_TEXTURE_SIZE),
                table: Able::of(gl).table,
            })
        }
    }

    /// All of the flock drawn, into a picture that stays on the card.
    pub(crate) unsafe fn draw(&mut self, gl: &Gl, held: &mut Pictures, flock: &Flock, into: &Arc<Still>) -> Result<(), String> {
        if !flock.fits(self.table, self.limit) {
            return Err(crate::TOO_MUCH.into());
        }
        held.next();
        unsafe {
            for off in [glow::BLEND, glow::DEPTH_TEST, glow::SCISSOR_TEST, glow::DITHER, glow::FRAMEBUFFER_SRGB, glow::CULL_FACE] {
                gl.disable(off);
            }
            gl.bind_vertex_array(Some(self.vao));
            gl.blend_equation(glow::FUNC_ADD);
            gl.blend_func_separate(glow::ONE, glow::ONE, glow::ONE, glow::ONE);
            self.room(gl, held, flock)?;
            self.corners.fill_with(gl, flock.lines.iter().map(|lines| &lines.rows[..]), flock.corners, self.table)?;
            self.spots.fill(gl, &flock.spots, self.table)?;
            self.numbers.fill(gl, &flock.numbers, self.table)?;
            for (unit, table) in [(1, &self.corners), (2, &self.numbers), (3, &self.spots)] {
                table.read(gl, unit);
            }

            // What the edges add to each pixel, that added up, and softened; and the same in
            // blocks, by how it goes in time. A step of the one and a step of the other by
            // turns: each waits for what the one before it made, and the card is at the
            // other meanwhile.
            let shaded = flock.shines.1 > 0;
            let pixels = Side { sheets: &self.cells, runs: &self.runs, size: flock.cells, added: flock.added, spreads: &flock.edge, stays: false };
            let blocks = Side { sheets: &self.low, runs: &self.low_runs, size: flock.low, added: flock.added_low, spreads: &flock.shade, stays: true };
            self.edges(gl, flock, None, &self.cells[0], flock.cells);
            if shaded {
                self.edges(gl, flock, Some(flock.groups), &self.low[0], flock.low);
            }
            let steps = if shaded { pixels.steps().max(blocks.steps()) } else { pixels.steps() };
            let (mut soft, mut shade) = (0, 0);
            for step in 0..steps {
                self.step(gl, &pixels, step, &mut soft);
                if shaded {
                    self.step(gl, &blocks, step, &mut shade);
                }
            }
            if shaded {
                self.pass(gl, &self.shone, flock.shone, &self.programs.shine, flock.shines, &[(4, self.low[SUMMED].texture), (5, self.low[shade].texture), (6, self.cells[soft].texture)]);
            }
            let texture = held.texture(gl, flock.picture)?;
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(self.out));
            gl.framebuffer_texture_2d(glow::FRAMEBUFFER, glow::COLOR_ATTACHMENT0, glow::TEXTURE_2D, Some(texture), 0);
            let rest = if shaded { self.shone.texture } else { self.cells[soft].texture };
            gl.enable(glow::BLEND);
            self.draw_boxes(gl, flock.picture, &self.programs.painted, flock.paints, &[(5, rest), (6, self.cells[soft].texture)]);
            gl.disable(glow::BLEND);
            gl.framebuffer_texture_2d(glow::FRAMEBUFFER, glow::COLOR_ATTACHMENT0, glow::TEXTURE_2D, None, 0);
            gl.bind_framebuffer(glow::FRAMEBUFFER, None);
            for unit in 4..7 {
                gl.active_texture(glow::TEXTURE0 + unit);
                gl.bind_texture(glow::TEXTURE_2D, None);
            }
            gl.active_texture(glow::TEXTURE0);
            held.made(into, texture);
        }
        Ok(())
    }

    unsafe fn room(&mut self, gl: &Gl, held: &mut Pictures, flock: &Flock) -> Result<(), String> {
        // (Grown by large steps: made anew it takes the card long.)
        let limit = self.limit;
        let up = |v: i32| ((v + 255) / 256 * 256).min(limit);
        let runs = |(w, h): (i32, i32)| ((w + RUN - 1) / RUN, h);
        let shaded = flock.shines.1 > 0;
        let of = |size: (i32, i32), wanted: bool| if wanted { size } else { (0, 0) };
        let again = !flock.shade.is_empty();
        let targets = self.cells.iter_mut().map(|t| (t, flock.cells)).chain(self.runs.iter_mut().map(|t| (t, runs(flock.cells))));
        let blocks = self.low.iter_mut().zip([shaded, shaded, shaded && again]).map(|(t, wanted)| (t, of(flock.low, wanted)));
        let blocks = blocks.chain(self.low_runs.iter_mut().map(|t| (t, of(runs(flock.low), shaded)))).chain([(&mut self.shone, of(flock.shone, shaded))]);
        for (target, (w, h)) in targets.chain(blocks) {
            if w > 0 && h > 0 {
                unsafe { target.room(gl, held, up(w), up(h))? };
            }
        }
        Ok(())
    }

    /// The edges of all of them drawn, what each adds added to what is there: as they are,
    /// or in blocks, in so many pictures of their ways.
    unsafe fn edges(&self, gl: &Gl, flock: &Flock, groups: Option<usize>, to: &Target, size: (i32, i32)) {
        unsafe {
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(to.fbo));
            clear(gl, size);
            gl.viewport(0, 0, size.0, size.1);
            gl.enable(glow::BLEND);
            for (programs, runs) in self.programs.edges.iter().zip(&flock.runs) {
                // (Those without a shade are drawn in no blocks.)
                let many = if groups.is_some() { runs[0].clone() } else { runs[0].start..runs[1].end };
                if many.is_empty() {
                    continue;
                }
                let program = &programs[usize::from(groups.is_some())];
                gl.use_program(Some(program.program));
                program.two(gl, "size", size);
                program.int(gl, "start", many.start as i32);
                for group in 0..groups.unwrap_or(1) {
                    if groups.is_some() {
                        program.int(gl, "group", group as i32);
                    }
                    gl.draw_arrays_instanced(glow::TRIANGLE_STRIP, 0, 4, many.len() as i32);
                }
            }
            gl.disable(glow::BLEND);
        }
    }

    /// The next step of one of the two: what is in its first sheet added up along each row,
    /// in three of them, and then spread along one line after another. `at`: the sheet it
    /// is in.
    unsafe fn step(&self, gl: &Gl, side: &Side, step: usize, at: &mut Which) {
        let Side { sheets, runs, size, added, .. } = *side;
        let by_runs = ((size.0 + RUN - 1) / RUN, size.1);
        unsafe {
            match step {
                0 => self.pass(gl, &runs[0], by_runs, &self.programs.of_a_run, added, &[(4, sheets[0].texture)]),
                1 => self.pass(gl, &runs[1], by_runs, &self.programs.before, added, &[(4, runs[0].texture)]),
                2 => {
                    self.pass(gl, &sheets[SUMMED], size, &self.programs.as_far, added, &[(4, sheets[0].texture), (5, runs[1].texture)]);
                    *at = SUMMED;
                }
                _ => {
                    let Some(&rows) = side.spreads.get(step - ADDING) else { return };
                    let to = (0..sheets.len()).find(|&k| k != *at && !(side.stays && k == SUMMED)).expect("one more sheet");
                    self.pass(gl, &sheets[to], size, &self.programs.spread, rows, &[(4, sheets[*at].texture)]);
                    *at = to;
                }
            }
        }
    }

    /// Boxes drawn on a sheet that is clear.
    unsafe fn pass(&self, gl: &Gl, to: &Target, size: (i32, i32), program: &Named, rows: Rows, pictures: &[(u32, glow::Texture)]) {
        unsafe {
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(to.fbo));
            self.draw_boxes(gl, size, program, rows, pictures);
        }
    }

    unsafe fn draw_boxes(&self, gl: &Gl, size: (i32, i32), program: &Named, (from, many): Rows, pictures: &[(u32, glow::Texture)]) {
        unsafe {
            clear(gl, size);
            gl.viewport(0, 0, size.0, size.1);
            gl.use_program(Some(program.program));
            program.two(gl, "size", size);
            program.int(gl, "start", from as i32);
            for &(unit, texture) in pictures {
                gl.active_texture(glow::TEXTURE0 + unit);
                gl.bind_texture(glow::TEXTURE_2D, Some(texture));
            }
            gl.draw_arrays_instanced(glow::TRIANGLE_STRIP, 0, 4, many as i32);
        }
    }

    /// What is held much of given back: any of its sheets that takes more bytes than `most`.
    pub(crate) unsafe fn trim(&mut self, gl: &Gl, held: &mut Pictures, most: usize) {
        for target in self.cells.iter_mut().chain(&mut self.runs).chain(&mut self.low).chain(&mut self.low_runs).chain([&mut self.shone]) {
            unsafe { target.trim(gl, held, most) };
        }
    }
}

/// So much of what is bound made clear: no more of it is used.
unsafe fn clear(gl: &Gl, size: (i32, i32)) {
    unsafe {
        gl.only(size.0, size.1);
        gl.enable(glow::SCISSOR_TEST);
        gl.scissor(0, 0, size.0, size.1);
        gl.clear_color(0.0, 0.0, 0.0, 0.0);
        gl.clear(glow::COLOR_BUFFER_BIT);
        gl.disable(glow::SCISSOR_TEST);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_go_by_rows_of_two_corners() {
        // One of five edges, one of one, and a corner that is no line.
        let corners: Vec<[f32; 2]> = (0..9).map(|k| [k as f32, (k * k) as f32]).collect();
        let lines = Lines::of(&corners, &[6, 8, 9]);
        assert_eq!((lines.edges(), lines.lines.len()), (6, 2));
        let of = |line: usize| -> Vec<f32> {
            let Line { first, rows, .. } = lines.lines[line];
            lines.rows[first as usize..=(first + rows) as usize].concat().iter().step_by(2).copied().collect()
        };
        assert_eq!(of(0), [0.0, 1.0, 2.0, 3.0, 4.0, 5.0, 5.0, 5.0]);
        assert_eq!(of(1), [6.0, 7.0, 7.0, 7.0]);
        assert_eq!(lines.lines[0].far, [[5.0, 25.0], [5.0, 25.0], [4.0, 16.0]]);
        // As far as it is seen it is drawn so many at once, or the long way.
        let kind = |by: f32, within: bool| {
            let moment = Moment { lines: Arc::new(Lines::of(&[], &[])), place: [0.0; 9], ways: [0.0; WAYS], stretch: [[by, 0.0], [0.0, by]], within };
            moment.kind(&lines.lines[0])
        };
        assert_eq!([kind(0.3, true), kind(0.45, true), kind(2.0, true), kind(9.0, true), kind(0.3, false)], [0, 1, 2, 3, 3]);
    }

    #[test]
    fn boxes_lie_side_by_side() {
        let boxes: Vec<(i32, i32)> = (0..60).map(|k| (20 + k * 7 % 90, 10 + k * 13 % 70)).collect();
        let (places, size) = put_together(&boxes, 4096);
        for (k, (a, p)) in boxes.iter().zip(&places).enumerate() {
            assert!(p.0 >= 0 && p.1 >= 0 && p.0 + a.0 <= size.0 && p.1 + a.1 <= size.1, "box {k} on its sheet");
            for (b, q) in boxes.iter().zip(&places).skip(k + 1) {
                assert!(p.0 + a.0 <= q.0 || q.0 + b.0 <= p.0 || p.1 + a.1 <= q.1 || q.1 + b.1 <= p.1, "{p:?} {a:?} over {q:?} {b:?}");
            }
        }
        // One that is very tall leaves no room beside it empty.
        let boxes: Vec<(i32, i32)> = [(432, 3558)].into_iter().chain((0..40).map(|k| (96 + k * 48 % 208, 300 + k * 217 % 900))).collect();
        let (_, size) = put_together(&boxes, 16384);
        let all: i32 = boxes.iter().map(|b| b.0 * b.1).sum();
        assert!(f64::from(all) > 0.75 * f64::from(size.0 * size.1), "{all} on {size:?}");
        assert_eq!(put_together(&[(9000, 4)], 4096).1, (9000, 4));
        assert_eq!(put_together(&[], 4096).1, (0, 0));
    }
}
