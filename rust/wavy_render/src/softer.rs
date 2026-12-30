//! A layer whose effects end in a blur of its own, drawn no finer than that leaves it.
//!
//! What a blur leaves holds nothing finer than the blur: and yet all that goes before it
//! -- a ramp, pushed about, twirled, spun -- was worked out at every pixel it shows over,
//! fifteen million of them for a frame of two, to be blurred over thirty-five at a time
//! in the end. So the picture is drawn by so much smaller that the boxes of its blur are
//! `FINE` to either side of a pixel wherever they would have been more, and laid as large
//! as before: a seventh of the pixels, for every effect before the blur, for the blur
//! itself, and for the memory they lie in.
//!
//! It is not drawn by a half or a quarter. Boxes are whole pixels wide, and thirty-five
//! have no half: at half the size the same blur would be one of thirty-eight, wider to
//! the eye. It is drawn at the one size at which boxes of thirteen pixels are just as
//! wide on the layer as they were, whatever that size is, and the blur is told so
//! (`effects::Chain::soft`): as wide as ever, to the last digit. A little blur of the
//! camera's lens that comes after is taken into it, the squares of their widths being
//! what adds up.
//!
//! The effects before the blur must look the same however large the picture is that they
//! are run over. Most do, and what little they do not is gone under the blur; one that
//! goes by the picture's own pixels -- a grain, a dither, a mosaic -- does not, and one that
//! fills it to its edges does not along these, which lie at whole pixels. So nothing is
//! drawn smaller but under effects that say they do (`wavy_sdk::Effect::any_size`), and
//! those that come with the program are held to it, one by one
//! (`no_effect_is_far_apart_under_a_blur_of_its_own`).

use crate::effects::{blur_boxes, box_radius, Chain};
use crate::packs;
use crate::raster::{shape_in, Ask, Plan, Rect};
use wavy_core::project::Layer;

/// The half-width of the blur's boxes, in the pixels of the picture that is drawn. What
/// lies between two of its pixels is then a line to within a fifth of one of 255 levels,
/// under the sharpest edge there can be.
const FINE: i32 = 6;

/// How many times smaller a picture must come out at the least for it to be worth being
/// another one.
const WORTH: f64 = 1.5;

/// The blur of its own that a layer's effects end in.
#[derive(Clone, Copy)]
pub struct Blur {
    pub radius: f64,
    /// Whether an effect before it goes by the edges of the picture: it fills that to
    /// them, or pushes what it holds past them.
    pub by_the_edges: bool,
}

/// How much smaller a layer's picture may be drawn, and what its blur is told then.
pub(crate) struct Softer {
    /// So many times smaller than it is as large as it shows.
    pub by: f64,
    /// The scale its blur goes by, for its boxes to be `FINE` wide.
    pub told: f64,
}

/// How much smaller the picture `plan` has may be drawn; none where it may not, or where
/// that would be next to nothing.
pub(crate) fn than(a: &Ask, plan: &Plan) -> Option<Softer> {
    let blur = a.ends?;
    let scale = plan.raster_scale;
    let side = |v: f64| (v * scale).ceil() as i32;
    let (half, of) = blur_boxes(blur.radius * scale, (side(plan.logical.w), side(plan.logical.h)));
    // As wide as the boxes are, and the lens's with them where those are little.
    let own = f64::from((2 * half + 1) * of);
    let lens = if a.focus > 0.0 { f64::from(2 * box_radius(a.focus * scale) + 1) } else { 1.0 };
    if lens > own / 3.0 {
        return None;
    }
    let wide = (own * own + lens * lens - 1.0).sqrt();
    // (A picture file is not read further apart than every other pixel.)
    let file = matches!(a.l.kind.as_bytes(), b"image" | b"video");
    let least = if file { (wide * 0.25 / scale - 0.5 - 1e-6).ceil().min(1e6) as i32 } else { 0 };
    let half = FINE.max(least);
    let by = wide / f64::from(2 * half + 1);
    if by < WORTH || blur.by_the_edges && edge_shows(a, &plan.whole, (1.5 * wide + by) / scale) {
        return None;
    }
    Some(Softer { by, told: f64::from(2 * half - 1) / blur.radius })
}

/// Whether an edge of a layer's picture, `b` all of it, lies in what the frame shows or
/// so near that a blur brings it in from `reach` away.
fn edge_shows(a: &Ask, b: &Rect, reach: f64) -> bool {
    let near = |&(x, y): &(f64, f64)| x < b.x + reach || y < b.y + reach || x > b.right() - reach || y > b.bottom() - reach;
    shape_in(a.transform, *b, a.frame).is_some_and(|(shown, _)| shown.iter().any(near))
}

/// Whether the effect `name` of the layer looks the same at this moment however large the
/// picture is that it is run over, but for what goes under a blur after it: none where it
/// does not, else whether that leaves out the picture's edges.
pub(crate) fn at_any_size(l: &Layer, name: &str, c: &Chain) -> Option<bool> {
    #[cfg(test)]
    if ANYTHING.with(std::cell::Cell::get) {
        return Some(false);
    }
    match c.packs.effect(name) {
        Some(e) => match packs::at_any_size(e, &packs::values(l, e, c.frames, c.li, c.t)) {
            wavy_sdk::WFX_ALIKE => Some(false),
            wavy_sdk::WFX_ALIKE_INSIDE => Some(true),
            _ => None,
        },
        None => matches!(name, "Fill" | "Gradient").then_some(false),
    }
}

#[cfg(test)]
thread_local! {
    /// Taking every effect's word for given: to find out which may give it.
    pub(crate) static ANYTHING: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}
