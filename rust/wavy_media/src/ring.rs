//! Sound on its way from the thread that mixes it to the device that plays it, in time with
//! the picture's clock: what a Mac's, an iPad's and Android's speaker have in common
//! (apple.rs, android.rs).

use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU32, AtomicU64, Ordering};

/// The computer's own clock in sample frames at 48 kHz, which is what the device's times
/// are told in.
pub trait Clock: Copy {
    fn now(self) -> i64;
}

/// Sample frames on their way to the device: put in by the thread that mixes
/// them, taken out by the device's, neither ever waiting for the other. All
/// its places in time are frames of the computer's clock.
pub struct Ring<C> {
    /// Stereo frames of 16 bits; as many as a power of two.
    frames: Box<[AtomicU32]>,
    /// How many were put in and taken out since it was opened.
    pub put: AtomicU64,
    pub taken: AtomicU64,
    /// When its first frame was heard, or would have been, all having been
    /// handed on as the last ones were.
    began: AtomicI64,
    /// The most the device asked for at once.
    most: AtomicU64,
    pub clock: C,
    /// From the device's time to the ear, where the device does not count it in itself.
    #[cfg(target_vendor = "apple")]
    pub latency: AtomicI64,
    /// When the first frame is wanted, for sound that keeps to a clock.
    since: Option<i64>,
    /// Stopped: silence from here on, whatever is in it.
    pub quiet: AtomicBool,
}

/// How long after its time sound that keeps to a clock may be heard. A device
/// begun from rest takes most of it (55 ms on a Mac mini), so that a beat
/// played from is heard whole; and a picture takes half of it to the screen.
/// What is later is left out, and the rest is in time.
pub const LATE: i64 = 48000 * 6 / 100;
/// Not for a hair, though: the device's clock and the computer's are never
/// quite alike, and every leaving out is a seam.
pub const HAIR: i64 = 240;
/// The seam's length: crossed over, so that it is no click.
pub const SEAM: u64 = 128;

impl<C: Clock> Ring<C> {
    pub fn new(clock: C, since: Option<i64>) -> Ring<C> {
        Ring {
            frames: (0..1 << 15).map(|_| AtomicU32::new(0)).collect(),
            put: AtomicU64::new(0),
            taken: AtomicU64::new(0),
            began: AtomicI64::new(i64::MAX),
            most: AtomicU64::new(0),
            clock,
            #[cfg(target_vendor = "apple")]
            latency: AtomicI64::new(0),
            since,
            quiet: AtomicBool::new(false),
        }
    }

    /// The device's next frames, the first of them heard at `heard`: silence
    /// where the mixing has not come so far.
    pub fn hand(&self, out: &mut [u32], heard: Option<i64>) {
        if self.quiet.load(Ordering::Relaxed) {
            out.fill(0);
            return;
        }
        let put = self.put.load(Ordering::Acquire);
        let left = self.taken.load(Ordering::Relaxed);
        let mut from = left;
        if let (Some(since), Some(heard)) = (self.since, heard) {
            let late = heard - since - from as i64 - LATE;
            if late > HAIR {
                from += (late as u64).min(put - from);
            }
        }
        let frame = |at: u64| self.frames[at as usize & (self.frames.len() - 1)].load(Ordering::Relaxed);
        let have = (put - from).min(out.len() as u64);
        for (i, o) in (0u64..).zip(out.iter_mut()) {
            *o = match i < have {
                true if from > left && i < SEAM => crossed(frame(left + i), frame(from + i), i as i32),
                true => frame(from + i),
                false => 0,
            };
        }
        if let Some(heard) = heard.filter(|_| have > 0) {
            self.began.store(heard - from as i64, Ordering::Relaxed);
        }
        self.most.fetch_max(out.len() as u64, Ordering::Relaxed);
        self.taken.store(from + have, Ordering::Release);
    }

    /// Filled up to `ahead` frames past what was taken.
    pub fn fill(&self, ahead: u64, with: &mut dyn FnMut(&mut [i16])) {
        let put = self.put.load(Ordering::Relaxed);
        // At the least what the device asks for at once, and as much again.
        let ahead = ahead.max(self.most.load(Ordering::Relaxed) * 2).min(self.frames.len() as u64);
        let wanted = ahead.saturating_sub(put - self.taken.load(Ordering::Acquire));
        if wanted == 0 {
            return;
        }
        let mut samples = vec![0i16; wanted as usize * 2];
        with(&mut samples);
        let mask = self.frames.len() as u64 - 1;
        for (i, s) in (0u64..).zip(samples.chunks_exact(2)) {
            self.frames[((put + i) & mask) as usize].store(u32::from(s[0] as u16) | u32::from(s[1] as u16) << 16, Ordering::Relaxed);
        }
        self.put.store(put + wanted, Ordering::Release);
    }

    /// Which of its frames is heard now.
    pub fn heard(&self) -> u64 {
        let began = self.began.load(Ordering::Relaxed);
        (self.clock.now().saturating_sub(began).max(0) as u64).min(self.taken.load(Ordering::Relaxed))
    }
}

/// Two stereo frames, `far` of [`SEAM`] from the one to the other.
fn crossed(a: u32, b: u32, far: i32) -> u32 {
    let side = |by: u32| {
        let (a, b) = (i32::from((a >> by) as u16 as i16), i32::from((b >> by) as u16 as i16));
        u32::from((a + (b - a) * far / SEAM as i32) as i16 as u16) << by
    };
    side(0) | side(16)
}
