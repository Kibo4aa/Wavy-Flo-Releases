//! An outline made of straight lines, filled a few rows of the frame at a time.
//!
//! Every moment of a shutter draws its shapes anew, each a strip of rows at a time
//! (places.rs), and tiny-skia is handed a path for every strip: copied to where it lies,
//! gone through from end to end, each line held to the strip or thrown away, the rest
//! made edges, sorted and walked down -- and what they cover goes pixel by pixel through
//! a row of functions made for sixteen at once. In a scene of four thousand such
//! drawings a frame that was a third of all there was to do.
//!
//! Here an outline is a list of lines from the start (`Lines`), and one that crosses no
//! quarter of a row is not looked at again. A strip looks through their tops and bottoms
//! alone and takes the few that come there. What a shape covers of a row is added up at
//! its two sides only: what lies between them is known to be whole.
//!
//! The pixels are tiny-skia's to the last bit. It crosses a pixel four times on its way
//! down and tells quarters of its width apart, and steps along a line in 65536ths. All
//! of that is done here as it is there (edge.rs, edge_builder.rs, scan/path.rs,
//! scan/path_aa.rs and pipeline/lowp.rs of its source), and the tests hold the two
//! against each other.
//!
//! But for one thing. Where a line leaves the picture tiny-skia cuts it and goes on from
//! there, its slope a hair another: a shape came out a step different here and there by
//! where its strips began, and so by how many processors a machine has. Here a line goes
//! on from its own end wherever it comes in, in whole numbers: any strip has the
//! pixels of the whole, on every machine.

use std::cell::Cell;

use tiny_skia::{BlendMode, FillRule, Mask, Paint, Path, PathBuilder, PixmapMut, Point, Rect, Shader, Transform as Sk};
use wavy_lanes::at_best;

use crate::Placed;

/// Further out than this, in pixels, a line is cut, and what lies out there goes along
/// that edge.
const FAR: f32 = 32768.0;
/// Pictures larger than this it draws a tile at a time.
const LARGEST: usize = 8191;
/// A pixel in the units an outline is held to, and a quarter of one.
const PIXEL: i32 = 256;

/// So many lines are gone past at once where none of them comes near.
const LOT: usize = 32;
/// Between one way round and the next: no place at all.
const NOWHERE: [i32; 2] = [i32::MAX; 2];

/// An outline that lies in the frame, made of straight lines: every way round closed.
#[derive(Clone, Default)]
pub(crate) struct Lines {
    /// The places gone through one after another, in 256ths of a pixel. A way round ends
    /// where it began, and after it comes `NOWHERE`.
    along: Vec<[i32; 2]>,
    /// From how far up to how far down each `LOT` of lines comes.
    lots: Vec<[i32; 2]>,
    /// The box round all of them, in pixels.
    reach: Option<[f32; 4]>,
}

/// Which quarter row's middle comes first after `y`, in 256ths of a pixel.
#[inline(always)]
fn quarter(y: i32) -> i32 {
    y.wrapping_add(32) >> 6
}

/// `v` pixels in whole 256ths, the nearest (`(v * 256.0).round()`): `v` less than `FAR`.
#[inline(always)]
fn whole(v: f32) -> i32 {
    let v = v * PIXEL as f32;
    // (Just less than a half: what is just less than a half off is not to be one more.)
    (v + 0.499_999_97_f32.copysign(v)) as i32
}

/// An outline gone along.
trait Along {
    /// Another way round begins here.
    fn begin(&mut self, x: f32, y: f32);
    fn to(&mut self, x: f32, y: f32);
    /// Back to where this one began.
    fn close(&mut self);
}

/// One that is nowhere far off.
struct Near {
    along: Vec<[i32; 2]>,
    /// Where this way round began, which of the places that is, and where it is now.
    first: [i32; 2],
    from: usize,
    at: [i32; 2],
}

impl Near {
    fn new(mut along: Vec<[i32; 2]>) -> Near {
        along.clear();
        Near { along, first: NOWHERE, from: 0, at: NOWHERE }
    }

    #[inline(always)]
    fn go(&mut self, p: [i32; 2]) {
        if p != self.at {
            self.along.push(p);
            self.at = p;
        }
    }

    /// The way round it is on done with.
    #[inline(always)]
    fn done(&mut self) {
        self.go(self.first);
        if self.along.len() > self.from + 1 {
            self.along.push(NOWHERE);
        } else {
            self.along.truncate(self.from);
        }
    }

    /// What was gone along, and the memory for the next one's.
    fn made(mut self) -> (Lines, Vec<[i32; 2]>) {
        if self.first != NOWHERE {
            self.done();
        }
        (Lines::along(&self.along), self.along)
    }

    #[inline(always)]
    fn start(&mut self, p: [i32; 2]) {
        if self.first != NOWHERE {
            self.done();
        }
        self.from = self.along.len();
        self.along.push(p);
        (self.first, self.at) = (p, p);
    }
}

impl Along for Near {
    #[inline(always)]
    fn begin(&mut self, x: f32, y: f32) {
        self.start([whole(x), whole(y)]);
    }

    #[inline(always)]
    fn to(&mut self, x: f32, y: f32) {
        self.go([whole(x), whole(y)]);
    }

    #[inline(always)]
    fn close(&mut self) {
        self.go(self.first);
    }
}

/// One that may be: what lies further out than `FAR` is put on that edge, which nothing
/// within goes by. Each line is cut there once, not where some picture ends.
struct Far {
    near: Near,
    /// Where it is, in pixels, and where this way round began.
    at: [f64; 2],
    first: [f64; 2],
    /// Some of it lies nowhere.
    lost: bool,
}

impl Far {
    const MOST: f64 = FAR as f64 - 1.0;

    fn new(along: Vec<[i32; 2]>) -> Far {
        Far { near: Near::new(along), at: [0.0; 2], first: [0.0; 2], lost: false }
    }

    fn brought(p: [f64; 2]) -> [i32; 2] {
        p.map(|v| (v.clamp(-Far::MOST, Far::MOST) * f64::from(PIXEL)).round() as i32)
    }

    /// The way round it is on done with: the line back to where it began is cut as any is.
    fn done(&mut self) {
        if self.at != self.first {
            self.go(self.first);
        }
    }

    fn start(&mut self, p: [f64; 2]) {
        self.done();
        self.lost |= !p.iter().all(|v| v.is_finite());
        self.near.start(Far::brought(p));
        (self.at, self.first) = (p, p);
    }

    fn go(&mut self, q: [f64; 2]) {
        self.lost |= !q.iter().all(|v| v.is_finite());
        if self.lost {
            return;
        }
        let p = self.at;
        let way = [q[0] - p[0], q[1] - p[1]];
        let mut crosses = [2.0; 4];
        for (k, t) in crosses.iter_mut().enumerate() {
            let edge = if k % 2 == 0 { Far::MOST } else { -Far::MOST };
            let at = (edge - p[k / 2]) / way[k / 2];
            if at > 0.0 && at < 1.0 {
                *t = at;
            }
        }
        crosses.sort_by(f64::total_cmp);
        for t in crosses.into_iter().filter(|&t| t < 1.0) {
            self.near.go(Far::brought([p[0] + way[0] * t, p[1] + way[1] * t]));
        }
        self.near.go(Far::brought(q));
        self.at = q;
    }

    /// None where some of it lies nowhere: no path can be made of that either.
    fn made(mut self) -> Option<Lines> {
        self.done();
        let (made, along) = self.near.made();
        ALONG.set(along);
        (!self.lost).then_some(made)
    }
}

impl Along for Far {
    fn begin(&mut self, x: f32, y: f32) {
        self.start([f64::from(x), f64::from(y)]);
    }

    fn to(&mut self, x: f32, y: f32) {
        self.go([f64::from(x), f64::from(y)]);
    }

    fn close(&mut self) {
        self.done();
    }
}

impl Lines {
    fn along(along: &[[i32; 2]]) -> Lines {
        let many = along.len().saturating_sub(1).div_ceil(LOT);
        let mut lots = Vec::with_capacity(many);
        let mut across = [i32::MAX, i32::MIN];
        for lot in 0..many {
            let along = &along[lot * LOT..];
            let along = &along[..along.len().min(LOT + 1)];
            let (mut least, mut most) = ([i32::MAX; 2], [i32::MIN; 2]);
            for p in along {
                // (That there is none is told by both of its numbers.)
                let last = if p[1] == i32::MAX { [i32::MIN; 2] } else { *p };
                least = [least[0].min(p[0]), least[1].min(p[1])];
                most = [most[0].max(last[0]), most[1].max(last[1])];
            }
            across = [across[0].min(least[0]), across[1].max(most[0])];
            lots.push([least[1], most[1]]);
        }
        let down = lots.iter().fold([i32::MAX, i32::MIN], |d, lot| [d[0].min(lot[0]), d[1].max(lot[1])]);
        let reach = (many > 0).then(|| [across[0], down[0], across[1], down[1]].map(|v| v as f32 / PIXEL as f32));
        Lines { along: along.to_vec(), lots, reach }
    }

    /// Of lines somewhere else, each put here by `put`, in pixels: those that follow one
    /// another a way round. None where some come to lie nowhere, or there are none.
    pub(crate) fn placed(lines: &[[f32; 4]], put: impl Fn(f32, f32) -> [f64; 2]) -> Option<Lines> {
        let held = |x: f32, y: f32| put(x, y).map(|v| (v * f64::from(PIXEL)).round());
        // (Each place is put once: a line begins where the last one ended.)
        let mut last = None;
        let mut places = Vec::with_capacity(lines.len() + 1);
        for &[x0, y0, x1, y1] in lines {
            if last != Some([x0, y0]) {
                places.push((true, held(x0, y0)));
            }
            places.push((false, held(x1, y1)));
            last = Some([x1, y1]);
        }
        if places.is_empty() || !places.iter().all(|(_, p)| p.iter().all(|v| v.is_finite())) {
            return None;
        }
        if places.iter().all(|(_, p)| p.iter().all(|v| v.abs() < f64::from(FAR * PIXEL as f32))) {
            let mut near = Near::new(ALONG.take());
            for (begins, p) in places {
                let p = p.map(|v| v as i32);
                if begins { near.start(p) } else { near.go(p) }
            }
            let (made, along) = near.made();
            ALONG.set(along);
            return Some(made);
        }
        let mut far = Far::new(ALONG.take());
        for (begins, p) in places {
            let p = p.map(|v| v / f64::from(PIXEL));
            if begins { far.start(p) } else { far.go(p) }
        }
        far.made()
    }

    /// The box they lie in.
    pub(crate) fn reach(&self) -> Option<Rect> {
        self.reach.and_then(|r| Rect::from_ltrb(r[0], r[1], r[2], r[3]))
    }

    /// Each line, its first end and its second, in pixels.
    pub(crate) fn each(&self) -> impl Iterator<Item = [f32; 4]> + '_ {
        let near = self.along.windows(2).filter(|w| w[0] != NOWHERE && w[1] != NOWHERE);
        near.map(|w| [w[0][0], w[0][1], w[1][0], w[1][1]].map(|v| v as f32 / PIXEL as f32))
    }

    /// What tiny-skia is to be given of it for rows `top` to `bottom` of the frame.
    /// None where it does not come there.
    fn path(&self, top: f32, bottom: f32) -> Option<Path> {
        // (Well clear of them, however a place is rounded on its way there. What lies
        // all above them, or all below, crosses none: gone past in one line.)
        let (top, bottom) = (top - 1.0, bottom + 1.0);
        let many = self.along.len() + 2;
        let mut path = PathBuilder::with_capacity(many, many);
        let mut at: Option<[f32; 2]> = None;
        for [x0, y0, x1, y1] in self.each() {
            if at != Some([x0, y0]) {
                if at.is_some() {
                    path.close();
                }
                path.move_to(x0, y0);
            }
            let past = |y: f32, y1: f32| y < top && y1 < top || y > bottom && y1 > bottom;
            if !past(y0, y1) {
                path.line_to(x0, y0);
                path.line_to(x1, y1);
            }
            at = Some([x1, y1]);
        }
        if at.is_some() {
            path.close();
        }
        path.finish()
    }

    /// Whether it comes near rows `top` to `bottom` of the frame at all.
    fn comes(&self, top: i32, bottom: i32) -> bool {
        self.reach.is_some_and(|r| r[1] < bottom as f32 && r[3] > top as f32)
    }
}

/// `path` put through `t` as lines, its curves cut fine enough: the same places as
/// `bands::device_lines` has, a path of the same for tiny-skia to draw.
pub(crate) fn lines_of(path: &Path, t: Sk) -> Option<Lines> {
    let mut points = POINTS.take();
    points.clear();
    points.extend_from_slice(path.points());
    t.map_points(&mut points);
    let lines = of_points(path, &points);
    POINTS.set(points);
    lines
}

/// The same of one put through a plane seen in space (`text::through`, then its view).
pub(crate) fn lines_through(path: &Path, place: &Placed) -> Option<Lines> {
    if place.is_affine() {
        return lines_of(path, place.affine());
    }
    // (A curve its own points do not tell there goes in parts.)
    if !crate::perspective::tells(path, place) {
        let (path, view) = crate::text::through(path, place)?;
        return lines_of(&path, view);
    }
    let mut points = POINTS.take();
    points.clear();
    points.extend_from_slice(path.points());
    let w = place.world;
    let ([a, b, c], [d, e, f], [g, h, i]) = ([w.m11(), w.m21(), w.dx()], [w.m12(), w.m22(), w.dy()], [w.m13(), w.m23(), w.m33()]);
    at_best(
        #[inline(always)]
        || {
            // (As `Transform::map` has it.)
            for p in &mut points {
                let (x, y) = (f64::from(p.x), f64::from(p.y));
                let ahead = 1.0 / (g * x + h * y + i);
                (p.x, p.y) = (((a * x + b * y + c) * ahead) as f32, ((d * x + e * y + f) * ahead) as f32);
            }
        },
    );
    // (Some of it nowhere: no path is made of that.)
    let sum = points.iter().fold(0.0f32, |s, p| s + (p.x - p.x) + (p.y - p.y));
    let lines = if sum == 0.0 {
        place.view.map_points(&mut points);
        of_points(path, &points)
    } else {
        None
    };
    POINTS.set(points);
    lines
}

/// A path as lines, its places lying where `points` says.
fn of_points(path: &Path, points: &[Point]) -> Option<Lines> {
    // (A place cut from a curve lies between those that make it, or a hair past them. One
    // that is nowhere is not less than anything.)
    let most = FAR - 1.0;
    if points.iter().fold(true, |near, p| near & (p.x.abs() < most) & (p.y.abs() < most)) {
        let mut near = Near::new(ALONG.take());
        near.along.reserve(points.len() + 8);
        gone(path, points, &mut near);
        let (made, along) = near.made();
        ALONG.set(along);
        return Some(made);
    }
    let mut far = Far::new(ALONG.take());
    gone(path, points, &mut far);
    far.made()
}

/// Goes along a path, its places where `points` says.
#[inline(always)]
fn gone(path: &Path, points: &[Point], onto: &mut impl Along) {
    use tiny_skia_path::PathVerb;
    // A quadratic no more bent than this is one line (`bands::quad`'s count is one).
    const STRAIGHT: f32 = 3.9 * crate::bands::TOLERANCE;
    let (mut start, mut last) = (Point::zero(), Point::zero());
    let mut left = points;
    for verb in path.verbs() {
        match verb {
            PathVerb::Move => {
                let [p, rest @ ..] = left else { return };
                left = rest;
                onto.begin(p.x, p.y);
                (start, last) = (*p, *p);
            }
            PathVerb::Line => {
                let [p, rest @ ..] = left else { return };
                left = rest;
                onto.to(p.x, p.y);
                last = *p;
            }
            PathVerb::Quad => {
                let [c, p, rest @ ..] = left else { return };
                left = rest;
                if (last.x - 2.0 * c.x + p.x).abs() + (last.y - 2.0 * c.y + p.y).abs() < STRAIGHT {
                    onto.to(p.x, p.y);
                } else {
                    crate::bands::quad(last, *c, *p, |x, y| onto.to(x, y));
                }
                last = *p;
            }
            PathVerb::Cubic => {
                let [c1, c2, p, rest @ ..] = left else { return };
                left = rest;
                crate::bands::cubic([last, *c1, *c2, *p], |x, y| onto.to(x, y));
                last = *p;
            }
            PathVerb::Close => {
                onto.close();
                last = start;
            }
        }
    }
}

thread_local! {
    /// The memory an outline's places are put where they lie in, for the next one's.
    static POINTS: Cell<Vec<Point>> = const { Cell::new(Vec::new()) };
    /// The memory it is gone along in.
    static ALONG: Cell<Vec<[i32; 2]>> = const { Cell::new(Vec::new()) };
    /// And what a strip of rows is worked out in.
    static BENCH: Cell<Option<Box<Bench>>> = const { Cell::new(None) };
}

/// A line on its way down a picture: where it crosses the quarter row it is at, how far
/// it goes aside to the next, both in 65536ths of a quarter pixel; the first and the
/// last quarter row it crosses; and which way it goes.
#[derive(Clone, Copy)]
struct Edge {
    x: i32,
    aside: i32,
    first: i32,
    last: i32,
    way: i32,
}

/// `a` of `b` in 65536ths, held to what the numbers can say.
#[inline(always)]
fn part(a: i32, b: i32) -> i32 {
    if i16::try_from(a).is_ok() {
        return (a << 16) / b;
    }
    ((i64::from(a) << 16) / i64::from(b)).clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32
}

impl Edge {
    /// Of a line in 256ths of a pixel; None where it crosses no quarter row's middle.
    #[inline(always)]
    fn of([x0, y0, x1, y1]: [i32; 4]) -> Option<Edge> {
        let (x0, y0, x1, y1, way) = if y0 > y1 { (x1, y1, x0, y0, -1) } else { (x0, y0, x1, y1, 1) };
        let (first, end) = (quarter(y0), quarter(y1));
        if first == end {
            return None;
        }
        let aside = part(x1 - x0, y1 - y0);
        let down = (first << 6) + 32 - y0;
        let x = x0 + ((i64::from(aside) * i64::from(down)) >> 16) as i32;
        Some(Edge { x: x.wrapping_shl(10), aside, first, last: end - 1, way })
    }

    /// The part of it a picture `rows` quarter rows tall has: come down to the first of
    /// them as it goes, step by step (what goes round on the way there comes back).
    #[inline(always)]
    fn held(mut self, rows: i32) -> Option<Edge> {
        if self.first < 0 {
            self.x = self.x.wrapping_sub(self.aside.wrapping_mul(self.first));
            self.first = 0;
        }
        self.last = self.last.min(rows - 1);
        (self.first <= self.last).then_some(self)
    }
}

/// Beside a picture as large as is drawn here on either side of its left edge: further
/// out a line is taken to lie there.
const SIDE: i64 = LARGEST as i64 * 4 << 16;

/// So many quarter rows a line goes down before its place is worked out anew: how much its
/// slope is rounded by adds up on the way, here to an eighth of a quarter pixel. (From its
/// own end on, wherever a picture begins; no frame drawn is that tall.)
const TALL: i32 = 8192;

/// The edges of a line that goes past a side of the picture, `rows` quarter rows tall, or
/// that is a very tall one.
#[cold]
#[inline(never)]
fn past_a_side(edges: &mut Vec<Edge>, [x0, y0, x1, y1]: [i32; 4], rows: i32) {
    let (x0, y0, x1, y1, way) = if y0 > y1 { (x1, y1, x0, y0, -1) } else { (x0, y0, x1, y1, 1) };
    let first = quarter(y0);
    let (mut q, end) = (first.max(0), quarter(y1).min(rows));
    if q >= end {
        return;
    }
    // As `Edge::of` has it of one no picture is too small for; of a longer one, that hardly
    // goes down at all, as it is.
    let (across, down) = (x1 - x0, y1 - y0);
    let aside = if across.abs() <= LARGEST as i32 * PIXEL { i64::from(part(across, down)) } else { (i64::from(across) << 16) / i64::from(down) };
    while q < end {
        let from = q - (q - first) % TALL;
        let gone = i64::from((from << 6) + 32 - y0);
        let gone = if from == first { ((aside * gone) >> 16) << 10 } else { ((i64::from(across) * gone) << 10) / i64::from(down) };
        let at = |q: i32| (i64::from(x0) << 10) + gone + aside * i64::from(q - from);
        let beyond = |q: i32| i32::from(at(q) > SIDE) - i32::from(at(q) < -SIDE);
        // It goes one way only: past one side, between them, past the other.
        let end = end.min(from + TALL);
        while q < end {
            let where_it_is = beyond(q);
            let (mut next, mut far) = (q + 1, end);
            while next < far {
                let middle = next + (far - next) / 2;
                if beyond(middle) == where_it_is { next = middle + 1 } else { far = middle }
            }
            // (Between them it is right however it goes round: each step's place can be told.)
            let aside = if where_it_is == 0 && next > q + 1 { aside as i32 } else { 0 };
            put(edges, Edge { x: at(q).clamp(-SIDE, SIDE) as i32, aside, first: q, last: next - 1, way });
            q = next;
        }
    }
}

/// One more edge. One straight down is joined to the last where that goes straight down
/// at the same place: they are one, or undo each other.
#[inline(always)]
fn put(edges: &mut Vec<Edge>, edge: Edge) {
    if edge.aside == 0 {
        if let Some(last) = edges.last_mut().filter(|last| last.aside == 0 && last.x == edge.x) {
            if edge.way == last.way {
                if edge.last + 1 == last.first {
                    last.first = edge.first;
                    return;
                }
                if edge.first == last.last + 1 {
                    last.last = edge.last;
                    return;
                }
            } else if edge.first == last.first {
                if edge.last == last.last {
                    edges.pop();
                } else if edge.last < last.last {
                    last.first = edge.last + 1;
                } else {
                    (last.first, last.last, last.way) = (last.last + 1, edge.last, edge.way);
                }
                return;
            } else if edge.last == last.last {
                if edge.first > last.first {
                    last.last = edge.first - 1;
                } else {
                    (last.last, last.first, last.way) = (last.first - 1, edge.first, edge.way);
                }
                return;
            }
        }
    }
    edges.push(edge);
}

/// None of the edges.
const NONE: u32 = u32::MAX;

/// What a strip of rows is worked out in.
#[derive(Default)]
struct Bench {
    edges: Vec<Edge>,
    /// The first edge that begins at each quarter row, and after each edge the next.
    begin: Vec<u32>,
    next: Vec<u32>,
    /// Those that cross the quarter row gone through, from left to right.
    live: Vec<Edge>,
    /// From where to where a row is covered, in quarter pixels, and in which of its
    /// quarters.
    spans: Vec<[i32; 3]>,
    /// So much of each pixel of a row, of 255. Nought between rows.
    cover: Vec<u8>,
    /// The outline's own cover of a strip, for a stroke inside or outside it.
    mask: Vec<u8>,
    /// A row of a gradient's colours, and of which row each few of them are.
    colours: Vec<u32>,
    made: Vec<u32>,
}

/// What is painted with what is covered.
trait Onto {
    /// The box of the picture nothing goes past, before anything else: its first and
    /// last column, its first and last row.
    fn within(&mut self, _across: [usize; 2], _down: [usize; 2]) {}
    /// Pixels from column `x` of row `y` on, so much of each, of 255.
    fn partly(&mut self, y: usize, x: usize, cover: &[u8]);
    /// `n` of them, all of each.
    fn wholly(&mut self, y: usize, x: usize, n: usize);
}

/// So many whole pixels between a row's two sides are worth going past.
const WORTH: i32 = 12;
/// How far past its end the cover of a row may be touched, by nought.
const PAST: usize = 16;

/// `v` more on `n` bytes from `at` on; it may touch `PAST` more, and leaves them.
#[inline(always)]
fn more(cover: &mut [u8], at: usize, n: usize, v: u8) {
    // Every byte on, then every one off: read from where as many as wanted are on.
    const ON: [u8; 32] = [255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
    let cover = &mut cover[at..at + n + PAST];
    let mut lots = cover.chunks_exact_mut(16);
    let mut left = n;
    while left >= 16 {
        let lot: &mut [u8; 16] = lots.next().expect("as many as it holds").try_into().expect("sixteen");
        for c in lot {
            *c = c.saturating_add(v);
        }
        left -= 16;
    }
    if left > 0 {
        let lot: &mut [u8; 16] = lots.next().expect("some past its end").try_into().expect("sixteen");
        let on: &[u8; 16] = ON[16 - left..32 - left].try_into().expect("sixteen");
        for (c, on) in lot.iter_mut().zip(on) {
            *c = c.saturating_add(v & on);
        }
    }
}

/// What a quarter row covers from `l` to `r`, quarters of a pixel, added; but for the
/// pixels from `skip.0` to `skip.1`, which are known to be whole.
#[inline(always)]
fn covered(cover: &mut [u8], [l, r, quarter]: [i32; 3], skip: (i32, i32)) {
    let (first, last) = (l >> 2, r >> 2);
    let (from, to) = (l & 3, r & 3);
    if first == last {
        cover[first as usize] = cover[first as usize].saturating_add(((to - from) * 16) as u8);
        return;
    }
    if from != 0 {
        cover[first as usize] = cover[first as usize].saturating_add(((4 - from) * 16) as u8);
    }
    if to != 0 {
        cover[last as usize] = cover[last as usize].saturating_add((to * 16) as u8);
    }
    let first = first + i32::from(from != 0);
    // (Four quarters are 255 and not 256: the last gives one less.)
    let whole = 64 - u8::from(quarter == 3);
    if skip.0 >= skip.1 {
        if last > first {
            more(cover, first as usize, (last - first) as usize, whole);
        }
        return;
    }
    if skip.0 > first {
        more(cover, first as usize, (skip.0 - first) as usize, whole);
    }
    if last > skip.1 {
        more(cover, skip.1 as usize, (last - skip.1) as usize, whole);
    }
}

/// A row of pixels painted: `spans` what its four quarters cover, from the first down
/// and each from left to right.
#[inline(always)]
fn row(y: usize, spans: &[[i32; 3]], cover: &mut [u8], onto: &mut impl Onto) {
    let mut some = |cover: &mut [u8], from: i32, to: i32| {
        if to > from {
            let part = &mut cover[from as usize..to as usize];
            onto.partly(y, from as usize, part);
            part.fill(0);
        }
    };
    let each = spans.len() / 4;
    // Each quarter covers as many places as the others: the first of each go together,
    // and the second, and so on.
    if spans.len() % 4 == 0 && (each == 1 && spans[0][2] == 0 && spans[1][2] == 1 && spans[2][2] == 2 || each > 1 && spans.iter().enumerate().all(|(k, s)| s[2] as usize == k / each)) {
        // What is whole of each: from the last beginning to the first end.
        let whole = |k: usize| {
            let four = [spans[k], spans[each + k], spans[2 * each + k], spans[3 * each + k]];
            let from = four.iter().map(|s| (s[0] + 3) >> 2).max().unwrap_or(0);
            let to = four.iter().map(|s| s[1] >> 2).min().unwrap_or(0);
            let skip = if to - from >= WORTH { (from, to) } else { (0, 0) };
            let first = four.iter().map(|s| s[0] >> 2).min().unwrap_or(0);
            let last = four.iter().map(|s| (s[1] + 3) >> 2).max().unwrap_or(0);
            (four, skip, first, last)
        };
        if each == 1 {
            let (four, skip, first, last) = whole(0);
            four.iter().for_each(|s| covered(cover, *s, skip));
            if skip.0 >= skip.1 {
                return some(cover, first, last);
            }
            some(cover, first, skip.0);
            some(cover, skip.1, last);
            onto.wholly(y, skip.0 as usize, (skip.1 - skip.0) as usize);
            return;
        }
        for k in 0..each {
            let (four, skip, ..) = whole(k);
            four.iter().for_each(|s| covered(cover, *s, skip));
        }
        // (Two may meet in a pixel: it is painted once, with what both cover.)
        let mut done = 0;
        for k in 0..each {
            let (_, skip, first, last) = whole(k);
            let first = first.max(done);
            if skip.0 >= skip.1 {
                some(cover, first, last);
            } else {
                some(cover, first, skip.0);
                some(cover, skip.1, last);
            }
            done = done.max(last);
        }
        for k in 0..each {
            let (_, skip, ..) = whole(k);
            if skip.0 < skip.1 {
                onto.wholly(y, skip.0 as usize, (skip.1 - skip.0) as usize);
            }
        }
        return;
    }
    let (mut first, mut last) = (i32::MAX, 0);
    for s in spans {
        covered(cover, *s, (0, 0));
        (first, last) = (first.min(s[0] >> 2), last.max((s[1] + 3) >> 2));
    }
    some(cover, first, last);
}

impl Bench {
    /// What `lines` covers of a picture `w` x `h` whose top left is at frame pixel
    /// (left, top), handed to `onto` from the top down.
    #[inline(always)]
    fn walk(&mut self, lines: &Lines, (left, top): (i32, i32), (w, h): (usize, usize), rule: FillRule, onto: &mut impl Onto) {
        let (up, down) = (top * PIXEL, (top + h as i32) * PIXEL);
        self.edges.clear();
        let right = w as i32 * PIXEL;
        let left = left * PIXEL;
        let rows = h as i32 * 4;
        for (k, lot) in lines.lots.iter().enumerate() {
            if lot[0] >= down || lot[1] <= up {
                continue;
            }
            let along = &lines.along[k * LOT..];
            let along = &along[..along.len().min(LOT + 1)];
            let mut near = 0u32;
            for (k, (p, q)) in along.iter().zip(&along[1..]).enumerate() {
                // (One that crosses the middle of no quarter row covers nothing.)
                let (t, b) = (p[1].min(q[1]), p[1].max(q[1]));
                near |= u32::from((t < down) & (b > up) & (b != i32::MAX) & (quarter(t) != quarter(b))) << k;
            }
            while near != 0 {
                let k = near.trailing_zeros() as usize;
                near &= near - 1;
                let (p, q) = (along[k], along[k + 1]);
                let at = [p[0] - left, p[1] - up, q[0] - left, q[1] - up];
                if at[0].min(at[2]) >= 0 && at[0].max(at[2]) <= right && (at[3] - at[1]).abs() < TALL << 6 {
                    if let Some(edge) = Edge::of(at).and_then(|edge| edge.held(rows)) {
                        put(&mut self.edges, edge);
                    }
                } else {
                    past_a_side(&mut self.edges, at, rows);
                }
            }
        }
        if self.edges.len() < 2 {
            return;
        }
        self.begin.clear();
        self.begin.resize(h * 4, NONE);
        self.next.clear();
        self.next.resize(self.edges.len(), NONE);
        let (mut first, mut last) = (i32::MAX, 0);
        let mut across = [i32::MAX, i32::MIN];
        for (k, edge) in self.edges.iter().enumerate().rev() {
            self.next[k] = std::mem::replace(&mut self.begin[edge.first as usize], k as u32);
            (first, last) = (first.min(edge.first), last.max(edge.last));
            let end = edge.x.wrapping_add(edge.aside.wrapping_mul(edge.last - edge.first));
            across = [across[0].min(edge.x).min(end), across[1].max(edge.x).max(end)];
        }
        if self.cover.len() < w + 1 + PAST {
            self.cover.resize(w + 1 + PAST, 0);
        }
        let columns = [(across[0] >> 18).clamp(0, w as i32) as usize, ((across[1] >> 18) + 2).clamp(0, w as i32) as usize];
        onto.within(columns, [first as usize / 4, last as usize / 4 + 1]);
        let inside = |w: i32| if rule == FillRule::EvenOdd { w & 1 != 0 } else { w != 0 };
        self.live.clear();
        self.spans.clear();
        let wide = w as i32 * 4;
        for q in first..=last {
            self.come(q);
            let mut round = 0;
            let mut start = 0;
            let mut kept = 0;
            for k in 0..self.live.len() {
                let mut edge = self.live[k];
                // (What lies beside the picture lies along its side.)
                let x = (edge.x.wrapping_add(0x8000) >> 16).clamp(0, wide);
                if !inside(round) {
                    start = x;
                }
                round += edge.way;
                if !inside(round) && x != start {
                    self.spans.push([start, x, q & 3]);
                }
                if edge.last == q {
                    continue;
                }
                edge.x = edge.x.wrapping_add(edge.aside);
                // (In order again: hardly ever is one not.)
                let mut at = kept;
                while at > 0 && self.live[at - 1].x > edge.x {
                    self.live[at] = self.live[at - 1];
                    at -= 1;
                }
                self.live[at] = edge;
                kept += 1;
            }
            self.live.truncate(kept);
            if inside(round) && wide != start {
                self.spans.push([start, wide, q & 3]);
            }
            if (q & 3 == 3 || q == last) && !self.spans.is_empty() {
                row(q as usize / 4, &self.spans, &mut self.cover, onto);
                self.spans.clear();
            }
        }
    }

    /// Those that begin at quarter row `q`, among those that cross it already.
    #[inline(always)]
    fn come(&mut self, q: i32) {
        let mut k = self.begin[q as usize];
        if k == NONE {
            return;
        }
        // From left to right, and as they came where they begin at the same place.
        let old = self.live.len();
        while k != NONE {
            let edge = self.edges[k as usize];
            self.live.push(edge);
            let mut at = self.live.len() - 1;
            while at > old && self.live[at - 1].x > edge.x {
                self.live[at] = self.live[at - 1];
                at -= 1;
            }
            self.live[at] = edge;
            k = self.next[k as usize];
        }
        if old == 0 || self.live[old - 1].x <= self.live[old].x {
            return;
        }
        // Among the others: the first after all that are no further right than it, the
        // ones after it each before all that are no further left.
        let first = self.live[old].x;
        let mut at = (0..old - 1).rev().find(|&k| self.live[k].x <= first).map_or(0, |k| k + 1);
        for new in old..self.live.len() {
            let edge = self.live[new];
            while at < new && self.live[at].x < edge.x {
                at += 1;
            }
            self.live.copy_within(at..new, at + 1);
            self.live[at] = edge;
            at += 1;
        }
    }
}

/// A pixel's four bytes, each with room above it.
#[inline(always)]
fn apart(p: u32) -> u64 {
    let p = u64::from(p);
    let p = (p | p << 16) & 0x0000_FFFF_0000_FFFF;
    (p | p << 8) & 0x00FF_00FF_00FF_00FF
}

/// And back.
#[inline(always)]
fn together(p: u64) -> u32 {
    let p = (p | p >> 8) & 0x0000_FFFF_0000_FFFF;
    (p | p >> 16) as u32
}

/// Each of the four divided by 255, as tiny-skia does.
#[inline(always)]
fn div255(p: u64) -> u64 {
    ((p + 0x00FF_00FF_00FF_00FF) >> 8) & 0x00FF_00FF_00FF_00FF
}

/// Colour `s`, `c` of 255 of it, on what lies there; it hides that (`HIDES`), or it lies
/// over it.
#[inline(always)]
fn on<const HIDES: bool>(d: u32, s: u64, c: u64) -> u32 {
    let d = apart(d);
    if HIDES {
        return together(div255(d * (255 - c) + s * c));
    }
    let s = div255(s * c);
    together(s + div255(d * (255 - (s >> 48))))
}

/// Colours that let something through, all of each, on what lies there: `on` in words of
/// two bytes with room above each, which a processor has for many pixels at once.
#[inline(always)]
fn over(out: &mut [u32], colour: impl Fn(usize) -> u32) {
    const TWO: u32 = 0x00FF_00FF;
    for (k, out) in out.iter_mut().enumerate() {
        let s = colour(k);
        let left = 255 - (s >> 24);
        let (one, other) = ((*out & TWO) * left + TWO, (*out >> 8 & TWO) * left + TWO);
        // (No more than 255 of each: what a premultiplied colour has, and what it leaves.)
        *out = s.wrapping_add(one >> 8 & TWO | other & !TWO);
    }
}

/// The same in fractions, as tiny-skia lays a pattern on what lies there: colour `s`,
/// `held` and then `cover` of it.
#[inline(always)]
fn on_in_fractions(d: u32, s: u32, held: f32, cover: f32) -> u32 {
    let part = |p: u32, at: u32| (p >> at & 255) as i32 as f32 * (1.0 / 255.0);
    let left = 1.0 - part(s, 24) * held * cover;
    let mut to = 0;
    for at in [0, 8, 16, 24] {
        let v = part(d, at) * left + part(s, at) * held * cover;
        let v = if v > 0.0 { v } else { 0.0 };
        let v = if v < 1.0 { v } else { 1.0 };
        // (To the nearest, of two as near the even one: what is left of so large a number.)
        to |= ((v * 255.0 + 12_582_912.0).to_bits() & 255) << at;
    }
    to
}

/// What a strip of a picture is painted with one colour through: a mask (`HELD`), or
/// nothing; hiding what lies there (`HIDES`), or over it.
struct Painted<'a, const HELD: bool, const HIDES: bool> {
    out: &'a mut [u32],
    width: usize,
    colour: u32,
    mask: &'a [u8],
    /// 255 where it is painted beyond the mask and not within it.
    beyond: u8,
}

impl<const HELD: bool, const HIDES: bool> Painted<'_, HELD, HIDES> {
    #[inline(always)]
    fn run(&mut self, from: usize, n: usize, cover: impl Fn(usize) -> u8) {
        let out = &mut self.out[from..][..n];
        let mask = if HELD { &self.mask[from..][..n] } else { &[] };
        let even = apart(self.colour);
        for (k, out) in out.iter_mut().enumerate() {
            let s = if HELD { div255(even * u64::from(mask[k] ^ self.beyond)) } else { even };
            *out = on::<HIDES>(*out, s, u64::from(cover(k)));
        }
    }
}

impl<const HELD: bool, const HIDES: bool> Onto for Painted<'_, HELD, HIDES> {
    #[inline(always)]
    fn partly(&mut self, y: usize, x: usize, cover: &[u8]) {
        self.run(y * self.width + x, cover.len(), |k| cover[k]);
    }

    #[inline(always)]
    fn wholly(&mut self, y: usize, x: usize, n: usize) {
        let from = y * self.width + x;
        if HIDES {
            self.out[from..][..n].fill(self.colour);
        } else if HELD {
            self.run(from, n, |_| 255);
        } else {
            let colour = self.colour;
            over(&mut self.out[from..][..n], |_| colour);
        }
    }
}

/// So many pixels of a row are given colours of their own side by side.
pub(crate) const FEW: usize = 16;

/// A colour of its own for every pixel of a strip, premultiplied: worked out where an
/// outline covers something, and nowhere else.
pub(crate) trait Colours {
    /// Whether they are laid on what lies there in fractions, not in 255ths.
    const FRACTIONS: bool;
    /// Whether they hide what lies there, to tiny-skia: at an edge it is another sum.
    fn hide(&self) -> bool;
    /// Whether nothing shows through any of them.
    fn opaque(&self) -> bool;
    /// Whether each row is of one colour.
    fn even(&self) -> bool {
        false
    }
    /// Whether every row is as the first.
    fn alike(&self) -> bool {
        false
    }
    /// Those of `FEW` pixels of row `y`, from column `x` on.
    fn few(&self, y: usize, x: usize, out: &mut [u32; FEW]);
}

/// What a strip is painted with where each row has a colour of its own.
struct ByRow<'a, C, const HELD: bool, const HIDES: bool> {
    painted: Painted<'a, HELD, HIDES>,
    colours: &'a C,
    /// The row whose colour it has, and one.
    of: usize,
}

impl<C: Colours, const HELD: bool, const HIDES: bool> ByRow<'_, C, HELD, HIDES> {
    #[inline(always)]
    fn come(&mut self, y: usize) {
        if self.of != y + 1 {
            self.of = y + 1;
            let mut few = [0; FEW];
            self.colours.few(y, 0, &mut few);
            self.painted.colour = few[0];
        }
    }
}

impl<C: Colours, const HELD: bool, const HIDES: bool> Onto for ByRow<'_, C, HELD, HIDES> {
    #[inline(always)]
    fn partly(&mut self, y: usize, x: usize, cover: &[u8]) {
        self.come(y);
        self.painted.partly(y, x, cover);
    }

    #[inline(always)]
    fn wholly(&mut self, y: usize, x: usize, n: usize) {
        self.come(y);
        self.painted.wholly(y, x, n);
    }
}

/// And where each pixel has.
struct Shaded<'a, C, const HELD: bool, const HIDES: bool> {
    out: &'a mut [u32],
    width: usize,
    colours: &'a C,
    /// A row of them, and for each few the row they are of, and one: nought for none.
    row: &'a mut [u32],
    made: &'a mut [u32],
    mask: &'a [u8],
    beyond: u8,
}

impl<C: Colours, const HELD: bool, const HIDES: bool> Shaded<'_, C, HELD, HIDES> {
    /// Those of `n` pixels of row `y` from column `x` on, made if they are not yet.
    #[inline(always)]
    fn make(&mut self, y: usize, x: usize, n: usize) {
        let of = if self.colours.alike() { 1 } else { y as u32 + 1 };
        for few in x / FEW..(x + n).div_ceil(FEW) {
            if self.made[few] != of {
                self.made[few] = of;
                let out = (&mut self.row[few * FEW..][..FEW]).try_into().expect("a few");
                self.colours.few(y, few * FEW, out);
            }
        }
    }

    #[inline(always)]
    fn run(&mut self, y: usize, x: usize, n: usize, cover: impl Fn(usize) -> u8) {
        let from = y * self.width + x;
        let mask = if HELD { &self.mask[from..][..n] } else { &[] };
        let colours = &self.row[x..][..n];
        for (k, out) in self.out[from..][..n].iter_mut().enumerate() {
            if C::FRACTIONS {
                let held = if HELD { f32::from(mask[k] ^ self.beyond) / 255.0 } else { 1.0 };
                *out = on_in_fractions(*out, colours[k], held, f32::from(cover(k)) * (1.0 / 255.0));
            } else {
                let s = apart(colours[k]);
                let s = if HELD { div255(s * u64::from(mask[k] ^ self.beyond)) } else { s };
                *out = on::<HIDES>(*out, s, u64::from(cover(k)));
            }
        }
    }
}

impl<C: Colours, const HELD: bool, const HIDES: bool> Onto for Shaded<'_, C, HELD, HIDES> {
    #[inline(always)]
    fn partly(&mut self, y: usize, x: usize, cover: &[u8]) {
        self.make(y, x, cover.len());
        self.run(y, x, cover.len(), |k| cover[k]);
    }

    #[inline(always)]
    fn wholly(&mut self, y: usize, x: usize, n: usize) {
        self.make(y, x, n);
        if HELD {
            return self.run(y, x, n, |_| 255);
        }
        let (out, colours) = (&mut self.out[y * self.width + x..][..n], &self.row[x..][..n]);
        if self.colours.opaque() {
            out.copy_from_slice(colours);
        } else if C::FRACTIONS {
            self.run(y, x, n, |_| 255);
        } else {
            over(out, |k| colours[k]);
        }
    }
}

/// How much of each pixel is covered, kept.
struct Kept<'a> {
    out: &'a mut [u8],
    width: usize,
}

impl Onto for Kept<'_> {
    #[inline(always)]
    fn partly(&mut self, y: usize, x: usize, cover: &[u8]) {
        self.out[y * self.width + x..][..cover.len()].copy_from_slice(cover);
    }

    #[inline(always)]
    fn wholly(&mut self, y: usize, x: usize, n: usize) {
        self.out[y * self.width + x..][..n].fill(255);
    }
}

/// The pixels of a picture as the words they are; None where they do not lie so.
fn words<'a>(onto: &'a mut PixmapMut) -> Option<&'a mut [u32]> {
    // SAFETY: any four bytes are a word.
    let (before, words, after) = unsafe { onto.data_mut().align_to_mut::<u32>() };
    (before.is_empty() && after.is_empty()).then_some(words)
}

/// What an outline is painted within, or beyond (true).
pub(crate) type Within<'a> = Option<(&'a Lines, bool)>;

impl Lines {
    /// Filled on a picture whose top left is at frame pixel (left, top): what tiny-skia's
    /// `fill_path` paints there with `paint`, to the last bit.
    pub(crate) fn fill(&self, onto: &mut PixmapMut, paint: &Paint, rule: FillRule, (left, top): (f32, f32), within: Within) {
        let (w, h) = (onto.width() as usize, onto.height() as usize);
        if !self.comes(top as i32, top as i32 + h as i32) {
            return;
        }
        // (With one colour; a gradient's come by `fill_in`.)
        let plain = paint.anti_alias && paint.blend_mode == BlendMode::SourceOver && !paint.force_hq_pipeline;
        let colour = match paint.shader {
            Shader::SolidColor(colour) if plain && Lines::ours((w, h)) => colour,
            _ => return self.theirs(onto, paint, rule, (left, top), within),
        };
        let Some(out) = words(onto) else { return self.theirs(onto, paint, rule, (left, top), within) };
        let mut bench = BENCH.take().unwrap_or_default();
        let mut mask = std::mem::take(&mut bench.mask);
        let at = (left as i32, top as i32);
        let beyond = self.held(&mut bench, &mut mask, at, (w, h), within);
        let c = colour.premultiply().to_color_u8();
        let colour = u32::from_le_bytes([c.red(), c.green(), c.blue(), c.alpha()]);
        macro_rules! paint {
            ($held:literal, $hides:literal) => {
                at_best(
                    #[inline(always)]
                    || bench.walk(self, at, (w, h), rule, &mut Painted::<$held, $hides> { out, width: w, colour, mask: &mask, beyond }),
                )
            };
        }
        match (within.is_some(), paint.shader.is_opaque()) {
            (true, _) => paint!(true, false),
            (false, true) => paint!(false, true),
            (false, false) => paint!(false, false),
        }
        bench.mask = mask;
        BENCH.set(Some(bench));
    }

    /// The same with a colour of its own for every pixel. False, and nothing painted,
    /// where it is to be left to tiny-skia.
    pub(crate) fn fill_in<C: Colours>(&self, onto: &mut PixmapMut, colours: &C, rule: FillRule, (left, top): (f32, f32), within: Within) -> bool {
        let (w, h) = (onto.width() as usize, onto.height() as usize);
        if !self.comes(top as i32, top as i32 + h as i32) {
            return true;
        }
        if !Lines::ours((w, h)) {
            return false;
        }
        let Some(out) = words(onto) else { return false };
        let mut bench = BENCH.take().unwrap_or_default();
        let (mut mask, mut row, mut made) = (std::mem::take(&mut bench.mask), std::mem::take(&mut bench.colours), std::mem::take(&mut bench.made));
        let at = (left as i32, top as i32);
        let beyond = self.held(&mut bench, &mut mask, at, (w, h), within);
        let few = w.div_ceil(FEW);
        if row.len() < few * FEW {
            row.resize(few * FEW, 0);
        }
        made.clear();
        made.resize(few, 0);
        macro_rules! paint {
            ($held:literal, $hides:literal) => {
                if colours.even() {
                    let painted = Painted::<$held, $hides> { out, width: w, colour: 0, mask: &mask, beyond };
                    at_best(
                        #[inline(always)]
                        || bench.walk(self, at, (w, h), rule, &mut ByRow { painted, colours, of: 0 }),
                    )
                } else {
                    let (row, made) = (&mut row[..], &mut made[..]);
                    at_best(
                        #[inline(always)]
                        || bench.walk(self, at, (w, h), rule, &mut Shaded::<C, $held, $hides> { out, width: w, colours, row, made, mask: &mask, beyond }),
                    )
                }
            };
        }
        match (within.is_some(), colours.hide()) {
            (true, _) => paint!(true, false),
            (false, true) => paint!(false, true),
            (false, false) => paint!(false, false),
        }
        (bench.mask, bench.colours, bench.made) = (mask, row, made);
        BENCH.set(Some(bench));
        true
    }

    /// Whether it is filled here, on a picture so large.
    fn ours(size: (usize, usize)) -> bool {
        size.0 <= LARGEST && size.1 <= LARGEST
    }

    /// The cover of what it is painted within, kept where it may paint; 255 for what it is
    /// painted beyond.
    fn held(&self, bench: &mut Bench, mask: &mut Vec<u8>, at: (i32, i32), (w, h): (usize, usize), within: Within) -> u8 {
        let Some((lines, beyond)) = within else { return 0 };
        // Nothing beside the outline painted is asked for, and may be left over.
        let reach = self.reach.unwrap_or_default();
        let column = |v: f32| (v - at.0 as f32).clamp(0.0, w as f32) as usize;
        let (from, to) = (column(reach[0].floor() - 1.0), column(reach[2].ceil() + 1.0));
        if mask.len() < w * h {
            mask.resize(w * h, 0);
        }
        mask.chunks_exact_mut(w).take(h).for_each(|row| row[from..to].fill(0));
        at_best(
            #[inline(always)]
            || bench.walk(lines, at, (w, h), FillRule::Winding, &mut Kept { out: mask, width: w }),
        );
        if beyond { 255 } else { 0 }
    }

    /// How much of each pixel of a mask `w` across it covers, its top left at frame
    /// pixel (left, top): as tiny-skia's `Mask::fill_path` has it on an empty one.
    pub(crate) fn cover(&self, mask: &mut Mask, rule: FillRule, (left, top): (f32, f32)) {
        let (w, h) = (mask.width() as usize, mask.height() as usize);
        if !self.comes(top as i32, top as i32 + h as i32) {
            return;
        }
        if !Lines::ours((w, h)) {
            if let Some(path) = self.path(top, top + h as f32) {
                mask.fill_path(&path, rule, true, Sk::from_translate(-left, -top));
            }
            return;
        }
        let mut bench = BENCH.take().unwrap_or_default();
        let at = (left as i32, top as i32);
        let mut kept = Kept { out: mask.data_mut(), width: w };
        at_best(
            #[inline(always)]
            || bench.walk(self, at, (w, h), rule, &mut kept),
        );
        BENCH.set(Some(bench));
    }

    /// Filled by tiny-skia.
    fn theirs(&self, onto: &mut PixmapMut, paint: &Paint, rule: FillRule, (left, top): (f32, f32), within: Within) {
        let Some(path) = self.path(top, top + onto.height() as f32) else { return };
        let mask = within.and_then(|(lines, beyond)| {
            let mut mask = Mask::new(onto.width(), onto.height())?;
            lines.cover(&mut mask, FillRule::Winding, (left, top));
            if beyond {
                mask.invert();
            }
            Some(mask)
        });
        onto.fill_path(&path, paint, rule, Sk::from_translate(-left, -top), mask.as_ref());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tiny_skia::{Color, PathStroker, Pixmap, Stroke};
    use wavy_core::project::transform::Transform;

    use crate::ramps::Flat;
    use crate::seen::{Brush, Lies};
    use crate::shapegradient::Ink;

    struct Rng(u64);

    impl Rng {
        fn next(&mut self) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0 >> 11
        }

        /// From `a` to `b`.
        fn from(&mut self, a: f32, b: f32) -> f32 {
            a + (b - a) * (self.next() % 65_536) as f32 / 65_536.0
        }

        fn of(&mut self, n: u64) -> u64 {
            self.next() % n
        }
    }

    /// An outline of some kind: round, straight, many-cornered, crossing itself, a
    /// stroke's -- small, large, or far larger than the picture.
    fn outline(rng: &mut Rng) -> Path {
        let mut pb = PathBuilder::new();
        let size = [3.0, 20.0, 90.0, 400.0, 3000.0, if rng.of(8) == 0 { 90_000.0 } else { 150.0 }][rng.of(6) as usize];
        let (cx, cy) = (rng.from(-40.0, 340.0), rng.from(-40.0, 120.0));
        match rng.of(7) {
            0 => pb.push_circle(cx, cy, rng.from(0.3, size)),
            1 => pb.push_rect(Rect::from_xywh(cx, cy, rng.from(0.1, size), rng.from(0.1, size)).expect("a box")),
            2 => {
                // On whole pixels and halves: ends that meet.
                for _ in 0..1 + rng.of(3) {
                    let [x, y, w, h] = [0; 4].map(|_: i32| (rng.of(60) as f32) * 0.5);
                    pb.push_rect(Rect::from_xywh(cx.floor() + x, cy.floor() + y, w + 0.5, h + 0.5).expect("a box"));
                }
            }
            3 | 4 => {
                for _ in 0..1 + rng.of(3) {
                    for k in 0..3 + rng.of(12) {
                        let (x, y) = (cx + rng.from(-size, size), cy + rng.from(-size, size));
                        if k == 0 { pb.move_to(x, y) } else { pb.line_to(x, y) }
                    }
                    if rng.of(3) > 0 {
                        pb.close();
                    }
                }
            }
            5 => {
                pb.move_to(cx, cy);
                for _ in 0..1 + rng.of(4) {
                    let mut p = || (cx + rng.from(-size, size), cy + rng.from(-size, size));
                    let (a, b, c) = (p(), p(), p());
                    if a.0 > cx { pb.cubic_to(a.0, a.1, b.0, b.1, c.0, c.1) } else { pb.quad_to(a.0, a.1, c.0, c.1) }
                }
                pb.close();
            }
            _ => {
                for k in 0..10 {
                    let (a, r) = (k as f32 * std::f32::consts::PI / 5.0, if k % 2 == 0 { size } else { size * 0.4 });
                    let (x, y) = (cx + r * a.cos(), cy + r * a.sin());
                    if k == 0 { pb.move_to(x, y) } else { pb.line_to(x, y) }
                }
                pb.close();
            }
        }
        let path = pb.finish().expect("an outline");
        if rng.of(2) == 0 {
            return path;
        }
        let stroke = Stroke { width: rng.from(1.0, 12.0), ..Stroke::default() };
        let stroked = path.stroke(&stroke, 1.0);
        stroked.unwrap_or(path)
    }

    /// The lines of a path made of nothing else, each way round closed.
    fn straight(path: &Path) -> Vec<[f32; 4]> {
        use tiny_skia::PathSegment;
        let mut lines = Vec::new();
        let mut line = |from: Point, to: Point| {
            if from != to {
                lines.push([from.x, from.y, to.x, to.y]);
            }
        };
        let (mut start, mut last) = (Point::zero(), Point::zero());
        for segment in path.segments() {
            match segment {
                PathSegment::MoveTo(p) => {
                    line(last, start);
                    (start, last) = (p, p);
                }
                PathSegment::LineTo(p) | PathSegment::QuadTo(_, p) | PathSegment::CubicTo(_, _, p) => {
                    line(last, p);
                    last = p;
                }
                PathSegment::Close => {
                    line(last, start);
                    last = start;
                }
            }
        }
        line(last, start);
        lines
    }

    /// Seen in space, an outline's lines are where its path would be put, point by point:
    /// those of them that lie as near as a line is kept.
    #[test]
    fn seen_in_space_the_lines_are_the_same() {
        let mut rng = Rng(0x2545_F491_4F6C_DD1D);
        let (mut seen, mut far) = (0, 0);
        for round in 0..4000 {
            let path = outline(&mut rng);
            let mut v = |far: f32| f64::from(rng.from(-far, far));
            let world = Transform::projective(1.0 + v(0.6), v(0.5), v(0.004), v(0.5), 1.0 + v(0.6), v(0.004), v(200.0), v(90.0), 1.0 + v(0.8));
            let view = if round % 3 == 0 { Sk::from_row(0.406_25, 0.0, 0.0, 0.406_25, 12.5, -3.0) } else { Sk::from_translate(rng.from(-9.0, 9.0), 0.0) };
            let place = Placed { world: &world, view };
            let theirs = crate::text::through(&path, &place).and_then(|(path, t)| crate::bands::device_lines(&path, t)).map(|path| straight(&path));
            let ours = lines_through(&path, &place).map(|lines| lines.each().collect::<Vec<_>>());
            let near = |lines: Option<Vec<[f32; 4]>>| lines.unwrap_or_default().into_iter().filter(|l| l.iter().all(|v| v.abs() < FAR - 2.0)).collect::<Vec<_>>();
            far += usize::from(theirs.iter().flatten().flatten().any(|v| v.abs() >= FAR));
            assert_eq!(near(ours), near(theirs), "round {round}");
            seen += usize::from(!place.is_affine());
        }
        assert!(seen > 3900 && far > 100, "{seen}, {far} that go far off");
    }

    fn colour(rng: &mut Rng) -> Color {
        let alpha = if rng.of(2) == 0 { 255 } else { rng.of(256) as u8 };
        Color::from_rgba8(rng.of(256) as u8, rng.of(256) as u8, rng.of(256) as u8, alpha)
    }

    /// A gradient of any kind: straight or round, its stops anywhere, some of them on one
    /// place, all opaque or not.
    fn gradient(rng: &mut Rng) -> Ink {
        let mut p = || (rng.from(-20.0, 320.0), rng.from(-20.0, 110.0));
        let (from, mut to) = (p(), p());
        // Straight across or straight down now and then: a row of one colour, or every row
        // like the first.
        match rng.of(4) {
            0 => to.1 = from.1,
            1 => to.0 = from.0,
            _ => {}
        }
        let mut at: Vec<f32> = (0..2 + rng.of(5)).map(|_| [0.0, 1.0, rng.from(0.0, 1.0), rng.from(0.0, 1.0)][rng.of(4) as usize]).collect();
        at.sort_by(f32::total_cmp);
        if rng.of(3) == 0 {
            at = (0..at.len()).map(|k| k as f32 / (at.len() - 1) as f32).collect();
        }
        let clear = rng.of(2) == 0;
        let stops: Vec<(f32, Color)> = at.into_iter().map(|at| (at, if clear { colour(rng) } else { Color::from_rgba(rng.from(0.0, 1.0), rng.from(0.0, 1.0), rng.from(0.0, 1.0), 1.0).expect("a colour") })).collect();
        Ink::ramp(rng.of(2) == 0, from, to, rng.from(0.5, 200.0), &stops)
    }

    /// Where it lies: as it is, moved, larger or smaller, or turned as well.
    fn somewhere(rng: &mut Rng) -> Sk {
        let moved = (rng.from(-40.0, 40.0), rng.from(-40.0, 40.0));
        match rng.of(4) {
            0 => Sk::identity(),
            1 => Sk::from_translate(moved.0, moved.1),
            2 => Sk::from_scale(rng.from(0.2, 3.0), -rng.from(0.2, 3.0)).post_translate(moved.0, moved.1),
            _ => Sk::from_rotate(rng.from(0.0, 360.0)).pre_concat(Sk::from_row(rng.from(0.3, 2.0), 0.0, rng.from(-0.5, 0.5), 1.0, 0.0, 0.0)).post_translate(moved.0, moved.1),
        }
    }

    /// A picture that holds something already.
    fn picture(rng: &mut Rng, w: u32, h: u32) -> Pixmap {
        let mut picture = Pixmap::new(w, h).expect("a picture");
        if rng.of(3) > 0 {
            for p in picture.data_mut().chunks_exact_mut(4) {
                let a = rng.of(256);
                p.copy_from_slice(&[rng.of(a + 1) as u8, rng.of(a + 1) as u8, rng.of(a + 1) as u8, a as u8]);
            }
        }
        picture
    }

    fn differs(ours: &[u8], theirs: &[u8], w: u32) -> Option<String> {
        let wide = w as usize * 4;
        let at = ours.iter().zip(theirs).position(|(a, b)| a != b)?;
        let (y, x) = (at / wide, at % wide / 4);
        let many = ours.chunks_exact(4).zip(theirs.chunks_exact(4)).filter(|(a, b)| a != b).count();
        let p = |v: &[u8]| v[at / 4 * 4..at / 4 * 4 + 4].to_vec();
        Some(format!("{many} pixels, the first at ({x}, {y}): {:?} for {:?}", p(ours), p(theirs)))
    }

    /// Part of a picture: `w` x `h` pixels from (left, top) on.
    fn part_of(p: &Pixmap, (left, top): (usize, usize), (w, h): (u32, u32)) -> Pixmap {
        let mut part = Pixmap::new(w, h).expect("a picture");
        let (row, wide) = (p.width() as usize * 4, w as usize * 4);
        for (k, out) in part.data_mut().chunks_exact_mut(wide).enumerate() {
            out.copy_from_slice(&p.data()[(top + k) * row + left * 4..][..wide]);
        }
        part
    }

    /// Two outlines where they lie in a frame with room for both, from its first pixel
    /// on, how large that is, and part of it: tiny-skia cuts no line there.
    #[allow(clippy::type_complexity)]
    fn with_room(rng: &mut Rng, t: Sk, most: f32) -> Option<([(Path, Lines); 2], (u32, u32), (usize, usize), (u32, u32))> {
        let (one, two) = (outline(rng), outline(rng));
        let [a, b] = [lines_of(&one, t)?.reach()?, lines_of(&two, t)?.reach()?];
        let from = [a.left().min(b.left()), a.top().min(b.top())];
        let (wide, high) = (a.right().max(b.right()) - from[0] + 6.0, a.bottom().max(b.bottom()) - from[1] + 6.0);
        if wide > most || high > most * 0.6 {
            return None;
        }
        let t = t.post_translate((2.0 - from[0]).ceil(), (2.0 - from[1]).ceil());
        let there = |path: &Path| Some((crate::bands::device_lines(path, t)?, lines_of(path, t)?));
        let (w, h) = (wide.ceil() as u32, high.ceil() as u32);
        let part = (1 + rng.of(u64::from(w)) as u32, 1 + rng.of(u64::from(h.min(60))) as u32);
        let at = (rng.of(u64::from(w - part.0 + 1)) as usize, rng.of(u64::from(h - part.1 + 1)) as usize);
        Some(([there(&one)?, there(&two)?], (w, h), at, part))
    }

    /// In any part of a frame, what tiny-skia has there drawing on a frame that holds all of
    /// the outline.
    #[test]
    fn the_pixels_are_tiny_skias() {
        let mut rng = Rng(0x5DEE_CE66_D1B5_4A32);
        let (mut drawn, mut shades) = (0, 0);
        for round in 0..9000 {
            let t = match rng.of(3) {
                0 => Sk::identity(),
                1 => Sk::from_translate(rng.from(-3.0, 3.0), rng.from(-3.0, 3.0)),
                _ => Sk::from_rotate_at(rng.from(-180.0, 180.0), 150.0, 45.0).post_translate(rng.from(-3.0, 3.0), 0.3),
            };
            let Some(([(path, lines), (inner, inner_lines)], (wide, high), (x, y), (w, h))) = with_room(&mut rng, t, if round % 90 == 0 { 4000.0 } else { 500.0 }) else { continue };
            assert_eq!(straight(&path), lines.each().collect::<Vec<_>>(), "round {round}: other lines");
            let (left, top) = (x as f32, y as f32);
            let mut paint = Paint { anti_alias: true, ..Paint::default() };
            paint.set_color(colour(&mut rng));
            let shaded = (round % 4 == 3).then(|| (gradient(&mut rng), somewhere(&mut rng)));
            if let Some((ink, lies)) = &shaded {
                paint.shader = ink.shader().expect("a gradient");
                paint.shader.transform(*lies);
            }
            let rule = if rng.of(3) == 0 { FillRule::EvenOdd } else { FillRule::Winding };
            let mut theirs = picture(&mut rng, wide, high);
            let mut ours = part_of(&theirs, (x, y), (w, h));
            let within = (rng.of(3) == 0).then(|| rng.of(2) == 0);
            let mask = within.map(|beyond| {
                let mut mask = Mask::new(wide, high).expect("a mask");
                mask.fill_path(&inner, FillRule::Winding, true, Sk::identity());
                if beyond {
                    mask.invert();
                }
                mask
            });
            theirs.fill_path(&path, &paint, rule, Sk::identity(), mask.as_ref());
            let held = within.map(|beyond| (&inner_lines, beyond));
            match &shaded {
                Some((Ink::Ramp(ramp), lies)) => {
                    let flat = Flat::of(ramp, lies).expect("worked out here");
                    let colours = flat.at(left, top).expect("no number too large");
                    assert!(lines.fill_in(&mut ours.as_mut(), &colours, rule, (left, top), held));
                    shades += 1;
                }
                _ => lines.fill(&mut ours.as_mut(), &paint, rule, (left, top), held),
            }
            if let Some(what) = differs(ours.data(), part_of(&theirs, (x, y), (w, h)).data(), w) {
                panic!("round {round}: {w} x {h} from ({left}, {top}) of {wide} x {high}, {rule:?}, within {within:?}, {shaded:?}: {what}");
            }
            drawn += 1;
            // And as tiny-skia is given what comes near those rows alone.
            let up = Sk::from_translate(-left, -top);
            let mut near = Pixmap::new(w, h).expect("a picture");
            let mut whole = near.clone();
            whole.fill_path(&path, &paint, rule, up, None);
            if let Some(path) = lines.path(top, top + h as f32) {
                near.fill_path(&path, &paint, rule, up, None);
            }
            assert!(near.data() == whole.data(), "round {round}: other pixels of what comes near");
            let (mut a, mut b) = (Mask::new(wide, high).expect("a mask"), Mask::new(w, h).expect("a mask"));
            a.fill_path(&path, rule, true, Sk::identity());
            lines.cover(&mut b, rule, (left, top));
            let same = b.data().chunks_exact(w as usize).enumerate().all(|(k, row)| *row == a.data()[(y + k) * wide as usize + x..][..w as usize]);
            assert!(same, "round {round}: another cover");
        }
        assert!(drawn > 3500 && shades > 800, "{drawn}, {shades} gradients");
    }

    /// A gradient in perspective, whose colours tiny-skia was given as a picture: laid on
    /// what lies there as it laid them.
    #[test]
    fn a_picture_of_colours_is_laid_as_tiny_skia_does() {
        let mut rng = Rng(0x1B87_3593_CC9E_2D51);
        let mut shades = 0;
        for round in 0..5000 {
            let Some(([(path, lines), (inner, inner_lines)], (wide, high), (x, y), (w, h))) = with_room(&mut rng, Sk::identity(), 420.0) else { continue };
            let (left, top) = (x as f32, y as f32);
            let Ink::Ramp(ramp) = gradient(&mut rng) else { continue };
            let mut v = |far: f32| f64::from(rng.from(-far, far));
            let brush = Brush::Seen(ramp, [1.0 + v(0.6), v(0.5), v(60.0), v(0.5), 1.0 + v(0.6), v(60.0), v(0.004), v(0.004), 1.2 + v(0.4)]);
            let mut theirs = picture(&mut rng, wide, high);
            let mut ours = part_of(&theirs, (x, y), (w, h));
            let within = (rng.of(3) == 0).then(|| rng.of(2) == 0);
            let mask = within.map(|beyond| {
                let mut mask = Mask::new(wide, high).expect("a mask");
                mask.fill_path(&inner, FillRule::Winding, true, Sk::identity());
                if beyond {
                    mask.invert();
                }
                mask
            });
            brush.over([0.0, 0.0, wide as f32, high as f32], Sk::identity(), |paint| {
                theirs.fill_path(&path, paint, FillRule::Winding, Sk::identity(), mask.as_ref());
            });
            let held = within.map(|beyond| (&inner_lines, beyond));
            brush.fill(&mut ours.as_mut(), &lines, left, top, held);
            if let Some(what) = differs(ours.data(), part_of(&theirs, (x, y), (w, h)).data(), w) {
                panic!("round {round}: {w} x {h} from ({left}, {top}) of {wide} x {high}, within {within:?}: {what}");
            }
            shades += 1;
        }
        assert!(shades > 1200, "{shades} gradients");
    }

    /// However a frame is cut into strips, and whatever goes past its sides and how far, the
    /// pixels are the same.
    #[test]
    fn any_strip_has_the_pixels_of_the_whole() {
        let mut rng = Rng(0x2545_F491_4F6C_DD1D);
        let mut far = 0;
        for round in 0..3000 {
            let by = [1.0, 1.0, 7.0, 60.0, 900.0][rng.of(5) as usize];
            let t = Sk::from_rotate_at(rng.from(-180.0, 180.0), 150.0, 45.0).post_scale(by, by).post_translate(rng.from(-90.0, 90.0) * by, rng.from(-40.0, 40.0) * by);
            let (Some(lines), Some(inner)) = (lines_of(&outline(&mut rng), t), lines_of(&outline(&mut rng), t)) else { continue };
            let (w, h) = (1 + rng.of(310) as u32, 2 + rng.of(200) as u32);
            far += usize::from(lines.reach().is_some_and(|r| r.left() < -8192.0 || r.right() > 8192.0));
            let brush = match rng.of(3) {
                0 => Brush::new(&Ink::Colour(colour(&mut rng)), &Lies::Flat(Sk::identity())),
                1 => Brush::new(&gradient(&mut rng), &Lies::Flat(somewhere(&mut rng))),
                _ => {
                    let mut v = |far: f32| f64::from(rng.from(-far, far));
                    let back = [1.0 + v(0.6), v(0.5), v(60.0), v(0.5), 1.0 + v(0.6), v(60.0), v(0.004), v(0.004), 1.2 + v(0.4)];
                    Brush::new(&gradient(&mut rng), &Lies::Seen(back))
                }
            };
            let within = (rng.of(3) == 0).then(|| (&inner, rng.of(2) == 0));
            let mut whole = picture(&mut rng, w, h);
            let mut cut = whole.clone();
            brush.fill(&mut whole.as_mut(), &lines, 0.0, 0.0, within);
            let mut top = 0;
            while top < h {
                let tall = (1 + rng.of(40) as u32).min(h - top);
                let row = w as usize * 4;
                let strip = &mut cut.data_mut()[top as usize * row..(top + tall) as usize * row];
                brush.fill(&mut PixmapMut::from_bytes(strip, w, tall).expect("a strip"), &lines, 0.0, top as f32, within);
                top += tall;
            }
            if let Some(what) = differs(cut.data(), whole.data(), w) {
                panic!("round {round}: {w} x {h}, within {:?}: {what}", within.map(|w| w.1));
            }
        }
        assert!(far > 100, "{far} that go far past a side");
    }

    /// What goes far past the sides is covered where it is: no further from where a line
    /// crosses a quarter row, worked out with all there is, than a quarter of a pixel or two.
    #[test]
    fn what_goes_far_is_where_it_is() {
        let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
        let (w, h) = (240usize, 90usize);
        for round in 0..1500 {
            let far = [300.0, 6000.0, 30_000.0, 400_000.0][rng.of(4) as usize];
            let mut pb = PathBuilder::new();
            let corners: Vec<[f32; 2]> = (0..3 + rng.of(3)).map(|_| [rng.from(-far, far), rng.from(-far, far) * if rng.of(4) == 0 { 0.001 } else { 1.0 }]).collect();
            for (k, p) in corners.iter().enumerate() {
                if k == 0 { pb.move_to(p[0], p[1]) } else { pb.line_to(p[0], p[1]) }
            }
            pb.close();
            let Some(lines) = pb.finish().and_then(|path| lines_of(&path, Sk::identity())) else { continue };
            let mut mask = Mask::new(w as u32, h as u32).expect("a mask");
            lines.cover(&mut mask, FillRule::EvenOdd, (0.0, 0.0));
            for y in 0..h {
                let mut covered = 0.0;
                let mut crossed = 0;
                for q in 0..4 {
                    let down = y as f64 + (f64::from(q) + 0.5) / 4.0;
                    let mut at: Vec<f64> = (0..corners.len())
                        .map(|k| (corners[k], corners[(k + 1) % corners.len()]))
                        .map(|(p, q)| [p[0], p[1], q[0], q[1]])
                        .filter(|l| (f64::from(l[1]) <= down) != (f64::from(l[3]) <= down))
                        .map(|l| l.map(f64::from))
                        .map(|[x0, y0, x1, y1]| (x0 + (down - y0) * (x1 - x0) / (y1 - y0)).clamp(0.0, w as f64))
                        .collect();
                    at.sort_by(f64::total_cmp);
                    covered += at.chunks_exact(2).map(|s| s[1] - s[0]).sum::<f64>() / 4.0;
                    crossed += at.len();
                }
                let ours = mask.data()[y * w..(y + 1) * w].iter().map(|v| f64::from(*v)).sum::<f64>() / 255.0;
                // (Of a line that hardly goes down a hair more or less is a good way aside.)
                let flat = (0..corners.len()).map(|k| (corners[k], corners[(k + 1) % corners.len()])).any(|(p, q)| (q[0] - p[0]).abs() > 200.0 * (q[1] - p[1]).abs());
                assert!(flat || (ours - covered).abs() <= 0.1 + crossed as f64 * 0.2, "round {round}, row {y}: {ours} for {covered} of {corners:?}");
            }
        }
    }

    /// What each pixel of a picture is covered, by where the lines cross 64 heights of each
    /// row, worked out with all there is.
    fn truly(lines: &[[f64; 4]], (w, h): (usize, usize)) -> Vec<f64> {
        const DOWN: usize = 64;
        let mut covered = vec![0.0; w * h];
        for (y, row) in covered.chunks_exact_mut(w).enumerate() {
            for k in 0..DOWN {
                let down = y as f64 + (k as f64 + 0.5) / DOWN as f64;
                let mut at: Vec<(f64, i32)> = lines
                    .iter()
                    .filter(|l| (l[1] <= down) != (l[3] <= down))
                    .map(|&[x0, y0, x1, y1]| ((x0 + (down - y0) * (x1 - x0) / (y1 - y0)).clamp(0.0, w as f64), if y1 > y0 { 1 } else { -1 }))
                    .collect();
                at.sort_by(|a, b| a.0.total_cmp(&b.0));
                let mut round = 0;
                for pair in at.windows(2) {
                    round += pair[0].1;
                    let (from, to) = (pair[0].0, pair[1].0);
                    if round == 0 || to <= from {
                        continue;
                    }
                    for (x, covered) in row.iter_mut().enumerate().take(to.ceil() as usize).skip(from as usize) {
                        *covered += (to.min(x as f64 + 1.0) - from.max(x as f64)).max(0.0) / DOWN as f64;
                    }
                }
            }
        }
        covered
    }

    /// What goes past the sides, and past where strips begin, is covered no worse than where
    /// its lines were cut there.
    #[test]
    fn it_is_no_further_from_the_truth() {
        let mut rng = Rng(0xA076_1D64_78BD_642F);
        let (w, h) = (200usize, 96usize);
        for by in [0.6f32, 4.0, 40.0, 900.0] {
            let (mut before, mut now, mut worst, mut other) = (0.0, 0.0, [0.0f64; 2], 0);
            for _ in 0..250 {
                let t = Sk::from_rotate_at(rng.from(-180.0, 180.0), 150.0, 45.0).post_translate(-150.0, -45.0).post_scale(by, by).post_translate(100.0 + rng.from(-60.0, 60.0) * by, 48.0 + rng.from(-20.0, 20.0) * by);
                let path = outline(&mut rng);
                let (Some(made), Some(lines)) = (crate::bands::device_lines(&path, t), lines_of(&path, t)) else { continue };
                let truth = truly(&straight(&made).iter().map(|l| l.map(f64::from)).collect::<Vec<_>>(), (w, h));
                let mut theirs = Vec::new();
                for top in (0..h).step_by(32) {
                    let mut strip = Mask::new(w as u32, 32).expect("a mask");
                    strip.fill_path(&made, FillRule::Winding, true, Sk::from_translate(0.0, -(top as f32)));
                    theirs.extend_from_slice(strip.data());
                }
                let mut ours = Mask::new(w as u32, h as u32).expect("a mask");
                lines.cover(&mut ours, FillRule::Winding, (0.0, 0.0));
                for ((theirs, ours), truth) in theirs.iter().zip(ours.data()).zip(&truth) {
                    let (a, b) = ((f64::from(*theirs) - truth * 255.0).abs(), (f64::from(*ours) - truth * 255.0).abs());
                    (before, now) = (before + a, now + b);
                    worst = [worst[0].max(a), worst[1].max(b)];
                    other += usize::from(theirs != ours);
                }
            }
            println!("{by} times as large: {before:.0} of 255 off cut at every strip, {now:.0} going on; at most {:.0} and {:.0}; {other} pixels other", worst[0], worst[1]);
            assert!(now <= before * 1.02 && worst[1] <= worst[0].max(40.0));
        }
    }

    /// Of what goes round and round so far off that no number holds it, what shows is there.
    #[test]
    fn what_lies_too_far_off_is_brought_near() {
        let mut pb = PathBuilder::new();
        for (k, (x, y)) in [(-90_000.0, 10.3), (50.0, -70_000.0), (120_000.0, 31.7), (40.0, 90_000.0)].into_iter().enumerate() {
            if k == 0 { pb.move_to(x, y) } else { pb.line_to(x, y) }
        }
        pb.close();
        let path = pb.finish().expect("an outline");
        let lines = lines_of(&path, Sk::identity()).expect("lines");
        let reach = lines.reach().expect("a box");
        assert!(reach.left() == 1.0 - FAR && reach.right() == FAR - 1.0 && reach.bottom() == FAR - 1.0);
        let mut mask = Mask::new(60, 40).expect("a mask");
        lines.cover(&mut mask, FillRule::Winding, (0.0, 0.0));
        assert!(mask.data().iter().all(|v| *v == 255));
        // (And nothing of what it goes past on the outside.)
        let mut pb = PathBuilder::new();
        for (k, (x, y)) in [(-90_000.0, -90_000.0), (90_000.0, -50_000.0), (90_000.0, -10.0), (-90_000.0, -10.0)].into_iter().enumerate() {
            if k == 0 { pb.move_to(x, y) } else { pb.line_to(x, y) }
        }
        pb.close();
        let lines = lines_of(&pb.finish().expect("an outline"), Sk::identity()).expect("lines");
        let mut mask = Mask::new(60, 40).expect("a mask");
        lines.cover(&mut mask, FillRule::Winding, (0.0, 0.0));
        assert!(mask.data().iter().all(|v| *v == 0));
    }

    /// How long both take: `cargo test --release -p wavy_render --lib how_long_an_outline -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn how_long_an_outline_takes() {
        let mut star = PathBuilder::new();
        for k in 0..10 {
            let (a, r) = (k as f32 * std::f32::consts::PI / 5.0, if k % 2 == 0 { 180.0 } else { 70.0 });
            let (x, y) = (390.0 + r * a.cos(), 220.0 + r * a.sin());
            if k == 0 { star.move_to(x, y) } else { star.line_to(x, y) }
        }
        star.close();
        let star = star.finish().expect("a star");
        let round = PathBuilder::from_circle(390.0, 220.0, 150.0).expect("a circle");
        let dot = PathBuilder::from_circle(390.0, 220.0, 5.0).expect("a circle");
        let ring = round.stroke(&Stroke { width: 6.0, ..Stroke::default() }, PathStroker::compute_resolution_scale(&Sk::identity())).expect("a ring");
        let ramp = |round: bool, to: (f32, f32), alpha: u8| Ink::ramp(round, (300.0, 100.0), to, 200.0, &[(0.0, Color::from_rgba8(200, 90, 40, 255)), (0.4, Color::from_rgba8(20, 90, 240, alpha)), (1.0, Color::from_rgba8(10, 10, 40, 255))]);
        let place = Sk::from_row(0.9, 0.1, -0.1, 0.9, 3.0, 5.0);
        let inks = |alpha: u8| {
            let one = Ink::Colour(Color::from_rgba8(200, 90, 40, alpha));
            [("one colour", one, Sk::identity()), ("down", ramp(false, (300.0, 400.0), alpha), Sk::identity()), ("across", ramp(false, (500.0, 100.0), alpha), Sk::identity()), ("slanting", ramp(false, (500.0, 300.0), alpha), place), ("round", ramp(true, (0.0, 0.0), alpha), place)]
        };
        for (alpha, (kind, ink, lies)) in [255, 128].into_iter().flat_map(|alpha| inks(alpha).map(|i| (alpha, i))) {
            let mut paint = Paint { anti_alias: true, shader: ink.shader().expect("an ink"), ..Paint::default() };
            paint.shader.transform(lies);
            let brush = Brush::new(&ink, &Lies::Flat(lies));
            for (name, path) in [("dot", &dot), ("circle", &round), ("star", &star), ("ring", &ring)] {
                let made = crate::bands::device_lines(path, Sk::identity()).expect("lines");
                let lines = lines_of(path, Sk::identity()).expect("lines");
                let mut picture = Pixmap::new(780, 439).expect("a picture");
                let row = 780 * 4;
                let mut time = |ours: bool| {
                    let mut best = f64::MAX;
                    for _ in 0..40 {
                        let began = std::time::Instant::now();
                        for (k, strip) in picture.data_mut().chunks_mut(32 * row).enumerate() {
                            let tall = (strip.len() / row) as u32;
                            let mut strip = PixmapMut::from_bytes(strip, 780, tall).expect("a strip");
                            let top = k as f32 * 32.0;
                            if ours {
                                brush.fill(&mut strip, &lines, 0.0, top, None);
                            } else {
                                strip.fill_path(&made, &paint, FillRule::Winding, Sk::from_translate(0.0, -top), None);
                            }
                        }
                        best = best.min(began.elapsed().as_secs_f64() * 1e6);
                    }
                    best
                };
                let (theirs, ours) = (time(false), time(true));
                let cutting = |ours: bool| {
                    let began = std::time::Instant::now();
                    for _ in 0..200 {
                        if ours { std::hint::black_box(lines_of(path, Sk::identity())); } else { std::hint::black_box(crate::bands::device_lines(path, Sk::identity())); }
                    }
                    began.elapsed().as_secs_f64() * 1e6 / 200.0
                };
                println!("{kind:10} {name:7} alpha {alpha}: {} lines; theirs {theirs:6.1} us, ours {ours:6.1} us; cut into lines {:5.2} and {:5.2} us", lines.each().count(), cutting(false), cutting(true));
            }
        }
    }
}
