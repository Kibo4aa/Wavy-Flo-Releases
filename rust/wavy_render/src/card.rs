//! The graphics card for a layer's effects: when "Use GPU as well" is on and
//! a card is there, a run of effects one after another -- those written as
//! shaders, those of the packs whose shader draws what their process() does
//! (WFX_CARD), and the program's own blur, glow and shadow -- may go to the
//! card in one go (`wavy_gpu`'s chain): the picture up once, every effect of
//! the run there, down once -- or not at all, where the frame is put together
//! on the card too: what the last effect makes stays there for it
//! (wavy_gpu::Still), and nobody waits for it to be drawn.
//!
//! Which way is quicker is measured, not guessed: what each effect takes
//! either way is kept, in milliseconds a megapixel a round, with what carrying
//! a picture takes, and a run goes the way that costs less in all.
//!
//! No frame waits for the measuring. The card makes a shader ready beside its
//! drawing, for a tenth of a second or more, the first time its effect is
//! used, and that is no part of its time; until then the processor draws it.
//! The slower way is timed again now and then, as a busy card or another
//! picture can change the answer: the processor on a small piece of the
//! picture, the card once the runs since make its time next to nothing. A
//! shader the card refuses stays with the processor, as does a picture as big
//! as one a chain has failed on.

use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, TryRecvError};
use std::sync::{Arc, Mutex, OnceLock};

use wavy_gpu::{Picture, Shader, Source, Step, Still};

use crate::packs::Packs;
use crate::proof;

static ENABLED: AtomicBool = AtomicBool::new(false);

/// How many runs of effects the card has drawn.
static RUNS: AtomicU64 = AtomicU64::new(0);

pub fn runs() -> u64 {
    RUNS.load(Ordering::Relaxed)
}

/// "Use GPU as well": the card may take effects. Off to begin with (a test, a
/// check); the program sets it from its setting.
pub fn set_enabled(on: bool) {
    ENABLED.store(on, Ordering::Relaxed);
    if on {
        if let Some(packs) = crate::packs::loaded_packs() {
            prepare(&packs);
        }
    }
}

pub fn enabled() -> bool {
    leaves_to_it(ENABLED.load(Ordering::Relaxed)) || THERE.with(std::cell::Cell::get)
}

/// Whether this thread leaves anything to the card, where that is `set`.
pub(crate) fn leaves_to_it(set: bool) -> bool {
    set && WHO.with(std::cell::Cell::get) != Who::Alone
}

/// Whether anything is left to the card, by whichever thread: it may take effects, and there
/// is one, as far as anybody knows yet. Where there is none, all of the processor is to draw.
pub fn helps() -> bool {
    (ENABLED.load(Ordering::Relaxed) || THERE.with(std::cell::Cell::get)) && !matches!(wavy_gpu::card_if_ready(), Some(None)) && proof::wrong().is_none()
}

/// Who draws what a thread asks for (hands.rs).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Who {
    /// The card what it is quicker at, where it is as quick as the processor at all.
    AsSet,
    /// The card what it is quicker at, the processor being busy with other frames.
    Beside,
    /// The processor, all of it.
    Alone,
}

thread_local! {
    static WHO: std::cell::Cell<Who> = const { std::cell::Cell::new(Who::AsSet) };
}

/// What this thread asks for from now on is drawn by `who`.
pub(crate) fn draws(who: Who) {
    WHO.with(|w| w.set(who));
}

pub(crate) fn beside() -> bool {
    WHO.with(std::cell::Cell::get) == Who::Beside
}

thread_local! {
    /// The card drawing whatever it may of what this thread asks for, whatever is set: for
    /// its pictures to be held against the processor's (proof.rs).
    pub(crate) static THERE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

#[cfg(test)]
thread_local! {
    /// Which way a run goes left to a lot, the same one for the same run: some of a layer's
    /// effects by the card then and some by the processor, as where a film is played.
    pub(crate) static BY_LOT: std::cell::Cell<Option<u64>> = const { std::cell::Cell::new(None) };
}

/// Whether the card draws whatever it may, its shaders waited for: for its
/// pictures to be held against the processor's.
static ALWAYS: AtomicBool = AtomicBool::new(false);

pub fn set_always(on: bool) {
    ALWAYS.store(on, Ordering::Relaxed);
}

pub(crate) fn always() -> bool {
    ALWAYS.load(Ordering::Relaxed) || THERE.with(std::cell::Cell::get)
}

/// The card, when it may be used and there is one: one that nobody knows once it has
/// proved that it draws what it is told (proof.rs).
pub fn usable() -> Option<&'static wavy_gpu::Card> {
    enabled().then(asked_for).flatten().filter(|card| !card.is_unknown() || always() || proof::passed(card))
}

/// The card, if there is one: not asked for where that took the program down before.
fn asked_for() -> Option<&'static wavy_gpu::Card> {
    static FIRST: std::sync::Once = std::sync::Once::new();
    FIRST.call_once(|| {
        if let Err(why) = proof::before_the_card() {
            wavy_gpu::leave_out(why);
        }
    });
    wavy_gpu::card()
}

/// The card asked for as the program starts, beside everything else, and tried where that
/// is needed: no frame is to wait for either.
pub fn probe() {
    let _ = std::thread::Builder::new().name("card probe".into()).spawn(|| match asked_for() {
        Some(card) if card.is_unknown() && enabled() => {
            let _ = usable();
        }
        _ => proof::without_a_trial(),
    });
}

/// Waits until it is known whether the card is to be used, for one who measures: what is
/// drawn while it is being tried says nothing of it.
pub fn tried() {
    while enabled() && usable().is_none() && !proof::is_over() && standing().is_none_or(|card| card.is_ok()) {
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
}

/// The card as a person is told of it: nothing yet while nobody knows, or why there is none
/// to be used.
pub fn standing() -> Option<Result<&'static wavy_gpu::Card, String>> {
    Some(match (wavy_gpu::card_if_ready()?, proof::wrong()) {
        (None, _) => Err(wavy_gpu::why_not()),
        (Some(_), Some(why)) => Err(why),
        (Some(card), None) => Ok(card),
    })
}

/// An effect's shader as the card has it: the whole fragment shader, put
/// together when it is first asked for.
pub struct OnCard {
    pub serial: u64,
    /// The host's words and the effect's own (wfxs::shader_prelude and its
    /// body).
    body: Arc<str>,
    shader: OnceLock<Shader>,
}

impl OnCard {
    pub fn new(body: Arc<str>) -> OnCard {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        OnCard { serial: NEXT.fetch_add(1, Ordering::Relaxed), body, shader: OnceLock::new() }
    }

    pub(crate) fn body(&self) -> Arc<str> {
        self.body.clone()
    }

    pub fn shader(&self) -> &Shader {
        self.shader.get_or_init(|| Shader::new(crate::wfxs::card_source(&self.body)))
    }
}

/// An effect of a run, as the card is to draw it, and what its costs are kept
/// by.
pub struct Drawing {
    pub serial: u64,
    pub step: Step,
}

/// What the costs of the program's own blur, glow and shadow (`which`, 0 to 2)
/// are kept by: a wide one's on a copy so many times `smaller` are its own.
pub fn own_serial(which: u64, smaller: i32) -> u64 {
    let class = match smaller {
        ..=1 => 0,
        2 => 1,
        3..=4 => 2,
        5..=8 => 3,
        _ => 4,
    };
    u64::MAX - (which * 8 + class)
}

/// Whether the card may do those.
pub fn blurs() -> bool {
    usable().is_some_and(wavy_gpu::Card::blurs)
}

/// Runs the slower way is left alone for before it is timed again.
const LEFT_ALONE: u32 = 48;

/// What timing it again may take, as a part of what was drawn since.
const WORTH: f64 = 0.03;

/// The piece of a picture the processor is timed on, in pixels, for a run
/// whose widest blur works on a copy `smaller` times smaller: as many rows as
/// it takes for them to be shared out as a whole picture's are (share::BIG),
/// and enough of either for that copy to be made (effects::blur_reduction).
pub fn trial_size(smaller: i32) -> (i32, i32) {
    (512.max(64 * smaller), 256.max(64 * smaller))
}

/// What turning floats back into bytes takes the processor, in milliseconds a
/// megapixel: the card's way has it in its own time.
const BACK: f64 = 0.4;

/// Pictures of about a size have a price of their own: up to so many megapixels,
/// up to four times as many, and so on, the last whatever is larger. On one of a
/// thousand pixels nearly all an effect takes is what any round does, and what
/// else the card is at just then: by the megapixel that is a thousand times what
/// it takes on one that fills the screen.
const SMALLEST: f64 = 0.004;
const SIZES: usize = 6;

fn size_of(megapixels: f64) -> usize {
    (0..SIZES - 1).find(|&k| megapixels <= SMALLEST * f64::from(1u32 << (2 * k))).unwrap_or(SIZES - 1)
}

/// What a way has cost an effect, in milliseconds a megapixel a round, by the
/// size of the picture.
#[derive(Clone, Copy, Default)]
struct Price([Option<f64>; SIZES]);

impl Price {
    /// On a picture of that size; where none was drawn yet, as on the next larger
    /// ones, which is never far too much.
    fn from_larger(&self, size: usize) -> Option<f64> {
        self.0[size..].iter().flatten().next().copied()
    }

    /// The same, or else as on the next smaller ones.
    fn nearest(&self, size: usize) -> Option<f64> {
        self.from_larger(size).or_else(|| self.0[..size].iter().rev().flatten().next().copied())
    }
}

/// What drawing takes the card, by another measurement of it. The card's clock
/// runs on while it is at something else, so it tells too much at times, never too
/// little: what is less than was thought is taken for the most part, what is
/// more a bit at a time, however much more it is.
fn settled(was: f64, now: f64) -> f64 {
    if now <= was {
        was * 0.4 + now * 0.6
    } else {
        was + (now.min(was * 2.0 + 0.05) - was) * 0.4
    }
}

/// What a run takes besides, by another measurement of it: about what that is
/// lately, waiting for the card's other work among it -- but one that took far
/// longer than any before does not turn it.
fn about(was: f64, now: f64) -> f64 {
    was + (now.min(was * 4.0 + 0.5) - was) * 0.1
}

/// What each way has cost an effect.
#[derive(Default)]
struct Costs {
    processor: Price,
    card: Price,
    /// How often the card has drawn it. The first time says little: the driver
    /// makes the last of its code then.
    drawn: u32,
    refused: bool,
    ready: bool,
    /// The card's answer to come, while it makes the shader ready.
    making: Option<Receiver<Option<String>>>,
}

impl Costs {
    /// Whether the card has the shader ready, `prepare` asking for it the
    /// first time.
    fn made_ready(&mut self, prepare: impl FnOnce() -> Receiver<Option<String>>) -> bool {
        if self.ready || self.refused {
            return self.ready;
        }
        match self.making.get_or_insert_with(prepare).try_recv() {
            Ok(None) => self.ready = true,
            Ok(Some(_)) | Err(TryRecvError::Disconnected) => self.refused = true,
            Err(TryRecvError::Empty) => return false,
        }
        self.making = None;
        self.ready
    }

    /// What a picture of so many megapixels took, a megapixel a round.
    fn record(&mut self, on_the_card: bool, megapixels: f64, per: f64) {
        let size = size_of(megapixels);
        if !on_the_card {
            // Smoothed, so one slow frame does not turn the choice.
            let was = &mut self.processor.0[size];
            *was = Some(was.map_or(per, |was| was * 0.6 + per * 0.4));
            return;
        }
        self.drawn = self.drawn.saturating_add(1);
        if self.drawn > 1 {
            let was = &mut self.card.0[size];
            *was = Some(was.map_or(per, |was| settled(was, per)));
        }
    }
}

/// How often a run has gone its way since the other was last timed, and what
/// that took.
#[derive(Default)]
struct Since {
    runs: u32,
    spent: f64,
}

/// How a run goes this time.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Way {
    Processor,
    Card,
    /// On the card, and a piece of the picture on the processor besides, to
    /// time it.
    CardAndTrial,
}

/// How a run's picture comes to the card and what it makes leaves it: in bytes,
/// in floats (false), or not at all, there already or staying there.
#[derive(Clone, Copy, Debug)]
pub struct Carried {
    pub up: Option<bool>,
    pub down: Option<bool>,
}

impl Carried {
    /// Megabytes a megapixel: what the card's way carries, up and down, and what the
    /// processor's does instead -- a picture that is on the card brought down for
    /// it, one the frame is put together from there sent up after it.
    fn megabytes(self) -> ((f64, f64), f64) {
        let card = |way: Option<bool>| way.map_or(0.0, |bytes| if bytes { 4.0 } else { 16.0 });
        let processor = |way: Option<bool>| if way.is_none() { 4.0 } else { 0.0 };
        ((card(self.up), card(self.down)), processor(self.up) + processor(self.down))
    }

    /// Whether what comes out is in 8 bits.
    fn to_bytes(self) -> bool {
        self.down != Some(false)
    }
}

/// An effect of a run as `Known` weighs it: whose costs; the megapixels it is run
/// over, those of the run's picture or of the part of it that it is given; and how
/// many of them it draws in all its rounds.
#[derive(Clone, Copy)]
struct Weight {
    serial: u64,
    megapixels: f64,
    work: f64,
}

/// All that has been measured.
struct Known {
    costs: HashMap<u64, Costs>,
    /// By the effects of a run.
    since: HashMap<u64, Since>,
    /// What a run takes besides drawing: whatever its size, and for each
    /// megabyte carried.
    each: f64,
    carry: f64,
    /// Runs one after another that took far more than that.
    odd: u32,
    /// Pixels of the smallest picture a chain has failed on.
    too_large: Option<u64>,
    /// How long one who asked the card and waited for the answer has stood in
    /// line for it lately, in milliseconds, and when that was last seen.
    line: (f64, Option<std::time::Instant>),
}

/// Seconds after which a line nobody has stood in since says nothing much.
const LINE_LASTS: f64 = 0.25;

impl Known {
    fn new() -> Known {
        // As an ordinary card of today has it, until this one is known.
        Known { costs: HashMap::new(), since: HashMap::new(), each: 0.3, carry: 0.12, odd: 0, too_large: None, line: (0.0, None) }
    }

    /// One who waited for the card's answer stood in line for `ms` of it.
    fn stood(&mut self, ms: f64) {
        let was = self.in_line();
        self.line = (was + (ms.max(0.0) - was) * 0.1, Some(std::time::Instant::now()));
    }

    /// How long the line for the card is thought to be now: the shorter the
    /// longer ago anybody stood in it.
    fn in_line(&self) -> f64 {
        self.line.1.map_or(0.0, |seen| self.line.0 * (-seen.elapsed().as_secs_f64() / LINE_LASTS).exp())
    }

    /// What the run would cost each way in milliseconds, as far as is known:
    /// the card's, the processor's; `megabytes` what either carries. Where what
    /// comes out is `waited` for, standing in line for the card is part of its
    /// price: a small picture is long done here by the time the card comes to
    /// it.
    fn weighed(&self, run: &[Weight], megapixels: f64, megabytes: (f64, f64), to_bytes: bool, waited: bool) -> (Option<f64>, Option<f64>) {
        let line = if waited { self.in_line() } else { 0.0 };
        let (mut card, mut processor) = (Some(self.each + line + self.carry * megabytes.0), Some(self.carry * megabytes.1 + if to_bytes { BACK * megapixels } else { 0.0 }));
        for Weight { serial, megapixels, work } in run {
            let (costs, size) = (self.costs.get(serial), size_of(*megapixels));
            let more = |sum: Option<f64>, per: Option<f64>| sum.zip(per).map(|(sum, per)| sum + per * work);
            // (What only smaller ones have told of the card it is asked for.)
            card = more(card, costs.and_then(|c| c.card.from_larger(size)));
            processor = more(processor, costs.and_then(|c| c.processor.nearest(size)));
        }
        (card, processor)
    }

    /// (`piece`: how much of the picture the processor would be timed on.)
    fn way(&mut self, run: &[Weight], megapixels: f64, megabytes: (f64, f64), to_bytes: bool, piece: f64, waited: bool) -> Way {
        let (card, processor) = match self.weighed(run, megapixels, megabytes, to_bytes, waited) {
            (Some(card), Some(processor)) => (card, processor),
            (_, None) => return Way::CardAndTrial,
            (None, _) => return Way::Card,
        };
        let since = self.since.entry(name_of(run)).or_default();
        since.runs += 1;
        since.spent += card.min(processor);
        let worth = |ms: f64| since.runs >= LEFT_ALONE && ms <= WORTH * since.spent;
        let way = if card <= processor {
            // Near each other: the processor timed on the whole picture.
            let near = processor <= 2.0 * card;
            if !worth(if near { processor } else { processor * piece }) {
                return Way::Card;
            }
            if near {
                Way::Processor
            } else {
                Way::CardAndTrial
            }
        } else if worth(card) {
            Way::Card
        } else {
            return Way::Processor;
        };
        *since = Since::default();
        way
    }

    /// What a chain took: `whole` milliseconds, `steps` of it drawing. (Not asked of
    /// one the card made textures for.)
    fn took(&mut self, run: &[Weight], megabytes: f64, whole: f64, steps: &[f64]) {
        // (One that was not drawn again, what it came to being there, says
        // nothing; nor does what such a run took besides.)
        for (of, ms) in run.iter().zip(steps).filter(|(_, ms)| !ms.is_nan()) {
            self.costs.entry(of.serial).or_default().record(true, of.megapixels, ms / of.work.max(1e-6));
        }
        if steps.iter().any(|ms| ms.is_nan()) {
            return;
        }
        let besides = (whole - steps.iter().sum::<f64>()).max(0.0);
        // One slow by a card asleep, or busy for another program, says nothing
        // of the next; one after another do.
        self.odd = if besides > (self.each + self.carry * megabytes) * 4.0 { self.odd + 1 } else { 0 };
        if (1..3).contains(&self.odd) {
            return;
        }
        if megabytes < 1.0 {
            self.each = about(self.each, besides);
        } else {
            self.carry = about(self.carry, (besides - self.each).max(0.0) / megabytes);
        }
    }
}

/// What a run is known by: its effects.
fn name_of(run: &[Weight]) -> u64 {
    let mut name = std::hash::DefaultHasher::new();
    run.iter().for_each(|of| of.serial.hash(&mut name));
    name.finish()
}

static KNOWN: Mutex<Option<Known>> = Mutex::new(None);

/// What an effect the processor has not drawn yet is taken to cost it, in
/// milliseconds a megapixel a round, where nothing is to be learnt of it: more
/// than most take.
const UNSEEN: f64 = 150.0;

thread_local! {
    /// Which way the runs of the look being tested went (shutter.rs): its
    /// pictures are held against one another, and are all drawn the same way.
    static TESTED: std::cell::RefCell<HashMap<(u64, i32, i32), Way>> = std::cell::RefCell::new(HashMap::new());
}

/// Another look is tested on this thread: its runs are judged anew.
pub(crate) fn begin_test() {
    TESTED.with(|t| t.borrow_mut().clear());
}

/// One who waited for the card's answer stood in line for `ms` of it.
pub(crate) fn stood_in_line(ms: f64) {
    with_known(|known| known.stood(ms));
}

fn with_known<T>(work: impl FnOnce(&mut Known) -> T) -> T {
    let mut held = KNOWN.lock().unwrap_or_else(|e| e.into_inner());
    work(held.get_or_insert_with(Known::new))
}

/// The shader effects of `packs` made ready on the card, out of everybody's
/// way, so that none is waited for when it is first used; those of the packs
/// are when they first are.
pub fn prepare(packs: &Arc<Packs>) {
    if !enabled() {
        return;
    }
    let packs = packs.clone();
    let _ = std::thread::Builder::new().name("wavy-shaders".into()).spawn(move || {
        // (One that nobody knows is a phone's: tried with those a project has, not with all.)
        if usable().is_some_and(|card| !card.is_unknown()) {
            for on in packs.effects.iter().filter(|e| e.program.is_some()).filter_map(|e| e.card.as_ref()) {
                ready(on, Vec::new);
            }
        }
    });
}

/// Whether the card may be used and has the effect's shader ready; asks for it
/// the first time. (A card nobody knows is tried with it then, at each of these values.)
pub fn ready(on: &OnCard, values: impl Fn() -> Vec<Vec<f32>>) -> bool {
    let Some(card) = usable() else { return false };
    let asked = || if card.is_unknown() && !always() { proof::of_an_effect(card, on, values()) } else { card.prepare(on.shader()) };
    loop {
        let (ready, refused) = with_known(|known| {
            let costs = known.costs.entry(on.serial).or_default();
            (costs.made_ready(asked), costs.refused)
        });
        if ready || refused || !always() {
            return ready;
        }
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
}

fn megapixels(width: i32, height: i32) -> f64 {
    f64::from(width.max(0)) * f64::from(height.max(0)) / 1e6
}

/// Megapixels of a run over a picture, and the megabytes either way carries.
fn sizes(run: &[Drawing], width: i32, height: i32, carried: Carried) -> (f64, (f64, f64)) {
    let all = megapixels(width, height);
    let (card, processor) = carried.megabytes();
    // (Of a picture looked at in part the card is given no more than that is made of, and
    // gives back no more than that.)
    let of = |seen: Option<wavy_gpu::Part>| seen.map_or(all, |part| megapixels(part.size.0, part.size.1));
    let first = of(run.first().and_then(|d| d.step.seen.as_ref()).map(|seen| seen.given));
    let last = of(run.last().and_then(|d| d.step.seen.as_ref()).map(|seen| seen.made));
    (all, (first * card.0 + last * card.1, all * processor))
}

/// The effects of a run over a picture of so many megapixels.
fn weights(run: &[Drawing], all: f64) -> Vec<Weight> {
    run.iter()
        .map(|d| {
            let rounds = f64::from(d.step.work.rounds().max(1));
            let seen = d.step.seen.as_ref().map(|seen| seen.pixels()).map(|(given, made)| (given / 1e6, made / 1e6));
            // (Made in part, all its rounds but the last make as much as it is given; a blur
            // less and less on its way.)
            let work = match (d.step.work.part(), seen) {
                (Some(part), _) => megapixels(part.size.0, part.size.1) * rounds,
                (_, Some((given, made))) if rounds > 1.0 => given * (rounds - 1.0) + made,
                (_, Some((given, made))) => if matches!(d.step.work, wavy_gpu::Work::Soft(_)) { (given + made) / 2.0 } else { made },
                _ => all * rounds,
            };
            Weight { serial: d.serial, megapixels: work / rounds, work }
        })
        .collect()
}

/// The quicker way for a run over a picture that comes and goes as `carried`
/// says, its widest blur on a copy `smaller` times smaller.
pub fn way(run: &[Drawing], width: i32, height: i32, carried: Carried, smaller: i32) -> Way {
    let (megapixels, megabytes) = sizes(run, width, height, carried);
    let (w, h) = trial_size(smaller);
    let piece = f64::from(w.min(width)) * f64::from(h.min(height)) / 1e6 / megapixels.max(1e-6);
    with_known(|known| {
        if known.too_large.is_some_and(|most| width.max(0) as u64 * height.max(0) as u64 >= most) {
            return Way::Processor;
        }
        #[cfg(test)]
        if let Some(lot) = BY_LOT.with(std::cell::Cell::get) {
            let drawn = run.iter().fold(lot, |drawn, d| crate::keys::mixed(drawn, d.serial));
            return if drawn >> 32 & 1 == 0 { Way::Card } else { Way::Processor };
        }
        if always() {
            return Way::Card;
        }
        let (weights, waited) = (weights(run, megapixels), carried.down.is_some());
        if crate::timing::untimed() {
            // Nothing is learnt of it, nor tried: the way thought the quicker,
            // and the same for all the pictures of one test.
            let judged = || {
                let (card, processor) = known.weighed(&weights, megapixels, megabytes, carried.to_bytes(), waited);
                let all: f64 = weights.iter().map(|of| of.work).sum();
                if card.unwrap_or(known.each + known.in_line()) > processor.unwrap_or(UNSEEN * all) { Way::Processor } else { Way::Card }
            };
            return TESTED.with(|t| *t.borrow_mut().entry((name_of(&weights), width, height)).or_insert_with(judged));
        }
        known.way(&weights, megapixels, megabytes, carried.to_bytes(), piece, waited)
    })
}

/// About what the card would take for the run, where that is known.
pub fn estimate(run: &[Drawing], width: i32, height: i32, carried: Carried) -> Option<f64> {
    let (megapixels, megabytes) = sizes(run, width, height, carried);
    with_known(|known| known.weighed(&weights(run, megapixels), megapixels, megabytes, false, carried.down.is_some()).0)
}

/// The run drawn on the card: the picture that came out -- 8 bits a channel
/// premultiplied when `to_bytes`, else straight floats -- and what each effect
/// took, its share of the carrying in it; or the picture as it was, and it is
/// the processor's.
pub fn draw(run: &mut [Drawing], picture: Picture, width: i32, height: i32, to_bytes: bool) -> Result<(Picture, Vec<f64>), Picture> {
    let Some(card) = usable() else { return Err(picture) };
    let (megapixels, megabytes) = sizes(run, width, height, Carried { up: Some(picture.is_bytes()), down: Some(to_bytes) });
    let weights = weights(run, megapixels);
    let steps = steps_of(run, &weights);
    let asked = std::time::Instant::now();
    match card.chain(picture, width, height, &steps, to_bytes) {
        Ok((picture, took)) => {
            RUNS.fetch_add(1, Ordering::Relaxed);
            stood_in_line(asked.elapsed().as_secs_f64() * 1000.0 - took.whole);
            Ok((picture, learnt(&weights, megabytes.0, took, crate::timing::untimed())))
        }
        Err((picture, why)) => {
            let pixels = width.max(0) as u64 * height.max(0) as u64;
            // (Not for its size where the program was put aside meanwhile.)
            if why != wavy_gpu::UNSEEN {
                with_known(|known| known.too_large = Some(known.too_large.map_or(pixels, |most| most.min(pixels))));
            }
            // (Gone with the card's thread: an empty one of its size.)
            let count = pixels as usize * 4;
            Err(if picture.len() < count { Picture::Bytes(vec![0; count]) } else { picture })
        }
    }
}

/// The same over a picture that is kept, read where the card has it: nothing of
/// it is changed. None where the card does not take it.
pub fn draw_over(run: &mut [Drawing], still: &Arc<Still>, to_bytes: bool) -> Option<(Picture, Vec<f64>)> {
    let card = usable()?;
    let (width, height) = (still.width() as i32, still.height() as i32);
    let (megapixels, megabytes) = sizes(run, width, height, Carried { up: carried_up(still), down: Some(to_bytes) });
    let weights = weights(run, megapixels);
    let steps = steps_of(run, &weights);
    let asked = std::time::Instant::now();
    let (picture, took) = card.chain_over(still.clone(), &steps, to_bytes).ok()?;
    RUNS.fetch_add(1, Ordering::Relaxed);
    stood_in_line(asked.elapsed().as_secs_f64() * 1000.0 - took.whole);
    Some((picture, learnt(&weights, megabytes.0, took, crate::timing::untimed())))
}

/// Whether what this thread asks the card for from now on is done behind what the
/// others ask for: frames drawn ahead, which nobody waits for yet.
pub fn ask_behind(on: bool) {
    wavy_gpu::ask_behind(on);
}

/// Whether somebody waits for the frames drawn ahead after all: what their
/// threads ask the card for goes with the rest from now on.
pub fn waited_for(on: bool) {
    wavy_gpu::waited_for(on);
}

/// How a picture that is kept is carried to the card (`Carried::up`).
pub fn carried_up(still: &Still) -> Option<bool> {
    (!still.is_there()).then_some(true)
}

/// The run drawn on the card with what comes out staying there, 8 bits a
/// channel premultiplied: had at once, while the card is at it, and `told`
/// afterwards what each effect took, its share of the carrying in it. The
/// picture as it was where the card does not take it.
pub fn draw_staying(run: &mut [Drawing], source: Source, width: i32, height: i32, told: impl FnOnce(Vec<f64>) + Send + 'static) -> Result<Arc<Still>, Source> {
    let Some(card) = usable() else { return Err(source) };
    let up = match &source {
        Source::Given(picture) => Some(picture.is_bytes()),
        Source::Still { still, .. } => carried_up(still),
    };
    let (megapixels, megabytes) = sizes(run, width, height, Carried { up, down: None });
    let weights = weights(run, megapixels);
    let steps = steps_of(run, &weights);
    let untimed = crate::timing::untimed();
    let made = card.chain_staying(source, width, height, steps, Some(Box::new(move |took| told(learnt(&weights, megabytes.0, took, untimed)))))?;
    RUNS.fetch_add(1, Ordering::Relaxed);
    Ok(made)
}

/// The run's steps as the card is asked for them, told what they are thought
/// to take.
fn steps_of(run: &mut [Drawing], weights: &[Weight]) -> Vec<Step> {
    with_known(|known| {
        for (d, of) in run.iter_mut().zip(weights) {
            d.step.expected = known.costs.get(&of.serial).and_then(|c| c.card.from_larger(size_of(of.megapixels))).map(|per| per * of.work);
        }
    });
    run.iter().map(|d| d.step.clone()).collect()
}

/// What a run, so many megabytes carried, took kept for the next, unless it says
/// nothing of them; and what each of its effects did, with its share of the
/// carrying.
fn learnt(weights: &[Weight], megabytes: f64, took: wavy_gpu::Took, untimed: bool) -> Vec<f64> {
    if !took.fresh && !untimed {
        with_known(|known| known.took(weights, megabytes, took.whole, &took.steps));
    }
    let steps: Vec<f64> = took.steps.iter().map(|ms| if ms.is_nan() { 0.0 } else { *ms }).collect();
    let share = (took.whole - steps.iter().sum::<f64>()).max(0.0) / steps.len().max(1) as f64;
    steps.iter().map(|ms| ms + share).collect()
}

/// The processor drew `rounds` of the effect whose costs are kept by `serial`
/// over a picture in `ms`.
pub fn processor_took(serial: u64, ms: f64, width: i32, height: i32, rounds: i32) {
    let megapixels = megapixels(width, height);
    let work = megapixels * f64::from(rounds.max(1));
    if work > 0.0 && ms.is_finite() {
        with_known(|known| known.costs.entry(serial).or_default().record(false, megapixels, ms / work));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The effect `serial`, run once over so many megapixels.
    fn once(serial: u64, megapixels: f64) -> Weight {
        Weight { serial, megapixels, work: megapixels }
    }

    /// The way of a run of the effects 1.., each with `per` its times (the
    /// card's, the processor's) a megapixel, and its times put down.
    fn draw(known: &mut Known, megapixels: f64, per: &[(f64, f64)]) -> Way {
        let run: Vec<Weight> = (1..).zip(per).map(|(serial, _)| once(serial, megapixels)).collect();
        let megabytes = megapixels * 8.0;
        let way = known.way(&run, megapixels, (megabytes, 0.0), true, 0.0625, true);
        if way != Way::Processor {
            let steps: Vec<f64> = per.iter().map(|(card, _)| card * megapixels).collect();
            let whole = steps.iter().sum::<f64>() + 0.3 + 0.12 * megabytes;
            known.took(&run, megabytes, whole, &steps);
        }
        if way != Way::Card {
            for (serial, (_, processor)) in (1..).zip(per) {
                known.costs.entry(serial).or_default().record(false, megapixels, *processor);
            }
        }
        way
    }

    /// A run the processor takes long over: no whole picture goes to the
    /// processor once it is known, and it is timed on a piece only, seldom.
    #[test]
    fn a_heavy_run_stays_on_the_card() {
        let mut known = Known::new();
        assert_eq!(draw(&mut known, 2.0, &[(0.1, 60.0), (0.2, 3.0)]), Way::CardAndTrial);
        let ways: Vec<Way> = (0..1000).map(|_| draw(&mut known, 2.0, &[(0.1, 60.0), (0.2, 3.0)])).collect();
        assert!(!ways.contains(&Way::Processor));
        let trials = ways.iter().filter(|&&w| w == Way::CardAndTrial).count();
        assert!((1..=21).contains(&trials), "{trials}");
    }

    /// One effect the processor is quick at goes there, for the carrying alone
    /// costs more; the card is tried again only when that is next to nothing
    /// beside the runs since. The same effect among others that are on the
    /// card goes with them.
    #[test]
    fn a_light_run_stays_on_the_processor() {
        let mut known = Known::new();
        for _ in 0..3 {
            draw(&mut known, 2.0, &[(0.1, 0.3)]);
        }
        let ways: Vec<Way> = (0..1000).map(|_| draw(&mut known, 2.0, &[(0.1, 0.3)])).collect();
        let cards = ways.iter().filter(|&&w| w != Way::Processor).count();
        assert!((3..=21).contains(&cards), "{cards}");
        for _ in 0..3 {
            draw(&mut known, 2.0, &[(0.1, 0.3), (0.1, 20.0)]);
        }
        assert_eq!(draw(&mut known, 2.0, &[(0.1, 0.3), (0.1, 20.0)]), Way::Card);
    }

    /// Where there is a long line for the card, a small picture somebody waits
    /// for is drawn here; one nobody waits for is not kept from it, nor is a
    /// large one; and a line not stood in for a while is forgotten.
    #[test]
    fn a_long_line_sends_small_pictures_to_the_processor() {
        let mut known = Known::new();
        known.costs.entry(1).or_default().record(false, 0.05, 20.0);
        (0..3).for_each(|_| known.costs.entry(1).or_default().record(true, 0.05, 0.1));
        let way = |known: &mut Known, megapixels: f64, waited: bool| known.way(&[once(1, megapixels)], megapixels, (megapixels * 8.0, 0.0), true, 1.0, waited);
        assert_eq!(way(&mut known, 0.05, true), Way::Card);
        (0..60).for_each(|_| known.stood(4.0));
        assert!((known.in_line() - 4.0).abs() < 0.2, "{}", known.in_line());
        assert_eq!(way(&mut known, 0.05, true), Way::Processor);
        assert_eq!(way(&mut known, 0.05, false), Way::Card);
        assert_eq!(way(&mut known, 2.0, true), Way::Card);
        known.line.1 = known.line.1.map(|seen| seen - std::time::Duration::from_secs(2));
        assert_eq!(way(&mut known, 0.05, true), Way::Card);
    }

    /// What carrying takes is learned from the runs, whatever their size.
    #[test]
    fn a_slow_bus_is_found_out() {
        let mut known = Known::new();
        for _ in 0..200 {
            known.took(&[once(1, 0.01)], 0.05, 0.9, &[0.1]);
            known.took(&[once(1, 2.0)], 16.0, 6.0, &[0.4]);
        }
        assert!((known.each - 0.8).abs() < 0.01, "{}", known.each);
        assert!((known.carry - 0.3).abs() < 0.01, "{}", known.carry);
        // One that slept says nothing; a card ten times as slow is heard.
        known.took(&[once(1, 2.0)], 16.0, 90.0, &[0.4]);
        assert!((known.carry - 0.3).abs() < 0.01);
        for _ in 0..200 {
            known.took(&[once(1, 2.0)], 16.0, 49.2, &[0.4]);
        }
        assert!((known.carry - 3.0).abs() < 0.1, "{}", known.carry);
    }

    /// What small pictures take the card, or one that filled the screen while the
    /// card was at something else, does not send those that fill the screen to
    /// the processor; a card that is the slower way time after time does.
    #[test]
    fn a_small_picture_says_nothing_of_a_large_one() {
        let mut known = Known::new();
        let way = |known: &mut Known, megapixels: f64| known.way(&[once(1, megapixels)], megapixels, (0.0, 0.0), true, 0.1, false);
        known.costs.entry(1).or_default().record(false, 0.13, 40.0);
        (0..40).for_each(|_| known.took(&[once(1, 0.001)], 0.0, 2.3, &[2.0]));
        assert_eq!(way(&mut known, 0.001), Way::Processor);
        assert_eq!(way(&mut known, 1.1), Way::Card);
        (0..3).for_each(|_| known.took(&[once(1, 1.1)], 0.0, 1.4, &[1.1]));
        known.took(&[once(1, 1.1)], 0.0, 900.0, &[899.0]);
        (0..40).for_each(|_| known.took(&[once(1, 0.001)], 0.0, 2.3, &[2.0]));
        assert_eq!(way(&mut known, 1.1), Way::Card);
        assert!(known.each < 1.0, "{}", known.each);
        (0..20).for_each(|_| known.took(&[once(1, 1.1)], 0.0, 90.0, &[89.0]));
        assert_eq!(way(&mut known, 1.1), Way::Processor);
    }

    /// One that is run over a part of the picture is weighed, and what it took kept,
    /// by the size of that part.
    #[test]
    fn a_step_over_a_part_is_weighed_by_that_part() {
        let mut known = Known::new();
        let run = [once(1, 2.0), Weight { serial: 2, megapixels: 0.05, work: 0.1 }];
        (0..3).for_each(|_| known.took(&run, 0.0, 1.5, &[1.0, 0.2]));
        for (serial, per) in [(1, 3.0), (2, 40.0)] {
            known.costs.entry(serial).or_default().record(false, run[serial as usize - 1].megapixels, per);
        }
        // Half a millisecond a megapixel over 2 of them, and 2 over a tenth of one; on
        // the processor 3 and 40.
        let near = |a: Option<f64>, b: f64| assert!((a.unwrap() - b).abs() < 0.02, "{a:?} for {b}");
        let (card, processor) = known.weighed(&run, 2.0, (0.0, 0.0), false, false);
        near(card, known.each + 1.0 + 0.2);
        near(processor, 6.0 + 4.0);
        // And over all of a large picture that one is not known yet.
        assert!(known.weighed(&[once(2, 2.0)], 2.0, (0.0, 0.0), false, false).0.is_none());
    }

    /// Not ready yet, the processor's; refused, the processor's for good.
    #[test]
    fn a_shader_is_waited_for_by_nobody() {
        let mut costs = Costs::default();
        let (say, answer) = std::sync::mpsc::channel();
        assert!(!costs.made_ready(|| answer));
        assert!(!costs.made_ready(|| unreachable!("asked once")));
        say.send(None).unwrap();
        assert!(costs.made_ready(|| unreachable!("asked once")) && costs.made_ready(|| unreachable!("asked once")));
        let mut refused = Costs::default();
        let (say, answer) = std::sync::mpsc::channel();
        say.send(Some("no".to_string())).unwrap();
        assert!(!refused.made_ready(|| answer) && refused.refused);
        let mut gone = Costs::default();
        assert!(!gone.made_ready(|| std::sync::mpsc::channel().1) && gone.refused);
    }
}
