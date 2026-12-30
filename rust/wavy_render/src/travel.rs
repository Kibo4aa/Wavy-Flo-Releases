//! How far what a layer draws goes by itself while the shutter is open, its
//! transform apart: a shape whose outline is keyed, the particles a layer
//! gives off (and, in textpath.rs, letters going along a path). A layer that
//! stands still is drawn once a frame; one whose own drawing goes is drawn at
//! moments of the shutter, as one its transform carries is
//! (Renderer::blur_samples).
//!
//! And how far what *shows* of a layer goes (`of_what_shows`), whatever its
//! corners do out of sight.

use wavy_core::project::frame::Frames;
use wavy_core::project::transform::Transform;
use wavy_core::project::{slot, Layer, Wtf8};

use crate::modifiers::drawn;
use crate::particles::{self, State};
use crate::raster::{self, Rect};
use crate::repeat::Plane;
use crate::shapes::{self, Step};

type Point = (f64, f64);

/// Points told apart on each contour of an outline, and the pieces a curve of
/// it is measured in.
const EACH: usize = 24;
const PIECES: usize = 6;

fn between(a: Point, b: Point) -> f64 {
    (b.0 - a.0).hypot(b.1 - a.1)
}

/// Whether the outline of a shape can be another one a moment later.
fn outline_changes(l: &Layer) -> bool {
    (slot::SHAPE_WIDTH..=slot::SHAPE_DASH_OFFSET).any(|at| l.p[at].varies())
        || l.find_extra(&Wtf8::from("Shape/path")).and_then(|at| l.at(at)).is_some_and(|path| path.varies())
        || shapes::wiggle_moves(l)
}

/// As many points on each contour whatever its shape is, evenly along it: the
/// same place on the outline at one moment and another.
fn told_apart(steps: &[Step]) -> Vec<Vec<Point>> {
    contours_of(steps).iter().map(|c| evenly(c).0).collect()
}

/// The contours of an outline, its curves cut into a few lines each.
fn contours_of(steps: &[Step]) -> Vec<Vec<Point>> {
    let mut contours: Vec<Vec<Point>> = Vec::new();
    for step in steps {
        if let Step::Move(x, y) = *step {
            contours.push(vec![(x, y)]);
            continue;
        }
        let Some(contour) = contours.last_mut() else { continue };
        let a = *contour.last().expect("begun with a point");
        let share = |k: usize| k as f64 / PIECES as f64;
        match *step {
            Step::Move(..) => {}
            Step::Line(x, y) => contour.push((x, y)),
            Step::Quad(x1, y1, x, y) => contour.extend((1..=PIECES).map(share).map(|u| {
                let v = 1.0 - u;
                (v * v * a.0 + 2.0 * v * u * x1 + u * u * x, v * v * a.1 + 2.0 * v * u * y1 + u * u * y)
            })),
            Step::Cubic(x1, y1, x2, y2, x, y) => contour.extend((1..=PIECES).map(share).map(|u| {
                let v = 1.0 - u;
                let (p, q, r, s) = (v * v * v, 3.0 * v * v * u, 3.0 * v * u * u, u * u * u);
                (p * a.0 + q * x1 + r * x2 + s * x, p * a.1 + q * y1 + r * y2 + s * y)
            })),
            Step::Close => {
                let first = contour[0];
                contour.push(first);
            }
        }
    }
    contours
}

/// So many points evenly along a line, and how far it is along it from one to the next.
fn evenly(points: &[Point]) -> (Vec<Point>, f64) {
    let mut run = Vec::with_capacity(points.len());
    let mut total = 0.0;
    run.push(0.0);
    for two in points.windows(2) {
        total += between(two[0], two[1]);
        run.push(total);
    }
    let at = |far: f64| {
        let k = run.partition_point(|&r| r < far).clamp(1, (run.len() - 1).max(1));
        let (Some(&a), Some(&b)) = (points.get(k - 1), points.get(k)) else { return points[0] };
        let span = run[k] - run[k - 1];
        let u = if span > 0.0 { ((far - run[k - 1]) / span).clamp(0.0, 1.0) } else { 0.0 };
        (a.0 + (b.0 - a.0) * u, a.1 + (b.1 - a.1) * u)
    };
    ((0..EACH).map(|k| at(total * k as f64 / (EACH - 1) as f64)).collect(), total / (EACH - 1) as f64)
}

/// The box the points stand in, its corners.
fn corners(contours: &[Vec<Point>]) -> [Point; 4] {
    let all = || contours.iter().flatten();
    let (x0, x1) = all().fold((f64::MAX, f64::MIN), |(a, b), p| (a.min(p.0), b.max(p.0)));
    let (y0, y1) = all().fold((f64::MAX, f64::MIN), |(a, b), p| (a.min(p.1), b.max(p.1)));
    [(x0, y0), (x1, y0), (x0, y1), (x1, y1)]
}

/// How far a shape's outline goes from its own frame `from` to `to`, where
/// `first` and `last` put its points at the one and the other: what its
/// transform carries it, with it. 0 where its outline stands as it is.
pub(crate) fn of_outline(l: &Layer, frames: &Frames, li: usize, (from, to): (f64, f64), first: &dyn Fn(Point) -> Point, last: &dyn Fn(Point) -> Point) -> f64 {
    if !(l.kind == "shape" || shapes::parametric(l)) || !outline_changes(l) {
        return 0.0;
    }
    let (a, b) = (told_apart(&shapes::geometry(l, frames, li, from)), told_apart(&shapes::geometry(l, frames, li, to)));
    let furthest = |pairs: &mut dyn Iterator<Item = (Point, Point)>| pairs.map(|(p, q)| between(first(p), last(q))).fold(0.0, f64::max);
    let far = match (a.first(), b.first()) {
        (None, None) => return 0.0,
        // Not there yet, or gone: it grows out of where it begins.
        (Some(only), None) => furthest(&mut a.iter().flatten().map(|&p| (p, only[0]))),
        (None, Some(only)) => furthest(&mut b.iter().flatten().map(|&q| (only[0], q))),
        _ if a.len() == b.len() => furthest(&mut a.iter().flatten().copied().zip(b.iter().flatten().copied())),
        // Cut into other pieces: by the box they stand in.
        _ => furthest(&mut corners(&a).into_iter().zip(corners(&b))),
    };
    // Dashes going along it.
    let offset = |t: f64| drawn(frames, li, slot::SHAPE_DASH_OFFSET, t);
    let run = if drawn(frames, li, slot::SHAPE_DASH, to) > 0.0 { offset(to) - offset(from) } else { 0.0 };
    let far = far.max(between(last((0.0, 0.0)), last((run, 0.0))));
    if far.is_finite() {
        far
    } else {
        0.0
    }
}

/// A shape's outline as points evenly along each contour, and how far it is along it from
/// one of them to the next; none where it can be another one a moment later.
pub(crate) fn line_of(l: &Layer, frames: &Frames, li: usize, t: f64) -> Option<Vec<(Vec<Point>, f64)>> {
    if !(l.kind == "shape" || shapes::parametric(l)) || outline_changes(l) {
        return None;
    }
    Some(contours_of(&shapes::geometry(l, frames, li, t)).iter().map(|c| evenly(c)).collect())
}

/// How far the quickest of a layer's particles goes in `seconds`, or the
/// largest turns at its edge (`spin`: the most degrees one turns in a second);
/// `place` puts a point of the layer in the frame.
pub(crate) fn of_particles(l: &Layer, states: &[State], spin: f64, seconds: f64, place: &dyn Fn(Point) -> Point) -> f64 {
    let speed = |p: &State| p.vx.hypot(p.vy);
    let seen = || states.iter().filter(|p| p.opacity > 0.0 && p.size > 0.0);
    let gone = |p: &State, by: Point| between(place((p.x, p.y)), place((p.x + by.0, p.y + by.1)));
    let went = seen().max_by(|a, b| speed(a).total_cmp(&speed(b))).map_or(0.0, |p| gone(p, (p.vx * seconds, p.vy * seconds)));
    // A dot turns unseen.
    let round = matches!(particles::shape_of(l), 0 | 1 | 6);
    let turned = seen().max_by(|a, b| a.size.total_cmp(&b.size)).filter(|_| !round).map_or(0.0, |p| gone(p, (p.size / 2.0 * (spin * seconds).to_radians().abs(), 0.0)));
    let far = went.max(turned);
    if far.is_finite() {
        far
    } else {
        0.0
    }
}

/// What can be seen to go of a layer's box while the shutter is open.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Seen {
    /// Nothing of it shows, all that time.
    Nothing,
    /// So far, in the frame's pixels: the way of the quickest point in sight at the
    /// pace it has where it is quickest.
    Goes(f64),
    /// That cannot be told: something in sight comes from behind the camera, or it
    /// crosses the frame between one look and the next.
    Untold,
}

/// How far beyond the frame's edges a box may lie and still be looked at: it goes a
/// little past the way between two looks at it.
const BESIDE: f64 = 16.0;

/// Whether box `b` of a layer's own space lies beyond one and the same edge of `frame`,
/// or behind the camera, at each of these places. (Each is a sum of a point's x and y
/// before it is divided by its depth: what holds for the corners holds in between.)
pub(crate) fn out_of_sight(places: &[Transform], b: Rect, frame: Rect) -> bool {
    let corners = [(b.x, b.y), (b.right(), b.y), (b.right(), b.bottom()), (b.x, b.bottom())];
    let f = frame.adjusted(-BESIDE, -BESIDE, BESIDE, BESIDE);
    let all = |side: &dyn Fn(f64, f64, f64) -> f64| {
        places.iter().all(|t| {
            corners.iter().all(|&(x, y)| {
                let (across, down) = (t.m11() * x + t.m21() * y + t.dx(), t.m12() * x + t.m22() * y + t.dy());
                side(across, down, t.m13() * x + t.m23() * y + t.m33()) < 0.0
            })
        })
    };
    all(&|_, _, deep| deep - 1e-6)
        || all(&|x, _, deep| x - f.x * deep)
        || all(&|x, _, deep| f.right() * deep - x)
        || all(&|_, y, deep| y - f.y * deep)
        || all(&|_, y, deep| f.bottom() * deep - y)
}

/// How far what shows of box `b` goes while the shutter is open; `at` takes the layer's
/// own space to the frame's pixels, so much of that time gone by (0 to 1). Of a floor that
/// runs from under the camera to far off, the corners go by at many times the pace of
/// anything that is seen of it, or turn over behind the camera.
pub(crate) fn of_what_shows(at: &dyn Fn(f64) -> Transform, b: Rect, frame: Rect) -> Seen {
    /// Looked at so many times on its way.
    const STEPS: usize = 8;
    let places: [Transform; STEPS + 1] = std::array::from_fn(|k| at(k as f64 / STEPS as f64));
    let mut points = Vec::new();
    for t in &places {
        let Some((shape, _)) = raster::shape_in(t, b, frame) else { continue };
        let middle = shape.iter().fold((0.0, 0.0), |m, p| (m.0 + p.0 / shape.len() as f64, m.1 + p.1 / shape.len() as f64));
        points.push(middle);
        for (k, &p) in shape.iter().enumerate() {
            let q = shape[(k + 1) % shape.len()];
            points.extend([p, ((p.0 + q.0) / 2.0, (p.1 + q.1) / 2.0)]);
        }
    }
    if points.is_empty() {
        return if out_of_sight(&places, b, frame) { Seen::Nothing } else { Seen::Untold };
    }
    // (Where it may be read between two looks: a little round the frame.)
    let room = 0.1 * frame.w.max(frame.h);
    let near = frame.adjusted(-room, -room, room, room);
    let within = |p: Point| p.0 >= near.x && p.1 >= near.y && p.0 <= near.right() && p.1 <= near.bottom();
    let mut most: f64 = 0.0;
    for (x, y) in points {
        let there = places.each_ref().map(|t| (t.m13() * x + t.m23() * y + t.m33() > 1e-6).then(|| t.map(x, y)));
        for pair in there.windows(2) {
            match (pair[0], pair[1]) {
                (Some(a), Some(b)) if within(a) || within(b) => most = most.max(between(a, b) * STEPS as f64),
                (Some(a), None) | (None, Some(a)) if within(a) => return Seen::Untold,
                _ => {}
            }
        }
    }
    // (Not a number is no way.)
    if most.is_finite() { Seen::Goes(most) } else { Seen::Untold }
}

/// How far the line `line` (`line_of`) goes where it shows, the layer's plane lying where
/// `places` have it, one after another as long apart; `room`: how far round it anything is
/// drawn, in the layer's own space. A ring that the camera flies through goes past at
/// thousands of pixels a frame, and is long out of sight then: what is left in the middle of
/// the frame is the hole in it.
///
/// And with it so many times as far as `soft` is wide, a length of the layer's own.
pub(crate) fn of_a_line(places: &[Plane], line: &[(Vec<Point>, f64)], room: f64, soft: f64, frame: Rect) -> (Seen, f64) {
    let steps = places.len().saturating_sub(1).max(1) as f64;
    let (mut most, mut widths) = (-1f64, 0f64);
    for (contour, apart) in line {
        for two in contour.windows(2) {
            let (p, q) = (two[0], two[1]);
            // Between the two it may go so far to a side.
            let bends = (apart * apart - between(p, q).powi(2)).max(0.0).sqrt() / 2.0;
            let mut before: Option<([Point; 2], bool)> = None;
            for (k, plane) in places.iter().enumerate() {
                let now = match (plane.put_before(p), plane.put_before(q)) {
                    (Some(a), Some(b)) => {
                        let large = plane.large(p).unwrap_or(0.0).max(plane.large(q).unwrap_or(0.0));
                        let by = (room + bends) * large + 2.0;
                        let seen = a.0.min(b.0) - by < frame.right() && a.0.max(b.0) + by > frame.x && a.1.min(b.1) - by < frame.bottom() && a.1.max(b.1) + by > frame.y;
                        Some(([a, b], seen))
                    }
                    (None, None) => None,
                    // It goes on behind the camera.
                    _ => return (Seen::Untold, f64::INFINITY),
                };
                match (&before, &now) {
                    (Some((was, saw)), Some((is, sees))) if *saw || *sees => {
                        let far = between(was[0], is[0]).max(between(was[1], is[1])) * steps;
                        most = most.max(far);
                        if soft > 0.0 {
                            let small = [p, q].iter().filter_map(|&at| plane.small(at)).fold(f64::INFINITY, f64::min);
                            widths = widths.max(far / (soft * small));
                        }
                    }
                    // It came from behind the camera, or went there, and shows.
                    (Some((_, true)), None) | (None, Some((_, true))) if k > 0 => return (Seen::Untold, f64::INFINITY),
                    _ => {}
                }
                before = now;
            }
        }
    }
    match most {
        far if !far.is_finite() => (Seen::Untold, f64::INFINITY),
        far if far < 0.0 => (Seen::Nothing, 0.0),
        far => (Seen::Goes(far), if soft > 0.0 { widths } else { f64::INFINITY }),
    }
}

/// How far a point of the frame slides over box `b` of the layer while the shutter is
/// open, in the layer's own space and at the pace it has where that is quickest: what one
/// pixel sees of it lies so far apart. `at` as in `of_what_shows`; None where that cannot
/// be told, or nothing of it is in sight.
pub(crate) fn slides_by(at: &dyn Fn(f64) -> Transform, b: Rect, frame: Rect) -> Option<f64> {
    const STEPS: usize = 8;
    let places: [Transform; STEPS + 1] = std::array::from_fn(|k| at(k as f64 / STEPS as f64));
    let mut back = Vec::with_capacity(places.len());
    for t in &places {
        back.push(t.inverted()?);
    }
    let deep = |t: &Transform, p: Point| t.m13() * p.0 + t.m23() * p.1 + t.m33();
    let mut most: Option<f64> = None;
    for k in 0..=STEPS {
        let Some((shape, _)) = raster::shape_in(&places[k], b, frame) else { continue };
        let middle = shape.iter().fold((0.0, 0.0), |m, p| (m.0 + p.0 / shape.len() as f64, m.1 + p.1 / shape.len() as f64));
        let between_two = |n: usize| {
            let (p, q) = (shape[n], shape[(n + 1) % shape.len()]);
            ((p.0 + q.0) / 2.0, (p.1 + q.1) / 2.0)
        };
        for p in shape.iter().copied().chain((0..shape.len()).map(between_two)).chain([middle]) {
            let seen_at = places[k].map(p.0, p.1);
            for other in [k.checked_sub(1), (k < STEPS).then_some(k + 1)].into_iter().flatten() {
                let q = back[other].map(seen_at.0, seen_at.1);
                // (Past the edge of the plane it lies in, seen from the camera: it comes back
                // from behind it.)
                if !(deep(&places[other], q) > 1e-6) {
                    return None;
                }
                most = Some(most.unwrap_or(0.0).max(between(p, q) * STEPS as f64));
            }
        }
    }
    most.filter(|far| far.is_finite())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame() -> Rect {
        Rect::new(0.0, 0.0, 400.0, 240.0)
    }

    /// The farthest any of many points of the box goes while it is in the frame, looked
    /// at closely.
    fn looked_at(at: &dyn Fn(f64) -> Transform, b: Rect) -> f64 {
        const TIMES: usize = 64;
        let f = frame();
        let mut most: f64 = 0.0;
        for k in 0..TIMES {
            let (one, other) = (at(k as f64 / TIMES as f64), at((k + 1) as f64 / TIMES as f64));
            for n in 0..200 * 200 {
                let (x, y) = (b.x + b.w * (n % 200) as f64 / 199.0, b.y + b.h * (n / 200) as f64 / 199.0);
                if [&one, &other].iter().any(|t| t.m13() * x + t.m23() * y + t.m33() <= 1e-6) {
                    continue;
                }
                let (a, c) = (one.map(x, y), other.map(x, y));
                if a.0 >= f.x && a.1 >= f.y && a.0 <= f.right() && a.1 <= f.bottom() {
                    most = most.max(between(a, c) * TIMES as f64);
                }
            }
        }
        most
    }

    #[test]
    fn what_slides_goes_as_far_as_it_slides() {
        let b = Rect::new(-25.0, -25.0, 50.0, 50.0);
        let slides = |k: f64| Transform::from_translate(150.0 + 100.0 * k, 120.0);
        let Seen::Goes(far) = of_what_shows(&slides, b, frame()) else { panic!("in sight") };
        assert!((far - 100.0).abs() < 1e-6, "{far}");
        // Beside the frame, and going on beside it.
        let beside = |k: f64| Transform::from_translate(-600.0 + 300.0 * k, 120.0);
        assert_eq!(of_what_shows(&beside, b, frame()), Seen::Nothing);
        assert!(out_of_sight(&[beside(0.0), beside(0.5), beside(1.0)], b, frame()));
        // From one side of it to the other: in sight between two looks at it.
        let across = |k: f64| Transform::from_translate(-450.0 + 7200.0 * k, 120.0);
        assert_eq!(of_what_shows(&across, b, frame()), Seen::Untold);
        assert!(!out_of_sight(&[across(0.0), across(0.5), across(1.0)], b, frame()));
    }

    /// A floor that runs from under the camera to far off, which goes along over it.
    #[test]
    fn a_floors_corners_out_of_sight_do_not_count() {
        let floor = |k: f64| {
            let deep = 2000.0 - 5.0 * k;
            Transform::projective(400.0, 0.0, 0.0, -200.0, -60.0, -1.0, 200.0 * deep, 60.0 * deep + 20_000.0, deep)
        };
        // Ending before the camera, and going on behind it.
        for long in [1990.0, 3000.0] {
            let b = Rect::new(-500.0, 0.0, 1000.0, long);
            let (from, to) = (floor(0.0).map(-500.0, 1990.0), floor(1.0).map(-500.0, 1990.0));
            assert!(between(from, to) > 2000.0, "its near corner goes far");
            let Seen::Goes(far) = of_what_shows(&floor, b, frame()) else { panic!("in sight") };
            let truly = looked_at(&floor, b);
            assert!(far >= 0.95 * truly && far < 3.0 * truly && far < 40.0, "{far}, where {truly} is seen");
        }
    }

    /// Whatever it does, no less is told than what is seen of it goes.
    #[test]
    fn no_less_is_told_than_is_seen() {
        let mut state = 7u32;
        let mut dice = |from: f64, to: f64| {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            from + (to - from) * f64::from(state >> 8) / f64::from(1u32 << 24)
        };
        let mut told = 0;
        for _ in 0..150 {
            let b = Rect::new(-200.0, -120.0, 400.0, 240.0);
            // Turned about an axis across, moved and seen from 600 away.
            let (turn, turns, x, y, z) = (dice(-1.4, 1.4), dice(-0.3, 0.3), dice(-300.0, 700.0), dice(-200.0, 440.0), dice(-500.0, 2000.0));
            let (go, up, near) = (dice(-60.0, 60.0), dice(-60.0, 60.0), dice(-60.0, 60.0));
            let at = |k: f64| {
                let (sin, cos) = (turn + turns * k).sin_cos();
                let deep = 1.0 + (z + near * k) / 600.0;
                let to_middle = Transform::projective(1.0, 0.0, 0.0, 0.0, cos, sin / 600.0, x + go * k - 200.0, y + up * k - 120.0, deep);
                to_middle.then(&Transform::from_translate(200.0, 120.0))
            };
            match of_what_shows(&at, b, frame()) {
                Seen::Goes(far) => {
                    let truly = looked_at(&at, b);
                    assert!(far >= 0.9 * truly - 0.5, "{far}, where {truly} is seen");
                    told += 1;
                }
                Seen::Nothing => assert_eq!(looked_at(&at, b), 0.0),
                Seen::Untold => {}
            }
        }
        assert!(told > 60, "{told}");
    }

    /// Nor of a line, of which what is in the frame counts and not the hole in it: a ring
    /// that is far round about the frame does not go at all.
    #[test]
    fn a_line_goes_as_far_as_is_seen_of_the_line() {
        let ring = |points: usize| -> Vec<Point> { (0..points).map(|k| (k as f64 / (points - 1) as f64 * std::f64::consts::TAU).sin_cos()).map(|(y, x)| (110.0 * x, 110.0 * y)).collect() };
        let (line, close) = (vec![evenly(&ring(400))], ring(1500));
        let mut state = 11u32;
        let mut dice = |from: f64, to: f64| {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            from + (to - from) * f64::from(state >> 8) / f64::from(1u32 << 24)
        };
        let (mut told, mut unseen) = (0, 0);
        for _ in 0..200 {
            let (turn, turns, x, y, z) = (dice(-1.4, 1.4), dice(-0.3, 0.3), dice(-300.0, 700.0), dice(-200.0, 440.0), dice(-560.0, 900.0));
            let (go, up, near) = (dice(-60.0, 60.0), dice(-60.0, 60.0), dice(-60.0, 60.0));
            let at = |k: f64| {
                let (sin, cos) = (turn + turns * k).sin_cos();
                let deep = 1.0 + (z + near * k) / 600.0;
                let to_middle = Transform::projective(1.0, 0.0, 0.0, 0.0, cos, sin / 600.0, x + go * k - 200.0, y + up * k - 120.0, deep);
                to_middle.then(&Transform::from_translate(200.0, 120.0))
            };
            let planes: Vec<Plane> = (0..=8).map(|k| Plane::of(&at(f64::from(k) / 8.0))).collect();
            // The farthest any of many points of the ring goes while it is in the frame.
            const TIMES: usize = 64;
            let mut truly: f64 = 0.0;
            for k in 0..TIMES {
                let (one, other) = (at(k as f64 / TIMES as f64), at((k + 1) as f64 / TIMES as f64));
                for p in &close {
                    if [&one, &other].iter().any(|t| t.m13() * p.0 + t.m23() * p.1 + t.m33() <= 1e-6) {
                        continue;
                    }
                    let (a, c) = (one.map(p.0, p.1), other.map(p.0, p.1));
                    let f = frame();
                    if a.0 >= f.x && a.1 >= f.y && a.0 <= f.right() && a.1 <= f.bottom() {
                        truly = truly.max(between(a, c) * TIMES as f64);
                    }
                }
            }
            match of_a_line(&planes, &line, 1.5, 0.0, frame()).0 {
                Seen::Goes(far) => {
                    assert!(far >= 0.9 * truly - 0.5, "{far}, where {truly} is seen");
                    told += 1;
                }
                Seen::Nothing => {
                    assert_eq!(truly, 0.0);
                    unseen += 1;
                }
                Seen::Untold => {}
            }
        }
        assert!(told > 60 && unseen > 20, "{told}, and {unseen} out of sight");
        // The frame in the hole of it, and a layer that is blurred goes past so many times
        // the width of that.
        let large = |k: f64| Plane::of(&Transform::projective(9.0 + k, 0.0, 0.0, 0.0, 9.0 + k, 0.0, 200.0, 120.0, 1.0));
        assert_eq!(of_a_line(&[large(0.0), large(0.5), large(1.0)], &line, 1.5, 0.0, frame()).0, Seen::Nothing);
        let slides = |k: f64| Plane::of(&Transform::projective(2.0, 0.0, 0.0, 0.0, 2.0, 0.0, 100.0 + 80.0 * k, 120.0, 1.0));
        let (far, widths) = of_a_line(&[slides(0.0), slides(0.5), slides(1.0)], &line, 1.5, 10.0, frame());
        assert!(matches!(far, Seen::Goes(far) if (far - 80.0).abs() < 1e-6) && (widths - 4.0).abs() < 1e-6, "{far:?} {widths}");
        assert!(matches!(slides_by(&|k| slides(k).transform(), Rect::new(-110.0, -110.0, 220.0, 220.0), frame()), Some(by) if (by - 40.0).abs() < 1e-6));
    }
}
