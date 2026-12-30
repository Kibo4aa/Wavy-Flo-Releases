//! The outlines of strokes, kept for when the same line is drawn with the same pen again.
//!
//! A stroke is filled as a shape is, and its outline is made first: the line gone along on
//! both of its sides, cut into its dashes, each of them given its two ends, its corners
//! mitred. That goes by the line, the pen and how large it is seen -- and none of the
//! three changes while a layer moves, turns in space or is repeated. A tunnel of rings had
//! the same outline made two thousand times for every frame.
//!
//! One is kept from the second time it is asked for on: a dash that slides is another
//! stroke at every moment, and never the same again.

use std::collections::hash_map::DefaultHasher;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::sync::{Arc, LazyLock, Mutex, PoisonError};

use tiny_skia::{LineCap, Path, Stroke};

use crate::taper::Taper;

/// A stroke's outline, in the space its line is in; none where there is nothing of it.
pub(crate) type Rim = Option<Arc<Path>>;

/// How many bytes of them are kept, and how many are remembered to have been asked for.
const MOST: usize = 16 << 20;
const MANY: usize = 8192;

/// What a stroke is made with, beside its line.
pub(crate) struct Pen<'a> {
    pub(crate) stroke: &'a Stroke,
    pub(crate) width: f64,
    /// Its dashes: how long, how far apart, and slid along by how much.
    pub(crate) dashes: [f64; 3],
    pub(crate) taper: Option<&'a Taper>,
    /// How large it is seen: how closely its curves are followed goes by it.
    pub(crate) size: f64,
}

#[derive(Default)]
struct Kept {
    rims: HashMap<u64, Known>,
    bytes: usize,
    turn: u64,
}

struct Known {
    /// None: asked for once.
    rim: Option<Rim>,
    bytes: usize,
    last: u64,
}

impl Kept {
    /// Those not asked for the longest let go of, down to half of what may be kept.
    fn sweep(&mut self) {
        let mut all: Vec<(u64, u64, usize)> = self.rims.iter().map(|(key, known)| (known.last, *key, known.bytes)).collect();
        all.sort_unstable();
        let many = all.len();
        for (k, (_, key, bytes)) in all.into_iter().enumerate() {
            if self.bytes <= MOST / 2 && many - k <= MANY / 2 {
                break;
            }
            self.rims.remove(&key);
            self.bytes -= bytes;
        }
    }
}

fn kept() -> std::sync::MutexGuard<'static, Kept> {
    static KEPT: LazyLock<Mutex<Kept>> = LazyLock::new(Mutex::default);
    KEPT.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The outline of `line` stroked with `pen`: `make`'s, or the one it made before.
pub(crate) fn rim(line: &Path, pen: &Pen, make: impl FnOnce() -> Option<Path>) -> Rim {
    let mut h = DefaultHasher::new();
    line.points().iter().for_each(|p| h.write_u64(u64::from(p.x.to_bits()) << 32 | u64::from(p.y.to_bits())));
    line.verbs().iter().for_each(|v| h.write_u8(*v as u8));
    let s = pen.stroke;
    (s.width.to_bits(), s.line_cap == LineCap::Butt, s.line_cap == LineCap::Round, s.line_join as u8, s.miter_limit.to_bits()).hash(&mut h);
    (pen.width.to_bits(), pen.dashes.map(f64::to_bits)).hash(&mut h);
    pen.taper.map(|t| t.numbers().map(f64::to_bits)).hash(&mut h);
    pen.size.to_bits().hash(&mut h);
    let key = h.finish();
    let again = {
        let mut kept = kept();
        kept.turn += 1;
        let turn = kept.turn;
        let known = kept.rims.entry(key).or_insert(Known { rim: None, bytes: 0, last: 0 });
        let again = known.last != 0;
        known.last = turn;
        if let Some(rim) = &known.rim {
            return rim.clone();
        }
        if kept.rims.len() > MANY {
            kept.sweep();
        }
        again
    };
    let rim = make().map(Arc::new);
    if again {
        let bytes = rim.as_ref().map_or(0, |rim| std::mem::size_of_val(rim.points()) + std::mem::size_of_val(rim.verbs()));
        let mut kept = kept();
        if let Some(known) = kept.rims.get_mut(&key).filter(|known| known.rim.is_none()) {
            (known.rim, known.bytes) = (Some(rim.clone()), bytes);
            kept.bytes += bytes;
            if kept.bytes > MOST {
                kept.sweep();
            }
        }
    }
    rim
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use tiny_skia::PathBuilder;

    use super::*;

    /// The same outline is made twice at the most, another line's or another pen's is
    /// never given for it, and no more is kept than may be.
    #[test]
    fn a_stroke_is_made_once_or_twice() {
        let made = Cell::new(0);
        let ask = |radius: f32, width: f32, dash: f64, size: f64| {
            let line = PathBuilder::from_circle(3.0, -2.0, radius).expect("a circle");
            let stroke = Stroke { width, ..Stroke::default() };
            let truly = line.stroke(&stroke, size as f32);
            let rim = rim(&line, &Pen { stroke: &stroke, width: f64::from(width), dashes: [dash, 0.0, 0.0], taper: None, size }, || {
                made.set(made.get() + 1);
                line.stroke(&stroke, size as f32)
            });
            assert_eq!(rim.as_deref(), truly.as_ref());
        };
        for _ in 0..50 {
            ask(40.625, 3.5, 0.0, 1.0);
        }
        assert_eq!(made.take(), 2);
        for (radius, width, dash, size) in [(40.75, 3.5, 0.0, 1.0), (40.625, 3.75, 0.0, 1.0), (40.625, 3.5, 2.0, 1.0), (40.625, 3.5, 0.0, 1.5)] {
            ask(radius, width, dash, size);
            assert_eq!(made.take(), 1);
        }
        for k in 0..9000 {
            (0..2).for_each(|_| ask(600.0 + k as f32 / 16.0, 9.0, 0.0, 40.0));
        }
        let kept = kept();
        assert!(kept.bytes <= MOST && kept.rims.len() <= MANY + 1, "{} bytes of {} strokes", kept.bytes, kept.rims.len());
        assert_eq!(kept.bytes, kept.rims.values().map(|known| known.bytes).sum::<usize>());
    }
}
