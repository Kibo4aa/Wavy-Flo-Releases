//! Footage on its way from the one thread that reads it to those that draw with it.
//!
//! A clip's pictures come one after another, from one reader: a thread reads for all
//! the frames ahead, and each frame is drawn by another. What has to be done to a
//! picture then -- its bytes turned about, two mixed (Frame Mix), one carried part of
//! the way to the next (Pixel Motion) -- was done by the reading thread too, and all
//! the others waited for it: a layer slowed down with Pixel Motion held a film to
//! eighteen frames a second on ten cores, seven of them idle. Here only what has been
//! read is handed on (`Film`), and it is made (`made`) by whoever draws the frame.
//!
//! Frames that show the same picture -- footage of 30 a second in a film of 60, a clip
//! slowed down or held -- are given one and the same: made once, and what the renderer
//! keeps of a layer with effects on it is good for all of them.

use std::sync::{Arc, Mutex, OnceLock, PoisonError, Weak};

use wavy_media::footage::Read;

use crate::Footage;

/// A video layer's footage for a frame, as it was read.
#[derive(Clone)]
pub struct Film {
    read: Read,
    made: Made,
}

type Made = Arc<OnceLock<Option<Footage>>>;

/// What was made of a picture of footage, or of two and how far it is between them:
/// for as long as whoever read them keeps them.
struct Kept {
    of: [Weak<Vec<u8>>; 2],
    between: u64,
    made: Made,
}

/// What `read` is or will be, the same for all that are given the same pictures.
fn kept(read: &Read) -> Made {
    static KEPT: Mutex<Vec<Kept>> = Mutex::new(Vec::new());
    let (of, between) = match read {
        Read::Whole(p) => ([&p.data, &p.data], u64::MAX),
        Read::Mixed(first, second, amount) => ([&first.data, &second.data], amount.to_bits()),
        // (Of another sign than the same two mixed.)
        Read::Carried(between) => (between.of(), (-between.amount()).to_bits()),
    };
    let mut kept = KEPT.lock().unwrap_or_else(PoisonError::into_inner);
    // (The place of a picture gone is no other's while it is still pointed to from here.)
    kept.retain(|k| k.of.iter().all(|p| p.strong_count() > 0));
    let same = |k: &Kept| k.of.iter().zip(of).all(|(a, b)| std::ptr::eq(a.as_ptr(), Arc::as_ptr(b)));
    if let Some(k) = kept.iter().find(|k| k.between == between && same(k)) {
        return k.made.clone();
    }
    // Of all the moments between two pictures only the last: there may be hundreds.
    kept.retain(|k| k.between == u64::MAX || between == u64::MAX || !same(k));
    let made = Made::default();
    kept.push(Kept { of: of.map(Arc::downgrade), between, made: made.clone() });
    made
}

impl Film {
    /// None for one of no size.
    pub fn new(read: Read) -> Option<Film> {
        let (w, h) = read.size();
        (w > 0 && h > 0).then(|| Film { made: kept(&read), read })
    }

    /// How large it is shown.
    pub fn size(&self) -> (f64, f64) {
        let (w, h) = self.read.size();
        (f64::from(w), f64::from(h))
    }

    /// Whether nothing shows through it, as far as that is known without a look at its
    /// pixels.
    pub fn known_opaque(&self) -> bool {
        self.read.known_opaque()
    }

    /// The picture made, unless another thread has or is about to have it.
    pub fn made(&self) -> Option<Footage> {
        let make = || Footage::read(&self.read.made(), None);
        // A thread with others to help it may be given another piece of the frame while
        // it waits for them, one that asks for this very picture: it must not find itself
        // in the middle of making it.
        if rayon::current_thread_index().is_some() && rayon::current_num_threads() > 1 {
            if let Some(made) = self.made.get() {
                return made.clone();
            }
            let made = make();
            return self.made.get_or_init(|| made).clone();
        }
        self.made.get_or_init(make).clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use wavy_media::footage::{footage_read, mix_frames, FrameSource, Shown};
    use wavy_media::Picture;

    /// Footage of a picture each hundredth of a second, the last two kept as readers do.
    #[derive(Default)]
    struct Reel {
        held: Vec<(i64, Picture)>,
    }

    impl FrameSource for Reel {
        fn video_frame(&mut self, _: &str, time: i64) -> Result<Shown, String> {
            let n = (time / 100_000).min(9);
            if let Some((_, picture)) = self.held.iter().find(|(k, _)| *k == n) {
                return Ok(Shown { picture: picture.clone(), start: n * 100_000, length: 100_000 });
            }
            let data = (0..40u32 * 30).flat_map(|i| [(i % 251) as u8, (n * 20) as u8, (i / 40) as u8, 7]).collect();
            let picture = Picture::new(40, 30, data, false);
            self.held.insert(0, (n, picture.clone()));
            self.held.truncate(2);
            Ok(Shown { picture, start: n * 100_000, length: 100_000 })
        }
    }

    fn film(reel: &mut Reel, time: i64, blend: i32) -> Film {
        Film::new(footage_read(reel, "clip", time, blend).expect("a picture").0).expect("of a size")
    }

    #[test]
    fn frames_that_show_the_same_picture_are_given_one_and_the_same() {
        let mut reel = Reel::default();
        let shown: Vec<Footage> = [0, 40_000, 99_999, 100_000].map(|t| film(&mut reel, t, 0).made().expect("made")).into();
        assert!(Arc::ptr_eq(&shown[0].picture, &shown[1].picture) && Arc::ptr_eq(&shown[1].picture, &shown[2].picture));
        assert!(!Arc::ptr_eq(&shown[2].picture, &shown[3].picture));
        assert_eq!((shown[0].width, shown[0].height), (40.0, 30.0));
        // Turned about and opaque, as `Footage::read` has it.
        let pixel = shown[3].picture.pixels().pixels()[41];
        assert_eq!([pixel.red(), pixel.green(), pixel.blue(), pixel.alpha()], [1, 20, 41, 255]);
    }

    #[test]
    fn a_moment_between_two_is_what_the_reader_would_have_made() {
        for blend in [1, 2] {
            let mut reel = Reel::default();
            for (time, amount) in [(125_000, 0.25), (150_000, 0.5), (150_000, 0.5), (190_000, 0.9), (150_000, 0.5)] {
                let film = film(&mut reel, time, blend);
                assert!(film.known_opaque() && film.size() == (40.0, 30.0));
                let made = film.made().expect("made");
                let of = |n: usize| reel.held.iter().find(|(k, _)| *k == n as i64).expect("held").1.clone();
                let was = if blend == 1 {
                    mix_frames(&of(1), &of(2), amount)
                } else {
                    let whole = |p: Picture| wavy_media::pixelmotion::Image::new(40, 30, p.to_rgba());
                    let mut made = wavy_media::pixelmotion::pixel_motion_frame(&whole(of(1)), &whole(of(2)), amount);
                    made.rgba.chunks_exact_mut(4).for_each(|p| p.swap(0, 2));
                    Picture::new(40, 30, made.rgba, false)
                };
                assert!(made.picture.pixels().data() == Footage::read(&was, None).expect("made").picture.pixels().data(), "blend {blend} at {amount}");
                // The same moment again is the same picture.
                assert!(Arc::ptr_eq(&made.picture, &self::film(&mut reel, time, blend).made().expect("made").picture));
            }
        }
    }

    #[test]
    fn many_threads_that_want_it_at_once_get_the_one() {
        let mut reel = Reel::default();
        let film = film(&mut reel, 130_000, 2);
        let all: Vec<_> = std::thread::scope(|scope| {
            let each: Vec<_> = (0..6).map(|_| scope.spawn(|| film.made().expect("made").picture)).collect();
            each.into_iter().map(|t| t.join().expect("drawn")).collect()
        });
        assert!(all.iter().all(|p| Arc::ptr_eq(p, &all[0])));
        // And in a pool, where each may be given another's work while it waits.
        let film = self::film(&mut reel, 140_000, 2);
        let pool = rayon::ThreadPoolBuilder::new().num_threads(4).build().expect("threads");
        let all: Vec<_> = pool.install(|| {
            use rayon::prelude::*;
            (0..16).into_par_iter().map(|_| film.made().expect("made").picture).collect()
        });
        assert!(all.iter().all(|p| Arc::ptr_eq(p, &all[0])));
    }
}
