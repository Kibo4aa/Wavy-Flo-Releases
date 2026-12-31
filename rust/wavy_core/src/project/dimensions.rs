//! Which curves are the dimensions of one value: a layer's own Anchor Point,
//! Position, Scale and Orientation, and the same of every transform stacked on
//! it ("Xform/<id>/PositionX"). What is one value is edited and keyed together,
//! unless its dimensions are separated; everything that asks so asks here, for
//! the layer's own and the stacked ones alike.

use crate::orientation;

use super::model::{slot, transform_curve, Layer, PROPERTY_COUNT};

/// A value of a transform that has dimensions. (Each rotation of a layer in depth is one of
/// its own, as After Effects has them.)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Whole {
    Anchor,
    Position,
    Scale,
    /// How a layer in depth stands turned: never flat, never separated (orientation.rs).
    Orientation,
}

/// One dimension of one of those.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Dimension {
    /// Which of the transforms stacked on the layer's own it is of; none: the layer's own.
    pub stacked: Option<usize>,
    pub whole: Whole,
    /// Which of its dimensions: X, Y, Z.
    pub at: usize,
}

/// Each of them: how a stacked transform's curves of it are called, before the dimension, and
/// where the layer's own are.
const WHOLES: [(Whole, &str, [usize; 3]); 4] = [
    (Whole::Anchor, "Anchor", [slot::ANCHOR_X, slot::ANCHOR_Y, slot::ANCHOR_Z]),
    (Whole::Position, "Position", [slot::POSITION_X, slot::POSITION_Y, slot::POSITION_Z]),
    (Whole::Scale, "Scale", [slot::SCALE_X, slot::SCALE_Y, slot::SCALE_Z]),
    (Whole::Orientation, "Orientation", orientation::SLOTS),
];

/// What places a layer: where it stands, how large it is, how it is turned and about what.
pub const PLACING: [usize; 15] = [
    slot::POSITION_X,
    slot::POSITION_Y,
    slot::POSITION_Z,
    slot::SCALE_X,
    slot::SCALE_Y,
    slot::SCALE_Z,
    slot::ORIENTATION_X,
    slot::ORIENTATION_Y,
    slot::ORIENTATION_Z,
    slot::ROTATION,
    slot::ROTATION_X,
    slot::ROTATION_Y,
    slot::ANCHOR_X,
    slot::ANCHOR_Y,
    slot::ANCHOR_Z,
];

/// "PositionX": which value, and which dimension of it.
fn part(name: &[u8]) -> Option<(Whole, usize)> {
    let (&axis, stem) = name.split_last()?;
    let at = [b'X', b'Y', b'Z'].iter().position(|&a| a == axis)?;
    WHOLES.iter().find(|w| w.1.as_bytes() == stem).map(|w| (w.0, at))
}

impl Layer {
    /// Which dimension of which value curve `index` is, if it is one.
    pub fn dimension(&self, index: usize) -> Option<Dimension> {
        if index < PROPERTY_COUNT {
            return WHOLES.iter().find_map(|&(whole, _, own)| own.iter().position(|&p| p == index).map(|at| Dimension { stacked: None, whole, at }));
        }
        let id = self.extra_curve_ids.get(index - PROPERTY_COUNT)?.as_bytes().strip_prefix(b"Xform/")?;
        let end = id.iter().rposition(|&b| b == b'/')?;
        let (whole, at) = part(&id[end + 1..])?;
        let stacked = self.additional_transforms.iter().position(|t| t.id.as_bytes() == &id[..end])?;
        Some(Dimension { stacked: Some(stacked), whole, at })
    }

    /// The curves of the value `d` is of, X, Y and Z: none for one a stacked transform lacks.
    pub fn dimension_curves(&self, d: Dimension) -> [Option<usize>; 3] {
        let &(_, name, own) = WHOLES.iter().find(|w| w.0 == d.whole).unwrap_or(&WHOLES[0]);
        let Some(stacked) = d.stacked else { return own.map(Some) };
        let Some(transform) = self.additional_transforms.get(stacked) else { return [None; 3] };
        ["X", "Y", "Z"].map(|axis| self.find_extra(&transform_curve(&transform.id, &format!("{name}{axis}"))))
    }

    /// Its switch Separate Dimensions. (Orientation has none: its angles are one turn.)
    pub fn separate_switch(&mut self, d: Dimension) -> Option<&mut bool> {
        Some(match (d.stacked, d.whole) {
            (_, Whole::Orientation) => return None,
            (None, Whole::Anchor) => &mut self.separate_anchor,
            (None, Whole::Position) => &mut self.separate_position,
            (None, Whole::Scale) => &mut self.separate_scale,
            (Some(k), whole) => {
                let transform = self.additional_transforms.get_mut(k)?;
                match whole {
                    Whole::Anchor => &mut transform.separate_anchor,
                    Whole::Position => &mut transform.separate_position,
                    _ => &mut transform.separate_scale,
                }
            }
        })
    }

    /// Whether the dimensions of the value `d` is of are separated; none where they cannot be.
    pub fn separated(&self, d: Dimension) -> Option<bool> {
        match (d.stacked, d.whole) {
            (_, Whole::Orientation) => None,
            (None, Whole::Anchor) => Some(self.separate_anchor),
            (None, Whole::Position) => Some(self.separate_position),
            (None, Whole::Scale) => Some(self.separate_scale),
            (Some(k), whole) => self.additional_transforms.get(k).map(|t| match whole {
                Whole::Anchor => t.separate_anchor,
                Whole::Position => t.separate_position,
                _ => t.separate_scale,
            }),
        }
    }

    /// The curves edited and keyed together with `index`, itself among them.
    pub fn dimensions_with(&self, index: usize) -> Vec<usize> {
        let Some(d) = self.dimension(index).filter(|&d| self.separated(d) != Some(true)) else {
            // (What an instance has of its own for an Orientation is one turn as well.)
            return orientation::curves(self, index).map_or_else(|| vec![index], |(angles, _)| angles.into_iter().flatten().collect());
        };
        // A flat layer has no depth, but what is turned in depth is turned as one.
        let count = if self.three_d || d.whole == Whole::Orientation { 3 } else { 2 };
        let together: Vec<usize> = self.dimension_curves(d).into_iter().take(count).flatten().collect();
        if together.contains(&index) {
            together
        } else {
            vec![index]
        }
    }

    /// The value curve `index` has at the layer's own frame `t` by its keys, before any
    /// expression: of an Orientation the angle its turn is at (orientation.rs), of any other
    /// what `Property::keyed_at` says; 0 for an index that names nothing.
    pub fn keyed_at(&self, index: usize, t: f64) -> f64 {
        let Some(p) = self.at(index) else { return 0.0 };
        if !p.keys.is_empty() {
            if let Some((curves, at)) = orientation::curves(self, index) {
                return orientation::keyed(curves.map(|c| c.and_then(|c| self.at(c))), t)[at];
            }
        }
        p.keyed_at(t)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::edit;
    use crate::project::{Scene, Wtf8};
    use std::sync::Arc;

    /// A stacked transform's dimensions are told by their curves as the layer's own are, go
    /// together until its own switch parts them, and Orientation is always one.
    #[test]
    fn a_stacked_transforms_dimensions_are_told_like_the_layers_own() {
        let mut scene = Scene { width: 1920, height: 1080, ..Scene::default() };
        edit::add_layer(&mut scene, "text", &Wtf8::new());
        let l = Arc::make_mut(&mut scene.layers[0]);
        l.three_d = true;
        let ids = [edit::add_additional_transform(l, ""), edit::add_additional_transform(l, "")];
        let of = |l: &Layer, k: usize, name: &str| l.find_extra(&transform_curve(&ids[k], name)).unwrap();

        assert_eq!(l.dimension(slot::SCALE_Y), Some(Dimension { stacked: None, whole: Whole::Scale, at: 1 }));
        assert_eq!(l.dimension(slot::ORIENTATION_Z), Some(Dimension { stacked: None, whole: Whole::Orientation, at: 2 }));
        assert_eq!((l.dimension(slot::ROTATION_X), l.dimension(slot::OPACITY)), (None, None));
        let second = of(l, 1, "PositionZ");
        assert_eq!(l.dimension(second), Some(Dimension { stacked: Some(1), whole: Whole::Position, at: 2 }));
        assert_eq!(l.dimension(of(l, 0, "RotationX")), None, "a rotation is a value of its own");

        let places = ["PositionX", "PositionY", "PositionZ"].map(|n| of(l, 1, n));
        assert_eq!(l.dimensions_with(second), places);
        assert_eq!(l.dimensions_with(of(l, 0, "Rotation")), [of(l, 0, "Rotation")]);
        // Only that of the second is parted.
        let d = l.dimension(second).unwrap();
        *l.separate_switch(d).unwrap() = true;
        assert!(l.additional_transforms[1].separate_position && !l.additional_transforms[0].separate_position && !l.separate_position);
        assert_eq!(l.separated(d), Some(true));
        assert_eq!(l.dimensions_with(second), [second]);
        assert_eq!(l.dimensions_with(of(l, 0, "PositionY")), ["PositionX", "PositionY", "PositionZ"].map(|n| of(l, 0, n)));

        // An Orientation cannot be parted; a flat layer has no third dimension of the rest.
        for (index, whole) in [(slot::ORIENTATION_Y, orientation::SLOTS), (of(l, 0, "OrientationZ"), ["OrientationX", "OrientationY", "OrientationZ"].map(|n| of(l, 0, n)))] {
            let d = l.dimension(index).unwrap();
            assert!(l.separated(d).is_none() && l.separate_switch(d).is_none());
            assert_eq!(l.dimensions_with(index), whole);
        }
        l.three_d = false;
        assert_eq!(l.dimensions_with(slot::POSITION_X), [slot::POSITION_X, slot::POSITION_Y]);
        assert_eq!(l.dimensions_with(slot::POSITION_Z), [slot::POSITION_Z]);
        assert_eq!(l.dimensions_with(of(l, 0, "ScaleX")), ["ScaleX", "ScaleY"].map(|n| of(l, 0, n)));
    }

    /// A stacked transform's Position keyed is keyed in all of its dimensions, as the layer's
    /// own is; parted, each by itself.
    #[test]
    fn a_stacked_position_is_keyed_as_one() {
        let mut scene = Scene { width: 1920, height: 1080, ..Scene::default() };
        edit::add_layer(&mut scene, "text", &Wtf8::new());
        let id = edit::add_additional_transform(Arc::make_mut(&mut scene.layers[0]), "");
        let [x, y] = ["PositionX", "PositionY"].map(|n| scene.layers[0].find_extra(&transform_curve(&id, n)).unwrap());
        let keys = |scene: &Scene| [x, y].map(|p| scene.layers[0].at(p).unwrap().keys.keys().iter().map(|k| (k.frame, k.value)).collect::<Vec<_>>());
        for (p, v) in [(x, 10.0), (y, 20.0)] {
            edit::set_property(&mut scene, 0, p, 0.0, v);
            edit::set_animated(&mut scene, 0, p, 0.0, v, true);
        }
        edit::set_property(&mut scene, 0, x, 30.0, 90.0);
        assert_eq!(keys(&scene), [vec![(0.0, 10.0), (30.0, 90.0)], vec![(0.0, 20.0), (30.0, 20.0)]]);
        Arc::make_mut(&mut scene.layers[0]).additional_transforms[0].separate_position = true;
        edit::set_property(&mut scene, 0, y, 45.0, 5.0);
        assert_eq!(keys(&scene), [vec![(0.0, 10.0), (30.0, 90.0)], vec![(0.0, 20.0), (30.0, 20.0), (45.0, 5.0)]]);
    }
}
