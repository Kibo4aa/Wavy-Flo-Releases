//! What the program does so that no effect has to: any effect -- the
//! program's own, a pack's, a plug-in's of someone else -- is run again only
//! where something it was given has changed, and none of them says how.
//!
//! * What an effect asked for while it ran (its own layer at another moment,
//!   another layer's picture) is noted, and with it what those pictures were
//!   made of. The next frame looks at whether any of that is otherwise; where
//!   none is, the picture made then is the picture now. Before this, an
//!   effect that could ask was run afresh for every step of a drag.
//! * The chain of a layer's effects is named link by link: `chain` gives what
//!   the picture is made of as it reaches each effect. While an effect's
//!   settings are being changed, the picture as it reaches that effect is
//!   kept, so a slider costs its own effect and those after it, not the ones
//!   before.
//! * The picture a layer was last drawn through is known by the layer
//!   (`Last`), so a drag's step has one to lay at once, whole and sharp,
//!   while the one it should have is made beside it.
//!
//! All of it is by content: a picture found this way is byte for byte the one
//! that would have been made.

use std::collections::hash_map::DefaultHasher;
use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock, PoisonError, Weak};
use std::time::Instant;

use wavy_core::project::frame::{has_text_expressions, Frames};
use wavy_core::project::roster::Roster;
use wavy_core::project::{settings, Layer, Scene, Wtf8};
use wavy_gpu::Still;

use crate::host::HostEffects;
use crate::keys::{self, Framing, Shelf};
use crate::lights::Silhouette;
use crate::packs::Packs;
use crate::pixels::{Image, Store};
use crate::raster::Rect;
use crate::{names, Footage};

/// Something an effect asked for while it ran.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Asked {
    /// Its own layer at a frame of it (the bits of it), as it reaches the
    /// effect named.
    At { frame: u64, before: String },
    /// Another layer's picture, by its id: where it lies, or stretched.
    Layer { id: String, stretched: bool },
}

/// The picture as it reaches one of a layer's effects.
pub(crate) struct Stage {
    pub key: u64,
    /// The effect's place in the order.
    pub at: usize,
    /// The grades already in it (packs::grade_leading_eight_bit).
    pub graded: Vec<String>,
    pub image: Image,
}

impl Stage {
    fn bytes(&self) -> usize {
        match &self.image.store {
            Store::Bytes(b) => b.len(),
            Store::Floats(f) => f.len() * 4,
        }
    }
}

/// The picture a layer was last drawn through, and where it lies in the
/// layer's space.
#[derive(Clone)]
pub(crate) struct Last {
    pub picture: Arc<Still>,
    pub logical: Rect,
    pub scale: f64,
}

struct LastKept {
    /// The Main's frame it is of.
    frame: u64,
    picture: Weak<Still>,
    /// Held here where it is kept nowhere else (it has no key).
    held: Option<Arc<Still>>,
    logical: Rect,
    scale: f64,
    /// Only a part of the layer, cut to what the frame shows.
    clipped: bool,
}

/// What was learnt of late, and what before that: as much of the one as `MOST`
/// takes the place of the other. What a film asks for again and again stays so,
/// and nothing goes that was asked for just now -- where a list emptied when it
/// is full has all of it learnt anew.
struct Lately<V, const MOST: usize> {
    now: HashMap<u64, V>,
    before: HashMap<u64, V>,
}

impl<V, const MOST: usize> Default for Lately<V, MOST> {
    fn default() -> Self {
        Lately { now: HashMap::new(), before: HashMap::new() }
    }
}

impl<V: Clone, const MOST: usize> Lately<V, MOST> {
    fn get(&mut self, key: u64) -> Option<V> {
        if let Some(known) = self.now.get(&key) {
            return Some(known.clone());
        }
        let known = self.before.remove(&key)?;
        self.put(key, known.clone());
        Some(known)
    }

    fn put(&mut self, key: u64, known: V) {
        if self.now.len() >= MOST {
            self.before = std::mem::take(&mut self.now);
        }
        self.now.insert(key, known);
    }
}

/// The picture a layer is drawn through at a moment, wherever it goes: what it is kept
/// under, where it lies in the layer's space and how much larger than that it is.
pub(crate) type Face = (u64, Rect, f64);

/// What is known besides the pictures, kept with them (keys::Store).
#[derive(Default)]
pub(crate) struct Memory {
    asked: Lately<Arc<Vec<Asked>>, ASKED>,
    /// What reaches an effect, by what it is made of, that takes less to make than to keep.
    light: Lately<bool, MANY>,
    /// The pictures each layer was drawn through last (0, and 2 as the camera's lens leaves
    /// that), at which frame, and whether it was another than at the one before.
    drawn_last: HashMap<(Wtf8, u8), (u64, f64, bool)>,
    /// What making each layer's picture was like of late (together.rs), and which frame
    /// was begun last.
    pub pasts: HashMap<Wtf8, crate::together::Past>,
    pub last_begun: Option<u64>,
    /// How many pictures were made of no more than shows of them, and that none is to be.
    #[cfg(test)]
    pub in_parts: usize,
    #[cfg(test)]
    pub never_in_parts: bool,
    /// How many pictures were made to be kept, by whoever it was, and how many of them
    /// before the pass came to them.
    #[cfg(test)]
    pub made_to_keep: (usize, usize),
    /// What each layer's picture was made of last, as it reached each of its
    /// effects, and each effect by itself.
    chains: HashMap<Wtf8, (Vec<Option<u64>>, Vec<Option<u64>>)>,
    /// The room last given round each layer for what its effects reach.
    rooms: HashMap<(Wtf8, u8), f64>,
    /// How wide each layer's own blur was the last time, and whether it is that which a
    /// drag changes.
    blurs: HashMap<Wtf8, (f64, bool)>,
    /// Whether what a layer's effects do shows while the shutter is open
    /// (shutter.rs), by all that decides it.
    looks: Lately<bool, LOOKS>,
    /// What a Repeater's copies are drawn through at moments of their own (field.rs),
    /// by all that decides it.
    faces: Lately<Option<Face>, FACES>,
    /// What effects tell that they draw (sketch.rs), by all that decides it.
    pub sketches: crate::sketch::Kept,
    /// What layers drew before their effects, of late (`drawn_before`).
    drawn: HashSet<u64>,
    /// What layers throw their shadows with, and what it holds: cut out once for
    /// every moment, frame and lane it is the same at. None where there is
    /// nothing of it.
    silhouettes: HashMap<u64, Option<Silhouette>>,
    silhouette_bytes: usize,
    /// Those as fine as they are seen (shade.rs), the latest last.
    thrown: Vec<(u64, Option<Silhouette>)>,
    /// The box there is something in of what throws one (none: nothing at all), by
    /// the name of its shape.
    thrown_boxes: HashMap<u64, Option<Rect>>,
    /// The latest last.
    stages: Vec<KeptStage>,
    last: HashMap<(Wtf8, u8), LastKept>,
}

/// One of a layer's: when it was last run on from, and whether that is of a film
/// that plays.
struct KeptStage {
    layer: Wtf8,
    stage: Arc<Stage>,
    used: Instant,
    plays: bool,
}

/// Milliseconds the effects before one being changed must take for the
/// picture they make to be worth keeping.
pub(crate) const WORTH_KEEPING: f64 = 4.0;
/// Bytes copied in a millisecond, at half the pace of a slow computer's memory.
const COPIED: f64 = 4e6;
/// Seconds a stage nobody runs on from is kept while a film plays.
const STAYS: f32 = 2.0;
#[cfg(test)]
thread_local! {
    /// Every stage is worth keeping, however quickly it is made.
    pub(crate) static KEEP_ALL: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Told apart from what a chain with no effect in it comes to.
const DRAWING: u64 = 0x6472_6177_696e_67;
/// The same of what is drawn frame after frame.
pub(crate) const DRAWN: u64 = 0x6472_6177_6e;

/// So many chains and last pictures are remembered; past that, all are let go
/// and learnt again.
const MANY: usize = 4096;
/// Looks and asks remembered of late, and as many of before. There is one of the
/// first for each layer and frame whose effects move, each of which takes several
/// small pictures to find out: all those of a long film, at some twenty bytes.
const LOOKS: usize = 1 << 17;
const ASKED: usize = 1 << 13;
const FACES: usize = 1 << 14;
/// The most the silhouettes kept may hold: more than the lamps of a scene ask
/// for, a map being 512 pixels across at most.
const SILHOUETTES: usize = 32 << 20;
/// The same of those as fine as they are seen: a frame's worth of the moments of
/// one that moves, and those that stand still beside it.
const THROWN: usize = 64 << 20;
/// Told apart from the drawing it is cut out of.
const SHADOW: u64 = 0x7368_6164_6f77;

impl Memory {
    pub fn asked(&mut self, key: u64) -> Option<Arc<Vec<Asked>>> {
        self.asked.get(key)
    }

    /// Whether a layer drew just this before its effects not long ago: worth
    /// keeping then, as what moves by itself is not.
    pub fn drawn_before(&mut self, key: u64) -> bool {
        if self.drawn.len() >= MANY {
            self.drawn.clear();
        }
        !self.drawn.insert(key)
    }

    /// What making the picture of `layer` was like of late.
    pub fn past(&mut self, layer: &Wtf8) -> &mut crate::together::Past {
        if self.pasts.len() >= MANY && !self.pasts.contains_key(layer) {
            self.pasts.clear();
        }
        self.pasts.entry(layer.clone()).or_default()
    }

    pub fn silhouette(&self, key: u64) -> Option<Option<Silhouette>> {
        self.silhouettes.get(&key).cloned()
    }

    /// One made, kept from the second time on: that of a layer that moves in
    /// itself is another at every moment.
    pub fn cut_out(&mut self, key: u64, made: &Option<Silhouette>) {
        if !self.drawn_before(keys::mixed(key, SHADOW)) {
            return;
        }
        let bytes = made.as_ref().map_or(0, |s| s.map.len());
        if self.silhouette_bytes + bytes > SILHOUETTES || self.silhouettes.len() >= MANY {
            self.silhouettes.clear();
            self.silhouette_bytes = 0;
        }
        if self.silhouettes.insert(key, made.clone()).is_none() {
            self.silhouette_bytes += bytes;
        }
    }

    /// One as fine as it is seen, found again: by the other layers it falls on, at
    /// the same moment, though it be another at the next.
    pub fn thrown(&mut self, key: u64) -> Option<Option<Silhouette>> {
        let at = self.thrown.iter().rposition(|(k, _)| *k == key)?;
        let found = self.thrown.remove(at);
        let made = found.1.clone();
        self.thrown.push(found);
        Some(made)
    }

    pub fn thrown_box(&self, key: u64) -> Option<Option<Rect>> {
        self.thrown_boxes.get(&key).copied()
    }

    pub fn put_thrown_box(&mut self, key: u64, b: Option<Rect>) {
        if self.thrown_boxes.len() >= MANY {
            self.thrown_boxes.clear();
        }
        self.thrown_boxes.insert(key, b);
    }

    pub fn put_thrown(&mut self, key: u64, made: &Option<Silhouette>) {
        let bytes = |s: &Option<Silhouette>| s.as_ref().map_or(0, |s| s.map.len()) + 64;
        self.thrown.retain(|(k, _)| *k != key);
        self.thrown.push((key, made.clone()));
        let mut held: usize = self.thrown.iter().map(|(_, s)| bytes(s)).sum();
        while held > THROWN && self.thrown.len() > 1 {
            held -= bytes(&self.thrown.remove(0).1);
        }
    }

    pub fn look(&mut self, key: u64) -> Option<bool> {
        self.looks.get(key)
    }

    pub fn set_look(&mut self, key: u64, moves: bool) {
        self.looks.put(key, moves);
    }

    /// (None within it: nothing is drawn then.)
    pub fn face(&mut self, key: u64) -> Option<Option<Face>> {
        self.faces.get(key)
    }

    pub fn set_face(&mut self, key: u64, face: Option<Face>) {
        self.faces.put(key, face);
    }

    pub fn set_asked(&mut self, key: u64, asks: Vec<Asked>) {
        self.asked.put(key, Arc::new(asks));
    }

    pub fn last(&self, layer: &Wtf8, part: u8, frame: f64) -> Option<Last> {
        let l = self.last.get(&(layer.clone(), part)).filter(|l| l.frame == frame.to_bits())?;
        Some(Last { picture: l.picture.upgrade()?, logical: l.logical, scale: l.scale })
    }

    /// `hold` where the picture is kept nowhere else, `room` the bytes there
    /// may be of those.
    #[allow(clippy::too_many_arguments)]
    pub fn set_last(&mut self, layer: &Wtf8, part: u8, frame: f64, last: &Last, clipped: bool, hold: bool, room: usize) {
        if self.last.len() >= MANY {
            self.last.clear();
        }
        let key = (layer.clone(), part);
        self.last.remove(&key);
        let held = if hold {
            let bytes = |l: &LastKept| l.held.as_ref().map_or(0, |p| p.bytes());
            if self.last.values().map(bytes).sum::<usize>() + last.picture.bytes() > room {
                for l in self.last.values_mut() {
                    l.held = None;
                }
            }
            (last.picture.bytes() <= room).then(|| last.picture.clone())
        } else {
            None
        };
        self.last.insert(key, LastKept { frame: frame.to_bits(), picture: Arc::downgrade(&last.picture), held, logical: last.logical, scale: last.scale, clipped });
    }

    /// Whether the picture `layer` was last drawn through is a part of it
    /// only: a drag wants another.
    pub fn clipped(&self, layer: &Wtf8) -> bool {
        self.last.get(&(layer.clone(), 0)).is_some_and(|l| l.clipped)
    }

    fn stage(&mut self, layer: &Wtf8, chain: &[Option<u64>]) -> Option<Arc<Stage>> {
        let kept = self.stages.iter_mut().find(|k| k.layer == *layer && chain.get(k.stage.at).copied().flatten() == Some(k.stage.key))?;
        kept.used = Instant::now();
        Some(kept.stage.clone())
    }

    /// A new frame begins: the stages a film that plays has gone past are let go.
    pub fn go_on(&mut self) {
        // (A test that counts how often each is made is not one of how busy the computer is.)
        #[cfg(test)]
        if KEEP_ALL.with(std::cell::Cell::get) {
            return;
        }
        self.stages.retain(|k| !k.plays || k.used.elapsed().as_secs_f32() < STAYS);
    }

    /// `plays`: of a film that plays, where others are run on from as well: none of
    /// those goes for this one, or each would be made again at every frame.
    fn set_stage(&mut self, layer: &Wtf8, stage: Stage, room: usize, plays: bool) {
        self.stages.retain(|k| k.layer != *layer);
        let size = stage.bytes();
        let held = |stages: &[KeptStage]| stages.iter().map(|k| k.stage.bytes()).sum::<usize>();
        while !plays && !self.stages.is_empty() && held(&self.stages) + size > room {
            self.stages.remove(0);
        }
        if held(&self.stages) + size <= room {
            self.stages.push(KeptStage { layer: layer.clone(), stage: Arc::new(stage), used: Instant::now(), plays });
        }
    }

    /// The first of a layer's effects that makes something else of what it is given
    /// than it did at the frame drawn before, given the same -- or that asks for more
    /// than that, which is not known yet: all ahead of it stands still while the film
    /// plays. Noted for the next time.
    fn moves_from(&mut self, layer: &Wtf8, chain: &[Option<u64>]) -> Option<usize> {
        if self.chains.len() >= MANY {
            self.chains.clear();
        }
        let (was, _) = self.chains.insert(layer.clone(), (chain.to_vec(), Vec::new()))?;
        (0..chain.len().min(was.len()).saturating_sub(1)).find(|&i| chain[i].is_some() && chain[i] == was[i] && (chain[i + 1].is_none() || chain[i + 1] != was[i + 1]))
    }

    /// Whether the picture `key` a layer is drawn through at `frame` is another than at the
    /// frame drawn before: not known of the first.
    pub fn is_another(&mut self, layer: &Wtf8, part: u8, key: u64, frame: f64) -> bool {
        if self.drawn_last.len() >= MANY {
            self.drawn_last.clear();
        }
        let last = self.drawn_last.entry((layer.clone(), part)).or_insert((key, frame, false));
        if last.1 != frame {
            *last = (key, frame, last.0 != key);
        }
        last.2
    }

    /// The chain a layer is drawn through now, and the first of its effects
    /// that is otherwise than the last time: the one being changed -- found by
    /// the effects alone (`links`) where the picture's size changed with it.
    fn changed(&mut self, layer: &Wtf8, chain: &[Option<u64>], links: Vec<Option<u64>>) -> Option<usize> {
        if self.chains.len() >= MANY {
            self.chains.clear();
        }
        let (was, were) = self.chains.insert(layer.clone(), (chain.to_vec(), links.clone()))?;
        let by_all = (0..chain.len().min(was.len()).saturating_sub(1)).find(|&i| chain[i].is_some() && chain[i] == was[i] && chain[i + 1] != was[i + 1]);
        by_all.or_else(|| (chain.first() != was.first()).then(|| links.iter().zip(&were).position(|(a, b)| a != b)).flatten())
    }

    /// Whether the layer was drawn the same before its effects the last time.
    fn drawn_alike(&self, layer: &Wtf8, chain: &[Option<u64>]) -> bool {
        self.chains.get(layer).is_some_and(|(was, _)| was.first().copied().flatten().is_some() && was.first() == chain.first())
    }

    /// Whether a drag is changing how wide the layer's own blur is, `radius` now: from the
    /// first time it is another until the drag is over.
    pub fn blur_changing(&mut self, layer: &Wtf8, radius: f64, changing: bool) -> bool {
        if self.blurs.len() >= MANY {
            self.blurs.clear();
        }
        let now = match self.blurs.get(layer).filter(|_| changing) {
            Some(&(was, held)) => held || was != radius,
            None => false,
        };
        self.blurs.insert(layer.clone(), (radius, now));
        now
    }

    /// The room to give round a layer that wants `wanted` pixels of it: just
    /// that -- or, while a drag is changing it, what it had where that is
    /// enough and not far too much, else a step beyond.
    pub fn room(&mut self, layer: &Wtf8, which: u8, wanted: f64, changing: bool) -> f64 {
        if self.rooms.len() >= MANY {
            self.rooms.clear();
        }
        let had = self.rooms.get(&(layer.clone(), which)).copied().filter(|_| changing);
        let room = match had {
            Some(had) if had == wanted || (had > wanted && had <= wanted * 2.0 + 64.0) => had,
            Some(_) => 2f64.powf((wanted.max(16.0).log2() * 2.0).ceil() / 2.0).ceil(),
            None => wanted,
        };
        self.rooms.insert((layer.clone(), which), room);
        room
    }
}

/// One layer's picture being made: what it is made of, link by link, and what
/// its effects ask for noted.
pub(crate) struct Follower<'a> {
    pub shelf: Shelf,
    pub scene: &'a Scene,
    pub l: &'a Layer,
    pub li: usize,
    /// The layer's frame it is drawn at, and the one its effects are read at.
    pub t: f64,
    pub look: f64,
    pub mask_t: f64,
    pub drawn: Option<usize>,
    pub packs: &'a Packs,
    pub hosts: Option<&'a dyn HostEffects>,
    pub footage: &'a HashMap<Wtf8, Footage>,
    pub files: u64,
    /// What names the layer's picture at this frame; none where it cannot be
    /// told.
    pub picture: Option<u64>,
    /// The same at any other frame, for a layer that is no footage.
    pub still: Option<u64>,
    pub framing: Framing,
    /// Where the layer lies in the frame, for what is seen from it.
    pub placed: u64,
    /// The preview's, at rest or answering a drag: what a change will want
    /// again is kept.
    pub interactive: bool,
    /// A film that plays, or is written, on the processor: what the effects at the
    /// beginning of its chain make is kept where only those after them move.
    pub plays: bool,
    pub stop: Option<&'a AtomicBool>,
    pub order: Arc<[String]>,
    pub asked: Mutex<Vec<Asked>>,
    settings: OnceLock<u64>,
}

impl<'a> Follower<'a> {
    #[allow(clippy::too_many_arguments)]
    pub fn new(shelf: Shelf, scene: &'a Scene, l: &'a Layer, li: usize, (t, look): (f64, f64), mask_t: f64, drawn: Option<usize>, packs: &'a Packs, hosts: Option<&'a dyn HostEffects>, footage: &'a HashMap<Wtf8, Footage>, framing: Framing) -> Follower<'a> {
        Follower {
            shelf,
            scene,
            l,
            li,
            t,
            look,
            mask_t,
            drawn,
            packs,
            hosts,
            footage,
            files: 0,
            picture: None,
            still: None,
            framing,
            placed: 0,
            interactive: false,
            plays: false,
            stop: None,
            order: crate::recipe::order(l, &Frames::new(scene), li),
            asked: Mutex::new(Vec::new()),
            settings: OnceLock::new(),
        }
    }

    pub fn stopped(&self) -> bool {
        self.stop.is_some_and(|s| s.load(Ordering::Relaxed))
    }

    fn frames(&self) -> Frames<'a> {
        let mut frames = Frames::new(self.scene);
        frames.drawn = self.drawn;
        frames
    }

    /// The layer's drawing before its effects, at this frame.
    fn own(&self, frames: &Frames) -> Option<u64> {
        let id = keys::mixed(self.picture?, self.files);
        Some(keys::drawn_key(self.l, self.scene, frames, self.li, self.t, self.mask_t, self.packs, id, &self.framing))
    }

    /// The same at another of its frames (effects_with_host's source_at).
    pub fn own_at(&self, t: f64) -> Option<u64> {
        let frames = self.frames();
        let id = if self.l.kind == "video" {
            let mut h = DefaultHasher::new();
            crate::footage_source(self.l).hash(&mut h);
            self.l.frame_blend.hash(&mut h);
            wavy_media::footage::layer_footage_time(self.l, &frames, self.li, t, self.scene.fps).hash(&mut h);
            h.finish()
        } else {
            self.still?
        };
        let framing = Framing { part: 3, ..self.framing };
        let l = &*settings::shown_at(self.l, &frames, self.li, t);
        Some(keys::drawn_key(l, self.scene, &frames, self.li, t, t, self.packs, keys::mixed(id, self.files), &framing))
    }

    /// One link of the chain as `l`, the layer, is at its frame `t`.
    fn step(&self, l: &Layer, name: &str, t: f64, frames: &Frames) -> Option<u64> {
        keys::step_key(name, l, self.scene, frames, self.li, t, self.packs, self.hosts)
    }

    /// Whether an effect may ask for more than it is given, as `l`, the layer, is
    /// at its frame `t`: not one that does nothing then, which is not run.
    fn asks(&self, l: &Layer, name: &str, t: f64, frames: &Frames) -> bool {
        if !l.applied_effects.bool_or(name, false) || l.hidden_effects.bool_or(name, false) {
            return false;
        }
        match self.packs.effect(name) {
            Some(e) => {
                e.api.flags & (wavy_sdk::WFX_SEES_LAYERS | wavy_sdk::WFX_SEES_TIMES) != 0
                    && !crate::packs::idle(l, e, &crate::packs::values(l, e, frames, self.li, t))
            }
            None => self.hosts.is_some_and(|h| h.has(name) && h.identity(l, name).is_none()),
        }
    }

    /// What the layer's picture is made of as it reaches the effect `before`
    /// at frame `t`, and whether that is all of it: no effect among those
    /// before asks for more.
    pub fn reaches(&self, t: f64, before: &str) -> Option<(u64, bool)> {
        let frames = self.frames();
        let mut key = self.own_at(t)?;
        let mut all = true;
        // Its keyed settings as they are then.
        let l = &*settings::shown_at(self.l, &frames, self.li, t);
        for name in self.order.iter().take_while(|n| *n != before) {
            key = keys::mixed(key, self.step(l, name, t, &frames)?);
            all &= !self.asks(l, name, t, &frames);
        }
        Some((key, all))
    }

    pub fn note(&self, ask: Asked) {
        self.asked.lock().unwrap_or_else(PoisonError::into_inner).push(ask);
    }

    /// The asks noted since last taken, each once.
    pub fn take_asked(&self) -> Vec<Asked> {
        let mut asks = std::mem::take(&mut *self.asked.lock().unwrap_or_else(PoisonError::into_inner));
        asks.sort();
        asks.dedup();
        asks
    }

    /// What the pictures asked for are made of now.
    fn answers(&self, asks: &[Asked]) -> Option<u64> {
        let mut h = DefaultHasher::new();
        for ask in asks {
            match ask {
                Asked::At { frame, before } => (0u8, self.reaches(f64::from_bits(*frame), before)?.0).hash(&mut h),
                Asked::Layer { id, stretched } => (1u8, self.other_layer(id, *stretched)).hash(&mut h),
            }
        }
        Some(h.finish())
    }

    /// What another layer's picture is made of: every other layer as it
    /// stands, since any may be its parent, its matte or light it -- and this
    /// one only where that picture may read it.
    fn other_layer(&self, id: &str, stretched: bool) -> u64 {
        let (s, li) = (self.scene, self.li);
        let mut h = DefaultHasher::new();
        (id, stretched).hash(&mut h);
        // None at all, or the layer itself, which is given nothing.
        let roster = Roster::of(&s.layers);
        let Some(oi) = roster.place_of(&Wtf8::from(id)).filter(|&oi| oi != li) else { return h.finish() };
        // One that hangs on itself alone is all that is to be told.
        if let Some(still) = crate::same::named_alone(s, oi, self.l.begins() + self.look, !stretched, self.packs, self.hosts, self.files) {
            still.hash(&mut h);
            if !stretched {
                self.placed.hash(&mut h);
            }
            self.framing.hash(&mut h);
            return h.finish();
        }
        self.settings.get_or_init(|| keys::settings_key(s)).hash(&mut h);
        (self.l.begins() + self.look).to_bits().hash(&mut h);
        let bears = |k: usize, o: &Layer| k == oi || matches!(o.kind.as_bytes(), b"camera" | b"light");
        let pair = keys::mixed(keys::mixed(oi as u64, li as u64), std::ptr::from_ref(self.packs) as u64);
        let reads_this = *roster.once(pair, || {
            has_text_expressions(s)
                || s.layers[oi].group_id != self.l.group_id
                || s.layers.iter().enumerate().any(|(k, o)| k != li && bears(k, o) && crate::plate::may_read(s, k, &[li], self.packs, 0))
        });
        let named = roster.once(0, || s.layers.iter().map(names::of_layer).collect::<Vec<u64>>());
        for (k, o) in s.layers.iter().enumerate() {
            if k != li || reads_this {
                named[k].hash(&mut h);
            }
            if o.kind == "video" {
                self.footage.get(&o.id).map(|f| (names::of_picture(&f.picture), f.width.to_bits(), f.height.to_bits())).hash(&mut h);
            }
        }
        self.files.hash(&mut h);
        if !stretched {
            self.placed.hash(&mut h);
        }
        self.framing.hash(&mut h);
        h.finish()
    }

    /// What the picture is made of as it reaches each of the effects, and
    /// after the last: none from where it cannot be told -- an effect that may
    /// ask for more, not run yet with what it has now.
    pub fn chain(&self) -> Vec<Option<u64>> {
        let frames = self.frames();
        let mut chain = vec![self.own(&frames)];
        self.follow_from(&mut chain, 0, &frames);
        chain
    }

    /// `chain` from the effect at `from` on, what it is as it reaches that one
    /// being known.
    fn follow_from(&self, chain: &mut Vec<Option<u64>>, from: usize, frames: &Frames) {
        chain.truncate(from + 1);
        for name in &self.order[from..] {
            let here = chain.last().copied().flatten();
            chain.push(here.and_then(|k| {
                let next = keys::mixed(k, self.step(self.l, name, self.look, frames)?);
                if !self.asks(self.l, name, self.look, frames) {
                    return Some(next);
                }
                let asks = self.shelf.memory(|m| m.asked(next))?;
                Some(keys::mixed(next, self.answers(&asks)?))
            }));
        }
    }

    /// The effect at `at` has run and asked `asks`: remembered by what it was
    /// given, and the chain told on from there.
    pub fn ran(&self, chain: &mut Vec<Option<u64>>, at: usize, asks: Vec<Asked>) {
        let Some(k) = chain.get(at).copied().flatten() else { return };
        let frames = self.frames();
        let Some(step) = self.step(self.l, &self.order[at], self.look, &frames) else { return };
        self.shelf.memory(|m| m.set_asked(keys::mixed(k, step), asks));
        self.follow_from(chain, at, &frames);
    }

    /// The effect of `chain` being changed (its place), where the preview is
    /// watched -- or the first that moves, where it plays: what reaches it is worth
    /// keeping.
    pub fn changed(&self, chain: &[Option<u64>]) -> Option<usize> {
        if self.plays {
            return self.shelf.memory(|m| m.moves_from(&self.l.id, chain));
        }
        if !self.interactive {
            return None;
        }
        let frames = self.frames();
        let links = self.order.iter().map(|name| self.step(self.l, name, self.look, &frames)).collect();
        self.shelf.memory(|m| m.changed(&self.l.id, chain, links))
    }

    /// By what the layer's own drawing, before its effects, is worth keeping:
    /// it is what it was the last time, and only these are being changed.
    pub fn drawing(&self, chain: &[Option<u64>]) -> Option<u64> {
        let alike = self.interactive && self.shelf.memory(|m| m.drawn_alike(&self.l.id, chain));
        chain.first().copied().flatten().filter(|_| alike).map(|k| keys::mixed(k, DRAWING))
    }

    pub fn stage(&self, chain: &[Option<u64>]) -> Option<Arc<Stage>> {
        (self.interactive || self.plays).then(|| self.shelf.memory(|m| m.stage(&self.l.id, chain))).flatten()
    }

    /// Whether a picture that took `ms` to make is worth keeping: while it plays, one
    /// that takes well longer to make than to copy, which it is each time.
    pub fn worth_keeping(&self, image: &Image, ms: f64) -> bool {
        #[cfg(test)]
        if KEEP_ALL.with(std::cell::Cell::get) {
            return true;
        }
        let bytes = image.width.max(0) as f64 * image.height.max(0) as f64 * if image.format.is_float() { 16.0 } else { 4.0 };
        ms > if self.plays { 2.0 + bytes / COPIED } else { WORTH_KEEPING }
    }

    /// Whether a picture that reaches the first of a film's effects that move may be worth
    /// keeping: not one that came to too little the last time it was made.
    pub fn may_be_kept(&self, key: u64) -> bool {
        !self.shelf.memory(|m| m.light.get(key)).unwrap_or(false)
    }

    pub fn not_kept(&self, key: u64) {
        self.shelf.memory(|m| m.light.put(key, true));
    }

    pub fn keep_stage(&self, stage: Stage) {
        let room = self.shelf.budget() / 4;
        if (self.interactive || self.plays) && stage.bytes() <= room {
            self.shelf.memory(|m| m.set_stage(&self.l.id, stage, room, self.plays));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_films_looks_are_all_remembered() {
        // (Two hundred layers with effects, five hundred frames.)
        let mut memory = Memory::default();
        (0..100_000).for_each(|k| memory.set_look(k, k % 3 == 0));
        assert!((0..100_000).all(|k| memory.look(k) == Some(k % 3 == 0)));
    }

    #[test]
    fn what_is_asked_for_stays_and_what_is_not_goes() {
        let mut known = Lately::<u64, 100>::default();
        for k in 0..1000 {
            known.put(k, 2 * k);
            assert_eq!(known.get(0), Some(0), "asked for all along, at {k}");
            assert!(known.now.len() <= 100 && known.before.len() <= 100, "at {k}");
        }
        assert!((910..1000).all(|k| known.get(k) == Some(2 * k)), "learnt just now");
        assert!((1..700).all(|k| known.get(k).is_none()), "of long ago");
    }
}
