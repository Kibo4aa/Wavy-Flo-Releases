//! How much waits for the card. Whoever asks it for something hands over the pictures
//! that is to be made of and goes on, and the card comes to them in turn. Where those who
//! ask are quicker than the card -- a picture of 70 MB at each of sixteen moments of a
//! shutter, and six frames at once -- what waits would grow for as long as they are, and
//! fill any memory. So no more waits than a part of it: who has more to hand over waits
//! until the card has come to some of what there is.
//!
//! As the card takes what somebody waits for before what is made ahead of time (serve.rs),
//! so that is let in here however much of the other there is.

use std::sync::{Condvar, Mutex, MutexGuard};

use crate::computer;

/// The bytes that wait, of what somebody waits for and of what nobody does.
struct Waiting {
    first: usize,
    behind: usize,
}

struct Line {
    waiting: Mutex<Waiting>,
    less: Condvar,
}

static LINE: Line = Line::new();

/// How many bytes may wait.
fn most() -> usize {
    match computer::memory() {
        0 => 512 << 20,
        all => (all / 16).clamp(192 << 20, 1 << 30) as usize,
    }
}

/// So many bytes of pictures that are in memory for nothing but to be handed to the card:
/// with a job until that is done.
pub(crate) struct Load {
    line: &'static Line,
    bytes: usize,
    behind: bool,
}

impl Load {
    /// For a job with so many, once there is room for them: at once where nothing waits.
    /// (The card's thread waits for nobody who may be waiting here.)
    pub(crate) fn of(bytes: usize, behind: bool) -> Load {
        LINE.with(bytes, behind, most())
    }
}

impl Line {
    const fn new() -> Line {
        Line { waiting: Mutex::new(Waiting { first: 0, behind: 0 }), less: Condvar::new() }
    }

    fn now(&self) -> MutexGuard<'_, Waiting> {
        self.waiting.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn with(&'static self, bytes: usize, behind: bool, most: usize) -> Load {
        if bytes > 0 {
            let mut now = self.now();
            loop {
                let before = if behind { now.first + now.behind } else { now.first };
                if before == 0 || before + bytes <= most {
                    break;
                }
                now = self.less.wait(now).unwrap_or_else(|e| e.into_inner());
            }
            *now.line(behind) += bytes;
        }
        Load { line: self, bytes, behind }
    }
}

impl Waiting {
    fn line(&mut self, behind: bool) -> &mut usize {
        if behind { &mut self.behind } else { &mut self.first }
    }
}

impl Drop for Load {
    fn drop(&mut self) {
        if self.bytes > 0 {
            *self.line.now().line(self.behind) -= self.bytes;
            self.line.less.notify_all();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;
    use std::time::Duration;

    #[test]
    fn no_more_waits_than_may() {
        static OWN: Line = Line::new();
        let all = || {
            let now = OWN.now();
            now.first + now.behind
        };
        // Alone, one may be larger than all that may wait; then nothing else gets in line,
        // but what brings nothing.
        let first = OWN.with(150, true, 100);
        drop(OWN.with(0, true, 100));
        let (send, came) = mpsc::channel();
        for bytes in [60, 40, 50] {
            let send = send.clone();
            std::thread::spawn(move || send.send(OWN.with(bytes, true, 100)));
        }
        assert!(came.recv_timeout(Duration::from_millis(40)).is_err() && all() == 150);
        // What somebody waits for does, as much of it as may wait.
        let waited_for = OWN.with(80, false, 100);
        assert_eq!(all(), 230);
        let one = send.clone();
        std::thread::spawn(move || one.send(OWN.with(30, false, 100)));
        assert!(came.recv_timeout(Duration::from_millis(40)).is_err() && all() == 230);
        drop(waited_for);
        let next = came.recv_timeout(Duration::from_secs(5)).expect("let in");
        assert!(!next.behind && all() == 180);
        drop((next, first));
        // As many of them as there is room for, and the last once one has gone.
        let second = came.recv_timeout(Duration::from_secs(5)).expect("let in");
        let third = came.recv_timeout(Duration::from_millis(200)).ok();
        assert!((1..=100).contains(&all()));
        drop((second, third));
        while came.recv_timeout(Duration::from_millis(200)).is_ok() {}
        assert_eq!(all(), 0);
    }
}
