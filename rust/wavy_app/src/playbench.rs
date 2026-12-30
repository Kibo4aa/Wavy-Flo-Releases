//! `--render-benchmark <project> --lanes [n]`: how many frames a second the
//! preview's lanes draw on this computer while it plays, and what each costs --
//! without a window, so that it runs where there is no screen as well. A frame to
//! a lane, the lanes' pictures shared, as many lanes as the preview has.
//!
//! Playing goes at no more than the film's own rate; a number above it says how
//! much is left over.

use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU64, Ordering};
use std::sync::mpsc::sync_channel;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use wavy_core::project::Scene;
use wavy_render::packs::Packs;

use crate::prerender::{films_at, made, Readers};

/// What a frame took the lane that drew it.
#[derive(Clone, Copy)]
pub struct Took {
    pub frame: i64,
    /// Without the card (hands.rs).
    pub alone: bool,
    pub seconds: f64,
    /// So much of it the lane was at work itself, where the system tells: the rest it waited,
    /// for the card or for a processor.
    pub at_work: Option<f64>,
    /// And so much it was ready to be, and had no processor.
    pub in_line: Option<f64>,
}

#[derive(Clone, Default)]
pub struct Played {
    pub frames: i64,
    pub took: Vec<Took>,
    pub seconds: f64,
    /// Of all the processors together: the program's own, and what the system
    /// took for it.
    pub processor_seconds: [f64; 2],
    /// Pages of memory the system put in place.
    pub pages: u64,
    /// Large pieces of memory asked for and their bytes, and those of them that
    /// the system had to give (wavy_sdk's memory.rs).
    pub memory: [u64; 4],
    /// The most bytes held at once.
    pub held: u64,
}

impl Played {
    /// This and another run together.
    pub fn and(self, other: Played) -> Played {
        let both = |a: [f64; 2], b: [f64; 2]| std::array::from_fn(|k| a[k] + b[k]);
        Played {
            frames: self.frames + other.frames,
            took: [self.took, other.took].concat(),
            seconds: self.seconds + other.seconds,
            processor_seconds: both(self.processor_seconds, other.processor_seconds),
            pages: self.pages + other.pages,
            memory: std::array::from_fn(|k| self.memory[k] + other.memory[k]),
            held: self.held.max(other.held),
        }
    }

    /// What a frame took a lane that leaves to the card what that is quicker at, and one that
    /// does not; and the longest of either: a film waits for it, however soon the others are.
    pub fn kinds(&self) -> Vec<String> {
        let of = |alone: bool| {
            let mut took: Vec<Took> = self.took.iter().copied().filter(|t| t.alone == alone).collect();
            took.sort_by(|a, b| b.seconds.total_cmp(&a.seconds));
            let (longest, n) = (*took.first()?, took.len() as f64);
            let work = |work: Option<f64>, line: Option<f64>| {
                let line = line.map_or(String::new(), |s| format!(", {s:.2} without a processor"));
                work.map_or(String::new(), |s| format!(" ({s:.2} at work{line})"))
            };
            let all: f64 = took.iter().map(|t| t.seconds).sum();
            let mean = |of: fn(&Took) -> Option<f64>| took.iter().map(of).sum::<Option<f64>>().map(|s| s / n);
            Some(format!(
                "{} {n} frames, each {:.2} s{}; the longest, {}, {:.2} s{}",
                if alone { "without the card" } else { "with the card" },
                all / n,
                work(mean(|t| t.at_work), mean(|t| t.in_line)),
                longest.frame,
                longest.seconds,
                work(longest.at_work, longest.in_line),
            ))
        };
        [false, true].into_iter().filter_map(of).collect()
    }
}

/// How long the calling thread has been at work so far, in seconds.
#[cfg(unix)]
fn at_work() -> Option<f64> {
    #[repr(C)]
    struct Time {
        seconds: i64,
        rest: i64,
    }
    extern "C" {
        fn clock_gettime(clock: i32, time: *mut Time) -> i32;
    }
    const OF_THE_THREAD: i32 = if cfg!(target_vendor = "apple") { 16 } else { 3 };
    let mut time = Time { seconds: 0, rest: 0 };
    // SAFETY: a place for what is told: two numbers of eight bytes on every such system of 64 bits.
    (unsafe { clock_gettime(OF_THE_THREAD, &mut time) } == 0).then(|| time.seconds as f64 + time.rest as f64 * 1e-9)
}

#[cfg(not(unix))]
fn at_work() -> Option<f64> {
    None
}

/// How long it was ready to be at work and had to wait for a processor: Linux counts that.
fn in_line() -> Option<f64> {
    let told = std::fs::read_to_string("/proc/thread-self/schedstat").ok()?;
    told.split_whitespace().nth(1)?.parse::<f64>().ok().map(|ns| ns * 1e-9)
}

impl std::fmt::Display for Played {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let each = |all: f64| all / self.frames.max(1) as f64;
        let [own, system] = self.processor_seconds;
        let [asked, bytes, fetched, new] = self.memory.map(|n| each(n as f64));
        write!(
            f,
            "{:.2} frames a second, {:.1} processor ms a frame ({:.1} the system's), {} MB held at the most; a frame: {asked:.0} large pieces of memory, {:.1} MB, {fetched:.1} of them new, {:.1} MB, {:.0} pages",
            self.frames as f64 / self.seconds.max(1e-9),
            each((own + system) * 1000.0),
            each(system * 1000.0),
            self.held >> 20,
            bytes / f64::from(1 << 20),
            new / f64::from(1 << 20),
            each(self.pages as f64),
        )
    }
}

pub fn played(scene: &Arc<Scene>, packs: &Arc<Packs>, size: [u32; 2], frames: std::ops::Range<i64>, lanes: usize, blur: bool) -> Played {
    let pictures = wavy_render::Pictures::new();
    // What the videos show is read ahead on a thread of its own, as in the preview.
    let (read, next) = sync_channel(lanes.max(1));
    let (next, hands) = (Mutex::new(next), wavy_render::hands::Hands::default());
    let (drawn, took) = (AtomicI64::new(0), Mutex::new(Vec::new()));
    let (over, held) = (AtomicBool::new(false), AtomicU64::new(0));
    let before = (crate::statusbar::process_times(), crate::statusbar::pages_placed(), wavy_sdk::memory::asked());
    let began = Instant::now();
    let mut seconds = 0.0;
    std::thread::scope(|all| {
        let working: Vec<_> = (0..lanes.max(1))
            .map(|_| {
                std::thread::Builder::new()
                    .stack_size(8 << 20)
                    .spawn_scoped(all, || {
                        let _workers = wavy_render::share::join_workers_behind(0.0);
                        let mut renderer = wavy_render::Renderer::new();
                        renderer.share_pictures(&pictures);
                        renderer.set_sample_lanes(false);
                        renderer.set_packs(packs.clone());
                        renderer.set_motion_blur(blur);
                        loop {
                            let Ok((f, films)) = next.lock().unwrap_or_else(|e| e.into_inner()).recv() else { return };
                            renderer.footage = made(&films);
                            drop(films);
                            let (begun, worked, waited) = (Instant::now(), at_work(), in_line());
                            let hand = hands.take(lanes);
                            let picture = renderer.render_ahead(scene, f as f64, size[0], size[1]);
                            std::hint::black_box(picture.pixels());
                            let alone = hand.is_alone();
                            drop(hand);
                            renderer.footage.clear();
                            renderer.look_on(scene);
                            let since = |now: Option<f64>, then: Option<f64>| now.zip(then).map(|(now, then)| now - then);
                            let (at_work, in_line) = (since(at_work(), worked), since(in_line(), waited));
                            let took_it = Took { frame: f, alone, seconds: begun.elapsed().as_secs_f64(), at_work, in_line };
                            took.lock().unwrap_or_else(|e| e.into_inner()).push(took_it);
                            drawn.fetch_add(1, Ordering::Relaxed);
                        }
                    })
                    .expect("a lane")
            })
            .collect();
        all.spawn(|| {
            while !over.load(Ordering::Relaxed) {
                held.fetch_max(wavy_render::machine::held(), Ordering::Relaxed);
                std::thread::sleep(Duration::from_millis(50));
            }
        });
        all.spawn(move || {
            let mut readers = Readers::default();
            for f in frames {
                if read.send((f, films_at(scene, f as f64, packs, &mut readers))).is_err() {
                    return;
                }
            }
        });
        for lane in working {
            let _ = lane.join();
        }
        seconds = began.elapsed().as_secs_f64();
        over.store(true, Ordering::Relaxed);
    });
    let (times, pages, memory) = (crate::statusbar::process_times(), crate::statusbar::pages_placed(), wavy_sdk::memory::asked());
    Played {
        frames: drawn.into_inner(),
        took: took.into_inner().unwrap_or_else(|e| e.into_inner()),
        seconds,
        processor_seconds: std::array::from_fn(|k| times[k].saturating_sub(before.0[k]) as f64 / 1e7),
        pages: pages.saturating_sub(before.1),
        memory: std::array::from_fn(|k| memory[k].saturating_sub(before.2[k])),
        held: held.load(Ordering::Relaxed),
    }
}
