//! What an effect draws, told as outlines and not as pixels (`Effect::draws`), drawn
//! where its layer lies in the frame at every moment the shutter is open at once.
//!
//! Drawn as any other effect is, a bird that flies past the camera is a picture at each
//! of those moments: made, softened, painted, and read through the camera onto the frame,
//! sixteen or thirty times. Here its outlines are carried to the frame at each of them,
//! which is little to work out, and only what they cover is told apart by moment: eight
//! of them lie side by side in one number the processor adds in one go. What is linear in
//! that is done once with the mean of them all: the soft edge, the colours, the picture.
//! It is made in the frame's own pixels, so nothing is read between two of a picture's:
//! it is as sharp as it was told, however it lies.
//!
//! The faint shade round a drawing shows where the drawing does not cover, so its mean is
//! that of a product, moment by moment: of what is covered, and of that blurred. A mean of
//! products over so many moments is also the sum of the products of how both go in time
//! -- level, rising, bent, and so on (`Goes`) --, and what is blurred as wide as that goes
//! smoothly: a few of those are all there is of it, however many moments there are. And
//! the shade itself is smooth, so all of this is worked out in blocks of pixels.

use std::f32::consts::FRAC_1_SQRT_2;
use std::collections::HashMap;
use std::sync::{Arc, OnceLock};

use tiny_skia::Pixmap;
use wavy_gpu::sketches::{self, Drawing, Even, Level, Lines, Piece, Spread, ROWS as TAPS};
use wavy_lanes::*;

use crate::around;
use crate::repeat::{Plane, Seen};

/// So many moments go together.
const LANES: usize = 8;
/// And so many rows of the frame, which what is worked on is no larger for than the
/// processor keeps close.
const ROWS: usize = 8;
/// What is left of edges that cancel out is not to show.
const NOTHING: f32 = 0.0008;
/// The levels of softness lie so far apart in nearness at the most, and are read between:
/// what lies in depth is softer where it is nearer.
const APART: f64 = 1.6;
/// How soft a pixel is by itself: what is less soft by far is not seen to be.
const OWN: f64 = 0.6;
/// How large one of the layer's units may be seen before what lies there is cut off: it
/// is about to pass the camera.
const LARGEST: f64 = 4096.0;
/// The softest anything is worked out, as a part of the frame's diagonal: what flies through
/// the camera would be softer yet, and all that lies far round the frame be read for it.
const SOFTEST: f64 = 0.15;

type Point = (f64, f64);

/// What it is painted with, in the layer's own units.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Paint {
    /// From one of these to the other it goes from one colour to the other, and from one
    /// softness.
    pub(crate) near: Point,
    pub(crate) far: Point,
    pub(crate) colours: [[f32; 4]; 2],
    /// How soft its edges are at both, as a Gaussian's sigma.
    pub(crate) softness: [f64; 2],
    /// The faint shade round it: how strong, how soft.
    pub(crate) halo: (f64, f64),
}

impl Paint {
    /// As soft as its edges are anywhere.
    fn softest(&self) -> f64 {
        self.softness[0].max(self.softness[1])
    }

    /// Whether they are softer at one of the two places than at the other.
    fn softens(&self) -> bool {
        self.softness[0] != self.softness[1] && self.way().1 >= 1e-12
    }

    /// The way from the one place to the other, and how long that is, squared.
    fn way(&self) -> (Point, f64) {
        let way = (self.far.0 - self.near.0, self.far.1 - self.near.1);
        (way, way.0 * way.0 + way.1 * way.1)
    }
}

/// What an effect draws at one moment, in the layer's own units.
pub(crate) struct Sketch {
    /// The lines round what it covers, their corners one after another, counted from
    /// `about`: they close with each other, all going the same way round it.
    corners: Vec<[f32; 2]>,
    /// Where in `corners` each of them ends; those from the `cuts`th on go round what is cut
    /// out of the others.
    ends: Vec<u32>,
    cuts: usize,
    about: Point,
    /// No place lies within two of them: what they cover adds up to one.
    once: bool,
    /// The box of them all but those, counted from there.
    bounds: [f64; 4],
    /// How far each of its outlines reached as it was told, whichever of the lines there are
    /// it is in now.
    reach: Vec<Reach>,
    /// The lines as the card reads them, once it is asked for.
    lines: OnceLock<Arc<Lines>>,
    pub(crate) paint: Paint,
}

/// How far an outline reaches to the right, down, and to both sides between, and how far
/// the other way, all counted from the same place.
type Reach = [f32; 8];

/// Its outlines as they are told.
#[derive(Default)]
pub(crate) struct Told {
    /// Those that are drawn, and those that are cut out: their corners, where each ends.
    each: [(Vec<[f32; 2]>, Vec<u32>); 2],
    about: Point,
    by: f64,
    bounds: Option<[f64; 4]>,
    reach: Vec<Reach>,
}

impl Told {
    /// Told on a raster `scale` pixels of which are one of the layer's units; counted from
    /// the place `about` on it.
    pub(crate) fn new(about: Point, scale: f64) -> Told {
        Told { about, by: 1.0 / scale, ..Told::default() }
    }

    pub(crate) fn take(&mut self, corners: &[[f64; 2]], cuts: bool) {
        let next = |i: usize| corners[(i + 1) % corners.len()];
        let (x, y) = self.about;
        let area: f64 = corners.iter().enumerate().map(|(i, p)| (p[0] - x) * (next(i)[1] - y) - (next(i)[0] - x) * (p[1] - y)).sum();
        if corners.len() < 3 || !area.is_finite() || area == 0.0 {
            return;
        }
        let place = |p: &[f64; 2]| [((p[0] - x) * self.by) as f32, ((p[1] - y) * self.by) as f32];
        let (into, ends) = &mut self.each[usize::from(cuts)];
        let from = into.len();
        if area > 0.0 {
            into.extend(corners.iter().map(place));
        } else {
            into.extend(corners.iter().rev().map(place));
        }
        self.reach.push(into[from..].iter().fold([f32::NEG_INFINITY; 8], |far, &[x, y]| {
            let (down, up) = ((x + y) * FRAC_1_SQRT_2, (x - y) * FRAC_1_SQRT_2);
            let ways = [x, y, down, up, -x, -y, -down, -up];
            std::array::from_fn(|k| far[k].max(ways[k]))
        }));
        ends.push(into.len() as u32);
        if !cuts {
            let mut b = self.bounds.unwrap_or([f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY]);
            for p in corners {
                let (px, py) = ((p[0] - x) * self.by, (p[1] - y) * self.by);
                b = [b[0].min(px), b[1].min(py), b[2].max(px), b[3].max(py)];
            }
            self.bounds = Some(b);
        }
    }

    /// `about`: the same place in the layer's own units.
    pub(crate) fn done(self, about: Point, paint: Paint) -> Sketch {
        // (A step is a small part of one of the raster's pixels.)
        let step = self.by / 2048.0;
        let mut once = true;
        let [mut lines, holes] = self.each.map(|(corners, ends)| {
            around::around(&corners, &ends, step).unwrap_or_else(|| {
                once &= corners.is_empty();
                closed(&corners, &ends)
            })
        });
        let (from, cuts) = (lines.corners.len() as u32, lines.ends.len());
        lines.corners.extend(holes.corners);
        lines.ends.extend(holes.ends.into_iter().map(|end| from + end));
        Sketch { corners: lines.corners, ends: lines.ends, cuts, about, once, bounds: self.bounds.unwrap_or([0.0; 4]), reach: self.reach, lines: OnceLock::new(), paint }
    }
}

/// Outlines as they are, each a line that comes back to where it began.
fn closed(corners: &[[f32; 2]], ends: &[u32]) -> around::Lines {
    let mut lines = around::Lines::default();
    let mut from = 0;
    for &end in ends {
        let own = &corners[from..end as usize];
        lines.corners.extend(own.iter().chain(own.first()));
        lines.ends.push(lines.corners.len() as u32);
        from = end as usize;
    }
    lines
}

impl Sketch {
    pub(crate) fn is_empty(&self) -> bool {
        self.cuts == 0
    }

    /// What it holds, in bytes: what the card is told of it too.
    pub(crate) fn bytes(&self) -> usize {
        let there = if crate::card::helps() { 2 } else { 1 };
        self.corners.len() * size_of::<[f32; 2]>() * there + (self.ends.len() + 8 * self.reach.len()) * size_of::<u32>() + size_of::<Sketch>()
    }

    /// The corners of the box it lies in, in the layer's units, its soft edges and the
    /// shade round them with it.
    pub(crate) fn box_of_it(&self) -> [Point; 4] {
        let shade = if self.paint.halo.0 > 0.0 { self.paint.halo.1 } else { 0.0 };
        let round = 3.0 * self.paint.softest().max(shade);
        let ([left, top, right, bottom], (x, y)) = (self.bounds, self.about);
        let ([left, right], [top, bottom]) = ([x + left - round, x + right + round], [y + top - round, y + bottom + round]);
        [(left, top), (right, top), (left, bottom), (right, bottom)]
    }

    /// How far, in the layer's units, that of its outlines goes that goes farthest from
    /// where it lies here to where it does at another moment: told by how far each reaches,
    /// whatever corners it has. Where they are not as many, any may have gone all the way
    /// there is.
    pub(crate) fn farthest_from(&self, other: &Sketch) -> f64 {
        if self.is_empty() || other.is_empty() {
            return 0.0;
        }
        let (x, y) = (self.about.0 - other.about.0, self.about.1 - other.about.1);
        if self.reach.len() != other.reach.len() {
            let ([a, b, c, d], [e, f, g, h]) = (self.bounds, other.bounds);
            let [left, top, right, bottom] = [(a + x).min(e), (b + y).min(f), (c + x).max(g), (d + y).max(h)];
            return (right - left).hypot(bottom - top);
        }
        let (x, y) = (x as f32, y as f32);
        let (down, up) = ((x + y) * FRAC_1_SQRT_2, (x - y) * FRAC_1_SQRT_2);
        let by = [x, y, down, up, -x, -y, -down, -up];
        let each = self.reach.iter().zip(&other.reach).flat_map(|(a, b)| (0..8).map(move |k| (a[k] + by[k] - b[k]).abs()));
        f64::from(each.fold(0.0, f32::max))
    }
}

/// Those told of late, for the copies and the frames to come that show the same: as many
/// as take so much memory, and as many again of before.
#[derive(Default)]
pub(crate) struct Kept {
    now: HashMap<u64, Arc<Sketch>>,
    before: HashMap<u64, Arc<Sketch>>,
    held: usize,
}

/// Bytes.
const KEPT: usize = 24 << 20;

impl Kept {
    pub(crate) fn get(&mut self, key: u64) -> Option<Arc<Sketch>> {
        if let Some(known) = self.now.get(&key) {
            return Some(known.clone());
        }
        let known = self.before.remove(&key)?;
        self.put(key, known.clone());
        Some(known)
    }

    pub(crate) fn put(&mut self, key: u64, sketch: Arc<Sketch>) {
        let bytes = sketch.bytes();
        if self.held + bytes > KEPT {
            self.before = std::mem::take(&mut self.now);
            self.held = 0;
        }
        self.held += bytes;
        if let Some(other) = self.now.insert(key, sketch) {
            self.held -= other.bytes();
        }
    }
}

/// It at one of the moments, `plane` taking the layer's units to the frame's pixels.
pub(crate) struct Moment<'a> {
    pub(crate) sketch: &'a Sketch,
    pub(crate) plane: Plane,
    /// How much of the whole this moment is: its opacity, over how many there are.
    pub(crate) weight: f32,
}

/// What came of it, and where its corner lies on the frame.
pub(crate) struct Drawn {
    pub(crate) picture: Pixmap,
    pub(crate) at: (u32, u32),
}

impl Drawn {
    /// Both of them, each being what some of the moments leave.
    fn and(self, other: &Drawn) -> Option<Drawn> {
        let ends = |d: &Drawn| (d.at.0 + d.picture.width(), d.at.1 + d.picture.height());
        let ((x0, y0), (x1, y1)) = (ends(&self), ends(other));
        let at = (self.at.0.min(other.at.0), self.at.1.min(other.at.1));
        let mut picture = Pixmap::new(x0.max(x1) - at.0, y0.max(y1) - at.1)?;
        let wide = picture.width() as usize * 4;
        for of in [&self, other] {
            let (left, top) = ((of.at.0 - at.0) as usize * 4, (of.at.1 - at.1) as usize);
            let rows = of.picture.data().chunks_exact(of.picture.width() as usize * 4);
            for (row, into) in rows.zip(picture.data_mut().chunks_exact_mut(wide).skip(top)) {
                into[left..left + row.len()].iter_mut().zip(row).for_each(|(into, v)| *into = into.saturating_add(*v));
            }
        }
        Some(Drawn { picture, at })
    }
}

/// What is worked on, kept from one drawing to the next.
#[derive(Default)]
pub(crate) struct Bench {
    bands: Vec<Band>,
    /// Of the rows worked on: what each pixel's edges add to all to its right, of those
    /// that are drawn and of those cut out.
    cells: [Vec<[f32; LANES]>; 2],
    /// Of the blocks of some of them, how much of each is covered at each of the moments.
    pile: Vec<[f32; LANES]>,
    placed: Vec<[f32; 2]>,
    /// What of each pixel is covered, on the mean, and as soft as it is at each level.
    sums: Grid,
    soft: Vec<Grid>,
    other: Grid,
    /// How what is covered goes in time, by blocks; the same blurred, at each level; and
    /// of the shade its mean, and what of it is hidden beyond what the means tell.
    low: Grid,
    shade: Vec<Grid>,
    shone: [Vec<f32>; 3],
}

impl Bench {
    /// What it holds let go where that is more than so many bytes: a drawing as large as
    /// the frame takes tens of millions.
    pub(crate) fn keep(&mut self, most: usize) {
        let grids = [&self.sums, &self.other, &self.low].into_iter().chain(&self.soft).chain(&self.shade).map(|grid| grid.all.capacity()).sum::<usize>();
        let rest = self.cells.iter().chain([&self.pile]).map(|cells| cells.capacity() * LANES).sum::<usize>() + self.shone.iter().map(Vec::capacity).sum::<usize>();
        let bands = self.bands.iter().map(|band| band.edges.capacity() * 5 + band.others.capacity() * 5).sum::<usize>();
        if (grids + rest + bands) * size_of::<f32>() > most {
            *self = Bench::default();
        }
    }
}

/// The edges that go through some rows of the part worked on, in its pixels: where each
/// comes from and where it goes, as its outline goes round.
#[derive(Default)]
struct Band {
    /// Those that lie within its width, and which of the moments each is of (8 more: it
    /// cuts).
    edges: Vec<[f32; 4]>,
    lanes: Vec<u32>,
    /// Those that go past it on one side or the other.
    others: Vec<([f32; 4], u32)>,
    /// The pixels that any of them goes through, and one more: from, to.
    within: [f32; 2],
    /// Some lie all past its end: what is left of them goes on as far as that.
    open: bool,
}

impl Band {
    fn clear(&mut self) {
        self.edges.clear();
        self.lanes.clear();
        self.others.clear();
        (self.within, self.open) = ([f32::INFINITY, 0.0], false);
    }
}

/// Numbers by rows, `n` for each place, with clear room for so many places round them.
#[derive(Default)]
struct Grid {
    all: Vec<f32>,
    room: usize,
    pace: usize,
    n: usize,
    wide: usize,
    tall: usize,
}

impl Grid {
    /// So large, the room round it clear, and `clear` all of it: else what is in it is
    /// still to be written.
    fn set(&mut self, (wide, tall): (usize, usize), room: usize, n: usize, clear: bool) {
        (self.room, self.n, self.wide, self.tall) = (room, n, wide, tall);
        self.pace = (wide + 2 * room) * n;
        let long = self.pace * (tall + 2 * room);
        if clear || self.all.len() < long {
            self.all.clear();
            self.all.resize(long, 0.0);
            return;
        }
        self.all.truncate(long);
        let (from, to) = (self.pace * room, self.pace * (room + tall));
        self.all[..from].fill(0.0);
        self.all[to..].fill(0.0);
        for row in self.all[from..to].chunks_exact_mut(self.pace) {
            row[..room * n].fill(0.0);
            row[(room + wide) * n..].fill(0.0);
        }
    }

    fn at(&self, x: usize, y: usize) -> usize {
        (y + self.room) * self.pace + (x + self.room) * self.n
    }

    fn row(&self, y: usize) -> &[f32] {
        let from = self.at(0, y);
        &self.all[from..from + self.wide * self.n]
    }

    fn row_mut(&mut self, y: usize) -> &mut [f32] {
        let (from, long) = (self.at(0, y), self.wide * self.n);
        &mut self.all[from..from + long]
    }
}

/// From where to where the rows of a part have anything in them.
type Spans = Vec<[usize; 2]>;

/// From where to where one of two such rows has.
fn both(p: [usize; 2], q: [usize; 2]) -> [usize; 2] {
    if p[0] >= p[1] {
        q
    } else if q[0] >= q[1] {
        p
    } else {
        [p[0].min(q[0]), p[1].max(q[1])]
    }
}

/// The numbers that make of points on a line a Gaussian of the variance `v`, exactly
/// that, however little it is: its own counterpart for whole steps (`e^-v I_n(v)`).
fn taps(v: f64) -> Vec<f32> {
    if v < 1e-4 {
        return vec![1.0];
    }
    let reach = (3.5 * v.sqrt() + 0.5).ceil() as usize;
    // Worked out from far off inwards, where every one is the sum of the two before it.
    let (mut after, mut here) = (0.0f64, 1e-250f64);
    let mut all = vec![0.0; reach + 1];
    let mut sum = 0.0;
    for n in (0..=reach + 12).rev() {
        if n <= reach {
            all[n] = here;
        }
        sum += if n == 0 { here } else { 2.0 * here };
        (after, here) = (here, after + 2.0 * n as f64 / v * here);
        if here > 1e200 {
            let by = 1e-200;
            (after, here, sum) = (after * by, here * by, sum * by);
            all.iter_mut().for_each(|a| *a *= by);
        }
    }
    all.into_iter().map(|a| (a / sum) as f32).collect()
}

/// The lines along which points are spread one after the other for a Gaussian of these
/// variances across and down the frame, and what goes with both: across, down, and
/// aslant where it leans. Of all of it, or for so many rows after one another.
fn spreads(each: &[[f64; 3]]) -> Vec<Spread> {
    // (Longer and leaner than the three make: as near as they come. And as good as none,
    // where it hardly leans.)
    let aslant = |[across, both, down]: [f64; 3]| both.abs().min(across).min(down);
    let leans = |all: &[f64; 3]| aslant(*all) > 0.03 * all[0].min(all[2]);
    let lean = each.iter().any(leans);
    let part = |all: &[f64; 3]| if lean { aslant(*all) } else { 0.0 };
    let one = |step: (isize, isize), v: &dyn Fn(&[f64; 3]) -> f64| {
        let all: Vec<f64> = each.iter().map(v).collect();
        all.iter().any(|&v| v > 1e-4).then(|| Spread { step, taps: all.into_iter().map(taps).collect() })
    };
    let slope = if each[each.len() / 2][1] < 0.0 { -1 } else { 1 };
    [one((1, 0), &|v| v[0] - part(v)), one((0, 1), &|v| v[2] - part(v)), one((slope, 1), &|v| if v[1] * slope as f64 > 0.0 { part(v) } else { 0.0 })].into_iter().flatten().collect()
}

/// What a row is spread by.
fn of_row(by: &Spread, y: usize) -> &[f32] {
    &by.taps[(y / TAPS).min(by.taps.len() - 1)]
}

/// How far across these go together, and how far down.
fn read_by(spreads: &[Spread]) -> [usize; 2] {
    spreads.iter().fold([0; 2], |[across, down], by| [across + by.reach() * by.step.0.unsigned_abs(), down + by.reach() * by.step.1.unsigned_abs()])
}

fn farther(a: [usize; 2], b: [usize; 2]) -> [usize; 2] {
    [a[0].max(b[0]), a[1].max(b[1])]
}

/// `from` spread along one line, into `to`, which is as large. `spans`: where it has
/// anything, and then where it may have now.
fn spread(from: &Grid, to: &mut Grid, by: &Spread, spans: &mut Spans) {
    let reach = by.reach();
    let (dx, dy) = by.step;
    let step = dx * from.n as isize + dy * from.pace as isize;
    let wider = |[a, b]: [usize; 2]| if a < b { [a.saturating_sub(reach), (b + reach).min(from.wide)] } else { [0, 0] };
    // (Those looked at sixteen at a time.)
    const TOLD: usize = 16;
    if dy == 0 {
        spans.iter_mut().for_each(|s| *s = wider(*s));
    } else {
        let told: Vec<[usize; 2]> = spans.chunks(TOLD).map(|rows| rows.iter().map(|&s| if dx == 0 { s } else { wider(s) }).fold([0, 0], both)).collect();
        for (y, s) in spans.iter_mut().enumerate() {
            *s = told[y.saturating_sub(reach) / TOLD..=(y + reach).min(from.tall - 1) / TOLD].iter().copied().fold([0, 0], both);
        }
    }
    assert!(reach <= from.room && to.all.len() == from.all.len() && (to.pace, to.n) == (from.pace, from.n));
    at_best(#[inline(always)] || {
        for (y, &[first, last]) in spans.iter().enumerate() {
            let (start, row) = (from.at(first, y), from.at(0, y));
            let row = &mut to.all[row..row + from.wide * from.n];
            row[..first * from.n].fill(0.0);
            row[last.max(first) * from.n..].fill(0.0);
            if first < last {
                // SAFETY: `reach` steps either way of a place within the grid lie within the
                // room there is round it, and so many more along the row.
                unsafe { along(from.all.as_ptr().add(start), &mut row[first * from.n..last * from.n], step, of_row(by, y)) };
            }
        }
    });
}

/// A row of numbers, each with those so many steps either way of it.
///
/// # Safety
/// As many numbers as `into` has can be read from `from` on, and so many steps before
/// and after that.
#[inline(always)]
unsafe fn along(from: *const f32, into: &mut [f32], step: isize, taps: &[f32]) {
    const RUN: usize = 32;
    let whole = into.len() / RUN * RUN;
    let mut at = 0;
    while at < whole {
        let mut sums = [0.0f32; RUN];
        let here = from.add(at);
        for (i, sum) in sums.iter_mut().enumerate() {
            *sum = taps[0] * *here.add(i);
        }
        for (n, tap) in taps.iter().enumerate().skip(1) {
            let (before, after) = (here.offset(-(n as isize) * step), here.offset(n as isize * step));
            for (i, sum) in sums.iter_mut().enumerate() {
                *sum += tap * (*before.add(i) + *after.add(i));
            }
        }
        into[at..at + RUN].copy_from_slice(&sums);
        at += RUN;
    }
    for (i, into) in into.iter_mut().enumerate().skip(whole) {
        let here = from.add(i);
        *into = taps.iter().enumerate().skip(1).fold(taps[0] * *here, |sum, (n, tap)| sum + tap * (*here.offset(-(n as isize) * step) + *here.offset(n as isize * step)));
    }
}

/// An edge's way through one row of one moment, all of it within the row: it comes in at
/// `x0` and leaves at `x1`, `over` of the row's height lies along it. What lies to its
/// right in the pixels it goes through, and the rest in the next.
#[inline(always)]
fn cross(row: &mut [[f32; LANES]], lane: usize, x0: f32, x1: f32, over: f32) {
    let (a, b) = if x0 <= x1 { (x0, x1) } else { (x1, x0) };
    let first = a as usize;
    let from = a - first as f32;
    let to = b - first as f32;
    if to <= 1.0 {
        let left = over * 0.5 * (from + to);
        row[first][lane] += over - left;
        row[first + 1][lane] += left;
        return;
    }
    // Over several pixels: of the first a corner, of those between as much more each time,
    // and of the last what is left.
    let per = over / (to - from);
    let corner = 0.5 * per * (1.0 - from) * (1.0 - from);
    row[first][lane] += corner;
    let last = b as usize - first;
    let into = to - last as f32;
    let end = 0.5 * per * into * into;
    if last == 1 {
        row[first + 1][lane] += over - corner - end;
    } else {
        row[first + 1][lane] += per * (1.5 - from) - corner;
        for cell in &mut row[first + 2..first + last] {
            cell[lane] += per;
        }
        row[first + last][lane] += over - per * (last as f32 - 0.5 - from) - end;
    }
    row[first + last + 1][lane] += end;
}

/// The same of one that may come from past the row's ends, or go there.
fn cross_out(row: &mut [[f32; LANES]], lane: usize, x0: f32, x1: f32, mut over: f32) {
    let (mut a, mut b) = if x0 <= x1 { (x0, x1) } else { (x1, x0) };
    let wide = (row.len() - 2) as f32;
    if a >= wide {
        return;
    }
    if b <= 0.0 {
        row[0][lane] += over;
        return;
    }
    if a < 0.0 {
        let past = -a / (b - a);
        row[0][lane] += over * past;
        over *= 1.0 - past;
        a = 0.0;
    }
    if b > wide {
        over *= (wide - a) / (b - a);
        b = wide;
    }
    cross(row, lane, a, b, over);
}

/// Edges that go past the part worked on, each through the rows of a band from `first` on:
/// what they add to the pixels right of them.
fn go_through(edges: &[([f32; 4], u32)], [cells, holes]: [&mut [[f32; LANES]]; 2], pace: usize, first: usize, rows: usize) {
    for &([px, py, qx, qy], lane) in edges {
        let ((x0, y0), (x1, y1), way) = if py <= qy { ((px, py), (qx, qy), -1.0) } else { ((qx, qy), (px, py), 1.0) };
        let (into, lane) = if lane < LANES as u32 { (&mut *cells, lane as usize) } else { (&mut *holes, lane as usize - LANES) };
        let end = y1.min((first + rows) as f32);
        let mut y = y0.max(first as f32);
        // (Held to where it goes: what rounding makes of it may lie past that.)
        let x = |at: f32| (x0 + (at - y0) * ((x1 - x0) / (y1 - y0))).max(x0.min(x1)).min(x0.max(x1));
        let mut row = (y - first as f32) as usize;
        while y < end && row < rows {
            let next = ((first + row + 1) as f32).min(end);
            cross_out(&mut into[row * pace..(row + 1) * pace], lane, x(y), x(next), (next - y) * way);
            (y, row) = (next, row + 1);
        }
    }
}

/// Four numbers worked on at once.
#[derive(Clone, Copy)]
struct Four(__m128);
macro_rules! of_four {
    ($($way:ident $name:ident $by:ident;)*) => {$(
        impl std::ops::$way for Four {
            type Output = Four;
            #[inline(always)]
            fn $name(self, b: Four) -> Four {
                // SAFETY: what every processor of its kind has (wavy_lanes).
                #[allow(unused_unsafe)]
                Four(unsafe { $by(self.0, b.0) })
            }
        }
    )*};
}
of_four! {
    Add add _mm_add_ps;
    Sub sub _mm_sub_ps;
    Mul mul _mm_mul_ps;
    Div div _mm_div_ps;
    BitAnd bitand _mm_and_ps;
    BitOr bitor _mm_or_ps;
}
#[allow(unused_unsafe)]
impl Four {
    // SAFETY, of all of them: as above, and four numbers there to be read or written.
    #[inline(always)]
    fn all(v: f32) -> Four {
        Four(unsafe { _mm_set1_ps(v) })
    }
    #[inline(always)]
    fn read(from: &[f32; 4]) -> Four {
        Four(unsafe { _mm_loadu_ps(from.as_ptr()) })
    }
    #[inline(always)]
    fn put(self, to: &mut [f32; 4]) {
        unsafe { _mm_storeu_ps(to.as_mut_ptr(), self.0) }
    }
    #[inline(always)]
    fn min(self, b: Four) -> Four {
        Four(unsafe { _mm_min_ps(self.0, b.0) })
    }
    #[inline(always)]
    fn max(self, b: Four) -> Four {
        Four(unsafe { _mm_max_ps(self.0, b.0) })
    }
    /// All bits of those that are more than `b`'s.
    #[inline(always)]
    fn over(self, b: Four) -> Four {
        Four(unsafe { _mm_cmpgt_ps(self.0, b.0) })
    }
    /// All bits of those that are no more than `b`'s.
    #[inline(always)]
    fn up_to(self, b: Four) -> Four {
        Four(unsafe { _mm_cmple_ps(self.0, b.0) })
    }
    /// Its own where `of` has all bits, and `b`'s where it has none.
    #[inline(always)]
    fn or(self, of: Four, b: Four) -> Four {
        Four(unsafe { _mm_or_ps(_mm_and_ps(of.0, self.0), _mm_andnot_ps(of.0, b.0)) })
    }
    /// Without what follows the point.
    #[inline(always)]
    fn whole(self) -> Four {
        Four(unsafe { _mm_cvtepi32_ps(_mm_cvttps_epi32(self.0)) })
    }
    /// How much of a pixel is covered by what adds up to so much there.
    #[inline(always)]
    fn covered(self) -> Four {
        self.min(Four::all(1.0)) & self.over(Four::all(NOTHING))
    }
}

/// The same of four that lie within it, all at once: each goes from pixel to pixel, to the
/// next row or the next column, whichever it comes to first. No choices but when to end.
#[inline(always)]
fn go_together([a, b, c, d]: &[[f32; 4]; 4], lanes: &[u32; 4], cells: &mut [[f32; LANES]], pace: usize, first: usize, rows: usize) {
    // Where each comes from and goes to, as four numbers of each kind.
    let (px, py, qx, qy) = {
        let [a, b, c, d] = [a, b, c, d].map(|e| Four::read(e).0);
        // SAFETY: as of `Four`.
        #[allow(unused_unsafe)]
        unsafe {
            let (ab, cd) = ((_mm_shuffle_ps::<0x44>(a, b), _mm_shuffle_ps::<0xee>(a, b)), (_mm_shuffle_ps::<0x44>(c, d), _mm_shuffle_ps::<0xee>(c, d)));
            (
                Four(_mm_shuffle_ps::<0x88>(ab.0, cd.0)),
                Four(_mm_shuffle_ps::<0xdd>(ab.0, cd.0)),
                Four(_mm_shuffle_ps::<0x88>(ab.1, cd.1)),
                Four(_mm_shuffle_ps::<0xdd>(ab.1, cd.1)),
            )
        }
    };
    let (none, one, half) = (Four::all(0.0), Four::all(1.0), Four::all(0.5));
    let top = Four::all(first as f32);
    let up = py.over(qy);
    let (x0, y0, x1, y1) = (qx.or(up, px), qy.or(up, py) - top, px.or(up, qx), py.or(up, qy) - top);
    // (Half of what there is to its right, once for each of the pixels it lies between.)
    let way = half.or(up, Four::all(-0.5));
    // Of each what lies within these rows, held to where it goes: what rounding makes of
    // it may lie past that.
    let (low, high) = (x0.min(x1), x0.max(x1));
    let slope = (x1 - x0) / (y1 - y0);
    let (from, to) = (y0.max(none), y1.min(Four::all(rows as f32)));
    let mut x = (x0 + (from - y0) * slope).max(low).min(high);
    let end = (x0 + (to - y0) * slope).max(low).min(high);
    let mut y = from;
    let (wide, tall) = (end - x, to - from);
    // The pixel it is in, and how far along it the next column and the next row are.
    let left = none.over(wide);
    let side = Four::all(-1.0).or(left, one);
    let (mut column, mut row) = (x.whole(), y.whole());
    let (per_column, per_row) = (one / (wide * side).max(Four::all(1e-12)), one / tall.max(Four::all(1e-12)));
    let mut to_column = (x - column).or(left, column + one - x) * per_column;
    let mut to_row = (row + one - y) * per_row;
    let (began_x, began_y) = (x, y);
    // SAFETY: as of `Four`; and what is added to lies among the cells, whatever rounding
    // makes of the way there.
    #[allow(unused_unsafe)]
    unsafe {
        let mut at = _mm_cvttps_epi32((row * Four::all(pace as f32) + column).0);
        let (down, over) = (_mm_set1_epi32(pace as i32), _mm_cvttps_epi32(side.0));
        let last = cells.len() - 2;
        let lanes = [0, 1, 2, 3].map(|k| lanes[k] as usize % LANES);
        loop {
            let along = to_column.min(to_row).min(one);
            let (sideways, downward) = (to_column.up_to(along), to_row.up_to(along));
            let next = row + one;
            let (there, below) = (began_x + wide * along, next.or(downward, began_y + tall * along));
            let much = (below - y) * way;
            let rest = much * ((x - column) + (there - column));
            let right = much + much - rest;
            let (mut places, mut rests, mut rights) = ([0i32; 4], [0.0f32; 4], [0.0f32; 4]);
            _mm_storeu_si128(places.as_mut_ptr().cast(), at);
            rest.put(&mut rests);
            right.put(&mut rights);
            for k in 0..4 {
                let at = (places[k] as u32 as usize).min(last);
                *cells.get_unchecked_mut(at).get_unchecked_mut(lanes[k]) += rights[k];
                *cells.get_unchecked_mut(at + 1).get_unchecked_mut(lanes[k]) += rests[k];
            }
            if is_nought(one.over(along).0) {
                return;
            }
            at = _mm_add_epi32(at, _mm_add_epi32(_mm_and_si128(_mm_castps_si128(sideways.0), over), _mm_and_si128(_mm_castps_si128(downward.0), down)));
            (x, y) = (there, below);
            column = column + (sideways & side);
            row = row + (downward & one);
            to_column = to_column + (sideways & per_column);
            to_row = to_row + (downward & per_row);
        }
    }
}

/// A plane's outline of a box, cut off where it is about to pass the camera, as the frame
/// has it: none where nothing of it is in front.
fn hull(plane: &Plane, about: Point, b: &[f64; 4], nearest: f64) -> Vec<Seen> {
    let corners = [(b[0], b[1]), (b[2], b[1]), (b[2], b[3]), (b[0], b[3])].map(|(x, y)| plane.seen((x + about.0, y + about.1)));
    let mut kept = Vec::with_capacity(6);
    for (i, p) in corners.iter().enumerate() {
        let q = &corners[(i + 1) % 4];
        if p[2] >= nearest {
            kept.push(*p);
        }
        if (p[2] >= nearest) != (q[2] >= nearest) {
            let t = (nearest - p[2]) / (q[2] - p[2]);
            kept.push([p[0] + (q[0] - p[0]) * t, p[1] + (q[1] - p[1]) * t, nearest]);
        }
    }
    kept
}

/// How many pixels one of the layer's units is on this plane, times how deep it lies.
fn wide_of(plane: &Plane) -> f64 {
    let long = |way: &Seen| way[0].hypot(way[1]);
    long(&plane.x).max(long(&plane.y))
}

/// How deep what is seen as large as may be lies on this plane.
fn nearest(plane: &Plane) -> f64 {
    (wide_of(plane) / LARGEST).max(1e-9)
}

/// From the frame's pixels back to the plane: the place there times how near it is, and
/// how near.
struct Back([[f64; 3]; 3]);
impl Back {
    fn of(plane: &Plane) -> Option<Back> {
        let m = [plane.x, plane.y, plane.at];
        let minor = |a: usize, b: usize, c: usize, d: usize| m[a][c] * m[b][d] - m[a][d] * m[b][c];
        let whole = m[0][0] * minor(1, 2, 1, 2) - m[0][1] * minor(1, 2, 0, 2) + m[0][2] * minor(1, 2, 0, 1);
        if !(whole.abs() > 1e-30 && whole.is_finite()) {
            return None;
        }
        let by = 1.0 / whole;
        Some(Back([
            [minor(1, 2, 1, 2) * by, -minor(0, 2, 1, 2) * by, minor(0, 1, 1, 2) * by],
            [-minor(1, 2, 0, 2) * by, minor(0, 2, 0, 2) * by, -minor(0, 1, 0, 2) * by],
            [minor(1, 2, 0, 1) * by, -minor(0, 2, 0, 1) * by, minor(0, 1, 0, 1) * by],
        ]))
    }

    fn at(&self, (x, y): Point) -> Seen {
        [0, 1, 2].map(|k| x * self.0[0][k] + y * self.0[1][k] + self.0[2][k])
    }
}

/// How a Gaussian lies -- its variances across and down, and what both have together -- no
/// wider than `most` any way it is measured, that being a variance too.
fn no_wider([a, b, c]: [f64; 3], most: f64) -> [f64; 3] {
    let (half, apart) = ((a + c) / 2.0, ((a - c) / 2.0).hypot(b));
    if half + apart <= most {
        return [a, b, c];
    }
    // The way it is widest, and the one across that, as they lie.
    let (long, short) = ((half + apart).min(most), (half - apart).clamp(0.0, most));
    let (mean, off) = ((long + short) / 2.0, (long - short) / 2.0);
    let (cos, sin) = if apart > 0.0 { ((a - c) / 2.0 / apart, b / apart) } else { (1.0, 0.0) };
    [mean + off * cos, off * sin, mean - off * cos]
}

/// The part of the frame it is worked out for: its corner, its size, and the blocks the
/// faint shade is worked out in, so many times two pixels across and down.
struct Part {
    left: f64,
    top: f64,
    size: (usize, usize),
    block: [usize; 2],
    blocks: (usize, usize),
}

/// The most ways in which it is told how something goes while the shutter is open.
const GOES: usize = 16;

/// How something goes while the shutter is open is told by how much of it is level, how
/// much rises, how much is bent, and so on, each apart from all before it over the moments
/// there are: the mean of a product is the sum of the products of these, one by one.
struct Goes {
    /// Of each of the moments, how much of what is so then goes into each of them; the
    /// first is its mean.
    parts: Vec<[f32; GOES]>,
}

impl Goes {
    fn of(moments: &[Moment], many: usize) -> Goes {
        let weights: Vec<f64> = moments.iter().map(|m| if m.sketch.is_empty() { 0.0 } else { f64::from(m.weight.max(0.0)) }).collect();
        let all: f64 = weights.iter().sum();
        let with = |a: &[f64], b: &[f64]| a.iter().zip(b).zip(&weights).map(|((a, b), w)| a * b * w).sum::<f64>();
        let time = |m: usize| (2 * m + 1) as f64 / moments.len() as f64 - 1.0;
        let mut ways: Vec<Vec<f64>> = vec![vec![1.0 / all.sqrt(); moments.len()]];
        while ways.len() < many {
            // The one before times the time, and nothing left in it of any that is there.
            let mut next: Vec<f64> = ways[ways.len() - 1].iter().enumerate().map(|(m, v)| v * time(m)).collect();
            for _ in 0..2 {
                for way in &ways {
                    let by = with(&next, way);
                    next.iter_mut().zip(way).for_each(|(v, w)| *v -= by * w);
                }
            }
            let long = with(&next, &next).sqrt();
            // (There are no more of them than moments.)
            let by = if long > 1e-6 { 1.0 / long } else { 0.0 };
            next.iter_mut().for_each(|v| *v *= by);
            ways.push(next);
        }
        let parts = (0..moments.len()).map(|m| std::array::from_fn(|k| if k == 0 { weights[m] as f32 } else { ways.get(k).map_or(0.0, |way| (way[m] * weights[m]) as f32) })).collect();
        Goes { parts }
    }
}

/// The drawing at those moments over a frame so large, all in one: None where nothing of
/// it shows there.
pub(crate) fn drawn(moments: &[Moment], frame: (u32, u32), bench: &mut Bench) -> Option<Drawn> {
    let mut all: Option<Drawn> = None;
    in_parts(moments, frame, &mut |moments, layout| {
        let one = drawn_at(moments, layout, bench);
        all = match all.take() {
            Some(before) => before.and(&one),
            None => Some(one),
        };
    });
    all
}

/// How many pixels are worked on for that.
#[cfg(test)]
pub(crate) fn worked_on(moments: &[Moment], frame: (u32, u32)) -> usize {
    let mut all = 0;
    in_parts(moments, frame, &mut |_, layout| all += layout.part.size.0 * layout.part.size.1);
    all
}

/// What the card is told for it to draw the same (wavy_gpu's sketches.rs), and where the
/// corner of that lies on the frame; or that nothing of it shows there. An error where it
/// is not for the card: something is cut out of it, it is about to pass the camera, or
/// its outlines could not be made one.
pub(crate) fn for_the_card(moments: &[Moment], frame: (u32, u32)) -> Result<Option<(Drawing, (u32, u32))>, ()> {
    let mut pieces: Vec<([u32; 4], Option<Piece>)> = Vec::new();
    in_parts(moments, frame, &mut |moments, layout| pieces.push((layout.shown(), layout.piece(moments))));
    let Some(b) = pieces.iter().map(|(b, _)| *b).reduce(|a, b| [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])]) else { return Ok(None) };
    let pieces = pieces.into_iter().map(|(own, piece)| piece.map(|piece| Piece { at: (own[0] - b[0], own[1] - b[1]), ..piece })).collect::<Option<Vec<_>>>().ok_or(())?;
    Ok(Some((Drawing { size: (b[2] - b[0], b[3] - b[1]), pieces }, (b[0], b[1]))))
}

/// So many of the moments at a time as what they are painted with can be taken from the
/// middle of: where that goes so far meanwhile that it would be seen, each half by itself,
/// or less. With how they are worked out, for one pixel or for parts of it, the planes taking
/// the layer's units to those; and nothing for those of which nothing shows.
fn in_parts(moments: &[Moment], frame: (u32, u32), each: &mut dyn FnMut(&[Moment], &Layout)) {
    /// The most that is worked on by parts of a pixel: one end of it so near the camera that
    /// it comes to more is far too soft there for them to be seen.
    const MOST: usize = 4_000_000;
    if goes_far(moments) {
        let (first, last) = moments.split_at(moments.len() / 2);
        in_parts(first, frame, each);
        return in_parts(last, frame, each);
    }
    let mut fine = finer(moments);
    while fine != (1, 1) {
        let by = |way: Seen| [way[0] * fine.0 as f64, way[1] * fine.1 as f64, way[2]];
        let moments: Vec<Moment> = moments.iter().map(|m| Moment { plane: Plane { x: by(m.plane.x), y: by(m.plane.y), at: by(m.plane.at) }, ..*m }).collect();
        let Some(layout) = laid_out(&moments, frame, fine) else { return };
        if layout.part.size.0 * layout.part.size.1 <= MOST {
            return each(&moments, &layout);
        }
        fine = if fine.1 >= fine.0 { (fine.0, fine.1 / 2) } else { (fine.0 / 2, fine.1) };
    }
    if let Some(layout) = laid_out(moments, frame, fine) {
        each(moments, &layout);
    }
}

/// Whether between the first of these moments and the last the colours of one place in the
/// frame, or how soft an edge is there, are another to be seen.
fn goes_far(moments: &[Moment]) -> bool {
    /// Of 255; and one softness against the other.
    const COLOURS: f64 = 12.0;
    const SOFTER: f64 = 1.3;
    let there = |m: &&Moment| m.weight > 0.0 && !m.sketch.is_empty();
    let (Some(first), Some(last)) = (moments.iter().find(there), moments.iter().rfind(there)) else { return false };
    let middle = &moments[moments.len() / 2];
    let (paint, b) = (&middle.sketch.paint, &middle.sketch.bounds);
    let [from, to] = paint.colours;
    let apart = from.iter().zip(&to).map(|(a, b)| f64::from((a - b).abs())).fold(0.0, f64::max) * 255.0;
    let (way, long) = paint.way();
    let painted = apart > COLOURS && long > 0.0;
    if std::ptr::eq(first, last) || !(painted || paint.softest() > 0.0) {
        return false;
    }
    let (Some(then), Some(at_last)) = (Back::of(&first.plane), Back::of(&last.plane)) else { return false };
    let (x, y) = middle.sketch.about;
    let places = [(b[0], b[1]), (b[2], b[1]), (b[0], b[3]), (b[2], b[3]), ((b[0] + b[2]) / 2.0, (b[1] + b[3]) / 2.0)];
    places.iter().any(|&(u, v)| {
        let [px, py, deep] = middle.plane.seen((x + u, y + v));
        if deep <= nearest(&middle.plane) {
            return false;
        }
        let [a, b] = [&then, &at_last].map(|back| back.at((px / deep, py / deep)));
        if a[2] <= 0.0 || b[2] <= 0.0 {
            return false;
        }
        let part = |p: Seen| (((p[0] / p[2] - paint.near.0) * way.0 + (p[1] / p[2] - paint.near.1) * way.1) / long).clamp(0.0, 1.0);
        // (Softer at one end than at the other, it is as soft as the place it has there.)
        let soft = |p: Seen| {
            if !paint.softens() {
                return p[2];
            }
            let [from, to] = paint.softness;
            (from + (to - from) * part(p)) * wide_of(&middle.plane) * p[2] + OWN
        };
        (painted && (part(a) - part(b)).abs() * apart > COLOURS) || (paint.softest() > 0.0 && (soft(a) / soft(b)).max(soft(b) / soft(a)) > SOFTER)
    })
}

/// How many parts of a pixel across and down it is worked out for: one, but where the faint
/// shade is less than about a pixel wide, as of what lies far off or is seen from the side.
/// It shows where the drawing is not, and within a pixel that has some of both that is less
/// than what the pixel's own share of either would make it.
fn finer(moments: &[Moment]) -> (usize, usize) {
    const SOFT: f64 = 0.8;
    const MOST: f64 = 400_000.0;
    let Some(m) = moments.get(moments.len() / 2) else { return (1, 1) };
    let (halo, b) = (m.sketch.paint.halo, &m.sketch.bounds);
    let middle = (m.sketch.about.0 + (b[0] + b[2]) / 2.0, m.sketch.about.1 + (b[1] + b[3]) / 2.0);
    let Some([[a, b_], [c, d]]) = m.plane.steps(middle).filter(|_| halo.0 > 0.0 && halo.1 > 0.0) else { return (1, 1) };
    let [across, both, down] = [a * a + c * c, a * b_ + c * d, b_ * b_ + d * d];
    // (Of one that leans across the pixels: how wide it is along a row, and along a column.)
    let along = |own: f64, other: f64| (own - both * both / other.max(1e-30)).max(1e-12).sqrt() * halo.1;
    let times = |wide: f64| (SOFT / wide).log2().ceil().clamp(0.0, 3.0) as u32;
    let mut by = [times(along(across, down)), times(along(down, across))];
    let pixels = (b[2] - b[0]) * (b[3] - b[1]) * (a * d - b_ * c).abs();
    while pixels * f64::from(1u32 << (by[0] + by[1])) > MOST && by != [0, 0] {
        let k = usize::from(by[1] > by[0]);
        by[k] -= 1;
    }
    (1 << by[0], 1 << by[1])
}

/// How a drawing is worked out: all there is to know of it before any of its pixels is.
struct Layout<'a> {
    paint: &'a Paint,
    /// From the pixels worked on back to its plane, in the middle of the moments.
    back: Back,
    part: Part,
    /// How soft its edges are, and the faint shade, in blocks: at the levels either is worked
    /// out at. And what tells between which of the former a pixel lies: so many times how near
    /// it is, and so many times that again as far as it is on the way from Near to Far.
    edges: Vec<Level>,
    shades: Vec<Level>,
    soft: [f64; 2],
    /// How what is covered goes in time: in so many ways, none where it has no faint shade.
    many: usize,
    goes: Goes,
    /// How far past the part is read, and how many blocks past those.
    edge: usize,
    shade: usize,
    /// The box it shows in, within the part; the frame; and how many of the pixels worked on
    /// are one of its.
    seen: [f64; 4],
    frame: (u32, u32),
    fine: (usize, usize),
    /// How strong the faint shade is.
    halo: f32,
}

/// So it is, `fine` parts of a pixel to one of what is worked on: the planes take the layer's
/// units to those. None where nothing of it shows.
fn laid_out<'a>(moments: &[Moment<'a>], frame: (u32, u32), fine: (usize, usize)) -> Option<Layout<'a>> {
    let there = |m: &&Moment| m.weight > 0.0 && !m.sketch.is_empty();
    let awake = moments.iter().filter(there).count();
    let middle = moments.iter().filter(there).nth(awake / 2)?;
    let paint = &middle.sketch.paint;
    // (Where it lies in the middle of them: between two, of as many as are even.)
    let before = moments.iter().filter(there).nth(awake.saturating_sub(1) / 2)?;
    let between = |a: &Seen, b: &Seen| std::array::from_fn(|k| (a[k] + b[k]) / 2.0);
    let (p, q) = (&before.plane, &middle.plane);
    let plane = Plane { x: between(&p.x, &q.x), y: between(&p.y, &q.y), at: between(&p.at, &q.at) };
    let back = Back::of(&plane)?;
    let (width, height) = (f64::from(frame.0) * fine.0 as f64, f64::from(frame.1) * fine.1 as f64);

    // The box of the frame it lies in at all of them, how far that goes meanwhile, and
    // how near it is.
    let mut b = [f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY];
    let mut far = 0.0f64;
    let mut before: Option<[f64; 4]> = None;
    for m in moments.iter().filter(there) {
        let mut own = [f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY];
        for [x, y, deep] in hull(&m.plane, m.sketch.about, &m.sketch.bounds, nearest(&m.plane)) {
            let (x, y) = (x / deep, y / deep);
            own = [own[0].min(x), own[1].min(y), own[2].max(x), own[3].max(y)];
        }
        if own[0] <= own[2] {
            b = [b[0].min(own[0]), b[1].min(own[1]), b[2].max(own[2]), b[3].max(own[3])];
            let side = |k: usize| before.map_or(0.0, |before| (own[k] - before[k]).abs());
            far += side(0).max(side(1)).max(side(2)).max(side(3));
            before = Some(own);
        }
    }
    if !(b[0] <= b[2] && b[1] <= b[3]) || b.iter().any(|v| v.is_nan()) {
        return None;
    }
    let mut near = [f64::INFINITY, 0.0f64];
    for [_, _, deep] in hull(&plane, middle.sketch.about, &middle.sketch.bounds, nearest(&plane)) {
        near = [near[0].min(1.0 / deep), near[1].max(1.0 / deep)];
    }
    // As much of that as the frame shows.
    let halo = paint.halo.0.clamp(0.0, 1.0);
    let shaded = halo > 0.0 && paint.halo.1 > 0.0;
    let softest = if shaded { paint.halo.1.max(paint.softest()) } else { paint.softest() };
    // (No more is worked out of one that lies nearly along the way it is seen.)
    let largest = |near: f64| (wide_of(&plane) * near).min(LARGEST);
    let clip = |b: [f64; 4], [x, y]: [f64; 2]| [b[0].max(-x), b[1].max(-y), b[2].min(width + x), b[3].min(height + y)];
    let most_soft = SOFTEST * width.hypot(height);
    let room = 3.2 * (softest * largest(near[1])).min(most_soft) + 2.0;
    let seen = clip([b[0] - room, b[1] - room, b[2] + room, b[3] + room], [0.0; 2]);
    if seen[0] >= seen[2] || seen[1] >= seen[3] {
        return None;
    }
    let corners = [(seen[0], seen[1]), (seen[2], seen[1]), (seen[0], seen[3]), (seen[2], seen[3])].map(|p| back.at(p)[2]);
    let (least, most) = corners.iter().fold((f64::INFINITY, 0.0f64), |(a, z), &v| (a.min(v), z.max(v)));
    let near = [near[0].max(least), near[1].min(most.max(near[0]))];
    let near = [near[0].min(near[1]), near[1]];

    // How soft it is, where it is farthest, where nearest, and between them.
    let middle_of = ((seen[0] + seen[2]) / 2.0, (seen[1] + seen[3]) / 2.0);
    let (slope, here) = ((back.0[0][2], back.0[1][2]), back.at(middle_of)[2]);
    let steep = slope.0 * slope.0 + slope.1 * slope.1;
    let wide = (near[1] / near[0]).max(1.0);
    let steps = if wide < 1.06 || steep <= 0.0 { 0 } else { (wide.ln() / APART.ln()).ceil() as usize };
    let ways = |near: f64| {
        // Where it lies so near, going from the middle straight nearer.
        let by = if steep > 0.0 { (near - here) / steep } else { 0.0 };
        let [x, y, deep] = back.at((middle_of.0 + slope.0 * by, middle_of.1 + slope.1 * by));
        let [[a, b], [c, d]] = plane.steps((x / deep, y / deep)).unwrap_or([[0.0; 2]; 2]);
        [a * a + c * c, a * b + c * d, b * b + d * d].map(|v| v.clamp(-LARGEST * LARGEST, LARGEST * LARGEST))
    };
    // Where it is as near all along a row, or almost, each row is as soft as it lies near;
    // else it is read between so many levels.
    let along = slope.0.abs() * (seen[2] - seen[0]) / here.abs().max(1e-12);
    let by_rows = steps > 0 && along < 0.12;
    let nears: Vec<f64> = if by_rows || steps == 0 { vec![(near[0] * near[1]).sqrt()] } else { (0..=steps).map(|k| near[0] * wide.powf(k as f64 / steps as f64)).collect() };
    // The faint shade is worked out in blocks a half or less as wide as it is soft, across
    // and down.
    let ends = [near[0], near[1]].map(ways);
    let least = |k: usize| ends.iter().map(|w| (w[k] - w[1].abs()).max(w[k] * 0.25).sqrt()).fold(f64::INFINITY, f64::min) * paint.halo.1;
    let times = |k: usize| if shaded { (least(k) / BLOCK).log2().floor().clamp(0.0, 5.0) as usize } else { 0 };
    let block = [times(0), times(2)];
    let side = block.map(|k| (1usize << k) as f64);
    let soft = |way: [f64; 3], sigma: f64| no_wider(way.map(|v| v * sigma * sigma), most_soft * most_soft);
    let shade_of = |way: [f64; 3]| {
        // (What blocks do by themselves, being means of so many pixels and read between.)
        let less = side.map(|side| if side > 1.0 { 1.0 / 3.0 - 1.0 / (12.0 * side * side) } else { 0.0 });
        let [a, b, c] = soft(way, paint.halo.1);
        [(a / (side[0] * side[0]) - less[0]).max(0.0), b / (side[0] * side[1]), (c / (side[1] * side[1]) - less[1]).max(0.0)]
    };
    // How far it reads, across and down, for as much of the frame to be worked out: where it
    // is farthest and nearest, and more where any level between those does.
    let most = |all: &mut dyn Iterator<Item = [usize; 2]>| all.fold([0; 2], farther);
    let mut edge = most(&mut ends.iter().map(|&way| read_by(&spreads(&[soft(way, paint.softest())]))));
    let mut shade = if shaded { most(&mut ends.iter().map(|&way| read_by(&spreads(&[shade_of(way)])))) } else { [0; 2] };
    let whole_from = |v: f64, by: usize| (v / by as f64).floor() * by as f64;
    let (part, edges, shades, softens) = loop {
        // The part of the frame it is worked out for: what is read beyond its edges too, and
        // whole blocks of it.
        let read = [0, 1].map(|k| ((edge[k] + 1) as f64).max((shade[k] + 2) as f64 * side[k]));
        let all = clip([b[0].floor() - read[0], b[1].floor() - read[1], b[2].ceil() + read[0], b[3].ceil() + read[1]], read);
        if all[0] >= all[2] || all[1] >= all[3] {
            return None;
        }
        let (left, top) = (whole_from(all[0], fine.0), whole_from(all[1], fine.1));
        // (And a whole number of the pixels looked at together, and of the frame's.)
        let blocks = (((all[2] - left) / side[0]).ceil().max(1.0) as usize, ((all[3] - top) / side[1]).ceil().max(1.0) as usize);
        let blocks = (blocks.0.next_multiple_of((RUN.max(fine.0) >> block[0]).max(1)), blocks.1.next_multiple_of((fine.1 >> block[1]).max(1)));
        let part = Part { left, top, size: (blocks.0 << block[0], blocks.1 << block[1]), block, blocks };

        // As soft as `of` makes it of how it lies, wherever it is as near as that.
        let as_near = |down: f64, many: usize, of: &dyn Fn([f64; 3]) -> [f64; 3]| -> Vec<Level> {
            if !by_rows {
                return nears.iter().map(|&near| Level { at: near, by: spreads(&[of(ways(near))]) }).collect();
            }
            // Of so many rows together, or of so many blocks, how it is in the middle of them.
            let ways: Vec<[f64; 3]> = (0..many.div_ceil(TAPS))
                .map(|k| back.at((middle_of.0, top + (k * TAPS + TAPS / 2) as f64 * down))[2].clamp(near[0], near[1]))
                .map(|near| of(ways(near)))
                .collect();
            vec![Level { at: nears[0], by: spreads(&ways) }]
        };
        let shades = if shaded { as_near(side[1], blocks.1, &shade_of) } else { Vec::new() };
        let [from, to] = paint.softness;
        let (edges, softens) = if paint.softens() {
            // From as soft as its sharper end is where it lies farthest to as soft as the
            // other is where it lies nearest, each about twice as soft as the one before.
            let across = wide_of(&plane);
            let (least, most) = (from.min(to) * across * near[0] + OWN, from.max(to) * across * near[1] + OWN);
            let steps = (most / least).log2().ceil().max(1.0);
            let one = |k: usize| {
                let part = k as f64 / steps;
                let (at, near) = ((least * (most / least).powf(part) - OWN).max(0.0) / across, near[0] * wide.powf(part));
                Level { at, by: spreads(&[soft(ways(near), at / near)]) }
            };
            ((0..=steps as usize).map(one).collect(), [from, to - from])
        } else {
            (as_near(1.0, part.size.1, &|way| soft(way, from)), [1.0, 0.0])
        };
        let all_of = |levels: &[Level]| most(&mut levels.iter().map(|level| read_by(&level.by)));
        let further = (farther(edge, all_of(&edges)), farther(shade, all_of(&shades)));
        if further == (edge, shade) {
            break (part, edges, shades, softens);
        }
        (edge, shade) = further;
    };
    // It shows within that alone. Where only what is soft of it was thought to reach into the
    // frame -- as far as it would where it lies nearest, which is not here -- none of it does.
    let seen = [seen[0].max(part.left), seen[1].max(part.top), seen[2].min(part.left + part.size.0 as f64), seen[3].min(part.top + part.size.1 as f64)];
    if seen[0] >= seen[2] || seen[1] >= seen[3] {
        return None;
    }

    // The farther it goes against how soft the shade is, the more there is to tell of how.
    let farther = far / least(0).min(least(2)).max(1e-9);
    let many = if !shaded { 0 } else if awake < 2 || farther < 0.02 { 1 } else if farther < 2.0 { 4 } else if farther < 6.0 || awake <= 8 { 8 } else { GOES };
    let goes = Goes::of(moments, many);
    let (edge, shade) = (edge[0].max(edge[1]), shade[0].max(shade[1]));
    Some(Layout { paint, back, part, edges, shades, soft: softens, many, goes, edge, shade, seen, frame, fine, halo: if shaded { halo as f32 } else { 0.0 } })
}

/// The drawing so.
fn drawn_at(moments: &[Moment], layout: &Layout, bench: &mut Bench) -> Drawn {
    let Layout { part, edges, many, .. } = layout;
    let mut spans: Spans = vec![[0, 0]; part.size.1];
    bench.sums.set(part.size, layout.edge, 1, true);
    if *many > 0 {
        bench.low.set(part.blocks, layout.shade, *many, true);
    }
    for (group, parts) in moments.chunks(LANES).zip(layout.goes.parts.chunks(LANES)) {
        cover(group, parts, part, bench, &mut spans, *many);
    }
    let Bench { sums, soft, other, low, shade, shone, .. } = bench;
    soft.resize_with(soft.len().max(edges.len()), Grid::default);
    let mut shows: Spans = vec![[0, 0]; part.size.1];
    let add = |own: Spans, shows: &mut Spans| shows.iter_mut().zip(own).for_each(|(all, own)| *all = both(*all, own));
    for (level, soft) in edges.iter().zip(&mut *soft) {
        add(all_spread(sums, soft, other, &level.by, spans.clone()), &mut shows);
    }
    if *many > 0 {
        add(shine(layout, soft, low, shade, other, shone, &spans), &mut shows);
    }
    painted(layout, soft, &shone[..if *many > 1 { 3 } else { 1 }], &shows)
}

impl Layout<'_> {
    /// One over what all its moments come to.
    fn over(&self) -> f32 {
        let of: f32 = self.goes.parts.iter().map(|p| p[0]).sum();
        1.0 / of.max(1e-9)
    }

    /// The box of the frame's pixels it shows in.
    fn shown(&self) -> [u32; 4] {
        let Layout { seen, frame, fine, .. } = self;
        let by = (fine.0 as f64, fine.1 as f64);
        let from = |v: f64, by: f64, most: u32| ((v / by).floor().max(0.0) as u32).min(most - 1);
        let to = |v: f64, by: f64, least: u32, most: u32| ((v / by).ceil().max(1.0) as u32).min(most).max(least + 1);
        let (x0, y0) = (from(seen[0], by.0, frame.0), from(seen[1], by.1, frame.1));
        [x0, y0, to(seen[2], by.0, x0, frame.0), to(seen[3], by.1, y0, frame.1)]
    }

    /// How far on the way from Near to Far what lies at one of the pixels worked on is, as one
    /// number over another: both at the place, and how much more of both there is a step
    /// across, and a step down. None where they are one place.
    fn goes_on(&self, place: Point) -> Option<[(f64, f64); 3]> {
        let Layout { paint, back, .. } = self;
        let (axis, long) = paint.way();
        let way = |[x, y, near]: Seen| (((x - paint.near.0 * near) * axis.0 + (y - paint.near.1 * near) * axis.1) / long, near);
        (long >= 1e-12).then(|| [way(back.at(place)), way(back.0[0]), way(back.0[1])])
    }

    /// The same of its colours: None where it is one.
    fn colours_go(&self, place: Point) -> Option<[(f64, f64); 3]> {
        self.goes_on(place).filter(|_| self.paint.colours[0] != self.paint.colours[1])
    }

    /// As the card is told of it, at the frame's first pixel. None where it is not for the
    /// card.
    fn piece(&self, moments: &[Moment]) -> Option<Piece> {
        let Layout { part, back, fine, .. } = self;
        let told = moments.iter().zip(&self.goes.parts).filter(|(_, parts)| parts[0] > 0.0).map(|(m, parts)| m.told(parts, part));
        let told = told.collect::<Option<Vec<_>>>()?;
        let [x0, y0, x1, y1] = self.shown();
        let by = (fine.0 as f64, fine.1 as f64);
        let from = (f64::from(x0) * by.0, f64::from(y0) * by.1);
        let whole = |(a, b): (usize, usize)| (a as u32, b as u32);
        // (How near it lies, from the middle of the first of these on.)
        let near = |(x, y): Point, across: f64, down: f64| -> Even { [back.at((x, y))[2], back.0[0][2] * across, back.0[1][2] * down].map(|v| v as f32) };
        let side = part.block.map(|k| (1usize << k) as f64);
        let middle = (from.0 + 0.5 * by.0, from.1 + 0.5 * by.1);
        let goes = if self.paint.softens() { self.goes_on(middle) } else { self.colours_go(middle) };
        let [at, across, down] = goes.unwrap_or([(0.0, 1.0), (0.0, 0.0), (0.0, 0.0)]);
        Some(Piece {
            at: (0, 0),
            size: (x1 - x0, y1 - y0),
            part: whole(part.size),
            fine: whole(*fine),
            skip: ((from.0 - part.left) as u32, (from.1 - part.top) as u32),
            moments: told,
            many: self.many,
            block: part.block.map(|k| k as u32),
            blocks: whole(part.blocks),
            edges: self.edges.clone(),
            shades: self.shades.clone(),
            soft: self.soft.map(|v| v as f32),
            near_blocks: near((part.left + 0.5 * side[0], part.top + 0.5 * side[1]), side[0], side[1]),
            near: near((from.0 + 0.5, from.1 + 0.5), 1.0, 1.0),
            halo: self.halo,
            over: self.over(),
            colours: self.paint.colours.map(|c| c.map(|v| v.clamp(0.0, 1.0))),
            way: [at.0, across.0 * by.0, down.0 * by.1].map(|v| v as f32),
            under: [at.1, across.1 * by.0, down.1 * by.1].map(|v| v as f32),
        })
    }
}

/// What takes the corners of a sketch's lines to the pixels worked on at one of its
/// moments: numbers as large as they need be for that, whatever they are.
struct Placing {
    x: [f32; 3],
    y: [f32; 3],
    at: [f32; 3],
    /// How deep what is cut off lies at the most.
    least: f32,
    /// Nothing of it lies there.
    whole: bool,
    /// It is seen from behind: its lines go round the other way.
    turned: bool,
}

impl Moment<'_> {
    fn placing(&self, (left, top): Point) -> (Plane, Placing) {
        // From where the middle of the box lies, for as many digits as there are.
        let plane = Plane { at: self.plane.seen(self.sketch.about), ..self.plane };
        let least = nearest(&plane);
        let whole = corners_of(&self.sketch.bounds).iter().all(|&p| plane.seen(p)[2] >= least);
        let by = 1.0 / plane.at[2].abs().max(least);
        let moved = |way: &Seen| [((way[0] - left * way[2]) * by) as f32, ((way[1] - top * way[2]) * by) as f32, (way[2] * by) as f32];
        let turned = {
            let [a, b, c] = [&plane.x, &plane.y, &plane.at];
            a[0] * (b[1] * c[2] - b[2] * c[1]) - a[1] * (b[0] * c[2] - b[2] * c[0]) + a[2] * (b[0] * c[1] - b[1] * c[0]) < 0.0
        };
        let placing = Placing { x: moved(&plane.x), y: moved(&plane.y), at: moved(&plane.at), least: (least * by) as f32, whole, turned };
        (plane, placing)
    }

    /// As the card is told of it, `parts` of it going into each of the ways it is told in how
    /// it goes in time.
    fn told(&self, parts: &[f32; GOES], part: &Part) -> Option<sketches::Moment> {
        let sketch = self.sketch;
        let (plane, Placing { x, y, at, whole, turned, .. }) = self.placing((part.left, part.top));
        if !(whole && sketch.once && sketch.ends.len() == sketch.cuts) {
            return None;
        }
        let lines = sketch.lines.get_or_init(|| Arc::new(Lines::of(&sketch.corners, &sketch.ends))).clone();
        // How far a step along the layer's x or y goes at the most: that is a number that
        // goes evenly, over the square of how deep it lies. And what lies left of all that is
        // worked on.
        let seen = corners_of(&sketch.bounds).map(|p| plane.seen(p));
        let deep = seen.iter().map(|p| p[2]).fold(f64::INFINITY, f64::min);
        let most = |of: &dyn Fn(&Seen) -> f64| seen.iter().map(of).fold(0.0, f64::max) / (deep * deep);
        let stretch = [0, 1].map(|k| [plane.x, plane.y].map(|step| most(&|p| (step[k] * p[2] - p[k] * step[2]).abs()) as f32));
        let left = seen.iter().map(|p| p[0] / p[2]).fold(f64::INFINITY, f64::min) - part.left;
        // (Right of an edge that goes up lies what is covered.)
        let ways = parts.map(|v| if turned { v } else { -v });
        Some(sketches::Moment { lines, place: [x[0], y[0], at[0], x[1], y[1], at[1], x[2], y[2], at[2]], ways, stretch, within: left > 0.01 })
    }
}

fn corners_of(b: &[f64; 4]) -> [Point; 4] {
    [(b[0], b[1]), (b[2], b[1]), (b[2], b[3]), (b[0], b[3])]
}

/// How many of the blocks' sides the faint shade's softness is at least.
const BLOCK: f64 = 1.6;

/// What of each pixel the outlines cover at up to eight moments: their mean added to
/// `sums`, and how it goes, for the faint shade, to `low`, by blocks.
fn cover(group: &[Moment], parts: &[[f32; GOES]], part: &Part, bench: &mut Bench, spans: &mut Spans, many: usize) {
    let (w, h) = part.size;
    let bands = h.div_ceil(ROWS);
    bench.bands.resize_with(bench.bands.len().max(bands), Band::default);
    bench.bands[..bands].iter_mut().for_each(Band::clear);
    // (What a block has of a pixel is a share of it.)
    let share = 1.0 / ((1usize << part.block[0]) << part.block[1]) as f32;
    let mut weights = [0.0f32; LANES];
    let mut goes = [[0.0f32; GOES]; LANES];
    let mut cut = false;
    for (lane, (m, part_of)) in group.iter().zip(parts).enumerate() {
        if part_of[0] <= 0.0 {
            continue;
        }
        (weights[lane], goes[lane]) = (part_of[0], part_of.map(|v| v * share));
        cut |= m.sketch.ends.len() > m.sketch.cuts;
        edges(m, lane, (part.left, part.top), (w, h), &mut bench.placed, &mut bench.bands[..bands]);
    }
    // (All nought, however long their rows were before: what is added up is taken out.)
    for cells in &mut bench.cells[..1 + usize::from(cut)] {
        cells.resize(cells.len().max((w + 2) * ROWS), [0.0; LANES]);
    }
    let Bench { bands: edges, cells, pile, sums, low, .. } = bench;
    let [cells, holes] = cells;
    at_best(#[inline(always)] || {
        for (n, band) in edges[..bands].iter().enumerate().filter(|(_, band)| band.within[0] <= band.within[1]) {
            let first = n * ROWS;
            let rows = ROWS.min(h - first);
            let pace = w + 2;
            let (fours, some) = band.edges.as_chunks::<4>();
            let (lanes, some_lanes) = band.lanes.as_chunks::<4>();
            if !cut {
                for (edges, lanes) in fours.iter().zip(lanes) {
                    go_together(edges, lanes, cells, pace, first, rows);
                }
            }
            let one_by_one: Vec<([f32; 4], u32)> = if cut { band.edges.iter().copied().zip(band.lanes.iter().copied()).collect() } else { some.iter().copied().zip(some_lanes.iter().copied()).collect() };
            go_through(&one_by_one, [&mut *cells, &mut *holes], pace, first, rows);
            go_through(&band.others, [&mut *cells, &mut *holes], pace, first, rows);
            // By fours of pixels, which those looked at together are.
            let from = band.within[0] as usize / RUN * RUN;
            let to = if band.open { w } else { (band.within[1] as usize + 2).next_multiple_of(RUN).min(w) };
            if from >= to {
                continue;
            }
            pile.clear();
            pile.resize(if many > 0 { part.blocks.0 } else { 0 }, [0.0; LANES]);
            for row in 0..rows {
                let y = first + row;
                let cells = &mut cells[row * pace..(row + 1) * pace];
                let holes = if cut { &mut holes[row * pace..(row + 1) * pace] } else { &mut [][..] };
                let span = &mut spans[y];
                *span = if span[0] < span[1] { [span[0].min(from), span[1].max(to)] } else { [from, to] };
                let mean = &mut sums.row_mut(y)[from..to];
                match (many > 0, cut) {
                    (false, false) => add_up::<false, false>(cells, holes, mean, pile, from, &weights, part.block[0]),
                    (false, true) => add_up::<false, true>(cells, holes, mean, pile, from, &weights, part.block[0]),
                    (true, false) => add_up::<true, false>(cells, holes, mean, pile, from, &weights, part.block[0]),
                    (true, true) => add_up::<true, true>(cells, holes, mean, pile, from, &weights, part.block[0]),
                }
                cells[w..].fill([0.0; LANES]);
                if cut {
                    holes[w..].fill([0.0; LANES]);
                }
                // How all of it goes that the blocks of these rows have of it.
                if many > 0 && (row + 1 == rows || (y + 1) % (1 << part.block[1]) == 0) {
                    let blocks = from >> part.block[0]..to.div_ceil(1 << part.block[0]);
                    let low = &mut low.row_mut(y >> part.block[1])[blocks.start * many..blocks.end * many];
                    let pile = &mut pile[blocks];
                    match many {
                        1 => tell::<1>(pile, low, &goes),
                        4 => tell::<4>(pile, low, &goes),
                        8 => tell::<8>(pile, low, &goes),
                        _ => tell::<GOES>(pile, low, &goes),
                    }
                }
            }
        }
    });
}

/// What of some blocks is covered at each of the moments, told by how that goes.
#[inline(always)]
fn tell<const MANY: usize>(pile: &mut [[f32; LANES]], low: &mut [f32], goes: &[[f32; GOES]; LANES]) {
    for (pile, low) in pile.iter_mut().zip(low.as_chunks_mut::<MANY>().0) {
        if MANY == 1 {
            low[0] += pile.iter().zip(goes).map(|(v, goes)| v * goes[0]).sum::<f32>();
        } else {
            for part in 0..MANY / 4 {
                let of = |k: usize| Four::all(pile[k]) * Four::read(goes[k][part * 4..part * 4 + 4].try_into().expect("four"));
                let all = ((of(0) + of(1)) + (of(2) + of(3))) + ((of(4) + of(5)) + (of(6) + of(7)));
                let low: &mut [f32; 4] = (&mut low[part * 4..part * 4 + 4]).try_into().expect("four");
                (Four::read(low) + all).put(low);
            }
        }
        *pile = [0.0; LANES];
    }
}

/// So many pixels of a row are looked at together for whether an edge goes through any.
const RUN: usize = 4;

/// Of one pixel, or one block, what there is at each of the moments, as two fours.
#[inline(always)]
fn fours(of: &[f32; LANES]) -> [Four; 2] {
    let (four, _) = of.as_chunks::<4>();
    [Four::read(&four[0]), Four::read(&four[1])]
}
#[inline(always)]
fn put_fours([a, b]: [Four; 2], to: &mut [f32; LANES]) {
    let (four, _) = to.as_chunks_mut::<4>();
    a.put(&mut four[0]);
    b.put(&mut four[1]);
}

/// A row added up from its left, from its pixel `from` on as far as `mean` goes: what is
/// covered of it at each of the moments, on their mean; and where the faint shade is to be
/// made, by blocks, of each moment by itself.
#[inline(always)]
fn add_up<const SHADED: bool, const CUT: bool>(
    cells: &mut [[f32; LANES]], holes: &mut [[f32; LANES]], mean: &mut [f32], pile: &mut [[f32; LANES]], from: usize, weights: &[f32; LANES], block: usize,
) {
    let to = from + mean.len();
    let cells = cells[from..to].as_chunks_mut::<RUN>().0;
    let mut holes = if CUT { holes[from..to].as_chunks_mut::<RUN>().0 } else { &mut [][..] }.iter_mut();
    let mean = mean.as_chunks_mut::<RUN>().0;
    let nought = Four::all(0.0);
    let weights = fours(weights);
    let (mut sum, mut out) = ([nought; 2], [nought; 2]);
    let none = |cells: &[[f32; LANES]; RUN]| {
        let [a, b, c, d] = cells.each_ref().map(|cell| { let [a, b] = fours(cell); a | b });
        is_nought(((a | b) | (c | d)).0)
    };
    // What is covered between two edges is the same all along: at each of the moments, and
    // on the mean.
    let (mut covered, mut all) = ([nought; 2], 0.0f32);
    let blocks = RUN >> block;
    for (k, (cells, mean)) in cells.iter_mut().zip(mean).enumerate() {
        let x = from + k * RUN;
        let hole = holes.next();
        if none(cells) && hole.as_ref().is_none_or(|hole| none(hole)) {
            if all > 0.0 {
                (Four::read(mean) + Four::all(all)).put(mean);
                if SHADED {
                    let share = Four::all((RUN / blocks.max(1)) as f32);
                    for pile in &mut pile[x >> block..(x >> block) + blocks.max(1)] {
                        let [a, b] = fours(pile);
                        put_fours([a + covered[0] * share, b + covered[1] * share], pile);
                    }
                }
            }
            continue;
        }
        let mut each = [nought; RUN];
        for i in 0..RUN {
            let cell = fours(&cells[i]);
            sum = [sum[0] + cell[0], sum[1] + cell[1]];
            covered = sum.map(Four::covered);
            if let Some(hole) = &hole {
                let cell = fours(&hole[i]);
                out = [out[0] + cell[0], out[1] + cell[1]];
                let less = out.map(|v| Four::all(1.0) - v.covered());
                covered = [covered[0] * less[0], covered[1] * less[1]];
            }
            each[i] = covered[0] * weights[0] + covered[1] * weights[1];
            if SHADED {
                let pile = &mut pile[(x + i) >> block];
                let [a, b] = fours(pile);
                put_fours([a + covered[0], b + covered[1]], pile);
            }
        }
        let [a, b, c, d] = each;
        let each = Four(sums_of(a.0, b.0, c.0, d.0));
        (Four::read(mean) + each).put(mean);
        let last = covered[0] * weights[0] + covered[1] * weights[1];
        let mut four = [0.0f32; 4];
        last.put(&mut four);
        all = (four[0] + four[1]) + (four[2] + four[3]);
        *cells = [[0.0; LANES]; RUN];
        if let Some(hole) = hole {
            *hole = [[0.0; LANES]; RUN];
        }
    }
}

/// The lines at one moment as the edges they are made of, each with the rows it crosses.
fn edges(m: &Moment, lane: usize, corner: Point, (w, h): (usize, usize), placed: &mut Vec<[f32; 2]>, bands: &mut [Band]) {
    let sketch = m.sketch;
    let (_, Placing { x, y, at, least, whole, turned }) = m.placing(corner);
    let (wide, tall) = (w as f32, h as f32);
    let mut add = |corners: &[[f32; 2]], lane: u32| {
        let Some((&(mut p), more)) = corners.split_first() else { return };
        for &q in more {
            let mut e = if turned { [q[0], q[1], p[0], p[1]] } else { [p[0], p[1], q[0], q[1]] };
            p = q;
            let (from, to) = if e[1] <= e[3] { (e[1], e[3]) } else { (e[3], e[1]) };
            if from >= to || to <= 0.0 || from >= tall {
                continue;
            }
            let (mut low, mut high) = if e[0] <= e[2] { (e[0], e[2]) } else { (e[2], e[0]) };
            if high <= 0.0 {
                // (All that lies right of it is all there is.)
                (e[0], e[2], low, high) = (0.0, 0.0, 0.0, 0.0);
            }
            let first = from.max(0.0) as usize / ROWS;
            let last = (to.min(tall).ceil() as usize - 1) / ROWS;
            for band in &mut bands[first..=last] {
                if low >= wide {
                    band.open = true;
                    band.within[1] = band.within[1].max(0.0);
                    continue;
                }
                band.within = [if low < band.within[0] { low.max(0.0) } else { band.within[0] }, if high > band.within[1] { high.min(wide) } else { band.within[1] }];
                if low >= 0.0 && high < wide {
                    band.edges.push(e);
                    band.lanes.push(lane);
                } else {
                    band.others.push((e, lane));
                }
            }
        }
    };
    if whole && sketch.ends.len() == sketch.cuts {
        placed.clear();
        placed.resize(sketch.corners.len(), [0.0; 2]);
        at_best(#[inline(always)] || {
            for (to, p) in placed.iter_mut().zip(&sketch.corners) {
                let deep = 1.0 / (p[0] * x[2] + p[1] * y[2] + at[2]);
                *to = [(p[0] * x[0] + p[1] * y[0] + at[0]) * deep, (p[0] * x[1] + p[1] * y[1] + at[1]) * deep];
            }
        });
        let mut from = 0;
        for &end in &sketch.ends {
            add(&placed[from..end as usize], lane as u32);
            from = end as usize;
        }
        return;
    }
    // Some of it comes behind the camera, or may: what does is cut off. Where a line ends
    // there it goes on to one place on that edge, and one that begins there comes from it:
    // as many do the one as the other, and so they close as before.
    let steep = (x[2] * x[2] + y[2] * y[2]).max(1e-30);
    let shut = {
        let far = (least - at[2]) / steep;
        [0, 1].map(|k| ((x[2] * x[k] + y[2] * y[k]) * far + at[k]) / least)
    };
    let mut from = 0;
    for (which, &end) in sketch.ends.iter().enumerate() {
        let lane = lane as u32 + if which >= sketch.cuts { LANES as u32 } else { 0 };
        let mut line = sketch.corners[from..end as usize].iter().map(|p| [0, 1, 2].map(|k| p[0] * x[k] + p[1] * y[k] + at[k]));
        from = end as usize;
        placed.clear();
        let Some(mut p) = line.next() else { continue };
        let put = |p: [f32; 3]| [p[0] / p[2], p[1] / p[2]];
        if p[2] >= least {
            placed.push(put(p));
        }
        for q in line {
            let edge = || {
                let t = (least - p[2]) / (q[2] - p[2]);
                [(p[0] + (q[0] - p[0]) * t) / least, (p[1] + (q[1] - p[1]) * t) / least]
            };
            match (p[2] >= least, q[2] >= least) {
                (true, true) => placed.push(put(q)),
                (true, false) => {
                    placed.extend([edge(), shut]);
                    add(placed, lane);
                    placed.clear();
                }
                (false, true) => placed.extend([shut, edge(), put(q)]),
                (false, false) => {}
            }
            p = q;
        }
        add(placed, lane);
    }
}

/// `from` spread along each of the lines, one after the other, into `to`. Where that has
/// anything then.
fn all_spread(from: &Grid, to: &mut Grid, spare: &mut Grid, lines: &[Spread], mut spans: Spans) -> Spans {
    to.set((from.wide, from.tall), from.room, from.n, false);
    let Some((first, more)) = lines.split_first() else {
        to.all.copy_from_slice(&from.all);
        return spans;
    };
    spread(from, to, first, &mut spans);
    if !more.is_empty() {
        spare.set((from.wide, from.tall), from.room, from.n, false);
    }
    for by in more {
        std::mem::swap(to, spare);
        spread(spare, to, by, &mut spans);
    }
    spans
}

/// Of each block how much of the faint shade there is on the mean of the moments, and how
/// much less of it shows, for the drawing going with it, than the means of both tell. The
/// latter is so only where the drawing is there at some of the moments and not at others:
/// how much of the block is so is the third, for each pixel to have its share by. Where the
/// pixels are that have any of it.
fn shine(layout: &Layout, soft: &[Grid], low: &Grid, shade: &mut Vec<Grid>, spare: &mut Grid, shone: &mut [Vec<f32>; 3], spans: &Spans) -> Spans {
    let (Layout { shades: levels, back, part, .. }, over) = (layout, layout.over());
    // Which of the blocks have anything in them.
    let side = 1usize << part.block[0];
    let blocks: Spans = spans
        .chunks(1 << part.block[1])
        .map(|rows| rows.iter().filter(|s| s[0] < s[1]).fold([usize::MAX, 0], |a, s| [a[0].min(s[0] / side), a[1].max(s[1].div_ceil(side))]))
        .map(|s| if s[0] < s[1] { s } else { [0, 0] })
        .collect();
    shade.resize_with(shade.len().max(levels.len()), Grid::default);
    let mut there: Spans = vec![[0, 0]; low.tall];
    for (level, made) in levels.iter().zip(&mut *shade) {
        there.iter_mut().zip(all_spread(low, made, spare, &level.by, blocks.clone())).for_each(|(all, own)| *all = both(*all, own));
    }
    let shade = &shade[..levels.len()];
    let (wide, tall) = (low.wide, low.tall);
    for all in &mut *shone {
        all.clear();
        all.resize(wide * tall, 0.0);
    }
    let [mean, less, some] = shone;
    if low.n > 1 {
        let soft = &soft[layout.edges.len() / 2];
        let by = 1.0 / ((side << part.block[1]) as f32);
        at_best(#[inline(always)] || {
            for (y, some) in some.chunks_exact_mut(wide).enumerate() {
                for row in y << part.block[1]..(y + 1) << part.block[1] {
                    let row = soft.row(row);
                    match part.block[0] {
                        0 => share::<1>(row, some, over, by),
                        1 => share::<2>(row, some, over, by),
                        2 => share::<4>(row, some, over, by),
                        3 => share::<8>(row, some, over, by),
                        4 => share::<16>(row, some, over, by),
                        _ => share::<32>(row, some, over, by),
                    }
                }
            }
        });
    }
    let steps = (side as f64, (1usize << part.block[1]) as f64);
    let near = |x: f64, y: usize| back.at((part.left + (x + 0.5) * steps.0, part.top + (y as f64 + 0.5) * steps.1))[2];
    at_best(#[inline(always)] || {
        for (y, (mean, less)) in mean.chunks_exact_mut(wide).zip(less.chunks_exact_mut(wide)).enumerate() {
            let start = near(0.0, y);
            let go = (levels.as_slice(), start, near(1.0, y) - start);
            let of = |k: usize| shade[k].row(y);
            match low.n {
                1 => lessened::<1>(low.row(y), of, go, mean, less),
                4 => lessened::<4>(low.row(y), of, go, mean, less),
                8 => lessened::<8>(low.row(y), of, go, mean, less),
                _ => lessened::<GOES>(low.row(y), of, go, mean, less),
            }
        }
    });
    // (A pixel is read from the blocks next to its own too.)
    let near = |y: usize| there.get(y).copied().unwrap_or_default();
    let of = |k: usize| both(near(k), both(near(k.wrapping_sub(1)), near(k + 1)));
    let pixels = |[a, b]: [usize; 2]| if a < b { [a.saturating_sub(1) * side, ((b + 1) * side).min(part.size.0)] } else { [0, 0] };
    (0..part.size.1).map(|y| pixels(of(y >> part.block[1]))).collect()
}

/// A row of blocks: how much of the faint shade there is on the mean, and how much less of
/// it shows. `go`: the levels it is made at, how near the row begins and how much nearer
/// each block is.
#[inline(always)]
fn lessened<'a, const N: usize>(covered: &[f32], shade: impl Fn(usize) -> &'a [f32], (levels, start, step): (&[Level], f64, f64), mean: &mut [f32], less: &mut [f32]) {
    let covered = covered.as_chunks::<N>().0.iter().zip(mean).zip(less);
    // (One after the other, as they come: the sum is the same whichever way they were made.)
    let sum = |all: [f32; N]| all[1..].iter().sum();
    if let [_] = levels {
        for (((c, mean), less), a) in covered.zip(shade(0).as_chunks::<N>().0) {
            *mean = a[0];
            *less = sum(std::array::from_fn(|i| c[i] * a[i]));
        }
        return;
    }
    for (x, ((c, mean), less)) in covered.enumerate() {
        let (k, t) = between(levels, start + step * x as f64);
        let (a, b) = (&shade(k).as_chunks::<N>().0[x], &shade(k + 1).as_chunks::<N>().0[x]);
        let all: [f32; N] = std::array::from_fn(|i| a[i] + (b[i] - a[i]) * t);
        *mean = all[0];
        *less = sum(std::array::from_fn(|i| c[i] * all[i]));
    }
}

/// How much of a pixel that is covered so much on the mean is so at some moments only.
#[inline(always)]
fn at_times(covered: f32, over: f32) -> f32 {
    covered * (1.0 - covered * over).max(0.0)
}

/// Of the blocks a row of pixels goes through, their share of that.
#[inline(always)]
fn share<const SIDE: usize>(row: &[f32], blocks: &mut [f32], over: f32, by: f32) {
    for (block, row) in blocks.iter_mut().zip(row.as_chunks::<SIDE>().0) {
        let mut sum = 0.0;
        for &v in row {
            sum += at_times(v, over);
        }
        *block += sum * by;
    }
}

/// Between which two of the levels something lies that comes to so much, and how far on the
/// way.
#[inline(always)]
fn between(levels: &[Level], at: f64) -> (usize, f32) {
    if levels.len() < 2 {
        return (0, 0.0);
    }
    let k = (1..levels.len() - 1).find(|&k| at < levels[k].at).unwrap_or(levels.len() - 1) - 1;
    let (a, b) = (levels[k].at, levels[k + 1].at);
    (k, ((at * at - a * a) / (b * b - a * a)).clamp(0.0, 1.0) as f32)
}

/// How much of the block before, of its own and of the next a place takes that lies so far
/// on in its own, 0 to 1: what is read so bends smoothly, and is as soft everywhere.
#[inline(always)]
fn three(t: f32) -> [f32; 3] {
    [0.5 * (1.0 - t) * (1.0 - t), 0.5 + t * (1.0 - t), 0.5 * t * t]
}

/// A row of what is told of blocks `SIDE` pixels wide read between their middles, for the
/// pixels of these of them.
#[inline(always)]
fn read_between<const SIDE: usize>(blocks: &[f32], into: &mut [f32], of: &std::ops::Range<usize>) {
    let by: [[f32; 3]; SIDE] = std::array::from_fn(|i| three((i as f32 + 0.5) / SIDE as f32));
    let last = blocks.len() - 1;
    for (k, into) in into.chunks_exact_mut(SIDE).enumerate().take(of.end).skip(of.start) {
        let (a, b, c) = (blocks[k.saturating_sub(1)], blocks[k], blocks[(k + 1).min(last)]);
        for i in 0..SIDE {
            into[i] = a * by[i][0] + b * by[i][1] + c * by[i][2];
        }
    }
}

/// Numbers from 0 to 255 to the nearest whole ones, as a pixel holds them.
#[inline(always)]
fn pixel(of: [f32; 4]) -> [u8; 4] {
    // SAFETY: they are between those: what they are made of was held within them.
    let [r, g, b, a] = of.map(|v| unsafe { (v + 0.5).to_int_unchecked::<i32>() } as u32);
    (r | g << 8 | b << 16 | a << 24).to_le_bytes()
}

/// The picture of it, as much as shows. `shows`: from where to where the rows worked on have
/// anything.
fn painted(layout: &Layout, soft: &[Grid], shone: &[Vec<f32>], shows: &Spans) -> Drawn {
    let &Layout { paint, edges: ref levels, ref back, ref part, fine, halo, .. } = layout;
    let by = (fine.0 as f64, fine.1 as f64);
    let [x0, y0, x1, y1] = layout.shown();
    let (across, tall) = ((x1 - x0) as usize, (y1 - y0) as usize);
    let mut picture = Pixmap::new(x1 - x0, y1 - y0).expect("a picture has a size");
    // (From here on in parts of the frame's pixels, but for the picture.)
    let wide = across * fine.0;
    let (skip, below) = ((f64::from(x0) * by.0 - part.left) as usize, (f64::from(y0) * by.1 - part.top) as usize);
    let straight = paint.colours[0];
    let mut covered = vec![0.0f32; wide];
    let mut squares = vec![0.0f32; if paint.softens() { wide } else { 0 }];
    let mut line = vec![0.0f32; part.blocks.0];
    let mut faint = [(); 3].map(|()| vec![0.0f32; part.size.0]);
    let over = layout.over();
    let data = picture.data_mut();
    let mut mean = vec![0.0f32; if fine == (1, 1) { 0 } else { across }];
    let share = 1.0 / (fine.0 * fine.1) as f32;
    at_best(#[inline(always)] || {
        for y in 0..tall * fine.1 {
            let row = below + y;
            // Nothing is made of what lies beside those; of the parts of a pixel all are read.
            let [from, to] = match shows[row] {
                _ if fine != (1, 1) => [0, wide],
                [from, to] => [from.clamp(skip, skip + wide) - skip, to.clamp(skip, skip + wide) - skip],
            };
            if from >= to {
                continue;
            }
            let covered = &mut covered[..];
            let own = &mut covered[from..to];
            let soft = |k: usize| &soft[k].row(row)[skip + from..skip + to];
            let first = (f64::from(x0) * by.0 + 0.5, f64::from(y0) * by.1 + y as f64 + 0.5);
            let [_, _, near] = back.at(first);
            let step = back.0[0][2];
            if levels.len() < 2 {
                own.copy_from_slice(soft(0));
            } else if let Some([(start, near), (along, step), _]) = layout.goes_on(first).filter(|_| !squares.is_empty()) {
                // How soft it is at each of them, squared: and of all the levels as much as that
                // is past the one before.
                let [start, near, along, step] = [start, near, along, step].map(|v| v as f32);
                let [least, more] = layout.soft.map(|v| v as f32);
                let squares = &mut squares[from..to];
                for (x, square) in squares.iter_mut().enumerate() {
                    let x = (from + x) as i32 as f32;
                    let near = near + step * x;
                    let at = least * near + more * (start + along * x).min(near).max(0.0);
                    *square = at * at;
                }
                own.copy_from_slice(soft(0));
                for (k, two) in levels.windows(2).enumerate() {
                    let [a, b] = [two[0].at * two[0].at, two[1].at * two[1].at];
                    let (low, by) = (a as f32, (1.0 / (b - a)) as f32);
                    for (((c, square), p), q) in own.iter_mut().zip(&*squares).zip(soft(k)).zip(soft(k + 1)) {
                        *c += (q - p) * ((square - low) * by).max(0.0).min(1.0);
                    }
                }
            } else {
                // Along the row it lies nearer and nearer, or farther: the stretches of it
                // between each two of the levels, as they come.
                let mut x = 0;
                while x < to {
                    let (k, _) = between(levels, near + step * x as f64);
                    let (a, b) = (levels[k].at, levels[k + 1].at);
                    let limit = if step > 0.0 && k + 2 < levels.len() { b } else if step < 0.0 && k > 0 { a } else { f64::NAN };
                    let end = if limit.is_nan() { wide } else { (((limit - near) / step).ceil().max(0.0) as usize).clamp(x + 1, wide) };
                    let (begin, stop) = (x.max(from), end.min(to));
                    if begin < stop {
                        let (p, q) = (&soft(k)[begin - from..stop - from], &soft(k + 1)[begin - from..stop - from]);
                        let by = (1.0 / (b * b - a * a)) as f32;
                        let (n0, dn, low) = ((near + step * x as f64) as f32, step as f32, (a * a) as f32);
                        for (i, ((c, p), q)) in own[begin - from..stop - from].iter_mut().zip(p).zip(q).enumerate() {
                            let n = n0 + dn * (begin - x + i) as i32 as f32;
                            *c = p + (q - p) * ((n * n - low) * by).max(0.0).min(1.0);
                        }
                    }
                    x = end;
                }
            }
            if halo > 0.0 {
                let high = 1usize << part.block[1];
                let k = row / high;
                let [a, b, c] = if high > 1 { three(((row % high) as f32 + 0.5) / high as f32) } else { [0.0, 1.0, 0.0] };
                // (The blocks these pixels are in, and those next to them.)
                let blocks = (skip + from) >> part.block[0]..(skip + to).div_ceil(1 << part.block[0]).min(part.blocks.0);
                let read = blocks.start.saturating_sub(1)..(blocks.end + 1).min(part.blocks.0);
                for (shone, faint) in shone.iter().zip(&mut faint) {
                    let row = |k: usize| &shone[k.min(part.blocks.1 - 1) * part.blocks.0..][read.clone()];
                    for (((v, before), here), after) in line[read.clone()].iter_mut().zip(row(k.saturating_sub(1))).zip(row(k)).zip(row(k + 1)) {
                        *v = before * a + here * b + after * c;
                    }
                    match part.block[0] {
                        0 => faint[blocks.clone()].copy_from_slice(&line[blocks.clone()]),
                        1 => read_between::<2>(&line, faint, &blocks),
                        2 => read_between::<4>(&line, faint, &blocks),
                        3 => read_between::<8>(&line, faint, &blocks),
                        4 => read_between::<16>(&line, faint, &blocks),
                        _ => read_between::<32>(&line, faint, &blocks),
                    }
                }
                let [mean, less, some] = faint.each_ref().map(|line| &line[skip + from..skip + to]);
                if shone.len() < 2 {
                    for (c, mean) in own.iter_mut().zip(mean) {
                        *c += halo * mean * (1.0 - *c * over).max(0.0);
                    }
                } else {
                    for (((c, mean), less), some) in own.iter_mut().zip(mean).zip(less).zip(some) {
                        let here = at_times(*c, over);
                        *c += halo * (mean * (1.0 - *c * over) - less * here / some.max(1e-4)).max(0.0);
                    }
                }
            }
            // The mean of a pixel's parts.
            let covered = if fine == (1, 1) {
                &*covered
            } else {
                if y % fine.1 == 0 {
                    mean.fill(0.0);
                }
                for (mean, own) in mean.iter_mut().zip(covered.chunks_exact(fine.0)) {
                    *mean += own.iter().sum::<f32>() * share;
                }
                if (y + 1) % fine.1 != 0 {
                    continue;
                }
                &mean
            };
            let to = to.min(across);
            let covered = &covered[from..to];
            let y = y / fine.1;
            let into = &mut data[y * across * 4..(y + 1) * across * 4].as_chunks_mut::<4>().0[from..to];
            let Some([(start, near), (along, step), _]) = layout.colours_go(((f64::from(x0) + 0.5) * by.0, (f64::from(y0) + y as f64 + 0.5) * by.1)) else {
                let by = [straight[0], straight[1], straight[2], 1.0].map(|c| c.clamp(0.0, 1.0) * straight[3].clamp(0.0, 1.0) * 255.0);
                for (p, c) in into.iter_mut().zip(covered) {
                    let c = c.max(0.0).min(1.0);
                    *p = pixel(by.map(|by| by * c));
                }
                continue;
            };
            let (start, along) = (start as f32, (along * by.0) as f32);
            let (n0, dn) = (near as f32, (step * by.0) as f32);
            let [a, b] = paint.colours.map(|c| c.map(|v| v.clamp(0.0, 1.0)));
            for (x, (p, c)) in into.iter_mut().zip(covered).enumerate() {
                let x = (from + x) as i32 as f32;
                let t = ((start + along * x) / (n0 + dn * x)).max(0.0).min(1.0);
                let c = c.max(0.0).min(1.0) * (a[3] + (b[3] - a[3]) * t) * 255.0;
                let of = |k: usize| (a[k] + (b[k] - a[k]) * t) * c;
                *p = pixel([of(0), of(1), of(2), c]);
            }
        }
    });
    Drawn { picture, at: (x0, y0) }
}
