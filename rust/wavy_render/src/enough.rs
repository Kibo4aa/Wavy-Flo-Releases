//! How many moments of the shutter are enough.
//!
//! What goes past while the shutter is open is drawn at moments of it, and the mean of
//! those is its blur. They are counted by the way: one every four pixels, and never fewer
//! than eight, which is what an edge drawn sharp wants, placed as it is to a part of a
//! pixel. But of what way? And how sharp?
//!
//! The way is that of what is seen. A row of rings that the camera flies through is, for
//! the most part, rings gone by beside it, out of the frame, and rings whose boxes fill
//! the frame where there is nothing in it but the hole in them: they had forty-eight
//! moments for the pace of corners that nobody saw, each time over the whole of the frame.
//! So a layer is asked copy by copy, and a line for where the line goes.
//!
//! And how closely the moments must lie goes by how soft the thing is that goes: the mean
//! of `n` moments of an edge as wide as `w` that goes `t` strays from the blur it stands
//! for by a share of `t / (w n^2)`. What the camera's lens blurs by a hundred pixels as it
//! goes past by a thousand -- the nearer to the camera, the more of both -- is as good at
//! sixteen of them as at two hundred and fifty.

use wavy_core::project::frame::Frames;
use wavy_core::project::{Layer, Scene};

use crate::raster::{self, Rect};
use crate::repeat::{Plane, Repeated, Seen, Stands};
use crate::travel::{self, Seen as Shows};
use crate::{blend, effects, extrude, host, lights, masks, particles, projection, shapegradient, shapes, surface, text, Renderer};

/// How closely moments lie of what is sharp, in pixels of the frame.
const APART: f64 = 4.0;
/// The most and, of what goes farther than the law below is asked for, the least of them.
pub(crate) const MOST: usize = 48;
pub(crate) const LEAST: usize = 8;

/// So many for a way as long as the edge is wide: the mean is then within one of 255
/// levels of the blur, under the edge that a blur has left of one from black to white.
const LAW: f64 = 4.5;
/// Not farther from one to the next than so many times the width of the blur: a row of
/// stripes just as far apart as the moments are would come out as stripes again.
const RIPPLE: f64 = 1.2;

/// How many there are along a way of `far` pixels of the frame, that far apart. (Of one
/// that comes from behind the camera there is no telling how far: as many as can be.)
pub(crate) fn along(far: f64) -> usize {
    ((far / APART - 1e-6).ceil() as usize).saturating_add(1)
}

/// How many of them what goes `far` pixels of the frame is drawn at, however sharp.
pub(crate) fn at_steps(far: f64) -> usize {
    along(far).clamp(LEAST, MOST)
}

/// How many are enough for what goes so many times as far as the blur is wide that all of it
/// has gone through. (An even number: what jumps as the frame itself comes is then half and
/// half as ever.)
pub(crate) fn for_widths(widths: f64) -> usize {
    if !widths.is_finite() {
        return MOST;
    }
    let least = (LAW * widths.max(0.0).sqrt()).max(widths / RIPPLE);
    ((least / 2.0).ceil() as usize * 2).clamp(2, MOST)
}

/// How far what shows of a layer goes while the shutter is open.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Goes {
    /// Nothing of it shows, all that time.
    Unseen,
    /// So far, in pixels of the frame, as moments are counted by (`at_steps`); and how many
    /// are enough for that.
    So(f64, usize),
}

/// Whether what a blend mode makes of a layer goes no steeper than twice as far as the
/// layer itself does: a mean that is nearly right is nearly right then after it, too.
fn gentle(mode: blend::Mode) -> bool {
    use tiny_skia::BlendMode as Q;
    matches!(mode, blend::Mode::Qt(Q::SourceOver | Q::Plus | Q::Screen | Q::Multiply | Q::Lighten | Q::Darken | Q::SourceAtop | Q::DestinationIn | Q::DestinationOut | Q::Difference | Q::Exclusion))
}

/// A layer's plane and the ways its copies stand, at one moment.
type Look = (Plane, [Seen; 3]);
/// Looked at so many times on its way.
const LOOKS: usize = 8;

impl Renderer {
    /// How far goes what shows of layer `li` while the shutter is open about `center`, from
    /// the Main's frame `first` to `last`, copy by copy where it is repeated in a row; `t`
    /// is its own frame, `own` its box and `corners` how far the corners of that go, its
    /// copies taken to lie in its own plane.
    ///
    /// The box is not all there is to it. Of a floor that runs from under the camera to far
    /// off the near end goes by out of sight, at many times the pace of anything that is
    /// seen; of a row of rings that the camera flies through, the ones beside it are out of
    /// the frame, and the hole in them is all there is where their boxes are.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn what_goes(&self, l: &Layer, s: &Scene, frames: &Frames, li: usize, (t, center): (f64, f64), (first, last): (f64, f64), (own, corners): (Rect, f64), size: (u32, u32)) -> Goes {
        let all = Goes::So(corners, MOST);
        // (Not of one whose shadow may go where it is seen, itself out of sight. What is in a
        // group laid by its own transform shows where that puts it.)
        let stands_still = corners < 0.5 && !l.repeater_enabled;
        if stands_still || self.unplaced || l.repeater_only.is_some() || l.kind == "model" || lights::throws_a_shadow(s, l, center) {
            return all;
        }
        let Some(round) = self.drawn_round(l, s, frames, li, own) else { return all };
        let (view, shows) = self.sight(s, size);
        let around = |r: Rect, by: f64| r.adjusted(-by, -by, by, by);
        let main = crate::main_transform(l);
        let own = if raster::has_main_transform(l) { raster::map_rect(&main, own) } else { own };
        let lens = crate::depth_of_field_blur(l, s, frames, li, center);
        let (drawn, seen_in) = (around(own, round + 1.5 * lens), around(shows, 1.5 * lens * view.m11()));
        let packs = self.packs.clone();
        let of = Repeated::of(s, frames, li, &packs, self.view_of(s, size));
        let at = |k: usize| -> Look { of.stands(first + (last - first) * k as f64 / LOOKS as f64, 0.0) };
        let few = [at(0), at(LOOKS / 2), at(LOOKS)];
        let mut many: Option<[Look; LOOKS + 1]> = None;
        let mut soft: Option<f64> = None;
        let mut line: Option<Option<Line>> = None;
        let (mut most, mut enough) = (-1f64, 0);
        for copy in crate::repeater_range(l) {
            let stands = l.repeater_enabled.then(|| Stands::of(l, copy as u32));
            let put = |(plane, steps): &Look| stands.map_or(*plane, |stands| stands.on(plane, steps));
            let three = few.each_ref().map(&put);
            if travel::out_of_sight(&three.each_ref().map(Plane::transform), drawn, seen_in) {
                continue;
            }
            // (Where a copy's own corners go: one that comes nearer than the others farther.)
            let goes = if stands.is_none() { corners } else { corners_go(&three[0], &three[2], own) };
            let soft = *soft.get_or_insert_with(|| self.softness(l, s, frames, li, t, center));
            let mut went = (goes, MOST);
            // (Only where that makes fewer of them.)
            if soft > 0.0 || self.samples_over(goes) > if self.blur_cap > 0 { 2 } else { LEAST } {
                let places = many.get_or_insert_with(|| std::array::from_fn(at)).each_ref().map(&put);
                let line = line.get_or_insert_with(|| self.line_alone(l, s, frames, li, (t, center)));
                let (shown, widths) = match line {
                    Some(line) => match travel::of_a_line(&places, &line.points, line.room + 1.5 * lens, soft, shows) {
                        // (Its colour, all over the frame or nowhere in it.)
                        (Shows::Nothing, _) if line.filled => (Shows::Goes(0.0), 0.0),
                        told => told,
                    },
                    None => (Shows::Untold, f64::INFINITY),
                };
                let (shown, widths) = if shown == Shows::Untold {
                    let places = places.each_ref().map(Plane::transform);
                    let at = |k: f64| places[(k * LOOKS as f64).round() as usize].clone();
                    let slides = if soft > 0.0 { travel::slides_by(&at, drawn, seen_in) } else { None };
                    (travel::of_what_shows(&at, drawn, seen_in), slides.map_or(f64::INFINITY, |far| far / soft))
                } else {
                    (shown, widths)
                };
                match shown {
                    Shows::Nothing => continue,
                    // A pixel from one to the next, not four, as long as that makes no more of
                    // them than its corners would have had: what is seen of it is then as smooth
                    // as it was.
                    Shows::Goes(far) => went = (if far < 0.5 { far } else { corners.min(APART * far).max(far) }, for_widths(widths)),
                    Shows::Untold => went.1 = MOST,
                }
            }
            most = most.max(went.0);
            enough = enough.max(went.1);
        }
        if most < 0.0 { Goes::Unseen } else { Goes::So(most, enough) }
    }

    /// The radius of the blur that all that is laid of the layer has gone through, in its
    /// own space: the camera's lens's, or its own where its effects end in that. 0 where
    /// anything of it may be laid sharp.
    fn softness(&self, l: &Layer, s: &Scene, frames: &Frames, li: usize, t: f64, center: f64) -> f64 {
        let picture = matches!(l.kind.as_bytes(), b"rect" | b"circle" | b"shape" | b"star" | b"polygon" | b"fill" | b"text" | b"image" | b"video");
        // Its masks cut it as it is laid, and light and a picture cast on it fall on it then.
        let after = || masks::any(l) || lights::can_take_light(l) && lights::scene_has_lights(s, center) || projection::can_show(l) && !l.projection().picture.is_empty();
        let more = || particles::emits(l) || l.particles_on || extrude::depth(l, frames, li, t) > 0.0 || crate::time_trails(&self.packs, l, frames, li, t).is_some();
        if !picture || after() || more() {
            return 0.0;
        }
        let own = if self.hosted(l) || surface::colour_pass(l) || surface::stroke_pass_on(l) || text::stroked(l) { 0.0 } else { effects::ends_blurred(l) };
        own.max(crate::depth_of_field_blur(l, s, frames, li, center))
    }

    fn hosted(&self, l: &Layer) -> bool {
        host::host_effects().is_some_and(|h| host::hosted(h.as_ref(), l).next().is_some())
    }

    /// The outline of a layer of which that is all there is to see going: a shape with
    /// nothing done to it, in one colour where it is filled.
    fn line_alone(&self, l: &Layer, s: &Scene, frames: &Frames, li: usize, (t, center): (f64, f64)) -> Option<Line> {
        let filled = if shapes::parametric(l) { l.shape_fill } else { l.shape_closed && l.shape_fill };
        let plain = || !raster::needs_raster(l, true, &self.packs) && !masks::any(l) && !self.hosted(l) && extrude::depth(l, frames, li, t) <= 0.0 && !particles::emits(l) && !l.particles_on;
        let one_colour = || shapegradient::gradient_of(l, false).is_none() && !surface::vector_gradient(l) && !(lights::can_take_light(l) && lights::scene_has_lights(s, center));
        if l.kind == "text" || !plain() || filled && !one_colour() || projection::can_show(l) && !l.projection().picture.is_empty() {
            return None;
        }
        let mut points = travel::line_of(l, frames, li, t)?;
        if raster::has_main_transform(l) {
            let main = crate::main_transform(l);
            for (contour, apart) in &mut points {
                contour.iter_mut().for_each(|p| *p = main.map(p.0, p.1));
                // (As much farther apart along it as the points are at the most.)
                let large = (main.m11().hypot(main.m12())).max(main.m21().hypot(main.m22()));
                *apart *= large.max(1.0);
            }
        }
        Some(Line { points, room: 2.0 * l.stroke_width.max(0.0), filled })
    }

    /// Whether as many moments as are enough for how far a layer goes are enough for what
    /// is seen of it: it is the same all the while, and laid as it is.
    pub(crate) fn enough_will_do(&self, l: &Layer) -> bool {
        gentle(crate::shutter::laid_as(l)) && !crate::keys::chain_may_vary(l, &self.packs, self.hosted(l))
    }
}

/// A shape's outline (`travel::line_of`), how far round it is drawn, and whether it is
/// filled.
struct Line {
    points: Vec<(Vec<(f64, f64)>, f64)>,
    room: f64,
    filled: bool,
}

/// How far the corners and the middle of box `b` go from one place to another.
fn corners_go(first: &Plane, last: &Plane, b: Rect) -> f64 {
    let points = [(b.x, b.y), (b.right(), b.y), (b.right(), b.bottom()), (b.x, b.bottom()), b.center()];
    points.into_iter().fold(0.0, |far, p| match (first.put_before(p), last.put_before(p)) {
        (Some(a), Some(b)) => far.max((b.0 - a.0).hypot(b.1 - a.1)),
        _ => f64::INFINITY,
    })
}
