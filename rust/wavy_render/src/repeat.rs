//! The copies of a Repeater that stand in rows, and those that run late (Time
//! Offset, Row Time Offset). Each of these shows the layer as it was so many frames
//! before, as a duplicate of it does that is moved so much later on the timeline:
//! its keys, its effects, its letters, its footage. What it hangs from, the camera
//! and the lights are those of now.
//!
//! What is to be known of all of them is worked out once a frame (`Field`): which
//! moments they show, which of them are seen, how far each goes while the shutter
//! is open.

use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::sync::Arc;

use tiny_skia::Pixmap;
use wavy_core::essential;
use wavy_core::project::frame::{runs_late, shown_layer, Frames};
use wavy_core::project::matrix::Matrix4;
use wavy_core::project::transform::Transform;
use wavy_core::project::{slot, Layer, Scene, Wtf8};
use wavy_gpu::Still;

use crate::raster::Rect;
use crate::{blend, field, footage_at, footage_source, host, instances, keys, lights, main_transform, names, once, particles, places, posterized, raster, shutter, sound, surface, travel, Footage, Job, Renderer};

/// Whether the copies of the layer's Repeater are told one by one: they stand in
/// rows, or run late.
pub(crate) fn makes_a_field(l: &Layer) -> bool {
    l.repeater_enabled && l.repeater_only.is_none() && (l.repeater_rows > 1 || l.repeater_runs_late())
}

type Point = (f64, f64);
/// Where points of a layer are put in the frame.
pub(crate) type Puts<'a> = &'a dyn Fn(Point) -> Point;

/// A point or a way as the frame has it: across and down, both still to be divided
/// by how deep it lies, and that.
pub(crate) type Seen = [f64; 3];

fn sum(terms: [(f64, &Seen); 3]) -> Seen {
    [0, 1, 2].map(|k| terms.iter().map(|(by, way)| by * way[k]).sum())
}

/// A layer's own plane in the frame: a step along its x, one along its y, and where
/// its origin lies.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Plane {
    pub(crate) x: Seen,
    pub(crate) y: Seen,
    pub(crate) at: Seen,
}

impl Plane {
    pub(crate) fn of(t: &Transform) -> Plane {
        Plane { x: [t.m11(), t.m12(), t.m13()], y: [t.m21(), t.m22(), t.m23()], at: [t.dx(), t.dy(), t.m33()] }
    }

    pub(crate) fn seen(&self, (x, y): Point) -> Seen {
        sum([(x, &self.x), (y, &self.y), (1.0, &self.at)])
    }

    pub(crate) fn put(&self, p: Point) -> Point {
        let [x, y, deep] = self.seen(p);
        (x / deep, y / deep)
    }

    /// The same, where that is before the camera.
    pub(crate) fn put_before(&self, p: Point) -> Option<Point> {
        (self.seen(p)[2] > NEAREST).then(|| self.put(p))
    }

    /// How far across and down the frame a step along the layer's x goes there, and one
    /// along its y. None behind the camera.
    pub(crate) fn steps(&self, p: Point) -> Option<[[f64; 2]; 2]> {
        let [x, y, deep] = self.seen(p);
        let (x, y) = (x / deep, y / deep);
        let step = |way: &Seen| [(way[0] - x * way[2]) / deep, (way[1] - y * way[2]) / deep];
        (deep > NEAREST).then(|| [step(&self.x), step(&self.y)])
    }

    /// How many pixels of the frame one of the layer's is there, where that is the
    /// most: across its x or its y. None behind the camera.
    pub(crate) fn large(&self, p: Point) -> Option<f64> {
        let [x, y] = self.steps(p)?.map(|[x, y]| x.hypot(y));
        Some(x.max(y))
    }

    /// How many pixels of the frame one of the layer's is there the way that is fewest.
    pub(crate) fn small(&self, p: Point) -> Option<f64> {
        let [[a, b], [c, d]] = self.steps(p)?;
        // (The two ways a square of the layer's is longest and shortest, squared: their sum
        // and what they come to together.)
        let (sum, area) = (a * a + b * b + c * c + d * d, (a * d - b * c).abs());
        Some(((sum + 2.0 * area).sqrt() - (sum - 2.0 * area).max(0.0).sqrt()) / 2.0)
    }

    /// The same of the space `main`, which is flat, takes to the layer's.
    pub(crate) fn within(&self, main: &Transform) -> Plane {
        let way = |x: f64, y: f64| [0, 1, 2].map(|k| x * self.x[k] + y * self.y[k]);
        Plane { x: way(main.m11(), main.m12()), y: way(main.m21(), main.m22()), at: self.seen((main.dx(), main.dy())) }
    }

    /// Where a picture goes that lies on it: its corner at `corner`, a pixel of it so
    /// large. All of it moved so far across and down the frame.
    pub(crate) fn of_picture(&self, corner: Point, (across, down): (f64, f64), (x, y): (f64, f64)) -> Transform {
        let moved = |way: Seen, by: f64| [(way[0] + x * way[2]) * by, (way[1] + y * way[2]) * by, way[2] * by];
        Plane { x: moved(self.x, across), y: moved(self.y, down), at: moved(self.seen(corner), 1.0) }.transform()
    }

    /// The same in the Main's space, `view` taking that to the frame's pixels.
    pub(crate) fn in_the_main(&self, (vx, vy, dx, dy): (f64, f64, f64, f64)) -> Transform {
        let back = |way: &Seen| [(way[0] - way[2] * dx) / vx, (way[1] - way[2] * dy) / vy, way[2]];
        Plane { x: back(&self.x), y: back(&self.y), at: back(&self.at) }.transform()
    }

    pub(crate) fn transform(&self) -> Transform {
        Transform::projective(self.x[0], self.x[1], self.x[2], self.y[0], self.y[1], self.y[2], self.at[0], self.at[1], self.at[2])
    }
}

/// How deep a point lies that is in front of the camera.
const NEAREST: f64 = 1e-6;

/// Where a copy stands: so far along the three ways the Repeater steps, turned and
/// scaled in its own place by so much (its x, its y).
#[derive(Clone, Copy)]
pub(crate) struct Stands {
    pub(crate) along: [f64; 3],
    pub(crate) turned: Option<[f64; 4]>,
}

impl Stands {
    pub(crate) fn of(l: &Layer, copy: u32) -> Stands {
        let ((x, y), z, angle, scale) = crate::repeater_copy(l, copy as usize);
        let turned = (angle != 0.0 || scale != 1.0).then(|| {
            let mut t = Transform::identity();
            t.rotate(angle);
            t.scale(scale, scale);
            [t.m11(), t.m12(), t.m21(), t.m22()]
        });
        Stands { along: [x, y, z], turned }
    }

    /// The plane of the copy, the layer's being `plane` and a step each of those ways
    /// `steps`.
    pub(crate) fn on(&self, plane: &Plane, steps: &[Seen; 3]) -> Plane {
        let [x, y, z] = self.along;
        let far = sum([(x, &steps[0]), (y, &steps[1]), (z, &steps[2])]);
        let at = [0, 1, 2].map(|k| plane.at[k] + far[k]);
        match self.turned {
            None => Plane { at, ..*plane },
            Some([a, b, c, d]) => {
                let way = |x: f64, y: f64| [0, 1, 2].map(|k| x * plane.x[k] + y * plane.y[k]);
                Plane { x: way(a, b), y: way(c, d), at }
            }
        }
    }
}

/// A layer at a moment, as late as some of its copies are.
pub(crate) struct Then {
    /// Its own frame.
    pub(crate) t: f64,
    /// The Main's frame that what it hangs from and the camera are at.
    pub(crate) frame: f64,
    /// So many frames late (a Time Loop's copies are brought forward within the
    /// shutter as well).
    pub(crate) late: f64,
    pub(crate) plane: Plane,
    /// A step along each of the ways its copies stand.
    pub(crate) steps: [Seen; 3],
}

/// The layer a Repeater repeats, to be asked where it is.
pub(crate) struct Repeated<'a> {
    pub(crate) s: &'a Scene,
    pub(crate) frames: &'a Frames<'a>,
    pub(crate) i: usize,
    pub(crate) l: &'a Layer,
    pub(crate) packs: &'a crate::packs::Packs,
    /// The Main's space to the frame's pixels.
    pub(crate) view: (f64, f64, f64, f64),
    /// The ways the copies of one that runs late stand (Layer::steps_at_rest).
    pub(crate) rests: Option<[[f64; 3]; 3]>,
}

impl<'a> Repeated<'a> {
    pub(crate) fn of(s: &'a Scene, frames: &'a Frames<'a>, i: usize, packs: &'a crate::packs::Packs, view: (f64, f64, f64, f64)) -> Repeated<'a> {
        let l = &s.layers[i];
        Repeated { s, frames, i, l, packs, view, rests: l.repeater_runs_late().then(|| l.steps_at_rest()) }
    }

    /// Its own frame at the Main's `at`, so late.
    pub(crate) fn own_time(&self, at: f64, late: f64) -> f64 {
        let l = self.l;
        posterized(self.packs, l, self.s, self.frames, self.i, (at - l.start - late).clamp(0.0, (l.duration - 1e-6).max(0.0)))
    }

    /// It at the Main's `at`, `late` at the frame itself.
    pub(crate) fn then(&self, at: f64, late: f64) -> Then {
        let l = self.l;
        let late = l.brought_forward(late, at - l.start);
        let t = self.own_time(at, late);
        let frame = l.start + late + t;
        let (plane, steps) = self.stands(frame, late);
        Then { t, frame, late, plane, steps }
    }

    /// Its plane at the Main's `frame`, so late, and a step along each of the ways its
    /// copies stand.
    pub(crate) fn stands(&self, frame: f64, late: f64) -> (Plane, [Seen; 3]) {
        let l = self.l;
        let (vx, vy, dx, dy) = self.view;
        let shown = |v: Seen| [v[0] * vx + v[2] * dx, v[1] * vy + v[2] * dy, v[2]];
        if l.three_d {
            let eye = self.frames.camera_view(frame);
            let [x, y, z, at] = self.frames.axes_seen(&eye, &self.frames.world_matrix_late(self.i, frame, late)).map(shown);
            let steps = self.rests.map_or([x, y, z], |rests| {
                let [x, y, z, _] = self.frames.axes_seen(&eye, &self.frames.parent_matrix(self.i, frame)).map(shown);
                rests.map(|[a, b, c]| sum([(a, &x), (b, &y), (c, &z)]))
            });
            (Plane { x, y, at }, steps)
        } else {
            let own = Plane::of(&self.frames.world_transform_late(self.i, frame, late));
            let steps = self.rests.map_or([own.x, own.y, [0.0; 3]], |rests| {
                let from = Plane::of(&self.frames.parent_transform(self.i, frame));
                rests.map(|[a, b, _]| [0, 1, 2].map(|k| a * from.x[k] + b * from.y[k]))
            });
            (Plane { x: shown(own.x), y: shown(own.y), at: shown(own.at) }, steps.map(shown))
        }
    }
}

/// What is to be known of a Repeater's copies at a frame.
pub(crate) struct Field {
    /// The layer, the frame and the size it was worked out for.
    of: (u64, u64, [u64; 4], (u32, u32)),
    /// Those that are there and may be seen, the one drawn first first.
    pub(crate) copies: Vec<One>,
    /// The moments they show.
    pub(crate) lates: Vec<Late>,
    /// How far round the layer's box what is drawn of it may reach (`drawn_round`).
    pub(crate) round: Option<f64>,
}

/// One of the copies.
#[derive(Clone, Copy)]
pub(crate) struct One {
    pub(crate) copy: u32,
    /// Which of the moments it shows.
    pub(crate) late: u32,
    /// How many moments of the shutter it is drawn at; 0: once, as it is at the frame.
    pub(crate) samples: u32,
    /// How many pixels of the frame one of the layer's is where the copy lies nearest,
    /// the shutter being open; infinite where any of it comes behind the camera.
    pub(crate) large: f64,
    /// What its effects move shows, seen so large: they are read at each moment.
    pub(crate) looks: bool,
}

/// A moment that some of them show.
pub(crate) struct Late {
    /// How many frames late, at the frame itself.
    pub(crate) by: f64,
    /// The layer's box then, its main transform done, and with it all that its
    /// effects may draw round it.
    pub(crate) own: Rect,
    /// What it draws goes by itself while the shutter is open: at how many moments
    /// that is drawn where the copy stands still, and whether they are averaged ahead
    /// of its effects (Renderer::shutter_moments).
    pub(crate) goes: (usize, bool),
}

impl Field {
    /// Renderer::shutter_moments of all of them.
    pub(crate) fn moments(&self) -> (usize, bool) {
        match self.copies.iter().map(|one| one.samples).max().unwrap_or(0) {
            // (They stand still, all of them.)
            0 => self.lates.iter().map(|late| late.goes).find(|goes| goes.1).unwrap_or((0, false)),
            samples => (samples as usize, false),
        }
    }

    pub(crate) fn looks_move(&self) -> bool {
        self.copies.iter().any(|one| one.looks)
    }

    /// Whether what a copy shows is another at each moment.
    pub(crate) fn shows_others(&self, one: &One) -> bool {
        self.lates[one.late as usize].goes.0 > 0 || one.looks
    }

    /// Whether what one of them shows is.
    pub(crate) fn moves(&self) -> bool {
        self.copies.iter().any(|one| self.shows_others(one))
    }
}

/// The copies there are at `center`, in the order they are drawn, and how many frames
/// late each of them runs.
fn there(l: &Layer, center: f64) -> impl Iterator<Item = (u32, f64)> + '_ {
    let (across, rows) = l.repeated();
    let late = l.repeater_runs_late();
    (0..across * rows).filter_map(move |copy| Some((copy as u32, if late { l.lateness(copy % across, copy / across, center - l.start)? } else { 0.0 })))
}

/// The Main with layer `i` moved in time to what this copy of it shows, standing
/// where that does, and no other drawn; a group with all that is in it. The layer
/// as it lies on the timeline is there too, unseen, for whatever hangs from it or
/// looks at it. `steps`: Layer::steps_at_rest.
fn moved(s: &Scene, i: usize, (copy, late): (u32, f64), steps: &[[f64; 3]; 3], center: f64) -> (Scene, Vec<usize>) {
    let mut all = vec![i];
    if s.layers[i].kind == "group" {
        all.extend(essential::contents_of(&s.layers, i));
    }
    let links: HashMap<Wtf8, Wtf8> = all.iter().map(|&k| (s.layers[k].id.clone(), Wtf8::from(format!("{}~{copy}", s.layers[k].id)))).collect();
    let mut out = s.clone();
    for &k in &all {
        let mut l = Layer::clone(&s.layers[k]);
        instances::relink(&mut l, &links);
        l.start += late;
        l.late += late;
        if k == i {
            stand_alone(&mut l, copy, steps);
        }
        out.layers.push(names::taken(&s.layers[k], names::Taken::Unseen));
        out.layers[k] = Arc::new(l);
    }
    // Its words and its keyed settings are those of then.
    for &k in &all {
        if !runs_late(&out, k) {
            if let Some(shown) = shown_layer(&out, k, center) {
                out.layers[k] = Arc::new(shown);
            }
        }
    }
    (out, all)
}

/// Layer `l` made its copy `copy`, which runs late: as a layer of its own that far
/// aside, with the turn and the size the Repeater gives it. (Those of a group in 2D
/// are moved in the Main's axes, whatever the group does itself: as they are.)
fn stand_alone(l: &mut Layer, copy: u32, steps: &[[f64; 3]; 3]) {
    l.repeater_only = Some(copy);
    if l.kind != "group" || l.three_d {
        l.aside = beside(steps, crate::repeater_copy(l, copy as usize));
        (l.repeater_position_x, l.repeater_position_y, l.repeater_position_z) = (0.0, 0.0, 0.0);
        (l.repeater_row_x, l.repeater_row_y, l.repeater_row_z) = (0.0, 0.0, 0.0);
    }
    (l.repeater_time_offset, l.repeater_row_time_offset) = (0.0, 0.0);
}

/// How far aside a copy so far along the layer's own axes stands.
fn beside(steps: &[[f64; 3]; 3], ((x, y), z, ..): ((f64, f64), f64, f64, f64)) -> [f64; 3] {
    [0, 1, 2].map(|to| x * steps[0][to] + y * steps[1][to] + z * steps[2][to])
}

/// How many of a Repeater's copies throw a shadow.
const THROWN: usize = 64;

/// The copies of layer `li` that run late as they throw their shadows at `frame`: where
/// the plane of each lies in the scene, its own frame and its opacity.
pub(crate) fn casters(l: &Layer, frames: &Frames, li: usize, frame: f64) -> Vec<(Matrix4, f64, f32)> {
    let (steps, from) = (l.steps_at_rest(), frames.parent_matrix(li, frame));
    let thrown = there(l, frame).filter_map(|(copy, late)| {
        let t = frame - l.start - late;
        let opacity = frames.value(li, slot::OPACITY as i32, t).clamp(0.0, 1.0) as f32;
        (opacity > 0.0).then(|| (copy_world(l, frames, li, (frame, late), copy, &steps, &from), t, opacity))
    });
    thrown.take(THROWN).collect()
}

/// Where the plane of a copy that runs `late` lies in the scene. `steps`:
/// Layer::steps_at_rest; `from`: what the layer hangs from.
fn copy_world(l: &Layer, frames: &Frames, li: usize, (frame, late): (f64, f64), copy: u32, steps: &[[f64; 3]; 3], from: &Matrix4) -> Matrix4 {
    copy_stands(l, frames.world_matrix_late(li, frame, late), copy, Some((steps, from)))
}

/// The same, `world` being where the layer's own lies then; for one that does not run
/// late there are no `rests` (repeater_copy_world).
pub(crate) fn copy_stands(l: &Layer, mut world: Matrix4, copy: u32, rests: Option<(&[[f64; 3]; 3], &Matrix4)>) -> Matrix4 {
    let stands = crate::repeater_copy(l, copy as usize);
    let ((x, y), z, angle, scale) = stands;
    match rests {
        Some((steps, from)) => {
            let aside = beside(steps, stands);
            for row in 0..3 {
                world.m[3][row] += (0..3).map(|c| f64::from(from.at(row, c)) * aside[c]).sum::<f64>() as f32;
            }
        }
        None => world.translate(x as f32, y as f32, z as f32),
    }
    world.rotate(angle as f32, 0.0, 0.0, 1.0);
    world.scale(scale as f32, scale as f32, scale as f32);
    world
}

/// The size, as a power of two, at which it is looked for whether something that is
/// seen so large moves.
fn seen_as(large: f64) -> i32 {
    if large.is_finite() { large.log2().ceil().clamp(-8.0, 3.0) as i32 } else { 3 }
}

/// How far beyond the frame's edges a copy may lie and still be looked at: it goes a
/// little past the way between where the shutter finds it first and last.
const BESIDE: f64 = 16.0;

/// Whether a box lies beyond the same edge of a frame, or behind the camera, both
/// where the shutter finds it first and where last.
fn beyond(corners: &[Seen], (width, height): (f64, f64)) -> bool {
    let all = |side: &dyn Fn(&Seen) -> f64| corners.iter().all(|p| side(p) < 0.0);
    all(&|p| p[2] - NEAREST)
        || all(&|p| p[0] + BESIDE * p[2])
        || all(&|p| (width + BESIDE) * p[2] - p[0])
        || all(&|p| p[1] + BESIDE * p[2])
        || all(&|p| (height + BESIDE) * p[2] - p[1])
}

fn corners(b: &Rect) -> [Point; 4] {
    [(b.x, b.y), (b.right(), b.y), (b.right(), b.bottom()), (b.x, b.bottom())]
}

impl Renderer {
    /// The Main's space to the pixels being painted.
    pub(crate) fn view_of(&self, s: &Scene, (width, height): (u32, u32)) -> (f64, f64, f64, f64) {
        self.sub_view.unwrap_or_else(|| (f64::from(width) / f64::from(s.width.max(1)), f64::from(height) / f64::from(s.height.max(1)), 0.0, 0.0))
    }

    /// What is to be known of the copies of layer `i` at the frame `center`, worked out
    /// for it once.
    pub(crate) fn field(&mut self, s: &Scene, i: usize, center: f64, size: (u32, u32)) -> Arc<Field> {
        let (vx, vy, dx, dy) = self.view_of(s, size);
        let of = (names::of_layer(&s.layers[i]), center.to_bits(), [vx, vy, dx, dy].map(f64::to_bits), size);
        if let Some(known) = self.fields.iter().find(|field| field.of == of) {
            return known.clone();
        }
        let field = Arc::new(Field { of, ..self.field_now(s, i, center, size) });
        self.fields.push(field.clone());
        field
    }

    /// The same where it is known already.
    pub(crate) fn field_known(&self, l: &Arc<Layer>, center: f64) -> Option<Arc<Field>> {
        let of = (names::of_layer(l), center.to_bits());
        self.fields.iter().find(|field| (field.of.0, field.of.1) == of).cloned()
    }

    fn field_now(&mut self, s: &Scene, i: usize, center: f64, (width, height): (u32, u32)) -> Field {
        let l = &s.layers[i];
        let mut lates: Vec<Late> = Vec::new();
        let mut copies: Vec<One> = Vec::new();
        let mut which: HashMap<u64, u32> = HashMap::new();
        for (copy, by) in there(l, center) {
            let late = *which.entry(by.to_bits()).or_insert_with(|| {
                lates.push(Late { by, own: Rect::NULL, goes: (0, false) });
                lates.len() as u32 - 1
            });
            copies.push(One { copy, late, samples: 0, large: 0.0, looks: false });
        }
        let known = |copies: Vec<One>, lates: Vec<Late>, round: Option<f64>| Field { of: Default::default(), copies, lates, round };
        // (A group's are drawn each as a group is, and blur by themselves.)
        if l.kind == "group" {
            return known(copies, lates, None);
        }
        let frames = Frames::about(s, center);
        let packs = self.packs.clone();
        let blurs = self.motion_blur && s.motion_blur && l.motion_blur;
        let view = self.view_of(s, (width, height));
        let of = Repeated::of(s, &frames, i, &packs, view);
        let main = main_transform(l);
        let shown = |b: Rect| if raster::has_main_transform(l) { raster::map_rect(&main, b) } else { b };
        // Its box at each of the moments, and where the shutter finds it first and last.
        let boxes: Vec<Rect> = lates
            .iter()
            .map(|late| {
                let t = of.own_time(center, late.by);
                match if l.repeater_runs_late() { field::shown_then(s, i, t) } else { None } {
                    Some(then) => self.layer_bounds(&then.layers[i], &then, &Frames::new(&then), i, t),
                    None => self.layer_bounds(l, s, &frames, i, t),
                }
            })
            .collect();
        lates.iter_mut().zip(&boxes).for_each(|(late, own)| late.own = shown(*own));
        let ends: Vec<[Then; 2]> = lates
            .iter()
            .map(|late| {
                let at = |at: f64| of.then(at, late.by);
                if blurs { [at(center + s.shutter_opens()), at(center + s.shutter_closes())] } else { [at(center), at(center)] }
            })
            .collect();
        let round = lates.iter().map(|late| self.drawn_round(l, s, &frames, i, late.own)).reduce(|a, b| Some(a?.max(b?))).unwrap_or(Some(0.0));
        let frame = (f64::from(width), f64::from(height));
        let whole = Rect::new(0.0, 0.0, frame.0, frame.1);
        let stands: Vec<Stands> = copies.iter().map(|one| Stands::of(l, one.copy)).collect();
        let mut stands = stands.into_iter();
        copies.retain_mut(|one| {
            let stands = stands.next().expect("one for each");
            let own = &lates[one.late as usize].own;
            let planes = ends[one.late as usize].each_ref().map(|then| stands.on(&then.plane, &then.steps));
            if let Some(round) = round {
                let all = corners(&own.adjusted(-round, -round, round, round));
                let seen: [Seen; 8] = std::array::from_fn(|k| planes[k / 4].seen(all[k % 4]));
                if beyond(&seen, frame) {
                    return false;
                }
            }
            let large = |plane: &Plane| {
                let round = round.unwrap_or(0.0);
                if corners(&own.adjusted(-round, -round, round, round)).iter().any(|&p| plane.seen(p)[2] <= NEAREST) {
                    return f64::INFINITY;
                }
                let most = corners(own).into_iter().chain([own.center()]).filter_map(|p| plane.large(p)).fold(0.0, f64::max);
                // (No sharper than what of it shows can be seen.)
                let shows = (most > 1.0 && l.three_d).then(|| raster::shown_in(&plane.transform(), *own, whole)).flatten();
                shows.map_or(most, |shows| most.min(shows.largest))
            };
            one.large = large(&planes[0]).max(large(&planes[1]));
            if blurs {
                let travel = if one.large.is_finite() {
                    let far = |p: Point| {
                        let ((ax, ay), (bx, by)) = (planes[0].put(p), planes[1].put(p));
                        (bx - ax).hypot(by - ay)
                    };
                    corners(own).into_iter().chain([own.center()]).map(far).fold(0.0, f64::max)
                } else {
                    f64::MAX
                };
                one.samples = self.samples_over(travel) as u32;
            }
            true
        });
        if !blurs {
            return known(copies, lates, round);
        }
        // What the largest copy of each moment shows of what goes in it by itself.
        for (k, late) in lates.iter_mut().enumerate() {
            let largest = |moving: bool| {
                let of_it = copies.iter().filter(|one| one.late as usize == k && (!moving || one.samples > 0));
                of_it.max_by(|a, b| a.large.total_cmp(&b.large)).copied()
            };
            let Some(one) = largest(false) else { continue };
            let stands = Stands::of(l, one.copy);
            let planes = ends[k].each_ref().map(|then| stands.on(&then.plane, &then.steps));
            let span = (ends[k][0].t, ends[k][1].t);
            // (Nothing of it is told of one that comes behind the camera.)
            let put = |plane: Plane| move |p: Point| if plane.seen(p)[2] > NEAREST { plane.put(p) } else { (0.0, 0.0) };
            let (first, last) = (put(planes[0]), put(planes[1]));
            let t = of.own_time(center, late.by);
            late.goes = self.moments_over(l, s, &frames, i, t, (0.0, crate::enough::MOST), boxes[k], span, (&first, &last), view.0, !l.three_d);
            let (goes, within) = late.goes;
            for one in copies.iter_mut().filter(|one| one.late as usize == k) {
                one.samples = match one.samples {
                    0 if within => 0,
                    0 => goes as u32,
                    samples => samples.max(goes as u32),
                };
            }
        }
        // (Drawn from what an effect tells, it is asked of that for each moment wherever it
        // may be another: that is less than to look at pictures of it.)
        let tells = copies.first().is_some_and(|one| self.tells(s, i, center, lates[one.late as usize].by));
        let mut looks: HashMap<(u32, Option<i32>), bool> = HashMap::new();
        for one in copies.iter_mut().filter(|one| one.samples > 0) {
            let late = &lates[one.late as usize];
            let told = tells && field::as_told(l, &late.own, round.unwrap_or(0.0), one.large);
            let seen = (!told).then(|| seen_as(one.large));
            one.looks = *looks.entry((one.late, seen)).or_insert_with(|| if told { self.look_varies_then(&of, center, late.by) } else { self.look_moves_then(&of, center, late.by, *one) });
        }
        known(copies, lates, round)
    }

    /// How far round the layer's box `own` what is drawn of it may reach; None where
    /// that cannot be told.
    pub(crate) fn drawn_round(&self, l: &Layer, s: &Scene, frames: &Frames, i: usize, own: Rect) -> Option<f64> {
        let hosted = host::host_effects().is_some_and(|h| host::hosted(h.as_ref(), l).next().is_some());
        // (Turned to the camera, each its own way.)
        if hosted || l.extra.bool_or("faceCamera", false) || !l.projection().picture.is_empty() || particles::emits(l) || s.layers.is_empty() {
            return None;
        }
        let stroke = l.stroke_width + if surface::stroke_pass_on(l) || surface::vector_stroke(l) { surface::stroke_outward_reach(l) } else { 0.0 };
        let packs = if self.packs.carried(l) { self.packs.reach(l, frames, i, own) } else { 0.0 };
        let solid = l.p.get(slot::EXTRUDE_DEPTH).is_some_and(|p| p.base != 0.0 || p.varies());
        // (Their walls go off into the depth, past any box of the face.)
        (!solid).then(|| (l.blur + l.glow + l.shadow) * 1.5 + crate::effects::shadow_beyond(l) + stroke + packs + 64.0)
    }

    /// Whether what the layer's effects do may be another at some moment of the shutter
    /// about `center`, so late, than at the frame.
    fn look_varies_then(&self, of: &Repeated, center: f64, late: f64) -> bool {
        let (s, l) = (of.s, of.l);
        if !keys::chain_may_vary(l, &self.packs, false) {
            return false;
        }
        let own = |at: f64| of.own_time(at, l.brought_forward(late, at - l.start));
        let (opens, closes) = (s.shutter_opens(), s.shutter_closes());
        let does = |t: f64| keys::chain_key(l, s, of.frames, of.i, t, of.packs, None);
        let at_rest = does(own(center));
        at_rest.is_none() || [0.0, 0.25, 0.5, 0.75, 1.0].into_iter().any(|k| does(own(center + opens + (closes - opens) * k)) != at_rest)
    }

    /// Whether layer `i`, not repeated, shows the same all the while the shutter is open
    /// about `center`, wherever it goes: neither what its effects do nor the outline it is
    /// given is another then. (Not told of letters.)
    pub(crate) fn shows_the_same(&self, s: &Scene, i: usize, center: f64) -> bool {
        let l = &s.layers[i];
        let frames = Frames::about(s, center);
        let of = Repeated::of(s, &frames, i, &self.packs, (1.0, 1.0, 0.0, 0.0));
        let [opens, closes] = [s.shutter_opens(), s.shutter_closes()].map(|by| of.own_time(center + by, 0.0));
        let goes = || travel::of_outline(l, &frames, i, (opens, closes), &|p| p, &|p| p) > 0.0;
        l.kind != "text" && !goes() && !self.look_varies_then(&of, center, 0.0)
    }

    /// Whether what the layer's effects do shows in motion while the shutter is open
    /// about `center`, so late, seen as large as copy `one` is (`look_moves`): looked at
    /// apart from where the copies lie, so that it is the same wherever the camera goes.
    fn look_moves_then(&mut self, of: &Repeated, center: f64, late: f64, one: One) -> bool {
        let (s, l, i) = (of.s, of.l, of.i);
        let hosted = host::host_effects().is_some_and(|h| host::hosted(h.as_ref(), l).next().is_some());
        if self.trying.is_some() || !keys::chain_may_vary(l, &self.packs, hosted) {
            return false;
        }
        if hosted || self.packs.asks_host(l) {
            // (It sees the others from where it is.)
            let (then, _) = moved(s, i, (one.copy, late), &l.steps_at_rest(), center);
            return self.look_moves(&then, i, center);
        }
        let own = |at: f64| of.own_time(at, l.brought_forward(late, at - l.start));
        let (opens, closes) = (s.shutter_opens(), s.shutter_closes());
        let moments = [0.0, 0.25, 0.5, 0.75, 1.0].map(|k| own(center + opens + (closes - opens) * k));
        let held = own(center);
        let does = |t: f64| keys::chain_key(l, s, of.frames, i, t, of.packs, None);
        let (at_rest, each) = (does(held), moments.map(does));
        if at_rest.is_some() && each.iter().all(|k| *k == at_rest) {
            return false;
        }
        let octave = seen_as(one.large);
        let key = at_rest.zip(each.into_iter().collect::<Option<Vec<u64>>>()).map(|(held_as, each)| {
            let mut h = std::collections::hash_map::DefaultHasher::new();
            ("look then", names::of_layer(&s.layers[i]), held_as, each, held.to_bits(), octave, s.width, s.height, self.files).hash(&mut h);
            h.finish()
        });
        let shelf = self.rasters.shelf().clone();
        if let Some(moves) = key.and_then(|key| shelf.memory(|m| m.look(key))) {
            return moves;
        }
        if self.quick {
            // Answered at once, and exactly after.
            self.lacked = true;
            return false;
        }
        let scale = 2f64.powi(octave) / f64::from(shutter::SMALLER);
        let outer = self.looking.replace(shutter::Looking::default());
        let made = [held, moments[0], moments[1], moments[2], moments[3], moments[4]].map(|look| self.drawn_alone(of, (held, look, held), &Transform::from_scale(scale, scale), 0.0, &[], false));
        self.looking = outer;
        let [Some(held), Some(a), Some(b), Some(c), Some(d), Some(e)] = made else { return false };
        let moves = shutter::shows_in_motion(held, [a, b, c, d, e]);
        if let Some(key) = key.filter(|_| !self.stopped()) {
            shelf.memory(|m| m.set_look(key, moves));
        }
        moves
    }

    /// The picture the layer is drawn through, wherever it goes: its own drawing at its
    /// frame `t` (or the mean of what it draws over the moments of `smear`), its effects
    /// at `look`, its masks at `cut`, as large as `painter` has it and blurred by the lens
    /// by `focus`. `there`: what the card makes of it may stay there. None where nothing
    /// of it is drawn.
    pub(crate) fn drawn_alone(&mut self, of: &Repeated, (t, look, cut): (f64, f64, f64), painter: &Transform, focus: f64, smear: &[f64], there: bool) -> Option<shutter::Came> {
        let shown = without_hidden(of.l);
        let l = shown.as_ref().unwrap_or(of.l);
        let main = main_transform(l);
        let world = main.then(painter);
        let far = 1e12;
        let whole = Rect::new(-far, -far, 2.0 * far, 2.0 * far);
        let view = tiny_skia::Transform::identity();
        let job = Job { l, s: of.s, frames: of.frames, li: of.i, t, look, main: &main, world: &world, painter, seen: painter, focus, smear, view, animated: false, opacity: 1.0, whole };
        let mut nowhere = Pixmap::new(1, 1)?;
        let made_for = std::mem::replace(&mut self.made_for, l.start + cut);
        let outer = (self.alone.replace(Vec::new()), self.dress.take(), std::mem::replace(&mut self.note_here, there));
        self.draw_through_picture(&mut nowhere, &job);
        let came = std::mem::replace(&mut self.alone, outer.0);
        (self.dress, self.note_here) = (outer.1, outer.2);
        (self.made_for, self.unseen) = (made_for, false);
        came?.pop()
    }

    /// What a shadow is cut out of (`silhouette`): of a copy that runs late, its masks
    /// as they were then as well.
    pub(crate) fn silhouette_then(&mut self, s: &Scene, frames: &Frames, li: usize, t: f64, softness: f64) -> Option<lights::Silhouette> {
        let l = &s.layers[li];
        let made_for = self.made_for;
        if l.repeater_runs_late() {
            self.made_for = l.start + t;
        }
        let cut = self.silhouette(s, frames, li, t, softness);
        self.made_for = made_for;
        cut
    }

    /// What the copies of layer `i` that run late lay at `frame`, a moment of the
    /// shutter about `center`, the lowest first: all of it together, or `apart` each
    /// copy's by itself.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn late_copies(&mut self, s: &Scene, i: usize, (frame, center): (f64, f64), size: (u32, u32), lighting: Option<&Arc<lights::SceneLighting>>, apart: bool) -> Vec<Vec<places::Place>> {
        let mut all: Vec<Vec<places::Place>> = Vec::new();
        let l = &s.layers[i];
        let (steps, field) = (l.steps_at_rest(), self.field(s, i, center, size));
        for one in &field.copies {
            if self.stopped() {
                break;
            }
            let late = &field.lates[one.late as usize];
            let by = if l.motion_blur { l.brought_forward(late.by, frame - l.start) } else { late.by };
            let looks = std::mem::replace(&mut self.looks, if one.looks { Arc::new([i]) } else { Arc::default() });
            let places = self.copy_then(s, i, (one.copy, by), &steps, (frame, center), size, lighting);
            self.looks = looks;
            match all.last_mut() {
                Some(together) if !apart => together.extend(places),
                _ => all.push(places),
            }
        }
        all
    }

    /// What one copy of layer `i`, so many frames late, lays at `frame`: the layer
    /// drawn as any other is.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn copy_then(&mut self, s: &Scene, i: usize, (copy, late): (u32, f64), steps: &[[f64; 3]; 3], (frame, center): (f64, f64), size: (u32, u32), lighting: Option<&Arc<lights::SceneLighting>>) -> Vec<places::Place> {
        let (then, moved) = moved(s, i, (copy, late), steps, center);
        let films = self.footage_then(s, &then, &moved, center);
        let _heard = sound::SoundMomentScope::before(late);
        // (Lit as it is: worked out for the frame once.)
        self.light = lighting.cloned();
        let places = self.noted_alone(&then, frame, i, center, size);
        self.light = None;
        for id in films {
            self.footage.remove(&id);
        }
        places
    }

    /// The footage the layers `moved` of `then` show, each at its own frame: kept
    /// with the layers' pictures, since the next copy asks for the same soon after.
    /// The ids it was put under.
    fn footage_then(&mut self, s: &Scene, then: &Scene, moved: &[usize], center: f64) -> Vec<Wtf8> {
        let mut put = Vec::new();
        for &k in moved.iter().filter(|&&k| then.layers[k].kind == "video") {
            let l = &then.layers[k];
            let frames = Frames::new(then);
            let t = (center - l.start).clamp(0.0, (l.duration - 1e-6).max(0.0));
            // (Where it cannot be read here, as it is now.)
            let Some(film) = self.kept_footage(&s.layers[k], l, &frames, k, t, s.fps).or_else(|| self.footage.get(&s.layers[k].id).cloned()) else { continue };
            self.footage.insert(l.id.clone(), film);
            put.push(l.id.clone());
        }
        put
    }

    /// Footage of the layer `l`, which is `own` drawn at another time, at its frame `t`.
    pub(crate) fn kept_footage(&mut self, own: &Layer, l: &Layer, frames: &Frames, li: usize, t: f64, fps: i32) -> Option<Footage> {
        let mut h = std::collections::hash_map::DefaultHasher::new();
        ("footage then", footage_source(l), l.frame_blend, self.files).hash(&mut h);
        wavy_media::footage::layer_footage_time(l, frames, li, t, fps).hash(&mut h);
        let key = h.finish();
        let shelf = self.rasters.shelf();
        let of = |picture: Arc<Still>| Footage { width: f64::from(picture.width()), height: f64::from(picture.height()), picture };
        if let Some(kept) = shelf.get(key) {
            return Some(of(kept));
        }
        // (By one reader for all of them: it reads on from one to the next.)
        let film = footage_at(&Layer { id: own.id.clone(), ..Layer::clone(l) }, frames, li, t, fps)?;
        shelf.put(key, film.picture.clone());
        Some(film)
    }

    /// Places noted laid on the canvas here, in `mode`. The box that may have
    /// changed.
    pub(crate) fn lay_noted(&mut self, canvas: &mut Pixmap, places: Vec<places::Place>, mode: blend::Mode) -> Option<[u32; 4]> {
        let moments = [places];
        if once::leaves(mode) {
            return places::lay_mean(&moments, canvas, 1, mode);
        }
        let mut flat = self.clear_picture(canvas.width(), canvas.height());
        let within = places::lay_mean(&moments, &mut flat, 1, blend::NORMAL);
        let changed = blend::lay_within(canvas, &mut flat, Some(within.unwrap_or([0; 4])), 1.0, mode, None);
        self.give_back(flat, false);
        changed
    }
}

/// The layer without its own blur, glow or shadow where they are hidden; None where
/// none of them is.
pub(crate) fn without_hidden(l: &Layer) -> Option<Layer> {
    let hidden = |v: f64, name: &str| v != 0.0 && l.hidden_effects.bool_or(name, false);
    let (blur, glow, shadow) = (hidden(l.blur, "Gaussian Blur"), hidden(l.glow, "Glow"), hidden(l.shadow, "Drop Shadow"));
    (blur || glow || shadow).then(|| {
        let held = |off: bool, v: f64| if off { 0.0 } else { v };
        Layer { blur: held(blur, l.blur), glow: held(glow, l.glow), shadow: held(shadow, l.shadow), ..l.clone() }
    })
}
