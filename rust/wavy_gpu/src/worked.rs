//! A frame's acts worked out into what the card is told of them: a few long
//! lists of numbers, the pictures it is made of, and what is drawn where, one
//! thing after another. Whoever asks for a frame does this, as many at a time as
//! there are asking, for the card's thread -- there is only one -- to have
//! nothing left but to hand it on.
//!
//! What costs the card most is not what is drawn but going from one picture to
//! draw into to another, and back. So all that has to be drawn by itself before
//! it can be laid on the frame -- the moments of a shutter, what a matte cuts
//! and what it cuts by, a layer that is blended -- is drawn first, side by side
//! on one large sheet, for as many layers as it holds; then all of them are laid
//! on the frame in turn. What lies clear of everything else in its moment is not
//! even that: the moments of it are added up where they are drawn, and what lies
//! over one another there needs a tile of the sheet no larger than the knot it
//! makes (`knots`). And what a blend mode comes to that the card can do by itself
//! as it draws goes straight onto the frame.

use std::borrow::Cow;
use std::collections::HashMap;
use std::ops::Range;
use std::sync::Arc;

use crate::lit;
use crate::plots::{Plots, FOURS};
use crate::stage::{united, Act, Blend, Paint, Ramp, Read, Stroked, Thing, What};
use crate::still::Still;
use crate::{Able, COUNTED};

/// What the shaders are to know of each thing, so many fours of numbers.
pub(crate) const ROWS: usize = 13;

/// A sheet's pixels across, and down for frames up to so many pixels large; for
/// larger ones twice as many.
const ACROSS: i32 = 4096;
const DOWN: i32 = 2048;
const LARGE: i64 = 1 << 20;
/// The same of what is added up, which takes twice the room.
const DOWN_ADDED: i32 = 1024;

/// The sheet, where a picture is asked for by its number.
pub(crate) const THE_SHEET: u32 = u32::MAX;

/// Instances drawn at once: pictures, all of them this one, or plots; and which
/// light falls on them (`lit::Lists::blocks`), one thing's own.
#[derive(Clone, Debug)]
pub(crate) struct Draw {
    pub(crate) picture: Option<u32>,
    pub(crate) lit: Option<u32>,
    pub(crate) spots: Range<usize>,
    /// Into how many cells the box of any of them is cut at the most, where only those
    /// are drawn that show anything (`cell_of`); and how many more they have by that than
    /// they need, all together.
    pub(crate) cells: u32,
    pub(crate) idle: u64,
}

/// What is drawn into besides the frame: the sheet; moments added up; the sum
/// of more moments than a sheet holds; and what a blend changes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Of {
    Sheet,
    Added,
    Total,
    Change,
}

/// Pictures side by side in one of those, each as large as the box they are put
/// onto: where the first of them is, how many to a row, and how many.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Tiles {
    pub(crate) of: Of,
    pub(crate) at: [i32; 2],
    pub(crate) across: i32,
    pub(crate) many: i32,
}

/// What cuts them: each its own of these, or all of them `much` of these
/// together.
#[derive(Clone, Copy, Debug)]
pub(crate) struct CutBy {
    pub(crate) tiles: Tiles,
    pub(crate) each: bool,
    pub(crate) much: f32,
    pub(crate) inverted: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Into {
    /// The frame, as the card blends by itself.
    Frame(Blend),
    /// The frame, added to it.
    Frames,
    /// What is added up, there.
    Added([i32; 2]),
    Total,
    /// What a blend changes of the frame.
    Change,
}

/// Tiles put onto box `onto` of the frame: `much` of all of them together.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Put {
    pub(crate) tiles: Tiles,
    pub(crate) cut: Option<CutBy>,
    pub(crate) much: f32,
    pub(crate) onto: [u32; 4],
    /// What blending changes of the frame rather than they themselves: each of
    /// them blended, or all of them together.
    pub(crate) blend: Option<(Blend, bool)>,
    pub(crate) into: Into,
}

/// What is done, in turn. Draws: those of `Worked::draws`.
#[derive(Clone, Debug)]
pub(crate) enum Op {
    /// As much of the sheet as is used made clear and drawn on.
    Sheet(Range<usize>, [i32; 2]),
    /// The same of what is added up.
    Added(Range<usize>, [i32; 2]),
    /// Drawn straight onto the frame, all within the box.
    Frame(Range<usize>, Blend, [u32; 4]),
    /// The box of the sum of many made clear.
    Total([u32; 4]),
    Put(Put),
}

#[derive(Default)]
pub(crate) struct Worked {
    pub(crate) ops: Vec<Op>,
    pub(crate) draws: Vec<Draw>,
    /// Which thing, and which plot of it.
    pub(crate) spots: Vec<[u32; 2]>,
    /// How many things there are.
    pub(crate) things: usize,
    pub(crate) rows: Vec<[f32; 4]>,
    /// The plots of its outlines, their lines, and its gradients.
    pub(crate) plots: Vec<[f32; 4]>,
    pub(crate) lines: Vec<[f32; 4]>,
    pub(crate) ramps: Vec<[f32; 4]>,
    /// The light on them.
    pub(crate) lights: lit::Lists,
    /// The pictures, and how many pixels each is laid for.
    pub(crate) pictures: Vec<(Arc<Still>, u64)>,
    /// How much of the sheet is used at the most, and of what is added up.
    pub(crate) sheet: [i32; 2],
    pub(crate) added: [i32; 2],
}

/// What is in the lists already: a picture, an outline, a gradient that many
/// things are made of is there once.
#[derive(Default)]
struct Known {
    pictures: HashMap<*const Still, u32>,
    /// Where its plots and its lines begin.
    plots: HashMap<*const Plots, (u32, u32)>,
    ramps: HashMap<*const Ramp, f32>,
    lights: lit::Known,
}

/// Draws gathered for one of the pictures drawn into, till they are all known.
#[derive(Default)]
struct Pile {
    draws: Vec<Draw>,
    spots: Vec<[u32; 2]>,
}

impl Pile {
    /// The next instances are of this kind, the box of each cut into so many cells: with
    /// the last ones, if those were and may be joined (they are of what begins with draw
    /// `from`). Each of a draw is gone over in as many cells as the one with the most has,
    /// so a large one is not joined with thousands of small ones.
    fn open(&mut self, picture: Option<u32>, lit: Option<u32>, cells: u32, from: usize) {
        /// So many cells gone over for nothing take a card as long as another draw.
        const IDLE: u64 = 2048;
        let spots = self.spots.len();
        if let Some(last) = self.draws.get_mut(from..).and_then(|draws| draws.last_mut()).filter(|d| d.picture == picture && d.lit == lit) {
            let most = last.cells.max(cells);
            let idle = last.idle + (spots - last.spots.start) as u64 * u64::from(most - last.cells) + u64::from(most - cells);
            if idle <= IDLE {
                (last.cells, last.idle) = (most, idle);
                return;
            }
        }
        self.draws.push(Draw { picture, lit, spots: spots..spots, cells, idle: 0 });
    }

    fn done(&mut self) {
        if let Some(last) = self.draws.last_mut() {
            last.spots.end = self.spots.len();
        }
    }
}

/// Room on a sheet, filled row by row.
#[derive(Clone, Copy)]
struct Room {
    size: [i32; 2],
    at: [i32; 2],
    row: i32,
    used: [i32; 2],
}

impl Room {
    fn new(size: [i32; 2]) -> Room {
        Room { size, at: [0; 2], row: 0, used: [0; 2] }
    }

    fn take(&mut self, w: i32, h: i32) -> Option<[i32; 2]> {
        let (mut at, mut row) = (self.at, self.row);
        if at[0] + w > self.size[0] {
            (at, row) = ([0, at[1] + row], 0);
        }
        if w > self.size[0] || at[1] + h > self.size[1] {
            return None;
        }
        self.used = [self.used[0].max(at[0] + w), self.used[1].max(at[1] + h)];
        (self.at, self.row) = ([at[0] + w, at[1]], row.max(h));
        Some(at)
    }

    /// So many tiles together: where the first one is, and how many to a row.
    fn tiles(&mut self, of: Of, many: usize, [w, h]: [i32; 2]) -> Option<Tiles> {
        let across = (self.size[0] / w.max(1)).min(many as i32).max(1);
        let down = (many as i32 + across - 1) / across;
        let at = self.take(across * w, down * h)?;
        Some(Tiles { of, at, across, many: many as i32 })
    }
}

impl Tiles {
    /// What moves a box of the frame that begins at `from` onto tile `k`.
    fn shift(&self, k: usize, from: [u32; 4]) -> [i32; 2] {
        let (w, h) = ((from[2] - from[0]) as i32, (from[3] - from[1]) as i32);
        let k = k as i32;
        [self.at[0] + k % self.across * w - from[0] as i32, self.at[1] + k / self.across * h - from[1] as i32]
    }
}

type Moment<'a> = &'a [Thing];

/// Where moments lie: their tiles, and where on the sheet each knot does that
/// needs a tile there.
struct At {
    tiles: Tiles,
    knots: Vec<[i32; 2]>,
}

/// Things of one moment that lie over one another, in turn: all of them reach
/// one that reaches another. And the box they lie in.
struct Knot<'a> {
    /// The place of the first of them in the moment.
    first: usize,
    things: Vec<Cow<'a, Thing>>,
    covers: [u32; 4],
}

impl Knot<'_> {
    fn size(&self) -> [i32; 2] {
        let b = self.covers;
        [(b[2] - b[0]) as i32, (b[3] - b[1]) as i32]
    }
}

fn apart(a: [u32; 4], b: [u32; 4]) -> bool {
    a[2] <= b[0] || b[2] <= a[0] || a[3] <= b[1] || b[3] <= a[1]
}

/// What moments hold within a box, taken apart: laid over something it does not
/// touch a thing is added to it, so that the sum of the moments is that of their
/// knots, wherever each of them lies. Those that are alike in moment after moment
/// one after another.
fn knots<'a>(moments: &[Moment<'a>], onto: [u32; 4]) -> Vec<Knot<'a>> {
    let mut all: Vec<Knot> = Vec::new();
    for moment in moments {
        let from = all.len();
        for (place, thing) in moment.iter().enumerate().filter(|(_, t)| shown(t)) {
            // (What cuts others may reach further than they do.)
            let thing = if united(thing.covers, onto) == onto { Cow::Borrowed(thing) } else { thing.within(onto).map_or(Cow::Borrowed(thing), Cow::Owned) };
            if united(thing.covers, onto) != onto {
                continue;
            }
            let covers = thing.covers;
            let mut one = Knot { first: place, things: vec![thing], covers };
            // Every knot it touches is one with it: laid over all of them.
            let mut k = from;
            while k < all.len() {
                if apart(all[k].covers, covers) || all[k].things.iter().all(|t| apart(t.covers, covers)) {
                    k += 1;
                    continue;
                }
                let mut under = all.swap_remove(k);
                under.things.append(&mut one.things);
                one = Knot { first: under.first.min(one.first), covers: united(under.covers, one.covers), things: under.things };
            }
            all.push(one);
        }
    }
    all.sort_by_key(|knot| (knot.first, knot.things.len()));
    all
}

/// How moments come to one picture.
enum Way<'a> {
    /// Side by side on the sheet, each as large as the box they are laid on.
    Tiles,
    /// Added up, whatever is not alone put together on the sheet first.
    Sum(Vec<Knot<'a>>),
}

impl<'a> Way<'a> {
    /// The one that has the card go through less; side by side where it adds nothing up
    /// in whole floats as it draws (`sums`): then their sum is made as they are laid.
    fn of(moments: &[Moment<'a>], onto: [u32; 4], sums: bool) -> Way<'a> {
        if !sums {
            return Way::Tiles;
        }
        let area = |[w, h]: [i32; 2]| i64::from(w) * i64::from(h);
        let whole = area([(onto[2] - onto[0]) as i32, (onto[3] - onto[1]) as i32]);
        let knots = knots(moments, onto);
        let tied: i64 = knots.iter().filter(|k| k.things.len() > 1).map(|k| area(k.size())).sum();
        if tied == 0 || tied + whole * 2 < whole * moments.len() as i64 {
            return Way::Sum(knots);
        }
        Way::Tiles
    }

    fn sums(&self) -> bool {
        matches!(self, Way::Sum(_))
    }
}

/// The frame as it is being worked out.
struct Plan {
    work: Worked,
    known: Known,
    able: Able,
    frame: [u32; 2],
    /// What is still to be drawn before what is laid, and what is laid after.
    sheet: Pile,
    added: Pile,
    /// What of the sheet is added up, after those.
    knots: Pile,
    laid: Pile,
    after: Vec<Op>,
    on_sheet: Room,
    on_added: Room,
}

fn shown(thing: &&Thing) -> bool {
    thing.covers[2] > thing.covers[0] && thing.covers[3] > thing.covers[1]
}

fn box_of(things: &[Thing]) -> Option<[u32; 4]> {
    things.iter().filter(shown).map(|t| t.covers).reduce(united)
}

impl Worked {
    /// The acts done in turn on a clear frame `width` x `height`, by a card that is
    /// `able` to do so much.
    pub(crate) fn of(acts: &[Act], width: u32, height: u32, able: Able) -> Worked {
        let many: usize = acts.iter().flat_map(Act::all).map(Vec::len).sum();
        let large = i64::from(width) * i64::from(height) > LARGE;
        let across = ACROSS.max(width as i32);
        // (Room for a moment and what cuts it, both as large as the frame.)
        let least = if across / 2 >= width as i32 { height } else { height * 2 };
        let down = (if large { DOWN * 2 } else { DOWN }).max(least as i32);
        let mut plan = Plan {
            work: Worked { rows: Vec::with_capacity(many * ROWS), ..Default::default() },
            known: Known::default(),
            able,
            frame: [width, height],
            sheet: Pile::default(),
            added: Pile::default(),
            knots: Pile::default(),
            laid: Pile::default(),
            after: Vec::new(),
            on_sheet: Room::new([across, down]),
            on_added: Room::new([across, DOWN_ADDED.max(height as i32)]),
        };
        acts.iter().for_each(|act| plan.act(act));
        plan.flush();
        plan.work
    }

    /// Whether all the shaders are to read of it goes in the card's tables, and the
    /// numbers of the light on a thing where those are read.
    pub(crate) fn fits(&self, Able { table, light, .. }: Able) -> bool {
        // (A shape's lines, a lamp's maps: where they begin is told as a float.)
        let told = table.min(COUNTED);
        let lights = &self.lights;
        [self.rows.len(), self.spots.len(), self.plots.len(), self.ramps.len()].iter().all(|many| *many <= table)
            && [self.lines.len(), lights.around.len(), lights.solid.len()].iter().all(|many| *many <= told)
            && lights.flat.len() <= lit::most_bytes(table)
            && lights.blocks.iter().all(|block| block.rows <= light)
    }
}

impl Plan {
    fn act(&mut self, act: &Act) {
        let part = 1.0 / act.samples.max(1) as f32;
        let each = act.cut.as_ref().is_some_and(|cut| cut.samples == 0);
        // Those that lay anything, and what cuts each where each is cut by its
        // own.
        let moments: Vec<(Moment, Moment)> = act
            .moments
            .iter()
            .enumerate()
            .filter(|(_, m)| box_of(m).is_some())
            .map(|(k, m)| (m.as_slice(), act.cut.as_ref().filter(|_| each).and_then(|cut| cut.by.get(k)).map_or(&[][..], Vec::as_slice)))
            .collect();
        // (What nothing is drawn on keeps nothing there.)
        let whole = [0, 0, self.frame[0], self.frame[1]];
        let reach = moments.iter().filter_map(|(m, _)| box_of(m)).reduce(united);
        let Some(onto) = (if act.blend == Blend::KeepIn { Some(whole) } else { reach }) else { return };
        let once = act.samples <= 1 && moments.len() <= 1;
        if once && act.cut.is_none() && act.blend != Blend::KeepIn && (act.blend == Blend::Over || act.blend.by_itself(self.able.two) && moments[0].0.iter().filter(shown).count() == 1) {
            return self.straight(moments[0].0, act.blend, onto);
        }
        let size = [(onto[2] - onto[0]) as i32, (onto[3] - onto[1]) as i32];
        // Whether each is blended by itself, or their mean is.
        let apart = !act.blend.of_the_mean() && !(once && act.blend == Blend::Plus);
        let own: Vec<Moment> = moments.iter().map(|m| m.0).collect();
        let way = if apart || each { Way::Tiles } else { Way::of(&own, onto, self.able.sums) };
        let by = act.cut.as_ref().filter(|_| !each).map(|cut| {
            let by: Vec<Moment> = cut.by.iter().map(Vec::as_slice).filter(|m| box_of(m).is_some()).collect();
            let way = Way::of(&by, onto, self.able.sums);
            (by, way, 1.0 / cut.samples as f32)
        });
        let inverted = act.cut.as_ref().is_some_and(|cut| cut.inverted);
        // Room for all of them, on what is there already or, once that has been
        // laid, on a clear one.
        let mut had = self.room(&own, &way, each, by.as_ref().map(|(by, way, _)| (&by[..], way)), size);
        if had.is_none() {
            self.flush();
            had = self.room(&own, &way, each, by.as_ref().map(|(by, way, _)| (&by[..], way)), size);
        }
        let put = Put { tiles: Tiles { of: Of::Total, at: [onto[0] as i32, onto[1] as i32], across: 1, many: 1 }, cut: None, much: 1.0, onto, blend: None, into: Into::Total };
        let Some((at, cutting)) = had else {
            return self.sheet_by_sheet(&moments, each, by, inverted, part, act.blend, apart, put);
        };
        self.moments(&own, &way, &at, onto, part);
        let mut cut = None;
        if let Some(at) = cutting {
            let mut much = 1.0;
            match &by {
                Some((by, way, share)) => {
                    self.moments(by, way, &at, onto, *share);
                    much = if way.sums() { 1.0 } else { *share };
                }
                None => self.moments(&moments.iter().map(|m| m.1).collect::<Vec<_>>(), &Way::Tiles, &at, onto, 1.0),
            }
            cut = Some(CutBy { tiles: at.tiles, each, much, inverted });
        }
        self.lay(Put { tiles: at.tiles, cut, much: if way.sums() { 1.0 } else { part }, ..put }, act.blend, apart);
    }

    /// Things laid straight onto the frame, one over the other.
    fn straight(&mut self, things: Moment, blend: Blend, onto: [u32; 4]) {
        let joined = matches!(self.after.last(), Some(Op::Frame(_, last, _)) if *last == blend);
        let from = match self.after.last() {
            Some(Op::Frame(draws, ..)) if joined => draws.start,
            _ => self.laid.draws.len(),
        };
        for thing in things.iter().filter(shown) {
            self.thing(thing, 1.0, [0, 0], None, from);
        }
        let to = self.laid.draws.len();
        match self.after.last_mut() {
            Some(Op::Frame(draws, _, all)) if joined => (draws.end, *all) = (to, united(*all, onto)),
            _ => self.after.push(Op::Frame(from..to, blend, onto)),
        }
    }

    /// Where the moments go, and what cuts them -- each of them its own, or all
    /// of them these --. None where there is no room left for them.
    #[allow(clippy::type_complexity)]
    fn room(&mut self, own: &[Moment], way: &Way, each: bool, by: Option<(&[Moment], &Way)>, size: [i32; 2]) -> Option<(At, Option<At>)> {
        let before = (self.on_sheet, self.on_added);
        let mut take = || {
            let at = self.one_room(own.len(), way, size)?;
            let cutting = match by {
                Some((by, way)) => Some(self.one_room(by.len(), way, size)?),
                None if each => Some(self.one_room(own.len(), &Way::Tiles, size)?),
                None => None,
            };
            Some((at, cutting))
        };
        let had = take();
        if had.is_none() {
            (self.on_sheet, self.on_added) = before;
        }
        had
    }

    fn one_room(&mut self, many: usize, way: &Way, size: [i32; 2]) -> Option<At> {
        let Way::Sum(knots) = way else {
            return Some(At { tiles: self.on_sheet.tiles(Of::Sheet, many.max(1), size)?, knots: Vec::new() });
        };
        let tiles = self.on_added.tiles(Of::Added, 1, size)?;
        // (The highest first: they lie closest then.)
        let mut order: Vec<usize> = (0..knots.len()).filter(|k| knots[*k].things.len() > 1).collect();
        order.sort_by_key(|k| std::cmp::Reverse(knots[*k].size()[1]));
        let mut at = vec![[0; 2]; if order.is_empty() { 0 } else { knots.len() }];
        for k in order {
            let [w, h] = knots[k].size();
            at[k] = self.on_sheet.take(w, h)?;
        }
        Some(At { tiles, knots: at })
    }

    /// Moments drawn where they have room: each onto its tile -- the first thing
    /// of all of them, then the second: as many alike as there are in a row --,
    /// or added up, `share` of each.
    fn moments(&mut self, moments: &[Moment], way: &Way, at: &At, onto: [u32; 4], share: f32) {
        let Way::Sum(knots) = way else {
            let deepest = moments.iter().map(|m| m.len()).max().unwrap_or(0);
            for place in 0..deepest {
                for (k, moment) in moments.iter().enumerate() {
                    let Some(thing) = moment.get(place).filter(shown) else { continue };
                    // (What cuts them may reach further than they do: over the
                    // tile beside its own.)
                    let part = if united(thing.covers, onto) == onto { None } else { Some(thing.within(onto)) };
                    let Some(thing) = part.as_ref().map_or(Some(thing), Option::as_ref) else { continue };
                    self.thing(thing, 1.0, at.tiles.shift(k, onto), Some(Of::Sheet), 0);
                }
            }
            return;
        };
        let sum = at.tiles.shift(0, onto);
        for knot in knots.iter().filter(|k| k.things.len() == 1) {
            self.thing(&knot.things[0], share, sum, Some(Of::Added), 0);
        }
        let tied = || knots.iter().zip(&at.knots).filter(|(k, _)| k.things.len() > 1);
        let deepest = tied().map(|(k, _)| k.things.len()).max().unwrap_or(0);
        for place in 0..deepest {
            for (knot, at) in tied() {
                let Some(thing) = knot.things.get(place) else { continue };
                self.thing(thing, 1.0, [at[0] - knot.covers[0] as i32, at[1] - knot.covers[1] as i32], Some(Of::Sheet), 0);
            }
        }
        for (knot, at) in tied() {
            self.knot(knot.covers, *at, share, sum);
        }
    }

    /// `share` of a knot that lies on the sheet at `at` added to the others.
    fn knot(&mut self, covers: [u32; 4], at: [i32; 2], share: f32, shift: [i32; 2]) {
        let work = &mut self.work;
        let which = work.things as u32;
        work.things += 1;
        let [x0, y0, x1, y1] = covers.map(|v| v as i32);
        let size = self.on_sheet.size.map(|v| v as f32);
        work.rows.push([x0 + shift[0], y0 + shift[1], x1 + shift[0], y1 + shift[1]].map(|v| v as f32));
        work.rows.push([share, 0.0, 0.0, 0.0]);
        work.rows.push([1.0, 0.0, at[0] as f32, size[0]]);
        work.rows.push([0.0, 1.0, at[1] as f32, size[1]]);
        work.rows.push([0.0, 0.0, 1.0, 0.0]);
        work.rows.extend([[0.0; 4]; ROWS - 5]);
        self.knots.open(Some(THE_SHEET), None, 1, 0);
        self.knots.spots.push([which, 0]);
        self.knots.done();
    }

    /// Tiles laid on the frame as they are to be blended with it.
    fn lay(&mut self, put: Put, blend: Blend, apart: bool) {
        if !apart && blend.by_itself(self.able.two) {
            self.after.push(Op::Put(Put { into: Into::Frame(blend), ..put }));
            return;
        }
        self.after.push(Op::Put(Put { blend: Some((blend, apart)), into: Into::Change, ..put }));
        self.after.push(Op::Put(Put { into: Into::Frames, ..of_change(put.onto) }));
    }

    /// More moments than a sheet holds: one sheet full after another, added up.
    #[allow(clippy::too_many_arguments)]
    fn sheet_by_sheet(&mut self, moments: &[(Moment, Moment)], each: bool, by: Option<(Vec<Moment>, Way, f32)>, inverted: bool, part: f32, blend: Blend, apart: bool, put: Put) {
        let onto = put.onto;
        let size = [(onto[2] - onto[0]) as i32, (onto[3] - onto[1]) as i32];
        let holds = |kinds: i32| {
            let (across, down) = (self.on_sheet.size[0] / size[0], self.on_sheet.size[1] / size[1]);
            (if down >= kinds { across * (down / kinds) } else { across / kinds * down }).max(1) as usize
        };
        let (many, many_cut) = (holds(if each { 2 } else { 1 }), holds(1));
        let mut cut = None;
        if let Some((by, way, share)) = by {
            // What cuts them all, added up first.
            let had = if way.sums() { self.room(&by, &way, false, None, size) } else { None };
            let tiles = match had {
                Some((at, _)) => {
                    self.moments(&by, &way, &at, onto, share);
                    self.flush();
                    at.tiles
                }
                None => {
                    let tiles = self.on_added.tiles(Of::Added, 1, size).expect("room for a frame");
                    self.flush();
                    for some in by.chunks(many_cut) {
                        let at = self.one_room(some.len(), &Way::Tiles, size).expect("room for as many");
                        self.moments(some, &Way::Tiles, &at, onto, 1.0);
                        self.after.push(Op::Put(Put { tiles: at.tiles, much: share, into: Into::Added(tiles.at), ..put }));
                        self.flush();
                    }
                    tiles
                }
            };
            cut = Some(CutBy { tiles, each: false, much: 1.0, inverted });
        }
        self.work.ops.push(Op::Total(onto));
        for some in moments.chunks(many) {
            let own: Vec<Moment> = some.iter().map(|m| m.0).collect();
            let (at, own_cut) = self.room(&own, &Way::Tiles, each, None, size).expect("room for as many");
            self.moments(&own, &Way::Tiles, &at, onto, 1.0);
            if let Some(by) = own_cut {
                self.moments(&some.iter().map(|m| m.1).collect::<Vec<_>>(), &Way::Tiles, &by, onto, 1.0);
                cut = Some(CutBy { tiles: by.tiles, each: true, much: 1.0, inverted });
            }
            let blend = apart.then_some((blend, true));
            self.after.push(Op::Put(Put { tiles: at.tiles, cut, much: part, blend, into: Into::Total, ..put }));
            self.flush();
        }
        if apart {
            self.after.push(Op::Put(Put { into: Into::Frames, ..put }));
        } else {
            self.lay(put, blend, false);
        }
    }

    /// What was gathered put in order: the sheet drawn, what is added up, and
    /// then all that is laid on the frame.
    fn flush(&mut self) {
        let (more, from) = (std::mem::take(&mut self.knots), self.added.spots.len());
        self.added.spots.extend(more.spots);
        self.added.draws.extend(more.draws.into_iter().map(|d| Draw { spots: d.spots.start + from..d.spots.end + from, ..d }));
        let work = &mut self.work;
        let mut put_down = |pile: &mut Pile| {
            let (spots, draws) = (work.spots.len(), work.draws.len());
            work.spots.append(&mut pile.spots);
            work.draws.extend(pile.draws.drain(..).map(|d| Draw { spots: d.spots.start + spots..d.spots.end + spots, ..d }));
            draws..work.draws.len()
        };
        let (sheet, added, laid) = (put_down(&mut self.sheet), put_down(&mut self.added), put_down(&mut self.laid));
        // (Made clear also where nothing is drawn on them.)
        if self.on_sheet.used != [0; 2] {
            work.ops.push(Op::Sheet(sheet, self.on_sheet.used));
        }
        if self.on_added.used != [0; 2] {
            work.ops.push(Op::Added(added, self.on_added.used));
        }
        work.ops.extend(self.after.drain(..).map(|op| match op {
            Op::Frame(draws, blend, onto) => Op::Frame(draws.start + laid.start..draws.end + laid.start, blend, onto),
            op => op,
        }));
        for (most, room) in [(&mut work.sheet, &mut self.on_sheet), (&mut work.added, &mut self.on_added)] {
            *most = [most[0].max(room.used[0]), most[1].max(room.used[1])];
            *room = Room::new(room.size);
        }
    }

    /// A thing told of and drawn: on the sheet, where things are added up, or
    /// (None) straight onto the frame, joined to none before draw `from`.
    fn thing(&mut self, thing: &Thing, share: f32, shift: [i32; 2], onto: Option<Of>, from: usize) {
        let work = &mut self.work;
        let which = work.things as u32;
        work.things += 1;
        let opacity = thing.opacity * share;
        let fogged = if thing.fog.is_some() { 1.0 } else { 0.0 };
        let [x0, y0, x1, y1] = thing.covers.map(|v| v as i32);
        work.rows.push([x0 + shift[0], y0 + shift[1], x1 + shift[0], y1 + shift[1]].map(|v| v as f32));
        let lit = thing.lit.as_ref().map(|lit| work.lights.thing(lit, &mut self.known.lights));
        // (A shape's gradients lie in one space, its own.)
        let mut space = [0.0; 9];
        let mut placed = [[0.0; 4]; 3];
        let pile = match onto {
            Some(Of::Sheet) => &mut self.sheet,
            Some(_) => &mut self.added,
            None => &mut self.laid,
        };
        match &thing.what {
            What::Picture { picture, back, read } => {
                let at = *self.known.pictures.entry(Arc::as_ptr(picture)).or_insert_with(|| {
                    work.pictures.push((picture.clone(), 0));
                    work.pictures.len() as u32 - 1
                });
                let size = [(x1 - x0) as u32, (y1 - y0) as u32];
                work.pictures[at as usize].1 += u64::from(size[0]) * u64::from(size[1]);
                let (cell, cells) = cell_of(size);
                let kind = match read {
                    Read::Nearest => 0.0,
                    Read::Held => 1.0,
                    Read::Faded => 2.0,
                };
                work.rows.push([opacity, kind, cell as f32, fogged]);
                work.rows.push([back[0], back[1], back[2], picture.width() as f32]);
                work.rows.push([back[3], back[4], back[5], picture.height() as f32]);
                work.rows.push([back[6], back[7], back[8], 0.0]);
                pile.open(Some(at), lit, cells, from);
                pile.spots.push([which, 0]);
            }
            What::Shape { plots, place, fill, stroke, stroked } => {
                let (first, lines) = *self.known.plots.entry(Arc::as_ptr(plots)).or_insert_with(|| {
                    let at = ((work.plots.len() / FOURS) as u32, work.lines.len() as u32);
                    work.plots.extend_from_slice(&plots.cells);
                    work.lines.extend_from_slice(&plots.lines);
                    at
                });
                let laid = match stroked {
                    Stroked::Over => 0.0,
                    Stroked::Under => 1.0,
                    Stroked::Inside => 2.0,
                    Stroked::Outside => 3.0,
                };
                work.rows.push([opacity, 3.0, laid, fogged]);
                let both = [fill, stroke];
                let [one, two] = both.map(|paint| ramp_of(paint, &mut work.ramps, &mut self.known.ramps));
                let turned = if turned_over(place) { -1.0 } else { 1.0 };
                if let Some(own) = both.iter().find_map(|paint| if let Paint::Ramp { back, .. } = paint { Some(back) } else { None }) {
                    space = *own;
                }
                work.rows.push([one, two, turned, space[8]]);
                work.rows.extend(both.map(|paint| if let Paint::Colour(colour) = paint { *colour } else { [0.0; 4] }));
                for (row, own) in placed.iter_mut().zip(place.chunks_exact(3)) {
                    row[..3].copy_from_slice(own);
                }
                (placed[0][3], placed[1][3], placed[2][3]) = (plots.side[0], plots.side[1], lines as f32);
                pile.open(None, lit, 1, from);
                spots_of(plots, place, [(x1 - x0) as f32, (y1 - y0) as f32], which, first, &mut pile.spots);
            }
        }
        pile.done();
        match &thing.fog {
            Some(fog) => {
                work.rows.push([fog.ahead[0], fog.ahead[1], fog.ahead[2], fog.start]);
                work.rows.push([fog.under[0], fog.under[1], fog.under[2], fog.end]);
                work.rows.push([fog.colour[0], fog.colour[1], fog.colour[2], fog.amount]);
            }
            None => work.rows.extend([[0.0; 4]; 3]),
        }
        work.rows.push([space[0], space[1], space[2], space[6]]);
        work.rows.push([space[3], space[4], space[5], space[7]]);
        work.rows.extend(placed);
    }
}

/// The side of the cells a box so large is cut into where a picture shows little in it, and
/// how many of them there are: small enough to go along a thin line, and few enough to cost
/// next to nothing. (A small box is one: there is little in it to be spared.)
fn cell_of([w, h]: [u32; 2]) -> (u32, u32) {
    const LEAST: u32 = 16;
    const MANY: u32 = 2304;
    const SMALL: u32 = 64;
    if w.max(h) <= SMALL {
        return (SMALL, 1);
    }
    let many = |side: u32| w.div_ceil(side) * h.div_ceil(side);
    let mut side = LEAST;
    while many(side) > MANY {
        side *= 2;
    }
    (side, many(side))
}

/// The box of what a blend changes, as it is put onto the frame.
fn of_change(onto: [u32; 4]) -> Put {
    let tiles = Tiles { of: Of::Change, at: [onto[0] as i32, onto[1] as i32], across: 1, many: 1 };
    Put { tiles, cut: None, much: 1.0, onto, blend: None, into: Into::Frames }
}

/// Whether what `place` puts somewhere comes out turned over.
fn turned_over(m: &[f32; 9]) -> bool {
    let [a, b, c, d, e, f, g, h, i] = m.map(f64::from);
    a * (e * i - f * h) - b * (d * i - f * g) + c * (d * h - e * g) < 0.0
}

/// Where a gradient's stops begin among all of them; none (-1) for a colour.
fn ramp_of(paint: &Paint, ramps: &mut Vec<[f32; 4]>, known: &mut HashMap<*const Ramp, f32>) -> f32 {
    let Paint::Ramp { ramp, .. } = paint else { return -1.0 };
    *known.entry(Arc::as_ptr(ramp)).or_insert_with(|| {
        let at = ramps.len() as f32;
        ramps.push([if ramp.round { 1.0 } else { 0.0 }, ramp.stops.len() as f32, ramp.from[0], ramp.from[1]]);
        ramps.push([ramp.to[0] - ramp.from[0], ramp.to[1] - ramp.from[1], ramp.reach, 0.0]);
        for (at, colour) in &ramp.stops {
            ramps.push([*at, 0.0, 0.0, 0.0]);
            ramps.push(*colour);
        }
        at
    })
}

/// The plots of a thing that show in the box it is drawn in, `size` large and
/// what `place` counts from.
fn spots_of(plots: &Plots, place: &[f32; 9], size: [f32; 2], thing: u32, first: u32, out: &mut Vec<[u32; 2]>) {
    let [a, b, c, d, e, f, g, h, i] = *place;
    let [sx, sy] = plots.side;
    let many = plots.cells.len() / FOURS;
    // All of them, where all of it lies within the box.
    let [x0, y0, x1, y1] = plots.bounds();
    let inside = [(x0, y0), (x1, y0), (x0, y1), (x1, y1)].iter().all(|(x, y)| {
        let w = g * x + h * y + i;
        let (u, v) = ((a * x + b * y + c) / w, (d * x + e * y + f) / w);
        w > 0.0 && u >= 0.0 && v >= 0.0 && u <= size[0] && v <= size[1]
    });
    if inside {
        out.extend((0..many as u32).map(|k| [thing, first + k]));
        return;
    }
    out.reserve(many);
    let (hx, hy) = (sx * 0.5, sy * 0.5);
    let sway = g.abs() * hx + h.abs() * hy;
    for (k, cell) in plots.cells.chunks_exact(FOURS).enumerate() {
        let (x, y) = ((cell[0][0] + 0.5) * sx, (cell[0][1] + 0.5) * sy);
        let w = g * x + h * y + i;
        // (How far a corner of it can be from its middle.)
        let (u, v, near) = ((a * x + b * y + c) / w, (d * x + e * y + f) / w, w - sway);
        let (ru, rv) = (((a - u * g).abs() * hx + (b - u * h).abs() * hy) / near, ((d - v * g).abs() * hx + (e - v * h).abs() * hy) / near);
        if !(near > 0.0) || (u + ru >= -0.01 && v + rv >= -0.01 && u - ru <= size[0] + 0.01 && v - rv <= size[1] + 0.01) {
            out.push([thing, first + k as u32]);
        }
    }
}
