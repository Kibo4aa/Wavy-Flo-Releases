//! Whether a card draws what the processor draws, tried before anything is left to it.
//!
//! Nobody has tried the chip of every phone and tablet, nor the driver each of them came
//! with (`wavy_gpu::Card::is_unknown`), and one that draws something else than it is told
//! would do so in every film. So on such a device the program sees for itself, out of
//! everybody's way, the processor drawing meanwhile:
//!  * a few small frames, with all in them that the card does for a frame, are drawn both
//!    ways, and only where they are the same is anything left to it (`passed`);
//!  * the same with drawings told as outlines, which have programs of their own
//!    (`outlines`): where these are not right the rest still goes to it;
//!  * and each effect the first time it is used, with the numbers it is used with
//!    (`of_an_effect`): a chip may well be right about all of them but one. What it draws
//!    otherwise is the processor's from then on, as what it refuses is;
//!  * larger frames are timed both ways, side by side as when a film plays (`how_long`): a
//!    small chip may be right about all of it and take longer than the processor beside it.
//!    Then it draws nothing by itself, but a film's frames beside the processor (hands.rs);
//!    and nothing at all where it takes much longer.
//!
//! What is the same, is so to the eye: no two of them round alike (`Apart::is_seen`).
//!
//! What came of it is written down (`Notes`), so that all of this is once and not at every
//! start. And what is about to be tried is, before it is: a driver may do worse than draw
//! wrong, and take the whole program down with it, and would at every start again. What was
//! begun and not done with when the program ended is left alone from then on.

use std::collections::BTreeMap;
use std::hash::{Hash, Hasher};
use std::io::Write;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Barrier, Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use tiny_skia::Pixmap;
use wavy_core::project::{slot, Color, Json, Layer, Scene, Wtf8};
use wavy_core::shader::Inputs;
use wavy_gpu::{Card, Shader, Uniforms};

use crate::card::{self, OnCard};
use crate::repeat::Plane;
use crate::sketch::{self, Bench, Moment, Paint, Told};
use crate::{staged, Renderer};

/// What is known of the card so far.
static KNOWN: AtomicU8 = AtomicU8::new(NOTHING);
const NOTHING: u8 = 0;
const TRYING: u8 = 1;
/// All it draws is right, and much sooner there than the processor has it: it draws all that
/// is quicker there.
const GOOD: u8 = 2;
/// Something is not, or it takes much longer: nothing is left to it.
const LEFT: u8 = 3;
/// It is right, and about as quick as the processor: a film is drawn by both of them at once
/// (hands.rs), and what is drawn by itself by the processor.
const BESIDE: u8 = 4;
/// The same, but that is the card's: it is the quicker one.
const AHEAD: u8 = 5;

/// Whether it draws outlines right too.
static OUTLINES: AtomicBool = AtomicBool::new(false);

/// What there is to say of it, once it was tried: how it did, or why it is left alone.
static SAID: Mutex<String> = Mutex::new(String::new());

/// What came of trying the card, for whoever reads a report: none where it was not, or is
/// not done with.
pub fn said() -> Option<String> {
    is_over().then(|| SAID.lock().unwrap_or_else(PoisonError::into_inner).clone())
}

/// Whether it was tried, whatever came of it.
pub(crate) fn is_over() -> bool {
    !matches!(KNOWN.load(Ordering::Acquire), NOTHING | TRYING)
}

/// Whether a film is drawn by the card and by the processor at once.
pub(crate) fn both() -> bool {
    matches!(KNOWN.load(Ordering::Acquire), BESIDE | AHEAD)
}

/// Whether what is drawn by itself is the card's.
pub(crate) fn card_is_first() -> bool {
    #[cfg(test)]
    if let Some(first) = *AS_IF.lock().unwrap_or_else(PoisonError::into_inner) {
        return first;
    }
    KNOWN.load(Ordering::Acquire) != BESIDE
}

#[cfg(test)]
static AS_IF: Mutex<Option<bool>> = Mutex::new(None);

#[cfg(test)]
pub(crate) fn as_if_card_is_first(first: Option<bool>) {
    *AS_IF.lock().unwrap_or_else(PoisonError::into_inner) = first;
}

/// For tests of what there is one of in the whole program.
#[cfg(test)]
pub(crate) static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

/// Why nothing is left to the card though there is one.
pub fn wrong() -> Option<String> {
    if KNOWN.load(Ordering::Acquire) == LEFT { said() } else { None }
}

/// Whether the card is to be used by this thread: it has drawn all it was tried with as it
/// should, and soon enough. The first time this is asked it is tried, beside everything else:
/// until then it has not.
pub(crate) fn passed(card: &'static Card) -> bool {
    match KNOWN.load(Ordering::Acquire) {
        GOOD | AHEAD => true,
        BESIDE => card::beside(),
        NOTHING if KNOWN.compare_exchange(NOTHING, TRYING, Ordering::AcqRel, Ordering::Acquire).is_ok() => {
            let anew = TAKEN_FOR.load(Ordering::Relaxed);
            if let Some(came) = came(THE_CARD).filter(|_| !anew).and_then(|text| Came::read(&text)) {
                came.known();
                return passed(card);
            }
            // (Where there is no thread to be had the processor draws.)
            let _ = std::thread::Builder::new().name("card proof".into()).stack_size(8 << 20).spawn(move || match tried(card) {
                Some(came) => {
                    over(THE_CARD, (!anew).then(|| came.write()));
                    came.known();
                    // (Of all it was tried with it needs nothing any more.)
                    wavy_gpu::slims();
                }
                // Put aside by whoever uses the program while it was tried: another time.
                None => {
                    over(THE_CARD, None);
                    KNOWN.store(NOTHING, Ordering::Release);
                }
            });
            false
        }
        _ => false,
    }
}

/// What came of trying a card.
struct Came {
    /// What is known of it from then on: LEFT, GOOD, BESIDE or AHEAD.
    stands: u8,
    outlines: bool,
    said: String,
}

/// What each of them is written down as, by its place.
const WRITTEN: [u8; 4] = [LEFT, GOOD, BESIDE, AHEAD];

impl Came {
    /// It is known from now on.
    fn known(self) {
        *SAID.lock().unwrap_or_else(PoisonError::into_inner) = self.said;
        OUTLINES.store(self.outlines, Ordering::Release);
        KNOWN.store(self.stands, Ordering::Release);
    }

    fn write(&self) -> String {
        let place = WRITTEN.iter().position(|w| *w == self.stands).unwrap_or(0);
        format!("{place} {} {}", u8::from(self.outlines), self.said)
    }

    fn read(text: &str) -> Option<Came> {
        let mut parts = text.splitn(3, ' ');
        let place: usize = parts.next()?.parse().ok()?;
        Some(Came { stands: *WRITTEN.get(place)?, outlines: parts.next()? == "1", said: parts.next()?.into() })
    }
}

/// So much sooner than the processor a card nobody knows has to have a frame, to be given
/// what is drawn by itself: one that is hardly any quicker is not worth what a driver may do.
const SOONER: f64 = 1.25;

/// So much sooner, and a film is all the card's: a lane that draws alone then costs the
/// others more than it adds (hands.rs; on a Mac whose card is four times as quick nothing was
/// won).
const FAR_SOONER: f64 = 2.5;

/// So much later, and the card is left alone: what it adds is not worth the memory. (A frame
/// it is tried with is small and light. The larger a film's are and the more there is to do
/// for a pixel, the better the card looks: one that took five times as long here had the
/// frames of two films in one and a half times as long, and helped with both.)
const FAR_LATER: f64 = 6.0;

/// How a card stands that takes `there` for a frame, and the processor `here`.
fn stands(there: f64, here: f64) -> u8 {
    match here / there {
        sooner if sooner >= FAR_SOONER => GOOD,
        sooner if sooner >= SOONER => AHEAD,
        sooner if sooner * FAR_LATER >= 1.0 => BESIDE,
        // (Or it is no number.)
        _ => LEFT,
    }
}

/// The card tried; none where the program was put aside meanwhile.
fn tried(card: &Card) -> Option<Came> {
    let name = card.description();
    let left = |why: String| Some(Came { stands: LEFT, outlines: false, said: format!("{name}: {why}") });
    if let Err(why) = begin(THE_CARD) {
        return left(why);
    }
    crate::priority::lower();
    match frames() {
        Err(why) if why.contains(wavy_gpu::UNSEEN) => return None,
        Err(why) => return left(why),
        Ok(()) => {}
    }
    let outlines = outlines(card);
    let (there, here) = how_long();
    let took = format!("a frame takes it {there:.1} ms, and the processor {here:.1}");
    let stands = if TAKEN_FOR.load(Ordering::Relaxed) { GOOD } else { stands(there, here) };
    if stands == LEFT {
        return left(took);
    }
    let both = if stands == GOOD { "" } else { "; a film is drawn by both" };
    let none = outlines.as_ref().err().map_or(String::new(), |why| format!("; no outlines: {why}"));
    Some(Came { stands, outlines: outlines.is_ok(), said: format!("{name}: {took}{both}{none}") })
}

/// However long it takes, it is taken for much the quicker one: to see what comes of it.
pub fn take_for_sooner(on: bool) {
    TAKEN_FOR.store(on, Ordering::Relaxed);
}

static TAKEN_FOR: AtomicBool = AtomicBool::new(false);

/// Whether drawings told as outlines may be left to it.
pub(crate) fn draws_outlines() -> bool {
    OUTLINES.load(Ordering::Acquire)
}

// ---- what is written down ------------------------------------------------------------------

/// What is being tried and what came of it, on a file.
struct Notes {
    file: PathBuf,
    /// This program on this system: with another of either all is tried anew.
    stamp: String,
    /// In how many runs each was begun and not done with, and whether it is this one's.
    begun: BTreeMap<u64, (u32, bool)>,
    /// What came of each that was done with: nothing, where all is well with an effect.
    came: BTreeMap<u64, String>,
}

static NOTES: Mutex<Option<Notes>> = Mutex::new(None);

const THE_CARD: u64 = 0;

/// So often it may have been begun and not done with, and be tried again: somebody may have
/// put the tablet aside just then.
const ENOUGH: u32 = 2;

/// Where that is written down, for a program and a system named by `stamp`; and whether the
/// run before is known to have `crashed`: what was being tried then is to blame.
pub fn keep_notes(file: PathBuf, stamp: &str, crashed: bool) {
    let stamp = stamp.replace('\n', " ");
    let text = std::fs::read_to_string(&file).unwrap_or_default();
    let mut lines = text.lines();
    let (mut begun, mut came) = (BTreeMap::new(), BTreeMap::new());
    if lines.next() == Some(stamp.as_str()) {
        for line in lines {
            let mut words = line.splitn(3, ' ');
            let (Some(which), Some(Ok(what))) = (words.next(), words.next().map(|name| u64::from_str_radix(name, 16))) else { continue };
            match (which, words.next().unwrap_or_default()) {
                ("begun", runs) => {
                    let runs: u32 = runs.parse().unwrap_or(ENOUGH);
                    begun.insert(what, (if crashed { runs.max(ENOUGH) } else { runs }, false));
                }
                ("came", text) => {
                    came.insert(what, text.to_string());
                }
                _ => {}
            }
        }
    }
    *NOTES.lock().unwrap_or_else(PoisonError::into_inner) = Some(Notes { file, stamp, begun, came });
}

impl Notes {
    fn write(&self) {
        let begun = self.begun.iter().map(|(what, (runs, _))| format!("begun {what:x} {runs}\n"));
        let came = self.came.iter().map(|(what, text)| format!("came {what:x} {}\n", text.replace('\n', " ")));
        let text: String = std::iter::once(format!("{}\n", self.stamp)).chain(begun).chain(came).collect();
        // (On the drive before it is tried: some take the whole device down.)
        let _ = std::fs::File::create(&self.file).and_then(|mut file| file.write_all(text.as_bytes()).and_then(|()| file.sync_data()));
    }
}

/// Written down that this is about to be tried; or why it had better not be.
fn begin(what: u64) -> Result<(), String> {
    let mut held = NOTES.lock().unwrap_or_else(PoisonError::into_inner);
    let Some(notes) = held.as_mut() else { return Ok(()) };
    let (runs, now) = notes.begun.entry(what).or_default();
    if *now {
        return Ok(());
    }
    if *runs >= ENOUGH {
        return Err("the program ended while this was tried".into());
    }
    (*runs, *now) = (*runs + 1, true);
    notes.write();
    Ok(())
}

/// It is done with, and what came of it, if that is to be remembered.
fn over(what: u64, came: Option<String>) {
    if let Some(notes) = NOTES.lock().unwrap_or_else(PoisonError::into_inner).as_mut() {
        let begun = notes.begun.remove(&what).is_some();
        if let Some(came) = &came {
            notes.came.insert(what, came.clone());
        }
        if begun || came.is_some() {
            notes.write();
        }
    }
}

/// What came of it before.
fn came(what: u64) -> Option<String> {
    NOTES.lock().unwrap_or_else(PoisonError::into_inner).as_ref()?.came.get(&what).cloned()
}

/// Before the card is asked for at all: why it had better not be.
pub(crate) fn before_the_card() -> Result<(), String> {
    match came(THE_CARD).and_then(|text| Came::read(&text)) {
        Some(Came { stands: LEFT, said, .. }) if !TAKEN_FOR.load(Ordering::Relaxed) => Err(said),
        // (Nothing went wrong with it before.)
        Some(_) => Ok(()),
        None => begin(THE_CARD),
    }
}

/// It is there, and is not to be tried now, or there is none.
pub(crate) fn without_a_trial() {
    over(THE_CARD, None);
}

// ---- how far apart -----------------------------------------------------------------------

/// How far what the card drew is from what the processor did, in steps of 256.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Apart {
    /// On the mean of all channels.
    pub(crate) mean: f64,
    /// The part of the pixels that is far off. (Some are, on every card: where one of two
    /// colours is taken by which is the brighter, and along the edges of shapes, which it
    /// draws finer.)
    pub(crate) far: f64,
}

/// So many steps are far off.
const FAR_OFF: f64 = 40.0;

impl Apart {
    /// Of values from nought to one, four to a pixel, premultiplied.
    fn of(pairs: impl Iterator<Item = ([f32; 4], [f32; 4])>) -> Apart {
        let (mut sum, mut far, mut many) = (0.0, 0usize, 0usize);
        for (here, there) in pairs {
            // (What is no number is as far off as can be.)
            let off = |k: usize| f64::from(here[k] - there[k]).abs() * 255.0;
            let each = [0, 1, 2, 3].map(|k| if off(k).is_finite() { off(k) } else { 255.0 });
            sum += each.iter().sum::<f64>() / 4.0;
            far += usize::from(each.iter().any(|off| *off > FAR_OFF));
            many += 1;
        }
        Apart { mean: sum / many.max(1) as f64, far: far as f64 / many.max(1) as f64 }
    }

    fn of_pictures(a: &Pixmap, b: &Pixmap) -> Apart {
        let four = |c: &[u8]| [c[0], c[1], c[2], c[3]].map(|v| f32::from(v) / 255.0);
        Apart::of(a.data().chunks_exact(4).map(four).zip(b.data().chunks_exact(4).map(four)))
    }

    /// Whether anybody would see it.
    pub(crate) fn is_seen(&self) -> bool {
        self.mean > 1.0 || self.far > 0.02
    }
}

// ---- frames --------------------------------------------------------------------------------

const WIDE: u32 = 240;
const HIGH: u32 = 150;

fn layer(id: &str, kind: &str, at: (f64, f64), side: f64, colour: [u8; 4]) -> Layer {
    let mut l = Layer::new();
    l.id = id.into();
    l.kind = "shape".into();
    l.shape_kind = kind.into();
    l.duration = 90.0;
    l.color = Color::rgba8(colour[0], colour[1], colour[2], colour[3]);
    l.p[slot::POSITION_X].base = at.0;
    l.p[slot::POSITION_Y].base = at.1;
    l.p[slot::SHAPE_WIDTH].base = side;
    l.p[slot::SHAPE_HEIGHT].base = side;
    l
}

fn scene(layers: Vec<Layer>) -> Scene {
    Scene { width: WIDE as i32, height: HIGH as i32, fps: 30, frames: 90, motion_blur: true, layers: layers.into_iter().map(Arc::new).collect(), ..Scene::default() }
}

/// So far across in the second about the frame that is drawn.
fn moving(mut l: Layer, far: f64) -> Layer {
    l.motion_blur = true;
    let x = l.p[slot::POSITION_X].base;
    l.p[slot::POSITION_X].keys.edit(|k| {
        wavy_core::keys::set(k, 0.0, x - far * 10.0);
        wavy_core::keys::set(k, 30.0, x + far * 20.0);
    });
    l
}

fn blended(mut l: Layer, mode: &str) -> Layer {
    l.blend_mode = mode.into();
    l
}

/// Shapes, words, the program's own blur and glow, the moments of a shutter, a matte, a
/// gradient, a stroke, and a plane that leans away.
fn on_the_move() -> Scene {
    let mut soft = layer("soft", "circle", (68.0, 52.0), 68.0, [240, 90, 60, 255]);
    soft.blur = 5.0;
    let mut glowing = layer("glowing", "star", (172.0, 45.0), 46.0, [250, 220, 80, 255]);
    glowing.glow = 7.0;
    let mut matte = layer("matte", "circle", (120.0, 98.0), 60.0, [255; 4]);
    matte.visible = false;
    let mut cut = layer("cut", "rect", (120.0, 98.0), 84.0, [90, 220, 130, 255]);
    cut.track_matte_id = matte.id.clone();
    let mut words = Layer::new();
    words.id = "words".into();
    words.kind = "text".into();
    words.text = "Wavy".into();
    words.duration = 90.0;
    words.p[slot::POSITION_X].base = 120.0;
    words.p[slot::POSITION_Y].base = 75.0;
    let mut effect = Layer::new();
    effect.id = "effect".into();
    effect.kind = "effect".into();
    effect.duration = 90.0;
    effect.blur = 1.5;
    let mut star = layer("star", "star", (196.0, 104.0), 60.0, [230, 120, 40, 255]);
    star.p[slot::OUTER_RADIUS].base = 30.0;
    star.p[slot::INNER_RADIUS].base = 13.0;
    star.p[slot::ROTATION].base = 17.0;
    star.stroke_width = 4.0;
    star.stroke_color = Color::rgba8(20, 60, 210, 200);
    star.applied_effects.insert("Gradient", Json::Bool(true));
    let mut leaning = layer("leaning", "rect", (44.0, 112.0), 50.0, [90, 120, 240, 255]);
    leaning.three_d = true;
    leaning.p[slot::ROTATION_Y].base = 40.0;
    leaning.p[slot::ROTATION_X].base = 20.0;
    // The topmost first.
    scene(vec![
        blended(moving(layer("streak", "rect", (52.0, 120.0), 22.0, [255; 4]), 22.0), "add"),
        words,
        matte,
        moving(cut, 7.0),
        star,
        leaning,
        blended(layer("multiplied", "circle", (150.0, 90.0), 90.0, [200, 120, 220, 255]), "multiply"),
        effect,
        blended(glowing, "screen"),
        moving(layer("fast", "polygon", (112.0, 45.0), 38.0, [60, 200, 240, 220]), 30.0),
        moving(soft, 16.0),
        layer("ground", "rect", (120.0, 75.0), 300.0, [40, 70, 90, 255]),
    ])
}

const MODES: [&str; 28] = [
    "add", "multiply", "screen", "overlay", "darken", "lighten", "colorDodge", "colorBurn", "hardLight", "softLight", "difference", "exclusion", "clipToBelow", "cutOutBelow",
    "linearBurn", "darkerColor", "lighterColor", "linearLight", "vividLight", "pinLight", "hardMix", "subtract", "divide", "hue", "saturation", "color", "luminosity", "",
];

/// Every blend mode over a gradient, half through and moving.
fn in_every_mode() -> Scene {
    let mut ground = layer("ground", "rect", (120.0, 75.0), 230.0, [200, 120, 60, 255]);
    ground.applied_effects.insert("Gradient", Json::Bool(true));
    let one = |(k, mode): (usize, &&str)| {
        let at = (20.0 + 33.0 * (k % 7) as f64, 21.0 + 36.0 * (k / 7) as f64);
        let colour = [(40 + k * 67 % 200) as u8, (30 + k * 101 % 210) as u8, (50 + k * 43 % 190) as u8, if k % 3 == 0 { 255 } else { 170 }];
        let l = blended(layer(&format!("in {mode}"), "rect", at, 27.0, colour), mode);
        if k % 4 == 1 { moving(l, 4.0) } else { l }
    };
    let mut layers: Vec<Layer> = MODES.iter().enumerate().map(one).collect();
    layers.push(ground);
    scene(layers)
}

/// Two lamps, a plane they fall on and one that is in their way, and fog.
fn in_the_light() -> Scene {
    let mut s = scene(Vec::new());
    let mut made = |kind: &str| {
        let at = wavy_core::edit::add_layer(&mut s, kind, &Wtf8::default())?;
        let mut l = (*s.layers[at]).clone();
        l.duration = 90.0;
        l.id = kind.into();
        Some(l)
    };
    let mut layers = Vec::new();
    if let Some(mut camera) = made("camera") {
        camera.fog_enabled = true;
        camera.fog_amount = 60.0;
        (camera.fog_start, camera.fog_end) = (300.0, 480.0);
        layers.push(camera);
    }
    for (kind, softness) in [("light/Spot", 8.0), ("light/Point", 0.0), ("light/Ambient", 0.0)] {
        if let Some(mut lamp) = made(kind) {
            lamp.color = Color::rgba8(255, 224, 192, 255);
            lamp.p[slot::LIGHT_INTENSITY].base = 70.0;
            lamp.p[slot::LIGHT_SHADOW_SOFTNESS].base = softness;
            lamp.p[slot::LIGHT_SHADOW_DARKNESS].base = 85.0;
            layers.push(lamp);
        }
    }
    let mut square = layer("square", "rect", (92.0, 56.0), 36.0, [255; 4]);
    square.p[slot::POSITION_Z].base = -72.0;
    square.p[slot::ROTATION_Y].base = 20.0;
    square.casts_shadows = true;
    let mut floor = layer("floor", "rect", (120.0, 75.0), 1400.0, [210, 190, 160, 255]);
    floor.p[slot::ROTATION_X].base = -18.0;
    floor.p[slot::POSITION_Z].base = 36.0;
    floor.p[slot::SURFACE_SHINE].base = 60.0;
    floor.p[slot::SURFACE_GLOSS].base = 20.0;
    // (Through a picture of its own.)
    floor.blur = 2.0;
    for mut l in [square, floor] {
        (l.three_d, l.accepts_lights) = (true, true);
        layers.push(l);
    }
    scene(layers)
}

/// All this thread asks for drawn by the card, as long as it is held.
struct There;

impl There {
    fn new() -> There {
        There::set(true);
        There
    }

    fn set(on: bool) {
        card::THERE.with(|t| t.set(on));
        staged::THERE.with(|t| t.set(on));
    }
}

impl Drop for There {
    fn drop(&mut self) {
        There::set(false);
    }
}

/// The frames the card is tried with drawn both ways: what they are, and how far apart they
/// came out -- or why it did not draw one.
pub(crate) fn both_ways() -> Vec<(&'static str, Result<Apart, String>)> {
    let all: [(&str, fn() -> Scene); 3] = [("layers on the move", on_the_move), ("blend modes", in_every_mode), ("light and shadow", in_the_light)];
    let tried = |(what, make): (&'static str, fn() -> Scene)| {
        let _untimed = crate::timing::Untimed::new();
        let made = make();
        let here = Renderer::new().render(&made, 10.0, WIDE, HIGH);
        let _there = There::new();
        let before = staged::frames();
        let there = Renderer::new().render(&made, 10.0, WIDE, HIGH);
        let drawn = staged::frames() > before;
        (what, if drawn { Ok(Apart::of_pictures(&here, &there)) } else { Err(staged::failure().unwrap_or_else(|| "not drawn".into())) })
    };
    all.map(tried).into()
}

/// How long a frame takes, in milliseconds, drawn with the card and by the processor alone:
/// some of them side by side, as when a film plays, and as large as the preview shows one on
/// such a device. (The quicker of two tries each: the program is only just starting.)
pub(crate) fn how_long() -> (f64, f64) {
    const LARGER: u32 = 5;
    const EACH: usize = 4;
    let lanes = crate::machine::cores().clamp(1, 4);
    let made = on_the_move();
    let each = |there: bool| {
        let ready = Barrier::new(lanes + 1);
        let lane = |lane: usize| {
            let _untimed = crate::timing::Untimed::new();
            let _workers = crate::share::join_workers_behind(1.0 / lanes as f64);
            let _there = there.then(There::new);
            let mut renderer = Renderer::new();
            let mut one = |k: usize| renderer.render(&made, (lane + k * lanes) as f64, WIDE * LARGER, HIGH * LARGER);
            // (The first has everything to make that the others find.)
            one(0);
            ready.wait();
            (1..=EACH).for_each(|k| drop(one(k)));
        };
        std::thread::scope(|all| {
            let lane = &lane;
            (0..lanes).for_each(|k| drop(all.spawn(move || lane(k))));
            ready.wait();
            Instant::now()
        })
        .elapsed()
        .as_secs_f64()
            * 1000.0
            / (lanes * EACH) as f64
    };
    let tries = [(); 2].map(|()| (each(true), each(false)));
    (tries[0].0.min(tries[1].0), tries[0].1.min(tries[1].1))
}

fn frames() -> Result<(), String> {
    for (what, came) in both_ways() {
        match came {
            Ok(apart) if !apart.is_seen() => {}
            Ok(Apart { mean, far }) => return Err(format!("it draws {what} otherwise than the processor does ({mean:.1} steps of 256 apart on the mean, {:.1} % of the pixels far off)", far * 100.0)),
            Err(why) => return Err(format!("it could not draw {what}: {why}")),
        }
    }
    Ok(())
}

// ---- outlines ------------------------------------------------------------------------------

/// A few leaves over one another, leaning away, softer the farther, a shade round them, at
/// three moments: drawn both ways. (What has a hole cut out of it is never the card's.)
pub(crate) fn outlined(card: &Card) -> Result<Apart, String> {
    if !card.sketches(true) {
        return Err("its programs for outlines could not be made".into());
    }
    let leaf = |(x, y): (f64, f64), (long, wide): (f64, f64), turn: f64| -> Vec<[f64; 2]> {
        let (sin, cos) = turn.sin_cos();
        let corner = |k: usize| {
            let (v, u) = (std::f64::consts::TAU * k as f64 / 40.0).sin_cos();
            [x + long * u * cos - wide * v * sin, y + long * u * sin + wide * v * cos]
        };
        (0..40).map(corner).collect()
    };
    let about = (100.0, 80.0);
    let mut told = Told::new(about, 1.0);
    for k in 0..4 {
        let k = f64::from(k);
        told.take(&leaf((100.0 + 9.0 * k, 80.0 - 4.0 * k), (46.0, 11.0), 0.3 + 0.45 * k), false);
    }
    let colours = [[0.9, 0.35, 0.1, 0.95], [0.1, 0.5, 0.8, 0.7]];
    let sketch = told.done(about, Paint { near: (60.0, 60.0), far: (150.0, 90.0), colours, softness: [1.0, 3.0], halo: (0.5, 6.0) });
    let moment = |k: usize| {
        let k = k as f64;
        Moment { sketch: &sketch, plane: Plane { x: [1.1, 0.3, 0.0011], y: [-0.35, 0.8, 0.0024], at: [70.0 + 4.0 * k, 30.0, 1.0] }, weight: 1.0 / 3.0 }
    };
    let moments = [0, 1, 2].map(moment);
    let frame = (WIDE, HIGH);
    let not = || "it does not take them".to_string();
    let here = sketch::drawn(&moments, frame, &mut Bench::default()).ok_or_else(not)?;
    let (drawing, at) = sketch::for_the_card(&moments, frame).ok().flatten().ok_or_else(not)?;
    let size = drawing.size;
    let (picture, places) = card.sketched(&[drawing], Box::new(|_| {})).ok_or_else(not)?;
    let from = places.first().copied().ok_or_else(not)?;
    // The one's part of the frame may be larger than the other's by what is clear.
    let pixel = |of: &Pixmap, at: (u32, u32), from: (u32, u32), size: (u32, u32), x: u32, y: u32| -> [f32; 4] {
        let (Some(x), Some(y)) = (x.checked_sub(at.0).filter(|x| *x < size.0), y.checked_sub(at.1).filter(|y| *y < size.1)) else { return [0.0; 4] };
        of.pixel(from.0 + x, from.1 + y).map_or([0.0; 4], |p| [p.red(), p.green(), p.blue(), p.alpha()].map(|v| f32::from(v) / 255.0))
    };
    let there = picture.pixels();
    if picture.lost() {
        return Err("it did not draw them".into());
    }
    let own = (here.picture.width(), here.picture.height());
    let all = (0..HIGH).flat_map(|y| (0..WIDE).map(move |x| (x, y)));
    let pairs = all.map(|(x, y)| (pixel(&here.picture, here.at, (0, 0), own, x, y), pixel(there, at, from, size, x, y)));
    // (Of what has anything: most of the frame is clear.)
    Ok(Apart::of(pairs.filter(|(a, b)| a[3] > 0.0 || b[3] > 0.0)))
}

fn outlines(card: &Card) -> Result<(), String> {
    let apart = outlined(card)?;
    if apart.is_seen() { Err(format!("{apart:?}")) } else { Ok(()) }
}

// ---- effects ---------------------------------------------------------------------------------

/// The picture an effect is tried on, a side of it: what it does with it takes the processor
/// next to nothing.
const ACROSS: usize = 96;
const DOWN: usize = 64;

/// Straight colours that go from one to another, hard edges, clear and half clear.
fn picture() -> Vec<f32> {
    let pixel = |k: usize| {
        let (x, y) = (k % ACROSS, k / ACROSS);
        let a = match (x / 9 + y / 7) % 5 {
            0 => 0.0,
            1 => 0.35 + 0.01 * (x % 30) as f32,
            _ => 1.0,
        };
        [x as f32 / 95.0, y as f32 / 63.0, ((x * 3 + y * 5) % 97) as f32 / 96.0, a]
    };
    (0..ACROSS * DOWN).flat_map(pixel).collect()
}

/// An effect's shader run by the card and by the processor at these values, two rounds of
/// it: how far apart. None where the processor has no way to run it, for nothing can be said
/// then; or why the card does not.
pub(crate) fn an_effect(card: &Card, shader: &Shader, body: &str, values: &[f32]) -> Result<Option<Apart>, String> {
    if let Some(why) = card.problem(shader) {
        return Err(why);
    }
    const ROUNDS: i32 = 2;
    let Ok(program) = crate::wfxs::compile_shader(body) else { return Ok(None) };
    let given = picture();
    let (width, height) = (ACROSS as i32, DOWN as i32);
    let box_ = [0.0, 0.0, ACROSS as f32, DOWN as f32];
    let inputs = Inputs { values: values.as_ptr(), value_count: values.len() as i32, seconds: 1.0, frame: 30.0, scale: 1.0, box_, depth: 32, pass: 0, passes: 1, raster_width: width, raster_height: height };
    let Some(here) = crate::wfxs::run_rounds(&program, &given, width, height, &inputs, ROUNDS, (0, 0), (width, height), crate::wfxs::here()) else { return Ok(None) };
    let uniforms = Uniforms { values: values.to_vec(), depth: 32, seconds: 1.0, frame: 30.0, scale: 1.0, box_ };
    let there = card.run(shader.text(), &given, width, height, &uniforms, ROUNDS)?;
    let seen = |c: &[f32]| {
        // (As it is seen: what colour lies under nothing says nothing.)
        let a = c[3].clamp(0.0, 1.0);
        [c[0] * a, c[1] * a, c[2] * a, a]
    };
    Ok(Some(Apart::of(here.chunks_exact(4).map(seen).zip(there.chunks_exact(4).map(seen)))))
}

type Trial = Box<dyn FnOnce() + Send>;

/// An effect's shader made ready by a card nobody knows, and tried there at each of these
/// `values`: what is wrong with it, if anything, when that is known. They are tried one
/// after another by a thread that has nothing else to do.
pub(crate) fn of_an_effect(card: &'static Card, on: &OnCard, values: Vec<Vec<f32>>) -> Receiver<Option<String>> {
    static LINE: OnceLock<Mutex<mpsc::Sender<Trial>>> = OnceLock::new();
    let line = LINE.get_or_init(|| {
        let (line, trials) = mpsc::channel::<Trial>();
        let _ = std::thread::Builder::new().name("effect proofs".into()).stack_size(8 << 20).spawn(move || trials.into_iter().for_each(|trial| trial()));
        Mutex::new(line)
    });
    let (reply, answer) = mpsc::channel();
    let (shader, body) = (on.shader().clone(), on.body());
    let mut name = std::hash::DefaultHasher::new();
    body.hash(&mut name);
    let name = name.finish().max(THE_CARD + 1);
    // (Known from before: the card has only to make it ready.)
    match came(name) {
        Some(why) if why.is_empty() => return card.prepare(&shader),
        Some(why) => {
            let _ = reply.send(Some(why));
            return answer;
        }
        None => {}
    }
    let trial = move || {
        let at = |values: &Vec<f32>| loop {
            return match an_effect(card, &shader, &body, values) {
                Ok(Some(apart)) if apart.is_seen() => Err(format!("drawn otherwise there: {apart:?}")),
                Ok(_) => Ok(()),
                // (Again once the program is seen.)
                Err(why) if why.contains(wavy_gpu::UNSEEN) => {
                    std::thread::sleep(Duration::from_millis(250));
                    continue;
                }
                Err(why) => Err(why),
            };
        };
        let came = begin(name).and_then(|()| {
            let came = values.iter().try_for_each(at);
            over(name, Some(came.clone().err().unwrap_or_default()));
            came
        });
        let _ = reply.send(came.err());
    };
    // (With no thread to try it the answer never comes, which is a refusal: card.rs.)
    let _ = line.lock().unwrap_or_else(PoisonError::into_inner).send(Box::new(trial));
    answer
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What is written down is one for the whole program.
    fn alone() -> std::sync::MutexGuard<'static, ()> {
        ONE_AT_A_TIME.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// A card is given as much as it is quick, and what was written down of it is read again.
    #[test]
    fn a_card_is_given_as_much_as_it_is_quick() {
        // (A tablet's chip, a phone's that is a little the slower one, and one of ten years ago.)
        for (there, here, wanted) in [(3.0, 12.0, GOOD), (10.0, 18.0, AHEAD), (42.1, 26.8, BESIDE), (24.0, 25.0, BESIDE), (13.4, 2.9, BESIDE), (90.0, 12.0, LEFT), (f64::NAN, 5.0, LEFT)] {
            assert_eq!(stands(there, here), wanted, "{there} and {here}");
        }
        for stands in WRITTEN {
            let came = Came { stands, outlines: stands != LEFT, said: "a chip: and what it did".into() };
            let read = Came::read(&came.write()).expect("read");
            assert_eq!((read.stands, read.outlines, read.said), (came.stands, came.outlines, came.said));
        }
        assert!(Came::read("9 1 of a later one").is_none() && Came::read("").is_none());
    }

    /// The card here draws right, by any of the ways it is spoken to: with room to spare, or
    /// a good one would be left unused.
    #[test]
    fn a_card_that_is_right_passes() {
        let _alone = alone();
        let Some(card) = wavy_gpu::card() else { return };
        for (what, came) in both_ways() {
            let apart = came.expect(what);
            println!("{what}: {apart:?}");
            assert!(apart.mean < 0.5 && apart.far < 0.01, "{what}: {apart:?}");
        }
        let apart = outlined(card).expect("outlines");
        println!("outlines: {apart:?}");
        assert!(apart.mean < 0.5 && apart.far < 0.005, "{apart:?}");
        let began = Instant::now();
        for _ in 0..3 {
            println!("a frame in {:.2?} ms, there and here", how_long());
        }
        println!("{}, all in {:.0} ms", tried(card).expect("tried").write(), began.elapsed().as_secs_f64() * 1000.0);
    }

    /// (Not one of the tests: where the card's time goes.)
    #[test]
    #[ignore]
    fn where_the_time_goes() {
        let Some(card) = wavy_gpu::card() else { return };
        println!("{}", card.description());
        for (what, make) in [("on the move", on_the_move as fn() -> Scene), ("modes", in_every_mode), ("light", in_the_light)] {
            let made = make();
            let _untimed = crate::timing::Untimed::new();
            let _there = There::new();
            let mut renderer = Renderer::new();
            renderer.render(&made, 5.0, WIDE * 5, HIGH * 5);
            staged::start_anew();
            let many: i32 = std::env::var("WAVY_ROUNDS").ok().and_then(|n| n.parse().ok()).unwrap_or(20);
            let began = Instant::now();
            for k in 0..many {
                renderer.render(&made, 6.0 + f64::from(k % 40), WIDE * 5, HIGH * 5);
            }
            println!("{what}: {:.2} ms a frame\n  {}", began.elapsed().as_secs_f64() * 1000.0 / f64::from(many), staged::spent());
        }
    }

    /// What the program ended in the midst of is left alone: at once where it crashed, the
    /// second time where nobody knows why; what came of the rest is known from then on; and
    /// all of it is tried again by another version.
    #[test]
    fn what_took_the_program_down_is_not_tried_again() {
        let _alone = alone();
        let file = std::env::temp_dir().join(format!("wavy-tried-{}.txt", std::process::id()));
        let start = |stamp: &str, crashed: bool| keep_notes(file.clone(), stamp, crashed);
        start("one", false);
        assert!(before_the_card().is_ok() && begin(THE_CARD).is_ok() && begin(7).is_ok());
        over(7, Some(String::new()));
        // It ended there: nobody knows why, then again, and then it is enough.
        start("one", false);
        assert!(before_the_card().is_ok() && came(7).as_deref() == Some("") && begin(8).is_ok());
        over(8, Some("drawn\notherwise".into()));
        start("one", false);
        assert!(before_the_card().is_err() && came(8).as_deref() == Some("drawn otherwise") && begin(9).is_ok());
        // It crashed in the midst of the ninth.
        start("one", true);
        assert!(begin(9).is_err() && begin(10).is_ok());
        over(10, None);
        assert!(came(10).is_none());
        // Another: all is tried anew, and what came of the card is known the next time.
        start("another", true);
        assert!(before_the_card().is_ok() && begin(9).is_ok() && came(7).is_none());
        over(9, None);
        let slow = Came { stands: LEFT, outlines: true, said: "a frame takes it 9 ms".into() };
        over(THE_CARD, Some(slow.write()));
        start("another", true);
        assert_eq!(before_the_card(), Err(slow.said));
        over(THE_CARD, Some(Came { stands: GOOD, outlines: false, said: "well done".into() }.write()));
        start("another", true);
        assert!(before_the_card().is_ok() && Came::read(&came(THE_CARD).expect("known")).is_some_and(|c| c.stands == GOOD && !c.outlines && c.said == "well done"));
        assert_eq!(std::fs::read_to_string(&file).expect("written"), "another\ncame 0 1 0 well done\n");
        *NOTES.lock().unwrap() = None;
        let _ = std::fs::remove_file(&file);
    }

    /// Something is drawn in each of them, and one that is only a little wrong is found out.
    #[test]
    fn a_wrong_one_does_not() {
        for make in [on_the_move, in_every_mode, in_the_light] {
            let right = Renderer::new().render(&make(), 10.0, WIDE, HIGH);
            let changed = |by: &dyn Fn(usize, u8) -> u8| {
                let mut other = right.clone();
                other.data_mut().iter_mut().enumerate().for_each(|(k, v)| *v = by(k, *v));
                Apart::of_pictures(&right, &other)
            };
            assert!(!changed(&|_, v| v).is_seen());
            // Rounded otherwise.
            assert!(!changed(&|k, v| if k % 3 == 0 { v.saturating_sub(1) } else { v }).is_seen());
            // Nothing there; two channels swapped with one another; all of it a little darker;
            // a row in twenty left out; no more digits than five bits have.
            let of = right.data();
            assert!(changed(&|_, _| 0).is_seen());
            assert!(changed(&|k, v| if k % 4 == 3 { v } else { of[k / 4 * 4 + (k + 1) % 4 % 3] }).is_seen());
            assert!(changed(&|_, v| (f32::from(v) * 0.97) as u8).is_seen());
            assert!(changed(&|k, v| if k / 4 / WIDE as usize % 20 == 7 { 0 } else { v }).is_seen());
            assert!(changed(&|_, v| v & 0xF8).is_seen());
        }
    }

    /// Every shipped effect, at rest, on a card that is right.
    #[test]
    fn every_effect_passes_on_a_card_that_is_right() {
        let (Some(card), Some(packs)) = (wavy_gpu::card(), crate::cut_tests::packs()) else { return };
        let (mut tried, mut wrong) = (0, Vec::new());
        for e in packs.effects.iter() {
            let Some(on) = e.card.as_ref() else { continue };
            let values = crate::packs::default_values(e);
            if values.len() > 256 {
                continue;
            }
            match an_effect(card, on.shader(), &on.body(), &values) {
                Ok(Some(apart)) if apart.is_seen() => wrong.push(format!("{}: {apart:?}", e.id)),
                Ok(Some(_)) => tried += 1,
                Ok(None) => println!("{}: not run here", e.id),
                Err(why) => wrong.push(format!("{}: {why}", e.id)),
            }
        }
        println!("{tried} are right; {}", wrong.join("; "));
        assert!(tried > 100 && wrong.len() <= 1, "{tried} right, wrong: {}", wrong.join("; "));
    }

    /// One that is refused is drawn here: its answer comes as the card's own does.
    #[test]
    fn an_effect_is_tried_before_it_is_used() {
        let _alone = alone();
        let Some(card) = wavy_gpu::card() else { return };
        let body = |line: &str| OnCard::new(format!("vec4 wavyEffect(vec4 colour, vec2 coord, vec2 size) {{ {line} }}\n").into());
        let said = |line: &str| of_an_effect(card, &body(line), vec![vec![0.5]]).recv().expect("an answer");
        assert_eq!(said("return vec4(colour.rgb * values[0], colour.a);"), None);
        assert!(said("return colour * nonsense;").is_some());
    }
}
