//! A layer drawn through a picture of its own, as paintComposition draws a
//! layer with effects (engine.cpp, the `needsRaster` branch): its box in its
//! own space grown by what its effects reach, the picture's scale taken from
//! how large the layer shows (held to quarter octaves while it zooms), the
//! picture's corners put on whole pixels where the layer is neither turned
//! nor stretched, the layer drawn into it, the effects run over it, and the
//! picture drawn back where the layer is. A layer whose one effect is a glow
//! or a drop shadow and whose picture would be large has its halo worked
//! out alone at the scale its blur needs and laid under the layer drawn
//! straight, as there.
//!
//! Text also goes through a picture where its transform is flat, as in the
//! Qt program: placed on whole pixels, it is the same either way, and
//! moving or turned, the picture is what the Qt program resamples.

use std::sync::Arc;

use tiny_skia::Pixmap;
use wavy_core::project::transform::{Transform, TX_TRANSLATE};
use wavy_core::project::{Layer, Scene};

use crate::between::{self, Added, End, Laid, Through, Words};
use crate::filled::{Filled, BAND};
use crate::lay::{Dress, With};
use crate::over::{self, Over, Shared};

/// QRectF: a corner and a size.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

impl Rect {
    pub const NULL: Rect = Rect { x: 0.0, y: 0.0, w: 0.0, h: 0.0 };

    pub fn new(x: f64, y: f64, w: f64, h: f64) -> Rect {
        Rect { x, y, w, h }
    }

    fn from_corners(left: f64, top: f64, right: f64, bottom: f64) -> Rect {
        Rect { x: left, y: top, w: right - left, h: bottom - top }
    }

    /// QRectF::contains: a point within it, its edges included.
    pub fn contains(&self, x: f64, y: f64) -> bool {
        let (l, r) = if self.w < 0.0 { (self.x + self.w, self.x) } else { (self.x, self.x + self.w) };
        let (t, b) = if self.h < 0.0 { (self.y + self.h, self.y) } else { (self.y, self.y + self.h) };
        l != r && t != b && x >= l && x <= r && y >= t && y <= b
    }

    pub fn right(&self) -> f64 {
        self.x + self.w
    }

    pub fn bottom(&self) -> f64 {
        self.y + self.h
    }

    pub(crate) fn area(&self) -> f64 {
        self.w * self.h
    }

    pub fn center(&self) -> (f64, f64) {
        (self.x + self.w / 2.0, self.y + self.h / 2.0)
    }

    /// QRectF::isNull.
    pub fn is_null(&self) -> bool {
        self.w == 0.0 && self.h == 0.0
    }

    /// QRectF::isEmpty.
    pub fn is_empty(&self) -> bool {
        !(self.w > 0.0) || !(self.h > 0.0)
    }

    pub fn adjusted(&self, l: f64, t: f64, r: f64, b: f64) -> Rect {
        Rect { x: self.x + l, y: self.y + t, w: self.w + r - l, h: self.h + b - t }
    }

    /// Left, right, top and bottom, whichever way round the size runs.
    fn sides(&self) -> (f64, f64, f64, f64) {
        let (l, r) = if self.w < 0.0 { (self.x + self.w, self.x) } else { (self.x, self.x + self.w) };
        let (t, b) = if self.h < 0.0 { (self.y + self.h, self.y) } else { (self.y, self.y + self.h) };
        (l, r, t, b)
    }

    /// QRectF::intersected.
    pub fn intersected(&self, o: &Rect) -> Rect {
        let (l1, r1, t1, b1) = self.sides();
        let (l2, r2, t2, b2) = o.sides();
        if l1 >= r2 || l2 >= r1 || t1 >= b2 || t2 >= b1 {
            return Rect::NULL;
        }
        Rect::from_corners(l1.max(l2), t1.max(t2), r1.min(r2), b1.min(b2))
    }

    /// QRectF::united.
    pub fn united(&self, o: &Rect) -> Rect {
        if o.is_null() {
            return *self;
        }
        if self.is_null() {
            return *o;
        }
        let (l1, r1, t1, b1) = self.sides();
        let (l2, r2, t2, b2) = o.sides();
        Rect::from_corners(l1.min(l2), t1.min(t2), r1.max(r2), b1.max(b2))
    }

    /// QRectF::toAlignedRect, as a QRectF again.
    pub fn aligned(&self) -> Rect {
        let (xmin, xmax) = (self.x.floor(), (self.x + self.w).ceil());
        let (ymin, ymax) = (self.y.floor(), (self.y + self.h).ceil());
        Rect { x: xmin, y: ymin, w: xmax - xmin, h: ymax - ymin }
    }
}

/// qRound of a double as MSVC builds Qt.
pub fn qround(d: f64) -> i32 {
    if d >= 0.0 {
        (d + 0.5) as i32
    } else {
        (d - 0.5) as i32
    }
}

/// QTransform::mapRect.
pub fn map_rect(t: &Transform, r: Rect) -> Rect {
    let kind = t.kind();
    if kind <= TX_TRANSLATE {
        return Rect { x: r.x + t.dx(), y: r.y + t.dy(), ..r };
    }
    if kind <= wavy_core::project::transform::TX_SCALE {
        let (mut x, mut y) = (t.m11() * r.x + t.dx(), t.m22() * r.y + t.dy());
        let (mut w, mut h) = (t.m11() * r.w, t.m22() * r.h);
        if w < 0.0 {
            w = -w;
            x -= w;
        }
        if h < 0.0 {
            h = -h;
            y -= h;
        }
        return Rect { x, y, w, h };
    }
    let corners = [(r.x, r.y), (r.x + r.w, r.y), (r.x + r.w, r.y + r.h), (r.x, r.y + r.h)];
    let (mut xmin, mut ymin, mut xmax, mut ymax) = (f64::MAX, f64::MAX, f64::MIN, f64::MIN);
    for (cx, cy) in corners {
        let (x, y) = t.map(cx, cy);
        xmin = xmin.min(x);
        ymin = ymin.min(y);
        xmax = xmax.max(x);
        ymax = ymax.max(y);
    }
    Rect { x: xmin, y: ymin, w: xmax - xmin, h: ymax - ymin }
}

/// An affine transform's inverse (QTransform::inverted for the kinds a
/// layer's flat transform takes); `None` when it has none.
pub fn inverted(t: &Transform) -> Option<Transform> {
    let kind = t.kind();
    if kind <= TX_TRANSLATE {
        return Some(Transform::from_translate(-t.dx(), -t.dy()));
    }
    if kind <= wavy_core::project::transform::TX_SCALE {
        if t.m11() == 0.0 || t.m22() == 0.0 {
            return None;
        }
        let (a, d) = (1.0 / t.m11(), 1.0 / t.m22());
        return Some(Transform::affine(a, 0.0, 0.0, d, -t.dx() * a, -t.dy() * d));
    }
    if !t.is_affine() {
        return None;
    }
    let det = t.m11() * t.m22() - t.m12() * t.m21();
    if det == 0.0 {
        return None;
    }
    let inv = 1.0 / det;
    let (m11, m12, m21, m22) = (t.m22() * inv, -t.m12() * inv, -t.m21() * inv, t.m11() * inv);
    let dx = (t.m21() * t.dy() - t.m22() * t.dx()) * inv;
    let dy = (t.m12() * t.dx() - t.m11() * t.dy()) * inv;
    Some(Transform::affine(m11, m12, m21, m22, dx, dy))
}

/// sceneHasKeyedMotion: whether anything in the Main is keyed to change.
pub fn scene_has_keyed_motion(s: &Scene) -> bool {
    s.layers.iter().any(|l| l.p.iter().any(|p| p.varies()) || l.extra_curves.iter().any(|p| p.varies()))
}

/// layerScaleAnimated: the layer's scale, or a parent's, keyed to change.
pub fn layer_scale_animated(l: &Layer, s: &Scene) -> bool {
    let mut current = Some(l);
    for _ in 0..16 {
        let Some(c) = current else { return false };
        if c.p.get(2).is_some_and(|p| p.varies()) || c.p.get(3).is_some_and(|p| p.varies()) {
            return true;
        }
        if c.parent_id.is_empty() {
            return false;
        }
        current = s.layers.iter().find(|x| x.id == c.parent_id).map(|a| &**a);
    }
    false
}

/// layerHasMainTransform.
pub fn has_main_transform(l: &Layer) -> bool {
    l.main_scale_x != 1.0 || l.main_scale_y != 1.0 || l.main_rotation != 0.0 || l.main_anchor_x != 0.0 || l.main_anchor_y != 0.0
}

/// steadyHaloScale: the scale a zooming layer's one halo is worked out at,
/// once the screen is finer than its blur needs; 0 where it is too large.
fn steady_halo_scale(radius: f64, logical: &Rect) -> f64 {
    if !(radius > 0.0) {
        return 0.0;
    }
    let steady = 2f64.powf(((8.0 / radius).log2() * 2.0 - 1e-6).ceil() / 2.0);
    if logical.w * steady * logical.h * steady <= 4_194_304.0 {
        steady
    } else {
        0.0
    }
}

/// Whether the Qt program draws this layer through a picture of its own
/// (paintComposition's needsRaster): text and an effected fill laid flat,
/// and every layer with a halo, a colour or stroke pass or a pack effect.
pub fn needs_raster(l: &Layer, flat: bool, packs: &crate::packs::Packs) -> bool {
    let plain_fill = l.kind == "fill" && l.applied_effects.is_empty() && l.surface_effects.is_empty();
    (flat && (l.kind == "text" || (l.kind == "fill" && !plain_fill)))
        // Their gradients and textures are painted flat, and seen in 3D with
        // their picture.
        || !flat && (l.kind == "text" || l.kind == "fill") && (crate::dress::uses_texture(l) || crate::surface::folded_effects(l).iter().any(|name| name == "Gradient"))
        // Letters' strokes are built from their distance, in the layer's own
        // picture, in 3D too.
        || crate::text::stroked(l)
        || l.blur != 0.0
        || l.glow != 0.0
        || l.shadow != 0.0
        || crate::surface::colour_pass(l)
        || crate::surface::stroke_pass_on(l)
        || packs.carried(l)
}

/// What of a layer the frame shows (`shown_in`).
pub struct Shown {
    /// The box round it, in the layer's own space.
    pub part: Rect,
    /// Whether all of the layer is in front of the camera, not only this.
    pub in_front: bool,
    /// How large it shows where it shows largest: pixels of the frame to one
    /// of the layer's.
    pub largest: f64,
}

/// What of the box `b` of a layer's own space `frame` (in pixels) shows once
/// `t` lays it there: None where none of it does -- beyond an edge of the
/// frame, or behind the camera. Seen in perspective, a plane may run past the
/// camera: only what is in front of it counts, however the rest would map.
pub fn shown_in(t: &Transform, b: Rect, frame: Rect) -> Option<Shown> {
    let (shown, in_front) = shape_in(t, b, frame)?;
    let deep = |(x, y): (f64, f64)| t.m13() * x + t.m23() * y + t.m33();
    let across = |(x, y): (f64, f64)| t.m11() * x + t.m21() * y + t.dx();
    let down = |(x, y): (f64, f64)| t.m12() * x + t.m22() * y + t.dy();
    let (mut left, mut top, mut right, mut bottom) = (f64::MAX, f64::MAX, f64::MIN, f64::MIN);
    let mut largest = 0.0f64;
    for &p in &shown {
        left = left.min(p.0);
        top = top.min(p.1);
        right = right.max(p.0);
        bottom = bottom.max(p.1);
        // One step of the layer's x, and of its y, at that point.
        let w = deep(p).max(1e-6);
        let (x, y) = (across(p) / w, down(p) / w);
        largest = largest.max(((t.m11() - x * t.m13()) / w).hypot((t.m12() - y * t.m13()) / w)).max(((t.m21() - x * t.m23()) / w).hypot((t.m22() - y * t.m23()) / w));
    }
    Some(Shown { part: Rect::from_corners(left, top, right, bottom), in_front, largest })
}

/// The corners of what shows of it (`shown_in`), in turn, in the layer's own space, and
/// whether all of the box is in front of the camera.
pub(crate) fn shape_in(t: &Transform, b: Rect, frame: Rect) -> Option<(Vec<(f64, f64)>, bool)> {
    // How deep a point of the plane lies is a sum of its x and y, and so is
    // each side of the frame at that depth: the box is cut at them one by one.
    let deep = |(x, y): (f64, f64)| t.m13() * x + t.m23() * y + t.m33();
    let across = |(x, y): (f64, f64)| t.m11() * x + t.m21() * y + t.dx();
    let down = |(x, y): (f64, f64)| t.m12() * x + t.m22() * y + t.dy();
    let corners = [(b.x, b.y), (b.right(), b.y), (b.right(), b.bottom()), (b.x, b.bottom())];
    // (A little beyond the frame's edges: a picture is read between pixels.)
    let f = frame.adjusted(-2.0, -2.0, 2.0, 2.0);
    let sides: [&dyn Fn((f64, f64)) -> f64; 5] = [
        &|p| deep(p) - 1e-6,
        &|p| across(p) - f.x * deep(p),
        &|p| f.right() * deep(p) - across(p),
        &|p| down(p) - f.y * deep(p),
        &|p| f.bottom() * deep(p) - down(p),
    ];
    let in_front = corners.iter().all(|&p| sides[0](p) > 0.0);
    let mut shown = corners.to_vec();
    for side in sides {
        let mut cut = Vec::with_capacity(shown.len() + 1);
        for k in 0..shown.len() {
            let (p, q) = (shown[k], shown[(k + 1) % shown.len()]);
            let (a, z) = (side(p), side(q));
            if a >= 0.0 {
                cut.push(p);
            }
            if (a >= 0.0) != (z >= 0.0) {
                let at = a / (a - z);
                cut.push((p.0 + (q.0 - p.0) * at, p.1 + (q.1 - p.1) * at));
            }
        }
        shown = cut;
        if shown.is_empty() {
            return None;
        }
    }
    Some((shown, in_front))
}

/// How a layer is put through its picture: worked out by `plan`.
pub struct Plan {
    /// The picture's place in the layer's space (after its main transform).
    pub logical: Rect,
    /// The layer's box there.
    pub bounds: Rect,
    pub raster_scale: f64,
    /// How many times smaller than it shows it is drawn, under a wide blur of
    /// the lens or of its own.
    pub softer: f64,
    /// One halo, worked out alone at `halo_scale` over `halo_logical`, laid
    /// under the layer drawn straight.
    pub one_halo: Option<Halo>,
    /// Only a part of the layer, cut to what the frame can show; and all it is a part of.
    pub clipped: bool,
    pub whole: Rect,
    /// The scale the blur its effects end in is told, where it is drawn no finer than
    /// that leaves it (softer.rs): the lens's blur is in it then.
    pub soft: Option<f64>,
    /// The moments of the shutter that share it.
    pub(crate) shared: Option<Arc<Shared>>,
}

pub struct Halo {
    pub logical: Rect,
    pub scale: f64,
    pub radius: f64,
    /// `None`: a glow, in the layer's own colour.
    pub tint: Option<[f32; 4]>,
    pub offset: (f64, f64),
    /// A shadow alone (Shadow Only): the layer is not drawn over it.
    pub only: bool,
}

#[cfg(test)]
thread_local! {
    /// All of a layer drawn, however little of it shows, and as sharp as it is
    /// under any blur: to hold the two against one another.
    pub(crate) static ALL_OF_IT: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// As sharp as it is under any blur, but no more of it than shows.
    pub(crate) static SHARP: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// The pixels of the largest picture asked for on this thread.
    pub(crate) static LARGEST: std::cell::Cell<i64> = const { std::cell::Cell::new(0) };
    /// The same once it is made no larger than all lies in that its effects leave.
    pub(crate) static MADE: std::cell::Cell<i64> = const { std::cell::Cell::new(0) };
    /// How large the part of the frame was that the last Effect Layer drawn on this
    /// thread was given.
    pub(crate) static BENEATH: std::cell::Cell<(u32, u32)> = const { std::cell::Cell::new((0, 0)) };
    /// Pixels up to which a layer's picture is of all of it, in place of `WHOLE`:
    /// for a small layer to be cut as a large one is.
    pub(crate) static WHOLE_AT: std::cell::Cell<f64> = const { std::cell::Cell::new(WHOLE) };
}

/// What decides the picture. `bounds` is the layer's box in its own space
/// (layerBounds), `transform` the painter's: the layer's own to the frame's
/// pixels, without its main transform; `clip` the frame in pixels.
pub struct Ask<'a> {
    pub l: &'a Layer,
    pub bounds: Rect,
    pub main: &'a Transform,
    pub transform: &'a Transform,
    /// The same as the frame itself shows it, for a moment of its shutter.
    pub seen: &'a Transform,
    pub frame: Rect,
    pub animated: bool,
    pub scale_animated: bool,
    pub opacity: f64,
    /// Only looked at for whether it moves (shutter.rs), on a frame so many times
    /// smaller than the Main.
    pub tested: Option<u32>,
    /// How far the layer's Stroke effect and pack effects reach past it.
    pub effect_pad: f64,
    /// The Stroke effect's own width and mode, when it is a pass.
    pub stroke: Option<(f64, i32)>,
    /// A colour or stroke pass or a pack effect is in the chain: no halo
    /// worked out alone.
    pub more_than_halos: bool,
    /// How much of the layer round what shows its effects are made from: asked
    /// only where its picture may be of a part of it.
    pub needs: &'a dyn Fn() -> crate::needs::Needs,
    /// How far a text's strokes reach in from letters past what shows.
    pub stroke_reach: f64,
    /// How much the camera's Depth of Field blurs the picture once it is made:
    /// the picture is of the layer sharp, but of as much as that brings in.
    pub focus: f64,
    /// Whether it may then be drawn smaller: nothing it wears works on its
    /// pixels, as a pack's effects do.
    pub softens: bool,
    /// The blur of its own that its effects end in (`effects::last_blur`), nothing being
    /// done to the picture after it but laying it.
    pub ends: Option<crate::softer::Blur>,
    /// Whether a picture of the whole layer is worth making where it is not
    /// too large: one that is kept for the frames after. A part of the frame
    /// drawn alone (Renderer::render_region) makes one that is never kept --
    /// footage, particles -- of the part it shows only.
    pub keep_whole: bool,
    /// Being dragged: how many pixels a picture may have and still be of the
    /// whole layer, however little of it shows, so that moved it is the same
    /// picture. One too large even for that is made well beyond the frame, and
    /// made again only after a good way. None: not dragged.
    pub dragged: Option<f64>,
    /// Being changed by a drag: the room to give round the layer (0) and round
    /// what the frame shows of it (1) for what its effects reach, held while a
    /// slider moves that, so that the picture's size stays and the effects
    /// before the one changed need not run again.
    pub room: Option<&'a dyn Fn(u8, f64) -> f64>,
    /// How it lies at all the moments of the shutter this is one of, for them to share a
    /// picture (over.rs): asked only of a large one, None where there are none.
    pub(crate) over: &'a dyn Fn() -> Option<Arc<Over>>,
}

impl Ask<'_> {
    /// `WHOLE`, of a frame as large as the Main.
    fn whole(&self) -> f64 {
        #[cfg(test)]
        if WHOLE_AT.with(std::cell::Cell::get) != WHOLE {
            return WHOLE_AT.with(std::cell::Cell::get);
        }
        self.tested.map_or(WHOLE, |smaller| WHOLE / f64::from(smaller * smaller))
    }
}

/// Pixels up to which a layer's picture is of all of it.
pub const WHOLE: f64 = 4_194_304.0;
/// How many times the frame's pixels a picture may have that has to be of all
/// of a layer, however little of it shows.
const WHOLE_FRAMES: f64 = 8.0;
/// How many times the pixels an effect needs a layer's whole picture may have
/// and be made for it all the same.
const NEARLY_ALL: f64 = 1.25;

/// Pixels of a picture of all of the layer from which on it is looked for the moments of the
/// shutter that can share it (over.rs).
const SHARED: f64 = 250_000.0;
/// How far beyond the frame the picture of a dragged layer reaches where all
/// of it would be too much, and how far apart the places are that it is cut at.
const DRAG_BEYOND: f64 = 256.0;
const DRAG_STEP: f64 = 512.0;

/// How much larger `t` draws at the most, whichever way that is: the same at
/// every angle a layer is turned to, where a side of its own comes out longer
/// or shorter by turns -- a preview's frame is seldom just as much smaller
/// across as it is down (840 x 473 of 1920 x 1080), and a turning layer was
/// another picture at every moment for that, its effects run anew for each.
fn stretch(t: &Transform) -> f64 {
    let (a, b, c, d) = (t.m11(), t.m12(), t.m21(), t.m22());
    let (first, second) = (a * a + b * b, c * c + d * d);
    ((first + second + (first - second).hypot(2.0 * (a * c + b * d))) / 2.0).sqrt()
}

/// A turned layer's scale without the last digits its angle leaves in it: as
/// it turns it is the same picture, and its effects need not run again.
fn steady(scale: f64) -> f64 {
    let fine = 2f64.powi(24 - scale.log2().ceil() as i32);
    (scale * fine).round() / fine
}

/// How large the picture of a layer laid flat by `t` is drawn; by quarters of an
/// octave (`steps`) where its size is keyed in a Main that moves.
pub(crate) fn scale_flat(t: &Transform, steps: bool) -> f64 {
    let mut scale = 0.0001f64.max(t.m11().hypot(t.m12())).max(t.m21().hypot(t.m22()));
    if t.m12() != 0.0 || t.m21() != 0.0 {
        scale = steady(0.0001f64.max(stretch(t)));
    }
    if steps { 2f64.powf((scale.log2() * 4.0 - 1e-6).ceil() / 4.0) } else { scale }
}

/// Whether what `t`, which is flat, lays is neither turned nor stretched: such a
/// picture's corners are put on whole pixels.
pub(crate) fn upright(t: &Transform) -> bool {
    t.m12() == 0.0 && t.m21() == 0.0 && t.m11() > 0.0 && t.m11() == t.m22()
}

/// How many times the frame's pixels a picture may have that a wide blur of the
/// lens is to go over, its effects done.
const BLURRED_FRAMES: f64 = 2.0;

/// `b` grown so far all round, as much of it as lies `within`.
pub(crate) fn grown(b: Rect, by: f64, within: &Rect) -> Rect {
    if by.is_finite() { b.adjusted(-by, -by, by, by).intersected(within) } else { *within }
}

/// The picture a layer is drawn through, or `None` where none of it shows.
pub fn plan(a: &Ask) -> Option<Plan> {
    let mut plan = plan_smaller(a, 1.0)?;
    // The effects of a layer the camera flies past run over a picture fifty
    // times its own size, 45 million pixels in full HD, and all of that goes
    // under a blur thousands of pixels wide: drawn by halves, while it is so
    // large, as far as nothing is to be seen of it through the lens. (Not
    // smaller than it need be: there are effects that work on the pixels, and
    // look otherwise on others.)
    #[cfg(test)]
    let sharp = SHARP.with(std::cell::Cell::get) || ALL_OF_IT.with(std::cell::Cell::get);
    #[cfg(not(test))]
    let sharp = false;
    if a.focus > 0.0 && !a.softens && !sharp {
        let most = BLURRED_FRAMES * a.frame.w * a.frame.h;
        let (lets, mut by) = (f64::from(crate::lens::grain(a.focus * plan.raster_scale).of), 2.0);
        while by <= lets && plan.logical.w * plan.logical.h * plan.raster_scale * plan.raster_scale > most {
            // (A picture file is not read further apart than every other pixel.)
            if matches!(a.l.kind.as_bytes(), b"image" | b"video") && plan.raster_scale < 1.0 {
                break;
            }
            plan = plan_smaller(a, by)?;
            by *= 2.0;
        }
    }
    // No finer than a blur of its own leaves it.
    if let Some(softer) = crate::softer::than(a, &plan).filter(|_| a.tested.is_none() && !sharp) {
        let by = softer.by * plan.softer;
        if let Some(mut less) = plan_smaller(a, by).filter(|less| (less.raster_scale * softer.by / plan.raster_scale - 1.0).abs() < 1e-9) {
            less.soft = Some(softer.told);
            plan = less;
        }
    }
    // Looked at for whether it moves, and all of it under a blur in the end: no
    // finer than that leaves it.
    if a.tested.is_some() {
        let (radius, mut by) = (crate::effects::ends_blurred(a.l), 2.0);
        while radius * plan.raster_scale >= 4.0 * LOOKED_AT {
            plan = plan_smaller(a, by)?;
            by *= 2.0;
        }
    }
    Some(plan)
}

/// The least half-width of the boxes of a blur in pixels, once halved, of a
/// picture that is looked at for whether it moves.
const LOOKED_AT: f64 = 2.0;

/// The same with the picture drawn so many times `smaller` than it shows.
fn plan_smaller(a: &Ask, smaller: f64) -> Option<Plan> {
    let l = a.l;
    let mut bx = a.bounds;
    if has_main_transform(l) {
        bx = map_rect(a.main, bx);
    }
    let source_stroke_pad = if l.kind == "text" { 0.0 } else { l.stroke_width };
    let pad = ((l.blur + l.glow + l.shadow) * 1.5 + a.effect_pad + source_stroke_pad + 12.0 + crate::effects::shadow_beyond(l)).ceil();
    let pad = a.room.map_or(pad, |room| room(0, pad));
    let padded = bx.w.ceil() + pad * 2.0;
    let padded_height = bx.h.ceil() + pad * 2.0;
    let (cx, cy) = bx.center();
    let mut logical = Rect::new(cx - padded / 2.0, cy - padded_height / 2.0, padded, padded_height);
    let t = a.transform;
    // Beyond the frame, or behind the camera: no picture is made of it.
    let blurred = (a.focus * 1.5).ceil();
    let around = logical.adjusted(-blurred, -blurred, blurred, blurred);
    let shown = shown_in(t, around, a.frame)?;
    // How many of its pixels there are to a unit of the layer, and whether that is by steps.
    let sharp = |t: &Transform, shown: &Shown| {
        let steps = |scale: f64| 2f64.powf((scale.log2() * 4.0 - 1e-6).ceil() / 4.0);
        if t.is_affine() {
            let quantized = a.animated && a.scale_animated;
            return (scale_flat(t, quantized), quantized);
        }
        if !shown.in_front {
            // It passes the camera (a floor flown over): its middle may be behind
            // it, and what shows is as large as it comes near. As sharp as it is
            // there, while that makes a picture of a size worth making.
            let most = a.whole().max(2.0 * a.frame.w * a.frame.h);
            let room = (most / (shown.part.w * shown.part.h).max(1.0)).sqrt();
            return (steps(0.0001f64.max(shown.largest.min(room))), true);
        }
        let (x, y) = bx.center();
        let (mx, my) = t.map(x, y);
        let (ax, ay) = t.map(x + 1.0, y);
        let (bx2, by2) = t.map(x, y + 1.0);
        let sx = (ax - mx).hypot(ay - my);
        let sy = (bx2 - mx).hypot(by2 - my);
        let scale = 0.0001f64.max(sx).max(sy);
        // Its middle beyond the frame, and nearer than anything that shows: no
        // sharper than what shows can be seen.
        (steps(if shown.largest < scale * 0.9 { 0.0001f64.max(shown.largest) } else { scale }), true)
    };
    let (mut raster_scale, stepped) = sharp(t, &shown);
    let quantized = stepped && t.is_affine();
    if !raster_scale.is_finite() {
        return None;
    }
    // (Of a plane seen in perspective, where that is before the camera.)
    let all = logical;
    let clip = move |t: &Transform, shown: Rect| if t.is_affine() { inverted(t).map_or(all, |back| map_rect(&back, a.frame)) } else { shown };
    let mut there = clip(t, shown.part);
    // An effect that needs all of the layer is given all of it, however little of
    // it shows: of one flying past the camera that was a picture of a hundred
    // megapixels, two seconds' work and gone with the next frame. As sharp as it
    // is there while that makes one so many times the frame, no sharper. The same
    // of one that reads far round what shows, and is given that much: wherever on
    // the layer that is, for it to be as sharp from frame to frame.
    let most = a.whole().max(WHOLE_FRAMES * a.frame.w * a.frame.h);
    let no_sharper = |raster_scale: f64, seen: &Rect| {
        let needs = (logical.w * raster_scale * logical.h * raster_scale > most).then(a.needs);
        let held = needs.and_then(|needs| match needs.all {
            Some(beyond) => Some(grown(bx, beyond, &logical)),
            None if needs.steps > 0 => {
                let there = grown(bx, needs.within, &logical);
                let round = 2.0 * needs.margin(raster_scale);
                Some(Rect::new(0.0, 0.0, there.w.min(seen.w + round), there.h.min(seen.h + round)))
            }
            None => None,
        });
        let sharpest = held.map_or(f64::INFINITY, |held| (most / (held.w * held.h).max(1.0)).sqrt());
        if raster_scale > sharpest { 0.0001f64.max(2f64.powf((sharpest.log2() * 4.0 + 1e-6).floor() / 4.0)) } else { raster_scale }
    };
    let alone = no_sharper(raster_scale, &there);
    // One picture for as many moments of the shutter as can share it (over.rs).
    let mut shared = None;
    if logical.area() * raster_scale * raster_scale >= SHARED {
        shared = (a.over)().and_then(|over| {
            let pixels = |scale: f64, part: &Rect| {
                let all = logical.area() * scale * scale;
                if a.keep_whole && all <= a.whole() { all } else { part.intersected(&logical).area() * scale * scale }
            };
            let at = |t: &Transform| {
                let shown = shown_in(t, around, a.frame)?;
                let (scale, steps) = sharp(t, &shown);
                scale.is_finite().then(|| over::Own { scale, steps, part: clip(t, shown.part) })
            };
            let of = over::key(&[logical.x, logical.y, logical.w, logical.h, bx.x, bx.y, bx.w, bx.h, blurred]);
            over.shared(of, &over::Own { scale: raster_scale, steps: stepped, part: there }, most, pixels, at)
        });
    }
    match shared.as_ref().map(|one| (no_sharper(one.scale, &one.part), one.part)) {
        // (Not where it would have to be less sharp than one for this moment alone.)
        Some((scale, part)) if scale >= alone * (1.0 - 1e-9) => (raster_scale, there) = (scale, part),
        _ => (raster_scale, shared) = (alone, None),
    }
    // Under a wide blur of the lens nothing finer shows than the smaller copy
    // it is worked out on holds: drawn as small as that to begin with (by a
    // half, a quarter: the sizes kept pictures come in), and laid as large.
    #[cfg(test)]
    let softens = a.softens && !ALL_OF_IT.with(std::cell::Cell::get) && !SHARP.with(std::cell::Cell::get);
    #[cfg(not(test))]
    let softens = a.softens;
    raster_scale /= smaller;
    let mut softer = smaller;
    if a.focus > 0.0 && softens {
        let side = |v: f64| (v * raster_scale) as i32;
        let smaller = crate::effects::blur_reduction(a.focus * raster_scale, side(logical.w), side(logical.h));
        let mut by = f64::from(1u32 << smaller.max(1).ilog2());
        // (A picture file is not read further apart than every other pixel.)
        while by > 1.0 && matches!(l.kind.as_bytes(), b"image" | b"video") && raster_scale / by < 0.5 {
            by /= 2.0;
        }
        raster_scale /= by;
        softer *= by;
    }
    let mut sample_margin = 2.0 / raster_scale;
    for radius in [l.blur, l.glow, l.shadow, a.focus] {
        if radius > 0.0 {
            sample_margin += 3.0 * 1f64.max((radius * raster_scale / 2.0).ceil()) / raster_scale;
        }
    }
    if l.shadow > 0.0 {
        sample_margin += 7.0 + crate::effects::shadow_beyond(l);
    }
    if let Some((width, mode)) = a.stroke {
        sample_margin += if mode == 2 { width / 2.0 } else { width };
    }
    // A letter just outside what shows still throws its stroke into it.
    sample_margin += a.stroke_reach;
    let pixels = logical.w * raster_scale * logical.h * raster_scale;
    #[cfg(test)]
    let cache_whole = a.keep_whole && pixels <= WHOLE_AT.with(std::cell::Cell::get);
    #[cfg(not(test))]
    let cache_whole = a.keep_whole && pixels <= WHOLE;
    let kept_whole = cache_whole || a.keep_whole && a.dragged.is_some_and(|most| pixels <= most);
    // And an effect makes a pixel that shows from others that do not.
    let mut needs = if kept_whole { Default::default() } else { (a.needs)() };
    if let Some(room) = a.room {
        let keeps = |which: u8, wanted: f64| room(which, wanted * raster_scale) / raster_scale;
        sample_margin = keeps(1, sample_margin);
        if !kept_whole {
            needs = needs.kept(keeps);
        }
    }
    let unclipped = logical;
    // One of a layer that an effect needs all of is of its box and what lies
    // round that; where the clear pixels past those are few it is of them too, as
    // of a small layer: the same picture, whatever shows of it.
    let taken = needs.taken(bx, &logical, raster_scale, most);
    let nearly_all = taken.is_some_and(|taken| logical.area() <= NEARLY_ALL * taken.area());
    let clipped = !kept_whole && !nearly_all;
    // A part begins a whole number of steps from where a picture of all of the
    // layer does: the squares an effect works in, the smaller copies it makes,
    // then lie on the layer as they do in that, whatever shows of it.
    let step = if a.softens { 0.0 } else { needs.step(raster_scale) };
    if clipped {
        // Only the part the frame can show, grown by what the effects reach, and
        // what they read of the layer round that.
        let whole = logical;
        let beyond = sample_margin + if a.dragged.is_some() { DRAG_BEYOND / raster_scale } else { 0.0 };
        let needed = |clip: Rect| needs.read(clip.adjusted(-beyond, -beyond, beyond, beyond), bx, &whole, raster_scale, most);
        let part = |clip: Rect| {
            let part = needed(clip);
            let moving = if a.dragged.is_some() { DRAG_STEP } else { 128.0 };
            let by = if a.animated { step.max(moving) } else { step } / raster_scale;
            if part.is_empty() || !(by > 0.0) {
                return part;
            }
            let (x, y) = if step > 0.0 { (whole.x, whole.y) } else { (0.0, 0.0) };
            let left = x + ((part.x - x) / by).floor() * by;
            let top = y + ((part.y - y) / by).floor() * by;
            // One of a layer that moves ends on a step too: as large as before
            // for as long as it can be.
            let (right, bottom) = if a.animated { (x + ((part.right() - x) / by).ceil() * by, y + ((part.bottom() - y) / by).ceil() * by) } else { (part.right(), part.bottom()) };
            Rect::from_corners(left, top, right, bottom).intersected(&whole)
        };
        logical = part(there);
        // A moment of the shutter: the part the frame itself is drawn through,
        // while that holds all of this one -- one picture for them all.
        if a.animated && (a.seen != t || shared.is_some()) {
            if let Some(then) = shown_in(a.seen, unclipped.adjusted(-blurred, -blurred, blurred, blurred), a.frame) {
                let held = part(clip(a.seen, then.part));
                let needed = needed(there);
                if held.x <= needed.x && held.y <= needed.y && held.right() >= needed.right() && held.bottom() >= needed.bottom() {
                    logical = held;
                }
            }
        }
        #[cfg(test)]
        if ALL_OF_IT.with(std::cell::Cell::get) {
            logical = whole;
        }
    }
    if logical.is_empty() {
        return None;
    }
    if !quantized && t.is_affine() && upright(t) {
        // The picture's corners on whole pixels; in a Main that moves, at
        // the whole pixel the layer is nearest.
        let snapped = if a.animated { Transform::affine(t.m11(), t.m12(), t.m21(), t.m22(), t.dx().round(), t.dy().round()) } else { t.clone() };
        let mut device = map_rect(&snapped, logical).aligned();
        if clipped && step > 0.0 {
            // As many of the picture's pixels from the corner of one of all of
            // the layer as it was cut at: none lost to rounding.
            let (whole, by) = (map_rect(&snapped, unclipped).aligned(), step * t.m11() / raster_scale);
            let (left, top) = (whole.x + ((device.x - whole.x) / by).round() * by, whole.y + ((device.y - whole.y) / by).round() * by);
            device = Rect::from_corners(left, top, device.right(), device.bottom());
        }
        if let Some(back) = inverted(&snapped) {
            logical = map_rect(&back, device);
        }
    }
    // One halo, alone, where the picture would be too large to keep.
    let one_halo_chain = !a.more_than_halos && l.blur == 0.0 && (l.glow != 0.0) != (l.shadow != 0.0);
    let halo_radius = if l.glow != 0.0 { l.glow } else { l.shadow };
    let full = ((logical.w * raster_scale).ceil() as i32, (logical.h * raster_scale).ceil() as i32);
    #[cfg(test)]
    LARGEST.with(|n| n.set(n.get().max(i64::from(full.0) * i64::from(full.1))));
    let screen_halo_scale = raster_scale / f64::from(crate::effects::blur_reduction(halo_radius * raster_scale, full.0, full.1));
    let steady = if one_halo_chain && quantized { steady_halo_scale(halo_radius, &unclipped) } else { 0.0 };
    let keeps_halo = steady > 0.0 && steady < screen_halo_scale;
    let one_halo = one_halo_chain && (!cache_whole || keeps_halo);
    let halo = if one_halo && (a.opacity >= 1.0 || keeps_halo) {
        let (scale, halo_logical) = if keeps_halo { (steady, unclipped) } else { (screen_halo_scale, logical) };
        let shadow = (l.glow == 0.0).then(|| crate::effects::shadow_look(l));
        Some(Halo {
            logical: halo_logical,
            scale,
            radius: halo_radius,
            tint: shadow.map(|s| s.color),
            offset: shadow.map_or((0.0, 0.0), |s| s.offset),
            only: shadow.is_some_and(|s| s.only),
        })
    } else {
        None
    };
    Some(Plan { logical, bounds: bx, raster_scale, softer, one_halo: halo, clipped, whole: unclipped, soft: None, shared })
}

/// What draws into a picture of `logical` at `scale`: the layer's main
/// transform, then the picture's corner to its origin, then the scale.
pub fn into_picture(main: &Transform, logical: &Rect, scale: f64) -> Transform {
    main.then(&Transform::from_translate(-logical.x, -logical.y)).then(&Transform::from_scale(scale, scale))
}

/// QPainter::drawImage(target, picture) through `transform`, smoothly: a
/// picture moved by whole and part pixels alone is put on the nearest whole
/// pixel, as Qt's raster engine puts it; one scaled or turned is read
/// between its pixels; one seen in perspective is read point by point
/// through the inverse of the projection. The box it may have drawn in,
/// when that is known.
pub fn draw_picture(onto: &mut Pixmap, picture: &Pixmap, target: Rect, transform: &Transform) -> Option<[u32; 4]> {
    draw_picture_read(onto, picture, target, transform, tiny_skia::FilterQuality::Bilinear)
}

/// draw_picture, read between pixels as `quality` says (a projection always
/// smooth).
pub fn draw_picture_read(onto: &mut Pixmap, picture: &Pixmap, target: Rect, transform: &Transform, quality: tiny_skia::FilterQuality) -> Option<[u32; 4]> {
    draw_picture_over(onto, picture, target, transform, quality, &|| None, None)
}

/// The same, told where the picture is clear when that is of use, and dressed.
pub(crate) fn draw_picture_over(onto: &mut Pixmap, picture: &Pixmap, target: Rect, transform: &Transform, quality: tiny_skia::FilterQuality, filled: &dyn Fn() -> Option<Arc<Filled>>, dress: Option<&Dress>) -> Option<[u32; 4]> {
    Way::of((picture.width(), picture.height()), target, transform).lay(onto, picture, quality, filled, dress)
}

/// How a picture goes onto a frame.
#[derive(Clone)]
pub(crate) enum Way {
    /// As it is, its top left at a whole pixel.
    Put(i32, i32),
    /// So a part of it, from `from` on and `size` large: one of many that lie side by side
    /// in it.
    Part { x: i32, y: i32, from: (u32, u32), size: (u32, u32) },
    /// Read through a transform from its pixels to the frame's.
    Read(tiny_skia::Transform),
    /// Read point by point through a projection.
    Through(Transform),
}

impl Way {
    /// A picture so large filling `target` of a space `transform` takes to the
    /// frame.
    pub(crate) fn of(size: (u32, u32), target: Rect, transform: &Transform) -> Way {
        let (pw, ph) = (f64::from(size.0), f64::from(size.1));
        if t_is_translation(transform) && target.w == pw && target.h == ph {
            return Way::Put(qround(target.x + transform.dx()), qround(target.y + transform.dy()));
        }
        let place = Transform::affine(target.w / pw, 0.0, 0.0, target.h / ph, target.x, target.y).then(transform);
        if place.is_affine() { Way::Read(crate::affine(&place)) } else { Way::Through(place) }
    }

    /// The picture laid. The box it may have drawn in, when that is known.
    pub(crate) fn lay(&self, onto: &mut Pixmap, picture: &Pixmap, quality: tiny_skia::FilterQuality, filled: &dyn Fn() -> Option<Arc<Filled>>, dress: Option<&Dress>) -> Option<[u32; 4]> {
        let filled = if self.is_put() { None } else { filled() };
        let with = With { filled: filled.as_deref(), dress };
        match self {
            Way::Part { x, y, from, size } => {
                let part = crate::lay::cut_box(&mut picture.clone(), [from.0, from.1, from.0 + size.0, from.1 + size.1])?;
                Way::Put(*x, *y).lay(onto, &part, quality, &|| None, dress)
            }
            Way::Put(x, y) => Some(match dress {
                Some(dress) => crate::lay::put_dressed(onto, picture, *x, *y, dress),
                None => crate::lay::put(onto, picture, *x, *y),
            }),
            Way::Read(transform) => crate::draw_read_over(onto, picture, *transform, 1.0, quality, with),
            Way::Through(place) => Some(draw_projected_over(onto, picture, place, with)),
        }
    }

    /// Whether each of its pixels goes to one of the frame's, as it is.
    pub(crate) fn is_put(&self) -> bool {
        matches!(self, Way::Put(..) | Way::Part { .. })
    }

    /// Whether a picture `size` large is drawn in every pixel of a frame; only
    /// said of one read through an affine transform.
    pub(crate) fn fills(&self, frame: (u32, u32), size: (u32, u32), quality: tiny_skia::FilterQuality) -> bool {
        matches!(self, Way::Read(transform) if crate::lay::Lies::of(frame, size, *transform, 1.0, quality).is_some_and(|lies| lies.fills(frame, size)))
    }

    /// Where a picture `size` large lies on a frame `w` x `h`; None where it
    /// cannot be laid so.
    pub(crate) fn lies(&self, (w, h): (u32, u32), size: (u32, u32), quality: tiny_skia::FilterQuality) -> Option<Lies> {
        let put = |x: i32, y: i32, from: (u32, u32), size: (u32, u32)| {
            let held = |v: i32, most: u32| v.clamp(0, most as i32) as usize;
            let covers = [held(x, w), held(y, h), held(x.saturating_add(size.0 as i32), w), held(y.saturating_add(size.1 as i32), h)];
            let back = [[1.0, 0.0, f64::from(from.0) - f64::from(x)], [0.0, 1.0, f64::from(from.1) - f64::from(y)], [0.0, 0.0, 1.0]];
            Lies { back, read: Reading::Nearest, covers }
        };
        Some(match self {
            Way::Put(x, y) => put(*x, *y, (0, 0), size),
            Way::Part { x, y, from, size } => put(*x, *y, *from, *size),
            Way::Read(transform) => {
                let crate::lay::Lies { inv, bilinear, covers } = crate::lay::Lies::of((w, h), size, *transform, 1.0, quality)?;
                let t = [inv.sx, inv.kx, inv.tx, inv.ky, inv.sy, inv.ty].map(f64::from);
                Lies { back: [[t[0], t[1], t[2]], [t[3], t[4], t[5]], [0.0, 0.0, 1.0]], read: if bilinear { Reading::Held } else { Reading::Nearest }, covers }
            }
            Way::Through(place) => {
                let (_, back, covers) = seen_through((w, h), size, place)?;
                Lies { back, read: Reading::Faded, covers }
            }
        })
    }

    /// The picture made ready to be laid so, any rows of a frame at a time; None
    /// where it cannot be.
    pub(crate) fn ready<'a>(&self, frame: (u32, u32), picture: &'a Pixmap, quality: tiny_skia::FilterQuality) -> Option<Ready<'a>> {
        let covers = || Some(self.lies(frame, (picture.width(), picture.height()), quality)?.covers);
        match self {
            Way::Put(x, y) => Some(Ready::Put { picture, x: *x, y: *y, covers: covers()? }),
            Way::Part { x, y, from, .. } => Some(Ready::Put { picture, x: x - from.0 as i32, y: y - from.1 as i32, covers: covers()? }),
            Way::Read(transform) => crate::lay::Image::of(frame, picture, *transform, 1.0, quality, true).map(Ready::Read),
            Way::Through(place) => Projected::of(frame, picture, place, true).map(Ready::Projected),
        }
    }
}

/// Where a picture lies on a frame (`Way::lies`).
pub(crate) struct Lies {
    /// The frame's pixels to the picture's, rows of a 3 x 3.
    pub(crate) back: [[f64; 3]; 3],
    pub(crate) read: Reading,
    /// The box of the frame it may be drawn in; empty where it is not.
    pub(crate) covers: [usize; 4],
}

/// How a picture is read between its pixels (wavy_gpu::Read).
pub(crate) enum Reading {
    Nearest,
    Held,
    Faded,
}

/// A picture ready to be laid (`Way::ready`).
pub(crate) enum Ready<'a> {
    Put { picture: &'a Pixmap, x: i32, y: i32, covers: [usize; 4] },
    Read(crate::lay::Image<'a>),
    Projected(Projected<'a>),
}

impl Ready<'_> {
    /// The box of the frame it may be drawn in, empty where it is not.
    pub(crate) fn covers(&self) -> [usize; 4] {
        match self {
            Ready::Put { covers, .. } => *covers,
            Ready::Read(image) => image.covers,
            Ready::Projected(picture) => picture.covers,
        }
    }

    /// The rows of the frame from `top` on that `part` holds, each `w` pixels,
    /// drawn on: rows it covers only.
    pub(crate) fn rows(&self, part: &mut [u32], w: usize, top: usize, with: With) {
        match self {
            Ready::Put { picture, x, y, covers: [x0, _, x1, _] } => match with.dress {
                None => crate::lay::put_rows(part, w, picture, *x, *y - top as i32, [*x0, *x1]),
                Some(dress) => {
                    let across = picture.width() as usize * 4;
                    let from = (*x0 as i32 - x) as usize * 4;
                    let mut read = vec![0u32; x1 - x0];
                    for (k, onto) in part.chunks_exact_mut(w).enumerate() {
                        let down = ((top + k) as i32 - y) as usize;
                        let line = &picture.data()[down * across + from..][..(x1 - x0) * 4];
                        for (word, p) in read.iter_mut().zip(line.chunks_exact(4)) {
                            *word = u32::from_ne_bytes([p[0], p[1], p[2], p[3]]);
                        }
                        dress.lay(&mut onto[*x0..*x1], &mut read, *x0, top + k);
                    }
                }
            },
            Ready::Read(image) => image.rows(part, w, top, None, with),
            Ready::Projected(picture) => picture.rows(part, w, top, with),
        }
    }

    /// What `rows` would draw on rows that are clear, added to `sums` of theirs (four
    /// to a pixel) at `fade` of 255ths.
    pub(crate) fn add(&self, sums: &mut [u16], w: usize, top: usize, fade: u32, filled: Option<&Filled>) {
        match self {
            Ready::Put { picture, x, y, covers: [x0, _, x1, _] } => {
                let across = picture.width() as usize * 4;
                let from = (*x0 as i32 - x) as usize * 4;
                for (k, sums) in sums.chunks_exact_mut(w * 4).enumerate() {
                    let down = ((top + k) as i32 - y) as usize;
                    between::add_row(&mut sums[x0 * 4..x1 * 4], &picture.data()[down * across + from..][..(x1 - x0) * 4], fade);
                }
            }
            Ready::Read(image) => image.add(sums, w, top, fade, filled),
            Ready::Projected(picture) => picture.add(sums, w, top, fade, filled),
        }
    }
}

/// How draw_picture_read would lay a picture (at a whole pixel as it is, or
/// through a transform, read as asked), for the card to lay it the same
/// way; and the box of the frame it may cover. None where it would be laid
/// through a projection.
pub(crate) fn picture_way(picture: &Pixmap, target: Rect, transform: &Transform, quality: tiny_skia::FilterQuality, fw: u32, fh: u32) -> Option<(crate::sheets::Way, Option<[u32; 4]>)> {
    let (pw, ph) = (f64::from(picture.width()), f64::from(picture.height()));
    let held = |b: [f64; 4]| -> Option<[u32; 4]> {
        let c = |v: f64, most: u32| v.clamp(0.0, f64::from(most)) as u32;
        let b = [c(b[0].floor(), fw), c(b[1].floor(), fh), c(b[2].ceil(), fw), c(b[3].ceil(), fh)];
        (b[2] > b[0] && b[3] > b[1]).then_some(b)
    };
    if t_is_translation(transform) && target.w == pw && target.h == ph {
        let x = qround(target.x + transform.dx());
        let y = qround(target.y + transform.dy());
        let reach = held([f64::from(x), f64::from(y), f64::from(x) + pw, f64::from(y) + ph]);
        return Some((crate::sheets::Way::Put(x, y), reach));
    }
    let place = Transform::affine(target.w / pw, 0.0, 0.0, target.h / ph, target.x, target.y).then(transform);
    if !place.is_affine() {
        return None;
    }
    let t = crate::affine(&place);
    let mut corners = [
        tiny_skia::Point::from_xy(0.0, 0.0),
        tiny_skia::Point::from_xy(pw as f32, 0.0),
        tiny_skia::Point::from_xy(pw as f32, ph as f32),
        tiny_skia::Point::from_xy(0.0, ph as f32),
    ];
    t.map_points(&mut corners);
    let (mut lx, mut ly, mut hx, mut hy) = (f64::MAX, f64::MAX, f64::MIN, f64::MIN);
    for c in &corners {
        lx = lx.min(f64::from(c.x));
        ly = ly.min(f64::from(c.y));
        hx = hx.max(f64::from(c.x));
        hy = hy.max(f64::from(c.y));
    }
    let reach = if lx.is_finite() && ly.is_finite() && hx.is_finite() && hy.is_finite() { held([lx - 1.0, ly - 1.0, hx + 1.0, hy + 1.0]) } else { None };
    Some((crate::sheets::Way::Read(t, quality), reach))
}

fn t_is_translation(t: &Transform) -> bool {
    t.kind() <= TX_TRANSLATE
}

/// A picture through a projection: each pixel of the frame it can reach
/// read back through the inverse homography, between the picture's pixels,
/// clear outside it. The box it may have drawn in.
pub fn draw_projected(onto: &mut Pixmap, picture: &Pixmap, place: &Transform) -> [u32; 4] {
    draw_projected_with(onto, picture, place, With::default(), true)
}

/// The same, passing over what the picture is known to be clear in, and
/// dressed.
pub(crate) fn draw_projected_over(onto: &mut Pixmap, picture: &Pixmap, place: &Transform, with: With) -> [u32; 4] {
    draw_projected_with(onto, picture, place, with, true)
}

/// A picture made ready to be read through a projection, any rows of the frame
/// at a time.
pub(crate) struct Projected<'a> {
    words: Words<'a>,
    sw: i64,
    sh: i64,
    /// The homography and its inverse, as column-vector 3x3s.
    h: [[f64; 3]; 3],
    pub(crate) inv: [[f64; 3]; 3],
    /// With every corner in front, the picture -- and the half pixel round it
    /// that its edge fades over -- lands inside the quad its corners (grown
    /// by a pixel) make, so each row need only be read across that quad; and
    /// every point of it is in front.
    quad: Option<[(f64, f64); 4]>,
    wide: bool,
    /// The box of the frame it may be drawn in; empty where it is not.
    pub(crate) covers: [usize; 4],
}

type Three = [[f64; 3]; 3];

/// Where a picture's point lands through a projection; None behind the eye.
fn landed(h: &Three, cx: f64, cy: f64) -> Option<(f64, f64)> {
    let w = h[2][0] * cx + h[2][1] * cy + h[2][2];
    (w > 1e-9).then(|| ((h[0][0] * cx + h[0][1] * cy + h[0][2]) / w, (h[1][0] * cx + h[1][1] * cy + h[1][2]) / w))
}

/// A picture `size` large seen through a projection on a frame `fw` x `fh`: the
/// homography, its inverse, and the box of the frame it may be drawn in, empty
/// where it is not. None for one that cannot be undone.
fn seen_through((fw, fh): (u32, u32), size: (u32, u32), place: &Transform) -> Option<(Three, Three, [usize; 4])> {
    let (pw, ph) = (f64::from(size.0), f64::from(size.1));
    let h = [[place.m11(), place.m21(), place.dx()], [place.m12(), place.m22(), place.dy()], [place.m13(), place.m23(), place.m33()]];
    let inv = invert3(&h)?;
    // Where the picture lands, as far as its corners are in front.
    let mut xmin = f64::MAX;
    let mut ymin = f64::MAX;
    let mut xmax = f64::MIN;
    let mut ymax = f64::MIN;
    for (cx, cy) in [(0.0, 0.0), (pw, 0.0), (pw, ph), (0.0, ph)] {
        let Some((x, y)) = landed(&h, cx, cy) else {
            // A corner behind the eye: the whole frame may be reached.
            (xmin, ymin, xmax, ymax) = (0.0, 0.0, f64::from(fw), f64::from(fh));
            break;
        };
        xmin = xmin.min(x);
        ymin = ymin.min(y);
        xmax = xmax.max(x);
        ymax = ymax.max(y);
    }
    let x0 = (xmin.floor().max(0.0) as i64).min(i64::from(fw));
    let y0 = (ymin.floor().max(0.0) as i64).min(i64::from(fh));
    let x1 = (xmax.ceil() as i64).min(i64::from(fw));
    let y1 = (ymax.ceil() as i64).min(i64::from(fh));
    let covers = if x0 >= x1 || y0 >= y1 { [0; 4] } else { [x0 as usize, y0 as usize, x1 as usize, y1 as usize] };
    Some((h, inv, covers))
}

impl<'a> Projected<'a> {
    /// For a frame so large; None for a projection that cannot be undone.
    pub(crate) fn of(frame: (u32, u32), picture: &'a Pixmap, place: &Transform, wide: bool) -> Option<Projected<'a>> {
        let (pw, ph) = (f64::from(picture.width()), f64::from(picture.height()));
        let (h, inv, covers) = seen_through(frame, (picture.width(), picture.height()), place)?;
        let put = |cx: f64, cy: f64| landed(&h, cx, cy);
        let (sw, sh) = (i64::from(picture.width()), i64::from(picture.height()));
        // Whole pixels as words, as lay::draw_image reads them.
        // SAFETY: plain bytes seen as words, when they lie on words' boundaries.
        let (head, src, tail) = unsafe { picture.data().align_to::<u32>() };
        if !head.is_empty() || !tail.is_empty() {
            return None;
        }
        let quad = match [put(-1.0, -1.0), put(pw + 1.0, -1.0), put(pw + 1.0, ph + 1.0), put(-1.0, ph + 1.0)] {
            [Some(a), Some(b), Some(c), Some(d)] => Some([a, b, c, d]),
            _ => None,
        };
        let words = Words { src, sw: sw as usize, last: (sw as i32 - 1, sh as i32 - 1) };
        let wide = wide && words.many();
        Some(Projected { words, sw, sh, h, inv, quad, wide, covers })
    }

    /// The columns of the row whose middle is `fy` it may be drawn in.
    fn span(&self, fy: f64) -> (usize, usize) {
        let [x0, _, x1, _] = self.covers;
        let Some(q) = &self.quad else { return (x0, x1) };
        let (mut lo, mut hi) = (f64::MAX, f64::MIN);
        for e in 0..4 {
            let ((ax, ay), (bx, by)) = (q[e], q[(e + 1) % 4]);
            if (fy - ay) * (fy - by) > 0.0 {
                continue;
            }
            if ay == by {
                lo = lo.min(ax.min(bx));
                hi = hi.max(ax.max(bx));
            } else {
                let x = ax + (fy - ay) * (bx - ax) / (by - ay);
                lo = lo.min(x);
                hi = hi.max(x);
            }
        }
        if lo > hi {
            return (x0, x0);
        }
        let from = ((lo - 1.5).floor().max(x0 as f64) as usize).max(x0);
        let to = ((hi + 1.5).ceil().max(0.0) as usize).min(x1);
        (from, to.max(from))
    }

    /// The pixel read at `x` of a row; None outside the picture, or behind the eye.
    #[inline(always)]
    fn read(&self, by: &Through, x: usize) -> Option<u32> {
        let &Projected { sw, sh, words: Words { src, .. }, .. } = self;
        // A picture's pixel, clear outside it.
        let texel = |x: i64, y: i64| -> u32 {
            if x < 0 || y < 0 || x >= sw || y >= sh {
                return 0;
            }
            src[(y * sw + x) as usize]
        };
        let fx = x as f64 + 0.5;
        let w3 = by.w.0 * fx + by.w.1;
        if w3.abs() < 1e-12 {
            return None;
        }
        let back = 1.0 / w3;
        let u = (by.u.0 * fx + by.u.1) * back - 0.5;
        let v = (by.v.0 * fx + by.v.1) * back - 0.5;
        if u < -1.0 || v < -1.0 || u > sw as f64 || v > sh as f64 {
            return None;
        }
        // The point must also be in front: the forward w at it positive.
        if by.front.is_some_and(|(h0, h1, h2)| !(h0 * (u + 0.5) + h1 * (v + 0.5) + h2 > 0.0)) {
            return None;
        }
        let (fu, fv) = (u.floor(), v.floor());
        let (iu, iv) = (fu as i64, fv as i64);
        let dx = ((u - fu) * 256.0) as u32;
        let dy = ((v - fv) * 256.0) as u32;
        let (a, b, c, d) = if iu >= 0 && iv >= 0 && iu + 1 < sw && iv + 1 < sh {
            // Inside: the four read straight.
            let at = (iv * sw + iu) as usize;
            let below = at + sw as usize;
            (src[at], src[at + 1], src[below], src[below + 1])
        } else {
            (texel(iu, iv), texel(iu + 1, iv), texel(iu, iv + 1), texel(iu + 1, iv + 1))
        };
        let top = crate::lay::interpolate_256(a, 256 - dx, b, dx);
        let bottom = crate::lay::interpolate_256(c, 256 - dx, d, dx);
        Some(crate::lay::interpolate_256(top, 256 - dy, bottom, dy))
    }

    /// Every stretch of the frame's rows `top` to `bottom` it may show something
    /// in: the row, where that reads the picture, from which column to which.
    fn stretches(&self, (top, bottom): (usize, usize), filled: Option<&Filled>, mut each: impl FnMut(usize, &Through, usize, usize)) {
        let &Projected { h, inv, covers: [x0, _, x1, _], .. } = self;
        let all_front = self.quad.is_some();
        // The stretches of the band the row is in that may hold anything.
        let (mut band, mut runs) = (usize::MAX, vec![(x0, x1)]);
        for y in top..bottom {
            if let Some(filled) = filled.filter(|_| (y - top) / BAND != band) {
                band = (y - top) / BAND;
                let high = top + band * BAND;
                runs = filled.tiles((x0, x1), (high, (high + BAND).min(bottom) - 1), |x, y| {
                    let (x, y) = (x as f64 + 0.5, y as f64 + 0.5);
                    let at = |row: &[f64; 3]| row[0] * x + row[1] * y + row[2];
                    let w = at(&inv[2]);
                    (at(&inv[0]) / w, at(&inv[1]) / w, w)
                });
            }
            if runs.is_empty() {
                continue;
            }
            let fy = y as f64 + 0.5;
            let row = |k: usize| (inv[k][0], inv[k][1] * fy + inv[k][2]);
            let by = Through { u: row(0), v: row(1), w: row(2), front: (!all_front).then_some((h[2][0], h[2][1], h[2][2])) };
            let (from, to) = self.span(fy);
            match filled {
                Some(filled) => {
                    // Between two points on the same side of the eye the row
                    // goes along a line of the picture.
                    let between = |a: usize, b: usize| {
                        let (a, b) = (a as f64 + 0.5, b as f64 + 0.5);
                        let (wa, wb) = (by.w.0 * a + by.w.1, by.w.0 * b + by.w.1);
                        let place = |x: f64, w: f64| ((by.u.0 * x + by.u.1) / w, (by.v.0 * x + by.v.1) / w);
                        (wa * wb > 0.0 && wa.abs() > 1e-9 && wb.abs() > 1e-9).then(|| [place(a, wa), place(b, wb)])
                    };
                    for &(a, b) in &runs {
                        filled.stretches(a.max(from), b.min(to), between, |a, b| each(y, &by, a, b));
                    }
                }
                None if from < to => each(y, &by, from, to),
                None => {}
            }
        }
    }

    /// The pixels `from..to` of a row: several at a time given to `end`, the others
    /// one by one to `plain`, which is told which.
    fn many<E: End>(&self, by: &Through, mut from: usize, to: usize, clear: bool, end: &mut E, mut plain: impl FnMut(&mut E, usize, usize)) {
        while from < to {
            // SAFETY: the processor can (`Words::many`), and the row is as wide as the
            // frame, which `covers` was held to.
            let (at, few) = if self.wide { unsafe { self.words.through(by, from, to, clear, end) } } else { (from, to - from) };
            plain(end, at, (at + few).min(to));
            from = at + few;
        }
    }

    /// The rows of the frame from `top` on that `part` holds, each `w` pixels,
    /// drawn on: rows it covers only (`covers`).
    pub(crate) fn rows(&self, part: &mut [u32], w: usize, top: usize, with: With) {
        // Read apart, a stretch at a time, where it is dressed.
        let mut apart = vec![0u32; if with.dress.is_some() { w } else { 0 }];
        self.stretches((top, top + part.len() / w), with.filled, |y, by, from, to| {
            let laid = &mut part[(y - top) * w..][..w];
            let read = |row: &mut [u32], from: usize, to: usize| {
                self.many(by, from, to, true, &mut Laid::<false> { row, opacity: 255 }, |laid, from, to| {
                    for x in from..to {
                        if let Some(s) = self.read(by, x).filter(|&s| s != 0) {
                            let under = &mut laid.row[x];
                            *under = s.wrapping_add(crate::lay::byte_mul(*under, 255 - (s >> 24)));
                        }
                    }
                })
            };
            match with.dress {
                Some(dress) => {
                    read(&mut apart, from, to);
                    dress.lay(&mut laid[from..to], &mut apart[from..to], from, y);
                }
                None => read(laid, from, to),
            }
        });
    }

    /// What the rows of the frame from `top` on would show of it by itself, added
    /// to `sums` of theirs at `fade` of 255ths (lay.rs's `Image::add`).
    pub(crate) fn add(&self, sums: &mut [u16], w: usize, top: usize, fade: u32, filled: Option<&Filled>) {
        let row = w * 4;
        self.stretches((top, top + sums.len() / row), filled, |y, by, from, to| {
            let sums = &mut sums[(y - top) * row..][..row];
            self.many(by, from, to, filled.is_some(), &mut Added { sums, fade }, |added, from, to| {
                for x in from..to {
                    if let Some(s) = self.read(by, x) {
                        between::add_row(&mut added.sums[x * 4..x * 4 + 4], &s.to_ne_bytes(), fade);
                    }
                }
            });
        });
    }
}

/// draw_projected, four pixels at a time where `wide` lets it and the
/// processor can.
fn draw_projected_with(onto: &mut Pixmap, picture: &Pixmap, place: &Transform, with: With, wide: bool) -> [u32; 4] {
    let Some(ready) = Projected::of((onto.width(), onto.height()), picture, place, wide) else { return [0; 4] };
    let [x0, y0, x1, y1] = ready.covers;
    if x0 >= x1 || y0 >= y1 {
        return [0; 4];
    }
    let touched = [x0 as u32, y0 as u32, x1 as u32, y1 as u32];
    let w = onto.width() as usize;
    // SAFETY: as above.
    let (head, out, tail) = unsafe { onto.data_mut().align_to_mut::<u32>() };
    if !head.is_empty() || !tail.is_empty() {
        return touched;
    }
    // Read through a projection: dear per pixel, so shared from a quarter of them.
    crate::share::rows(&mut out[y0 * w..y1 * w], w, (x1 - x0) * 4, |first, part| ready.rows(part, w, y0 + first, with));
    touched
}

pub(crate) fn invert3(m: &[[f64; 3]; 3]) -> Option<[[f64; 3]; 3]> {
    let det = m[0][0] * (m[1][1] * m[2][2] - m[1][2] * m[2][1]) - m[0][1] * (m[1][0] * m[2][2] - m[1][2] * m[2][0])
        + m[0][2] * (m[1][0] * m[2][1] - m[1][1] * m[2][0]);
    if det.abs() < 1e-300 {
        return None;
    }
    let d = 1.0 / det;
    Some([
        [
            (m[1][1] * m[2][2] - m[1][2] * m[2][1]) * d,
            (m[0][2] * m[2][1] - m[0][1] * m[2][2]) * d,
            (m[0][1] * m[1][2] - m[0][2] * m[1][1]) * d,
        ],
        [
            (m[1][2] * m[2][0] - m[1][0] * m[2][2]) * d,
            (m[0][0] * m[2][2] - m[0][2] * m[2][0]) * d,
            (m[0][2] * m[1][0] - m[0][0] * m[1][2]) * d,
        ],
        [
            (m[1][0] * m[2][1] - m[1][1] * m[2][0]) * d,
            (m[0][1] * m[2][0] - m[0][0] * m[2][1]) * d,
            (m[0][0] * m[1][1] - m[0][1] * m[1][0]) * d,
        ],
    ])
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A picture of noise, premultiplied, with clear stretches where `holes`.
    fn noise(w: u32, h: u32, seed: u32, holes: bool) -> Pixmap {
        let mut p = Pixmap::new(w, h).expect("a picture");
        let mut s = seed;
        for (k, px) in p.data_mut().chunks_exact_mut(4).enumerate() {
            s = s.wrapping_mul(1664525).wrapping_add(1013904223);
            let a = if holes && (k / w as usize) % 7 < 3 { 0 } else { (s >> 24) as u8 };
            px[3] = a;
            for c in 0..3 {
                s = s.wrapping_mul(1664525).wrapping_add(1013904223);
                px[c] = ((u32::from((s >> 24) as u8) * u32::from(a)) / 255) as u8;
            }
        }
        p
    }

    /// Four pixels at a time, the very pixels of one at a time: pictures seen
    /// in perspective, near and far, one with a corner behind the eye, and
    /// one reaching past the frame's edge.
    #[test]
    fn projected_four_at_a_time_as_one_at_a_time() {
        for holes in [false, true] {
            let picture = noise(61, 47, 5, holes);
            for t in [
                Transform::projective(1.3, 0.2, 0.0012, -0.15, 1.1, 0.0009, 40.5, 30.25, 1.0),
                Transform::projective(2.1, -0.4, -0.0021, 0.6, 1.7, 0.0015, 120.0, 20.0, 1.0),
                Transform::projective(0.8, 0.0, 0.004, 0.0, 0.8, -0.003, 10.0, 15.0, 1.0),
                Transform::projective(3.5, 0.3, 0.012, -0.2, 3.1, 0.018, -30.0, -12.0, 1.0),
                // Its right part behind the eye (w below nought past x = 33).
                Transform::projective(0.8, 0.0, -0.03, 0.0, 0.8, 0.0, 60.0, 50.0, 1.0),
            ] {
                let base = noise(257, 199, 17, false);
                let (mut one, mut four) = (base.clone(), base.clone());
                let a = draw_projected_with(&mut one, &picture, &t, With::default(), false);
                let b = draw_projected_with(&mut four, &picture, &t, With::default(), true);
                assert_eq!(a, b);
                let most = one.data().iter().zip(four.data()).map(|(x, y)| x.abs_diff(*y)).max().unwrap_or(0);
                assert!(one.data() == four.data(), "{t:?} holes {holes}: {most} apart at most");
                assert!(one.data() != base.data(), "{t:?}: something drawn");
            }
        }
    }

    #[test]
    fn rects_meet_and_join_as_qt_has_them() {
        let a = Rect::new(0.0, 0.0, 10.0, 10.0);
        let b = Rect::new(5.0, -5.0, 10.0, 10.0);
        assert_eq!(a.intersected(&b), Rect::new(5.0, 0.0, 5.0, 5.0));
        assert_eq!(a.united(&b), Rect::new(0.0, -5.0, 15.0, 15.0));
        assert_eq!(Rect::new(0.2, 0.7, 1.0, 1.0).aligned(), Rect::new(0.0, 0.0, 2.0, 2.0));
        assert!(a.intersected(&Rect::new(20.0, 0.0, 1.0, 1.0)).is_null());
    }

    /// A plane of the layer's x and y seen from `zoom` before it, its middle
    /// `deep` away and turned `turn` degrees about x, over the frame's middle.
    fn seen(deep: f64, turn: f64, down: f64) -> Transform {
        let (zoom, cx, cy) = (1000.0, 500.0, 300.0);
        let (s, c) = turn.to_radians().sin_cos();
        Transform::projective(zoom, 0.0, 0.0, cy * -s, zoom * c + cy * s, s, zoom * 0.0 + cx * deep, zoom * down + cy * deep, deep)
    }

    #[test]
    fn what_shows_is_in_front_of_the_camera() {
        let frame = Rect::new(0.0, 0.0, 1000.0, 600.0);
        let card = Rect::new(-50.0, -30.0, 100.0, 60.0);
        // Before the camera, all of it.
        let ahead = shown_in(&seen(1000.0, 0.0, 0.0), card, frame).expect("shows");
        assert!(ahead.in_front && ahead.part == card && (ahead.largest - 1.0).abs() < 1e-9);
        assert!((shown_in(&seen(250.0, 0.0, 0.0), card, frame).expect("shows").largest - 4.0).abs() < 1e-9);
        // Behind it, nothing, though its corners map into the frame.
        assert!(shown_in(&seen(-1000.0, 0.0, 0.0), card, frame).is_none());
        // Beside the frame, nothing; partly in it, the part.
        assert!(shown_in(&seen(1000.0, 0.0, 400.0), card, frame).is_none());
        let part = shown_in(&seen(1000.0, 0.0, 300.0), card, frame).expect("a part shows").part;
        assert!(part.y == -30.0 && (part.bottom() - 2.0).abs() < 1e-9, "{part:?}");
    }

    #[test]
    fn a_plane_that_passes_the_camera_shows_what_is_before_it() {
        let frame = Rect::new(0.0, 0.0, 1000.0, 600.0);
        // A long floor 200 below the eye, its middle beside the camera.
        let t = Transform::projective(1000.0, 0.0, 0.0, 500.0, 300.0, 1.0, 0.0, 1000.0 * 200.0, 0.0);
        let floor = Rect::new(-3000.0, -3000.0, 6000.0, 6000.0);
        let shown = shown_in(&t, floor, frame).expect("shows");
        assert!(!shown.in_front);
        // The nearest of it that shows is at the frame's foot: 200 below, 302
        // pixels down of 1000 away.
        assert!((shown.part.y - 200.0 * 1000.0 / 302.0).abs() < 1e-6 && shown.part.bottom() == 3000.0, "{:?}", shown.part);
        let y = |p: f64| t.map(0.0, p).1;
        assert!((y(shown.part.y) - 602.0).abs() < 1e-6);
    }

    #[test]
    fn qround_rounds_halves_away_from_nought() {
        assert_eq!(qround(0.5), 1);
        assert_eq!(qround(-0.5), -1);
        assert_eq!(qround(1.25), 1);
        assert_eq!(qround(-1.75), -2);
    }

    #[test]
    fn an_inverse_undoes() {
        let mut t = Transform::identity();
        t.translate(10.0, 4.0);
        t.rotate(30.0);
        t.scale(2.0, 3.0);
        let back = inverted(&t).unwrap();
        let (x, y) = t.map(3.0, -7.0);
        let (u, v) = back.map(x, y);
        assert!((u - 3.0).abs() < 1e-9 && (v + 7.0).abs() < 1e-9);
    }
}
