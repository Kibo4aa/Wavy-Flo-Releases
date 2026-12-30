//! What a layer throws its shadow with, at every softness the shadow may have
//! (lights.rs): sharp where the layer all but touches what it falls on, softer
//! the farther behind it is, and never finer than a pixel shows.
//!
//! Its coverage is drawn once, as finely as it may be seen, and spread out from
//! there: each map twice as soft as the one before, and as soon as it can be, of
//! half as many samples each way -- all of them together are little more than the
//! first two. What lies between two is read from both (wavy_core's lights.rs).
//!
//! A shadow that moves while the shutter is open is blurred here, once, and not
//! where it falls: what throws it is drawn as it stands at each moment, thrown by
//! the light onto the plane it lies in at the frame, and the mean of these is what
//! throws the frame's. Whatever the shadow falls on is drawn once, as if it stood
//! still, however much of it there is.

use std::sync::Arc;

use wavy_core::lights::{self as core, Soft};
use wavy_core::project::matrix::Matrix4;
use wavy_core::project::transform::Transform;

use crate::lights::{Cast, Silhouette};
use crate::raster::Rect;
use crate::share;

/// The most samples a map has across, and the fewest.
const FINEST: f64 = 2048.0;
const COARSEST: f64 = 512.0;
/// Samples to a pixel of the frame: with fewer an edge is seen softer than a pixel
/// makes it, more are not seen.
const TO_A_PIXEL: f64 = 1.5;
/// Samples to the radius a map is softened by: no fewer, and less than twice as
/// many. Its steps are not seen then where it is read between them.
const GRAIN: f64 = 3.0;
/// So many softnesses, and no more.
const MOST: usize = 12;
/// Every map begins at a multiple of so many bytes: the card counts them by these.
pub(crate) const APART: usize = 16;

/// How many samples there are to a unit of a layer whose box is `across` at its
/// widest, whose shadow is `softness` soft where it is sharpest and has so many
/// `pixels` of the frame to a unit where it has most.
pub(crate) fn fineness(across: f64, softness: f64, pixels: f64) -> f64 {
    // (In steps: of what grows as it moves, its edges would be read elsewhere in
    // every frame.)
    let up = |v: f64| 2f64.powf((v.max(1e-9).log2() * 2.0 - 1e-6).ceil() / 2.0);
    let most = 1.0 / up(across.max(1e-3) / FINEST);
    let whole = up(TO_A_PIXEL * pixels).max(most * COARSEST / FINEST).min(most);
    if softness > 0.0 { whole.min(GRAIN / softness) } else { whole }
}

// ---- Where it falls ----------------------------------------------------------------------

type Point = [f64; 3];

fn dot(a: Point, b: Point) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn minus(a: Point, b: Point) -> Point {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
/// `a`, and `much` of `b`.
fn along(a: Point, b: Point, much: f64) -> Point {
    [a[0] + b[0] * much, a[1] + b[1] * much, a[2] + b[2] * much]
}
fn cross(a: Point, b: Point) -> Point {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

/// A layer's own plane in the scene: its corner, its two sides, and the way it
/// faces, as long as an area of one by one of it is large.
#[derive(Clone, Copy)]
struct Plane {
    corner: Point,
    across: Point,
    down: Point,
    faces: Point,
}

impl Plane {
    fn of(m: &Matrix4) -> Plane {
        let column = |c: usize| [m.m[c][0], m.m[c][1], m.m[c][2]].map(f64::from);
        let (across, down) = (column(0), column(1));
        Plane { corner: column(3), across, down, faces: cross(across, down) }
    }

    fn at(&self, (x, y): (f64, f64)) -> Point {
        along(along(self.corner, self.across, x), self.down, y)
    }

    /// What a way in the scene is of its own two sides, both told at once: by two
    /// that are square to the plane's face and to the other side.
    fn sides(&self) -> Option<[Point; 2]> {
        let area = dot(self.faces, self.faces);
        (area > 1e-18).then(|| [cross(self.down, self.faces), cross(self.faces, self.across)].map(|v| v.map(|v| v / area)))
    }

    /// Where a point of it lies in its own space.
    fn own(&self, p: Point) -> Option<(f64, f64)> {
        let [x, y] = self.sides()?;
        let from = minus(p, self.corner);
        Some((dot(x, from), dot(y, from)))
    }

    /// Where the light on its way through `p` meets it: farther on, or `before` it
    /// comes there.
    fn met(&self, by: &Cast, p: Point, before: bool) -> Option<Point> {
        let sun = by.kind == core::SUN;
        let way = if sun { by.direction } else { minus(p, by.position) };
        let by_way = dot(self.faces, way);
        if by_way == 0.0 {
            return None;
        }
        // (0 at the point, -1 at the lamp.)
        let t = dot(self.faces, minus(self.corner, p)) / by_way;
        let there = if before { t < 0.0 && (sun || t > -1.0) } else { t > 0.0 };
        (there && t.abs() < 1e9).then(|| along(p, way, t))
    }
}

/// Where the light throws what lies in the plane `then` onto `now`, both a
/// layer's, from the one's own space into the other's. None where either is edge
/// on to it.
pub(crate) fn thrown_onto(by: &Cast, then: &Matrix4, now: &Matrix4) -> Option<Transform> {
    let (then, now) = (Plane::of(then), Plane::of(now));
    let [x, y] = now.sides()?;
    let found = if by.kind == core::SUN {
        let through = dot(now.faces, by.direction);
        if through.abs() < 1e-6 * dot(now.faces, now.faces).sqrt() {
            return None;
        }
        let flat = |v: Point| along(v, by.direction, -dot(now.faces, v) / through);
        let (a, d, c) = (flat(then.across), flat(then.down), flat(minus(then.corner, now.corner)));
        Transform::affine(dot(x, a), dot(y, a), dot(x, d), dot(y, d), dot(x, c), dot(y, c))
    } else {
        let far = dot(now.faces, minus(now.corner, by.position));
        let lamp = minus(by.position, now.corner);
        // (Of each of its sides and its corner: how far on the way to the plane, and
        // how much of the plane's two sides.)
        let of = |v: Point| {
            let w = dot(now.faces, v) / far;
            [dot(x, lamp) * w + dot(x, v), dot(y, lamp) * w + dot(y, v), w]
        };
        let (a, d, c) = (of(then.across), of(then.down), of(minus(then.corner, by.position)));
        Transform::projective(a[0], a[1], a[2], d[0], d[1], d[2], c[0], c[1], c[2])
    };
    let told = [found.m11(), found.m12(), found.m13(), found.m21(), found.m22(), found.m23(), found.dx(), found.dy(), found.m33()];
    told.iter().all(|v| v.is_finite()).then_some(found)
}

/// The frame, as what is in the scene shows in it.
pub(crate) struct View {
    pub camera: Matrix4,
    pub zoom: f64,
    /// The Main's middle.
    pub middle: (f64, f64),
    /// From the Main's pixels to the picture's: how much larger, and how far aside.
    pub scale: (f64, f64),
    pub aside: (f64, f64),
    pub size: (f64, f64),
}

impl View {
    fn seen(&self, p: Point) -> Option<(f64, f64)> {
        let [x, y, z] = self.camera.map(p.map(|v| v as f32)).map(f64::from);
        let at = |v: f64, middle: f64| self.zoom * v / z + middle;
        (z > 1.0).then(|| (at(x, self.middle.0) * self.scale.0 + self.aside.0, at(y, self.middle.1) * self.scale.1 + self.aside.1))
    }

    /// Whether it is in the picture, or as good as.
    fn holds(&self, (x, y): (f64, f64)) -> bool {
        let within = |v: f64, size: f64| v > -0.1 * size && v < 1.1 * size;
        within(x, self.size.0) && within(y, self.size.1)
    }
}

/// A plane that shadows may fall on: a layer's, and the box of it that there is
/// something in (none: all of it).
pub(crate) struct Ground {
    pub layer: usize,
    plane: Plane,
    holds: Option<Rect>,
}

impl Ground {
    pub(crate) fn new(layer: usize, place: &Matrix4, holds: Option<Rect>) -> Ground {
        Ground { layer, plane: Plane::of(place), holds }
    }

    /// One facing whoever looks, where a solid stands.
    pub(crate) fn facing(layer: usize, place: &Matrix4, view: &View) -> Option<Ground> {
        let back = view.camera.inverted()?;
        let way = |x: f32, y: f32| back.map_vector([x, y, 0.0]).map(f64::from);
        let (across, down) = (way(1.0, 0.0), way(0.0, 1.0));
        Some(Ground { layer, plane: Plane { corner: Plane::of(place).corner, across, down, faces: cross(across, down) }, holds: None })
    }

    fn within(&self, p: Point) -> bool {
        self.holds.is_none_or(|b| self.plane.own(p).is_some_and(|(x, y)| x >= b.x - 2.0 && y >= b.y - 2.0 && x <= b.right() + 2.0 && y <= b.bottom() + 2.0))
    }

    /// Pixels of the frame to a unit of the scene there.
    fn pixels(&self, view: &View, p: Point) -> f64 {
        let length = |v: Point| dot(v, v).sqrt().max(1e-9);
        let a = self.plane.across.map(|v| v / length(self.plane.across));
        let b = cross(self.plane.faces, a);
        let b = b.map(|v| v / length(b));
        match (view.seen(p), view.seen(along(p, a, 1.0)), view.seen(along(p, b, 1.0))) {
            (Some(o), Some(a), Some(b)) => ((a.0 - o.0) * (b.1 - o.1) - (a.1 - o.1) * (b.0 - o.0)).abs().sqrt(),
            _ => 0.0,
        }
    }
}

/// What the frame shows of a layer's shadow.
#[derive(Default)]
pub(crate) struct Shown {
    /// Whether any of it is seen to fall on anything.
    pub any: bool,
    /// How far any of it goes there, in the frame's pixels.
    pub travel: f64,
    /// The frame's pixels to one unit of the layer, where there are most.
    pub pixels: f64,
}

/// What the frame shows of the shadow of what is in the box `b` of a layer, that
/// lies at `then` first and at `now` at last: looked for at so many points of its,
/// and of all it may fall on.
pub(crate) fn shown(grounds: &[Ground], view: &View, by: &Cast, (then, now): (&Matrix4, &Matrix4), b: Rect) -> Shown {
    const EACH_WAY: usize = 5;
    let points = |b: Rect| (0..EACH_WAY * EACH_WAY).map(move |k| {
        let part = |k: usize| k as f64 / (EACH_WAY - 1) as f64;
        (b.x + b.w * part(k % EACH_WAY), b.y + b.h * part(k / EACH_WAY))
    });
    let (then, now) = (Plane::of(then), Plane::of(now));
    let units = dot(now.faces, now.faces).sqrt().sqrt();
    let mut found = Shown::default();
    for ground in grounds.iter().filter(|g| g.layer != by.layer) {
        let falls = |from: &Plane, at: (f64, f64)| ground.plane.met(by, from.at(at), false);
        let mut note = |a: Option<Point>, b: Option<Point>| {
            let (Some(a), Some(b)) = (a, b) else { return };
            if !(ground.within(a) || ground.within(b)) {
                return;
            }
            let (Some(from), Some(to)) = (view.seen(a), view.seen(b)) else { return };
            if view.holds(from) || view.holds(to) {
                found.any = true;
                found.travel = found.travel.max((to.0 - from.0).hypot(to.1 - from.1));
                found.pixels = found.pixels.max(ground.pixels(view, b) * units);
            }
        };
        points(b).for_each(|at| note(falls(&then, at), falls(&now, at)));
        // (Of a narrow thing under a wide shadow none of those need be.)
        let Some(holds) = ground.holds else { continue };
        for p in points(holds).map(|at| ground.plane.at(at)).filter(|&p| view.seen(p).is_some_and(|p| view.holds(p))) {
            for (one, other) in [(&then, &now), (&now, &then)] {
                let at = one.met(by, p, true).and_then(|q| one.own(q));
                if let Some(at) = at.filter(|&(x, y)| x >= b.x && y >= b.y && x <= b.right() && y <= b.bottom()) {
                    note(Some(p), falls(other, at));
                }
            }
        }
    }
    found
}

// ---- Its maps ----------------------------------------------------------------------------

/// From where to where a row has anything in it: from 0 to 0 where it has nothing.
#[inline(always)]
fn span(row: &[u8]) -> (usize, usize) {
    // (So many looked at together: a row that has nothing is looked at from end to end.)
    const AT_ONCE: usize = 32;
    let any = |part: &[u8]| part.iter().fold(0, |all, &a| all | a) != 0;
    let Some(lot) = row.chunks(AT_ONCE).position(any) else { return (0, 0) };
    let first = lot * AT_ONCE + row[lot * AT_ONCE..].iter().position(|&a| a != 0).unwrap_or(0);
    let lots = row.len().div_ceil(AT_ONCE);
    let lot = (lot..lots).rev().find(|&lot| any(&row[lot * AT_ONCE..row.len().min((lot + 1) * AT_ONCE)])).unwrap_or(lot);
    let upto = row.len().min((lot + 1) * AT_ONCE);
    (first, row[..upto].iter().rposition(|&a| a != 0).map_or(upto, |last| last + 1))
}

/// The part of `map` (`wide` samples a row) that has anything in it.
pub(crate) fn filled(map: &[u8], wide: usize) -> Option<[usize; 4]> {
    let mut b: Option<[usize; 4]> = None;
    for (y, row) in map.chunks_exact(wide).enumerate() {
        let (first, last) = span(row);
        if first < last {
            b = Some(b.map_or([first, y, last, y + 1], |b| [b[0].min(first), b[1], b[2].max(last), y + 1]));
        }
    }
    b
}

/// The weights of a blur whose three boxes are `width` samples wide each, a part
/// of a sample at either end: as far to one side as to the other.
fn kernel(width: f64) -> Vec<f32> {
    let width = width.max(1.0);
    let half = ((width - 1.0) / 2.0).floor() as usize;
    let end = (width - 1.0) / 2.0 - half as f64;
    let one: Vec<f64> = (0..2 * half + 3).map(|k| if k == 0 || k == 2 * half + 2 { end / width } else { 1.0 / width }).collect();
    let join = |a: &[f64], b: &[f64]| {
        let mut out = vec![0.0; a.len() + b.len() - 1];
        a.iter().enumerate().for_each(|(i, x)| b.iter().enumerate().for_each(|(j, y)| out[i + j] += x * y));
        out
    };
    let mut all = join(&join(&one, &one), &one);
    while all.len() > 1 && all[0] == 0.0 {
        all.pop();
        all.remove(0);
    }
    all.into_iter().map(|v| v as f32).collect()
}

/// What a map is made of: the coverage, or the same with half as many samples each way, a
/// quarter ...
enum Coverage<'a> {
    /// As it was drawn, its rows so far apart.
    Drawn(&'a [u8], usize),
    /// Means of that, row after row.
    Means(Vec<f32>),
}
impl Coverage<'_> {
    /// Row `y` of it, of `w` samples: what lies between the first and the last that are
    /// anything is written to `into`, and told from where to where that is.
    #[inline(always)]
    fn line(&self, y: usize, w: usize, into: &mut [f32]) -> (usize, usize) {
        match self {
            Coverage::Drawn(bytes, apart) => {
                let row = &bytes[y * apart..][..w];
                let (from, to) = span(row);
                into[from..to].iter_mut().zip(&row[from..to]).for_each(|(v, &a)| *v = f32::from(a));
                (from, to)
            }
            Coverage::Means(all) => {
                let row = &all[y * w..][..w];
                let Some(from) = row.iter().position(|&v| v != 0.0) else { return (0, 0) };
                let to = row.iter().rposition(|&v| v != 0.0).map_or(w, |last| last + 1);
                into[from..to].copy_from_slice(&row[from..to]);
                (from, to)
            }
        }
    }

    /// Half as many samples each way, each the mean of the four it covers.
    fn halved(&self, (w, h): (usize, usize)) -> Vec<f32> {
        let (wide, tall) = (w.div_ceil(2), h.div_ceil(2));
        let mut out = vec![0f32; wide * tall];
        share::rows(&mut out, wide, wide * 4, #[inline(always)] |first, rows| {
            for (k, into) in rows.chunks_exact_mut(wide).enumerate() {
                let y = 2 * (first + k);
                for y in (y..y + 2).filter(|&y| y < h) {
                    match self {
                        Coverage::Drawn(bytes, apart) => {
                            let row = &bytes[y * apart..][..w];
                            for (o, pair) in into.iter_mut().zip(row.chunks_exact(2)) {
                                *o += f32::from(u16::from(pair[0]) + u16::from(pair[1])) * 0.25;
                            }
                            if w % 2 == 1 {
                                into[wide - 1] += f32::from(row[w - 1]) * 0.25;
                            }
                        }
                        Coverage::Means(all) => {
                            let row = &all[y * w..][..w];
                            for (o, pair) in into.iter_mut().zip(row.chunks_exact(2)) {
                                *o += (pair[0] + pair[1]) * 0.25;
                            }
                            if w % 2 == 1 {
                                into[wide - 1] += row[w - 1] * 0.25;
                            }
                        }
                    }
                }
            }
        });
        out
    }

    /// A map of it, `w` samples by `h`, spread by the weights both ways with room for that
    /// on every side: into bytes that are all nought.
    ///
    /// Row by row, and of what is spread to the sides no more kept than as many rows as
    /// there are weights. That stays where the processor has it at hand; all of a large map
    /// would have to be fetched, and before that be given by the system, for every frame.
    /// Where a row has nothing there is nothing to work out.
    fn softened(&self, (w, h): (usize, usize), weights: &[f32], into: &mut [u8]) {
        const AT_ONCE: usize = 8;
        let (n, wide) = (weights.len(), w + weights.len() - 1);
        let room = wide.next_multiple_of(AT_ONCE);
        if let (Coverage::Drawn(bytes, apart), 1) = (self, n) {
            share::rows(into, wide, wide, |first, rows| {
                for (k, into) in rows.chunks_exact_mut(wide).enumerate() {
                    into.copy_from_slice(&bytes[(first + k) * apart..][..w]);
                }
            });
            return;
        }
        share::rows(into, wide, wide * 4, #[inline(always)] |first, rows| {
            // A row with nothing before it and nothing after it, for as far as is read there.
            let mut line = vec![0f32; n + room];
            // The last rows, each spread to the sides, at its number's place among so many,
            // and from where to where each has anything.
            let mut kept = vec![0f32; n * room];
            let mut spans = vec![(0, 0); n];
            let mut from = vec![0; n];
            let mut told = vec![0u8; room];
            // (From the first one on that is read for these.)
            for y in first.saturating_sub(n - 1)..first + rows.len() / wide {
                let across = &mut kept[y % n * room..][..room];
                let (begin, end) = spans[y % n];
                across[begin..end].fill(0.0);
                let (begin, end) = if y < h { self.line(y, w, &mut line[n..n + w]) } else { (0, 0) };
                spans[y % n] = (0, 0);
                if begin < end {
                    let (from, to) = (begin / AT_ONCE * AT_ONCE, (end + n - 1).next_multiple_of(AT_ONCE));
                    line[from + 1..n + begin].fill(0.0);
                    line[n + end..n + to].fill(0.0);
                    for (x, into) in (from..to).step_by(AT_ONCE).zip(across[from..to].chunks_exact_mut(AT_ONCE)) {
                        let mut sum = [0f32; AT_ONCE];
                        for (k, &much) in weights.iter().enumerate() {
                            let from = &line[n + x - k..][..AT_ONCE];
                            for (sum, v) in sum.iter_mut().zip(from) {
                                *sum += v * much;
                            }
                        }
                        into.copy_from_slice(&sum);
                    }
                    spans[y % n] = (from, to);
                }
                if y < first {
                    continue;
                }
                let some = spans.iter().filter(|s| s.0 < s.1);
                let (begin, end) = some.fold((usize::MAX, 0), |all, s| (all.0.min(s.0), all.1.max(s.1)));
                if begin >= end {
                    continue;
                }
                // (Of one before the first, its place has nothing yet.)
                from.iter_mut().enumerate().for_each(|(k, from)| *from = (y + n - k) % n * room);
                for (x, into) in (begin..end).step_by(AT_ONCE).zip(told[begin..end].chunks_exact_mut(AT_ONCE)) {
                    let mut sum = [0f32; AT_ONCE];
                    for (&from, &much) in from.iter().zip(weights) {
                        let from = &kept[from + x..][..AT_ONCE];
                        for (sum, v) in sum.iter_mut().zip(from) {
                            *sum += v * much;
                        }
                    }
                    into.iter_mut().zip(sum).for_each(|(o, v)| *o = (v + 0.5) as u8);
                }
                let end = end.min(wide);
                rows[(y - first) * wide..][begin..end].copy_from_slice(&told[begin..end]);
            }
        });
    }
}

/// The shadow's maps made of a coverage: `drawn`, `wide` samples a row, `fine` of
/// them to a unit, the corner of its first at `corner` in the layer's own space;
/// the sharpest of them `softness` soft. None where there is nothing of it.
pub(crate) fn thrown(drawn: &[u8], wide: usize, corner: (f64, f64), fine: f64, softness: f64) -> Option<Silhouette> {
    let [x0, y0, x1, y1] = filled(drawn, wide)?;
    let corner = (corner.0 + x0 as f64 / fine, corner.1 + y0 as f64 / fine);
    let far = 2.0 * (x1 - x0).max(y1 - y0) as f64;
    // What each is made of: how many times the samples are halved from the one before, how
    // many are left, the weights, and where its bytes begin.
    let mut maps: Vec<(usize, (usize, usize), Vec<f32>, usize, Soft)> = Vec::new();
    // (`step` samples of the first to one of these; the radius in those of the first.)
    let (mut size, mut step, mut radius, mut upto) = ((x1 - x0, y1 - y0), 1.0, softness * fine, 0usize);
    loop {
        let mut halvings = 0;
        while radius / step >= 2.0 * GRAIN && size.0.max(size.1) > 1 {
            (size, step) = ((size.0.div_ceil(2), size.1.div_ceil(2)), step * 2.0);
            halvings += 1;
        }
        // (Read between its samples, it is spread by about one of them more: three
        // boxes as wide as the radius make up the rest of it.)
        let weights = kernel(radius / step);
        let (wide, tall) = (size.0 + weights.len() - 1, size.1 + weights.len() - 1);
        let beyond = (weights.len() / 2) as f64 * step / fine;
        let soft = Soft {
            map: std::ptr::null(),
            width: wide as i32,
            height: tall as i32,
            left: (corner.0 - beyond) as f32,
            top: (corner.1 - beyond) as f32,
            resolution: (fine / step) as f32,
            radius: (radius.max(1.0) / fine) as f32,
        };
        let from = upto.next_multiple_of(APART);
        upto = from + wide * tall;
        maps.push((halvings, size, weights, from, soft));
        if radius >= far || maps.len() == MOST {
            break;
        }
        radius = (radius * 2.0).max(GRAIN);
    }
    let mut bytes = vec![0u8; upto];
    let (mut plane, mut size) = (Coverage::Drawn(&drawn[y0 * wide + x0..], wide), (x1 - x0, y1 - y0));
    for (halvings, left, weights, from, soft) in &maps {
        for _ in 0..*halvings {
            plane = Coverage::Means(plane.halved(size));
            size = (size.0.div_ceil(2), size.1.div_ceil(2));
        }
        debug_assert_eq!(size, *left);
        plane.softened(size, weights, &mut bytes[*from..][..soft.width as usize * soft.height as usize]);
    }
    let bytes = Arc::new(bytes);
    let maps: Vec<Soft> = maps.into_iter().map(|(.., from, map)| Soft { map: bytes[from..].as_ptr(), ..map }).collect();
    let sharpest = maps[0];
    let resolution = f64::from(sharpest.resolution);
    Some(Silhouette {
        map: bytes,
        width: sharpest.width,
        height: sharpest.height,
        bounds: Rect::new(f64::from(sharpest.left), f64::from(sharpest.top), f64::from(sharpest.width) / resolution, f64::from(sharpest.height) / resolution),
        resolution,
        soft: Arc::new(maps),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use wavy_core::lights::{self as core, Caster, Light, V3};

    /// How much of a sun's light gets past the caster at `x`, on a plane `behind`
    /// it, `softness` and `diffusion` soft.
    fn covered(s: &Silhouette, x: f32, behind: f32, (softness, diffusion): (f32, f32), grain: f32) -> f32 {
        let mut to_local = [0f32; 16];
        (0..4).for_each(|k| to_local[k * 5] = 1.0);
        let caster = Caster {
            map: s.map.as_ptr(),
            map_stride: i64::from(s.width),
            map_width: s.width,
            map_height: s.height,
            to_local,
            to_local_flags: 0,
            normal: V3 { x: 0.0, y: 0.0, z: 1.0 },
            soft: s.soft.as_ptr(),
            soft_count: s.soft.len(),
            ..Caster::default()
        };
        let sun = Light { kind: core::SUN, shadow_darkness: 1.0, casters: &caster, caster_count: 1, softness, diffusion, ..Light::default() };
        1.0 - core::gets_through(&sun, V3 { x, y: 0.0, z: behind }, 5, grain)
    }

    /// The same maps worked out plainly, one whole plane after another.
    fn plainly(drawn: &[u8], wide: usize, fine: f64, softness: f64) -> Vec<u8> {
        let [x0, y0, x1, y1] = {
            let rows: Vec<&[u8]> = drawn.chunks_exact(wide).collect();
            let some = |x: usize| rows.iter().any(|r| r[x] != 0);
            let full = |r: &&&[u8]| r.iter().any(|&a| a != 0);
            let left = (0..wide).position(some).unwrap();
            let right = (0..wide).rposition(some).unwrap() + 1;
            let above = rows.iter().take_while(|r| !full(r)).count();
            [left, above, right, rows.len() - rows.iter().rev().take_while(|r| !full(r)).count()]
        };
        let spread = |plane: &[f32], (w, h): (usize, usize), weights: &[f32]| {
            let n = weights.len();
            let (wide, tall) = (w + n - 1, h + n - 1);
            let (mut across, mut out) = (vec![0f32; wide * h], vec![0f32; wide * tall]);
            for (y, k, x) in (0..h).flat_map(|y| (0..n).flat_map(move |k| (0..w).map(move |x| (y, k, x)))) {
                across[y * wide + x + k] += plane[y * w + x] * weights[k];
            }
            for (y, k, x) in (0..tall).flat_map(|y| (0..n).flat_map(move |k| (0..wide).map(move |x| (y, k, x)))) {
                if y >= k && y - k < h {
                    out[y * wide + x] += across[(y - k) * wide + x] * weights[k];
                }
            }
            out
        };
        let halved = |plane: &[f32], (w, h): (usize, usize)| {
            let (wide, tall) = (w.div_ceil(2), h.div_ceil(2));
            let mut out = vec![0f32; wide * tall];
            for y in 0..h {
                for (o, pair) in out[y / 2 * wide..].iter_mut().zip(plane[y * w..][..w].chunks(2)) {
                    *o += pair.iter().sum::<f32>() * 0.25;
                }
            }
            (out, (wide, tall))
        };
        let mut plane: Vec<f32> = (y0..y1).flat_map(|y| drawn[y * wide + x0..y * wide + x1].iter().map(|&a| f32::from(a))).collect();
        let (mut size, mut step, mut radius, mut count) = ((x1 - x0, y1 - y0), 1.0, softness * fine, 0);
        let far = 2.0 * size.0.max(size.1) as f64;
        let mut bytes: Vec<u8> = Vec::new();
        loop {
            while radius / step >= 2.0 * GRAIN && size.0.max(size.1) > 1 {
                (plane, size) = halved(&plane, size);
                step *= 2.0;
            }
            bytes.resize(bytes.len().next_multiple_of(APART), 0);
            bytes.extend(spread(&plane, size, &kernel(radius / step)).iter().map(|v| (v + 0.5) as u8));
            count += 1;
            if radius >= far || count == MOST {
                return bytes;
            }
            radius = (radius * 2.0).max(GRAIN);
        }
    }

    /// Row by row, and only where there is anything, they come out the same to the last bit:
    /// in one piece and shared among workers.
    #[test]
    fn maps_worked_out_row_by_row_are_the_same() {
        let mut seed = 7u32;
        let mut next = move |below: u32| {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (seed >> 8) % below.max(1)
        };
        for (round, &(w, h)) in [(1, 1), (7, 1), (1, 9), (31, 17), (64, 64), (65, 33), (200, 7), (257, 143), (640, 300)].iter().cycle().take(45).enumerate() {
            // Boxes, full and not, some soft along a side, and nothing between them.
            let mut drawn = vec![0u8; w * h];
            for _ in 0..1 + next(5) {
                let (x, y) = (next(w as u32) as usize, next(h as u32) as usize);
                let (right, below) = ((x + 1 + next(w as u32) as usize).min(w), (y + 1 + next(h as u32) as usize).min(h));
                let (full, slope) = ([255, 255, 1 + next(255)][next(3) as usize], next(2) * next(90));
                for (at, row) in (y..below).map(|row| (x..right, row)).flat_map(|(xs, row)| xs.map(move |x| (x, row))) {
                    drawn[row * w + at] = full.saturating_sub((at - x) as u32 * slope).max(u32::from(drawn[row * w + at])) as u8;
                }
            }
            if round % 5 == 4 {
                drawn.iter_mut().for_each(|a| *a = next(256) as u8);
            }
            if drawn.iter().all(|&a| a == 0) {
                assert!(thrown(&drawn, w, (0.0, 0.0), 1.0, 0.0).is_none());
                continue;
            }
            for (fine, softness) in [(1.0, 0.0), (0.7, 0.0), (1.0, 2.3), (1.0, 3.0), (0.25, 17.0), (1.4, 60.0)] {
                let made = thrown(&drawn, w, (0.0, 0.0), fine, softness).expect("a shadow");
                assert_eq!(*made.map, plainly(&drawn, w, fine, softness), "{w} x {h}, {fine} fine, {softness} soft");
            }
        }
    }

    /// How long they take, of a shape as large as they come: run by hand.
    #[test]
    #[ignore]
    fn the_time_of_the_maps() {
        let (w, h) = (1500usize, 900usize);
        let mut drawn = vec![0u8; w * h];
        for (y, row) in drawn.chunks_exact_mut(w).enumerate() {
            for (x, a) in row.iter_mut().enumerate() {
                let (dx, dy) = ((x as f64 - 750.0) / 740.0, (y as f64 - 450.0) / 440.0);
                let arm = (dy - 0.6 * (dx * 5.0).sin()).abs() < 0.28 && dx.abs() < 0.98;
                *a = if arm { 255 } else { 0 };
            }
        }
        for softness in [0.0, 4.0] {
            let mut each = Vec::new();
            for _ in 0..60 {
                let began = std::time::Instant::now();
                let made = thrown(&drawn, w, (0.0, 0.0), 1.0, softness).expect("a shadow");
                each.push(began.elapsed().as_secs_f64() * 1e3);
                std::hint::black_box(made.map.len());
            }
            each.sort_by(f64::total_cmp);
            println!("softness {softness}: {:.2} ms, no less than {:.2}", each[30], each[0]);
        }
    }

    /// A plane that ends at x = 0, 400 units of it to the left.
    fn edge(softness: f64) -> Silhouette {
        let fine = fineness(400.0, softness, 2.0);
        let (w, h) = ((400.0 * fine) as usize, (400.0 * fine) as usize);
        thrown(&vec![255; w * h], w, (-400.0, -200.0), fine, softness).expect("a shadow")
    }

    /// An edge's shadow is as wide as its softness and how far behind it falls have
    /// it: a third of the way in and out where a blur of that radius has it. (Three
    /// boxes as wide as the radius: 0.3 of it out from the edge, a sixth is left.)
    #[test]
    fn a_shadow_softens_with_how_far_behind_it_falls() {
        // The mean of three boxes' sum past x, for boxes of width r.
        let past = |x: f64, r: f64| {
            let u = x / r;
            // (The third integral of three boxes, by numbers.)
            let n = 200;
            let mut sum = 0.0;
            for i in 0..n {
                for j in 0..n {
                    let (a, b) = ((f64::from(i) + 0.5) / f64::from(n) - 0.5, (f64::from(j) + 0.5) / f64::from(n) - 0.5);
                    sum += (0.5 - (u - a - b)).clamp(0.0, 1.0);
                }
            }
            sum / f64::from(n * n)
        };
        let mut worst = 0f64;
        for softness in [0.0, 5.0, 24.0] {
            let s = edge(softness);
            println!("softness {softness}: {} maps, {} KB", s.soft.len(), s.map.len() / 1024);
            for behind in [0.0f32, 40.0, 90.0, 200.0] {
                let r = softness + 0.5 * f64::from(behind);
                if r < 4.0 {
                    continue;
                }
                for k in -6..=6 {
                    let x = f64::from(k) * r / 5.0;
                    let (got, want) = (f64::from(covered(&s, x as f32, behind.max(0.1), (softness as f32, 0.5), 0.0)), past(x, r));
                    worst = worst.max((got - want).abs());
                    assert!((got - want).abs() < 0.045, "softness {softness}, {behind} behind, {x:.1} past the edge: {got:.3}, not {want:.3}");
                }
            }
        }
        println!("no farther than {worst:.3} from it");
    }

    /// A point of a layer as it stands at one moment and where it is thrown onto the
    /// layer as it stands at another are on one way of the light's.
    #[test]
    fn a_layer_is_thrown_onto_where_it_lies_at_the_frame() {
        let placed = |x: f32, z: f32, turn: f32, lean: f32| {
            let mut m = Matrix4::from_transform(&Transform::identity());
            m.translate(x, 90.0, z);
            m.rotate(turn, 0.0, 1.0, 0.0);
            m.rotate(lean, 1.0, 0.0, 0.0);
            m.scale(1.5, 0.75, 1.0);
            m
        };
        let now = placed(150.0, -120.0, 20.0, 0.0);
        for kind in [core::POINT, core::SUN] {
            let by = Cast { layer: 0, frame: 0.0, kind, position: [60.0, -40.0, -500.0], direction: [0.2, 0.3, 0.9], softness: 0.0 };
            for then in [placed(137.0, -120.0, 20.0, 0.0), placed(160.0, -90.0, 28.0, 0.0), placed(150.0, -120.0, 20.0, -15.0)] {
                let onto = thrown_onto(&by, &then, &now).expect("not edge on");
                for at in [(-35.0, -35.0), (35.0, -20.0), (10.0, 35.0)] {
                    let p = Plane::of(&then).at(at);
                    let q = Plane::of(&now).at(onto.map(at.0, at.1));
                    let way = if kind == core::SUN { by.direction } else { minus(p, by.position) };
                    let off = cross(minus(q, p), way);
                    let far = (dot(off, off) / dot(way, way)).sqrt();
                    assert!(far < 1e-2, "{at:?} is thrown {far} beside the light's way");
                }
            }
        }
    }

    /// Sharp, it is as sharp as it was drawn; seen by large pixels, the mean over
    /// each of them; and past the softest of its maps it goes on thinning out.
    #[test]
    fn a_shadow_is_read_no_finer_than_a_pixel_shows() {
        let s = edge(0.0);
        assert!(covered(&s, -1.0, 1.0, (0.0, 0.0), 0.0) > 0.99 && covered(&s, 1.0, 1.0, (0.0, 0.0), 0.0) < 0.01);
        // A pixel 20 across, its middle 5 past the edge: a quarter of it is in the
        // shadow, of what is as wide and falls off to its sides a fifth.
        let some = covered(&s, 5.0, 1.0, (0.0, 0.0), 20.0);
        assert!((some - 0.193).abs() < 0.02, "{some}");
        let far = |behind: f32| covered(&s, -200.0, behind, (0.0, 1.0), 0.0);
        let (near, twice) = (far(4000.0), far(8000.0));
        assert!(near < 0.2 && (twice / near - 0.25).abs() < 0.03, "{near} {twice}");
    }
}
