//! How much of a layer has to be made for the part of it that shows to come out
//! of its effects just as it does where all of the layer is there.
//!
//! A layer far larger than the frame is drawn only as far as it shows
//! (raster.rs), and its effects work on that. One that makes a pixel out of
//! others -- a blur, a push, a twirl -- would find nothing past the cut, where
//! the layer goes on. So each says how far from a pixel it reads
//! (`wavy_sdk::Effect::reads`, "reads" in a text effect) and the picture is made
//! that much larger than what shows; one that does not say, whoever wrote it, is
//! given all of the layer: the right picture, if a slower one.
//!
//! And one that takes all of the layer by its flags (WFX_WHOLE_LAYER and its
//! like) is given the layer's box however little of it shows -- of the clear room
//! round that, where it says how far it reads, no more than it asks for.
//!
//! An Effect Layer over a part of the frame is a cut like that too: what lies
//! beneath goes on round it. Its effects are given of that as far as they read, and
//! the frame where one does not say (`beneath`). One that takes all of its layer
//! goes by the Effect Layer's own box, and is given that and what they all draw round
//! it, unless it says how far round what it is to make it reads what lies beneath
//! (`wavy_sdk::Effect::reads_beneath`, "readsBeneath"), as one that moves its pixels
//! about does: that it is given too. And one that says that it draws along its
//! layer's edges (WFX_ALONG_EDGES, "alongEdges") -- a shadow within them, a ragged rim
//! -- is given that box and what it draws round it itself, whatever the others do: or
//! its edges would lie out where nothing shows.
//!
//! Past the box there is nothing of the layer to read, but clear room, made for
//! what the effects draw there. That is given as far as they read too: a shadow is
//! drawn there and then blurred, and next to an edge would come out thinner. But
//! room for long rays is many times the layer, so no more of it than leaves the
//! picture of a size worth making (raster.rs), the nearest to what shows -- and none
//! but what shows to effects that say that all is clear to them past the edges
//! (WFX_CLEAR_BEYOND).

use wavy_core::project::frame::Frames;
use wavy_core::project::Layer;

use crate::host::HostEffects;
use crate::packs::{self, Packs};
use crate::raster::{grown, Rect};

/// What a layer's effects, one after another, need of it.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Needs {
    /// How far from a pixel that shows lies what it is made from, in the layer's
    /// own units: all their ways on end, as each reads what the one before made.
    pub far: f64,
    /// How many of them read past the pixel they make.
    pub steps: u32,
    /// How far past the layer's box there may be anything for them to read: as
    /// far as those before the last of them draw.
    pub within: f64,
    /// To one of them not all is clear past the layer's box and what the ones
    /// before draw round it: what it draws there itself it may read again, or go by
    /// where the picture ends.
    pub edges: bool,
    /// One of them takes all of the layer: its box, and so far round that as
    /// those before it draw past it.
    pub all: Option<f64>,
    /// And one goes by the picture it is given -- its size, its corners, round its
    /// edges -- or does not say: it is given what it would be of a layer small
    /// enough to be made whole, to the last clear pixel.
    pub picture: bool,
}

/// The raster's own pixels an effect may read more than it says -- the ones it
/// reads between, and the whole one that a small distance is rounded up to --
/// and the clear ones round a layer that is given for its box: one that reads on
/// past the picture's edge finds there what it does in a larger one.
const BETWEEN: f64 = 4.0;
/// The fewest of the raster's pixels between the places a picture is cut at, and
/// the most.
pub(crate) const STEP: f64 = 16.0;
const WIDEST_STEP: f64 = 256.0;

/// How much of the clear room round a layer there is room for: as much as leaves
/// a picture of all of the layer no more than `most` pixels.
fn clear(b: Rect, whole: &Rect, scale: f64, most: f64) -> f64 {
    furthest(whole.w.max(whole.h), |by| grown(b, by, whole).area() * scale * scale <= most)
}

/// The furthest up to `far` that `does`, as all nearer than that do.
fn furthest(far: f64, does: impl Fn(f64) -> bool) -> f64 {
    if does(far) {
        return far;
    }
    let (mut near, mut far) = (0.0, far);
    for _ in 0..24 {
        let half = (near + far) / 2.0;
        *if does(half) { &mut near } else { &mut far } = half;
    }
    near
}

impl Needs {
    /// The room to give round what shows, in the layer's units, of a picture
    /// with `scale` pixels to each of them.
    pub fn margin(&self, scale: f64) -> f64 {
        self.far + f64::from(self.steps) * BETWEEN / scale
    }

    /// What has to be made of a layer's picture, `whole`, its box `b` in it, for
    /// what is `seen` of it, all in the layer's units: that, and as far round it as
    /// they read wherever there is anything, and all of the layer where one of them
    /// takes it. To one that minds the clear room counts too: what there is room for
    /// round the layer, and round what is seen as much as leaves a picture of no more
    /// than `most` pixels, twice as many with all of the layer in it.
    pub fn read(&self, seen: Rect, b: Rect, whole: &Rect, scale: f64, most: f64) -> Rect {
        let taken = self.taken(b, whole, scale, most);
        let clear = if self.edges { clear(b, whole, scale, most) } else { 0.0 };
        let (far, past) = (self.margin(scale), clear.max(self.within + BETWEEN / scale));
        let there = grown(seen, far, &grown(b, past, whole)).united(&taken.unwrap_or(Rect::NULL));
        let most = if taken.is_some() { 2.0 * most } else { most };
        let with = |round: f64| grown(seen, round, whole).united(&there);
        with(if self.edges { furthest(far, |round| with(round).area() * scale * scale <= most) } else { 0.0 })
    }

    /// What is made of it whatever shows, where one of them takes all of the layer:
    /// the box, and round it what the ones before draw there or, for one that goes by
    /// the picture, as much as there is room for.
    pub fn taken(&self, b: Rect, whole: &Rect, scale: f64, most: f64) -> Option<Rect> {
        let beyond = self.all? + BETWEEN / scale;
        Some(grown(b, if self.picture { clear(b, whole, scale, most) } else { 0.0 }.max(beyond), whole))
    }

    /// These needs in lengths that `keeps` leaves as they were where they do as well,
    /// told which of them it is and what is wanted: while a hand moves a slider
    /// the picture is not cut otherwise at every step of it.
    pub fn kept(self, keeps: impl Fn(u8, f64) -> f64) -> Needs {
        Needs { far: keeps(2, self.far), within: keeps(3, self.within), all: self.all.map(|beyond| keeps(4, beyond)), ..self }
    }

    /// How many of the raster's pixels lie between the places it may be cut at,
    /// counted from where a picture of all of the layer begins.
    pub fn step(&self, scale: f64) -> f64 {
        step_of(self.far * scale)
    }
}

/// The pixels between the places a picture may be cut at whose effects read `far` of
/// them. An effect that reads far does it on a copy some times smaller, halved and
/// halved again, that no more than one or two of its pixels reach as far as that: a
/// power of two no less than half the way. (No more than so many: they are pixels
/// made for nothing, and a pixel of a copy is never a good part of a way that long.)
fn step_of(far: f64) -> f64 {
    (far / 2.0).clamp(STEP, WIDEST_STEP).log2().ceil().exp2()
}

/// What the effects of `l`, whose box is `b`, need of it at its frame `now`: as
/// much as they do at any key of theirs, so that a layer whose settings move is
/// not cut otherwise at every frame.
/// `drawn`: how far past that box the layer itself is, before any of them.
#[allow(clippy::too_many_arguments)]
pub fn of(l: &Layer, packs: &Packs, hosts: Option<&dyn HostEffects>, frames: &Frames, li: usize, (now, fps): (f64, i32), b: Rect, mut drawn: f64) -> Needs {
    let mut needs = Needs::default();
    for name in crate::recipe::order(l, frames, li).iter() {
        let showing = l.applied_effects.bool_or(name, false) && !l.hidden_effects.bool_or(name, false);
        if let Some(e) = packs.effect(name) {
            if !showing {
                continue;
            }
            // (`drawn` is how far past the layer what came before it draws.)
            let draws = packs::one_reaches(l, e, frames, li, b);
            needs.takes(packs::dose(l, e, frames, li).reads(l, e, frames, li, b, now), (drawn, draws), packs::flags_of(e));
            drawn += draws;
            continue;
        }
        drawn += match name.as_str() {
            "Drop Shadow" => l.shadow * 1.5 + crate::effects::shadow_beyond(l),
            "Glow" => l.glow * 1.5,
            "Gaussian Blur" => l.blur * 1.5,
            "Stroke" if showing => crate::surface::stroke_outward_reach(l),
            _ => match hosts.filter(|h| showing && h.has(name)) {
                Some(h) => {
                    let content = (b.w, b.h);
                    let reach = h.reach(l, frames, li, now, fps, name, content);
                    let draws = if reach.is_finite() { reach.max(0.0) } else { 0.0 };
                    needs.takes(h.reads(l, frames, li, now, fps, name, content), (drawn, draws), 0);
                    draws
                }
                None => 0.0,
            },
        };
    }
    needs
}

impl Needs {
    /// An effect more, of such `flags`, that reads so far from a pixel of what is
    /// `drawn` so far past the layer's box, and that itself `draws` so much further.
    /// (One that may read anywhere is given the layer; and round what shows, that
    /// lying past it, as far as there is anything of its own to read.)
    pub(crate) fn takes(&mut self, far: f64, (drawn, draws): (f64, f64), flags: u32) {
        let (told, clear) = (far.is_finite(), flags & wavy_sdk::WFX_CLEAR_BEYOND != 0);
        let far = if told { far } else { draws };
        if far > 0.0 {
            self.far += far;
            self.steps += 1;
            self.within = self.within.max(drawn);
            self.edges |= !clear;
        }
        self.picture |= !told && !clear;
        if !told || packs::takes_by(flags) {
            self.all = Some(self.all.map_or(drawn, |b| b.max(drawn)));
        }
    }
}

/// How much of what lies beneath it the effects of an Effect Layer are given, round
/// the part of the frame it acts on, in the frame's pixels.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Beneath {
    /// So many on every side, as far as the frame goes.
    pub round: i64,
    /// Each that goes by its layer's box (`packs::goes_by_the_box`), by its number
    /// (`PackEffect::serial`), and how many of those it is given.
    pub boxed: Vec<(u64, i64)>,
    /// It begins a whole number of so many from the frame's corner, as a part of a
    /// layer does from the layer's (raster.rs): the smaller copies its effects make
    /// lie on the frame as they do in all of it, wherever the layer goes.
    pub step: i64,
}

/// The pixels that are read `far` off, of no more than `most`, `scale` of them to a
/// unit: so many, and the few that a place between pixels is made of.
pub(crate) fn pixels_to_read(far: f64, scale: f64, most: i64) -> i64 {
    ((far * scale).ceil() as i64).min(most) + BETWEEN as i64
}

/// The pixels from the `first` to the `last` and so many `round` them, of `all` there
/// are, from a whole number of `step` on: which is the first of them, and how many.
pub(crate) fn with_so_many_round((first, last): (i64, i64), round: i64, step: i64, all: i64) -> (i64, i64) {
    let begins = (first - round).max(0) / step * step;
    (begins, (last + round).min(all - 1) - begins + 1)
}

/// That of the Effect Layer `l`, whose box is `b` and which acts on a `part` of a
/// frame of `most` pixels a side, `scale` of them to one of its units, and whose
/// effects draw `draws` past that, all together, at its frame `now`.
///
/// They make what lies there out of as much round it as they read: gone through
/// from the last to the first, what one makes is asked for as far round as the one
/// after it reads. (Other layers and other moments it has none of: what an effect
/// takes by WFX_SEES_LAYERS and WFX_SEES_TIMES is no matter here.)
///
/// One that goes by its layer's box is given that and what they all draw round it, or
/// as much round it as those after it read of what it makes, where one of these reads
/// further than it draws. But one that draws along the edges of what it is given
/// (`packs::draws_along_the_edges`) is given the box and what it draws round that
/// itself, as it is alone, whatever the others do: those are the edges that show. Those
/// after it that read past them find there what it was not given, as past the edge of a
/// pane.
#[allow(clippy::too_many_arguments)]
pub fn beneath(l: &Layer, packs: &Packs, hosts: Option<&dyn HostEffects>, frames: &Frames, li: usize, (now, fps): (f64, i32), (b, part): (Rect, Rect), scale: f64, draws: f64, most: i64) -> Beneath {
    let pixels = |far: f64| pixels_to_read(far, scale, most);
    let drawn = pixels(draws);
    let shows = |name: &str| l.applied_effects.bool_or(name, false) && !l.hidden_effects.bool_or(name, false);
    let (mut round, mut far, mut reading) = (0f64, 0f64, false);
    // What those that go by the box are given, and the most of it. (With none among
    // them that may read `further` than it draws, as any pack's that reads may, what
    // they all draw is `enough` for one of these, and for what is made for it.)
    let (mut boxed, mut widest) = (Vec::new(), 0i64);
    let (mut further, mut enough) = (false, false);
    for name in crate::recipe::order(l, frames, li).iter().rev() {
        // As far round as this one's picture is to be right.
        let after = round.max(widest as f64 / scale);
        let reads = if let Some(e) = packs.effect(name) {
            if !shows(name) {
                continue;
            }
            if packs::goes_by_the_box(e) {
                let given = if packs::draws_along_the_edges(e) {
                    pixels(packs::one_reaches(l, e, frames, li, b))
                } else {
                    enough = true;
                    if further { drawn.max(pixels(round)) } else { drawn }
                };
                boxed.push((e.serial.number(), given));
                widest = widest.max(given);
                continue;
            }
            let dose = packs::dose(l, e, frames, li);
            if packs::flags_of(e) & wavy_sdk::WFX_WHOLE_LAYER != 0 {
                // (It takes the pixels as they are: no smaller copy of them is made.)
                if after.is_finite() { dose.reads_beneath(l, e, frames, li, (part.w, part.h), after, now) } else { 0.0 }
            } else {
                let reads = dose.reads(l, e, frames, li, part, now);
                far += reads;
                reads
            }
        } else {
            // (A shadow comes from as far off as it falls, a stroke from as far as it
            // is wide: further than is in `draws`.)
            let (reads, past) = match name.as_str() {
                "Drop Shadow" if l.shadow > 0.0 => (l.shadow * 3.0 + 7.0, crate::effects::shadow_beyond(l)),
                "Glow" => (l.glow * 3.0, 0.0),
                "Gaussian Blur" => (l.blur * 3.0, 0.0),
                "Stroke" if crate::surface::stroke_pass_on(l) => (0.0, crate::surface::stroke_reads(l)),
                _ => (0.0, 0.0),
            };
            further |= past > 0.0;
            if reads + past > 0.0 {
                round = after + reads + past;
            }
            let Some(h) = hosts.filter(|h| shows(name) && h.has(name)) else { continue };
            let reads = h.reads(l, frames, li, now, fps, name, (part.w, part.h));
            let reads = if reads.is_finite() { reads.max(0.0) } else { f64::INFINITY };
            far += reads;
            reads
        };
        if reads > 0.0 {
            (reading, further) = (true, true);
            round = after + reads + BETWEEN / scale;
        }
    }
    #[cfg(test)]
    if crate::raster::ALL_OF_IT.with(std::cell::Cell::get) {
        return Beneath { round: most, boxed, step: 1 };
    }
    let round = if enough && !further { drawn } else { drawn.max(widest).max(pixels(round)) };
    Beneath { round, boxed, step: if reading { step_of(far * scale) as i64 } else { 1 } }
}
