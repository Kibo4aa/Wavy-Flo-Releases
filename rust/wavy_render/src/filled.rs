//! Where a picture is clear. A thin line drawn into a picture the size of the
//! frame fills a hundredth of it, and laid at the twenty places of a repeater
//! and the ten moments of a shutter it was read two hundred times over from
//! corner to corner. Which blocks of it hold anything is looked for once, and
//! the rest is passed over: the same pixels come out.

use std::collections::HashMap;
use std::sync::{Arc, LazyLock, Mutex, OnceLock, Weak};

use tiny_skia::Pixmap;
use wavy_gpu::Still;

use crate::share;

/// A block's side in pixels.
const SIDE: usize = 16;
/// How far past a block the pixels lie that a point in it may be read from:
/// the next one over, and one more for what rounding does to where it lies.
const NEXT: usize = 2;
/// Pixels of a row passed over or read at a time.
const STEP: usize = 32;
/// Rows looked at together first, and how many of their pixels at a time: a
/// ring as wide as the frame is in one such tile of ten.
pub(crate) const BAND: usize = 16;
const TILE: usize = 64;
/// Pictures of fewer pixels are read as they are.
const WORTH: usize = 128 * 128;

pub(crate) struct Filled {
    across: usize,
    down: usize,
    /// How many blocks above and to the left of each hold anything: a table
    /// one longer each way, so that any box of them is counted from its corners.
    before: Vec<u32>,
}

/// Whether a stretch of bytes is all noughts.
#[inline(always)]
pub(crate) fn nought(bytes: &[u8]) -> bool {
    bytes.iter().fold(0, |all, b| all | b) == 0
}

impl Filled {
    /// None where too little of the picture is clear for it to be of use.
    pub(crate) fn of(picture: &Pixmap) -> Option<Filled> {
        let (w, h) = (picture.width() as usize, picture.height() as usize);
        if w * h < WORTH {
            return None;
        }
        let (across, down) = (w.div_ceil(SIDE), h.div_ceil(SIDE));
        let data = picture.data();
        // Each block by itself, its rows on the workers.
        let mut holds = vec![0u8; across * down];
        share::rows(&mut holds, across, w * SIDE, |first, part| {
            for (k, blocks) in part.chunks_exact_mut(across).enumerate() {
                let y0 = (first + k) * SIDE;
                for y in y0..(y0 + SIDE).min(h) {
                    let row = &data[y * w * 4..(y + 1) * w * 4];
                    let mut all = 1;
                    for (block, pixels) in blocks.iter_mut().zip(row.chunks(SIDE * 4)) {
                        *block |= u8::from(!nought(pixels));
                        all &= *block;
                    }
                    // (A row or two tell as much of a picture that is full.)
                    if all != 0 {
                        break;
                    }
                }
            }
        });
        let mut before = vec![0u32; (across + 1) * (down + 1)];
        for y in 0..down {
            let mut row = 0;
            for x in 0..across {
                row += u32::from(holds[y * across + x]);
                before[(y + 1) * (across + 1) + x + 1] = before[y * (across + 1) + x + 1] + row;
            }
        }
        let held = before[before.len() - 1] as usize;
        (held * 8 <= across * down * 7).then_some(Filled { across, down, before })
    }

    /// Whether nothing is read of the picture between its nearest pixels at any
    /// point of the box from `a` to `b`, two of its corners.
    #[inline]
    pub(crate) fn clear_between(&self, a: (f64, f64), b: (f64, f64)) -> bool {
        let block = |v: f64, count: usize| ((v.max(0.0) as usize) / SIDE).min(count);
        let near = NEXT as f64;
        let (x0, x1) = (block(a.0.min(b.0) - near, self.across), block(a.0.max(b.0) + near + SIDE as f64, self.across));
        let (y0, y1) = (block(a.1.min(b.1) - near, self.down), block(a.1.max(b.1) + near + SIDE as f64, self.down));
        let at = |x: usize, y: usize| self.before[y * (self.across + 1) + x];
        at(x1, y1) + at(x0, y0) == at(x0, y1) + at(x1, y0)
    }

    /// The stretches of a band of rows, `top` to `bottom` with both, that may
    /// hold something between columns `from` and `to`. `place` says where in
    /// the picture a pixel is read, and how far before the eye that is.
    pub(crate) fn tiles(&self, (from, to): (usize, usize), (top, bottom): (usize, usize), place: impl Fn(usize, usize) -> (f64, f64, f64)) -> Vec<(usize, usize)> {
        let mut runs: Vec<(usize, usize)> = Vec::new();
        let ends = |x: usize| (place(x, top), place(x, bottom));
        let (mut x, mut left) = (from, ends(from));
        while x < to {
            let end = (x + TILE).min(to);
            let right = ends(end);
            let corners = [left.0, left.1, right.0, right.1];
            // On one side of the eye a tile is read within its corners.
            let whole = corners.iter().all(|c| c.2 > 1e-9) || corners.iter().all(|c| c.2 < -1e-9);
            let clear = whole && {
                let most = |pick: fn(f64, f64) -> f64, of: fn(&(f64, f64, f64)) -> f64| corners[1..].iter().map(of).fold(of(&corners[0]), pick);
                self.clear_between((most(f64::min, |c| c.0), most(f64::min, |c| c.1)), (most(f64::max, |c| c.0), most(f64::max, |c| c.1)))
            };
            if !clear {
                match runs.last_mut().filter(|r| r.1 == x) {
                    Some(run) => run.1 = end,
                    None => runs.push((x, end)),
                }
            }
            (x, left) = (end, right);
        }
        runs
    }

    /// The stretches of a row's `from..to` that may hold something, by STEP
    /// pixels: `place` says where in the picture a pixel is read -- along a
    /// line, as the row goes -- and None where that cannot be told.
    #[inline]
    pub(crate) fn stretches(&self, from: usize, to: usize, place: impl Fn(usize, usize) -> Option<[(f64, f64); 2]>, mut read: impl FnMut(usize, usize)) {
        let (mut begun, mut x) = (None, from);
        while x < to {
            let end = (x + STEP).min(to);
            if place(x, end - 1).is_some_and(|[a, b]| self.clear_between(a, b)) {
                if let Some(first) = begun.take() {
                    read(first, x);
                }
            } else {
                begun = begun.or(Some(x));
            }
            x = end;
        }
        if let Some(first) = begun {
            read(first, to);
        }
    }
}

/// What is known of the pictures laid lately: a picture laid once is read as
/// it is, one laid again is looked through.
struct Laid {
    /// (While this is held, no other picture lies where it lay.)
    picture: Weak<Still>,
    filled: Arc<OnceLock<Option<Arc<Filled>>>>,
    /// How many there had been when it came.
    since: u64,
}

/// All of them, by where they lie.
#[derive(Default)]
struct Lately {
    laid: HashMap<usize, Laid>,
    came: u64,
}

/// (The copies of one Repeater may be a thousand pictures, all of them asked for
/// again in every frame.)
const HELD: usize = 8192;
static LAID: LazyLock<Mutex<Lately>> = LazyLock::new(Mutex::default);

impl Lately {
    /// What was laid longest ago let go, down to half as many.
    fn make_room(&mut self) {
        self.laid.retain(|_, l| l.picture.strong_count() > 0);
        if self.laid.len() > HELD / 2 {
            let mut since: Vec<u64> = self.laid.values().map(|l| l.since).collect();
            let (_, middle, _) = since.select_nth_unstable(self.laid.len() - HELD / 2);
            let middle = *middle;
            self.laid.retain(|_, l| l.since >= middle);
        }
    }
}

/// Where a kept picture is filled, once it is laid for the second time.
pub(crate) fn of_kept(picture: &Arc<Still>) -> Option<Arc<Filled>> {
    if (picture.width() as usize) * (picture.height() as usize) < WORTH {
        return None;
    }
    let cell = {
        let mut lately = LAID.lock().unwrap_or_else(|e| e.into_inner());
        let at = Arc::as_ptr(picture) as usize;
        match lately.laid.get(&at) {
            Some(known) => known.filled.clone(),
            None => {
                if lately.laid.len() >= HELD {
                    lately.make_room();
                }
                lately.came += 1;
                let since = lately.came;
                lately.laid.insert(at, Laid { picture: Arc::downgrade(picture), filled: Arc::default(), since });
                return None;
            }
        }
    };
    cell.get_or_init(|| Filled::of(picture).map(Arc::new)).clone()
}

/// The same for one to be laid many times over: looked for at once.
pub(crate) fn of_laid(picture: &Arc<Still>) -> Option<Arc<Filled>> {
    of_kept(picture).or_else(|| of_kept(picture))
}

#[cfg(test)]
mod tests {
    use tiny_skia::{FilterQuality, Transform as Sk};
    use wavy_core::project::transform::Transform;

    use super::*;
    use crate::{lay, raster};

    /// A ring a pixel and a half wide, a few letters' worth of blots and one
    /// pixel on its own at the very corner.
    fn sparse(w: u32, h: u32) -> Pixmap {
        let mut p = Pixmap::new(w, h).unwrap();
        let mut pb = tiny_skia::PathBuilder::new();
        pb.push_circle(w as f32 / 2.0, h as f32 / 2.0, w.min(h) as f32 * 0.42);
        let mut paint = tiny_skia::Paint::default();
        paint.set_color_rgba8(240, 180, 90, 200);
        paint.anti_alias = true;
        p.stroke_path(&pb.finish().unwrap(), &paint, &tiny_skia::Stroke { width: 1.5, ..Default::default() }, Sk::identity(), None);
        paint.set_color_rgba8(20, 90, 230, 255);
        for k in 0..5 {
            p.fill_rect(tiny_skia::Rect::from_xywh(30.0 + 41.3 * k as f32, 60.0 + 17.0 * k as f32, 9.5, 14.25).unwrap(), &paint, Sk::identity(), None);
        }
        let last = p.data().len() - 4;
        p.data_mut()[last..].copy_from_slice(&[9, 8, 7, 255]);
        p
    }

    fn over(filled: &Filled) -> lay::With<'_> {
        lay::With { filled: Some(filled), dress: None }
    }

    fn ground(w: u32, h: u32) -> Pixmap {
        let mut p = Pixmap::new(w, h).unwrap();
        for (k, px) in p.data_mut().chunks_exact_mut(4).enumerate() {
            let a = (k * 7 % 256) as u8;
            px.copy_from_slice(&[a / 2, a / 3, a, a]);
        }
        p
    }

    #[test]
    fn a_picture_is_laid_the_same_with_what_is_clear_passed_over() {
        let picture = sparse(420, 310);
        let filled = Filled::of(&picture).expect("mostly clear");
        let ways = [
            Sk::from_row(1.0, 0.0, 0.0, 1.0, 12.4, -8.7),
            Sk::from_row(1.3, 0.2, -0.3, 1.1, 40.5, 22.25),
            Sk::from_row(0.21, 0.05, -0.04, 0.3, 90.0, 70.0),
            Sk::from_row(-0.9, 0.4, 0.5, 0.8, 380.0, -20.0),
            Sk::from_row(3.7, 0.0, 0.0, 2.9, -300.0, -200.0),
            Sk::from_row(0.0, 1.0, -1.0, 0.0, 330.0, 5.0),
        ];
        for t in ways {
            for (quality, opacity) in [(FilterQuality::Bilinear, 1.0), (FilterQuality::Bilinear, 0.4), (FilterQuality::Nearest, 0.8)] {
                let (mut whole, mut passed) = (ground(500, 400), ground(500, 400));
                let a = lay::draw_image(&mut whole, &picture, t, opacity, quality, None);
                let b = lay::draw_image_over(&mut passed, &picture, t, opacity, quality, over(&filled));
                assert_eq!(a, b);
                assert!(whole.data() == passed.data(), "{t:?} {quality:?} {opacity}");
                assert!(whole.data() != ground(500, 400).data());
            }
        }
        for t in [
            Transform::projective(1.3, 0.2, 0.0012, -0.15, 1.1, 0.0009, 40.5, 30.25, 1.0),
            Transform::projective(2.1, -0.4, -0.0011, 0.6, 1.7, 0.0015, 120.0, 20.0, 1.0),
            Transform::projective(0.8, 0.0, 0.004, 0.0, 0.8, -0.003, 10.0, 15.0, 1.0),
            Transform::projective(3.5, 0.3, 0.012, -0.2, 3.1, 0.018, -30.0, -12.0, 1.0),
        ] {
            let (mut whole, mut passed) = (ground(500, 400), ground(500, 400));
            let a = raster::draw_projected(&mut whole, &picture, &t);
            let b = raster::draw_projected_over(&mut passed, &picture, &t, over(&filled));
            assert_eq!(a, b);
            assert!(whole.data() == passed.data(), "{t:?}");
        }
    }

    #[test]
    fn it_is_looked_through_the_second_time_and_never_where_it_is_full() {
        let picture = Arc::new(Still::from(sparse(300, 300)));
        assert!(of_kept(&picture).is_none());
        let first = of_kept(&picture).expect("looked through");
        assert!(Arc::ptr_eq(&first, &of_kept(&picture).unwrap()));
        assert!(first.clear_between((150.0, 150.0), (170.0, 160.0)) && !first.clear_between((0.0, 0.0), (299.0, 299.0)));
        // The pixel at the corner, from the block before it.
        assert!(!first.clear_between((284.0, 284.0), (285.0, 285.0)) || !first.clear_between((286.5, 286.5), (287.0, 287.0)));
        let mut full = Pixmap::new(300, 300).unwrap();
        full.fill(tiny_skia::Color::WHITE);
        let full = Arc::new(Still::from(full));
        assert!(of_kept(&full).is_none() && of_kept(&full).is_none());
        // Too small to be worth it.
        let small = Arc::new(Still::from(sparse(100, 100)));
        assert!(of_kept(&small).is_none() && of_kept(&small).is_none());
    }

    #[test]
    fn those_laid_last_stay_known_when_there_are_too_many() {
        let picture = Arc::new(Still::from(sparse(1, 1)));
        let mut lately = Lately::default();
        for since in 1..=HELD as u64 {
            lately.laid.insert(since as usize, Laid { picture: Arc::downgrade(&picture), filled: Arc::default(), since });
        }
        lately.make_room();
        assert!(lately.laid.len() == HELD / 2 && lately.laid.values().all(|l| l.since > HELD as u64 / 2));
        drop(picture);
        lately.make_room();
        assert!(lately.laid.is_empty());
    }

    /// `cargo test -p wavy_render --release what_passing_over_saves -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn what_passing_over_saves() {
        let picture = sparse(1200, 1200);
        let took = |what: &str, work: &mut dyn FnMut()| {
            let mut best = f64::MAX;
            for _ in 0..30 {
                let began = std::time::Instant::now();
                work();
                best = best.min(began.elapsed().as_secs_f64() * 1000.0);
            }
            println!("{what:40} {best:7.3} ms");
        };
        let filled = Filled::of(&picture).unwrap();
        took("looked through", &mut || {
            let _ = Filled::of(&picture);
        });
        let mut onto = Pixmap::new(1920, 1080).unwrap();
        let turned = Sk::from_row(1.2, 0.3, -0.3, 1.2, 300.0, -300.0);
        let leaning = Transform::projective(1.5, 0.1, 0.0002, -0.1, 1.4, 0.0001, 60.0, -200.0, 1.0);
        took("turned", &mut || {
            lay::draw_image(&mut onto, &picture, turned, 1.0, FilterQuality::Bilinear, None);
        });
        took("turned, passed over", &mut || {
            lay::draw_image_over(&mut onto, &picture, turned, 1.0, FilterQuality::Bilinear, over(&filled));
        });
        took("projected", &mut || {
            raster::draw_projected(&mut onto, &picture, &leaning);
        });
        took("projected, passed over", &mut || {
            raster::draw_projected_over(&mut onto, &picture, &leaning, over(&filled));
        });
        let mut sums = vec![0u16; onto.data().len()];
        let all = [0, 0, 1920, 1080];
        took("drawn, added and cleared", &mut || {
            lay::draw_image_over(&mut onto, &picture, turned, 1.0, FilterQuality::Bilinear, over(&filled));
            lay::add_and_clear_box(&mut sums, &mut onto, all);
        });
        took("drawn, faded and cleared", &mut || {
            lay::draw_image_over(&mut onto, &picture, turned, 1.0, FilterQuality::Bilinear, over(&filled));
            lay::fade_box(&mut onto, all, 0.3, None);
            lay::clear_box(&mut onto, all);
        });
    }
}
