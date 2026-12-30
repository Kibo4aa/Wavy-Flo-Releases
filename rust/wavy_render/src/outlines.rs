//! A shape as the card draws it. Its outline and its stroke's are made once, in
//! the layer's own space, and cut up there into the plots that hold anything
//! (wavy_gpu's plots.rs); wherever a copy of it goes at whatever moment of the
//! shutter, turned or seen in perspective, is only told with it. So a repeater's
//! twenty-four copies at forty-eight moments are one outline, and the next
//! frame's are the same one: it is kept by all it is made of, for every lane.
//!
//! How finely its curves are cut into lines goes by how large it is seen: made
//! for twice as large as the last ones, so that something that grows as it comes
//! nearer is made anew a few times, not at every moment.

use std::cell::RefCell;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::sync::{Arc, LazyLock, Mutex, PoisonError};

use tiny_skia::{LineCap, LineJoin, Path, PathSegment, Point, Stroke, Transform as Sk};
use wavy_core::project::transform::Transform;
use wavy_core::project::frame::Frames;
use wavy_core::project::{slot, Layer};
use wavy_gpu::{Paint, Plots, Stroked, What};

use crate::seen::Lies;
use crate::shapegradient::Ink;
use crate::shapes::{self, Prepared};
use crate::taper::Taper;
use crate::Placed;

/// How far the lines a curve is cut into may stray from it, and how far the
/// ones that are nearly one may be from it, in pixels at the size they are made
/// for: together no more than bands.rs allows itself.
const TOLERANCE: f32 = 0.08;
const ONE_LINE: f32 = 0.02;

/// An outline cut up for one size, and the lines it was made of (fill, stroke).
pub(crate) struct Cast {
    plots: Arc<Plots>,
    lines: [Vec<[f32; 4]>; 2],
}

/// How large it is seen, and how far a pixel reaches there across and down:
/// powers of two.
type Size = [i32; 3];

/// A layer's shape at one of its moments, wherever it goes.
pub(crate) struct Shape<'a> {
    frames: &'a Frames<'a>,
    li: usize,
    t: f64,
    /// Its outline in its own space, and all it and its stroke are made of.
    path: Path,
    mark: u64,
    pen: Option<Pen>,
    filled: bool,
    mode: i32,
    /// What it is painted with.
    inks: (Option<Ink>, Ink),
    /// The sizes had already.
    had: RefCell<Vec<(Size, Option<Arc<Cast>>)>>,
}

/// What its stroke is made with.
struct Pen {
    stroke: Stroke,
    taper: Option<Taper>,
    dashes: (f64, f64, f64),
    /// The space it is made in: the layer's stretch.
    metric: Option<(Sk, Sk)>,
}

/// Where a shape went.
pub(crate) enum Put {
    /// Drawn in this box of the frame.
    There(Box<Laid>, [u32; 4]),
    /// Nothing of it shows.
    Nothing,
    /// It cannot be told the card so.
    Not,
}

/// A shape put somewhere.
pub(crate) struct Laid {
    cast: Arc<Cast>,
    /// What takes its outline to the frame, and where its inks lie there.
    place: [f64; 9],
    lies: Lies,
    inks: (Option<Ink>, Ink),
    mode: i32,
}

/// How a stroke goes onto a fill, or onto what is not filled.
pub(crate) fn stroked(mode: i32, filled: bool) -> Stroked {
    match mode {
        0 => Stroked::Inside,
        1 if filled => Stroked::Under,
        1 => Stroked::Outside,
        _ => Stroked::Over,
    }
}

/// An ink as the card has it, `back` what takes a pixel to its space.
pub(crate) fn painted(ink: &Ink, back: Option<[f32; 9]>) -> Paint {
    match (ink, back) {
        (Ink::Ramp(ramp), Some(back)) => Paint::Ramp { ramp: ramp.clone(), back },
        // (A gradient that cannot be put anywhere is not drawn.)
        (Ink::Ramp(_), None) => Paint::Colour([0.0; 4]),
        (Ink::Colour(c), _) => {
            let c = c.premultiply();
            Paint::Colour([c.red(), c.green(), c.blue(), c.alpha()])
        }
    }
}

/// The stretch in what a layer lands by, whichever way it is turned: a stroke
/// is the same drawn before it is turned as after.
fn stretch_alone(m: Sk) -> Option<(Sk, Sk)> {
    let (a, b, c, d) = (f64::from(m.sx), f64::from(m.ky), f64::from(m.kx), f64::from(m.sy));
    let (p, q, r, s) = (a * a + b * b, c * c + d * d, a * c + b * d, (a * d - b * c).abs());
    let whole = (p + q + 2.0 * s).sqrt();
    // (Rounded: turned a little further it is still the same.)
    let part = |v: f64| ((v / whole) * f64::from(1 << 20)).round() as f32 / (1 << 20) as f32;
    let own = Sk::from_row(part(p + s), part(r), part(r), part(q + s), 0.0, 0.0);
    Some((own, own.invert()?))
}

impl<'a> Shape<'a> {
    /// None where the layer has nothing to draw.
    pub(crate) fn of(l: &'a Layer, frames: &'a Frames<'a>, li: usize, t: f64) -> Option<Shape<'a>> {
        let steps = shapes::geometry(l, frames, li, t);
        if steps.is_empty() {
            return None;
        }
        let own = Transform::identity();
        let path = shapes::built(&steps, 0.0, &Placed { world: &own, view: Sk::identity() }).finish()?;
        let filled = l.shape_closed && l.shape_fill;
        let closed = l.shape_closed && !shapes::trim_active(frames, li, t);
        let mode = if closed { l.stroke_mode } else { 2 };
        let mut h = std::collections::hash_map::DefaultHasher::new();
        path.points().iter().for_each(|p| (p.x.to_bits(), p.y.to_bits()).hash(&mut h));
        path.verbs().iter().for_each(|v| (*v as u8).hash(&mut h));
        (filled, mode).hash(&mut h);
        let pen = crate::shapegradient::strokes(l).then(|| {
            let width = if mode == 2 { l.stroke_width } else { l.stroke_width * 2.0 };
            let v = |at: usize| crate::modifiers::drawn(frames, li, at, t);
            let line_cap = if l.shape_stroke_cap == 1 { LineCap::Butt } else { LineCap::Round };
            let pen = Pen {
                stroke: Stroke { width: width as f32, line_cap, line_join: LineJoin::Miter, miter_limit: 2.0, dash: shapes::dashes_of(frames, li, t) },
                taper: Taper::of(frames, li, t),
                dashes: (v(slot::SHAPE_DASH), v(slot::SHAPE_DASH_GAP), v(slot::SHAPE_DASH_OFFSET)),
                metric: shapes::layer_metric(l, frames, li, t).and_then(stretch_alone),
            };
            (width.to_bits(), l.shape_stroke_cap == 1).hash(&mut h);
            [pen.dashes.0, pen.dashes.1, pen.dashes.2].map(f64::to_bits).hash(&mut h);
            pen.taper.as_ref().map(|t| t.numbers().map(f64::to_bits)).hash(&mut h);
            pen.metric.map(|(m, _)| [m.sx, m.ky, m.kx, m.sy].map(f32::to_bits)).hash(&mut h);
            pen
        });
        let inks = shapes::inks_of(l, frames, li, t, filled);
        Some(Shape { frames, li, t, path, mark: h.finish(), pen, filled, mode, inks, had: RefCell::default() })
    }

    /// It in a frame `size` large, in the colours of `faded` where they are
    /// others than the layer's own.
    pub(crate) fn put(&self, faded: Option<&Layer>, at: &Placed, size: (u32, u32)) -> Put {
        let place = at.rows();
        let [a, b, c, d, e, f, g, h, i] = place;
        // Its outline with room for its stroke, wherever that may end.
        let o = self.path.bounds();
        let room = self.pen.as_ref().map_or(0.0, |pen| {
            let least = pen.metric.map_or(1.0, |(_, back)| 1.0 + back.sx.abs().max(back.sy.abs()) + back.kx.abs());
            pen.stroke.width * least
        });
        let bounds = [o.left() - room, o.top() - room, o.right() + room, o.bottom() + room];
        let Some((reach, steep)) = wavy_gpu::reach_in(&place, bounds) else { return Put::Not };
        let power = |v: f64| v.log2().ceil();
        let own = [power(steep), power(reach[0]), power(reach[1])];
        if own.iter().any(|k| !(k.abs() < 60.0)) {
            return Put::Not;
        }
        let Some(cast) = self.cast(own.map(|k| k as i32)) else { return Put::Nothing };
        // The box it lands in.
        let [x0, y0, x1, y1] = cast.plots.bounds().map(f64::from);
        let corners = [(x0, y0), (x1, y0), (x0, y1), (x1, y1)].map(|(x, y)| {
            let ahead = g * x + h * y + i;
            ((a * x + b * y + c) / ahead, (d * x + e * y + f) / ahead)
        });
        let held = |v: f64, most: u32| v.clamp(0.0, f64::from(most)) as u32;
        const HAIR: f64 = 1.0 / 64.0;
        let least = |k: fn(&(f64, f64)) -> f64| corners.iter().map(k).fold(f64::MAX, f64::min);
        let most = |k: fn(&(f64, f64)) -> f64| corners.iter().map(k).fold(f64::MIN, f64::max);
        let covers = [
            held((least(|c| c.0) - HAIR).floor(), size.0),
            held((least(|c| c.1) - HAIR).floor(), size.1),
            held((most(|c| c.0) + HAIR).ceil(), size.0),
            held((most(|c| c.1) + HAIR).ceil(), size.1),
        ];
        if covers[2] <= covers[0] || covers[3] <= covers[1] {
            return Put::Nothing;
        }
        let inks = faded.map_or_else(|| self.inks.clone(), |l| shapes::inks_of(l, self.frames, self.li, self.t, self.filled));
        Put::There(Box::new(Laid { cast, place, lies: Lies::of(at), inks, mode: self.mode }), covers)
    }

    /// Its outlines cut up for a size; none where nothing of them is drawn.
    fn cast(&self, size: Size) -> Option<Arc<Cast>> {
        if let Some((_, had)) = self.had.borrow().iter().rev().find(|(of, _)| *of == size) {
            return had.clone();
        }
        let key = (self.mark, size);
        // (Let go of before it may be asked for again.)
        let known = kept().get(key);
        let cast = match known {
            Some(known) => known,
            None => {
                let made = self.cut(size).map(Arc::new);
                kept().put(key, made.clone());
                made
            }
        };
        self.had.borrow_mut().push((size, cast.clone()));
        cast
    }

    fn cut(&self, [fine, across, down]: Size) -> Option<Cast> {
        let fine = 2f32.powi(fine);
        // (Its own outline cuts a stroke though it is not filled.)
        let needed = self.filled || self.pen.is_some() && self.mode != 2;
        let fill = if needed { lines_of(&self.path, fine) } else { Vec::new() };
        let stroke = self.pen.as_ref().and_then(|pen| {
            let shaped = match pen.metric {
                Some((metric, _)) => self.path.clone().transform(metric)?,
                None => self.path.clone(),
            };
            let outline = match &pen.taper {
                Some(taper) => {
                    let (dash, gap, offset) = pen.dashes;
                    crate::taper::stroke(&shaped, f64::from(pen.stroke.width), taper, pen.stroke.line_cap != LineCap::Butt, dash, gap, offset, 0.75 / f64::from(fine))
                }
                None => {
                    let dashed = match &pen.stroke.dash {
                        Some(dash) => shapes::opened(&shaped)?.dash(dash, fine)?,
                        None => shaped,
                    };
                    dashed.stroke(&pen.stroke, fine)
                }
            }?;
            match pen.metric {
                Some((_, back)) => outline.transform(back),
                None => Some(outline),
            }
        });
        let stroke = stroke.map_or_else(Vec::new, |s| lines_of(&s, fine));
        let plots = Plots::of(Some(&fill), Some(&stroke), stroked(self.mode, self.filled), self.filled, [across, down].map(|k| 2f64.powi(k)))?;
        Some(Cast { plots: Arc::new(plots), lines: [fill, stroke] })
    }
}

impl Laid {
    /// It for the card to draw within box `b` of the frame.
    pub(crate) fn on_the_card(&self, b: [u32; 4]) -> What {
        let back = self.lies.back(b);
        let (x, y) = (f64::from(b[0]), f64::from(b[1]));
        // Counted from the corner of its box, and about one a pixel's depth.
        let [c0, c1, c2, d0, d1, d2, e0, e1, e2] = self.place;
        let bounds = self.cast.plots.bounds().map(f64::from);
        let ahead = e0 * (bounds[0] + bounds[2]) / 2.0 + e1 * (bounds[1] + bounds[3]) / 2.0 + e2;
        let place = [c0 - x * e0, c1 - x * e1, c2 - x * e2, d0 - y * e0, d1 - y * e1, d2 - y * e2, e0, e1, e2].map(|v| (v / ahead) as f32);
        let fill = self.inks.0.as_ref().map_or(Paint::Colour([0.0; 4]), |ink| painted(ink, back));
        What::Shape { plots: self.cast.plots.clone(), place, fill, stroke: painted(&self.inks.1, back), stroked: stroked(self.mode, self.inks.0.is_some()) }
    }

    /// The same made ready to be drawn here.
    pub(crate) fn here(&self) -> Prepared {
        let [fill, stroke] = [0, 1].map(|k| shapes::placed(&self.cast.lines[k], &self.place));
        Prepared::of_lines(fill, stroke, &self.inks, self.lies, self.mode)
    }
}

/// A path's outlines as lines, every contour closed: its curves cut into as few
/// as keep near them drawn `fine` pixels to a unit.
fn lines_of(path: &Path, fine: f32) -> Vec<[f32; 4]> {
    let tolerance = TOLERANCE / fine;
    let mut out = Vec::with_capacity(path.len() * 2);
    let mut contour: Vec<[f32; 2]> = Vec::new();
    let mut last = Point::zero();
    let mut start = Point::zero();
    for segment in path.segments() {
        match segment {
            PathSegment::MoveTo(p) => {
                close(&mut contour, fine, &mut out);
                contour.push([p.x, p.y]);
                (last, start) = (p, p);
            }
            PathSegment::LineTo(p) => {
                contour.push([p.x, p.y]);
                last = p;
            }
            // (How many: Wang's bounds, as bands.rs has them.)
            PathSegment::QuadTo(c, p) => {
                let far = (last.x - 2.0 * c.x + p.x).hypot(last.y - 2.0 * c.y + p.y);
                let n = (far / (4.0 * tolerance)).sqrt().ceil().clamp(1.0, 1024.0) as u32;
                for i in 1..n {
                    let s = i as f32 / n as f32;
                    let r = 1.0 - s;
                    contour.push([r * r * last.x + 2.0 * r * s * c.x + s * s * p.x, r * r * last.y + 2.0 * r * s * c.y + s * s * p.y]);
                }
                contour.push([p.x, p.y]);
                last = p;
            }
            PathSegment::CubicTo(c, d, p) => {
                let one = (last.x - 2.0 * c.x + d.x).hypot(last.y - 2.0 * c.y + d.y);
                let two = (c.x - 2.0 * d.x + p.x).hypot(c.y - 2.0 * d.y + p.y);
                let n = (0.75 * one.max(two) / tolerance).sqrt().ceil().clamp(1.0, 1024.0) as u32;
                for i in 1..n {
                    let s = i as f32 / n as f32;
                    let r = 1.0 - s;
                    let k = [r * r * r, 3.0 * r * r * s, 3.0 * r * s * s, s * s * s];
                    contour.push([k[0] * last.x + k[1] * c.x + k[2] * d.x + k[3] * p.x, k[0] * last.y + k[1] * c.y + k[2] * d.y + k[3] * p.y]);
                }
                contour.push([p.x, p.y]);
                last = p;
            }
            PathSegment::Close => last = start,
        }
    }
    close(&mut contour, fine, &mut out);
    out
}

/// A contour's points put with the lines, those left out that a straight line
/// goes by.
fn close(contour: &mut Vec<[f32; 2]>, fine: f32, out: &mut Vec<[f32; 4]>) {
    contour.dedup();
    while contour.len() > 1 && contour.first() == contour.last() {
        contour.pop();
    }
    if contour.len() < 3 {
        contour.clear();
        return;
    }
    let near = ONE_LINE / fine;
    let off = |p: [f32; 2], a: [f32; 2], b: [f32; 2]| {
        let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
        let long = dx.hypot(dy);
        // (Past its ends it is not on it.)
        let along = (p[0] - a[0]) * dx + (p[1] - a[1]) * dy;
        if !(long > 0.0) || along < 0.0 || along > long * long { f32::MAX } else { ((p[0] - a[0]) * dy - (p[1] - a[1]) * dx).abs() / long }
    };
    // As many points on as one line does for, begun at the first.
    let many = contour.len();
    let mut kept: Vec<[f32; 2]> = Vec::with_capacity(many);
    let mut from = 0;
    kept.push(contour[0]);
    while from < many {
        let mut to = from + 1;
        while to < many && to - from < 16 && contour[from + 1..=to].iter().all(|p| off(*p, contour[from], contour[(to + 1) % many]) <= near) {
            to += 1;
        }
        if to < many {
            kept.push(contour[to]);
        }
        from = to;
    }
    let points = if kept.len() < 3 { &*contour } else { &kept };
    out.extend(points.iter().zip(points.iter().cycle().skip(1)).map(|(a, b)| [a[0], a[1], b[0], b[1]]));
    contour.clear();
}

/// The outlines cut up so far, by what they are made of and their size.
#[derive(Default)]
struct Kept {
    casts: HashMap<(u64, Size), (Option<Arc<Cast>>, u64)>,
    held: usize,
    clock: u64,
}

/// What they may hold, in bytes.
const MOST: usize = 96 << 20;

fn kept() -> std::sync::MutexGuard<'static, Kept> {
    static KEPT: LazyLock<Mutex<Kept>> = LazyLock::new(Mutex::default);
    KEPT.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Kept {
    fn get(&mut self, key: (u64, Size)) -> Option<Option<Arc<Cast>>> {
        self.clock += 1;
        let clock = self.clock;
        self.casts.get_mut(&key).map(|(cast, used)| {
            *used = clock;
            cast.clone()
        })
    }

    fn put(&mut self, key: (u64, Size), cast: Option<Arc<Cast>>) {
        let bytes = |cast: &Option<Arc<Cast>>| 128 + cast.as_ref().map_or(0, |c| c.plots.bytes() + (c.lines[0].len() + c.lines[1].len()) * 16);
        self.clock += 1;
        self.held += bytes(&cast);
        if let Some((was, _)) = self.casts.insert(key, (cast, self.clock)) {
            self.held -= bytes(&was);
        }
        if self.held > MOST {
            // Those not asked for the longest let go of, half of all.
            let mut used: Vec<u64> = self.casts.values().map(|(_, used)| *used).collect();
            let middle = used.len() / 2;
            let least = *used.select_nth_unstable(middle).1;
            self.casts.retain(|_, (_, used)| *used >= least);
            self.held = self.casts.values().map(|(cast, _)| bytes(cast)).sum();
        }
    }
}
