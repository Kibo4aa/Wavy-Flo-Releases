//! An effect given a part of its layer, as it is on one far larger than the
//! frame (needs.rs): whether it draws there what it draws of the whole. And the
//! same of one on an Effect Layer that covers a part of the frame, given as much
//! round that as it says it reads there.
//!
//! The one check for whatever effect there is, ours or another's: `--check-effect`
//! and Edit Effect's Check make it of the effect they look at, and a test of
//! every effect the program comes with (cut_tests.rs).

use std::sync::{Arc, OnceLock};

use tiny_skia::{IntSize, Pixmap};
use wavy_core::project::Layer;
use wavy_gpu::Still;

use crate::needs::{self, Needs};
use crate::packs::{self, run_in_place_with, Asks, PackEffect, When};
use crate::pixels::{Format, Image, Store};
use crate::raster::Rect;
use crate::repeat::Plane;
use crate::sketch::{self, Bench, Moment};
use crate::viewercheck::Found;
use crate::wanted::Wanted;

pub(crate) const WIDE: usize = 720;
pub(crate) const HIGH: usize = 480;
/// Where the layer lies in the picture, not on whole pixels: with clear room
/// round it, as every layer's picture has.
pub(crate) const LAYER: Rect = Rect { x: 40.25, y: 30.5, w: 640.5, h: 418.75 };
/// What the frame shows of it, by turns: its middle, the picture's own corners
/// with the layer's in them, and strips along its sides.
const SHOWN: [[i32; 4]; 7] = [[270, 190, 160, 110], [0, 0, 160, 110], EDGES[3], [560, 370, 160, 110], EDGES[0], EDGES[4], EDGES[5]];
/// Strips just within the layer's right side, its top and its bottom: the clear
/// room past them does not show, and is not all there where it is not asked for.
/// And over the same sides, that end in the clear room: what the effect draws
/// there, and may blur, goes on past them.
const EDGES: [[i32; 4]; 6] = [[616, 120, 60, 200], [260, 36, 200, 56], [260, 388, 200, 56], [652, 120, 48, 200], [260, 14, 200, 44], [260, 420, 200, 44]];
/// How many of the picture's pixels lie to one of the layer's, by turns.
pub(crate) const SCALES: [f64; 5] = [1.0, 0.5, 1.7, 0.25, 1.0];
pub(crate) const MOMENTS: [f64; 4] = [41.0, 0.0, 237.0, 1290.0];
/// Further apart than this, of 255, is another picture (between two ways to the
/// same numbers the last digits differ).
const SAME: f32 = 2.5;
/// And on an Effect Layer than this: one that takes the more samples the larger its
/// picture is -- Spin Blur, so many pixels apart at the far corner -- takes others of
/// a part, as good as those of the whole. (What is missing altogether is further off.)
const AS_GOOD: f32 = 8.0;
/// And what an effect tells of what it draws, on the mean over all of that: drawn another
/// way, an edge is as sharp and a halo as wide to a few steps of 255, not to the last.
const AS_TOLD: f64 = 4.0;

/// Soft colours, hard edges, thin lines, clear and half-clear parts.
pub(crate) fn picture(width: usize, height: usize) -> Image {
    let mut floats = Vec::with_capacity(width * height * 4);
    for y in 0..height {
        for x in 0..width {
            let (u, v) = (x as f32 / width as f32, y as f32 / height as f32);
            let ring = ((u - 0.5).hypot(v - 0.5) * 40.0).sin() * 0.5 + 0.5;
            let bar = if (x / 23 + y / 17) % 5 == 0 { 1.0 } else { 0.35 };
            let alpha = if u < 0.1 { 0.0 } else if v > 0.8 { 0.5 } else { 1.0 };
            floats.extend_from_slice(&[ring * bar, u * ring, if x % 31 == 0 { 1.0 } else { v * 0.7 }, alpha]);
        }
    }
    Image { width: width as i32, height: height as i32, format: Format::F32, store: Store::Floats(floats) }
}

/// Numbers that follow one another without pattern, the same every run.
pub(crate) struct Dice(pub(crate) u64);

impl Dice {
    pub(crate) fn roll(&mut self) -> f64 {
        self.0 = self.0.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        ((self.0 >> 33) as f64) / (1u64 << 31) as f64
    }
}

/// The numbers an effect's settings are made of, each with its kind and the
/// span it is thrown in: about where it rests, not over the whole of a range
/// that is there for the odd extreme.
fn spans(e: &PackEffect) -> Vec<(usize, u32, f32, f32)> {
    let mut at = 0;
    let mut spans = Vec::new();
    for p in packs::parameters(&e.api) {
        let floats = packs::parameter_floats(p);
        let wide = (p.maximum - p.minimum).abs();
        let reach = if wide <= 400.0 { wide } else { (p.initial.abs() * 4.0).clamp(20.0, 400.0) };
        let low = if wide <= 400.0 { p.minimum } else { (p.initial - reach * 0.5).max(p.minimum) };
        for k in 0..floats {
            match p.kind {
                wavy_sdk::WFX_COLOR => spans.push((at + k, p.kind, 0.0, 1.0)),
                wavy_sdk::WFX_POINT | wavy_sdk::WFX_POINT_3D => spans.push((at + k, p.kind, 0.0, 100.0)),
                _ if floats == 1 => spans.push((at, p.kind, low, (low + reach).min(p.maximum))),
                _ => {}
            }
        }
        at += floats;
    }
    spans
}

/// An effect's settings to be looked at: at rest, at each of its choices, and
/// `throws` more with numbers thrown for about half of them.
pub(crate) fn settings_of(e: &PackEffect, dice: &mut Dice, throws: usize) -> Vec<(String, Vec<f32>)> {
    let rest = packs::default_values(e);
    let mut sets: Vec<(String, Vec<f32>)> = vec![("at rest".into(), rest.clone())];
    let mut at = 0;
    for p in packs::parameters(&e.api) {
        if p.kind == wavy_sdk::WFX_CHOICE {
            for k in 0..=(p.maximum as i32) {
                let mut v = rest.clone();
                v[at] = k as f32;
                sets.push((format!("{} {k}", packs::text(p.id)), v));
            }
        }
        at += packs::parameter_floats(p);
    }
    let spans = spans(e);
    for n in 0..throws {
        let mut v = rest.clone();
        for &(at, kind, low, high) in &spans {
            if dice.roll() < 0.5 {
                let x = low + (high - low) * dice.roll() as f32;
                v[at] = if kind == wavy_sdk::WFX_CHOICE || kind == wavy_sdk::WFX_BOOL { x.round() } else { x };
            }
        }
        sets.push((format!("thrown {n}"), v));
    }
    sets
}

/// The settings that ask the most of a layer: each number by itself at the top
/// of its span -- a blur its widest, a mosaic its largest tile --, and all the
/// switches and choices there are besides as they rest.
pub(crate) fn at_their_most(e: &PackEffect) -> Vec<(String, Vec<f32>)> {
    let rest = packs::default_values(e);
    let numbers = spans(e).into_iter().filter(|s| s.1 == wavy_sdk::WFX_FLOAT);
    numbers
        .map(|(at, _, _, high)| {
            let mut v = rest.clone();
            v[at] = high;
            (format!("number {at} at {high}"), v)
        })
        .collect()
}

/// A part that came out otherwise than in the whole.
pub(crate) struct Cut {
    /// At which settings, how large the picture is to the layer, and which part.
    pub what: String,
    /// How far apart the two are at the most, of 255.
    pub apart: f32,
    /// The share of its pixels that are another.
    pub share: f64,
}

/// What came of the check.
#[derive(Default)]
pub(crate) struct Looked {
    /// The settings that were looked at.
    pub at: usize,
    /// Of those, at how many it was given all there is: no part to look at.
    pub whole: usize,
    /// The furthest it said it reads from a pixel, in the layer's units.
    pub far: f64,
    pub wrong: Vec<Cut>,
}

impl Looked {
    pub fn worst(&self) -> Option<&Cut> {
        self.wrong.iter().max_by(|a, b| a.apart.total_cmp(&b.apart))
    }
}

/// One look: the effect at these settings, `scale` pixels to a unit of the
/// layer, at a frame, of a part of the picture.
pub(crate) struct Look {
    pub what: String,
    pub values: Vec<f32>,
    pub scale: f64,
    pub frame: f64,
    pub shown: [i32; 4],
    /// The first of its layer's effects, all clear round the layer; else after
    /// one that draws all over the picture.
    pub first: bool,
    /// On an Effect Layer, the picture beneath it: how far within what is `shown`
    /// lies the box it covers. (An effect after it takes what it makes from so far
    /// round that.) None: on a layer that is the picture.
    pub within: Option<i32>,
}

/// The looks there are to be had of an effect: at rest, at each of its choices
/// and at `throws` settings more; and with each number at its most, along the
/// layer's edges.
pub(crate) fn looks(e: &PackEffect, throws: usize) -> Vec<Look> {
    // (One that takes all of the layer would be given all of the picture after
    // another: nothing to look at.)
    let takes = packs::takes_the_layer(e);
    let look = |n: usize, (what, values), shown, turn: usize| Look { what, values, scale: SCALES[n % SCALES.len()], frame: MOMENTS[n % MOMENTS.len()], shown, first: takes || turn % 2 == 0, within: None };
    let all = settings_of(e, &mut Dice(20_261_224), throws).into_iter().enumerate();
    let mut looks: Vec<Look> = all.map(|(n, set)| look(n, set, SHOWN[n % SHOWN.len()], n / SHOWN.len())).collect();
    for (n, set) in at_their_most(e).into_iter().enumerate() {
        looks.extend(EDGES.iter().enumerate().map(|(k, &shown)| look(n, set.clone(), shown, n + k)));
    }
    // One that takes another layer's picture has one chosen.
    if e.api.flags & wavy_sdk::WFX_SEES_LAYERS != 0 {
        let chosen: Vec<usize> = spans(e).into_iter().filter(|s| s.1 == wavy_sdk::WFX_LAYER).map(|s| s.0).collect();
        for look in &mut looks {
            chosen.iter().for_each(|&at| look.values[at] = look.values[at].max(0.0).round());
        }
    }
    looks.retain(|look| !packs::inert(e, &look.values));
    looks
}

/// `r` of the picture in the layer's units, `scale` pixels to each.
fn units(r: Rect, scale: f64) -> Rect {
    Rect::new(r.x / scale, r.y / scale, r.w / scale, r.h / scale)
}

impl Look {
    /// The layer's box in the picture.
    fn layer(&self) -> Rect {
        let Some(within) = self.within else { return LAYER };
        let [x, y, w, h] = self.shown;
        let [x, y, w, h] = [x + within, y + within, w - 2 * within, h - 2 * within].map(f64::from);
        Rect::new(x, y, w, h)
    }

    /// How far past what is shown the effect says it takes what lies beneath an
    /// Effect Layer, in the layer's units, and the part of the picture it is given.
    fn beneath(&self, e: &PackEffect) -> (f64, [i32; 4]) {
        let b = units(self.layer(), self.scale);
        let far = packs::reads_beneath_of(&Layer::default(), e, &self.values, (b.w, b.h), f64::from(self.within.unwrap_or(0)) / self.scale);
        let [x, y, w, h] = self.shown.map(i64::from);
        let round = needs::pixels_to_read(far, self.scale, WIDE as i64);
        let (left, wide) = needs::with_so_many_round((x, x + w - 1), round, needs::STEP as i64, WIDE as i64);
        let (top, high) = needs::with_so_many_round((y, y + h - 1), round, needs::STEP as i64, HIGH as i64);
        (far, [left, top, left + wide, top + high].map(|v| v as i32))
    }

    /// What the effect needs of the layer here, as the program has it.
    pub fn needs(&self, e: &PackEffect) -> Needs {
        let mut needs = Needs::default();
        let drawn = if self.first { 0.0 } else { WIDE as f64 / self.scale };
        needs.takes(packs::reads_of(&Layer::default(), e, &self.values, units(LAYER, self.scale)), (drawn, 0.0), packs::flags_of(e));
        needs
    }

    /// The effect over a `part` of the picture. Of another layer and of its own at
    /// another moment it is handed the same part, as the program does.
    fn drawn(&self, e: &PackEffect, part: [i32; 4]) -> Image {
        let layer = self.layer();
        let b = Rect::new(layer.x - f64::from(part[0]), layer.y - f64::from(part[1]), layer.w, layer.h);
        let when = When { b, scale: self.scale, seconds: self.frame / 30.0, frame: self.frame };
        let handed = |from: &Image| {
            let Image { width, height, store: Store::Bytes(bytes), .. } = cut_out(from, part) else { return None };
            Pixmap::from_vec(bytes, IntSize::from_wh(width as u32, height as u32)?)
        };
        // (One stretched over the layer lies in its box, another where it will.)
        let layer = |_: i32, placed: bool| handed(looked_at_on(true, !placed));
        let at = |frames: f64| handed(&moved(looked_at_on(false, self.first), frames)).map(|picture| Arc::new(Still::from(picture)));
        let mut image = cut_out(looked_at_on(false, self.first), part);
        run_in_place_with(&mut image, &Layer::default(), e, &self.values, when, Some(&Asks { layer: &layer, at: &at }));
        image.into_format(Format::F32Pm)
    }

    /// How far apart what is shown comes out of the whole picture and of a
    /// `part` of it: the most, of 255, and the share of its pixels that are
    /// another.
    pub fn apart(&self, e: &PackEffect, part: [i32; 4]) -> (f32, f64) {
        let whole = self.drawn(e, [0, 0, WIDE as i32, HIGH as i32]);
        apart(&whole, &self.drawn(e, part), part, self.shown)
    }
}

/// The effect at its settings at rest, at each of its choices, with each number
/// at its most and at `throws` settings more, each on a part of a layer as large as
/// the program would give it, and on all of it.
pub(crate) fn given_a_part(e: &PackEffect, throws: usize) -> Looked {
    looked_at(e, looks(e, throws), SAME, |look| {
        let needs = look.needs(e);
        (if needs.picture { f64::INFINITY } else { needs.far }, part_given(&needs, look.scale, look.shown))
    })
}

/// The same on an Effect Layer that covers what is shown, or lies a little within it,
/// of an effect that says how far it reads what lies beneath
/// (`packs::says_what_it_reads_beneath`): given that much, and all of the picture.
pub(crate) fn given_what_lies_beneath(e: &PackEffect, throws: usize) -> Looked {
    let looks = looks(e, throws).into_iter().enumerate();
    let looks = looks.map(|(n, look)| Look { first: false, within: Some(if n % 3 == 1 { 16 } else { 0 }), ..look });
    looked_at(e, looks, AS_GOOD, |look| look.beneath(e))
}

/// Every one of the looks, right where no pixel is further off than `same`: `given`,
/// how far the effect says it reads there and the part it is given for it.
fn looked_at(e: &PackEffect, looks: impl IntoIterator<Item = Look>, same: f32, given: impl Fn(&Look) -> (f64, [i32; 4])) -> Looked {
    let mut looked = Looked::default();
    for look in looks {
        looked.at += 1;
        let (far, part) = given(&look);
        looked.far = looked.far.max(far);
        if part == [0, 0, WIDE as i32, HIGH as i32] {
            looked.whole += 1;
            continue;
        }
        let (apart, share) = look.apart(e, part);
        if apart > same {
            let after = if look.first || look.within.is_some() { "" } else { ", after another effect" };
            looked.wrong.push(Cut { what: format!("{}, at a scale of {}, frame {}, of {:?}{after}", look.what, look.scale, look.frame, look.shown), apart, share });
        }
    }
    looked
}

/// What the check of an effect has to say of it on such a layer.
pub(crate) fn on_a_large_layer(e: &PackEffect) -> Found {
    let looked = given_a_part(e, 8);
    let problems = looked.worst().map(|worst| {
        format!(
            "on a layer far larger than the frame, of which only what shows is made, it draws otherwise than on all of it: {:.0} of 255 apart over {:.1} % of a part ({}). It reads further from a pixel than it says (\"reads\", Effect::reads), or it lays its picture out from the raster's corner or its size (coord, size) and not from the layer's box (wavyBox, the context's box)",
            worst.apart,
            worst.share * 100.0,
            worst.what
        )
    });
    let (says, takes) = (packs::says_what_it_reads(e), packs::takes_the_layer(e));
    let note = if says && looked.far.is_infinite() {
        "given all of it and the clear room round it, as it says it needs".into()
    } else if says {
        let whole = if takes { "all of it, as it says it needs," } else { "as much of it as shows" };
        format!("given {whole} and {:.0} px round what shows, as far as it says it reads", looked.far)
    } else if looked.far <= 0.0 {
        "given as much of it as shows: it makes each pixel by itself".into()
    } else {
        "given all of it and the clear room round it, however little shows, as it does not say how far from a pixel it reads (\"reads\", Effect::reads): right, but slower".into()
    };
    Found { problems: problems.into_iter().collect(), note: format!("a layer far larger than the frame: {note}") }
}

/// What the check has to say of an effect that takes all of its layer on an Effect
/// Layer that covers a part of the frame. (Any other reads there what it reads on a
/// layer.)
pub(crate) fn on_an_effect_layer(e: &PackEffect) -> Option<Found> {
    if packs::flags_of(e) & wavy_sdk::WFX_WHOLE_LAYER == 0 {
        return None;
    }
    let looked = if packs::goes_by_the_box(e) { Looked::default() } else { given_what_lies_beneath(e, 8) };
    let mut problems: Vec<String> = looked.worst().into_iter().map(|worst| {
        format!(
            "on an Effect Layer over a part of the frame it draws otherwise than with all of the picture beneath: {:.0} of 255 apart over {:.1} % of a part ({}). It takes pixels from further off than it says (\"readsBeneath\", Effect::reads_beneath: past what it is to make, wavyBox and wavyBox.xy round it on every side), or it lays its picture out from the raster's corner or its size (coord, size) and not from that box",
            worst.apart,
            worst.share * 100.0,
            worst.what
        )
    }).collect();
    if packs::takes_a_part_in_place(e) {
        let (most, share) = handed_where_it_lies(e);
        if most > SAME {
            problems.push(format!(
                "handed a part of a larger picture where it lies, as one is that says so (\"alongEdges\", WFX_ALONG_EDGES), it draws otherwise than handed that part by itself: {most:.0} of 255 apart over {:.1} % of it. Its rows are `stride` bytes apart, more than `width` pixels take",
                share * 100.0
            ));
        }
    }
    let note = if packs::goes_by_the_box(e) && packs::draws_along_the_edges(e) {
        "given that part as its layer, whatever else that wears: what it draws lies along the edges of that, as it says".into()
    } else if packs::goes_by_the_box(e) {
        let gone = for_the_edges_alone(e);
        let edges = if gone > 0.5 {
            format!(". Of what it changes of a plain picture {:.0} % is there for the edges of what it is given, and gone beside an effect that draws or reads far round that part: one that draws along its layer's edges, within them, says so (\"alongEdges\", WFX_ALONG_EDGES)", gone * 100.0)
        } else {
            String::new()
        };
        format!("given that part as its layer, and as much round it as the effects there draw, or read of what it makes. One that moves pixels about has none there of what lies further out, unless it says how far off it takes them (\"readsBeneath\", Effect::reads_beneath){edges}")
    } else if looked.far.is_infinite() {
        "given all of the picture beneath, as it says it needs".into()
    } else {
        format!("given that part and {:.0} px of the picture round it, as far as it says it takes pixels from there", looked.far)
    };
    Some(Found { problems, note: format!("an Effect Layer over a part of the frame: {note}") })
}

/// What the check has to say of an effect that tells how much of each pixel it covers by
/// itself (`Effect::covers`), as it is asked for a shadow: whether that is the alpha it
/// leaves there, whatever the picture it is given. None of one that does not tell.
pub(crate) fn told_by_itself(e: &PackEffect) -> Option<Found> {
    e.api.covers?;
    let sets = settings_of(e, &mut Dice(20_261_224), 8).into_iter().chain(at_their_most(e)).filter(|(_, values)| !packs::inert(e, values));
    let (mut told, mut worst) = (0, (0f32, 0.0, String::new()));
    for (n, (what, values)) in sets.enumerate() {
        let (scale, frame) = (SCALES[n % SCALES.len()], MOMENTS[n % MOMENTS.len()]);
        let when = When { b: LAYER, scale, seconds: frame / 30.0, frame };
        let l = Layer::default();
        let covering = packs::Covering::new(&l, e, &values, when, (WIDE as i32, HIGH as i32));
        let Some(covered) = covering.and_then(|one| packs::covered(&[one], WIDE, HIGH)) else { continue };
        told += 1;
        let mut image = looked_at_on(false, false).clone();
        run_in_place_with(&mut image, &l, e, &values, when, None);
        let made = image.into_format(Format::F32Pm);
        let alpha = made.floats().iter().skip(3).step_by(4).map(|a| if a.is_nan() { 0.0 } else { a.clamp(0.0, 1.0) * 255.0 });
        let (mut most, mut other) = (0f32, 0usize);
        for (a, b) in alpha.zip(&covered) {
            let d = (a - f32::from(*b)).abs();
            (most, other) = (most.max(d), other + usize::from(d > SAME));
        }
        if most > worst.0 {
            worst = (most, other as f64 / covered.len() as f64, format!("{what}, at a scale of {scale}, frame {frame}"));
        }
    }
    let problem = (worst.0 > SAME).then(|| {
        format!(
            "in 3D its shadow has another shape than it: `covers` tells of {:.0} of 255 more or less than the alpha its process() leaves over {:.1} % of the picture ({}). It is asked for a few rows at a time, where `raster_place` says; and `prepare` gives null at settings at which it goes by the picture it is given",
            worst.0,
            worst.1 * 100.0,
            worst.2
        )
    });
    let note = if told == 0 { "in 3D its shadow is drawn from its picture: at no setting looked at does it tell what it covers" } else { "in 3D its shadow is drawn from what it covers alone, without its picture" };
    Some(Found { problems: problem.into_iter().collect(), note: note.into() })
}

/// What the check has to say of an effect that tells where all that it leaves lies
/// (`Effect::lies`): whether every pixel beyond is clear, and whether it draws in that
/// box, which is all it is given then, what it draws there of the whole; one that draws
/// by itself whatever is drawn in it. None of one that does not tell.
pub(crate) fn told_where(e: &PackEffect) -> Option<Found> {
    e.api.lies?;
    let sets = settings_of(e, &mut Dice(20_261_225), 12).into_iter().chain(at_their_most(e)).filter(|(_, values)| !packs::inert(e, values));
    let l = Layer::default();
    let (mut told, mut parts) = (0, 0.0);
    let (mut past, mut apart) = ((0f32, String::new()), (0f32, String::new()));
    for (n, (what, values)) in sets.enumerate() {
        let (scale, frame) = (SCALES[n % SCALES.len()], MOMENTS[n % MOMENTS.len()]);
        let when = When { b: LAYER, scale, seconds: frame / 30.0, frame };
        let Some((b, by_itself)) = packs::lies_of(&l, e, &values, when, (WIDE as u32, HIGH as u32)) else { continue };
        told += 1;
        let whole = |v: f64, most: usize| v.clamp(0.0, most as f64) as i32;
        let [x0, y0] = [whole(b[0].floor(), WIDE - 1), whole(b[1].floor(), HIGH - 1)];
        let [x1, y1] = [whole(b[2].ceil(), WIDE).max(x0 + 1), whole(b[3].ceil(), HIGH).max(y0 + 1)];
        parts += f64::from((x1 - x0) * (y1 - y0)) / (WIDE * HIGH) as f64;
        let run = |mut image: Image, when: When| {
            run_in_place_with(&mut image, &l, e, &values, when, None);
            image.into_format(Format::F32Pm)
        };
        let all = run(looked_at_on(false, false).clone(), when);
        let cut = {
            let given = cut_out(looked_at_on(false, false), [x0, y0, x1, y1]);
            let given = if by_itself { Image::new(given.width, given.height, given.format) } else { given };
            run(given, When { b: Rect::new(LAYER.x - f64::from(x0), LAYER.y - f64::from(y0), LAYER.w, LAYER.h), ..when })
        };
        let at = |of: &Image, x: i32, y: i32, c: usize| of.floats()[(y * of.width + x) as usize * 4 + c] * 255.0;
        let said = || format!("{what}, at a scale of {scale}, frame {frame}");
        for y in 0..HIGH as i32 {
            for x in 0..WIDE as i32 {
                let within = (x0..x1).contains(&x) && (y0..y1).contains(&y);
                for c in 0..4 {
                    let here = at(&all, x, y, c);
                    let (worst, d) = if within { (&mut apart, (here - at(&cut, x - x0, y - y0, c)).abs()) } else { (&mut past, here.abs()) };
                    if d > worst.0 {
                        *worst = (d, said());
                    }
                }
            }
        }
    }
    let mut problems = Vec::new();
    if past.0 > SAME {
        problems.push(format!("it leaves something past where it tells that all of it lies (`lies`), {:.0} of 255 at the most: that would be cut off ({})", past.0, past.1));
    }
    if apart.0 > SAME {
        problems.push(format!(
            "given no more of the picture than where it tells that all of it lies (`lies`), it draws something else there, up to {:.0} of 255 apart ({}): LIES_BY_ITSELF is for one that never looks at the picture it is given, LIES_AS_CUT for one that looks at no pixel of it but the one it makes",
            apart.0, apart.1
        ));
    }
    let note = if told == 0 { "its layer's picture is made as large as the layer: at no setting looked at does it tell where all that it leaves lies".into() } else { format!("its layer's picture is made no larger than where it tells that all of it lies: {:.0} % of it here, on average", parts / f64::from(told) * 100.0) };
    Some(Found { problems, note })
}

/// How far what an effect tells of what it draws (`Effect::draws`), laid flat, is from what
/// its process() leaves, at these values: of 255 on the mean over all that either covers,
/// and the share of that where they are plainly apart. None where it does not tell.
pub(crate) fn apart_from_told(e: &PackEffect, values: &[f32], (scale, frame): (f64, f64), bench: &mut Bench) -> Option<(f64, f64)> {
    let (l, when) = (Layer::default(), When { b: LAYER, scale, seconds: frame / 30.0, frame });
    let own = Rect::new(LAYER.x / scale, LAYER.y / scale, LAYER.w / scale, LAYER.h / scale);
    let sketch = packs::told_of(&l, e, values, (own, scale), (when.seconds, frame))?;
    let mut image = looked_at_on(false, false).clone();
    run_in_place_with(&mut image, &l, e, values, when, None);
    let made = image.into_format(Format::F32Pm);
    let plane = Plane { x: [scale, 0.0, 0.0], y: [0.0, scale, 0.0], at: [0.0, 0.0, 1.0] };
    let drawn = sketch::drawn(&[Moment { sketch: &sketch, plane, weight: 1.0 }], (WIDE as u32, HIGH as u32), bench);
    let told = |x: usize, y: usize, c: usize| {
        drawn.as_ref().map_or(0.0, |drawn| {
            let (wide, high) = (drawn.picture.width() as usize, drawn.picture.height() as usize);
            let (x, y) = (x.wrapping_sub(drawn.at.0 as usize), y.wrapping_sub(drawn.at.1 as usize));
            if x < wide && y < high { f64::from(drawn.picture.data()[(y * wide + x) * 4 + c]) } else { 0.0 }
        })
    };
    let (mut sum, mut plainly, mut covered) = (0.0, 0.0, 0.0);
    for y in 0..HIGH {
        for x in 0..WIDE {
            let own = &made.floats()[(y * WIDE + x) * 4..][..4];
            let apart = own.iter().enumerate().map(|(c, own)| (f64::from(*own) * 255.0 - told(x, y, c)).abs()).fold(0.0, f64::max);
            if apart > 0.6 || told(x, y, 3) > 0.0 {
                (sum, covered) = (sum + apart, covered + 1.0);
                plainly += f64::from(u8::from(apart > 32.0));
            }
        }
    }
    Some((sum / f64::max(covered, 1.0), plainly / f64::max(covered, 1.0)))
}

/// What the check has to say of an effect that tells what it draws (`Effect::draws`):
/// whether that is what its process() leaves. None of one that does not tell.
pub(crate) fn told_drawn(e: &PackEffect) -> Option<Found> {
    e.api.draws?;
    let sets = settings_of(e, &mut Dice(20_261_226), 12).into_iter().chain(at_their_most(e)).filter(|(_, values)| !packs::inert(e, values));
    let mut bench = Bench::default();
    let (mut told, mut worst) = (0, (0.0, 0.0, String::new()));
    for (n, (what, values)) in sets.enumerate() {
        let when = (SCALES[n % SCALES.len()], MOMENTS[n % MOMENTS.len()]);
        let Some((mean, plainly)) = apart_from_told(e, &values, when, &mut bench) else { continue };
        told += 1;
        if mean > worst.0 {
            worst = (mean, plainly, format!("{what}, at a scale of {}, frame {}", when.0, when.1));
        }
    }
    let problem = (worst.0 > AS_TOLD).then(|| {
        format!(
            "what it tells that it draws (`draws`) is not what its process() leaves: {:.0} of 255 apart on the mean over all of it, and plainly over {:.1} % of that ({}). In depth and in motion it is drawn from what it tells",
            worst.0,
            worst.1 * 100.0,
            worst.2
        )
    });
    let note = if told == 0 {
        "in depth and in motion it is drawn from its picture: at no setting looked at does it tell what it draws".into()
    } else {
        format!("in depth and in motion it is drawn from what it tells: {:.1} of 255 from its picture on the mean, at the most", worst.0)
    };
    Some(Found { problems: problem.into_iter().collect(), note })
}

/// What came of running an effect for a few squares of its picture at a time.
#[derive(Default)]
pub(crate) struct InParts {
    /// At how many settings it was, and at how many of those from all there is.
    pub at: usize,
    pub whole: usize,
    /// The furthest one of those squares was from the same of the whole, of 255, and at what.
    pub worst: (f32, String),
}

/// What shows of a plane in perspective, by turns of a corner of it, and a few squares
/// elsewhere.
pub(crate) fn shows(n: usize, dice: &mut Dice) -> Wanted {
    let mut wanted = Wanted::none((WIDE as i32, HIGH as i32));
    let [x, y, w, h] = SHOWN[n % SHOWN.len()].map(f64::from);
    let lean = dice.roll() * 90.0 - 45.0;
    wanted.mark_shape(&[(x + lean, y), (x + w + lean, y), (x + w - lean, y + h), (x - lean, y + h)], 3.0);
    for _ in 0..n % 3 {
        let (x, y) = (dice.roll() * WIDE as f64, dice.roll() * HIGH as f64);
        wanted.mark([x, y, x + dice.roll() * 60.0, y + dice.roll() * 60.0]);
    }
    wanted
}

/// An effect run for a few squares of its picture (`packs::made_from`), as it is where no
/// more of a layer shows: handed no number where it says those are not made from, held
/// against the same squares of all of it. At rest, at each of its choices, with each number
/// at its most and at `throws` settings more. None of one that is always run whole.
pub(crate) fn run_in_parts(e: &PackEffect, throws: usize) -> Option<InParts> {
    let sets = settings_of(e, &mut Dice(20_261_227), throws).into_iter().chain(at_their_most(e)).filter(|(_, values)| !packs::inert(e, values));
    let l = Layer::default();
    let mut dice = Dice(20_261_228);
    let mut looked = InParts::default();
    for (n, (what, values)) in sets.enumerate() {
        let (scale, frame) = (SCALES[n % SCALES.len()], MOMENTS[n % MOMENTS.len()]);
        let when = When { b: LAYER, scale, seconds: frame / 30.0, frame };
        let (size, wanted) = ((WIDE as i32, HIGH as i32), shows(n, &mut dice));
        let Some(mut given) = packs::made_from(&l, e, &values, when, size, &wanted) else { continue };
        given.join(&wanted);
        looked.at += 1;
        looked.whole += usize::from(given.share() >= 1.0);
        // (In bytes as the layer is drawn, or in floats as another effect leaves it.)
        let from = looked_at_on(false, n / 2 % 2 == 0).clone();
        let mut whole = if n % 2 == 0 { from } else { from.into_format(Format::F32Pm) };
        let mut part = whole.clone();
        for (at, on) in (0..WIDE * HIGH).map(|at| (at, given.on(at % WIDE, at / WIDE))) {
            match &mut part.store {
                Store::Bytes(b) if !on => b[at * 4..][..4].copy_from_slice(&[251, 3, 199, 254]),
                Store::Floats(f) if !on => f[at * 4..][..4].fill(f32::NAN),
                _ => {}
            }
        }
        run_in_place_with(&mut whole, &l, e, &values, when, None);
        packs::run_in_part(&mut part, &l, e, &values, when, &given, &wanted);
        let (whole, part) = (whole.into_format(Format::F32Pm), part.part_into_format(Format::F32Pm, wanted.squares()));
        let mut worst = 0f32;
        for at in (0..WIDE * HIGH).filter(|at| wanted.on(at % WIDE, at / WIDE)) {
            for (a, b) in whole.floats()[at * 4..][..4].iter().zip(&part.floats()[at * 4..][..4]) {
                if a.to_bits() != b.to_bits() && !(a.is_nan() && b.is_nan()) {
                    // (No number is as far off as can be; the same to 8 bits is next to nothing.)
                    let apart = (a - b).abs() * 255.0;
                    worst = worst.max(if apart.is_nan() { 255.0 } else { apart.max(f32::MIN_POSITIVE) });
                }
            }
        }
        if worst > looked.worst.0 {
            looked.worst = (worst, format!("{what}, at a scale of {scale}, frame {frame}, of {:.0} % of it", wanted.share() * 100.0));
        }
    }
    (looked.at > 0).then_some(looked)
}

/// An effect's shader drawn by the graphics card for the box of a few squares of its
/// picture, handed no more of that than the box of those they are made from
/// (`packs::made_from_there`), against the same squares of the whole: at the settings of
/// `run_in_parts`. (Of one with several
/// rounds the pictures in between are as they are for it, in halves of a float where it says
/// so.) None of one without a shader.
pub(crate) fn drawn_in_parts(card: &wavy_gpu::Card, e: &PackEffect, throws: usize) -> Option<InParts> {
    use wavy_gpu::{Picture, Step, Uniforms, Within, Work};
    if e.shader.is_empty() {
        return None;
    }
    let shader = wavy_gpu::Shader::new(crate::wfxs::card_source(&e.shader));
    if card.problem(&shader).is_some() {
        return None;
    }
    let sets = settings_of(e, &mut Dice(20_261_227), throws).into_iter().chain(at_their_most(e)).filter(|(_, values)| values.len() <= 256 && !packs::inert(e, values));
    let (l, size) = (Layer::default(), (WIDE as i32, HIGH as i32));
    let (mut dice, mut looked) = (Dice(20_261_228), InParts::default());
    for (n, (what, values)) in sets.enumerate() {
        let (scale, frame) = (SCALES[n % SCALES.len()], MOMENTS[n % MOMENTS.len()]);
        let when = When { b: LAYER, scale, seconds: frame / 30.0, frame };
        let wanted = shows(n, &mut dice);
        let mut given = packs::made_from_there(&l, e, &values, when, size, &wanted).unwrap_or_else(|| wanted.whole());
        let mut context = packs::context_for(32, when.b, when.scale, when.seconds, when.frame, None);
        (context.raster_width, context.raster_height) = size;
        let rounds = packs::shader_rounds(e, &values, &context);
        if rounds < 1 {
            continue;
        }
        given.join(&wanted);
        let within = Within { given: given.bounds(size), made: wanted.bounds(size), given_rows: given.rows(size), made_rows: wanted.rows(size) };
        looked.at += 1;
        looked.whole += usize::from(within.given.size == size);
        let b = when.b;
        let uniforms = Uniforms { values, depth: 32, seconds: when.seconds as f32, frame: when.frame as f32, scale: when.scale as f32, box_: [b.x, b.y, b.w, b.h].map(|v| v as f32) };
        let step = |seen| Step { work: Work::Shader { shader: shader.clone(), uniforms: uniforms.clone(), rounds, part: None }, through: 1.0, expected: None, halves: e.api.flags & wavy_sdk::WFX_HALVES != 0, exact: false, seen };
        // (Another picture every time, so that what an earlier one came to is not found.)
        let mut from = looked_at_on(false, n / 2 % 2 == 0).clone();
        if let Store::Bytes(b) = &mut from.store {
            b[..4].copy_from_slice(&[n as u8, (n >> 8) as u8, 0, 255]);
        }
        let drawn = |image: Image, step: Step| {
            let Store::Bytes(bytes) = image.store else { unreachable!("made of bytes") };
            match card.chain(Picture::Bytes(bytes), size.0, size.1, &[step], false) {
                Ok((Picture::Floats(made), _)) => Some(made),
                _ => None,
            }
        };
        let part = drawn(from.part(within.given), step(Some(within.clone())))?;
        let whole = drawn(from, step(None))?;
        let (at, of) = (within.made.at, within.made.size);
        let row = of.0 as usize * 4;
        let mut worst = 0f32;
        for (y, part) in part.chunks_exact(row).enumerate() {
            let whole = &whole[((at.1 as usize + y) * WIDE + at.0 as usize) * 4..][..row];
            let looked = |k: usize| wanted.on(at.0 as usize + k / 4, at.1 as usize + y);
            for (k, (a, b)) in whole.iter().zip(part).enumerate() {
                if a.to_bits() != b.to_bits() && !(a.is_nan() && b.is_nan()) && looked(k) {
                    let apart = (a - b).abs() * 255.0;
                    worst = worst.max(if apart.is_nan() { 255.0 } else { apart.max(f32::MIN_POSITIVE) });
                }
            }
        }
        if worst > looked.worst.0 {
            looked.worst = (worst, format!("{what}, at a scale of {scale}, frame {frame}, of {:.0} % of it", wanted.share() * 100.0));
        }
    }
    (looked.at > 0).then_some(looked)
}

/// What the check has to say of a pack's effect that says it makes no more of its picture
/// than is wanted (WFX_IN_PARTS): whether that comes out as it does of the whole. None of
/// one that does not say so.
pub(crate) fn made_in_parts(e: &PackEffect) -> Option<Found> {
    if e.api.process.is_none() || e.api.flags & wavy_sdk::WFX_IN_PARTS == 0 {
        return None;
    }
    let looked = run_in_parts(e, 8).unwrap_or_default();
    let (apart, what) = &looked.worst;
    let problem = (*apart > SAME).then(|| {
        format!(
            "asked for a part of its picture alone (`Context::wanted`) it makes something else there than it does of the whole, up to {apart:.0} of 255 apart ({what}): it reads what it is not given (`Context::given`), which `reads` or `reads_where` tells of, or passes over what is wanted"
        )
    });
    let note = match looked.at {
        0 => "where little of its layer shows it is run over all of it: it looks at other layers or moments, or tells nothing of what it reads".into(),
        at => format!("where little of its layer shows it makes no more than that, at {} of {at} settings from a part of the picture", at - looked.whole),
    };
    Some(Found { problems: problem.into_iter().collect(), note })
}

/// The same of an effect whose shader the graphics card draws, where there is one: what it
/// makes of a part of its picture there.
pub(crate) fn drawn_in_part(e: &PackEffect) -> Option<Found> {
    let looked = drawn_in_parts(wavy_gpu::card()?, e, 8)?;
    let (apart, what) = &looked.worst;
    let problem = (*apart > SAME).then(|| {
        format!(
            "on the graphics card its shader makes something else of a part of its picture than of the whole, up to {apart:.0} of 255 apart ({what}): it reads further off than `reads` or `reads_where` tells, or one of its rounds something at a place of its own (`rounds_in_parts`)"
        )
    });
    let note = format!("on the graphics card it is drawn no further than its layer shows, at {} of {} settings from a part of the picture", looked.at - looked.whole, looked.at);
    Some(Found { problems: problem.into_iter().collect(), note })
}

/// How far apart what an effect makes of a part of a picture where that lies in it is
/// from what it makes of that part by itself (`packs::run_over_a_part`): the most, of
/// 255, and the share of the picture, the rest of which it is to leave as it was.
fn handed_where_it_lies(e: &PackEffect) -> (f32, f64) {
    const ALL: [i32; 4] = [220, 150, 480, 310];
    const PART: wavy_gpu::Part = wavy_gpu::Part { at: (24, 18), size: (200, 120) };
    let from = cut_out(looked_at_on(false, false), ALL);
    let when = When { b: Rect::new(10.0, 8.0, 180.0, 104.0), scale: 1.0, seconds: 1.0, frame: 30.0 };
    let none = Asks { layer: &|_, _| None, at: &|_| None };
    let sets = settings_of(e, &mut Dice(20_261_224), 0).into_iter().filter(|(_, values)| !packs::inert(e, values));
    let apart = sets.map(|(_, values)| {
        let (mut there, mut alone) = (from.clone(), from.clone());
        packs::run_over_a_part(&mut there, PART, &Layer::default(), e, &values, when, Some(&none));
        let mut made = alone.part(PART);
        run_in_place_with(&mut made, &Layer::default(), e, &values, when, Some(&none));
        alone.put(&made, PART.at);
        apart(&alone.into_format(Format::F32Pm), &there.into_format(Format::F32Pm), [0; 4], [0, 0, ALL[2] - ALL[0], ALL[3] - ALL[1]])
    });
    apart.fold((0.0, 0.0), |worst, now| if now.0 > worst.0 { now } else { worst })
}

/// Of what an effect that goes by its layer's box changes of a plain picture on an
/// Effect Layer, the share that is there for the edges of that picture alone: gone as
/// soon as it is given more of it round the box, as beside an effect that draws or
/// reads round that. The most of it, at rest and at each of its choices.
pub(crate) fn for_the_edges_alone(e: &PackEffect) -> f64 {
    const BOX: (usize, usize) = (200, 120);
    const PLAIN: [f32; 4] = [0.55, 0.45, 0.35, 1.0];
    let changes = |values: &[f32], round: usize| {
        let (wide, high) = (BOX.0 + 2 * round, BOX.1 + 2 * round);
        let mut image = Image { width: wide as i32, height: high as i32, format: Format::F32, store: Store::Floats(PLAIN.repeat(wide * high)) };
        let b = Rect::new(round as f64, round as f64, BOX.0 as f64, BOX.1 as f64);
        run_in_place_with(&mut image, &Layer::default(), e, values, When { b, scale: 1.0, seconds: 1.0, frame: 30.0 }, Some(&Asks { layer: &|_, _| None, at: &|_| None }));
        let made = image.into_format(Format::F32Pm);
        let shown = (0..BOX.0 * BOX.1).map(|k| &made.floats()[((k / BOX.0 + round) * wide + k % BOX.0 + round) * 4..][..4]);
        shown.map(|p| p.iter().zip(PLAIN).map(|(made, was)| f64::from((made.clamp(0.0, 1.0) - was).abs())).fold(0.0, f64::max)).collect::<Vec<f64>>()
    };
    let sets = settings_of(e, &mut Dice(20_261_224), 0).into_iter().filter(|(_, values)| !packs::inert(e, values));
    let gone = sets.map(|(_, values)| {
        // (As the program gives it, alone, and with so much more.)
        let round = needs::pixels_to_read(packs::reach_of(e, &values, 1.0).unwrap_or(0.0), 1.0, WIDE as i64) as usize;
        let (alone, beside) = (changes(&values, round), changes(&values, round + 100));
        let all: f64 = alone.iter().sum();
        // (Next to nothing is nothing to go by.)
        if all < alone.len() as f64 / 1000.0 {
            return 0.0;
        }
        alone.iter().zip(beside).map(|(alone, beside)| (alone - beside).max(0.0)).sum::<f64>() / all
    });
    gone.fold(0.0, f64::max)
}

/// The part of the picture (left, top, right and bottom) the program would make
/// for what is `shown` of it (raster.rs), without the pixel or two to spare it
/// adds of its own.
pub(crate) fn part_given(needs: &Needs, scale: f64, shown: [i32; 4]) -> [i32; 4] {
    let [x, y, w, h] = shown.map(f64::from);
    let (shown, b, whole) = (units(Rect::new(x, y, w, h), scale), units(LAYER, scale), units(Rect::new(0.0, 0.0, WIDE as f64, HIGH as f64), scale));
    let part = needs.read(shown, b, &whole, scale, f64::INFINITY);
    let begin = |v: f64| ((v * scale / needs.step(scale) + 1e-9).floor() * needs.step(scale)) as i32;
    let end = |v: f64, most: usize| ((v * scale - 1e-9).ceil() as i32).min(most as i32);
    [begin(part.x), begin(part.y), end(part.right(), WIDE), end(part.bottom(), HIGH)]
}

/// The picture an effect is looked at on, or the `other` layer's it takes (the
/// same upside down and grainy, half of it nothing but grain): drawn all over, or
/// in the layer's box and clear round it.
pub(crate) fn looked_at_on(other: bool, boxed: bool) -> &'static Image {
    static MADE: [OnceLock<Image>; 4] = [const { OnceLock::new() }; 4];
    MADE[usize::from(other) * 2 + usize::from(boxed)].get_or_init(|| {
        let mut made = picture(WIDE, HIGH).into_format(Format::Pm8);
        if let (true, Store::Bytes(bytes)) = (other, &mut made.store) {
            let (pixels, _) = bytes.as_chunks_mut::<4>();
            pixels.reverse();
            let (mut dice, half) = (Dice(7), pixels.len() / 2);
            for (at, [colour @ .., alpha]) in pixels.iter_mut().enumerate() {
                for c in colour {
                    let plain = if at < half { f64::from(*alpha) * 0.4 } else { f64::from(*c) };
                    *c = (plain + dice.roll() * 24.0 - 12.0).clamp(0.0, f64::from(*alpha)) as u8;
                }
            }
        }
        if boxed {
            clear_round(&mut made, LAYER);
        }
        made
    })
}

/// The picture as it is so many `frames` from now: gone two pixels to the right
/// in each.
fn moved(image: &Image, frames: f64) -> Image {
    let mut moved = image.clone();
    let row = image.width as usize * 4;
    let by = (frames * 2.0).round().rem_euclid(f64::from(image.width)) as usize * 4;
    if let Store::Bytes(bytes) = &mut moved.store {
        bytes.chunks_exact_mut(row).for_each(|row| row.rotate_right(by));
    }
    moved
}

/// The picture made clear round `b`, and as clear as that leaves them the pixels
/// its edges cross.
fn clear_round(image: &mut Image, b: Rect) {
    let wide = image.width as usize;
    let Store::Bytes(bytes) = &mut image.store else { unreachable!("made of bytes") };
    let held = |at: usize, from: f64, to: f64| ((at as f64 + 1.0).min(to) - (at as f64).max(from)).clamp(0.0, 1.0);
    for (at, p) in bytes.chunks_exact_mut(4).enumerate() {
        let covered = held(at % wide, b.x, b.right()) * held(at / wide, b.y, b.bottom());
        if covered < 1.0 {
            for v in p {
                *v = (f64::from(*v) * covered).round() as u8;
            }
        }
    }
}

fn cut_out(image: &Image, [x0, y0, x1, y1]: [i32; 4]) -> Image {
    let Store::Bytes(b) = &image.store else { unreachable!("made of bytes") };
    let row = image.width as usize * 4;
    let bytes = (y0..y1).flat_map(|y| b[y as usize * row + x0 as usize * 4..][..(x1 - x0) as usize * 4].iter().copied()).collect();
    Image { width: x1 - x0, height: y1 - y0, format: image.format, store: Store::Bytes(bytes) }
}

/// How far apart what is `shown` comes out in the whole and in the part: the
/// most, and the share of its pixels that are another.
fn apart(whole: &Image, part: &Image, from: [i32; 4], [x, y, w, h]: [i32; 4]) -> (f32, f64) {
    let (mut most, mut other) = (0f32, 0usize);
    let seen = |v: f32| if v.is_nan() { 0.0 } else { v.clamp(0.0, 1.0) };
    for down in y..y + h {
        for across in x..x + w {
            let a = &whole.floats()[(down * whole.width + across) as usize * 4..][..4];
            let b = &part.floats()[((down - from[1]) * part.width + across - from[0]) as usize * 4..][..4];
            let d = a.iter().zip(b).map(|(a, b)| (seen(*a) - seen(*b)).abs() * 255.0).fold(0f32, f32::max);
            most = most.max(d);
            other += usize::from(d > SAME);
        }
    }
    (most, other as f64 / f64::from(w * h))
}
