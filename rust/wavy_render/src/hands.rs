//! A film drawn by the card and by the processor at once.
//!
//! Where a film plays, each lane draws a frame of its own and leaves to the card what that is
//! quicker at. With a strong one that is nearly all there is to do. The chip of a phone is
//! about as quick as the processor beside it, and whichever of the two draws, the other
//! stands idle most of the time: the lanes wait in line for the chip, or nobody asks it for
//! anything. So there some of the lanes leave nothing to the card and draw theirs by the
//! processor from beginning to end, beside the others. One frame looks like the other,
//! whoever drew it: proof.rs sees to that before the card draws at all. What pictures they
//! make for their layers each kind keeps for itself (keys.rs, `Shared`).
//!
//! Which of the two a device has is found out by proof.rs, which times them. With a card
//! several times as quick as the processor nothing is won by it: what one lane draws alone
//! takes as much of the processor as half a dozen frames that are left to the card.
//!
//! This is for what is watched while it is made. A movie that is written out has all its
//! frames from the same hand: the edge of an outline is not the same to the last bit, and
//! would come and go by turns in a picture that stands still.

use std::sync::atomic::{AtomicUsize, Ordering};

use crate::{card, machine, proof};

/// The frames that are being drawn just now by the lanes of a film: how many of them by the
/// processor alone, and how many with the card.
#[derive(Default)]
pub struct Hands {
    alone: AtomicUsize,
    beside: AtomicUsize,
}

/// So many lanes may draw without the card, whatever it is like: for a measurement
/// (`--alone`).
#[cfg(not(test))]
static ALONE: AtomicUsize = AtomicUsize::new(usize::MAX);
#[cfg(test)]
thread_local! {
    /// (A test's own. Told to all of them, the others that were drawing just then went over to
    /// another store of pictures, and one that counts how often its are made had one more.)
    static ALONE: AtomicUsize = const { AtomicUsize::new(usize::MAX) };
}

pub fn draw_alone(lanes: usize) {
    #[cfg(not(test))]
    ALONE.store(lanes, Ordering::Relaxed);
    #[cfg(test)]
    ALONE.with(|told| told.store(lanes, Ordering::Relaxed));
}

/// How many that was; `usize::MAX`, nobody said.
fn told() -> usize {
    #[cfg(not(test))]
    return ALONE.load(Ordering::Relaxed);
    #[cfg(test)]
    ALONE.with(|told| told.load(Ordering::Relaxed))
}

/// How many lanes draw a film without the card, beside those that draw it with the card; 0
/// where all of them do as one.
///
/// A lane without it keeps a fast core busy, one with it a third of one. So half of the fast
/// ones for the first, and twice as many of the others: there is no more to be had. (Eight
/// lanes, three of them alone, on a phone of four fast cores and four slow ones: a frame stood
/// in line for a core for up to a second, the longest took seven, and no more of them came
/// than from six lanes, where the longest took two and a half. The slow ones do not count: what
/// they add the memory they all read takes from the others.)
fn alone() -> usize {
    match told() {
        usize::MAX if card::helps() && proof::both() => machine::fast() / 2,
        usize::MAX => 0,
        told => told,
    }
}

/// Whether this thread draws without the card while others draw the same film with it.
pub(crate) fn apart() -> bool {
    alone() > 0 && card::usable().is_none()
}

/// How many frames are drawn at once where the playhead waits for each of them.
///
/// Where the processor alone draws, nothing else is wanted of it: a frame on every core.
/// (Ten to eight, a tenth more frames a second on a Mac's processor of ten; the window comes
/// before them. But on a phone's fast ones only: its slow ones have a third of their speed
/// and little memory of their own, and eight frames at once came slower there than four.)
/// With the card eight have as much on their way as it draws, and each more takes of its
/// memory. Where both draw: see `alone`.
pub fn lanes() -> usize {
    let cores = machine::cores();
    match (card::helps(), alone()) {
        (true, 0) => cores.saturating_sub(2).clamp(1, 8),
        (true, alone) => (machine::fast() + alone).clamp(2, 10),
        (false, _) if cfg!(target_os = "android") => machine::fast().clamp(1, 10),
        (false, _) => cores.clamp(1, 10),
    }
}

impl Hands {
    /// By whom the next frame of one of `lanes` is drawn: by this thread, as long as what
    /// comes back is held.
    ///
    /// Whoever is quicker at a frame that is drawn by itself is given one first: where there
    /// are only a few to draw, all of them.
    pub fn take(&self, lanes: usize) -> Hand<'_> {
        let first = proof::card_is_first();
        let alone = alone().min(lanes.saturating_sub(usize::from(first)));
        if alone == 0 {
            return Hand { of: None, alone: !card::enabled() };
        }
        let one_of = |hands: &AtomicUsize, most: usize| hands.fetch_update(Ordering::AcqRel, Ordering::Acquire, |now| (now < most).then_some(now + 1)).is_ok();
        let to_the_card = if first { one_of(&self.beside, lanes - alone) } else { !one_of(&self.alone, alone) };
        let hands = if to_the_card { &self.beside } else { &self.alone };
        // (Whoever comes second has all that is left over: that many there are, and no more.)
        if to_the_card != first {
            hands.fetch_add(1, Ordering::AcqRel);
        }
        card::draws(if to_the_card { card::Who::Beside } else { card::Who::Alone });
        Hand { of: Some(hands), alone: !to_the_card }
    }
}

/// A frame somebody has in hand.
pub struct Hand<'a> {
    /// Where it is counted.
    of: Option<&'a AtomicUsize>,
    alone: bool,
}

impl Hand<'_> {
    /// Whether nothing of it is left to the card.
    pub fn is_alone(&self) -> bool {
        self.alone
    }
}

impl Drop for Hand<'_> {
    fn drop(&mut self) {
        if let Some(of) = self.of {
            of.fetch_sub(1, Ordering::AcqRel);
            card::draws(card::Who::AsSet);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Eight lanes, three of them without the card: whoever is first, that many of either
    /// are at it once all of them are, and a lane that is done is followed by one of its
    /// kind. With fewer frames than that the first of them have them all.
    #[test]
    fn the_lanes_are_shared_out() {
        let _one = proof::ONE_AT_A_TIME.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        draw_alone(3);
        for first in [false, true] {
            proof::as_if_card_is_first(Some(first));
            let hands = Hands::default();
            let counts = || (hands.alone.load(Ordering::Relaxed), hands.beside.load(Ordering::Relaxed));
            let mut held: Vec<Hand> = (0..8).map(|_| hands.take(8)).collect();
            assert_eq!(counts(), (3, 5));
            for k in [0, 7, 3, 4, 2, 6, 5, 1] {
                let before = counts();
                held.remove(k);
                assert_ne!(counts(), before);
                held.insert(k, hands.take(8));
                assert_eq!(counts(), (3, 5), "whoever was done, the next is as he was");
            }
            held.clear();
            assert_eq!(counts(), (0, 0));
            let few: Vec<Hand> = (0..3).map(|_| hands.take(8)).collect();
            assert_eq!(counts(), if first { (0, 3) } else { (3, 0) });
            drop(few);
            // Only so many lanes: whoever is first is never without one.
            for (lanes, by_both) in [(3, if first { (2, 1) } else { (3, 0) }), (2, if first { (1, 1) } else { (2, 0) }), (1, if first { (0, 0) } else { (1, 0) })] {
                let all: Vec<Hand> = (0..lanes).map(|_| hands.take(lanes)).collect();
                assert_eq!(counts(), by_both, "{lanes} lanes, the card first: {first}");
                drop(all);
            }
        }
        proof::as_if_card_is_first(None);
        // None where nobody draws alone: nothing is counted then.
        draw_alone(0);
        let hands = Hands::default();
        let _one = hands.take(8);
        assert_eq!((hands.alone.load(Ordering::Relaxed), hands.beside.load(Ordering::Relaxed)), (0, 0));
        draw_alone(usize::MAX);
    }

    /// A lane that draws alone asks the card for nothing, one beside it does; and once it is
    /// done the thread draws as it is set again.
    #[test]
    fn a_lane_that_draws_alone_does() {
        let _one = proof::ONE_AT_A_TIME.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        draw_alone(1);
        proof::as_if_card_is_first(Some(true));
        let hands = Hands::default();
        let with = hands.take(2);
        assert!(card::leaves_to_it(true) && card::beside());
        // (On a thread of its own, as every lane is.)
        std::thread::scope(|all| {
            all.spawn(|| {
                assert!(card::leaves_to_it(true) && !card::beside());
                assert_eq!(told(), usize::MAX, "what a test sets is none of the others' business");
                draw_alone(1);
                let alone = hands.take(2);
                assert!(!card::leaves_to_it(true) && !card::beside());
                drop(alone);
                assert!(card::leaves_to_it(true) && !card::beside());
            });
        });
        assert!(card::beside(), "what one lane does is no other's business");
        drop(with);
        assert!(card::leaves_to_it(true) && !card::beside() && !card::leaves_to_it(false));
        proof::as_if_card_is_first(None);
        draw_alone(usize::MAX);
    }
}
