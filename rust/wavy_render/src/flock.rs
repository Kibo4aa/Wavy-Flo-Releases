//! What effects tell as outlines (sketch.rs), drawn on the graphics card: a flock's all at
//! once, in one picture that stays there (wavy_gpu's sketches.rs), where that is the
//! quicker way.
//!
//! Which it is, is measured, as for the effects (card.rs): what drawing outlines takes is
//! told by how many edges they have and how many pixels are worked on, and what so much
//! of either took the card and the processor of late is kept. The processor's work is
//! shared by all its cores, and there is always other work for them, so the card may take
//! somewhat longer than they would together. The slower way is timed again now and then:
//! the processor on one of a flock, the card once the flocks since make its time next to
//! nothing.

use std::sync::{Arc, Mutex, PoisonError};

use wavy_gpu::sketches::{Drawing, Drew};
use wavy_gpu::Still;

use crate::card;

/// How much there is to do for some drawings.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Work {
    edges: f64,
    pixels: f64,
}

impl Work {
    pub(crate) fn of(drawing: &Drawing) -> Work {
        Work { edges: drawing.edges() as f64, pixels: drawing.pixels() as f64 }
    }

    pub(crate) fn and(self, other: Work) -> Work {
        Work { edges: self.edges + other.edges, pixels: self.pixels + other.pixels }
    }

    /// In megapixels that would take the processor as long, and the card: which takes some
    /// time over a flock however small it is.
    fn here(self) -> f64 {
        (self.pixels + 12.0 * self.edges) / 1e6
    }
    fn there(self) -> f64 {
        (self.pixels + 10.0 * self.edges) / 1e6 + 0.2
    }
}

/// How a flock is drawn this time.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Goes {
    Here,
    There,
    /// On the card, but for one of them, to time the processor on.
    ThereButOne,
}

/// How much longer the card may take than all the cores together would.
const FOR_THE_CARD: f64 = 2.0;
/// Flocks the slower way is left alone for before it is timed again, and what that may
/// take, as a part of what was drawn since.
const LEFT_ALONE: u32 = 48;
const WORTH: f64 = 0.03;
/// So often in a row the card may fail before it is not asked any more.
const PATIENCE: u32 = 3;
/// Milliseconds a megapixel takes a processor of today, until this one is known.
const HERE: f64 = 4.0;

struct Known {
    /// Milliseconds a megapixel: one core, and the card.
    here: Option<f64>,
    there: Option<f64>,
    /// The flocks since the slower way was timed, and what they took.
    runs: u32,
    spent: f64,
    failed: u32,
}

static KNOWN: Mutex<Known> = Mutex::new(Known::new());

impl Known {
    const fn new() -> Known {
        Known { here: None, there: None, runs: 0, spent: 0.0, failed: 0 }
    }

    fn goes(&mut self, work: Work, cores: f64, learns: bool) -> Goes {
        let here = self.here.unwrap_or(HERE) * work.here() / cores.max(1.0);
        let Some(there) = self.there.map(|per| per * work.there()) else { return Goes::There };
        let quick = there <= FOR_THE_CARD * here;
        if !learns {
            return if quick { Goes::There } else { Goes::Here };
        }
        self.runs += 1;
        self.spent += if quick { there } else { here };
        let again = self.runs >= LEFT_ALONE && (quick || there <= WORTH * self.spent);
        if again {
            (self.runs, self.spent) = (0, 0.0);
        }
        match (quick, again) {
            (true, false) => Goes::There,
            (true, true) => Goes::ThereButOne,
            (false, false) => Goes::Here,
            (false, true) => Goes::There,
        }
    }

    fn took_here(&mut self, work: Work, ms: f64) {
        let per = ms / work.here().max(1e-6);
        self.here = Some(self.here.map_or(per, |was| was + (per.min(was * 4.0) - was) * 0.1));
    }

    /// (The card's clock runs on while it is at something else: what is less than was
    /// thought is taken for the most part, what is more a bit at a time.)
    fn took_there(&mut self, work: Work, drew: Drew) {
        self.failed = match drew {
            Drew::Not => self.failed + 1,
            Drew::Unasked => self.failed,
            Drew::In(_) | Drew::Untimed => 0,
        };
        let Drew::In(ms) = drew else { return };
        let per = ms / work.there().max(1e-6);
        self.there = Some(self.there.map_or(per, |was| if per <= was { was * 0.4 + per * 0.6 } else { was + (per.min(was * 2.0) - was) * 0.2 }));
    }
}

fn known() -> std::sync::MutexGuard<'static, Known> {
    KNOWN.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The card, where it can draw outlines by now: it is told to make itself ready for that the
/// first time this is asked.
pub(crate) fn there() -> Option<&'static wavy_gpu::Card> {
    let card = card::usable().filter(|card| !card.is_unknown() || card::always() || crate::proof::draws_outlines())?;
    (known().failed < PATIENCE && card.sketches(card::always())).then_some(card)
}

/// How so much is drawn now.
pub(crate) fn goes(work: Work) -> Goes {
    if card::always() {
        return Goes::There;
    }
    known().goes(work, rayon::current_num_threads() as f64, !crate::timing::untimed())
}

/// One was drawn here, by one core.
pub(crate) fn drew_here(work: Work, took: std::time::Duration) {
    if !crate::timing::untimed() {
        known().took_here(work, took.as_secs_f64() * 1000.0);
    }
}

/// Where on the card one of them lies.
pub(crate) struct There {
    pub(crate) picture: Arc<Still>,
    pub(crate) from: (u32, u32),
    pub(crate) size: (u32, u32),
}

/// All of these drawn on the card, had at once: where each of them lies there, none where
/// the card does not take it.
pub(crate) fn drawn_there(card: &wavy_gpu::Card, drawings: Vec<Drawing>) -> Vec<Option<There>> {
    let mut all = Vec::with_capacity(drawings.len());
    for part in wavy_gpu::sketches::parted(drawings) {
        #[cfg(test)]
        ASKED.with(|asked| asked.set(asked.get() + 1));
        let work = part.iter().map(Work::of).fold(Work::default(), Work::and);
        let asked = card.sketched(&part, Box::new(move |drew| known().took_there(work, drew)));
        match asked {
            Some((picture, places)) => all.extend(places.into_iter().zip(&part).map(|(from, drawing)| Some(There { picture: picture.clone(), from, size: drawing.size }))),
            None => all.extend(part.iter().map(|_| None)),
        }
    }
    all
}

#[cfg(test)]
thread_local! {
    /// The flocks asked for of the card; and whether none is drawn ahead, for the tests to
    /// compare.
    pub(crate) static ASKED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    pub(crate) static ONE_BY_ONE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

#[cfg(test)]
mod tests {
    use super::*;

    const FLOCK: Work = Work { edges: 1e6, pixels: 8e6 };

    /// So many flocks one after another, a megapixel taking so many milliseconds here and
    /// there: how each went.
    fn drawn(known: &mut Known, many: usize, (here, there): (f64, f64)) -> Vec<Goes> {
        let all = (0..many).map(|_| {
            let goes = known.goes(FLOCK, 8.0, true);
            if goes != Goes::Here {
                known.took_there(FLOCK, Drew::In(there * FLOCK.there()));
            }
            if goes != Goes::There {
                known.took_here(FLOCK, here * FLOCK.here());
            }
            goes
        });
        all.collect()
    }

    /// The card has it where it is quick, and the processor is timed on one of a flock now
    /// and then.
    #[test]
    fn a_quick_card_draws_the_flock() {
        let mut known = Known::new();
        let ways = drawn(&mut known, 1000, (4.0, 0.5));
        assert!(!ways.contains(&Goes::Here));
        assert!((15..=22).contains(&ways.iter().filter(|&&goes| goes == Goes::ThereButOne).count()));
    }

    /// One that is slow at it is asked seldom; and has it again when the processor turns
    /// out to be far slower yet.
    #[test]
    fn a_slow_card_is_asked_seldom() {
        let mut known = Known::new();
        let ways = drawn(&mut known, 1000, (4.0, 8.0));
        let asked = ways.iter().filter(|&&goes| goes == Goes::There).count();
        assert!((2..=10).contains(&asked), "{asked}");
        assert_eq!(drawn(&mut known, 100, (80.0, 8.0)).last(), Some(&Goes::There));
    }

    /// One that failed again and again is left alone.
    #[test]
    fn a_card_that_fails_is_given_up() {
        let mut known = Known::new();
        (0..PATIENCE - 1).for_each(|_| known.took_there(FLOCK, Drew::Not));
        // (No fault of the card's: the program was put aside.)
        (0..PATIENCE).for_each(|_| known.took_there(FLOCK, Drew::Unasked));
        assert_eq!(known.failed, PATIENCE - 1);
        known.took_there(FLOCK, Drew::In(1.0));
        assert_eq!(known.failed, 0);
        known.took_there(FLOCK, Drew::Untimed);
        assert!(known.failed == 0 && known.there.is_some());
        (0..PATIENCE).for_each(|_| known.took_there(FLOCK, Drew::Not));
        assert_eq!(known.failed, PATIENCE);
    }
}
