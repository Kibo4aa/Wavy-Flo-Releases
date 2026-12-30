//! What the moments of a shutter lay, noted rather than laid: a layer's kept
//! picture and where a moment puts it, a shape made ready where it lands, the
//! part of the frame anything else drew in. All of them are then laid a few
//! rows of the frame at a time -- each moment's drawn over one another, faded
//! and summed where the processor keeps them close -- and their mean is laid
//! once those rows are whole.
//!
//! The sums are those of a frame drawn for each moment and added up
//! (shutter.rs), so the same pixels come out. For a layer as large as the frame
//! those took ten times as long on their way to memory and back as being drawn.
//!
//! One that is blended is blended there too, from its sums or moment by moment
//! (once.rs), with the rows of the frame that lie beneath.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use rayon::prelude::*;
use tiny_skia::{FilterQuality, Pixmap, PixmapMut};
use wavy_core::composite::{self, Kind};
use wavy_gpu::Still;

use crate::between;
use crate::blend::{self, Mode, NORMAL};
use crate::filled::{self, nought, Filled};
use crate::lay::{self, Dress, With};
use crate::once::{self, Summed};
use crate::outlines::Laid;
use crate::raster::{Ready, Way};
use crate::shapes::Prepared;
use crate::share;

/// Rows of the frame summed together: as many as filled.rs looks at at once,
/// and more of them for shapes, whose outlines are gone through for each.
const STRIP: usize = filled::BAND;
/// So many things to lay are made ready on the workers.
const MANY: usize = 512;
const STRIP_OF_SHAPES: usize = 32;
/// Bytes looked at together for whether there is anything to add.
const STRETCH: usize = 64;
/// What the pictures of the moments noted may hold, in bytes, before they are
/// summed.
const MOST: usize = 256 << 20;

/// What a moment lays, one over the other.
pub(crate) enum Thing {
    Picture { picture: Arc<Still>, way: Way, quality: FilterQuality },
    /// A shape still to be drawn, and the box of the frame it is drawn in.
    Shape(Box<Prepared>, [u32; 4]),
    /// The same as the card is told of it.
    Laid(Box<Laid>, [u32; 4]),
}

pub(crate) struct Place {
    pub(crate) thing: Thing,
    /// Its fog and its opacity.
    pub(crate) dress: Option<Dress>,
    /// The opacity, 0 to 255, its moment is added at where it lays nothing
    /// else.
    pub(crate) fade: u32,
}

impl Place {
    /// A picture as large as the frame, as it is.
    pub(crate) fn whole(picture: Arc<Still>) -> Place {
        Place { thing: Thing::Picture { picture, way: Way::Put(0, 0), quality: FilterQuality::Nearest }, dress: None, fade: 255 }
    }

    /// Whether the card has it and memory has not.
    fn is_away(&self) -> bool {
        matches!(&self.thing, Thing::Picture { picture, .. } if !picture.is_here())
    }

    /// How many bytes of a frame it is laid on.
    fn covers(&self, frame: (u32, u32)) -> usize {
        let area = |b: [usize; 4]| b[2].saturating_sub(b[0]) * b[3].saturating_sub(b[1]) * 4;
        match &self.thing {
            Thing::Picture { picture, way, quality } => way.lies(frame, (picture.width(), picture.height()), *quality).map_or(0, |lies| area(lies.covers)),
            Thing::Shape(_, b) | Thing::Laid(_, b) => area(b.map(|v| v as usize)),
        }
    }

    /// The same picture once more in the same place; none of anything else.
    pub(crate) fn again(&self) -> Option<Place> {
        let Thing::Picture { picture, way, quality } = &self.thing else { return None };
        Some(Place { thing: Thing::Picture { picture: picture.clone(), way: way.clone(), quality: *quality }, dress: self.dress.clone(), fade: self.fade })
    }

    /// A part of the frame as it was drawn, its top left at (x, y).
    pub(crate) fn part(own: Pixmap, (x, y): (u32, u32)) -> Place {
        Place { thing: Thing::Picture { picture: Arc::new(own.into()), way: Way::Put(x as i32, y as i32), quality: FilterQuality::Nearest }, dress: None, fade: 255 }
    }
}

/// The most that so many moments cut out of the frame may hold where more than
/// half of it is cut out each time.
const CUT: usize = 64 << 20;

/// Whether moments like this one, `cut` bytes of which were drawn on the frame
/// here, are worth noting. Not where that is most of the frame and there is
/// little else: it goes to memory and back all the same. But where the card lays
/// a good deal besides, that is no work here; and what the card holds already
/// would be fetched from there first, laid here, and wait in line behind all the
/// frames the card is asked for at the time.
pub(crate) fn worth_noting(moment: &[Place], cut: usize, frame: (u32, u32), samples: usize) -> bool {
    if cut * 2 <= frame.0 as usize * frame.1 as usize * 4 {
        return true;
    }
    if !crate::staged::on() {
        return false;
    }
    let besides = || moment.iter().map(|place| place.covers(frame)).sum::<usize>().saturating_sub(cut);
    cut * samples <= CUT && (moment.iter().any(Place::is_away) || besides() * 4 >= cut)
}

/// The moments noted so far, and what their pictures hold.
#[derive(Default)]
pub(crate) struct Noted {
    moments: Vec<Vec<Place>>,
    seen: HashSet<usize>,
    held: usize,
}

impl Noted {
    /// What was noted, moment by moment.
    pub(crate) fn taken(self) -> Vec<Vec<Place>> {
        self.moments
    }

    pub(crate) fn push(&mut self, moment: Vec<Place>) {
        for place in &moment {
            if let Thing::Picture { picture, .. } = &place.thing {
                // (One on the card is the card's to find room for.)
                if self.seen.insert(Arc::as_ptr(picture) as usize) && picture.is_here() {
                    self.held += picture.bytes();
                }
            }
        }
        self.moments.push(moment);
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.moments.is_empty()
    }

    /// Whether they hold as much as they may: to be summed now.
    pub(crate) fn full(&self) -> bool {
        self.held > MOST
    }

    /// Added to the sums of a frame like the canvas, on which they are to be laid
    /// in `mode`, and noted no more. The box they drew in.
    pub(crate) fn add(&mut self, sums: &mut [u16], summed: Summed, canvas: &Pixmap, mode: Mode) -> Option<[u32; 4]> {
        let noted = std::mem::take(self);
        let strips = Strips::of(&noted.moments, (canvas.width(), canvas.height()))?;
        let row = strips.width * 4;
        let stride = row * summed.rows();
        let [_, y0, _, y1] = strips.reach.map(|v| v as usize);
        let add = |work: &mut Work, k: usize, sums: &mut [u16]| {
            let top = y0 + k * strips.rows;
            let bottom = top + sums.len() / stride;
            if summed == Summed::Each {
                strips.add_changes(work, sums, &canvas.data()[top * row..bottom * row], top, mode);
            } else {
                strips.add(work, sums, summed, top, bottom);
            }
        };
        share::chunks_with(&mut sums[y0 * stride..y1 * stride], strips.rows * stride, || strips.work(summed == Summed::Each), add);
        Some(strips.reach)
    }

    /// Their mean laid on the canvas (`lay_mean`).
    pub(crate) fn lay_mean(&self, canvas: &mut Pixmap, samples: usize, mode: Mode) -> Option<[u32; 4]> {
        lay_mean(&self.moments, canvas, samples, mode)
    }

    /// The sums of them, for their mean to be laid later.
    pub(crate) fn sums(&self, frame: (u32, u32), summed: Summed) -> Option<Kept> {
        let strips = Strips::of(&self.moments, frame)?;
        let [x0, y0, x1, y1] = strips.reach.map(|v| v as usize);
        let (row, wide) = (strips.width * 4, (x1 - x0) * 4);
        let mut sums = vec![0u16; wide * summed.rows() * (y1 - y0)];
        let add = |(work, sums): &mut (Work, Vec<u16>), k: usize, own: &mut [u16]| {
            let top = y0 + k * strips.rows;
            let Some((a, b)) = strips.add(work, sums, summed, top, top + own.len() / (wide * summed.rows())) else { return };
            for (own, sums) in own.chunks_exact_mut(wide).zip(sums.chunks_exact_mut(row)) {
                own[(a - x0) * 4..(b - x0) * 4].copy_from_slice(&sums[a * 4..b * 4]);
                sums[a * 4..b * 4].fill(0);
            }
        };
        let begin = || (strips.work(false), vec![0u16; strips.rows * row * summed.rows()]);
        strips.shared(&mut sums, strips.rows * wide * summed.rows(), begin, add);
        Some(Kept { sums, within: strips.reach })
    }
}

/// The moments of a layer that is to be blended later, summed: the box of the
/// frame they drew in, and the sums of what is in it.
pub(crate) struct Kept {
    pub(crate) sums: Vec<u16>,
    pub(crate) within: [u32; 4],
}

impl Kept {
    /// Box `within` of the sums of a frame `width` wide, which is left clear.
    pub(crate) fn cut(sums: &mut [u16], width: u32, summed: Summed, within: [u32; 4]) -> Kept {
        let [x0, y0, x1, y1] = within.map(|v| v as usize);
        let row = width as usize * 4;
        let rows = &mut sums[y0 * row * summed.rows()..y1 * row * summed.rows()];
        let mut own = Vec::with_capacity((x1 - x0) * 4 * summed.rows() * (y1 - y0));
        for sums in rows.chunks_exact_mut(row) {
            own.extend_from_slice(&sums[x0 * 4..x1 * 4]);
            sums[x0 * 4..x1 * 4].fill(0);
        }
        Kept { sums: own, within }
    }

    /// The mean of so many moments blended with what lies on the canvas. The box
    /// it changed.
    pub(crate) fn lay(mut self, canvas: &mut Pixmap, samples: usize, mode: Mode) -> [u32; 4] {
        let [x0, y0, x1, y1] = self.within.map(|v| v as usize);
        let (row, wide) = (canvas.width() as usize * 4, (x1 - x0) * 4);
        let stride = wide * Summed::of(mode, samples).rows();
        share::rows2(&mut canvas.data_mut()[y0 * row..y1 * row], row, &mut self.sums, stride, x1 - x0, #[inline(always)] |_, under, sums| {
            for (under, sums) in under.chunks_exact_mut(row).zip(sums.chunks_exact_mut(stride)) {
                let (sums, past) = sums.split_at_mut(wide);
                once::lay(mode, &mut under[x0 * 4..x1 * 4], sums, past.get_mut(..wide), samples);
            }
        });
        self.within
    }
}

/// The mean of `samples` moments, these all that drew anything, laid on the
/// canvas in any mode but Reveal Below. The box it may have changed.
pub(crate) fn lay_mean(moments: &[Vec<Place>], canvas: &mut Pixmap, samples: usize, mode: Mode) -> Option<[u32; 4]> {
    let strips = Strips::of(moments, (canvas.width(), canvas.height()))?;
    #[cfg(test)]
    LAID.with(|n| n.set(n.get() + 1));
    let (width, row) = (strips.width, strips.width * 4);
    let divided = between::Mean::of(samples as u64);
    let summed = Summed::of(mode, samples);
    let [_, y0, _, y1] = strips.reach.map(|v| v as usize);
    let lay = |(work, sums): &mut (Work, Vec<u16>), k: usize, strip: &mut [u8]| {
        let top = y0 + k * strips.rows;
        let tall = strip.len() / row;
        if summed == Summed::Each {
            strips.blend(work, sums, strip, top, samples, mode);
            return;
        }
        let Some((x0, x1)) = strips.add(work, sums, summed, top, top + tall) else { return };
        if mode != NORMAL {
            wavy_lanes::at_best(#[inline(always)] || {
                for (under, sums) in strip.chunks_exact_mut(row).zip(sums.chunks_exact_mut(row * summed.rows())) {
                    let (sums, past) = sums.split_at_mut(row);
                    once::lay(mode, &mut under[x0 * 4..x1 * 4], &mut sums[x0 * 4..x1 * 4], past.get_mut(x0 * 4..x1 * 4), samples);
                }
            });
            return;
        }
        wavy_lanes::at_best(#[inline(always)] || {
            for (mean, sums) in work.read.chunks_exact_mut(width).zip(sums.chunks_exact_mut(row)).take(tall) {
                let sums = &mut sums[x0 * 4..x1 * 4];
                divided.read(sums, bytes_of(&mut mean[x0..x1]));
                sums.fill(0);
            }
        });
        // SAFETY: `tall` rows of `width` pixels each, four bytes a pixel; the
        // canvas's borrowed whole, the mean's this thread's own.
        unsafe {
            composite::composite(
                strip.as_mut_ptr(),
                row as isize,
                Kind::Rgba8888,
                width as i32,
                tall as i32,
                work.read.as_ptr() as *const u8,
                row as isize,
                Kind::Rgba8888,
                width as i32,
                tall as i32,
                0,
                0,
                [x0 as i32, 0, x1 as i32, tall as i32],
                composite::SOURCE_OVER,
                crate::effects::rows_for(0),
            );
        }
        for mean in work.read.chunks_exact_mut(width).take(tall) {
            mean[x0..x1].fill(0);
        }
    };
    let begin = || (strips.work(summed == Summed::Each && samples > 1), vec![0u16; if summed == Summed::Each && samples < 2 { 0 } else { strips.rows * row * summed.rows() }]);
    strips.shared(&mut canvas.data_mut()[y0 * row..y1 * row], strips.rows * row, begin, lay);
    Some(strips.reach)
}

/// A thing made ready to be drawn, any rows of the frame at a time.
enum Drawn<'a> {
    Picture(Ready<'a>, Option<Arc<Filled>>),
    Shape(&'a Prepared),
    Made(Box<Prepared>),
}

struct Read<'a> {
    drawn: Drawn<'a>,
    /// The picture that is read, where only a part of it may hold anything.
    picture: Option<&'a Arc<Still>>,
    /// The box of the frame it is drawn in.
    covers: [usize; 4],
    dress: Option<&'a Dress>,
    fade: u32,
}

impl<'a> Read<'a> {
    /// None where nothing of it shows in a frame `w` x `h`.
    fn of(place: &'a Place, (w, h): (u32, u32)) -> Option<Read<'a>> {
        let held = |b: &[u32; 4]| [b[0].min(w), b[1].min(h), b[2].min(w), b[3].min(h)].map(|v| v as usize);
        let (drawn, covers, picture) = match &place.thing {
            Thing::Picture { picture, way, quality } => {
                let ready = way.ready((w, h), picture, *quality)?;
                let covers = ready.covers();
                (Drawn::Picture(ready, None), covers, (!way.is_put()).then_some(picture))
            }
            Thing::Shape(shape, b) => (Drawn::Shape(shape), held(b), None),
            Thing::Laid(laid, b) => (Drawn::Made(Box::new(laid.here())), held(b), None),
        };
        let [x0, y0, x1, y1] = covers;
        (x1 > x0 && y1 > y0 && place.fade != 0).then(|| Read { drawn, picture, covers, dress: place.dress.as_ref(), fade: place.fade })
    }
}

struct Strips<'a> {
    moments: Vec<Vec<Read<'a>>>,
    /// The box any of them draws in.
    reach: [u32; 4],
    width: usize,
    /// Rows to a strip.
    rows: usize,
    shapes: bool,
}

/// What a worker draws in: a strip of a moment, and one of a shape to be laid
/// over what the moment holds. Both clear between moments.
struct Work {
    read: Vec<u32>,
    apart: Vec<u32>,
    /// What lies beneath, for a moment to be blended with.
    held: Vec<u32>,
    plain: Dress,
}

impl<'a> Strips<'a> {
    /// None where nothing of them shows in a frame `w` x `h`.
    fn of(noted: &'a [Vec<Place>], (w, h): (u32, u32)) -> Option<Strips<'a>> {
        let ready = |moment: &'a Vec<Place>| -> Vec<Read<'a>> { moment.iter().filter_map(|place| Read::of(place, (w, h))).collect() };
        // (Of thousands of them, each moment's beside the others'.)
        let many = noted.iter().map(Vec::len).sum::<usize>() >= MANY;
        let mut moments: Vec<Vec<Read<'a>>> = if many { noted.par_iter().map(ready).collect() } else { noted.iter().map(ready).collect() };
        moments.retain(|reads| !reads.is_empty());
        // Where a picture is clear: looked for once for all the moments.
        let mut which: HashMap<usize, usize> = HashMap::new();
        let mut pictures: Vec<&'a Arc<Still>> = Vec::new();
        for picture in moments.iter().flatten().filter_map(|read| read.picture) {
            which.entry(Arc::as_ptr(picture) as usize).or_insert_with(|| {
                pictures.push(picture);
                pictures.len() - 1
            });
        }
        let known: Vec<Option<Arc<Filled>>> = if many { pictures.par_iter().map(|picture| filled::of_laid(picture)).collect() } else { pictures.iter().map(|picture| filled::of_laid(picture)).collect() };
        let mut reach = None;
        for read in moments.iter_mut().flatten() {
            if let (Drawn::Picture(_, filled), Some(picture)) = (&mut read.drawn, read.picture) {
                *filled = known[which[&(Arc::as_ptr(picture) as usize)]].clone();
            }
            reach = Some(lay::union(reach, read.covers.map(|v| v as u32)));
        }
        let shapes = noted.iter().flatten().any(|place| !matches!(place.thing, Thing::Picture { .. }));
        Some(Strips { moments, reach: reach?, width: w as usize, rows: if shapes { STRIP_OF_SHAPES } else { STRIP }, shapes })
    }

    /// `blends`: with room for what lies beneath.
    fn work(&self, blends: bool) -> Work {
        let strip = self.width * self.rows;
        let room = |wanted: bool| vec![0; if wanted { strip } else { 0 }];
        Work { read: room(true), apart: room(self.shapes), held: room(blends), plain: Dress::new(None, 1.0) }
    }

    /// `f(own, k, part)` for the parts of `data`, a strip each, on the workers where
    /// there is enough for them to do.
    fn shared<T: Send, W>(&self, data: &mut [T], each: usize, begin: impl Fn() -> W + Sync, f: impl Fn(&mut W, usize, &mut [T]) + Sync) {
        let [x0, y0, x1, y1] = self.reach.map(|v| v as usize);
        // (Read between its pixels at every moment: dear per pixel.)
        if (x1 - x0) * (y1 - y0) * 4 * self.moments.len() < share::WORK {
            let mut own = begin();
            data.chunks_mut(each).enumerate().for_each(|(k, part)| f(&mut own, k, part));
        } else {
            share::chunks_with(data, each, begin, f);
        }
    }

    /// Rows `top` to `bottom` of the frame, a strip, of every moment added to
    /// `sums`. The columns they drew in.
    fn add(&self, work: &mut Work, sums: &mut [u16], summed: Summed, top: usize, bottom: usize) -> Option<(usize, usize)> {
        let (width, row) = (self.width, self.width * 4);
        let stride = row * summed.rows();
        let mut across: Option<(usize, usize)> = None;
        for moment in &self.moments {
            // One picture and nothing else: added as it is read.
            if let ([Read { drawn: Drawn::Picture(ready, filled), covers: [x0, y0, x1, y1], dress: None, fade, .. }], Summed::Plain) = (moment.as_slice(), summed) {
                let (y0, y1) = ((*y0).max(top), (*y1).min(bottom));
                if y0 < y1 {
                    ready.add(&mut sums[(y0 - top) * row..(y1 - top) * row], width, y0, *fade, filled.as_deref());
                    across = Some(across.map_or((*x0, *x1), |(a, b)| (a.min(*x0), b.max(*x1))));
                }
                continue;
            }
            let Some(([x0, y0, x1, y1], fade)) = self.draw(work, moment, top, bottom) else { continue };
            let rows = (y0 - top) * width..(y1 - top) * width;
            let own = x0 * 4..x1 * 4;
            let rows = work.read[rows].chunks_exact_mut(width).zip(sums[(y0 - top) * stride..].chunks_exact_mut(stride));
            if summed == Summed::Sides {
                wavy_lanes::at_best(#[inline(always)] || {
                    for (from, to) in rows {
                        let (sums, past) = to.split_at_mut(row);
                        once::add_sides_and_clear(&mut sums[own.clone()], &mut past[own.clone()], bytes_of(&mut from[x0..x1]), fade);
                    }
                });
            } else {
                for (from, to) in rows {
                    add_and_clear(&mut to[own.clone()], bytes_of(&mut from[x0..x1]), fade);
                }
            }
            across = Some(across.map_or((x0, x1), |(a, b)| (a.min(x0), b.max(x1))));
        }
        across
    }

    /// Those rows of one moment drawn in `work.read`: the box of the frame they are
    /// in, and the opacity they are still to be laid at; None where nothing of it is.
    fn draw(&self, work: &mut Work, moment: &[Read], top: usize, bottom: usize) -> Option<([usize; 4], u32)> {
        let width = self.width;
        let mut box_drawn: Option<[usize; 4]> = None;
        for read in moment {
            let [x0, y0, x1, y1] = read.covers;
            let (y0, y1) = (y0.max(top), y1.min(bottom));
            if y0 >= y1 {
                continue;
            }
            let onto = &mut work.read[(y0 - top) * width..(y1 - top) * width];
            let shape = match &read.drawn {
                Drawn::Picture(ready, filled) => {
                    ready.rows(onto, width, y0, With { filled: filled.as_deref(), dress: read.dress });
                    None
                }
                Drawn::Shape(shape) => Some(*shape),
                Drawn::Made(shape) => Some(&**shape),
            };
            match shape {
                None => {}
                // All its moment holds: drawn there.
                Some(shape) if box_drawn.is_none() && read.dress.is_none() => shape.rows(onto, width, y0),
                Some(shape) => {
                    let apart = &mut work.apart[..(y1 - y0) * width];
                    shape.rows(apart, width, y0);
                    let dress = read.dress.unwrap_or(&work.plain);
                    for (k, (onto, apart)) in onto.chunks_exact_mut(width).zip(apart.chunks_exact_mut(width)).enumerate() {
                        // (A line across the frame draws a few pixels of each row.)
                        let Some((a, b)) = drawn_across(&mut apart[x0..x1]) else { continue };
                        let (a, b) = (x0 + a, x0 + b);
                        dress.lay(&mut onto[a..b], &mut apart[a..b], a, y0 + k);
                    }
                }
            }
            box_drawn = Some(box_drawn.map_or([x0, y0, x1, y1], |b| [b[0].min(x0), b[1].min(y0), b[2].max(x1), b[3].max(y1)]));
        }
        Some((box_drawn?, if let [only] = moment { only.fade } else { 255 }))
    }

    /// The rows from `top` on that lie `under` a strip: what each moment blended with
    /// them in `mode` changes, added to `sums`. The columns they drew in.
    fn add_changes(&self, work: &mut Work, sums: &mut [u16], under: &[u8], top: usize, mode: Mode) -> Option<(usize, usize)> {
        let (width, row) = (self.width, self.width * 4);
        let bottom = top + under.len() / row;
        let mut across: Option<(usize, usize)> = None;
        for moment in &self.moments {
            let Some(([x0, y0, x1, y1], fade)) = self.draw(work, moment, top, bottom) else { continue };
            let rows = (y0 - top) * row..(y1 - top) * row;
            let (over, held) = (&mut bytes_of(&mut work.read)[rows.clone()], &mut bytes_of(&mut work.held)[rows.clone()]);
            once::add_changes(&mut sums[rows.clone()], &under[rows], over, held, width, (x0, x1), fade, mode);
            across = Some(across.map_or((x0, x1), |(a, b)| (a.min(x0), b.max(x1))));
        }
        across
    }

    /// Every moment blended with a strip of the canvas from row `top` on, and the
    /// mean of `samples` of them put there.
    fn blend(&self, work: &mut Work, sums: &mut [u16], strip: &mut [u8], top: usize, samples: usize, mode: Mode) {
        let (width, row) = (self.width, self.width * 4);
        if samples < 2 {
            for moment in &self.moments {
                let Some(([x0, y0, x1, y1], fade)) = self.draw(work, moment, top, top + strip.len() / row) else { continue };
                let rows = (y0 - top) * row..(y1 - top) * row;
                let over = &mut bytes_of(&mut work.read)[rows.clone()];
                over.chunks_exact_mut(row).for_each(|over| once::faded(&mut over[x0 * 4..x1 * 4], fade));
                blend::lay_rows(&mut strip[rows], over, width, (x0, x1), mode);
                over.chunks_exact_mut(row).for_each(|over| over[x0 * 4..x1 * 4].fill(0));
            }
            return;
        }
        let Some((x0, x1)) = self.add_changes(work, sums, strip, top, mode) else { return };
        let (own, mean) = (x0 * 4..x1 * 4, between::Mean::of(samples as u64));
        wavy_lanes::at_best(#[inline(always)] || {
            for (under, sums) in strip.chunks_exact_mut(row).zip(sums.chunks_exact_mut(row)) {
                let (under, sums) = (&mut under[own.clone()], &mut sums[own.clone()]);
                for (sum, d) in sums.iter_mut().zip(&*under) {
                    *sum = sum.wrapping_add(u16::from(*d) * samples as u16);
                }
                mean.read(sums, under);
                sums.fill(0);
            }
        });
    }
}

#[cfg(test)]
thread_local! {
    /// How many means this thread has laid so.
    pub(crate) static LAID: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// The columns of a row that hold anything, a stretch at a time; None where none do.
fn drawn_across(row: &mut [u32]) -> Option<(usize, usize)> {
    let (all, stretch) = (row.len(), STRETCH / 4);
    let mut holds = row.chunks_mut(stretch).map(|part| !nought(bytes_of(part)));
    let first = holds.position(|holds| holds)?;
    let last = holds.rposition(|holds| holds).map_or(first, |after| first + 1 + after);
    Some((first * stretch, ((last + 1) * stretch).min(all)))
}

/// Rows of pixels as something tiny-skia draws on.
pub(crate) fn as_pixmap(rows: &mut [u32], width: usize) -> Option<PixmapMut<'_>> {
    let tall = (rows.len() / width.max(1)) as u32;
    PixmapMut::from_bytes(bytes_of(rows), width as u32, tall)
}

fn bytes_of(words: &mut [u32]) -> &mut [u8] {
    // SAFETY: words seen as the bytes they are.
    unsafe { std::slice::from_raw_parts_mut(words.as_mut_ptr() as *mut u8, words.len() * 4) }
}

/// Each byte added to its sum at `fade` of 255ths of it (lay.rs's fade_table),
/// and cleared.
pub(crate) fn add_and_clear(sums: &mut [u16], bytes: &mut [u8], fade: u32) {
    let fade = fade.min(255) as u16;
    for (sums, bytes) in sums.chunks_mut(STRETCH).zip(bytes.chunks_mut(STRETCH)) {
        if nought(bytes) {
            continue;
        }
        if fade == 255 {
            for (sum, v) in sums.iter_mut().zip(bytes) {
                *sum += u16::from(*v);
                *v = 0;
            }
        } else {
            for (sum, v) in sums.iter_mut().zip(bytes) {
                let t = u16::from(*v) * fade;
                *sum += (t + (t >> 8) + 0x80) >> 8;
                *v = 0;
            }
        }
    }
}
