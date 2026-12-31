//! Pre-render (prerender.cpp): the frames ahead of the playhead drawn by
//! lanes of their own while the viewer waits or plays, kept and shown from
//! there -- so a Main too heavy to draw thirty times a second still plays at
//! its rate once its frames are made, as After Effects' RAM preview does.
//! Kept frames are packed on threads of their own (framepack.rs), and, with
//! the cache on disk, what does not fit in the memory part goes to files in a
//! folder of this session. They are let go when anything that draws them
//! changes (an edit, the viewer's size, the group seen, the effects), when
//! Clear Cache is chosen, and -- the budget full -- those the playhead left
//! furthest behind first. Only the viewer reads them; an export always draws
//! its own.
//!
//! With the cache off nothing is kept for later, and at rest nothing is drawn
//! ahead. Playing still has the frames it comes to next drawn by the lanes, as
//! many cores as there are at different frames: a small reserve, as rendered,
//! each let go once the playhead is past it. (By the clock instead, one frame
//! at a time was drawn, and what came too late left out.)

use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU64, Ordering};
use std::sync::mpsc::{channel, sync_channel, Receiver, Sender, SyncSender};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use eframe::egui;
use tiny_skia::Pixmap;
use wavy_core::project::{Scene, Wtf8};
use wavy_render::machine::{cores, memory};
use wavy_render::packs::Packs;
use wavy_script::{settings, V};

use crate::framepack::{self, Coding};
use crate::previewwork::Pace;

/// A reader for each video layer, which reads on from one frame to the next
/// rather than seeking for each.
#[cfg(any(windows, target_vendor = "apple", target_os = "android"))]
pub type Readers = std::collections::HashMap<String, wavy_media::native::Media>;
#[cfg(not(any(windows, target_vendor = "apple", target_os = "android")))]
pub type Readers = ();

/// Each video layer's footage at the frame, as an export reads it
/// (render_export.cpp): whole, before the frame is drawn.
pub fn set_footage(renderer: &mut wavy_render::Renderer, scene: &Scene, frame: f64, readers: &mut Readers) {
    renderer.footage = made(&films_at(scene, frame, &renderer.packs().clone(), readers));
}

/// Each video layer's footage as it was read, to be made pictures by the thread that
/// draws the frame.
pub type Films = HashMap<Wtf8, wavy_render::film::Film>;

/// Made pictures, as a renderer takes them.
pub fn made(films: &Films) -> HashMap<Wtf8, wavy_render::Footage> {
    films.iter().filter_map(|(id, film)| Some((id.clone(), film.made()?))).collect()
}

/// What each video layer shows at the frame, read.
pub fn films_at(scene: &Scene, frame: f64, packs: &Packs, readers: &mut Readers) -> Films {
    // An instance's copies of its template's videos are read as their own.
    let expanded = wavy_render::instances::expand(scene);
    let scene: &Scene = &expanded;
    let mut shown = HashMap::new();
    #[cfg(any(windows, target_vendor = "apple", target_os = "android"))]
    {
        use wavy_media::footage::{footage_read, layer_footage_time, video_timing};
        let frames = wavy_core::project::frame::Frames::new(scene);
        // From the top down: what one of them hides is not read.
        let mut hidden = false;
        for (li, l) in scene.layers.iter().enumerate() {
            if l.kind != "video" || !video_timing(l, &frames, li, frame, scene.fps).1 {
                continue;
            }
            if hidden && wavy_render::cover::read_by_none(scene, packs, li) {
                continue;
            }
            let id = l.id.to_string();
            if !readers.contains_key(&id) {
                if let Ok(media) = wavy_media::native::Media::new() {
                    readers.insert(id.clone(), media);
                }
            }
            let Some(media) = readers.get_mut(&id) else { continue };
            let time = layer_footage_time(l, &frames, li, frame - l.start, scene.fps);
            match footage_read(media, &wavy_render::footage_source(l), time, l.frame_blend) {
                Ok((read, _, _)) => {
                    if let Some(film) = wavy_render::film::Film::new(read) {
                        hidden = hidden || wavy_render::cover::Over::of_film(scene, packs, li, &film).is_some_and(|over| over.hides_all(scene, packs, &frames, frame));
                        shown.insert(l.id.clone(), film);
                    }
                }
                Err(_) => {
                    readers.remove(&id);
                }
            }
        }
    }
    #[cfg(not(any(windows, target_vendor = "apple", target_os = "android")))]
    let _ = (scene, frame, packs, readers);
    shown
}

/// What the kept frames were drawn for: the edits made (State::changes),
/// the size the viewer shows the Main at, the group seen alone, and the
/// effect packs in use.
#[derive(Clone, PartialEq, Debug)]
pub struct Context {
    pub changes: u64,
    pub size: [usize; 2],
    pub group: Wtf8,
    pub packs: usize,
    /// The times files were read again: the lanes read them again too.
    pub files: u64,
}

/// The sizes "Cache ..." offers, in megabytes.
pub const BUDGETS: [(&str, u64); 10] = [
    ("Cache off", 0),
    ("Cache 256 MB", 256),
    ("Cache 512 MB", 512),
    ("Cache 1 GB", 1024),
    ("Cache 2 GB", 2048),
    ("Cache 4 GB", 4096),
    ("Cache 8 GB", 8192),
    ("Cache 16 GB", 16384),
    ("Cache 32 GB", 32768),
    ("Cache 64 GB", 65536),
];

const GIGABYTE: u64 = 1 << 30;

/// What the threads are told of where frames go, and count.
#[derive(Default)]
struct Shared {
    /// This session's folder of the cache on disk; none, in memory.
    folder: Mutex<Option<PathBuf>>,
    light: AtomicBool,
    /// Not while playing: a playhead running through a song would write every
    /// frame of it, for pictures just shown.
    spill_allowed: AtomicBool,
    /// The memory part is full: what is packed from now on goes to a file.
    spill_needed: AtomicBool,
    /// How many more bytes may go to files today.
    room: AtomicI64,
    written: AtomicU64,
    files: AtomicU64,
    /// The context frames are wanted for; others are not packed.
    context: AtomicU64,
    /// The cache is off: what is drawn is shown and let go, not packed.
    passing: AtomicBool,
}

impl Shared {
    fn folder(&self) -> Option<PathBuf> {
        self.folder.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }
}

/// A frame packed, in memory or in a file.
struct Packed {
    coding: Coding,
    width: u32,
    height: u32,
    length: usize,
    store: Store,
}

enum Store {
    Memory(Vec<u8>),
    File(PathBuf),
}

impl Packed {
    /// The frame packed; written to a file where the cache is on disk and the
    /// memory part is full, and kept in memory where it cannot be.
    fn make(picture: &Pixmap, shared: &Shared) -> Packed {
        let (coding, bytes) = framepack::pack(picture, shared.light.load(Ordering::Relaxed));
        let (width, height, length) = (picture.width(), picture.height(), bytes.len());
        let spill = shared.spill_allowed.load(Ordering::Relaxed) && shared.spill_needed.load(Ordering::Relaxed) && shared.room.load(Ordering::Relaxed) >= length as i64;
        if let Some(folder) = shared.folder().filter(|_| spill) {
            let path = folder.join(format!("f{}.bin", shared.files.fetch_add(1, Ordering::Relaxed)));
            if std::fs::write(&path, &bytes).is_ok() {
                shared.written.fetch_add(length as u64, Ordering::Relaxed);
                shared.room.fetch_sub(length as i64, Ordering::Relaxed);
                return Packed { coding, width, height, length, store: Store::File(path) };
            }
            let _ = std::fs::remove_file(&path);
        }
        Packed { coding, width, height, length, store: Store::Memory(bytes) }
    }

    fn on_disk(&self) -> bool {
        matches!(self.store, Store::File(_))
    }

    fn picture(&self) -> Option<Pixmap> {
        match &self.store {
            Store::Memory(bytes) => framepack::unpack(self.coding, bytes, self.width, self.height),
            Store::File(path) => framepack::unpack(self.coding, &std::fs::read(path).ok()?, self.width, self.height),
        }
    }
}

impl Drop for Packed {
    fn drop(&mut self) {
        // Off the thread that let go of it: a folder's worth at once stalls.
        if let Store::File(path) = &self.store {
            throw_away(path.clone());
        }
    }
}

/// A kept frame's file deleted by a thread of its own.
fn throw_away(path: PathBuf) {
    static BIN: std::sync::OnceLock<Mutex<Sender<PathBuf>>> = std::sync::OnceLock::new();
    let bin = BIN.get_or_init(|| {
        let (into, gone) = channel::<PathBuf>();
        let _ = std::thread::Builder::new().name("frame bin".into()).spawn(move || {
            for path in gone {
                let _ = std::fs::remove_file(path);
            }
        });
        Mutex::new(into)
    });
    if let Ok(bin) = bin.lock() {
        let _ = bin.send(path);
    }
}

/// A frame as kept: as rendered until the packing thread has been to it.
#[derive(Clone)]
enum Kept {
    Hot(Arc<Pixmap>),
    Packed(Arc<Packed>),
}

impl Kept {
    fn bytes(&self) -> usize {
        match self {
            Kept::Hot(p) => p.data().len(),
            Kept::Packed(p) => p.length,
        }
    }

    /// Where the picture it holds lies: frames that look alike share one, and
    /// it is counted once.
    fn address(&self) -> usize {
        match self {
            Kept::Hot(p) => Arc::as_ptr(p) as *const u8 as usize,
            Kept::Packed(p) => Arc::as_ptr(p) as *const u8 as usize,
        }
    }

    /// Whether both are the one packed picture.
    fn shares(&self, other: &Arc<Packed>) -> bool {
        matches!(self, Kept::Packed(p) if Arc::ptr_eq(p, other))
    }
}

/// What the worker is asked.
enum Ask {
    /// The Main to draw from now on, the effect packs, and the window to
    /// wake when a run ends; the times files were read again.
    Scene(Arc<Scene>, Arc<Packs>, u64, egui::Context, u64),
    /// These frames at this size, for context `u64` -- unless the run is
    /// stopped (its token moved on) -- at most `usize` of them at once, none
    /// begun once it has gone on for as long as one of its kind does; those under
    /// way given up once the flag is set.
    Frames(Vec<i32>, [u32; 2], u64, u64, usize, For, Arc<AtomicBool>),
    /// This one as well, by the next lane there is, for a playhead moved by hand
    /// (scrub.rs) -- unless the flag is set by then.
    One(i32, [u32; 2], u64, Arc<AtomicBool>),
}

/// What a run of frames is drawn for.
#[derive(Clone, Copy, PartialEq, Debug)]
enum For {
    /// A playhead that waits for each of them: before whatever else is drawn
    /// ahead.
    Playhead,
    /// One at rest: all that is to come, from it on.
    Rest,
    /// One that goes by the clock: what it will reach, planned anew from where it
    /// is by then after every slice.
    Clock,
}

impl For {
    fn slice(self) -> Duration {
        match self {
            For::Clock => SLICE,
            _ => SLICE_WHOLE,
        }
    }

    /// Whether every frame from the playhead on is drawn, one after another:
    /// the same frames in the same order, whether it stands there or waits for
    /// them.
    fn every_one(self) -> bool {
        self != For::Clock
    }
}

/// A frame handed to a lane: drawn whole on the lane's one thread.
struct Job {
    /// The frame to draw first, then those that look the same.
    frames: Vec<i32>,
    size: [u32; 2],
    id: u64,
    scene: Arc<Scene>,
    packs: Arc<Packs>,
    films: Films,
    /// The times files were read again.
    files: u64,
    /// Whether the playhead waits for it; and set, it is given up.
    awaited: bool,
    stop: Arc<AtomicBool>,
    /// So many are drawn at once.
    lanes: usize,
}

/// The frames asked next: from `from` on, round the play range (`first` to
/// `last`) as playing goes, those `wanted`, at most `most` of them and no
/// further than `horizon` frames.
fn next_frames(from: i32, (first, last): (i32, i32), most: usize, horizon: i32, wanted: impl Fn(i32) -> bool) -> Vec<i32> {
    let span = (last - first + 1).max(1);
    (from..from.saturating_add(horizon.min(span)))
        .map(|f| if f > last { first + (f - first).rem_euclid(span) } else { f })
        .filter(|&f| f >= first && f <= last && wanted(f))
        .take(most)
        .collect()
}

/// Frames here and there over all there is, `first` to `last`, drawn at rest
/// before those in between: they are to be drawn in any case, and what the frames
/// around each are made of -- the pictures of all that stands still in a scene,
/// what its layers take -- is at hand from then on, wherever the playhead is put
/// next. Two side by side of each place: a picture only one frame has asked for is
/// not kept for long (wavy_render's keys.rs); not at once, for the lanes would wait
/// for each other. First the places furthest from all those before them.
fn scouts((first, last): (i32, i32), lanes: usize) -> Vec<i32> {
    let span = (last - first + 1).max(0);
    let apart = APART.max(span / PLACES);
    let many = (span / apart) as u32;
    // (Counted with the digits turned round: a half, a quarter, three quarters...)
    let digits = many.next_power_of_two().trailing_zeros();
    let turned = (0..1u32 << digits).map(|n| n.reverse_bits().checked_shr(32 - digits).unwrap_or(0));
    let places: Vec<i32> = turned.filter(|&n| n < many).map(|n| first + apart / 2 + n as i32 * apart).collect();
    places.chunks(lanes.max(1)).flat_map(|some| [0, 1].into_iter().flat_map(|side| some.iter().map(move |&f| f + side))).collect()
}

/// The frames drawn at once: for a playhead at rest, two cores left and eight at most
/// (stepPreRender); by the clock, a third of the cores. The C++ takes half once the
/// next frames are kept: measured here, that filled the cache no faster and
/// took from the frame being shown.
///
/// Where the playhead waits for each of them it goes by who draws them: hands.rs. (And
/// with a playhead at rest there are never more than that.)
fn at_once(kind: For) -> usize {
    let cores = cores();
    match kind {
        For::Playhead => wavy_render::hands::lanes(),
        For::Rest => cores.saturating_sub(2).clamp(1, 8).min(wavy_render::hands::lanes()),
        For::Clock => (cores / 3).max(1),
    }
}

/// How the frames drawn ahead come.
#[derive(Clone, Copy, Debug)]
pub struct ComingIn {
    /// So many have, ever.
    pub frames: u64,
    /// So many are drawn at once.
    pub lanes: usize,
    /// So many come a second, going by how long their lanes were at the last of them:
    /// counted as they come, eight at once and then none for as long as one takes,
    /// they would be made out more or fewer than there are.
    pub rate: Option<f64>,
}

/// A picture drawn, waiting to be packed: the frames it is, the context's
/// count, the picture.
type Drawn = (Vec<i32>, u64, Arc<Pixmap>);

/// A frame a lane has drawn, the card perhaps still putting it together: the
/// frames it is, the context's count, when it was begun, and the flag it was to
/// be given up by.
type Coming = (Vec<i32>, u64, wavy_render::Ahead, Instant, Arc<AtomicBool>);

/// What the threads hand back.
enum Made {
    /// A picture drawn, the frames it is (one, and those that look the same),
    /// and the milliseconds from when its lane began it.
    Frame(Vec<i32>, u64, Arc<Pixmap>, f64),
    /// Not to be had after all: to be drawn again, unless the flag says that they
    /// were given up.
    Lost(Vec<i32>, u64, Arc<AtomicBool>),
    /// The same packed: it takes the picture's place in those frames.
    Packed(Vec<i32>, u64, Arc<Pixmap>, Arc<Packed>),
    /// Unpacked ahead of being shown.
    Unpacked(i32, u64, Option<Arc<Pixmap>>),
    /// A run finished, or stopped: what no lane was given of it any more.
    Done(u64, Vec<i32>),
}

/// The frame the playhead waits for, and the window that is woken once it has come:
/// it looked for it at every refresh of the screen before, in the time of the lanes
/// that draw it.
#[derive(Default)]
struct Awaited {
    /// Nothing is waited for: it plays in time, with what comes next at hand, and is
    /// painted for each frame anyway.
    in_time: AtomicBool,
    /// The frame, one more than it is: 0, none.
    frame: AtomicI64,
    /// How many times something has come.
    come: AtomicU64,
    window: OnceLock<egui::Context>,
}

impl Awaited {
    /// `frames` have come, and are there to be taken in.
    fn came(&self, frames: &[i32]) {
        self.come.fetch_add(1, Ordering::SeqCst);
        let waited = self.frame.load(Ordering::SeqCst);
        if waited != 0 && frames.iter().any(|&f| i64::from(f) + 1 == waited) {
            self.frame.store(0, Ordering::SeqCst);
            if let Some(window) = self.window.get() {
                once(window);
            }
        }
    }

    /// Frame `f` is waited for, by a window that took in what had come when that was
    /// `seen`. False where more has come since: it may be there already.
    fn wait(&self, f: i32, seen: u64, window: &egui::Context) -> bool {
        self.window.get_or_init(|| window.clone());
        self.frame.store(i64::from(f) + 1, Ordering::SeqCst);
        self.come.load(Ordering::SeqCst) == seen
    }
}

/// The window painted again, once (asked for without any wait, it is twice).
fn once(window: &egui::Context) {
    window.request_repaint_after(Duration::from_micros(1));
}

struct Worker {
    asks: Sender<Ask>,
    unpack: Sender<(i32, u64, Arc<Packed>)>,
    made: Receiver<Made>,
    awaited: Arc<Awaited>,
    /// `Awaited::come` as the frames were last taken in.
    seen: u64,
    /// The run the worker should be on; any other is stopped at its next
    /// frame.
    run: Arc<AtomicU64>,
}

/// What the cache has written to the drive (accountDiskWrites).
#[derive(Clone, Copy, Default, Debug)]
pub struct Tally {
    pub today: u64,
    pub session: u64,
    pub total: u64,
    /// Gigabytes a day; 0, no limit.
    pub limit: i64,
}

impl Tally {
    pub fn reached(&self) -> bool {
        self.limit > 0 && self.today + (64 << 20) >= self.limit as u64 * GIGABYTE
    }
}

pub struct PreRender {
    worker: Option<Worker>,
    context: Option<Context>,
    /// Which context the worker's frames are for, counted.
    context_id: u64,
    /// When the context last changed: frames are drawn ahead once it has
    /// held still a moment (an edit being dragged would only waste them).
    settled: Instant,
    /// When a hand held something last, and whether what changed last was changed
    /// by it.
    held: Option<Instant>,
    by_hand: bool,
    /// The picture up is the frame at the playhead as it is.
    pub exact: bool,
    kept: BTreeMap<i32, Kept>,
    /// How many of the kept frames hold each picture, and the packed ones
    /// among the pictures.
    holders: HashMap<usize, u32>,
    packed: usize,
    /// Bytes of the kept, and of those the ones in files and the ones still as
    /// rendered.
    bytes: usize,
    disk: usize,
    hot: usize,
    budget: usize,
    /// The part of it (of what is first kept in memory, on disk) there is memory for.
    allowance: wavy_render::machine::Allowance,
    allowed: usize,
    /// The run asked and not yet finished, by token; and set, its frames and
    /// those of the runs before it are given up where they are.
    running: Option<u64>,
    /// Nothing was left to draw, and what was kept for more is let go.
    tidied: bool,
    given_up: Arc<AtomicBool>,
    next_run: u64,
    /// What the frames of the run going on took their lanes, summed, and how
    /// many; and the average of the last run's (preRenderFrameMs).
    timed: (f64, u32),
    frame_ms: f64,
    /// How many pictures came.
    #[cfg(test)]
    drawn: usize,
    /// How many frames came, those that look alike one by one.
    came: u64,
    /// The last pictures that came, some for each lane: the milliseconds its lane was
    /// at each, and of how many frames it is.
    took: VecDeque<(f64, usize)>,
    /// Whether the worker has the Main of this context yet.
    scene_sent: bool,
    /// The Main's frame rate.
    fps: i32,
    playing: bool,
    /// Playing, the playhead waits for each frame (playback.rs): they are drawn
    /// in order from the one it stands on, by all the lanes there are.
    pub awaited: bool,
    /// Playing in time, with the frames it comes to next there already.
    pub in_time: bool,
    /// The frames of the run going on that have not come yet, and what it is
    /// drawn for.
    asked: Vec<i32>,
    kind: For,
    /// Frames of runs that are over, on their way from the lanes yet: not asked
    /// for a second time.
    coming: BTreeSet<i32>,
    /// The frames drawn here and there at rest that have not come yet (`scouts`),
    /// and the range they are of: each asked for until it was there once.
    scouts: Option<((i32, i32), Vec<i32>)>,
    /// From when to when films are shown: a frame elsewhere in one takes long to
    /// read.
    films: Vec<(f64, f64)>,
    /// How fast a hand moves the playhead, where frames are to be drawn ahead of
    /// it one by one (scrub.rs); those under way, when to begin the next, and,
    /// set, they are given up.
    pub hand: Option<f64>,
    ahead: Vec<i32>,
    pace: Pace,
    let_go: Arc<AtomicBool>,
    shared: Arc<Shared>,
    /// Frames unpacked, the newest last, and those asked to be.
    shown: Vec<(i32, Arc<Pixmap>)>,
    unpacking: Vec<i32>,
    /// What had been written when it was last counted, and the count.
    counted: u64,
    tally: Tally,
    accounted: Option<Instant>,
    limit_reported: bool,
    /// Where the lanes keep their layer pictures: with the viewer's.
    pictures: wavy_render::Pictures,
}

/// Whether frames are kept, and drawn ahead at rest (render/preRender): on
/// unless switched off ("Cache off").
pub fn wanted() -> bool {
    on().load(Ordering::Relaxed)
}

fn on() -> &'static AtomicBool {
    static ON: std::sync::OnceLock<AtomicBool> = std::sync::OnceLock::new();
    ON.get_or_init(|| {
        let on = match settings::app_get("render", "preRender") {
            V::Bool(b) => b,
            V::Str(t) => t.to_string() != "false",
            V::Int(i) => i != 0,
            _ => true,
        };
        AtomicBool::new(on)
    })
}

impl Default for PreRender {
    /// In memory, until `restore` says where the person keeps it.
    fn default() -> PreRender {
        PreRender {
            worker: None,
            context: None,
            context_id: 0,
            settled: Instant::now(),
            held: None,
            by_hand: false,
            exact: false,
            kept: BTreeMap::new(),
            holders: HashMap::new(),
            packed: 0,
            bytes: 0,
            disk: 0,
            hot: 0,
            budget: chosen_budget(false, maximum_memory_budget()),
            allowance: Default::default(),
            allowed: usize::MAX,
            running: None,
            tidied: true,
            given_up: Arc::default(),
            next_run: 1,
            timed: (0.0, 0),
            #[cfg(test)]
            drawn: 0,
            came: 0,
            took: VecDeque::new(),
            frame_ms: 0.0,
            scene_sent: false,
            fps: 30,
            playing: false,
            awaited: false,
            in_time: false,
            asked: Vec::new(),
            kind: For::Rest,
            coming: BTreeSet::new(),
            scouts: None,
            films: Vec::new(),
            hand: None,
            ahead: Vec::new(),
            pace: Pace::default(),
            let_go: Arc::default(),
            shared: Arc::default(),
            shown: Vec::new(),
            unpacking: Vec::new(),
            counted: 0,
            tally: Tally::default(),
            accounted: None,
            limit_reported: false,
            pictures: wavy_render::Pictures::new(),
        }
    }
}

impl Drop for PreRender {
    fn drop(&mut self) {
        // The session's folder goes with it; what a crash leaves is cleared by
        // a later start.
        if let Some(folder) = self.shared.folder.lock().unwrap_or_else(|e| e.into_inner()).take() {
            self.kept.clear();
            let _ = std::fs::remove_dir_all(folder);
        }
    }
}

/// The most memory offered for kept frames (maximumCacheBudget): three fifths
/// of the machine's, so each size is offered at about half of what is fitted.
pub fn maximum_memory_budget() -> u64 {
    match memory() {
        0 => 512 << 20,
        physical => (physical / 5 * 3).max(256 << 20),
    }
}

/// How much of a cache on disk is kept in memory first (memoryFirstBytes).
fn memory_first() -> u64 {
    match memory() {
        0 => 256 << 20,
        physical => (physical / 16).clamp(256 << 20, 2 * GIGABYTE),
    }
}

fn hot_budget(budget: usize) -> usize {
    let most = match memory() {
        0 => 256 << 20,
        physical => (physical / 32).clamp(256 << 20, GIGABYTE),
    };
    budget.min(most as usize)
}

/// The most the frames ahead take with the cache off.
fn passing_budget() -> usize {
    (memory() / 48).clamp(128 << 20, 512 << 20) as usize
}

fn budget_key(on_disk: bool) -> &'static str {
    if on_disk {
        "cacheBudgetDisk"
    } else {
        "cacheBudget"
    }
}

/// The size for the place (applyCacheLocation): the one chosen there, or a
/// share of what the place holds; always one offered, never above `ceiling`.
fn chosen_budget(on_disk: bool, ceiling: u64) -> usize {
    let want = if on_disk { (16 * GIGABYTE).min(ceiling / 2) } else { (4 * GIGABYTE).min(ceiling / 4) };
    let fallback = BUDGETS.iter().map(|b| b.1 << 20).filter(|&b| b > 0 && b <= want).max().unwrap_or(0).max(512 << 20);
    let saved = settings::app_long("render", budget_key(on_disk)).filter(|&b| b > 0).map_or(fallback, |b| b as u64).min(ceiling);
    let offered = BUDGETS.iter().map(|b| b.1 << 20).filter(|&b| b > 0 && b <= ceiling);
    offered.clone().find(|&b| b == saved).or_else(|| offered.max()).unwrap_or(saved) as usize
}

/// Where the cache on disk goes: the folder chosen, or one of the program's.
pub fn cache_base() -> PathBuf {
    match settings::app_get("render", "cacheFolder") {
        V::Str(t) if !t.to_string().is_empty() => PathBuf::from(t.to_string()),
        _ => wavy_script::places::cache().join("prerender"),
    }
}

/// This session's folder under `base`, the ones a day-old crash left cleared
/// first; none where it cannot be made.
fn session_folder(base: &Path) -> Option<PathBuf> {
    let _ = std::fs::create_dir_all(base);
    if !base.is_dir() {
        return None;
    }
    let mine = format!("session-{}", std::process::id());
    let old = Duration::from_secs(12 * 3600);
    for entry in std::fs::read_dir(base).ok()?.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let stale = entry.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).is_some_and(|age| age > old);
        if name.starts_with("session-") && name != mine && stale {
            let _ = std::fs::remove_dir_all(entry.path());
        }
    }
    let folder = base.join(mine);
    let _ = std::fs::create_dir_all(&folder);
    folder.is_dir().then_some(folder)
}

/// Folders of sessions whose program is no longer running, taken away with
/// what is in them; `keep` never. The bytes they held.
pub fn clear_stale_session_folders(base: &Path, keep: Option<&Path>) -> u64 {
    let Ok(entries) = std::fs::read_dir(base) else { return 0 };
    let mut freed = 0;
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        let Some(pid) = name.strip_prefix("session-").and_then(|p| p.parse::<u32>().ok()) else { continue };
        if Some(path.as_path()) == keep || running(pid) {
            continue;
        }
        freed += std::fs::read_dir(&path).map_or(0, |files| files.flatten().filter_map(|f| f.metadata().ok()).map(|m| m.len()).sum());
        let _ = std::fs::remove_dir_all(&path);
    }
    freed
}

#[cfg(windows)]
pub fn running(pid: u32) -> bool {
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Threading::{GetExitCodeProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION};
    // SAFETY: a handle opened, asked and closed.
    unsafe {
        let Ok(process) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else { return false };
        let mut code = 0;
        let alive = GetExitCodeProcess(process, &mut code).is_ok() && code == 259; // STILL_ACTIVE
        let _ = CloseHandle(process);
        alive
    }
}

#[cfg(not(windows))]
pub fn running(pid: u32) -> bool {
    extern "C" {
        fn kill(process: i32, signal: i32) -> i32;
    }
    let Ok(pid) = i32::try_from(pid) else { return false };
    // SAFETY: signal 0 sends nothing: it only asks whether the process is there.
    // (One that is another person's is there too.)
    pid > 0 && (unsafe { kill(pid, 0) } == 0 || std::io::Error::last_os_error().kind() == std::io::ErrorKind::PermissionDenied)
}

/// The bytes free on the drive `folder` is on.
pub fn free_space(folder: &Path) -> Option<u64> {
    #[cfg(windows)]
    {
        use windows::core::HSTRING;
        use windows::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
        let mut here = folder;
        while !here.is_dir() {
            here = here.parent()?;
        }
        let mut free = 0u64;
        // SAFETY: a path and a place for the number.
        unsafe { GetDiskFreeSpaceExW(&HSTRING::from(here.as_os_str()), Some(&mut free), None, None) }.ok()?;
        Some(free)
    }
    #[cfg(target_vendor = "apple")]
    {
        use std::ffi::{c_char, c_int, c_uint, c_ulong};
        use std::os::unix::ffi::OsStrExt;
        /// `struct statvfs` of Apple's systems.
        #[repr(C)]
        #[derive(Default)]
        struct Volume {
            _block: c_ulong,
            unit: c_ulong,
            _units: c_uint,
            _free: c_uint,
            /// Those the person may have.
            mine: c_uint,
            _files: [c_uint; 3],
            _rest: [c_ulong; 3],
        }
        extern "C" {
            fn statvfs(path: *const c_char, into: *mut Volume) -> c_int;
        }
        let mut here = folder;
        while !here.is_dir() {
            here = here.parent()?;
        }
        let path = std::ffi::CString::new(here.as_os_str().as_bytes()).ok()?;
        let mut volume = Volume::default();
        // SAFETY: a path that ends, and a place for what is said of its volume.
        (unsafe { statvfs(path.as_ptr(), &mut volume) } == 0).then_some(volume.unit as u64 * u64::from(volume.mine))
    }
    #[cfg(target_os = "android")]
    {
        use std::os::unix::ffi::OsStrExt;
        extern "C" {
            fn statvfs(path: *const std::ffi::c_char, into: *mut [u64; 14]) -> i32;
        }
        let mut here = folder;
        while !here.is_dir() {
            here = here.parent()?;
        }
        let path = std::ffi::CString::new(here.as_os_str().as_bytes()).ok()?;
        // `struct statvfs`: the second number is the size of a unit, the fifth how many of
        // them a program may have.
        let mut volume = [0u64; 14];
        // SAFETY: a path that ends, and a place for what is said of its volume.
        (unsafe { statvfs(path.as_ptr(), &mut volume) } == 0).then_some(volume[1] * volume[4])
    }
    #[cfg(not(any(windows, target_vendor = "apple", target_os = "android")))]
    {
        let _ = folder;
        None
    }
}

/// How far ahead of the playhead frames are drawn.
const HORIZON_SECONDS: i32 = 30;
/// Room made for at least this many more frames; and the most asked in one
/// run, which by the clock ends after a slice so that the next is planned from
/// where the playhead is by then.
const RUN: usize = 12;
const QUEUE: usize = 240;
/// How long after a hand let go what changes is its doing yet.
const LET_GO: Duration = Duration::from_millis(150);
/// The frames playing begins with, in seconds: at rest they are drawn first.
const RESERVE_SECONDS: i32 = 2;
/// How far ahead of the playhead they are drawn with the cache off, where that
/// fits (`passing_budget`).
const PASSING_SECONDS: i32 = 10;
/// How far apart the places are that frames are drawn at ahead of all the others
/// (`scouts`), and the most of them.
const APART: i32 = 32;
const PLACES: i32 = 64;
const SLICE: Duration = Duration::from_millis(250);
const SLICE_WHOLE: Duration = Duration::from_secs(30);
/// Frames unpacked ahead of the one shown (main.cpp's prefetch), and the most
/// kept unpacked: those and a few just shown. (8 MB each at full HD, and one is
/// unpacked in a fraction of the time it is on screen.)
const AHEAD: i32 = 5;
const UNPACKED: usize = 8;

impl PreRender {
    /// The lanes' layer pictures kept in `pictures`, with the viewer's (the
    /// C++'s pre-render lanes kept theirs in its one rasterCache): before the
    /// threads start.
    pub fn share_pictures(&mut self, pictures: &wavy_render::Pictures) {
        self.pictures = pictures.clone();
    }

    /// The threads, started the first time they are needed.
    fn worker(&mut self) -> &Worker {
        let shared = &self.shared;
        let pictures = self.pictures.clone();
        self.worker.get_or_insert_with(|| {
            let (asks, asked) = channel::<Ask>();
            let (pack, to_pack) = channel::<Drawn>();
            let (unpack, to_unpack) = channel::<(i32, u64, Arc<Packed>)>();
            let (made_tx, made) = channel::<Made>();
            let run = Arc::new(AtomicU64::new(0));
            let awaited = Arc::new(Awaited::default());
            let (token, drawn, by) = (run.clone(), made_tx.clone(), awaited.clone());
            let _ = std::thread::Builder::new().name("pre-render".into()).spawn(move || work(asked, drawn, pack, token, pictures, by));
            let cores = cores();
            let to_pack = Arc::new(Mutex::new(to_pack));
            for _ in 0..(cores / 4).clamp(1, 4) {
                let (from, into, packing) = (to_pack.clone(), made_tx.clone(), shared.clone());
                let _ = std::thread::Builder::new().name("pre-render pack".into()).spawn(move || {
                    // Behind the frame on screen, as what draws them is.
                    wavy_render::priority::lower();
                    pack_frames(&from, &into, &packing);
                });
            }
            // Several at once, so a run of them is ready together: one by one,
            // the playhead passed the first before it was handed back.
            let to_unpack = Arc::new(Mutex::new(to_unpack));
            let unpackers = (cores / 3).clamp(2, 6);
            for _ in 0..unpackers {
                let (from, into) = (to_unpack.clone(), made_tx.clone());
                let _ = std::thread::Builder::new().name("pre-render unpack".into()).spawn(move || unpack_frames(&from, &into));
            }
            Worker { asks, unpack, made, awaited, seen: 0, run }
        })
    }

    /// The most the kept frames may take now: the cache's, or with it off that of
    /// the frames playing comes to.
    fn most(&self) -> usize {
        match wanted() {
            true if self.on_disk() => self.budget,
            true => self.budget.min(self.allowed),
            false => passing_budget(),
        }
    }

    /// How much of a cache on disk is kept in memory first (memoryFirstBytes), as
    /// long as there is memory for it.
    fn first(&self) -> u64 {
        memory_first().min(self.allowed as u64)
    }

    /// Looks at how much memory there is for the frames kept.
    fn look_at_memory(&mut self) {
        let most = if self.on_disk() { memory_first() as usize + hot_budget(self.budget) } else { self.budget };
        self.allowed = self.allowance.of(most, self.bytes - self.disk);
    }

    /// How many frames of the size drawn there is room for ahead of the playhead,
    /// where they are only passing.
    fn reach(&self) -> i32 {
        let frame_bytes = self.context.as_ref().map_or(1, |c| (c.size[0] * c.size[1] * 4).max(1));
        ((passing_budget() / frame_bytes) as i32).clamp(1, PASSING_SECONDS * self.fps.max(1))
    }

    /// How many frames ahead are enough to play in time from here: a second of
    /// them, or most of what there is room for.
    pub fn enough(&self, second: i32) -> i32 {
        if wanted() { second } else { second.min(self.reach() * 3 / 4).max(1) }
    }

    /// How the frames come from the lanes.
    pub fn coming_in(&self) -> ComingIn {
        let (ms, frames) = self.took.iter().fold((0.0, 0), |(ms, frames), &(took, of)| (ms + took, frames + of));
        let lanes = at_once(For::Playhead);
        ComingIn { frames: self.came, lanes, rate: (ms > 0.0).then(|| lanes as f64 * 1000.0 * frames as f64 / ms) }
    }

    /// How many frames after `at` are kept, one after another.
    pub fn there_after(&self, at: i32) -> usize {
        self.kept.range(at + 1..).map(|(&f, _)| f).zip(at + 1..).take_while(|(f, next)| f == next).count()
    }

    /// The most the kept frames may take.
    pub fn budget(&self) -> usize {
        self.budget
    }

    pub fn on_disk(&self) -> bool {
        self.shared.folder().is_some()
    }

    /// This session's folder on disk, when the cache is kept there.
    pub fn folder(&self) -> Option<PathBuf> {
        self.shared.folder()
    }

    pub fn light(&self) -> bool {
        self.shared.light.load(Ordering::Relaxed)
    }

    /// Light frames or exact ones: the other kind is not kept, so what is held
    /// goes.
    pub fn set_light(&mut self, light: bool) {
        settings::app_set("render", "cacheLight", &V::from(light));
        self.shared.light.store(light, Ordering::Relaxed);
        self.clear();
    }

    /// "Cache off" and the sizes: kept for the next start; off, nothing is kept
    /// nor drawn ahead at rest.
    pub fn set_budget(&mut self, bytes: usize) {
        on().store(bytes > 0, Ordering::Relaxed);
        settings::app_set("render", "preRender", &V::from(bytes > 0));
        if bytes == 0 {
            self.clear();
        } else {
            self.budget = bytes;
            settings::set_app_long("render", budget_key(self.on_disk()), bytes as i64);
        }
    }

    /// The same for this window alone, in megabytes: nothing is written down
    /// (`--cache`).
    pub fn this_time(&mut self, megabytes: usize) {
        on().store(megabytes > 0, Ordering::Relaxed);
        if megabytes > 0 {
            self.budget = megabytes << 20;
        }
    }

    /// The most a cache in this place may be given.
    pub fn ceiling(&self) -> u64 {
        match self.shared.folder() {
            Some(folder) => (64 * GIGABYTE).min(free_space(&folder).map_or(0, |free| free / 5 * 3)),
            None => maximum_memory_budget(),
        }
    }

    /// Where the person keeps the cache, and in which kind of frame, as the
    /// program starts.
    pub fn restore(&mut self) {
        // It used to start on disk whenever there was room, and a month of
        // editing took a percent of an SSD's life: once, back to memory.
        if settings::app_long("render", "cacheDefaults").unwrap_or(0) < 2 {
            settings::app_set("render", "cacheOnDisk", &V::from(false));
            settings::app_set("render", "cacheDefaults", &V::Int(2));
        }
        self.shared.light.store(settings::app_bool("render", "cacheLight").unwrap_or(false), Ordering::Relaxed);
        self.account_disk_writes();
        self.apply_location(settings::app_bool("render", "cacheOnDisk").unwrap_or(false), false);
    }

    /// Puts the cache in memory or on disk (applyCacheLocation), empty until it
    /// refills. `chosen`: asked for now, so a size of nothing becomes one.
    /// Why, where it could not go to disk.
    pub fn apply_location(&mut self, on_disk: bool, chosen: bool) -> Option<String> {
        self.clear();
        let folder = if on_disk { session_folder(&cache_base()) } else { None };
        let failed = (on_disk && folder.is_none()).then(|| "The cache folder cannot be used; keeping the cache in memory.".to_string());
        let on_disk = folder.is_some();
        let before = std::mem::replace(&mut *self.shared.folder.lock().unwrap_or_else(|e| e.into_inner()), folder);
        if let Some(before) = before.filter(|b| Some(b) != self.shared.folder().as_ref()) {
            let _ = std::fs::remove_dir_all(before);
        }
        self.budget = chosen_budget(on_disk, self.ceiling());
        if chosen && !wanted() {
            on().store(true, Ordering::Relaxed);
            settings::app_set("render", "preRender", &V::from(true));
        }
        failed
    }

    /// Today's writing counted, and how much more may go today.
    pub fn account_disk_writes(&mut self) -> Tally {
        let now = crate::autosave::clock::now();
        let today = now.get(..10).unwrap_or_default();
        let kept = match settings::app_get("render", "diskWrittenDay") {
            V::Str(t) => t.to_string(),
            _ => String::new(),
        };
        if kept != today {
            settings::app_set("render", "diskWrittenDay", &V::from(today));
            settings::set_app_long("render", "diskWrittenToday", 0);
        }
        let written = self.shared.written.load(Ordering::Relaxed);
        let fresh = written.saturating_sub(self.counted);
        self.counted = written;
        let count = |name: &str| settings::app_long("render", name).unwrap_or(0).max(0) as u64;
        let (day, total) = (count("diskWrittenToday") + fresh, count("diskWrittenTotal") + fresh);
        if fresh > 0 {
            settings::set_app_long("render", "diskWrittenToday", day as i64);
            settings::set_app_long("render", "diskWrittenTotal", total as i64);
        }
        let limit = settings::app_long("render", "diskWriteLimitGB").unwrap_or(5).max(0);
        let room = if limit > 0 { (limit as u64 * GIGABYTE) as i64 - day as i64 } else { i64::MAX };
        self.shared.room.store(room.max(0), Ordering::Relaxed);
        self.tally = Tally { today: day, session: written, total, limit };
        self.accounted = Some(Instant::now());
        self.tally
    }

    /// The count, made again every five seconds; true, once, as the day's
    /// limit is reached.
    pub fn disk_writes(&mut self) -> (Tally, bool) {
        let mut newly = false;
        if self.accounted.is_none_or(|at| at.elapsed() >= Duration::from_secs(5)) {
            let reached = self.account_disk_writes().reached();
            newly = reached && !self.limit_reported;
            self.limit_reported = reached;
        }
        (self.tally, newly)
    }

    /// The daily limit on writing, in gigabytes (0, none).
    pub fn set_write_limit(&mut self, gigabytes: i64) {
        settings::app_set("render", "diskWriteLimitGB", &V::Int(gigabytes as i32));
        self.limit_reported = false;
        self.accounted = None;
    }

    /// The size frames are kept at.
    pub fn target(&self) -> Option<[usize; 2]> {
        self.context.as_ref().map(|c| c.size)
    }

    /// Frames as if drawn ahead and kept, for the tests of playing.
    #[cfg(test)]
    pub fn keep_for_tests(&mut self, frames: std::ops::RangeInclusive<i32>) {
        let picture = Arc::new(Pixmap::new(1, 1).expect("a pixel"));
        for f in frames {
            self.insert(f, Kept::Hot(picture.clone()));
        }
    }

    /// Whether frame `f` is kept, of the Main as it was when last looked at.
    pub fn holds(&self, f: i32) -> bool {
        self.kept.contains_key(&f)
    }

    /// The kept frame at `frame` for `context`, if there is one.
    pub fn frame(&mut self, context: &Context, frame: f64) -> Option<Arc<Pixmap>> {
        if self.context.as_ref() != Some(context) || frame.fract() != 0.0 {
            return None;
        }
        let f = frame as i32;
        let picture = match self.kept.get(&f)? {
            Kept::Hot(p) => p.clone(),
            Kept::Packed(packed) => match self.shown.iter().find(|(n, _)| *n == f || self.kept.get(n).is_some_and(|k| k.shares(packed))) {
                Some((_, p)) => p.clone(),
                None => match packed.picture() {
                    Some(p) => {
                        let p = Arc::new(p);
                        self.remember(f, p.clone());
                        p
                    }
                    None => {
                        // Its file is gone: drawn again in its turn.
                        self.remove(f);
                        return None;
                    }
                },
            },
        };
        self.unpack_ahead(f);
        Some(picture)
    }

    /// The kept frame nearest to `frame`, where there is one less than `than`
    /// frames from it.
    pub fn nearest(&mut self, context: &Context, frame: f64, than: f64) -> Option<(f64, Arc<Pixmap>)> {
        let at = frame.round() as i32;
        let (before, after) = (self.kept.range(..=at).next_back(), self.kept.range(at..).next());
        let f = [before, after].into_iter().flatten().map(|(&f, _)| f).min_by_key(|f| (f - at).abs())?;
        let f = f64::from(f);
        let picture = ((f - frame).abs() < than).then(|| self.frame(context, f))??;
        Some((f, picture))
    }

    fn remember(&mut self, f: i32, picture: Arc<Pixmap>) {
        self.shown.retain(|(n, _)| *n != f);
        self.shown.push((f, picture));
        if self.shown.len() > UNPACKED {
            self.shown.remove(0);
        }
    }

    /// The frames after the one shown unpacked before they are wanted.
    fn unpack_ahead(&mut self, at: i32) {
        for f in at + 1..=at + AHEAD {
            self.unpack(f);
        }
    }

    /// The same before the one at the playhead is looked for, round the Main's
    /// end: playing, or as the playhead is dragged.
    pub fn prefetch(&mut self, at: i32, frames: i32) {
        let frames = frames.max(1);
        for step in 1..=AHEAD.min(frames) {
            self.unpack((at + step).rem_euclid(frames));
        }
    }

    fn unpack(&mut self, f: i32) {
        let Some(worker) = &self.worker else { return };
        if let Some(Kept::Packed(packed)) = self.kept.get(&f) {
            // Not where the same picture is unpacked, or about to be.
            let at_hand = |n: i32| n == f || self.kept.get(&n).is_some_and(|k| k.shares(packed));
            if !self.unpacking.iter().any(|&n| at_hand(n)) && !self.shown.iter().any(|(n, _)| at_hand(*n)) && worker.unpack.send((f, self.context_id, packed.clone())).is_ok() {
                self.unpacking.push(f);
            }
        }
    }

    fn insert(&mut self, f: i32, kept: Kept) {
        self.remove(f);
        let holders = self.holders.entry(kept.address()).or_insert(0);
        *holders += 1;
        if *holders == 1 {
            self.bytes += kept.bytes();
            match &kept {
                Kept::Hot(_) => self.hot += kept.bytes(),
                Kept::Packed(p) => {
                    self.packed += 1;
                    if p.on_disk() {
                        self.disk += kept.bytes();
                    }
                }
            }
        }
        self.kept.insert(f, kept);
    }

    fn remove(&mut self, f: i32) {
        let Some(kept) = self.kept.remove(&f) else { return };
        self.shown.retain(|(n, _)| *n != f);
        let address = kept.address();
        let Some(holders) = self.holders.get_mut(&address) else { return };
        *holders -= 1;
        if *holders > 0 {
            return;
        }
        self.holders.remove(&address);
        self.bytes -= kept.bytes();
        match &kept {
            Kept::Hot(_) => self.hot -= kept.bytes(),
            Kept::Packed(p) => {
                self.packed -= 1;
                if p.on_disk() {
                    self.disk -= kept.bytes();
                }
            }
        }
    }

    fn update_spill(&self) {
        let in_memory = self.bytes - self.disk - self.hot;
        self.shared.spill_needed.store(in_memory as u64 >= self.first(), Ordering::Relaxed);
    }

    /// The frames kept now, as runs [first, last]: none with the cache off, where
    /// they are gone as soon as they are shown.
    pub fn kept_runs(&self) -> Vec<(i32, i32)> {
        let mut runs: Vec<(i32, i32)> = Vec::new();
        if !wanted() {
            return runs;
        }
        for &f in self.kept.keys() {
            match runs.last_mut() {
                Some(r) if r.1 + 1 == f => r.1 = f,
                _ => runs.push((f, f)),
            }
        }
        runs
    }

    /// How many frames are kept, and their bytes (those in files too).
    pub fn held(&self) -> (usize, usize) {
        (self.kept.len(), self.bytes)
    }

    /// The same as the person is told it: with the cache off nothing is kept.
    pub fn told(&self) -> (usize, usize) {
        if wanted() { self.held() } else { (0, 0) }
    }

    /// Whether frames are being made now.
    pub fn caching(&self) -> Option<&'static str> {
        self.running.map(|_| if self.playing { "caching ahead" } else { "caching" })
    }

    /// Every kept frame let go (Clear Cache), and the worker's run stopped.
    pub fn clear(&mut self) -> (usize, usize) {
        let held = self.held();
        self.kept.clear();
        self.holders.clear();
        (self.bytes, self.disk, self.hot, self.packed) = (0, 0, 0, 0);
        self.shown.clear();
        self.unpacking.clear();
        self.context = None;
        self.shared.context.store(0, Ordering::Relaxed);
        self.shared.spill_needed.store(false, Ordering::Relaxed);
        self.stop();
        // The frames under way too: nobody wants them any more, and whoever
        // changed what they are of waits for the card.
        self.given_up.store(true, Ordering::Relaxed);
        self.hand_rests();
        held
    }

    /// Not on their way any more.
    fn arrived(&mut self, frames: &[i32]) {
        self.asked.retain(|f| !frames.contains(f));
        self.coming.retain(|f| !frames.contains(f));
        if let Some((_, scouts)) = &mut self.scouts {
            scouts.retain(|f| !frames.contains(f));
        }
    }

    /// The frames drawn ahead of a hand given up: the one it rests on is wanted
    /// before any of them.
    fn hand_rests(&mut self) {
        if !self.ahead.is_empty() {
            std::mem::take(&mut self.let_go).store(true, Ordering::Relaxed);
            self.ahead.clear();
        }
    }

    /// The next frame asked of the lanes for a playhead moved by hand, once it is
    /// time for one: where that will be when it is drawn.
    fn draw_ahead_of(&mut self, speed: f64, at: f64, range: (i32, i32), size: [u32; 2]) {
        if self.running.is_some() || !self.coming.is_empty() {
            // (Frames after the one it was on.)
            self.given_up.store(true, Ordering::Relaxed);
            self.stop();
        }
        if self.pace.takes().is_none() {
            // (Going by the last ones drawn, though the first of all take longer.)
            self.pace.took(if self.frame_ms > 0.0 { self.frame_ms.min(250.0) } else { 100.0 });
        }
        let takes = self.pace.takes().map_or(100.0, |t| t.as_secs_f64() * 1000.0);
        let lanes = at_once(For::Rest);
        let there = |frames: std::ops::RangeInclusive<i32>| self.ahead.iter().any(|f| frames.contains(f)) || self.kept.range(frames).next().is_some();
        let Some(f) = crate::scrub::aim(at, speed, (takes, takes / lanes as f64), range, there) else { return };
        if self.pace.due(self.ahead.len(), lanes) {
            let ask = Ask::One(f, size, self.context_id, self.let_go.clone());
            let _ = self.worker().asks.send(ask);
            self.ahead.push(f);
        }
    }

    fn stop(&mut self) {
        if let Some(w) = &self.worker {
            w.run.store(0, Ordering::SeqCst);
        }
        self.running = None;
        self.coming.clear();
    }

    /// What the threads have made by now taken in; `frame` the playhead, `first`..`last`
    /// the frames it plays through. Whether any frame has come. Before the playhead goes
    /// on (`playback::advance`), too: one that came since the last pass is there for this.
    pub fn take_in(&mut self, frame: f64, first: i32, last: i32) -> bool {
        let mut arrived = false;
        let Some(w) = self.worker.as_mut() else { return false };
        // (Counted before: what comes meanwhile is taken in, or seen to have come.)
        w.seen = w.awaited.come.load(Ordering::SeqCst);
        let made: Vec<Made> = w.made.try_iter().collect();
        for m in made {
            match m {
                Made::Frame(frames, id, picture, ms) if id == self.context_id => {
                    self.timed = (self.timed.0 + ms, self.timed.1 + 1);
                    #[cfg(test)]
                    {
                        self.drawn += 1;
                    }
                    self.frame_ms = self.timed.0 / f64::from(self.timed.1);
                    if frames.iter().any(|f| self.ahead.contains(f)) {
                        self.pace.took(ms);
                        self.ahead.retain(|f| !frames.contains(f));
                    }
                    self.arrived(&frames);
                    self.came += frames.len() as u64;
                    self.took.push_back((ms, frames.len()));
                    if self.took.len() > 2 * at_once(For::Playhead) {
                        self.took.pop_front();
                    }
                    for f in frames {
                        self.insert(f, Kept::Hot(picture.clone()));
                    }
                    arrived = true;
                }
                // (Given up, they are not those that were asked for since.)
                Made::Lost(frames, id, stop) if id == self.context_id && !stop.load(Ordering::Relaxed) => {
                    self.arrived(&frames);
                    self.ahead.retain(|f| !frames.contains(f));
                    arrived = true;
                }
                Made::Packed(frames, id, picture, packed) if id == self.context_id => {
                    let mut near = None;
                    for f in frames {
                        if !matches!(self.kept.get(&f), Some(Kept::Hot(p)) if Arc::ptr_eq(p, &picture)) {
                            continue;
                        }
                        self.insert(f, Kept::Packed(packed.clone()));
                        if (f - frame.floor() as i32).rem_euclid((last - first + 1).max(1)) <= AHEAD {
                            near = near.or(Some(f));
                        }
                    }
                    // One about to be shown stays unpacked too: unpacked again
                    // as the playhead arrived, it held up the window.
                    if let Some(f) = near {
                        self.remember(f, picture);
                    }
                }
                Made::Unpacked(f, id, picture) if id == self.context_id => {
                    self.unpacking.retain(|&n| n != f);
                    if let Some(picture) = picture {
                        self.remember(f, picture);
                    }
                }
                Made::Done(run, left) if self.running == Some(run) => {
                    self.running = None;
                    self.coming.extend(self.asked.drain(..).filter(|f| !left.contains(f)));
                }
                _ => {}
            }
        }
        arrived
    }

    /// The playhead waits for frame `f`: the window is woken once it has come, or at once
    /// where it may have by now.
    pub fn wake_for(&self, f: i32, ctx: &egui::Context) {
        if self.worker.as_ref().is_some_and(|w| !w.awaited.wait(f, w.seen, ctx)) {
            once(ctx);
        }
    }

    /// Each moment of the viewer: what the threads made taken in, and the
    /// next frames to draw asked of the worker. `scene` is what the viewer
    /// shows, `frame` the playhead, `playing` whether it moves,
    /// `first`..`last` the frames it plays through.
    #[allow(clippy::too_many_arguments)]
    pub fn tick(&mut self, ctx: &egui::Context, context: Context, scene: &mut dyn FnMut() -> Scene, packs: &Arc<Packs>, frame: f64, playing: bool, every: i32, first: i32, last: i32) {
        self.playing = playing;
        let passing = !wanted();
        self.shared.passing.store(passing, Ordering::Relaxed);
        if passing && !(playing && self.awaited) && self.hand.is_none() {
            // The cache off, and no playhead that waits for a frame.
            if self.context.is_some() {
                self.clear();
            }
            if let Some(w) = &self.worker {
                w.made.try_iter().for_each(drop);
            }
            return;
        }
        let held = ctx.dragged_id().is_some() || ctx.input(|i| i.pointer.any_down());
        if held {
            self.held = Some(Instant::now());
        }
        self.shared.spill_allowed.store(!playing, Ordering::Relaxed);
        if self.context.as_ref() != Some(&context) {
            // Drawn for something else: let go.
            self.clear();
            self.context = Some(context.clone());
            self.context_id += 1;
            self.shared.context.store(self.context_id, Ordering::Relaxed);
            self.settled = Instant::now();
            // (What letting go of it changes yet comes right after.)
            self.by_hand = self.held.is_some_and(|at| at.elapsed() < LET_GO);
            self.scene_sent = false;
            self.scouts = None;
        }
        let arrived = self.take_in(frame, first, last);
        if let Some(w) = &self.worker {
            w.awaited.in_time.store(self.in_time, Ordering::Relaxed);
        }
        self.look_at_memory();
        self.update_spill();
        let fps = self.fps.max(1);
        let at = frame.floor() as i32;
        self.make_room(at, (first, last), every);
        let frame_bytes = (context.size[0] * context.size[1] * 4).max(1);
        let most = self.most();
        if passing && playing {
            // Shown, and not one of those the playhead comes to next: gone.
            let (span, reach) = ((last - first + 1).max(1), self.reach());
            let past: Vec<i32> = self.kept.keys().copied().filter(|&f| f < first || f > last || (f - at).rem_euclid(span) >= reach).collect();
            past.into_iter().for_each(|f| self.remove(f));
        }
        // On disk, playing writes nothing: the frames ahead are kept in the
        // memory part, which makes its room from those gone past.
        if playing && self.on_disk() && !passing {
            let in_memory = (self.bytes - self.disk) as u64;
            let mut over = (in_memory + 8 * frame_bytes as u64).saturating_sub((memory_first() + hot_budget(self.budget) as u64).min(self.allowed as u64));
            let from = if over > 0 { self.behind_from(at, (first, last), every) } else { at };
            let behind: Vec<i32> = self.kept.range(from..at).filter(|(_, k)| !matches!(k, Kept::Packed(p) if p.on_disk())).map(|(&f, _)| f).collect();
            for f in behind {
                if over == 0 {
                    break;
                }
                over = over.saturating_sub(self.kept.get(&f).map_or(0, |k| k.bytes()) as u64);
                self.remove(f);
            }
        }
        // (Playing goes by its own clock, which knows what is there.)
        if arrived && !playing {
            ctx.request_repaint();
        }
        // Not while an edit is still moving. What a hand has let go of moves no
        // more: once that is seen as it is, on to what comes after it.
        let quiet = playing || (self.by_hand && !held && self.exact) || self.settled.elapsed() >= Duration::from_millis(300);
        if !quiet {
            ctx.request_repaint_after(Duration::from_millis(100));
            return;
        }
        // Moved by hand: the frames it will come to, for as long as it moves.
        let by_hand = self.hand.filter(|_| !playing);
        if by_hand.is_none() {
            self.hand_rests();
        }
        let horizon = if passing { self.reach() } else { (HORIZON_SECONDS * fps).max(1) };
        let kind = match () {
            _ if !playing => For::Rest,
            _ if self.awaited => For::Playhead,
            _ => For::Clock,
        };
        wavy_render::card::waited_for(kind == For::Playhead);
        // The run going on is left to it for as long as what the playhead comes to
        // first is under way, or next; at rest also while what playing begins with
        // is there. One by the clock ends by itself.
        let reserve = RESERVE_SECONDS * fps;
        if self.running.is_some() && by_hand.is_none() {
            let next = next_frames(at, (first, last), 1, horizon, |f| !self.kept.contains_key(&f) && crate::playback::shows(f, first, every)).first().copied();
            let soon = |f: i32| self.coming.contains(&f) || self.asked.iter().take(2 * at_once(kind)).any(|&g| g == f);
            let enough = next.is_none_or(|f| (f - at).rem_euclid((last - first + 1).max(1)) >= reserve);
            let soon = next.is_none_or(soon);
            let goes_on = match kind {
                _ if self.kind == For::Clock => true,
                For::Rest => soon || enough,
                _ => soon && self.kind == kind,
            };
            if goes_on || soon || enough {
                // Asked for in another order than it is wanted in now -- as playing
                // begins where it stood --, it ends with what the lanes have: that is
                // on its way, and the next run goes on from there.
                if let Some(w) = self.worker.as_ref().filter(|_| !goes_on) {
                    w.run.store(0, Ordering::SeqCst);
                }
                ctx.request_repaint_after(Duration::from_millis(50));
                return;
            }
            // Gone elsewhere, the lanes begin there at once.
            if self.kind.every_one() && kind.every_one() {
                self.given_up.store(true, Ordering::Relaxed);
            }
            self.stop();
        }
        // Not ahead of the packing: what waits as rendered is bounded.
        if self.hot >= hot_budget(most) {
            ctx.request_repaint_after(Duration::from_millis(50));
            return;
        }
        // The next frames not kept, from just ahead of the playhead: while
        // playing, those it will reach after they are made (as far as the
        // playhead moves while a lane draws one, and a tick to hand it over).
        let lead = match () {
            _ if !playing || self.awaited => 0,
            _ if self.frame_ms > 0.0 => 1 + ((self.frame_ms + 1000.0 / f64::from(fps)) * f64::from(fps) / 1000.0).ceil() as i32,
            _ => 1,
        };
        // How big one is kept: as those packed, or as rendered until there are
        // some.
        let each = if self.packed > 0 { ((self.bytes - self.hot) / self.packed).max(1) } else { frame_bytes };
        // Room for the next run, made from the frames the playhead left
        // furthest behind (dropBehind).
        if !passing && most.saturating_sub(self.bytes) / each < RUN {
            let from = self.behind_from(at, (first, last), every).clamp(first.min(at), at);
            while most.saturating_sub(self.bytes) / each < RUN {
                let Some(oldest) = self.kept.range(from..at).next().map(|(&f, _)| f) else { break };
                self.remove(oldest);
            }
        }
        // No more than fit: kept, and as rendered until the packing has been.
        let unpacked = (hot_budget(most).saturating_sub(self.hot) / frame_bytes).max(1);
        let mut room = (most.saturating_sub(self.bytes) / each).min(unpacked);
        if passing {
            // Nor more than are to be ahead, those on their way with them.
            room = room.min((self.reach() as usize).saturating_sub(self.kept.len())).saturating_sub(self.coming.len());
        }
        if let Some(speed) = by_hand {
            self.tidied = false;
            self.tell(&context, scene, packs, ctx);
            if room > 0 {
                self.draw_ahead_of(speed, frame, (first, last), context.size.map(|v| v as u32));
            }
            ctx.request_repaint_after(Duration::from_millis(8));
            return;
        }
        // Playing every 2nd to 5th frame, the ones in between are never shown.
        // At rest, what playing begins with, and then a look everywhere: with room
        // for more than that, for none is let go for it.
        let look = kind == For::Rest && most.saturating_sub(self.bytes) / each >= QUEUE;
        if look {
            self.tell(&context, scene, packs, ctx);
            if self.scouts.as_ref().is_none_or(|(range, _)| *range != (first, last)) {
                self.scouts = Some(((first, last), scouts((first, last), at_once(kind))));
            }
        }
        let missing = |f: i32| !self.kept.contains_key(&f) && !self.coming.contains(&f) && (!playing || crate::playback::shows(f, first, every));
        let mut wanted = Vec::new();
        if look {
            wanted = next_frames(at, (first, last), QUEUE.min(room), reserve, missing);
            let scouts = self.scouts.iter().flat_map(|(_, scouts)| scouts).copied().filter(|&f| missing(f) && !self.films.iter().any(|&(from, to)| (from..to).contains(&f64::from(f))));
            let more: Vec<i32> = scouts.filter(|f| !wanted.contains(f)).collect();
            wanted.extend(more);
        }
        let more = next_frames(at + lead, (first, last), QUEUE.min(room), horizon, |f| missing(f) && !wanted.contains(&f));
        wanted.extend(more);
        wanted.truncate(QUEUE.min(room));
        if wanted.is_empty() && !self.coming.is_empty() {
            ctx.request_repaint_after(Duration::from_millis(50));
            return;
        }
        if wanted.is_empty() {
            // (Aside: giving back so much memory takes a while.)
            if !playing && !std::mem::replace(&mut self.tidied, true) {
                let pictures = self.pictures.clone();
                let _ = std::thread::Builder::new().name("pre-render tidy".into()).spawn(move || pictures.tidy());
            }
            return;
        }
        self.tidied = false;
        let id = self.context_id;
        self.tell(&context, scene, packs, ctx);
        let at_once = at_once(kind);
        self.kind = kind;
        self.asked = wanted.clone();
        self.timed = (0.0, 0);
        let run = self.next_run;
        self.next_run += 1;
        let size = [context.size[0] as u32, context.size[1] as u32];
        // (One flag for all that is under way, of this run or of those before.)
        if self.given_up.load(Ordering::Relaxed) {
            self.given_up = Arc::default();
        }
        let stop = self.given_up.clone();
        let w = self.worker();
        w.run.store(run, Ordering::SeqCst);
        let _ = w.asks.send(Ask::Frames(wanted, size, id, run, at_once, kind, stop));
        self.running = Some(run);
        ctx.request_repaint_after(Duration::from_millis(50));
    }

    /// The worker told the Main it draws from now on, where it is not yet.
    fn tell(&mut self, context: &Context, scene: &mut dyn FnMut() -> Scene, packs: &Arc<Packs>, ctx: &egui::Context) {
        if !std::mem::replace(&mut self.scene_sent, true) {
            let snapshot = Arc::new(scene());
            self.fps = snapshot.fps;
            let shown = wavy_render::instances::expand(&snapshot);
            self.films = shown.layers.iter().filter(|l| l.kind == "video" && l.visible).map(|l| (l.start, l.start + l.duration)).collect();
            let ask = Ask::Scene(snapshot, packs.clone(), self.context_id, ctx.clone(), context.files);
            let _ = self.worker().asks.send(ask);
        }
    }

    /// From which frame on those before `at` are left behind. All of them are, but where
    /// every frame up to the end of the play range is there: from that the playhead goes on
    /// at its beginning, and what is there of that is what it comes to next.
    fn behind_from(&self, at: i32, (first, last): (i32, i32), every: i32) -> i32 {
        let there = |f: i32| self.kept.contains_key(&f) || !crate::playback::shows(f, first, every) || self.coming.contains(&f);
        if (at..=last).all(there) { (first..at).find(|&f| !there(f)).unwrap_or(at) } else { i32::MIN }
    }

    /// Past the budget: the frames the playhead left furthest behind let go
    /// first, then those furthest ahead.
    fn make_room(&mut self, at: i32, (first, last): (i32, i32), every: i32) {
        if self.bytes <= self.most() {
            return;
        }
        let from = self.behind_from(at, (first, last), every).min(at);
        while self.bytes > self.most() {
            let behind = self.kept.range(from..at).next().map(|(&f, _)| f);
            let ahead = || self.kept.range(..at).next_back().or_else(|| self.kept.range(at..=last.max(at)).next_back()).map(|(&f, _)| f);
            let Some(v) = behind.or_else(ahead).or_else(|| self.kept.keys().next_back().copied()) else { break };
            self.remove(v);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use wavy_core::project::{slot, Layer};

    fn scene() -> Scene {
        let mut s = Scene { width: 320, height: 180, fps: 30, frames: 60, ..Scene::default() };
        let mut l = Layer::new();
        l.kind = "shape".into();
        l.shape_kind = "rect".into();
        l.duration = 60.0;
        l.p[slot::POSITION_X].base = 160.0;
        l.p[slot::POSITION_Y].base = 90.0;
        l.p[slot::ROTATION].keys.edit(|list| {
            wavy_core::keys::set(list, 0.0, 0.0);
            wavy_core::keys::set(list, 59.0, 90.0);
        });
        s.layers.push(Arc::new(l));
        s
    }

    #[test]
    fn frames_drawn_ahead_and_let_go() {
        let s = scene();
        let packs = Arc::new(Packs::default());
        let ctx = egui::Context::default();
        let mut p = PreRender::default();
        p.budget = 64 << 20;
        let context = Context { changes: 1, size: [320, 180], group: Wtf8::new(), packs: 1, files: 0 };
        let began = Instant::now();
        // Twelve kept, and frame 12 among them: on a busy machine a frame
        // nearer the playhead can still be under way when twelve are done.
        while (p.held().0 < 12 || p.frame(&context, 12.0).is_none()) && began.elapsed() < Duration::from_secs(20) {
            p.tick(&ctx, context.clone(), &mut || s.clone(), &packs, 10.0, false, 1, 0, 59);
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(p.held().0 >= 12, "frames kept: {}", p.held().0);
        // A kept frame is the frame as the viewer would draw it.
        let kept = p.frame(&context, 12.0).expect("frame 12 kept");
        let mut r = wavy_render::Renderer::new();
        r.set_packs(packs.clone());
        let drawn = r.render(&s, 12.0, 320, 180);
        assert_eq!(kept.data(), drawn.data());
        // Nothing for another context.
        let edited = Context { changes: 2, ..context.clone() };
        assert!(p.frame(&edited, 12.0).is_none());
        p.tick(&ctx, edited, &mut || s.clone(), &packs, 10.0, false, 1, 0, 59);
        assert_eq!(p.held().0, 0, "let go when the Main changed");
    }

    /// A still Main: drawn once, the one picture standing for every frame and
    /// counted once.
    #[test]
    fn frames_that_look_alike_share_one_picture() {
        let mut s = scene();
        Arc::make_mut(&mut s.layers[0]).p[slot::ROTATION].keys.edit(|list| list.clear());
        let packs = Arc::new(Packs::default());
        let ctx = egui::Context::default();
        let mut p = PreRender::default();
        p.budget = 64 << 20;
        let context = Context { changes: 1, size: [320, 180], group: Wtf8::new(), packs: 1, files: 0 };
        let began = Instant::now();
        while p.held().0 < 60 && began.elapsed() < Duration::from_secs(20) {
            p.tick(&ctx, context.clone(), &mut || s.clone(), &packs, 10.0, false, 1, 0, 59);
            std::thread::sleep(Duration::from_millis(20));
        }
        let (frames, bytes) = p.held();
        assert!(frames == 60 && bytes <= 320 * 180 * 4, "{frames} frames, {bytes} bytes");
        let (early, late) = (p.frame(&context, 12.0).expect("kept"), p.frame(&context, 41.0).expect("kept"));
        assert_eq!(early.data(), late.data());
        p.clear();
        assert_eq!(p.held(), (0, 0));
    }

    /// Run after run: each frame is drawn once, those on their way as a run ends
    /// too, and all of them come -- also where playing begins halfway: what is
    /// under way as the key is pressed is what the playhead comes to first.
    #[test]
    fn no_frame_is_drawn_twice() {
        let mut s = scene();
        s.frames = 600;
        let l = Arc::make_mut(&mut s.layers[0]);
        l.duration = 600.0;
        l.p[slot::ROTATION].keys.edit(|list| wavy_core::keys::set(list, 599.0, 700.0));
        let packs = Arc::new(Packs::default());
        let ctx = egui::Context::default();
        for halfway in [600, 100] {
            let mut p = PreRender::default();
            p.budget = 512 << 20;
            p.awaited = true;
            let context = Context { changes: 1, size: [320, 180], group: Wtf8::new(), packs: 1, files: 0 };
            let (began, mut runs) = (Instant::now(), BTreeSet::new());
            while p.held().0 < 600 && began.elapsed() < Duration::from_secs(30) {
                let playing = p.held().0 >= halfway;
                p.tick(&ctx, context.clone(), &mut || s.clone(), &packs, 10.0, playing, 1, 0, 599);
                runs.extend(p.running);
                std::thread::sleep(Duration::from_millis(1));
            }
            let drawn = p.drawn;
            assert_eq!(p.held().0, 600);
            assert!(runs.len() > 1, "in one run");
            assert_eq!(drawn, 600);
        }
    }

    /// Near the end of a film that there is not room for all of, what is drawn ahead goes on
    /// at the beginning, and stays: let go for the next of it, those frames were drawn over
    /// and over for as long as the playhead was there, and piled up where they are packed.
    #[test]
    fn what_comes_after_the_end_is_not_let_go() {
        let mut s = scene();
        s.frames = 600;
        let l = Arc::make_mut(&mut s.layers[0]);
        l.duration = 600.0;
        l.p[slot::ROTATION].keys.edit(|list| wavy_core::keys::set(list, 599.0, 700.0));
        let packs = Arc::new(Packs::default());
        let ctx = egui::Context::default();
        for playing in [true, false] {
            let mut p = PreRender::default();
            // (Room for some two hundred of them: four at a time as rendered.)
            p.budget = 1 << 20;
            p.awaited = true;
            let context = Context { changes: 1, size: [320, 180], group: Wtf8::new(), packs: 1, files: 0 };
            let tick = |p: &mut PreRender, at: f64, least: Duration, until: &dyn Fn(&PreRender) -> bool| {
                let began = Instant::now();
                while began.elapsed() < least || (!until(p) && began.elapsed() < Duration::from_secs(20)) {
                    p.tick(&ctx, context.clone(), &mut || s.clone(), &packs, at, playing, 1, 0, 599);
                    std::thread::sleep(Duration::from_millis(1));
                }
            };
            // Played from here to there, as many frames behind as there is room for.
            for at in (300..560).step_by(20) {
                tick(&mut p, f64::from(at), Duration::ZERO, &|p| (at..at + 20).all(|f| p.holds(f)));
            }
            tick(&mut p, 560.0, Duration::from_millis(800), &|p| (560..600).chain(0..12).all(|f| p.holds(f)));
            assert!((560..600).chain(0..12).all(|f| p.holds(f)), "those up to the end and the next are there: {:?}", p.kept_runs());
            // (A slow computer still fills what room is left by then: once it rests.)
            let (began, mut drawn) = (Instant::now(), None);
            while drawn.replace(p.drawn) != Some(p.drawn) && began.elapsed() < Duration::from_secs(20) {
                tick(&mut p, 560.0, Duration::from_millis(400), &|_| true);
            }
            let (drawn, kept) = (p.drawn, p.kept_runs());
            tick(&mut p, 560.0, Duration::from_millis(800), &|_| true);
            assert!(p.drawn <= drawn + 12, "{} frames more were drawn for a playhead that stands (playing {playing}): {kept:?}, then {:?}", p.drawn - drawn, p.kept_runs());
            assert!(p.held().1 <= p.budget, "{:?}", p.held());
        }
    }

    /// What a run given up lost is not what has been asked for since, the same
    /// frames though they may be: they would be asked for, given up and lost
    /// again, over and over.
    #[test]
    fn given_up_is_not_lost() {
        let s = scene();
        let packs = Arc::new(Packs::default());
        let ctx = egui::Context::default();
        let ((asks, asked), (unpack, _unpack), (tell, made)) = (channel(), channel(), channel());
        let mut p = PreRender::default();
        p.budget = 64 << 20;
        p.worker = Some(Worker { asks, unpack, made, awaited: Arc::default(), seen: 0, run: Arc::default() });
        let context = Context { changes: 1, size: [320, 180], group: Wtf8::new(), packs: 1, files: 0 };
        let runs = |p: &mut PreRender, at: f64| {
            p.tick(&ctx, context.clone(), &mut || s.clone(), &packs, at, false, 1, 0, 59);
            asked.try_iter().filter_map(|ask| if let Ask::Frames(frames, _, id, .., stop) = ask { Some((frames[0], id, stop)) } else { None }).collect::<Vec<_>>()
        };
        assert!(runs(&mut p, 10.0).is_empty(), "while an edit is moving");
        std::thread::sleep(Duration::from_millis(320));
        let first = runs(&mut p, 10.0).pop().expect("asked for");
        let second = runs(&mut p, 40.0).pop().expect("asked for elsewhere");
        assert_eq!((first.0, second.0), (10, 40));
        assert!(first.2.load(Ordering::Relaxed) && !second.2.load(Ordering::Relaxed));
        // What the lanes were at comes back lost: it is on its way all the same.
        tell.send(Made::Lost((40..60).collect(), first.1, first.2)).unwrap();
        assert!(runs(&mut p, 40.0).is_empty());
        // Lost by itself, it is asked for again.
        tell.send(Made::Lost((40..60).collect(), second.1, second.2)).unwrap();
        assert_eq!(runs(&mut p, 40.0).first().map(|run| run.0), Some(40));
    }

    /// The window is woken by the frame it waits for, once, by no other, and at once where
    /// that may have come while it was about to wait.
    #[test]
    fn the_frame_waited_for_wakes_the_window() {
        let ctx = egui::Context::default();
        let woken = Arc::new(AtomicU64::new(0));
        let count = woken.clone();
        ctx.set_request_repaint_callback(move |_| {
            count.fetch_add(1, Ordering::SeqCst);
        });
        let awaited = Awaited::default();
        // How often it is woken as these come, painted until nothing else asks for it.
        let wakes = |frames: &[i32]| {
            (0..4).for_each(|_| drop(ctx.run_ui(Default::default(), |_| {})));
            woken.store(0, Ordering::SeqCst);
            awaited.came(frames);
            woken.load(Ordering::SeqCst)
        };
        assert_eq!(wakes(&[4, 5]), 0);
        assert!(!awaited.wait(5, 0, &ctx), "it came before it was waited for");
        assert!(awaited.wait(5, 1, &ctx));
        assert_eq!((wakes(&[3]), wakes(&[4, 5]), wakes(&[5])), (0, 1, 0));
        assert!(awaited.wait(0, 4, &ctx));
        assert_eq!((wakes(&[1]), wakes(&[0])), (0, 1), "the first frame is one like any other");

        // What has come is there as soon as the playhead looks, before the viewer does.
        let ((asks, _asked), (unpack, _unpack), (tell, made)) = (channel(), channel(), channel());
        let mut p = PreRender::default();
        p.worker = Some(Worker { asks, unpack, made, awaited: Arc::default(), seen: 0, run: Arc::default() });
        tell.send(Made::Frame(vec![7], p.context_id, Arc::new(Pixmap::new(2, 2).unwrap()), 5.0)).unwrap();
        assert!(!p.holds(7) && p.take_in(6.0, 0, 59) && p.holds(7));
        assert!(!p.take_in(6.0, 0, 59));
    }

    /// Each place once, two frames of it, well apart from the first on.
    #[test]
    fn scouts_are_everywhere_soon() {
        let all = scouts((0, 1289), 8);
        assert_eq!(all.len(), 80);
        assert_eq!(all.iter().collect::<BTreeSet<_>>().len(), 80);
        assert!(all.iter().all(|f| (0..1290).contains(f)));
        assert_eq!(all[..8].iter().map(|f| f + 1).collect::<Vec<_>>(), all[8..16]);
        let mut some = all[..8].to_vec();
        some.sort();
        assert!(some[0] < 200 && some[7] > 1000 && some.windows(2).all(|w| (90..300).contains(&(w[1] - w[0]))), "{some:?}");
        // None closer than so far apart, and no more than so many places.
        assert_eq!((scouts((10, 30), 8).len(), scouts((10, 41), 8)), (0, vec![26, 27]));
        assert!(scouts((0, 99_999), 8).len() <= 2 * (PLACES as usize + 1));
    }

    #[test]
    fn asked_from_the_playhead_round_the_range() {
        let all = next_frames(10, (0, 59), 240, 900, |_| true);
        assert_eq!((all.len(), &all[..3], all.last()), (60, &[10, 11, 12][..], Some(&9)));
        assert_eq!(next_frames(58, (0, 59), 4, 900, |f| f != 0), [58, 59, 1, 2]);
        assert_eq!(next_frames(65, (20, 39), 3, 900, |_| true), [25, 26, 27]);
    }

    /// The memory part full, a packed frame goes to a file, comes back as it
    /// was, and takes its file with it when let go.
    #[test]
    fn packed_frames_spill_to_files() {
        let folder = std::env::temp_dir().join(format!("wavy-spill-test-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let shared = Shared::default();
        *shared.folder.lock().unwrap() = Some(folder.clone());
        shared.spill_allowed.store(true, Ordering::Relaxed);
        shared.spill_needed.store(true, Ordering::Relaxed);
        shared.room.store(1 << 30, Ordering::Relaxed);
        let mut picture = Pixmap::new(64, 32).unwrap();
        picture.fill(tiny_skia::Color::from_rgba8(10, 120, 200, 255));
        let packed = Packed::make(&picture, &shared);
        assert!(packed.on_disk());
        assert_eq!(shared.written.load(Ordering::Relaxed), packed.length as u64);
        assert_eq!(shared.room.load(Ordering::Relaxed), (1 << 30) - packed.length as i64);
        assert_eq!(packed.picture().expect("read back").data(), picture.data());
        drop(packed);
        let began = Instant::now();
        while std::fs::read_dir(&folder).unwrap().count() > 0 && began.elapsed() < Duration::from_secs(10) {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(std::fs::read_dir(&folder).unwrap().count(), 0, "the file went with it");
        // Past the day's room, it stays in memory.
        shared.room.store(0, Ordering::Relaxed);
        assert!(!Packed::make(&picture, &shared).on_disk());
        let _ = std::fs::remove_dir_all(folder);
    }

    /// Only the folders of programs no longer running go.
    #[test]
    fn stale_session_folders_are_cleared() {
        let base = std::env::temp_dir().join(format!("wavy-session-test-{}", std::process::id()));
        let (gone, mine, other) = (base.join("session-4294967000"), base.join(format!("session-{}", std::process::id())), base.join("kept"));
        for f in [&gone, &mine, &other] {
            std::fs::create_dir_all(f).unwrap();
            std::fs::write(f.join("f1.bin"), [0u8; 100]).unwrap();
        }
        assert_eq!(clear_stale_session_folders(&base, None), 100);
        assert!(!gone.exists() && mine.exists() && other.exists());
        let _ = std::fs::remove_dir_all(base);
    }
}

/// The worker: what it is asked handed out to lanes, each frame whole on one
/// thread and several at once (renderPreRenderBatch) -- the same cores
/// drawing different frames never wait on one another. A video's footage is
/// decoded here, in turn, so its reader reads on rather than seeking.
fn work(asked: Receiver<Ask>, made: Sender<Made>, pack: Sender<Drawn>, run: Arc<AtomicU64>, pictures: wavy_render::Pictures, awaited: Arc<Awaited>) {
    // Half the processor, and behind, for the frames drawn here.
    let _workers = wavy_render::share::join_workers_behind(0.5);
    let mut here = wavy_render::Renderer::new();
    here.share_pictures(&pictures);
    // Behind the frame on screen: no threads of its own for a frame's blur.
    here.set_sample_lanes(false);
    // (As many as there ever are: the card may be switched on and off.)
    let total = cores().clamp(1, 10).max(at_once(For::Clock));
    let (free_again, freed) = channel::<usize>();
    // What the lanes have drawn, waited for by none of them: as many more as
    // there are of them may be on their way.
    let (coming, come) = sync_channel::<Coming>(total);
    let (into, to_pack, by) = (made.clone(), pack.clone(), awaited.clone());
    let _ = std::thread::Builder::new().name("pre-render take in".into()).spawn(move || take_in(come, &into, &to_pack, &by));
    let mut lanes: Vec<Sender<Job>> = Vec::new();
    let mut free: Vec<usize> = Vec::new();
    // Which of them draw without the card, where a film is drawn both ways at once.
    let hands = Arc::new(wavy_render::hands::Hands::default());
    let mut readers = Readers::default();
    let mut scene: Option<(Arc<Scene>, Arc<Packs>, u64, egui::Context)> = None;
    // The times files were read again, as last told.
    let mut files = None;
    // A frame handed to a lane standing idle, or to one more.
    let hand_out = |lanes: &mut Vec<Sender<Job>>, free: &mut Vec<usize>, job: Job| {
        let lane = free.pop().or_else(|| {
            let (jobs, taken) = channel::<Job>();
            let (n, coming, again, pictures, hands) = (lanes.len(), coming.clone(), free_again.clone(), pictures.clone(), hands.clone());
            let started = std::thread::Builder::new().name(format!("pre-render {}", n + 1)).stack_size(8 << 20).spawn(move || lane_work(n, taken, coming, again, &pictures, &hands));
            started.ok().map(|_| {
                lanes.push(jobs);
                n
            })
        });
        lane.is_some_and(|lane| lanes[lane].send(job).is_ok())
    };
    while let Some(ask) = here.next_of(&asked) {
        match ask {
            Ask::Scene(s, packs, id, ctx, read) => {
                here.set_packs(packs.clone());
                if files.is_some_and(|f| f != read) {
                    here.forget_files();
                }
                here.set_files_read(read);
                files = Some(read);
                scene = Some((s, packs, id, ctx));
            }
            Ask::One(f, size, id, stop) => {
                free.extend(freed.try_iter());
                while lanes.len() - free.len() >= total {
                    let Ok(lane) = freed.recv() else { return };
                    free.push(lane);
                }
                let told = scene.as_ref().filter(|(_, _, sid, _)| *sid == id && !stop.load(Ordering::Relaxed));
                let given = told.is_some_and(|(s, packs, ..)| {
                    let films = films_at(s, f64::from(f), packs, &mut readers);
                    hand_out(&mut lanes, &mut free, Job { frames: vec![f], size, id, scene: s.clone(), packs: packs.clone(), films, files: files.unwrap_or(0), awaited: true, stop: stop.clone(), lanes: total })
                });
                if !given && made.send(Made::Lost(vec![f], id, stop)).is_err() {
                    return;
                }
            }
            Ask::Frames(frames, size, id, token, at_once, kind, stop) => {
                let at_once = at_once.clamp(1, total);
                let began = Instant::now();
                let mut next = 0;
                while next < frames.len() {
                    let f = frames[next];
                    free.extend(freed.try_iter());
                    while lanes.len() - free.len() >= at_once {
                        let Ok(lane) = freed.recv() else { return };
                        free.push(lane);
                    }
                    let Some((s, packs, sid, _)) = &scene else { break };
                    // Stopped, another Main's, or long enough.
                    if run.load(Ordering::SeqCst) != token || *sid != id || began.elapsed() >= kind.slice() {
                        break;
                    }
                    // Those after it that look the same take its picture
                    // (renderPreRenderBatch's like[]): drawn once.
                    let mut alike = next + 1;
                    while alike < frames.len() && wavy_render::same::same_pixels(s, packs, f64::from(f), f64::from(frames[alike])) {
                        alike += 1;
                    }
                    let these = frames[next..alike].to_vec();
                    if at_once == 1 {
                        set_footage(&mut here, s, f64::from(f), &mut readers);
                        let began = Instant::now();
                        wavy_render::card::ask_behind(kind != For::Playhead);
                        here.set_stop(Some(stop.clone()));
                        let picture = Arc::new(here.render(s, f64::from(f), size[0].max(1), size[1].max(1)));
                        if here.gave_up() {
                            break;
                        }
                        if made.send(Made::Frame(these.clone(), id, picture.clone(), began.elapsed().as_secs_f64() * 1000.0)).is_err() {
                            return;
                        }
                        awaited.came(&these);
                        let _ = pack.send((these, id, picture));
                        next = alike;
                        continue;
                    }
                    let films = films_at(s, f64::from(f), packs, &mut readers);
                    if !hand_out(&mut lanes, &mut free, Job { frames: these, size, id, scene: s.clone(), packs: packs.clone(), films, files: files.unwrap_or(0), awaited: kind == For::Playhead, stop: stop.clone(), lanes: at_once }) {
                        break;
                    }
                    next = alike;
                }
                // What was handed out is not waited for: the next run is planned at
                // once, not at the next idle tick, and no lane ever stands still.
                if made.send(Made::Done(token, frames[next..].to_vec())).is_err() {
                    return;
                }
                if let Some((.., ctx)) = scene.as_ref().filter(|_| !awaited.in_time.load(Ordering::Relaxed)) {
                    once(ctx);
                }
            }
        }
    }
}

/// One lane: a renderer of its own, its layer pictures kept with the
/// viewer's, drawing each frame on its own thread, behind the frame on
/// screen. What the card has to do yet is not waited for: the next is begun.
fn lane_work(index: usize, jobs: Receiver<Job>, coming: SyncSender<Coming>, free: Sender<usize>, pictures: &wavy_render::Pictures, hands: &wavy_render::hands::Hands) {
    let _workers = wavy_render::share::join_workers_behind(0.0);
    let mut renderer = wavy_render::Renderer::new();
    renderer.share_pictures(pictures);
    renderer.set_sample_lanes(false);
    let mut given: Option<Arc<Packs>> = None;
    let mut files = None;
    // What it did after its last frame was handed over: of the next one's time.
    let mut besides = Duration::ZERO;
    while let Some(job) = renderer.next_of(&jobs) {
        if !given.as_ref().is_some_and(|p| Arc::ptr_eq(p, &job.packs)) {
            renderer.set_packs(job.packs.clone());
            given = Some(job.packs.clone());
        }
        // Files read again since its last frame: its pictures of them too.
        if files.is_some_and(|f| f != job.files) {
            renderer.forget_files();
        }
        renderer.set_files_read(job.files);
        files = Some(job.files);
        let size = [job.size[0].max(1), job.size[1].max(1)];
        let Some(&f) = job.frames.first() else { continue };
        let began = Instant::now() - besides;
        renderer.footage = made(&job.films);
        drop(job.films);
        // (Behind the frame on screen, unless the playhead waits for this one; and
        // given up once it is of no Main there is.)
        wavy_render::card::ask_behind(!job.awaited);
        renderer.set_stop(Some(job.stop.clone()));
        let hand = hands.take(job.lanes);
        let picture = renderer.render_ahead(&job.scene, f64::from(f), size[0], size[1]);
        renderer.footage.clear();
        if coming.send((job.frames, job.id, picture, began, job.stop)).is_err() {
            return;
        }
        // What frames well after this one go by, now that nobody waits for it.
        let over = Instant::now();
        renderer.look_on(&job.scene);
        besides = over.elapsed();
        drop(hand);
        if free.send(index).is_err() {
            return;
        }
    }
}

/// Frames taken in as they come, in the order they were drawn in, and sent on to
/// be packed.
fn take_in(come: Receiver<Coming>, made: &Sender<Made>, pack: &Sender<Drawn>, awaited: &Awaited) {
    for (frames, id, picture, began, stop) in come {
        let Some(picture) = picture.pixels().map(Arc::new) else {
            if made.send(Made::Lost(frames, id, stop)).is_err() {
                return;
            }
            continue;
        };
        if made.send(Made::Frame(frames.clone(), id, picture.clone(), began.elapsed().as_secs_f64() * 1000.0)).is_err() {
            return;
        }
        awaited.came(&frames);
        let _ = pack.send((frames, id, picture));
    }
}

/// Frames packed as they come, those of a context let go passed over, and those nobody
/// keeps any more: else they would pile up here where frames are let go sooner than they
/// are packed.
fn pack_frames(drawn: &Mutex<Receiver<Drawn>>, made: &Sender<Made>, shared: &Shared) {
    loop {
        let next = drawn.lock().unwrap_or_else(|e| e.into_inner()).recv();
        let Ok((frames, id, picture)) = next else { return };
        if shared.context.load(Ordering::Relaxed) != id || shared.passing.load(Ordering::Relaxed) || Arc::strong_count(&picture) == 1 {
            continue;
        }
        let packed = Arc::new(Packed::make(&picture, shared));
        if made.send(Made::Packed(frames, id, picture, packed)).is_err() {
            return;
        }
    }
}

/// Packed frames unpacked ahead of being shown.
fn unpack_frames(frames: &Mutex<Receiver<(i32, u64, Arc<Packed>)>>, made: &Sender<Made>) {
    loop {
        // One thread waits at the channel at a time, the others at the lock.
        let next = frames.lock().unwrap_or_else(|e| e.into_inner()).recv();
        let Ok((f, id, packed)) = next else { return };
        if made.send(Made::Unpacked(f, id, packed.picture().map(Arc::new))).is_err() {
            return;
        }
    }
}
