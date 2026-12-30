//! The added curves that are the parts of one value: a point's x, y and z, a
//! colour's red, green, blue and alpha, an added Transform's Position X, Y and Z.
//! They are keyed together, share a row in the Timeline, and an expression on
//! them is of the whole value -- `value` its numbers in order, and each part
//! taking its own of what the expression gives, as After Effects has it.

use super::text::Wtf8;
use super::{Layer, PROPERTY_COUNT};

/// The curves of one value, as the layer numbers its curves (after its own
/// properties), in the value's order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Parts {
    curves: [usize; 4],
    size: usize,
    /// Which of them was asked about.
    pub at: usize,
}

impl Parts {
    pub fn curves(&self) -> &[usize] {
        &self.curves[..self.size]
    }

    /// Whether they are a colour's.
    pub fn colour(&self) -> bool {
        self.size == 4
    }
}

const POINT: [&str; 3] = [".x", ".y", ".z"];
const COLOUR: [&str; 4] = [".r", ".g", ".b", ".a"];
/// An Expression Control's.
const CONTROL_POINT: [&str; 3] = ["/X", "/Y", "/Z"];
const CONTROL_COLOUR: [&str; 4] = ["/R", "/G", "/B", "/A"];

/// What the id of a part ends with, and the ends of the value's parts.
fn ends(id: &str) -> Option<(usize, &'static [&'static str])> {
    let sets: [&'static [&'static str]; 2] = if id.starts_with("Control/") { [&CONTROL_POINT, &CONTROL_COLOUR] } else { [&POINT, &COLOUR] };
    sets.into_iter().find_map(|set| set.iter().position(|end| id.ends_with(end)).map(|k| (k, set)))
}

/// The id a value goes by without its part's: "Fill/color" of "Fill/color.r".
pub fn stem(id: &str) -> Option<&str> {
    ends(id).map(|(k, set)| &id[..id.len() - set[k].len()])
}

/// The value that curve `index` of layer `l` is a part of; none for one of the
/// layer's own properties, or a curve that is a value of its own. A colour has
/// all four of its parts, a point at least two.
pub fn of(l: &Layer, index: usize) -> Option<Parts> {
    let id = l.extra_curve_ids.get(index.checked_sub(PROPERTY_COUNT)?)?.to_str();
    let (k, set) = ends(&id)?;
    let stem = &id[..id.len() - set[k].len()];
    let mut parts = Parts { curves: [0; 4], size: 0, at: 0 };
    for (n, end) in set.iter().enumerate() {
        let Some(curve) = (if n == k { Some(index) } else { l.find_extra(&Wtf8::from(format!("{stem}{end}"))) }) else { continue };
        if n == k {
            parts.at = parts.size;
        }
        parts.curves[parts.size] = curve;
        parts.size += 1;
    }
    (parts.size == set.len() || (set.len() == 3 && parts.size == 2)).then_some(parts)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_parts_of_a_value_find_each_other() {
        let mut l = Layer::new();
        let at = |l: &mut Layer, id: &str| l.add_extra(&Wtf8::from(id), 0.0);
        let g = at(&mut l, "Fill/color.g");
        let y = at(&mut l, "Lens Flare/center.y");
        let r = at(&mut l, "Fill/color.r");
        let x = at(&mut l, "Lens Flare/center.x");
        let alone = at(&mut l, "Glow/radius");
        let lone = at(&mut l, "Tint/amount.x");
        let cx = at(&mut l, "Control/ab12/X");
        let cy = at(&mut l, "Control/ab12/Y");
        let p = of(&l, y).expect("a point");
        assert_eq!((p.curves(), p.at, p.colour()), (&[x, y][..], 1, false));
        assert_eq!(of(&l, cx).map(|p| p.curves().to_vec()), Some(vec![cx, cy]));
        assert_eq!(of(&l, r), None, "not all of a colour's");
        let b = at(&mut l, "Fill/color.b");
        let a = at(&mut l, "Fill/color.a");
        assert_eq!(of(&l, b).map(|p| (p.curves().to_vec(), p.at)), Some((vec![r, g, b, a], 2)));
        assert_eq!((of(&l, alone), of(&l, lone), of(&l, 0)), (None, None, None));
        assert_eq!(stem("Fill/color.a"), Some("Fill/color"));
        assert_eq!(stem("Glow/radius"), None);
    }
}
