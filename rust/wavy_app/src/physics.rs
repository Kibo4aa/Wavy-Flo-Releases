//! Layer > Drop with Physics (layer_physics.cpp and main.cpp's
//! dropWithPhysicsCore): layers as solid boxes that fall, bounce, slide,
//! tumble and come to rest -- on the Main's floor and walls and on one
//! another -- worked out ahead, frame by frame, and laid down as Position and
//! Rotation keys where the motion bends.

use crate::modal::ShowModal as _;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::Arc;

use eframe::egui;
use wavy_core::keys::{self, Key};
use wavy_core::project::frame::Frames;
use wavy_core::project::transform::Transform;
use wavy_core::project::{slot, KeyList, Layer};

use crate::app::State;
use crate::followthrough::{frames_worth_keys, heal_and_sync, remainder, Pose};

// ---- The boxes ----------------------------------------------------------------------------

#[derive(Clone, Copy)]
pub struct PhysicsBox {
    /// The middle of the box, its turn in radians and half its width and height.
    pub x: f64,
    pub y: f64,
    pub angle: f64,
    pub half_width: f64,
    pub half_height: f64,
    /// How fast it moves, pixels a second, and turns, radians a second.
    pub vx: f64,
    pub vy: f64,
    pub spin: f64,
    /// A solid that stands still and is only in the way.
    pub fixed: bool,
}

impl Default for PhysicsBox {
    fn default() -> PhysicsBox {
        PhysicsBox { x: 0.0, y: 0.0, angle: 0.0, half_width: 1.0, half_height: 1.0, vx: 0.0, vy: 0.0, spin: 0.0, fixed: false }
    }
}

#[derive(Clone, Copy)]
pub struct World {
    pub gravity: f64,
    /// How much of its speed a box keeps off a bump: 0 none, 1 all.
    pub bounce: f64,
    pub friction: f64,
    pub floor_on: bool,
    pub walls_on: bool,
    pub ceiling_on: bool,
    pub floor_y: f64,
    pub left_x: f64,
    pub right_x: f64,
    pub ceiling_y: f64,
}

impl Default for World {
    fn default() -> World {
        World { gravity: 2000.0, bounce: 0.3, friction: 0.5, floor_on: true, walls_on: true, ceiling_on: false, floor_y: 1080.0, left_x: 0.0, right_x: 1920.0, ceiling_y: 0.0 }
    }
}

#[derive(Clone, Copy, Default, PartialEq)]
struct V {
    x: f64,
    y: f64,
}

fn v(x: f64, y: f64) -> V {
    V { x, y }
}

impl std::ops::Add for V {
    type Output = V;
    fn add(self, b: V) -> V {
        v(self.x + b.x, self.y + b.y)
    }
}

impl std::ops::Sub for V {
    type Output = V;
    fn sub(self, b: V) -> V {
        v(self.x - b.x, self.y - b.y)
    }
}

impl std::ops::Mul<f64> for V {
    type Output = V;
    fn mul(self, s: f64) -> V {
        v(self.x * s, self.y * s)
    }
}

fn dot(a: V, b: V) -> f64 {
    a.x * b.x + a.y * b.y
}

fn cross(a: V, b: V) -> f64 {
    a.x * b.y - a.y * b.x
}

/// How fast a point `r` from the middle goes round at `spin` radians a second.
fn spinning(spin: f64, r: V) -> V {
    v(-spin * r.y, spin * r.x)
}

#[derive(Clone, Copy, Default)]
struct Body {
    middle: V,
    velocity: V,
    angle: f64,
    spin: f64,
    half_w: f64,
    half_h: f64,
    inverse_mass: f64,
    inverse_inertia: f64,
    fixed: bool,
    asleep: bool,
    /// How long it has hardly moved, seconds.
    still: f64,
    /// The floor (1), ceiling (2), left wall (4) and right wall (8) that hold it.
    planes: u32,
}

impl Body {
    fn across(&self) -> V {
        v(self.angle.cos(), self.angle.sin())
    }
    fn down(&self) -> V {
        v(-self.angle.sin(), self.angle.cos())
    }
    fn reach(&self) -> f64 {
        (self.half_w * self.half_w + self.half_h * self.half_h).sqrt()
    }
    fn moves(&self) -> bool {
        !self.fixed && !self.asleep
    }
}

#[derive(Clone, Copy)]
struct Touch {
    a: usize,
    /// None: the floor, a wall or the ceiling.
    b: Option<usize>,
    /// Which corner or edges made it, to know it again next step.
    feature: u32,
    point: V,
    normal: V,
    depth: f64,
    ra: V,
    rb: V,
    normal_mass: f64,
    tangent_mass: f64,
    bias: f64,
    normal_impulse: f64,
    tangent_impulse: f64,
}

impl Touch {
    fn new(a: usize, b: Option<usize>, feature: u32, point: V, normal: V, depth: f64) -> Touch {
        Touch { a, b, feature, point, normal, depth, ra: V::default(), rb: V::default(), normal_mass: 0.0, tangent_mass: 0.0, bias: 0.0, normal_impulse: 0.0, tangent_impulse: 0.0 }
    }
    fn key(&self) -> (usize, Option<usize>, u32) {
        (self.a, self.b, self.feature)
    }
}

/// A box's corners in order: top left, top right, bottom right, bottom left.
fn corners(b: &Body) -> [V; 4] {
    let (u, w) = (b.across() * b.half_w, b.down() * b.half_h);
    [b.middle - u - w, b.middle + u - w, b.middle + u + w, b.middle - u + w]
}

/// Face f of a box -- 0 right, 1 bottom, 2 left, 3 top -- by its outward
/// direction and its two corners.
fn face_normal(b: &Body, f: usize) -> V {
    let (u, w) = (b.across(), b.down());
    match f {
        0 => u,
        1 => w,
        2 => u * -1.0,
        _ => w * -1.0,
    }
}

fn face_corners(b: &Body, f: usize) -> [V; 2] {
    let c = corners(b);
    const ENDS: [[usize; 2]; 4] = [[1, 2], [2, 3], [3, 0], [0, 1]];
    [c[ENDS[f][0]], c[ENDS[f][1]]]
}

fn extent_along(b: &Body, u: V) -> f64 {
    b.half_w * dot(b.across(), u).abs() + b.half_h * dot(b.down(), u).abs()
}

/// How far apart two boxes are along the axis that parts them most: below 0
/// they overlap by that much.
fn gap_between(a: &Body, b: &Body) -> f64 {
    let d = b.middle - a.middle;
    let mut most: f64 = -1e300;
    for u in [a.across(), a.down(), b.across(), b.down()] {
        most = most.max(dot(d, u).abs() - extent_along(a, u) - extent_along(b, u));
    }
    most
}

/// Every pair of boxes whose upright bounds come within `margin`, lower number
/// first, in order.
fn near_pairs(bodies: &[Body], margin: f64, pairs: &mut Vec<(usize, usize)>, order: &mut Vec<usize>, bounds: &mut Vec<f64>) {
    let count = bodies.len();
    pairs.clear();
    order.clear();
    order.resize(count, 0);
    bounds.resize(count * 4, 0.0);
    for (i, b) in bodies.iter().enumerate() {
        let (c, s) = (b.angle.cos().abs(), b.angle.sin().abs());
        let (ex, ey) = (b.half_w * c + b.half_h * s + margin, b.half_w * s + b.half_h * c + margin);
        bounds[i * 4] = b.middle.x - ex;
        bounds[i * 4 + 1] = b.middle.x + ex;
        bounds[i * 4 + 2] = b.middle.y - ey;
        bounds[i * 4 + 3] = b.middle.y + ey;
        order[i] = i;
    }
    order.sort_by(|&p, &q| bounds[p * 4].partial_cmp(&bounds[q * 4]).unwrap_or(std::cmp::Ordering::Equal).then(p.cmp(&q)));
    for m in 0..count {
        let i = order[m];
        for k in m + 1..count {
            let j = order[k];
            if bounds[j * 4] > bounds[i * 4 + 1] {
                break;
            }
            if bounds[j * 4 + 2] > bounds[i * 4 + 3] || bounds[i * 4 + 2] > bounds[j * 4 + 3] {
                continue;
            }
            pairs.push((i.min(j), i.max(j)));
        }
    }
    pairs.sort_unstable();
}

/// Up to two touches between boxes `ia` and `ib`, the normal running from ia
/// to ib.
fn touch_boxes(bodies: &[Body], ia: usize, ib: usize, margin: f64, out: &mut Vec<Touch>) -> usize {
    let (a, b) = (&bodies[ia], &bodies[ib]);
    let d = b.middle - a.middle;
    // The face of each box that parts them most.
    let parting = |owner: &Body| {
        let (mut gap, mut axis) = (-1e300f64, 0);
        for (j, u) in [owner.across(), owner.down()].into_iter().enumerate() {
            let g = dot(d, u).abs() - extent_along(a, u) - extent_along(b, u);
            if g > gap {
                gap = g;
                axis = j;
            }
        }
        (gap, axis)
    };
    let (of_a, of_b) = (parting(a), parting(b));
    if of_a.0 > margin || of_b.0 > margin {
        return 0;
    }
    // Box A's face unless B's parts them clearly more.
    let from_a = !(of_b.0 > 0.95 * of_a.0 + 0.01);
    let (reference, incoming) = if from_a { (a, b) } else { (b, a) };
    let axis = if from_a { of_a.1 } else { of_b.1 };
    let axis_dir = if axis == 0 { reference.across() } else { reference.down() };
    let positive = dot(incoming.middle - reference.middle, axis_dir) >= 0.0;
    let ref_face = axis + if positive { 0 } else { 2 };
    let n = face_normal(reference, ref_face);
    let ref_out = if axis == 0 { reference.half_w } else { reference.half_h };
    let side = if axis == 0 { reference.down() } else { reference.across() };
    let ref_side = if axis == 0 { reference.half_h } else { reference.half_w };
    // The other box's face turned most against it.
    let (mut inc_face, mut most) = (0, 1e300f64);
    for f in 0..4 {
        let facing = dot(face_normal(incoming, f), n);
        if facing < most {
            most = facing;
            inc_face = f;
        }
    }
    let mut p = face_corners(incoming, inc_face);
    // Cut to the reference face's two sides.
    for sign in [1.0, -1.0] {
        let dir = side * sign;
        let d0 = dot(p[0] - reference.middle, dir) - ref_side;
        let d1 = dot(p[1] - reference.middle, dir) - ref_side;
        if d0 > 0.0 && d1 > 0.0 {
            return 0;
        }
        if d0 > 0.0 {
            p[0] = p[0] + (p[1] - p[0]) * (d0 / (d0 - d1));
        } else if d1 > 0.0 {
            p[1] = p[1] + (p[0] - p[1]) * (d1 / (d1 - d0));
        }
    }
    let mut count = 0;
    for (k, &point) in p.iter().enumerate() {
        let depth = ref_out - dot(point - reference.middle, n);
        if depth < -margin {
            continue;
        }
        let feature = u32::from(!from_a) | ((ref_face as u32) << 1) | ((inc_face as u32) << 3) | ((k as u32) << 5);
        out.push(Touch::new(ia, Some(ib), feature, point + n * (depth * 0.5), if from_a { n } else { n * -1.0 }, depth));
        count += 1;
    }
    count
}

/// A box's corners against the floor, ceiling and walls that hold it.
fn touch_world(bodies: &[Body], index: usize, w: &World, margin: f64, out: &mut Vec<Touch>) {
    let b = &bodies[index];
    let c = corners(b);
    let planes = [(1u32, v(0.0, 1.0), w.floor_y), (2, v(0.0, -1.0), -w.ceiling_y), (4, v(-1.0, 0.0), -w.left_x), (8, v(1.0, 0.0), w.right_x)];
    for (p, &(bit, normal, limit)) in planes.iter().enumerate() {
        if b.planes & bit == 0 {
            continue;
        }
        for (k, &corner) in c.iter().enumerate() {
            let depth = dot(corner, normal) - limit;
            if depth < -margin {
                continue;
            }
            out.push(Touch::new(index, None, 64 + (p * 4 + k) as u32, corner, normal, depth));
        }
    }
}

/// simulatePhysics: every box's pose at each of `frames` frames, [frame][box],
/// frame 0 as given, in steps of at most a 240th of a second.
pub fn simulate(boxes: &[PhysicsBox], world: &World, fps: f64, frames: i64) -> Vec<Vec<Pose>> {
    let mut poses: Vec<Vec<Pose>> = Vec::new();
    if frames <= 0 {
        return poses;
    }
    let mut bodies = Vec::with_capacity(boxes.len());
    for bx in boxes {
        let mut b = Body { middle: v(bx.x, bx.y), angle: bx.angle, half_w: bx.half_width.abs().max(0.5), half_h: bx.half_height.abs().max(0.5), fixed: bx.fixed, ..Body::default() };
        if !b.fixed {
            // Every box as dense as the next: its weight goes with its area.
            let mass = 4.0 * b.half_w * b.half_h;
            let inertia = mass * (4.0 * b.half_w * b.half_w + 4.0 * b.half_h * b.half_h) / 12.0;
            b.inverse_mass = 1.0 / mass;
            b.inverse_inertia = 1.0 / inertia;
            b.velocity = v(bx.vx, bx.vy);
            b.spin = bx.spin;
        }
        if world.floor_on && bx.y < world.floor_y {
            b.planes |= 1;
        }
        if world.ceiling_on && bx.y > world.ceiling_y {
            b.planes |= 2;
        }
        if world.walls_on && bx.x > world.left_x {
            b.planes |= 4;
        }
        if world.walls_on && bx.x < world.right_x {
            b.planes |= 8;
        }
        bodies.push(b);
    }
    let count = bodies.len();
    let (mut pairs, mut order, mut bounds) = (Vec::new(), Vec::new(), Vec::new());
    // Pairs that start inside each other pass through each other.
    let mut apart: HashSet<(usize, usize)> = HashSet::new();
    near_pairs(&bodies, 0.0, &mut pairs, &mut order, &mut bounds);
    for &(i, j) in &pairs {
        if gap_between(&bodies[i], &bodies[j]) < -1.0 {
            apart.insert((i, j));
        }
    }
    let record = |bodies: &[Body], poses: &mut Vec<Vec<Pose>>| {
        poses.push(bodies.iter().map(|b| Pose { x: b.middle.x, y: b.middle.y, angle: b.angle }).collect());
    };
    record(&bodies, &mut poses);
    if !(fps > 0.0) || count == 0 {
        while (poses.len() as i64) < frames {
            poses.push(poses[0].clone());
        }
        return poses;
    }
    let steps = ((240.0 / fps - 1e-9).ceil() as i64).max(1);
    let dt = 1.0 / (fps * steps as f64);
    let inv_dt = 1.0 / dt;
    let gravity = world.gravity;
    let bounce = world.bounce.clamp(0.0, 1.0);
    let friction = world.friction.max(0.0);
    let (margin, slop, settle, fastest) = (0.5, 0.25, 0.2, 300.0f64);
    let passes = 16;
    let mut touches: Vec<Touch> = Vec::new();
    let mut last: Vec<Touch> = Vec::new();
    let mut kept: HashMap<(usize, Option<usize>, u32), (f64, f64)> = HashMap::new();

    fn velocity_at(bodies: &[Body], index: Option<usize>, r: V) -> V {
        match index {
            None => V::default(),
            Some(i) => bodies[i].velocity + spinning(bodies[i].spin, r),
        }
    }
    fn push(bodies: &mut [Body], t: &Touch, impulse: V) {
        let a = &mut bodies[t.a];
        if a.moves() {
            a.velocity = a.velocity - impulse * a.inverse_mass;
            a.spin -= a.inverse_inertia * cross(t.ra, impulse);
        }
        if let Some(j) = t.b {
            let b = &mut bodies[j];
            if b.moves() {
                b.velocity = b.velocity + impulse * b.inverse_mass;
                b.spin += b.inverse_inertia * cross(t.rb, impulse);
            }
        }
    }

    for _frame in 1..frames {
        for _step in 0..steps {
            // Where they touch now; a sleeper knocked by something moving wakes.
            touches.clear();
            for i in 0..count {
                if bodies[i].moves() {
                    touch_world(&bodies, i, world, margin, &mut touches);
                }
            }
            near_pairs(&bodies, margin, &mut pairs, &mut order, &mut bounds);
            for &(i, j) in &pairs {
                if !bodies[i].moves() && !bodies[j].moves() {
                    continue;
                }
                if !apart.is_empty() && apart.contains(&(i, j)) {
                    continue;
                }
                let before = touches.len();
                if touch_boxes(&bodies, i, j, margin, &mut touches) == 0 {
                    touches.truncate(before);
                    continue;
                }
                for (sleeper, other) in [(i, j), (j, i)] {
                    let o = bodies[other];
                    let s = &mut bodies[sleeper];
                    if s.asleep && o.moves() && o.velocity.x.hypot(o.velocity.y) + o.spin.abs() * o.reach() > 30.0 {
                        s.asleep = false;
                        s.still = 0.0;
                    }
                }
            }
            // Gravity.
            for b in &mut bodies {
                if b.moves() {
                    b.velocity.y += gravity * dt;
                }
            }
            // Each touch made ready, and given what it needed last step.
            kept.clear();
            for t in &last {
                kept.insert(t.key(), (t.normal_impulse, t.tangent_impulse));
            }
            for t in &mut touches {
                let a = bodies[t.a];
                let b = t.b.map(|j| bodies[j]);
                t.ra = t.point - a.middle;
                t.rb = b.map_or(V::default(), |b| t.point - b.middle);
                let (ma, ia) = if a.moves() { (a.inverse_mass, a.inverse_inertia) } else { (0.0, 0.0) };
                let (mb, ib) = match b {
                    Some(b) if b.moves() => (b.inverse_mass, b.inverse_inertia),
                    _ => (0.0, 0.0),
                };
                let (rna, rnb) = (cross(t.ra, t.normal), cross(t.rb, t.normal));
                let kn = ma + mb + ia * rna * rna + ib * rnb * rnb;
                t.normal_mass = if kn > 0.0 { 1.0 / kn } else { 0.0 };
                let tangent = v(t.normal.y, -t.normal.x);
                let (rta, rtb) = (cross(t.ra, tangent), cross(t.rb, tangent));
                let kt = ma + mb + ia * rta * rta + ib * rtb * rtb;
                t.tangent_mass = if kt > 0.0 { 1.0 / kt } else { 0.0 };
                // A gap is closed this step and no faster; an overlap is eased
                // out; a hard knock bounces back by Bounce.
                let closing = dot(velocity_at(&bodies, t.b, t.rb) - velocity_at(&bodies, Some(t.a), t.ra), t.normal);
                t.bias = if t.depth < 0.0 { t.depth * inv_dt } else { fastest.min(settle * inv_dt * (t.depth - slop).max(0.0)) };
                if closing < -120.0 && t.depth > -margin {
                    t.bias = t.bias.max(-bounce * closing);
                }
                if let Some(&(normal, along)) = kept.get(&t.key()) {
                    t.normal_impulse = normal;
                    t.tangent_impulse = along;
                    push(&mut bodies, t, t.normal * t.normal_impulse + tangent * t.tangent_impulse);
                }
            }
            // Round and round until the touches agree.
            for _pass in 0..passes {
                for t in &mut touches {
                    if t.normal_mass <= 0.0 {
                        continue;
                    }
                    let dv = velocity_at(&bodies, t.b, t.rb) - velocity_at(&bodies, Some(t.a), t.ra);
                    let mut dn = t.normal_mass * (t.bias - dot(dv, t.normal));
                    let was = t.normal_impulse;
                    t.normal_impulse = (was + dn).max(0.0);
                    dn = t.normal_impulse - was;
                    push(&mut bodies, t, t.normal * dn);
                    let tangent = v(t.normal.y, -t.normal.x);
                    let dv = velocity_at(&bodies, t.b, t.rb) - velocity_at(&bodies, Some(t.a), t.ra);
                    let slide = t.tangent_mass * -dot(dv, tangent);
                    let held = friction * t.normal_impulse;
                    let was_t = t.tangent_impulse;
                    t.tangent_impulse = (was_t + slide).clamp(-held, held);
                    push(&mut bodies, t, tangent * (t.tangent_impulse - was_t));
                }
            }
            last.clone_from(&touches);
            // On, and to sleep when it has hardly moved for half a second.
            for b in &mut bodies {
                if !b.moves() {
                    continue;
                }
                b.middle = b.middle + b.velocity * dt;
                b.angle += b.spin * dt;
                let calm = b.velocity.x.hypot(b.velocity.y) < 4.0 && b.spin.abs() * b.reach() < 4.0;
                b.still = if calm { b.still + dt } else { 0.0 };
                if b.still > 0.5 {
                    b.asleep = true;
                    b.velocity = V::default();
                    b.spin = 0.0;
                }
            }
        }
        record(&bodies, &mut poses);
    }
    poses
}

// ---- Dropping layers ------------------------------------------------------------------------

/// What the dialog asks.
#[derive(Clone, Copy)]
pub struct Drop {
    pub gravity: f64,
    /// Percent.
    pub bounce: f64,
    pub friction: f64,
    pub floor_on: bool,
    pub walls_on: bool,
    pub ceiling_on: bool,
    /// The floor this far above the Main's bottom edge.
    pub floor_height: f64,
    /// The other layers on show stand in the way.
    pub solid_others: bool,
    /// Each keeps the motion it has at the playhead.
    pub carry_motion: bool,
    /// 0: to the end of the Play Range, or of the Main.
    pub seconds: f64,
}

impl Default for Drop {
    fn default() -> Drop {
        Drop { gravity: 2000.0, bounce: 30.0, friction: 50.0, floor_on: true, walls_on: true, ceiling_on: false, floor_height: 0.0, solid_others: false, carry_motion: true, seconds: 0.0 }
    }
}

#[derive(Default, Debug)]
pub struct Dropped {
    pub layers: usize,
    pub keys: usize,
    pub skipped: usize,
}

/// A layer as a box in the Main at a frame.
#[derive(Clone, Copy, Default)]
struct Placed {
    middle: (f64, f64),
    angle: f64,
    half_w: f64,
    half_h: f64,
}

impl Placed {
    fn usable(&self) -> bool {
        self.middle.0.is_finite() && self.middle.1.is_finite() && self.angle.is_finite() && self.half_w >= 0.5 && self.half_h >= 0.5 && self.half_w < 1e6 && self.half_h < 1e6
    }
}

fn placed_at(frames: &Frames, li: usize, bounds: wavy_render::Rect, frame: f64) -> Placed {
    let m: Transform = frames.world_transform(li, frame);
    let (cx, cy) = bounds.center();
    let middle = m.map(cx, cy);
    let across = m.map(cx + bounds.w / 2.0, cy);
    let down = m.map(cx, cy + bounds.h / 2.0);
    let (ax, ay) = (across.0 - middle.0, across.1 - middle.1);
    let (dx, dy) = (down.0 - middle.0, down.1 - middle.1);
    Placed { middle, angle: ay.atan2(ax), half_w: ax.hypot(ay), half_h: dx.hypot(dy) }
}

fn draws_box(l: &Layer) -> bool {
    !["camera", "light", "audio", "empty", "effect", "particles"].iter().any(|&k| l.kind == k) && !l.is_structure()
}

fn on_at(l: &Layer, frame: i32) -> bool {
    let t = f64::from(frame) - l.start;
    t >= 0.0 && t < l.duration
}

fn switched(l: &Layer, key: &str) -> bool {
    l.extra.get(key).is_some_and(|v| v.to_bool(false))
}

/// dropWithPhysicsCore: one undo step.
pub fn drop_core(s: &mut State, layers: &[usize], how: Drop) -> Dropped {
    let mut said = Dropped::default();
    // From the playhead to the end of the Play Range (of the Main, past it), or
    // for as long as asked.
    let last_of_main = (s.scene.frames - 1).max(0);
    let first = (s.scene.frame.round() as i64).clamp(0, i64::from(last_of_main)) as i32;
    let play_last = s.scene.play_last();
    let mut last = if play_last > first { play_last } else { last_of_main };
    if how.seconds > 0.0 {
        last = first + ((how.seconds * f64::from(s.scene.fps)).round() as i32).max(1);
    }
    let last = last.min(last_of_main);
    let fps = f64::from(s.scene.fps);
    let scene = s.scene.clone();
    let now_frame = s.scene.frame;
    let chosen: BTreeSet<usize> = layers.iter().copied().collect();
    let mut boxes = Vec::new();
    // Each falling layer: its index, its box, how it stands at the start.
    let mut fallers: Vec<(usize, wavy_render::Rect, Placed)> = Vec::new();
    for index in chosen {
        let Some(l) = scene.layers.get(index) else { continue };
        let able = draws_box(l)
            && on_at(l, first)
            && !l.locked
            && l.visible
            && !l.is_reference()
            && !l.three_d
            && l.parent_id.is_empty()
            && l.group_id.is_empty()
            && !switched(l, "autoOrient")
            && !switched(l, "evenSpeed")
            && !l.p[0].has_expression()
            && !l.p[1].has_expression()
            && !l.p[slot::ROTATION].has_expression();
        if !able {
            said.skipped += 1;
            continue;
        }
        let bounds = s.renderer_ready().selection_bounds(&scene, index, now_frame);
        let frames = Frames::new(&scene);
        let now = placed_at(&frames, index, bounds, f64::from(first));
        if !(bounds.w > 0.0 && bounds.h > 0.0) || !now.usable() {
            said.skipped += 1;
            continue;
        }
        let mut b = PhysicsBox { x: now.middle.0, y: now.middle.1, angle: now.angle, half_width: now.half_w, half_height: now.half_h, ..PhysicsBox::default() };
        if how.carry_motion && first > 0 {
            // Moving as it moved over the frame before the playhead.
            let was = placed_at(&frames, index, bounds, f64::from(first - 1));
            if was.usable() {
                b.vx = (now.middle.0 - was.middle.0) * fps;
                b.vy = (now.middle.1 - was.middle.1) * fps;
                b.spin = remainder(now.angle - was.angle, 6.283185307179586) * fps;
            }
        }
        boxes.push(b);
        fallers.push((index, bounds, now));
    }
    if fallers.is_empty() || last <= first {
        return said;
    }
    // The other layers on show, standing still in the way where asked.
    if how.solid_others {
        let falling: BTreeSet<usize> = fallers.iter().map(|f| f.0).collect();
        for index in 0..scene.layers.len() {
            let l = &scene.layers[index];
            if falling.contains(&index) || l.group_id != s.group || !draws_box(l) || !on_at(l, first) || !l.visible || l.is_reference() || l.three_d || !l.group_id.is_empty() {
                continue;
            }
            let bounds = s.renderer_ready().selection_bounds(&scene, index, now_frame);
            let stands = placed_at(&Frames::new(&scene), index, bounds, f64::from(first));
            if !(bounds.w > 0.0 && bounds.h > 0.0) || !stands.usable() {
                continue;
            }
            boxes.push(PhysicsBox { x: stands.middle.0, y: stands.middle.1, angle: stands.angle, half_width: stands.half_w, half_height: stands.half_h, fixed: true, ..PhysicsBox::default() });
        }
    }
    let world = World {
        gravity: how.gravity,
        bounce: how.bounce.clamp(0.0, 100.0) / 100.0,
        friction: how.friction.max(0.0) / 100.0,
        floor_on: how.floor_on,
        floor_y: f64::from(scene.height) - how.floor_height,
        walls_on: how.walls_on,
        left_x: 0.0,
        right_x: f64::from(scene.width),
        ceiling_on: how.ceiling_on,
        ceiling_y: 0.0,
    };
    let count = i64::from(last - first + 1);
    let poses = simulate(&boxes, &world, fps, count);
    if poses.len() as i64 != count {
        return said;
    }
    let degrees = 180.0 / 3.141592653589793;
    let mut out = scene.clone();
    for (k, &(li, bounds, start)) in fallers.iter().enumerate() {
        let l = scene.layers[li].clone();
        let (cx, cy) = bounds.center();
        let t0 = f64::from(first) - l.start;
        let (from, turned_from) = {
            let frames = Frames::new(&scene);
            (frames.local_position(li, t0), frames.value(li, slot::ROTATION as i32, t0))
        };
        // A stand-in at `from`, turned as the box is, shows where the box's
        // middle lands with the rest of the layer's transform as it is at each
        // frame; how far that is from the box goes into its Position.
        let mut probe_scene = scene.clone();
        {
            let probe = Arc::make_mut(&mut probe_scene.layers[li]);
            for p in [0, 1, slot::ROTATION] {
                probe.p[p].keys = KeyList::from_keys(&[]);
            }
            probe.p[0].base = from.0;
            probe.p[1].base = from.1;
        }
        let mut at_frames: Vec<i32> = Vec::new();
        let mut values: Vec<Pose> = Vec::new();
        let mut turns = false;
        for f in first..=last {
            if !on_at(&l, f) {
                continue;
            }
            let pose = poses[(f - first) as usize][k];
            let turn = turned_from + (pose.angle - start.angle) * degrees;
            Arc::make_mut(&mut probe_scene.layers[li]).p[slot::ROTATION].base = turn;
            let frames = Frames::new(&probe_scene);
            let lands = frames.world_transform(li, f64::from(f)).map(cx, cy);
            let inverse = frames.parent_transform(li, f64::from(f)).inverted().unwrap_or_else(Transform::identity);
            let moved = inverse.map(pose.x - lands.0, pose.y - lands.1);
            let origin = inverse.map(0.0, 0.0);
            at_frames.push(f);
            values.push(Pose { x: from.0 + (moved.0 - origin.0), y: from.1 + (moved.1 - origin.1), angle: turn / degrees });
            if (turn - turned_from).abs() > 0.05 {
                turns = true;
            }
        }
        if values.is_empty() {
            continue;
        }
        // A key where the motion bends: straight lines between keys stay
        // within half a pixel and a quarter of a degree of every frame.
        let worth = frames_worth_keys(&values, 0.5, 0.25 / degrees);
        let span_from = f64::from(at_frames[0]) - l.start;
        let span_to = f64::from(at_frames[at_frames.len() - 1]) - l.start;
        let target = Arc::make_mut(&mut out.layers[li]);
        for p in [0, 1, slot::ROTATION] {
            // Rotation only where it turns, or where keys turned it before.
            if p == slot::ROTATION && !turns && l.p[slot::ROTATION].keys.is_empty() {
                continue;
            }
            // Its keys before and after stay; those within give way.
            let mut merged: Vec<Key> = target.p[p].keys.keys().iter().filter(|key| key.frame < span_from - 1e-6 || key.frame > span_to + 1e-6).cloned().collect();
            for &i in &worth {
                let value = values[i];
                let value = match p {
                    0 => value.x,
                    1 => value.y,
                    _ => value.angle * degrees,
                };
                merged.push(Key { frame: f64::from(at_frames[i]) - l.start, value, ..Key::default() });
            }
            keys::msvc_sort(&mut merged, &|a: &Key, b: &Key| a.frame < b.frame);
            target.p[p].keys = KeyList::from_keys(&merged);
            said.keys += worth.len();
        }
        heal_and_sync(target, 0);
    }
    s.history.checkpoint(&s.scene);
    s.scene = out;
    s.mark();
    s.keys.clear();
    said.layers = fallers.len();
    said
}

// ---- The dialog ------------------------------------------------------------------------------

pub fn open(s: &mut State) {
    if !s.group.is_empty() {
        s.status = "Drop with Physics works on the Main's own layers: go back up to the Main first.".into();
        return;
    }
    if s.targets().is_empty() {
        s.status = "Select the layers to drop.".into();
        return;
    }
    s.dialogs.physics = Some(s.dialogs.physics_kept);
}

pub fn show(ctx: &egui::Context, s: &mut State) {
    let Some(mut d) = s.dialogs.physics.take() else { return };
    let mut open = true;
    let mut answer = None;
    egui::Window::new("Drop with Physics").collapsible(false).resizable(false).open(&mut open).show_modal(ctx, |ui| {
        ui.set_max_width(440.0);
        egui::Grid::new("drop with physics").num_columns(2).show(ui, |ui| {
            let number = |ui: &mut egui::Ui, value: &mut f64, low: f64, high: f64, suffix: &str, decimals: usize| {
                ui.add(crate::params::DialogNumber::new(value).range(low..=high).fixed_decimals(decimals).suffix(suffix));
            };
            ui.label("Gravity, down the Main");
            number(ui, &mut d.gravity, -20000.0, 20000.0, " px/s/s", 0);
            ui.end_row();
            ui.label("Bounce");
            number(ui, &mut d.bounce, 0.0, 100.0, " %", 0);
            ui.end_row();
            ui.label("Friction");
            number(ui, &mut d.friction, 0.0, 200.0, " %", 0);
            ui.end_row();
            ui.label("Stand on");
            ui.horizontal(|ui| {
                ui.checkbox(&mut d.floor_on, "Floor");
                ui.label("raised by");
                ui.add_enabled(d.floor_on, crate::params::DialogNumber::new(&mut d.floor_height).range(-100000.0..=100000.0).fixed_decimals(0).suffix(" px"));
            });
            ui.end_row();
            ui.label("");
            ui.checkbox(&mut d.walls_on, "Walls at the Main's sides");
            ui.end_row();
            ui.label("");
            ui.checkbox(&mut d.ceiling_on, "A ceiling at the Main's top");
            ui.end_row();
            ui.label("");
            ui.checkbox(&mut d.solid_others, "Other layers on show stand in the way");
            ui.end_row();
            ui.label("");
            ui.checkbox(&mut d.carry_motion, "Each keeps the motion it has at the playhead");
            ui.end_row();
            ui.label("Work it out for");
            ui.add(crate::params::DialogNumber::new(&mut d.seconds).range(0.0..=3600.0).fixed_decimals(2).suffix(" s").special("To the end of the Play Range"));
            ui.end_row();
        });
        ui.label(egui::RichText::new("Each layer falls as a solid box from where it stands at the playhead: it bounces, slides, tumbles and piles on the others, and its Position and Rotation are keyed where the motion bends. Parented, 3D and locked layers, and those whose Position or Rotation has an expression, stay where they are. One undo step takes it all back.").color(egui::Color32::from_rgb(0x8A, 0x8F, 0x9C)));
        if let Some(ok) = crate::modal::ok_cancel_plain(ui, "OK") {
            answer = Some(ok);
        }
    });
    match answer {
        Some(true) => apply(s, d),
        None if open => s.dialogs.physics = Some(d),
        _ => {}
    }
}

fn apply(s: &mut State, how: Drop) {
    s.dialogs.physics_kept = how;
    let targets = s.targets();
    let done = drop_core(s, &targets, how);
    let mut note = if done.layers > 0 {
        let layers = if done.layers == 1 { "1 layer".to_string() } else { format!("{} layers", done.layers) };
        format!("Dropped {layers} with physics as {} keys (Ctrl+Z takes it back).", done.keys)
    } else {
        "Nothing dropped: put the playhead before the end of the Play Range, on layers that can fall.".into()
    };
    if done.skipped > 0 {
        note += &format!(" {} stayed put (parented, 3D, locked, hidden, turned by Auto-Orient, at Even Speed, with an expression on Position or Rotation, or drawing nothing).", done.skipped);
    }
    s.status = note;
}

#[cfg(test)]
mod tests {
    //! The Qt program's own checks of Drop with Physics (main.cpp), with its
    //! boxes and layers.
    use super::*;
    use wavy_core::project::{Scene, Wtf8};

    fn at(x: f64, y: f64, half_width: f64, half_height: f64) -> PhysicsBox {
        PhysicsBox { x, y, half_width, half_height, ..PhysicsBox::default() }
    }

    const DEG: f64 = 180.0 / 3.141592653589793;

    #[test]
    fn the_solver_as_the_cpp_checks_it() {
        let world = World { bounce: 0.0, ..World::default() };
        let fall = simulate(&[at(960.0, 200.0, 50.0, 50.0)], &world, 30.0, 90);
        let touch = fall.iter().position(|f| f[0].y >= 1029.0).expect("lands");
        assert_eq!(fall.len(), 90);
        assert!((27..=29).contains(&touch), "{touch}");
        assert!((fall[60][0].y - 1030.0).abs() < 1.0 && (fall[89][0].y - 1030.0).abs() < 1.0);
        assert!((fall[89][0].x - 960.0).abs() < 0.01 && fall[89][0].angle.abs() < 1e-3);

        let lively = World { bounce: 0.6, ..world };
        let bounce = simulate(&[at(960.0, 200.0, 50.0, 50.0)], &lively, 30.0, 150);
        let mut low = 0;
        for f in 0..40 {
            if bounce[f][0].y > bounce[low][0].y {
                low = f;
            }
        }
        let peak = (low + 1..low + 30).map(|f| bounce[f][0].y).fold(1e9, f64::min);
        assert!((peak - 731.0).abs() < 40.0 && (bounce[149][0].y - 1030.0).abs() < 1.0, "{peak}");

        let tilted = PhysicsBox { angle: 30.0 / DEG, ..at(700.0, 300.0, 80.0, 40.0) };
        let tip = simulate(&[tilted], &world, 30.0, 120);
        let turn = (tip[119][0].angle * DEG).abs() % 90.0;
        assert!(turn.min(90.0 - turn) < 1.0 && (tip[119][0].y - 1040.0).abs() < 1.5, "{turn} {}", tip[119][0].y);

        let stack = simulate(&[at(960.0, 900.0, 100.0, 50.0), at(960.0, 600.0, 50.0, 50.0)], &world, 30.0, 120);
        assert!((stack[119][0].y - 1030.0).abs() < 1.0 && (stack[119][1].y - 930.0).abs() < 2.0 && (stack[119][1].x - 960.0).abs() < 2.0);

        let walled = World { bounce: 0.5, ..world };
        let thrown = PhysicsBox { vx: 4000.0, spin: 3.0, ..at(960.0, 500.0, 50.0, 50.0) };
        let throw = simulate(&[thrown], &walled, 30.0, 150);
        let (mut right, mut left) = (-1e9f64, 1e9f64);
        for frame in &throw {
            let p = frame[0];
            let reach = 50.0 * (p.angle.cos().abs() + p.angle.sin().abs());
            right = right.max(p.x + reach);
            left = left.min(p.x - reach);
        }
        assert!(throw.len() == 150 && left > -1.0 && right < 1921.0 && (throw[149][0].y - 1030.0).abs() < 1.5, "{left} {right}");

        let shelf = PhysicsBox { fixed: true, ..at(960.0, 800.0, 200.0, 20.0) };
        let on_shelf = simulate(&[shelf, at(960.0, 300.0, 50.0, 50.0)], &world, 30.0, 90);
        let through = simulate(&[at(960.0, 500.0, 50.0, 50.0), at(980.0, 520.0, 50.0, 50.0)], &world, 30.0, 90);
        assert!((on_shelf[89][1].y - 730.0).abs() < 2.0 && on_shelf[89][0].y == 800.0);
        assert!((through[89][0].y - 1030.0).abs() < 1.0 && (through[89][1].y - 1030.0).abs() < 1.0);

        // A hundred boxes into one pile, all at rest.
        let mut seed: u32 = 7;
        let mut random = move || {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            f64::from(seed >> 8) / 16777216.0
        };
        let mut many = Vec::new();
        for k in 0..100 {
            let jitter = random();
            let half_w = 10.0 + 30.0 * random();
            let half_h = 10.0 + 30.0 * random();
            let turn = random() * 6.28;
            let push = (random() - 0.5) * 400.0;
            let mut b = at(80.0 + f64::from(k % 20) * 90.0 + 10.0 * jitter, -600.0 + f64::from(k / 20) * 95.0, half_w, half_h);
            b.angle = turn;
            b.vx = push;
            many.push(b);
        }
        let pile = simulate(&many, &World { bounce: 0.0, ..World::default() }, 30.0, 300);
        assert_eq!(pile.len(), 300);
        let mut stirs = 0.0f64;
        for i in 0..many.len() {
            let (end, before) = (pile[299][i], pile[290][i]);
            assert!(end.x.is_finite() && end.y.is_finite() && end.x > 0.0 && end.x < 1920.0 && end.y < 1080.0);
            stirs = stirs.max((end.x - before.x).hypot(end.y - before.y));
        }
        assert!(stirs < 0.5, "{stirs}");

        let still = frames_worth_keys(&vec![Pose::default(); 40], 0.5, 0.01);
        assert_eq!(still, vec![0, 39]);
        let path: Vec<Pose> = fall.iter().map(|f| f[0]).collect();
        let kept = frames_worth_keys(&path, 0.5, 0.25 / DEG);
        let mut miss = 0.0f64;
        for pair in kept.windows(2) {
            for f in pair[0]..=pair[1] {
                let t = (f - pair[0]) as f64 / (pair[1] - pair[0]) as f64;
                let (a, z) = (path[pair[0]], path[pair[1]]);
                miss = miss.max((path[f].x - (a.x + (z.x - a.x) * t)).hypot(path[f].y - (a.y + (z.y - a.y) * t)));
            }
        }
        assert!(kept.first() == Some(&0) && kept.last() == Some(&89) && kept.len() < 45 && miss <= 0.5, "{} {miss}", kept.len());
    }

    /// A crate: a 100 x 100 red square shape where the C++ test has a picture.
    fn crate_at(name: &str, x: f64, y: f64, w: f64, h: f64) -> Layer {
        let mut l = Layer::default();
        l.kind = Wtf8::from("shape");
        l.shape_kind = Wtf8::from("rect");
        l.p[slot::SHAPE_WIDTH].base = w;
        l.p[slot::SHAPE_HEIGHT].base = h;
        l.stroke_width = 0.0;
        l.id = Wtf8::from(name);
        l.name = Wtf8::from(name);
        l.duration = 120.0;
        l.p[0].base = x;
        l.p[1].base = y;
        l
    }

    fn main_of(layers: Vec<Layer>) -> State {
        let mut s = State::for_tests();
        s.scene.width = 1920;
        s.scene.height = 1080;
        s.scene.fps = 30;
        s.scene.frames = 120;
        s.scene.frame = 0.0;
        s.scene.play_start = -1;
        s.scene.play_end = -1;
        s.scene.layers = layers.into_iter().map(Arc::new).collect();
        s.scene.selected = 0;
        s
    }

    fn world_of(s: &mut State, li: usize, frame: f64) -> (Transform, wavy_render::Rect) {
        let scene: Scene = s.scene.clone();
        let bounds = s.renderer_ready().selection_bounds(&scene, li, scene.frame);
        (Frames::new(&scene).world_transform(li, frame), bounds)
    }

    #[test]
    fn layers_dropped_as_the_cpp_checks_them() {
        let how = Drop::default();
        let mut s = main_of(vec![crate_at("physics-crate", 960.0, 200.0, 100.0, 100.0)]);
        let done = drop_core(&mut s, &[0], how);
        let (rest, b) = world_of(&mut s, 0, 119.0);
        let bottom = rest.map(b.center().0, b.bottom()).1;
        let across = rest.map(b.center().0, b.center().1).0;
        let l = &s.scene.layers[0];
        assert_eq!((done.layers, done.skipped), (1, 0));
        assert!(!l.p[1].keys.is_empty() && l.p[0].keys.len() == l.p[1].keys.len() && l.p[1].keys.len() < 70 && l.p[4].keys.is_empty());
        assert_eq!(done.keys, l.p[0].keys.len() + l.p[1].keys.len());
        assert!((bottom - 1080.0).abs() < 1.0 && (across - 960.0).abs() < 0.5, "{bottom} {across} {}x{}", b.w, b.h);
        assert_eq!(s.history.steps().0, 1);
        s.undo();
        assert!(s.scene.layers[0].p[0].keys.is_empty() && s.scene.layers[0].p[1].keys.is_empty() && s.scene.layers[0].p[1].base == 200.0);

        // Turned 30 degrees about its corner, it lands, tips and lies flat.
        let mut turned = crate_at("physics-turned", 700.0, 300.0, 100.0, 100.0);
        turned.p[4].base = 30.0;
        turned.p[slot::ANCHOR_X].base = 50.0;
        turned.p[slot::ANCHOR_Y].base = 50.0;
        let mut s = main_of(vec![turned]);
        assert_eq!(drop_core(&mut s, &[0], how).layers, 1);
        let (rest, b) = world_of(&mut s, 0, 119.0);
        let lowest = [(b.x, b.y), (b.right(), b.y), (b.right(), b.bottom()), (b.x, b.bottom())].iter().map(|c| rest.map(c.0, c.1).1).fold(-1e9, f64::max);
        let rotation = Frames::new(&s.scene).value(0, slot::ROTATION as i32, 119.0);
        let turn = rotation.abs() % 90.0;
        assert!(!s.scene.layers[0].p[4].keys.is_empty() && turn.min(90.0 - turn) < 1.0 && (lowest - 1080.0).abs() < 1.5, "{rotation} {lowest}");

        // Moving at the playhead, it keeps moving; its keys before stay.
        let mut thrown = crate_at("physics-thrown", 960.0, 200.0, 100.0, 100.0);
        thrown.p[0].keys = KeyList::from_keys(&[Key { frame: 0.0, value: 400.0, ..Key::default() }, Key { frame: 10.0, value: 600.0, ..Key::default() }]);
        let mut s = main_of(vec![thrown.clone()]);
        s.scene.frame = 10.0;
        drop_core(&mut s, &[0], how);
        let x_at = |s: &State, f: f64| Frames::new(&s.scene).world_transform(0, f).map(0.0, 0.0).0;
        let (carried, earlier) = (x_at(&s, 20.0), x_at(&s, 5.0));
        let mut s = main_of(vec![thrown]);
        s.scene.frame = 10.0;
        drop_core(&mut s, &[0], Drop { carry_motion: false, ..how });
        let dropped = x_at(&s, 20.0);
        assert!((carried - 800.0).abs() < 20.0 && (earlier - 500.0).abs() < 0.5 && (dropped - 600.0).abs() < 1.0, "{carried} {earlier} {dropped}");

        // Other layers stand in the way only when asked.
        let high = crate_at("physics-crate", 960.0, 300.0, 100.0, 100.0);
        let ledge = crate_at("physics-ledge", 960.0, 800.0, 400.0, 40.0);
        let y_at = |s: &State| Frames::new(&s.scene).world_transform(0, 119.0).map(0.0, 0.0).1;
        let mut s = main_of(vec![high.clone(), ledge.clone()]);
        drop_core(&mut s, &[0], Drop { solid_others: true, ..how });
        let on_ledge = y_at(&s);
        assert!(s.scene.layers[1].p[1].keys.is_empty());
        let mut s = main_of(vec![high, ledge]);
        drop_core(&mut s, &[0], how);
        let past = y_at(&s);
        assert!((on_ledge - 730.0).abs() < 2.0 && (past - 1030.0).abs() < 1.0, "{on_ledge} {past}");

        // To the Play Range's end, or as long as asked; what cannot fall stays.
        let one = crate_at("physics-crate", 960.0, 200.0, 100.0, 100.0);
        let end_of = |s: &State| s.scene.layers[0].p[1].keys.keys().last().map_or(-1.0, |k| k.frame);
        let mut s = main_of(vec![one.clone()]);
        s.scene.play_start = 0;
        s.scene.play_end = 60;
        drop_core(&mut s, &[0], how);
        let range_end = end_of(&s);
        let mut s = main_of(vec![one.clone()]);
        drop_core(&mut s, &[0], Drop { seconds: 1.0, ..how });
        let second_end = end_of(&s);
        let mut child = one.clone();
        child.id = Wtf8::from("physics-child");
        child.parent_id = one.id.clone();
        let mut deep = one.clone();
        deep.id = Wtf8::from("physics-deep");
        deep.three_d = true;
        let mut s = main_of(vec![one, child, deep]);
        let done = drop_core(&mut s, &[0, 1, 2], how);
        assert!(range_end > 0.0 && range_end <= 60.0 && second_end > 0.0 && second_end <= 30.0, "{range_end} {second_end}");
        assert_eq!((done.layers, done.skipped), (1, 2));
        assert!(s.scene.layers[1].p[1].keys.is_empty() && s.scene.layers[2].p[1].keys.is_empty());
    }
}
