//! The pictures of a frame's layers made side by side.
//!
//! A frame is put together a layer at a time, each laid over those beneath it, and
//! only the rows of one effect were shared out between the cores. What is small is not
//! worth sharing: a hundred shapes with a blur and a glow each were made by one core, one after
//! another, and the rest stood by. Where the layers move it was no better. The lanes
//! that draw them, a moment of the shutter each (shutter.rs), all came to the first of them at
//! once; one made its picture, the others waited for that, and so at the next. Of ten
//! cores one and a half were at work, and every step of a drag waited for it.
//!
//! It is making the pictures that takes the time, not laying them, and none of them hangs
//! on another. So before anything is laid those that are to be made are made at once: each
//! lane takes the next layer, finds out whether its effects show in motion where that is to
//! be known, makes its picture as the pass would, and leaves it on the shelf (keys.rs).
//! One so heavy that all the others would be done long before it is made first, by all the
//! cores together. Then the pass goes on as ever, and finds them there.
//!
//! Which they are is told by the frame before (`Past`): what had to be made anew there will
//! have to be here, as the time goes on or as a slider is dragged, each by itself. So a
//! frame that has all its pictures already is held up by nothing, and of a drag that changes
//! one layer only that one is asked for. Where the guess is wrong the pass makes it, as it
//! always did: the picture is the same either way, and which is tried is only how long it takes.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use wavy_core::project::frame::Frames;
use wavy_core::project::Scene;

use crate::shutter::{Run, What};
use crate::{card, dress, host, keys, masks, matte_source, particles, raster, repeat, share, wanted, Renderer};

/// So often a picture is asked for that was there after all before it is left out.
const TRIED: u8 = 3;
/// What a picture nobody has made yet may take one thread, in ms.
const UNKNOWN: f32 = 1.5;
/// What finding out takes whether a layer's look moves, where it was looked at before.
const LOOKED_UP: f32 = 0.06;
/// From how much there is to be made (ms, one thread) the lanes are woken for it.
const WORTH: f32 = 1.5;
/// What of the cores there are is had of them, each at a layer of its own, and all of them at the rows of
/// one: slow ones among them, two threads to a core, a memory for all.
const EACH_ITS_OWN: f32 = 0.6;
const ALL_AT_ONE: f32 = 0.4;
/// What all of them at the rows of one lose, in ms, whatever it is: called for each of its
/// steps, and each time waited for till the last is done. As long as nobody has seen it.
const CALLED: f32 = 1.6;
/// For so many makings by all of them what one thread took is good to measure their gain by.
const GOOD_FOR: u8 = 12;

/// What making a layer's picture was like of late.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Past {
    /// How many more times it is taken to have to be made: as the time goes on, and at the
    /// frame that was drawn before.
    anew: [Option<u8>; 2],
    /// What that takes one thread, in ms; none, never yet.
    took: Option<f32>,
    /// How many times as fast all the cores were done with it, at its rows together; none,
    /// that was not seen of late.
    gain: Option<f32>,
    /// How many more times that may be measured by what one thread took.
    good: u8,
}

impl Past {
    /// It had to be made (`moved`: at another frame than the last), and took so long:
    /// `alone`, one thread; else all of them, at `pixels` pixels.
    pub(crate) fn made(&mut self, moved: bool, ms: f64, alone: bool, pixels: f64) {
        self.anew[usize::from(!moved)] = Some(TRIED);
        let shared = !alone && pixels >= share::WORK as f64;
        let mut ms = ms as f32;
        if shared {
            // What they gain on it is seen where what it takes one is known. (Looked at anew
            // now and then: that may have been a slow core.)
            self.gain = match self.took.filter(|_| self.good > 0) {
                Some(took) => {
                    let gain = (took / ms.max(1e-3)).clamp(0.25, all_at_one());
                    Some(self.gain.map_or(gain, |was| 0.5 * (was + gain)))
                }
                None => None,
            };
            self.good = self.good.saturating_sub(1);
            ms *= self.gain.unwrap_or_else(all_at_one);
        } else {
            self.good = GOOD_FOR;
        }
        // (A slow core takes several times as long as a fast one.)
        self.took = Some(self.took.map_or(ms, |took| if ms < took { 0.5 * (took + ms) } else { 0.8 * took + 0.2 * ms }));
    }

    /// What it takes one thread, and all of them at its rows together.
    fn costs(&self) -> Costs {
        let alone = self.took.unwrap_or(UNKNOWN);
        Costs { alone, by_all: self.gain.map_or(alone / all_at_one() + CALLED, |gain| alone / gain) }
    }

    /// It was asked for ahead, and there already.
    pub(crate) fn was_there(&mut self, moved: bool) {
        let left = &mut self.anew[usize::from(!moved)];
        *left = Some(left.unwrap_or(TRIED).saturating_sub(1));
    }

    /// Whether it is taken to have to be made: one not known is, where the time has gone on.
    fn is_wanted(&self, moved: bool) -> bool {
        self.anew[usize::from(!moved)].map_or(moved, |left| left > 0)
    }
}

/// What a picture takes, in ms.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Costs {
    alone: f32,
    by_all: f32,
}

/// How many times as fast all the cores are done with one large picture as one is.
fn all_at_one() -> f32 {
    (share::processors() as f32 * ALL_AT_ONE).max(1.0)
}

/// How many of the longest (they come first) are made first by all the cores at once, for
/// the whole to be done the soonest.
fn first_by_all(costs: &[Costs]) -> usize {
    let lanes = (share::processors() as f32 * EACH_ITS_OWN).max(1.0);
    let mut left: f32 = costs.iter().map(|c| c.alone).sum();
    let mut before = 0.0;
    let mut best = (f32::MAX, 0);
    for k in 0..=costs.len() {
        let next = costs.get(k).copied().unwrap_or(Costs { alone: 0.0, by_all: 0.0 });
        let whole = before + next.alone.max(left / lanes);
        if whole < best.0 {
            best = (whole, k);
        }
        // (No longer than the lanes' own share, it holds nobody up.)
        if next.alone <= left / lanes {
            break;
        }
        before += next.by_all;
        left -= next.alone;
    }
    best.1
}

/// What was found out of the layers of a pass, for as long as it is painted: by where
/// its Main lies.
pub(crate) struct Looks {
    scene: usize,
    center: f64,
    moves: HashMap<usize, bool>,
}

/// What came of making a layer's picture ahead.
#[derive(Clone, Copy, Default)]
pub(crate) struct Scout {
    /// There was no room to keep it.
    pub full: bool,
    /// It has one: made now, or there.
    pub asked: bool,
}

/// A layer whose picture is to be made; or only (not `made`) whether its look moves to be
/// found out.
#[derive(Clone, Copy)]
struct Wanted {
    i: usize,
    made: bool,
    /// At how many moments of the shutter the pass draws it, 0 where it is drawn as it is at the frame.
    samples: usize,
    /// Whether what its effects do shows in motion, where that is known.
    moves: Option<bool>,
    costs: Costs,
}

/// Those of a pass, the longest first: whoever comes makes the next.
pub(crate) struct Together {
    wanted: Vec<Wanted>,
    size: (u32, u32),
    /// The time the pass is drawn at, and whether what stands in it is blurred by what moves in it.
    frame: f64,
    blurs: bool,
    next: AtomicUsize,
    /// One was made that there was no room to keep: the rest are the pass's own to make.
    full: AtomicBool,
    /// Whether what their effects do shows in motion, as far as that was asked.
    looks: Mutex<HashMap<usize, bool>>,
}

impl Together {
    fn left(&self) -> usize {
        self.wanted.len().saturating_sub(self.next.load(Ordering::Relaxed))
    }

    /// The next of them made, as many as `most`, and nothing laid.
    pub(crate) fn make(&self, me: &mut Renderer, s: &Scene, center: f64, most: usize) {
        let outer = (me.motion_blur, me.moments.clone(), me.looks.clone());
        let mut nowhere = me.clear_picture(self.size.0, self.size.1);
        for _ in 0..most {
            if me.stopped() || self.full.load(Ordering::Relaxed) {
                break;
            }
            let Some(wanted) = self.wanted.get(self.next.fetch_add(1, Ordering::Relaxed)) else { break };
            // One that shows in motion is another at each moment, and made there.
            if wanted.samples > 0 {
                let moves = wanted.moves.unwrap_or_else(|| me.look_moves(s, wanted.i, center));
                self.looks.lock().unwrap_or_else(PoisonError::into_inner).insert(wanted.i, moves);
                if moves || !wanted.made {
                    continue;
                }
            }
            let at = match wanted.samples {
                0 => {
                    me.moments = outer.1.clone();
                    self.frame
                }
                samples => {
                    let moments: Vec<f64> = (0..samples).map(|k| s.shutter_moment(center, k, samples)).collect();
                    let first = moments[0];
                    me.moments = Some(Arc::new(wanted::Moments::new(moments)));
                    first
                }
            };
            me.looks = Arc::default();
            me.motion_blur = self.blurs && wanted.samples == 0;
            me.scouts = Some(Scout::default());
            me.paint(&mut nowhere, s, at, Some(wanted.i), center);
            let Some(came) = me.scouts.take() else { continue };
            if came.full {
                self.full.store(true, Ordering::Relaxed);
            }
            if !came.asked {
                // (Nothing of it shows, or it is drawn without one.)
                me.rasters.shelf().memory(|m| m.past(&s.layers[wanted.i].id).was_there(me.moved));
            }
        }
        (me.motion_blur, me.moments, me.looks) = outer;
        debug_assert!(crate::lay::drawn_box(&nowhere).is_none(), "something was laid by who only makes the pictures");
        me.give_back(nowhere, false);
    }
}

/// How a pass is drawn.
pub(crate) struct Pass<'a> {
    pub order: &'a [usize],
    /// Where it begins in that: what lies beneath is hidden.
    pub first: usize,
    /// The layers drawn at moments of the shutter, in runs and all of them.
    pub runs: &'a HashMap<usize, Run>,
    pub moving: &'a [usize],
    pub frame: f64,
    pub center: f64,
    pub size: (u32, u32),
}

impl Renderer {
    /// The pictures this pass is taken to have to make made at once, before any is laid.
    /// `shown`: whether it draws a layer by itself at all.
    pub(crate) fn make_together(&mut self, s: &Scene, frames: &Frames, pass: &Pass, shown: &dyn Fn(usize) -> bool) {
        if !self.may_take_lanes() || self.quick || self.trying.is_some() || self.looking.is_some() || self.alone.is_some() || card::usable().is_some() {
            return;
        }
        let mut wanted = self.wanted_of(s, frames, pass, shown);
        let all: f32 = wanted.iter().map(|w| w.costs.alone).sum();
        // (One alone is made where it is wanted, by all the cores; unless that is where the lanes
        // would wait for the one that makes it.)
        if all < WORTH || wanted.len() < 2 && wanted.iter().all(|w| w.samples == 0) {
            return;
        }
        wanted.sort_by(|a, b| b.costs.alone.total_cmp(&a.costs.alone));
        let costs: Vec<Costs> = wanted.iter().map(|w| w.costs).collect();
        let by_all = if wanted.len() == 1 { 1 } else { first_by_all(&costs) };
        let together = Arc::new(Together { wanted, size: pass.size, frame: pass.frame, blurs: self.motion_blur, next: AtomicUsize::new(0), full: AtomicBool::new(false), looks: Mutex::default() });
        together.make(self, s, pass.center, by_all);
        let left = together.left();
        if left > 1 && !together.full.load(Ordering::Relaxed) && !self.stopped() {
            self.beside(s, &What::Together(together.clone()), left, pass.size, pass.center);
        }
        if !self.stopped() {
            let looks = std::mem::take(&mut *together.looks.lock().unwrap_or_else(PoisonError::into_inner));
            self.looks_found.push(Looks { scene: std::ptr::from_ref(s) as usize, center: pass.center, moves: looks });
        }
    }

    /// Whether what the effects of layer `i` do shows in motion, where the pass being
    /// painted has had that found out.
    pub(crate) fn look_found(&self, s: &Scene, i: usize, center: f64) -> Option<bool> {
        let looks = self.looks_found.last().filter(|looks| looks.scene == std::ptr::from_ref(s) as usize && looks.center == center)?;
        looks.moves.get(&i).copied()
    }

    /// Which these are, where the pass draws them through a picture that is kept.
    fn wanted_of(&mut self, s: &Scene, frames: &Frames, pass: &Pass, shown: &dyn Fn(usize) -> bool) -> Vec<Wanted> {
        let hosts = host::host_effects();
        let packs = self.packs.clone();
        let (moved, center) = (self.moved, pass.center);
        let mut found: Vec<(usize, Option<usize>)> = Vec::new();
        for &i in &pass.order[pass.first.min(pass.order.len())..] {
            let l = &s.layers[i];
            if !shown(i) || !l.visible || l.casts_only() || center < l.start || center >= l.start + l.duration {
                continue;
            }
            let matte = matte_source(s, i);
            found.push((i, matte));
            // (Its matte may be another's as well.)
            if let Some(m) = matte.filter(|&m| !found.iter().any(|f| f.0 == m)) {
                found.push((m, Some(i)));
            }
        }
        let kept = |me: &Renderer, i: usize| {
            let l = &s.layers[i];
            let own = match l.kind.as_bytes() {
                b"rect" | b"circle" | b"shape" | b"star" | b"polygon" | b"fill" | b"text" | b"image" => true,
                b"video" => me.interactive,
                _ => false,
            };
            own && (raster::needs_raster(l, !l.three_d, &packs) || masks::has_feathered(l))
                && !repeat::makes_a_field(l)
                && l.repeater_only.is_none()
                && !me.may_tell(l)
                && !particles::emits(l)
                && !dress::uses_texture(l)
                && !packs.asks_host(l)
                && !hosts.as_deref().is_some_and(|h| host::hosted(h, l).next().is_some())
        };
        // (Of those that move, whether their effects do as well is to be known besides.)
        let varies = |me: &Renderer, i: usize| {
            let l = &s.layers[i];
            l.motion_blur && !matches!(l.kind.as_bytes(), b"group" | b"effect" | b"model") && !repeat::makes_a_field(l) && !me.may_tell(l) && keys::chain_may_vary(l, &packs, false)
        };
        found.retain(|&(i, _)| kept(self, i) || pass.moving.contains(&i) && varies(self, i));
        if found.is_empty() {
            return Vec::new();
        }
        let pasts: Vec<Past> = self.rasters.shelf().memory(|m| found.iter().map(|f| m.pasts.get(&s.layers[f.0].id).copied().unwrap_or_default()).collect());
        let (width, height) = pass.size;
        let mut wanted = Vec::new();
        for ((i, other), past) in found.into_iter().zip(pasts) {
            let (made, may_move) = (past.is_wanted(moved) && kept(self, i), pass.moving.contains(&i) && varies(self, i));
            if !made && !may_move {
                continue;
            }
            let samples = if !pass.moving.contains(&i) {
                0
            } else if let Some(run) = pass.runs.values().find(|run| run.layers.contains(&i)) {
                run.samples
            } else {
                // One and its matte both on the move are drawn at the same moments.
                let own = self.moments_of(s, frames, i, center, width, height);
                let others = other.filter(|o| own > 0 && pass.moving.contains(o)).map_or(0, |o| self.moments_of(s, frames, o, center, width, height));
                own.max(others)
            };
            let moves = if may_move { self.found_lately.as_ref().and_then(|looks| looks.lately(&s.layers[i].id, center)) } else { Some(false) };
            wanted.push(Wanted { i, made, samples, moves, costs: if made { past.costs() } else { Costs { alone: LOOKED_UP, by_all: LOOKED_UP } } });
        }
        wanted
    }
}

#[cfg(test)]
mod tests {
    use tiny_skia::Pixmap;
    use wavy_core::project::{slot, Layer};

    use super::*;
    use crate::follow_tests::{keyed, packs, set, shape, wear};

    const WIDE: u32 = 800;
    const HIGH: u32 = 450;

    fn renderer(packs: &Arc<crate::packs::Packs>, lanes: bool) -> Renderer {
        let mut r = Renderer::new();
        r.set_packs(packs.clone());
        r.set_sample_lanes(lanes);
        r
    }

    /// Shapes that stand and shapes that go, most of them made anew at every frame: by a
    /// setting that moves, by one whose movement shows, by a glow alone, through a matte,
    /// showing another layer; and some that stay as they are.
    fn busy() -> Scene {
        let mut layers: Vec<Arc<Layer>> = Vec::new();
        for k in 0..14 {
            let kind = ["rect", "star", "circle"][k % 3];
            let mut l = shape(&format!("one {k}"), kind, (60.0 + 52.0 * k as f64, 90.0 + 21.0 * k as f64), 90.0, [(40 + 15 * k) as u8, 120, (230 - 12 * k) as u8, 220]);
            if k % 2 == 1 {
                l.motion_blur = true;
                l.p[slot::POSITION_X].keys.edit(|keys| {
                    wavy_core::keys::set(keys, 0.0, 40.0 * k as f64);
                    wavy_core::keys::set(keys, 30.0, 40.0 * k as f64 + 900.0);
                });
            }
            match k % 7 {
                0 | 1 => {
                    wear(&mut l, "Tint");
                    wear(&mut l, "Zoom Blur");
                    keyed(&mut l, "Tint/amount", 0.0, 90.0);
                    set(&mut l, "Zoom Blur", "amount", 8.0);
                }
                2 | 3 => {
                    wear(&mut l, "Twirl");
                    keyed(&mut l, "Twirl/angle", 0.0, 400.0);
                }
                4 => l.glow = 9.0,
                5 => {
                    l.p[slot::SHAPE_WIDTH].keys.edit(|keys| {
                        wavy_core::keys::set(keys, 0.0, 50.0);
                        wavy_core::keys::set(keys, 30.0, 200.0);
                    });
                    l.glow = 6.0;
                    l.blend_mode = "screen".into();
                }
                _ => l.blur = 3.0,
            }
            layers.push(Arc::new(l));
        }
        let at = layers.len();
        layers[2] = Arc::new(Layer { track_matte_id: "matte".into(), ..(*layers[2]).clone() });
        layers[3] = Arc::new(Layer { track_matte_id: "matte".into(), ..(*layers[3]).clone() });
        let mut matte = shape("matte", "circle", (200.0, 160.0), 150.0, [255; 4]);
        wear(&mut matte, "Zoom Blur");
        keyed(&mut matte, "Zoom Blur/amount", 2.0, 20.0);
        layers.insert(at, Arc::new(matte));
        let mut shows = shape("shows", "rect", (600.0, 120.0), 160.0, [90, 90, 90, 255]);
        wear(&mut shows, "matteFromLayer");
        set(&mut shows, "matteFromLayer", "source", 1.0);
        layers.push(Arc::new(shows));
        layers.push(Arc::new(shape("ground", "rect", (400.0, 225.0), 900.0, [30, 34, 50, 255])));
        Scene { width: WIDE as i32, height: HIGH as i32, fps: 30, frames: 90, motion_blur: true, layers, ..Scene::default() }
    }

    fn made(r: &Renderer) -> (usize, usize) {
        r.rasters.shelf().memory(|m| m.made_to_keep)
    }

    /// The frame is the same, and no picture is made that would not have been, nor twice.
    #[test]
    fn made_at_once_they_are_the_same_and_as_many() {
        let Some(packs) = packs() else { return };
        if rayon::current_num_threads() < 2 || card::usable().is_some() {
            return;
        }
        let mut s = busy();
        let (mut one, mut all) = (renderer(&packs, false), renderer(&packs, true));
        let mut check = |s: &Scene, frame: f64, what: &str| {
            let (a, b) = (one.render(s, frame, WIDE, HIGH), all.render(s, frame, WIDE, HIGH));
            assert!(a.data() == b.data(), "{what} {frame}: not the same picture");
        };
        for frame in [4.0, 5.0, 6.0, 7.0, 7.0, 12.0] {
            check(&s, frame, "frame");
        }
        // One of them dragged, the frame standing: only that is made again.
        for step in 0..4 {
            set(Arc::make_mut(&mut s.layers[0]), "Zoom Blur", "amount", 9.0 + f64::from(step));
            check(&s, 12.0, "a step at");
        }
        let (alone, (together, ahead)) = (made(&one).0, made(&all));
        assert!(ahead > together / 3, "{ahead} of {together} made ahead");
        assert_eq!(together, alone, "as many as without");
    }

    /// Given up on the way, at whatever moment that is, it leaves nothing behind that the
    /// next frame would show.
    #[test]
    fn given_up_it_leaves_nothing_behind() {
        let Some(packs) = packs() else { return };
        let s = busy();
        let mut all = renderer(&packs, true);
        let mut never = renderer(&packs, false);
        let whole: Vec<Pixmap> = (0..4).map(|k| never.render(&s, 5.0 + f64::from(k), WIDE, HIGH)).collect();
        for turn in 0..24u32 {
            let stop = Arc::new(AtomicBool::new(false));
            all.set_stop(Some(stop.clone()));
            let after = std::time::Duration::from_micros(u64::from(turn) * 700);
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

    /// A layer is asked for ahead as long as it has to be made, by itself as the time goes on
    /// and as it is changed; and not much longer.
    #[test]
    fn what_had_to_be_made_is_asked_for() {
        let mut past = Past::default();
        assert!(past.is_wanted(true) && !past.is_wanted(false));
        past.made(false, 4.0, true, 1e6);
        assert!(past.is_wanted(false) && past.is_wanted(true));
        for _ in 0..TRIED {
            assert!(past.is_wanted(true));
            past.was_there(true);
        }
        assert!(!past.is_wanted(true) && past.is_wanted(false));
        past.made(true, 4.0, true, 1e6);
        assert!(past.is_wanted(true));
        assert_eq!(past.took, Some(4.0));
        // What all of them were done with together takes one alone longer: not of a small one.
        let (mut large, mut small) = (Past::default(), Past::default());
        large.made(true, 4.0, false, 1e6);
        small.made(true, 4.0, false, 100.0);
        assert_eq!((large.took, small.took), (Some(4.0 * all_at_one()), Some(4.0)));
    }

    /// What all the cores gain at a picture is what they were seen to gain, for a while; not
    /// more than they can.
    #[test]
    fn what_they_gain_is_learnt() {
        let mut past = Past::default();
        let alone = |past: &Past| past.costs().alone;
        assert_eq!(past.costs().alone, UNKNOWN);
        past.made(true, 6.0, true, 1e6);
        assert_eq!((alone(&past), past.costs().by_all), (6.0, 6.0 / all_at_one() + CALLED));
        past.made(true, 5.0, false, 1e6);
        // (Two processors are taken to gain nothing by it: what both took is what it takes one, by that,
        // and goes half into what was known of it.)
        let gain = 1.2_f32.min(all_at_one());
        let took = if gain < 1.2 { 0.5 * (6.0 + 5.0 * gain) } else { 6.0 };
        assert!((alone(&past) - took).abs() < 1e-3, "{past:?}");
        assert!((past.costs().by_all - took / gain).abs() < 1e-3, "{past:?}");
        for _ in 0..GOOD_FOR {
            past.made(true, 5.0, false, 1e6);
        }
        assert_eq!(past.gain, None, "looked at anew");
        // Seen on a slow core it is no gain beyond what there is of cores.
        past.made(true, 1000.0, true, 1e6);
        past.made(true, 1.0, false, 1e6);
        assert!(past.gain.is_some_and(|gain| gain <= all_at_one()));
    }

    /// The heavy ones come first, by all the cores together; not where they hold nobody up.
    #[test]
    fn the_heavy_ones_are_shared() {
        let of = |alone: f32| Costs { alone, by_all: alone / all_at_one() };
        assert_eq!(first_by_all(&[]), 0);
        assert_eq!(first_by_all(&[of(1.0); 100]), 0);
        // (Four cores are done sooner with two heavy ones by each having its own.)
        if share::processors() >= 6 {
            let mut costs = vec![of(1.0); 12];
            costs[0] = of(200.0);
            assert_eq!(first_by_all(&costs), 1);
            costs[1] = of(150.0);
            assert_eq!(first_by_all(&costs), 2);
            // Nor one that they were seen to gain nothing on.
            costs[0].by_all = 200.0;
            costs[1].by_all = 150.0;
            assert_eq!(first_by_all(&costs), 0);
        }
    }
}
