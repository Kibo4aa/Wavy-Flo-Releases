//! A layer out of the camera's focus, kept no finer than its lens leaves it.
//!
//! What a wide blur leaves of a picture holds nothing finer than the blur: it
//! is worked out on a copy so many times smaller (effects::soften), and that
//! copy is all there is to it. It is kept and laid as it is, not drawn back up
//! to the picture's own size only to be drawn down to the frame's: a layer the
//! camera flies past is fifty times its own size there and blurred by
//! thousands of pixels, and that was a picture of 125 million pixels, two
//! gigabytes on the card, at each moment of the shutter -- to tint a frame of
//! 400 000. The nearer a layer comes, the less there is to be made of it.

use std::sync::Arc;

use tiny_skia::Pixmap;
use wavy_gpu::{Laid, Soft, Source, Step, Still, Work};

use crate::card::{Carried, Drawing, Way};
use crate::effects::{box_radius, soften_exact, Floats};
use crate::share;

/// The least half-width, in its own pixels, of the boxes a blurred picture is
/// made with: nothing is seen of the pixels under so wide a blur, laid however
/// much larger.
const FINE: i32 = 12;

/// How a blur is worked out: one pixel of what it leaves for so many of the
/// picture's, across and down, and the half-width of its boxes in those.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Grain {
    pub of: i32,
    pub half: i32,
}

/// That of a blur of `radius` of the picture's pixels.
pub(crate) fn grain(radius: f64) -> Grain {
    let half = box_radius(radius);
    let of = (half / FINE).max(1);
    Grain { of, half: 1.max((half + of / 2) / of) }
}

/// Which costs are kept for it (card::own_serial).
const COSTS: u64 = 3;

/// `sharp` blurred, its corner at `at` of a picture `size` of its pixels large
/// (whole grains) with nothing round it: that picture, a grain a pixel. It may
/// stay on the card where `stays`.
pub(crate) fn blurred(sharp: &Arc<Still>, at: (i32, i32), size: (i32, i32), grain: Grain, stays: bool) -> Option<Arc<Still>> {
    let (width, height) = (size.0 / grain.of, size.1 / grain.of);
    if width <= 0 || height <= 0 {
        return None;
    }
    let mut judged = Way::Processor;
    if stays && crate::card::blurs() {
        let soft = Soft { half: grain.half, smaller: 1, across: true, down: true, laid: Laid::Instead };
        let mut run = [Drawing { serial: crate::card::own_serial(COSTS, grain.of), step: Step { work: Work::Soft(soft), through: 1.0, expected: None, halves: true, exact: false, seen: None } }];
        let carried = Carried { up: sharp.is_here().then_some(true), down: None };
        judged = crate::card::way(&run, width, height, carried, 1);
        if judged == Way::Card || judged == Way::CardAndTrial && !sharp.is_here() {
            let source = Source::Still { still: sharp.clone(), at, less: grain.of };
            if let Ok(made) = crate::card::draw_staying(&mut run, source, width, height, |_| {}) {
                return Some(made);
            }
        }
    }
    let sharp = sharp.pixels();
    let began = std::time::Instant::now();
    let made = soften_exact(gathered(sharp, at, (width, height), grain.of), grain.half).to_pixmap()?;
    if judged != Way::Processor || stays && crate::card::blurs() {
        crate::card::processor_took(crate::card::own_serial(COSTS, grain.of), began.elapsed().as_secs_f64() * 1000.0, width, height, 1);
    }
    Some(Arc::new(Still::from(made)))
}

/// A picture lying with its corner at `at`, nothing round it, as `width` by
/// `height` grains: each the mean of the `of` by `of` pixels it is of.
fn gathered(picture: &Pixmap, at: (i32, i32), (width, height): (i32, i32), of: i32) -> Floats {
    let mut out = Floats::new(width, height);
    let (w, h) = (picture.width() as i32, picture.height() as i32);
    let (row, share) = (width as usize * 4, 1.0 / (255.0 * of as f32 * of as f32));
    // The grains it reaches, and of each those pixels that are the picture's.
    let part = |n: i32, at: i32, long: i32| ((n * of - at).clamp(0, long), ((n + 1) * of - at).clamp(0, long));
    let (first, last) = ((at.0.max(0) / of).min(width), ((at.0 + w).max(0) as u32).div_ceil(of as u32).min(width as u32) as i32);
    share::rows(&mut out.px, row, (picture.data().len() / 4 / height as usize).max(width as usize), |from, lines| {
        let mut sums = vec![0u32; row];
        for (y, line) in (from as i32..).zip(lines.chunks_exact_mut(row)) {
            let (top, bottom) = part(y, at.1, h);
            if top == bottom {
                continue;
            }
            sums.fill(0);
            for from in picture.data()[top as usize * w as usize * 4..bottom as usize * w as usize * 4].chunks_exact(w as usize * 4) {
                for (x, sums) in (first..last).zip(sums[first as usize * 4..].chunks_exact_mut(4)) {
                    let (left, right) = part(x, at.0, w);
                    for p in from[left as usize * 4..right as usize * 4].chunks_exact(4) {
                        for (s, v) in sums.iter_mut().zip(p) {
                            *s += u32::from(*v);
                        }
                    }
                }
            }
            for (v, sum) in line.iter_mut().zip(&sums) {
                *v = *sum as f32 * share;
            }
        }
    });
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Something in every pixel, and nowhere the same.
    fn picture(w: u32, h: u32) -> Pixmap {
        let mut p = Pixmap::new(w, h).unwrap();
        for (k, v) in p.data_mut().chunks_exact_mut(4).enumerate() {
            let (x, y) = (k as u32 % w, k as u32 / w);
            let a = if (x / 9 + y / 7) % 3 == 0 { 0 } else { 90 + (x * 7 + y * 3) % 166 };
            v.copy_from_slice(&[(a * (x % 50) / 50) as u8, (a * (y % 40) / 40) as u8, (a / 2) as u8, a as u8]);
        }
        p
    }

    #[test]
    fn a_wide_blur_is_made_of_grains_and_a_narrow_one_of_pixels() {
        assert_eq!(grain(9.0), Grain { of: 1, half: 5 });
        assert_eq!(grain(47.0), Grain { of: 2, half: 12 });
        assert_eq!(grain(5382.0), Grain { of: 224, half: 12 });
        for radius in 1..9000 {
            let g = grain(f64::from(radius));
            assert!(g.of == 1 || (FINE..2 * FINE).contains(&g.half), "{radius}: {g:?}");
        }
    }

    /// Laid back up between its pixels, it is what the blur drawn at the
    /// picture's own size is.
    #[test]
    fn blurred_by_grains_it_is_what_it_would_be_by_pixels() {
        let sharp = Arc::new(Still::from(picture(203, 131)));
        for radius in [47.0, 80.0, 150.0, 300.0] {
            let g = grain(radius);
            let room = ((radius * 1.5) as i32 + 2).div_euclid(g.of) * g.of + g.of;
            let whole = |v: u32| (v as i32 + 2 * room + g.of - 1) / g.of * g.of;
            let size = (whole(203), whole(131));
            let small = blurred(&sharp, (room, room), size, g, false).unwrap();
            assert_eq!((small.width() as i32, small.height() as i32), (size.0 / g.of, size.1 / g.of));
            let mut all = Pixmap::new(size.0 as u32, size.1 as u32).unwrap();
            crate::lay::put(&mut all, sharp.pixels(), room, room);
            let exact = crate::effects::soften(Floats::from_pixmap(&all), radius).to_pixmap().unwrap();
            // At a grain's middle, or as near it as there is a pixel.
            let mut far = 0;
            for y in 0..small.height() as i32 {
                for x in 0..small.width() as i32 {
                    let one = |p: &Pixmap, x: i32, y: i32| p.pixel(x as u32, y as u32).unwrap();
                    let (a, b) = (one(small.pixels(), x, y), one(&exact, x * g.of + g.of / 2, y * g.of + g.of / 2));
                    for (a, b) in [(a.red(), b.red()), (a.green(), b.green()), (a.blue(), b.blue()), (a.alpha(), b.alpha())] {
                        far = far.max(a.abs_diff(b));
                    }
                }
            }
            assert!(far <= 2, "blurred by {radius}: {far} apart");
        }
    }
}
