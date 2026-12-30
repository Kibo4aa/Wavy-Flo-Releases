//! The copies of a Repeater that stand in rows or run late, laid all at once (what is
//! to be known of them: repeat.rs). Those that show the same moment are one thing in
//! many places: it is drawn once, its effects run once, as large as the largest of
//! them is seen and by halves of that for those further off, and laid wherever they
//! stand, at every moment of the shutter. Seventeen hundred birds on the ground, each
//! a little behind the next in the beat of its wings, are a few dozen pictures; the
//! next frame's are the same ones, wherever the camera has gone meanwhile.
//!
//! A picture seen smaller than it is, as one that lies on the ground is from top to
//! bottom, would flicker as the camera moves if it were read at one point for each
//! pixel. It is laid at several moments, or if it stands still as often: each time it
//! is read a part of a pixel further on, and the mean is of all that lies under the
//! pixel.
//!
//! Those near the camera are few, large, and no two of them alike: each would be eight
//! pictures or more, made for it alone. Where the effect that draws them tells what it
//! draws as outlines, they are drawn from that instead, at all those moments at once
//! (sketch.rs).

use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use tiny_skia::{Pixmap, Transform as Sk};
use wavy_core::project::frame::{shown_layer, Frames};
use wavy_core::project::matrix::Matrix4;
use wavy_core::project::transform::Transform;
use wavy_core::project::{slot, Layer, Scene};
use wavy_gpu::sketches::Drawing;
use wavy_gpu::Still;

use crate::packs::Packs;
use crate::places::{Place, Thing};
use crate::raster::{self, Rect, Way};
use crate::repeat::{self, Field, Late, One, Plane, Repeated, Stands, Then};
use crate::shutter::{self, Came, What, REMEMBERED};
use crate::sketch::{self, Bench, Sketch};
use crate::staged::{self, Act};
use crate::{blend, cover, dress, effects, flock, fog, host, inked, keys, lay, lights, main_transform, masks, matte_source, names, outlines, packs, particles, posterized, read_of, shapes, share, sound, Lens, Placed, Renderer};

/// The pass that lays them.
pub(crate) struct Pass {
    pub(crate) size: (u32, u32),
    /// The Main's space to the frame's pixels.
    pub(crate) view: Sk,
    /// The light that falls on them.
    pub(crate) light: Option<Arc<lights::SceneLighting>>,
    /// The card puts the frame together.
    pub(crate) staging: bool,
}

/// What is laid of a layer.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Of {
    /// A shape's outline, drawn wherever a copy of it stands.
    Outline,
    /// The picture, or the footage, that it is.
    Bare,
    /// The picture it is drawn through, its effects run.
    Drawn,
}

/// The most pixels a picture that copies share may have (raster.rs): of a larger one
/// each draws what shows of it by itself.
const MOST: f64 = raster::WHOLE;
/// The smallest are so many halves of the layer's own size.
const SMALLEST: i32 = -8;
/// How many octaves finer than it is seen a picture in depth is at least, for it to be
/// as crisp wherever it is read as one drawn for the place; and letters, which would be
/// drawn as outlines there.
const FINER: f64 = 0.5;
const LETTERS: f64 = 0.8;
/// How often a picture that lies still is read for each of the frame's pixels, where
/// many of its own lie under one of them.
const READ: usize = 8;
/// The acts copies are laid in at most: past that all of them go in one.
const ACTS: usize = 8;
/// The side of the tiles it is told by which copies lie over which.
const TILE: usize = 32;
/// So many copies are worked out together, beside the others.
const TOGETHER: usize = 32;
/// How far over the frame, in its pixels, what is drawn from what an effect tells may go in
/// one spell of the shutter where another that goes as far lies over it or under it
/// (Flown::spells), and how many there are of these at most: as near then to what all of
/// them show at sixty-four moments as when all are drawn over one another at each.
const SPELL: f64 = 5.0;
const SPELLS: usize = 4;
/// A copy is drawn from what its effect tells where that, and all that is drawn round it,
/// takes so many of the frame's pixels.
const TOLD_FROM: f64 = 300.0 * 300.0;
/// Outlines are asked for no larger than so many times the layer's own size: what is seen
/// larger yet is a small part of it.
const TOLD_AT: f64 = 16.0;
/// What a worker keeps to draw those with from one to the next, in bytes.
const BENCH: usize = 12 << 20;
/// Names the part of a picture that anything is drawn in apart from the whole of it.
const CUT: u64 = 0x6675_6c6c_6361;

/// Whether a copy of `l` seen so large, its box being `own` and all that is drawn round it
/// so much wider, is drawn from what its effect tells: one so large that few share what it
/// shows, or that would be drawn by itself; and always a layer that is not repeated.
pub(crate) fn as_told(l: &Layer, own: &Rect, round: f64, large: f64) -> bool {
    let takes = (own.w + 2.0 * round) * large * (own.h + 2.0 * round) * large;
    !repeat::makes_a_field(l) || !large.is_finite() || (l.three_d && takes >= TOLD_FROM)
}

/// What a copy seen so large shows that is drawn from what its effect tells: that is asked
/// by every other octave, for few to do for all, and never for less than half as large as
/// it is seen, where a curve told as straight pieces is one still.
fn shows_told(at: [f64; 3], large: f64) -> Shows {
    let scale = 4f64.powf((large.min(TOLD_AT).log2() / 2.0).round().max(f64::from(SMALLEST) / 2.0));
    Shows { at: at.map(f64::to_bits), smeared: 0, scale: scale.to_bits(), corner: None, focus: 0 }
}

/// What layer `i` shows then, as its effect tells it; None where it does not. `own`: its
/// box.
fn sketch_of(s: &Scene, i: usize, by: (&Frames, &Packs), shows: &Shows, own: Rect) -> Option<Sketch> {
    asked_of(s, i, by, f64::from_bits(shows.at[1]), |l, e, values, when| packs::told_of(l, e, values, (own, f64::from_bits(shows.scale)), when))?
}

/// What `ask` finds out of the effect that draws all of layer `i` and may tell what it does
/// (`Effect::draws`), its values being those at `look`; None where none does.
fn asked_of<T>(s: &Scene, i: usize, (frames, packs): (&Frames, &Packs), look: f64, ask: impl FnOnce(&Layer, &packs::PackEffect, &[f32], (f64, f64)) -> T) -> Option<T> {
    let shown = repeat::without_hidden(&s.layers[i]);
    let l: &Layer = shown.as_ref().unwrap_or(&s.layers[i]);
    let hosts = host::host_effects();
    let chain = effects::Chain {
        packs,
        host: hosts.as_deref(),
        frames,
        li: i,
        t: look,
        fps: s.fps,
        linear_light: s.linear_light,
        source_at: None,
        other_layer: None,
        follow: None,
        read: false,
        boxed: &[],
        soft: None,
    };
    let (e, values) = effects::made_by_one(l, &chain, |e| e.draws.is_some())?;
    Some(ask(l, e, &values, (look / f64::from(s.fps.max(1)), look)))
}

/// The least number of moments that `samples` or more are drawn at: few different ones,
/// each a whole number of times the one before, for the copies drawn at them to share
/// what they show. `cap`: the most there may be (Renderer::blur_cap).
fn rung(samples: usize, cap: usize, all: &[usize]) -> usize {
    if cap == 0 {
        return all.iter().copied().find(|&n| n >= samples).unwrap_or(48);
    }
    [cap / 4, cap / 2].into_iter().zip([4, 2]).filter(|&(n, by)| n >= 2 && n * by == cap && n >= samples).map(|(n, _)| n).next().unwrap_or(cap)
}

/// How many moments the copies are laid at.
fn laid_at(samples: usize, cap: usize) -> usize {
    rung(samples, cap, &[8, 16, 32, 48])
}

/// How many of them what the layer shows is drawn at.
fn drawn_at(samples: usize, cap: usize) -> usize {
    rung(samples, cap, &[8, 16, 48])
}

/// A moment of a layer's own without the last digits working it out leaves in it: two
/// copies at the same one, in whichever frames, ask for the same picture.
fn steady(t: f64) -> f64 {
    (t * 65536.0).round() / 65536.0
}

/// Where in a pixel, from its middle, the `k`th of `of` readings of it is taken: all of
/// them spread evenly over it, across and down. They go neither along with the moments
/// they are taken at nor against them: what moves would be blurred the further for it,
/// or the less.
fn spread(k: usize, of: usize) -> (f64, f64) {
    const EIGHT: ([usize; 8], [usize; 8]) = ([0, 5, 7, 2, 4, 6, 1, 3], [0, 6, 3, 7, 4, 1, 5, 2]);
    let every = |step: usize, from: usize| (step * k + from) % of;
    let (x, y) = match of {
        0 | 1 => return (0.0, 0.0),
        2 => (k, k),
        4 => (every(1, 1), every(3, 0)),
        8 => (EIGHT.0[k % 8], EIGHT.1[k % 8]),
        16 => (every(3, 5), every(7, 1)),
        32 => (every(5, 6), every(13, 4)),
        48 => (every(13, 14), every(5, 10)),
        _ => {
            // Any other number of them: as evenly as may be, and what goes along with
            // the moments taken out.
            let middle = (of - 1) as f64 / 2.0;
            let along = |by: f64| {
                let at = |k: usize| (0.5 + k as f64 * by).fract();
                let mean = (0..of).map(at).sum::<f64>() / of as f64;
                let (with, all) = (0..of).map(|k| (k, k as f64 - middle)).fold((0.0, 0.0), |sum, (k, t)| (sum.0 + t * (at(k) - mean), sum.1 + t * t));
                at(k) - mean - with / all * (k as f64 - middle)
            };
            return (along(0.754_877_666_246_692_7), along(0.569_840_290_998_053_2));
        }
    };
    let part = |v: usize| (v as f64 + 0.5) / of as f64 - 0.5;
    (part(x), part(y))
}

/// The layer at one moment of the shutter, as late as some of its copies are.
struct Moment {
    then: Then,
    opacity: f64,
    /// It in colours that carry its opacity: a shape's laid flat.
    faded: Option<Layer>,
    /// For light and fog on it: where its plane lies in the scene, what it hangs from,
    /// the fog there is then, and how it shines.
    lit: Option<(Matrix4, Matrix4, fog::DepthFog, (f32, f32))>,
}

/// What a copy shows, and how large that is drawn.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct Shows {
    /// The layer's own frame that it draws, the one its effects are read at and the one
    /// its masks are, as bits.
    at: [u64; 3],
    /// Over how many moments of the shutter what it draws is averaged ahead of its
    /// effects; 0: none.
    smeared: usize,
    /// Its scale, and where its corner lies within a pixel, as bits.
    scale: u64,
    corner: Option<[u64; 2]>,
    /// How much the lens blurs it, as bits.
    focus: u64,
}

/// A copy as it is to be laid.
struct Planned {
    /// Which of those there are.
    which: u32,
    /// How many moments it is laid at, and whether each time as it is at the frame.
    samples: usize,
    stays: bool,
    /// It is drawn as any other layer is.
    by_itself: bool,
    /// It is drawn from what its effect tells.
    told: bool,
    /// How wide a part of a pixel its readings are spread over (Laying::spreads).
    fine: (f64, f64),
    lays: Vec<Lays>,
}

/// What it lays at one of them.
struct Lays {
    /// Which, and the layer then: one of those in a row of Part::moments.
    m: u32,
    moment: (u32, u32),
    shows: Shows,
    /// Which of the pictures that is.
    face: u32,
    plane: Plane,
}

/// Some of the copies, and the layer at the moments they are laid at.
struct Part {
    moments: Vec<Arc<OnceLock<Vec<Moment>>>>,
    copies: Vec<Planned>,
}

impl Part {
    fn moment(&self, (row, m): (u32, u32)) -> &Moment {
        &self.moments[row as usize].get().expect("it was worked out for the plan")[m as usize]
    }
}

/// The layer at those moments, each worked out once for all the copies: a row of them for
/// every lateness and number of moments.
#[derive(Default)]
struct Moments {
    rows: Mutex<HashMap<(u32, usize), Arc<OnceLock<Vec<Moment>>>>>,
    /// The fog there is at each, by the bits of its frame.
    fogs: Mutex<HashMap<u64, fog::DepthFog>>,
}

impl Moments {
    fn fog(&self, of: &Repeated, frame: f64) -> fog::DepthFog {
        if !fog::can_take(of.l) {
            return Default::default();
        }
        let mut fogs = self.fogs.lock().unwrap_or_else(PoisonError::into_inner);
        *fogs.entry(frame.to_bits()).or_insert_with(|| fog::scene_depth_fog(of.s, of.frames, frame))
    }
}

/// A picture that copies are laid from.
struct Wanted {
    shows: Shows,
    /// The layer's own frames that what it draws is averaged over.
    smear: Vec<f64>,
    /// All that decides it, where that can be told.
    told: Option<u64>,
    /// About how many pixels it has.
    pixels: f64,
}

/// Those of them still to be made: whoever comes makes the next.
pub(crate) struct Faces {
    pub(crate) i: usize,
    wanted: Vec<(usize, Wanted)>,
    /// The layer is seen in depth; the card lays them; it runs late.
    deep: bool,
    staging: bool,
    late: bool,
    next: AtomicUsize,
    made: Mutex<Vec<(usize, Option<Came>)>>,
}

/// A copy as it is laid.
struct Laid {
    /// How many moments it is laid at.
    samples: usize,
    /// They are spells of the shutter, not moments: it is told (Flown::spells).
    told: bool,
    /// What it lays, and at which of them.
    places: Vec<(u32, Place)>,
    /// The box of the frame that all of it lies in.
    covers: [u32; 4],
}

impl Laid {
    fn at(samples: usize) -> Laid {
        Laid { samples, told: false, places: Vec::with_capacity(samples), covers: [u32::MAX, u32::MAX, 0, 0] }
    }

    /// The same at each of so many moments, one or more of them for each it is laid at; none
    /// where that is not known from this.
    fn at_all(self, samples: usize) -> Option<Laid> {
        if self.samples == samples {
            return Some(self);
        }
        if samples % self.samples != 0 || !(self.samples == 1 || self.told) {
            return None;
        }
        let each = (samples / self.samples) as u32;
        let places: Option<Vec<(u32, Place)>> = (0..each).flat_map(|m| self.places.iter().map(move |(moment, place)| Some((moment * each + m, place.again()?)))).collect();
        Some(Laid { samples, places: places?, ..self })
    }

    fn lay(&mut self, moment: usize, place: Place, b: [u32; 4]) {
        if b[2] > b[0] && b[3] > b[1] {
            let c = self.covers;
            self.covers = [c[0].min(b[0]), c[1].min(b[1]), c[2].max(b[2]), c[3].max(b[3])];
            self.places.push((moment as u32, place));
        }
    }
}

/// The Main with layer `i` as it shows at its own frame `t`, where its words or its
/// settings are worked out for each moment.
pub(crate) fn shown_then(s: &Scene, i: usize, t: f64) -> Option<Scene> {
    let shown = shown_layer(s, i, s.layers[i].start + t)?;
    let mut out = s.clone();
    out.layers[i] = Arc::new(shown);
    Some(out)
}

/// A picture half as large, each of its pixels the mean of four: of what lies past the
/// edges too, which is clear, where that is an odd number of them.
fn halved(p: &Pixmap) -> Option<Pixmap> {
    let (w, h) = (p.width() as usize, p.height() as usize);
    let across = w.div_ceil(2);
    let mut out = Pixmap::new(across as u32, h.div_ceil(2) as u32)?;
    let src = p.data();
    share::rows(out.data_mut(), across * 4, w * 4, |first, rows| {
        for (k, row) in rows.chunks_exact_mut(across * 4).enumerate() {
            let y = (first + k) * 2;
            let line = |y: usize| if y < h { &src[y * w * 4..][..w * 4] } else { &[][..] };
            let (a, b) = (line(y), line(y + 1));
            for (x, out) in row.chunks_exact_mut(4).enumerate() {
                for (c, out) in out.iter_mut().enumerate() {
                    let at = |of: &[u8], k: usize| u32::from(of.get(k * 4 + c).copied().unwrap_or(0));
                    *out = ((at(a, 2 * x) + at(a, 2 * x + 1) + at(b, 2 * x) + at(b, 2 * x + 1) + 2) / 4) as u8;
                }
            }
        }
    });
    Some(out)
}

/// A picture halved so many times, kept with the layers' own, and what it is kept under.
fn made_smaller(shelf: &keys::Shelf, picture: &Arc<Still>, times: u32) -> (Arc<Still>, Option<u64>) {
    if times == 0 || picture.width().max(picture.height()) < 2 {
        return (picture.clone(), None);
    }
    let key = keys::mixed(keys::mixed(names::of_picture(picture), 0x6861_6c76_6564), u64::from(times));
    if let Some(kept) = shelf.get(key) {
        return (kept, Some(key));
    }
    let larger = made_smaller(shelf, picture, times - 1);
    let Some(made) = halved(larger.0.pixels()).map(|p| Arc::new(Still::from(p))) else { return larger };
    shelf.put(key, made.clone());
    (made, Some(key))
}

impl Renderer {
    /// Whether the copies of `l` can be laid all at once, and what is laid of them then.
    /// (A group, one with walls, one a mask cuts or another picture is cast on, one that
    /// sees the others or is turned to the camera: each copy is drawn by itself.)
    fn laid_all_at_once(&self, l: &Layer) -> Option<Of> {
        let of = match l.kind.as_bytes() {
            b"rect" | b"circle" | b"shape" | b"star" | b"polygon" => Of::Outline,
            b"image" | b"video" => Of::Bare,
            b"text" => Of::Drawn,
            _ => return None,
        };
        let hosted = host::host_effects().is_some_and(|h| host::hosted(h.as_ref(), l).next().is_some());
        let solid = l.p.get(slot::EXTRUDE_DEPTH).is_some_and(|p| p.base != 0.0 || p.varies());
        let feathered = masks::has_feathered(l);
        let apart = hosted
            || solid
            || l.particles_on
            || particles::emits(l)
            || (!l.masks.is_empty() && !feathered)
            || !l.projection().picture.is_empty()
            || l.shadows_only()
            || l.extra.bool_or("faceCamera", false)
            || self.packs.asks_host(l)
            || dress::uses_texture(l);
        (!apart).then(|| if feathered || raster::needs_raster(l, !l.three_d, &self.packs) { Of::Drawn } else { of })
    }

    /// Whether layer `i`, not repeated, is drawn at the frame `center` from what one of its
    /// effects tells, as a field of one copy is: one in depth always, for it to be as crisp
    /// where it goes as where it lies still; a flat one where what it shows moves (its
    /// picture is one for the pixels it lies on). Not one that is drawn through a picture of
    /// its own whatever its effect tells, whose look is looked at as any other's is: cut by
    /// another or cutting one, or blended with what lies there moment by moment.
    pub(crate) fn told_alone(&mut self, s: &Scene, i: usize, center: f64, size: (u32, u32)) -> bool {
        let l = &s.layers[i];
        let mode = shutter::laid_as(l);
        let cuts = |k: usize| s.layers[k].track_matte_id == l.id && matte_source(s, k) == Some(i);
        let apart = || mode != blend::NORMAL && !staged::of_the_mean(mode) || matte_source(s, i).is_some() || (0..s.layers.len()).any(cuts);
        if l.repeater_enabled || l.repeater_only.is_some() || !self.may_tell(l) || apart() {
            return false;
        }
        if !l.three_d && self.shows_the_same(s, i, center) || !self.tells(s, i, center, 0.0) {
            return false;
        }
        l.three_d || self.field(s, i, center, size).moves()
    }

    /// Whether an effect of the layer's may tell what it draws.
    pub(crate) fn may_tell(&self, l: &Layer) -> bool {
        self.packs.applied(l).any(|e| e.api.draws.is_some())
    }

    /// Whether one of the layer's effects draws all that is seen of it and tells what: at
    /// the frame, so late, it does.
    pub(crate) fn tells(&mut self, s: &Scene, i: usize, center: f64, late: f64) -> bool {
        // (Asked once for a frame.)
        let of = (names::of_layer(&s.layers[i]), center.to_bits(), late.to_bits());
        if let Some(known) = self.telling.iter().find(|known| known.0 == of) {
            return known.1;
        }
        let tells = self.tells_now(s, i, center, late);
        self.telling.push((of, tells));
        tells
    }

    fn tells_now(&mut self, s: &Scene, i: usize, center: f64, late: f64) -> bool {
        let l = &s.layers[i];
        let hears = || self.packs.applied(l).any(|e| e.api.flags & wavy_sdk::WFX_HEARS_SOUND != 0);
        if !self.may_tell(l) || hears() || s.linear_light || raster::has_main_transform(l) || masks::any(l) || self.laid_all_at_once(l) != Some(Of::Drawn) {
            return false;
        }
        let frames = Frames::about(s, center);
        if l.three_d && Lens::of(s, &frames, center).is_some() {
            return false;
        }
        let rest = steady(Repeated::of(s, &frames, i, &self.packs, (1.0, 1.0, 0.0, 0.0)).own_time(center, late));
        let own = self.layer_bounds(l, s, &frames, i, rest);
        asked_of(s, i, (&frames, &self.packs), rest, |l, e, values, when| packs::tells(l, e, values, (own, 1.0), when)).unwrap_or(false)
    }

    /// The copies of layer `i` at the frame `center`, blended in `mode`, as what is to be
    /// done to put them there; None where they are to be drawn one by one, moment by
    /// moment.
    pub(crate) fn field_acts(&mut self, s: &Scene, i: usize, center: f64, pass: &Pass, mode: blend::Mode) -> Option<Vec<Act>> {
        if mode != blend::NORMAL && !staged::of_the_mean(mode) {
            return None;
        }
        let acts = self.lay_field(s, i, (center, None), pass)?;
        if mode == blend::NORMAL || acts.is_empty() {
            return Some(acts);
        }
        // Laid over one another first, and blended as one picture.
        Some(self.made_one(acts, pass).map(|place| Act::one(place, mode)).into_iter().collect())
    }

    /// The same at one moment, `frame`, of the shutter about `center`: what they lay
    /// there, the lowest first.
    pub(crate) fn field_places(&mut self, s: &Scene, i: usize, (frame, center): (f64, f64), pass: &Pass) -> Option<Vec<Place>> {
        // (Standing still, what goes in it by itself is averaged ahead of its effects,
        // where it is not a moment of something else's: Renderer::smeared_at.)
        let (goes, within) = self.field(s, i, center, pass.size).moments();
        let still = frame == center && (goes == 0 || (within && self.motion_blur));
        let acts = self.lay_field(s, i, (center, (!still).then_some(frame)), pass)?;
        if acts.iter().any(|act| act.samples > 1) {
            return Some(self.made_one(acts, pass).into_iter().collect());
        }
        let mut places = Vec::new();
        for act in acts {
            places.extend(Arc::try_unwrap(act.moments).ok()?.into_iter().flatten());
        }
        Some(places)
    }

    /// What acts come to on a clear frame, as one picture; None where that is nothing.
    fn made_one(&mut self, mut acts: Vec<Act>, pass: &Pass) -> Option<Place> {
        let (width, height) = pass.size;
        if pass.staging {
            if let Some(there) = staged::hold(&mut acts, pass.size) {
                return Some(Place::whole(there));
            }
        }
        let mut picture = self.clear_picture(width, height);
        let within = staged::here(&mut picture, acts);
        let place = within.and_then(|b| Some(Place::part(lay::cut_box(&mut picture, b)?, (b[0], b[1]))));
        self.give_back(picture, false);
        place
    }

    /// The copies of layer `i` at the frame `center`: at all the moments of its shutter
    /// each is drawn at, or at the one asked for.
    fn lay_field(&mut self, s: &Scene, i: usize, when: (f64, Option<f64>), pass: &Pass) -> Option<Vec<Act>> {
        let mut laid = self.laid_copies(s, i, when, 1, pass, Vec::new())?;
        let acts = match in_acts(&mut laid, pass.size) {
            Ok(acts) => acts,
            // Too many: all of them as often as the one that needs it most, but for those
            // that lie still under or over all the others.
            Err(most) => {
                let lies = lying(&laid, pass.size);
                let known = laid.into_iter().zip(&lies).map(|(one, lies)| one.and_then(|one| if *lies == Lies::Among { one.at_all(most) } else { Some(one) })).collect();
                let mut acts = [1, most, 1].map(|samples| (samples, (0..samples).map(|_| Vec::new()).collect::<Vec<Vec<Place>>>()));
                for (one, lies) in self.laid_copies(s, i, when, most, pass, known)?.into_iter().zip(lies) {
                    one.into_iter().flat_map(|one| one.places).for_each(|(moment, place)| acts[lies as usize].1[moment as usize].push(place));
                }
                let some = acts.into_iter().filter(|(_, moments)| moments.iter().any(|moment| !moment.is_empty()));
                some.map(|(samples, moments)| Act::new(moments, samples, blend::NORMAL)).collect()
            }
        };
        let light = pass.light.as_ref().filter(|_| lights::can_take_light(&s.layers[i]));
        // The card draws no such light: they are lit here.
        if pass.staging && light.is_some_and(|light| !light.for_the_card()) {
            let mut picture = self.clear_picture(pass.size.0, pass.size.1);
            let within = staged::here(&mut picture, acts);
            let place = within.and_then(|b| Some(Place::part(lay::cut_box(&mut picture, b)?, (b[0], b[1]))));
            self.give_back(picture, false);
            return Some(place.map(|place| Act::one(place, blend::NORMAL)).into_iter().collect());
        }
        Some(acts)
    }

    /// What there is to be known for the copies of a layer to be laid.
    fn laying<'b>(&mut self, of: &Repeated<'b>, (center, only): (f64, Option<f64>), least: usize, pass: &'b Pass, field: &'b Field, of_it: Of) -> Laying<'b> {
        let Repeated { s, l, i, frames, packs, .. } = *of;
        let lens = if l.three_d { Lens::of(s, frames, center) } else { None };
        Laying {
            of_it: if lens.is_some() { Of::Drawn } else { of_it },
            i,
            packs,
            view: of.view,
            field,
            pass,
            light: pass.light.as_ref().filter(|_| lights::can_take_light(l)),
            lens,
            main: main_transform(l),
            boxed: raster::has_main_transform(l),
            animated: frames.roster().keyed_motion(),
            steps: raster::layer_scale_animated(l, s) || self.hangs_from(l, s, &self.sized),
            rests: of.rests,
            told: self.told_by(s, i),
            tells: field.copies.first().is_some_and(|one| self.tells(s, i, center, field.lates[one.late as usize].by)),
            letters: l.kind == "text" && l.three_d && !masks::has_feathered(l) && !raster::needs_raster(l, false, &self.packs),
            deep: l.three_d,
            halved: l.three_d && matches!(l.kind.as_bytes(), b"image" | b"video"),
            center,
            only,
            goes: field.moments().0,
            least,
            cap: self.blur_cap,
        }
    }

    /// Layers that are drawn from what one of their effects tells (`told_alone`) at the
    /// frame `center`: each of them that is, and whether they all are, for `then` to have
    /// them drawn.
    fn flying<T>(&mut self, s: &Scene, layers: &[usize], center: f64, pass: &Pass, then: impl FnOnce(&mut Renderer, &mut [Flown], bool) -> T) -> Option<T> {
        let packs = self.packs.clone();
        let fields: Vec<Arc<Field>> = layers.iter().map(|&i| self.field(s, i, center, pass.size)).collect();
        let frames = Frames::about(s, center);
        let view = self.view_of(s, pass.size);
        let mut layings = Vec::with_capacity(layers.len());
        for (&i, field) in layers.iter().zip(&fields) {
            let of_it = self.laid_all_at_once(&s.layers[i])?;
            layings.push(self.laying(&Repeated::of(s, &frames, i, &packs, view), (center, None), 1, pass, field, of_it));
        }
        let some: Vec<&[Laying]> = layings.chunks(8).collect();
        let parts = share::mapped(&some, |some| {
            let frames = Frames::about(s, center);
            let all = |at: &Laying| (0..at.field.copies.len() as u32).collect::<Vec<u32>>();
            some.iter().map(|at| at.plan(&at.repeated(s, &frames), &all(at), &Moments::default())).collect::<Vec<Part>>()
        });
        let mut parts: Vec<Part> = parts.into_iter().flatten().collect();
        let each: Vec<&Laying> = layings.iter().collect();
        let sketches = self.sketches(s, &each, &mut parts);
        let copies = || layings.iter().zip(&parts).flat_map(|(at, part)| part.copies.iter().map(move |planned| (at, part, planned)));
        let mut told: Vec<Flown> = copies().filter(|copy| copy.2.told).map(|(at, part, planned)| Flown::of(at, part, planned, &sketches)).collect();
        let all = told.len() == copies().count();
        Some(then(self, &mut told, all))
    }

    /// The layers of a pass that are drawn from what they tell at the frame `center`: those of
    /// a run together, each other by itself. Of the pass: the order it draws in, where in that
    /// it begins, and its runs; the time it is painted for, and whether what moves is blurred;
    /// and whether it comes to a layer at all.
    pub(crate) fn telling_ones(&mut self, s: &Scene, frames: &Frames, (order, first, runs): (&[usize], usize, &HashMap<usize, shutter::Run>), (frame, center, blurs): (f64, f64, bool), size: (u32, u32), comes: &dyn Fn(usize) -> bool) -> Vec<Vec<usize>> {
        let mut groups = Vec::new();
        let mut past = first;
        for (place, &i) in order.iter().enumerate().skip(first) {
            if place < past {
                continue;
            }
            if let Some(run) = runs.get(&place) {
                past = run.last + 1;
                if run.told && run.layers.iter().all(|&i| comes(i)) {
                    groups.push(run.layers.clone());
                }
                continue;
            }
            let l = &s.layers[i];
            if !self.may_tell(l) || repeat::makes_a_field(l) || !comes(i) {
                continue;
            }
            let t = posterized(&self.packs, l, s, frames, i, (center - l.start).clamp(0.0, (l.duration - 1e-6).max(0.0)));
            let shows = !cover::ended(l, s.fps, t) && frames.value(i, slot::OPACITY as i32, t) > 0.0;
            if shows && self.told_alone(s, i, center, size) && (blurs || frame == center && self.field(s, i, center, size).moments().0 == 0) {
                groups.push(vec![i]);
            }
        }
        groups
    }

    /// What the card is to draw of a pass's layers from what they tell, drawn before any of
    /// them is laid: `groups` of them, those of a run together and any other by itself. It
    /// goes over a flock in some seventeen rounds however little there is of it, and each
    /// round takes its time: eighteen plants with something else between one and the next
    /// were three hundred of them.
    pub(crate) fn tell_ahead(&mut self, s: &Scene, groups: &[Vec<usize>], center: f64, pass: &Pass) {
        if groups.len() < 2 || !pass.staging || flock::there().is_none() {
            return;
        }
        #[cfg(test)]
        if flock::ONE_BY_ONE.with(std::cell::Cell::get) {
            return;
        }
        let which: HashMap<usize, usize> = groups.iter().enumerate().flat_map(|(group, layers)| layers.iter().map(move |&i| (i, group))).collect();
        let stop = self.stop.clone();
        let ahead = self.flying(s, &groups.concat(), center, pass, |_, told, _| {
            told.chunk_by_mut(|a, b| which[&a.at.i] == which[&b.at.i]).for_each(in_spells);
            let stopped = || stop.as_ref().is_some_and(|stop| stop.load(Ordering::Relaxed));
            let work = AtWork::of(s, told, &stopped)?;
            let (there, works) = drawn_there(told, &work);
            let mut asked = there.into_iter().zip(works);
            Some(told.iter().map(|one| ((one.at.i, one.planned.which), asked.by_ref().take(one.spells).collect())).collect())
        });
        self.told_ahead = Ahead(ahead.flatten().unwrap_or_default());
    }

    /// Layers next to one another, each drawn from what one of its effects tells at the
    /// frame `center`, as what is to be done to put them there: all of them drawn at once.
    /// None where they are to be drawn one by one after all.
    pub(crate) fn told_together(&mut self, s: &Scene, layers: &[usize], center: f64, pass: &Pass) -> Option<Vec<Act>> {
        let stop = self.stop.clone();
        let laid = self.flying(s, layers, center, pass, |me, told, all| {
            all.then(|| {
                in_spells(told);
                drawn_from(s, told, &mut me.told_ahead, &|| stop.as_ref().is_some_and(|stop| stop.load(Ordering::Relaxed)))
            })
        });
        let laid = laid.flatten()?;
        if laid.iter().any(Option::is_none) && !self.stopped() {
            return None;
        }
        // All of them in one act, at as many moments as any is drawn in: in two, what they
        // are at the same moment would be lost.
        let most = laid.iter().flatten().map(|one| one.samples).max().unwrap_or(1);
        let mut moments: Vec<Vec<Place>> = (0..most).map(|_| Vec::new()).collect();
        for (moment, place) in laid.into_iter().flatten().filter_map(|one| one.at_all(most)).flat_map(|one| one.places) {
            moments[moment as usize].push(place);
        }
        let shows = moments.iter().any(|places| !places.is_empty());
        Some(shows.then(|| Act::new(moments, most, blend::NORMAL)).into_iter().collect())
    }

    /// Each of them as it is laid, none where nothing of it shows; those that move at
    /// `least` at so many moments. `known`: those that are laid already.
    fn laid_copies(&mut self, s: &Scene, i: usize, (center, only): (f64, Option<f64>), least: usize, pass: &Pass, known: Vec<Option<Laid>>) -> Option<Vec<Option<Laid>>> {
        let l: &Layer = &s.layers[i];
        let of_it = self.laid_all_at_once(l)?;
        let field = self.field(s, i, center, pass.size);
        let mut laid = known;
        laid.resize_with(field.copies.len(), || None);
        if !laid.is_empty() && laid.iter().all(Option::is_some) {
            return Some(laid);
        }
        let mut shown: Vec<Vec<u32>> = vec![Vec::new(); field.lates.len()];
        field.copies.iter().enumerate().filter(|(k, _)| laid[*k].is_none()).for_each(|(k, one)| shown[one.late as usize].push(k as u32));
        let frames = Frames::about(s, center);
        let packs = self.packs.clone();
        let of = Repeated::of(s, &frames, i, &packs, self.view_of(s, pass.size));
        let mut laying = self.laying(&of, (center, only), least, pass, &field, of_it);
        // All of them together, but for one whose words or settings are worked out for
        // each moment, or that is footage: those that show the same moment.
        let own_scene = |t: f64| if l.repeater_runs_late() { shown_then(s, i, t) } else { None };
        if l.kind != "video" && field.lates.iter().all(|late| own_scene(of.own_time(center, late.by)).is_none()) {
            self.lay_these(&laying, s, &shown.concat(), &mut laid);
            return Some(laid);
        }
        let film = self.footage.get(&l.id).cloned();
        for (late, copies) in field.lates.iter().zip(&shown).filter(|(_, copies)| !copies.is_empty()) {
            if self.stopped() {
                break;
            }
            let own = of.own_time(center, late.by);
            if l.kind == "video" {
                // Past the end of its footage it shows nothing.
                if !l.time_remap && l.source_duration_ms > 0.0 && l.source_offset_ms + own * 1000.0 / f64::from(s.fps) >= l.source_duration_ms {
                    continue;
                }
                if let Some(then) = (late.by != 0.0).then(|| self.kept_footage(l, l, &frames, i, own, s.fps)).flatten().or_else(|| film.clone()) {
                    self.footage.insert(l.id.clone(), then);
                }
            }
            match own_scene(own) {
                Some(then) => {
                    laying.told = None;
                    self.lay_these(&laying, &then, copies, &mut laid);
                }
                None => self.lay_these(&laying, s, copies, &mut laid),
            }
        }
        if let Some(film) = film {
            self.footage.insert(l.id.clone(), film);
        }
        Some(laid)
    }

    /// What tells apart the pictures a layer is drawn through at its own moments, the
    /// moment itself left out; None where more than that decides them.
    fn told_by(&self, s: &Scene, i: usize) -> Option<u64> {
        let l = &s.layers[i];
        let asks = l.p.iter().chain(&l.extra_curves).any(|p| p.has_expression()) || crate::text::amounts_asked(l);
        let hears = self.packs.applied(l).any(|e| e.api.flags & wavy_sdk::WFX_HEARS_SOUND != 0);
        // (Tried out, it is drawn smaller than it is asked for.)
        (!asks && !hears && l.kind != "video" && self.looking.is_none() && self.trying.is_none()).then(|| {
            let mut h = std::collections::hash_map::DefaultHasher::new();
            ("shown", names::of_layer(l), self.packs.serial.number(), self.files).hash(&mut h);
            (s.width, s.height, s.fps, s.processing_depth, s.linear_light).hash(&mut h);
            h.finish()
        })
    }

    /// Those of the copies laid, `s` having the layer as they show it: where each goes is
    /// worked out first, then the pictures they show are got together, and then each is
    /// put in its places.
    fn lay_these(&mut self, at: &Laying, s: &Scene, copies: &[u32], laid: &mut [Option<Laid>]) {
        let moments = Moments::default();
        let together: Vec<&[u32]> = copies.chunks(TOGETHER).collect();
        let mut parts: Vec<Part> = share::mapped(&together, |copies| {
            let frames = Frames::about(s, at.center);
            at.plan(&at.repeated(s, &frames), copies, &moments)
        });
        let of_them: Vec<&Laying> = parts.iter().map(|_| at).collect();
        let sketches = self.sketches(s, &of_them, &mut parts);
        let mut wanted: Vec<Wanted> = Vec::new();
        if at.of_it != Of::Outline {
            let frames = Frames::about(s, at.center);
            let of = at.repeated(s, &frames);
            let mut which: HashMap<(Shows, u32), u32> = HashMap::new();
            for planned in parts.iter_mut().flat_map(|part| &mut part.copies).filter(|copy| !copy.told) {
                let late = at.field.copies[planned.which as usize].late;
                for lays in &mut planned.lays {
                    let smeared = if lays.shows.smeared > 0 { late } else { u32::MAX };
                    lays.face = *which.entry((lays.shows, smeared)).or_insert_with(|| {
                        wanted.push(at.wanted(&of, late, lays.shows));
                        wanted.len() as u32 - 1
                    });
                }
            }
        }
        let faces = self.faces(at, s, wanted);
        let done: Vec<Vec<(u32, Laid, bool)>> = share::mapped(&parts, |part| {
            let frames = Frames::about(s, at.center);
            at.lay(&at.repeated(s, &frames), part, &faces)
        });
        let stop = self.stop.clone();
        let told = parts.iter().flat_map(|part| part.copies.iter().filter(|copy| copy.told).map(move |planned| (part, planned)));
        let told: Vec<Flown> = told.map(|(part, planned)| Flown::of(at, part, planned, &sketches)).collect();
        let mut told = drawn_from(s, &told, &mut self.told_ahead, &|| stop.as_ref().is_some_and(|stop| stop.load(Ordering::Relaxed))).into_iter();
        let frames = Frames::about(s, at.center);
        let of = at.repeated(s, &frames);
        let mut planned = parts.iter().flat_map(|part| &part.copies);
        for (which, mut one, mut by_itself) in done.into_iter().flatten() {
            let planned = planned.next().expect("as many");
            if planned.told {
                match told.next().expect("as many") {
                    Some(drawn) => one = drawn,
                    None => by_itself = true,
                }
            }
            laid[which as usize] = Some(if by_itself { self.laid_by_itself(at, &of, &at.field.copies[which as usize], (planned.samples, planned.stays)) } else { one });
        }
    }

    /// What the copies drawn from what an effect tells show, each once; and which of these
    /// each of them does at each of its moments. `of_them`: how those of each part are laid.
    fn sketches(&mut self, s: &Scene, of_them: &[&Laying], parts: &mut [Part]) -> Vec<Option<Arc<Sketch>>> {
        let mut which: HashMap<(usize, Shows), u32> = HashMap::new();
        let mut wanted: Vec<(usize, Option<u64>, Shows)> = Vec::new();
        for (at, part) in of_them.iter().zip(parts) {
            for lays in part.copies.iter_mut().filter(|copy| copy.told).flat_map(|copy| &mut copy.lays) {
                lays.face = *which.entry((at.i, lays.shows)).or_insert_with(|| {
                    wanted.push((at.i, at.told, lays.shows));
                    wanted.len() as u32 - 1
                });
            }
        }
        of_them.first().map_or_else(Vec::new, |at| self.told_then(s, at.center, &wanted))
    }

    /// What layers show then, as their effects tell it, each of them with what `told_by`
    /// says of it: those that are kept under that, and the others asked for; none where it
    /// does not tell.
    fn told_then(&mut self, s: &Scene, center: f64, wanted: &[(usize, Option<u64>, Shows)]) -> Vec<Option<Arc<Sketch>>> {
        if wanted.is_empty() {
            return Vec::new();
        }
        let named = |&(_, told_by, ref shows): &(usize, Option<u64>, Shows)| {
            told_by.map(|told| {
                let mut h = std::collections::hash_map::DefaultHasher::new();
                ("sketch", shows).hash(&mut h);
                keys::mixed(told, h.finish())
            })
        };
        let shelf = self.rasters.shelf().clone();
        let mut told: Vec<Option<Arc<Sketch>>> = shelf.memory(|m| wanted.iter().map(|one| named(one).and_then(|key| m.sketches.get(key))).collect());
        if told.iter().all(Option::is_some) {
            return told;
        }
        let frames = Frames::about(s, center);
        let mut boxes: HashMap<(usize, u64), Rect> = HashMap::new();
        let mut own = |&(i, _, ref shows): &(usize, Option<u64>, Shows)| {
            let t = shows.at[0];
            *boxes.entry((i, t)).or_insert_with(|| self.layer_bounds(&s.layers[i], s, &frames, i, f64::from_bits(t)))
        };
        let missing: Vec<(usize, Rect)> = (0..wanted.len()).filter(|&k| told[k].is_none()).map(|k| (k, own(&wanted[k]))).collect();
        let packs = self.packs.clone();
        let together: Vec<&[(usize, Rect)]> = missing.chunks(4).collect();
        let made: Vec<Vec<(usize, Option<Arc<Sketch>>)>> = share::mapped(&together, |some| {
            let frames = Frames::about(s, center);
            some.iter().map(|&(k, own)| (k, sketch_of(s, wanted[k].0, (&frames, &packs), &wanted[k].2, own).map(Arc::new))).collect()
        });
        shelf.memory(|m| {
            for (k, sketch) in made.into_iter().flatten() {
                if let (Some(key), Some(sketch)) = (named(&wanted[k]), &sketch) {
                    m.sketches.put(key, sketch.clone());
                }
                told[k] = sketch;
            }
        });
        told
    }

    /// A copy drawn as any other layer is, at each of so many moments, or as it is at the
    /// frame at all of them.
    fn laid_by_itself(&mut self, at: &Laying, of: &Repeated, one: &One, (samples, stays): (usize, bool)) -> Laid {
        let l = of.l;
        let late = &at.field.lates[one.late as usize];
        let steps = at.rests.unwrap_or_else(|| l.steps_at_rest());
        let looks = std::mem::replace(&mut self.looks, if one.looks { Arc::new([of.i]) } else { Arc::default() });
        let (width, height) = at.pass.size;
        // (A moment of the shutter blurs nothing by itself.)
        let blur = std::mem::replace(&mut self.motion_blur, false);
        let mut laid = Laid::at(samples);
        for m in 0..samples {
            let frame = if stays { at.center } else { at.time(of.s, m, samples) };
            let by = if l.motion_blur { l.brought_forward(late.by, frame - l.start) } else { late.by };
            for place in self.copy_then(of.s, of.i, (one.copy, by), &steps, (frame, at.center), at.pass.size, at.light) {
                laid.lay(m, place, [0, 0, width, height]);
            }
        }
        (self.looks, self.motion_blur) = (looks, blur);
        laid
    }

    /// The pictures copies are laid from, those that are kept and the others made; none
    /// where nothing is drawn in one.
    fn faces(&mut self, at: &Laying, s: &Scene, wanted: Vec<Wanted>) -> Vec<Option<Came>> {
        let l = &s.layers[at.i];
        if at.of_it == Of::Bare {
            return wanted.iter().map(|wanted| self.bare_face(l, f64::from_bits(wanted.shows.scale))).collect();
        }
        // All of those there are asked for before any is made: none is let go for it.
        let mut faces: Vec<Option<Came>> = Vec::with_capacity(wanted.len());
        let mut missing = Vec::new();
        for (k, wanted) in wanted.into_iter().enumerate() {
            let known = wanted.told.and_then(|told| self.face(told));
            if known.is_none() {
                missing.push((k, wanted));
            }
            faces.push(known.flatten());
        }
        if missing.is_empty() {
            return faces;
        }
        // The largest first, so that the last of those at work are not waited for long.
        missing.sort_by(|a, b| b.1.pixels.total_cmp(&a.1.pixels));
        let largest = missing[0].1.pixels.sqrt().ceil().clamp(1.0, 4096.0) as u32;
        let count = missing.len();
        let all = missing.iter().map(|(_, wanted)| wanted.pixels).sum::<f64>().max(1.0);
        let wanted = Faces { i: at.i, wanted: missing, deep: at.deep, staging: at.pass.staging, late: at.rests.is_some(), next: AtomicUsize::new(0), made: Mutex::default() };
        let wanted = Arc::new(wanted);
        let what = What::Faces(wanted.clone());
        // On the lanes, where that is worth it by what so many pixels took before; or by
        // what the first takes, made here.
        let name = what.name(s);
        let mut each = self.moments_took.get(&name).copied();
        let mut took = 0.0;
        if each.is_none() {
            let began = std::time::Instant::now();
            wanted.make(self, s, 1);
            took = began.elapsed().as_secs_f64() * 1000.0;
            each = Some(took / wanted.wanted[0].1.pixels.max(1.0));
        }
        let left = count - wanted.next.load(Ordering::Relaxed).min(count);
        let still = wanted.wanted[count - left..].iter().map(|(_, wanted)| wanted.pixels).sum::<f64>();
        if left > 1 && self.looking.is_none() && self.trying.is_none() && each.is_some_and(|each| each * still >= self.lanes_from) {
            took += self.beside(s, &what, left, (largest, largest), at.center).unwrap_or(0.0);
        }
        // (All of them, or those a lane was lost with.)
        let began = std::time::Instant::now();
        wanted.make(self, s, usize::MAX);
        took += began.elapsed().as_secs_f64() * 1000.0;
        if self.moments_took.len() >= REMEMBERED {
            self.moments_took.clear();
        }
        self.moments_took.insert(name, took / all);
        let mut made = wanted.made.lock().unwrap_or_else(PoisonError::into_inner);
        for (k, came) in made.drain(..) {
            // (Whoever made it, it is this frame that needs it.)
            if let Some(key) = came.as_ref().and_then(|came| came.key) {
                self.rasters.shelf().get(key);
            }
            faces[k] = came;
        }
        faces
    }

    /// The picture that a layer is, or its footage, so large.
    fn bare_face(&mut self, l: &Layer, scale: f64) -> Option<Came> {
        let (whole, w, h) = match self.footage.get(&l.id).filter(|_| l.kind == "video") {
            Some(film) => (film.picture.clone(), film.width, film.height),
            None if l.kind == "video" => return None,
            None => self.picture(l).map(|p| (p.clone(), f64::from(p.width()), f64::from(p.height())))?,
        };
        let times = if l.three_d { (-scale.log2()).round().max(0.0) as u32 } else { 0 };
        let (made, _) = made_smaller(self.rasters.shelf(), &whole, times);
        // (An odd one's half is of the clear pixels beyond its edge too.)
        let of_one = f64::from(1u32 << times);
        let (across, down) = (w / f64::from(whole.width()) * of_one, h / f64::from(whole.height()) * of_one);
        let logical = Rect::new(-w / 2.0, -h / 2.0, f64::from(made.width()) * across, f64::from(made.height()) * down);
        Some(Came { picture: made, logical, scale: 1.0, key: None })
    }

    /// The picture kept under `key`, or under that of the whole of it, for copies to be
    /// laid from; none within it: nothing is drawn in it.
    fn face(&mut self, key: u64) -> Option<Option<Came>> {
        let Some((kept, logical, scale)) = self.rasters.shelf().memory(|m| m.face(key))? else { return Some(None) };
        let picture = self.rasters.get(kept)?;
        Some(Some(Came { picture, logical, scale, key: Some(kept) }))
    }

    /// The same as soon as the renderer that makes it now has made it; else the making of
    /// it, for the others to wait for (Renderer::waited_for).
    pub(crate) fn face_or_making(&mut self, key: Option<u64>) -> Result<Option<Came>, Option<keys::Making>> {
        let Some(key) = key else { return Err(None) };
        if let Some(face) = self.face(key) {
            return Ok(face);
        }
        if self.quick {
            return Err(None);
        }
        let stop = self.stop.clone();
        let given_up = || stop.as_ref().is_some_and(|s| s.load(Ordering::Relaxed));
        let shelf = self.rasters.shelf().clone();
        let found = || {
            let Some((kept, logical, scale)) = shelf.memory(|m| m.face(key))? else { return Some(None) };
            shelf.get(kept).map(|picture| Some(Came { picture, logical, scale, key: Some(kept) }))
        };
        shelf.found_or_making(key, &given_up, found)
    }

    /// A picture made for copies to be laid from, kept without what is clear round what is
    /// drawn in it; `logical`: the box of that then. None where nothing is.
    pub(crate) fn keep_face(&mut self, key: &mut Option<u64>, made: effects::Made, logical: &mut Rect, scale: f64) -> Option<Arc<Still>> {
        let whole = key.filter(|_| self.trying.is_none());
        let picture = match made {
            effects::Made::Here(mut all) => lay::drawn_box(&all).and_then(|b| {
                let size = (all.width(), all.height());
                // (With the pixels beside it: it is read between the two there.)
                let b = [b[0].saturating_sub(1), b[1].saturating_sub(1), (b[2] + 1).min(size.0), (b[3] + 1).min(size.1)];
                if b == [0, 0, size.0, size.1] {
                    return Some(Arc::new(Still::from(all)));
                }
                let (w, h) = (f64::from(b[2] - b[0]), f64::from(b[3] - b[1]));
                *logical = Rect::new(logical.x + f64::from(b[0]) / scale, logical.y + f64::from(b[1]) / scale, w / scale, h / scale);
                lay::cut_box(&mut all, b).map(|cut| Arc::new(Still::from(cut)))
            }),
            // (On the card: as it is.)
            made => Some(made.still()),
        };
        *key = key.map(|key| keys::mixed(key, CUT));
        if let (Some(whole), Some(key)) = (whole, *key) {
            if let Some(picture) = &picture {
                self.rasters.put(key, picture.clone());
            }
            let face = picture.as_ref().map(|_| (key, *logical, scale));
            self.rasters.shelf().memory(|m| m.set_face(whole, face));
        }
        picture
    }
}

impl Faces {
    /// The next of them made, up to `most`, until there are none left.
    pub(crate) fn make(&self, by: &mut Renderer, s: &Scene, most: usize) {
        let frames = Frames::new(s);
        let packs = by.packs.clone();
        let of = Repeated::of(s, &frames, self.i, &packs, (1.0, 1.0, 0.0, 0.0));
        for _ in 0..most {
            let next = self.next.fetch_add(1, Ordering::Relaxed);
            let Some((which, wanted)) = self.wanted.get(next) else { return };
            if by.stopped() {
                return;
            }
            let came = self.one(by, &of, wanted);
            self.made.lock().unwrap_or_else(PoisonError::into_inner).push((*which, came));
        }
    }

    fn one(&self, by: &mut Renderer, of: &Repeated, wanted: &Wanted) -> Option<Came> {
        let (l, shows) = (of.l, &wanted.shows);
        let scale = f64::from_bits(shows.scale);
        // A picture is not read further apart than every other pixel of it.
        let halves = if self.deep && matches!(l.kind.as_bytes(), b"image" | b"video") { (-1.0 - scale.log2()).round().max(0.0) as u32 } else { 0 };
        let drawn = scale * f64::from(1u32 << halves);
        let painter = match shows.corner.map(|c| c.map(f64::from_bits)) {
            Some([x, y]) => Transform::affine(drawn, 0.0, 0.0, drawn, x, y),
            // (Neither turned nor stretched it would be put on whole pixels: turned over
            // it is not, and is as large.)
            None => Transform::affine(drawn, 0.0, 0.0, -drawn, 0.0, 0.0),
        };
        let [t, look, cut] = shows.at.map(f64::from_bits);
        let _heard = (look != t || self.late).then(|| sound::SoundMomentScope::new(of.s, l.start + look));
        let mut came = by.drawn_alone(of, (t, look, cut), &painter, f64::from_bits(shows.focus), &wanted.smear, self.staging && halves == 0);
        let shelf = by.rasters.shelf().clone();
        if let Some(came) = came.as_mut().filter(|_| halves > 0) {
            let of_one = f64::from(1u32 << halves);
            let (smaller, key) = made_smaller(&shelf, &came.picture, halves);
            let (w, h) = (f64::from(smaller.width()) * of_one / came.scale, f64::from(smaller.height()) * of_one / came.scale);
            *came = Came { picture: smaller, logical: Rect::new(came.logical.x, came.logical.y, w, h), scale: came.scale / of_one, key: key.filter(|_| came.key.is_some()) };
        }
        if let Some(told) = wanted.told.filter(|_| !by.stopped() && !by.lacked) {
            match &came {
                None => shelf.memory(|m| m.set_face(told, None)),
                Some(Came { key: Some(key), logical, scale, .. }) => shelf.memory(|m| m.set_face(told, Some((*key, *logical, *scale)))),
                Some(_) => {}
            }
        }
        came
    }
}

/// The copies of one layer being laid.
struct Laying<'a> {
    of_it: Of,
    i: usize,
    packs: &'a Packs,
    view: (f64, f64, f64, f64),
    field: &'a Field,
    pass: &'a Pass,
    light: Option<&'a Arc<lights::SceneLighting>>,
    lens: Option<Lens>,
    main: Transform,
    boxed: bool,
    /// Something in the Main moves: flat pictures are laid at whole pixels.
    animated: bool,
    /// Its size is keyed.
    steps: bool,
    rests: Option<[[f64; 3]; 3]>,
    told: Option<u64>,
    /// All that is seen of it one of its effects draws, and tells what (`Effect::draws`).
    tells: bool,
    /// Letters that would be drawn as outlines, each by itself.
    letters: bool,
    /// It lies in depth.
    deep: bool,
    /// It is a picture seen in depth, smaller by halves.
    halved: bool,
    center: f64,
    /// The one moment asked for, and else the least number of them.
    only: Option<f64>,
    /// At how many the copy that goes farthest is drawn.
    goes: usize,
    least: usize,
    /// The most there may be (Renderer::blur_cap).
    cap: usize,
}

impl Laying<'_> {
    /// The layer to be asked where it is, `s` having it.
    fn repeated<'b>(&'b self, s: &'b Scene, frames: &'b Frames<'b>) -> Repeated<'b> {
        Repeated { s, frames, i: self.i, l: &s.layers[self.i], packs: self.packs, view: self.view, rests: self.rests }
    }

    /// The `m`th of so many moments of the shutter, or the one asked for.
    fn time(&self, s: &Scene, m: usize, of: usize) -> f64 {
        self.only.unwrap_or_else(|| s.shutter_moment(self.center, m, of))
    }

    /// Where in a pixel a picture is read at that moment.
    fn shift(&self, s: &Scene, m: usize, samples: usize) -> (f64, f64) {
        match self.only {
            None => spread(m, samples),
            // (Drawn by itself, a moment tells by its time which it is.)
            Some(at) => {
                let into = (at - self.center - s.shutter_opens()) / s.shutter_length().max(1e-9);
                spread(((into.clamp(0.0, 1.0) * self.goes as f64) as usize).min(self.goes.saturating_sub(1)), self.goes)
            }
        }
    }

    /// Where these copies go, moment by moment, and what they show there.
    fn plan(&self, of: &Repeated, copies: &[u32], all: &Moments) -> Part {
        let (l, s) = (of.l, of.s);
        let mut part = Part { moments: Vec::new(), copies: Vec::with_capacity(copies.len()) };
        // Which row those of a layer so late are, at so many moments; 0: at the frame.
        let mut known: Vec<((u32, usize), u32)> = Vec::new();
        let mut begin = |part: &mut Part, late: u32, samples: usize| {
            if let Some((_, row)) = known.iter().rev().find(|(of, _)| *of == (late, samples)) {
                return *row;
            }
            let row = all.rows.lock().unwrap_or_else(PoisonError::into_inner).entry((late, samples)).or_default().clone();
            row.get_or_init(|| {
                let by = &self.field.lates[late as usize];
                match samples {
                    0 => vec![self.moment(of, by, self.center, all)],
                    _ => (0..samples).map(|m| self.moment(of, by, self.time(s, m, samples), all)).collect(),
                }
            });
            part.moments.push(row);
            known.push(((late, samples), part.moments.len() as u32 - 1));
            part.moments.len() as u32 - 1
        };
        for &which in copies {
            let one = &self.field.copies[which as usize];
            let late = &self.field.lates[one.late as usize];
            let (goes, within) = late.goes;
            let turns = if self.field.shows_others(one) { drawn_at(goes, self.cap) } else { 0 };
            let own = |at: f64| steady(of.own_time(at, late.by));
            let rest = own(self.center);
            let stands = Stands::of(l, one.copy);
            let still = (begin(&mut part, one.late, 0), 0);
            let resting = part.moment(still);
            let resting = stands.on(&resting.then.plane, &resting.then.steps);
            let fine = self.spreads(late, one, &resting);
            // How often it is laid; and whether each time as it is at the frame.
            let (samples, stays) = match (self.only, one.samples) {
                (Some(_), _) => (1, false),
                (None, 0) => (if fine != (0.0, 0.0) { laid_at(READ, self.cap).min(READ) } else { 1 }, true),
                (None, samples) => (laid_at((samples as usize).max(turns), self.cap), false),
            };
            let by_itself = !one.large.is_finite() || self.too_large(late, one);
            // (Where what goes in it is averaged ahead of its effects they see no moments.)
            let told = self.tells && !(stays && within) && (by_itself || as_told(l, &late.own, self.field.round.unwrap_or(0.0), one.large));
            let samples = if !told { samples.max(self.least) } else if stays { 1 } else { samples };
            let mut copy = Planned { which, samples, stays, by_itself: by_itself && !told, told, fine, lays: Vec::new() };
            if copy.by_itself {
                part.copies.push(copy);
                continue;
            }
            let row = if stays { still.0 } else { begin(&mut part, one.late, samples) };
            copy.lays.reserve_exact(samples);
            // What the layer shows at a moment: what it draws, and what its effects are told.
            let mut content = (usize::MAX, [rest; 3]);
            let smeared = if stays && within { goes } else { 0 };
            for m in 0..samples {
                let moment = if stays { still } else { (row, m as u32) };
                let now = part.moment(moment);
                if now.opacity <= 0.0 {
                    continue;
                }
                let plane = stands.on(&now.then.plane, &now.then.steps);
                if !stays && turns > 0 {
                    let turn = if self.only.is_some() { 0 } else { m * turns / samples };
                    if content.0 != turn {
                        let now = own(self.time(s, turn, turns));
                        content = (turn, [if goes > 0 { now } else { rest }, if one.looks { now } else { rest }, rest]);
                    }
                }
                let (shows, plane) = if told { (shows_told(content.1, one.large), plane) } else { self.shows(one, (&plane, &resting), content.1, smeared) };
                copy.lays.push(Lays { m: m as u32, moment, shows, face: 0, plane });
            }
            part.copies.push(copy);
        }
        part
    }

    /// The picture that shows this, of a layer so late.
    fn wanted(&self, of: &Repeated, late: u32, shows: Shows) -> Wanted {
        let late = &self.field.lates[late as usize];
        let smear: Vec<f64> = (0..shows.smeared).map(|k| steady(of.own_time(of.s.shutter_moment(self.center, k, shows.smeared), late.by))).collect();
        let told = self.told.map(|told| {
            let mut h = std::collections::hash_map::DefaultHasher::new();
            (shows, smear.iter().map(|t| t.to_bits()).collect::<Vec<_>>()).hash(&mut h);
            keys::mixed(told, h.finish())
        });
        let (scale, round) = (f64::from_bits(shows.scale), 2.0 * self.field.round.unwrap_or(0.0));
        Wanted { shows, smear, told, pixels: (late.own.w + round) * scale * (late.own.h + round) * scale }
    }

    /// Those of a part laid: which each is, and whether it is to be drawn by itself after
    /// all.
    fn lay(&self, of: &Repeated, part: &Part, faces: &[Option<Came>]) -> Vec<(u32, Laid, bool)> {
        let mut outlines: HashMap<u64, Option<outlines::Shape>> = HashMap::new();
        let mut done = Vec::with_capacity(part.copies.len());
        for planned in &part.copies {
            let copy = self.field.copies[planned.which as usize].copy;
            let mut laid = Laid::at(planned.samples);
            let mut by_itself = planned.by_itself;
            for lays in planned.lays.iter().filter(|_| !planned.told) {
                let (moment, plane) = (part.moment(lays.moment), &lays.plane);
                let thing = if self.of_it == Of::Outline {
                    let world = self.main.then(&plane.in_the_main(of.view));
                    match self.outline(of, f64::from_bits(lays.shows.at[0]), moment, &Placed { world: &world, view: self.pass.view }, &mut outlines) {
                        Ok(thing) => thing,
                        Err(()) => {
                            by_itself = true;
                            break;
                        }
                    }
                } else {
                    let (x, y) = planned.fine;
                    let shift = if planned.fine == (0.0, 0.0) { planned.fine } else { self.shift(of.s, lays.m as usize, planned.samples) };
                    faces[lays.face as usize].as_ref().and_then(|came| self.put(of.l, came, plane, (shift.0 * x, shift.1 * y)))
                };
                if let Some((thing, b)) = thing {
                    let opacity = if moment.faded.is_some() { 1.0 } else { moment.opacity as f32 };
                    laid.lay(lays.m as usize, Place { thing, dress: self.dress(of, moment, plane, copy, opacity), fade: 255 }, b);
                }
            }
            done.push((planned.which, laid, by_itself));
        }
        done
    }

    /// The layer's outline at its own frame `t` where a copy of it stands, and the box of
    /// the frame it is drawn in; none where nothing of it shows. Not where it has to be
    /// drawn whole.
    #[allow(clippy::type_complexity)]
    fn outline<'b>(&self, of: &Repeated<'b>, t: f64, moment: &Moment, placed: &Placed, known: &mut HashMap<u64, Option<outlines::Shape<'b>>>) -> Result<Option<(Thing, [u32; 4])>, ()> {
        let (width, height) = self.pass.size;
        if self.pass.staging {
            let Some(shape) = known.entry(t.to_bits()).or_insert_with(|| outlines::Shape::of(of.l, of.frames, of.i, t)) else { return Ok(None) };
            return match shape.put(moment.faded.as_ref(), placed, (width, height)) {
                outlines::Put::There(laid, b) => Ok(Some((Thing::Laid(laid, b), b))),
                outlines::Put::Nothing => Ok(None),
                outlines::Put::Not => Err(()),
            };
        }
        let Some(shape) = shapes::prepare(moment.faded.as_ref().unwrap_or(of.l), of.frames, of.i, t, placed) else { return Ok(None) };
        match shape.by_rows(width, height) {
            Some(b) => Ok(Some((Thing::Shape(Box::new(shape), b), b))),
            None => Err(()),
        }
    }

    fn moment(&self, of: &Repeated, late: &Late, frame: f64, all: &Moments) -> Moment {
        let l = of.l;
        let then = of.then(if l.motion_blur { frame } else { self.center }, late.by);
        let value = |which: usize| of.frames.value(of.i, which as i32, then.t);
        let opacity = value(slot::OPACITY).clamp(0.0, 1.0);
        let flat = self.of_it == Of::Outline && !l.three_d && opacity < 1.0 && opacity > 0.0;
        let fog = all.fog(of, frame);
        let lit = (self.light.is_some() || fog.any()).then(|| {
            let shines = |which: usize| (value(which).clamp(0.0, 100.0) / 100.0) as f32;
            let (world, from) = (of.frames.world_matrix_late(of.i, then.frame, then.late), of.frames.parent_matrix(of.i, then.frame));
            (world, from, fog, (shines(slot::SURFACE_SHINE), shines(slot::SURFACE_GLOSS)))
        });
        Moment { faded: flat.then(|| inked(l, opacity)), then, opacity, lit }
    }

    /// The fog and the light on a copy, and so much opacity; none where there is nothing
    /// of that.
    fn dress(&self, of: &Repeated, moment: &Moment, plane: &Plane, copy: u32, opacity: f32) -> Option<lay::Dress> {
        let Some((world, from, fog, shines)) = &moment.lit else {
            return (opacity < 1.0).then(|| lay::Dress::new(None, opacity));
        };
        let world = repeat::copy_stands(of.l, world.clone(), copy, self.rests.as_ref().map(|rests| (rests, from)));
        let painter = plane.transform();
        let mist = fog::OnPlane::new(&painter, &world, fog);
        let light = self.light.and_then(|light| lights::OnPlane::new(&painter, &world, light, *shines, of.i as i32, lights::shows(of.l)));
        (mist.is_some() || light.is_some() || opacity < 1.0).then(|| lay::Dress::new(mist, opacity).lit(light))
    }

    /// The size a copy's picture is made at in depth, by half octaves: few of them, for
    /// many copies to share one. (A picture's by whole ones: it is halved.)
    fn size(&self, one: &One) -> f64 {
        let finer = if self.letters { LETTERS } else { FINER };
        let to_one = if self.halved { 1.0 } else { 2.0 };
        2f64.powf(((one.large.log2() + finer) * to_one).ceil().max(f64::from(SMALLEST) * to_one) / to_one)
    }

    /// Whether such a picture of it is too large to be shared.
    fn too_large(&self, late: &Late, one: &One) -> bool {
        if self.of_it != Of::Drawn {
            return false;
        }
        let round = 2.0 * self.field.round.unwrap_or(0.0);
        let scale = if self.deep { self.size(one) } else { one.large * 1.2 };
        (late.own.w + round) * scale * (late.own.h + round) * scale > MOST
    }

    /// How wide a part of a pixel the readings of a copy's picture are spread over, across
    /// and down: all of it where many of the picture's own lie under it, none where they
    /// are about as large. (Drawn by whole pixels and read between them, a picture is as
    /// soft by itself as if that were spread over the root of three of its own.)
    fn spreads(&self, late: &Late, one: &One, plane: &Plane) -> (f64, f64) {
        if !self.deep || self.of_it == Of::Outline || !one.large.is_finite() {
            return (0.0, 0.0);
        }
        let Some([[a, b], [c, d]]) = plane.steps(late.own.center()) else { return (0.0, 0.0) };
        // How many of the picture's lie side by side under one of the frame's.
        let scale = self.size(one) / (a * d - b * c).abs().max(1e-12);
        let by = |under: f64| (1.0 - 3.0 / (under * under)).max(0.0).sqrt();
        (by(scale * d.hypot(b)), by(scale * c.hypot(a)))
    }

    /// What a copy whose plane is `plane` (`resting` at the frame) shows, and that plane
    /// again: moved by a very small part of a pixel where one picture then does for many.
    fn shows(&self, one: &One, (plane, resting): (&Plane, &Plane), at: [f64; 3], smeared: usize) -> (Shows, Plane) {
        let shows = |scale: f64, corner: Option<[f64; 2]>, focus: f64| Shows {
            at: at.map(f64::to_bits),
            smeared,
            scale: scale.to_bits(),
            corner: corner.map(|corner| corner.map(f64::to_bits)),
            focus: focus.to_bits(),
        };
        if self.of_it == Of::Outline {
            return (shows(1.0, None, 0.0), *plane);
        }
        if self.of_it == Of::Bare {
            let scale = if self.deep { self.size(one).min(1.0) } else { 1.0 };
            return (Shows { at: [0; 3], smeared: 0, ..shows(scale, None, 0.0) }, *plane);
        }
        if self.deep {
            let scale = self.size(one);
            let focus = self.lens.as_ref().map_or(0.0, |lens| focus_step(lens.blur(resting.at[2]), scale));
            return (shows(scale, Some([0.0; 2]), focus), *plane);
        }
        let t = plane.transform();
        let quantized = self.animated && self.steps;
        let scale = raster::scale_flat(&t, quantized);
        if quantized || !raster::upright(&t) {
            return (shows(scale, None, 0.0), *plane);
        }
        // At the pixel it is nearest in a Main that moves, else as near as is seen.
        let mut plane = *plane;
        let corner = if self.animated {
            [0.0; 2]
        } else {
            const PART: f64 = 64.0;
            (plane.at[0], plane.at[1]) = ((plane.at[0] * PART).round() / PART, (plane.at[1] * PART).round() / PART);
            [plane.at[0] - plane.at[0].floor(), plane.at[1] - plane.at[1].floor()]
        };
        (shows(scale, Some(corner), 0.0), plane)
    }

    /// A picture where a copy stands, moved by so much of a pixel, and the box of the
    /// frame it is drawn in. None where nothing of it shows.
    fn put(&self, l: &Layer, came: &Came, plane: &Plane, shift: (f64, f64)) -> Option<(Thing, [u32; 4])> {
        let size = (came.picture.width(), came.picture.height());
        let quality = read_of(l);
        let place = if self.of_it == Of::Bare && self.boxed { plane.within(&self.main) } else { *plane };
        let b = &came.logical;
        let way = if self.of_it == Of::Bare {
            let place = place.of_picture((b.x, b.y), (b.w / f64::from(size.0), b.h / f64::from(size.1)), shift);
            if place.is_affine() { Way::Read(crate::affine(&place)) } else { Way::Through(place) }
        } else {
            let one = 1.0 / came.scale;
            if self.deep {
                Way::Through(place.of_picture((b.x, b.y), (one, one), shift))
            } else {
                Way::of(size, Rect::new(b.x, b.y, f64::from(size.0) / came.scale, f64::from(size.1) / came.scale), &place.transform())
            }
        };
        let covers = way.lies(self.pass.size, size, quality)?.covers.map(|v| v as u32);
        Some((Thing::Picture { picture: came.picture.clone(), way, quality }, covers))
    }
}

/// How much the lens blurs what is drawn so many pixels to one of the layer's, by steps
/// too small to be seen: a quarter of a pixel, or a twentieth of the whole. Copies
/// nearly as far off are one picture then, and the next frame's are too.
fn focus_step(focus: f64, scale: f64) -> f64 {
    let wide = focus * scale;
    if !(wide > 0.0) {
        return 0.0;
    }
    let held = if wide < 8.0 { ((wide * 4.0).round() / 4.0).max(0.25) } else { 2f64.powf((wide.log2() * 16.0).round() / 16.0) };
    held / scale
}

/// The frame in tiles.
#[derive(Clone, Copy)]
struct Tiled {
    across: usize,
    down: usize,
}

impl Tiled {
    fn of((width, height): (u32, u32)) -> Tiled {
        Tiled { across: (width as usize).div_ceil(TILE).max(1), down: (height as usize).div_ceil(TILE).max(1) }
    }

    fn many(&self) -> usize {
        self.across * self.down
    }

    /// Those a box lies on.
    fn under(self, b: [u32; 4]) -> impl Iterator<Item = usize> {
        let [x0, y0, x1, y1] = b.map(|v| v as usize);
        (y0 / TILE..y1.div_ceil(TILE).min(self.down)).flat_map(move |y| (x0 / TILE..x1.div_ceil(TILE).min(self.across)).map(move |x| y * self.across + x))
    }
}

/// How one that is laid once lies to those that are laid at more moments, and to what lies
/// between them.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Lies {
    Under,
    Among,
    Over,
}

/// A copy that is drawn from what its effect tells.
struct Flown<'a> {
    at: &'a Laying<'a>,
    part: &'a Part,
    planned: &'a Planned,
    sketches: &'a [Option<Arc<Sketch>>],
    /// In how many spells of the shutter, as long as one another, it is drawn. All its
    /// moments in one of them are drawn at once, one picture that is laid over what the
    /// others come to in it: as those go by one another meanwhile, that is not what each
    /// moment would show, and the less so the shorter it is.
    spells: usize,
}

impl<'a> Flown<'a> {
    fn of(at: &'a Laying<'a>, part: &'a Part, planned: &'a Planned, sketches: &'a [Option<Arc<Sketch>>]) -> Flown<'a> {
        Flown { at, part, planned, sketches, spells: 1 }
    }

    fn one(&self) -> &One {
        &self.at.field.copies[self.planned.which as usize]
    }

    /// Where it lies at the moments of one of its spells.
    fn lays(&self, spell: usize) -> &'a [Lays] {
        let of = |lays: &Lays| lays.m as usize * self.spells / self.planned.samples.max(1);
        let all = &self.planned.lays;
        &all[all.partition_point(|lays| of(lays) < spell)..all.partition_point(|lays| of(lays) <= spell)]
    }

    /// It at these moments, as it is drawn from what is told. None where it did not tell.
    fn moments(&self, spell: usize) -> Option<Vec<sketch::Moment<'a>>> {
        let many = (self.planned.samples / self.spells).max(1) as f32;
        let moments = self.lays(spell).iter().map(|lays| {
            let weight = self.part.moment(lays.moment).opacity as f32 / many;
            Some(sketch::Moment { sketch: self.sketches[lays.face as usize].as_deref()?, plane: lays.plane, weight })
        });
        moments.collect()
    }

    /// What was drawn of it in one of them, a part of that picture, laid at `at` in the
    /// frame.
    fn put(&self, of: &Repeated, spell: usize, (picture, from, size): (&Arc<Still>, (u32, u32), (u32, u32)), at: (u32, u32)) -> (Place, [u32; 4]) {
        let lays = self.lays(spell);
        let middle = &lays[lays.len() / 2];
        let way = Way::Part { x: at.0 as i32, y: at.1 as i32, from, size };
        let thing = Thing::Picture { picture: picture.clone(), way, quality: tiny_skia::FilterQuality::Nearest };
        let dress = self.at.dress(of, self.part.moment(middle.moment), &middle.plane, self.one().copy, 1.0);
        (Place { thing, dress, fade: 255 }, [at.0, at.1, at.0 + size.0, at.1 + size.1])
    }

    /// How far it goes over the frame while the shutter is open, what it draws going by
    /// itself and with it, and the box of the frame it is seen in all the while.
    fn goes(&self) -> (f64, [f64; 4]) {
        let (w, h) = self.at.pass.size;
        let (w, h) = (f64::from(w), f64::from(h));
        let mut far = 0.0;
        let mut b = [f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY];
        let mut before: Option<(&Lays, &Sketch)> = None;
        for lays in &self.planned.lays {
            let Some(sketch) = self.sketches[lays.face as usize].as_deref().filter(|sketch| !sketch.is_empty()) else { continue };
            let corners = sketch.box_of_it();
            let Some(there) = corners.map(|p| lays.plane.put_before(p)).into_iter().collect::<Option<Vec<(f64, f64)>>>() else { return (f64::INFINITY, [0.0, 0.0, w, h]) };
            b = there.iter().fold(b, |b, p| [b[0].min(p.0), b[1].min(p.1), b[2].max(p.0), b[3].max(p.1)]);
            if let Some((then, was)) = before {
                let with_it = corners.iter().zip(&there).filter_map(|(&p, now)| then.plane.put_before(p).map(|then| (now.0 - then.0).hypot(now.1 - then.1)));
                far += with_it.fold(0.0, f64::max) + if then.face == lays.face { 0.0 } else { sketch.farthest_from(was) * self.one().large };
            }
            before = Some((lays, sketch));
        }
        (far, [b[0].max(0.0), b[1].max(0.0), b[2].min(w), b[3].min(h)])
    }
}

/// In how many spells of the shutter each of them is drawn: in more than one only where two
/// of them lie over one another that both go far meanwhile, each in as many as it takes
/// with those of them it lies with.
fn in_spells(told: &mut [Flown]) {
    let goes: Vec<(f64, [f64; 4])> = share::mapped(told, Flown::goes);
    let far: Vec<usize> = (0..told.len()).filter(|&k| goes[k].0 > SPELL).collect();
    for (n, &i) in far.iter().enumerate() {
        for &k in &far[..n] {
            let ((goes_i, a), (goes_k, b)) = (goes[i], goes[k]);
            if a[0].max(b[0]) >= a[2].min(b[2]) || a[1].max(b[1]) >= a[3].min(b[3]) {
                continue;
            }
            let both = ((goes_i.min(goes_k) / SPELL).ceil() as usize).clamp(1, SPELLS).next_power_of_two().min(SPELLS);
            for one in [i, k] {
                told[one].spells = told[one].spells.max(both);
            }
        }
    }
    for one in told {
        while one.planned.samples % one.spells != 0 {
            one.spells /= 2;
        }
    }
}

/// Copies being drawn, each in each of its spells, by all the workers there are, the
/// largest first.
struct AtWork<'a> {
    s: &'a Scene,
    center: f64,
    /// Which of them, in which of its spells; and the order they are taken in.
    all: Vec<(usize, usize)>,
    order: Vec<usize>,
    stopped: &'a (dyn Fn() -> bool + Sync),
}

impl<'a> AtWork<'a> {
    fn of(s: &'a Scene, told: &[Flown], stopped: &'a (dyn Fn() -> bool + Sync)) -> Option<AtWork<'a>> {
        let center = told.first()?.at.center;
        let all: Vec<(usize, usize)> = told.iter().enumerate().flat_map(|(k, one)| (0..one.spells).map(move |spell| (k, spell))).collect();
        let mut order: Vec<usize> = (0..all.len()).collect();
        order.sort_by(|&a, &b| told[all[b].0].one().large.total_cmp(&told[all[a].0].one().large));
        Some(AtWork { s, center, all, order, stopped })
    }

    /// Something done to each of them.
    fn each(&self, visit: &(dyn Fn(&Frames, usize, &mut Bench) + Sync)) {
        thread_local! {
            static AT_WORK: std::cell::RefCell<Bench> = std::cell::RefCell::default();
        }
        crate::reserve::by_all(self.order.len(), true, &|next| {
            let frames = Frames::about(self.s, self.center);
            AT_WORK.with_borrow_mut(|bench| {
                while let Some(n) = next().filter(|_| !(self.stopped)()).map(|n| self.order[n]) {
                    visit(&frames, n, bench);
                    bench.keep(BENCH);
                }
            });
        });
    }
}

/// One of them as the card was asked for it: where it lies there and where in the frame,
/// none where it is to be drawn here; and how much there is to do for it.
type Asked = (Option<(flock::There, (u32, u32))>, Option<flock::Work>);

/// What was drawn of a pass's layers before any of them was laid (`tell_ahead`): of a
/// layer's copy, it in each of its spells.
#[derive(Default)]
pub(crate) struct Ahead(HashMap<(usize, u32), Vec<Asked>>);

impl Ahead {
    /// All of these, where they all are.
    fn take(&mut self, told: &[Flown]) -> Option<Vec<Asked>> {
        if self.0.is_empty() {
            return None;
        }
        let all: Vec<Option<Vec<Asked>>> = told.iter().map(|one| self.0.remove(&(one.at.i, one.planned.which)).filter(|asked| one.at.only.is_none() && asked.len() == one.spells)).collect();
        Some(all.into_iter().collect::<Option<Vec<Vec<Asked>>>>()?.into_iter().flatten().collect())
    }
}

/// Those copies drawn, in their order: on the card, all at once, where that was not done
/// ahead, or here. None where its effect did not tell.
fn drawn_from(s: &Scene, told: &[Flown], ahead: &mut Ahead, stopped: &(dyn Fn() -> bool + Sync)) -> Vec<Option<Laid>> {
    let Some(work) = AtWork::of(s, told, stopped) else { return Vec::new() };
    let Laying { least, pass, .. } = *told[0].at;
    let (there, works) = match ahead.take(told) {
        Some(asked) => asked.into_iter().unzip(),
        None => drawn_there(told, &work),
    };
    type Put = Option<Option<(Place, [u32; 4])>>;
    let mut done: Vec<Mutex<Put>> = Vec::new();
    done.resize_with(work.all.len(), Mutex::default);
    work.each(&|frames, n, bench| {
        let (k, spell) = work.all[n];
        let one = &told[k];
        let of = one.at.repeated(s, frames);
        let put = match &there[n] {
            Some((there, at)) => Some(Some(one.put(&of, spell, (&there.picture, there.from, there.size), *at))),
            None => {
                let began = std::time::Instant::now();
                let put = one.moments(spell).map(|moments| {
                    let sketch::Drawn { picture, at } = sketch::drawn(&moments, pass.size, bench)?;
                    let size = (picture.width(), picture.height());
                    Some(one.put(&of, spell, (&Arc::new(Still::from(picture)), (0, 0), size), at))
                });
                if let Some(work) = works[n] {
                    flock::drew_here(work, began.elapsed());
                }
                put
            }
        };
        *done[n].lock().unwrap_or_else(PoisonError::into_inner) = put;
    });
    let mut done = done.into_iter().map(|one| one.into_inner().unwrap_or_else(PoisonError::into_inner));
    let laid = told.iter().map(|one| {
        let put: Vec<Put> = done.by_ref().take(one.spells).collect();
        let mut laid = Laid { told: true, ..Laid::at(one.spells) };
        for (spell, put) in put.into_iter().enumerate() {
            if let Some((place, b)) = put? {
                laid.lay(spell, place, b);
            }
        }
        laid.at_all(least.max(one.spells))
    });
    laid.collect()
}

/// Those of them that the card draws, where in the frame each lies; and of those that it
/// could, how much there is to do.
#[allow(clippy::type_complexity)]
fn drawn_there(told: &[Flown], work: &AtWork) -> (Vec<Option<(flock::There, (u32, u32))>>, Vec<Option<flock::Work>>) {
    let all = &work.all;
    let mut there: Vec<Option<(flock::There, (u32, u32))>> = all.iter().map(|_| None).collect();
    let mut works = vec![None; all.len()];
    let staging = told.iter().all(|one| one.at.pass.staging && one.at.light.is_none_or(|light| light.for_the_card()));
    let Some(card) = flock::there().filter(|_| staging) else { return (there, works) };
    let mut asked: Vec<Mutex<Option<(Drawing, (u32, u32))>>> = Vec::new();
    asked.resize_with(all.len(), Mutex::default);
    work.each(&|_, n, _| {
        let (one, spell) = (&told[all[n].0], all[n].1);
        let Some(moments) = one.moments(spell) else { return };
        let drawing = sketch::for_the_card(&moments, one.at.pass.size).ok().flatten().filter(|(drawing, _)| drawing.can_be_drawn(card.limit()));
        *asked[n].lock().unwrap_or_else(PoisonError::into_inner) = drawing;
    });
    let mut asked: Vec<Option<(Drawing, (u32, u32))>> = asked.into_iter().map(|one| one.into_inner().unwrap_or_else(PoisonError::into_inner)).collect();
    works = asked.iter().map(|one| one.as_ref().map(|(drawing, _)| flock::Work::of(drawing))).collect();
    let Some(sum) = works.iter().flatten().copied().reduce(flock::Work::and) else { return (there, works) };
    match flock::goes(sum) {
        flock::Goes::Here => return (there, works),
        flock::Goes::There => {}
        flock::Goes::ThereButOne => {
            // (One of the middling ones.)
            let some: Vec<usize> = (0..asked.len()).filter(|&n| asked[n].is_some()).collect();
            asked[some[some.len() / 2]] = None;
        }
    }
    let (which, asked): (Vec<(usize, (u32, u32))>, Vec<Drawing>) = asked.into_iter().enumerate().filter_map(|(n, one)| one.map(|(drawing, at)| ((n, at), drawing))).unzip();
    for ((n, at), one) in which.into_iter().zip(flock::drawn_there(card, asked)) {
        there[n] = one.map(|one| (one, at));
    }
    (there, works)
}

/// How each of them lies: the mean of moments that all have the same under them, or over
/// them, is their own mean with that under it or over it, so that much is laid once.
fn lying(laid: &[Option<Laid>], frame: (u32, u32)) -> Vec<Lies> {
    let tiled = Tiled::of(frame);
    let mut lies = vec![Lies::Among; laid.len()];
    let mut look = |way: Lies, order: &mut dyn Iterator<Item = usize>| {
        let mut taken = vec![false; tiled.many()];
        for k in order {
            let Some(one) = laid[k].as_ref().filter(|_| lies[k] == Lies::Among) else { continue };
            if one.samples == 1 && !one.places.is_empty() && !tiled.under(one.covers).any(|tile| taken[tile]) {
                lies[k] = way;
            } else {
                tiled.under(one.covers).for_each(|tile| taken[tile] = true);
            }
        }
    };
    look(Lies::Under, &mut (0..laid.len()));
    look(Lies::Over, &mut (0..laid.len()).rev());
    lies
}

/// The copies in acts: those drawn at as many moments together, each over all that is
/// drawn before it where it lies over it. Not where that makes too many of them: how
/// often the one is drawn that needs it most then.
fn in_acts(laid: &mut Vec<Option<Laid>>, frame: (u32, u32)) -> Result<Vec<Act>, usize> {
    let tiled = Tiled::of(frame);
    // Of every tile, the last act anything of it is drawn in.
    let mut last: Vec<u32> = vec![0; tiled.many()];
    let mut samples: Vec<usize> = Vec::new();
    let mut which: Vec<usize> = Vec::with_capacity(laid.len());
    for one in laid.iter().flatten() {
        if one.places.is_empty() {
            which.push(0);
            continue;
        }
        let beneath = tiled.under(one.covers).map(|tile| last[tile]).max().unwrap_or(0) as usize;
        let act = (beneath..samples.len()).find(|&act| samples[act] == one.samples).unwrap_or_else(|| {
            samples.push(one.samples);
            samples.len() - 1
        });
        if samples.len() > ACTS {
            return Err(laid.iter().flatten().map(|one| one.samples).max().unwrap_or(1));
        }
        tiled.under(one.covers).for_each(|tile| last[tile] = act as u32);
        which.push(act);
    }
    let mut acts: Vec<(usize, Vec<Vec<Place>>)> = samples.into_iter().map(|samples| (samples, (0..samples).map(|_| Vec::new()).collect())).collect();
    for (one, act) in laid.drain(..).flatten().zip(which) {
        one.places.into_iter().for_each(|(moment, place)| acts[act].1[moment as usize].push(place));
    }
    Ok(acts.into_iter().map(|(samples, moments)| Act::new(moments, samples, blend::NORMAL)).collect())
}
