//! Layer > Reach Chain (engine.cpp's Reach Chain, `reachChainTurn`): limbs
//! that reach for a target -- two-bone inverse kinematics. The upper limb
//! keeps what the chain is made of in its `reach` setting; the three turns
//! come from the `reach()` an expression on each limb's Rotation asks.

use super::frame::Frames;
use super::transform::Transform;
use super::{slot, Json, Layer, Object, Scene};

/// The chain a layer is in: the layers' places in the scene, and which limb
/// the layer asked about is (0 the upper limb, 1 the lower, 2 the end).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Chain {
    pub upper: usize,
    pub lower: usize,
    pub end: Option<usize>,
    pub target: usize,
    pub place: usize,
}

/// A layer's `reach` setting, if it has one that says anything.
pub fn reach_of(l: &Layer) -> Option<&Object> {
    l.extra.get("reach").and_then(Json::as_object).filter(|o| !o.is_empty())
}

fn index_of(scene: &Scene, id: &super::Wtf8) -> Option<usize> {
    if id.is_empty() {
        None
    } else {
        scene.layers.iter().position(|l| l.id == *id)
    }
}

fn index_named(scene: &Scene, id: &str) -> Option<usize> {
    if id.is_empty() {
        None
    } else {
        scene.layers.iter().position(|l| l.id.to_str() == id)
    }
}

/// reachChainOf: the whole chain `li` is in, and its place there; None where
/// it is in none.
pub fn chain_of(scene: &Scene, li: usize) -> Option<Chain> {
    let l = scene.layers.get(li)?;
    let (upper, place) = if reach_of(l).is_some() {
        (li, 0)
    } else if let Some(parent) = index_of(scene, &l.parent_id) {
        let p = &scene.layers[parent];
        if reach_of(p).is_some_and(|r| r.text("lower") == l.id) {
            (parent, 1)
        } else if let Some(grand) = index_of(scene, &p.parent_id) {
            let g = &scene.layers[grand];
            if reach_of(g).is_some_and(|r| r.text("lower") == p.id && r.text("end") == l.id) {
                (grand, 2)
            } else {
                return None;
            }
        } else {
            return None;
        }
    } else {
        return None;
    };
    let reach = reach_of(&scene.layers[upper])?;
    let lower = index_named(scene, &reach.text("lower").to_string())?;
    let mut end = index_named(scene, &reach.text("end").to_string());
    let target = index_named(scene, &reach.text("target").to_string())?;
    let (u, lo, ta) = (&scene.layers[upper], &scene.layers[lower], &scene.layers[target]);
    if lo.parent_id != u.id || ta.id == u.id || ta.id == lo.id {
        return None;
    }
    if let Some(e) = end {
        let en = &scene.layers[e];
        if en.parent_id != lo.id || en.id == ta.id {
            end = None;
        }
    }
    if place == 2 && end.is_none() {
        return None;
    }
    Some(Chain { upper, lower, end, target, place })
}

/// The Reach Chain the layer at `li` is in -- as its upper limb, its lower
/// limb or its end, or as the target it reaches for: the upper limb's index
/// (reachChainUpperOf).
pub fn upper_of(scene: &Scene, li: usize) -> Option<usize> {
    let l = scene.layers.get(li)?;
    if reach_of(l).is_some() {
        return Some(li);
    }
    if let Some(parent) = index_of(scene, &l.parent_id) {
        if reach_of(&scene.layers[parent]).is_some_and(|r| r.text("lower") == l.id) {
            return Some(parent);
        }
        if let Some(grand) = index_of(scene, &scene.layers[parent].parent_id) {
            if reach_of(&scene.layers[grand]).is_some_and(|r| r.text("end") == l.id) {
                return Some(grand);
            }
        }
    }
    scene.layers.iter().position(|o| reach_of(o).is_some_and(|r| r.text("target") == l.id))
}

fn bind_of(l: &Layer) -> Transform {
    let b = &l.parent_bind;
    Transform::affine(b[0], b[1], b[2], b[3], b[4], b[5])
}

/// The part of a transform that turns and scales, without its move.
fn turn_part(m: &Transform) -> Transform {
    Transform::affine(m.m11(), m.m12(), m.m21(), m.m22(), 0.0, 0.0)
}

fn degrees_of(v: (f64, f64)) -> f64 {
    v.1.atan2(v.0) * 180.0 / std::f64::consts::PI
}

fn rotated(a: f64) -> Transform {
    let mut t = Transform::identity();
    t.rotate(a);
    t
}

impl Frames<'_> {
    /// beforeTurn: what a layer's own transform does before it turns -- its
    /// anchor taken to 0, 0, any extra Transform effects, its scale -- built as
    /// the world transform builds them.
    pub fn before_turn(&self, li: usize, t: f64) -> Transform {
        let l = &self.scene.layers[li];
        let mut m = Transform::identity();
        m.scale(self.value(li, 2, t), self.value(li, 3, t));
        for at in l.additional_transforms.iter().rev() {
            let ax = self.transform_value(li, &at.id, "AnchorX", t, 0.0);
            let ay = self.transform_value(li, &at.id, "AnchorY", t, 0.0);
            let px = self.transform_value(li, &at.id, "PositionX", t, 0.0);
            let py = self.transform_value(li, &at.id, "PositionY", t, 0.0);
            let sx = self.transform_value(li, &at.id, "ScaleX", t, 1.0);
            let sy = self.transform_value(li, &at.id, "ScaleY", t, 1.0);
            let rot = self.transform_value(li, &at.id, "Rotation", t, 0.0);
            m.translate(ax + px, ay + py);
            m.rotate(rot);
            m.scale(sx, sy);
            m.translate(-ax, -ay);
        }
        m.translate(-self.value(li, slot::ANCHOR_X as i32, t), -self.value(li, slot::ANCHOR_Y as i32, t));
        m
    }

    /// standsAt: where a layer stands (the point it turns round) in the frame
    /// it hangs in.
    pub fn stands_at(&self, li: usize, frame: f64) -> (f64, f64) {
        let l = &self.scene.layers[li];
        let (x, y) = self.local_position(li, frame - l.start);
        (x + l.main_x, y + l.main_y)
    }

    /// reachChainTurns: the turns the chain's layers take at `frame`, degrees,
    /// as each one's own transform turns (a turn along its path included): the
    /// upper limb's, the lower's and the end's.
    ///
    /// In the frame the upper limb hangs in, with u the turn of the upper limb
    /// and v the lower's: the elbow is shoulder + A R(u), A the elbow from the
    /// shoulder before the upper limb turns, and the end elbow + (B R(v)) C
    /// R(u), B the end from the elbow before the lower limb turns and C how
    /// the lower limb's frame lies in the upper's. With C a turn and a scale,
    /// maybe mirrored, the two reaches are |A| and |B| sqrt|det C|, and the
    /// triangle they make with the target gives the turns.
    pub fn reach_chain_turns(&self, chain: &Chain, frame: f64) -> Option<[f64; 3]> {
        let layers = &self.scene.layers;
        let (upper, lower) = (&layers[chain.upper], &layers[chain.lower]);
        let (tu, tl) = (frame - upper.start, frame - lower.start);
        let hang = self.parent_transform(chain.upper, frame);
        let into = hang.inverted()?;
        let shoulder = self.stands_at(chain.upper, frame);
        let elbow_at = self.stands_at(chain.lower, frame);
        let upper_before = self.before_turn(chain.upper, tu);
        let lower_before = self.before_turn(chain.lower, tl);
        let lower_bind = bind_of(lower);
        let (ax, ay) = lower_bind.map(elbow_at.0, elbow_at.1);
        let reach_a = upper_before.map(ax, ay);
        let end_at = match chain.end {
            Some(e) => {
                let s = self.stands_at(e, frame);
                bind_of(&layers[e]).map(s.0, s.1)
            }
            None => {
                let at = reach_of(upper)?.get("endAt").and_then(Json::as_array).map(|a| a.to_vec()).unwrap_or_default();
                let n = |i: usize| at.get(i).map_or(0.0, |v| v.to_double(0.0));
                (n(0), n(1))
            }
        };
        let reach_b = lower_before.map(end_at.0, end_at.1);
        let carried = turn_part(&lower_bind.then(&upper_before));
        let det = carried.m11() * carried.m22() - carried.m12() * carried.m21();
        let a = reach_a.0.hypot(reach_a.1);
        let b = reach_b.0.hypot(reach_b.1) * det.abs().sqrt();
        if !(a > 1e-9) || !(b > 1e-9) || !(a + b).is_finite() {
            return None;
        }
        let target_stands = self.stands_at(chain.target, frame);
        let on = self.parent_transform(chain.target, frame).map(target_stands.0, target_stands.1);
        let aim = into.map(on.0, on.1);
        let toward = (aim.0 - shoulder.0, aim.1 - shoulder.1);
        let distance = toward.0.hypot(toward.1);
        let bend = if reach_of(upper)?.double_or("bend", 1.0) < 0.0 { -1.0 } else { 1.0 };
        let straight = if distance > 1e-9 { toward.1.atan2(toward.0) } else { reach_a.1.atan2(reach_a.0) };
        let opened = if distance > 1e-9 { ((a * a + distance * distance - b * b) / (2.0 * a * distance)).clamp(-1.0, 1.0).acos() } else { 0.0 };
        let upper_way = straight + bend * opened;
        let u = upper_way * 180.0 / std::f64::consts::PI - degrees_of(reach_a);
        let elbow = (shoulder.0 + a * upper_way.cos(), shoulder.1 + a * upper_way.sin());
        let rest = (aim.0 - elbow.0, aim.1 - elbow.1);
        let lower_way = if rest.0.hypot(rest.1) > 1e-9 { rest.1.atan2(rest.0) } else { upper_way };
        let carried_b = carried.map(reach_b.0, reach_b.1);
        let v = (if det < 0.0 { -1.0 } else { 1.0 }) * (lower_way * 180.0 / std::f64::consts::PI - u - degrees_of(carried_b));
        let mut turns = [u, v, 0.0];
        if let Some(e) = chain.end {
            // The end keeps its angle to the target's, in the Main: the frame it
            // hangs in, the chain turned as worked out above.
            let end = &layers[e];
            let upper_world = upper_before.then(&rotated(u)).then(&Transform::from_translate(shoulder.0, shoulder.1)).then(&hang);
            let lower_world =
                lower_before.then(&rotated(v)).then(&Transform::from_translate(elbow_at.0, elbow_at.1)).then(&lower_bind).then(&upper_world);
            let end_frame = turn_part(&bind_of(end).then(&lower_world));
            let across = turn_part(&self.before_turn(e, frame - end.start)).map(1.0, 0.0);
            let target_world = turn_part(&self.world_transform(chain.target, frame));
            let aimed = target_world.map(1.0, 0.0);
            let wanted = degrees_of(aimed) + reach_of(upper)?.double_or("endTurn", 0.0);
            let end_det = end_frame.m11() * end_frame.m22() - end_frame.m12() * end_frame.m21();
            turns[2] = (if end_det < 0.0 { -1.0 } else { 1.0 }) * (wanted - degrees_of(end_frame.map(across.0, across.1)));
        }
        turns.iter().all(|t| t.is_finite()).then_some(turns)
    }

    /// reachChainTurn: the turn layer `li` takes at `frame` to reach for its
    /// chain's target, as its own Rotation is read (the turn along its path
    /// taken off, and the turns it has made kept); None where it is in no chain.
    pub fn reach_chain_turn(&self, li: usize, frame: f64) -> Option<f64> {
        let chain = chain_of(self.scene, li)?;
        if chain.place == 2 && !reach_of(&self.scene.layers[chain.upper])?.bool_or("turnEnd", true) {
            return None;
        }
        let turns = self.reach_chain_turns(&chain, frame)?;
        let l = &self.scene.layers[li];
        let t = frame - l.start;
        let value = turns[chain.place] - self.heading(li, t);
        let turn = value + 360.0 * ((l.p[slot::ROTATION].keyed_at(t) - value) / 360.0).round();
        turn.is_finite().then_some(turn)
    }
}
