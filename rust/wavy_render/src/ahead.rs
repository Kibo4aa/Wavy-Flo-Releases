//! Drawn ahead side by side, laid in their order.
//!
//! What moves is drawn at many moments of the shutter. A layer that takes long at that has its
//! moments shared out over the lanes (shutter.rs); but a film has dozens that take little --
//! a thin line, a few letters, a spray of dust -- each not worth calling the lanes for, and
//! one core drew them all, one after another, while the others looked on: half of the
//! time some frames took.
//!
//! What a layer draws at its moments asks nothing of what lies beneath it. Only laying it
//! does. So a pass has all of those drawn before it lays any: each lane takes the next, the
//! longest first. One laid as it is comes back as the mean of its moments, one that is
//! blended as their sums where that is enough (once.rs), else as the moments themselves, each
//! to be blended with what lies there; all of them only as large as what was drawn. Then the
//! pass lays them as it comes to them, to the bit as if it had drawn them there and then.
//!
//! One that turns out to take long is left to the pass after all, which shares out its moments.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Instant;

use tiny_skia::Pixmap;
use wavy_core::project::Scene;

use crate::once::{self, Summed};
use crate::places::Kept;
use crate::shutter::What;
use crate::{blend, card, lay, Renderer};

/// All but the longest of them have to take the pass so long, in ms, to be worth the lanes.
const WORTH: f64 = 0.8;
/// What a moment is taken to take that was never drawn yet.
const UNKNOWN: f64 = 0.1;
/// What was drawn may hold so many bytes until it is laid; the rest is drawn as it is laid.
const MOST: usize = 96 << 20;

/// Something the pass will lay the mean of moments of, at its place in the order.
pub(crate) struct Slot {
    pub at: usize,
    pub what: What,
    pub samples: usize,
    pub mode: blend::Mode,
}

struct Wanted {
    slot: Slot,
    /// Laid alone, in one piece; and those whose effects move something that shows.
    alone: bool,
    looks: Arc<[usize]>,
}

/// Cut out of a picture as large as the frame, and where it was; none, it was clear.
type Cut = Option<(Pixmap, [u32; 4])>;

pub(crate) enum Drawn {
    Mean(Cut),
    Summed(Option<Kept>),
    Moments(Vec<Cut>),
}

struct Came {
    /// None: it takes longer than one lane should be at it.
    drawn: Option<Drawn>,
    /// What it takes one lane, in ms.
    took: f64,
}

pub(crate) struct Ahead {
    wanted: Vec<Wanted>,
    size: (u32, u32),
    /// Longer than this none is to take one lane.
    dear: f64,
    places: bool,
    next: AtomicUsize,
    held: AtomicUsize,
    came: Vec<Mutex<Option<Came>>>,
}

fn cut(picture: &mut Pixmap, drawn: Option<[u32; 4]>) -> Cut {
    let b = drawn?;
    Some((lay::cut_box(picture, b)?, b))
}

impl Ahead {
    /// The next of them drawn, until there are none.
    pub(crate) fn draw(&self, me: &mut Renderer, s: &Scene, center: f64) {
        let mut canvas = me.clear_picture(self.size.0, self.size.1);
        let places = std::mem::replace(&mut me.places, self.places);
        while self.held.load(Ordering::Relaxed) < MOST && !me.stopped() && !me.gave_up {
            let k = self.next.fetch_add(1, Ordering::Relaxed);
            let Some(Wanted { slot, alone, looks, .. }) = self.wanted.get(k) else { break };
            let began = Instant::now();
            let mut dear = None;
            let drawn = if slot.mode == blend::NORMAL || !once::leaves(slot.mode) {
                let b = me.average_known(&mut canvas, s, &slot.what, slot.samples, center, blend::NORMAL, false, (*alone, looks.clone()), Some((self.dear, &mut dear)));
                Drawn::Mean(cut(&mut canvas, b.filter(|b| b[2] > b[0] && b[3] > b[1])))
            } else if Summed::of(slot.mode, slot.samples) != Summed::Each {
                Drawn::Summed(me.sums_ahead(&mut canvas, s, &slot.what, slot.samples, center, slot.mode, (*alone, looks.clone()), (self.dear, &mut dear)))
            } else {
                Drawn::Moments(me.moments_apart(&mut canvas, s, &slot.what, slot.samples, center, looks.clone(), (self.dear, &mut dear)))
            };
            if me.stopped() || me.gave_up {
                break;
            }
            let bytes = |cut: &Cut| cut.as_ref().map_or(0, |(own, _)| own.data().len());
            let came = match dear {
                Some(took) => Came { drawn: None, took },
                None => {
                    let held = match &drawn {
                        Drawn::Mean(cut) => bytes(cut),
                        Drawn::Summed(kept) => kept.as_ref().map_or(0, |kept| std::mem::size_of_val(&kept.sums[..])),
                        Drawn::Moments(each) => each.iter().map(bytes).sum(),
                    };
                    self.held.fetch_add(held, Ordering::Relaxed);
                    Came { drawn: Some(drawn), took: began.elapsed().as_secs_f64() * 1000.0 }
                }
            };
            *self.came[k].lock().unwrap_or_else(PoisonError::into_inner) = Some(came);
        }
        me.places = places;
        me.give_back(canvas, false);
    }

    /// What was drawn for this place in the order, at so many moments, to be laid; and how
    /// long that took.
    pub(crate) fn drawn_for(&self, at: usize, samples: usize) -> Option<(Drawn, f64)> {
        let k = self.wanted.iter().position(|wanted| wanted.slot.at == at && wanted.slot.samples == samples)?;
        let came = self.came[k].lock().unwrap_or_else(PoisonError::into_inner).take()?;
        Some((came.drawn?, came.took))
    }
}

impl Renderer {
    /// Those of these that are worth it drawn at once by the lanes, for the pass to lay.
    pub(crate) fn draw_ahead(&mut self, s: &Scene, slots: Vec<Slot>, center: f64, size: (u32, u32)) -> Option<Arc<Ahead>> {
        let tried = self.trying.is_some() || self.looking.is_some() || self.alone.is_some() || self.scouts.is_some();
        if slots.len() < 2 || tried || !self.may_take_lanes() || self.lanes_from.is_infinite() || card::usable().is_some() {
            return None;
        }
        let guess = |slot: &Slot| self.moments_took.get(&slot.what.name(s)).copied().unwrap_or(UNKNOWN) * slot.samples as f64;
        let mut slots: Vec<(Slot, f64)> = slots.into_iter().map(|slot| (guess(&slot), slot)).map(|(guess, slot)| (slot, guess)).collect();
        slots.retain(|&(_, guess)| guess < self.lanes_from);
        slots.sort_by(|a, b| b.1.total_cmp(&a.1));
        if slots.iter().skip(1).map(|slot| slot.1).sum::<f64>() < WORTH {
            return None;
        }
        let mut wanted = Vec::with_capacity(slots.len());
        for (slot, _) in slots {
            let (alone, looks) = self.as_averaged(s, &slot.what, center, slot.mode);
            wanted.push(Wanted { slot, alone, looks });
        }
        let came = wanted.iter().map(|_| Mutex::default()).collect();
        let ahead = Arc::new(Ahead { wanted, size, dear: self.lanes_from, places: self.places, next: AtomicUsize::new(0), held: AtomicUsize::new(0), came });
        self.beside(s, &What::Ahead(ahead.clone()), ahead.wanted.len(), size, center)?;
        for (wanted, came) in ahead.wanted.iter().zip(&ahead.came) {
            if let Some(came) = came.lock().unwrap_or_else(PoisonError::into_inner).as_ref() {
                self.moments_took.insert(wanted.slot.what.name(s), came.took / wanted.slot.samples as f64);
            }
        }
        Some(ahead)
    }

    /// What was drawn ahead laid in its place. The box it changed.
    pub(crate) fn lay_drawn(&mut self, canvas: &mut Pixmap, drawn: Drawn, samples: usize, mode: blend::Mode) -> Option<[u32; 4]> {
        #[cfg(test)]
        tests::LAID.with(|n| n.set(n.get() + 1));
        match drawn {
            Drawn::Mean(cut) if !once::leaves(mode) => {
                let mut flat = self.clear_picture(canvas.width(), canvas.height());
                let within = cut.map(|(own, b)| lay::put(&mut flat, &own, b[0] as i32, b[1] as i32));
                let changed = blend::lay_within(canvas, &mut flat, Some(within.unwrap_or([0; 4])), 1.0, mode, None);
                self.give_back(flat, false);
                changed
            }
            Drawn::Mean(cut) => cut.map(|(own, b)| lay::put(canvas, &own, b[0] as i32, b[1] as i32)),
            Drawn::Summed(kept) => kept.map(|kept| kept.lay(canvas, samples, mode)),
            Drawn::Moments(each) => self.sum_apart(canvas, each, samples, mode),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::sync::atomic::AtomicBool;

    use wavy_core::project::{slot, Layer};

    use super::*;
    use crate::follow_tests::{keyed, packs, set, shape, wear};

    thread_local! {
        /// How much this thread has laid that was drawn ahead.
        pub(super) static LAID: Cell<usize> = const { Cell::new(0) };
    }

    const WIDE: u32 = 800;
    const HIGH: u32 = 450;

    fn renderer(packs: &Arc<crate::packs::Packs>, lanes: bool) -> Renderer {
        let mut r = Renderer::new();
        r.set_packs(packs.clone());
        r.set_sample_lanes(lanes);
        r
    }

    fn goes(l: &mut Layer, at: usize, from: f64, to: f64) {
        l.motion_blur = true;
        l.p[at].keys.edit(|keys| {
            wavy_core::keys::set(keys, 0.0, from);
            wavy_core::keys::set(keys, 30.0, to);
        });
    }

    /// Small ones on the move among some that stand: a few plain ones together, others
    /// blended, coming in, through a matte that goes too or one that stands, turning in
    /// space, going out of the frame, and one that takes far longer than the others.
    fn crowd() -> Scene {
        let mut layers = Vec::new();
        for k in 0..24usize {
            let kind = ["rect", "star", "circle"][k % 3];
            let mut l = shape(&format!("one {k}"), kind, (60.0 + 31.0 * k as f64, 60.0 + 14.0 * k as f64), 24.0 + 5.0 * (k % 6) as f64, [(40 + 8 * k) as u8, 150, (230 - 8 * k) as u8, 220]);
            goes(&mut l, slot::POSITION_X, 35.0 * k as f64 - 60.0, 35.0 * k as f64 + 700.0);
            match k % 8 {
                0 => l.blend_mode = ["screen", "softLight", "add"][k / 8].into(),
                1 => l.blend_mode = ["multiply", "darken", "hardLight"][k / 8].into(),
                2 => goes(&mut l, slot::OPACITY, 0.0, 1.0),
                3 => l.track_matte_id = "goes".into(),
                4 => l.track_matte_id = "stands".into(),
                5 => {
                    l.three_d = true;
                    goes(&mut l, slot::ROTATION_Y, -80.0, 200.0);
                }
                6 => {
                    l.motion_blur = false;
                    l.blur = 2.0;
                }
                _ => {}
            }
            layers.push(l);
        }
        for k in 0..3 {
            let mut plain = shape(&format!("plain {k}"), "rect", (0.0, 200.0 + 60.0 * f64::from(k)), 30.0, [250, 90, 60, 255]);
            goes(&mut plain, slot::POSITION_X, 100.0, 900.0 - 200.0 * f64::from(k));
            layers.push(plain);
        }
        let mut long = shape("long", "star", (400.0, 225.0), 300.0, [90, 200, 120, 200]);
        wear(&mut long, "Zoom Blur");
        keyed(&mut long, "Zoom Blur/amount", 5.0, 60.0);
        goes(&mut long, slot::ROTATION, 0.0, 300.0);
        long.blend_mode = "overlay".into();
        layers.insert(9, long);
        let mut matte = shape("goes", "circle", (0.0, 160.0), 260.0, [255; 4]);
        goes(&mut matte, slot::POSITION_X, 0.0, 800.0);
        layers.push(matte);
        layers.push(shape("stands", "circle", (400.0, 200.0), 300.0, [255; 4]));
        layers.push(shape("ground", "rect", (400.0, 225.0), 900.0, [30, 34, 50, 255]));
        Scene { width: WIDE as i32, height: HIGH as i32, fps: 30, frames: 90, motion_blur: true, layers: layers.into_iter().map(Arc::new).collect(), ..Scene::default() }
    }

    /// Whatever is drawn ahead, the frame is what it is with each drawn as it is laid; and so
    /// it is where most turn out to take longer than they may, and are left to the pass.
    #[test]
    fn drawn_ahead_the_frame_is_the_same() {
        let Some(packs) = packs() else { return };
        if rayon::current_num_threads() < 2 || card::usable().is_some() {
            return;
        }
        let mut s = crowd();
        let (mut one, mut all, mut hardly) = (renderer(&packs, false), renderer(&packs, true), renderer(&packs, true));
        hardly.lanes_from = 0.4;
        let mut laid = [0; 2];
        let mut check = |s: &Scene, frame: f64| {
            let plainly = one.render(s, frame, WIDE, HIGH);
            for (r, laid) in [&mut all, &mut hardly].into_iter().zip(&mut laid) {
                let before = LAID.get();
                assert!(r.render(s, frame, WIDE, HIGH).data() == plainly.data(), "frame {frame}: not the same picture");
                *laid += LAID.get() - before;
            }
        };
        for frame in [4.0, 5.0, 6.0, 7.0, 7.0, 12.0, 20.0] {
            check(&s, frame);
        }
        // One of them dragged, the frame standing.
        for step in 0..3 {
            Arc::make_mut(&mut s.layers[0]).p[slot::POSITION_Y].base = 90.0 + 7.0 * f64::from(step);
            set(Arc::make_mut(&mut s.layers[9]), "Zoom Blur", "centerX", 40.0 + f64::from(step));
            check(&s, 12.0);
        }
        assert!(laid[0] > 60 && laid[1] < laid[0], "{laid:?} laid that were drawn ahead");
    }

    /// Given up on the way, at whatever moment that is, it leaves nothing behind that the
    /// next frame would show.
    #[test]
    fn given_up_it_leaves_nothing_behind() {
        let Some(packs) = packs() else { return };
        let s = crowd();
        let (mut all, mut never) = (renderer(&packs, true), renderer(&packs, false));
        let whole: Vec<Pixmap> = (0..4).map(|k| never.render(&s, 5.0 + f64::from(k), WIDE, HIGH)).collect();
        for turn in 0..32u32 {
            let stop = Arc::new(AtomicBool::new(false));
            all.set_stop(Some(stop.clone()));
            let after = std::time::Duration::from_micros(u64::from(turn) * 400);
            std::thread::scope(|scope| {
                scope.spawn(|| {
                    std::thread::sleep(after);
                    stop.store(true, Ordering::Relaxed);
                });
                all.render(&s, 20.0 + f64::from(turn), WIDE, HIGH);
            });
            all.set_stop(None);
            let k = turn as usize % whole.len();
            assert!(all.render(&s, 5.0 + k as f64, WIDE, HIGH).data() == whole[k].data(), "after giving up {turn}");
        }
    }

    /// Not worth it for one, nor for a few that take next to nothing.
    #[test]
    fn a_few_small_ones_are_not_worth_it() {
        let Some(packs) = packs() else { return };
        if rayon::current_num_threads() < 2 || card::usable().is_some() {
            return;
        }
        let mut s = crowd();
        s.layers.truncate(1);
        let mut r = renderer(&packs, true);
        for frame in 4..8 {
            r.render(&s, f64::from(frame), WIDE, HIGH);
        }
        assert_eq!(LAID.get(), 0);
    }
}
