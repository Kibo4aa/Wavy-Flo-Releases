//! A frame put together on the graphics card (`wavy_gpu`'s stage). A pass of
//! layers does not draw its canvas then: what each layer lays is noted as in a
//! moment of the shutter (places.rs) -- its kept picture and where it goes, a
//! shape's outline, the part of the canvas anything else drew in -- and
//! gathered as acts: these laid over one another, the mean of those moments, a
//! layer blended with what lies beneath. The card does all of them in one go,
//! the pictures it has seen before still there.
//!
//! So whatever draws a layer, an effect of anybody's among them, gives its
//! picture once, and moving it, fading it, blurring its movement, blending it
//! costs the processor nothing. What must see the frame as it is so far -- an
//! Effect Layer, a group's effects -- has the acts done first, and what they
//! make stays on the card (`hold`) for its effects to be run over there: only
//! the finished frame comes back.
//!
//! Without a card, or where it fails, the same acts are done here.

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use tiny_skia::{BlendMode, Pixmap};
use wavy_gpu::{Blend, Read, Spent, Still};

use crate::blend::{self, Mode, Own};
use crate::lay;
use crate::once;
use crate::places::{self, Place, Thing};
use crate::raster::{Reading, Way};

/// One step of putting a frame together: the mean of `samples` moments (those
/// not given laid nothing), each its places over one another, laid in `mode`.
/// Had again, it is the same one: what it lays is shared (records.rs).
#[derive(Clone)]
pub(crate) struct Act {
    pub(crate) moments: Arc<Vec<Vec<Place>>>,
    pub(crate) samples: usize,
    pub(crate) mode: Mode,
    pub(crate) cut: Option<Arc<Cut>>,
}

/// The track matte an act's moments are cut by first: as much of them is kept
/// as it is there, or `inverted`, as much as it is not. The mean of `samples` of
/// its moments cuts every one of the act's; with none, each cuts its own.
pub(crate) struct Cut {
    pub(crate) by: Vec<Vec<Place>>,
    pub(crate) samples: usize,
    pub(crate) inverted: bool,
}

impl Act {
    pub(crate) fn new(moments: Vec<Vec<Place>>, samples: usize, mode: Mode) -> Act {
        Act { moments: Arc::new(moments), samples, mode, cut: None }
    }

    /// One thing laid once.
    pub(crate) fn one(place: Place, mode: Mode) -> Act {
        Act::new(vec![vec![place]], 1, mode)
    }

    /// The picture on the card that it lays as it is on a canvas `size` large, all
    /// of it: done first, that is what there is then.
    fn whole(&self, size: (u32, u32)) -> Option<&Arc<Still>> {
        let [moment] = self.moments.as_slice() else { return None };
        let [Place { thing: Thing::Picture { picture, way: Way::Put(0, 0), .. }, dress: None, fade: 255 }] = moment.as_slice() else { return None };
        (self.samples <= 1 && self.cut.is_none() && self.mode == blend::NORMAL && !picture.is_here() && (picture.width(), picture.height()) == size).then_some(picture)
    }
}

/// Whether what several moments of a mode make of what is there is what their
/// mean makes of it: one picture will do for all of them.
pub(crate) fn of_the_mean(mode: Mode) -> bool {
    mode != Mode::Qt(BlendMode::DestinationIn) && blend_of(mode).of_the_mean()
}

static OFF: AtomicBool = AtomicBool::new(false);

/// How often in a row the card could not do it, and why the last time.
static FAILED: AtomicU32 = AtomicU32::new(0);
static WHY: Mutex<Option<String>> = Mutex::new(None);
/// So often, and it is not asked any more.
const PATIENCE: u32 = 3;

/// Why the card puts no frames together though it is to: what it said when it
/// last failed.
pub fn failure() -> Option<String> {
    WHY.lock().unwrap_or_else(PoisonError::into_inner).clone()
}

/// How many frames (or parts of one: a group) the card has put together.
static FRAMES: AtomicU64 = AtomicU64::new(0);
/// What all of them took.
static SPENT: Mutex<Option<Spent>> = Mutex::new(None);

pub fn frames() -> u64 {
    FRAMES.load(Ordering::Relaxed)
}

/// What the frames put together on the card took so far, a line for a report.
pub fn spent() -> String {
    let line = |what: &str, all: Spent, many: usize| {
        let each = |v: f64| v / many.max(1) as f64;
        format!(
            "{many} {what}, each in the mean: {:.1} ms waiting for the card, {:.1} sending, {:.1} asking, {:.1} until it was back; {:.1} pictures sent ({:.2} MB), {:.0} things laid",
            each(all.waited),
            each(all.sending),
            each(all.asking),
            each(all.coming),
            each(all.pictures as f64),
            each(all.sent as f64) / 1e6,
            each(all.things as f64)
        )
    };
    let whole = line("frames put together on the card", SPENT.lock().unwrap_or_else(PoisonError::into_inner).unwrap_or_default(), frames() as usize);
    let (held, many) = card().map(wavy_gpu::Card::held_spent).unwrap_or_default();
    if many == 0 {
        return whole;
    }
    format!("{whole}\n  {}", line("parts of them that stayed there", held, many))
}

#[cfg(test)]
pub(crate) fn start_anew() {
    FRAMES.store(0, Ordering::Relaxed);
    *SPENT.lock().unwrap_or_else(PoisonError::into_inner) = None;
}

fn add_spent(one: Spent) {
    SPENT.lock().unwrap_or_else(PoisonError::into_inner).get_or_insert_with(Spent::default).add(&one);
}

/// Frames put together here though the card helps with effects: to hold the
/// two against one another.
pub fn set_off(off: bool) {
    OFF.store(off, Ordering::Relaxed);
}

thread_local! {
    /// Frames put together on the card on this thread, whatever is set (proof.rs).
    pub(crate) static THERE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// The card, where it is to put frames together.
fn card() -> Option<&'static wavy_gpu::Card> {
    if THERE.with(std::cell::Cell::get) {
        return wavy_gpu::card();
    }
    if OFF.load(Ordering::Relaxed) || FAILED.load(Ordering::Relaxed) >= PATIENCE {
        return None;
    }
    crate::card::usable()
}

/// Whether frames are put together on the card now.
pub fn on() -> bool {
    card().is_some()
}

/// Pixels laid in all for which the card is not asked where a part of a frame
/// is waited for here: they are laid in less time than asking takes, whether
/// anybody else stands in line for it or not. (By what is to be laid alone, so
/// that from one frame to the next it is always done the same way.)
const LITTLE: u64 = 96 << 10;

/// Whether the acts lay so little, of what is at hand here.
pub(crate) fn little(acts: &[Act], size: (u32, u32)) -> bool {
    let mut laid = 0;
    acts.iter().all(|act| {
        act.mode == blend::NORMAL
            && act.cut.is_none()
            && act.moments.iter().flatten().all(|place| {
                // (Lighting it takes longer than laying it.)
                if place.dress.as_ref().is_some_and(|d| d.light.is_some()) {
                    return false;
                }
                let b = match &place.thing {
                    Thing::Picture { picture, .. } if !picture.is_here() => return false,
                    Thing::Picture { picture, way, quality } => match way.lies(size, (picture.width(), picture.height()), *quality) {
                        Some(lies) => lies.covers.map(|v| v as u32),
                        None => return true,
                    },
                    Thing::Shape(_, b) | Thing::Laid(_, b) => *b,
                };
                laid += u64::from(b[2].saturating_sub(b[0])) * u64::from(b[3].saturating_sub(b[1]));
                laid <= LITTLE
            })
    })
}

/// The acts done in turn on a canvas that is clear. The box they may have
/// drawn in. (`part`: of a frame, for something here that waits for it: done
/// here where it is little.)
pub(crate) fn perform(canvas: &mut Pixmap, acts: Vec<Act>, part: bool) -> Option<[u32; 4]> {
    if acts.is_empty() {
        return None;
    }
    let size = (canvas.width(), canvas.height());
    if let Some(card) = card().filter(|_| !part || !little(&acts, size)) {
        // (None: nothing within the frame to be laid.)
        let (asked, reach) = asked_of(&acts, size)?;
        let out = std::mem::replace(canvas, Pixmap::new(1, 1).expect("a pixel"));
        match card.stage(asked, out) {
            Ok((made, spent)) => {
                *canvas = made;
                crate::card::stood_in_line(spent.waited);
                add_spent(spent);
                FRAMES.fetch_add(1, Ordering::Relaxed);
                FAILED.store(0, Ordering::Relaxed);
                return Some(reach);
            }
            Err(why) => {
                // (Neither is the card's fault.)
                if why != wavy_gpu::TOO_MUCH && why != wavy_gpu::UNSEEN {
                    FAILED.fetch_add(1, Ordering::Relaxed);
                }
                *WHY.lock().unwrap_or_else(PoisonError::into_inner) = Some(why);
                *canvas = Pixmap::new(size.0, size.1).expect("the frame's size");
            }
        }
    }
    here(canvas, acts)
}

/// The acts as the card is asked for them, and the box they may draw in; None
/// where nothing of them is within the frame.
fn asked_of(acts: &[Act], size: (u32, u32)) -> Option<(Vec<wavy_gpu::Act>, [u32; 4])> {
    let asked = acts.iter().map(|act| {
        let moments = |of: &[Vec<Place>]| of.iter().map(|m| moment_of(m, size)).collect();
        let cut = act.cut.as_ref().map(|c| wavy_gpu::Cut { by: moments(&c.by), samples: c.samples as u32, inverted: c.inverted });
        wavy_gpu::Act { samples: act.samples.max(1) as u32, moments: moments(&act.moments), blend: blend_of(act.mode), cut }
    });
    let asked: Vec<wavy_gpu::Act> = asked.collect();
    let mut reach: Option<[u32; 4]> = None;
    for thing in asked.iter().flat_map(|a| a.moments.iter().flatten()) {
        reach = Some(lay::union(reach, thing.covers));
    }
    Some((asked, reach?))
}

/// The acts done in turn on a clear canvas `size` large that stays on the card:
/// had at once, the card at work on it. None where it is not to be, or nothing
/// is drawn by them: they are left as they were then.
pub(crate) fn hold(acts: &mut Vec<Act>, size: (u32, u32)) -> Option<Arc<Still>> {
    let card = card()?;
    if let [act] = acts.as_slice() {
        if let Some(there) = act.whole(size).cloned() {
            acts.clear();
            return Some(there);
        }
    }
    let (asked, _) = asked_of(acts, size)?;
    let made = card.stage_staying(asked, size.0, size.1)?;
    acts.clear();
    Some(made)
}

/// The same without the card; on a canvas that need not be clear.
pub(crate) fn here(canvas: &mut Pixmap, acts: Vec<Act>) -> Option<[u32; 4]> {
    let mut reach = None;
    for Act { moments, samples, mode, cut } in acts {
        let moments = match cut {
            Some(cut) => Arc::new(cut_here(&moments, &cut, (canvas.width(), canvas.height()))),
            None => moments,
        };
        let changed = if once::leaves(mode) { places::lay_mean(&moments, canvas, samples, mode) } else { revealed(canvas, &moments, samples) };
        if let Some(b) = changed {
            reach = Some(lay::union(reach, b));
        }
    }
    reach
}

/// Moments cut by their matte, each one picture then.
fn cut_here(moments: &[Vec<Place>], Cut { by, samples, inverted }: &Cut, (width, height): (u32, u32)) -> Vec<Vec<Place>> {
    let drawn = |moments: &[Vec<Place>], samples: usize| {
        let mut picture = Pixmap::new(width, height).expect("the frame's size");
        let within = places::lay_mean(moments, &mut picture, samples, blend::NORMAL);
        (picture, within)
    };
    let mean = (*samples > 0).then(|| drawn(by, *samples).0);
    let cut = |(k, moment): (usize, &Vec<Place>)| {
        let own = if mean.is_some() { None } else { Some(drawn(by.get(k..k + 1).unwrap_or_default(), 1).0) };
        let (mut picture, within) = drawn(std::slice::from_ref(moment), 1);
        crate::cut_by_matte(&mut picture, mean.as_ref().or(own.as_ref()).expect("one of the two"), *inverted);
        within.and_then(|b| Some(Place::part(lay::cut_box(&mut picture, b)?, (b[0], b[1])))).into_iter().collect()
    };
    moments.iter().enumerate().map(cut).collect()
}

/// What the canvas holds kept as much as the moments cover it on the mean.
fn revealed(canvas: &mut Pixmap, moments: &[Vec<Place>], samples: usize) -> Option<[u32; 4]> {
    let mut picture = Pixmap::new(canvas.width(), canvas.height())?;
    let within = places::lay_mean(moments, &mut picture, samples, blend::NORMAL);
    blend::lay_within(canvas, &mut picture, Some(within.unwrap_or([0; 4])), 1.0, Mode::Qt(BlendMode::DestinationIn), None)
}

fn moment_of(places: &[Place], size: (u32, u32)) -> Vec<wavy_gpu::Thing> {
    let alone = places.len() == 1;
    places.iter().filter_map(|p| thing_of(p, size, alone)).collect()
}

/// A place as the card lays it; none where nothing of it shows. `alone`: all its
/// moment lays, its own opacity is the moment's.
fn thing_of(place: &Place, size: (u32, u32), alone: bool) -> Option<wavy_gpu::Thing> {
    let (what, covers) = match &place.thing {
        Thing::Picture { picture, way, quality } => {
            let lies = way.lies(size, (picture.width(), picture.height()), *quality)?;
            let covers = lies.covers.map(|v| v as u32);
            let (x, y) = (f64::from(covers[0]), f64::from(covers[1]));
            // A pixel of the frame, counted from there, to the picture's.
            let mut back = [0.0f32; 9];
            for (to, r) in back.chunks_exact_mut(3).zip(&lies.back) {
                to.copy_from_slice(&[r[0], r[1], r[0] * x + r[1] * y + r[2]].map(|v| v as f32));
            }
            let read = match lies.read {
                Reading::Nearest => Read::Nearest,
                Reading::Held => Read::Held,
                Reading::Faded => Read::Faded,
            };
            (wavy_gpu::What::Picture { picture: picture.clone(), back, read }, covers)
        }
        Thing::Shape(shape, b) => {
            let covers = [b[0].min(size.0), b[1].min(size.1), b[2].min(size.0), b[3].min(size.1)];
            (shape.on_the_card(covers)?, covers)
        }
        Thing::Laid(laid, covers) => (laid.on_the_card(*covers), *covers),
    };
    let opacity = place.dress.as_ref().map_or(255, |d| d.opacity) * if alone { place.fade.min(255) } else { 255 };
    if covers[2] <= covers[0] || covers[3] <= covers[1] || opacity == 0 {
        return None;
    }
    let corner = (f64::from(covers[0]), f64::from(covers[1]));
    let fog = place.dress.as_ref().and_then(|d| d.fog.as_ref()).map(|f| f.from(corner));
    let lit = place.dress.as_ref().and_then(|d| d.light.as_ref()).map(|l| Arc::new(l.from(corner)));
    Some(wavy_gpu::Thing { what, covers, opacity: opacity as f32 / 65025.0, lit, fog })
}

fn blend_of(mode: Mode) -> Blend {
    use BlendMode as Q;
    match mode {
        Mode::Qt(Q::Plus) => Blend::Plus,
        Mode::Qt(Q::Multiply) => Blend::Multiply,
        Mode::Qt(Q::Screen) => Blend::Screen,
        Mode::Qt(Q::Overlay) => Blend::Overlay,
        Mode::Qt(Q::Darken) => Blend::Darken,
        Mode::Qt(Q::Lighten) => Blend::Lighten,
        Mode::Qt(Q::ColorDodge) => Blend::ColorDodge,
        Mode::Qt(Q::ColorBurn) => Blend::ColorBurn,
        Mode::Qt(Q::HardLight) => Blend::HardLight,
        Mode::Qt(Q::SoftLight) => Blend::SoftLight,
        Mode::Qt(Q::Difference) => Blend::Difference,
        Mode::Qt(Q::Exclusion) => Blend::Exclusion,
        Mode::Qt(Q::SourceAtop) => Blend::Atop,
        Mode::Qt(Q::DestinationIn) => Blend::KeepIn,
        Mode::Qt(Q::DestinationOut) => Blend::CutOut,
        Mode::Qt(_) => Blend::Over,
        Mode::Own(own) => match own {
            Own::LinearBurn => Blend::LinearBurn,
            Own::DarkerColor => Blend::DarkerColor,
            Own::LighterColor => Blend::LighterColor,
            Own::LinearLight => Blend::LinearLight,
            Own::VividLight => Blend::VividLight,
            Own::PinLight => Blend::PinLight,
            Own::HardMix => Blend::HardMix,
            Own::Subtract => Blend::Subtract,
            Own::Divide => Blend::Divide,
            Own::Hue => Blend::Hue,
            Own::Saturation => Blend::Saturation,
            Own::Color => Blend::Color,
            Own::Luminosity => Blend::Luminosity,
        },
    }
}
