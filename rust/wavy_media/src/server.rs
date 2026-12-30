//! The preview's footage (video_frames.cpp's VideoFrameServer): decoded on
//! threads of its own and remembered. The editor asks for the picture it
//! needs now and the ones it will need next; what is not ready yet arrives
//! later, `ready` being called when it is.
//!
//! Each footage stays with one worker, which keeps its reader, and
//! different footages decode side by side. Pictures are kept to a budget:
//! first let go is what is not wanted ahead, least recently used first;
//! then what is wanted latest.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, Weak};
use std::time::{Duration, Instant};

use crate::footage::footage_frame;
use crate::Picture;

/// A picture wanted: of which footage, when (100 ns), mixed or not, for
/// whom (a layer's id: each gets a reader of its own) and how much smaller.
#[derive(Clone, Debug, PartialEq)]
pub struct Want {
    pub path: String,
    pub time: i64,
    pub blend: i32,
    pub stream: String,
    pub shrink: u32,
}

impl Want {
    fn stream_of(&self) -> &str {
        if self.stream.is_empty() {
            &self.path
        } else {
            &self.stream
        }
    }
}

/// What a request gets back: the picture (the one asked for, or meanwhile
/// the nearest made of the same footage), whether it was the one asked
/// for, and the footage's own size.
pub struct Served {
    pub picture: Option<Picture>,
    pub exact: bool,
    pub footage: (u32, u32),
}

/// A picture made, and the stretch of footage time it stands for.
struct Made {
    path: String,
    time: i64,
    blend: i32,
    image: Picture,
    used: u64,
    from: i64,
    until: i64,
    shrink: u32,
    footage: (u32, u32),
}

/// Whether a picture made stands for what is wanted: the very time, or,
/// unmixed, any time inside its own stretch.
#[allow(clippy::too_many_arguments)]
fn shows(want: &Want, time: i64, blend: i32, path: &str, from: i64, until: i64, shrink: u32) -> bool {
    if blend != want.blend || path != want.path || shrink != want.shrink {
        return false;
    }
    want.time == time || (blend == 0 && from <= want.time && want.time < until)
}

#[derive(Default)]
struct Inner {
    owners: HashMap<String, usize>,
    next_owner: usize,
    undecodable: HashSet<String>,
    urgent: Vec<Want>,
    later: Vec<Want>,
    wanted: Vec<Want>,
    made: Vec<Made>,
    budget: i64,
    clock: u64,
    made_count: u64,
    remembered_count: u64,
    decoding_ms: f64,
    stopping: bool,
    running: usize,
}

impl Inner {
    fn find(&self, want: &Want) -> Option<usize> {
        self.made.iter().position(|m| shows(want, m.time, m.blend, &m.path, m.from, m.until, m.shrink))
    }

    fn owner_of(&mut self, want: &Want, workers: usize) -> usize {
        if let Some(&o) = self.owners.get(want.stream_of()) {
            return o;
        }
        let owner = self.next_owner % workers.max(1);
        self.next_owner += 1;
        self.owners.insert(want.stream_of().to_string(), owner);
        owner
    }
}

struct Core {
    inner: Mutex<Inner>,
    wake: Condvar,
    done: Condvar,
    workers: usize,
    no_decoder: AtomicBool,
    ready: Mutex<Weak<dyn Fn() + Send + Sync>>,
}

impl Core {
    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn post_ready(&self) {
        let call = self.ready.lock().unwrap_or_else(|e| e.into_inner()).upgrade();
        if let Some(call) = call {
            call();
        }
    }
}

/// Several decoders, so the footage of one layer does not wait for another's.
fn video_decode_workers() -> usize {
    (std::thread::available_parallelism().map_or(4, |n| n.get()) / 6).clamp(2, 4)
}

pub struct FrameServer {
    core: Arc<Core>,
    ready: Option<Arc<dyn Fn() + Send + Sync>>,
    workers: Vec<std::thread::JoinHandle<()>>,
}

/// How long the server waits for its threads when it goes.
pub const STOP_WAIT: Duration = Duration::from_millis(3000);

impl FrameServer {
    /// `ready` is called (on a worker's thread) when a picture is made.
    pub fn new(ready: impl Fn() + Send + Sync + 'static) -> FrameServer {
        let ready: Arc<dyn Fn() + Send + Sync> = Arc::new(ready);
        let n = video_decode_workers();
        let core = Arc::new(Core {
            inner: Mutex::new(Inner { budget: 768 * 1024 * 1024, running: n, ..Inner::default() }),
            wake: Condvar::new(),
            done: Condvar::new(),
            workers: n,
            no_decoder: AtomicBool::new(false),
            ready: Mutex::new(Arc::downgrade(&ready)),
        });
        let workers = (0..n)
            .map(|i| {
                let core = core.clone();
                std::thread::spawn(move || {
                    run(&core, i);
                    let mut inner = core.lock();
                    inner.running -= 1;
                    core.done.notify_all();
                })
            })
            .collect();
        FrameServer { core, ready: Some(ready), workers }
    }

    /// The picture for this time if it has been made; otherwise asks for it
    /// (ahead of everything waiting) and gives the made picture of the same
    /// footage nearest in time, or none yet.
    pub fn frame(&self, want: &Want) -> Served {
        let core = &self.core;
        let mut inner = core.lock();
        if inner.undecodable.contains(&want.path) {
            return Served { picture: None, exact: false, footage: (0, 0) };
        }
        if let Some(i) = inner.find(want) {
            inner.clock += 1;
            let clock = inner.clock;
            inner.remembered_count += 1;
            let m = &mut inner.made[i];
            m.used = clock;
            return Served { picture: Some(m.image.clone()), exact: true, footage: m.footage };
        }
        let asked = inner.urgent.iter().any(|w| w.time == want.time && w.blend == want.blend && w.path == want.path);
        if !asked {
            inner.owner_of(want, core.workers);
            inner.urgent.insert(0, want.clone());
            // Only the newest few for each footage: a scrub asks for dozens,
            // and only where it stopped matters.
            let mut same = 0;
            let stream = want.stream_of().to_string();
            inner.urgent.retain(|w| {
                if w.stream_of() == stream {
                    same += 1;
                    same <= 4
                } else {
                    true
                }
            });
            core.wake.notify_all();
        }
        // Meanwhile the nearest picture of the same footage, so a layer does
        // not blink empty.
        let nearest = inner.made.iter().filter(|m| m.path == want.path).min_by_key(|m| (m.time - want.time).abs());
        Served { picture: nearest.map(|m| m.image.clone()), exact: false, footage: nearest.map_or((0, 0), |m| m.footage) }
    }

    /// What will be wanted next, most urgent first. Replaces what was asked
    /// ahead before: a jump makes the old read-ahead worthless.
    pub fn ahead(&self, wants: Vec<Want>) {
        let core = &self.core;
        let mut inner = core.lock();
        inner.later.clear();
        for w in &wants {
            if inner.find(w).is_none() && !inner.undecodable.contains(&w.path) {
                inner.owner_of(w, core.workers);
                inner.later.push(w.clone());
            }
        }
        inner.wanted = wants;
        if !inner.later.is_empty() {
            core.wake.notify_all();
        }
    }

    /// How many pictures it has made, and how many requests it answered
    /// from memory.
    pub fn made(&self) -> u64 {
        self.core.lock().made_count
    }

    pub fn remembered(&self) -> u64 {
        self.core.lock().remembered_count
    }

    /// Time spent decoding, all told.
    pub fn decoding_ms(&self) -> f64 {
        self.core.lock().decoding_ms
    }

    pub fn set_budget(&self, bytes: i64) {
        self.core.lock().budget = bytes.max(64 * 1024 * 1024);
    }

    /// The pictures made let go of (somebody who shows one still has it): how many, and
    /// their bytes.
    pub fn let_go(&self) -> (usize, usize) {
        let made = std::mem::take(&mut self.core.lock().made);
        (made.len(), made.iter().map(|m| m.image.bytes() as usize).sum())
    }

    pub fn budget_bytes(&self) -> i64 {
        self.core.lock().budget
    }

    /// False once this system turned out to have no decoder at all.
    pub fn decodes(&self) -> bool {
        !self.core.no_decoder.load(Ordering::Relaxed)
    }

    /// Footage this system's decoders cannot open.
    pub fn cannot_decode(&self, path: &str) -> bool {
        self.core.lock().undecodable.contains(path)
    }
}

impl Drop for FrameServer {
    /// Waits a few seconds for its threads; one still stuck in a decoder then
    /// is let go rather than held for.
    fn drop(&mut self) {
        self.core.lock().stopping = true;
        self.core.wake.notify_all();
        // Calls already made for the editor find nothing to call.
        self.ready = None;
        let began = Instant::now();
        let mut inner = self.core.lock();
        while inner.running > 0 && began.elapsed() < STOP_WAIT {
            let left = STOP_WAIT.saturating_sub(began.elapsed());
            inner = self.core.done.wait_timeout(inner, left).map(|(g, _)| g).unwrap_or_else(|e| e.into_inner().0);
        }
        let ended = inner.running == 0;
        drop(inner);
        for worker in self.workers.drain(..) {
            if ended {
                let _ = worker.join();
            }
            // Otherwise let go: it holds the core itself, and ends with the program.
        }
    }
}

/// A worker: the first wish of a footage it decodes, urgent ones first,
/// each footage's reader kept (the least used goes past eight).
fn run(core: &Arc<Core>, index: usize) {
    type Reader = crate::native::Media;
    struct Kept {
        stream: String,
        media: Reader,
        used: u64,
    }
    let mut readers: Vec<Kept> = Vec::new();
    let mut turn = 0u64;
    loop {
        let want = {
            let mut inner = core.lock();
            loop {
                if inner.stopping {
                    return;
                }
                let mine = |from: &Vec<Want>, inner: &Inner| from.iter().position(|w| inner.owners.get(w.stream_of()) == Some(&index));
                if let Some(i) = mine(&inner.urgent, &inner) {
                    break inner.urgent.remove(i);
                }
                if let Some(i) = mine(&inner.later, &inner) {
                    break inner.later.remove(i);
                }
                inner = core.wake.wait(inner).unwrap_or_else(|e| e.into_inner());
            }
        };
        if core.lock().find(&want).is_some() {
            continue;
        }
        let began = Instant::now();
        let stream = want.stream_of().to_string();
        turn += 1;
        let at = match readers.iter().position(|r| r.stream == stream) {
            Some(i) => {
                readers[i].used = turn;
                Some(i)
            }
            None => {
                match crate::native::Media::new().ok() {
                    Some(media) => {
                        if readers.len() >= 8 {
                            if let Some(least) = readers.iter().enumerate().min_by_key(|(_, r)| r.used).map(|(i, _)| i) {
                                readers.remove(least);
                            }
                        }
                        readers.push(Kept { stream: stream.clone(), media, used: turn });
                        Some(readers.len() - 1)
                    }
                    None => {
                        // No decoder on this system: layers keep what they have.
                        core.no_decoder.store(true, Ordering::Relaxed);
                        None
                    }
                }
            }
        };
        let Some(at) = at else {
            core.post_ready();
            continue;
        };
        let result = {
            let media = &mut readers[at].media;
            media.set_shrink(want.shrink);
            footage_frame(media, &want.path, want.time, want.blend).map(|(image, from, until)| (image, from, until, media.footage_size()))
        };
        let ms = began.elapsed().as_secs_f64() * 1000.0;
        match result {
            Ok((image, from, until, footage)) if !image.is_null() => {
                let mut inner = core.lock();
                let footage = if footage.0 == 0 || footage.1 == 0 { (image.width, image.height) } else { footage };
                inner.clock += 1;
                let used = inner.clock;
                inner.made.push(Made { path: want.path.clone(), time: want.time, blend: want.blend, image, used, from, until, shrink: want.shrink, footage });
                inner.made_count += 1;
                inner.decoding_ms += ms;
                // Until it fits, always keeping a few: first what is not
                // wanted ahead, least recently used first; then what is
                // wanted latest.
                let mut bytes: i64 = inner.made.iter().map(|m| m.image.bytes() as i64).sum();
                while bytes > inner.budget && inner.made.len() > 3 {
                    let rank = |m: &Made| inner.wanted.iter().position(|w| shows(w, m.time, m.blend, &m.path, m.from, m.until, m.shrink)).map_or(-1, |k| k as i64);
                    let mut out: Option<(usize, i64)> = None;
                    for (i, m) in inner.made.iter().enumerate() {
                        let r = rank(m);
                        let better = match out {
                            None => true,
                            Some((o, orank)) => (r < 0 && (orank >= 0 || m.used < inner.made[o].used)) || (r >= 0 && orank >= 0 && r > orank),
                        };
                        if better {
                            out = Some((i, r));
                        }
                    }
                    let Some((o, _)) = out else { break };
                    bytes -= inner.made[o].image.bytes() as i64;
                    inner.made.remove(o);
                }
                drop(inner);
                core.post_ready();
            }
            _ => {
                // Footage the decoders cannot open at all, as against a time
                // past its end: it is not asked for again, and the editor is told.
                if !readers[at].media.opens_video(&want.path) {
                    core.lock().undecodable.insert(want.path.clone());
                    core.post_ready();
                }
                if core.no_decoder.load(Ordering::Relaxed) {
                    core.post_ready();
                }
            }
        }
    }
}
