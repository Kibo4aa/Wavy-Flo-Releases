//! Hearing the sound while the playhead is dragged (scrub_sound.cpp): short
//! stretches queued one after the other, crossed over at a jump so it does
//! not click, faded at the end.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

/// How long the crossing at a jump and the fade at the end are: 4 ms at
/// 48 kHz.
pub const FADE: usize = 192;

/// What is to be heard: 16-bit stereo from the Main's sample `start`.
pub struct ScrubQueue {
    queue: Vec<i16>,
    start: i64,
    /// The sample (pair) of `queue` handed out next.
    next: usize,
    /// Samples since the last jump, up to FADE.
    rising: usize,
    /// The sound jumped away from, fading out.
    falling: Vec<i16>,
    fallen: usize,
}

impl Default for ScrubQueue {
    fn default() -> ScrubQueue {
        ScrubQueue { queue: Vec::new(), start: 0, next: 0, rising: FADE, falling: Vec::new(), fallen: 0 }
    }
}

impl ScrubQueue {
    /// The Main's sample the next sample handed out stands for; None while
    /// nothing is left to play.
    pub fn heard_at(&self) -> Option<i64> {
        (self.next < self.queue.len() / 2).then(|| self.start + self.next as i64)
    }

    /// The sample after the last one queued.
    pub fn queued_until(&self) -> i64 {
        self.start + (self.queue.len() / 2) as i64
    }

    /// Stereo samples that carry on from the end of what is queued, beginning
    /// at the Main's sample `first`. Anything that does not carry on --
    /// nothing playing, or another place -- is taken as a jump.
    pub fn extend(&mut self, first: i64, mut stereo: Vec<i16>) {
        stereo.truncate(stereo.len() / 2 * 2);
        if self.next >= self.queue.len() / 2 || first != self.queued_until() {
            self.jump(first, stereo);
            return;
        }
        // What has been handed out goes, once there is a second of it.
        if self.next >= 48000 {
            self.queue.drain(..self.next * 2);
            self.start += self.next as i64;
            self.next = 0;
        }
        self.queue.extend_from_slice(&stereo);
    }

    /// Stereo samples from the Main's sample `first`, crossed over to from
    /// whatever plays now.
    pub fn jump(&mut self, first: i64, mut stereo: Vec<i16>) {
        stereo.truncate(stereo.len() / 2 * 2);
        // What would have been heard next -- as it would have been heard, coming
        // in or fading out at its end -- fades out under the new sound coming in.
        if self.next < self.queue.len() / 2 || self.fallen < self.falling.len() / 2 {
            self.falling = self.take(FADE);
        } else {
            self.falling.clear();
        }
        self.fallen = 0;
        self.queue = stereo;
        self.start = first;
        self.next = 0;
        self.rising = 0;
    }

    /// The next `count` stereo samples, silence where there is nothing to play.
    pub fn take(&mut self, count: usize) -> Vec<i16> {
        let mut out = vec![0i16; count * 2];
        self.fill(&mut out);
        out
    }

    fn fill(&mut self, out: &mut [i16]) {
        let pairs = self.queue.len() / 2;
        for pair in out.chunks_exact_mut(2) {
            let (mut left, mut right) = (0.0f64, 0.0f64);
            if self.next < pairs {
                let mut gain = 1.0;
                if self.rising < FADE {
                    gain *= (self.rising + 1) as f64 / (FADE + 1) as f64;
                }
                // The last few before the end of what is queued fade out, so a
                // stop is not a click; more queued in time goes on at full
                // strength.
                let remaining = pairs - self.next;
                if remaining <= FADE {
                    gain *= remaining as f64 / (FADE + 1) as f64;
                }
                left += f64::from(self.queue[self.next * 2]) * gain;
                right += f64::from(self.queue[self.next * 2 + 1]) * gain;
                self.next += 1;
                if self.rising < FADE {
                    self.rising += 1;
                }
            }
            if self.fallen < self.falling.len() / 2 {
                let gain = 1.0 - (self.fallen + 1) as f64 / (FADE + 1) as f64;
                left += f64::from(self.falling[self.fallen * 2]) * gain;
                right += f64::from(self.falling[self.fallen * 2 + 1]) * gain;
                self.fallen += 1;
            }
            pair[0] = left.round().clamp(-32768.0, 32767.0) as i16;
            pair[1] = right.round().clamp(-32768.0, 32767.0) as i16;
        }
    }
}

/// The queue played on the system's device until dropped.
pub struct Scrubber {
    queue: Arc<Mutex<ScrubQueue>>,
    stop: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
    used: Instant,
}

impl Default for Scrubber {
    fn default() -> Scrubber {
        Scrubber::new()
    }
}

impl Scrubber {
    pub fn new() -> Scrubber {
        let queue = Arc::new(Mutex::new(ScrubQueue::default()));
        let stop = Arc::new(AtomicBool::new(false));
        let (fed, quit) = (queue.clone(), stop.clone());
        let thread = std::thread::spawn(move || {
            let _ = crate::sound::play_out(|out: &mut [i16]| fed.lock().unwrap_or_else(|e| e.into_inner()).fill(out), &quit);
        });
        Scrubber { queue, stop, thread: Some(thread), used: Instant::now() }
    }

    /// The queue, to put more in.
    pub fn with<R>(&mut self, f: impl FnOnce(&mut ScrubQueue) -> R) -> R {
        self.used = Instant::now();
        f(&mut self.queue.lock().unwrap_or_else(|e| e.into_inner()))
    }

    /// Whether nothing has been heard for a while, so the device can be let go
    /// of.
    pub fn quiet(&self) -> bool {
        self.used.elapsed().as_millis() > 1500 && self.queue.lock().unwrap_or_else(|e| e.into_inner()).heard_at().is_none()
    }
}

impl Drop for Scrubber {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stretch_fades_in_and_out_and_carries_on() {
        let mut q = ScrubQueue::default();
        q.jump(1000, vec![10000; 1000 * 2]);
        assert_eq!(q.heard_at(), Some(1000));
        let out = q.take(1000);
        assert!(out[0] > 0 && out[0] < 200, "comes in: {}", out[0]);
        assert_eq!(out[500 * 2], 10000);
        assert!(out[999 * 2] < 200, "goes out: {}", out[999 * 2]);
        assert_eq!(q.heard_at(), None);
        // Carried on before it ends, there is no dip.
        q.jump(0, vec![10000; 1000 * 2]);
        let _ = q.take(500);
        q.extend(1000, vec![10000; 1000 * 2]);
        let out = q.take(1000);
        assert!(out.iter().all(|&v| v == 10000));
        // Another place is crossed over to.
        q.extend(48000, vec![-10000; 1000 * 2]);
        assert_eq!(q.heard_at(), Some(48000));
        let out = q.take(FADE + 1);
        assert!(out[0] > 9000 && out[FADE * 2] == -10000);
    }
}
