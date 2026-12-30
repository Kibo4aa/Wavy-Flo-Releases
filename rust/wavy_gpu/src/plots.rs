//! An outline cut up into plots: a grid laid over it in its own space, and for
//! every square of it that holds anything the few lines that matter there. The
//! card draws those squares alone, and works out for each of their pixels how
//! much of it lies inside from those few lines: a ring as large as the frame
//! costs what its rim does, and nothing it has to go through costs anything.
//!
//! The grid lies in the outline's own space, so that the same plots do wherever
//! it is put -- turned, moved, seen in perspective -- as long as a pixel is no
//! larger there than they were made for: twenty-four copies at forty-eight
//! moments of the shutter are one outline cut up once.
//!
//! What is worked out is exact. A pixel's cover is the sum of what every line
//! adds to it (stage.rs), and a sum of closed contours is what lies inside. In a
//! plot the lines near it are kept as they are, and what the rest of a contour
//! does is told by a line or two that lead from where it left to where it came
//! back, past the plot: round every point of the plot they go as often as what
//! they stand for, but for a whole number that is the same all over it (`base`).

use crate::stage::Stroked;

/// Lines from (x, y) to (x, y), one after another, every contour closed: each
/// begins where the last one ended, or a contour does.
pub type Outline = [[f32; 4]];

/// Fours of numbers the shaders read for each plot.
pub(crate) const FOURS: usize = 2;

/// Plots a side of a pixel each, at the most: as few as do where lines lie
/// close, as many where they are long.
const FINEST: f64 = 4.0;
const USUAL: f64 = 8.0;
/// So many are enough for one outline: past that they are made larger.
const MOST: f64 = 6000.0;

#[derive(Debug)]
pub struct Plots {
    /// How large a plot is.
    pub(crate) side: [f32; 2],
    /// Two fours each: its column and row, the first of its lines, nothing;
    /// how many of them are the fill's, how many the stroke's after those, and
    /// how often the fill and the stroke go round all of it besides.
    pub(crate) cells: Vec<[f32; 4]>,
    pub(crate) lines: Vec<[f32; 4]>,
    /// The box the outline lies in.
    bounds: [f32; 4],
}

/// The lines of an outline and where its contours begin and end.
struct Contours<'a> {
    lines: &'a Outline,
    /// The first and the last line of the contour each line is of.
    ends: Vec<(u32, u32)>,
}

impl Contours<'_> {
    fn of(lines: &Outline) -> Contours<'_> {
        let mut ends = Vec::with_capacity(lines.len());
        let mut first = 0;
        for (n, line) in lines.iter().enumerate() {
            let closed = line[2..] == lines[first][..2];
            if closed || n + 1 == lines.len() {
                debug_assert!(closed, "a contour left open");
                ends.resize(n + 1, (first as u32, n as u32));
                first = n + 1;
            }
        }
        Contours { lines, ends }
    }
}

/// Where a line crosses the level `y`: how far along it, and whether down (as
/// the frame's rows go) or up. None where it does not.
fn crossing(line: &[f32; 4], y: f64) -> Option<(f64, i32)> {
    let [x0, y0, x1, y1] = line.map(f64::from);
    if (y0 <= y) == (y1 <= y) {
        return None;
    }
    Some((x0 + (y - y0) / (y1 - y0) * (x1 - x0), if y1 > y0 { 1 } else { -1 }))
}

/// How often some lines go round (x, y), as far as those left of it tell.
fn round(lines: &[[f32; 4]], x: f64, y: f64) -> i32 {
    lines.iter().filter_map(|line| crossing(line, y)).filter(|(at, _)| *at < x).map(|(_, way)| way).sum()
}

/// Whether a line comes nowhere near a box (left, top, right, bottom).
fn clear_of(line: &[f32; 4], b: &[f64; 4]) -> bool {
    let [x0, y0, x1, y1] = line.map(f64::from);
    if x0.max(x1) < b[0] || x0.min(x1) > b[2] || y0.max(y1) < b[1] || y0.min(y1) > b[3] {
        return true;
    }
    // All four corners on one side of it.
    let side = |x: f64, y: f64| (x1 - x0) * (y - y0) - (y1 - y0) * (x - x0);
    let corners = [side(b[0], b[1]), side(b[2], b[1]), side(b[0], b[3]), side(b[2], b[3])];
    corners.iter().all(|s| *s > 0.0) || corners.iter().all(|s| *s < 0.0)
}

/// The grid laid over an outline.
struct Grid {
    side: [f64; 2],
    /// Half a pixel at the most, there.
    reach: [f64; 2],
    /// Its first column and row, and how many of them.
    from: [i64; 2],
    many: [i64; 2],
}

impl Grid {
    /// The box of a plot, `reach` grown by so much of itself.
    fn around(&self, at: [i64; 2], grown: f64) -> [f64; 4] {
        let [x, y] = [0, 1].map(|k| at[k] as f64 * self.side[k]);
        let [rx, ry] = self.reach.map(|r| r * grown);
        [x - rx, y - ry, x + self.side[0] + rx, y + self.side[1] + ry]
    }

    fn middle(&self, at: [i64; 2]) -> (f64, f64) {
        ((at[0] as f64 + 0.5) * self.side[0], (at[1] as f64 + 0.5) * self.side[1])
    }
}

/// How much further than a pixel can reach a line is still told of in a plot;
/// and where the ways round it lead.
const KEPT: f64 = 1.01;
const WAYS: f64 = 1.5;

/// The lines of one outline near one plot, and what stands for the rest.
#[derive(Default)]
struct Near {
    lines: Vec<[f32; 4]>,
    begins: Vec<[f32; 2]>,
    ends: Vec<[f32; 2]>,
}

impl Near {
    /// Those of `which` (sorted), and the lines that close them past the plot.
    /// How often they all go round its middle.
    fn gather(&mut self, contours: &Contours, which: &[u64], grid: &Grid, at: [i64; 2]) -> i32 {
        self.lines.clear();
        (self.begins.clear(), self.ends.clear());
        let index = |k: u64| (k & NUMBER) as u32;
        for (p, &k) in which.iter().enumerate() {
            let n = index(k);
            let line = contours.lines[n as usize];
            self.lines.push(line);
            let (first, last) = contours.ends[n as usize];
            let had = |m: u32| which.binary_search_by(|&k| index(k).cmp(&m)).is_ok();
            let before = if n > first { p > 0 && index(which[p - 1]) == n - 1 } else { had(last) };
            let after = if n < last { which.get(p + 1).is_some_and(|&k| index(k) == n + 1) } else { had(first) };
            if !before {
                self.begins.push([line[0], line[1]]);
            }
            if !after {
                self.ends.push([line[2], line[3]]);
            }
        }
        self.close(grid, at);
        let (x, y) = grid.middle(at);
        round(&self.lines, x, y)
    }

    /// Every end led to a beginning, clear of the plot: straight to the nearest
    /// it can be, or by way of the corners round it.
    fn close(&mut self, grid: &Grid, at: [i64; 2]) {
        let held = grid.around(at, 1.0);
        while !self.ends.is_empty() {
            let mut best: Option<(usize, usize, f32)> = None;
            for (a, e) in self.ends.iter().enumerate() {
                for (b, s) in self.begins.iter().enumerate() {
                    let far = (e[0] - s[0]).powi(2) + (e[1] - s[1]).powi(2);
                    if best.is_none_or(|(_, _, least)| far < least) && clear_of(&[e[0], e[1], s[0], s[1]], &held) {
                        best = Some((a, b, far));
                    }
                }
            }
            let (a, b, _) = best.unwrap_or((0, 0, f32::NAN));
            let (e, s) = (self.ends.swap_remove(a), self.begins.swap_remove(b));
            if best.is_none() {
                self.lead_round(e, s, &held, grid.around(at, WAYS));
            } else if e != s {
                self.lines.push([e[0], e[1], s[0], s[1]]);
            }
        }
    }

    fn lead_round(&mut self, e: [f32; 2], s: [f32; 2], held: &[f64; 4], ways: [f64; 4]) {
        let [x0, y0, x1, y1] = ways.map(|v| v as f32);
        // One after another round it.
        let corners = [[x0, y0], [x1, y0], [x1, y1], [x0, y1]];
        let free = |a: [f32; 2], b: [f32; 2]| clear_of(&[a[0], a[1], b[0], b[1]], held);
        let one = corners.iter().find(|c| free(e, **c) && free(**c, s)).map(|c| vec![*c]);
        let two = || (0..8).map(|k| (corners[k % 4], corners[if k < 4 { k + 1 } else { k + 3 } % 4])).find(|(c, d)| free(e, *c) && free(*d, s)).map(|(c, d)| vec![c, d]);
        let mut from = e;
        for to in one.or_else(two).unwrap_or_default().into_iter().chain([s]) {
            self.lines.push([from[0], from[1], to[0], to[1]]);
            from = to;
        }
    }
}

/// A line's number in what is sorted by plot, and whether it is the stroke's.
const NUMBER: u64 = (1 << 31) - 1;
const STROKES: u64 = 1 << 31;

/// How often an outline goes round the middles of a row's plots, left to
/// right.
struct Rounds {
    /// Row, where along it, which way.
    crossings: Vec<(i64, f64, i32)>,
    at: usize,
    sum: i32,
    row: i64,
}

impl Rounds {
    fn of(lines: &Outline, grid: &Grid) -> Rounds {
        let mut crossings = Vec::with_capacity(lines.len());
        for line in lines {
            let (top, bottom) = (f64::from(line[1].min(line[3])), f64::from(line[1].max(line[3])));
            let (from, to) = ((top / grid.side[1] - 0.5).floor() as i64, (bottom / grid.side[1] - 0.5).ceil() as i64);
            for row in from..=to {
                if let Some((x, way)) = crossing(line, grid.middle([0, row]).1) {
                    crossings.push((row, x, way));
                }
            }
        }
        crossings.sort_unstable_by(|a, b| (a.0, a.1).partial_cmp(&(b.0, b.1)).unwrap_or(std::cmp::Ordering::Equal));
        Rounds { crossings, at: 0, sum: 0, row: i64::MIN }
    }

    /// Asked for one plot after another, row by row.
    fn round(&mut self, grid: &Grid, at: [i64; 2]) -> i32 {
        let x = grid.middle(at).0;
        if self.row != at[1] {
            (self.row, self.sum) = (at[1], 0);
            while self.crossings.get(self.at).is_some_and(|c| c.0 < at[1]) {
                self.at += 1;
            }
        }
        while let Some(&(row, along, way)) = self.crossings.get(self.at) {
            if row != at[1] || along >= x {
                break;
            }
            self.sum += way;
            self.at += 1;
        }
        self.sum
    }
}

impl Plots {
    /// The outlines of a shape's fill and stroke cut up, as `stroked` puts the
    /// one onto the other (`shown`: whether anything is filled in, or the
    /// outline only cuts the stroke). `reach`: how far from its middle a pixel
    /// reaches in their space, at the most, across and down. None where there
    /// is nothing to draw.
    pub fn of(fill: Option<&Outline>, stroke: Option<&Outline>, stroked: Stroked, shown: bool, reach: [f64; 2]) -> Option<Plots> {
        let outlines = [fill.unwrap_or(&[]), stroke.unwrap_or(&[])];
        let bounds = outlines.iter().flat_map(|o| o.iter()).fold(None, |b: Option<[f32; 4]>, l| {
            let b = b.unwrap_or([l[0], l[1], l[0], l[1]]);
            Some([b[0].min(l[0]), b[1].min(l[1]), b[2].max(l[0]), b[3].max(l[1])])
        })?;
        if !(reach.iter().all(|r| r.is_finite() && *r > 0.0) && bounds.iter().all(|v| v.is_finite())) || outlines.iter().any(|o| o.len() as u64 > NUMBER) {
            return None;
        }
        let side = side_of(outlines, shown || stroked == Stroked::Inside, bounds, reach);
        // (A little further than that: what is not told of is well clear.)
        let first = [0, 1].map(|k| ((f64::from(bounds[k]) - reach[k] * WAYS) / side[k]).floor() as i64);
        let last = [0, 1].map(|k| ((f64::from(bounds[k + 2]) + reach[k] * WAYS) / side[k]).floor() as i64);
        let many = [last[0] - first[0] + 1, last[1] - first[1] + 1];
        if many[0] > 1 << 15 || many[1] > 1 << 15 {
            return None;
        }
        let grid = Grid { side, reach, from: first, many };
        let contours = outlines.map(Contours::of);
        let mut near: Vec<u64> = Vec::with_capacity((outlines[0].len() + outlines[1].len()) * 3);
        touched(outlines[0], &grid, 0, &mut near);
        touched(outlines[1], &grid, STROKES, &mut near);
        near.sort_unstable();
        let mut rounds = outlines.map(|o| Rounds::of(o, &grid));
        let mut plots = Plots { side: side.map(|v| v as f32), cells: Vec::with_capacity(near.len()), lines: Vec::with_capacity(near.len() * 3), bounds };
        let mut lists = [Near::default(), Near::default()];
        // What shows of a plot where the two go round it so often, or have
        // lines in it.
        let shows = |filled: bool, whole: bool, stroked_here: bool| {
            (shown && filled)
                || stroked_here
                    && match stroked {
                        Stroked::Over | Stroked::Under => true,
                        Stroked::Inside => filled,
                        Stroked::Outside => !whole,
                    }
        };
        let mut from = 0;
        // Where the last plot with lines in it lay.
        let mut last = [i64::MIN; 2];
        while from < near.len() {
            let key = near[from] >> 32;
            let to = from + near[from..].partition_point(|k| k >> 32 == key);
            let at = [grid.from[0] + key as i64 % grid.many[0], grid.from[1] + key as i64 / grid.many[0]];
            // Those between it and the last one of its row are all one thing.
            if last[1] == at[1] && last[0] + 1 < at[0] {
                let next = [last[0] + 1, at[1]];
                let [f, s] = [rounds[0].round(&grid, next), rounds[1].round(&grid, next)];
                if shows(f != 0, f != 0, s != 0) {
                    for column in next[0]..at[0] {
                        plots.cells.push([column as f32, at[1] as f32, plots.lines.len() as f32, 0.0]);
                        plots.cells.push([0.0, 0.0, f as f32, s as f32]);
                    }
                }
            }
            last = at;
            let split = from + near[from..to].partition_point(|k| k & STROKES == 0);
            let mut base = [0; 2];
            for (k, part) in [from..split, split..to].into_iter().enumerate() {
                let whole = rounds[k].round(&grid, at);
                base[k] = whole - lists[k].gather(&contours[k], &near[part], &grid, at);
            }
            let [f, s] = [0, 1].map(|k| !lists[k].lines.is_empty() || base[k] != 0);
            if shows(f, f && lists[0].lines.is_empty(), s) {
                plots.cells.push([at[0] as f32, at[1] as f32, plots.lines.len() as f32, 0.0]);
                plots.cells.push([lists[0].lines.len() as f32, lists[1].lines.len() as f32, base[0] as f32, base[1] as f32]);
                lists.iter().for_each(|l| plots.lines.extend_from_slice(&l.lines));
            }
            from = to;
        }
        (!plots.cells.is_empty()).then_some(plots)
    }

    /// The box (left, top, right, bottom) the outline lies in.
    pub fn bounds(&self) -> [f32; 4] {
        self.bounds
    }

    /// What it holds, in bytes.
    pub fn bytes(&self) -> usize {
        (self.cells.len() + self.lines.len()) * std::mem::size_of::<[f32; 4]>()
    }
}

/// How large the plots are to be: a few pixels, for a plot's every pixel is
/// worked out; more where that would make too many of them.
fn side_of(outlines: [&Outline; 2], full: bool, bounds: [f32; 4], reach: [f64; 2]) -> [f64; 2] {
    // In pixels, as large as they are at the most.
    let wide = reach.map(|r| r * 2.0);
    let long = |o: &Outline| o.iter().map(|l| (f64::from(l[2] - l[0]) / wide[0]).hypot(f64::from(l[3] - l[1]) / wide[1])).sum::<f64>();
    let [fill, stroke] = outlines.map(long);
    // (A stroke goes along its outline on both sides.)
    let rim = fill.max(stroke / 2.0).max(1.0);
    let lines = outlines[0].len().max(outlines[1].len()) as f64;
    let area = f64::from(bounds[2] - bounds[0]) / wide[0] * f64::from(bounds[3] - bounds[1]) / wide[1];
    let mut across = if lines / rim > 0.3 { FINEST } else { USUAL };
    while rim * 1.3 / across + if full { area / (across * across) } else { 0.0 } > MOST {
        across *= 2.0;
    }
    wide.map(|w| w * across)
}

/// Every line told of in the plots it comes near: the plot's number, `whose`,
/// the line's.
fn touched(lines: &Outline, grid: &Grid, whose: u64, out: &mut Vec<u64>) {
    let [mx, my] = grid.reach.map(|r| r * KEPT);
    let [cx, cy] = grid.side;
    for (n, line) in lines.iter().enumerate() {
        let [x0, y0, x1, y1] = line.map(f64::from);
        let (top, bottom) = (y0.min(y1), y0.max(y1));
        for row in ((top - my) / cy).floor() as i64..=((bottom + my) / cy).floor() as i64 {
            // The part of it in the row, grown so.
            let (above, below) = (row as f64 * cy - my, (row + 1) as f64 * cy + my);
            let (mut left, mut right) = (x0.min(x1), x0.max(x1));
            if bottom - top > 1e-9 {
                let along = |y: f64| x0 + (y.clamp(top, bottom) - y0) / (y1 - y0) * (x1 - x0);
                let (a, b) = (along(above), along(below));
                (left, right) = (left.max(a.min(b)), right.min(a.max(b)));
            }
            let place = (row - grid.from[1]) * grid.many[0] - grid.from[0];
            for column in ((left - mx) / cx).floor() as i64..=((right + mx) / cx).floor() as i64 {
                out.push(((place + column) as u64) << 32 | whose | n as u64);
            }
        }
    }
}

/// How far from its middle a pixel reaches in the space of what `place` puts in
/// the frame, wherever in the box `bounds` of it that is -- across and down --,
/// and how many pixels a step there comes to at the most. None where a part of
/// it is not before the eye.
pub fn reach_in(place: &[f64; 9], bounds: [f32; 4]) -> Option<([f64; 2], f64)> {
    let [a, b, c, d, e, f, g, h, i] = *place;
    let b4 = bounds.map(f64::from);
    let corners = [(b4[0], b4[1]), (b4[2], b4[1]), (b4[0], b4[3]), (b4[2], b4[3])];
    let ahead = corners.map(|(x, y)| g * x + h * y + i);
    let (near, far) = ahead.iter().fold((f64::MAX, 0.0f64), |(n, f), v| (n.min(*v), f.max(*v)));
    let det = a * (e * i - f * h) - b * (d * i - f * g) + c * (d * h - e * g);
    if !(near > 0.0 && far.is_finite()) || near < far * 1e-4 || !det.is_finite() || det == 0.0 {
        return None;
    }
    // Back from the frame: what it is there, over 1 / how far ahead.
    let back = [e * i - f * h, c * h - b * i, b * f - c * e, f * g - d * i, a * i - c * g, c * d - a * f, d * h - e * g, b * g - a * h, a * e - b * d].map(|v| v / det);
    // (Half a pixel, and what its corners are held to.)
    const HALF: f64 = 0.5 + 1.0 / 64.0;
    let least = 1.0 / far - HALF * (back[6].abs() + back[7].abs());
    if !(least > 0.0) {
        return None;
    }
    let reach = [0, 1].map(|k| {
        let most = [b4[k], b4[k + 2]].map(|p| (back[k * 3] - p * back[6]).abs() + (back[k * 3 + 1] - p * back[7]).abs());
        HALF * most[0].max(most[1]) / least
    });
    // The other way: a step there, seen at its corners.
    let steep = corners.iter().zip(ahead).map(|(&(x, y), w)| {
        let (u, v) = ((a * x + b * y + c) / w, (d * x + e * y + f) / w);
        ((a - u * g).powi(2) + (b - u * h).powi(2) + (d - v * g).powi(2) + (e - v * h).powi(2)).sqrt() / w
    });
    Some((reach, steep.fold(0.0, f64::max)))
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Rng(u64);
    impl Rng {
        fn next(&mut self) -> f64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            (self.0 >> 12) as f64 / (1u64 << 52) as f64
        }
        fn within(&mut self, a: f64, b: f64) -> f64 {
            a + self.next() * (b - a)
        }
    }

    /// Where a point lands, held to a 256th of a pixel.
    fn put(place: &[f64; 9], x: f32, y: f32) -> (f64, f64) {
        let (x, y) = (f64::from(x), f64::from(y));
        let w = place[6] * x + place[7] * y + place[8];
        let at = |a: f64, b: f64, c: f64| ((a * x + b * y + c) / w * 256.0 + 0.5).floor() / 256.0;
        (at(place[0], place[1], place[2]), at(place[3], place[4], place[5]))
    }

    /// What some lines add to a pixel, as the shader has it.
    fn sum(lines: &[[f32; 4]], place: &[f64; 9], px: f64, py: f64) -> f64 {
        let upto = |x: f64| if x < 0.0 { x } else if x < 1.0 { x - 0.5 * x * x } else { 0.5 };
        let of = |l: &[f32; 4]| {
            let ((x0, y0), (x1, y1)) = (put(place, l[0], l[1]), put(place, l[2], l[3]));
            let (x0, y0, x1, y1) = (x0 - px, y0 - py, x1 - px, y1 - py);
            let (ya, yb) = (y0.clamp(0.0, 1.0), y1.clamp(0.0, 1.0));
            if ya == yb {
                return 0.0;
            }
            let slope = (x1 - x0) / (y1 - y0);
            let (xa, xb) = (x0 + (ya - y0) * slope, x0 + (yb - y0) * slope);
            let (lo, hi) = (xa.min(xb), xa.max(xb));
            (yb - ya) * if hi - lo > 1e-3 { (upto(hi) - upto(lo)) / (hi - lo) } else { (1.0 - 0.5 * (lo + hi)).clamp(0.0, 1.0) }
        };
        lines.iter().map(of).sum()
    }

    fn ring(n: usize, at: (f64, f64), radius: &dyn Fn(usize) -> f64, back: bool) -> Vec<[f32; 4]> {
        let point = |k: usize| {
            let k = if back { n - k % n } else { k } % n;
            let turn = k as f64 / n as f64 * std::f64::consts::TAU;
            [(at.0 + turn.cos() * radius(k)) as f32, (at.1 + turn.sin() * radius(k)) as f32]
        };
        (0..n).map(|k| [point(k)[0], point(k)[1], point(k + 1)[0], point(k + 1)[1]]).collect()
    }

    /// Outlines of all kinds, put anywhere, turned, turned over and seen in
    /// perspective: every pixel has the cover in its plot that all of the lines
    /// together give it, and none where it lies in no plot.
    #[test]
    fn a_plot_knows_all_that_matters_in_it() {
        let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
        let (mut pixels, mut told, mut all, mut perspective) = (0u64, 0u64, 0u64, 0);
        for round_ in 0..160 {
            // A few contours one in the other, across one another and apart.
            let mut outline = Vec::new();
            for _ in 0..1 + (rng.next() * 5.0) as usize {
                let n = 3 + (rng.next() * 40.0) as usize;
                let (large, ragged) = (rng.within(2.0, 90.0), rng.next());
                let radii: Vec<f64> = (0..n).map(|_| large * (1.0 - ragged * 0.8 * rng.next())).collect();
                outline.extend(ring(n, (rng.within(-80.0, 80.0), rng.within(-80.0, 80.0)), &|k| radii[k], rng.next() < 0.5));
            }
            let second = ring(30, (5.0, 5.0), &|_| 60.0, false);
            let (turn, size, thin) = (rng.within(0.0, 7.0), rng.within(0.1, 3.0), rng.within(0.3, 1.0) * if rng.next() < 0.3 { -1.0 } else { 1.0 });
            let (s, c) = turn.sin_cos();
            let mut place = [c * size, -s * size * thin, 60.3, s * size, c * size * thin, 50.7, 0.0, 0.0, 1.0];
            if round_ % 2 == 1 {
                (place[6], place[7]) = (rng.within(-0.002, 0.002), rng.within(-0.002, 0.002));
                perspective += 1;
            }
            let bounds = outline.iter().chain(&second).fold([f32::MAX, f32::MAX, f32::MIN, f32::MIN], |b, l| [b[0].min(l[0]), b[1].min(l[1]), b[2].max(l[0]), b[3].max(l[1])]);
            let (reach, _) = reach_in(&place, bounds).expect("before the eye");
            let plots = Plots::of(Some(&outline), Some(&second), Stroked::Over, true, reach).expect("something");
            let turned = if place[0] * place[4] - place[1] * place[3] < 0.0 { -1.0 } else { 1.0 };
            let mut back = std::collections::HashMap::new();
            for cell in plots.cells.chunks_exact(2) {
                assert!(back.insert((cell[0][0] as i64, cell[0][1] as i64), cell).is_none(), "a plot twice");
            }
            // The frame's pixels, each in the plot its middle lies in.
            let undo = {
                let [a, b, c, d, e, f, g, h, i] = place;
                move |x: f64, y: f64| {
                    let at = [(e * i - f * h) * x + (c * h - b * i) * y + (b * f - c * e), (f * g - d * i) * x + (a * i - c * g) * y + (c * d - a * f), (d * h - e * g) * x + (b * g - a * h) * y + (a * e - b * d)];
                    (at[0] / at[2], at[1] / at[2], at[2] * (a * (e * i - f * h) - b * (d * i - f * g) + c * (d * h - e * g)) > 0.0)
                }
            };
            for _ in 0..1500 {
                let (px, py) = (rng.within(-150.0, 300.0).floor(), rng.within(-150.0, 300.0).floor());
                let (x, y, before) = undo(px + 0.5, py + 0.5);
                if !before {
                    continue;
                }
                let cell = back.get(&((x / f64::from(plots.side[0])).floor() as i64, (y / f64::from(plots.side[1])).floor() as i64));
                let truth = [&outline, &second].map(|o| sum(o, &place, px, py));
                let had = match cell {
                    None => [0.0; 2],
                    Some(cell) => {
                        let (first, fill, stroke) = (cell[0][2] as usize, cell[1][0] as usize, cell[1][1] as usize);
                        pixels += 1;
                        told += (fill + stroke) as u64;
                        all += (outline.len() + second.len()) as u64;
                        let of = |from: usize, many: usize, base: f32| sum(&plots.lines[from..from + many], &place, px, py) + f64::from(base) * turned;
                        [of(first, fill, cell[1][2]), of(first + fill, stroke, cell[1][3])]
                    }
                };
                for (t, h) in truth.iter().zip(had) {
                    // (Told exactly: what is left out is whole numbers.)
                    assert!((t - h).abs() < 1e-6, "outline {round_} at ({px}, {py}): {h} for {t}");
                }
            }
        }
        println!("{pixels} pixels, {perspective} outlines seen in perspective: {:.1} lines each of {:.0}", told as f64 / pixels as f64, all as f64 / pixels as f64);
        assert!(pixels > 20_000);
    }

    /// A large thin ring is a few lines here and there: nothing of its inside,
    /// which it only leaves out, and its stroke told by few lines.
    #[test]
    fn a_ring_is_its_rim() {
        let (path, outer, inner) = (ring(90, (0.0, 0.0), &|_| 400.0, false), ring(90, (0.0, 0.0), &|_| 401.5, false), ring(90, (0.0, 0.0), &|_| 398.5, true));
        let stroke: Vec<_> = outer.into_iter().chain(inner).collect();
        let plots = Plots::of(Some(&path), Some(&stroke), Stroked::Outside, false, [0.5, 0.5]).unwrap();
        let cells = plots.cells.len() / 2;
        println!("{cells} plots, {:.1} lines each, {} bytes", plots.lines.len() as f64 / cells as f64, plots.bytes());
        assert!(cells < 700 && plots.lines.len() < cells * 14);
        // Filled, all of it is there; and nothing twice.
        let full = Plots::of(Some(&path), Some(&stroke), Stroked::Over, true, [0.5, 0.5]).unwrap();
        assert!(full.cells.len() > plots.cells.len() * 3);
    }

    /// How long it takes to cut one up. (By hand: `--ignored`.)
    #[test]
    #[ignore]
    fn cutting_up_takes_so_long() {
        for (name, n) in [("ring", 90), ("dashes", 2500)] {
            let outline: Vec<[f32; 4]> = if n < 1000 {
                ring(n, (0.0, 0.0), &|_| 400.0, false).into_iter().chain(ring(n, (0.0, 0.0), &|_| 397.0, true)).collect()
            } else {
                (0..n / 4).flat_map(|k| ring(4, ((k as f64 / 625.0 * 6.283).cos() * 400.0, (k as f64 / 625.0 * 6.283).sin() * 400.0), &|_| 1.5, false)).collect()
            };
            let began = std::time::Instant::now();
            for _ in 0..50 {
                std::hint::black_box(Plots::of(None, Some(&outline), Stroked::Over, true, [0.5, 0.5]));
            }
            let plots = Plots::of(None, Some(&outline), Stroked::Over, true, [0.5, 0.5]).unwrap();
            println!("{name}: {:.3} ms, {} plots, {:.1} lines each", began.elapsed().as_secs_f64() * 20.0, plots.cells.len() / 2, plots.lines.len() as f64 * 2.0 / plots.cells.len() as f64);
        }
    }
}
