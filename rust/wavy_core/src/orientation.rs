//! Orientation (After Effects'): how a layer in depth stands turned, before the
//! turns it makes by its X, Y and Z Rotation. Its three angles are one value,
//! and between two keys the layer does not go through what lies between their
//! numbers: it turns about one axis, the shortest way there -- from 350° to 10°
//! through nought, never a whole time around. Rotation is for spinning,
//! Orientation for pointing.
//!
//! The turn is about X last: it stands outside of the one about Y, and that
//! outside of the one about Z; and all of it outside of the rotations.
//!
//! What is read of an angle is always once around, from 0 up to 360. The
//! numbers its keys hold go on from one another as the layer does -- 350, 370
//! -- so that their curve in the Graph Editor is the way it goes, and its
//! handles are measured along that (`written`, `settle`). Files may have them
//! either way: the layer goes the same.

use std::sync::Arc;

use crate::keys::{self, msvc_sort, Ease, Key};
use crate::project::matrix::Matrix4;
use crate::project::{slot, KeyList, Layer, Property, Scene, Wtf8, PROPERTY_COUNT};

/// The layer's own, among its properties.
pub const SLOTS: [usize; 3] = [slot::ORIENTATION_X, slot::ORIENTATION_Y, slot::ORIENTATION_Z];

/// The three curves of the Orientation that curve `index` is an angle of -- the layer's own, a
/// stacked transform's, or what an instance has of its own for either of a template's layer;
/// none for one that is not there -- and which of them it is.
pub fn curves(l: &Layer, index: usize) -> Option<([Option<usize>; 3], usize)> {
    if index < PROPERTY_COUNT {
        return SLOTS.iter().position(|&p| p == index).map(|at| (SLOTS.map(Some), at));
    }
    // (Asked of every keyed curve at every frame: what it is called tells the most apart.)
    let id = l.extra_curve_ids.get(index - PROPERTY_COUNT)?;
    let (last, name) = id.as_bytes().split_last()?;
    let ends = if name.ends_with(b"/Orientation") {
        // "Xform/<id>/OrientationX", or that in an instance's "Essential/<control>/x:".
        let own = name.starts_with(b"Xform/") || (name.starts_with(b"Essential/") && name.windows(9).any(|w| w == b"/x:Xform/"));
        own.then_some(*b"XYZ")?
    } else {
        // An instance's for a layer's own: "Essential/<control>/p:80", 81 and 82.
        const { assert!(slot::ORIENTATION_X == 80) };
        (name.starts_with(b"Essential/") && name.ends_with(b"/p:8")).then_some(*b"012")?
    };
    let at = ends.iter().position(|end| end == last)?;
    let name = id.to_str();
    let stem = &name[..name.len() - 1];
    Some((ends.map(|end| l.find_extra(&Wtf8::from(format!("{stem}{}", char::from(end))))), at))
}

/// Whether curve `index` is an angle of an Orientation.
pub fn is_angle(l: &Layer, index: usize) -> bool {
    curves(l, index).is_some()
}

/// An angle as Orientation has them: once around and no more, from 0 up to 360.
pub fn wrapped(angle: f64) -> f64 {
    let once = angle.rem_euclid(360.0);
    // (What is a hair short of the whole way round is no way at all.)
    if once > 360.0 - 1e-9 {
        0.0
    } else {
        once
    }
}

/// From the one angle to the other the shorter way.
pub fn shortest(from: f64, to: f64) -> f64 {
    let way = (to - from).rem_euclid(360.0);
    if way > 180.0 {
        way - 360.0
    } else {
        way
    }
}

/// `v`, whole times around away from where it was, so that it is within half of one of `near`.
fn beside(v: f64, near: f64) -> f64 {
    v + 360.0 * ((near - v) / 360.0).round_ties_even()
}

/// The number curve `index` is given for the value `v` at the layer's own frame `t`: of those
/// that are the same angle of an Orientation, the one nearest to where its keys are then. For
/// any other curve `v` as it is.
pub fn written(l: &Layer, index: usize, t: f64, v: f64) -> f64 {
    let Some(p) = l.at(index).filter(|_| is_angle(l, index)) else { return v };
    let v = wrapped(v);
    if p.keys.is_empty() {
        v
    } else {
        beside(v, p.keyed_at(t))
    }
}

/// The keys of the Orientation that curve `index` is an angle of made to go on from one another
/// again, none more than half around from the one before it -- after some were taken away,
/// moved or put among them; the layer goes as it did. Nothing for any other curve.
pub fn settle(l: &mut Arc<Layer>, index: usize) {
    let Some((curves, _)) = curves(l, index) else { return };
    for c in curves.into_iter().flatten() {
        let Some(p) = l.at(c) else { continue };
        if p.keys.is_empty() {
            let once = wrapped(p.base);
            if once != p.base {
                if let Some(p) = Arc::make_mut(l).at_mut(c) {
                    p.base = once;
                }
            }
        } else if let Some(keys) = going_on(p.keys.keys()) {
            if let Some(p) = Arc::make_mut(l).at_mut(c) {
                p.keys = KeyList::from_keys(&keys);
            }
        }
    }
}

/// A key put at the layer's own frame `t`, between two others, on each curve of the Orientation
/// that curve `index` is an angle of, the layer turning as it did: at what it has there -- which
/// is not on each of its curves by itself where it turns about more than one axis -- and with the
/// moves to it and from it eased as those parts of the whole move were. Whether it could be.
pub fn split(l: &mut Layer, index: usize, t: f64) -> bool {
    let Some((curves, _)) = curves(l, index) else { return false };
    let [Some(x), Some(y), Some(z)] = curves else { return false };
    let all = [x, y, z];
    let lists: Vec<&[Key]> = all.iter().map(|&c| l.at(c).map_or(&[][..], |p| p.keys.keys())).collect();
    let Some(k) = lists[0].windows(2).position(|pair| pair[0].frame < t && t < pair[1].frame) else { return false };
    if lists.iter().any(|keys| keys.len() != lists[0].len() || keys.iter().zip(lists[0]).any(|(a, b)| (a.frame - b.frame).abs() > 1e-3)) {
        return false;
    }
    let (from, to) = ([0, 1, 2].map(|d| lists[d][k]), [0, 1, 2].map(|d| lists[d][k + 1]));
    let there = keyed(all.map(|c| l.at(c)), t);
    let lead = farthest([0, 1, 2].map(|d| shortest(from[d].value, to[d].value).abs()));
    // The two halves of the move of the angle that goes the farthest: how each eases.
    let mut halves = KeyList::from_keys(&[from[lead], to[lead]]);
    let mut made = -1;
    halves.edit(|list| made = keys::split_segment(list, 0, t));
    let &[first, middle, last] = halves.keys() else { return false };
    let eased = |a: Key, b: Key| {
        let gone = b.value - a.value;
        let share = |v: f64| if gone.abs() > 1e-9 { v / gone } else { 0.0 };
        [a.curve[0], share(a.curve[1]), a.curve[2], share(a.curve[3])]
    };
    let (into, out_of) = (eased(first, middle), eased(middle, last));
    for d in 0..3 {
        let value = beside(there[d], from[d].value);
        let drawn = |key: Key, [x0, y0, x1, y1]: [f64; 4], gone: f64| Key { curve: [x0, y0 * gone, x1, y1 * gone], custom: true, absolute: true, ease: Ease::CUSTOM, has_norm_curve: false, norm_curve: [0.0; 2], ..key };
        let Some(p) = l.at_mut(all[d]) else { continue };
        p.keys.edit(|list| {
            list.keys_mut()[k] = drawn(from[d], into, value - from[d].value);
            list.insert(k + 1, drawn(Key { frame: t, value, ..Key::default() }, out_of, to[d].value - value));
        });
        if let Some(keys) = going_on(p.keys.keys()) {
            p.keys = KeyList::from_keys(&keys);
        }
    }
    true
}

/// How far apart two Orientations stand: the degrees of the one turn from the one to the other.
pub fn apart(a: [f64; 3], b: [f64; 3]) -> f64 {
    2.0 * Turn::of(a).back().around(Turn::of(b)).cos.abs().min(1.0).acos().to_degrees()
}

/// Which of the angles has the farthest to go: the first of those that have it as far.
fn farthest(far: [f64; 3]) -> usize {
    (1..3).fold(0, |lead, d| if far[d] > far[lead] { d } else { lead })
}

/// Every Orientation of the Main settled: for after a change of any kind. A layer that has none
/// to settle is left as it is, not even copied.
pub fn settle_all(scene: &mut Scene) {
    for l in &mut scene.layers {
        settle(l, slot::ORIENTATION_X);
        for index in PROPERTY_COUNT..PROPERTY_COUNT + l.extra_curves.len() {
            // Once for its three, of which not all need be there.
            let first = curves(l, index).is_some_and(|(all, at)| all[..at].iter().all(Option::is_none));
            if first {
                settle(l, index);
            }
        }
    }
}

/// `keys` going on from one another, the first of them once around; none: they do, or are not
/// in order while they are dragged.
fn going_on(keys: &[Key]) -> Option<Vec<Key>> {
    if keys.windows(2).any(|pair| pair[1].frame < pair[0].frame) {
        return None;
    }
    let mut made = keys.to_vec();
    for i in 0..keys.len() {
        let Some(before) = i.checked_sub(1) else {
            made[0].value -= 360.0 * (keys[0].value / 360.0).floor();
            continue;
        };
        made[i].value = beside(keys[i].value, made[before].value);
        // The handles of the move between them keep its shape.
        let (was, now) = (keys[i].value - keys[before].value, made[i].value - made[before].value);
        let a = &mut made[before];
        if a.custom && a.absolute && (now - was).abs() > 1.0 {
            a.curve[1] *= now / was;
            a.curve[3] *= now / was;
        }
    }
    keys.iter().zip(&made).any(|(was, now)| was.value != now.value).then_some(made)
}

/// `place` turned as an Orientation of these angles stands. One at rest leaves it as it is, to
/// the last bit.
pub fn turn(place: &mut Matrix4, angles: [f64; 3]) {
    let [x, y, z] = angles;
    // (By nought `rotate` does nothing.)
    place.rotate(x as f32, 1.0, 0.0, 0.0);
    place.rotate(y as f32, 0.0, 1.0, 0.0);
    place.rotate(z as f32, 0.0, 0.0, 1.0);
}

/// A turn about some axis: the axis, as long as the sine of half the turn, and that half's cosine.
#[derive(Clone, Copy, Debug)]
struct Turn {
    axis: [f64; 3],
    cos: f64,
}

impl Turn {
    fn about(axis: usize, degrees: f64) -> Turn {
        let (sin, cos) = (degrees.to_radians() * 0.5).sin_cos();
        let mut way = [0.0; 3];
        way[axis] = sin;
        Turn { axis: way, cos }
    }

    /// That of an Orientation.
    fn of([x, y, z]: [f64; 3]) -> Turn {
        Turn::about(0, x).around(Turn::about(1, y).around(Turn::about(2, z)))
    }

    /// This one outside of `inner`.
    fn around(self, inner: Turn) -> Turn {
        let (a, b) = (self.axis, inner.axis);
        let cross = [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]];
        Turn {
            axis: [0, 1, 2].map(|k| self.cos * b[k] + inner.cos * a[k] + cross[k]),
            cos: self.cos * inner.cos - (a[0] * b[0] + a[1] * b[1] + a[2] * b[2]),
        }
    }

    fn back(self) -> Turn {
        Turn { axis: self.axis.map(|v| -v), cos: self.cos }
    }

    /// The angles of the Orientation that stands so, of the two ways to write it the one nearer
    /// `near`.
    fn angles(self, near: [f64; 3]) -> [f64; 3] {
        let ([a, b, c], w) = (self.axis, self.cos);
        // What it makes of the three axes, as far as it is needed.
        let (r00, r01, r02) = (1.0 - 2.0 * (b * b + c * c), 2.0 * (a * b - w * c), 2.0 * (a * c + w * b));
        let (r12, r22) = (2.0 * (b * c - w * a), 1.0 - 2.0 * (a * a + b * b));
        let flat = r00.hypot(r01);
        if flat > 1e-9 {
            let one = [(-r12).atan2(r22), r02.atan2(flat), (-r01).atan2(r00)].map(f64::to_degrees);
            let other = [one[0] + 180.0, 180.0 - one[1], one[2] + 180.0];
            let away = |angles: [f64; 3]| (0..3).map(|k| shortest(near[k], angles[k]).abs()).sum::<f64>();
            return if away(other) < away(one) { other } else { one }.map(wrapped);
        }
        // Turned a quarter about Y, those about X and Z are about the same axis: Z stays where it
        // is, X takes the rest.
        let (r10, r11) = (2.0 * (a * b + w * c), 1.0 - 2.0 * (a * a + c * c));
        let both = r10.atan2(r11).to_degrees();
        if r02 > 0.0 { [both - near[2], 90.0, near[2]] } else { [near[2] - both, 270.0, near[2]] }.map(wrapped)
    }
}

/// Where an Orientation is on its way from `a` to `b`, `share` of it gone: past either end, on
/// the same way. Half around exactly it goes as their numbers do.
pub fn between(a: [f64; 3], b: [f64; 3], share: f64) -> [f64; 3] {
    let from = Turn::of(a);
    let mut way = from.back().around(Turn::of(b));
    if way.cos < -1e-9 {
        // The same place, the other way round: the shorter.
        way = Turn { axis: way.axis.map(|v| -v), cos: -way.cos };
    }
    let sin = way.axis.iter().map(|v| v * v).sum::<f64>().sqrt();
    if sin < 1e-12 {
        return a.map(wrapped);
    }
    let (part, cos) = (sin.atan2(way.cos) * share).sin_cos();
    let gone = Turn { axis: way.axis.map(|v| v / sin * part), cos };
    from.around(gone).angles([0, 1, 2].map(|k| a[k] + shortest(a[k], b[k]) * share))
}

/// The angles an Orientation has at `t` by the keys of its three curves (none: one that is not
/// there, nought), each once around: on a key that key's own, and between two of them on the
/// shortest way from the one to the other, as far as they ease. Where its curves do not have
/// their keys at the same frames each goes by itself; one without any stands still.
pub fn keyed(of: [Option<&Property>; 3], t: f64) -> [f64; 3] {
    let each = || of.map(|p| p.map_or(0.0, |p| wrapped(p.keyed_at(t))));
    let lists = of.map(|p| p.map_or(&[][..], |p| p.keys.keys()));
    let Some(frames) = lists.into_iter().find(|keys| keys.len() > 1) else { return each() };
    let together = |keys: &[Key]| keys.is_empty() || (keys.len() == frames.len() && keys.iter().zip(frames).all(|(k, f)| (k.frame - f.frame).abs() < 1e-3));
    if !lists.iter().all(|keys| together(keys)) {
        return each();
    }
    if frames.windows(2).all(|pair| pair[0].frame <= pair[1].frame) {
        return along(of, lists, frames, t);
    }
    // Dragged past one another, until the pointer lets go of them.
    let sorted = lists.map(|keys| {
        let mut keys = keys.to_vec();
        msvc_sort(&mut keys, &|a: &Key, b: &Key| a.frame < b.frame);
        keys
    });
    let frames = sorted.iter().find(|keys| keys.len() > 1).map_or(&[][..], |keys| &keys[..]);
    along(of, [&sorted[0], &sorted[1], &sorted[2]], frames, t)
}

/// [`keyed`], the keys `lists` in order and at the same frames, those of `frames`.
fn along(of: [Option<&Property>; 3], lists: [&[Key]; 3], frames: &[Key], t: f64) -> [f64; 3] {
    let on = |k: usize| [0, 1, 2].map(|d| lists[d].get(k).map_or(of[d].map_or(0.0, |p| p.base), |key| key.value));
    let next = match frames.iter().position(|key| t <= key.frame) {
        None => return on(frames.len() - 1).map(wrapped),
        Some(k) if k == 0 || t == frames[k].frame => return on(k).map(wrapped),
        Some(k) => k,
    };
    let (a, b) = (on(next - 1), on(next));
    // How far it is: as the angle that has the farthest to go has it, by its own keys.
    let far = [0, 1, 2].map(|d| if lists[d].is_empty() { 0.0 } else { shortest(a[d], b[d]).abs() });
    let lead = farthest(far);
    if !(far[lead] > 1e-9) {
        return a.map(wrapped);
    }
    let share = (keys::value(&lists[lead][next - 1..=next], a[lead], t) - a[lead]) / (b[lead] - a[lead]);
    if share == 0.0 {
        a.map(wrapped)
    } else {
        between(a, b, share)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keys::{ease_by_name, KIND_HOLD};
    use crate::project::KeyList;

    fn close(a: [f64; 3], b: [f64; 3]) -> bool {
        (0..3).all(|k| shortest(a[k], b[k]).abs() < 1e-6)
    }

    fn property(keys: &[(f64, f64)], ease: Ease) -> Property {
        let keys: Vec<Key> = keys.iter().map(|&(frame, value)| Key { frame, value, ease, ..Key::default() }).collect();
        Property { keys: KeyList::from_keys(&keys), ..Property::default() }
    }

    /// The three of an Orientation keyed at `frames` with `values`.
    fn orientation(keys: &[(f64, [f64; 3])], ease: Ease) -> [Property; 3] {
        [0, 1, 2].map(|d| property(&keys.iter().map(|&(f, v)| (f, v[d])).collect::<Vec<_>>(), ease))
    }

    fn at(of: &[Property; 3], t: f64) -> [f64; 3] {
        keyed([Some(&of[0]), Some(&of[1]), Some(&of[2])], t)
    }

    /// What stands at `p`, turned so.
    fn stands(angles: [f64; 3], p: [f32; 3]) -> [f32; 3] {
        let mut m = Matrix4::identity();
        turn(&mut m, angles);
        m.map(p)
    }

    /// The turn that is made of the angles is the one the layer is drawn with: X outside of Y,
    /// and Y outside of Z; and read back they are the same angles.
    #[test]
    fn angles_and_the_turn_they_make_agree() {
        for angles in [[0.0, 0.0, 0.0], [30.0, 0.0, 0.0], [0.0, 200.0, 0.0], [12.0, 34.0, 56.0], [350.0, 80.0, 190.0], [10.0, 120.0, 300.0]] {
            let q = Turn::of(angles);
            assert!(close(q.angles(angles), angles), "{angles:?} read back as {:?}", q.angles(angles));
            for p in [[1.0f32, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]] {
                // q p q^-1.
                let whole = q.around(Turn { axis: p.map(f64::from), cos: 0.0 }).around(q.back());
                let drawn = stands(angles, p);
                assert!((0..3).all(|k| (whole.axis[k] - f64::from(drawn[k])).abs() < 1e-5), "{angles:?}: {:?} {drawn:?}", whole.axis);
            }
        }
        // X and Z about the same axis: the same turn all the same.
        for angles in [[20.0, 90.0, 30.0], [20.0, 270.0, 30.0]] {
            let read = Turn::of(angles).angles([0.0, 0.0, 70.0]);
            assert!((read[2] - 70.0).abs() < 1e-9);
            for p in [[1.0f32, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]] {
                let (a, b) = (stands(angles, p), stands(read, p));
                assert!((0..3).all(|k| (a[k] - b[k]).abs() < 1e-5), "{angles:?} and {read:?}");
            }
        }
        // At rest nothing is touched.
        let mut m = Matrix4::identity();
        m.translate(1.0, 2.0, 3.0);
        let was = m;
        turn(&mut m, [0.0; 3]);
        assert_eq!(m, was);
    }

    /// From 350° to 10° through nought, and never more than half around; on its keys, before the
    /// first and after the last exactly what they say.
    #[test]
    fn it_goes_the_shortest_way() {
        let o = orientation(&[(0.0, [0.0, 350.0, 0.0]), (20.0, [0.0, 10.0, 0.0])], Ease::LINEAR);
        for (t, y) in [(-5.0, 350.0), (0.0, 350.0), (5.0, 355.0), (10.0, 0.0), (15.0, 5.0), (20.0, 10.0), (99.0, 10.0)] {
            let now = at(&o, t);
            assert!(close(now, [0.0, y, 0.0]), "{t}: {now:?}");
            assert!(now.iter().all(|a| (0.0..360.0).contains(a)), "once around and no more: {now:?}");
        }
        assert_eq!((at(&o, 0.0), at(&o, 20.0)), ([0.0, 350.0, 0.0], [0.0, 10.0, 0.0]));
        // A whole time around is no way at all; past a quarter it keeps its own angle.
        let still = orientation(&[(0.0, [0.0; 3]), (20.0, [0.0, 360.0, 0.0])], Ease::LINEAR);
        assert_eq!(at(&still, 7.0), [0.0; 3]);
        let far = orientation(&[(0.0, [0.0; 3]), (17.0, [0.0, 170.0, 0.0])], Ease::LINEAR);
        assert!(close(at(&far, 12.0), [0.0, 120.0, 0.0]), "{:?}", at(&far, 12.0));
        // One that only X is keyed of goes the same way.
        let x = property(&[(0.0, 340.0), (10.0, 20.0)], Ease::LINEAR);
        let (y, z) = (Property::with_base(0.0), Property::with_base(0.0));
        assert!(close(keyed([Some(&x), Some(&y), Some(&z)], 5.0), [0.0; 3]));
        assert!(close(keyed([Some(&x), None, None], 2.5), [350.0, 0.0, 0.0]));
    }

    /// Half around it goes as the numbers do, there and back.
    #[test]
    fn half_around_goes_as_the_numbers_do() {
        for d in 0..3 {
            let turned = |v: f64| {
                let mut angles = [0.0; 3];
                angles[d] = v;
                angles
            };
            for (from, to, half) in [(0.0, 180.0, 90.0), (180.0, 0.0, 90.0), (180.0, 360.0, 270.0), (270.0, 450.0, 0.0), (270.0, 90.0, 180.0), (20.0, 200.0, 110.0), (200.0, 380.0, 290.0)] {
                let now = between(turned(from), turned(to), 0.5);
                assert!(shortest(half, now[d]).abs() < 1e-6 || (d == 1 && standing_alike(now, turned(half))), "{d}: from {from} to {to} by way of {now:?}");
            }
        }
    }

    /// A key put between two others changes nothing of how it turns, about however many axes and
    /// however it eases -- also when the angle that goes the farthest is another one then.
    #[test]
    fn a_key_put_between_leaves_the_turn_as_it_is() {
        let drawn = |c: [f64; 4]| Key { custom: true, absolute: true, ease: Ease::CUSTOM, curve: c, ..Key::default() };
        for (a, b) in [([0.0, 350.0, 0.0], [0.0, 10.0, 0.0]), ([20.0, 40.0, 310.0], [200.0, 330.0, 75.0]), ([0.0, 0.0, 0.0], [80.0, 90.0, 10.0])] {
            for ease in [Key { ease: Ease::LINEAR, ..Key::default() }, Key { ease: ease_by_name("easeInOut"), ..Key::default() }, drawn([0.3, 5.0, 0.4, -2.0])] {
                let mut l = Layer { three_d: true, ..Layer::default() };
                for (d, p) in SLOTS.into_iter().enumerate() {
                    l.p[p].keys = KeyList::from_keys(&[Key { frame: 10.0, value: a[d], ..ease }, Key { frame: 50.0, value: a[d] + shortest(a[d], b[d]), ..Key::default() }]);
                }
                let seen = |l: &Layer| (0..60).map(|t| SLOTS.map(|p| l.keyed_at(p, f64::from(t)))).collect::<Vec<_>>();
                let was = seen(&l);
                assert!(!split(&mut l, slot::ORIENTATION_Y, 5.0) && !split(&mut l, slot::ORIENTATION_Y, 50.0) && !split(&mut l, slot::ROTATION, 30.0));
                for t in [22.0, 30.0, 41.0] {
                    assert!(split(&mut l, slot::ORIENTATION_Y, t));
                }
                assert!(SLOTS.iter().all(|&p| l.p[p].keys.len() == 5));
                for (t, (now, was)) in seen(&l).into_iter().zip(was).enumerate() {
                    assert!(apart(now, was) < 0.02, "{a:?} to {b:?} at {t}: {now:?}, not {was:?}");
                }
                let same = l.clone();
                let mut l = Arc::new(l);
                settle(&mut l, slot::ORIENTATION_X);
                assert!(SLOTS.iter().all(|&p| l.p[p].keys.keys() == same.p[p].keys.keys()), "its keys go on from one another already");
            }
        }
    }

    fn standing_alike(a: [f64; 3], b: [f64; 3]) -> bool {
        [[1.0f32, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]].iter().all(|&p| (0..3).all(|k| (stands(a, p)[k] - stands(b, p)[k]).abs() < 1e-5))
    }

    /// The numbers of the keys go on from one another -- each new one, and all of them again when
    /// they have been changed about -- and nothing that is seen of it goes otherwise.
    #[test]
    fn keys_go_on_from_one_another() {
        let mut l = Layer { three_d: true, ..Layer::default() };
        let drawn = Key { frame: 0.0, value: 350.0, custom: true, absolute: true, curve: [0.4, -34.0, 0.6, 68.0], ..Key::default() };
        let held = |frame: f64, value: f64| Key { frame, value, ..Key::default() };
        // As a file might have them: from 350 to 10, with handles a tenth and a fifth of the way.
        l.p[slot::ORIENTATION_Y].keys = KeyList::from_keys(&[drawn, held(20.0, 10.0), held(30.0, 200.0), held(40.0, 20.0)]);
        for p in [slot::ORIENTATION_X, slot::ORIENTATION_Z] {
            l.p[p].keys = KeyList::from_keys(&[drawn, held(20.0, 10.0), held(30.0, 200.0), held(40.0, 20.0)].map(|k| Key { value: 0.0, curve: [0.4, 0.0, 0.6, 0.0], ..k }));
        }
        let mut l = Arc::new(l);
        let seen = |l: &Layer| (0..45).map(|t| SLOTS.map(|p| l.keyed_at(p, f64::from(t)))).collect::<Vec<_>>();
        let was = seen(&l);
        settle(&mut l, slot::ORIENTATION_X);
        let keys = l.p[slot::ORIENTATION_Y].keys.keys().to_vec();
        assert_eq!(keys.iter().map(|k| k.value).collect::<Vec<_>>(), [350.0, 370.0, 200.0, 20.0]);
        assert!((keys[0].curve[1] - 2.0).abs() < 1e-9 && (keys[0].curve[3] + 4.0).abs() < 1e-9, "{:?}", keys[0].curve);
        assert!(seen(&l).iter().zip(&was).all(|(a, b)| close(*a, *b)));
        // Again: nothing to do, the layer is not even copied.
        let same = l.clone();
        settle(&mut l, slot::ORIENTATION_Z);
        assert!(Arc::ptr_eq(&l, &same));

        // A new number is written beside those there; without keys, once around.
        assert_eq!([15.0, 375.0, 355.0, 190.0].map(|v| written(&l, slot::ORIENTATION_Y, 20.0, v)), [375.0, 375.0, 355.0, 190.0]);
        assert_eq!((written(&l, slot::ROTATION_Y, 0.0, 700.0), written(&Layer::default(), slot::ORIENTATION_Y, 0.0, 700.0)), (700.0, 340.0));
        let mut still = Arc::new(Layer { three_d: true, ..Layer::default() });
        Arc::make_mut(&mut still).p[slot::ORIENTATION_Y].base = -90.0;
        settle(&mut still, slot::ORIENTATION_Y);
        assert_eq!(still.p[slot::ORIENTATION_Y].base, 270.0);
    }

    /// About one axis, as evenly as its keys ease, and on past them where an ease goes too far.
    #[test]
    fn it_turns_about_one_axis_as_its_keys_ease() {
        let (a, b) = ([20.0, 40.0, 310.0], [200.0, 330.0, 75.0]);
        let whole = apart(a, b);
        assert!(whole > 20.0 && whole <= 180.0);
        for share in [0.1, 0.25, 0.5, 0.8] {
            let now = between(a, b, share);
            assert!((apart(a, now) - whole * share).abs() < 1e-4 && (apart(now, b) - whole * (1.0 - share)).abs() < 1e-4, "{share}: {now:?}");
        }
        assert!((apart(b, between(a, b, 1.1)) - whole * 0.1).abs() < 1e-4, "past the end");

        for name in ["easeInOut", "easeOut", "easeOutBack"] {
            let ease = ease_by_name(name);
            let o = orientation(&[(0.0, a), (30.0, b)], ease);
            let share = keys::eased(12.0 / 30.0, &Key { frame: 0.0, ease, ..Key::default() });
            assert!(close(at(&o, 12.0), between(a, b, share)), "{name}: {:?}, not {share} of the way", at(&o, 12.0));
        }
        let held = orientation(&[(0.0, a), (30.0, b)], Ease { kind: KIND_HOLD, name: 0 });
        assert_eq!((at(&held, 29.9), at(&held, 30.0)), (a, b));
    }

    /// Keys at frames of their own: each angle by itself. Keys dragged past one another: as they
    /// are once they are let go.
    #[test]
    fn keys_apart_and_keys_out_of_order() {
        let mut o = orientation(&[(0.0, [350.0, 0.0, 0.0]), (20.0, [10.0, 0.0, 90.0])], Ease::LINEAR);
        o[2] = property(&[(0.0, 0.0), (30.0, 90.0)], Ease::LINEAR);
        assert_eq!(at(&o, 10.0), [180.0, 0.0, 30.0]);

        let keys = [(0.0, [0.0, 10.0, 0.0]), (10.0, [80.0, 0.0, 30.0]), (20.0, [340.0, 50.0, 0.0])];
        let sorted = orientation(&keys, Ease::LINEAR);
        let dragged = orientation(&[keys[1], keys[0], keys[2]], Ease::LINEAR);
        for t in [-1.0, 0.0, 4.0, 10.0, 16.0, 20.0, 25.0] {
            assert_eq!(at(&sorted, t), at(&dragged, t), "{t}");
        }
    }
}
